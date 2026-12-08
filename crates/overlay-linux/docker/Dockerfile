# A Linux box to build and check the Linux half on: Ubuntu 24.04 (GTK 4.14), gtk4-layer-shell v1.0.4 built from
# source as release.yml does, and the tools the tests and the headless run use.
#
#   docker build -t media-overlay-linux -f crates/overlay-linux/docker/Dockerfile .
#   docker run --rm -v "$PWD":/work -w /work -e CARGO_TARGET_DIR=/work/target-linux media-overlay-linux \
#     bash -c 'cargo build --workspace && cargo test --workspace && target-linux/debug/MediaOverlay --capabilities'
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential curl ca-certificates git pkg-config meson ninja-build \
    libgtk-4-dev libwayland-dev wayland-protocols libfontconfig-dev \
    playerctl pulseaudio-utils fontconfig dbus sway grim \
 && git clone --depth 1 --branch v1.0.4 https://github.com/wmww/gtk4-layer-shell /tmp/gtk4-layer-shell \
 && cd /tmp/gtk4-layer-shell \
 && meson setup build --prefix=/usr --libdir=lib/$(dpkg-architecture -qDEB_HOST_MULTIARCH) \
      -Dexamples=false -Ddocs=false -Dtests=false -Dintrospection=false -Dvapi=false \
 && ninja -C build install && ldconfig \
 && rm -rf /tmp/gtk4-layer-shell /var/lib/apt/lists/*
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH=/root/.cargo/bin:$PATH
