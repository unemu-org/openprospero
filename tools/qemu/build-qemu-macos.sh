#!/bin/sh
#
# Build the pinned QEMU with vhost-user for macOS (op-bmr.8, S09, chapter 09, ADR-011).
#
# Homebrew's QEMU has no vhost-user devices (meson turns vhost-user off on non-Linux hosts), and
# stock QEMU fails to start a vhost-user device on macOS because the injected kick is written to the
# read end of a pipe. This script builds the pinned release with --enable-vhost-user and one patch
# from tools/qemu/patches/.
#
# Usage: tools/qemu/build-qemu-macos.sh
# Environment:
#   QEMU_SRC     source checkout (default: ~/src/orbkit-dev/qemu-src; cloned if missing)
#   QEMU_PREFIX  install prefix (default: ~/src/orbkit-dev/qemu-vhost)
#   QEMU_TARGET  x86_64 (default) or aarch64 (default prefix: ~/src/orbkit-dev/qemu-aarch64)
#   QEMU_PATCH   kick-pipe (default, the ADR-011 patch) or upstream (the fix proposed upstream)
#   QEMU_EXTRA   further patches from tools/qemu/patches/ by name, space-separated (default: none),
#                e.g. QEMU_EXTRA=vhost-user-base-reconnect (op-5ry.34; not in ADR-011)
#   JOBS         parallel jobs (default: hw.ncpu)
#   OP_PIN_OVERRIDE=1  build although QEMU_SRC is not at the commit in tools/pins (warning)
# Needs (Homebrew): git ninja meson pkg-config glib pixman libslirp.
#
# The checkout is never reset: a tree with changes other than our patch makes the script stop.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
# QEMU_TAG, QEMU_COMMIT, QEMU_URL and the patch names (op-bmr.40).
. "$HERE/../pins"
QEMU_SRC=${QEMU_SRC:-$HOME/src/orbkit-dev/qemu-src}
QEMU_TARGET=${QEMU_TARGET:-x86_64}
case "$QEMU_TARGET" in
x86_64) QEMU_PREFIX=${QEMU_PREFIX:-$HOME/src/orbkit-dev/qemu-vhost}; CONFIGURE_EXTRA= ;;
aarch64) QEMU_PREFIX=${QEMU_PREFIX:-$HOME/src/orbkit-dev/qemu-aarch64}; CONFIGURE_EXTRA=--disable-pvg ;;
*) echo "build-qemu-macos: QEMU_TARGET must be x86_64 or aarch64" >&2; exit 2 ;;
esac
QEMU_BINARY=$QEMU_PREFIX/bin/qemu-system-$QEMU_TARGET
QEMU_PATCH=${QEMU_PATCH:-kick-pipe}
JOBS=${JOBS:-$(sysctl -n hw.ncpu 2>/dev/null || echo 4)}
QEMU_EXTRA=${QEMU_EXTRA:-}

case "$QEMU_PATCH" in
kick-pipe) PATCH=$HERE/patches/vhost-user-kick-pipe.patch;  OTHER=$HERE/patches/upstream/0001-vhost-user-inject-kick-through-the-notifier.patch ;;
upstream)  PATCH=$HERE/patches/upstream/0001-vhost-user-inject-kick-through-the-notifier.patch; OTHER=$HERE/patches/vhost-user-kick-pipe.patch ;;
*) echo "build-qemu-macos: QEMU_PATCH must be kick-pipe or upstream" >&2; exit 2 ;;
esac

for t in git ninja meson pkg-config; do
	command -v "$t" >/dev/null || { echo "build-qemu-macos: missing $t (brew install $t)" >&2; exit 1; }
done

if [ ! -d "$QEMU_SRC/.git" ]; then
	git clone --depth 1 --branch "$QEMU_TAG" "$QEMU_URL" "$QEMU_SRC"
