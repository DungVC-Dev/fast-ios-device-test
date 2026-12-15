//! A small argparse for the commands whose options repeat (`action="append"`) or take any number of words.

use std::collections::HashMap;

/// The options of one command: each `--name`, and whether it takes a value.
pub struct Spec {
    pub usage: &'static str,
    pub help: &'static str,
    pub options: &'static [(&'static str, bool)],
}

#[derive(Default, Debug)]
pub struct Parsed {
    /// Every value an option was given, in order.
    values: HashMap<&'static str, Vec<String>>,
    /// The words that were not options.
    pub words: Vec<String>,
}

impl Parsed {
    pub fn all(&self, name: &str) -> &[String] {
        self.values.get(name).map_or(&[], Vec::as_slice)
    }

    /// The last value given, as argparse's `store` keeps it.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.all(name).last().map(String::as_str)
    }

    pub fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }
}

impl Spec {
    fn program(&self) -> &str {
        self.usage.trim_start_matches("usage: ").split(" [").next().unwrap_or_default()
    }

    /// argparse's error: the usage, then what went wrong; exit code 2.
    pub fn wrong(&self, why: &str) -> i32 {
        eprintln!("{}\n{}: error: {why}", self.usage, self.program());
        2
    }

    /// The option `arg` names: itself, or the one option it starts (as argparse allowed abbreviations).
    fn option(&self, arg: &str) -> Result<Option<(&'static str, bool)>, String> {
        if let Some(found) = self.options.iter().find(|(n, _)| *n == arg) {
            return Ok(Some(*found));
        }
        let found: Vec<_> = self.options.iter().filter(|(n, _)| n.starts_with(arg)).collect();
        match found.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(**one)),
            many => {
                let names: Vec<&str> = many.iter().map(|(n, _)| *n).collect();
                Err(format!("ambiguous option: {arg} could match {}", names.join(", ")))
            }
        }
    }

    /// Reads `args`; `Err` is the exit code after argparse's message (0 after the help).
    pub fn parse(&self, args: &[String]) -> Result<Parsed, i32> {
        let mut parsed = Parsed::default();
        let mut unknown = Vec::new();
        let mut at = 0;
        let mut rest = false;
        while at < args.len() {
            let arg = &args[at];
            at += 1;
            if rest || !arg.starts_with('-') || arg == "-" || arg[1..].starts_with(|c: char| c.is_ascii_digit()) {
                parsed.words.push(arg.clone());
                continue;
            }
            if arg == "--" {
                rest = true;
                continue;
            }
            if arg == "-h" || arg == "--help" {
                print!("{}", self.help);
                return Err(0);
            }
            let (name, explicit) = arg.split_once('=').map_or((arg.as_str(), None), |(n, v)| (n, Some(v.to_owned())));
            let (name, valued) = match self.option(name) {
                Ok(Some(found)) => found,
                Ok(None) => {
                    unknown.push(arg.clone());
                    continue;
                }
                Err(why) => return Err(self.wrong(&why)),
            };
            let value = match (valued, explicit) {
                (false, Some(v)) => return Err(self.wrong(&format!("argument {name}: ignored explicit argument '{v}'"))),
                (false, None) => String::new(),
                (true, Some(v)) => v,
                (true, None) => match args.get(at) {
                    Some(v) if !v.starts_with('-') || v.len() == 1 || v[1..].starts_with(|c: char| c.is_ascii_digit()) => {
                        at += 1;
                        v.clone()
                    }
                    _ => return Err(self.wrong(&format!("argument {name}: expected one argument"))),
                },
            };
            parsed.values.entry(name).or_default().push(value);
        }
        if !unknown.is_empty() {
            return Err(self.wrong(&format!("unrecognized arguments: {}", unknown.join(" "))));
        }
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: Spec = Spec {
        usage: "usage: prog x [-h] [--name NAME] [--yes]",
        help: "usage: prog x\n",
        options: &[("--name", true), ("--names-too", true), ("--yes", false)],
    };

    fn parse(args: &[&str]) -> Result<Parsed, i32> {
        SPEC.parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn options_repeat_and_words_are_kept() {
        let p = parse(&["a", "--name", "1", "--name=2", "--y", "b", "--", "--yes"]).unwrap();
        assert_eq!(p.all("--name"), ["1", "2"]);
        assert_eq!(p.get("--name"), Some("2"));
        assert!(p.has("--yes"));
        assert_eq!(p.words, ["a", "b", "--yes"]);
        for wrong in [&["--nam", "x"][..], &["--name"], &["--zzz"], &["--yes=1"], &["--name", "--yes"]] {
            assert_eq!(parse(wrong).err(), Some(2), "{wrong:?}");
        }
        assert_eq!(parse(&["-h"]).err(), Some(0));
    }
}
