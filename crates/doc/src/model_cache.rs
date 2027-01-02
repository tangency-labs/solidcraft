//! A model as a design file keeps it: every feature's result and the state after it, so a design
//! opens without evaluating its timeline again (docs/design-container.md, "Model cache").
//!
//! The records are JSON; the kernel bodies they hold are a separate list ([`SavedModel::bodies`]),
//! which the file stores in SolidCraft's exact native B-rep encoding. A body that several states
//! hold (one that later features pass through unchanged) is recorded once, as are its face names
//! and the solved sketches the states share. Face names are kept as worked out, not as the
//! history they were worked out from: a model taken from a file names every face as the model
//! that was saved did. A file without room for every state keeps fewer
//! ([`SavedModel::thinned`]); opening evaluates the features whose state it left out again.

use super::*;
use crate::history_names::{FaceInfo, Names};
use serde_json::{Value as Json, json};
use std::collections::HashMap;

/// A model's results and states as records, and the kernel bodies they refer to by index.
pub struct SavedModel {
    pub records: Json,
    pub bodies: Vec<Body>,
}

/// Records refer to these at most.
const MAX_ITEMS: usize = 1_000_000;
/// Bodies, sketches, surface sheets, sketch keys, named face points and pattern slots all states
/// hold together, at most (a state is a list of clones).
const MAX_HELD: usize = 50_000_000;
/// Longest text a record holds (bytes). A feature's warning can quote every generated name of
/// the edges it picked: 122,701 characters in one design, whose saved model was refused, so it
/// evaluated again on every open (#8541).
const MAX_TEXT: usize = 1 << 24;

/// What a feature did that its timeline row says, beside warnings and errors, as a saved model keeps
/// it (#44107): how a join left bodies apart, how far a hole's start moved, and the pieces of a cut.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct FeatureNotes {
    #[serde(skip_serializing_if = "Option::is_none")]
    kept_separate: Option<KeptSeparate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hole_start_moved: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cut_split: Option<CutSplit>,
}

/// Whether two tap markings are the same to the bit: then they write the same record. (`==` takes
/// 0.0 and -0.0 for the same number, whose records differ.) Every field is named, so a new one
/// cannot be left out.
fn same_marking(a: &ThreadInfo, b: &ThreadInfo) -> bool {
    let numbers = |t: &ThreadInfo| {
        let ThreadInfo {
            feature: _,
            body: _,
            designation: _,
            major_diameter,
            radius,
            pitch,
            internal: _,
            axis_point,
            axis,
            start,
            end,
            series: _,
            class: _,
            hand: _,
            starts: _,
        } = t;
        [*major_diameter, *radius, *pitch, axis_point.x, axis_point.y, axis_point.z, axis.x, axis.y, axis.z, *start, *end]
    };
    a.feature == b.feature
        && a.body == b.body
        && a.designation == b.designation
        && a.internal == b.internal
        && a.series == b.series
        && a.class == b.class
        && a.hand == b.hand
        && a.starts == b.starts
        && numbers(a).iter().zip(numbers(b).iter()).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// Walks a `Serialize` value without formatting text, recording the ordinal positions of every
/// `-0.0` float (`to_bits() == (-0.0).to_bits()`). Combined with `PartialEq`, two values with
/// `a == b` and identical negative-zero positions are identical to the bit (`==` rejects `NaN`
/// and distinguishes every other float value).
#[derive(Default)]
struct NegZeroPositions {
    seen: usize,
    neg_zeros: Vec<usize>,
}

#[derive(Debug)]
struct NegZeroErr;

impl std::fmt::Display for NegZeroErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("serialize")
    }
}

impl std::error::Error for NegZeroErr {}

impl serde::ser::Error for NegZeroErr {
    fn custom<T: std::fmt::Display>(_msg: T) -> Self {
        Self
    }
}

