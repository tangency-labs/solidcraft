//! An FBX file as a tree of named elements with values, and its binary form.

use std::io::{Read, Write};

use crate::{Error, Result, limits};

pub(super) const MAGIC: &[u8] = b"Kaydara FBX Binary  \0";
/// What a binary file's end holds. The first goes with the file's id and time of creation, so the
/// three are the ones every file Blender writes has, which FBX readers are known to take.
const FOOTER_ID: [u8; 16] = [0xfa, 0xbc, 0xab, 0x09, 0xd0, 0xc8, 0xd4, 0x66, 0xb1, 0x76, 0xfb, 0x83, 0x1c, 0xf7, 0x26, 0x7e];
pub(super) const FILE_ID: [u8; 16] = [0x28, 0xb3, 0x2a, 0xeb, 0xb6, 0x24, 0xcc, 0xc2, 0xbf, 0xc8, 0xb0, 0x2a, 0xa9, 0x2b, 0xfc, 0xf1];
pub(super) const CREATED: &str = "1970-01-01 10:00:00:000";
const FOOTER_MAGIC: [u8; 16] = [0xf8, 0x5a, 0x8c, 0x6a, 0xde, 0xf5, 0xd9, 0x7e, 0xec, 0xe9, 0x0c, 0xe3, 0x75, 0x8f, 0x29, 0x0b];
/// Deepest nesting of elements and most of them in one file.
pub(super) const MAX_LEVELS: usize = 64;
pub(super) const MAX_ELEMENTS: usize = 4_000_000;
/// Arrays shorter than this many bytes are written as they are.
const COMPRESS_FROM: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Int(i64),
    /// A whole number always written in 64 bits: an object's id or a time.
    Long(i64),
    Flag(bool),
    Real(f64),
    Text(Vec<u8>),
    Raw(Vec<u8>),
    Ints(Vec<i64>),
    Reals(Vec<f64>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Element {
    pub name: String,
    pub values: Vec<Value>,
    pub children: Vec<Element>,
}

impl Value {
    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Int(n) | Value::Long(n) => Some(*n),
            Value::Flag(on) => Some((*on).into()),
            // A cast from a float saturates and takes NaN to 0.
            Value::Real(x) => Some(*x as i64),
            // The text form writes a flag as a bare letter.
            Value::Text(t) if matches!(t.as_slice(), b"T" | b"Y" | b"W") => Some(1),
            Value::Text(t) if matches!(t.as_slice(), b"F" | b"N") => Some(0),
            _ => None,
        }
    }

    pub fn real(&self) -> Option<f64> {
        match self {
            Value::Real(x) => Some(*x),
            Value::Int(n) | Value::Long(n) => Some(*n as f64),
            Value::Flag(on) => Some(f64::from(u8::from(*on))),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<String> {
        match self {
            Value::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
            _ => None,
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Text(s.as_bytes().to_vec())
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Text(s.into_bytes())
    }
}
impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Value::Int(n)
    }
}
impl From<f64> for Value {
    fn from(x: f64) -> Self {
        Value::Real(x)
    }
}
impl From<Vec<i64>> for Value {
    fn from(v: Vec<i64>) -> Self {
        Value::Ints(v)
    }
}
impl From<Vec<f64>> for Value {
    fn from(v: Vec<f64>) -> Self {
        Value::Reals(v)
    }
}

impl Element {
    pub fn new(name: &str, values: Vec<Value>) -> Self {
        Self { name: name.into(), values, children: Vec::new() }
    }

    pub fn with(mut self, children: impl IntoIterator<Item = Element>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    pub fn value(&self, at: usize) -> Option<&Value> {
        self.values.get(at)
    }

    /// The text of the first value of the child `name`.
    pub fn child_text(&self, name: &str) -> Option<String> {
        self.child(name)?.value(0)?.text()
    }

    /// The child `name`'s numbers: one array, or the values themselves.
    pub fn reals(&self, name: &str) -> Vec<f64> {
        match self.child(name).map(|c| c.values.as_slice()) {
            Some([Value::Reals(v), ..]) => v.clone(),
            Some([Value::Ints(v), ..]) => v.iter().map(|n| *n as f64).collect(),
            Some(values) => values.iter().filter_map(Value::real).collect(),
            None => Vec::new(),
        }
    }

    pub fn ints(&self, name: &str) -> Vec<i64> {
        match self.child(name).map(|c| c.values.as_slice()) {
            Some([Value::Ints(v), ..]) => v.clone(),
            Some([Value::Reals(v), ..]) => v.iter().map(|x| *x as i64).collect(),
            Some(values) => values.iter().filter_map(Value::int).collect(),
            None => Vec::new(),
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    /// Where the element that is read ends: nothing in it goes past that.
    end: usize,
    /// Element headers are 64-bit ([`WIDE`]).
    wide: bool,
    elements: usize,
    /// What its values may still take.
    budget: Budget,
}

/// The bytes a file's values may still take in memory, which are more than they take in the file.
pub(super) struct Budget(usize);

impl Budget {
    pub fn new() -> Self {
        Self(limits::MAX_BYTES)
    }

    #[cfg(test)]
    pub fn of(bytes: usize) -> Self {
        Self(bytes)
    }

    /// Takes room for `count` things of type `T` before they are read.
    pub fn take<T>(&mut self, count: usize) -> Result<()> {
        let left = count.checked_mul(size_of::<T>()).and_then(|bytes| self.0.checked_sub(bytes));
        self.0 = left.ok_or_else(|| Error::Limit("the FBX file's values are too large together".into()))?;
        Ok(())
    }
}

fn cut() -> Error {
    Error::Invalid("the FBX file ends too soon or is damaged".into())
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.end).ok_or_else(cut)?;
        let out = self.bytes.get(self.at..end).ok_or_else(cut)?;
        self.at = end;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| cut())
    }

