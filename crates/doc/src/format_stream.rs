//! The design validator: zero-DOM streaming validation of a design's JSON text.
//!
//! Every rule a design file must meet before it is deserialised (numbers and depth, face anchors,
//! configuration rules and styles, sketch sizes, versioned and offset geometry, emboss targets,
//! 3D curves, body transfers, profile selections) lives here, once, and runs
//! directly over the JSON text without building a whole-document `serde_json::Value` tree. Files
//! of the current format are validated as they are read; older ones are upgraded as a `Value`,
//! written back out as text, and validated by this same code ([`super::read`]). The ceilings on
//! the top-level record lists are the one exception: they are checked on the raw text before
//! anything is built or upgraded, by [`crate::json_budget::peek_header`].

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, value::RawValue};

use crate::format::MAX_REAL;
use crate::json_budget::{
    BorrowedKey, MAX_SMALL_VALUE_BYTES, MAX_VALUE_MEMORY_BYTES, NumberDepthSeed, check_numbers_str, from_str_bounded, from_str_bounded_typed,
};
use crate::profile_refs::{MAX_MODEL_WHOLE_HOLES, MAX_SIDED_CURVES, MAX_SIDED_LOOP_CURVES, MAX_SIDED_PROFILES};
use crate::{DocError, Result};

/// Upper bound on arrays and objects visited looking for face anchors.
const MAX_ANCHOR_VISITS: usize = 2_000_000;

/// Keys the face-anchor walk does not enter (bulk geometry and payloads that hold no anchors).
fn skips_anchors(key: &str) -> bool {
    matches!(key, "sketch" | "meshes" | "step" | "configs" | "appearances" | "materials")
}

fn validate_raw_face_anchor(raw: Option<&RawValue>) -> Result<()> {
    let Some(raw) = raw.filter(|raw| raw.get() != "null") else { return Ok(()) };
    // An extrude-cap attachment can store 2,000 curve names of 128 bytes, plus their JSON value slots.
    let anchor = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES).map_err(|e| DocError::Invalid(format!("invalid face anchor: {e}")))?;
    crate::face_anchor::validate_face_anchor_json(&anchor)
}

/// Validate a design's JSON text (the file itself for the current format, an upgraded older one
/// written back out) in a single streaming pass without building a whole-document
/// `serde_json::Value`. The only design validator: add a design rule here and nowhere else.
pub(crate) fn validate_raw_streaming(s: &str) -> Result<()> {
    struct Root<'a> {
        error: &'a mut Option<DocError>,
    }
    impl<'de> Visitor<'de> for Root<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a SolidCraft design JSON object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            let mut total_offset_roles = 0usize;
            let mut anchor_visited = 1usize;
            while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                match key.0.as_ref() {
                    "metadata" | "drawings" => {
                        map.next_value::<IgnoredAny>()?;
                    }
                    "components" => {
                        map.next_value_seed(ComponentsSeed { error: self.error, anchor_visited: &mut anchor_visited })?;
                    }
                    "links" => {
                        map.next_value_seed(LinksSeed { error: self.error, anchor_visited: &mut anchor_visited })?;
                    }
                    "user_materials" => {
                        map.next_value_seed(UserMaterialsSeed { error: self.error, anchor_visited: &mut anchor_visited })?;
                    }
                    "configs" => {
                        map.next_value_seed(ConfigsSeed { error: self.error })?;
                    }
                    "appearances" => {
                        map.next_value_seed(AppearancesSeed { error: self.error })?;
                    }
                    "features" => {
                        map.next_value_seed(FeaturesSeed {
                            error: self.error,
                            total_offset_roles: &mut total_offset_roles,
                            anchor_visited: &mut anchor_visited,
                        })?;
                    }
                    "materials" => {
                        map.next_value_seed(NumberDepthSeed { noun: "design", depth: 1, error: self.error })?;
                    }
                    _ => {
                        map.next_value_seed(NumberDepthAnchorSeed {
                            depth: 1,
                            check_anchors: true,
                            anchor_visited: &mut anchor_visited,
                            error: self.error,
                        })?;
                    }
                }
            }
            Ok(())
        }
    }
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let res = de.deserialize_map(Root { error: &mut error }).and_then(|()| de.end());
    if let Some(err) = error {
        return Err(err);
    }
    res.map_err(|e| DocError::Invalid(format!("not a SolidCraft design: {e}")))
}

fn fail<E: de::Error>(slot: &mut Option<DocError>, err: DocError) -> E {
    *slot = Some(err);
    E::custom("validation failed")
}

/// Streaming visitor enforcing depth `<= 64`, float range `<= MAX_REAL`, and face anchor validity.
struct NumberDepthAnchorSeed<'a> {
    depth: usize,
    check_anchors: bool,
    anchor_visited: &'a mut usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for NumberDepthAnchorSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        if self.depth > 64 {
            return Err(fail(self.error, DocError::Invalid("damaged design: nested too deeply".into())));
        }
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for NumberDepthAnchorSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any valid JSON value")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        if self.check_anchors {
            *self.anchor_visited = self.anchor_visited.saturating_add(1);
            if *self.anchor_visited > MAX_ANCHOR_VISITS {
                return Err(fail(self.error, DocError::Invalid("face anchor structure exceeds work limits".into())));
            }
        }
        while seq
            .next_element_seed(NumberDepthAnchorSeed {
                depth: self.depth + 1,
                check_anchors: self.check_anchors,
                anchor_visited: self.anchor_visited,
                error: self.error,
            })?
            .is_some()
        {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        if self.check_anchors {
            *self.anchor_visited = self.anchor_visited.saturating_add(1);
            if *self.anchor_visited > MAX_ANCHOR_VISITS {
                return Err(fail(self.error, DocError::Invalid("face anchor structure exceeds work limits".into())));
            }
        }
        let mut is_face_type = false;
        let mut raw_anchor: Option<&'de RawValue> = None;
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            let k = key.0.as_ref();
            if self.check_anchors && k == "type" {
                let raw = map.next_value::<&'de RawValue>()?;
                if let Err(err) = check_slice_numbers_and_anchors(raw.get(), self.depth + 1, true, self.anchor_visited) {
                    return Err(fail(self.error, err));
                }
                is_face_type = serde_json::from_str::<String>(raw.get()).is_ok_and(|s| s == "face");
            } else if self.check_anchors && k == "anchor" {
                let raw = map.next_value::<&'de RawValue>()?;
                if let Err(err) = check_slice_numbers_and_anchors(raw.get(), self.depth + 1, true, self.anchor_visited) {
                    return Err(fail(self.error, err));
                }
                raw_anchor = Some(raw);
            } else {
                let child_anchors = self.check_anchors && !skips_anchors(k);
                map.next_value_seed(NumberDepthAnchorSeed {
                    depth: self.depth + 1,
                    check_anchors: child_anchors,
                    anchor_visited: self.anchor_visited,
                    error: self.error,
                })?;
            }
        }
        if is_face_type && let Err(err) = validate_raw_face_anchor(raw_anchor) {
            return Err(fail(self.error, err));
        }
        Ok(())
    }
}

fn check_slice_numbers_and_anchors(s: &str, depth: usize, check_anchors: bool, anchor_visited: &mut usize) -> Result<()> {
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let res = NumberDepthAnchorSeed { depth, check_anchors, anchor_visited, error: &mut error }.deserialize(&mut de).and_then(|()| de.end());
    if let Some(err) = error {
        return Err(err);
    }
    res.map_err(|e| DocError::Invalid(format!("damaged design: {e}")))
}

struct ComponentsSeed<'a> {
    error: &'a mut Option<DocError>,
    anchor_visited: &'a mut usize,
}

impl<'de> DeserializeSeed<'de> for ComponentsSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ComponentsSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("components array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthAnchorSeed { depth: 1, check_anchors: true, anchor_visited: self.anchor_visited, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while seq
            .next_element_seed(ObjectWithIgnoredFieldSeed {
                ignored_key: "metadata",
                depth: 2,
                error: self.error,
                anchor_visited: self.anchor_visited,
            })?
            .is_some()
        {}
        Ok(())
    }
}

struct LinksSeed<'a> {
    error: &'a mut Option<DocError>,
    anchor_visited: &'a mut usize,
}

impl<'de> DeserializeSeed<'de> for LinksSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for LinksSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("links map")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthAnchorSeed { depth: 1, check_anchors: true, anchor_visited: self.anchor_visited, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        while map.next_key::<BorrowedKey<'de>>()?.is_some() {
            map.next_value_seed(ObjectWithIgnoredFieldSeed {
                ignored_key: "inherited_metadata",
                depth: 2,
                error: self.error,
                anchor_visited: self.anchor_visited,
            })?;
        }
        Ok(())
    }
}

/// Streaming validator for an object entry whose opaque `Metadata` field (`ignored_key`) follows
/// the same rules as top-level `metadata`, while every other field stays subject to depth,
/// float-range and face-anchor checks.
struct ObjectWithIgnoredFieldSeed<'a> {
    ignored_key: &'static str,
    depth: usize,
    error: &'a mut Option<DocError>,
    anchor_visited: &'a mut usize,
}

impl<'de> DeserializeSeed<'de> for ObjectWithIgnoredFieldSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ObjectWithIgnoredFieldSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("design entry object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthAnchorSeed { depth: self.depth, check_anchors: true, anchor_visited: self.anchor_visited, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            if key.0.as_ref() == self.ignored_key {
                map.next_value::<IgnoredAny>()?;
            } else {
                map.next_value_seed(NumberDepthAnchorSeed {
                    depth: self.depth + 1,
                    check_anchors: !skips_anchors(key.0.as_ref()),
                    anchor_visited: self.anchor_visited,
                    error: self.error,
                })?;
            }
        }
        Ok(())
    }
}

struct UserMaterialsSeed<'a> {
    error: &'a mut Option<DocError>,
    anchor_visited: &'a mut usize,
}

impl<'de> DeserializeSeed<'de> for UserMaterialsSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for UserMaterialsSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("user_materials array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthAnchorSeed { depth: 1, check_anchors: true, anchor_visited: self.anchor_visited, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        let mut count = 0usize;
        while seq.next_element_seed(UserMaterialItemSeed { error: self.error, anchor_visited: self.anchor_visited })?.is_some() {
            count += 1;
            if count > crate::MAX_USER_MATERIALS {
                return Err(fail(self.error, DocError::Invalid("document exceeds 1000 user materials".into())));
            }
        }
        Ok(())
    }
}

struct UserMaterialItemSeed<'a> {
    error: &'a mut Option<DocError>,
    anchor_visited: &'a mut usize,
}

impl<'de> DeserializeSeed<'de> for UserMaterialItemSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for UserMaterialItemSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("user material entry")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthAnchorSeed { depth: 2, check_anchors: true, anchor_visited: self.anchor_visited, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            if key.0.as_ref() == "physical_card" {
                let raw = map.next_value::<&'de RawValue>()?;
                if raw.get() != "null" {
                    let card = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES)
                        .map_err(|_| fail::<A::Error>(self.error, DocError::Invalid("material card exceeds JSON node/depth budget".into())))?;
                    if let Err(err) = crate::physical_material::validate_card(&card) {
                        return Err(fail(self.error, err));
                    }
                }
            } else {
                map.next_value_seed(NumberDepthAnchorSeed {
                    depth: 3,
                    check_anchors: !skips_anchors(key.0.as_ref()),
                    anchor_visited: self.anchor_visited,
                    error: self.error,
                })?;
            }
        }
        Ok(())
    }
}

struct ConfigsSeed<'a> {
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for ConfigsSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ConfigsSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("configs object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 1, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut raw_rules: Option<&'de RawValue> = None;
        let mut raw_columns: Option<&'de RawValue> = None;
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "rules" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 2) {
                        return Err(fail(self.error, err));
                    }
                    raw_rules = Some(raw);
                }
                "columns" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 2) {
                        return Err(fail(self.error, err));
                    }
                    raw_columns = Some(raw);
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 2, error: self.error })?;
                }
            }
        }
        if let Some(raw) = raw_rules
            && let Err(err) = validate_rules_list(raw.get())
        {
            return Err(fail(self.error, err));
        }
        if let Some(raw) = raw_columns
            && let Err(err) = validate_columns_list(raw.get())
        {
            return Err(fail(self.error, err));
        }
        Ok(())
    }
}

struct AppearancesSeed<'a> {
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for AppearancesSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for AppearancesSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("appearances object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 1, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            if key.0.as_ref() == "faces" {
                map.next_value_seed(AppearanceFacesSeed { error: self.error })?;
            } else {
                map.next_value_seed(NumberDepthSeed { noun: "design", depth: 2, error: self.error })?;
            }
        }
        Ok(())
    }
}

struct AppearanceFacesSeed<'a> {
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for AppearanceFacesSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for AppearanceFacesSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("appearances.faces array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 2, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while let Some(raw) = seq.next_element::<&'de RawValue>()? {
            if let Err(err) = check_numbers_str(raw.get(), "design", 3) {
                return Err(fail(self.error, err));
            }
            if raw.get().contains("certificate") || raw.get().contains("\\u") {
                let val = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES)
                    .map_err(|e| fail::<A::Error>(self.error, DocError::Invalid(format!("unreadable face appearance: {e}"))))?;
                if let Err(err) = crate::config::validate_face_appearance_value(&val) {
                    return Err(fail(self.error, err));
                }
            }
        }
        Ok(())
    }
}

struct FeaturesSeed<'a> {
    error: &'a mut Option<DocError>,
    total_offset_roles: &'a mut usize,
    anchor_visited: &'a mut usize,
}

impl<'de> DeserializeSeed<'de> for FeaturesSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for FeaturesSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("features array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthAnchorSeed { depth: 1, check_anchors: true, anchor_visited: self.anchor_visited, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        *self.anchor_visited = self.anchor_visited.saturating_add(1);
        if *self.anchor_visited > MAX_ANCHOR_VISITS {
            return Err(fail(self.error, DocError::Invalid("face anchor structure exceeds work limits".into())));
        }
        while seq
            .next_element_seed(FeatureItemSeed {
                error: self.error,
                total_offset_roles: self.total_offset_roles,
                anchor_visited: self.anchor_visited,
            })?
            .is_some()
        {}
        Ok(())
    }
}

