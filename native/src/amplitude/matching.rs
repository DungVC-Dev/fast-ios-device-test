//! `amplitude match`: the captured analytics log lines against the tracking plan, as a compact verdict table.
//!
//! Input: events.json (`amplitude plan`), or `-` to only list what fired, one or more run folders or logs, and
//! optionally an expectations file listing the events each journey must fire. A run folder is searched for
//! console.log (this tool's runs) and app.log (fastSimulatorTest / fastDeviceTest `--app-log`). The model reads only
//! the summary and the non-PASS rows; payloads and screenshots stay on disk as evidence.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::Result;
use crate::options::Parser;
use crate::simulator::proc;

const HELP: &str = include_str!("help/match.txt");

static LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[TRACKING\]\[Amplitude\] event=(.+?) params=(\[.*\])").expect("a regex"));
static PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""((?:[^"\\]|\\.)*)":\s*("(?:[^"\\]|\\.)*"|[^,\]]+)"#).expect("a regex"));
/// Added after the log line is printed (SDK enrichment plugins), so only Amplitude can prove them.
const ENRICHED: [&str; 2] = ["app theme", "from background"];

pub fn main(args: &[String]) -> Result<i32> {
    let parser = Parser::new(HELP).word("events", true).value("--expect").value("--out");
    let o = match parser.parse_known(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    if let Some(unknown) = o.extras.iter().find(|a| a.starts_with('-') && a.len() > 1) {
        return Ok(o.wrong(&format!("unrecognized arguments: {unknown}")));
    }
    if o.extras.is_empty() {
        return Ok(o.wrong("the following arguments are required: logs"));
    }
    let logs: Vec<PathBuf> = o.extras.iter().map(PathBuf::from).collect();
    let out = o.get("--out").unwrap_or("tracking-report.md");
    Ok(super::said(run(&o.words[0], &logs, o.get("--expect"), out)?))
}

/// A value as the log wrote it: a string, true/false, a number, else the text.
fn parse_value(raw: &str) -> Value {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('"') {
        // raw[1:-1]
        let mut inner = inner.chars();
        inner.next_back();
        return json!(inner.as_str().replace("\\\"", "\""));
    }
    if raw == "true" || raw == "false" {
        return json!(raw == "true");
    }
    let number = if raw.contains('.') {
        raw.parse::<f64>().ok().filter(|f| f.is_finite()).map(Value::from)
    } else {
        raw.parse::<i64>().ok().map(Value::from).or_else(|| raw.parse::<u64>().ok().map(Value::from))
    };
    number.unwrap_or_else(|| json!(raw))
}

pub(crate) struct Event {
    pub event: String,
    pub params: Map<String, Value>,
}

/// The events every log under these paths printed, in order.
fn read_events(paths: &[PathBuf]) -> Vec<Event> {
    let mut events = Vec::new();
    for path in paths {
        let mut logs = if path.is_dir() {
            super::rglob(path, &|name| name == "console.log" || name == "app.log")
        } else {
            vec![path.clone()]
        };
        logs.sort();
        for log in logs {
            let Ok(text) = super::read_ignoring(&log) else { continue };
            for line in super::splitlines(&text) {
                let line = line.replace("\\\"", "\"");
                let Some(found) = LINE.captures(&line) else { continue };
                let mut params = Map::new();
                for pair in PAIR.captures_iter(&found[2]) {
                    params.insert(pair[1].to_owned(), parse_value(&pair[2]));
                }
                events.push(Event { event: found[1].to_owned(), params });
            }
        }
    }
    events
}

/// Fired events by name, in the order each first fired.
fn by_name(captured: &[Event]) -> Vec<(String, Vec<&Event>)> {
    let mut fired: Vec<(String, Vec<&Event>)> = Vec::new();
    for event in captured {
        match fired.iter_mut().find(|(n, _)| *n == event.event) {
            Some((_, hits)) => hits.push(event),
            None => fired.push((event.event.clone(), vec![event])),
        }
    }
    fired
}

fn write(out: &str, lines: &[String]) -> Result<()> {
    std::fs::write(out, lines.join("\n") + "\n").map_err(|e| crate::cli::os_error(&e, Path::new(out)))
}

fn payload(event: &Event) -> String {
    proc::dumps(&Value::Object(event.params.clone()))
}

/// No plan: one row per fired event, in the order each first fired, with its count.
fn list_fired(captured: &[Event], out: &str) -> Result<(i32, String)> {
    let fired = by_name(captured);
    let mut lines = vec!["| Event | Fired | Last payload |".to_owned(), "| --- | --- | --- |".to_owned()];
    for (name, hits) in &fired {
        lines.push(format!("| {name} | {}x | `{}` |", hits.len(), payload(hits[hits.len() - 1])));
    }
    write(out, &lines)?;
    let mut said = format!("MATCH captured={} distinct={} plan=none report={}\n", captured.len(), fired.len(), super::shown(out));
    for (name, hits) in &fired {
        said += &format!("  FIRED     {name} x{}\n", hits.len());
    }
    Ok((0, said))
}

fn text(v: &Value) -> String {
    super::py_str(v)
}

/// The verdicts: the summary and the rows that are not PASS, and the exit code.
pub(crate) fn run(events: &str, logs: &[PathBuf], expect: Option<&str>, out: &str) -> Result<(i32, String)> {
    if events == "-" && expect.is_some() {
        return Ok((2, "MATCH error: --expect needs a plan (events.json), not -\n".into()));
    }
    let missing: Vec<String> = logs.iter().filter(|p| !p.exists()).map(|p| super::shown(&p.to_string_lossy())).collect();
    if !missing.is_empty() {
        return Ok((2, format!("MATCH error: no such run folder or log: {}\n", missing.join(", "))));
    }
    let captured = read_events(logs);
    if captured.is_empty() {
        return Ok((
            1,
            "MATCH captured=0: no tracking lines in the logs; run with --app-log (fastSimulatorTest / fastDeviceTest) \
             or setup.capture_console, and check that the build prints them\n"
                .into(),
        ));
    }
    if events == "-" {
        return list_fired(&captured, out);
    }
    let mut plan: HashMap<String, Value> = HashMap::new();
    for event in crate::cli::read_json(Path::new(events))?.as_array().into_iter().flatten() {
        plan.insert(text(&event["name"]), event.clone());
    }
    let fired = by_name(&captured);
    let hits_of = |name: &str| fired.iter().find(|(n, _)| n == name).map(|(_, h)| h.clone()).unwrap_or_default();
    let expected: Vec<Value> = match expect {
        Some(path) => match crate::cli::read_json(Path::new(path))? {
            Value::Array(items) => items,
            _ => return Err(format!("{path}: the expectations must be a JSON list")),
        },
        None => fired.iter().map(|(n, _)| json!({"event": n})).collect(),
    };
    let mut rows: Vec<(String, &str, String, String)> = Vec::new();
    for item in &expected {
        let name = item.get("event").map(text).ok_or("an expectation without \"event\"")?;
        let hits = hits_of(&name);
        let in_plan = plan.contains_key(&name);
        let mut planned: BTreeSet<String> =
            plan.get(&name).and_then(|e| e["properties"].as_array()).into_iter().flatten().map(text).collect();
        planned.retain(|k| !ENRICHED.contains(&k.as_str()));
        if hits.is_empty() {
            rows.push((name, "MISSING", "not fired".into(), String::new()));
            continue;
        }
        let sent: BTreeSet<String> = hits.iter().flat_map(|h| h.params.keys().cloned()).collect();
        let mut problems = Vec::new();
        let absent: Vec<&String> = planned.difference(&sent).collect();
        if !absent.is_empty() {
            problems.push(format!("missing keys {}", super::repr_list(&absent)));
        }
        let unplanned: Vec<&String> = sent.difference(&planned).filter(|k| !ENRICHED.contains(&k.as_str())).collect();
        if in_plan && !unplanned.is_empty() {
            problems.push(format!("unplanned keys {}", super::repr_list(&unplanned)));
        }
        for (key, want) in item.get("params").and_then(Value::as_object).into_iter().flatten() {
            let got: Vec<Value> = hits.iter().map(|h| h.params.get(key).cloned().unwrap_or(Value::Null)).collect();
            if !got.iter().any(|g| super::py_eq(g, want)) {
                problems.push(format!("{key}={}, want {}", proc::repr(&got[got.len() - 1]), proc::repr(want)));
            }
        }
        let once = item.get("once").is_some_and(proc::truthy);
        let status = if !in_plan {
            "UNPLANNED"
        } else if !problems.is_empty() {
            "FAIL"
        } else if once && hits.len() > 1 {
            problems = vec![format!("fired {}x", hits.len())];
            "DUPLICATE"
        } else {
            "PASS"
        };
        rows.push((name, status, problems.join("; "), payload(hits[hits.len() - 1])));
    }
    if expect.is_some() {
        let listed: BTreeSet<String> = expected.iter().filter_map(|i| i.get("event")).map(text).collect();
        let others: BTreeSet<&String> = fired.iter().map(|(n, _)| n).filter(|n| !listed.contains(*n)).collect();
        for name in others {
            let status = if plan.contains_key(name) { "EXTRA" } else { "UNPLANNED" };
            rows.push((name.clone(), status, format!("fired {}x", hits_of(name).len()), String::new()));
        }
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, status, _, _) in &rows {
        *counts.entry(status).or_default() += 1;
    }
    let mut lines = vec!["| Event | Status | Detail | Last payload |".to_owned(), "| --- | --- | --- | --- |".to_owned()];
    for (name, status, detail, payload) in &rows {
        lines.push(if payload.is_empty() {
            format!("| {name} | {status} | {detail} | |")
        } else {
            format!("| {name} | {status} | {detail} | `{payload}` |")
        });
    }
    write(out, &lines)?;
    let counted: Vec<String> = counts.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let mut said = format!(
        "MATCH captured={} distinct={} {} report={}\n",
        captured.len(),
        fired.len(),
        counted.join(" "),
        super::shown(out)
    );
    for (name, status, detail, _) in &rows {
        if *status != "PASS" {
            said += &format!("  {status:9} {name}: {detail}\n");
        }
    }
    let failed = rows.iter().any(|(_, s, _, _)| *s == "MISSING" || *s == "FAIL");
    Ok((i32::from(failed), said))
}
