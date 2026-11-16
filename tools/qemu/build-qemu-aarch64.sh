#!/bin/sh
# S32 P1 spike; never merged as target code. No FreeBSD source changes.
# Usage: tools/qemu/build-qemu-aarch64.sh
# Environment: QEMU_SRC, QEMU_PREFIX, JOBS, OP_PIN_OVERRIDE as in build-qemu-macos.sh.
# Defaults: ~/src/orbkit-dev/qemu-src, ~/src/orbkit-dev/qemu-aarch64.
# QEMU_EXTRA may name QEMU_OPTIONAL_PATCHES from tools/pins (default: none).
# The spike patch lives in patches/arm64 so the unchanged amd64 patch registry
# remains exact. M7a must register/review it before porting this tooling.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../pins"
[ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || {
	echo "build-qemu-aarch64: requires an Apple Silicon macOS host" >&2; exit 1;
}
QEMU_SRC=${QEMU_SRC:-$HOME/src/orbkit-dev/qemu-src}
QEMU_PREFIX=${QEMU_PREFIX:-$HOME/src/orbkit-dev/qemu-aarch64}
QEMU_EXTRA=${QEMU_EXTRA:-}
JOBS=${JOBS:-$(sysctl -n hw.ncpu)}
for t in git ninja meson pkg-config "${CC:-cc}"; do
	command -v "$t" >/dev/null || { echo "build-qemu-aarch64: missing $t" >&2; exit 1; }
done
# Compile only: do not create a VM. Refuse SDKs without the documented API.
"${CC:-cc}" -Werror -fsyntax-only -x c - <<'EOT'
#include <Hypervisor/Hypervisor.h>
void probe(hv_vcpu_t vcpu) {
    if (__builtin_available(macOS 15.0, *)) {
        uint64_t value;
        (void)hv_vcpu_set_sys_reg(vcpu, HV_SYS_REG_ACTLR_EL1, 1ULL << 1);
        (void)hv_vcpu_get_sys_reg(vcpu, HV_SYS_REG_ACTLR_EL1, &value);
    }
}
EOT

if [ ! -d "$QEMU_SRC/.git" ] && [ ! -f "$QEMU_SRC/.git" ]; then
	git clone --depth 1 --branch "$QEMU_TAG" "$QEMU_URL" "$QEMU_SRC"
fi
pin_check "QEMU $QEMU_TAG" "$QEMU_SRC" "$QEMU_COMMIT"
# shellcheck disable=SC2086
patch_dir_check "$HERE/patches" $QEMU_PATCHES $QEMU_OPTIONAL_PATCHES
patch_dir_check "$HERE/patches/arm64" hvf-tso
patches="$HERE/patches/vhost-user-kick-pipe.patch"
for name in $QEMU_EXTRA; do
	case " $QEMU_OPTIONAL_PATCHES " in
	*" $name "*) patches="$patches $HERE/patches/$name.patch" ;;
	*) echo "build-qemu-aarch64: unknown QEMU_EXTRA '$name' (tools/pins)" >&2; exit 2 ;;
	esac
done
# Paths in this list must be single shell words, as in the existing QEMU builder.
case "$HERE" in *[[:space:]]*) echo "build-qemu-aarch64: repository path contains whitespace" >&2; exit 2 ;; esac
patches="$patches $HERE/patches/arm64/hvf-tso.patch"

# Compare source contents with HEAD plus only the requested, already-applied
# patches in a temporary index. Never reset or reverse someone else's changes.
idx=$(mktemp "${TMPDIR:-/tmp}/op-qemu-arm64-index.XXXXXX")
rm -f "$idx"
trap 'rm -f "$idx"' EXIT HUP INT TERM
GIT_INDEX_FILE=$idx git -C "$QEMU_SRC" read-tree HEAD
pending=
for p in $patches; do
	if git -C "$QEMU_SRC" apply --reverse --check "$p" 2>/dev/null; then
		GIT_INDEX_FILE=$idx git -C "$QEMU_SRC" apply --cached "$p"
	else
		pending="$pending $p"
	fi
done
if ! GIT_INDEX_FILE=$idx git -C "$QEMU_SRC" diff --quiet; then
	echo "build-qemu-aarch64: source differs from the pin plus requested patches; refusing to touch it" >&2
	exit 1
fi
# Build directories are untracked in the pinned tree; other untracked source
# could shadow headers, so refuse it. Ignored build products remain permitted.
extra=$(git -C "$QEMU_SRC" ls-files --others --exclude-standard | sed '/^build[^/]*\//d')
[ -z "$extra" ] || { echo "build-qemu-aarch64: untracked source files: $extra" >&2; exit 1; }
# Check the entire desired patch set before changing the working tree.
for p in $pending; do
	GIT_INDEX_FILE=$idx git -C "$QEMU_SRC" apply --cached "$p"
done
for p in $pending; do
	git -C "$QEMU_SRC" apply "$p"
done

BUILD=$QEMU_SRC/build-$(basename "$QEMU_PREFIX")
mkdir -p "$BUILD"
cd "$BUILD"
# Always reconfigure: a pre-existing build.ninja may have different options.
# READ: QEMU hw/display/apple-gfx.m uses PGTask_t, removed in the macOS 27 SDK;
# --disable-pvg reproduces the supervisor's MEASURED 2026-11-04 build workaround.
../configure --prefix="$QEMU_PREFIX" --target-list=aarch64-softmmu \
    --enable-vhost-user --disable-vhost-net --enable-slirp \
    --disable-pvg --disable-docs --disable-werror
make -j"$JOBS"
make install
echo "build-qemu-aarch64: pin $QEMU_COMMIT + kick-pipe${QEMU_EXTRA:+ + $QEMU_EXTRA} + hvf-tso -> $QEMU_PREFIX"
