#!/bin/bash
# shellcheck disable=SC2154  # repo, commit, version, release and the lists come from engine/UPSTREAM
# Corresponding Source of a Pyrovision Engine build (GPL-3.0 sections 1 and 6), for the release
# workflow. Run against the engine directory makepkg works in (or the repo's engine/).
#
#   engine-source.sh fetch  <engine dir>
#       Before the build: check out what the source bundle needs besides the Linux build's
#       submodules: the Windows build's (windows_submodules in engine/UPSTREAM), and the
#       build-deps FFmpeg sources the two builds use, at the commits LizardByte/build-deps pins.
#       Both make their FFmpeg with engine/scripts/build-ffmpeg.sh, without x264, x265 or
#       SVT-AV1 (owner decision 2026-11-22, hardware encoders only): Linux from FFmpeg,
#       nv-codec-headers and the Vulkan headers and loader, Windows from FFmpeg, nv-codec-headers
#       and AMF's public headers. build-deps' x264, x265_git and SVT-AV1 are neither fetched
#       nor bundled.
#   engine-source.sh bundle <engine dir> <out dir> [--public-tree]
#       After the build: write <out dir>/pyrovision-engine-<version>-source.tar.zst and a copy
#       of its SOURCES.txt next to it. The bundle stands on its own (nothing to attach):
#         SOURCES.txt          every upstream commit and patch, and how to build
#         PYROVISION_SOURCE_BUNDLE  a marker: tests that check files outside the engine (tv/)
#                              skip them in a bundle (regression_link_rate_session_wiring)
#         engine/              this repo's engine/ (patches, scripts, branding, packaging,
#                              UPSTREAM, NOTICE, README), scrubbed like the public snapshots
#                              (scripts/public-export.py scrub: the patches lose their
#                              co-author and session trailers, the test machines'
#                              hardware names are neutralised in their messages and hunk
#                              text and in .md files; it fails on any forbidden token
#                              left). The repo's own engine/patches stay as they are.
#         engine/work/vibepollo  upstream Vibepollo at the pinned commit, unpatched, with every
#                              submodule the Linux and the Windows builds use and the build-deps
#                              FFmpeg sources they build from (of AMF only the headers FFmpeg
#                              uses), no .git
#         manifest/            the commit and tree of each of those, the tree the bundled
#                              patches make, and the tree built (the same but for neutralised
#                              hardware names in comments the patches add, checked here line
#                              by line): scripts/ci/check-source-bundle.sh proves from them
#                              that the files are upstream's and that the bundled patches
#                              rebuild that tree (and the Windows installer's sources, which
#                              the patches add)
#         scripts/ci/, the engine and release workflows, LICENSE; engine/scripts/build-windows.sh
#                              builds and packages the Windows installer (cmake, cpack,
#                              build_bootstrapper.ps1 -ReleaseTag) and records the tree it built,
#                              which the release requires to be manifest "patched"
#       Not in it: host/ (the PC app; published in the public snapshot, not part of the engine's
#       source), docs/.
#       The Pyrovision files come from the repo this script is in; their engine/UPSTREAM and
#       patches must equal the engine dir's.
#       --public-tree: this repo is a public source snapshot (scripts/ci/public-tree.sh; refused
#       in the private one). No scrub: the export did it. The bundled files must be HEAD's, and
#       the bundled patches must make exactly the tree built.
set -euo pipefail

public_tree=0
args=()
for a in "$@"; do
  case $a in
    --public-tree) public_tree=1 ;;
    *) args+=("$a") ;;
  esac
done
set -- "${args[@]}"
mode=${1:-}
engine_dir=${2:-}
if [[ -z $mode || -z $engine_dir || ! -f $engine_dir/UPSTREAM ]]; then
  sed -n '3,51p' "$0" >&2
  exit 2
