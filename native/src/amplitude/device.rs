//! `amplitude device`: a flow on a physical iPhone through XCUITest, with `serve`, `stop`, `status` and `do`.
//!
//! Its own cache, port, runner name and bundle id: fastDeviceTest runs a different runner build on the same iPhones,
//! and sharing any of them made each tool rebuild, reuse or kill the other's. The runner is
//! amplitude-tracking-test/device-runner, generated with xcodegen and built at run time.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::Result;
use crate::cli::home;
use crate::options::Parser;
use crate::simulator::proc;

const HELP: &str = include_str!("help/device.txt");
const TEST_TARGET: &str = "FastDeviceUITests";
pub(crate) const CACHE: &str = "Library/Caches/amplitude-tracking-test/device";
pub(crate) const PORT_VARIABLE: &str = "AMP_DEVICE_PORT";
pub(crate) const DEFAULT_PORT: u16 = 8766;
/// The runner's bundle id under a wildcard profile.
pub(crate) const RUNNER_ID: &str = "amplitudetest.runner";
const CONTENT_SIZES: [(&str, &str); 12] = [
    ("extra-small", "XS"),
    ("small", "S"),
    ("medium", "M"),
    ("large", "L"),
    ("extra-large", "XL"),
    ("extra-extra-large", "XXL"),
    ("extra-extra-extra-large", "XXXL"),
    ("accessibility-medium", "AccessibilityM"),
    ("accessibility-large", "AccessibilityL"),
    ("accessibility-extra-large", "AccessibilityXL"),
    ("accessibility-extra-extra-large", "AccessibilityXXL"),
    ("accessibility-extra-extra-extra-large", "AccessibilityXXXL"),
];

// MARK: - Small things

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn cache_root() -> PathBuf {
    variable("AMP_DEVICE_CACHE").map_or_else(|| home().join(CACHE), PathBuf::from)
}

fn server_port() -> u16 {
    variable(PORT_VARIABLE).and_then(|p| p.trim().parse().ok()).unwrap_or(DEFAULT_PORT)
}

/// The process name of a device's serving runner. fastDeviceTest stops its own with `pkill -f serve-<udid>.xctestrun`:
/// a name that contains that string would be killed too.
pub(crate) fn serve_name(udid: &str) -> String {
    format!("amp-runner-{udid}.xctestrun")
}

/// The runner's sources: <tool root>/amplitude-tracking-test/device-runner, the program being <tool root>/bin/….
fn runner_source() -> Result<PathBuf> {
    let me = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| e.to_string())?;
    let mut roots: Vec<PathBuf> = me.parent().and_then(Path::parent).map(Path::to_owned).into_iter().collect();
    roots.extend(crate::cli::package().ok());
    let found = roots.iter().map(|r| r.join("amplitude-tracking-test/device-runner")).find(|d| d.join("project.yml").is_file());
    found.ok_or("amplitude-tracking-test/device-runner is not beside fast-ios-device-test: reinstall it".into())
}

fn text(v: &Value) -> String {
    super::py_str(v)
}

fn failed(path: &Path, e: impl std::fmt::Display) -> String {
    crate::cli::failed(path, e)
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    found.sort();
    found
}

/// Everything below a folder; links are not followed.
fn below(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in files(dir) {
        if path.is_dir() && !path.is_symlink() {
            found.extend(below(&path));
        }
        found.push(path);
    }
    found
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn with_name(path: &Path, name: &str) -> PathBuf {
    path.with_file_name(name)
}

// MARK: - Subprocesses

struct Said {
    ok: bool,
    stdout: String,
    stderr: String,
}

fn output(command: &mut Command) -> Result<Said> {
    let out = command.stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", command.get_program().to_string_lossy()))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    Ok(Said { ok: out.status.success(), stdout: text(&out.stdout), stderr: text(&out.stderr) })
}

/// What a command that must succeed printed; else its first three words and the last lines it said.
fn run(command: &mut Command) -> Result<String> {
    let out = output(command)?;
    if out.ok {
        return Ok(out.stdout);
    }
    let said = if out.stderr.is_empty() { &out.stdout } else { &out.stderr };
    let lines = super::splitlines(said.trim());
    let name: Vec<_> =
        [command.get_program()].into_iter().chain(command.get_args().take(2)).map(|a| a.to_string_lossy()).collect();
    Err(format!("{} failed: {}", name.join(" "), lines[lines.len().saturating_sub(8)..].join(" | ")))
}

/// What devicectl answers as JSON.
fn devicectl(args: &[&str]) -> Result<Value> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("amp-devicectl-{}-{n}.json", std::process::id()));
    let said = run(Command::new("xcrun").arg("devicectl").args(args).arg("--json-output").arg(&file));
    let text = std::fs::read(&file);
    let _ = std::fs::remove_file(&file);
    said?;
    serde_json::from_slice(&text.unwrap_or_default()).map_err(|e| format!("devicectl's answer is not JSON: {e}"))
}

fn which(name: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

// MARK: - Device and Xcode

#[derive(Clone, Debug, Default)]
pub(crate) struct Device {
    pub udid: String,
    pub name: String,
    pub os: String,
    /// By cable: a Wi-Fi tunnel is slow and drops mid-run.
    pub connected: bool,
}

fn listed() -> Result<Vec<Value>> {
    let mut said = devicectl(&["list", "devices"])?;
    match said["result"]["devices"].take() {
        Value::Array(devices) => Ok(devices),
        _ => Err("devicectl did not list the devices".into()),
    }
}

pub(crate) fn physical(devices: &[Value]) -> Vec<Device> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    devices
        .iter()
        .filter(|d| d["hardwareProperties"]["reality"] == "physical" && d["hardwareProperties"]["platform"] == "iOS")
        .map(|d| Device {
            udid: text(&d["hardwareProperties"]["udid"]),
            name: text(&d["deviceProperties"]["name"]),
            os: Some(text(&d["deviceProperties"]["osVersionNumber"])).filter(|o| !o.is_empty()).unwrap_or("0".into()),
            connected: d["connectionProperties"]["tunnelState"] == "connected"
                && d["connectionProperties"]["transportType"] == "wired",
        })
        .collect()
}

