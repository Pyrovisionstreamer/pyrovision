#!/bin/bash
# Build and package Pyrovision for Windows: the engine (patched Vibepollo), its MSI with the app
# in it (Pyrovision.msi) and the setup EXE (PyrovisionSetup.exe), the way a release is built. The
# GPL source bundle carries this script (scripts/ci/engine-source.sh), so the bundle says how the
# shipped installer is made.
#
#   build-windows.sh --host-dir DIR --release-tag TAG [--out DIR] [--vhf-package DIR] [--tests]
#
# Run it in an MSYS2 UCRT64 shell on Windows x64 (upstream's toolchain: .github/workflows/
# ci-windows.yml at the pinned commit lists the pacman packages), with WiX Toolset 3.14 on PATH
# (CPack's WIX generator: candle.exe, light.exe) and Windows PowerShell 5.1 (the setup EXE is
# compiled by packaging/windows/bootstrapper/build_bootstrapper.ps1 with the .NET Framework 4.8
# csc.exe). No .NET SDK, Node.js or Visual Studio: the web UI, Playnite and WebRTC are off.
#
# The source: engine/work/vibepollo, exactly engine/patches applied with git am on the pinned
# commit (engine/scripts/apply.sh does that; in an unpacked source bundle,
# scripts/ci/check-source-bundle.sh <bundle> --keep leaves that tree in .check/). The build
# refuses any other tree: a local commit, an uncommitted, untracked or ignored file (submodules
# too), a submodule not at its pin. A fix goes into engine/patches first (a new patch, or folded into the one it fixes).
# For a release, build from the release's source bundle, whose patches are the published ones.
#
# What goes in, besides that tree (each recorded with its SHA-256 in windows-build.txt):
#   --host-dir DIR     the app, built separately (GPL-3.0-only; not in the engine's source bundle):
#                      pyrovision-host.exe, LICENSE, NOTICE, THIRD-PARTY-NOTICES. The MSI
#                      installs it as pyrovision.exe (cmake PYROVISION_HOST_DIR).
#   engine/NOTICE      the engine's notice (cmake PYROVISION_ENGINE_NOTICE)
#   the drivers        prebuilt, each a separate program the MSI carries: the virtual display
#                      driver (third-party/libvirtualdisplay-release/windows-x64.json pins the
#                      release and its hashes) and the virtual gamepad driver
#                      (cmake/packaging/windows_virtual_gamepad_contract.cmake pins
#                      Nonary/libvirtualgamepad's release, its SHA-256 and source revision);
#                      cmake downloads and checks both, or --vhf-package DIR gives the gamepad
#                      package already downloaded; either way this script checks the packed
#                      files against those pins (and --vhf-package before it is used)
#   FFmpeg             built here from the tree's build-deps sources by build-ffmpeg.sh, without
#                      x264, x265 or SVT-AV1 (owner decision 2026-11-22, hardware encoders only;
#                      NVENC, AMF, QSV and Media Foundation kept), into engine/work/ffmpeg-windows
#                      (kept between runs, built again when an input changes). LizardByte's
#                      prebuilt Windows archive has all three software encoders and can't be
#                      configured, so it is no longer used
#   MSYS2 packages     the static libraries the engine links (pacman -Q recorded; their
#                      licences go to windows-build-licences.tar, published with the installer),
#                      and the FFmpeg build's tools: make, pkgconf, diffutils,
#                      mingw-w64-ucrt-x86_64-nasm (build-ffmpeg.sh says which one is missing)
#   --release-tag TAG  the testers' release the installer is published on: the setup's "Get
#                      source" opens that release's page, where the source bundle sits
#                      (build_bootstrapper.ps1 -ReleaseTag)
#
# Steps: cmake configure (Ninja, Release) and build, cpack -G WIX (cmake --build --target
# package_msi), the staged drivers put back, then build_bootstrapper.ps1 -ReleaseTag. --tests
# also builds the unit tests and runs ctest. Out (default engine/work/windows-out): Pyrovision.msi,
# PyrovisionSetup.exe, uninstall.exe and windows-build.txt, the release's record of this build:
#   source_tree      the tree built (git rev-parse HEAD^{tree}); the release requires it to be
#                    the source bundle's patched tree (check-source-bundle.sh --windows-build,
#                    release-manifest.py build)
#   upstream_commit, engine_version, patches_sha256, release_tag, toolchain versions,
#   ffmpeg           build-deps' commit, the FFmpeg build's stamp and the encoders it has
#   gamepad_driver, display_driver   their pins, checked
#   msys2 <package> <version>                the UCRT64 packages installed
#   input <sha256> <file>   every file CPack packed (_CPack_Packages, the app, the drivers and
#                           pyrovision-safe-fs.dll among them), the app's folder, the FFmpeg
#                           libraries the engine links
# The record is this build's own report: until CI builds Windows, nothing but the person who ran
# it vouches for it. The release checks that it names the bundle's tree and queue.
#   output <sha256> <file>  the MSI and the EXEs
set -euo pipefail

