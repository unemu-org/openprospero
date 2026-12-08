#!/bin/sh
# ADR-015, prison0 only: discover private providers by exact QEMU serial.
# No provider is selected by disk number. Installation identity and optional
# directory installs are prepared, then unmounted before mini-syscore takes over.
set -eu
kldload -n geom_label
jroot=/jails/sony
for name in da0x4.crypt da0x5.crypt da0x0.crypt da0x1.crypt da0x9.crypt \
    da0x13.crypt da0x14.crypt da0x12.crypt da0x8 da0x15; do
    found=
    for disk in $(sysctl -n kern.disks); do
        case "$disk" in vtbd[0-9]*) ;; *) continue ;; esac
        serial=$(diskinfo -s "/dev/$disk")
        [ "$serial" = "op-$name" ] || continue
        [ -z "$found" ] || { echo "duplicate serial op-$name" >&2; exit 1; }
        found=$disk
    done
    [ -n "$found" ] || { echo "missing private disk op-$name" >&2; exit 1; }
    # Per-partition images have no partition table. In particular, reject
    # the GPT root disk even when mount -p names it via /dev/gpt/rootfs.
    if gpart show "$found" >/dev/null 2>&1; then
        echo "refusing partitioned provider $found" >&2; exit 1
    fi
    # Reject any already mounted provider (including the VM root) as well.
    if mount -p | awk -v d="/dev/$found" '$1 == d || index($1,d "p") == 1 {found=1} END {exit !found}'; then
        echo "refusing mounted provider $found" >&2; exit 1
    fi
    [ ! -e "/dev/label/$name" ] || { echo "label already exists: $name" >&2; exit 1; }
    glabel create "$name" "/dev/$found"
    # devfs links resolve to only the fixed, explicitly unhidden label cdevs.
    devfs rule -s 100 add path label unhide
    devfs rule -s 100 add path "label/$name" mode 0600 unhide
    devfs rule -s 100 add path "$name" unhide
    devfs -m "$jroot/dev" rule -s 100 applyset
    [ ! -e "$jroot/dev/$name" ] && [ ! -L "$jroot/dev/$name" ]
    ln -s "label/$name" "$jroot/dev/$name"
    jexec sony test -c "/dev/$name"
    if [ "$name" = da0x8 ]; then
        # Same disposable provider, no crypto layer or second backing disk.
        # ShellCore owns the format and the ten-byte tempdata.dat marker.
        devfs rule -s 100 add path da0x8.crypt unhide
        devfs -m "$jroot/dev" rule -s 100 applyset
        [ ! -e "$jroot/dev/da0x8.crypt" ] && [ ! -L "$jroot/dev/da0x8.crypt" ]
        ln -s label/da0x8 "$jroot/dev/da0x8.crypt"
        jexec sony test -c /dev/da0x8.crypt
    fi
    diskinfo "/dev/label/$name"
    echo "retail-provider $name serial=op-$name provider=$found"
done
# First-boot synthetic identity lives on the actual persistent data provider,
# not the jail's root underlay or a build-time firmware copy. Startup is still
# single-owner here: mini-syscore has not started or mounted these filesystems.
identity_mount=$(mktemp -d /tmp/orbis-identity.XXXXXX)
identity_mounted=0
identity_cleanup() {
    if [ "$identity_mounted" = 1 ]; then umount "$identity_mount" || return 1; fi
    rmdir "$identity_mount"
}
trap identity_cleanup EXIT
trap 'exit 1' HUP INT TERM
mount -t ufs /dev/label/da0x9.crypt "$identity_mount"
identity_mounted=1
sh "$(dirname "$0")/identity.sh" "$identity_mount"
umount "$identity_mount"
identity_mounted=0
rmdir "$identity_mount"
trap - EXIT HUP INT TERM
# ADR-015 amendment 2026-10-31: copy only the staged package tree. ShellCore
# owns registration, app.db and appmeta; this mount's /app is /system_ex/app.
if [ -n "${TITLE_APPS:-}${DEV_TITLE_DIRS:-}" ]; then
    title_mount=$(mktemp -d /tmp/orbis-titles.XXXXXX)
    title_mounted=0
    title_cleanup() {
        if [ "$title_mounted" = 1 ]; then umount "$title_mount" || return 1; fi
        rmdir "$title_mount"
    }
    trap title_cleanup EXIT
    trap 'exit 1' HUP INT TERM
    mount -t ufs -o rw /dev/label/da0x5.crypt "$title_mount"
    title_mounted=1
    mkdir -p "$title_mount/app"
    [ ! -L "$title_mount/app" ] || {
        echo "refusing symlink system_ex/app" >&2; exit 1;
    }
    for title in ${TITLE_APPS:-} ${DEV_TITLE_DIRS:-}; do
        case "$title" in
        [A-Z][A-Z][A-Z][A-Z][0-9][0-9][0-9][0-9][0-9]) ;;
        *) echo "invalid staged TITLE_ID: $title" >&2; exit 1 ;;
        esac
        [ ! -e "$title_mount/app/$title" ] && [ ! -L "$title_mount/app/$title" ] || {
            echo "system_ex title already exists (firmware apps must not be overwritten): $title" >&2; exit 1;
        }
        case " ${DEV_TITLE_DIRS:-} " in
        *" $title "*)
            # Only a mountpoint in the disposable provider. The app payload
            # stays on the host's read-only 9P export; no metadata is copied.
            mkdir "$title_mount/app/$title"
            echo "retail-title $title empty dev mountpoint at /system_ex/app/$title"
            continue ;;
        esac
        title_source="$(dirname "$0")/title-apps/$title"
        for required in eboot.bin sce_sys/param.sfo sce_sys/icon0.png; do
            [ -f "$title_source/$required" ] || {
                echo "missing title $title/$required" >&2; exit 1;
            }
        done
        cp -Rf "$title_source" "$title_mount/app/$title"
        chmod 0755 "$title_mount/app/$title/eboot.bin"
        echo "retail-title $title copied to /system_ex/app/$title"
    done
    umount "$title_mount"
    title_mounted=0
    rmdir "$title_mount"
    trap - EXIT HUP INT TERM
fi
devfs rule -s 100 add path iccnvs4 unhide
devfs -m "$jroot/dev" rule -s 100 applyset
for dir in system system_ex preinst preinst2 system_data user eap_user update system_tmp app_tmp; do
    mkdir -p "$jroot/$dir"
done
# /mnt in the jail is distinct from the host's ISO mount through nullfs.
# Sony must mount it itself; no mount permission or jail parameter changes.