impl serde::Serializer for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, _v: bool) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_i8(self, _v: i8) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_i16(self, _v: i16) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_i32(self, _v: i32) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_i64(self, _v: i64) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_i128(self, _v: i128) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_u8(self, _v: u8) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_u16(self, _v: u16) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_u32(self, _v: u32) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_u64(self, _v: u64) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_u128(self, _v: u128) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_f32(self, v: f32) -> std::result::Result<(), NegZeroErr> {
        if v.to_bits() == (-0.0_f32).to_bits() {
            self.neg_zeros.push(self.seen);
        }
        self.seen += 1;
        Ok(())
    }
    fn serialize_f64(self, v: f64) -> std::result::Result<(), NegZeroErr> {
        if v.to_bits() == (-0.0_f64).to_bits() {
            self.neg_zeros.push(self.seen);
        }
        self.seen += 1;
        Ok(())
    }
    fn serialize_char(self, _v: char) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_str(self, _v: &str) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_bytes(self, _v: &[u8]) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_none(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_some<T: ?Sized + serde::Serialize>(self, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_unit_variant(self, _name: &'static str, _variant_index: u32, _variant: &'static str) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
    fn serialize_newtype_struct<T: ?Sized + serde::Serialize>(self, _name: &'static str, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + serde::Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        value: &T,
    ) -> std::result::Result<(), NegZeroErr> {
        value.serialize(self)
    }
    fn serialize_seq(self, _len: Option<usize>) -> std::result::Result<Self::SerializeSeq, NegZeroErr> {
        Ok(self)
    }
    fn serialize_tuple(self, _len: usize) -> std::result::Result<Self::SerializeTuple, NegZeroErr> {
        Ok(self)
    }
    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> std::result::Result<Self::SerializeTupleStruct, NegZeroErr> {
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> std::result::Result<Self::SerializeTupleVariant, NegZeroErr> {
        Ok(self)
    }
    fn serialize_map(self, _len: Option<usize>) -> std::result::Result<Self::SerializeMap, NegZeroErr> {
        Ok(self)
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> std::result::Result<Self::SerializeStruct, NegZeroErr> {
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> std::result::Result<Self::SerializeStructVariant, NegZeroErr> {
        Ok(self)
    }
}

impl serde::ser::SerializeSeq for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    fn serialize_element<T: ?Sized + serde::Serialize>(&mut self, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(&mut **self)
    }
    fn end(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
}

impl serde::ser::SerializeTuple for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    fn serialize_element<T: ?Sized + serde::Serialize>(&mut self, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(&mut **self)
    }
    fn end(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
}

impl serde::ser::SerializeTupleStruct for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    fn serialize_field<T: ?Sized + serde::Serialize>(&mut self, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(&mut **self)
    }
    fn end(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
}

impl serde::ser::SerializeTupleVariant for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    fn serialize_field<T: ?Sized + serde::Serialize>(&mut self, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(&mut **self)
    }
    fn end(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
}

impl serde::ser::SerializeMap for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    fn serialize_key<T: ?Sized + serde::Serialize>(&mut self, key: &T) -> std::result::Result<(), NegZeroErr> {
        key.serialize(&mut **self)
    }
    fn serialize_value<T: ?Sized + serde::Serialize>(&mut self, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(&mut **self)
    }
    fn end(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
}

impl serde::ser::SerializeStruct for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    fn serialize_field<T: ?Sized + serde::Serialize>(&mut self, _key: &'static str, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(&mut **self)
    }
    fn end(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
}

impl serde::ser::SerializeStructVariant for &mut NegZeroPositions {
    type Ok = ();
    type Error = NegZeroErr;
    fn serialize_field<T: ?Sized + serde::Serialize>(&mut self, _key: &'static str, value: &T) -> std::result::Result<(), NegZeroErr> {
        value.serialize(&mut **self)
    }
    fn end(self) -> std::result::Result<(), NegZeroErr> {
        Ok(())
    }
}

fn neg_zero_positions<T: serde::Serialize>(value: &T) -> Option<Vec<usize>> {
    let mut visitor = NegZeroPositions::default();
    value.serialize(&mut visitor).ok()?;
    Some(visitor.neg_zeros)
}

/// A JSON object of these values, moved in. `json!` copies the values it is given: a large
/// model's records were held twice while they were put together (#37011).
fn moved<const N: usize>(fields: [(&str, Json); N]) -> Json {
    Json::Object(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// Counts the text written to it and stops the writer once there is more than `left` bytes.
struct UpTo {
    left: usize,
}

impl std::io::Write for UpTo {
    fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
        self.left = self.left.checked_sub(text.len()).ok_or_else(|| std::io::Error::other("past the limit"))?;
        Ok(text.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What `record` takes in a list of records: its text and the comma after it. Counted, not
/// written out: a large design's records would each be held again as text (#37289).
/// `usize::MAX` for one that cannot be written.
fn record_len(record: &Json) -> usize {
    let mut text = UpTo { left: usize::MAX };
    serde_json::to_writer(&mut text, record).map_or(usize::MAX, |()| (usize::MAX - text.left).saturating_add(1))
}

fn hex(v: u64) -> String {
    format!("{v:016x}")
}

fn unhex(v: &Json) -> Result<u64> {
    v.as_str().and_then(|s| u64::from_str_radix(s, 16).ok()).ok_or_else(|| bad("saved model: key"))
}

/// A sketch-key set's list `key` (`set` or `drop`).
fn keys_list<'a>(set: &'a Json, key: &str) -> Result<&'a Vec<Json>> {
    set.get(key).and_then(Json::as_array).filter(|l| l.len() <= MAX_ITEMS).ok_or_else(|| bad("saved model: sketch keys"))
}

fn bad(what: &str) -> DocError {
    DocError::Invalid(what.into())
}

/// A design holding a face or edge name saved before format 14 (marked
/// [`crate::naming::LEGACY_MARK`]): it saves without a model.
fn has_legacy_names(doc: &Document) -> bool {
    let marked = |name: &String| crate::naming::legacy_name(name).is_some();
    // A nested pick stores its name under `name`. Only unpack a feature when such a field
    // could be marked. The format migration identifies actual picks by their type and point.
    let name_prefix = format!("\"name\":\"{}", crate::naming::LEGACY_MARK);
    doc.features.iter().any(|f| {
        if f.face_names.iter().any(marked)
            || matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. }) && f.edge_names.iter().any(marked)
        {
            return true;
        }
        // A feature can reuse a joint origin picked on a face before format 14.
        let marked_origin = |origin: &crate::joints::JointOrigin| origin.snap.face_names().into_iter().any(marked);
        match &f.kind {
            FeatureKind::Combine { placement, .. } if placement.iter().any(|c| marked_origin(&c.target) || marked_origin(&c.tool)) => return true,
            FeatureKind::Align { from_frame, to_frame, .. }
                if [from_frame, to_frame]
                    .into_iter()
                    .flatten()
                    .any(|frame| matches!(frame, crate::AlignFrame::Origin { origin } if marked_origin(origin))) =>
            {
                return true;
            }
            _ => {}
        }
        let encoded = match &f.kind {
            FeatureKind::Import { .. } => return false,
            FeatureKind::Sketch { plane, sketch } => {
                if sketch.links.iter().any(|link| link.face_name.iter().chain(&link.edge_name).chain(&link.curve_edges).any(marked))
                    || sketch.wire_constraints.iter().filter_map(|c| c.kind.model_plane()?.face_name.as_ref()).any(marked)
                {
                    return true;
                }
                // The sketch plane can contain picks. Text and its outline cannot.
                serde_json::to_string(plane)
            }
            kind => serde_json::to_string(kind),
        };
        let Ok(encoded) = encoded else { return true };
        if !encoded.contains(&name_prefix) {
            return false;
        }
        let Ok(mut value) = crate::json_budget::from_str_bounded(&encoded, crate::json_budget::MAX_VALUE_MEMORY_BYTES) else { return true };
        let mut found = false;
        crate::format::visit_picked_names(&mut value, &mut |name| {
            found |= name.as_str().and_then(crate::naming::legacy_name).is_some();
        });
        found
    })
}

/// What tells two model bodies apart in a record: a body a feature passes through unchanged is a
/// clone sharing its mesh cell and names, so this finds it without writing its record again.
#[derive(PartialEq, Eq, Hash)]
struct BodyKey {
    mesh: usize,
    names: usize,
    imported: usize,
    repair_issue: usize,
    key: u64,
    feature: u64,
    component: u64,
    transferred: bool,
    kept_removed: bool,
    envelope: bool,
    sheet: bool,
    sketch_frames: usize,
    frame_member_line: Option<Arc<str>>,
    rim_anchor: Option<Arc<crate::naming::RimAnchor>>,
    name: String,
    source_name: Option<String>,
    source_transform: [u64; 16],
    support_frame: Option<[[u64; 4]; 4]>,
    origin: Option<crate::BodyOrigin>,
    split_from: Option<String>,
    separated_from: Option<(String, u64)>,
    copied_from: Option<(String, u64)>,
}

impl BodyKey {
    /// Deduplicate states only when their geometry, names and member provenance agree.
    fn of(b: &ModelBody) -> Self {
        let mut source_transform = [0; 16];
        for (bits, v) in source_transform.iter_mut().zip(b.source_transform.iter().flatten()) {
            *bits = v.to_bits();
        }
        BodyKey {
            mesh: Arc::as_ptr(&b.mesh) as usize,
            names: b.names.id(),
            imported: b.imported.as_ref().map_or(0, |l| Arc::as_ptr(l) as usize),
            repair_issue: b.repair_issue.as_ref().map_or(0, |i| Arc::as_ptr(i) as usize),
            key: b.key,
            feature: b.feature,
            component: b.component,
            transferred: b.transferred,
            kept_removed: b.kept_removed,
            envelope: b.envelope,
            sheet: b.sheet,
            sketch_frames: b.sketch_frames.as_ref().map_or(0, |f| Arc::as_ptr(f) as usize),
            frame_member_line: b.frame_member_line.clone(),
            rim_anchor: b.rim_anchor.clone(),
            name: b.name.clone(),
            source_name: b.source_name.clone(),
            source_transform,
            support_frame: b.support_frame.as_deref().map(|m| m.map(|col| col.map(f64::to_bits))),
            origin: b.origin,
            split_from: b.split_from.clone(),
            separated_from: b.separated_from.clone(),
            copied_from: b.copied_from.clone(),
        }
    }
}

/// The place of a sheet's record in `list`, written the first time a state holds it. Keyed by the
/// sheet written as text, straight from the sheet: every state asks for each of its sheets, and
/// building the record (a JSON tree) each time only to find it written already took most of a
/// sheet-metal design's save (906 states, 300 sheets: 0.8 s). Two sheets are the same text exactly
/// when they are the same record.
fn shared<T: serde::Serialize>(list: &mut Vec<Json>, index: &mut HashMap<String, usize>, sheet: &T) -> Option<usize> {
    let key = serde_json::to_string(sheet).ok()?;
    if let Some(i) = index.get(&key) {
        return Some(*i);
    }
    list.push(serde_json::to_value(sheet).ok()?);
    index.insert(key, list.len() - 1);
    Some(list.len() - 1)
}

/// Indices as runs of consecutive ones (`[first, count]`): a state lists mostly the bodies of the
/// state before it, in order.
fn runs(indices: &[usize]) -> Vec<[usize; 2]> {
    let mut out: Vec<[usize; 2]> = Vec::new();
    for &i in indices {
        match out.last_mut() {
            Some([first, count]) if *first + *count == i => *count += 1,
            _ => out.push([i, 1]),
        }
    }
    out
}

struct CachedSurfaceSheet {
    index: usize,
    neg_zeros: Option<Vec<usize>>,
}

#[derive(Default)]
struct Writer {
    bodies: Vec<Body>,
    model_bodies: Vec<Json>,
    model_body_index: HashMap<BodyKey, usize>,
    names: Vec<Json>,
    names_index: HashMap<usize, usize>,
    sketches: Vec<Json>,
    sketch_index: HashMap<usize, usize>,
    /// Sheets made from surfaces by their record: most features leave the sheets as they were, so
    /// the states share them (writing them with every state made a sheet-metal design's model too
    /// large to keep).
    surface_sheets: Vec<Json>,
    surface_sheet_index: HashMap<String, usize>,
    /// The state written last and the places of its surface sheets (with cached `-0.0` float
    /// positions once compared): a state mostly keeps the sheets of the one before it, which are
    /// found again without writing them as text.
    last_surface_sheets: Option<(Arc<ModelState>, Vec<CachedSurfaceSheet>)>,
    /// Tap markings (cosmetic threads) by their record, as the sheets: every state lists the
    /// markings of all the features before it, so writing them with each state grew with the
    /// square of the features (400 marked cylinders: 34 of a 37 MB manifest, past its limit).
    threads: Vec<Json>,
    thread_index: HashMap<String, usize>,
    /// The state written last and the places of its markings: a state mostly keeps the markings
    /// of the one before it, which are found again without writing them as text.
    last_threads: Option<(Arc<ModelState>, Vec<usize>)>,
    states: Vec<Json>,
    state_index: HashMap<usize, usize>,
    /// Each kernel body's place in `bodies`, by its solid (`Body::solid_id`: no record is read).
    body_index: HashMap<usize, usize>,
    /// The rounds that made bodies (`Body::rounds`): the body, the body they were made on (both
    /// places in `bodies`), and the edges they rounded there with their radii.
    rounds: Vec<Json>,
    /// The states' sketch keys, each distinct map once, written as the changes from the set
    /// written before it: every state used to repeat the whole map (one entry per solved sketch),
    /// 85 % of a 5,484-feature design's records, which then did not fit the cache's manifest.
    sketch_key_sets: Vec<Json>,
    sketch_key_index: HashMap<BTreeMap<u64, u64>, usize>,
    last_sketch_keys: Option<(BTreeMap<u64, u64>, usize)>,
    /// Face points as resolved before each feature ran, each distinct value once. A state's
    /// map includes earlier features too; writing those points per state grows quadratically.
    named_faces: Vec<Json>,
    named_face_index: HashMap<(u64, Vec<[u64; 3]>), usize>,
    /// The bodies a feature made or changed, each distinct value once. A state's map includes
    /// earlier features too; writing it with every state grew with the square of the features
    /// (88 % of a 5,484-feature design's records, past the manifest's limit, #43320).
    feature_bodies: Vec<Json>,
    feature_body_index: HashMap<u64, HashMap<Arc<[String]>, usize>>,
    /// What features say on their rows ([`FeatureNotes`]), each distinct value of a feature once: a
    /// state holds those of every feature before it too.
    feature_notes: Vec<Json>,
    feature_note_index: HashMap<u64, Vec<(FeatureNotes, usize)>>,
    /// Whether a feature Mirror or Pattern reads an in-place Move's record: only then do the
    /// states keep `moved`, which grows with the Moves times the states after them (#32379).
    keep_moved: bool,
}

impl Writer {
    fn named_faces(&mut self, faces: &BTreeMap<u64, Vec<Vec3>>) -> Vec<[usize; 2]> {
        let mut indices = Vec::with_capacity(faces.len());
        for (&feature, points) in faces {
            // Signed zero writes differently, so share only points that are identical to the bit.
            let key = (feature, points.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect());
            let at = match self.named_face_index.get(&key) {
                Some(at) => *at,
                None => {
                    let at = self.named_faces.len();
                    self.named_faces.push(json!([feature, points]));
                    self.named_face_index.insert(key, at);
                    at
                }
            };
            indices.push(at);
        }
        // A map has no order. Reordering features can put their ids in reverse timeline order;
        // sorting by table position keeps the growing set as runs even in that case.
        indices.sort_unstable();
        runs(&indices)
    }

    /// The places of `st`'s `feature_bodies` entries among the written ones. An entry that
    /// `b.feature == fid` already implies is left out: only modifying features (Combine, Shell,
    /// Fillet, Move) and features whose bodies were consumed later need one.
    fn feature_bodies(&mut self, st: &ModelState) -> Vec<[usize; 2]> {
        let mut made: HashMap<u64, Vec<&str>> = HashMap::new();
        for b in st.bodies.iter().filter(|b| !b.envelope) {
            made.entry(b.feature).or_default().push(&b.name);
        }
        let mut indices = Vec::new();
        for (&feature, names) in st.feature_bodies.iter() {
            if names.iter().map(String::as_str).eq(made.get(&feature).into_iter().flatten().copied()) {
                continue;
            }
            let written = self.feature_body_index.entry(feature).or_default();
            let at = match written.get(names) {
                Some(at) => *at,
                None => {
                    let at = self.feature_bodies.len();
                    self.feature_bodies.push(json!([feature, names]));
                    written.insert(names.clone(), at);
                    at
                }
            };
            indices.push(at);
        }
        // As the face points: sorted by place, so the growing set stays a few runs.
        indices.sort_unstable();
        runs(&indices)
    }

    /// The places of what `st`'s features say among the written ones, as `feature_bodies`' are.
    fn feature_notes(&mut self, st: &ModelState) -> Option<Vec<[usize; 2]>> {
        let mut said: BTreeMap<u64, FeatureNotes> = BTreeMap::new();
        for (&feature, kept) in &st.kept_separate {
            said.entry(feature).or_default().kept_separate = Some(*kept);
        }
        for (&feature, moved) in &st.hole_start_moved {
            said.entry(feature).or_default().hole_start_moved = Some(*moved);
        }
        for (&feature, split) in &st.cut_splits {
            said.entry(feature).or_default().cut_split = Some(split.clone());
        }
        let mut indices = Vec::with_capacity(said.len());
        for (feature, notes) in said {
            let written = self.feature_note_index.entry(feature).or_default();
            let at = match written.iter().find(|(known, _)| *known == notes) {
                Some((_, at)) => *at,
                None => {
                    let at = self.feature_notes.len();
                    self.feature_notes.push(json!([feature, serde_json::to_value(&notes).ok()?]));
                    written.push((notes, at));
                    at
                }
            };
            indices.push(at);
        }
        indices.sort_unstable();
        Some(runs(&indices))
    }

    /// The place of `keys` among the sketch-key sets, written the first time a state holds them
    /// (as the changes from the set written last: a later state mostly adds a sketch or two).
    fn sketch_key_set(&mut self, keys: &BTreeMap<u64, u64>) -> usize {
        if let Some(i) = self.sketch_key_index.get(keys) {
            return *i;
        }
        let record = match &self.last_sketch_keys {
            Some((base, at)) => {
                let set: Vec<Json> = keys.iter().filter(|(f, k)| base.get(f) != Some(k)).map(|(f, k)| json!([f, hex(*k)])).collect();
                let drop: Vec<u64> = base.keys().filter(|f| !keys.contains_key(f)).copied().collect();
                json!({"base": at, "set": set, "drop": drop})
            }
            None => json!({"set": keys.iter().map(|(f, k)| json!([f, hex(*k)])).collect::<Vec<_>>(), "drop": []}),
        };
        self.sketch_key_sets.push(record);
        let i = self.sketch_key_sets.len() - 1;
        self.sketch_key_index.insert(keys.clone(), i);
        self.last_sketch_keys = Some((keys.clone(), i));
        i
    }

    fn names(&mut self, b: &ModelBody) -> usize {
        let id = b.names.id();
        if let Some(i) = self.names_index.get(&id) {
            return *i;
        }
        let names = crate::naming::names(b);
        // A face's former names follow (only then, so other records read as before).
        let info: Vec<Json> = names
            .info
            .iter()
            .map(|i| match (&i.former, &i.edge_former) {
                (former, Some(edge_former)) => json!([i.aliases, i.bounds, i.verified, i.synonyms, former, edge_former]),
                (Some(former), None) => json!([i.aliases, i.bounds, i.verified, i.synonyms, former]),
                (None, None) => json!([i.aliases, i.bounds, i.verified, i.synonyms]),
            })
            .collect();
        let mut record = json!({"faces": *names.faces, "info": info});
        // The pieces a split line on a seam parts from a face, by face: beside `info`, whose items
        // earlier versions read only as long as they knew them; they pass over a key they don't know.
        let parted: Vec<(usize, &std::collections::BTreeSet<String>)> =
            names.info.iter().enumerate().filter(|(_, i)| !i.parted.is_empty()).map(|(face, i)| (face, &i.parted)).collect();
        if !parted.is_empty() {
            record["parted"] = json!(parted);
        }
        // The names other bodies lent faces in builds before (`FaceInfo::lent`), by face, beside
        // `info` as well.
        let lent: Vec<(usize, &String)> = names.info.iter().enumerate().filter_map(|(face, i)| Some((face, i.lent.as_ref()?))).collect();
        if !lent.is_empty() {
            record["lent"] = json!(lent);
        }
        // The names faces had before a projected curve was laid out anew, beside `info` as well.
        let earlier: Vec<(usize, &std::collections::BTreeMap<String, bool>)> =
            names.info.iter().enumerate().filter(|(_, i)| !i.earlier.is_empty()).map(|(face, i)| (face, &i.earlier)).collect();
        if !earlier.is_empty() {
            record["earlier"] = json!(earlier);
        }
        self.names.push(record);
        self.names_index.insert(id, self.names.len() - 1);
        self.names.len() - 1
    }

    fn model_body(&mut self, b: &ModelBody) -> Option<usize> {
        let key = BodyKey::of(b);
        if let Some(i) = self.model_body_index.get(&key) {
            return Some(*i);
        }
        let names = self.names(b);
        let mut r = json!({
            "name": b.name, "feature": b.feature, "component": b.component, "key": hex(b.key), "names": names,
        });
        if let Some(depth) = b.names.depth() {
            r["depth"] = json!(depth);
        }
        // Only a body with a side made from several lines has these, so other records read as before.
        let lines = crate::merged_side_names::all_lines_under(b);
        if !lines.is_empty() {
            r["lines_under"] = json!(lines);
        }
        if b.names.chain() != b.names.depth().unwrap_or(1) {
            r["chain"] = json!(b.names.chain());
        }
        if let Some(source) = &b.source_name {
            r["source_name"] = json!(source);
        }
        if *b.source_transform != crate::IDENTITY {
            r["source_transform"] = json!(*b.source_transform);
        }
        if let Some(m) = b.support_frame.as_deref() {
            r["support_frame"] = json!(m);
        }
        if let Some(anchor) = &b.rim_anchor {
            r["rim_anchor"] = json!(anchor.as_ref());
        }
        if let Some(line) = &b.frame_member_line {
            r["frame_member_line"] = json!(line.as_ref());
        }
        if let Some(origin) = &b.origin {
            r["origin"] = json!(origin);
        }
        if b.transferred {
            r["transferred"] = json!(true);
        }
        if b.kept_removed {
            r["kept_removed"] = json!(true);
        }
        // A piece a feature split off a body names that body: a hole callout finds the lump a join
        // left of the hole's own body by it.
        if let Some(from) = &b.separated_from {
            r["separated_from"] = json!(from);
        }
        if let Some(from) = &b.split_from {
            r["split_from"] = json!(from);
        }
        if let Some(from) = &b.copied_from {
            r["copied_from"] = json!(from);
        }
        if let Ok(data) = b.round_member() {
            r["round_member"] = serde_json::to_value(data).ok()?;
        }
        if b.envelope {
            r["envelope"] = json!(true);
        }
        // A surface body whose shells close is no solid until Stitch makes it one (#21969).
        if b.sheet {
            r["sheet"] = json!(true);
        }
        // The frame a sketch on each face is drawn in, where what built the body gives one (a
        // sheet's panel: the flat pattern's, #7990).
        if let Some(frames) = b.sketch_frames.as_deref() {
            r["sketch_frames"] = serde_json::to_value(frames).ok()?;
        }
        // The faces built with Certify Geometry off and not proved: the application's to keep,
        // not the record's ([`kernel::rigor`]).
        let fast = b.body.unchecked_faces();
        if !fast.is_empty() {
            r["unchecked_faces"] = json!(fast);
        }
        if let Some(look) = &b.imported {
            let faces: Vec<Json> = look.faces.iter().map(|(name, (color, opacity))| json!([name, color, opacity])).collect();
            r["imported"] = json!({"color": look.color, "opacity": look.opacity, "faces": faces});
            if look.name.is_some() || !look.face_names.is_empty() {
                r["imported"]["name"] = json!(look.name);
                r["imported"]["face_names"] = json!(look.face_names);
            }
        }
        if let Some(issue) = &b.repair_issue {
            r["repair_issue"] = serde_json::to_value(issue.as_ref()).ok()?;
        }
        if let Some(inputs) = &b.mesh_inputs {
            r["mesh_inputs"] = serde_json::to_value(inputs.as_ref()).ok()?;
        }
        // The kernel body's own encoding keeps no colour names: the file's names for its paint.
        if let Some(paint) = b.body.paint() {
            let faces: Vec<Json> = paint.faces.iter().filter_map(|f| Some(json!([f.face, f.name.as_ref()?]))).collect();
            if paint.name.is_some() || !faces.is_empty() {
                r["paint_names"] = json!({"body": paint.name, "faces": faces});
            }
        }
        r["body"] = json!(self.body(&b.body));
        self.model_bodies.push(r);
        self.model_body_index.insert(key, self.model_bodies.len() - 1);
        Some(self.model_bodies.len() - 1)
    }

    /// The place of a model body's kernel body: its own (a placed copy shares its record with
    /// the part's other copies, but not its display), with the bodies the rounds that made it
    /// were made on, each written once though no state holds it: a later round at a corner where
    /// they meet blends them again, in a model opened from the file as in one evaluated anew.
    fn body(&mut self, body: &Body) -> usize {
        let key = |b: &Body| b.solid_id();
        self.bodies.push(body.clone());
        let first = self.bodies.len() - 1;
        self.body_index.entry(key(body)).or_insert(first);
        let (mut at, mut of) = (body.clone(), first);
        // Down the rounds, until a body made on one already written. A moved or mirrored copy's
        // rounds are the rounds of the body it was moved from, kept as that body and the move's
        // matrix (`"matrix"`, no edges): reading moves them again (`Body::with_rounds_moved_from`).
        loop {
            let (before, mut record) = if let Some((before, edges, turn)) = at.rounds() {
                let turn = match turn {
                    solidcraft_kernel::FilletTurn::Mitre => "mitre",
                    solidcraft_kernel::FilletTurn::Swept => "swept",
                    solidcraft_kernel::FilletTurn::Auto => "auto",
                    solidcraft_kernel::FilletTurn::MitreFirst => "mitre_first",
                };
                (before.clone(), json!({"edges": edges, "turn": turn}))
            } else if let Some((from, matrix)) = at.rounds_moved_from() {
                (from.clone(), json!({"matrix": matrix}))
            } else {
                break;
            };
            let (i, new) = match self.body_index.get(&key(&before)) {
                Some(i) => (*i, false),
                None => {
                    self.bodies.push(before.clone());
                    self.body_index.insert(key(&before), self.bodies.len() - 1);
                    (self.bodies.len() - 1, true)
                }
            };
            record["body"] = json!(of);
            record["before"] = json!(i);
            self.rounds.push(record);
            if !new {
                break;
            }
            (at, of) = (before, i);
        }
        first
    }

    fn sketch(&mut self, s: &Arc<SolvedSketch>) -> Option<usize> {
        let id = Arc::as_ptr(s) as usize;
        if let Some(i) = self.sketch_index.get(&id) {
            return Some(*i);
        }
        self.sketches.push(moved([
            ("feature", json!(s.feature)),
            ("name", json!(s.name)),
            ("plane", serde_json::to_value(s.plane).ok()?),
            ("exact_side_names", Json::Bool(!s.guessed_side_names)),
            ("sketch", serde_json::to_value(&s.sketch).ok()?),
            ("report", serde_json::to_value(&s.report).ok()?),
        ]));
        self.sketch_index.insert(id, self.sketches.len() - 1);
        Some(self.sketches.len() - 1)
    }

    /// The places of `st`'s surface sheets among the written ones. A sheet at the same place in
    /// the state written last that is identical to the bit is that one (no text built); any other
    /// is keyed by its text.
    fn surface_sheets(&mut self, st: &Arc<ModelState>) -> Option<Vec<usize>> {
        let mut out = Vec::with_capacity(st.surface_sheets.len());
        let mut next_last = Vec::with_capacity(st.surface_sheets.len());
        for (i, sheet) in st.surface_sheets.iter().enumerate() {
            let mut matched = None;
            if let Some((prev_state, prev_entries)) = self.last_surface_sheets.as_mut()
                && let Some(prev_sheet) = prev_state.surface_sheets.get(i)
                && let Some(prev_entry) = prev_entries.get_mut(i)
                && prev_sheet == sheet
            {
                let b_nz = match &mut prev_entry.neg_zeros {
                    Some(nz) => Some(nz.as_slice()),
                    None => {
                        prev_entry.neg_zeros = neg_zero_positions(prev_sheet);
                        prev_entry.neg_zeros.as_deref()
                    }
                };
                if let (Some(b_nz), Some(s_nz)) = (b_nz, neg_zero_positions(sheet))
                    && b_nz == s_nz.as_slice()
                {
                    matched = Some((prev_entry.index, s_nz));
                }
            }
            if let Some((at, s_nz)) = matched {
                out.push(at);
                next_last.push(CachedSurfaceSheet { index: at, neg_zeros: Some(s_nz) });
                continue;
            }
            let at = shared(&mut self.surface_sheets, &mut self.surface_sheet_index, sheet)?;
            out.push(at);
            next_last.push(CachedSurfaceSheet { index: at, neg_zeros: None });
        }
        self.last_surface_sheets = Some((st.clone(), next_last));
        Some(out)
    }

    /// The places of `st`'s markings among the written ones. A marking at the same place in the
    /// state written last, the same to the bit, is that one (no text built); any other is keyed by
    /// its text, as a sheet is.
    fn threads(&mut self, st: &Arc<ModelState>) -> Option<Vec<usize>> {
        let mut out = Vec::with_capacity(st.threads.len());
        for (i, t) in st.threads.iter().enumerate() {
            let before = self.last_threads.as_ref().and_then(|(s, at)| Some((s.threads.get(i)?, *at.get(i)?)));
            if let Some((_, at)) = before.filter(|(b, _)| same_marking(b, t)) {
                out.push(at);
                continue;
            }
            let key = serde_json::to_string(t).ok()?;
            let at = match self.thread_index.get(&key) {
                Some(at) => *at,
                None => {
                    self.threads.push(serde_json::to_value(t).ok()?);
                    self.thread_index.insert(key, self.threads.len() - 1);
                    self.threads.len() - 1
                }
            };
            out.push(at);
        }
        self.last_threads = Some((st.clone(), out.clone()));
        Some(out)
    }

    fn state(&mut self, st: &Arc<ModelState>) -> Option<usize> {
        let id = Arc::as_ptr(st) as usize;
        if let Some(i) = self.state_index.get(&id) {
            return Some(*i);
        }
        let bodies = st.bodies.iter().map(|b| self.model_body(b)).collect::<Option<Vec<_>>>()?;
        let sketches = st.sketches.iter().map(|s| self.sketch(s)).collect::<Option<Vec<_>>>()?;
        let surface_sheets = self.surface_sheets(st)?;
        let threads = self.threads(st)?;
        // Shape identity is process-local. Persist the decision in each timeline state,
        // then restore its shared shape from that state's body after decoding the cache.
        let body_by_name: HashMap<&str, &ModelBody> = if st.frame_members.is_empty() {
            HashMap::new()
        } else {
            let mut map = HashMap::with_capacity(st.bodies.len());
            for b in &st.bodies {
                map.entry(b.name.as_str()).or_insert(b);
            }
            map
        };
        let members = st
            .frame_members
            .iter()
            .map(|m| {
                let mut record = serde_json::to_value(m).ok()?;
                if let Some(stock) = &m.joint_stock {
                    record["joint_stock"] = json!(self.model_body(stock)?);
                }
                record["unmodified"] =
                    json!(body_by_name.get(m.body.as_str()).is_some_and(|b| b.feature == m.feature && !b.transferred && m.is_unchanged(&b.body)));
                Some(record)
            })
            .collect::<Option<Vec<_>>>()?;
        let mut r = json!({
            "bodies": runs(&bodies), "sketches": runs(&sketches), "body_counter": st.body_counter,
            "reserved_body_names": st.reserved_body_names.iter().collect::<Vec<_>>(),
            "merged_mirror_pieces": st.merged_mirror_pieces,
            "surface_sheets": surface_sheets, "construct": serde_json::to_value(&st.construct).ok()?,
            "threads": runs(&threads),
            "frame_members": members,
            "sketch_key_set": self.sketch_key_set(&st.sketch_keys),
            "named_faces": self.named_faces(&st.named_faces),
            "blend_edges": serde_json::to_value(&st.blend_edges).ok()?, "fitted": serde_json::to_value(&st.fitted).ok()?,
            "tapered": serde_json::to_value(&st.tapered).ok()?,
            "pattern_left_out": serde_json::to_value(&st.pattern_left_out).ok()?,
        });
        let feature_bodies = self.feature_bodies(st);
        if !feature_bodies.is_empty() {
            r["feature_bodies"] = json!(feature_bodies);
        }
        let feature_notes = self.feature_notes(st)?;
        if !feature_notes.is_empty() {
            r["feature_notes"] = json!(feature_notes);
        }
        if !st.pattern_body_layouts.is_empty() {
            r["pattern_body_layouts"] = serde_json::to_value(&st.pattern_body_layouts).ok()?;
        }
        // Only a state after a Frame Member has ends to keep: the rest stay as small as before.
        if !st.member_ends.is_empty() {
            r["member_ends"] = serde_json::to_value(&st.member_ends).ok()?;
        }
        if !st.rib_bounds.is_empty() {
            r["rib_bounds"] = serde_json::to_value(&st.rib_bounds).ok()?;
        }
        // The pieces a join split off, so a rename of one finds the join that names it (#30840).
        if !st.split_off.is_empty() {
            r["split_off"] = serde_json::to_value(&st.split_off).ok()?;
        }
        // A modelled thread is the body's groove, not a cosmetic marking: keep its record so
        // `model.threads` lists it after the design is opened again (#26387).
        if !st.modelled_threads.is_empty() {
            r["modelled_threads"] = serde_json::to_value(&st.modelled_threads).ok()?;
        }
        // Each Rebuild Surface's report, its faces' certified bounds with it: a reopened design
        // reads them as they were proved, not proved again.
        if !st.net_edits.is_empty() {
            r["net_edits"] = serde_json::to_value(&st.net_edits).ok()?;
        }
        // The in-place Moves so far, which carry later copies of earlier features (#32379). Kept
        // only when a copier reads them: a copier added later changes the Move's fingerprint, so
        // the Move is evaluated again and makes its record then.
        if self.keep_moved && !st.moved.is_empty() {
            r["moved"] = serde_json::to_value(&st.moved).ok()?;
        }
        if !st.joint_welds.is_empty() {
            r["joint_welds"] = serde_json::to_value(&st.joint_welds).ok()?;
        }
        self.states.push(r);
        self.state_index.insert(id, self.states.len() - 1);
        Some(self.states.len() - 1)
    }
}

impl FeatureResult {
    /// Whether a saved model keeps this failing feature's outcome (its error, code, warning and
    /// the state it left, and a sketch's lost projections), so opening the design takes the
    /// failure as it was instead of running the feature again. A kernel panic is no outcome to
    /// keep (the kernel was replaced after it), and neither a repair's report nor a refusal's list
    /// of faces is recorded: opening runs those features again, so the list is back. Nor is one
    /// whose tries ran out of time ([`FeatureResult::tries_cut`]): opening may find time for them.
    pub fn failure_saved(&self) -> bool {
        self.error.is_some() && !self.internal && !self.tries_cut && self.repair.is_none() && self.refused_faces.is_none()
    }
}

impl Model {
    /// The model as a design file keeps it: `None` unless it is `doc`'s evaluation with at least
    /// one valid non-skipped feature (when any feature has an error) and `doc` keeps no names
    /// saved before format 14. A failing feature keeps its error and the state it left, so
    /// opening with this build shows the same failure without running it again; a kernel panic,
    /// a repair and a refusal that lists its faces ([`FeatureResult::failure_saved`]) are left
    /// out, and opening evaluates only them again (#18815). Works out the face names
    /// not asked for yet (a saved model keeps them as worked out).
    ///
    /// An import whose SMLib check of its parts is still running is saved with what the check
    /// found: this waits for it ([`Self::saved_now`] does not). `None` when the check healed a
    /// part: the states are of the import as first shown ([`PendingChecks::settle`]).
    pub fn saved(&self, doc: &Document) -> Option<SavedModel> {
        let (mut saved, pending) = self.saved_now(doc)?;
        pending.settle(&mut saved).then_some(saved)
    }

    /// [`Self::saved`] when no import's SMLib check of its parts is still running
    /// ([`Self::checking_imports`]); `None` while one is, without waiting for it (#20133). A
    /// check can take many times as long as the import's read, and what it finds (a warning, a
    /// healed part) is part of the model a design keeps: a model kept before the check ends
    /// would open without it. A design saved meanwhile keeps no model, and is rebuilt when it
    /// opens, as a design saved without the cache is; a save once the check has ended keeps it.
    pub fn saved_if_checked(&self, doc: &Document) -> Option<SavedModel> {
        if self.checking_imports() {
            return None;
        }
        self.saved(doc)
    }

    /// Why [`Self::saved_if_checked`] would leave the model cache out for `doc`, if it cannot
    /// save one right now (`None` when the model is ready to save or when every non-skipped
    /// feature has an error, which the caller names specifically).
    pub fn cache_skip_reason(&self, doc: &Document) -> Option<&'static str> {
        if self.checking_imports() {
            return Some("an imported file's parts were still being checked (a save once the check ends keeps it)");
        }
        if self.results.is_empty() {
            return Some("the model has not been evaluated yet");
        }
        if self.checking_features() {
            return Some("a feature's geometry check was still running (a save once it ends keeps it)");
        }
        if self.results.iter().any(|r| r.error.is_some()) && !self.results.iter().any(|r| !r.skipped && r.error.is_none()) {
            return None;
        }
        if !self.is_current(doc) {
            return Some("the model was not up to date with the design");
        }
        if has_legacy_names(doc) {
            return Some("the design still uses legacy face or edge names");
        }
        if self.results.iter().any(|r| {
            r.error.is_none()
                && r.import_report.as_ref().is_some_and(|report| {
                    !report.checks.is_empty() && report.checks.heals().is_some_and(|h| self.import_digests.heal_digest(r.id) != Some(h.digest()))
                })
        }) {
            return Some("an imported file's parts were healed after evaluation (a save once it updates keeps it)");
        }
        None
    }

    /// Whether the solved sketches of the state a saved model always keeps (its final one,
    /// [`SavedModel::thinned`]) take at most `limit` bytes as text. When they take more, the
    /// model's records do too, however few states are kept: a model kept with records of at most
    /// `limit` bytes cannot be made, so there is no need to put its records together (they take
    /// many times their text in memory, #37011). Stops counting at `limit`.
    pub fn final_sketches_fit(&self, limit: usize) -> bool {
        let Some(last) = self.results.iter().rev().find(|r| !r.skipped && (r.error.is_none() || r.failure_saved())) else {
            return true;
        };
        let mut text = UpTo { left: limit };
        let mut counted = std::collections::HashSet::new();
        // The text written is the record's own sketch: the rest of the record only adds to it.
        last.state.sketches.iter().all(|s| !counted.insert(Arc::as_ptr(s)) || serde_json::to_writer(&mut text, &s.sketch).is_ok())
    }

    /// [`Self::saved`] without waiting for the imports' checks: the records hold what each import
    /// found before its check, and [`PendingChecks::settle`] adds what the check finds.
    pub fn saved_now(&self, doc: &Document) -> Option<(SavedModel, PendingChecks)> {
        // Nor while the SMLib checks of features still run ([`Model::set_background_checks`]): a
        // model kept before they pass would open with results no check has passed.
        if self.checking_features() {
            return None;
        }
        self.saved_records(doc, true)
    }

    /// The saved model of a design whose records of the bodies' components moved since the model
    /// was evaluated (#33535), as builds before #33535 saved it, the component stamps unchecked:
    /// for the new `doc`, with the bodies in the components they were evaluated in. It exists to
    /// write such files in tests; nothing else calls it.
    #[doc(hidden)]
    pub fn saved_before_stamps_for_tests(&self, doc: &Document) -> Option<SavedModel> {
        let (mut saved, pending) = self.saved_records(doc, false)?;
        pending.settle(&mut saved).then_some(saved)
    }

    /// The model as a save keeps it while the checks of its features or imports still run
    /// ([`Self::checking_features`], [`Self::checking_imports`]): every state as it stands,
    /// marked unchecked ([`SavedModel::is_unchecked`]). No build takes it as the design's model:
    /// it is written as another build's ([`SavedModel::is_unchecked`]), so a window shows it at
    /// once and rebuilds the design beside itself, and a script's open evaluates the design. A
    /// save made while a check runs thereby still opens at once. `None` when the model is not
    /// the evaluation of `doc` as [`Self::saved_now`] says, or no check runs.
    pub fn saved_unchecked(&self, doc: &Document) -> Option<SavedModel> {
        if !self.checking_features() && !self.checking_imports() {
            return None;
        }
        let (mut saved, _) = self.saved_records(doc, true)?;
        saved.records["unchecked"] = json!(true);
        Some(saved)
    }

    fn saved_records(&self, doc: &Document, stamps: bool) -> Option<(SavedModel, PendingChecks)> {
        let has_errors = self.results.iter().any(|r| r.error.is_some());
        if self.results.is_empty()
            || (has_errors && !self.results.iter().any(|r| !r.skipped && r.error.is_none()))
            || !self.is_current_as(doc, stamps)
            || has_legacy_names(doc)
        {
            return None;
        }
        kernel::guard("save the model", || {
            let mut w = Writer { keep_moved: has_move_read_by_copier(doc), ..Writer::default() };
            let mut features = Vec::with_capacity(self.results.len());
            let mut pending = Vec::new();
            for (k, (feature, r)) in doc.features.iter().zip(&self.results).enumerate() {
                // An import is saved as it was read: opening finds the repaired parts again.
                let r = self.repaired_imports.as_read(r);
                let r: &FeatureResult = &r;
                if let Some(error) = &r.error {
                    let mut f = json!({
                        "id": r.id,
                        "fingerprint": hex(r.fingerprint),
                        "ms": r.ms,
                        "skipped": r.skipped,
                        "errored": true,
                    });
                    // A failing feature keeps its outcome: its error, the kernel call's code, its
                    // warning and the state it left (the one before it), so opening the design
                    // with this build shows the same failure without running the feature again
                    // (fast, then certified). Its fingerprint is its inputs: a design changed
                    // since, or another build, evaluates it as before. A kernel panic, a repair's
                    // report and a refusal's list of faces are not kept: those still leave the
                    // state out, and opening evaluates them again (#18815).
                    if r.failure_saved() {
                        let state = w.state(&r.state).ok_or_else(|| kernel::KernelError::Invalid("not kept".into()))?;
                        f["state"] = json!(state);
                        f["error"] = json!(error);
                        if let Some(code) = &r.error_code {
                            f["error_code"] = serde_json::to_value(code).map_err(|e| kernel::KernelError::Invalid(e.to_string()))?;
                        }
                        // What was picked on its faces says so ([`FeatureResult::failed_itself`]).
                        if r.failed_itself {
                            f["failed_itself"] = json!(true);
                        }
                        if let Some(w) = &r.warning {
                            f["warning"] = json!(w);
                        }
                        if let Some(report) = &r.import_report {
                            f["import_report"] = serde_json::to_value(report.as_ref()).map_err(|e| kernel::KernelError::Invalid(e.to_string()))?;
                        }
                        if let Some(lost) = &r.lost_projections {
                            f["lost_projections"] = lost_records(lost);
                        }
                    }
                    features.push(f);
                    continue;
                }
                if let Some(report) = r.import_report.as_ref().filter(|i| !i.checks.is_empty()) {
                    pending.push((k, self.import_digests.heal_digest(feature.id), report.clone()));
                }
                let state = w.state(&r.state).ok_or_else(|| kernel::KernelError::Invalid("not kept".into()))?;
                let mut f = json!({"id": r.id, "fingerprint": hex(r.fingerprint), "ms": r.ms, "skipped": r.skipped, "state": state});
                // The kernel families it used, with this build's number for each: another build
                // whose numbers are the same made the same result (`result_versions`).
                if let Some(used) = r.results {
                    f["results"] = Json::Object(kernel::result_versions::tag(used).into_iter().map(|(n, v)| (n.to_string(), json!(v))).collect());
                }
                // The pose a pose-only feature was evaluated at, which its fingerprint leaves out:
                // opening finds it the same and keeps the result (#12139).
                if pose_only(feature)
                    && let Some(pose) = self.poses.get(&r.id)
                {
                    f["pose"] = json!(hex(*pose));
                }
                if let Some(w) = r.whole_warning() {
                    f["warning"] = json!(w);
                }
                if let Some(report) = &r.import_report {
                    f["import_report"] = serde_json::to_value(report.as_ref()).map_err(|e| kernel::KernelError::Invalid(e.to_string()))?;
                }
                features.push(f);
            }
            // The check mode the results were evaluated under: they are another mode's results.
            let mut records = moved([
                ("features", Json::Array(features)),
                ("states", Json::Array(w.states)),
                ("model_bodies", Json::Array(w.model_bodies)),
                ("names", Json::Array(w.names)),
                ("sketches", Json::Array(w.sketches)),
                ("surface_sheets", Json::Array(w.surface_sheets)),
                ("threads", Json::Array(w.threads)),
                ("validation", json!(self.validation().id())),
                ("rounds", Json::Array(w.rounds)),
                ("sketch_key_sets", Json::Array(w.sketch_key_sets)),
                ("named_faces", Json::Array(w.named_faces)),
                ("feature_bodies", Json::Array(w.feature_bodies)),
            ]);
            // Only a model with a feature that says something has the list.
            if !w.feature_notes.is_empty()
                && let Some(out) = records.as_object_mut()
            {
                out.insert("feature_notes".into(), Json::Array(w.feature_notes));
            }
            // Evaluated with the tolerance heal off: recorded only then, so the models saved
            // with it on (the default) are as before.
            if !self.heals()
                && let Some(out) = records.as_object_mut()
            {
                out.insert("tolerance_heal".into(), json!(false));
            }
            // Healed imports' digests: recorded only when any import was healed, so models without
            // healed imports keep the same manifest layout.
            if !self.import_digests.heals.is_empty()
                && let Some(out) = records.as_object_mut()
            {
                let mut heals: Vec<(u64, String)> = self.import_digests.heals.iter().map(|(&id, (_, h))| (id, hex(h.digest()))).collect();
                heals.sort_by_key(|(id, _)| *id);
                out.insert("import_heals".into(), json!(heals));
            }
            if doc.features.iter().any(|f| matches!(f.kind, FeatureKind::FrameMember { .. } | FeatureKind::FrameCope { .. })) {
                records["round_member_records"] = json!(1);
            }
            // Its bodies say which frame or connector they come from: not in a model taken from an
            // older release's and never evaluated since.
            // What comes before the first of them has no origin to miss.
            let first = doc.features.iter().find(|f| crate::body_origin::gives_origins(&f.kind));
            if first.is_some_and(|first| self.results.iter().skip_while(|r| r.id != first.id).all(|r| r.state.origins_known())) {
                records["body_origin_records"] = json!(1);
            }
            if doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Rib { new_body: true, .. })) {
                records["rib_new_body_records"] = json!(1);
            }
            if let Some(needed) = rib_draft_records(doc) {
                records["rib_draft_records"] = json!(needed);
            }
            if has_rim_source(doc) && !self.rim_anchors_missing {
                records["rim_anchor_records"] = json!(rim_records(doc));
            }
            let own_distances = crate::pick_distances::kinds(&doc.features);
            if !own_distances.is_empty() {
                records["own_distances"] = json!(own_distances);
            }
            if has_modelled_tap(doc) {
                records["tapped_thread_records"] = json!(1);
            }
            if has_inclined_walls(doc) {
                records["rib_growth_records"] = json!(1);
            }
            if has_move_read_by_copier(doc) {
                records["move_records"] = json!(1);
            }
            if !doc.has_driven_params()
                && !doc.has_capture_position_timeline()
                && let Some(out) = records.as_object_mut()
            {
                let (vals, _) = evaluation_values(doc);
                let ctx = context_digest(doc, &vals) ^ validation_digest(self.validation()) ^ heal_digest(self.heals()) ^ self.build_at;
                let digest = doc_evaluation_digest(doc, &vals, &self.import_digests, ctx, self.results.iter().map(|r| r.fingerprint));
                out.insert("doc_fingerprint".into(), json!(hex(digest)));
            }
            Ok((SavedModel { records, bodies: w.bodies }, PendingChecks(pending)))
        })
        .ok()
    }
}

/// Imports of a saved model ([`Model::saved_now`]) whose SMLib check of their parts may still
/// be running: by feature record, the heal digest already evaluated into the model (if any),
/// and the report that holds the check.
pub struct PendingChecks(Vec<(usize, Option<u64>, Arc<kernel::ImportReport>)>);

impl PendingChecks {
    /// No import's check is left to wait for.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Wait for the checks and write what they found into `saved`'s feature records: each
    /// import's report and warning as an import that waited for its check has them. A check a
    /// token stopped leaves its record as it was.
    ///
    /// Returns whether `saved` stands: not when a check healed a part that the saved states do
    /// not yet carry ([`kernel::ImportChecks::heals`]), since its states hold the import as it
    /// was first shown, and the model evaluates it again as its healed bodies (with other
    /// fingerprints). `saved` is then left as it was.
    #[must_use]
    pub fn settle(self, saved: &mut SavedModel) -> bool {
        if self.0.iter().any(|(_, known, report)| report.settled().is_some() && report.checks.heals().is_some_and(|h| *known != Some(h.digest()))) {
            return false;
        }
        for (k, _, report) in self.0 {
            let Some(settled) = report.settled() else { continue };
            let Some(f) = saved.records.get_mut("features").and_then(|f| f.get_mut(k)).and_then(Json::as_object_mut) else { continue };
            match crate::eval::import_warning(&settled.issues.iter().map(|i| i.detail.as_str()).collect::<Vec<_>>()) {
                Some(w) => f.insert("warning".into(), json!(w)),
                None => f.remove("warning"),
            };
            match serde_json::to_value(&settled) {
                Ok(v) if !settled.issues.is_empty() => f.insert("import_report".into(), v),
                _ => f.remove("import_report"),
            };
        }
        true
    }
}

/// A face's [`FaceInfo`] as the model cache keeps it: its aliases, bounds, whether exact, its
/// synonyms and, for a Split Face piece, the name it had before (absent in records without one).
#[derive(serde::Deserialize)]
struct SavedFaceInfo(
    Vec<String>,
    std::collections::BTreeSet<String>,
    bool,
    Vec<String>,
    #[serde(default)] Option<String>,
    #[serde(default)] Option<String>,
);

/// `T` read from a saved record where it is: `serde_json::from_value` would take a copy of the
/// record's whole JSON first.
fn decode<'a, T: serde::Deserialize<'a>>(v: &'a Json) -> serde_json::Result<T> {
    T::deserialize(v)
}

/// What a build must know of drafted walls to have computed `doc`'s: 1 for the draft itself, 2
/// where a wall has its thickness on its support ([`crate::RibThicknessAt`]). An older build keeps
/// that choice in the file and builds the wall with its thickness at the sketch.
fn rib_draft_records(doc: &Document) -> Option<u64> {
    let needed = |f: &crate::Feature| match f.kind {
        FeatureKind::Rib { draft: Some(_), thickness_at: crate::RibThicknessAt::Support, .. } => Some(2),
        FeatureKind::Rib { draft: Some(_), .. } => Some(1),
        _ => None,
    };
    doc.features.iter().filter_map(needed).max()
}

fn has_inclined_walls(doc: &Document) -> bool {
    doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Rib { growth: Some(_), .. }))
}

