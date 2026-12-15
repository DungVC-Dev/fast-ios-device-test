//! `amplitude run`: a compact JSON flow on the iOS Simulator, driven with AXe and `simctl`. With
//! `setup.capture_console` the app's stdout (its tracking log lines) lands in the run folder as console.log.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::LazyLock;
use std::time::Instant;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::Result;
use crate::options::Parser;
use crate::simulator::proc::{self, Options, Output};

const HELP: &str = include_str!("help/run.txt");

const BUILD_SUFFIXES: [&str; 26] = [
    ".c", ".cc", ".cpp", ".entitlements", ".gif", ".h", ".jpeg", ".jpg", ".json", ".m", ".mm", ".mp3", ".mp4", ".otf",
    ".pbxproj", ".pdf", ".plist", ".png", ".strings", ".swift", ".ttf", ".wav", ".xcconfig", ".xcprivacy",
    ".xcstrings", ".xib",
];
// AXe links SimulatorKit from the selected Xcode; Xcode 27 betas break that lookup, which surfaces as these strings.
const AXE_XCODE_MARKERS: [&str; 4] = ["simulatorkit", "privateframeworks", "developer dir", "xcode-select"];
const AXE_XCODE_HINT: &str = "AXe could not load the simulator frameworks of the selected Xcode (known issue on Xcode 27 \
betas); rerun with DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer (Xcode 26)";
const DESCRIBE_UI_ATTEMPTS: u32 = 3;
const AXE_MAX_POST_DELAY: f64 = 10.0;
const APPEARANCES: [(&str, &str); 2] = [("light", "light"), ("dark", "dark")];
/// simctl's value, and the short tag in the task name of a matrix variant.
const CONTENT_SIZES: [(&str, &str); 12] = [
    ("extra-small", "xs"),
    ("small", "s"),
    ("medium", "m"),
    ("large", "l"),
    ("extra-large", "xl"),
    ("extra-extra-large", "xxl"),
    ("extra-extra-extra-large", "xxxl"),
    ("accessibility-medium", "ax-m"),
    ("accessibility-large", "ax-l"),
    ("accessibility-extra-large", "ax-xl"),
    ("accessibility-extra-extra-large", "ax-xxl"),
    ("accessibility-extra-extra-extra-large", "ax-xxxl"),
];

static NOISE_LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\d:.,%\s]*$").expect("a regex"));
static SCROLL_BAR_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(Vertical|Horizontal) scroll bar, \d+ pages?$").expect("a regex"));

fn settings(key: &str) -> &'static [(&'static str, &'static str)] {
    if key == "appearance" { &APPEARANCES } else { &CONTENT_SIZES }
}

fn known(key: &str, value: &str) -> bool {
    settings(key).iter().any(|(v, _)| *v == value)
}

// MARK: - Small things

fn get<'a>(map: &'a Value, key: &str) -> Option<&'a Value> {
    map.get(key).filter(|v| !v.is_null())
}

fn required<'a>(map: &'a Value, key: &str, context: &str) -> Result<&'a Value> {
    map.get(key).ok_or(format!("missing '{key}' in {context}"))
}

fn number(map: &Value, key: &str, default: f64) -> Result<f64> {
    get(map, key).map_or(Ok(default), proc::float)
}

fn text(v: &Value) -> String {
    super::py_str(v)
}

fn failed(path: &Path, e: impl std::fmt::Display) -> String {
    crate::cli::failed(path, e)
}

/// `Path(value).expanduser()` from `base`, resolved.
fn resolved_path(value: &str, base: &Path) -> PathBuf {
    let path = super::expanded(value);
    crate::options::resolved(&if path.is_absolute() { path } else { base.join(path) })
}

fn command(args: &[String]) -> Result<Output> {
    proc::checked(args, Options::default())
}

fn words(args: &[&str]) -> Vec<String> {
    proc::words(args)
}

fn axe_executable() -> String {
    let dir = crate::simulator::variable("FAST_IOS_AXE_DIR")
        .map_or_else(|| crate::cli::home().join(".local/share/axe"), |d| super::expanded(&d));
    let own = dir.join("axe");
    let runnable = std::fs::metadata(&own).is_ok_and(|m| {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    });
    if runnable { own.to_string_lossy().into_owned() } else { "axe".into() }
}

fn axe(udid: &str, args: &[String]) -> Result<Output> {
    let mut arguments = vec![axe_executable()];
    arguments.extend(args.iter().cloned());
    arguments.extend(["--udid".into(), udid.into()]);
    let output = proc::run_with(&arguments, Options::default())?;
    if output.code == 0 {
        return Ok(output);
    }
    let mut message = output.failure(&arguments);
    if AXE_XCODE_MARKERS.iter().any(|m| format!("{}\n{}", output.err, output.out).to_lowercase().contains(m)) {
        message += &format!(" — {AXE_XCODE_HINT}");
    }
    Err(message)
}

// MARK: - Nodes

/// Every object of the tree, parents first, each with its children.
fn flatten(value: &Value, into: &mut Vec<Value>) {
    match value {
        Value::Object(map) => {
            into.push(value.clone());
            map.values().for_each(|child| flatten(child, into));
        }
        Value::Array(list) => list.iter().for_each(|child| flatten(child, into)),
        _ => {}
    }
}

/// What is on screen. AXe occasionally fails once right after launch while the accessibility server is still
/// coming up; one failed poll must not fail the whole flow.
fn hierarchy(udid: &str) -> Result<Vec<Value>> {
    let mut last = String::new();
    for attempt in 0..DESCRIBE_UI_ATTEMPTS {
        let read = axe(udid, &words(&["describe-ui"])).and_then(|o| crate::pyjson::loads(&o.out));
        match read {
            Ok(tree) => {
                let mut nodes = Vec::new();
                flatten(&tree, &mut nodes);
                return Ok(nodes);
            }
            Err(e) if e.starts_with("interrupted by") => return Err(e),
            Err(e) => last = e,
        }
        proc::sleep(0.4 * f64::from(attempt + 1))?;
    }
    Err(format!("describe-ui failed {DESCRIBE_UI_ATTEMPTS} times: {last}"))
}

fn edge(node: &Value, key: &str, default: f64) -> f64 {
    node.get("frame").filter(|f| f.is_object()).and_then(|f| f.get(key)).and_then(|v| proc::float(v).ok()).unwrap_or(default)
}

fn sort_nodes<'a>(nodes: impl IntoIterator<Item = &'a Value>, keys: &[String]) -> Vec<&'a Value> {
    let mut nodes: Vec<&Value> = nodes.into_iter().collect();
    let place = |n: &Value| keys.iter().map(|k| edge(n, k, 0.0)).collect::<Vec<_>>();
    nodes.sort_by(|a, b| place(a).partial_cmp(&place(b)).unwrap_or(std::cmp::Ordering::Equal));
    nodes
}

