//! Saved weld graphics: manufacturing settings and optional symbols, never features or bodies.
use crate::symbol_drawing::{MAX_DIMENSION_MM, MIN_DIMENSION_MM, Weld};
use crate::weld_tolerance::{Band, Deviation, Family, Joint, Level, Sizes, tolerance};
use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
pub const MAX_WELDS: usize = 1000;
/// The largest id a weld record keeps: the document's feature id limit (`solidcraft_doc::MAX_FEATURE_ID`,
/// which a doc test holds equal).
pub const MAX_FEATURE_ID: u64 = 1 << 52;
/// The longest persistent name a pick keeps: the document's (`solidcraft_doc::persistent_name::MAX_NAME_LEN`,
/// which a doc test holds equal).
pub const MAX_NAME_LEN: usize = 1 << 20;
/// The longest id or system name a point's [`PickSource`] holds, in bytes.
pub const MAX_SOURCE_BYTES: usize = 256;
pub const MAX_PICKS: usize = 256;
/// The most layers a surfacing weld is built in.
pub(crate) const MAX_LAYERS: f64 = 20.0;
pub const TYPES: &[&str] = &["fillet", "butt", "edge", "plug", "spot", "seam", "stud", "surfacing", "tack", "interface"];
/// Pick groups. `backing` is the face of a backing strip a butt weld's root lies on (T50): one face
/// pick, only with a backing root ([`BACKING_ROOTS`]). `start` is the face of a part at the end of
/// the joint a fillet's intermittent lengths start from (T345): one face pick, saved by the weld.
pub const PICK_KINDS: &[&str] = &["line", "groove", "point", "hole", "ring", "area", "backing", "start"];
/// `h2` is the second half's face height of a fillet, read only when `different_halves` is on;
/// saved, it builds the halves even with no `face2` ([`WeldSettings::face2`]).
pub const SIZE_KEYS: &[&str] = &["a", "z", "z1", "z2", "h", "h2", "s", "d", "w", "t", "l", "e", "n", "o"];

/// The most spots a row along an edge lays (W48): a larger count, or a pitch that would give more,
/// is refused.
pub const MAX_ROW_SPOTS: f64 = 10_000.0;
pub const SYMBOL_STANDARDS: &[&str] = &crate::symbol_standard::NAMES;
/// A design's weld symbol standard, read leniently (#24180 W42): one of [`SYMBOL_STANDARDS`], else
/// none, so a standard this build does not know drops the field rather than refusing the design.
pub fn deserialize_design_standard<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.as_ref().and_then(serde_json::Value::as_str).filter(|s| SYMBOL_STANDARDS.contains(s)).map(str::to_owned))
}
/// `x`, `k`, `uu`, `jj`: double-V, double-bevel, double-U and double-J, plates prepared from both
/// faces (ISO 9692-1:2004 Table 2 refs. 2.5, 2.9, 2.7, 2.11), each its own joint; a `u` or `j`
/// welded on both sides is a single U or J sealed from the back (refs. 2.6, 2.10).
pub const GROOVES: &[&str] = &["square", "v", "bevel", "u", "j", "y", "hy", "x", "k", "uu", "jj"];
/// Flare grooves (T350): a round beside a flat face, and two rounds side by side. The record
/// accepts them; the panel does not list them yet (Q277).
pub const FLARE_GROOVES: &[&str] = &["flare_bevel", "flare_v"];
/// [`GROOVES`], then [`FLARE_GROOVES`]: every shape the Weld panel lists under Builds as (15 Dec;
/// Q277 kept the flares out of it until then).
pub const ALL_GROOVES: &[&str] = &["square", "v", "bevel", "u", "j", "y", "hy", "x", "k", "uu", "jj", "flare_bevel", "flare_v"];
/// Butt roots: as welded, melt-through, a backing run, and a backing strip left in place or
/// taken off after welding (ISO 2553:2019 supplementary symbols M and MR; T50).
pub const ROOTS: &[&str] = &["as_welded", "melt_through", "backing_run", "backing_permanent", "backing_removable"];
/// How a bead turns its path's corners (`corners`): run on to a sharp mitre, rounded (bent round
/// the corner's inside like a flat bar, its outside an arc as wide as the bead), or wrapped (the
/// section turned about the path's corner).
pub const CORNERS: &[&str] = &["mitred", "rounded", "wrapped"];

/// The sides of a corner between bends a weld can lie on ([`WeldSettings::corner_sides`]); `middle`: the pick tells
/// neither, so the weld lies on the inside, told.
pub const CORNER_SIDES: &[&str] = &["inside", "outside", "middle"];

/// What is put in a butt weld's root before welding ([`WeldSettings::root_insert`]).
pub const ROOT_INSERTS: &[&str] = &["spacer", "consumable"];

/// How a smooth surfacing layer ends at its edges ([`WeldSettings::smooth_edges`]): square to the face, run out at 45°
/// or rounded.
pub const LAYER_EDGES: &[&str] = &["square", "run_out", "rounded"];

/// One corner of a weld's path turned on its own (pg2 W2: clicked in the Weld panel's preview).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CornerAt {
    /// The corner's point, as the build read it.
    pub at: [f64; 3],
    /// How it turns, one of [`CORNERS`].
    pub corners: String,
}
/// The roots on a backing strip, the only ones a `backing` pick goes with.
pub const BACKING_ROOTS: &[&str] = &["backing_permanent", "backing_removable"];
/// ISO 6947:2019 main welding positions.
pub const POSITIONS: &[&str] = &["PA", "PB", "PC", "PD", "PE", "PF", "PG", "PH", "PJ", "PK"];
/// Quality-level standards, each with levels B, C and D; saved as e.g. `ISO 10042-C`.
pub const QUALITY_STANDARDS: &[&str] = &["ISO 5817", "ISO 10042", "ISO 13919-1", "ISO 13919-2"];

/// A design's execution class to EN 1090-2 (#24180 W43): the class name only. It changes no weld; the weld check says
/// where a weld's quality level is lower than it asks for ([`crate::weld_grade::below_class`], W69).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionClass {
    #[serde(rename = "EXC1")]
    Exc1,
    #[serde(rename = "EXC2")]
    Exc2,
    #[serde(rename = "EXC3")]
    Exc3,
    #[serde(rename = "EXC4")]
    Exc4,
}
impl ExecutionClass {
    pub const ALL: [ExecutionClass; 4] = [Self::Exc1, Self::Exc2, Self::Exc3, Self::Exc4];
    /// Its name, `EXC1` to `EXC4`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Exc1 => "EXC1",
            Self::Exc2 => "EXC2",
            Self::Exc3 => "EXC3",
            Self::Exc4 => "EXC4",
        }
    }
    /// The class named `name`, if it is one.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }
}
/// A saved execution class, read leniently: a name this build does not know is dropped rather than
/// refusing the design.
pub fn deserialize_execution_class<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<ExecutionClass>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.as_ref().and_then(serde_json::Value::as_str).and_then(ExecutionClass::named))
}
pub const NDT_METHODS: &[&str] = &["VT", "PT", "MT", "UT", "RT"];
/// A label shown in place of W<n>.
pub const MAX_LABEL_BYTES: usize = 16;
/// The longest joint standard's number and the longest weld code, each.
pub const MAX_JOINT_TEXT_BYTES: usize = 64;
const MAX_NUMBER: u32 = 1_000_000;
/// Size names belonging to the chosen type.
pub fn size_keys(weld_type: &str) -> &'static [&'static str] {
    match weld_type {
        "fillet" => &["a", "z", "z1", "z2", "h", "h2", "s"],
        // t: a floating groove's plate thickness, its depth (it has no plates to read it from);
        // a, z: an added fillet's throat or legs (`add_fillet`, guide BT08); w: the toes' width
        // across a touching mitre (B18)
        "butt" => &["h", "s", "t", "a", "z", "w"],
        // s: the depth into the plates (ISO 2553:2019 5.10, Table 6 No. 7)
        "edge" => &["w", "h", "c", "s"],
        // (s: a stake weld's depth into the web)
        "seam" => &["w", "l", "s"],
        // s: the depth of filling of a hole not filled full (ISO 2553:2019 5.6, 5.7)
        "plug" => &["h", "s", "e"],
        // a row of spots along an edge (W48): `o` in from it, by pitch `e` or count `n`
        "spot" => &["d", "e", "n", "o"],
        "stud" => &["d", "e"],
        "surfacing" => &["t", "w", "n"],
        "tack" => &["l", "e", "n"],
        _ => &[],
    }
}
/// Intermittent elements; pitch is measured centre to centre in millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeldSpans {
    pub count: u32,
    pub length_mm: f64,
    pub pitch_mm: f64,
}
/// The depth a partial penetration butt weld has at one place along its joint (W25).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthAt {
    /// Where, in millimetres from the weld's start, as From/To's start.
    pub at: f64,
    /// How deep the weld is there (mm), as the size `s`.
    pub depth: f64,
}
/// How much longer the run between two depths is than the change between them, at least: AWS D1.1:2025 4.9.2,
/// a groove weld's transition in depth to zero over a distance not less than four times its depth. Taken for
/// any change of depth, and for ISO documents too, which give none.
const DEPTH_RUN: f64 = 4.0;
/// Whether `depths` run from place to place along a weld whose size `s` is `first`, none of them too steeply
/// ([`DEPTH_RUN`]).
fn depths_valid(depths: &[DepthAt], first: Option<f64>) -> Result<(), String> {
    let within = |d: &DepthAt| d.at.is_finite() && (0.0..=MAX_DIMENSION_MM).contains(&d.at) && dimension(d.depth);
    if depths.len() < 2 || !depths.iter().all(within) || depths.windows(2).any(|pair| matches!(pair, [a, b] if b.at <= a.at)) {
        return Err("depths along a weld are at two places or more, each farther from its start than the one before, and over 0".into());
    }
    if depths.first().map(|d| d.depth) != first {
        return Err("the size s of a weld with depths along it is the first one".into());
    }
    for pair in depths.windows(2) {
        let [a, b] = pair else { continue };
        let (change, run) = ((a.depth - b.depth).abs(), b.at - a.at);
        // (rounded lengths from a design in inches meet the limit)
        if DEPTH_RUN * change > run + 1e-6 {
            let needed = DEPTH_RUN * change;
            return Err(format!(
                "the depth changes by {change:.2} mm in {run:.2} mm: it needs {needed:.2} mm, four times the change (AWS D1.1:2025 4.9.2)"
            ));
        }
    }
    Ok(())
}
impl WeldSpans {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=10000).contains(&self.count) || ![self.length_mm, self.pitch_mm].into_iter().all(|v| v.is_finite() && v > 0.) {
            return Err("spans need count 1..=10000 and positive finite length and pitch".into());
        }
        Ok(())
    }
}
/// One length of a weld's intermittent row set on its own (6d), named by its number in the row
/// (1: the first from the weld's start). What it leaves unset follows the row; an edit whose
/// length the row no longer has is kept and told, not built.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeldSection {
    pub number: u32,
    /// A length of the other side's row (a fillet on both sides).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub other_side: bool,
    /// Where it starts, in millimetres from the path's start, as From/To's start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// Its start end's and last end's shapes, each on its own (unlike the weld's `ends`, which
    /// shapes its last end too where `last_end` is none); none: the weld's start end and last end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_end: Option<String>,
    /// Left out (the Weld panel's Instances to skip).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip: bool,
}
/// A floating weld's path (T79): curves of one sketch, by id, chained end to end from the first
/// one's start, and closed contours of it. The weld is built along them as they are drawn now, so
/// it follows the sketch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeldPath {
    /// The sketch's feature id.
    pub sketch: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<String>,
    /// Closed contours picked whole, each by the curves of its outer loop (found again as a
    /// feature's profiles are, [`crate::ProfileSel::Curves`]): the weld runs round each, a
    /// surfacing weld fills it, its holes left out. Left out of the file when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contours: Vec<Vec<String>>,
}
impl WeldPath {
    /// As many curves as a sweep's path takes.
    pub const MAX_CURVES: usize = 1000;
    const MAX_ID_BYTES: usize = 256;

