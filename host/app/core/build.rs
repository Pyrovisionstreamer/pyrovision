//! Build identity: the git commit of the tree being built, as `PYROVISION_HOST_COMMIT`,
//! for crash files, the diagnostics bundle and the first log line. `PYROVISION_COMMIT`
//! overrides it (a build from a source tarball); without either it is "unknown".
//! `PYROVISION_PUBLIC_BUILD=1` makes a public build (`cfg(pyrovision_public)`); it needs
//! `PYROVISION_PUBLIC_URL` (the public repository's URL), as `PYROVISION_PUBLIC_REPO` ("owner/name").

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// "owner/name" of a GitHub repository URL (https or ssh).
fn github_repo(url: &str) -> Option<String> {
    let rest = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|p| url.strip_prefix(p))?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

fn main() {
    // A public build (report::PUBLIC_BUILD): "Send a report…" goes to the public repository's
    // issues instead of the private tester repo's (report::ReportTarget). The repository is
    // PYROVISION_PUBLIC_URL's, the one source of the public address (release.yml): a public
    // build without it doesn't build; any other build gets the placeholder
    // (report::PUBLIC_REPO_PLACEHOLDER), which it never uses.
    println!("cargo:rerun-if-env-changed=PYROVISION_PUBLIC_BUILD");
    println!("cargo:rerun-if-env-changed=PYROVISION_PUBLIC_URL");
    println!("cargo::rustc-check-cfg=cfg(pyrovision_public)");
    let mut public_repo = "OWNER/REPOSITORY".to_string();
    if std::env::var("PYROVISION_PUBLIC_BUILD").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=pyrovision_public");
        let url = std::env::var("PYROVISION_PUBLIC_URL").unwrap_or_default();
        public_repo = github_repo(url.trim()).unwrap_or_else(|| {
            panic!(
                "a public build (PYROVISION_PUBLIC_BUILD=1) needs PYROVISION_PUBLIC_URL, \
                 the public GitHub repository's URL (got {url:?})"
            )
        });
    }
    println!("cargo:rustc-env=PYROVISION_PUBLIC_REPO={public_repo}");
    println!("cargo:rerun-if-env-changed=PYROVISION_COMMIT");
    let commit = std::env::var("PYROVISION_COMMIT")
        .ok()
        .filter(|c| !c.trim().is_empty())
        .or_else(|| git(&["rev-parse", "--short=12", "HEAD"]));
    // Build again when HEAD moves: HEAD itself, the branch it points at, packed-refs and
    // HEAD's reflog (written on every commit, checkout and reset).
    // `--git-path` because `.git` is a file in a worktree; only files that exist (cargo
    // reruns the script on every build for a missing one).
    let mut refs = vec![
        "HEAD".to_string(),
        "packed-refs".to_string(),
        "logs/HEAD".to_string(),
    ];
    refs.extend(git(&["symbolic-ref", "-q", "HEAD"]));
    for r in refs {
        if let Some(path) = git(&["rev-parse", "--git-path", &r]) {
            if std::path::Path::new(&path).exists() {
                println!("cargo:rerun-if-changed={path}");
            }
        }
    }
    println!(
        "cargo:rustc-env=PYROVISION_HOST_COMMIT={}",
        commit.as_deref().unwrap_or("unknown")
    );
}
