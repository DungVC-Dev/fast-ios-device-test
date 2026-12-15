//! Installed/latest package status, pinned/latest tool status, and once-a-day notices.
//!
//! The engines call `print_notice()` after a run. It never blocks and never installs anything:
//! it reads a small cache, starts a detached refresh at most once a day, and prints one line to
//! stderr at most once a day when npm has a newer version or an existing install lacks launchers/
//! linked Claude commands. `FAST_IOS_NO_UPDATE_CHECK=1` (or `CI`) turns it off.
//!
//!     fast-ios-device-test update-check --status [root]   version=<installed> latest=<npm> (asks npm now, 3 s timeout)
//!     fast-ios-device-test update-check --refresh          update the cache (what the detached refresh runs)
//!     fast-ios-device-test update-check --tool-status <name> <tools.json> <binary>   pinned/local/latest tool

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value};

use crate::Result;

pub const PACKAGE: &str = "fast-ios-device-test";
const REGISTRY: &str = "https://registry.npmjs.org/fast-ios-device-test/latest";
const DAY: f64 = 24.0 * 60.0 * 60.0;

const USAGE: &str = "usage: fast-ios-device-test update-check --status [root] | --refresh | --tool-status <axe|baguette> <tools.json> <binary>";

fn tool_release(name: &str) -> Option<&'static str> {
    match name {
        "axe" => Some("https://api.github.com/repos/cameroncooke/AXe/releases/latest"),
        "baguette" => Some("https://api.github.com/repos/tddworks/baguette/releases/latest"),
        _ => None,
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// `FAST_IOS_NO_UPDATE_CHECK=1` or `CI`: no network checks and no notices.
/// Unit tests do not read them, so they pass on a CI machine too.
pub fn switched_off() -> bool {
    !cfg!(test) && off_by(env("FAST_IOS_NO_UPDATE_CHECK"), env("CI"))
}

fn off_by(no_check: Option<String>, ci: Option<String>) -> bool {
    no_check.is_some() || ci.is_some()
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn caches() -> PathBuf {
    crate::cli::home().join("Library/Caches").join(PACKAGE)
}

pub fn cache_file() -> PathBuf {
    env("FAST_IOS_UPDATE_CACHE").map_or_else(|| caches().join("update.json"), PathBuf::from)
}

pub fn runtime_lock_file() -> PathBuf {
    env("FAST_IOS_RUNTIME_LOCK").map_or_else(|| caches().join("runtime.lock"), PathBuf::from)
}

fn tool_cache_file(name: &str) -> PathBuf {
    env(&format!("FAST_IOS_{}_UPDATE_CACHE", name.to_uppercase())).map_or_else(|| caches().join(format!("{name}-update.json")), PathBuf::from)
}

/// The tool folder this program belongs to (the one with package.json above bin/).
fn own_root() -> Option<PathBuf> {
    crate::cli::package().ok()
}

pub fn installed_version(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("package.json")).ok()?;
    let data: Value = serde_json::from_str(&text).ok()?;
    match &data["version"] {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// Reads install.sh so the daily self-check cannot drift from newly shipped launchers.
fn expected_links(root: &Path) -> (Vec<String>, Vec<String>) {
    let Ok(script) = std::fs::read_to_string(root.join("install.sh")) else { return (vec![], vec![]) };
    let launchers = Regex::new(r#"link "\$HERE/bin/[^"]+" "\$BIN_DIR/([^"]+)""#).unwrap();
    let commands = Regex::new(r#"link "\$HERE/commands/[^"]+" "\$COMMANDS_DIR/([^"]+)\.md""#).unwrap();
    let unique = |re: &Regex| {
        let mut found: Vec<String> = vec![];
        for c in re.captures_iter(&script) {
            if !found.contains(&c[1].to_owned()) {
                found.push(c[1].to_owned());
            }
        }
        found
    };
    (unique(&launchers), unique(&commands))
}

fn dir_from(name: &str, default: &str) -> PathBuf {
    crate::cli::expanded(&env(name).unwrap_or_else(|| format!("~/{default}")))
}

pub fn missing_links(root: &Path) -> (Vec<String>, PathBuf) {
    let (launchers, commands) = expected_links(root);
    let bin_dir = dir_from("FAST_IOS_BIN_DIR", ".local/bin");
    let skills_dir = dir_from("CLAUDE_SKILLS_DIR", ".claude/skills");
    let commands_dir = dir_from("CLAUDE_COMMANDS_DIR", ".claude/commands");
    let skill = skills_dir.join(PACKAGE);
    let linked = skill.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink());
    // A direct source checkout is not an incomplete install. Once any launcher or the Claude
    // skill link exists, however, compare it with every link the current install.sh ships.
    if !launchers.iter().any(|n| bin_dir.join(n).exists()) && !linked {
        return (vec![], root.to_owned());
    }
    let mut missing: Vec<String> = launchers.into_iter().filter(|n| !bin_dir.join(n).exists()).collect();
    let mut clone = root.to_owned();
    if linked {
        missing.extend(commands.into_iter().filter(|n| !commands_dir.join(format!("{n}.md")).exists()));
        if let Some(found) = std::fs::canonicalize(&skill).ok().and_then(|p| p.ancestors().nth(2).map(Path::to_owned)) {
            clone = found;
        }
    }
    let mut unique: Vec<String> = vec![];
    for name in missing {
        if !unique.contains(&name) {
            unique.push(name);
        }
    }
    (unique, clone)
}

pub fn parse_version(text: Option<&str>) -> Vec<u64> {
    let Some(text) = text else { return vec![] };
    let core = text.split('-').next().unwrap_or("");
    core.split('.').map(|p| p.trim().parse::<u64>()).collect::<std::result::Result<Vec<_>, _>>().unwrap_or_default()
}

pub fn is_newer(latest: Option<&str>, current: Option<&str>) -> bool {
    let (new, old) = (parse_version(latest), parse_version(current));
    !new.is_empty() && !old.is_empty() && new > old
}

fn curl_json(url: &str, timeout: u64, headers: &[&str]) -> Option<Value> {
    let mut command = Command::new("curl");
    command.args(["-fsSL", "--max-time", &timeout.to_string(), "-A", PACKAGE]);
    for h in headers {
        command.args(["-H", h]);
    }
    let out = command.arg(url).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

pub fn fetch_latest(timeout: u64) -> Option<String> {
    if let Some(v) = env("FAST_IOS_LATEST_VERSION") {
        return Some(v); // tests, or a mirror the registry cannot reach
    }
    if switched_off() {
        return None;
    }
    // Offline, proxy, a registry change: no notice, never an error.
    curl_json(REGISTRY, timeout, &[]).and_then(|d| d["version"].as_str().map(str::to_owned))
}

fn git(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    Command::new("git").arg("-C").arg(root).args(args).stdin(Stdio::null()).output().ok()
}

/// Fetches origin/main for a linked checkout and returns how many commits it is behind.
/// Only the detached once-a-day refresh calls this, never an engine's hot path.
fn linked_clone_status(root: &Path) -> (Option<PathBuf>, Option<u64>) {
    if switched_off() {
        return (None, None);
    }
    let Some(inside) = git(root, &["rev-parse", "--is-inside-work-tree"]) else { return (None, None) };
    if !inside.status.success() || String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return (None, None);
    }
    let _ = git(root, &["fetch", "-q", "origin", "main"]);
    let resolved = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
    match git(root, &["rev-list", "--count", "HEAD..origin/main"]) {
        Some(o) if o.status.success() => match String::from_utf8_lossy(&o.stdout).trim().parse() {
            Ok(n) => (Some(resolved), Some(n)),
            Err(_) => (None, None),
        },
        Some(_) => (Some(resolved), None),
        None => (None, None),
    }
}

fn fetch_latest_tool(name: &str) -> Option<String> {
    if let Some(v) = env(&format!("FAST_IOS_LATEST_{}_VERSION", name.to_uppercase())) {
        return Some(v);
    }
    let data = curl_json(tool_release(name)?, 3, &["Accept: application/vnd.github+json"])?;
    let tag = data["tag_name"].as_str()?;
    Some(tag.strip_prefix('v').unwrap_or(tag).to_owned())
}

fn read_map(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn write_map(path: &Path, data: &Map<String, Value>) {
    let _ = (|| -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let temporary = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
        std::fs::write(&temporary, Value::Object(data.clone()).to_string())?;
        std::fs::rename(&temporary, path)
    })();
}

fn number(data: &Map<String, Value>, key: &str) -> Option<f64> {
    match data.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn day_old(data: &Map<String, Value>, key: &str, now: f64) -> bool {
    number(data, key).is_none_or(|at| now - at >= DAY)
}

/// A cached/latest tool version and where it came from, for install.sh --check.
fn latest_tool_once_a_day(name: &str, cache: &Path, now: f64) -> (Option<String>, &'static str) {
    if switched_off() {
        return (None, "disabled");
    }
    let mut data = read_map(cache);
    let mut source = "cache";
    if day_old(&data, "checked_at", now) {
        let latest = fetch_latest_tool(name);
        data.insert("checked_at".into(), now.into());
        source = if latest.is_some() { "github" } else { "offline" };
        if let Some(latest) = latest {
            data.insert("latest".into(), latest.into());
        }
        write_map(cache, &data);
    }
    (data.get("latest").and_then(Value::as_str).map(str::to_owned), source)
}

fn pinned_tool_version(name: &str, path: &Path) -> Option<String> {
    let data: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    match &data[name]["version"] {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn tool_binary_version(path: &Path) -> Option<String> {
    let out = Command::new(path).arg("--version").stdin(Stdio::null()).output().ok()?;
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let found = Regex::new(r"\d+(?:\.\d+)+").unwrap().find(&text).map(|m| m.as_str().to_owned());
    if out.status.success() { found } else { None }
}

/// An advisory lock on `path` (created as needed), shared or exclusive; released when dropped.
pub struct Lock(#[allow(dead_code)] Option<File>);

fn open_lock(path: &Path) -> Option<File> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Serialises read-modify-write of the cache across engines running at once.
fn cache_lock(cache: &Path) -> Lock {
    let name = cache.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let file = open_lock(&cache.with_file_name(format!("{name}.lock")));
    Lock(file.filter(|f| f.lock().is_ok()))
}

/// Shared for a fast* invocation; the daily updater takes the exclusive side.
pub fn runtime_lock() -> Lock {
    if env("FAST_IOS_AUTO_UPDATE_RUNNING").is_some() {
        return Lock(None);
    }
    Lock(open_lock(&runtime_lock_file()).filter(|f| f.lock_shared().is_ok()))
}

/// The exclusive side, never waiting on an active test run: None when a run holds it.
pub fn exclusive_runtime_lock(path: &Path) -> Option<Lock> {
    match open_lock(path) {
        Some(f) => f.try_lock().is_ok().then(|| Lock(Some(f))),
        None => Some(Lock(None)),
    }
}

fn refresh() {
    let latest = fetch_latest(3);
    let (clone, behind) = own_root().map_or((None, None), |r| linked_clone_status(&r));
    let cache = cache_file();
    let _lock = cache_lock(&cache);
    let mut data = read_map(&cache);
    data.insert("checked_at".into(), now().into());
    if let Some(latest) = latest {
        data.insert("latest".into(), latest.into());
    }
    match clone {
        Some(clone) => {
            data.insert("clone".into(), clone.to_string_lossy().into_owned().into());
            if let Some(behind) = behind {
                data.insert("clone_behind".into(), behind.into());
            }
        }
        None => {
            data.remove("clone");
            data.remove("clone_behind");
        }
    }
    write_map(&cache, &data);
}

fn start_refresh() {
    use std::os::unix::process::CommandExt;
    if let Ok(me) = std::env::current_exe() {
        let _ = Command::new(me)
            .args(["update-check", "--refresh"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
    }
}

/// What `notice` needs besides the cache: the installed version, the links, and whether to refresh.
pub struct Context {
    pub cache: PathBuf,
    pub current: Option<String>,
    pub missing: (Vec<String>, PathBuf),
    pub refresh: Box<dyn Fn()>,
}

/// The line to print, or None. Starts a refresh when the cache is a day old.
pub fn notice(now: f64, cx: &Context) -> Option<String> {
    if switched_off() {
        return None;
    }
    let _lock = cache_lock(&cx.cache);
    let mut data = read_map(&cx.cache);
    if day_old(&data, "checked_at", now) {
        data.insert("checked_at".into(), now.into()); // one refresh a day even when several runs start together
        write_map(&cx.cache, &data);
        (cx.refresh)();
    }
    let (missing, clone) = &cx.missing;
    let signature = missing.join(",");
    if !missing.is_empty()
        && (data.get("links_signature").and_then(Value::as_str) != Some(signature.as_str()) || day_old(&data, "links_notified_at", now))
    {
        data.insert("links_signature".into(), signature.into());
        data.insert("links_notified_at".into(), now.into());
        write_map(&cx.cache, &data);
        return Some(format!(
            "{PACKAGE}: new commands not linked ({}); run ./install.sh --link in {} or npx {PACKAGE}",
            missing.join(", "),
            clone.display()
        ));
    }
    let behind = data.get("clone_behind").and_then(Value::as_u64).unwrap_or(0);
    if let Some(clone) = data.get("clone").and_then(Value::as_str).filter(|c| !c.is_empty()).map(str::to_owned)
        && behind > 0
    {
        let signature = format!("{clone}:{behind}");
        if data.get("clone_signature").and_then(Value::as_str) != Some(signature.as_str()) || day_old(&data, "clone_notified_at", now) {
            data.insert("clone_signature".into(), signature.into());
            data.insert("clone_notified_at".into(), now.into());
            write_map(&cx.cache, &data);
            let s = if behind != 1 { "s" } else { "" };
            return Some(format!(
                "{PACKAGE}: linked clone is {behind} commit{s} behind origin/main; run git -C \"{clone}\" pull --rebase && \"{clone}/install.sh\" --link"
            ));
        }
    }
    let latest = data.get("latest").and_then(Value::as_str).map(str::to_owned);
    let current = cx.current.clone();
    if !is_newer(latest.as_deref(), current.as_deref()) {
        return None;
    }
    if !day_old(&data, "notified_at", now) {
        return None;
    }
    data.insert("notified_at".into(), now.into());
    write_map(&cx.cache, &data);
    let (current, latest) = (current.unwrap_or_default(), latest.unwrap_or_default());
    let (old, new) = (parse_version(Some(&current)), parse_version(Some(&latest)));
    let hint = if !old.is_empty() && !new.is_empty() && new[0] > old[0] {
        format!("major update; run manually: npx {PACKAGE} update")
    } else {
        format!("run: npx {PACKAGE} update; auto-update: npx {PACKAGE} auto-update on")
    };
    Some(format!("update available: {PACKAGE} {current} -> {latest} ({hint})"))
}

static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A readiness failure that must stay the command's only output line: no notice after it.
pub fn quiet() {
    QUIET.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn is_quiet() -> bool {
    QUIET.load(std::sync::atomic::Ordering::SeqCst)
}

/// After an engine's run: one line on stderr at most once a day. Never fails the run.
pub fn print_notice() {
    if switched_off() {
        return;
    }
    let root = own_root();
    let cx = Context {
        cache: cache_file(),
        current: root.as_deref().and_then(installed_version),
        missing: root.as_deref().map_or_else(|| (vec![], PathBuf::new()), missing_links),
        refresh: Box::new(start_refresh),
    };
    if let Some(line) = notice(now(), &cx) {
        use std::io::Write;
        // A closed stderr (`2>&-`) or a closed pipe: say nothing, keep the exit code.
        let _ = writeln!(std::io::stderr(), "{line}");
    }
}

pub fn main(args: &[String]) -> Result<i32> {
    match args.first().map(String::as_str) {
        Some("--refresh") => {
            refresh();
            Ok(0)
        }
        Some("--status") => {
            let latest = fetch_latest(3);
            let root = args.get(1).map(PathBuf::from).or_else(own_root);
            let current = root.as_deref().and_then(installed_version);
            let mut line = format!(
                "version={} latest={}",
                current.as_deref().unwrap_or("unknown"),
                latest.as_deref().unwrap_or("unknown (offline?)")
            );
            if is_newer(latest.as_deref(), current.as_deref()) {
                line += &format!(" (update: npx {PACKAGE} update)");
            }
            println!("{line}");
            Ok(0)
        }
        Some("--tool-status") if args.len() >= 4 && tool_release(&args[1]).is_some() => {
            let name = &args[1];
            let pinned = pinned_tool_version(name, Path::new(&args[2]));
            let installed = tool_binary_version(Path::new(&args[3]));
            let (latest, source) = latest_tool_once_a_day(name, &tool_cache_file(name), now());
            let mut line = format!(
                "{name}-pin={} installed={} latest={}",
                pinned.as_deref().unwrap_or("unknown"),
                installed.as_deref().unwrap_or("missing"),
                latest.as_deref().unwrap_or(source)
            );
            if is_newer(latest.as_deref(), pinned.as_deref()) {
                line += &format!(" (update: npx {PACKAGE} update-{name})");
            }
            println!("{line}");
            Ok(0)
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(2)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    pub(crate) struct Scratch(pub PathBuf);
    impl Scratch {
        pub(crate) fn new(tag: &str) -> Self {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!("fast-ios-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seed(cache: &Path, data: Value) {
        std::fs::write(cache, data.to_string()).unwrap();
    }

    fn context(cache: &Path, current: &str) -> Context {
        Context { cache: cache.to_owned(), current: Some(current.into()), missing: (vec![], PathBuf::new()), refresh: Box::new(|| {}) }
    }

    #[test]
    fn the_environment_switches_checks_off() {
        assert!(off_by(Some("1".into()), None));
        assert!(off_by(None, Some("true".into())));
        assert!(!off_by(None, None));
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer(Some("2.0.10"), Some("2.0.9")));
        assert!(is_newer(Some("2.1.0"), Some("2.0.3")));
        assert!(!is_newer(Some("2.0.3"), Some("2.0.3")));
        assert!(!is_newer(Some("1.9.0"), Some("2.0.0")));
        assert!(!is_newer(None, Some("2.0.0")));
        assert!(!is_newer(Some("garbage"), Some("2.0.0")));
    }

    // The env-dependent checks (FAST_IOS_NO_UPDATE_CHECK, CI) run in one test so parallel tests never see them.
    #[test]
    fn notices_once_a_day_and_switched_off_by_environment() {
        let dir = Scratch::new("notice");
        let cache = dir.0.join("update.json");
        seed(&cache, serde_json::json!({"checked_at": 1000, "latest": "2.0.9"}));
        let cx = context(&cache, "2.0.3");
        assert_eq!(
            notice(1060.0, &cx).as_deref(),
            Some("update available: fast-ios-device-test 2.0.3 -> 2.0.9 (run: npx fast-ios-device-test update; auto-update: npx fast-ios-device-test auto-update on)")
        );
        assert_eq!(notice(1120.0, &cx), None);
        assert!(notice(1060.0 + DAY, &cx).is_some());

        seed(&cache, serde_json::json!({"checked_at": 1000, "latest": "2.0.3"}));
        assert_eq!(notice(1001.0, &cx), None);
        seed(&cache, serde_json::json!({"checked_at": 1000, "latest": "1.0.0"}));
        assert_eq!(notice(1001.0, &cx), None);
    }

    #[test]
    fn missing_launchers_print_once_a_day() {
        let dir = Scratch::new("links");
        let cache = dir.0.join("update.json");
        seed(&cache, serde_json::json!({"checked_at": 1000, "latest": "2.0.3"}));
        let clone = dir.0.join("clone");
        let mut cx = context(&cache, "2.0.3");
        cx.missing = (vec!["fastCarPlayTest".into(), "fastUIReview".into()], clone.clone());
        assert_eq!(
            notice(1001.0, &cx),
            Some(format!(
                "fast-ios-device-test: new commands not linked (fastCarPlayTest, fastUIReview); run ./install.sh --link in {} or npx fast-ios-device-test",
                clone.display()
            ))
        );
        assert_eq!(notice(1002.0, &cx), None);
        assert!(notice(1001.0 + DAY, &cx).is_some());
    }

    #[test]
    fn link_inventory_comes_from_install_sh() {
        let dir = Scratch::new("inventory");
        std::fs::write(
            dir.0.join("install.sh"),
            "link \"$HERE/bin/fast-ios-device-test\" \"$BIN_DIR/fastSimulatorTest\"\n\
             link \"$HERE/bin/fast-ios-device-test\" \"$BIN_DIR/fastCarPlayTest\"\n\
             link \"$HERE/commands/fastSimulatorTest.md\" \"$COMMANDS_DIR/fastSimulatorTest.md\"\n\
             link \"$HERE/commands/fastCarPlayTest.md\" \"$COMMANDS_DIR/fastCarPlayTest.md\"\n",
        )
        .unwrap();
        assert_eq!(
            expected_links(&dir.0),
            (vec!["fastSimulatorTest".to_owned(), "fastCarPlayTest".to_owned()], vec!["fastSimulatorTest".to_owned(), "fastCarPlayTest".to_owned()])
        );
        // The shipped install.sh names every launcher this program answers to.
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let (launchers, commands) = expected_links(repo);
        for name in ["fastSimulatorTest", "fastUITest", "fastDeviceTest", "fastCarPlayTest", "fastUIReview", "fastUIMap", "fastEvidenceSheet", "fastUIClean", "fastUIReport"] {
            assert!(launchers.contains(&name.to_owned()), "{name} not linked by install.sh");
        }
        assert!(commands.contains(&"fastSimulatorTest".to_owned()));
    }

    #[test]
    fn refresh_starts_only_when_the_cache_is_a_day_old() {
        let dir = Scratch::new("refresh");
        let cache = dir.0.join("update.json");
        seed(&cache, serde_json::json!({"checked_at": 1000}));
        let count = Rc::new(Cell::new(0));
        let seen = count.clone();
        let mut cx = context(&cache, "2.0.3");
        cx.refresh = Box::new(move || seen.set(seen.get() + 1));
        notice(1060.0, &cx);
        assert_eq!(count.get(), 0);
        notice(1000.0 + DAY, &cx);
        notice(1001.0 + DAY, &cx);
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn no_cache_never_fails_and_prints_nothing() {
        let dir = Scratch::new("nocache");
        let cache = dir.0.join("update.json");
        let cx = context(&cache, "2.0.3");
        assert_eq!(notice(5.0, &cx), None);
        std::fs::write(&cache, "not json").unwrap();
        assert_eq!(notice(5.0 + DAY, &cx), None);
    }

    #[test]
    fn major_notice_requires_a_manual_update() {
        let dir = Scratch::new("major");
        let cache = dir.0.join("update.json");
        seed(&cache, serde_json::json!({"checked_at": 1000, "latest": "3.0.0"}));
        let line = notice(1001.0, &context(&cache, "2.9.9")).unwrap_or_default();
        assert!(line.contains("major update; run manually"), "{line}");
        assert!(!line.contains("auto-update on"));
    }

    #[test]
    fn linked_clone_behind_origin_main_prints_git_advice() {
        let dir = Scratch::new("behind");
        let cache = dir.0.join("update.json");
        seed(&cache, serde_json::json!({"checked_at": 1000, "latest": "2.0.3", "clone": "/x/clone", "clone_behind": 2}));
        let line = notice(1001.0, &context(&cache, "2.0.3")).unwrap_or_default();
        assert!(line.contains("linked clone is 2 commits behind origin/main"), "{line}");
        assert!(line.contains("pull --rebase"));
    }

    #[test]
    fn concurrent_threads_print_the_notice_once() {
        let dir = Scratch::new("concurrent");
        let cache = dir.0.join("update.json");
        seed(&cache, serde_json::json!({"checked_at": 1e10, "latest": "999.0.0"}));
        let printed: usize = (0..8)
            .map(|_| {
                let cache = cache.clone();
                std::thread::spawn(move || notice(1e10 + 5.0, &context(&cache, "1.0.0")).is_some() as usize)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .sum();
        assert_eq!(printed, 1);
    }

    #[test]
    fn the_cached_tool_version_is_used_for_a_day() {
        let dir = Scratch::new("tool");
        let cache = dir.0.join("axe-update.json");
        seed(&cache, serde_json::json!({"checked_at": 1000, "latest": "1.9.0"}));
        if !switched_off() {
            assert_eq!(latest_tool_once_a_day("axe", &cache, 1001.0), (Some("1.9.0".into()), "cache"));
        }
    }

    #[test]
    fn tool_pins_and_versions_are_read() {
        let dir = Scratch::new("pins");
        let pin = dir.0.join("tools.json");
        std::fs::write(&pin, r#"{"axe": {"version": "1.8.0"}}"#).unwrap();
        assert_eq!(pinned_tool_version("axe", &pin).as_deref(), Some("1.8.0"));
        assert_eq!(pinned_tool_version("baguette", &pin), None);
        let binary = dir.0.join("axe");
        std::fs::write(&binary, "#!/bin/sh\necho 1.8.0\n").unwrap();
        std::fs::set_permissions(&binary, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(tool_binary_version(&binary).as_deref(), Some("1.8.0"));
        std::fs::write(dir.0.join("package.json"), r#"{"version": "2.0.1"}"#).unwrap();
        assert_eq!(installed_version(&dir.0).as_deref(), Some("2.0.1"));
    }

    #[test]
    fn a_held_runtime_lock_keeps_the_updater_out() {
        let dir = Scratch::new("lock");
        let path = dir.0.join("runtime.lock");
        let shared = open_lock(&path).unwrap();
        shared.lock_shared().unwrap();
        assert!(open_lock(&path).unwrap().try_lock().is_err());
        drop(shared);
        assert!(open_lock(&path).unwrap().try_lock().is_ok());
    }
}
