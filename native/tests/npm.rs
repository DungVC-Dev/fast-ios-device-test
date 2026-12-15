//! `npx fast-ios-device-test …` (npm/install.js) with stub agents, npx and bash on PATH, and the
//! engines' once-a-day update notice. Nothing reaches npm: FAST_IOS_LATEST_VERSION stands in for it.

mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::process::Stdio;

struct Npm {
    _scratch: Scratch,
    root: PathBuf,
    home: PathBuf,
    stubs: PathBuf,
    log: PathBuf,
    env: Vec<(String, String)>,
}

impl Npm {
    /// None without node: the test is skipped.
    fn new(binary: Binary) -> Option<Npm> {
        let Some(node) = on_path("node") else {
            eprintln!("skipped: needs node");
            return None;
        };
        let scratch = Scratch::new("npm");
        let root = tool_root(&scratch.path("tool"), binary);
        let home = scratch.path("home");
        let stubs = scratch.path("stubs");
        let log = scratch.path("calls.log");
        for name in ["codex", "claude", "agy", "gemini", "npx"] {
            write_exec(&stubs.join(name), &format!("#!/bin/sh\necho \"{name} $*\" >> '{}'\n", log.display()));
        }
        write_exec(&stubs.join("launchctl"), "#!/bin/sh\nexit 0\n");
        link(&node, &scratch.path("node-bin/node"));
        let version = serde_json::from_str::<serde_json::Value>(&read(&root.join("package.json"))).unwrap()["version"]
            .as_str()
            .unwrap()
            .to_owned();
        let env = vec![
            ("HOME".into(), home.display().to_string()),
            ("PATH".into(), format!("{}:{}:{SYSTEM_PATH}", stubs.display(), scratch.path("node-bin").display())),
            ("FAST_IOS_BIN_DIR".into(), home.join("bin").display().to_string()),
            ("FAST_IOS_INSTALL_DIR".into(), home.join("share").display().to_string()),
            ("FAST_IOS_LATEST_VERSION".into(), version),
            ("FAST_IOS_NO_UPDATE_CHECK".into(), "1".into()),
        ];
        std::fs::create_dir_all(&home).unwrap();
        Some(Npm { _scratch: scratch, root, home, stubs, log, env })
    }

    fn set(&mut self, key: &str, value: &str) {
        self.env.retain(|(k, _)| k != key);
        self.env.push((key.into(), value.into()));
    }

    fn npx(&self, args: &[&str]) -> (i32, String, String) {
        let out = clean("node", &self.env).arg(self.root.join("npm/install.js")).args(args).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        (out.status.code().unwrap_or(-1), stdout, output(&out))
    }

    fn calls(&self) -> Vec<String> {
        read(&self.log).lines().map(str::to_owned).collect()
    }

    /// A --link clone the launchers point into.
    fn linked_clone(&self) -> PathBuf {
        let clone = self.home.join("clone");
        std::fs::create_dir_all(clone.join(".git")).unwrap();
        write_exec(&clone.join("bin").join(PROGRAM), "#!/bin/sh\nexit 0\n");
        link(&clone.join("bin").join(PROGRAM), &self.home.join("bin/fastSimulatorTest"));
        clone
    }

    fn stub_bash(&self) {
        write_exec(&self.stubs.join("bash"), &format!("#!/bin/sh\necho \"bash $*\" >> '{}'\n", self.log.display()));
    }
}

fn skill_at(dir: &Path) {
    write(&dir.join("SKILL.md"), "x");
}

#[test]
fn older_package_hands_over_to_the_latest() {
    let Some(mut t) = Npm::new(Binary::Real) else { return };
    t.set("FAST_IOS_LATEST_VERSION", "999.0.0");
    let (code, _, out) = t.npx(&["update"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(t.calls(), ["npx --yes fast-ios-device-test@999.0.0 update"]);
}

#[test]
fn linked_clone_is_not_overwritten_and_plugins_update() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    let clone = t.linked_clone();
    skill_at(&t.home.join(".codex/plugins/cache/fast-ios-device-test/fast-ios-device-test/2.0.2/skills/fast-ios-device-test"));
    write(
        &t.home.join(".claude/plugins/installed_plugins.json"),
        r#"{"plugins": {"fast-ios-device-test@fast-ios-device-test": []}}"#,
    );
    let (code, stdout, out) = t.npx(&["update"]);
    assert_eq!(code, 0, "{out}");
    assert!(stdout.contains(&format!("git -C \"{}\" pull", clone.canonicalize().unwrap().display())), "{out}");
    assert!(!t.home.join("share").exists());
    assert_eq!(t.calls(), [
        "codex plugin marketplace upgrade fast-ios-device-test",
        "codex plugin add fast-ios-device-test@fast-ios-device-test",
        "claude plugin update fast-ios-device-test@fast-ios-device-test",
    ]);
}

#[test]
fn a_clone_in_the_install_folder_is_not_overwritten() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    let share = t.home.join("share");
    std::fs::create_dir_all(share.join(".git")).unwrap();
    write(&share.join("keep.txt"), "mine");
    let (code, stdout, out) = t.npx(&["update"]);
    assert_eq!(code, 0, "{out}");
    assert!(stdout.contains("git clone"), "{out}");
    assert_eq!(read(&share.join("keep.txt")), "mine");
}

