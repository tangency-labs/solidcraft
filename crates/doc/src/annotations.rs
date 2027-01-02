//! Model annotations (RFC 0025, model-based definition): datum features, feature control frames
//! and toleranced dimensions on the 3D model, read on **annotation planes**.
//!
//! - **Where they live:** each plane belongs to a component (0 is the design's root), as that
//!   component's features and bodies do. Planes are Browser items, never timeline features: an
//!   annotation never changes geometry, so it never costs a rebuild step. They are evaluated after
//!   the timeline, and only when something reads them (a list, a check, the view).
//! - **What a plane is** ([`PlaneSource`]): a plane the design already has (an origin plane, a
//!   construction plane, a fixed plane for a view), or a planar face by persistent name, which the
//!   plane follows.
//! - **Dimensions are sketch dimensions.** A plane holds the same [`Sketch`] every sketch uses; its
//!   dimensions are driven (reference) constraints carrying the shared
//!   [`solidcraft_sketch::DimensionTolerance`].
//! - **Frames and datums are the GD&T records.** [`ModelFrame`] and [`ModelDatum`] keep the
//!   drawing's content fields (`characteristic`, `zone`, `datums`; `letters`) with the same types
//!   and rules ([`solidcraft_geom::gdt`]); only the host differs: what they control is a model face
//!   or edge by persistent name ([`ModelControls`]), and their place is on their plane.
//! - **Lost references are kept.** A face or edge that is gone marks its annotation lost
//!   ([`Status::Lost`]); nothing is deleted or moved to other geometry. The findings a drawing's GD&T
//!   gives (a letter no datum has, a grammar the standard refuses, a repeated letter) are the same
//!   here, per component ([`Attention`]).
//!
//! The rules, beside the records': ids are unique among planes, frames and datums; a plane's
//! component and name (1 to [`MAX_NAME_BYTES`] bytes, no control characters); references keep a
//! drawing dimension's reference rules; places and offsets are finite and at most [`MAX_REAL`] each
//! way; a leader's place along an edge is from 0 to 1; a datum's letters are one or two capitals
//! without I, O and Q; a frame names at most three datums; at most [`MAX_PLANES`] planes, and at
//! most [`MAX_PER_PLANE`] frames and as many datums on each.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::gdt::{self, Characteristic, DatumReference, Feature, Standard, Zone};
use solidcraft_sketch::Sketch;

use crate::drawing::dimension::{check_edge, check_face, gone};
use crate::drawing::gdt::{Attention, check_letters, next_letter};
use crate::format::MAX_REAL;
use crate::model_ref::{ModelEdge, ModelFace, Reference, Status};
use crate::naming::strip_edge_piece;
use crate::persistent_name::{EdgeName, FaceName, FeatureId};
use crate::{DocError, Document, Model, PlaneRef, Result};

/// The most annotation planes a design may have.
pub const MAX_PLANES: usize = 1_000;
/// The most frames, and the most datums, one plane may hold.
pub const MAX_PER_PLANE: usize = 1_000;
/// The longest plane name, in bytes.
pub const MAX_NAME_BYTES: usize = 256;

/// A design's annotations (`Document::annotations`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotations {
    /// ISO or ASME for each component that has chosen one (0 = root), as a drawing has one
    /// (`Drawing::gdt_standard`). Unset: [`Annotations::standard_in_use`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub standards: BTreeMap<u64, Standard>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planes: Vec<AnnotationPlane>,
}

/// What an annotation plane lies on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PlaneSource {
    /// A plane the design has: an origin plane (XY, XZ, YZ), a construction plane, a plane offset
    /// from one, or a fixed plane in the component's frame (one made for a view).
    Plane { plane: PlaneRef },
    /// A planar face by persistent name, moved `offset_mm` along its normal. `plane` is the face's
    /// plane when it was last found: where a lost plane stays.
    Face {
        face: ModelFace,
        plane: Plane,
        #[serde(default, skip_serializing_if = "is_zero")]
        offset_mm: f64,
    },
}

/// A plane that plane-bound annotations are read on (ISO 16792 and ASME Y14.41 use the same idea).
/// Its sketch's +Y is the reading direction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnotationPlane {
    pub id: u64,
    /// The component it belongs to (0 = the design's root).
    #[serde(default)]
    pub component: u64,
    /// "Front", "Top", "Bore section"...
    pub name: String,
    pub on: PlaneSource,
    /// The same sketch type every sketch uses: links to projected model geometry and driven
    /// dimensions on them, nothing drawn by hand.
    #[serde(default = "Sketch::new", skip_serializing_if = "sketch_is_empty")]
    pub sketch: Sketch,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<ModelFrame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub datums: Vec<ModelDatum>,
    /// Kept but not drawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// What a frame controls, or what a datum feature is, on the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelControls {
    /// A surface: the leader ends on the face at `at`, a point of it in the design's frame when it
    /// was picked.
    Face { face: ModelFace, at: Vec3 },
    /// An edge (or a face seen edge-on): the leader ends `along` it, as a part of its length from
    /// its start; none, its middle.
    Edge {
        edge: ModelEdge,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        along: Option<f64>,
    },
    /// A size dimension on the same plane: its feature of size. No leader of its own.
    Dimension { constraint: String },
}

