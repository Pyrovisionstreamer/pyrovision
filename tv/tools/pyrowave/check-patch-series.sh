#!/bin/bash
# Check the PyroWave patches the TV app and the Windows client share, 0015 and up in patches/:
# they apply with no fuzz to both source trees and are the ones each side uses. Builds nothing.
#
#   check-patch-series.sh [--tv-only|--fork-only] [--break NNNN] --log FILE
#
# tv:   build-pyrowave.sh's pinned sources with the patches before 0015.
# fork: the vendored PyroWave of the Windows client's Moonlight fork, from the archive that
#       client/pyrowave-decoder/make-moonlight-patch.sh pins, with Moonlight patches 0001-0005.
#       0021 is for this tree alone.
# Sources missing from the $PV_SCRATCH caches are downloaded.
#
# Always checked too: patches/series lists the TV's own patches, or those and every shared one but
# 0020, in number order, and they are the ones PROVENANCE says the shipped library has; and each shared
# patch is byte for byte the copy a Moonlight patch adds. For fork, the patched tree must also be
# the tree the Moonlight patches make: the client is built from that one.
#
# --break NNNN spoils one context line in a copy of that patch: the run must then fail. Prints one
# line per check and a verdict; FILE gets the details. The shaders and the Moonlight patches' bytes
# are the maintainers' client/pyrowave-decoder/check.sh's job.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
usage() { echo "usage: check-patch-series.sh [--tv-only|--fork-only] [--break NNNN] --log FILE" >&2; exit 2; }
trees=(tv fork) break= log=
while (($#)); do
  case $1 in
    --tv-only|--fork-only)
      ((${#trees[@]} == 2)) || usage
      trees=("${1:2:-5}"); shift ;;
    --break) break=${2:-}; [[ $break =~ ^00(1[5-9]|2[0-3])$ ]] || usage; shift 2 ;;
    --log) log=${2:-}; [[ -n $log ]] || usage; shift 2 ;;
    *) usage ;;
  esac
done
[[ -n $log ]] || usage
[[ $break != 0021 || ${trees[*]} != tv ]] || { echo "error: 0021 is not for the TV tree" >&2; exit 2; }
mkdir -p "$(dirname "$log")"
: > "$log"
die() { echo "FAIL: $*" | tee -a "$log" >&2; exit 1; }

client=$repo/client/pyrowave-decoder
moonlight=("$repo"/client/windows/moonlight-patches/00*.patch)
bad=0

mkdir -p "$repo/engine/work"
work=$(mktemp -d "$repo/engine/work/patch-series.XXXXXX")
trap 'rm -rf "$work"' EXIT
apply() { patch -s -p1 --fuzz=0 --no-backup-if-mismatch -d "$1" "${@:3}" < "$2" >> "$log" 2>&1; }

# The whole list is compared, so a missing or misplaced entry shows wherever it is
folder=$(cd "$here/patches" && printf '%s\n' *.patch | LC_ALL=C sort)
own=$(awk '$0 < "0015"' <<< "$folder")
# 0020 lets an environment variable fake a lost device: only build-pyrowave.sh --host adds it
shipped=$(grep -v '^0020-' <<< "$folder")
series=$(python3 -I -B "$here/source_bundle.py" series "$here/patches" 2>> "$log") || die "no usable patch series (see $log)"
[[ $series == "$own" || $series == "$shipped" ]] ||
  die "patches/series must list, in number order, every patch before 0015 and then none or all of the others but 0020 (the test fault hook)"
built=$(while read -r p; do echo "patch $p $(sha256sum < "$here/patches/$p" | cut -c1-64)"; done <<< "$series")
if diff <(grep '^patch ' "$repo/tv/app/src/main/jni/pyrowave-renderer/prebuilt/PROVENANCE") - <<< "$built" >> "$log"; then
  echo "series ok" | tee -a "$log"
else
  echo "series FAIL: not the patches PROVENANCE says the shipped library has" | tee -a "$log"
  bad=1
fi

shared=$({ awk '$0 >= "0015"' <<< "$folder"; cd "$client" && printf '%s\n' 00*.patch; } | LC_ALL=C sort)
copies=$(sed -n 's#^+++ b/pyrowave/patches/##p' "${moonlight[@]}" | awk '$0 >= "0015"' | LC_ALL=C sort)
diff <(echo "$shared") - <<< "$copies" >> "$log" || die "the Moonlight patches add other patches than the shared ones (see $log)"
[[ -z $break || $'\n'$shared == *$'\n'"$break-"* ]] || die "no patch $break"

prepare_tv() {
  local p
  "$repo/tv/tools/build-pyrowave.sh" --fetch-only --out "$work/tv" >> "$log" 2>&1 || die "no TV sources (see $log)"
  tv_tree=$work/tv/src/pyrowave
  while read -r p; do
    apply "$tv_tree" "$here/patches/$p" || die "$p does not apply to the TV sources (see $log)"
  done <<< "$own"
}

prepare_fork() {
  local make=$client/make-moonlight-patch.sh sha url archive p
  sha=$(sed -n 's/^archive_sha256=//p' "$make")
  url=$(sed -n 's/^url=//p' "$make")
  archive=${PV_SCRATCH:-$HOME/Work/.scratch/pyrowave-adreno/work}/moonlight/dl/$(sed -n 's#^archive=.*/##p' "$make")
  [[ $sha =~ ^[0-9a-f]{64}$ ]] || die "no archive_sha256 in $make"
  if [[ ! -f $archive ]]; then
    mkdir -p "$(dirname "$archive")"
    curl -sSLf --retry 3 -o "$work/archive" "$url" 2>> "$log" || die "FETCH FAIL $url (see $log)"
    [[ $(sha256sum "$work/archive" | cut -c1-64) == "$sha" ]] || die "$url is not the pinned archive"
    mv "$work/archive" "$archive"
  fi
  [[ $(sha256sum "$archive" | cut -c1-64) == "$sha" ]] || die "$archive is not the pinned archive"
  mkdir "$work/fork"
  tar -C "$work/fork" --strip-components=1 -xzf "$archive"
  for p in "${moonlight[@]}"; do
    # What the client is built from goes on in a second copy
    [[ $(basename "$p") < 0006 || -d $work/client ]] || cp -a "$work/fork" "$work/client"
    if [[ -d $work/client ]]; then apply "$work/client" "$p"; else apply "$work/fork" "$p"; fi ||
      die "Moonlight $(basename "$p") does not apply (see $log)"
  done
  fork_tree=$work/fork/pyrowave/pyrowave
}

for t in "${trees[@]}"; do "prepare_$t"; done

while read -r name; do
  n=${name:0:4} p=$here/patches/$name only=
  [[ -f $p ]] || { p=$client/$name; only=fork; }
  [[ -s $p ]] || die "$name is empty"
  copy=ok
  vendor=$(grep -lxF "+++ b/pyrowave/patches/$name" "${moonlight[@]}")
  python3 -I -B "$client/embedded.py" "$vendor" "pyrowave/patches/$name" 2>> "$log" | diff - "$p" >> "$log" || { copy=FAIL; bad=1; }
  if [[ $n == "$break" ]]; then
    # The first context line that isn't blank
    awk '!done && /^ ./ && seen { $0 = " spoiled by --break"; done = 1 } /^@@ / { seen = 1 } { print } END { exit !done }' \
      "$p" > "$work/broken.patch" || die "$n has no context line to spoil"
    p=$work/broken.patch
  fi
  line=$n
  for t in "${trees[@]}"; do
    [[ -z $only || $only == "$t" ]] || continue
    tree=${t}_tree
    echo "== $n on $t" >> "$log"
    # A patch that fails the dry run isn't applied, so the tree stays whole for the next one
    if apply "${!tree}" "$p" --dry-run && apply "${!tree}" "$p"; then
      line+=" $t ok"
    else
      line+=" $t FAIL" bad=1
    fi
  done
  echo "$line copy $copy" | tee -a "$log"
done <<< "$shared"
if [[ -n ${fork_tree:-} && $bad == 0 ]]; then
  if diff -r "$fork_tree" "$work/client/pyrowave/pyrowave" >> "$log"; then
    echo "fork tree ok" | tee -a "$log"
  else
    echo "fork tree FAIL: the Moonlight patches make another one" | tee -a "$log"
    bad=1
  fi
fi
if ((bad)); then echo "FAIL: details in $log"; exit 1; fi
echo "PASS: every shared patch matches its copy and applies with no fuzz to: ${trees[*]}"