engine_dir=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source=/dev/null
source "$engine_dir/UPSTREAM"
src=$engine_dir/work/vibepollo
build=$engine_dir/work/build-windows
out=$engine_dir/work/windows-out
host_dir=
release_tag=
vhf_package=
tests=OFF

die() {
  echo "build-windows.sh: error: $*" >&2
  exit 1
}

while (($#)); do
  case $1 in
    --host-dir) host_dir=${2:?}; shift ;;
    --release-tag) release_tag=${2:?}; shift ;;
    --out) out=${2:?}; shift ;;
    --vhf-package) vhf_package=${2:?}; shift ;;
    --tests) tests=ON ;;
    -h | --help) sed -n '2,52p' "$0"; exit 0 ;;
    *) die "unknown argument '$1' (--help)" ;;
  esac
  shift
done
[[ -n $host_dir && -n $release_tag ]] || die "--host-dir and --release-tag are required (--help)"
[[ $release_tag =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "--release-tag may hold only letters, digits, '.', '_' and '-'"
for f in pyrovision-host.exe LICENSE NOTICE THIRD-PARTY-NOTICES; do
  [[ -f $host_dir/$f ]] || die "$host_dir has no $f"
done
host_dir=$(cd "$host_dir" && pwd)
# The app's notices must be the Windows app's (host/app/THIRD-PARTY-NOTICES.windows, made by
# scripts/host-notices.py --target x86_64-pc-windows-msvc): the Linux file lacks the crates only
# Windows builds (the notification plugin, WebView2). In a repository checkout the two must be
# byte-identical; in a source bundle (no host/) the file must at least say it is for that target.
win_notices=$engine_dir/../host/app/THIRD-PARTY-NOTICES.windows
if [[ -f $win_notices ]]; then
  # sha256sum (coreutils) rather than cmp: diffutils isn't in the Windows build's MSYS2 prerequisites
  [[ -f $host_dir/THIRD-PARTY-NOTICES \
     && $(sha256sum < "$host_dir/THIRD-PARTY-NOTICES") == "$(sha256sum < "$win_notices")" ]] \
    || die "$host_dir/THIRD-PARTY-NOTICES isn't host/app/THIRD-PARTY-NOTICES.windows: copy that file (scripts/host-notices.py --target x86_64-pc-windows-msvc --output host/app/THIRD-PARTY-NOTICES.windows)"
else
  grep -q '(target x86_64-pc-windows-msvc)' "$host_dir/THIRD-PARTY-NOTICES" \
    || die "$host_dir/THIRD-PARTY-NOTICES isn't the Windows app's notices (its header must name the target x86_64-pc-windows-msvc)"
fi
# The setup shows this LICENSE on its licence page (no tick since patch 0259):
# in a repository checkout it must be host/app/LICENSE, not a copy left by an older Host build
app_license=$engine_dir/../host/app/LICENSE
if [[ -f $app_license ]]; then
  [[ $(sha256sum < "$host_dir/LICENSE") == "$(sha256sum < "$app_license")" ]] \
    || die "$host_dir/LICENSE isn't host/app/LICENSE: copy that file"
fi
[[ ${MSYSTEM:-} == UCRT64 ]] || die "run this in an MSYS2 UCRT64 shell (MSYSTEM is '${MSYSTEM:-}')"
for tool in cmake ninja gcc git sha256sum curl pacman nm candle.exe light.exe powershell.exe; do
  command -v "$tool" > /dev/null || die "$tool isn't on PATH"
done

# 1. The tree must be exactly the queue on the pin: no local commit, no uncommitted, untracked or
# ignored file (in submodules too), every submodule at its pin
[[ -d $src/.git || -f $src/.git ]] || die "$src isn't a git tree (engine/scripts/apply.sh, or check-source-bundle.sh --keep)"
dirty=$(git -C "$src" status --porcelain --ignored --untracked-files=all --ignore-submodules=none) \
  || die "git status failed in $src"
[[ -z $dirty ]] || die "$src has uncommitted, untracked or ignored files: put fixes into engine/patches and run apply.sh again
$(head -5 <<< "$dirty")"
dirty=$(git -C "$src" submodule foreach --quiet --recursive 'git status --porcelain --ignored --untracked-files=all') \
  || die "git status failed in a submodule of $src"
[[ -z $dirty ]] || die "a submodule of $src has changed, untracked or ignored files
$(head -5 <<< "$dirty")"
git -C "$src" cat-file -e "$commit^{commit}" 2> /dev/null || die "$src lacks the pinned commit $commit"
sub_status=$(git -C "$src" submodule status --recursive) || die "git submodule status failed in $src"
if grep -q '^[+U]' <<< "$sub_status"; then
  die "a submodule of $src isn't at its pinned commit (git submodule status)"
fi
# shellcheck disable=SC2154  # submodules and windows_submodules come from engine/UPSTREAM
for s in $submodules $windows_submodules; do
  [[ -n $(ls -A "$src/$s" 2> /dev/null) ]] \
    || die "$s is missing (scripts/ci/engine-source.sh fetch checks out the Windows build's submodules)"
done
scratch=$(mktemp -d "$engine_dir/work/.build-windows.XXXXXX")
# The build stages the pinned drivers into src_assets/windows/drivers (the display driver's files
# over the tracked ones, the gamepad package beside them), so a second run refused the tree (VM
# 0021 #14). The tree was clean above, so whatever is changed or new there now is this build's:
# put back when the script ends, whichever way
restore_drivers() {
  git -C "$src" checkout -q -- src_assets/windows/drivers 2> /dev/null || true
  git -C "$src" clean -fdq -- src_assets/windows/drivers 2> /dev/null || true
  # Two staged files are ignored by upstream's .gitignore (*.dll, and the gamepad's lock), so the
  # clean above (no -x, review of the r39 fixes L8) leaves them and the next run refused: by name
  rm -f -- "$src/src_assets/windows/drivers/sunshine/vulkan-layer/VkLayer_sunshine_hdr_x86.dll" \
    "$src/src_assets/windows/drivers/vhf-gamepad/release-lock.json"
}
trap 'rm -rf "$scratch"; restore_drivers' EXIT
shopt -s nullglob
patches=("$engine_dir"/patches/*.patch)
((${#patches[@]})) || die "no patches in $engine_dir/patches"
queue_tree=$(
  export GIT_INDEX_FILE=$scratch/index
  git -C "$src" read-tree "$commit"
  for p in "${patches[@]}"; do
    git -C "$src" apply --cached --whitespace=nowarn "$p" || die "${p##*/} doesn't apply to $commit"
  done
  git -C "$src" write-tree
)
source_tree=$(git -C "$src" rev-parse 'HEAD^{tree}')
[[ $source_tree == "$queue_tree" ]] \
  || die "$src (tree $source_tree) isn't engine/patches on $commit (tree $queue_tree): a local commit? Fold it into a patch"
patches_sha256=$(for p in "${patches[@]}"; do sha256sum "$p" | cut -d' ' -f1; done | sha256sum | cut -d' ' -f1)
echo "build-windows.sh: building tree $source_tree (${#patches[@]} patches on $commit)"

# The Windows version resources (cmake/prep/emit_windows_versioninfo.cmake, patch 0109) are
# 2.1.<release>.<slot>, the slot counted in hours from engine/UPSTREAM's windows_version_anchor:
# no upstream git tag is needed, so a fetch.sh tree (one commit deep) and an unpacked source
# bundle build alike. The setup shows the product's version, the repo's VERSION.
# shellcheck disable=SC2154  # windows_version_anchor comes from engine/UPSTREAM
[[ ${windows_version_anchor:-} =~ ^[0-9]+$ ]] || die "engine/UPSTREAM lacks windows_version_anchor (a Unix time)"
product_version=$(tr -d '[:space:]' < "$engine_dir/../VERSION") || die "no VERSION beside engine/"
[[ $product_version =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.][0-9A-Za-z.]+)?$ ]] || die "VERSION isn't a version: '$product_version'"

