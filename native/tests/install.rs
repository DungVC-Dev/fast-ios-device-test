//! install.sh, run from a temporary tool root (this build's program in bin/, no native/) into a
//! temporary home: --check, --link, a plain install, --uninstall, the pinned tools and --xcode-skills.
//! launchctl is always a stub; every FAST_IOS_*, CLAUDE_*, CODEX_* and ANTIGRAVITY_* folder is temporary.

mod common;

use common::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

struct Install {
    _scratch: Scratch,
    root: PathBuf,
    home: PathBuf,
    _stubs: PathBuf,
    env: Vec<(String, String)>,
}

impl Install {
    fn new(binary: Binary) -> Install {
        let scratch = Scratch::new("install");
        let root = tool_root(&scratch.path("tool"), binary);
        let home = scratch.path("home");
        for name in ["bin", "skills", "commands", "agents", "codex", "antigravity"] {
            std::fs::create_dir_all(home.join(name)).unwrap();
        }
        let stubs = scratch.path("stubs");
        write_exec(&stubs.join("launchctl"), "#!/bin/sh\nexit 0\n");
        let h = |p: &str| home.join(p).display().to_string();
        let env: Vec<(String, String)> = vec![
            ("HOME".into(), h("")),
            ("PATH".into(), format!("{}:{SYSTEM_PATH}", stubs.display())),
            ("FAST_IOS_INSTALL_DIR".into(), h("share")),
            ("FAST_IOS_BIN_DIR".into(), h("bin")),
            ("FAST_IOS_AXE_DIR".into(), h("axe")),
            ("FAST_IOS_BAGUETTE_DIR".into(), h("baguette")),
            ("FAST_IOS_INSTALL_TOOLS".into(), "axe".into()),
            ("CLAUDE_SKILLS_DIR".into(), h("skills")),
            ("CLAUDE_COMMANDS_DIR".into(), h("commands")),
            ("CLAUDE_AGENTS_DIR".into(), h("agents")),
            ("CODEX_HOME".into(), h("codex-home")),
            ("CODEX_SKILLS_DIR".into(), h("codex")),
            ("ANTIGRAVITY_SKILLS_DIR".into(), h("antigravity")),
            ("ANTIGRAVITY_PLUGIN_DIR".into(), h("agy-plugins/fast-ios-device-test")),
            ("FAST_IOS_NO_UPDATE_CHECK".into(), "1".into()),
            ("FAST_IOS_LATEST_VERSION".into(), "0.0.1".into()),
            ("FAST_IOS_NO_AUTO_UPDATE".into(), "1".into()),
            ("FAST_IOS_UPDATE_CACHE".into(), h("update.json")),
            ("FAST_IOS_AXE_UPDATE_CACHE".into(), h("axe-update.json")),
            ("FAST_IOS_BAGUETTE_UPDATE_CACHE".into(), h("baguette-update.json")),
            ("FAST_IOS_LAUNCH_AGENT".into(), h("LaunchAgents/update.plist")),
            ("FAST_IOS_UPDATE_LOG".into(), h("update.log")),
            ("FAST_IOS_AUTO_UPDATE_STATUS".into(), h("auto-update.json")),
            ("FAST_IOS_RUNTIME_LOCK".into(), h("runtime.lock")),
        ];
        Install { _scratch: scratch, root, home, _stubs: stubs, env }
    }

    fn set(&mut self, key: &str, value: &str) {
        self.unset(key);
        self.env.push((key.into(), value.into()));
    }

    fn unset(&mut self, key: &str) {
        self.env.retain(|(k, _)| k != key);
    }

    fn get(&self, key: &str) -> PathBuf {
        PathBuf::from(&self.env.iter().find(|(k, _)| k == key).unwrap().1)
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.home.join(name)
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let _serial = installs_tools(args.first().copied()).then(serial);
        let out = clean("/bin/bash", &self.env).arg(self.root.join("install.sh")).args(args).output().unwrap();
        (out.status.code().unwrap_or(-1), output(&out))
    }

    fn program(&self, args: &[&str]) -> (i32, String) {
        let _serial = serial();
        let out = clean(self.root.join("bin").join(PROGRAM), &self.env).args(args).output().unwrap();
        (out.status.code().unwrap_or(-1), output(&out))
    }

    fn pin(&self, name: &str) -> Value {
        let pins: Value = serde_json::from_str(&read(&self.root.join("vendor/tools.json"))).unwrap();
        pins[name].clone()
    }

