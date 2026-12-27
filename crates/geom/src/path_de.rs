//! Concrete path-tracking [`serde::Deserializer`] over `&serde_json::Value`.
//!
//! Command contracts validate `&serde_json::Value` directly. Tracking the path on `&Value`
//! itself avoids wrapping every visitor, seed, and map/seq adapter in generic `serde_path_to_error`
//! layers, keeping identical error paths and messages with a fraction of the monomorphized code.
//!
//! Named schema structs derive [`solidcraft_derive::DeserializePath`], which reads fields directly
//! through [`PathObjReader`] without generating per-struct `Visitor`, `FieldVisitor`, `visit_map`,
//! or dead `visit_seq` monomorphizations while preserving exact [`PathError`] paths and messages.

use std::cell::RefCell;
use std::fmt::{self, Write as _};

use serde::de::{
    self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Expected, IntoDeserializer, MapAccess, SeqAccess, Unexpected, VariantAccess,
    Visitor,
};
use serde_json::{Error, Map, Number, Value};

/// Re-exported `serde_json::Error` so crates deriving `DeserializePath` need no direct `serde_json` dep.
pub type JsonError = Error;

/// A deserialization error together with the path in the input value where it occurred.
#[derive(Debug)]
pub struct PathError {
    path: String,
    inner: Error,
}

impl PathError {
    /// Path to the failing value (`""` for the root, `a.b`, `a[0].b`, etc.).
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Underlying `serde_json::Error`.
    pub fn inner(&self) -> &Error {
        &self.inner
    }
}

enum Seg {
    Seq(usize),
    Key(String),
}

#[derive(Default)]
struct PathState {
    stack: Vec<Seg>,
    recorded: Option<String>,
}

impl PathState {
    fn format_segments(segs: &[Seg], extra_key: Option<&str>) -> String {
        let mut out = String::new();
        let mut need_dot = false;
        for seg in segs {
            match seg {
                Seg::Seq(index) => {
                    let _ = write!(out, "[{index}]");
                }
                Seg::Key(key) => {
                    if need_dot {
                        out.push('.');
                    }
                    out.push_str(key);
                }
            }
            need_dot = true;
        }
        if let Some(key) = extra_key {
            if need_dot {
                out.push('.');
            }
            out.push_str(key);
        }
        out
    }

    fn record(&mut self) {
        if self.recorded.is_none() {
            self.recorded = Some(Self::format_segments(&self.stack, None));
        }
    }

    fn record_with_key(&mut self, key: &str) {
        if self.recorded.is_none() {
            self.recorded = Some(Self::format_segments(&self.stack, Some(key)));
        }
    }
}

thread_local! {
    static PATH_STACK: RefCell<Vec<PathState>> = const { RefCell::new(Vec::new()) };
}