impl ModelControls {
    /// The model reference it keeps, if it keeps one.
    pub fn reference(&self) -> Option<Reference<'_>> {
        match self {
            ModelControls::Face { face, .. } => Some(Reference::Face(face)),
            ModelControls::Edge { edge, .. } => Some(Reference::Edge(edge)),
            ModelControls::Dimension { .. } => None,
        }
    }

    /// What its grammar treats it as: a surface, or a size dimension's derived feature of size.
    pub fn feature(&self) -> Feature {
        match self {
            ModelControls::Dimension { .. } => Feature::DerivedFeatureOfSize,
            ModelControls::Face { .. } | ModelControls::Edge { .. } => Feature::Surface,
        }
    }
}

/// Which annotation of a design this is, for a list outside it such as an inspection report:
/// `frame/7`, `datum/5` or `dimension/4/k1` (the plane, then the dimension on it).
///
/// Made of the ids the design saves and nothing else, so it is the same after a step is moved, a body
/// renamed, an annotation edited or the design saved and opened, and it needs no list of its own.
/// Ids aren't given twice, so a deleted annotation's never means another one. It holds inside one
/// design.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AnnotationId {
    Frame(u64),
    Datum(u64),
    Dimension { plane: u64, constraint: String },
}

impl AnnotationId {
    /// The id that `text` writes, as [`AnnotationId`]'s `Display` does. `None` for any other text.
    pub fn parse(text: &str) -> Option<AnnotationId> {
        let (kind, rest) = text.split_once('/')?;
        let id = match kind {
            "frame" => AnnotationId::Frame(rest.parse().ok()?),
            "datum" => AnnotationId::Datum(rest.parse().ok()?),
            "dimension" => {
                let (plane, constraint) = rest.split_once('/')?;
                AnnotationId::Dimension { plane: plane.parse().ok()?, constraint: constraint.to_owned() }
            }
            _ => return None,
        };
        // Only the one way it is written: no `+7` or `007`.
        (id.to_string() == text).then_some(id)
    }
}

impl std::fmt::Display for AnnotationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnnotationId::Frame(id) => write!(f, "frame/{id}"),
            AnnotationId::Datum(id) => write!(f, "datum/{id}"),
            AnnotationId::Dimension { plane, constraint } => write!(f, "dimension/{plane}/{constraint}"),
        }
    }
}

/// A feature control frame on the model: the drawing frame's content, hosted on a plane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFrame {
    pub id: u64,
    pub controls: ModelControls,
    /// Its lower-left corner, in millimetres on its plane (the plane's sketch coordinates).
    pub at: [f64; 2],
    pub characteristic: Characteristic,
    pub zone: Zone,
    /// Primary, secondary and tertiary, as many as it has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub datums: Vec<DatumReference>,
    /// Measurement conditions of this requirement, distinct from surface texture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FlatnessFilter>,
    /// Results in acquisition order. Editing a frame never rewrites an earlier check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<FlatnessCheck>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOwner {
    Feature,
    Tolerance,
}

/// Keep the supplied units. Only compare like quantities, in parameter order.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterParameter {
    Mm(f64),
    Um(f64),
    Count(u32),
}

impl FilterParameter {
    const UM_PER_MM: f64 = 1000.0;

    fn in_mm(self) -> Option<f64> {
        match self {
            Self::Mm(mm) => Some(mm),
            Self::Um(um) => Some(um / Self::UM_PER_MM),
            Self::Count(_) => None,
        }
    }

    fn equivalent(self, other: Self) -> bool {
        match (self, other) {
            // Validated lengths are finite and positive, so bit distance counts representable
            // steps. Converting 2.1 µm rounds one step above the literal 0.0021 mm.
            (Self::Mm(mm), Self::Um(um)) | (Self::Um(um), Self::Mm(mm)) => mm.to_bits().abs_diff((um / Self::UM_PER_MM).to_bits()) <= 1,
            _ => self == other,
        }
    }
}

/// A declaration about the supplied measurements. The point checker never filters them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FlatnessFilter {
    Gaussian { owner: FilterOwner, parameters: Vec<FilterParameter> },
}

impl FlatnessFilter {
    fn equivalent(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Gaussian { owner, parameters }, Self::Gaussian { owner: other, parameters: values }) => {
                owner == other && parameters.len() == values.len() && parameters.iter().zip(values).all(|(&x, &y)| x.equivalent(y))
            }
        }
    }
}

pub fn validate_filters(filters: &[FlatnessFilter]) -> Result<()> {
    require(filters.len() <= 2, || "at most one filter on the feature and one on the tolerance".into())?;
    let mut previous = None;
    for FlatnessFilter::Gaussian { owner, parameters } in filters {
        require(previous != Some(*owner), || "a filter owner is repeated".into())?;
        previous = Some(*owner);
        require(parameters.len() <= 8 && parameters.first().is_some_and(|p| p.in_mm().is_some()), || {
            "a Gaussian filter starts with a cut-off length and takes at most eight parameters".into()
        })?;
        for &p in parameters {
            let valid = match p {
                FilterParameter::Count(n) => n > 0,
                _ => p.in_mm().is_some_and(|mm| mm > 0.0 && mm <= MAX_REAL),
            };
            require(valid, || "a filter parameter must be a positive count or a finite positive length within the model limits".into())?;
        }
    }
    Ok(())
}

