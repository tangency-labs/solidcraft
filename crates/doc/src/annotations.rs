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
//! - **Groups are targets saved once** ([`ModelGroup`], #36549, #36552): the holes, bosses or faces a
//!   tolerance controls by its axis ([`GroupOf::Axis`]) are a group's members, and every record on
//!   them names the group. The commands make groups of one whole round hole or boss. The whole form
//!   is read and kept, and what they can't change yet they name ([`Annotations::not_editable`]).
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
//! most [`MAX_PER_PLANE`] frames and as many datums on each; at most [`MAX_GROUPS`] groups of 1 to
//! [`MAX_MEMBERS`] members with 1 to [`MAX_MEMBER_FACES`] faces each, a member's id is unique in its
//! group, and a record on a group names one the design has.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::gdt::{self, Characteristic, DatumReference, Feature, Standard, Zone};
use solidcraft_sketch::Sketch;

use crate::drawing::dimension::{check_edge, check_face};
use crate::drawing::gdt::{Attention, axis_takes, check_letters, next_letter};
use crate::format::MAX_REAL;
use crate::model_ref::{ModelEdge, ModelFace, Reference, Status};
use crate::{DocError, Document, Model, PlaneRef, Result};

/// The most annotation planes a design may have.
pub const MAX_PLANES: usize = 1_000;
/// The most frames, and the most datums, one plane may hold.
pub const MAX_PER_PLANE: usize = 1_000;
/// The longest plane name, in bytes.
pub const MAX_NAME_BYTES: usize = 256;

/// The most groups a design may have.
pub const MAX_GROUPS: usize = 10_000;
/// The most members a group may have.
pub const MAX_MEMBERS: usize = 1_000;
/// The most faces a group's member may have.
pub const MAX_MEMBER_FACES: usize = 64;

/// A design's annotations (`Document::annotations`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotations {
    /// ISO or ASME for each component that has chosen one (0 = root), as a drawing has one
    /// (`Drawing::gdt_standard`). Unset: [`Annotations::standard_in_use`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub standards: BTreeMap<u64, Standard>,
    /// What tolerances, datum features and sizes are on when that is more than one face or edge, or
    /// an axis: saved once, and named by its id ([`ModelControls::Group`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<ModelGroup>,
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

/// The holes, bosses or faces records are on together. A single hole is a group with one member.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelGroup {
    pub id: u64,
    /// The component it belongs to (0 = the design's root).
    #[serde(default)]
    pub component: u64,
    pub members: Vec<GroupMember>,
    /// The diameter or width that belongs to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<GroupSize>,
}

/// One hole, boss or flat of a group: all its faces, by persistent name. A hole is named by its
/// wall, also when its rim was picked, since a later chamfer takes the rim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupMember {
    /// Unique in its group, and the same while members are added, removed or sorted.
    pub id: u64,
    pub faces: Vec<ModelFace>,
}

/// Size dimension `dimension` of annotation plane `plane`, as a group's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupSize {
    pub plane: u64,
    pub dimension: String,
}

/// What of a group's members a record is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupOf {
    /// Their faces.
    Surface,
    /// The axis of each: its derived feature of size.
    Axis,
}

/// How the tolerance zones of a frame on several members stand to each other, as the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneRelation {
    Separate,
    Combined,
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
    /// The faces or the axes of group `id`'s members ([`Annotations::groups`]): the leader ends at
    /// `at`, a point of one of them in the design's frame when it was picked.
    Group { id: u64, of: GroupOf, at: Vec3 },
}

