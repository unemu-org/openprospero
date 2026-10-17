#!/bin/sh
#
# Cross-build FreeBSD stable/15 world and the OPENPROSPERO kernel for amd64
# from macOS or Linux using the upstream tools/build/make.py.
#
# Usage: tools/build/build.sh [world|kernel|all]   (default: all)
#
# Environment:
#   FREEBSD_SRC        FreeBSD stable/15 checkout (default: ~/src/orbkit-dev/freebsd-src)
#   MAKEOBJDIRPREFIX   object directory (default: ~/src/orbkit-dev/obj)
#   JOBS               parallel jobs (default: number of CPUs)
#   LLVM_VERSION       LLVM major version matching the base compiler (default: 21)
#   LLVM_BINDIR        Linux only: cross toolchain bindir (default: /usr/lib/llvm-$LLVM_VERSION/bin)
#   CLEAN=1            full clean build (default: incremental, -DWITHOUT_CLEAN via make.py)
#
set -eu

REPO=$(cd "$(dirname "$0")/../.." && pwd)
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
LLVM_VERSION=${LLVM_VERSION:-21}
export MAKEOBJDIRPREFIX
mkdir -p "$MAKEOBJDIRPREFIX"

case "$(uname -s)" in
Darwin)
	JOBS=${JOBS:-$(sysctl -n hw.ncpu)}
	# brew install llvm@21 lld@21 bmake; make.py finds lld@21 itself.
	TOOLCHAIN="--cross-toolchain=llvm@${LLVM_VERSION}"
	;;
Linux)
	JOBS=${JOBS:-$(nproc)}
	LLVM_BINDIR=${LLVM_BINDIR:-/usr/lib/llvm-${LLVM_VERSION}/bin}
	TOOLCHAIN="--cross-bindir=${LLVM_BINDIR}"
	;;
*)
	echo "unsupported host: $(uname -s)" >&2; exit 1 ;;
esac

# Changes to the FreeBSD tree (see tools/build/patches/README). macos-*
# patches are host workarounds applied only on macOS; the others are kernel
# hooks applied everywhere. Idempotent: an applied patch is skipped.
for p in "$REPO"/tools/build/patches/*.patch; do
	case "$(basename "$p")" in
	macos-*) [ "$(uname -s)" = Darwin ] || continue ;;
	esac
	if git -C "$FREEBSD_SRC" apply --check "$p" 2>/dev/null; then
		echo "==> applying $(basename "$p")"
		git -C "$FREEBSD_SRC" apply "$p"
	elif ! git -C "$FREEBSD_SRC" apply --check -R "$p" 2>/dev/null; then
		echo "patch $p neither applies nor is applied" >&2; exit 1
	fi
done

CLEANARG="--no-clean"
[ "${CLEAN:-0}" = 1 ] && CLEANARG="--clean"

# Out-of-tree kernel modules from kernel/sys/modules, built and installed
# with the kernel (kern.post.mk LOCAL_MODULES; cross builds need
# WITH_LOCAL_MODULES).
LOCAL_MODULES=${LOCAL_MODULES:-orbis systrace_orbis opgpu}

# WITH_DISK_IMAGE_TOOLS_BOOTSTRAP: build host makefs/mkimg/etdump in the
# bootstrap stage; tools/build/mkimage.sh needs them on non-FreeBSD hosts.
mk() {
	python3 "$FREEBSD_SRC/tools/build/make.py" $TOOLCHAIN $CLEANARG \
	    -j"$JOBS" \
	    -DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP \
	    TARGET=amd64 TARGET_ARCH=amd64 \
	    KERNCONF=OPENPROSPERO KERNCONFDIR="$REPO/kernel/conf" \
	    -DWITH_LOCAL_MODULES LOCAL_MODULES_DIR="$REPO/kernel/sys/modules" \
	    LOCAL_MODULES="$LOCAL_MODULES" \
	    "$@"
}

step() {
	echo "==> $1 started $(date '+%F %T')"
	_t0=$(date +%s)
	shift
	mk "$@"
	echo "==> done in $(( $(date +%s) - _t0 )) s"
}

what=${1:-all}
case "$what" in
world)  step buildworld buildworld ;;
kernel) step buildkernel buildkernel ;;
all)    step buildworld buildworld; step buildkernel buildkernel ;;
*)      echo "usage: $0 [world|kernel|all]" >&2; exit 1 ;;
esac