impl SavedModel {
    /// An older writer can preserve an inclined wall's direction in the document
    /// while saving a model evaluated without it. Never freeze that fallback.
    pub fn supports_wall_directions(&self, doc: &Document) -> bool {
        self.records.get("rib_growth_records").and_then(Json::as_u64) == Some(1) || !has_inclined_walls(doc)
    }

    /// The model another build saved for `doc`, kept up to the first feature whose result this
    /// build may make otherwise: one whose tag of kernel families and their numbers
    /// (`kernel::result_versions`) is not this build's, or that has no tag, or a sketch whose tag
    /// names no sketch solve (saved before sketches were numbered). That feature and every one
    /// after it lose their states, so [`Model::adopt`] evaluates them again as it does those a
    /// file left out; the features before keep that build's results, whose fingerprints must
    /// match. `None` when the first feature already differs (nothing to keep) or the records are
    /// not well formed.
    #[must_use]
    pub fn up_to_first_changed(&self, doc: &Document) -> Option<SavedModel> {
        let features = self.records.get("features")?.as_array()?;
        // The values the features are read with, as [`Model::adopt`] reads them.
        let (vals, _) = evaluation_values(doc);
        let first = features
            .iter()
            .enumerate()
            .position(|(i, r)| saved_results(r, doc.features.get(i).and_then(|f| required_family(&f.kind, &vals))).is_none())
            .unwrap_or(features.len());
        if first == 0 {
            return None;
        }
        let mut kept = SavedModel { records: self.records.clone(), bodies: self.bodies.clone() };
        // (its weld beads are that build's: this one builds its own, W206)
        kept.records.as_object_mut()?.remove(crate::weld_beads::RECORDS);
        for r in kept.records.get_mut("features")?.as_array_mut()?.iter_mut().skip(first).filter_map(Json::as_object_mut) {
            r.remove("state");
        }
        Some(kept)
    }