#[cfg(not(target_arch = "wasm32"))]
struct PathScope {
    active: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl PathScope {
    #[inline(never)]
    fn enter() -> Self {
        PATH_STACK.with(|s| s.borrow_mut().push(PathState::default()));
        Self { active: true }
    }

    #[inline(never)]
    fn finish_ok(mut self) {
        self.active = false;
        PATH_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }

    #[inline(never)]
    fn finish(mut self) -> PathState {
        self.active = false;
        PATH_STACK.with(|s| s.borrow_mut().pop()).unwrap_or_default()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for PathScope {
    #[inline(never)]
    fn drop(&mut self) {
        if self.active {
            PATH_STACK.with(|s| {
                s.borrow_mut().pop();
            });
        }
    }
}

#[inline(never)]
fn push_key(key: &str) {
    PATH_STACK.with(|s| {
        if let Some(st) = s.borrow_mut().last_mut() {
            st.stack.push(Seg::Key(key.to_owned()));
        }
    });
}

#[inline(never)]
fn push_seq(index: usize) {
    PATH_STACK.with(|s| {
        if let Some(st) = s.borrow_mut().last_mut() {
            st.stack.push(Seg::Seq(index));
        }
    });
}

#[inline(never)]
fn pop_seg(failed: bool) {
    PATH_STACK.with(|s| {
        if let Some(st) = s.borrow_mut().last_mut() {
            if failed {
                st.record();
            }
            st.stack.pop();
        }
    });
}

#[cold]
#[inline(never)]
fn record_path() {
    PATH_STACK.with(|s| {
        if let Some(st) = s.borrow_mut().last_mut() {
            st.record();
        }
    });
}

#[cold]
#[inline(never)]
fn record_path_with_key(key: &str) {
    PATH_STACK.with(|s| {
        if let Some(st) = s.borrow_mut().last_mut() {
            st.record_with_key(key);
        }
    });
}

#[cold]
#[inline(never)]
fn record_path_err(err: Error) -> Error {
    record_path();
    err
}

#[cfg(not(target_arch = "wasm32"))]
#[cold]
#[inline(never)]
fn finish_path_err(scope: PathScope, inner: Error) -> PathError {
    let state = scope.finish();
    PathError { path: state.recorded.unwrap_or_default(), inner }
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn path_scope_enter() {
    PATH_STACK.with(|s| s.borrow_mut().push(PathState::default()));
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn path_scope_ok() {
    PATH_STACK.with(|s| {
        s.borrow_mut().pop();
    });
}

#[cfg(target_arch = "wasm32")]
#[cold]
#[inline(never)]
fn path_scope_err(inner: Error) -> PathError {
    let state = PATH_STACK.with(|s| s.borrow_mut().pop()).unwrap_or_default();
    PathError { path: state.recorded.unwrap_or_default(), inner }
}

/// Shared cold error mapper for `#[derive(DeserializePath)]` / `#[derive(DeserializeDoc)]` /
/// `#[derive(DeserializeTagged)]`, eliminating per-type `.map_err(de::Error::custom)` closures.
#[cold]
#[inline(never)]
pub fn map_json_err<E: de::Error>(err: Error) -> E {
    E::custom(err)
}

/// Shared cold error for out-of-range unit enum indices in `#[derive(DeserializePath)]`.
#[cold]
#[inline(never)]
pub fn invalid_variant_index_err<E: de::Error>() -> E {
    E::custom("invalid variant index")
}

/// Deserialize `T` from `value`, recording the path to the first deserialization error.
#[inline]
pub fn deserialize_value<T: DeserializeOwned>(value: &Value) -> Result<T, PathError> {
    #[cfg(target_arch = "wasm32")]
    {
        path_scope_enter();
        match T::deserialize(ValuePathDeserializer { value }) {
            Ok(parsed) => {
                path_scope_ok();
                Ok(parsed)
            }
            Err(inner) => Err(path_scope_err(inner)),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let scope = PathScope::enter();
        match T::deserialize(ValuePathDeserializer { value }) {
            Ok(parsed) => {
                scope.finish_ok();
                Ok(parsed)
            }
            Err(inner) => Err(finish_path_err(scope, inner)),
        }
    }
}

/// Drop-in replacement for `serde_json::from_value` routed through [`ValuePathDeserializer`] so
/// command and UI deserialization shares one concrete `Value` deserializer across the binary.
#[inline]
pub fn from_value<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    from_value_ref(&value)
}

/// Deserialize `T` from `&serde_json::Value` through [`ValuePathDeserializer`].
#[inline]
pub fn from_value_ref<T: DeserializeOwned>(value: &Value) -> Result<T, Error> {
    T::deserialize(ValuePathDeserializer { value })
}

/// Deserialize `T` from JSON text through `serde_json::from_str::<Value>` and
/// [`ValuePathDeserializer`] so callers share one `Value` parser instead of monomorphizing
/// `serde_json::de::Deserializer<StrRead>` per type.
pub fn from_json_str<T: DeserializeOwned>(s: &str) -> Result<T, Error> {
    let value: Value = serde_json::from_str(s)?;
    from_value_ref(&value)
}

/// Deserialize `T` from UTF-8 JSON bytes through [`from_json_str`], avoiding per-type
/// `SliceRead` and `StrRead` monomorphizations.
pub fn from_json_bytes<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    let text = std::str::from_utf8(bytes).map_err(|why| Error::io(std::io::Error::new(std::io::ErrorKind::InvalidData, why)))?;
    from_json_str(text)
}

/// Concrete function pointer for deserializing a field through [`ValuePathDeserializer`].
/// Using a function pointer instead of a generic closure type prevents per-field closure
/// monomorphization across hundreds of `#[serde(deserialize_with = "...")]` sites.
pub type ValueDeFn<T> = for<'de> fn(ValuePathDeserializer<'de>) -> Result<T, Error>;

fn de_owned<T: DeserializeOwned>(d: ValuePathDeserializer<'_>) -> Result<T, Error> {
    T::deserialize(d)
}

/// Direct `serde_json::Map<String, Value>` field reader used by `#[derive(DeserializePath)]` to
/// decode command schema structs with exact [`PathError`] tracking and minimal monomorphized code.
pub struct PathObjReader {
    map: Map<String, Value>,
    scratch: Value,
    pushed_variant: bool,
}

enum OptNullState<'a> {
    Absent,
    Null,
    Present(&'a Value),
}

enum VecNullState {
    Absent,
    Null,
    Present(Vec<Value>),
}

impl Drop for PathObjReader {
    #[inline(never)]
    fn drop(&mut self) {
        if self.pushed_variant {
            pop_seg(false);
        }
    }
}

impl PathObjReader {
    #[inline(never)]
    pub fn deserialize_from<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UniqueObjVisitor;
        impl<'de> Visitor<'de> for UniqueObjVisitor {
            type Value = PathObjReader;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<PathObjReader, A::Error> {
                let mut map = Map::new();
                while let Some(key) = access.next_key::<String>()? {
                    if map.contains_key(&key) {
                        record_path_with_key(&key);
                        return Err(de::Error::custom(format!("duplicate field `{key}`")));
                    }
                    let value = access.next_value::<Value>()?;
                    map.insert(key, value);
                }
                Ok(PathObjReader { map, scratch: Value::Null, pushed_variant: false })
            }
        }
        deserializer.deserialize_map(UniqueObjVisitor)
    }

    #[inline(never)]
    pub fn take_tag(&mut self, tag_field: &'static str) -> Result<String, Error> {
        let Some(v) = self.map.remove(tag_field) else {
            return Err(Self::missing(tag_field));
        };
        match v {
            Value::String(s) => Ok(s),
            other => {
                push_key(tag_field);
                let err = invalid_type_err(&other, &"a string");
                pop_seg(false);
                Err(err)
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub fn unknown_variant(tag: &str, expected: &'static [&'static str]) -> Error {
        record_path();
        de::Error::unknown_variant(tag, expected)
    }

    #[cold]
    #[inline(never)]
    pub fn missing(key: &'static str) -> Error {
        record_path();
        de::Error::missing_field(key)
    }

    #[inline(never)]
    pub fn deny_unknown(&self, expected: &'static [&'static str]) -> Result<(), Error> {
        if let Some(k) = self.map.keys().next() {
            record_path_with_key(k);
            return Err(de::Error::unknown_field(k, expected));
        }
        Ok(())
    }

    #[inline(never)]
    fn take_opt_val(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Option<(&'static str, Value)>, Error> {
        let mut found: Option<(&'static str, Value)> = self.map.remove(key).map(|v| (key, v));
        for &alias in aliases {
            if let Some(v) = self.map.remove(alias) {
                if found.is_some() {
                    record_path_with_key(alias);
                    return Err(de::Error::duplicate_field(key));
                }
                found = Some((alias, v));
            }
        }
        Ok(found)
    }

    #[inline(never)]
    fn take_req_val(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<(&'static str, Value), Error> {
        self.take_opt_val(key, aliases)?.ok_or_else(|| Self::missing(key))
    }

    #[inline(never)]
    fn enter_req(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<&Value, Error> {
        let (k, v) = self.take_req_val(key, aliases)?;
        self.scratch = v;
        push_key(k);
        Ok(&self.scratch)
    }

    #[inline(never)]
    fn enter_opt(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Option<&Value>, Error> {
        let Some((k, v)) = self.take_opt_val(key, aliases)? else {
            return Ok(None);
        };
        self.scratch = v;
        push_key(k);
        Ok(Some(&self.scratch))
    }

    #[inline(never)]
    fn enter_opt_non_null(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Option<&Value>, Error> {
        let Some((k, v)) = self.take_opt_val(key, aliases)? else {
            return Ok(None);
        };
        if v.is_null() {
            return Ok(None);
        }
        self.scratch = v;
        push_key(k);
        Ok(Some(&self.scratch))
    }

    #[inline(never)]
    fn enter_read_opt_null(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<OptNullState<'_>, Error> {
        let Some((k, v)) = self.take_opt_val(key, aliases)? else {
            return Ok(OptNullState::Absent);
        };
        if v.is_null() {
            return Ok(OptNullState::Null);
        }
        self.scratch = v;
        push_key(k);
        Ok(OptNullState::Present(&self.scratch))
    }

    #[inline(never)]
    fn enter_vec_req(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Vec<Value>, Error> {
        let (k, v) = self.take_req_val(key, aliases)?;
        push_key(k);
        match v {
            Value::Array(arr) => Ok(arr),
            other => {
                let err = invalid_type_err(&other, &"a sequence");
                pop_seg(false);
                Err(err)
            }
        }
    }

    #[inline(never)]
    fn enter_vec_opt(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Option<Vec<Value>>, Error> {
        let Some((k, v)) = self.take_opt_val(key, aliases)? else {
            return Ok(None);
        };
        push_key(k);
        match v {
            Value::Array(arr) => Ok(Some(arr)),
            other => {
                let err = invalid_type_err(&other, &"a sequence");
                pop_seg(false);
                Err(err)
            }
        }
    }

    #[inline(never)]
    fn enter_vec_opt_null(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<VecNullState, Error> {
        let Some((k, v)) = self.take_opt_val(key, aliases)? else {
            return Ok(VecNullState::Absent);
        };
        if v.is_null() {
            return Ok(VecNullState::Null);
        }
        push_key(k);
        match v {
            Value::Array(arr) => Ok(VecNullState::Present(arr)),
            other => {
                let err = invalid_type_err(&other, &"a sequence");
                pop_seg(false);
                Err(err)
            }
        }
    }

    #[inline(never)]
    fn decode_vec_with<T>(arr: Vec<Value>, f: ValueDeFn<T>) -> Result<Vec<T>, Error> {
        let mut out = Vec::with_capacity(arr.len());
        for (idx, item) in arr.into_iter().enumerate() {
            push_seq(idx);
            let res = f(ValuePathDeserializer { value: &item });
            pop_seg(res.is_err());
            match res {
                Ok(v) => out.push(v),
                Err(e) => {
                    pop_seg(false);
                    return Err(e);
                }
            }
        }
        pop_seg(false);
        Ok(out)
    }

    #[inline(never)]
    pub fn decode_value_with<T>(val: &Value, f: ValueDeFn<T>) -> Result<T, Error> {
        f(ValuePathDeserializer { value: val }).map_err(record_path_err)
    }

    #[inline]
    pub fn decode_value<T: DeserializeOwned>(val: Value) -> Result<T, Error> {
        Self::decode_value_with(&val, de_owned)
    }

    #[inline(never)]
    pub fn req_with<T>(&mut self, key: &'static str, aliases: &'static [&'static str], f: ValueDeFn<T>) -> Result<T, Error> {
        let val = self.enter_req(key, aliases)?;
        let res = f(ValuePathDeserializer { value: val });
        pop_seg(res.is_err());
        res
    }

    #[inline]
    pub fn req_with_key<T>(&mut self, key: &'static str, f: ValueDeFn<T>) -> Result<T, Error> {
        self.req_with(key, &[], f)
    }

    #[inline(never)]
    pub fn def_fn_with<T>(&mut self, key: &'static str, aliases: &'static [&'static str], f: ValueDeFn<T>, def: fn() -> T) -> Result<T, Error> {
        let Some(val) = self.enter_opt(key, aliases)? else {
            return Ok(def());
        };
        let res = f(ValuePathDeserializer { value: val });
        pop_seg(res.is_err());
        res
    }

    #[inline]
    pub fn def_fn_with_key<T>(&mut self, key: &'static str, f: ValueDeFn<T>, def: fn() -> T) -> Result<T, Error> {
        self.def_fn_with(key, &[], f, def)
    }

    #[inline(never)]
    pub fn opt_with<T>(&mut self, key: &'static str, aliases: &'static [&'static str], f: ValueDeFn<T>) -> Result<Option<T>, Error> {
        let Some(val) = self.enter_opt(key, aliases)? else {
            return Ok(None);
        };
        let res = f(ValuePathDeserializer { value: val });
        pop_seg(res.is_err());
        res.map(Some)
    }

    #[inline]
    pub fn opt_with_key<T>(&mut self, key: &'static str, f: ValueDeFn<T>) -> Result<Option<T>, Error> {
        self.opt_with(key, &[], f)
    }

    /// Read an `Option<T>` field directly, treating absent or `null` as `None` without
    /// monomorphizing `ValuePathDeserializer::deserialize_option` / `OptionVisitor<T>`.
    #[inline(never)]
    pub fn opt_null_with<T>(&mut self, key: &'static str, aliases: &'static [&'static str], f: ValueDeFn<T>) -> Result<Option<T>, Error> {
        let Some(val) = self.enter_opt_non_null(key, aliases)? else {
            return Ok(None);
        };
        let res = f(ValuePathDeserializer { value: val });
        pop_seg(res.is_err());
        res.map(Some)
    }

    #[inline]
    pub fn opt_null<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Option<T>, Error> {
        self.opt_null_with(key, aliases, de_owned)
    }

    #[inline]
    pub fn opt_null_key<T: DeserializeOwned>(&mut self, key: &'static str) -> Result<Option<T>, Error> {
        self.opt_null_with(key, &[], de_owned)
    }

    #[inline(never)]
    pub fn read_into_opt_null_with<T>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        dst: &mut Option<T>,
        f: ValueDeFn<T>,
    ) -> Result<(), Error> {
        match self.enter_read_opt_null(key, aliases)? {
            OptNullState::Absent => Ok(()),
            OptNullState::Null => {
                *dst = None;
                Ok(())
            }
            OptNullState::Present(val) => {
                let res = f(ValuePathDeserializer { value: val });
                pop_seg(res.is_err());
                match res {
                    Ok(v) => {
                        *dst = Some(v);
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    #[inline]
    pub fn read_into_opt_null<T: DeserializeOwned>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        dst: &mut Option<T>,
    ) -> Result<(), Error> {
        self.read_into_opt_null_with(key, aliases, dst, de_owned)
    }

    #[inline]
    pub fn read_into_opt_null_key<T: DeserializeOwned>(&mut self, key: &'static str, dst: &mut Option<T>) -> Result<(), Error> {
        self.read_into_opt_null_with(key, &[], dst, de_owned)
    }

    /// Read a required `Vec<T>` field directly from a JSON array without monomorphizing
    /// `ValuePathDeserializer::deserialize_seq` / `VecVisitor<T>` / `SeqPathAccess`.
    #[inline(never)]
    pub fn vec_req_with<T>(&mut self, key: &'static str, aliases: &'static [&'static str], f: ValueDeFn<T>) -> Result<Vec<T>, Error> {
        let arr = self.enter_vec_req(key, aliases)?;
        Self::decode_vec_with(arr, f)
    }

    #[inline]
    pub fn vec_req<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Vec<T>, Error> {
        self.vec_req_with(key, aliases, de_owned)
    }

    #[inline]
    pub fn vec_req_key<T: DeserializeOwned>(&mut self, key: &'static str) -> Result<Vec<T>, Error> {
        self.vec_req_with(key, &[], de_owned)
    }

    #[inline(never)]
    pub fn vec_def_fn_with<T>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        f: ValueDeFn<T>,
        def: fn() -> Vec<T>,
    ) -> Result<Vec<T>, Error> {
        let Some(arr) = self.enter_vec_opt(key, aliases)? else {
            return Ok(def());
        };
        Self::decode_vec_with(arr, f)
    }

    #[inline]
    pub fn vec_def<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Vec<T>, Error> {
        self.vec_def_fn_with(key, aliases, de_owned, Vec::new)
    }

    #[inline]
    pub fn vec_def_key<T: DeserializeOwned>(&mut self, key: &'static str) -> Result<Vec<T>, Error> {
        self.vec_def_fn_with(key, &[], de_owned, Vec::new)
    }

    #[inline]
    pub fn vec_def_fn<T: DeserializeOwned>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        def: fn() -> Vec<T>,
    ) -> Result<Vec<T>, Error> {
        self.vec_def_fn_with(key, aliases, de_owned, def)
    }

    #[inline]
    pub fn vec_def_fn_key<T: DeserializeOwned>(&mut self, key: &'static str, def: fn() -> Vec<T>) -> Result<Vec<T>, Error> {
        self.vec_def_fn_with(key, &[], de_owned, def)
    }

    #[inline(never)]
    pub fn read_into_vec_with<T>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        dst: &mut Vec<T>,
        f: ValueDeFn<T>,
    ) -> Result<(), Error> {
        let Some(arr) = self.enter_vec_opt(key, aliases)? else {
            return Ok(());
        };
        *dst = Self::decode_vec_with(arr, f)?;
        Ok(())
    }

    #[inline]
    pub fn read_into_vec<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str], dst: &mut Vec<T>) -> Result<(), Error> {
        self.read_into_vec_with(key, aliases, dst, de_owned)
    }

    #[inline]
    pub fn read_into_vec_key<T: DeserializeOwned>(&mut self, key: &'static str, dst: &mut Vec<T>) -> Result<(), Error> {
        self.read_into_vec_with(key, &[], dst, de_owned)
    }

    #[inline(never)]
    pub fn opt_vec_with<T>(&mut self, key: &'static str, aliases: &'static [&'static str], f: ValueDeFn<T>) -> Result<Option<Vec<T>>, Error> {
        match self.enter_vec_opt_null(key, aliases)? {
            VecNullState::Absent | VecNullState::Null => Ok(None),
            VecNullState::Present(arr) => Self::decode_vec_with(arr, f).map(Some),
        }
    }

    #[inline]
    pub fn opt_vec<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Option<Vec<T>>, Error> {
        self.opt_vec_with(key, aliases, de_owned)
    }

    #[inline]
    pub fn opt_vec_key<T: DeserializeOwned>(&mut self, key: &'static str) -> Result<Option<Vec<T>>, Error> {
        self.opt_vec_with(key, &[], de_owned)
    }

    #[inline(never)]
    pub fn read_into_opt_vec_with<T>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        dst: &mut Option<Vec<T>>,
        f: ValueDeFn<T>,
    ) -> Result<(), Error> {
        match self.enter_vec_opt_null(key, aliases)? {
            VecNullState::Absent => Ok(()),
            VecNullState::Null => {
                *dst = None;
                Ok(())
            }
            VecNullState::Present(arr) => {
                *dst = Some(Self::decode_vec_with(arr, f)?);
                Ok(())
            }
        }
    }

    #[inline]
    pub fn read_into_opt_vec<T: DeserializeOwned>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        dst: &mut Option<Vec<T>>,
    ) -> Result<(), Error> {
        self.read_into_opt_vec_with(key, aliases, dst, de_owned)
    }

    #[inline]
    pub fn read_into_opt_vec_key<T: DeserializeOwned>(&mut self, key: &'static str, dst: &mut Option<Vec<T>>) -> Result<(), Error> {
        self.read_into_opt_vec_with(key, &[], dst, de_owned)
    }

    #[inline(never)]
    pub fn read_into_with<T>(&mut self, key: &'static str, aliases: &'static [&'static str], dst: &mut T, f: ValueDeFn<T>) -> Result<(), Error> {
        let Some(val) = self.enter_opt(key, aliases)? else {
            return Ok(());
        };
        let res = f(ValuePathDeserializer { value: val });
        pop_seg(res.is_err());
        match res {
            Ok(v) => {
                *dst = v;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    #[inline]
    pub fn read_into_with_key<T>(&mut self, key: &'static str, dst: &mut T, f: ValueDeFn<T>) -> Result<(), Error> {
        self.read_into_with(key, &[], dst, f)
    }

    #[inline]
    pub fn read_into<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str], dst: &mut T) -> Result<(), Error> {
        self.read_into_with(key, aliases, dst, de_owned)
    }

    #[inline]
    pub fn read_into_key<T: DeserializeOwned>(&mut self, key: &'static str, dst: &mut T) -> Result<(), Error> {
        self.read_into_with(key, &[], dst, de_owned)
    }

    #[inline]
    pub fn req<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<T, Error> {
        self.req_with(key, aliases, de_owned)
    }

    #[inline]
    pub fn req_key<T: DeserializeOwned>(&mut self, key: &'static str) -> Result<T, Error> {
        self.req_with(key, &[], de_owned)
    }

    /// Pop a required JSON object field `key` and run `f` on a nested [`PathObjReader`],
    /// preserving the exact [`PathError`] prefix for adjacently-tagged struct variants.
    #[inline(never)]
    pub fn with_sub_reader<T>(&mut self, key: &'static str, f: fn(PathObjReader) -> Result<T, Error>) -> Result<T, Error> {
        let (k, val) = self.take_req_val(key, &[])?;
        push_key(k);
        match val {
            Value::Object(map) => {
                let res = f(PathObjReader { map, scratch: Value::Null, pushed_variant: false });
                pop_seg(res.is_err());
                res
            }
            other => {
                let err = invalid_type_err(&other, &"a map");
                pop_seg(false);
                Err(err)
            }
        }
    }

    #[inline]
    pub fn def<T: DeserializeOwned + Default>(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<T, Error> {
        self.def_fn_with(key, aliases, de_owned, T::default)
    }

    #[inline]
    pub fn def_key<T: DeserializeOwned + Default>(&mut self, key: &'static str) -> Result<T, Error> {
        self.def_fn_with(key, &[], de_owned, T::default)
    }

    #[inline]
    pub fn def_fn<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str], def: fn() -> T) -> Result<T, Error> {
        self.def_fn_with(key, aliases, de_owned, def)
    }

    #[inline]
    pub fn def_fn_key<T: DeserializeOwned>(&mut self, key: &'static str, def: fn() -> T) -> Result<T, Error> {
        self.def_fn_with(key, &[], de_owned, def)
    }

    #[inline]
    pub fn opt<T: DeserializeOwned>(&mut self, key: &'static str, aliases: &'static [&'static str]) -> Result<Option<T>, Error> {
        self.opt_with(key, aliases, de_owned)
    }

    #[inline]
    pub fn opt_key<T: DeserializeOwned>(&mut self, key: &'static str) -> Result<Option<T>, Error> {
        self.opt_with(key, &[], de_owned)
    }

    #[inline(never)]
    pub fn read_into_opt_with<T>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        dst: &mut Option<T>,
        f: ValueDeFn<T>,
    ) -> Result<(), Error> {
        let Some(val) = self.enter_opt(key, aliases)? else {
            return Ok(());
        };
        let res = f(ValuePathDeserializer { value: val });
        pop_seg(res.is_err());
        match res {
            Ok(v) => {
                *dst = Some(v);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    #[inline]
    pub fn read_into_opt<T: DeserializeOwned>(
        &mut self,
        key: &'static str,
        aliases: &'static [&'static str],
        dst: &mut Option<T>,
    ) -> Result<(), Error> {
        self.read_into_opt_with(key, aliases, dst, de_owned)
    }

    #[inline]
    pub fn read_into_opt_key<T: DeserializeOwned>(&mut self, key: &'static str, dst: &mut Option<T>) -> Result<(), Error> {
        self.read_into_opt_with(key, &[], dst, de_owned)
    }

    #[inline]
    pub fn def_with<T: Default>(&mut self, key: &'static str, aliases: &'static [&'static str], f: ValueDeFn<T>) -> Result<T, Error> {
        self.def_fn_with(key, aliases, f, T::default)
    }

    #[inline]
    pub fn def_with_key<T: Default>(&mut self, key: &'static str, f: ValueDeFn<T>) -> Result<T, Error> {
        self.def_fn_with(key, &[], f, T::default)
    }

    #[inline(never)]
    pub fn decode_rest_with<T>(mut self, f: ValueDeFn<T>) -> Result<T, Error> {
        let rest = Value::Object(std::mem::take(&mut self.map));
        let res = f(ValuePathDeserializer { value: &rest });
        if res.is_err() {
            record_path();
        }
        res
    }

    #[inline]
    pub fn decode_rest<T: DeserializeOwned>(self) -> Result<T, Error> {
        self.decode_rest_with(de_owned)
    }

    pub fn into_value(mut self) -> Value {
        Value::Object(std::mem::take(&mut self.map))
    }
}

/// Shared unit-only enum deserializer used by `#[derive(DeserializePath)]`.
/// Collapses hundreds of per-enum `__FieldVisitor` / `__Visitor` / `visit_enum` monomorphizations
/// into one shared visitor table lookup while keeping exact serde JSON/value/map-key semantics.
#[inline(never)]
pub fn deserialize_unit_enum<'de, D: Deserializer<'de>>(
    deserializer: D,
    name: &'static str,
    pairs: &'static [(&'static str, u16)],
    expected: &'static [&'static str],
) -> Result<u16, D::Error> {
    struct UnitVariantSeed {
        pairs: &'static [(&'static str, u16)],
        expected: &'static [&'static str],
    }

    impl<'de> DeserializeSeed<'de> for UnitVariantSeed {
        type Value = u16;

        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<u16, D::Error> {
            deserializer.deserialize_identifier(UnitVariantVisitor { pairs: self.pairs, expected: self.expected })
        }
    }

    struct UnitVariantVisitor {
        pairs: &'static [(&'static str, u16)],
        expected: &'static [&'static str],
    }

    #[inline(never)]
    fn lookup_unit_variant(s: &str, pairs: &[(&str, u16)]) -> Option<u16> {
        for &(key, idx) in pairs {
            if key == s {
                return Some(idx);
            }
        }
        None
    }

    impl<'de> Visitor<'de> for UnitVariantVisitor {
        type Value = u16;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("variant identifier")
        }

        fn visit_u64<E: de::Error>(self, value: u64) -> Result<u16, E> {
            if let Ok(idx) = usize::try_from(value)
                && idx < self.expected.len()
                && let Ok(v) = u16::try_from(idx)
            {
                return Ok(v);
            }
            Err(de::Error::invalid_value(Unexpected::Unsigned(value), &"variant index"))
        }

        fn visit_str<E: de::Error>(self, value: &str) -> Result<u16, E> {
            lookup_unit_variant(value, self.pairs).ok_or_else(|| de::Error::unknown_variant(value, self.expected))
        }

        fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<u16, E> {
            match std::str::from_utf8(value) {
                Ok(s) => lookup_unit_variant(s, self.pairs).ok_or_else(|| de::Error::unknown_variant(s, self.expected)),
                Err(_) => Err(de::Error::invalid_value(Unexpected::Bytes(value), &self)),
            }
        }
    }

    struct UnitEnumVisitor {
        pairs: &'static [(&'static str, u16)],
        expected: &'static [&'static str],
    }

    impl<'de> Visitor<'de> for UnitEnumVisitor {
        type Value = u16;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("enum variant")
        }

        fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<u16, A::Error> {
            let (idx, variant) = data.variant_seed(UnitVariantSeed { pairs: self.pairs, expected: self.expected })?;
            variant.unit_variant()?;
            Ok(idx)
        }
    }

    deserializer.deserialize_enum(name, expected, UnitEnumVisitor { pairs, expected })
}

/// Implement `serde::Serialize` and `serde::Deserialize` for a unit-only enum inside
/// `solidcraft-geom` using the shared [`deserialize_unit_enum`] visitor and `serialize_str`,
/// eliminating per-enum serde visitor/field-visitor monomorphizations.
#[allow(unused_macros)]
macro_rules! impl_unit_enum_serde {
    ($ty:ident, [ $( $var:ident => $name:literal ),+ $(,)? ]) => {
        impl serde::Serialize for $ty {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                let s = match self {
                    $( Self::$var => $name, )+
                };
                serializer.serialize_str(s)
            }
        }
        impl<'de> serde::Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
                const VARIANTS: &[$ty] = &[ $( $ty::$var, )+ ];
                const EXPECTED: &[&str] = &[ $( $name, )+ ];
                const PAIRS: &[(&str, u16)] = &{
                    let mut out = [("", 0u16); EXPECTED.len()];
                    let mut i = 0;
                    while i < EXPECTED.len() {
                        out[i] = (EXPECTED[i], i as u16);
                        i += 1;
                    }
                    out
                };
                let idx = $crate::path_de::deserialize_unit_enum(deserializer, stringify!($ty), PAIRS, EXPECTED)?;
                VARIANTS.get(usize::from(idx)).copied().ok_or_else(|| serde::de::Error::custom("invalid variant index"))
            }
        }
    };
}
#[allow(unused_imports)]
pub(crate) use impl_unit_enum_serde;

/// Shared externally-tagged enum reader used by `#[derive(DeserializePath)]` for data enums
/// without `#[serde(tag = ...)]`, eliminating per-enum `FieldVisitor` / `Visitor` / multi-backend
/// serde monomorphization while preserving exact [`PathError`] paths.
pub struct ExtEnumReader {
    variant: String,
    payload: Option<Value>,
}

impl ExtEnumReader {
    #[inline(never)]
    pub fn deserialize_from<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ExtEnumVisitor;
        impl<'de> Visitor<'de> for ExtEnumVisitor {
            type Value = ExtEnumReader;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("string or map")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<ExtEnumReader, E> {
                Ok(ExtEnumReader { variant: value.to_owned(), payload: None })
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<ExtEnumReader, E> {
                Ok(ExtEnumReader { variant: value, payload: None })
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<ExtEnumReader, A::Error> {
                let Some((variant, value)) = access.next_entry::<String, Value>()? else {
                    record_path();
                    return Err(de::Error::invalid_value(Unexpected::Map, &"map with a single key"));
                };
                if access.next_key::<de::IgnoredAny>()?.is_some() {
                    record_path();
                    return Err(de::Error::invalid_value(Unexpected::Map, &"map with a single key"));
                }
                Ok(ExtEnumReader { variant, payload: Some(value) })
            }
        }
        deserializer.deserialize_any(ExtEnumVisitor)
    }