/// A saved check describes one flatness requirement on one named face. Display position
/// and camera changes have no bearing on whether the requirement still matches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlatnessCheck {
    pub face: ModelFace,
    pub standard: Standard,
    pub tolerance_mm: f64,
    pub filters: Vec<FlatnessFilter>,
    pub points: usize,
    pub point_uncertainty_mm: f64,
    pub width_mm: f64,
    pub fits: bool,
}

pub const MAX_FLATNESS_CHECKS: usize = 100;

impl FlatnessCheck {
    pub fn matches_requirement(&self, frame: &ModelFrame, standard: Standard) -> bool {
        self.standard == standard
            && frame.characteristic == Characteristic::Flatness
            && matches!(&frame.controls, ModelControls::Face { face, .. } if face == &self.face)
            && self.tolerance_mm == frame.zone.value_mm
            && frame.frame(standard).validate().is_ok()
            && frame.matches_filters(&self.filters)
    }
}

impl ModelFrame {
    pub fn matches_filters(&self, filters: &[FlatnessFilter]) -> bool {
        // Each owner occurs at most once. Only the parameters within its declaration are ordered.
        self.filters.len() == filters.len() && self.filters.iter().all(|a| filters.iter().any(|b| a.equivalent(b)))
    }

    /// The frame as [`gdt`] reads it, in `standard`.
    pub fn frame(&self, standard: Standard) -> gdt::Frame {
        gdt::Frame {
            standard,
            characteristic: self.characteristic,
            feature: self.controls.feature(),
            zone: self.zone.clone(),
            tolerance_text: String::new(),
            datums: self.datums.clone(),
        }
    }
}

/// Where the leader of an annotation on the model ends, in the design's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeaderEnd {
    pub at: Vec3,
    /// On a face: its unit normal there, out of the material (a surface body's: to the side the face
    /// faces). None on an edge, on a face not found, and where a face has none, as at a cone's tip.
    pub normal: Option<Vec3>,
    /// On a face that is found: its index in its body.
    pub face: Option<usize>,
}

impl LeaderEnd {
    /// The end on face `index` of `body` of a leader put at `near`, in the body's frame: the kernel's
    /// closest point on the face as it is trimmed, and the face's normal there, both exact. None when
    /// the kernel finds no closest point, as on a mesh body.
    pub fn on_face(body: &solidcraft_kernel::Body, index: usize, near: Vec3) -> Option<LeaderEnd> {
        Self::on_faces(body, &[(index, near)]).pop().flatten()
    }

    /// [`LeaderEnd::on_face`] of each face and point of `asked`, in order.
    ///
    /// The kernel reads the whole body for each call, and the view asks for every annotation after any
    /// change to the design. So the ends found are kept ([`LeaderEnds`]), and the others are asked for
    /// in one call: again only for another body, face or point.
    pub fn on_faces(body: &solidcraft_kernel::Body, asked: &[(usize, Vec3)]) -> Vec<Option<LeaderEnd>> {
        let known: Vec<_> = LEADER_ENDS.with(|ends| {
            let mut ends = ends.borrow_mut();
            asked.iter().map(|&(index, near)| ends.find(body, index, near)).collect()
        });
        let new: Vec<_> = asked.iter().zip(&known).filter(|(_, end)| end.is_none()).map(|(of, _)| *of).collect();
        let mut found = if new.is_empty() { Vec::new() } else { Self::ask(body, &new) }.into_iter();
        known.into_iter().map(|end| end.unwrap_or_else(|| found.next().flatten())).collect()
    }

    /// [`LeaderEnd::on_faces`], asked of the kernel and kept.
    fn ask(body: &solidcraft_kernel::Body, asked: &[(usize, Vec3)]) -> Vec<Option<LeaderEnd>> {
        let found = body.closest_on_faces_with_normals(asked);
        // Work told to stop has found nothing for that alone.
        let stopped = matches!(found, Err(solidcraft_kernel::KernelError::Stopped(_)));
        let mut found = found.unwrap_or_default().into_iter();
        LEADER_ENDS.with(|ends| {
            let mut ends = ends.borrow_mut();
            ends.calls += 1;
            let kept = |&(index, near): &(usize, Vec3)| {
                let end = found.next().flatten().map(|(at, normal)| LeaderEnd { at, normal, face: Some(index) });
                if !stopped {
                    ends.keep(body, index, near, end);
                }
                end
            };
            asked.iter().map(kept).collect()
        })
    }
}

/// The status on `model` of an annotation on `face` when its name finds no face, or several ([`missing`]).
fn not_one_face(doc: &Document, model: &Model, face: &ModelFace) -> Status {
    missing(doc, model, &face.name, &face.path, Some(face.origin_feature), format!("face `{}` is not found as one face", face.name))
}