fi
engine_dir=$(cd "$engine_dir" && pwd)
here=$(cd "$(dirname "$0")/../.." && pwd)
# shellcheck source=/dev/null
source "$engine_dir/UPSTREAM"
src=$engine_dir/work/vibepollo
deps=$src/third-party/build-deps
[[ -d $src/.git || -f $src/.git ]] || { echo "error: $src is not fetched (run makepkg --nobuild or scripts/apply.sh first)" >&2; exit 1; }

die() {
  echo "error: $*" >&2
  exit 1
}

# shellcheck source=scripts/ci/public-tree.sh
source "$here/scripts/ci/public-tree.sh"
if ((public_tree)); then
  [[ $mode == bundle ]] || die "--public-tree goes only with bundle"
  why=$(not_public_tree "$here")
  [[ -z $why ]] || die "--public-tree: $why"
elif [[ $mode == bundle ]]; then
  [[ -f $here/scripts/public-export.py ]] || die "scripts/public-export.py isn't here, so nothing can scrub the bundle (in a public source snapshot: --public-tree)"
fi

# build-deps' FFmpeg sources the two builds compile (engine/scripts/build-ffmpeg.sh): Linux the
# first four, Windows FFmpeg, nv-codec-headers and AMF. Not x264, x265_git or SVT-AV1
ffmpeg_sources=(FFmpeg nv-codec-headers Vulkan-Headers Vulkan-Loader AMF)

# Every repo the bundle holds, as paths below $src: the Linux and Windows submodules, the
# nested ones, and the FFmpeg sources above
bundle_repos() {
  local nested d
  printf '%s\n' $submodules $windows_submodules
  for nested in $nested_submodules; do
    echo "${nested%%:*}/${nested#*:}"
  done
  for d in "${ffmpeg_sources[@]}"; do
    echo "third-party/build-deps/third-party/FFmpeg/$d"
  done
}