    pub fn variant(&self) -> &str {
        &self.variant
    }

    #[inline(never)]
    pub fn unit(self) -> Result<(), Error> {
        match self.payload {
            None | Some(Value::Null) => Ok(()),
            Some(other) => {
                push_key(&self.variant);
                let err = invalid_type_err(&other, &"unit");
                pop_seg(false);
                Err(err)
            }
        }
    }

    #[inline(never)]
    pub fn newtype_with<T>(self, f: ValueDeFn<T>) -> Result<T, Error> {
        push_key(&self.variant);
        let res = match self.payload {
            Some(val) => f(ValuePathDeserializer { value: &val }),
            None => Err(invalid_unit_variant_err("newtype variant")),
        };
        pop_seg(res.is_err());
        res
    }

    #[inline(never)]
    pub fn newtype<T: DeserializeOwned>(self) -> Result<T, Error> {
        self.newtype_with(de_owned)
    }

    #[inline(never)]
    pub fn tuple<T: DeserializeOwned>(self) -> Result<T, Error> {
        push_key(&self.variant);
        let res = match self.payload {
            Some(ref val @ Value::Array(_)) => T::deserialize(ValuePathDeserializer { value: val }),
            Some(ref other) => Err(invalid_type_err(other, &"tuple variant")),
            None => Err(invalid_unit_variant_err("tuple variant")),
        };
        pop_seg(res.is_err());
        res
    }

