//! Manages and runs fast-ios-device-test's per-user daily launchd updater.
//!
//!     fast-ios-device-test auto-update on [root] | off | status | --run [root]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use crate::Result;
use crate::update::{self, PACKAGE};

/// A stuck npm download must not keep the daily job alive until the next day.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
pub const LABEL: &str = "com.dungvc.fast-ios-device-test.update";
const MAX_LOG_BYTES: u64 = 1_000_000;
const USAGE: &str = "usage: fast-ios-device-test auto-update on [root] | off | status | --run";

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn home() -> PathBuf {
    crate::cli::home()
}

fn agent_path() -> PathBuf {
    env("FAST_IOS_LAUNCH_AGENT").map_or_else(|| home().join(format!("Library/LaunchAgents/{LABEL}.plist")), PathBuf::from)
}

fn log_path() -> PathBuf {
    env("FAST_IOS_UPDATE_LOG").map_or_else(|| home().join("Library/Logs/fast-ios-device-test-update.log"), PathBuf::from)
}

fn status_path() -> PathBuf {
    env("FAST_IOS_AUTO_UPDATE_STATUS").map_or_else(|| home().join("Library/Caches").join(PACKAGE).join("auto-update.json"), PathBuf::from)
}

fn bin_dir() -> PathBuf {
    env("FAST_IOS_BIN_DIR").map_or_else(|| home().join(".local/bin"), PathBuf::from)
}

/// The folder the launchers run from: <root>/bin/fast-ios-device-test.
fn installed_root() -> Option<PathBuf> {
    let program = std::fs::canonicalize(bin_dir().join("fastSimulatorTest")).ok()?;
    program.parent()?.parent().map(Path::to_owned)
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

fn date(args: &[&str]) -> String {
    Command::new("date").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

/// Where the daily job writes: its log and its last result.
pub struct Daily {
    pub log: PathBuf,
    pub status: PathBuf,
    pub lock: PathBuf,
}

impl Daily {
    fn from_env() -> Self {
        Daily { log: log_path(), status: status_path(), lock: update::runtime_lock_file() }
    }

    fn rotate_log(&self) {
        if self.log.metadata().is_ok_and(|m| m.len() >= MAX_LOG_BYTES) {
            let name = self.log.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let previous = self.log.with_file_name(format!("{name}.1"));
            let _ = std::fs::remove_file(&previous);
            let _ = std::fs::rename(&self.log, previous);
        }
    }

    fn write_status(&self, result: &str, detail: &str) {
        let _ = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(self.status.parent().unwrap_or(Path::new(".")))?;
            let name = self.status.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let temporary = self.status.with_file_name(format!("{name}.{}.tmp", std::process::id()));
            std::fs::write(&temporary, format!("{}\n", json!({"last_run": update::now(), "result": result, "detail": detail})))?;
            std::fs::rename(&temporary, &self.status)
        })();
    }

    fn append_log(&self, message: &str) {
        use std::io::Write;
        let _ = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(self.log.parent().unwrap_or(Path::new(".")))?;
            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&self.log)?;
            writeln!(file, "{} {message}", date(&["+%Y-%m-%d %H:%M:%S"]))
        })();
    }

    fn done(&self, result: &str, detail: &str, code: i32) -> i32 {
        self.write_status(result, detail);
        code
    }
}

/// The launchd job, with its keys in the order Python's plistlib wrote them (sorted).
fn job(root: &Path, npx: Option<&Path>) -> plist::Dictionary {
    // launchd starts with a bare PATH: keep the folder that holds this shell's npx (nvm, fnm,
    // volta, Homebrew) in front of the defaults, or the daily job cannot find npx.
    let defaults = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];
    let mut folders: Vec<String> = npx.and_then(Path::parent).map(|p| p.to_string_lossy().into_owned()).into_iter().collect();
    for folder in defaults {
        if !folders.iter().any(|f| f == folder) {
            folders.push(folder.into());
        }
    }
    let mut environment = plist::Dictionary::new();
    if env("FAST_IOS_NO_UPDATE_CHECK").is_some() {
        environment.insert("FAST_IOS_NO_UPDATE_CHECK".into(), "1".into());
    }
    environment.insert("PATH".into(), folders.join(":").into());
    let program = root.join("bin").join(PACKAGE);
    let arguments: Vec<plist::Value> =
        [program.to_string_lossy().into_owned(), "auto-update".into(), "--run".into(), root.to_string_lossy().into_owned()].into_iter().map(Into::into).collect();
    let mut interval = plist::Dictionary::new();
    interval.insert("Hour".into(), 9.into());
    interval.insert("Minute".into(), 0.into());
    let mut d = plist::Dictionary::new();
    d.insert("EnvironmentVariables".into(), environment.into());
    d.insert("Label".into(), LABEL.into());
    d.insert("ProcessType".into(), "Background".into());
    d.insert("ProgramArguments".into(), arguments.into());
    d.insert("StandardErrorPath".into(), "/dev/null".into());
    d.insert("StandardOutPath".into(), "/dev/null".into());
    d.insert("StartCalendarInterval".into(), interval.into());
    d
}

