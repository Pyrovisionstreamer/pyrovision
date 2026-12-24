#!/bin/bash
# Check an engine GPL source bundle (scripts/ci/engine-source.sh bundle) from the bundle alone:
#
#   check-source-bundle.sh <pyrovision-engine-…-source.tar.zst> [--configure] [--keep]
#                          [--windows-build <windows-build.txt>] [--public-tree]
#
# 1. Scope and personal parts: the engine bundle holds the engine only (no host/, no Host build
#    files, not the private export script), and none of the public snapshots' forbidden tokens
#    in anything but upstream's files (scripts/public-export.py scrub --check-only, the same list and
#    check as the public export; the upstream tree and commit objects are checked by 2).
# 2. Upstream, complete: unpacks it, makes engine/work/vibepollo a git tree again, and checks
#    that the files of it and of every bundled submodule hash to the tree of the commit
#    manifest/ names (whose objects are in manifest/commits and must hash to those commits:
#    the pins in SOURCES.txt and engine/UPSTREAM), and that every submodule engine/UPSTREAM
#    lists for the Linux and the Windows builds is there.
# 3. Patches: applies engine/patches with git am, strictly as engine/scripts/apply.sh does, and checks
#    that the result is manifest "patched", so the Windows installer's sources (WiX, the
#    setup EXE's C#, PowerShell) the patches add are reproduced exactly. That is the tree the
#    binaries were built from (manifest "built") but for the test hardware names the scrub
#    neutralised in lines the patches add; engine-source.sh checked that when bundling.
# 4. Configure: engine/scripts/build.sh --dry-run (the cmake arguments), or with --configure
#    a real cmake configure of the patched tree without CUDA (build.sh --no-cuda
#    --configure-only; needs the Linux build's packages, and builds FFmpeg from the bundle's
#    build-deps sources as every Linux build does, engine/scripts/build-ffmpeg.sh). The engine
#    itself isn't built.
# 5. With --windows-build: the record engine/scripts/build-windows.sh wrote for the Windows
#    installer must name this bundle's tree (source_tree = manifest "patched"), its upstream
#    commit, engine version and patch queue (patches_sha256), so the published installer was
#    built from exactly this source. The release requires it (docs/release.md).
#
# Unpacks into $CHECK_DIR (default: <bundle dir>/.check), emptied first and removed after a
# pass unless --keep (which leaves engine/work/vibepollo as the patched git tree: what
# engine/scripts/build-windows.sh builds a release from). Run from this repo (it reads
# scripts/public-export.py here).
#
# --public-tree: run from a public source snapshot (scripts/ci/public-tree.sh; refused in the
# private repository). Instead of the scrub in 1, every Pyrovision file in the bundle must be byte
# for byte this checkout's HEAD, which the export scrubbed, and none may be missing.
set -euo pipefail

bundle=
configure=0
keep=0
windows_build=
public_tree=0
while (($#)); do
  case $1 in
    --configure) configure=1 ;;
    --keep) keep=1 ;;
    --public-tree) public_tree=1 ;;
    --windows-build) windows_build=${2:-}; shift ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) bundle=$1 ;;
  esac
  shift
done
[[ -f $bundle ]] || { sed -n '2,38p' "$0" >&2; exit 2; }
if [[ -n $windows_build ]]; then
  [[ -f $windows_build ]] || { echo "no Windows build record $windows_build" >&2; exit 2; }
  windows_build=$(realpath "$windows_build")
  ! grep -q '^signatures test' "$windows_build" \
    || { echo "$windows_build is of a build signed with a test certificate" >&2; exit 1; }
fi
bundle=$(realpath "$bundle")
here=$(cd "$(dirname "$0")/../.." && pwd)
check_dir=${CHECK_DIR:-$(dirname "$bundle")/.check}
fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# shellcheck source=scripts/ci/public-tree.sh
source "$here/scripts/ci/public-tree.sh"
if ((public_tree)); then
  why=$(not_public_tree "$here")
  [[ -z $why ]] || fail "--public-tree: $why"
else
  [[ -f $here/scripts/public-export.py ]] || fail "scripts/public-export.py isn't here, so nothing can scrub the bundle (in a public source snapshot: --public-tree)"
fi

rm -rf "$check_dir"
mkdir -p "$check_dir"
tar -I zstd -xf "$bundle" -C "$check_dir"
top=$(find "$check_dir" -mindepth 1 -maxdepth 1 -type d)
[[ $(wc -l <<< "$top") == 1 && -f $top/SOURCES.txt && -f $top/manifest/trees.txt ]] \
  || fail "not an engine source bundle (one folder with SOURCES.txt and manifest/)"