fn yx() -> Vec<String> {
    vec!["y".into(), "x".into()]
}

/// Screen order (top-left first), without the clock, battery and widget digits that otherwise crowd out the labels
/// a flow author needs.
fn visible_labels(nodes: &[Value], limit: usize) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for node in sort_nodes(nodes, &yx()) {
        let label = node.get("AXLabel").filter(|v| proc::truthy(v)).map(text).unwrap_or_default().trim().to_owned();
        if !label.is_empty() && !labels.contains(&label) && !NOISE_LABEL.is_match(&label) && !SCROLL_BAR_LABEL.is_match(&label) {
            labels.push(label);
        }
    }
    labels.truncate(limit);
    labels
}

fn node_type(node: &Value) -> Option<&Value> {
    node.get("type").filter(|v| proc::truthy(v)).or_else(|| node.get("AXRole"))
}

fn is_button(node: &Value) -> bool {
    node_type(node).is_some_and(|t| t == "Button")
}

fn matches(node: &Value, selector: &Value) -> bool {
    if let Some(label) = get(selector, "label")
        && node.get("AXLabel") != Some(label)
    {
        return false;
    }
    if selector.get("label_is_empty").is_some_and(proc::truthy) && node.get("AXLabel").is_some_and(proc::truthy) {
        return false;
    }
    if let Some(expected) = get(selector, "element_type")
        && node_type(node).filter(|t| !t.is_null()) != Some(expected)
    {
        return false;
    }
    let limits = selector.get("frame").filter(|f| f.is_object());
    for (name, default) in [("x", -1.0), ("y", -1.0), ("width", 0.0), ("height", 0.0)] {
        let actual = edge(node, name, default);
        let limit = |side: &str| limits.and_then(|l| get(l, &format!("{side}_{name}"))).and_then(|v| proc::float(v).ok());
        if limit("min").is_some_and(|m| actual < m) || limit("max").is_some_and(|m| actual > m) {
            return false;
        }
    }
    true
}

fn frame_center(node: &Value) -> Result<(f64, f64)> {
    let frame = node.get("frame").filter(|f| f.is_object());
    let n = |k: &str| frame.and_then(|f| f.get(k)).and_then(|v| proc::float(v).ok());
    match (n("x"), n("y"), n("width"), n("height")) {
        (Some(x), Some(y), Some(w), Some(h)) => Ok((x + w / 2.0, y + h / 2.0)),
        _ => Err("selected node has no tappable frame".into()),
    }
}

// MARK: - Waits and taps

struct Sim<'a> {
    udid: &'a str,
    prompts: Vec<Value>,
}

impl Sim<'_> {
    fn tap_point(&self, x: f64, y: f64, post_delay: f64) -> Result<()> {
        let capped = post_delay.min(AXE_MAX_POST_DELAY);
        let remainder = (post_delay - capped).max(0.0);
        let args = ["tap".into(), "-x".into(), format!("{x:.2}"), "-y".into(), format!("{y:.2}"), "--post-delay".into(), super::py_float(capped)];
        axe(self.udid, &args)?;
        if remainder > 0.0 {
            proc::sleep(remainder)?;
        }
        Ok(())
    }

    fn wait_nodes(&self, predicate: &dyn Fn(&[Value]) -> bool, timeout: f64) -> Result<Vec<Value>> {
        let deadline = Instant::now() + proc::span(timeout);
        let mut nodes = Vec::new();
        while Instant::now() < deadline {
            nodes = hierarchy(self.udid)?;
            let prompt = nodes.iter().find(|n| self.prompts.iter().any(|p| n.get("AXLabel") == Some(p)) && is_button(n));
            if let Some(prompt) = prompt {
                let (x, y) = frame_center(prompt)?;
                self.tap_point(x, y, 0.08)?;
                continue;
            }
            if predicate(&nodes) {
                return Ok(nodes);
            }
            proc::sleep(0.12)?;
        }
        Err(format!("timed out waiting for UI selector; visible labels: [{}]", visible_labels(&nodes, 25).join(", ")))
    }

    fn wait_selector(&self, selector: &Value, timeout: f64) -> Result<Vec<Value>> {
        self.wait_nodes(&|nodes| nodes.iter().any(|n| matches(n, selector)), timeout)
    }

    /// Succeeds as soon as nothing matches the selector; fails if it is still there at the deadline.
    fn wait_absent(&self, selector: &Value, timeout: f64) -> Result<()> {
        self.wait_nodes(&|nodes| !nodes.iter().any(|n| matches(n, selector)), timeout).map(|_| ()).map_err(|e| {
            if e.starts_with("interrupted by") {
                return e;
            }
            let labels = e.rsplit("visible labels:").next().unwrap_or_default().trim().to_owned();
            let label = selector.get("label").map_or("None".into(), text);
            format!("'{label}' is still on screen after {}s; visible labels: {labels}", proc::short(timeout))
        })
    }

    /// Fails the moment the selector appears during the whole window; proves that a gate held.
    fn assert_absent(&self, selector: &Value, seconds: f64) -> Result<()> {
        let deadline = Instant::now() + proc::span(seconds);
        loop {
            let nodes = self.wait_nodes(&|_| true, seconds)?;
            if nodes.iter().any(|n| matches(n, selector)) {
                let label = selector.get("label").map_or("None".into(), text);
                let labels = visible_labels(&nodes, 25).join(", ");
                return Err(format!("'{label}' appeared while asserting absence; visible labels: [{labels}]"));
            }
            if Instant::now() >= deadline {
                return Ok(());
            }
            proc::sleep(0.3)?;
        }
    }

    fn screenshot(&self, path: &Path) -> Result<()> {
        let suffix = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let kind = match suffix.as_str() {
            "" => "png",
            "jpg" => "jpeg",
            other => other,
        };
        command(&["xcrun".into(), "simctl".into(), "io".into(), self.udid.into(), "screenshot".into(), format!("--type={kind}"), path.to_string_lossy().into_owned()])
            .map(|_| ())
    }
}

// MARK: - UI settings

/// The Simulator settings of a run: the command line's win over `setup`'s.
fn ui_variant(setup: &Value, appearance: Option<&str>, content_size: Option<&str>) -> Result<Vec<(String, String)>> {
    let mut variant = Vec::new();
    for (key, given) in [("appearance", appearance), ("content_size", content_size)] {
        let value = match given.filter(|v| !v.is_empty()) {
            Some(v) => v.to_owned(),
            None => match setup.get(key).filter(|v| proc::truthy(v)) {
                Some(v) => text(v),
                None => continue,
            },
        };
        if !known(key, &value) {
            let all: Vec<&str> = settings(key).iter().map(|(v, _)| *v).collect();
            return Err(format!("unsupported {key} '{value}'; use one of {}", all.join(", ")));
        }
        variant.push((key.to_owned(), value));
    }
    Ok(variant)
}

