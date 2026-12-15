//! The arguments of the commands that were scripts of their own, and the paths in them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What one argument of a parser takes, as argparse was told.
#[derive(Clone)]
pub struct Arg {
    /// `--name` for an option, `name` for a positional.
    pub name: &'static str,
    /// An option takes a value; a positional always does.
    pub valued: bool,
    /// A positional or an option that must be there.
    pub required: bool,
    pub choices: Vec<String>,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    Int,
    Float,
}

impl Arg {
    fn option(&self) -> bool {
        self.name.starts_with('-')
    }
}

/// An argparse parser: its help (argparse's text, ending in a newline, the usage up to the first empty line) and
/// its arguments in the order they were added.
#[derive(Clone)]
pub struct Parser {
    help: String,
    args: Vec<Arg>,
}

pub struct Options {
    command: String,
    usage: String,
    /// The positionals given, in order.
    pub words: Vec<String>,
    values: HashMap<String, String>,
    /// What a parse that keeps the unknown (`parse_known_args`) did not take.
    pub extras: Vec<String>,
}

/// The usage and the program argparse names in its errors.
fn usage_of(help: &str) -> (String, String) {
    let usage = help.split("\n\n").next().unwrap_or_default().trim_end().to_owned();
    let command = usage.split(" [").next().unwrap_or_default().trim_start_matches("usage: ").to_owned();
    (command, usage)
}

/// Python's `repr` of a text.
fn repr(text: &str) -> String {
    crate::simulator::proc::quoted(text)
}

/// One element of argparse's pattern: an option at this place (`O`), a word (`A`) or `--` (`-`).
#[derive(Clone)]
enum Seen {
    Word,
    Dashes,
    /// The options it may be, with the value after `=`.
    Option(Vec<(Option<usize>, String, Option<String>)>),
}

impl Parser {
    pub fn new(help: &str) -> Self {
        Parser { help: help.to_owned(), args: Vec::new() }
    }

    fn add(mut self, name: &'static str, valued: bool, required: bool, choices: &[&str], kind: Kind) -> Self {
        let choices = choices.iter().map(|c| (*c).to_owned()).collect();
        self.args.push(Arg { name, valued, required, choices, kind });
        self
    }

    pub fn flag(self, name: &'static str) -> Self {
        self.add(name, false, false, &[], Kind::Text)
    }

    pub fn value(self, name: &'static str) -> Self {
        self.add(name, true, false, &[], Kind::Text)
    }

    pub fn required(self, name: &'static str) -> Self {
        self.add(name, true, true, &[], Kind::Text)
    }

    pub fn number(self, name: &'static str, kind: Kind) -> Self {
        self.add(name, true, false, &[], kind)
    }

    /// An option or a positional that must be one of `choices`.
    pub fn choice(self, name: &'static str, choices: &[&str], required: bool) -> Self {
        self.add(name, true, required || !name.starts_with('-'), choices, Kind::Text)
    }

    /// A positional: `required` takes one word (nargs None), otherwise zero or one (nargs '?').
    pub fn word(self, name: &'static str, required: bool) -> Self {
        self.add(name, true, required, &[], Kind::Text)
    }

    /// An optional positional with choices (nargs '?').
    pub fn optional_choice(self, name: &'static str, choices: &[&str]) -> Self {
        self.add(name, true, false, choices, Kind::Text)
    }

    /// The option strings, `-h` and `--help` first, in the order they were added.
    fn strings(&self) -> Vec<(Option<usize>, &str)> {
        let own = self.args.iter().enumerate().filter(|(_, a)| a.option()).map(|(i, a)| (Some(i), a.name));
        [(None, "-h"), (None, "--help")].into_iter().chain(own).collect()
    }

