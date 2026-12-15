//! Repository contracts: the workflows (text level, no YAML parser), setup_repo_rules.sh, the
//! AGENTS/CLAUDE facts, the device runner's Swift logic checks and "no Python left".

mod common;

use common::*;
use std::path::Path;

fn text(relative: &str) -> String {
    std::fs::read_to_string(repo().join(relative)).unwrap_or_else(|e| panic!("{relative}: {e}"))
}

fn contains_all(name: &str, body: &str, tokens: &[&str]) {
    let missing: Vec<&&str> = tokens.iter().filter(|t| !body.contains(**t)).collect();
    assert!(missing.is_empty(), "{name} lacks {missing:?}");
}

#[test]
fn ci_has_reusable_linear_history_and_least_privilege_jobs() {
    let ci = text(".github/workflows/ci.yml");
    contains_all("ci.yml", &ci, &[
        "pull_request:", "types: [opened, synchronize, reopened]", "branches: [main]",
        "workflow_call:", "cancel-in-progress: true", "contents: read",
        "history:", "test:", "consistency:", "origin/main..HEAD",
        "rebase on main: git fetch && git rebase origin/main",
        "actions/checkout@v7", "actions/setup-node@v7",
    ]);
    assert!(!ci.contains("@v4"));
}

#[test]
fn ci_runs_rust_tests_and_full_package_and_consistency_checks() {
    let ci = text(".github/workflows/ci.yml");
    contains_all("ci.yml", &ci, &[
        "command -v swiftc", "cargo test --locked --manifest-path native/Cargo.toml",
        "cargo build --locked --release --manifest-path native/Cargo.toml",
        "cp native/target/release/fast-ios-device-test bin/fast-ios-device-test",
        "bash -n install.sh release.sh make-zip.sh", "shellcheck -S warning",
        "bin/fast-ios-device-test package-marketplaces",
        "npm pack --dry-run --json", "12 * 1024 * 1024",
        r#"startswith("assets/readme/") or startswith("build/") or startswith("native/") or endswith(".py")"#,
        r#"select(.path == "bin/fast-ios-device-test")"#,
        ".antigravity-plugin/plugin.json", "native/Cargo.toml", "## Unreleased",
        "sed -n '/^## Project overview/,$p'", r"raw\.githubusercontent\.com",
        "curl -LIfsS --retry 3",
    ]);
    for gone in ["setup-python", "pillow", "unittest", "python3"] {
        assert!(!ci.contains(gone), "ci.yml still mentions {gone}");
    }
}

#[test]
fn publish_reuses_ci_builds_a_universal_program_and_requires_main_and_environment() {
    let publish = text(".github/workflows/publish.yml");
    contains_all("publish.yml", &publish, &[
        "uses: ./.github/workflows/ci.yml", "needs: checks", "environment: npm",
        "git merge-base --is-ancestor", "origin/main", "actions/checkout@v7", "actions/setup-node@v7",
        "aarch64-apple-darwin", "x86_64-apple-darwin", "lipo -create", "lipo -archs",
        "dist/fast-ios-device-test fastSimulatorTest --help", "needs: build",
        "chmod +x bin/fast-ios-device-test", "npm publish --provenance",
    ]);
    assert!(!publish.contains("python"), "publish.yml still mentions python");
}

#[test]
fn upstream_sync_is_linear_and_can_open_a_pr() {
    let sync = text(".github/workflows/sync-upstream.yml");
    contains_all("sync-upstream.yml", &sync, &[
        r#"cron: "0 */6 * * *""#, "git rebase origin/main", "gh pr create --base main", "pull-requests: write",
    ]);
    let merge = regex::Regex::new(r"\bgit merge(?:\s|$)").unwrap();
    assert!(!merge.is_match(&sync), "sync-upstream.yml must not merge");
}

#[test]
fn repo_rules_script_is_dry_run_by_default_and_complete() {
    use std::os::unix::fs::PermissionsExt;
    let path = repo().join("scripts/setup_repo_rules.sh");
    assert!(path.metadata().unwrap().permissions().mode() & 0o111 != 0, "setup_repo_rules.sh is not executable");
    contains_all("setup_repo_rules.sh", &text("scripts/setup_repo_rules.sh"), &[
        "apply=false", "--dry-run", "--apply", "--include-admins", "--maintainer",
        r#""allow_merge_commit": false"#, r#""allow_squash_merge": false"#,
        r#""allow_rebase_merge": true"#, r#""delete_branch_on_merge": true"#,
        r#""history", "test", "consistency""#, r#""required_linear_history": true"#,
        r#""allow_force_pushes": false"#, r#""allow_deletions": false"#,
        "branches/main/protection", "environments/npm", r#""type": "User""#,
    ]);
}