    #[inline(never)]
    pub fn struct_reader(self) -> Result<PathObjReader, Error> {
        push_key(&self.variant);
        match self.payload {
            Some(Value::Object(map)) => Ok(PathObjReader { map, scratch: Value::Null, pushed_variant: true }),
            Some(other) => {
                let err = invalid_type_err(&other, &"struct variant");
                pop_seg(false);
                Err(err)
            }
            None => {
                let err = invalid_unit_variant_err("struct variant");
                pop_seg(false);
                Err(err)
            }
        }
    }
}

#[cold]
#[inline(never)]
fn unexpected_of(value: &Value) -> Unexpected<'_> {
    match value {
        Value::Null => Unexpected::Unit,
        Value::Bool(b) => Unexpected::Bool(*b),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Unexpected::Unsigned(u)
            } else if let Some(i) = n.as_i64() {
                Unexpected::Signed(i)
            } else {
                Unexpected::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Unexpected::Str(s),
        Value::Array(_) => Unexpected::Seq,
        Value::Object(_) => Unexpected::Map,
    }
}

#[cold]
#[inline(never)]
fn invalid_type_err(value: &Value, exp: &dyn Expected) -> Error {
    record_path();
    de::Error::invalid_type(unexpected_of(value), exp)
}

#[cold]
#[inline(never)]
fn invalid_length_err(len: usize, expected: &'static str) -> Error {
    record_path();
    de::Error::invalid_length(len, &expected)
}

#[cold]
#[inline(never)]
fn invalid_enum_map_err() -> Error {
    record_path();
    de::Error::invalid_value(Unexpected::Map, &"map with a single key")
}

#[cold]
#[inline(never)]
fn invalid_unit_variant_err(expected: &'static str) -> Error {
    record_path();
    de::Error::invalid_type(Unexpected::UnitVariant, &expected)
}

#[cold]
#[inline(never)]
fn missing_map_value_err() -> Error {
    record_path();
    de::Error::custom("value is missing")
}

fn visit_number<'de, V: Visitor<'de>>(n: &Number, visitor: V) -> Result<V::Value, Error> {
    if let Some(u) = n.as_u64() {
        visitor.visit_u64(u)
    } else if let Some(i) = n.as_i64() {
        visitor.visit_i64(i)
    } else if let Some(f) = n.as_f64() {
        visitor.visit_f64(f)
    } else {
        visitor.visit_unit()
    }
    .map_err(record_path_err)
}

#[inline(never)]
fn check_remaining(remaining: usize, total: usize, expected: &'static str) -> Result<(), Error> {
    if remaining == 0 { Ok(()) } else { Err(invalid_length_err(total, expected)) }
}

#[inline(never)]
fn enter_enum(value: &Value) -> Result<(&str, Option<&Value>), Error> {
    match value {
        Value::Object(map) => {
            let mut iter = map.iter();
            match (iter.next(), iter.next()) {
                (Some((variant, val)), None) => Ok((variant.as_str(), Some(val))),
                _ => Err(invalid_enum_map_err()),
            }
        }
        Value::String(variant) => Ok((variant.as_str(), None)),
        other => Err(invalid_type_err(other, &"string or map")),
    }
}

#[inline]
fn visit_array_path<'de, V: Visitor<'de>>(array: &'de [Value], visitor: V) -> Result<V::Value, Error> {
    let len = array.len();
    let mut seq = SeqPathAccess { iter: array.iter(), index: 0 };
    let out = visitor.visit_seq(&mut seq).map_err(record_path_err)?;
    check_remaining(seq.iter.len(), len, "fewer elements in array")?;
    Ok(out)
}

#[inline]
fn visit_map_path<'de, V: Visitor<'de>>(map: &'de Map<String, Value>, visitor: V) -> Result<V::Value, Error> {
    let len = map.len();
    let mut access = MapPathAccess { iter: map.iter(), value: None };
    let out = visitor.visit_map(&mut access).map_err(record_path_err)?;
    check_remaining(access.iter.len(), len, "fewer elements in map")?;
    Ok(out)
}

pub struct ValuePathDeserializer<'de> {
    value: &'de Value,
}