#[test]
fn a_failed_plugin_update_fails_the_command() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    t.linked_clone();
    write_exec(&t.stubs.join("codex"), &format!("#!/bin/sh\necho \"codex $*\" >> '{}'\nexit 3\n", t.log.display()));
    skill_at(&t.home.join(".codex/plugins/cache/fast-ios-device-test/p/1/skills/fast-ios-device-test"));
    let (code, stdout, out) = t.npx(&["update"]);
    assert_eq!(code, 1, "{out}");
    assert!(stdout.contains("codex: the plugin update failed"), "{out}");
    assert!(!stdout.contains("restart Codex"), "{out}");
    assert_eq!(t.calls(), ["codex plugin marketplace upgrade fast-ios-device-test"]);
}

#[test]
fn no_plugin_installed_runs_no_agent_command() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    t.linked_clone();
    let (code, _, out) = t.npx(&["update"]);
    assert_eq!(code, 0, "{out}");
    assert!(t.calls().is_empty(), "{:?}", t.calls());
}

#[test]
fn antigravity_and_gemini_plugins_are_updated_instead_of_only_printed() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    t.linked_clone();
    skill_at(&t.home.join(".gemini/config/plugins/fast-ios-device-test/skills/fast-ios-device-test"));
    std::fs::create_dir_all(t.home.join(".gemini/extensions/fast-ios-device-test")).unwrap();
    let (code, stdout, out) = t.npx(&["update"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(t.calls(), [
        "agy plugin install https://github.com/DungVC-Dev/fast-ios-device-test",
        "gemini extensions update fast-ios-device-test",
    ]);
    assert!(stdout.contains("reinstall preserves its enabled state"), "{out}");
}

#[test]
fn tool_updates_dispatch_to_the_pinned_installer() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    t.stub_bash();
    for command in ["update-axe", "update-baguette", "update-tools"] {
        let (code, _, out) = t.npx(&[command]);
        assert_eq!(code, 0, "{command}: {out}");
    }
    let install = t.root.join("install.sh");
    let install = install.display();
    assert_eq!(t.calls(), [
        format!("bash {install} --update-axe"),
        format!("bash {install} --update-baguette"),
        format!("bash {install} --update-tools"),
    ]);
}

#[test]
fn tool_updates_go_to_the_linked_clone() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    let clone = t.linked_clone().canonicalize().unwrap();
    t.stub_bash();
    let (code, _, out) = t.npx(&["update-axe"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(t.calls(), [format!("bash {} --update-axe", clone.join("install.sh").display())]);
}

#[test]
fn xcode_skills_dispatches_options_to_the_installer() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    t.stub_bash();
    let (code, _, out) = t.npx(&["xcode-skills", "--list"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(t.calls(), [format!("bash {} --xcode-skills --list", t.root.join("install.sh").display())]);
}

#[test]
fn auto_update_status_uses_this_package_for_an_older_clone() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    // A clone from before 3.0: its launchers point at scripts/fast_ui.py and it has no program.
    let clone = t.home.join("old-clone");
    write(&clone.join("scripts/fast_ui.py"), "");
    link(&clone.join("scripts/fast_ui.py"), &t.home.join("bin/fastSimulatorTest"));
    let (code, stdout, out) = t.npx(&["auto-update", "status"]);
    assert_eq!(code, 0, "{out}");
    assert!(stdout.contains("auto-update: off"), "{out}");
}

#[test]
fn auto_update_runs_the_program_of_the_active_install() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    let clone = t.linked_clone().canonicalize().unwrap();
    write_exec(&clone.join("bin").join(PROGRAM), &format!("#!/bin/sh\necho \"program $*\" >> '{}'\n", t.log.display()));
    for action in ["status", "on", "off"] {
        let (code, _, out) = t.npx(&["auto-update", action]);
        assert_eq!(code, 0, "{action}: {out}");
    }
    assert_eq!(t.calls(), [
        "program auto-update status".to_owned(),
        format!("program auto-update on {}", clone.display()),
        "program auto-update off".to_owned(),
    ]);
    let (code, _, _) = t.npx(&["auto-update", "sometimes"]);
    assert_eq!(code, 2);
}