/// How many answers [`LeaderEnds`] takes before it lets go of the ones not asked for since it last did:
/// more than the annotations of a large design, and it holds at most twice as many.
pub(crate) const KEPT_ENDS: usize = 4096;

/// A face's index in its body and the exact point a leader was put at.
type EndAsked = (usize, [u64; 3]);
/// The answers to the same question on different bodies.
type EndsFound = HashMap<EndAsked, Vec<(solidcraft_kernel::WeakBodyIdentity, Option<LeaderEnd>)>>;

/// What the kernel answered [`LeaderEnd::on_faces`], each for the very body it was asked on: a body
/// changed in any way is another one. The bodies are held weakly, so none is kept alive.
#[derive(Default)]
struct LeaderEnds {
    /// The answers given or used since `older` was let go, and how many.
    recent: EndsFound,
    count: usize,
    /// The ones before them: used again, one moves to `recent`.
    older: EndsFound,
    /// How often the kernel was called.
    calls: usize,
}

thread_local! {
    /// Kept per thread: the window's thread asks for the annotations it draws, and never waits for another.
    static LEADER_ENDS: RefCell<LeaderEnds> = RefCell::default();
}

impl LeaderEnds {
    fn key(index: usize, near: Vec3) -> EndAsked {
        (index, [near.x, near.y, near.z].map(f64::to_bits))
    }

    fn find(&mut self, body: &solidcraft_kernel::Body, index: usize, near: Vec3) -> Option<Option<LeaderEnd>> {
        let key = Self::key(index, near);
        let known = |ends: &EndsFound| ends.get(&key)?.iter().find(|(of, _)| of.matches(body)).map(|(_, end)| *end);
        if let Some(end) = known(&self.recent) {
            return Some(end);
        }
        let end = known(&self.older)?;
        self.keep(body, index, near, end);
        Some(end)
    }

    fn keep(&mut self, body: &solidcraft_kernel::Body, index: usize, near: Vec3, end: Option<LeaderEnd>) {
        if self.count >= KEPT_ENDS {
            self.older = std::mem::take(&mut self.recent);
            self.count = 0;
        }
        self.count += 1;
        let same = self.recent.entry(Self::key(index, near)).or_default();
        // The body this one replaced, once nothing else has it.
        let before = same.len();
        same.retain(|(of, _)| of.is_alive());
        self.count -= before - same.len();
        same.push((body.weak_identity(), end));
    }
}

/// How often this thread has called the kernel for where leaders end on a body's faces
/// ([`LeaderEnd::on_faces`]): for tests.
#[doc(hidden)]
pub fn leader_end_calls() -> usize {
    LEADER_ENDS.with(|ends| ends.borrow().calls)
}

/// A datum feature on the model: the drawing datum's content, hosted on a plane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelDatum {
    pub id: u64,
    pub controls: ModelControls,
    /// The middle of its box's lower side, in millimetres on its plane.
    pub at: [f64; 2],
    pub letters: String,
}

/// The face of `b` that a model annotation's face `name` finds, as [`Document::finds_one`] reads it:
/// none when the name finds no face or several.
pub fn annotated_face(b: &crate::ModelBody, name: &str) -> Option<usize> {
    annotated_face_match(b, name).map(|(face, _)| face)
}

/// The single face found for an annotation and whether its name follows exact history.
/// A lone survivor of a split can match the stem of a different, removed piece.
pub fn annotated_face_match(b: &crate::ModelBody, name: &str) -> Option<(usize, bool)> {
    let (faces, exact) = crate::drawing::dimension::faces_named(b, name);
    match faces.as_slice() {
        [face] => Some((*face, exact)),
        _ => None,
    }
}

/// How the face, edge or corner called `name` stands on `model` when it isn't found: suppressed when
/// a feature its name holds, or `maker` (the one that made its body), is suppressed or rolled back,
/// failed when one failed, else lost, because `lost`. A suppressed one comes back with its feature,
/// so there is nothing to pick again. What a deleted feature made doesn't, nor what was picked on the
/// deleted placement `path` of its part, and is lost whatever else is suppressed.
pub fn missing(doc: &Document, model: &Model, name: &str, path: &[u64], maker: Option<u64>, lost: String) -> Status {
    if is_deleted(model, name) || is_unplaced(doc, path) {
        return Status::lost(lost);
    }
    let makers: Vec<FeatureId> = features_named(name).into_iter().chain(maker).map(FeatureId).collect();
    gone(model, &makers, lost)
}

/// Whether a feature that made the face, edge or corner called `name` is no longer in the timeline.
/// Those that made the faces around a piece don't count: the piece is found without them.
fn is_deleted(model: &Model, name: &str) -> bool {
    features_named(&strip_edge_piece(name)).iter().any(|id| model.results.iter().all(|r| r.id != *id))
}

/// Whether the placement `path`, its occurrences from the top, is no longer in the design. One that a
/// pattern leaves out for now still is.
fn is_unplaced(doc: &Document, path: &[u64]) -> bool {
    let placed = |parent: u64, id: &u64| doc.occurrences.iter().find(|o| o.id == *id && o.parent == parent).map(|o| o.component);
    path.iter().try_fold(0, placed).is_none()
}