impl<'de> ValuePathDeserializer<'de> {
    /// Wrap a `serde_json::Value` reference for direct path-tracking deserialization.
    pub fn new(value: &'de Value) -> Self {
        Self { value }
    }
}

macro_rules! deserialize_value_number {
    ($method:ident) => {
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            match self.value {
                Value::Number(n) => visit_number(n, visitor),
                other => Err(invalid_type_err(other, &visitor)),
            }
        }
    };
}

impl<'de> Deserializer<'de> for ValuePathDeserializer<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Null => visitor.visit_unit().inspect_err(|_| record_path()),
            Value::Bool(v) => visitor.visit_bool(*v).inspect_err(|_| record_path()),
            Value::Number(n) => visit_number(n, visitor),
            Value::String(v) => visitor.visit_borrowed_str(v).inspect_err(|_| record_path()),
            Value::Array(v) => visit_array_path(v, visitor),
            Value::Object(v) => visit_map_path(v, visitor),
        }
    }

    deserialize_value_number!(deserialize_i8);
    deserialize_value_number!(deserialize_i16);
    deserialize_value_number!(deserialize_i32);
    deserialize_value_number!(deserialize_i64);
    deserialize_value_number!(deserialize_i128);
    deserialize_value_number!(deserialize_u8);
    deserialize_value_number!(deserialize_u16);
    deserialize_value_number!(deserialize_u32);
    deserialize_value_number!(deserialize_u64);
    deserialize_value_number!(deserialize_u128);
    deserialize_value_number!(deserialize_f32);
    deserialize_value_number!(deserialize_f64);

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Bool(v) => visitor.visit_bool(*v).inspect_err(|_| record_path()),
            other => Err(invalid_type_err(other, &visitor)),
        }
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::String(v) => visitor.visit_borrowed_str(v).inspect_err(|_| record_path()),
            other => Err(invalid_type_err(other, &visitor)),
        }
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::String(v) => visitor.visit_borrowed_str(v).inspect_err(|_| record_path()),
            Value::Array(v) => visit_array_path(v, visitor),
            other => Err(invalid_type_err(other, &visitor)),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Null => visitor.visit_none(),
            value => visitor.visit_some(ValuePathDeserializer { value }),
        }
        .map_err(record_path_err)
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Null => visitor.visit_unit().map_err(record_path_err),
            other => Err(invalid_type_err(other, &visitor)),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(ValuePathDeserializer { value: self.value }).map_err(record_path_err)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Array(v) => visit_array_path(v, visitor),
            other => Err(invalid_type_err(other, &visitor)),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(self, _name: &'static str, _len: usize, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Object(v) => visit_map_path(v, visitor),
            other => Err(invalid_type_err(other, &visitor)),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(self, _name: &'static str, _fields: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        match self.value {
            Value::Object(v) => visit_map_path(v, visitor),
            Value::Array(v) => visit_array_path(v, visitor),
            other => Err(invalid_type_err(other, &visitor)),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(self, _name: &'static str, _variants: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        let (variant, payload) = enter_enum(self.value)?;
        visitor.visit_enum(EnumPathAccess { variant, value: payload }).map_err(record_path_err)
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }
}

struct SeqPathAccess<'de> {
    iter: std::slice::Iter<'de, Value>,
    index: usize,
}

