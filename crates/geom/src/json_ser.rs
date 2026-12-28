//! Single-type compact JSON serializer and direct field writers for workspace crates.
//!
//! Standard `serde_json::Serializer<W, F>` monomorphizes `Compound<W, F>`, `serialize_field`,
//! `serialize_entry`, `collect_seq`, and `io::Write` error paths across every serialized type.
//! Routing `solidcraft_doc::json_layout` through [`JsonOutSerializer`] (a zero-sized concrete
//! serializer backed by a thread-local output buffer) eliminates per-type `io::Write`/`Formatter`
//! generics while preserving exact `serde_json` formatting (including `ryu` floats, string
//! escaping, and `serde_json::value::RawValue` fragment spans).
//!
//! Types deriving [`solidcraft_derive::SerializeJson`] emit fields directly through the
//! non-generic helpers here on the [`JsonOutSerializer`] fast path, with an automatic lossless
//! fallback through `serde_json::Value` for any other [`serde::Serializer`] (such as CBOR or
//! external `serde_json::to_string` callers).

use std::cell::RefCell;
use std::fmt::Display;
use std::io::{self, Write};
use std::ops::Range;

use serde::ser::{
    self, Error as _, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple, SerializeTupleStruct,
    SerializeTupleVariant, Serializer,
};
use serde_json::ser::{CompactFormatter, Formatter};
use serde_json::{Error, Value};

const RAW_VALUE_TOKEN: &str = "$serde_json::private::RawValue";
const REPLAY_MAX_DEPTH: usize = 128;

/// Re-exported `serde_json::Error` so crates deriving `SerializeJson` need no direct `serde_json` dep.
pub type JsonError = Error;

/// Streaming consumer for [`stream_sink_dyn`].
///
/// Receives compact JSON bytes in bounded chunks and may optionally intercept floats or numeric
/// slices directly (avoiding float-to-ASCII formatting and string re-parsing while inspecting the
/// exact in-memory values, including non-finite `NaN`/`Infinity`).
pub trait JsonSink {
    /// Receive the next chunk of compact JSON bytes.
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error>;

    /// Inspect an `f64` before formatting. Return `Ok(true)` if handled without emitting JSON text,
    /// `Ok(false)` to emit standard JSON text, or `Err` to abort immediately.
    fn on_f64(&mut self, _v: f64) -> Result<bool, Error> {
        Ok(false)
    }

    /// Inspect an `f32` before formatting. Defaults to delegating to [`Self::on_f64`].
    fn on_f32(&mut self, v: f32) -> Result<bool, Error> {
        self.on_f64(f64::from(v))
    }

    /// Inspect a whole `&[f64]` array before formatting `[...]`. Return `Ok(true)` if handled.
    fn on_f64_slice(&mut self, _slice: &[f64]) -> Result<bool, Error> {
        Ok(false)
    }

    /// Inspect a whole `&[u32]` array before formatting `[...]`. Return `Ok(true)` if handled.
    fn on_u32_slice(&mut self, _slice: &[u32]) -> Result<bool, Error> {
        Ok(false)
    }

    /// Called once after all buffered bytes have been flushed.
    fn finish(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

struct WriteSink(Box<dyn Write>);

impl JsonSink for WriteSink {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.0.write_all(bytes).map_err(Error::io)
    }

    fn finish(&mut self) -> Result<(), Error> {
        self.0.flush().map_err(Error::io)
    }
}

struct OutBuf {
    buf: Vec<u8>,
    spans: Option<Vec<Range<usize>>>,
    sink: Option<Box<dyn JsonSink>>,
    sink_err: Option<Error>,
    skip_next_unit: bool,
}

impl OutBuf {
    fn new(track_spans: bool) -> Self {
        Self { buf: Vec::new(), spans: track_spans.then(Vec::new), sink: None, sink_err: None, skip_next_unit: false }
    }

    fn new_streaming(sink: Box<dyn JsonSink>) -> Self {
        Self { buf: Vec::with_capacity(16 * 1024), spans: None, sink: Some(sink), sink_err: None, skip_next_unit: false }
    }

    fn check_aborted(&self) -> Result<(), Error> {
        if self.sink_err.is_some() { Err(Error::custom("streaming JSON sink failed")) } else { Ok(()) }
    }

    fn maybe_flush(&mut self) {
        if self.sink.is_some() && self.buf.len() >= 16 * 1024 {
            let _ = self.flush_sink();
        }
    }

    fn flush_sink(&mut self) -> Result<(), Error> {
        if let Some(sink) = self.sink.as_mut() {
            if self.sink_err.is_some() {
                self.buf.clear();
                return Err(Error::custom("streaming JSON sink failed"));
            }
            if !self.buf.is_empty()
                && let Err(err) = sink.write_bytes(&self.buf)
            {
                self.buf.clear();
                self.sink_err = Some(err);
                return Err(Error::custom("streaming JSON sink failed"));
            }
            self.buf.clear();
        }
        Ok(())
    }
}

thread_local! {
    static ACTIVE_OUT: RefCell<Vec<OutBuf>> = const { RefCell::new(Vec::new()) };
}

struct OutGuard {
    active: bool,
}

impl OutGuard {
    fn push(track_spans: bool) -> Self {
        ACTIVE_OUT.with(|s| s.borrow_mut().push(OutBuf::new(track_spans)));
        Self { active: true }
    }

    fn push_streaming(sink: Box<dyn JsonSink>) -> Self {
        ACTIVE_OUT.with(|s| s.borrow_mut().push(OutBuf::new_streaming(sink)));
        Self { active: true }
    }

