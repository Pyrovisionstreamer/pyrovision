#!/bin/bash
# Builds the TV app's PyroWave decoder library, libpyrowave-shared.so, from pinned sources:
# upstream PyroWave 186f0393 (the commit the engine encodes with, C API 0.6.0), Granite
# 53090429, the volk and Vulkan-Headers commits Granite names, and the patches listed in
# tv/tools/pyrowave/patches/series (a decoder bounds check, upstream's two decoder shader fixes,
# a0d2e71 and a32b05e, and the patches shared with the Windows client). See tv/app/src/main/jni/pyrowave-renderer/prebuilt/README.md.
#
# The Granite pin is deliberately newer than the b6cffd5 that 186f0393's checkout_granite.sh
# names (PYROWAVE_NAMED_GRANITE_COMMIT, still checked exactly): 53090429 brings Granite fa034b8e
# (no self-deadlock without timeline semaphores) and 68b76c13 (sync2 emulation), which Vulkan
# 1.1 devices such as the NVIDIA Shield TV need (docs/design/shield-tv-support.md). The engine
# and the Windows client stay on b6cffd5. The volk and Vulkan-Headers gitlink checks run against
# 53090429, which names the same commits as b6cffd5.
#
#   tv/tools/build-pyrowave.sh [--abi arm64-v8a,x86_64] [--host] [--upstream] [--out DIR]
#                              [--sources DIR] [--jobs 4] [--offline] [--check PREBUILT_DIR]
#                              [--fetch-only] [--print-ndk] [-h|--help]
#   tv/tools/build-pyrowave.sh --source-bundle DIR [--sources DIR] [--offline] [--out DIR]
#   tv/tools/build-pyrowave.sh --check-source-bundle FILE [--strict-bytes] [--out DIR]
#   tv/tools/build-pyrowave.sh --from-bundle FILE --sources NEW_OR_EMPTY_DIR [the build options]
#
#   The three bundle modes exclude each other and --print-ndk, and each takes only the options
#   shown; any other combination is refused, as is an empty path. --from-bundle takes every build
#   option: with --check PREBUILT_DIR it is the rebuild-and-compare of prebuilt/README.md (a real
#   NDK build).
#
#   --abi      Android ABIs to build (default arm64-v8a,x86_64), with the NDK that
#              tv/app/build.gradle names (ndkVersion), found in $ANDROID_NDK_ROOT, else
#              $ANDROID_HOME/ndk/<version> or $ANDROID_SDK_ROOT/ndk/<version>, else
#              ~/.local/share/android-build/sdk/ndk/<version>.
#   --host     instead a Linux x86_64 library with the system compiler, for the host decode
#              test (tv/tools/test-pyrowave-decode.sh); not shipped. It also gets the test
#              fault hook, patch 0020, which patches/series leaves out.
#   --upstream unpatched 186f0393 on the same Granite 53090429: no patches, no shader splice
#              (the control build for the decode test).
#   --out      output folder (default $PV_SCRATCH or ~/Work/.scratch/pv-dev, then
#              pyrowave-build/<patched|upstream>): <abi>/libpyrowave-shared.so, PROVENANCE,
#              and the work tree (src/, build-<abi>/).
#   --sources  git object cache for the fetched sources (default <scratch>/pyrowave-sources).
#   --jobs     parallel compile jobs (default 4).
#   --offline  use only what the cache already has.
#   --check    compare the fresh Android libraries with a checked-in prebuilt folder
#              (tv/tools/pyrowave/check-prebuilt.py). The source records, symbols, needed
#              libraries, alignment and SPIR-V bank are always errors; byte identity and the NDK
#              are errors by default (PYROWAVE_REQUIRE_IDENTICAL unset or 1), warnings with
#              PYROWAVE_REQUIRE_IDENTICAL=0.
#   --fetch-only stop once the sources are fetched, checked and extracted (no patches, no build).
#   --print-ndk print the ndkVersion tv/app/build.gradle names (exactly one, else an error) and exit.
#   --source-bundle DIR
#              instead of a build, write the library's Corresponding Source to DIR:
#              pyrovision-tv-pyrowave-<VERSION>-source.tar.zst (the upstream trees as pinned:
#              PyroWave, the two fix commits and their parents, Granite, volk, Vulkan-Headers,
#              from the same fetched, fsck'ed sources as a build; plus SOURCES.txt and
#              manifest/), and SOURCES-tv-pyrowave.txt beside it. The same pins (and zstd) give
#              the same bytes (tv/tools/pyrowave/source_bundle.py). It then checks the result as
#              --check-source-bundle does.
#   --check-source-bundle FILE
#              check a bundle against this script's pins, from the bundle alone (no network).
#              It proves the CONTENT is exactly the pinned sources. The file is one zstd frame
#              with nothing before or after it (a few trivial padding tricks are refused). Its
#              content, walked first against what the writer emits, is byte for byte the
#              canonical tar of the pinned trees (each file hashed to its commit's tree), with
#              SOURCES.txt and manifest/ as the pins give them. The checked-in prebuilt's
#              PROVENANCE names those pins and the patch series and records the libraries' sha256.
#              It does not prove that the compressed encoding carries nothing else, because zstd
#              encoders have choices; --strict-bytes does: with it, the file must also be byte for
#              byte what --source-bundle makes with this zstd, which holds only for the maker's
#              zstd version (the release job checks that way, and --source-bundle checks its own
#              result so too). It works in a private folder in $TMPDIR (else /tmp), removed on
#              exit, or in --out, where its inputs bundle-entries.txt and bundle-pins.txt stay.
#              It creates no other folder.
#   --from-bundle FILE
#              build from a bundle instead of github.com: check it as above, put its objects in
#              the --sources cache (required: a new or empty folder), then go on with --offline
#              (steps: prebuilt/README.md).
#   PYROWAVE_EXTRA_CFLAGS
#              environment: more C and C++ flags for every ABI (sanitizers, a define). CMake puts
#              Release's -O3 -DNDEBUG after them, so an -O flag here has no effect. PROVENANCE
#              records them as extra_cflags, which the checks of the shipped libraries refuse, and
#              --check refuses to run with it set.
#   -h, --help this text (the comment block at the top of the script).
#
# Fetches only from github.com, each commit by its full id, into a cache; each build copies the
# pinned commits from it into fresh repositories, runs git fsck there, and hashes the extracted
# files itself against the commits' trees. Heavy: run it as tools/dev/pv-lock run -- tv/tools/build-pyrowave.sh ...
set -euo pipefail

