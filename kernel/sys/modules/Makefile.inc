# Included by every module here through bsd.init.mk (stock: a module's ../Makefile.inc), before
# kmod.mk.
#
# Reproducible builds (op-bmr.40): kmod.mk maps SYSDIR, the kernel build directory and the
# module's .OBJDIR out of __FILE__ and the debug data with -ffile-prefix-map, but not this
# repository's kernel/sys, which the modules here compile from. The same flag maps it to a
# fixed path, named after FreeBSD's /usr/src/sys, so that a panic message still says which
# tree a file is from. MK_REPRODUCIBLE_BUILD is set by bsd.opts.mk at this point, and
# kern.opts.mk keeps the value (an option already set is not set again).
#
# ${.CURDIR:H:H} is kernel/sys because bsd.init.mk includes this file only for a module that is
# a direct child of this directory; tools/build/build.sh refuses any other LOCAL_MODULES entry.
.if ${MK_REPRODUCIBLE_BUILD} != "no"
CFLAGS+=	-ffile-prefix-map=${.CURDIR:H:H}=/usr/src/openprospero/kernel/sys
.endif
