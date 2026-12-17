#!/bin/bash
# Type-check and lint the Windows build from Linux: cargo clippy --target x86_64-pc-windows-gnu,
# where any warning fails.
# ring (TLS) compiles C, so this uses clang with the mingw-w64 headers. Arch users
# can install mingw-w64-headers; otherwise the package is unpacked into a cache dir.
# Usage: scripts/check-windows.sh [extra cargo args], e.g. -p pyrovision-host-core (no `--`:
# the script ends the command with `-- -D warnings`)
set -euo pipefail
cd "$(dirname "$0")/.."

target=x86_64-pc-windows-gnu
rustup target list --installed | grep -qx "$target" || rustup target add "$target"

inc=/usr/x86_64-w64-mingw32/include
if [[ ! -f $inc/assert.h ]]; then
  cache=${XDG_CACHE_HOME:-$HOME/.cache}/pyrovision/mingw-w64-headers
  inc=$cache/usr/x86_64-w64-mingw32/include
  if [[ ! -f $inc/assert.h ]]; then
    mkdir -p "$cache"
    url=https://geo.mirror.pkgbuild.com/extra/os/x86_64/mingw-w64-headers-14.0.0-1-any.pkg.tar.zst
    curl -sSfL "$url" | tar --zstd -x -C "$cache"
  fi
fi

export CC_x86_64_pc_windows_gnu=clang
export AR_x86_64_pc_windows_gnu=llvm-ar
export RC_x86_64_pc_windows_gnu=llvm-rc  # Tauri embeds the icon and manifest
export CFLAGS_x86_64_pc_windows_gnu="--target=x86_64-w64-mingw32 -isystem $inc"
# Warnings fail it, as in the Linux clippy run
exec cargo clippy --target "$target" --all-targets "$@" -- -D warnings
