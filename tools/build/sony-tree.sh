#!/bin/sh
# Populate the image underlay shared by the current nullfs Sony jail root.
# Numeric ownership lives in METALOG: image builds need no host root privileges.
set -eu
stage=$1
layout=$2
while read -r path type uid gid mode; do
	case "$path" in ''|'#'*) continue ;; esac
	mkdir -p "$stage/$path"
	chmod "${mode#mode=}" "$stage/$path"
done < "$layout"
# Override base-world directory metadata (notably /mnt) without duplicate
# entries whose winner would depend on mkimage's later sort. Keep all content.
awk 'NR == FNR { if ($1 !~ /^#/ && NF) managed[$1]=1; next }
    !($1 in managed)' "$layout" "$stage/METALOG" > "$stage/METALOG.sony"
cat "$layout" >> "$stage/METALOG.sony"
mv -f "$stage/METALOG.sony" "$stage/METALOG"