/// The features the face, edge or corner name `name` holds, each once in order: what made it, and
/// for an edge or a corner what made each of its faces. Empty for a name that doesn't read.
pub fn features_named(name: &str) -> BTreeSet<u64> {
    EdgeName::parse(name).map_or_else(|_| BTreeSet::new(), |read| read.faces.iter().flat_map(FaceName::features).map(|f| f.0).collect())
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn sketch_is_empty(sketch: &Sketch) -> bool {
    *sketch == Sketch::new()
}

impl Annotations {
    pub fn is_empty(&self) -> bool {
        self.standards.is_empty() && self.planes.is_empty()
    }

    /// Whether there is a datum, a frame or a dimension on the model: what a STEP file's semantic
    /// PMI can hold. An empty annotation plane and a note are not.
    pub fn has_pmi(&self) -> bool {
        self.planes.iter().any(|p| !p.datums.is_empty() || !p.frames.is_empty() || p.sketch.constraints.iter().any(|c| c.kind.is_dimension()))
    }

    /// The standard component `component`'s annotations read in: the one chosen, else ASME for a
    /// design in inches or feet and ISO for any other, as a drawing reads its paper size.
    pub fn standard_in_use(&self, component: u64, units: &str) -> Standard {
        self.standards.get(&component).copied().unwrap_or(if matches!(units, "in" | "ft") {
            Standard::AsmeY14_5_2018
        } else {
            Standard::Iso1101_2017Iso5459_2024
        })
    }

    /// The frames `after` refuses in a design in `units_after` that these annotations don't in one
    /// in `units`: what another standard, or other units, leave needing attention. In plane then id
    /// order.
    pub fn newly_refused(&self, units: &str, after: &Annotations, units_after: &str) -> Vec<u64> {
        let refused = |a: &Annotations, units: &str| -> Vec<u64> {
            a.findings(units)
                .into_iter()
                .filter_map(|f| match f {
                    Attention::InvalidFrame { frame, .. } => Some(frame),
                    _ => None,
                })
                .collect()
        };
        let before: BTreeSet<u64> = refused(self, units).into_iter().collect();
        refused(after, units_after).into_iter().filter(|id| !before.contains(id)).collect()
    }

    /// Follow simultaneous body renames (old name to new) in what frames and datums are on, in the
    /// faces planes lie on, in the faces of a frame's saved flatness checks, and in the model
    /// geometry a plane's dimensions are on, as a drawing's references do (#44672).
    pub(crate) fn rename_bodies(&mut self, renames: &std::collections::HashMap<&str, &str>) {
        if renames.is_empty() {
            return;
        }
        let links: BTreeMap<String, String> = renames.iter().map(|(old, new)| ((*old).to_string(), (*new).to_string())).collect();
        let follow = |body: &mut String, name: &mut String| {
            if let Some(&new) = renames.get(body.as_str()) {
                *body = new.to_string();
            }
            crate::body_face_names::rename_bodies_in_each([name], &links);
        };
        for plane in &mut self.planes {
            if let PlaneSource::Face { face, .. } = &mut plane.on {
                follow(&mut face.body, &mut face.name);
            }
            for frame in &mut plane.frames {
                frame.checks.iter_mut().for_each(|check| follow(&mut check.face.body, &mut check.face.name));
            }
            let frames = plane.frames.iter_mut().map(|f| &mut f.controls);
            for controls in frames.chain(plane.datums.iter_mut().map(|d| &mut d.controls)) {
                match controls {
                    ModelControls::Face { face, .. } => follow(&mut face.body, &mut face.name),
                    ModelControls::Edge { edge, .. } => follow(&mut edge.body, &mut edge.name),
                    ModelControls::Dimension { .. } => {}
                }
            }
            for link in &mut plane.sketch.links {
                crate::clipboard::remap_link(&mut link.source, &BTreeMap::new(), &links, 0);
                crate::body_face_names::rename_bodies_in_each(crate::body_face_names::link_names(link), &links);
            }
        }
    }

    /// Every id the annotations use: planes, frames and datums.
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.planes.iter().flat_map(|p| std::iter::once(p.id).chain(p.frames.iter().map(|f| f.id)).chain(p.datums.iter().map(|d| d.id)))
    }

    pub fn plane(&self, id: u64) -> Option<&AnnotationPlane> {
        self.planes.iter().find(|p| p.id == id)
    }

    pub fn plane_mut(&mut self, id: u64) -> Option<&mut AnnotationPlane> {
        self.planes.iter_mut().find(|p| p.id == id)
    }

    /// Frame `id` and the plane it is on.
    pub fn frame(&self, id: u64) -> Option<(&AnnotationPlane, &ModelFrame)> {
        self.planes.iter().find_map(|p| p.frames.iter().find(|f| f.id == id).map(|f| (p, f)))
    }

    /// Datum `id` and the plane it is on.
    pub fn datum(&self, id: u64) -> Option<(&AnnotationPlane, &ModelDatum)> {
        self.planes.iter().find_map(|p| p.datums.iter().find(|d| d.id == id).map(|d| (p, d)))
    }

    /// The datums of component `component`, on all its planes, in plane order.
    pub fn datums_of(&self, component: u64) -> impl Iterator<Item = &ModelDatum> + '_ {
        self.planes.iter().filter(move |p| p.component == component).flat_map(|p| p.datums.iter())
    }

    /// The frames of component `component`, on all its planes, in plane order.
    pub fn frames_of(&self, component: u64) -> impl Iterator<Item = &ModelFrame> + '_ {
        self.planes.iter().filter(move |p| p.component == component).flat_map(|p| p.frames.iter())
    }

    /// The first datum of component `component` lettered `letters`.
    pub fn datum_lettered(&self, component: u64, letters: &str) -> Option<&ModelDatum> {
        self.datums_of(component).find(|d| d.letters == letters)
    }

    /// The next free datum letter in component `component`.
    pub fn next_datum_letter(&self, component: u64) -> Option<String> {
        next_letter(self.datums_of(component).map(|d| d.letters.as_str()))
    }

    /// The frames in component `component` that name datum `letters`.
    pub fn frames_naming(&self, component: u64, letters: &str) -> Vec<u64> {
        self.frames_of(component).filter(|f| f.datums.iter().any(|d| d.identifier == letters)).map(|f| f.id).collect()
    }

    /// What needs attention apart from lost references, in plane then id order: frames naming a
    /// letter no datum of their component has, frames whose grammar the standard or pick refuses,
    /// and datums repeating a letter in their component. The same findings a drawing's GD&T gives.
    pub fn findings(&self, units: &str) -> Vec<Attention> {
        let mut out = Vec::new();
        let mut seen: BTreeSet<(u64, &str)> = BTreeSet::new();
        for plane in &self.planes {
            let standard = self.standard_in_use(plane.component, units);
            for frame in &plane.frames {
                if let Err(why) = frame.frame(standard).validate() {
                    out.push(Attention::InvalidFrame { frame: frame.id, why: why.0.into() });
                }
                for datum in &frame.datums {
                    if self.datum_lettered(plane.component, &datum.identifier).is_none() {
                        out.push(Attention::MissingDatum { frame: frame.id, letters: datum.identifier.clone() });
                    }
                }
            }
            for datum in &plane.datums {
                if !seen.insert((plane.component, datum.letters.as_str())) {
                    out.push(Attention::DuplicateDatum { datum: datum.id, letters: datum.letters.clone() });
                }
            }
        }
        out
    }

    /// The records' own rules (the module's list): what a design's annotations must keep to be
    /// read and saved.
    pub fn validate(&self) -> Result<()> {
        require(self.planes.len() <= MAX_PLANES, || format!("a design has at most {MAX_PLANES} annotation planes"))?;
        let mut ids = BTreeSet::new();
        for plane in &self.planes {
            require(plane.id != 0 && ids.insert(plane.id), || format!("annotation plane {} repeats an id", plane.id))?;
            check_name(&plane.name)?;
            require(plane.sketch.plane_placement.as_ref().is_none_or(crate::is_placement), || {
                format!("where the part of annotation plane {} stood is not a placement", plane.id)
            })?;
            match &plane.on {
                PlaneSource::Plane { .. } => {}
                PlaneSource::Face { face, plane: at, offset_mm } => {
                    check_face(face)?;
                    check_point(at.origin)?;
                    check_point(at.x)?;
                    check_point(at.y)?;
                    require(offset_mm.is_finite() && offset_mm.abs() <= MAX_REAL, || format!("a plane's offset is at most {MAX_REAL} mm"))?;
                }
            }
            require(plane.frames.len() <= MAX_PER_PLANE && plane.datums.len() <= MAX_PER_PLANE, || {
                format!("a plane holds at most {MAX_PER_PLANE} frames and {MAX_PER_PLANE} datums")
            })?;
            for frame in &plane.frames {
                require(frame.id != 0 && ids.insert(frame.id), || format!("frame {} repeats an id", frame.id))?;
                check_controls(plane, &frame.controls)?;
                check_at(frame.at)?;
                if !frame.filters.is_empty() {
                    require(frame.characteristic == Characteristic::Flatness && matches!(frame.controls, ModelControls::Face { .. }), || {
                        "filters require a flatness frame on a face".into()
                    })?;
                    validate_filters(&frame.filters)?;
                }
                require(frame.checks.len() <= MAX_FLATNESS_CHECKS, || "too many saved flatness checks on one frame".into())?;
                for check in &frame.checks {
                    check_face(&check.face)?;
                    validate_filters(&check.filters)?;
                    require(
                        (4..=100_000).contains(&check.points)
                            && (0.0..=1000.0).contains(&check.point_uncertainty_mm)
                            && (0.0..=MAX_REAL).contains(&check.width_mm)
                            && (1e-9..=10_000.0).contains(&check.tolerance_mm),
                        || "invalid saved flatness check".into(),
                    )?;
                }
                require(frame.datums.len() <= 3, || "a frame names at most three datums".into())?;
                for datum in &frame.datums {
                    check_letters(&datum.identifier)?;
                }
                require(frame.zone.value_mm.is_finite() && frame.zone.projected_height_mm.is_none_or(f64::is_finite), || {
                    "its tolerance is a finite number".into()
                })?;
            }
            for datum in &plane.datums {
                require(datum.id != 0 && ids.insert(datum.id), || format!("datum {} repeats an id", datum.id))?;
                check_controls(plane, &datum.controls)?;
                check_at(datum.at)?;
                check_letters(&datum.letters)?;
            }
        }
        Ok(())
    }
}