impl<'de> SeqPathAccess<'de> {
    #[inline(never)]
    fn next_value(&mut self) -> Option<&'de Value> {
        let value = self.iter.next()?;
        let index = self.index;
        self.index += 1;
        push_seq(index);
        Some(value)
    }
}

impl<'de> SeqAccess<'de> for SeqPathAccess<'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, Error> {
        let Some(value) = self.next_value() else {
            return Ok(None);
        };
        let res = seed.deserialize(ValuePathDeserializer { value });
        pop_seg(res.is_err());
        res.map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        match self.iter.size_hint() {
            (lower, Some(upper)) if lower == upper => Some(upper),
            _ => None,
        }
    }
}

struct MapPathAccess<'de> {
    iter: serde_json::map::Iter<'de>,
    value: Option<(&'de str, &'de Value)>,
}

impl<'de> MapPathAccess<'de> {
    #[inline(never)]
    fn next_key(&mut self) -> Option<&'de str> {
        let (key, value) = self.iter.next()?;
        let key_str = key.as_str();
        self.value = Some((key_str, value));
        Some(key_str)
    }

    #[inline(never)]
    fn take_value(&mut self) -> Result<&'de Value, Error> {
        let Some((key, value)) = self.value.take() else {
            return Err(missing_map_value_err());
        };
        push_key(key);
        Ok(value)
    }
}