pub(crate) fn pick(requested: Option<&str>, devices: Vec<Device>) -> Result<Device> {
    if let Some(wanted) = requested.filter(|r| !r.is_empty()) {
        if let Some(device) = devices.iter().find(|d| d.udid == wanted || d.name == wanted) {
            if !device.connected {
                return Err(format!("{} is not plugged in by cable; connect it with a cable and unlock it", device.name));
            }
            return Ok(device.clone());
        }
        return Err(format!("device '{wanted}' not found; known: {}", super::repr_list(devices.iter().map(|d| &d.name))));
    }
    let connected: Vec<&Device> = devices.iter().filter(|d| d.connected).collect();
    match &connected[..] {
        [one] => Ok((*one).clone()),
        [] => Err("no iPhone is plugged in by cable; connect one and unlock it".into()),
        several => {
            let names = super::repr_list(several.iter().map(|d| format!("{} ({}, iOS {})", d.name, d.udid, d.os)));
            Err(format!("pass --device: {} cabled iPhones {names}", several.len()))
        }
    }
}

fn resolve_device(requested: Option<&str>) -> Result<Device> {
    pick(requested, physical(&listed()?))
}

fn major(version: &str) -> u64 {
    version.split('.').next().and_then(|m| m.trim().parse().ok()).unwrap_or(0)
}

fn developer_dir_for(os: &str) -> Result<String> {
    if let Some(own) = variable("FAST_DEVICE_DEVELOPER_DIR") {
        return Ok(own);
    }
    let mut sdks = Vec::new();
    for app in files(Path::new("/Applications")).into_iter().filter(|p| file_name(p).starts_with("Xcode") && file_name(p).ends_with(".app")) {
        let developer = app.join("Contents/Developer").to_string_lossy().into_owned();
        let said = output(Command::new("xcrun").args(["--sdk", "iphoneos", "--show-sdk-version"]).env("DEVELOPER_DIR", &developer))?;
        if said.ok {
            sdks.push((major(said.stdout.trim()), developer));
        }
    }
    if sdks.is_empty() {
        return Err("no Xcode with an iphoneos SDK found in /Applications".into());
    }
    sdks.sort();
    // The oldest Xcode whose SDK still covers the device; a device newer than every SDK cannot run a test bundle.
    let known = sdks.iter().map(|(v, _)| v.to_string()).collect::<Vec<_>>().join(", ");
    let fitting = sdks.into_iter().find(|(v, _)| *v >= major(os));
    fitting.map(|(_, dir)| dir).ok_or(format!("no installed Xcode supports iOS {os}; SDKs: [{known}]"))
}

// MARK: - Signing

struct Signing {
    profile: PathBuf,
    uuid: String,
    name: String,
    identity: String,
    team: String,
    bundle_id: String,
    entitlements: plist::Dictionary,
}

unsafe extern "C" {
    fn CC_SHA1(data: *const u8, len: u32, digest: *mut u8) -> *mut u8;
}

fn sha1(data: &[u8]) -> String {
    let mut digest = [0u8; 20];
    // SAFETY: CommonCrypto reads `len` bytes of `data` and writes the 20 of a SHA-1.
    unsafe { CC_SHA1(data.as_ptr(), data.len() as u32, digest.as_mut_ptr()) };
    digest.iter().map(|b| format!("{b:02X}")).collect()
}

