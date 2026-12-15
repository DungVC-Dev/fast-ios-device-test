//! What every engine needs: the home folder, paths as written, links, the package's own files.

use std::path::{Path, PathBuf};

static LAUNCHER: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Remembers the name the program was called by.
pub fn set_launcher(name: &str) {
    let _ = LAUNCHER.set(name.to_owned());
}

/// The launcher this run came in by, as Python's `sys.argv[0]` named its parser.
pub fn launcher() -> &'static str {
    LAUNCHER.get().map_or("fastSimulatorTest", String::as_str)
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

pub fn expanded(path: &str) -> PathBuf {
    path.strip_prefix("~/").map_or_else(|| PathBuf::from(path), |rest| home().join(rest))
}

/// A link a terminal opens on click.
pub fn link(path: &Path) -> String {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let mut url = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

/// An error as Python writes an OSError.
pub fn os_error(e: &std::io::Error, path: &Path) -> String {
    let text = e.to_string();
    match e.raw_os_error() {
        Some(n) => {
            let text = text.split(" (os error").next().unwrap_or(&text);
            format!("[Errno {n}] {text}: {}", crate::simulator::proc::quoted(&path.to_string_lossy()))
        }
        None => text,
    }
}

/// What went wrong with `path`: an OS error as Python wrote it, anything else after the path.
pub fn failed(path: &Path, e: impl std::fmt::Display) -> String {
    let text = e.to_string();
    let errno = text.strip_suffix(')').and_then(|t| t.rsplit_once(" (os error ")).and_then(|(m, n)| Some((m, n.parse::<i32>().ok()?)));
    match errno {
        Some((message, n)) => format!("[Errno {n}] {message}: {}", crate::simulator::proc::quoted(&path.to_string_lossy())),
        None => format!("{}: {text}", path.display()),
    }
}

/// `json.loads(path.read_text())`, with Python's message on a failure.
pub fn read_json(path: &Path) -> crate::Result<serde_json::Value> {
    let text = std::fs::read_to_string(path).map_err(|e| os_error(&e, path))?;
    crate::pyjson::loads(&text)
}

/// Python's `spec.get("version") != 1`, the other way round.
pub fn version_one(spec: &serde_json::Value) -> bool {
    spec["version"].as_f64() == Some(1.0) || spec["version"] == true
}

/// A name a step gave, as one file name.
pub fn file_name(name: &str) -> String {
    let safe = name.replace(['/', '\\', '\0'], "-");
    if matches!(safe.as_str(), "" | "." | "..") { "shot".into() } else { safe }
}

/// The folder this program came in: the one with vendor/tools.json and device-runner/, above the program.
pub fn package() -> crate::Result<PathBuf> {
    let me = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| e.to_string())?;
    let found = me.ancestors().skip(1).take(6).find(|d| d.join("vendor/tools.json").is_file());
    found.map(Path::to_owned).ok_or("fast-ios-device-test's other files are not beside it: reinstall it".into())
}

pub fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
