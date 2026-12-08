#!/bin/sh
# Recompiles overlay-gpu's shaders into the checked-in SPIR-V (needs glslc, from shaderc).
set -e
cd "$(dirname "$0")/../crates/overlay-gpu/shaders"
c() { glslc -O --target-env=vulkan1.2 "$@"; }
c fill.vert -o spv/fill.vert.spv
c fill.frag -o spv/fill.frag.spv
c -DDUAL fill.frag -o spv/fill_dual.frag.spv
c full.vert -o spv/full.vert.spv
c blur.frag -o spv/blur.frag.spv
c composite.vert -o spv/composite.vert.spv
c composite.frag -o spv/composite.frag.spv
c resolve.frag -o spv/resolve.frag.spv
echo "shaders up to date"
