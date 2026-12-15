//! JSON read as Python's `json.loads` read it: the same values, and on a mistake the same message.

use serde_json::Value;

/// `text` as a value, or what Python's `JSONDecodeError` said of it.
pub fn loads(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| error(text).unwrap_or_else(|| e.to_string()))
}

/// What Python's decoder says of `text`, or `None` if it reads it.
pub fn error(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut s = Scanner { chars: &chars, at: 0 };
    let failure = s.document().err()?;
    let (message, pos) = failure;
    let line = chars[..pos].iter().filter(|c| **c == '\n').count() + 1;
    let column = match chars[..pos].iter().rposition(|c| *c == '\n') {
        Some(n) => pos - n,
        None => pos + 1,
    };
    Some(format!("{message}: line {line} column {column} (char {pos})"))
}

struct Scanner<'a> {
    chars: &'a [char],
    at: usize,
}

type Step = Result<(), (String, usize)>;

fn wrong(message: &str, at: usize) -> Step {
    Err((message.to_owned(), at))
}

impl Scanner<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.at += 1;
        }
    }

    fn document(&mut self) -> Step {
        self.space();
        self.value()?;
        self.space();
        if self.at != self.chars.len() {
            return wrong("Extra data", self.at);
        }
        Ok(())
    }

    fn word(&mut self, word: &str) -> bool {
        let w: Vec<char> = word.chars().collect();
        if self.chars[self.at..].starts_with(&w) {
            self.at += w.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self) -> Step {
        match self.peek() {
            Some('"') => {
                self.at += 1;
                self.string()
            }
            Some('{') => {
                self.at += 1;
                self.object()
            }
            Some('[') => {
                self.at += 1;
                self.array()
            }
            _ if ["null", "true", "false", "NaN", "Infinity", "-Infinity"].iter().any(|w| self.word(w)) => Ok(()),
            _ if self.number() => Ok(()),
            _ => wrong("Expecting value", self.at),
        }
    }

    /// Python's NUMBER_RE: `(-?(?:0|[1-9][0-9]*))(\.[0-9]+)?([eE][-+]?[0-9]+)?`.
    fn number(&mut self) -> bool {
        let start = self.at;
        let mut i = self.at;
        let digit = |i: usize| self.chars.get(i).is_some_and(char::is_ascii_digit);
        if self.chars.get(i) == Some(&'-') {
            i += 1;
        }
        match self.chars.get(i) {
            Some('0') => i += 1,
            Some('1'..='9') => {
                while digit(i) {
                    i += 1;
                }
            }
            _ => return false,
        }
        if self.chars.get(i) == Some(&'.') && digit(i + 1) {
            i += 1;
            while digit(i) {
                i += 1;
            }
        }
        if matches!(self.chars.get(i), Some('e' | 'E')) {
            let mut j = i + 1;
            if matches!(self.chars.get(j), Some('+' | '-')) {
                j += 1;
            }
            if digit(j) {
                while digit(j) {
                    j += 1;
                }
                i = j;
            }
        }
        self.at = i;
        i > start
    }

    fn string(&mut self) -> Step {
        let start = self.at - 1;
        loop {
            let Some(c) = self.peek() else { return wrong("Unterminated string starting at", start) };
            match c {
                '"' => {
                    self.at += 1;
                    return Ok(());
                }
                '\\' => {
                    let Some(e) = self.chars.get(self.at + 1) else { return wrong("Unterminated string starting at", start) };
                    match e {
                        '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' => self.at += 2,
                        'u' => {
                            let hex = self.chars.get(self.at + 2..self.at + 6);
                            if !hex.is_some_and(|h| h.iter().all(char::is_ascii_hexdigit)) {
                                return wrong("Invalid \\uXXXX escape", self.at + 1);
                            }
                            self.at += 6;
                        }
                        _ => return wrong("Invalid \\escape", self.at),
                    }
                }
                c if (c as u32) < 0x20 => return wrong("Invalid control character at", self.at),
                _ => self.at += 1,
            }
        }
    }

    fn object(&mut self) -> Step {
        self.space();
        if self.peek() == Some('}') {
            self.at += 1;
            return Ok(());
        }
        loop {
            if self.peek() != Some('"') {
                return wrong("Expecting property name enclosed in double quotes", self.at);
            }
            self.at += 1;
            self.string()?;
            self.space();
            if self.peek() != Some(':') {
                return wrong("Expecting ':' delimiter", self.at);
            }
            self.at += 1;
            self.space();
            self.value()?;
            self.space();
            match self.peek() {
                Some('}') => {
                    self.at += 1;
                    return Ok(());
                }
                Some(',') => {
                    let comma = self.at;
                    self.at += 1;
                    self.space();
                    if self.peek() == Some('}') {
                        return wrong("Illegal trailing comma before end of object", comma);
                    }
                }
                _ => return wrong("Expecting ',' delimiter", self.at),
            }
        }
    }

    fn array(&mut self) -> Step {
        self.space();
        if self.peek() == Some(']') {
            self.at += 1;
            return Ok(());
        }
        loop {
            self.value()?;
            self.space();
            match self.peek() {
                Some(']') => {
                    self.at += 1;
                    return Ok(());
                }
                Some(',') => {
                    let comma = self.at;
                    self.at += 1;
                    self.space();
                    if self.peek() == Some(']') {
                        return wrong("Illegal trailing comma before end of array", comma);
                    }
                }
                _ => return wrong("Expecting ',' delimiter", self.at),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistakes_are_named_as_python_named_them() {
        let cases = [
            ("", "Expecting value: line 1 column 1 (char 0)"),
            ("{\"a\": 1,}", "Illegal trailing comma before end of object: line 1 column 8 (char 7)"),
            ("[1 2]", "Expecting ',' delimiter: line 1 column 4 (char 3)"),
            ("{a: 1}", "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"),
            ("{\"a\" 1}", "Expecting ':' delimiter: line 1 column 6 (char 5)"),
            ("{}\n x", "Extra data: line 2 column 2 (char 4)"),
            ("\"é", "Unterminated string starting at: line 1 column 1 (char 0)"),
            ("[\"\\q\"]", "Invalid \\escape: line 1 column 3 (char 2)"),
            ("tru", "Expecting value: line 1 column 1 (char 0)"),
        ];
        for (text, said) in cases {
            assert_eq!(error(text).as_deref(), Some(said), "{text:?}");
        }
        assert_eq!(error("{\"a\": [1, -2.5e3, null]}"), None);
        assert_eq!(loads("[1]").unwrap(), serde_json::json!([1]));
    }
}