fn variant_name(name: &str, variant: &[(String, String)]) -> String {
    let mut name = name.to_owned();
    for (key, value) in variant {
        if let Some((_, tag)) = settings(key).iter().find(|(v, _)| v == value) {
            name += &format!("@{tag}");
        }
    }
    name
}

/// Sets the variant, keeping each replaced value in `previous` before it changes, so that a failure halfway still
/// restores what was already switched.
fn apply_ui_settings(udid: &str, variant: &[(String, String)], previous: &mut Vec<(String, String)>) -> Result<()> {
    for (key, value) in variant {
        let current = command(&words(&["xcrun", "simctl", "ui", udid, key]))?.out.trim().to_owned();
        if current == *value {
            continue;
        }
        if known(key, &current) {
            previous.retain(|(k, _)| k != key);
            previous.push((key.clone(), current));
        }
        command(&words(&["xcrun", "simctl", "ui", udid, key, value]))?;
    }
    Ok(())
}

fn restore_ui_settings(udid: &str, previous: &[(String, String)]) {
    for (key, value) in previous {
        let _ = proc::run(&["xcrun", "simctl", "ui", udid, key, value]);
    }
}

// MARK: - Recording

/// Records the Simulator's screen with `simctl io recordVideo` for one run.
struct Recorder {
    udid: String,
    path: PathBuf,
    child: Option<Child>,
    started: Option<Instant>,
}

impl Recorder {
    fn elapsed(&self) -> f64 {
        self.started.map_or(0.0, |s| s.elapsed().as_secs_f64())
    }

    fn start(&mut self) -> Result<()> {
        // A recorder left behind by an aborted run keeps the device locked and makes the next start write a 0-byte
        // file.
        let _ = proc::run(&["pkill", "-INT", "-f", &format!("simctl io {} recordVideo", self.udid)]);
        let _ = std::fs::remove_file(&self.path);
        self.started = Some(Instant::now());
        let args = words(&["xcrun", "simctl", "io", &self.udid, "recordVideo", "--codec", "hevc", "--force", &self.path.to_string_lossy()]);
        self.child = Some(proc::start(&args).ok_or("[Errno 2] No such file or directory: 'xcrun'")?);
        proc::sleep(1.5)
    }

    fn stop(&mut self) -> Result<()> {
        let Some(mut child) = self.child.take() else { return Ok(()) };
        proc::sleep(1.0)?;
        super::signal(&child, super::SIGINT);
        proc::finish(&mut child, 30.0);
        let partial = format!("{}.sb-", self.path.file_name().unwrap_or_default().to_string_lossy());
        for _ in 0..20 {
            let dir = self.path.parent().unwrap_or(Path::new("."));
            let parts = std::fs::read_dir(dir).into_iter().flatten().flatten();
            let writing = parts.into_iter().any(|e| e.file_name().to_string_lossy().starts_with(&partial));
            if self.path.exists() && !writing {
                break;
            }
            proc::sleep(1.0)?;
        }
        Ok(())
    }
}

// MARK: - Build

fn build_input_files(app: &Value, base: &Path) -> Vec<PathBuf> {
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for raw in app.get("build_inputs").and_then(Value::as_array).into_iter().flatten() {
        let root = resolved_path(&text(raw), base);
        if !root.exists() {
            continue;
        }
        let wanted = |name: &str| {
            let suffix = Path::new(name).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
            suffix.is_some_and(|s| BUILD_SUFFIXES.contains(&s.as_str()))
        };
        let paths = if root.is_file() { vec![root.clone()] } else { super::rglob(&root, &wanted) };
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if path.is_file() && wanted(&name) {
                files.insert(path.to_string_lossy().into_owned(), path);
            }
        }
    }
    files.into_values().collect()
}

/// The simulator's UDID is left out: one simulator .app serves every booted simulator, and keying on it forced a
/// full rebuild whenever flows alternated between devices.
fn build_fingerprint(app: &Value, base: &Path) -> String {
    let mut settings = Map::new();
    for key in ["app_path", "bundle_id", "configuration", "project", "scheme"] {
        settings.insert(key.into(), app.get(key).cloned().unwrap_or(Value::Null));
    }
    let mut digest = proc::Sha256::new();
    digest.update(proc::py_json(&Value::Object(settings)).as_bytes());
    for path in build_input_files(app, base) {
        use std::os::unix::fs::MetadataExt;
        let Ok(stat) = std::fs::metadata(&path) else { continue };
        let mtime_ns = i128::from(stat.mtime()) * 1_000_000_000 + i128::from(stat.mtime_nsec());
        digest.update(path.to_string_lossy().as_bytes());
        digest.update(format!("\0{}\0{mtime_ns}\n", stat.size()).as_bytes());
    }
    digest.hex()
}

fn read_build_fingerprint(path: &Path) -> Option<String> {
    let payload: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    payload.get("fingerprint").and_then(Value::as_str).map(str::to_owned)
}

fn write_build_fingerprint(path: &Path, fingerprint: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(dir, e))?;
    }
    let payload = json!({"fingerprint": fingerprint, "updated_at": crate::simulator::now("+%Y-%m-%dT%H:%M:%S")});
    std::fs::write(path, proc::ascii(&proc::indented(&payload, &[], 2)) + "\n").map_err(|e| failed(path, e))
}

fn verify_app(path: &Path, bundle_id: &str) -> Result<()> {
    let info = path.join("Info.plist");
    if !info.exists() {
        return Err(format!("invalid app bundle: {}", path.display()));
    }
    let plist = plist::Value::from_file(&info).map_err(|e| failed(&info, e))?;
    let actual = plist.as_dictionary().and_then(|d| d.get("CFBundleIdentifier")).and_then(plist::Value::as_string);
    if actual != Some(bundle_id) {
        return Err(format!("bundle mismatch: expected {bundle_id}, found {}", actual.unwrap_or("None")));
    }
    Ok(())
}

/// Parallel flows share one DerivedData; only one xcodebuild may run in it.
fn build_lock(derived_data: &Path) -> Result<File> {
    std::fs::create_dir_all(derived_data).map_err(|e| failed(derived_data, e))?;
    let path = derived_data.join(".fastui-build.lock");
    let file = File::create(&path).map_err(|e| failed(&path, e))?;
    file.lock().map_err(|e| failed(&path, e))?;
    Ok(file)
}