    /// It names its sketch alone: tacks at points of the sketch with no curve picked (W89).
    pub fn names_nothing(&self) -> bool {
        self.curves.is_empty() && self.contours.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        let ids = || self.curves.iter().chain(self.contours.iter().flatten());
        if ids().count() > Self::MAX_CURVES || self.contours.iter().any(Vec::is_empty) {
            return Err(format!("a weld's path needs 1 to {} sketch curves", Self::MAX_CURVES));
        }
        if ids().any(|id| id.is_empty() || id.len() > Self::MAX_ID_BYTES || id.chars().any(char::is_control)) {
            return Err("a weld's path names a curve by an id that is empty, too long or has control characters".into());
        }
        Ok(())
    }
}
/// Fixed points or exact topology references in the body/index form used by other commands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeldPick {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    /// The persistent name of the face or edge picked (`F2:+z`, `F1:+x|F1:+z`), which finds it
    /// again after its part changes (`solidcraft_doc::weld_follow`, T80). Older designs have none: their
    /// picks are named the first time the weld follows its parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where the click sits on its part, so that it goes with it (`solidcraft_doc::weld_follow`). Set when the
    /// weld is made; older designs have it for the places of spots, studs and seams on flat faces alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_edges: Option<FromEdges>,
    /// The id a spot weld's point has in the system it came from (#24180), kept for good: on the
    /// point, so spots that share one weld keep their own ids, and apart from the weld's label,
    /// which the user may change. On a fixed point of a spot weld only. Older designs have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PickSource>,
}
/// Where a spot weld's point came from ([`WeldPick::source`]): its id there, and the system (the
/// originating program or data set, as the user named it; never a file's path). The two together
/// identify the spot: one id is used once in a system, and once among the points with no system.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PickSource {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}
impl PickSource {
    pub fn validate(&self) -> Result<(), String> {
        let text = |t: &str| !t.is_empty() && t.len() <= MAX_SOURCE_BYTES && t.trim() == t && !t.chars().any(char::is_control);
        if !text(&self.id) || self.system.as_deref().is_some_and(|system| !text(system)) {
            return Err(format!(
                "a point's source id and system are 1 to {MAX_SOURCE_BYTES} bytes of text, with no control characters or spaces around them"
            ));
        }
        Ok(())
    }
}
impl std::fmt::Display for PickSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.system {
            Some(system) => write!(f, "`{}` of `{system}`", self.id),
            None => write!(f, "`{}`", self.id),
        }
    }
}
/// A circle that a click on something round is kept by ([`FromEdges::round`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FromCircle {
    /// The persistent name of the edge it is.
    pub edge: String,
    /// Its centre, and the point 1 mm from there along its axis, in the part's own frame.
    pub axis: [[f64; 3]; 2],
}
/// The point of a sketch that a fixed point was put at ([`FromEdges::sketch`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FromSketch {
    /// The sketch's feature id.
    pub sketch: u64,
    /// The point's id in it; a 3D curve's: the curve's id, a colon and which of its points.
    pub point: String,
    /// Where the sketch had it then. A fixed point that is elsewhere now has left it.
    pub at: [f64; 3],
    /// The point lies on a part in a further place of its component, as the sketch's lies on that part in its first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub placed: bool,
}
/// Where a click sits on its part ([`WeldPick::from_edges`]): its place in the part's own frame, and on a flat face
/// or a straight edge its distances from what bounds it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FromEdges {
    /// A face's, or those of the flat face a fixed point lies on: the persistent names of two straight edges of it.
    /// None on a curved face.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<String>,
    /// How far in from each of them, square to it, mm; a straight edge's: how far along it from its start and
    /// from its end.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inward: Vec<f64>,
    /// How long each of `edges` was, mm.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lengths: Vec<f64>,
    /// The place in the part's own frame, which a move or a turn of the part carries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// A fixed point's: the part it goes with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The persistent name of the corner a fixed point is, or of the face it lies on; an edge's: of its start; a
    /// face's clicked for a fillet: of its edge that the weld runs along, which a later cut may leave in several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// An edge's: the one other part it touches there, whose joint the click means; one's clicked beside its joint, and a
    /// face's picked alone for a fillet: the part it is welded to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beside: Option<String>,
    /// How far from its joint with `beside` such a click was, mm: a part joined into another is known again
    /// by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub away: Option<f64>,
    /// A fillet's, tacks', a butt or an edge weld's: how long the joint it was made at was, mm, the openings in it included: joined into a longer part since,
    /// that joint alone is welded still (W948).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long: Option<f64>,
    /// On a round edge or face, a post's foot or a pipe's side: the circle nearest the click, then the one at the other end
    /// of that face. They take it along where the part is drawn or aligned elsewhere, which `at` does not know of.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub round: Vec<FromCircle>,
    /// A fixed point's put at a point of a sketch: which one, whose changes it follows before its part's (W89).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sketch: Option<FromSketch>,
}
impl FromEdges {
    /// Whether it can say where a click on a face (`face`) or a fixed point (`point`) sits, else one on an edge.
    fn valid(&self, face: bool, point: bool) -> bool {
        let named = |n: &String| !n.is_empty() && n.len() <= MAX_NAME_LEN;
        let measured = |v: &f64| v.is_finite() && v.abs() < 1e9;
        let edges = match self.edges.len() {
            0 => self.lengths.is_empty() && (self.inward.is_empty() || (self.inward.len() == 2 && !face && !point)),
            2 => (face || point) && self.inward.len() == 2 && matches!(self.lengths.len(), 0 | 2),
            _ => false,
        };
        // (a tack on a sketch alone goes with no part)
        let sketch = self.sketch.as_ref().is_none_or(|s| (face || point) && named(&s.point) && s.at.iter().all(measured));
        edges
            && sketch
            && (self.part.is_some() == point || (point && self.sketch.is_some()))
            && self.edges.iter().chain(&self.part).chain(&self.on).chain(&self.beside).all(named)
            && self.round.len() <= 2
            && self.round.iter().all(|c| named(&c.edge) && c.axis.iter().flatten().all(measured))
            && self.inward.iter().chain(&self.lengths).chain(self.at.iter().flatten()).chain(&self.away).chain(&self.long).all(measured)
    }
}
impl WeldPick {
    pub fn validate(&self) -> Result<(), String> {
        let points = [self.point, self.edge, self.face];
        if points.iter().flatten().count() > 1 || points.iter().flatten().flatten().any(|v| !v.is_finite() || v.abs() >= 1e9) {
            return Err("a pick accepts at most one finite point, edge or face coordinate".into());
        }
        if self.name.as_ref().is_some_and(|n| n.is_empty() || n.len() > MAX_NAME_LEN) {
            return Err("a pick's name must be 1 byte to 1 MiB long".into());
        }
        if let Some(from) = &self.from_edges
            && !from.valid(self.face.is_some(), self.point.is_some())
        {
            return Err("a place's edges need names 1 byte to 1 MiB long, finite distances and a point on a face, an edge or a part".into());
        }
        if let Some(source) = &self.source {
            source.validate()?;
            if self.point.is_none() {
                return Err("a source id belongs to a fixed point".into());
            }
        }
        if self.point.is_some() {
            if self.body.is_some() || self.index.is_some() || self.name.is_some() {
                return Err("a fixed point has no body, index or name".into());
            }
        } else if self.body.as_ref().is_none_or(|b| b.trim().is_empty() || b.len() > 1024) || self.index.is_none_or(|i| i > 1_000_000) {
            return Err("an edge or face pick needs body and index".into());
        }
        Ok(())
    }
}
/// A weld's treatment, in the user's words: what the WPS or drawing asks for, not values the app
/// picks or checks (#24180 W39).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeldTreatment {
    /// Pre-heat, e.g. `min 100 °C`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preheat: Option<String>,
    /// Interpass temperature, e.g. `max 250 °C`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interpass: Option<String>,
    /// Post-weld heat treatment, e.g. `stress relief 580 °C 2 h`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pwht: Option<String>,
    /// Low-hydrogen consumables and practice required.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub low_hydrogen: bool,
}
/// Non-destructive testing: each method's extent in per cent of the weld, and a free note.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeldNdt {
    pub methods: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}
/// The other side's own weld, where a weld on both sides differs from side to side (ISO 2553:2019
/// 4.4.3 and 5.4.2: each side of a double-sided weld is given, and dimensioned, on its own): its
/// type, groove shape, penetration, face (each half's), blended toes and sizes, its own intermittent lengths, and
/// the ones of its row set or left out ([`WeldSection::other_side`]). Everything else is the arrow
/// side's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeldOtherSide {
    pub weld_type: String,
    pub groove: String,
    pub penetration: String,
    pub face: String,
    pub size_by_leg: bool,
    pub size: BTreeMap<String, f64>,
    /// Its toes blended. Left out of the file when off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub blend_toes: bool,
    /// Its own intermittent lengths (AWS A2.4:2012 Figure 10(B)); `Some(None)`, `null` in the file:
    /// continuous, whatever the arrow side is. None: laid as the arrow side. Left out of the file
    /// when none.
    #[serde(deserialize_with = "own_spans", skip_serializing_if = "Option::is_none")]
    pub spans: Option<Option<WeldSpans>>,
    /// A fillet's second half's face on this side, its height the size `h2`: given, each half of its face is set on its
    /// own ([`WeldSettings::face2`]). None: one face, whatever the arrow side's halves are. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face2: Option<String>,
}
/// A `null` that is there says continuous: only a key left out is none.
fn own_spans<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Option<WeldSpans>>, D::Error> {
    Option::deserialize(from).map(Some)
}
impl Default for WeldOtherSide {
    fn default() -> Self {
        Self::of(&WeldSettings::default())
    }
}
impl WeldOtherSide {
    /// The side `s` describes, as the other side of another weld, laid in that weld's lengths.
    pub fn of(s: &WeldSettings) -> Self {
        Self {
            weld_type: s.weld_type.clone(),
            groove: s.groove.clone(),
            penetration: s.penetration.clone(),
            face: s.face.clone(),
            size_by_leg: s.size_by_leg,
            size: s.size.clone(),
            blend_toes: s.blend_toes,
            spans: None,
            face2: s.face2.clone().filter(|_| s.different_halves && s.weld_type == "fillet"),
        }
    }
}
/// Values evaluated at creation: millimetres except count and density (kg/m³).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeldSettings {
    pub weld_type: String,
    pub symbol_standard: String,
    pub groove: String,
    pub penetration: String,
    pub root: String,
    /// How high the bead of a `melt_through` root stands under the plates, mm: the least root reinforcement asked,
    /// which the symbol then gives (ISO 2553:2019 4.5.5). None: [`crate::weld_build::ROOT_BEAD`], and no number on the
    /// symbol. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_height: Option<f64>,
    /// What is put in a butt weld's root before welding, one of [`ROOT_INSERTS`]: a spacer between the edges, or an
    /// insert that melts into the root bead (ISO 2553:2019 Table 3 No. 8 and 9). On the weld and its symbol only,
    /// never a body. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_insert: Option<String>,
    /// Its material and dimensions, for the symbol's tail (ISO 2553:2019 Table 3, footnote g). Left out of the file
    /// when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_insert_note: Option<String>,
    pub tack_mode: String,
    /// The backing run is welded after the groove (a back run, ISO 2553:2019 Table 3 No. 5 a), not
    /// before it (a backing weld, 5 b); read only with the `root` "backing_run". Left out of the
    /// file when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub back_run_after: bool,
    /// A resistance spot weld of an older design, which laid its spots across any gap between the sheets: they stay
    /// where they are laid across more than a new spot weld may bridge, and that is told. Set as such a design is read
    /// (`keep_spots_apart` in `format.rs`) and kept until its spots are edited. Left out of the file when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spots_apart: bool,
    pub root_gap: Option<f64>,
    pub add_fillet: bool,
    pub picks: BTreeMap<String, Vec<WeldPick>>,
    pub size: BTreeMap<String, f64>,
    pub face: String,
    /// The second half's face (flat, convex or concave) of a fillet weld whose `different_halves`
    /// is on, its height the size `h2` (W23); none: the first half's. The halves are built only
    /// for a fillet with `different_halves` on and `face2` or `h2` saved (`h2` none: the first
    /// half's `h`; neither saved: 0.5 mm each); `different_halves` alone builds the one arc. Left
    /// out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face2: Option<String>,
    pub size_by_leg: bool,
    pub blend_toes: bool,
    pub sheet_picked: bool,
    pub tangent_chain: bool,
    pub spans: Option<WeldSpans>,
    pub both_sides: bool,
    pub staggered: bool,
    pub sharp_mitre: bool,
    /// An edge weld's cap wrapped round its path's corners instead of following the material.
    pub wrap_corners: bool,
    /// How the bead turns its path's corners, one of [`CORNERS`] (pg2, 12 Dec: edge welds and
    /// fillets share it); empty, as older designs: the type's own (`wrap_corners`, `sharp_mitre`).
    /// Left out of the file when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub corners: String,
    /// Corners turned on their own, against `corners` (pg2 W2); "Wrap all corners" clears them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corners_at: Vec<CornerAt>,
    /// Where each of `corners_at` sits on a part, in the same order, so that it goes with it as a fixed point does
    /// ([`FromEdges`]). Left out of the file when empty, as in older designs, whose corners stay where they were.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub corners_from: Vec<FromEdges>,
    /// For each pick (the groups by name, `start` left out) the side of its corner between bends that a butt weld lies on in
    /// the cutout there (with full penetration: was clicked on), one of [`CORNER_SIDES`], empty for a pick on none: as clicked when the
    /// weld was made or its picks were changed, so it stays there when the part moves or changes. A corner lies on the
    /// side of its first pick that tells one; one word alone is every pick's. `side` "other" lays it on the other one.
    /// Under an open seam between its walls it is not read: partial penetration there fills the corner from its root.
    /// Left out of the file when empty, as for every other weld.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub corner_sides: Vec<String>,
    /// Of a weld over a contact area: how many bodies cut off its parts lay against another of them when it was made, so
    /// that one cut off since is told (W34). None for any other weld, and for one saved before this was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut_off: Option<usize>,
    pub merge_crossing: bool,
    pub different_halves: bool,
    pub field_weld: bool,
    /// It runs round three sides of a part: a mark on the symbol alone, where its standard has one (GB/T 324-2008
    /// T3 No. 7). Left out of the file when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub three_sides: bool,
    pub all_around: bool,
    /// The user keeps the all-around mark off: a weld that runs closed round its joint does not get
    /// it by itself ([`crate::weld_build::build_record`], T326). Left out of the file when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub all_around_kept_off: bool,
    pub passes_shown: bool,
    /// The pass layout shown when `passes_shown` is on: passes per layer, root first (none: one
    /// pass). Fillet, butt, edge, plug and surfacing welds only ([`crate::weld_passes`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<u32>,
    /// Each layer of passes no taller than this (mm), which sets the layers where no `passes` are
    /// saved; none: from the standard, where the weld is taller than one pass lays
    /// ([`crate::weld_passes::auto_layout`]). Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass_height: Option<f64>,
    /// The layers of passes stand side by side across the joint instead of stacked up out of it.
    /// Left out of the file when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub passes_vertical: bool,
    pub penetration_shown: bool,
    pub side: String,
    /// The shape of the weld's start end (square, tapered or rounded), and of its last end too
    /// when `last_end` is none; each intermittent length's ends likewise.
    pub ends: String,
    /// The shape of the weld's last end, where it differs from its start's (`ends`). Left out of
    /// the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_end: Option<String>,
    pub process: Option<String>,
    pub spot_look: String,
    /// A resistance seam's nugget depth (T353): the fraction, over 0 and under 1, of each of its
    /// two sheets the nugget reaches into from the faying face; none: half
    /// ([`crate::weld_seam::NUGGET_DEPTH`]). Drawn when `spot_look` shows the nugget. Left out of
    /// the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nugget_depth: Option<f64>,
    /// How deep a fusion spot or seam reaches into the last of its sheets (Q133): the fraction of that
    /// sheet, over 0 and at most 1, where it melts through; none: half ([`crate::weld_fusion::DEPTH`]).
    /// A stake weld's depth is its size `s`. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fusion_depth: Option<f64>,
    /// A resistance seam laid as single spots, one every so many mm along it (Q110), overlapping where that is
    /// under its width; none: one band. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seam_pitch: Option<f64>,
    /// The shape of a fusion spot's or seam's melted zone, `straight` or `tapered`, where it is not its
    /// process's own (Q132). Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fusion_shape: Option<String>,
    /// The shape of a projection weld's projections where they are not round (W15), with the sizes beside `d`, which
    /// is a long one's width or a ring's outer diameter; read only with a projection welding process (23). Left out of
    /// the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projection: Option<crate::weld_projected::ProjectionForm>,
    pub reference_plane: String,
    pub density: Option<f64>,
    /// How far neighbouring bead rows of a surfacing layer lap, mm (0: they only touch; none: half a row), or
    /// blended toes run out over the parts.
    pub overlap: Option<f64>,
    /// How a smooth surfacing layer ends at its edges, one of [`LAYER_EDGES`] (Q195). None: rounded on a part, square on
    /// a sketch, as older designs. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smooth_edges: Option<String>,
    /// The user's own silent bands by deviation key (`weld_tolerance::Deviation::key`), mm or
    /// degrees; empty = the standards' values. Left out of the file when empty, so files without
    /// it read as before.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tolerances: BTreeMap<String, f64>,
    /// The expressions fields were given that name a parameter (#24180 W35), by field: `size.<key>`,
    /// `spans.length_mm`, `spans.pitch_mm`, `density`, `overlap`, `root_gap`, `root_face`,
    /// `root_radius` or `pass_height`, and `other_side.size.<key>` for the other side's own weld. The field holds what its expression came to when last
    /// evaluated, and follows the parameters it names
    /// ([`WeldSettings::followed`]). Left out of the file when empty.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub expressions: BTreeMap<String, String>,
    /// The length unit the bare numbers of an expression are in, by the same field: the design's when it was typed. One
    /// without is read in mm, as every one saved up to 0.77.0 was. Left out of the file when empty.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub expression_units: BTreeMap<String, String>,
    /// ISO 6947 position, one of [`POSITIONS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    /// Quality level, `<one of QUALITY_STANDARDS>-<B|C|D>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Welding procedure specification reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wps: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ndt: Option<WeldNdt>,
    /// The number of the standard the joint is made to, and the weld's code in it, as the user typed them: the head of
    /// the symbol where the standard writes it as text ([`Self::written`]), which has none without both. Left
    /// out of the file while empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joint_standard: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weld_code: Option<String>,
    /// Free text for the symbol's tail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail_text: Option<String>,
    /// How its face is finished after welding, one of [`crate::symbol_standard::FINISHINGS`]: a letter by the
    /// contour sign where the symbol's standard has one (JIS Z 3021:2016 Table 3 No. 14 to 17); no bead is
    /// built otherwise for it. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finishing: Option<String>,
    /// Filler metal designation, e.g. `ISO 14341-A G 3Si1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filler: Option<String>,
    /// Heat treatment and hydrogen control (#24180 W39): pre-heat, interpass, post-weld heat
    /// treatment, low hydrogen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub treatment: Option<WeldTreatment>,
    /// This weld's process texture switched off (Q266); otherwise its process's look shows
    /// ([`crate::weld_process::look_of`]). Left out of the file when off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub plain_texture: bool,
    /// The colour its beads are shown and exported in (W68), sRGB; it replaces the process's
    /// tints, not its ripples. None: weld blue. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bead_colour: Option<[u8; 3]>,
    /// A spot weld's spots labelled once, d ○ n (e) (ISO 2553:2019 5.8), where they lie evenly
    /// spaced in a row ([`WeldSettings::spot_row`]); otherwise, and by default, one symbol per
    /// spot. A stud or plug weld's too, whose symbol then has their number and spacing (5.6, 5.11). Left out of the
    /// file when off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spots_grouped: bool,
    /// How its symbol looks in the 3D view (W79): a part left unset takes the design's default
    /// ([`crate::weld_symbol_place::Look`]). Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol_look: Option<crate::weld_symbol_place::Look>,
    /// What its symbol says whatever the weld is, set by hand (AlexanderMech, 22 Dec 2026): the bead and
    /// the lists do not read it, and what is not set follows the weld as built. Left out of the file
    /// when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol_by_hand: Option<crate::weld_symbol_by_hand::SymbolByHand>,
    /// The stretch of its joint the weld runs along, where another part stands on the joint and
    /// cuts it (T241): its start and end as fractions of the joint's run between the two parts
    /// alone ([`crate::weld_joints::find_joints`]), `0 <= start < end <= 1`. None: the whole run.
    /// Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stretch: Option<[f64; 2]>,
    /// Which run of its two faces the weld lies along, where they meet in more than one (a wall's
    /// edge crossing a hole in the face it stands on): `[place, runs]`, its place among those runs,
    /// counted from 0 in the order [`crate::weld_joints::find_joints`] gives them, which each
    /// part's own edges fix, so it holds as the parts move (T216), and how many runs there were.
    /// The weld is refused when the faces no longer meet in that many runs, so a run that is gone
    /// never moves it onto another (until it names its run with its faces, T306). None where the
    /// faces meet once. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact: Option<[usize; 2]>,
    /// With `both_sides`: the other side's own weld where it differs from the arrow side's. None:
    /// the same weld on both sides. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_side: Option<WeldOtherSide>,
    /// The part of its path the weld covers (From/To): where it starts, in millimetres from the
    /// path's start (the end the saved `start` pick touches), and how long it is. Fillet, butt,
    /// edge and seam welds on one straight run or one edge. None: the whole path. Left out of the
    /// file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extent: Option<[f64; 2]>,
    /// What the weld runs from and to (W32): faces, corners and planes it follows. `extent` is then what
    /// they last measured, and the number typed at an end without one. Fillet, butt, edge and seam welds.
    /// Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<crate::weld_limits::WeldLimits>,
    /// The other side's From/To, where the limits measured another one there than `extent`: given for one
    /// build, never saved.
    #[serde(skip)]
    pub other_extent: Option<[f64; 2]>,
    /// Lengths of the intermittent row (`spans`) set on their own or left out (6d). Left out of the
    /// file when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<WeldSection>,
    /// The depths of a partial penetration butt weld between plates at places along its joint, in order from
    /// the weld's start, straight from one to the next (W25): the first is the size `s` too, and it stays the
    /// same before the first place and after the last. Left out of the file when empty: one depth, `s`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depths: Vec<DepthAt>,
    /// A floating weld's path (T79): sketch curves in place of picks on parts. Left out of the
    /// file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<WeldPath>,
    /// A floating weld's angle in degrees, over 0 and under 180: a fillet's between its legs
    /// (Q183), a groove's opening α (V, Y) or bevel β (bevel, half-Y, U, J). None: 90 for a
    /// fillet, the groove's own ([`crate::weld_float::groove_dims`]). Left out of the file when
    /// none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// A floating groove's root face `c` and the radius `R` at a U's or J's root, in millimetres.
    /// None: the groove's own ([`crate::weld_float::groove_dims`]). Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_face: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_radius: Option<f64>,
    /// A floating weld's second leg (a groove's depth) below the sketch's plane, not above it
    /// (Q181). Left out of the file when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub flip_up: bool,
    /// The weld-on part a stud weld holds (W207): what it is, its name and how its weld looks. None: a stud weld as
    /// its process makes it. Left out of the file when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_part: Option<OnPart>,
    /// The joint is welded from its other side too, by a weld of its own: set on both halves of such a weld
    /// ([`Self::sides_apart`]) for each build; never saved.
    #[serde(skip)]
    pub far_welded: bool,
    /// Two places on the arrow side's path, in the order its lengths run: the other side of a butt weld or a fillet round
    /// a tube runs the same way. Set for each build; never saved.
    #[serde(skip)]
    pub near_way: Option<[[f64; 3]; 2]>,
    /// The same of every path of the arrow side, for a fillet round several tubes. Set for each build; never saved.
    #[serde(skip)]
    pub near_ways: Option<Vec<crate::weld_fillet::PathWay>>,
    /// The design's butt and edge welds beside a fillet, which it runs on over where they lie flush in
    /// their parts (B42-1). Given by the app for each build, read from the design as it is; never saved.
    #[serde(skip)]
    pub over: Vec<WeldSettings>,
    /// The design is in inches or feet: a standard that gives its values in both units is read in inches (W30, W70).
    /// Given by the app for each build, as `over`; never saved.
    #[serde(skip)]
    pub inches: bool,
    /// Its parts that a later Split Body cut in halves the weld goes on over: the names of each one's bodies now, the
    /// picked one first (W643). Given for each build, read from the design as it is; never saved.
    #[serde(skip)]
    pub halves: Vec<Vec<String>>,
}
/// The fields of [`WeldSettings`] other than sizes that keep an expression (#24180 W35); a size
/// keeps one as `size.<key>`.
pub const EXPRESSED: [&str; 10] = [
    "size.<key>",
    "other_side.size.<key>",
    "spans.length_mm",
    "spans.pitch_mm",
    "density",
    "overlap",
    "root_gap",
    "root_face",
    "root_radius",
    "pass_height",
];
/// The longest expression a weld keeps, in bytes.
pub const MAX_EXPRESSION_LEN: usize = 1000;
/// The longest name of a unit one is read in, in bytes.
const MAX_UNIT_LEN: usize = 16;

