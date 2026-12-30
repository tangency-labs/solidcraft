//! The text form of an FBX file, read into the same tree as the binary one.

use super::tree::{Budget, Element, MAX_ELEMENTS, MAX_LEVELS, Value, old};
use crate::{Error, Result};

/// The version a text file names, when it is an FBX one.
pub(super) fn version(bytes: &[u8]) -> Option<u32> {
    let head = String::from_utf8_lossy(bytes.get(..bytes.len().min(4096))?);
    if !head.trim_start_matches('\u{feff}').trim_start().starts_with("; FBX") && !head.contains("FBXHeaderExtension:") {
        return None;
    }
    let after = head.split("FBXVersion:").nth(1)?;
    after.trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    elements: usize,
    /// What its values may still take, as in the binary form.
    budget: Budget,
}

fn wrong(at: usize) -> Error {
    Error::Invalid(format!("the FBX text can't be read near byte {at}"))
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// Past spaces and comments, and past line ends when `lines`.
    fn skip(&mut self, lines: bool) {
        while let Some(c) = self.peek() {
            match c {
                b'\n' | b'\r' if !lines => break,
                b';' => {
                    while self.peek().is_some_and(|c| c != b'\n') {
                        self.at += 1;
                    }
                }
                c if c.is_ascii_whitespace() => self.at += 1,
                _ => break,
            }
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == Some(c);
        self.at += usize::from(hit);
        hit
    }

    fn word(&mut self) -> &str {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-' | b'.' | b'|')) {
            self.at += 1;
        }
        std::str::from_utf8(self.bytes.get(start..self.at).unwrap_or_default()).unwrap_or_default()
    }

    fn text(&mut self) -> Result<Vec<u8>> {
        let start = self.at;
        while self.peek().is_some_and(|c| c != b'"') {
            self.at += 1;
        }
        let raw = self.bytes.get(start..self.at).unwrap_or_default();
        if !self.eat(b'"') {
            return Err(wrong(start));
        }
        if !raw.contains(&b'&') {
            return Ok(raw.to_vec());
        }
        Ok(String::from_utf8_lossy(raw).replace("&quot;", "\"").replace("&lf;", "\n").replace("&cr;", "\r").replace("&amp;", "&").into_bytes())
    }

    fn value(&mut self) -> Result<Value> {
        let start = self.at;
        if self.eat(b'"') {
            return Ok(Value::Text(self.text()?));
        }
        let word = self.word();
        if let Ok(n) = word.parse::<i64>() {
            return Ok(Value::Int(n));
        }
        // A word such as `nan` or `inf` is no number of a mesh; the scene's check refuses it.
        if word.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
            && let Ok(x) = word.parse::<f64>()
        {
            return Ok(Value::Real(x));
        }
        if word.is_empty() {
            return Err(wrong(start));
        }
        Ok(Value::Text(word.as_bytes().to_vec()))
    }

    fn list(&mut self, level: usize) -> Result<Vec<Element>> {
        if level > MAX_LEVELS {
            return Err(Error::Limit("the FBX file is nested too deeply".into()));
        }
        let mut out = Vec::new();
        loop {
            self.skip(true);
            match self.peek() {
                None if level == 0 => return Ok(out),
                Some(b'}') if level > 0 => {
                    self.at += 1;
                    return Ok(out);
                }
                None | Some(b'}') => return Err(wrong(self.at)),
                _ => {}
            }
            let start = self.at;
            let name = self.word().to_string();
            self.skip(false);
            self.elements += 1;
            if name.is_empty() || !self.eat(b':') || self.elements > MAX_ELEMENTS {
                return Err(wrong(start));
            }
            out.push(self.element(name, level)?);
        }
    }

    /// The numbers of `*24 { a: 1,2,... }`, from after its brace, as one array: whole numbers when
    /// all of them are.
    fn numbers(&mut self) -> Result<Value> {
        let (mut whole, mut real): (Vec<i64>, Vec<f64>) = (Vec::new(), Vec::new());
        self.skip(true);
        if self.eat(b'}') {
            return Ok(Value::Ints(whole));
        }
        let start = self.at;
        let named = !self.word().is_empty();
        self.skip(false);
        if !named || !self.eat(b':') {
            return Err(wrong(start));
        }
        let mut more = true;
        loop {
            self.skip(true);
            if self.eat(b'}') {
                return Ok(if real.is_empty() { Value::Ints(whole) } else { Value::Reals(real) });
            }
            if self.eat(b',') {
                more = true;
                continue;
            }
            if !std::mem::take(&mut more) {
                return Err(wrong(self.at));
            }
            self.budget.take::<f64>(1)?;
            match self.value()? {
                Value::Int(n) if real.is_empty() => whole.push(n),
                value => {
                    if real.is_empty() {
                        self.budget.take::<f64>(whole.len())?;
                        real = std::mem::take(&mut whole).into_iter().map(|n| n as f64).collect();
                    }
                    real.push(value.real().unwrap_or(f64::NAN));
                }
            }
        }
    }

    fn element(&mut self, name: String, level: usize) -> Result<Element> {
        let mut element = Element { name, ..Default::default() };
        self.skip(false);
        // `*24 { a: 1,2,... }` is an array of 24 numbers.
        if self.eat(b'*') {
            self.word();
            self.skip(true);
            if !self.eat(b'{') {
                return Err(wrong(self.at));
            }
            element.values.push(self.numbers()?);
            return Ok(element);
        }
        let mut more = true;
        loop {
            self.skip(false);
            match self.peek() {
                Some(b'{') => {
                    self.at += 1;
                    element.children = self.list(level + 1)?;
                    return Ok(element);
                }
                Some(b',') => {
                    self.at += 1;
                    more = true;
                    // A list goes on over line ends after a comma.
                    self.skip(true);
                }
                None | Some(b'\n' | b'\r' | b'}') => return Ok(element),
                Some(_) if more => {
                    self.budget.take::<Value>(1)?;
                    element.values.push(self.value()?);
                    more = false;
                }
                Some(_) => return Err(wrong(self.at)),
            }
        }
    }
}