# The repo (of ". plus the list) that holds path $1: the longest proper prefix
parent_of() {
  local path=$1 best=. r
  for r in "${repos[@]}"; do
    [[ $r != . && $path == "$r"/* && ${#r} -gt ${#best} ]] && best=$r
  done
  echo "$best"
}

case $mode in
  fetch)
    # Shallow, at the pinned gitlinks; the Windows build's own (none has submodules the
    # build needs), then the build-deps FFmpeg sources the builds use, without recursion
    # shellcheck disable=SC2086  # space-separated paths
    git -C "$src" submodule update --init --depth 1 $windows_submodules
    git -C "$deps" submodule update --init --depth 1 --recommend-shallow -- "${ffmpeg_sources[@]/#/third-party/FFmpeg/}"
    git -C "$deps" submodule status
    ;;
  bundle)
    out=${3:-}
    [[ -n $out ]] || die "give an output directory"
    mkdir -p "$out"
    out=$(cd "$out" && pwd)
    engine_version="$version-pyrovision.$release"
    name=pyrovision-engine-$engine_version-source
    tarball=$out/$name.tar.zst

    # The Pyrovision side must be the one the engine was built from
    cmp -s "$engine_dir/UPSTREAM" "$here/engine/UPSTREAM" || die "$engine_dir/UPSTREAM differs from $here/engine/UPSTREAM"
    diff -rq "$engine_dir/patches" "$here/engine/patches" > /dev/null || die "$engine_dir/patches differs from $here/engine/patches"
    git -C "$src" cat-file -e "$commit^{commit}" || die "$src lacks the pinned commit $commit"
    # The patches never change a gitlink: the submodules are upstream's
    if ! diff <(git -C "$src" ls-tree -r "$commit" | awk '$2 == "commit"') \
              <(git -C "$src" ls-tree -r HEAD | awk '$2 == "commit"') > /dev/null; then
      die "the patched tree's submodule commits differ from upstream's"
    fi
    # The bundle must be what was built: an uncommitted change would be in the binaries and not
    # in the bundle's tree
    [[ -z $(git -C "$src" status --porcelain --untracked-files=no --ignore-submodules=all) ]] \
      || die "$src has uncommitted changes, so the build isn't the committed tree the bundle would hold"

    mapfile -t repos < <(echo .; bundle_repos | sort -u)
    stage=$out/.$name.stage
    rm -rf "$stage"
    top=$stage/$name
    mkdir -p "$top/manifest/commits"

    # 1. This repo's engine/, the build and packaging scripts: tracked files only
    # (no work trees, no makepkg leftovers), then the public scrub
    # tar fails on a tracked file that is missing here
    engine_bundle_files "$here" \
      | tar -C "$here" --null --no-recursion -T - -cf - | tar -C "$top" -xf -
    [[ ! -e $top/host ]] || die "host/ got into the bundle (the engine's source only)"
    if ((public_tree)); then
      skipped_scrub "the bundle's Pyrovision files"
    else
      python3 "$here/scripts/public-export.py" scrub "$top"
    fi

    # 2. Upstream, unpatched, as git stores it: a scratch repo borrows each repo's objects,
    # checks out the pinned commit with no attribute conversion (eol, filters), and notes
    # its tree. The pinned tree's gitlinks stay in it, so nested trees are upstream's too.
    exporter=$stage/.exporter
    git init -q "$exporter"
    printf '* -text -eol -filter -ident -working-tree-encoding -export-ignore -export-subst\n' > "$exporter/.git/info/attributes"
    manifest=$top/manifest/trees.txt
    {
      echo "# repo <path below engine/work/vibepollo> <commit> <tree of the bundled files>"
      echo "# link <path> <commit>: a gitlink of a bundled repo (bundled when it is a repo too)"
      echo "# patched <tree>: the tree engine/patches as bundled make of the pinned Vibepollo"
      echo "# built <tree>: the tree the binaries were built from. The bundled patches are the"
      echo "#   repo's scrubbed (no trailers, test hardware neutralised in messages and hunk text),"
      echo "#   so the two differ at most by those hardware names in comment and text lines the"
      echo "#   patches add; engine-source.sh checked that line by line when it made the bundle"
    } > "$manifest"
    dest=$top/engine/work/vibepollo
    for r in "${repos[@]}"; do
      dir=$src/$r
      [[ -e $dir/.git ]] || die "$r is not checked out (engine-source.sh fetch, scripts/apply.sh)"
      if [[ $r == . ]]; then
        c=$commit
      else
        c=$(git -C "$dir" rev-parse HEAD)
        p=$(parent_of "$r")
        pc=$([[ $p == . ]] && echo "$commit" || git -C "$src/$p" rev-parse HEAD)
        want=$(git -C "$src/$p" ls-tree "$pc" -- "${r#"$p"/}" | awk '{print $3}')
        [[ $c == "$want" ]] || die "$r is at $c, its parent pins $want"
      fi
      objects=$(cd "$dir" && realpath "$(git rev-parse --git-path objects)")
      echo "$objects" > "$exporter/.git/objects/info/alternates"
      git -C "$dir" cat-file commit "$c" > "$top/manifest/commits/$c"
      export GIT_DIR=$exporter/.git GIT_INDEX_FILE=$stage/.index GIT_WORK_TREE=$dest/${r#.}
      rm -f "$GIT_INDEX_FILE"
      mkdir -p "$GIT_WORK_TREE"
      git read-tree "$c"
      if [[ $r == third-party/build-deps/third-party/FFmpeg/AMF ]]; then
        # 1.2 GB of SDK binaries and samples: only what build-deps' cmake/ffmpeg/amf.cmake
        # uses, the public headers, and the licence
        git ls-files -z | { grep -zPv '^(amf/public/include/|LICENSE)' || true; } | git update-index -z --force-remove --stdin
      fi
      git checkout-index -a
      echo "repo $r $c $(git write-tree)" >> "$manifest"
      git ls-files -s | awk -v r="$r" '$1 == "160000" {print "link " (r == "." ? "" : r "/") $4 " " $2}' >> "$manifest"
      unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE
    done
    # The bundled (scrubbed) queue on the pin, as git am applies it: the tree the check
    # rebuilds. It may differ from the built tree only by the scrub's hardware names: every
    # changed line, neutralised (public-export.py neutralise), must be the bundled one.
    built=$(git -C "$src" rev-parse 'HEAD^{tree}')
    (cd "$src" && realpath "$(git rev-parse --git-path objects)") > "$exporter/.git/objects/info/alternates"
    export GIT_DIR=$exporter/.git GIT_INDEX_FILE=$stage/.index
    rm -f "$GIT_INDEX_FILE"
    git read-tree "$commit"
    for p in "$top"/engine/patches/*.patch; do
      git apply --cached --whitespace=nowarn "$p" || die "the bundled ${p##*/} doesn't apply (does the scrub change upstream's lines?)"
    done
    patched=$(git write-tree)
    if [[ $patched != "$built" ]]; then
      ((!public_tree)) || die "the snapshot's patches make tree $patched, not the built $built"
      git diff -U0 --no-color --no-renames --no-ext-diff "$built" "$patched" \
        | { grep -Ev '^(diff --git |index |--- |\+\+\+ |@@ )' || true; } > "$stage/.lines"
      ! grep -qv '^[-+]' "$stage/.lines" || die "the scrubbed queue's tree differs from the built one beyond changed lines"
      { grep '^-' "$stage/.lines" || true; } | cut -c2- | python3 "$here/scripts/public-export.py" neutralise > "$stage/.built-lines"
      { grep '^+' "$stage/.lines" || true; } | cut -c2- > "$stage/.patched-lines"
      cmp -s "$stage/.built-lines" "$stage/.patched-lines" \
        || die "the scrubbed queue's tree differs from the built one by more than the hardware names"
      echo "The bundled queue's tree $patched differs from the built $built only by $(grep -c '^+' "$stage/.lines") neutralised line(s)"
    fi
    unset GIT_DIR GIT_INDEX_FILE
    echo "patched $patched" >> "$manifest"
    echo "built $built" >> "$manifest"
    rm -rf "$exporter" "$stage/.index" "$stage/.lines" "$stage/.built-lines" "$stage/.patched-lines"

    # 3. SOURCES.txt
    {
      echo "Pyrovision Engine $engine_version: Corresponding Source"
      echo
      echo "Pyrovision repo commit: $(git -C "$here" rev-parse HEAD 2> /dev/null || echo unknown)"
      echo "Vibepollo: $repo"
      echo "  pinned commit $commit ($version)"
      echo "  patched with (in order, git am; as bundled: without co-author and session"
      echo "  trailers, test hardware names neutralised, manifest/trees.txt says what that changes):"
      for p in "$top"/engine/patches/*.patch; do
        echo "    ${p##*/}  sha256 $(sha256sum "$p" | cut -d' ' -f1)"
      done
      echo
      echo "Submodules in this bundle (path, commit): the Linux build's, the Windows build's"
      echo "(nvapi, ViGEmClient) and the build-deps FFmpeg sources the two builds use:"
      awk '$1 == "repo" && $2 != "." {print "  " $2 "  " $3}' "$manifest"
      echo "Submodules neither build uses (not in this bundle; engine/UPSTREAM says why):"
      awk '$1 == "repo" {r[$2] = 1} $1 == "link" {l[$2] = $3} END {for (p in l) if (!(p in r)) print "  " p "  " l[p]}' "$manifest" | sort
      echo
      echo "PyroWave and Granite (vendored in Vibepollo, third-party/pyrowave/VENDOR.txt):"
      sed -n '/^[A-Za-z-]*: *[0-9a-f]\{40\}/p' "$src/third-party/pyrowave/VENDOR.txt" | sed 's/^/  /'
      echo "  local patches: $(find "$src/third-party/pyrowave/patches" -maxdepth 1 -name "*.patch" -printf "%f " | sort)"
      echo
      echo "FFmpeg (statically linked):"
      echo "  LizardByte/build-deps $(git -C "$deps" rev-parse HEAD) tag $(git -C "$deps" describe --tags --exact-match 2> /dev/null || echo none)"
      echo "  Built from these sources by engine/scripts/build-ffmpeg.sh, without x264, x265 or"
      echo "  SVT-AV1 (hardware encoders only): on Linux by build.sh, without AMF; on Windows by"
      echo "  build-windows.sh (MSYS2 UCRT64), with AMF, QSV (MSYS2's libvpl), Media Foundation"
      echo "  and NVENC. Of AMF the bundle holds amf/public/include and the licence, the only part"
      echo "  the FFmpeg build uses."
      echo
      echo "CMake-downloaded build dependencies of this build (build/_deps, not GPL):"
      for d in "$engine_dir"/work/build/_deps/*-src; do
        [[ -d $d ]] && echo "  ${d##*/}"
      done
      lock=$src/third-party/libvirtualdisplay-release/windows-x64.json
      if [[ -f $lock ]]; then
        echo
        echo "Windows display driver (a separate program the Windows installer ships prebuilt):"
        echo "  $(grep -Po '"repository": *"\K[^"]+' "$lock") $(grep -Po '"tag": *"\K[^"]+' "$lock")," \
             "source revision $(grep -Po '"source_revision": *"\K[^"]+' "$lock") (third-party/libvirtualdisplay-release)"
      fi
      echo
      echo "To build: engine/work/vibepollo is upstream as pinned, unpatched and without .git."
      echo "scripts/ci/check-source-bundle.sh <this archive> makes it a git tree again (from"
      echo "manifest/), checks every file against the commits above, applies engine/patches with"
      echo "git am as engine/scripts/apply.sh does, and configures it with engine/scripts/build.sh;"
      echo "engine/scripts/build.sh then builds it (Linux; engine/packaging/arch/PKGBUILD packages"
      echo "it). Windows: run the check with --keep, then engine/scripts/build-windows.sh in that"
      echo "tree (MSYS2 UCRT64, WiX 3.14): cmake configure and build, cpack -G WIX (Pyrovision.msi),"
      echo "build_bootstrapper.ps1 -ReleaseTag (PyrovisionSetup.exe), and windows-build.txt, the"
      echo "record of the tree it built and of every input (the app, the drivers) with its sha256."
      echo "The published installer's windows-build.txt must name this bundle's patched tree"
      echo "(check-source-bundle.sh <this archive> --windows-build windows-build.txt)."
      ((!public_tree)) || echo "Run the check from a checkout of the Pyrovision commit above, with --public-tree."
    } > "$top/SOURCES.txt"
    cp "$top/SOURCES.txt" "$out/SOURCES.txt"
    # The bundle's marker, at its top beside SOURCES.txt: the engine's tests that check files outside
    # the engine (the TV's ANNOUNCE keys, regression_link_rate_session_wiring) skip them, with a
    # message, in a tree that has it and no .git there (a bundle has no tv/; a checkout has a .git)
    echo "Pyrovision Engine $engine_version: Corresponding Source bundle (no tv/; the release tag's repo holds it)" \
      > "$top/PYROVISION_SOURCE_BUNDLE"

    tar -C "$stage" --sort=name --owner=0 --group=0 --numeric-owner -cf - "$name" \
      | zstd -q -T0 -19 -f -o "$tarball"
    rm -rf "$stage"
    ls -l "$out/SOURCES.txt" "$tarball"
    ;;
  *)
    echo "unknown mode '$mode' (fetch or bundle)" >&2
    exit 2
    ;;
esac