PYROWAVE_URL=https://github.com/Themaister/pyrowave
PYROWAVE_COMMIT=186f0393b77f7755953b5ecde994bb1cec2e4155
PYROWAVE_IDWT_FIX_COMMIT=a0d2e71e98b85f6a23f62407df21a39e9745b875
PYROWAVE_DEQUANT_FIX_COMMIT=a32b05e03d70826b19d4d11ff74fe166ed74371b
GRANITE_URL=https://github.com/Themaister/Granite
GRANITE_COMMIT=53090429539bf3404250d18fe58db971f0907c04
PYROWAVE_NAMED_GRANITE_COMMIT=b6cffd5ce81f540f0855e6778428483e14763d9b
VOLK_URL=https://github.com/zeux/volk
VOLK_COMMIT=47cddf7ed97b94118a08aacb548a411188e016cc
VULKAN_HEADERS_URL=https://github.com/KhronosGroup/Vulkan-Headers
VULKAN_HEADERS_COMMIT=6802bb4733b63ed5efd3adb308a6c885ef180ea1
SPLICED_SLANGMOSH_SHA256=cee3bc87fca991e56b683db57b1f2d8558c7de2d1c78d7d44fa03a4934431cc0
ANDROID_API=26
PAGE_SIZE=16384

tv_dir=$(cd "$(dirname "$0")/.." && pwd)
tools="$tv_dir/tools/pyrowave"
scratch=${PV_SCRATCH:-$HOME/Work/.scratch/pv-dev}

abis=arm64-v8a,x86_64
host=0
fault_hook_patch=0020-pyrovision-granite-test-fault-hook.patch
variant=patched
out=
sources=
jobs=4
offline=0
check=
print_ndk=0
fetch_only=0
source_bundle=
check_bundle=
from_bundle=
strict_bytes=0
given=()
while (($#)); do
  given+=("$1")
  case $1 in
    --abi|--out|--sources|--jobs|--check|--source-bundle|--check-source-bundle|--from-bundle)
      [[ -n ${2:-} ]] || { echo "build-pyrowave.sh: $1 needs a value (an empty one is refused)" >&2; exit 2; } ;;&
    --abi) abis=$2; shift 2 ;;
    --host) host=1; shift ;;
    --upstream) variant=upstream; shift ;;
    --out) out=$2; shift 2 ;;
    --sources) sources=$2; shift 2 ;;
    --jobs) jobs=$2; shift 2 ;;
    --offline) offline=1; shift ;;
    --check) check=$(cd "$2" && pwd); shift 2 ;;
    --print-ndk) print_ndk=1; shift ;;
    --fetch-only) fetch_only=1; shift ;;
    --source-bundle) source_bundle=$2; shift 2 ;;
    --check-source-bundle) check_bundle=$(realpath -m "$2"); shift 2 ;;
    --from-bundle) from_bundle=$(realpath -m "$2"); shift 2 ;;
    --strict-bytes) strict_bytes=1; shift ;;
    -h|--help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "build-pyrowave.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
