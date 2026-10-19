/*
 * System call numbers.
 *
 * DO NOT EDIT-- this file is automatically @generated.
 */

#define	ORBIS_SYS__exit	1
#define	ORBIS_SYS_write	4
#define	ORBIS_SYS_close	6
#define	ORBIS_SYS_orbis_munmap	73
#define	ORBIS_SYS_orbis_mprotect	74
#define	ORBIS_SYS_orbis_sysarch	165
#define	ORBIS_SYS_orbis_sysctl	202
#define	ORBIS_SYS_orbis_clock_gettime	232
#define	ORBIS_SYS_orbis_clock_getres	234
#define	ORBIS_SYS_kqueue	362
#define	ORBIS_SYS_orbis_kevent	363
#define	ORBIS_SYS_orbis_mmap	477
#define	ORBIS_SYS_dynlib_dlsym	591
#define	ORBIS_SYS_dynlib_get_list	592
#define	ORBIS_SYS_dynlib_load_prx	594
#define	ORBIS_SYS_dynlib_unload_prx	595
#define	ORBIS_SYS_dynlib_do_copy_relocations	596
#define	ORBIS_SYS_dynlib_get_proc_param	598
#define	ORBIS_SYS_dynlib_process_needed_and_relocate	599
#define	ORBIS_SYS_orbis_mdbg_service	601
#define	ORBIS_SYS_dynlib_get_info_ex	608
#define	ORBIS_SYS_dynlib_get_obj_member	649
#define	ORBIS_SYS_dynlib_get_list2	659
#define	ORBIS_SYS_MAXSYSCALL	1024