/// What an expressed field's expression must evaluate to (#24180 W35); the design's expression
/// evaluator maps it onto its own kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpressedKind {
    /// A length in millimetres.
    Length,
    /// A plain number: a count or a density.
    Number,
}

/// What an expressed field's expression evaluates to: a count or a density are plain numbers,
/// everything else a length. `None` for a field that keeps no expression.
fn expressed_kind(field: &str) -> Option<ExpressedKind> {
    use ExpressedKind::{Length, Number};
    // the other side's own weld keeps its sizes' alone
    let field = field.strip_prefix("other_side.").filter(|f| f.starts_with("size.")).unwrap_or(field);
    match field.split_once('.') {
        Some(("size", "n")) => Some(Number),
        Some(("size", key)) => SIZE_KEYS.contains(&key).then_some(Length),
        Some(("spans", "length_mm" | "pitch_mm")) => Some(Length),
        None if field == "density" => Some(Number),
        None if matches!(field, "overlap" | "root_gap" | "root_face" | "root_radius" | "pass_height") => Some(Length),
        _ => None,
    }
}

impl Default for WeldSettings {
    fn default() -> Self {
        Self {
            weld_type: "fillet".into(),
            symbol_standard: "iso2553_2019_a".into(),
            groove: "v".into(),
            penetration: "full".into(),
            root: "as_welded".into(),
            root_height: None,
            root_insert: None,
            root_insert_note: None,
            tack_mode: "pitch".into(),
            back_run_after: false,
            spots_apart: false,
            root_gap: None,
            add_fillet: false,
            picks: BTreeMap::new(),
            size: [("a".into(), 3.)].into_iter().collect(),
            face: "convex".into(),
            face2: None,
            size_by_leg: false,
            blend_toes: false,
            sheet_picked: false,
            tangent_chain: false,
            spans: None,
            both_sides: false,
            staggered: false,
            sharp_mitre: false,
            wrap_corners: false,
            corners: String::new(),
            corners_at: Vec::new(),
            corners_from: Vec::new(),
            corner_sides: Vec::new(),
            merge_crossing: true,
            different_halves: false,
            field_weld: false,
            three_sides: false,
            all_around: false,
            all_around_kept_off: false,
            passes_shown: false,
            passes: Vec::new(),
            pass_height: None,
            passes_vertical: false,
            penetration_shown: false,
            side: "arrow".into(),
            ends: "square".into(),
            last_end: None,
            process: None,
            spot_look: "marks".into(),
            nugget_depth: None,
            fusion_depth: None,
            seam_pitch: None,
            fusion_shape: None,
            projection: None,
            reference_plane: "sketch".into(),
            density: None,
            overlap: None,
            smooth_edges: None,
            tolerances: BTreeMap::new(),
            expressions: BTreeMap::new(),
            expression_units: BTreeMap::new(),
            position: None,
            quality: None,
            wps: None,
            ndt: None,
            joint_standard: None,
            weld_code: None,
            tail_text: None,
            finishing: None,
            filler: None,
            treatment: None,
            plain_texture: false,
            bead_colour: None,
            spots_grouped: false,
            symbol_look: None,
            symbol_by_hand: None,
            stretch: None,
            contact: None,
            other_side: None,
            extent: None,
            sections: Vec::new(),
            depths: Vec::new(),
            path: None,
            angle: None,
            root_face: None,
            root_radius: None,
            flip_up: false,
            on_part: None,
            far_welded: false,
            near_way: None,
            near_ways: None,
            limits: None,
            other_extent: None,
            over: Vec::new(),
            inches: false,
            halves: Vec::new(),
            cut_off: None,
        }
    }
}
impl WeldSettings {
    /// The other side's weld (`other_side`) as settings of its own: a weld on the other side
    /// alone, with the arrow side's picks. Where the two types read their joint from different
    /// pick groups (a fillet's `line`, a groove weld's `groove`), the arrow side's group names the
    /// other side's joint too.
    pub(crate) fn other_settings(&self) -> Option<WeldSettings> {
        let o = self.other_side.as_ref()?;
        let mut other = WeldSettings {
            weld_type: o.weld_type.clone(),
            groove: o.groove.clone(),
            penetration: o.penetration.clone(),
            face: o.face.clone(),
            size_by_leg: o.size_by_leg,
            size: o.size.clone(),
            blend_toes: o.blend_toes,
            spans: o.spans.clone().unwrap_or_else(|| self.spans.clone()),
            // (only the same weld on both sides is staggered)
            staggered: false,
            // the row's lengths set or left out on this side (a one-sided weld's row is its own)
            sections: self.sections.iter().filter(|e| e.other_side).map(|e| WeldSection { other_side: false, ..e.clone() }).collect(),
            // (its one depth is its own size `s`)
            depths: Vec::new(),
            // a face set on each half (W23) is each side's own
            face2: o.face2.clone(),
            different_halves: o.face2.is_some(),
            both_sides: false,
            side: "other".into(),
            other_side: None,
            extent: self.other_extent.or(self.extent),
            other_extent: None,
            ..self.clone()
        };
        for (from, to) in [("line", "groove"), ("groove", "line")] {
            if other.weld_type != self.weld_type
                && !other.picks.contains_key(to)
                && let Some(picks) = other.picks.get(from).cloned()
            {
                other.picks.insert(to.into(), picks);
            }
        }
        // a backing strip is a groove weld's own, and what lies in its root
        if other.weld_type != "butt" {
            other.picks.remove("backing");
            (other.root_insert, other.root_insert_note) = (None, None);
        }
        Some(other)
    }

    /// This weld with each side's own bead on the other side. None: the same bead on both sides, or a weld on one.
    pub fn sides_swapped(&self) -> Option<WeldSettings> {
        let other = self.other_settings().filter(|_| self.both_sides)?;
        let mut mine = WeldOtherSide::of(self);
        mine.spans = self.other_row().map(|_| self.spans.clone());
        Some(WeldSettings {
            both_sides: true,
            side: self.side.clone(),
            staggered: self.staggered,
            sections: self.sections.iter().map(|e| WeldSection { other_side: !e.other_side, ..e.clone() }).collect(),
            other_side: Some(mine),
            ..other
        })
    }

    /// The other side's own intermittent lengths, where it has its own: `Some(None)`, continuous.
    pub(crate) fn other_row(&self) -> Option<Option<&WeldSpans>> {
        self.other_side.as_ref().filter(|_| self.both_sides)?.spans.as_ref().map(Option::as_ref)
    }

    /// The intermittent lengths of one side of the weld, the `other` one or the arrow side; none
    /// where that side is continuous.
    pub fn spans_of(&self, other: bool) -> Option<&WeldSpans> {
        self.other_row().filter(|_| other).unwrap_or(self.spans.as_ref())
    }

    /// A weld on both sides whose other side is a weld of its own (`other_side`), as two one-sided
    /// welds: the arrow side's and the other side's. All around is left to the symbol here (the
    /// builder keeps it where the other side is a hollow). None: one weld, the same on both sides.
    pub fn sides_apart(&self) -> Option<(WeldSettings, WeldSettings)> {
        if !self.both_sides {
            return None;
        }
        let mut other = self.other_settings()?;
        let mut arrow = WeldSettings { both_sides: false, side: "arrow".into(), other_side: None, other_extent: None, ..self.clone() };
        arrow.sections.retain(|section| !section.other_side);
        arrow.staggered = false;
        // (each side is welded: the other one's weld takes the place of a root bead, as on a weld alike on both)
        for side in [&mut arrow, &mut other] {
            if matches!(side.root.as_str(), "melt_through" | "backing_run") {
                side.root = "as_welded".into();
            }
        }
        arrow.all_around = false;
        other.all_around = false;
        (arrow.far_welded, other.far_welded) = (true, true);
        Some((arrow, other))
    }

