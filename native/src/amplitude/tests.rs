//! The /testAmplitude tool as a whole: its commands on small inputs, its runner kept apart from fastDeviceTest's,
//! and no app-specific data in the public package.

use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::json;

use super::{device, key, matching, static_diff};
use crate::options::Scratch;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the repository").to_owned()
}

fn scratch(name: &str) -> Scratch {
    Scratch::new(&std::env::temp_dir(), name).unwrap()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

// MARK: - Runner isolation

/// fastDeviceTest runs a different runner build on the same iPhones; sharing a cache, port, process name or bundle
/// id made each tool rebuild, reuse or kill the other's runner.
#[test]
fn cache_port_and_process_name_differ_from_fast_device() {
    let own = include_str!("device.rs");
    assert_eq!(device::CACHE, "Library/Caches/amplitude-tracking-test/device");
    assert!(!own.contains(&["Library/Caches/", "fast-device-test"].concat()));
    let theirs = include_str!("../runner/server.rs");
    let port = Regex::new(r#"variable\("(\w+)"\)[^;\n]*unwrap_or\((\d+)\)"#).unwrap();
    let found = port.captures(theirs).expect("fastDeviceTest's port");
    assert_ne!((&found[1], &found[2]), (device::PORT_VARIABLE, device::DEFAULT_PORT.to_string().as_str()));
    // fastDeviceTest stops its runner with `pkill -f serve-<udid>.xctestrun`: a name that contains that would go too.
    assert_eq!(device::serve_name("U1"), "amp-runner-U1.xctestrun");
    assert!(!device::serve_name("U1").contains("serve-U1"));
}

#[test]
fn runner_bundle_id_differs() {
    let id = |path: PathBuf| {
        let text = std::fs::read_to_string(path).unwrap();
        Regex::new(r"PRODUCT_BUNDLE_IDENTIFIER: (\S+)").unwrap().captures(&text).unwrap()[1].to_owned()
    };
    assert_ne!(id(repo().join("amplitude-tracking-test/device-runner/project.yml")), id(repo().join("device-runner/project.yml")));
    let theirs = ["fastdevice", ".runner"].concat();
    assert!(!include_str!("device.rs").contains(&theirs));
    assert!(!device::runner_id("com.x.*").contains(&theirs));
}

// MARK: - Privacy

/// The package is public: no company, app, person or machine names, and no saved flows.
#[test]
fn no_private_names_in_the_tool_skill_command_or_code() {
    // In pieces, so that this file does not match itself.
    let names = [["astra", "ler"].concat(), ["car", "widgets"].concat(), ["car", " widgets"].concat(), ["car", "face"].concat(),
        ["car", "w_"].concat(), ["dungiosastra", "ler"].concat(), ["/Use", "rs/"].concat()];
    let private = Regex::new(&format!("(?i){}", names.map(|n| regex::escape(&n)).join("|"))).unwrap();
    let roots = ["amplitude-tracking-test", "skills/amplitude-tracking-test", "commands/testAmplitude.md", "native/src/amplitude"];
    let mut files = Vec::new();
    for root in roots.map(|r| repo().join(r)) {
        if root.is_file() {
            files.push(root);
        } else {
            files.extend(super::rglob(&root, &|_| true));
        }
    }
    assert!(files.len() > 5);
    let hits: Vec<String> = files
        .iter()
        .filter_map(|f| private.find(&String::from_utf8_lossy(&std::fs::read(f).unwrap())).map(|m| format!("{}: {}", f.display(), m.as_str())))
        .collect();
    assert_eq!(hits, Vec::<String>::new());
}

#[test]
fn no_flows_are_shipped() {
    assert!(!repo().join("amplitude-tracking-test/flows").exists());
}

// MARK: - key

fn run_key(key_value: &str, production: &str) -> (i32, String) {
    let dir = scratch("amp-key");
    let app = dir.0.join("App.app");
    std::fs::create_dir_all(&app).unwrap();
    let mut info = plist::Dictionary::new();
    info.insert("AMPLITUDE_API_KEY".into(), key_value.into());
    plist::Value::from(info).to_file_xml(app.join("Info.plist")).unwrap();
    write(&dir.0.join("Config-Prod.xcconfig"), &format!("AMPLITUDE_API_KEY = {production}\n"));
    key::check(&app.to_string_lossy(), &dir.0.to_string_lossy(), "AMPLITUDE_API_KEY").unwrap()
}

#[test]
fn production_key_is_refused_and_never_printed_whole() {
    let (code, said) = run_key("prodkey1234567890", "prodkey1234567890");
    assert_eq!(code, 2);
    assert_eq!(said, "KEY production prod…: refusing to test against production data\n");
    let (code, said) = run_key("stagingkey123456", "prodkey1234567890");
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("stagingkey123456"));
    let (code, said) = run_key("", "prodkey1234567890");
    assert_eq!((code, said.as_str()), (1, "KEY none: AMPLITUDE_API_KEY is empty in App.app; the SDK sends nothing\n"));
}

// MARK: - static and match

fn plan() -> serde_json::Value {
    json!([
        {"name": "Home Viewed", "kind": "client", "properties": ["access level"]},
        {"name": "Item Saved", "kind": "client", "properties": ["item id", "source"]},
        {"name": "Never Fired", "kind": "client", "properties": []},
        {"name": "Server Billed", "kind": "backend", "properties": []},
    ])
}

const SWIFT: &str = r#"
enum TrackingFlowData {
    case homeViewed(level: String), itemSaved(id: String)
    case debugOnly
    var eventName: String {
        switch self {
        case .homeViewed: return "Home Viewed"
        case .itemSaved: return "Item Saved"
        case .debugOnly: return "Debug Only"
        }
    }
    var parameters: [String: Any] {
        switch self {
        case let .homeViewed(level): return ["access level": level]
        case let .itemSaved(id): return ["item id": id, "screen": "home"]
        case .debugOnly: return [:]
        }
    }
}
"#;

fn root_with_plan(name: &str) -> Scratch {
    let dir = scratch(name);
    write(&dir.0.join("events.json"), &plan().to_string());
    dir
}

fn path(dir: &Scratch, name: &str) -> String {
    dir.0.join(name).to_string_lossy().into_owned()
}

#[test]
fn static_diff_finds_missing_keys_and_unplanned_events() {
    let dir = root_with_plan("amp-static");
    write(&dir.0.join("Sources/Tracking.swift"), SWIFT);
    let (code, said) = static_diff::run(&dir.0.join("events.json"), &dir.0.join("Sources"), &path(&dir, "static.json")).unwrap();
    assert_eq!(code, 0);
    assert!(said.contains("in_code=2"), "{said}");
    assert!(said.contains("MISSING  Never Fired"));
    assert!(said.contains("KEYS     Item Saved (Tracking.swift): plan-only ['source']; code-only ['screen']"));
    assert!(said.contains("UNPLANNED Debug Only"));
    // A backend event is never reported as missing from the app.
    assert!(!said.contains("Server Billed"));
    let report = std::fs::read_to_string(dir.0.join("static.json")).unwrap();
    assert!(report.starts_with("{\n \"events\": [\n  {\n   \"event\": \"Home Viewed\",\n   \"kind\": \"client\",\n   \"status\": \"in_code\""), "{report}");
}

fn run_match(events: &str, logs: &[PathBuf], expect: Option<&str>, out: &str) -> (i32, String) {
    matching::run(events, logs, expect, out).unwrap()
}

#[test]
fn match_reports_pass_fail_missing_and_duplicate() {
    let dir = root_with_plan("amp-match");
    write(
        &dir.0.join("runs/journey-1/console.log"),
        &[
            "noise line",
            r#"[TRACKING][Amplitude] event=Home Viewed params=["access level": "premium"]"#,
            r#"[TRACKING][Amplitude] event=Home Viewed params=["access level": "premium"]"#,
            r#"[TRACKING][Amplitude] event=Item Saved params=["item id": "42"]"#,
            "[TRACKING][Amplitude] event=Debug Only params=[]",
        ]
        .join("\n"),
    );
    let expect = json!([{"event": "Home Viewed", "params": {"access level": "premium"}, "once": true}, {"event": "Item Saved"}, {"event": "Never Fired"}]);
    write(&dir.0.join("expect.json"), &expect.to_string());
    let (code, said) = run_match(&path(&dir, "events.json"), &[dir.0.join("runs")], Some(&path(&dir, "expect.json")), &path(&dir, "report.md"));
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("DUPLICATE Home Viewed: fired 2x"));
    assert!(said.contains("FAIL      Item Saved: missing keys ['source']"));
    assert!(said.contains("MISSING   Never Fired: not fired"));
    assert!(said.contains("UNPLANNED Debug Only"));
    assert!(std::fs::read_to_string(dir.0.join("report.md")).unwrap().contains("| Home Viewed | DUPLICATE |"));
}

