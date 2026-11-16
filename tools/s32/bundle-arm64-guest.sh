#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Package the private build outputs for FreeBSD without host filesystem metadata.
set -eu
[ "$#" -eq 2 ] || { echo "usage: $0 PRIVATE_BUILD_DIR OUTPUT_TAR_GZ" >&2; exit 2; }
BUILD=$1
OUT=$2
shift 2
# MEASURED: the v1 archive has provenance xattrs and binary AppleDouble ._*.ron.
# READ: x86jit-tests/tests/corpus.rs:13-24,40 collects them and reads them as UTF-8.
export COPYFILE_DISABLE=1
case "$(uname -s)" in Darwin) set -- --no-mac-metadata ;; esac
tar --no-xattrs "$@" --exclude='*/target' --exclude='*/._*' \
    -czf "$OUT" -C "$BUILD" s32-arm64-xlate s32-arm64-x86jit-ready