v=$top/engine/work/vibepollo
manifest=$top/manifest/trees.txt
echo "Bundle $(basename "$bundle"): $(find "$top" -type f | wc -l) files, $(du -sh "$top" | cut -f1)"

# 1. The engine only, nothing personal. The Host is open source (owner, 2026-12-11) and
# published in the public snapshot, but this bundle is the engine's GPL source: Host files in it
# mean the bundling went wrong. public-export.py stays private.
[[ ! -e $top/host ]] || fail "host/ is in the bundle"
found=$(cd "$top" && find . -path ./engine/work -prune -o \( -name tauri.conf.json -o -name src-tauri -o -name host-notices.py -o -name public-export.py \) -print)
[[ -z $found ]] || fail "Host or private files in the engine bundle: $found"
echo "OK: no host/ and no Host build files"
if ((public_tree)); then
  skipped_scrub "the bundle"
  # SOURCES.txt, manifest/ and the marker are engine-source.sh's own output
  ours=$(cd "$top" && find . -path ./engine/work -prune -o -path ./manifest -prune -o -type d -o -print \
    | sed 's,^\./,,' | grep -vxF -e SOURCES.txt -e PYROVISION_SOURCE_BUNDLE | LC_ALL=C sort)
  while IFS= read -r f; do
    [[ -f $top/$f && ! -L $top/$f ]] || fail "$f in the bundle is not a regular file"
    [[ $(git -C "$here" rev-parse -q --verify "HEAD:$f") == $(git hash-object --no-filters "$top/$f") ]] \
      || fail "$f in the bundle is not this snapshot's"
  done <<< "$ours"
  missing=$(engine_bundle_files "$here" | tr '\0' '\n' | LC_ALL=C sort | LC_ALL=C comm -23 - <(echo "$ours"))
  [[ -z $missing ]] || fail "$(wc -l <<< "$missing") of this snapshot's files are not in the bundle: $(head -5 <<< "$missing" | paste -sd ' ')"
  echo "OK: the bundle's $(wc -l <<< "$ours") Pyrovision files are this snapshot's ($(git -C "$here" rev-parse HEAD))"
else
  python3 "$here/scripts/public-export.py" scrub --check-only "$top" --skip engine/work/vibepollo --skip manifest/commits \
    || fail "personal details in the bundle"
fi