#[test]
fn match_without_tracking_lines_says_how_to_fix_it() {
    let dir = root_with_plan("amp-match-none");
    write(&dir.0.join("console.log"), "nothing here\n");
    let (code, said) = run_match(&path(&dir, "events.json"), &[dir.0.join("console.log")], None, &path(&dir, "r.md"));
    assert_eq!(code, 1);
    assert!(said.contains("--app-log") && said.contains("capture_console"));
}

/// A fastSimulatorTest run folder with --app-log: the lines are in app.log.
fn fast_runs(dir: &Scratch) -> PathBuf {
    let run = dir.0.join("build/fast-ui/home/20261117-100000-SIM-1");
    write(&run.join("metrics.json"), "{}");
    write(
        &run.join("app.log"),
        &([
            "AmpDemo[123:456] unrelated",
            r#"[TRACKING][Amplitude] event=Home Viewed params=["access level": "free", "count": 2, "new": true]"#,
            r#"[TRACKING][Amplitude] event=Item Saved params=["source": "home", "item id": "42"]"#,
        ]
        .join("\n")
            + "\n"),
    );
    dir.0.join("build/fast-ui")
}

#[test]
fn match_reads_the_app_log_of_a_fast_ui_run() {
    let dir = root_with_plan("amp-match-app-log");
    write(&dir.0.join("expect.json"), &json!([{"event": "Home Viewed", "params": {"access level": "free"}}, {"event": "Item Saved"}]).to_string());
    let (code, said) = run_match(&path(&dir, "events.json"), &[fast_runs(&dir)], Some(&path(&dir, "expect.json")), &path(&dir, "r.md"));
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("MATCH captured=2 distinct=2"));
    assert!(said.contains("PASS=1"));
    assert!(said.contains("FAIL      Home Viewed: unplanned keys ['count', 'new']"));
    assert!(std::fs::read_to_string(dir.0.join("r.md")).unwrap().contains("| Item Saved | PASS |"));
}

