# Orbis personality and the shared Sony pieces it needs (sys/compat/sce),
# built out of tree as a LOCAL_MODULES entry of buildkernel
# (tools/build/build.sh sets LOCAL_MODULES_DIR to this tree).
#
# Both personalities share this module and one SCE lifecycle owner.

.PATH:	${.CURDIR}/../../compat/orbis ${.CURDIR}/../../compat/sce

.PATH:	${.CURDIR}/../../compat/orbis/dev/gc ${.CURDIR}/../../compat/orbis/dev/dce

.PATH:	${.CURDIR}/../../compat/orbis/dev/uvd ${.CURDIR}/../../compat/orbis/dev/vce
.PATH:	${.CURDIR}/../../compat/orbis/dev/ajm

KMOD=	orbis
SRCS=	orbis_sysvec.c orbis_misc.c orbis_sysent.c orbis_syscalls.c
SRCS+=	orbis_socket.c
.if ${MACHINE_CPUARCH} == "amd64"
.PATH: ${.CURDIR}/../../compat/prospero
SRCS+= prospero_sysvec.c prospero_sysent.c
.endif
# XI guest-state adapters are shared. Host signal transport is MD.
SRCS+= orbis_signal.c sce_xi_exec.c sce_xi.c sce_xi_decode.c sce_xi_signal.c sce_xi_trap.c
.if ${MACHINE_CPUARCH} == "amd64"
SRCS+= sce_xi_host_signal.c
.elif ${MACHINE_CPUARCH} == "aarch64"
SRCS+= sce_xi_host_signal_arm64.c
.else
.error orbis: unsupported MACHINE_CPUARCH ${MACHINE_CPUARCH}
.endif
SRCS+=	imgact_sce.c sce_mdbg.c sce_dynlib.c sce_dynlib_sys.c sce_vm.c sce_dbg.c
SRCS+=	sce_mincore.c
SRCS+=	sce_event.c sce_priv.c sce_clock.c sce_image.c sce_sysctl.c
SRCS+=	sce_namedobj.c sce_dmem.c sce_dmem_batch.c sce_authinfo.c sce_ipmi.c sce_evf.c sce_sema.c
SRCS+=	sce_start.c sce_dipsw.c sce_metadbg.c sce_av.c sce_scanin.c sce_blockpool.c
SRCS+=	sce_net.c sce_socket.c sce_fork.c sce_umtx.c sce_cpuset.c sce_thread.c sce_budget.c
SRCS+=	sce_netif.c
SRCS+=	sce_launch.c sce_rng.c sce_sbl_srv.c sce_lvd.c sce_pfsctl.c sce_ufs_mkfs.c
SRCS+=	sce_rdup.c
SRCS+=	sce_fs.c
SRCS+=	sce_file.c
.PATH:	${.CURDIR}/../../fs/devfs
SRCS+=	sce_tempdata.c sce_tempdata_devfs.c
SRCS+=	sce_audio.c
SRCS+=	sce_mount.c
SRCS+=	sce_sandbox.c
SRCS+=	sce_process.c
SRCS+=	sce_thread_suspend.c
SRCS+=	sce_proc_info.c sce_timezone.c
SRCS+=	sce_sshot.c
SRCS+=	sce_hmd.c
SRCS+=	sce_npdrm.c sce_icc.c sce_devact.c sce_hid.c sce_mbus.c
SRCS+=	graphics.c gc.c gbase.c dce.c sce_vm_query.c codec.c uvd.c vce.c
SRCS+=	ajm.c sce_shm.c
SRCS+=	gc_exec.c gc_queue.c dce_exec.c
SRCS+=	sce_regmgr.c sce_regmgr_store.c
SRCS+=	sce_dynlib_bind.c
SRCS+=	sce_dynlib_plt.c
SRCS+=	opt_kdtrace.h opt_capsicum.h vnode_if.h

# <compat/orbis/...> and <compat/sce/...> resolve to this repository.
CFLAGS+=	-I${.CURDIR}/../..

.include <bsd.kmod.mk>