    /// The states the records hold, every record checked.
    fn states(&self) -> Result<Vec<Arc<ModelState>>> {
        let bodies = &self.bodies_with_rounds()?;
        let records = &self.records;
        let list = |key: &str| records.get(key).and_then(Json::as_array).filter(|l| l.len() <= MAX_ITEMS).ok_or_else(|| bad("saved model: list"));
        let index = |v: Option<&Json>, len: usize| {
            v.and_then(Json::as_u64).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < len).ok_or_else(|| bad("saved model: index"))
        };
        let text =
            |v: Option<&Json>| v.and_then(Json::as_str).filter(|s| s.len() <= MAX_TEXT).map(str::to_owned).ok_or_else(|| bad("saved model: text"));
        // A field the record must have, decoded where it is (`decode`), not copied first.
        fn parse(v: Option<&Json>) -> Result<&Json> {
            v.ok_or_else(|| bad("saved model: missing"))
        }
        let mut names = Vec::new();
        for n in list("names")? {
            let faces: Vec<String> = decode(parse(n.get("faces"))?).map_err(|_| bad("saved model: names"))?;
            let info: Vec<SavedFaceInfo> = decode(parse(n.get("info"))?).map_err(|_| bad("saved model: names"))?;
            if info.len() != faces.len() {
                return Err(bad("saved model: names"));
            }
            let mut info: Vec<FaceInfo> = info
                .into_iter()
                .map(|SavedFaceInfo(aliases, bounds, verified, synonyms, former, edge_former)| FaceInfo {
                    aliases,
                    synonyms,
                    bounds,
                    verified,
                    former,
                    edge_former,
                    ..FaceInfo::default()
                })
                .collect();
            if let Some(parted) = n.get("parted") {
                let parted: Vec<(usize, std::collections::BTreeSet<String>)> = decode(parted).map_err(|_| bad("saved model: names"))?;
                for (face, roles) in parted {
                    info.get_mut(face).ok_or_else(|| bad("saved model: names"))?.parted = roles;
                }
            }
            if let Some(lent) = n.get("lent") {
                let lent: Vec<(usize, String)> = decode(lent).map_err(|_| bad("saved model: names"))?;
                for (face, name) in lent {
                    info.get_mut(face).ok_or_else(|| bad("saved model: names"))?.lent = Some(name);
                }
            }
            if let Some(earlier) = n.get("earlier") {
                let earlier: Vec<(usize, std::collections::BTreeMap<String, bool>)> = decode(earlier).map_err(|_| bad("saved model: names"))?;
                for (face, had) in earlier {
                    info.get_mut(face).ok_or_else(|| bad("saved model: names"))?.earlier = had;
                }
            }
            names.push(Arc::new(Names::new(faces, info)));
        }
        let sketches: Vec<Arc<SolvedSketch>> = kernel::map_on_threads(list("sketches")?, 16, |s: &Json| -> Result<Arc<SolvedSketch>> {
            let sketch: solidcraft_sketch::Sketch = decode(parse(s.get("sketch"))?).map_err(|_| bad("saved model: sketch"))?;
            let plane: Plane = decode(parse(s.get("plane"))?).map_err(|_| bad("saved model: sketch"))?;
            Ok(Arc::new(SolvedSketch {
                feature: s.get("feature").and_then(Json::as_u64).ok_or_else(|| bad("saved model: sketch"))?,
                name: text(s.get("name"))?,
                plane,
                // 0.72.0 and before saved no such entry, and guessed.
                guessed_side_names: s.get("exact_side_names").and_then(Json::as_bool) != Some(true),
                report: decode(parse(s.get("report"))?).map_err(|_| bad("saved model: sketch"))?,
                profiles: find_profiles(&sketch),
                profiles_3d: solidcraft_sketch::find_planar_3d_profiles(&sketch, plane),
                ends: solidcraft_sketch::loose_ends(&sketch),
                sketch,
            }))
        })
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err(bad("saved model: sketch"))))
        .collect::<Result<Vec<_>>>()?;
        // Each held once, by every state that lists it.
        let mut model_bodies = Vec::new();
        for r in list("model_bodies")? {
            let body = bodies.get(index(r.get("body"), bodies.len())?).cloned().ok_or_else(|| bad("saved model: body"))?;
            let mut b =
                ModelBody::new(text(r.get("name"))?, body, r.get("feature").and_then(Json::as_u64).ok_or_else(|| bad("saved model: feature"))?);
            // A state at rest, as `detach_state_for_cache` leaves one: a feature that takes a body from it (a
            // pattern of a Combine takes the Combine's tools from the state before it) takes a body the model
            // had. Left as not known, the copies had no history, nor had what they were joined to (#37253).
            b.made = crate::lineage::Made::Before;
            b.component = r.get("component").and_then(Json::as_u64).ok_or_else(|| bad("saved model: component"))?;
            b.key = unhex(r.get("key").unwrap_or(&Json::Null))?;
            let depth =
                r.get("depth").map(|d| d.as_u64().and_then(|d| usize::try_from(d).ok()).ok_or_else(|| bad("saved model: depth"))).transpose()?;
            let chain =
                r.get("chain").map(|d| d.as_u64().and_then(|d| usize::try_from(d).ok()).ok_or_else(|| bad("saved model: chain"))).transpose()?;
            b.names = crate::naming::NameCell::saved(
                names.get(index(r.get("names"), names.len())?).cloned().ok_or_else(|| bad("saved model: names"))?,
                depth,
            )
            .over_lines(r.get("lines_under").map(|s| decode(s).map_err(|_| bad("saved model: names"))).transpose()?.unwrap_or_default());
            if let Some(chain) = chain {
                b.names = b.names.with_chain(chain);
            }
            b.source_name = r.get("source_name").map(|s| text(Some(s))).transpose()?;
            if let Some(m) = r.get("source_transform") {
                let m: crate::Mat = decode(m).map_err(|_| bad("saved model: transform"))?;
                if m.iter().flatten().any(|x| !x.is_finite()) {
                    return Err(bad("saved model: transform"));
                }
                b.source_transform = m.into();
            }
            if let Some(m) = r.get("support_frame") {
                let m: crate::Mat = decode(m).map_err(|_| bad("saved model: support frame"))?;
                if m.iter().flatten().any(|x| !x.is_finite()) {
                    return Err(bad("saved model: support frame"));
                }
                b.support_frame = Some(std::sync::Arc::new(m));
            }
            if let Some(value) = r.get("rim_anchor") {
                let anchor: crate::naming::RimAnchor = decode(value).map_err(|_| bad("saved model: rim anchor"))?;
                if anchor.edge >= b.body.edge_count() || !crate::persistent_name::text_fits_name(&anchor.source) {
                    return Err(bad("saved model: rim anchor"));
                }
                b.rim_anchor = Some(Arc::new(anchor));
            }
            b.frame_member_line = r.get("frame_member_line").map(|v| text(Some(v)).map(Arc::from)).transpose()?;
            b.origin = r.get("origin").map(decode).transpose().map_err(|_| bad("saved model: origin"))?;
            b.transferred = r.get("transferred").and_then(Json::as_bool).unwrap_or(false);
            b.kept_removed = r.get("kept_removed").and_then(Json::as_bool).unwrap_or(false);
            // Older saved models keep none: their pieces read as bodies of their own until the
            // design is evaluated again.
            b.split_from = r.get("split_from").map(|v| text(Some(v))).transpose()?;
            // Nor what a pattern or mirror of features copied: its copies then have a material only
            // where the timeline tells it (`Document::copied_bodies`).
            b.copied_from = r.get("copied_from").map(decode).transpose().map_err(|_| bad("saved model: copied body"))?;
            b.separated_from = r.get("separated_from").map(decode).transpose().map_err(|_| bad("saved model: separated parent"))?;
            if let Some(record) = r.get("round_member") {
                let data: crate::frame_cope::RoundMember = decode(record).map_err(|_| bad("saved model: round member"))?;
                data.validate()?;
                b.certify_round_member(data);
            }
            b.envelope = r.get("envelope").and_then(Json::as_bool).unwrap_or(false);
            // Older saved models keep neither: their closed surfaces read as solids and their
            // panels' sketches as the model's frames, until the design is evaluated again.
            b.sheet = r.get("sheet").and_then(Json::as_bool).unwrap_or(false);
            if let Some(frames) = r.get("sketch_frames") {
                let frames: Vec<Option<Plane>> = decode(frames).map_err(|_| bad("saved model: sketch frames"))?;
                if frames.len() > b.body.face_count() {
                    return Err(bad("saved model: sketch frames"));
                }
                b.sketch_frames = Some(Arc::new(frames));
            }
            if let Some(faces) = r.get("unchecked_faces") {
                let faces: Vec<usize> = decode(faces).map_err(|_| bad("saved model: unchecked faces"))?;
                if faces.iter().any(|&f| f >= b.body.face_count()) {
                    return Err(bad("saved model: unchecked faces"));
                }
                b.body = b.body.clone().with_unchecked_faces(faces);
            }
            // Measured once here, so every state holding it adds it up for the cache's budget.
            b.bytes = b.body.retained_bytes();
            if let Some(look) = r.get("imported") {
                let faces: Vec<(String, [f32; 3], f32)> = decode(parse(look.get("faces"))?).map_err(|_| bad("saved model: look"))?;
                let colour_name = |v: Option<&Json>| -> Result<Option<String>> {
                    let name: Option<String> = decode(v.unwrap_or(&Json::Null)).map_err(|_| bad("saved model: look"))?;
                    Ok(name.as_deref().and_then(solidcraft_kernel::colour_name))
                };
                let face_names: BTreeMap<String, String> = match look.get("face_names") {
                    Some(v) => decode(v).map_err(|_| bad("saved model: look"))?,
                    None => BTreeMap::new(),
                };
                b.imported = Some(Arc::new(crate::appearance::ImportedLook {
                    color: decode(parse(look.get("color"))?).map_err(|_| bad("saved model: look"))?,
                    opacity: decode(parse(look.get("opacity"))?).map_err(|_| bad("saved model: look"))?,
                    faces: faces.into_iter().map(|(name, color, opacity)| (name, (color, opacity))).collect(),
                    name: colour_name(look.get("name"))?,
                    face_names: face_names.into_iter().filter_map(|(face, name)| Some((face, solidcraft_kernel::colour_name(&name)?))).collect(),
                }));
            }
            if let Some(issue) = r.get("repair_issue") {
                let issue: kernel::ImportIssue = decode(issue).map_err(|_| bad("saved model: repair issue"))?;
                b.repair_issue = Some(Arc::new(issue));
            }
            if let Some(inputs) = r.get("mesh_inputs") {
                let inputs: crate::lineage::MeshInputs = decode(inputs).map_err(|_| bad("saved model: mesh inputs"))?;
                b.mesh_inputs = Some(Arc::new(inputs));
            }
            if let Some(names) = r.get("paint_names")
                && let Some(paint) = b.body.paint()
            {
                let body: Option<String> = decode(names.get("body").unwrap_or(&Json::Null)).map_err(|_| bad("saved model: paint"))?;
                let faces: Vec<(usize, String)> = match names.get("faces") {
                    Some(v) => decode(v).map_err(|_| bad("saved model: paint"))?,
                    None => Vec::new(),
                };
                let mut paint = paint.clone();
                paint.name = body.as_deref().and_then(solidcraft_kernel::colour_name);
                for f in &mut paint.faces {
                    f.name = faces.iter().rfind(|(face, _)| *face == f.face).and_then(|(_, name)| solidcraft_kernel::colour_name(name));
                }
                b.body = b.body.clone().with_paint(Some(paint));
            }
            model_bodies.push(Arc::new(b));
        }
        // Sheets made from surfaces: none in a model that holds none. Each one's weight is what it
        // costs to clone (its items and text), as a marking's is.
        let (mut surface_sheets, mut surface_weight) = (Vec::new(), Vec::new());
        if records.get("surface_sheets").is_some() {
            for s in list("surface_sheets")? {
                surface_sheets.push(Arc::new(decode::<crate::SurfaceSheet>(s).map_err(|_| bad("saved model: sheet"))?));
                surface_weight.push(1usize.saturating_add(serde_json::to_vec(s).map_or(usize::MAX, |b| b.len()) / 64));
            }
        }
        let mut threads = Vec::new();
        for t in list("threads")? {
            threads.push(decode::<ThreadInfo>(t).map_err(|_| bad("saved model: tap marking"))?);
        }
        // Bound the whole table before decoding any point lists, including unused entries.
        // Older caches lack this table: refuse them so opening evaluates the missing points.
        let face_records = list("named_faces")?;
        let mut point_count = 0usize;
        for r in face_records {
            let points = r.get(1).and_then(Json::as_array).ok_or_else(|| bad("saved model: face points"))?;
            point_count = point_count.saturating_add(points.len());
            if point_count > MAX_ITEMS {
                return Err(bad("saved model: face points"));
            }
        }
        let mut face_points = Vec::with_capacity(face_records.len());
        let mut face_weight = vec![0usize];
        for r in face_records {
            let feature = r.get(0).and_then(Json::as_u64).ok_or_else(|| bad("saved model: face points"))?;
            let points: Vec<Vec3> = decode(parse(r.get(1))?).map_err(|_| bad("saved model: face points"))?;
            if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite()) {
                return Err(bad("saved model: face points"));
            }
            // Even an empty list costs a map entry in every state that holds it.
            face_weight.push(face_weight.last().copied().unwrap_or(0).saturating_add(1).saturating_add(points.len()));
            face_points.push((feature, points));
        }
        // The bodies features made or changed. A model saved by 0.68 to 0.76 has no such list: its
        // states hold the entries themselves.
        let mut feature_bodies: Vec<(u64, Arc<[String]>)> = Vec::new();
        let mut feature_body_weight = vec![0usize];
        if records.get("feature_bodies").is_some() {
            for r in list("feature_bodies")? {
                let (feature, names): (u64, Arc<[String]>) = decode(r).map_err(|_| bad("saved model: feature bodies"))?;
                // Keep charging the full expansion budget even though states now share the names.
                let text = names.iter().fold(0usize, |n, name| n.saturating_add(name.len())) / 64;
                let weight = names.len().saturating_add(text).saturating_add(1);
                feature_body_weight.push(feature_body_weight.last().copied().unwrap_or(0).saturating_add(weight));
                feature_bodies.push((feature, names));
            }
        }
        // What the features say. A model saved before #44107 has no such list and says nothing.
        let mut feature_notes: Vec<(u64, FeatureNotes)> = Vec::new();
        let mut feature_note_weight = vec![0usize];
        if records.get("feature_notes").is_some() {
            for r in list("feature_notes")? {
                let (feature, notes): (u64, FeatureNotes) = decode(r).map_err(|_| bad("saved model: feature notes"))?;
                if notes.hole_start_moved.is_some_and(|moved| !moved.is_finite()) {
                    return Err(bad("saved model: feature notes"));
                }
                // The pieces are shared by the states that hold them, not cloned.
                feature_note_weight.push(feature_note_weight.last().copied().unwrap_or(0).saturating_add(1));
                feature_notes.push((feature, notes));
            }
        }
        // The sketch-key sets, each the changes from an earlier one (`base`): a short record can
        // stand for a large set, so what they hold counts towards MAX_HELD as they are built.
        let mut key_sets: Vec<BTreeMap<u64, u64>> = Vec::new();
        let mut held = point_count.saturating_add(face_points.len());
        for k in list("sketch_key_sets")? {
            // A set is the changes from one before it.
            let base = match k.get("base") {
                Some(b) => Some(key_sets.get(index(Some(b), key_sets.len())?).ok_or_else(|| bad("saved model: sketch keys"))?),
                None => None,
            };
            let (drop, set) = (keys_list(k, "drop")?, keys_list(k, "set")?);
            // Counted before the base is copied: at most what the set can hold.
            held = held.saturating_add(base.map_or(0, BTreeMap::len)).saturating_add(set.len());
            if held > MAX_HELD {
                return Err(bad("saved model: sketch keys"));
            }
            let mut keys = base.cloned().unwrap_or_default();
            for f in drop {
                keys.remove(&f.as_u64().ok_or_else(|| bad("saved model: sketch keys"))?);
            }
            for e in set {
                keys.insert(e.get(0).and_then(Json::as_u64).ok_or_else(|| bad("saved model: sketch keys"))?, unhex(e.get(1).unwrap_or(&Json::Null))?);
            }
            key_sets.push(keys);
        }
        // Running totals of what each marking costs to clone (its items and text), by place.
        let mut thread_weight = vec![0usize];
        for t in &threads {
            let w = 1usize.saturating_add((t.body.len().saturating_add(t.designation.len())) / 64);
            thread_weight.push(thread_weight.last().copied().unwrap_or(0).saturating_add(w));
        }
        // A state that comes to change a body it lists copies its names, so long ones count by the
        // 64 bytes.
        let mut body_weight = vec![0usize];
        for b in &model_bodies {
            let text = [
                Some(b.name.len()),
                b.source_name.as_ref().map(|s| s.len()),
                b.split_from.as_ref().map(|s| s.len()),
                b.separated_from.as_ref().map(|(s, _)| s.len()),
                b.copied_from.as_ref().map(|(s, _)| s.len()),
            ];
            let w = text.into_iter().flatten().fold(0usize, usize::saturating_add) / 64;
            body_weight.push(body_weight.last().copied().unwrap_or(0).saturating_add(w));
        }
        let records = list("states")?;
        // What every state holds, counted from its runs and its sketch-key set before any is
        // built (a hostile file cannot make the states clone more than MAX_HELD items).
        for s in records {
            for key in ["bodies", "sketches"] {
                for run in s.get(key).and_then(Json::as_array).ok_or_else(|| bad("saved model: state"))? {
                    held = held.saturating_add(run.get(1).and_then(Json::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(usize::MAX));
                }
            }
            // A body's text, by its run; a run past the list is refused where it is read.
            for run in s.get("bodies").and_then(Json::as_array).into_iter().flatten() {
                let at = |i: usize| run.get(i).and_then(Json::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
                let weight = |n: usize| body_weight.get(n.min(model_bodies.len())).copied().unwrap_or(usize::MAX);
                held = held.saturating_add(weight(at(0).saturating_add(at(1))).saturating_sub(weight(at(0))));
            }
            // These are cloned deeply into every state: count a marking's text and a face
            // entry's points, so short runs of large records cannot exhaust memory.
            let shared = [
                ("threads", &thread_weight, threads.len()),
                ("named_faces", &face_weight, face_points.len()),
                ("feature_bodies", &feature_body_weight, feature_bodies.len()),
                ("feature_notes", &feature_note_weight, feature_notes.len()),
            ];
            for (key, weights, len) in shared {
                // A state that needs no feature bodies names none; 0.68 to 0.76 wrote them in the state.
                if key == "feature_bodies" && s.get(key).is_none_or(Json::is_object) {
                    continue;
                }
                // Nor has a state whose features say nothing any notes.
                if key == "feature_notes" && s.get(key).is_none() {
                    continue;
                }
                for run in s.get(key).and_then(Json::as_array).ok_or_else(|| bad("saved model: state"))? {
                    let first = index(run.get(0), len)?;
                    let count = run.get(1).and_then(Json::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("saved model: run"))?;
                    let end = first.checked_add(count).filter(|end| *end <= len).ok_or_else(|| bad("saved model: run"))?;
                    let weight = weights.get(end).zip(weights.get(first)).ok_or_else(|| bad("saved model: run"))?;
                    held = held.saturating_add(weight.0.saturating_sub(*weight.1));
                }
            }
            // A state that holds a sheet of the flat model, which nothing makes now: the model is
            // stale, and the design is evaluated again.
            if s.get("sheets").and_then(Json::as_array).is_some_and(|l| !l.is_empty()) {
                return Err(bad("saved model: a flat sheet"));
            }
            // A sheet made from surfaces is cloned deeply into every state that lists it, as a
            // marking is, so each counts by its weight: a large sheet listed again and again cannot
            // exhaust memory.
            for i in s.get("surface_sheets").and_then(Json::as_array).map_or(&[][..], Vec::as_slice) {
                held = held.saturating_add(surface_weight.get(index(Some(i), surface_weight.len())?).copied().unwrap_or(usize::MAX));
            }
            held = held.saturating_add(key_sets.get(index(s.get("sketch_key_set"), key_sets.len())?).map_or(0, BTreeMap::len));
            if let Some(bounds) = s.get("rib_bounds") {
                held = held.saturating_add(bounds.as_object().ok_or_else(|| bad("saved model: rib bounds"))?.len());
            }
            if let Some(layouts) = s.get("pattern_body_layouts") {
                let invalid = || bad("saved model: pattern layouts");
                for layout in layouts.as_object().ok_or_else(invalid)?.values() {
                    let slots = layout.get("made_slots").and_then(Json::as_array).ok_or_else(invalid)?;
                    held = held.saturating_add(1).saturating_add(slots.len());
                }
            }
            if held > MAX_HELD {
                return Err(bad("saved model: states"));
            }
        }
        // Each state is independent of the others once the records they share are read: built
        // on threads (a 5,484-feature design spent 3.5 s building them one after another).
        // All states of a loaded model share one `OriginFrames` cache (as evaluated states do),
        // so joint origin resolution on one state is reused across the timeline.
        let origin_frames = OriginFrames::default();
        let built = kernel::map_on_threads(records, 16, |s: &Json| -> Result<ModelState> {
            // Runs of consecutive indices, each within the list it indexes.
            let ids = |key: &str, len: usize| -> Result<Vec<usize>> {
                let mut out = Vec::new();
                for run in s.get(key).and_then(Json::as_array).ok_or_else(|| bad("saved model: state"))? {
                    let first = index(run.get(0), len)?;
                    let count = run.get(1).and_then(Json::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("saved model: run"))?;
                    if first.checked_add(count).is_none_or(|end| end > len) || out.len().saturating_add(count) > MAX_ITEMS {
                        return Err(bad("saved model: run"));
                    }
                    out.extend(first..first + count);
                }
                Ok(out)
            };
            let field = |key: &str| parse(s.get(key));
            let invalid = |_| bad("saved model: state");
            let sketch_keys = key_sets.get(index(s.get("sketch_key_set"), key_sets.len())?).cloned().ok_or_else(|| bad("saved model: state"))?;
            let mut named_faces = BTreeMap::new();
            for i in ids("named_faces", face_points.len())? {
                let (feature, points) = face_points.get(i).ok_or_else(|| bad("saved model: face points"))?;
                if named_faces.contains_key(feature) {
                    return Err(bad("saved model: duplicate face points"));
                }
                named_faces.insert(*feature, points.clone());
            }
            let (mut kept_separate, mut hole_start_moved, mut cut_splits) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
            let mut noted = std::collections::BTreeSet::new();
            for i in if s.get("feature_notes").is_some() { ids("feature_notes", feature_notes.len())? } else { Vec::new() } {
                let (feature, notes) = feature_notes.get(i).ok_or_else(|| bad("saved model: feature notes"))?;
                if !noted.insert(*feature) {
                    return Err(bad("saved model: duplicate feature notes"));
                }
                kept_separate.extend(notes.kept_separate.map(|kept| (*feature, kept)));
                hole_start_moved.extend(notes.hole_start_moved.map(|moved| (*feature, moved)));
                cut_splits.extend(notes.cut_split.clone().map(|split| (*feature, split)));
            }
            let mut st = ModelState {
                origins_unknown: self.records.get("body_origin_records").is_none(),
                merged_mirror_pieces: match s.get("merged_mirror_pieces") {
                    Some(v) => {
                        let map: BTreeMap<String, String> = decode(v).map_err(invalid)?;
                        if map.len() > MAX_ITEMS {
                            return Err(bad("saved model: merged mirror pieces"));
                        }
                        map
                    }
                    None => BTreeMap::new(),
                },
                first_box_pick: false,
                exact_box_pick: false,
                building: None,
                frame_bodies: Default::default(),
                fingerprint_texts: Default::default(),
                dogbones: Default::default(),
                parting_drafts: Default::default(),
                // Older saved models have none: no release made a Rebuild Surface.
                net_edits: match s.get("net_edits") {
                    Some(v) => {
                        let map: BTreeMap<u64, solidcraft_kernel::nets::NetEdited> = decode(v).map_err(invalid)?;
                        if map.len() > MAX_ITEMS || map.values().any(|r| r.faces.len() > MAX_ITEMS || r.edges.len() > MAX_ITEMS) {
                            return Err(bad("saved model: rebuild reports"));
                        }
                        map
                    }
                    None => BTreeMap::new(),
                },
                net_sheets: Default::default(),
                origin_frames: origin_frames.clone(),
                origin_failures: Default::default(),
                bodies: ids("bodies", model_bodies.len())?.into_iter().filter_map(|i| model_bodies.get(i).cloned()).collect(),
                sketches: ids("sketches", sketches.len())?.into_iter().filter_map(|i| sketches.get(i).cloned()).collect(),
                // A world state's alone: a model's own state has none.
                sketch_copies: BTreeMap::new(),
                body_counter: index(s.get("body_counter"), usize::MAX)?,
                reserved_body_names: s
                    .get("reserved_body_names")
                    .and_then(Json::as_array)
                    .map(|a| a.iter().filter_map(|n| n.as_str().map(str::to_string)).collect())
                    .unwrap_or_default(),
                surface_sheets: match s.get("surface_sheets") {
                    Some(v) => v
                        .as_array()
                        .ok_or_else(|| bad("saved model: state"))?
                        .iter()
                        .map(|i| {
                            index(Some(i), surface_sheets.len()).and_then(|i| surface_sheets.get(i).cloned().ok_or_else(|| bad("saved model: sheet")))
                        })
                        .collect::<Result<crate::SurfaceSheets>>()?,
                    None => crate::SurfaceSheets::default(),
                },
                construct: decode(field("construct")?).map_err(invalid)?,
                threads: ids("threads", threads.len())?.into_iter().filter_map(|i| threads.get(i).cloned()).collect(),
                // Older saved models have none: they were cut before the thread was recorded.
                modelled_threads: match s.get("modelled_threads") {
                    Some(v) => {
                        let map: BTreeMap<u64, Vec<ThreadInfo>> = decode(v).map_err(invalid)?;
                        if map.values().any(|threads| threads.len() > MAX_ITEMS) {
                            return Err(bad("saved model: modelled threads"));
                        }
                        map
                    }
                    None => BTreeMap::new(),
                },
                // Kept since joint plate welds (#21885); a model saved before has none.
                joint_welds: match s.get("joint_welds") {
                    None => Vec::new(),
                    Some(v) => {
                        let welds: Vec<crate::joint_plate::JointWeld> = serde_json::from_value(v.clone()).map_err(invalid)?;
                        if welds.len() > crate::joint_plate::MAX_WELD_RUNS
                            || welds.iter().any(|w| w.points.len() > crate::joint_plate::MAX_RUN_POINTS)
                        {
                            return Err(bad("saved model: weld run"));
                        }
                        welds
                    }
                },
                // Kept since frame trims (#4003); a model saved before keeps no members.
                frame_members: match s.get("frame_members") {
                    None => Vec::new(),
                    v => decode(parse(v)?).map_err(invalid)?,
                },
                sketch_keys,
                blend_edges: decode(field("blend_edges")?).map_err(invalid)?,
                feature_bodies: match s.get("feature_bodies") {
                    None => SharedMap::new(),
                    // Saved by 0.68 to 0.76: the entries themselves.
                    Some(v @ Json::Object(_)) => decode(v).map_err(invalid)?,
                    Some(_) => {
                        let mut map = SharedMap::new();
                        for i in ids("feature_bodies", feature_bodies.len())? {
                            let (feature, names) = feature_bodies.get(i).ok_or_else(|| bad("saved model: feature bodies"))?;
                            if map.insert(*feature, names.clone()).is_some() {
                                return Err(bad("saved model: duplicate feature bodies"));
                            }
                        }
                        map
                    }
                },
                fitted: decode(field("fitted")?).map_err(invalid)?,
                tapered: decode(field("tapered")?).map_err(invalid)?,
                // Older saved models have none. A design whose feature copies read them is not
                // adopted without the `move_records` mark; any other reads none, and a copier
                // added later changes its Moves' fingerprints, so they are evaluated again.
                moved: match s.get("moved") {
                    Some(v) => decode(v).map_err(invalid)?,
                    None => SharedMap::new(),
                },
                // Older saved models have none: their patterns left no body out.
                pattern_left_out: match s.get("pattern_left_out") {
                    Some(v) => decode(v).map_err(invalid)?,
                    None => BTreeMap::new(),
                },
                pattern_body_layouts: match s.get("pattern_body_layouts") {
                    Some(v) => decode(v).map_err(invalid)?,
                    None => BTreeMap::new(),
                },
                // Older saved models have none: a cache is read back only by the source that wrote it.
                member_ends: match s.get("member_ends") {
                    Some(v) => decode(v).map_err(invalid)?,
                    None => BTreeMap::new(),
                },
                named_faces,
                rib_bounds: match s.get("rib_bounds") {
                    Some(v) => decode(v).map_err(invalid)?,
                    None => BTreeMap::new(),
                },
                kept_separate,
                // A living hinge's report is not kept: its result is read from the evaluation that cut it.
                living_hinges: BTreeMap::new(),
                // Older saved models have none: their joins named no piece they split off.
                split_off: match s.get("split_off") {
                    Some(v) => {
                        let map: BTreeMap<u64, Vec<String>> = serde_json::from_value(v.clone()).map_err(invalid)?;
                        if map.values().any(|names| names.len() > MAX_ITEMS) {
                            return Err(bad("saved model: split pieces"));
                        }
                        map
                    }
                    None => BTreeMap::new(),
                },
                // So is a Delete Face's: the notice and highlight are for the pick just made.
                grown_pick: BTreeMap::new(),
                // A Tab and Slot's report is for the evaluation that made it too.
                tab_slots: BTreeMap::new(),
                mating: BTreeMap::new(),
                // A Joint Plate's checks are computed when the feature evaluates.
                joint_plate_checks: BTreeMap::new(),
                plane_trim_pieces: BTreeMap::new(),
                // Not kept either: a saved model's states carry no lineage, so the check of a
                // legacy split's picks (`lineage::legacy_picks_digest`) finds no pieces in them
                // and takes them as the design's evaluation they were saved as.
                legacy_picks: BTreeMap::new(),
                // Nor the pieces a cut named by size: a saved model's pieces carry no lineage to choose them again.
                name_kept_by: BTreeMap::new(),
                // What a cut was drawn as is read by the evaluation that made it.
                cut_extents: BTreeMap::new(),
                // Fold replay falls back to `sources` (pre-fold state) when opened from cache.
                fold_runs: BTreeMap::new(),
                // What a join added is read against the evaluation that made it.
                grown: BTreeMap::new(),
                hole_start_moved,
                cut_splits,
                // Said by the command that made the grid, not on opening.
                slow_cuts: BTreeMap::new(),
                past_holes: BTreeMap::new(),
            };
            for (member, record) in st.frame_members.iter_mut().zip(s.get("frame_members").and_then(Json::as_array).into_iter().flatten()) {
                if let Some(stock) = record.get("joint_stock") {
                    let id = index(Some(stock), model_bodies.len())?;
                    let stock = model_bodies
                        .get(id)
                        .filter(|b| b.feature == member.feature && b.name == member.body && member.fitted.iter().any(Option::is_some))
                        .ok_or_else(|| bad("saved model: fitted member stock"))?;
                    member.joint_stock = Some(stock.clone());
                }
                // A pre-identity cache cannot prove a member safe to rebuild, so re-evaluate.
                let unmodified = record.get("unmodified").and_then(Json::as_bool).ok_or_else(|| bad("saved model: frame member identity"))?;
                if unmodified {
                    member.built = Some(
                        st.bodies
                            .iter()
                            .find(|b| b.name == member.body && b.feature == member.feature)
                            .ok_or_else(|| bad("saved model: frame member body"))?
                            .body
                            .clone(),
                    );
                }
            }
            Ok(st)
        });
        let states = built.into_iter().map(|r| r.unwrap_or_else(|| Err(bad("saved model: state"))).map(Arc::new)).collect::<Result<Vec<_>>>()?;
        Ok(states)
    }

    /// The kernel bodies with the rounds that made them ([`kernel::Body::rounds`]), or that a move
    /// carried ([`kernel::Body::rounds_moved_from`]), as the records list them, each body's before
    /// it is taken as another's body before its rounds (or the body moved).
    fn bodies_with_rounds(&self) -> Result<Vec<Body>> {
        let refused = || bad("saved model: rounds");
        let list = self.records.get("rounds").and_then(Json::as_array).filter(|l| l.len() <= self.bodies.len()).ok_or_else(refused)?;
        let place = |v: Option<&Json>| v.and_then(Json::as_u64).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < self.bodies.len());
        // Per body, the body its rounds were made on, their edges, and their turn choice; or, for
        // a moved or mirrored copy, the body it was moved from and the move's matrix.
        #[derive(Clone)]
        enum Kept {
            Made(Vec<(usize, f64)>, solidcraft_kernel::FilletTurn),
            Moved([[f64; 4]; 4]),
        }
        let mut made: Vec<Option<(usize, Kept)>> = vec![None; self.bodies.len()];
        for r in list {
            let (body, before) = (place(r.get("body")).ok_or_else(refused)?, place(r.get("before")).ok_or_else(refused)?);
            if let Some(matrix) = r.get("matrix") {
                let matrix: [[f64; 4]; 4] = decode(matrix).map_err(|_| refused())?;
                match made.get_mut(body) {
                    Some(slot @ None) => *slot = Some((before, Kept::Moved(matrix))),
                    _ => return Err(refused()),
                }
                continue;
            }
            let edges: Vec<(usize, f64)> = serde_json::from_value(r.get("edges").cloned().ok_or_else(refused)?).map_err(|_| refused())?;
            let turn = match r.get("turn") {
                None => solidcraft_kernel::FilletTurn::Mitre,
                Some(v) => match v.as_str() {
                    Some("mitre") => solidcraft_kernel::FilletTurn::Mitre,
                    Some("swept") => solidcraft_kernel::FilletTurn::Swept,
                    Some("auto") => solidcraft_kernel::FilletTurn::Auto,
                    Some("mitre_first") => solidcraft_kernel::FilletTurn::MitreFirst,
                    _ => return Err(refused()),
                },
            };
            match made.get_mut(body) {
                Some(slot @ None) => *slot = Some((before, Kept::Made(edges, turn))),
                _ => return Err(refused()),
            }
        }
        // Each body after the one its rounds were made on, down each chain once (a cycle is refused).
        let mut bodies = self.bodies.clone();
        let (mut done, mut on_chain) = (vec![false; bodies.len()], vec![false; bodies.len()]);
        for start in 0..bodies.len() {
            let mut chain = Vec::new();
            let mut at = start;
            while let Some(seen @ false) = done.get_mut(at) {
                *seen = true;
                chain.push(at);
                if let Some(on) = on_chain.get_mut(at) {
                    *on = true;
                }
                match made.get(at).and_then(Option::as_ref) {
                    Some((before, _)) => at = *before,
                    None => break,
                }
                if on_chain.get(at).copied().unwrap_or(false) {
                    return Err(refused());
                }
            }
            for &k in chain.iter().rev() {
                if let Some(on) = on_chain.get_mut(k) {
                    *on = false;
                }
                let Some(Some((before, kept))) = made.get(k) else { continue };
                let before = bodies.get(*before).cloned().ok_or_else(refused)?;
                let body = bodies.get(k).cloned().ok_or_else(refused)?;
                *bodies.get_mut(k).ok_or_else(refused)? = match kept {
                    Kept::Made(edges, turn) => body.with_rounds_of(&before, edges.clone(), *turn)?,
                    Kept::Moved(matrix) => body.with_rounds_moved_from(&before, *matrix)?,
                };
            }
        }
        Ok(bodies)
    }

    /// An older editor can keep the extra Rib field but cache its own fallback.
    /// Neither adoption nor Keep Saved Model should freeze that fallback into the timeline.
    pub fn supports_rib_new_body(&self, doc: &Document) -> bool {
        self.records.get("rib_new_body_records").and_then(Json::as_u64) == Some(1)
            || !doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Rib { new_body: true, .. }))
    }

    pub fn supports_rib_draft(&self, doc: &Document) -> bool {
        rib_draft_records(doc).is_none_or(|needed| self.records.get("rib_draft_records").and_then(Json::as_u64) == Some(needed))
    }

    /// Whether the build that computed this model reads the distances `doc`'s features have beside
    /// their one ([`crate::SavedWith`]) as this one does: it lists the kinds of features it read them
    /// of. An older build keeps them in the file and builds by the one distance: its bodies are not
    /// what the design says, and are neither adopted nor kept as saved.
    pub fn reads_own_distances(&self, doc: &Document) -> bool {
        let kinds = crate::pick_distances::kinds(&doc.features);
        self.records.get("own_distances").map_or(kinds.is_empty(), |read| *read == json!(kinds))
    }

    /// Whether this model was saved while the checks of its features or imports still ran
    /// ([`Model::saved_unchecked`]): a file writes it as another build's model, and an open never
    /// compares a rebuild with it.
    pub fn is_unchecked(&self) -> bool {
        self.records.get("unchecked").and_then(Json::as_bool) == Some(true)
    }

    /// The features this model built when it was saved: neither skipped nor failed.
    pub fn built_features(&self) -> std::collections::BTreeSet<u64> {
        let features = self.records.get("features").and_then(Json::as_array);
        features
            .into_iter()
            .flatten()
            .filter(|f| f.get("skipped").and_then(Json::as_bool) == Some(false) && f.get("errored").and_then(Json::as_bool) != Some(true))
            .filter_map(|f| f.get("id").and_then(Json::as_u64))
            .collect()
    }

    /// The model's final state (what a picture of it shows), without checking that it is a
    /// document's evaluation.
    pub fn final_state(&self) -> Result<Arc<ModelState>> {
        let states = self.states()?;
        let features = self.records.get("features").and_then(Json::as_array).ok_or_else(|| bad("saved model: features"))?;
        let last = features
            .iter()
            .rev()
            .find(|f| f.get("skipped").and_then(Json::as_bool) == Some(false) && f.get("errored").and_then(Json::as_bool) != Some(true));
        match last {
            Some(f) => f
                .get("state")
                .and_then(Json::as_u64)
                .and_then(|i| states.get(usize::try_from(i).ok()?))
                .cloned()
                .ok_or_else(|| bad("saved model: state")),
            None => Ok(Arc::new(ModelState::default())),
        }
    }

    /// How long the features whose state the file left out took to evaluate (ms), one whose time is not
    /// known as 100 ms: about what [`Model::adopt`] takes to evaluate them again.
    pub fn left_out_ms(&self) -> f64 {
        let features = self.records.get("features").and_then(Json::as_array).map_or(&[][..], Vec::as_slice);
        let left_out = features.iter().filter(|f| f.get("skipped").and_then(Json::as_bool) == Some(false) && f.get("state").is_none());
        left_out.map(|f| f.get("ms").and_then(Json::as_f64).filter(|t| t.is_finite() && *t > 0.0).unwrap_or_else(|| crate::eval::cost_ms(0.0))).sum()
    }

    /// The state after each feature, by its place in the timeline: `None` for one the file has no
    /// state of (left out for room, skipped or failed).
    pub fn states_after(&self) -> Result<Vec<Option<Arc<ModelState>>>> {
        let states = self.states()?;
        let features = self.records.get("features").and_then(Json::as_array).ok_or_else(|| bad("saved model: features"))?;
        let ran = |f: &Json| f.get("skipped").and_then(Json::as_bool) == Some(false) && f.get("errored").and_then(Json::as_bool) != Some(true);
        let state = |f: &Json| f.get("state").and_then(Json::as_u64).and_then(|i| states.get(usize::try_from(i).ok()?)).cloned();
        Ok(features.iter().map(|f| state(f).filter(|_| ran(f))).collect())
    }

    /// The features whose saved result the kernel's making of bodies (`make`) has changed since: their
    /// record's tag has a lower number for that family than this build. A feature without a tag, or
    /// that made nothing, is not among them.
    #[must_use]
    pub fn made_by_older_kernel(&self) -> std::collections::BTreeSet<u64> {
        use kernel::result_versions::{Family, version};
        let own = u64::from(version(Family::Make));
        let made = |f: &Json| f.get("results").and_then(|tag| tag.get(Family::Make.name())).and_then(Json::as_u64);
        let features = self.records.get("features").and_then(Json::as_array).map(Vec::as_slice).unwrap_or_default();
        features.iter().filter(|f| made(f).is_some_and(|n| n < own)).filter_map(|f| f.get("id").and_then(Json::as_u64)).collect()
    }

    /// The features of `doc` that this model has built and that fail in `model`, the same design
    /// evaluated by this build (#36318), in history order, each with the state this model has just
    /// before it (`None` when that state was not kept).
    #[must_use]
    pub fn no_longer_building(&self, doc: &Document, model: &Model) -> Vec<(u64, Option<Arc<ModelState>>)> {
        let Some(features) = self.records.get("features").and_then(Json::as_array) else { return Vec::new() };
        let built = |r: &Json| r.get("skipped").and_then(Json::as_bool) == Some(false) && r.get("errored").and_then(Json::as_bool) != Some(true);
        let failing: Vec<(usize, u64)> = doc
            .features
            .iter()
            .enumerate()
            .filter(|(i, f)| features.get(*i).is_some_and(built) && model.result(f.id).is_some_and(|r| r.error.is_some()))
            .map(|(i, f)| (i, f.id))
            .collect();
        if failing.is_empty() {
            return Vec::new();
        }
        let states = self.states().unwrap_or_default();
        let before = |at: usize| {
            let last = features.get(..at)?.iter().rev().find(|r| built(r))?;
            states.get(usize::try_from(last.get("state")?.as_u64()?).ok()?).cloned()
        };
        failing.into_iter().map(|(i, id)| (id, before(i))).collect()
    }

    /// This model with fewer states, for a design file without room for all of them (#3220): the
    /// final state (what the design shows, kept whatever it costs), then the others, the slowest
    /// feature's first (the ones opening would take longest to evaluate again; of equal ones the
    /// later first; one whose time is not known counts as 100 ms, `cost_ms`), each while what it
    /// adds still fits in `budget` bytes: the bodies no state kept so far holds, and the
    /// records of the state, those bodies, their names and sketches.
    /// `pieces[i]` is what keeping body `i` stores, as ids and bytes: a piece that several bodies
    /// or states need counts once. A feature whose state is left out keeps none, and opening
    /// evaluates it again ([`Model::adopt`]). With the model, the index here of each body it keeps,
    /// and the bytes it counted: over `budget` when the final state alone is. `None` only for
    /// records it cannot read.
    pub fn thinned(&self, pieces: &[Vec<(usize, usize)>], budget: usize) -> Option<(SavedModel, Vec<usize>, usize)> {
        self.thinned_without(pieces, budget, &[])
    }

    /// [`Self::thinned`] for a model some of whose kernel bodies cannot be stored (`unusable[i]`
    /// is set for `self.bodies[i]`, a body that did not survive the cache's round-trip, #21610).
    /// A state is whole: it lists every body of the model at that point, so one body cannot be
    /// left out of it (the state would open as another model). A state holding an unusable body
    /// (or one whose rounds were made on it) is left out as a whole, with the features that
    /// result in it, and opening evaluates those again from the state before them; the other
    /// states and their bodies keep the cache. `None` also when the final state is one of them:
    /// it is what the design shows and is kept whatever it costs, so there is nothing sound left
    /// to keep.
    pub fn thinned_without(&self, pieces: &[Vec<(usize, usize)>], budget: usize, unusable: &[bool]) -> Option<(SavedModel, Vec<usize>, usize)> {
        self.thinned_within(pieces, usize::MAX, budget, unusable)
    }

    /// [`Self::thinned_without`] whose bodies also take at most `body_budget` of the `budget` bytes: a
    /// file has a limit of its own for them (#41291).
    pub fn thinned_within(
        &self,
        pieces: &[Vec<(usize, usize)>],
        body_budget: usize,
        budget: usize,
        unusable: &[bool],
    ) -> Option<(SavedModel, Vec<usize>, usize)> {
        let list = |key: &str| self.records.get(key).and_then(Json::as_array);
        let (features, states, model_bodies) = (list("features")?, list("states")?, list("model_bodies")?);
        let (names, sketches) = (list("names")?, list("sketches")?);
        let at = |v: Option<&Json>, len: usize| v.and_then(Json::as_u64).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < len);
        // The indices a state's runs list.
        let held = |s: &Json, key: &str, len: usize| -> Option<Vec<usize>> {
            let mut out = Vec::new();
            for run in s.get(key)?.as_array()? {
                let first = at(run.get(0), len)?;
                out.extend(first..first.checked_add(at(run.get(1), len.saturating_add(1))?).filter(|end| *end <= len)?);
            }
            Some(out)
        };
        let mut required_bodies = states.iter().map(|s| held(s, "bodies", model_bodies.len())).collect::<Option<Vec<_>>>()?;
        // A fitted joint can refer to an uncut body that is not displayed.
        // Count it in the budget and retain its names when thinning the cache.
        let visible: Vec<_> = required_bodies.iter().map(Vec::len).collect();
        for (state, required) in states.iter().zip(&mut required_bodies) {
            for member in state.get("frame_members").and_then(Json::as_array).into_iter().flatten() {
                if let Some(stock) = member.get("joint_stock") {
                    required.push(at(Some(stock), model_bodies.len())?);
                }
            }
        }
        let state_sketches = states.iter().map(|s| held(s, "sketches", sketches.len())).collect::<Option<Vec<_>>>()?;
        let body_of = model_bodies.iter().map(|r| at(r.get("body"), self.bodies.len())).collect::<Option<Vec<_>>>()?;
        let names_of = model_bodies.iter().map(|r| at(r.get("names"), names.len())).collect::<Option<Vec<_>>>()?;
        // The body each body's rounds were made on: kept with it, though no kept state holds it.
        let rounds = list("rounds")?;
        let mut before_of = HashMap::new();
        for r in rounds {
            before_of.insert(at(r.get("body"), self.bodies.len())?, at(r.get("before"), self.bodies.len())?);
        }
        // A kernel body and the bodies down its rounds (a cycle, refused on reading, ends it).
        let with_before = |k: usize| -> Vec<usize> {
            let mut out = vec![k];
            while let Some(b) = out.last().and_then(|k| before_of.get(k)).filter(|b| !out.contains(b)) {
                out.push(*b);
            }
            out
        };
        // What each record takes in the file.
        let bytes = |list: &[Json]| list.iter().map(record_len).collect::<Vec<_>>();
        let (state_bytes, body_bytes) = (bytes(states.as_slice()), bytes(model_bodies.as_slice()));
        let (name_bytes, sketch_bytes) = (bytes(names.as_slice()), bytes(sketches.as_slice()));
        // What each state's feature took to evaluate, and the final state.
        let mut ms = vec![0.0f64; states.len()];
        let mut last = None;
        for f in features.iter().filter(|f| f.get("skipped").and_then(Json::as_bool) == Some(false)) {
            let Some(state_val) = f.get("state") else {
                if f.get("errored").and_then(Json::as_bool) == Some(true) {
                    continue;
                }
                return None;
            };
            let s = at(Some(state_val), states.len())?;
            // A failing feature leaves the state before it, which that state's own feature made.
            let failed = f.get("errored").and_then(Json::as_bool) == Some(true);
            let took = f.get("ms").and_then(Json::as_f64).filter(|t| t.is_finite() && *t > 0.0);
            if let Some(t) = ms.get_mut(s) {
                *t += took.unwrap_or_else(|| if failed { 0.0 } else { crate::eval::cost_ms(0.0) });
            }
            last = Some(s);
        }
        let last = last?;
        let time = |s: &usize| ms.get(*s).copied().unwrap_or(0.0);
        let mut order: Vec<usize> = (0..states.len()).filter(|s| *s != last).collect();
        order.sort_by(|a, b| time(b).total_cmp(&time(a)).then(b.cmp(a)));
        let mut keep = vec![false; states.len()];
        // The records and pieces kept so far, and their bytes.
        let mut kept_bodies = vec![false; model_bodies.len()];
        let (mut names_used, mut sketches_used) = (vec![false; names.len()], vec![false; sketches.len()]);
        let mut stored = std::collections::HashSet::new();
        // The sheets made from surfaces and the tap markings, each written once and named by place in
        // the states: all kept.
        let surface_sheets = list("surface_sheets").cloned().unwrap_or_default();
        let threads = list("threads").cloned().unwrap_or_default();
        let key_sets = list("sketch_key_sets").cloned().unwrap_or_default();
        let named_faces = list("named_faces")?.clone();
        let feature_bodies = list("feature_bodies").cloned().unwrap_or_default();
        let feature_notes = list("feature_notes").cloned().unwrap_or_default();
        let mut used = [&surface_sheets, &threads, &key_sets, &named_faces, &feature_bodies, &feature_notes]
            .iter()
            .flat_map(|l| bytes(l.as_slice()))
            .fold(0usize, |t, b| t.saturating_add(b));
        // Of those, what the bodies take.
        let mut bodies_used = 0usize;
        // Per model body: whether it, or a body its rounds were made on, cannot be stored.
        let any_unusable = unusable.contains(&true);
        let bad: Vec<bool> =
            if any_unusable { body_of.iter().map(|&k| with_before(k).iter().any(|b| unusable.get(*b) == Some(&true))).collect() } else { Vec::new() };
        for s in std::iter::once(last).chain(order) {
            // A state holding a body the cache cannot store exactly is not kept (see above).
            if any_unusable && required_bodies.get(s)?.iter().any(|&m| bad.get(m) == Some(&true)) {
                if s == last {
                    return None;
                }
                continue;
            }
            let (mut adds, mut new_names, mut new_sketches) = (HashMap::new(), std::collections::HashSet::new(), std::collections::HashSet::new());
            let mut records = *state_bytes.get(s)?;
            for &m in required_bodies.get(s)? {
                if kept_bodies.get(m) == Some(&false) {
                    records = records.saturating_add(*body_bytes.get(m)?);
                    let n = *names_of.get(m)?;
                    if names_used.get(n) == Some(&false) && new_names.insert(n) {
                        records = records.saturating_add(*name_bytes.get(n)?);
                    }
                    for k in with_before(*body_of.get(m)?) {
                        for &(piece, bytes) in pieces.get(k)? {
                            if !stored.contains(&piece) {
                                adds.insert(piece, bytes);
                            }
                        }
                    }
                }
            }
            for &k in state_sketches.get(s)? {
                if sketches_used.get(k) == Some(&false) && new_sketches.insert(k) {
                    records = records.saturating_add(*sketch_bytes.get(k)?);
                }
            }
            let added = adds.values().fold(0usize, |t, b| t.saturating_add(*b));
            let (total, bodies) = (used.saturating_add(records).saturating_add(added), bodies_used.saturating_add(added));
            if (total > budget || bodies > body_budget) && s != last {
                continue;
            }
            (used, bodies_used) = (total, bodies);
            stored.extend(adds.into_keys());
            for &m in required_bodies.get(s)? {
                *kept_bodies.get_mut(m)? = true;
            }
            for n in new_names {
                *names_used.get_mut(n)? = true;
            }
            for k in new_sketches {
                *sketches_used.get_mut(k)? = true;
            }
            *keep.get_mut(s)? = true;
        }
        // What the states kept refer to, numbered again in the order it had.
        let mut kernel_used = vec![false; self.bodies.len()];
        for m in (0..model_bodies.len()).filter(|m| kept_bodies.get(*m) == Some(&true)) {
            for k in with_before(*body_of.get(m)?) {
                *kernel_used.get_mut(k)? = true;
            }
        }
        let renumber = |used: &[bool]| -> Vec<Option<usize>> {
            let mut next = 0;
            used.iter()
                .map(|&u| {
                    u.then(|| {
                        next += 1;
                        next - 1
                    })
                })
                .collect()
        };
        let (new_body, new_kernel, new_names) = (renumber(&kept_bodies), renumber(&kernel_used), renumber(&names_used));
        let (new_sketch, new_state) = (renumber(&sketches_used), renumber(&keep));
        let new = |map: &[Option<usize>], i: usize| map.get(i).copied().flatten();
        let kept_of = |list: &[Json], used: &[bool]| list.iter().zip(used).filter(|(_, u)| **u).map(|(v, _)| v.clone()).collect::<Vec<_>>();
        let mut out_states = Vec::new();
        for (s, st) in states.iter().enumerate().filter(|(s, _)| keep.get(*s) == Some(&true)) {
            let bodies = required_bodies.get(s)?.iter().take(*visible.get(s)?).map(|m| new(&new_body, *m)).collect::<Option<Vec<_>>>()?;
            let sketches = state_sketches.get(s)?.iter().map(|i| new(&new_sketch, *i)).collect::<Option<Vec<_>>>()?;
            let mut st = st.clone();
            let o = st.as_object_mut()?;
            for member in o.get_mut("frame_members").and_then(Json::as_array_mut).into_iter().flatten() {
                if let Some(stock) = member.get_mut("joint_stock") {
                    *stock = json!(new(&new_body, at(Some(stock), model_bodies.len())?)?);
                }
            }
            o.insert("bodies".into(), json!(runs(&bodies)));
            o.insert("sketches".into(), json!(runs(&sketches)));
            out_states.push(st);
        }
        let mut out_bodies = Vec::new();
        for (m, r) in model_bodies.iter().enumerate().filter(|(m, _)| kept_bodies.get(*m) == Some(&true)) {
            let (body, named) = (new(&new_kernel, *body_of.get(m)?)?, new(&new_names, at(r.get("names"), names.len())?)?);
            let mut r = r.clone();
            let o = r.as_object_mut()?;
            o.insert("body".into(), json!(body));
            o.insert("names".into(), json!(named));
            out_bodies.push(r);
        }
        let mut out_features = Vec::with_capacity(features.len());
        for f in features {
            let state = match f.get("state") {
                Some(v) => new(&new_state, at(Some(v), states.len())?),
                None if f.get("errored").and_then(Json::as_bool) == Some(true) => None,
                None => return None,
            };
            let mut f = f.clone();
            let o = f.as_object_mut()?;
            match state {
                Some(s) => o.insert("state".into(), json!(s)),
                None => o.remove("state"),
            };
            out_features.push(f);
        }
        let mut out_rounds = Vec::new();
        for r in rounds {
            let Some(body) = new(&new_kernel, at(r.get("body"), self.bodies.len())?) else { continue };
            let before = new(&new_kernel, at(r.get("before"), self.bodies.len())?)?;
            let mut r = r.clone();
            let o = r.as_object_mut()?;
            o.insert("body".into(), json!(body));
            o.insert("before".into(), json!(before));
            out_rounds.push(r);
        }
        let mut records = moved([
            ("features", Json::Array(out_features)),
            ("states", Json::Array(out_states)),
            ("model_bodies", Json::Array(out_bodies)),
            ("names", Json::Array(kept_of(names.as_slice(), &names_used))),
            ("sketches", Json::Array(kept_of(sketches.as_slice(), &sketches_used))),
            ("threads", Json::Array(threads)),
            ("rounds", Json::Array(out_rounds)),
            ("sketch_key_sets", Json::Array(key_sets)),
            ("named_faces", Json::Array(named_faces)),
        ]);
        if let (Some(_), Some(out)) = (self.records.get("surface_sheets"), records.as_object_mut()) {
            out.insert("surface_sheets".into(), Json::Array(surface_sheets));
        }
        if let (Some(_), Some(out)) = (self.records.get("feature_bodies"), records.as_object_mut()) {
            out.insert("feature_bodies".into(), Json::Array(feature_bodies));
        }
        if let (Some(_), Some(out)) = (self.records.get("feature_notes"), records.as_object_mut()) {
            out.insert("feature_notes".into(), Json::Array(feature_notes));
        }
        // The check mode the results were evaluated under, as the model records it (a model
        // that records none stays without one: adopting it is refused either way).
        if let (Some(validation), Some(out)) = (self.records.get("validation"), records.as_object_mut()) {
            out.insert("validation".into(), validation.clone());
        }
        if let (Some(heal), Some(out)) = (self.records.get("tolerance_heal"), records.as_object_mut()) {
            out.insert("tolerance_heal".into(), heal.clone());
        }
        if let (Some(heals), Some(out)) = (self.records.get("import_heals"), records.as_object_mut()) {
            out.insert("import_heals".into(), heals.clone());
        }
        if let Some(version) = self.records.get("rim_anchor_records") {
            records["rim_anchor_records"] = version.clone();
        }
        if let Some(version) = self.records.get("round_member_records") {
            records["round_member_records"] = version.clone();
        }
        if let Some(version) = self.records.get("body_origin_records") {
            records["body_origin_records"] = version.clone();
        }
        if let Some(version) = self.records.get("tapped_thread_records") {
            records["tapped_thread_records"] = version.clone();
        }
        if let Some(version) = self.records.get("rib_growth_records") {
            records["rib_growth_records"] = version.clone();
        }
        if let Some(version) = self.records.get("rib_new_body_records") {
            records["rib_new_body_records"] = version.clone();
        }
        if let Some(version) = self.records.get("rib_draft_records") {
            records["rib_draft_records"] = version.clone();
        }
        if let Some(kinds) = self.records.get("own_distances") {
            records["own_distances"] = kinds.clone();
        }
        if let Some(version) = self.records.get("move_records") {
            records["move_records"] = version.clone();
        }
        if let (Some(fp), Some(out)) = (self.records.get("doc_fingerprint"), records.as_object_mut()) {
            out.insert("doc_fingerprint".into(), fp.clone());
        }
        if self.is_unchecked() {
            records["unchecked"] = json!(true);
        }
        let kept: Vec<usize> = (0..self.bodies.len()).filter(|i| kernel_used.get(*i) == Some(&true)).collect();
        let bodies = kept.iter().filter_map(|i| self.bodies.get(*i).cloned()).collect();
        Some((SavedModel { records, bodies }, kept, used))
    }
}