impl<'de> MapAccess<'de> for MapPathAccess<'de> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Error> {
        let Some(key_str) = self.next_key() else {
            return Ok(None);
        };
        seed.deserialize(MapKeyDeserializer { key: key_str }).map(Some).inspect_err(|_| {
            record_path_with_key(key_str);
        })
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        let value = self.take_value()?;
        let res = seed.deserialize(ValuePathDeserializer { value });
        pop_seg(res.is_err());
        res
    }

    fn size_hint(&self) -> Option<usize> {
        match self.iter.size_hint() {
            (lower, Some(upper)) if lower == upper => Some(upper),
            _ => None,
        }
    }
}

struct EnumPathAccess<'de> {
    variant: &'de str,
    value: Option<&'de Value>,
}

impl<'de> EnumAccess<'de> for EnumPathAccess<'de> {
    type Error = Error;
    type Variant = VariantPathAccess<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self::Variant), Error> {
        let EnumPathAccess { variant, value } = self;
        match seed.deserialize(variant.into_deserializer()) {
            Ok(v) => Ok((v, VariantPathAccess { variant, value })),
            Err(err) => {
                record_path();
                Err(err)
            }
        }
    }
}

struct VariantPathAccess<'de> {
    variant: &'de str,
    value: Option<&'de Value>,
}

impl<'de> VariantAccess<'de> for VariantPathAccess<'de> {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        match self.value {
            None | Some(Value::Null) => Ok(()),
            Some(other) => {
                push_key(self.variant);
                let err = invalid_type_err(other, &"unit");
                pop_seg(false);
                Err(err)
            }
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Error> {
        push_key(self.variant);
        let res = match self.value {
            Some(value) => seed.deserialize(ValuePathDeserializer { value }),
            None => Err(invalid_unit_variant_err("newtype variant")),
        };
        pop_seg(res.is_err());
        res
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Error> {
        push_key(self.variant);
        let res = match self.value {
            Some(Value::Array(v)) => {
                if v.is_empty() {
                    visitor.visit_unit().inspect_err(|_| record_path())
                } else {
                    visit_array_path(v, visitor)
                }
            }
            Some(other) => Err(invalid_type_err(other, &"tuple variant")),
            None => Err(invalid_unit_variant_err("tuple variant")),
        };
        pop_seg(false);
        res
    }

    fn struct_variant<V: Visitor<'de>>(self, _fields: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        push_key(self.variant);
        let res = match self.value {
            Some(Value::Object(v)) => visit_map_path(v, visitor),
            Some(other) => Err(invalid_type_err(other, &"struct variant")),
            None => Err(invalid_unit_variant_err("struct variant")),
        };
        pop_seg(false);
        res
    }
}

struct MapKeyDeserializer<'de> {
    key: &'de str,
}

enum ParsedKeyNum {
    U64(u64),
    I64(i64),
    F64(f64),
}

fn parse_json_key_number(key: &str) -> Result<ParsedKeyNum, Error> {
    if !matches!(key.as_bytes().first(), Some(b'0'..=b'9' | b'-')) {
        return Err(de::Error::custom("key must be a number"));
    }
    if let Ok(u) = key.parse::<u64>() {
        return Ok(ParsedKeyNum::U64(u));
    }
    if let Ok(i) = key.parse::<i64>() {
        return Ok(ParsedKeyNum::I64(i));
    }
    if let Ok(f) = key.parse::<f64>()
        && f.is_finite()
    {
        return Ok(ParsedKeyNum::F64(f));
    }
    Err(de::Error::custom("key must be a number"))
}

impl<'de> MapKeyDeserializer<'de> {
    fn deserialize_num<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match parse_json_key_number(self.key)? {
            ParsedKeyNum::U64(u) => visitor.visit_u64(u),
            ParsedKeyNum::I64(i) => visitor.visit_i64(i),
            ParsedKeyNum::F64(f) => visitor.visit_f64(f),
        }
    }
}

macro_rules! deserialize_key_number {
    ($method:ident) => {
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            self.deserialize_num(visitor)
        }
    };
}