/// Hash to name. `-v` still lists revoked certificates, flagged with a CSSMERR suffix.
fn signing_identities() -> Result<HashMap<String, String>> {
    let said = run(Command::new("security").args(["find-identity", "-v", "-p", "codesigning"]))?;
    let re = Regex::new(r#"\)\s+([0-9A-F]{40})\s+"([^"]+)""#).expect("a regex");
    let lines = super::splitlines(&said).into_iter().filter(|l| !l.contains("CSSMERR")).collect::<Vec<_>>();
    Ok(lines.iter().filter_map(|l| re.captures(l)).map(|c| (c[1].to_owned(), c[2].to_owned())).collect())
}

fn profiles() -> Vec<PathBuf> {
    let dirs = ["Library/Developer/Xcode/UserData/Provisioning Profiles", "Library/MobileDevice/Provisioning Profiles"];
    let all = dirs.iter().flat_map(|d| files(&home().join(d)));
    all.filter(|p| p.extension().is_some_and(|e| e == "mobileprovision")).collect()
}

fn decode_profile(path: &Path) -> Option<plist::Dictionary> {
    let said = Command::new("security").args(["cms", "-D", "-i"]).arg(path).output().ok().filter(|o| o.status.success())?;
    plist::Value::from_reader(std::io::Cursor::new(said.stdout)).ok()?.into_dictionary()
}

/// The apps on the iPhone, but not a runner of an earlier run: that one may be replaced; a real app must never be.
fn installed_app_ids(udid: &str) -> HashSet<String> {
    let said = devicectl(&["device", "info", "apps", "--device", udid]).unwrap_or_default();
    let apps = said["result"]["apps"].as_array().into_iter().flatten();
    let real = apps.filter(|a| !text(&a["name"]).ends_with("-Runner"));
    real.filter_map(|a| a["bundleIdentifier"].as_str().map(str::to_owned)).collect()
}

pub(crate) fn taken(bundle_id: &str, installed: &HashSet<String>) -> bool {
    installed.iter().any(|app| bundle_id.strip_prefix(app.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')))
}

/// The runner's bundle id under a profile's `application-identifier` without its team.
pub(crate) fn runner_id(suffix: &str) -> String {
    match suffix.strip_suffix('*') {
        Some(prefix) => format!("{prefix}{RUNNER_ID}"),
        None => suffix.to_owned(),
    }
}

fn pick_signing(udid: &str) -> Result<Signing> {
    let identities = signing_identities()?;
    let installed = installed_app_ids(udid);
    let own = variable("FAST_DEVICE_PROFILE");
    let now = SystemTime::now();
    let mut best: Option<((bool, isize, SystemTime), Signing)> = None;
    for path in profiles() {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if own.as_ref().is_some_and(|o| *o != stem && Path::new(o) != path) {
            continue;
        }
        let Some(profile) = decode_profile(&path) else { continue };
        let entitlements = profile.get("Entitlements").and_then(plist::Value::as_dictionary).cloned().unwrap_or_default();
        let expiry = profile.get("ExpirationDate").and_then(plist::Value::as_date).map(SystemTime::from);
        if expiry.is_some_and(|e| e < now) {
            continue;
        }
        let devices = profile.get("ProvisionedDevices").and_then(plist::Value::as_array);
        let lists = devices.is_some_and(|l| l.iter().any(|d| d.as_string() == Some(udid)));
        let develops = entitlements.get("get-task-allow").and_then(plist::Value::as_boolean) == Some(true);
        if !lists || !develops {
            continue;
        }
        let certificates = profile.get("DeveloperCertificates").and_then(plist::Value::as_array).into_iter().flatten();
        let identity = certificates.filter_map(plist::Value::as_data).map(sha1).find(|h| identities.contains_key(h));
        let Some(identity) = identity else { continue };
        let app_id = entitlements.get("application-identifier").and_then(plist::Value::as_string).unwrap_or_default().to_owned();
        let (team, suffix) = app_id.split_once('.').unwrap_or((&app_id, ""));
        let bundle_id = runner_id(suffix);
        if taken(&bundle_id, &installed) && own.is_none() {
            continue;
        }
        // A wildcard profile first, then the fewest capabilities, then the longest-lived.
        let rank = (suffix.ends_with('*'), -(entitlements.len() as isize), expiry.unwrap_or(SystemTime::UNIX_EPOCH));
        if best.as_ref().is_some_and(|(b, _)| rank <= *b) {
            continue;
        }
        let field = |k: &str| profile.get(k).and_then(plist::Value::as_string).unwrap_or("None").to_owned();
        let signing = Signing { profile: path.clone(), uuid: field("UUID"), name: field("Name"), identity, team: team.to_owned(), bundle_id, entitlements };
        best = Some((rank, signing));
    }
    best.map(|(_, s)| s).ok_or_else(|| {
        format!(
            "no usable development profile for device {udid}: it must list the device, match a valid keychain \
             identity, and not reuse the bundle id of an app installed on the iPhone; \
             sign in to Xcode (Settings > Accounts) and run the app on this iPhone once, or set FAST_DEVICE_PROFILE"
        )
    })
}

// MARK: - Runner build

fn runner_fingerprint(source: &Path, developer_dir: &str, uuid: &str) -> Result<String> {
    let mut sources = below(source);
    sources.retain(|p| p.is_file() && p.extension().is_some_and(|e| e == "swift" || e == "yml"));
    sources.sort();
    let mut digest = proc::Sha256::new();
    for path in sources {
        digest.update(&std::fs::read(&path).map_err(|e| failed(&path, e))?);
    }
    digest.update(developer_dir.as_bytes());
    digest.update(uuid.as_bytes());
    Ok(digest.hex()[..16].to_owned())
}

/// The build's own xctestrun; `run-` and `amp-runner-` files are copies of it for one run.
fn base_xctestrun(products: &Path) -> Result<PathBuf> {
    let found = files(products).into_iter().find(|p| {
        let name = file_name(p);
        name.ends_with(".xctestrun") && !name.starts_with("run-") && !name.starts_with("amp-runner-")
    });
    found.ok_or(failed(products, "no xctestrun; pass --rebuild-runner"))
}

fn build_runner(developer_dir: &str, signing: &Signing, rebuild: bool) -> Result<PathBuf> {
    let source = runner_source()?;
    let work = cache_root().join(runner_fingerprint(&source, developer_dir, &signing.uuid)?);
    let products = work.join("dd/Build/Products");
    let marker = work.join("signed");
    if marker.exists() && !rebuild {
        return base_xctestrun(&products);
    }
    std::fs::create_dir_all(&work).map_err(|e| failed(&work, e))?;
    for item in ["project.yml", "UITests"] {
        let (from, to) = (source.join(item), work.join(item));
        if to.is_dir() {
            std::fs::remove_dir_all(&to).map_err(|e| failed(&to, e))?;
        }
        let copied = if from.is_dir() { crate::cli::copy(&from, &to) } else { std::fs::copy(&from, &to).map(|_| ()) };
        copied.map_err(|e| failed(&from, e))?;
    }
    if !which("xcodegen") {
        return Err("xcodegen missing: brew install xcodegen".into());
    }
    run(Command::new("xcodegen").args(["generate", "--quiet"]).current_dir(&work))?;
    let build = output(
        Command::new("xcodebuild")
            .args(["build-for-testing", "-project", "FastDeviceRunner.xcodeproj", "-scheme", "FastDevice", "-destination", "generic/platform=iOS"])
            .arg("-derivedDataPath")
            .arg(work.join("dd"))
            .arg("CODE_SIGNING_ALLOWED=NO")
            .env("DEVELOPER_DIR", developer_dir)
            .current_dir(&work),
    )?;
    if !build.ok {
        let errors: Vec<&str> = super::splitlines(&build.stdout).into_iter().filter(|l| l.contains("error:")).take(5).collect();
        return Err(format!("runner build failed: {}", errors.join(" | ")));
    }
    sign_runner(&products, signing)?;
    let when = crate::simulator::now("+%Y-%m-%dT%H:%M:%S");
    std::fs::write(&marker, when).map_err(|e| failed(&marker, e))?;
    base_xctestrun(&products)
}

fn sign_runner(products: &Path, signing: &Signing) -> Result<()> {
    let builds = files(products).into_iter().filter(|d| file_name(d).ends_with("-iphoneos"));
    let app = builds.flat_map(|d| files(&d)).find(|a| file_name(a).ends_with("-Runner.app"));
    let app = app.ok_or(failed(products, "the build has no runner app"))?;
    let sign = || {
        let mut command = Command::new("codesign");
        command.args(["-f", "-s", &signing.identity]);
        command
    };
    run(Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", &format!("Set CFBundleIdentifier {}", signing.bundle_id)])
        .arg(app.join("Info.plist")))?;
    std::fs::copy(&signing.profile, app.join("embedded.mobileprovision")).map_err(|e| failed(&signing.profile, e))?;
    let mut entitlements = signing.entitlements.clone();
    entitlements.insert("application-identifier".into(), format!("{}.{}", signing.team, signing.bundle_id).into());
    let path = products.join("runner.entitlements");
    plist::Value::from(entitlements).to_file_xml(&path).map_err(|e| failed(&path, e))?;
    let mut nested = below(&app);
    nested.retain(|p| p.extension().is_some_and(|e| e == "framework" || e == "dylib") && !p.to_string_lossy().contains(".dSYM"));
    // The innermost first.
    nested.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for part in nested {
        run(sign().arg(part))?;
    }
    for bundle in files(&app.join("PlugIns")).iter().filter(|b| b.extension().is_some_and(|e| e == "xctest")) {
        run(sign().arg(bundle))?;
    }
    run(sign().arg("--entitlements").arg(&path).arg(&app))?;
    replace(&base_xctestrun(products)?, "TestHostBundleIdentifier", &signing.bundle_id)
}

/// Sets a string of the test target in an xctestrun.
fn replace(xctestrun: &Path, key: &str, value: &str) -> Result<()> {
    let key = format!("{TEST_TARGET}.{key}");
    run(Command::new("plutil").args(["-replace", &key, "-string", value]).arg(xctestrun)).map(|_| ())
}

// MARK: - Flow

/// A flow's setup.preferences as launch arguments: the argument domain overrides UserDefaults for this launch only
/// and is never written to disk, so seeded state cannot outlive the run on the device.
pub(crate) fn preference_arguments(preferences: &Map<String, Value>) -> Result<Vec<String>> {
    let mut arguments = Vec::new();
    for (key, value) in preferences {
        // Typed plist fragments: a bare `YES` arrives as a String and `object(forKey:) as? Bool` misses it.
        let encoded = match value {
            Value::Bool(on) => if *on { "<true/>" } else { "<false/>" }.into(),
            Value::Number(n) if n.is_f64() => format!("<real>{}</real>", super::py_float(n.as_f64().unwrap_or(0.0))),
            Value::Number(n) => format!("<integer>{n}</integer>"),
            Value::String(_) => value.to_string(),
            Value::Object(o) if o.len() == 1 && o.contains_key("$json_data") => {
                let hex: String = o["$json_data"].to_string().bytes().map(|b| format!("{b:02x}")).collect();
                format!("<{hex}>")
            }
            _ => return Err(format!("unsupported preference type for '{key}'")),
        };
        arguments.extend([format!("-{key}"), encoded]);
    }
    Ok(arguments)
}

pub(crate) fn prepare_flow(spec: &Value, appearance: Option<&str>, content_size: Option<&str>) -> Result<Value> {
    let mut setup = spec.get("setup").and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(appearance) = appearance.filter(|a| !a.is_empty()) {
        setup.insert("appearance".into(), json!(appearance));
    }
    let content_size = match content_size.filter(|c| !c.is_empty()) {
        Some(size) => Some(size.to_owned()),
        None => setup.remove("content_size").filter(proc::truthy).map(|v| text(&v)),
    };
    let preferences = setup.remove("preferences").and_then(|p| p.as_object().cloned()).unwrap_or_default();
    let mut arguments = preference_arguments(&preferences)?;
    if let Some(size) = content_size {
        let Some((_, short)) = CONTENT_SIZES.iter().find(|(s, _)| *s == size) else {
            let all = super::repr_list(CONTENT_SIZES.iter().map(|(s, _)| *s));
            return Err(format!("unknown content size '{size}'; use one of {all}"));
        };
        // A device has no simctl; UIKit reads the category from the argument domain instead.
        arguments.extend(["-UIPreferredContentSizeCategoryName".into(), format!("UICTContentSizeCategory{short}")]);
    }
    arguments.extend(setup.get("launch_arguments").and_then(Value::as_array).into_iter().flatten().map(text));
    setup.insert("launch_arguments".into(), json!(arguments));
    let mut prepared = spec.as_object().cloned().unwrap_or_default();
    prepared.insert("setup".into(), Value::Object(setup));
    Ok(Value::Object(prepared))
}

/// Same tags as the Simulator engine, so that fastUIReport's rows line up across both.
pub(crate) fn variant_name(name: &str, appearance: Option<&str>, content_size: Option<&str>) -> String {
    let mut name = name.to_owned();
    if let Some(appearance) = appearance.filter(|a| !a.is_empty()) {
        name += &format!("@{appearance}");
    }
    if let Some(size) = content_size.filter(|c| !c.is_empty())
        && let Some((_, short)) = CONTENT_SIZES.iter().find(|(s, _)| *s == size)
    {
        let tag = short.replace("Accessibility", "").to_lowercase();
        name += &format!("@{}{tag}", if size.starts_with("accessibility-") { "ax-" } else { "" });
    }
    name
}

fn install_app(udid: &str, app: &str) -> Result<()> {
    run(Command::new("xcrun").args(["devicectl", "device", "install", "app", "--device", udid, app])).map(|_| ())
}

/// `general_0_<UUID>.png` was attached as `general`.
pub(crate) fn attachment_name(suggested: &str) -> String {
    let stem = |s: &str| Path::new(s).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let re = Regex::new(r"_\d+_[0-9A-F-]{36}$").expect("a regex");
    stem(&re.replace(&stem(suggested), ""))
}

fn export_attachments(bundle: &Path, to: &Path, developer_dir: &str) -> Result<()> {
    std::fs::create_dir_all(to).map_err(|e| failed(to, e))?;
    for developer in [Some(developer_dir), None] {
        let mut command = Command::new("xcrun");
        command.args(["xcresulttool", "export", "attachments", "--path"]).arg(bundle).arg("--output-path").arg(to);
        if let Some(dir) = developer {
            command.env("DEVELOPER_DIR", dir);
        }
        if output(&mut command)?.ok {
            break;
        }
    }
    let manifest_path = to.join("manifest.json");
    if !manifest_path.exists() {
        return Ok(());
    }
    let manifest = crate::cli::read_json(&manifest_path)?;
    let attachments = manifest.as_array().into_iter().flatten().flat_map(|t| t["attachments"].as_array().into_iter().flatten());
    for attachment in attachments {
        let field = |k: &str| attachment[k].as_str().unwrap_or_default();
        let (file, name) = (field("exportedFileName"), attachment_name(field("suggestedHumanReadableName")));
        let name = match Path::new(file).extension() {
            Some(e) => format!("{name}.{}", e.to_string_lossy()),
            None => name,
        };
        let source = to.join(file);
        if source.exists() {
            std::fs::rename(&source, to.join(&name)).map_err(|e| failed(&source, e))?;
        }
    }
    Ok(())
}

// MARK: - Server

fn server_state_path(udid: &str) -> PathBuf {
    cache_root().join(format!("server-{udid}.json"))
}

fn tunnel_address(udid: &str) -> Result<String> {
    let devices = listed()?;
    let own = devices.iter().filter(|d| d["hardwareProperties"]["udid"] == udid);
    let address = own.filter_map(|d| d["connectionProperties"]["tunnelIPAddress"].as_str()).find(|a| !a.is_empty());
    address.map(str::to_owned).ok_or("no CoreDevice tunnel address; unlock the iPhone and keep it connected".into())
}

/// One JSON line to the serving runner, and its one-line answer.
fn request(udid: &str, payload: &Value, timeout: f64) -> Result<Value> {
    let state_path = server_state_path(udid);
    if !state_path.exists() {
        return Err("server not running".into());
    }
    let state = crate::cli::read_json(&state_path)?;
    let address = text(&state["address"]);
    let port = state["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(0);
    let wait = proc::span(timeout).max(Duration::from_millis(1));
    let targets = (address.as_str(), port).to_socket_addrs().map_err(|e| format!("{address}: {e}"))?;
    let mut last = format!("{address}: no address");
    let mut connection = None;
    for target in targets {
        match TcpStream::connect_timeout(&target, wait) {
            Ok(stream) => {
                connection = Some(stream);
                break;
            }
            Err(e) => last = e.to_string(),
        }
    }
    let mut connection = connection.ok_or(last)?;
    connection.set_read_timeout(Some(wait)).map_err(|e| e.to_string())?;
    connection.set_write_timeout(Some(wait)).map_err(|e| e.to_string())?;
    connection.write_all((proc::py_json(payload) + "\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut answer = Vec::new();
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let read = connection.read(&mut chunk).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        answer.extend_from_slice(&chunk[..read]);
        if chunk[read - 1] == b'\n' {
            break;
        }
    }
    if answer.is_empty() {
        return Err("server closed the connection without a reply".into());
    }
    crate::pyjson::loads(&String::from_utf8_lossy(&answer))
}

fn server_alive(udid: &str) -> bool {
    request(udid, &json!({"op": "ping"}), 3.0).is_ok_and(|a| a.get("pong") == Some(&Value::Bool(true)))
}

fn start_server(device: &Device, rebuild: bool) -> Result<()> {
    let udid = &device.udid;
    if server_alive(udid) {
        return Ok(());
    }
    if output(Command::new("pgrep").args(["-f", &serve_name(udid)]))?.ok {
        return Err(format!(
            "{} is busy: another runner holds it (maybe another agent). Reuse it, or \
             `fast-ios-device-test amplitude device stop` only if it is yours",
            device.name
        ));
    }
    let developer_dir = developer_dir_for(&device.os)?;
    let xctestrun = build_runner(&developer_dir, &pick_signing(udid)?, rebuild)?;
    let serve_xctestrun = with_name(&xctestrun, &serve_name(udid));
    std::fs::copy(&xctestrun, &serve_xctestrun).map_err(|e| failed(&xctestrun, e))?;
    let idle = std::env::var("AMP_DEVICE_IDLE").unwrap_or_else(|_| "1800".into());
    for (key, value) in [("FAST_PORT", server_port().to_string()), ("FAST_IDLE", idle)] {
        replace(&serve_xctestrun, &format!("TestingEnvironmentVariables.{key}"), &value)?;
    }
    let log = cache_root().join(format!("server-{udid}.log"));
    let log_file = File::create(&log).map_err(|e| failed(&log, e))?;
    let errors = log_file.try_clone().map_err(|e| failed(&log, e))?;
    let mut command = Command::new("xcodebuild");
    command
        .args(["test-without-building", "-xctestrun"])
        .arg(&serve_xctestrun)
        .args(["-destination", &format!("id={udid}"), &format!("-only-testing:{TEST_TARGET}/FlowRunner/testServe")])
        .args(["-test-timeouts-enabled", "NO"])
        .env("DEVELOPER_DIR", &developer_dir)
        .stdin(Stdio::null())
        .stdout(log_file)
        .stderr(errors);
    super::new_session(&mut command);
    let mut process = command.spawn().map_err(|e| format!("xcodebuild: {e}"))?;
    let state = json!({"pid": process.id(), "address": tunnel_address(udid)?, "port": server_port(), "log": log.to_string_lossy()});
    let state_path = server_state_path(udid);
    std::fs::write(&state_path, proc::py_json(&state)).map_err(|e| failed(&state_path, e))?;
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if process.try_wait().is_ok_and(|s| s.is_some()) {
            let said = super::read_ignoring(&log).unwrap_or_default();
            let lines = super::splitlines(said.trim());
            let _ = std::fs::remove_file(&state_path);
            return Err(format!("runner exited before serving: {}", lines[lines.len().saturating_sub(6)..].join(" | ")));
        }
        if server_alive(udid) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(format!("runner did not answer on port {} within 120s; log {}", server_port(), log.display()))
}

fn stop_server(udid: &str) {
    let state_path = server_state_path(udid);
    if !state_path.exists() {
        return;
    }
    let _ = request(udid, &json!({"op": "stop"}), 5.0);
    let _ = std::fs::remove_file(&state_path);
    std::thread::sleep(Duration::from_secs(1));
    kill_runners(udid);
}

/// Every serving xcodebuild for this device, also one whose state file was lost or overwritten by a later `serve`,
/// so that the iPhone is really free afterwards.
fn kill_runners(udid: &str) {
    let _ = Command::new("pkill").args(["-f", &serve_name(udid)]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn save_screenshots(response: &mut Value, artifacts: &Path) -> Result<Vec<String>> {
    let shots = response.as_object_mut().and_then(|r| r.remove("screenshots")).unwrap_or_default();
    let mut saved = Vec::new();
    for shot in shots.as_array().into_iter().flatten() {
        let path = artifacts.join(format!("{}.png", text(&shot["name"])));
        let png = base64::engine::general_purpose::STANDARD.decode(shot["png"].as_str().unwrap_or_default());
        let png = png.map_err(|e| format!("a screenshot came broken: {e}"))?;
        std::fs::write(&path, png).map_err(|e| failed(&path, e))?;
        saved.push(path.to_string_lossy().into_owned());
    }
    Ok(saved)
}

// MARK: - Console capture

/// Launches the app from the Mac with its stdout bridged to console.log; the runner then only attaches
/// (`setup.launch = false`), because an app XCUITest launches has no reachable stdout.
fn start_console(udid: &str, prepared: &mut Value, artifacts: &Path) -> Result<Child> {
    let bundle_id = text(&prepared["app"]["bundle_id"]);
    let arguments: Vec<String> = prepared["setup"]["launch_arguments"].as_array().into_iter().flatten().map(text).collect();
    let (out, err) = (artifacts.join("console.log"), artifacts.join("console.err"));
    let mut command = Command::new("xcrun");
    command
        .args(["devicectl", "device", "process", "launch", "--console", "--terminate-existing", "--device", udid, "--", &bundle_id])
        .args(&arguments)
        // Redirected stdout is block-buffered; NSUnbufferedIO flushes every line.
        .env("DEVICECTL_CHILD_NSUnbufferedIO", "YES")
        .stdin(Stdio::null())
        .stdout(File::create(&out).map_err(|e| failed(&out, e))?)
        .stderr(File::create(&err).map_err(|e| failed(&err, e))?);
    super::new_session(&mut command);
    let mut process = command.spawn().map_err(|e| format!("xcrun: {e}"))?;
    prepared["setup"]["launch"] = json!(false);
    std::thread::sleep(Duration::from_secs(3));
    if process.try_wait().is_ok_and(|s| s.is_some()) {
        let said = super::read_ignoring(&err).unwrap_or_default();
        let tail: String = said.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(format!("devicectl console launch exited: {tail}"));
    }
    Ok(process)
}

fn stop_console(mut process: Child) {
    std::thread::sleep(Duration::from_secs(1));
    if process.try_wait().is_ok_and(|s| s.is_none()) {
        super::signal(&process, super::SIGTERM);
        proc::finish(&mut process, 10.0);
    }
}

// MARK: - Main

pub fn main(args: &[String]) -> Result<i32> {
    match args.first().map(String::as_str) {
        Some(name @ ("serve" | "stop" | "status" | "do")) => run_command(name, &args[1..]),
        _ => run_flow(args),
    }
}

fn run_flow(args: &[String]) -> Result<i32> {
    let sizes: Vec<&str> = CONTENT_SIZES.iter().map(|(s, _)| *s).collect();
    let parser = Parser::new(HELP)
        .word("flow", true)
        .value("--device")
        .value("--install")
        .flag("--rebuild-runner")
        .flag("--serve")
        .choice("--appearance", &["light", "dark"], false)
        .choice("--content-size", &sizes, false)
        .value("--artifacts-root")
        .flag("--json");
    let o = match parser.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    let started = Instant::now();
    let flow_path = crate::options::resolved(Path::new(&o.words[0]));
    let spec = crate::cli::read_json(&flow_path)?;
    if !crate::cli::version_one(&spec) {
        return Err("flow version must be 1".into());
    }
    let empty = json!({});
    let app = spec.get("app").unwrap_or(&empty);
    let setup = spec.get("setup").unwrap_or(&empty);
    let given = |key: &str| o.get(key).filter(|v| !v.is_empty()).map(str::to_owned);
    let from_setup = |key: &str| setup.get(key).filter(|v| proc::truthy(v)).map(text);
    let appearance = given("--appearance").or_else(|| from_setup("appearance"));
    let content_size = given("--content-size").or_else(|| from_setup("content_size"));
    let stem = flow_path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let flow_name = spec.get("name").filter(|n| proc::truthy(n)).map_or(stem, text);
    let name = variant_name(&flow_name, o.get("--appearance"), o.get("--content-size"));
    let wanted = given("--device").or_else(|| app.get("device").filter(|d| proc::truthy(d)).map(text));
    let device = resolve_device(wanted.as_deref())?;
    if !device.connected {
        return Err(format!("{} is not plugged in by cable; connect it with a cable and unlock it", device.name));
    }
    if let Some(install) = given("--install").or_else(|| app.get("install_path").filter(|p| proc::truthy(p)).map(text)) {
        install_app(&device.udid, &super::expanded(&install).to_string_lossy())?;
    }
    if o.has("--serve") {
        start_server(&device, o.has("--rebuild-runner"))?;
    }

    let project_root = match app.get("project_root") {
        Some(root) => super::expanded(&text(root)),
        None => flow_path.parent().unwrap_or(Path::new("/")).to_owned(),
    };
    let root_given = o.get("--artifacts-root").map(str::to_owned).or_else(|| variable("AMP_DEVICE_ROOT"));
    let root = crate::options::resolved(&root_given.map_or_else(|| project_root.join("build/fast-device"), |r| super::expanded(&r)));
    let short: String = device.udid.chars().take(8).collect();
    let artifacts = root.join(&name).join(format!("{}-{short}", crate::simulator::now("+%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&artifacts).map_err(|e| failed(&artifacts, e))?;
    let mut prepared = prepare_flow(&spec, appearance.as_deref(), content_size.as_deref())?;
    let console = if setup.get("capture_console").is_some_and(proc::truthy) {
        Some(start_console(&device.udid, &mut prepared, &artifacts)?)
    } else {
        None
    };

    let (mode, report) = if server_alive(&device.udid) {
        let mut budget = 60.0;
        for action in spec.get("actions").and_then(Value::as_array).into_iter().flatten() {
            let number = |k: &str, d: f64| action.get(k).map_or(Ok(d), proc::float);
            budget += number("timeout", 6.0)? + number("seconds", 0.0)?;
        }
        let mut report = request(&device.udid, &json!({"op": "flow", "flow": prepared}), budget)?;
        let shots = save_screenshots(&mut report, &artifacts)?;
        if let Some(map) = report.as_object_mut() {
            map.insert("screenshots".into(), json!(shots));
        }
        ("server", report)
    } else {
        ("one-shot", run_one_shot(&device, &prepared, &artifacts, o.has("--rebuild-runner"))?)
    };
    if let Some(console) = console {
        stop_console(console);
    }

    let mut report = match report {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    let total = proc::rounded(started.elapsed().as_secs_f64(), 1);
    for (key, value) in [
        ("task", json!(name)),
        ("device", json!(device.name)),
        ("udid", json!(device.udid)),
        ("ios", json!(device.os)),
        ("mode", json!(mode)),
        ("total_seconds", json!(total)),
        ("artifacts", json!(artifacts.to_string_lossy())),
    ] {
        report.insert(key.into(), value);
    }
    if let Some(expect) = spec.get("expect").filter(|e| proc::truthy(e)) {
        report.insert("expect".into(), expect.clone());
    }
    let report = Value::Object(report);
    let metrics = artifacts.join("metrics.json");
    std::fs::write(&metrics, proc::indented(&report, &[], 2) + "\n").map_err(|e| failed(&metrics, e))?;
    let passed = report["status"] == "pass";
    if o.has("--json") {
        println!("{}", proc::indented(&report, &[], 2));
    } else if passed {
        let dumps = report["results"].as_array().into_iter().flatten().rev().find(|r| r.get("labels").is_some());
        let suffix = dumps.map_or(String::new(), |d| format!(" labels={}", proc::dumps(&d["labels"])));
        println!(
            "PASS task={name} device={} mode={mode} total={}s{suffix} artifacts={}",
            device.name,
            super::py_float(total),
            artifacts.display()
        );
    } else {
        let field = |k: &str| report.get(k).map_or("None".into(), text);
        eprintln!(
            "FAIL task={name} device={} mode={mode} step={} error={} artifacts={}",
            device.name,
            field("step"),
            field("error"),
            artifacts.display()
        );
    }
    Ok(if passed { 0 } else { 1 })
}

fn run_one_shot(device: &Device, prepared: &Value, artifacts: &Path, rebuild: bool) -> Result<Value> {
    let developer_dir = developer_dir_for(&device.os)?;
    let signing = pick_signing(&device.udid)?;
    let xctestrun = build_runner(&developer_dir, &signing, rebuild)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(proc::py_json(prepared));
    // Stays beside the cached products: an xctestrun resolves __TESTROOT__ from its own folder.
    let run_xctestrun = with_name(&xctestrun, &format!("run-{}.xctestrun", std::process::id()));
    std::fs::copy(&xctestrun, &run_xctestrun).map_err(|e| failed(&xctestrun, e))?;
    replace(&run_xctestrun, "TestingEnvironmentVariables.FAST_FLOW", &encoded)?;
    let result_bundle = artifacts.join("result.xcresult");
    let test = output(
        Command::new("xcodebuild")
            .args(["test-without-building", "-xctestrun"])
            .arg(&run_xctestrun)
            .args(["-destination", &format!("id={}", device.udid), &format!("-only-testing:{TEST_TARGET}/FlowRunner/testFlow")])
            .arg("-resultBundlePath")
            .arg(&result_bundle)
            .env("DEVELOPER_DIR", &developer_dir),
    )?;
    let _ = std::fs::remove_file(&run_xctestrun);
    let said = test.stdout.clone() + &test.stderr;
    let log = artifacts.join("xcodebuild.log");
    std::fs::write(&log, &said).map_err(|e| failed(&log, e))?;
    export_attachments(&result_bundle, artifacts, &developer_dir)?;
    let result_file = files(artifacts).into_iter().find(|p| file_name(p).starts_with("zz_result."));
    let mut report = match result_file {
        Some(file) => crate::cli::read_json(&file)?,
        None => {
            let errors: Vec<&str> =
                super::splitlines(&said).into_iter().filter(|l| l.to_lowercase().contains("error")).map(str::trim).take(4).collect();
            let error = if errors.is_empty() { "runner produced no result".to_owned() } else { errors.join(" | ") };
            json!({"status": "fail", "step": "runner", "error": error})
        }
    };
    if let Some(map) = report.as_object_mut() {
        map.insert("signing".into(), json!(format!("{} ({})", signing.name, signing.bundle_id)));
    }
    Ok(report)
}

fn run_command(name: &str, args: &[String]) -> Result<i32> {
    let help = match name {
        "serve" => include_str!("help/device-serve.txt"),
        "stop" => include_str!("help/device-stop.txt"),
        "status" => include_str!("help/device-status.txt"),
        _ => include_str!("help/device-do.txt"),
    };
    let mut parser = Parser::new(help).value("--device").flag("--rebuild-runner");
    if name == "do" {
        parser = parser.word("action", true).value("--app").value("--out");
    }
    let o = match parser.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    let device = resolve_device(o.get("--device"))?;
    let udid = device.udid.clone();
    match name {
        "serve" => {
            start_server(&device, o.has("--rebuild-runner"))?;
            let state = crate::cli::read_json(&server_state_path(&udid))?;
            println!("SERVING device={} address=[{}]:{} log={}", device.name, text(&state["address"]), text(&state["port"]), text(&state["log"]));
        }
        "stop" => {
            stop_server(&udid);
            println!("STOPPED device={}", device.name);
        }
        "status" => println!("{} device={}", if server_alive(&udid) { "SERVING" } else { "IDLE" }, device.name),
        _ => {
            start_server(&device, o.has("--rebuild-runner"))?;
            let mut action = crate::pyjson::loads(&o.words[0])?;
            if let Some(app) = o.get("--app") {
                action.as_object_mut().ok_or("the action must be a JSON object")?.insert("app".into(), json!(app));
            }
            let number = |k: &str, d: f64| action.get(k).map_or(Ok(d), proc::float);
            let timeout = 30.0 + number("timeout", 6.0)? + number("seconds", 0.0)?;
            let mut response = request(&udid, &json!({"op": "action", "action": action}), timeout)?;
            let out = o.get("--out").map_or_else(|| std::env::current_dir().unwrap_or_default(), PathBuf::from);
            std::fs::create_dir_all(&out).map_err(|e| failed(&out, e))?;
            let shots = save_screenshots(&mut response, &out)?;
            let status = if response.get("status").is_some_and(|s| s == "pass") { "PASS" } else { "FAIL" };
            let error = response.get("error").filter(|e| proc::truthy(e)).map_or(String::new(), |e| format!(" error={}", text(e)));
            let shot = shots.first().map_or(String::new(), |s| format!(" screenshot={s}"));
            let labels = proc::dumps(response.get("labels").unwrap_or(&json!([])));
            println!("{status} {}{error}{shot} labels={labels}", action.get("type").map_or("None".into(), text));
            return Ok(if status == "PASS" { 0 } else { 1 });
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(udid: &str, name: &str, transport: &str) -> Value {
        json!({"hardwareProperties": {"udid": udid, "reality": "physical", "platform": "iOS"},
            "connectionProperties": {"tunnelState": "connected", "transportType": transport},
            "deviceProperties": {"name": name, "osVersionNumber": "26.6"}})
    }

    #[test]
    fn only_a_cabled_iphone_is_picked() {
        let (w, u) = (device("W", "Phone W", "localNetwork"), device("U", "Phone U", "wired"));
        let simulator = json!({"hardwareProperties": {"udid": "S", "reality": "virtual", "platform": "iOS"}});
        let all = physical(&[w.clone(), u.clone(), simulator]);
        assert_eq!(pick(None, all.clone()).unwrap().udid, "U");
        assert_eq!(pick(Some("Phone W"), all.clone()).unwrap_err(), "Phone W is not plugged in by cable; connect it with a cable and unlock it");
        assert_eq!(pick(Some("X"), all).unwrap_err(), "device 'X' not found; known: ['Phone W', 'Phone U']");
        assert_eq!(pick(None, physical(&[w])).unwrap_err(), "no iPhone is plugged in by cable; connect one and unlock it");
        let two = physical(&[u.clone(), device("V", "Phone V", "wired")]);
        assert_eq!(pick(None, two).unwrap_err(), "pass --device: 2 cabled iPhones ['Phone U (U, iOS 26.6)', 'Phone V (V, iOS 26.6)']");
    }

    #[test]
    fn a_flow_becomes_launch_arguments() {
        let spec = json!({"version": 1, "setup": {"preferences": {"a": true, "b": 3, "c": 0.5, "d": "é", "e": {"$json_data": [1]}},
            "content_size": "large", "launch_arguments": ["-x", 1]}});
        let prepared = prepare_flow(&spec, Some("dark"), Some("accessibility-large")).unwrap();
        let setup = &prepared["setup"];
        assert_eq!(setup["appearance"], "dark");
        assert_eq!(setup["content_size"], "large", "kept when a size was given, as before");
        assert_eq!(setup["launch_arguments"], json!(["-a", "<true/>", "-b", "<integer>3</integer>", "-c", "<real>0.5</real>", "-d", "\"é\"",
            "-e", "<5b315d>", "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityL", "-x", "1"]));
        assert!(setup.get("preferences").is_none());
        assert!(prepare_flow(&json!({"setup": {"content_size": "huge"}}), None, None).unwrap_err().starts_with("unknown content size 'huge'; use one of ['extra-small', "));
        assert!(preference_arguments(json!({"k": null}).as_object().unwrap()).unwrap_err().contains("unsupported preference type for 'k'"));
    }

    #[test]
    fn names_ids_and_attachments() {
        assert_eq!(variant_name("home", Some("dark"), Some("accessibility-extra-large")), "home@dark@ax-xl");
        assert_eq!(variant_name("home", None, Some("extra-small")), "home@xs");
        let installed = HashSet::from(["com.example.app".to_owned()]);
        assert!(taken("com.example.app.x", &installed) && !taken("com.example.apple", &installed));
        assert_eq!((runner_id("*"), runner_id("com.x.*"), runner_id("com.x.y")), (RUNNER_ID.into(), format!("com.x.{RUNNER_ID}"), "com.x.y".into()));
        assert_eq!(attachment_name("zz_result.json_1_0F8FAD5B-D9CB-469F-A165-70867728950E.txt"), "zz_result");
        assert_eq!(sha1(b"abc"), "A9993E364706816ABA3E25717850C26C9CD0D89D");
        assert_eq!((major("26.2"), major("")), (26, 0));
    }

    #[test]
    fn the_runner_s_sources_ship_beside_the_program() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../amplitude-tracking-test/device-runner");
        let fingerprint = runner_fingerprint(&source, "/Xcode", "UUID").unwrap();
        assert_eq!(fingerprint.len(), 16);
        assert_ne!(fingerprint, runner_fingerprint(&source, "/Xcode", "OTHER").unwrap());
    }
}
