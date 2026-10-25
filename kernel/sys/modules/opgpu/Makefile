# opgpu(4): guest side of the OpenProspero GPU virtio transport (chapter 09).

.PATH:		${.CURDIR}/../../dev/virtio/opgpu

KMOD=		opgpu
SRCS=		opgpu.c
SRCS+=		virtio_bus_if.h virtio_if.h
SRCS+=		bus_if.h device_if.h
CFLAGS+=	-I${.CURDIR}/../..

.include <bsd.kmod.mk>
