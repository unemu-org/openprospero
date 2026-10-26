#!/bin/sh
#
# Build a bootable amd64 disk image (GPT, BIOS boot, UFS root) from an
# existing buildworld + buildkernel, without root privileges:
# installworld/installkernel/distribution with -DNO_ROOT write a METALOG,
# makefs(8) turns the staging tree + METALOG into a UFS image, and mkimg(1)
# wraps it into a GPT disk. Same approach as release/tools/vmimage.subr.
#
# Usage: tools/build/mkimage.sh [output-dir]   (default: $MAKEOBJDIRPREFIX/image)
# Produces openprospero.raw and openprospero.qcow2 in output-dir.
#
# Environment: FREEBSD_SRC, MAKEOBJDIRPREFIX, JOBS, LLVM_VERSION, LLVM_BINDIR
# as in build.sh; IMAGE_SIZE (UFS size, default 6g); IMAGE_EXTRA (directory
# copied to / of the image). RETAIL_FIRMWARE optionally produces ADR-015
# per-provider images in output-dir/retail (RETAIL_SIZE_DA0Xn overrides).
#
set -eu

REPO=$(cd "$(dirname "$0")/../.." && pwd)
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
. "$REPO/tools/pins"
pin_check FreeBSD "$FREEBSD_SRC" "$FREEBSD_COMMIT"
# The same tree check as build.sh: the image installs from this tree.
freebsd_tree_check "$FREEBSD_SRC" "$REPO/tools/build/patches"
# Image timestamps (op-bmr.40): makefs -T and mkimg -t take SOURCE_DATE_EPOCH, so inode times,
# the superblock time, the random seed of makefs and the GPT UUIDs do not depend on the run.
source_date_epoch "$FREEBSD_SRC"
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
LLVM_VERSION=${LLVM_VERSION:-21}
IMAGE_SIZE=${IMAGE_SIZE:-6g}
OUT=${1:-$MAKEOBJDIRPREFIX/image}
export MAKEOBJDIRPREFIX
LOCAL_MODULES=${LOCAL_MODULES:-orbis systrace_orbis opgpu}
# shellcheck disable=SC2086
module_check "$REPO" $LOCAL_MODULES || exit 2

case "$(uname -s)" in
Darwin)
	JOBS=${JOBS:-$(sysctl -n hw.ncpu)}
	TOOLCHAIN="--cross-toolchain=llvm@${LLVM_VERSION}" ;;
Linux)
	JOBS=${JOBS:-$(nproc)}
	TOOLCHAIN="--cross-bindir=${LLVM_BINDIR:-/usr/lib/llvm-${LLVM_VERSION}/bin}" ;;
*)
	echo "unsupported host: $(uname -s)" >&2; exit 1 ;;
esac

STAGE=$OUT/stage
OBJTOP=$MAKEOBJDIRPREFIX$FREEBSD_SRC/amd64.amd64
# Host tools bootstrapped by buildworld (makefs, mkimg, pwd_mkdb, ...).
LEGACY=$OBJTOP/tmp/legacy
PATH=$LEGACY/bin:$LEGACY/usr/bin:$LEGACY/usr/sbin:$PATH
export PATH

mk() {
	python3 "$FREEBSD_SRC/tools/build/make.py" $TOOLCHAIN --no-clean \
	    -j"$JOBS" -DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP TARGET=amd64 TARGET_ARCH=amd64 \
	    KERNCONF=OPENPROSPERO KERNCONFDIR="$REPO/kernel/conf" \
	    -DWITH_LOCAL_MODULES LOCAL_MODULES_DIR="$REPO/kernel/sys/modules" \
	    LOCAL_MODULES="$LOCAL_MODULES" \
	    -DNO_ROOT DESTDIR="$STAGE" METALOG="$STAGE/METALOG" "$@"
}

t0=$(date +%s)
if [ -n "${RETAIL_FIRMWARE:-}" ]; then
	python3 "$REPO/tools/build/retail-storage.py" "$RETAIL_FIRMWARE" "$OUT/retail"
fi
rm -rf "$STAGE"
mkdir -p "$STAGE"
for target in installworld installkernel distribution; do
	_step_start=$(date +%s)
	mk "$target"
	echo "==> image $target done in $(( $(date +%s) - _step_start )) s"
done

