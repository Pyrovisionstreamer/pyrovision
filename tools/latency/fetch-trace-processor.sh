#!/bin/bash
# Perfetto's trace_processor_shell for perfetto_frames.py: a pinned release from the project's
# GitHub, checked against its SHA-256 before it is unpacked. Linux x86_64 only. Prints the path,
# and only while the cached binary still has its own pinned SHA-256.
#
#   fetch-trace-processor.sh          download it unless it is cached
#   fetch-trace-processor.sh --path   exit 1 when it is not cached or was changed; never downloads
#
# The cache is ${XDG_CACHE_HOME:-~/.cache}/pyrovision/trace_processor/<version>/.
set -euo pipefail

TP_VERSION=v60.0
TP_SHA256=62c848fba22e66fb870e2832f697ba0a6a7ce91305b2b16454dadf20051d8e10
BIN_SHA256=57f1f64decc7be0b8251d9ad15e2917efbb737c0ca7b320ad3211a419f3f20cf # from that zip
url=https://github.com/google/perfetto/releases/download/$TP_VERSION/linux-amd64.zip

if [[ $# -gt 1 || ${1:---path} != --path ]]; then
  sed -n '2,9p' "$0" >&2
  exit 2
fi
dir=${XDG_CACHE_HOME:-$HOME/.cache}/pyrovision/trace_processor/$TP_VERSION
bin=$dir/trace_processor_shell
check_bin() {
  sha256sum --check --status <<< "$BIN_SHA256  $1" && return
  echo "fetch-trace-processor: $1 does not have the pinned SHA-256" >&2
  return 1
}

if [[ -x $bin ]] && check_bin "$bin"; then
  echo "$bin"
  exit 0
fi
if [[ ${1:-} == --path ]]; then exit 1; fi

mkdir -p "$dir"
tmp=$(mktemp -d "$dir/fetch.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --proto '=https' --proto-redir '=https' --retry 2 -o "$tmp/tp.zip" "$url"
if ! sha256sum --check --status <<< "$TP_SHA256  $tmp/tp.zip"; then
  echo "fetch-trace-processor: $url does not have the pinned SHA-256" >&2
  exit 1
fi
unzip -qj "$tmp/tp.zip" linux-amd64/trace_processor_shell -d "$tmp"
check_bin "$tmp/trace_processor_shell"
chmod 755 "$tmp/trace_processor_shell" # the zip has no permissions
mv -f "$tmp/trace_processor_shell" "$bin"
echo "$bin"