    fn finish(mut self) -> OutBuf {
        self.active = false;
        ACTIVE_OUT.with(|s| s.borrow_mut().pop()).unwrap_or_else(|| OutBuf::new(false))
    }
}

impl Drop for OutGuard {
    fn drop(&mut self) {
        if self.active {
            ACTIVE_OUT.with(|s| {
                s.borrow_mut().pop();
            });
        }
    }
}

#[inline(never)]
fn with_out<R>(f: impl FnOnce(&mut OutBuf) -> R) -> Option<R> {
    ACTIVE_OUT.with(|s| {
        s.borrow_mut().last_mut().map(|o| {
            let r = f(o);
            o.maybe_flush();
            r
        })
    })
}

fn with_out_result(f: impl FnOnce(&mut OutBuf) -> Result<(), Error>) -> Result<(), Error> {
    ACTIVE_OUT.with(|s| {
        let mut stack = s.borrow_mut();
        let Some(o) = stack.last_mut() else {
            return Ok(());
        };
        o.check_aborted()?;
        let res = f(o);
        if res.is_ok() {
            o.maybe_flush();
            o.check_aborted()?;
        }
        res
    })
}

fn has_active_out() -> bool {
    ACTIVE_OUT.with(|s| !s.borrow().is_empty())
}

/// Type-erased single-method handle for serializing any `serde::Serialize` value onto the active
/// [`JsonOutSerializer`] buffer.
pub trait EmitJson {
    /// Emit this value into the active [`JsonOutSerializer`] buffer.
    fn emit_json(&self) -> Result<(), Error>;
}

impl<T: ?Sized + Serialize> EmitJson for T {
    fn emit_json(&self) -> Result<(), Error> {
        self.serialize(JsonOutSerializer)
    }
}

/// Zero-sized concrete JSON serializer backed by the active thread-local [`OutBuf`].
#[derive(Clone, Copy)]
pub struct JsonOutSerializer;

/// Serialize `value` to compact JSON bytes.
#[inline(never)]
pub fn to_compact_bytes_dyn(value: &dyn EmitJson) -> Result<Vec<u8>, Error> {
    let guard = OutGuard::push(false);
    value.emit_json()?;
    Ok(guard.finish().buf)
}

/// Serialize `value` to compact JSON bytes while recording raw fragment byte spans.
#[inline(never)]
pub fn to_compact_with_spans_dyn(value: &dyn EmitJson) -> Result<(Vec<u8>, Vec<Range<usize>>), Error> {
    let guard = OutGuard::push(true);
    value.emit_json()?;
    let out = guard.finish();
    Ok((out.buf, out.spans.unwrap_or_default()))
}

/// Serialize `value` to compact JSON text.
#[inline(never)]
pub fn to_compact_json_dyn(value: &dyn EmitJson) -> Result<String, Error> {
    let bytes = to_compact_bytes_dyn(value)?;
    String::from_utf8(bytes).map_err(|why| Error::io(io::Error::other(why)))
}

/// Stream compact JSON for `value` into `sink` in bounded chunks without buffering the full
/// serialized document in memory.
#[inline(never)]
pub fn stream_compact_dyn(sink: Box<dyn Write>, value: &dyn EmitJson) -> Result<(), Error> {
    stream_sink_dyn(Box::new(WriteSink(sink)), value)
}

/// Stream compact JSON for `value` into a [`JsonSink`] in bounded chunks, allowing direct
/// interception of floats and numeric slices and immediate early abort on sink errors.
#[inline(never)]
pub fn stream_sink_dyn(sink: Box<dyn JsonSink>, value: &dyn EmitJson) -> Result<(), Error> {
    let guard = OutGuard::push_streaming(sink);
    let res = value.emit_json();
    let mut out = guard.finish();
    if let Some(err) = out.sink_err.take() {
        return Err(err);
    }
    res?;
    if out.flush_sink().is_err()
        && let Some(err) = out.sink_err.take()
    {
        return Err(err);
    }
    if let Some(mut sink) = out.sink.take() {
        sink.finish()?;
    }
    Ok(())
}

/// Serialize `value` into a `serde_json::Value` through the canonical compact serializer.
#[inline(never)]
pub fn to_json_value_dyn(value: &dyn EmitJson) -> Result<Value, Error> {
    let bytes = to_compact_bytes_dyn(value)?;
    let text = std::str::from_utf8(&bytes).map_err(|why| Error::io(io::Error::new(io::ErrorKind::InvalidData, why)))?;
    serde_json::from_str(text)
}

// ---------------------------------------------------------------------------
// Non-generic primitive & framing writers (shared by JsonOutSerializer & SerializeJson)
// ---------------------------------------------------------------------------

/// Append pre-formatted valid JSON bytes to the active buffer.
#[inline(never)]
pub fn write_raw_bytes(bytes: &[u8]) {
    let _ = with_out(|o| o.buf.extend_from_slice(bytes));
}

/// Open a JSON object (`{`).
#[inline(never)]
pub fn begin_obj() {
    let _ = with_out(|o| o.buf.push(b'{'));
}

/// Close a JSON object (`}`).
#[inline(never)]
pub fn end_obj() {
    let _ = with_out(|o| o.buf.push(b'}'));
}

/// Open a JSON array (`[`).
#[inline(never)]
pub fn begin_arr() {
    let _ = with_out(|o| o.buf.push(b'['));
}

/// Close a JSON array (`]`).
#[inline(never)]
pub fn end_arr() {
    let _ = with_out(|o| o.buf.push(b']'));
}

/// Emit a comma separator between array/map/struct items when `!*first`.
#[inline(never)]
pub fn seq_sep(first: &mut bool) {
    if *first {
        *first = false;
    } else {
        let _ = with_out(|o| o.buf.push(b','));
    }
}

/// Append a comma byte (`,`) to the active buffer.
#[inline(never)]
pub fn write_comma() {
    let _ = with_out(|o| o.buf.push(b','));
}

/// Append a colon byte (`:`) to the active buffer.
#[inline(never)]
pub fn write_colon() {
    let _ = with_out(|o| o.buf.push(b':'));
}

/// Emit an optional comma and pre-escaped `b"\"key\":"` bytes.
#[inline(never)]
pub fn field_key_raw(first: &mut bool, key_colon: &[u8]) {
    let _ = with_out(|o| {
        if *first {
            *first = false;
        } else {
            o.buf.push(b',');
        }
        o.buf.extend_from_slice(key_colon);
    });
}

/// Emit an optional comma and an escaped JSON object key followed by `:`.
#[inline(never)]
pub fn field_key_str(first: &mut bool, key: &str) {
    let _ = with_out(|o| {
        if *first {
            *first = false;
        } else {
            o.buf.push(b',');
        }
        let _ = serde_json::to_writer(&mut o.buf, key);
        o.buf.push(b':');
    });
}

/// Emit a boolean literal (`true` / `false`).
#[inline(never)]
pub fn write_bool(v: bool) {
    write_raw_bytes(if v { b"true" } else { b"false" });
}

/// Emit a JSON `null` literal.
#[inline(never)]
pub fn write_null() {
    write_raw_bytes(b"null");
}

fn push_u64(buf: &mut Vec<u8>, mut v: u64) {
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    buf.extend_from_slice(&tmp[i..]);
}

fn push_i64(buf: &mut Vec<u8>, v: i64) {
    if v < 0 {
        buf.push(b'-');
    }
    push_u64(buf, v.unsigned_abs());
}

fn push_u128(buf: &mut Vec<u8>, mut v: u128) {
    let mut tmp = [0u8; 39];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    buf.extend_from_slice(&tmp[i..]);
}

fn push_i128(buf: &mut Vec<u8>, v: i128) {
    if v < 0 {
        buf.push(b'-');
    }
    push_u128(buf, v.unsigned_abs());
}

/// Emit a signed 64-bit integer.
#[inline(never)]
pub fn write_i64(v: i64) {
    let _ = with_out(|o| push_i64(&mut o.buf, v));
}

/// Emit an unsigned 64-bit integer.
#[inline(never)]
pub fn write_u64(v: u64) {
    let _ = with_out(|o| push_u64(&mut o.buf, v));
}

/// Emit a signed 128-bit integer.
#[inline(never)]
pub fn write_i128(v: i128) {
    let _ = with_out(|o| push_i128(&mut o.buf, v));
}

/// Emit an unsigned 128-bit integer.
#[inline(never)]
pub fn write_u128(v: u128) {
    let _ = with_out(|o| push_u128(&mut o.buf, v));
}

fn push_f32(buf: &mut Vec<u8>, v: f32) {
    if v.is_finite() {
        let _ = CompactFormatter.write_f32(buf, v);
    } else {
        buf.extend_from_slice(b"null");
    }
}

fn push_f64(buf: &mut Vec<u8>, v: f64) {
    if v.is_finite() {
        let _ = CompactFormatter.write_f64(buf, v);
    } else {
        buf.extend_from_slice(b"null");
    }
}

/// Emit an `f32` matching `serde_json` (`null` if non-finite, `CompactFormatter` otherwise),
/// notifying any active [`JsonSink`] before conversion so validation sinks see non-finite values.
#[inline(never)]
pub fn write_f32(v: f32) -> Result<(), Error> {
    with_out_result(|o| {
        if o.sink.is_some() {
            o.flush_sink()?;
            if let Some(sink) = o.sink.as_mut() {
                match sink.on_f32(v) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(err) => {
                        o.sink_err = Some(err);
                        return Err(Error::custom("streaming JSON sink failed"));
                    }
                }
            }
        }
        push_f32(&mut o.buf, v);
        Ok(())
    })
}