    /// Whether this is a butt weld on both sides whose lengths are staggered: each side is laid as a weld of its own
    /// ([`Self::sides_alone`]), the other one's half a pitch on.
    pub(crate) fn staggered_butt(&self) -> bool {
        self.weld_type == "butt" && self.both_sides && self.staggered && self.spans.is_some() && self.other_side.is_none()
    }

    /// [`Self::sides_apart`], of a weld alike on both sides too. `None` for a weld on one side.
    pub(crate) fn sides_alone(&self) -> Option<(WeldSettings, WeldSettings)> {
        if self.other_side.is_some() {
            return self.sides_apart();
        }
        let (arrow, other) = WeldSettings { other_side: Some(WeldOtherSide::of(self)), ..self.clone() }.sides_apart()?;
        Some((arrow, WeldSettings { face2: self.face2.clone(), different_halves: self.different_halves, ..other }))
    }

    /// These settings for a new weld on another joint, at `picks` or along `path` (Weld Like
    /// This, #24180 W61): all but what says where this weld lies on its own joint (its picks and
    /// their chain, its stretch and run, From/To and its limits, the lengths and corners set one by one). What
    /// only a sketch path takes stays behind on parts, and both sides and all around on a path,
    /// as the Weld panel has them.
    pub fn on_another_joint(&self, picks: BTreeMap<String, Vec<WeldPick>>, path: Option<WeldPath>) -> Self {
        let mut new = Self {
            picks,
            // (a layer on part of a face, laid nowhere yet, is one on parts)
            path: path.filter(|path| !(self.layer_within() && path.names_nothing())),
            tangent_chain: false,
            corners_at: Vec::new(),
            corners_from: Vec::new(),
            corner_sides: Vec::new(),
            stretch: None,
            contact: None,
            extent: None,
            limits: None,
            sections: Vec::new(),
            depths: Vec::new(),
            // (its own symbol shows what is built there)
            symbol_by_hand: None,
            ..self.clone()
        };
        if new.path.is_some() {
            (new.both_sides, new.all_around, new.other_side) = (false, false, None);
        } else if self.path.is_some() {
            (new.angle, new.root_gap, new.root_face, new.root_radius, new.flip_up) = (None, None, None, None, false);
            if new.weld_type == "butt" {
                new.size.remove("t");
            }
        }
        new
    }

    /// The sign on the symbol of what lies in the root.
    pub fn root_sign(&self) -> Option<crate::symbol_drawing::RootSign> {
        use crate::symbol_drawing::RootSign;
        let insert = self.root_insert.as_deref().filter(|_| self.weld_type == "butt")?;
        Some(if insert == "spacer" { RootSign::Spacer } else { RootSign::Insert })
    }

    /// What lies in the root, in the tail's words, with its material and dimensions.
    pub fn root_insert_words(&self) -> Option<String> {
        let what = if self.root_insert.as_deref()? == "spacer" { "spacer" } else { "consumable insert" };
        let note = self.root_insert_note.as_deref().map(str::trim).filter(|t| !t.is_empty());
        Some(note.map_or_else(|| what.to_owned(), |note| format!("{what} {note}")))
    }

    /// The id of what the weld is called in the lists, `ui.weld.type.<this>`: its type's, or its weld-on part's (W207).
    pub fn kind_id(&self) -> &str {
        self.on_part.as_ref().map_or(self.weld_type.as_str(), |part| part.what.id())
    }

    /// What the weld is called in the lists: `kind`, the word for [`Self::kind_id`], and the size of the weld-on part it
    /// holds, "Weld nut M8".
    pub fn kind_name(&self, kind: &str) -> String {
        match self.on_part.as_ref().and_then(|part| part.name.split_whitespace().next()) {
            Some(size) => format!("{kind} {size}"),
            None => kind.to_owned(),
        }
    }

    /// The weld-on part as the symbol's tail names it, "weld nut M8 ISO 21670"; a stud, which its sign shows, by its name.
    fn part_words(&self) -> Option<String> {
        let part = self.on_part.as_ref()?;
        Some(if part.what == OnPartWhat::Stud { part.name.clone() } else { format!("{} {}", part.what.words(), part.name) })
    }

    /// The words of [`Self::part_words`] in the symbol's tail, and what stands there for several of them that make no even row: "3\u{d7} M8 ISO
    /// 13918 PT". An even row has its count at the sign, n (e) (ISO 2553:2019 5.11), which has none for studs without one spacing.
    pub(crate) fn part_counted(&self) -> Option<(String, String)> {
        let count = self.picks.get("ring").map_or(0, Vec::len);
        let words = self.part_words().filter(|_| count > 1 && self.spots_grouped)?;
        let counted = format!("{count}\u{d7} {words}");
        Some((words, counted))
    }

    /// `text`, told of a stud weld, in the words for the weld-on part it holds: of a nut, a screw, a tab or a pin in place
    /// of a stud, and of its weld where that is no collar.
    pub fn told_of_part(&self, text: &str) -> String {
        let Some(part) = &self.on_part else { return text.to_owned() };
        let mut text = text.to_owned();
        if !matches!(part.outside, Outside::Usual | Outside::Collar(_)) {
            text = text.replace("collar", "weld");
        }
        if part.what == OnPartWhat::Stud {
            return text;
        }
        let words = part.what.words();
        let article = if part.what == OnPartWhat::Tab { "an" } else { "a" };
        let first = words.get(..1).unwrap_or_default().to_uppercase();
        let capital = format!("{first}{}", words.get(1..).unwrap_or_default());
        text.replace("a stud", &format!("{article} {words}")).replace("stud", words).replace("Stud", &capital)
    }