fn prepare_app(app: &Value, base: &Path, udid: &str, reuse_app: bool) -> Result<(PathBuf, bool)> {
    // Installing into a shut-down simulator fails only after the build has spent a minute: boot it first.
    proc::checked(&words(&["xcrun", "simctl", "bootstatus", udid, "-b"]), Options { timeout: Some(120.0), ..Options::default() })?;
    let app_path = resolved_path(&text(required(app, "app_path", "app")?), base);
    let derived_data = resolved_path(&text(required(app, "derived_data", "app")?), base);
    let bundle_id = text(required(app, "bundle_id", "app")?);
    if reuse_app {
        verify_app(&app_path, &bundle_id)?;
        return Ok((app_path, false));
    }
    let _lock = build_lock(&derived_data)?;
    let state_path = derived_data.join(".fastui-build-state.json");
    let before = build_fingerprint(app, base);
    if app_path.exists() && read_build_fingerprint(&state_path).as_deref() == Some(before.as_str()) {
        verify_app(&app_path, &bundle_id)?;
        return Ok((app_path, false));
    }
    let project = resolved_path(&text(required(app, "project", "app")?), base);
    let flag = if project.extension().is_some_and(|e| e == "xcworkspace") { "-workspace" } else { "-project" };
    let mut build = words(&["xcodebuild", "build", flag, &project.to_string_lossy(), "-scheme"]);
    build.push(text(required(app, "scheme", "app")?));
    if let Some(configuration) = app.get("configuration").filter(|c| proc::truthy(c)) {
        build.extend(["-configuration".into(), text(configuration)]);
    }
    build.extend(words(&[
        "-destination",
        &format!("platform=iOS Simulator,id={udid}"),
        "-derivedDataPath",
        &derived_data.to_string_lossy(),
        "-skipPackagePluginValidation",
        "-disableAutomaticPackageResolution",
        "COMPILER_INDEX_STORE_ENABLE=NO",
        "ONLY_ACTIVE_ARCH=YES",
        "-quiet",
    ]));
    let timeout = number(app, "build_timeout", 300.0)?;
    let result = proc::run_with(&build, Options { timeout: Some(timeout), ..Options::default() })?;
    if result.code != 0 {
        let said = if result.err.is_empty() { &result.out } else { &result.err };
        let lines = super::splitlines(said.trim());
        return Err(format!("incremental build failed: {}", lines[lines.len().saturating_sub(8)..].join(" | ")));
    }
    verify_app(&app_path, &bundle_id)?;
    let after = build_fingerprint(app, base);
    if after == before {
        write_build_fingerprint(&state_path, &after)?;
    }
    Ok((app_path, true))
}

// MARK: - Preferences

fn write_preference(udid: &str, domain: &str, key: &str, value: &Value) -> Result<()> {
    let mut args = words(&["xcrun", "simctl", "spawn", udid, "defaults", "write", domain, key]);
    match value {
        Value::Bool(b) => args.extend(["-bool".into(), if *b { "true" } else { "false" }.into()]),
        Value::Number(n) if !n.is_f64() => args.extend(["-int".into(), n.to_string()]),
        Value::Number(n) => args.extend(["-float".into(), super::py_float(n.as_f64().unwrap_or(0.0))]),
        Value::String(s) => args.extend(["-string".into(), s.clone()]),
        Value::Object(o) if o.len() == 1 && o.contains_key("$json_data") => {
            let hex: String = o["$json_data"].to_string().bytes().map(|b| format!("{b:02x}")).collect();
            args.extend(["-data".into(), hex]);
        }
        _ => return Err(format!("unsupported preference type for '{key}'")),
    }
    command(&args).map(|_| ())
}

/// Seeded keys (e.g. isPremium to hide the paywall) live in the simulator's user domain and would otherwise stay
/// active for ordinary app runs after the test.
fn reset_preferences(udid: &str, bundle_id: &str, preferences: &Map<String, Value>, fresh_install: bool) {
    if preferences.is_empty() {
        return;
    }
    let _ = proc::run(&["xcrun", "simctl", "terminate", udid, bundle_id]);
    if fresh_install {
        let _ = proc::run(&["xcrun", "simctl", "spawn", udid, "defaults", "delete", bundle_id]);
        return;
    }
    for key in preferences.keys() {
        let _ = proc::run(&["xcrun", "simctl", "spawn", udid, "defaults", "delete", bundle_id, key]);
    }
}

// MARK: - Motion

/// The share of pixels in `region` (fractions of the screen) whose largest channel moved by `threshold` or more.
fn motion_ratio(first: &Path, second: &Path, region: &[f64], threshold: i64) -> Result<f64> {
    let open = |p: &Path| image::open(p).map(|i| i.to_rgb8()).map_err(|e| failed(p, e));
    let (a, b) = (open(first)?, open(second)?);
    if a.dimensions() != b.dimensions() {
        return Err("motion frames have different dimensions".into());
    }
    let (width, height) = (f64::from(a.width()), f64::from(a.height()));
    let at = |share: f64, size: f64| (size * share).round_ties_even() as i64;
    let (left, top, right, bottom) = (at(region[0], width), at(region[1], height), at(region[2], width), at(region[3], height));
    if right < left || bottom < top {
        return Err("motion region must be [left, top, right, bottom]".into());
    }
    let area = (right - left) * (bottom - top);
    if area == 0 {
        return Err("float division by zero".into());
    }
    let pixel = |image: &image::RgbImage, x: i64, y: i64| {
        let inside = x >= 0 && y >= 0 && x < i64::from(image.width()) && y < i64::from(image.height());
        if inside { image.get_pixel(x as u32, y as u32).0 } else { [0, 0, 0] }
    };
    let mut changed = 0i64;
    for y in top..bottom {
        for x in left..right {
            let (p, q) = (pixel(&a, x, y), pixel(&b, x, y));
            let peak = (0..3).map(|c| i64::from(p[c].abs_diff(q[c]))).max().unwrap_or(0);
            changed += i64::from(peak >= threshold);
        }
    }
    Ok(changed as f64 / area as f64)
}

// MARK: - Actions

