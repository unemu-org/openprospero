#!/bin/sh
# Native first-boot handoff; argument is the mounted persistent data root.
# The value is synthetic, installation-scoped, and never printed.
set -eu
export LC_ALL=C
umask 077
[ "$#" -eq 1 ] && [ -d "$1" ] && [ ! -L "$1" ]
state=$1/.openprospero
file=$state/openpsid
[ ! -L "$state" ] && [ ! -L "$file" ]
mkdir -p "$state"
chmod 700 "$state"
temp=
trap 'test -z "$temp" || rm -f "$temp"' EXIT
trap 'exit 1' HUP INT TERM
if [ ! -e "$file" ]; then
    temp=$(mktemp "$state/.openpsid.XXXXXX")
    dd if=/dev/random of="$temp" bs=16 count=1 2>/dev/null
    [ "$(wc -c < "$temp")" -eq 16 ]
    value=$(hexdump -v -e '1/1 "%02x"' "$temp")
    [ "${#value}" -eq 32 ]
    printf '%s\n' "$value" > "$temp"
    # Persist the complete candidate before publishing it without replacement.
    sync
    if ! ln "$temp" "$file"; then
        [ -f "$file" ] && [ ! -L "$file" ] || exit 1
    fi
    rm -f "$temp"; temp=
    sync
fi
# A corrupt installation identity is an error, never a request to regenerate.
[ -f "$file" ] && [ ! -L "$file" ]
[ "$(wc -c < "$file")" -eq 33 ]
value=$(cat "$file")
[ "${#value}" -eq 32 ]
case "$value" in *[!0-9a-f]*) exit 1 ;; esac
chmod 600 "$file"
sysctl -q "kern.sce.openpsid_seed=$value" > /dev/null
unset value
