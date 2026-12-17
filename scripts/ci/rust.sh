#!/bin/bash
# Install the Host's Rust toolchain ($RUST_VERSION, minimal profile) and the given components
# (rustfmt, clippy) for host-app.yml's jobs, put cargo on the next steps' PATH and pin their
# toolchain to $RUST_VERSION (RUSTUP_TOOLCHAIN). With RUSTUP_HOME and CARGO_HOME on the runner's
# volume (host-app.yml), an installed toolchain is reused and only a new version or component is
# downloaded.
#   rust.sh [component...]
set -euo pipefail
: "${RUST_VERSION:?}" "${CARGO_HOME:=$HOME/.cargo}" "${RUSTUP_HOME:=$HOME/.rustup}"
export CARGO_HOME RUSTUP_HOME
mkdir -p "$CARGO_HOME" "$RUSTUP_HOME"
# On the volume, concurrent jobs share these homes and rustup has no cross-process lock: one job
# at a time installs, until this script exits
if [[ $RUSTUP_HOME == /ccache/* ]]; then
  exec 9> "$RUSTUP_HOME/.pv-lock"
  flock -w 900 9 || { echo "::error::another job held $RUSTUP_HOME/.pv-lock for 15 minutes (its toolchain install); run this job again"; exit 1; }
fi
if [[ ! -x $CARGO_HOME/bin/rustup ]]; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal --default-toolchain none
fi
components=()
for c in "$@"; do components+=(--component "$c"); done
"$CARGO_HOME/bin/rustup" toolchain install "$RUST_VERSION" --profile minimal --no-self-update "${components[@]}"
# The toolchain comes from RUSTUP_TOOLCHAIN, never the home's default, which another job's
# RUST_VERSION could switch on the volume. So the default is set only in a home of the job's own,
# for a local run without $GITHUB_ENV (a fresh volume gets one from rustup's first install; no job
# reads it)
if [[ $RUSTUP_HOME != /ccache/* && $("$CARGO_HOME/bin/rustup" default 2>/dev/null) != "$RUST_VERSION"-* ]]; then
  "$CARGO_HOME/bin/rustup" default "$RUST_VERSION"
fi
export RUSTUP_TOOLCHAIN=$RUST_VERSION
[[ -n ${GITHUB_PATH:-} ]] && echo "$CARGO_HOME/bin" >> "$GITHUB_PATH"
# The homes as used here (empty in the workflow means the default) and the toolchain, for the
# next steps
[[ -n ${GITHUB_ENV:-} ]] && printf 'CARGO_HOME=%s\nRUSTUP_HOME=%s\nRUSTUP_TOOLCHAIN=%s\n' \
  "$CARGO_HOME" "$RUSTUP_HOME" "$RUSTUP_TOOLCHAIN" >> "$GITHUB_ENV"
"$CARGO_HOME/bin/cargo" --version
