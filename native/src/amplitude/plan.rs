//! `amplitude plan`: an Amplitude tracking-plan workbook as a compact events.json the agent and the matcher read.
//! The model never reads the workbook itself: this keeps a 90-event plan around 4k tokens.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::Result;
use crate::options::Parser;
use crate::simulator::proc;

const HELP: &str = include_str!("help/plan.txt");
const HEADERS: [(&str, &str); 8] = [
    ("category", "category"),
    ("event name (display)", "name"),
    ("scope", "scope"),
    ("ingested name", "ingested"),
    ("source", "source"),
    ("trigger description", "trigger"),
    ("event properties", "properties"),
    ("user properties to set", "user_properties"),
];

static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\d+[.)]\s*").expect("a regex"));
static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[(:]|\s+[-–]").expect("a regex"));

pub fn main(args: &[String]) -> Result<i32> {
    let parser = Parser::new(HELP).word("workbook", true).value("--sheet").value("--out");
    let o = match parser.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    let out = o.get("--out").unwrap_or("events.json");
    let events = load(&super::expanded(&o.words[0]), o.get("--sheet").unwrap_or("Amplitude Events"))?;
    let text = proc::pretty(&Value::Array(events.clone()), &[]) + "\n";
    std::fs::write(out, text).map_err(|e| crate::cli::os_error(&e, Path::new(out)))?;
    let count = |k: &str| events.iter().filter(|e| e["kind"] == k).count();
    let properties: usize = events.iter().map(|e| e["properties"].as_array().map_or(0, Vec::len)).sum();
    println!(
        "PLAN events={} {{'client': {}, 'sdk': {}, 'backend': {}}} properties={properties} out={}",
        events.len(),
        count("client"),
        count("sdk"),
        count("backend"),
        super::shown(out)
    );
    Ok(0)
}

/// What the Source column says sends the event.
pub(crate) fn kind(source: &str) -> &'static str {
    let text = source.to_lowercase();
    if text.contains("backend") || text.contains("http api") {
        "backend"
    } else if text.contains("amplitude sdk") {
        "sdk"
    } else {
        "client"
    }
}

/// "name (note)", "name: note" and "name - note" give "name"; "sign-in method" stays whole.
pub(crate) fn property_names(cell: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    for line in super::splitlines(cell.unwrap_or_default()) {
        let line = NUMBERED.replace(line, "").trim().to_owned();
        let name = NOTE.splitn(&line, 2).next().unwrap_or_default().trim().to_owned();
        if !name.is_empty() && name.chars().count() < 60 {
            names.push(name);
        }
    }
    names
}

/// The events of one sheet: not a struck-through one, nor one without an ingested name.
pub(crate) fn load(path: &Path, sheet: &str) -> Result<Vec<Value>> {
    let mut book = Workbook::open(path)?;
    let rows = book.sheet(sheet)?;
    let header: HashMap<String, usize> = rows
        .first()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, c)| c.value.as_ref().filter(|v| !v.is_empty()).map(|v| (v.trim().to_lowercase(), i)))
        .collect();
    let columns: HashMap<&str, usize> =
        HEADERS.iter().filter_map(|(title, key)| header.get(*title).map(|i| (*key, *i))).collect();
    let mut events = Vec::new();
    for row in rows.iter().skip(1) {
        let cell = |key: &str| columns.get(key).and_then(|i| row.get(*i));
        let value = |key: &str| cell(key).and_then(|c| c.value.clone()).filter(|v| !v.is_empty());
        let (Some(name), Some(_)) = (value("name"), value("ingested")) else { continue };
        if cell("name").is_some_and(|c| c.struck) {
            continue;
        }
        let trigger = value("trigger").unwrap_or_default();
        let trigger: String = trigger.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect();
        events.push(json!({
            "name": name.trim(),
            "category": value("category").unwrap_or_default().trim(),
            "kind": kind(&value("source").unwrap_or_default()),
            "trigger": trigger,
            "properties": property_names(value("properties").as_deref()),
        }));
    }
    Ok(events)
}

// MARK: - The workbook

#[derive(Clone, Default, Debug)]
pub(crate) struct Cell {
    /// As openpyxl's `str(cell.value)`; `None` for an empty cell.
    pub value: Option<String>,
    /// Its font is struck through.
    pub struck: bool,
}

struct Workbook(zip::ZipArchive<std::fs::File>);

fn parse(text: &str) -> Result<roxmltree::Document<'_>> {
    roxmltree::Document::parse(text).map_err(|e| format!("the workbook is broken: {e}"))
}

fn named<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    n.descendants().filter(move |d| d.tag_name().name() == name)
}

fn children<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    n.children().filter(move |d| d.tag_name().name() == name)
}