gradle_ndk() {
  local v n
  v=$(sed -n -E 's@^[[:space:]]*ndkVersion[[:space:]]+"([0-9.]+)"[[:space:]]*(//.*)?$@\1@p' "$tv_dir/app/build.gradle")
  n=$(grep -c . <<< "$v" || true)
  [[ $n == 1 ]] || { echo "build-pyrowave.sh: tv/app/build.gradle has $n ndkVersion lines, expected one" >&2; return 1; }
  printf '%s\n' "$v"
}
if ((print_ndk)); then
  [[ -z $source_bundle$check_bundle$from_bundle ]] ||
    { echo "build-pyrowave.sh: --print-ndk does not go with a bundle mode" >&2; exit 2; }
  gradle_ndk
  exit
fi
log() { printf '== %s\n' "$*"; }
die() { printf 'build-pyrowave.sh: %s\n' "$*" >&2; exit 1; }
cleanup=()
trap 'rm -rf "${cleanup[@]}"' EXIT
only_options() {
  local mode=$1 o
  shift
  for o in "${given[@]}"; do
    [[ $o == --* ]] || continue
    case " $mode $* " in *" $o "*) ;; *) die "$mode does not go with $o (it takes: $*)" ;; esac
  done
}
modes=0
for m in "$source_bundle" "$check_bundle" "$from_bundle"; do [[ -n $m ]] && modes=$((modes + 1)); done
((modes <= 1)) || die "--source-bundle, --check-source-bundle and --from-bundle exclude each other"
[[ -z $check_bundle ]] || only_options --check-source-bundle --out --strict-bytes
((strict_bytes == 0)) || [[ -n $check_bundle ]] || die "--strict-bytes goes only with --check-source-bundle"
[[ -z $source_bundle ]] || only_options --source-bundle --sources --offline --out
if [[ -n $from_bundle ]]; then
  [[ " ${given[*]} " == *" --sources "* ]] || die "--from-bundle needs --sources, a new or empty folder for the cache it fills"
  [[ ! -e $sources || -d $sources && -z $(ls -A "$sources") ]] || die "--from-bundle: --sources $sources must be new or empty"