impl Model {
    /// A model that only shows `state`, the final state of a model another build computed for
    /// `doc` (a stale model cache, whose per-feature results this build cannot take): every
    /// feature has that state as its result, and none was evaluated here. For a design that is
    /// only looked at while this build evaluates it: it is never current, so a save keeps
    /// nothing of it ([`Model::saved_now`]), and it is never evaluated ([`Model::evaluate`]).
    pub fn showing(doc: &Document, state: Arc<ModelState>) -> Model {
        let results = doc
            .features
            .iter()
            .map(|f| FeatureResult {
                id: f.id,
                name: f.name.clone(),
                error: None,
                error_code: None,
                failed_itself: false,
                internal: false,
                warning: None,
                unsettled_warning: None,
                import_report: None,
                repair: None,
                lost_projections: None,
                refused_faces: None,
                tries_cut: false,
                ms: 0.0,
                skipped: false,
                stale: false,
                fingerprint: 0,
                results: None,
                unkept: false,
                unkept_error: false,
                state: state.clone(),
                unchecked: None,
                unretried: false,
                size_unsearched: false,
                charged: false,
            })
            .collect();
        Model { results, shown_only: true, ..Model::default() }
    }

    /// Whether this model only shows another build's state ([`Model::showing`]).
    pub fn is_shown_only(&self) -> bool {
        self.shown_only
    }

    /// The model a design file kept for `doc` ([`Model::saved`]), taken as `doc`'s evaluation:
    /// every feature's result as saved, nothing evaluated but the features whose state the file
    /// did not keep ([`SavedModel::thinned`]), under the check mode it was evaluated in
    /// ([`Model::validation`]). Refused (an error) unless every feature's fingerprint is the one
    /// `doc` gives it now, and every record is well formed.
    pub fn adopt(doc: &Document, saved: &SavedModel) -> Result<Model> {
        Self::adopt_inner(doc, saved, true, false)
    }

    /// Whether the sheets of this model may have no place around the rim to name their edges by,
    /// as those another build kept without one ([`Model::adopt_from_another_build`]). A pick of
    /// their edges has a number until the design is evaluated from nothing or opened again.
    pub fn lacks_rim_anchors(&self) -> bool {
        self.rim_anchors_missing
    }

    /// [`Model::adopt`] of the model another build computed for exactly this document (the
    /// cache's own key holds the document's bytes): its fingerprints are that build's way of
    /// writing the same features (a field added since, a hash worked out otherwise), so they are
    /// not asked to match; each feature takes the fingerprint this build gives it, so later
    /// evaluations reuse its result. Whether this build computes the same results is the
    /// rebuild's to find out, not the fingerprint's. Refused unless the features are the same
    /// ones, in the same order, and every record is well formed. A sheet feature that could
    /// have cleared a flat-pattern warning must also match before the model is editable.
    pub fn adopt_from_another_build(doc: &Document, saved: &SavedModel) -> Result<Model> {
        Self::adopt_inner(doc, saved, false, false)
    }

    /// Recover the saved bodies of a linked part whose rebuild failed. The link reads
    /// the final solids and the real feature errors, never the source's flat patterns.
    /// Keep this model out of the editable cache, even if its feature keys match.
    pub fn adopt_for_link_recovery(doc: &Document, saved: &SavedModel) -> Result<Model> {
        let mut model = Self::adopt_inner(doc, saved, false, true)?;
        model.shown_only = true;
        Ok(model)
    }

    /// [`Model::adopt`] for read-only consumers (such as linked-design loading) that only read
    /// the final state ([`Model::state`]) and feature errors/metadata.
    ///
    /// When `saved` is a thinned model cache whose final active state is kept and every
    /// soundness precondition holds (no errored or posed features, no active rollback, no
    /// capture-position timeline, no driven parameters, no unsettled sheet picks, every
    /// feature's `skipped` flag matches `doc`, and `doc_fingerprint` proves no feature,
    /// parameter, placement, import or saved feature fingerprint changed), the final state is
    /// adopted directly without calling [`Model::evaluate`] to reconstruct omitted intermediate
    /// states (#27286). Whenever any precondition does not hold, this falls back cleanly to the
    /// full [`Model::adopt`] re-evaluation path.
    pub fn adopt_final_only(doc: &Document, saved: &SavedModel) -> Result<Model> {
        Self::adopt_inner(doc, saved, true, true)
    }

    /// [`Model::adopt`] that never evaluates: refused (an error) where `adopt` would evaluate a
    /// feature again, because the model left its state out or it is posed otherwise than `doc`
    /// poses it. For a model another instance evaluated for exactly `doc` and sent whole (the web
    /// app's worker, `solidcraft_engine::browser_ahead`): the page that takes it must not do the
    /// evaluation it sent away, and evaluates the command itself instead.
    pub fn adopt_whole(doc: &Document, saved: &SavedModel) -> Result<Model> {
        Self::adopt_with(doc, saved, true, false, false)
    }

    fn adopt_inner(doc: &Document, saved: &SavedModel, fingerprints_match: bool, final_only: bool) -> Result<Model> {
        Self::adopt_with(doc, saved, fingerprints_match, final_only, true)
    }

    /// [`Model::adopt`] on the design's kernel ([`Document::runs_on`]).
    fn adopt_with(doc: &Document, saved: &SavedModel, fingerprints_match: bool, final_only: bool, evaluate_missing: bool) -> Result<Model> {
        doc.runs_on.run(|| Self::adopt_on_its_kernel(doc, saved, fingerprints_match, final_only, evaluate_missing))
    }

    fn adopt_on_its_kernel(doc: &Document, saved: &SavedModel, fingerprints_match: bool, final_only: bool, evaluate_missing: bool) -> Result<Model> {
        let recovering = final_only && !fingerprints_match;
        if !recovering && saved.records.get("body_origin_records").is_none() && doc.features.iter().any(|f| f.material.is_some()) {
            // An older release saved over it: its pieces and copies would be weighed as the default.
            return Err(bad("saved model: it does not say which frame its bodies come from"));
        }
        if doc.features.iter().any(|f| matches!(f.kind, FeatureKind::FrameMember { .. } | FeatureKind::FrameCope { .. }))
            && saved.records.get("round_member_records").and_then(Json::as_u64) != Some(1)
        {
            return Err(bad("saved model: member records need reevaluation"));
        }
        // Another build's model is still shown as saved while it rebuilds. An extension held by an
        // edge's number stays so meanwhile ([`Document::with_settled_sheet_picks`]).
        let rim_anchors_missing = has_rim_source(doc) && saved.records.get("rim_anchor_records").and_then(Json::as_u64) != Some(rim_records(doc));
        if rim_anchors_missing && fingerprints_match {
            return Err(bad("saved model: sheet rim anchors need reevaluation"));
        }
        if !saved.supports_wall_directions(doc) {
            return Err(bad("saved model: inclined walls need reevaluation"));
        }
        if !saved.supports_rib_new_body(doc) {
            return Err(bad("saved model: separate walls need reevaluation"));
        }
        if !saved.supports_rib_draft(doc) {
            return Err(bad("saved model: drafted walls need reevaluation"));
        }
        if !saved.reads_own_distances(doc) {
            return Err(bad("saved model: distances of their own need reevaluation"));
        }
        // A model saved before a modelled tapped hole kept its thread record lists none.
        if has_modelled_tap(doc) && saved.records.get("tapped_thread_records").and_then(Json::as_u64) != Some(1) {
            return Err(bad("saved model: tapped thread records need reevaluation"));
        }
        // A model saved without the Moves' records (#32379), by an older build or another one,
        // has nothing to place later copies of earlier features by: it is evaluated again. Only
        // a design with a Mirror or Pattern of features after an in-place Move reads them; every
        // other design is adopted as before. A model of another build is still shown as saved:
        // the rebuild beside it evaluates the Moves again and says which bodies came out
        // differently.
        if fingerprints_match && has_move_read_by_copier(doc) && saved.records.get("move_records").and_then(Json::as_u64) != Some(1) {
            return Err(bad("saved model: Move records need reevaluation"));
        }
        let mut states = saved.states()?;
        // A saved/thinned stock marker proves only record presence, not eligibility. Inspect
        // the originating feature before any retained certificate can be used for an export.
        if states
            .iter()
            .flat_map(|state| &state.bodies)
            .any(|body| body.round_member.is_some() && !doc.feature(body.feature).is_some_and(|f| crate::frame_cope::stock_eligible(&f.kind)))
        {
            return Err(bad("saved model: finished frame stock records need reevaluation"));
        }
        let frame_bodies = Arc::new(std::sync::Mutex::new(FrameBodies::default()));
        for state in &mut states {
            Arc::make_mut(state).frame_bodies = Arc::downgrade(&frame_bodies);
        }
        // A model saved before a link kept its fast blend faces has no unchecked list. Opening
        // it with Certify geometry off names those blend faces, so a later join takes their
        // stated bounds. A certified design is left as it was saved.
        if kernel::rigor::for_design(doc.certify_geometry) == kernel::rigor::Rigor::Fast {
            kernel::with_rigor(kernel::rigor::Rigor::Fast, || {
                let mut together = Together::default();
                for state in &mut states {
                    let named = |body: &mut ModelBody| body.body = kernel::rigor::with_fast_blend_faces(body.body.clone());
                    Arc::make_mut(state).bodies.change_together(&mut together, |_| true, named);
                }
            });
        }
        let records = &saved.records;
        let index = |v: Option<&Json>, len: usize| {
            v.and_then(Json::as_u64).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < len).ok_or_else(|| bad("saved model: index"))
        };
        let text =
            |v: Option<&Json>| v.and_then(Json::as_str).filter(|s| s.len() <= MAX_TEXT).map(str::to_owned).ok_or_else(|| bad("saved model: text"));
        let features = records.get("features").and_then(Json::as_array).ok_or_else(|| bad("saved model: features"))?;
        let validation =
            records.get("validation").and_then(Json::as_str).and_then(kernel::Validation::parse).ok_or_else(|| bad("saved model: validation"))?;
        if features.len() != doc.features.len() {
            return Err(bad("saved model: features"));
        }
        let (vals, param_errors) = evaluation_values(doc);
        // As `evaluate` digests the context under the mode, so the next evaluation reuses these.
        // And under the tolerance heal preference it was evaluated with (on when not recorded).
        let heal = records.get("tolerance_heal").and_then(Json::as_bool).unwrap_or(true);
        let mut import_digests = ImportDigests::of(doc, &ImportDigests::default(), heal);
        if let Some(heals) = records.get("import_heals") {
            let entries = heals.as_array().filter(|l| l.len() <= MAX_ITEMS).ok_or_else(|| bad("saved model: import heals"))?;
            for entry in entries {
                let pair = entry.as_array().filter(|p| p.len() == 2).ok_or_else(|| bad("saved model: import heals"))?;
                let id = pair.first().and_then(Json::as_u64).ok_or_else(|| bad("saved model: import heals"))?;
                let digest = unhex(pair.get(1).unwrap_or(&Json::Null))?;
                if digest == 0 {
                    return Err(bad("saved model: import heals"));
                }
                if heal && let Some((_, step_digest, _)) = import_digests.steps.get(&id) {
                    import_digests.heals.insert(id, (*step_digest, ImportHeal::Digest(digest)));
                }
            }
        }
        let marker = doc.marker.unwrap_or(usize::MAX);
        let constructions = super::construction_indices(doc);
        let build = build_digest(kernel::rigor::for_design(doc.certify_geometry));
        let ctx = context_digest(doc, &vals) ^ validation_digest(validation) ^ heal_digest(heal) ^ build;
        let shared = shared_context_digest(doc, &vals) ^ validation_digest(validation) ^ heal_digest(heal) ^ build;
        let origin_frames = states.first().map(|s| s.origin_frames.clone()).unwrap_or_default();
        let empty = Arc::new(ModelState { origin_frames, ..ModelState::default() });
        let mut before = empty.clone();
        // The rows of its bodies.
        let mut along = super::along::Along::default();
        // Whether `before` is the state before the feature: one the file left out only stands in.
        let mut exact = true;
        let mut prev = 0;
        let mut results = Vec::with_capacity(features.len());
        let mut construction = HashMap::new();
        let mut constructed = Together::default();
        let mut prepared_states = std::collections::HashSet::new();
        let mut known_feature_bodies = SharedMap::new();
        // The pose-only features saved at the pose `doc` gives them: their results stand.
        let mut poses = HashMap::new();
        let mut stepper = super::CaptureStepper::new(doc, &vals);
        let mut resolved_joints = std::collections::BTreeMap::new();
        // Populate the evaluation cache in pass 1 while every state is kept and unposed, avoiding
        // a second full timeline/capture-step walk when `unkept == 0 && !posed`. A record without
        // its state (left out by a thinned file, or a failure saved without it) is a feature left
        // unkept below, which drops this cache: then none is filled, the results being cached
        // after the evaluation (or not at all when the final state alone is taken).
        let any_unkept =
            features.iter().any(|r| r.get("state").is_none() || (r.get("errored").and_then(Json::as_bool) == Some(true) && r.get("error").is_none()));
        let mut pass1_cache = (!any_unkept).then(EvalCache::default);
        let feature_components = super::FeatureComponents::new(doc);
        let component_digests = super::ComponentDigests::of(doc);
        let mut pass1_component_keys = HashMap::new();
        // The rows stored in the first pass's cache, with their keys: charged below, once every
        // row is stored, if that cache becomes the model's and still holds them (#34422 review).
        let mut pass1_held = Vec::new();
        let mut any_errored = false;
        let mut skipped_matches_doc = true;
        for (i, (f, r)) in doc.features.iter().zip(features).enumerate() {
            if let Some(s) = stepper.as_mut() {
                s.flush_for_feature(f, &before);
            }
            let eval_doc = stepper.as_ref().map_or(doc, super::CaptureStepper::doc);
            let saved = unhex(r.get("fingerprint").unwrap_or(&Json::Null))?;
            // A fingerprint reads the state before its feature (where the bodies it takes lie).
            // After a state the file left out, the saved one is taken: `evaluate` works that state
            // out, checks the fingerprints after it, and evaluates again from one that differs.
            prev = if exact {
                chain_fingerprint(eval_doc, &vals, f, prev, i >= marker, &import_digests, Some(&before), &constructions, &feature_components)
            } else {
                saved
            };
            // An editable model can export a DXF before the background rebuild finishes.
            // An old sheet feature may have cleared a different sheet's export warning.
            // Only a read-only link recovering another build's solids needs no such check.
            if r.get("id").and_then(Json::as_u64) != Some(f.id)
                || (saved != prev && (fingerprints_match || (!final_only && i < marker && super::sheet_after_unsupported_edit(f, &before))))
            {
                return Err(bad("saved model: the document changed"));
            }
            let ms = r.get("ms").and_then(Json::as_f64).filter(|ms| ms.is_finite()).ok_or_else(|| bad("saved model: time"))?;
            // A file without room for every state keeps some features without one (#3220). A
            // failing feature is saved with its error and the state it left, and is taken as it
            // failed; one saved without them (a kernel panic, a repair's report, or a state a
            // thinned file left out) is evaluated again (#18815).
            let errored = match r.get("errored") {
                None => false,
                Some(v) => v.as_bool().ok_or_else(|| bad("saved model: errored"))?,
            };
            any_errored |= errored;
            let mut state = r.get("state").map(|s| index(Some(s), states.len())).transpose()?;
            let error = r.get("error").map(|e| text(Some(e))).transpose()?;
            if errored != error.is_some() && (!errored || state.is_some()) {
                return Err(bad("saved model: errored"));
            }
            let error_code = match r.get("error_code") {
                Some(_) if !errored => return Err(bad("saved model: error code")),
                Some(v) => Some(serde_json::from_value::<kernel::ErrorCode>(v.clone()).map_err(|_| bad("saved model: error code"))?),
                None => None,
            };
            // Its error without its state, or its state without its error: evaluated again.
            let failed = errored && error.is_some() && state.is_some();
            if errored && !failed {
                state = None;
            }
            let skipped = r.get("skipped").and_then(Json::as_bool).ok_or_else(|| bad("saved model: skipped"))?;
            let mut prepared_now = false;
            if let Some(at) = state
                && prepared_states.insert(at)
            {
                prepared_now = true;
                let original = crate::naming::makes_body_alone(&f.kind);
                let current = states.get_mut(at).ok_or_else(|| bad("saved model: state"))?;
                // Each state is prepared before its first shared clone. Record and NameCell
                // identity prove this is still the original geometry and its exact names.
                let key = |body: &ModelBody| (body.body.solid_id(), body.names.id());
                if original {
                    let made = current.bodies.iter().filter(|body| body.feature == f.id && before.body(&body.name).is_none());
                    construction.extend(made.map(|body| (key(body), f.id)));
                }
                let made_by = |body: &ModelBody| construction.get(&key(body)).copied();
                Arc::make_mut(current).bodies.change_together(
                    &mut constructed,
                    |body| body.names.cached_construction != made_by(body),
                    |body| body.names.cached_construction = made_by(body),
                );
                if !skipped && !errored && exact {
                    sync_adopted_feature_bodies(f, &before, &mut known_feature_bodies, current);
                }
            }
            // A state saved before its feature's kind named its family (`required_family`) is not
            // known to be this build's result: never taken as this build's own. Another build's
            // model, taken only to show at once, keeps it.
            if fingerprints_match && state.is_some() && lacks_required_family(r, required_family(&f.kind, &vals)) {
                return Err(bad("saved model: results saved before their family was numbered need reevaluation"));
            }
            let mut state = state.map(|at| states.get(at).cloned().ok_or_else(|| bad("saved model: state"))).transpose()?;
            if !prepared_now
                && !skipped
                && !errored
                && exact
                && let Some(st) = state.as_mut()
            {
                sync_adopted_feature_bodies(f, &before, &mut known_feature_bodies, st);
            }
            if exact
                && pose_only(f)
                && let Some(pose) = r.get("pose").map(unhex).transpose()?
                && pose == placement_digest(eval_doc, f, Some(&before), &feature_components)
            {
                poses.insert(f.id, pose);
            }
            let mut result = FeatureResult {
                id: f.id,
                name: f.name.clone(),
                error: error.filter(|_| failed),
                error_code: error_code.filter(|_| failed),
                failed_itself: failed && r.get("failed_itself").and_then(Json::as_bool).unwrap_or(false),
                internal: false,
                warning: r.get("warning").map(|w| text(Some(w))).transpose()?,
                unsettled_warning: None,
                import_report: r
                    .get("import_report")
                    .map(|v| serde_json::from_value::<kernel::ImportReport>(v.clone()).map(Arc::new).map_err(|_| bad("saved model: import report")))
                    .transpose()?,
                repair: None,
                lost_projections: match r.get("lost_projections") {
                    Some(_) if !failed => return Err(bad("saved model: lost projections")),
                    Some(v) => Some(Arc::new(lost_from(v)?)),
                    None => None,
                },
                refused_faces: None,
                tries_cut: false,
                ms,
                skipped,
                stale: false,
                fingerprint: prev,
                results: saved_results(r, required_family(&f.kind, &vals)),
                unkept: state.is_none(),
                unkept_error: errored && !failed,
                state: state.unwrap_or_else(|| before.clone()),
                unchecked: None,
                unretried: false,
                size_unsearched: false,
                charged: false,
            };
            skipped_matches_doc &= result.skipped == (f.suppressed || i >= marker);
            // A model saved before every member laid along lines was recorded (#4003), jointed ones
            // and pieces of split lines included, needs reevaluation for trims. Path bodies
            // intentionally emit no such record.
            if !result.skipped
                && !result.unkept
                && result.error.is_none()
                && super::frame_member::needs_trim_records(&result.state, &f.kind)?
                && result
                    .state
                    .bodies
                    .iter()
                    .any(|b| b.feature == f.id && !result.state.frame_members.iter().any(|m| m.feature == f.id && m.body == b.name))
            {
                return Err(bad("saved model: frame members"));
            }
            if !result.skipped && !result.unkept && result.error.is_none() {
                result.warning = crate::eval::with_missing_glyph_notes(eval_doc, result.warning.take(), f, &result.state);
            }
            if result.unkept || (!result.skipped && pose_only(f) && !poses.contains_key(&f.id)) {
                pass1_cache = None;
            }
            if !result.skipped {
                if !pose_only(f)
                    && let Some(cache) = pass1_cache.as_mut()
                {
                    let (reached, held) = cache_adopted_result(
                        cache,
                        eval_doc,
                        &vals,
                        f,
                        &result,
                        ctx,
                        shared,
                        &before,
                        &mut along,
                        &import_digests,
                        &constructions,
                        &component_digests,
                        &feature_components,
                    );
                    if let Some(k) = held {
                        pass1_held.push((results.len(), k));
                    }
                    pass1_component_keys.insert(f.id, reached);
                }
                // An errored feature leaves `before` unchanged, so `exact` stays intact for
                // verifying fingerprints and pose-only features after it (#18815).
                if !result.unkept {
                    exact = true;
                } else if !result.unkept_error {
                    exact = false;
                }
                let prev_state = before;
                before = result.state.clone();
                if result.error.is_none()
                    && !result.unkept_error
                    && i < marker
                    && !f.suppressed
                    && let Some(s) = stepper.as_mut()
                {
                    s.advance(&mut resolved_joints, &vals, f, &prev_state, &before);
                }
            }
            results.push(result);
        }
        // The retained-outline notes as the model is now, whatever the file kept (an older one
        // has none; a sketch may have been renamed since).
        // A failing feature's warning is as it failed: evaluating adds no notes to it either.
        for (f, r) in doc.features.iter().zip(results.iter_mut()).filter(|(_, r)| !r.skipped && !r.unkept && r.error.is_none()) {
            r.warning = crate::eval::with_retained_notes(doc, r.warning.take(), f, &r.state);
            // A Cell Grid saved up to 0.64.0 kept its size note as a warning (#32143).
            if matches!(f.kind, crate::FeatureKind::CellGrid { .. }) {
                r.warning = crate::eval::without_slow_cut_note(r.warning.take());
            }
        }
        let has_capture_position = stepper.is_some();
        let resolved_occurrences = stepper.map(|s| s.into_resolved_occurrences(&before)).unwrap_or_default();
        let unkept = results.iter().filter(|r| r.unkept).count();
        // A pose-only feature's fingerprint leaves its pose out, so its saved result may be from
        // another pose than `doc`'s: evaluated again, with what reads none of it kept (#12139).
        // One saved with the pose `doc` gives it is `doc`'s result as it is.
        let posed = doc.features.iter().zip(&results).any(|(f, r)| !r.skipped && pose_only(f) && !poses.contains_key(&f.id));
        let skip_unkept_eval = final_only
            && fingerprints_match
            && unkept > 0
            && !posed
            && !any_errored
            && doc.marker.is_none_or(|m| m >= doc.features.len())
            && !has_capture_position
            && !doc.has_driven_params()
            && !has_unsettled_sheet_feature(doc)
            && skipped_matches_doc
            && final_state_kept(&results)
            && doc_fingerprint_matches(records, doc, &vals, &import_digests, ctx, &results);
        let mut model = Model {
            results,
            param_errors,
            empty,
            import_digests,
            context: ctx,
            build_at: build,
            frame_bodies,
            validation,
            heal_off: !heal,
            resolved_occurrences,
            resolved_joints,
            poses,
            rim_anchors_missing,
            ..Model::default()
        };
        if !evaluate_missing && !skip_unkept_eval && (unkept > 0 || posed) {
            return Err(bad("saved model: features need evaluating again"));
        }
        // A file may hold results from before the design recorded a body in another component
        // (#33535). Opening shows the saved model as it is and evaluates nothing for that: the
        // records it was stamped from stay unknown, so the next evaluation checks every kept
        // state and evaluates again from the first stale one. Only the states the file did not
        // keep are evaluated here, as before, the kept ones taken as they stand. None of the
        // stale model goes into the cache as what these inputs give.
        model.stamped_records = model.stamps_hold(doc).then(|| doc.body_components.clone());
        let stale = model.stamped_records.is_none();
        // The adopted rows were charged to the first pass's cache: when it is not the model's, no
        // row's state is held there (#34422 review).
        if skip_unkept_eval || unkept > 0 || posed || stale {
            for r in &mut model.results {
                r.charged = false;
            }
        }
        if skip_unkept_eval {
            drop(pass1_cache);
            log::info!(
                "the saved model kept the final state ({} of {} features kept): adopting final state without evaluating omitted intermediate states",
                model.results.len().saturating_sub(unkept),
                model.results.len()
            );
        } else if unkept > 0 || posed {
            drop(pass1_cache);
            // The features whose state the file did not keep, each evaluated again from the state
            // before it: nothing else in the model is missing then. A stale model's kept states
            // are taken as they stand for this, so that only the missing ones are evaluated; the
            // next evaluation checks them all again.
            if stale {
                model.stamped_records = Some(doc.body_components.clone());
            }
            // A failure the file kept stands only on the key of the components it reached, worked
            // out here from the state it left, the one it failed on. Without it the failure would
            // be evaluated again, and with it every kept feature after it (#37085).
            let failures = doc.features.iter().zip(&model.results).filter(|(_, r)| !r.unkept && r.error.is_some());
            let mut rows = super::along::Along::default();
            let keys = failures.map(|(f, r)| {
                let along = rows.at(&r.state, &doc.body_components);
                (f.id, component_digests.reachable_digest(f, &r.state, along))
            });
            model.component_keys = keys.collect();
            model.evaluate(doc);
            // Backfill `feature_bodies` on any reused saved states that followed an omitted state
            // in a thinned file written before `feature_bodies` was saved.
            {
                let mut before = model.empty.clone();
                let mut known = SharedMap::new();
                for (f, r) in doc.features.iter().zip(&mut model.results) {
                    if !r.skipped {
                        if r.error.is_none() {
                            sync_adopted_feature_bodies(f, &before, &mut known, &mut r.state);
                        }
                        before = r.state.clone();
                    }
                }
            }
            if stale {
                model.stamped_records = None;
            }
            log::info!(
                "the saved model kept the states of {} of {} features: {} evaluated again",
                model.results.len().saturating_sub(unkept),
                model.results.len(),
                model.last_recomputed
            );
            // Each result where an evaluation would have put it, so an edit undone (or set back)
            // finds it again rather than evaluating the feature anew.
            let mut before = model.empty.clone();
            let mut along = super::along::Along::default();
            let mut cache_stepper = super::CaptureStepper::new(doc, &vals);
            let mut cache_joints = std::collections::BTreeMap::new();
            // A stale model's results are not what these inputs give: none goes into the cache.
            let mut stored_rows = Vec::new();
            if let (false, Ok(mut cache)) = (stale, model.cache.lock()) {
                for (i, (f, r)) in doc.features.iter().zip(&model.results).enumerate().filter(|(_, (_, r))| !r.skipped && r.error.is_none()) {
                    if let Some(s) = cache_stepper.as_mut() {
                        s.flush_for_feature(f, &before);
                    }
                    let eval_doc = cache_stepper.as_ref().map_or(doc, super::CaptureStepper::doc);
                    // A pose-only feature's fingerprint leaves its pose out, so its saved result may be
                    // from another pose than `doc`'s: it is no result for `doc`'s key (#12139).
                    if !pose_only(f) {
                        let (reached, held) = cache_adopted_result(
                            &mut cache,
                            eval_doc,
                            &vals,
                            f,
                            &model.repaired_imports.as_read(r),
                            ctx,
                            shared,
                            &before,
                            &mut along,
                            &model.import_digests,
                            &constructions,
                            &component_digests,
                            &feature_components,
                        );
                        if let Some(k) = held {
                            stored_rows.push((i, k));
                        }
                        model.component_keys.insert(f.id, reached);
                    }
                    let prev_state = before;
                    before = r.state.clone();
                    if i < marker
                        && !f.suppressed
                        && let Some(s) = cache_stepper.as_mut()
                    {
                        s.advance(&mut cache_joints, &vals, f, &prev_state, &before);
                    }
                }
                // A row a later, larger one pushed out of the cache again is not held there: it
                // stays for the next checkpoint to charge (#34422 review).
                cache.keep_rows_still_held(&mut stored_rows, |i| model.results.get(i).map(|r| &r.state));
            }
            // The rows stored here are charged now: when the tail the evaluation above left is
            // resumed, its next checkpoint charges from the last of them, not from the state
            // charged before the reused rows, which would charge their bodies again (#34422
            // review). Rows stored nowhere stay after it, so that checkpoint charges them.
            // A later row the evaluation above already charged (a pose-only feature the rows stored
            // here leave out) stays the baseline: the latest charged state in chain order (#34422
            // review).
            let last_stored = stored_rows.last().and_then(|&(i, _)| model.results.get(i).map(|r| (i, r.state.clone())));
            if let (Some((i, state)), Some(tail)) = (last_stored, model.tail.as_mut().map(Arc::make_mut)) {
                let charged_at = model.results.iter().rposition(|r| Arc::ptr_eq(&r.state, &tail.charged));
                if charged_at.is_none_or(|c| c < i) {
                    tail.charged = state;
                }
            }
            for (i, _) in stored_rows {
                if let Some(r) = model.results.get_mut(i) {
                    r.charged = true;
                }
            }
        } else if let Some(cache) = pass1_cache.filter(|_| !stale) {
            // Charged only while this cache still holds them once every row is stored: a later,
            // larger row can push an earlier one out again (#34422 review).
            cache.keep_rows_still_held(&mut pass1_held, |i| model.results.get(i).map(|r| &r.state));
            for (i, _) in pass1_held {
                if let Some(r) = model.results.get_mut(i) {
                    r.charged = true;
                }
            }
            model.cache = Arc::new(std::sync::Mutex::new(cache));
            model.component_keys = pass1_component_keys;
        }
        // (the file keeps each warning as its feature gave it)
        model.settle_cavity_notes();
        model.leave_out_repaired_imports(doc);
        // Last, with the bodies each feature made filled in above.
        crate::eval::note_loose_letters(doc, &mut model.results);
        crate::eval::note_left_behind(doc, &mut model.results);
        Ok(model)
    }
}

