# Test-only producer, selected explicitly by the private S32 arm64 recipe.
# Never add this module to the default production LOCAL_MODULES list.
.PATH:	${.CURDIR}/../../../../tests/orbis/kmod

KMOD=	s24_pad_test
SRCS=	s24_pad_test.c
CFLAGS+=	-I${.CURDIR}/../..

.include <bsd.kmod.mk>
