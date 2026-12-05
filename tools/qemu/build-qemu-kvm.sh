#!/bin/sh
# Isolated opt-in QEMU build for opgpu guest-write tracking. Never edits QEMU_SRC.
# Linux dependencies: git, python3, meson, ninja, pkg-config, glib2, pixman, libslirp.
# QEMU_SRC must be a pristine checkout at tools/pins QEMU_KVM_TAG.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
. "$HERE/../pins"
[ "$(uname -s)/$(uname -m)" = Linux/x86_64 ] || {
    echo 'build-qemu-kvm: requires Linux x86_64' >&2; exit 2;
}
QEMU_SRC=${QEMU_SRC:?set QEMU_SRC to a pristine pinned QEMU checkout}
WT_ROOT=${WT_ROOT:-$HOME/src/orbkit-dev/qemu-write-tracker}
JOBS=${JOBS:-4}
PATCH=$HERE/patches/linux/opgpu-write-tracker.patch
TAG=$QEMU_KVM_TAG
[ "$TAG" = v11.1.4 ] || {
    echo 'build-qemu-kvm: rebase and requalify the carried patch for the new pin' >&2; exit 1;
}
COMMIT=$(git -C "$QEMU_SRC" rev-parse "$TAG^{commit}")
[ "$(git -C "$QEMU_SRC" rev-parse HEAD)" = "$COMMIT" ] &&
[ "$(cat "$QEMU_SRC/VERSION")" = "${TAG#v}" ] &&
[ -z "$(git -C "$QEMU_SRC" status --porcelain --untracked-files=all)" ] || {
    echo "build-qemu-kvm: QEMU_SRC must be pristine at $TAG ($COMMIT)" >&2; exit 1;
}
for t in git python3 meson ninja pkg-config sha256sum; do
    command -v "$t" >/dev/null || { echo "missing $t" >&2; exit 1; }
done
# Refuse reuse, including incomplete previous builds: stale objects/configuration
# cannot silently claim a new patch identity. Incremental qualification uses a
# new WT_ROOT when any source, toolchain or configure input changes.
[ ! -e "$WT_ROOT" ] && [ ! -L "$WT_ROOT" ] || {
    echo 'build-qemu-kvm: WT_ROOT already exists; choose a fresh directory' >&2; exit 1;
}
mkdir -p "$WT_ROOT"
WT_ROOT=$(CDPATH= cd -- "$WT_ROOT" && pwd)
SRC=$WT_ROOT/source
BUILD=$WT_ROOT/build
PREFIX=$WT_ROOT/install
DIGEST=$(sha256sum "$PATCH" | cut -d ' ' -f 1)
git clone --no-hardlinks --no-checkout "$QEMU_SRC" "$SRC"
git -C "$SRC" checkout --detach "$COMMIT"
# QEMU's own build needs no git submodules (they hold firmware ROM sources).
# Meson subprojects are pinned by the release tree's subprojects/*.wrap files;
# fetch them explicitly so configure can keep --disable-download.
(cd "$SRC" && meson subprojects download)
git -C "$SRC" apply --check "$PATCH"
git -C "$SRC" apply "$PATCH"
mkdir -p "$BUILD"
cd "$BUILD"
export SOURCE_DATE_EPOCH=$(git -C "$SRC" show -s --format=%ct HEAD)
"$SRC/configure" --target-list=x86_64-softmmu --enable-kvm --disable-tcg \
    --enable-vhost-user --enable-slirp --disable-docs --disable-werror \
    --disable-download --disable-fdt --prefix="$PREFIX"
ninja -j"$JOBS" qemu-system-x86_64
ninja install
"$PREFIX/bin/qemu-system-x86_64" --version
"$PREFIX/bin/qemu-system-x86_64" -accel help | grep -q '^kvm$'
{
    echo "tag=$TAG"
    echo "commit=$COMMIT"
    echo "patch_sha256=$DIGEST"
    echo "source_date_epoch=$SOURCE_DATE_EPOCH"
    echo 'target=x86_64-softmmu; kvm=on; tcg=off; vhost-user=on; slirp=on'
    echo "configure_sha256=$(sha256sum config-host.mak | cut -d ' ' -f 1)"
    sha256sum "$PREFIX/bin/qemu-system-x86_64"
    cc --version
    python3 --version
    meson --version
    ninja --version
    (cd "$SRC" && cat subprojects/*.wrap | grep -E "^(revision|source_hash|wrapdb_version) *=" || true)
} > "$WT_ROOT/build-identity.txt"
echo "Patched QEMU: $PREFIX/bin/qemu-system-x86_64"
echo "Identity: $WT_ROOT/build-identity.txt (tracking remains off unless opted in)"