/// Fill missing `feature_bodies` entries on an adopted saved state from `before` -> `state` so
/// designs saved before `feature_bodies` existed resolve modifying features (Combine, Fillet,
/// Shell, Move, etc.) immediately without waiting for an upstream rebuild.
fn sync_adopted_feature_bodies(f: &Feature, before: &ModelState, known: &mut SharedMap<u64, Arc<[String]>>, state: &mut Arc<ModelState>) {
    if let Some(saved) = state.feature_bodies.get(&f.id) {
        known.insert(f.id, saved.clone());
    } else {
        let touched = super::derive_feature_bodies(f, before, state);
        if touched.is_empty() {
            known.remove(&f.id);
        } else {
            known.insert(f.id, touched.into());
        }
    }
    let needs_update = known.keys().any(|fid| !state.feature_bodies.contains_key(fid));
    if needs_update {
        // The records known so far, which the states share, with what this state says otherwise.
        let mut all = known.clone();
        for (fid, names) in state.feature_bodies.iter().filter(|(fid, names)| known.get(fid) != Some(names)) {
            all.insert(*fid, names.clone());
        }
        Arc::make_mut(state).feature_bodies = all;
    }
}

/// State-independent digest of every input that can change a document's evaluation, chained with
/// each feature's saved fingerprint. Written by [`Model::saved_now`] and preserved by
/// [`SavedModel::thinned_without`], so [`Model::adopt_final_only`] can prove that no feature,
/// parameter, placement, import or saved feature fingerprint changed even after an omitted
/// intermediate state.
fn doc_evaluation_digest(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    import_digests: &ImportDigests,
    ctx: u64,
    feature_fingerprints: impl Iterator<Item = u64>,
) -> u64 {
    let marker = doc.marker.unwrap_or(usize::MAX);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ctx.hash(&mut h);
    doc.marker.hash(&mut h);
    doc.reserved_body_names.hash(&mut h);
    doc.components.len().hash(&mut h);
    for c in &doc.components {
        hash_eval_component(c, &mut h);
    }
    doc.occurrences.len().hash(&mut h);
    for o in &doc.occurrences {
        (o.id, o.component, o.parent, &o.name).hash(&mut h);
        for row in &o.transform {
            for x in row {
                x.to_bits().hash(&mut h);
            }
        }
    }
    serde_json::to_string(&doc.body_offsets).unwrap_or_default().hash(&mut h);
    doc.features.len().hash(&mut h);
    let mut prev_static = 0u64;
    for (i, (f, saved_fp)) in doc.features.iter().zip(feature_fingerprints).enumerate() {
        prev_static = fingerprint(doc, prev_static, f, vals, i >= marker, import_digests);
        prev_static.hash(&mut h);
        turns_digest(doc, vals, f).hash(&mut h);
        blend_suppressed_makers_digest(doc, f).hash(&mut h);
        saved_fp.hash(&mut h);
    }
    h.finish()
}

/// Whether `records` carries a `doc_fingerprint` matching `doc`, its evaluation inputs, and every
/// feature's saved fingerprint.
fn doc_fingerprint_matches(
    records: &Json,
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    import_digests: &ImportDigests,
    ctx: u64,
    results: &[FeatureResult],
) -> bool {
    let Some(saved) = records.get("doc_fingerprint").and_then(|v| unhex(v).ok()) else {
        return false;
    };
    saved == doc_evaluation_digest(doc, vals, import_digests, ctx, results.iter().map(|r| r.fingerprint))
}

/// Whether the final active (non-skipped) feature's state — and every trailing skipped feature
/// after it — is kept in the saved model, so every `unkept` feature is strictly an intermediate
/// state before the final kept state.
fn final_state_kept(results: &[FeatureResult]) -> bool {
    let Some(last_active) = results.iter().rposition(|r| !r.skipped) else {
        return false;
    };
    results.get(last_active..).is_some_and(|tail| tail.iter().all(|r| !r.unkept))
}

fn has_rim_source(doc: &Document) -> bool {
    doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Patch { sketch: Some(_), .. } | FeatureKind::SurfaceExtrude { .. }))
}

/// Which sheets of `doc`'s saved model have their place around the rim: 1 as a sketch made them, 2
/// also after a step that keeps their sides (#40636), where `doc` has one.
fn rim_records(doc: &Document) -> u64 {
    let keeps_sides = |f: &Feature| matches!(f.kind, FeatureKind::SurfaceExtend { .. } | FeatureKind::ReverseNormal { .. });
    if doc.features.iter().any(keeps_sides) { 2 } else { 1 }
}

/// Whether `doc` holds any legacy sheet feature to settle from `model.state_before(f.id)` on open:
/// a fold's or a jog's staying side or a numbered pick of an extension
/// ([`Document::with_settled_sheet_picks`]), or the sheet a feature that names no body took
/// ([`Document::with_sheet_bodies`]).
fn has_unsettled_sheet_feature(doc: &Document) -> bool {
    doc.has_unsettled_sheet_picks() || doc.features.iter().any(|f| f.sheet_by_order)
}

/// A failing sketch's lost projections as its record keeps them.
fn lost_records(lost: &[crate::LostProjection]) -> Json {
    Json::Array(
        lost.iter()
            .map(|l| json!({"link": l.link, "what": l.what, "curves": l.curves, "points": l.points, "name": l.name, "from": l.from}))
            .collect(),
    )
}

/// The family every evaluated feature of `kind` names in its tag, for work no routed kernel
/// operation marks, so a tag saved before it was named leaves it out (an empty tag holds under
/// every later build): a sketch's solve; Delete Face's face removal; Parting Draft (whose flat-back
/// path can accept already-tapered faces via `pull_side_facts` without calling `draft_faces` or
/// splitting); a sheet metal conversion,
/// which reads a modelled thread as a plain hole by deleting its faces; the surfaces, lofts,
/// meshes and repairs made by operations the router did not mark before. The evaluation adds it to
/// each such feature's tag, and a saved record of that kind whose tag leaves it out is not known
/// to hold ([`saved_results`]), so a design saved before evaluates it again once. One table for
/// every such kind: add a line here, never a check of its own.
///
/// Not covered: the sheet metal kinds (`SheetBase`, `SheetFlange`, `SheetContour`, `SheetFold`,
/// `SheetUnfold`, `SheetHem`, `SheetPerforate`, `SheetTab`, `SheetJog`, `SheetBead`) build most of
/// their geometry in `feature-sheet-metal`, which is no kernel family; their planar region
/// booleans (`planar_regions_boolean_with_history`) now mark boolean, but they have no line here,
/// so a sheet saved before is not made again. Every other kind that reached a solidcore operation
/// outside [`kernel::which`] does so through a facade now (`kernel::unrouted`, the surface
/// operations and sheets) and has its line above.
///
/// `vals` are the parameter values the feature is evaluated with: a Frame Trim needs offset only
/// when [`crate::frame::trim_offsets`] says it offsets, which reads its gap's value.
pub(super) fn required_family(kind: &FeatureKind, vals: &BTreeMap<String, Value>) -> Option<kernel::result_versions::Family> {
    use kernel::result_versions::Family;
    match kind {
        FeatureKind::Sketch { .. } => Some(Family::Sketch),
        FeatureKind::DeleteFace { .. }
        | FeatureKind::PartingDraft { .. }
        | FeatureKind::SheetConvert { .. }
        | FeatureKind::SheetSurfaceConvert { .. }
        | FeatureKind::SheetRecognize { .. } => Some(Family::Offset),
        // Surfaces and lofts made by operations the router did not mark before
        // (`kernel::unrouted`, the surface operations and sheets): tags saved then name no family.
        FeatureKind::Loft { .. }
        | FeatureKind::Form { .. }
        | FeatureKind::Patch { .. }
        | FeatureKind::Stitch { .. }
        | FeatureKind::ReverseNormal { .. }
        | FeatureKind::SurfaceExtrude { .. }
        | FeatureKind::SurfaceRevolve { .. }
        | FeatureKind::SurfaceSweep { .. }
        | FeatureKind::SurfaceLoft { .. }
        | FeatureKind::SurfaceRuled { .. }
        | FeatureKind::SurfaceBlend { .. }
        | FeatureKind::SurfaceBoundary { .. }
        | FeatureKind::SurfaceNetwork { .. }
        | FeatureKind::SurfaceFromNet { .. }
        // Its flat sheets are planar patches (`kernel::patch_region`), sewn.
        | FeatureKind::SurfaceMidsurface { .. } => Some(Family::Make),
        FeatureKind::Unstitch { .. } | FeatureKind::SurfaceUntrim { .. } | FeatureKind::SurfaceTrim { .. } | FeatureKind::Split { .. } => {
            Some(Family::Split)
        }
        // Its cut lines are each edge's offset along the face (`kernel::inset_face`).
        FeatureKind::SurfaceInset { .. } => Some(Family::Offset),
        // A join of many bodies (`union_apart`, `join_apart`) went round the router.
        FeatureKind::Combine { .. } => Some(Family::Boolean),
        // A rebuild that takes the spline's cuts from the last few kept (`change_kept`) runs no
        // operation, so a tag saved then leaves the cuts' family out.
        FeatureKind::ShaftSpline { .. } => Some(Family::Boolean),
        // The copies of a path pattern stand on the path: along a 3D sketch arc or spline they
        // follow the curve itself (the make family's `make-3d-path-exact-curves` entry), and a
        // pattern's copies are moved, not made, so no operation of the kernel tags them.
        FeatureKind::Pattern { pattern: crate::PatternKind::Path { .. }, .. } => Some(Family::Make),
        // Surface Extend moves a face's edges out along its surface (`kernel::extend_surface`).
        FeatureKind::SurfaceOffset { .. }
        | FeatureKind::SurfaceMatch { .. }
        | FeatureKind::SurfaceFair { .. }
        | FeatureKind::SurfaceRebuild { .. }
        | FeatureKind::SurfaceConvertToNurbs { .. }
        | FeatureKind::EditFace { .. }
        | FeatureKind::SurfaceMorph { .. }
        | FeatureKind::SurfaceExtend { .. } => Some(Family::Offset),
        // A Frame Trim that copes with a gap above 0 to a body or a face's surface moves it by
        // the gap (`kernel::offset_surface`, marked only since #33587): a save from before names
        // no offset, so it is made again once rather than keep a cope an offset change moved.
        // A member stop uses a plane or cylinder and needs no offset number. The same test
        // decides whether the evaluation offsets (`eval_frame_trim::trim`), and the evaluation
        // adds what this returns to the tag, so what this build saves is taken as it is. A gap
        // that does not evaluate fails the trim, whose saved failure needs no family.
        FeatureKind::FrameTrim { to, gap: Some(gap), .. } => {
            val(vals, gap, Kind::Length).is_ok_and(|gap| crate::frame::trim_offsets(to, gap)).then_some(Family::Offset)
        }
        // Meshes read and remade, and parts repaired: bodies built from records.
        FeatureKind::MeshConvert { .. } | FeatureKind::MeshReduce { .. } | FeatureKind::Repair { .. } => Some(Family::Exchange),
        _ => None,
    }
}

/// Whether the saved record `r` was evaluated (not skipped) without naming `required`: under a
/// tag that holds for this build yet leaves that family out (saved before its kind named it), or
/// with no tag at all (saved before results were tagged). A failure is saved without a tag and
/// keeps the state before it, which no family made: it does not lack one.
fn lacks_required_family(r: &Json, required: Option<kernel::result_versions::Family>) -> bool {
    let Some(family) = required else { return false };
    let skipped = r.get("skipped").and_then(Json::as_bool).unwrap_or(false);
    let errored = r.get("errored").and_then(Json::as_bool).unwrap_or(false);
    if skipped || errored {
        return false;
    }
    let Some(tag) = r.get("results") else { return true };
    let numbers: Option<Vec<(&str, u64)>> = tag.as_object().and_then(|t| t.iter().map(|(name, v)| v.as_u64().map(|v| (name.as_str(), v))).collect());
    numbers.and_then(kernel::result_versions::from_tag).is_some_and(|used| !used.has(family))
}

/// The kernel families a saved feature record's tag names, when it holds for this build
/// ([`kernel::result_versions::from_tag`]): `None` for a record without one, or another build's,
/// or one evaluated without naming `required` ([`required_family`]). A record skipped
/// (suppressed, past the marker) evaluated nothing and needs no family.
fn saved_results(r: &Json, required: Option<kernel::result_versions::Family>) -> Option<kernel::result_versions::Used> {
    let tag = r.get("results")?.as_object()?;
    let numbers: Option<Vec<(&str, u64)>> = tag.iter().map(|(name, v)| v.as_u64().map(|v| (name.as_str(), v))).collect();
    let used = kernel::result_versions::from_tag(numbers?)?;
    (!lacks_required_family(r, required)).then_some(used)
}

/// [`lost_records`] read back.
fn lost_from(v: &Json) -> Result<Vec<crate::LostProjection>> {
    let refused = || bad("saved model: lost projections");
    let text = |v: Option<&Json>| v.and_then(Json::as_str).filter(|s| s.len() <= MAX_TEXT).map(str::to_owned).ok_or_else(refused);
    let texts = |v: Option<&Json>| -> Result<Vec<String>> {
        let list = v.and_then(Json::as_array).filter(|l| l.len() <= MAX_ITEMS).ok_or_else(refused)?;
        list.iter().map(|t| text(Some(t))).collect()
    };
    let list = v.as_array().filter(|l| l.len() <= MAX_ITEMS).ok_or_else(refused)?;
    list.iter()
        .map(|l| {
            Ok(crate::LostProjection {
                link: text(l.get("link"))?,
                what: text(l.get("what"))?,
                curves: texts(l.get("curves"))?,
                points: texts(l.get("points"))?,
                name: text(l.get("name"))?,
                from: texts(l.get("from"))?,
            })
        })
        .collect()
}

/// Stores adopted row `r`'s results in `cache` under the keys an evaluation would use, and gives
/// the key reached after it, with the key its whole state is held under when the cache still
/// holds it.
#[allow(clippy::too_many_arguments)]
fn cache_adopted_result(
    cache: &mut EvalCache,
    eval_doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    r: &FeatureResult,
    ctx: u64,
    shared: u64,
    before: &Arc<ModelState>,
    along: &mut super::along::Along,
    import_digests: &ImportDigests,
    constructions: &[usize],
    component_digests: &super::ComponentDigests,
    feature_components: &super::FeatureComponents,
) -> (u64, Option<u64>) {
    // The pass's one map of the timeline: a set built for each feature mapped the whole timeline
    // again for every feature that read a body, so adopting a large design cost its features
    // squared.
    let along = along.at(before, &eval_doc.body_components);
    let start = super::Start { state: before, along, digest: before.digest_along(along) };
    let key = EvalKey::from_start(
        eval_doc,
        vals,
        f,
        r.fingerprint,
        ctx,
        shared,
        start,
        import_digests,
        constructions,
        component_digests,
        feature_components,
    );
    // A failing feature taken from the file is no result to store: its key is where it was
    // evaluated, and an evaluation finds it in the model's results.
    if r.error.is_some() {
        return (key.reached, None);
    }
    let whole = CachedEval {
        error: None,
        error_code: None,
        failed_itself: false,
        warning: crate::eval::without_retained_notes(r.whole_warning().clone()),
        import_report: r.import_report.clone(),
        repair: r.repair.clone(),
        lost_projections: None,
        refused_faces: None,
        tries_cut: false,
        ms: r.ms,
        state: r.state.clone(),
        unchecked: None,
        results: r.results,
    };
    // And what it changed, by what it read, as an evaluation keeps it: the first edit
    // after opening then evaluates only the features that read what the edit changed,
    // as every later edit does, not every feature after the edit. Features that name
    // their pieces as later features pick them are left out, as is any feature whose
    // bodies were not stamped with this key (saved by a version that keyed them
    // otherwise, or stamped by the whole model): `stamp` would work their names out
    // afresh, with no lineage to work them from. It is evaluated again instead.
    if let Some(reads) = &key.reads
        && !f.shell_piece_order
        && let Some(change) = r.state.change_from(before, f, &reads.read)
    {
        // A change that holds whatever the bodies it did not read was stamped with the
        // key without them; one saved before that key, with the other.
        let stamped = |k: &u64| change.made_bodies_stamped(*k);
        let relative = key.relative.filter(|_| change.relative().is_some()).filter(stamped);
        if let Some(k) = relative.or_else(|| Some(reads.key(f, start)).filter(stamped)) {
            let (bytes, display) = (change.retained_bytes(), change.display_units());
            cache.changes.put_with_display(k, whole.with(change), bytes, r.ms, &display);
        }
    }
    // Charged only while the cache holds it: a state worth less than every other one is dropped
    // at once, and a row no entry holds must stay for the next checkpoint to charge (#34422
    // review). The key it is held under goes back, so the caller checks again once every row is
    // stored.
    let stored = cache.states.put_with_display(key.whole, whole, r.state.retained_bytes(), r.ms, &r.state.display_units());
    (key.reached, stored.then_some(key.whole))
}

/// Whether `doc` has an in-place Move whose record a later Mirror or Pattern of features reads
/// (#32379): only such a design needs the Moves' records in its saved model.
fn has_move_read_by_copier(doc: &Document) -> bool {
    doc.features.iter().enumerate().any(|(at, f)| matches!(f.kind, FeatureKind::Move { copy: false, .. }) && crate::eval::copier_after(doc, at))
}