impl<'de> Deserializer<'de> for MapKeyDeserializer<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_borrowed_str(self.key)
    }

    deserialize_key_number!(deserialize_i8);
    deserialize_key_number!(deserialize_i16);
    deserialize_key_number!(deserialize_i32);
    deserialize_key_number!(deserialize_i64);
    deserialize_key_number!(deserialize_u8);
    deserialize_key_number!(deserialize_u16);
    deserialize_key_number!(deserialize_u32);
    deserialize_key_number!(deserialize_u64);
    deserialize_key_number!(deserialize_f32);
    deserialize_key_number!(deserialize_f64);

    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if !matches!(self.key.as_bytes().first(), Some(b'0'..=b'9' | b'-')) {
            return Err(de::Error::custom("key must be a number"));
        }
        let n = self.key.parse::<i128>().map_err(|_| de::Error::custom("key must be a number"))?;
        visitor.visit_i128(n)
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if !matches!(self.key.as_bytes().first(), Some(b'0'..=b'9')) {
            return Err(de::Error::custom("key must be a number"));
        }
        let n = self.key.parse::<u128>().map_err(|_| de::Error::custom("key must be a number"))?;
        visitor.visit_u128(n)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.key {
            "true" => visitor.visit_bool(true),
            "false" => visitor.visit_bool(false),
            other => Err(de::Error::invalid_type(Unexpected::Str(other), &visitor)),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(self, name: &'static str, variants: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        self.key.into_deserializer().deserialize_enum(name, variants, visitor)
    }

    serde::forward_to_deserialize_any! {
        char str string bytes byte_buf unit unit_struct seq tuple tuple_struct
        map struct identifier ignored_any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum SampleUnit {
        Alpha,
        Beta,
    }

    impl<'de> de::Deserialize<'de> for SampleUnit {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            const PAIRS: &[(&str, u16)] = &[("alpha", 0), ("a_alias", 0), ("beta", 1)];
            const EXPECTED: &[&str] = &["alpha", "beta"];
            match deserialize_unit_enum(deserializer, "SampleUnit", PAIRS, EXPECTED)? {
                0 => Ok(Self::Alpha),
                1 => Ok(Self::Beta),
                _ => Err(de::Error::custom("invalid variant index")),
            }
        }
    }

    #[derive(Debug, PartialEq)]
    enum SampleExt {
        Unit,
        Newtype(u32),
        Pair(u32, String),
        Struct { x: u32, extra: BTreeMap<String, u32> },
    }

    impl<'de> de::Deserialize<'de> for SampleExt {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let ext = ExtEnumReader::deserialize_from(deserializer)?;
            match ext.variant() {
                "Unit" => {
                    ext.unit().map_err(de::Error::custom)?;
                    Ok(Self::Unit)
                }
                "Newtype" => ext.newtype().map(Self::Newtype).map_err(de::Error::custom),
                "Pair" => {
                    let (a, b) = ext.tuple().map_err(de::Error::custom)?;
                    Ok(Self::Pair(a, b))
                }
                "Struct" => {
                    let mut r = ext.struct_reader().map_err(de::Error::custom)?;
                    let x = r.req("x", &[]).map_err(de::Error::custom)?;
                    let extra = r.decode_rest().map_err(de::Error::custom)?;
                    Ok(Self::Struct { x, extra })
                }
                other => Err(de::Error::custom(PathObjReader::unknown_variant(other, &["Unit", "Newtype", "Pair", "Struct"]))),
            }
        }
    }

    #[test]
    fn unit_enum_json_value_alias_and_map_keys() {
        let a: SampleUnit = serde_json::from_str("\"alpha\"").unwrap();
        assert_eq!(a, SampleUnit::Alpha);
        let a_alias: SampleUnit = from_value(serde_json::json!("a_alias")).unwrap();
        assert_eq!(a_alias, SampleUnit::Alpha);
        let b_obj: SampleUnit = deserialize_value(&serde_json::json!({"beta": null})).unwrap();
        assert_eq!(b_obj, SampleUnit::Beta);

        let map: BTreeMap<SampleUnit, u32> = deserialize_value(&serde_json::json!({"alpha": 1, "beta": 2})).unwrap();
        assert_eq!(map.get(&SampleUnit::Alpha), Some(&1));
        assert_eq!(map.get(&SampleUnit::Beta), Some(&2));

        let err = deserialize_value::<BTreeMap<String, SampleUnit>>(&serde_json::json!({"k": "nope"})).unwrap_err();
        assert_eq!(err.path(), "k");
        let err_payload = deserialize_value::<BTreeMap<String, SampleUnit>>(&serde_json::json!({"k": {"beta": 7}})).unwrap_err();
        assert_eq!(err_payload.path(), "k.beta");
    }

    #[test]
    fn ext_enum_variants_and_exact_error_paths() {
        assert_eq!(deserialize_value::<SampleExt>(&serde_json::json!("Unit")).unwrap(), SampleExt::Unit);
        assert_eq!(deserialize_value::<SampleExt>(&serde_json::json!({"Unit": null})).unwrap(), SampleExt::Unit);
        assert_eq!(deserialize_value::<SampleExt>(&serde_json::json!({"Newtype": 42})).unwrap(), SampleExt::Newtype(42));
        assert_eq!(deserialize_value::<SampleExt>(&serde_json::json!({"Pair": [7, "hi"]})).unwrap(), SampleExt::Pair(7, "hi".into()));
        let parsed: SampleExt = serde_json::from_str(r#"{"Struct":{"x":5,"y":9}}"#).unwrap();
        assert_eq!(parsed, SampleExt::Struct { x: 5, extra: BTreeMap::from([("y".into(), 9)]) });

        let err_unit = deserialize_value::<BTreeMap<String, SampleExt>>(&serde_json::json!({"a": {"Unit": 1}})).unwrap_err();
        assert_eq!(err_unit.path(), "a.Unit");

        let err_newtype = deserialize_value::<BTreeMap<String, SampleExt>>(&serde_json::json!({"a": {"Newtype": "bad"}})).unwrap_err();
        assert_eq!(err_newtype.path(), "a.Newtype");

        let err_tuple = deserialize_value::<BTreeMap<String, SampleExt>>(&serde_json::json!({"a": {"Pair": [1, 2]}})).unwrap_err();
        assert_eq!(err_tuple.path(), "a.Pair[1]");

        let err_struct_x = deserialize_value::<BTreeMap<String, SampleExt>>(&serde_json::json!({"a": {"Struct": {"x": "bad"}}})).unwrap_err();
        assert_eq!(err_struct_x.path(), "a.Struct.x");

        let err_struct_rest =
            deserialize_value::<BTreeMap<String, SampleExt>>(&serde_json::json!({"a": {"Struct": {"x": 1, "y": "bad"}}})).unwrap_err();
        assert_eq!(err_struct_rest.path(), "a.Struct.y");

        let err_unknown = deserialize_value::<BTreeMap<String, SampleExt>>(&serde_json::json!({"a": "Nope"})).unwrap_err();
        assert_eq!(err_unknown.path(), "a");
    }

    #[test]
    fn direct_opt_null_and_vec_readers_preserve_exact_paths() {
        #[derive(Debug, PartialEq)]
        struct DirectRec {
            opt: Option<u32>,
            items: Vec<u32>,
            opt_items: Option<Vec<u32>>,
        }
        impl<'de> de::Deserialize<'de> for DirectRec {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let mut r = PathObjReader::deserialize_from(deserializer)?;
                let opt = r.opt_null_key("opt").map_err(map_json_err)?;
                let items = r.vec_req_key("items").map_err(map_json_err)?;
                let opt_items = r.opt_vec_key("opt_items").map_err(map_json_err)?;
                Ok(Self { opt, items, opt_items })
            }
        }

        assert_eq!(
            deserialize_value::<DirectRec>(&serde_json::json!({"items": [1, 2]})).unwrap(),
            DirectRec { opt: None, items: vec![1, 2], opt_items: None }
        );
        assert_eq!(
            deserialize_value::<DirectRec>(&serde_json::json!({"opt": null, "items": [], "opt_items": null})).unwrap(),
            DirectRec { opt: None, items: vec![], opt_items: None }
        );
        assert_eq!(
            deserialize_value::<DirectRec>(&serde_json::json!({"opt": 7, "items": [3], "opt_items": [4, 5]})).unwrap(),
            DirectRec { opt: Some(7), items: vec![3], opt_items: Some(vec![4, 5]) }
        );

        let e1 = deserialize_value::<DirectRec>(&serde_json::json!({"items": [1, "bad"]})).unwrap_err();
        assert_eq!(e1.path(), "items[1]");
        let e2 = deserialize_value::<DirectRec>(&serde_json::json!({"items": 5})).unwrap_err();
        assert_eq!(e2.path(), "items");
        let e3 = deserialize_value::<DirectRec>(&serde_json::json!({"items": [], "opt_items": [1, "bad"]})).unwrap_err();
        assert_eq!(e3.path(), "opt_items[1]");
        let e4 = deserialize_value::<DirectRec>(&serde_json::json!({"opt": "bad", "items": []})).unwrap_err();
        assert_eq!(e4.path(), "opt");
    }
}
