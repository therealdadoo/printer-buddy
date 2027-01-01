#!/bin/sh
# Builds the packages for Linux in a container with Ubuntu 22.04: a program runs only where the C library is at least as
# new as the one that it was built with. Run it from the repository's root, after `npm ci --ignore-scripts` in the folder
# app. It needs docker and rustup, and uses the chosen version of Rust.
#   sh tools/linux.sh [kinds, such as deb,rpm]     the packages are then in target/x86_64-unknown-linux-gnu/release/bundle
set -eu
IMAGE=ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f
# One that runs there, which the Node.js of this computer may not.
NODE=22.24.0 NODE_SUM=d97f6cf3dcda8aac8401ffc168b0e6b6debb387a10816752e40e4bc88de33fa2
kinds=${1:-deb,rpm,appimage}; root=$PWD; cargo=${CARGO_HOME:-$HOME/.cargo}; rustup=${RUSTUP_HOME:-$HOME/.rustup}
(cd app && npm run build)
mkdir -p target/node
if ! target/node/node --version 2> /dev/null | grep -qx "v$NODE"; then
  curl -fsSL "https://nodejs.org/dist/v$NODE/node-v$NODE-linux-x64.tar.xz" -o target/node/all.tar.xz
  echo "$NODE_SUM  target/node/all.tar.xz" | sha256sum -c -
  tar -xJf target/node/all.tar.xz -C target/node --strip-components=2 "node-v$NODE-linux-x64/bin/node"
fi
# shellcheck disable=SC2086 # DOCKER_MORE holds several words: what a computer behind a proxy needs
docker run --rm ${DOCKER_MORE:-} -v "$root:$root" -v "$cargo:$cargo" -v "$rustup:$rustup" -v "$root/target/node/node:/usr/local/bin/node:ro" \
  -e CARGO_HOME="$cargo" -e RUSTUP_HOME="$rustup" -e RUSTUP_TOOLCHAIN="${RUST:-$(rustup show active-toolchain | cut -d' ' -f1)}" \
  -e RUSTFLAGS="--remap-path-prefix=$cargo=cargo --remap-path-prefix=$root=." -e APPIMAGE_EXTRACT_AND_RUN=1 \
  -e KINDS="$kinds" -e OWNER="$(id -u):$(id -g)" -w "$root/app" "$IMAGE" sh -euc '
    trap "chown -R $OWNER ../target $CARGO_HOME" EXIT
    export DEBIAN_FRONTEND=noninteractive PATH="$CARGO_HOME/bin:$PATH"
    apt-get update -q
    apt-get install -qy --no-install-recommends ca-certificates curl wget file build-essential pkg-config xdg-utils \
      desktop-file-utils libwebkit2gtk-4.1-dev librsvg2-dev libayatana-appindicator3-dev > /dev/null
    node node_modules/@tauri-apps/cli/tauri.js build --target x86_64-unknown-linux-gnu --bundles "$KINDS" \
      --config "{\"build\":{\"beforeBuildCommand\":\"\"}}" -- --locked'
ls -l target/x86_64-unknown-linux-gnu/release/bundle/*/*.deb target/x86_64-unknown-linux-gnu/release/bundle/*/*.rpm target/x86_64-unknown-linux-gnu/release/bundle/*/*.AppImage 2> /dev/null || true