/// Emit an `f64` matching `serde_json` (`null` if non-finite, `CompactFormatter` otherwise),
/// notifying any active [`JsonSink`] before conversion so validation sinks see non-finite values.
#[inline(never)]
pub fn write_f64(v: f64) -> Result<(), Error> {
    with_out_result(|o| {
        if o.sink.is_some() {
            o.flush_sink()?;
            if let Some(sink) = o.sink.as_mut() {
                match sink.on_f64(v) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(err) => {
                        o.sink_err = Some(err);
                        return Err(Error::custom("streaming JSON sink failed"));
                    }
                }
            }
        }
        push_f64(&mut o.buf, v);
        Ok(())
    })
}

/// Emit an entire `&[f64]` JSON array with a single buffer borrow (and direct [`JsonSink`] fast
/// path when streaming).
#[inline(never)]
pub fn write_f64_slice(slice: &[f64]) -> Result<(), Error> {
    with_out_result(|o| {
        if o.sink.is_some() {
            o.flush_sink()?;
            if let Some(sink) = o.sink.as_mut() {
                match sink.on_f64_slice(slice) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(err) => {
                        o.sink_err = Some(err);
                        return Err(Error::custom("streaming JSON sink failed"));
                    }
                }
            }
            o.buf.push(b'[');
            for (i, &v) in slice.iter().enumerate() {
                if i > 0 {
                    o.buf.push(b',');
                }
                push_f64(&mut o.buf, v);
                if o.buf.len() >= 16 * 1024 {
                    o.flush_sink()?;
                }
            }
            o.buf.push(b']');
            return Ok(());
        }
        o.buf.reserve(slice.len().saturating_mul(12).saturating_add(2));
        o.buf.push(b'[');
        for (i, &v) in slice.iter().enumerate() {
            if i > 0 {
                o.buf.push(b',');
            }
            push_f64(&mut o.buf, v);
        }
        o.buf.push(b']');
        Ok(())
    })
}

/// Emit an entire `&[u32]` JSON array with a single buffer borrow (and direct [`JsonSink`] fast
/// path when streaming).
#[inline(never)]
pub fn write_u32_slice(slice: &[u32]) -> Result<(), Error> {
    with_out_result(|o| {
        if o.sink.is_some() {
            o.flush_sink()?;
            if let Some(sink) = o.sink.as_mut() {
                match sink.on_u32_slice(slice) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(err) => {
                        o.sink_err = Some(err);
                        return Err(Error::custom("streaming JSON sink failed"));
                    }
                }
            }
            o.buf.push(b'[');
            for (i, &v) in slice.iter().enumerate() {
                if i > 0 {
                    o.buf.push(b',');
                }
                push_u64(&mut o.buf, u64::from(v));
                if o.buf.len() >= 16 * 1024 {
                    o.flush_sink()?;
                }
            }
            o.buf.push(b']');
            return Ok(());
        }
        o.buf.reserve(slice.len().saturating_mul(6).saturating_add(2));
        o.buf.push(b'[');
        for (i, &v) in slice.iter().enumerate() {
            if i > 0 {
                o.buf.push(b',');
            }
            push_u64(&mut o.buf, u64::from(v));
        }
        o.buf.push(b']');
        Ok(())
    })
}

/// `#[serde(serialize_with = "...")]` helper for `&[f64]` / `Arc<[f64]>` / `Vec<f64>` fields.
/// Borrows the output buffer once for the entire slice under [`JsonOutSerializer`] and falls back
/// to standard `Serialize` for any other serializer.
#[inline]
pub fn serialize_f64_slice<S: Serializer>(slice: &[f64], serializer: S) -> Result<S::Ok, S::Error> {
    if core::any::type_name::<S>() == core::any::type_name::<JsonOutSerializer>() && has_active_out() {
        write_f64_slice(slice).map_err(S::Error::custom)?;
        let _ = with_out(|o| o.skip_next_unit = true);
        serializer.serialize_unit()
    } else {
        slice.serialize(serializer)
    }
}

/// `#[serde(serialize_with = "...")]` helper for `&[u32]` / `Arc<[u32]>` / `Vec<u32>` fields.
/// Borrows the output buffer once for the entire slice under [`JsonOutSerializer`] and falls back
/// to standard `Serialize` for any other serializer.
#[inline]
pub fn serialize_u32_slice<S: Serializer>(slice: &[u32], serializer: S) -> Result<S::Ok, S::Error> {
    if core::any::type_name::<S>() == core::any::type_name::<JsonOutSerializer>() && has_active_out() {
        write_u32_slice(slice).map_err(S::Error::custom)?;
        let _ = with_out(|o| o.skip_next_unit = true);
        serializer.serialize_unit()
    } else {
        slice.serialize(serializer)
    }
}

/// Emit an escaped JSON string matching `serde_json`.
#[inline(never)]
pub fn write_str(s: &str) {
    let _ = with_out(|o| {
        let _ = serde_json::to_writer(&mut o.buf, s);
    });
}

/// Emit a raw JSON fragment and record its byte span when span tracking is enabled.
#[inline(never)]
pub fn write_raw_fragment(fragment: &str) {
    let _ = with_out(|o| {
        let start = o.buf.len();
        o.buf.extend_from_slice(fragment.as_bytes());
        let end = o.buf.len();
        if let Some(spans) = o.spans.as_mut() {
            spans.push(start..end);
        }
    });
}

/// Emit a struct field key and value through the single non-generic [`EmitJson`] entry point.
#[inline(never)]
pub fn field_val(first: &mut bool, key_colon: &[u8], value: &dyn EmitJson) -> Result<(), Error> {
    field_key_raw(first, key_colon);
    value.emit_json()
}

/// Emit a pre-formatted field prefix (such as `b"{\"k\":"` or `b",\"k\":"`) and value.
#[inline(never)]
pub fn raw_val(prefix: &[u8], value: &dyn EmitJson) -> Result<(), Error> {
    write_raw_bytes(prefix);
    value.emit_json()
}

/// Emit a pre-formatted field prefix and string value.
#[inline(never)]
pub fn raw_str(prefix: &[u8], s: &str) {
    write_raw_bytes(prefix);
    write_str(s);
}

/// Emit a pre-formatted field prefix and boolean value.
#[inline(never)]
pub fn raw_bool(prefix: &[u8], v: bool) {
    write_raw_bytes(prefix);
    write_bool(v);
}

/// Emit a pre-formatted field prefix and `f64` value.
#[inline(never)]
pub fn raw_f64(prefix: &[u8], v: f64) -> Result<(), Error> {
    write_raw_bytes(prefix);
    write_f64(v)
}

/// Emit a pre-formatted field prefix and `f32` value.
#[inline(never)]
pub fn raw_f32(prefix: &[u8], v: f32) -> Result<(), Error> {
    write_raw_bytes(prefix);
    write_f32(v)
}

/// Emit a pre-formatted field prefix and `u64` value.
#[inline(never)]
pub fn raw_u64(prefix: &[u8], v: u64) {
    write_raw_bytes(prefix);
    write_u64(v);
}

/// Emit a pre-formatted field prefix and `i64` value.
#[inline(never)]
pub fn raw_i64(prefix: &[u8], v: i64) {
    write_raw_bytes(prefix);
    write_i64(v);
}

/// Emit a primitive string field (`"key":"val"`).
#[inline(never)]
pub fn field_str(first: &mut bool, key_colon: &[u8], s: &str) {
    field_key_raw(first, key_colon);
    write_str(s);
}

/// Emit a primitive bool field (`"key":true|false`).
#[inline(never)]
pub fn field_bool(first: &mut bool, key_colon: &[u8], v: bool) {
    field_key_raw(first, key_colon);
    write_bool(v);
}