    /// The symbol's tail: process, the weld-on part a stud weld holds, `tack` for a tack weld (or a back run's words), quality level, position,
    /// filler, what lies in the root, the procedure and the free note, in that order with `/` between, as ISO 2553 lists them. Cut
    /// to the bytes a tail may hold.
    fn symbol_tail(&self, tack: Option<String>) -> Option<String> {
        use crate::symbol_drawing::MAX_TAIL_BYTES;
        let wps = self.wps.as_deref().filter(|t| !t.trim().is_empty()).map(procedure_words);
        let insert = self.root_insert_words();
        let part = self.part_words();
        let parts: Vec<&str> = [
            self.process.as_deref(),
            part.as_deref(),
            tack.as_deref(),
            self.quality.as_deref(),
            self.position.as_deref(),
            self.filler.as_deref(),
            insert.as_deref(),
            wps.as_deref(),
            // (the symbol has the first depth: AWS A2.4:2012 6.11.4 sends the rest to a detail)
            (!self.depths.is_empty()).then_some("see detail"),
            self.tail_text.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
        if parts.is_empty() {
            return None;
        }
        let mut tail = parts.join("/");
        if tail.len() > MAX_TAIL_BYTES {
            let mut end = MAX_TAIL_BYTES;
            while end > 0 && !tail.is_char_boundary(end) {
                end -= 1;
            }
            tail.truncate(end);
        }
        Some(tail)
    }

    /// `tail`, this weld's symbol's, in its items, to draw them below one another
    /// ([`Weld::draw_tail_lines`]): what its `/` separate (ISO 2553:2019 4.8). What was typed in one
    /// box stays whole where it has a `/` of its own. The boxes' words stand in the order [`Self::symbol_tail`] gives them, so that
    /// a procedure named `WPS/WPS` does not take the filler `WPS` before it.
    pub fn tail_items(&self, tail: &str) -> Vec<String> {
        let wps = self.wps.as_deref().map(procedure_words);
        // (a symbol saved before W220 names "WPS 12/3" as "WPS WPS 12/3")
        let doubled = self.wps.as_deref().map(|t| format!("WPS {}", t.trim()));
        let insert = self.root_insert_words();
        // (a thread's name has a `/` of its own: 1/4-20 UNC)
        let part = self.part_words();
        let counted = self.part_counted().map(|(_, counted)| counted);
        let before = [&self.process, &counted, &part, &self.quality, &self.position, &self.filler, &insert];
        let typed = before.into_iter().enumerate().chain([(7, &wps), (7, &doubled), (8, &self.tail_text)]);
        let typed: Vec<(usize, &str)> = typed.filter_map(|(k, t)| Some((k, t.as_deref()?.trim()))).filter(|(_, t)| !t.is_empty()).collect();
        let (mut items, mut rest, mut from) = (Vec::new(), tail.trim_start(), 0);
        while !rest.is_empty() {
            let ends = |t: &str| rest.strip_prefix(t).map(str::trim_start).is_some_and(|after| after.is_empty() || after.starts_with('/'));
            // (of the two forms of a procedure the longer one)
            let whole = typed.iter().filter(|(k, t)| *k >= from && ends(t)).min_by_key(|(k, t)| (*k, std::cmp::Reverse(t.len())));
            from = whole.map_or(from, |(k, _)| k + 1);
            let (item, after) = rest.split_at(whole.map(|(_, t)| t.len()).or_else(|| rest.find('/')).unwrap_or(rest.len()));
            if !item.trim().is_empty() {
                items.push(item.trim().to_owned());
            }
            let after = after.trim_start();
            rest = after.strip_prefix('/').unwrap_or(after).trim_start();
        }
        items
    }

    /// A spot weld's spots as a row: their count and their spacing centre to centre, where there
    /// are two or more, one after another the same distance apart, all on one straight line (the
    /// first to the last is the spacings added up). None otherwise: they cannot be labelled once.
    pub fn spot_row(&self) -> Option<(u16, f64)> {
        // (the spots built, clicked on a sheet or at fixed points)
        even_row(crate::weld_symbol_place::spot_points(self))
    }

    /// A tack weld's tail entry: `tack` and its lengths as an intermittent weld writes them, n × l
    /// (e) (ISO 2553:2019 5.3.2.1). Tacks take the basic symbol, with nothing on the line (4.2), so
    /// their sizes are complementary information in the tail (4.8 e). Pitch mode gives no count
    /// (the tacks run the whole joint), count mode no spacing (it follows the joint's length).
    fn tack_note(&self, mm_per_unit: f64) -> String {
        let written = |v: f64| format!("{}", (v * 1000.0).round() / 1000.0);
        let mm = |v: f64| written(v / mm_per_unit);
        let Some(&l) = self.size.get("l") else { return "tack".into() };
        let count = match self.tack_mode.as_str() {
            "count" => self.size.get("n").map(|&n| written(n)),
            "points" => self.picks.get("point").map(|p| p.len().to_string()),
            _ => None,
        };
        if let Some(write) = self.convention().ok().and_then(|convention| convention.standard().rules.tacks) {
            let pitch = self.size.get("e").filter(|_| self.tack_mode == "pitch").map(|&e| mm(e));
            return format!("tack {}", write(count.as_deref(), &mm(l), pitch.as_deref()));
        }
        // a tack's e is its pitch, centre to centre; the symbol's (e) is the gap between tacks
        let gap = self.size.get("e").filter(|_| self.tack_mode == "pitch").map(|&e| e - l).filter(|&g| g > 0.0);
        let lengths = count.map_or_else(|| mm(l), |n| format!("{n}\u{d7}{}", mm(l)));
        let spacing = gap.map_or_else(String::new, |g| format!(" ({})", mm(g)));
        format!("tack {lengths}{spacing}")
    }

    /// Whether the symbol has the all-around circle: only on a continuous weld that ends where it
    /// starts, not on one laid in lengths or From/To (ISO 2553:2019 4.5.2 a, 4.5.3). `all_around`
    /// still says which way those run.
    pub(crate) fn circled(&self) -> bool {
        self.all_around && self.spans.is_none() && self.spans_of(true).is_none() && self.extent.is_none()
    }

    /// How long the weld is along its joint where that is one length and not all of it: its From/To's,
    /// or a row's of one. With none written, a weld runs along the entire joint (ISO 2553:2019 5.3.1;
    /// AWS A2.4:2012 8.3.1.1, 8.3.1.2).
    fn one_length(&self) -> Option<f64> {
        if !matches!(self.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam") {
            return None;
        }
        let length = match &self.spans {
            Some(row) => (row.count == 1).then_some(row.length_mm),
            None => self.extent.map(|[_, length]| length),
        };
        length.filter(|l| dimension(*l))
    }

    /// Build the annotation from evaluated settings, also used by the form: every weld type and
    /// groove shape has its elementary symbol. The caller retains what a symbol cannot carry in
    /// this settings record; no symbol is invented.
    pub fn symbol(&self) -> crate::symbol_drawing::Result<Weld> {
        self.own_symbol(1.0).map(|symbol| self.symbol_set_by_hand(symbol))
    }

    /// [`Self::symbol`] without what is set on it by hand, with the lengths its tail's words give (a tack's) in a unit of `mm_per_unit`
    /// mm; its dimensions stay in mm.
    pub(crate) fn own_symbol(&self, mm_per_unit: f64) -> crate::symbol_drawing::Result<Weld> {
        use crate::symbol_drawing::{Contour, Intermittent, Invalid, Kind, Size, WeldSide};
        let standard = self.convention()?.standard();
        // each side its own elementary symbol and sizes (ISO 2553:2019 4.4.2, 4.4.3, 5.4.2, 5.5.1)
        if let Some((arrow, other)) = self.sides_apart() {
            // (tacks have no sign on the line: which side they are on goes with their lengths in the tail)
            let tacks: Vec<String> = [("arrow side", &arrow), ("other side", &other)]
                .into_iter()
                .filter(|(_, weld)| weld.weld_type == "tack")
                .map(|(side, weld)| format!("{side}: {}", weld.tack_note(mm_per_unit)))
                .collect();
            let tacks = (!tacks.is_empty()).then(|| tacks.join(", "));
            let symbol = Weld {
                arrow_side: arrow.own_symbol(mm_per_unit)?.arrow_side,
                other_side: other.own_symbol(mm_per_unit)?.other_side,
                all_round: self.circled(),
                field: self.field_weld,
                tail: self.symbol_tail(tacks),
            };
            symbol.validate()?;
            return Ok(symbol);
        }
        if self.weld_type == "tack" {
            // ISO 2553:2019 4.2: the basic welding symbol (no elementary symbol) marks tack welds;
            // "tack" goes in the tail after the process
            let symbol = Weld {
                arrow_side: None,
                other_side: None,
                all_round: self.all_around,
                field: self.field_weld,
                tail: self.symbol_tail(Some(self.tack_note(mm_per_unit))),
            };
            symbol.validate()?;
            return Ok(symbol);
        }
        if self.weld_type == "interface" {
            // ISO 2553:2019 has no elementary symbol for it (Table 1): the basic symbol (4.2) with the
            // process in the tail (4.8 b), or with words where none is set
            let words = self.process.is_none().then(|| "contact surface".to_owned());
            let (all_round, tail) = (self.circled(), self.symbol_tail(words));
            let symbol = Weld { arrow_side: None, other_side: None, all_round, field: self.field_weld, tail };
            symbol.validate()?;
            return Ok(symbol);
        }
        // a spot or a seam made by resistance lies between the sheets (no process: resistance)
        let resistance = self.process.as_deref().is_none_or(|p| p.starts_with('2'));
        // (a nut or a screw on its projections is joined by spots, whatever they are saved as: W207)
        let on_spots = self.on_part.as_ref().is_some_and(|part| part.what.on_spots());
        // (a boss or a plate arc welded round its foot has a fillet there, its leg the ring's)
        let arc_leg = self.on_part.as_ref().and_then(|part| match part.outside {
            Outside::Ring([leg, _]) if self.process.as_deref().is_some_and(|p| p.starts_with('1')) => Some(leg),
            _ => None,
        });
        // a groove welded from both sides carries its single shape on each side
        let (kind, double) = match (self.weld_type.as_str(), self.groove.as_str()) {
            ("fillet", _) => (Kind::Fillet, false),
            ("butt", "square") => (Kind::SquareButt, false),
            ("butt", "v") => (Kind::SingleVButt, false),
            ("butt", "bevel") => (Kind::SingleBevelButt, false),
            ("butt", "u") => (Kind::SingleUButt, false),
            ("butt", "j") => (Kind::SingleJButt, false),
            ("butt", "y") => (Kind::VBroadRootButt, false),
            ("butt", "hy") => (Kind::BevelBroadRootButt, false),
            ("butt", "x") => (Kind::SingleVButt, true),
            ("butt", "k") => (Kind::SingleBevelButt, true),
            ("butt", "uu") => (Kind::SingleUButt, true),
            ("butt", "jj") => (Kind::SingleJButt, true),
            // welded on both sides (the double flare), the shape on each side as the other grooves
            ("butt", "flare_v") => (Kind::FlareVButt, false),
            ("butt", "flare_bevel") => (Kind::FlareBevelButt, false),
            ("edge", _) => (Kind::Edge, false),
            ("plug", _) => (Kind::Plug, false),
            ("stud", _) if on_spots => (if resistance { Kind::ResistanceSpot } else { Kind::Spot }, false),
            ("spot", _) => (if resistance { Kind::ResistanceSpot } else { Kind::Spot }, false),
            ("seam", _) => (if resistance { Kind::ResistanceSeam } else { Kind::Seam }, false),
            ("stud", _) if arc_leg.is_some() => (Kind::Fillet, false),
            ("stud", _) => (Kind::Stud, false),
            ("surfacing", _) => (Kind::Surfacing, false),
            _ => return Err(Invalid("unsupported weld type or groove shape")),
        };
        let butt = self.weld_type == "butt";
        let size = if let Some(leg) = arc_leg {
            Some(Size::Leg(leg))
        } else if kind == Kind::Fillet {
            let equal = self.size.get(if self.size_by_leg { "z" } else { "a" }).copied();
            if self.size.contains_key("z1") || self.size.contains_key("z2") {
                // a leg left out takes the equal size, as a leg
                let of_throat = |a: f64| crate::symbol_drawing::to_step(a * std::f64::consts::SQRT_2, crate::symbol_drawing::size_step(mm_per_unit));
                let leg = equal.map(|value| if self.size_by_leg { value } else { of_throat(value) });
                let first_mm = self.size.get("z1").copied().or(leg).ok_or(Invalid("missing fillet size"))?;
                let second_mm = self.size.get("z2").copied().or(leg).ok_or(Invalid("missing fillet size"))?;
                Some(Size::UnequalLegs { first_mm, second_mm })
            } else {
                let value = equal.ok_or(Invalid("missing fillet size"))?;
                Some(if let Some(total_mm) = self.size.get("s") {
                    Size::DeepPenetrationThroat {
                        total_mm: *total_mm,
                        nominal_mm: if self.size_by_leg { value / std::f64::consts::SQRT_2 } else { value },
                    }
                } else if self.size_by_leg {
                    Size::Leg(value)
                } else {
                    Size::Throat(value)
                })
            }
        } else if butt {
            if self.penetration == "partial" {
                Some(Size::ButtPenetration(*self.size.get("s").ok_or(Invalid("partial penetration requires s"))?))
            } else {
                None
            }
        } else {
            // the one size the symbol carries: a spot's or a stud's diameter, a seam's width, an edge
            // weld's thickness of weld metal (ISO 2553:2019 5.10; AWS A2.4:2012 13.2, Figure 46), never its
            // width, a surfacing layer's thickness, a plug's depth of filling where it is not full
            // (its hole is read from the parts, `Weld::with_hole`)
            let key = match self.weld_type.as_str() {
                // (a long projection has no diameter: its width and length are in the tail)
                "spot" if crate::weld_projected::long(self) => "",
                // (a nut's thread is in the tail: its foot is no spot's diameter)
                "stud" if on_spots => "",
                // (nor has a tab a diameter: `d` is the circle round its foot, and its size is in the tail)
                "stud" if self.on_part.as_ref().is_some_and(|part| part.what == OnPartWhat::Tab) => "",
                "spot" | "stud" => "d",
                "seam" => "w",
                "surfacing" => "t",
                "plug" | "edge" => "s",
                _ => "",
            };
            self.size.get(key).map(|value| Size::Nominal(*value))
        };
        // every weld laid in lengths along its joint writes them n × l (e) (ISO 2553:2019 5.3.2,
        // 5.7, 5.9); spots and studs in series are counted, not laid in lengths (5.8, 5.11)
        let spans = self.spans.as_ref().filter(|s| {
            !matches!(kind, Kind::Spot | Kind::ResistanceSpot | Kind::Stud | Kind::Surfacing)
                && arc_leg.is_none()
                && (2..=10000).contains(&s.count)
                && dimension(s.length_mm)
                && dimension(s.pitch_mm)
                && s.pitch_mm >= s.length_mm + MIN_DIMENSION_MM
        });
        let mut side = WeldSide {
            kind,
            size,
            length_mm: spans.map(|s| s.length_mm).or_else(|| self.one_length()),
            intermittent: spans.and_then(|s| {
                let staggered = self.staggered && self.both_sides;
                u16::try_from(s.count).ok().map(|count| Intermittent { count: Some(count), pitch_mm: s.pitch_mm, staggered })
            }),
            // "standard": no surface finish given, so the symbol shows no contour. A contour is
            // a fillet's, a groove's, an edge weld's or a plug's. ISO 2553 gives a weld face one
            // contour: halves of different shapes show none
            contour: match self.face.as_str() {
                _ if arc_leg.is_some() || !(kind == Kind::Fillet || butt || matches!(kind, Kind::Edge | Kind::Plug)) => None,
                _ if self.halves_differ() => None,
                // ISO 2553:2019 Table 3 No. 4, over a fillet's or a groove's face, or an edge weld's
                // on a mitre
                _ if self.blend_toes && (matches!(kind, Kind::Fillet | Kind::Edge) || butt) => Some(Contour::ToesBlended),
                "standard" => None,
                "flat" => Some(Contour::Flush),
                "concave" => Some(Contour::Concave),
                _ => Some(Contour::Convex),
            },
            gap_mm: None,
            angle_deg: None,
            // a fillet laid over a T's groove in the same bead, by its leg or its throat, as it is built
            fillet: (butt && self.add_fillet).then(|| match self.size.get("z") {
                Some(&leg) => Size::Leg(leg),
                None => Size::Throat(self.size.get("a").copied().unwrap_or(crate::weld_build::ADDED_THROAT)),
            }),
            groove_depth_mm: None,
        };
        // spots in a row labelled once: n (e), e centre to centre (ISO 2553:2019 5.8, Table 6
        // No. 5.1; AWS A2.4:2012 11.3, 11.4.1); otherwise each spot has a symbol of its own
        if kind.is_spot()
            && self.spots_grouped
            && standard.lengths.spots.is_some()
            && let Some((count, pitch_mm)) = self.spot_row()
        {
            // (measured between the picks: 30 and not 29.999993)
            let pitch_mm = crate::symbol_drawing::to_step(pitch_mm, standard.size_step(mm_per_unit) / 10.0);
            side.intermittent = Some(Intermittent { count: Some(count), pitch_mm, staggered: false });
        }
        // a groove welded from one side: its backing run or strip is drawn on the side away
        let backing = (butt && !double && !self.both_sides)
            .then_some(match self.root.as_str() {
                "backing_run" => Some(Kind::BackingRun),
                // the root reinforcement of a weld through the plates: in ISO only where its height is asked (2553:2019
                // 4.5.5), in AWS with or without one (A2.4:2012 6.13, 6.13.2)
                "melt_through"
                    if self.penetration != "partial"
                        && (self.root_height.is_some() || self.symbol_standard == "aws_a2_4_2020")
                        && (standard.sign)(Kind::MeltThrough).is_ok() =>
                {
                    Some(Kind::MeltThrough)
                }
                "backing_permanent" | "backing_removable" => Some(Kind::BackingStrip),
                _ => None,
            })
            .flatten()
            .map(|kind| WeldSide {
                kind,
                size: None,
                length_mm: None,
                intermittent: None,
                contour: None,
                gap_mm: None,
                angle_deg: None,
                fillet: None,
                groove_depth_mm: None,
            });
        let backing = backing.map(|side| {
            let size = self.root_height.filter(|_| side.kind == Kind::MeltThrough).map(Size::Nominal);
            WeldSide { size, ..side }
        });
        // ISO 2553:2019 has one sign for a back run and a backing weld (Table 3 No. 5) and lets a note
        // in the tail tell the order (its note d); others tell it by their lines ([`Weld::operations`])
        let run = backing.as_ref().is_some_and(|side| side.kind == Kind::BackingRun);
        let order = match standard.rules.back_run {
            crate::symbol_standard::BackRun::Tail { after, .. } if run && self.back_run_after => Some(after),
            crate::symbol_standard::BackRun::Tail { before, .. } if run => before,
            _ => None,
        };
        // an X or a K welded from one side shows the side welded only, as its bead does; on a
        // sketch both faces are welded
        let (arrow_side, other_side) = if self.both_sides || (double && self.path.is_some()) {
            // (each side has a bead of its own, and its fillet with it)
            (Some(side.clone()), Some(side))
        } else if self.side == "other" && self.path.is_none() {
            // (on a sketch the side is left or right of the path, no far side of a joint)
            (backing, Some(side))
        } else {
            (Some(side), backing)
        };
        let tail = self.symbol_tail(order.map(str::to_owned).or_else(|| crate::weld_projected::note(self, mm_per_unit)));
        let all_round = self.circled() || arc_leg.is_some();
        let mut symbol = Weld { arrow_side, other_side, all_round, field: self.field_weld, tail };
        // a floating groove has no plates drawn to read its gap and angle from
        if let Some(dims) = self.float_groove() {
            symbol.mark_groove(Some(dims.gap), [dims.included, None]);
        }
        symbol.validate()?;
        Ok(symbol)
    }

    /// A fillet weld whose two halves have faces of different shapes.
    pub fn halves_differ(&self) -> bool {
        self.weld_type == "fillet" && self.different_halves && self.face2.as_ref().is_some_and(|face2| *face2 != self.face)
    }

    /// Whether this is a surfacing layer on a part of the faces picked alone: inside the closed contours of its path (W873).
    pub fn layer_within(&self) -> bool {
        self.weld_type == "surfacing" && self.path.is_some() && self.picks.get("area").is_some_and(|area| !area.is_empty())
    }

    /// A floating groove weld's depth, where it has one: its plates' thickness `t`, or the depth
    /// `s` a partial one reaches.
    pub fn float_depth(&self) -> Option<f64> {
        let key = if self.penetration == "partial" { "s" } else { "t" };
        self.size.get(key).copied().filter(|_| self.path.is_some() && self.weld_type == "butt")
    }

    /// The preparation a floating groove weld asks for, what it leaves unsaid left out.
    pub fn groove_asked(&self) -> crate::weld_float::GrooveAsked {
        crate::weld_float::GrooveAsked { gap: self.root_gap, angle: self.angle, root_face: self.root_face, radius: self.root_radius }
    }

    /// A floating groove weld's dimensions, what is not given filled in
    /// ([`crate::weld_float::groove_dims`]); None for another weld, or one that cannot be cut so.
    pub fn float_groove(&self) -> Option<crate::weld_float::GrooveDims> {
        crate::weld_float::groove_dims(&self.groove, self.float_depth()?, &self.groove_asked()).ok()
    }

    /// The source ids its points carry ([`WeldPick::source`]).
    pub fn sources(&self) -> impl Iterator<Item = &PickSource> {
        self.picks.values().flatten().filter_map(|pick| pick.source.as_ref())
    }

    /// What a new weld must have beside [`Self::validate`]. Designs saved before these were asked for
    /// hold welds without them, which open and build as they did: a partial plug with no depth fills
    /// its hole, and a layer count is rounded and capped.
    pub fn validate_new(&self) -> Result<(), String> {
        if self.weld_type == "plug" && self.penetration == "partial" && !self.size.contains_key("s") {
            return Err("a partly filled plug requires s, its depth of filling".into());
        }
        if self.weld_type == "surfacing" && self.size.get("n").is_some_and(|n| n.fract() != 0. || *n > MAX_LAYERS) {
            return Err(format!("n, the layers of a surfacing weld, must be a whole number, {MAX_LAYERS} at most"));
        }
        self.other_settings().map_or(Ok(()), |other| other.validate_new().map_err(|e| format!("other side: {e}")))
    }

    pub fn validate(&self) -> Result<(), String> {
        if !TYPES.contains(&self.weld_type.as_str()) {
            return Err("unknown weld type".into());
        }
        if !["standard", "flat", "convex", "concave"].contains(&self.face.as_str()) {
            return Err("unknown weld face".into());
        }
        if !(self.corners.is_empty() || CORNERS.contains(&self.corners.as_str()))
            || self.corners_at.len() > MAX_PICKS
            || self.corners_at.iter().any(|c| !CORNERS.contains(&c.corners.as_str()) || !c.at.iter().all(|v| v.is_finite()))
            || self.corners_from.len() > MAX_PICKS
            || !self.corners_from.iter().all(|from| from.valid(false, true))
        {
            return Err("unknown corner shape".into());
        }
        if self.corner_sides.len() > MAX_PICKS || self.corner_sides.iter().any(|side| !(side.is_empty() || CORNER_SIDES.contains(&side.as_str()))) {
            return Err(format!("unknown side of a corner: give {}", CORNER_SIDES.join(", ")));
        }
        if self.smooth_edges.as_deref().is_some_and(|edges| !LAYER_EDGES.contains(&edges)) {
            return Err(format!("unknown edges of a surfacing layer: give {}", LAYER_EDGES.join(", ")));
        }
        if self.face2.as_deref().is_some_and(|face2| !["flat", "convex", "concave"].contains(&face2)) {
            return Err("unknown weld face".into());
        }
        // `different_halves` alone on another type is ignored, so older files open
        if self.weld_type != "fillet" && (self.face2.is_some() || self.size.contains_key("h2")) {
            return Err("the second half's face belongs to a fillet weld".into());
        }
        if let Some(part) = &self.on_part {
            if self.weld_type != "stud" {
                return Err("only a stud weld holds a weld-on part (`on_part`)".into());
            }
            part.validate()?;
        }
        // a size key the type does not take, named with the ones it does (plug and seam refused
        // a wrong key without naming it)
        let keys = size_keys(&self.weld_type);
        if let Some(k) = self.size.keys().find(|k| !keys.contains(&k.as_str()))
            && !keys.is_empty()
        {
            return Err(format!("`size.{k}` is not a size of a {} weld: give {}", self.weld_type, keys.join(", ")));
        }
        // an edge weld needs no size: its cap spans the stack at its default face; nor does a plug, which
        // fills its hole, nor a weld over a contact area
        if (self.size.is_empty() && !matches!(self.weld_type.as_str(), "edge" | "plug" | "interface"))
            || self.size.len() > SIZE_KEYS.len()
            || self.size.iter().any(|(k, v)| !size_keys(&self.weld_type).contains(&k.as_str()) || !dimension(*v))
        {
            return Err("size values must be between 1e-6 and 100000 mm with known size keys".into());
        }
        if self.picks.len() > PICK_KINDS.len()
            || self.picks.keys().any(|k| !PICK_KINDS.contains(&k.as_str()))
            || self.picks.values().map(Vec::len).sum::<usize>() > MAX_PICKS
        {
            return Err("invalid weld pick groups or too many picks".into());
        }
        for pick in self.picks.values().flatten() {
            pick.validate()?;
        }
        if let Some(path) = &self.path {
            path.validate()?;
            // tacks at points stand on the path's curves, or on its sketch alone (W89)
            let at_points = self.weld_type == "tack" && self.tack_mode == "points";
            if path.names_nothing() && !at_points {
                return Err(format!("a weld's path needs 1 to {} sketch curves", WeldPath::MAX_CURVES));
            }
            let own = |(group, picks): (&String, &Vec<WeldPick>)| {
                picks.is_empty() || (at_points && group == "point" && picks.iter().all(|pick| pick.point.is_some()))
            };
            if self.layer_within() && (!path.curves.is_empty() || self.flip_up) {
                return Err("a layer on part of a face takes closed contours as its path, no single curves, and is not flipped up".into());
            }
            // (a seam along a guide sketch keeps the picks that name its sheets, SE16; a layer on part of a face, the face)
            if self.weld_type != "seam" && !self.layer_within() && !self.picks.iter().all(own) {
                return Err("a floating weld's path takes the place of its picks: give one or the other".into());
            }
        } else if self.angle.is_some()
            || self.flip_up
            || self.root_face.is_some()
            || self.root_radius.is_some()
            || (self.weld_type == "butt" && self.size.contains_key("t"))
        {
            return Err("an angle, an up flip and a groove's thickness t, root face and radius belong to a floating weld (with a path)".into());
        }
        if self.root_face.is_some_and(|c| c != 0.0 && !dimension(c)) || self.root_radius.is_some_and(|r| !dimension(r)) {
            return Err("a groove's root face must be 0 or more and its root radius over 0, at most 100000 mm".into());
        }
        if self.angle.is_some_and(|a| !(a.is_finite() && a > 0.0 && a < 180.0)) {
            return Err("a floating weld's angle is over 0 and under 180 degrees".into());
        }
        if let Some(look) = &self.symbol_look {
            look.validate()?;
        }
        if self.picks.iter().any(|(group, picks)| (group != "point" || self.weld_type != "spot") && picks.iter().any(|pick| pick.source.is_some())) {
            return Err("a source id belongs to a spot weld's point".into());
        }
        let mut sources = BTreeSet::new();
        if let Some(twice) = self.sources().find(|source| !sources.insert(*source)) {
            return Err(format!("the source id {twice} is on two points"));
        }
        for (name, value, allowed) in [
            ("symbol_standard", self.symbol_standard.as_str(), SYMBOL_STANDARDS),
            ("finishing", self.finishing.as_deref().unwrap_or("grinding"), crate::symbol_standard::FINISHINGS),
            ("groove", self.groove.as_str(), if FLARE_GROOVES.contains(&self.groove.as_str()) { FLARE_GROOVES } else { GROOVES }),
            ("penetration", self.penetration.as_str(), &["full", "partial"][..]),
            ("root", self.root.as_str(), ROOTS),
            ("tack_mode", self.tack_mode.as_str(), &["pitch", "count", "points"][..]),
            ("side", self.side.as_str(), &["arrow", "other"][..]),
            ("ends", self.ends.as_str(), &["square", "tapered", "rounded"][..]),
            ("last_end", self.last_end.as_deref().unwrap_or("square"), &["square", "tapered", "rounded"][..]),
            ("spot_look", self.spot_look.as_str(), &["marks", "ball", "marks_ball", "marks_pin", "pin", "dent"][..]),
            ("reference_plane", self.reference_plane.as_str(), &["sketch"][..]),
        ] {
            if !allowed.contains(&value) {
                return Err(format!("unknown {name}"));
            }
        }
        if let Some(backing) = self.picks.get("backing")
            && (self.weld_type != "butt"
                || !BACKING_ROOTS.contains(&self.root.as_str())
                || !matches!(backing.as_slice(), [p] if p.point.is_none() && p.edge.is_none() && p.index.is_some()))
        {
            return Err("a backing pick is one face of a butt weld with a backing strip root".into());
        }
        // (a surfacing layer's rows start at no end: theirs is the straight edge they run along, W873)
        let along = self.weld_type == "surfacing"
            && self.size.contains_key("w")
            && matches!(self.picks.get("start").map(Vec::as_slice), Some([p]) if p.point.is_none() && p.edge.is_some() && p.index.is_some());
        if let Some(start) = self.picks.get("start")
            && !along
            && !matches!(start.as_slice(), [p] if p.point.is_none() && p.edge.is_none() && p.index.is_some())
        {
            return Err("a start pick is one face".into());
        }
        let whole = self.other_side.as_ref().is_some_and(|other| other.weld_type == "interface")
            || (self.weld_type == "interface" && (self.both_sides || self.path.is_some() || self.spans.is_some() || self.extent.is_some()));
        if whole {
            return Err("an interface weld covers the whole area where its two parts touch: it has no other side, path, lengths or From/To".into());
        }
        if self.weld_type == "butt" && (self.penetration == "partial") != self.size.contains_key("s") {
            return Err("partial penetration requires s; full penetration omits s".into());
        }
        if !self.depths.is_empty() {
            if self.weld_type != "butt" || self.penetration != "partial" || self.path.is_some() {
                return Err("depths along the joint belong to a partial penetration butt weld between two parts".into());
            }
            depths_valid(&self.depths, self.size.get("s").copied())?;
        }
        if self.weld_type == "spot" {
            // a row along an edge (W48) is a spot weld with its inset o; one saved before rows with
            // a `line` pick and no o builds its clicked spots, as it did
            let valid = if self.size.contains_key("o") {
                self.picks.get("line").is_some_and(|l| !l.is_empty())
                    && match (self.size.get("e"), self.size.get("n")) {
                        (Some(_), None) => true,
                        (None, Some(n)) => n.fract() == 0. && (1.0..=MAX_ROW_SPOTS).contains(n),
                        _ => false,
                    }
            } else {
                !self.size.contains_key("n")
            };
            if !valid {
                return Err(
                    "a row of spots needs its inset o, its edge in `line` and one of e or n (a whole number from 1 to 10000); spots without a row take no n"
                        .into(),
                );
            }
        }
        if self.weld_type == "tack" {
            let valid = self.size.contains_key("l")
                && match self.tack_mode.as_str() {
                    "pitch" => self.size.contains_key("e") && !self.size.contains_key("n"),
                    "count" => self.size.get("n").is_some_and(|v| v.fract() == 0.) && !self.size.contains_key("e"),
                    "points" => self.size.len() == 1,
                    _ => false,
                };
            if !valid {
                return Err("tack sizes must match its mode; n must be a positive integer".into());
            }
        }
        if !self.passes.is_empty() {
            if !["fillet", "butt", "edge", "plug", "surfacing"].contains(&self.weld_type.as_str()) {
                return Err("pass layouts are for fillet, butt, edge, plug and surfacing welds".into());
            }
            crate::weld_passes::check_layout(&self.passes).map_err(|e| e.to_string())?;
        }
        if self.pass_height.is_some_and(|h| !h.is_finite() || h <= 0.0 || h > MAX_DIMENSION_MM) {
            return Err("pass height must be finite, over 0 and at most 100000 mm".into());
        }
        if self.root_height.is_some_and(|v| !dimension(v)) {
            return Err("root height must be finite, over 0 and at most 100000 mm".into());
        }
        if self.root_insert.as_deref().is_some_and(|insert| self.weld_type != "butt" || !ROOT_INSERTS.contains(&insert)) {
            return Err(format!("a root insert belongs to a butt weld: give {}", ROOT_INSERTS.join(" or ")));
        }
        if self.root_insert.is_none() && self.root_insert_note.is_some() {
            return Err("a root insert's material and dimensions need the root insert".into());
        }
        if self.root_gap.is_some_and(|v| !v.is_finite() || !(0.0..=MAX_DIMENSION_MM).contains(&v)) {
            return Err("root gap must be finite and between 0 and 100000 mm".into());
        }
        if self.process.as_deref().is_some_and(|p| !process_valid(p)) {
            return Err("process must be ISO 4063 numbers of 1-3 digits, each with an optional variant (131-D), joined by + for a hybrid".into());
        }
        if self.position.as_deref().is_some_and(|p| !POSITIONS.contains(&p)) {
            return Err("unknown welding position".into());
        }
        if self
            .quality
            .as_deref()
            .is_some_and(|q| !q.rsplit_once('-').is_some_and(|(std, level)| QUALITY_STANDARDS.contains(&std) && ["B", "C", "D"].contains(&level)))
        {
            return Err("quality must be a known standard and level, e.g. ISO 5817-C".into());
        }
        for (name, value) in [("joint_standard", &self.joint_standard), ("weld_code", &self.weld_code)] {
            plain(name, value.as_deref(), MAX_JOINT_TEXT_BYTES)?;
        }
        for (name, value, max) in [
            ("wps", &self.wps, 64),
            ("tail_text", &self.tail_text, 256),
            ("filler", &self.filler, 128),
            ("root insert note", &self.root_insert_note, 128),
        ] {
            plain(name, value.as_deref(), max)?;
        }
        if let Some(t) = &self.treatment {
            plain("pre-heat", t.preheat.as_deref(), 64)?;
            plain("interpass", t.interpass.as_deref(), 64)?;
            plain("post-weld heat treatment", t.pwht.as_deref(), 128)?;
            if *t == WeldTreatment::default() {
                return Err("treatment needs a pre-heat, an interpass temperature, a post-weld heat treatment or low hydrogen".into());
            }
        }
        if let Some(ndt) = &self.ndt {
            plain("ndt note", ndt.note.as_deref(), 256)?;
            if (ndt.methods.is_empty() && ndt.note.is_none())
                || ndt.methods.iter().any(|(m, e)| !NDT_METHODS.contains(&m.as_str()) || !e.is_finite() || *e <= 0. || *e > 100.)
            {
                return Err("ndt needs a method or a note; methods VT, PT, MT, UT, RT with an extent above 0 and at most 100 %".into());
            }
        }
        if let Some(spans) = &self.spans {
            spans.validate()?;
        }
        if self.stretch.is_some_and(|[a, b]| !(a.is_finite() && b.is_finite() && 0.0 <= a && a < b && b <= 1.0)) {
            return Err("a stretch is a start and an end, 0 <= start < end <= 1".into());
        }
        crate::weld_projected::check(self)?;
        if let Some(f) = self.nugget_depth
            && (self.weld_type != "seam" || !(f.is_finite() && f > 0. && f < 1.))
        {
            return Err("a nugget depth is a seam weld's, over 0 and under 1".into());
        }
        let sheets = matches!(self.weld_type.as_str(), "spot" | "seam");
        if self.fusion_depth.is_some_and(|f| !(sheets && f.is_finite() && f > 0. && f <= 1.)) {
            return Err("a fusion depth is a spot or a seam weld's, over 0 and at most 1".into());
        }
        if self.fusion_shape.as_deref().is_some_and(|shape| !(sheets && matches!(shape, "straight" | "tapered"))) {
            return Err("a fusion shape is a spot or a seam weld's, straight or tapered".into());
        }
        if self.seam_pitch.is_some_and(|p| self.weld_type != "seam" || !(p.is_finite() && p > 0. && p <= MAX_DIMENSION_MM)) {
            return Err("a spot pitch along a seam is a seam weld's, over 0".into());
        }
        if let Some(limits) = &self.limits {
            limits.validate()?;
            if !matches!(self.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam") {
                return Err("from and to limits belong to a fillet, butt, edge or seam weld".into());
            }
        }
        if self.extent.is_some_and(|[from, length]| !(from.is_finite() && (0.0..=MAX_DIMENSION_MM).contains(&from) && dimension(length))) {
            return Err("a weld's From/To is a start of 0 or more and a positive length, finite".into());
        }
        // (a tack's or a spot's are the tacks or spots left out, pg2-4)
        if self.sections.iter().any(|section| self.spans_of(section.other_side).is_none()) && !matches!(self.weld_type.as_str(), "tack" | "spot") {
            return Err("sections are lengths of an intermittent weld: give it spans".into());
        }
        for (k, section) in self.sections.iter().enumerate() {
            let shapes = [section.ends.as_deref(), section.last_end.as_deref()];
            if !(1..=10000).contains(&section.number)
                || section.start.is_some_and(|v| !(v.is_finite() && (0.0..=MAX_DIMENSION_MM).contains(&v)))
                || section.length.is_some_and(|v| !dimension(v))
                || shapes.into_iter().flatten().any(|v| !["square", "tapered", "rounded"].contains(&v))
                || self.sections[..k].iter().any(|o| o.number == section.number && o.other_side == section.other_side)
            {
                return Err("a section needs a number 1..=10000 named once per side, a start of 0 or more and a positive length, finite, and ends square, tapered or rounded".into());
            }
        }
        if let Some(other) = self.other_settings() {
            other.validate().map_err(|e| format!("other side: {e}"))?;
        }
        let overlap = self.overlap.filter(|v| !(self.weld_type == "surfacing" && *v == 0.0));
        if [self.density, overlap].into_iter().flatten().any(|v| !dimension(v)) {
            return Err("density and overlap must be finite and between 1e-6 and 100000 (0 is for surfacing rows that only touch)".into());
        }
        if self
            .tolerances
            .iter()
            .any(|(k, v)| !Deviation::ALL.iter().any(|d| d.key() == k) || !v.is_finite() || !(0.0..=MAX_DIMENSION_MM).contains(v))
        {
            return Err("tolerances need known deviation keys and finite values between 0 and 100000".into());
        }
        if self.expressions.iter().any(|(field, text)| expressed_kind(field).is_none() || text.trim().is_empty() || text.len() > MAX_EXPRESSION_LEN) {
            return Err(format!("expressions need known fields ({}) and text of 1 to {MAX_EXPRESSION_LEN} bytes", EXPRESSED.join(", ")));
        }
        let length = |field: &String| self.expressions.contains_key(field) && expressed_kind(field) == Some(ExpressedKind::Length);
        if self.expression_units.iter().any(|(field, unit)| !length(field) || unit.trim().is_empty() || unit.len() > MAX_UNIT_LEN) {
            return Err("expression_units need fields with a length expression, and a unit for each".into());
        }
        Ok(())
    }

    /// The number the expression of `field` gives, one of [`EXPRESSED`]; `None` where the weld has none there.
    fn expressed(&mut self, field: &str) -> Option<&mut f64> {
        match field.split_once('.') {
            Some(("size", key)) => self.size.get_mut(key),
            Some(("other_side", key)) => key.strip_prefix("size.").and_then(|key| self.other_side.as_mut()?.size.get_mut(key)),
            Some(("spans", "length_mm")) => self.spans.as_mut().map(|s| &mut s.length_mm),
            Some(("spans", "pitch_mm")) => self.spans.as_mut().map(|s| &mut s.pitch_mm),
            None if field == "density" => self.density.as_mut(),
            None if field == "overlap" => self.overlap.as_mut(),
            None if field == "root_gap" => self.root_gap.as_mut(),
            None if field == "root_face" => self.root_face.as_mut(),
            None if field == "root_radius" => self.root_radius.as_mut(),
            None if field == "pass_height" => self.pass_height.as_mut(),
            _ => None,
        }
    }

    /// Reads the bare numbers of its length expressions in `unit` (empty for mm), but those of one that `saved`, the
    /// settings an edit replaces, has word for word: that one keeps the unit it was saved with. Whether one keeps another
    /// unit than `unit`, so that its number is to be read again ([`WeldSettings::followed`]).
    pub fn read_expressions_in(&mut self, unit: &str, saved: Option<&WeldSettings>) -> bool {
        let mut another = false;
        for (field, text) in self.expressions.iter().filter(|(field, _)| expressed_kind(field) == Some(ExpressedKind::Length)) {
            let own = match saved.filter(|saved| saved.expressions.get(field) == Some(text)) {
                Some(saved) => saved.expression_units.get(field).map(String::as_str),
                None => Some(unit).filter(|unit| !unit.is_empty()),
            };
            another |= own.unwrap_or_default() != unit;
            match own {
                Some(unit) => drop(self.expression_units.insert(field.clone(), unit.to_owned())),
                None => drop(self.expression_units.remove(field)),
            }
        }
        another
    }

    /// Takes out the expressions of the fields that no longer have the number `before` had there: they were set to a
    /// number of their own, which following the expression would undo.
    pub fn drop_expressions_changed_since(&mut self, before: &WeldSettings) {
        let (mut now, mut before) = (self.clone(), before.clone());
        self.expressions.retain(|field, _| now.expressed(field).is_some_and(|v| before.expressed(field).is_some_and(|old| v == old)));
        let kept = &self.expressions;
        self.expression_units.retain(|field, _| kept.contains_key(field));
    }

    /// These settings with each expressed field ([`WeldSettings::expressions`]) set to what `eval`
    /// makes of its expression now (#24180 W35), given with the unit its bare numbers are in
    /// ([`WeldSettings::expression_units`], empty for mm); `None` when nothing changes.
    ///
    /// # Errors
    /// Why the weld cannot take its parameters' values, and so keeps the numbers it has: an
    /// expression that does not evaluate or names a field the weld does not have, or values that
    /// are not valid settings.
    pub fn followed(&self, eval: impl Fn(&str, ExpressedKind, &str) -> Result<f64, String>) -> Result<Option<WeldSettings>, String> {
        if self.expressions.is_empty() {
            return Ok(None);
        }
        let mut next = self.clone();
        for (field, text) in &self.expressions {
            let missing = || format!("the weld has no {field} for its expression {text}");
            let unit = self.expression_units.get(field).map_or("", String::as_str);
            let value =
                eval(text, expressed_kind(field).ok_or_else(missing)?, unit).map_err(|why| format!("its {field}, {text}, has no value: {why}"))?;
            *next.expressed(field).ok_or_else(missing)? = value;
        }
        if next == *self {
            return Ok(None);
        }
        next.validate()?;
        Ok(Some(next))
    }

    /// The family this weld's limits come from ([`Family::of_weld`]), in its design's unit.
    pub fn family(&self) -> Family {
        match Family::of_weld(&self.symbol_standard, self.quality.as_deref()) {
            Family::Aws if self.inches => Family::AwsInch,
            family => family,
        }
    }

    /// The tolerance band for `deviation` at a `joint` of these `sizes` in this weld's standard
    /// (ISO 10042's or ISO 13919-1's rows when its quality names it), with the user's own silent band where set
    /// (Q135, Q190).
    pub fn tolerance(&self, joint: Joint, deviation: Deviation, sizes: Sizes, level: Level) -> Option<Band> {
        let sizes = Sizes { beam: self.quality.as_deref().is_some_and(|q| q.starts_with("ISO 13919-1-")), ..sizes };
        tolerance(self.family(), joint, deviation, sizes, level).map(|b| b.with_override(self.tolerances.get(deviation.key()).copied()))
    }

    /// The joint whose row the tilt of this butt weld's plates goes by: a beam weld's quality standard has one of its own.
    pub(crate) fn butt_tilt_joint(&self) -> Joint {
        let beam = Family::of(&self.symbol_standard) == Family::Iso && self.quality.as_deref().is_some_and(|q| q.starts_with("ISO 13919-1-"));
        if beam { Joint::Fusion } else { Joint::Butt }
    }

    /// What an own value of this weld for `deviation` left empty stands for: its standard's silent band where that is
    /// one number for parts of any size, and the row it comes from. `None` where its type is not judged by it.
    pub fn standard_band(&self, deviation: Deviation) -> Option<(Option<f64>, &'static str)> {
        let joint = match self.weld_type.as_str() {
            "fillet" => Joint::Fillet,
            "butt" if deviation == Deviation::Tilt => self.butt_tilt_joint(),
            "butt" => Joint::Butt,
            "edge" => Joint::Edge,
            "stud" => Joint::Stud,
            _ => return None,
        };
        let standard = Self { tolerances: BTreeMap::new(), ..self.clone() };
        // (a small joint and a large one: the same band at both does not go by the parts)
        let at = |t: f64, l: f64| {
            let sizes = Sizes { t, a: Some(t), reach: Some(t), l: Some(l), tube: false, beam: false, corner: false, b: Some(t) };
            standard.tolerance(joint, deviation, sizes, crate::weld_build::level(self))
        };
        let (small, large) = (at(1.0, 100.0)?, at(100.0, 2000.0)?);
        Some(((small.silent == large.silent).then_some(small.silent), small.source))
    }
}
/// `points` as a row, in any order: how many and how far apart, where there are two or more the same distance apart on
/// one straight line.
pub(crate) fn even_row(mut points: Vec<[f64; 3]>) -> Option<(u16, f64)> {
    // shortcut: equal within 0.01 mm, the smallest step the panel's sizes are typed in; a row
    // placed by clicks is seldom that even, by a pattern or a sketch it is exact
    const EVEN_MM: f64 = 0.01;
    let apart = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).det_powi(2) + (a[1] - b[1]).det_powi(2) + (a[2] - b[2]).det_powi(2)).sqrt();
    // clicked in any order: read from one end of the row to the other, the first one clicked first where it is an end
    let clicked = *points.first()?;
    let end = points.iter().copied().max_by(|a, b| apart(*a, clicked).total_cmp(&apart(*b, clicked)))?;
    points.sort_by(|a, b| apart(*b, end).total_cmp(&apart(*a, end)));
    let (first, last) = (*points.first()?, *points.last()?);
    let pitch = apart(first, *points.get(1)?);
    let n = points.len();
    let even = points.windows(2).all(|w| matches!(w, [a, b] if (apart(*a, *b) - pitch).abs() <= EVEN_MM));
    let straight = (apart(first, last) - pitch * (n - 1) as f64).abs() <= EVEN_MM;
    if !(even && straight && pitch > EVEN_MM) {
        return None;
    }
    Some((u16::try_from(n).ok()?, pitch))
}

