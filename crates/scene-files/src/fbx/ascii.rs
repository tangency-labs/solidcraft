//! The text form of an FBX file, read into the same tree as the binary one.

use super::tree::{Element, MAX_ELEMENTS, MAX_LEVELS, Value, old};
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
            let inside = self.list(level + 1)?;
            let numbers = inside.into_iter().next().map(|a| a.values).unwrap_or_default();
            element.values.push(array(&numbers));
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
                    element.values.push(self.value()?);
                    more = false;
                }
                Some(_) => return Err(wrong(self.at)),
            }
        }
    }
}

/// Numbers as one array: whole numbers when all of them are.
fn array(values: &[Value]) -> Value {
    let whole: Option<Vec<i64>> = values.iter().map(|v| if let Value::Int(n) = v { Some(*n) } else { None }).collect();
    whole.map_or_else(|| Value::Reals(values.iter().map(|v| v.real().unwrap_or(f64::NAN)).collect()), Value::Ints)
}

pub(super) fn read(bytes: &[u8]) -> Result<(u32, Element)> {
    let version = version(bytes).ok_or_else(|| Error::Invalid("not an FBX file".into()))?;
    if version < 7000 {
        return Err(old(version));
    }
    let mut r = Reader { bytes: bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes), at: 0, elements: 0 };
    Ok((version, Element { children: r.list(0)?, ..Default::default() }))
}