/// Emit a primitive `f64` field.
#[inline(never)]
pub fn field_f64(first: &mut bool, key_colon: &[u8], v: f64) -> Result<(), Error> {
    field_key_raw(first, key_colon);
    write_f64(v)
}

/// Emit a primitive `f32` field.
#[inline(never)]
pub fn field_f32(first: &mut bool, key_colon: &[u8], v: f32) -> Result<(), Error> {
    field_key_raw(first, key_colon);
    write_f32(v)
}

/// Emit a primitive `u64` field.
#[inline(never)]
pub fn field_u64(first: &mut bool, key_colon: &[u8], v: u64) {
    field_key_raw(first, key_colon);
    write_u64(v);
}

/// Emit a primitive `i64` field.
#[inline(never)]
pub fn field_i64(first: &mut bool, key_colon: &[u8], v: i64) {
    field_key_raw(first, key_colon);
    write_i64(v);
}

/// Emit a single value through [`EmitJson`] onto the active [`JsonOutSerializer`] buffer.
#[inline(never)]
pub fn emit_val(value: &dyn EmitJson) -> Result<(), Error> {
    value.emit_json()
}

/// Standard serde error when attempting to serialize a `#[serde(skip)]` variant.
#[inline(never)]
pub fn skipped_variant_err() -> Error {
    Error::custom("cannot serialize skipped variant")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlattenState {
    Start,
    InNull(u8),
    InsideEmpty,
    InsideNonEmpty,
    Done,
}

struct FlattenReturn {
    inner: Option<Box<dyn JsonSink>>,
    state: FlattenState,
    wrote_any: bool,
}

struct FlattenStripSink {
    inner: Option<Box<dyn JsonSink>>,
    ret: std::rc::Rc<RefCell<FlattenReturn>>,
    need_comma: bool,
    state: FlattenState,
    brace_depth: usize,
    in_string: bool,
    escape: bool,
    wrote_any: bool,
}

impl FlattenStripSink {
    fn new(inner: Box<dyn JsonSink>, need_comma: bool, ret: std::rc::Rc<RefCell<FlattenReturn>>) -> Self {
        Self { inner: Some(inner), ret, need_comma, state: FlattenState::Start, brace_depth: 0, in_string: false, escape: false, wrote_any: false }
    }

    fn inner_mut(&mut self) -> Result<&mut (dyn JsonSink + 'static), Error> {
        self.inner.as_deref_mut().ok_or_else(|| Error::custom("streaming flatten sink closed"))
    }
}

impl Drop for FlattenStripSink {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.ret.try_borrow_mut() {
            slot.inner = self.inner.take();
            slot.state = self.state;
            slot.wrote_any = self.wrote_any;
        }
    }
}

impl JsonSink for FlattenStripSink {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut i = 0;
        while let Some(&b) = bytes.get(i) {
            match self.state {
                FlattenState::Start => {
                    i += 1;
                    if b == b'{' {
                        self.state = FlattenState::InsideEmpty;
                        self.brace_depth = 1;
                    } else if b == b'n' {
                        self.state = FlattenState::InNull(1);
                    } else {
                        return Err(Error::custom("can only flatten structs and maps"));
                    }
                }
                FlattenState::InNull(n) => {
                    i += 1;
                    if b"null".get(usize::from(n)).copied() == Some(b) {
                        self.state = FlattenState::InNull(n + 1);
                    } else {
                        return Err(Error::custom("can only flatten structs and maps"));
                    }
                }
                FlattenState::InsideEmpty => {
                    if b == b'}' {
                        i += 1;
                        self.brace_depth = 0;
                        self.state = FlattenState::Done;
                    } else {
                        if self.need_comma {
                            self.inner_mut()?.write_bytes(b",")?;
                        }
                        self.wrote_any = true;
                        self.state = FlattenState::InsideNonEmpty;
                    }
                }
                FlattenState::InsideNonEmpty => {
                    let run_start = i;
                    let mut closed = false;
                    while let Some(&cur) = bytes.get(i) {
                        if self.in_string {
                            if self.escape {
                                self.escape = false;
                            } else if cur == b'\\' {
                                self.escape = true;
                            } else if cur == b'"' {
                                self.in_string = false;
                            }
                            i += 1;
                        } else {
                            match cur {
                                b'"' => {
                                    self.in_string = true;
                                    i += 1;
                                }
                                b'{' => {
                                    self.brace_depth += 1;
                                    i += 1;
                                }
                                b'}' => {
                                    self.brace_depth -= 1;
                                    if self.brace_depth == 0 {
                                        closed = true;
                                        break;
                                    }
                                    i += 1;
                                }
                                _ => {
                                    i += 1;
                                }
                            }
                        }
                    }
                    if i > run_start
                        && let Some(chunk) = bytes.get(run_start..i)
                    {
                        self.inner_mut()?.write_bytes(chunk)?;
                    }
                    if closed {
                        i += 1;
                        self.state = FlattenState::Done;
                    }
                }
                FlattenState::Done => {
                    return Err(Error::custom("can only flatten structs and maps"));
                }
            }
        }
        Ok(())
    }

    fn on_f64(&mut self, v: f64) -> Result<bool, Error> {
        if self.state != FlattenState::InsideNonEmpty {
            return Err(Error::custom("can only flatten structs and maps"));
        }
        self.inner_mut()?.on_f64(v)
    }

    fn on_f32(&mut self, v: f32) -> Result<bool, Error> {
        if self.state != FlattenState::InsideNonEmpty {
            return Err(Error::custom("can only flatten structs and maps"));
        }
        self.inner_mut()?.on_f32(v)
    }

    fn on_f64_slice(&mut self, slice: &[f64]) -> Result<bool, Error> {
        if self.state != FlattenState::InsideNonEmpty {
            return Err(Error::custom("can only flatten structs and maps"));
        }
        self.inner_mut()?.on_f64_slice(slice)
    }

    fn on_u32_slice(&mut self, slice: &[u32]) -> Result<bool, Error> {
        if self.state != FlattenState::InsideNonEmpty {
            return Err(Error::custom("can only flatten structs and maps"));
        }
        self.inner_mut()?.on_u32_slice(slice)
    }
}

struct FlattenRestore {
    ret: std::rc::Rc<RefCell<FlattenReturn>>,
}

impl Drop for FlattenRestore {
    fn drop(&mut self) {
        let _ = with_out(|o| {
            let old = o.sink.take();
            drop(old);
            if let Ok(mut slot) = self.ret.try_borrow_mut() {
                o.sink = slot.inner.take();
            }
        });
    }
}