    /// argparse's `_parse_optional`.
    fn classify(&self, arg: &str) -> Seen {
        let strings = self.strings();
        if !arg.starts_with('-') || arg.is_empty() {
            return Seen::Word;
        }
        if let Some((i, s)) = strings.iter().find(|(_, s)| *s == arg) {
            return Seen::Option(vec![(*i, (*s).to_owned(), None)]);
        }
        if arg.len() == 1 {
            return Seen::Word;
        }
        if let Some((name, value)) = arg.split_once('=')
            && let Some((i, s)) = strings.iter().find(|(_, s)| *s == name)
        {
            return Seen::Option(vec![(*i, (*s).to_owned(), Some(value.to_owned()))]);
        }
        let mut found = Vec::new();
        if arg.starts_with("--") {
            let (prefix, value) = arg.split_once('=').map_or((arg, None), |(p, v)| (p, Some(v.to_owned())));
            for (i, s) in &strings {
                if s.starts_with(prefix) {
                    found.push((*i, (*s).to_owned(), value.clone()));
                }
            }
        } else {
            let (prefix, value) = arg.split_once('=').map_or((arg, None), |(p, v)| (p, Some(v.to_owned())));
            let short = &arg[..arg.char_indices().nth(2).map_or(arg.len(), |(n, _)| n)];
            for (i, s) in &strings {
                if *s == short {
                    found.push((*i, (*s).to_owned(), Some(arg[short.len()..].to_owned())));
                } else if s.starts_with(prefix) {
                    found.push((*i, (*s).to_owned(), value.clone()));
                }
            }
        }
        if !found.is_empty() {
            return Seen::Option(found);
        }
        let negative = arg[1..].trim_start_matches('.').starts_with(|c: char| c.is_ascii_digit());
        if negative || arg.contains(' ') {
            return Seen::Word;
        }
        Seen::Option(vec![(None, arg.to_owned(), None)])
    }

    /// Reads `args` as argparse's `parse_args` did.
    pub fn parse(&self, args: &[String]) -> Result<Options, i32> {
        self.read(args, false)
    }

    /// `parse_known_args`: what it does not know is left in `extras`.
    pub fn parse_known(&self, args: &[String]) -> Result<Options, i32> {
        self.read(args, true)
    }

    fn read(&self, args: &[String], known: bool) -> Result<Options, i32> {
        let (command, usage) = usage_of(&self.help);
        let mut o = Options { command, usage, words: Vec::new(), values: HashMap::new(), extras: Vec::new() };
        match self.consume(args, &mut o) {
            Ok(true) => Err(0),
            Ok(false) if !known && !o.extras.is_empty() => {
                Err(o.wrong(&format!("unrecognized arguments: {}", o.extras.join(" "))))
            }
            Ok(false) => Ok(o),
            Err(why) => Err(o.wrong(&why)),
        }
    }

    /// Checks and keeps one value.
    fn take(&self, arg: &Arg, value: &str, o: &mut Options) -> std::result::Result<(), String> {
        let wrong = |what: &str| Err(format!("argument {}: invalid {what} value: {}", arg.name, repr(value)));
        match arg.kind {
            Kind::Int if value.trim().parse::<i64>().is_err() => return wrong("int"),
            Kind::Float if python_float(value).is_none() => return wrong("float"),
            _ => {}
        }
        if !arg.choices.is_empty() && !arg.choices.iter().any(|c| c == value) {
            let choices: Vec<String> = arg.choices.iter().map(|c| repr(c)).collect();
            let near = closest(value, &arg.choices).map_or(String::new(), |c| format!(", maybe you meant {}?", repr(&c)));
            return Err(format!("argument {}: invalid choice: {}{near} (choose from {})", arg.name, repr(value), choices.join(", ")));
        }
        o.values.insert(arg.name.to_owned(), value.to_owned());
        if !arg.option() {
            o.words.push(value.to_owned());
        }
        Ok(())
    }