    fn fake_tool(&self, name: &str, version: Option<&str>) -> PathBuf {
        let pin = self.pin(name);
        let version = version.unwrap_or_else(|| pin["version"].as_str().unwrap());
        let local = self.home.join(name).join(name);
        write_exec(&local, &format!("#!/bin/sh\necho {version}\n"));
        write_exec(&self.dir("bin").join(name), &format!("#!/bin/sh\nexec \"{}\" \"$@\"\n", local.display()));
        local
    }

    fn link_everything(&self, include_baguette: bool) {
        for name in LAUNCHERS.iter().copied().chain([PROGRAM]) {
            link(&self.root.join("bin").join(PROGRAM), &self.dir("bin").join(name));
        }
        for skill in ["fast-ios-device-test", "iphone-duo-swiftui", "amplitude-tracking-test"] {
            link(&self.root.join("skills").join(skill), &self.dir("skills").join(skill));
        }
        link(&self.root.join("agents/ui-explorer.md"), &self.dir("agents").join("ui-explorer.md"));
        if include_baguette {
            self.fake_tool("baguette", None);
        }
    }

    /// An older (Python, before 3.0) copy of the tool: still recognised as this tool's.
    fn tool_copy(&self, name: &str) -> PathBuf {
        let root = self.home.join(name);
        write(&root.join("scripts/fast_ui.py"), "# fixture\n");
        write(&root.join("install.sh"), "");
        write(&root.join("vendor/tools.json"), "{}");
        for skill in ["fast-ios-device-test", "iphone-duo-swiftui"] {
            write(&root.join("skills").join(skill).join("SKILL.md"), &format!("---\nname: {skill}\n---\n"));
        }
        root
    }

    fn put_first_on_path(&mut self, dir: &Path) {
        let path = self.get("PATH");
        self.set("PATH", &format!("{}:{}", dir.display(), path.display()));
    }
}

/// Installing AXe runs its new binary (`--version`, 15 s limit); many first runs at once can be slow
/// enough on a loaded Mac to miss it, so the tests that install tools take turns.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn installs_tools(first: Option<&str>) -> bool {
    matches!(first, None | Some("--link" | "--install-axe" | "--install-tools" | "--install-baguette"))
}

fn missing_line(out: &str) -> String {
    out.lines().find(|l| l.starts_with("CHECK")).unwrap_or_default().to_owned()
}

fn readlink(path: &Path) -> PathBuf {
    std::fs::read_link(path).unwrap()
}

fn has_xcode() -> bool {
    let ok = std::process::Command::new("/usr/bin/xcodebuild").arg("-version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipped: install needs Xcode");
    }
    ok
}

// MARK: - --check

#[test]
fn check_reports_a_dangling_claude_skill_link() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    let skill = t.dir("skills").join("fast-ios-device-test");
    std::fs::remove_file(&skill).unwrap();
    link(&t.home.join("deleted-clone/skills/fast-ios-device-test"), &skill);
    let (code, out) = t.run(&["--check"]);
    assert_ne!(code, 0);
    assert!(missing_line(&out).contains("skill (broken link)"), "{out}");
    assert!(out.contains(&format!("broken link: {}", skill.display())), "{out}");
}

#[test]
fn check_reports_a_dangling_launcher() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    let launcher = t.dir("bin").join("fastUIMap");
    std::fs::remove_file(&launcher).unwrap();
    link(&t.home.join("gone/fast-ios-device-test"), &launcher);
    let (_, out) = t.run(&["--check"]);
    assert!(missing_line(&out).contains("fastUIMap launcher (broken link)"), "{out}");
}

#[test]
fn check_reports_a_dangling_codex_skill_link() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    link(&t.home.join("old-clone"), &t.dir("codex").join("fast-ios-device-test"));
    let (_, out) = t.run(&["--check"]);
    assert!(missing_line(&out).contains("codex fast-ios-device-test (broken link)"), "{out}");
    assert!(out.contains("codex=broken fast-ios-device-test link"), "{out}");
}

