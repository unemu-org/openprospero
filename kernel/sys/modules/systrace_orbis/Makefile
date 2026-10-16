# DTrace systrace provider for the Orbis personality: the upstream
# systrace.c, pointed at orbis_systrace.h (needs the SYSTRACE_ABI_HEADER
# hook, tools/build/patches/systrace-abi-header.patch).

SYSDIR?=	${SRCTOP}/sys

.PATH:		${SYSDIR}/cddl/dev/systrace

KMOD=		systrace_orbis
SRCS=		systrace.c
SRCS+=		vnode_if.h

CFLAGS+=	${OPENZFS_CFLAGS}
CFLAGS+=	-I${.CURDIR}/../..
CFLAGS+=	-DSYSTRACE_ABI_HEADER="<compat/orbis/orbis_systrace.h>"

.include <bsd.kmod.mk>

CFLAGS+=	-include ${SYSDIR}/cddl/compat/opensolaris/sys/debug_compat.h