pub(super) fn read(bytes: &[u8]) -> Result<(u32, Element)> {
    let version = version(bytes).ok_or_else(|| Error::Invalid("not an FBX file".into()))?;
    if version < 7000 {
        return Err(old(version));
    }
    let mut r = Reader { bytes: bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes), at: 0, elements: 0, budget: Budget::new() };
    Ok((version, Element { children: r.list(0)?, ..Default::default() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the text's values take in memory counts, not what they take in the file.
    #[test]
    fn values_stay_within_what_they_may_take() {
        let read = |text: &str, budget: usize| {
            let mut r = Reader { bytes: text.as_bytes(), at: 0, elements: 0, budget: Budget::of(budget) };
            r.list(0).map(|list| list.into_iter().flat_map(|e| e.values).collect::<Vec<_>>())
        };
        let array = "V: *4 {\n\ta: 1,2,3,\n4\n}\n";
        assert_eq!(read(array, 32).unwrap(), [Value::Ints(vec![1, 2, 3, 4])]);
        assert!(matches!(read(array, 31), Err(Error::Limit(_))));
        assert_eq!(read("V: *2 {\n\ta: 1,2.5\n}\n", 24).unwrap(), [Value::Reals(vec![1.0, 2.5])]);
        assert_eq!(read("V: *0 {\n\ta: \n}\nW: *0 {\n}\n", 0).unwrap(), [Value::Ints(vec![]), Value::Ints(vec![])]);
        let values = "P: 1,2\n";
        assert_eq!(read(values, 2 * size_of::<Value>()).unwrap().len(), 2);
        assert!(matches!(read(values, size_of::<Value>()), Err(Error::Limit(_))));
        assert!(read("V: *2 {\n\ta: 1 2\n}\n", 100).is_err(), "no comma");
    }
}