/// Flatten a serialized struct/map emitted by `emit` (or `null`) into the current JSON object,
/// streaming through the active [`JsonSink`] when streaming or rewriting in place when buffered,
/// while preserving raw fragment spans if active.
#[inline(never)]
pub fn flatten_fn(first: &mut bool, emit: &mut dyn FnMut() -> Result<(), Error>) -> Result<(), Error> {
    let is_streaming = ACTIVE_OUT.with(|s| s.borrow().last().is_some_and(|o| o.sink.is_some()));
    if is_streaming {
        let ret = std::rc::Rc::new(RefCell::new(FlattenReturn { inner: None, state: FlattenState::Start, wrote_any: false }));
        with_out_result(|o| {
            o.flush_sink()?;
            let outer_sink = o.sink.take().ok_or_else(|| Error::custom("missing streaming JSON sink"))?;
            o.sink = Some(Box::new(FlattenStripSink::new(outer_sink, !*first, std::rc::Rc::clone(&ret))));
            Ok(())
        })?;
        let restore = FlattenRestore { ret: std::rc::Rc::clone(&ret) };
        let mut res = emit();
        if res.is_ok() {
            res = with_out_result(|o| o.flush_sink());
        }
        drop(restore);
        res?;
        with_out_result(|o| o.check_aborted())?;
        let (state, wrote_any) = {
            let slot = ret.try_borrow().map_err(|_| Error::custom("streaming flatten state busy"))?;
            (slot.state, slot.wrote_any)
        };
        return match state {
            FlattenState::Done => {
                if wrote_any {
                    *first = false;
                }
                Ok(())
            }
            FlattenState::InNull(4) => Ok(()),
            _ => Err(Error::custom("can only flatten structs and maps")),
        };
    }

    let (start, span_start) =
        with_out(|o| (o.buf.len(), o.spans.as_ref().map_or(0, Vec::len))).ok_or_else(|| Error::custom("no active JSON output buffer"))?;
    if let Err(err) = emit() {
        let _ = with_out(|o| {
            o.buf.truncate(start);
            if let Some(spans) = o.spans.as_mut() {
                spans.truncate(span_start);
            }
        });
        return Err(err);
    }
    with_out_result(|o| {
        let bytes = o.buf.get(start..).unwrap_or_default();
        if bytes == b"null" || bytes == b"{}" {
            o.buf.truncate(start);
            if let Some(spans) = o.spans.as_mut() {
                spans.truncate(span_start);
            }
            return Ok(());
        }
        if bytes.len() < 2 || bytes.first() != Some(&b'{') || bytes.last() != Some(&b'}') {
            o.buf.truncate(start);
            if let Some(spans) = o.spans.as_mut() {
                spans.truncate(span_start);
            }
            return Err(Error::custom("can only flatten structs and maps"));
        }
        o.buf.pop();
        if *first {
            *first = false;
            o.buf.copy_within((start + 1).., start);
            o.buf.pop();
            if let Some(spans) = o.spans.as_mut()
                && let Some(tail) = spans.get_mut(span_start..)
            {
                for sp in tail {
                    sp.start = sp.start.saturating_sub(1);
                    sp.end = sp.end.saturating_sub(1);
                }
            }
        } else if let Some(slot) = o.buf.get_mut(start) {
            *slot = b',';
        }
        Ok(())
    })
}

/// Flatten a serialized struct/map emitted by `emit` after at least one field has already been written.
#[inline(never)]
pub fn flatten_fn_after(emit: &mut dyn FnMut() -> Result<(), Error>) -> Result<(), Error> {
    let mut first = false;
    flatten_fn(&mut first, emit)
}

/// Flatten a serialized struct/map (or `Option::None` -> `null`) into the current JSON object,
/// preserving raw fragment spans if active.
#[inline(never)]
pub fn flatten_field(first: &mut bool, value: &dyn EmitJson) -> Result<(), Error> {
    flatten_fn(first, &mut || value.emit_json())
}

/// Flatten a serialized struct/map after at least one field has already been written.
#[inline(never)]
pub fn flatten_field_after(value: &dyn EmitJson) -> Result<(), Error> {
    let mut first = false;
    flatten_field(&mut first, value)
}

/// Single-method trait implemented by `#[derive(SerializeJson)]` types.
pub trait DirectJson {
    /// Emit this value's compact JSON directly into the active [`OutBuf`].
    fn write_direct_json(&self) -> Result<(), Error>;
}

/// Emit a direct `#[derive(SerializeJson)]` value: writes directly into the active buffer when
/// `S` is [`JsonOutSerializer`], otherwise replays the captured compact JSON bytes directly into
/// `serializer` in exact declaration order.
#[inline]
pub fn serialize_direct<S: Serializer>(serializer: S, value: &dyn DirectJson) -> Result<S::Ok, S::Error> {
    if core::any::type_name::<S>() == core::any::type_name::<JsonOutSerializer>() && has_active_out() {
        value.write_direct_json().map_err(S::Error::custom)?;
        let _ = with_out(|o| o.skip_next_unit = true);
        serializer.serialize_unit()
    } else {
        let bytes = capture_direct_bytes(value).map_err(S::Error::custom)?;
        CompactJsonReplay { bytes: &bytes, depth: 0 }.serialize(serializer)
    }
}

#[inline(never)]
fn capture_direct_bytes(value: &dyn DirectJson) -> Result<Vec<u8>, Error> {
    let guard = OutGuard::push(false);
    value.write_direct_json()?;
    Ok(guard.finish().buf)
}

struct CompactJsonReplay<'a> {
    bytes: &'a [u8],
    depth: usize,
}

fn replay_string_end(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start.checked_add(1)?;
    while let Some(&c) = b.get(i) {
        match c {
            b'\\' => i = i.checked_add(2)?,
            b'"' => return i.checked_add(1),
            _ => i = i.checked_add(1)?,
        }
    }
    None
}

fn replay_value_end(b: &[u8], start: usize) -> Option<usize> {
    let first = *b.get(start)?;
    match first {
        b'"' => replay_string_end(b, start),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = start;
            while let Some(&c) = b.get(i) {
                match c {
                    b'"' => {
                        i = replay_string_end(b, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth = depth.checked_add(1)?,
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        if depth == 0 {
                            return i.checked_add(1);
                        }
                    }
                    _ => {}
                }
                i = i.checked_add(1)?;
            }
            None
        }
        _ => {
            let mut i = start;
            while let Some(&c) = b.get(i) {
                if matches!(c, b',' | b'}' | b']' | b':' | b' ' | b'\t' | b'\r' | b'\n') {
                    break;
                }
                i = i.checked_add(1)?;
            }
            (i > start).then_some(i)
        }
    }
}

fn decode_json_str(raw: &[u8]) -> Result<std::borrow::Cow<'_, str>, Error> {
    if raw.len() < 2 || raw.first() != Some(&b'"') || raw.last() != Some(&b'"') {
        return Err(Error::custom("malformed compact JSON string"));
    }
    let inner = raw.get(1..raw.len() - 1).unwrap_or_default();
    if !inner.contains(&b'\\') {
        let s = std::str::from_utf8(inner).map_err(|why| Error::io(io::Error::new(io::ErrorKind::InvalidData, why)))?;
        return Ok(std::borrow::Cow::Borrowed(s));
    }
    let owned: String = serde_json::from_slice(raw)?;
    Ok(std::borrow::Cow::Owned(owned))
}