fn launchctl(args: &[&str]) -> std::result::Result<(), String> {
    let program = which("launchctl").unwrap_or_else(|| "/bin/launchctl".into());
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let message = [&out.stderr, &out.stdout].iter().map(|b| String::from_utf8_lossy(b).trim().to_owned()).find(|t| !t.is_empty());
    Err(message.unwrap_or_else(|| format!("launchctl {} failed", args.join(" "))))
}

fn uid() -> String {
    Command::new("id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

fn write_job(root: &Path, path: &Path) -> std::result::Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
    plist::Value::Dictionary(job(&root, which("npx").as_deref())).to_file_xml(path).map_err(|e| e.to_string())
}

fn enable(root: &Path) -> i32 {
    let program = root.join("bin").join(PACKAGE);
    if !program.is_file() {
        eprintln!("auto-update: cannot find {}; install the tool first", program.display());
        return 1;
    }
    let path = agent_path();
    if let Err(e) = write_job(root, &path) {
        eprintln!("auto-update: failed to write {}: {e}", path.display());
        return 1;
    }
    if env("FAST_IOS_AUTO_UPDATE_RUNNING").is_none() {
        let domain = format!("gui/{}", uid());
        let path_text = path.to_string_lossy().into_owned();
        let _ = launchctl(&["bootout", &domain, &path_text]);
        if let Err(e) = launchctl(&["bootstrap", &domain, &path_text]) {
            let _ = std::fs::remove_file(&path);
            eprintln!("auto-update: failed to load {}: {e}", path.display());
            return 1;
        }
    }
    println!("auto-update: on (daily; turn off: npx {PACKAGE} auto-update off)");
    0
}

fn disable() -> i32 {
    let path = agent_path();
    let _ = launchctl(&["bootout", &format!("gui/{}", uid()), &path.to_string_lossy()]);
    let _ = std::fs::remove_file(&path);
    println!("auto-update: off");
    0
}

fn read_status(path: &Path) -> String {
    let data: Option<Value> = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok());
    let Some(data) = data else { return "last=never".into() };
    let Some(last) = data["last_run"].as_f64() else { return "last=never".into() };
    let stamp = date(&["-r", &(last as i64).to_string(), "+%Y-%m-%d %H:%M:%S"]);
    let detail = match &data["detail"] {
        Value::String(s) if !s.is_empty() => format!(" ({s})"),
        _ => String::new(),
    };
    format!("last={stamp} result={}{detail}", data["result"].as_str().unwrap_or("unknown"))
}

fn show_status() -> i32 {
    let state = if agent_path().is_file() { "on" } else { "off" };
    println!("auto-update: {state}; {}", read_status(&status_path()));
    0
}

/// How the daily job asks npm and runs the update; tests replace both.
pub struct Npm {
    pub latest: Box<dyn Fn() -> Option<String>>,
    pub npx: Option<PathBuf>,
    pub timeout: Duration,
}

