# Ubuntu 24.04 with the Linux build dependencies and a headless Wayland compositor.
#
#   docker build -t media-overlay-linux -f crates/overlay-linux/docker/Dockerfile .
#   docker run --rm -v "$PWD":/work -w /work -e CARGO_TARGET_DIR=/work/target-linux media-overlay-linux \
#     bash -c 'cargo build --workspace && cargo test --workspace && target-linux/debug/MediaOverlay --capabilities'
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential curl ca-certificates git pkg-config \
    libglib2.0-dev libxkbcommon-dev \
    pulseaudio-utils fontconfig dbus sway grim mesa-vulkan-drivers libvulkan1 \
 && rm -rf /var/lib/apt/lists/*
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH=/root/.cargo/bin:$PATH