fn execute_action(sim: &Sim, action: &Value, artifacts: &Path, index: usize) -> Result<Option<Map<String, Value>>> {
    let context = format!("action {index}");
    let kind = text(required(action, "type", &context)?);
    let timeout = number(action, "timeout", 6.0)?;
    let post_delay = number(action, "post_delay", 0.15)?;
    let default_name = format!("step-{index:02}");
    match kind.as_str() {
        "wait" => {
            sim.wait_selector(action, timeout)?;
        }
        "tap_label" => {
            let label = required(action, "label", &context)?;
            let element_type = action.get("element_type").cloned().unwrap_or(json!("Button"));
            let selector = json!({"label": label, "element_type": element_type});
            let nodes = if action.get("optional").is_some_and(proc::truthy) {
                hierarchy(sim.udid)?
            } else {
                // One poll finds the control (and dismisses a permission alert in the way); tapping its frame avoids a
                // second label lookup inside `axe tap --label`.
                sim.wait_selector(&selector, timeout)?
            };
            let candidates: Vec<&Value> = nodes.iter().filter(|n| matches(n, &selector)).collect();
            if let Some(first) = sort_nodes(candidates, &yx()).first() {
                let (x, y) = frame_center(first)?;
                sim.tap_point(x, y, post_delay)?;
            }
        }
        "wait_absent" => sim.wait_absent(action, timeout)?,
        "assert_absent" => sim.assert_absent(action, number(action, "seconds", 3.0)?)?,
        "dump" => {
            let nodes = sim.wait_nodes(&|_| true, timeout)?;
            let name = action.get("name").map_or(default_name, text);
            let path = artifacts.join(format!("{name}-ui.json"));
            let dumped = proc::ascii(&proc::indented(&Value::Array(nodes.clone()), &[], 2)) + "\n";
            std::fs::write(&path, dumped).map_err(|e| failed(&path, e))?;
            let mut result = Map::new();
            result.insert("path".into(), json!(path.to_string_lossy()));
            result.insert("labels".into(), json!(visible_labels(&nodes, 40)));
            return Ok(Some(result));
        }
        "pause" => proc::sleep(number(action, "seconds", 1.0)?)?,
        "tap_point" => {
            let coordinate = |k: &str| action.get(k).ok_or(format!("'{k}'")).and_then(proc::float);
            sim.tap_point(coordinate("x")?, coordinate("y")?, post_delay)?;
        }
        "swipe" => {
            let (start, end) = (required(action, "from", &context)?, required(action, "to", &context)?);
            let at = |point: &Value, i: usize| point.get(i).map(text).ok_or(format!("{context}: a point is [x, y]"));
            let duration = action.get("duration").map_or("0.3".into(), text);
            let args = vec![
                "swipe".into(), "--start-x".into(), at(start, 0)?, "--start-y".into(), at(start, 1)?,
                "--end-x".into(), at(end, 0)?, "--end-y".into(), at(end, 1)?,
                "--duration".into(), duration, "--post-delay".into(), super::py_float(post_delay),
            ];
            axe(sim.udid, &args)?;
        }
        "tap_first" => {
            let nodes = sim.wait_selector(action, timeout)?;
            let keys: Vec<String> = match action.get("sort").and_then(Value::as_array) {
                Some(keys) => keys.iter().map(text).collect(),
                None => yx(),
            };
            let candidates = sort_nodes(nodes.iter().filter(|n| matches(n, action)), &keys);
            let first = candidates.first().ok_or(format!("no node matched tap_first at action {index}"))?;
            let (x, y) = frame_center(first)?;
            sim.tap_point(x, y, post_delay)?;
        }
        "tap_nearest" => tap_nearest(sim, action, &context, timeout, post_delay)?,
        "screenshot" => {
            let path = artifacts.join(action.get("name").map_or(format!("{default_name}.png"), text));
            sim.screenshot(&path)?;
            let mut result = Map::new();
            result.insert("path".into(), json!(path.to_string_lossy()));
            return Ok(Some(result));
        }
        "motion" => return motion(sim, action, artifacts).map(Some),
        other => return Err(format!("unsupported action type '{other}'")),
    }
    Ok(None)
}

fn tap_nearest(sim: &Sim, action: &Value, context: &str, timeout: f64, post_delay: f64) -> Result<()> {
    let target = required(action, "target", context)?;
    let anchor = required(action, "anchor", context)?;
    let axis = action.get("axis").map_or("y".into(), text);
    let resolve_and_tap = || -> Result<()> {
        let nodes = sim.wait_nodes(
            &|nodes| nodes.iter().any(|n| matches(n, target)) && nodes.iter().any(|n| matches(n, anchor)),
            timeout,
        )?;
        let targets: Vec<&Value> = nodes.iter().filter(|n| matches(n, target)).collect();
        let anchors: Vec<&Value> = nodes.iter().filter(|n| matches(n, anchor)).collect();
        if anchors.len() != 1 || targets.is_empty() {
            return Err(format!(
                "tap_nearest requires one anchor and at least one target; got {}/{}",
                anchors.len(),
                targets.len()
            ));
        }
        let along = |n: &Value| n.get("frame").and_then(|f| f.get(&axis)).ok_or(format!("'{axis}'")).and_then(proc::float);
        let anchor_value = along(anchors[0])?;
        let mut best: Option<(f64, &Value)> = None;
        for node in targets {
            let distance = (along(node)? - anchor_value).abs();
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, node));
            }
        }
        let (x, y) = frame_center(best.expect("a target").1)?;
        sim.tap_point(x, y, post_delay)
    };
    resolve_and_tap()?;
    let Some(success) = action.get("success").filter(|s| proc::truthy(s)) else { return Ok(()) };
    let dismiss: Vec<Value> = match action.get("dismiss") {
        Some(Value::Object(_)) => vec![action["dismiss"].clone()],
        Some(Value::Array(list)) => list.clone(),
        _ => Vec::new(),
    };
    let nodes = sim.wait_nodes(
        &|nodes| nodes.iter().any(|n| matches(n, success)) || dismiss.iter().any(|s| nodes.iter().any(|n| matches(n, s))),
        timeout,
    )?;
    if !nodes.iter().any(|n| matches(n, success)) {
        let dismissals: Vec<&Value> = dismiss.iter().flat_map(|s| nodes.iter().filter(move |n| matches(n, s))).collect();
        let first = sort_nodes(dismissals, &yx()).first().copied().ok_or("tap_nearest reached neither success nor dismiss selector")?;
        let (x, y) = frame_center(first)?;
        sim.tap_point(x, y, post_delay)?;
        resolve_and_tap()?;
        sim.wait_selector(success, timeout)?;
    }
    Ok(())
}

fn motion(sim: &Sim, action: &Value, artifacts: &Path) -> Result<Map<String, Value>> {
    let frame_count = number(action, "frames", 3.0)?.trunc() as i64;
    if frame_count < 2 {
        return Err("motion action needs at least two frames".into());
    }
    let region: Vec<f64> = match action.get("region") {
        Some(Value::Array(r)) => r.iter().map(proc::float).collect::<Result<_>>()?,
        Some(_) => return Err("motion region must be [left, top, right, bottom]".into()),
        None => vec![0.0, 0.0, 1.0, 1.0],
    };
    if region.len() != 4 {
        return Err("motion region must be [left, top, right, bottom]".into());
    }
    let name = action.get("name").map_or("motion".into(), text);
    let mut paths = Vec::new();
    for frame in 0..frame_count {
        let path = artifacts.join(format!("{name}-{}.png", frame + 1));
        sim.screenshot(&path)?;
        paths.push(path);
        if frame + 1 < frame_count {
            proc::sleep(number(action, "interval", 0.35)?)?;
        }
    }
    let pixel_threshold = number(action, "pixel_threshold", 12.0)?.trunc() as i64;
    let ratios: Vec<f64> =
        paths.windows(2).map(|pair| motion_ratio(&pair[0], &pair[1], &region, pixel_threshold)).collect::<Result<_>>()?;
    let measured = ratios.iter().copied().fold(f64::INFINITY, f64::min);
    let threshold = number(action, "ratio_threshold", 0.001)?;
    if measured < threshold {
        return Err(format!("motion {measured:.6} is below {threshold:.6}"));
    }
    let keep_frames = action.get("keep_frames").is_some_and(proc::truthy);
    if !keep_frames {
        paths.iter().for_each(|p| drop(std::fs::remove_file(p)));
    }
    let mut result = Map::new();
    result.insert("motion_ratio".into(), json!(proc::rounded(measured, 6)));
    result.insert("motion_ratios".into(), json!(ratios.iter().map(|r| proc::rounded(*r, 6)).collect::<Vec<_>>()));
    if keep_frames {
        result.insert("frames".into(), json!(paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>()));
    }
    Ok(result)
}