/// Reads a design's annotations and keeps their rules: a file that breaks them is refused, as a
/// drawing that breaks its records' rules is.
pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Annotations, D::Error> {
    let annotations = Annotations::deserialize(d)?;
    annotations.validate().map_err(serde::de::Error::custom)?;
    Ok(annotations)
}

fn require(ok: bool, why: impl FnOnce() -> String) -> Result<()> {
    if ok { Ok(()) } else { Err(DocError::Invalid(why())) }
}

/// A plane's name: 1 to [`MAX_NAME_BYTES`] bytes, without control characters.
pub fn check_name(name: &str) -> Result<()> {
    require(!name.trim().is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control), || {
        format!("a plane's name is 1 to {MAX_NAME_BYTES} bytes, without control characters")
    })
}

fn check_point(p: Vec3) -> Result<()> {
    require([p.x, p.y, p.z].iter().all(|c| c.is_finite() && c.abs() <= MAX_REAL), || format!("a point is at most {MAX_REAL} mm each way"))
}

fn check_at([x, y]: [f64; 2]) -> Result<()> {
    require(x.is_finite() && y.is_finite() && x.abs() <= MAX_REAL && y.abs() <= MAX_REAL, || format!("its place is at most {MAX_REAL} mm each way"))
}

/// Whether constraint `id` of `sketch` is a dimension that measures a size: a feature of size a
/// frame can control, as a drawing's size dimension. Angles do not.
pub fn is_size_dimension(sketch: &Sketch, id: &str) -> bool {
    sketch.constraints.iter().any(|c| c.id == id && c.kind.is_dimension() && !c.kind.is_angle())
}