// An import's inline geometry must fit even when only the feature itself can still be
// visited by the face anchor walk (#33022). Keep the fixture small by starting near the limit.
#[test]
fn import_records_do_not_spend_the_face_anchor_budget() {
    let check = |feature: &str| {
        let mut error = None;
        let mut visited = MAX_ANCHOR_VISITS - 1;
        let result = FeatureItemSeed { error: &mut error, total_offset_roles: &mut 0, anchor_visited: &mut visited }
            .deserialize(&mut serde_json::Deserializer::from_str(feature));
        result.map_err(|_| error.unwrap().to_string())
    };
    check(r#"{"type":"import","records":{"bodies":[{"name":"Part","mesh":{"positions":[[0,0,0]],"triangles":[]}}]}}"#).unwrap();
    let extra = check(r#"{"type":"import","records":{},"plane":{"type":"face"}}"#).unwrap_err();
    assert!(extra.contains("face anchor structure exceeds work limits"), "{extra}");
    let large = check(r#"{"records":{"bodies":[{"placement":[[1e12]]}]},"type":"import"}"#).unwrap_err();
    assert!(large.contains("out of range"), "{large}");
    let deep = format!(r#"{{"type":"import","records":{}0{}}}"#, "[".repeat(65), "]".repeat(65));
    let nested = check(&deep).unwrap_err();
    assert!(nested.contains("nested too deeply"), "{nested}");
}

// Repeated seed-group references across patterns do not spend the copy-group ceiling, while an
// over-limit per-pattern `groups` array or copy-group total across instances is still refused.
#[test]
fn pattern_seed_groups_do_not_spend_copy_group_budget() {
    let run_item = |item: &str, start_groups: usize| -> (Option<String>, usize) {
        let mut summary = SketchSummary::default();
        let (mut points, mut curves, mut constraints, mut groups) = (0, 0, 0, start_groups);
        let mut error = None;
        let _ = PatternItemSeed {
            summary: &mut summary,
            points: &mut points,
            curves: &mut curves,
            constraints: &mut constraints,
            groups: &mut groups,
            error: &mut error,
        }
        .deserialize(&mut serde_json::Deserializer::from_str(item));
        (summary.size_err.or(error).map(|e| e.to_string()), groups)
    };
    let cap = solidcraft_sketch::CEILING_CURVES;
    let (err, after) = run_item(r#"{"entities":["c1"],"groups":["g1","g2","g3"],"instances":[]}"#, cap);
    assert!(err.is_none(), "seed group references must not consume copy-group budget: {err:?}");
    assert_eq!(after, cap, "shared copy-group counter must not include seed references");

    let (err, _) = run_item(r#"{"entities":["c1"],"groups":123,"instances":[]}"#, 0);
    assert!(err.as_deref().is_some_and(|e| e.contains("sketch too large")), "non-array groups must be refused: {err:?}");

    let (err, _) =
        run_item(r#"{"entities":["c1"],"groups":["g1"],"instances":[{"points":[],"curves":[],"constraints":[],"groups":[["g1","g2"]]}]}"#, cap);
    assert!(err.as_deref().is_some_and(|e| e.contains("sketch too large")), "copy-group budget must still enforce ceiling: {err:?}");
}

struct FeatureItemSeed<'a> {
    error: &'a mut Option<DocError>,
    total_offset_roles: &'a mut usize,
    anchor_visited: &'a mut usize,
}

impl<'de> DeserializeSeed<'de> for FeatureItemSeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for FeatureItemSeed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a feature object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthAnchorSeed { depth: 2, check_anchors: true, anchor_visited: self.anchor_visited, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        *self.anchor_visited = self.anchor_visited.saturating_add(1);
        if *self.anchor_visited > MAX_ANCHOR_VISITS {
            return Err(fail(self.error, DocError::Invalid("face anchor structure exceeds work limits".into())));
        }
        let mut feature_type: Option<String> = None;
        let mut raw_anchor: Option<&'de RawValue> = None;
        let mut plane: Option<&'de RawValue> = None;
        let mut face: Option<&'de RawValue> = None;
        let mut profiles: Option<&'de RawValue> = None;
        let mut sections: Option<&'de RawValue> = None;
        let mut convention: Option<&'de RawValue> = None;
        let mut bodies: Option<&'de RawValue> = None;
        let mut from: Option<&'de RawValue> = None;
        let mut to: Option<&'de RawValue> = None;
        let mut component: Option<&'de RawValue> = None;
        let mut transform: Option<&'de RawValue> = None;
        let mut sketch: Option<SketchSummary<'de>> = None;

        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            let k = key.0.as_ref();
            match k {
                "type" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_slice_numbers_and_anchors(raw.get(), 3, true, self.anchor_visited) {
                        return Err(fail(self.error, err));
                    }
                    feature_type = serde_json::from_str::<String>(raw.get()).ok();
                }
                "anchor" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_slice_numbers_and_anchors(raw.get(), 3, true, self.anchor_visited) {
                        return Err(fail(self.error, err));
                    }
                    raw_anchor = Some(raw);
                }
                "plane" | "face" | "profiles" | "sections" | "convention" | "bodies" | "from" | "to" | "component" | "transform" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_slice_numbers_and_anchors(raw.get(), 3, true, self.anchor_visited) {
                        return Err(fail(self.error, err));
                    }
                    match k {
                        "plane" => plane = Some(raw),
                        "face" => face = Some(raw),
                        "profiles" => profiles = Some(raw),
                        "sections" => sections = Some(raw),
                        "convention" => convention = Some(raw),
                        "bodies" => bodies = Some(raw),
                        "from" => from = Some(raw),
                        "to" => to = Some(raw),
                        "component" => component = Some(raw),
                        "transform" => transform = Some(raw),
                        _ => {}
                    }
                }
                "sketch" => {
                    sketch = Some(map.next_value_seed(SketchSeed { error: self.error })?);
                }
                // JSON embeds the import records that a native design keeps in a blob.
                // They hold geometry, never design face anchors (#33022).
                "step" | "meshes" | "records" => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 3, error: self.error })?;
                }
                _ => {
                    map.next_value_seed(NumberDepthAnchorSeed {
                        depth: 3,
                        check_anchors: !skips_anchors(k),
                        anchor_visited: self.anchor_visited,
                        error: self.error,
                    })?;
                }
            }
        }

        if feature_type.as_deref() == Some("face")
            && let Err(err) = validate_raw_face_anchor(raw_anchor)
        {
            return Err(fail(self.error, err));
        }

        match feature_type.as_deref() {
            Some("revolve") => {
                if let Some(raw) = convention
                    && !serde_json::from_str::<String>(raw.get()).is_ok_and(|c| matches!(c.as_str(), "legacy_axis_start" | "sketch_normal"))
                {
                    return Err(fail(self.error, DocError::Invalid("damaged design: invalid periodic spline or revolve convention".into())));
                }
            }
            Some("emboss") => {
                if let Some(raw) = face
                    && raw.get() != "null"
                {
                    let target = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES).map_err(|_| {
                        fail::<A::Error>(
                            self.error,
                            DocError::Invalid("damaged design: an emboss face needs a bounded body name and three finite coordinates".into()),
                        )
                    })?;
                    if let Err(err) = super::validate_emboss_face(&target) {
                        return Err(fail(self.error, err));
                    }
                }
            }
            Some("body_transfer") => {
                if let Err(err) = validate_body_transfer_slices(bodies, from, to, component, transform) {
                    return Err(fail(self.error, err));
                }
            }
            Some("sketch") => {
                if let Some(summary) = sketch {
                    if let Err(err) = summary.finish(plane, self.total_offset_roles) {
                        return Err(fail(self.error, err));
                    }
                } else if let Some(raw) = plane
                    && let Err(err) = validate_plane_placement_str(raw.get())
                {
                    return Err(fail(self.error, err));
                }
            }
            _ => {}
        }

        if let Some(raw) = profiles
            && let Err(err) = validate_profile_slice(raw.get())
        {
            return Err(fail(self.error, err));
        }
        if let Some(raw) = sections
            && let Err(err) = validate_sections_slice(raw.get())
        {
            return Err(fail(self.error, err));
        }
        Ok(())
    }
}

fn validate_profile_slice(s: &str) -> Result<()> {
    if !s.contains("whole_boundaries")
        && !s.contains("offset_boundaries")
        && !s.contains("text_regions")
        && !s.contains("linked_faces")
        && !s.contains("sided_curves")
        && !s.contains("sides")
        && !s.contains("holes")
        && !s.contains("beside")
        && !s.contains("mixed")
        && !s.contains("drawn_material")
        && !s.contains("\\u")
    {
        return Ok(());
    }
    validate_profile_selection(s)
}

fn validate_sections_slice(s: &str) -> Result<()> {
    struct SectionsSeed<'a>(&'a mut Option<DocError>);
    impl<'de> DeserializeSeed<'de> for SectionsSeed<'_> {
        type Value = ();
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for SectionsSeed<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("sections array")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            while seq.next_element_seed(SectionItemSeed(self.0))?.is_some() {
                count += 1;
                if count > 10_000 {
                    return Err(fail(self.0, DocError::Invalid("damaged design: invalid analytic offset topology or boundary reference".into())));
                }
            }
            Ok(())
        }
    }
    struct SectionItemSeed<'a>(&'a mut Option<DocError>);
    impl<'de> DeserializeSeed<'de> for SectionItemSeed<'_> {
        type Value = ();
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for SectionItemSeed<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("section object")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                if key.0.as_ref() == "profiles" {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = validate_profile_slice(raw.get()) {
                        return Err(fail(self.0, err));
                    }
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(())
        }
    }
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let _ = SectionsSeed(&mut error).deserialize(&mut de);
    if let Some(err) = error {
        return Err(err);
    }
    Ok(())
}

fn validate_plane_placement_str(s: &str) -> Result<()> {
    let invalid = || DocError::Invalid("damaged design: invalid captured construction plane placement".into());
    let mut current = Some(s);
    let mut depth = 0usize;
    while let Some(slice) = current {
        depth += 1;
        if depth > 64 {
            return Err(invalid());
        }
        #[derive(serde::Deserialize)]
        struct PlaneHeader<'a> {
            #[serde(rename = "type", borrow, default)]
            kind: Option<&'a RawValue>,
            #[serde(borrow, default)]
            placement: Option<&'a RawValue>,
            #[serde(borrow, default)]
            base: Option<&'a RawValue>,
        }
        let Ok(header) = serde_json::from_str::<PlaneHeader<'_>>(slice) else {
            return Ok(());
        };
        if header.kind.is_some_and(|k| serde_json::from_str::<String>(k.get()).is_ok_and(|s| s == "construction"))
            && let Some(placement) = header.placement.filter(|p| p.get() != "null")
        {
            let mat: crate::Mat = serde_json::from_str(placement.get()).map_err(|_| invalid())?;
            if !crate::is_placement(&mat) {
                return Err(invalid());
            }
        }
        current = header.base.map(RawValue::get);
    }
    Ok(())
}

fn validate_body_transfer_slices(
    bodies: Option<&RawValue>,
    from: Option<&RawValue>,
    to: Option<&RawValue>,
    component: Option<&RawValue>,
    transform: Option<&RawValue>,
) -> Result<()> {
    let invalid = || DocError::Invalid("damaged design: body transfer needs bounded unique bodies, components and a rigid placement".into());
    let bodies_raw = bodies.ok_or_else(invalid)?;
    validate_body_transfer_names_str(bodies_raw.get())?;
    let _from: u64 = serde_json::from_str(from.ok_or_else(invalid)?.get()).map_err(|_| invalid())?;
    let to_id: u64 = serde_json::from_str(to.ok_or_else(invalid)?.get()).map_err(|_| invalid())?;
    let owner: u64 = match component {
        None => 0,
        Some(raw) => serde_json::from_str(raw.get()).map_err(|_| invalid())?,
    };
    if to_id != owner {
        return Err(DocError::Invalid("damaged design: body transfer owner must match its destination".into()));
    }
    let placement: crate::Mat = serde_json::from_str(transform.ok_or_else(invalid)?.get()).map_err(|_| invalid())?;
    if !crate::body_transfer::valid_transfer_matrix(&placement) {
        return Err(invalid());
    }
    Ok(())
}

struct PeriodicSplineInfo {
    max_index: Option<u64>,
    bad_index: bool,
}

#[derive(Default)]
struct SketchSummary<'de> {
    has_points: bool,
    points_len: usize,
    curves_periodic: Vec<(String, bool)>,
    periodic_splines: Vec<PeriodicSplineInfo>,
    versioned_err: Option<DocError>,
    size_err: Option<DocError>,
    wires_err: Option<DocError>,
    offsets: Option<&'de RawValue>,
    freeform_offsets: Option<&'de RawValue>,
    freeform_chain_offsets: Option<&'de RawValue>,
}

impl SketchSummary<'_> {
    fn finish(self, plane: Option<&RawValue>, total_offset_roles: &mut usize) -> Result<()> {
        // 1. Versioned geometry (periodic splines, link placements)
        if let Some(err) = self.versioned_err {
            return Err(err);
        }
        for spline in &self.periodic_splines {
            let invalid = || DocError::Invalid("damaged design: invalid periodic spline or revolve convention".into());
            if !self.has_points || spline.bad_index || spline.max_index.is_some_and(|idx| idx >= self.points_len as u64) {
                return Err(invalid());
            }
        }
        // 2. Free-form offset metadata
        if let Some(raw) = self.freeform_offsets {
            let records = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES)
                .map_err(|_| DocError::Invalid("damaged design: invalid free-form offset metadata".into()))?;
            validate_freeform_offsets_from_summary(&records, &self.curves_periodic)?;
        }
        // 3. Trimmed chain offset metadata
        if let Some(raw) = self.freeform_chain_offsets {
            validate_freeform_chain_offsets_str(raw.get())?;
        }
        // 4. Captured plane placement and sketch sizes
        if let Some(raw) = plane {
            validate_plane_placement_str(raw.get())?;
        }
        if let Some(err) = self.size_err {
            return Err(err);
        }
        // 5. Analytic offset topology
        if let Some(raw) = self.offsets {
            validate_sketch_offsets(raw.get(), total_offset_roles)?;
        }
        // 6. 3D curves (wires)
        if let Some(err) = self.wires_err {
            return Err(err);
        }
        Ok(())
    }
}