#[test]
fn clean_runs_the_packaged_program() {
    let Some(mut t) = Npm::new(Binary::Missing) else { return };
    let log = t.log.clone();
    write_exec(&t.root.join("bin").join(PROGRAM), &format!("#!/bin/sh\necho \"program $*\" >> '{}'\n", log.display()));
    t.set("FAST_IOS_NO_UPDATE_CHECK", "1");
    let (code, _, out) = t.npx(&["clean", "--maps", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(t.calls(), ["program fastUIClean --maps --yes"]);
}

#[test]
fn link_is_refused() {
    let Some(t) = Npm::new(Binary::Real) else { return };
    let (code, _, out) = t.npx(&["--link"]);
    assert_eq!(code, 2);
    assert!(out.contains("clone the repo and run install.sh --link instead"), "{out}");
}

// MARK: - The engines' update notice

struct Engines {
    _scratch: Scratch,
    root: PathBuf,
    cache: PathBuf,
    env: Vec<(String, String)>,
}

impl Engines {
    /// A tool root with package.json and vendor/tools.json above bin/, called through launcher links.
    fn new() -> Engines {
        let scratch = Scratch::new("notice");
        let root = scratch.path("tool");
        let repo = repo();
        write(&root.join("package.json"), &read(&repo.join("package.json")));
        write(&root.join("vendor/tools.json"), &read(&repo.join("vendor/tools.json")));
        let bin = root.join("bin").join(PROGRAM);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        if std::fs::hard_link(program(), &bin).is_err() {
            std::fs::copy(program(), &bin).unwrap();
        }
        for name in ["fastSimulatorTest", "fastDeviceTest"] {
            link(&bin, &scratch.path("launchers").join(name));
        }
        let cache = scratch.path("update.json");
        write(&cache, r#"{"checked_at": 10000000000, "latest": "999.0.0"}"#);
        let home = scratch.path("home");
        std::fs::create_dir_all(&home).unwrap();
        // No FAST_IOS_NO_UPDATE_CHECK and no CI: clean() starts from an empty environment.
        let env = vec![
            ("HOME".into(), home.display().to_string()),
            ("PATH".into(), SYSTEM_PATH.into()),
            ("FAST_IOS_UPDATE_CACHE".into(), cache.display().to_string()),
            ("FAST_IOS_RUNTIME_LOCK".into(), scratch.path("runtime.lock").display().to_string()),
            ("FAST_IOS_BIN_DIR".into(), home.join("bin").display().to_string()),
        ];
        Engines { root, cache, env, _scratch: scratch }
    }

    fn launcher(&self, name: &str) -> PathBuf {
        self.root.parent().unwrap().join("launchers").join(name)
    }

    fn version(&self) -> String {
        let data: serde_json::Value = serde_json::from_str(&read(&self.root.join("package.json"))).unwrap();
        data["version"].as_str().unwrap().to_owned()
    }

    fn reseed(&self) {
        write(&self.cache, r#"{"checked_at": 10000000000, "latest": "999.0.0"}"#);
    }
}

#[test]
fn engines_print_the_notice_after_a_run() {
    let t = Engines::new();
    for name in ["fastSimulatorTest", "fastDeviceTest"] {
        t.reseed();
        let ran = clean(t.launcher(name), &t.env).arg("--help").output().unwrap();
        let stderr = String::from_utf8_lossy(&ran.stderr);
        assert!(
            stderr.contains(&format!("update available: fast-ios-device-test {} -> 999.0.0", t.version())),
            "{name}: {}",
            output(&ran)
        );
    }
}

#[test]
fn a_closed_stderr_pipe_keeps_the_exit_code() {
    let t = Engines::new();
    let mut child = clean(t.launcher("fastSimulatorTest"), &t.env)
        .arg("--help")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn a_closed_stderr_never_moves_the_notice_to_stdout() {
    let t = Engines::new();
    let script = format!("'{}' --help 2>&-", t.launcher("fastSimulatorTest").display());
    let ran = clean("/bin/sh", &t.env).args(["-c", &script]).output().unwrap();
    assert_eq!(ran.status.code(), Some(0), "{}", output(&ran));
    assert!(!String::from_utf8_lossy(&ran.stdout).contains("update available"));
}