# 2. Configure and build. The version, as build.sh sets it (the tree's git history is our patch
# commits, so upstream's version logic must not ask git)
export BRANCH=pyrovision
export BUILD_VERSION="$version-pyrovision.$release"
export COMMIT=${COMMIT:-${commit:0:7}}
export RELEASE_DATE=${RELEASE_DATE:-$(git -C "$src" log -1 --format=%cI "$commit")}
# FFmpeg, built from the tree's build-deps sources without a software encoder (build-ffmpeg.sh
# checks the configure line, the build-deps patches and the encoders libavcodec.a has), outside
# the tree (which must stay clean) and handed to cmake. Its last line is the prefix
ffmpeg_out=$engine_dir/work/ffmpeg-windows
ffmpeg_log=$ffmpeg_out.log
CMAKE_BUILD_PARALLEL_LEVEL=${CMAKE_BUILD_PARALLEL_LEVEL:-4} \
  "$engine_dir/scripts/build-ffmpeg.sh" "$src/third-party/build-deps" "$ffmpeg_out" > "$ffmpeg_log" \
  || die "the FFmpeg build failed: $(tail -n 3 "$ffmpeg_log")"
ffmpeg_prefix=$(tail -n 1 "$ffmpeg_log")
[[ $ffmpeg_prefix == "$ffmpeg_out/ffmpeg" && -f $ffmpeg_prefix/lib/libavcodec.a ]] \
  || die "build-ffmpeg.sh gave no FFmpeg ($ffmpeg_log)"
