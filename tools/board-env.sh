# BC-250 build/dev environment. Bash; copied once to ~/op-gate/env.sh.
# Edit that board-side file for another host. No private inputs are uploaded.
export MAKEOBJDIRPREFIX=$HOME/src/orbkit-dev/obj
export FREEBSD_SRC=$HOME/src/orbkit-dev/freebsd-src
# Install the Arch package first: sudo pacman -S --needed ccache.
# Existing ~/op-gate/env.sh is preserved; supervisor copies these settings there.
export OP_CCACHE=1
export CCACHE_DIR=$HOME/.cache/openprospero/ccache
export CCACHE_BASEDIR=$HOME/src/orbkit-dev
export CCACHE_COMPILERCHECK=content
export LLVM_BINDIR=/usr/lib/llvm21/bin
export ORBDATA=$HOME/src/orbkit-dev/orbdata
export ORBSDK=$HOME/src/orbis-ports/orbsdk
export PS4ABI_CONSOLE_RUN=$HOME/src/orbis-ports/ps4-abi-console-run
export X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/49de806
export OP_PS4_FW=$MAKEOBJDIRPREFIX/ps4fw-11.00/11.00
export ORBIS_KIT_DIR=$HOME/src/orbis-ports/orbis-porting-kit
export ORBIS_COMPAT_DIR=$HOME/src/orbis-ports/orbis-compat
export OO_PS4_TOOLCHAIN=$HOME/.local/opt/openorbis
export DOTNET_BUNDLE_EXTRACT_BASE_DIR=$HOME/.cache/dotnet-bundle-extract
export DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1
export OP_TITLE_REQUIRED=1
export LC_ALL=C.UTF-8
# core_perl supplies shasum. No date shim: newvers-gnu-date is a pinned patch.
export PATH=$HOME/.cargo/bin:/usr/bin/core_perl:$PATH
export ACCEL=kvm
export QEMU=/usr/bin/qemu-system-x86_64
# Dev/play and gate vCPUs: 0 disables, 1..1024 sets the minimum (default 1024).
# Existing env.sh files need no update; the board launchers supply the default.
# Requires util-linux uclampset and cgroup v2; unavailable support is logged/skipped.
# export OP_QEMU_UCLAMP_MIN=0
CARGO=$(command -v cargo)
export CARGO
export CARGO_TARGET_DIR=$HOME/op-private/dev-target
export OPGPU_PIPELINE_CACHE_DIR=$HOME/op-private/pipeline-cache
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export WAYLAND_DISPLAY=wayland-1
# GPU sync profiling is opt-in per session: dev up --profile-sync.