    /// argparse's `_parse_known_args`: true when the help was printed.
    fn consume(&self, args: &[String], o: &mut Options) -> std::result::Result<bool, String> {
        let mut seen: Vec<Seen> = Vec::new();
        let mut rest = false;
        for a in args {
            seen.push(if rest {
                Seen::Word
            } else if a == "--" {
                rest = true;
                Seen::Dashes
            } else {
                self.classify(a)
            });
        }
        let pattern: String = seen.iter().map(|s| match s {
            Seen::Word => 'A',
            Seen::Dashes => '-',
            Seen::Option(_) => 'O',
        }).collect();
        let mut given: Vec<&str> = Vec::new();
        let mut positionals: Vec<&Arg> = self.args.iter().filter(|a| !a.option()).collect();
        let mut start = 0;
        let last = pattern.rfind('O');
        loop {
            let next = pattern[start..].find('O').map_or(pattern.len(), |n| start + n);
            if start != next {
                let end = self.positionals(&mut positionals, args, &pattern, start, o, &mut given)?;
                if end > start {
                    start = end;
                    if last.is_none_or(|l| start > l) {
                        break;
                    }
                    continue;
                }
            }
            if last.is_none_or(|l| start > l) {
                break;
            }
            if start < next {
                o.extras.extend(args[start..next].iter().cloned());
                start = next;
            }
            let Seen::Option(found) = &seen[start] else { unreachable!("an option at {start}") };
            if found.len() > 1 {
                let names: Vec<&str> = found.iter().map(|(_, s, _)| s.as_str()).collect();
                return Err(format!("ambiguous option: {} could match {}", args[start], names.join(", ")));
            }
            let (index, name, explicit) = found[0].clone();
            let Some(index) = index else {
                if name == "-h" || name == "--help" {
                    if let Some(v) = explicit.filter(|v| !v.is_empty() && (name == "--help" || args[start].contains('=') || v.starts_with('-'))) {
                        return Err(format!("argument -h/--help: ignored explicit argument {}", repr(&v)));
                    }
                    print!("{}", self.help);
                    return Ok(true);
                }
                o.extras.push(args[start].clone());
                start += 1;
                continue;
            };
            let arg = &self.args[index];
            given.push(arg.name);
            if let Some(value) = explicit {
                if !arg.valued {
                    return Err(format!("argument {}: ignored explicit argument {}", arg.name, repr(&value)));
                }
                self.take(arg, &value, o)?;
                start += 1;
            } else if arg.valued {
                if pattern.as_bytes().get(start + 1) != Some(&b'A') {
                    return Err(format!("argument {}: expected one argument", arg.name));
                }
                self.take(arg, &args[start + 1], o)?;
                start += 2;
            } else {
                o.values.insert(arg.name.to_owned(), String::new());
                start += 1;
            }
        }
        let end = self.positionals(&mut positionals, args, &pattern, start, o, &mut given)?;
        o.extras.extend(args[end..].iter().cloned());
        let missing: Vec<&str> =
            self.args.iter().filter(|a| a.required && !given.contains(&a.name)).map(|a| a.name).collect();
        if !missing.is_empty() {
            return Err(format!("the following arguments are required: {}", missing.join(", ")));
        }
        Ok(false)
    }

    /// argparse's `consume_positionals`: as many positionals as the words from `start` match.
    fn positionals(
        &self,
        positionals: &mut Vec<&Arg>,
        args: &[String],
        pattern: &str,
        start: usize,
        o: &mut Options,
        given: &mut Vec<&'static str>,
    ) -> std::result::Result<usize, String> {
        let counts = matched(positionals, &pattern[start..]);
        let mut at = start;
        for (arg, count) in positionals.iter().zip(&counts) {
            let words: Vec<&String> = args[at..at + count].iter().zip(&pattern.as_bytes()[at..at + count])
                .filter(|(_, p)| **p == b'A').map(|(a, _)| a).collect();
            at += count;
            given.push(arg.name);
            match words.first() {
                Some(word) => self.take(arg, word, o)?,
                None => {}
            }
        }
        positionals.drain(..counts.len());
        Ok(at)
    }
}

