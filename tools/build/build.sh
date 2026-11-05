#!/bin/sh
#
# Cross-build FreeBSD stable/15 world and the OPENPROSPERO kernel for amd64 or arm64
# from macOS or Linux using the upstream tools/build/make.py.
#
# Usage: tools/build/build.sh [--arch amd64|arm64] [world|kernel|all|kernel-toolchain]
# Defaults: amd64, all.
#   kernel-toolchain: the host tools buildkernel needs, for a kernel-only obj tree
#
# Environment:
#   FREEBSD_SRC        FreeBSD stable/15 checkout (default: ~/src/orbkit-dev/freebsd-src)
#   MAKEOBJDIRPREFIX   object directory (default: ~/src/orbkit-dev/obj)
#   JOBS               parallel jobs (default: number of CPUs)
#   LLVM_VERSION       LLVM major version matching the base compiler (default: 21)
#   LLVM_BINDIR        Linux only: cross toolchain bindir (default: /usr/lib/llvm-$LLVM_VERSION/bin)
#   CLEAN=1            full clean build (default: incremental, -DWITHOUT_CLEAN via make.py)
#   OP_PIN_OVERRIDE=1  build although FREEBSD_SRC is not at the commit in tools/pins (warning)
#   SOURCE_DATE_EPOCH  build date (default: the commit time of the pinned FreeBSD commit)
#   REPRODUCIBLE=0     build without WITH_REPRODUCIBLE_BUILD (default: 1)
#
# The build is reproducible (op-bmr.40): WITH_REPRODUCIBLE_BUILD, and SOURCE_DATE_EPOCH is the
# pinned commit's time unless the caller sets it (printed, with a warning when it differs).
#
set -eu

ARCH=amd64
if [ "${1:-}" = --arch ]; then
	[ "$#" -ge 2 ] || { echo "build.sh: --arch needs amd64 or arm64" >&2; exit 2; }
	ARCH=$2; shift 2
fi
case "$ARCH" in
amd64) TARGET_ARCH=amd64; KERNCONF=OPENPROSPERO ;;
arm64) TARGET_ARCH=aarch64; KERNCONF=OPENPROSPERO_ARM64 ;;
*) echo "build.sh: unsupported architecture '$ARCH'" >&2; exit 2 ;;
esac

REPO=$(cd "$(dirname "$0")/../.." && pwd)
# Refuse a stale policy header or a policy for another firmware before building.
python3 "$REPO/tools/contracts/regmgr.py" check
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
. "$REPO/tools/pins"
pin_check FreeBSD "$FREEBSD_SRC" "$FREEBSD_COMMIT"
source_date_epoch "$FREEBSD_SRC"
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

# Changes to the FreeBSD tree: the patches FREEBSD_PATCHES in tools/pins names (see
# tools/build/patches/README). macos-* patches are host workarounds applied only on macOS; the
# others are kernel hooks applied everywhere. Idempotent: an applied patch is skipped. Then the
# tree must be the pinned commit plus exactly these patches (freebsd_tree_check, tools/pins).
PATCHES=$REPO/tools/build/patches
# shellcheck disable=SC2086
patch_dir_check "$PATCHES" $FREEBSD_PATCHES
for n in $(freebsd_patches); do
	p=$PATCHES/$n.patch
	if git -C "$FREEBSD_SRC" apply --check "$p" 2>/dev/null; then
		echo "==> applying $n"
		git -C "$FREEBSD_SRC" apply "$p"
	elif ! git -C "$FREEBSD_SRC" apply --check -R "$p" 2>/dev/null; then
		echo "patch error: $p neither applies nor is applied" >&2; exit 1
	fi
done
freebsd_tree_check "$FREEBSD_SRC" "$PATCHES"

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

# WITH_DISK_IMAGE_TOOLS_BOOTSTRAP: build host makefs/mkimg/etdump in the
# bootstrap stage; tools/build/mkimage.sh needs them on non-FreeBSD hosts.
mk() {
	python3 "$FREEBSD_SRC/tools/build/make.py" $TOOLCHAIN $CLEANARG \
	    -j"$JOBS" \
	    -DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP \
	    ${REPRODUCIBLE_ARG} \
	    TARGET="$ARCH" TARGET_ARCH="$TARGET_ARCH" \
	    KERNCONF="$KERNCONF" KERNCONFDIR="$REPO/kernel/conf" \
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
kernel-toolchain) step kernel-toolchain kernel-toolchain ;;
all)    step buildworld buildworld; step buildkernel buildkernel ;;
*)      echo "usage: $0 [--arch amd64|arm64] [world|kernel|all|kernel-toolchain]" >&2; exit 1 ;;
esac