ffmpeg_stamp=$(cat "$ffmpeg_out/.stamp")
ffmpeg_encoders=$(nm -g --defined-only "$ffmpeg_prefix/lib/libavcodec.a" 2> /dev/null \
  | grep -o 'ff_[a-z0-9_]*_encoder$' | sed 's/^ff_//; s/_encoder$//' | sort -u | tr '\n' ' ')
echo "build-windows.sh: FFmpeg without software encoders, encoders: $ffmpeg_encoders"

# The virtual gamepad driver's pins (cmake/packaging/windows_virtual_gamepad_contract.cmake)
pin() { grep -Pzo "set\\($1\\s+\"\\K[^\"]+" "$src/cmake/packaging/windows_virtual_gamepad_contract.cmake" | tr -d '\0'; }
vhf_tag=$(pin SUNSHINE_VHF_GAMEPAD_RELEASE_TAG)
vhf_sha=$(pin SUNSHINE_VHF_GAMEPAD_RELEASE_ASSET_SHA256)
[[ -n $vhf_tag && ${#vhf_sha} == 64 ]] || die "couldn't read the gamepad driver's pins"
# A release-lock.json names the pinned release (tag and archive SHA-256), and the package's
# install.ps1, cleanup.ps1 and manifest.json are the bytes it locks
check_vhf_lock() {
  # $2: where the scripts are, when not beside the lock (the MSI stages cleanup.ps1 under assets/)
  local dir=$1 lock=$1/release-lock.json f want scripts=${2:-$1}
  [[ -f $lock ]] || die "$dir has no release-lock.json"
  grep -Pq "\"release_tag\"\\s*:\\s*\"\\Q$vhf_tag\\E\"" "$lock" || die "$lock isn't release $vhf_tag"
  grep -Piq "\"release_asset_sha256\"\\s*:\\s*\"$vhf_sha\"" "$lock" || die "$lock isn't the archive $vhf_sha"
  for f in install.ps1 cleanup.ps1; do
    want=$(grep -Po "\"$f\"\\s*:\\s*\"\\K[0-9a-fA-F]{64}" "$lock" | head -1)
    local path=$dir/$f
    [[ -f $path ]] || path=$scripts/$f
    [[ ${want,,} == "$(sha256sum "$path" | cut -d' ' -f1)" ]] || die "$path isn't the locked one"
  done
  want=$(grep -Po '"manifest_sha256"\s*:\s*"\K[0-9a-fA-F]{64}' "$lock")
  [[ ${want,,} == "$(sha256sum "$dir/manifest.json" | cut -d' ' -f1)" ]] || die "$dir/manifest.json isn't the locked one"
}
[[ -z $vhf_package ]] || check_vhf_lock "$vhf_package"

cmake_args=(
  -S "$src" -B "$build" -G Ninja -Wno-dev
  -D FFMPEG_PREPARED_BINARIES="$ffmpeg_prefix"
  -D CMAKE_BUILD_TYPE=Release
  -D BUILD_WERROR=ON
  -D BUILD_TESTS="$tests"
  -D BUILD_DOCS=OFF
  -D BUILD_SUNSHINE_VIRTUAL_DISPLAY_DRIVER=OFF
  -D BUILD_VIRTUALDISPLAY_PROBE=OFF
  -D BUILD_VIRTUALDISPLAY_TOOLS=OFF
  -D BUILD_VIRTUALDISPLAY_VULKAN_LAYER=OFF
  -D SUNSHINE_ENABLE_WEBRTC=OFF
  -D SUNSHINE_ASSETS_DIR=assets
  -D PYROVISION_VERSION_ANCHOR="$windows_version_anchor"
  -D PYROVISION_PRODUCT_VERSION="$product_version"
  -D SUNSHINE_PRODUCT_NAME='Pyrovision Engine'
  # One tray icon for the product: the Pyrovision Host's. Built without tray support (patch
  # 0187 makes the option reach the code, as on Linux), the engine can't show one or its
  # toasts whatever its config says, and the MSI has no tray icons.
  -D SUNSHINE_ENABLE_TRAY=OFF
  -D SUNSHINE_PUBLISHER_NAME='Pyrovision'
  -D SUNSHINE_PUBLISHER_WEBSITE='https://github.com/Pyrovisionstreamer/pyrovision-testers'
  -D SUNSHINE_PUBLISHER_ISSUE_URL='https://github.com/Pyrovisionstreamer/pyrovision-testers/issues'
  -D PYROVISION_HOST_DIR="$host_dir"
  -D PYROVISION_ENGINE_NOTICE="$engine_dir/NOTICE"
  -D SUNSHINE_BUNDLE_VHF_GAMEPAD_DRIVER=ON
)
[[ -n $vhf_package ]] && cmake_args+=(-D SUNSHINE_LIBVIRTUALGAMEPAD_PREBUILT_DIR="$(cd "$vhf_package" && pwd)")
# The Python and PowerShell regression tests register only when cmake finds Python (PYTHON3, or
# python3/python on PATH; a Windows Python, which the tests run as)
python3=${PYTHON3:-$(command -v python3 || command -v python || true)}
[[ -n $python3 ]] && cmake_args+=(-D Python3_EXECUTABLE="$python3")
cmake "${cmake_args[@]}"
cmake --build "$build" --target all
# Hardware encoders only: no x264, x265 or SVT-AV1 version banner in what was built (the check
# scripts/ci/check-licences.sh makes on the Linux engine)
[[ -f $build/pyrovision-engine.exe ]] || die "the build made no $build/pyrovision-engine.exe (the engine; patch 0076)"
banners=$(grep -a -o -E 'x264 - core|HEVC encoder version|SVT-AV1 Encoder Lib' "$build/pyrovision-engine.exe" | sort -u || true)
[[ -z $banners ]] || die "the engine has a software encoder: $(tr '\n' ',' <<< "$banners")"
if [[ $tests == ON ]]; then
  (cd "$build" && ctest --output-on-failure)
fi

# 3. The MSI (CPack, WiX), then the setup EXE around it, its "Get source" on this release
rm -rf "$build/cpack_artifacts"
cmake --build "$build" --target package_msi
msis=("$build"/cpack_artifacts/*.msi)
((${#msis[@]} == 1)) || die "expected one MSI in $build/cpack_artifacts, found ${#msis[@]}"
# The staged drivers are in the MSI now; put the tracked ones back before the setup is built:
# build_bootstrapper.ps1 stamps the setup with `git describe --tags --dirty`, which saw the
# display driver's files over the tracked ones and gave "-dirty" (VM: the setup's ProductVersion).
# restore_drivers ignores its errors, so the tree is checked here
restore_drivers
[[ -z $(git -C "$src" status --porcelain --untracked-files=no) ]] \
  || die "$src still has changed tracked files after the drivers were put back: the setup's version would say -dirty"
win() { cygpath -w "$1"; }
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(win "$src/packaging/windows/bootstrapper/build_bootstrapper.ps1")" \
  -BuildDir "$(win "$build")" -MsiPath "$(win "${msis[0]}")" -ProductName Pyrovision -CompanyName Pyrovision \
  -AppLicensePath "$(win "$host_dir/LICENSE")" -ReleaseTag "$release_tag" -DisableSignPath
setup=$build/cpack_artifacts/PyrovisionSetup.exe
[[ -f $setup ]] || die "build_bootstrapper.ps1 made no $setup"

# 4. Out, and the record
mkdir -p "$out"
cp "${msis[0]}" "$out/Pyrovision.msi"
cp "$setup" "$out/PyrovisionSetup.exe"
cp "$build/uninstall.exe" "$out/uninstall.exe"
staged=$build/cpack_artifacts/_CPack_Packages
[[ -d $staged ]] || die "CPack left no $staged to record"

# The drivers the MSI carries are the pinned ones: every packed file of the display driver whose
# name the lock lists under driver/ (the .inf, .cat, .dll, ...) has the lock's SHA-256, and the gamepad package its pinned release-lock.json
vdd_lock=$src/third-party/libvirtualdisplay-release/windows-x64.json
matched=0
while read -r rel sha; do
  while IFS= read -r -d '' f; do
    [[ $(sha256sum "$f" | cut -d' ' -f1) == "${sha,,}" ]] || die "$f isn't the pinned display driver's ${rel} ($vdd_lock)"
    matched=$((matched + 1))
  done < <(find "$staged" -path '*drivers/sunshine/*' -name "${rel##*/}" -type f -print0)
done < <(sed -n '/"files"/,/}/p' "$vdd_lock" | grep -Po '"\K[^"]+(?=": "[0-9a-fA-F]{64}")|[0-9a-fA-F]{64}' | paste - - | grep '^driver/')
((matched >= 3)) || die "only $matched packed display driver files matched $vdd_lock"
vhf_staged=$(find "$staged" -path '*drivers/vhf-gamepad/release-lock.json' -type f -print -quit)
[[ -n $vhf_staged ]] || die "the MSI has no drivers/vhf-gamepad/release-lock.json"
vhf_scripts=$(find "$staged" -path '*assets/drivers/vhf-gamepad/cleanup.ps1' -type f -print -quit)
check_vhf_lock "$(dirname "$vhf_staged")" "$(dirname "${vhf_scripts:-$vhf_staged}")"

# The MSYS2 packages: the static libraries the engine links come from them (boost, openssl, curl,
# opus, miniupnpc, ...). All of the UCRT64 ones are recorded with their versions, and their
# licence folders are written next to the installer (windows-build-licences.tar), to publish
# with it: the source bundle is made on Linux before this build
licences=$out/windows-build-licences
rm -rf "$licences"
mkdir -p "$licences"
pacman -Q | grep '^mingw-w64-ucrt-x86_64-' > "$licences/pacman-Q.txt"
while read -r pkg _; do
  name=${pkg#mingw-w64-ucrt-x86_64-}
  [[ -d /ucrt64/share/licenses/$name ]] && cp -r "/ucrt64/share/licenses/$name" "$licences/"
done < "$licences/pacman-Q.txt"
# No account names in the archive (the build account's name was in every entry's owner and group until
# 2026-11-13, VM 0035): numeric owner 0, a fixed order and time, so the archive is the same on every build.
tar -C "$out" --owner=0 --group=0 --numeric-owner --sort=name --mtime='2026-01-01 00:00:00Z' \
  -cf "$out/windows-build-licences.tar" windows-build-licences
rm -rf "$licences"
record=$out/windows-build.txt
{
  echo "# Pyrovision Windows build record (engine/scripts/build-windows.sh)"
  echo "engine_version $BUILD_VERSION"
  echo "upstream_commit $commit"
  echo "source_tree $source_tree"
  echo "patches ${#patches[@]}"
  echo "patches_sha256 $patches_sha256"
  echo "release_tag $release_tag"
  echo "toolchain gcc $(gcc -dumpfullversion)"
  echo "toolchain cmake $(cmake --version | head -1 | awk '{print $3}')"
  echo "toolchain ninja $(ninja --version)"
  echo "toolchain wix $(candle.exe -? 2> /dev/null | grep -Pom1 'version \K[0-9.]+' || echo unknown)"
  echo "toolchain msystem $MSYSTEM $(uname -r)"
  echo "ffmpeg build-deps $(git -C "$src/third-party/build-deps" rev-parse HEAD) stamp $ffmpeg_stamp encoders $ffmpeg_encoders"
  echo "gamepad_driver $vhf_tag $vhf_sha"
  echo "display_driver $(grep -Po '"tag": *"\K[^"]+' "$vdd_lock") $(grep -Po '"archive_sha256": *"\K[^"]+' "$vdd_lock") ($matched files checked)"
  tar -xOf "$out/windows-build-licences.tar" windows-build-licences/pacman-Q.txt | sed 's/^/msys2 /'
  (cd "$ffmpeg_prefix/lib" && sha256sum libavcodec.a libavutil.a libswscale.a libcbs.a) \
    | sed -E 's#^([0-9a-f]{64}) [ *]#input \1 ffmpeg/lib/#'
  # "<sha256>  <name>" (names may hold spaces: everything after the two separators)
  (cd "$host_dir" && sha256sum pyrovision-host.exe LICENSE NOTICE THIRD-PARTY-NOTICES) \
    | sed -E 's#^([0-9a-f]{64}) [ *]#input \1 host-dir/#'
  (cd "$staged" && find . -type f ! -name '*.log' -print0 | LC_ALL=C sort -z | xargs -0 sha256sum) \
    | sed -E 's#^([0-9a-f]{64}) [ *]\./#input \1 _CPack_Packages/#'
  (cd "$out" && sha256sum Pyrovision.msi PyrovisionSetup.exe uninstall.exe windows-build-licences.tar) | sed -E 's#^([0-9a-f]{64}) [ *]#output \1 #'
} > "$record"
echo "build-windows.sh: wrote $out (Pyrovision.msi, PyrovisionSetup.exe, uninstall.exe, windows-build-licences.tar, windows-build.txt)"
echo "build-windows.sh: publish them with the source bundle whose manifest says 'patched $source_tree'"
