#!/bin/sh
#
# Regenerate the system call tables of an OpenProspero personality from its
# syscalls.master with the upstream generator (sys/tools/syscalls/main.lua),
# the same way `make sysent` does in FreeBSD. The generated files are
# committed, as in FreeBSD.
#
# Usage: tools/build/sysent.sh [compat-dir]   (default: kernel/sys/compat/orbis)
#
# Needs Lua 5.4 (flua is 5.4; Lua 5.5 rejects the scripts). macOS:
# brew install lua@5.4. Linux: apt install lua5.4.
#
set -eu
REPO=$(cd "$(dirname "$0")/../.." && pwd)
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
DIR=${1:-$REPO/kernel/sys/compat/orbis}

if [ -z "${LUA:-}" ]; then
	for c in flua lua5.4 lua54 /opt/homebrew/opt/lua@5.4/bin/lua /usr/local/opt/lua@5.4/bin/lua; do
		if command -v "$c" >/dev/null 2>&1; then LUA=$c; break; fi
	done
fi
: "${LUA:?Lua 5.4 not found; set LUA=}"

cd "$DIR"
"$LUA" "$FREEBSD_SRC/sys/tools/syscalls/main.lua" syscalls.master syscalls.conf
