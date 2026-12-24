# shellcheck shell=bash
# For the source-bundle scripts' --public-tree mode (sourced): they run from a public source
# snapshot, which has neither scripts/public-export.py nor the denylist. The export scrubbed
# every file before the snapshot was committed, so the mode leaves out that scrub and nothing else.

# not_public_tree <repo>: prints why <repo> isn't a clean checkout of a public snapshot; prints
# nothing when it is one. The snapshot has PUBLIC_SNAPSHOT at its root (public/ in the private
# repository) and none of the paths below; both are looked for in HEAD too, so a sparse checkout
# or a deleted or copied file doesn't make the private repository pass.
not_public_tree() {
  local repo=$1 p err
  err=$(git -C "$repo" rev-parse -q --verify 'HEAD^{commit}' 2>&1 > /dev/null) \
    || { echo "git can't read HEAD of $repo${err:+: $err}"; return; }
  if ! git -C "$repo" cat-file -e HEAD:PUBLIC_SNAPSHOT 2> /dev/null; then
    echo "$repo has no PUBLIC_SNAPSHOT in HEAD: it isn't a public source snapshot"
    return
  fi
  for p in scripts/public-export.py public docs ci tools/dev; do
    if [[ -e $repo/$p ]] || git -C "$repo" cat-file -e "HEAD:$p" 2> /dev/null; then
      echo "$repo has $p: it is the private repository, where the scrub must run"
      return
    fi
  done
  # git compares neither the files a sparse checkout left out nor those marked assume-unchanged
  if git -C "$repo" ls-files -v | grep '^[a-zS] ' > /dev/null; then
    echo "$repo has files that git doesn't compare (a sparse checkout, skip-worktree or assume-unchanged)"
    return
  fi
  # Only what HEAD holds was scrubbed
  git -C "$repo" diff --quiet HEAD -- || echo "$repo has uncommitted changes, which nothing scrubbed"
}

# engine_bundle_files <repo>: this repository's files that the engine source bundle holds, each
# ending in NUL: the tracked files of engine/ and the build and packaging scripts. Not the owner's
# home test script, nor the private CI's own checks, which no build runs (they name its machines):
# public-export.py's EXCLUDE has them too, so a bundle holds the same files from either repository.
engine_bundle_files() {
  git -C "$1" ls-files -z --cached -- engine LICENSE VERSION scripts/ci \
    .gitea/workflows/engine.yml .gitea/workflows/release.yml \
    ':(exclude,glob)engine/packaging/container/sitting-*.sh' \
    ':(exclude)scripts/ci/gitleaks.sh' ':(exclude)scripts/ci/test-gitleaks.py' \
    ':(exclude)scripts/ci/check-windows-secrets.py' ':(exclude)scripts/ci/test-windows-secrets.py' \
    ':(exclude)scripts/ci/test-ci-win.py' ':(exclude)scripts/ci/test-headless-host.py' \
    ':(exclude)scripts/ci/check-source-text-tests.py' ':(exclude)scripts/ci/test-check-source-text-tests.py'
}

# skipped_scrub <what>: the line every script prints in this mode
skipped_scrub() {
  echo "SKIPPED (--public-tree): the personal-details scrub of $1. It needs the private denylist and ran before this snapshot was published"
}