impl Serialize for CompactJsonReplay<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.depth > REPLAY_MAX_DEPTH {
            return Err(S::Error::custom("JSON replay depth limit exceeded"));
        }
        let b = self.bytes;
        let Some(&first) = b.first() else {
            return Err(S::Error::custom("empty compact JSON value"));
        };
        match first {
            b'n' if b == b"null" => serializer.serialize_unit(),
            b't' if b == b"true" => serializer.serialize_bool(true),
            b'f' if b == b"false" => serializer.serialize_bool(false),
            b'"' => {
                let s = decode_json_str(b).map_err(S::Error::custom)?;
                serializer.serialize_str(&s)
            }
            b'[' => {
                if b.last() != Some(&b']') {
                    return Err(S::Error::custom("unterminated compact JSON array"));
                }
                let inner = b.get(1..b.len() - 1).unwrap_or_default();
                let mut seq = serializer.serialize_seq(None)?;
                let mut i = 0;
                while i < inner.len() {
                    let end = replay_value_end(inner, i).ok_or_else(|| S::Error::custom("malformed compact JSON array element"))?;
                    let elem = inner.get(i..end).unwrap_or_default();
                    seq.serialize_element(&CompactJsonReplay { bytes: elem, depth: self.depth + 1 })?;
                    i = end;
                    if inner.get(i) == Some(&b',') {
                        i += 1;
                    }
                }
                seq.end()
            }
            b'{' => {
                if b.last() != Some(&b'}') {
                    return Err(S::Error::custom("unterminated compact JSON object"));
                }
                let inner = b.get(1..b.len() - 1).unwrap_or_default();
                let mut map = serializer.serialize_map(None)?;
                let mut i = 0;
                while i < inner.len() {
                    let key_end = replay_string_end(inner, i).ok_or_else(|| S::Error::custom("malformed compact JSON object key"))?;
                    let key_raw = inner.get(i..key_end).unwrap_or_default();
                    let key = decode_json_str(key_raw).map_err(S::Error::custom)?;
                    if inner.get(key_end) != Some(&b':') {
                        return Err(S::Error::custom("expected ':' after compact JSON object key"));
                    }
                    let val_start = key_end + 1;
                    let val_end = replay_value_end(inner, val_start).ok_or_else(|| S::Error::custom("malformed compact JSON object value"))?;
                    let val = inner.get(val_start..val_end).unwrap_or_default();
                    map.serialize_entry(&*key, &CompactJsonReplay { bytes: val, depth: self.depth + 1 })?;
                    i = val_end;
                    if inner.get(i) == Some(&b',') {
                        i += 1;
                    }
                }
                map.end()
            }
            b'-' | b'0'..=b'9' => {
                let text = std::str::from_utf8(b).map_err(S::Error::custom)?;
                if b.iter().any(|&c| matches!(c, b'.' | b'e' | b'E')) {
                    let v: f64 = text.parse().map_err(S::Error::custom)?;
                    serializer.serialize_f64(v)
                } else if first == b'-' {
                    if let Ok(v) = text.parse::<i64>() {
                        serializer.serialize_i64(v)
                    } else if let Ok(v) = text.parse::<i128>() {
                        serializer.serialize_i128(v)
                    } else {
                        let v: f64 = text.parse().map_err(S::Error::custom)?;
                        serializer.serialize_f64(v)
                    }
                } else if let Ok(v) = text.parse::<u64>() {
                    serializer.serialize_u64(v)
                } else if let Ok(v) = text.parse::<u128>() {
                    serializer.serialize_u128(v)
                } else {
                    let v: f64 = text.parse().map_err(S::Error::custom)?;
                    serializer.serialize_f64(v)
                }
            }
            _ => Err(S::Error::custom("unexpected compact JSON token")),
        }
    }
}

// ---------------------------------------------------------------------------
// serde::Serializer implementation for JsonOutSerializer
// ---------------------------------------------------------------------------

impl Serializer for JsonOutSerializer {
    type Ok = ();
    type Error = Error;

    type SerializeSeq = JsonSeqSer;
    type SerializeTuple = JsonSeqSer;
    type SerializeTupleStruct = JsonSeqSer;
    type SerializeTupleVariant = JsonTupleVarSer;
    type SerializeMap = JsonMapSer;
    type SerializeStruct = JsonStructSer;
    type SerializeStructVariant = JsonStructVarSer;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        write_bool(v);
        Ok(())
    }

    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        write_i64(i64::from(v));
        Ok(())
    }

    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        write_i64(i64::from(v));
        Ok(())
    }

    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        write_i64(i64::from(v));
        Ok(())
    }

    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        write_i64(v);
        Ok(())
    }

    fn serialize_i128(self, v: i128) -> Result<(), Error> {
        write_i128(v);
        Ok(())
    }

    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        write_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        write_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        write_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        write_u64(v);
        Ok(())
    }

    fn serialize_u128(self, v: u128) -> Result<(), Error> {
        write_u128(v);
        Ok(())
    }

    fn serialize_f32(self, v: f32) -> Result<(), Error> {
        write_f32(v)
    }

    fn serialize_f64(self, v: f64) -> Result<(), Error> {
        write_f64(v)
    }

    fn serialize_char(self, v: char) -> Result<(), Error> {
        let mut buf = [0u8; 4];
        write_str(v.encode_utf8(&mut buf));
        Ok(())
    }

    fn serialize_str(self, v: &str) -> Result<(), Error> {
        write_str(v);
        Ok(())
    }

    #[inline(never)]
    fn serialize_bytes(self, v: &[u8]) -> Result<(), Error> {
        let _ = with_out(|o| {
            o.buf.push(b'[');
            for (i, &b) in v.iter().enumerate() {
                if i > 0 {
                    o.buf.push(b',');
                }
                push_u64(&mut o.buf, u64::from(b));
            }
            o.buf.push(b']');
        });
        Ok(())
    }

    fn serialize_none(self) -> Result<(), Error> {
        write_null();
        Ok(())
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Error> {
        let skipped = with_out(|o| {
            if o.skip_next_unit {
                o.skip_next_unit = false;
                true
            } else {
                false
            }
        })
        .unwrap_or(false);
        if !skipped {
            write_null();
        }
        Ok(())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        write_null();
        Ok(())
    }

    fn serialize_unit_variant(self, _name: &'static str, _variant_index: u32, variant: &'static str) -> Result<(), Error> {
        write_str(variant);
        Ok(())
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _name: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        begin_variant_key(variant);
        value.serialize(JsonOutSerializer)?;
        end_obj();
        Ok(())
    }

    fn collect_seq<I>(self, iter: I) -> Result<(), Error>
    where
        I: IntoIterator,
        I::Item: Serialize,
    {
        begin_arr();
        let mut first = true;
        for item in iter {
            if first {
                first = false;
            } else {
                write_comma();
            }
            item.serialize(JsonOutSerializer)?;
        }
        end_arr();
        Ok(())
    }

    fn collect_map<K, V, I>(self, iter: I) -> Result<(), Error>
    where
        K: Serialize,
        V: Serialize,
        I: IntoIterator<Item = (K, V)>,
    {
        begin_obj();
        let mut first = true;
        for (k, v) in iter {
            if first {
                first = false;
            } else {
                write_comma();
            }
            k.serialize(JsonMapKeySerializer)?;
            write_colon();
            v.serialize(JsonOutSerializer)?;
        }
        end_obj();
        Ok(())
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        begin_arr();
        Ok(JsonSeqSer { first: true })
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Error> {
        begin_arr();
        Ok(JsonSeqSer { first: true })
    }

    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Self::SerializeTupleStruct, Error> {
        begin_arr();
        Ok(JsonSeqSer { first: true })
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        begin_variant_arr(variant);
        Ok(JsonTupleVarSer { first: true })
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        begin_obj();
        Ok(JsonMapSer { first: true })
    }

    fn serialize_struct(self, name: &'static str, _len: usize) -> Result<Self::SerializeStruct, Error> {
        if name == RAW_VALUE_TOKEN {
            Ok(JsonStructSer { first: true, is_raw: true })
        } else {
            begin_obj();
            Ok(JsonStructSer { first: true, is_raw: false })
        }
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        begin_variant_obj(variant);
        Ok(JsonStructVarSer { first: true })
    }

    fn collect_str<T: ?Sized + Display>(self, value: &T) -> Result<(), Error> {
        write_str(&value.to_string());
        Ok(())
    }
}

#[inline(never)]
fn begin_variant_key(variant: &str) {
    begin_obj();
    write_str(variant);
    write_colon();
}

#[inline(never)]
fn begin_variant_arr(variant: &str) {
    begin_obj();
    write_str(variant);
    write_raw_bytes(b":[");
}

#[inline(never)]
fn begin_variant_obj(variant: &str) {
    begin_obj();
    write_str(variant);
    write_raw_bytes(b":{");
}

/// Sequence / tuple compound serializer for [`JsonOutSerializer`].
pub struct JsonSeqSer {
    first: bool,
}

impl SerializeSeq for JsonSeqSer {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
        seq_sep(&mut self.first);
        value.serialize(JsonOutSerializer)
    }

    fn end(self) -> Result<(), Error> {
        end_arr();
        Ok(())
    }
}

