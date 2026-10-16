# Orbis personality, built out of tree as a LOCAL_MODULES entry of
# buildkernel (tools/build/build.sh sets LOCAL_MODULES_DIR to this tree).

.PATH:	${.CURDIR}/../../compat/orbis

KMOD=	orbis
SRCS=	orbis_sysvec.c orbis_sysent.c orbis_syscalls.c
SRCS+=	opt_kdtrace.h vnode_if.h

# <compat/orbis/...> resolves to this repository, not the FreeBSD tree.
CFLAGS+=	-I${.CURDIR}/../..

.include <bsd.kmod.mk>
