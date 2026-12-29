// Written for solidcorex. Apache-2.0.
//! The reader: one pass over the bytes, caps before allocation (see the module docs of
//! [`native`](super)).

use super::error::{DecodeCause, DecodeError};
use super::value::{Object, Value};
use super::{Limits, MAGIC, MAX_FLOAT};

/// The fewest bytes an array item takes: its tag.
const ITEM_BYTES: usize = 1;
/// The fewest bytes an object entry takes: its key's length and its value's tag.
const ENTRY_BYTES: usize = 5;

/// The whole file: size, magic, one value, nothing after it.
pub(super) fn file(bytes: &[u8], limits: &Limits) -> Result<Value, DecodeError> {
    if bytes.len() > limits.bytes {
        return Err(DecodeError::new(
            0,
            DecodeCause::TooLarge {
                bytes: bytes.len(),
                limit: limits.bytes,
            },
        ));
    }
    magic(bytes)?;
    let mut r = Reader {
        bytes,
        pos: MAGIC.len(),
        limits,
        values_left: limits.values,
        owed_bytes: 0,
        owed_values: 0,
    };
    let value = r.value(0)?;
    if r.pos == bytes.len() {
        Ok(value)
    } else {
        Err(DecodeError::new(r.pos, DecodeCause::Trailing))
    }
}

/// `SCBREP05`, or the cause: not a body file, another version, or too short to say.
fn magic(bytes: &[u8]) -> Result<(), DecodeError> {
    let (family, version) = MAGIC.split_at(6);
    let head = bytes.get(..6).unwrap_or(bytes);
    if !family.starts_with(head) {
        return Err(DecodeError::new(0, DecodeCause::NotNative));
    }
    match bytes.get(6..8) {
        Some(found) if found == version => Ok(()),
        Some(&[a, b]) => Err(DecodeError::new(6, DecodeCause::Version { found: [a, b] })),
        _ => Err(DecodeError::new(0, DecodeCause::Truncated)),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    limits: &'a Limits,
    /// Values the file may still hold.
    values_left: usize,
    /// Bytes owed to the entries of open collections not yet started: the least they take.
    owed_bytes: usize,
    /// Values owed to the same entries: one each.
    owed_values: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    /// The next `n` bytes, or [`DecodeCause::Truncated`] at their start.
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let end = self.pos.checked_add(n);
        let chunk = end
            .and_then(|end| self.bytes.get(self.pos..end))
            .ok_or_else(|| DecodeError::new(self.pos, DecodeCause::Truncated))?;
        self.pos += n;
        Ok(chunk)
    }

    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let chunk = self
            .bytes
            .get(self.pos..)
            .and_then(<[u8]>::first_chunk::<N>)
            .ok_or_else(|| DecodeError::new(self.pos, DecodeCause::Truncated))?;
        self.pos += N;
        Ok(*chunk)
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        self.fixed().map(u32::from_le_bytes)
    }

    fn value(&mut self, depth: usize) -> Result<Value, DecodeError> {
        let at = self.pos;
        if depth > self.limits.depth {
            return Err(DecodeError::new(
                at,
                DecodeCause::TooDeep {
                    limit: self.limits.depth,
                },
            ));
        }
        self.values_left = self.values_left.checked_sub(1).ok_or_else(|| {
            DecodeError::new(
                at,
                DecodeCause::TooManyValues {
                    limit: self.limits.values,
                },
            )
        })?;
        let [tag] = self.fixed()?;
        Ok(match tag {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => {
                let n = i64::from_le_bytes(self.fixed()?);
                if n >= 0 {
                    return Err(DecodeError::new(at, DecodeCause::NonCanonical));
                }
                Value::Negative(n)
            }
            4 => Value::Unsigned(u64::from_le_bytes(self.fixed()?)),
            5 => {
                let x = f64::from_le_bytes(self.fixed()?);
                if !x.is_finite() {
                    return Err(DecodeError::new(at, DecodeCause::NonFinite));
                }
                if x.abs() > MAX_FLOAT {
                    return Err(DecodeError::new(at, DecodeCause::FloatTooLarge));
                }
                Value::Float(x)
            }
            6 => Value::Text(self.text()?),
            7 => self.array(depth)?,
            8 => self.object(depth)?,
            found => return Err(DecodeError::new(at, DecodeCause::UnknownTag { found })),
        })
    }

    /// A text: its length checked against the cap and the bytes left before it is copied.
    fn text(&mut self) -> Result<String, DecodeError> {
        let at = self.pos;
        let len = self.u32()?;
        if len as usize > self.limits.text_bytes {
            return Err(DecodeError::new(
                at,
                DecodeCause::TextTooLong {
                    len,
                    limit: self.limits.text_bytes,
                },
            ));
        }
        let raw = self.take(len as usize)?;
        match core::str::from_utf8(raw) {
            Ok(s) => Ok(s.to_owned()),
            Err(_) => Err(DecodeError::new(at, DecodeCause::NotUtf8)),
        }
    }

    /// A collection's count, checked before anything is allocated: against the item cap, the
    /// values left after those owed, and the bytes left after those owed (`least` bytes per
    /// entry). The entries are then owed.
    fn count(&mut self, least: usize) -> Result<usize, DecodeError> {
        let at = self.pos;
        let count = self.u32()?;
        let n = count as usize;
        if n > self.limits.items {
            return Err(DecodeError::new(
                at,
                DecodeCause::TooManyItems {
                    count,
                    limit: self.limits.items,
                },
            ));
        }
        if n > self.values_left.saturating_sub(self.owed_values) {
            return Err(DecodeError::new(
                at,
                DecodeCause::TooManyValues {
                    limit: self.limits.values,
                },
            ));
        }
        let need = n.saturating_mul(least);
        if need > self.remaining().saturating_sub(self.owed_bytes) {
            return Err(DecodeError::new(at, DecodeCause::Truncated));
        }
        self.owed_bytes += need;
        self.owed_values += n;
        Ok(n)
    }

    /// An entry of an open collection starts: what it owed is now its own to read.
    fn start(&mut self, least: usize) {
        self.owed_bytes -= least;
        self.owed_values -= 1;
    }

    fn array(&mut self, depth: usize) -> Result<Value, DecodeError> {
        let n = self.count(ITEM_BYTES)?;
        let mut items = Vec::with_capacity(n);
        for _ in 0..n {
            self.start(ITEM_BYTES);
            items.push(self.value(depth + 1)?);
        }
        Ok(Value::Array(items))
    }

    fn object(&mut self, depth: usize) -> Result<Value, DecodeError> {
        let n = self.count(ENTRY_BYTES)?;
        let mut entries: Vec<(String, Value)> = Vec::with_capacity(n);
        for _ in 0..n {
            self.start(ENTRY_BYTES);
            let at = self.pos;
            let key = self.text()?;
            if let Some((last, _)) = entries.last() {
                match key.as_str().cmp(last.as_str()) {
                    core::cmp::Ordering::Greater => {}
                    core::cmp::Ordering::Equal => {
                        return Err(DecodeError::new(at, DecodeCause::DuplicateKey));
                    }
                    core::cmp::Ordering::Less => {
                        return Err(DecodeError::new(at, DecodeCause::KeyOrder));
                    }
                }
            }
            let value = self.value(depth + 1)?;
            entries.push((key, value));
        }
        Ok(Value::Object(Object::from_sorted(entries)))
    }
}