/// argparse's `_match_arguments_partial` for positionals of one word (`-*A-*`) or of an optional one (`-*A?-*`).
fn matched(positionals: &[&Arg], pattern: &str) -> Vec<usize> {
    let bytes = pattern.as_bytes();
    for n in (1..=positionals.len()).rev() {
        // Greedy, as the regular expression: each takes its dashes, its word if it may, and dashes after.
        let mut at = 0;
        let mut counts = Vec::new();
        let mut fits = true;
        for (i, arg) in positionals[..n].iter().enumerate() {
            let from = at;
            while bytes.get(at) == Some(&b'-') {
                at += 1;
            }
            if bytes.get(at) == Some(&b'A') {
                // An optional word is left to a later positional that needs it, as backtracking would.
                let later_need = positionals[i + 1..n].iter().filter(|a| a.required).count();
                let words_left = bytes[at..].iter().take_while(|b| **b != b'O').filter(|b| **b == b'A').count();
                if arg.required || words_left > later_need {
                    at += 1;
                }
            } else if arg.required {
                fits = false;
                break;
            }
            while bytes.get(at) == Some(&b'-') {
                at += 1;
            }
            counts.push(at - from);
        }
        if !fits {
            continue;
        }
        if at < bytes.len() && bytes[at] == b'O' {
            while counts.last() == Some(&0) {
                counts.pop();
            }
        }
        return counts;
    }
    Vec::new()
}

/// difflib's `get_close_matches(word, possibilities, 1)`: the most alike at a ratio of 0.6 or more.
pub fn closest(word: &str, possibilities: &[String]) -> Option<String> {
    let mut best: Option<(f64, &String)> = None;
    for p in possibilities {
        let score = ratio(word, p);
        if score >= 0.6 && best.is_none_or(|(s, b)| score > s || (score == s && p > b)) {
            best = Some((score, p));
        }
    }
    best.map(|(_, p)| p.clone())
}

/// difflib's `SequenceMatcher(None, b=word… a=possibility).ratio()`: twice the matched characters over all of them.
fn ratio(word: &str, possibility: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (possibility.chars().collect(), word.chars().collect());
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    2.0 * blocks(&a, &b, (0, a.len()), (0, b.len())) as f64 / total as f64
}

/// The characters of the longest common blocks, found as difflib does: the longest first (earliest in `a`, then
/// in `b`), then the same on each side of it.
fn blocks(a: &[char], b: &[char], (alo, ahi): (usize, usize), (blo, bhi): (usize, usize)) -> usize {
    let (mut besti, mut bestj, mut best) = (alo, blo, 0);
    let mut lengths = vec![0usize; b.len() + 1];
    for i in alo..ahi {
        let mut next = vec![0usize; b.len() + 1];
        for j in blo..bhi {
            if a[i] == b[j] {
                let k = if j > 0 { lengths[j - 1] } else { 0 } + 1;
                next[j] = k;
                if k > best {
                    (besti, bestj, best) = (i + 1 - k, j + 1 - k, k);
                }
            }
        }
        lengths = next;
    }
    if best == 0 {
        return 0;
    }
    best + blocks(a, b, (alo, besti), (blo, bestj)) + blocks(a, b, (besti + best, ahi), (bestj + best, bhi))
}

/// Python's `float` of a text.
fn python_float(text: &str) -> Option<f64> {
    let t = text.trim().replace('_', "");
    match t.to_lowercase().trim_start_matches(['+', '-']) {
        "inf" | "infinity" | "nan" => return Some(0.0),
        _ => {}
    }
    t.parse::<f64>().ok()
}

impl Options {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    pub fn number<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T, i32> {
        let Some(v) = self.get(name) else { return Ok(default) };
        v.trim().parse().map_err(|_| self.wrong(&format!("argument {name}: invalid float value: {}", repr(v))))
    }

    /// Says what is wrong as argparse's `error` did: the exit code.
    pub fn wrong(&self, why: &str) -> i32 {
        eprintln!("{}\n{}: error: {why}", self.usage, self.command);
        2
    }
}