# 2. Upstream as pinned, complete
# shellcheck source=/dev/null
source "$top/engine/UPSTREAM"
git init -q "$v"
git -C "$v" config core.autocrlf false
printf '* -text -eol -filter -ident -working-tree-encoding -export-ignore -export-subst\n' > "$v/.git/info/attributes"
mapfile -t repos < <(awk '$1 == "repo" {print $2}' "$manifest")
parent_of() {
  local path=$1 best=. r
  for r in "${repos[@]}"; do
    [[ $r != . && $path == "$r"/* && ${#r} -gt ${#best} ]] && best=$r
  done
  echo "$best"
}
for want in $submodules $windows_submodules $(for n in $nested_submodules; do echo "${n%%:*}/${n#*:}"; done); do
  printf '%s\n' "${repos[@]}" | grep -qxF "$want" || fail "submodule $want (engine/UPSTREAM) is not in the bundle"
done
n=0
while read -r kind r c tree; do
  [[ $kind == repo ]] || continue
  wt=$v/${r#.}
  [[ -d $wt ]] || fail "$r is missing"
  obj=$(git -C "$v" hash-object -t commit -w "$top/manifest/commits/$c")
  [[ $obj == "$c" ]] || fail "manifest/commits/$c hashes to $obj"
  # The repo's own files plus its gitlinks (bundled or not); the bundled ones are checked as repos
  excludes=() links=()
  while read -r _ path sha; do
    [[ $(parent_of "$path") == "$r" ]] || continue
    rel=${path#"${r#.}"}
    rel=${rel#/}
    excludes+=(":(exclude)$rel")
    links+=("$sha,$rel")
  done < <(awk '$1 == "link"' "$manifest")
  index=$v/.git/index
  [[ $r == . ]] || index=$check_dir/index.$((n++))
  rm -f "$index"
  (cd "$wt" && GIT_DIR=$v/.git GIT_WORK_TREE=$wt GIT_INDEX_FILE=$index git add -A -f -- . "${excludes[@]}")
  for l in "${links[@]}"; do
    GIT_DIR=$v/.git GIT_INDEX_FILE=$index git update-index --add --cacheinfo "160000,$l"
  done
  got=$(GIT_DIR=$v/.git GIT_INDEX_FILE=$index git write-tree)
  [[ $got == "$tree" ]] || fail "$r: the files make tree $got, the manifest says $tree"
  pinned=$(sed -n '1s/^tree //p' "$top/manifest/commits/$c")
  if [[ $pinned == "$tree" ]]; then
    echo "OK: $r = $c (tree $tree)"
  else
    echo "OK: $r = part of $c (tree $tree; the bundle holds part of it, SOURCES.txt says which)"
  fi
done < "$manifest"
[[ $(git -C "$v" rev-parse "$commit^{tree}") == "$(awk '$1 == "repo" && $2 == "." {print $4}' "$manifest")" ]] \
  || fail "the bundled Vibepollo isn't the whole of $commit"
echo "$commit" > "$v/.git/shallow"
git -C "$v" update-ref --no-deref HEAD "$commit"
[[ -z $(git -C "$v" status --porcelain --untracked-files=no --ignore-submodules=all) ]] \
  || fail "the work tree differs from $commit"
echo "OK: Vibepollo $version ($commit) and ${#repos[@]} repos in all, each byte for byte as pinned"

# 3. The patch queue rebuilds the tree the binaries came from
shopt -s nullglob
patches=("$top"/engine/patches/*.patch)
((${#patches[@]})) || fail "no patches in engine/patches"
# No background gc: it could still be writing .git when the check folder is removed
git -C "$v" -c gc.auto=0 -c maintenance.auto=false -c user.name=pyrovision -c user.email=pyrovision@localhost \
  am -q --no-3way "${patches[@]}" \
  || fail "the patches don't apply"
patched=$(awk '$1 == "patched" {print $2}' "$manifest")
built=$(awk '$1 == "built" {print $2}' "$manifest")
[[ -n $patched && -n $built ]] || fail "manifest/trees.txt lacks the patched or built tree"
[[ $(git -C "$v" rev-parse 'HEAD^{tree}') == "$patched" ]] \
  || fail "the patched tree is $(git -C "$v" rev-parse 'HEAD^{tree}'), the manifest says $patched"
installer=$(git -C "$v" ls-files packaging/windows | grep -cE '\.(wxs|wxi|cs|csproj|ps1|psm1)$' || true)
[[ -f $v/packaging/windows/bootstrapper/VibeshineInstaller.cs ]] || fail "the setup EXE's source is missing"
if [[ $patched == "$built" ]]; then
  echo "OK: ${#patches[@]} patches give tree $patched, the one built (with $installer installer sources in packaging/windows)"
else
  echo "OK: ${#patches[@]} patches give tree $patched (with $installer installer sources in packaging/windows): the" \
       "built $built but for the hardware names the scrub neutralised in lines the patches add (manifest/trees.txt)"
fi

# 4. Configure
commit_short=$(grep -Pom1 '^Pyrovision repo commit: \K[0-9a-f]{7}' "$top/SOURCES.txt" || echo unknown)
if ((configure)); then
  COMMIT=$commit_short "$top/engine/scripts/build.sh" --no-cuda --configure-only || fail "cmake configure failed"
  echo "OK: cmake configured the patched tree from the bundle (engine/work/build)"
else
  "$top/engine/scripts/build.sh" --no-cuda --dry-run > /dev/null || fail "build.sh --dry-run failed"
  echo "OK: build.sh --dry-run (pass --configure for a real cmake configure)"
fi

# 5. The Windows installer's record names this tree
if [[ -n $windows_build ]]; then
  field() { awk -v k="$1" '$1 == k {print $2; n++} END {if (n != 1) exit 1}' "$windows_build"; }
  w_tree=$(field source_tree) || fail "$windows_build has no single source_tree line"
  [[ $w_tree == "$patched" ]] \
    || fail "the Windows installer was built from tree $w_tree, this bundle's patched tree is $patched"
  [[ $(field upstream_commit || true) == "$commit" ]] || fail "the Windows build's upstream_commit isn't $commit"
  [[ $(field engine_version || true) == "$version-pyrovision.$release" ]] \
    || fail "the Windows build's engine_version isn't $version-pyrovision.$release"
  queue=$(for p in "${patches[@]}"; do sha256sum "$p" | cut -d' ' -f1; done | sha256sum | cut -d' ' -f1)
  [[ $(field patches_sha256 || true) == "$queue" ]] || fail "the Windows build's patches_sha256 isn't this bundle's queue"
  echo "OK: the Windows installer ($(awk '$1 == "output" {printf "%s ", $3}' "$windows_build")) was built from this bundle's tree $patched"
fi

((keep)) || rm -rf "$check_dir"
echo "PASS: $(basename "$bundle") is complete on its own"