/// What `controls` names keeps a reference's rules, and a dimension it controls is a size
/// dimension on the same plane.
pub fn check_controls(plane: &AnnotationPlane, controls: &ModelControls) -> Result<()> {
    match controls {
        ModelControls::Face { face, at } => {
            check_face(face)?;
            check_point(*at)
        }
        ModelControls::Edge { edge, along } => {
            check_edge(edge)?;
            require(along.is_none_or(|t| (0.0..=1.0).contains(&t)), || "where its leader ends along its edge is a part of it from 0 to 1".into())
        }
        ModelControls::Dimension { constraint } => require(is_size_dimension(&plane.sketch, constraint), || {
            format!("it controls dimension `{constraint}`, which isn't a size dimension on its plane")
        }),
    }
}

impl Document {
    /// Where annotation plane `plane` stands with the model now: a face it lies on that is no
    /// longer found as one face, or a plane that no longer resolves, is lost (the plane stays where
    /// it was last found, with its annotations). A face a suppressed feature made is suppressed.
    pub fn annotation_plane_status(&self, model: &Model, plane: &AnnotationPlane) -> Status {
        // A plane whose component was deleted is kept for recovery, and reads lost.
        if plane.component != 0 && !self.components.iter().any(|c| c.id == plane.component) {
            return Status::lost(format!("component {} is gone", plane.component));
        }
        match &plane.on {
            PlaneSource::Face { face, .. } => self.annotated_face_status(model, face),
            PlaneSource::Plane { plane: at } => {
                let st = model.state();
                match self.resolve_plane_in(&self.evaluation_values(), at, 0, plane.component, Some(&st)) {
                    Ok(_) => Status::Ok,
                    Err(e) => Status::lost(e.to_string()),
                }
            }
        }
    }

    /// Where a face an annotation names stands with the model now: found as one face, away with a
    /// suppressed or failed feature ([`missing`]), or lost.
    fn annotated_face_status(&self, model: &Model, face: &ModelFace) -> Status {
        if self.finds_one(model, Reference::Face(face)) {
            return Status::Ok;
        }
        not_one_face(self, model, face)
    }

    /// Where an edge an annotation names stands with the model now, and the point `along` it. As a
    /// face is, it is lost with a deleted feature, whatever else is suppressed ([`missing`]).
    fn annotated_edge(&self, model: &Model, edge: &ModelEdge, along: Option<f64>) -> (Status, Option<Vec3>) {
        match self.edge_along(model, edge, along) {
            (Status::Suppressed | Status::Failed(_), _) if is_deleted(model, &edge.name) || is_unplaced(self, &edge.path) => {
                (Status::lost(format!("edge `{}` no longer exists", edge.name)), None)
            }
            found => found,
        }
    }

    /// Annotation plane `plane`'s plane now, in the design's frame: what it lies on, resolved
    /// against `st` (the model after the timeline), and a face plane at its last found place
    /// moved `offset_mm` along its normal.
    pub fn annotation_plane_frame(
        &self,
        vals: &BTreeMap<String, crate::expr::Value>,
        st: &crate::ModelState,
        plane: &AnnotationPlane,
    ) -> Result<Plane> {
        match &plane.on {
            PlaneSource::Plane { plane: at } => self.resolve_plane_in(vals, at, 0, plane.component, Some(st)),
            PlaneSource::Face { plane: at, offset_mm, .. } => Ok(at.offset(*offset_mm)),
        }
    }

