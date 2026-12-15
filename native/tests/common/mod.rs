//! Shared set-up for the integration tests: scratch folders under Cargo's target dir, a tool root
//! that holds what install.sh needs plus this build's program, and commands with a clean environment.
//! Nothing here touches the user's home, ~/.local or ~/.claude.
#![allow(dead_code)]

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const PROGRAM: &str = "fast-ios-device-test";
pub const LAUNCHERS: [&str; 9] = [
    "fastSimulatorTest", "fastUITest", "fastDeviceTest", "fastCarPlayTest", "fastUIReview", "fastUIReport",
    "fastEvidenceSheet", "fastUIMap", "fastUIClean",
];

/// The repository this crate lives in.
pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_owned()
}

pub fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_fast-ios-device-test"))
}

/// A folder removed when dropped.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(tag: &str) -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        // Outside the repo: the installer takes a folder inside a copy of the tool for that copy.
        let dir = std::env::temp_dir().join(format!("fast-ios-test-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub fn write_exec(path: &Path, text: &str) {
    write(path, text);
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn link(target: &Path, path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(target, path).unwrap();
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// A hard link when the file system allows it (the vendored archive and the program are large).
fn place(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to).unwrap();
    }
}

fn copy_tree(from: &Path, to: &Path, keep: &dyn Fn(&Path) -> bool) {
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        let meta = path.symlink_metadata().unwrap();
        if meta.is_dir() {
            copy_tree(&path, &target, keep);
        } else if keep(&path) && meta.is_file() {
            std::fs::create_dir_all(to).unwrap();
            if meta.len() > 1 << 20 {
                place(&path, &target);
            } else {
                std::fs::copy(&path, &target).unwrap();
            }
        }
    }
}

/// What bin/fast-ios-device-test is in a tool root.
pub enum Binary {
    /// This build's program.
    Real,
    /// A shell script that appends its arguments to a log file.
    Logging(PathBuf),
    /// None (a clone not yet built).
    Missing,
}

/// A copy of what install.sh and npm/install.js need, at `dir`, without native/ so install.sh never
/// runs cargo inside `cargo test`.
pub fn tool_root(dir: &Path, binary: Binary) -> PathBuf {
    let repo = repo();
    for name in ["install.sh", "package.json"] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::copy(repo.join(name), dir.join(name)).unwrap();
    }
    let all = |_: &Path| true;
    for folder in ["vendor", "skills", "commands", "agents", "npm"] {
        copy_tree(&repo.join(folder), &dir.join(folder), &all);
    }
    copy_tree(&repo.join("scripts"), &dir.join("scripts"), &|p: &Path| p.extension().is_none_or(|e| e != "py"));
    let bin = dir.join("bin").join(PROGRAM);
    match binary {
        Binary::Real => place(&program(), &bin),
        Binary::Logging(log) => write_exec(&bin, &format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display())),
        Binary::Missing => {}
    }
    dir.to_owned()
}

/// A command with only the environment a test gives it (no CI, no FAST_IOS_* from the caller).
pub fn clean(program: impl AsRef<std::ffi::OsStr>, env: &[(String, String)]) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for name in ["USER", "LOGNAME", "LANG", "TMPDIR", "SHELL"] {
        if let Ok(value) = std::env::var(name) {
            command.env(name, value);
        }
    }
    command.envs(env.iter().map(|(k, v)| (k, v)));
    command
}

pub fn output(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

pub const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

pub fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var("PATH").ok()?.split(':').map(|d| Path::new(d).join(name)).find(|p| p.is_file())
}