#[test]
fn check_reports_an_empty_codex_plugin_cache() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    let cache = t.home.join("codex-home/plugins/cache/fast-ios-device-test");
    std::fs::create_dir_all(&cache).unwrap();
    let (_, out) = t.run(&["--check"]);
    assert!(missing_line(&out).contains("codex fast-ios-device-test (empty plugin)"), "{out}");
    for name in ["fast-ios-device-test", "iphone-duo-swiftui"] {
        write(&cache.join("fast-ios-device-test/2.0.2/skills").join(name).join("SKILL.md"), &format!("---\nname: {name}\n---\n"));
    }
    let (_, out) = t.run(&["--check"]);
    assert!(out.contains("codex=fast-ios-device-test plugin"), "{out}");
    assert!(out.contains("codex=iphone-duo-swiftui plugin"), "{out}");
    assert!(!missing_line(&out).contains("codex"), "{out}");
}

#[test]
fn check_rejects_a_plugin_cache_holding_only_the_setup_skill() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    let setup = t.home.join("codex-home/plugins/cache/fast-ios-device-test/fast-ios-device-test/2.0.2/skills/fast-ios-device-test-setup");
    write(&setup.join("SKILL.md"), "---\nname: fast-ios-device-test-setup\n---\n");
    let (_, out) = t.run(&["--check"]);
    assert!(missing_line(&out).contains("codex fast-ios-device-test (empty plugin)"), "{out}");
}

#[test]
fn check_reports_the_antigravity_plugin() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    let plugin = t.home.join("agy-plugins/fast-ios-device-test");
    std::fs::create_dir_all(&plugin).unwrap();
    let (_, out) = t.run(&["--check"]);
    assert!(missing_line(&out).contains("antigravity fast-ios-device-test (empty plugin)"), "{out}");
    for name in ["fast-ios-device-test", "iphone-duo-swiftui"] {
        write(&plugin.join("skills").join(name).join("SKILL.md"), "x");
    }
    let (_, out) = t.run(&["--check"]);
    assert!(out.contains("antigravity=fast-ios-device-test plugin"), "{out}");
    assert!(out.contains("antigravity=iphone-duo-swiftui plugin"), "{out}");
    assert!(!missing_line(&out).contains("antigravity"), "{out}");
}

#[test]
fn check_accepts_a_working_codex_link_and_no_codex() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    let (_, out) = t.run(&["--check"]);
    assert!(!out.contains("codex"), "{out}");
    link(&t.root.join("skills/fast-ios-device-test"), &t.dir("codex").join("fast-ios-device-test"));
    let (_, out) = t.run(&["--check"]);
    assert!(out.contains("codex=fast-ios-device-test link"), "{out}");
    assert!(!missing_line(&out).contains("codex"), "{out}");
}

#[test]
fn check_reports_a_missing_program() {
    let t = Install::new(Binary::Missing);
    t.link_everything(true);
    t.fake_tool("axe", None);
    let (code, out) = t.run(&["--check"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("program=missing ("), "{out}");
    assert!(missing_line(&out).contains("fast-ios-device-test program"), "{out}");
}

#[test]
fn default_antigravity_dir_is_the_one_agy_reads() {
    let source = read(&repo().join("install.sh"));
    assert!(source.contains("$HOME/.gemini/config/skills"));
    assert!(!source.contains("antigravity-cli/skills"));
}

// MARK: - Pinned tools

#[test]
fn pin_matches_vendored_archive_and_install_axe_ignores_path_copy() {
    let mut t = Install::new(Binary::Real);
    let pin = t.pin("axe");
    let version = pin["version"].as_str().unwrap().to_owned();
    let archive = t.root.join("vendor").join(pin["url"].as_str().unwrap().rsplit('/').next().unwrap());
    let sum = std::process::Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&archive).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&sum.stdout).split_whitespace().next(), pin["sha256"].as_str());
    let fake = t.home.join("path-bin");
    write_exec(&fake.join("axe"), "#!/bin/sh\necho 9.9.9\n");
    t.put_first_on_path(&fake);
    let (code, out) = t.run(&["--install-axe"]);
    assert_eq!(code, 0, "{out}");
    let installed = t.home.join("axe/axe");
    let said = std::process::Command::new(&installed).arg("--version").output().unwrap();
    assert!(output(&said).contains(&version), "{}", output(&said));
    assert!(read(&t.dir("bin").join("axe")).contains(&format!("exec \"{}\"", installed.display())));
    t.link_everything(true);
    let (code, out) = t.run(&["--check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("axe-pin={version} installed={version}")), "{out}");
    assert_eq!(missing_line(&out), "CHECK OK");
}

#[test]
fn check_requires_the_local_axe_to_match_the_pin() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    t.fake_tool("axe", Some("0.0.1"));
    let pinned = t.pin("axe")["version"].as_str().unwrap().to_owned();
    let (_, out) = t.run(&["--check"]);
    assert!(out.contains(&format!("axe-pin={pinned} installed=0.0.1")), "{out}");
    assert!(missing_line(&out).contains(&format!("axe-{pinned}")), "{out}");
}