    fn u32(&mut self) -> Result<usize> {
        Ok(u32::from_le_bytes(self.array()?) as usize)
    }

    fn size(&mut self) -> Result<usize> {
        if !self.wide {
            return self.u32();
        }
        usize::try_from(u64::from_le_bytes(self.array()?)).map_err(|_| cut())
    }

    /// An array of `N`-byte numbers, expanded when it is compressed, each kept as `f` makes it.
    fn numbers<const N: usize, T>(&mut self, f: impl Fn([u8; N]) -> T) -> Result<Vec<T>> {
        let (count, encoding, stored) = (self.u32()?, self.u32()?, self.u32()?);
        let size = count.checked_mul(N).ok_or_else(cut)?;
        self.budget.take::<T>(count)?;
        let each = |bytes: &[u8]| bytes.as_chunks::<N>().0.iter().map(|b| f(*b)).collect::<Vec<T>>();
        match encoding {
            0 => Ok(each(self.take(size)?)),
            1 => {
                // The bytes are there beside the numbers for a while.
                let before = self.budget.0;
                self.budget.take::<u8>(size)?;
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(self.take(stored)?).take(size as u64).read_to_end(&mut out).map_err(|_| cut())?;
                if out.len() != size {
                    return Err(cut());
                }
                self.budget.0 = before;
                Ok(each(&out))
            }
            _ => Err(Error::Unsupported("an FBX array packed in an unknown way".into())),
        }
    }

    fn value(&mut self) -> Result<Value> {
        let [kind] = self.array()?;
        Ok(match kind {
            b'C' | b'B' => Value::Int(i64::from(self.array::<1>()?[0])),
            b'Y' => Value::Int(i16::from_le_bytes(self.array()?).into()),
            b'I' => Value::Int(i32::from_le_bytes(self.array()?).into()),
            b'L' => Value::Int(i64::from_le_bytes(self.array()?)),
            b'F' => Value::Real(f32::from_le_bytes(self.array()?).into()),
            b'D' => Value::Real(f64::from_le_bytes(self.array()?)),
            b'S' | b'R' => {
                let n = self.u32()?;
                let bytes = self.take(n)?.to_vec();
                if kind == b'S' { Value::Text(bytes) } else { Value::Raw(bytes) }
            }
            b'f' => Value::Reals(self.numbers(|b| f32::from_le_bytes(b).into())?),
            b'd' => Value::Reals(self.numbers(f64::from_le_bytes)?),
            b'i' => Value::Ints(self.numbers(|b| i32::from_le_bytes(b).into())?),
            b'l' => Value::Ints(self.numbers(i64::from_le_bytes)?),
            b'b' | b'c' => Value::Ints(self.numbers(|[b]| i64::from(b))?),
            _ => return Err(cut()),
        })
    }

    /// The elements up to the empty one that ends a list, or up to `end`.
    fn list(&mut self, end: usize, level: usize) -> Result<Vec<Element>> {
        if level > MAX_LEVELS {
            return Err(Error::Limit("the FBX file is nested too deeply".into()));
        }
        let mut out = Vec::new();
        while self.at < end {
            let (stop, count, _) = (self.size()?, self.size()?, self.size()?);
            let [name] = self.array::<1>()?;
            let name = String::from_utf8_lossy(self.take(name.into())?).into_owned();
            if stop == 0 {
                break;
            }
            self.elements += 1;
            if stop < self.at || stop > end || self.elements > MAX_ELEMENTS {
                return Err(cut());
            }
            let mut element = Element { name, ..Default::default() };
            let outside = std::mem::replace(&mut self.end, stop);
            for _ in 0..count {
                self.budget.take::<Value>(1)?;
                element.values.push(self.value()?);
            }
            if self.at < stop {
                element.children = self.list(stop, level + 1)?;
            }
            // Whatever is left of it is not known.
            (self.at, self.end) = (stop, outside);
            out.push(element);
        }
        Ok(out)
    }
}