/// A fork has an "upstream" remote; `gh repo view` would pick it and protect the wrong repository.
#[test]
fn repo_rules_script_targets_origin_not_upstream() {
    let script = text("scripts/setup_repo_rules.sh");
    assert!(!script.contains("$(gh repo view"));
    contains_all("setup_repo_rules.sh", &script, &["git remote get-url origin", "--repo)"]);
    let scratch = Scratch::new("repo-rules");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git").args(args).current_dir(&scratch.0).output().unwrap();
        assert!(ok.status.success(), "{}", output(&ok));
    };
    git(&["init", "-q", "."]);
    git(&["remote", "add", "origin", "git@github.com:owner/fork.git"]);
    git(&["remote", "add", "upstream", "https://github.com/other/original"]);
    let fake = scratch.path("bin");
    write_exec(&fake.join("gh"), "#!/bin/sh\ncase \"$*\" in *user*) echo me ;; *users/*) echo 1 ;; esac\n");
    let path = format!("{}:{}", fake.display(), std::env::var("PATH").unwrap_or_default());
    let ran = clean("/bin/bash", &[("PATH".into(), path), ("HOME".into(), scratch.0.display().to_string())])
        .arg(repo().join("scripts/setup_repo_rules.sh"))
        .current_dir(&scratch.0)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}", output(&ran));
    assert!(String::from_utf8_lossy(&ran.stdout).contains("repository=owner/fork "), "{}", output(&ran));
}

#[test]
fn agent_facts_remain_identical() {
    let facts = |name: &str| {
        let body = text(name);
        let at = body.find("## Project overview").unwrap_or_else(|| panic!("{name} has no ## Project overview"));
        body[at..].to_owned()
    };
    assert_eq!(facts("AGENTS.md"), facts("CLAUDE.md"));
}

/// The runner only runs on an iPhone; its pure logic compiles for the Mac with the checks beside it.
#[test]
fn device_runner_prompt_rules_and_settling() {
    let Some(swiftc) = on_path("swiftc") else {
        eprintln!("skipped: needs swiftc");
        return;
    };
    let repo = repo();
    let runner = repo.join("device-runner/UITests");
    let scratch = Scratch::new("runner-logic");
    let binary = scratch.path("checks");
    let built = std::process::Command::new(swiftc)
        .arg("-parse-as-library")
        .args(["PromptRules", "Settle", "Trail", "Gestures", "Requests"].map(|n| runner.join(format!("{n}.swift"))))
        .arg(repo.join("scripts/runner_logic_checks.swift"))
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", output(&built));
    let checks = std::process::Command::new(&binary).output().unwrap();
    assert!(checks.status.success(), "{}", output(&checks));
}

fn tracked_files(repo: &Path) -> Vec<String> {
    let listed = std::process::Command::new("git").arg("-C").arg(repo).args(["ls-files", "-z"]).output();
    if let Some(out) = listed.ok().filter(|o| o.status.success()) {
        return out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect();
    }
    // Not a git checkout (an unpacked archive): walk it.
    fn walk(dir: &Path, base: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let relative = path.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            if [".git", "native/target", "build", "node_modules"].contains(&relative.as_str()) {
                continue;
            }
            if path.is_dir() && !path.is_symlink() {
                walk(&path, base, found);
            } else {
                found.push(relative);
            }
        }
    }
    let mut found = vec![];
    walk(repo, repo, &mut found);
    found
}

// Ignored until the amplitude port lands (amplitude-tracking-test/scripts/*.py and
// scripts/test_amplitude_tracking.py are still here); then drop this #[ignore].
#[test]
#[ignore = "Python remains until the amplitude port lands"]
fn no_python_is_left() {
    let repo = repo();
    let python: Vec<String> = tracked_files(&repo)
        .into_iter()
        .filter(|relative| {
            let path = repo.join(relative);
            if relative.ends_with(".py") {
                return path.exists();
            }
            if path.is_symlink() || !path.is_file() {
                return false;
            }
            let head: Vec<u8> = std::fs::read(&path).map(|b| b.into_iter().take(128).collect()).unwrap_or_default();
            let first = String::from_utf8_lossy(&head);
            let first = first.lines().next().unwrap_or_default();
            first.starts_with("#!") && first.contains("python")
        })
        .collect();
    assert!(python.is_empty(), "Python is still here: {python:?}");
}