impl ModelControls {
    /// The model reference it keeps itself, if it keeps one: a group's are its members' faces.
    pub fn reference(&self) -> Option<Reference<'_>> {
        match self {
            ModelControls::Face { face, .. } => Some(Reference::Face(face)),
            ModelControls::Edge { edge, .. } => Some(Reference::Edge(edge)),
            ModelControls::Dimension { .. } | ModelControls::Group { .. } => None,
        }
    }

    /// The group it is on, if it is on one.
    pub fn group(&self) -> Option<u64> {
        match self {
            ModelControls::Group { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// Whether it is the axis of a group's members.
    pub fn is_axis(&self) -> bool {
        matches!(self, ModelControls::Group { of: GroupOf::Axis, .. })
    }

    /// What its grammar treats it as: a surface, or the derived feature of size of a size dimension
    /// or an axis.
    pub fn feature(&self) -> Feature {
        match self {
            ModelControls::Dimension { .. } | ModelControls::Group { of: GroupOf::Axis, .. } => Feature::DerivedFeatureOfSize,
            ModelControls::Face { .. } | ModelControls::Edge { .. } | ModelControls::Group { of: GroupOf::Surface, .. } => Feature::Surface,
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
    /// How the zones on a group's members stand to each other; none where nobody chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zones: Option<ZoneRelation>,
    /// The frame above this one, for the rows of a composite tolerance. Rows without one are
    /// independent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_of: Option<u64>,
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
            datums: self.datums.clone(),
        }
    }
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

/// Every face of `b` an annotation's face `name` finds, the pieces of a split one with it, and
/// whether that is one face by exact history.
pub fn annotated_faces(b: &crate::ModelBody, name: &str) -> (Vec<usize>, bool) {
    crate::drawing::dimension::faces_named(b, name)
}

/// The single face found for an annotation and whether its name follows exact history.
/// A lone survivor of a split can match the stem of a different, removed piece.
pub fn annotated_face_match(b: &crate::ModelBody, name: &str) -> Option<(usize, bool)> {
    let (faces, exact) = annotated_faces(b, name);
    match faces.as_slice() {
        [face] => Some((*face, exact)),
        _ => None,
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn sketch_is_empty(sketch: &Sketch) -> bool {
    *sketch == Sketch::new()
}

impl Annotations {
    pub fn is_empty(&self) -> bool {
        self.standards.is_empty() && self.planes.is_empty() && self.groups.is_empty()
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

    /// Every id the annotations use: planes, frames, datums and groups.
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        let on_planes =
            self.planes.iter().flat_map(|p| std::iter::once(p.id).chain(p.frames.iter().map(|f| f.id)).chain(p.datums.iter().map(|d| d.id)));
        on_planes.chain(self.groups.iter().map(|g| g.id))
    }

    pub fn group(&self, id: u64) -> Option<&ModelGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// The group that has only the hole, boss or face `faces` in component `component`, in whatever
    /// order it holds them.
    pub fn group_of(&self, component: u64, faces: &[ModelFace]) -> Option<&ModelGroup> {
        self.groups.iter().filter(|g| g.component == component).find(|g| match g.members.as_slice() {
            [only] => only.faces.len() == faces.len() && faces.iter().all(|f| only.faces.contains(f)),
            _ => false,
        })
    }

    /// The axis of the one hole or boss whose wall is `faces`, in component `component`, its leader
    /// ending at `at`: that of the group which has it, or of a new one with id `id`.
    pub fn axis_of(&mut self, (component, id): (u64, u64), faces: Vec<ModelFace>, at: Vec3) -> ModelControls {
        let group = self.group_of(component, &faces).map(|g| g.id).unwrap_or_else(|| {
            self.groups.push(ModelGroup { id, component, members: vec![GroupMember { id: 1, faces }], size: None });
            id
        });
        ModelControls::Group { id: group, of: GroupOf::Axis, at }
    }

    /// The groups a frame or a datum feature is on.
    fn groups_used(&self) -> BTreeSet<u64> {
        let on = |p: &AnnotationPlane| {
            let frames = p.frames.iter().filter_map(|f| f.controls.group());
            frames.chain(p.datums.iter().filter_map(|d| d.controls.group())).collect::<Vec<_>>()
        };
        self.planes.iter().flat_map(on).collect()
    }

    /// Takes away the groups whose last frame or datum feature went since `before`: a group goes
    /// with the last record on it. One that had none before stays, as a file brought it.
    pub fn release_groups(&mut self, before: &Annotations) {
        if self.groups.is_empty() {
            return;
        }
        let used = self.groups_used();
        let was = before.groups_used();
        self.groups.retain(|g| used.contains(&g.id) || !was.contains(&g.id));
    }

    /// Why the commands can't change what `frame` controls or its type yet, if they can't: it is on
    /// more than one hole or boss, or carries a relationship between zones or frames. Everything else
    /// about it can change, and it can be deleted.
    pub fn not_editable(&self, frame: &ModelFrame) -> Option<String> {
        if let Some(why) = self.group_not_editable(&frame.controls) {
            return Some(why);
        }
        if frame.zones.is_some() {
            return Some("how the tolerance zones of its members stand to each other can't be changed yet".into());
        }
        if frame.composite_of.is_some() || self.planes.iter().any(|p| p.frames.iter().any(|f| f.composite_of == Some(frame.id))) {
            return Some("it is a row of a composite tolerance, which can't be changed yet".into());
        }
        None
    }

    /// Why the commands can't change a record on `controls` yet, if its group has more than one member.
    pub fn group_not_editable(&self, controls: &ModelControls) -> Option<String> {
        let members = self.group(controls.group()?)?.members.len();
        (members > 1).then(|| format!("it is on a group of {members} holes, bosses or faces, and a group of several can't be changed yet"))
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
    /// and datums repeating a letter in their component. The same findings a drawing's GD&T gives. A
    /// row of a composite tolerance whose frame above is gone is one its form refuses too.
    pub fn findings(&self, units: &str) -> Vec<Attention> {
        let mut out = Vec::new();
        let mut seen: BTreeSet<(u64, &str)> = BTreeSet::new();
        for plane in &self.planes {
            let standard = self.standard_in_use(plane.component, units);
            for frame in &plane.frames {
                if let Err(why) = frame.frame(standard).validate() {
                    out.push(Attention::InvalidFrame { frame: frame.id, why: why.0.into() });
                }
                if let Some(above) = frame.composite_of.filter(|id| *id == frame.id || self.frame(*id).is_none()) {
                    out.push(Attention::InvalidFrame { frame: frame.id, why: format!("frame {above}, which it is a row of, is gone") });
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
        require(self.groups.len() <= MAX_GROUPS, || format!("a design has at most {MAX_GROUPS} annotation groups"))?;
        for group in &self.groups {
            require(group.id != 0 && ids.insert(group.id), || format!("annotation group {} repeats an id", group.id))?;
            check_group(group)?;
        }
        let groups = ids.clone();
        for plane in &self.planes {
            require(plane.id != 0 && ids.insert(plane.id), || format!("annotation plane {} repeats an id", plane.id))?;
            check_name(&plane.name)?;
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
                check_controls(&groups, plane, &frame.controls)?;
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
                check_controls(&groups, plane, &datum.controls)?;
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

/// A group's own rules: its members have ids of their own and faces, within the limits.
fn check_group(group: &ModelGroup) -> Result<()> {
    let id = group.id;
    require((1..=MAX_MEMBERS).contains(&group.members.len()), || format!("annotation group {id} has 1 to {MAX_MEMBERS} members"))?;
    let mut members = BTreeSet::new();
    for member in &group.members {
        require(member.id != 0 && members.insert(member.id), || format!("member {} of annotation group {id} repeats an id", member.id))?;
        require((1..=MAX_MEMBER_FACES).contains(&member.faces.len()), || {
            format!("member {} of annotation group {id} has 1 to {MAX_MEMBER_FACES} faces", member.id)
        })?;
        member.faces.iter().try_for_each(check_face)?;
    }
    if let Some(size) = &group.size {
        require(size.plane != 0 && (1..=MAX_NAME_BYTES).contains(&size.dimension.len()), || {
            format!("the size of annotation group {id} names no dimension of a plane")
        })?;
    }
    Ok(())
}

/// What `controls` names keeps a reference's rules, a dimension it controls is a size dimension on
/// the same plane, and a group it is on is one of `groups`.
fn check_controls(groups: &BTreeSet<u64>, plane: &AnnotationPlane, controls: &ModelControls) -> Result<()> {
    match controls {
        ModelControls::Face { face, at } => {
            check_face(face)?;
            check_point(*at)
        }
        ModelControls::Edge { edge, along } => {
            check_edge(edge)?;
            require(along.is_none_or(|t| (0.0..=1.0).contains(&t)), || "where its leader ends along its edge is a part of it from 0 to 1".into())
        }
        ModelControls::Group { id, at, .. } => {
            require(groups.contains(id), || format!("it is on annotation group {id}, which the design doesn't have"))?;
            check_point(*at)
        }
        ModelControls::Dimension { constraint } => require(is_size_dimension(&plane.sketch, constraint), || {
            format!("it controls dimension `{constraint}`, which isn't a size dimension on its plane")
        }),
    }
}

impl Document {
    /// Where annotation plane `plane` stands with the model now: a face it lies on that is no
    /// longer found as one face, or a plane that no longer resolves, is lost (the plane stays where
    /// it was last found, with its annotations).
    pub fn annotation_plane_status(&self, model: &Model, plane: &AnnotationPlane) -> Status {
        // A plane whose component was deleted is kept for recovery, and reads lost.
        if plane.component != 0 && !self.components.iter().any(|c| c.id == plane.component) {
            return Status::lost(format!("component {} is gone", plane.component));
        }
        match &plane.on {
            PlaneSource::Face { face, .. } => {
                if self.finds_one(model, Reference::Face(face)) {
                    Status::Ok
                } else {
                    Status::lost(format!("face `{}` is not found as one face", face.name))
                }
            }
            PlaneSource::Plane { plane: at } => {
                let st = model.state();
                match self.resolve_plane_in(&self.evaluation_values(), at, 0, plane.component, Some(&st)) {
                    Ok(_) => Status::Ok,
                    Err(e) => Status::lost(e.to_string()),
                }
            }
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

    /// Where what `controls` names on `plane` stands with the model now, and the model point its
    /// leader ends on when it ends on one: an edge's middle (or `along` it), a face's or a group's
    /// picked point. A group is one of `annotations`: the design's, or those a command tries.
    pub fn resolve_model_controls(
        &self,
        model: &Model,
        annotations: &Annotations,
        plane: &AnnotationPlane,
        controls: &ModelControls,
    ) -> (Status, Option<Vec3>) {
        match controls {
            ModelControls::Edge { edge, along } => self.edge_along(model, edge, *along),
            ModelControls::Face { face, at } => {
                if self.finds_one(model, Reference::Face(face)) {
                    (Status::Ok, Some(*at))
                } else {
                    (Status::lost(format!("face `{}` is not found as one face", face.name)), Some(*at))
                }
            }
            ModelControls::Group { id, of, at } => {
                let status = annotations.group(*id).map_or_else(
                    || Status::lost(format!("annotation group {id} is gone")),
                    |group| group_status(&self.group_members(model, group, *of)),
                );
                (status, Some(*at))
            }
            ModelControls::Dimension { constraint } => {
                if plane.sketch.constraints.iter().any(|c| &c.id == constraint) {
                    (Status::Ok, None)
                } else {
                    (Status::lost(format!("dimension `{constraint}` is gone")), None)
                }
            }
        }
    }
}

/// Where a group stands, from where each of its members does: with several, how many are found, and
/// why the first other one isn't.
pub fn group_status(members: &[Status]) -> Status {
    let ok = |s: &Status| matches!(s, Status::Ok);
    let found = members.iter().filter(|s| ok(s)).count();
    match (members, members.iter().find(|s| !ok(s))) {
        (_, None) => Status::Ok,
        ([only], _) => only.clone(),
        (_, Some(first)) => {
            let count = |why: &str| format!("{found} of {} found: {why}", members.len());
            match first {
                Status::Lost(why, _) => Status::lost(count(why)),
                Status::Failed(why) => Status::Failed(count(why)),
                Status::Unmeasurable(why) => Status::Unmeasurable(count(why)),
                other => other.clone(),
            }
        }
    }
}

impl Document {
    /// `controls`, a picked face or edge or a group's faces, as a frame of `characteristic` takes it: for
    /// position and concentricity ([`axis_takes`]) the wall or a rim of one whole round hole or boss
    /// stands for its axis, and for any other type an axis is its wall again. Anything else stays as it is.
    /// The hole or boss is the group of `annotations` that has it, or a new one there with id `id`, in
    /// component `component`.
    pub fn controls_for(
        &self,
        model: &Model,
        annotations: &mut Annotations,
        (component, id): (u64, u64),
        controls: ModelControls,
        characteristic: Characteristic,
    ) -> ModelControls {
        let member = |annotations: &Annotations, id: u64| match annotations.group(id).map(|g| g.members.as_slice()) {
            Some([only]) => Some(only.faces.clone()),
            _ => None,
        };
        match &controls {
            ModelControls::Group { id, of: GroupOf::Axis, at } if !axis_takes(characteristic) => match member(annotations, *id).as_deref() {
                // A wall cut into several faces since it was picked is one name for all of them: the group holds it whole.
                Some([face]) if self.finds_one(model, Reference::Face(face)) => ModelControls::Face { face: face.clone(), at: *at },
                Some(_) => ModelControls::Group { id: *id, of: GroupOf::Surface, at: *at },
                None => controls,
            },
            ModelControls::Group { id, of: GroupOf::Surface, at } if axis_takes(characteristic) => {
                let whole = member(annotations, *id).is_some_and(|faces| self.whole_round_wall(model, &faces).is_ok());
                if whole { ModelControls::Group { id: *id, of: GroupOf::Axis, at: *at } } else { controls }
            }
            ModelControls::Face { .. } | ModelControls::Edge { .. } if axis_takes(characteristic) => {
                let Some(Ok(faces)) = controls.reference().map(|r| self.round_wall(model, r)) else { return controls };
                let at = match &controls {
                    ModelControls::Face { at, .. } => Some(*at),
                    ModelControls::Edge { edge, along } => self.edge_along(model, edge, *along).1,
                    _ => None,
                };
                let Some(at) = at else { return controls };
                let known = annotations.group_of(component, &faces).or_else(|| self.group_on_wall(model, annotations, component, &faces));
                match known.map(|g| g.id) {
                    Some(id) => ModelControls::Group { id, of: GroupOf::Axis, at },
                    None => annotations.axis_of((component, id), faces, at),
                }
            }
            _ => controls,
        }
    }
}