# Image-specific configuration. Every file added here must be in METALOG.
add() {	# add <path> <mode> ; content on stdin
	cat > "$STAGE/$1"
	echo "./$1 type=file uname=root gname=wheel mode=$2" >> "$STAGE/METALOG"
}
add etc/fstab 0644 <<'EOT'
# Device		Mountpoint	FStype	Options		Dump	Pass#
/dev/gpt/rootfs		/		ufs	rw,noatime	1	1
EOT
add etc/rc.conf 0644 <<'EOT'
hostname="openprospero"
dumpdev="NO"
sendmail_enable="NONE"
cron_enable="NO"
# op-mol.46: native devctl has one reader, reserved for Sony AutoMount.
# Host device events are intentionally shared with the jail (owner decision).
devd_enable="NO"
jail_enable="YES"
jail_list="sony"
jail_program="/etc/orbis-jail"
devfs_load_rulesets="YES"
EOT
# The disabled service's default off hook destroys the queue Sony needs.
# Service config is loaded after rc.d/devd defines its hook, including at
# boot when global rc.conf has already been loaded (rc.subr caches it).
add etc/rc.conf.d/devd 0644 <<'EOT'
# Keep native devctl available to Sony without starting host devd (op-mol.46).
devd_offcmd=":"
EOT
# The jail every Sony process runs in (op-gf6.24): rc.d/jail creates it at boot from this file.
add etc/jail.conf 0644 < "$REPO/tools/build/jail.conf"
add etc/orbis-console 0644 < "$REPO/tools/build/orbis-console.sh"
add etc/orbis-jail 0755 < "$REPO/tools/build/orbis-jail.sh"
add etc/identity.sh 0644 < "$REPO/tools/build/orbis-identity.sh"
# Load the named include after /etc/defaults/devfs.rules, before rc.d/jail mounts devfs.
add etc/devfs.rules 0644 < "$REPO/config/devfs.orbis.rules"
# Separate root mountpoint. Both directories must precede their contents in METALOG.
mkdir -p "$STAGE/jails/sony"
echo './jails type=dir uname=root gname=wheel mode=0755' >> "$STAGE/METALOG"
echo './jails/sony type=dir uname=root gname=wheel mode=0755' >> "$STAGE/METALOG"
# orbis.ko loads at boot, so /root/orbis binaries run without kldload. systrace_orbis and sdt
# (DTrace only) stay manual: kldload systrace_orbis sdt.
add boot/loader.conf 0644 <<'EOT'
console="comconsole"
autoboot_delay="1"
beastie_disable="YES"
orbis_load="YES"
EOT

# Extra files: IMAGE_EXTRA=<dir> is copied to / of the image (tests, scripts).
if [ -n "${IMAGE_EXTRA:-}" ]; then
	( cd "$IMAGE_EXTRA" && find . -type d ) | while read -r d; do
		[ -d "$STAGE/$d" ] && continue	# keep the base system's entry
		mkdir -p "$STAGE/$d"
		echo "$d type=dir uname=root gname=wheel mode=0755" >> "$STAGE/METALOG"
	done
	( cd "$IMAGE_EXTRA" && find . -type f ) | while read -r f; do
		cp -f "$IMAGE_EXTRA/$f" "$STAGE/$f"
		if [ -x "$IMAGE_EXTRA/$f" ]; then m=0755; else m=0644; fi
		echo "$f type=file uname=root gname=wheel mode=$m" >> "$STAGE/METALOG"
	done
fi

# Retail root underlay: persistent paths exist before Sony startup. Apply after
# IMAGE_EXTRA so firmware contents survive and directory metadata stays exact.
sh "$REPO/tools/build/sony-tree.sh" "$STAGE" "$REPO/config/sony-tree.mtree"

# makefs creates directories with mode 000 if their contents come first.
env -i LC_COLLATE=C sort -u "$STAGE/METALOG" > "$STAGE/METALOG.sorted"
mv -f "$STAGE/METALOG.sorted" "$STAGE/METALOG"

( cd "$STAGE" && makefs -t ffs -B little -s "$IMAGE_SIZE" -D -N "$STAGE/etc" \
    -T "$SOURCE_DATE_EPOCH" \
    -o label=rootfs -o version=2 -o softupdates=1 \
    "$OUT/rootfs.ufs" METALOG )

mkimg -s gpt -f raw -t "$SOURCE_DATE_EPOCH" \
    -b "$STAGE/boot/pmbr" \
    -p freebsd-boot/bootfs:="$STAGE/boot/gptboot" \
    -p freebsd-ufs/rootfs:="$OUT/rootfs.ufs" \
    -o "$OUT/openprospero.raw"
rm -f "$OUT/rootfs.ufs"

if command -v qemu-img >/dev/null 2>&1; then
	qemu-img convert -f raw -O qcow2 "$OUT/openprospero.raw" "$OUT/openprospero.qcow2"
fi
echo "==> image done in $(( $(date +%s) - t0 )) s: $OUT"
ls -l "$OUT"
