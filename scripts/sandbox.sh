#!/bin/sh
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
NIX_PATH=$(printf '%s' "$PATH" | tr ':' '\n' | grep '^/nix/store/' | paste -sd: -)
NETWORK=none
if [ "${SANDBOX_NETWORK:-0}" = "1" ]; then
  NETWORK=podman
fi
GPU_DEVICE=""
if [ "${SANDBOX_GPU:-0}" = "1" ]; then
  GPU_DEVICE="--device /dev/dri/renderD128"
fi

exec podman run --rm \
  --userns=keep-id \
  --cap-drop=all \
  --security-opt=no-new-privileges \
  --memory=6g \
  --pids-limit=512 \
  --blkio-weight=10 \
  --read-only \
  --tmpfs /tmp:rw,size=2g \
  --volume /nix/store:/nix/store:ro \
  --volume /etc/ssl/certs/ca-certificates.crt:/etc/ssl/certs/ca-certificates.crt:ro \
  --volume "$ROOT:/work:rw" \
  $GPU_DEVICE \
  --workdir /work \
  --env PATH="$NIX_PATH:/usr/bin:/bin" \
  --env PKG_CONFIG_PATH="$PKG_CONFIG_PATH" \
  --env LD_LIBRARY_PATH="$LD_LIBRARY_PATH" \
  --env NIX_CFLAGS_COMPILE="$NIX_CFLAGS_COMPILE" \
  --env NIX_CFLAGS_COMPILE_x86_64_unknown_linux_gnu="$NIX_CFLAGS_COMPILE" \
  --env NIX_LDFLAGS="$NIX_LDFLAGS" \
  --env NIX_LDFLAGS_x86_64_unknown_linux_gnu="$NIX_LDFLAGS" \
  --env LIBCLANG_PATH="$LIBCLANG_PATH" \
  --env BINDGEN_EXTRA_CLANG_ARGS="$BINDGEN_EXTRA_CLANG_ARGS" \
  --env __EGL_VENDOR_LIBRARY_DIRS="$__EGL_VENDOR_LIBRARY_DIRS" \
  --env LIBGL_DRIVERS_PATH="$LIBGL_DRIVERS_PATH" \
  --env GBM_BACKENDS_PATH="$GBM_BACKENDS_PATH" \
  --env SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt \
  --env CARGO_HOME=/work/.cache/cargo \
  --env CARGO_TARGET_DIR=/work/.cache/target-sandbox \
  --env CARGO_BUILD_JOBS=10 \
  --env RUST_TEST_THREADS=10 \
  --env HOME=/tmp/home \
  --env XDG_CONFIG_HOME=/tmp/xdg/config \
  --env XDG_STATE_HOME=/tmp/xdg/state \
  --env XDG_CACHE_HOME=/tmp/xdg/cache \
  --env XDG_RUNTIME_DIR=/tmp/xdg/run \
  --network "$NETWORK" \
  ubuntu:latest sh -c 'mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"; exec taskset -c 0-4,6-10 chrt -i 0 nice -n 19 ionice -c 3 "$@"' sh "$@"