fn validate_freeform_offsets_from_summary(records: &Value, curves_periodic: &[(String, bool)]) -> Result<()> {
    let invalid = || DocError::Invalid("damaged design: invalid free-form offset metadata".into());
    let records = records.as_array().ok_or_else(invalid)?;
    if records.len() > 128 {
        return Err(invalid());
    }
    let periodic_outputs: BTreeSet<&str> = records
        .iter()
        .filter(|record| record.get("certificate").and_then(Value::as_u64) == Some(2))
        .filter_map(|record| record.get("output").and_then(Value::as_str))
        .collect();
    let mut periodic_curves: BTreeMap<&str, bool> = BTreeMap::new();
    if !periodic_outputs.is_empty() {
        for (id, is_periodic_spline) in curves_periodic {
            if periodic_outputs.contains(id.as_str()) && periodic_curves.insert(id.as_str(), *is_periodic_spline).is_some() {
                return Err(invalid());
            }
        }
    }
    let mut outputs = BTreeSet::new();
    for record in records {
        let object = record.as_object().ok_or_else(invalid)?;
        if object.len() != 9
            || object.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "source" | "output" | "forward" | "distance" | "divisions" | "pieces" | "closed" | "tolerance" | "certificate"
                )
            })
        {
            return Err(invalid());
        }
        let source = record.get("source").and_then(Value::as_str).ok_or_else(invalid)?;
        let output = record.get("output").and_then(Value::as_str).ok_or_else(invalid)?;
        if [source, output].iter().any(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
            || source == output
            || !outputs.insert(output)
        {
            return Err(invalid());
        }
        let divisions = record.get("divisions").and_then(Value::as_u64).ok_or_else(invalid)?;
        let pieces = record.get("pieces").and_then(Value::as_u64).ok_or_else(invalid)?;
        let distance = record.get("distance").and_then(Value::as_f64).ok_or_else(invalid)?;
        let tolerance = record.get("tolerance").and_then(Value::as_f64).ok_or_else(invalid)?;
        if !(1..=256).contains(&divisions)
            || !divisions.is_power_of_two()
            || !(1..=256).contains(&pieces)
            || pieces * divisions >= solidcraft_sketch::MAX_SPLINE_POINTS as u64
            || !distance.is_finite()
            || !(1e-9..=MAX_REAL).contains(&distance.abs())
            || !tolerance.is_finite()
            || !(tolerance > 0.0 && tolerance <= 0.002)
            || !matches!(record.get("certificate").and_then(Value::as_u64), Some(1 | 2))
            || record.get("forward").and_then(Value::as_bool).is_none()
            || record.get("closed").and_then(Value::as_bool).is_none()
        {
            return Err(invalid());
        }
        if record.get("certificate").and_then(Value::as_u64) == Some(2)
            && (record.get("closed").and_then(Value::as_bool) != Some(true) || periodic_curves.get(output) != Some(&true))
        {
            return Err(invalid());
        }
    }
    let mut resolved = BTreeSet::new();
    for record in records {
        let source = record.get("source").and_then(Value::as_str).ok_or_else(invalid)?;
        let output = record.get("output").and_then(Value::as_str).ok_or_else(invalid)?;
        if outputs.contains(source) && !resolved.contains(source) {
            return Err(invalid());
        }
        resolved.insert(output);
    }
    Ok(())
}

struct SketchSeed<'a> {
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SketchSeed<'_> {
    type Value = SketchSummary<'de>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<SketchSummary<'de>, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SketchSeed<'_> {
    type Value = SketchSummary<'de>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sketch object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<SketchSummary<'de>, E> {
        Ok(SketchSummary::default())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<SketchSummary<'de>, E> {
        Ok(SketchSummary::default())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<SketchSummary<'de>, E> {
        Ok(SketchSummary::default())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<SketchSummary<'de>, E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(SketchSummary::default())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<SketchSummary<'de>, E> {
        Ok(SketchSummary::default())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<SketchSummary<'de>, E> {
        Ok(SketchSummary::default())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<SketchSummary<'de>, E> {
        Ok(SketchSummary::default())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<SketchSummary<'de>, A::Error> {
        NumberDepthSeed { noun: "design", depth: 3, error: self.error }.visit_seq(seq)?;
        Ok(SketchSummary::default())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<SketchSummary<'de>, A::Error> {
        let mut summary = SketchSummary::default();
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "points" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 4, error: self.error })?;
                    if is_arr {
                        summary.has_points = true;
                        summary.points_len = len;
                        if len > solidcraft_sketch::CEILING_POINTS && summary.size_err.is_none() {
                            summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
                        }
                    }
                }
                "constraints" | "wire_constraints" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 4, error: self.error })?;
                    if is_arr && len > solidcraft_sketch::CEILING_CONSTRAINTS && summary.size_err.is_none() {
                        summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
                    }
                }
                "curves" => {
                    map.next_value_seed(SketchCurvesSeed { summary: &mut summary, error: self.error })?;
                }
                "patterns" => {
                    map.next_value_seed(SketchPatternsSeed { summary: &mut summary, error: self.error })?;
                }
                "groups" => {
                    map.next_value_seed(SketchGroupsSeed { summary: &mut summary, error: self.error })?;
                }
                "links" => {
                    map.next_value_seed(SketchLinksSeed { summary: &mut summary, error: self.error })?;
                }
                "wires" => {
                    map.next_value_seed(SketchWiresSeed { summary: &mut summary, error: self.error })?;
                }
                "offsets" | "freeform_offsets" | "freeform_chain_offsets" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 4) {
                        return Err(fail(self.error, err));
                    }
                    match key.0.as_ref() {
                        "offsets" => summary.offsets = Some(raw),
                        "freeform_offsets" => summary.freeform_offsets = Some(raw),
                        "freeform_chain_offsets" => summary.freeform_chain_offsets = Some(raw),
                        _ => {}
                    }
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 4, error: self.error })?;
                }
            }
        }
        Ok(summary)
    }
}

/// Counts array length while streaming number/depth checks, allocating zero `Value`s.
struct CountArraySeed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for CountArraySeed<'_> {
    type Value = (bool, usize);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(bool, usize), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for CountArraySeed<'_> {
    type Value = (bool, usize);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(bool, usize), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok((false, 0))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(bool, usize), A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok((false, 0))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(bool, usize), A::Error> {
        let mut count = 0usize;
        while seq.next_element_seed(NumberDepthSeed { noun: "design", depth: self.depth + 1, error: self.error })?.is_some() {
            count += 1;
        }
        Ok((true, count))
    }
}

struct SketchCurvesSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SketchCurvesSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SketchCurvesSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sketch.curves array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 4, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        let mut curve_count = 0usize;
        let mut point_references = 0usize;
        let mut periodic_work = 0usize;
        while seq
            .next_element_seed(CurveItemSeed {
                summary: self.summary,
                point_references: &mut point_references,
                periodic_work: &mut periodic_work,
                record_id: curve_count <= solidcraft_sketch::CEILING_CURVES,
                error: self.error,
            })?
            .is_some()
        {
            curve_count += 1;
            if curve_count > solidcraft_sketch::CEILING_CURVES && self.summary.size_err.is_none() {
                self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
            }
        }
        Ok(())
    }
}

struct CurveItemSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    point_references: &'a mut usize,
    periodic_work: &'a mut usize,
    record_id: bool,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for CurveItemSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for CurveItemSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("curve object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 5, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut id: Option<String> = None;
        let mut kind: Option<String> = None;
        let mut periodic: Option<Option<bool>> = None;
        let mut control: Option<Option<bool>> = None;
        let mut degree: Option<Option<u8>> = None;
        let mut pts_info: Option<(bool, usize, Option<u64>, bool)> = None;
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "id" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    id = serde_json::from_str::<String>(raw.get()).ok();
                }
                "type" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    kind = serde_json::from_str::<String>(raw.get()).ok();
                }
                "periodic" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    periodic = Some(serde_json::from_str::<bool>(raw.get()).ok());
                }
                "control" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    control = Some(serde_json::from_str::<bool>(raw.get()).ok());
                }
                "degree" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    degree = Some(serde_json::from_str::<u64>(raw.get()).ok().and_then(|d| u8::try_from(d).ok()));
                }
                "pts" => {
                    let info = map.next_value_seed(IndexArraySeed { depth: 6, error: self.error })?;
                    if !info.0 {
                        if self.summary.size_err.is_none() {
                            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
                        }
                    } else {
                        *self.point_references = self.point_references.saturating_add(info.1);
                        if (info.1 > solidcraft_sketch::MAX_SPLINE_POINTS || *self.point_references > 1_000_000) && self.summary.size_err.is_none() {
                            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
                        }
                    }
                    pts_info = Some(info);
                }
                "handles" => {
                    let (is_arr, entries, references, oversized_row) = map.next_value_seed(SplineHandlesSeed { depth: 6, error: self.error })?;
                    if !is_arr {
                        if self.summary.size_err.is_none() {
                            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
                        }
                    } else {
                        *self.point_references = self.point_references.saturating_add(references);
                        if (entries > solidcraft_sketch::MAX_SPLINE_POINTS || oversized_row || *self.point_references > 1_000_000)
                            && self.summary.size_err.is_none()
                        {
                            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
                        }
                    }
                }
                "spline_handle_of" | "spline_control_polygon_of" | "cut_from" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    if serde_json::from_str::<String>(raw.get()).is_ok_and(|s| s.len() > 512) && self.summary.size_err.is_none() {
                        self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
                    }
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 6, error: self.error })?;
                }
            }
        }
        let is_spline = kind.as_deref() == Some("spline");
        let is_periodic_spline = is_spline && periodic == Some(Some(true));
        if self.record_id
            && let Some(curve_id) = id
        {
            self.summary.curves_periodic.push((curve_id, is_periodic_spline));
        }
        if is_spline && let Some(marker) = periodic {
            let invalid = || DocError::Invalid("damaged design: invalid periodic spline or revolve convention".into());
            match marker {
                None => {
                    if self.summary.versioned_err.is_none() {
                        self.summary.versioned_err = Some(invalid());
                    }
                }
                Some(false) => {}
                Some(true) => {
                    let ok = (|| -> Result<PeriodicSplineInfo> {
                        let (true, count, max_index, bad_index) = pts_info.ok_or_else(invalid)? else {
                            return Err(invalid());
                        };
                        *self.periodic_work = self.periodic_work.saturating_add(count);
                        let is_control = match control {
                            None => false,
                            Some(Some(b)) => b,
                            Some(None) => return Err(invalid()),
                        };
                        let deg = match degree {
                            None => 3,
                            Some(Some(d)) => d,
                            Some(None) => return Err(invalid()),
                        };
                        if *self.periodic_work > 1_000_000 {
                            return Err(invalid());
                        }
                        if is_control {
                            solidcraft_sketch::validate_closed_control(count, deg).map_err(|_| invalid())?;
                        } else if !(4..=solidcraft_sketch::MAX_SPLINE_POINTS).contains(&count) || deg != 3 {
                            return Err(invalid());
                        }
                        Ok(PeriodicSplineInfo { max_index, bad_index })
                    })();
                    match ok {
                        Ok(info) => self.summary.periodic_splines.push(info),
                        Err(err) => {
                            if self.summary.versioned_err.is_none() {
                                self.summary.versioned_err = Some(err);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Counts point IDs in either a legacy flat tangent-handle list or nested derivative-handle rows.
struct SplineHandlesSeed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SplineHandlesSeed<'_> {
    type Value = (bool, usize, usize, bool);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SplineHandlesSeed<'_> {
    type Value = (bool, usize, usize, bool);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("spline handle indices or rows")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, 0, false))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, 0, false))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, 0, false))
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<Self::Value, E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok((false, 0, 0, false))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, 0, false))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, 0, false))
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, 0, false))
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Self::Value, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok((false, 0, 0, false))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
        let mut entries = 0usize;
        let mut references = 0usize;
        let mut oversized_row = false;
        while let Some((row_references, row_too_large)) = seq.next_element_seed(SplineHandleEntrySeed { depth: self.depth + 1, error: self.error })? {
            entries = entries.saturating_add(1);
            references = references.saturating_add(row_references);
            oversized_row |= row_too_large;
        }
        Ok((true, entries, references, oversized_row))
    }
}

/// A legacy handle slot counts once; a nested row contributes each of its entries.
struct SplineHandleEntrySeed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SplineHandleEntrySeed<'_> {
    type Value = (usize, bool);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SplineHandleEntrySeed<'_> {
    type Value = (usize, bool);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a spline handle point index or derivative row")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
        Ok((1, false))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
        Ok((1, false))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
        Ok((1, false))
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<Self::Value, E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok((1, false))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
        Ok((1, false))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok((1, false))
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok((1, false))
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Self::Value, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok((1, false))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<Self::Value, A::Error> {
        let (_, len, _, _) = IndexArraySeed { depth: self.depth, error: self.error }.visit_seq(seq)?;
        Ok((len, len > solidcraft_sketch::MAX_SPLINE_POINTS))
    }
}

/// Stream-scans an array of point indices: returns `(is_array, len, max_u64, any_non_u64)`.
struct IndexArraySeed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for IndexArraySeed<'_> {
    type Value = (bool, usize, Option<u64>, bool);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for IndexArraySeed<'_> {
    type Value = (bool, usize, Option<u64>, bool);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("index array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, None, false))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, None, false))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, None, false))
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<Self::Value, E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok((false, 0, None, false))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, None, false))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, None, false))
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok((false, 0, None, false))
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Self::Value, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok((false, 0, None, false))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
        let mut len = 0usize;
        let mut max_idx: Option<u64> = None;
        let mut bad = false;
        while let Some(item) = seq.next_element_seed(U64ElemSeed { depth: self.depth + 1, error: self.error })? {
            len += 1;
            match item {
                Some(idx) => max_idx = Some(max_idx.map_or(idx, |m| m.max(idx))),
                None => bad = true,
            }
        }
        Ok((true, len, max_idx, bad))
    }
}