/// Whether `doc` has a tapped hole whose thread is cut into its wall.
fn has_modelled_tap(doc: &Document) -> bool {
    doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Hole { thread: Some(_), modeled: true, .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record counts as its text and one comma: `{"a":"é\n"}` is `{"a":"` (6 bytes), `é` (2),
    /// the escaped newline (2) and `"}` (2), 12 bytes, so 13 with the comma. `[]` is 2, so 3.
    #[test]
    fn a_record_is_counted_as_it_is_written() {
        assert_eq!(record_len(&json!({"a": "é\n"})), 13);
        assert_eq!(record_len(&json!([])), 3);
    }
    use cad_values::Vec2;
    use solidcraft_sketch::Sketch;

    #[test]
    fn sketch_text_starting_with_a_question_mark_keeps_the_saved_model() {
        let mut doc = Document::new("sketch text");
        let mut sketch = Sketch::default();
        let source = solidcraft_sketch::LinkSource::Text {
            text: "?A".into(),
            at: Vec2::ZERO,
            height: 8.0,
            angle: 0.0,
            font: None,
            color: None,
            style: Default::default(),
            exprs: Default::default(),
        };
        let outline = solidcraft_sketch::text_geometry("?A", Vec2::ZERO, 8.0, 0.0).unwrap();
        sketch.add_link(solidcraft_sketch::LinkKind::Text, source, &outline).unwrap();
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert_eq!(model.cache_skip_reason(&doc), None);
        let saved = model.saved(&doc).expect("sketch text allows a model cache");
        Model::adopt(&doc, &saved).expect("open the saved model");
    }

    #[test]
    fn a_legacy_face_name_on_a_nested_plane_still_prevents_caching() {
        let mut doc = Document::new("legacy sketch plane");
        let base = PlaneRef::Face { plane: cad_values::Plane::XY, at: Vec3::ZERO, name: Some("?F1:top".into()), anchor: None, centred: false };
        let plane = PlaneRef::Offset { base: Box::new(base), distance: "2".into() };
        doc.add_feature(FeatureKind::Sketch { plane, sketch: Sketch::new() }, None).unwrap();
        assert!(has_legacy_names(&doc));
    }

    #[test]
    fn an_align_frame_keeps_a_legacy_face_name_from_a_joint_origin() {
        let mut doc = Document::new("align to face");
        let align = serde_json::from_value(json!({
            "type": "align", "bodies": ["Body1"], "from": [0, 0, 0], "to": [1, 0, 0],
            "to_frame": {"type": "origin", "origin": {"occurrence": 0, "snap": {
                "type": "face_center", "pick": [1, 0, 0], "face": "?F1:top"
            }}}
        }))
        .unwrap();
        doc.add_feature(align, None).unwrap();
        assert!(has_legacy_names(&doc));
    }

    /// A failing sketch's lost projections read back as they were saved, so a design opened
    /// from its cache names them as the evaluation did.
    #[test]
    fn lost_projections_read_back_as_saved() {
        let lost = vec![
            crate::LostProjection {
                link: "k1".into(),
                what: "projected face of Tray".into(),
                curves: vec!["l1".into(), "l2".into()],
                points: Vec::new(),
                name: "F3:side".into(),
                from: vec!["Extrude1".into()],
            },
            crate::LostProjection {
                link: "k2".into(),
                what: "projected vertex of Tray".into(),
                curves: Vec::new(),
                points: vec!["p4".into()],
                name: "V1".into(),
                from: Vec::new(),
            },
        ];
        assert_eq!(lost_from(&lost_records(&lost)).unwrap(), lost);
        assert!(lost_from(&json!([{"link": "k1"}])).is_err(), "a record missing its fields is refused");
        assert!(lost_from(&json!({"link": "k1"})).is_err());
    }

    #[test]
    fn surface_sheet_writer_distinguishes_signed_zero() {
        let mut doc = Document::new("signed zero sheet");
        let mut sk = Sketch::new();
        let p = [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)].map(|q| sk.add_point(q, None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(FeatureKind::SheetBase { sketch: crate::SketchId(sketch), profiles: ProfileSel::All, rule: None, flip: false }, None)
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let base_sheet = model.state().surface_sheets.first().cloned().expect("base sheet");

        let mut sheet_pos = base_sheet.clone();
        sheet_pos.flat.shift.x = 0.0;
        let mut sheet_neg = base_sheet;
        sheet_neg.flat.shift.x = -0.0;
        assert_eq!(sheet_pos, sheet_neg, "PartialEq treats 0.0 and -0.0 as equal");
        assert_ne!(neg_zero_positions(&sheet_pos), neg_zero_positions(&sheet_neg));

        let st_pos = Arc::new(ModelState { surface_sheets: vec![sheet_pos].into(), ..ModelState::default() });
        let st_neg = Arc::new(ModelState { surface_sheets: vec![sheet_neg.clone()].into(), ..ModelState::default() });
        let st_neg_again = Arc::new(ModelState { surface_sheets: vec![sheet_neg].into(), ..ModelState::default() });

        let mut w = Writer::default();
        assert_eq!(w.surface_sheets(&st_pos), Some(vec![0]));
        assert_eq!(w.surface_sheets(&st_neg), Some(vec![1]), "-0.0 sheet must not reuse +0.0 index");
        assert_eq!(w.surface_sheets(&st_neg_again), Some(vec![1]), "bit-identical -0.0 sheet must reuse its index");
        assert_eq!(w.surface_sheets.len(), 2);
    }

    #[test]
    fn saved_model_round_trips_rounds_turn_and_defaults_missing_turn_to_mitre() {
        let mut doc = Document::new("rounds turn cache");
        doc.add_feature(
            FeatureKind::Box {
                corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                length: "20".into(),
                width: "20".into(),
                height: "20".into(),
                centred: false,
                operation: Operation::NewBody,
                turn: None,
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![crate::Position(Vec3::new(10.0, 0.0, 20.0))],
                radius: "2".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: crate::FilletTurn::Auto,
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
                saved_radii: Vec::new(),
            },
            None,
        )
        .unwrap();

        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let orig = st.bodies.first().expect("filleted block");
        let (_, orig_edges, orig_turn) = orig.body.rounds().expect("rounds recorded on filleted body");
        // Auto is the kernel's mitre-first turn, saved as `mitre_first`
        assert_eq!(orig_turn, solidcraft_kernel::FilletTurn::MitreFirst);

        let saved = model.saved(&doc).expect("saved model");
        let adopted = Model::adopt(&doc, &saved).expect("adopt with turn");
        let st_restored = adopted.state();
        let restored = st_restored.bodies.first().expect("restored block");
        let (_, restored_edges, restored_turn) = restored.body.rounds().expect("restored rounds");
        assert_eq!(restored_edges, orig_edges);
        assert_eq!(restored_turn, solidcraft_kernel::FilletTurn::MitreFirst);

        // Older saved models without a `"turn"` key in `"rounds"` default cleanly to Mitre.
        let mut legacy = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        for r in legacy.records["rounds"].as_array_mut().expect("rounds array") {
            r.as_object_mut().expect("round object").remove("turn");
        }
        let legacy_adopted = Model::adopt(&doc, &legacy).expect("adopt legacy rounds without turn");
        let st_legacy = legacy_adopted.state();
        let legacy_block = st_legacy.bodies.first().expect("legacy block");
        let (_, _, legacy_turn) = legacy_block.body.rounds().expect("legacy rounds");
        assert_eq!(legacy_turn, solidcraft_kernel::FilletTurn::Mitre);
    }

    /// Each feature's saved result keeps the kernel families its evaluation used, with this build's
    /// number for each (`kernel::result_versions`): a model read back holds them; a tag with
    /// another build's number, or none, is not known to hold.
    #[test]
    fn a_saved_result_keeps_the_families_it_used_with_their_numbers() {
        use kernel::result_versions::{Family, version};
        let mut doc = Document::new("result versions");
        doc.add_feature(
            FeatureKind::Box {
                corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                length: "20".into(),
                width: "20".into(),
                height: "20".into(),
                centred: false,
                operation: Operation::NewBody,
                turn: None,
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![crate::Position(Vec3::new(10.0, 0.0, 20.0))],
                radius: "2".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: crate::FilletTurn::Auto,
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
                saved_radii: Vec::new(),
            },
            None,
        )
        .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let fillet = model.results[1].results.expect("evaluated here");
        assert!(fillet.has(Family::Blend), "{:?}", fillet.families().collect::<Vec<_>>());
        assert!(!fillet.has(Family::Exchange));

        let saved = model.saved(&doc).expect("saved model");
        assert_eq!(saved.records["features"][1]["results"]["blend"], json!(version(Family::Blend)));
        let adopted = Model::adopt(&doc, &saved).expect("adopt");
        assert_eq!(adopted.results.iter().map(|r| r.results).collect::<Vec<_>>(), model.results.iter().map(|r| r.results).collect::<Vec<_>>());

        let mut other = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        other.records["features"][1]["results"]["blend"] = json!(version(Family::Blend) + 1);
        other.records["features"][0].as_object_mut().expect("record").remove("results");
        let adopted = Model::adopt(&doc, &other).expect("adopt another build's tags");
        assert_eq!(adopted.results[0].results, None, "no tag");
        assert_eq!(adopted.results[1].results, None, "another number");
    }

    /// A model another build saved is taken up to the first feature whose tag is not this build's:
    /// that feature and those after it are evaluated again, the ones before keep the saved result.
    #[test]
    fn another_builds_model_is_taken_up_to_the_first_result_this_build_may_make_otherwise() {
        use kernel::result_versions::{Family, version};
        let mut doc = Document::new("result versions adopt");
        doc.add_feature(
            FeatureKind::Box {
                corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                length: "20".into(),
                width: "20".into(),
                height: "20".into(),
                centred: false,
                operation: Operation::NewBody,
                turn: None,
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![crate::Position(Vec3::new(10.0, 0.0, 20.0))],
                radius: "2".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: crate::FilletTurn::Auto,
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
                saved_radii: Vec::new(),
            },
            None,
        )
        .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).expect("saved model");

        // Every tag this build's: nothing evaluated.
        let taken = Model::adopt(&doc, &saved.up_to_first_changed(&doc).expect("kept")).expect("taken");
        assert_eq!(taken.last_recomputed, 0);

        // That build's fillets were another number: the fillet is evaluated again, the box kept.
        let mut other = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        other.records["features"][1]["results"]["blend"] = json!(version(Family::Blend) + 1);
        let taken = Model::adopt(&doc, &other.up_to_first_changed(&doc).expect("kept up to the fillet")).expect("taken");
        assert_eq!(taken.last_recomputed, 1, "only the fillet");
        assert!(taken.results.iter().all(|r| r.error.is_none() && r.results.is_some()));
        let volume = |m: &Model| m.state().bodies.iter().map(|b| b.body.volume_at(1e-3).unwrap_or(0.0)).sum::<f64>();
        assert!((volume(&taken) - volume(&model)).abs() < 1e-6);

        // A first feature without a tag leaves nothing to take.
        let mut untagged = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        untagged.records["features"][0].as_object_mut().expect("record").remove("results");
        assert!(untagged.up_to_first_changed(&doc).is_none());
    }

    /// A Delete Face's saved result names the offset family, the family whose number its heals
    /// raise. One saved before it did (0.62.0 and earlier: Delete Face ran no routed operation, so
    /// its tag named no offset number and no raise of it ever made the result again) is evaluated
    /// again once on open, the features before it kept; so is one saved under another offset
    /// number. The 20 mm box with one edge rounded r2, the round deleted, is the box again.
    #[test]
    fn a_saved_delete_face_without_the_offset_family_is_made_again() {
        use kernel::result_versions::{Family, version};
        let mut doc = Document::new("delete face result versions");
        doc.add_feature(
            FeatureKind::Box {
                corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                length: "20".into(),
                width: "20".into(),
                height: "20".into(),
                centred: false,
                operation: Operation::NewBody,
                turn: None,
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![crate::Position(Vec3::new(10.0, 0.0, 20.0))],
                radius: "2".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: crate::FilletTurn::Auto,
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
                saved_radii: Vec::new(),
            },
            None,
        )
        .unwrap();
        // The round's middle: its axis runs along x at y = 2, z = 18.
        let on_round = Vec3::new(10.0, 2.0 - std::f64::consts::SQRT_2, 18.0 + std::f64::consts::SQRT_2);
        doc.add_feature(FeatureKind::DeleteFace { faces: vec![crate::FacePick(on_round)], body: None, heal: true, grow: false }, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let volume = |m: &Model| m.state().bodies.iter().map(|b| b.body.volume_at(1e-6).unwrap_or(0.0)).sum::<f64>();
        assert!((volume(&model) - 8000.0).abs() < 1e-6, "{}", volume(&model));
        let saved = model.saved(&doc).expect("saved model");
        assert_eq!(saved.records["features"][2]["results"]["offset"], json!(version(Family::Offset)), "{}", saved.records["features"][2]);

        // Saved by this build: nothing evaluated.
        let taken = Model::adopt(&doc, &saved.up_to_first_changed(&doc).expect("kept")).expect("taken");
        assert_eq!(taken.last_recomputed, 0);

        // Saved before Delete Face named the offset family: it alone is evaluated again, and the
        // result it makes now names it.
        let mut untagged = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        untagged.records["features"][2]["results"].as_object_mut().expect("tag").remove("offset");
        let kept = untagged.up_to_first_changed(&doc).expect("kept up to the Delete Face");
        assert!(kept.records["features"][1].get("state").is_some() && kept.records["features"][2].get("state").is_none());
        let taken = Model::adopt(&doc, &kept).expect("taken");
        assert_eq!(taken.last_recomputed, 1, "only the Delete Face");
        assert!(taken.results[2].results.is_some_and(|u| u.has(Family::Offset)));
        assert!((volume(&taken) - 8000.0).abs() < 1e-6, "{}", volume(&taken));
        // Saved again, it holds: the next open evaluates nothing.
        let resaved = taken.saved(&doc).expect("saved again");
        assert_eq!(Model::adopt(&doc, &resaved.up_to_first_changed(&doc).expect("kept")).expect("taken").last_recomputed, 0);

        // Saved under another offset number: evaluated again too.
        let mut other = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        other.records["features"][2]["results"]["offset"] = json!(version(Family::Offset) + 1);
        let taken = Model::adopt(&doc, &other.up_to_first_changed(&doc).expect("kept up to the Delete Face")).expect("taken");
        assert_eq!(taken.last_recomputed, 1, "only the Delete Face");

        // A feature of another kind needs no offset family: the fillet's tag holds without it.
        assert!(saved.records["features"][1]["results"].get("offset").is_none());
    }

    #[test]
    fn opening_a_saved_cut_with_an_old_boolean_tag_rechecks_only_the_cut() {
        use kernel::result_versions::{Family, version};
        let mut doc = Document::new("saved cut validation");
        for (corner, size, operation) in [("0", "20", Operation::NewBody), ("15", "10", Operation::Cut)] {
            doc.add_feature(
                FeatureKind::Box {
                    corner: std::array::from_fn(|_| crate::Expr::from(corner)),
                    length: size.into(),
                    width: size.into(),
                    height: size.into(),
                    centred: false,
                    operation,
                    turn: None,
                },
                None,
            )
            .unwrap();
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let mut saved = model.saved(&doc).unwrap();
        let current = version(Family::Boolean);
        assert_eq!(saved.records["features"][1]["results"]["boolean"], json!(current));
        saved.records["features"][1]["results"]["boolean"] = json!(current - 1);
        let kept = saved.up_to_first_changed(&doc).unwrap();
        assert!(kept.records["features"][0].get("state").is_some());
        assert!(kept.records["features"][1].get("state").is_none());
        let rebuilt = Model::adopt(&doc, &kept).unwrap();
        assert_eq!(rebuilt.last_recomputed, 1);
        assert!(rebuilt.results.iter().all(|r| r.error.is_none()));
        let fresh = rebuilt.saved(&doc).unwrap();
        assert_eq!(fresh.records["features"][1]["results"]["boolean"], json!(current));
        assert_eq!(Model::adopt(&doc, &fresh.up_to_first_changed(&doc).unwrap()).unwrap().last_recomputed, 0);
    }

    /// Block of 20 mm, a cut of `size` mm into its corner, and with `row` a pattern of that cut with one
    /// copy beside it.
    fn cut_block(size: &str, row: Option<bool>) -> Document {
        let mut doc = Document::new("remembered cut");
        for (corner, size, operation) in [("0", "20", Operation::NewBody), ("15", size, Operation::Cut)] {
            let kind = FeatureKind::Box {
                corner: std::array::from_fn(|_| crate::Expr::from(corner)),
                length: size.into(),
                width: size.into(),
                height: size.into(),
                centred: false,
                operation,
                turn: None,
            };
            doc.add_feature(kind, None).unwrap();
        }
        if let Some(together) = row {
            let grid = json!({"type": "rectangular", "dir1": [-1.0, 0.0, 0.0], "count1": "2", "spacing1": "12"});
            let row = json!({"type": "pattern", "features": [2], "pattern": grid, "blend_copies_together": together});
            doc.add_feature(serde_json::from_value(row).unwrap(), None).unwrap();
        }
        doc
    }

    /// What opening `model`'s file evaluates again in a build whose booleans have another number.
    fn made_again_by_other_booleans(doc: &Document, model: &Model) -> usize {
        use kernel::result_versions::{Family, version};
        let mut saved = model.saved(doc).unwrap();
        for r in saved.records["features"].as_array_mut().unwrap() {
            if let Some(number) = r["results"].get_mut("boolean") {
                *number = json!(version(Family::Boolean) - 1);
            }
        }
        Model::adopt(doc, &saved.up_to_first_changed(doc).unwrap()).unwrap().last_recomputed
    }

    /// A body remembers its last cuts. A cut taken from there is saved with the boolean number as one
    /// the kernel makes is, so a build that cuts otherwise makes it again and doesn't keep the old one.
    #[test]
    fn a_remembered_cut_is_saved_with_the_boolean_number() {
        let (ten, eleven) = (cut_block("10", None), cut_block("11", None));
        let mut model = Model::new();
        model.evaluate(&ten);
        let (made, tag) = (model.state().bodies[0].body.clone(), model.results[1].result_tag());
        assert!(tag.as_ref().is_some_and(|tag| tag.iter().any(|(family, _)| *family == "boolean")), "{tag:?}");
        model.evaluate(&eleven);
        // (the first cut's result is gone from the cache, as in a design too large for it)
        model.cache = Arc::new(std::sync::Mutex::new(crate::eval::EvalCache::default()));
        model.evaluate(&ten);
        assert!(model.state().bodies[0].body.same_shape(&made), "the block remembers the first cut");
        assert_eq!(made_again_by_other_booleans(&ten, &model), 1, "the cut is made again, the block is kept");
        assert_eq!(model.results[1].result_tag(), tag);
    }

    /// The same for a pattern evaluated twice, as an edit of one does: the second time it takes the cut
    /// the first one made. (The two differ only in how they would blend copied rounds.)
    #[test]
    fn a_pattern_s_remembered_cut_is_saved_with_the_boolean_number() {
        let (first, second) = (cut_block("10", Some(false)), cut_block("10", Some(true)));
        let (mut model, mut fresh) = (Model::new(), Model::new());
        model.evaluate(&first);
        let made = model.state().bodies[0].body.clone();
        model.evaluate(&second);
        fresh.evaluate(&second);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        assert!(model.state().bodies[0].body.same_shape(&made), "the block remembers the cut");
        assert_eq!(made_again_by_other_booleans(&second, &model), 2, "the cut and its pattern");
        assert_eq!(model.results[2].result_tag(), fresh.results[2].result_tag());
    }

    /// A box, then a 20 x 20 square sketched beside it and extruded: the sketch's id.
    fn box_and_extruded_sketch(doc: &mut Document) -> u64 {
        doc.add_feature(
            FeatureKind::Box {
                corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                length: "20".into(),
                width: "20".into(),
                height: "20".into(),
                centred: false,
                operation: Operation::NewBody,
                turn: None,
            },
            None,
        )
        .unwrap();
        let mut sk = Sketch::new();
        let p = [Vec2::new(30.0, 0.0), Vec2::new(50.0, 0.0), Vec2::new(50.0, 20.0), Vec2::new(30.0, 20.0)].map(|q| sk.add_point(q, None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(
            FeatureKind::Extrude {
                thin: None,
                sketch: crate::SketchId(sketch),
                profiles: ProfileSel::All,
                extent: serde_json::from_value(json!({"distance": "10"})).unwrap(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
            },
            None,
        )
        .unwrap();
        sketch
    }

    /// A sketch's saved result names the sketch solver's number (`Family::Sketch`), so a build
    /// whose solver gives another result solves it again instead of keeping the saved solve, and
    /// a design saved before sketches were numbered (an empty tag) has its sketches solved again
    /// once. Here the saved solve is moved off what this build solves, standing for an older
    /// solver's. One saved with this build's number keeps its solve. Meanwhile the model is shown
    /// as saved: taking it as it is never refuses.
    #[test]
    fn a_sketch_saved_by_another_solver_is_solved_again() {
        use kernel::result_versions::{Family, version};
        let mut doc = Document::new("sketch result versions");
        let sketch = box_and_extruded_sketch(&mut doc);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        assert!(model.results[1].results.expect("evaluated here").has(Family::Sketch));
        assert!(!model.results[0].results.expect("evaluated here").has(Family::Sketch), "only sketches solve");
        let saved = model.saved(&doc).expect("saved model");
        assert_eq!(saved.records["features"][1]["results"], json!({"sketch": version(Family::Sketch)}));

        let first_x = |m: &Model| m.state().sketch(sketch).expect("solved").sketch.points[0].pos.x;
        let here = first_x(&model);
        // The saved model with its sketch's solve moved, as another solver left it, and `tag`.
        let older = |tag: Json| {
            let mut o = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
            for s in o.records["sketches"].as_array_mut().expect("sketches").iter_mut().filter(|s| s["feature"] == json!(sketch)) {
                let mut sk: Sketch = serde_json::from_value(s["sketch"].clone()).expect("sketch");
                sk.points[0].pos.x += 1.0;
                s["sketch"] = serde_json::to_value(&sk).expect("sketch");
            }
            o.records["features"][1]["results"] = tag;
            o
        };

        // Saved with this build's number: the solve is kept as saved, nothing evaluated.
        let current = older(json!({"sketch": version(Family::Sketch)}));
        let taken = Model::adopt(&doc, &current.up_to_first_changed(&doc).expect("kept")).expect("taken");
        assert_eq!(taken.last_recomputed, 0);
        assert!((first_x(&taken) - (here + 1.0)).abs() < 1e-9);

        // Saved before sketches were numbered, or by another solver: the sketch and what follows
        // it are evaluated again, the box before it kept.
        for tag in [json!({}), json!({"sketch": version(Family::Sketch) + 1})] {
            let o = older(tag.clone());
            let kept = o.up_to_first_changed(&doc).expect("kept up to the sketch");
            assert!(kept.records["features"][0].get("state").is_some() && kept.records["features"][1].get("state").is_none(), "{tag}");
            let taken = Model::adopt(&doc, &kept).expect("taken");
            assert_eq!(taken.last_recomputed, 2, "the sketch and the extrusion: {tag}");
            assert!((first_x(&taken) - here).abs() < 1e-9, "solved by this build: {tag}");
            assert!(taken.results.iter().all(|r| r.error.is_none() && r.results.is_some_and(|u| u.has(Family::Sketch) == (r.id == sketch))));
            // An older tag is no reason to refuse the model as it was saved.
            let shown = Model::adopt_from_another_build(&doc, &o).expect("shown as saved");
            assert_eq!(shown.last_recomputed, 0);
            assert!((first_x(&shown) - (here + 1.0)).abs() < 1e-9);
            if tag == json!({}) {
                // Saved before sketches were numbered: never taken as this build's own model.
                assert!(Model::adopt(&doc, &o).is_err());
            } else {
                assert_eq!(Model::adopt(&doc, &o).expect("adopted").results[1].results, None, "{tag}: not known to hold");
            }
        }

        // A sketch suppressed or past the marker solved nothing: it needs no sketch number.
        let sketch_family = Some(Family::Sketch);
        assert!(saved_results(&json!({"results": {}, "skipped": true}), sketch_family).is_some());
        assert!(saved_results(&json!({"results": {}, "skipped": false}), sketch_family).is_none());
        assert!(saved_results(&json!({"results": {}, "skipped": false}), None).is_some());
    }

    /// Delete Face and the sheet metal conversions (which read a modelled thread through a plate
    /// as a plain hole by deleting its faces) remove faces through no routed operation, so their
    /// tags name the offset family whatever they ran (`required_family`). A save from before, with
    /// no offset in the tag, is evaluated again once by the rebuild and never taken as this build's
    /// own model, while the window still shows it as saved.
    #[test]
    fn delete_face_and_sheet_conversions_name_the_offset_family() {
        use kernel::result_versions::{Family, version};
        let block = |doc: &mut Document, size: [&str; 3]| {
            doc.add_feature(
                FeatureKind::Box {
                    corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                    length: size[0].into(),
                    width: size[1].into(),
                    height: size[2].into(),
                    centred: false,
                    operation: Operation::NewBody,
                    turn: None,
                },
                None,
            )
            .unwrap()
        };
        let mut opened = Document::new("delete face");
        block(&mut opened, ["20", "20", "20"]);
        opened
            .add_feature(
                FeatureKind::DeleteFace { faces: vec![crate::FacePick(Vec3::new(10.0, 10.0, 20.0))], body: None, heal: false, grow: false },
                None,
            )
            .unwrap();
        let mut plate = Document::new("recognized plate");
        block(&mut plate, ["60", "40", "2"]);
        let mut first = Model::new();
        first.evaluate(&plate);
        let body = crate::BodyName(first.state().bodies[0].name.clone());
        plate
            .add_feature(FeatureKind::SheetRecognize { body, face: None, skip: Vec::new(), bends: Vec::new(), rule: None, keep_radii: false }, None)
            .unwrap();

        for doc in [&opened, &plate] {
            let mut model = Model::new();
            model.evaluate(doc);
            assert!(
                model.results.iter().all(|r| r.error.is_none()),
                "{}: {:?}",
                doc.name,
                model.results.iter().map(|r| &r.error).collect::<Vec<_>>()
            );
            assert!(model.results[1].results.expect("evaluated here").has(Family::Offset), "{}", doc.name);
            let saved = model.saved(doc).expect("saved model");
            assert_eq!(saved.records["features"][1]["results"]["offset"], json!(version(Family::Offset)), "{}", doc.name);
            assert_eq!(Model::adopt(doc, &saved.up_to_first_changed(doc).expect("kept")).expect("taken").last_recomputed, 0);

            // As 0.62.0 saved it: the tag leaves offset out.
            let mut older = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
            let tag = older.records["features"][1]["results"].as_object_mut().expect("tag");
            tag.remove("offset");
            let kept = older.up_to_first_changed(doc).expect("kept up to it");
            assert!(kept.records["features"][0].get("state").is_some() && kept.records["features"][1].get("state").is_none(), "{}", doc.name);
            let taken = Model::adopt(doc, &kept).expect("taken");
            assert_eq!(taken.last_recomputed, 1, "{}: only it is made again", doc.name);
            assert!(taken.results[1].results.is_some_and(|u| u.has(Family::Offset)));
            assert!(Model::adopt(doc, &older).is_err(), "{}: not this build's own model", doc.name);
            assert_eq!(Model::adopt_from_another_build(doc, &older).expect("shown as saved").last_recomputed, 0);
        }
    }

    /// A surface extruded from a sketch was made by an operation the router did not mark
    /// (`kernel::extrude_sheet`), so 0.62.0 saved it with an empty tag that held under every
    /// later build. It now names the make family, both from the operation and from
    /// `required_family`; a save without it is made again once by the rebuild, never taken as
    /// this build's own model, and still shown at once as saved.
    #[test]
    fn a_surface_extrude_names_the_make_family() {
        use kernel::result_versions::{Family, version};
        let mut doc = Document::new("surface extrude");
        let mut sk = Sketch::new();
        let p = [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)].map(|q| sk.add_point(q, None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(
            FeatureKind::SurfaceExtrude {
                sketch: crate::SketchId(sketch),
                profiles: Some(ProfileSel::All),
                curves: Vec::new(),
                extent: serde_json::from_value(json!({"distance": "10"})).unwrap(),
                to_next: false,
                whole_curves: false,
                omit_construction: false,
            },
            None,
        )
        .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        assert!(model.results[1].results.expect("evaluated here").has(Family::Make));
        let saved = model.saved(&doc).expect("saved model");
        assert_eq!(saved.records["features"][1]["results"]["make"], json!(version(Family::Make)));

        let mut older = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        older.records["features"][1]["results"] = json!({});
        let kept = older.up_to_first_changed(&doc).expect("kept up to the surface");
        assert!(kept.records["features"][0].get("state").is_some() && kept.records["features"][1].get("state").is_none());
        let taken = Model::adopt(&doc, &kept).expect("taken");
        assert_eq!(taken.last_recomputed, 1, "only the surface");
        assert!(Model::adopt(&doc, &older).is_err());
        assert_eq!(Model::adopt_from_another_build(&doc, &older).expect("shown as saved").last_recomputed, 0);

        // Saved before results were tagged at all (no `results` key, not an empty one): refused
        // the same way, and still shown at once from another build's model.
        let mut untagged = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        untagged.records["features"][1].as_object_mut().expect("record").remove("results");
        assert!(Model::adopt(&doc, &untagged).is_err(), "a surface without a tag is not this build's result");
        assert_eq!(Model::adopt_from_another_build(&doc, &untagged).expect("shown as saved").last_recomputed, 0);
        let kept = untagged.up_to_first_changed(&doc).expect("kept up to the surface");
        assert_eq!(Model::adopt(&doc, &kept).expect("taken").last_recomputed, 1, "only the surface");
    }

    /// A 3D sketch whose 3D wire solve failed in a 0.62.0 save (`report.wires.ok` not `true`, an
    /// empty result tag) does not stand across builds in `up_to_first_changed`: its tag names no
    /// sketch solve, so opening re-solves it with this solver while keeping the features before
    /// it. One saved by this build keeps its solve, failed or not: the same solver fails it the
    /// same way, and a solver fix raises the sketch number.
    #[test]
    fn another_builds_failing_3d_sketch_state_does_not_stand_on_open() {
        use solidcraft_sketch::{WireConstraintKind, WireSpace};

        let build_filleted_3d_sketch = || {
            let mut sk = Sketch::new();
            let p0 = Vec3::new(0.0, 0.0, -20.0);
            let p1 = Vec3::new(0.0, 0.0, -10.0);
            let p2 = Vec3::new(20.0, 0.0, -10.0);
            let l0 = sk.add_drawn_wire_in(&[p0, p1], WireSpace::Component).unwrap();
            let l1 = sk.add_drawn_wire_in(&[p1, p2], WireSpace::Component).unwrap();
            sk.join_drawn_ends(&[l0.clone(), l1.clone()]).unwrap();
            for (r, pos) in [(format!("{l0}.start"), p0), (format!("{l0}.end"), p1), (format!("{l1}.end"), p2)] {
                let wp = sk.wire_point(&r).unwrap();
                sk.add_wire_constraint(WireConstraintKind::Fix { p: wp, at: pos, exprs: Default::default() }).unwrap();
            }
            let done = sk.fillet_drawn_lines(&l0, &l1, 3.0).unwrap();
            sk.add_wire_dimension(WireConstraintKind::Radius { arc: done.arc.clone(), value: 3.0 }, None, false).unwrap();
            (sk, done.arc)
        };

        let (sk, arc_id) = build_filleted_3d_sketch();
        let mut doc = Document::new("failing 3d sketch");
        doc.add_feature(
            FeatureKind::Box {
                corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                length: "20".into(),
                width: "20".into(),
                height: "20".into(),
                centred: false,
                operation: Operation::NewBody,
                turn: None,
            },
            None,
        )
        .unwrap();
        let sk_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();

        let mut model = Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).expect("saved model");

        // Healthy 3D sketch: kept by up_to_first_changed, nothing re-evaluated.
        let taken = Model::adopt(&doc, &saved.up_to_first_changed(&doc).expect("kept")).expect("taken");
        assert_eq!(taken.last_recomputed, 0);

        // Simulate a 0.62.0 save where the 3D wire solve failed (warning + wires.ok == false + stale
        // arc coordinates, while keeping an empty `results` tag).
        let mut failing = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        for sk_rec in failing.records["sketches"].as_array_mut().unwrap() {
            if sk_rec["feature"].as_u64() == Some(sk_id) {
                sk_rec["report"]["wires"]["ok"] = json!(false);
                sk_rec["report"]["wires"]["failing"] = json!(["k5"]);
                for w in sk_rec["sketch"]["wires"].as_array_mut().unwrap() {
                    if w["id"].as_str() == Some(arc_id.as_str()) {
                        for pt in w["fit"].as_array_mut().unwrap() {
                            for coord in pt.as_array_mut().unwrap() {
                                *coord = json!(coord.as_f64().unwrap() + 5.0);
                            }
                        }
                    }
                }
            }
        }
        failing.records["features"][1]["warning"] = json!("the 3D sketch constraints conflict (k5)");

        // Saved by this build's solver, the failure stands: the same solver fails it again.
        let same_solver = failing.up_to_first_changed(&doc).expect("kept");
        assert!(same_solver.records["features"][1].get("state").is_some());

        failing.records["features"][1]["results"] = json!({});
        let kept = failing.up_to_first_changed(&doc).expect("keeps box before failing sketch");
        assert!(kept.records["features"][0].get("state").is_some());
        assert!(kept.records["features"][1].get("state").is_none());

        let taken = Model::adopt(&doc, &kept).expect("taken");
        assert_eq!(taken.last_recomputed, 1, "only the failing 3D sketch is evaluated again");
        let taken_state = taken.state();
        let solved_sk = taken_state.sketch(sk_id).expect("sketch");
        let rep = solved_sk.report.wires.as_ref().expect("wire report");
        assert!(rep.ok && rep.dof == 0, "{rep:?}");
        assert!(taken.result(sk_id).unwrap().warning.is_none());
        let expected_fit = model.state().sketch(sk_id).unwrap().sketch.wires.iter().find(|w| w.id == arc_id).unwrap().fit.clone();
        let actual_fit = solved_sk.sketch.wires.iter().find(|w| w.id == arc_id).unwrap().fit.clone();
        assert_eq!(actual_fit.len(), expected_fit.len());
        for (a, e) in actual_fit.iter().zip(&expected_fit) {
            assert!(a.dist(*e) < 1e-6, "arc fit point mismatch: {a:?} vs {e:?}");
        }

        // A failing 3D sketch at index 0 leaves nothing to keep.
        let (sk_only, _) = build_filleted_3d_sketch();
        let mut first_doc = Document::new("failing first 3d sketch");
        let first_sk_id =
            first_doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk_only }, None).unwrap();
        let mut first_model = Model::new();
        first_model.evaluate(&first_doc);
        let mut first_saved = first_model.saved(&first_doc).expect("saved");
        for sk_rec in first_saved.records["sketches"].as_array_mut().unwrap() {
            if sk_rec["feature"].as_u64() == Some(first_sk_id) {
                sk_rec["report"]["wires"]["ok"] = json!(false);
            }
        }
        first_saved.records["features"][0]["results"] = json!({});
        assert!(first_saved.up_to_first_changed(&first_doc).is_none());
    }

    /// A design saved before included circular edges kept their exact `Curve::Circle` (0.62 stored
    /// the edge's NURBS form in `Wire::exact` under an older `sketch` result version) shows as
    /// saved when adopted from another build, and rebuilds only the sketch once via
    /// `up_to_first_changed` + `Model::adopt` so the included wire holds `Curve::Circle`.
    #[test]
    fn saved_nurbs_included_circular_edge_rebuilds_to_exact_circle_on_open() {
        use kernel::api::record::brep::Curve;
        use kernel::result_versions::{Family, version};
        use solidcraft_sketch::{LinkKind, LinkSource, WireCurve};

        let mut doc = Document::new("nurbs included rim");
        doc.add_feature(
            FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("Cyl1"),
        )
        .unwrap();
        let mut base_model = Model::new();
        base_model.evaluate(&doc);
        let base_state = base_model.state();

        // Find the top closed circular rim edge and its NURBS form as 0.62 saved it.
        let record = kernel::brep_record(&base_state.bodies[0].body).unwrap();
        let (rim_point, nurbs_curve) = record
            .edges
            .iter()
            .find_map(|e| {
                if e.vertices[0] != e.vertices[1] {
                    return None;
                }
                let vtx = Vec3::from(record.vertices[e.vertices[0] as usize].point);
                if (vtx.z - 10.0).abs() >= 1e-6 || !matches!(e.curve, Curve::Circle { .. }) {
                    return None;
                }
                assert!(e.nurbs.is_some(), "expected NURBS-backed cylinder rim edge");
                let len = kernel::curves::arc_length(e.parameters(), Some(e.interval)).unwrap();
                let sample = kernel::curves::point_at_arc_length(e.parameters(), Some(e.interval), false, 0.25 * len).unwrap();
                Some((Vec3::from(sample.point), WireCurve { curve: e.parameters().clone(), interval: e.interval }))
            })
            .expect("expected top closed circular rim edge");
        assert!(!matches!(nurbs_curve.curve, Curve::Circle { .. }));

        // Build a 3D sketch whose Include link was saved with the NURBS WireCurve.
        let vals = std::collections::BTreeMap::new();
        let src = LinkSource::Edge { body: "Body1".into(), at: rim_point };
        let resolved = crate::project::resolve(&doc, &vals, &base_state, &Plane::XY, LinkKind::Include, &src).unwrap();
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        let link_id = sk.add_link_with_wires(LinkKind::Include, resolved.source, &resolved.geom, &resolved.wires).unwrap();
        sk.set_link_wire_curves(&link_id, &[vec![nurbs_curve.clone()]]).unwrap();
        let wire_id = sk.wires[0].id.clone();
        let sk_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("RimSketch")).unwrap();

        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        let saved = model.saved(&doc).expect("saved model");
        assert_eq!(saved.records["features"][1]["results"]["sketch"], json!(version(Family::Sketch)));

        // Simulate a 0.62 save: cached sketch holds the NURBS form and an older `sketch` result number.
        let mut older = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        let old_exact = serde_json::to_value(vec![nurbs_curve]).unwrap();
        for sk_rec in older.records["sketches"].as_array_mut().unwrap() {
            if sk_rec["feature"].as_u64() == Some(sk_id) {
                for w in sk_rec["sketch"]["wires"].as_array_mut().unwrap() {
                    if w["id"].as_str() == Some(wire_id.as_str()) {
                        w["exact"] = old_exact.clone();
                    }
                }
            }
        }
        for tag in [json!({}), json!({"sketch": version(Family::Sketch) - 1})] {
            older.records["features"][1]["results"] = tag.clone();

            let as_saved = Model::adopt_from_another_build(&doc, &older).expect("shown as saved");
            assert_eq!(as_saved.last_recomputed, 0, "{tag}");
            let as_saved_state = as_saved.state();
            let saved_wire = as_saved_state.sketch(sk_id).unwrap().sketch.wires.iter().find(|w| w.id == wire_id).unwrap();
            assert!(
                matches!(saved_wire.exact.as_slice(), [c] if !matches!(c.curve, Curve::Circle { .. })),
                "as-saved model should keep the saved NURBS include ({tag}): {:?}",
                saved_wire.exact
            );

            let kept = older.up_to_first_changed(&doc).expect("keeps cylinder before sketch");
            assert!(kept.records["features"][0].get("state").is_some() && kept.records["features"][1].get("state").is_none(), "{tag}");
            let taken = Model::adopt(&doc, &kept).expect("taken");
            assert_eq!(taken.last_recomputed, 1, "only the sketch rebuilds ({tag})");
            let taken_state = taken.state();
            let rebuilt_wire = taken_state.sketch(sk_id).unwrap().sketch.wires.iter().find(|w| w.id == wire_id).unwrap();
            assert!(
                matches!(rebuilt_wire.exact.as_slice(), [c] if matches!(c.curve, Curve::Circle { .. })),
                "rebuilt sketch should hold exact Curve::Circle ({tag}): {:?}",
                rebuilt_wire.exact
            );
        }
    }

    /// A saved model from before the face list, opened with Certify geometry off, names the
    /// blend faces again. Turning Certify geometry on builds them proved instead of keeping
    /// the fast marks. The profile is a spline, so the round is a blend: an exact edge round
    /// is not marked when it is built fast.
    #[test]
    fn a_fast_model_saved_without_the_face_list_marks_its_blends_and_certify_on_rebuilds_them() {
        kernel::rigor::following_designs(|| {
            let mut doc = Document::new("fast fillet cache");
            let mut sk = Sketch::new();
            let p = [
                Vec2::new(0.0, 0.0),
                Vec2::new(60.0, 0.0),
                Vec2::new(60.0, 20.0),
                Vec2::new(45.0, 30.0),
                Vec2::new(30.0, 20.0),
                Vec2::new(15.0, 10.0),
                Vec2::new(0.0, 20.0),
            ]
            .map(|q| sk.add_point(q, None).unwrap());
            sk.add_line_pts(p[0], p[1], None).unwrap();
            sk.add_line_pts(p[1], p[2], None).unwrap();
            sk.add_curve(
                solidcraft_sketch::CurveKind::Spline {
                    pts: vec![p[2], p[3], p[4], p[5], p[6]],
                    control: false,
                    degree: 3,
                    periodic: false,
                    nurbs: None,
                    handles: Vec::new(),
                },
                None,
            )
            .unwrap();
            sk.add_line_pts(p[6], p[0], None).unwrap();
            let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
            doc.add_feature(
                FeatureKind::Extrude {
                    thin: None,
                    sketch: crate::SketchId(sketch),
                    profiles: ProfileSel::All,
                    // (a 0.3 degree taper: a straight wall's round is built in closed form and
                    // proved in every rigor, which leaves nothing to mark; this one is traced, and
                    // its top edge stays within the pick's reach of (30, 20, 20))
                    extent: serde_json::from_value(json!({"distance": "20", "taper": "0.3"})).unwrap(),
                    operation: Operation::NewBody,
                    targets: Vec::new(),
                    target_features: Vec::new(),
                },
                None,
            )
            .unwrap();
            doc.add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![crate::Position(Vec3::new(30.0, 20.0, 20.0))],
                    radius: "2".into(),
                    body: None,
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: crate::FilletTurn::Auto,
                    tangent_chain: false,
                    edge_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                    saved_radii: Vec::new(),
                },
                None,
            )
            .unwrap();
            let marked = |model: &Model| model.state().bodies.iter().map(|b| b.body.unchecked_faces().len()).sum::<usize>();
            let errors = |model: &Model| model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
            let volume = |model: &Model| model.state().bodies.iter().map(|b| b.body.volume_at(1e-3).unwrap_or(0.0)).sum::<f64>();
            let mut model = Model::new();
            model.evaluate(&doc);
            assert!(errors(&model).is_empty(), "{:?}", errors(&model));
            assert!(marked(&model) > 0, "built with Certify geometry off, the fillet is marked");
            let mut saved = model.saved(&doc).expect("saved model");
            for body in saved.records["model_bodies"].as_array_mut().expect("model bodies") {
                body.as_object_mut().expect("model body").remove("unchecked_faces");
            }
            let mut adopted = Model::adopt(&doc, &saved).expect("adopt");
            assert!(marked(&adopted) > 0, "an older saved model names the blend faces again");
            let fast_volume = volume(&adopted);
            doc.certify_geometry = true;
            adopted.evaluate(&doc);
            assert!(errors(&adopted).is_empty(), "{:?}", errors(&adopted));
            assert_eq!(marked(&adopted), 0, "Certify geometry on builds the fillet proved");
            let proved_volume = volume(&adopted);
            assert!((fast_volume - proved_volume).abs() < 1e-6 * fast_volume, "the same round either way: {fast_volume} vs {proved_volume}");
        });
    }

    fn thinned_test_doc() -> Document {
        let mut doc = Document::new("thinned cache test");
        let add_box = |doc: &mut Document, corner: [f64; 3], l: &str, w: &str, h: &str| {
            doc.add_feature(
                FeatureKind::Box {
                    corner: corner.map(|v| crate::Expr::from(v.to_string())),
                    length: l.into(),
                    width: w.into(),
                    height: h.into(),
                    centred: false,
                    operation: Operation::NewBody,
                    turn: None,
                },
                None,
            )
            .unwrap()
        };
        let add_fillet = |doc: &mut Document, at: Vec3, radius: &str| {
            doc.add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![crate::Position(at)],
                    radius: radius.into(),
                    body: None,
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: crate::FilletTurn::Auto,
                    tangent_chain: false,
                    edge_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                    saved_radii: Vec::new(),
                },
                None,
            )
            .unwrap()
        };
        add_box(&mut doc, [0.0, 0.0, 0.0], "40", "30", "20");
        add_fillet(&mut doc, Vec3::new(20.0, 0.0, 20.0), "2");
        add_fillet(&mut doc, Vec3::new(20.0, 30.0, 20.0), "2");
        add_fillet(&mut doc, Vec3::new(20.0, 0.0, 0.0), "2");
        add_fillet(&mut doc, Vec3::new(20.0, 30.0, 0.0), "2");
        add_box(&mut doc, [60.0, 0.0, 0.0], "15", "15", "15");
        add_fillet(&mut doc, Vec3::new(67.5, 0.0, 15.0), "1.5");
        let suppressed_id = add_box(&mut doc, [100.0, 0.0, 0.0], "5", "5", "5");
        doc.feature_mut(suppressed_id).unwrap().suppressed = true;
        doc
    }

    /// `adopt_whole` takes a whole model without evaluating anything, and refuses one that left
    /// states out instead of evaluating them (the web app's page, which sent that work away).
    #[test]
    fn adopt_whole_refuses_a_thinned_model_instead_of_evaluating() {
        let doc = thinned_test_doc();
        let mut model = Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).expect("saved model");
        let whole = Model::adopt_whole(&doc, &saved).expect("a whole model is adopted");
        assert_eq!(whole.last_recomputed, 0);
        assert_eq!(whole.state().bodies.len(), model.state().bodies.len());
        let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
        let (thinned, _, _) = saved.thinned_without(&pieces, 0, &[]).expect("thin to final state");
        assert!(Model::adopt_whole(&doc, &thinned).is_err(), "states left out are refused, not evaluated");
        assert!(Model::adopt(&doc, &thinned).expect("adopt").last_recomputed > 0, "adopt evaluates them");
    }

    #[test]
    fn adopt_final_only_reuses_thinned_final_state_without_reevaluation() {
        let doc = thinned_test_doc();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        assert_eq!(model.state().bodies.len(), 2);

        let saved = model.saved(&doc).expect("saved model");
        assert!(saved.records.get("doc_fingerprint").is_some());
        let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
        let (thinned, _, _) = saved.thinned_without(&pieces, 0, &[]).expect("thin to final state");
        assert_eq!(thinned.records["states"].as_array().unwrap().len(), 1);
        assert_eq!(thinned.records.get("doc_fingerprint"), saved.records.get("doc_fingerprint"));

        let full = Model::adopt(&doc, &thinned).expect("full adopt");
        assert!(full.last_recomputed > 0, "full adopt reconstructs omitted intermediate states");
        assert!(!full.has_unkept());
        assert!(full.is_current(&doc));

        let fast = Model::adopt_final_only(&doc, &thinned).expect("final-only adopt");
        assert_eq!(fast.last_recomputed, 0, "final-only adopt must execute 0 feature re-evaluations");
        assert!(fast.has_unkept());
        assert!(!fast.is_current(&doc), "final-only model with unkept intermediates must not report is_current");
        assert!(fast.saved(&doc).is_none(), "final-only model must not be saved back out with stand-in intermediates");

        let full_st = full.state();
        let fast_st = fast.state();
        assert_eq!(fast_st.bodies.len(), full_st.bodies.len());
        for (a, b) in fast_st.bodies.iter().zip(&full_st.bodies) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.feature, b.feature);
            assert_eq!(a.body.face_count(), b.body.face_count());
            assert_eq!(a.body.edge_count(), b.body.edge_count());
            assert_eq!(a.body.vertex_count(), b.body.vertex_count());
            assert_eq!(crate::naming::face_names(a), crate::naming::face_names(b));
            let va = a.body.volume_at(1e-3).unwrap_or(0.0);
            let vb = b.body.volume_at(1e-3).unwrap_or(0.0);
            assert!((va - vb).abs() < 1e-6, "volume mismatch: {va} vs {vb}");
        }
    }

    #[test]
    fn adopt_final_only_falls_back_on_changed_feature_missing_final_or_error() {
        let doc = thinned_test_doc();
        let mut model = Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).expect("saved model");
        let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
        let (thinned, _, _) = saved.thinned_without(&pieces, 0, &[]).expect("thin to final state");

        // 1. Feature modified AFTER an unkept intermediate state -> falls back to full evaluation.
        let mut changed_tail = doc.clone();
        if let Some(FeatureKind::Fillet { radius, .. }) = changed_tail.features.get_mut(6).map(|f| &mut f.kind) {
            *radius = crate::Expr::from("3");
        }
        let mut expected_tail = Model::new();
        expected_tail.evaluate(&changed_tail);
        let tail_fallback = Model::adopt_final_only(&changed_tail, &thinned).expect("changed tail falls back cleanly");
        assert!(tail_fallback.last_recomputed > 0);
        assert!(!tail_fallback.has_unkept());
        let expected_vol: f64 = expected_tail.state().bodies.iter().map(|b| b.body.volume_at(1e-3).unwrap_or(0.0)).sum();
        let fallback_vol: f64 = tail_fallback.state().bodies.iter().map(|b| b.body.volume_at(1e-3).unwrap_or(0.0)).sum();
        assert!((fallback_vol - expected_vol).abs() < 1e-6, "stale final state was served: {fallback_vol} vs {expected_vol}");

        // 2a. Saved feature fingerprint tampered AFTER an unkept state -> falls back to full evaluation.
        let mut tampered_fp = SavedModel { records: thinned.records.clone(), bodies: thinned.bodies.clone() };
        tampered_fp.records["features"][5]["fingerprint"] = json!("0000000000000000");
        let fp_fallback = Model::adopt_final_only(&doc, &tampered_fp).expect("tampered intermediate fp falls back cleanly");
        assert!(fp_fallback.last_recomputed > 0);
        assert!(!fp_fallback.has_unkept());

        // 2b. Saved feature fingerprint tampered on kept final feature (with trailing suppressed feature) -> rejected in pass 1.
        let mut tampered_final_fp = SavedModel { records: thinned.records.clone(), bodies: thinned.bodies.clone() };
        tampered_final_fp.records["features"][6]["fingerprint"] = json!("0000000000000000");
        assert!(Model::adopt_final_only(&doc, &tampered_final_fp).is_err());

        // 3. Feature modified BEFORE any unkept state -> rejected in pass 1.
        let mut changed_head = doc.clone();
        if let Some(FeatureKind::Box { length, .. }) = changed_head.features.first_mut().map(|f| &mut f.kind) {
            *length = crate::Expr::from("50");
        }
        assert!(Model::adopt_final_only(&changed_head, &thinned).is_err());

        // 4. Final active feature's state itself is missing -> falls back to full evaluation.
        let mut missing_final = SavedModel { records: thinned.records.clone(), bodies: thinned.bodies.clone() };
        missing_final.records["features"][6].as_object_mut().unwrap().remove("state");
        let missing_fallback = Model::adopt_final_only(&doc, &missing_final).expect("missing final falls back cleanly");
        assert!(missing_fallback.last_recomputed > 0);
        assert!(!missing_fallback.has_unkept());

        // 5. Legacy thinned record without `doc_fingerprint` -> falls back conservatively.
        let mut no_doc_fp = SavedModel { records: thinned.records.clone(), bodies: thinned.bodies.clone() };
        no_doc_fp.records.as_object_mut().unwrap().remove("doc_fingerprint");
        let legacy_fallback = Model::adopt_final_only(&doc, &no_doc_fp).expect("missing doc_fingerprint falls back cleanly");
        assert!(legacy_fallback.last_recomputed > 0);

        // 6. Active rollback -> falls back conservatively.
        let mut rolled_back = doc.clone();
        rolled_back.marker = Some(3);
        let mut rb_model = Model::new();
        rb_model.evaluate(&rolled_back);
        let rb_saved = rb_model.saved(&rolled_back).expect("rolled-back saved");
        let rb_pieces: Vec<Vec<(usize, usize)>> = (0..rb_saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
        let (rb_thinned, _, _) = rb_saved.thinned_without(&rb_pieces, 0, &[]).expect("thin rolled-back");
        let rb_fallback = Model::adopt_final_only(&rolled_back, &rb_thinned).expect("rollback falls back cleanly");
        assert!(rb_fallback.last_recomputed > 0);

        // 7. Errored feature in thinned cache -> falls back and preserves error.
        let mut err_doc = Document::new("errored thinned");
        err_doc
            .add_feature(
                FeatureKind::Box {
                    corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                    length: "20".into(),
                    width: "20".into(),
                    height: "20".into(),
                    centred: false,
                    operation: Operation::NewBody,
                    turn: None,
                },
                None,
            )
            .unwrap();
        err_doc
            .add_feature(
                FeatureKind::Box {
                    corner: [crate::Expr::from("0"), crate::Expr::from("0"), crate::Expr::from("0")],
                    length: "0".into(),
                    width: "10".into(),
                    height: "10".into(),
                    centred: false,
                    operation: Operation::NewBody,
                    turn: None,
                },
                None,
            )
            .unwrap();
        err_doc
            .add_feature(
                FeatureKind::Box {
                    corner: [crate::Expr::from("40"), crate::Expr::from("0"), crate::Expr::from("0")],
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    centred: false,
                    operation: Operation::NewBody,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let mut err_model = Model::new();
        err_model.evaluate(&err_doc);
        assert!(err_model.results[1].error.is_some());
        let err_saved = err_model.saved(&err_doc).expect("partial saved");
        let err_pieces: Vec<Vec<(usize, usize)>> = (0..err_saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
        let (err_thinned, _, _) = err_saved.thinned_without(&err_pieces, 0, &[]).expect("thin partial");
        let err_fallback = Model::adopt_final_only(&err_doc, &err_thinned).expect("errored falls back cleanly");
        assert!(err_fallback.last_recomputed > 0);
        assert_eq!(err_fallback.results[1].error, err_model.results[1].error);

        // 8. When fingerprints are not asked to match (`another-build` mode), the final-only fast path must refuse.
        let another_build = Model::adopt_inner(&doc, &thinned, false, true).expect("fingerprints_match=false falls back cleanly");
        assert!(another_build.last_recomputed > 0);
        assert!(!another_build.has_unkept());
    }

    /// A saved model holding the one state `st`, as [`Model::saved_now`] writes it.
    #[allow(clippy::unwrap_used, clippy::panic)]
    fn saved_state(st: ModelState) -> SavedModel {
        let mut w = Writer::default();
        assert_eq!(w.state(&Arc::new(st)), Some(0));
        let records = json!({
            "features": [], "states": w.states, "model_bodies": w.model_bodies, "names": w.names, "sketches": w.sketches,
            "surface_sheets": w.surface_sheets, "threads": w.threads, "rounds": w.rounds,
            "sketch_key_sets": w.sketch_key_sets, "named_faces": w.named_faces,
        });
        SavedModel { records, bodies: w.bodies }
    }

    /// A state's joint plate weld runs are written and read back as they were; a run of more
    /// points than the kernel gives is refused, as bad data.
    #[test]
    #[allow(clippy::unwrap_used, clippy::panic)]
    fn joint_welds_round_trip_through_a_saved_model() {
        use crate::joint_plate::{JointWeld, JointWeldKind};
        let run = |points: usize| JointWeld {
            feature: 7,
            plate: "Joint plate".into(),
            kind: JointWeldKind::Flare,
            size: None,
            length: 12.5,
            member: Some(1),
            hidden: true,
            points: (0..points).map(|i| Vec3::new(i as f64, 0.5, -50.0)).collect(),
        };
        let welds = vec![run(2), JointWeld { kind: JointWeldKind::Fillet, size: Some(6.0), member: None, hidden: false, ..run(3) }];
        let saved = saved_state(ModelState { joint_welds: welds.clone(), ..Default::default() });
        let states = saved.states().unwrap();
        assert_eq!(states.first().map(|s| &s.joint_welds), Some(&welds));
        // A state without runs writes no key, and reads back none.
        let saved = saved_state(ModelState::default());
        assert!(saved.records["states"][0].get("joint_welds").is_none());
        assert!(saved.states().unwrap()[0].joint_welds.is_empty());
        let saved = saved_state(ModelState { joint_welds: vec![run(crate::joint_plate::MAX_RUN_POINTS + 1)], ..Default::default() });
        assert!(saved.states().is_err());
    }

    /// #35622: a model saved by 0.72.0 or before says nothing of its sketches' side names, which were guessed.
    #[test]
    fn a_saved_sketch_without_the_word_exact_side_names_has_guessed_ones() {
        let mut sketch = solidcraft_sketch::Sketch::new();
        let corners = [(0., 0.), (20., 0.), (20., 10.), (0., 10.)].map(|(x, y)| sketch.add_point(cad_values::Vec2::new(x, y), None).unwrap());
        for i in 0..4 {
            sketch.add_line_pts(corners[i], corners[(i + 1) % 4], None).unwrap();
        }
        let mut doc = Document::new("A");
        doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let mut saved = model.saved(&doc).expect("saved model");
        let guessed = |saved: &SavedModel| Model::adopt(&doc, saved).expect("adopted").state().sketches[0].guessed_side_names;
        assert!(!guessed(&saved));
        let word = saved.records["sketches"][0].as_object_mut().unwrap().remove("exact_side_names");
        assert_eq!(word, Some(Json::Bool(true)));
        assert!(guessed(&saved));
    }
}