/// The file's version and its top elements, as children of one with no name.
pub(super) fn read(bytes: &[u8]) -> Result<(u32, Element)> {
    if !bytes.starts_with(MAGIC) {
        return super::ascii::read(bytes);
    }
    let mut r = Reader { bytes, at: MAGIC.len() + 2, end: bytes.len(), wide: false, elements: 0, budget: Budget::new() };
    let version = u32::from_le_bytes(r.array()?);
    if version < 7000 {
        return Err(old(version));
    }
    r.wide = version >= WIDE;
    let children = r.list(bytes.len(), 0)?;
    Ok((version, Element { children, ..Default::default() }))
}

/// Why a file of an older version is not read.
pub(super) fn old(version: u32) -> Error {
    Error::Unsupported(format!("an FBX file of version {}.{}; save it as FBX 7.4 (2014) or later", version / 1000, version % 1000 / 100))
}

fn write_array(out: &mut Vec<u8>, kind: u8, count: usize, bytes: &[u8]) -> Result<()> {
    let too_large = |_| Error::Limit("an FBX array is too large to write".into());
    out.push(kind);
    out.extend(u32::try_from(count).map_err(too_large)?.to_le_bytes());
    if bytes.len() < COMPRESS_FROM {
        out.extend(0u32.to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(bytes);
        return Ok(());
    }
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let packed = packed.write_all(bytes).and_then(|()| packed.finish()).map_err(|e| Error::Invalid(e.to_string()))?;
    out.extend(1u32.to_le_bytes());
    out.extend(u32::try_from(packed.len()).map_err(too_large)?.to_le_bytes());
    out.extend(packed);
    Ok(())
}

fn write_value(out: &mut Vec<u8>, value: &Value) -> Result<()> {
    match value {
        Value::Int(n) => {
            out.push(b'I');
            out.extend(i32::try_from(*n).unwrap_or(i32::MAX).to_le_bytes());
        }
        Value::Long(n) => {
            out.push(b'L');
            out.extend(n.to_le_bytes());
        }
        Value::Flag(on) => out.extend([b'C', u8::from(*on)]),
        Value::Real(x) => {
            out.push(b'D');
            out.extend(x.to_le_bytes());
        }
        Value::Text(bytes) | Value::Raw(bytes) => {
            out.push(if matches!(value, Value::Text(_)) { b'S' } else { b'R' });
            out.extend(u32::try_from(bytes.len()).map_err(|_| Error::Limit("a text or image is too large for FBX".into()))?.to_le_bytes());
            out.extend(bytes);
        }
        Value::Ints(v) => {
            let bytes: Vec<u8> = v.iter().flat_map(|&n| i32::try_from(n).unwrap_or(i32::MAX).to_le_bytes()).collect();
            write_array(out, b'i', v.len(), &bytes)?;
        }
        Value::Reals(v) => {
            let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
            write_array(out, b'd', v.len(), &bytes)?;
        }
    }
    Ok(())
}

/// The version from which an element's header counts in 64 bits.
const WIDE: u32 = 7500;

/// The size of an element's header before its name: three counts, and the name's length. An empty
/// header ends a list.
const fn header(wide: bool) -> usize {
    if wide { 25 } else { 13 }
}

fn write_element(out: &mut Vec<u8>, element: &Element, wide: bool) -> Result<()> {
    let start = out.len();
    out.resize(start + header(wide) - 1, 0);
    let counts = out.len();
    out.push(u8::try_from(element.name.len()).map_err(|_| Error::Invalid("an FBX element's name is too long".into()))?);
    out.extend(element.name.as_bytes());
    let values = out.len();
    for value in &element.values {
        write_value(out, value)?;
    }
    let length = out.len() - values;
    for child in &element.children {
        write_element(out, child, wide)?;
    }
    if !element.children.is_empty() || element.values.is_empty() {
        out.resize(out.len() + header(wide), 0);
    }
    let head = [out.len(), element.values.len(), length].map(|n| n as u64);
    if !wide && head.iter().any(|&n| u32::try_from(n).is_err()) {
        return Err(Error::Limit("the FBX file would be over 4 GB".into()));
    }
    let size = if wide { 8 } else { 4 };
    if let Some(slot) = out.get_mut(start..counts) {
        for (slot, count) in slot.chunks_exact_mut(size).zip(head) {
            slot.copy_from_slice(count.to_le_bytes().get(..size).unwrap_or_default());
        }
    }
    Ok(())
}

/// A binary file of this version with these top elements.
pub(super) fn write(version: u32, top: &[Element]) -> Result<Vec<u8>> {
    let wide = version >= WIDE;
    let mut out = MAGIC.to_vec();
    out.extend([0x1a, 0]);
    out.extend(version.to_le_bytes());
    for element in top {
        write_element(&mut out, element, wide)?;
    }
    out.resize(out.len() + header(wide), 0);
    out.extend(FOOTER_ID);
    out.extend([0; 4]);
    // To the next multiple of 16, a whole 16 when it is on one.
    out.resize(out.len() + 16 - out.len() % 16, 0);
    out.extend(version.to_le_bytes());
    out.extend([0; 120]);
    out.extend(FOOTER_MAGIC);
    Ok(out)
}