fi
pin_check "QEMU $QEMU_TAG" "$QEMU_SRC" "$QEMU_COMMIT" || exit 1

# Only patches named in tools/pins (QEMU_PATCHES, QEMU_OPTIONAL_PATCHES); QEMU_EXTRA takes
# optional ones only (op-bmr.40).
# shellcheck disable=SC2086
patch_dir_check "$HERE/patches" $QEMU_PATCHES $QEMU_OPTIONAL_PATCHES || exit 1
for name in $QEMU_EXTRA; do
	case " $QEMU_OPTIONAL_PATCHES " in
	*" $name "*) ;;
	*) echo "build-qemu-macos: QEMU_EXTRA names $name, not in QEMU_OPTIONAL_PATCHES (tools/pins)" >&2
	   exit 2 ;;
	esac
done

# Extra patches not asked for this time come out first, so the tree holds only what is wanted.
for name in $QEMU_OPTIONAL_PATCHES; do
	x=$HERE/patches/$name.patch
	case " $QEMU_EXTRA " in *" $name "*) continue ;; esac
	if git -C "$QEMU_SRC" apply --reverse --check "$x" 2>/dev/null; then
		echo "build-qemu-macos: reverting $name"
		git -C "$QEMU_SRC" apply --reverse "$x"
	fi
done
for name in $QEMU_EXTRA; do
	x=$HERE/patches/$name.patch
	if git -C "$QEMU_SRC" apply --reverse --check "$x" 2>/dev/null; then
		git -C "$QEMU_SRC" apply --reverse "$x"	# re-applied after the base patch below
	fi
done

# Exactly one of the two patches may be applied; switch if the other one is in the tree.
if git -C "$QEMU_SRC" apply --reverse --check "$OTHER" 2>/dev/null; then
	echo "build-qemu-macos: reverting $(basename "$OTHER")"
	git -C "$QEMU_SRC" apply --reverse "$OTHER"
fi
if git -C "$QEMU_SRC" apply --reverse --check "$PATCH" 2>/dev/null; then
	echo "build-qemu-macos: $(basename "$PATCH") already applied"
else
	if ! git -C "$QEMU_SRC" diff --quiet; then
		echo "build-qemu-macos: $QEMU_SRC has other local changes; refusing to touch it" >&2
		git -C "$QEMU_SRC" diff --stat >&2
		exit 1
	fi
	git -C "$QEMU_SRC" apply "$PATCH"
	echo "build-qemu-macos: applied $(basename "$PATCH")"
fi

for name in $QEMU_EXTRA; do
	git -C "$QEMU_SRC" apply "$HERE/patches/$name.patch"
	echo "build-qemu-macos: applied $name"
done

# One build directory per prefix, so builds with different patch sets can live side by side.
BUILD=$QEMU_SRC/build-$(basename "$QEMU_PREFIX")
mkdir -p "$BUILD"
cd "$BUILD"
if [ ! -f build.ninja ]; then
	# shellcheck disable=SC2086
	../configure --prefix="$QEMU_PREFIX" --target-list="$QEMU_TARGET-softmmu" \
	    --enable-vhost-user --disable-vhost-net --enable-slirp --disable-docs --disable-werror $CONFIGURE_EXTRA
fi
make -j"$JOBS"
make install
"$QEMU_BINARY" --version | head -1
"$QEMU_BINARY" -device help 2>/dev/null | grep -q vhost-user-test-device-pci ||
	{ echo "build-qemu-macos: vhost-user-test-device-pci missing from the build" >&2; exit 1; }
if [ "$QEMU_TARGET" = aarch64 ]; then
	"$QEMU_BINARY" -accel help | grep -qx hvf ||
	    { echo "build-qemu-macos: hvf missing from the build" >&2; exit 1; }
fi
echo "build-qemu-macos: ok ($QEMU_PATCH${QEMU_EXTRA:+ + $QEMU_EXTRA}) -> $QEMU_PREFIX"
