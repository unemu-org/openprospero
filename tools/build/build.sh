#!/bin/sh
#
# Cross-build FreeBSD stable/15 world and the OPENPROSPERO kernel for amd64 or arm64
# from macOS or Linux using the upstream tools/build/make.py.
#
# Usage: tools/build/build.sh [--arch amd64|arm64] [--allow-cold] [world|kernel|all|kernel-toolchain|preflight]
# Defaults: amd64, all.
#   kernel-toolchain: the host tools buildkernel needs, for a kernel-only obj tree
#
# Environment:
#   FREEBSD_SRC        FreeBSD stable/15 checkout (default: ~/src/orbkit-dev/freebsd-src)
#   MAKEOBJDIRPREFIX   object directory (default: ~/src/orbkit-dev/obj)
#   JOBS               parallel jobs (default: number of CPUs)
#   LLVM_VERSION       LLVM major version matching the base compiler (default: 21)
#   LLVM_BINDIR        Linux only: cross toolchain bindir (default: /usr/lib/llvm-$LLVM_VERSION/bin
#                      on Debian/Ubuntu, /usr/lib/llvm$LLVM_VERSION/bin on Arch when that exists)
#   CLEAN=1            full clean build (default: incremental, -DWITHOUT_CLEAN via make.py)
#   OP_ALLOW_COLD=1    permit a FreeBSD-predicted cold world (~75 min on BC-250)
#   OP_CCACHE=1        use FreeBSD WITH_CCACHE_BUILD (default: off); requires ccache
#   CCACHE_DIR         persistent cache outside obj (default: ~/.cache/openprospero/ccache)
#   CCACHE_BASEDIR     source/obj common parent (default: parent of FREEBSD_SRC)
#   OP_PIN_OVERRIDE=1  build although FREEBSD_SRC is not at the commit in tools/pins (warning)
#   SOURCE_DATE_EPOCH  build date (default: the commit time of the pinned FreeBSD commit)
#   REPRODUCIBLE=0     build without WITH_REPRODUCIBLE_BUILD (default: 1)
#
# The build is reproducible (op-bmr.40): WITH_REPRODUCIBLE_BUILD, and SOURCE_DATE_EPOCH is the
# pinned commit's time unless the caller sets it (printed, with a warning when it differs).
#
set -eu

ARCH=amd64
what=
while [ "$#" -gt 0 ]; do
	case "$1" in
	--arch)
		[ "$#" -ge 2 ] || { echo "build.sh: --arch needs amd64 or arm64" >&2; exit 2; }
		ARCH=$2; shift 2 ;;
	--allow-cold) export OP_ALLOW_COLD=1; shift ;;
	world|kernel|all|kernel-toolchain|preflight)
		[ -z "$what" ] || { echo "build.sh: too many targets" >&2; exit 2; }
		what=$1; shift ;;
	*) echo "build.sh: unknown target '$1'" >&2; exit 2 ;;
	esac
done
what=${what:-all}
case "$ARCH" in
amd64) TARGET_ARCH=amd64; KERNCONF=OPENPROSPERO ;;
arm64) TARGET_ARCH=aarch64; KERNCONF=OPENPROSPERO_ARM64 ;;
*) echo "build.sh: unsupported architecture '$ARCH'" >&2; exit 2 ;;
esac

REPO=$(cd "$(dirname "$0")/../.." && pwd)
# Refuse a stale policy header or a policy for another firmware before building.
python3 "$REPO/tools/contracts/regmgr.py" check
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
# FreeBSD resolves SRCTOP physically; use the same path for the world stamp.
FREEBSD_SRC=$(cd "$FREEBSD_SRC" && pwd -P)
. "$REPO/tools/pins"
pin_check FreeBSD "$FREEBSD_SRC" "$FREEBSD_COMMIT"
source_date_epoch "$FREEBSD_SRC"
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
LLVM_VERSION=${LLVM_VERSION:-21}
export MAKEOBJDIRPREFIX
mkdir -p "$MAKEOBJDIRPREFIX"
MAKEOBJDIRPREFIX=$(cd "$MAKEOBJDIRPREFIX" && pwd -P)

case "$(uname -s)" in
Darwin)
	JOBS=${JOBS:-$(sysctl -n hw.ncpu)}
	# brew install llvm@21 lld@21 bmake; make.py finds lld@21 itself.
	TOOLCHAIN="--cross-toolchain=llvm@${LLVM_VERSION}"
	;;
Linux)
	JOBS=${JOBS:-$(nproc)}
	if [ -z "${LLVM_BINDIR:-}" ] && [ ! -d "/usr/lib/llvm-${LLVM_VERSION}/bin" ] &&
	    [ -d "/usr/lib/llvm${LLVM_VERSION}/bin" ]; then
		LLVM_BINDIR=/usr/lib/llvm${LLVM_VERSION}/bin	# Arch: pacman llvm21 clang21 lld21
	fi
	LLVM_BINDIR=${LLVM_BINDIR:-/usr/lib/llvm-${LLVM_VERSION}/bin}
	TOOLCHAIN="--cross-bindir=${LLVM_BINDIR}"
	;;