impl SerializeTuple for JsonSeqSer {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
        seq_sep(&mut self.first);
        value.serialize(JsonOutSerializer)
    }

    fn end(self) -> Result<(), Error> {
        end_arr();
        Ok(())
    }
}

impl SerializeTupleStruct for JsonSeqSer {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
        seq_sep(&mut self.first);
        value.serialize(JsonOutSerializer)
    }

    fn end(self) -> Result<(), Error> {
        end_arr();
        Ok(())
    }
}

/// Tuple variant compound serializer for [`JsonOutSerializer`].
pub struct JsonTupleVarSer {
    first: bool,
}

impl SerializeTupleVariant for JsonTupleVarSer {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
        seq_sep(&mut self.first);
        value.serialize(JsonOutSerializer)
    }

    fn end(self) -> Result<(), Error> {
        write_raw_bytes(b"]}");
        Ok(())
    }
}

/// Map compound serializer for [`JsonOutSerializer`].
pub struct JsonMapSer {
    first: bool,
}

impl SerializeMap for JsonMapSer {
    type Ok = ();
    type Error = Error;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Error> {
        seq_sep(&mut self.first);
        key.serialize(JsonMapKeySerializer)?;
        write_colon();
        Ok(())
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(JsonOutSerializer)
    }

    fn end(self) -> Result<(), Error> {
        end_obj();
        Ok(())
    }
}

/// Struct compound serializer for [`JsonOutSerializer`] (also handles `RawValue` fragments).
pub struct JsonStructSer {
    first: bool,
    is_raw: bool,
}

impl SerializeStruct for JsonStructSer {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, value: &T) -> Result<(), Error> {
        if self.is_raw {
            value.serialize(RawFragmentSerializer)
        } else {
            field_key_str(&mut self.first, key);
            value.serialize(JsonOutSerializer)
        }
    }

    fn end(self) -> Result<(), Error> {
        if !self.is_raw {
            end_obj();
        }
        Ok(())
    }
}

/// Struct variant compound serializer for [`JsonOutSerializer`].
pub struct JsonStructVarSer {
    first: bool,
}

impl SerializeStructVariant for JsonStructVarSer {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, value: &T) -> Result<(), Error> {
        field_key_str(&mut self.first, key);
        value.serialize(JsonOutSerializer)
    }

    fn end(self) -> Result<(), Error> {
        write_raw_bytes(b"}}");
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Map key & RawValue fragment helper serializers
// ---------------------------------------------------------------------------

struct JsonMapKeySerializer;

#[inline(never)]
fn key_must_be_string() -> Error {
    Error::custom("key must be a string")
}

#[inline(never)]
fn write_quoted_i64(v: i64) {
    let _ = with_out(|o| {
        o.buf.push(b'"');
        push_i64(&mut o.buf, v);
        o.buf.push(b'"');
    });
}

#[inline(never)]
fn write_quoted_u64(v: u64) {
    let _ = with_out(|o| {
        o.buf.push(b'"');
        push_u64(&mut o.buf, v);
        o.buf.push(b'"');
    });
}

#[inline(never)]
fn write_quoted_i128(v: i128) {
    let _ = with_out(|o| {
        o.buf.push(b'"');
        push_i128(&mut o.buf, v);
        o.buf.push(b'"');
    });
}

#[inline(never)]
fn write_quoted_u128(v: u128) {
    let _ = with_out(|o| {
        o.buf.push(b'"');
        push_u128(&mut o.buf, v);
        o.buf.push(b'"');
    });
}

impl Serializer for JsonMapKeySerializer {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = ser::Impossible<(), Error>;
    type SerializeTuple = ser::Impossible<(), Error>;
    type SerializeTupleStruct = ser::Impossible<(), Error>;
    type SerializeTupleVariant = ser::Impossible<(), Error>;
    type SerializeMap = ser::Impossible<(), Error>;
    type SerializeStruct = ser::Impossible<(), Error>;
    type SerializeStructVariant = ser::Impossible<(), Error>;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        write_raw_bytes(if v { b"\"true\"" } else { b"\"false\"" });
        Ok(())
    }

    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        write_quoted_i64(i64::from(v));
        Ok(())
    }

    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        write_quoted_i64(i64::from(v));
        Ok(())
    }

    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        write_quoted_i64(i64::from(v));
        Ok(())
    }

    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        write_quoted_i64(v);
        Ok(())
    }

    fn serialize_i128(self, v: i128) -> Result<(), Error> {
        write_quoted_i128(v);
        Ok(())
    }

    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        write_quoted_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        write_quoted_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        write_quoted_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        write_quoted_u64(v);
        Ok(())
    }

    fn serialize_u128(self, v: u128) -> Result<(), Error> {
        write_quoted_u128(v);
        Ok(())
    }

    fn serialize_f32(self, _v: f32) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_f64(self, _v: f64) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_char(self, v: char) -> Result<(), Error> {
        let mut buf = [0u8; 4];
        write_str(v.encode_utf8(&mut buf));
        Ok(())
    }

    fn serialize_str(self, v: &str) -> Result<(), Error> {
        write_str(v);
        Ok(())
    }

    fn serialize_bytes(self, _v: &[u8]) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_none(self) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_some<T: ?Sized + Serialize>(self, _value: &T) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_unit(self) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_unit_variant(self, _name: &'static str, _variant_index: u32, variant: &'static str) -> Result<(), Error> {
        write_str(variant);
        Ok(())
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _name: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<(), Error> {
        Err(key_must_be_string())
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        Err(key_must_be_string())
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Error> {
        Err(key_must_be_string())
    }

    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Self::SerializeTupleStruct, Error> {
        Err(key_must_be_string())
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        Err(key_must_be_string())
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        Err(key_must_be_string())
    }

    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Self::SerializeStruct, Error> {
        Err(key_must_be_string())
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        Err(key_must_be_string())
    }

    fn collect_str<T: ?Sized + Display>(self, value: &T) -> Result<(), Error> {
        write_str(&value.to_string());
        Ok(())
    }
}

struct RawFragmentSerializer;

#[inline(never)]
fn raw_value_expected_str() -> Error {
    Error::custom("raw value expected string")
}

impl Serializer for RawFragmentSerializer {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = ser::Impossible<(), Error>;
    type SerializeTuple = ser::Impossible<(), Error>;
    type SerializeTupleStruct = ser::Impossible<(), Error>;
    type SerializeTupleVariant = ser::Impossible<(), Error>;
    type SerializeMap = ser::Impossible<(), Error>;
    type SerializeStruct = ser::Impossible<(), Error>;
    type SerializeStructVariant = ser::Impossible<(), Error>;

    fn serialize_str(self, v: &str) -> Result<(), Error> {
        write_raw_fragment(v);
        Ok(())
    }

    fn serialize_bool(self, _v: bool) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_i8(self, _v: i8) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_i16(self, _v: i16) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_i32(self, _v: i32) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_i64(self, _v: i64) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_u8(self, _v: u8) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_u16(self, _v: u16) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_u32(self, _v: u32) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_u64(self, _v: u64) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_f32(self, _v: f32) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_f64(self, _v: f64) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_char(self, _v: char) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_bytes(self, _v: &[u8]) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_none(self) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, _v: &T) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_unit(self) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_unit_variant(self, _name: &'static str, _idx: u32, _variant: &'static str) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _name: &'static str, _v: &T) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(self, _name: &'static str, _idx: u32, _variant: &'static str, _v: &T) -> Result<(), Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Self::SerializeTupleStruct, Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _idx: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Self::SerializeStruct, Error> {
        Err(raw_value_expected_str())
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _idx: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        Err(raw_value_expected_str())
    }
}