pub fn run_daily(root: Option<PathBuf>, daily: &Daily, npm: &Npm) -> i32 {
    daily.rotate_log();
    if env("FAST_IOS_NO_UPDATE_CHECK").is_some() {
        daily.append_log("skipped: FAST_IOS_NO_UPDATE_CHECK=1 (no network checks)");
        return daily.done("skipped", "network checks disabled", 0);
    }
    let root = root.or_else(installed_root);
    if let Some(root) = root.as_deref().filter(|r| r.join(".git").exists()) {
        let root = root.display();
        daily.append_log(&format!("linked clone: no automatic update; run git -C \"{root}\" pull --rebase && \"{root}/install.sh\" --link"));
        return daily.done("skipped", "linked clone; use git", 0);
    }
    let Some(_lock) = update::exclusive_runtime_lock(&daily.lock) else {
        daily.append_log("skipped: a fast* run is active; retrying next day");
        return daily.done("skipped", "fast* run active", 0);
    };
    let current = root.as_deref().and_then(update::installed_version);
    let Some(latest) = (npm.latest)() else {
        daily.append_log("failed: npm registry unavailable");
        return daily.done("failed", "npm registry unavailable", 1);
    };
    let (old, new) = (update::parse_version(current.as_deref()), update::parse_version(Some(&latest)));
    if !old.is_empty() && !new.is_empty() && new <= old {
        let current = current.unwrap_or_default();
        daily.append_log(&format!("up to date: {current}"));
        return daily.done("ok", &format!("up to date {current}"), 0);
    }
    if !old.is_empty() && !new.is_empty() && new[0] > old[0] {
        let detail = format!("major update available {} -> {latest}; run npx {PACKAGE} update manually", current.unwrap_or_default());
        daily.append_log(&detail);
        return daily.done("notice", &detail, 0);
    }
    let Some(npx) = &npm.npx else {
        daily.append_log("failed: npx is not on PATH");
        return daily.done("failed", "npx missing", 1);
    };
    daily.append_log(&format!("updating {} -> {latest} and installed agent plugins", current.as_deref().unwrap_or("unknown")));
    let mut command = Command::new(npx);
    command
        .args(["--yes", &format!("{PACKAGE}@{latest}"), "update"])
        .env("FAST_IOS_LATEST_VERSION", &latest)
        .env("FAST_IOS_AUTO_UPDATE_RUNNING", "1");
    let result = match crate::media::run_for(&mut command, npm.timeout) {
        Ok(out) => out,
        Err(e) if e.contains(" took over ") => {
            daily.append_log(&format!("failed: the update did not finish within {}s", npm.timeout.as_secs()));
            return daily.done("failed", "update timed out", 1);
        }
        Err(e) => {
            daily.append_log(&format!("failed: {e}"));
            return daily.done("failed", "npx failed to start", 1);
        }
    };
    let output: Vec<String> =
        [&result.stdout, &result.stderr].iter().map(|b| String::from_utf8_lossy(b).trim().to_owned()).filter(|t| !t.is_empty()).collect();
    if !output.is_empty() {
        daily.append_log(&output.join("\n"));
    }
    let code = result.status.code().unwrap_or(1);
    let state = if code == 0 { "ok" } else { "failed" };
    daily.append_log(&format!("finished: {state} exit={code}"));
    daily.done(state, &format!("version {latest}; exit {code}"), code)
}

