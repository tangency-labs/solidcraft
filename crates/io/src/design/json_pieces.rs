//! A JSON value written out a piece at a time: the bytes `serde_json::to_vec` gives, over as many
//! calls as the caller has time for. Arrays and objects with many members, or with members that
//! are arrays or objects themselves, are opened and written a member at a time; any other value is
//! one piece.

use serde_json::Value;

/// Members past which an array or object of plain values is written a member at a time rather
/// than at once.
const WHOLE: usize = 16;

/// Whether an array or object of these `members` is written a member at a time.
fn opened<'a>(count: usize, mut members: impl Iterator<Item = &'a Value>) -> bool {
    count > WHOLE || members.any(|v| matches!(v, Value::Array(a) if !a.is_empty()) || matches!(v, Value::Object(o) if !o.is_empty()))
}

/// An array's or object's members still to write, and whether one is written already (a comma
/// goes before the next).
enum Open {
    Array(std::vec::IntoIter<Value>, bool),
    Object(serde_json::map::IntoIter, bool),
}

/// A value being written ([`JsonPieces::write_piece`]); it is taken apart as it is written.
pub(super) struct JsonPieces {
    /// The value not begun, until the first piece.
    value: Option<Value>,
    open: Vec<Open>,
}

impl JsonPieces {
    pub(super) fn new(value: Value) -> Self {
        JsonPieces { value: Some(value), open: Vec::new() }
    }

    /// Append the next piece to `out`: `false` once the whole value is written.
    pub(super) fn write_piece(&mut self, out: &mut Vec<u8>) -> serde_json::Result<bool> {
        if let Some(value) = self.value.take() {
            self.begin(value, out)?;
            return Ok(!self.open.is_empty());
        }
        let Some(open) = self.open.last_mut() else { return Ok(false) };
        let next = match open {
            Open::Array(members, first) => match members.next() {
                Some(member) => {
                    if !std::mem::replace(first, false) {
                        out.push(b',');
                    }
                    Some(member)
                }
                None => {
                    out.push(b']');
                    None
                }
            },
            Open::Object(members, first) => match members.next() {
                Some((key, member)) => {
                    if !std::mem::replace(first, false) {
                        out.push(b',');
                    }
                    serde_json::to_writer(&mut *out, &key)?;
                    out.push(b':');
                    Some(member)
                }
                None => {
                    out.push(b'}');
                    None
                }
            },
        };
        match next {
            Some(member) => self.begin(member, out)?,
            None => {
                self.open.pop();
            }
        }
        Ok(!self.open.is_empty())
    }

    /// Write `value` whole when it is small, else open it.
    fn begin(&mut self, value: Value, out: &mut Vec<u8>) -> serde_json::Result<()> {
        match value {
            Value::Array(members) if opened(members.len(), members.iter()) => {
                out.push(b'[');
                self.open.push(Open::Array(members.into_iter(), true));
            }
            Value::Object(members) if opened(members.len(), members.values()) => {
                out.push(b'{');
                self.open.push(Open::Object(members.into_iter(), true));
            }
            value => serde_json::to_writer(&mut *out, &value)?,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Written a piece at a time, a value is the bytes `to_vec` writes, nested arrays and objects
    /// of every size included.
    #[test]
    fn pieces_make_the_bytes_to_vec_writes() {
        let many: Vec<Value> = (0..40).map(|i| json!({"i": i, "f": i as f64 / 3.0, "s": format!("q\"{i}")})).collect();
        let keys: serde_json::Map<String, Value> = (0..30).map(|i| (format!("k{i:02}"), json!([i, -0.0, many.clone()]))).collect();
        for value in [json!(1), json!([]), json!({}), json!({"features": many, "keys": keys, "small": [1, 2], "text": "\u{e9}"})] {
            let mut pieces = JsonPieces::new(value.clone());
            let mut out = Vec::new();
            let mut count = 0;
            while pieces.write_piece(&mut out).unwrap() {
                count += 1;
            }
            assert_eq!(out, serde_json::to_vec(&value).unwrap(), "after {count} pieces");
        }
    }
}