/// Collect `(String, serde_json::Value)` pairs into a `serde_json::Map` via `insert`,
/// avoiding `BTreeMap::from_iter`'s `driftsort` monomorphization across CGUs.
pub trait CollectJsonMap: Iterator<Item = (String, Value)> + Sized {
    /// Collect into a [`serde_json::Map`] via `insert`.
    fn collect_json_map(self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        for (k, v) in self {
            map.insert(k, v);
        }
        map
    }
}

impl<I: Iterator<Item = (String, Value)>> CollectJsonMap for I {}

/// Build a [`serde_json::Map`] from any iterable via `insert`, avoiding `Map::from_iter`'s
/// `driftsort` monomorphization.
pub fn json_map_from(iter: impl IntoIterator<Item = (String, Value)>) -> serde_json::Map<String, Value> {
    iter.into_iter().collect_json_map()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(serde::Serialize)]
    struct Sample {
        s: String,
        n: i64,
        u: u64,
        f: f64,
        b: bool,
        opt: Option<i32>,
        arr: Vec<u32>,
        map: BTreeMap<u32, String>,
    }

    #[test]
    fn matches_serde_json_output_exactly() {
        let mut map = BTreeMap::new();
        map.insert(7, "hi\n\"world\"".to_owned());
        map.insert(0, "zero".to_owned());
        let s = Sample { s: "a\\b\t\u{0007}c".to_owned(), n: i64::MIN, u: u64::MAX, f: 1.25, b: true, opt: None, arr: vec![1, 2, 3], map };
        let got = to_compact_json_dyn(&s).unwrap_or_default();
        let want = serde_json::to_string(&s).unwrap_or_default();
        assert_eq!(got, want);
        let got_val = to_json_value_dyn(&s).unwrap_or(Value::Null);
        let want_val = serde_json::to_value(&s).unwrap_or(Value::Null);
        assert_eq!(got_val, want_val);
    }

    #[test]
    fn non_finite_floats_become_null() {
        let vals = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.0];
        let got = to_compact_json_dyn(&vals).unwrap_or_default();
        let want = serde_json::to_string(&vals).unwrap_or_default();
        assert_eq!(got, want);
    }

    #[test]
    fn batched_numeric_slices_match_serde_json_and_stream_sink_aborts_early() {
        #[derive(serde::Serialize)]
        struct MeshSlice {
            #[serde(serialize_with = "serialize_f64_slice")]
            pts: Vec<f64>,
            #[serde(serialize_with = "serialize_u32_slice")]
            tris: Vec<u32>,
        }
        let m = MeshSlice { pts: vec![0.0, -0.0, 1.25, -42.5, 1e-12, 1e20], tris: vec![0, 1, 2, 100_000] };
        assert_eq!(to_compact_json_dyn(&m).unwrap(), serde_json::to_string(&m).unwrap());
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"pts":[0.0,-0.0,1.25,-42.5,1e-12,1e+20],"tris":[0,1,2,100000]}"#);

        struct RejectNonFinite {
            seen_bytes: std::rc::Rc<std::cell::Cell<usize>>,
        }
        impl JsonSink for RejectNonFinite {
            fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
                self.seen_bytes.set(self.seen_bytes.get() + bytes.len());
                Ok(())
            }
            fn on_f64(&mut self, v: f64) -> Result<bool, Error> {
                if !v.is_finite() {
                    return Err(Error::custom("non-finite"));
                }
                Ok(true)
            }
            fn on_f64_slice(&mut self, slice: &[f64]) -> Result<bool, Error> {
                for &v in slice {
                    if !v.is_finite() {
                        return Err(Error::custom("non-finite in slice"));
                    }
                }
                Ok(true)
            }
        }
        let bad = MeshSlice { pts: vec![1.0, f64::NAN, 2.0], tris: vec![0; 10_000] };
        let seen = std::rc::Rc::new(std::cell::Cell::new(0));
        let err = stream_sink_dyn(Box::new(RejectNonFinite { seen_bytes: std::rc::Rc::clone(&seen) }), &bad).unwrap_err();
        assert!(err.to_string().contains("non-finite in slice"), "{err}");
        // Aborted before formatting the 10,000-element `tris` array.
        assert!(seen.get() < 128, "sink should abort early, saw {} bytes", seen.get());
    }

    #[test]
    fn streaming_and_buffered_flatten_preserves_sink_hooks_and_nesting() {
        #[derive(serde::Serialize)]
        struct Leaf {
            #[serde(serialize_with = "serialize_f64_slice")]
            pts: Vec<f64>,
            tag: String,
        }
        #[derive(serde::Serialize)]
        struct Empty {}

        struct NestedFlatten {
            id: u32,
            empty_first: bool,
            none_mid: bool,
            leaf: Leaf,
            tail: i32,
        }
        impl EmitJson for NestedFlatten {
            fn emit_json(&self) -> Result<(), Error> {
                begin_obj();
                let mut first = true;
                if self.empty_first {
                    flatten_field(&mut first, &Empty {})?;
                }
                field_u64(&mut first, b"\"id\":", u64::from(self.id));
                if self.none_mid {
                    flatten_field(&mut first, &Option::<Empty>::None)?;
                }
                flatten_fn(&mut first, &mut || {
                    begin_obj();
                    let mut inner_first = true;
                    flatten_field(&mut inner_first, &self.leaf)?;
                    end_obj();
                    Ok(())
                })?;
                field_i64(&mut first, b"\"tail\":", i64::from(self.tail));
                end_obj();
                Ok(())
            }
        }

        let good = NestedFlatten { id: 7, empty_first: true, none_mid: true, leaf: Leaf { pts: vec![1.0, 2.5], tag: "a}b\"c".into() }, tail: -3 };
        let want = r#"{"id":7,"pts":[1.0,2.5],"tag":"a}b\"c","tail":-3}"#;
        assert_eq!(to_compact_json_dyn(&good).unwrap(), want);

        let streamed = std::rc::Rc::new(RefCell::new(Vec::<u8>::new()));
        struct BufSink(std::rc::Rc<RefCell<Vec<u8>>>);
        impl JsonSink for BufSink {
            fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
                self.0.borrow_mut().extend_from_slice(bytes);
                Ok(())
            }
        }
        stream_sink_dyn(Box::new(BufSink(std::rc::Rc::clone(&streamed))), &good).unwrap();
        assert_eq!(String::from_utf8(streamed.borrow().clone()).unwrap(), want);

        struct RejectNanSlice;
        impl JsonSink for RejectNanSlice {
            fn write_bytes(&mut self, _bytes: &[u8]) -> Result<(), Error> {
                Ok(())
            }
            fn on_f64_slice(&mut self, slice: &[f64]) -> Result<bool, Error> {
                if slice.iter().any(|v| !v.is_finite()) {
                    return Err(Error::custom("nan in flattened slice"));
                }
                Ok(true)
            }
        }
        let bad = NestedFlatten { id: 7, empty_first: true, none_mid: true, leaf: Leaf { pts: vec![1.0, f64::NAN], tag: "x".into() }, tail: 1 };
        let err = stream_sink_dyn(Box::new(RejectNanSlice), &bad).unwrap_err();
        assert!(err.to_string().contains("nan in flattened slice"), "{err}");
    }
}