*)
	echo "unsupported host: $(uname -s)" >&2; exit 1 ;;
esac

# Apply and verify exactly the registered host and kernel patches (ADR-011).
freebsd_prepare "$FREEBSD_SRC" "$REPO/tools/build/patches"

# Reproducible build (op-bmr.40, stock FreeBSD knobs, ADR-010): WITH_REPRODUCIBLE_BUILD drops
# the build user, host and path from the kernel's version string and debug paths
# (sys/conf/newvers.sh, kern.post.mk, kmod.mk, bsd.debug.mk); the date comes from
# SOURCE_DATE_EPOCH. Explicit: kern.opts.mk lists it as off by default, the bsd.opts.mk
# default (on) is what a buildkernel uses today (research note m0-pin-sources). REPRODUCIBLE=0
# builds without it.
case "${REPRODUCIBLE:-1}" in
1) REPRODUCIBLE_ARG=-DWITH_REPRODUCIBLE_BUILD ;;
0) REPRODUCIBLE_ARG=-DWITHOUT_REPRODUCIBLE_BUILD ;;
*) echo "build.sh: REPRODUCIBLE must be 0 or 1, not '$REPRODUCIBLE'" >&2; exit 2 ;;
esac

CLEANARG="--no-clean"
[ "${CLEAN:-0}" = 1 ] && CLEANARG="--clean"

# Out-of-tree kernel modules from kernel/sys/modules, built and installed
# with the kernel (kern.post.mk LOCAL_MODULES; cross builds need
# WITH_LOCAL_MODULES).
LOCAL_MODULES=${LOCAL_MODULES:-orbis systrace_orbis opgpu}
# shellcheck disable=SC2086
module_check "$REPO" $LOCAL_MODULES || exit 2

# Use upstream ccache integration. FreeBSD otherwise looks in /usr/local/bin,
# so explicitly supply the Linux binary. Keep its persistent cache outside obj.
CCACHE_ARG=-DWITHOUT_CCACHE_BUILD
case "${OP_CCACHE:-0}" in
0) ;;
1)
	CCACHE_BIN=$(command -v ccache) || {
		echo "build.sh: OP_CCACHE_MISSING: install ccache (Arch: sudo pacman -S --needed ccache)" >&2
		exit 2
	}
	CCACHE_DIR=${CCACHE_DIR:-$HOME/.cache/openprospero/ccache}
	mkdir -p "$CCACHE_DIR"
	CCACHE_DIR=$(cd "$CCACHE_DIR" && pwd -P)
	case "$CCACHE_DIR/" in
	"$MAKEOBJDIRPREFIX/"*) echo "build.sh: CCACHE_DIR must be outside MAKEOBJDIRPREFIX" >&2; exit 2 ;;
	esac
	# Cover both source and obj/sysroot paths, as bsd.compiler.mk recommends.
	# Reproducible FreeBSD flags already map source and debug object paths.
	CCACHE_BASEDIR=${CCACHE_BASEDIR:-$(dirname "$FREEBSD_SRC")}
	CCACHE_COMPILERCHECK=${CCACHE_COMPILERCHECK:-content}
	export CCACHE_DIR CCACHE_BASEDIR CCACHE_COMPILERCHECK
	CCACHE_ARG=-DWITH_CCACHE_BUILD
	;;
*) echo "build.sh: OP_CCACHE must be 0 or 1" >&2; exit 2 ;;
esac

# The driver guards/records buildworld. FreeBSD's incremental buildkernel
# already builds the local orbis/sce/prospero modules, with their dependencies.
# shellcheck disable=SC2086
exec python3 -B "$REPO/tools/build/world-state.py" \
	--repo "$REPO" --src "$FREEBSD_SRC" \
	--objtop "$MAKEOBJDIRPREFIX$FREEBSD_SRC/$ARCH.$TARGET_ARCH" \
	--arch "$ARCH" --patches "$(freebsd_patches)" --what "$what" -- \
	python3 "$FREEBSD_SRC/tools/build/make.py" $TOOLCHAIN $CLEANARG \
	    -j"$JOBS" \
	    -DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP \
	    ${REPRODUCIBLE_ARG} "$CCACHE_ARG" ${CCACHE_BIN:+CCACHE_BIN="$CCACHE_BIN"} \
	    TARGET="$ARCH" TARGET_ARCH="$TARGET_ARCH" \
	    KERNCONF="$KERNCONF" KERNCONFDIR="$REPO/kernel/conf" \
	    -DWITH_LOCAL_MODULES LOCAL_MODULES_DIR="$REPO/kernel/sys/modules" \
	    LOCAL_MODULES="$LOCAL_MODULES"
