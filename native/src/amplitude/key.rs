//! `amplitude key`: which Amplitude key a built app sends to; a production key is refused.
//!
//! Reads AMPLITUDE_API_KEY from the .app's Info.plist (the value xcconfig baked in for that scheme) and compares it
//! with every *Prod*.xcconfig in the project. Exit 2 = production key: do not run tests. The key is never printed
//! whole.

use std::collections::HashSet;
use std::path::Path;

use regex::Regex;

use crate::Result;
use crate::options::Parser;

const HELP: &str = include_str!("help/key.txt");

pub fn main(args: &[String]) -> Result<i32> {
    let parser = Parser::new(HELP).word("app", true).required("--project-root").value("--key-name");
    let o = match parser.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    let project = o.get("--project-root").unwrap_or_default();
    Ok(super::said(check(&o.words[0], project, o.get("--key-name").unwrap_or("AMPLITUDE_API_KEY"))?))
}

/// The plist value as Python's `str()` writes it.
fn text(value: &plist::Value) -> String {
    match value {
        plist::Value::String(s) => s.clone(),
        plist::Value::Boolean(b) => if *b { "True" } else { "False" }.into(),
        plist::Value::Integer(n) => n.to_string(),
        plist::Value::Real(n) => super::py_float(*n),
        _ => String::new(),
    }
}

pub(crate) fn check(app: &str, project_root: &str, key_name: &str) -> Result<(i32, String)> {
    let info_path = super::expanded(app).join("Info.plist");
    let info = plist::Value::from_file(&info_path).map_err(|e| format!("{}: {e}", info_path.display()))?;
    let key = info.as_dictionary().and_then(|d| d.get(key_name)).map(text).unwrap_or_default().trim().to_owned();
    let pattern = Regex::new(&format!(r"(?m)^\s*{key_name}\s*=\s*(\S+)")).map_err(|e| e.to_string())?;
    let mut production = HashSet::new();
    for config in super::rglob(&super::expanded(project_root), &|name| name.ends_with(".xcconfig")) {
        let name = config.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if !name.contains("prod") {
            continue;
        }
        let text = super::read_ignoring(&config)?;
        if let Some(found) = pattern.captures(&text) {
            production.insert(found[1].to_owned());
        }
    }
    let shown: String = key.chars().take(4).collect();
    let app_name = Path::new(app).file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(if key.is_empty() {
        (1, format!("KEY none: {key_name} is empty in {app_name}; the SDK sends nothing\n"))
    } else if production.contains(&key) {
        (2, format!("KEY production {shown}…: refusing to test against production data\n"))
    } else {
        (0, format!("KEY ok {shown}… (not a production key)\n"))
    })
}