struct U64ElemSeed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for U64ElemSeed<'_> {
    type Value = Option<u64>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Option<u64>, D::Error> {
        if self.depth > 64 {
            return Err(fail(self.error, DocError::Invalid("damaged design: nested too deeply".into())));
        }
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for U64ElemSeed<'_> {
    type Value = Option<u64>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("u64 index")
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Option<u64>, E> {
        Ok(Some(v))
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Option<u64>, E> {
        Ok(u64::try_from(v).ok())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<Option<u64>, E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(None)
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Option<u64>, E> {
        Ok(None)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Option<u64>, E> {
        Ok(None)
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Option<u64>, E> {
        Ok(None)
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<Option<u64>, E> {
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<Option<u64>, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_seq(seq)?;
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Option<u64>, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok(None)
    }
}

struct SketchPatternsSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SketchPatternsSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SketchPatternsSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sketch.patterns array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 4, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        let mut count = 0usize;
        let (mut points, mut curves, mut constraints, mut groups) = (0usize, 0usize, 0usize, 0usize);
        while seq
            .next_element_seed(PatternItemSeed {
                summary: self.summary,
                points: &mut points,
                curves: &mut curves,
                constraints: &mut constraints,
                groups: &mut groups,
                error: self.error,
            })?
            .is_some()
        {
            count += 1;
            if count > solidcraft_sketch::CEILING_CONSTRAINTS && self.summary.size_err.is_none() {
                self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
            }
        }
        Ok(())
    }
}

struct PatternItemSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    points: &'a mut usize,
    curves: &'a mut usize,
    constraints: &'a mut usize,
    groups: &'a mut usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for PatternItemSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for PatternItemSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("pattern object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        self.mark_too_large();
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        self.mark_too_large();
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        self.mark_too_large();
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        self.mark_too_large();
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        self.mark_too_large();
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        self.mark_too_large();
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        self.mark_too_large();
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 5, error: self.error }.visit_seq(seq)?;
        self.mark_too_large();
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut entities: Option<(bool, usize)> = None;
        let mut instances: Option<(bool, usize)> = None;
        let mut groups_ok = true;
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "entities" => {
                    entities = Some(map.next_value_seed(CountArraySeed { depth: 6, error: self.error })?);
                }
                "groups" => {
                    // `pattern.groups` lists seed group references (like `pattern.entities`) and
                    // may repeat the same seed groups across multiple patterns; enforce the
                    // per-pattern bound here while `*self.groups` budgets distinct created copy
                    // groups across `instances`.
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 6, error: self.error })?;
                    if !is_arr || len > solidcraft_sketch::CEILING_CURVES {
                        groups_ok = false;
                    }
                }
                "instances" => {
                    instances = Some(map.next_value_seed(PatternInstancesSeed {
                        summary: self.summary,
                        points: self.points,
                        curves: self.curves,
                        constraints: self.constraints,
                        groups: self.groups,
                        error: self.error,
                    })?);
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 6, error: self.error })?;
                }
            }
        }
        let ok = groups_ok
            && matches!(entities, Some((true, e)) if e <= solidcraft_sketch::CEILING_CURVES + solidcraft_sketch::CEILING_POINTS)
            && matches!(instances, Some((true, i)) if i < 500);
        if !ok {
            self.mark_too_large();
        }
        Ok(())
    }
}

impl PatternItemSeed<'_, '_> {
    fn mark_too_large(self) {
        if self.summary.size_err.is_none() {
            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
        }
    }
}

/// Streaming preflight for `Sketch::groups`: bounds group count, per-group collections,
/// `GroupPattern` list length, and each `GroupPattern`'s `offsets`/`offsets2` before typed
/// deserialization allocates vectors.
struct SketchGroupsSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SketchGroupsSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SketchGroupsSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sketch groups array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 4, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        let mut count = 0usize;
        let mut group_patterns = 0usize;
        while seq.next_element_seed(GroupItemSeed { summary: self.summary, group_patterns: &mut group_patterns, error: self.error })?.is_some() {
            count += 1;
            if count > solidcraft_sketch::CEILING_CURVES && self.summary.size_err.is_none() {
                self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
            }
        }
        Ok(())
    }
}

struct GroupItemSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    group_patterns: &'a mut usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for GroupItemSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for GroupItemSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sketch group object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 5, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut too_large = false;
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "curves" | "radii" | "texts" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 6, error: self.error })?;
                    if is_arr && len > solidcraft_sketch::CEILING_CURVES {
                        too_large = true;
                    }
                }
                "points" | "loose" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 6, error: self.error })?;
                    if is_arr && len > solidcraft_sketch::CEILING_POINTS {
                        too_large = true;
                    }
                }
                "held" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 6, error: self.error })?;
                    if is_arr && len > solidcraft_sketch::CEILING_CONSTRAINTS {
                        too_large = true;
                    }
                }
                "patterns" => {
                    map.next_value_seed(GroupPatternsSeed { summary: self.summary, group_patterns: self.group_patterns, error: self.error })?;
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 6, error: self.error })?;
                }
            }
        }
        if too_large && self.summary.size_err.is_none() {
            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
        }
        Ok(())
    }
}

struct GroupPatternsSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    group_patterns: &'a mut usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for GroupPatternsSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for GroupPatternsSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("group patterns array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 6, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while seq.next_element_seed(GroupPatternItemSeed { summary: self.summary, error: self.error })?.is_some() {
            *self.group_patterns = self.group_patterns.saturating_add(1);
            if *self.group_patterns > solidcraft_sketch::CEILING_CONSTRAINTS && self.summary.size_err.is_none() {
                self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
            }
        }
        Ok(())
    }
}

struct GroupPatternItemSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for GroupPatternItemSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for GroupPatternItemSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("group pattern object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 7, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut too_large = false;
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "offsets" | "offsets2" | "spacing_list" | "spacing_list2" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 8, error: self.error })?;
                    if is_arr && len > 500 {
                        too_large = true;
                    }
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 8, error: self.error })?;
                }
            }
        }
        if too_large && self.summary.size_err.is_none() {
            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
        }
        Ok(())
    }
}

struct PatternInstancesSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    points: &'a mut usize,
    curves: &'a mut usize,
    constraints: &'a mut usize,
    groups: &'a mut usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for PatternInstancesSeed<'_, 'de> {
    type Value = (bool, usize);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(bool, usize), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for PatternInstancesSeed<'_, 'de> {
    type Value = (bool, usize);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("pattern instances array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(bool, usize), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok((false, 0))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(bool, usize), A::Error> {
        NumberDepthSeed { noun: "design", depth: 6, error: self.error }.visit_map(map)?;
        Ok((false, 0))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(bool, usize), A::Error> {
        let mut count = 0usize;
        while seq
            .next_element_seed(PatternInstanceItemSeed {
                summary: self.summary,
                points: self.points,
                curves: self.curves,
                constraints: self.constraints,
                groups: self.groups,
                error: self.error,
            })?
            .is_some()
        {
            count += 1;
        }
        Ok((true, count))
    }
}

struct PatternInstanceItemSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    points: &'a mut usize,
    curves: &'a mut usize,
    constraints: &'a mut usize,
    groups: &'a mut usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for PatternInstanceItemSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for PatternInstanceItemSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("pattern instance object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 7, error: self.error }.visit_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "points" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 8, error: self.error })?;
                    if is_arr {
                        *self.points = self.points.saturating_add(len);
                    }
                }
                "curves" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 8, error: self.error })?;
                    if is_arr {
                        *self.curves = self.curves.saturating_add(len);
                    }
                }
                "constraints" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 8, error: self.error })?;
                    if is_arr {
                        *self.constraints = self.constraints.saturating_add(len);
                    }
                }
                "groups" => {
                    let (is_arr, len) = map.next_value_seed(CountArraySeed { depth: 8, error: self.error })?;
                    if is_arr {
                        *self.groups = self.groups.saturating_add(len);
                    }
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 8, error: self.error })?;
                }
            }
        }
        if (*self.points > solidcraft_sketch::CEILING_POINTS
            || *self.curves > solidcraft_sketch::CEILING_CURVES
            || *self.constraints > solidcraft_sketch::CEILING_CONSTRAINTS
            || *self.groups > solidcraft_sketch::CEILING_CURVES)
            && self.summary.size_err.is_none()
        {
            self.summary.size_err = Some(DocError::Invalid("damaged design: sketch too large".into()));
        }
        Ok(())
    }
}

struct SketchLinksSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SketchLinksSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SketchLinksSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sketch.links array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 4, error: self.error }.visit_map(map)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while let Some(raw) = seq.next_element::<&'de RawValue>()? {
            if let Err(err) = check_numbers_str(raw.get(), "design", 5) {
                return Err(fail(self.error, err));
            }
            if self.summary.versioned_err.is_some() {
                continue;
            }
            if raw.get().contains("auto_face") || raw.get().contains("sketch_placements") || raw.get().contains("\\u") {
                #[derive(serde::Deserialize)]
                struct LinkCheck<'a> {
                    #[serde(borrow, default)]
                    auto_face: Option<&'a RawValue>,
                    #[serde(borrow, default)]
                    sketch_placements: Option<&'a RawValue>,
                }
                if let Ok(check) = serde_json::from_str::<LinkCheck<'_>>(raw.get()) {
                    if let Some(af) = check.auto_face
                        && serde_json::from_str::<bool>(af.get()).is_err()
                    {
                        self.summary.versioned_err = Some(DocError::Invalid("damaged design: invalid periodic spline or revolve convention".into()));
                        continue;
                    }
                    if let Some(pins) = check.sketch_placements {
                        let invalid = || DocError::Invalid("damaged design: invalid captured sketch projection placement".into());
                        if !is_bounded_array(pins.get(), crate::project::MAX_SKETCH_PLACEMENTS) {
                            self.summary.versioned_err = Some(invalid());
                            continue;
                        }
                        match serde_json::from_str::<solidcraft_sketch::Link>(raw.get()) {
                            Ok(link) => {
                                if let Err(err) = crate::project::validate_link_sketch_placements(&link) {
                                    self.summary.versioned_err = Some(err);
                                }
                            }
                            Err(_) => {
                                self.summary.versioned_err = Some(invalid());
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

struct SketchWiresSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for SketchWiresSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SketchWiresSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sketch.wires array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 4, error: self.error }.visit_map(map)?;
        self.mark_wire_invalid();
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        let mut count = 0usize;
        let mut ids = BTreeSet::new();
        let mut work = 0usize;
        while seq.next_element_seed(WireItemSeed { summary: self.summary, ids: &mut ids, work: &mut work, error: self.error })?.is_some() {
            count += 1;
            if count > 20_000 && self.summary.wires_err.is_none() {
                self.summary.wires_err = Some(DocError::Invalid("damaged design: 3D curve arrays, ids or coordinate spaces are invalid".into()));
            }
        }
        Ok(())
    }
}

impl SketchWiresSeed<'_, '_> {
    fn mark_wire_invalid(self) {
        if self.summary.wires_err.is_none() {
            self.summary.wires_err = Some(DocError::Invalid("damaged design: 3D curve arrays, ids or coordinate spaces are invalid".into()));
        }
    }
}

struct WireItemSeed<'a, 'de> {
    summary: &'a mut SketchSummary<'de>,
    ids: &'a mut BTreeSet<String>,
    work: &'a mut usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for WireItemSeed<'_, 'de> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for WireItemSeed<'_, 'de> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("wire object")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
        self.mark_invalid();
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
        self.mark_invalid();
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
        self.mark_invalid();
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        self.mark_invalid();
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
        self.mark_invalid();
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        self.mark_invalid();
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
        self.mark_invalid();
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<(), A::Error> {
        NumberDepthSeed { noun: "design", depth: 5, error: self.error }.visit_seq(seq)?;
        self.mark_invalid();
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut id: Option<String> = None;
        let mut has_link = false;
        let mut link_bad = false;
        let mut space_bad = false;
        let mut pts: Option<(bool, usize)> = None;
        let mut fit: Option<(bool, usize)> = None;
        while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
            match key.0.as_ref() {
                "id" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    id = serde_json::from_str::<String>(raw.get()).ok();
                }
                "link" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    if raw.get() == "null" {
                        has_link = false;
                    } else if serde_json::from_str::<String>(raw.get()).is_ok_and(|s| !s.is_empty() && s.len() <= 512) {
                        has_link = true;
                    } else {
                        link_bad = true;
                    }
                }
                "space" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if let Err(err) = check_numbers_str(raw.get(), "design", 6) {
                        return Err(fail(self.error, err));
                    }
                    if !serde_json::from_str::<String>(raw.get()).is_ok_and(|s| matches!(s.as_str(), "world" | "component")) {
                        space_bad = true;
                    }
                }
                "pts" => {
                    pts = Some(map.next_value_seed(Point3ArraySeed { depth: 6, error: self.error })?);
                }
                "fit" => {
                    fit = Some(map.next_value_seed(Point3ArraySeed { depth: 6, error: self.error })?);
                }
                "ink_width" => {
                    let raw = map.next_value::<&'de RawValue>()?;
                    if !serde_json::from_str::<f64>(raw.get()).is_ok_and(f64::is_finite)
                        && let Err(err) = check_numbers_str(raw.get(), "design", 6)
                    {
                        return Err(fail(self.error, err));
                    }
                }
                _ => {
                    map.next_value_seed(NumberDepthSeed { noun: "design", depth: 6, error: self.error })?;
                }
            }
        }
        if self.summary.wires_err.is_some() {
            return Ok(());
        }
        let id_ok = id.is_some_and(|s| !s.is_empty() && s.len() <= 512 && self.ids.insert(s));
        let pts_ok = matches!(pts, Some((true, n)) if n != 0 && n <= 100_000);
        let pts_len = pts.map_or(0, |(_, n)| n);
        let fit_ok = match fit {
            None => true,
            Some((true, n)) => n <= 500,
            Some((false, _)) => false,
        };
        let fit_len = fit.map_or(0, |(_, n)| n);
        *self.work = self.work.saturating_add(pts_len).saturating_add(fit_len);
        if !id_ok
            || link_bad
            || space_bad
            || !pts_ok
            || !fit_ok
            || *self.work > 1_000_000
            || (pts_len == 1 && fit_len != 1 && !(fit_len == 0 && has_link))
        {
            self.mark_invalid();
        }
        Ok(())
    }
}

impl WireItemSeed<'_, '_> {
    fn mark_invalid(self) {
        if self.summary.wires_err.is_none() {
            self.summary.wires_err = Some(DocError::Invalid("damaged design: 3D curve arrays, ids or coordinate spaces are invalid".into()));
        }
    }
}

/// Validates an array of `[f64; 3]` points with `abs < MAX_REAL` in streaming mode.
struct Point3ArraySeed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for Point3ArraySeed<'_> {
    type Value = (bool, usize);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(bool, usize), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Point3ArraySeed<'_> {
    type Value = (bool, usize);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("array of 3D points")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<(bool, usize), E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok((false, 0))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<(bool, usize), E> {
        Ok((false, 0))
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<(bool, usize), A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok((false, 0))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(bool, usize), A::Error> {
        let mut all_valid = true;
        let mut len = 0usize;
        while let Some(ok) = seq.next_element_seed(Point3Seed { depth: self.depth + 1, error: self.error })? {
            len += 1;
            all_valid &= ok;
        }
        Ok((all_valid, len))
    }
}