/// A text with its formatting runs joined, without the reading aids.
fn joined(n: roxmltree::Node) -> String {
    named(n, "t").filter(|t| t.parent().is_none_or(|p| p.tag_name().name() != "rPh")).filter_map(|t| t.text()).collect()
}

/// "C12" is column 2 and row 11, from 0.
fn reference(text: &str) -> (Option<usize>, Option<usize>) {
    let letters: String = text.chars().take_while(char::is_ascii_uppercase).collect();
    let column = letters.bytes().fold(0usize, |n, b| n * 26 + usize::from(b - b'A') + 1).checked_sub(1).filter(|c| *c < 16_384);
    let row = text[letters.len()..].parse::<usize>().ok().and_then(|r| r.checked_sub(1));
    (if letters.is_empty() { None } else { column }, row)
}

/// A number as openpyxl reads it: an int without a point or an exponent, else a float.
fn number(text: &str) -> String {
    let is_float = text.contains(['.', 'e', 'E']);
    match (is_float, text.parse::<i64>(), text.parse::<f64>()) {
        (false, Ok(n), _) => n.to_string(),
        (_, _, Ok(f)) => super::py_float(f),
        _ => text.to_owned(),
    }
}

impl Workbook {
    fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).map_err(|e| crate::cli::os_error(&e, path))?;
        let archive = zip::ZipArchive::new(file).map_err(|e| format!("{} is not an xlsx workbook: {e}", path.display()))?;
        Ok(Workbook(archive))
    }

    fn part(&mut self, name: &str) -> Result<String> {
        let mut text = String::new();
        let mut file = self.0.by_name(name).map_err(|e| format!("{name}: {e}"))?;
        file.by_ref().take(200 << 20).read_to_string(&mut text).map_err(|e| format!("{name}: {e}"))?;
        Ok(text)
    }

    /// The style indexes whose font is struck through.
    fn struck_styles(&mut self) -> Result<Vec<bool>> {
        let Ok(text) = self.part("xl/styles.xml") else { return Ok(Vec::new()) };
        let doc = parse(&text)?;
        let fonts: Vec<bool> = named(doc.root(), "fonts")
            .flat_map(|f| children(f, "font"))
            .map(|f| children(f, "strike").any(|s| !matches!(s.attribute("val"), Some("0" | "false"))))
            .collect();
        Ok(named(doc.root(), "cellXfs")
            .flat_map(|x| children(x, "xf"))
            .map(|x| x.attribute("fontId").and_then(|i| i.parse::<usize>().ok()).and_then(|i| fonts.get(i).copied()).unwrap_or(false))
            .collect())
    }

    /// The rows of the sheet called `wanted`, from row 1, each from column A.
    fn sheet(&mut self, wanted: &str) -> Result<Vec<Vec<Cell>>> {
        let strings: Vec<String> = match self.part("xl/sharedStrings.xml") {
            Ok(text) => named(parse(&text)?.root(), "si").map(joined).collect(),
            Err(_) => Vec::new(),
        };
        let struck = self.struck_styles()?;
        let links = self.part("xl/_rels/workbook.xml.rels")?;
        let links: HashMap<String, String> = named(parse(&links)?.root(), "Relationship")
            .filter_map(|r| Some((r.attribute("Id")?.to_owned(), r.attribute("Target")?.to_owned())))
            .collect();
        let index = self.part("xl/workbook.xml")?;
        let index = parse(&index)?;
        let sheet = named(index.root(), "sheet").find(|s| s.attribute("name") == Some(wanted));
        let sheet = sheet.ok_or(format!("Worksheet {wanted} does not exist."))?;
        let id = sheet.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value());
        let target = id.and_then(|i| links.get(i)).ok_or(format!("Worksheet {wanted} does not exist."))?;
        let target = target.strip_prefix('/').map_or_else(|| format!("xl/{target}"), str::to_owned);
        let text = self.part(&target)?;
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        for row in named(parse(&text)?.root(), "row") {
            let at = row.attribute("r").and_then(|r| r.parse::<usize>().ok()).and_then(|r| r.checked_sub(1)).unwrap_or(rows.len());
            if rows.len() <= at {
                rows.resize(at + 1, Vec::new());
            }
            let cells = &mut rows[at];
            for c in children(row, "c") {
                let column = c.attribute("r").and_then(|r| reference(r).0).unwrap_or(cells.len());
                let v = c.children().find(|v| v.tag_name().name() == "v").and_then(|v| v.text());
                let value = match c.attribute("t") {
                    Some("s") => v.and_then(|v| v.trim().parse::<usize>().ok()).and_then(|i| strings.get(i).cloned()),
                    Some("inlineStr") => Some(joined(c)),
                    Some("b") => v.map(|v| if v.trim() == "1" { "True" } else { "False" }.to_owned()),
                    Some("str" | "e") => v.map(str::to_owned),
                    _ => v.map(|v| number(v.trim())),
                };
                let style = c.attribute("s").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                if cells.len() <= column {
                    cells.resize(column + 1, Cell::default());
                }
                cells[column] = Cell { value, struck: struck.get(style).copied().unwrap_or(false) };
            }
        }
        Ok(rows)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn source_column_decides_the_kind() {
        assert_eq!(kind("Backend (HTTP API)"), "backend");
        assert_eq!(kind("Amplitude SDK (auto)"), "sdk");
        assert_eq!(kind("iOS client"), "client");
    }

    #[test]
    fn property_cells_become_names() {
        let cell = "1. access level (free / premium)\n2) item id - the saved item\n\nsource: where it came from";
        assert_eq!(property_names(Some(cell)), ["access level", "item id", "source"]);
        assert!(property_names(None).is_empty());
        assert_eq!(property_names(Some("sign-in method\nscreen – home or settings\nplan:monthly")), ["sign-in method", "screen", "plan"]);
    }

    #[test]
    fn numbers_and_references_read_as_openpyxl() {
        assert_eq!([number("3"), number("2.5"), number("1E3")], ["3", "2.5", "1000.0"]);
        assert_eq!(reference("B3"), (Some(1), Some(2)));
        assert_eq!(reference("AA10"), (Some(26), Some(9)));
    }

    /// A workbook with one sheet; cells of `struck_cells` have a struck-through font. Strings are shared.
    pub(crate) fn workbook(path: &Path, sheet: &str, rows: &[&[Option<&str>]], struck_cells: &[&str]) {
        let mut strings: Vec<String> = Vec::new();
        let mut body = String::new();
        for (r, row) in rows.iter().enumerate() {
            body += &format!("<row r=\"{}\">", r + 1);
            for (c, value) in row.iter().enumerate() {
                let Some(value) = value else { continue };
                let at = format!("{}{}", (b'A' + c as u8) as char, r + 1);
                let style = if struck_cells.contains(&at.as_str()) { " s=\"1\"" } else { "" };
                strings.push((*value).to_owned());
                body += &format!("<c r=\"{at}\" t=\"s\"{style}><v>{}</v></c>", strings.len() - 1);
            }
            body += "</row>";
        }
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let shared: String = strings.iter().map(|s| format!("<si><t>{s}</t></si>")).collect();
        let parts = [
            ("xl/workbook.xml", format!("<workbook xmlns=\"{main}\" xmlns:r=\"{rel}\"><sheets><sheet name=\"{sheet}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>")),
            ("xl/_rels/workbook.xml.rels", "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>".into()),
            ("xl/worksheets/sheet1.xml", format!("<worksheet xmlns=\"{main}\"><sheetData>{body}</sheetData></worksheet>")),
            ("xl/sharedStrings.xml", format!("<sst xmlns=\"{main}\">{shared}</sst>")),
            ("xl/styles.xml", format!("<styleSheet xmlns=\"{main}\"><fonts count=\"2\"><font><sz val=\"11\"/></font><font><strike/><sz val=\"11\"/></font></fonts><cellXfs count=\"2\"><xf fontId=\"0\"/><xf fontId=\"1\" applyFont=\"1\"/></cellXfs></styleSheet>")),
        ];
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, text) in parts {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn workbook_rows_skip_struck_and_uningested_events() {
        let dir = crate::options::Scratch::new(&std::env::temp_dir(), "amp-plan").unwrap();
        let path = dir.0.join("plan.xlsx");
        let rows: [&[Option<&str>]; 4] = [
            &[Some("Category"), Some("Event Name (Display)"), Some("Ingested Name"), Some("Source"), Some("Event Properties")],
            &[Some("Home"), Some("Home Viewed"), Some("home_viewed"), Some("iOS"), Some("1. access level")],
            &[Some("Home"), Some("Old Event"), Some("old_event"), Some("iOS"), Some("")],
            &[Some("Home"), Some("Draft Event"), None, Some("iOS"), Some("")],
        ];
        workbook(&path, "Amplitude Events", &rows, &["B3"]);
        let events = load(&path, "Amplitude Events").unwrap();
        let got: Vec<(&str, &str, Value)> =
            events.iter().map(|e| (e["name"].as_str().unwrap(), e["kind"].as_str().unwrap(), e["properties"].clone())).collect();
        assert_eq!(got, [("Home Viewed", "client", json!(["access level"]))]);
        assert_eq!(load(&path, "Other").unwrap_err(), "Worksheet Other does not exist.");
    }
}