/// Visible text after a step, so that a reviewer checks the copy without OCR on the video frames.
fn step_labels(udid: &str, step: &str, at: f64, result: Option<&Map<String, Value>>) -> Value {
    let labels = match result.and_then(|r| r.get("labels")) {
        Some(labels) => labels.clone(),
        None => json!(hierarchy(udid).map(|n| visible_labels(&n, 40)).unwrap_or_default()),
    };
    json!({"step": step, "at": proc::rounded(at, 2), "labels": labels})
}

// MARK: - The run

struct Metrics {
    started: Instant,
    steps: Map<String, Value>,
}

impl Metrics {
    fn total(&self) -> f64 {
        proc::rounded(self.started.elapsed().as_secs_f64(), 3)
    }

    fn measure<T>(&mut self, name: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let started = Instant::now();
        let result = work();
        self.steps.insert(name.into(), json!(proc::rounded(started.elapsed().as_secs_f64(), 3)));
        result
    }
}

struct Run<'a> {
    spec: &'a Value,
    app: &'a Value,
    setup: &'a Value,
    base: PathBuf,
    name: String,
    udid: String,
    bundle_id: String,
    artifacts: PathBuf,
    console_dir: PathBuf,
    variant: Vec<(String, String)>,
    session: String,
    metrics: Metrics,
    results: Vec<Value>,
    built: bool,
    step: String,
    recorder: Option<Recorder>,
    video: Option<PathBuf>,
    labels: Vec<Value>,
    previous_ui: Vec<(String, String)>,
}

enum Done {
    Ready(PathBuf),
    Passed(Value),
}