/// The weld procedure `name` as a symbol's tail shows it: with `WPS` before it, unless the name starts with that word
/// itself, or with `pWPS` of a preliminary one, in capitals or not (`WPS-017`, `wps 12`, `pWPS-3`).
fn procedure_words(name: &str) -> String {
    let name = name.trim();
    let word = name.split(|c: char| !c.is_alphabetic()).next().unwrap_or_default();
    if ["WPS", "pWPS"].iter().any(|own| word.eq_ignore_ascii_case(own)) { name.to_owned() } else { format!("WPS {name}") }
}

/// ISO 4063:2023 forms: `135`, a group `13`, a variant `131-D`, a hybrid `522+15`.
// shortcut: a variant is 1-3 capital letters, not checked against ISO 4063:2023's own list (paywalled); narrow once it is read.
pub fn process_valid(p: &str) -> bool {
    let digits = |n: &str| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
    p.len() <= 32
        && p.split('+').all(|part| match part.split_once('-') {
            Some((n, v)) => digits(n) && (1..=3).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_uppercase()),
            None => digits(part),
        })
}
pub(crate) fn plain(name: &str, text: Option<&str>, max: usize) -> Result<(), String> {
    if text.is_some_and(|t| t.trim().is_empty() || t.len() > max || !solidcraft_geom::plain_text::is_plain_line(t)) {
        return Err(format!("{name} must be one plain line of at most {max} bytes"));
    }
    Ok(())
}
fn label_valid(label: &str) -> bool {
    // A label like "W12" would read as another weld's number; spaces round it would hide that ("W3 ").
    let number_like = label.strip_prefix('W').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    plain("label", Some(label), MAX_LABEL_BYTES).is_ok() && label.trim() == label && !number_like
}
pub(crate) fn dimension(v: f64) -> bool {
    v.is_finite() && (MIN_DIMENSION_MM..=MAX_DIMENSION_MM).contains(&v)
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "WrittenRecord")]
pub struct WeldRecord {
    pub id: u64,
    pub number: u32,
    /// Shown in place of W<number> when set (Q210); the number stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub settings: WeldSettings,
    pub symbol: Option<Weld>,
    /// Where its symbol sits in the 3D view when the user moved it (T309,
    /// [`crate::weld_symbol_place`]); none: the default place. Left out of the file when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_place: Option<crate::weld_symbol_place::Placement>,
    /// Suppressed (W87): kept with its settings, but no bead is built or drawn and no symbol shown.
    /// Left out of the file when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
    /// Its symbol was deleted from the model (W87); the bead stays. Left out of the file when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub symbol_deleted: bool,
    /// How far its review is, as the user marked it (T283); the app never sets or clears it. Left out of the file when
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<WeldReview>,
    /// The results of its tests, as the user entered them (W71); the app never judges, sets or clears one. Left out of the
    /// file when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<WeldTest>,
}
/// The most results a weld keeps.
pub const MAX_TESTS: usize = 100;
/// A test of a weld and its result (W71). Who tested is not kept: a design goes to others, and may be read by outside
/// programs; the report's number leads to them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeldTest {
    /// One of [`NDT_METHODS`].
    pub method: String,
    pub result: TestResult,
    /// The day, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// The number or file of its report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// What was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
    /// What the weld was then, in words ([`crate::weld_grade::as_tested`]), noted as the result is entered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
}
/// What came of a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestResult {
    Accepted,
    Rejected,
    Repaired,
}
impl TestResult {
    pub const ALL: [TestResult; 3] = [Self::Accepted, Self::Rejected, Self::Repaired];
    /// Its name as saved and in lists.
    pub fn name(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Repaired => "repaired",
        }
    }
}
/// Whether `text` is a day of the calendar written `YYYY-MM-DD`: two such texts are in the order of
/// their days.
fn day_valid(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes.iter().enumerate().any(|(at, b)| if at == 4 || at == 7 { *b != b'-' } else { !b.is_ascii_digit() }) {
        return false;
    }
    let number = |digits: &[u8]| digits.iter().fold(0u32, |n, digit| n * 10 + u32::from(digit - b'0'));
    let (year, month, day) = (number(&bytes[..4]), number(&bytes[5..7]), number(&bytes[8..]));
    let days = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1..=days).contains(&day)
}