struct Point3Seed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for Point3Seed<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<bool, D::Error> {
        if self.depth > 64 {
            return Err(fail(self.error, DocError::Invalid("damaged design: nested too deeply".into())));
        }
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Point3Seed<'_> {
    type Value = bool;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("3D point array")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<bool, E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(false)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<bool, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok(false)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<bool, A::Error> {
        let mut count = 0usize;
        let mut ok = true;
        while let Some(coord_ok) = seq.next_element_seed(CoordSeed { depth: self.depth + 1, error: self.error })? {
            count += 1;
            ok &= coord_ok;
        }
        Ok(ok && count == 3)
    }
}

struct CoordSeed<'a> {
    depth: usize,
    error: &'a mut Option<DocError>,
}

impl<'de> DeserializeSeed<'de> for CoordSeed<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<bool, D::Error> {
        if self.depth > 64 {
            return Err(fail(self.error, DocError::Invalid("damaged design: nested too deeply".into())));
        }
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for CoordSeed<'_> {
    type Value = bool;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("finite coordinate")
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<bool, E> {
        let x = v as f64;
        Ok(x.is_finite() && x.abs() < MAX_REAL)
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<bool, E> {
        let x = v as f64;
        Ok(x.is_finite() && x.abs() < MAX_REAL)
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<bool, E> {
        if !(x.is_finite() && x.abs() <= MAX_REAL) {
            return Err(fail(self.error, DocError::Invalid(format!("damaged design: the number {x} is out of range"))));
        }
        Ok(x.abs() < MAX_REAL)
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<bool, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_seq(seq)?;
        Ok(false)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<bool, A::Error> {
        NumberDepthSeed { noun: "design", depth: self.depth, error: self.error }.visit_map(map)?;
        Ok(false)
    }
}

/// Stream-validate `configs.rules` element by element so valid rule lists up to
/// [`crate::config::MAX_RULES`] never exceed a single-value budget while bounding each rule.
pub(crate) fn validate_rules_list(s: &str) -> Result<()> {
    struct RulesVisitor<'a> {
        error: &'a mut Option<DocError>,
    }
    impl<'de> Visitor<'de> for RulesVisitor<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("configuration rules array")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_map<A: MapAccess<'de>>(self, _: A) -> std::result::Result<(), A::Error> {
            Err(fail(self.error, DocError::Invalid("configuration rules: rules must be an array".into())))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                count += 1;
                if count > crate::config::MAX_RULES {
                    return Err(fail(self.error, DocError::Invalid("configuration rules: too many rules".into())));
                }
                let val = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES).map_err(|_| {
                    fail::<A::Error>(self.error, DocError::Invalid("configuration rules: condition nesting or node limit exceeded".into()))
                })?;
                if let Err(err) = crate::config::validate_rule_value(&val) {
                    return Err(fail(self.error, err));
                }
            }
            Ok(())
        }
    }
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let res = de.deserialize_any(RulesVisitor { error: &mut error }).and_then(|()| de.end());
    if let Some(err) = error {
        return Err(err);
    }
    res.map_err(|_| DocError::Invalid("configuration rules: rules must be an array".into()))
}

/// Stream-validate `configs.columns` element by element.
pub(crate) fn validate_columns_list(s: &str) -> Result<()> {
    struct ColumnsVisitor<'a> {
        error: &'a mut Option<DocError>,
    }
    impl<'de> Visitor<'de> for ColumnsVisitor<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("configuration columns array")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                count += 1;
                if count > crate::config::MAX_COLUMNS {
                    return Err(fail(self.error, DocError::Invalid("too many configuration columns".into())));
                }
                let val = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES)
                    .map_err(|_| fail::<A::Error>(self.error, DocError::Invalid("invalid or oversized configuration face target".into())))?;
                if let Err(err) = crate::config::validate_column_value(&val) {
                    return Err(fail(self.error, err));
                }
            }
            Ok(())
        }
    }
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let res = de.deserialize_any(ColumnsVisitor { error: &mut error }).and_then(|()| de.end());
    if let Some(err) = error {
        return Err(err);
    }
    res.map_err(|_| DocError::Invalid("too many configuration columns".into()))
}

fn invalid_offset_ref() -> DocError {
    DocError::Invalid("damaged design: invalid analytic offset topology or boundary reference".into())
}

struct BoundedIdSeed;

impl<'de> DeserializeSeed<'de> for BoundedIdSeed {
    type Value = String;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<String, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = String;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a bounded identifier string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<String, E> {
                if v.is_empty() || v.len() > 512 || v.chars().any(char::is_control) {
                    return Err(E::custom("invalid identifier"));
                }
                Ok(v.to_owned())
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<String, E> {
                if v.is_empty() || v.len() > 512 || v.chars().any(char::is_control) {
                    return Err(E::custom("invalid identifier"));
                }
                Ok(v)
            }
        }
        d.deserialize_str(V)
    }
}

struct OptStrSeed;