#[test]
fn check_passes_without_optional_baguette() {
    let t = Install::new(Binary::Real);
    t.link_everything(false);
    t.fake_tool("axe", None);
    let (code, out) = t.run(&["--check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("baguette=missing (optional, only fastCarPlayTest; ./install.sh --install-baguette)"), "{out}");
    assert_eq!(missing_line(&out), "CHECK OK");
}

fn offline(t: &mut Install) {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        t.set(key, "http://127.0.0.1:1");
    }
    t.set("NO_PROXY", "");
    t.set("no_proxy", "");
}

#[test]
fn install_all_survives_an_unreachable_baguette_download() {
    let mut t = Install::new(Binary::Real);
    offline(&mut t);
    t.set("FAST_IOS_INSTALL_TOOLS", "axe,baguette");
    let root = t.root.display().to_string();
    let (code, out) = t.program(&["tools", "install", "all", "--root", &root]);
    assert_eq!(code, 0, "{out}");
    assert!(t.home.join("axe/axe").is_file(), "{out}");
    assert!(out.contains("note: optional baguette was not installed"), "{out}");
    assert!(out.contains("./install.sh --install-baguette"), "{out}");
    assert!(!t.home.join("baguette").exists());
}

#[test]
fn matching_pin_skips_download_and_force_reinstalls() {
    let mut t = Install::new(Binary::Real);
    offline(&mut t);
    let pin = t.pin("baguette");
    let local = t.fake_tool("baguette", None);
    write(&local.parent().unwrap().join(".fast-ios-pin.json"), &pin.to_string());
    let root = t.root.display().to_string();
    let (code, out) = t.program(&["tools", "install", "baguette", "--root", &root]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("baguette: pinned {} already installed at", pin["version"].as_str().unwrap())), "{out}");
    // --force skips the health check, so it reaches the (offline) download and fails.
    let (code, out) = t.program(&["tools", "install", "baguette", "--root", &root, "--force"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.starts_with("error: ") && !out.contains("already installed"), "{out}");
    assert!(local.is_file(), "a failed reinstall keeps the working copy");
}

#[test]
fn baguette_pin_is_download_only() {
    let t = Install::new(Binary::Real);
    let pin = t.pin("baguette");
    assert_eq!(pin["vendored"], false);
    let name = pin["url"].as_str().unwrap().rsplit('/').next().unwrap();
    assert!(!repo().join("vendor").join(name).exists());
}

#[cfg(target_arch = "aarch64")]
#[test]
fn generic_installer_preserves_the_baguette_bundle_licence_and_notice() {
    let t = Install::new(Binary::Real);
    let fixture = t.home.join("fixture-root");
    let payload = t.home.join("payload/baguette-v0.2.12-macOS-arm64");
    write_exec(&payload.join("Baguette"), "#!/bin/sh\necho 0.2.12\n");
    write(&payload.join("Baguette_Baguette.bundle/resource.txt"), "kept");
    let mut pin = t.pin("baguette");
    let name = pin["url"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();
    let archive = fixture.join("vendor").join(&name);
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    let made = std::process::Command::new("/usr/bin/tar")
        .arg("-czf").arg(&archive).arg("-C").arg(payload.parent().unwrap()).arg(payload.file_name().unwrap())
        .status().unwrap();
    assert!(made.success());
    let sum = std::process::Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&archive).output().unwrap();
    pin["sha256"] = String::from_utf8_lossy(&sum.stdout).split_whitespace().next().unwrap().into();
    pin["vendored"] = true.into();
    let pins = serde_json::json!({"axe": t.pin("axe"), "baguette": pin});
    write(&fixture.join("vendor/tools.json"), &pins.to_string());
    write(&fixture.join("vendor/baguette-LICENSE"), "Apache-2.0 fixture");
    let root = fixture.display().to_string();
    let (code, out) = t.program(&["tools", "install", "baguette", "--root", &root]);
    assert_eq!(code, 0, "{out}");
    let home = t.home.join("baguette");
    assert_eq!(read(&home.join("Baguette_Baguette.bundle/resource.txt")), "kept");
    assert_eq!(read(&home.join("LICENSE")), "Apache-2.0 fixture");
    assert!(read(&home.join("NOTICE")).contains("Upstream does not publish a NOTICE"));
    assert!(read(&t.dir("bin").join("baguette")).contains(&format!("exec \"{}\"", home.join("baguette").display())));
}

#[test]
fn a_clone_without_cargo_says_how_to_get_the_program() {
    let t = Install::new(Binary::Missing);
    write(&t.root.join("native/Cargo.toml"), "[package]\nname = \"fixture\"\n");
    std::fs::create_dir_all(t.root.join("native/src")).unwrap();
    assert!(!Path::new("/usr/bin/cargo").exists() && !Path::new("/bin/cargo").exists());
    let (code, out) = t.run(&["--install-axe"]);
    assert_eq!(code, 1, "{out}");
    let binary = t.root.join("bin").join(PROGRAM);
    assert!(out.contains(&format!("error: {} is missing and cargo is not installed.", binary.display())), "{out}");
    assert!(out.contains("Install Rust (https://rustup.rs) and rerun, or install the prebuilt package: npx fast-ios-device-test"), "{out}");
    assert!(!binary.exists());
}

// MARK: - --link and a plain install

#[test]
fn link_install_points_every_launcher_at_the_program_and_leaves_auto_update_alone() {
    if !has_xcode() {
        return;
    }
    let mut t = Install::new(Binary::Real);
    t.unset("FAST_IOS_NO_AUTO_UPDATE");
    let (code, out) = t.run(&["--link"]);
    assert_eq!(code, 0, "{out}");
    for name in LAUNCHERS.iter().copied().chain([PROGRAM]) {
        assert_eq!(readlink(&t.dir("bin").join(name)), t.root.join("bin").join(PROGRAM), "{name}");
    }
    assert!(out.contains("program self-test: OK"), "{out}");
    assert!(!t.get("FAST_IOS_LAUNCH_AGENT").exists());
    assert!(out.contains("auto-update: unchanged (--link clone updates with git)"), "{out}");
    let (code, out) = t.run(&["--check"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(missing_line(&out), "CHECK OK");
}

#[test]
fn link_install_repairs_only_a_dangling_other_agent_link() {
    if !has_xcode() {
        return;
    }
    let mut t = Install::new(Binary::Real);
    let codex = t.dir("codex").join("fast-ios-device-test");
    link(&t.home.join("deleted/custom-skill-dir"), &codex);
    let codex_duo = t.dir("codex").join("iphone-duo-swiftui");
    link(&t.home.join("deleted/iphone-duo-swiftui"), &codex_duo);
    let elsewhere = t.home.join("my-clone/skills/fast-ios-device-test");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let antigravity = t.dir("antigravity").join("fast-ios-device-test");
    link(&elsewhere, &antigravity);
    let bin = t.dir("bin");
    t.put_first_on_path(&bin);
    let (code, out) = t.run(&["--link"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(readlink(&codex), t.root.join("skills/fast-ios-device-test"));
    assert_eq!(readlink(&codex_duo), t.root.join("skills/iphone-duo-swiftui"));
    assert_eq!(readlink(&antigravity), elsewhere);
    assert_eq!(readlink(&t.dir("skills").join("iphone-duo-swiftui")), t.root.join("skills/iphone-duo-swiftui"));
}

#[test]
fn link_install_keeps_foreign_skill_links_and_check_reports_them() {
    if !has_xcode() {
        return;
    }
    let mut t = Install::new(Binary::Real);
    t.link_everything(true);
    let foreign = t.home.join("company-ios-skills/iphone-duo-swiftui");
    write(&foreign.join("SKILL.md"), "---\nname: iphone-duo-swiftui\n---\n");
    let links = [
        t.dir("skills").join("iphone-duo-swiftui"),
        t.dir("codex").join("iphone-duo-swiftui"),
        t.dir("antigravity").join("iphone-duo-swiftui"),
    ];
    std::fs::remove_file(&links[0]).unwrap();
    for path in &links {
        link(&foreign, path);
    }
    let bin = t.dir("bin");
    t.put_first_on_path(&bin);
    let (code, out) = t.run(&["--link"]);
    assert_eq!(code, 0, "{out}");
    for path in &links {
        assert_eq!(readlink(path), foreign);
        assert!(out.contains(&format!("keep: {} -> {} (managed elsewhere)", path.display(), foreign.display())), "{out}");
    }
    t.fake_tool("axe", None);
    let (code, out) = t.run(&["--check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("iphone-duo-swiftui skill={} -> {}", links[0].display(), foreign.display())), "{out}");
}

#[test]
fn link_install_replaces_owned_link_and_repairs_dangling_link() {
    if !has_xcode() {
        return;
    }
    let mut t = Install::new(Binary::Real);
    let old = t.tool_copy("old-tool");
    let duo = t.dir("skills").join("iphone-duo-swiftui");
    link(&old.join("skills/iphone-duo-swiftui"), &duo);
    // The command target is missing: a dangling link is repaired whoever owned it.
    let command = t.dir("commands").join("fastSimulatorTest.md");
    link(&old.join("commands/fastSimulatorTest.md"), &command);
    let bin = t.dir("bin");
    t.put_first_on_path(&bin);
    let (code, out) = t.run(&["--link"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(readlink(&duo), t.root.join("skills/iphone-duo-swiftui"));
    assert_eq!(readlink(&command), t.root.join("commands/fastSimulatorTest.md"));
}

#[test]
fn link_install_adds_test_amplitude_and_keeps_a_standalone_copy() {
    if !has_xcode() {
        return;
    }
    let mut t = Install::new(Binary::Real);
    let standalone = t.home.join(".local/share/amplitude-tracking-test/skills/amplitude-tracking-test");
    write(&standalone.join("SKILL.md"), "---\nname: amplitude-tracking-test\n---\n");
    let skill = t.dir("skills").join("amplitude-tracking-test");
    link(&standalone, &skill);
    let bin = t.dir("bin");
    t.put_first_on_path(&bin);
    let (code, out) = t.run(&["--link"]);
    assert_eq!(code, 0, "{out}");
    // The user's own install of that tool is managed elsewhere and stays.
    assert_eq!(readlink(&skill), standalone);
    assert_eq!(readlink(&t.dir("commands").join("testAmplitude.md")), t.root.join("commands/testAmplitude.md"));
    std::fs::remove_file(&skill).unwrap();
    let (code, out) = t.run(&["--link"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(readlink(&skill), t.root.join("skills/amplitude-tracking-test"));
    let (code, out) = t.run(&["--uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(skill.symlink_metadata().is_err());
    assert!(t.dir("commands").join("testAmplitude.md").symlink_metadata().is_err());
}

#[test]
fn plain_install_refuses_to_delete_a_clone_in_the_install_folder() {
    if !has_xcode() {
        return;
    }
    let t = Install::new(Binary::Real);
    let share = t.home.join("share");
    std::fs::create_dir_all(share.join(".git")).unwrap();
    write(&share.join("keep.txt"), "mine");
    let (code, out) = t.run(&[]);
    assert_ne!(code, 0);
    assert!(out.contains("is a git clone"), "{out}");
    assert_eq!(read(&share.join("keep.txt")), "mine");
}

#[test]
fn plain_install_copies_the_tool_and_enables_daily_auto_update() {
    if !has_xcode() {
        return;
    }
    let mut t = Install::new(Binary::Real);
    t.unset("FAST_IOS_NO_AUTO_UPDATE");
    let bin = t.dir("bin");
    t.put_first_on_path(&bin);
    let (code, out) = t.run(&[]);
    assert_eq!(code, 0, "{out}");
    let share = t.home.join("share");
    assert!(share.join("bin").join(PROGRAM).is_file());
    assert_eq!(readlink(&t.dir("bin").join("fastSimulatorTest")), share.join("bin").join(PROGRAM));
    assert!(t.get("FAST_IOS_LAUNCH_AGENT").is_file());
    assert!(out.contains("auto-update: on (daily; turn off: npx fast-ios-device-test auto-update off)"), "{out}");
}

// MARK: - --uninstall

#[test]
fn uninstall_removes_a_relative_link_into_the_copy() {
    let t = Install::new(Binary::Real);
    t.tool_copy("share");
    let codex = t.dir("codex").join("fast-ios-device-test");
    link(Path::new("../share/skills/fast-ios-device-test"), &codex);
    assert!(codex.exists());
    let (code, out) = t.run(&["--uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(codex.symlink_metadata().is_err());
    assert!(!t.home.join("share").exists());
}

#[test]
fn uninstall_removes_a_link_to_the_copy_itself() {
    let t = Install::new(Binary::Real);
    let share = t.tool_copy("share");
    let codex = t.dir("codex").join("fast-ios-device-test");
    link(&share, &codex);
    let (code, out) = t.run(&["--uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(codex.symlink_metadata().is_err());
}

#[test]
fn uninstall_removes_the_daily_launch_agent() {
    let t = Install::new(Binary::Real);
    let agent = t.get("FAST_IOS_LAUNCH_AGENT");
    write(&agent, "fixture");
    let (code, out) = t.run(&["--uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(!agent.exists());
    assert!(out.contains("auto-update: off"), "{out}");
}

#[test]
fn uninstall_keeps_foreign_and_dangling_links_but_removes_owned_links() {
    let t = Install::new(Binary::Real);
    let codex = t.dir("codex").join("fast-ios-device-test");
    link(&t.home.join("share/skills/fast-ios-device-test"), &codex);
    let foreign = t.home.join("company-ios-skills/iphone-duo-swiftui");
    write(&foreign.join("SKILL.md"), "x");
    let duo = t.dir("skills").join("iphone-duo-swiftui");
    link(&foreign, &duo);
    let owned = t.dir("antigravity").join("fast-ios-device-test");
    link(&t.root.join("skills/fast-ios-device-test"), &owned);
    let launcher = t.dir("bin").join("fastSimulatorTest");
    link(&t.root.join("bin").join(PROGRAM), &launcher);
    let (code, out) = t.run(&["--uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(codex.symlink_metadata().is_ok());
    assert!(duo.symlink_metadata().is_ok());
    assert!(owned.symlink_metadata().is_err());
    assert!(launcher.symlink_metadata().is_err());
    assert!(out.contains("managed elsewhere"), "{out}");
}

// MARK: - --xcode-skills (the subcommand's arguments, through a logging program)

fn logged(t: &Install) -> Vec<String> {
    read(&t.home.join("program.log")).lines().map(str::to_owned).collect()
}

fn logging_install() -> Install {
    // The log path must exist before the program is written, so build the root in two steps.
    let mut t = Install::new(Binary::Missing);
    let log = t.home.join("program.log");
    write_exec(&t.root.join("bin").join(PROGRAM), &format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()));
    t.set("FAST_IOS_NO_UPDATE_CHECK", "1");
    t
}

#[test]
fn xcode_skills_export_goes_to_claude_and_a_managed_codex_link_only() {
    let t = logging_install();
    link(&t.root.join("skills/fast-ios-device-test"), &t.dir("codex").join("fast-ios-device-test"));
    let (code, out) = t.run(&["--xcode-skills"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(logged(&t), [format!(
        "xcode-skills --destination {} --destination {}",
        t.dir("skills").display(),
        t.dir("codex").display()
    )]);
}

#[test]
fn xcode_skills_remove_is_forwarded_by_the_installer() {
    let t = logging_install();
    let (code, out) = t.run(&["--xcode-skills", "--remove"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(logged(&t), [format!("xcode-skills --destination {} --remove", t.dir("skills").display())]);
}

#[test]
fn xcode_skills_export_reaches_an_antigravity_plugin() {
    let t = logging_install();
    write(&t.get("ANTIGRAVITY_PLUGIN_DIR").join("skills/fast-ios-device-test/SKILL.md"), "---\nname: fast-ios-device-test\n---\n");
    let (code, out) = t.run(&["--xcode-skills", "export", "--skill", "app-resizability"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(logged(&t), [format!(
        "xcode-skills --destination {} --destination {} --skill app-resizability",
        t.dir("skills").display(),
        t.dir("antigravity").display()
    )]);
}

#[test]
fn check_lists_exported_xcode_skills_without_requiring_them() {
    let t = Install::new(Binary::Real);
    t.link_everything(true);
    t.fake_tool("axe", None);
    write(&t.dir("skills").join("apple-app-resizability/.xcode-skill-export.json"), "{}");
    write(&t.dir("codex").join("apple-liquid-glass/.xcode-skill-export.json"), "{}");
    let (code, out) = t.run(&["--check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("xcode-skill=apple-app-resizability ({})", t.dir("skills").join("apple-app-resizability").display())), "{out}");
    assert!(out.contains("xcode-skill=apple-liquid-glass"), "{out}");
    assert_eq!(missing_line(&out), "CHECK OK");
}