impl WeldTest {
    /// A method there is, a real day, every text one plain line.
    pub fn validate(&self) -> Result<(), String> {
        if !NDT_METHODS.contains(&self.method.as_str()) {
            return Err(format!("the test method must be one of {}", NDT_METHODS.join(", ")));
        }
        if self.date.as_deref().is_some_and(|day| !day_valid(day)) {
            return Err("the day of a test must be written YYYY-MM-DD".into());
        }
        plain("the test report", self.report.as_deref(), 256)?;
        plain("the test remark", self.remark.as_deref(), 256)?;
        plain("what was tested", self.of.as_deref(), 1024)
    }
}
/// How far a weld's review is (T283): the user's own mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeldReview {
    Draft,
    Checked,
    Approved,
}
impl WeldReview {
    pub const ALL: [WeldReview; 3] = [Self::Draft, Self::Checked, Self::Approved];
    /// Its name as saved and in lists.
    pub fn name(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Checked => "checked",
            Self::Approved => "approved",
        }
    }
}
/// What a weld-on part is to its weld and symbol (W207).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnPartWhat {
    Stud,
    Nut,
    Screw,
    Tab,
    Pin,
}
impl OnPartWhat {
    /// Its name in the app's texts: `ui.weld.type.<this>`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Stud => "stud",
            Self::Nut => "nut",
            Self::Screw => "screw",
            Self::Tab => "tab",
            Self::Pin => "pin",
        }
    }

    /// Its name in a symbol's tail and in what is told of its weld.
    pub fn words(self) -> &'static str {
        match self {
            Self::Stud => "stud",
            Self::Nut => "weld nut",
            Self::Screw => "weld screw",
            Self::Tab => "earth tab",
            Self::Pin => "weld pin",
        }
    }

    /// Whether spots join it to its sheet, on its projections: its symbol has the spot's sign, not the stud's.
    fn on_spots(self) -> bool {
        matches!(self, Self::Nut | Self::Screw)
    }
}
/// What is seen of a weld-on part's weld round its foot, in millimetres.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outside {
    /// What the weld's process makes of a stud without a part.
    #[default]
    Usual,
    /// Nothing: a nut on its projections shows no metal outside.
    None,
    /// The collar of a drawn arc: its outer diameter and height.
    Collar([f64; 2]),
    /// A smooth ring along the foot's own outline: how far it goes out, and up the foot's side.
    Ring([f64; 2]),
}
/// The spots a projection weld melts under a foot, in millimetres: ovals turned about the upright, half in the part and
/// half in the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeltedSpots {
    /// How many, evenly round the foot's middle. The first lies under a corner of a foot that has corners.
    pub count: u32,
    /// The diameter of the circle through their middles.
    pub circle: f64,
    /// How wide and how thick each is.
    pub size: [f64; 2],
}
/// What is melted under a weld-on part's foot. It changes no part and adds no metal.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Under {
    /// A layer this thick under the whole foot, half in the part and half in the sheet, in millimetres.
    Layer(f64),
    /// A few spots.
    Spots(MeltedSpots),
}
/// The weld-on part a stud weld holds (W207), as its symbol and its bead need it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnPart {
    /// What it is.
    pub what: OnPartWhat,
    /// Its size and standard as the symbol's tail names it, `M8 ISO 21670`.
    pub name: String,
    /// The weld round its foot. Left out of the file when the usual one.
    #[serde(default, skip_serializing_if = "usual_outside")]
    pub outside: Outside,
    /// What is melted under its foot. Left out of the file when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<Under>,
}
fn usual_outside(outside: &Outside) -> bool {
    *outside == Outside::Usual
}
/// The longest name of a weld-on part, and the most spots under its foot.
const MAX_PART_NAME_BYTES: usize = 96;
const MAX_MELTED_SPOTS: u32 = 64;
impl OnPart {
    /// # Errors
    /// A name that is not one plain line, a size out of range, no spots or too many.
    pub fn validate(&self) -> Result<(), String> {
        plain("`on_part.name`", Some(&self.name), MAX_PART_NAME_BYTES)?;
        let outside = match self.outside {
            Outside::Usual | Outside::None => true,
            Outside::Collar(size) | Outside::Ring(size) => size.iter().all(|v| dimension(*v)),
        };
        let under = match self.under {
            None => true,
            Some(Under::Layer(thick)) => dimension(thick),
            Some(Under::Spots(spots)) => {
                (1..=MAX_MELTED_SPOTS).contains(&spots.count) && dimension(spots.circle) && spots.size.iter().all(|v| dimension(*v))
            }
        };
        if outside && under { Ok(()) } else { Err("the weld of `on_part` has a size out of range".into()) }
    }
}
/// A weld converted to bodies (#24180 W78): `feature`, a base feature, holds a copy of one of the
/// beads of weld `weld`. While that feature builds, the weld's own beads are not drawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeldBody {
    pub weld: u64,
    pub feature: u64,
    /// The parts the weld's beads touched when they were converted, by body name: they stay welded
    /// though no bead is built any more to find them. Left out of the file when empty.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub touched: std::collections::BTreeSet<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenRecord {
    id: u64,
    number: u32,
    #[serde(default)]
    label: Option<String>,
    settings: WeldSettings,
    #[serde(default)]
    symbol: Option<Weld>,
    #[serde(default)]
    symbol_place: Option<crate::weld_symbol_place::Placement>,
    #[serde(default)]
    suppressed: bool,
    #[serde(default)]
    symbol_deleted: bool,
    #[serde(default)]
    review: Option<WeldReview>,
    #[serde(default)]
    tests: Vec<WeldTest>,
}
impl TryFrom<WrittenRecord> for WeldRecord {
    type Error = String;
    fn try_from(r: WrittenRecord) -> Result<Self, String> {
        if r.id == 0 || r.id > MAX_FEATURE_ID || r.number == 0 || r.number > MAX_NUMBER || r.label.as_deref().is_some_and(|l| !label_valid(l)) {
            return Err("invalid weld identity".into());
        }
        // (a symbol standard this build does not know does not take the weld with it)
        r.settings.as_known().validate()?;
        if let Some(symbol) = &r.symbol {
            symbol.validate().map_err(|e| e.to_string())?;
        }
        if let Some(place) = &r.symbol_place {
            place.validate()?;
        }
        if r.tests.len() > MAX_TESTS {
            return Err("too many test results on a weld".into());
        }
        r.tests.iter().try_for_each(WeldTest::validate)?;
        Ok(Self {
            id: r.id,
            number: r.number,
            label: r.label,
            settings: r.settings,
            symbol: r.symbol,
            symbol_place: r.symbol_place,
            suppressed: r.suppressed,
            symbol_deleted: r.symbol_deleted,
            review: r.review,
            tests: r.tests,
        })
    }
}
impl WeldRecord {
    /// Whether `other`'s symbol says and looks the same, so that one symbol may have an arrow to each (ISO 2553:2019
    /// 4.6.2). Read from the records alone: what the beads built make of a symbol is not known here.
    pub fn same_symbol(&self, other: &Self) -> bool {
        let symbol = |r: &Self| r.symbol.clone().or_else(|| r.settings.symbol().ok());
        let (own, others) = (symbol(self), symbol(other));
        own.is_some()
            && own == others
            && self.settings.symbol_standard == other.settings.symbol_standard
            && self.settings.symbol_look == other.settings.symbol_look
            && self.settings.root_sign() == other.settings.root_sign()
    }