impl Run<'_> {
    fn payload(&self, status: &str, failure: Option<&str>) -> Value {
        let mut p = Map::new();
        p.insert("status".into(), json!(status));
        p.insert("task".into(), json!(self.name));
        p.insert("simulator".into(), json!(self.udid));
        p.insert("session".into(), json!(self.session));
        if let Some(expect) = self.spec.get("expect").filter(|e| proc::truthy(e)) {
            p.insert("expect".into(), expect.clone());
        }
        if !self.variant.is_empty() {
            let variant: Map<String, Value> = self.variant.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
            p.insert("variant".into(), Value::Object(variant));
        }
        if let Some(error) = failure {
            p.insert("step".into(), json!(self.step));
            p.insert("error".into(), json!(error));
        }
        p.insert("built".into(), json!(self.built));
        p.insert("total_seconds".into(), json!(self.metrics.total()));
        p.insert("steps_seconds".into(), Value::Object(self.metrics.steps.clone()));
        p.insert("results".into(), json!(self.results));
        p.insert("artifacts".into(), json!(self.artifacts.to_string_lossy()));
        if self.recorder.is_some() {
            p.insert("step_labels".into(), json!(self.labels));
        }
        if let Some(video) = &self.video {
            p.insert("video".into(), json!(video.to_string_lossy()));
        }
        Value::Object(p)
    }

    fn write_metrics(&self, payload: &Value) -> Result<PathBuf> {
        let path = self.artifacts.join("metrics.json");
        std::fs::write(&path, proc::ascii(&proc::indented(payload, &[], 2)) + "\n").map_err(|e| failed(&path, e))?;
        Ok(path)
    }

    fn go(&mut self, reuse_app: bool, build_only: bool) -> Result<Done> {
        let (app, base, udid) = (self.app, self.base.clone(), self.udid.clone());
        let (app_path, built) = self.metrics.measure("prepare", || prepare_app(app, &base, &udid, reuse_app))?;
        self.built = built;
        if build_only {
            return Ok(Done::Ready(app_path));
        }
        let (bundle_id, setup) = (self.bundle_id.clone(), self.setup);
        if setup.get("fresh_install").is_none_or(proc::truthy) {
            self.step = "fresh_install".into();
            self.metrics.measure("fresh_install", || {
                let _ = proc::run(&["xcrun", "simctl", "uninstall", &udid, &bundle_id]);
                // `defaults write` lands in the simulator's user domain, which an uninstall leaves behind; without this
                // wipe one flow's state leaks into the next fresh install.
                let _ = proc::run(&["xcrun", "simctl", "spawn", &udid, "defaults", "delete", &bundle_id]);
                command(&words(&["xcrun", "simctl", "install", &udid, &app_path.to_string_lossy()])).map(|_| ())
            })?;
        }
        self.step = "state_and_launch".into();
        let started = Instant::now();
        let launched = self.launch();
        self.metrics.steps.insert("state_and_launch".into(), json!(proc::rounded(started.elapsed().as_secs_f64(), 3)));
        launched?;

        let sim = Sim { udid: &udid, prompts: setup.get("optional_permission_labels").and_then(Value::as_array).cloned().unwrap_or_default() };
        let actions = required(self.spec, "actions", "flow")?.as_array().cloned().unwrap_or_default();
        for (index, action) in actions.iter().enumerate().map(|(i, a)| (i + 1, a)) {
            let kind = action.get("type").map_or("unknown".into(), text);
            self.step = format!("{index:02}_{kind}");
            let step = self.step.clone();
            let artifacts = self.artifacts.clone();
            let result = self.metrics.measure(&step, || execute_action(&sim, action, &artifacts, index))?;
            if let Some(recorder) = &self.recorder {
                self.labels.push(step_labels(&udid, &step, recorder.elapsed(), result.as_ref()));
            }
            if let Some(result) = result {
                let mut row = Map::new();
                row.insert("step".into(), json!(index));
                row.extend(result);
                self.results.push(Value::Object(row));
            }
        }
        if let Some(recorder) = &mut self.recorder {
            recorder.stop()?;
            let task_dir = self.artifacts.parent().unwrap_or(Path::new(".")).to_owned();
            self.video = crate::media::publish_video(&task_dir, &recorder.path, true, &self.session);
        }
        let payload = self.payload("pass", None);
        self.write_metrics(&payload)?;
        Ok(Done::Passed(payload))
    }

    fn launch(&mut self) -> Result<()> {
        let (udid, bundle_id, setup) = (self.udid.clone(), self.bundle_id.clone(), self.setup);
        apply_ui_settings(&udid, &self.variant, &mut self.previous_ui)?;
        for (key, value) in setup.get("preferences").and_then(Value::as_object).into_iter().flatten() {
            write_preference(&udid, &bundle_id, key, value)?;
        }
        if let Some(recorder) = &mut self.recorder {
            recorder.start()?;
        }
        let mut launch = words(&["xcrun", "simctl", "launch"]);
        let capture = setup.get("capture_console").is_some_and(proc::truthy);
        if capture {
            // stdout carries the app's print/debugPrint lines (e.g. analytics logs). The simulator can only write
            // under the user's home, so it lands in a cache folder first and moves into the artifacts after the run.
            std::fs::create_dir_all(&self.console_dir).map_err(|e| failed(&self.console_dir, e))?;
            launch.push(format!("--stdout={}", self.console_dir.join("console.log").display()));
            launch.push(format!("--stderr={}", self.console_dir.join("console.err").display()));
        }
        launch.extend([udid, bundle_id]);
        launch.extend(setup.get("launch_arguments").and_then(Value::as_array).into_iter().flatten().map(text));
        // Redirected stdout is block-buffered (4 KB), so the last events of a run were lost; SIMCTL_CHILD_ passes
        // NSUnbufferedIO into the app to flush every line.
        let env = if capture { vec![("SIMCTL_CHILD_NSUnbufferedIO".to_owned(), "YES".to_owned())] } else { Vec::new() };
        proc::checked(&launch, Options { env, ..Options::default() }).map(|_| ())
    }

    /// What a failed run leaves: its video, a screenshot and the screen's nodes.
    fn failed(&mut self, error: &str) -> Result<Value> {
        let failed_at = self.recorder.as_ref().map_or(0.0, Recorder::elapsed);
        if let Some(recorder) = &mut self.recorder {
            let stopped = recorder.stop();
            let task_dir = self.artifacts.parent().unwrap_or(Path::new(".")).to_owned();
            self.video = stopped.ok().and_then(|_| crate::media::publish_video(&task_dir, &recorder.path, false, &self.session));
        }
        let sim = Sim { udid: &self.udid, prompts: Vec::new() };
        if sim.screenshot(&self.artifacts.join("failure.png")).is_ok()
            && let Ok(nodes) = hierarchy(&self.udid)
        {
            let path = self.artifacts.join("failure-ui.json");
            let written = std::fs::write(&path, proc::ascii(&proc::indented(&Value::Array(nodes.clone()), &[], 2)) + "\n");
            if written.is_ok() && self.recorder.as_ref().is_some_and(|r| r.started.is_some()) {
                let labels = visible_labels(&nodes, 40);
                self.labels.push(json!({"step": self.step, "at": proc::rounded(failed_at, 2), "labels": labels}));
            }
        }
        let payload = self.payload("fail", Some(error));
        self.write_metrics(&payload)?;
        Ok(payload)
    }

    /// The `finally`: the console moves into the run, the Simulator's settings and preferences go back.
    fn cleanup(&self, build_only: bool, keep_state: bool) {
        proc::undoing();
        for entry in std::fs::read_dir(&self.console_dir).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("console.") {
                let to = self.artifacts.join(&name);
                if std::fs::rename(entry.path(), &to).is_err() && std::fs::copy(entry.path(), &to).is_ok() {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        let _ = std::fs::remove_dir(&self.console_dir);
        restore_ui_settings(&self.udid, &self.previous_ui);
        if !build_only && !keep_state {
            let preferences = self.setup.get("preferences").and_then(Value::as_object).cloned().unwrap_or_default();
            let fresh = self.setup.get("fresh_install").is_none_or(proc::truthy);
            reset_preferences(&self.udid, &self.bundle_id, &preferences, fresh);
        }
    }
}

pub fn main(args: &[String]) -> Result<i32> {
    let sizes: Vec<&str> = CONTENT_SIZES.iter().map(|(v, _)| *v).collect();
    let parser = Parser::new(HELP)
        .word("flow", true)
        .flag("--reuse-app")
        .flag("--build-only")
        .flag("--record")
        .value("--artifacts-root")
        .value("--session")
        .flag("--keep-state")
        .choice("--appearance", &["dark", "light"], false)
        .choice("--content-size", &sizes, false)
        .flag("--json")
        .value("--artifacts");
    let o = match parser.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    proc::watch_signals();
    let flow_path = crate::options::resolved(Path::new(&o.words[0]));
    let spec = crate::cli::read_json(&flow_path).map_err(|e| format!("cannot read flow {}: {e}", flow_path.display()))?;
    if !crate::cli::version_one(&spec) {
        return Err("flow version must be 1".into());
    }
    let base = flow_path.parent().unwrap_or(Path::new("/")).to_owned();
    let app = required(&spec, "app", "flow")?;
    let empty = json!({});
    let setup = spec.get("setup").unwrap_or(&empty);
    let variant = ui_variant(setup, o.get("--appearance"), o.get("--content-size"))?;
    let name = variant_name(&text(required(&spec, "name", "flow")?), &variant);
    let udid = text(required(app, "simulator", "app")?);
    let bundle_id = text(required(app, "bundle_id", "app")?);
    let project_root = resolved_path(&app.get("project_root").map_or(".".into(), text), &base);
    let root_given = o.get("--artifacts-root").map(str::to_owned).or_else(|| crate::simulator::variable("FAST_UI_ROOT"));
    let artifacts_root = match root_given {
        Some(root) => crate::options::resolved(Path::new(&root)),
        None => project_root.join("build/fast-ui"),
    };
    let artifacts = match o.get("--artifacts") {
        Some(dir) => crate::options::resolved(Path::new(dir)),
        None => {
            let short: String = udid.chars().take(8).collect();
            let stamp = crate::simulator::now("+%Y%m%d-%H%M%S");
            artifacts_root.join(&name).join(format!("{stamp}-{short}-{}", std::process::id()))
        }
    };
    let keep_days = crate::simulator::variable("FAST_UI_KEEP_DAYS").and_then(|d| d.trim().parse().ok()).unwrap_or(3.0);
    crate::media::prune_artifacts(&artifacts_root, keep_days);
    std::fs::create_dir_all(&artifacts).map_err(|e| failed(&artifacts, e))?;
    let folder = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let console_dir = crate::cli::home()
        .join("Library/Caches/fast-ui-console")
        .join(format!("{}-{}", folder(artifacts.parent().unwrap_or(Path::new(""))), folder(&artifacts)));
    let session = o.get("--session").map(str::to_owned).or_else(|| std::env::var("FAST_UI_SESSION").ok()).unwrap_or_default();
    let recorder = o.has("--record").then(|| Recorder { udid: udid.clone(), path: artifacts.join("run.mp4"), child: None, started: None });
    let mut run = Run {
        spec: &spec,
        app,
        setup,
        base,
        name: name.clone(),
        udid,
        bundle_id,
        artifacts,
        console_dir,
        variant,
        session,
        metrics: Metrics { started: Instant::now(), steps: Map::new() },
        results: Vec::new(),
        built: false,
        step: "prepare".into(),
        recorder,
        video: None,
        labels: Vec::new(),
        previous_ui: Vec::new(),
    };
    let (build_only, keep_state, as_json) = (o.has("--build-only"), o.has("--keep-state"), o.has("--json"));
    let outcome = match run.go(o.has("--reuse-app"), build_only) {
        Ok(Done::Ready(app_path)) => {
            let build = if run.built { "yes" } else { "skip" };
            println!("READY task={name} build={build} app={} total={:.1}s", app_path.display(), run.metrics.total());
            Ok(0)
        }
        Ok(Done::Passed(payload)) => {
            let metrics = run.artifacts.join("metrics.json");
            if as_json {
                println!("{}", proc::ascii(&proc::indented(&payload, &[], 2)));
            } else {
                let mut suffix = String::new();
                if let Some(motion) = run.results.iter().rev().find_map(|r| r.get("motion_ratio")).and_then(Value::as_f64) {
                    suffix += &format!(" motion={motion:.6}");
                }
                if let Some(labels) = run.results.iter().rev().find_map(|r| r.get("labels")) {
                    suffix += &format!(" labels={}", proc::dumps(labels));
                }
                if let Some(video) = &run.video {
                    suffix += &format!(" video={}", video.display());
                }
                let build = if run.built { "yes" } else { "skip" };
                println!("PASS task={name} total={:.1}s build={build}{suffix} metrics={}", run.metrics.total(), metrics.display());
            }
            Ok(0)
        }
        Err(error) => match run.failed(&error) {
            Ok(payload) => {
                if as_json {
                    println!("{}", proc::ascii(&proc::indented(&payload, &[], 2)));
                } else {
                    let video = run.video.as_ref().map_or(String::new(), |v| format!(" video={}", v.display()));
                    eprintln!(
                        "FAIL task={name} step={} total={:.1}s error={error}{video} metrics={}",
                        run.step,
                        run.metrics.total(),
                        run.artifacts.join("metrics.json").display()
                    );
                }
                Ok(1)
            }
            Err(e) => Err(e),
        },
    };
    run.cleanup(build_only, keep_state);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(label: &str, kind: &str, x: f64, y: f64) -> Value {
        json!({"AXLabel": label, "type": kind, "frame": {"x": x, "y": y, "width": 10, "height": 10}})
    }

    #[test]
    fn selectors_and_labels_read_nodes_as_before() {
        let button = node("Continue", "Button", 5.0, 50.0);
        assert!(matches(&button, &json!({"label": "Continue", "element_type": "Button"})));
        assert!(!matches(&button, &json!({"label": "Continue", "element_type": "StaticText"})));
        assert!(!matches(&button, &json!({"label_is_empty": true})));
        assert!(matches(&button, &json!({"frame": {"min_y": 40, "max_x": 5}})));
        assert!(!matches(&button, &json!({"frame": {"min_y": 60}})));
        assert_eq!(frame_center(&button).unwrap(), (10.0, 55.0));
        let tree = json!([{"AXLabel": "9:41", "frame": {"x": 0, "y": 0}, "children": [node("B", "Button", 0.0, 20.0), node("A", "Button", 0.0, 10.0),
            node("Vertical scroll bar, 2 pages", "Other", 0.0, 1.0), node("A", "Button", 1.0, 30.0)]}]);
        let mut nodes = Vec::new();
        flatten(&tree, &mut nodes);
        assert_eq!(visible_labels(&nodes, 40), ["A", "B"]);
        assert_eq!(nodes.len(), 10, "every object, frames too, as Python's flatten");
    }

    #[test]
    fn variants_name_the_task() {
        let variant = ui_variant(&json!({"content_size": "accessibility-large"}), Some("dark"), None).unwrap();
        assert_eq!(variant_name("home", &variant), "home@dark@ax-l");
        assert_eq!(ui_variant(&json!({"appearance": "sepia"}), None, None).unwrap_err(), "unsupported appearance 'sepia'; use one of light, dark");
    }

    #[test]
    fn motion_counts_the_pixels_that_changed() {
        let dir = crate::options::Scratch::new(&std::env::temp_dir(), "amp-motion").unwrap();
        let (a, b) = (dir.0.join("a.png"), dir.0.join("b.png"));
        image::RgbImage::from_pixel(10, 10, image::Rgb([0, 0, 0])).save(&a).unwrap();
        let mut moved = image::RgbImage::from_pixel(10, 10, image::Rgb([0, 0, 0]));
        for x in 0..5 {
            moved.put_pixel(x, 0, image::Rgb([0, 200, 0]));
        }
        moved.put_pixel(9, 9, image::Rgb([5, 5, 5]));
        moved.save(&b).unwrap();
        assert_eq!(motion_ratio(&a, &b, &[0.0, 0.0, 1.0, 1.0], 12).unwrap(), 0.05);
        assert_eq!(motion_ratio(&a, &b, &[0.0, 0.0, 1.0, 0.5], 12).unwrap(), 0.1);
    }

    #[test]
    fn preferences_are_written_typed() {
        proc::tests::fake(|_| Ok(Output::default()));
        write_preference("S", "app", "k", &json!({"$json_data": [1, "é"]})).unwrap();
        write_preference("S", "app", "f", &json!(0.5)).unwrap();
        assert!(write_preference("S", "app", "n", &Value::Null).unwrap_err().contains("unsupported preference type for 'n'"));
        let calls = proc::tests::calls();
        assert_eq!(calls[0][8..], ["-data".to_owned(), "5b312c22c3a9225d".to_owned()]);
        assert_eq!(calls[1][8..], ["-float".to_owned(), "0.5".to_owned()]);
    }

    #[test]
    fn a_wait_dismisses_a_prompt_then_times_out_with_the_labels() {
        let mut reads = 0;
        proc::tests::fake(move |args| {
            if args.iter().any(|a| a == "describe-ui") {
                reads += 1;
                let screen = if reads == 1 { json!([node("Allow", "Button", 0.0, 0.0)]) } else { json!([node("Home", "StaticText", 0.0, 0.0)]) };
                return Ok(Output { out: screen.to_string(), ..Output::default() });
            }
            Ok(Output::default())
        });
        let sim = Sim { udid: "S", prompts: vec![json!("Allow")] };
        let found = sim.wait_selector(&json!({"label": "Home"}), 5.0).unwrap();
        assert_eq!(found.len(), 2);
        assert!(proc::tests::calls().iter().any(|c| c.contains(&"tap".to_owned())));
        let error = sim.wait_absent(&json!({"label": "Home"}), 0.05).unwrap_err();
        assert_eq!(error, "'Home' is still on screen after 0.05s; visible labels: [Home]");
    }
}