impl<'de> DeserializeSeed<'de> for OptStrSeed {
    type Value = Option<String>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Option<String>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Option<String>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Option<String>, E> {
                Ok(Some(v.to_owned()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Option<String>, E> {
                Ok(Some(v))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Option<String>, E> {
                Ok(None)
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Option<String>, E> {
                Ok(None)
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Option<String>, E> {
                Ok(None)
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Option<String>, E> {
                Ok(None)
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                Ok(None)
            }
            fn visit_none<E: de::Error>(self) -> std::result::Result<Option<String>, E> {
                Ok(None)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Option<String>, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(None)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Option<String>, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(None)
            }
        }
        d.deserialize_any(V)
    }
}

/// Stream-validate a `profiles` selection (`whole_boundaries`, `offset_boundaries`,
/// `text_regions`, `linked_faces`, `sided_curves`, `curves` with `sides`, or `mixed`, whose picks
/// are each judged as a selection of their own) directly without allocating a `serde_json::Value`
/// tree. Also the check behind the `*_selection_from_value` entry points of
/// [`crate::format_offsets`], so a profile reference is judged by one function.
pub(crate) fn validate_profile_selection(s: &str) -> Result<()> {
    validate_selection(s, false)
}

/// [`validate_profile_selection`]; `in_mixed` when `s` is a pick of a mixed list, which may not be
/// a mixed list itself.
fn validate_selection(s: &str, in_mixed: bool) -> Result<()> {
    struct OuterVisitor<'a>(&'a mut Option<DocError>, bool);
    impl<'de> Visitor<'de> for OuterVisitor<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("profile selection")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            let mut kind: Option<String> = None;
            let mut profiles: Option<&'de RawValue> = None;
            let mut associations: Option<&'de RawValue> = None;
            let mut links: Option<&'de RawValue> = None;
            let mut loops: Option<&'de RawValue> = None;
            let mut sides: Option<&'de RawValue> = None;
            let mut holes: Option<&'de RawValue> = None;
            let mut beside: Option<&'de RawValue> = None;
            let mut picks: Option<&'de RawValue> = None;
            let mut other_key = false;
            while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                match key.0.as_ref() {
                    "type" => kind = map.next_value_seed(OptStrSeed)?,
                    "profiles" => profiles = Some(map.next_value::<&'de RawValue>()?),
                    "associations" => associations = Some(map.next_value::<&'de RawValue>()?),
                    "links" => links = Some(map.next_value::<&'de RawValue>()?),
                    "loops" => loops = Some(map.next_value::<&'de RawValue>()?),
                    "sides" => sides = Some(map.next_value::<&'de RawValue>()?),
                    "holes" => holes = Some(map.next_value::<&'de RawValue>()?),
                    "beside" => beside = Some(map.next_value::<&'de RawValue>()?),
                    "picks" => picks = Some(map.next_value::<&'de RawValue>()?),
                    _ => {
                        other_key = true;
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            // `picks` belongs to a mixed list alone. `holes` and `beside` are read for a curve pick
            // only and ignored on another kind: a release before them keeps them when the pick is made
            // again.
            let other_key = other_key || (picks.is_some() && kind.as_deref() != Some("mixed"));
            match kind.as_deref() {
                Some("mixed") => {
                    if self.1 || other_key || profiles.is_some() || associations.is_some() || links.is_some() || loops.is_some() || sides.is_some() {
                        return Err(fail(self.0, invalid_offset_ref()));
                    }
                    let Some(raw) = picks else {
                        return Err(fail(self.0, invalid_offset_ref()));
                    };
                    if let Err(err) = validate_mixed_picks_str(raw.get()) {
                        return Err(fail(self.0, err));
                    }
                }
                Some("whole_boundaries") => {
                    if other_key || associations.is_some() || links.is_some() || loops.is_some() || sides.is_some() {
                        return Err(fail(self.0, invalid_offset_ref()));
                    }
                    let Some(raw) = profiles else {
                        return Err(fail(self.0, invalid_offset_ref()));
                    };
                    if let Err(err) = validate_whole_profiles_str(raw.get()) {
                        return Err(fail(self.0, err));
                    }
                }
                Some("text_regions" | "linked_faces") => {
                    if other_key || profiles.is_some() || associations.is_some() || loops.is_some() || sides.is_some() {
                        return Err(fail(self.0, invalid_offset_ref()));
                    }
                    let Some(raw) = links else {
                        return Err(fail(self.0, invalid_offset_ref()));
                    };
                    if let Err(err) = validate_link_ids_str(raw.get()) {
                        return Err(fail(self.0, err));
                    }
                }
                Some("sided_curves") => {
                    if other_key || profiles.is_some() || associations.is_some() || links.is_some() || sides.is_some() {
                        return Err(fail(self.0, invalid_offset_ref()));
                    }
                    let Some(raw) = loops else {
                        return Err(fail(self.0, invalid_offset_ref()));
                    };
                    if let Err(err) = validate_sided_loops_str(raw.get()) {
                        return Err(fail(self.0, err));
                    }
                }
                Some("curves") => {
                    if let Some(holes_raw) = holes
                        && let Err(err) = validate_curve_holes_str(holes_raw.get())
                    {
                        return Err(fail(self.0, err));
                    }
                    if let Some(beside_raw) = beside
                        && let Err(err) = validate_outlines_str(beside_raw.get(), &mut { MAX_SIDED_CURVES })
                    {
                        return Err(fail(self.0, err));
                    }
                    if let Some(sides_raw) = sides {
                        let Some(loops_raw) = loops else {
                            return Err(fail(self.0, invalid_offset_ref()));
                        };
                        if let Err(err) = validate_curve_sides_str(loops_raw.get(), sides_raw.get()) {
                            return Err(fail(self.0, err));
                        }
                    }
                }
                // What a feature left without `profiles` takes (#33362): the type alone, and never a
                // pick of a mixed list, which names one profile.
                Some("drawn_material" | "drawn_material_filled") => {
                    if self.1 || other_key || profiles.is_some() || associations.is_some() || links.is_some() || loops.is_some() || sides.is_some() {
                        return Err(fail(self.0, invalid_offset_ref()));
                    }
                }
                Some("offset_boundaries") => {
                    if other_key || profiles.is_some() || links.is_some() || loops.is_some() || sides.is_some() {
                        return Err(fail(self.0, invalid_offset_ref()));
                    }
                    let Some(raw) = associations else {
                        return Err(fail(self.0, invalid_offset_ref()));
                    };
                    if let Err(err) = validate_offset_associations_str(raw.get()) {
                        return Err(fail(self.0, err));
                    }
                }
                _ => {}
            }
            Ok(())
        }
    }
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let res = de.deserialize_any(OuterVisitor(&mut error, in_mixed)).and_then(|()| de.end());
    if let Some(err) = error {
        return Err(err);
    }
    res.map_err(|_| invalid_offset_ref())
}

/// A mixed list's picks: 1 to 128 of them, each a selection of one form judged as it is alone.
fn validate_mixed_picks_str(s: &str) -> Result<()> {
    struct PicksVisitor<'a>(&'a mut Option<DocError>);
    impl<'de> Visitor<'de> for PicksVisitor<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("mixed profile picks")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            while let Some(pick) = seq.next_element::<&'de RawValue>()? {
                count = count.saturating_add(1);
                if count > 128 {
                    return Err(de::Error::custom("too many mixed profile picks"));
                }
                if let Err(err) = validate_selection(pick.get(), true) {
                    return Err(fail(self.0, err));
                }
            }
            if count == 0 {
                return Err(de::Error::custom("empty mixed profile picks"));
            }
            Ok(())
        }
    }
    let mut error = None;
    let mut de = serde_json::Deserializer::from_str(s);
    let res = de.deserialize_seq(PicksVisitor(&mut error)).and_then(|()| de.end());
    if let Some(err) = error {
        return Err(err);
    }
    res.map_err(|_| invalid_offset_ref())
}

fn validate_link_ids_str(s: &str) -> Result<()> {
    validate_offset_associations_str(s)
}

fn parse_sided_loop_curves(s: &str, remaining: &mut usize) -> Result<BTreeSet<String>> {
    struct EntrySeed;
    impl<'de> DeserializeSeed<'de> for EntrySeed {
        type Value = String;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<String, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = String;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("sided curve entry")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<String, A::Error> {
                    let mut curve: Option<String> = None;
                    let mut side_ok = false;
                    while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                        match key.0.as_ref() {
                            "curve" => curve = Some(map.next_value_seed(BoundedIdSeed)?),
                            "side" => {
                                let side = map.next_value::<BorrowedKey<'de>>()?;
                                if !matches!(side.0.as_ref(), "inside" | "outside" | "left" | "right" | "both") {
                                    return Err(de::Error::custom("invalid curve side"));
                                }
                                side_ok = true;
                            }
                            _ => return Err(de::Error::custom("unexpected sided curve key")),
                        }
                    }
                    let Some(curve) = curve.filter(|_| side_ok) else {
                        return Err(de::Error::custom("missing curve or side"));
                    };
                    Ok(curve)
                }
            }
            d.deserialize_map(V)
        }
    }
    struct LoopVisitor;
    impl<'de> Visitor<'de> for LoopVisitor {
        type Value = BTreeSet<String>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("sided curve loop")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<BTreeSet<String>, A::Error> {
            let mut seen = BTreeSet::new();
            while let Some(curve) = seq.next_element_seed(EntrySeed)? {
                if seen.len() >= MAX_SIDED_LOOP_CURVES || !seen.insert(curve) {
                    return Err(de::Error::custom("too many or duplicate sided curves"));
                }
            }
            if seen.is_empty() {
                return Err(de::Error::custom("empty sided curve loop"));
            }
            Ok(seen)
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    let seen = de.deserialize_seq(LoopVisitor).and_then(|seen| de.end().map(|()| seen)).map_err(|_| invalid_offset_ref())?;
    *remaining = remaining.checked_sub(seen.len()).ok_or_else(invalid_offset_ref)?;
    Ok(seen)
}

fn validate_sided_loops_str(s: &str) -> Result<()> {
    struct LoopsVisitor;
    impl<'de> Visitor<'de> for LoopsVisitor {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("sided_curves loops array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            let mut remaining = MAX_SIDED_CURVES;
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                count = count.saturating_add(1);
                if count > MAX_SIDED_PROFILES {
                    return Err(de::Error::custom("too many sided loops"));
                }
                parse_sided_loop_curves(raw.get(), &mut remaining).map_err(|_| de::Error::custom("invalid sided loop"))?;
            }
            if count == 0 {
                return Err(de::Error::custom("empty sided loops"));
            }
            Ok(())
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(LoopsVisitor).and_then(|()| de.end()).map_err(|_| invalid_offset_ref())
}

/// A JSON array of at most `max` entries, each left as text.
fn parse_raw_list(s: &str, max: usize) -> Result<Vec<&RawValue>> {
    struct RawListVisitor(usize);
    impl<'de> Visitor<'de> for RawListVisitor {
        type Value = Vec<&'de RawValue>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("bounded JSON array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<&'de RawValue>, A::Error> {
            let mut out = Vec::new();
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                if out.len() >= self.0 {
                    return Err(de::Error::custom("too many entries"));
                }
                out.push(raw);
            }
            Ok(out)
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(RawListVisitor(max)).and_then(|v| de.end().map(|()| v)).map_err(|_| invalid_offset_ref())
}

/// The size of a curve pick's `holes`: lists of the curves of each hole, one list per loop. How
/// many lists there are is not compared with the loops (evaluation does that).
fn validate_curve_holes_str(holes_s: &str) -> Result<()> {
    let holes = parse_raw_list(holes_s, MAX_SIDED_PROFILES)?;
    let mut remaining = MAX_SIDED_CURVES;
    for of_loop in holes {
        validate_outlines_str(of_loop.get(), &mut remaining)?;
    }
    Ok(())
}

/// The size of a list of outlines, each a list of curves: the holes of one loop, or a curve pick's
/// `beside`. `remaining` is how many curves they may still name.
fn validate_outlines_str(outlines_s: &str, remaining: &mut usize) -> Result<()> {
    for outline in parse_raw_list(outlines_s, MAX_MODEL_WHOLE_HOLES)? {
        let curves = parse_raw_list(outline.get(), MAX_SIDED_LOOP_CURVES)?;
        *remaining = remaining.checked_sub(curves.len()).ok_or_else(invalid_offset_ref)?;
        if curves.is_empty() {
            return Err(invalid_offset_ref());
        }
        for curve in curves {
            let mut de = serde_json::Deserializer::from_str(curve.get());
            BoundedIdSeed.deserialize(&mut de).map_err(|_| invalid_offset_ref())?;
        }
    }
    Ok(())
}

fn validate_curve_sides_str(loops_s: &str, sides_s: &str) -> Result<()> {
    fn is_empty_array(s: &str) -> bool {
        struct EmptyVisitor;
        impl<'de> Visitor<'de> for EmptyVisitor {
            type Value = bool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("empty JSON array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<bool, A::Error> {
                Ok(seq.next_element::<IgnoredAny>()?.is_none())
            }
        }
        let mut de = serde_json::Deserializer::from_str(s);
        matches!(de.deserialize_seq(EmptyVisitor), Ok(true) if de.end().is_ok())
    }
    fn check_curve_names_match(s: &str, named: &BTreeSet<String>) -> Result<()> {
        struct NamesVisitor<'a>(&'a BTreeSet<String>);
        impl<'de> Visitor<'de> for NamesVisitor<'_> {
            type Value = ();
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("curve id array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
                let mut matched = BTreeSet::new();
                while let Some(name) = seq.next_element::<BorrowedKey<'de>>()? {
                    let Some(existing) = self.0.get(name.0.as_ref()) else {
                        return Err(de::Error::custom("curve not in loop sides"));
                    };
                    matched.insert(existing.as_str());
                }
                if matched.len() != self.0.len() {
                    return Err(de::Error::custom("missing curve from loop sides"));
                }
                Ok(())
            }
        }
        let mut de = serde_json::Deserializer::from_str(s);
        de.deserialize_seq(NamesVisitor(named)).and_then(|()| de.end()).map_err(|_| invalid_offset_ref())
    }
    let loops = parse_raw_list(loops_s, MAX_SIDED_PROFILES)?;
    let sides = parse_raw_list(sides_s, MAX_SIDED_PROFILES)?;
    if sides.len() != loops.len() {
        return Err(invalid_offset_ref());
    }
    let mut remaining = MAX_SIDED_CURVES;
    for (curves_raw, loop_sides_raw) in loops.iter().zip(&sides) {
        if is_empty_array(loop_sides_raw.get()) {
            continue;
        }
        let named = parse_sided_loop_curves(loop_sides_raw.get(), &mut remaining)?;
        check_curve_names_match(curves_raw.get(), &named)?;
    }
    Ok(())
}

fn parse_whole_loop(s: &str, total: &mut usize) -> Result<Vec<String>> {
    struct LoopVisitor<'a>(&'a mut usize);
    impl<'de> Visitor<'de> for LoopVisitor<'_> {
        type Value = Vec<String>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("whole boundary loop")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<String>, A::Error> {
            let mut ids = Vec::new();
            while let Some(id) = seq.next_element_seed(BoundedIdSeed)? {
                if ids.len() >= crate::profile_refs::MAX_WHOLE_LOOP_CURVES {
                    return Err(de::Error::custom("loop exceeds curve limit"));
                }
                *self.0 = self.0.saturating_add(1);
                if *self.0 > crate::profile_refs::MAX_WHOLE_CURVES {
                    return Err(de::Error::custom("selection exceeds curve limit"));
                }
                ids.push(id);
            }
            if ids.is_empty() {
                return Err(de::Error::custom("empty loop"));
            }
            ids.sort();
            if ids.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(de::Error::custom("duplicate curve in loop"));
            }
            Ok(ids)
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(LoopVisitor(total)).and_then(|ids| de.end().map(|()| ids)).map_err(|_| invalid_offset_ref())
}

fn validate_whole_profiles_str(s: &str) -> Result<()> {
    struct HolesVisitor<'a> {
        outer: &'a [String],
        total: &'a mut usize,
    }
    impl<'de> Visitor<'de> for HolesVisitor<'_> {
        type Value = Vec<Vec<String>>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("profile holes array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<Vec<String>>, A::Error> {
            let mut holes = Vec::new();
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                if holes.len() >= crate::profile_refs::MAX_MODEL_WHOLE_HOLES {
                    return Err(de::Error::custom("too many holes"));
                }
                let hole = parse_whole_loop(raw.get(), self.total).map_err(|_| de::Error::custom("invalid hole"))?;
                if hole.iter().any(|curve| self.outer.binary_search(curve).is_ok()) {
                    return Err(de::Error::custom("hole shares curve with outer"));
                }
                holes.push(hole);
            }
            holes.sort();
            if holes.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(de::Error::custom("duplicate hole"));
            }
            Ok(holes)
        }
    }
    struct ProfileSeed<'a> {
        total: &'a mut usize,
    }
    impl<'de> DeserializeSeed<'de> for ProfileSeed<'_> {
        type Value = (Vec<String>, Vec<Vec<String>>);
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<Self::Value, D::Error> {
            struct V<'a>(&'a mut usize);
            impl<'de> Visitor<'de> for V<'_> {
                type Value = (Vec<String>, Vec<Vec<String>>);
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("whole profile object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                    let mut outer_raw: Option<&'de RawValue> = None;
                    let mut holes_raw: Option<&'de RawValue> = None;
                    while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                        match key.0.as_ref() {
                            "outer" => outer_raw = Some(map.next_value::<&'de RawValue>()?),
                            "holes" => holes_raw = Some(map.next_value::<&'de RawValue>()?),
                            _ => return Err(de::Error::custom("unexpected profile key")),
                        }
                    }
                    let (Some(outer_raw), Some(holes_raw)) = (outer_raw, holes_raw) else {
                        return Err(de::Error::custom("missing outer or holes"));
                    };
                    let outer = parse_whole_loop(outer_raw.get(), self.0).map_err(|_| de::Error::custom("invalid outer"))?;
                    let mut holes_de = serde_json::Deserializer::from_str(holes_raw.get());
                    let holes = holes_de
                        .deserialize_seq(HolesVisitor { outer: &outer, total: self.0 })
                        .and_then(|h| holes_de.end().map(|()| h))
                        .map_err(|_| de::Error::custom("invalid holes"))?;
                    Ok((outer, holes))
                }
            }
            d.deserialize_map(V(self.total))
        }
    }
    struct ProfilesVisitor;
    impl<'de> Visitor<'de> for ProfilesVisitor {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("whole_boundaries profiles array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            let mut total = 0usize;
            let mut identities = BTreeSet::new();
            while let Some(identity) = seq.next_element_seed(ProfileSeed { total: &mut total })? {
                count += 1;
                if count > 128 || !identities.insert(identity) {
                    return Err(de::Error::custom("too many or duplicate profiles"));
                }
            }
            if count == 0 {
                return Err(de::Error::custom("empty profiles"));
            }
            Ok(())
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(ProfilesVisitor).and_then(|()| de.end()).map_err(|_| invalid_offset_ref())
}

fn validate_offset_associations_str(s: &str) -> Result<()> {
    struct AssocVisitor;
    impl<'de> Visitor<'de> for AssocVisitor {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("offset_boundaries associations array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut seen = BTreeSet::new();
            while let Some(id) = seq.next_element_seed(BoundedIdSeed)? {
                if seen.len() >= 128 || !seen.insert(id) {
                    return Err(de::Error::custom("too many or duplicate associations"));
                }
            }
            if seen.is_empty() {
                return Err(de::Error::custom("empty associations"));
            }
            Ok(())
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(AssocVisitor).and_then(|()| de.end()).map_err(|_| invalid_offset_ref())
}

/// Stream-validate `body_transfer.bodies` enforcing limits on decoded names (count `1..=1000`,
/// decoded byte length `<= 512`, non-empty, no control characters, unique) rather than raw JSON
/// spelling length.
fn validate_body_transfer_names_str(s: &str) -> Result<()> {
    struct BodyNameSeed;
    impl<'de> DeserializeSeed<'de> for BodyNameSeed {
        type Value = String;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<String, D::Error> {
            struct V;
            impl Visitor<'_> for V {
                type Value = String;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a bounded body name")
                }
                fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<String, E> {
                    if v.trim().is_empty() || v.len() > 512 || v.chars().any(char::is_control) {
                        return Err(E::custom("invalid body name"));
                    }
                    Ok(v.to_owned())
                }
                fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<String, E> {
                    if v.trim().is_empty() || v.len() > 512 || v.chars().any(char::is_control) {
                        return Err(E::custom("invalid body name"));
                    }
                    Ok(v)
                }
            }
            d.deserialize_str(V)
        }
    }
    struct BodiesVisitor;
    impl<'de> Visitor<'de> for BodiesVisitor {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("body_transfer bodies array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut names = BTreeSet::new();
            while let Some(name) = seq.next_element_seed(BodyNameSeed)? {
                if names.len() >= 1000 || !names.insert(name) {
                    return Err(de::Error::custom("too many or duplicate bodies"));
                }
            }
            if names.is_empty() {
                return Err(de::Error::custom("empty bodies"));
            }
            Ok(())
        }
    }
    let invalid = || DocError::Invalid("damaged design: body transfer needs bounded unique bodies, components and a rigid placement".into());
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(BodiesVisitor).and_then(|()| de.end()).map_err(|_| invalid())
}

/// Stream-validate `sketch.freeform_chain_offsets` one record at a time so valid lists of up to
/// 128 large chain offset records never hit a whole-array `Value` budget.
fn validate_freeform_chain_offsets_str(s: &str) -> Result<()> {
    let invalid = || DocError::Invalid("damaged design: invalid trimmed chain offset metadata".into());
    struct ChainVisitor;
    impl<'de> Visitor<'de> for ChainVisitor {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("freeform_chain_offsets array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            let mut outputs = BTreeSet::new();
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                count = count.saturating_add(1);
                if count > 128 {
                    return Err(de::Error::custom("too many chain offset records"));
                }
                let record = from_str_bounded(raw.get(), MAX_SMALL_VALUE_BYTES).map_err(|_| de::Error::custom("record exceeds budget"))?;
                let Some(object) = record.as_object() else {
                    return Err(de::Error::custom("record must be an object"));
                };
                if object.len() != 3 || object.keys().any(|key| !matches!(key.as_str(), "sources" | "outputs" | "distance")) {
                    return Err(de::Error::custom("unexpected record keys"));
                }
                let Some(sources) = record.get("sources").and_then(Value::as_array) else {
                    return Err(de::Error::custom("missing sources"));
                };
                let Some(made) = record.get("outputs").and_then(Value::as_array) else {
                    return Err(de::Error::custom("missing outputs"));
                };
                if sources.is_empty() || sources.len() > 512 || made.is_empty() || made.len() > 512 {
                    return Err(de::Error::custom("sources or outputs out of range"));
                }
                for source in sources {
                    let Some(pair) = source.as_array() else {
                        return Err(de::Error::custom("source must be array"));
                    };
                    if pair.len() != 2 {
                        return Err(de::Error::custom("source pair length"));
                    }
                    let Some(id) = pair[0].as_str() else {
                        return Err(de::Error::custom("source id must be string"));
                    };
                    if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) || pair[1].as_bool().is_none() {
                        return Err(de::Error::custom("invalid source entry"));
                    }
                }
                for output in made {
                    let Some(id) = output.as_str() else {
                        return Err(de::Error::custom("output id must be string"));
                    };
                    if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) || !outputs.insert(id.to_owned()) {
                        return Err(de::Error::custom("invalid or duplicate output"));
                    }
                }
                let Some(distance) = record.get("distance").and_then(Value::as_f64) else {
                    return Err(de::Error::custom("missing distance"));
                };
                if !distance.is_finite() || !(1e-9..=MAX_REAL).contains(&distance.abs()) {
                    return Err(de::Error::custom("distance out of range"));
                }
            }
            Ok(())
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(ChainVisitor).and_then(|()| de.end()).map_err(|_| invalid())
}