    /// What the table, the map and drawings show: the label, else W<number>.
    pub fn name(&self) -> String {
        self.label.clone().unwrap_or_else(|| format!("W{}", self.number))
    }
}
/// The weld among `welds` that already has a point with one of `settings`' source ids, and that
/// id: a source id names one spot in the design, so a weld that repeats one is refused.
pub fn source_taken<'a>(welds: &'a [WeldRecord], settings: &WeldSettings) -> Option<(&'a WeldRecord, &'a PickSource)> {
    let wanted: BTreeSet<&PickSource> = settings.sources().collect();
    if wanted.is_empty() {
        return None;
    }
    welds.iter().find_map(|weld| weld.settings.sources().find(|source| wanted.contains(source)).map(|source| (weld, source)))
}
/// The weld among `welds` that already lies where `settings` would (pg2-1 #4: two welds in exactly
/// the same place were both kept), so a new one is refused: of the same type, picking the same
/// faces and edges of the same parts in each pick group (wherever on them it was clicked) and the
/// same fixed points, on a side the other one also covers, their footprints along the joint
/// overlapping. A weld of another type on the same joint (a fillet over a groove) is not one, nor
/// two intermittent welds of different lengths (they may interleave), nor a weld with no picks
/// (a symbol only).
pub fn place_taken<'a>(welds: &'a [WeldRecord], settings: &WeldSettings) -> Option<&'a WeldRecord> {
    places_taken(welds, settings).into_iter().next()
}
/// Every weld that [`place_taken`] finds.
pub fn places_taken<'a>(welds: &'a [WeldRecord], settings: &WeldSettings) -> Vec<&'a WeldRecord> {
    // each pick by its part and face or edge; a place on it (a spot's, a stud's, a tack's point)
    // and a pick on no part by where it is too (to 0.001 mm); a plug's face too, where the click
    // says which of the plate's holes (pg-guide-s2 PL16), and a stud's, where it says the place on
    // the plate (w831: a second stud on one plate was refused as the same weld)
    let place = |s: &WeldSettings| -> BTreeSet<String> {
        // (a weld over a contact area is the one between its two parts, whichever faces name them)
        if s.weld_type == "interface" {
            return s.picks.values().flatten().filter_map(|p| p.body.clone()).collect();
        }
        let at = |p: Option<[f64; 3]>| p.map(|p| format!("{:.3},{:.3},{:.3}", p[0], p[1], p[2])).unwrap_or_default();
        let stud = s.weld_type == "stud";
        s.picks
            .iter()
            .filter(|(group, _)| group.as_str() != "start")
            .flat_map(|(group, picks)| {
                picks.iter().map(move |p| match (&p.body, p.index) {
                    (Some(body), Some(index)) if group != "point" && p.point.is_none() && !((stud || group == "hole") && p.edge.is_none()) => {
                        format!("{group}|{body}|{index}|{}", p.edge.is_some())
                    }
                    _ => format!("{group}|{:?}|{:?}|{}|{}|{}", p.body, p.index, at(p.point), at(p.edge), at(p.face)),
                })
            })
            .collect()
    };
    let wanted = place(settings);
    if wanted.is_empty() {
        return Vec::new();
    }
    let sides = |s: &WeldSettings| match (s.both_sides || s.weld_type == "interface", s.side == "other") {
        (true, _) => [true, true],
        (false, true) => [false, true],
        (false, false) => [true, false],
    };
    let mine = sides(settings);
    // along the joint: the whole of it, or a From/To from the same start, saved as [start, length];
    // two footprints overlap where the clearance between them, c = d − (a + b), is below zero (d
    // between their middles, start + length / 2, a and b their half lengths). By a millionth of a mm, as
    // finely as lengths are written: where two only meet, c comes out a rounding to either side of zero
    let overlap = |w: &WeldSettings| match (w.extent, settings.extent) {
        // (what limits measured moves with them: only the beads as laid tell, which weld.create compares)
        _ if w.limits.is_some() || settings.limits.is_some() => false,
        (Some(p), Some(q)) => {
            let (d, a, b) = (((p[0] + p[1] / 2.0) - (q[0] + q[1] / 2.0)).abs(), p[1].abs() / 2.0, q[1].abs() / 2.0);
            w.picks.get("start") == settings.picks.get("start") && d - (a + b) < -1e-6
        }
        _ => true,
    };
    // the parts that the picks of `s` on the edge or face `p` is on are welded to, where every one says so
    let beside = |s: &WeldSettings, group: &str, p: &WeldPick| -> Option<BTreeSet<String>> {
        let same = |q: &&WeldPick| (&q.body, q.index, q.edge.is_some()) == (&p.body, p.index, p.edge.is_some());
        s.picks.get(group)?.iter().filter(same).map(|q| q.from_edges.as_ref()?.beside.clone()).collect()
    };
    // the same edge or face, but at another bearer: a weld of its own (W728)
    let elsewhere = |w: &WeldSettings| {
        let mut picks = settings.picks.iter().filter(|(group, _)| group.as_str() != "start").flat_map(|(g, picks)| picks.iter().map(move |p| (g, p)));
        picks.any(|(g, p)| matches!((beside(settings, g, p), beside(w, g, p)), (Some(a), Some(b)) if a.is_disjoint(&b)))
    };
    let there = welds.iter().filter(|weld| {
        let w = &weld.settings;
        let theirs = sides(w);
        w.weld_type == settings.weld_type
            && [false, true].into_iter().any(|other| {
                let rows = (w.spans_of(other), settings.spans_of(other));
                mine[usize::from(other)] && theirs[usize::from(other)] && (rows.0.is_none() || rows.1.is_none() || rows.0 == rows.1)
            })
            && overlap(w)
            && place(w) == wanted
            && !elsewhere(w)
    });
    there.collect()
}
/// The number a new weld gets: one past the highest; None past the limit.
pub fn next_number(welds: &[WeldRecord]) -> Option<u32> {
    welds.iter().map(|w| w.number).max().unwrap_or(0).checked_add(1).filter(|n| *n <= MAX_NUMBER)
}
/// W1..Wn in creation order (ids grow with creation); labels stay.
pub fn renumber(welds: &mut [WeldRecord]) {
    let mut order: Vec<usize> = (0..welds.len()).collect();
    order.sort_by_key(|&i| welds[i].id);
    for (n, i) in (1..).zip(order) {
        welds[i].number = n;
    }
}
/// Weld `id` is called `name` from now on, as the user typed it: W12 (or w12, or 12) is its number, and a label it had
/// goes; anything else is a label shown in place of the number; nothing typed shows the number again.
pub fn rename(welds: &mut [WeldRecord], id: u64, name: &str) -> Result<(), String> {
    let name = name.trim();
    let digits = name.strip_prefix(['W', 'w']).unwrap_or(name);
    let is_number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    if is_number {
        // (more digits than a number holds are past the limit too)
        set_number(welds, id, digits.parse().unwrap_or(u32::MAX))?;
    }
    set_label(welds, id, (!is_number && !name.is_empty()).then(|| name.to_owned()))
}
/// The number typed for weld `id` (W7 typed as W12); refused when another weld has it.
pub fn set_number(welds: &mut [WeldRecord], id: u64, number: u32) -> Result<(), String> {
    if !(1..=MAX_NUMBER).contains(&number) {
        return Err(format!("a weld's number is W1 to W{MAX_NUMBER}"));
    }
    if let Some(other) = welds.iter().find(|w| w.id != id && w.number == number) {
        let shown = other.label.as_ref().map(|l| format!(" (it is shown as \"{l}\")")).unwrap_or_default();
        return Err(format!("another weld has the number W{number} already{shown}: type a free number, or change that weld's first"));
    }
    welds.iter_mut().find(|w| w.id == id).ok_or("weld does not exist")?.number = number;
    Ok(())
}
/// A label shown in place of W<n> for weld `id`, or None for W<n> again; unique among the welds.
pub fn set_label(welds: &mut [WeldRecord], id: u64, label: Option<String>) -> Result<(), String> {
    if let Some(l) = &label {
        if !label_valid(l) {
            return Err(format!("a weld's name is one plain line of at most {MAX_LABEL_BYTES} bytes, and not W with a number"));
        }
        if let Some(other) = welds.iter().find(|w| w.id != id && w.label.as_ref() == Some(l)) {
            return Err(format!("another weld (W{}) is called \"{l}\" already: type another name, or change that weld's first", other.number));
        }
    }
    welds.iter_mut().find(|w| w.id == id).ok_or("weld does not exist")?.label = label;
    Ok(())
}
/// Stream the list with a cap rather than allocating an unbounded saved list first.
pub fn deserialize_records<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<WeldRecord>, D::Error> {
    struct Records;
    impl<'de> serde::de::Visitor<'de> for Records {
        type Value = Vec<WeldRecord>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded list of weld graphics")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut records = Vec::new();
            let mut ids = BTreeSet::new();
            let mut numbers = BTreeSet::new();
            let mut labels = BTreeSet::new();
            let mut sources = BTreeSet::new();
            while let Some(record) = seq.next_element::<WeldRecord>()? {
                if records.len() >= MAX_WELDS
                    || !ids.insert(record.id)
                    || !numbers.insert(record.number)
                    || record.label.as_ref().is_some_and(|l| !labels.insert(l.clone()))
                    || record.settings.sources().any(|source| !sources.insert(source.clone()))
                {
                    return Err(serde::de::Error::custom("too many welds or repeated weld identity"));
                }
                records.push(record);
            }
            Ok(records)
        }
    }
    d.deserialize_seq(Records)
}

#[cfg(test)]
mod day_tests {
    use super::day_valid;

    /// Leap years: every fourth, not 2100, but 2000.
    #[test]
    fn a_day_is_one_of_the_calendar() {
        for day in ["2028-02-29", "2000-02-29", "2026-12-31", "2026-04-30"] {
            assert!(day_valid(day), "{day}");
        }
        for day in ["2026-02-29", "2100-02-29", "2026-04-31", "2026-13-01", "2026-00-10", "2026-1-1", "31.01.2028", ""] {
            assert!(!day_valid(day), "{day}");
        }
    }
}
