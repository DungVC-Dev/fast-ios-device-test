//! `fast-ios-device-test amplitude …`: the /testAmplitude tool. Amplitude events against a tracking plan: the plan
//! read from its workbook, diffed with the app's source, the app driven on Simulator or a cabled iPhone, and the
//! captured log lines matched. Its iPhone runner keeps its own cache, port, process name and bundle id, apart from
//! fastDeviceTest's.

mod device;
mod key;
mod matching;
mod plan;
mod sim;
mod static_diff;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::process::Child;

use serde_json::Value;

use crate::Result;
use crate::simulator::proc;

const USAGE: &str = "usage: fast-ios-device-test amplitude <command> [args…]
  plan <plan.xlsx> [--sheet NAME] [--out events.json]               the plan as a compact events.json
  static <events.json> <source root> [--out static.json]            the plan against the Swift source
  key <built .app> --project-root <repo> [--key-name NAME]          refuse a production key (exit 2)
  run <flow.json> [--reuse-app] [--record] [--artifacts-root DIR]   a flow on Simulator
  device <flow.json> [--device D] [--serve] | serve | stop | status | do '<action json>'
                                                                    a flow on a cabled iPhone
  match <events.json|-> <run folder or log>… [--expect FILE] [--out report.md]
                                                                    the captured events against the plan
Each command's --help says more.";

pub fn main(args: &[String]) -> Result<i32> {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("plan") => plan::main(rest),
        Some("static") => static_diff::main(rest),
        Some("key") => key::main(rest),
        Some("run") => sim::main(rest),
        Some("device") => device::main(rest),
        Some("match") => matching::main(rest),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(0)
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(2)
        }
    }
}

/// Prints what a command said and gives its exit code.
fn said((code, out): (i32, String)) -> i32 {
    print!("{out}");
    code
}

// MARK: - Python's ways with text, paths and numbers

/// `str.splitlines()`.
pub(crate) fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = match c {
            '\r' => {
                if chars.peek().is_some_and(|(_, n)| *n == '\n') {
                    chars.next();
                    i + 2
                } else {
                    i + 1
                }
            }
            '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}' => i + c.len_utf8(),
            _ => continue,
        };
        lines.push(&text[start..i]);
        start = end;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// `read_text(errors="ignore")`: the bytes that are not UTF-8 are dropped.
pub(crate) fn text_ignoring(bytes: &[u8]) -> String {
    bytes.utf8_chunks().map(|c| c.valid()).collect()
}

/// A file's text, as `read_text(errors="ignore")`.
pub(crate) fn read_ignoring(path: &Path) -> Result<String> {
    std::fs::read(path).map(|b| text_ignoring(&b)).map_err(|e| crate::cli::os_error(&e, path))
}

/// A path as Python's `str(Path(text))` writes it.
pub(crate) fn shown(text: &str) -> String {
    if text.is_empty() {
        return ".".into();
    }
    let lead = if text.starts_with("//") && !text.starts_with("///") {
        "//"
    } else if text.starts_with('/') {
        "/"
    } else {
        ""
    };
    let parts: Vec<&str> = text.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let joined = format!("{lead}{}", parts.join("/"));
    if joined.is_empty() { ".".into() } else { joined }
}

/// `Path(text).expanduser()`.
pub(crate) fn expanded(text: &str) -> PathBuf {
    if text == "~" { crate::cli::home() } else { crate::cli::expanded(text) }
}

/// Python's `repr` of a float.
pub(crate) fn py_float(n: f64) -> String {
    if n.is_nan() {
        return "nan".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "inf" } else { "-inf" }.into();
    }
    let exponent = if n == 0.0 { 0 } else { n.abs().log10().floor() as i32 };
    if !(-4..16).contains(&exponent) {
        let text = format!("{n:e}");
        let (mantissa, power) = text.split_once('e').unwrap_or((&text, "0"));
        let power: i32 = power.parse().unwrap_or(0);
        let sign = if power < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", power.abs());
    }
    let text = format!("{n}");
    if text.contains('.') { text } else { format!("{text}.0") }
}

/// Python's `str(value)` of a value read from JSON.
pub(crate) fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_f64() => py_float(n.as_f64().unwrap_or(0.0)),
        Value::Array(_) | Value::Object(_) => proc::repr(v),
        _ => proc::plain(v),
    }
}

/// Python's `==` between values read from JSON: 1, 1.0 and true are equal.
pub(crate) fn py_eq(a: &Value, b: &Value) -> bool {
    let number = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| py_eq(x, y)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => x == y,
            _ => a == b,
        },
    }
}

/// Every file below `root` whose name `wanted` takes, each folder in order; links to folders are not followed.
pub(crate) fn rglob(root: &Path, wanted: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if !path.is_symlink() {
                found.extend(rglob(&path, wanted));
            }
        } else if path.file_name().is_some_and(|n| wanted(&n.to_string_lossy())) {
            found.push(path);
        }
    }
    found
}

/// A list of texts as Python's `repr` writes it.
pub(crate) fn repr_list<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> String {
    let items: Vec<String> = items.into_iter().map(|s| proc::quoted(s.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

// MARK: - Signals to children

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
    fn setsid() -> i32;
}

pub(crate) const SIGINT: i32 = 2;
pub(crate) const SIGTERM: i32 = 15;

/// Sends `signal` to a child that runs.
pub(crate) fn signal(child: &Child, signal: i32) {
    // SAFETY: kill(2) takes any pid and signal; the child is ours.
    unsafe { kill(child.id() as i32, signal) };
}

/// Starts it in a session of its own, as Python's `start_new_session=True`.
pub(crate) fn new_session(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setsid(2) is async-signal-safe and touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            setsid();
            Ok(())
        });
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_old_ways_with_text_are_kept() {
        assert_eq!(splitlines("a\r\nb\rc\n\nd\u{2028}e\n"), ["a", "b", "c", "", "d", "e"]);
        assert_eq!(text_ignoring(b"a\xffb\xc3\xa9"), "abé");
        assert_eq!([shown("./x//y/"), shown("events.json"), shown("/a/./b"), shown("")], ["x/y", "events.json", "/a/b", "."]);
        assert_eq!([py_float(0.15), py_float(10.0), py_float(1e16), py_float(1e-5), py_float(-0.0)], ["0.15", "10.0", "1e+16", "1e-05", "-0.0"]);
        assert_eq!([py_str(&json!(2)), py_str(&json!(2.0)), py_str(&json!(true)), py_str(&json!("x")), py_str(&json!(["a"]))], ["2", "2.0", "True", "x", "['a']"]);
        assert!(py_eq(&json!(1), &json!(1.0)) && py_eq(&json!(true), &json!(1)) && !py_eq(&json!("1"), &json!(1)));
        assert_eq!(repr_list(["a", "it's"]), "['a', \"it's\"]");
    }
}
