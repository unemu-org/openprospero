/*
 * System call prototypes.
 *
 * DO NOT EDIT-- this file is automatically @generated.
 */

#ifndef _ORBIS_SYSPROTO_H_
#define	_ORBIS_SYSPROTO_H_

#include <sys/types.h>
#include <sys/signal.h>
#include <sys/cpuset.h>
#include <sys/domainset.h>
#include <sys/_ffcounter.h>
#include <sys/_semaphore.h>
#include <sys/ucontext.h>
#include <sys/wait.h>

#include <bsm/audit_kevents.h>

struct proc;

struct thread;

#define	PAD_(t)	(sizeof(syscallarg_t) <= sizeof(t) ? \
		0 : sizeof(syscallarg_t) - sizeof(t))

#if BYTE_ORDER == LITTLE_ENDIAN
#define	PADL_(t)	0
#define	PADR_(t)	PAD_(t)
#else
#define	PADL_(t)	PAD_(t)
#define	PADR_(t)	0
#endif

struct orbis_fork_args {
	syscallarg_t dummy;
};
struct orbis_unmount_args {
	char path_l_[PADL_(const char *)]; const char * path; char path_r_[PADR_(const char *)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
};
struct orbis_ioctl_args {
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
	char com_l_[PADL_(u_long)]; u_long com; char com_r_[PADR_(u_long)];
	char data_l_[PADL_(char *)]; char * data; char data_r_[PADR_(char *)];
};
struct orbis_reboot_args {
	char opt_l_[PADL_(int)]; int opt; char opt_r_[PADR_(int)];
};
struct orbis_chroot_args {
	char path_l_[PADL_(char *)]; char * path; char path_r_[PADR_(char *)];
};
struct orbis_vfork_args {
	syscallarg_t dummy;
};
struct orbis_munmap_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
};
struct orbis_mprotect_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char prot_l_[PADL_(int)]; int prot; char prot_r_[PADR_(int)];
};
struct orbis_mincore_args {
	char addr_l_[PADL_(const void *)]; const void * addr; char addr_r_[PADR_(const void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char vec_l_[PADL_(char *)]; char * vec; char vec_r_[PADR_(char *)];
};
struct orbis_netcontrol_args {
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
	char op_l_[PADL_(int)]; int op; char op_r_[PADR_(int)];
	char buf_l_[PADL_(void *)]; void * buf; char buf_r_[PADR_(void *)];
	char size_l_[PADL_(unsigned int)]; unsigned int size; char size_r_[PADR_(unsigned int)];
};
struct orbis_setsockopt_args {
	char s_l_[PADL_(int)]; int s; char s_r_[PADR_(int)];
	char level_l_[PADL_(int)]; int level; char level_r_[PADR_(int)];
	char name_l_[PADL_(int)]; int name; char name_r_[PADR_(int)];
	char val_l_[PADL_(const void *)]; const void * val; char val_r_[PADR_(const void *)];
	char valsize_l_[PADL_(__socklen_t)]; __socklen_t valsize; char valsize_r_[PADR_(__socklen_t)];
};
struct orbis_socketex_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
	char domain_l_[PADL_(int)]; int domain; char domain_r_[PADR_(int)];
	char type_l_[PADL_(int)]; int type; char type_r_[PADR_(int)];
	char protocol_l_[PADL_(int)]; int protocol; char protocol_r_[PADR_(int)];
};
struct orbis_socketclose_args {
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
};
struct orbis_getsockopt_args {
	char s_l_[PADL_(int)]; int s; char s_r_[PADR_(int)];
	char level_l_[PADL_(int)]; int level; char level_r_[PADR_(int)];
	char name_l_[PADL_(int)]; int name; char name_r_[PADR_(int)];
	char val_l_[PADL_(void *)]; void * val; char val_r_[PADR_(void *)];
	char avalsize_l_[PADL_(__socklen_t *)]; __socklen_t * avalsize; char avalsize_r_[PADR_(__socklen_t *)];
};
struct orbis_netgetiflist_args {
	char buf_l_[PADL_(void *)]; void * buf; char buf_r_[PADR_(void *)];
	char count_l_[PADL_(int)]; int count; char count_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
};
struct orbis_kqueueex_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
};
struct orbis_sysarch_args {
	char op_l_[PADL_(int)]; int op; char op_r_[PADR_(int)];
	char parms_l_[PADL_(char *)]; char * parms; char parms_r_[PADR_(char *)];
};
struct orbis_sysctl_args {
	char name_l_[PADL_(const int *)]; const int * name; char name_r_[PADR_(const int *)];
	char namelen_l_[PADL_(u_int)]; u_int namelen; char namelen_r_[PADR_(u_int)];
	char old_l_[PADL_(void *)]; void * old; char old_r_[PADR_(void *)];
	char oldlenp_l_[PADL_(size_t *)]; size_t * oldlenp; char oldlenp_r_[PADR_(size_t *)];
	char new_l_[PADL_(const void *)]; const void * new; char new_r_[PADR_(const void *)];
	char newlen_l_[PADL_(size_t)]; size_t newlen; char newlen_r_[PADR_(size_t)];
};
struct orbis_clock_gettime_args {
	char clock_id_l_[PADL_(clockid_t)]; clockid_t clock_id; char clock_id_r_[PADR_(clockid_t)];
	char tp_l_[PADL_(struct timespec *)]; struct timespec * tp; char tp_r_[PADR_(struct timespec *)];
};
struct orbis_clock_getres_args {
	char clock_id_l_[PADL_(clockid_t)]; clockid_t clock_id; char clock_id_r_[PADR_(clockid_t)];
	char tp_l_[PADL_(struct timespec *)]; struct timespec * tp; char tp_r_[PADR_(struct timespec *)];
};
struct orbis_rfork_args {
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
};
struct orbis_sched_get_priority_max_args {
	char policy_l_[PADL_(int)]; int policy; char policy_r_[PADR_(int)];
};
struct orbis_sched_get_priority_min_args {
	char policy_l_[PADL_(int)]; int policy; char policy_r_[PADR_(int)];
};
struct orbis_kevent_args {
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
	char changelist_l_[PADL_(const void *)]; const void * changelist; char changelist_r_[PADR_(const void *)];
	char nchanges_l_[PADL_(int)]; int nchanges; char nchanges_r_[PADR_(int)];
	char eventlist_l_[PADL_(void *)]; void * eventlist; char eventlist_r_[PADR_(void *)];
	char nevents_l_[PADL_(int)]; int nevents; char nevents_r_[PADR_(int)];
	char timeout_l_[PADL_(const struct timespec *)]; const struct timespec * timeout; char timeout_r_[PADR_(const struct timespec *)];
};
struct orbis_nmount_args {
	char iovp_l_[PADL_(struct iovec *)]; struct iovec * iovp; char iovp_r_[PADR_(struct iovec *)];
	char iovcnt_l_[PADL_(unsigned int)]; unsigned int iovcnt; char iovcnt_r_[PADR_(unsigned int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
};
struct orbis_mtypeprotect_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char type_l_[PADL_(int)]; int type; char type_r_[PADR_(int)];
	char prot_l_[PADL_(int)]; int prot; char prot_r_[PADR_(int)];
};
struct orbis_getfsstat_args {
	char buf_l_[PADL_(struct freebsd11_statfs *)]; struct freebsd11_statfs * buf; char buf_r_[PADR_(struct freebsd11_statfs *)];
	char bufsize_l_[PADL_(long)]; long bufsize; char bufsize_r_[PADR_(long)];
	char mode_l_[PADL_(int)]; int mode; char mode_r_[PADR_(int)];
};
struct orbis_sigreturn_args {
	char context_l_[PADL_(const void *)]; const void * context; char context_r_[PADR_(const void *)];
};
struct orbis_thr_kill_args {
	char id_l_[PADL_(long)]; long id; char id_r_[PADR_(long)];
	char sig_l_[PADL_(int)]; int sig; char sig_r_[PADR_(int)];
};
struct orbis_umtx_op_args {
	char obj_l_[PADL_(void *)]; void * obj; char obj_r_[PADR_(void *)];
	char op_l_[PADL_(int)]; int op; char op_r_[PADR_(int)];
	char val_l_[PADL_(unsigned long)]; unsigned long val; char val_r_[PADR_(unsigned long)];
	char uaddr1_l_[PADL_(void *)]; void * uaddr1; char uaddr1_r_[PADR_(void *)];
	char uaddr2_l_[PADL_(void *)]; void * uaddr2; char uaddr2_r_[PADR_(void *)];
};
struct orbis_thr_new_args {
	char param_l_[PADL_(struct thr_param *)]; struct thr_param * param; char param_r_[PADR_(struct thr_param *)];
	char param_size_l_[PADL_(int)]; int param_size; char param_size_r_[PADR_(int)];
};
struct orbis_thr_set_name_args {
	char id_l_[PADL_(long)]; long id; char id_r_[PADR_(long)];
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
};
struct orbis_rtprio_thread_args {
	char function_l_[PADL_(int)]; int function; char function_r_[PADR_(int)];
	char lwpid_l_[PADL_(lwpid_t)]; lwpid_t lwpid; char lwpid_r_[PADR_(lwpid_t)];
	char rtp_l_[PADL_(struct rtprio *)]; struct rtprio * rtp; char rtp_r_[PADR_(struct rtprio *)];
};
struct orbis_mmap_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char prot_l_[PADL_(int)]; int prot; char prot_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
	char pos_l_[PADL_(off_t)]; off_t pos; char pos_r_[PADR_(off_t)];
};
struct orbis_ftruncate_args {
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
	char length_l_[PADL_(off_t)]; off_t length; char length_r_[PADR_(off_t)];
};
struct orbis_shm_open_args {
	char path_l_[PADL_(const char *)]; const char * path; char path_r_[PADR_(const char *)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char mode_l_[PADL_(mode_t)]; mode_t mode; char mode_r_[PADR_(mode_t)];
};
struct orbis_cpuset_setaffinity_args {
	char level_l_[PADL_(cpulevel_t)]; cpulevel_t level; char level_r_[PADR_(cpulevel_t)];
	char which_l_[PADL_(cpuwhich_t)]; cpuwhich_t which; char which_r_[PADR_(cpuwhich_t)];
	char id_l_[PADL_(id_t)]; id_t id; char id_r_[PADR_(id_t)];
	char cpusetsize_l_[PADL_(size_t)]; size_t cpusetsize; char cpusetsize_r_[PADR_(size_t)];
	char mask_l_[PADL_(const cpuset_t *)]; const cpuset_t * mask; char mask_r_[PADR_(const cpuset_t *)];
};
struct orbis_regmgr_call_args {
	char op_l_[PADL_(int)]; int op; char op_r_[PADR_(int)];
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
	char result_l_[PADL_(int *)]; int * result; char result_r_[PADR_(int *)];
	char value_l_[PADL_(void *)]; void * value; char value_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
};
struct orbis_evf_create_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
	char attr_l_[PADL_(uint32_t)]; uint32_t attr; char attr_r_[PADR_(uint32_t)];
	char bits_l_[PADL_(uint64_t)]; uint64_t bits; char bits_r_[PADR_(uint64_t)];
};
struct orbis_evf_delete_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
};
struct orbis_evf_open_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
};
struct orbis_evf_close_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
};
struct orbis_evf_wait_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char bits_l_[PADL_(uint64_t)]; uint64_t bits; char bits_r_[PADR_(uint64_t)];
	char mode_l_[PADL_(uint32_t)]; uint32_t mode; char mode_r_[PADR_(uint32_t)];
	char result_l_[PADL_(uint64_t *)]; uint64_t * result; char result_r_[PADR_(uint64_t *)];
	char timeout_l_[PADL_(uint32_t *)]; uint32_t * timeout; char timeout_r_[PADR_(uint32_t *)];
};
struct orbis_evf_trywait_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char bits_l_[PADL_(uint64_t)]; uint64_t bits; char bits_r_[PADR_(uint64_t)];
	char mode_l_[PADL_(uint32_t)]; uint32_t mode; char mode_r_[PADR_(uint32_t)];
	char result_l_[PADL_(uint64_t *)]; uint64_t * result; char result_r_[PADR_(uint64_t *)];
};
struct orbis_evf_set_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char bits_l_[PADL_(uint64_t)]; uint64_t bits; char bits_r_[PADR_(uint64_t)];
};
struct orbis_evf_clear_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char bits_l_[PADL_(uint64_t)]; uint64_t bits; char bits_r_[PADR_(uint64_t)];
};
struct orbis_evf_cancel_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char bits_l_[PADL_(uint64_t)]; uint64_t bits; char bits_r_[PADR_(uint64_t)];
	char count_l_[PADL_(int *)]; int * count; char count_r_[PADR_(int *)];
};
struct orbis_batch_map_args {
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char entries_l_[PADL_(void *)]; void * entries; char entries_r_[PADR_(void *)];
	char count_l_[PADL_(int)]; int count; char count_r_[PADR_(int)];
	char done_l_[PADL_(int *)]; int * done; char done_r_[PADR_(int *)];
};
struct orbis_osem_create_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
	char attr_l_[PADL_(uint32_t)]; uint32_t attr; char attr_r_[PADR_(uint32_t)];
	char init_l_[PADL_(int)]; int init; char init_r_[PADR_(int)];
	char max_l_[PADL_(int)]; int max; char max_r_[PADR_(int)];
};
struct orbis_osem_delete_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
};
struct orbis_osem_open_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
};
struct orbis_osem_close_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
};
struct orbis_osem_wait_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char need_l_[PADL_(int)]; int need; char need_r_[PADR_(int)];
	char timeout_l_[PADL_(uint32_t *)]; uint32_t * timeout; char timeout_r_[PADR_(uint32_t *)];
};
struct orbis_osem_trywait_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char need_l_[PADL_(int)]; int need; char need_r_[PADR_(int)];
};
struct orbis_osem_post_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char count_l_[PADL_(int)]; int count; char count_r_[PADR_(int)];
};
struct orbis_osem_cancel_args {
	char id_l_[PADL_(uint32_t)]; uint32_t id; char id_r_[PADR_(uint32_t)];
	char count_l_[PADL_(int)]; int count; char count_r_[PADR_(int)];
	char waiters_l_[PADL_(int *)]; int * waiters; char waiters_r_[PADR_(int *)];
};
struct orbis_namedobj_create_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
	char object_l_[PADL_(uintptr_t)]; uintptr_t object; char object_r_[PADR_(uintptr_t)];
	char type_l_[PADL_(int)]; int type; char type_r_[PADR_(int)];
};
struct orbis_namedobj_delete_args {
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
	char type_l_[PADL_(int)]; int type; char type_r_[PADR_(int)];
};
struct orbis_suspend_process_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
};
struct orbis_resume_process_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
};
struct orbis_budget_create_args {
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
	char ptype_l_[PADL_(int)]; int ptype; char ptype_r_[PADR_(int)];
	char entries_l_[PADL_(const void *)]; const void * entries; char entries_r_[PADR_(const void *)];
	char count_l_[PADL_(int)]; int count; char count_r_[PADR_(int)];
	char granted_l_[PADL_(void *)]; void * granted; char granted_r_[PADR_(void *)];
};
struct orbis_budget_delete_args {
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
};
struct orbis_budget_get_args {
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
	char entries_l_[PADL_(void *)]; void * entries; char entries_r_[PADR_(void *)];
	char count_l_[PADL_(int *)]; int * count; char count_r_[PADR_(int *)];
};
struct orbis_budget_set_args {
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
};
struct orbis_virtual_query_args {
	char addr_l_[PADL_(const void *)]; const void * addr; char addr_r_[PADR_(const void *)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
	char size_l_[PADL_(size_t)]; size_t size; char size_r_[PADR_(size_t)];
};
struct orbis_is_in_sandbox_args {
	syscallarg_t dummy;
};
struct orbis_dmem_container_args {
	char container_l_[PADL_(int)]; int container; char container_r_[PADR_(int)];
};
struct orbis_get_authinfo_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
};
struct orbis_mname_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
};
struct dynlib_dlsym_args {
	char handle_l_[PADL_(int)]; int handle; char handle_r_[PADR_(int)];
	char name_l_[PADL_(const char *)]; const char * name; char name_r_[PADR_(const char *)];
	char addr_l_[PADL_(void **)]; void ** addr; char addr_r_[PADR_(void **)];
};
struct dynlib_get_list_args {
	char handles_l_[PADL_(int *)]; int * handles; char handles_r_[PADR_(int *)];
	char max_l_[PADL_(size_t)]; size_t max; char max_r_[PADR_(size_t)];
	char count_l_[PADL_(size_t *)]; size_t * count; char count_r_[PADR_(size_t *)];
};
struct dynlib_get_info_args {
	char handle_l_[PADL_(int)]; int handle; char handle_r_[PADR_(int)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
};
struct dynlib_load_prx_args {
	char path_l_[PADL_(const char *)]; const char * path; char path_r_[PADR_(const char *)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char handle_l_[PADL_(int *)]; int * handle; char handle_r_[PADR_(int *)];
	char unused_l_[PADL_(int)]; int unused; char unused_r_[PADR_(int)];
};
struct dynlib_unload_prx_args {
	char handle_l_[PADL_(int)]; int handle; char handle_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char unused_l_[PADL_(int)]; int unused; char unused_r_[PADR_(int)];
};
struct dynlib_do_copy_relocations_args {
	syscallarg_t dummy;
};
struct dynlib_get_proc_param_args {
	char param_l_[PADL_(void **)]; void ** param; char param_r_[PADR_(void **)];
	char size_l_[PADL_(size_t *)]; size_t * size; char size_r_[PADR_(size_t *)];
};
struct dynlib_process_needed_and_relocate_args {
	syscallarg_t dummy;
};
struct orbis_sandbox_path_args {
	char path_l_[PADL_(const char *)]; const char * path; char path_r_[PADR_(const char *)];
};
struct orbis_mdbg_service_args {
	char op_l_[PADL_(int)]; int op; char op_r_[PADR_(int)];
	char arg1_l_[PADL_(const void *)]; const void * arg1; char arg1_r_[PADR_(const void *)];
	char arg2_l_[PADL_(const void *)]; const void * arg2; char arg2_r_[PADR_(const void *)];
};
struct orbis_randomized_path_args {
	char word_l_[PADL_(const char *)]; const char * word; char word_r_[PADR_(const char *)];
	char buf_l_[PADL_(char *)]; char * buf; char buf_r_[PADR_(char *)];
	char len_l_[PADL_(size_t *)]; size_t * len; char len_r_[PADR_(size_t *)];
};
struct orbis_rdup_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
	char fd_l_[PADL_(int)]; int fd; char fd_r_[PADR_(int)];
};
struct orbis_workaround8849_args {
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
};
struct orbis_get_self_auth_info_args {
	char path_l_[PADL_(const char *)]; const char * path; char path_r_[PADR_(const char *)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
};
struct dynlib_get_info_ex_args {
	char handle_l_[PADL_(int)]; int handle; char handle_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
};
struct orbis_budget_getid_args {
	syscallarg_t dummy;
};
struct orbis_budget_get_ptype_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
};
struct orbis_get_proc_type_info_args {
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
};
struct orbis_prepare_to_suspend_process_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
};
struct orbis_get_resident_fmem_count_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
	char resident_l_[PADL_(uint64_t *)]; uint64_t * resident; char resident_r_[PADR_(uint64_t *)];
	char total_l_[PADL_(uint64_t *)]; uint64_t * total; char total_r_[PADR_(uint64_t *)];
};
struct orbis_thr_get_name_args {
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
	char name_l_[PADL_(char *)]; char * name; char name_r_[PADR_(char *)];
};
struct orbis_ipmimgr_call_args {
	char op_l_[PADL_(uint32_t)]; uint32_t op; char op_r_[PADR_(uint32_t)];
	char kid_l_[PADL_(uint32_t)]; uint32_t kid; char kid_r_[PADR_(uint32_t)];
	char result_l_[PADL_(int32_t *)]; int32_t * result; char result_r_[PADR_(int32_t *)];
	char args_l_[PADL_(const void *)]; const void * args; char args_r_[PADR_(const void *)];
	char args_size_l_[PADL_(size_t)]; size_t args_size; char args_size_r_[PADR_(size_t)];
	char cookie_l_[PADL_(uint64_t)]; uint64_t cookie; char cookie_r_[PADR_(uint64_t)];
};
struct orbis_mmap_dmem_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char type_l_[PADL_(int)]; int type; char type_r_[PADR_(int)];
	char prot_l_[PADL_(int)]; int prot; char prot_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
	char pos_l_[PADL_(off_t)]; off_t pos; char pos_r_[PADR_(off_t)];
};
struct orbis_thr_suspend_ucontext_args {
	char tid_l_[PADL_(long)]; long tid; char tid_r_[PADR_(long)];
};
struct orbis_thr_resume_ucontext_args {
	char tid_l_[PADL_(long)]; long tid; char tid_r_[PADR_(long)];
};
struct orbis_thr_get_ucontext_args {
	char tid_l_[PADL_(long)]; long tid; char tid_r_[PADR_(long)];
	char context_l_[PADL_(void *)]; void * context; char context_r_[PADR_(void *)];
};
struct orbis_set_timezone_info_args {
	char records_l_[PADL_(const void *)]; const void * records; char records_r_[PADR_(const void *)];
	char count_l_[PADL_(uint32_t)]; uint32_t count; char count_r_[PADR_(uint32_t)];
};
struct orbis_utc_to_localtime_args {
	char seconds_l_[PADL_(int64_t)]; int64_t seconds; char seconds_r_[PADR_(int64_t)];
	char converted_l_[PADL_(int64_t *)]; int64_t * converted; char converted_r_[PADR_(int64_t *)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
	char offset_l_[PADL_(int32_t *)]; int32_t * offset; char offset_r_[PADR_(int32_t *)];
};
struct orbis_localtime_to_utc_args {
	char seconds_l_[PADL_(int64_t)]; int64_t seconds; char seconds_r_[PADR_(int64_t)];
	char hint_l_[PADL_(int)]; int hint; char hint_r_[PADR_(int)];
	char converted_l_[PADL_(int64_t *)]; int64_t * converted; char converted_r_[PADR_(int64_t *)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
	char offset_l_[PADL_(int32_t *)]; int32_t * offset; char offset_r_[PADR_(int32_t *)];
};
struct orbis_enable_dmem_aliasing_args {
	char mode_l_[PADL_(int)]; int mode; char mode_r_[PADR_(int)];
};
struct orbis_app_state_change_args {
	char state_l_[PADL_(int)]; int state; char state_r_[PADR_(int)];
};
struct dynlib_get_obj_member_args {
	char handle_l_[PADL_(int)]; int handle; char handle_r_[PADR_(int)];
	char index_l_[PADL_(int)]; int index; char index_r_[PADR_(int)];
	char out_l_[PADL_(void **)]; void ** out; char out_r_[PADR_(void **)];
};
struct orbis_budget_get_ptype_of_budget_args {
	char id_l_[PADL_(int)]; int id; char id_r_[PADR_(int)];
};
struct orbis_prepare_to_resume_process_args {
	char pid_l_[PADL_(int)]; int pid; char pid_r_[PADR_(int)];
};
struct orbis_blockpool_open_args {
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
};
struct orbis_blockpool_map_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char type_l_[PADL_(int)]; int type; char type_r_[PADR_(int)];
	char prot_l_[PADL_(int)]; int prot; char prot_r_[PADR_(int)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
};
struct orbis_blockpool_unmap_args {
	char addr_l_[PADL_(void *)]; void * addr; char addr_r_[PADR_(void *)];
	char len_l_[PADL_(size_t)]; size_t len; char len_r_[PADR_(size_t)];
	char flags_l_[PADL_(int)]; int flags; char flags_r_[PADR_(int)];
};
struct dynlib_get_list2_args {
	char handles_l_[PADL_(int *)]; int * handles; char handles_r_[PADR_(int *)];
	char max_l_[PADL_(size_t)]; size_t max; char max_r_[PADR_(size_t)];
	char count_l_[PADL_(size_t *)]; size_t * count; char count_r_[PADR_(size_t *)];
};
struct dynlib_get_info2_args {
	char handle_l_[PADL_(int)]; int handle; char handle_r_[PADR_(int)];
	char info_l_[PADL_(void *)]; void * info; char info_r_[PADR_(void *)];
};
struct orbis_reserve_2mb_page_args {
	char amount_l_[PADL_(uint64_t)]; uint64_t amount; char amount_r_[PADR_(uint64_t)];
	char mode_l_[PADL_(int)]; int mode; char mode_r_[PADR_(int)];
};
int	sys_orbis_fork(struct thread *, struct orbis_fork_args *);
int	sys_orbis_unmount(struct thread *, struct orbis_unmount_args *);
int	sys_orbis_ioctl(struct thread *, struct orbis_ioctl_args *);
int	sys_orbis_reboot(struct thread *, struct orbis_reboot_args *);
int	sys_orbis_chroot(struct thread *, struct orbis_chroot_args *);
int	sys_orbis_vfork(struct thread *, struct orbis_vfork_args *);
int	sys_orbis_munmap(struct thread *, struct orbis_munmap_args *);
int	sys_orbis_mprotect(struct thread *, struct orbis_mprotect_args *);
int	sys_orbis_mincore(struct thread *, struct orbis_mincore_args *);
int	sys_orbis_netcontrol(struct thread *, struct orbis_netcontrol_args *);
int	sys_orbis_setsockopt(struct thread *, struct orbis_setsockopt_args *);
int	sys_orbis_socketex(struct thread *, struct orbis_socketex_args *);
int	sys_orbis_socketclose(struct thread *, struct orbis_socketclose_args *);
int	sys_orbis_getsockopt(struct thread *, struct orbis_getsockopt_args *);
int	sys_orbis_netgetiflist(struct thread *, struct orbis_netgetiflist_args *);
int	sys_orbis_kqueueex(struct thread *, struct orbis_kqueueex_args *);
int	sys_orbis_sysarch(struct thread *, struct orbis_sysarch_args *);
int	sys_orbis_sysctl(struct thread *, struct orbis_sysctl_args *);
int	sys_orbis_clock_gettime(struct thread *, struct orbis_clock_gettime_args *);
int	sys_orbis_clock_getres(struct thread *, struct orbis_clock_getres_args *);
int	sys_orbis_rfork(struct thread *, struct orbis_rfork_args *);
int	sys_orbis_sched_get_priority_max(struct thread *, struct orbis_sched_get_priority_max_args *);
int	sys_orbis_sched_get_priority_min(struct thread *, struct orbis_sched_get_priority_min_args *);
int	sys_orbis_kevent(struct thread *, struct orbis_kevent_args *);
int	sys_orbis_nmount(struct thread *, struct orbis_nmount_args *);
int	sys_orbis_mtypeprotect(struct thread *, struct orbis_mtypeprotect_args *);
int	sys_orbis_getfsstat(struct thread *, struct orbis_getfsstat_args *);
int	sys_orbis_sigreturn(struct thread *, struct orbis_sigreturn_args *);
int	sys_orbis_thr_kill(struct thread *, struct orbis_thr_kill_args *);
int	sys_orbis_umtx_op(struct thread *, struct orbis_umtx_op_args *);
int	sys_orbis_thr_new(struct thread *, struct orbis_thr_new_args *);
int	sys_orbis_thr_set_name(struct thread *, struct orbis_thr_set_name_args *);
int	sys_orbis_rtprio_thread(struct thread *, struct orbis_rtprio_thread_args *);
int	sys_orbis_mmap(struct thread *, struct orbis_mmap_args *);
int	sys_orbis_ftruncate(struct thread *, struct orbis_ftruncate_args *);
int	sys_orbis_shm_open(struct thread *, struct orbis_shm_open_args *);
int	sys_orbis_cpuset_setaffinity(struct thread *, struct orbis_cpuset_setaffinity_args *);
int	sys_orbis_regmgr_call(struct thread *, struct orbis_regmgr_call_args *);
int	sys_orbis_evf_create(struct thread *, struct orbis_evf_create_args *);
int	sys_orbis_evf_delete(struct thread *, struct orbis_evf_delete_args *);
int	sys_orbis_evf_open(struct thread *, struct orbis_evf_open_args *);
int	sys_orbis_evf_close(struct thread *, struct orbis_evf_close_args *);
int	sys_orbis_evf_wait(struct thread *, struct orbis_evf_wait_args *);
int	sys_orbis_evf_trywait(struct thread *, struct orbis_evf_trywait_args *);
int	sys_orbis_evf_set(struct thread *, struct orbis_evf_set_args *);
int	sys_orbis_evf_clear(struct thread *, struct orbis_evf_clear_args *);
int	sys_orbis_evf_cancel(struct thread *, struct orbis_evf_cancel_args *);
int	sys_orbis_batch_map(struct thread *, struct orbis_batch_map_args *);
int	sys_orbis_osem_create(struct thread *, struct orbis_osem_create_args *);
int	sys_orbis_osem_delete(struct thread *, struct orbis_osem_delete_args *);
int	sys_orbis_osem_open(struct thread *, struct orbis_osem_open_args *);
int	sys_orbis_osem_close(struct thread *, struct orbis_osem_close_args *);
int	sys_orbis_osem_wait(struct thread *, struct orbis_osem_wait_args *);
int	sys_orbis_osem_trywait(struct thread *, struct orbis_osem_trywait_args *);
int	sys_orbis_osem_post(struct thread *, struct orbis_osem_post_args *);
int	sys_orbis_osem_cancel(struct thread *, struct orbis_osem_cancel_args *);
int	sys_orbis_namedobj_create(struct thread *, struct orbis_namedobj_create_args *);
int	sys_orbis_namedobj_delete(struct thread *, struct orbis_namedobj_delete_args *);
int	sys_orbis_suspend_process(struct thread *, struct orbis_suspend_process_args *);
int	sys_orbis_resume_process(struct thread *, struct orbis_resume_process_args *);
int	sys_orbis_budget_create(struct thread *, struct orbis_budget_create_args *);
int	sys_orbis_budget_delete(struct thread *, struct orbis_budget_delete_args *);
int	sys_orbis_budget_get(struct thread *, struct orbis_budget_get_args *);
int	sys_orbis_budget_set(struct thread *, struct orbis_budget_set_args *);
int	sys_orbis_virtual_query(struct thread *, struct orbis_virtual_query_args *);
int	sys_orbis_is_in_sandbox(struct thread *, struct orbis_is_in_sandbox_args *);
int	sys_orbis_dmem_container(struct thread *, struct orbis_dmem_container_args *);
int	sys_orbis_get_authinfo(struct thread *, struct orbis_get_authinfo_args *);
int	sys_orbis_mname(struct thread *, struct orbis_mname_args *);
int	sys_dynlib_dlsym(struct thread *, struct dynlib_dlsym_args *);
int	sys_dynlib_get_list(struct thread *, struct dynlib_get_list_args *);
int	sys_dynlib_get_info(struct thread *, struct dynlib_get_info_args *);
int	sys_dynlib_load_prx(struct thread *, struct dynlib_load_prx_args *);
int	sys_dynlib_unload_prx(struct thread *, struct dynlib_unload_prx_args *);
int	sys_dynlib_do_copy_relocations(struct thread *, struct dynlib_do_copy_relocations_args *);
int	sys_dynlib_get_proc_param(struct thread *, struct dynlib_get_proc_param_args *);
int	sys_dynlib_process_needed_and_relocate(struct thread *, struct dynlib_process_needed_and_relocate_args *);
int	sys_orbis_sandbox_path(struct thread *, struct orbis_sandbox_path_args *);
int	sys_orbis_mdbg_service(struct thread *, struct orbis_mdbg_service_args *);
int	sys_orbis_randomized_path(struct thread *, struct orbis_randomized_path_args *);
int	sys_orbis_rdup(struct thread *, struct orbis_rdup_args *);
int	sys_orbis_workaround8849(struct thread *, struct orbis_workaround8849_args *);
int	sys_orbis_get_self_auth_info(struct thread *, struct orbis_get_self_auth_info_args *);
int	sys_dynlib_get_info_ex(struct thread *, struct dynlib_get_info_ex_args *);
int	sys_orbis_budget_getid(struct thread *, struct orbis_budget_getid_args *);
int	sys_orbis_budget_get_ptype(struct thread *, struct orbis_budget_get_ptype_args *);
int	sys_orbis_get_proc_type_info(struct thread *, struct orbis_get_proc_type_info_args *);
int	sys_orbis_prepare_to_suspend_process(struct thread *, struct orbis_prepare_to_suspend_process_args *);
int	sys_orbis_get_resident_fmem_count(struct thread *, struct orbis_get_resident_fmem_count_args *);
int	sys_orbis_thr_get_name(struct thread *, struct orbis_thr_get_name_args *);
int	sys_orbis_ipmimgr_call(struct thread *, struct orbis_ipmimgr_call_args *);
int	sys_orbis_mmap_dmem(struct thread *, struct orbis_mmap_dmem_args *);
int	sys_orbis_thr_suspend_ucontext(struct thread *, struct orbis_thr_suspend_ucontext_args *);
int	sys_orbis_thr_resume_ucontext(struct thread *, struct orbis_thr_resume_ucontext_args *);
int	sys_orbis_thr_get_ucontext(struct thread *, struct orbis_thr_get_ucontext_args *);
int	sys_orbis_set_timezone_info(struct thread *, struct orbis_set_timezone_info_args *);
int	sys_orbis_utc_to_localtime(struct thread *, struct orbis_utc_to_localtime_args *);
int	sys_orbis_localtime_to_utc(struct thread *, struct orbis_localtime_to_utc_args *);
int	sys_orbis_enable_dmem_aliasing(struct thread *, struct orbis_enable_dmem_aliasing_args *);
int	sys_orbis_app_state_change(struct thread *, struct orbis_app_state_change_args *);
int	sys_dynlib_get_obj_member(struct thread *, struct dynlib_get_obj_member_args *);
int	sys_orbis_budget_get_ptype_of_budget(struct thread *, struct orbis_budget_get_ptype_of_budget_args *);
int	sys_orbis_prepare_to_resume_process(struct thread *, struct orbis_prepare_to_resume_process_args *);
int	sys_orbis_blockpool_open(struct thread *, struct orbis_blockpool_open_args *);
int	sys_orbis_blockpool_map(struct thread *, struct orbis_blockpool_map_args *);
int	sys_orbis_blockpool_unmap(struct thread *, struct orbis_blockpool_unmap_args *);
int	sys_dynlib_get_list2(struct thread *, struct dynlib_get_list2_args *);
int	sys_dynlib_get_info2(struct thread *, struct dynlib_get_info2_args *);
int	sys_orbis_reserve_2mb_page(struct thread *, struct orbis_reserve_2mb_page_args *);

#ifdef COMPAT_43


#endif /* COMPAT_43 */


#ifdef COMPAT_FREEBSD4


#endif /* COMPAT_FREEBSD4 */


#ifdef COMPAT_FREEBSD6


#endif /* COMPAT_FREEBSD6 */


#ifdef COMPAT_FREEBSD7


#endif /* COMPAT_FREEBSD7 */


#ifdef COMPAT_FREEBSD10


#endif /* COMPAT_FREEBSD10 */


#ifdef COMPAT_FREEBSD11


#endif /* COMPAT_FREEBSD11 */


#ifdef COMPAT_FREEBSD12


#endif /* COMPAT_FREEBSD12 */


#ifdef COMPAT_FREEBSD13


#endif /* COMPAT_FREEBSD13 */


#ifdef COMPAT_FREEBSD14


#endif /* COMPAT_FREEBSD14 */

#define	ORBIS_SYS_AUE_orbis_fork	AUE_FORK
#define	ORBIS_SYS_AUE_orbis_unmount	AUE_UMOUNT
#define	ORBIS_SYS_AUE_orbis_ioctl	AUE_IOCTL
#define	ORBIS_SYS_AUE_orbis_reboot	AUE_REBOOT
#define	ORBIS_SYS_AUE_orbis_chroot	AUE_CHROOT
#define	ORBIS_SYS_AUE_orbis_vfork	AUE_VFORK
#define	ORBIS_SYS_AUE_orbis_munmap	AUE_MUNMAP
#define	ORBIS_SYS_AUE_orbis_mprotect	AUE_MPROTECT
#define	ORBIS_SYS_AUE_orbis_mincore	AUE_MINCORE
#define	ORBIS_SYS_AUE_orbis_netcontrol	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_setsockopt	AUE_SETSOCKOPT
#define	ORBIS_SYS_AUE_orbis_socketex	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_socketclose	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_getsockopt	AUE_GETSOCKOPT
#define	ORBIS_SYS_AUE_orbis_netgetiflist	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_kqueueex	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_sysarch	AUE_SYSARCH
#define	ORBIS_SYS_AUE_orbis_sysctl	AUE_SYSCTL
#define	ORBIS_SYS_AUE_orbis_clock_gettime	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_clock_getres	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_rfork	AUE_RFORK
#define	ORBIS_SYS_AUE_orbis_sched_get_priority_max	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_sched_get_priority_min	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_kevent	AUE_KEVENT
#define	ORBIS_SYS_AUE_orbis_nmount	AUE_NMOUNT
#define	ORBIS_SYS_AUE_orbis_mtypeprotect	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_getfsstat	AUE_GETFSSTAT
#define	ORBIS_SYS_AUE_orbis_sigreturn	AUE_SIGRETURN
#define	ORBIS_SYS_AUE_orbis_thr_kill	AUE_THR_KILL
#define	ORBIS_SYS_AUE_orbis_umtx_op	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_thr_new	AUE_THR_NEW
#define	ORBIS_SYS_AUE_orbis_thr_set_name	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_rtprio_thread	AUE_RTPRIO
#define	ORBIS_SYS_AUE_orbis_mmap	AUE_MMAP
#define	ORBIS_SYS_AUE_orbis_ftruncate	AUE_FTRUNCATE
#define	ORBIS_SYS_AUE_orbis_shm_open	AUE_SHMOPEN
#define	ORBIS_SYS_AUE_orbis_cpuset_setaffinity	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_regmgr_call	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_create	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_delete	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_open	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_close	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_wait	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_trywait	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_set	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_clear	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_evf_cancel	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_batch_map	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_create	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_delete	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_open	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_close	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_wait	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_trywait	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_post	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_osem_cancel	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_namedobj_create	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_namedobj_delete	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_suspend_process	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_resume_process	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_budget_create	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_budget_delete	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_budget_get	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_budget_set	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_virtual_query	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_is_in_sandbox	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_dmem_container	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_get_authinfo	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_mname	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_dlsym	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_get_list	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_get_info	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_load_prx	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_unload_prx	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_do_copy_relocations	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_get_proc_param	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_process_needed_and_relocate	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_sandbox_path	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_mdbg_service	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_randomized_path	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_rdup	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_workaround8849	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_get_self_auth_info	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_get_info_ex	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_budget_getid	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_budget_get_ptype	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_get_proc_type_info	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_prepare_to_suspend_process	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_get_resident_fmem_count	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_thr_get_name	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_ipmimgr_call	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_mmap_dmem	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_thr_suspend_ucontext	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_thr_resume_ucontext	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_thr_get_ucontext	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_set_timezone_info	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_utc_to_localtime	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_localtime_to_utc	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_enable_dmem_aliasing	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_app_state_change	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_get_obj_member	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_budget_get_ptype_of_budget	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_prepare_to_resume_process	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_blockpool_open	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_blockpool_map	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_blockpool_unmap	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_get_list2	AUE_NULL
#define	ORBIS_SYS_AUE_dynlib_get_info2	AUE_NULL
#define	ORBIS_SYS_AUE_orbis_reserve_2mb_page	AUE_NULL

#undef PAD_
#undef PADL_
#undef PADR_

#endif /* !_ORBIS_SYSPROTO_H_ */
