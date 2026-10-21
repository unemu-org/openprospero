/*
 * System call numbers.
 *
 * DO NOT EDIT-- this file is automatically @generated.
 */

#define	ORBIS_SYS__exit	1
#define	ORBIS_SYS_read	3
#define	ORBIS_SYS_write	4
#define	ORBIS_SYS_open	5
#define	ORBIS_SYS_close	6
#define	ORBIS_SYS_getpid	20
#define	ORBIS_SYS_orbis_ioctl	54
#define	ORBIS_SYS_orbis_munmap	73
#define	ORBIS_SYS_orbis_mprotect	74
#define	ORBIS_SYS_writev	121
#define	ORBIS_SYS_orbis_sysarch	165
#define	ORBIS_SYS_orbis_sysctl	202
#define	ORBIS_SYS_orbis_clock_gettime	232
#define	ORBIS_SYS_orbis_clock_getres	234
#define	ORBIS_SYS_nanosleep	240
#define	ORBIS_SYS_issetugid	253
#define	ORBIS_SYS_sched_yield	331
#define	ORBIS_SYS_sigprocmask	340
#define	ORBIS_SYS_kqueue	362
#define	ORBIS_SYS_orbis_kevent	363
#define	ORBIS_SYS_sigaction	416
#define	ORBIS_SYS_thr_exit	431
#define	ORBIS_SYS_thr_self	432
#define	ORBIS_SYS_orbis_thr_kill	433
#define	ORBIS_SYS_freebsd10__umtx_lock	434
#define	ORBIS_SYS_freebsd10__umtx_unlock	435
#define	ORBIS_SYS_thr_new	455
#define	ORBIS_SYS_orbis_thr_set_name	464
#define	ORBIS_SYS_rtprio_thread	466
#define	ORBIS_SYS_orbis_mmap	477
#define	ORBIS_SYS_lseek	478
#define	ORBIS_SYS_freebsd12_shm_open	482
#define	ORBIS_SYS_cpuset_getaffinity	487
#define	ORBIS_SYS_orbis_namedobj_create	557
#define	ORBIS_SYS_orbis_namedobj_delete	558
#define	ORBIS_SYS_orbis_is_in_sandbox	585
#define	ORBIS_SYS_orbis_dmem_container	586
#define	ORBIS_SYS_orbis_get_authinfo	587
#define	ORBIS_SYS_orbis_mname	588
#define	ORBIS_SYS_dynlib_dlsym	591
#define	ORBIS_SYS_dynlib_get_list	592
#define	ORBIS_SYS_dynlib_get_info	593
#define	ORBIS_SYS_dynlib_load_prx	594
#define	ORBIS_SYS_dynlib_unload_prx	595
#define	ORBIS_SYS_dynlib_do_copy_relocations	596
#define	ORBIS_SYS_dynlib_get_proc_param	598
#define	ORBIS_SYS_dynlib_process_needed_and_relocate	599
#define	ORBIS_SYS_orbis_mdbg_service	601
#define	ORBIS_SYS_orbis_randomized_path	602
#define	ORBIS_SYS_dynlib_get_info_ex	608
#define	ORBIS_SYS_orbis_budget_get_ptype	610
#define	ORBIS_SYS_orbis_ipmimgr_call	622
#define	ORBIS_SYS_dynlib_get_obj_member	649
#define	ORBIS_SYS_dynlib_get_list2	659
#define	ORBIS_SYS_MAXSYSCALL	1024
