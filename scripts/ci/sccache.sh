#!/bin/bash
# Install sccache ($SCCACHE_VERSION, checked against $SCCACHE_SHA256) and make it the Rust
# compiler wrapper for the next steps of a host-app.yml job (RUSTC_WRAPPER in $GITHUB_ENV).
#
# Which cache (docs/ci.md, "Shared compile cache"):
#   PV_SCCACHE_WEBDAV_ENDPOINT set    WebDAV, e.g. the ci/cache stack on Unraid
#                                     (with PV_SCCACHE_WEBDAV_USERNAME/_PASSWORD)
#   PV_SCCACHE_BUCKET set             S3 or an S3-compatible store such as Cloudflare R2
#                                     (PV_SCCACHE_ENDPOINT, _REGION, _S3_KEY_PREFIX,
#                                     PV_SCCACHE_S3_ACCESS_KEY_ID/_SECRET_ACCESS_KEY)
#   neither, or the shared one fails to start
#                                     the local cache, $SCCACHE_DIR (the runner's volume)
# host-app.yml fills the PV_ variables from repository variables and secrets; empty ones are
# left out, since sccache takes an empty SCCACHE_BUCKET as a bucket.
set -euo pipefail
: "${SCCACHE_VERSION:?}" "${SCCACHE_SHA256:?}"
name=sccache-v$SCCACHE_VERSION-x86_64-unknown-linux-musl
dir=${RUNNER_TEMP:-$HOME}/sccache
mkdir -p "$dir"
curl -sSfL -o "$dir/$name.tar.gz" "https://github.com/mozilla/sccache/releases/download/v$SCCACHE_VERSION/$name.tar.gz"
echo "$SCCACHE_SHA256  $dir/$name.tar.gz" | sha256sum -c --quiet
tar -C "$dir" -xzf "$dir/$name.tar.gz"
sudo=; [[ $EUID -ne 0 ]] && sudo=sudo
$sudo install -m755 "$dir/$name/sccache" /usr/local/bin/sccache

# Each job gets its own sccache server on a Unix socket in a new folder of its temp folder
# ($RUNNER_TEMP, /tmp in the job container), never the default TCP port: jobs on a runner share
# its network, and a shared server on 127.0.0.1 writes one job's outputs into its own container
# ("Failed to write dep-info", run 1959). Not on /ccache or another volume, and not an abstract
# socket (those live in the shared network namespace). A new folder means no other job knows the
# name and no old socket file is there. Later steps get the address through $GITHUB_ENV (the later
# line wins); the start and stop below use it too. A socket path has at most 107 bytes.
base=${RUNNER_TEMP:-}
(( ${#base} && ${#base} <= 64 )) || base=${TMPDIR:-/tmp}
new_socket() {
  local server_dir
  server_dir=$(mktemp -d "$base/sccache-server.XXXXXX")
  export SCCACHE_SERVER_UDS=$server_dir/sock
  if (( ${#SCCACHE_SERVER_UDS} > 107 )); then
    echo "::error::sccache's socket path is longer than 107 bytes: $SCCACHE_SERVER_UDS" >&2
    exit 1
  fi
  [[ -n ${GITHUB_ENV:-} ]] && echo "SCCACHE_SERVER_UDS=$SCCACHE_SERVER_UDS" >> "$GITHUB_ENV"
  return 0
}
new_socket
# The job's one server starts below and stays up until the job ends. A starting server deletes
# the socket file before binding, so concurrent compiles finding no server (cargo runs several)
# would each start one and take over the path: --show-stats would see only the last, and the
# others would run on with their own cache index. A server already up is shared by all.
export SCCACHE_IDLE_TIMEOUT=0
[[ -n ${GITHUB_ENV:-} ]] && echo "SCCACHE_IDLE_TIMEOUT=0" >> "$GITHUB_ENV"

remote=()
add() { [[ -n ${!2:-} ]] && remote+=("$1=${!2}"); return 0; }
if [[ -n ${PV_SCCACHE_WEBDAV_ENDPOINT:-} ]]; then
  add SCCACHE_WEBDAV_ENDPOINT PV_SCCACHE_WEBDAV_ENDPOINT
  add SCCACHE_WEBDAV_USERNAME PV_SCCACHE_WEBDAV_USERNAME
  add SCCACHE_WEBDAV_PASSWORD PV_SCCACHE_WEBDAV_PASSWORD
elif [[ -n ${PV_SCCACHE_BUCKET:-} ]]; then
  add SCCACHE_BUCKET PV_SCCACHE_BUCKET
  add SCCACHE_ENDPOINT PV_SCCACHE_ENDPOINT
  add SCCACHE_REGION PV_SCCACHE_REGION
  add SCCACHE_S3_KEY_PREFIX PV_SCCACHE_S3_KEY_PREFIX
  add AWS_ACCESS_KEY_ID PV_SCCACHE_S3_ACCESS_KEY_ID
  add AWS_SECRET_ACCESS_KEY PV_SCCACHE_S3_SECRET_ACCESS_KEY
fi
mkdir -p "${SCCACHE_DIR:-$HOME/.cache/sccache}"
where="local (${SCCACHE_DIR:-~/.cache/sccache})"
started=
if (( ${#remote[@]} )); then
  # Shared cache only if the server starts with it (sccache checks storage at start);
  # otherwise the local one, with a warning
  if env "${remote[@]}" sccache --start-server > /dev/null 2>&1; then
    started=1
    [[ -n ${GITHUB_ENV:-} ]] && printf '%s\n' "${remote[@]}" >> "$GITHUB_ENV"
    where="shared (${remote[0]%%=*})"
  else
    echo "::warning::the shared sccache didn't start; using the local cache"
    sccache --stop-server > /dev/null 2>&1 || true
    # A server that timed out may still bind later and take over its path, so the local one
    # gets a new socket
    new_socket
  fi
fi
[[ -n $started ]] || sccache --start-server > /dev/null
[[ -n ${GITHUB_ENV:-} ]] && echo "RUSTC_WRAPPER=sccache" >> "$GITHUB_ENV"
echo "sccache $SCCACHE_VERSION, cache: $where, server: $SCCACHE_SERVER_UDS"