fi
# Checked-in libraries built with the same flags would match this build
[[ -z $check || -z ${PYROWAVE_EXTRA_CFLAGS:-} ]] || die "--check does not go with PYROWAVE_EXTRA_CFLAGS: unset it"
if [[ -n ${PYROWAVE_TEST_UPSTREAM:-} ]]; then
  t=$PYROWAVE_TEST_UPSTREAM
  [[ $t == /* && -d $t && -f $t/pins.env ]] || { echo "build-pyrowave.sh: PYROWAVE_TEST_UPSTREAM must be a local folder with pins.env" >&2; exit 2; }
  ((fetch_only)) || [[ -n $source_bundle || -n $check_bundle ]] ||
    { echo "build-pyrowave.sh: PYROWAVE_TEST_UPSTREAM needs --fetch-only, --source-bundle or --check-source-bundle" >&2; exit 2; }
  echo "build-pyrowave.sh: TEST MODE, fixture upstreams in $t" >&2
  while IFS='=' read -r k v; do
    case $k in
      PYROWAVE_COMMIT|PYROWAVE_IDWT_FIX_COMMIT|PYROWAVE_DEQUANT_FIX_COMMIT|GRANITE_COMMIT|PYROWAVE_NAMED_GRANITE_COMMIT|VOLK_COMMIT|VULKAN_HEADERS_COMMIT)
        [[ $v =~ ^[0-9a-f]{40}$ ]] || { echo "build-pyrowave.sh: bad $k in pins.env" >&2; exit 2; }
        printf -v "$k" '%s' "$v" ;;
      '') ;;
      *) echo "build-pyrowave.sh: unknown key $k in pins.env" >&2; exit 2 ;;
    esac
  done < "$t/pins.env"
  PYROWAVE_URL=file://$t/pyrowave.git GRANITE_URL=file://$t/granite.git VOLK_URL=file://$t/volk.git
  VULKAN_HEADERS_URL=file://$t/vulkan-headers.git
fi
bundle_entries() {
  printf '%s\n' \
    "pyrowave pyrowave $PYROWAVE_COMMIT $PYROWAVE_URL" \
    "pyrowave-idwt-fix pyrowave $PYROWAVE_IDWT_FIX_COMMIT $PYROWAVE_URL" \
    "pyrowave-idwt-fix-parent pyrowave ^pyrowave-idwt-fix $PYROWAVE_URL" \
    "pyrowave-dequant-fix pyrowave $PYROWAVE_DEQUANT_FIX_COMMIT $PYROWAVE_URL" \
    "pyrowave-dequant-fix-parent pyrowave ^pyrowave-dequant-fix $PYROWAVE_URL" \
    "granite granite $GRANITE_COMMIT $GRANITE_URL" \
    "volk volk $VOLK_COMMIT $VOLK_URL" \
    "vulkan-headers vulkan-headers $VULKAN_HEADERS_COMMIT $VULKAN_HEADERS_URL"
}
bundle_pins() {
  local k
  for k in PYROWAVE_COMMIT PYROWAVE_IDWT_FIX_COMMIT PYROWAVE_DEQUANT_FIX_COMMIT GRANITE_COMMIT \
           PYROWAVE_NAMED_GRANITE_COMMIT VOLK_COMMIT VULKAN_HEADERS_COMMIT SPLICED_SLANGMOSH_SHA256; do
    printf '%s=%s\n' "$k" "${!k}"
  done
}
release_version=
if [[ -n $source_bundle || -n $check_bundle || -n $from_bundle ]]; then
  release_version=$(< "$tv_dir/../VERSION")
  [[ $release_version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$ ]] ||
    die "VERSION ($release_version) is not a version scripts/release.py accepts"
fi
bundle_prebuilt() {
  if [[ -n ${PYROWAVE_TEST_UPSTREAM:-} ]]; then
    log "test mode: the checked-in libraries are not checked against the fixture pins"
    return 0
  fi
  python3 -I -B "$tools/source_bundle.py" prebuilt --prebuilt "$tv_dir/app/src/main/jni/pyrowave-renderer/prebuilt" \
    --patches "$tools/patches" --entries "$out/bundle-entries.txt" --pins "$out/bundle-pins.txt"
}
bundle_verify() {
  bundle_entries > "$out/bundle-entries.txt"
  bundle_pins > "$out/bundle-pins.txt"
  local strict=()
  ((strict_bytes)) && strict=(--strict)
  python3 -I -B "$tools/source_bundle.py" verify "${strict[@]}" --bundle "$1" --work "$2" ${3:+--cache "$3"} \
    --entries "$out/bundle-entries.txt" --pins "$out/bundle-pins.txt" --version "$release_version"
}
if [[ -n $check_bundle ]]; then
  [[ -f $check_bundle ]] || die "no bundle $check_bundle"
  if [[ -n $out ]]; then
    case $(realpath -m "$out") in /tmp|/tmp/*) die "$out is under /tmp; use a scratch folder" ;; esac
    mkdir -p "$out"
    out=$(cd "$out" && pwd)
    cleanup+=("$out/source-bundle-check")
  else
    out=$(mktemp -d "${TMPDIR:-/tmp}/pyrowave-bundle-check.XXXXXX")
    cleanup+=("$out")
  fi
  bundle_verify "$check_bundle" "$out/source-bundle-check" || die "the bundle check failed (the reason is above)"
  bundle_prebuilt || die "the checked-in libraries are not the ones these sources build (PROVENANCE)"
  exit 0
fi
out=${out:-$scratch/pyrowave-build/$variant}
sources=${sources:-$scratch/pyrowave-sources}
[[ $jobs =~ ^[1-9][0-9]*$ ]] || { echo "build-pyrowave.sh: --jobs needs a number" >&2; exit 2; }
for d in "$out" "$sources"; do
  case $(realpath -m "$d") in
    /tmp|/tmp/*) echo "build-pyrowave.sh: $d is under /tmp (a tmpfs wiped on reboot); use a scratch folder" >&2; exit 2 ;;
  esac
done
mkdir -p "$out" "$sources"
out=$(cd "$out" && pwd)
sources=$(cd "$sources" && pwd)
export TMPDIR=${TMPDIR:-$scratch/tmp}
case $TMPDIR in /tmp|/tmp/*) export TMPDIR=$scratch/tmp ;; esac
mkdir -p "$TMPDIR"
export SOURCE_DATE_EPOCH=0 LC_ALL=C TZ=UTC
umask 022

if [[ -n $from_bundle ]]; then
  [[ -f $from_bundle ]] || die "no bundle $from_bundle"
  log "source cache $sources from $from_bundle"
  cleanup+=("$out/source-bundle-check")
  bundle_verify "$from_bundle" "$out/source-bundle-check" "$sources" || die "the bundle check failed (the reason is above); nothing was built"
  offline=1
fi
if [[ -n $source_bundle ]]; then
  [[ $variant == patched ]] || die "--source-bundle bundles what the shipped (patched) library is built from; drop --upstream"
  case $(realpath -m "$source_bundle") in
    /tmp|/tmp/*) die "$source_bundle is under /tmp; use a scratch folder" ;;
  esac
  mkdir -p "$source_bundle"
  source_bundle=$(cd "$source_bundle" && pwd)
fi

# No background maintenance: it rewrites the shallow file while the next fetch reads it
git_() {
  env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE -u GIT_OBJECT_DIRECTORY -u GIT_ALTERNATE_OBJECT_DIRECTORIES \
    -u GIT_CONFIG -u GIT_CONFIG_PARAMETERS -u GIT_CONFIG_COUNT -u GIT_CONFIG_SYSTEM -u GIT_NAMESPACE \
    -u GIT_EXEC_PATH -u GIT_SSH -u GIT_SSH_COMMAND -u GIT_PROXY_COMMAND -u GIT_ASKPASS \
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 \
    git -c core.hooksPath=/dev/null -c core.fsmonitor=false -c core.attributesFile=/dev/null \
    -c protocol.version=2 -c maintenance.auto=false -c gc.auto=0 "$@"
}
gits="$out/git"
rm -rf "$gits"
obtain_once() {
  local name=$1 url=$2 cache="$sources/$1.git" repo="$gits/$1.git" spec sha depth got out
  shift 2
  rm -rf "$repo"
  [[ -d $cache ]] || git_ init -q --bare --template= "$cache" || die "$name: git init of the cache failed"
  git_ init -q --bare --template= "$repo" || die "$name: git init failed"
  for spec; do
    sha=${spec%:*} depth=${spec#*:}
    if ! git_ -C "$cache" cat-file -e "$sha^{commit}" 2> /dev/null; then
      ((offline)) && die "$name $sha is not in $cache and --offline was given"
      log "fetch $name $sha"
      git_ -C "$cache" fetch -q --no-tags --depth "$depth" "$url" "$sha" ||
        die "could not fetch $name $sha from $url (git's message above): github.com unreachable, the commit gone, or a damaged cache; re-run when the network is back"
    fi
    git_ -C "$repo" fetch -q --no-tags --depth "$depth" "file://$cache" "$sha" ||
      die "$name: could not copy $sha from the cache $cache"
    got=$(git_ -C "$repo" rev-parse --verify "$sha^{commit}") || die "$name: $sha missing after the fetch"
    [[ $got == "$sha" ]] || die "$name: got $got for $sha"
    git_ -C "$repo" update-ref "refs/pins/$sha" "$sha" || die "$name: update-ref $sha failed"
  done
  if ! out=$(git_ -C "$repo" fsck --no-dangling --no-progress 2>&1); then
    printf '%s\n' "$out" >&2
    die "$name: git fsck failed in $repo"
  fi
}
obtain() {
  if (obtain_once "$@"); then
    return 0
  fi
  ((offline)) && die "$1: the cached source is unusable (above) and --offline was given"
  log "$1: the cached source is unusable (the reason is above); deleting it and fetching it again from github.com"
  rm -rf "${sources:?}/$1.git"
  (obtain_once "$@") || die "$1: still failing after a fresh fetch from github.com (the reason is above)"
}
pyrowave_specs=("$PYROWAVE_COMMIT:1")
[[ $variant == patched ]] && pyrowave_specs+=("$PYROWAVE_IDWT_FIX_COMMIT:2" "$PYROWAVE_DEQUANT_FIX_COMMIT:2")
obtain pyrowave "$PYROWAVE_URL" "${pyrowave_specs[@]}"
obtain granite "$GRANITE_URL" "$GRANITE_COMMIT:1"
obtain volk "$VOLK_URL" "$VOLK_COMMIT:1"
obtain vulkan-headers "$VULKAN_HEADERS_URL" "$VULKAN_HEADERS_COMMIT:1"

git_ -C "$gits/pyrowave.git" show "$PYROWAVE_COMMIT:checkout_granite.sh" > "$out/checkout_granite.sh" ||
  { rm -f "$out/checkout_granite.sh"; die "no checkout_granite.sh in $PYROWAVE_COMMIT"; }
if ! grep -qx "GRANITE_COMMIT=$PYROWAVE_NAMED_GRANITE_COMMIT" "$out/checkout_granite.sh"; then
  named=$(sed -n '/^GRANITE_COMMIT=/{p;q;}' "$out/checkout_granite.sh")
  rm -f "$out/checkout_granite.sh"
  die "PyroWave $PYROWAVE_COMMIT's checkout_granite.sh says '${named:-no GRANITE_COMMIT line}', expected PYROWAVE_NAMED_GRANITE_COMMIT=$PYROWAVE_NAMED_GRANITE_COMMIT"
fi
rm -f "$out/checkout_granite.sh"
gitlink() {
  local l
  l=$(git_ -C "$gits/granite.git" ls-tree "$GRANITE_COMMIT" "$1") || die "ls-tree $1 failed"
  awk '$2 == "commit" {print $3}' <<< "$l"
}
[[ $(gitlink third_party/volk) == "$VOLK_COMMIT" ]] || die "Granite's third_party/volk is not $VOLK_COMMIT"
[[ $(gitlink third_party/khronos/vulkan-headers) == "$VULKAN_HEADERS_COMMIT" ]] ||
  die "Granite's third_party/khronos/vulkan-headers is not $VULKAN_HEADERS_COMMIT"

if [[ -n $source_bundle ]]; then
  log "source bundle in $source_bundle"
  bundle_entries > "$out/bundle-entries.txt"
  bundle_pins > "$out/bundle-pins.txt"
  made=$(python3 -I -B "$tools/source_bundle.py" make --gits "$gits" --out-dir "$source_bundle" \
    --entries "$out/bundle-entries.txt" --pins "$out/bundle-pins.txt" --version "$release_version") ||
    die "could not make the source bundle"
  cleanup+=("$out/source-bundle-check")
  strict_bytes=1
  bundle_verify "$made" "$out/source-bundle-check" || die "the bundle just made does not check"
  bundle_prebuilt || die "the checked-in libraries are not the ones these sources build (PROVENANCE)"
  ls -l "$made" "$source_bundle/SOURCES-tv-pyrowave.txt"
  sha256sum "$made"
  exit 0
fi

src="$out/src"
log "source tree $src ($variant)"
rm -rf "$src"
mkdir -p "$src/pyrowave"
extract() {
  local listing="$out/tree-$1.lst"
  mkdir -p "$3"
  git_ -C "$gits/$1.git" archive --format=tar -o "$out/tree-$1.tar" "$2" || die "$1: git archive failed"
  tar -x -C "$3" --no-same-owner -f "$out/tree-$1.tar" || die "$1: tar failed"
  rm -f "$out/tree-$1.tar"
  git_ -C "$gits/$1.git" ls-tree -r -z "$2" > "$listing" || die "$1: ls-tree failed"
  [[ -s $listing ]] || die "$1: empty tree listing"
  python3 -I "$tools/verify_tree.py" "$3" "$listing" || die "$1: the extracted tree in $3 is not $2's"
  rm -f "$listing"
}
extract pyrowave "$PYROWAVE_COMMIT" "$src/pyrowave"
rmdir "$src/pyrowave/Granite" 2> /dev/null || true
extract granite "$GRANITE_COMMIT" "$src/pyrowave/Granite"
extract volk "$VOLK_COMMIT" "$src/pyrowave/Granite/third_party/volk"
extract vulkan-headers "$VULKAN_HEADERS_COMMIT" "$src/pyrowave/Granite/third_party/khronos/vulkan-headers"

if ((fetch_only)); then
  log "fetch-only: every source fetched, checked and extracted"
  exit 0
fi

patches=()
if [[ $variant == patched ]]; then
  series=$(python3 -I -B "$tools/source_bundle.py" series "$tools/patches") || die "no usable patch series (above)"
  mapfile -t patches <<< "$series"
  # The fault hook (0020) goes in the test library only: an environment variable arms it
  ((host)) && patches+=("$fault_hook_patch")
  for p in "${patches[@]}"; do
    log "patch $p"
    patch -d "$src/pyrowave" -p1 --fuzz=0 --no-backup-if-mismatch --quiet < "$tools/patches/$p"
  done
  same_as() {
    git_ -C "$gits/pyrowave.git" show "$2:$1" > "$out/same-as.tmp" || die "no $1 in $2"
    cmp -s "$out/same-as.tmp" "$src/pyrowave/$1" || die "$1 differs from $2's after the patches"
    rm -f "$out/same-as.tmp"
  }
  same_as shaders/idwt.frag "$PYROWAVE_IDWT_FIX_COMMIT"
  same_as shaders/wavelet_dequant.comp "$PYROWAVE_DEQUANT_FIX_COMMIT"
  hpp() { git_ -C "$gits/pyrowave.git" show "$1:shaders/slangmosh.hpp" > "$out/slangmosh-$2.hpp" || die "no slangmosh.hpp in $1"; }
  hpp "$PYROWAVE_COMMIT" base
  hpp "$PYROWAVE_IDWT_FIX_COMMIT" idwt-fix
  hpp "$PYROWAVE_IDWT_FIX_COMMIT^" idwt-fix-parent
  hpp "$PYROWAVE_DEQUANT_FIX_COMMIT" dequant-fix
  hpp "$PYROWAVE_DEQUANT_FIX_COMMIT^" dequant-fix-parent
  python3 -I "$tools/pyrowave_bank.py" splice "$out/slangmosh-base.hpp" "$src/pyrowave/shaders/slangmosh.hpp" \
    --take idwt_fs "$out/slangmosh-idwt-fix.hpp" "$out/slangmosh-idwt-fix-parent.hpp" \
    --take wavelet_dequant "$out/slangmosh-dequant-fix.hpp" "$out/slangmosh-dequant-fix-parent.hpp" \
    --report "$out/shader-modules.txt"
  rm -f "$out"/slangmosh-{idwt,dequant}-fix*.hpp
  mv "$out/slangmosh-base.hpp" "$out/slangmosh-186f0393.hpp"
  got=$(sha256sum "$src/pyrowave/shaders/slangmosh.hpp" | cut -d' ' -f1)
  [[ $got == "$SPLICED_SLANGMOSH_SHA256" ]] || die "spliced slangmosh.hpp is $got, expected $SPLICED_SLANGMOSH_SHA256"
else
  python3 -I "$tools/pyrowave_bank.py" list "$src/pyrowave/shaders/slangmosh.hpp" > "$out/shader-modules.txt"
  cp "$src/pyrowave/shaders/slangmosh.hpp" "$out/slangmosh-186f0393.hpp"
fi

generator=(-G "${PYROWAVE_CMAKE_GENERATOR:-Ninja}")
[[ -n ${PYROWAVE_CMAKE_GENERATOR:-} ]] || command -v ninja > /dev/null ||
  die "ninja not found (the reproducible build uses CMake's Ninja generator; apt: ninja-build)"
prefix_map() {
  printf -- '-ffile-prefix-map=%s=/pyrowave/src -ffile-prefix-map=%s=/pyrowave/build' "$src" "$1"
  [[ -n ${ndk:-} ]] && printf -- ' -ffile-prefix-map=%s=/ndk' "$ndk"
  return 0
}

build_one() {
  local abi=$1 bdir="$out/build-$1" cfg=()
  rm -rf "$bdir" "${out:?}/$abi"
  mkdir -p "$bdir" "$out/$abi"
  local cflags; cflags="$(prefix_map "$bdir")${PYROWAVE_EXTRA_CFLAGS:+ $PYROWAVE_EXTRA_CFLAGS}"
  if [[ $abi == host ]]; then
    cfg=(-DCMAKE_BUILD_TYPE=Release)
  else
    cfg=(-DCMAKE_TOOLCHAIN_FILE="$ndk/build/cmake/android.toolchain.cmake" -DANDROID_ABI="$abi"
         -DANDROID_PLATFORM="android-$ANDROID_API" -DCMAKE_BUILD_TYPE=Release)
  fi
  log "configure $abi"
  cmake -S "$src/pyrowave" -B "$bdir" "${generator[@]}" "${cfg[@]}" \
    -DCMAKE_C_FLAGS="$cflags" -DCMAKE_CXX_FLAGS="$cflags" \
    -DCMAKE_SHARED_LINKER_FLAGS="-Wl,-z,max-page-size=$PAGE_SIZE -Wl,--build-id=sha1" \
    -DCMAKE_EXPORT_COMPILE_COMMANDS=ON > "$bdir/configure.log" || { cat "$bdir/configure.log"; die "configure $abi failed"; }
  log "build $abi ($jobs jobs)"
  cmake --build "$bdir" --target pyrowave-shared -j "$jobs" > "$bdir/build.log" 2>&1 || { tail -50 "$bdir/build.log"; die "build $abi failed"; }
  local lib; lib=$(find "$bdir" -maxdepth 1 -type f -name 'libpyrowave-shared.so*' | head -1)
  [[ -n $lib ]] || die "no libpyrowave-shared.so in $bdir"
  if [[ $abi == host ]]; then
    cp "$lib" "$out/$abi/libpyrowave-shared.so"
  else
    "$ndk_bin/llvm-strip" --strip-unneeded -o "$out/$abi/libpyrowave-shared.so" "$lib"
  fi
}

ndk_version=
targets=()
if ((host)); then
  targets=(host)
else
  IFS=, read -r -a targets <<< "$abis"
  ndk_version=$(gradle_ndk) || die "no single ndkVersion in tv/app/build.gradle"
  ndk=
  for c in "${ANDROID_NDK_ROOT:-}" "${ANDROID_HOME:+$ANDROID_HOME/ndk/$ndk_version}" \
           "${ANDROID_SDK_ROOT:+$ANDROID_SDK_ROOT/ndk/$ndk_version}" "$HOME/.local/share/android-build/sdk/ndk/$ndk_version"; do
    if [[ -n $c && -f $c/source.properties ]] && grep -q "^Pkg.Revision = $ndk_version\$" "$c/source.properties"; then
      ndk=$c; break
    fi
  done
  [[ -n $ndk ]] || die "NDK $ndk_version (tv/app/build.gradle) not found; install ndk;$ndk_version with sdkmanager"
  ndk_bin="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
fi
for t in "${targets[@]}"; do
  case $t in arm64-v8a|x86_64|host) ;; *) die "unsupported ABI $t" ;; esac
  build_one "$t"
done

readelf_tool=llvm-readelf
[[ -n ${ndk_bin:-} ]] && readelf_tool="$ndk_bin/llvm-readelf"
command -v "$readelf_tool" > /dev/null || readelf_tool=readelf
{
  echo "# libpyrowave-shared.so, built by tv/tools/build-pyrowave.sh ($variant)"
  echo "pyrowave $PYROWAVE_URL $PYROWAVE_COMMIT"
  if [[ $variant == patched ]]; then
    echo "pyrowave-shaders-idwt_fs $PYROWAVE_URL $PYROWAVE_IDWT_FIX_COMMIT"
    echo "pyrowave-shaders-wavelet_dequant $PYROWAVE_URL $PYROWAVE_DEQUANT_FIX_COMMIT"
  fi
  echo "granite $GRANITE_URL $GRANITE_COMMIT"
  echo "volk $VOLK_URL $VOLK_COMMIT"
  echo "vulkan-headers $VULKAN_HEADERS_URL $VULKAN_HEADERS_COMMIT"
  for p in "${patches[@]}"; do
    echo "patch $p $(sha256sum "$tools/patches/$p" | cut -d' ' -f1)"
  done
  if [[ $variant == patched ]]; then
    echo "licence PyroWave, Granite and volk MIT, Vulkan-Headers Apache-2.0 or MIT; patch 0001 is from Vibepollo (GPL-3.0), so the library as shipped is GPL-3.0, with the app"
  fi
  echo "slangmosh.hpp $(sha256sum "$src/pyrowave/shaders/slangmosh.hpp" | cut -d' ' -f1)"
  echo "spirv_bank $(python3 -I "$tools/pyrowave_bank.py" bank-sha256 "$src/pyrowave/shaders/slangmosh.hpp")"
  echo "api_version $(sed -n 's/^#define PYROWAVE_API_VERSION_\(MAJOR\|MINOR\|PATCH\) \([0-9]*\)$/\2/p' "$src/pyrowave/pyrowave.h" | paste -sd.)"
  echo "pyrowave.h $(sha256sum "$src/pyrowave/pyrowave.h" | cut -d' ' -f1)"
  if [[ -n $ndk_version ]]; then
    echo "ndk $ndk_version"
    echo "android_platform android-$ANDROID_API"
    echo "compiler $("$ndk_bin/clang" --version | head -1)"
  else
    echo "compiler $(c++ --version | head -1)"
  fi
  echo "cmake $(cmake --version | head -1 | awk '{print $3}')"
  echo "generator ${generator[1]}"
  [[ -z ${PYROWAVE_EXTRA_CFLAGS:-} ]] || echo "extra_cflags $PYROWAVE_EXTRA_CFLAGS"
  echo "source_date_epoch $SOURCE_DATE_EPOCH"
  for t in "${targets[@]}"; do
    lib="$out/$t/libpyrowave-shared.so"
    flags=$(python3 -I -c '
import json, sys
cc = json.load(open(sys.argv[1]))
e = next(e for e in cc if e["file"].endswith("/pyrowave_c.cpp"))
cmd = e.get("command") or " ".join(e["arguments"])
for a, b in ((sys.argv[3], "<build>"), (sys.argv[2], "<src>"), (sys.argv[4], "<ndk>")):
    if a:
        cmd = cmd.replace(a, b)
print(cmd)' "$out/build-$t/compile_commands.json" "$src" "$out/build-$t" "${ndk:-}")
    echo "[$t]"
    echo "compile $flags"
    echo "link_flags $(sed -n 's/^CMAKE_SHARED_LINKER_FLAGS:STRING=//p' "$out/build-$t/CMakeCache.txt")"
    python3 -I "$tools/pyrowave_bank.py" elf-info "$lib" "$readelf_tool" "$out/$t/exported-symbols.txt"
    if python3 -I "$tools/pyrowave_bank.py" find-bank "$lib" "$src/pyrowave/shaders/slangmosh.hpp" > /dev/null; then
      echo "spirv_bank_embedded yes"
    else
      echo "spirv_bank_embedded NO"
    fi
  done
} > "$out/PROVENANCE"
cat "$out/PROVENANCE"
grep -q '^spirv_bank_embedded NO' "$out/PROVENANCE" && die "a library does not embed the expected SPIR-V bank"

if [[ -n $check ]]; then
  ((host)) && die "--check compares Android libraries; drop --host"
  python3 -I "$tools/check-prebuilt.py" "$check" "$out" "$readelf_tool" --ndk "$ndk_version"
fi