pub fn main(args: &[String]) -> Result<i32> {
    let root_arg = |i: usize| args.get(i).map(|a| crate::cli::expanded(a));
    Ok(match args.first().map(String::as_str) {
        Some("--run") => {
            let npm = Npm { latest: Box::new(|| update::fetch_latest(5)), npx: which("npx"), timeout: UPDATE_TIMEOUT };
            run_daily(root_arg(1), &Daily::from_env(), &npm)
        }
        None | Some("status") => show_status(),
        Some("off") => disable(),
        Some("on") => match root_arg(1).or_else(installed_root) {
            Some(root) => enable(&root),
            None => {
                eprintln!("auto-update: tool is not installed; run npx {PACKAGE} first");
                1
            }
        },
        _ => {
            eprintln!("{USAGE}");
            2
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::tests::Scratch;

    fn setup(tag: &str, version: &str) -> (Scratch, PathBuf, Daily) {
        let dir = Scratch::new(tag);
        let root = dir.0.join("tool");
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("package.json"), format!("{{\"version\":\"{version}\"}}")).unwrap();
        let daily = Daily { log: dir.0.join("update.log"), status: dir.0.join("status.json"), lock: dir.0.join("runtime.lock") };
        (dir, root, daily)
    }

    fn npm(latest: &'static str, npx: Option<PathBuf>, timeout: Duration) -> Npm {
        Npm { latest: Box::new(move || Some(latest.to_owned())), npx, timeout }
    }

    fn result(daily: &Daily) -> String {
        let data: Value = serde_json::from_str(&std::fs::read_to_string(&daily.status).unwrap()).unwrap();
        data["result"].as_str().unwrap().to_owned()
    }

    fn log(daily: &Daily) -> String {
        std::fs::read_to_string(&daily.log).unwrap_or_default()
    }

    fn script(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }

    #[test]
    fn the_launch_agent_runs_daily_and_keeps_the_folder_of_npx() {
        let root = Path::new("/x/tool");
        let job = job(root, Some(Path::new("/h/.nvm/versions/node/v24/bin/npx")));
        assert_eq!(job["Label"].as_string(), Some(LABEL));
        let interval = job["StartCalendarInterval"].as_dictionary().unwrap();
        assert_eq!((interval["Hour"].as_signed_integer(), interval["Minute"].as_signed_integer()), (Some(9), Some(0)));
        let arguments: Vec<&str> = job["ProgramArguments"].as_array().unwrap().iter().filter_map(|v| v.as_string()).collect();
        assert_eq!(arguments, ["/x/tool/bin/fast-ios-device-test", "auto-update", "--run", "/x/tool"]);
        let path = job["EnvironmentVariables"].as_dictionary().unwrap()["PATH"].as_string().unwrap().to_owned();
        let folders: Vec<&str> = path.split(':').collect();
        assert_eq!(folders[0], "/h/.nvm/versions/node/v24/bin");
        assert!(folders.contains(&"/usr/bin"));
        assert_eq!(job["ProcessType"].as_string(), Some("Background"));
        let dir = Scratch::new("plist");
        let file = dir.0.join("agent.plist");
        plist::Value::Dictionary(job).to_file_xml(&file).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("<string>com.dungvc.fast-ios-device-test.update</string>"));
        assert_eq!(read_status(&dir.0.join("none.json")), "last=never");
    }

    #[test]
    fn a_patch_update_runs_the_exact_safe_version() {
        let (dir, root, daily) = setup("patch", "2.1.1");
        let calls = dir.0.join("calls");
        let npx = dir.0.join("npx");
        script(&npx, &format!("echo \"$@ $FAST_IOS_LATEST_VERSION $FAST_IOS_AUTO_UPDATE_RUNNING\" >> '{}'", calls.display()));
        assert_eq!(run_daily(Some(root), &daily, &npm("2.2.0", Some(npx), UPDATE_TIMEOUT)), 0);
        assert_eq!(std::fs::read_to_string(&calls).unwrap().trim(), "--yes fast-ios-device-test@2.2.0 update 2.2.0 1");
        assert_eq!(result(&daily), "ok");
    }

    #[test]
    fn up_to_date_does_nothing() {
        let (_dir, root, daily) = setup("uptodate", "2.1.1");
        assert_eq!(run_daily(Some(root), &daily, &npm("2.1.1", None, UPDATE_TIMEOUT)), 0);
        assert!(log(&daily).contains("up to date"));
        assert_eq!(result(&daily), "ok");
    }

    #[test]
    fn a_hung_update_fails_cleanly() {
        let (dir, root, daily) = setup("hang", "2.1.1");
        let npx = dir.0.join("npx");
        script(&npx, "sleep 5");
        assert_eq!(run_daily(Some(root), &daily, &npm("2.2.0", Some(npx), Duration::from_millis(300))), 1);
        assert!(log(&daily).contains("did not finish"));
        assert_eq!(result(&daily), "failed");
    }

    #[test]
    fn a_major_update_only_writes_a_notice() {
        let (_dir, root, daily) = setup("majorjob", "2.1.1");
        assert_eq!(run_daily(Some(root), &daily, &npm("3.0.0", None, UPDATE_TIMEOUT)), 0);
        assert!(log(&daily).contains("major update available"));
        assert_eq!(result(&daily), "notice");
    }

    #[test]
    fn a_held_runtime_lock_skips_the_network() {
        let (_dir, root, daily) = setup("held", "2.1.1");
        let held = std::fs::OpenOptions::new().create(true).append(true).open(&daily.lock).unwrap();
        held.lock_shared().unwrap();
        let asked = Npm { latest: Box::new(|| panic!("no network during a run")), npx: None, timeout: UPDATE_TIMEOUT };
        assert_eq!(run_daily(Some(root), &daily, &asked), 0);
        assert!(log(&daily).contains("fast* run is active"));
    }

    #[test]
    fn no_npx_fails() {
        let (_dir, root, daily) = setup("nonpx", "2.1.1");
        assert_eq!(run_daily(Some(root), &daily, &npm("2.2.0", None, UPDATE_TIMEOUT)), 1);
        assert_eq!(result(&daily), "failed");
    }

    #[test]
    fn a_linked_clone_gets_git_advice() {
        let (_dir, root, daily) = setup("clone", "2.1.1");
        std::fs::create_dir(root.join(".git")).unwrap();
        let asked = Npm { latest: Box::new(|| panic!("no network for a clone")), npx: None, timeout: UPDATE_TIMEOUT };
        assert_eq!(run_daily(Some(root), &daily, &asked), 0);
        assert!(log(&daily).contains("pull --rebase"));
        assert_eq!(result(&daily), "skipped");
    }

    #[test]
    fn a_megabyte_log_is_rotated() {
        let (dir, _root, daily) = setup("rotate", "2.1.1");
        std::fs::write(&daily.log, vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        daily.rotate_log();
        daily.append_log("next");
        assert!(dir.0.join("update.log.1").is_file());
        assert!(daily.log.metadata().unwrap().len() < 1000);
    }
}