/// Stream-validate `sketch.offsets` directly without building a whole-subtree `serde_json::Value`
/// (up to 128 topology groups, 512 roles per group, 20,000 roles per sketch, 1,000,000 roles per
/// design, plus any offsets without topology).
fn validate_sketch_offsets(s: &str, total_roles: &mut usize) -> Result<()> {
    struct RoleInfo {
        output: String,
        start: String,
        end: String,
        retired: bool,
    }
    struct FlagsVisitor;
    impl<'de> Visitor<'de> for FlagsVisitor {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("offset role flags object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            let (mut c, mut cl, mut r, mut fx) = (false, false, false, false);
            while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                match key.0.as_ref() {
                    "construction" => {
                        let _: bool = map.next_value()?;
                        c = true;
                    }
                    "centerline" => {
                        let _: bool = map.next_value()?;
                        cl = true;
                    }
                    "reversed" => {
                        let _: bool = map.next_value()?;
                        r = true;
                    }
                    "fixed" => {
                        let _: bool = map.next_value()?;
                        fx = true;
                    }
                    _ => return Err(de::Error::custom("unexpected flag key")),
                }
            }
            if !(c && cl && r && fx) {
                return Err(de::Error::custom("missing flag key"));
            }
            Ok(())
        }
    }
    struct RoleSeed;
    impl<'de> DeserializeSeed<'de> for RoleSeed {
        type Value = RoleInfo;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<RoleInfo, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = RoleInfo;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("offset role object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<RoleInfo, A::Error> {
                    let mut output = None;
                    let mut start = None;
                    let mut end = None;
                    let mut is_arc = None;
                    let mut retired = None;
                    while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                        match key.0.as_ref() {
                            "output" => output = Some(map.next_value_seed(BoundedIdSeed)?),
                            "start" => start = Some(map.next_value_seed(BoundedIdSeed)?),
                            "end" => end = Some(map.next_value_seed(BoundedIdSeed)?),
                            "kind" => {
                                let k = map.next_value::<BorrowedKey<'de>>()?;
                                is_arc = match k.0.as_ref() {
                                    "line" => Some(false),
                                    "arc" => Some(true),
                                    _ => return Err(de::Error::custom("invalid role kind")),
                                };
                            }
                            "retired" => retired = Some(map.next_value::<bool>()?),
                            "flags" => {
                                let raw = map.next_value::<&'de RawValue>()?;
                                let mut fde = serde_json::Deserializer::from_str(raw.get());
                                fde.deserialize_map(FlagsVisitor).and_then(|()| fde.end()).map_err(|_| de::Error::custom("invalid flags"))?;
                            }
                            _ => return Err(de::Error::custom("unexpected role key")),
                        }
                    }
                    let (Some(output), Some(start), Some(end), Some(is_arc), Some(retired)) = (output, start, end, is_arc, retired) else {
                        return Err(de::Error::custom("missing role field"));
                    };
                    if retired && !is_arc {
                        return Err(de::Error::custom("only arc roles may be retired"));
                    }
                    Ok(RoleInfo { output, start, end, retired })
                }
            }
            d.deserialize_map(V)
        }
    }
    fn parse_sources(s: &str) -> Result<Vec<String>> {
        struct PairSeed;
        impl<'de> DeserializeSeed<'de> for PairSeed {
            type Value = String;
            fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<String, D::Error> {
                struct V;
                impl<'de> Visitor<'de> for V {
                    type Value = String;
                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str("offset source pair")
                    }
                    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<String, A::Error> {
                        let Some(id) = seq.next_element_seed(BoundedIdSeed)? else {
                            return Err(de::Error::custom("missing source id"));
                        };
                        let Some(_flag) = seq.next_element::<bool>()? else {
                            return Err(de::Error::custom("missing source bool"));
                        };
                        if seq.next_element::<IgnoredAny>()?.is_some() {
                            return Err(de::Error::custom("extra source pair element"));
                        }
                        Ok(id)
                    }
                }
                d.deserialize_seq(V)
            }
        }
        struct SourcesVisitor;
        impl<'de> Visitor<'de> for SourcesVisitor {
            type Value = Vec<String>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("offset sources array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<String>, A::Error> {
                let mut out = Vec::new();
                while let Some(id) = seq.next_element_seed(PairSeed)? {
                    if out.len() >= 512 {
                        return Err(de::Error::custom("too many sources"));
                    }
                    out.push(id);
                }
                Ok(out)
            }
        }
        let mut de = serde_json::Deserializer::from_str(s);
        de.deserialize_seq(SourcesVisitor).and_then(|v| de.end().map(|()| v)).map_err(|_| invalid_offset_ref())
    }
    fn parse_roles(s: &str) -> Result<Vec<RoleInfo>> {
        struct RolesVisitor;
        impl<'de> Visitor<'de> for RolesVisitor {
            type Value = Vec<RoleInfo>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("offset roles array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<RoleInfo>, A::Error> {
                let mut out = Vec::new();
                while let Some(role) = seq.next_element_seed(RoleSeed)? {
                    if out.len() >= 512 {
                        return Err(de::Error::custom("too many roles"));
                    }
                    out.push(role);
                }
                Ok(out)
            }
        }
        let mut de = serde_json::Deserializer::from_str(s);
        de.deserialize_seq(RolesVisitor).and_then(|v| de.end().map(|()| v)).map_err(|_| invalid_offset_ref())
    }
    fn parse_active(s: &str) -> Result<Vec<String>> {
        struct ActiveVisitor;
        impl<'de> Visitor<'de> for ActiveVisitor {
            type Value = Vec<String>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("offset outputs array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<String>, A::Error> {
                let mut out = Vec::new();
                while let Some(id) = seq.next_element_seed(BoundedIdSeed)? {
                    if out.len() >= 512 {
                        return Err(de::Error::custom("too many active outputs"));
                    }
                    out.push(id);
                }
                Ok(out)
            }
        }
        let mut de = serde_json::Deserializer::from_str(s);
        de.deserialize_seq(ActiveVisitor).and_then(|v| de.end().map(|()| v)).map_err(|_| invalid_offset_ref())
    }
    struct TopoData<'de> {
        version: u64,
        id: String,
        roles_raw: &'de RawValue,
    }
    fn parse_topology<'de>(s: &'de str) -> Result<TopoData<'de>> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = TopoData<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("offset topology object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<TopoData<'de>, A::Error> {
                let mut version = None;
                let mut id = None;
                let mut roles_raw = None;
                while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                    match key.0.as_ref() {
                        "version" => version = Some(map.next_value::<u64>()?),
                        "id" => id = Some(map.next_value_seed(BoundedIdSeed)?),
                        "roles" => roles_raw = Some(map.next_value::<&'de RawValue>()?),
                        _ => return Err(de::Error::custom("unexpected topology key")),
                    }
                }
                let (Some(version), Some(id), Some(roles_raw)) = (version, id, roles_raw) else {
                    return Err(de::Error::custom("missing topology field"));
                };
                Ok(TopoData { version, id, roles_raw })
            }
        }
        let mut de = serde_json::Deserializer::from_str(s);
        de.deserialize_map(V).and_then(|t| de.end().map(|()| t)).map_err(|_| invalid_offset_ref())
    }
    struct OffsetState<'a> {
        total_roles: &'a mut usize,
        sketch_roles: usize,
        groups: BTreeSet<String>,
        outputs: BTreeSet<String>,
        point_owners: BTreeMap<String, String>,
    }
    struct OffsetItemSeed<'a, 'b>(&'a mut OffsetState<'b>);
    impl<'de> DeserializeSeed<'de> for OffsetItemSeed<'_, '_> {
        type Value = ();
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for OffsetItemSeed<'_, '_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("sketch offset entry")
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_none<E: de::Error>(self) -> std::result::Result<(), E> {
            Ok(())
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            let mut topology: Option<&'de RawValue> = None;
            let mut closed: Option<&'de RawValue> = None;
            let mut distance: Option<&'de RawValue> = None;
            let mut sources: Option<&'de RawValue> = None;
            let mut outputs: Option<&'de RawValue> = None;
            while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                match key.0.as_ref() {
                    "topology" => topology = Some(map.next_value::<&'de RawValue>()?),
                    "closed" => closed = Some(map.next_value::<&'de RawValue>()?),
                    "distance" => distance = Some(map.next_value::<&'de RawValue>()?),
                    "sources" => sources = Some(map.next_value::<&'de RawValue>()?),
                    "outputs" => outputs = Some(map.next_value::<&'de RawValue>()?),
                    _ => {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            let Some(topo_raw) = topology.filter(|raw| raw.get() != "null") else {
                return Ok(());
            };
            let state = self.0;
            if state.groups.len() >= 128 {
                return Err(de::Error::custom("too many offset groups"));
            }
            let topo = parse_topology(topo_raw.get()).map_err(|_| de::Error::custom("invalid topology"))?;
            if !state.groups.insert(topo.id.clone())
                || topo.version != 1
                || !closed.is_some_and(|raw| matches!(serde_json::from_str::<bool>(raw.get()), Ok(true)))
            {
                return Err(de::Error::custom("invalid topology header"));
            }
            let dist = distance.and_then(|raw| serde_json::from_str::<f64>(raw.get()).ok()).ok_or_else(|| de::Error::custom("missing distance"))?;
            if !dist.is_finite() || dist.abs() <= 1e-9 || dist.abs() >= 1e9 {
                return Err(de::Error::custom("distance out of range"));
            }
            let sources = parse_sources(sources.ok_or_else(|| de::Error::custom("missing sources"))?.get())
                .map_err(|_| de::Error::custom("invalid sources"))?;
            let roles = parse_roles(topo.roles_raw.get()).map_err(|_| de::Error::custom("invalid roles"))?;
            let active =
                parse_active(outputs.ok_or_else(|| de::Error::custom("missing outputs"))?.get()).map_err(|_| de::Error::custom("invalid outputs"))?;
            if roles.is_empty() || roles.len() > 512 || roles.len() != sources.len() || active.len() > roles.len() {
                return Err(de::Error::custom("role/source/active length mismatch"));
            }
            *state.total_roles = state.total_roles.saturating_add(roles.len());
            state.sketch_roles = state.sketch_roles.saturating_add(roles.len());
            if *state.total_roles > 1_000_000 || state.sketch_roles > 20_000 {
                return Err(de::Error::custom("too many offset roles"));
            }
            let mut active_index = 0usize;
            let mut source_ids = BTreeSet::new();
            for (source, role) in sources.iter().zip(&roles) {
                if !source_ids.insert(source.as_str())
                    || source == &role.output
                    || !state.outputs.insert(role.output.clone())
                    || role.start == role.end
                {
                    return Err(de::Error::custom("duplicate or conflicting offset ids"));
                }
                for point in [&role.start, &role.end] {
                    if point == &role.output
                        || point == source
                        || state.point_owners.insert(point.clone(), topo.id.clone()).is_some_and(|owner| owner != topo.id)
                    {
                        return Err(de::Error::custom("conflicting offset point owner"));
                    }
                }
                if !role.retired {
                    if active.get(active_index).is_none_or(|id| id != &role.output) {
                        return Err(de::Error::custom("active output mismatch"));
                    }
                    active_index += 1;
                }
            }
            if active_index != active.len() || active_index < 3 {
                return Err(de::Error::custom("too few active offset outputs"));
            }
            Ok(())
        }
    }
    struct OffsetsVisitor<'a, 'b>(&'a mut OffsetState<'b>);
    impl<'de> Visitor<'de> for OffsetsVisitor<'_, '_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("sketch.offsets array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            while seq.next_element_seed(OffsetItemSeed(&mut *self.0))?.is_some() {}
            Ok(())
        }
    }
    let mut state = OffsetState { total_roles, sketch_roles: 0, groups: BTreeSet::new(), outputs: BTreeSet::new(), point_owners: BTreeMap::new() };
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(OffsetsVisitor(&mut state)).and_then(|()| de.end()).map_err(|_| invalid_offset_ref())?;
    if state.groups.iter().any(|group| state.outputs.contains(group) || state.point_owners.contains_key(group))
        || state.outputs.iter().any(|output| state.point_owners.contains_key(output))
    {
        return Err(invalid_offset_ref());
    }
    Ok(())
}

/// Returns `true` iff `s` is a JSON array with at most `max` elements, without allocating a `Vec`.
fn is_bounded_array(s: &str, max: usize) -> bool {
    struct BoundSeq(usize);
    impl<'de> Visitor<'de> for BoundSeq {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("bounded JSON array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            let mut count = 0usize;
            while seq.next_element::<IgnoredAny>()?.is_some() {
                count += 1;
                if count > self.0 {
                    return Err(de::Error::custom("array exceeds bound"));
                }
            }
            Ok(())
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_seq(BoundSeq(max)).and_then(|()| de.end()).is_ok()
}

thread_local! {
    static STREAMING_FEATURES: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` with streaming, bounded feature deserialization enabled for [`crate::Document::features`].
pub(super) fn with_streaming_features<T>(f: impl FnOnce() -> T) -> T {
    struct Guard(bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            STREAMING_FEATURES.with(|flag| flag.set(self.0));
        }
    }
    let prev = STREAMING_FEATURES.with(|flag| flag.replace(true));
    let _guard = Guard(prev);
    f()
}

fn peek_feature_type(s: &str) -> Option<String> {
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Option<String>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("feature object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Option<String>, A::Error> {
            let mut kind = None;
            while let Some(key) = map.next_key::<BorrowedKey<'de>>()? {
                if key.0.as_ref() == "type" {
                    kind = map.next_value_seed(OptStrSeed)?;
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(kind)
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    de.deserialize_map(V).and_then(|k| de.end().map(|()| k)).ok().flatten()
}

/// Serialize `Document.features`, each as [`crate::Feature::as_saved`] has it.
pub(crate) fn serialize_features<S: serde::Serializer>(features: &[crate::Feature], serializer: S) -> std::result::Result<S::Ok, S::Error> {
    serializer.collect_seq(features.iter().map(crate::Feature::as_saved))
}

/// The mark [`crate::Feature::as_saved`] saved holds only while the step has the bodies it lists: with
/// others, they are the user's choice.
fn settle_added_by_open(f: &mut crate::Feature) {
    if let Some(marked) = f.added_by_open.take()
        && let crate::FeatureKind::Remove { bodies, body_features } = &f.kind
        && *bodies == marked
        && body_features.is_empty()
    {
        f.added_by_open = Some(Vec::new());
    }
}

/// Deserialize `Document.features` without unbounded `#[serde(flatten)]` / `Content` buffering on
/// the current-version streaming path. Large feature variants (`sketch`, `import`, `mesh_import`)
/// decode directly into typed wire structs; all other variants decode under [`from_str_bounded_typed`].
pub(crate) fn deserialize_features<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Vec<crate::Feature>, D::Error> {
    if !STREAMING_FEATURES.with(Cell::get) {
        let mut features: Vec<crate::Feature> = serde::Deserialize::deserialize(deserializer)?;
        features.iter_mut().for_each(settle_added_by_open);
        return Ok(features);
    }

    #[derive(serde::Deserialize)]
    struct SketchWire {
        id: u64,
        name: String,
        #[serde(default)]
        suppressed: bool,
        #[serde(default)]
        body_names: Vec<String>,
        #[serde(default)]
        requested_body_names: Vec<String>,
        #[serde(default)]
        param_names: Vec<String>,
        #[serde(default)]
        component: u64,
        #[serde(default)]
        started_component: u64,
        #[serde(default)]
        edge_refs: Vec<crate::EdgeRef>,
        #[serde(default)]
        edge_names: Vec<String>,
        #[serde(default)]
        face_names: Vec<String>,
        #[serde(default)]
        plain_face_names: bool,
        #[serde(default)]
        piece_face_names: bool,
        #[serde(default)]
        old_cap_names: Vec<String>,
        #[serde(default)]
        require_sheet_faces: bool,
        #[serde(default)]
        exact_box_pick: bool,
        #[serde(default)]
        participants: Vec<String>,
        #[serde(default)]
        participant_features: Vec<crate::FeatureId>,
        #[serde(default)]
        shell_piece_order: bool,
        #[serde(default)]
        kernel_piece_order: bool,
        #[serde(default)]
        least_face_piece_order: bool,
        #[serde(default)]
        guessed_side_names: bool,
        #[serde(default)]
        numbered_piece_order: bool,
        #[serde(default)]
        section_face_order: bool,
        #[serde(default)]
        section_whole_sides: bool,
        #[serde(default)]
        pattern_names_in_order: bool,
        #[serde(default)]
        made_component: Option<u64>,
        #[serde(default)]
        link_faces: std::sync::Arc<Vec<Vec<String>>>,
        #[serde(default)]
        link_threads: Vec<Vec<crate::ThreadInfo>>,
        #[serde(default)]
        touching: crate::document::Touching,
        #[serde(default)]
        profile_frame: Option<crate::Mat>,
        plane: crate::PlaneRef,
        sketch: solidcraft_sketch::Sketch,
    }
    impl From<SketchWire> for crate::Feature {
        fn from(w: SketchWire) -> Self {
            Self {
                id: w.id,
                name: w.name,
                suppressed: w.suppressed,
                body_names: w.body_names,
                requested_body_names: w.requested_body_names,
                param_names: w.param_names,
                component: w.component,
                started_component: w.started_component,
                edge_refs: w.edge_refs,
                edge_names: w.edge_names,
                face_names: w.face_names,
                plain_face_names: w.plain_face_names,
                piece_face_names: w.piece_face_names,
                sheet_by_order: false,
                old_cap_names: w.old_cap_names,
                require_sheet_faces: w.require_sheet_faces,
                exact_box_pick: w.exact_box_pick,
                participants: w.participants,
                participant_features: w.participant_features,
                shell_piece_order: w.shell_piece_order,
                kernel_piece_order: w.kernel_piece_order,
                least_face_piece_order: w.least_face_piece_order,
                guessed_side_names: w.guessed_side_names,
                numbered_piece_order: w.numbered_piece_order,
                name_kept_by: None,
                section_face_order: w.section_face_order,
                section_whole_sides: w.section_whole_sides,
                continuous_pipe_seat: false,
                plate_face_history: false,
                network_face_history: false,
                sheet_walls: Vec::new(),
                closed_surface_models: false,
                complex_unit_factors: false,
                pattern_names_in_order: w.pattern_names_in_order,
                pattern_names_by_place: false,
                copy_places: Vec::new(),
                inactive_pattern_pieces: None,
                made_component: w.made_component,
                link_faces: w.link_faces,
                link_threads: w.link_threads,
                touching: w.touching,
                keep_removed: false,
                kept_names: Vec::new(),
                requested_kept_names: Vec::new(),
                split_names: Vec::new(),
                profile_frame: w.profile_frame,
                added_by_open: None,
                kind: crate::FeatureKind::Sketch { plane: w.plane, sketch: w.sketch },
            }
        }
    }

    #[derive(serde::Deserialize)]
    struct ImportWire {
        id: u64,
        name: String,
        #[serde(default)]
        suppressed: bool,
        #[serde(default)]
        body_names: Vec<String>,
        #[serde(default)]
        requested_body_names: Vec<String>,
        #[serde(default)]
        param_names: Vec<String>,
        #[serde(default)]
        component: u64,
        #[serde(default)]
        started_component: u64,
        #[serde(default)]
        edge_refs: Vec<crate::EdgeRef>,
        #[serde(default)]
        edge_names: Vec<String>,
        #[serde(default)]
        face_names: Vec<String>,
        #[serde(default)]
        plain_face_names: bool,
        #[serde(default)]
        piece_face_names: bool,
        #[serde(default)]
        old_cap_names: Vec<String>,
        #[serde(default)]
        require_sheet_faces: bool,
        #[serde(default)]
        exact_box_pick: bool,
        #[serde(default)]
        participants: Vec<String>,
        #[serde(default)]
        participant_features: Vec<crate::FeatureId>,
        #[serde(default)]
        shell_piece_order: bool,
        #[serde(default)]
        kernel_piece_order: bool,
        #[serde(default)]
        least_face_piece_order: bool,
        #[serde(default)]
        guessed_side_names: bool,
        #[serde(default)]
        numbered_piece_order: bool,
        #[serde(default)]
        section_face_order: bool,
        #[serde(default)]
        closed_surface_models: bool,
        #[serde(default)]
        complex_unit_factors: bool,
        #[serde(default)]
        section_whole_sides: bool,
        #[serde(default)]
        pattern_names_in_order: bool,
        #[serde(default)]
        made_component: Option<u64>,
        #[serde(default)]
        link_faces: std::sync::Arc<Vec<Vec<String>>>,
        #[serde(default)]
        link_threads: Vec<Vec<crate::ThreadInfo>>,
        #[serde(default)]
        touching: crate::document::Touching,
        #[serde(default)]
        profile_frame: Option<crate::Mat>,
        file: String,
        step: std::sync::Arc<str>,
        #[serde(default)]
        components: Vec<solidcraft_kernel::StepNode>,
        #[serde(default)]
        skip: Vec<u64>,
        #[serde(default)]
        records: Option<crate::SharedRecords>,
        #[serde(default)]
        body_index: Option<usize>,
    }
    impl From<ImportWire> for crate::Feature {
        fn from(w: ImportWire) -> Self {
            Self {
                id: w.id,
                name: w.name,
                suppressed: w.suppressed,
                body_names: w.body_names,
                requested_body_names: w.requested_body_names,
                param_names: w.param_names,
                component: w.component,
                started_component: w.started_component,
                edge_refs: w.edge_refs,
                edge_names: w.edge_names,
                face_names: w.face_names,
                plain_face_names: w.plain_face_names,
                piece_face_names: w.piece_face_names,
                sheet_by_order: false,
                old_cap_names: w.old_cap_names,
                require_sheet_faces: w.require_sheet_faces,
                exact_box_pick: w.exact_box_pick,
                participants: w.participants,
                participant_features: w.participant_features,
                shell_piece_order: w.shell_piece_order,
                kernel_piece_order: w.kernel_piece_order,
                least_face_piece_order: w.least_face_piece_order,
                guessed_side_names: w.guessed_side_names,
                numbered_piece_order: w.numbered_piece_order,
                name_kept_by: None,
                section_face_order: w.section_face_order,
                section_whole_sides: w.section_whole_sides,
                continuous_pipe_seat: false,
                plate_face_history: false,
                network_face_history: false,
                sheet_walls: Vec::new(),
                closed_surface_models: w.closed_surface_models,
                complex_unit_factors: w.complex_unit_factors,
                pattern_names_in_order: w.pattern_names_in_order,
                pattern_names_by_place: false,
                copy_places: Vec::new(),
                inactive_pattern_pieces: None,
                made_component: w.made_component,
                link_faces: w.link_faces,
                link_threads: w.link_threads,
                touching: w.touching,
                keep_removed: false,
                kept_names: Vec::new(),
                requested_kept_names: Vec::new(),
                split_names: Vec::new(),
                profile_frame: w.profile_frame,
                added_by_open: None,
                kind: crate::FeatureKind::Import {
                    file: w.file,
                    step: w.step,
                    components: w.components,
                    skip: w.skip,
                    records: w.records,
                    body_index: w.body_index,
                },
            }
        }
    }

    #[derive(serde::Deserialize)]
    struct MeshImportWire {
        id: u64,
        name: String,
        #[serde(default)]
        suppressed: bool,
        #[serde(default)]
        body_names: Vec<String>,
        #[serde(default)]
        requested_body_names: Vec<String>,
        #[serde(default)]
        param_names: Vec<String>,
        #[serde(default)]
        component: u64,
        #[serde(default)]
        started_component: u64,
        #[serde(default)]
        edge_refs: Vec<crate::EdgeRef>,
        #[serde(default)]
        edge_names: Vec<String>,
        #[serde(default)]
        face_names: Vec<String>,
        #[serde(default)]
        plain_face_names: bool,
        #[serde(default)]
        piece_face_names: bool,
        #[serde(default)]
        old_cap_names: Vec<String>,
        #[serde(default)]
        require_sheet_faces: bool,
        #[serde(default)]
        exact_box_pick: bool,
        #[serde(default)]
        participants: Vec<String>,
        #[serde(default)]
        participant_features: Vec<crate::FeatureId>,
        #[serde(default)]
        shell_piece_order: bool,
        #[serde(default)]
        kernel_piece_order: bool,
        #[serde(default)]
        least_face_piece_order: bool,
        #[serde(default)]
        guessed_side_names: bool,
        #[serde(default)]
        numbered_piece_order: bool,
        #[serde(default)]
        section_face_order: bool,
        #[serde(default)]
        section_whole_sides: bool,
        #[serde(default)]
        pattern_names_in_order: bool,
        #[serde(default)]
        made_component: Option<u64>,
        #[serde(default)]
        link_faces: std::sync::Arc<Vec<Vec<String>>>,
        #[serde(default)]
        link_threads: Vec<Vec<crate::ThreadInfo>>,
        #[serde(default)]
        touching: crate::document::Touching,
        #[serde(default)]
        profile_frame: Option<crate::Mat>,
        file: String,
        meshes: Vec<crate::MeshData>,
    }
    impl From<MeshImportWire> for crate::Feature {
        fn from(w: MeshImportWire) -> Self {
            Self {
                id: w.id,
                name: w.name,
                suppressed: w.suppressed,
                body_names: w.body_names,
                requested_body_names: w.requested_body_names,
                param_names: w.param_names,
                component: w.component,
                started_component: w.started_component,
                edge_refs: w.edge_refs,
                edge_names: w.edge_names,
                face_names: w.face_names,
                plain_face_names: w.plain_face_names,
                piece_face_names: w.piece_face_names,
                sheet_by_order: false,
                old_cap_names: w.old_cap_names,
                require_sheet_faces: w.require_sheet_faces,
                exact_box_pick: w.exact_box_pick,
                participants: w.participants,
                participant_features: w.participant_features,
                shell_piece_order: w.shell_piece_order,
                kernel_piece_order: w.kernel_piece_order,
                least_face_piece_order: w.least_face_piece_order,
                guessed_side_names: w.guessed_side_names,
                numbered_piece_order: w.numbered_piece_order,
                name_kept_by: None,
                section_face_order: w.section_face_order,
                section_whole_sides: w.section_whole_sides,
                continuous_pipe_seat: false,
                plate_face_history: false,
                network_face_history: false,
                sheet_walls: Vec::new(),
                closed_surface_models: false,
                complex_unit_factors: false,
                pattern_names_in_order: w.pattern_names_in_order,
                pattern_names_by_place: false,
                copy_places: Vec::new(),
                inactive_pattern_pieces: None,
                made_component: w.made_component,
                link_faces: w.link_faces,
                link_threads: w.link_threads,
                touching: w.touching,
                keep_removed: false,
                kept_names: Vec::new(),
                requested_kept_names: Vec::new(),
                split_names: Vec::new(),
                profile_frame: w.profile_frame,
                added_by_open: None,
                kind: crate::FeatureKind::MeshImport { file: w.file, meshes: w.meshes },
            }
        }
    }

    struct FeaturesVecVisitor;
    impl<'de> Visitor<'de> for FeaturesVecVisitor {
        type Value = Vec<crate::Feature>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a sequence of features")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<crate::Feature>, A::Error> {
            let mut features = Vec::new();
            while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                let mut feature = match peek_feature_type(raw.get()).as_deref() {
                    Some("sketch") => from_str_bounded_typed::<SketchWire>(raw.get(), MAX_VALUE_MEMORY_BYTES)
                        .map(crate::Feature::from)
                        .map_err(de::Error::custom)?,
                    Some("import") => from_str_bounded_typed::<ImportWire>(raw.get(), MAX_VALUE_MEMORY_BYTES)
                        .map(crate::Feature::from)
                        .map_err(de::Error::custom)?,
                    Some("mesh_import") => from_str_bounded_typed::<MeshImportWire>(raw.get(), MAX_VALUE_MEMORY_BYTES)
                        .map(crate::Feature::from)
                        .map_err(de::Error::custom)?,
                    _ => from_str_bounded_typed::<crate::Feature>(raw.get(), MAX_VALUE_MEMORY_BYTES).map_err(de::Error::custom)?,
                };
                settle_added_by_open(&mut feature);
                features.push(feature);
            }
            Ok(features)
        }
    }
    deserializer.deserialize_seq(FeaturesVecVisitor)
}