/// `path` from the root, its links followed as far as it exists.
pub fn resolved(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let path = if text == "~" { crate::cli::home() } else { crate::cli::expanded(&text) };
    let path = std::path::absolute(&path).unwrap_or(path);
    std::fs::canonicalize(&path).unwrap_or_else(|_| match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => resolved(dir).join(name),
        _ => path,
    })
}

pub fn link(path: &Path) -> String {
    crate::cli::link(&resolved(path))
}

/// The files and folders in `dir` whose names start and end so, in order.
pub fn matching(dir: &Path, start: &str, end: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    found.retain(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.len() >= start.len() + end.len() && n.starts_with(start) && n.ends_with(end)));
    found.sort();
    found
}

/// The `metrics.json` of every run under an artifacts root, `<root>/<task>/<run>/`.
pub fn metrics(root: &Path) -> Vec<PathBuf> {
    let runs = matching(root, "", "").into_iter().flat_map(|task| matching(&task, "", ""));
    runs.map(|run| run.join("metrics.json")).filter(|m| m.is_file()).collect()
}

/// A folder of its own, gone with the value.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(dir: &Path, name: &str) -> crate::Result<Self> {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = dir.join(format!("{name}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parser() -> Parser {
        Parser::new("usage: fastX x [-h] [--a A] [--n N] [--yes] [--year Y] [word]\n\nmore\n")
            .word("word", false)
            .value("--a")
            .number("--n", Kind::Float)
            .flag("--yes")
            .choice("--year", &["1", "2"], false)
    }

    fn read(args: &[&str]) -> Result<Options, i32> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        parser().parse(&args)
    }

    #[test]
    fn options_are_read_as_argparse_did() {
        let o = read(&["--a=1=2", "word", "--yes", "--n", "-1.5"]).ok().unwrap();
        assert_eq!((o.get("--a"), o.words.as_slice(), o.has("--yes")), (Some("1=2"), &["word".to_owned()][..], true));
        assert_eq!(o.number("--n", 0.0), Ok(-1.5));
        assert_eq!(o.command, "fastX x");
        assert_eq!(read(&["--ye"]).err(), Some(2));
        assert_eq!(read(&["--yes"]).ok().map(|o| o.has("--yes")), Some(true));
        assert_eq!(read(&["-1"]).ok().map(|o| o.words), Some(vec!["-1".to_owned()]));
        let cases: [&[&str]; 9] = [&["--a"], &["--a", "--yes"], &["--z"], &["a", "b"], &["--n", "x"], &["--y"], &["--yes=1"], &["--year", "3"], &["-h"]];
        for (args, code) in cases.into_iter().zip([2, 2, 2, 2, 2, 2, 2, 2, 0]) {
            assert_eq!(read(args).err(), Some(code), "{args:?}");
        }
    }

    #[test]
    fn positionals_are_matched_as_argparse_did() {
        let p = Parser::new("usage: x [-h]\n").choice("op", &["a", "b"], true).word("pattern", false).value("--app");
        let read = |args: &[&str]| p.parse_known(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).ok().unwrap();
        for args in [&["a", "--app", "x", "p"][..], &["a", "p", "--app", "x"], &["--app", "x", "a", "p"]] {
            let o = read(args);
            assert_eq!((o.get("op"), o.get("pattern"), o.get("--app")), (Some("a"), Some("p"), Some("x")), "{args:?}");
        }
        assert_eq!(closest("-a", &["a".into(), "b".into()]).as_deref(), Some("a"));
        assert_eq!(closest("x", &["dark".into(), "light".into()]), None);
        assert_eq!(closest("hug", &["huge".into(), "hugs".into()]).as_deref(), Some("hugs"));
    }

    #[test]
    fn a_path_that_is_not_there_is_resolved_as_far_as_it_is() {
        assert_eq!(resolved(Path::new("/tmp/fast-ios-no/such.json")), Path::new("/private/tmp/fast-ios-no/such.json"));
    }
}