#[test]
fn a_wrong_expected_value_fails() {
    let dir = root_with_plan("amp-match-value");
    write(&dir.0.join("expect.json"), &json!([{"event": "Item Saved", "params": {"source": "settings"}}]).to_string());
    let (code, said) = run_match(&path(&dir, "events.json"), &[fast_runs(&dir)], Some(&path(&dir, "expect.json")), &path(&dir, "r.md"));
    assert_eq!(code, 1);
    assert!(said.contains("FAIL      Item Saved: source='home', want 'settings'"), "{said}");
    assert!(said.contains("EXTRA     Home Viewed: fired 1x"));
}

#[test]
fn list_mode_needs_no_plan() {
    let dir = scratch("amp-match-list");
    let (code, said) = run_match("-", &[fast_runs(&dir)], None, &path(&dir, "r.md"));
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("MATCH captured=2 distinct=2 plan=none"));
    assert!(said.contains("FIRED     Home Viewed x1"));
    let report = std::fs::read_to_string(dir.0.join("r.md")).unwrap();
    assert!(report.contains(r#"| Home Viewed | 1x | `{"access level": "free", "count": 2, "new": true}` |"#), "{report}");
}

#[test]
fn list_mode_refuses_expectations() {
    let dir = scratch("amp-match-refuse");
    write(&dir.0.join("expect.json"), "[]");
    let (code, said) = run_match("-", &[fast_runs(&dir)], Some(&path(&dir, "expect.json")), &path(&dir, "r.md"));
    assert_eq!(code, 2);
    assert!(said.contains("--expect needs a plan"));
}

#[test]
fn a_missing_run_folder_is_named() {
    let dir = scratch("amp-match-gone");
    let (code, said) = run_match("-", &[dir.0.join("gone")], None, &path(&dir, "r.md"));
    assert_eq!(code, 2);
    assert!(said.contains("no such run folder or log"));
    assert!(!dir.0.join("r.md").exists());
}

// MARK: - Arguments

#[test]
fn every_command_answers_help() {
    let help = vec!["--help".to_owned()];
    for command in ["plan", "static", "key", "match", "run", "device"] {
        let args: Vec<String> = [vec![command.to_owned()], help.clone()].concat();
        assert_eq!(super::main(&args), Ok(0), "{command}");
    }
    for command in ["serve", "stop", "status", "do"] {
        assert_eq!(super::main(&["device".into(), command.into(), "--help".into()]), Ok(0), "device {command}");
    }
    assert_eq!(super::main(&["nope".into()]), Ok(2));
    assert_eq!(super::main(&["match".into(), "-".into()]), Ok(2), "logs are required");
}