    /// The plane that the sketch of annotation plane `plane` is on, in the frame of the plane's component, which it is
    /// projected in: [`Self::annotation_plane_frame`], and of a plane on a face, that one as the component had it when
    /// the plane was put there. It stays so when the part is moved or turned afterwards.
    pub fn annotation_sketch_plane(
        &self,
        vals: &BTreeMap<String, crate::expr::Value>,
        st: &crate::ModelState,
        plane: &AnnotationPlane,
    ) -> Result<Plane> {
        let frame = self.annotation_plane_frame(vals, st, plane)?;
        let (PlaneSource::Face { .. }, Some(stood)) = (&plane.on, &plane.sketch.plane_placement) else { return Ok(frame) };
        crate::mat_inverse(stood)
            .and_then(|into| crate::map_plane(&into, &frame))
            .ok_or_else(|| DocError::Invalid(format!("where the part of annotation plane {} stood is not a placement", plane.name)))
    }

    /// Where component `component` stands in the design as `face`, on it or inside it, is placed: at the placement that
    /// the face's path goes through, else at its first.
    pub fn annotated_part_placement(&self, component: u64, face: &ModelFace) -> Result<crate::Mat> {
        if component == 0 {
            return Ok(crate::IDENTITY);
        }
        let path = if face.path.is_empty() { self.first_path(self.body_component(&face.body, face.origin_feature)) } else { face.path.clone() };
        let of_component = |id: &u64| self.occurrences.iter().any(|o| o.id == *id && o.component == component);
        let (stands, placements) = match path.iter().position(of_component).and_then(|end| path.get(..=end)) {
            Some(path) => (self.placement_frame(path)?, path.len()),
            None => (self.component_transform(component), self.first_path(component).len()),
        };
        // Placements that are each within the tolerance can go beyond it together: saved, it is made exact.
        crate::exact_placement(&stands)
            .filter(|_| crate::is_composed_placement(&stands, placements))
            .ok_or_else(|| DocError::Invalid(format!("component {component} has no valid placement")))
    }

    /// Where what `controls` names on `plane` stands with the model now, without where its leader ends
    /// ([`Document::resolve_annotations`]).
    pub fn model_controls_status(&self, model: &Model, plane: &AnnotationPlane, controls: &ModelControls) -> Status {
        match controls {
            ModelControls::Edge { edge, along } => self.annotated_edge(model, edge, *along).0,
            ModelControls::Face { face, .. } => self.annotated_face_status(model, face),
            ModelControls::Dimension { constraint } if plane.sketch.constraints.iter().any(|c| &c.id == constraint) => Status::Ok,
            ModelControls::Dimension { constraint } => Status::lost(format!("dimension `{constraint}` is gone")),
        }
    }

    /// Every frame and datum by its id: where what it controls stands with the model now, and where
    /// its leader ends on the model when it ends on it: an edge's middle (or `along` it), the point of
    /// a face nearest the picked one. A face not found keeps the picked point.
    pub fn resolve_annotations(&self, model: &Model) -> BTreeMap<u64, (Status, Option<LeaderEnd>)> {
        self.resolve_annotations_of(model, &self.annotations.planes)
    }

    /// [`Document::resolve_annotations`] for what is on `planes` only.
    pub fn resolve_annotations_of<'a>(
        &'a self,
        model: &Model,
        planes: impl IntoIterator<Item = &'a AnnotationPlane>,
    ) -> BTreeMap<u64, (Status, Option<LeaderEnd>)> {
        let all: Vec<(u64, &AnnotationPlane, &ModelControls)> = planes
            .into_iter()
            .flat_map(|plane| {
                let datums = plane.datums.iter().map(|d| (d.id, &d.controls));
                datums.chain(plane.frames.iter().map(|f| (f.id, &f.controls))).map(move |(id, controls)| (id, plane, controls))
            })
            .collect();
        // Together, so that the kernel is asked once a body.
        let faces: Vec<(&ModelFace, Vec3)> = all
            .iter()
            .filter_map(|(_, _, controls)| match controls {
                ModelControls::Face { face, at } => Some((face, *at)),
                _ => None,
            })
            .collect();
        let mut on_faces = self.points_on_faces(model, &faces).into_iter();
        let resolved = |(id, plane, controls): (u64, &AnnotationPlane, &ModelControls)| {
            let found = match controls {
                ModelControls::Edge { edge, along } => {
                    let (status, at) = self.annotated_edge(model, edge, *along);
                    (status, at.map(|at| LeaderEnd { at, normal: None, face: None }))
                }
                ModelControls::Face { face, at } => match on_faces.next().flatten() {
                    Some(end) => (Status::Ok, Some(end)),
                    None => (not_one_face(self, model, face), Some(LeaderEnd { at: *at, normal: None, face: None })),
                },
                ModelControls::Dimension { .. } => (self.model_controls_status(model, plane, controls), None),
            };
            (id, found)
        };
        all.into_iter().map(resolved).collect()
    }
}
