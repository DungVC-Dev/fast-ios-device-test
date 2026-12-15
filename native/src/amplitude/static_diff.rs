//! `amplitude static`: a tracking plan (events.json) against the app's Swift source, with no build and no UI.
//!
//! Reads the `eventName` / `parameters` switches of every TrackingFlowData-style enum and reports, per planned
//! event: found or missing, plus the property keys the plan lists that the code never sends and the keys the code
//! sends that the plan does not list. Runs in seconds; the model only reads the summary.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::Result;
use crate::options::Parser;
use crate::simulator::proc;

const HELP: &str = include_str!("help/static.txt");

static CASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*case\s+(?:let\s+)?(.+?):\s*(.*)$").expect("a regex"));
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.(\w+)").expect("a regex"));
static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"\n]{1,60})"\s*:"#).expect("a regex"));
static RETURN_STRING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"return\s+"([^"]+)""#).expect("a regex"));

pub fn main(args: &[String]) -> Result<i32> {
    let parser = Parser::new(HELP).word("events", true).word("source", true).value("--out");
    let o = match parser.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    Ok(super::said(run(Path::new(&o.words[0]), Path::new(&o.words[1]), o.get("--out").unwrap_or("static.json"))?))
}

/// The part of `text` from `var <name>` to the brace that closes its body.
fn switch_body<'a>(text: &'a str, var: &str) -> &'a str {
    let Some(start) = text.find(&format!("var {var}")) else { return "" };
    let (mut depth, mut begun) = (0i64, false);
    for (index, c) in text[start..].char_indices() {
        if c == '{' {
            depth += 1;
            begun = true;
        } else if c == '}' {
            depth -= 1;
            if begun && depth == 0 {
                return &text[start..start + index];
            }
        }
    }
    &text[start..]
}

/// Each `case` with its names and the rest of its lines.
fn cases(body: &str) -> Vec<(Vec<String>, String)> {
    let mut blocks: Vec<(Vec<String>, String)> = Vec::new();
    for line in super::splitlines(body) {
        if let Some(found) = CASE.captures(line) {
            let names = NAME.captures_iter(&found[1]).map(|n| n[1].to_owned()).collect();
            blocks.push((names, found[2].to_owned()));
        } else if let Some((_, rest)) = blocks.last_mut() {
            *rest += "\n";
            *rest += line;
        }
    }
    blocks
}

pub(crate) struct Scan {
    /// Each event the code names, with the keys it sends.
    pub events: BTreeMap<String, BTreeSet<String>>,
    /// The file that first named it.
    pub place: BTreeMap<String, String>,
    pub corpus: String,
}

pub(crate) fn scan(root: &Path) -> Scan {
    let mut scan = Scan { events: BTreeMap::new(), place: BTreeMap::new(), corpus: String::new() };
    let mut corpus = Vec::new();
    for path in super::rglob(root, &|name| name.ends_with(".swift")) {
        let Ok(text) = super::read_ignoring(&path) else { continue };
        if text.contains("var eventName") {
            let mut names: Vec<(String, String)> = Vec::new();
            for (case_names, rest) in cases(switch_body(&text, "eventName")) {
                if let Some(found) = RETURN_STRING.captures(&rest) {
                    for case in case_names {
                        match names.iter_mut().find(|(c, _)| *c == case) {
                            Some(slot) => slot.1 = found[1].to_owned(),
                            None => names.push((case, found[1].to_owned())),
                        }
                    }
                }
            }
            let mut keys: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for (case_names, rest) in cases(switch_body(&text, "parameters")) {
                for case in case_names {
                    keys.entry(case).or_default().extend(KEY.captures_iter(&rest).map(|k| k[1].to_owned()));
                }
            }
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            for (case, event) in names {
                scan.events.entry(event.clone()).or_default().extend(keys.get(&case).cloned().unwrap_or_default());
                scan.place.entry(event).or_insert_with(|| file.clone());
            }
        }
        corpus.push(text);
    }
    scan.corpus = corpus.join("\n");
    scan
}

/// The report's summary and rows; static.json is written to `out`.
pub(crate) fn run(events: &Path, source: &Path, out: &str) -> Result<(i32, String)> {
    let plan = crate::cli::read_json(events)?;
    let plan = plan.as_array().cloned().unwrap_or_default();
    let code = scan(source);
    let text = |v: &Value| v.as_str().map_or_else(|| proc::plain(v), str::to_owned);
    let mut rows = Vec::new();
    for event in &plan {
        let name = text(&event["name"]);
        let kind = event["kind"].clone();
        if let Some(sent) = code.events.get(&name) {
            let mut planned: BTreeSet<String> = event["properties"].as_array().into_iter().flatten().map(text).collect();
            planned.remove("app theme");
            let missing: Vec<&String> = planned.difference(sent).collect();
            let extra: Vec<&String> = sent.difference(&planned).collect();
            rows.push(json!({"event": name, "kind": kind, "status": "in_code", "file": code.place[&name],
                "missing_keys": missing, "extra_keys": extra}));
        } else if code.corpus.contains(&format!("\"{name}\"")) {
            rows.push(json!({"event": name, "kind": kind, "status": "literal_only"}));
        } else if kind == "sdk" {
            rows.push(json!({"event": name, "kind": "sdk", "status": "sdk_auto"}));
        } else {
            rows.push(json!({"event": name, "kind": kind, "status": "not_in_code"}));
        }
    }
    let planned_names: BTreeSet<String> = plan.iter().map(|e| text(&e["name"])).collect();
    let unplanned: Vec<&String> = code.events.keys().filter(|n| !planned_names.contains(*n)).collect();
    let report = json!({"events": rows, "unplanned": unplanned});
    std::fs::write(out, proc::pretty(&report, &[]) + "\n").map_err(|e| crate::cli::os_error(&e, Path::new(out)))?;

    let client: Vec<&Value> = rows.iter().filter(|r| r["kind"] != "backend").collect();
    let count = |status: &str| client.iter().filter(|r| r["status"] == status).count();
    let non_empty = |r: &Value, k: &str| r[k].as_array().is_some_and(|l| !l.is_empty());
    let mismatched: Vec<&&Value> = client.iter().filter(|r| non_empty(r, "missing_keys") || non_empty(r, "extra_keys")).collect();
    let mut said = format!(
        "STATIC client+sdk={} in_code={} literal_only={} sdk_auto={} not_in_code={} key_mismatch={} unplanned={} out={}\n",
        client.len(),
        count("in_code"),
        count("literal_only"),
        count("sdk_auto"),
        count("not_in_code"),
        mismatched.len(),
        unplanned.len(),
        super::shown(out)
    );
    for row in &client {
        if row["status"] == "not_in_code" {
            said += &format!("  MISSING  {}\n", text(&row["event"]));
        }
    }
    for row in mismatched {
        let mut detail = Vec::new();
        if non_empty(row, "missing_keys") {
            detail.push(format!("plan-only {}", proc::repr(&row["missing_keys"])));
        }
        if non_empty(row, "extra_keys") {
            detail.push(format!("code-only {}", proc::repr(&row["extra_keys"])));
        }
        said += &format!("  KEYS     {} ({}): {}\n", text(&row["event"]), text(&row["file"]), detail.join("; "));
    }
    for name in &unplanned {
        said += &format!("  UNPLANNED {name} ({})\n", code.place[*name]);
    }
    Ok((0, said))
}
