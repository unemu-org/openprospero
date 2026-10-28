#!/bin/sh
# Only authored shader source; no captured/guest program is an input.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
glslangValidator -V --target-env vulkan1.1 -o "$root/vulkan/shaders/tiling.spv" "$root/vulkan/shaders/tiling.comp"
spirv-val --target-env vulkan1.1 "$root/vulkan/shaders/tiling.spv"
glslangValidator -V --target-env vulkan1.1 -o "$root/vulkan/shaders/publish.spv" "$root/vulkan/shaders/publish.comp"
spirv-val --target-env vulkan1.1 "$root/vulkan/shaders/publish.spv"
