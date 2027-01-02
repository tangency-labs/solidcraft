use cad_values::{Plane, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Continuity;
pub use solidcraft_kernel::SharedRecords;
use solidcraft_sketch::Sketch;

use crate::construct::{AxisDef, GeoRef, PointDef};
use crate::expr::{self, Expr, Kind};
use crate::ids::ObjectId;
use crate::names::{BodyName, FeatureId, SketchId, copy_name};
use crate::points::{Dir, FacePick, Position};
use crate::step_material::MaterialSource;
use crate::{DocError, Result};

pub const MAX_FEATURES: usize = 10_000;
pub const MAX_PARAMS: usize = 100_000;
/// Limit the quadratic number of pair checks in a finger-joint feature.
pub const MAX_FINGER_JOINT_BODIES: usize = 32;
/// Maximum number of planes in one body trim.
pub const MAX_PLANE_TRIM_PLANES: usize = 16;
/// Largest feature id a replayed feature may keep (`Document::insert_feature`): exact in JSON
/// numbers, and far from overflowing the next id.
pub const MAX_FEATURE_ID: u64 = 1 << 52;

/// How far (rad) a Plane at Angle may turn from the angle typed before it warns: a point 1 m
/// (1000 mm) from the axis then moves less than the same-point tolerance `LINEAR_TOL` (1e-6 mm).
pub const AT_ANGLE_TURN_TOL: f64 = solidcraft_geom::LINEAR_TOL / 1000.0;

/// The largest angle (rad) whose stored value stays within [`AT_ANGLE_TURN_TOL`] of the angle
/// typed: three roundings of at most half of `f64::EPSILON` each give an error of at most
/// `1.5 * f64::EPSILON * |angle|` ([`Document::at_angle_precision_note`]). About 3.0e6 rad
/// (1.72e8 deg, some 478 000 turns).
pub const AT_ANGLE_EXACT_LIMIT: f64 = AT_ANGLE_TURN_TOL / (1.5 * f64::EPSILON);

/// A named parameter. User parameters are created by the user; model parameters (`d1`, `d2`…)
/// are created by dimensions and features.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub expr: String,
    /// A unit (`mm`, `deg`, `kg`, `mm³`…) or empty (unit-less).
    pub unit: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// Created by a dimension or feature (not by the user).
    #[serde(default)]
    pub model: bool,
}

impl Param {
    pub fn kind(&self) -> Kind {
        Kind::from_unit(&self.unit)
    }
}

/// How points of the target body are projected onto the base surface in `surface.morph`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MorphProjection {
    /// Closest-point (normal) projection onto the base surface.
    #[default]
    Normal,
    /// Parallel projection along a fixed direction vector, in the feature's frame: it turns with
    /// the feature when the feature moves into another frame.
    Direction { dir: Dir },
}

/// How offsets from the base surface are carried onto the target surface in `surface.morph`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MorphMapMode {
    /// Preserve signed normal distance along the target surface's unit normal.
    #[default]
    NormalToNormal,
    /// Preserve the 3D offset vector directly (`P + (S_target - S_base)`).
    Translate,
}

/// How one end of a wall follows the open sketch path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum RibEndMode {
    /// Keep the wall's Extend ends setting.
    #[default]
    Auto,
    /// Stop at the sketch endpoint.
    Sketch,
    /// Positive distances trim along the path. Negative ones extend along the tangent.
    Distance,
    /// Run to the nearest support along the tangent, less any clearance.
    Support,
}

impl RibEndMode {
    fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

/// Where a drafted wall has the thickness it is given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum RibThicknessAt {
    /// Where it is drawn.
    #[default]
    Sketch,
    /// On the flat face of the part it stands on.
    Support,
}

impl RibThicknessAt {
    fn is_sketch(&self) -> bool {
        *self == Self::Sketch
    }
}

/// An ordered set of planes and the piece to retain in a body trim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct PlaneTrim {
    pub planes: Vec<PlaneRef>,
    /// Absent while previewing every piece.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_piece: Option<PlaneTrimPiece>,
}

/// Where the two places a thickness is built between go, for a message ([`crate::SizePlaces`]).
pub const VARYING_THICKNESS_PLACES: &str = "between which the thickness changes";

/// A piece of a body trim, independent of the order in which the preview lists the pieces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct PlaneTrimPiece {
    /// True for the positive side of a plane, in tool order.
    pub sides: Vec<bool>,
    /// A position in the target body's frame that identifies a connected piece when more than one
    /// piece has the same sides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Position>,
}

/// Which of the up to four planes that touch two cylinders a [`PlaneRef::Tangent`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TangentSides {
    /// It runs between the cylinders, not with both on one side of it.
    pub between: bool,
    /// It touches the first cylinder on the left of the way to the second, seen along the first
    /// one's axis.
    pub left: bool,
}

/// Where a sketch lies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlaneRef {
    /// `XY`, `XZ` or `YZ`.
    Origin { name: String },
    /// An explicit plane (e.g. picked from a planar face).
    Custom { plane: Plane },
    /// An origin datum of an exact placement (its XY, XZ or YZ), found again on each evaluation
    /// so it follows the component the way a named plane does.
    Datum { datum: crate::construct::DatumRef },
    /// An explicit plane whose origin is given as length expressions
    /// (`{origin: ["half", 0, 0], normal: [1, 0, 0]}`), so it follows parameter changes.
    Placed {
        #[serde(with = "point_expr")]
        origin: PointExpr,
        x_dir: Vec3,
        y_dir: Vec3,
    },
    /// Another plane offset along its normal by an expression.
    Offset { base: Box<PlaneRef>, distance: Expr },
    /// Another plane moved along its normal until it goes through a point (a vertex, sketch
    /// point or construction point), so it follows the point.
    ThroughPoint { base: Box<PlaneRef>, point: Box<GeoRef> },
    /// Local origin, alignment and placement relative to a support, applied after its offset and flip.
    Attached { base: Box<PlaneRef>, attachment: Box<crate::construct::PlaneAttachment> },
    /// Another plane rotated about a line (in world coordinates) by an angle expression. With
    /// `line`, an edge or round face of the model ([`crate::construct::model_axis`]), the line is
    /// found there on each evaluation and `axis_origin`/`axis_dir` are where it was when picked.
    /// `line` can also be a construction axis ([`crate::construct::GeoRef::Axis`], by name),
    /// found on each evaluation the same way; without `line`, `axis_origin`/`axis_dir` are the
    /// fixed axis (how designs saved before a construction axis was followed hold one), and
    /// `axis_origin` may hold length expressions the axis follows as the parameters change.
    /// With `direction_only`, only the axis direction is used: it is projected onto the base
    /// (nothing of that projection is kept as geometry) and the plane turns about the line
    /// through `pivot`, or through the base origin when `pivot` is absent. With `through_axis`, the
    /// base is first brought onto the axis (moved along its normal, and tilted when the axis is
    /// not parallel to it) so the plane goes through the whole axis, at `angle` from where it
    /// came onto it (#6180).
    AtAngle {
        base: Box<PlaneRef>,
        #[serde(with = "point_expr")]
        axis_origin: PointExpr,
        axis_dir: Vec3,
        angle: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<Box<GeoRef>>,
        /// Use only the axis direction (projected onto the base), not the axis as a full line.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        direction_only: bool,
        /// Pivot for `direction_only`; absent means the base plane's origin.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pivot: Option<Box<GeoRef>>,
        /// Go through the axis even when it is off the base; absent in older designs, which keep
        /// turning the base about the line where it is.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        through_axis: bool,
        /// No plane was picked. `base` is the authoring XY frame, not a fixed choice of
        /// reference: use its XZ instead whenever the current axis is square to XY.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        auto_base: bool,
        /// `line` is a sketch line, and the plane turns about it the way it is drawn (`true`) or the
        /// other way (`false`): whichever it was made with, so the plane keeps its tilt as the line
        /// turns (#38476). Absent in older designs, where the way is read from the line's direction
        /// on each evaluation ([`crate::construct::canonical_dir`]) and changes as it passes 135°.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        along_line: Option<bool>,
    },
    /// A construction plane feature (by id).
    Construction {
        feature: FeatureId,
        /// Source component to sketch component when a foreign plane was chosen. The plane's
        /// geometry stays live, while later assembly motion leaves the sketch inside its part.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placement: Option<crate::Mat>,
    },
    /// `base` seen from its other side: the normal reversed by a half turn about the base's
    /// own x axis (y reversed), or about its y axis (x reversed) when `about_y`. A sketch
    /// started from behind a plane faces the viewer this way.
    Flipped {
        base: Box<PlaneRef>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        about_y: bool,
    },
    /// Halfway between two planes (or planar faces); bisecting them when they meet at an angle.
    Midplane {
        a: Box<GeoRef>,
        b: Box<GeoRef>,
        /// The design was saved before the midplane took a world plane's frame (#18260): the
        /// frame it was saved with (the first plane's own origin and axes) is kept, so the
        /// sketch stays where it was saved.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        old_frame: bool,
        /// Of the two planes that halve the angles between planes that meet, the one that halves
        /// the larger angle, square to the usual one (#36621).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        other_bisector: bool,
    },
    /// Through two straight edges (lines) that lie in one plane.
    TwoEdges { a: Box<GeoRef>, b: Box<GeoRef> },
    /// Through a line (axis) and a point not on that line.
    AxisPoint { axis: Box<GeoRef>, point: Box<GeoRef> },
    /// Through three points.
    ThreePoints { a: Box<GeoRef>, b: Box<GeoRef>, c: Box<GeoRef> },
    /// Nearest three or more points (least squares), points of a scan among them (#32190).
    BestFit { points: Vec<GeoRef> },
    /// Tangent to a face (cylinder, cone, sphere, torus) where the point `at` lies over it. With
    /// a `reference` (a plane or planar face), it touches where the face turns towards the
    /// reference instead, turned by `angle` about the face's axis, on the side of `at` (#8822).
    /// With a `point` (a construction point, sketch point or vertex, found again on each
    /// evaluation), it touches where that point is, on the face or a face joined smoothly to it,
    /// so it follows the point round a smooth side (#26900).
    Tangent {
        face: Box<GeoRef>,
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<Box<GeoRef>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        point: Option<Box<GeoRef>>,
        /// With a second cylinder as the `reference`: which of the planes that touch both it is
        /// (#12563). None: the one nearest the two picks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sides: Option<TangentSides>,
    },
    /// Square to an edge or sketch curve, a fraction `t` (expression, 0…1) of the way along it.
    /// With `chain`, an edge brings the edges that continue it tangentially and `t` runs along
    /// all of them (#26900). `distance` (a length, either sign) goes on from there along the path
    /// (#14695).
    AlongPath {
        path: Box<GeoRef>,
        t: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        distance: Option<Expr>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        chain: bool,
        /// The plane lies along the path instead of across it: it holds the path's tangent and
        /// stands square to the path's own plane (#26900), facing out of the way the path turns.
        /// On a body's edge beside an upright wall it touches the wall and faces out of the
        /// material, as the wall does.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        lie_along: bool,
    },
    /// Through a straight edge (or line, axis) and square to a plane (or planar face).
    Perpendicular { plane: Box<GeoRef>, line: Box<GeoRef> },
    /// Through a picked point, square to a straight edge (or line, axis): with the point on the
    /// line, Plane Along Path at that position; with it off the line, the plane keeps the line's
    /// direction and passes through the point. `distance` (a length, either sign) moves it from
    /// the point along the line (#14695).
    SquareToLine {
        line: Box<GeoRef>,
        point: Box<GeoRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        distance: Option<Expr>,
    },
    /// A planar body face. Certified attachments resolve only their exact source and report
    /// an error when it is lost; `plane` then supplies a repair guide. Legacy references without
    /// an anchor try the persistent `name`, then the nearest parallel face at `at`, and retain
    /// the picked `plane` as their historical fallback.
    Face {
        plane: Plane,
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Exact attachment identity for newly certified faces; absent on legacy designs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor: Option<Box<crate::FaceAnchor>>,
        /// The plane's origin is the middle of the face (its area centroid) as the face is now,
        /// found again on each evaluation, instead of where `plane` was captured. Offset Plane
        /// from a face sets it; absent in older designs and on sketches, which keep their origin.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        centred: bool,
    },
    /// The plane sketch `sketch` lies on, found again on each evaluation, with its axes and its
    /// origin at the middle of the sketch's geometry: the centre of the box round its curves in
    /// its own axes, or the sketch's own origin when it has none. Offset Plane from a sketch.
    Sketch { sketch: crate::SketchId },
}

/// Complete source curves of an outer boundary and each of its holes. Unlike a
/// span multiset, this identity is independent of adaptive spline subdivision.
///
/// A loop is a set of curves: `outer` is kept sorted, and `holes` sorted by their own ids, as
/// the sketch's profiles produce them. Any start and either direction of the same loop is
/// accepted and made canonical on load, so a design written by hand or by another writer still
/// opens (#6499).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WholeProfileBoundary {
    pub outer: Vec<String>,
    pub holes: Vec<Vec<String>>,
}

impl<'de> Deserialize<'de> for WholeProfileBoundary {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        /// The written form, before the loop order is dropped.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Written {
            outer: Vec<String>,
            holes: Vec<Vec<String>>,
        }
        let Written { mut outer, mut holes } = Written::deserialize(deserializer)?;
        outer.sort();
        for hole in &mut holes {
            hole.sort();
        }
        holes.sort();
        Ok(Self { outer, holes })
    }
}

/// Which closed profiles of a sketch a feature uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProfileSel {
    /// Every profile.
    All,
    /// What a solid feature takes when `profiles` is left out and the sketch has a loop inside
    /// another or a gap that crossing loops close off (`profile_refs::default_profile_selection`):
    /// every drawn profile, a loop inside another its hole, projected references neither adding
    /// to it nor cutting it (as for `All`). Worked out again from the sketch on
    /// every evaluation, so it follows an outline drawn again with new curves (#33362). Saved as
    /// `{"type": "drawn_material"}`; older designs saved the curves of the profiles it took.
    /// A gap is told apart from material by even-odd containment in each drawn loop, so what a
    /// self-crossing loop covers twice stays out, as 0.69.0 built it.
    DrawnMaterial,
    /// [`Self::DrawnMaterial`] that keeps what a self-crossing loop covers twice (nonzero
    /// winding, #31336): what a feature made or picked now saves. Saved as
    /// `{"type": "drawn_material_filled"}`.
    DrawnMaterialFilled,
    /// Profiles by index in the solved sketch's profile list.
    Indices { indices: Vec<usize> },
    /// Profiles whose outer loop is made of exactly these curves, or pieces of them where other
    /// curves cut them (order and repeats don't matter; see `sketch::profile_by_curves`). Found
    /// again on every evaluation, so stable across parameter changes; no match or several is
    /// an error, never another profile.
    Curves {
        loops: Vec<Vec<String>>,
        /// For each loop, the side of each of its curves the profile lay on when it was picked
        /// (inside or outside a circle, left or right of a line), or empty when that was not
        /// saved (older designs, loops with free curves). Used only when the curves come to bound
        /// several profiles after a change (#23291): the one that lies the same way is taken.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sides: Vec<Vec<SidedCurve>>,
        /// For each loop, the curves of each hole the picked profile had; left out when no loop had
        /// one, and in older designs. A hint, used only with one entry per loop and when other curves
        /// cut the outline: the pieces inside a hole stay out, while its curves are all drawn (#40937).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        holes: Vec<Vec<Vec<String>>>,
        /// The curves of each closed outline beside the picked profiles, one list for all loops; left
        /// out when there was none, and in older designs. A hint like `holes`: when other curves cut
        /// a loop, the pieces inside such an outline stay out, while its curves are all drawn (#41528).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        beside: Vec<Vec<String>>,
    },
    /// Complete current boundaries of topology-aware analytic offset associations.
    /// The local association identity survives retirement and resurrection of arc roles.
    OffsetBoundaries { associations: Vec<String> },
    /// Exact whole source coverage, including holes; partial source curves do not match.
    WholeBoundaries { profiles: Vec<WholeProfileBoundary> },
    /// The profile containing each sketch point.
    Points { points: Vec<Vec2> },
    /// Every letter of these sketch texts (their links), counters left open: found again from the
    /// text on every evaluation, so the pick follows new words (#727). A letter that other curves
    /// of the sketch cut into is an error, never a guess.
    TextRegions { links: Vec<String> },
    /// Profiles that the curves around them can't tell apart (twins, such as the halves of a lens
    /// a line cuts), each saved as the curves of its outer loop with the side of each it lies on
    /// (#22548). Found again on every evaluation; after a change of the regions, the profile that
    /// shares the most of those curves on the same sides and lies against none of them. A tie is
    /// an error, never a guess.
    SidedCurves { loops: Vec<Vec<SidedCurve>> },
    /// Every profile inside the faces these face projections (links of the sketch) outline: the
    /// whole face a face extrude was made from. Found again from the face on every evaluation,
    /// whatever curves its outline is drawn with after a change gave the face more or fewer
    /// edges. An outline that bounds no profile is an error, never a guess.
    LinkedFaces { links: Vec<String> },
    /// A list that mixes forms (an index, a point, a curve pick), each entry kept as its own form
    /// is kept alone in a list and found again that way on every evaluation, so a point still
    /// finds its region and a curve pick its curves after a parameter change. An entry is a
    /// selection of one profile and never a mixed list itself; the profiles come in entry order.
    Mixed { picks: Vec<ProfileSel> },
}

/// A planar 3D loop of a sketch by the curves of its outer boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Loop3d {
    /// The sketch and the index in `profiles_3d` these curves were saved for. A release that does
    /// not know the curves keeps them unread when it gives the patch another loop, or a loop of
    /// another sketch: they don't hold for that one.
    pub sketch: SketchId,
    pub index: usize,
    /// The boundary's curve ids, each once, sorted.
    pub curves: Vec<String>,
    /// Which one it is among the sketch's loops bounded by exactly these curves, in their order (a
    /// single curve that crosses itself bounds several).
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub nth: usize,
    /// Another loop of the sketch was bounded by these curves too, by some of them alone, or by all
    /// of them and more, when they were saved: having them all, or only them, does not make a loop
    /// this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    /// The highest number a curve of the sketch had when these were saved, by the letters before
    /// it (`w` → 4 for `w1` to `w4`): a curve numbered higher was drawn after.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub last: std::collections::BTreeMap<String, u64>,
}

impl Loop3d {
    /// Whether these curves were saved for the loop at `index` of `sketch`.
    pub fn names(&self, sketch: u64, index: usize) -> bool {
        self.sketch.0 == sketch && self.index == index
    }

    /// Whether the curve `id` was drawn after these were saved. `false` where its id can't tell.
    pub fn is_newer(&self, id: &str) -> bool {
        numbered_id(id).is_some_and(|(letters, n)| self.last.get(letters).is_none_or(|last| n > *last))
    }
}

/// A curve id the sketch numbered itself, as its letters and its number (`w12` → `w`, 12).
pub(crate) fn numbered_id(id: &str) -> Option<(&str, u64)> {
    let letters = id.trim_end_matches(|c: char| c.is_ascii_digit());
    let n = id.strip_prefix(letters)?.parse().ok()?;
    (!letters.is_empty() && letters.chars().all(|c| c.is_ascii_alphabetic())).then_some((letters, n))
}

impl ProfileSel {
    /// How many profiles this names one by one, a curve loop or a boundary each; `None` for a rule
    /// over the whole sketch, and for picks by index or point, whose list changes with the sketch.
    pub(crate) fn pick_count(&self) -> Option<usize> {
        match self {
            Self::Curves { loops, .. } => Some(loops.len()),
            Self::SidedCurves { loops } => Some(loops.len()),
            Self::WholeBoundaries { profiles } => Some(profiles.len()),
            Self::Mixed { picks } => Some(picks.len()),
            _ => None,
        }
    }

    /// Whether this names the profiles `first` names, in the same places, and perhaps more after them.
    pub(crate) fn starts_with(&self, first: &Self) -> bool {
        match (self, first) {
            (Self::Curves { loops, .. }, Self::Curves { loops: first, .. }) => loops.starts_with(first),
            (Self::SidedCurves { loops }, Self::SidedCurves { loops: first }) => loops.starts_with(first),
            (Self::WholeBoundaries { profiles }, Self::WholeBoundaries { profiles: first }) => profiles.starts_with(first),
            (Self::Mixed { picks }, Self::Mixed { picks: first }) => picks.starts_with(first),
            _ => self == first,
        }
    }

    /// Whether this is the default pick, with or without its twice-covered regions.
    pub fn is_drawn_material(&self) -> bool {
        matches!(self, Self::DrawnMaterial | Self::DrawnMaterialFilled)
    }
}

/// The side of a sketch curve a region lies on: inside or outside a circle or arc (toward its
/// centre or away from it), left or right of a line seen from its start to its end, or both
/// sides, where the region's outline runs along the curve on one side and on the other (a ring
/// a line cuts open).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurveSide {
    Inside,
    Outside,
    Left,
    Right,
    Both,
}

/// A curve of a profile's outer loop and the side of it the profile lies on.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SidedCurve {
    pub curve: String,
    pub side: CurveSide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    #[default]
    NewBody,
    Join,
    Cut,
    Intersect,
}

impl Operation {
    /// Whether `s` spells New Component: a New Body that goes into a component of its own, which
    /// `solid.extrude` makes. [`Self::parse`] reads it as New Body.
    pub fn names_new_component(s: &str) -> bool {
        Self::spelling(s) == "newcomponent"
    }

    fn spelling(s: &str) -> String {
        s.to_ascii_lowercase().replace([' ', '_', '-'], "")
    }

    pub fn parse(s: &str) -> Option<Operation> {
        Some(match Self::spelling(s).as_str() {
            "new" | "newbody" | "newcomponent" => Operation::NewBody,
            "join" | "union" | "add" => Operation::Join,
            "cut" | "subtract" | "difference" => Operation::Cut,
            "intersect" | "intersection" => Operation::Intersect,
            _ => return None,
        })
    }
}

/// What a join makes of pieces that share no face: they share no volume and no area, so nothing
/// fuses them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Touching {
    /// A piece that touches another only along an edge or at a point cannot be one solid with it
    /// and becomes a body of its own; pieces that touch nothing stay one body of several pieces.
    #[default]
    Separate,
    /// Every piece stays in one body, also those that touch along an edge or at a point.
    OneBody,
}

/// What a grown or shrunk body's convex edges become (Combine's cut offset).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffsetEdges {
    /// The moved faces are extended until they meet: the edges stay sharp.
    #[default]
    Sharp,
    /// Each convex edge is rounded with the offset as its radius, so every point of the grown
    /// body's surface is the offset from the body's.
    Round,
}

impl OffsetEdges {
    /// `sharp`, or `round` (also `rounded`), in any case and with spaces round it; `None` for
    /// anything else.
    pub fn parse(s: &str) -> Option<OffsetEdges> {
        Some(match s.to_ascii_lowercase().trim() {
            "sharp" => OffsetEdges::Sharp,
            "round" | "rounded" => OffsetEdges::Round,
            _ => return None,
        })
    }

    /// Whether the edges stay sharp, the default, which a design leaves out when it saves.
    pub fn is_sharp(&self) -> bool {
        *self == OffsetEdges::Sharp
    }
}

impl Touching {
    pub fn parse(s: &str) -> Option<Touching> {
        Some(match s.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "separate" => Touching::Separate,
            "one_body" => Touching::OneBody,
            _ => return None,
        })
    }

    fn is_separate(&self) -> bool {
        *self == Touching::Separate
    }
}

/// How Convert Mesh finds a mesh's faces (`mesh.convert`'s `method`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshConvertMethod {
    /// Certified planes and cylinders where the kernel can prove them, else the mesh's facets.
    #[default]
    Standard,
    /// The mesh painted into face groups, each fitted a plane, cylinder, cone, sphere or torus,
    /// and the solid rebuilt on those surfaces (crates/feature-mesh-fit/src/untessellator). Faces no primitive holds
    /// stay planar facets.
    Reconstruct,
}

impl MeshConvertMethod {
    pub fn is_default(&self) -> bool {
        *self == Self::Standard
    }
}

/// What a cell grid does with its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellGridMode {
    /// Cut the cells out of the targets.
    #[default]
    Cut,
    /// Add the cells as material standing on the sketch plane, joined to the targets. A design
    /// with this mode is written with the next format number.
    Raised,
}

/// The smallest cell size and web of a cell grid, in mm.
pub const CELL_GRID_MIN_SIZE: f64 = solidcraft_feature_cell_grid::route::CELL_GRID_LIMITS.min_size;

/// The most sides of a polygon cell.
pub const CELL_GRID_MAX_SIDES: u32 = solidcraft_feature_cell_grid::route::CELL_GRID_LIMITS.max_sides;
/// The most lattice lines a snapped field edge may be moved in.
pub const CELL_GRID_MAX_SNAP_INSET: u32 = solidcraft_feature_cell_grid::route::CELL_GRID_LIMITS.max_snap_inset;

fn default_cell_shape() -> solidcraft_feature_cell_grid::data::CellShape {
    solidcraft_feature_cell_grid::data::CellShape::Hexagon
}

fn default_cell_dot_grid() -> solidcraft_feature_cell_grid::data::DotGrid {
    solidcraft_feature_cell_grid::data::DotGrid::Hexagonal
}

fn default_cell_clip() -> solidcraft_feature_cell_grid::data::Clip {
    solidcraft_feature_cell_grid::data::Clip::Snap
}

/// The smallest slot length, bridge, row spacing and slot width of a living hinge, in mm.
pub const LIVING_HINGE_MIN_SIZE: f64 = solidcraft_feature_cell_grid::living_hinge::MIN_SIZE;

fn default_hinge_clip() -> solidcraft_feature_cell_grid::living_hinge::data::HingeClip {
    solidcraft_feature_cell_grid::living_hinge::data::HingeClip::RunOut
}

/// A plate of a Tab and Slot feature: its body, and the point that picked it, when one did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct PlatePick {
    /// Stable for the life of the pick: names every tool of the pick's plate joints. Minted by
    /// SolidCraft (the writers, and the file load for a pick that has none), never by the user;
    /// `None` only on its way in. A key has no walk label: no parameter reaches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<u32>,
    pub body: BodyName,
    /// Chooses between several contact planes of a pair. A plain position, as Dogbone's
    /// `edges`: it moves with the feature and names no face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<Position>,
}

/// A sheet metal input of a Tab and Slot feature, for the feature's sheet metal route: tabs
/// placed by a shared sheet metal joint (or, later, on open edges). That route is not built yet:
/// nothing writes one, and a feature that holds one skips it (`sheet_route_not_built`). The
/// record has room for it now, so the sheet metal route needs no new format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SheetPick {
    /// A shared sheet metal joint, by its persistent name.
    Joint {
        /// As a plate pick's key: names the pick's tools, minted by SolidCraft.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<u32>,
        /// The joint's persistent name.
        name: String,
    },
}

/// The router relief a Tab and Slot cuts at its joints' inside corners (relief design 3): the
/// slots' four corners and, with `relief_tab_roots`, each tab's two roots on the tab plate. None
/// (no `relief` saved) cuts a laser joint, as a design without one always was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabSlotRelief {
    /// A round relief across each corner (Dogbone's normal style).
    #[serde(rename = "dogbone")]
    Dogbone,
    /// A relief into one wall of each corner (Dogbone's T-bone style); `relief_side` picks it.
    #[serde(rename = "tbone", alias = "t_bone")]
    TBone,
}

impl TabSlotRelief {
    /// Its id in commands and files.
    pub fn id(self) -> &'static str {
        match self {
            TabSlotRelief::Dogbone => "dogbone",
            TabSlotRelief::TBone => "tbone",
        }
    }

    /// The relief an id names.
    pub fn parse(s: &str) -> Option<TabSlotRelief> {
        match s {
            "dogbone" => Some(TabSlotRelief::Dogbone),
            "tbone" | "t_bone" => Some(TabSlotRelief::TBone),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Along the sketch normal.
    #[default]
    Positive,
    Negative,
    /// Both sides; the extent convention determines whether `distance` is total or per side.
    Symmetric,
}

/// The direction a ruled surface leaves its edges (`surface.ruled`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuledMode {
    /// Along the normal of the face beside each edge.
    #[default]
    Normal,
    /// Continuing the face beside each edge.
    Tangent,
    /// At an angle from a reference direction (the face's normal unless one is given).
    Angle,
    /// Along a fixed direction.
    Direction,
}

impl RuledMode {
    fn is_normal(&self) -> bool {
        *self == RuledMode::Normal
    }
}

/// One edge of a Ruled Surface's chain and the chain's traversal direction along it, saved when
/// an edit changes `edges` so adding, removing or reordering edges keeps the strip on the same
/// side (#43662).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct RuledChainSide {
    pub point: Position,
    pub tangent: Dir,
}

/// What a Surface Fillet does with the two surfaces it rounds between (#769).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilletTrim {
    /// Both are cut back to the round and sewn to it: one body.
    #[default]
    Both,
    /// The first is cut back and sewn to the round; the second is left as it was.
    First,
    /// Neither is changed: the round alone is made, a new surface body.
    None,
}

impl FilletTrim {
    pub fn is_default(&self) -> bool {
        *self == FilletTrim::Both
    }
}

/// Which surface a two-sided Surface Chamfer's first distance is along (#32436).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamferReference {
    /// At each seam, the one facing up most.
    #[default]
    Upward,
    /// The first, `a`, at every seam.
    First,
    /// The second, `b`, at every seam.
    Second,
}

impl ChamferReference {
    pub fn is_default(&self) -> bool {
        *self == ChamferReference::Upward
    }
}

/// The cross-section of a Surface Fillet's round (#32435), as Fillet's `type` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceFilletType {
    /// A circular arc of the radius.
    #[default]
    Constant,
    /// A circular arc whose chord (the width across the round, between where it meets the two
    /// surfaces) is the radius value.
    Chord,
    /// Curvature-continuous (G2) with both surfaces, meeting them where a circular round of the
    /// radius would.
    Curvature,
}

impl SurfaceFilletType {
    pub fn is_default(&self) -> bool {
        *self == SurfaceFilletType::Constant
    }

    /// What the feature's `radius` is in this type (the label of its parameter).
    pub fn radius_label(&self) -> &'static str {
        match self {
            SurfaceFilletType::Constant | SurfaceFilletType::Curvature => "Radius",
            SurfaceFilletType::Chord => "Chord length",
        }
    }
}

/// How a ruled surface's strips meet at sharp corners of its edge chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuledCorners {
    /// Extended or cut back until they meet.
    #[default]
    Mitre,
    /// Joined by a sector (inside corners are cut back).
    Round,
}

impl RuledCorners {
    fn is_mitre(&self) -> bool {
        *self == RuledCorners::Mitre
    }
}

/// Angular starts in older designs used the raw axis sign. New revolves measure starts
/// along the same sketch-normal sweep direction as the kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevolveConvention {
    #[default]
    LegacyAxisStart,
    SketchNormal,
}

/// Symmetric distance semantics. Missing markers preserve existing designs' thickness.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtrudeConvention {
    #[default]
    LegacyPerSide,
    TotalDistance,
}

impl ExtrudeConvention {
    /// Distance from the mid-plane to either cap for a distance-limited extent.
    pub fn symmetric_half_distance(self, distance: f64) -> f64 {
        match self {
            Self::LegacyPerSide => distance,
            Self::TotalDistance => distance * 0.5,
        }
    }
}

/// Extent of an extrude.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct Extent {
    #[walk(length = "Distance")]
    pub distance: Expr,
    #[serde(default)]
    pub convention: ExtrudeConvention,
    #[serde(default)]
    pub direction: Direction,
    /// Optional second side distance (two-sided extrude): the other way from the first side (against
    /// the normal, or along it when the first side goes against it: `direction: negative`, a
    /// negative distance, or a To Object below the sketch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Distance 2")]
    pub distance2: Option<Expr>,
    /// Start offset from the sketch plane (expression), along the sketch normal whatever the
    /// direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Start offset")]
    pub start_offset: Option<Expr>,
    /// When symmetric extrude is offset, offset both directions symmetrically away from the sketch
    /// plane, leaving a clearance gap between the two sides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub symmetric_offset: bool,
    /// Through all bodies in the direction(s) instead of `distance`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub through_all: bool,
    /// A through-all join stops at the model's far corner along the extrude direction. Designs
    /// saved before this carry no marker and keep the older reach (the far corner times 1.02 plus
    /// 1 mm); new through-all extrudes save it (`format/pending/through-all-join-far-corner.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub through_all_to_corner: bool,
    /// Through All as builds before 0.40.0-rc.4 read it: the reach goes to the side Direction
    /// names, whatever the sign of the saved distance. Designs of format 51 and older carry it
    /// (`format/pending/through-all-side-by-direction.rs`), so they rebuild as they did (#13198).
    /// New extrudes leave it off; an edit keeps it while the extrude stays Through All.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub through_all_by_direction: bool,
    /// Two Sides as older builds read it: `distance2` goes the other way from wherever the
    /// first side went, so a negative entered distance sends it back along the normal. Saved
    /// designs from before entered distances kept their sides carry it, so they rebuild as
    /// they did whatever their expressions evaluate to; new and edited extrudes leave it off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub second_follows_first: bool,
    /// Taper angle (expression; positive grows the profile).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(angle = "Taper angle")]
    pub taper: Option<Expr>,
    /// Two Sides: the second side's taper angle (expression; positive grows the profile away
    /// from the start, as `taper` does on the first side). Only with `distance2`. Absent: the
    /// second side takes `taper`, as both halves of a symmetric extrude do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(angle = "Taper angle 2")]
    pub taper2: Option<Expr>,
    /// How a taper closes the profile's sharp corners, when the user chose
    /// ([`solidcraft_kernel::draft_corners`] says what each rule gives at each corner). Without
    /// it each profile takes preserve curvature where the kernel can build it exactly and the
    /// tangent rule where a curve that is neither a line nor an arc has a corner, and the
    /// feature's warning says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner: Option<solidcraft_kernel::DraftCorner>,
    /// To Object: end at the face (or vertex/point) at this point, instead of `distance`. With
    /// `to_ref` it is only a point on the reference, so it names no face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(pick_if = to_ref.is_none())]
    pub to: Option<FacePick>,
    /// Offset past the To Object face (expression; negative stops short).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "To offset")]
    pub to_offset: Option<Expr>,
    /// From Object: start at the face (or point) here instead of the sketch plane (plus
    /// `start_offset`). With `from_ref` it is only a point on the reference, so it names no face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(pick_if = from_ref.is_none())]
    pub from: Option<FacePick>,
    /// Two Sides: the second side runs through all bodies instead of `distance2`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub through_all2: bool,
    /// Two Sides: the second side ends at the face (or vertex/point) at this point instead of
    /// `distance2` (To Object for the second side). With `to2_ref` it is only a point on the
    /// reference, so it names no face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(pick_if = to2_ref.is_none())]
    pub to2: Option<FacePick>,
    /// Offset past the second side's To Object face (expression; negative stops short).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "To offset 2")]
    pub to_offset2: Option<Expr>,
    /// Profile Offset (#36512): every side of the profile moved by this before it is extruded,
    /// outwards when positive (its islands shrink) and into the material when negative, so a part
    /// and the pocket it goes into are drawn once and the play is kept in one of them (expression;
    /// [`solidcraft_sketch::offset_regions`]). Each side keeps the name of the curve it was drawn
    /// as. Not for a thin wall or a surface extrude. Declared after the other inputs: a build
    /// without it pairs the saved input names by their order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Profile offset")]
    pub profile_offset: Option<Expr>,
    /// From Object on a face at a slant to the extrusion starts on a plane parallel to the
    /// sketch, at the level where the face meets the middle of the profiles, instead of on the
    /// face. Designs saved before From Object followed a slanted face open with it set, so they
    /// keep the bodies they were built with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_level: bool,
    /// A To, From or To2 Object pick on a face named by the design moves clear of the face's edges (by a few
    /// pick tolerances, a share of the body's size) when the face is found again, so it ends where the
    /// pick was moved to, not where it was made. Designs saved before the pick was kept exactly open with
    /// it set, so they keep the bodies they were built with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pick_clamped: bool,
    /// Keep the level start used before From Object followed curved faces.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_curved_level: bool,
    /// A Join To Object leaves the body it runs to as its own body, joining only its targets.
    /// Unset, that body joins too, as every Join To Object did from format 40 (#6424) until the
    /// commands began putting it in the targets instead, where it can be seen and taken out:
    /// they set this on every Join To Object they make. Designs saved before a Join also took
    /// that body (format 39 and older, #8151) open with it set, so they keep the bodies they
    /// were built with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub to_body_apart: bool,
    /// Where each other component stood, relative to this extrude's own, when To / From Object
    /// was picked (#16732). The pick is measured against the model as it was then, so a joint
    /// that slides the drawer does not stretch a body that ends at the frame. Designs saved
    /// before it carry none and keep measuring against the placements shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picked_placements: Vec<PickedPlacement>,
    /// A symmetric extrude that was one-sided: the way it went then (`positive`: along the
    /// sketch normal, so its `start` cap was its low cap; `negative`: against it, so its high
    /// cap). That cap, now at the same end of the symmetric extrude, also answers to `start`, so
    /// what was picked on the old start cap is still found on the cap facing the same way.
    /// Absent (a design saved before it, or an extrude made symmetric where the old one's way
    /// was not known): no cap answers to `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_sided_direction: Option<Direction>,
    /// To Object as a construction plane or point (or an origin plane or the origin), found
    /// again on each evaluation so the end follows it. `to` then holds a point on it, so the
    /// extrude still reads as To Object. Designs saved before it carry none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ref: Option<ObjectRef>,
    /// From Object as a reference, as `to_ref`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ref: Option<ObjectRef>,
    /// The second side's To Object as a reference, as `to_ref`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to2_ref: Option<ObjectRef>,
    /// To Object on a curved face: end every part of the profile on the face's surface carried
    /// on past its edges (a cylinder, cone or torus continued along its surface, a plane
    /// without end) instead of refusing a profile that reaches past the face. Off in a
    /// design saved before it: they keep the refusal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extend_to_face: bool,
    /// With `extend_to_face`, a To pick on the edge between a wall the extrusion runs along and a
    /// face that can end it ends on the surface of the face the pick snapped to, not on the face
    /// that ends the cut. Designs saved before an edge pick took that face open with it set, so
    /// they keep the bodies they were built with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub to_snapped_face: bool,
    /// To Object on a face that is not parallel to the sketch: the end is a face without a history, so
    /// the whole body is named from geometry once the end meets another face, and with a To offset
    /// always. Designs saved before the end had the name of the extrude's cap there (`F<id>:top`) open with it set, so
    /// what they picked is still found (#43436).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub to_guessed_end: bool,
    /// To Next: each part of the profile runs on until it first meets a solid body's material,
    /// or, where it starts inside it, until it leaves it, instead of `distance`. Off in every
    /// design saved before it (`format/v85/extrude-to-next.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub to_next: bool,
}

impl Extent {
    /// Which of the To, From and second side's To picks name a face, in that order, as the
    /// feature's `face_names` hold them: a point on a construction plane or point names none.
    pub fn named_picks(&self) -> [bool; 3] {
        [self.to.is_some() && self.to_ref.is_none(), self.from.is_some() && self.from_ref.is_none(), self.to2.is_some() && self.to2_ref.is_none()]
    }
}

/// A persistent reference that follows construction features when copied. Used for
/// To / From Object ([`Extent::to_ref`]) and directed walls ([`RibGrowth`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectRef(pub GeoRef);

/// A component's placement relative to a feature's own component, as it was when the feature
/// picked something in it ([`Extent::picked_placements`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PickedPlacement {
    pub component: u64,
    pub placement: crate::Mat,
}

/// One rule of a Combine's placement (#23542): an assembly constraint between a reference on the
/// tool (`tool`, the side that moves) and one on the target (`target`, which stays). The rule is
/// kept as the joint `Constraint::fit` maps it to, and solved by the joint solver.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct CombineConstraint {
    #[serde(rename = "type")]
    pub rule: crate::joints::Constraint,
    pub target: Box<crate::joints::JointOrigin>,
    pub tool: Box<crate::joints::JointOrigin>,
    /// The gap (a distance's, a mate's or a flush's; a tangent's on top of the radius).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Placement offset")]
    pub offset: Option<Expr>,
    /// An angle rule's angle; for the others, a turn about the references' common axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(angle = "Placement angle")]
    pub angle: Option<Expr>,
    /// The joint's facing, as `assembly.constraint.create` keeps it: the tool's reference along the
    /// target's (true) or against it (false, as two faces meet). The command sets it from the rule
    /// (a mate against, a flush along, the others as the parts face when it is made) and `flip`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
}

/// Thin Extrude: a wall of constant thickness along sketch curves instead of the profiles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct ThinWall {
    /// The sketch curves the wall follows: open chains and closed loops, joined where they
    /// meet end to end.
    pub curves: Vec<String>,
    /// The wall thickness (expression); with `side: two_sides`, the thickness inside.
    #[walk(length = "Thickness")]
    pub thickness: Expr,
    #[serde(default, skip_serializing_if = "ThinSide::is_center")]
    pub side: ThinSide,
    /// With `side: two_sides`, the thickness outside (expression).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Thickness 2")]
    pub thickness2: Option<Expr>,
    /// The wall's offsets of one spline or ellipse on one side are one face, named by the curve
    /// and the side, as a line's or an arc's are. Walls saved before keep a face per fitted
    /// piece, unnamed, so their stored face names resolve.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_curves: bool,
    /// The wall follows the outline of the extrude's `profiles` (#29484): only the pieces of
    /// `curves` that bound the picked areas, not each whole curve, which runs past an area's
    /// corners where curves cross. `curves` then lists the curves of that outline, which name
    /// the wall's sides. False for a wall along picked curves, and for walls saved before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outline: bool,
    /// Which ends of the space inside a closed wall are closed by a plate as thick as the wall
    /// (#8649). None, as walls saved before, leaves both open.
    #[serde(default, skip_serializing_if = "ThinEnds::is_none")]
    pub close_ends: ThinEnds,
}

/// One curve of a sweep's path: a curve of the feature's `path_sketch`, saved as its id alone,
/// or a curve of another sketch, saved with that sketch (#16168). A path may join the curves of
/// several sketches: each curve is taken where it is drawn, and the chain is put in order from
/// whichever end the picks begin at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(untagged)]
pub enum PathEntry {
    /// A curve of the feature's `path_sketch`, as designs before cross-sketch paths saved.
    OfPathSketch(String),
    /// A curve of the sketch saved with it.
    OfSketch { sketch: SketchId, curve: String },
}

impl PathEntry {
    /// The curve's id and the sketch it is in, the feature's `path_sketch` where the entry
    /// names none.
    pub fn split(&self, path_sketch: SketchId) -> (SketchId, &str) {
        match self {
            PathEntry::OfPathSketch(id) => (path_sketch, id),
            PathEntry::OfSketch { sketch, curve } => (*sketch, curve),
        }
    }
}

impl From<&str> for PathEntry {
    /// A curve of the path's (the rail's) own sketch.
    fn from(id: &str) -> Self {
        PathEntry::OfPathSketch(id.to_string())
    }
}

/// How a swept profile turns as it follows its path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum SweepOrientation {
    /// Square to the path, turning with it (a rotation-minimising frame).
    #[default]
    Perpendicular,
    /// As drawn: the profile moves along the path without turning.
    Parallel,
    /// Square to the path, its turn about the path fixed by this direction (in the feature's
    /// frame): the direction's projection onto the profile stays where it was at the start.
    Direction(Dir),
    /// Square to the path, its turn about the path fixed by the faces the path lies on: the profile
    /// keeps the angle to their normal it has at the start (`format/pending/sweep-square-to-faces.rs`).
    Faces(SweepFaces),
}

/// The faces a sweep keeps its profile's angle to ([`SweepOrientation::Faces`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct SweepFaces {
    pub body: BodyName,
    /// A point on each face, in the feature's frame.
    pub faces: Vec<FacePick>,
    /// Turns the profile about the path's start from how it is drawn, right hand about the way
    /// the path runs: the angle it then keeps to the faces. Without it, it stays as drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(angle = "Angle to Faces")]
    pub angle: Option<Expr>,
}

impl SweepOrientation {
    pub fn is_perpendicular(&self) -> bool {
        *self == SweepOrientation::Perpendicular
    }

    /// The faces the profile keeps its angle to, if it does.
    pub fn faces(&self) -> Option<&SweepFaces> {
        match self {
            SweepOrientation::Faces(on) => Some(on),
            _ => None,
        }
    }
}

/// A sweep's or a loft's guide rail: a chain of curves, followed from the end nearest the path's
/// start (the loft's first section). Each curve is one of `sketch`, saved as its id alone, or of
/// another sketch, saved with that sketch as a path's is (#15267): the pieces of one rail may be
/// drawn in several sketches, as long as they meet end to end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct SweepRail {
    pub sketch: SketchId,
    pub curves: Vec<PathEntry>,
}

impl SweepRail {
    /// The sketches the rail's curves are in, each once, the rail's own first.
    pub fn sketches(&self) -> Vec<SketchId> {
        let mut sketches = vec![self.sketch];
        for entry in &self.curves {
            let sketch = entry.split(self.sketch).0;
            if !sketches.contains(&sketch) {
                sketches.push(sketch);
            }
        }
        sketches
    }
}

/// How a sweep's guide rails reshape its profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RailFit {
    /// Evenly, with the distance across to the rail (between the rails).
    #[default]
    Scale,
    /// Only across to the rail (between the rails).
    Stretch,
}

impl RailFit {
    pub fn is_scale(&self) -> bool {
        *self == RailFit::Scale
    }
}

/// A dome's meridian (#19532): a quarter ellipse (on a circle, a half ellipsoid of revolution), or
/// the sphere through the rim and the apex (on a circle, a spherical cap).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomeShape {
    /// The quarter-ellipse meridian.
    #[default]
    Elliptical,
    /// The sphere through the rim and the apex, on a circle.
    Spherical,
}

impl DomeShape {
    pub fn is_elliptical(&self) -> bool {
        *self == DomeShape::Elliptical
    }
}

/// How a Parting Draft drafts the walls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartingMethod {
    /// Enlarge at the parting line. Both sides grow by the larger of the two values of
    /// height × tan(angle), adding material without a step where they meet.
    #[default]
    Enlarge,
    /// Shrink at the far ends: the walls keep their size at the parting line and get smaller away
    /// from it. Removes material.
    Shrink,
}

impl PartingMethod {
    pub fn is_enlarge(&self) -> bool {
        *self == PartingMethod::Enlarge
    }
}

/// Where a thin wall lies against its curves. A closed loop's inside is the area it encloses;
/// an open chain's is the side it bends toward (a straight one's, the left of its first
/// curve as drawn).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinSide {
    /// Half the thickness either side of the curves.
    #[default]
    Center,
    Inside,
    Outside,
    /// `thickness` inside and `thickness2` outside.
    TwoSides,
}

impl ThinSide {
    pub fn is_center(&self) -> bool {
        *self == ThinSide::Center
    }
    pub fn parse(s: &str) -> Option<ThinSide> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "center" | "centre" | "centered" | "centred" | "symmetric" => Some(ThinSide::Center),
            "inside" | "side1" | "side_1" => Some(ThinSide::Inside),
            "outside" | "side2" | "side_2" => Some(ThinSide::Outside),
            "two_sides" | "both" => Some(ThinSide::TwoSides),
            _ => None,
        }
    }
}

/// Which side of the sketch line (`normal: true`) or sketch plane (`normal: false`) a Rib or Web
/// places its thickness on (#31936).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum RibThicknessSide {
    /// Centred on the curve or sketch plane (`-t/2 .. +t/2`). Default.
    #[default]
    Center,
    /// Whole thickness on side 1 (`0 .. +t`: left of the curve in sketch space, or `+normal` of the sketch plane).
    Side1,
    /// Whole thickness on side 2 (`-t .. 0`: right of the curve in sketch space, or `-normal` of the sketch plane).
    Side2,
}

impl RibThicknessSide {
    pub fn is_center(&self) -> bool {
        *self == RibThicknessSide::Center
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "center" | "centre" | "centered" | "centred" | "symmetric" => Some(Self::Center),
            "side1" | "side_1" | "one_side" => Some(Self::Side1),
            "side2" | "side_2" | "other_side" => Some(Self::Side2),
            _ => None,
        }
    }

    /// Thickness interval `(lo, hi)` across the sketch plane for `direction: in_plane`.
    pub fn bounds(self, t: f64) -> (f64, f64) {
        match self {
            Self::Center => (-0.5 * t, 0.5 * t),
            Self::Side1 => (0.0, t),
            Self::Side2 => (-t, 0.0),
        }
    }

    /// `(left, right)` non-negative offsets beside the curve for `direction: normal`.
    pub fn normal_distances(self, t: f64) -> (f64, f64) {
        match self {
            Self::Center => (0.5 * t, 0.5 * t),
            Self::Side1 => (t, 0.0),
            Self::Side2 => (0.0, t),
        }
    }
}

/// Which ends of a thin extrude are closed (#8649): the start is the end at the sketch (or where
/// the extrude starts; with a second side, that side's end; the low end of a symmetric one), the
/// far end the one the distance runs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinEnds {
    #[default]
    None,
    Start,
    End,
    Both,
}

impl ThinEnds {
    pub fn is_none(&self) -> bool {
        *self == ThinEnds::None
    }
    pub fn start(self) -> bool {
        matches!(self, ThinEnds::Start | ThinEnds::Both)
    }
    pub fn end(self) -> bool {
        matches!(self, ThinEnds::End | ThinEnds::Both)
    }
    pub fn parse(s: &str) -> Option<ThinEnds> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Some(ThinEnds::None),
            "start" => Some(ThinEnds::Start),
            "end" => Some(ThinEnds::End),
            "both" => Some(ThinEnds::Both),
            _ => None,
        }
    }
}

/// What a Scale grows its bodies about. Each evaluation finds the point again, so it follows
/// the features before the Scale when they change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScaleAbout {
    /// The centre of the bodies' exact bounding box, as the features before the Scale leave them.
    Centre,
    /// A picked vertex, sketch point, construction point, circular edge or face (a flat face's
    /// middle, a hole's or shaft's round end), found by its reference.
    Pick { at: GeoRef },
}

/// A straight wall's growth, independent of the sketch plane and of its run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RibGrowth {
    /// Unitless components in the feature's frame. Only their ratio matters.
    Vector { dir: Dir },
    /// A picked straight edge, sketch line or axis, resolved again at each rebuild.
    Reference { line: ObjectRef },
}

/// Revolve axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AxisRef {
    /// A line of a sketch. `sketch` names the sketch that owns the line (#6548); without it
    /// the line is a line of the profile's sketch, the form saved before #6548.
    SketchLine {
        curve: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<u64>,
    },
    /// Sketch x or y axis through the sketch origin (`x` / `y`).
    SketchAxis { axis: String },
    /// World X / Y / Z axis through the origin.
    World { axis: String },
    /// Any line in the sketch plane, in world coordinates. The origin's coordinates are length
    /// expressions, so the axis follows parameter changes.
    Line {
        #[serde(with = "point_expr")]
        #[walk(placement)]
        origin: PointExpr,
        dir: Dir,
    },
    /// An edge or round face of the model (a straight or circular edge, a cylinder, cone or
    /// torus face), found again on each evaluation: [`crate::construct::model_axis`].
    Model { geo: GeoRef },
    /// A construction axis feature, by id (#28953), where it is when the revolve is evaluated.
    Construction { feature: FeatureId },
}

/// Persistent cylindrical Emboss selection, authored in the feature component frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct EmbossFace {
    pub body: BodyName,
    #[walk(pinned)]
    pub at: FacePick,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub author_path: Vec<u64>,
}

impl EmbossFace {
    /// The selected sketch placement, shared by evaluation and interactive guides.
    pub fn sketch_frame(&self, doc: &Document, author: u64, sketch_owner: u64, body: &crate::ModelBody) -> Result<crate::Mat> {
        let owner = doc.model_body_component(body);
        if sketch_owner == owner {
            return Self::component_frame(doc, owner, &self.path);
        }
        if sketch_owner == author {
            return Self::component_frame(doc, author, &self.author_path);
        }
        let inactive = doc.inactive_pattern_occurrences();
        let mut path = Vec::new();
        let mut component = sketch_owner;
        for _ in 0..64 {
            if component == 0 {
                break;
            }
            let mut occurrences = doc.occurrences.iter().filter(|o| o.component == component && !inactive.contains(&o.id));
            let occurrence = occurrences.next().ok_or_else(|| DocError::Invalid("sketch placement no longer exists".into()))?;
            if occurrences.next().is_some() {
                return Err(DocError::Invalid("sketch placement is ambiguous".into()));
            }
            path.push(occurrence.id);
            component = occurrence.parent;
        }
        if component != 0 {
            return Err(DocError::Invalid("sketch placement exceeds depth limit".into()));
        }
        path.reverse();
        Self::component_frame(doc, sketch_owner, &path)
    }

    /// Resolve this exact placement without expanding every assembly instance.
    pub fn body_frame(&self, doc: &Document, body: &crate::ModelBody) -> Result<crate::Mat> {
        doc.body_frame_at(body, &self.path)
    }

    /// Resolve one saved component path without expanding other occurrences.
    pub fn component_frame(doc: &Document, owner: u64, path: &[u64]) -> Result<crate::Mat> {
        let frame = doc.placement_frame(path)?;
        match path.split_last() {
            None => Ok(doc.component_transform(owner)),
            Some((last, _)) => {
                let component = doc.occurrences.iter().find(|o| o.id == *last).map(|o| o.component);
                if component == Some(owner) {
                    Ok(frame)
                } else {
                    Err(DocError::Invalid("selected cylinder path belongs to another component".into()))
                }
            }
        }
    }
}

/// What a design says of a body's mass with `body.mass`; by default it weighs what its material
/// says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassChoice {
    /// It adds nothing to the mass ([`Document::massless_bodies`]).
    pub left_out: bool,
    /// The mass it is given (kg, [`Document::body_masses`]).
    pub given: Option<f64>,
}

impl Document {
    /// The world frame of one exact placement, without expanding every occurrence: the frame
    /// every origin datum of the placement resolves in ([`crate::construct::resolve_datum`]).
    /// The empty path is the root design frame. The shared walk of an exact placement (the
    /// Emboss selection's `component_frame` delegates to it): depth at most 64, non-zero
    /// canonical ids, no id repeated in a path, at most 100 000 occurrences.
    pub fn placement_frame(&self, path: &[u64]) -> Result<crate::Mat> {
        if path.len() > 64 || self.occurrences.len() > 100_000 {
            return Err(DocError::Invalid("the placement path exceeds work limits".into()));
        }
        if path.is_empty() {
            return Ok(crate::IDENTITY);
        }
        let mut frame = crate::IDENTITY;
        let mut component = 0;
        let mut seen = std::collections::BTreeSet::new();
        let inactive = self.inactive_pattern_occurrences();
        for id in path {
            if *id == 0 || !seen.insert(*id) {
                return Err(DocError::Invalid("invalid placement path".into()));
            }
            let occurrence = self
                .occurrences
                .iter()
                .find(|o| o.id == *id && o.parent == component && !inactive.contains(id))
                .ok_or_else(|| DocError::Invalid("the placement no longer exists".into()))?;
            frame = crate::mat_mul(&frame, &occurrence.transform);
            component = occurrence.component;
        }
        Ok(frame)
    }

    /// The complete occurrence path of one occurrence, root first (the ids
    /// [`Self::placement_frame`] walks): the occurrence itself, then its ancestors, each stepped
    /// through its parent component's first occurrence, as `occurrence_world` reads a parent.
    /// `None` when the occurrence is missing or its chain is broken, cyclic or deeper than 64.
    pub fn occurrence_path(&self, occurrence: u64) -> Option<Vec<u64>> {
        let mut path = Vec::new();
        let mut cur = occurrence;
        while let Some(o) = self.occurrences.iter().find(|o| o.id == cur) {
            if path.len() >= 64 {
                return None;
            }
            path.insert(0, o.id);
            if o.parent == 0 {
                return Some(path);
            }
            cur = self.occurrence_of(o.parent)?.id;
        }
        None
    }
}

/// One edge of an edge flange feature: a point on the sheet's edge and, where given, this
/// edge's own angle and height (expressions) in place of the feature's. In a design file an
/// edge with neither is the point `[x, y, z]`, as every edge was before; one with its own
/// values is `{"point": [x, y, z], "angle": "…", "height": "…"}`.
#[derive(Clone, Debug, Default, PartialEq, solidcraft_derive::Walk)]
pub struct FlangeEdge {
    pub point: Position,
    #[walk(angle = "Edge angle")]
    pub angle: Option<Expr>,
    #[walk(length = "Edge height")]
    pub height: Option<Expr>,
    /// The edge's segments (`sheet.flange`'s `segments`): one stretch of the edge each, with its
    /// own angle, height and side. Empty: the whole edge, one bend.
    pub segments: Vec<FlangeSegment>,
}

impl FlangeEdge {
    /// An edge that takes the feature's angle and height.
    pub fn at(point: Vec3) -> Self {
        Self { point: Position(point), angle: None, height: None, segments: Vec::new() }
    }
}

/// Where an edge flange's set-back is measured from on an edge part of which an earlier flange
/// stands on. With either of the last two, the flange takes the free part of the edge it was
/// picked on and never starts inside the other flange.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum SetbackFrom {
    /// As the edge was read before this was saved (#46502): from the end of the whole edge where
    /// the earlier flange leaves it one line, from that of the free part where it parts it.
    #[default]
    AsSaved,
    /// The end of the whole edge, past the earlier flange.
    WholeEdge,
    /// The end of the free part the flange is on.
    FreePart,
}

/// One segment of an edge flange's edge: a stretch of the edge as fractions of the stretch the
/// sheet still has (`from`, `to`, 0…1), with its own angle, height and side where given (the
/// edge's, then the feature's, where left out). See `eval_more::segment_runs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct FlangeSegment {
    pub from: f64,
    pub to: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(angle = "Segment angle")]
    pub angle: Option<Expr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Segment height")]
    pub height: Option<Expr>,
    /// This segment's side, where it has one of its own: it replaces the feature's `flip` outright
    /// for this stretch rather than turning relative to it, so `Some(false)` is the default
    /// direction and `Some(true)` the other one, whatever the feature's `flip` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip: Option<bool>,
    /// The relief this segment asks for where it ends, at the junction with the next stretch of
    /// the edge (`sheet`'s `JunctionRelief`). Left out: no relief, and the junction builds as
    /// designs had it before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relief: Option<FlangeRelief>,
}

/// The bend relief a segment asks for at the junction after it: a notch `width` across the
/// junction, cut `depth` into the base past the deeper of the two bend lines, out to the nearer
/// far edge (`sheet.flange`'s `segments[].relief`). The build refuses the feature when the notch
/// cannot be cut where the segment stands; it never clamps one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct FlangeRelief {
    /// `straight`, `rectangular`, `obround`, `tear` or `notch` (`sheet::JunctionShape`); a `round` is
    /// refused at a junction.
    pub shape: String,
    /// How far across the junction the notch is (mm); the rule's `relief_width` where left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Segment relief width")]
    pub width: Option<Expr>,
    /// How far past the deeper bend line the notch reaches into the base (mm); the rule's
    /// `relief_depth` where left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Segment relief depth")]
    pub depth: Option<Expr>,
}

impl Serialize for FlangeEdge {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        if self.angle.is_none() && self.height.is_none() && self.segments.is_empty() {
            return self.point.serialize(s);
        }
        let mut m = s.serialize_map(None)?;
        m.serialize_entry("point", &self.point)?;
        if let Some(a) = &self.angle {
            m.serialize_entry("angle", a)?;
        }
        if let Some(h) = &self.height {
            m.serialize_entry("height", h)?;
        }
        if !self.segments.is_empty() {
            m.serialize_entry("segments", &self.segments)?;
        }
        m.end()
    }
}

impl<'de> Deserialize<'de> for FlangeEdge {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
        /// The object form; a key this build doesn't know is refused, not dropped.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Own {
            point: Vec3,
            #[serde(default)]
            angle: Option<Expr>,
            #[serde(default)]
            height: Option<Expr>,
            #[serde(default)]
            segments: Vec<FlangeSegment>,
        }
        struct Edge;
        impl<'de> serde::de::Visitor<'de> for Edge {
            type Value = FlangeEdge;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a point [x, y, z] or an edge {point, angle?, height?, segments?}")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> std::result::Result<FlangeEdge, A::Error> {
                Vec3::deserialize(SeqAccessDeserializer::new(seq)).map(FlangeEdge::at)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> std::result::Result<FlangeEdge, A::Error> {
                let o = Own::deserialize(MapAccessDeserializer::new(map))?;
                Ok(FlangeEdge { point: Position(o.point), angle: o.angle, height: o.height, segments: o.segments })
            }
        }
        d.deserialize_any(Edge)
    }
}

/// A stored Align allows either world travel or source-local frame movement.
/// Preserve the original array for world travel. Older readers cannot evaluate
/// the frame form as a normal-only alignment, so they keep the feature unread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(untagged)]
pub enum AlignAxes {
    World(Vec<Dir>),
    Frame { match_axes: [bool; 6] },
}

/// One side of an Align by frames (#6257): an origin and a z direction, found again from the
/// geometry each time the design is evaluated, so the bodies follow it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AlignFrame {
    /// A joint origin on the model (its component's coordinates): its origin and z.
    Origin { origin: Box<crate::joints::JointOrigin> },
    /// A sketch point; z along the sketch's normal.
    SketchPoint { sketch: SketchId, point: String },
    /// The centre of a sketch circle, arc or ellipse; z along the sketch's normal.
    SketchCurve { sketch: SketchId, curve: String },
}

impl AlignFrame {
    /// Apply identical placement rules to saved body features and one-shot occurrence moves.
    pub fn motion(from: &crate::Mat, to: &crate::Mat, flip: bool, angle: f64, enabled: [bool; 6]) -> Result<crate::Mat> {
        if !enabled.contains(&true) {
            return Err(DocError::Invalid("Enable at least one local move or turn".into()));
        }
        cad_geom::affine::match_frames(from, to, flip, angle, enabled)
            .map_err(|_| DocError::Invalid("No unique alignment with these frame directions. Check the picks or enable another turn.".into()))
    }

    /// All three directions of an oriented pick. A sketch supplies its own
    /// in-plane axes, including when its plane is later repositioned.
    pub fn placement(&self, doc: &Document, st: &crate::ModelState) -> Result<crate::Mat> {
        let id = match self {
            Self::Origin { origin } => return crate::joints::resolve_for_align(doc, st, origin, false),
            Self::SketchPoint { sketch, .. } | Self::SketchCurve { sketch, .. } => sketch.0,
        };
        let (p, z) = self.resolve(doc, st)?;
        let plane = st.sketch(id).ok_or_else(|| DocError::Unknown(format!("sketch {id}")))?.plane;
        crate::joints::frame_of(p, z, Some(plane.x)).ok_or_else(|| DocError::Invalid("Align needs a valid sketch plane".into()))
    }

    /// The frame's origin and unit z in the model state `st` (its component's coordinates).
    pub fn resolve(&self, doc: &Document, st: &crate::ModelState) -> Result<(Vec3, Vec3)> {
        let sketch = |id: &SketchId| st.sketch(id.0).ok_or_else(|| DocError::Unknown(format!("sketch {id}")));
        let (o, z) = match self {
            AlignFrame::Origin { origin } => {
                let m = crate::joints::resolve_origin_as_designed(doc, st, origin)?;
                (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]))
            }
            AlignFrame::SketchPoint { sketch: id, point } => {
                let ss = sketch(id)?;
                let q = ss.sketch.point_index(point).and_then(|i| ss.sketch.point(i));
                (ss.plane.to_world(q.ok_or_else(|| DocError::Unknown(format!("sketch point `{point}`")))?), ss.plane.normal())
            }
            AlignFrame::SketchCurve { sketch: id, curve } => {
                use solidcraft_sketch::CurveKind;
                let ss = sketch(id)?;
                let kind = ss.sketch.curve_index(curve).and_then(|i| ss.sketch.curves.get(i)).map(|c| &c.kind);
                let centre = match kind.ok_or_else(|| DocError::Unknown(format!("sketch curve `{curve}`")))? {
                    CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } | CurveKind::Ellipse { c, .. } => ss.sketch.point(*c),
                    _ => return Err(DocError::Invalid(format!("sketch curve `{curve}` is not a circle, arc or ellipse"))),
                };
                (ss.plane.to_world(centre.ok_or_else(|| DocError::Invalid(format!("sketch curve `{curve}` has no centre")))?), ss.plane.normal())
            }
        };
        match z.normalized() {
            Some(z) if o.is_finite() => Ok((o, z)),
            _ => Err(DocError::Invalid("the frame has no finite origin and direction".into())),
        }
    }
}

/// The side of a fold's line that stays put: left or right of the line as drawn (from its first
/// point to its second, or along its sketch line), seen from the sheet's surface (the oriented
/// sheet's outward side). A fold decides it once, when it is made, and keeps it: every rebuild
/// folds the other side, wherever the line has moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoldSide {
    Left,
    Right,
}

impl FoldSide {
    /// The other side.
    pub fn other(self) -> FoldSide {
        match self {
            FoldSide::Left => FoldSide::Right,
            FoldSide::Right => FoldSide::Left,
        }
    }
}

/// Unstitch's refusal of both `faces` and `edges`: which comes first is not said (a face picked may
/// lie in a set of faces an edge cuts off).
pub const UNSTITCH_FACES_OR_EDGES: &str = "Unstitch takes faces to take out or edges to open, not both";

/// Feature definitions.
// A Shaft Spline keeps every number of its teeth as an expression (28 of them), so it is larger than the
// other variants. Boxing them would cost an allocation each, and a design holds one value per feature.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FeatureKind {
    /// A feature a newer SolidCraft saved that this build can't read ([`crate::newer_file`]): it
    /// holds its place on the timeline, reports an error when evaluated, and goes back into the
    /// file as it came.
    NewerFileFeature {
        raw: crate::newer_file::RawFeature,
    },
    /// Editable subdivision source and its fitted CAD result.
    Form {
        definition: Box<crate::forms::Definition>,
        #[walk(length = "Fit tolerance")]
        tolerance: Expr,
        #[serde(default)]
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
    },
    /// A recorded timeline ownership boundary. Geometry is converted from its
    /// current local frame into the destination component frame exactly once.
    BodyTransfer {
        bodies: Vec<BodyName>,
        from: u64,
        to: u64,
        transform: crate::Mat,
    },
    Sketch {
        plane: PlaneRef,
        sketch: Sketch,
    },
    Extrude {
        /// Feature id of the sketch.
        sketch: SketchId,
        // A thin extrude follows curves; its profiles are not used.
        #[walk(profiles_of = sketch, when = thin.is_none())]
        profiles: ProfileSel,
        extent: Extent,
        #[serde(default)]
        operation: Operation,
        /// Target body names for join/cut/intersect (empty = all bodies).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        /// Target features whose live created bodies take part in join/cut/intersect.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
        /// Thin: a wall along sketch curves instead of the profiles (which are then unused).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thin: Option<ThinWall>,
    },
    Revolve {
        sketch: SketchId,
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        axis: AxisRef,
        #[walk(angle = "Angle")]
        angle: Expr,
        #[serde(default)]
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
        /// Two Sides: the angle on the other side.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle 2")]
        angle2: Option<Expr>,
        /// Symmetric: `angle` split evenly either side of the profile.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        symmetric: bool,
        /// Missing fields retain the angular placement of existing designs.
        #[serde(default)]
        convention: RevolveConvention,
        /// Join pieces of a circular profile before turning it. Older designs retain their
        /// separate faces and edges so their stored references still resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        join_profile_arcs: bool,
        /// Also turn the pieces of one ellipse or spline as that curve into one face (#27291),
        /// with `join_profile_arcs`. Designs saved before keep a face per span, so the names their
        /// later features stored still resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        join_profile_curves: bool,
        /// To Object: turn until the face, vertex or point here. With `to_ref` it is only a point
        /// on the reference, so it names no face.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(pick_if = to_ref.is_none())]
        to: Option<FacePick>,
        /// To Object on a construction plane through the axis or a construction point (#8527),
        /// found again on each evaluation so the revolve follows it; `to` then holds a point on it.
        /// A plane that does not hold the axis, or a planar face (a face plane picked by a point
        /// on it), ends the solid in that plane: each point of the profile turns until it meets it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_ref: Option<ObjectRef>,
    },
    Fillet {
        /// Full round takes a side, the end to round and the opposite side, in order.
        /// Other styles round the faces' current boundary edges on every replay.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FacePick>,
        /// Reference points on the edges to round (each re-finds the nearest edge).
        edges: Vec<Position>,
        /// A full round takes its radius from the current walls and has no size input.
        #[serde(default, skip_serializing_if = "str::is_empty")]
        #[walk(length = style.radius_label(), when = !matches!(style, FilletStyle::FullRound))]
        radius: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// Constant radius (the default), chord length (`radius` is the width across), or a
        /// radius varying along each edge.
        #[serde(default, skip_serializing_if = "FilletStyle::is_constant")]
        style: FilletStyle,
        /// What to do when the radius is too large for the geometry around the edges.
        #[serde(default, skip_serializing_if = "FilletFit::is_exact")]
        fit: FilletFit,
        /// What fills the corners where three blended edges meet: the rolling ball's sphere
        /// (default) or a G2 patch repeating each blend up to the second order.
        #[serde(default, skip_serializing_if = "FilletCorner::is_rolling")]
        corner: FilletCorner,
        /// Corners set back: each corner's patch starts its distance along every edge there
        /// from the vertex instead of where the rounds meet (a constant-radius fillet only).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        setbacks: Vec<CornerSetback>,
        /// How two rounds turn where they meet at a sharp side edge: in a mitre; mitred, and swept
        /// round it only where the mitre does not build (`auto`, what `solid.fillet` gives a new
        /// fillet); or swept round it where the swept turn builds and mitred where not (`swept`,
        /// what `auto` was before `format/pending/fillet-auto-mitres-first.rs`, which saves
        /// `swept` on each older `auto` fillet). A fillet saved without it, as every fillet before
        /// `auto` was (`format/v68/fillet-auto-turn.rs`), is mitred.
        #[serde(default, skip_serializing_if = "FilletTurn::is_mitre")]
        turn: FilletTurn,
        /// Round each picked edge's tangent chain with it (the default: edges continuing it
        /// smoothly at its ends, as far as they go), or only the picked edges.
        #[serde(default = "yes", skip_serializing_if = "is_yes")]
        tangent_chain: bool,
        /// Each picked edge's own radius, in the order of `edges`, all rounded in one blend
        /// (`radius` is then the first edge's). Empty, the default: every edge takes `radius`.
        /// A constant-radius, exact, rolling-corner, mitred fillet of the picked edges alone.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[walk(length = |_i: usize, _n: usize| "Edge radius")]
        edge_radii: Vec<Expr>,
        /// What a round bigger than a face beside its edge does at that face's far edge: keep
        /// it (`keep_edges`, what a new fillet gets) or roll past it and swallow it
        /// (`roll_past`). Always written, so every saved design states its own choice; a
        /// fillet saved before the option has none and reads as `roll_past`
        /// ([`FilletOverflow::MISSING`], `format/v89/fillet-overflow.rs`).
        #[serde(default = "FilletOverflow::missing")]
        overflow: FilletOverflow,
        /// The radii a fillet with `fit: reduce` was saved with by another version, each with what
        /// it rounded; it keeps them where it rounds the same ([`crate::SavedRadii`],
        /// `format/pending/fillet-saved-radii.rs`). Empty for a new fillet and one whose radius,
        /// fit or number of picks an edit changed: those get the largest radius that fits now.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        saved_radii: Vec<crate::SavedRadii>,
    },
    Chamfer {
        edges: Vec<Position>,
        #[walk(length = "Distance")]
        distance: Expr,
        /// Unequal chamfers: the distance along the second face…
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Distance 2")]
        distance2: Option<Expr>,
        /// …or the angle the chamfer makes with the first face.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        /// Swap which face is the first (by default the one facing up most).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// Cut each picked edge's tangent chain with it (the default), or only the picked edges.
        #[serde(default = "yes", skip_serializing_if = "is_yes")]
        tangent_chain: bool,
        /// How the sizes are measured where chamfers saved before were built otherwise: `exact`
        /// (a knife edge, two faces tangent along it and folded back on each other, takes its
        /// distances along its faces from the edge, as any other edge does) or `as_before` (a
        /// knife edge by the ball). Every save writes it; a chamfer saved before has none and
        /// reads as `as_before` ([`ChamferMeasure::MISSING`],
        /// `format/pending/chamfer-measure.rs`), so it rebuilds as it was.
        #[serde(default = "ChamferMeasure::missing")]
        measure: ChamferMeasure,
        /// How the chamfers close a corner where every edge meeting it is chamfered (#14244):
        /// `mitre`, the chamfer faces running on until they meet in a point, or `chamfer`, the
        /// corner cut off by a flat face through the points where the chamfers' edges cross. A
        /// chamfer saved without it, as every chamfer before the option, is mitred
        /// (`format/pending/chamfer-corner.rs`). Equal-distance chamfers only.
        #[serde(default, skip_serializing_if = "ChamferCorner::is_mitre")]
        corner: ChamferCorner,
        /// What a chamfer bigger than a face beside its edge does at that face's far edge: end
        /// on it (`keep_edges`) or cut past it (`roll_past`), #36390. A lone chamfer of equal
        /// distances only. A chamfer saved without it, as every chamfer before the option, reads
        /// as `roll_past` and rebuilds as it was (`format/pending/chamfer-overflow.rs`).
        #[serde(default = "FilletOverflow::chamfer_missing", skip_serializing_if = "FilletOverflow::is_roll_past")]
        overflow: FilletOverflow,
    },
    /// Chamfered vertices (#24590): each picked corner where three straight edges meet is cut
    /// off by the plane through the points `distance` along its edges from the vertex, leaving
    /// one planar triangle. With `distance2` and `distance3` the distances differ: the first goes
    /// along the edge leaving the vertex most along X, the second along the one of the others
    /// most along Y, the third along the last. See `kernel::chamfer_vertices`.
    VertexChamfer {
        /// A point at each vertex to chamfer (each finds the nearest vertex).
        vertices: Vec<Position>,
        #[walk(length = "Distance")]
        distance: Expr,
        /// The distance along the second edge; `distance` when left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Distance 2")]
        distance2: Option<Expr>,
        /// The distance along the third edge; `distance` when left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Distance 3")]
        distance3: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Dogbone reliefs (CNC routing): a round bite of the bit's diameter cut into each picked
    /// inside corner edge, or into the inside corners at picked planar faces (a pocket's floor, a
    /// plate's face a slot runs through), so that a square part seats where a round bit would
    /// leave a round. See `crate::dogbone`.
    Dogbone {
        /// Reference points on the inside corner edges (each re-finds the nearest edge).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<Position>,
        /// Points on planar faces whose inside corners, along the face's normal, are relieved.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FacePick>,
        #[walk(length = "Bit Diameter")]
        diameter: Expr,
        #[serde(default, skip_serializing_if = "crate::dogbone::DogboneStyle::is_normal")]
        style: crate::dogbone::DogboneStyle,
        /// Minimal style: how far short of the sharp corner the relief stops (default 5% of the
        /// bit diameter).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Gap")]
        gap: Option<Expr>,
        /// T-bone style: the wall the relief bites.
        #[serde(default, skip_serializing_if = "crate::dogbone::DogboneSide::is_longer")]
        side: crate::dogbone::DogboneSide,
        /// The largest corner angle relieved (default 90°).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Largest Angle")]
        max_angle: Option<Expr>,
        /// The bit's axis: picked edges not along it are skipped (default: any direction).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        along: Option<Dir>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    Box {
        /// The box's lowest corner, or its centre when `centred` is set.
        #[serde(with = "point_expr")]
        #[walk(placement)]
        corner: PointExpr,
        #[walk(length = "Length")]
        length: Expr,
        #[walk(length = "Width")]
        width: Expr,
        #[walk(length = "Height")]
        height: Expr,
        #[serde(default)]
        operation: Operation,
        /// Placed by its centre: `corner` is the centre, so a new length, width or height grows the box
        /// on both sides and it stays centred (#14487).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        centred: bool,
        /// The box turned about its `corner` point (the centre when `centred`) by this rotation
        /// (a [`Mat`] with no translation); `None` leaves it square to the component's axes.
        /// Moving or pasting the box into a component placed turned sets it, so the box keeps
        /// its place in the world.
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_box_turn")]
        turn: Option<crate::Mat>,
    },
    Cylinder {
        #[serde(with = "point_expr")]
        #[walk(placement)]
        base: PointExpr,
        /// From the bottom to the top: unitless expressions (#18822), so the cylinder turns as
        /// the parameters change; plain numbers for a fixed direction. Normalized when evaluated.
        #[serde(with = "point_expr", default = "z_axis_expr")]
        #[walk(direction)]
        axis: DirExpr,
        #[walk(length = "Radius")]
        radius: Expr,
        #[walk(length = "Height")]
        height: Expr,
        #[serde(default)]
        operation: Operation,
        /// Up to two straight edges of the face it stands on (#6380), as a Single hole's
        /// references: the base centre sits at each one's distance from its edge, in the face's
        /// plane, and follows the edges when the part changes. `base` keeps where it was placed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        references: Vec<HoleReference>,
    },
    Sphere {
        #[serde(with = "point_expr")]
        #[walk(placement)]
        center: PointExpr,
        #[walk(length = "Radius")]
        radius: Expr,
        #[serde(default)]
        operation: Operation,
    },
    Torus {
        #[serde(with = "point_expr")]
        #[walk(placement)]
        center: PointExpr,
        #[walk(length = "Major radius")]
        major: Expr,
        #[walk(length = "Minor radius")]
        minor: Expr,
        #[serde(default)]
        operation: Operation,
    },
    /// A cone or a truncated cone (#5641): the base circle's centre `base`, its `radius`, the
    /// radius of the top circle `height` along `axis` (`top_radius`, 0 for a full cone).
    Cone {
        #[serde(with = "point_expr")]
        #[walk(placement)]
        base: PointExpr,
        #[serde(with = "point_expr", default = "z_axis_expr")]
        #[walk(direction)]
        axis: DirExpr,
        #[walk(length = "Radius")]
        radius: Expr,
        #[walk(length = "Top radius")]
        top_radius: Expr,
        #[walk(length = "Height")]
        height: Expr,
        #[serde(default)]
        operation: Operation,
        /// Placed like a Cylinder (#24230): up to two straight edges of the face it stands on, or
        /// one round edge whose centre it takes, as a Single hole's references; `base` keeps where
        /// it was placed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        references: Vec<HoleReference>,
    },
    /// A wedge (#23228): the box `length` × `width` × `height` (along x, y, z) from `corner`, its
    /// face at y = `width` spanning x from `top_x_min` to `top_x_max` and z from `top_z_min` to
    /// `top_z_max` (measured from `corner`). A span past the box flares that face outward; a span
    /// of no length makes it an edge.
    Wedge {
        #[serde(with = "point_expr")]
        #[walk(placement)]
        corner: PointExpr,
        #[walk(length = "Length")]
        length: Expr,
        #[walk(length = "Width")]
        width: Expr,
        #[walk(length = "Height")]
        height: Expr,
        #[walk(length = "Top x min")]
        top_x_min: Expr,
        #[walk(length = "Top x max")]
        top_x_max: Expr,
        #[walk(length = "Top z min")]
        top_z_min: Expr,
        #[walk(length = "Top z max")]
        top_z_max: Expr,
        #[serde(default)]
        operation: Operation,
        /// The wedge turned about its `corner` by this rotation, as a box's `turn`: `None` leaves
        /// it square to the component's axes; moving or pasting it into a component placed turned
        /// sets it, so the wedge keeps its place in the world.
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_box_turn")]
        turn: Option<crate::Mat>,
    },
    Combine {
        target: BodyName,
        tools: Vec<BodyName>,
        /// Features whose live created bodies are dynamically resolved as tool bodies.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_features: Vec<FeatureId>,
        operation: Operation,
        #[serde(default)]
        keep_tools: bool,
        /// A cut only: how far each tool is grown along its faces' outward normals before it
        /// cuts (negative: shrunk), so the cut leaves a clearance round the tool (#3774). The
        /// tool bodies themselves are not changed. None, as older designs: the tools cut as
        /// they are.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Offset")]
        offset: Option<Expr>,
        /// With `offset`: what the grown tool's convex edges become.
        #[serde(default, skip_serializing_if = "OffsetEdges::is_sharp")]
        offset_edges: OffsetEdges,
        /// With `offset`: only the tool faces at these points move; the other faces, and tools
        /// with none of them, cut as they are. Empty: every face of every tool moves.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        offset_faces: Vec<FacePick>,
        /// With `offset_edges: round`: the radius the edges between moved faces are rounded with.
        /// None: the offset's size.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Offset radius")]
        offset_radius: Option<Expr>,
        /// Where the one tool goes against the target (#23542): assembly constraints between a
        /// reference on the tool and one on the target. The boolean uses a copy of the tool moved
        /// to where they put it; the tool body itself stays where it is. Empty, as older designs:
        /// the tool is combined where it is.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placement: Vec<CombineConstraint>,
    },
    /// Alternating rectangular cuts in the intersection of two crossing rectangular blocks.
    FingerJoint {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        features_first: bool,
        count: usize,
        #[walk(length = "Clearance")]
        clearance: Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        inverted: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Edge offset")]
        edge_offset: Option<Expr>,
    },
    /// Copies of other features' results, of bodies, or of components (rectangular, circular or
    /// along a path). The copied features are named by id (#1134). Component copies are named by
    /// component id; the occurrence ids they make are kept so a count change keeps survivors (#12116).
    Pattern {
        /// Optional template for copy names; the original keeps its name. The saved key
        /// differs from the feature's legacy list of pinned body names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_name_template: Option<String>,
        /// First copy index for {i}; omitted means 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_name_start: Option<u64>,
        features: Vec<FeatureId>,
        pattern: PatternKind,
        /// Copy what these picked faces of `faces_body` close in (a pocket, hole or boss),
        /// cutting or joining each copy into that body, instead of replaying features.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FacePick>,
        /// The body `faces` are on; `None`: the one nearest the first pick.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        faces_body: Option<BodyName>,
        /// Copy these bodies (as new bodies) instead of replaying features.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bodies: Vec<BodyName>,
        /// Where each of `bodies` is copied from: the occurrence path of the placement it was
        /// picked at, as a mirror's `placements` (the same body may be picked at several). The
        /// body is copied where that placement shows it, and its copies join the component that
        /// placement shows. Empty in older designs, and for bodies picked by their own name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placements: Vec<Vec<u64>>,
        /// Place these components again as occurrences (one per pattern matrix, beyond each
        /// component's first placement). Empty for a pattern of features or bodies.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        components: Vec<u64>,
        /// Occurrence ids this pattern of components made, in order: for each of `components`,
        /// one id per matrix. Kept across count changes so survivors keep their identity (#12116).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        occurrences: Vec<u64>,
        /// The placements this pattern of components copies from, for the components it does not
        /// copy from their first placement: at most one occurrence id per component, a root-level
        /// placement picked by its path. A component none of them places is copied from its first
        /// placement, as every component was before; so is every component of an older design.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        seeds: Vec<u64>,
        /// Join the bodies it copies from and their copies where they touch or overlap (#21625):
        /// a part made of one patterned sector is one body, whatever the count. Copies that touch
        /// nothing stay bodies of their own. Off: every copy is a body of its own, as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        join: bool,
        /// Blend the copies of a fillet or chamfer that cannot meet in one call, not one by one
        /// (#27889: 96 copies of a hole's round took 85 s), their rounds named after the edges they
        /// round. Written for every pattern made since. Missing in older designs, whose copies are
        /// blended one by one as they were, so the faces they made keep their names
        /// (`F<pattern>:face:<k>`, the face's place in the body, which a joint blend changes) and
        /// every saved pick of them finds the same face.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        blend_copies_together: bool,
    },
    /// Mirror copies of other features' results in a plane. The copied features are named by
    /// id (#1134).
    Mirror {
        features: Vec<FeatureId>,
        plane: PlaneRef,
        /// Mirror these bodies instead of replaying features.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bodies: Vec<BodyName>,
        /// Join each mirrored body with its original.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        combine: bool,
        /// Where each of `bodies` is mirrored from: the occurrence path of the placement it was
        /// picked at. The body is mirrored where that placement shows it, in the plane of the
        /// feature's own component, and its copy joins the body's component (or, when that is
        /// placed more than once, the innermost component around it placed once). Empty in older
        /// designs, which mirror the bodies' own geometry.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placements: Vec<Vec<u64>>,
    },
    /// A drilled hole (simple, counterbore or countersink) at a point, into the material.
    Hole {
        /// The hole's place on its face; for a hole at sketch points, the point it was first
        /// drilled at, unless it is drilled onto its face ([`SketchPoints::onto_face`]), which
        /// this picks.
        #[walk(pick_if = points.as_ref().is_none_or(|sp| sp.onto_face))]
        position: FacePick,
        /// The position as length expressions, when it was given that way (#1678): the hole is
        /// drilled where they evaluate, and follows the parameters. `position` keeps the point
        /// they gave when the hole was made.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_point_expr")]
        #[walk(placement)]
        at: Option<PointExpr>,
        /// Drilling direction (into the material).
        #[serde(with = "point_expr")]
        #[walk(direction)]
        direction: DirExpr,
        /// Measure depths from the given position without moving it to the surface.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_position: bool,
        /// A free position and its direction are stored in the feature's component frame.
        /// Positions picked on faces keep the frame of the picked body.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        position_in_component: bool,
        #[walk(length = "Diameter")]
        diameter: Expr,
        /// Depth to the shoulder; `None` = through all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Depth")]
        depth: Option<Expr>,
        #[serde(default)]
        hole: HoleKind,
        /// Drill at these sketch points instead (one hole each, perpendicular to the sketch, into the material: against the sketch normal, or along it when only that side has material);
        /// the holes follow the points when the sketch changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        points: Option<SketchPoints>,
        /// A tapped thread in the holes: its designation as the kernel's thread service reads it
        /// (`M6`, `1/4-20 UNC`, `G 1/4`, `Rc 1/2`), a thread of any series with an internal side
        /// ([`crate::tapped_thread`]). Cosmetic unless `modeled`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
        /// Follow the evaluated thread's tap drill instead of the saved initial diameter.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        auto_thread_diameter: bool,
        /// The size an older design's tapped hole was saved at, whose drill is its `diameter`: an
        /// older release's (its drill table's, or one typed that it accepted), which the thread
        /// service's drill and range may not be. The hole keeps that drill while its thread comes to
        /// this size; a drill left to the thread (`auto_thread_diameter`) is the service's for any
        /// other size. Only the format note sets it (`format/pending/thread-series.rs`); an edit that
        /// keeps the size and the drill keeps it (`timeline.redefine`, `timeline.edit`), one that
        /// gives another size or drill, or none, drops it, and a hole made now never has it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved_drill_for: Option<String>,
        /// Threaded depth from the cylindrical wall's entry; `None` = its full useful length.
        /// Independent of the drill depth and excluding the drill point and entry recess.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Thread depth")]
        thread_depth: Option<Expr>,
        /// The tapped thread's hand: right (the default) or left; never both.
        #[serde(default, skip_serializing_if = "crate::thread_forms::is_default")]
        hand: crate::thread_forms::ThreadHand,
        /// The tapped thread's tolerance class as written, one of the internal classes the thread
        /// service gives the thread, such as `6H` or `2B`, or `internal` for a G or Rp hole, the
        /// one tolerance its standard gives it with no class letter
        /// ([`crate::ScrewThread::check_tapped_class`]): what a drawing's callout adds to the
        /// thread. A drill given lies within its minor diameter limits, and a modelled thread is
        /// made at its middle. None: no class given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_class: Option<String>,
        /// The tapped thread cut into the wall (the groove between its teeth, as a modelled
        /// `solid.thread` cuts it) instead of only listed.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        modeled: bool,
        /// A modelled tapped thread's inner end, towards the bottom: it fades out over this
        /// length (ISO 3508's runout); none: it stops square, or clear of a blind hole's bottom.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ease_out: Option<ThreadRunout>,
        /// The modelled tapped thread of a design saved before modelled threads set their face to
        /// the thread's size keeps its face, the hole's wall, as drawn (as drilled), as it was
        /// made, until the hole is edited (`eval_thread.rs`). Only the format note sets it
        /// (`format/pending/thread-series.rs`); an edit drops it, and a hole made now never has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        face_as_drawn: bool,
        /// A modelled tapped thread saved before continuous flanks keeps its half-turn flank faces.
        /// Only the format note sets it; an edit keeps it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        half_turn_flanks: bool,
        /// A modelled tapped thread saved before such holes were drilled at the thread's size keeps
        /// its hole drilled at `diameter`, the thread then setting the wall to its size (#28931).
        /// Only the format note sets it; an edit keeps it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        drilled_then_sized: bool,
        /// To Object: drill down to the face (or point) here instead of `depth`. With `to_ref` it is
        /// only a point on the reference, so it names no face.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(pick_if = to_ref.is_none())]
        to: Option<FacePick>,
        /// To Object on a construction plane or point (#8527), found again on each evaluation so
        /// the hole follows it; `to` then holds a point on it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_ref: Option<ObjectRef>,
        /// Up to two straight edges of the face (#37): the hole's centre sits at each one's
        /// distance from its edge, measured in the face's plane, and follows the edges when the
        /// part changes. `position` keeps where it was placed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        references: Vec<HoleReference>,
        /// Holes at sketch points as older builds drilled them: a point inside a body moves back
        /// to the body's surface whatever plane the sketch lies on. Designs saved before #11538
        /// carry it, so their holes rebuild where they were; new holes leave it off, and Edit
        /// Hole keeps it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        old_surface_start: bool,
        /// A direction that leaves the face the hole starts on is mirrored into that face, as
        /// every hole did in designs saved before an explicit direction was kept. The format
        /// upgrade sets it on those holes so they drill as they did; new holes leave it off,
        /// drill where their direction says, and Edit Hole keeps it. The last release does not
        /// know the field: it mirrors every such direction, as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mirror_outward: bool,
        /// Where `depth` and a counterbore's `cb_depth` are measured from: the entry face (the
        /// default, as before) or the hole's `position` along its axis (#21556).
        #[serde(default, skip_serializing_if = "HoleMeasure::is_default")]
        measure_from: HoleMeasure,
        /// Press-in hardware this hole is the mounting hole of (#17752): a self-clinching nut,
        /// stud or standoff in a sheet. The hole is a plain through hole of the hardware's
        /// size; it has no `thread` of its own, the hardware has the thread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hardware: Option<Hardware>,
        /// A seat on the far side (#17908): a countersink or counterbore where the hole leaves
        /// the material for the last time along its axis. The hole must come out there: Through
        /// All, or a depth or To Object that ends on the far face. None: no far seat.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        far: Option<HoleSeat>,
        /// The bolt a clearance hole was made for (#17948): the size, fit and screw head
        /// `solid.hole` sized it from, so Edit Hole reopens it as a clearance hole and a new size
        /// sizes it again. A bolt written out (`M3`) is a record only: the hole is drilled from
        /// its `diameter` and `hole`, and a rebuild never changes them from this. Sizes the table
        /// or the head gave follow while their fields stand as they were given (#36051,
        /// [`HoleClearance`]): the hole the size a bolt given as a text parameter comes to now,
        /// and a recess the head sized grows by the allowance. None: a hole made from its numbers
        /// (every hole of an older design).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearance: Option<HoleClearance>,
        /// The least material the hole is to leave beside it, under it and between its own holes
        /// (#12378), measured on every rebuild: the feature warns when there is less. It never
        /// changes the hole. None: nothing is measured.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Least wall")]
        min_wall: Option<Expr>,
        /// A print allowance on the hole's diameter (#36051), a length expression, negative to drill
        /// it smaller: the hole is drilled at the size it has without it (its `diameter`, the ISO
        /// 273 size of a bolt given as a text parameter, or its thread's drill) plus the allowance,
        /// so one parameter can set every hole's allowance for a printer while each keeps its
        /// standard (its `clearance` record, its `thread`). A counterbore or countersink the screw
        /// head sized grows by it too ([`HoleClearance::head_diameter`]). Not with a modelled
        /// thread, which sets its own wall. None: none, as on every hole of an older design.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Allowance")]
        allowance: Option<Expr>,
    },
    /// A thread on a cylindrical face. Cosmetic by default (no geometry change; drawn and
    /// exported as an annotation); `modeled` cuts the groove between its teeth into the face,
    /// along a helix. The thread is its `series` and its `designation` as the kernel's thread
    /// service reads them (`M8`, `M8x1`, `1/4-20 UNC`, `Tr20x4`, `G 1/2`); with no designation,
    /// the size of the series that fits the face.
    Thread {
        face: FacePick,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        designation: Option<String>,
        /// Thread length from the end it starts at; `None` = full length (or `up_to`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Length")]
        length: Option<Expr>,
        /// How far from the end it starts at (`from`) the thread starts, leaving that much of the
        /// face plain; `length` and `up_to` are measured from there. `None` (or 0): at that end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Offset")]
        offset: Option<Expr>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        modeled: bool,
        /// Continuous flank faces for this feature. Missing in older designs: keep
        /// their half-turn faces and groove-before-chamfer order for saved references.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        continuous_flanks: bool,
        /// Chamfered ends (`tip`) cut as a Chamfer of the threaded rim cuts them, by its cone
        /// (`solidcraft_kernel::chamfer_end`). Missing in older designs: they keep the ring their
        /// thread cut its ends with, and so their faces and the names saved on them.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cone_tip: bool,
        /// A modelled thread's groove starts on the frame the face's cylinder was built on
        /// (`solidcraft_kernel::cylinder_start_at`): round the axis on its y axis, and along the
        /// axis at the end its own axis starts from. The frame moves and turns with the part
        /// (#16875). Only on the side of a Cylinder or of an extruded sketch circle, where the
        /// document knows how far round the frame's circle starts; on any other face the groove
        /// starts on the world axes, as without this. Missing in older designs: their groove starts where the thread's axis crossed
        /// with world X (world Y for an axis near X) points, as it was made.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        start_on_face: bool,
        /// A point near the end of the face the thread starts at; `None`: the face's only free
        /// end (no material past it), or the end the pick at `face` lies near.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Position>,
        /// Where the thread runs up to from the end it starts at, instead of a length.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        up_to: Option<ThreadLimit>,
        /// The thread's series, an item of the thread service's catalogue (`unc`, `trapezoidal`,
        /// `bspt_r`): `designation` names a thread of it, and a thread with no designation takes
        /// the size of it that fits the face. ISO metric coarse, the default, is not saved. An
        /// older design's `form` is read into it as it opens (`format/pending/thread-series.rs`).
        #[serde(default = "crate::thread_forms::default_series", skip_serializing_if = "crate::thread_forms::is_default_series")]
        series: crate::thread_forms::ThreadItem,
        /// The thread's tolerance class as written, one the thread service gives it on the face's
        /// side (`6g` or `2A` on a shaft, `6H` or `2B` in a hole, `internal` in a G or Rp hole,
        /// the one tolerance its standard gives it with no class letter): what a drawing's callout
        /// adds to the thread. A modelled thread is made at the middle of the class; a cosmetic
        /// one keeps its geometry. None: no class given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        #[serde(default, skip_serializing_if = "crate::thread_forms::is_default")]
        hand: crate::thread_forms::ThreadHand,
        /// Starts (1 to 8): the lead is starts × pitch (unless `designation` gives the lead).
        #[serde(default = "crate::thread_forms::one_start", skip_serializing_if = "crate::thread_forms::is_one_start")]
        starts: u32,
        /// The runout at the thread's inner end, the one away from where it starts (a groove
        /// that fades out); none: the groove stops square there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ease_out: Option<ThreadRunout>,
        /// A modelled internal thread runs down to a blind hole's bottom, its last turn trimmed at
        /// the plane of the bottom, instead of stopping clear of it (#22616): a printed part needs
        /// no room for a tap's lead. Missing in older designs, whose threads stop clear as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        to_bottom: bool,
        /// The chamfered ends at the thread's free ends, cosmetic or modelled: a shaft's tip (ISO
        /// 4753), a hole's countersunk entry.
        #[serde(default, skip_serializing_if = "crate::thread_forms::is_default")]
        tip: crate::thread_forms::ThreadTip,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Chamfer angle")]
        chamfer_angle: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Chamfer depth")]
        chamfer_depth: Option<Expr>,
        /// A modelled thread's clearance (#4087), radial, millimetres: its whole profile moved that
        /// far away from the material, so a printed bolt and nut fit; a hole's thread grows by it
        /// and a shaft's shrinks by it, pitch and flanks unchanged. `None` (or 0): the thread's
        /// own size, as every thread before it. Last of the walked inputs: input names are stored by
        /// position, so a build without this field still names the chamfer inputs right.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Clearance")]
        clearance: Option<Expr>,
        /// The buttress series: which way the steep flank of the screw's teeth faces.
        #[serde(default, skip_serializing_if = "crate::thread_forms::is_default")]
        steep_flank: crate::thread_forms::SteepFlank,
        /// Set on threads saved before holes were sized by their nominal diameter, whose size
        /// was left to the tap drill: a 12 mm hole stays M14 there. New threads leave it off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        old_auto_size: bool,
        /// A modelled thread of a design saved before modelled threads set their face to the
        /// thread's size keeps its face as drawn, as it was made, until the thread is edited
        /// (`eval_thread.rs`). Only the format note sets it (`format/pending/thread-series.rs`); an
        /// edit drops it (unlike `old_auto_size`, which an edit keeps), and a thread made now never
        /// has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        face_as_drawn: bool,
        /// A Thread of a design saved before threads saved their series, with no form and a
        /// designation that is a text parameter or expression, takes its series on each rebuild
        /// from the words its designation comes to then, as the last release read its thread from
        /// them ([`crate::thread_forms::formless_series`]: never a Unified one), until it is edited
        /// (`eval_thread.rs`); `series` is only where it starts. Only the format note sets it
        /// (`format/pending/thread-series.rs`); an edit saves the series the thread is built in and
        /// drops it, and a thread made now never has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        series_from_designation: bool,
        /// Other cylindrical faces threaded with the same options, in selection order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        additional_faces: Vec<FacePick>,
        /// The definition body for each selected face, primary first. Empty keeps legacy selection.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_bodies: Vec<BodyName>,
        /// Keep single-face replacement in the dialog while retaining the target body's identity.
        /// Missing on older body-qualified groups, which keep their multiple-face selection mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        single_face_selection: bool,
    },
    /// Ruled loft through profiles of several sketches, in order.
    Loft {
        sections: Vec<LoftSection>,
        #[serde(default)]
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
        /// Guide rails (one or two) the loft follows between its sections.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rails: Vec<SweepRail>,
        /// How the rails reshape the sections between.
        #[serde(default, skip_serializing_if = "RailFit::is_scale")]
        rail_fit: RailFit,
        /// A centerline the loft follows between its sections like a sweep along its path: one
        /// chain of lines and arcs of a sketch, crossing the plane of every section. The
        /// sections between stay square to it while the loft blends from one profile to the
        /// next (#20229; `format/pending/loft-centerline.rs`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        centerline: Option<SweepRail>,
        /// Points the walls join on every section (#16528), each one point a section in the
        /// order of `sections`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        connectors: Vec<LoftConnector>,
        /// How the loft leaves its first section and arrives at its last (#16528); none: as the
        /// loft without it.
        #[serde(default, skip_serializing_if = "loft_leave_is_plain")]
        leave: [Option<LoftEndLeave>; 2],
        /// How smoothly the loft meets the straight extrusion of its first and last section,
        /// square to the section's plane (#20545; `format/pending/loft-end-continuity.rs`): g0
        /// passes through the section, as lofts saved before it; g1 tangent, g2 curvature, g3
        /// change of curvature.
        #[serde(default = "loft_plain_continuity", skip_serializing_if = "loft_continuity_is_plain")]
        continuity: [Continuity; 2],
        /// Keep each section circle's start point where it was drawn from (Keep circle start
        /// points; `format/pending/loft-keep-circle-starts.rs`). Off, as lofts saved before it: a
        /// full circle after a full circle on a parallel section starts at the angle of the one
        /// before, so where a circle was drawn from does not twist the walls. On, a ruled loft
        /// between circles drawn a quarter turn apart is a hyperboloid.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_circle_starts: bool,
        /// Along three or more guide rails the walls lean beside a section that is not square to
        /// the loft, as designs saved before that was mended built them, so their result stays as
        /// it was (`format/pending/loft-rails-leaning.rs`). Off for a new loft, and after
        /// a redefine that changes what its shape is made from (its sections, rails, ends or
        /// connectors): the loft then meets every section and follows every rail.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        rails_leaning: bool,
        /// The sections are spaced by points on them (#33625), as every loft made since is, so where
        /// the loft lies does not change its shape. Off in a loft saved before: through arcs,
        /// ellipses or conics it is spaced as it was then, so its shape stays as it was
        /// (`format/pending/loft-measured-spacing.rs`), whatever an edit changes: only a loft made
        /// anew has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        measured_spacing: bool,
        /// An end above g0 between two circles leaves at speeds measured between points on them
        /// (#38055), as in every loft made since, so about one axis the loft is round. Off in a
        /// loft saved before: its speeds are its control points', which crease it at the quarters,
        /// so its shape stays as it was (`format/pending/loft-measured-ends.rs`), whatever an edit
        /// changes: only a loft made anew has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        measured_ends: bool,
    },
    /// Sweep profiles along a chain of sketch curves, or along a chain of a body's edges.
    Sweep {
        sketch: SketchId,
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        path_sketch: SketchId,
        /// The path as a chain of curves: each a curve of `path_sketch` (its id alone) or of the
        /// sketch saved with it (#16168).
        path: Vec<PathEntry>,
        /// The path on a body's edges, instead of the curves of `path_sketch` (#2216): the body
        /// and a point on each edge of the chain.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path_body: Option<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path_edges: Vec<Position>,
        /// How the profile turns along the path (default: perpendicular to it).
        #[serde(default, skip_serializing_if = "SweepOrientation::is_perpendicular")]
        orientation: SweepOrientation,
        /// Angle the profile turns about the path over its length.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Twist")]
        twist: Option<Expr>,
        /// The profile's scale at the end of the path (linear along its length).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Scale")]
        scale: Option<Expr>,
        /// Guide rails (one or two) the profile follows, instead of orientation, twist and scale.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rails: Vec<SweepRail>,
        /// How the rails reshape the profile.
        #[serde(default, skip_serializing_if = "RailFit::is_scale")]
        rail_fit: RailFit,
        #[serde(default)]
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
        /// Sweep each run of spans of one spline or ellipse (and of lines in one straight line)
        /// as one wall, as Extrude's walls are. Designs saved before keep a wall per segment, so
        /// their stored face names resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_curves: bool,
    },
    /// Hollow a body leaving walls of `thickness`, removing the faces at the given points.
    Shell {
        faces: Vec<FacePick>,
        #[walk(length = "Thickness")]
        thickness: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// inside (default) | outside | both (the wall straddles the faces).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        direction: String,
        /// Open the faces smoothly joined to the picked ones too.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tangent_chain: bool,
    },
    /// Raise a planar face of a body into a dome: a cap `height` high along the face's outward
    /// normal, its outline the face's own (#19532).
    Dome {
        face: FacePick,
        #[walk(length = "Height")]
        height: Expr,
        #[serde(default, skip_serializing_if = "DomeShape::is_elliptical")]
        shape: DomeShape,
        /// Cut the dome into the body instead (not built yet: refused).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Tilt faces (at the given points) about a neutral plane, leaning toward `pull`.
    Draft {
        faces: Vec<FacePick>,
        #[walk(angle = "Angle")]
        angle: Expr,
        neutral: PlaneRef,
        pull: Dir,
        /// Find the reflect lines on the picked rounds and fill out to the plane.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tangent: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Draft every wall of a body away from a parting plane, on both sides, with no face picking
    /// (#12626). Walls are planes along the plane's normal and cylinders and cones around it;
    /// planes across it and rounds whose axis lies in it (natural draft) are left alone; any other
    /// face is refused by name. A plane that misses the body is an error; one on a face of it (a
    /// flat-back pattern) drafts the whole body away from it. The faces are sorted on every
    /// rebuild.
    PartingDraft {
        plane: PlaneRef,
        #[walk(angle = "Angle")]
        angle: Expr,
        /// Opposite the recorded normal. Without a second angle both sides follow `angle`.
        #[walk(angle = "Angle 2")]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle2: Option<Expr>,
        #[serde(default, skip_serializing_if = "PartingMethod::is_enlarge")]
        method: PartingMethod,
        /// Split the part into two bodies at the parting plane, one for each side, instead of one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        split: bool,
        /// The parting plane's normal when the feature was made. The sides are named after it
        /// (`pos`, `neg`), so a plane picked again from its other side does not swap them.
        normal: Dir,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// Faces left exactly as drawn (Keep undrafted: a cored bore, a machined face), picks on
        /// the body's faces. A kept face that is tangent to a drafted wall is refused.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        exclude: Vec<FacePick>,
    },
    /// A construction plane (sketch placement, split tool).
    ConstructionPlane {
        plane: PlaneRef,
    },
    /// Split a body into the parts on either side of a plane, or of a face of a body (the face
    /// through `point`, its surface extended) when `tool` is set.
    Split {
        body: BodyName,
        plane: PlaneRef,
        /// A point in the target body's own frame. The piece at the point keeps the body's name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_name_at: Option<Position>,
        /// When set, partition the solid by these planes and retain the chosen piece.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plane_trim: Option<PlaneTrim>,
        // The tool face is picked (and named), so the split follows it (#11674).
        #[walk(picks_faces)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<FaceAt>,
        /// Use only the tool face's infinite plane, preserving the plane split's side order
        /// and section names. Otherwise use the face's extended surface and its sheet.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tool_plane: bool,
        /// With `tool`: what of the tool body cuts, its face extended (older designs), the
        /// picked faces as they are, or the whole body as it is (#9305).
        #[serde(default, skip_serializing_if = "SplitSheet::is_extended")]
        tool_sheet: SplitSheet,
        /// With `tool_sheet` `faces`: points on the tool body's other picked faces, named like
        /// `tool` so they follow the faces.
        #[walk(picks_faces)]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_faces: Vec<Position>,
        /// With `tool_sheet` `body`: more bodies that cut, each whole and as it is, after
        /// the tool's body (#13303). Each cuts the pieces it crosses.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_bodies: Vec<BodyName>,
        /// With `tool_sheet` `body`: upstream features whose live bodies cut alongside
        /// `tool` and `tool_bodies`, each whole and as it is.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_body_features: Vec<FeatureId>,
        /// Curves of this sketch as the tool (#1552), which follow the sketch: one straight line
        /// splits as the plane through it along the sketch's normal; any other curve, or the
        /// chain `line` and `curves` join into, is swept along the normal through the body, its
        /// open ends continued past it, and cuts as that sheet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<SketchId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<String>,
        /// More curves of `sketch`, joined end to end with `line` into one chain (#7492).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        curves: Vec<String>,
        /// With sketch curves: an open chain's ends run on along their tangents past the body (the
        /// default, and one straight line is its plane), or, false, the curves cut as drawn and are
        /// refused where they do not cut the body through.
        #[serde(default = "yes", skip_serializing_if = "is_yes")]
        extend: bool,
        /// With sketch curves: each run of spans of one spline or ellipse cuts as one face, as
        /// Surface Extrude's walls are, so each side holds one face where the curve cut it.
        /// Designs saved before cut with a face per span, so their stored face names resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_curves: bool,
        /// A solid of the body that the tool passes by comes out once. Missing in older designs,
        /// which have it once for each side of the cut, so what is built on either copy finds it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        passed_by_once: bool,
    },
    /// A construction axis (CONSTRUCT axes).
    ConstructionAxis {
        def: AxisDef,
        /// The axis points the other way from the way its definition gives it (#30164): what
        /// turns about it (a circular pattern, a plane at an angle) turns the other way. A
        /// revolve turns its own way, by its direction option, and stays as it was. Absent in
        /// older designs.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// A construction point (CONSTRUCT points).
    ConstructionPoint {
        def: PointDef,
    },
    /// Split faces (at the given points) where a tool meets them, the solid unchanged: a plane,
    /// a face of a body (`tool`, its surface extended), a sketch's curves (`sketch`, swept
    /// along its normal) or a sketch's 3D curves (`wires`, swept along `direction` or the
    /// faces' normal at each curve). The pieces are named after the face (`#k`).
    SplitFace {
        faces: Vec<FacePick>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// One body per face pick, used for a split across several bodies.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        face_bodies: Vec<BodyName>,
        plane: PlaneRef,
        // The tool face is picked (and named), so the split follows it (#38548).
        #[walk(picks_faces)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<FaceAt>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<SketchId>,
        /// With `sketch`: its curves joined end to end first, so a closed loop cuts along itself
        /// only. Off (each curve on its own, an open one extended past its ends) in older designs.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        loops: bool,
        /// With `sketch`: the ids of its 3D curves that split, each on its own (an open one
        /// extended past its ends along its end tangents), instead of its planar curves. Empty
        /// (as in older designs): the planar curves, or every 3D curve of a sketch that has no
        /// planar curves.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        wires: Vec<String>,
        /// With `sketch`: the direction the curves are swept along. None (as in older designs):
        /// a planar curve along the sketch's normal, a 3D curve along the mean normal of the
        /// faces at it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<Dir>,
        /// With `sketch`, each curve on its own (no `loops`, no `wires`): its splines, ellipses
        /// and conics split along the polylines they are drawn with. Only designs saved before
        /// curves split as their exact shapes set it, so they rebuild as they were saved; new
        /// splits leave it off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        drawn_polylines: bool,
        /// With `sketch`: each spline cuts flat faces as one edge where it can, not one per
        /// span. Off in designs saved before this, so that what is built on a span's edge or
        /// face still finds it; new splits turn it on, and an edit keeps what the split had.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_curves: bool,
        /// With 3D curves and no `direction`: a closed curve lying on the faces cuts them
        /// everywhere its sweep meets them (the far side of a cylinder too), not along itself
        /// only. Only designs saved before that set it, so they rebuild as they were saved; new
        /// splits leave it off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        swept_through: bool,
    },
    /// Scale bodies about a point (uniform, or per axis).
    Scale {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
        /// The fixed point it scales about when `about` is not given (the design origin in
        /// designs saved before `about`).
        #[serde(default)]
        origin: Position,
        /// What it scales about, found again on each evaluation: the bodies' centre or a pick.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<ScaleAbout>,
        #[walk(unitless = "Scale factor")]
        factor: Expr,
        /// Per-axis factors instead of `factor`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = ["X scale", "Y scale", "Z scale"])]
        factors: Option<[Expr; 3]>,
        /// With `factors`: the X, Y and Z they scale along, turned by this rotation, as a box's
        /// `turn`. `None` (as in older designs) scales along the component's own axes. Moving or
        /// pasting the bodies into a component placed turned sets it, so they keep their shape
        /// and their place in the world.
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_box_turn")]
        turn: Option<crate::Mat>,
        /// A design saved before scaled bodies dropped their thread records keeps them: the scaled
        /// body still carries the records it had. Off in a Scale made now, which drops them and
        /// warns. Set by the format step of `scale-drops-thread-records`, and never by a command.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keeps_thread_records: bool,
    },
    /// Move planar faces (at the given points) along their normals; the body keeps its shape.
    OffsetFace {
        faces: Vec<FacePick>,
        #[walk(length = "Distance")]
        distance: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Rotate one face's supporting surface about its pivot, then translate it and retrim its neighbours.
    TransformFace {
        face: FacePick,
        body: BodyName,
        #[walk(length = ["X distance", "Y distance", "Z distance"])]
        translate: [Expr; 3],
        rotate_axis: Dir,
        /// Without an explicit pivot, turn about the resolved face pick.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_point_expr")]
        #[walk(placement)]
        origin: Option<PointExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
    },
    /// Remove faces (at the given points) and heal the gap from the neighbouring planes, as when
    /// a fillet, chamfer, hole or boss is taken off. A picked face brings the rest of its surface
    /// (both halves of a hole's wall).
    DeleteFace {
        faces: Vec<FacePick>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// Close the gap by extending the neighbouring faces (the default); `false` leaves it
        /// open, the faces left a surface body.
        #[serde(default = "yes", skip_serializing_if = "is_yes")]
        heal: bool,
        /// Where the healer refuses the pick, also delete the faces a larger selection that heals
        /// needs (`kernel::delete_faces_grown`). Off in a feature saved without it, so a Delete
        /// Face in error in an old design does not start removing faces after an update.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        grow: bool,
    },
    /// A box around bodies, grown by a margin.
    BoundingSolid {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
        /// Bound every body placed inside the feature's own component instead of `bodies`: its
        /// subcomponents' at any depth and each of their placements, where they stand in its
        /// frame. The box is that component's envelope: it moves with the component, and stands
        /// in for its contents where a check is asked to use envelopes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        contents: bool,
        #[serde(default = "zero_expr")]
        #[walk(length = "Margin")]
        margin: Expr,
        /// A margin for each side instead of `margin`: -X, +X, -Y, +Y, -Z, +Z. A negative one sets
        /// that side into the bodies.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = ["-X margin", "+X margin", "-Y margin", "+Y margin", "-Z margin", "+Z margin"])]
        margins: Option<[Expr; 6]>,
        /// Bound the bodies where their parts stand, seen from the feature's component, each
        /// further placement in `bodies` (`Block (Part:2)`) where it stands. Off in a feature
        /// saved without it: its box is around the bodies as their own components have them, so a
        /// box in an old design stays where it was.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        placed: bool,
    },
    /// A tube along a chain of sketch curves, or along a chain of a body's edges (solid, or
    /// hollow with a wall thickness).
    Pipe {
        path_sketch: SketchId,
        path: Vec<String>,
        /// The path on a body's edges, instead of the curves of `path_sketch` (#16084): the body
        /// and a point on each edge of the chain.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path_body: Option<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path_edges: Vec<Position>,
        #[walk(length = "Diameter")]
        diameter: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Wall")]
        wall: Option<Expr>,
        #[serde(default)]
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
    },
    /// A solid sweep: everything a tool body passes through as it is carried along a path of
    /// sketch curves, slid, turned about an axis or screwed along one (its swept volume), made a
    /// new body, joined or cut like other features: a cutter's groove, a thread cut by a form
    /// tool. The tool body itself is left as it is. The kernel builds it exactly or refuses by
    /// name (`solidcraft_kernel::swept_volume`, `swept_volume_along`); along a path, one that
    /// comes back within the tool's size of itself is refused, never built through itself.
    SolidSweep {
        /// The body carried.
        tool: BodyName,
        /// How it is carried.
        #[serde(default)]
        motion: SolidSweepMotion,
        /// Path: the sketch whose curves the tool's points follow, without turning.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path_sketch: Option<SketchId>,
        /// Path: the curves, end to end.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path: Vec<String>,
        /// Slide: the direction; turn and screw: the axis's direction. Unitless expressions,
        /// normalized when evaluated.
        #[serde(with = "point_expr", default = "z_axis_expr")]
        #[walk(direction)]
        axis: DirExpr,
        /// Turn and screw: a point on the axis.
        #[serde(with = "point_expr", default = "origin_point_expr")]
        #[walk(placement)]
        origin: PointExpr,
        /// Slide: how far.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Distance")]
        distance: Option<Expr>,
        /// Turn and screw: the turn, right-handed about the axis.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        /// Screw: the rise along the axis per whole turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Pitch")]
        pitch: Option<Expr>,
        #[serde(default)]
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
    },
    /// A cable's body along a saved cable route (#3719): the route's outside diameter swept
    /// along the cable where the parts are placed now. A route that holds its cable's lengths
    /// lays the cable as the least-bending curve of those lengths through its anchors
    /// (`solidcraft_feature_route::shape`); one without lays it along its anchors, rounding the
    /// corners it may round. It reads every anchor's placement, so it rebuilds when a joint
    /// moves a part the route is tied to. Only the root's timeline holds one: the route's
    /// anchors are placements from the root.
    CableBody {
        /// The route's id ([`crate::routes::CableRoute::id`]).
        route: u64,
        /// The bend radius, in mm, at which the body rounds the corners a route without lengths
        /// turns at and does not round itself; smaller where a corner's arc does not fit its
        /// spans, with a warning. The route is not changed. `None` (older designs): such a
        /// corner is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        corner_radius: Option<f64>,
    },
    /// A separate fabrication plate attached to two planar support faces.
    FrameGusset {
        supports: Vec<crate::gusset::Support>,
        #[walk(length = "First Leg")]
        leg1: Expr,
        #[walk(length = "Second Leg")]
        leg2: Expr,
        #[walk(length = "Thickness")]
        thickness: Expr,
        #[walk(length = "Corner Relief")]
        relief: Expr,
        #[walk(length = "Outer Tip Clip")]
        clip: Expr,
        #[walk(length = "Joint Offset")]
        offset: Expr,
        placement: crate::gusset::Placement,
    },
    /// Plates over the frame members meeting at each joint (#21885), on the picked face's side
    /// (and under them with both sides), with packers under members that stop short of a plate.
    FrameJointPlate {
        joints: Vec<crate::joint_plate::Joint>,
        #[walk(length = "Reach")]
        reach: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fit_holes: Option<u32>,
        edges: crate::joint_plate::Edges,
        #[walk(length = "Thickness")]
        thickness: Expr,
        sides: crate::joint_plate::Sides,
        #[walk(length = "Corner Cut-back")]
        cutback: Expr,
        #[walk(length = "Edge Set-back")]
        setback: Expr,
        lines: crate::joint_plate::Lines,
        pattern: crate::joint_plate::Pattern,
        #[walk(length = "Plate hole diameter")]
        hole_diameter: Expr,
        #[walk(length = "Edge Distance")]
        edge_distance: Expr,
        #[walk(length = "Pitch")]
        pitch: Expr,
        #[walk(length = "Gauge")]
        gauge: Expr,
        #[walk(length = "End Clearance")]
        end_clearance: Expr,
        /// What goes through the holes; a plate saved before fixings holds bolts.
        #[serde(default, skip_serializing_if = "crate::joint_plate::Fixing::is_bolt")]
        fixing: crate::joint_plate::Fixing,
        /// A setscrew's thread ("M12") without a rule set; with one, the thread is its bolt.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
        /// How deep a wood screw's pilot goes into the timber from each plated side.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Pilot Depth")]
        pilot_depth: Option<Expr>,
        /// A wood screw's pilot diameter without a rule set.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Pilot Diameter")]
        pilot_diameter: Option<Expr>,
        /// The rule set the plate follows; none checks geometry only.
        /// Boxed: the snapshot is large and would bloat every `FeatureKind`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rules: Option<Box<crate::joint_rules::Use>>,
        /// The welds and edges; a plate saved before welds has square edges and no chamfers.
        #[serde(default, skip_serializing_if = "crate::joint_plate::Weld::is_default")]
        weld: crate::joint_plate::Weld,
        /// The chamfer round the holes' outer edges; 0: none.
        #[serde(default = "crate::joint_plate::no_chamfer", skip_serializing_if = "crate::joint_plate::is_no_chamfer")]
        #[walk(length = "Hole Chamfer")]
        hole_chamfer: Expr,
        // Last: an input's parameter name is kept by its place, and these came after the others.
        /// Corners sharper than this angle are cut back by `sharp_corner_cutback`; 0: disabled.
        #[serde(default = "crate::joint_plate::no_sharp_angle", skip_serializing_if = "crate::joint_plate::is_no_sharp_angle")]
        #[walk(angle = "Sharp corner < Angle")]
        sharp_corner_angle: Expr,
        /// Cut-back applied to corners sharper than `sharp_corner_angle`; 0: none.
        #[serde(default = "crate::joint_plate::no_chamfer", skip_serializing_if = "crate::joint_plate::is_no_chamfer")]
        #[walk(length = "Sharp corner Cut-back")]
        sharp_corner_cutback: Expr,
        /// Hole diameter cut into the frame members (bolts and rivets); omitted matches `hole_diameter`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Member hole diameter")]
        member_hole_diameter: Option<Expr>,
    },
    /// Plates closing open ends of frame members (#4003), one body per end, each the outside of
    /// the member's profile, optionally set in from its edge.
    FrameEndCap {
        ends: Vec<crate::end_cap::End>,
        #[walk(length = "Thickness")]
        thickness: Expr,
        /// The inset from the outline's edge as a length, or `ratio` of the thickness; neither:
        /// flush with the outside of the profile.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Inset")]
        offset: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Inset Ratio")]
        ratio: Option<Expr>,
        #[walk(length = "Corner Chamfer")]
        chamfer: Expr,
        #[serde(default)]
        direction: crate::end_cap::Direction,
    },
    /// An Endplate Connector: one end plate type (`mark`, `EP-n`) fitted to many frame member
    /// ends of one variant, each end getting an end plate and, with `face`, a face plate, both
    /// drilled with the shared `holes`.
    FrameEndPlate {
        mark: String,
        variant: crate::end_plate::Variant,
        ends: Vec<crate::end_plate::End>,
        plate: crate::end_plate::Plate,
        holes: Vec<crate::end_plate::Hole>,
        #[walk(length = "Bolt")]
        bolt: Expr,
        /// The end plate's slot length, centre to centre; 0 = round holes.
        #[walk(length = "Slot")]
        slot: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<crate::end_plate::FacePlate>,
        /// Holes through the member face each end plate bolts to; never set with `face`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mating: Option<crate::end_plate::Mating>,
        #[serde(default)]
        direction: crate::end_cap::Direction,
    },
    /// Turns one frame member about its own line, and may move it square to that line: the step's `angle` is added to the member's own
    /// `angle` for that line, about the centre of the profile (`eval_frame::member_turns`, the
    /// latest active step winning); the member is rebuilt turned.
    FrameMemberTurn {
        member: crate::end_cap::Member,
        #[walk(angle = "Angle")]
        angle: Expr,
        /// How far the member stands from where the Frame Member laid it, along its profile's x and y as they lie
        /// before this turn, so another angle turns it about where it stands. None: not moved.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Move Across")]
        move_across: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Move Up")]
        move_up: Option<Expr>,
    },
    /// Structural members (#4003): one body per selected line, arc or pair of points,
    /// or one continuous tangent sketch path. Ordinary straight members retain corner processing.
    FrameMember {
        /// The frame sketch; none: a Frame Member of pairs only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path_sketch: Option<SketchId>,
        /// The lines, by curve id; none: every straight line drawn in the sketch (not
        /// construction, not projected or otherwise linked, not of no length).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<String>,
        /// The explicitly selected curves form one open, tangent line/arc chain, in selection
        /// order. Otherwise each selected curve makes a separate member.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        continuous: bool,
        profile: crate::frame::MemberProfile,
        /// The profile point that sits on the line.
        #[serde(default, skip_serializing_if = "crate::frame::Anchor::is_origin")]
        anchor: crate::frame::Anchor,
        /// The profile point that sits on each line, [x, y] from the profile's own origin
        /// (`frame::Profile::origin`). Some: takes precedence over `anchor`; it stays on the line
        /// when the profile's size changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locate: Option<[f64; 2]>,
        /// How far the profile is moved from its `anchor`, [a, b] along its own axes as drawn
        /// (mirrored when the member is). Measured from the anchor at every rebuild, so the member
        /// keeps its place when the profile's size changes. `locate` goes before it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<[f64; 2]>,
        /// How two members ending at one point are cut (default none: ends square to their lines).
        #[serde(default, skip_serializing_if = "crate::frame::CornerType::is_none")]
        corner: crate::frame::CornerType,
        /// With a butt: the other member runs through.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// Free ends are fitted to the tubes of earlier Frame Members.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fit_ends: bool,
        /// Coped (#17854): under every type but None, each butt joint's butting tube is cut to the other tube's real
        /// shape (its outline, radii kept, hole filled); mitres stay mitres.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        coped: bool,
        /// Corners, crossings and overlaps finished their own way, each named by its members in order (the first runs
        /// through, or stays whole).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        corners: Vec<crate::frame::CornerOverride>,
        /// The weld gap (#17854) left at every welded end: each mitre, butting end and fitted end stands this far off
        /// the member it meets; through members are never shortened. None: 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Gap")]
        gap: Option<Expr>,
        /// How far the profile turns about the line (see `frame::member_axes`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Rotation")]
        angle: Option<Expr>,
        /// The profile mirrored across its y axis (before it turns).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mirror: bool,
        /// The world axis the profile's y takes as up (see `frame::member_axes`); world +Z when
        /// not saved.
        #[serde(default, skip_serializing_if = "crate::frame::UpAxis::is_z")]
        up: crate::frame::UpAxis,
        /// What members without a name of their own are named after (`Rail`, `Rail (2)`...); none:
        /// the profile's description (`Rect Tube 40x40x3`) or the profile sketch's name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_name: Option<String>,
        /// Each member's body name, by its line's id, so a member keeps its name when other lines
        /// come and go (`frame::member_names`).
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        names: std::collections::BTreeMap<String, String>,
        /// Members between two points, after the lines' members, each found again on every
        /// evaluation.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pairs: Vec<crate::frame::MemberPair>,
        /// The number the next new pair's id takes (`pair<N>`; 0: 1), so a removed pair's id is
        /// never given again.
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        next_pair: u32,
        /// Two or more groups of lines, each placed its own way (`frame::MemberGroup`); then they
        /// stand in for `lines`, `anchor`, `locate`, `angle`, `mirror` and `body_name`, which stay
        /// unset. None: those fields are the feature's one group (`frame::member_groups`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        groups: Vec<crate::frame::MemberGroup>,
        /// Each member's own turn about its line, in degrees, by its line's (or pair's) id: the member is turned further
        /// about the centre of its profile's box, as a Rotate step turns it (so it stays where it is), not about the
        /// anchor as the group's `angle` turns it; its orientation adds to the group's. `placed_profile` adds it to
        /// the Rotate steps' turn ([`crate::frame::member_turns`]). Straight stock only. A member without one is not
        /// turned further; an id no longer in the frame is passed over.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        turns: std::collections::BTreeMap<String, f64>,
    },
    /// Trim or extend frame members (#4003) to other members (butt joints), planes or planar
    /// faces: each member's end that meets a target is rebuilt flat against it, `gap` short of
    /// it. The member keeps its body and name.
    FrameTrim {
        members: Vec<crate::frame::TrimMemberRef>,
        to: Vec<crate::frame::TrimTarget>,
        /// Which end of each member moves (default: the end nearer the target).
        #[serde(default, skip_serializing_if = "crate::frame::TrimEnd::is_auto")]
        end: crate::frame::TrimEnd,
        /// The weld gap between a member's end and its target (default 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Gap")]
        gap: Option<Expr>,
    },
    /// Cope a round tube against the outside envelopes of straight mating round members.
    FrameCope {
        member: BodyName,
        tools: Vec<BodyName>,
        end: crate::frame_cope::End,
    },
    /// A separate mounting or end plate, centred on a persistently identified planar face.
    FramePlate {
        plane: PlaneRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        member: Option<crate::frame::PlateMember>,
        shape: crate::frame::PlateShape,
        holes: crate::frame::PlateHoles,
        #[walk(length = "Thickness")]
        thickness: Expr,
        #[walk(length = "Offset")]
        offset: Expr,
        #[walk(length = "X Offset")]
        x_offset: Expr,
        #[walk(length = "Y Offset")]
        y_offset: Expr,
        #[walk(angle = "Rotation")]
        angle: Expr,
    },
    /// Raise or sink profiles on a planar face, or wrap them on a selected cylindrical wall.
    Emboss {
        sketch: SketchId,
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        #[walk(length = "Depth")]
        depth: Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        deboss: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<EmbossFace>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
        /// A shift of the picked profiles along the sketch's x before they are laid on the face
        /// (#20386); the sketch is not changed. `None`: no shift.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Offset X")]
        offset_x: Option<Expr>,
        /// The same along the sketch's y.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Offset Y")]
        offset_y: Option<Expr>,
        /// A turn of the picked profiles, counter-clockwise in the sketch, about the middle of
        /// their bounds; the offsets are not turned with them. `None`: no turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
    },
    /// A thin wall from open sketch curves: `thickness` across the sketch plane, filling from
    /// the curves toward the body (to the next face, or `depth`), or with `normal` along the
    /// sketch normal. A web makes one per curve.
    Rib {
        /// Keep fitted walls separate from the solids that limit them.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new_body: bool,
        sketch: SketchId,
        curves: Vec<String>,
        #[walk(length = "Thickness")]
        thickness: Expr,
        /// Depth from the curves; `None` = to the next face of the body.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Depth")]
        depth: Option<Expr>,
        /// Radius where the sides of each wall meet the part. Zero or omitted keeps the root sharp.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Root fillet")]
        fillet: Option<Expr>,
        /// Draft both wall faces. A positive angle narrows the wall along the pull.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Draft angle")]
        draft: Option<Expr>,
        /// The draft pull direction. By default the pull points back from the part toward the sketch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<Dir>,
        /// Where the drafted wall has its `thickness`. Ribs saved before this option have it at the
        /// sketch (#36517).
        #[serde(default, skip_serializing_if = "RibThicknessAt::is_sketch")]
        thickness_at: RibThicknessAt,
        /// Fill toward the other side of the curves.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// Web: each curve is its own wall.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        web: bool,
        /// Grow the wall along the sketch normal (thickness across the curves, in the sketch
        /// plane) instead of across the plane from the curves.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        normal: bool,
        /// A directed straight wall. Absent for the original In plane and Normal modes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        growth: Option<RibGrowth>,
        /// Run the curves' open ends on in their own direction until they meet the body, so the
        /// wall reaches the face beyond them. Ribs saved before this option have none and end
        /// where their curves end (#13019).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extend: bool,
        #[serde(default, skip_serializing_if = "RibEndMode::is_auto")]
        start_mode: RibEndMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Start offset")]
        start_offset: Option<Expr>,
        #[serde(default, skip_serializing_if = "RibEndMode::is_auto")]
        end_mode: RibEndMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "End offset")]
        end_offset: Option<Expr>,
        /// The wall's side along its curves follows them exactly, one face per spline or
        /// ellipse, as Extrude's walls do; with a depth that the body does not cut short, so
        /// does the far side. A rib along the normal: both its sides are the curves' exact
        /// offsets, as a thin Extrude's are. Ribs saved before keep a face per sample, so their
        /// stored face names resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_curves: bool,
        /// Grow the wall to both sides of the curves (across the plane: on both sides in the
        /// sketch plane; along the normal: on both sides of the sketch plane), each to the next
        /// face or `depth`. Ribs saved before this option grow to one side (#22902).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        symmetric: bool,
        /// Which side of the sketch curve (with `normal`) or sketch plane (across the plane) the
        /// wall's thickness sits on: centred (default), side 1 (`0..+t`), or side 2 (`-t..0`)
        /// (#31936). Ribs saved before this option omit it and stay centred.
        #[serde(default, skip_serializing_if = "RibThicknessSide::is_center")]
        thickness_side: RibThicknessSide,
        /// A mirrored or patterned copy of a one-sided wall along the normal grows to the side
        /// of the sketch the rib's own wall took, carried to the copy. Ribs saved before this
        /// decide again at each copy (#37240).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        copies_keep_side: bool,
    },
    /// Move planar faces (at the given points) onto a target plane parallel to them.
    ReplaceFace {
        faces: Vec<FacePick>,
        target: PlaneRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Move bodies so that `from` lands on `to` (and, with normals, the faces meet face to face).
    Align {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
        from: Position,
        to: Position,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_normal: Option<Dir>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_normal: Option<Dir>,
        /// Normals the same way instead of facing each other.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// With `flip`, a side that faces no way against a plane or a frame only moves, as before
        /// #21331, instead of turning half round to face along it. Set on designs saved before then.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip_moves_only: bool,
        /// Two round sides, one a side face (a pin's or a hole's wall): the bodies come onto the
        /// target's axis and keep their place along it, turning the least way (`flip` turns them
        /// over). Aligns saved before have none: the picked rims meet.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        coaxial: bool,
        /// A plane the bodies move with (an origin or construction plane): its origin and normal
        /// are the `from` point and normal, worked out again whenever the plane moves.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_plane: Option<PlaneRef>,
        /// A plane the bodies move onto: after turning to meet it (when `from` has a normal) the
        /// `from` point is brought onto the plane along its normal, so the plane may move and the
        /// bodies follow. Replaces `to`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_plane: Option<PlaneRef>,
        /// Chosen world directions for a point move, or six source-local switches
        /// (translations then turns in X/Y/Z order) for matching complete frames.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axes: Option<AlignAxes>,
        /// A frame on the bodies (#6257), found again on every evaluation: its origin and z are
        /// the `from` point and normal. Replaces `from`, `from_normal` and `from_plane`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_frame: Option<AlignFrame>,
        /// A frame the bodies move onto, found again on every evaluation, so they follow it when
        /// it moves. Replaces `to`, `to_normal` and `to_plane`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_frame: Option<AlignFrame>,
        /// A turn about the target's direction (its frame's z, face normal or plane normal),
        /// through where `from` lands, after the move.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
    },
    /// A cell grid (#14044): the cells of one shape that fill the closed profiles of a sketch (an
    /// outer loop is the field, a loop inside it a keep-out), cut from the targets `depth` deep
    /// (or through all) along the sketch normal, or with `mode: raised` standing `depth` high
    /// from the sketch plane and joined to the targets. The cells are planned by solidcore
    /// (`solidcraft_feature_cell_grid::route::plan_cell_grid`) and cut in one boolean.
    CellGrid {
        /// Feature id of the sketch.
        sketch: SketchId,
        /// Which of the sketch's profiles hold the field and its keep-outs.
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        #[serde(default)]
        mode: CellGridMode,
        #[serde(default = "default_cell_shape")]
        shape: solidcraft_feature_cell_grid::data::CellShape,
        /// Sides of a polygon cell.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Sides")]
        sides: Option<Expr>,
        /// The centres' grid for circles and polygons.
        #[serde(default = "default_cell_dot_grid")]
        dot_grid: solidcraft_feature_cell_grid::data::DotGrid,
        /// A cell's inscribed diameter. Not used by a sketched cell (`cell_sketch`), which has
        /// its own outline and is laid out by `pitch_x` and `pitch_y`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Cell size")]
        size: Option<Expr>,
        /// The sketch holding the cell, with exactly one closed profile (#21722): the cells are
        /// that profile repeated on a lattice, instead of one of the built-in `shape`s (which is
        /// then not used). Saved by designs of a newer format.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cell_sketch: Option<SketchId>,
        /// A sketched cell's distance between origins along a row.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Pitch X")]
        pitch_x: Option<Expr>,
        /// A sketched cell's distance between rows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Pitch Y")]
        pitch_y: Option<Expr>,
        /// How far each row shifts along the row, as a fraction of `pitch_x` (0 to 1; default 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Stagger")]
        stagger: Option<Expr>,
        /// A sketched cell's turn about its own origin, apart from the grid's `angle`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Cell angle")]
        cell_angle: Option<Expr>,
        /// Mirror every other sketched cell (those with `i + j` odd).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// A sketched cell's origin in its sketch's own coordinates (default: the profile's
        /// centroid); both or neither.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Cell origin X")]
        cell_origin_x: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Cell origin Y")]
        cell_origin_y: Option<Expr>,
        /// The wall between neighbouring cells.
        #[walk(length = "Web")]
        web: Expr,
        /// The grid's rotation about the anchor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        /// A cell centre sits at this point, projected onto the sketch plane (default: the sketch's
        /// origin).
        #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_point_expr")]
        #[walk(placement)]
        anchor: Option<PointExpr>,
        /// What happens to a cell the field's edge crosses.
        #[serde(default = "default_cell_clip")]
        clip: solidcraft_feature_cell_grid::data::Clip,
        /// What happens to a cell a keep-out's edge crosses (default: the same as `clip`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keepout_clip: Option<solidcraft_feature_cell_grid::data::Clip>,
        /// With `clip: snap`, how many lattice lines further in each straight field edge moves
        /// after it snaps (default 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "SnapInset")]
        snap_inset: Option<Expr>,
        /// Which pseudo-random pattern a voronoi grid uses: a whole number (default 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Seed")]
        seed: Option<Expr>,
        /// How far a voronoi cell's centre moves, 0 to 1 (0: the hexagonal grid's centres, 1: moved
        /// as far as they can be; default: the kernel's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Irregularity")]
        irregularity: Option<Expr>,
        /// Rounds each corner of a voronoi cell with this radius (default 0: sharp corners).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Corner radius")]
        corner_radius: Option<Expr>,
        /// The least clearance from a cell to every edge of the field and its keep-outs, with
        /// `clip: whole` (default 0: a cell may touch an edge).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Margin")]
        margin: Option<Expr>,
        /// How deep the cells go. Unused with `through_all`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Depth")]
        depth: Option<Expr>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        through_all: bool,
        #[serde(default)]
        direction: Direction,
        /// Target body names (empty = the feature's participants, else all bodies of its component).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
    },
    /// A living hinge (#17484): rows of staggered slots cut through a plate inside a sketch's
    /// closed profiles (an outer loop is the area, a loop inside it a keep-out), so the plate can
    /// bend there. The slots are planned by
    /// `solidcraft_feature_cell_grid::route::plan_living_hinge` and cut in one
    /// boolean.
    LivingHinge {
        /// Feature id of the sketch.
        sketch: SketchId,
        /// Which of the sketch's profiles hold the area and its keep-outs.
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        /// A slot's length, tip to tip.
        #[walk(length = "Slot length")]
        slot_length: Expr,
        /// The material between two slots in one row.
        #[walk(length = "Bridge")]
        bridge: Expr,
        /// Centre line to centre line between rows.
        #[walk(length = "Row spacing")]
        row_spacing: Expr,
        /// The cut's width (default 0.2 mm).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Slot width")]
        slot_width: Option<Expr>,
        /// The slots' direction, the bend axis (default 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        /// A slot of row 0 is centred here, projected onto the sketch plane (default: centred).
        #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_point_expr")]
        #[walk(placement)]
        anchor: Option<PointExpr>,
        /// Slots the edges cross.
        #[serde(default = "default_hinge_clip")]
        clip: solidcraft_feature_cell_grid::living_hinge::data::HingeClip,
        /// The least material between a slot's end and an edge (default 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Margin")]
        margin: Option<Expr>,
        /// The plate, as resolved when the feature was made.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        /// Upstream features whose live created bodies are targeted dynamically alongside `targets`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
    },
    /// Tab and Slot (#17422): tabs on the tab plates' edges where they meet the slot plates, and
    /// matching slots cut through the slot plates, planned by solidcore
    /// (`solidcore_ops::tab_slot`). Nothing measured from the model is stored: thicknesses,
    /// contacts and stretches are read again at every rebuild.
    TabSlot {
        /// The plates that get tabs.
        tab_plates: Vec<PlatePick>,
        /// Upstream features whose live created bodies are dynamically resolved as tab plates.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tab_plate_features: Vec<FeatureId>,
        /// The plates that get slots.
        slot_plates: Vec<PlatePick>,
        /// Upstream features whose live created bodies are dynamically resolved as slot plates.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        slot_plate_features: Vec<FeatureId>,
        /// The sheet metal route's inputs (not built yet; see [`SheetPick`]). The plate route
        /// takes `tab_plates` and `slot_plates`; a pair with a sheet metal plate also goes to the
        /// sheet metal route.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sheet_picks: Vec<SheetPick>,
        /// The next key a new pick gets. Only grows: a key is never handed out twice in one
        /// feature, so a pick added after another was removed never takes over its names.
        #[serde(default)]
        next_plate_key: u32,
        /// Tabs per stretch (default: as many as fit, auto).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Tabs Per Stretch")]
        count: Option<Expr>,
        /// Center to center between tabs, instead of a count.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Spacing")]
        spacing: Option<Expr>,
        /// A tab's width (default: three times the tab plate's thickness).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Tab Width")]
        tab_width: Option<Expr>,
        /// From a stretch's end to the nearest tab (default: the tab width).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "End Distance")]
        end_distance: Option<Expr>,
        /// The room on every side of a tab in its slot (the command writes 0.1 mm).
        #[walk(length = "Clearance")]
        clearance: Expr,
        /// The room each side of a tab's faces in its slot, across the tab plate's thickness
        /// (default: the clearance, so a feature without one builds as before).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Thickness Clearance")]
        thickness_clearance: Option<Expr>,
        /// How far a tab stands out past the slot plate's far face (default 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Protrusion")]
        protrusion: Option<Expr>,
        /// Seed of the tab width variation: the same seed gives the same widths (a whole number,
        /// default 1000). Only matters with a width jitter.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Seed")]
        seed: Option<Expr>,
        /// Vary each tab's width by up to this much either way (default 0: all tabs as wide as
        /// the tab width). Never under a tenth of the tab width, never past the end distances.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Width Jitter")]
        width_jitter: Option<Expr>,
        /// Chamfer on the two outer corners of each tab's free end, so the tabs enter the slots
        /// easily (default 0: off). The slot is not chamfered. Under half the tab width and
        /// under the tab's length.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Tip Chamfer")]
        tip_chamfer: Option<Expr>,
        /// The router relief at the joints' inside corners (default none: a laser joint, cut as
        /// before). Needs `bit_diameter`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relief: Option<TabSlotRelief>,
        /// The router bit's diameter: each relief is a round of this size. Only with a `relief`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bit Diameter")]
        bit_diameter: Option<Expr>,
        /// T-bone reliefs: the wall each relief bites (default the longer, as Dogbone's `side`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relief_side: Option<crate::dogbone::DogboneSide>,
        /// Also relieve each tab's two roots on the tab plate (default on with a `relief`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relief_tab_roots: Option<bool>,
    },
    /// A spline on a shaft, in a bore, or both (#17693): tooth spaces cut into the picked round faces, or, with
    /// no face picked, a new splined shaft and hub at the origin. The teeth come from the kernel's tooth outlines
    /// (`solidcraft_feature_shaft_spline::route`), so every number here is one of their inputs and stays a parameter.
    ShaftSpline {
        /// A point on the outside of the shaft the tooth spaces are cut into.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shaft: Option<FacePick>,
        /// A point on the face the shaft's teeth start from (its end, a shoulder, a chamfer): they start at the
        /// end of the shaft's round face nearest it and run into the face. None: the end nearest `shaft`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shaft_start: Option<FacePick>,
        /// A point on the bore the hub's tooth spaces are cut into.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bore: Option<FacePick>,
        /// A point on the face the hub's teeth start from, as `shaft_start` is for the shaft. None: the end
        /// of the bore nearest `bore`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bore_start: Option<FacePick>,
        /// The kind of teeth.
        form: crate::shaft_spline::SplineForm,
        /// With no face picked: which new part is made.
        #[serde(default)]
        make: crate::shaft_spline::SplineMake,
        #[walk(unitless = "Teeth")]
        teeth: Expr,
        #[walk(length = "Length")]
        length: Expr,
        // involute teeth
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Module")]
        module: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Pressure angle")]
        pressure_angle: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Addendum")]
        addendum: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Dedendum")]
        dedendum: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Root fillet")]
        root_fillet: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Profile shift")]
        profile_shift: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Thinning")]
        thinning: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Hub addendum")]
        hub_addendum: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Tip clearance")]
        tip_clearance: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Form clearance")]
        form_clearance: Option<Expr>,
        // straight-sided teeth and serrations
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Major diameter")]
        major_diameter: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Minor diameter")]
        minor_diameter: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Tooth width")]
        tooth_width: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Flank angle")]
        flank_angle: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Root round")]
        root_round: Option<Expr>,
        #[serde(default)]
        tip_corner: crate::shaft_spline::SplineCorner,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Tip size")]
        tip_size: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Major clearance")]
        major_clearance: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Minor clearance")]
        minor_clearance: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Hub tip round")]
        hub_tip_round: Option<Expr>,
        // every kind
        #[walk(length = "Side clearance")]
        side_clearance: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Hub root round")]
        hub_root_round: Option<Expr>,
        /// The outside of a new hub's body (only with no bore picked).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Hub diameter")]
        hub_diameter: Option<Expr>,
        #[serde(default)]
        master: crate::shaft_spline::SplineMaster,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Master angle")]
        master_angle: Option<Expr>,
        /// The cutter's diameter: each tooth space cut into a picked shaft ends in the cutter's curve. Without it
        /// the spaces end square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Cutter diameter")]
        cutter_diameter: Option<Expr>,
        /// The chamfer on the ends of the shaft's teeth: how far it runs down the shaft, and, with nothing else
        /// given, as far in from the major diameter (45 degrees; `end_chamfer_distance2` or `end_chamfer_angle`
        /// set how far in). On a picked shaft it goes on the end the teeth start from, and on the far end where
        /// the teeth run the whole face; on a new shaft, on both ends. Cut by the spline itself, so it is made
        /// again at the shaft's size and tooth count whenever they change. Without it the teeth end square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "End chamfer")]
        end_chamfer: Option<Expr>,
        /// The chamfer where the teeth run out of the hub's bore: how far it runs into the bore, and, with
        /// nothing else given, as far out from the tops of the hub's teeth (45 degrees;
        /// `entry_chamfer_distance2` or `entry_chamfer_angle` set how far out). In a picked bore it goes at the
        /// entry the teeth start from, and at the far end where the teeth run the whole bore; in a new hub, at
        /// both ends. Without it the hub's teeth end square.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Entry chamfer")]
        entry_chamfer: Option<Expr>,
        /// How far the end chamfer runs across the end, in from the major diameter, where that is not its size
        /// along the shaft (a chamfer of two distances). Only with `end_chamfer`, and not with
        /// `end_chamfer_angle`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "End chamfer distance 2")]
        end_chamfer_distance2: Option<Expr>,
        /// The end chamfer's angle to the shaft's surface: it runs `end_chamfer` along the shaft and as far
        /// across the end as that angle takes it. Only with `end_chamfer`, and not with `end_chamfer_distance2`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "End chamfer angle")]
        end_chamfer_angle: Option<Expr>,
        /// How far the entry chamfer runs across the bore's end, out from the tops of the hub's teeth, where that
        /// is not its size along the bore (a chamfer of two distances). Only with `entry_chamfer`, and not with
        /// `entry_chamfer_angle`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Entry chamfer distance 2")]
        entry_chamfer_distance2: Option<Expr>,
        /// The entry chamfer's angle to the bore: it runs `entry_chamfer` into the bore and as far across the end
        /// as that angle takes it. Only with `entry_chamfer`, and not with `entry_chamfer_distance2`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Entry chamfer angle")]
        entry_chamfer_angle: Option<Expr>,
    },
    /// A helical coil: a circular, square or triangular section swept `turns` times about `axis`,
    /// rising `pitch` per turn, on a helix of `diameter` (the section's centre, or its inside or
    /// outside). A picked circular edge, round face or flat end face (`axis_ref`) can give the
    /// diameter when `diameter` is absent.
    Coil {
        #[serde(with = "point_expr")]
        #[walk(placement)]
        base: PointExpr,
        #[serde(with = "point_expr", default = "z_axis_expr")]
        #[walk(direction)]
        axis: DirExpr,
        /// A picked axis, using the same persistent references as Revolve.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis_ref: Option<AxisRef>,
        /// Grow against the axis direction, keeping the coil's hand (`clockwise`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
        /// The sketch whose plane and profile the coil sweeps. Its absence means the primitive
        /// circular or square section below.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<SketchId>,
        #[serde(default = "all_profiles", skip_serializing_if = "profiles_are_all")]
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Diameter")]
        diameter: Option<Expr>,
        #[walk(length = "Pitch")]
        pitch: Expr,
        #[walk(unitless = "Revolutions")]
        turns: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Section size")]
        section_size: Option<Expr>,
        #[serde(default)]
        section: CoilSection,
        /// -1 inside, 0 on the centre, 1 outside of the diameter.
        #[serde(default, skip_serializing_if = "is_zero_i8")]
        position: i8,
        /// Start angle about the axis (expression; 0 = from the axis toward +x, or a
        /// perpendicular direction when the axis is x).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Start angle")]
        start_angle: Option<Expr>,
        /// Reverse rotation about the reference axis without changing axial propagation.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        clockwise: bool,
        /// Where the wire ends; axial when absent.
        #[serde(default, skip_serializing_if = "CoilEndCut::is_axial")]
        end_cut: CoilEndCut,
        /// How the coil was sized when it was made (#31021): the dialog's mode, the height as
        /// typed and what it measures, so editing reopens it as it was made. The coil itself
        /// reads only `pitch` and `turns`. Absent in older designs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sizing: Option<CoilSizing>,
        #[serde(default)]
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
    },
    /// Sheet metal base flange: a sheet from a closed profile (thickness from the rule).
    SheetBase {
        sketch: SketchId,
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<String>,
        /// Thickness grows against the sketch normal.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
    },
    /// Sheet metal contour flange: a sheet bent along an open chain of sketch lines and tangent arcs.
    SheetContour {
        sketch: SketchId,
        curves: Vec<String>,
        #[walk(length = "Distance")]
        distance: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bend radius")]
        radius: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<String>,
        /// center | side1 | side2 (where the contour lies across the sheet thickness).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        orientation: Option<String>,
        /// Apply the contour distance on both sides of the sketch plane (twice the total width).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        symmetric: bool,
        /// Material on the other side of the chain.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// Width the other way along the sketch normal.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// Edge flanges on sheet edges (points on the top or bottom edges). `height` and `angle`
    /// hold for every edge that doesn't carry its own (see [`FlangeEdge`]).
    SheetFlange {
        #[walk(after = radius)]
        edges: Vec<FlangeEdge>,
        #[walk(length = "Height")]
        height: Expr,
        #[walk(angle = "Angle")]
        angle: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bend radius")]
        radius: Option<Expr>,
        /// inside | outside | middle | material_outside | tangent (`SurfaceSheet::flange_on`).
        #[serde(default = "inside_str")]
        position: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// The relief cut where two of this feature's bends meet at a corner of the panel they
        /// stand on, in place of the rule's: `corner_relief_shape` (notch | round | rectangular |
        /// tear) and `corner_relief`, the size across. Either one left out follows the rule.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        corner_relief_shape: Option<String>,
        /// Walked last, after the edges' values, so the inputs before it keep their names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Corner relief")]
        corner_relief: Option<Expr>,
        /// Where the heights are measured from: `inner` (the inner virtual sharp) or `tangent`
        /// (past 90° the line square to the flange touching the bend's outside); none is the outer
        /// virtual sharp (`sheet::HeightFrom`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height_from: Option<String>,
        /// The flange's profile sketch (#3516): one closed profile drawn on the flange's plane,
        /// its bottom line on the edge. It gives the flange's outline past the bend, its height,
        /// the stretch of the edge the bend runs along, and cut-outs from the profile's holes.
        /// One edge only, without segments; `height` then sizes nothing. None: a rectangle
        /// `height` high along the edge (or its segments).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<SketchId>,
        /// The bend relief cut beside the free ends of these flanges' bends, in place of the
        /// rule's `bend_relief_shape` (rectangular | obround | tear). None follows the rule.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bend_relief_shape: Option<String>,
        /// Corner choices for these flanges, identified by their named source rims.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        corners: Vec<crate::CornerJoinParams>,
        /// How far each bend is moved out past where `position` puts it, away from the panel it
        /// stands on (toward it where negative); the panel grows by the same strip. None is no
        /// offset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Offset")]
        offset: Option<Expr>,
        /// How far each flange, its bend with it, stops short of its edge's start (met first
        /// walking along the edge with the sheet on the left) and of its end. None is none.
        /// Walked last, after the offset, so the inputs before them keep their names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Start set-back")]
        start_setback: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "End set-back")]
        end_setback: Option<Expr>,
        /// How far each flange's flat runs on past its bend's start and end, from the bend's
        /// tangent line out; the bend stays as long as the edge. None is none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Start extension")]
        start_extension: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "End extension")]
        end_extension: Option<Expr>,
        /// These flanges' bends unfold by a K-factor of their own, in place of the sheet's rule's
        /// (#32315): `k_factor`, from 0 to 1, or `bend_allowance`, the flat length of each bend at
        /// its own angle, which gives the bend the K-factor `(BA / θ − R) / T` (outside 0 to 1
        /// where a shop's measured allowance is). One of them at most; none follows the rule.
        /// Walked last, so the inputs before them keep their names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "K-factor")]
        k_factor: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bend allowance")]
        bend_allowance: Option<Expr>,
        /// Which of `edges`, by place, were picked since a pick on an edge that a corner closes is
        /// refused (#34762): the edge is refused so on every rebuild, so a later change of the
        /// corner can't move its flange to the other wall. False or absent: the edge is read as
        /// designs saved before had it, some with the flange built on that other wall.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        open_picks: Vec<bool>,
        /// For each of `edges`, by place, where its start's and its end's set-back are measured
        /// from when an earlier flange stands on part of the same edge (#46502). Empty, or twice
        /// `as_saved`: the edge is read as designs saved before had it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        setback_from: Vec<[SetbackFrom; 2]>,
    },
    /// A corner shared by two bends, saved by their source-edge identities.
    SheetCornerJoin {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        #[serde(flatten)]
        corner: crate::CornerJoinParams,
    },
    /// Flat hems on sheet edges.
    SheetHem {
        edges: Vec<Position>,
        #[walk(length = "Length")]
        length: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Gap")]
        gap: Option<Expr>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// A perforation field (#732): round holes of `diameter` on a staggered (60°) or square grid of `pitch` over the
    /// whole flat sheet, or inside the closed profiles of `sketch` when it is given, kept `margin` (default: the
    /// diameter) clear of its edges, cut-outs, bend zones and the outline. Stored like a cosmetic thread: the holes go
    /// to the flat pattern, the DXF and the measured volume, not into the B-rep, so a panel can carry tens of thousands
    /// of them.
    SheetPerforate {
        #[walk(length = "Diameter")]
        diameter: Expr,
        #[walk(length = "Pitch")]
        pitch: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Margin")]
        margin: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        /// The field's outline: a sketch on a face of the sheet. None: the whole sheet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<SketchId>,
        /// Which of the outline sketch's profiles bound the field. None: all of them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(profiles_of = sketch)]
        profiles: Option<ProfileSel>,
        /// "model": the holes are cut into the solid too; "annotate" (None): they are in the flat
        /// pattern, its DXF and the measured mass only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cut: Option<String>,
    },
    /// Fold a sheet along a line on one of its flat faces: a sketch line (followed when the
    /// sketch changes), else the points `a`, `b`.
    SheetFold {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<SketchId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<String>,
        a: Position,
        b: Position,
        #[walk(angle = "Angle")]
        angle: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bend radius")]
        radius: Option<Expr>,
        /// centerline | start | end | mould
        position: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// The point the side that stays is picked by, as it was given. The `sheet.fold` command
        /// refuses a point off the sheet, decides the side by it once, stores that side in
        /// `stays` and keeps no point. A fold it could not decide then keeps its point, and a fold
        /// saved before `stays` keeps the point it was made with: its side is decided by it as
        /// the design opens (see `Document::with_fold_sides`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed: Option<Position>,
        /// The side of the line that stays put (see [`FoldSide`]), decided once when the fold is
        /// made: by `fixed`, else the side with more of the sheet joined to it (on a panel bent
        /// from another, the side toward that bend). Every rebuild keeps it. None only until a
        /// design saved before it was kept is opened.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stays: Option<FoldSide>,
        /// A fold saved before folds kept their side, with no fixed point: until the design
        /// opens and settles `stays`, its side is decided as the builds that saved it decided
        /// it (on the base, the larger side of the base itself; see
        /// `SurfaceSheet::fold_side`), not by how much of the sheet is joined to either side.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        side_as_before: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Path flange: a chain of edge flanges on the sheet edge at `edge` that follows an open
    /// chain of sketch lines drawn across that edge: each line one flange as long as the line,
    /// each corner one bend.
    SheetPath {
        edge: Position,
        sketch: SketchId,
        curves: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bend radius")]
        radius: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Jog a sheet along a line on its base face: it bends by `angle`, runs straight for a short
    /// wall and bends back, so the far side lies `offset` from where it was (a sketch line,
    /// followed when the sketch changes, else the points `a`, `b`).
    SheetJog {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<SketchId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<String>,
        a: Position,
        b: Position,
        #[walk(length = "Offset")]
        offset: Expr,
        /// outside | inside | faces: what the offset is measured between.
        measure: String,
        #[walk(angle = "Angle")]
        angle: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bend radius")]
        radius: Option<Expr>,
        /// start | middle | end: where the line sits in the jog.
        position: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// The point the side that stays was picked by, kept as it was given: the jog made with
        /// it stores that side in `stays`, so the point no longer decides; a point off the sheet
        /// is still said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed: Option<Position>,
        /// The side of the line that stays put (see [`FoldSide`]), decided once when the jog is
        /// made, as a fold's is: by `fixed`, else the side with more of the sheet joined to it.
        /// Every rebuild keeps it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stays: Option<FoldSide>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Tab: the closed profiles of a sketch on a flat face of a sheet (either side, or in a plane
    /// level with one) join that panel through the sheet's thickness, part of its outline
    /// (`SurfaceSheet::add_tab`).
    SheetTab {
        sketch: SketchId,
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Formed beads (stiffening ribs): a bead pressed into a planar panel of a sheet along each of
    /// `curves` (straight sketch lines on one of its faces), standing out of that face (the other
    /// one with `flip`). Across, a trapezoid: `width` and `depth` on the side it stands out of, at
    /// the virtual sharps, flanks at `angle` (or the angle that leaves `crown_width`), bends of
    /// inner radius `base_radius` and `crown_radius` (default: the rule's bend radius); along, each
    /// end ramps up over `end_length` (default: 3 × the depth). `margin` (default: 3 × the
    /// thickness) is how near the bead may come to edges, cut-outs, bends and other beads before a
    /// warning.
    SheetBead {
        sketch: SketchId,
        curves: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shape: Option<String>,
        #[walk(length = "Depth")]
        depth: Expr,
        #[walk(length = "Width")]
        width: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Crown width")]
        crown_width: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Base radius")]
        base_radius: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Crown radius")]
        crown_radius: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "End length")]
        end_length: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Margin")]
        margin: Option<Expr>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Unfold a sheet body flat (all bends), or refold it.
    SheetUnfold {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        refold: bool,
        /// Unfold: a point on the flat panel that stays where it is, so the flat lies in its
        /// plane (default: where the sheet's flat lies, its largest flat panel's plane).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed: Option<Position>,
    },
    /// Convert to sheet metal, of picked faces (#6748): the sheet is the faces picked at `face` and
    /// `faces`, and every face a bend joins to them, each a panel of the rule's thickness, however
    /// thin the body. The sharp edges at `bends` become bends and every other edge between two
    /// faces of the sheet is cut open; cylinders and cones become rolls. A bend modelled with its
    /// radius is picked on its roll. The faces at `engrave` are engravings of the panels round
    /// them.
    SheetConvert {
        body: BodyName,
        face: FacePick,
        /// The faces picked after the first.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FacePick>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<String>,
        /// Points on the sharp edges that become bends, or on the rolls of bends modelled with
        /// their radius.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bends: Vec<Position>,
        /// The faces of recesses kept as engravings of the panels round them, not as panels.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        engrave: Vec<FacePick>,
        /// inside (default) | outside: the side of the faces the material lies on.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        direction: String,
        /// When set, the body stays as it was and the sheet is a new body beside it, so one body
        /// can be the template for several sheets.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_body: bool,
        /// A bend beside a rip that runs away from it ends as near the corner as keeps the rule's
        /// gap off the panels past the rip (`format/pending/convert-panel-clearance.rs`). Off in
        /// designs from before it, which end the bend clear of the rip's whole plane.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        panel_clearance: bool,
    },
    /// Convert a body to sheet metal (#6748): every face of the body, a solid's or a surface
    /// body's, less the faces at `skip`, each a panel of the rule's thickness, however thin the
    /// body (Recognize reads a body that is sheet metal already). The sharp edges at `bends`
    /// become bends and every other sharp edge between two faces of the sheet is cut open; a
    /// cylinder modelled between two planes, its inside radius short of 10^0.7 (about 5) of the
    /// rule's thicknesses, is a bend of the rule's radius at the planes' virtual sharp, and from
    /// there a roll that keeps its radius (see `sheet_surface_convert`'s `ROLL_FROM`); other
    /// cylinders and cones are rolls. The faces at `engrave` are engravings of the panels round
    /// them. No face is fixed. The body becomes the folded sheet and the model keeps its flat
    /// pattern.
    SheetSurfaceConvert {
        body: BodyName,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<String>,
        /// Points on the sharp edges that become bends.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bends: Vec<Position>,
        /// The faces left out of the sheet.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<FacePick>,
        /// The faces of recesses kept as engravings of the panels round them, not as panels.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        engrave: Vec<FacePick>,
        /// inside (default) | outside: the side of the faces the material lies on.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        direction: String,
        /// When set, the body stays as it was and the sheet is a new body beside it, so one body
        /// can be the template for several sheets.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_body: bool,
        /// A bend beside a rip that runs away from it ends as near the corner as keeps the rule's
        /// gap off the panels past the rip (`format/pending/convert-panel-clearance.rs`). Off in
        /// designs from before it, which end the bend clear of the rip's whole plane.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        panel_clearance: bool,
    },
    /// Recognize sheet metal (#6748): a body that is sheet metal already (a shell, a plate, an
    /// imported part) becomes the rule's sheet. Its surface is the side of the face at `face`, or
    /// of the body's largest face, less the faces at `skip`; a cylinder modelled between two
    /// planes is a bend, other cylinders and cones are rolls, and the sharp edges are cut open but
    /// the ones at `bends`. A body of walls of more than one thickness is refused.
    SheetRecognize {
        body: BodyName,
        /// A face whose side is the sheet's surface.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<FacePick>,
        /// The faces left out of the sheet.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<FacePick>,
        /// Points on the sharp edges that become bends.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bends: Vec<Position>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<String>,
        /// When set, each bend modelled with its radius keeps it, in place of the rule's: a part
        /// whose corners are bent at several radii unfolds each at its own.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_radii: bool,
    },
    /// Plastic boss: a round post on a face (draft, root fillet, hole, ribs).
    Boss {
        position: FacePick,
        /// Out of the face (the boss grows along it).
        #[serde(default = "z_axis")]
        direction: Dir,
        #[walk(length = "Diameter")]
        diameter: Expr,
        #[walk(length = "Height")]
        height: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Hole diameter")]
        hole_diameter: Option<Expr>,
        /// Hole depth from the top (default: down to the face).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Hole depth")]
        hole_depth: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Draft angle")]
        draft: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Root fillet")]
        fillet: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Ribs")]
        ribs: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Rib thickness")]
        rib_thickness: Option<Expr>,
        /// Rib reach out from the boss wall.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Rib length")]
        rib_length: Option<Expr>,
        /// Rib top below the boss top.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Rib offset")]
        rib_offset: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Plastic lip (raised band) or groove (recess) along the rim face picked at `face`.
    Lip {
        face: FacePick,
        #[walk(length = "Width")]
        width: Expr,
        #[walk(length = "Height")]
        height: Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        groove: bool,
        /// Clearance added to a groove's width (and depth).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Gap")]
        gap: Option<Expr>,
        /// Along the rim's outer edge instead of its inner one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outside: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Plastic snap fit: a cantilever arm on a face with a hook (catch) at its tip.
    SnapFit {
        position: FacePick,
        /// The arm grows along this (out of the face).
        #[serde(default = "z_axis")]
        direction: Dir,
        /// The catch sticks out this way.
        hook: Dir,
        #[walk(length = "Length")]
        length: Expr,
        #[walk(length = "Thickness")]
        thickness: Expr,
        #[walk(length = "Width")]
        width: Expr,
        #[walk(length = "Catch depth")]
        catch_depth: Expr,
        /// The catch's height along the arm.
        #[walk(length = "Catch length")]
        catch_length: Expr,
        /// The base extends this far below the face (none: the arm starts at the face).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Base height")]
        base_height: Option<Expr>,
        /// Make the snap fit its own body instead of joining the target, so it can be
        /// patterned or moved on its own.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new_body: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Plastic rest: a raised pad on a face (round, or a rectangle), solid or a hollow wall,
    /// with draft.
    Rest {
        position: FacePick,
        /// Out of the face (the pad grows along it).
        #[serde(default = "z_axis")]
        direction: Dir,
        /// The rectangle's length runs along this (default: any direction in the face).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        along: Option<Dir>,
        /// Diameter of a round rest, or the rectangle's width.
        #[walk(length = "Width")]
        width: Expr,
        /// The rectangle's length (none: round).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Length", after = height)]
        length: Option<Expr>,
        #[walk(length = "Height")]
        height: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Draft angle")]
        draft: Option<Expr>,
        /// Wall thickness of a hollow rest (none: solid).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Wall thickness")]
        thickness: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
    },
    /// Boundary Fill: solids from the cells the tool bodies enclose (a cell: inside some
    /// tools and outside the rest), each picked by a point inside it.
    BoundaryFill {
        tools: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_features: Vec<FeatureId>,
        /// Planes (origin or construction planes) that also bound the cells, each cutting space
        /// like an infinite plane: a cell lies on the side of it its point is on.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        planes: Vec<PlaneRef>,
        cells: Vec<Position>,
        /// Which cell each point picked, so a tool that grows over the point doesn't change it. A
        /// point without one picks the cell it is in.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cell_sides: Vec<crate::FillCell>,
        #[serde(default)]
        operation: Operation,
        /// Remove the tool bodies afterwards.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove_tools: bool,
    },
    /// Remove bodies from the model (from here on in the timeline).
    Remove {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
    },
    /// Surface bodies: planar patches filling sketch regions (`profiles` of `sketch`), or a
    /// closed loop of a body's edges (`edges`: points on them, on `body`).
    Patch {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<SketchId>,
        #[serde(default = "all_profiles")]
        #[walk(profiles_of = sketch)]
        profiles: ProfileSel,
        /// Indices into the sketch's planar 3D loops (`sketch.inspect`'s `profiles_3d`): each is
        /// patched in the plane it lies in (#741).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        profiles_3d: Vec<usize>,
        /// What each of `profiles_3d` is bounded by, in the same order: the loop is found again by
        /// these curves on every evaluation, whatever its index has become (#36913). Empty in
        /// designs saved before, which go by the index until the patch is edited.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        loops_3d: Vec<Loop3d>,
        /// Closed loops of 3D sketch curves that lay in no plane when they were picked (#34059),
        /// each the ids of its curves, sorted, which find it however the sketch's loops come to be
        /// numbered (picked by index, `sketch.inspect`'s `profiles_3d` past the planar ones). Each
        /// is filled with one fitted face on its curves, after the patches of `profiles_3d`.
        /// Designs saved before it have none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spatial_loops: Vec<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<Position>,
        /// How full a fitted patch's middle is (`crown`, -0.9…3, default 0; a planar loop is an
        /// exact plane whatever this says).
        #[serde(default, skip_serializing_if = "is_zero")]
        crown: f64,
        /// How a patch on edges meets the faces beside its loop (G0 everywhere by default, and
        /// then not saved).
        #[serde(default, skip_serializing_if = "PatchContinuity::is_g0")]
        continuity: PatchContinuity,
        /// Points a patch on edges passes through.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        points: Vec<Position>,
        /// The picks are where the source sheet, in another, moved component, is shown
        /// from this feature's component. Features saved before pick it where it is modelled.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shown_pick: bool,
    },
    /// Surface bodies sewn along shared edges into the first one (a solid when they close, unless
    /// `stays_surface`).
    Stitch {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
        #[serde(default = "zero_expr")]
        #[walk(length = "Tolerance")]
        tolerance: Expr,
        /// Whether an open sheet is the intended result; does not change what gets sewn.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_open: bool,
        /// A result whose shells close stays a closed surface body, to be trimmed and matched
        /// further, until a Stitch without it makes it a solid. Unset (and in designs saved before
        /// it), a result that closes is a solid.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stays_surface: bool,
        /// Source-scoped refined Form seam. Ordinary Stitch has no seam record.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        form_seam: Option<Box<crate::forms::RefinedWeldSeam>>,
        /// Two sheets that run on into each other across a seam a third ends on are joined there
        /// where the order they are picked in left them facing opposite ways (#38412). Written for
        /// every Stitch made since. Missing in older designs, whose sheets are sewn as they were,
        /// so that what a later feature picked on them is still there.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        faces_one_way: bool,
    },
    /// Surface bodies thickened into solids along their normals (by half each way when
    /// `symmetric`).
    Thicken {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
        #[walk(length = "Thickness")]
        thickness: Expr,
        /// A thickness that varies across the sheet (#34045): `thickness` at its first place,
        /// changing at a constant rate along the line to the next, and on at that rate past them,
        /// measured along the sheet's normal. All its places are in the own frame of one sheet, the
        /// first ([`crate::sheet_of_places`]), so they go with it when its part moves. None:
        /// `thickness` everywhere, as features saved before it (`format/pending/thicken-varying.rs`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        varying: Option<crate::SizePlaces>,
        /// The sheet whose frame the places of `varying` are in, where `bodies` names none (they
        /// are all another feature's). None: the first of `bodies`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        places_on: Option<BodyName>,
        /// What that goes with, in the file only ([`crate::SavedWith`]): `None` in an open design.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        distances_saved_with: Option<crate::SavedWith>,
        #[serde(default)]
        symmetric: bool,
        /// Construction chosen at authoring, in source body order. A true slot
        /// builds two half walls. Older documents did not record that choice.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        form_half_walls: Option<Vec<bool>>,
        /// A true slot retains the exact planar skin and sweeps its boundary
        /// curves instead of offsetting the fitted surface in the kernel.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        form_planar_walls: Option<Vec<bool>>,
        operation: Operation,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        targets: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        target_features: Vec<FeatureId>,
    },
    /// A surface body swept straight along the sketch normal from open curve chains and the
    /// boundaries of profiles: walls only, no caps.
    SurfaceExtrude {
        sketch: SketchId,
        /// Profiles whose boundary loops are swept (none: only `curves`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(profiles_of = sketch)]
        profiles: Option<ProfileSel>,
        /// Sketch curve ids, grouped into chains of curves that meet end to end.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        curves: Vec<String>,
        extent: Extent,
        /// To Next: instead of `extent.distance`, each wall runs on, along `extent.direction`
        /// (one side), until it first meets a body: any face of a solid or surface body, as it
        /// is. Designs saved before To Next carry none.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        to_next: bool,
        /// Sweep each run of spans of one spline or ellipse as one wall, as Extrude's solid walls
        /// are. Designs saved before keep a wall per span, so their stored face names resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_curves: bool,
        /// Leave construction curves out of the walls. New features save it. Designs saved before
        /// have none, and still build a wall from a construction curve that was picked by name.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_construction: bool,
    },
    /// A body taken apart: each face at `faces` (every face when empty) its own surface body,
    /// the faces left one surface body under the body's name. A solid comes apart into surfaces.
    /// With `edges` (and no `faces`), the body is opened along the edges at those points instead:
    /// each an open edge of every face it bounded, the faces one body unless the cuts separate
    /// them (each set cut off a surface body of its own). Designs saved before have none.
    Unstitch {
        body: BodyName,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<Position>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<Position>,
    },
    /// A surface body with the faces at `faces` (every face when empty) turned over.
    ReverseNormal {
        body: BodyName,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<Position>,
    },
    /// The face at `face` restored towards its surface: the inner loops at the `holes` points
    /// taken away (every one when `None`; none when empty), and with `outer` its outer boundary
    /// back at the surface's natural bounds (an analytic surface's: the face's own span; with
    /// `full` too, a surface of revolution grown to its full turn and poles where it closes). A
    /// new surface body; with `in_place`, a surface body's face is untrimmed where it is.
    SurfaceUntrim {
        // The face is picked (and named); the holes are picked by points on their edges.
        #[walk(picks_faces)]
        face: FaceAt,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holes: Option<Vec<Position>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outer: bool,
        /// With `outer`: the outer boundary full (`outer: "full"`, #34053). Absent in features
        /// saved before, which restore the span.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        full: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        in_place: bool,
        /// The picks are where the source sheet, in another, moved component, is shown
        /// from this feature's component. Features saved before pick it where it is modelled.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shown_pick: bool,
        /// With `shown_pick`: the picks are kept in the source body's own frame, so they stay on it
        /// when its part moves (#41126). Features saved before keep them in this feature's component.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picks_on_bodies: bool,
    },
    /// A surface body turned about an axis from open curve chains and the boundaries of
    /// profiles: walls only, no caps; a full turn that closes them is a closed surface body
    /// (`stays_surface`), or a solid in designs saved before it.
    SurfaceRevolve {
        sketch: SketchId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(profiles_of = sketch)]
        profiles: Option<ProfileSel>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        curves: Vec<String>,
        axis: AxisRef,
        #[walk(angle = "Angle")]
        angle: Expr,
        /// Two Sides: the angle on the other side.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle 2")]
        angle2: Option<Expr>,
        /// Symmetric: `angle` split evenly either side of the sketch.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        symmetric: bool,
        /// The faces face the side the curves give them, as Surface Extrude's do: the curve's
        /// direction crossed with the sketch normal, so out of a profile. New surface revolves
        /// save it; designs saved before it keep each face along its surface's own normal.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        faced: bool,
        /// A full turn that closes the walls stays a surface body (#21969). New surface revolves
        /// save it; designs saved before it make a solid of a closed full turn, as they always did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stays_surface: bool,
        /// Turn each run of spans of one spline or ellipse as one wall, as Surface Extrude's
        /// `whole_curves` does (with `faced`). Designs saved before keep a wall per span, so their
        /// stored face names resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_curves: bool,
        /// Leave construction curves out of the walls. New features save it. Designs saved before
        /// have none, and still turn a construction curve that was picked by name.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_construction: bool,
    },
    /// A surface body swept along a chain of sketch curves from open curve chains and the
    /// boundaries of profiles: walls only, no caps.
    SurfaceSweep {
        sketch: SketchId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(profiles_of = sketch)]
        profiles: Option<ProfileSel>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        curves: Vec<String>,
        path_sketch: SketchId,
        path: Vec<String>,
        /// The path on a body's edges, instead of the curves of `path_sketch` (#2216): the body
        /// and a point on each edge of the chain.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path_body: Option<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path_edges: Vec<Position>,
        /// How the profile turns along the path (default: perpendicular to it).
        #[serde(default, skip_serializing_if = "SweepOrientation::is_perpendicular")]
        orientation: SweepOrientation,
        /// Angle the profile turns about the path over its length.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Twist")]
        twist: Option<Expr>,
        /// The profile's scale at the end of the path (linear along its length).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Scale")]
        scale: Option<Expr>,
        /// Guide rails (one or two) the curves follow, instead of orientation, twist and scale.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rails: Vec<SweepRail>,
        /// How the rails reshape the curves.
        #[serde(default, skip_serializing_if = "RailFit::is_scale")]
        rail_fit: RailFit,
        /// A 3D sketch spline in the path is followed as the lines between its samples, a wall
        /// along each, as designs saved before #17828 swept it, so their faces and what refers to
        /// them stay as they were (`format/pending/surface-sweep-exact-spline-path.rs`). Off for a
        /// new or redefined sweep, which follows the spline itself.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        spline_as_samples: bool,
        /// A result whose shells close stays a surface body (#21969). New features save it;
        /// designs saved before it make a solid of a result that closes, as they always did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stays_surface: bool,
        /// Sweep each run of spans of one spline or ellipse as one wall, as Surface Extrude's
        /// `whole_curves` does (not with a twist, an end scale, guide rails or an orientation
        /// direction, which place the curves at stations). Designs saved before keep a wall per
        /// span, so their stored face names resolve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole_curves: bool,
        /// Leave construction curves out of the profile. The path and the guide rails are
        /// followed either way. New features save it. Designs saved before have none, and still
        /// sweep a construction curve that was picked as a profile curve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_construction: bool,
        /// `stays_surface` is followed along a body's edges (`path_body`) too (#36288). Sweeps
        /// saved before it say `stays_surface` there and made a solid of a result that closes
        /// all the same: without this they still do, so what is built on them keeps its result.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        edge_path_stays: bool,
    },
    /// A surface body lofted through sections in order, each one open or closed chain of
    /// sketch curves: walls only, no caps.
    SurfaceLoft {
        sections: Vec<SheetSection>,
        #[serde(default = "loft_plain_continuity", skip_serializing_if = "loft_continuity_is_plain")]
        continuity: [Continuity; 2],
        #[serde(default, skip_serializing_if = "loft_crown_is_plain")]
        crown: [f64; 2],
        /// Guide rails (one or two) the loft follows between its sections.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rails: Vec<SweepRail>,
        /// How the rails reshape the sections between.
        #[serde(default, skip_serializing_if = "RailFit::is_scale")]
        rail_fit: RailFit,
        /// A centerline the walls follow between the sections, as a solid loft's does (#7754;
        /// `format/pending/surface-loft-centerline.rs`): the walls of the solid loft along it,
        /// without its two ends. None: the loft runs from section to section as it always did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        centerline: Option<SweepRail>,
        /// The walls through planar sketch sections (and closed 3D sketch ones, in their mean
        /// planes) face the side Surface Extrude's would at the first section: out of the region
        /// closed sections bound, as a solid loft's faces do,
        /// and along an open section's direction crossed with its sketch normal. New surface
        /// lofts save it; designs saved before it keep each wall along its skinned surface's normal.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        faced: bool,
        /// A result whose shells close stays a surface body (#21969). New features save it;
        /// designs saved before it make a solid of a result that closes, as they always did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stays_surface: bool,
        /// Points the walls join on every section (#16528), as a solid loft's.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        connectors: Vec<LoftConnector>,
        /// How the loft leaves its first section and arrives at its last (#16528), as a solid
        /// loft's; only where both ends are g0.
        #[serde(default, skip_serializing_if = "loft_leave_is_plain")]
        leave: [Option<LoftEndLeave>; 2],
        /// Ends above g0 through planar sketch sections leave towards the next section's centre,
        /// sampled at stations (or, for one g1 end between two closed sections, along the centre
        /// connector), as designs saved before #20545's square ends built them, so their result
        /// stays as it was (`format/pending/surface-loft-square-ends.rs`). Off for a new surface
        /// loft, and for a redefine that changes the continuity: its ends are square to their
        /// sections' planes, exactly, as a solid loft's.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sampled_ends: bool,
        /// Sections on 3D sketch curves, with both ends g0 and no guide rails, are sampled at
        /// stations into one blended face, as designs saved before #32055 built them, so their
        /// result and what refers to its faces and edges stay as they were
        /// (`format/pending/surface-loft-sampled-sections.rs`). Off for a new surface loft and
        /// after any redefine: the loft then runs through the sections' own curves, exactly, as
        /// one with guide rails always did. Closed sections, which the blend never built, are
        /// lofted exactly whatever it says (#32025). A loft with a body's edges is always sampled.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sampled_sections: bool,
        /// The loft runs through every section but keeps only its part between these two
        /// sections (indices into `sections`, the first before the second): each wall cut back,
        /// exactly, to where those sections lie on it. `None`, as every surface loft saved before
        /// it, keeps the whole loft.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_between: Option<[usize; 2]>,
        /// Along three or more guide rails the walls lean beside a section that is not square to
        /// the loft, as designs saved before that was mended built them, so their result stays as
        /// it was (`format/pending/loft-rails-leaning.rs`). Off for a new loft, and after
        /// a redefine that changes what its shape is made from (its sections, rails, ends or
        /// connectors): the loft then meets every section and follows every rail.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        rails_leaning: bool,
        /// The sections are spaced by points on them (#33625), as every loft made since is, so where
        /// the loft lies does not change its shape. Off in a loft saved before: through arcs,
        /// ellipses or conics it is spaced as it was then, so its shape stays as it was
        /// (`format/pending/loft-measured-spacing.rs`), whatever an edit changes: only a loft made
        /// anew has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        measured_spacing: bool,
        /// Leave construction curves out of every planar section. A body's edges and a 3D wire
        /// are not construction. New features save it. Designs saved before have none, and still
        /// loft a construction curve that was picked in a section.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_construction: bool,
        /// An end above g0 between two circles leaves at speeds measured between points on them
        /// (#38055), as in every loft made since, so about one axis the loft is round. Off in a
        /// loft saved before: its speeds are its control points', which crease it at the quarters,
        /// so its shape stays as it was (`format/pending/loft-measured-ends.rs`), whatever an edit
        /// changes: only a loft made anew has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        measured_ends: bool,
        /// Where an open section has fewer curves than another, its longest is cut in half, and of
        /// two equally long ones always the last (#38790, #39427), as in every surface loft made
        /// since. Off in a loft saved before: the rounding of their lengths says which, as it did
        /// then, so its shape stays as it was (`format/pending/surface-loft-steady-halves.rs`),
        /// whatever an edit changes: only a loft made anew has it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        steady_halves: bool,
    },
    /// The faces at `faces` copied out at a signed `distance` along their normals as a new
    /// surface body (0 copies them); `chain` takes each pick's whole smooth chain of faces;
    /// fitted faces within `tolerance`.
    SurfaceOffset {
        faces: Vec<FacePick>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        #[walk(length = "Distance")]
        distance: Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        chain: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Tolerance")]
        tolerance: Option<Expr>,
        /// A result whose shells close stays a surface body (#21969). New features save it;
        /// designs saved before it make a solid of a result that closes, as they always did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stays_surface: bool,
        /// How picked faces that turn sharply across an edge they share move (#32027): as one
        /// sheet, each extended or trimmed to meet its neighbour, or each on its own, coming apart
        /// there. New features save it; `None`, a design saved before it, builds apart, as it
        /// always did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        corners: Option<solidcraft_kernel::OffsetCorners>,
        /// The picks are where the source sheet, in another, moved component, is shown
        /// from this feature's component. Features saved before pick it where it is modelled.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shown_pick: bool,
        /// With `shown_pick`: the picks are kept in the source body's own frame, so they stay on it
        /// when its part moves (#41126). Features saved before keep them in this feature's component.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picks_on_bodies: bool,
    },
    /// The mid-surfaces of `body`'s thin walls: for each pair of faces that face each other
    /// across material (`faces`, two points a pair, in order: the pairs chosen when the feature
    /// was made; a rebuild chooses no other pairs: each pair is the faces at its two points, as
    /// every [`FacePick`] names its face), the sheet halfway between them, joined to its
    /// neighbours. A rebuild checks the stored pairs again: they must still face each other
    /// between `min_thickness` and `max_thickness` apart, or the feature fails. `min_aspect`
    /// (default 5) decides which pairs not chosen the warning says need a decision.
    /// `carry_holes`: holes through both faces stay holes, those no wider than
    /// `suppress_holes_below` filled; `stitch`: one surface body sewn where sheets meet, else one
    /// per sheet (and per piece of a sheet a joint cut in pieces); `remove_original` takes the solid away.
    /// `tolerance`: how far a freeform wall's sheet may lie from its true mid-surface (#24360);
    /// `None`, each wall's default (1% of its thickness, at most 0.05 mm). Flat and round walls'
    /// sheets are exact and do not read it.
    SurfaceMidsurface {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<BodyName>,
        faces: Vec<FacePick>,
        #[walk(length = "Max thickness")]
        max_thickness: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Min thickness")]
        min_thickness: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_aspect: Option<f64>,
        #[serde(default = "yes", skip_serializing_if = "is_yes")]
        carry_holes: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Fill holes below")]
        suppress_holes_below: Option<Expr>,
        #[serde(default = "yes", skip_serializing_if = "is_yes")]
        stitch: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove_original: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Tolerance")]
        tolerance: Option<Expr>,
        /// Walls joined by a root fillet are carried to the sharp corner behind it, where their
        /// sheets meet (#34068). New midsurfaces save it; in designs saved before it each wall ends
        /// at its fillet, as it always did, so the steps made from its sheets keep them.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        bridge_root_fillets: bool,
        /// Two sheets that run on into each other across a seam a third ends on are joined there
        /// where the order they are picked in left them facing opposite ways (#38412). Written for
        /// every Midsurface made since. Missing in older designs, whose sheets are sewn as they were,
        /// so that what a later feature picked on them is still there.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        faces_one_way: bool,
    },
    /// A strip of ruled surface `distance` wide hanging off the chain of `body`'s edges through
    /// `edges`, as a new surface body: along `mode` (`angle` from `direction`, or from the
    /// face's normal; along `direction`), from the face at `face` where it borders the chain;
    /// `flip` puts it on the other side; sharp corners as `corners` says. `far`: per chain edge,
    /// the interior control points of a free strip's far curve (moved handles); `None` or
    /// missing, the kernel's default curve.
    SurfaceRuled {
        body: BodyName,
        edges: Vec<Position>,
        #[walk(length = "Distance")]
        distance: Expr,
        #[serde(default, skip_serializing_if = "RuledMode::is_normal")]
        mode: RuledMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<Dir>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        #[serde(default, skip_serializing_if = "RuledCorners::is_mitre")]
        corners: RuledCorners,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<FacePick>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        far: Vec<Option<Vec<Position>>>,
        /// A result whose shells close stays a surface body (#21969). New features save it;
        /// designs saved before it make a solid of a result that closes, as they always did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stays_surface: bool,
        /// The picks are where the source sheet, in another, moved component, is shown
        /// from this feature's component. Features saved before pick it where it is modelled.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shown_pick: bool,
        /// With `shown_pick`: the picks are kept in the source body's own frame, so they stay on it
        /// when its part moves (#41126). Features saved before keep them in this feature's component.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picks_on_bodies: bool,
        /// One staying edge and the chain's traversal direction along it before an edit changed
        /// `edges`, so adding, removing or reordering edges keeps the strip on the same side
        /// (#43662). Missing on unedited and older features, which keep the natural chain side.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chain_side: Option<RuledChainSide>,
    },
    /// A surface body's boundary edges through `edges` extended outward: by `distance`, or up
    /// to `up_to`; the surface continued (`mode` natural) or a run-off face along each edge
    /// (tangent, curvature), or a strip built from the edges themselves leaving them at `angle`
    /// to the surface (law; 0° when missing). `neighbours`: the edges next to an extended edge
    /// are lengthened to meet it (else the extension's sides run square to the edge).
    /// `extend_target`: up to a whole body smaller than the extension, the faces of that body it
    /// stops on grow to meet it too (#31077; else only their surfaces are extended for the cut).
    /// Law off edges between two faces (a solid's edges, a sheet's seams) makes the strip alone a
    /// new body and leaves `body` as it is (#35407); `face` picks the face it leaves.
    SurfaceExtend {
        body: BodyName,
        edges: Vec<Position>,
        #[walk(length = "Distance")]
        distance: Expr,
        #[serde(default, skip_serializing_if = "ExtendMode::is_natural")]
        mode: ExtendMode,
        /// The law extension's angle to the surface at the edge (0: tangent), law mode only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        /// Law mode only: a point on the face beside the edges the strip leaves and its angle is
        /// measured from (#35407), named as the edges are, so it follows its face as they follow
        /// theirs. Unset: the face beside the most picked edges, as Ruled Surface takes it; a
        /// boundary edge has only the one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<FacePick>,
        // A face it goes up to is picked (and named), so the extension follows it (#38548).
        #[walk(picks_faces)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        up_to: Option<ExtendTo>,
        #[serde(default = "yes", skip_serializing_if = "is_yes")]
        neighbours: bool,
        /// A result whose shells close stays a surface body (#21969). New features save it;
        /// designs saved before it make a solid of a result that closes, as they always did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stays_surface: bool,
        /// Up to a whole body: the target body's faces the extension stops on grow to meet it
        /// (#31077). Saved only when set; designs saved before it leave the target as it is.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extend_target: bool,
        /// Where its points are kept (#32918): set, each in the frame of the body it lies on (the
        /// edges and a plane in the sheet's, a face's point in the target's); unset, as designs
        /// saved before it keep them, all in the frame of the feature's component, from where the
        /// extension reads them into those frames.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picks_on_bodies: bool,
        /// The sheet has no source-anchored rim. Its numbered picks are already settled
        /// (#40131) and opening it needs no intermediate state.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        numbered_edges: bool,
    },
    /// A blend surface bridging two picked edge chains of two bodies (`surface.blend`): each end
    /// repeats the surface it leaves up to its requested continuity, with the fullness `bulge`.
    SurfaceBlend {
        from: BlendSide,
        to: BlendSide,
        /// How much of each support surface the blend repeats: [from, to].
        #[serde(default = "blend_orders")]
        continuity: [Continuity; 2],
        /// How full each end leaves: [from, to]; 0 is the plain bridge.
        #[serde(default)]
        bulge: [f64; 2],
        /// Points the blend leaves towards, when the faces at the picks do not say: [from, to].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<[Position; 2]>,
        /// Where each chain's stations start, when two closed chains should not pair the way
        /// that keeps the blend from twisting: a point on each chain, [from, to]. An open chain
        /// starts at the end nearer its point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seam: Option<[Position; 2]>,
        /// Sew the blend onto its two bodies where the boundaries meet.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stitch: bool,
    },
    /// A sheet shaped by a grid of control points that can be refined square by square
    /// (`surface.tspline`, #446): a T-spline, saved whole ([`crate::tspline_surface`]).
    SurfaceTspline {
        definition: Box<crate::tspline_surface::Definition>,
        /// Sides of the cage tied to edge chains of other bodies or to sketch curves, at most one
        /// per side ([`crate::tspline_surface::Attachment`]). Saved only when there is one; a sheet
        /// without one is built as it always was.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attached: Vec<crate::tspline_surface::Attachment>,
        /// A fill sewn into the body of its rim (Join, [`crate::tspline_surface::Sewn`]). Saved
        /// only when sewn; a sheet without it is a body of its own, as it always was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sewn: Option<crate::tspline_surface::Sewn>,
        /// How the cage started, when not as a flat grid ([`crate::tspline_surface::Start`]): a
        /// fill of an opening, its rim and each free point's offset from the start the rim gives.
        /// Saved only for a fill, so every other sheet saves exactly as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<crate::tspline_surface::Start>,
    },
    /// One surface patch through a network of two to four boundary curves of a sketch
    /// (`surface.boundary`, issue #763): the patch runs through the curves in loop order and leaves
    /// each boundary at its own `order` — a sketch curve's boundary is a plane, so G1 and up hold
    /// exactly — with `crown` shaping the middle without touching a boundary.
    SurfaceBoundary {
        sketch: SketchId,
        /// The curves in loop order: each one ends where the next begins, and the last where the
        /// first does.
        curves: Vec<String>,
        /// How much of the surface across each boundary the patch repeats, one per curve (none: a
        /// tangent plane, `g1`, on every side).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        orders: Vec<Continuity>,
        /// How full the middle is: 0 the plain construction, up to 3 fuller, down to -0.9 flatter.
        /// On a loop of three or four curves it makes a smooth dome, its highest point `crown`
        /// times the loop's size along the loop plane's normal, the edges kept (#34060). That
        /// normal is turned so its largest component is positive, as Patch's: on a sketch facing
        /// -z a positive crown still bulges towards +z.
        #[serde(default)]
        crown: f64,
        /// The stations every boundary carries.
        #[serde(default = "boundary_samples")]
        samples: usize,
        /// Leave construction curves out: one cannot be a side of the patch. New features save
        /// it. Designs saved before have none, and still build a side from a construction curve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_construction: bool,
    },
    /// One surface through a curve network (`surface.boundary` with `u` and `v`, issue #763): the
    /// curves `u` run one way (two or more: the surface lofts through them) and `v` cross them the
    /// other way (two each way: a Coons patch; more: a Gordon surface through every curve). A side
    /// may be a point (a three-sided patch). A curve that is a chain of a surface's open edges may
    /// carry G1 or G2 with the face beside it. `operation` join sews the surface into the body of
    /// its first edge curve (a solid when it closes the gap there).
    SurfaceNetwork {
        u: Vec<NetworkCurve>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        v: Vec<NetworkCurve>,
        #[serde(default)]
        operation: Operation,
        /// Leave construction curves out: one cannot be a side of the patch, on its own or mixed
        /// with ordinary curves. New features save it. Designs saved before have none, and still
        /// build a side from a construction curve.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        omit_construction: bool,
    },
    /// One face of a surface body rebuilt against another body (`surface.match`): the rebuilt
    /// boundary nearest the chain of `edges` on `target` takes that chain's place and repeats the
    /// target's own shape along the seam up to `order`, while the boundary opposite it, and the
    /// body's name, stay where they were. `faces` picks the face to rebuild (its first, when none).
    SurfaceMatch {
        body: BodyName,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FacePick>,
        target: BodyName,
        edges: Vec<Position>,
        #[serde(default = "match_order")]
        order: Continuity,
        /// The picked edges lie in a mirror plane, which the rebuilt face leaves square in place of
        /// repeating the target's shape (#40202); `order` is then G1, and `target` may be `body`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mirror: Option<MirrorSide>,
        /// The rebuilt face takes the side of a target turned over by Reverse Normal (#42459).
        /// Designs saved before have none, and keep the side of the target's surface.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        turned_side: bool,
        /// The body's other faces stay, joined to the rebuilt one, and of several faces on one
        /// surface the picked one is rebuilt (#36287), as in every match made since. Off in a match
        /// saved before, also once it is edited, unless the edit asks for it: the body is left with
        /// the rebuilt face alone, as it was then, so what was made on it later still fits
        /// (`format/pending/match-keeps-other-faces.rs`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_other_faces: bool,
    },
    /// The B-spline faces at `faces` of `body` faired (`surface.fair`): each face's interior
    /// control vertices move to flatten the thin-plate (curvature-variation) energy of the face,
    /// `strength` of the full least-squares step at a time, for at most `iterations` steps.
    /// `keep_edges` holds the row of control points next to each edge as well as the boundary row
    /// itself, so the face keeps meeting its neighbours in position and in tangent. `tolerance`
    /// is the farthest a control point may move, so the faired face stays within it of the one the
    /// design asked for; an empty `faces` fairs every face of the body.
    SurfaceFair {
        body: BodyName,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FacePick>,
        #[serde(default = "fair_strength")]
        strength: f64,
        #[serde(default = "fair_iterations")]
        iterations: u32,
        #[serde(default = "fair_keep_edges")]
        keep_edges: bool,
        #[walk(length = "Tolerance")]
        tolerance: Expr,
    },
    /// The B-spline faces at `faces` of `body` rebuilt (`surface.rebuild`): each face's surface
    /// refitted to the `degree` and number of `spans` asked for in u and v, and the result
    /// refused unless the kernel certifies that every point of the new face lies within
    /// `tolerance` of the old one. It takes untrimmed faces only (a face whose boundary is not its
    /// surface's parameter box is refused, `trimmed`). The body's topology is kept: the same
    /// faces, edges and vertices, in the same order, though the boundary geometry of a rebuilt
    /// face can move within the bound. `continuity` says what the faces next to a rebuilt face
    /// must keep with it across their shared edge: the tangent and curvature they had (`keep`), or
    /// only position (`g0`). A free edge, a seam and an edge between two rebuilt faces move with
    /// the faces; an edge to a face not rebuilt is held exactly where the new space holds it,
    /// else followed where the kernel proves it on that face, else the feature is refused.
    SurfaceRebuild {
        body: BodyName,
        faces: Vec<FacePick>,
        degree: NetCounts,
        spans: NetCounts,
        #[walk(length = "Tolerance")]
        tolerance: Expr,
        #[serde(default, skip_serializing_if = "NetContinuity::is_keep")]
        continuity: NetContinuity,
        /// Each rebuilt face keeps its u, v, and sense. Every new rebuild does; one saved
        /// without it hands a sheet's backward face back with u and v swapped and its sense
        /// turned, which the steps saved after it were made on.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keeps_directions: bool,
    },
    /// The faces at `faces` of `body` put on their exact NURBS forms (`surface.convert_to_nurbs`):
    /// a plane, cylinder, cone, sphere or torus face becomes a face on the B-spline surface it is
    /// (rational for the round ones), so its edges and names stay and every point is where it was.
    /// Its net is the one a freeform `EditFace` moves, so such an edit after it holds. A face
    /// already on a B-spline surface is left as it is, with a warning; a blend or sweep face is
    /// refused.
    SurfaceConvertToNurbs {
        body: BodyName,
        faces: Vec<FacePick>,
    },
    /// A sheet body of one face on the B-spline surface `net` gives, over the surface's whole
    /// natural box (`surface.from_net`): the net as it was given, in the feature's component's
    /// frame. A polynomial net's knots and points are the face's exactly; a rational one's are
    /// the products `x·w` (one rounding each); unclamped knots are clamped first by knot insertion
    /// (no refit). The net is data, not
    /// expressions: it does not follow the design's parameters.
    SurfaceFromNet {
        net: SharedNet,
    },
    /// The B-spline face at `face` of `body` edited in place (Edit Face, `surface.edit_face`): its
    /// surface displaced by `field`, an offset field over the face's normalised parameter box,
    /// added again every time the design is evaluated, so an upstream change to the face carries
    /// the edit with it (never baked). `made_on` is the face's net when the edit was made. A face
    /// whose net has changed since still takes the field where the field keeps its sides still;
    /// where it moves a side, or the face is gone, split, merged, reversed, trimmed or no longer
    /// a spline, the feature fails saying which. The body keeps its faces, edges and names.
    EditFace {
        body: BodyName,
        face: FacePick,
        field: EditField,
        made_on: EditFaceBase,
        /// Convert to freeform was picked: an analytic face is edited on its exact NURBS form.
        /// Without it an analytic face is refused, never converted behind the user's back.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        freeform: bool,
        /// The edited face keeps its u, v, and sense, as in
        /// [`FeatureKind::SurfaceRebuild`]'s `keeps_directions`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keeps_directions: bool,
        /// The moves given as expressions, worked out again on every evaluation and added to
        /// `field`, which holds the moves given as numbers.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        driven: Vec<DrivenMove>,
    },
    /// Morph a solid or sheet body (or selected `faces` of it) by mapping a base reference surface
    /// (`base`, optional `base_face` pick) onto a target reference surface (`control`, optional
    /// `control_face` pick) (`surface.morph`).
    SurfaceMorph {
        body: BodyName,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FacePick>,
        base: BodyName,
        // The two reference faces are picked (and named), so the morph follows them (#38548).
        #[walk(picks_faces)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_face: Option<Position>,
        control: BodyName,
        #[walk(picks_faces)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        control_face: Option<Position>,
        #[serde(default)]
        projection: MorphProjection,
        #[serde(default)]
        map_mode: MorphMapMode,
        #[walk(unitless = "Scale factor")]
        scale: Expr,
        #[walk(length = "Tolerance")]
        tolerance: Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip_u: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip_v: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        swap_uv: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_original: bool,
    },
    /// A surface body trimmed by a plane, a complete bounded sheet or a solid (`tool_body`), a face
    /// of a body (`tool`, its surface extended), or sketch curves swept onto it (`curves`). A sheet
    /// keeps the connected region of `keep`; a plane or face keeps its side, and a solid every
    /// region on `keep`'s side of it, inside or outside. With `keep_more`,
    /// it keeps the regions (pieces that hang together once cut) those points pick instead
    /// (`keep` again there where a list of one point picks a region of a cut by a whole body).
    /// With `with`, a mutual trim: `body` and `with` (either or both of several faces) cut each
    /// other, each by the other's surface extended where the other is one face or lies on one
    /// surface, else by the other's whole sheet as it is; `with` keeps what its `keep_with`
    /// points say, as `keep` does for `body`; `extend`
    /// extends one that stops short of the other to meet it, and `stitch` sews the two kept
    /// pieces into `body` (`with` is then gone).
    SurfaceTrim {
        body: BodyName,
        plane: PlaneRef,
        // The tool face is picked (and named), so the trim follows it (#38548).
        #[walk(picks_faces)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<FaceAt>,
        /// The complete bounded cutting sheet, or the cutting solid. Older designs use `tool` for one extended face.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_body: Option<BodyName>,
        keep: Position,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep_more: Vec<Position>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curves: Option<TrimCurves>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep_with: Vec<Position>,
        /// A mutual trim of three or more surfaces (#34049): the surfaces after `with`, each, like
        /// `body` and `with`, trimmed by every other.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        with_more: Vec<BodyName>,
        /// What to keep of each of `with_more`, one list each, as `keep_with` says of `with`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep_with_more: Vec<Vec<Position>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stitch: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extend: bool,
    },
    /// A surface body trimmed back from its outline by `distance` measured along the
    /// face, the surface unchanged (#34969): what is left is the region of the face at least
    /// that far from every edge (an outline offset inwards, rounded where the face turns in),
    /// the regions `keep` points (in the body's own frame) lie in.
    SurfaceInset {
        body: BodyName,
        #[walk(length = "Distance")]
        distance: Expr,
        keep: Vec<Position>,
    },
    /// A rolling-ball fillet between two surface bodies (#769): `a` and `b` each name one face
    /// of a surface body, by a point on it; the two bodies cut each other where their surfaces
    /// meet, each keeping the side its point is on (`extend` extends one that stops short of the
    /// other to meet it), are sewn into `a.body` (`b.body` is then gone), and the seam between
    /// them is rounded with a fillet of `radius`. `trim` says what is left of the two surfaces: both
    /// cut back and sewn (the default), only `a`, or neither (the round alone, a new body). One of
    /// `a` and `b` may name a solid body: the round rolls on its face at the point and the solid
    /// is left as it was; `both` and `first` then cut back only the surface and sew it to the round.
    /// With a `hold` line, the round meets `a` along that line and its radius varies to do so.
    SurfaceFillet {
        #[walk(picks_faces)]
        a: FaceAt,
        #[walk(picks_faces)]
        b: FaceAt,
        #[walk(length = section.radius_label())]
        radius: Expr,
        #[serde(default, skip_serializing_if = "FilletTrim::is_default")]
        trim: FilletTrim,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extend: bool,
        /// A hold line on `a`'s surface (#30367): a chain of sketch curves the round meets `a`
        /// along, in place of `radius`. The radius then varies along the seam: at each point of
        /// the line it is the rolling ball's that touches `a` there and `b` too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hold: Option<SweepRail>,
        /// The round's cross-section: circular (the default), by chord, or curvature-continuous.
        #[serde(default, skip_serializing_if = "SurfaceFilletType::is_default")]
        section: SurfaceFilletType,
        /// Where `a` and `b` keep their points (#37978): set, each in the frame of the body it lies
        /// on; unset, as designs saved before it keep them, in the frame of the feature's component,
        /// and both are read in the first surface's frame, as those designs were built.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picks_on_bodies: bool,
    },
    /// A chamfer between two surface bodies (#769): as [`FeatureKind::SurfaceFillet`], the two
    /// surfaces cut each other where they meet and the seam between them is bevelled `distance`
    /// back along each surface, or `distance` along the first and `distance2` along the second,
    /// or `distance` along the first at `angle` to it. `reference` says which surface is the first
    /// (by default the one facing up most: along the design's +Z when the chamfer was made, `up`),
    /// and `flip` takes the other. `trim` says what is left of the two surfaces.
    SurfaceChamfer {
        #[walk(picks_faces)]
        a: FaceAt,
        #[walk(picks_faces)]
        b: FaceAt,
        #[walk(length = "Distance")]
        distance: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Distance 2")]
        distance2: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        #[serde(default, skip_serializing_if = "ChamferReference::is_default")]
        reference: ChamferReference,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        #[serde(default, skip_serializing_if = "FilletTrim::is_default")]
        trim: FilletTrim,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extend: bool,
        /// As [`FeatureKind::SurfaceFillet`]'s.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picks_on_bodies: bool,
        /// With `distance2` or `angle` and `reference` upward ([`FeatureKind::chamfers_by_up`]),
        /// the design's +Z when the chamfer was made (#38421), in the frame the two surfaces are cut
        /// in, that of [`crate::ModelState::seam_frame_body`], which it turns with
        /// ([`FeatureKind::turn_chamfer_up`]). Unset, that frame's own +Z: where its part was not
        /// tilted, and in designs saved before it, which chose by it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        up: Option<[f64; 3]>,
    },
    Move {
        bodies: Vec<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body_features: Vec<FeatureId>,
        #[walk(length = ["X distance", "Y distance", "Z distance"])]
        translate: [Expr; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotate_axis: Option<Dir>,
        /// The edge or round face of the model the turn was picked on (#17974), found again on
        /// each evaluation ([`crate::construct::model_axis`]), so the turn follows it when an
        /// earlier step moves the body; `rotate_axis` and `origin` are where it was when picked,
        /// and are used when it is not found. Older moves have none and turn about those.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotate_about: Option<GeoRef>,
        /// Rotation pivot in the body's authoring frame. Older moves turn about the origin.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_point_expr")]
        #[walk(placement)]
        origin: Option<PointExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Angle")]
        angle: Option<Expr>,
        /// When set, the original bodies are kept and the transform is applied to a new copy
        /// of each instead of moving them in place.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        copy: bool,
        /// Constructions (by feature id) carried along with the bodies although they are not
        /// built only on them, such as a Center Pole placed at fixed points.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        carry: Vec<FeatureId>,
        /// Constructions (by feature id) built on the moved bodies that stay where they are
        /// instead of following them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        leave: Vec<FeatureId>,
        /// For each copied body, its captured source frame in the copy's component. Applied
        /// after the source-local move. Empty in older designs, which copy local geometry.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        copy_frames: Vec<crate::Mat>,
        /// Set when the turn is about the bodies' own centre: `origin` less the centre of their
        /// exact bounding box as the move was made, zero for a turn made at the centre. The turn
        /// then goes about that centre, where the earlier steps leave the bodies, plus this.
        /// `origin` is where it was when made. Older moves have none and turn about `origin`
        /// (`format/pending/move-follows-bodies.rs`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        follows_bodies: Option<[f64; 3]>,
    },
    /// A non-parametric base feature: bodies imported from a STEP file, or from a file read
    /// through cadmpeg as B-rep records. The STEP text or the records are kept in the design
    /// (they are the B-rep), so the design reopens without the original file.
    Import {
        /// Source file name (display only).
        file: String,
        /// The STEP (ISO 10303-21) text, shared by every copy of the design (undo states,
        /// previews, scratch sessions): a large file is held once, not once per edit.
        step: std::sync::Arc<str>,
        /// The file's product/assembly tree, kept for components.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        components: Vec<solidcraft_kernel::StepNode>,
        /// The file's bodies (by index) this feature does not build: later instances of a part
        /// the file places more than once, shown by the other occurrences of that part's
        /// component (#1386). Empty in designs from before format 22: every body is built.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<u64>,
        /// The import kept as B-rep records instead of STEP text (a FreeCAD or Rhino file read
        /// through cadmpeg's neutral model), `step` then empty; shared like `step`. Designs
        /// from before `format/v60/import-records.rs` have none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        records: Option<SharedRecords>,
        /// Which zero-based body occurrence of the STEP text to read, in the reader's order.
        /// None reads them all, as every design from before `format/pending/step-body-index.rs`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_index: Option<usize>,
    },
    /// Rebuild a closed mesh as a solid with analytic faces where certified and planar facets otherwise.
    MeshConvert {
        body: BodyName,
        #[walk(length = "Tolerance")]
        tolerance: Expr,
        /// How the faces are found; designs from before `format/pending/mesh-convert-method.rs`
        /// have none, the standard conversion.
        #[serde(default, skip_serializing_if = "MeshConvertMethod::is_default")]
        method: MeshConvertMethod,
        /// Repair the mesh first, without moving it: holes filled over their own corners, doubled,
        /// flipped and stray facets put right, edges of more than two facets left with two
        /// (`format/pending/mesh-convert-repair.rs`). Off in designs from before it, which convert
        /// the mesh as it is.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        repair: bool,
        /// Keep the mesh body beside the solid instead of the solid taking its place
        /// (`format/pending/mesh-replace-source.rs`). Off in designs from before it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_mesh: bool,
        /// Name the faces of a reduced or repaired mesh with a digest of what it was made from too
        /// (`format/pending/converted-mesh-inputs.rs`). Off in designs from before it, whose names
        /// have none.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        named_by_inputs: bool,
        /// Parts of the mesh that run through each other keep their own faces instead of being
        /// united: the conversion of designs from before format 101, whose features name those
        /// faces (`format/pending/mesh-convert-parts-apart.rs`). Never set on a new conversion.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        parts_apart: bool,
    },
    /// A reduced mesh. The source's own feature is never changed.
    MeshReduce {
        body: BodyName,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        triangle_count: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percentage: Option<f64>,
        /// The reduced mesh takes the source body's place and name, the source left in the timeline
        /// only; otherwise it is a copy beside the source (`format/pending/mesh-replace-source.rs`).
        /// Off in designs from before it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        replace_source: bool,
    },
    /// Mesh bodies imported from a 3MF or STL file, embedded in the design.
    MeshImport {
        /// Source file name (display only).
        file: String,
        meshes: Vec<MeshData>,
    },
    /// Repair Part (#8371): faces SMLib refuses rebuilt on their own surfaces, free edges that
    /// pair up within `gap` sewn, and, when `patch_holes`, the loops of free edges left patched
    /// and sewn in (`kernel::repair`).
    Repair {
        body: BodyName,
        #[walk(length = "Gap")]
        gap: Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        patch_holes: bool,
    },
    /// Occurrence position changes and non-rigid joint values recorded in the timeline (`component.capture_position`).
    CapturePosition {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        moves: Vec<CapturedOccurrenceMove>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        joints: Vec<CapturedJoint>,
    },
}

fn zero_translate() -> [Expr; 3] {
    ["0".into(), "0".into(), "0".into()]
}

/// One occurrence's captured position change inside [`FeatureKind::CapturePosition`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct CapturedOccurrenceMove {
    pub occurrence: u64,
    #[serde(default, skip_serializing_if = "crate::MoveSpace::is_local")]
    pub space: crate::MoveSpace,
    #[serde(default = "zero_translate")]
    #[walk(length = ["X distance", "Y distance", "Z distance"])]
    pub translate: [Expr; 3],
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_point_expr")]
    #[walk(placement)]
    pub origin: Option<PointExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotate_axis: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(angle = "Angle")]
    pub angle: Option<Expr>,
    /// Pure rigid rotation (`col 3 == [0, 0, 0, 1]`) combined with `translate` for moves from
    /// `matrix`, `to`, `to_matrix`, `occurrence.align`, or `occurrence.drag`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<crate::Mat>,
    /// Optional placement path (used for nested occurrences in `MoveSpace::World` when an ancestor
    /// is instanced).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<u64>>,
}

/// One non-rigid joint's captured DOF values inside [`FeatureKind::CapturePosition`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CapturedJoint {
    pub joint: u64,
    #[serde(default)]
    pub values: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exprs: Vec<Option<String>>,
}

impl crate::walk::Walk for CapturedJoint {}

/// A fillet corner set back: the vertex at `vertex`, where every edge is rounded, has its corner
/// patch start `distance` along each of its edges from the vertex, the rounds running whole up to
/// their sections there. One distance for all of a corner's edges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct CornerSetback {
    pub vertex: Position,
    #[walk(length = "Setback")]
    pub distance: Expr,
}

/// What fills the corner where three blended edges meet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilletCorner {
    /// A piece of the rolling ball's sphere: tangent (G1) to each blend.
    #[default]
    Rolling,
    /// The corner set back (its distance from the fillet's `setbacks`, else 1.5 × the radius)
    /// and filled with a patch meeting the rounds and the faces round it to the second order
    /// (`solidcraft_kernel::fillet_g2_corners`).
    G2,
}

impl FilletCorner {
    pub fn is_rolling(&self) -> bool {
        matches!(self, FilletCorner::Rolling)
    }
}

/// How two constant rounds of one radius turn round a sharp, straight, convex side edge square to
/// both on a plane, such as the rounds along a boss's base at its upright edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilletTurn {
    /// The rounds run on to where they cross and meet in a mitre.
    #[default]
    Mitre,
    /// Each turn swept where the swept turn builds (the rolling ball can pass the side edge: the
    /// rounds end at it and the corner is their section revolved about it, a torus tangent to
    /// both) and mitred where it does not, decided per corner
    /// (`solidcraft_kernel::FilletTurn::Auto`): never refused where the mitre builds, and taking
    /// every option the mitre takes. Designs saved before Auto mitred first keep their `auto`
    /// fillets as this (`format/pending/fillet-auto-mitres-first.rs`).
    Swept,
    /// Every turn mitred; only where that blend does not build, each turn as [`FilletTurn::Swept`]
    /// turns it (`solidcraft_kernel::FilletTurn::MitreFirst`). What `solid.fillet` gives a new
    /// fillet.
    Auto,
}

/// What a lone constant round, or a lone chamfer of equal distances (#36390), bigger than a face
/// beside its edge does at that face's far edge (#30466): keep it, or roll past it on the face
/// continued and swallow it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilletOverflow {
    /// The round keeps the far edge: the ball stays tangent to the other face and passes through
    /// the edge, so the edge and the face beyond it stay where they are. What a new fillet gets.
    KeepEdges,
    /// The round rolls past the far edge on the face continued and is trimmed where it meets the
    /// face beyond, swallowing the edge: how fillets were built before the option.
    RollPast,
}

impl FilletOverflow {
    /// What a new fillet gets.
    pub const NEW: FilletOverflow = FilletOverflow::KeepEdges;

    /// What a fillet saved without the field reads as: roll past, so designs saved before the
    /// option rebuild as they were. Every save writes the field from 2026-12-10 on.
    /// TODO(2027-01-10): a missing field becomes `KeepEdges` and this legacy default goes
    /// (tangency-labs/solidcraft#30576).
    pub const MISSING: FilletOverflow = FilletOverflow::RollPast;

    /// [`Self::MISSING`], for serde.
    pub fn missing() -> Self {
        Self::MISSING
    }

    /// What a new chamfer gets: it cuts past the far edge, as every chamfer did before the option
    /// (#36390).
    pub const NEW_CHAMFER: FilletOverflow = FilletOverflow::RollPast;

    /// What a chamfer saved without the field reads as, for serde: chamfers cut past the far edge
    /// before the option, so those designs rebuild as they were.
    pub fn chamfer_missing() -> Self {
        FilletOverflow::RollPast
    }

    /// Whether it rolls past (a chamfer does not save it: what one without the field reads as).
    pub fn is_roll_past(&self) -> bool {
        *self == FilletOverflow::RollPast
    }

    /// The word `overflow` takes in `solid.fillet` and `solid.chamfer` and a design saves.
    pub fn word(self) -> &'static str {
        match self {
            FilletOverflow::KeepEdges => "keep_edges",
            FilletOverflow::RollPast => "roll_past",
        }
    }

    /// The kernel's overflow.
    pub fn kernel(self) -> solidcraft_kernel::FilletOverflow {
        match self {
            FilletOverflow::KeepEdges => solidcraft_kernel::FilletOverflow::KeepEdges,
            FilletOverflow::RollPast => solidcraft_kernel::FilletOverflow::RollPast,
        }
    }
}

/// How a chamfer's sizes are measured where chamfers saved before were built otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamferMeasure {
    /// The sizes asked: at a knife edge (two faces tangent along it, folded back on each other)
    /// each distance is the straight line from the edge to its foot on its face, in the plane
    /// square to the edge, as on any other edge. What a new chamfer gets.
    Exact,
    /// As chamfers were built before: at a knife edge, equal distances only, the chord between
    /// the contacts of the ball of radius the distance.
    AsBefore,
}

impl ChamferMeasure {
    /// What a new chamfer gets.
    pub const NEW: ChamferMeasure = ChamferMeasure::Exact;

    /// What a chamfer saved without the field reads as: as before, so designs saved before
    /// rebuild as they were.
    pub const MISSING: ChamferMeasure = ChamferMeasure::AsBefore;

    /// [`Self::MISSING`], for serde.
    pub fn missing() -> Self {
        Self::MISSING
    }

    /// Whether the kernel's chamfers are made as before ([`solidcraft_kernel::chamfers_as_before_scope`]).
    pub fn as_before(self) -> bool {
        self == ChamferMeasure::AsBefore
    }
}

/// Why a chamfered corner is refused with `distance2` or `angle`, and what a design that asks for
/// one there builds instead.
pub const CHAMFER_CORNER_EQUAL_ONLY: &str = "a chamfered corner (`corner: chamfer`) is built for equal-distance chamfers only: a chamfer of two distances or an angle meets at its corners in a mitre";

/// How a Chamfer's chamfers close a corner where every edge meeting it is chamfered (#14244).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamferCorner {
    /// The chamfer faces run on until they meet in a point. What a chamfer saved without the
    /// field reads as, and what a new chamfer gets until a maintainer decides the default.
    #[default]
    Mitre,
    /// The corner itself is chamfered: cut off by a flat face through the points where the
    /// chamfers' edges cross (a triangle where three chamfers meet).
    Chamfer,
}

impl ChamferCorner {
    /// Whether it is the mitre (not saved: what a chamfer without the field reads as).
    pub fn is_mitre(&self) -> bool {
        *self == ChamferCorner::Mitre
    }

    /// The word `solid.chamfer`'s `corner` takes and a design saves.
    pub fn word(self) -> &'static str {
        match self {
            ChamferCorner::Mitre => "mitre",
            ChamferCorner::Chamfer => "chamfer",
        }
    }

    /// The kernel's corner type ([`solidcraft_kernel::chamfer_corner_scope`]).
    pub fn kernel(self) -> solidcraft_kernel::ChamferCorner {
        match self {
            ChamferCorner::Mitre => solidcraft_kernel::ChamferCorner::Mitre,
            ChamferCorner::Chamfer => solidcraft_kernel::ChamferCorner::Facet,
        }
    }
}

/// Why per-edge radii are refused with a fillet's other options: the kernel rounds each picked
/// edge at its own constant radius, exactly, rolling and mitred at the corners, and the radii
/// follow the picks one for one.
pub const EDGE_RADII_TAKE: &str = "each edge at its own radius (`edge_radii`) is a constant round of the picked edges alone: \
it takes `type: constant`, `fit: exact`, `corner: rolling`, no `setbacks`, `turn: mitre` or `auto` and `tangent_chain: false`";

impl FilletTurn {
    pub fn is_mitre(&self) -> bool {
        *self == FilletTurn::Mitre
    }

    /// Whether a fillet at per-edge radii takes it: each such round is built mitred, which is
    /// what both the mitre and Auto build.
    pub fn takes_edge_radii(self) -> bool {
        matches!(self, FilletTurn::Mitre | FilletTurn::Auto)
    }

    /// The kernel's turn.
    pub fn kernel(self) -> solidcraft_kernel::FilletTurn {
        match self {
            FilletTurn::Mitre => solidcraft_kernel::FilletTurn::Mitre,
            FilletTurn::Swept => solidcraft_kernel::FilletTurn::Auto,
            FilletTurn::Auto => solidcraft_kernel::FilletTurn::MitreFirst,
        }
    }
}

/// A count in each direction of a surface's control net (a degree, a number of spans).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetCounts {
    pub u: u32,
    pub v: u32,
}

/// A B-spline surface given as data, as Surface from Net saves it: `control_points[i][j]` the
/// point (mm) of u index `i` and v index `j`, the degrees along u and v, the full knot vectors
/// (`None`: clamped uniform, made by the kernel at each evaluation) and each point's weight for a
/// rational surface. Saved as given, so the evaluation is a function of exactly what the user
/// gave.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetData {
    pub degree: NetCounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knots: Option<NetKnots>,
    pub control_points: Vec<Vec<Vec3>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights: Option<Vec<Vec<f64>>>,
}

/// A net's full knot vectors along u and v.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetKnots {
    pub u: Vec<f64>,
    pub v: Vec<f64>,
}

/// An Edit Face's offset field ([`FeatureKind::EditFace`]): a B-spline displacement over the
/// face's normalised `[0, 1] x [0, 1]` parameter box, `degree` and `count` along u and v, the u
/// and v `knots` on `[0, 1]`, and `count.u * count.v` displacement `vectors` (in mm, the body's
/// frame) row by row, the u index first. A side whose rows are zero keeps its edge.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EditField {
    pub degree: NetCounts,
    pub count: NetCounts,
    pub knots: EditKnots,
    pub vectors: Vec<[f64; 3]>,
}

/// An [`EditField`]'s knots along u and v, each on `[0, 1]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EditKnots {
    pub u: Vec<f64>,
    pub v: Vec<f64>,
}

/// Points of an Edit Face's field moved by a displacement given as expressions
/// ([`FeatureKind::EditFace`]), so the edit follows the design's parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct DrivenMove {
    /// The displacement along X, Y and Z of the body's frame.
    #[walk(length = ["X offset", "Y offset", "Z offset"])]
    pub by: [Expr; 3],
    pub points: Vec<DrivenPoint>,
}

/// A point a [`DrivenMove`] moves: its u and v index in the field's net and how much of the
/// displacement it takes (left out: all of it).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrivenPoint {
    pub at: [u32; 2],
    #[serde(default = "whole_weight", skip_serializing_if = "is_whole_weight")]
    pub weight: f64,
}

fn whole_weight() -> f64 {
    1.0
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's signature
fn is_whole_weight(weight: &f64) -> bool {
    *weight == 1.0
}

/// A net shared by every copy of the design (undo states, previews): a net of 65 536 points is
/// held once, as an Import's STEP text is.
pub type SharedNet = std::sync::Arc<NetData>;

/// The face an Edit Face was made on: its net's degrees and point counts along u and v, and
/// whether the face ran with its surface's normal (`None` where it was not read).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditFaceBase {
    pub degree: NetCounts,
    pub count: NetCounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_sense: Option<bool>,
}

/// What a face next to a rebuilt one keeps with it across their shared edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetContinuity {
    /// The continuity the edge had: tangent faces stay tangent, curvature-continuous ones stay so.
    #[default]
    Keep,
    /// Position only: the faces still meet, at whatever angle the rebuild leaves.
    G0,
}

impl NetContinuity {
    pub fn is_keep(&self) -> bool {
        *self == NetContinuity::Keep
    }
}

/// How Extend continues a surface past its edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtendMode {
    /// The surface itself, continued.
    #[default]
    Natural,
    /// A flat ruled run-off in the surface's tangent plane (G1): straight along the surface's
    /// tangent across the edge, never bending.
    Tangent,
    /// A run-off that keeps the surface's curvature across the edge (G2).
    ///
    /// Natural, Tangent and Curvature extend a trimmed edge of a curved face too: its trim grows
    /// across the surface (the edge moved by its offset along the surface, its neighbours always
    /// carried on to meet it), the surface continued where the new trim passes its bounds.
    Curvature,
    /// A ruled strip built from the edges themselves, leaving them at the feature's angle to the
    /// surface (trimmed edges too).
    Law,
}

impl ExtendMode {
    pub fn is_natural(&self) -> bool {
        *self == ExtendMode::Natural
    }
}

/// Where a thread runs up to instead of a length.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum ThreadLimit {
    /// Where this point lies along the thread's axis (a point on a face, such as a shoulder).
    Face(FacePick),
    /// Where this plane crosses the thread's axis.
    Plane(PlaneRef),
}

/// A thread's runout length at one end: a length, or ISO 3508's standard (2.5 P) or short
/// (1.25 P) runout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum ThreadRunout {
    Standard,
    Short,
    Length {
        #[walk(length = "Runout")]
        length: Expr,
    },
}

/// What Extend extends up to instead of a distance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum ExtendTo {
    /// A plane.
    Plane(PlaneRef),
    /// The surface of a body's face (extended).
    Face(FaceAt),
    /// A whole body: where the surface first runs into any of its faces, as they are.
    Body(BodyName),
    /// The surface's own bounds (natural only): a trim undone.
    Bounds,
    /// Each other: the two picked edges are the end edges of two faces at a corner they share,
    /// each face continued until it reaches the other's surface, both cut where they meet and
    /// sewn there (saved as `"each_other"`; natural, tangent or curvature).
    EachOther,
}

/// How a fillet's size is given.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FilletStyle {
    #[default]
    Constant,
    /// A constant round replacing a straight chamfer. The face picks are its two
    /// planar supports followed by the named chamfer face to heal on rebuild.
    AcrossChamfer,
    /// Replace a flat end with a round tangent to the end and both parallel sides.
    FullRound,
    /// `radius` is the chord: the width across the blend.
    Chord,
    /// The feature's `radius` stores Distance 1. Both distances are measured along
    /// their faces from the edge. Flipping swaps which face receives each distance.
    TwoDistance {
        #[walk(length = "Distance 2")]
        distance2: Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
    },
    /// A G2 blend matches the curvature of both adjacent faces.
    /// `radius` sets the equivalent circular setback.
    Curvature,
    /// `radius` at the end of each edge nearest `start`, `radius2` at the other; `mid` radii at
    /// positions between (0 to 1 from the start end); straight between them, or `smooth`.
    /// With the fillet's `tangent_chain`, "each edge" is each picked edge's tangent chain when
    /// it has two ends: the radius runs along the whole chain in one round.
    Variable {
        #[walk(length = "End radius")]
        radius2: Expr,
        start: Position,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[walk(length = "Mid radius")]
        mid: Vec<(f64, Expr)>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        smooth: bool,
    },
    /// The radius along each edge as a clamped B-spline of the position from the end nearest
    /// `start` (0) to the other (1): `radius` is its first control radius and `radii` the rest,
    /// its degree what `knots` leave (knots = control radii + degree + 1). With the fillet's
    /// `tangent_chain`, "each edge" is each picked edge's tangent chain, as for `Variable`.
    Spline {
        start: Position,
        knots: Vec<f64>,
        #[walk(length = |i: usize, n: usize| if i + 1 == n { "End radius" } else { "Control radius" })]
        radii: Vec<Expr>,
    },
}

/// A fillet radius too large for the geometry around its edges: refused (`Exact`, the default),
/// reduced to the largest that works for all of them (`Reduce`), or tapered along each edge it
/// doesn't fit to the room there, down to zero where a face closes to a point (`Taper`); a
/// warning says what was done. `keep_edge`, which an earlier release wrote for a concave round
/// taller than the wall it rises on, reads as `Exact`: the default fit now builds that round
/// (ending on the wall's top edge, tangent to the floor only), so nothing else is saved for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilletFit {
    #[default]
    #[serde(alias = "keep_edge")]
    Exact,
    Reduce,
    Taper,
}

impl FilletFit {
    pub fn is_exact(&self) -> bool {
        *self == FilletFit::Exact
    }
}

impl FilletStyle {
    pub fn is_constant(&self) -> bool {
        *self == FilletStyle::Constant
    }

    /// What the feature's `radius` is in this style (the label of its parameter).
    pub fn radius_label(&self) -> &'static str {
        match self {
            FilletStyle::Constant | FilletStyle::AcrossChamfer | FilletStyle::FullRound => "Radius",
            FilletStyle::Curvature => "Equivalent radius",
            FilletStyle::Chord => "Chord length",
            FilletStyle::TwoDistance { .. } => "Distance 1",
            FilletStyle::Variable { .. } | FilletStyle::Spline { .. } => "Start radius",
        }
    }

    /// The spline of a [`FilletStyle::Spline`] with its control radii `values` (the first is
    /// the feature's `radius`).
    pub fn spline(knots: &[f64], values: Vec<f64>) -> solidcraft_kernel::RadiusSpline {
        let degree = knots.len().saturating_sub(values.len() + 1);
        solidcraft_kernel::RadiusSpline { degree, knots: knots.to_vec(), radii: values }
    }
}

/// Sketch curves a trim cuts with: chains of the curves `curves` (every curve of the sketch
/// that is not construction geometry when empty) swept along `direction` (the sketch's normal
/// when none) onto the surface, or with `face_normal` dropped square onto it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct TrimCurves {
    pub sketch: SketchId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Dir>,
    /// The curves are projected along the surface's own normal, not along one direction: each
    /// point of a curve goes to its foot on the surface (its nearest point there), wherever
    /// the sketch lies. `direction` then has no say.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub face_normal: bool,
    /// Each spline cuts a flat sheet as one edge where it can, not one per span. Off in designs
    /// saved before this, so that what is built on a span's edge or face still finds it; new
    /// trims turn it on, and an edit keeps what the trim had.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_curves: bool,
}

/// What of the tool body cuts in a Split Body by a face (#9305).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitSheet {
    /// The picked face's surface extended (with its sheet where that does not cut through).
    #[default]
    Extended,
    /// The picked faces exactly as they are, bounded where they end.
    Faces,
    /// Every face of the tool body exactly as it is.
    Body,
}

impl SplitSheet {
    pub fn is_extended(&self) -> bool {
        *self == SplitSheet::Extended
    }
}

/// A face picked by a point on it, on a named body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct FaceAt {
    pub body: BodyName,
    pub point: Position,
}

/// One end of a blend: a body and the points that pick the edges of its boundary chain. With two
/// picks on the same edge the chain is that one edge; more pick a chain that runs on from pick to
/// pick (the order of the picks does not matter).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct BlendSide {
    pub body: BodyName,
    pub edges: Vec<Position>,
}

/// One curve of a boundary surface's network ([`FeatureKind::SurfaceNetwork`]): a chain of a
/// sketch's `curves` (planar or 3D, meeting end to end), a chain of `body`'s edges picked by points
/// on them (`edges`), or a side collapsed to the point `point` (the apex of a three-sided patch).
/// A chain of a surface's open edges may carry `continuity` with the face beside it (G0, the
/// default, G1 or G2). Any curve but a point may instead lie in a `mirror` plane, which the surface
/// leaves square to it. With either, a tangent `strength`: a unit-less expression, a factor on the
/// length of the surface's tangent across the curve (none: 1, the kernel's own length).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct NetworkCurve {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketch: Option<SketchId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<BodyName>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<Position>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<Position>,
    #[serde(default = "patch_g0", skip_serializing_if = "is_g0")]
    pub continuity: Continuity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(unitless = "Tangent strength")]
    pub strength: Option<Expr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<MirrorSide>,
}

/// The mirror plane an edge of a surface lies in, which the surface leaves square to it, so that
/// its mirror image carries on from it smoothly (#40202): `plane`, or with none the plane the edge
/// lies in itself, found again on each evaluation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct MirrorSide {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<PlaneRef>,
}

impl crate::FeatureKind {
    /// The mirror planes picked for this surface's edges (#40202).
    pub fn mirror_planes(&self) -> Vec<&PlaneRef> {
        let sides: Vec<&MirrorSide> = match self {
            crate::FeatureKind::Patch { continuity, .. } => continuity.edges.iter().filter_map(|e| e.mirror.as_ref()).collect(),
            crate::FeatureKind::SurfaceNetwork { u, v, .. } => u.iter().chain(v).filter_map(|c| c.mirror.as_ref()).collect(),
            crate::FeatureKind::SurfaceMatch { mirror, .. } => mirror.iter().collect(),
            _ => Vec::new(),
        };
        sides.into_iter().filter_map(|side| side.plane.as_ref()).collect()
    }
}

/// How a patch on a loop of edges meets the faces beside the loop: every edge with `all`, but the
/// edges picked in `edges` with their own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct PatchContinuity {
    #[serde(default = "patch_g0", skip_serializing_if = "is_g0")]
    pub all: Continuity,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<EdgeContinuity>,
}

/// One edge of a patch's loop (a point on it) and how the patch meets the face beside it, or with
/// `mirror` the mirror plane the edge lies in (`g` is then G0: the face beside it asks nothing).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct EdgeContinuity {
    pub edge: Position,
    pub g: Continuity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<MirrorSide>,
}

impl Default for PatchContinuity {
    fn default() -> PatchContinuity {
        PatchContinuity { all: Continuity::G0, edges: Vec::new() }
    }
}

impl PatchContinuity {
    /// G0 everywhere: the patch only meets its edges.
    pub fn is_g0(&self) -> bool {
        self.all == Continuity::G0 && self.edges.iter().all(|e| e.g == Continuity::G0 && e.mirror.is_none())
    }
}

fn patch_g0() -> Continuity {
    Continuity::G0
}

fn is_g0(g: &Continuity) -> bool {
    *g == Continuity::G0
}

/// The continuity a blend repeats by default: the tangent plane on both sides.
/// The stations a boundary patch carries by default.
fn boundary_samples() -> usize {
    BOUNDARY_SAMPLES
}

/// The stations a boundary patch carries when a design does not say.
pub const BOUNDARY_SAMPLES: usize = 25;

fn blend_orders() -> [Continuity; 2] {
    [Continuity::G1, Continuity::G1]
}

/// The continuity a match holds by default: position, tangent plane and curvature.
fn match_order() -> Continuity {
    Continuity::G2
}

/// A fairing's defaults for a design that leaves them out: the whole least-squares step at a
/// time, and the boundary held (the row next to each edge too, so the face still meets its
/// neighbours in tangent).
fn fair_strength() -> f64 {
    1.0
}
fn fair_iterations() -> u32 {
    1
}
fn fair_keep_edges() -> bool {
    true
}

/// Triangles of one imported mesh body (millimetres). The arrays are shared by clones: every
/// edit keeps the design as it was for undo, and a scanned part's triangles (hundreds of
/// megabytes) are not copied for that.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeshData {
    pub name: String,
    /// x, y, z per vertex.
    pub positions: std::sync::Arc<[f64]>,
    /// Three vertex indices per triangle.
    pub triangles: std::sync::Arc<[u32]>,
    /// Unit shading normals, x/y/z for each triangle corner. Empty means flat shading.
    /// Independent of the welded positions and the geometric boundary certificate.
    #[serde(default, skip_serializing_if = "<[f64]>::is_empty")]
    pub corner_normals: std::sync::Arc<[f64]>,
    /// Two vertex indices per fan diagonal: a side a polygon fan split added inside a face
    /// (an OBJ's `f` with more than three corners), which the viewport does not draw as an
    /// edge. Empty when the source had none; older designs have none and draw as they did.
    #[serde(default, skip_serializing_if = "<[u32]>::is_empty")]
    pub fan_diagonals: std::sync::Arc<[u32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
}

/// The same mesh: shared arrays are the same without reading them, so the dirty check and
/// autosave after an edit elsewhere do not walk a scan's millions of coordinates. Arrays that
/// are not shared compare value by value, as before. Coordinates are finite (a design that
/// holds others does not load), so the shortcut only skips work.
impl PartialEq for MeshData {
    fn eq(&self, other: &Self) -> bool {
        use std::sync::Arc;
        self.name == other.name
            && self.color == other.color
            && (Arc::ptr_eq(&self.triangles, &other.triangles) || self.triangles == other.triangles)
            && (Arc::ptr_eq(&self.positions, &other.positions) || self.positions == other.positions)
            && (Arc::ptr_eq(&self.corner_normals, &other.corner_normals) || self.corner_normals == other.corner_normals)
            && (Arc::ptr_eq(&self.fan_diagonals, &other.fan_diagonals) || self.fan_diagonals == other.fan_diagonals)
    }
}

impl MeshData {
    /// Explicitly generate crease-aware shading for an existing imported source.
    /// Coordinates, triangle indices, topology and body identity remain unchanged.
    pub fn generate_crease_normals(&mut self, angle_degrees: f64) -> crate::Result<()> {
        if !angle_degrees.is_finite()
            || !(0.0..=180.0).contains(&angle_degrees)
            || !self.positions.len().is_multiple_of(3)
            || !self.triangles.len().is_multiple_of(3)
        {
            return Err(crate::DocError::Invalid("mesh crease angle must be between 0 and 180 degrees with complete triangles".into()));
        }
        let allocation = |_| crate::DocError::Invalid("could not reserve mesh normal generation".into());
        let mut positions = Vec::new();
        positions.try_reserve_exact(self.positions.len() / 3).map_err(allocation)?;
        positions.extend(self.positions.as_chunks::<3>().0.iter().map(|p| cad_values::Vec3::new(p[0], p[1], p[2])));
        let mut triangles = Vec::new();
        triangles.try_reserve_exact(self.triangles.len() / 3).map_err(allocation)?;
        triangles.extend_from_slice(self.triangles.as_chunks::<3>().0);
        let mesh = solidcraft_geom::Mesh { positions, triangles, ..Default::default() };
        let normals = mesh.crease_corner_normals(angle_degrees.to_radians(), None).map_err(crate::DocError::Invalid)?;
        let count = normals.len().checked_mul(9).ok_or_else(|| crate::DocError::Invalid("mesh normal count overflow".into()))?;
        let mut values = Vec::new();
        values.try_reserve_exact(count).map_err(allocation)?;
        values.extend(normals.iter().flatten().flat_map(|n| [n.x, n.y, n.z]));
        self.corner_normals = values.into();
        Ok(())
    }
}

/// A single point excluded from a sketch followed via [`SketchPoints::point_features`].
/// Stored by its sketch feature id and the point's own id so it stays excluded across sketch
/// edits while newly added points in the sketch still get holes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct ExcludedSketchPoint {
    pub sketch: FeatureId,
    pub point: String,
}

/// Points of a sketch, by id, and/or upstream sketch features whose live hole-site points are
/// resolved dynamically on every rebuild.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct SketchPoints {
    #[serde(default)]
    pub sketch: SketchId,
    #[serde(default)]
    pub ids: Vec<String>,
    /// Upstream sketch features whose live hole-site points (standalone points and circle centres)
    /// are resolved dynamically alongside `sketch` / `ids`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub point_features: Vec<FeatureId>,
    /// Individual points excluded from sketches followed via `point_features`, kept by each
    /// point's own id so taking a point out persists across sketch edits while new points still
    /// get holes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_points: Vec<ExcludedSketchPoint>,
    /// Drill the other way: away from the side the holes would go into by themselves.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
    /// A Single hole snapped to this one point (#2110): drilled at the point as it moves, along
    /// the hole's `direction` (into the face it was placed on) rather than across the sketch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub single: bool,
    /// A Single hole at a point off the face it was placed on, such as a point of a sketch on
    /// another plane or a projected circle centre (#34771): the point moves along the hole's
    /// `direction` onto the plane of that face, which the hole's `position` picks, and the hole
    /// is drilled there. Both the point and the face are followed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub onto_face: bool,
    /// Keep the old position-numbered face names while the original selection is intact.
    /// Once a point is gone, those names would refer to other holes, so use point names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy_face_roles: bool,
}

/// The ids of the points in `sketch` that count as hole sites: standalone points and circle or
/// ellipse centres, excluding line/arc/spline/conic endpoints, arc centres without a concentric
/// circle/ellipse, construction-rectangle centres, circular-pattern centres, construction points,
/// and the sketch origin.
/// The points of a sketch a hole drills at when only the sketch is given (matching the legacy
/// `solid.hole` rule, which keeps construction circle and ellipse centres).
pub fn sketch_hole_point_ids(sketch: &solidcraft_sketch::Sketch) -> Vec<String> {
    sketch_hole_point_ids_inner(sketch, true)
}

/// The points of an upstream sketch followed via `point_features`: excludes centres that belong
/// only to construction circles or ellipses (while keeping centres shared with regular geometry).
pub fn sketch_point_feature_hole_ids(sketch: &solidcraft_sketch::Sketch) -> Vec<String> {
    sketch_hole_point_ids_inner(sketch, false)
}

/// Whether hole-site point `pid` (point id or circle-centre ref) in `sketch` (feature `sketch_id`)
/// is excluded by `excluded`. Matches both by the point's own `id` and by resolving any ref stored
/// in `excluded` against `sketch`.
pub fn sketch_point_is_excluded(excluded: &[ExcludedSketchPoint], sketch_id: u64, pid: &str, sketch: &solidcraft_sketch::Sketch) -> bool {
    let target_idx = sketch.resolve_point(pid);
    let target_id = target_idx.and_then(|i| sketch.points.get(i)).map(|p| p.id.as_str());
    excluded.iter().filter(|e| e.sketch.0 == sketch_id).any(|e| {
        e.point == pid || target_id.is_some_and(|id| e.point == id) || target_idx.is_some_and(|idx| sketch.resolve_point(&e.point) == Some(idx))
    })
}

fn sketch_hole_point_ids_inner(sketch: &solidcraft_sketch::Sketch, include_construction_closed_centres: bool) -> Vec<String> {
    let mut ends: Vec<usize> = Vec::new();
    // An arc's centre (a filleted corner's, say) is geometry of the arc, not a hole site, unless a
    // circle or ellipse is centred there too.
    let closed_centres: Vec<usize> = sketch
        .curves
        .iter()
        .filter(|curve| include_construction_closed_centres || !curve.construction)
        .filter_map(|curve| match &curve.kind {
            solidcraft_sketch::CurveKind::Circle { c, .. } | solidcraft_sketch::CurveKind::Ellipse { c, .. } => Some(*c),
            _ => None,
        })
        .collect();
    for c in &sketch.curves {
        match &c.kind {
            solidcraft_sketch::CurveKind::Circle { c: centre, .. } => {
                if !include_construction_closed_centres && c.construction && !closed_centres.contains(centre) {
                    ends.push(*centre);
                }
            }
            solidcraft_sketch::CurveKind::Arc { c: centre, a, b } => {
                ends.extend([*a, *b]);
                if !closed_centres.contains(centre) {
                    ends.push(*centre);
                }
            }
            solidcraft_sketch::CurveKind::Line { a, b } => ends.extend([*a, *b]),
            solidcraft_sketch::CurveKind::Ellipse { c: centre, m, .. } => {
                ends.push(*m);
                if !include_construction_closed_centres && c.construction && !closed_centres.contains(centre) {
                    ends.push(*centre);
                }
            }
            solidcraft_sketch::CurveKind::Spline { pts, .. } => ends.extend(pts.iter().copied()),
            solidcraft_sketch::CurveKind::Conic { a, b, apex, .. } => ends.extend([*a, *b, *apex]),
        }
    }
    // A construction rectangle's centre sits at the midpoint of its construction diagonal: it is
    // the rectangle's reference geometry, not a hole site. It counts as that only when the diagonal
    // closes a rectangle: each of its ends has exactly two other lines, the four reach the same two
    // corners, and every line at any of the four corners (the edges and both diagonals) is
    // construction.
    let lines: Vec<(&solidcraft_sketch::Curve, [usize; 2])> = sketch
        .curves
        .iter()
        .filter_map(|c| match &c.kind {
            solidcraft_sketch::CurveKind::Line { a, b } => Some((c, [*a, *b])),
            _ => None,
        })
        .collect();
    let at = |v: usize| lines.iter().filter(move |(_, e)| e.contains(&v));
    let construction_rectangle_centre = |l: usize| -> bool {
        let Some(diag) = sketch.curves.get(l) else { return false };
        let solidcraft_sketch::CurveKind::Line { a, b } = &diag.kind else { return false };
        let (a, b) = (*a, *b);
        let far = |v: usize| -> Vec<usize> {
            let mut f: Vec<usize> = at(v).filter(|(_, e)| *e != [a, b] && *e != [b, a]).map(|(_, e)| if e[0] == v { e[1] } else { e[0] }).collect();
            f.sort_unstable();
            f
        };
        let (fa, fb) = (far(a), far(b));
        fa.len() == 2 && fa == fb && !fa.contains(&a) && !fa.contains(&b) && [a, b, fa[0], fa[1]].iter().all(|&v| at(v).all(|(c, _)| c.construction))
    };
    for con in &sketch.constraints {
        if let solidcraft_sketch::ConstraintKind::Midpoint { p, l } = &con.kind
            && construction_rectangle_centre(*l)
        {
            ends.push(*p);
        }
    }
    // A circular pattern's centre (whether made for the pattern, a lone guide point, or a
    // construction or projected circle's or ellipse's centre) is rotation reference geometry, not
    // a hole site, unless an authored regular circle or ellipse is centred there or the point is
    // itself patterned as a standalone point.
    let mut circular_centres: Vec<usize> = sketch
        .patterns
        .iter()
        .filter_map(|pat| match &pat.kind {
            solidcraft_sketch::SketchPatternKind::Circular { center, .. } => sketch.resolve_point(center),
            solidcraft_sketch::SketchPatternKind::Rectangular { .. } => None,
        })
        .chain(sketch.constraints.iter().filter_map(|con| match &con.kind {
            solidcraft_sketch::ConstraintKind::PatternPoint { center: Some(c), .. } => Some(*c),
            _ => None,
        }))
        .collect();
    circular_centres.sort_unstable();
    circular_centres.dedup();
    let regular_closed_at = |pt: usize| {
        sketch.curves.iter().any(|cu| {
            !cu.construction
                && cu.link.is_none()
                && matches!(
                    &cu.kind,
                    solidcraft_sketch::CurveKind::Circle { c: cc, .. } | solidcraft_sketch::CurveKind::Ellipse { c: cc, .. } if *cc == pt
                )
        })
    };
    let construction_closed_at = |pt: usize| {
        sketch.curves.iter().any(|cu| {
            cu.construction
                && matches!(
                    &cu.kind,
                    solidcraft_sketch::CurveKind::Circle { c: cc, .. } | solidcraft_sketch::CurveKind::Ellipse { c: cc, .. } if *cc == pt
                )
        })
    };
    let patterned_point = |c: usize| {
        sketch.patterns.iter().any(|pat| {
            let seeds: Vec<usize> =
                pat.entities.iter().filter(|id| sketch.curve_index(id).is_none()).filter_map(|id| sketch.resolve_point(id)).collect();
            seeds.contains(&c)
                || pat
                    .instances
                    .iter()
                    .flat_map(|inst| &inst.points)
                    .any(|(seed, copy)| sketch.resolve_point(copy) == Some(c) && sketch.resolve_point(seed).is_some_and(|s| seeds.contains(&s)))
        }) || sketch.constraints.iter().any(|con| {
            matches!(&con.kind, solidcraft_sketch::ConstraintKind::PatternPoint { p, q, .. }
            if (*p == c || *q == c) && !sketch.curves.iter().any(|cu| cu.kind.uses(*p)))
        })
    };
    for c in circular_centres {
        if !ends.contains(&c) && !regular_closed_at(c) && !patterned_point(c) {
            ends.push(c);
        }
        if let Some(pc) = sketch.point(c) {
            for (i, p) in sketch.points.iter().enumerate() {
                if solidcraft_kernel::curves::ordered_nearby_points(&[p.pos], &[pc], 1e-6, 16).unwrap_or(false)
                    && (p.link.is_some() || construction_closed_at(i))
                    && !ends.contains(&i)
                    && !regular_closed_at(i)
                    && !patterned_point(i)
                {
                    ends.push(i);
                }
            }
        }
    }
    // A point marked construction (#18448) is reference geometry too.
    sketch.points.iter().enumerate().filter(|(i, p)| p.id != "origin" && !p.construction && !ends.contains(i)).map(|(_, p)| p.id.clone()).collect()
}

/// A component: a node of the design tree that owns sketches, features and bodies. The root
/// (id 0) is the design itself and is not stored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub id: u64,
    /// Optional identification colour, separate from normal appearances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identification_color: Option<[u8; 3]>,
    /// Creation sequence used to select an automatic identification colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identification_color_index: Option<u64>,
    pub name: String,
    /// Parent component (0 = the root).
    #[serde(default)]
    pub parent: u64,
    /// The definition's part properties (part number, description, revision…) and other tools'
    /// data, under the same rules as the design's own `metadata`. Every occurrence shares them;
    /// the bill of materials reads them.
    #[serde(default, skip_serializing_if = "crate::Metadata::is_empty")]
    pub metadata: crate::Metadata,
    /// Free text properties of the definition (material grade, finish, supplier…), by name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub properties: std::collections::BTreeMap<String, String>,
    /// Derives two drawing properties from the current name. Explicit properties take precedence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_split: Option<ComponentNameSplit>,
    /// Keeps this component's features (and its children's) out of the History bar (#10393).
    /// The features still rebuild and the component still shows in the Browser; imported copies
    /// whose features only exist to rebuild the copy can carry this flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub history_hidden: bool,
    /// Mass values that replace those worked out from its bodies, for robot exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_override: Option<PhysicalOverride>,
}

/// An opt-in rule for deriving two custom drawing properties from a component name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentNameSplit {
    /// Literal separator, with the first occurrence dividing the name.
    pub separator: String,
    /// Property that reads the text before the separator.
    pub left_property: String,
    /// Property that reads the text after the separator, including any further separators.
    pub right_property: String,
}

impl ComponentNameSplit {
    /// The property value for `key`, where both halves of the name contain text.
    pub fn property<'a>(&self, name: &'a str, key: &str) -> Option<&'a str> {
        if self.separator.is_empty() || self.left_property == self.right_property {
            return None;
        }
        let (left, right) = name.split_once(self.separator.as_str())?;
        let (left, right) = (left.trim(), right.trim());
        if left.is_empty() || right.is_empty() {
            return None;
        }
        if key == self.left_property {
            Some(left)
        } else if key == self.right_property {
            Some(right)
        } else {
            None
        }
    }
}

/// The saved visual style of a body that overrides the 3D view's style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyVisualStyle {
    ShadedWithEdges,
    Shaded,
    Wireframe,
    ShadedWithHiddenEdges,
}

impl BodyVisualStyle {
    /// The index used by the viewport's visual style menu.
    pub fn index(self) -> u8 {
        match self {
            Self::ShadedWithEdges => 0,
            Self::Shaded => 1,
            Self::Wireframe => 2,
            Self::ShadedWithHiddenEdges => 3,
        }
    }

    /// The style name used by commands and the saved design.
    pub fn name(self) -> &'static str {
        match self {
            Self::ShadedWithEdges => "shaded_with_edges",
            Self::Shaded => "shaded",
            Self::Wireframe => "wireframe",
            Self::ShadedWithHiddenEdges => "shaded_with_hidden_edges",
        }
    }
}

/// What a body looks like to a simulator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollisionShape {
    /// The export decides.
    #[default]
    Auto,
    /// `convex_hull`, which development builds wrote, reads as a mesh.
    #[serde(alias = "convex_hull")]
    Mesh,
    Box,
    Cylinder,
    Sphere,
    /// No collision: a screw, a cosmetic part.
    None,
}

impl CollisionShape {
    pub fn parse(text: &str) -> Option<CollisionShape> {
        Some(match text {
            "auto" => CollisionShape::Auto,
            "mesh" => CollisionShape::Mesh,
            "box" => CollisionShape::Box,
            "cylinder" => CollisionShape::Cylinder,
            "sphere" => CollisionShape::Sphere,
            "none" => CollisionShape::None,
            _ => return None,
        })
    }
}

/// Measured or catalogue mass values of a component's own bodies (a bought motor modelled as a
/// solid block). Its nested components keep theirs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PhysicalOverride {
    /// kg.
    pub mass: f64,
    /// Centre of mass: mm, in the component's frame. Default: the one worked out from its bodies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub com: Option<[f64; 3]>,
    /// About the centre of mass, kg m², along the component's axes: xx, yy, zz, xy, xz, yz.
    /// Default: the one worked out from its bodies, scaled by the mass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inertia: Option<[f64; 6]>,
}

impl PhysicalOverride {
    /// The largest mass one can hold (kg).
    pub const MAX_MASS: f64 = 1e9;

    /// Whether these are numbers a command accepts, unlike what a hand-edited file could hold.
    /// Every number is at most [`crate::format::MAX_REAL`] either way: a design file refuses
    /// a larger one, so it would save but not open again.
    pub fn is_sane(&self) -> bool {
        let held = |x: &f64| x.is_finite() && x.abs() <= crate::format::MAX_REAL;
        self.mass.is_finite()
            && self.mass > 0.0
            && self.mass <= Self::MAX_MASS
            && self.com.is_none_or(|c| c.iter().all(held))
            && self.inertia.is_none_or(|i| i.iter().all(held) && i[..3].iter().all(|x| *x > 0.0))
    }
}

/// How a loft closes at a sketch point ([`LoftSection::point`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoftTip {
    /// In a point: the walls run straight from the profile to it (a pyramid's or a cone's apex).
    #[default]
    Pointed,
    /// In a dome: the walls leave the profile square to its sketch plane and reach the point
    /// tangent to the plane through it parallel to the profile's, so the tip has no cusp.
    Tangent,
}

impl LoftTip {
    pub fn is_pointed(&self) -> bool {
        *self == LoftTip::Pointed
    }
}

/// One loft section: profiles of a sketch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct LoftSection {
    pub sketch: SketchId,
    #[walk(profiles_of = sketch, when = point.is_none())]
    pub profiles: ProfileSel,
    /// A sketch point instead of a profile (the loft closes to it, as a pyramid's apex).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<String>,
    /// How the loft closes at `point`. Without a point it says nothing.
    #[serde(default, skip_serializing_if = "LoftTip::is_pointed")]
    pub tip: LoftTip,
    /// A flat loop of a 3D sketch instead of a profile (#32026): the ids of the curves of its
    /// outline, sorted, which find it among the sketch's planar 3D loops (`sketch.inspect`'s
    /// `profiles_3d`, picked there by index) however they are numbered; its outline and holes
    /// are the loop's exact curves in its own plane. `profiles` is then the empty index list.
    /// Designs saved before it have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loop_3d: Vec<String>,
}

/// A section of a surface loft: one chain from a sketch (one profile's boundary, or curves
/// meeting end to end).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct SheetSection {
    pub sketch: SketchId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(profiles_of = sketch)]
    pub profiles: Option<ProfileSel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<String>,
    /// A section picked as an edge chain of a body instead of a sketch: `edges` are points on the
    /// chain, and the face the chain bounds is the surface the loft leaves there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<BodyName>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<Position>,
}

/// A connector of a loft (#16528): one point on every section, in the feature's section order,
/// where the loft's walls join. The vertices between two connectors pair as the loft pairs them
/// without connectors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoftConnector {
    pub points: Vec<LoftConnectorPoint>,
    /// Each point is taken at the place of the section nearest it, whichever curve that is on, as
    /// designs saved before #36244 took it: where a section crosses itself that can be another
    /// curve than the one named, and a loft saved then keeps its shape
    /// (`format/pending/loft-connector-curve.rs`). An edit that leaves the connector and the
    /// sections as they were keeps it. Off for a connector given now, which is on the curve it names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nearest: bool,
}

/// A loft connector's point on one section, following the design: on the sketch curve `curve` of
/// the section (its id), at the fraction `at` of that curve's own parameter in its drawn direction
/// (0 at its start, 1 at its end). A sketch curve's parameter runs piece by piece through the
/// pieces it is drawn as (a spline's spans, an ellipse's quarters), each piece an equal share of
/// it, and along each piece by the piece's own parameter. A section picked from a body's edges
/// takes no connector yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoftConnectorPoint {
    pub curve: String,
    pub at: f64,
}

/// How a loft leaves its first section or arrives at its last (#16528), against the loft
/// without it: the direction it leaves in turned by `angle` (degrees, within 85 either way;
/// positive from the section plane's normal towards the outside of the section) and its pull
/// scaled by `strength` (above 0, below 3). Angle 0 and strength 1 is the loft without it, which
/// a feature saves as no value. An end whose `continuity` is above g0 takes a strength alone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoftEndLeave {
    pub angle: f64,
    pub strength: f64,
}

/// A loft's ends are plain when neither has a [`LoftEndLeave`].
fn loft_leave_is_plain(l: &[Option<LoftEndLeave>; 2]) -> bool {
    l.iter().all(Option::is_none)
}

impl LoftEndLeave {
    /// Whether it leaves as the loft without it does: angle 0 and strength 1.
    pub fn is_default(&self) -> bool {
        self.angle == 0.0 && self.strength == 1.0
    }

    /// Whether either of a loft's ends `leave` differently from the loft without them: a saved
    /// angle 0 and strength 1 is no leave.
    pub fn any_set(leave: &[Option<LoftEndLeave>; 2]) -> bool {
        leave.iter().flatten().any(|l| !l.is_default())
    }
}

/// A loft's continuity where a design does not say: both ends G0, the loft of old, which only
/// passes through its sections.
fn loft_plain_continuity() -> [Continuity; 2] {
    [Continuity::G0, Continuity::G0]
}

/// A loft's continuity is plain when it only passes through its sections: both ends G0.
fn loft_continuity_is_plain(c: &[Continuity; 2]) -> bool {
    *c == [Continuity::G0, Continuity::G0]
}

/// A loft's crown is plain when neither end is filled out.
fn loft_crown_is_plain(c: &[f64; 2]) -> bool {
    c.iter().all(|v| *v == 0.0)
}

/// Coil cross-sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoilSection {
    #[default]
    Circular,
    Square,
    /// An equilateral triangle of side `section_size`, its point toward the axis: a thread-like
    /// groove when cut, or a thread when joined.
    Triangle,
}

/// Where a coil's wire ends: in a plane through the axis, or square to the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoilEndCut {
    #[default]
    Axial,
    Square,
}

impl CoilEndCut {
    fn is_axial(&self) -> bool {
        *self == Self::Axial
    }
}

/// How a coil was sized when it was made: which two of revolutions, height and pitch the dialog
/// took, the height as typed and what the height measures (#31021, #20674, #20736). Kept with
/// the feature so editing reopens the coil as it was made; the built coil reads only `pitch` and
/// `turns`. Its expressions are not inputs: they are what the dialog was given, and a walked
/// height would name a parameter the coil does not take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoilSizing {
    /// The dialog's Size by: `height_pitch` is height and pitch, `height_revolutions` is height
    /// and revolutions; absent is revolutions and pitch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_by: Option<String>,
    /// The height as typed, as an expression, before it worked out the turns; a parameter-driven
    /// height keeps its parameter here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<Expr>,
    /// What the height measures: absent or `center_line` is the helix's centre line, `overall`
    /// the coil end to end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_measure: Option<String>,
}

impl crate::walk::Walk for CoilSizing {}

fn is_zero_i8(v: &i8) -> bool {
    *v == 0
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// A parameter that is left out when it is 0 (an optional shape knob).
pub(crate) fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Where a hole's depths (`depth`, a counterbore's `cb_depth`) are measured from (#21556).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleMeasure {
    /// The face the hole enters, where the position is snapped onto the surface: as holes always
    /// measured.
    #[default]
    EntryFace,
    /// The hole's own position, along its axis: above the entry face the depths reach that much
    /// less far into the material, below it (inside the body) that much further.
    Position,
}

impl HoleMeasure {
    /// Whether this is the default, which a hole leaves out of its saved form.
    pub fn is_default(&self) -> bool {
        *self == Self::EntryFace
    }
}

/// Hole shapes.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HoleKind {
    /// Plain hole; blind holes get a drill point when `tip_angle` is set.
    #[default]
    Simple,
    Drilled {
        #[walk(angle = "Tip angle")]
        tip_angle: Expr,
    },
    Counterbore {
        #[walk(length = "Counterbore diameter")]
        cb_diameter: Expr,
        #[walk(length = "Counterbore depth")]
        cb_depth: Expr,
        /// Optional drill point below the narrow cylindrical bore; absent stays flat.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Tip angle")]
        tip_angle: Option<Expr>,
        /// Printing aid: two bridge layers this thick below the counterbore's floor (a slot along
        /// X, then a square), so a printer bridges the step instead of sagging into it. Absent:
        /// a plain counterbore.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Bridge layer")]
        bridge: Option<Expr>,
    },
    Countersink {
        #[walk(length = "Countersink diameter")]
        cs_diameter: Expr,
        #[walk(angle = "Countersink angle")]
        cs_angle: Expr,
        /// Optional drill point, independent of the entry countersink.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(angle = "Tip angle")]
        tip_angle: Option<Expr>,
        /// Optional cylindrical access pocket above the countersink cone, from the entry face down
        /// to the cone's rim; absent (or 0): the cone starts at the entry face.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Head clearance")]
        head_clearance: Option<Expr>,
    },
}

/// A seat on the far side of a hole (#17908), cut into the face the hole comes out of: the same
/// shapes as a near-side counterbore or countersink, sized and measured from that face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HoleSeat {
    Counterbore {
        #[walk(length = "Far counterbore diameter")]
        cb_diameter: Expr,
        /// From the face the hole comes out of, back into the material.
        #[walk(length = "Far counterbore depth")]
        cb_depth: Expr,
    },
    Countersink {
        #[walk(length = "Far countersink diameter")]
        cs_diameter: Expr,
        #[walk(angle = "Far countersink angle")]
        cs_angle: Expr,
    },
}

/// What a clearance hole was sized from (#17948), by the names the Hole window lists: the bolt
/// size (`M4`, whatever way `solid.hole` was given it), the ISO 273 fit (`close`, `normal` or
/// `loose`) and the standard of the screw head its counterbore or countersink was sized to
/// (`ISO 4762`), if any. A tapped hole has none. The diameter and the recess the hole has are
/// its own fields; these say what they were made from. A size from the table or the head follows
/// the bolt and the allowance while its field stands as it was given (#36051): a size given is
/// the hole's own, and a field given back the text it had follows again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct HoleClearance {
    pub size: String,
    pub fit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The `diameter` the table gave for a `size` given as a text parameter or words expression
    /// (`screw`): while the hole's `diameter` is this text, it is drilled at ISO 273's hole for the
    /// size the parameter comes to now. None: the size is written out, or the diameter was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_diameter: Option<String>,
    /// The counterbore's or countersink's diameter `head` gave: while the near recess's diameter is
    /// this text, it grows by the hole's allowance as the hole does. None: no head, or the recess's
    /// diameter was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_diameter: Option<String>,
    /// The same for the far seat, the head's recess again (`far: "same"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far_head_diameter: Option<String>,
}

/// The press-in hardware a sheet metal hole is for (#17752), kept so that a drawing's hole
/// callout or table can name it: its kind, its thread as written (`M3`), its length when it has
/// one (a stud's or a standoff's) and the id of the part (`nut.m3`, see
/// [`crate::hardware_catalog::HardwareSize::part`]) that a component can stand for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct Hardware {
    pub kind: crate::hardware_catalog::HardwareKind,
    pub thread: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Hardware length")]
    pub length: Option<Expr>,
    pub part: String,
}

/// A Single hole's reference edge (#37): a point on a straight edge of the hole's face, and the
/// distance of the hole's centre from that edge's line, in the face's plane. With `circle`, the
/// edge is a circle or an arc instead (#18047): the centre goes on the circle's centre, moved by
/// the offset, and `distance` is not used.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct HoleReference {
    pub edge: Position,
    #[walk(length = "Reference distance")]
    pub distance: Expr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle: Option<CircleOffset>,
}

/// How far a hole's centre (or a cylinder's base centre) sits from the centre of its reference
/// circle (#18047), on the hole's face, square to the circle's axis, in the circle's frame
/// ([`crate::hole_reference::circle_frame`]). Both 0 places it on the centre.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct CircleOffset {
    #[walk(length = "Offset X")]
    pub x: Expr,
    #[walk(length = "Offset Y")]
    pub y: Expr,
}

/// The end of a rectangular pattern direction. The offset is measured towards the seed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternEnd {
    pub target: GeoRef,
    pub offset: Expr,
}

/// A placement in a rectangular grid or along a row, followed by any nested pattern steps.
/// Every step stores its source pattern feature ID (0 for the first step), and its two
/// zero-based indices. A one-direction layout uses the first index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PatternStep(pub FeatureId, pub usize, pub usize);

/// One level of a grid of copies a Pattern or Mirror keeps ([`Feature::copy_places`]): the feature
/// that lays it out (0 for the one that keeps it), how many copies it makes besides the original,
/// and how many positions its grid has along Direction 2 (1 for a row, a circle, a path or a mirror).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CopyLevel(pub FeatureId, pub usize, pub usize);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PatternAddress {
    /// An authoring selector, resolved to `Steps` before the feature is stored.
    /// Instance 1 is the original; the first copy is 2.
    Ordinal(usize),
    Steps(Vec<PatternStep>),
}

/// A copy's stable placement, source feature, and semantic source member.
/// For body patterns the source feature is 0; the key stores the body and occurrence path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PatternMember(pub PatternAddress, pub FeatureId, pub PatternMemberKey);

/// A numeric command selector is resolved once, before the feature is stored.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PatternMemberKey {
    Index(usize),
    Stable(PatternMemberIdentity),
}

/// Persistent source identity, independent of the current ordering of tools or bodies.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PatternMemberIdentity {
    Single,
    SketchPoint { sketch: SketchId, point: String },
    Profile { sketch: SketchId, curves: Vec<String> },
    Body { body: BodyName, path: Vec<u64> },
}

/// A placement exists even when all its source members are temporarily unavailable.
#[derive(Clone, Debug)]
pub struct PatternGroupChoice {
    pub number: usize,
    pub address: PatternAddress,
}

#[derive(Clone, Debug)]
pub struct PatternMemberChoice {
    pub member: PatternMember,
    pub index: usize,
    pub number: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PatternCatalogue {
    pub groups: Vec<PatternGroupChoice>,
    pub members: Vec<PatternMemberChoice>,
    /// Source tools with no certified persistent per-opening identity.
    pub unavailable_members: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PatternMarkerInfo {
    /// Active instance addresses, including instances with no individually selectable member.
    pub groups: Vec<PatternGroupChoice>,
    pub markers: Vec<PatternMarker>,
    pub unavailable_members: usize,
}

/// The selectable positions of one copy. Some cuts have two entrances.
#[derive(Clone, Debug)]
pub struct PatternMarker {
    pub member: PatternMember,
    /// Current source selector, for display only; persistent selections use `member`.
    pub index: usize,
    pub slot: usize,
    pub positions: [Vec3; 2],
}

/// Pattern layouts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PatternKind {
    Rectangular {
        dir1: Dir,
        #[walk(unitless = "Quantity")]
        count1: Expr,
        #[walk(length = "Spacing")]
        spacing1: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dir2: Option<Dir>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Quantity 2")]
        count2: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Spacing 2")]
        spacing2: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference1: Option<Box<PatternEnd>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference2: Option<Box<PatternEnd>>,
        /// Persistent whole-placement exclusions. The original always stays.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<PatternAddress>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip_members: Vec<PatternMember>,
        #[serde(default, skip_serializing_if = "default_pattern_alignment")]
        alignment: solidcraft_sketch::PatternAlignment,
        #[serde(default, skip_serializing_if = "default_pattern_alignment")]
        alignment2: solidcraft_sketch::PatternAlignment,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed2: bool,
        /// What sets the first direction's copies (#8523): count and spacing (as before), count
        /// and `extent1`, or spacing and `extent1`. The value it doesn't use is kept, so
        /// switching back finds it.
        #[serde(default, skip_serializing_if = "PatternDistance::is_default")]
        distance1: PatternDistance,
        /// What sets the second direction's copies.
        #[serde(default, skip_serializing_if = "PatternDistance::is_default")]
        distance2: PatternDistance,
        /// The distance from the first copy to the last along the first direction, for the
        /// distance types with an extent. With count_total this includes the seed width.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Extent")]
        extent1: Option<Expr>,
        /// The extent along the second direction.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Extent 2")]
        extent2: Option<Expr>,
        /// Spacing and extent: one more copy exactly at the extent's end when the spacing doesn't
        /// divide it, so only the last gap is shorter.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        copy_at_end1: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        copy_at_end2: bool,
        /// Count and spacing list: the gaps between neighbours along the first direction, used
        /// in turn and from the start again, so `10; 20; 30` with a count of 5 puts the copies
        /// at 10, 30, 60 and 70.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[walk(length = "Spacing list")]
        spacing_list1: Vec<Expr>,
        /// The spacing list along the second direction.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[walk(length = "Spacing list 2")]
        spacing_list2: Vec<Expr>,
    },
    Circular {
        /// A point on the axis the copies turn about: numbers, or length expressions it follows
        /// as the parameters change (#10852).
        #[serde(with = "point_expr")]
        #[walk(placement)]
        origin: PointExpr,
        axis: Dir,
        #[walk(unitless = "Quantity")]
        count: Expr,
        /// Total angle (360 deg = evenly around).
        #[walk(angle = "Total angle")]
        angle: Expr,
        #[serde(default, skip_serializing_if = "default_pattern_alignment")]
        alignment: solidcraft_sketch::PatternAlignment,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
        /// The edge or round face of the model the copies turn about, found again on each
        /// evaluation ([`crate::construct::model_axis`]); `origin` and `axis` are where it was
        /// when picked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis_ref: Option<GeoRef>,
        /// A construction axis the copies turn about, by id (#28953), followed when it moves;
        /// `origin` and `axis` are where it was when the pattern was made.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis_feature: Option<FeatureId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<PatternAddress>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip_members: Vec<PatternMember>,
    },
    /// Copies along a chain of sketch curves, or along a chain of a body's edges: instance k
    /// moves by path(s + k·spacing) − path(s). `s` is the start point when one is set. With none,
    /// a pattern made now (`from_seed`) uses where the patterned bodies sit on the path, and one
    /// saved before uses the path's start. A pattern of features uses where those features sit
    /// either way (#18476); one of only fillets or chamfers, which have no centre of their own,
    /// or whose centre cannot be found, uses the path's start.
    Path {
        path_sketch: SketchId,
        path: Vec<String>,
        /// The path on a body's edges, instead of the curves of `path_sketch` (#16084): the body
        /// and a point on each edge of the chain. The path starts at the chain's end nearest
        /// the first point; a closed chain starts at its point nearest the first point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path_body: Option<BodyName>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path_edges: Vec<Position>,
        #[walk(unitless = "Quantity")]
        count: Expr,
        /// Distance along the path between instances, or the whole extent when `extent`.
        #[walk(length = "Distance")]
        spacing: Expr,
        /// `spacing` is the distance from the first to the last instance.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extent: bool,
        /// Space the instances over the remaining path, or a full lap for a closed chain.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        even_spacing: bool,
        /// Run from the path's other end.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// Turn copies with the path's direction (else they keep their orientation).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        orient: bool,
        /// The start point: how far along the path (from the end `flip` starts at) the original
        /// sits; the copies are measured from there. `None`: the path's start.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Start point")]
        start: Option<Expr>,
        /// The start point as a fraction of the path's length (0 to 1), so it keeps its place
        /// when the path's length changes. Used instead of `start` when set.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(unitless = "Start point (0 to 1)")]
        start_fraction: Option<Expr>,
        /// With `orient`, carry the copies with a rotation-minimising frame along the path, so on
        /// a 3D path they keep the original's relation to it. Every Pattern on Path made now sets
        /// it; one saved before it existed turns its copies about the sketch's normal only, as it
        /// did then (the same on a flat path).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        follow_frame: bool,
        /// With no start point, measure the copies from where the patterned bodies sit on the
        /// path, so they follow it instead of keeping the offset from its start (#22097). Every
        /// Pattern on Path made now sets it. One saved before measures its bodies from the path's
        /// start. A pattern of features measures from where those features sit even when this is
        /// false: the flag only recorded the body rule (#18476). Only fillets or chamfers, or
        /// features whose centre cannot be found, measure from the path's start. On a closed path the copies
        /// continue past the end onto the start, either way. On an open path, copies measured
        /// from the bodies or the features carry on straight past its ends.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_seed: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<PatternAddress>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip_members: Vec<PatternMember>,
        /// `spacing` is the straight distance from each copy's start to the next one's, both on
        /// the path, instead of the distance along it: a chain's links on their pins. With
        /// `orient` each copy also lies along the line to the next one's start.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        straight_spacing: bool,
    },
}

pub use solidcraft_sketch::PatternDistance;

fn default_pattern_alignment(alignment: &solidcraft_sketch::PatternAlignment) -> bool {
    *alignment == solidcraft_sketch::PatternAlignment::Right
}

fn z_axis() -> Dir {
    Dir(Vec3::Z)
}

/// A point whose coordinates are length expressions (`["basin_width / 2", "10 mm", "0"]`), so
/// it follows parameter changes. Primitives are placed by one.
pub type PointExpr = [Expr; 3];

/// A point as expressions (plain numbers, mm).
pub fn point_expr(p: Vec3) -> PointExpr {
    [Expr::new(format!("{}", p.x)), Expr::new(format!("{}", p.y)), Expr::new(format!("{}", p.z))]
}

/// A direction whose components are unitless expressions (`["0", "-sin(t)", "-cos(t)"]`), so it
/// turns as the parameters change. Saved as a [`PointExpr`] is; normalized when evaluated.
pub type DirExpr = [Expr; 3];

/// A direction as expressions (plain numbers).
pub fn dir_expr(d: Vec3) -> DirExpr {
    point_expr(d)
}

/// The direction `d` holds when each component is a plain number, normalized; `None` when one
/// is an expression or it is zero.
pub fn literal_dir(d: &DirExpr) -> Option<Vec3> {
    let num = |e: &Expr| e.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let [x, y, z] = d;
    unit_direction(Vec3::new(num(x)?, num(y)?, num(z)?))
}

/// `v` as a unit direction, however short it is: scaled by its largest component first, so
/// only a vector that is exactly zero (or not finite) has none (#18822). The kernel makes it
/// unit (`solidcraft_kernel::points::unit_direction`).
pub fn unit_direction(v: Vec3) -> Option<Vec3> {
    solidcraft_kernel::points::unit_direction([v.x, v.y, v.z]).map(Vec3::from)
}

fn z_axis_expr() -> DirExpr {
    dir_expr(Vec3::Z)
}

fn origin_point_expr() -> PointExpr {
    point_expr(Vec3::new(0.0, 0.0, 0.0))
}

/// How a [`FeatureKind::SolidSweep`] carries its tool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SolidSweepMotion {
    /// Along the curves of a sketch, without turning.
    #[default]
    Path,
    /// In a straight line.
    Slide,
    /// About an axis, up to a whole turn.
    Turn,
    /// About an axis while rising along it.
    Screw,
}

/// Reads the `turn` of a box, a wedge or a scale: `null` or nothing is no turn; anything that is not a 4 x 4 matrix of
/// numbers is refused in words that name `turn`, instead of a bare shape error.
fn read_box_turn<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<crate::Mat>, D::Error> {
    use serde::Deserialize;
    match Option::<serde_json::Value>::deserialize(d)? {
        None => Ok(None),
        Some(v) => crate::Mat::deserialize(v)
            .map(Some)
            .map_err(|e| serde::de::Error::custom(format!("a feature's `turn` must be a rotation: a 4 x 4 matrix of numbers ({e})"))),
    }
}

/// Stored as `[x, y, z]`: plain numbers as numbers (as points were before they took
/// expressions, so such designs read and write the same), anything else as a string.
mod point_expr {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Coord {
        Num(f64),
        Expr(String),
    }

    pub fn serialize<S: Serializer>(p: &super::PointExpr, s: S) -> Result<S::Ok, S::Error> {
        let c = |e: &crate::Expr| match e.parse::<f64>() {
            Ok(v) if v.is_finite() && format!("{v}") == e.as_str() => Coord::Num(v),
            _ => Coord::Expr(e.to_string()),
        };
        [c(&p[0]), c(&p[1]), c(&p[2])].serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<super::PointExpr, D::Error> {
        let c = |x: Coord| match x {
            Coord::Num(v) => crate::Expr::new(format!("{v}")),
            Coord::Expr(e) => crate::Expr::new(e),
        };
        let [x, y, z] = <[Coord; 3]>::deserialize(d)?;
        Ok([c(x), c(y), c(z)])
    }
}

/// [`point_expr`] for an optional point.
mod opt_point_expr {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Wrap(#[serde(with = "super::point_expr")] super::PointExpr);

    pub fn serialize<S: Serializer>(p: &Option<super::PointExpr>, s: S) -> Result<S::Ok, S::Error> {
        p.as_ref().map(|p| Wrap(p.clone())).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<super::PointExpr>, D::Error> {
        Ok(Option::<Wrap>::deserialize(d)?.map(|w| w.0))
    }
}

impl FeatureKind {
    /// Whether this is a Pattern or Mirror of features, as bodies of their own or as changes to
    /// others: only an evaluation tells which body each new body is a copy of
    /// ([`crate::ModelBody::copied_from`]).
    pub fn repeats_features(&self) -> bool {
        match self {
            FeatureKind::Pattern { features, bodies, components, occurrences, faces, .. } => {
                !features.is_empty() && bodies.is_empty() && components.is_empty() && occurrences.is_empty() && faces.is_empty()
            }
            FeatureKind::Mirror { features, bodies, .. } => !features.is_empty() && bodies.is_empty(),
            _ => false,
        }
    }

    /// A plastic part feature: a boss, lip, snap fit or rest (its result depends on the plastic
    /// rules).
    pub fn is_plastic(&self) -> bool {
        matches!(self, FeatureKind::Boss { .. } | FeatureKind::Lip { .. } | FeatureKind::SnapFit { .. } | FeatureKind::Rest { .. })
    }

    /// Construction geometry: a construction plane, axis or point (the browser's Construction
    /// folder; every feature may read them by name).
    pub fn is_construction(&self) -> bool {
        matches!(self, FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { .. })
    }

    /// The faces a Sweep or a Surface Sweep keeps its profile's angle to.
    pub fn sweep_faces(&self) -> Option<&SweepFaces> {
        match self {
            FeatureKind::Sweep { orientation, .. } | FeatureKind::SurfaceSweep { orientation, .. } => orientation.faces(),
            _ => None,
        }
    }

    /// The body and the points on its edges that a Sweep, Surface Sweep, Pipe or Pattern on Path follows as its
    /// path (`path_body` and `path_edges`, one point on each edge): `None` for a path of sketch
    /// curves. The feature's `edge_names` hold the persistent name of each of those edges.
    pub fn edge_path(&self) -> Option<(&BodyName, &[Position])> {
        match self {
            FeatureKind::Sweep { path_body: Some(body), path_edges, .. }
            | FeatureKind::SurfaceSweep { path_body: Some(body), path_edges, .. }
            | FeatureKind::Pipe { path_body: Some(body), path_edges, .. }
                if !path_edges.is_empty() =>
            {
                Some((body, path_edges.as_slice()))
            }
            FeatureKind::Pattern { pattern: PatternKind::Path { path_body: Some(body), path_edges, .. }, .. } if !path_edges.is_empty() => {
                Some((body, path_edges.as_slice()))
            }
            _ => None,
        }
    }

    /// A sheet metal feature (its result depends on the sheet metal rules).
    pub fn is_sheet(&self) -> bool {
        matches!(
            self,
            FeatureKind::SheetBase { .. }
                | FeatureKind::SheetContour { .. }
                | FeatureKind::SheetFlange { .. }
                | FeatureKind::SheetCornerJoin { .. }
                | FeatureKind::SheetHem { .. }
                | FeatureKind::SheetPerforate { .. }
                | FeatureKind::SheetFold { .. }
                | FeatureKind::SheetPath { .. }
                | FeatureKind::SheetJog { .. }
                | FeatureKind::SheetTab { .. }
                | FeatureKind::SheetBead { .. }
                | FeatureKind::SheetUnfold { .. }
                | FeatureKind::SheetConvert { .. }
                | FeatureKind::SheetSurfaceConvert { .. }
                | FeatureKind::SheetRecognize { .. }
        )
    }

    /// Profile sketch id (a Pipe's path sketch) for a constructor feature that captures
    /// `Feature::profile_frame`.
    pub fn constructor_profile_sketch(&self) -> Option<u64> {
        match self {
            FeatureKind::Extrude { sketch, .. }
            | FeatureKind::Revolve { sketch, .. }
            | FeatureKind::SurfaceExtrude { sketch, .. }
            | FeatureKind::SurfaceRevolve { sketch, .. }
            | FeatureKind::Sweep { sketch, .. } => Some(sketch.0),
            // A pipe has no profile sketch: its path sketch places it.
            FeatureKind::Pipe { path_sketch, path_body: None, .. } => Some(path_sketch.0),
            _ => None,
        }
    }

    /// Whether `other` reads the same geometry that `Feature::profile_frame` is captured against:
    /// the same profile sketch, or the same tools and planes of a Boundary Fill.
    pub fn same_frame_inputs(&self, other: &FeatureKind) -> bool {
        match (self, other) {
            (
                FeatureKind::BoundaryFill { tools: a, tool_features: af, planes: p, .. },
                FeatureKind::BoundaryFill { tools: b, tool_features: bf, planes: q, .. },
            ) => a == b && af == bf && p == q,
            (FeatureKind::BoundaryFill { .. }, _) | (_, FeatureKind::BoundaryFill { .. }) => false,
            _ => self.constructor_profile_sketch() == other.constructor_profile_sketch(),
        }
    }

    /// Short type name, as scripts read it (`inspect`); tooltips show a label in words instead.
    pub fn type_name(&self) -> &'static str {
        match self {
            FeatureKind::NewerFileFeature { .. } => "NewerFileFeature",
            FeatureKind::BodyTransfer { .. } => "BodyTransferFeature",
            FeatureKind::Sketch { .. } => "Sketch",
            FeatureKind::Form { .. } => "FormFeature",
            FeatureKind::Extrude { .. } => "ExtrudeFeature",
            FeatureKind::Revolve { .. } => "RevolveFeature",
            FeatureKind::Fillet { .. } => "FilletFeature",
            FeatureKind::Chamfer { .. } => "ChamferFeature",
            FeatureKind::VertexChamfer { .. } => "VertexChamferFeature",
            FeatureKind::Dogbone { .. } => "DogboneFeature",
            FeatureKind::Box { .. } => "BoxFeature",
            FeatureKind::Cylinder { .. } => "CylinderFeature",
            FeatureKind::Sphere { .. } => "SphereFeature",
            FeatureKind::Torus { .. } => "TorusFeature",
            FeatureKind::Cone { .. } => "ConeFeature",
            FeatureKind::Wedge { .. } => "WedgeFeature",
            FeatureKind::Combine { .. } => "CombineFeature",
            FeatureKind::FingerJoint { .. } => "FingerJointFeature",
            FeatureKind::Pattern { pattern: PatternKind::Rectangular { .. }, .. } => "RectangularPatternFeature",
            FeatureKind::Pattern { pattern: PatternKind::Path { .. }, .. } => "PathPatternFeature",
            FeatureKind::Pattern { .. } => "CircularPatternFeature",
            FeatureKind::Mirror { .. } => "MirrorFeature",
            FeatureKind::ConstructionPlane { .. } => "ConstructionPlane",
            FeatureKind::Hole { .. } => "HoleFeature",
            FeatureKind::Thread { .. } => "ThreadFeature",
            FeatureKind::Loft { .. } => "LoftFeature",
            FeatureKind::Sweep { .. } => "SweepFeature",
            FeatureKind::Shell { .. } => "ShellFeature",
            FeatureKind::Dome { .. } => "DomeFeature",
            FeatureKind::Draft { .. } => "DraftFeature",
            FeatureKind::PartingDraft { .. } => "PartingDraftFeature",
            FeatureKind::Split { .. } => "SplitBodyFeature",
            FeatureKind::SplitFace { .. } => "SplitFaceFeature",
            FeatureKind::ConstructionAxis { .. } => "ConstructionAxis",
            FeatureKind::ConstructionPoint { .. } => "ConstructionPoint",
            FeatureKind::Move { .. } => "MoveFeature",
            FeatureKind::Scale { .. } => "ScaleFeature",
            FeatureKind::OffsetFace { .. } => "OffsetFacesFeature",
            FeatureKind::TransformFace { .. } => "TransformFaceFeature",
            FeatureKind::DeleteFace { .. } => "DeleteFaceFeature",
            FeatureKind::SurfaceOffset { .. } => "OffsetSurfaceFeature",
            FeatureKind::SurfaceMidsurface { .. } => "MidsurfaceFeature",
            FeatureKind::BoundingSolid { .. } => "BoundingSolidFeature",
            FeatureKind::Pipe { .. } => "PipeFeature",
            FeatureKind::SolidSweep { .. } => "SolidSweepFeature",
            FeatureKind::CableBody { .. } => "CableBodyFeature",
            FeatureKind::FrameEndCap { .. } => "EndCapFeature",
            FeatureKind::FrameEndPlate { .. } => "EndPlateFeature",
            FeatureKind::FrameMemberTurn { .. } => "MemberTurnFeature",
            FeatureKind::FrameGusset { .. } => "GussetFeature",
            FeatureKind::FrameJointPlate { .. } => "JointPlateFeature",
            FeatureKind::FrameMember { .. } => "FrameMemberFeature",
            FeatureKind::FrameTrim { .. } => "FrameTrimFeature",
            FeatureKind::FrameCope { .. } => "FrameCopeFeature",
            FeatureKind::FramePlate { .. } => "FramePlateFeature",
            FeatureKind::Emboss { .. } => "EmbossFeature",
            FeatureKind::Boss { .. } => "BossFeature",
            FeatureKind::Lip { groove: false, .. } => "LipFeature",
            FeatureKind::Lip { .. } => "GrooveFeature",
            FeatureKind::SnapFit { .. } => "SnapFitFeature",
            FeatureKind::Rest { .. } => "RestFeature",
            FeatureKind::BoundaryFill { .. } => "BoundaryFillFeature",
            FeatureKind::SheetBase { .. } => "BaseFlangeFeature",
            FeatureKind::SheetContour { .. } => "ContourFlangeFeature",
            FeatureKind::SheetFlange { .. } => "EdgeFlangeFeature",
            FeatureKind::SheetCornerJoin { .. } => "CornerJoinFeature",
            FeatureKind::SheetHem { .. } => "HemFeature",
            FeatureKind::SheetPerforate { .. } => "PerforateFeature",
            FeatureKind::SheetFold { .. } => "FoldFeature",
            FeatureKind::SheetPath { .. } => "PathFlangeFeature",
            FeatureKind::SheetJog { .. } => "JogFeature",
            FeatureKind::SheetTab { .. } => "TabFeature",
            FeatureKind::SheetBead { .. } => "BeadFeature",
            FeatureKind::SheetUnfold { refold: false, .. } => "UnfoldFeature",
            FeatureKind::SheetUnfold { .. } => "RefoldFeature",
            FeatureKind::SheetConvert { .. } => "ConvertToSheetMetalFeature",
            FeatureKind::SheetSurfaceConvert { .. } => "ConvertBodyToSheetMetalFeature",
            FeatureKind::SheetRecognize { .. } => "RecognizeSheetMetalFeature",
            FeatureKind::Coil { .. } => "CoilFeature",
            FeatureKind::CellGrid { .. } => "CellGridFeature",
            FeatureKind::LivingHinge { .. } => "LivingHingeFeature",
            FeatureKind::TabSlot { .. } => "TabSlotFeature",
            FeatureKind::ShaftSpline { .. } => "ShaftSplineFeature",
            FeatureKind::Rib { web: false, .. } => "RibFeature",
            FeatureKind::Rib { .. } => "WebFeature",
            FeatureKind::ReplaceFace { .. } => "ReplaceFaceFeature",
            FeatureKind::Align { .. } => "AlignFeature",
            FeatureKind::Remove { .. } => "RemoveFeature",
            FeatureKind::Patch { .. } => "PatchFeature",
            FeatureKind::SurfaceExtrude { .. } => "SurfaceExtrudeFeature",
            FeatureKind::SurfaceRevolve { .. } => "SurfaceRevolveFeature",
            FeatureKind::SurfaceSweep { .. } => "SurfaceSweepFeature",
            FeatureKind::SurfaceLoft { .. } => "SurfaceLoftFeature",
            FeatureKind::SurfaceBlend { .. } => "BlendFeature",
            FeatureKind::SurfaceBoundary { .. } | FeatureKind::SurfaceNetwork { .. } => "BoundaryFeature",
            FeatureKind::SurfaceTspline { .. } => "TsplineSurfaceFeature",
            FeatureKind::SurfaceMatch { .. } => "MatchFeature",
            FeatureKind::SurfaceFair { .. } => "FairFeature",
            FeatureKind::SurfaceRebuild { .. } => "RebuildFeature",
            FeatureKind::SurfaceConvertToNurbs { .. } => "ConvertToNurbsFeature",
            FeatureKind::SurfaceFromNet { .. } => "NetSurfaceFeature",
            FeatureKind::EditFace { .. } => "EditFaceFeature",
            FeatureKind::SurfaceMorph { .. } => "MorphFeature",
            FeatureKind::Stitch { .. } => "StitchFeature",
            FeatureKind::Thicken { .. } => "ThickenFeature",
            FeatureKind::SurfaceTrim { .. } => "TrimFeature",
            FeatureKind::SurfaceInset { .. } => "InsetFeature",
            FeatureKind::SurfaceFillet { .. } => "SurfaceFilletFeature",
            FeatureKind::SurfaceChamfer { .. } => "SurfaceChamferFeature",
            FeatureKind::SurfaceExtend { .. } => "ExtendFeature",
            FeatureKind::SurfaceRuled { .. } => "RuledSurfaceFeature",
            FeatureKind::Unstitch { .. } => "UnstitchFeature",
            FeatureKind::ReverseNormal { .. } => "ReverseNormalFeature",
            FeatureKind::SurfaceUntrim { .. } => "UntrimFeature",
            FeatureKind::Import { .. } => "BaseFeature",
            FeatureKind::MeshImport { .. } => "MeshFeature",
            FeatureKind::MeshConvert { .. } => "MeshConvertFeature",
            FeatureKind::MeshReduce { .. } => "MeshReduceFeature",
            FeatureKind::Repair { .. } => "RepairFeature",
            FeatureKind::CapturePosition { .. } => "CapturePositionFeature",
        }
    }

    /// Design-file variant key (e.g. `"extrude"`, `"box"`, `"sheet_flange"`).
    pub fn kind_key(&self) -> &'static str {
        match self {
            FeatureKind::NewerFileFeature { .. } => "newer_file_feature",
            FeatureKind::Form { .. } => "form",
            FeatureKind::BodyTransfer { .. } => "body_transfer",
            FeatureKind::Sketch { .. } => "sketch",
            FeatureKind::Extrude { .. } => "extrude",
            FeatureKind::Revolve { .. } => "revolve",
            FeatureKind::Fillet { .. } => "fillet",
            FeatureKind::Chamfer { .. } => "chamfer",
            FeatureKind::VertexChamfer { .. } => "vertex_chamfer",
            FeatureKind::Dogbone { .. } => "dogbone",
            FeatureKind::Box { .. } => "box",
            FeatureKind::Cylinder { .. } => "cylinder",
            FeatureKind::Sphere { .. } => "sphere",
            FeatureKind::Torus { .. } => "torus",
            FeatureKind::Cone { .. } => "cone",
            FeatureKind::Wedge { .. } => "wedge",
            FeatureKind::Combine { .. } => "combine",
            FeatureKind::FingerJoint { .. } => "finger_joint",
            FeatureKind::Pattern { .. } => "pattern",
            FeatureKind::Mirror { .. } => "mirror",
            FeatureKind::Hole { .. } => "hole",
            FeatureKind::Thread { .. } => "thread",
            FeatureKind::Loft { .. } => "loft",
            FeatureKind::Sweep { .. } => "sweep",
            FeatureKind::Shell { .. } => "shell",
            FeatureKind::Dome { .. } => "dome",
            FeatureKind::Draft { .. } => "draft",
            FeatureKind::PartingDraft { .. } => "parting_draft",
            FeatureKind::ConstructionPlane { .. } => "construction_plane",
            FeatureKind::Split { .. } => "split",
            FeatureKind::ConstructionAxis { .. } => "construction_axis",
            FeatureKind::ConstructionPoint { .. } => "construction_point",
            FeatureKind::SplitFace { .. } => "split_face",
            FeatureKind::Scale { .. } => "scale",
            FeatureKind::OffsetFace { .. } => "offset_face",
            FeatureKind::TransformFace { .. } => "transform_face",
            FeatureKind::DeleteFace { .. } => "delete_face",
            FeatureKind::BoundingSolid { .. } => "bounding_solid",
            FeatureKind::Pipe { .. } => "pipe",
            FeatureKind::SolidSweep { .. } => "solid_sweep",
            FeatureKind::CableBody { .. } => "cable_body",
            FeatureKind::FrameEndCap { .. } => "frame_end_cap",
            FeatureKind::FrameEndPlate { .. } => "frame_end_plate",
            FeatureKind::FrameMemberTurn { .. } => "frame_member_turn",
            FeatureKind::FrameGusset { .. } => "frame_gusset",
            FeatureKind::FrameJointPlate { .. } => "frame_joint_plate",
            FeatureKind::FrameMember { .. } => "frame_member",
            FeatureKind::FrameTrim { .. } => "frame_trim",
            FeatureKind::FrameCope { .. } => "frame_cope",
            FeatureKind::FramePlate { .. } => "frame_plate",
            FeatureKind::Emboss { .. } => "emboss",
            FeatureKind::Rib { .. } => "rib",
            FeatureKind::ReplaceFace { .. } => "replace_face",
            FeatureKind::Align { .. } => "align",
            FeatureKind::Coil { .. } => "coil",
            FeatureKind::CellGrid { .. } => "cell_grid",
            FeatureKind::LivingHinge { .. } => "living_hinge",
            FeatureKind::TabSlot { .. } => "tab_slot",
            FeatureKind::ShaftSpline { .. } => "shaft_spline",
            FeatureKind::SheetBase { .. } => "sheet_base",
            FeatureKind::SheetContour { .. } => "sheet_contour",
            FeatureKind::SheetFlange { .. } => "sheet_flange",
            FeatureKind::SheetCornerJoin { .. } => "sheet_corner_join",
            FeatureKind::SheetHem { .. } => "sheet_hem",
            FeatureKind::SheetPerforate { .. } => "sheet_perforate",
            FeatureKind::SheetFold { .. } => "sheet_fold",
            FeatureKind::SheetPath { .. } => "sheet_path",
            FeatureKind::SheetJog { .. } => "sheet_jog",
            FeatureKind::SheetTab { .. } => "sheet_tab",
            FeatureKind::SheetBead { .. } => "sheet_bead",
            FeatureKind::SheetUnfold { .. } => "sheet_unfold",
            FeatureKind::SheetConvert { .. } => "sheet_convert",
            FeatureKind::SheetSurfaceConvert { .. } => "sheet_surface_convert",
            FeatureKind::SheetRecognize { .. } => "sheet_recognize",
            FeatureKind::Boss { .. } => "boss",
            FeatureKind::Lip { .. } => "lip",
            FeatureKind::SnapFit { .. } => "snap_fit",
            FeatureKind::Rest { .. } => "rest",
            FeatureKind::BoundaryFill { .. } => "boundary_fill",
            FeatureKind::Remove { .. } => "remove",
            FeatureKind::Patch { .. } => "patch",
            FeatureKind::Stitch { .. } => "stitch",
            FeatureKind::Thicken { .. } => "thicken",
            FeatureKind::SurfaceExtrude { .. } => "surface_extrude",
            FeatureKind::Unstitch { .. } => "unstitch",
            FeatureKind::ReverseNormal { .. } => "reverse_normal",
            FeatureKind::SurfaceUntrim { .. } => "surface_untrim",
            FeatureKind::SurfaceRevolve { .. } => "surface_revolve",
            FeatureKind::SurfaceSweep { .. } => "surface_sweep",
            FeatureKind::SurfaceLoft { .. } => "surface_loft",
            FeatureKind::SurfaceOffset { .. } => "surface_offset",
            FeatureKind::SurfaceMidsurface { .. } => "surface_midsurface",
            FeatureKind::SurfaceRuled { .. } => "surface_ruled",
            FeatureKind::SurfaceExtend { .. } => "surface_extend",
            FeatureKind::SurfaceBlend { .. } => "surface_blend",
            FeatureKind::SurfaceBoundary { .. } => "surface_boundary",
            FeatureKind::SurfaceTspline { .. } => "surface_tspline",
            FeatureKind::SurfaceNetwork { .. } => "surface_network",
            FeatureKind::SurfaceMatch { .. } => "surface_match",
            FeatureKind::SurfaceFair { .. } => "surface_fair",
            FeatureKind::SurfaceRebuild { .. } => "surface_rebuild",
            FeatureKind::SurfaceConvertToNurbs { .. } => "surface_convert_to_nurbs",
            FeatureKind::SurfaceFromNet { .. } => "surface_from_net",
            FeatureKind::EditFace { .. } => "edit_face",
            FeatureKind::SurfaceMorph { .. } => "surface_morph",
            FeatureKind::SurfaceTrim { .. } => "surface_trim",
            FeatureKind::SurfaceInset { .. } => "surface_inset",
            FeatureKind::SurfaceFillet { .. } => "surface_fillet",
            FeatureKind::SurfaceChamfer { .. } => "surface_chamfer",
            FeatureKind::Move { .. } => "move",
            FeatureKind::Import { .. } => "import",
            FeatureKind::MeshConvert { .. } => "mesh_convert",
            FeatureKind::MeshReduce { .. } => "mesh_reduce",
            FeatureKind::MeshImport { .. } => "mesh_import",
            FeatureKind::Repair { .. } => "repair",
            FeatureKind::CapturePosition { .. } => "capture_position",
        }
    }

    /// Map a display or Rust type name (e.g. `"HoleFeature"`, `"EdgeFlangeFeature"`)
    /// to the canonical design-file variant key (`"hole"`, `"sheet_flange"`).
    pub fn type_name_to_kind_key(name: &str) -> Option<&'static str> {
        Some(match name {
            "BodyTransferFeature" => "body_transfer",
            "Sketch" => "sketch",
            "FormFeature" => "form",
            "ExtrudeFeature" => "extrude",
            "RevolveFeature" => "revolve",
            "FilletFeature" => "fillet",
            "ChamferFeature" => "chamfer",
            "VertexChamferFeature" => "vertex_chamfer",
            "DogboneFeature" => "dogbone",
            "BoxFeature" => "box",
            "CylinderFeature" => "cylinder",
            "SphereFeature" => "sphere",
            "TorusFeature" => "torus",
            "ConeFeature" => "cone",
            "WedgeFeature" => "wedge",
            "CombineFeature" => "combine",
            "FingerJointFeature" => "finger_joint",
            "RectangularPatternFeature" | "PathPatternFeature" | "CircularPatternFeature" => "pattern",
            "MirrorFeature" => "mirror",
            "ConstructionPlane" => "construction_plane",
            "HoleFeature" => "hole",
            "ThreadFeature" => "thread",
            "LoftFeature" => "loft",
            "SweepFeature" => "sweep",
            "ShellFeature" => "shell",
            "DomeFeature" => "dome",
            "DraftFeature" => "draft",
            "PartingDraftFeature" => "parting_draft",
            "SplitBodyFeature" => "split",
            "SplitFaceFeature" => "split_face",
            "ConstructionAxis" => "construction_axis",
            "ConstructionPoint" => "construction_point",
            "MoveFeature" => "move",
            "ScaleFeature" => "scale",
            "OffsetFacesFeature" => "offset_face",
            "TransformFaceFeature" => "transform_face",
            "DeleteFaceFeature" => "delete_face",
            "OffsetSurfaceFeature" => "surface_offset",
            "MidsurfaceFeature" => "surface_midsurface",
            "BoundingSolidFeature" => "bounding_solid",
            "PipeFeature" => "pipe",
            "CableBodyFeature" => "cable_body",
            "EndCapFeature" => "frame_end_cap",
            "EndPlateFeature" => "frame_end_plate",
            "MemberTurnFeature" => "frame_member_turn",
            "FrameMemberFeature" => "frame_member",
            "FrameTrimFeature" => "frame_trim",
            "GussetFeature" => "frame_gusset",
            "FrameCopeFeature" => "frame_cope",
            "JointPlateFeature" => "frame_joint_plate",
            "FramePlateFeature" => "frame_plate",
            "EmbossFeature" => "emboss",
            "BossFeature" => "boss",
            "LipFeature" | "GrooveFeature" => "lip",
            "SnapFitFeature" => "snap_fit",
            "RestFeature" => "rest",
            "BoundaryFillFeature" => "boundary_fill",
            "BaseFlangeFeature" => "sheet_base",
            "ContourFlangeFeature" => "sheet_contour",
            "EdgeFlangeFeature" => "sheet_flange",
            "CornerJoinFeature" => "sheet_corner_join",
            "HemFeature" => "sheet_hem",
            "PerforateFeature" => "sheet_perforate",
            "FoldFeature" => "sheet_fold",
            "PathFlangeFeature" => "sheet_path",
            "JogFeature" => "sheet_jog",
            "TabFeature" => "sheet_tab",
            "BeadFeature" => "sheet_bead",
            "UnfoldFeature" | "RefoldFeature" => "sheet_unfold",
            "ConvertToSheetMetalFeature" => "sheet_convert",
            "ConvertBodyToSheetMetalFeature" => "sheet_surface_convert",
            "RecognizeSheetMetalFeature" => "sheet_recognize",
            "CoilFeature" => "coil",
            "CellGridFeature" => "cell_grid",
            "LivingHingeFeature" => "living_hinge",
            "SolidSweepFeature" => "solid_sweep",
            "TabSlotFeature" => "tab_slot",
            "ShaftSplineFeature" => "shaft_spline",
            "RibFeature" | "WebFeature" => "rib",
            "ReplaceFaceFeature" => "replace_face",
            "AlignFeature" => "align",
            "RemoveFeature" => "remove",
            "PatchFeature" => "patch",
            "SurfaceExtrudeFeature" => "surface_extrude",
            "SurfaceRevolveFeature" => "surface_revolve",
            "SurfaceSweepFeature" => "surface_sweep",
            "SurfaceLoftFeature" => "surface_loft",
            "BlendFeature" => "surface_blend",
            "BoundaryFeature" => "surface_boundary",
            "TsplineSurfaceFeature" => "surface_tspline",
            "MatchFeature" => "surface_match",
            "FairFeature" => "surface_fair",
            "RebuildFeature" => "surface_rebuild",
            "ConvertToNurbsFeature" => "surface_convert_to_nurbs",
            "NetSurfaceFeature" => "surface_from_net",
            "EditFaceFeature" => "edit_face",
            "MorphFeature" => "surface_morph",
            "StitchFeature" => "stitch",
            "ThickenFeature" => "thicken",
            "TrimFeature" => "surface_trim",
            "InsetFeature" => "surface_inset",
            "SurfaceFilletFeature" => "surface_fillet",
            "SurfaceChamferFeature" => "surface_chamfer",
            "ExtendFeature" => "surface_extend",
            "RuledSurfaceFeature" => "surface_ruled",
            "UnstitchFeature" => "unstitch",
            "ReverseNormalFeature" => "reverse_normal",
            "UntrimFeature" => "surface_untrim",
            "BaseFeature" => "import",
            "MeshFeature" => "mesh_import",
            "MeshConvertFeature" => "mesh_convert",
            "MeshReduceFeature" => "mesh_reduce",
            "RepairFeature" => "repair",
            "CapturePositionFeature" => "capture_position",
            _ => return None,
        })
    }
    /// Default name prefix (`Extrude` → `Extrude1`).
    pub const fn base_name(&self) -> &'static str {
        self.default_name_kind().prefix()
    }

    /// Canonical catalog message id for this feature's auto-generated name (`"feature_name.<Prefix>"`,
    /// or `"browser.sketch_name"` for [`FeatureKind::Sketch`]).
    pub const fn base_name_id(&self) -> &'static str {
        self.default_name_kind().message_id()
    }

    /// Canonical default-name entry for this feature kind.
    pub const fn default_name_kind(&self) -> DefaultFeatureKind {
        match self {
            FeatureKind::NewerFileFeature { .. } => DefaultFeatureKind::Unknown,
            FeatureKind::BodyTransfer { .. } => DefaultFeatureKind::BodyTransfer,
            FeatureKind::Sketch { .. } => DefaultFeatureKind::Sketch,
            FeatureKind::Extrude { .. } => DefaultFeatureKind::Extrude,
            FeatureKind::Revolve { .. } => DefaultFeatureKind::Revolve,
            FeatureKind::Fillet { .. } => DefaultFeatureKind::Fillet,
            FeatureKind::Chamfer { .. } => DefaultFeatureKind::Chamfer,
            FeatureKind::VertexChamfer { .. } => DefaultFeatureKind::VertexChamfer,
            FeatureKind::Dogbone { .. } => DefaultFeatureKind::Dogbone,
            FeatureKind::Box { .. } => DefaultFeatureKind::Box,
            FeatureKind::Cylinder { .. } => DefaultFeatureKind::Cylinder,
            FeatureKind::Sphere { .. } => DefaultFeatureKind::Sphere,
            FeatureKind::Torus { .. } => DefaultFeatureKind::Torus,
            FeatureKind::Cone { .. } => DefaultFeatureKind::Cone,
            FeatureKind::Wedge { .. } => DefaultFeatureKind::Wedge,
            FeatureKind::Combine { .. } => DefaultFeatureKind::Combine,
            FeatureKind::FingerJoint { .. } => DefaultFeatureKind::FingerJoint,
            FeatureKind::Pattern { pattern: PatternKind::Rectangular { .. }, .. } => DefaultFeatureKind::RectangularPattern,
            FeatureKind::Pattern { pattern: PatternKind::Path { .. }, .. } => DefaultFeatureKind::PathPattern,
            FeatureKind::Pattern { .. } => DefaultFeatureKind::CircularPattern,
            FeatureKind::Mirror { .. } => DefaultFeatureKind::Mirror,
            FeatureKind::ConstructionPlane { .. } => DefaultFeatureKind::Plane,
            FeatureKind::Hole { .. } => DefaultFeatureKind::Hole,
            FeatureKind::Thread { .. } => DefaultFeatureKind::Thread,
            FeatureKind::Loft { .. } => DefaultFeatureKind::Loft,
            FeatureKind::Sweep { .. } => DefaultFeatureKind::Sweep,
            FeatureKind::Shell { .. } => DefaultFeatureKind::Shell,
            FeatureKind::Dome { .. } => DefaultFeatureKind::Dome,
            FeatureKind::Draft { .. } => DefaultFeatureKind::Draft,
            FeatureKind::PartingDraft { .. } => DefaultFeatureKind::PartingDraft,
            FeatureKind::Split { .. } => DefaultFeatureKind::Split,
            FeatureKind::SplitFace { .. } => DefaultFeatureKind::SplitFace,
            FeatureKind::ConstructionAxis { .. } => DefaultFeatureKind::Axis,
            FeatureKind::ConstructionPoint { .. } => DefaultFeatureKind::Point,
            FeatureKind::Move { copy: true, .. } => DefaultFeatureKind::CopyMove,
            FeatureKind::Move { .. } => DefaultFeatureKind::Move,
            FeatureKind::Scale { .. } => DefaultFeatureKind::Scale,
            FeatureKind::OffsetFace { .. } => DefaultFeatureKind::OffsetFace,
            FeatureKind::TransformFace { .. } => DefaultFeatureKind::TransformFace,
            FeatureKind::DeleteFace { .. } => DefaultFeatureKind::DeleteFace,
            FeatureKind::SurfaceOffset { .. } => DefaultFeatureKind::OffsetSurface,
            FeatureKind::SurfaceMidsurface { .. } => DefaultFeatureKind::Midsurface,
            FeatureKind::BoundingSolid { .. } => DefaultFeatureKind::BoundingSolid,
            FeatureKind::Pipe { .. } => DefaultFeatureKind::Pipe,
            FeatureKind::SolidSweep { .. } => DefaultFeatureKind::SolidSweep,
            FeatureKind::CableBody { .. } => DefaultFeatureKind::CableBody,
            FeatureKind::FrameEndCap { .. } => DefaultFeatureKind::EndCap,
            FeatureKind::FrameEndPlate { .. } => DefaultFeatureKind::EndPlate,
            FeatureKind::FrameMemberTurn { .. } => DefaultFeatureKind::Rotate,
            FeatureKind::FrameGusset { .. } => DefaultFeatureKind::Gusset,
            FeatureKind::FrameJointPlate { .. } => DefaultFeatureKind::JointPlate,
            FeatureKind::FrameMember { .. } => DefaultFeatureKind::Member,
            FeatureKind::FrameTrim { .. } => DefaultFeatureKind::MemberTrim,
            FeatureKind::FrameCope { .. } => DefaultFeatureKind::Cope,
            FeatureKind::FramePlate { .. } => DefaultFeatureKind::MountingPlate,
            FeatureKind::Emboss { .. } => DefaultFeatureKind::Emboss,
            FeatureKind::Boss { .. } => DefaultFeatureKind::Boss,
            FeatureKind::Lip { groove: false, .. } => DefaultFeatureKind::Lip,
            FeatureKind::Lip { .. } => DefaultFeatureKind::Groove,
            FeatureKind::SnapFit { .. } => DefaultFeatureKind::SnapFit,
            FeatureKind::Rest { .. } => DefaultFeatureKind::Rest,
            FeatureKind::BoundaryFill { .. } => DefaultFeatureKind::BoundaryFill,
            FeatureKind::SheetBase { .. } => DefaultFeatureKind::BaseFlange,
            FeatureKind::SheetContour { .. } => DefaultFeatureKind::ContourFlange,
            FeatureKind::SheetFlange { .. } => DefaultFeatureKind::EdgeFlange,
            FeatureKind::SheetCornerJoin { .. } => DefaultFeatureKind::CornerJoin,
            FeatureKind::SheetHem { .. } => DefaultFeatureKind::Hem,
            FeatureKind::SheetPerforate { .. } => DefaultFeatureKind::Perforate,
            FeatureKind::SheetFold { .. } => DefaultFeatureKind::Fold,
            FeatureKind::SheetPath { .. } => DefaultFeatureKind::PathFlange,
            FeatureKind::SheetJog { .. } => DefaultFeatureKind::Jog,
            FeatureKind::SheetTab { .. } => DefaultFeatureKind::Tab,
            FeatureKind::SheetBead { .. } => DefaultFeatureKind::Bead,
            FeatureKind::SheetUnfold { refold: false, .. } => DefaultFeatureKind::Unfold,
            FeatureKind::SheetUnfold { .. } => DefaultFeatureKind::Refold,
            FeatureKind::SheetConvert { .. } | FeatureKind::SheetSurfaceConvert { .. } => DefaultFeatureKind::ConvertToSheetMetal,
            FeatureKind::SheetRecognize { .. } => DefaultFeatureKind::RecognizeSheetMetal,
            FeatureKind::Coil { .. } => DefaultFeatureKind::Coil,
            FeatureKind::CellGrid { .. } => DefaultFeatureKind::CellGrid,
            FeatureKind::LivingHinge { .. } => DefaultFeatureKind::LivingHinge,
            FeatureKind::TabSlot { .. } => DefaultFeatureKind::TabSlot,
            FeatureKind::ShaftSpline { .. } => DefaultFeatureKind::ShaftSpline,
            FeatureKind::Rib { web: false, .. } => DefaultFeatureKind::Rib,
            FeatureKind::Rib { .. } => DefaultFeatureKind::Web,
            FeatureKind::ReplaceFace { .. } => DefaultFeatureKind::ReplaceFace,
            FeatureKind::Align { .. } => DefaultFeatureKind::Align,
            FeatureKind::Remove { .. } => DefaultFeatureKind::Remove,
            FeatureKind::Patch { .. } => DefaultFeatureKind::Patch,
            FeatureKind::SurfaceExtrude { .. } => DefaultFeatureKind::SurfaceExtrude,
            FeatureKind::SurfaceRevolve { .. } => DefaultFeatureKind::SurfaceRevolve,
            FeatureKind::SurfaceSweep { .. } => DefaultFeatureKind::SurfaceSweep,
            FeatureKind::SurfaceLoft { .. } => DefaultFeatureKind::SurfaceLoft,
            FeatureKind::SurfaceBlend { .. } => DefaultFeatureKind::Blend,
            FeatureKind::SurfaceBoundary { .. } | FeatureKind::SurfaceNetwork { .. } => DefaultFeatureKind::Boundary,
            FeatureKind::SurfaceTspline { .. } => DefaultFeatureKind::Tspline,
            FeatureKind::SurfaceMatch { .. } => DefaultFeatureKind::Match,
            FeatureKind::SurfaceFair { .. } => DefaultFeatureKind::Fair,
            FeatureKind::SurfaceRebuild { .. } => DefaultFeatureKind::Rebuild,
            FeatureKind::SurfaceConvertToNurbs { .. } => DefaultFeatureKind::ConvertToNurbs,
            FeatureKind::SurfaceFromNet { .. } => DefaultFeatureKind::NetSurface,
            FeatureKind::EditFace { .. } => DefaultFeatureKind::EditFace,
            FeatureKind::SurfaceMorph { .. } => DefaultFeatureKind::Morph,
            FeatureKind::Stitch { .. } => DefaultFeatureKind::Stitch,
            FeatureKind::Thicken { .. } => DefaultFeatureKind::Thicken,
            FeatureKind::SurfaceTrim { .. } => DefaultFeatureKind::Trim,
            FeatureKind::SurfaceInset { .. } => DefaultFeatureKind::Inset,
            FeatureKind::SurfaceFillet { .. } => DefaultFeatureKind::SurfaceFillet,
            FeatureKind::SurfaceChamfer { .. } => DefaultFeatureKind::SurfaceChamfer,
            FeatureKind::SurfaceExtend { .. } => DefaultFeatureKind::Extend,
            FeatureKind::SurfaceRuled { .. } => DefaultFeatureKind::RuledSurface,
            FeatureKind::Unstitch { .. } => DefaultFeatureKind::Unstitch,
            FeatureKind::ReverseNormal { .. } => DefaultFeatureKind::ReverseNormal,
            FeatureKind::SurfaceUntrim { .. } => DefaultFeatureKind::Untrim,
            FeatureKind::Import { .. } => DefaultFeatureKind::Import,
            FeatureKind::MeshImport { .. } => DefaultFeatureKind::Mesh,
            FeatureKind::Form { .. } => DefaultFeatureKind::Form,
            FeatureKind::MeshConvert { .. } => DefaultFeatureKind::ConvertMesh,
            FeatureKind::MeshReduce { .. } => DefaultFeatureKind::ReduceMesh,
            FeatureKind::Repair { .. } => DefaultFeatureKind::Repair,
            FeatureKind::CapturePosition { .. } => DefaultFeatureKind::CapturePosition,
        }
    }

    /// Whether this feature resolves any of its body/tool/target inputs dynamically from earlier
    /// features (`body_features`, `tool_features` or `target_features`).
    pub fn has_feature_body_inputs(&self) -> bool {
        match self {
            FeatureKind::Combine { tool_features, .. } | FeatureKind::BoundaryFill { tool_features, .. } => !tool_features.is_empty(),
            FeatureKind::Split { tool_body_features, .. } => !tool_body_features.is_empty(),
            FeatureKind::Move { body_features, .. }
            | FeatureKind::Scale { body_features, .. }
            | FeatureKind::Remove { body_features, .. }
            | FeatureKind::Align { body_features, .. }
            | FeatureKind::BoundingSolid { body_features, .. }
            | FeatureKind::Stitch { body_features, .. }
            | FeatureKind::FingerJoint { body_features, .. } => !body_features.is_empty(),
            FeatureKind::Thicken { body_features, target_features, .. } => !body_features.is_empty() || !target_features.is_empty(),
            FeatureKind::TabSlot { tab_plate_features, slot_plate_features, .. } => !tab_plate_features.is_empty() || !slot_plate_features.is_empty(),
            FeatureKind::Extrude { target_features, .. }
            | FeatureKind::Revolve { target_features, .. }
            | FeatureKind::Loft { target_features, .. }
            | FeatureKind::Sweep { target_features, .. }
            | FeatureKind::Pipe { target_features, .. }
            | FeatureKind::SolidSweep { target_features, .. }
            | FeatureKind::Emboss { target_features, .. }
            | FeatureKind::Coil { target_features, .. }
            | FeatureKind::CellGrid { target_features, .. }
            | FeatureKind::LivingHinge { target_features, .. } => !target_features.is_empty(),
            _ => false,
        }
    }

    /// Upstream features whose live created bodies are dynamically targeted by this feature's
    /// boolean operation, if it has a `target_features` list.
    pub fn target_features(&self) -> &[FeatureId] {
        match self {
            FeatureKind::Extrude { target_features, .. }
            | FeatureKind::Revolve { target_features, .. }
            | FeatureKind::Loft { target_features, .. }
            | FeatureKind::Sweep { target_features, .. }
            | FeatureKind::Pipe { target_features, .. }
            | FeatureKind::SolidSweep { target_features, .. }
            | FeatureKind::Emboss { target_features, .. }
            | FeatureKind::Coil { target_features, .. }
            | FeatureKind::CellGrid { target_features, .. }
            | FeatureKind::LivingHinge { target_features, .. }
            | FeatureKind::Thicken { target_features, .. } => target_features,
            _ => &[],
        }
    }

    /// Every upstream feature id referenced dynamically as a body/tool/target input
    /// (`body_features`, `tool_features`, `target_features`).
    pub fn feature_body_ids(&self) -> Vec<FeatureId> {
        match self {
            FeatureKind::Combine { tool_features, .. } | FeatureKind::BoundaryFill { tool_features, .. } => tool_features.clone(),
            FeatureKind::Split { tool_body_features, .. } => tool_body_features.clone(),
            FeatureKind::Move { body_features, .. }
            | FeatureKind::Scale { body_features, .. }
            | FeatureKind::Remove { body_features, .. }
            | FeatureKind::Align { body_features, .. }
            | FeatureKind::BoundingSolid { body_features, .. }
            | FeatureKind::Stitch { body_features, .. }
            | FeatureKind::FingerJoint { body_features, .. } => body_features.clone(),
            FeatureKind::Thicken { body_features, target_features, .. } => {
                let mut ids = body_features.clone();
                for id in target_features {
                    if !ids.contains(id) {
                        ids.push(*id);
                    }
                }
                ids
            }
            FeatureKind::TabSlot { tab_plate_features, slot_plate_features, .. } => {
                let mut ids = tab_plate_features.clone();
                for id in slot_plate_features {
                    if !ids.contains(id) {
                        ids.push(*id);
                    }
                }
                ids
            }
            FeatureKind::Extrude { target_features, .. }
            | FeatureKind::Revolve { target_features, .. }
            | FeatureKind::Loft { target_features, .. }
            | FeatureKind::Sweep { target_features, .. }
            | FeatureKind::Pipe { target_features, .. }
            | FeatureKind::SolidSweep { target_features, .. }
            | FeatureKind::Emboss { target_features, .. }
            | FeatureKind::Coil { target_features, .. }
            | FeatureKind::CellGrid { target_features, .. }
            | FeatureKind::LivingHinge { target_features, .. } => target_features.clone(),
            _ => Vec::new(),
        }
    }

    /// Whether a feature of this kind can ever produce or leave live bodies for downstream
    /// feature-body picks (false for sketches, construction geometry, capture position, and
    /// pure removal/check features).
    pub fn can_supply_bodies(&self) -> bool {
        !matches!(
            self,
            FeatureKind::Sketch { .. }
                | FeatureKind::ConstructionPlane { .. }
                | FeatureKind::ConstructionAxis { .. }
                | FeatureKind::ConstructionPoint { .. }
                | FeatureKind::CapturePosition { .. }
                | FeatureKind::Remove { .. }
                | FeatureKind::FrameMemberTurn { .. }
        )
    }

    /// Whether this feature resolves any of its sketch point inputs dynamically from upstream
    /// features (`point_features`).
    pub fn has_feature_point_inputs(&self) -> bool {
        !self.feature_point_ids().is_empty()
    }

    /// Upstream sketch feature ids referenced dynamically as point inputs (`point_features`).
    pub fn feature_point_ids(&self) -> &[FeatureId] {
        match self {
            FeatureKind::Hole { points: Some(sp), .. } => &sp.point_features,
            _ => &[],
        }
    }

    /// Whether a feature of this kind can supply sketch points for downstream feature-point picks.
    pub fn can_supply_points(&self) -> bool {
        matches!(self, FeatureKind::Sketch { .. })
    }
}

macro_rules! define_default_feature_kinds {
    ($( $Variant:ident => ($prefix:literal, $id:literal, $fallback:expr) ),* $(,)?) => {
        /// Canonical default feature name prefixes and their catalog message ids (`#23850` / UI).
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum DefaultFeatureKind {
            $( $Variant, )*
        }

        impl DefaultFeatureKind {
            /// Every default feature name kind, defined once next to [`FeatureKind::base_name`].
            pub const ALL: &'static [Self] = &[
                $( Self::$Variant, )*
            ];

            /// Default name prefix (`Extrude` → `Extrude1`).
            #[must_use]
            pub const fn prefix(self) -> &'static str {
                match self {
                    $( Self::$Variant => $prefix, )*
                }
            }

            /// Primary catalog message id (`"feature_name.<Prefix>"` or `"browser.sketch_name"`).
            #[must_use]
            pub const fn message_id(self) -> &'static str {
                match self {
                    $( Self::$Variant => $id, )*
                }
            }

            /// Existing catalog label key used when `feature_name.*` is not yet in a locale.
            #[must_use]
            pub const fn fallback_ui_id(self) -> Option<&'static str> {
                match self {
                    $( Self::$Variant => $fallback, )*
                }
            }
        }
    };
}

define_default_feature_kinds!(
    Unknown => ("Unknown", "feature_name.Unknown", Some("ui.material_review.unknown")),
    BodyTransfer => ("BodyTransfer", "feature_name.BodyTransfer", Some("ui.feature_kind.body_transfer")),
    Sketch => ("Sketch", "browser.sketch_name", None),
    Extrude => ("Extrude", "feature_name.Extrude", Some("ui.extrude")),
    Revolve => ("Revolve", "feature_name.Revolve", Some("ui.revolve")),
    Fillet => ("Fillet", "feature_name.Fillet", Some("ui.fillet")),
    Chamfer => ("Chamfer", "feature_name.Chamfer", Some("ui.chamfer")),
    VertexChamfer => ("VertexChamfer", "feature_name.VertexChamfer", None),
    Dogbone => ("Dogbone", "feature_name.Dogbone", Some("cmd.solid_dogbone")),
    Box => ("Box", "feature_name.Box", Some("ui.box")),
    Cylinder => ("Cylinder", "feature_name.Cylinder", Some("ui.cylinder")),
    Sphere => ("Sphere", "feature_name.Sphere", Some("ui.sphere")),
    Torus => ("Torus", "feature_name.Torus", Some("ui.torus")),
    Cone => ("Cone", "feature_name.Cone", Some("ui.cone")),
    Wedge => ("Wedge", "feature_name.Wedge", Some("ui.wedge")),
    Combine => ("Combine", "feature_name.Combine", Some("ui.combine")),
    FingerJoint => ("FingerJoint", "feature_name.FingerJoint", Some("cmd.solid.finger_joint")),
    RectangularPattern => ("RectangularPattern", "feature_name.RectangularPattern", Some("ui.rectangular_pattern")),
    PathPattern => ("PathPattern", "feature_name.PathPattern", Some("ui.pattern_on_path")),
    CircularPattern => ("CircularPattern", "feature_name.CircularPattern", Some("ui.circular_pattern")),
    Mirror => ("Mirror", "feature_name.Mirror", Some("ui.mirror")),
    Plane => ("Plane", "feature_name.Plane", Some("ui.plane")),
    Hole => ("Hole", "feature_name.Hole", Some("ui.hole")),
    Thread => ("Thread", "feature_name.Thread", Some("ui.thread")),
    Loft => ("Loft", "feature_name.Loft", Some("ui.loft")),
    Sweep => ("Sweep", "feature_name.Sweep", Some("ui.sweep")),
    Shell => ("Shell", "feature_name.Shell", Some("ui.shell")),
    Dome => ("Dome", "feature_name.Dome", Some("cmd.solid_dome")),
    Draft => ("Draft", "feature_name.Draft", None),
    PartingDraft => ("PartingDraft", "feature_name.PartingDraft", None),
    Split => ("Split", "feature_name.Split", Some("ui.split_body")),
    SplitFace => ("SplitFace", "feature_name.SplitFace", Some("cmd.solid_split_face")),
    Axis => ("Axis", "feature_name.Axis", Some("ui.axis")),
    Point => ("Point", "feature_name.Point", Some("ui.point")),
    Move => ("Move", "feature_name.Move", Some("ui.move")),
    CopyMove => ("Copy/Move", "feature_name.Copy/Move", Some("ui.copy_move")),
    Scale => ("Scale", "feature_name.Scale", Some("ui.scale")),
    OffsetFace => ("OffsetFace", "feature_name.OffsetFace", Some("cmd.solid_offset_face")),
    TransformFace => ("TransformFace", "feature_name.TransformFace", Some("cmd.solid_transform_face")),
    DeleteFace => ("DeleteFace", "feature_name.DeleteFace", Some("cmd.face_delete")),
    OffsetSurface => ("OffsetSurface", "feature_name.OffsetSurface", Some("cmd.surface_offset")),
    Midsurface => ("Midsurface", "feature_name.Midsurface", Some("cmd.surface_midsurface")),
    BoundingSolid => ("BoundingSolid", "feature_name.BoundingSolid", Some("cmd.solid_bounding_solid")),
    Pipe => ("Pipe", "feature_name.Pipe", Some("ui.pipe")),
    CableBody => ("Cable", "feature_name.Cable", Some("ui.cable_body")),
    EndCap => ("EndCap", "feature_name.EndCap", Some("cmd.frame_end_cap")),
    EndPlate => ("EndPlate", "feature_name.EndPlate", Some("cmd.frame.end_plate")),
    Rotate => ("Rotate", "feature_name.Rotate", Some("cmd.frame_rotate_member")),
    Gusset => ("Gusset", "feature_name.Gusset", Some("cmd.frame.gusset")),
    JointPlate => ("JointPlate", "feature_name.JointPlate", Some("cmd.frame.joint_plate")),
    Member => ("Member", "feature_name.Member", Some("ui.rotate_member.member")),
    MemberTrim => ("MemberTrim", "feature_name.MemberTrim", None),
    Cope => ("Cope", "feature_name.Cope", Some("cmd.frame_cope")),
    MountingPlate => ("MountingPlate", "feature_name.MountingPlate", Some("cmd.frame.plate")),
    Emboss => ("Emboss", "feature_name.Emboss", Some("cmd.solid_emboss")),
    Boss => ("Boss", "feature_name.Boss", Some("cmd.plastic_boss")),
    Lip => ("Lip", "feature_name.Lip", Some("cmd.plastic_lip")),
    Groove => ("Groove", "feature_name.Groove", None),
    SnapFit => ("SnapFit", "feature_name.SnapFit", Some("cmd.plastic_snap_fit")),
    Rest => ("Rest", "feature_name.Rest", Some("cmd.plastic_rest")),
    BoundaryFill => ("BoundaryFill", "feature_name.BoundaryFill", Some("cmd.solid_boundary_fill")),
    BaseFlange => ("BaseFlange", "feature_name.BaseFlange", None),
    ContourFlange => ("ContourFlange", "feature_name.ContourFlange", None),
    EdgeFlange => ("EdgeFlange", "feature_name.EdgeFlange", None),
    CornerJoin => ("CornerJoin", "feature_name.CornerJoin", Some("cmd.sheet.corner_join")),
    Hem => ("Hem", "feature_name.Hem", Some("cmd.sheet_hem")),
    Perforate => ("Perforate", "feature_name.Perforate", Some("cmd.sheet_perforate")),
    Fold => ("Fold", "feature_name.Fold", Some("cmd.sheet_fold")),
    PathFlange => ("PathFlange", "feature_name.PathFlange", Some("cmd.sheet_path_flange")),
    Jog => ("Jog", "feature_name.Jog", None),
    Tab => ("Tab", "feature_name.Tab", Some("cmd.sheet_tab")),
    Bead => ("Bead", "feature_name.Bead", Some("cmd.sheet_bead")),
    Unfold => ("Unfold", "feature_name.Unfold", Some("cmd.sheet_unfold")),
    Refold => ("Refold", "feature_name.Refold", Some("cmd.sheet_refold")),
    ConvertToSheetMetal => ("ConvertToSheetMetal", "feature_name.ConvertToSheetMetal", Some("cmd.sheet_convert")),
    RecognizeSheetMetal => ("RecognizeSheetMetal", "feature_name.RecognizeSheetMetal", Some("cmd.sheet_recognize")),
    Coil => ("Coil", "feature_name.Coil", Some("ui.coil")),
    CellGrid => ("CellGrid", "feature_name.CellGrid", Some("cmd.solid_cell_grid")),
    LivingHinge => ("LivingHinge", "feature_name.LivingHinge", Some("cmd.solid_living_hinge")),
    SolidSweep => ("SolidSweep", "feature_name.SolidSweep", Some("cmd.solid_solid_sweep")),
    TabSlot => ("TabSlot", "feature_name.TabSlot", Some("cmd.solid_tab_slot")),
    ShaftSpline => ("Shaft Spline", "feature_name.Shaft Spline", Some("cmd.shaft_spline_insert")),
    Rib => ("Rib", "feature_name.Rib", Some("cmd.solid_rib")),
    Web => ("Web", "feature_name.Web", Some("cmd.solid_web")),
    ReplaceFace => ("ReplaceFace", "feature_name.ReplaceFace", Some("cmd.solid_replace_face")),
    Align => ("Align", "feature_name.Align", Some("ui.feature_kind.align")),
    Remove => ("Remove", "feature_name.Remove", Some("cmd.solid_remove")),
    Patch => ("Patch", "feature_name.Patch", Some("cmd.surface_patch")),
    SurfaceExtrude => ("SurfaceExtrude", "feature_name.SurfaceExtrude", Some("cmd.surface_extrude")),
    SurfaceRevolve => ("SurfaceRevolve", "feature_name.SurfaceRevolve", Some("cmd.surface_revolve")),
    SurfaceSweep => ("SurfaceSweep", "feature_name.SurfaceSweep", Some("cmd.surface_sweep")),
    SurfaceLoft => ("SurfaceLoft", "feature_name.SurfaceLoft", Some("cmd.surface_loft")),
    Blend => ("Blend", "feature_name.Blend", Some("cmd.surface_blend")),
    Boundary => ("Boundary", "feature_name.Boundary", None),
    Tspline => ("TSpline", "feature_name.TSpline", None),
    Match => ("Match", "feature_name.Match", Some("cmd.surface_match")),
    Fair => ("Fair", "feature_name.Fair", Some("cmd.surface_fair")),
    Rebuild => ("Rebuild", "feature_name.Rebuild", Some("cmd.surface_rebuild")),
    ConvertToNurbs => ("ConvertToNurbs", "feature_name.ConvertToNurbs", Some("cmd.surface_convert_to_nurbs")),
    NetSurface => ("NetSurface", "feature_name.NetSurface", Some("cmd.surface_from_net")),
    EditFace => ("EditFace", "feature_name.EditFace", Some("cmd.surface_edit_face")),
    Morph => ("Morph", "feature_name.Morph", Some("cmd.surface.morph")),
    Stitch => ("Stitch", "feature_name.Stitch", Some("cmd.surface_stitch")),
    Thicken => ("Thicken", "feature_name.Thicken", Some("cmd.surface_thicken")),
    Trim => ("Trim", "feature_name.Trim", Some("ui.trim")),
    Inset => ("Inset", "feature_name.Inset", Some("cmd.surface_inset")),
    SurfaceFillet => ("SurfaceFillet", "feature_name.SurfaceFillet", Some("cmd.surface_fillet")),
    SurfaceChamfer => ("SurfaceChamfer", "feature_name.SurfaceChamfer", Some("cmd.surface_chamfer")),
    Extend => ("Extend", "feature_name.Extend", Some("ui.extend")),
    RuledSurface => ("RuledSurface", "feature_name.RuledSurface", Some("cmd.surface_ruled")),
    Unstitch => ("Unstitch", "feature_name.Unstitch", Some("cmd.surface_unstitch")),
    ReverseNormal => ("ReverseNormal", "feature_name.ReverseNormal", Some("cmd.surface_reverse_normal")),
    Untrim => ("Untrim", "feature_name.Untrim", Some("cmd.surface_untrim")),
    Import => ("Import", "feature_name.Import", Some("ui.feature_kind.import")),
    Mesh => ("Mesh", "feature_name.Mesh", Some("ui.feature_kind.mesh_import")),
    Form => ("Form", "feature_name.Form", None),
    ConvertMesh => ("ConvertMesh", "feature_name.ConvertMesh", Some("cmd.mesh_convert")),
    ReduceMesh => ("ReduceMesh", "feature_name.ReduceMesh", Some("cmd.mesh_reduce")),
    Repair => ("Repair", "feature_name.Repair", Some("ui.feature_kind.repair")),
    CapturePosition => ("CapturePosition", "feature_name.CapturePosition", Some("cmd.component_capture_position")),
);

/// The `participants` entry that stands for every body of one component, as the evaluator finds
/// them each time the feature runs: `*component:<id>`. A cut or intersect sketched on a part's
/// face from an assembly's top level takes part in that part's bodies, those added to it later
/// included, and never in another part's (T-6296). See [`Feature::part_scope`].
pub const PART_SCOPE: &str = "*component:";

/// The `participants` of a feature that takes part in every body of `component`
/// ([`PART_SCOPE`]).
pub fn part_scope_participants(component: u64) -> Vec<String> {
    vec![format!("{PART_SCOPE}{component}")]
}

/// Nothing to save in [`Feature::link_faces`].
fn no_link_faces(faces: &std::sync::Arc<Vec<Vec<String>>>) -> bool {
    faces.is_empty()
}

/// A picked sheet of a Midsurface by its walls ([`Feature::sheet_walls`]): the pick, as the name in
/// `face_names` and its point, and the names of the two walls the sheet lies halfway between. A
/// pick with another name or point is another pick, and this says nothing of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetWalls {
    pub face: String,
    pub at: Vec3,
    pub walls: [String; 2],
    /// The walls are of the sheet in use, and another could be the one picked: found as an older
    /// design opened. The feature says so until its sheet is picked again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsure: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub suppressed: bool,
    /// Names for the bodies this feature creates (in order); missing ones are numbered after the
    /// first (`Ribs (4)`), or get `BodyN` when there is none (or see `shell_piece_order`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body_names: Vec<String>,
    /// Explicit user requests, indexed like `body_names`, independent of evaluated pins.
    /// An empty slot has no recorded request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requested_body_names: Vec<String>,
    /// Parameter names of the feature's inputs (see `FeatureKind::inputs`), e.g. `d3`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_names: Vec<String>,
    /// The component the feature (and what it makes) belongs to; 0 = the root.
    #[serde(default, skip_serializing_if = "is_root")]
    pub component: u64,
    /// The component this Extrude was made with by its New Component operation; 0 = none. Only
    /// meaningful while it is also `component` (see `Document::component_started_by`).
    #[serde(default, skip_serializing_if = "is_root")]
    pub started_component: u64,
    /// For each picked edge (fillets, chamfers): where it sat in its body when picked, so it
    /// is found again when earlier edits move or resize the body. A patch, a boundary surface and
    /// an extension keep it to tell whether the edge `edge_names` finds is the one picked (#37158):
    /// one a name, [`crate::EdgeRef::NONE`] for a pick with none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_refs: Vec<crate::EdgeRef>,
    /// Persistent names of the picked edges (resolved first; see `naming`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_names: Vec<String>,
    /// Persistent names of the faces at the feature's face points (`FeatureKind::face_points`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub face_names: Vec<String>,
    /// The stored face names were saved before a mirror's or pattern's copy could split the face
    /// they name into pieces (before `format/pending/plain-face-names.rs`): a name that now
    /// matches several pieces of one face still means the one piece its saved point lies on, as
    /// the build that saved it resolved it. Names saved after name the piece itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plain_face_names: bool,
    /// Offset Faces saved before a pick of every piece of a split face saved that face's own name
    /// (`format/pending/offset-faces-whole-split-face.rs`): a stored name that is a split face's
    /// own name means the one piece it found before, not every piece the face has now. Also one
    /// made now that picks a piece keeping the face's own name, without the other pieces.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub piece_face_names: bool,
    /// A sheet feature that names no body, saved when it took its sheet by the sheets' order
    /// (`format/pending/sheet-found-by-its-pick.rs`): it still does, until the design opens, names
    /// the body and drops this mark (see `Document::with_sheet_bodies`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sheet_by_order: bool,
    /// The names this feature still has from before format 52 of the caps of two-sided extrudes, which
    /// those builds named otherwise ([`crate::old_cap_names`]). Given their name of today when the
    /// design opens; one that could not be stays here and is read the old way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub old_cap_names: Vec<String>,
    /// New recognitions refuse unaccounted material; older saved steps rebuild with a warning.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub require_sheet_faces: bool,
    /// Saved before a pick that names no body could take the body it lies on when it misses that
    /// body's box by a rounding error (`format/pending/box-pick-exact.rs`): only a body whose box
    /// is the very nearest to the pick is taken, as the build that saved it took it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact_box_pick: bool,
    /// Bodies a join/cut/intersect may change (any component); empty = the feature's own
    /// component's bodies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participants: Vec<String>,
    /// Upstream features whose live created or modified bodies participate in this feature's
    /// boolean or hole cut (`Hole`, `Box`, `Cylinder`, `Sphere`, `Torus`, `Cone`, `Wedge`),
    /// resolved dynamically on every rebuild alongside `participants`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participant_features: Vec<FeatureId>,
    /// The pieces this feature splits a body into take its body names in the kernel's shell order,
    /// as builds before format 14 named them, instead of after their faces (`lineage::order_lumps`).
    /// Set on the features of designs saved before then, whose stored body names mean that order.
    /// Such features also name the bodies past their `body_names` `BodyN`, as those builds did,
    /// where newer ones number them after the first name (`Ribs (4)`, #373).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shell_piece_order: bool,
    /// The pieces of a face this feature splits are numbered in the kernel's order and by the
    /// index of the face they came from, as builds before #3902 numbered them, instead of by
    /// place. Set on the features of designs saved before then, whose stored `#k` face names
    /// mean that numbering.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kernel_piece_order: bool,
    /// The pieces this feature splits a body into take its body names in the order of each
    /// piece's least face name alone, as builds before #21552 named them, instead of first by
    /// the faces the feature cut them apart with (`lineage::order_lumps`), which an upstream edit
    /// does not take away. Set on the features of designs saved before then, whose stored body
    /// names mean that order.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub least_face_piece_order: bool,
    /// A side made from sketch lines that meet a hair off straight is named from geometry, as
    /// 0.72.0 and before named it, instead of by those lines (#35622). Set on the sketches of
    /// designs saved before then, whose stored names mean that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guessed_side_names: bool,
    /// The faces of a body past [`crate::naming::MAX_DEPTH`] features are told by their numbers
    /// when the pieces this feature splits it into take its body names, as builds before #38347
    /// named them (`lineage::order_lumps`). Set on the features of designs saved before then that
    /// can be past it, whose stored body names mean that order.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub numbered_piece_order: bool,
    /// The directions the pieces this feature numbered (`F8:top#2`) are counted along, for the
    /// pieces another feature refers to (#38805): their numbers then stay when a change of a
    /// dimension makes the pieces spread further along another axis. Read from the numbers the
    /// pieces have, by the next command that pins body names or as the design opens, so storing
    /// them renames nothing. Pieces without an entry are counted along the axis they spread
    /// furthest along ([`crate::PieceAxis`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub piece_axes: Vec<crate::PieceAxis>,
    /// Which piece keeps a body's name when this cut splits it (#29302): the id of the feature that
    /// made the body and the least name of the faces the cut made on that piece
    /// (`lineage::order_lumps`), saved as `[[id, name]]`. A join, pattern, or mirror that keeps
    /// touching pieces apart records it too (#37253), with the name of a face the body had that
    /// only that piece holds. `Some([])` on a cut made since then until
    /// it first splits a body. If it then splits one body, its largest piece keeps the name, and the
    /// next command that pins body names (not a drag or deferred evaluation) stores its key here,
    /// after which the name stays on that piece; a cut whose one split body cannot be measured
    /// (open, or the measure fails) stays `Some([])`. If it first splits several bodies, or one of
    /// several bodies one feature made, the record becomes `None`. `None` on older cuts and other
    /// features too. Those, and a body split only after the record was stored, have their pieces
    /// ordered by their faces alone. A cut made since #43524 adds a second entry for the body where
    /// it can, `[id, face]` with the least name of a face the body had that only that piece holds: it
    /// finds the piece where no piece has the face the cut made any more (its outline drawn anew).
    /// A Split Body made since #39553 records its piece too, its largest the first time: the place of
    /// the piece among those the tool gives (`piece:1`), or a face name the body had that only that
    /// piece holds (`lineage::kept_split_piece`). Where a plane trim cuts, the piece's side of each plane, which
    /// way each looked then and, of several pieces on those sides, the faces only it has follow that entry, and
    /// only a piece on those sides has the name while there is one (#45528). A whole solid as the tool goes before the record: its inside keeps the
    /// name. A split by planes whose piece is picked by a point (`keep_name_at`, or the `at` of the one piece it
    /// keeps) records the piece at the point when it was picked (#45358, `lineage::split_pick`): `[id, "picked"]`,
    /// its side of the planes, which way each plane looked then, and of several pieces on that side the faces only
    /// it has. What it had recorded without a point stays before that. Where that side is in several pieces later
    /// and the faces don't tell one, the point decides among those. Without the `picked` entry, and by any
    /// other tool, it decides among all.
    /// A join an older build made has it stored as its design opens, where the saved bodies tell
    /// which piece kept the name (#37253).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_kept_by: Option<Vec<(u64, String)>>,
    /// A Frame Member's tube faces are named by the section segment or cap each was built from
    /// (`<line>:face:<k>`, #23812), each tube's after its own line, instead of `face:<k>` in the
    /// kernel's face order. That order can change with a tube's length, and every tube had the
    /// same names, so a reference found its tube only by its stored point: resizing the frame lost
    /// it. Set on a Frame Member when it is made; one without it (saved before then, or given as a
    /// feature with face names stored by an older build) keeps the names older builds gave.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub section_face_order: bool,
    /// A Frame Member's section makes one wall of each smooth run of free-form segments (splines,
    /// ellipses meeting tangent, #33294), as `solid.extrude` does, where older builds made a face
    /// per segment. Set on a Frame Member when it is made; one without it (saved before then)
    /// keeps a face per segment, so the faces its later features picked keep their names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub section_whole_sides: bool,
    /// Where a Frame Member's fitted end leaves two pieces equally far from it, the one lying higher is
    /// kept (then the one farther along +Y, then +X, #44401), where older builds let rounding tell them
    /// apart, which changed with the way the line was drawn. Set on a Frame Member when it is made; one
    /// without it (saved before then) keeps the piece it was built with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub equal_piece_by_place: bool,
    /// A Trim/Extend made with several rails can follow one continuous cylinder across a
    /// pipe splice. Earlier trims used a tangent plane, whose face later features can name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continuous_pipe_seat: bool,
    /// The two walls that each picked sheet of a Midsurface lies halfway between (#39192): its number
    /// can be another sheet's after an edit. Set when the sheet is picked, and for a design saved
    /// before then, whose picks are found by number, point and the Midsurface's own picks, as it
    /// opens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sheet_walls: Vec<SheetWalls>,
    /// A Tab and Slot's plates keep the face history of the cuts that made them (#26957), so a
    /// face it only notches keeps its name. Set on a Tab and Slot when it is made; one without it
    /// (saved before then) names its changed plates' faces from geometry, as older builds did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plate_face_history: bool,
    /// A Boundary Surface through a curve network names its face from history, by its place
    /// (`F<feature>:face:0`), so a sketch on a flat one keeps it. Set on such a feature when it is
    /// made; one without it (saved before then) names its face from geometry, as older builds did:
    /// after the face of another body it lies on, where it lies on one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub network_face_history: bool,
    /// A Stitch saved before #40540 (format 105 or older) names its faces from geometry
    /// (`ModelBody::new`) instead of from history, preserving the spatial tie order of
    /// multi-profile Patch facets and positional `F<stitch>:face:<k>` names (#44858). Marked as
    /// designs of format 105 or older are read and saved with the design so later saves keep it;
    /// Stitches from 0.77.0, 0.78.0 and new designs stay unmarked and keep exact face history
    /// (#20633).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub geometry_face_names: bool,
    /// Read closed-shell `SHELL_BASED_SURFACE_MODEL` entities in an `Import` feature as closed
    /// surface bodies rather than solids (`format/pending/import-closed-surface-models.rs`,
    /// #35269). Set on new STEP imports; absent (`false`) in designs saved before it, which keep
    /// `0.69.0`'s solid reading so downstream cuts and fillets rebuild unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed_surface_models: bool,
    /// Read a length or angle unit of an `Import` feature's STEP text whose conversion factor is a
    /// complex instance at its real size (`format/pending/import-complex-unit-factors.rs`, #33773).
    /// Set on new STEP imports, and by Update Links; absent (`false`) in designs saved before it,
    /// whose parts keep the size they had (an inch written so read as 1 mm), so a part scaled by
    /// hand since is not scaled twice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub complex_unit_factors: bool,
    /// This body Pattern reads its stored `body_names` in the order it makes its copies, as builds
    /// before #12114 read them, instead of by source and copy number. Set on the Patterns of
    /// several bodies in designs saved before then, whose stored names mean that order. The
    /// session stores such a Pattern's names again as its copies have them and clears it
    /// (`Session::pin_body_names`), so later count changes keep each name with its source. Set too
    /// on a Pattern of features with a Combine and a skipped copy saved before #31067, whose names
    /// were stored without the skipped copies' places.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pattern_names_in_order: bool,
    /// This Pattern with Join stores the names of its pieces by the places of the copies they are,
    /// a skipped copy's name staying in its own place (#36370). The session sets it when it stores
    /// them so. Without it (saved before then, or names given with the pattern) they can be stored
    /// one after another too, see `eval::joined_name_places`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pattern_names_by_place: bool,
    /// Each body of this Extrude, Patch or Extract Faces has the name slot of the pick it comes from,
    /// and a pick that makes no body leaves its slot empty (`pick_slots`, #42077), so the later
    /// bodies keep their names. The session sets it once every pick makes a body of its own: named by
    /// pick or counted, the bodies then have the same names. Without it (saved before then, or a pick
    /// that makes no body of its own since the start) the bodies are counted as they come out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub names_by_pick: bool,
    /// The face each piece of this Unstitch of a whole body was made from, by its name, with the name the
    /// piece got (`piece_faces`, #46046): a piece has the name of its face, whatever comes and goes before.
    /// Pieces that are not there now stay in the list, so they have their names when they are back. The
    /// session keeps it from the first edit on, in the order the pieces are made; `body_names` stays what
    /// it was, the names of the pieces there are. Empty (saved before then): the pieces are counted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pieces_by_face: Vec<crate::PieceOfFace>,
    /// The grids a Pattern or Mirror of features laid its copies out in, in the order they added
    /// places (#39109). A copy's number, which names its faces and edges (`F2:side@F4.3`), is
    /// the one its place got first, so a pick on it stays there when a count changes. Each grid
    /// is the feature's own, or its own followed by that of each pattern or mirror among its
    /// sources the copies came through. Empty: numbered through the grids as they are now, as designs
    /// saved before it are. The session stores them (`Session::keep_copy_places`) while they fit;
    /// the places of one that doesn't are numbered after these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copy_places: Vec<Vec<CopyLevel>>,
    /// Which copies owned the stored names when this joined Pattern last ran, while it is
    /// suppressed or past the marker. Its inputs may change before it runs again (#40123).
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::pattern_pieces::read_inactive")]
    pub inactive_pattern_pieces: Option<std::sync::Arc<crate::PatternPieces>>,
    /// The component this feature made by inserting a file (STEP, IGES or a mesh file) into the
    /// design: the top of the component tree it built. Deleting the feature removes that tree
    /// ([`Document::remove_component_tree`]) while the feature is still in it; once moved into
    /// another component, the feature goes alone (#29633). `None` on other imported bodies, such
    /// as the independent base of a copied component, and on an import built into a component
    /// that was already there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_component: Option<u64>,
    /// The Import feature of a linked design (Insert Design): the names that design gave the
    /// faces of its bodies (by body, then face, in the file's order; empty where not known), so
    /// its faces are named after them and references follow them through Update Links (#3330).
    /// Shared by every copy of the design (undo states, previews): a linked design has a name for
    /// each of its faces, and an edit elsewhere copied and compared them all (#37069).
    #[serde(default, skip_serializing_if = "no_link_faces")]
    pub link_faces: std::sync::Arc<Vec<Vec<String>>>,
    /// The Import feature of a linked file whose faces have no names of their own (a STEP file):
    /// the numbers its faces go by, by the file's body index, once an update has listed them in
    /// another order (#39268). Empty, or an empty entry: each face goes by its place in the file.
    #[serde(default, skip_serializing_if = "crate::linked_face_numbers::LinkedFaceNumbers::is_empty")]
    pub link_face_numbers: crate::linked_face_numbers::LinkedFaceNumbers,
    /// Cosmetic threads carried with a linked Import, by the file's body index. Their
    /// coordinates are in the imported geometry's frame; evaluation assigns local identities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub link_threads: Vec<Vec<crate::ThreadInfo>>,
    /// What a join of this feature makes of pieces that share no face: those that touch along an
    /// edge or at a point become separate bodies and those that touch nothing stay one body (the
    /// default), or every piece stays one body.
    /// On a new extrude, revolve, or sweep, OneBody unites the profiles in one body.
    #[serde(default, skip_serializing_if = "Touching::is_separate")]
    pub touching: Touching,
    /// A cut that keeps the material it removes (#29393): each body the cut takes material from
    /// also gives a new body of that material, the part of the body inside the cut's tool. Off
    /// by default; only a cut sets it, and the cut is as without it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_removed: bool,
    /// Names for the bodies of material a cut that keeps what it removes makes (#29393), in the
    /// order it makes them; missing ones are numbered `BodyN`. Kept apart from `body_names`, the
    /// names of the pieces the cut splits a body into, so turning `keep_removed` on or off never
    /// hands a piece's name to another body. Stays when `keep_removed` is turned off, so the
    /// kept body takes its name again when it is turned back on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_names: Vec<String>,
    /// Explicit user requests, indexed like `kept_names`, as `requested_body_names` are for
    /// `body_names`: a kept body that took another name while its request was in use gets it back
    /// when a configuration suppresses the feature using it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requested_kept_names: Vec<String>,
    /// Names for the pieces a join that keeps touching bodies apart (`Touching::Separate`) splits
    /// off its targets, past each target's first piece, which keeps the target's name (#30840):
    /// in the order the join lists them; missing ones are named after the target (`A (1)`), and
    /// that name is stored once the session pins body names ([`Feature::split_names_pinned`]). Kept
    /// apart from `body_names`, which hold the names of the bodies a feature makes itself, and
    /// those a primitive made before it was turned into a join.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split_names: Vec<String>,
    /// For a constructor feature (`Extrude`, `Revolve`, `SurfaceExtrude`, `SurfaceRevolve`,
    /// `Sweep`) built from a profile sketch owned by another component: the rigid transform of
    /// this feature's component relative to the lowest common ancestor of both components at
    /// feature creation time. Later moves or joints on this component then carry the built body
    /// rigidly with it, while moves of the sketch's own component still propagate.
    /// A `BoundaryFill` of another component's tools or planes records it too, against the owner
    /// of the first of them (`frame_source`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_frame: Option<crate::Mat>,
    /// This Remove was added by opening the design, to take away what this version's rebuild left
    /// beside a body kept as it was saved ([`Document::add_remove_for_open`]). A version that
    /// builds the steps before it otherwise may not leave those bodies, so it takes away the ones
    /// that are there and does nothing about the rest (#38071). `None` on a Remove the user made
    /// or has edited since, and on those saved before this mark: a body missing there is an error.
    /// A saved design lists here the bodies the step had, so the mark goes when a version that
    /// doesn't know it changed them ([`Feature::as_saved`]). The list is empty otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_by_open: Option<Vec<BodyName>>,
    /// The material a Frame Member or an Endplate Connector gives the bodies that come from it
    /// ([`Document::body_origins`]). `None`: not set, they weigh as the default. No geometry reads
    /// it, so it is no part of what an evaluated result is kept by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<crate::FeatureMaterial>,
    /// Source rows of an embedded scan mesh. Undo snapshots share the row lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_mesh_source: Option<std::sync::Arc<crate::scan_mesh::ScanMeshSource>>,
    #[serde(flatten)]
    pub kind: FeatureKind,
}

impl Feature {
    /// This feature as every design file holds it. A Remove that opening the design added is saved
    /// with the bodies it has now in its mark ([`Feature::added_by_open`]): a version that doesn't
    /// know the mark keeps it as it was while the user can change the step's bodies there.
    pub fn as_saved(&self) -> std::borrow::Cow<'_, Feature> {
        match (&self.added_by_open, &self.kind) {
            (Some(_), FeatureKind::Remove { bodies, .. }) => std::borrow::Cow::Owned(Feature { added_by_open: Some(bodies.clone()), ..self.clone() }),
            _ => std::borrow::Cow::Borrowed(self),
        }
    }
}

/// Record `name` as the request in `slot` of `requests`; an empty name clears it.
fn set_request(requests: &mut Vec<String>, slot: usize, name: &str) {
    if !name.is_empty() && requests.len() <= slot {
        requests.resize(slot + 1, String::new());
    }
    if let Some(request) = requests.get_mut(slot) {
        *request = name.to_string();
    }
    while requests.last().is_some_and(String::is_empty) {
        requests.pop();
    }
}

impl Feature {
    /// Whether this feature dynamically resolves any body, tool, or target inputs from upstream
    /// features (via `FeatureKind` feature-body lists or `Feature::participant_features`).
    pub fn has_feature_body_inputs(&self) -> bool {
        !self.participant_features.is_empty() || self.kind.has_feature_body_inputs()
    }

    /// Whether this is a Move with Copy that picks features: only an evaluation tells which bodies it
    /// copies ([`Document::copied_bodies`]).
    pub fn copies_by_feature(&self) -> bool {
        matches!(&self.kind, FeatureKind::Move { copy: true, body_features, .. } if !body_features.is_empty())
    }

    /// [`FeatureKind::repeats_features`].
    pub fn repeats_features(&self) -> bool {
        self.kind.repeats_features()
    }

    /// Upstream features whose live bodies are dynamically targeted by this feature's boolean or
    /// hole operation (`FeatureKind::target_features` plus `Feature::participant_features`).
    pub fn all_target_features(&self) -> Vec<FeatureId> {
        let mut ids = self.kind.target_features().to_vec();
        for &id in &self.participant_features {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    /// Every upstream feature id referenced dynamically as a body, tool, or target input
    /// (`FeatureKind::feature_body_ids` plus `Feature::participant_features`).
    pub fn feature_body_ids(&self) -> Vec<FeatureId> {
        let mut ids = self.kind.feature_body_ids();
        for &id in &self.participant_features {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    /// The component whose bodies the feature takes part in when its `participants` are a part
    /// scope ([`PART_SCOPE`]); `None` otherwise.
    pub fn part_scope(&self) -> Option<u64> {
        match self.participants.as_slice() {
            [one] => one.strip_prefix(PART_SCOPE)?.parse().ok(),
            _ => None,
        }
    }

    /// The names of every body this feature makes: its own, the pieces a join leaves apart and the
    /// material a cut keeps.
    pub(crate) fn made_names(&self) -> impl Iterator<Item = &str> {
        let kept = if self.keep_removed { self.kept_names.as_slice() } else { &[] };
        self.body_names.iter().chain(&self.split_names).chain(kept).map(|n| n.trim())
    }

    /// Every body name stored in the feature: of the bodies it makes, of the material a cut kept
    /// and of the pieces a join split off, and of the pieces of an Unstitch whose face is gone for now.
    /// An empty one stands for a body with no name stored.
    pub fn stored_body_names(&self) -> impl Iterator<Item = &String> {
        let pieces = self.pieces_by_face.iter().map(|(_, body)| body);
        self.body_names.iter().chain(&self.kept_names).chain(&self.split_names).chain(pieces)
    }

    /// Record an explicit rename; an empty name clears the request.
    pub fn set_requested_body_name(&mut self, slot: usize, name: &str) {
        set_request(&mut self.requested_body_names, slot, name);
    }

    /// [`Self::set_requested_body_name`] for a body of the material a cut keeps (#29393).
    pub fn set_requested_kept_name(&mut self, slot: usize, name: &str) {
        set_request(&mut self.requested_kept_names, slot, name);
    }

    /// The names an edit or a new feature asks for, as requests: without trailing empty slots.
    #[must_use]
    pub fn requests(names: &[String]) -> Vec<String> {
        let mut requests = names.to_vec();
        while requests.last().is_some_and(String::is_empty) {
            requests.pop();
        }
        requests
    }

    /// How an `Import` feature reads its STEP text: as it did when it was made.
    pub fn step_read_mode(&self) -> solidcraft_kernel::StepReadMode {
        solidcraft_kernel::StepReadMode { closed_surface_models: self.closed_surface_models, complex_unit_factors: self.complex_unit_factors }
    }

    /// Where in `body_names` the names of the first `count` bodies the feature builds are kept,
    /// in the order it builds them. The same index for most features. An Import keeps its names
    /// by the file's body index, and builds no body for the file bodies it skips, so its built
    /// bodies pass their slots by (#2175). [`Self::body_name_slots_left_out`] for a feature
    /// whose evaluation leaves slots empty.
    pub fn body_name_slots(&self, count: usize) -> Vec<usize> {
        self.body_name_slots_left_out(count, &[])
    }

    /// [`Self::body_name_slots`], given the slots this feature's evaluation left empty
    /// (`ModelState::pattern_left_out`): an Endplate Connector keeps slot `2·i` for end `i`'s
    /// plate and `2·i + 1` for its face plate, and a skipped end or a missing face plate leaves
    /// its slots empty, so the later ends keep their names. A Joint Plate keeps fixed slots per
    /// joint for its plates and each member's packers (`joint_plate::evaluate`). A Mirror of bodies keeps slot `i` for
    /// body `i`'s copy, and a body it leaves out (its feature suppressed) leaves its slot empty. A copied Frame Member
    /// keeps one for each piece crossings may cut its lines into, empty for a tube that passes one whole.
    /// With `names_by_pick`, a pick that makes no body leaves its slot empty.
    pub fn body_name_slots_left_out(&self, count: usize, left_out: &[usize]) -> Vec<usize> {
        let skip: std::collections::HashSet<u64> = match &self.kind {
            FeatureKind::Import { skip, .. } => skip.iter().copied().collect(),
            FeatureKind::FrameEndPlate { .. }
            | FeatureKind::FrameJointPlate { .. }
            | FeatureKind::FrameMember { .. }
            | FeatureKind::Mirror { combine: false, .. } => left_out.iter().map(|s| *s as u64).collect(),
            _ if self.names_by_pick => left_out.iter().map(|s| *s as u64).collect(),
            _ => Default::default(),
        };
        (0..count.saturating_add(skip.len())).filter(|k| !skip.contains(&(*k as u64))).take(count).collect()
    }

    /// Keep `made`, the names the feature's bodies have now (in the order it builds them), as
    /// its stored names, so they stay as they are whatever comes and goes before it. An Import's
    /// skipped file bodies keep the names stored for them, and so do the solids its reader left
    /// out, whose names it keeps after its bodies (#16857). The copies of the sources a body
    /// Pattern left out keep theirs too (`left_out`, see [`Self::pattern_pins`]).
    pub fn pin_body_names(&mut self, made: &[String], left_out: &[usize], layout: Option<&crate::PatternBodyLayout>) {
        let ordered_by_layout = self.fits_layout(made.len(), layout).is_some();
        if let Some((names, _)) = self.pattern_pins(made, left_out, layout) {
            self.pattern_names_by_place = self.stores_by_place(made.len(), layout);
            self.body_names = names;
            if ordered_by_layout {
                self.pattern_names_in_order = false;
            }
            return;
        }
        if self.pin_touching_names(made, layout).is_some() {
            return;
        }
        if self.stores_by_place(made.len(), layout) {
            self.pattern_names_by_place = true;
        }
        let slots = self.body_name_slots_left_out(made.len(), left_out);
        let len = slots.last().map_or(0, |s| s + 1);
        // An Endplate Connector keeps the names of trailing ends it skips for now; its redefine
        // drops removed ends' names.
        let keeps_all = matches!(self.kind, FeatureKind::Import { .. } | FeatureKind::FrameEndPlate { .. } | FeatureKind::FrameJointPlate { .. })
            || ((matches!(self.kind, FeatureKind::Mirror { .. } | FeatureKind::FrameMember { .. }) || self.names_by_pick) && !left_out.is_empty());
        let len = if keeps_all { len.max(self.body_names.len()) } else { len };
        self.body_names.resize(len, String::new());
        for (slot, name) in slots.iter().zip(made) {
            if let Some(stored) = self.body_names.get_mut(*slot) {
                stored.clone_from(name);
            }
        }
    }

    /// `kept_names` with `kept` in its first places: the names the bodies of material this cut
    /// kept have now (#29393), in the order it makes them, so they stay as they are whatever comes
    /// and goes before it. The names stored past them stay too. `None` when they are stored so.
    pub fn kept_names_pinned<S: AsRef<str>>(&self, kept: &[S]) -> Option<Vec<String>> {
        if kept.len() <= self.kept_names.len() && self.kept_names.iter().zip(kept).all(|(stored, name)| stored == name.as_ref()) {
            return None;
        }
        let mut names = self.kept_names.clone();
        if names.len() < kept.len() {
            names.resize(kept.len(), String::new());
        }
        for (stored, name) in names.iter_mut().zip(kept) {
            name.as_ref().clone_into(stored);
        }
        Some(names)
    }

    /// `split_names` with the names the pieces this join splits off have now (`pieces`, in its
    /// order), so that a piece keeps its name whatever comes and goes before the join (#40993).
    /// `None` when they are stored so. A numbered name another body has now (`A (1)` for a piece
    /// shown as `A (2)`) is replaced; any other name stored for a piece was given to it, and stays
    /// while it waits for the body that has it. So do the names of pieces the join no longer makes.
    pub fn split_names_pinned(&self, pieces: &[String]) -> Option<Vec<String>> {
        let numbered_after = |name: &str| {
            let (base, number) = name.strip_suffix(')')?.rsplit_once(" (")?;
            (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then(|| base.to_string())
        };
        let mut names = self.split_names.clone();
        if names.len() < pieces.len() {
            names.resize(pieces.len(), String::new());
        }
        for (stored, piece) in names.iter_mut().zip(pieces) {
            let renumbered = || numbered_after(stored).is_some_and(|base| numbered_after(piece) == Some(base));
            if stored.trim().is_empty() || *stored != *piece && renumbered() {
                stored.clone_from(piece);
            }
        }
        (names != self.split_names).then_some(names)
    }

    /// Whether the session keeps exactly the names of the bodies the feature makes now, none
    /// more: a Pattern of several bodies reads its stored names source by source, so a name left
    /// over from a higher count would move every later source's names to other copies (#12114).
    pub fn pins_every_body_name(&self) -> bool {
        matches!(&self.kind, FeatureKind::Pattern { bodies, .. } if bodies.len() > 1)
    }

    /// `layout` when it has a place for each of the `made` copies.
    fn fits_layout<'a>(&self, made: usize, layout: Option<&'a crate::PatternBodyLayout>) -> Option<&'a crate::PatternBodyLayout> {
        layout.filter(|layout| {
            layout.made_slots.len() == made
                && layout.copies_per_source <= made.saturating_add(self.body_names.len()).saturating_add(crate::MAX_PATTERN_INSTANCES)
        })
    }

    /// Whether the names of the `made` pieces a Join leaves are stored by place
    /// (`pattern_names_by_place`): by the places in `layout` ([`Self::pattern_pins`]), or, when no
    /// copy of its one source is skipped, one for each copy in order, which is the same.
    pub fn stores_by_place(&self, made: usize, layout: Option<&crate::PatternBodyLayout>) -> bool {
        let FeatureKind::Pattern { join: true, bodies, pattern, .. } = &self.kind else { return false };
        match layout {
            Some(_) => self.fits_layout(made, layout).is_some(),
            None => made > 0 && bodies.len() < 2 && pattern.skips().is_empty() && crate::eval::skipped_members(pattern).is_empty(),
        }
    }

    /// Whether the pieces this pattern's Join left are fewer than the places in `layout`, while
    /// the names of its one source's copies are stored by place.
    pub fn pieces_touch(&self, made: usize, layout: Option<&crate::PatternBodyLayout>) -> bool {
        self.pattern_names_by_place
            && matches!(&self.kind, FeatureKind::Pattern { join: true, bodies, .. } if bodies.len() < 2)
            && layout.is_some_and(|layout| made < layout.made_slots.len())
    }

    /// The places the names of the `made` pieces take while some of the copies touch
    /// ([`Self::pieces_touch`]): piece k has that of the k-th copy made, and the names of the other
    /// copies wait in theirs. `None` while none touch.
    pub fn touching_places<'a>(&self, made: usize, layout: Option<&'a crate::PatternBodyLayout>) -> Option<&'a [usize]> {
        if !self.pieces_touch(made, layout) {
            return None;
        }
        layout?.made_slots.get(..made)
    }

    /// Store the names `made` of pieces some of whose copies touch in those of their places that
    /// hold no name yet, and give their places. `None` while none touch.
    pub fn pin_touching_names(&mut self, made: &[String], layout: Option<&crate::PatternBodyLayout>) -> Option<Vec<usize>> {
        let places = self.touching_places(made.len(), layout)?.to_vec();
        if let Some(end) = places.iter().max().map(|last| last.saturating_add(1)).filter(|end| self.body_names.len() < *end) {
            self.body_names.resize(end, String::new());
        }
        for (place, name) in places.iter().zip(made) {
            if let Some(stored) = self.body_names.get_mut(*place).filter(|stored| stored.trim().is_empty()) {
                stored.clone_from(name);
            }
        }
        Some(places)
    }

    /// The names a Pattern stores when it made the copies `made` (in the
    /// order it made them) and could not copy the sources `left_out` (indices into its bodies),
    /// with the slot each of `made` takes among them. The names are stored source by source,
    /// one for every copy of every source (`eval::pattern_name_slot`): a left-out source's copies
    /// keep the names stored for them, and the others' names stay in their own places. Stored
    /// one after another instead, the next source's copies would take a left-out source's
    /// places, and its copies the next source's names once it is back. `None` when the pattern
    /// left none out (or `made` does not split evenly into the sources it copied).
    pub fn pattern_pins(&self, made: &[String], left_out: &[usize], layout: Option<&crate::PatternBodyLayout>) -> Option<(Vec<String>, Vec<usize>)> {
        // A feature mirror has a layout only when it left a buried rib copy out.
        let (sources, join) = match &self.kind {
            FeatureKind::Pattern { bodies, join, .. } => (bodies.len(), *join),
            FeatureKind::Mirror { .. } => (0, false),
            _ => return None,
        };
        if let Some(layout) = self.fits_layout(made.len(), layout) {
            // A pattern of features whose names were read in order has none stored by slot yet.
            let by_slot = !(self.pattern_names_in_order && sources == 0);
            // Feature patterns that make separate bodies have one ordered sequence of output slots.
            let sources = sources.max(1);
            let copies = layout.copies_per_source;
            // A single source has one sequence of names. Keep its temporarily absent tail,
            // as ordinary name pinning does when the quantity is reduced.
            let per = if sources == 1 && by_slot { copies.max(self.body_names.len()) } else { copies };
            let mut names: Vec<_> = (0..sources)
                .flat_map(|source| {
                    (0..per).map(move |copy| {
                        crate::eval::pattern_name_slot(self.body_names.len(), sources, copies, source, copy, self.pattern_names_in_order)
                            .filter(|_| by_slot)
                            .and_then(|slot| self.body_names.get(slot))
                            .cloned()
                            .unwrap_or_default()
                    })
                })
                .collect();
            // Fewer names than places were stored for a Join's pieces one after another, so none of
            // them is a skipped copy's (#36370).
            if join && !self.pattern_names_by_place && self.body_names.len() < copies {
                names.iter_mut().for_each(String::clear);
            }
            for (name, &slot) in made.iter().zip(&layout.made_slots) {
                names.get_mut(slot)?.clone_from(name);
            }
            return Some((names, layout.made_slots.clone()));
        }
        let left: std::collections::BTreeSet<usize> = left_out.iter().copied().filter(|s| *s < sources).collect();
        let copied = sources.checked_sub(left.len()).filter(|c| *c > 0)?;
        if sources < 2 || left.is_empty() || !made.len().is_multiple_of(copied) {
            return None;
        }
        let per = made.len() / copied;
        let mut names = Vec::with_capacity(sources.saturating_mul(per));
        let mut slots = Vec::with_capacity(made.len());
        let mut made = made.iter();
        for s in 0..sources {
            for k in 0..per {
                if left.contains(&s) {
                    let slot = crate::eval::pattern_name_slot(self.body_names.len(), sources, per, s, k, self.pattern_names_in_order);
                    names.push(slot.and_then(|i| self.body_names.get(i)).cloned().unwrap_or_default());
                } else {
                    slots.push(names.len());
                    names.push(made.next().cloned().unwrap_or_default());
                }
            }
        }
        Some((names, slots))
    }

    /// When a body Pattern's bodies change from `old`, move its stored names with their sources:
    /// each source it still copies keeps its copies' names, and a new source's copies get new
    /// names (#12114). Names still read in order (`pattern_names_in_order`) stay as they are, as
    /// they did before then. A Mirror's copies keep theirs in the same way, one for each body, so
    /// taking a body out of its list does not give the next one's copy that name (#37850); one
    /// that joins its copies names pieces, not copies.
    pub fn keep_pattern_names_with_sources(&mut self, old: &[BodyName]) {
        let (FeatureKind::Pattern { bodies, .. } | FeatureKind::Mirror { bodies, combine: false, .. }) = &self.kind else { return };
        if self.pattern_names_in_order || old.is_empty() || bodies.as_slice() == old || !self.body_names.len().is_multiple_of(old.len()) {
            return;
        }
        let per = self.body_names.len() / old.len();
        let names: Vec<String> = bodies
            .iter()
            .flat_map(|b| {
                let start = old.iter().position(|o| o == b).and_then(|j| j.checked_mul(per));
                start
                    .and_then(|start| self.body_names.get(start..start.saturating_add(per)))
                    .map_or_else(|| vec![String::new(); per], <[String]>::to_vec)
            })
            .collect();
        self.body_names = names;
    }
}

fn inside_str() -> String {
    "inside".into()
}

pub(crate) fn all_profiles() -> ProfileSel {
    ProfileSel::All
}

fn profiles_are_all(p: &ProfileSel) -> bool {
    matches!(p, ProfileSel::All)
}

fn yes() -> bool {
    true
}

fn is_yes(b: &bool) -> bool {
    *b
}

fn zero_expr() -> Expr {
    "0".into()
}

fn is_root(c: &u64) -> bool {
    *c == 0
}

/// `base` brought onto the line through `at` along the unit direction `dir`, by the kernel
/// ([`solidcraft_kernel::affine::plane_onto_line`]): tilted by the least turn that makes
/// it parallel to the line, then moved along its normal until it holds the line. A base that
/// already holds the line comes back unchanged (#6180). A line square to the base is refused.
fn onto_axis(base: Plane, at: Vec3, dir: Vec3) -> Result<Plane> {
    let (origin, [x, y]) = solidcraft_kernel::affine::plane_onto_line(base.origin.into(), base.x.into(), base.y.into(), at.into(), dir.into())
        .ok_or_else(|| DocError::Invalid("the axis is square to the plane, so no plane at an angle from it goes through the axis".into()))?;
    Plane::new(origin.into(), x.into(), y.into()).ok_or_else(|| DocError::Invalid("degenerate plane".into()))
}

/// Plane at Angle at 0° without a picked base. Try XY on every rebuild. If the axis
/// is square to XY, use XZ (x, −z) in the same frame, even inside a rotated component.
pub fn angle_axis_plane(xy: Plane, origin: Vec3, dir: Vec3) -> Result<Plane> {
    onto_axis(xy, origin, dir).or_else(|_| onto_axis(Plane { origin: xy.origin, x: xy.x, y: -xy.normal() }, origin, dir))
}

/// A standard part (fastener, pin, bearing) inserted as a component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StandardPart {
    pub family: String,
    pub size: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// How its metric thread is made: `modeled` (cut into the body). Absent: a cosmetic thread,
    /// recorded on the face, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}

/// An involute spur gear inserted as a component: what to rebuild its teeth from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpurGear {
    /// Module (mm).
    pub module: f64,
    /// Number of teeth.
    pub teeth: u32,
    /// Pressure angle (degrees).
    pub pressure_angle: f64,
    /// Thickness along +Z (mm).
    pub face_width: f64,
    /// Profile shift coefficient.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub profile_shift: f64,
    /// Backlash (mm).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub backlash: f64,
    /// Points along each flank.
    pub flank_points: u32,
    /// Clearance coefficient (0.25 unless saved otherwise).
    #[serde(default = "default_gear_clearance", skip_serializing_if = "is_default_gear_clearance")]
    pub clearance: f64,
    /// The backlash thickens the teeth instead of thinning them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub backlash_thicker: bool,
    /// An internal gear: a ring with its teeth pointing inward.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    /// Ring thickness outside the tooth roots of an internal gear (mm).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub rim_thickness: f64,
    /// Diameter of the axle hole through an external gear (mm); 0 for none.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub bore_diameter: f64,
    /// How far the axle hole's centre is from the gear's along +X (mm).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub bore_offset: f64,
    /// Helix angle on the pitch circle (degrees); 0 for straight teeth, positive for right-hand.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub helix_angle: f64,
    /// Two mirrored helical halves.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub double_helical: bool,
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

/// The clearance every gear saved before it could be set was built with.
fn default_gear_clearance() -> f64 {
    0.25
}

fn is_default_gear_clearance(v: &f64) -> bool {
    *v == 0.25
}

/// A component whose contents come from a design or STEP source file: where that file
/// is, and the Import feature in the component that holds its bodies (Update Links replaces
/// them; Break Link keeps them and forgets the file).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DesignLink {
    /// The source file: relative to this design's folder once this design is saved, else as
    /// given (`/` separates folders).
    pub path: String,
    /// The Import feature holding the linked source's bodies.
    pub feature: u64,
    /// The source configuration row's stable id. Without one, the link follows the source's
    /// saved state. A renamed row keeps its id; a deleted row must not select another row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    /// The selected row's creation identity, so undo and replacement cannot reuse its numeric id.
    /// Legacy rows without a creation identity keep `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_identity: Option<u64>,
    /// Values the link builds the part with, on top of the selected row: the part's parameter
    /// names to expressions (`50 mm`, `2 * pitch`). Update Links applies them in order after the
    /// row, within the part's own declared limits. Absent: the part as its row or saved state
    /// has it. A generator's part keeps its ordering code's numbers here.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parameters: std::collections::BTreeMap<String, String>,
    /// Last inherited values, by Import body slot. Differing assembly assignments are
    /// local overrides and survive a source update. Older links start with no baseline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inherited: Vec<LinkedBodyProperties>,
    /// Raw source body names as last read from the linked file (before local assembly
    /// disambiguation or renames). Empty in older designs saved before this field was kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_names: Vec<String>,
    /// The linked design's properties (its `metadata`) as the component last took them. A
    /// component property that still has its value here follows the design through Update Links
    /// and Relink Source; one changed in this design differs from it and stays. Older links
    /// keep none, so a property the component already has stays and one it lacks is added.
    #[serde(default, skip_serializing_if = "crate::Metadata::is_empty")]
    pub inherited_metadata: crate::Metadata,
    /// STEP source naming policy; absent for linked designs and older unlinked imports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_names: Option<String>,
    /// The source fingerprint as this design last read it. `content-v1:` prefixes a SHA-256
    /// of the source's authored parts. An unprefixed SHA-256 covers the whole file
    /// ([`Self::file_digest`]), as saved by older links or when only that digest is available.
    /// Links made before either fingerprint have none and are taken as up to date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_sha256: Option<String>,
    /// The importer that read the source, when it is an importer (a plugin's or another built-in
    /// reader) and not Insert Design's own reader or the STEP reader `step_names` marks. Update
    /// Links asks the same importer to read the file again. Absent for designs and STEP sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub importer: Option<LinkImporter>,
    /// The canvases and decals this link brought into the component, as (the image's id in the
    /// linked design, its id here): Update Links adds the ones the design gained and takes away
    /// the ones it no longer has, and leaves every other canvas of the component alone (#29582).
    /// `None`: a link saved before this was kept, whose images cannot be told from the ones the
    /// component got another way; Update Links then leaves every canvas as it is. `Some(empty)`:
    /// a link whose design had no images when it was inserted.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::canvas::read_numbered_canvas_pairs")]
    pub canvases: Option<Vec<(ObjectId, ObjectId)>>,
    /// The linked design's own components, kept as components inside the linked one (a linked
    /// assembly is a subassembly here). `None`: the link keeps no structure and every body of
    /// the linked design is in the linked component itself, as in a link made before structure
    /// was kept, or one asked to stay flat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<LinkTree>,
}

/// The importer a linked source was read with: enough to read the file again, or to say what is
/// missing when it can't. An importer plugin names its package, so a different or missing one is
/// told apart. A record without a plugin is the built-in KiCad board reader's
/// ([`LinkImporter::is_kicad`], with the board's options); any other is not read again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkImporter {
    /// What reads the file: an installed importer's id (`plugin.entry`), or a built-in format's.
    pub format: String,
    /// The importer plugin's id. A record without one is not read again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// The version of the plugin that read the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The options the importer was given, read again with the same ones. Null: none.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null", deserialize_with = "crate::json_budget::deserialize_options_value")]
    pub options: serde_json::Value,
}

impl LinkImporter {
    /// The `format` of the built-in KiCad board reader, which has no plugin.
    pub const KICAD: &'static str = "kicad";

    /// Whether this is the built-in KiCad reader's record: a board SolidCraft reads itself, with
    /// the options it was opened with.
    pub fn is_kicad(&self) -> bool {
        self.plugin.is_none() && self.format == Self::KICAD
    }
}

/// The components and placements a link keeps for the linked design's own, by the ids they have
/// in that design. Update Links follows the linked design through it: a part that is still
/// there keeps its component and its placements here, and so what refers to them (a joint, a
/// hidden placement, a look).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkTree {
    /// The component here, by the linked design's component id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub components: std::collections::BTreeMap<u64, u64>,
    /// Components with a suppressed feature, by their ids in the linked design. Its timeline
    /// stays there, but the bill of materials here still needs to recognize switched-off parts.
    /// An empty set records that none were suppressed. Older links have no record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressing: Option<std::collections::BTreeSet<u64>>,
    /// The occurrence here, by the linked design's occurrence id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub occurrences: std::collections::BTreeMap<u64, u64>,
    /// The occurrences of the linked component that are flexible, each with its joints: the
    /// joint here, by the linked design's joint id. A flexible occurrence moves by the linked
    /// design's own joints, which are joints of this design too, on that occurrence's own copy
    /// of the design's parts ([`crate::joints::PlacedPose`]), so two occurrences can stand in
    /// different poses. The joints are the linked design's (Update Links writes them again);
    /// their values are this design's. An occurrence that is not here is rigid: its parts are
    /// where the linked design was saved with them, and it moves as one.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub flexible: std::collections::BTreeMap<u64, std::collections::BTreeMap<u64, u64>>,
    /// The occurrences kept here that the linked design holds still (grounded there): in a
    /// flexible occurrence they stay with it, and its joints move the other parts from them.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub fixed: std::collections::BTreeSet<u64>,
    /// The occurrences kept here for ones that are flexible in the linked design, at any depth:
    /// a flexible occurrence of this link has their joints too, and a copy of what is inside
    /// each of them ([`crate::joints::PlacedPose::through`]). Kept while an occurrence of the
    /// link is flexible.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub nested: std::collections::BTreeSet<u64>,
    /// The linked design's folders of placements, each with the folder kept for it here
    /// ([`LinkFolder`]). An empty list records that it had none. Older links have no record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<LinkFolder>>,
}

/// A folder of placements in the linked design, as it was at the last read, and the browser
/// group kept for it here. Update Links applies only what the design has changed since, so
/// what was changed here stays.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkFolder {
    /// The group's id in the linked design.
    pub source: ObjectId,
    /// The group here.
    pub group: ObjectId,
    /// Its name in the linked design.
    pub name: String,
    /// The group that holds it in the linked design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ObjectId>,
    /// The placements directly in it, in its order, by their ids in the linked design.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<u64>,
}

impl LinkTree {
    /// Update Links must read the source to learn which of these parts were switched off.
    pub fn missing_suppressions(&self) -> bool {
        !self.components.is_empty() && self.suppressing.is_none()
    }

    /// Update Links must read the source to learn which folders it keeps its parts in.
    pub fn missing_folders(&self) -> bool {
        !self.components.is_empty() && self.folders.is_none()
    }
}

impl DesignLink {
    /// Whether the source is a design that Insert Design reads (not a STEP file or an importer's
    /// file): only such a link follows a design's configurations, is edited in place or relinked.
    pub fn is_design(&self) -> bool {
        self.step_names.is_none() && self.importer.is_none()
    }

    /// Whole-file digest, used by legacy links and when a content fingerprint is unavailable.
    pub fn file_digest(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(bytes))
    }
}

impl Document {
    /// The linked component that keeps component `component` for one of its linked design's own
    /// components ([`LinkTree`]): the linked design decides what it is and where it sits.
    /// `None` for any other component, a linked one included.
    pub fn link_keeping_component(&self, component: u64) -> Option<u64> {
        self.links
            .iter()
            .find(|(_, link)| link.tree.as_ref().is_some_and(|tree| tree.components.values().any(|c| *c == component)))
            .map(|(top, _)| *top)
    }

    /// The linked component that keeps occurrence `occurrence` for one of its linked design's
    /// own placements ([`LinkTree`]). `None` for any other occurrence, a linked component's own
    /// placements included.
    pub fn link_keeping_occurrence(&self, occurrence: u64) -> Option<u64> {
        self.links
            .iter()
            .find(|(_, link)| link.tree.as_ref().is_some_and(|tree| tree.occurrences.values().any(|o| *o == occurrence)))
            .map(|(top, _)| *top)
    }
}

/// The values last inherited by a linked body, not another editable material library.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkedBodyProperties {
    pub material: String,
    /// SHA-256 of the inherited custom definition, for equality only. The complete
    /// engineering card stays in user_materials, not duplicated once per linked body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_fingerprint: Option<String>,
    /// Explicit body/component look only: material fallback must remain a fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<crate::appearance::Look>,
    /// Last inherited authored face overrides. None marks links saved before face
    /// inheritance; Some(empty) records that the source has no authored face overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<Vec<crate::appearance::FaceLook>>,
    /// Last inherited browser body-group path from the source design (top-down group names).
    /// Empty when the source body was ungrouped or the link was saved before body-group
    /// inheritance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_path: Vec<String>,
    /// Whether the source design left the body out of the mass ([`Document::massless_bodies`])
    /// when last read. None marks links saved before this was inherited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub massless: Option<bool>,
    /// The mass the source design gave the body when last read. None marks links saved before
    /// this was inherited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given_mass: Option<LinkedMass>,
    /// Whether the body was set in this design with `body.mass`, also to what the source says:
    /// Update Links then leaves it as it is here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mass_set_here: bool,
}

/// The mass a linked design gives a body ([`Document::body_masses`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkedMass {
    /// In kg; None when the design gives none, so the body weighs what its material says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kg: Option<f64>,
}

impl LinkedBodyProperties {
    /// Whether the link recorded all it inherits from the source body. One saved by an earlier
    /// version lacks a record, so its design has to be read again even when the file is the same.
    pub fn is_recorded(&self) -> bool {
        self.faces.is_some() && self.massless.is_some() && self.given_mass.is_some()
    }

    pub fn fingerprint(material: &UserMaterial) -> Result<String> {
        use sha2::{Digest, Sha256};
        let bytes = serde_json::to_vec(material).map_err(|e| DocError::Invalid(e.to_string()))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    /// [`Self::fingerprint`] of a material with its contact properties (`material.contact`). One
    /// without any keeps the fingerprint of its definition alone, as links saved before have it.
    pub fn fingerprint_with_contact(material: &UserMaterial, contact: Option<ContactProperties>) -> Result<String> {
        use sha2::{Digest, Sha256};
        let Some(contact) = contact else { return Self::fingerprint(material) };
        let bytes = serde_json::to_vec(&(material, contact)).map_err(|e| DocError::Invalid(e.to_string()))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

/// A name the design's counter hands out (`Body1`).
pub fn is_counted_body_name(name: &str) -> bool {
    name.strip_prefix("Body").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<usize>().is_ok())
}

const MAX_NAME_LOG: usize = 400;

static NEXT_NAME_LOG_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Per-document log of simultaneous renames, of bodies or of parameters (`Arc`-shared across
/// unmodified clones, capped at [`MAX_NAME_LOG`] entries) so history steps and background copies
/// compose renames without relying on document pointer addresses.
#[derive(Clone, Debug, Default)]
pub struct NameLog {
    entries: std::sync::Arc<Vec<(u64, std::sync::Arc<[(String, String)]>)>>,
    truncated: bool,
}

impl NameLog {
    /// Record one simultaneous rename step (`pairs`), assigning a unique process-wide ID and
    /// evicting the oldest entries once the log reaches [`MAX_NAME_LOG`].
    fn note(&mut self, pairs: impl IntoIterator<Item = (String, String)>) {
        let pairs: Vec<(String, String)> = pairs.into_iter().filter(|(old, new)| old != new && !old.is_empty() && !new.is_empty()).collect();
        if pairs.is_empty() {
            return;
        }
        let id = NEXT_NAME_LOG_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let entries = std::sync::Arc::make_mut(&mut self.entries);
        if entries.len() >= MAX_NAME_LOG {
            let drop_count = entries.len() + 1 - MAX_NAME_LOG;
            entries.drain(..drop_count);
            self.truncated = true;
        }
        entries.push((id, pairs.into()));
    }

    /// Simultaneous rename map from the names at `self` to the names at `other`, keeping the
    /// common log prefix by entry ID, undoing `self`'s suffix, and redoing `other`'s suffix.
    /// Empty if no entry ID is shared and at least one non-empty log was truncated.
    fn renames_to(&self, other: &NameLog) -> std::collections::BTreeMap<String, String> {
        use std::collections::{BTreeMap, HashMap};
        if std::sync::Arc::ptr_eq(&self.entries, &other.entries) {
            return BTreeMap::new();
        }
        let mine = &self.entries;
        let theirs = &other.entries;
        let their_pos: HashMap<u64, usize> = theirs.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
        let common = mine.iter().enumerate().rev().find_map(|(i, (id, _))| their_pos.get(id).map(|&j| (i, j)));
        let (self_suffix, other_suffix) = match common {
            Some((i, j)) => (&mine[i + 1..], &theirs[j + 1..]),
            None => {
                if (!mine.is_empty() && self.truncated) || (!theirs.is_empty() && other.truncated) {
                    return BTreeMap::new();
                }
                (&mine[..], &theirs[..])
            }
        };
        let mut composed = BTreeMap::new();
        for (_, pairs) in self_suffix.iter().rev() {
            let reversed: Vec<(String, String)> = pairs.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
            compose_rename_step(&mut composed, &reversed);
        }
        for (_, pairs) in other_suffix {
            compose_rename_step(&mut composed, pairs);
        }
        composed
    }
}

fn compose_rename_step(cur: &mut std::collections::BTreeMap<String, String>, step: &[(String, String)]) {
    use std::collections::{BTreeMap, HashSet};
    let step_map: BTreeMap<&str, &str> = step.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let was_in_cur: HashSet<String> = cur.keys().cloned().collect();
    let was_values: HashSet<String> = cur.values().cloned().collect();
    let targets: HashSet<&str> = step.iter().map(|(_, b)| b.as_str()).collect();
    for k in &was_in_cur {
        let Some(mid) = cur.get(k).cloned() else { continue };
        match step_map.get(mid.as_str()) {
            Some(&next) if next != k => {
                cur.insert(k.clone(), next.to_string());
            }
            Some(_) => {
                cur.remove(k);
            }
            // The step gives this name to something else: what had it was gone.
            None if targets.contains(mid.as_str()) => {
                cur.remove(k);
            }
            None => {}
        }
    }
    for (a, b) in step {
        if !was_in_cur.contains(a) && !was_values.contains(a) && a != b {
            cur.insert(a.clone(), b.clone());
        }
    }
}

/// The document.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")] // the derived fns are its own, called by the impls after it
pub struct Document {
    /// Repairs made while opening this design, reported by `doc.open`; never saved.
    #[serde(skip)]
    pub load_warnings: Vec<String>,
    /// Opening this design gave faces that a joint, a colour or the like is on their numbers of today. The model an
    /// older build saved with it has them by their old numbers, so it can't stand in for the rebuild. Never saved;
    /// ignored by equality.
    #[serde(skip)]
    pub faces_renumbered: bool,
    /// An older build saved this design, and may have named the pieces a join split a body into otherwise
    /// than this one (#37253): the open compares them with its saved bodies. Saved only while that is still to
    /// be done, so a later open does it; ignored by equality.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pieces_named_before: bool,
    /// An older build saved this design, and may have named the faces of its rounds otherwise than this
    /// one (#36528): the open gives the steps made on them the names of today ([`crate::round_names`]).
    /// Saved only while that is still to be done, so a later open does it; ignored by equality.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rounds_named_before: bool,
    /// IDs of Unstitch features without explicit face picks read from a format before
    /// `unstitch-piece-order`, whose piece names have not yet been settled against the saved model
    /// (#42831). Settled active Unstitches are removed on open; suppressed or post-marker ones
    /// stay listed until brought back; ignored by equality.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unstitch_names_unsettled: Vec<u64>,
    /// The names that gave them, for a copy of the design edited meanwhile. Never saved; ignored by
    /// equality.
    #[serde(skip)]
    pub renamed_faces: crate::RenamedFaces,
    /// The build that saved this design stores the name of a join's piece with each new step, but left older steps
    /// of some designs without one and asked nothing (#38829): such a step's pieces may have the wrong names in the
    /// saved model too. Never saved; ignored by equality.
    #[serde(skip)]
    pub pieces_never_asked: bool,
    /// The build that saved this design held a line or circle tangent to a free-form curve to an estimate of
    /// the curve (#39671): such a sketch may be somewhere else than this build solves it, which the open says.
    /// Never saved; ignored by equality.
    #[serde(skip)]
    pub tangents_estimated: bool,
    /// The features with a sketch profile picked by its place in the list, in a design saved by a build that
    /// listed profiles of its size in an order this one can't tell ([`crate::old_profile_places`]): the open
    /// says to check them. Never saved; ignored by equality.
    #[serde(skip)]
    pub unsure_picks: Vec<u64>,
    /// Its modelled threads are drawn as symbols, in a drawing view's copy of the design (#30710): each sets
    /// its face to the thread's size and cuts its chamfered ends as ever, but no groove, and is listed as a
    /// cosmetic thread. Never saved; part of equality and of what a thread is evaluated from.
    #[serde(skip)]
    pub threads_as_symbols: bool,
    /// The joins that keep pieces which only touch in one body because an older build saved them so
    /// (#37253), by feature id: set with their [`Feature::touching`] as the design opens, and
    /// taken out when that is changed. One the user asked for one body is not among them. It changes no
    /// body, so equality ignores it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub joins_saved_as_one: std::collections::BTreeSet<u64>,
    /// Process-local log of simultaneous body renames leading to this design; ignored by equality.
    #[serde(skip)]
    pub body_name_log: NameLog,
    /// The same for parameters, whose names the sketches on a drawing's sheets use (#39397).
    #[serde(skip)]
    pub param_name_log: NameLog,
    /// The same for bodies another feature builds now, whose faces and edges the drawings name
    /// (#43002, [`crate::drawing::remade`]).
    #[serde(skip)]
    pub remade_log: crate::drawing::remade::RemadeLog,
    /// Set when a newer SolidCraft saved the file this came from: what to tell the user, and what
    /// this build couldn't read and keeps for the next save ([`crate::newer_file`]).
    #[serde(skip)]
    pub newer_file: Option<std::sync::Arc<crate::newer_file::NewerFile>>,
    /// Self-declared generator metadata from container.json, kept on container saves.
    /// This is informational, not verified provenance, and is not part of document.json.
    #[serde(skip)]
    pub container_generator: Option<serde_json::Value>,
    /// Per weld id, the parts its beads touch, by body name, as the view last built them: a spot
    /// picked on its top sheet ties the sheet under it too ([`Document::welded_to`]). Never
    /// saved; shared by this design's copies (a cache of the built beads, not an input).
    #[serde(skip)]
    pub weld_touches: crate::joints::WeldTouches,
    /// The welds whose beads were kept as another build saved them and are to be shown as this one builds
    /// them (Use Rebuilt Body), by id. Never saved: the file then keeps this build's beads.
    #[serde(skip)]
    pub beads_rebuilt: std::collections::BTreeSet<u64>,
    /// Per Move with Copy, Pattern or Mirror that picks features, the bodies it copied, in the order
    /// of its copies, as the last evaluation found them (#41327, #41598): the timeline alone cannot
    /// tell which bodies a feature changed, nor the pieces a join left apart. A copy has its source's
    /// material by it. A Pattern's or Mirror's list goes by the places of its `body_names`, empty for
    /// a body that is a copy of no one body. Never saved: the session notes it after each
    /// evaluation, on opening too.
    #[serde(skip)]
    pub copied_bodies: std::sync::Arc<std::collections::BTreeMap<u64, Vec<String>>>,
    /// The Frame Member or Endplate Connector each body comes from, by body name, as the last
    /// evaluation found them: a tube, plate, piece or copy has that step's material by it
    /// ([`Feature::material`]). Never saved: the session notes it from the model it shows.
    #[serde(skip)]
    pub body_origins: std::sync::Arc<std::collections::BTreeMap<String, crate::BodyOrigin>>,
    /// Named image intent and immutable embedded HDR sources. Active jobs and device state are not saved.
    #[serde(default, skip_serializing_if = "crate::render_settings::RenderSettings::is_empty")]
    pub render: std::sync::Arc<crate::render_settings::RenderSettings>,
    #[serde(default = "default_format")]
    pub format: String,
    /// The changes of `format` this design has while they are pending (no release has fixed
    /// that number yet; `crate::format::pending_names`). Empty, and not saved, otherwise.
    #[serde(default = "crate::format::pending_names", skip_serializing_if = "Vec::is_empty")]
    pub format_pending: Vec<String>,
    pub name: String,
    #[serde(default = "default_units")]
    pub units: String,
    /// "Certify geometry": the design's blends, corner patches and offset sheets are built with
    /// their bounds proved (on), or decided by sampling their exact definitions (off, several
    /// times faster; the faces so built are marked uncertified and proved when something reads
    /// them as proved). Off for new designs and for designs saved before the setting
    /// (`format/pending/certify-geometry.rs`); written only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub certify_geometry: bool,
    /// The kernel route the design was last saved on, when it was not all solidcore
    /// ([`crate::kernel_stamp`], `format/pending/design-kernel-route.rs`): left out otherwise, so
    /// the designs built on solidcore keep their bytes. Opening it on another route says what
    /// differs; nothing reads it to build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel: Option<crate::kernel_stamp::DesignKernel>,
    /// The kernel designs run on can't build this one, which runs on solidcore
    /// ([`crate::kernel_stamp::KeptOnSolidcore`], `format/pending/kept-on-solidcore.rs`): left out
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::kernel_stamp::KeptOnSolidcore::if_readable")]
    pub kept_on_solidcore: Option<crate::kernel_stamp::KeptOnSolidcore>,
    /// The kernel this open design runs on ([`crate::kernel_stamp::RunsOn`]): the program's unless
    /// it was given its own. Never saved.
    #[serde(skip)]
    pub runs_on: crate::kernel_stamp::RunsOn,
    /// Design properties (project, author…) and other tools' data, kept as they are (#1015).
    #[serde(default, skip_serializing_if = "crate::Metadata::is_empty")]
    pub metadata: crate::Metadata,
    pub params: Vec<Param>,
    /// Named texts the words of sketch texts can be built from ([`crate::text_params`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_params: Vec<crate::text_params::TextParam>,
    /// Named user parameter groups and their members. Expressions do not read this section.
    #[serde(
        default,
        skip_serializing_if = "crate::params::UserParameterGroups::is_empty",
        deserialize_with = "crate::params::deserialize_user_parameter_groups"
    )]
    pub user_parameter_groups: crate::params::UserParameterGroups,
    #[serde(serialize_with = "crate::format::serialize_features")]
    pub features: crate::Features,
    /// Timeline marker: features at or after this index are rolled back (not evaluated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<usize>,
    #[serde(default)]
    pub next_id: u64,
    /// Body names the design used and must not use again: a name a `body.rename` freed (#4957).
    /// The design's own counter starts over at every evaluation, so without these a design that
    /// is evaluated again after a rename hands the freed name to the next body, and a script
    /// that names a body finds another one.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub reserved_body_names: crate::ReservedBodyNames,
    /// Features that keep taking the first body whose box holds a pick that names no body
    /// (`format/pending/box-pick-first-body.rs`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub first_box_picks: std::collections::BTreeSet<u64>,
    /// The names of deleted features, by id, as they were when deleted (#28953). A reference
    /// keeps a feature's id, and ids are never used again, so a reference to a deleted feature
    /// finds nothing; its error names the feature from here rather than by a bare id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub deleted_feature_names: std::collections::BTreeMap<u64, String>,
    /// Components below the root, as a tree (by parent).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: crate::Components,
    /// Next automatic colour sequence number; deletions never rewind it.
    #[serde(default)]
    pub next_component_color_index: u64,
    /// Placements of components in their parents (each non-root component has at least one).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrences: Vec<crate::Occurrence>,
    /// Joints between occurrences, joint origins and motion links.
    #[serde(default, skip_serializing_if = "crate::joints::Assembly::is_empty")]
    pub assembly: crate::joints::Assembly,
    /// Routes of the root assembly. Keep them as a separate file field so older builds that
    /// cannot read routes preserve them even when they add the first joint or origin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cable_routes: Vec<crate::routes::CableRoute>,
    /// Sheet metal rules.
    #[serde(default, skip_serializing_if = "crate::sheet::SheetSettings::is_empty")]
    pub sheet: crate::sheet::SheetSettings,
    /// Plastic rules.
    #[serde(default, skip_serializing_if = "crate::plastic::PlasticSettings::is_empty")]
    pub plastic: crate::plastic::PlasticSettings,
    /// Components that are standard parts (by component id): what to rebuild them from.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parts: std::collections::BTreeMap<u64, StandardPart>,
    /// Which of those standard parts are weld-on parts (by component id), each with its weld, its typed sizes and its
    /// places (W207).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty", deserialize_with = "crate::weld_on::checked")]
    pub weld_parts: std::collections::BTreeMap<u64, crate::weld_on::WeldPart>,
    /// Components that are spur gears (by component id): what to rebuild their teeth from.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub gears: std::collections::BTreeMap<u64, SpurGear>,
    /// Components linked to another design file (by component id).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub links: std::collections::BTreeMap<u64, DesignLink>,
    /// Set in a file saved without the bodies of its linked designs and linked STEP files
    /// (`file.save`'s `linked_bodies: false`): the Import feature of each link is saved with no
    /// STEP text and no records, the Mesh Import feature beside a linked design's link with no
    /// meshes, and opening the design reads those bodies from the linked files again. Only the
    /// file carries it: the session keeps the choice, and a design in memory always holds the
    /// bodies it could read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub linked_bodies_left_out: bool,
    /// Configurations (rows of parameter values and suppressions).
    #[serde(default, skip_serializing_if = "crate::config::ConfigTable::is_empty")]
    pub configs: crate::config::ConfigTable,
    /// Favourite parameters (by name).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub favorites: std::collections::BTreeSet<String>,
    /// Reference images on planes (Insert Canvas).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub canvases: Vec<crate::canvas::Canvas>,
    /// Scanned points kept as a reference (Insert Point Cloud).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub point_clouds: Vec<crate::point_cloud::PointCloud>,
    /// Comments of feature-input parameters (by name).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub param_comments: std::collections::BTreeMap<String, String>,
    /// Physical material per body (by body name); others use the default.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub materials: std::collections::BTreeMap<String, String>,
    /// The physical material the file a body was imported from gave it (by body name; #25169), as
    /// the import assigned it in [`Self::materials`]. While a body's material is still that one, a
    /// colour from the same file shows over the material's look; a material assigned since then
    /// shows its look, as on any body ([`Self::material_from_file`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub file_materials: std::collections::BTreeMap<String, String>,
    /// Per face of a body kept as it was saved (by its name there) that something is on, the face
    /// of the rebuilt body it is, as that body was before any edit of the features behind the kept
    /// one: written by a save after such an edit, when only the session still knows that body
    /// ([`crate::face_anchor::KeptFace`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub kept_faces: std::collections::BTreeMap<String, crate::face_anchor::KeptFace>,
    /// Per body kept as it was saved (by the base feature that brings it in), the bodies behind it
    /// that are not built at the moment, as while their feature is suppressed: whether each is
    /// hidden or stands on its own when it comes back. Written by a save, since only the session
    /// still knows ([`crate::face_anchor::KeptPieces`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub kept_pieces: std::collections::BTreeMap<u64, crate::face_anchor::KeptPieces>,
    /// The flat face per body (by body name) that a slicer export lays on the print bed.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub print_faces: std::collections::BTreeMap<String, crate::config::ConfigFaceTarget>,
    /// The face each live-canvas plugin draws on (`plugin.screen`), by plugin id: held by the
    /// target a face's look holds, so it is found again after edits, or reported gone.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub plugin_screens: std::collections::BTreeMap<String, crate::config::ConfigFaceTarget>,
    /// What a body looks like to a simulator, by body name; a body not listed is `Auto`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub collision_shapes: std::collections::BTreeMap<String, CollisionShape>,
    /// Visual style overrides by body name. Unlisted bodies follow the 3D view's style.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub body_visual_styles: std::collections::BTreeMap<String, BodyVisualStyle>,
    /// Bodies drawn without their edge lines (by body name), whatever the visual style: an
    /// overlay such as a thin label on a plate. Every other body draws them as the style says.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub edgeless_bodies: std::collections::BTreeSet<String>,
    /// Mesh bodies drawn with each side of their triangles as a faint line (by body name), in
    /// every visual style and with their edge lines hidden too: turned on for a mesh being
    /// inspected. Every other mesh body draws only its outlines.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub triangle_edge_bodies: std::collections::BTreeSet<String>,
    /// Bodies left out of the mass (by body name), set with `body.mass`: a body there only to be
    /// seen, such as a cable or tendon drawn along its route, keeps its material and its look
    /// but adds no mass, centre of mass or inertia to physical properties, the bill of materials'
    /// weight or a physics export. Every other body weighs what its material says.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub massless_bodies: std::collections::BTreeSet<String>,
    /// Bodies that weigh what they are given (kg, by body name), set with `body.mass`, in place of
    /// their volume times their material's density: a bought part modelled as a block, or a part
    /// whose mass is known. Its centre of mass is its shape's and its inertia scales with the
    /// mass; it keeps its material and its look. Every other body weighs what its material says.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub body_masses: std::collections::BTreeMap<String, f64>,
    /// Physical materials defined in this design (`material.create`), next to the built-in ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_materials: Vec<UserMaterial>,
    /// How each material touches others in a simulation (`material.contact`), by material name,
    /// built-in or this design's: its friction and restitution. A material not here has none,
    /// and the simulator uses its own.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub material_contacts: std::collections::BTreeMap<String, ContactProperties>,
    /// Appearance colour per body (by body name, sRGB); it overrides the material's look.
    #[serde(default, skip_serializing_if = "crate::appearance::Appearances::is_empty")]
    pub appearances: crate::appearance::Appearances,
    /// Separate section so an older writer can keep the marks even after removing the last finish.
    #[serde(default, skip_serializing_if = "crate::component_color::IdentificationColors::is_empty")]
    pub identification: crate::component_color::IdentificationColors,
    /// Bodies moved into another component than their feature's (by body name).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub body_components: std::collections::BTreeMap<String, u64>,
    /// Bodies moved into another component keep their place in the world: the transform from
    /// the new component's frame to the frame the body was made in (by body name).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub body_offsets: std::collections::BTreeMap<String, crate::Mat>,
    /// Browser groups (folders of bodies, sketches or construction planes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub browser_groups: Vec<BrowserGroup>,
    /// Named folders used to organise features in the timeline. They do not affect evaluation
    /// order; feature ids remain the source of truth when features are renamed or reordered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline_groups: Vec<TimelineGroup>,
    /// Browser order per component folder (`"<component>/<folder>"` → groups and item keys).
    /// The `components` folder orders a component's sub-components (by placement id); it is not
    /// drawn as a folder.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub browser_order: std::collections::BTreeMap<String, Vec<BrowserEntry>>,
    /// Named views: saved cameras.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named_views: Vec<NamedView>,
    /// Named selections: saved selections to select again in one click (#18716).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named_selections: Vec<NamedSelection>,
    /// The camera Home goes to, set with `view.set_home` (#19972); none: the iso view framing
    /// the model. Its name is not used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_view: Option<NamedView>,
    /// Named Section Analyses: sets of cutting planes that can be shown again (#20649).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_sections: Vec<crate::saved_sections::SavedSection>,
    /// Kept measurements (#39287): what is measured again when it is asked for, never the number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measurements: Vec<crate::measurements::KeptMeasurement>,
    /// Construction planes dragged to a size of their own, by feature id: `[x0, y0, x1, y1]` in the
    /// plane's own coordinates, mm. Others are drawn at their automatic size. Display only.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub plane_extents: std::collections::BTreeMap<u64, [f64; 4]>,
    /// The design's own FRONT and TOP (the axes navigator's Set as, #6455): its views, Home and the
    /// orbit follow them instead of the up axis preference. None: the preference's.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "solidcraft_viewport::frame_or_none")]
    pub view_frame: Option<solidcraft_viewport::ViewFrame>,
    /// Notes: text anchored to points in model space, drawn as screen-facing callouts (#1631).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<crate::notes::Note>,
    /// Model annotations (RFC 0025): annotation planes with their dimensions, feature control
    /// frames and datum features, by component, and each component's ISO or ASME choice. Browser
    /// items, never timeline features.
    #[serde(default, skip_serializing_if = "crate::annotations::Annotations::is_empty", deserialize_with = "crate::annotations::deserialize")]
    pub annotations: crate::annotations::Annotations,
    /// Weld graphics, independent of timeline features and bodies.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::weld::deserialize_records")]
    pub welds: Vec<crate::weld::WeldRecord>,
    /// The design's weld symbol standard (#24180 W42), one of [`crate::weld::SYMBOL_STANDARDS`]:
    /// what a new weld takes when it names none. None: the app's preference, as before.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::weld::deserialize_design_standard")]
    pub weld_standard: Option<String>,
    /// The welds converted to bodies (#24180 W78), each with a base feature holding a copy of one
    /// of its beads. Left out of the file when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weld_bodies: Vec<crate::weld::WeldBody>,
    /// The look every weld symbol in the 3D view takes where its own leaves a part unset (W79);
    /// none: the view's own. Left out of the file when none.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::weld_symbol_place::checked_look")]
    pub weld_symbol_look: Option<crate::weld_symbol_place::Look>,
    /// The design's execution class to EN 1090-2 (#24180 W43), for its welds as one weldment.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::weld::deserialize_execution_class")]
    pub weld_execution_class: Option<crate::weld::ExecutionClass>,
    /// The design's own copies of the welding procedures its welds name by their `wps` (#24180 W38).
    /// Left out of the file when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::weld_procedure::deserialize_procedures")]
    pub weld_procedures: Vec<crate::weld_procedure::KeptProcedure>,
    /// Bend notes (RFC 0025, §4.6): where each shows a sheet-metal bend's note, whose text is
    /// read from the bend. Off until asked for (`sheet.bend_notes.add`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bend_notes: Vec<crate::bend_notes::BendNote>,
    /// Design notes (#33142): whether each Assistant turn that changes the design is recorded,
    /// and the entries. Off and empty until `design_notes.record` turns it on.
    #[serde(default, skip_serializing_if = "crate::design_notes::DesignNotes::is_empty", deserialize_with = "crate::design_notes::deserialize")]
    pub design_notes: crate::design_notes::DesignNotes,
    /// What was hidden when the design was saved. A session takes it from here when the design
    /// opens and keeps the live state itself (`browser.visibility`: saved, and undone like any
    /// other change), so a document in a session leaves this empty; the session puts it back when
    /// it saves.
    #[serde(default, skip_serializing_if = "Visibility::is_empty")]
    pub visibility: Visibility,
    /// Per-placement Browser order. A top-level key survives a save in an older
    /// build even if it removes the last visibility setting it understands.
    #[serde(default, skip_serializing_if = "crate::placement_order::Orders::is_empty")]
    pub placement_orders: crate::placement_order::Orders,
    /// Kept at the top level so older builds preserve these paths even when an edit removes
    /// the last setting they know about and they omit the whole visibility record.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub hidden_sketch_copies: std::collections::BTreeMap<u64, std::collections::BTreeSet<Vec<u64>>>,
    /// The placements put somewhere directly, without a timeline entry, after a Capture Position entry had moved
    /// them: the occurrence's id, and that of the last such entry before it (#42112). While it is here, deleting the
    /// entry leaves the part where it was put ([`Document::keep_placed`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub placed_after: std::collections::BTreeMap<u64, u64>,
    /// The order its welds are made in, set by the user (#24180 W55): weld ids, first made first.
    /// Welds not in it have no place in the sequence. Empty: none set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weld_sequence: Vec<u64>,
    /// The design's drawings (#3890), by name, then id ([`crate::drawing::in_design`]), each behind
    /// its own `Arc`, so an undo step shares every drawing it didn't change. Each is read by its own
    /// family's rules ([`crate::format::read`]), never as a field of the design; a container keeps
    /// each in its own entry.
    #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty", serialize_with = "crate::drawing::serialize_inline")]
    pub drawings: Vec<std::sync::Arc<crate::drawing::Drawing>>,
    /// Plugin data, by `<plugin-id>/<path>`, as bytes: kept and saved back untouched, plugin or no
    /// plugin ([`crate::plugin_data`]). A container keeps each under `plugins/` beside the design;
    /// a plain JSON design can't hold it ([`Document::binary_data`]). Shared, so an edit that
    /// copies the design does not copy a plugin's large files.
    #[serde(default, skip_serializing, deserialize_with = "crate::plugin_data::deserialize")]
    pub plugin_data: crate::plugin_data::Files,
    /// Incoming omission evidence. from_json moves this into plugin_data; byte writers
    /// serialize its current evidence explicitly, alongside separately stored plugin files.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub plugin_data_omissions: serde_json::Value,
    /// Review markup pictures, by entry name (`<guid>.png` or `.jpg`), as bytes
    /// ([`crate::markup_image`]). A container keeps each under `markups/`, as a canvas keeps its
    /// image; a plain JSON design can't hold them ([`Document::binary_data`]). Shared, so an edit
    /// that copies the design does not copy the pictures.
    #[serde(default, skip_serializing, deserialize_with = "crate::markup_image::deserialize")]
    pub markup_images: std::collections::BTreeMap<String, crate::blob::Blob>,
}

/// A part of a design that a change can be limited to: [`Document::same_apart_from`] leaves it out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesignPart {
    /// [`Document::render`].
    Render,
    /// [`Document::appearances`].
    Appearances,
    /// The browser's groups and order, and [`Document::next_id`], which a new group takes its id from.
    Browser,
    /// [`Document::drawings`].
    Drawings,
    /// The notes and annotations on the model, and [`Document::next_id`], which a new one takes its id from.
    Callouts,
}

/// Every field, by [`Document::same_apart_from`] with nothing left out.
impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        self.same_apart_from(other, &[])
    }
}

/// The browser's view of a design: items and folders hidden or shown, sketch profiles and
/// dimensions shown, bodies locked. Saved with the design and an undo step of its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visibility {
    /// Live Browser order. The design carries it at the top level on disk.
    #[serde(skip)]
    pub placement_orders: crate::placement_order::Orders,
    /// Bodies by name.
    pub hidden_bodies: Vec<String>,
    /// Exact occurrence placements hidden with all descendants.
    pub hidden_occurrences: Vec<Vec<u64>>,
    /// Origin items (O, X, Y, Z, XY, XZ, YZ) and construction geometry, by name.
    pub hidden_origin: Vec<String>,
    /// Sketches by feature id.
    pub hidden_sketches: Vec<u64>,
    /// Copies of an otherwise shown sketch hidden at specific occurrence paths, by feature id.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub hidden_sketch_copies: std::collections::BTreeMap<u64, std::collections::BTreeSet<Vec<u64>>>,
    /// Finished sketches shown although a feature uses them.
    pub shown_sketches: Vec<u64>,
    /// Assembly joints by id: their glyphs are not drawn (they still constrain and move).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_joints: Vec<u64>,
    /// Weld symbols by weld graphic id: their symbols are not drawn in the 3D view (the welds and
    /// their beads still are).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_weld_symbols: Vec<u64>,
    /// Named joint origins whose triads are hidden. Their names are independent of joint and construction names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_joint_origins: Vec<String>,
    /// Saved cable routes by id: their centrelines are not drawn (their Cable bodies still are).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_routes: Vec<u64>,
    /// The browser's Origin folder is hidden (`None`: the app's preference decides).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_hidden: Option<bool>,
    /// Component Origin folders explicitly shown, by complete occurrence path. Hidden by default.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shown_component_origins: Vec<Vec<u64>>,
    /// Finished sketches whose closed profiles are not shaded, by feature id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_profiles: Vec<u64>,
    /// Finished sketches whose dimensions are shown, by feature id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shown_dimensions: Vec<u64>,
    /// Bodies locked in the browser (no move or delete), by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locked_bodies: Vec<String>,
    /// Browser folders and groups hidden themselves, by tree key: `<scope>/<folder>` or
    /// `<scope>/g<group id>`, where the scope is `c0` (the design) or `o:<placement path>`
    /// (`o:4/9/bodies`). Their items keep their own state: they are drawn again, as they were,
    /// once the folder is shown. Every weld's beads go by `c0/welds`, one weld's by
    /// `c0/welds/<weld id>`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_folders: Vec<String>,
    /// How opaque bodies and placements are drawn in the modelling view (`browser.opacity`),
    /// apart from their appearances. Shared, so an undo step and a check for a change cost
    /// nothing.
    #[serde(skip_serializing_if = "crate::display_opacity::unset")]
    pub opacity: std::sync::Arc<crate::display_opacity::DisplayOpacity>,
    /// Placements turned off, by exact occurrence path, with all their descendants: still drawn,
    /// see-through, and still counted in mass, the bill of materials and joints, but a click on
    /// one of their faces goes through to an enabled part behind it. Their edges and vertices
    /// stay pickable, so other parts can be sketched and built against them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled_occurrences: Vec<Vec<u64>>,
    /// Mark the viewport while shown and hidden items are swapped. Only the session and its
    /// undo steps remember this, even if the user moves individual items between the two sets.
    #[serde(skip)]
    pub swapped: bool,
    /// What Isolate changed, as it was before the first Isolate, for Unisolate. Never saved with
    /// the design: it lives in the session and its undo steps only.
    #[serde(skip)]
    pub before_isolate: Option<BeforeIsolate>,
}

/// The parts of [`Visibility`] an Isolate changes, kept so that Unisolate can put them back and
/// leave everything changed since (locks, sketches, dimensions) as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeforeIsolate {
    pub hidden_bodies: Vec<String>,
    pub hidden_occurrences: Vec<Vec<u64>>,
    pub hidden_folders: Vec<String>,
    /// The bodies on screen when the first Isolate began (world names). Those hidden now are
    /// what Isolate hid, which the view may show see-through or as edges.
    pub shown_bodies: std::collections::BTreeSet<String>,
    /// The tree keys of the welds whose beads an Isolate on a weld hid: Unisolate shows them again.
    pub hidden_welds: Vec<String>,
    /// The Welds folder's eye was closed when an Isolate on a weld opened it: Unisolate closes it again.
    pub welds_folder_hidden: bool,
    /// Only welds are isolated: no part was hidden, and Unisolate leaves the parts as they are.
    pub only_welds: bool,
}

impl Visibility {
    /// Keeps what an Isolate is about to change, unless an earlier Isolate is still in effect:
    /// Unisolate goes back to before the first one.
    pub fn remember_before_isolate(&mut self) {
        if self.before_isolate.is_none() {
            self.before_isolate = Some(BeforeIsolate {
                hidden_bodies: self.hidden_bodies.clone(),
                hidden_occurrences: self.hidden_occurrences.clone(),
                hidden_folders: self.hidden_folders.clone(),
                ..Default::default()
            });
        }
    }
}

/// The weld whose symbol the folder key `key` stood for up to 0.77.0: `c0/annotations/welds/<weld id>`. It is in
/// [`Visibility::hidden_weld_symbols`] now.
pub fn weld_symbol_key(key: &str) -> Option<u64> {
    key.strip_prefix("c0/annotations/welds/")?.parse().ok()
}

impl Visibility {
    /// Nothing hidden or shown one by one (the default view).
    pub fn is_empty(&self) -> bool {
        self.placement_orders.is_empty()
            && self.hidden_bodies.is_empty()
            && self.hidden_occurrences.is_empty()
            && self.hidden_origin.is_empty()
            && self.hidden_sketches.is_empty()
            && self.hidden_sketch_copies.is_empty()
            && self.shown_sketches.is_empty()
            && self.hidden_joints.is_empty()
            && self.hidden_weld_symbols.is_empty()
            && self.hidden_joint_origins.is_empty()
            && self.hidden_routes.is_empty()
            && self.origin_hidden.is_none()
            && self.shown_component_origins.is_empty()
            && self.hidden_profiles.is_empty()
            && self.shown_dimensions.is_empty()
            && self.locked_bodies.is_empty()
            && self.hidden_folders.is_empty()
            && self.opacity.is_empty()
            && self.disabled_occurrences.is_empty()
    }
}

/// A saved orbit camera; roll and up default to the original Z-up view for older designs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NamedView {
    #[serde(default)]
    pub name: String,
    pub target: cad_values::Vec3,
    pub yaw: f64,
    pub pitch: f64,
    pub distance: f64,
    #[serde(default)]
    pub fov: f64,
    #[serde(default)]
    pub roll: f64,
    #[serde(default)]
    pub up: solidcraft_viewport::UpAxis,
    /// The design frame the angles above are in. None: the up axis preference, as older designs
    /// saved them. A view applied in another frame turns into the design's own frame.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "solidcraft_viewport::frame_or_none")]
    pub frame: Option<solidcraft_viewport::ViewFrame>,
}

/// A named selection (#18716): what was selected, kept under a name to select again in one
/// click. Each item is a selection entry as `select.set` takes it (`{"type": "occurrence",
/// "path": […]}`, `{"type": "body", "name": …}`, `{"type": "feature", "id": …}`…); an item
/// that no longer exists is skipped when the selection is applied.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NamedSelection {
    pub name: String,
    #[serde(default, deserialize_with = "crate::json_budget::deserialize_items")]
    pub items: Vec<serde_json::Value>,
    /// The name was made by SolidCraft ("Selection3 – 4 faces"), so it follows an update; a
    /// name the user typed or renamed to stays, whatever it looks like.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated: bool,
}

/// A browser group: items of one folder (`bodies`, `sketches`, `construction`, `welds` or
/// `weld_symbols`) of a component, by key (body name, the feature id of a sketch or construction
/// plane, or a weld's id).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserGroup {
    #[serde(deserialize_with = "read_numbered_group_id")]
    pub id: ObjectId,
    pub name: String,
    #[serde(default)]
    pub component: u64,
    pub folder: String,
    /// The group that holds this one; `None` is the top level of its folder.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_numbered_group_parent")]
    pub parent: Option<ObjectId>,
    /// The group's items and child groups in display order. A child group missing here still
    /// belongs to it (its `parent` says so) and is listed after the ones that are here.
    #[serde(default)]
    pub items: Vec<BrowserEntry>,
}

// A browser group's id and parent load only as whole numbers, as before groups held an ObjectId.
// An order list tells a group from an item by the JSON type alone, so a group with a text id would
// read back as an item after a save. This refusal stays until group entries have a saved form that
// keeps their kind (#1017, the stage that gives groups random ids).
fn read_numbered_group_id<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<ObjectId, D::Error> {
    u64::deserialize(d).map(ObjectId::numbered)
}

fn read_numbered_group_parent<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<ObjectId>, D::Error> {
    Option::<u64>::deserialize(d).map(|parent| parent.map(ObjectId::numbered))
}

/// One line of a browser order list: a group (a number in a saved design) or an item (a string:
/// an item key or body name, so a body named `"1"` never clashes with group 1).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(untagged)]
pub enum BrowserEntry {
    Group(ObjectId),
    Item(String),
}

/// A JSON number is a group and a string is an item, whatever the string holds: a body named
/// with an id's 26 characters stays an item.
impl<'de> Deserialize<'de> for BrowserEntry {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<BrowserEntry, D::Error> {
        d.deserialize_any(BrowserEntryVisitor)
    }
}

/// Reads a [`BrowserEntry`]: a whole number or a string.
struct BrowserEntryVisitor;

impl serde::de::Visitor<'_> for BrowserEntryVisitor {
    type Value = BrowserEntry;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a group's id (a whole number) or an item's key (a string)")
    }

    fn visit_u64<E: serde::de::Error>(self, number: u64) -> std::result::Result<BrowserEntry, E> {
        Ok(BrowserEntry::Group(ObjectId::numbered(number)))
    }

    fn visit_i64<E: serde::de::Error>(self, number: i64) -> std::result::Result<BrowserEntry, E> {
        u64::try_from(number).map(|n| BrowserEntry::Group(ObjectId::numbered(n))).map_err(|_| E::custom("a group's id is not negative"))
    }

    fn visit_str<E: serde::de::Error>(self, key: &str) -> std::result::Result<BrowserEntry, E> {
        Ok(BrowserEntry::Item(key.to_string()))
    }

    fn visit_string<E: serde::de::Error>(self, key: String) -> std::result::Result<BrowserEntry, E> {
        Ok(BrowserEntry::Item(key))
    }
}

impl From<&str> for BrowserEntry {
    fn from(key: &str) -> Self {
        BrowserEntry::Item(key.to_string())
    }
}

impl From<String> for BrowserEntry {
    fn from(key: String) -> Self {
        BrowserEntry::Item(key)
    }
}

impl BrowserEntry {
    pub fn item(key: &str) -> Self {
        BrowserEntry::Item(key.to_string())
    }

    pub fn as_item(&self) -> Option<&str> {
        match self {
            BrowserEntry::Item(k) => Some(k),
            BrowserEntry::Group(_) => None,
        }
    }

    pub fn is_item(&self, key: &str) -> bool {
        self.as_item() == Some(key)
    }
}

/// How many groups may sit inside one another (a top-level group is level 1).
pub const MAX_GROUP_NESTING: usize = 8;

/// The folders a browser group or order list can be for. `components` only orders sub-components;
/// `welds` (the Welds folder) and `weld_symbols` (the Annotations folder's weld symbols) hold weld
/// ids, in component 0 (W41).
pub const BROWSER_FOLDERS: [&str; 6] = ["bodies", "sketches", "construction", "components", "welds", "weld_symbols"];

impl BrowserGroup {
    /// The keys of the items directly in this group, in order.
    pub fn item_keys(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(BrowserEntry::as_item)
    }

    /// Whether this group holds the item directly.
    pub fn has_item(&self, key: &str) -> bool {
        self.items.iter().any(|e| e.is_item(key))
    }
}

/// A saved history folder. Folders may nest; each feature or joint belongs to at most one folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimelineGroup {
    pub id: ObjectId,
    pub name: String,
    /// The containing feature folder. `None` places the folder at the timeline root.
    #[serde(default)]
    pub parent: Option<ObjectId>,
    #[serde(default)]
    pub features: Vec<u64>,
    /// Joints stored in this timeline folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joints: Vec<u64>,
}

/// The first feature-history folder whose own and nested features do not form one
/// uninterrupted run in the timeline.
pub fn non_contiguous_timeline_group(features: &[Feature], groups: &[TimelineGroup]) -> Option<ObjectId> {
    let positions: std::collections::BTreeMap<u64, usize> = features.iter().enumerate().map(|(index, feature)| (feature.id, index)).collect();
    let mut stats = std::collections::BTreeMap::new();
    let mut children = std::collections::BTreeMap::new();
    for group in groups {
        let mut count = 0usize;
        let mut first = usize::MAX;
        let mut last = 0usize;
        for index in group.features.iter().filter_map(|feature| positions.get(feature)) {
            count = count.saturating_add(1);
            first = first.min(*index);
            last = last.max(*index);
        }
        stats.insert(group.id, (count, first, last));
        children.entry(group.id).or_insert(0usize);
        if let Some(parent) = group.parent {
            let child_count = children.entry(parent).or_insert(0);
            *child_count = child_count.saturating_add(1);
        }
    }
    let parents: std::collections::BTreeMap<ObjectId, Option<ObjectId>> = groups.iter().map(|group| (group.id, group.parent)).collect();
    let mut pending: Vec<ObjectId> = groups.iter().filter(|group| children.get(&group.id) == Some(&0)).map(|group| group.id).collect();
    while let Some(id) = pending.pop() {
        let (count, first, last) = stats.get(&id).copied().unwrap_or_default();
        if count > 0 && last.saturating_sub(first).saturating_add(1) != count {
            return Some(id);
        }
        if let Some(parent) = parents.get(&id).copied().flatten() {
            if let Some((parent_count, parent_first, parent_last)) = stats.get_mut(&parent) {
                *parent_count = parent_count.saturating_add(count);
                if count > 0 {
                    *parent_first = (*parent_first).min(first);
                    *parent_last = (*parent_last).max(last);
                }
            }
            if let Some(remaining) = children.get_mut(&parent) {
                *remaining = remaining.saturating_sub(1);
                if *remaining == 0 {
                    pending.push(parent);
                }
            }
        }
    }
    None
}

/// The innermost feature-history folder that holds every one of `features` and of the folders
/// `inner`, directly or through its nested folders: where a new folder made of them goes. `None`
/// when one of them is in no folder, when no folder holds them all, or when both lists are empty.
pub fn common_timeline_group(groups: &[TimelineGroup], features: &[u64], inner: &[ObjectId]) -> Option<ObjectId> {
    let parents: std::collections::BTreeMap<ObjectId, Option<ObjectId>> = groups.iter().map(|group| (group.id, group.parent)).collect();
    let parent = |id: ObjectId| parents.get(&id).copied().flatten().filter(|parent| parents.contains_key(parent));
    let holders: std::collections::BTreeMap<u64, ObjectId> =
        groups.iter().flat_map(|group| group.features.iter().map(|feature| (*feature, group.id))).collect();
    let mut holding = features.iter().map(|feature| holders.get(feature).copied()).chain(inner.iter().map(|group| parent(*group)));

    // The folders around the first item, innermost first, and where each folder met so far joins
    // them: every folder is walked once, however many items it holds.
    let mut around = Vec::new();
    let mut joins = std::collections::BTreeMap::new();
    let mut at = holding.next()?;
    while let Some(id) = at {
        if joins.insert(id, around.len()).is_some() {
            return None;
        }
        around.push(id);
        at = parent(id);
    }
    let mut innermost = 0usize;
    for holder in holding {
        let mut id = holder?;
        let mut path = Vec::new();
        let join = loop {
            if let Some(join) = joins.get(&id) {
                break *join;
            }
            if path.len() >= groups.len() {
                return None;
            }
            path.push(id);
            id = parent(id)?;
        };
        joins.extend(path.into_iter().map(|id| (id, join)));
        innermost = innermost.max(join);
    }
    around.get(innermost).copied()
}

fn default_format() -> String {
    crate::format::format_string(crate::format::FORMAT)
}
/// A placed body's name (`KB (K:2)`, or `"KB"@occ[3/7]` when that would be ambiguous) with its
/// source body renamed by `renames`; `None` when `name` is not a placement of a renamed body.
pub(crate) fn renamed_placement(name: &str, renames: &std::collections::HashMap<&str, &str>) -> Option<String> {
    if name.ends_with(')') {
        // A source or occurrence name may hold " (" itself: the source is the renamed prefix.
        for (at, _) in name.match_indices(" (") {
            if let Some(new) = name.get(..at).and_then(|source| renames.get(source)) {
                return Some(format!("{new}{}", name.get(at..).unwrap_or_default()));
            }
        }
    }
    let (encoded, ids) = name.split_once("@occ[")?;
    let source: String = serde_json::from_str(encoded).ok()?;
    let new = renames.get(source.as_str())?;
    Some(format!("{}@occ[{ids}", serde_json::to_string(new).ok()?))
}

fn default_units() -> String {
    "mm".into()
}

/// As its file holds it ([`crate::pick_distances::in_file`]).
impl Serialize for Document {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        Document::serialize(&crate::pick_distances::in_file(self), serializer)
    }
}

impl<'de> Deserialize<'de> for Document {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        Document::deserialize(deserializer)
    }
}

impl Default for Document {
    fn default() -> Self {
        Document::new("Untitled")
    }
}

impl Document {
    /// Move the saved view into the session, where the sketch eyes and paths travel together.
    pub fn take_visibility(&mut self) -> Visibility {
        let mut view = std::mem::take(&mut self.visibility);
        view.placement_orders = std::mem::take(&mut self.placement_orders);
        view.hidden_sketch_copies.append(&mut self.hidden_sketch_copies);
        // Up to 0.77.0 the browser hid one weld's symbol by a folder key of its own.
        let mut hidden: std::collections::HashSet<u64> = view.hidden_weld_symbols.iter().copied().collect();
        let old = view.hidden_folders.extract_if(.., |key| weld_symbol_key(key).is_some());
        view.hidden_weld_symbols.extend(old.filter_map(|key| weld_symbol_key(&key)).filter(|id| hidden.insert(*id)));
        view
    }

    /// Store the view in the design for saving. See [`Self::hidden_sketch_copies`].
    pub fn set_visibility(&mut self, mut view: Visibility) {
        self.placement_orders = std::mem::take(&mut view.placement_orders);
        self.hidden_sketch_copies = std::mem::take(&mut view.hidden_sketch_copies);
        self.visibility = view;
    }

    /// The next shared identity, including auxiliary lists written by older versions or
    /// populated programmatically. Reading it does not reserve an id (used by joint previews).
    pub fn next_item_id(&self) -> Result<u64> {
        let a = &self.assembly;
        let largest = self
            .browser_groups
            .iter()
            .filter_map(|g| g.id.number())
            .chain(self.timeline_groups.iter().filter_map(|g| g.id.number()))
            .chain(self.user_parameter_groups.groups().iter().map(|g| g.id))
            .chain(self.canvases.iter().filter_map(|c| c.id.number()))
            .chain(self.point_clouds.iter().filter_map(|c| c.id.number()))
            .chain(self.notes.iter().filter_map(|n| n.id.number()))
            .chain(self.measurements.iter().filter_map(|m| m.id.number()))
            .chain(self.annotations.ids())
            .chain(self.welds.iter().map(|w| w.id))
            .chain(self.bend_notes.iter().filter_map(|n| n.id.number()))
            .chain(a.joints.iter().map(|j| j.id))
            .chain(a.contact_sets.iter().map(|c| c.id))
            .chain(a.studies.iter().map(|s| s.id))
            .chain(a.exploded.iter().map(|v| v.id))
            .chain(a.rigid_groups.iter().map(|g| g.id))
            .chain(self.cable_routes.iter().map(|r| r.id))
            .chain(self.configs.rows.iter().map(|r| r.id))
            .chain(self.saved_sections.iter().map(|s| s.id))
            .max()
            .unwrap_or(0);
        let floor = largest.checked_add(1).ok_or_else(|| DocError::Invalid("too many items in the design".into()))?;
        Ok(self.next_id.max(floor).max(1))
    }

    /// Whether `id` is already held by any feature, component, occurrence or auxiliary item.
    pub(crate) fn item_id_used(&self, id: u64) -> bool {
        self.item_ids().any(|used| used == id)
    }

    pub(crate) fn item_ids(&self) -> impl Iterator<Item = u64> + '_ {
        let a = &self.assembly;
        self.features
            .iter()
            .map(|f| f.id)
            .chain(self.components.iter().map(|c| c.id))
            .chain(self.occurrences.iter().map(|o| o.id))
            .chain(self.browser_groups.iter().filter_map(|g| g.id.number()))
            .chain(self.timeline_groups.iter().filter_map(|g| g.id.number()))
            .chain(self.user_parameter_groups.groups().iter().map(|g| g.id))
            .chain(self.canvases.iter().filter_map(|c| c.id.number()))
            .chain(self.point_clouds.iter().filter_map(|c| c.id.number()))
            .chain(self.notes.iter().filter_map(|n| n.id.number()))
            .chain(self.measurements.iter().filter_map(|m| m.id.number()))
            .chain(self.annotations.ids())
            .chain(self.welds.iter().map(|w| w.id))
            .chain(self.bend_notes.iter().filter_map(|n| n.id.number()))
            .chain(a.joints.iter().map(|j| j.id))
            .chain(a.contact_sets.iter().map(|c| c.id))
            .chain(a.studies.iter().map(|s| s.id))
            .chain(a.exploded.iter().map(|v| v.id))
            .chain(a.rigid_groups.iter().map(|g| g.id))
            .chain(self.cable_routes.iter().map(|r| r.id))
            .chain(self.configs.rows.iter().map(|r| r.id))
            .chain(self.saved_sections.iter().map(|s| s.id))
    }

    /// Reserve an identity in the saved counter. Removing an item never rewinds this counter.
    pub fn allocate_id(&mut self) -> Result<u64> {
        let floor = self.next_item_id()?;
        Self::take_id(&mut self.next_id, floor)
    }

    /// A new design object's id: the one function that makes one. Today it is the numbered id
    /// [`Self::allocate_id`] reserves, so files and replies stay as they were; stage 4 of #1017
    /// makes it random.
    pub fn new_object_id(&mut self) -> Result<ObjectId> {
        Ok(ObjectId::numbered(self.allocate_id()?))
    }

    /// The id [`Self::allocate_model_id`] gives next, reserving nothing.
    pub fn next_model_id(&self) -> u64 {
        self.next_id.max(1)
    }

    /// Reserve an identity for a feature, a component or an occurrence. These kinds take the
    /// counter alone: unlike [`Self::allocate_id`] they skip the floor over the other kinds'
    /// ids, which gives the same id in a healthy design, where the counter is past every id.
    pub fn allocate_model_id(&mut self) -> Result<u64> {
        Self::take_id(&mut self.next_id, 1)
    }

    /// Where every new id is taken from the counter: the counter, or `floor` if that is larger,
    /// and the counter moves past it. Used directly only where the counter is borrowed apart
    /// from the rest of the design.
    pub(crate) fn take_id(counter: &mut u64, floor: u64) -> Result<u64> {
        let id = (*counter).max(floor);
        *counter = id.checked_add(1).ok_or_else(|| DocError::Invalid("too many items in the design".into()))?;
        Ok(id)
    }

    /// Reserve `count` consecutive identities in the saved counter and return the first.
    /// Equivalent to calling [`Self::allocate_id`] `count` times without rescanning existing items.
    pub fn allocate_ids(&mut self, count: usize) -> Result<u64> {
        let first = self.next_item_id()?;
        if count == 0 {
            return Ok(first);
        }
        let n = u64::try_from(count).map_err(|_| DocError::Invalid("too many items in the design".into()))?;
        self.next_id = first.checked_add(n).ok_or_else(|| DocError::Invalid("too many items in the design".into()))?;
        Ok(first)
    }

    pub fn new(name: &str) -> Self {
        Document {
            load_warnings: Vec::new(),
            faces_renumbered: false,
            pieces_named_before: false,
            rounds_named_before: false,
            unstitch_names_unsettled: Vec::new(),
            renamed_faces: Vec::new(),
            pieces_never_asked: false,
            threads_as_symbols: false,
            tangents_estimated: false,
            unsure_picks: Vec::new(),
            joins_saved_as_one: Default::default(),
            body_name_log: NameLog::default(),
            param_name_log: NameLog::default(),
            remade_log: Default::default(),
            newer_file: None,
            container_generator: None,
            weld_touches: Default::default(),
            beads_rebuilt: Default::default(),
            copied_bodies: Default::default(),
            body_origins: Default::default(),
            render: Default::default(),
            format: default_format(),
            format_pending: crate::format::pending_names(),
            name: name.into(),
            units: default_units(),
            certify_geometry: false,
            kernel: None,
            kept_on_solidcore: None,
            runs_on: Default::default(),
            metadata: Default::default(),
            params: Vec::new(),
            text_params: Vec::new(),
            user_parameter_groups: Default::default(),
            features: crate::Features::default(),
            marker: None,
            next_id: 1,
            reserved_body_names: Default::default(),
            first_box_picks: Default::default(),
            deleted_feature_names: Default::default(),
            components: crate::Components::default(),
            next_component_color_index: 0,
            occurrences: Vec::new(),
            assembly: Default::default(),
            cable_routes: Vec::new(),
            sheet: Default::default(),
            plastic: Default::default(),
            configs: Default::default(),
            parts: Default::default(),
            weld_parts: Default::default(),
            gears: Default::default(),
            links: Default::default(),
            linked_bodies_left_out: false,
            body_components: Default::default(),
            body_offsets: Default::default(),
            materials: Default::default(),
            file_materials: Default::default(),
            collision_shapes: Default::default(),
            body_visual_styles: Default::default(),
            edgeless_bodies: Default::default(),
            triangle_edge_bodies: Default::default(),
            massless_bodies: Default::default(),
            body_masses: Default::default(),
            kept_faces: Default::default(),
            kept_pieces: Default::default(),
            print_faces: Default::default(),
            plugin_screens: Default::default(),
            user_materials: Vec::new(),
            material_contacts: Default::default(),
            appearances: Default::default(),
            identification: Default::default(),
            favorites: Default::default(),
            canvases: Vec::new(),
            point_clouds: Vec::new(),
            param_comments: Default::default(),
            browser_groups: Vec::new(),
            timeline_groups: Vec::new(),
            browser_order: Default::default(),
            named_views: Vec::new(),
            named_selections: Vec::new(),
            home_view: None,
            saved_sections: Vec::new(),
            measurements: Vec::new(),
            plane_extents: std::collections::BTreeMap::new(),
            view_frame: None,
            notes: Vec::new(),
            annotations: Default::default(),
            welds: Vec::new(),
            weld_standard: None,
            weld_bodies: Vec::new(),
            weld_symbol_look: None,
            weld_execution_class: None,
            weld_procedures: Vec::new(),
            bend_notes: Vec::new(),
            design_notes: Default::default(),
            visibility: Visibility::default(),
            hidden_sketch_copies: Default::default(),
            placed_after: Default::default(),
            placement_orders: Default::default(),
            weld_sequence: Vec::new(),
            drawings: Vec::new(),
            plugin_data: Default::default(),
            plugin_data_omissions: serde_json::Value::Null,
            markup_images: Default::default(),
        }
    }

    /// Rename body `old` to `new` where the design keeps things by body name outside its
    /// features: materials, print faces, appearances, plastic rules, configuration columns, offsets, components and the
    /// browser's groups and order, intended contacts, annotations on the model, and drawing references. (The features are the rename command's to change.)
    ///
    /// A name the design numbered (`Body1`) is not used again after the rename: the design's
    /// counter starts over at every evaluation, so without this a design that is evaluated
    /// again hands the freed name to the next body (#4957). Every counted name is reserved as
    /// soon as a body has it (`Session::pin_body_names`), so this only matters for a design
    /// that has not been through a command since then. `new` may be a reserved name: a rename
    /// is deliberate, and the body then has what the design keeps under it.
    pub fn rename_body_keys(&mut self, old: &str, new: &str) {
        self.rename_body_keys_slice(&[(old, new)]);
    }

    /// Update all document maps, tables, and browser lists simultaneously for a batch of accepted
    /// `(old, new)` body renames (safe for both chains and cycles), running one pass over list
    /// collections (`appearances.faces`, `configs.columns`, `browser_groups`, `named_selections`,
    /// `browser_order`). Kept measurements need the feature that made each body too
    /// ([`Document::rename_measured_bodies`]).
    pub fn rename_body_keys_batch(&mut self, pairs: &[(String, String)]) {
        if pairs.is_empty() {
            return;
        }
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(old, new)| (old.as_str(), new.as_str())).collect();
        self.rename_body_keys_slice(&refs);
    }

    fn rename_body_keys_slice(&mut self, pairs: &[(&str, &str)]) {
        if pairs.is_empty() {
            return;
        }
        fn remap_body_map<V>(map: &mut std::collections::BTreeMap<String, V>, pairs: &[(&str, &str)]) {
            if map.is_empty() {
                return;
            }
            let mut moved: Vec<(String, V)> = Vec::new();
            for &(old, new) in pairs {
                if let Some(value) = map.remove(old) {
                    moved.push((new.to_string(), value));
                }
            }
            for (new, value) in moved {
                map.insert(new, value);
            }
        }
        fn remap_body_set(set: &mut std::collections::BTreeSet<String>, pairs: &[(&str, &str)]) {
            if set.is_empty() {
                return;
            }
            let mut moved: Vec<String> = Vec::new();
            for &(old, new) in pairs {
                if set.remove(old) {
                    moved.push(new.to_string());
                }
            }
            set.extend(moved);
        }

        for plane in self.saved_sections.iter_mut().flat_map(|section| &mut section.planes) {
            if let Some(key) = plane.attachment.as_mut().and_then(|a| a.support.output.as_mut())
                && let Some((_, name)) = pairs.iter().find(|(old, _)| *old == key.as_str())
            {
                *key = (*name).to_owned();
            }
        }
        for drawing in &mut self.drawings {
            // An untouched drawing keeps its `Arc`: history tells changes by it.
            if let Some(renamed) = crate::drawing::with_bodies_renamed(drawing, pairs) {
                *drawing = std::sync::Arc::new(renamed);
            }
        }
        for &(old, _) in pairs {
            if is_counted_body_name(old) {
                self.reserved_body_names.insert(old.to_string());
            }
        }
        for (_, body) in self.features.iter_mut().flat_map(|f| &mut f.pieces_by_face) {
            if let Some((_, new)) = pairs.iter().find(|(old, _)| old == body) {
                *body = (*new).to_string();
            }
        }
        remap_body_map(&mut self.materials, pairs);
        remap_body_map(&mut self.file_materials, pairs);
        remap_body_map(&mut self.collision_shapes, pairs);
        remap_body_map(&mut self.body_visual_styles, pairs);
        remap_body_set(&mut self.edgeless_bodies, pairs);
        remap_body_set(&mut self.triangle_edge_bodies, pairs);
        remap_body_set(&mut self.massless_bodies, pairs);
        remap_body_map(&mut self.body_masses, pairs);
        if !self.print_faces.is_empty() {
            let mut moved = Vec::new();
            for &(old, new) in pairs {
                if let Some(mut face) = self.print_faces.remove(old) {
                    face.body = new.to_string();
                    moved.push((new.to_string(), face));
                }
            }
            for (new, face) in moved {
                self.print_faces.insert(new, face);
            }
        }
        remap_body_map(&mut self.plastic.assigned, pairs);
        remap_body_map(&mut self.appearances.bodies, pairs);
        remap_body_map(&mut self.identification.bodies, pairs);
        remap_body_map(&mut self.body_offsets, pairs);
        remap_body_map(&mut self.body_components, pairs);
        let renames: std::collections::HashMap<&str, &str> = pairs.iter().copied().collect();
        // A rename need not evaluate the design again: the copies' sources have their new names at once.
        if self.copied_bodies.values().flatten().any(|name| renames.contains_key(name.as_str())) {
            for name in std::sync::Arc::make_mut(&mut self.copied_bodies).values_mut().flatten() {
                if let Some(&new) = renames.get(name.as_str()) {
                    *name = new.to_string();
                }
            }
        }
        if pairs.iter().any(|(old, _)| self.body_origins.contains_key(*old)) {
            remap_body_map(std::sync::Arc::make_mut(&mut self.body_origins), pairs);
        }
        let targets: std::collections::HashSet<&str> = pairs.iter().map(|&(_, new)| new).collect();
        for f in &mut self.appearances.faces {
            if let Some(&new) = renames.get(f.body.as_str()) {
                f.body = new.to_string();
            }
        }
        self.annotations.rename_bodies(&renames);
        // A weld's picks follow their part's new name: by the old one the weld was lost (item 20)
        for pick in self.welds.iter_mut().flat_map(|w| w.settings.picks.values_mut().flatten()) {
            if let Some(&new) = pick.body.as_deref().and_then(|b| renames.get(b)) {
                pick.body = Some(new.to_string());
            }
        }
        // and so do the parts their clicks go with (W660)
        for s in self.welds.iter_mut().map(|w| &mut w.settings) {
            let kept = s.picks.values_mut().flatten().filter_map(|p| p.from_edges.as_mut()).chain(&mut s.corners_from);
            for name in kept.flat_map(|from| [&mut from.part, &mut from.beside]).flatten() {
                if let Some(&new) = renames.get(name.as_str()) {
                    *name = new.to_string();
                }
            }
        }
        for touched in self.weld_bodies.iter_mut().map(|b| &mut b.touched) {
            if touched.iter().any(|b| renames.contains_key(b.as_str())) {
                let new = |b: String| renames.get(b.as_str()).map_or_else(|| b.clone(), |new| (*new).to_string());
                *touched = std::mem::take(touched).into_iter().map(new).collect();
            }
        }
        for limits in self.welds.iter_mut().filter_map(|w| w.settings.limits.as_mut()) {
            limits.rename_bodies(|body| renames.get(body).map(|new| (*new).to_string()));
        }
        // A saved intended contact's body side follows its body, also by a placed name (`KB (K:2)`
        // becomes `KC (K:2)`), so a body that later takes the old name is not paired in its place
        // (#32248). No body has the new name yet, so a side saved under it names a body that is
        // gone: it stays gone rather than pairing this body, as a saved selection does. The
        // decisions on clashes and the findings of the last saved check do the same (#39281).
        if !(self.assembly.intended_contacts.is_empty() && self.assembly.clash_review.is_empty()) {
            let sources: std::collections::HashSet<&str> =
                self.features.iter().flat_map(|f| f.body_names.iter().chain(&f.split_names).map(String::as_str)).collect();
            // Gives `name` its new name; false: its body is gone.
            let follow = |name: &mut String| {
                if let Some(&new) = renames.get(name.as_str()) {
                    *name = new.to_string();
                } else if targets.contains(name.as_str()) {
                    return false;
                } else if !sources.contains(name.as_str())
                    && let Some(placed) = renamed_placement(name, &renames)
                {
                    *name = placed;
                }
                true
            };
            let assembly = &mut self.assembly;
            let contacts = assembly.intended_contacts.iter_mut().flat_map(|c| [&mut c.a, &mut c.b]);
            let decisions = assembly.clash_review.decisions.iter_mut().flat_map(|d| [&mut d.a, &mut d.b]);
            for side in contacts.chain(decisions) {
                if let crate::motion::ContactSide::Body(name) = side
                    && !follow(name)
                {
                    *side = crate::motion::ContactSide::GoneBody(std::mem::take(name));
                }
            }
            for body in assembly.clash_review.findings.iter_mut().flat_map(|f| [&mut f.a, &mut f.b]).filter(|b| !b.gone) {
                body.gone = !(follow(&mut body.body) && body.source.as_mut().is_none_or(follow));
            }
        }
        // A plugin's screen follows its body, so a body given the old name is not drawn on in its place.
        for screen in self.plugin_screens.values_mut() {
            if let Some(&new) = renames.get(screen.body.as_str()) {
                screen.body = new.to_string();
            }
        }
        for column in &mut self.configs.columns {
            match column {
                crate::config::Column::Material(body) | crate::config::Column::Appearance(body) => {
                    if let Some(&new) = renames.get(body.as_str()) {
                        *body = new.to_string();
                    }
                }
                crate::config::Column::FaceAppearance(target) => {
                    if let Some(&new) = renames.get(target.body.as_str()) {
                        target.body = new.to_string();
                    }
                }
                _ => {}
            }
        }
        let rename = |e: &mut BrowserEntry| {
            if let Some(&new) = e.as_item().and_then(|name| renames.get(name)) {
                *e = BrowserEntry::item(new);
            }
        };
        for g in self.browser_groups.iter_mut().filter(|g| g.folder == "bodies") {
            g.items.iter_mut().for_each(rename);
        }
        // Saved selections keep pointing at the renamed body (its faces and edges too), so a
        // body given the old name later is not selected in its place (#18716). No body has the
        // new name yet, so an item saved under it names a body that is gone (a pattern copy a
        // lower count removed, say): it stays gone rather than selecting this body, which may
        // have been made by the same feature.
        for item in self.named_selections.iter_mut().flat_map(|x| x.items.iter_mut()) {
            let key = match item.get("type").and_then(serde_json::Value::as_str) {
                Some("body") => "name",
                Some("face" | "edge") => "body",
                _ => continue,
            };
            let Some(o) = item.as_object_mut() else { continue };
            let named = o.get(key).and_then(serde_json::Value::as_str).map(str::to_string);
            if let Some(named) = named.as_deref() {
                if let Some(&new) = renames.get(named) {
                    o.insert(key.into(), serde_json::Value::from(new));
                } else if targets.contains(named) {
                    o.insert("gone".into(), serde_json::Value::Bool(true));
                }
            }
        }
        for (_, v) in self.browser_order.iter_mut().filter(|(k, _)| k.ends_with("/bodies")) {
            v.iter_mut().for_each(rename);
        }
    }

    /// Record one simultaneous body rename step (`pairs`) on this design.
    pub fn note_body_renames(&mut self, pairs: impl IntoIterator<Item = (String, String)>) {
        self.body_name_log.note(pairs);
    }

    /// Simultaneous body rename map from `self`'s body names to `other`'s body names. Empty if the
    /// designs share no rename and at least one of their logs was truncated.
    pub fn body_renames_to(&self, other: &Document) -> std::collections::BTreeMap<String, String> {
        self.body_name_log.renames_to(&other.body_name_log)
    }

    /// Record one simultaneous parameter rename step (`pairs`) on this design.
    pub(crate) fn note_param_renames(&mut self, pairs: impl IntoIterator<Item = (String, String)>) {
        self.param_name_log.note(pairs);
    }

    /// Like [`Document::body_renames_to`], for the parameters' names.
    pub fn param_renames_to(&self, other: &Document) -> std::collections::BTreeMap<String, String> {
        self.param_name_log.renames_to(&other.param_name_log)
    }

    /// `drawing`, saved with this design, as it reads in `other`: its references follow every
    /// body that `other`'s features store under another name. `None` when none changes. For undo
    /// and redo, which keep one part's history apart from the other's.
    ///
    /// A feature's names are matched slot by slot, and a frame member's by its line's id. A name
    /// pair counts as a rename only when the old name is gone from `other` and the new one was not
    /// in this design: a pattern whose sources were reordered moves its names between slots
    /// without renaming any body.
    pub fn drawing_as_named_in(&self, drawing: &crate::drawing::Drawing, other: &Document) -> Option<crate::drawing::Drawing> {
        self.drawing_as_named_in_with(drawing, other, &[])
    }

    /// Like [`Document::drawing_as_named_in`], also applying `explicit` body renames (`(from, to)`
    /// as recorded across cyclical or batched renames) alongside inferred feature slot renames.
    pub fn drawing_as_named_in_with(
        &self,
        drawing: &crate::drawing::Drawing,
        other: &Document,
        explicit: &[(&str, &str)],
    ) -> Option<crate::drawing::Drawing> {
        let named = |d: &Document| -> std::collections::HashSet<String> {
            let mut all: std::collections::HashSet<String> = std::collections::HashSet::new();
            for f in &d.features {
                all.extend(f.body_names.iter().filter(|n| !n.is_empty()).cloned());
                if let FeatureKind::FrameMember { names, .. } = &f.kind {
                    all.extend(names.values().filter(|n| !n.is_empty()).cloned());
                }
            }
            all
        };
        let (here, there) = (named(self), named(other));
        let others: std::collections::HashMap<u64, &Feature> = other.features.iter().map(|f| (f.id, f)).collect();
        let mut renames: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
        for f in &self.features {
            let Some(o) = others.get(&f.id) else { continue };
            let mut pairs: Vec<(&str, &str)> = f.body_names.iter().zip(&o.body_names).map(|(a, b)| (a.as_str(), b.as_str())).collect();
            if let (FeatureKind::FrameMember { names: mine, .. }, FeatureKind::FrameMember { names: theirs, .. }) = (&f.kind, &o.kind) {
                pairs.extend(mine.iter().filter_map(|(line, a)| Some((a.as_str(), theirs.get(line)?.as_str()))));
            }
            for (old, new) in pairs {
                if old != new && !old.is_empty() && !new.is_empty() && !there.contains(old) && !here.contains(new) {
                    renames.insert(old, new);
                }
            }
        }
        for &(old, new) in explicit {
            if old != new && !old.is_empty() && !new.is_empty() {
                renames.insert(old, new);
            }
        }
        // The paths first, while the bodies still have the names they have here.
        let placed = self.drawing_as_placed_in(drawing, other, &|name| renames.get(name).copied().unwrap_or(name).to_string());
        let renamed = crate::drawing::with_bodies_renamed(placed.as_ref().unwrap_or(drawing), &renames.into_iter().collect::<Vec<_>>());
        renamed.or(placed)
    }

    /// Give the references of this design's drawings to the bodies `remade` the features, paths
    /// and names that build them now, and keep the change for Undo and Redo, which follow it
    /// ([`Document::drawing_as_remade_in`]). Returns each drawing with references that keep a face
    /// or edge name the change has no other name for, so they read lost: its name and how many.
    pub fn remake_drawing_references(&mut self, remade: Vec<crate::drawing::remade::RemadeBody>) -> Vec<(String, usize)> {
        let mut missed = Vec::new();
        for drawing in &mut self.drawings {
            // An untouched drawing keeps its `Arc`: history tells changes by it.
            if let Some((followed, n)) = crate::drawing::remade::with_bodies_remade(drawing, &remade, false) {
                if n > 0 {
                    missed.push((followed.name.clone(), n));
                }
                *drawing = std::sync::Arc::new(followed);
            }
        }
        self.remade_log.note(remade);
        missed
    }

    /// `drawing`, saved with this design, with its references to bodies another feature builds
    /// in `other` ([`Document::remake_drawing_references`]) as `other` names them, as
    /// [`Document::drawing_as_named_in`] does for renamed bodies. `None` when none changes.
    pub fn drawing_as_remade_in(&self, drawing: &crate::drawing::Drawing, other: &Document) -> Option<crate::drawing::Drawing> {
        let mut out: Option<crate::drawing::Drawing> = None;
        for (step, back) in self.remade_log.steps_to(&other.remade_log) {
            if let Some((followed, _)) = crate::drawing::remade::with_bodies_remade(out.as_ref().unwrap_or(drawing), &step, back) {
                out = Some(followed);
            }
        }
        out
    }

    /// The single body rename (old name, new name) that turns `previous` into this design,
    /// when that is all that changed: the features' stored body names (`made` gives the names
    /// each feature's bodies have now, by feature id, and the name slots its evaluation left
    /// empty, `ModelState::pattern_left_out`), typed body references, participants and what
    /// [`Document::rename_body_keys`] renames. `None` for any other change.
    pub fn body_rename_from(&self, previous: &Document, made: impl Fn(u64) -> (Vec<String>, Vec<usize>)) -> Option<(String, String)> {
        if self.features.len() != previous.features.len() {
            return None;
        }
        let mut rename: Option<(String, String)> = None;
        let mut maker = 0;
        for (a, b) in previous.features.iter().zip(&self.features) {
            if a.id != b.id {
                return None;
            }
            if a.body_names == b.body_names {
                continue;
            }
            let (now, left_out) = made(a.id);
            // The stored slot of each body built now (an Import's pass its skipped bodies by, an
            // Endplate Connector's the slots its evaluation left empty).
            let at: std::collections::HashMap<usize, &String> = b.body_name_slots_left_out(now.len(), &left_out).into_iter().zip(&now).collect();
            for (k, name) in b.body_names.iter().enumerate() {
                let current = at.get(&k).copied();
                // Slots the rename left alone, and the ones it set to the names they have now.
                if a.body_names.get(k) == Some(name) || name.trim().is_empty() || current == Some(name) {
                    continue;
                }
                let pair = (current?.clone(), name.clone());
                match &rename {
                    Some(r) if *r != pair => return None,
                    _ => (rename, maker) = (Some(pair), a.id),
                }
            }
        }
        let (old, new) = rename?;
        // A feature that already names `new` finds a body by that name once it is given: one it
        // could not find before (it failed), or another body. That changes what the feature
        // builds, so it is more than a new name.
        if previous.features.iter().any(|f| f.participants.contains(&new) || f.kind.input_bodies().contains(&new)) {
            return None;
        }
        let mut expected = previous.clone();
        let bodies = std::collections::BTreeMap::from([(old.clone(), new.clone())]);
        for (f, g) in expected.features.iter_mut().zip(&self.features) {
            f.body_names.clone_from(&g.body_names);
            // The recorded request is naming provenance, just like the evaluated pin.
            f.requested_body_names.clone_from(&g.requested_body_names);
            f.requested_kept_names.clone_from(&g.requested_kept_names);
            // Updating references to the renamed body changes no feature input other than its
            // name (#6287). Keep the full comparison below: geometry, expressions, sketch links
            // and face anchors must still agree before the model may reuse its geometry.
            f.kind.remap_bodies(&bodies);
            for body in f.participants.iter_mut().filter(|body| **body == old) {
                body.clone_from(&new);
            }
        }
        expected.rename_body_keys(&old, &new);
        expected.rename_measured_bodies(&[(maker, old.clone(), new.clone())]);
        // The first edit after an undo raises the id counter past every id given out: not a change to a body.
        expected.next_id = self.next_id;
        // The canvases the rename pointed at the new name ([`Document::rename_canvas_body`]).
        for (c, now) in expected.canvases.iter_mut().zip(&self.canvases) {
            if c.plane != now.plane && crate::clipboard::renamed_face_plane(&c.plane, &old, &new).as_ref() == Some(&now.plane) {
                c.plane.clone_from(&now.plane);
            }
        }
        (expected == *self).then_some((old, new))
    }

    /// The feature whose name alone turns `previous` into this design, when that is all that
    /// changed.
    pub fn feature_rename_from(&self, previous: &Document) -> Option<u64> {
        if self.features.len() != previous.features.len() {
            return None;
        }
        let mut renamed = previous.features.iter().zip(&self.features).filter(|(a, b)| a.id == b.id && a.name != b.name);
        let (_, b) = renamed.next()?;
        if renamed.next().is_some() {
            return None;
        }
        let mut expected = previous.clone();
        expected.feature_mut(b.id)?.name.clone_from(&b.name);
        (expected == *self).then_some(b.id)
    }

    /// The parameter renamed from `previous` to this design, as `(old, new)`, when that rename
    /// ([`Document::rename_param`], with every reference it follows) is all that changed (#611).
    pub fn param_rename_from(&self, previous: &Document) -> Option<(String, String)> {
        if self.features.len() != previous.features.len()
            || self.params.len() != previous.params.len()
            || self.text_params.len() != previous.text_params.len()
        {
            return None;
        }
        // Everything names are read from is the same, as at each step of a drag.
        if self.features.shared_with(&previous.features) && self.params == previous.params && self.text_params == previous.text_params {
            return None;
        }
        // Borrowed names: every command that changes the design asks, and most rename nothing.
        fn names(d: &Document) -> std::collections::BTreeSet<&str> {
            let stored = d.params.iter().map(|p| p.name.as_str()).chain(d.text_params.iter().map(|p| p.name.as_str()));
            let feature_inputs = d.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str));
            let driven = d.features.iter().flat_map(|f| match &f.kind {
                FeatureKind::Sketch { sketch, .. } => sketch.driven_dimension_params().into_iter().map(String::as_str).collect::<Vec<_>>(),
                _ => Vec::new(),
            });
            stored.chain(feature_inputs).chain(driven).collect()
        }
        let (before, after) = (names(previous), names(self));
        let mut gone = before.difference(&after);
        let mut came = after.difference(&before);
        let (old, new) = (*gone.next()?, *came.next()?);
        if gone.next().is_some() || came.next().is_some() {
            return None;
        }
        let mut expected = previous.clone();
        expected.rename_param(old, new).ok()?;
        (expected == *self).then(|| (old.to_string(), new.to_string()))
    }

    /// Whether this design and `other` are the same in every field but those of the `apart` parts:
    /// the whole-Document proof the `differs_only_in_*` checks make, with no copy of either design
    /// (#30731: a copy of a large design cost a drawing edit about 5 ms). Every field is named, with
    /// no `..`, so a field added to [`Document`] stops this building until it is compared here too.
    /// Small fields that edits often change come first and the big lists last, so two designs that
    /// differ are told apart early.
    pub fn same_apart_from(&self, other: &Document, apart: &[DesignPart]) -> bool {
        if std::ptr::eq(self, other) {
            return true;
        }
        let Document {
            load_warnings,
            faces_renumbered: _,
            pieces_named_before: _,
            rounds_named_before: _,
            unstitch_names_unsettled: _,
            renamed_faces: _,
            pieces_never_asked: _,
            tangents_estimated: _,
            unsure_picks: _,
            threads_as_symbols,
            // Set with the joins' `touching`, which `features` compares.
            joins_saved_as_one: _,
            // which parts the built beads touch: read from the beads, never an edit
            weld_touches: _,
            // the user's choice, which an undo takes back
            beads_rebuilt,
            // read from the evaluation, never an edit
            copied_bodies: _,
            body_origins: _,
            body_name_log: _,
            param_name_log: _,
            remade_log: _,
            newer_file,
            container_generator,
            render,
            format,
            format_pending,
            name,
            units,
            certify_geometry,
            kernel,
            kept_on_solidcore,
            runs_on,
            metadata,
            params,
            user_parameter_groups,
            text_params,
            features,
            marker,
            next_id,
            reserved_body_names,
            first_box_picks,
            deleted_feature_names,
            components,
            next_component_color_index,
            occurrences,
            assembly,
            cable_routes,
            sheet,
            plastic,
            parts,
            weld_parts,
            gears,
            links,
            linked_bodies_left_out,
            configs,
            favorites,
            canvases,
            point_clouds,
            param_comments,
            materials,
            file_materials,
            kept_faces,
            kept_pieces,
            print_faces,
            plugin_screens,
            collision_shapes,
            body_visual_styles,
            edgeless_bodies,
            triangle_edge_bodies,
            massless_bodies,
            body_masses,
            user_materials,
            material_contacts,
            appearances,
            identification,
            body_components,
            body_offsets,
            browser_groups,
            timeline_groups,
            browser_order,
            named_views,
            named_selections,
            home_view,
            saved_sections,
            measurements,
            plane_extents,
            view_frame,
            notes,
            annotations,
            welds,
            weld_standard,
            weld_bodies,
            weld_execution_class,
            weld_procedures,
            weld_symbol_look,
            bend_notes,
            design_notes,
            visibility,
            hidden_sketch_copies,
            placed_after,
            placement_orders,
            weld_sequence,
            drawings,
            plugin_data,
            plugin_data_omissions,
            markup_images,
        } = self;
        let leave = |part: DesignPart| apart.contains(&part);
        // A model edit keeps every drawing's and the render settings' `Arc`: the same pointer is the
        // same value, without comparing what it holds.
        let same_drawings =
            || drawings.len() == other.drawings.len() && drawings.iter().zip(&other.drawings).all(|(a, b)| std::sync::Arc::ptr_eq(a, b) || a == b);
        (leave(DesignPart::Drawings) || same_drawings())
            && (leave(DesignPart::Render) || std::sync::Arc::ptr_eq(render, &other.render) || *render == other.render)
            && (leave(DesignPart::Appearances) || (*appearances == other.appearances && *identification == other.identification))
            && (leave(DesignPart::Browser) || (*browser_groups == other.browser_groups && *browser_order == other.browser_order))
            && (leave(DesignPart::Browser) || leave(DesignPart::Callouts) || *next_id == other.next_id)
            && *visibility == other.visibility
            && *hidden_sketch_copies == other.hidden_sketch_copies
            && *placed_after == other.placed_after
            && *placement_orders == other.placement_orders
            && *view_frame == other.view_frame
            && *home_view == other.home_view
            && *named_views == other.named_views
            && *named_selections == other.named_selections
            && *saved_sections == other.saved_sections
            && *measurements == other.measurements
            && *plane_extents == other.plane_extents
            && (leave(DesignPart::Callouts) || (*notes == other.notes && *annotations == other.annotations))
            && *welds == other.welds
            && *beads_rebuilt == other.beads_rebuilt
            && *weld_standard == other.weld_standard
            && *weld_bodies == other.weld_bodies
            && *weld_execution_class == other.weld_execution_class
            && *weld_procedures == other.weld_procedures
            && *weld_symbol_look == other.weld_symbol_look
            && *weld_sequence == other.weld_sequence
            && *bend_notes == other.bend_notes
            && *design_notes == other.design_notes
            && *timeline_groups == other.timeline_groups
            && *marker == other.marker
            && *metadata == other.metadata
            && *name == other.name
            && *units == other.units
            && *load_warnings == other.load_warnings
            && *newer_file == other.newer_file
            && *container_generator == other.container_generator
            && *format == other.format
            && *format_pending == other.format_pending
            && *certify_geometry == other.certify_geometry
            && *threads_as_symbols == other.threads_as_symbols
            && *kernel == other.kernel
            && *kept_on_solidcore == other.kept_on_solidcore
            && *runs_on == other.runs_on
            && *reserved_body_names == other.reserved_body_names
            && *first_box_picks == other.first_box_picks
            && *deleted_feature_names == other.deleted_feature_names
            && *next_component_color_index == other.next_component_color_index
            && *sheet == other.sheet
            && *plastic == other.plastic
            && *parts == other.parts
            && *weld_parts == other.weld_parts
            && *gears == other.gears
            && *links == other.links
            && *linked_bodies_left_out == other.linked_bodies_left_out
            && *configs == other.configs
            && *favorites == other.favorites
            && *canvases == other.canvases
            && *point_clouds == other.point_clouds
            && *param_comments == other.param_comments
            && *materials == other.materials
            && *file_materials == other.file_materials
            && *kept_faces == other.kept_faces
            && *kept_pieces == other.kept_pieces
            && *print_faces == other.print_faces
            && *plugin_screens == other.plugin_screens
            && *collision_shapes == other.collision_shapes
            && *body_visual_styles == other.body_visual_styles
            && *edgeless_bodies == other.edgeless_bodies
            && *triangle_edge_bodies == other.triangle_edge_bodies
            && *massless_bodies == other.massless_bodies
            && *body_masses == other.body_masses
            && *user_materials == other.user_materials
            && *material_contacts == other.material_contacts
            && *body_components == other.body_components
            && *body_offsets == other.body_offsets
            && *cable_routes == other.cable_routes
            && *plugin_data == other.plugin_data
            && *plugin_data_omissions == other.plugin_data_omissions
            && *markup_images == other.markup_images
            && *params == other.params
            && *user_parameter_groups == other.user_parameter_groups
            && *text_params == other.text_params
            && *assembly == other.assembly
            && *occurrences == other.occurrences
            && *components == other.components
            && *features == other.features
    }

    /// A complete structural proof: no non-render field is allowed to differ. Keeping this
    /// comparison based on the whole Document also includes fields added in future versions.
    /// The comparison is only needed when render intent actually differs.
    pub fn differs_only_in_render(&self, previous: &Document) -> bool {
        if std::sync::Arc::ptr_eq(&self.render, &previous.render) || self.render == previous.render || self.render.validate().is_err() {
            return false;
        }
        self.same_apart_from(previous, &[DesignPart::Render])
    }

    /// Only part properties changed (the fields `with_part_properties_of` names), and perhaps
    /// drawings with them, as placing a parts list saves its numbers: nothing to evaluate. The
    /// same whole-Document proof as [`Document::differs_only_in_render`].
    pub fn differs_only_in_part_properties(&self, previous: &Document) -> bool {
        previous.with_part_properties_of(self).is_some_and(|normalized| normalized == *self)
    }

    /// This design with `other`'s part properties, or `None` when they are this design's
    /// already (then nothing is copied). The part properties are the fields that change no
    /// geometry: the design's metadata, each component's metadata, free properties and name split,
    /// each placement's bill of materials type and the saved item numbers. A field that joins them is
    /// compared and copied here, and nowhere else.
    fn with_part_properties_of(&self, other: &Document) -> Option<Document> {
        let same = self.metadata == other.metadata
            && self
                .components
                .iter()
                .zip(&other.components)
                .all(|(c, o)| c.metadata == o.metadata && c.properties == o.properties && c.name_split == o.name_split)
            && self.occurrences.iter().zip(&other.occurrences).all(|(c, o)| c.bom_type == o.bom_type)
            && self.assembly.item_numbers == other.assembly.item_numbers;
        if same {
            return None;
        }
        let mut out = self.clone();
        out.metadata.clone_from(&other.metadata);
        out.assembly.item_numbers.clone_from(&other.assembly.item_numbers);
        out.drawings.clone_from(&other.drawings);
        // Paired by position: if the components or placements themselves differ, so do the designs.
        for (c, o) in out.components.iter_mut().zip(&other.components) {
            c.metadata.clone_from(&o.metadata);
            c.properties.clone_from(&o.properties);
            c.name_split.clone_from(&o.name_split);
        }
        for (c, o) in out.occurrences.iter_mut().zip(&other.occurrences) {
            c.bom_type = o.bom_type;
        }
        Some(out)
    }

    /// Only appearances (body, face and component looks) changed: evaluation never reads them, so
    /// the model and its placed world stay valid. The same whole-Document proof as
    /// [`Document::differs_only_in_render`].
    pub fn differs_only_in_appearance(&self, previous: &Document) -> bool {
        if self.appearances == previous.appearances && self.identification == previous.identification {
            return false;
        }
        self.same_apart_from(previous, &[DesignPart::Appearances])
    }

    /// Only what is written on the model changed (a note, an annotation plane, a frame or a datum
    /// added, edited, hidden or removed): evaluation never reads it, so the model and its placed
    /// world stay valid. The sketches of the annotation planes are not among it: a plane whose
    /// sketch changed, or one added or removed with a sketch, answers no. The same whole-Document
    /// proof as [`Document::differs_only_in_render`].
    pub fn differs_only_in_callouts(&self, previous: &Document) -> bool {
        if self.notes == previous.notes && self.annotations == previous.annotations {
            return false;
        }
        let same_sketch = |a: &Document, b: &Document| {
            a.annotations.planes.iter().all(|p| match b.annotations.plane(p.id) {
                Some(other) => p.sketch == other.sketch,
                None => p.sketch == solidcraft_sketch::Sketch::new(),
            })
        };
        same_sketch(self, previous) && same_sketch(previous, self) && self.same_apart_from(previous, &[DesignPart::Callouts])
    }

    /// Only sketches' own colours (#18115) changed: evaluation leaves them out of the sketch's
    /// fingerprint and display reads them from the design, so the model stays valid. The same
    /// whole-Document proof as [`Document::differs_only_in_render`].
    pub fn differs_only_in_sketch_colors(&self, previous: &Document) -> bool {
        fn colors(doc: &Document) -> Vec<Option<[u8; 3]>> {
            doc.features.iter().map(|f| if let FeatureKind::Sketch { sketch, .. } = &f.kind { sketch.view.color } else { None }).collect()
        }
        let now = colors(self);
        if self.features.len() != previous.features.len() || now == colors(previous) {
            return false;
        }
        let mut normalized = previous.clone();
        for (f, color) in normalized.features.iter_mut().zip(now) {
            if let FeatureKind::Sketch { sketch, .. } = &mut f.kind {
                sketch.view.color = color;
            }
        }
        *self == normalized
    }

    /// Only drawings changed: nothing to evaluate, as a drawing reads the model and never changes
    /// it. The same whole-Document proof as [`Document::differs_only_in_render`]; a model edit
    /// shares every drawing's `Arc`, so it costs nothing here.
    pub fn differs_only_in_drawings(&self, previous: &Document) -> bool {
        let shared =
            self.drawings.len() == previous.drawings.len() && self.drawings.iter().zip(&previous.drawings).all(|(a, b)| std::sync::Arc::ptr_eq(a, b));
        if shared || self.drawings == previous.drawings {
            return false;
        }
        self.same_apart_from(previous, &[DesignPart::Drawings])
    }

    /// The design's drawing `id`.
    pub fn drawing(&self, id: u64) -> Option<&std::sync::Arc<crate::drawing::Drawing>> {
        self.drawings.iter().find(|d| d.id == id)
    }

    /// Put `drawing` in, in place of the one with its id if there is one, in the drawings' order.
    pub fn put_drawing(&mut self, drawing: std::sync::Arc<crate::drawing::Drawing>) {
        self.drawings.retain(|d| d.id != drawing.id);
        self.drawings.push(drawing);
        crate::drawing::sort(&mut self.drawings);
    }

    /// The colour a body is shown and exported in (sRGB as 0–1 fractions): its appearance,
    /// else its component's, else its material's look, else the colour it has from its file
    /// (#25169: `model_body_look` leaves out a material from the same file as that colour, so the
    /// file colour shows over it).
    /// (Faces may have their own: `face_looks`.)
    pub fn body_color(&self, b: &crate::ModelBody) -> Option<[f32; 3]> {
        self.model_body_look(b).map(|l| l.rgb()).or_else(|| b.body.color()).or_else(|| b.imported.as_ref().and_then(|i| i.color))
    }

    /// The model with each body carrying the colour, opacity and face colours it is shown with,
    /// and its physical material when that is not the default (for export).
    pub fn painted(&self, state: &crate::ModelState) -> crate::ModelState {
        self.painted_with_faces(state, true)
    }

    /// Linked designs carry authored face overrides as editable properties. Their STEP
    /// geometry keeps imported paint, without baking a second copy of those overrides.
    pub fn painted_for_link(&self, state: &crate::ModelState) -> crate::ModelState {
        self.painted_with_faces(state, false)
    }

    fn painted_with_faces(&self, state: &crate::ModelState, authored_faces: bool) -> crate::ModelState {
        let mut st = state.clone();
        let owners = self.model_body_components(state);
        let face_overrides = authored_faces.then(|| self.face_overrides_by_body());
        let creators = BodyCreators::indexed(self);
        for (i, owner) in owners.into_iter().enumerate() {
            let Some(b) = state.bodies.get(i) else { break };
            let look = self.model_body_look_in(b, owner, &creators);
            let c = look.as_ref().map(|l| l.rgb()).or_else(|| b.body.color()).or_else(|| b.imported.as_ref().and_then(|i| i.color));
            let face_colors = match &face_overrides {
                Some(by_body) => {
                    let overrides = by_body.get(b.definition_name()).map_or(&[][..], Vec::as_slice);
                    self.face_colors_with_overrides(b, overrides)
                }
                None => self.imported_face_colors(b),
            };
            let faces: Vec<solidcraft_kernel::FacePaint> = face_colors
                .into_iter()
                .map(|(face, l)| solidcraft_kernel::FacePaint { face, color: l.rgb(), opacity: l.opacity as f32, name: l.file_name() })
                .collect();
            let opacity = Self::body_opacity_with_look(b, look.as_ref()) as f32;
            // The look's name goes with its colour (a STEP `COLOUR_RGB` name), so it comes back on import.
            let name = c.and_then(|_| Self::display_look_with_look(b, look)).and_then(|l| l.file_name());
            // The browser folder it sits in goes as its layer (a STEP layer), so it comes back as a folder.
            let layer = self.model_body_folder(b);
            let paint = solidcraft_kernel::Paint { opacity, faces, name, layer };
            let mut painted = (c != b.body.color() || b.body.paint() != Some(&paint)).then(|| b.body.clone().with_color(c).with_paint(Some(paint)));
            // Its physical material, unless it is the default, goes as a STEP material property, so
            // it comes back on import and another program can weigh the part (#25169). A body with
            // an assignment (or a copy's inherited one) under its own name has that; a placed copy
            // of a component's body, named for its placement, has its definition body's, as the
            // look above does.
            let key = if self.resolved_body_material_with(&b.name, &creators).is_some() { b.name.as_str() } else { b.definition_name() };
            let material = self.body_material_with(key, &creators);
            let material = (material != DEFAULT_MATERIAL)
                .then(|| self.material_density(&material).map(|density| solidcraft_kernel::PhysicalMaterial { name: material, density }))
                .flatten();
            if b.body.material() != material.as_ref() {
                painted = Some(painted.unwrap_or_else(|| b.body.clone()).with_material(material));
            }
            if let Some(body) = painted
                && let Some(b) = st.bodies.get_mut(i)
            {
                b.body = body;
            }
        }
        st
    }

    /// The active timeline [`BodyCreators`] reads: the features before the marker.
    fn lineage_features(&self) -> &[Feature] {
        let limit = self.marker.unwrap_or(self.features.len()).min(self.features.len());
        &self.features[..limit]
    }

    /// The seed body `body` was copied from by the active feature that created it
    /// (`Pattern`, `Mirror`, or `Move` with `copy: true`), when that lineage is unambiguous
    /// from pinned `body_names`. Multi-seed joined patterns and combined mirrors emit unmerged
    /// lumps without a single per-slot seed.
    pub fn copy_seed_body(&self, body: &str) -> Option<&str> {
        match BodyCreators::search(self).copy_material_sources(body) {
            CopyMaterialSources::Single(seed) => Some(seed),
            CopyMaterialSources::None | CopyMaterialSources::Unanimous(_) => None,
        }
    }

    /// Whether `body` was created by an active copy feature that inherits physical material
    /// from its seed body (or unanimously from its seeds in a multi-seed joined pattern).
    pub fn has_copy_material_lineage(&self, body: &str) -> bool {
        !matches!(BodyCreators::search(self).copy_material_sources(body), CopyMaterialSources::None)
    }

    /// Whether `body` has active copy-material lineage whose direct seed source(s) are all
    /// present in `covered`. Used when assigning one material to a set of bodies together
    /// (such as a component or multi-selection) so copies assigned alongside their seed keep
    /// inheriting instead of freezing as explicit per-copy overrides.
    pub fn copy_material_sources_covered_by(&self, body: &str, covered: &std::collections::HashSet<&str>) -> bool {
        match BodyCreators::search(self).copy_material_sources(body) {
            CopyMaterialSources::None => false,
            CopyMaterialSources::Single(seed) => covered.contains(seed),
            CopyMaterialSources::Unanimous(seeds) => !seeds.is_empty() && seeds.iter().all(|s| covered.contains(s.0.as_str())),
        }
    }

    /// Propagate body-appearance changes in `changed` (`(body_name, previous_look)`) across
    /// copy features (`Pattern`, `Mirror`, `Move` copy), including nested chains.
    ///
    /// A copy that isn't in the model now, because its feature is suppressed (in this configuration,
    /// say) or rolled back, follows all the same: its appearance stays saved under its name, and it
    /// would come back with the look its seed had before.
    ///
    /// A copy follows its seed's new appearance (or clear) only when its own appearance still
    /// matched the seed's previous appearance; explicit per-copy overrides and explicit clears
    /// are preserved, along with any downstream copies that inherit from them. Returns the
    /// copy body names whose `appearances.bodies` entry changed.
    pub fn propagate_copy_appearances(&mut self, changed: &[(&str, Option<crate::appearance::Look>)]) -> Vec<String> {
        self.propagate_to_copies(
            changed,
            |doc, body| doc.appearances.bodies.get(body).cloned(),
            |doc, body, look| {
                match look {
                    Some(look) => doc.appearances.bodies.insert(body.to_string(), look),
                    None => doc.appearances.bodies.remove(body),
                };
            },
            |looks| {
                let first = looks.first()?.as_ref()?;
                looks.iter().all(|look| look.as_ref() == Some(first)).then(|| first.clone())
            },
        )
    }

    /// What `body.mass` says of `body`: left out of the mass, or given one.
    pub fn mass_choice(&self, body: &str) -> MassChoice {
        MassChoice { left_out: !self.adds_mass(body), given: self.body_masses.get(body).copied() }
    }

    /// Set what [`Self::mass_choice`] reads.
    pub fn set_mass_choice(&mut self, body: &str, choice: MassChoice) {
        if choice.left_out {
            self.massless_bodies.insert(body.to_string());
        } else {
            self.massless_bodies.remove(body);
        }
        match choice.given {
            Some(kg) => self.body_masses.insert(body.to_string(), kg),
            None => self.body_masses.remove(body),
        };
    }

    /// [`Self::propagate_copy_appearances`] for the mass (`(body_name, previous_choice)`): a copy
    /// that still has what its seed had before follows it, one set otherwise stays. A body joined
    /// from several seeds takes no seed's mass.
    pub fn propagate_copy_masses(&mut self, changed: &[(&str, MassChoice)]) -> Vec<String> {
        self.propagate_to_copies(changed, Self::mass_choice, Self::set_mass_choice, |_| MassChoice::default())
    }

    /// [`Self::propagate_copy_masses`] for the collision shape (`(body_name, previous_shape)`).
    pub fn propagate_copy_collision_shapes(&mut self, changed: &[(&str, CollisionShape)]) -> Vec<String> {
        self.propagate_to_copies(changed, Self::collision_shape, Self::set_collision_shape, |_| CollisionShape::Auto)
    }

    /// Set what [`Self::collision_shape`] reads.
    pub fn set_collision_shape(&mut self, body: &str, shape: CollisionShape) {
        if shape == CollisionShape::Auto {
            self.collision_shapes.remove(body);
        } else {
            self.collision_shapes.insert(body.to_string(), shape);
        }
    }

    /// Passes a changed property of the bodies `changed` (with its previous value) on to their
    /// copies, and the copies of those. `get` and `set` read and write a body's own value;
    /// `joined` gives the value a body joined from several seeds takes from theirs.
    fn propagate_to_copies<T: Clone + PartialEq>(
        &mut self,
        changed: &[(&str, T)],
        get: impl Fn(&Self, &str) -> T,
        set: impl Fn(&mut Self, &str, T),
        joined: impl Fn(&[T]) -> T,
    ) -> Vec<String> {
        enum OwnedCopySources {
            Single(String),
            Unanimous(Vec<String>),
        }

        if changed.is_empty() {
            return Vec::new();
        }
        let mut explicit: std::collections::HashSet<String> = std::collections::HashSet::with_capacity(changed.len());
        let mut initial: std::collections::HashMap<String, T> = std::collections::HashMap::new();
        for (name, old) in changed {
            explicit.insert((*name).to_string());
            initial.entry((*name).to_string()).or_insert_with(|| old.clone());
        }
        initial.retain(|name, old| get(self, name) != *old);
        if initial.is_empty() {
            return Vec::new();
        }
        let makes_copies = |f: &Feature| match &f.kind {
            FeatureKind::Pattern { bodies, components, occurrences, .. } if !bodies.is_empty() => components.is_empty() && occurrences.is_empty(),
            FeatureKind::Mirror { bodies, .. } if !bodies.is_empty() => true,
            FeatureKind::Move { bodies, body_features, copy: true, .. } => !bodies.is_empty() || !body_features.is_empty(),
            _ => f.repeats_features(),
        };
        if !self.features.iter().any(makes_copies) {
            return Vec::new();
        }

        let links: Vec<(String, OwnedCopySources)> = {
            let creators = BodyCreators::with_inactive(self);
            // The names more than one feature holds. While all of those are off, nothing tells whose
            // copy the saved value is, so it stays as it is.
            let mut holders: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
            let mut shared: std::collections::HashSet<&str> = std::collections::HashSet::new();
            for f in &self.features {
                for name in &f.body_names {
                    if *holders.entry(name.as_str()).or_insert(f.id) != f.id {
                        shared.insert(name.as_str());
                    }
                }
            }
            let marker = self.lineage_features().len();
            let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
            let mut links = Vec::new();
            for (at, f) in self.features.iter().enumerate().filter(|(_, f)| makes_copies(f)) {
                let off = f.suppressed || at >= marker;
                for name in &f.body_names {
                    // Two features can hold one name while one of them is off: the name is the one's
                    // that `creators` finds.
                    if name.is_empty() || !creators.find(name.as_str()).is_some_and(|(owner, _)| owner.id == f.id) || !seen.insert(name.as_str()) {
                        continue;
                    }
                    if off && shared.contains(name.as_str()) {
                        continue;
                    }
                    match creators.copy_material_sources(name.as_str()) {
                        CopyMaterialSources::None => {}
                        CopyMaterialSources::Single(seed) => {
                            links.push((name.clone(), OwnedCopySources::Single(seed.to_string())));
                        }
                        CopyMaterialSources::Unanimous(seeds) => {
                            links.push((name.clone(), OwnedCopySources::Unanimous(seeds.iter().map(|s| s.0.clone()).collect())));
                        }
                    }
                }
            }
            links
        };
        if links.is_empty() {
            return Vec::new();
        }

        let max_passes = links.len().clamp(1, 64);
        let mut updated = Vec::new();
        let mut updated_set: std::collections::HashSet<String> = std::collections::HashSet::new();
        for _ in 0..max_passes {
            let mut pass_changed = false;
            for (copy, sources) in &links {
                if explicit.contains(copy.as_str()) {
                    continue;
                }
                let (expected_old, desired_new) = match sources {
                    OwnedCopySources::Single(seed) => {
                        let Some(seed_before) = initial.get(seed.as_str()) else {
                            continue;
                        };
                        let seed_current = get(self, seed);
                        if *seed_before == seed_current {
                            continue;
                        }
                        (seed_before.clone(), seed_current)
                    }
                    OwnedCopySources::Unanimous(seeds) => {
                        if !seeds.iter().any(|s| initial.contains_key(s.as_str())) {
                            continue;
                        }
                        let before: Vec<T> = seeds.iter().map(|s| initial.get(s.as_str()).cloned().unwrap_or_else(|| get(self, s))).collect();
                        let now: Vec<T> = seeds.iter().map(|s| get(self, s)).collect();
                        let (old_u, new_u) = (joined(&before), joined(&now));
                        if old_u == new_u {
                            continue;
                        }
                        (old_u, new_u)
                    }
                };
                let copy_before = initial.get(copy.as_str()).cloned().unwrap_or_else(|| get(self, copy));
                if copy_before != expected_old || get(self, copy) == desired_new {
                    continue;
                }
                initial.entry(copy.clone()).or_insert(copy_before);
                set(self, copy, desired_new);
                if updated_set.insert(copy.clone()) {
                    updated.push(copy.clone());
                }
                pass_changed = true;
            }
            if !pass_changed {
                break;
            }
        }
        updated
    }

    /// The material explicitly assigned to `body` in [`Self::materials`], or inherited
    /// from its copy-seed lineage (`Pattern`, `Mirror`, `Move` copy) when `body` has no
    /// explicit assignment of its own. After those, the material of the Frame Member or Endplate
    /// Connector it comes from ([`Feature::material`]).
    ///
    /// An explicit entry in [`Self::materials`] for `body` (including [`DEFAULT_MATERIAL`])
    /// always takes precedence over any seed body's material.
    pub fn resolved_body_material(&self, body: &str) -> Option<&str> {
        self.resolved_body_material_with(body, &BodyCreators::search(self))
    }

    /// [`Document::resolved_body_material`], with the features that created `body` and its
    /// seeds found through `creators`: [`BodyCreators::indexed`] when resolving many bodies.
    pub(crate) fn resolved_body_material_with<'a>(&'a self, body: &str, creators: &BodyCreators<'a>) -> Option<&'a str> {
        self.resolved_material_entry(body, creators).map(|(_, material)| material)
    }

    /// [`Self::resolved_body_material_with`] with where it comes from: `body`'s own entry in
    /// [`Self::materials`], that of the copy seed it inherits from (the first, of unanimous seeds),
    /// or the step the body or its seed comes from.
    pub(crate) fn resolved_material_entry<'a>(&'a self, body: &str, creators: &BodyCreators<'a>) -> Option<(MaterialSource<'a>, &'a str)> {
        if let Some(m) = self.materials.get(body) {
            return Some((MaterialSource::Own, m.as_str()));
        }
        let mut visited: Vec<&str> = Vec::new();
        let mut budget = self.features.len().saturating_mul(8).max(64);
        self.resolved_inherited_material(body, body, creators, &mut visited, &mut budget)
    }

    /// Whether body `body`'s material is still the one the file it was imported from gave it
    /// ([`Self::file_materials`]), its own or, for a copy, its seed's: then a colour the body has
    /// from that file shows over the material's look (#25169). A material assigned since the
    /// import is not, and a body with no material from a file has none.
    pub fn material_from_file(&self, body: &str) -> bool {
        self.material_from_file_with(body, &BodyCreators::search(self))
    }

    /// [`Self::material_from_file`], with the features that created `body` and its seeds found
    /// through `creators` (see [`Self::resolved_body_material_with`]).
    pub(crate) fn material_from_file_with<'a>(&'a self, body: &str, creators: &BodyCreators<'a>) -> bool {
        self.resolved_material_entry(body, creators).is_some_and(|(source, material)| {
            let key = match source {
                MaterialSource::Own => body,
                MaterialSource::Copy(seed) => seed,
                MaterialSource::Step(_) | MaterialSource::Member { .. } => return false,
            };
            self.file_materials.get(key).is_some_and(|from_file| from_file.eq_ignore_ascii_case(material))
        })
    }

    /// The material of `current`, which has no entry of its own: its copy seed's, else that of the
    /// step it comes from.
    fn resolved_inherited_material<'a>(
        &'a self,
        current: &str,
        root: &str,
        creators: &BodyCreators<'a>,
        visited: &mut Vec<&'a str>,
        budget: &mut usize,
    ) -> Option<(MaterialSource<'a>, &'a str)> {
        if *budget == 0 || visited.len() >= self.features.len() {
            return None;
        }
        *budget -= 1;
        match self.resolved_copied_material(current, root, creators, visited, budget) {
            Ok(Some(copied)) => Some(copied),
            Ok(None) => {
                self.step_material(current, creators, |member| self.resolve_seed_material(member, root, creators, visited, budget).map(|(_, m)| m))
            }
            Err(SeedsDisagree) => None,
        }
    }

    /// The Frame Member or Endplate Connector that made `body`, or what it is a copy of, as the
    /// timeline tells: a body a later step joined into another has no origin noted any more.
    fn step_that_made(&self, body: &str, creators: &BodyCreators<'_>) -> Option<u64> {
        let mut at = body;
        for _ in 0..self.features.len() {
            if let Some(origin) = self.body_origins.get(at) {
                return Some(origin.step);
            }
            let Some((f, _)) = creators.find(at) else {
                // A Frame Member has its members' names in its own settings.
                let names_it = |f: &&Feature| match &f.kind {
                    FeatureKind::FrameMember { body_name, names, .. } => body_name.as_deref() == Some(at) || names.values().any(|n| n == at),
                    _ => false,
                };
                return self.lineage_features().iter().rev().find(names_it).map(|f| f.id);
            };
            if crate::body_origin::gives_origins(&f.kind) {
                return Some(f.id);
            }
            let CopyMaterialSources::Single(seed) = creators.copy_material_sources(at) else { return None };
            at = seed;
        }
        None
    }

    /// The material of `current`'s copy seeds, `None` where they give none. A joined piece that
    /// comes from one step is made of that step's seeds, so only those count.
    fn resolved_copied_material<'a>(
        &'a self,
        current: &str,
        root: &str,
        creators: &BodyCreators<'a>,
        visited: &mut Vec<&'a str>,
        budget: &mut usize,
    ) -> std::result::Result<Option<(MaterialSource<'a>, &'a str)>, SeedsDisagree> {
        match creators.copy_material_sources(current) {
            CopyMaterialSources::None => Ok(None),
            CopyMaterialSources::Single(seed) => Ok(self.resolve_seed_material(seed, root, creators, visited, budget)),
            CopyMaterialSources::Unanimous(seeds) => {
                let origin = self.body_origins.get(current);
                let of_another = |seed: &str| match (origin, self.body_origins.get(seed)) {
                    (None, _) => false,
                    (Some(origin), Some(seed)) => seed != origin,
                    (Some(origin), None) => self.step_that_made(seed, creators).is_some_and(|step| step != origin.step),
                };
                let mut unanimous: Option<(MaterialSource<'a>, &'a str)> = None;
                for seed in seeds.iter().filter(|seed| !of_another(&seed.0)) {
                    let Some(mat) = self.resolve_seed_material(seed.0.as_str(), root, creators, visited, budget) else { return Ok(None) };
                    match unanimous {
                        None => unanimous = Some(mat),
                        Some(first) if !mat.1.eq_ignore_ascii_case(first.1) => return Err(SeedsDisagree),
                        Some(_) => {}
                    }
                }
                Ok(unanimous)
            }
        }
    }

    fn resolve_seed_material<'a>(
        &'a self,
        seed: &'a str,
        root: &str,
        creators: &BodyCreators<'a>,
        visited: &mut Vec<&'a str>,
        budget: &mut usize,
    ) -> Option<(MaterialSource<'a>, &'a str)> {
        if seed == root || visited.contains(&seed) {
            return None;
        }
        if let Some(m) = self.materials.get(seed) {
            return Some((MaterialSource::Copy(seed), m.as_str()));
        }
        visited.push(seed);
        let result = self.resolved_inherited_material(seed, root, creators, visited, budget);
        visited.pop();
        result
    }

    /// The material a body's mass is computed with, as the library or this design spells it:
    /// its assigned material (or inherited copy-seed material) when that is known and has a
    /// usable density, else [`DEFAULT_MATERIAL`]. The assignment as stored (`materials`) is
    /// left as it is.
    pub fn body_material(&self, body: &str) -> String {
        self.body_material_with(body, &BodyCreators::search(self))
    }

    /// [`Self::body_material`], with the features that created `body` and its seeds found through
    /// `creators` (see [`Self::resolved_body_material_with`]).
    pub(crate) fn body_material_with<'a>(&'a self, body: &str, creators: &BodyCreators<'a>) -> String {
        self.resolved_body_material_with(body, creators)
            .and_then(|m| self.material_name(m))
            .filter(|m| self.material_density(m).is_some())
            .unwrap_or_else(|| DEFAULT_MATERIAL.into())
    }

    /// Whether body `body`'s material is wood (#21885): the built-in "Oak", the library's only
    /// wood, or a material of this design whose physical card's family is wood.
    pub fn is_wood(&self, body: &str) -> bool {
        let m = self.body_material(body);
        if MATERIALS.iter().any(|(n, ..)| *n == m) {
            return m == "Oak";
        }
        self.user_material(&m).and_then(|u| u.physical_card.as_ref()).is_some_and(|c| c.card().family == crate::physical_material::Family::Wood)
    }

    /// Whether a body adds its mass, centre of mass and inertia wherever mass is worked out:
    /// false for one left out with `body.mass` ([`Self::massless_bodies`]).
    pub fn adds_mass(&self, body: &str) -> bool {
        !self.massless_bodies.contains(body)
    }

    /// The largest mass a body can be given (kg).
    pub const MAX_BODY_MASS: f64 = 1e9;

    /// The mass `body` is given with `body.mass` (kg), when it has a usable one
    /// ([`Self::body_masses`]); `None` when it weighs what its material says.
    pub fn body_mass(&self, body: &str) -> Option<f64> {
        self.body_masses.get(body).copied().filter(|m| m.is_finite() && *m > 0.0 && *m <= Self::MAX_BODY_MASS)
    }

    /// The contact properties of the material `body` is made of, with that material's name, when
    /// it has usable ones (`material.contact`).
    pub fn body_contact(&self, body: &str) -> Option<(String, ContactProperties)> {
        let material = self.body_material(body);
        self.material_contact(&material).map(|contact| (material, contact))
    }

    /// The contact properties of `material`, built-in or this design's (case-insensitive), when
    /// it has usable ones.
    pub fn material_contact(&self, material: &str) -> Option<ContactProperties> {
        let material = material.trim();
        self.material_contacts.iter().find(|(name, _)| name.eq_ignore_ascii_case(material)).map(|(_, c)| *c).filter(ContactProperties::is_sane)
    }

    /// Give `material` these contact properties, or none, in place of any it has.
    pub fn set_material_contact(&mut self, material: &str, contact: Option<ContactProperties>) {
        self.material_contacts.retain(|name, _| !name.eq_ignore_ascii_case(material));
        if let Some(contact) = contact {
            self.material_contacts.insert(material.to_string(), contact);
        }
    }

    /// Give the built-in `material` the contact properties it has in `source`, when this design
    /// has none of its own for it: what a body copied from `source` brings along. Returns
    /// whether it did. A material `source` defines brings its own with its definition.
    pub fn take_built_in_contact(&mut self, source: &Document, material: &str) -> bool {
        self.fill_built_in_contact(material, source.material_contact(material))
    }

    /// [`Self::take_built_in_contact`] with the values already read from the source design.
    pub fn fill_built_in_contact(&mut self, material: &str, contact: Option<ContactProperties>) -> bool {
        if contact.is_none() || material_density(material).is_none() || self.material_contact(material).is_some() {
            return false;
        }
        self.set_material_contact(material, contact);
        true
    }

    pub fn collision_shape(&self, body: &str) -> CollisionShape {
        self.collision_shapes.get(body).copied().unwrap_or_default()
    }

    /// Density of a body's material (g/cm³): its [`Document::body_material`]'s, so the name a
    /// body reads and the mass it has never disagree.
    pub fn density(&self, body: &str) -> f64 {
        self.material_density(&self.body_material(body)).unwrap_or(DEFAULT_DENSITY)
    }

    /// A material defined in this design, by name (case-insensitive).
    pub fn user_material(&self, name: &str) -> Option<&UserMaterial> {
        let name = name.trim();
        self.user_materials.iter().find(|m| m.name.eq_ignore_ascii_case(name))
    }

    /// A physical material's name as the library or this design spells it (case-insensitive
    /// lookup): built-in materials first, then the design's own.
    pub fn material_name(&self, name: &str) -> Option<String> {
        MATERIALS
            .iter()
            .find(|(n, ..)| n.eq_ignore_ascii_case(name.trim()))
            .map(|(n, ..)| n.to_string())
            .or_else(|| self.user_material(name).map(|m| m.name.clone()))
    }

    /// Density of a physical material (g/cm³): built-in or defined in this design. A design
    /// material with an unusable density (a damaged file) has none.
    pub fn material_density(&self, name: &str) -> Option<f64> {
        material_density(name).or_else(|| self.user_material(name).map(|m| m.density).filter(|d| valid_density(*d)))
    }

    /// The look a physical material gives a body without an appearance of its own.
    pub fn material_look(&self, name: &str) -> Option<crate::appearance::Look> {
        crate::appearance::material_look(name).or_else(|| {
            let mut look = self.user_material(name)?.appearance.clone()?;
            // A damaged file's opacity is shown opaque rather than trusted.
            if !(look.opacity.is_finite() && (0.0..=1.0).contains(&look.opacity)) {
                look.opacity = 1.0;
            }
            Some(look)
        })
    }

    /// Every physical material's name: the built-in library, then the design's own.
    pub fn material_names(&self) -> Vec<String> {
        MATERIALS.iter().map(|(n, ..)| n.to_string()).chain(self.user_materials.iter().map(|m| m.name.clone())).collect()
    }

    /// The component a body belongs to: where it was moved, else its feature's.
    pub fn body_component(&self, body: &str, feature: u64) -> u64 {
        self.features
            .iter()
            .take(self.marker.unwrap_or(usize::MAX))
            .rev()
            .find_map(|f| {
                if f.suppressed {
                    return None;
                }
                match &f.kind {
                    FeatureKind::BodyTransfer { bodies, to, .. } if bodies.iter().any(|b| b == body) => Some(*to),
                    _ => None,
                }
            })
            .unwrap_or_else(|| self.legacy_body_component(body, feature))
    }

    pub fn legacy_body_component(&self, body: &str, feature: u64) -> u64 {
        self.legacy_body_component_with(body, feature, |f| self.feature(f).map(|f| f.component))
    }

    /// Ownership in this evaluated timeline state, rather than a later transfer.
    pub fn model_body_component(&self, body: &crate::ModelBody) -> u64 {
        self.model_body_component_with(body, |f| self.feature(f).map(|f| f.component))
    }

    /// [`Document::model_body_component`] of every body of `state`, in its order, with the
    /// timeline looked up once: placing a large assembly asked it of every body for every
    /// placement, each time searching the features.
    pub fn model_body_components(&self, state: &crate::ModelState) -> Vec<u64> {
        let features: std::collections::HashMap<u64, u64> = self.features.iter().rev().map(|f| (f.id, f.component)).collect();
        state
            .bodies
            .iter()
            .map(|b| {
                if b.transferred || b.source_name.is_some() {
                    b.component
                } else {
                    self.body_components.get(&b.name).copied().unwrap_or_else(|| features.get(&b.feature).copied().unwrap_or(0))
                }
            })
            .collect()
    }

    /// The components that own a body in `state` ([`Document::model_body_component`] of each),
    /// in one pass: the timeline is looked up once, not once per body.
    pub fn body_owners(&self, state: &crate::ModelState) -> std::collections::HashSet<u64> {
        let features: std::collections::HashMap<u64, u64> = self.features.iter().rev().map(|f| (f.id, f.component)).collect();
        state.bodies.iter().map(|b| self.model_body_component_with(b, |f| features.get(&f).copied())).collect()
    }

    /// [`Document::model_body_component`]'s rule, written once: a body the evaluation transferred,
    /// or placed from a source, keeps the component it was given; any other is
    /// [`Document::legacy_body_component`]'s. `feature_component` finds a feature's component:
    /// the timeline for one body, a map built once for many ([`Document::body_owners`]).
    pub fn model_body_component_with(&self, body: &crate::ModelBody, feature_component: impl FnOnce(u64) -> Option<u64>) -> u64 {
        if body.transferred || body.source_name.is_some() {
            body.component
        } else {
            self.legacy_body_component_with(&body.name, body.feature, feature_component)
        }
    }

    /// [`Document::legacy_body_component`]'s rule, written once: the component the body was moved
    /// to, else its feature's, else the root.
    fn legacy_body_component_with(&self, body: &str, feature: u64, feature_component: impl FnOnce(u64) -> Option<u64>) -> u64 {
        self.body_components.get(body).copied().unwrap_or_else(|| feature_component(feature).unwrap_or(0))
    }

    /// Recorded transfers already converted geometry into the new local frame.
    pub fn model_body_offset(&self, body: &crate::ModelBody) -> Option<&crate::Mat> {
        if body.transferred { None } else { self.body_offsets.get(&body.name) }
    }

    /// The frame `body`'s geometry is in, placed through the occurrence path `path` (empty: its
    /// component's own placement): the placement, then the body's offset. One placement, without
    /// expanding every assembly instance.
    pub fn body_frame_at(&self, body: &crate::ModelBody, path: &[u64]) -> Result<crate::Mat> {
        let mut frame = EmbossFace::component_frame(self, self.model_body_component(body), path)?;
        if let Some(offset) = self.model_body_offset(body) {
            frame = crate::mat_mul(&frame, offset);
        }
        Ok(frame)
    }

    /// Add a component under `parent` and return its id.
    pub fn add_component(&mut self, name: Option<&str>, parent: u64) -> Result<u64> {
        let id = self.add_component_unplaced(name, parent)?;
        let occurrence = self.add_occurrence(id, parent, crate::IDENTITY)?;
        // The design's first part is grounded, so joints and drags have something fixed to work
        // from (#2804); later parts and copies start free. Only creation decides this: opening a
        // design never grounds anything.
        if parent == 0
            && !self.occurrences.iter().any(|o| o.parent == 0 && o.id != occurrence)
            && let Some(o) = self.occurrences.iter_mut().find(|o| o.id == occurrence)
        {
            o.grounded = true;
        }
        Ok(id)
    }

    /// [`Self::add_component`] without an occurrence of the component: for a caller that places
    /// it itself, where the design it follows has it (a link that keeps its linked design's
    /// components).
    pub fn add_component_unplaced(&mut self, name: Option<&str>, parent: u64) -> Result<u64> {
        if parent != 0 && !self.components.iter().any(|c| c.id == parent) {
            return Err(DocError::Unknown(format!("component {parent}")));
        }
        if self.components.len() >= 10_000 {
            return Err(DocError::Invalid("too many components".into()));
        }
        self.normalise_component_color_indices()?;
        let color_index = self.next_component_color_index;
        let next_color_index = color_index.checked_add(1).ok_or_else(|| DocError::Invalid("component colour sequence exhausted".into()))?;
        let id = self.allocate_model_id()?;
        let name = match name.map(str::trim) {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => {
                let mut k = self.components.len() + 1;
                while self.components.iter().any(|c| c.name == format!("Component{k}")) {
                    k += 1;
                }
                format!("Component{k}")
            }
        };
        self.components.push(Component { id, name, parent, identification_color_index: Some(color_index), ..Default::default() });
        self.next_component_color_index = next_color_index;
        Ok(id)
    }

    /// A component by id or name (0 / "root" is the design itself). A component that carries the
    /// design's own name is found by that name: the design is still named by 0 / "root". An
    /// ambiguous name finds nothing; commands use [`Self::resolve_component`] to report why.
    pub fn find_component(&self, key: &str) -> Option<u64> {
        self.resolve_component(key).ok().flatten()
    }

    /// Resolve a component reference without choosing between components with the same name.
    /// Canonical numeric ids (including ids sent as strings by the UI) and the root aliases
    /// take priority over names. Other numeric spellings, such as `01`, remain names.
    pub fn resolve_component(&self, key: &str) -> Result<Option<u64>> {
        if key == "0" || key.eq_ignore_ascii_case("root") {
            return Ok(Some(0));
        }
        if let Ok(id) = key.parse::<u64>()
            && id.to_string() == key
            && self.components.iter().any(|component| component.id == id)
        {
            return Ok(Some(id));
        }
        let mut matches = self.components.iter().filter(|component| component.name == key);
        let Some(first) = matches.next() else { return Ok((key == self.name).then_some(0)) };
        if let Some(second) = matches.next() {
            let mut ids = vec![first.id, second.id];
            ids.extend(matches.map(|component| component.id));
            ids.sort_unstable();
            let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
            return Err(DocError::Invalid(format!("ambiguous component `{key}`; matching IDs: {ids}; use a numeric component ID")));
        }
        Ok(Some(first.id))
    }

    /// Read a design file's JSON (any format this build knows; older ones are upgraded).
    pub fn from_json(s: &str) -> Result<Document> {
        // A newer build's resources may not read here; the section stays out then (`newer_file`).
        if let Err(why) = crate::render_resources::check_json_budget(s).and_then(|()| crate::render_texture_resources::check_json_budget(s))
            && !crate::format::says_newer(s)
        {
            return Err(why);
        }
        let mut d = crate::format::read(s)?;
        d.restore_identification_names();
        d.plugin_data.read_omissions(std::mem::take(&mut d.plugin_data_omissions));
        if d.features.len() > MAX_FEATURES || d.params.len() > MAX_PARAMS {
            return Err(DocError::Invalid("document too large".into()));
        }
        // A box's turn must be a rotation: another one would open as a wrong body.
        for f in &mut d.features {
            crate::normalise_box_turn(&mut f.kind)?;
        }
        // A test build's Coped corner type is Butt with Coped (#17854).
        for f in &mut d.features {
            if let FeatureKind::FrameMember { corner, corners, coped, .. } = &mut f.kind {
                crate::frame_corners::read_coped(corner, corners, coped);
            }
        }
        // A design from elsewhere may nest groups too deep, loop, or name things that are gone.
        if let Some((groups, order)) = d.browser_pruned() {
            (d.browser_groups, d.browser_order) = (groups, order);
        }
        Ok(d)
    }
    /// What this design holds that a plain JSON design can't carry: binary data, which only a
    /// container keeps, as parts of their own. Empty when the design saves as JSON whole.
    pub fn binary_data(&self) -> Vec<&'static str> {
        let mut kinds = Vec::new();
        if self.canvases.iter().any(|c| !c.data.is_empty()) {
            kinds.push("images");
        }
        if self.drawings.iter().any(|d| d.has_binary_data()) {
            kinds.push("drawing images");
        }
        if self.point_clouds.iter().any(|c| !c.points.is_empty()) {
            kinds.push("point clouds");
        }
        if !self.render.resources.is_empty() || !self.render.texture_resources.is_empty() {
            kinds.push("render environments and textures");
        }
        if !self.plugin_data.is_empty() {
            kinds.push("plugin files");
        }
        if !self.markup_images.is_empty() {
            kinds.push("review pictures");
        }
        kinds
    }

    /// Finish patterned seed edits on a save copy. The reader can only trust listed members,
    /// so it cannot adopt replacement curves or propagate them to copies on reopening.
    pub fn with_closed_pattern_seeds(&self) -> Result<std::borrow::Cow<'_, Self>> {
        let mut saved = std::borrow::Cow::Borrowed(self);
        for feature in &self.features {
            if let FeatureKind::Sketch { sketch, .. } = &feature.kind
                && let Some(open) = sketch.open_group_now()
                && !sketch.patterns_of_seed_group(&open.id).is_empty()
            {
                saved
                    .to_mut()
                    .sketch_mut(feature.id)?
                    .close_group(&open.id)
                    .map_err(|e| DocError::Invalid(format!("design not saved: cannot close group {}: {e}", open.label())))?;
            }
        }
        Ok(saved)
    }

    /// The design as the text of a `.json` file. The same design always gives the same text, and a
    /// short list of numbers such as a point stays on one line (the layout is in `json_layout.rs`).
    pub fn to_json(&self) -> String {
        // Diagnostic snapshots can still describe an unfinished edit that cannot be saved.
        self.with_closed_pattern_seeds().unwrap_or(std::borrow::Cow::Borrowed(self)).json_text().unwrap_or_default()
    }

    /// The same text as `to_json`, reporting unfinished edits and serialization failures to a file writer.
    pub fn to_json_checked(&self) -> Result<String> {
        self.with_closed_pattern_seeds()?.json_text()
    }

    fn json_text(&self) -> Result<String> {
        let error = |why: serde_json::Error| DocError::Invalid(format!("design not saved: {why}"));
        let opaque_drawings = self.drawings.iter().any(|drawing| drawing.newer_file.is_some());
        let compact = if self.newer_file.is_some() || self.plugin_data.save_error().is_some() || !self.identification.bodies.is_empty() {
            let mut value = serde_json::to_value(self).map_err(error)?;
            self.write_identification_slots(&mut value).map_err(error)?;
            crate::newer_file::restore(self, &mut value);
            self.plugin_data.write_omissions(&mut value);
            if opaque_drawings && let Some(fields) = value.as_object() {
                return crate::json_layout::pretty_serialized(&crate::drawing::InlineDocument { fields, drawings: &self.drawings }).map_err(error);
            }
            serde_json::to_string(&value).map_err(error)?
        } else if opaque_drawings {
            return crate::json_layout::pretty_serialized(self).map_err(error);
        } else {
            serde_json::to_string(self).map_err(error)?
        };
        Ok(crate::json_layout::pretty(&compact))
    }

    /// The name of a construction plane on a body's face that comes after feature `id` in the
    /// timeline, among the features `used` and the planes those are built on. Feature `id` finds
    /// such a plane where it was saved, not where its face is.
    pub fn later_face_plane(&self, mut used: Vec<u64>, id: u64) -> Option<&str> {
        let at = self.feature_index(id)?;
        let mut seen = std::collections::BTreeSet::new();
        while let Some(next) = used.pop() {
            if seen.insert(next)
                && let Some(Feature { kind: kind @ FeatureKind::ConstructionPlane { plane }, name, .. }) = self.feature(next)
            {
                if crate::face_anchor::plane_face_anchor(plane).is_some() && self.feature_index(next).is_some_and(|i| i > at) {
                    return Some(name);
                }
                used.extend(kind.referenced_features());
            }
        }
        None
    }

    /// `st`, the model before feature `f`, for working out something of `f` outside its build: with
    /// a plane on a face that comes after `f` used as the build uses it ([`Self::later_face_plane`]).
    pub fn state_to_build<'a>(&self, st: &'a crate::ModelState, f: &Feature) -> std::borrow::Cow<'a, crate::ModelState> {
        if st.building.is_some() || self.later_face_plane(f.kind.referenced_features(), f.id).is_none() {
            return std::borrow::Cow::Borrowed(st);
        }
        let mut st = st.clone();
        st.building = Some(f.id);
        std::borrow::Cow::Owned(st)
    }

    /// Whether feature `id` comes after the one being built on `st`, so `st` can't hold what it
    /// makes. `false` when nothing is being built, as when a command asks.
    fn still_to_come(&self, id: u64, st: &crate::ModelState) -> bool {
        let user = st.building.and_then(|user| self.feature_index(user));
        self.feature_index(id).zip(user).is_some_and(|(at, user)| at > user)
    }

    pub fn feature(&self, id: u64) -> Option<&Feature> {
        #[cfg(test)]
        crate::eval::cost_tests::count_feature_search();
        self.features.iter().find(|f| f.id == id)
    }
    pub fn feature_mut(&mut self, id: u64) -> Option<&mut Feature> {
        self.features.iter_mut().find(|f| f.id == id)
    }
    pub fn feature_index(&self, id: u64) -> Option<usize> {
        self.features.iter().position(|f| f.id == id)
    }
    /// Find a feature by id (number) or name.
    /// How an error names the feature `id` a reference keeps: its name, or the name it had when
    /// it was deleted (#28953), or the bare id when neither is known.
    pub fn feature_label(&self, id: u64) -> String {
        match self.feature(id) {
            Some(f) => f.name.clone(),
            None => self.deleted_feature_names.get(&id).cloned().unwrap_or_else(|| format!("#{id}")),
        }
    }

    /// The name the feature `id` had when it was deleted (#28953). `None` while it is in the
    /// design, and for an id that no feature of the design had.
    pub fn deleted_feature_name(&self, id: u64) -> Option<&str> {
        self.deleted_feature_names.get(&id).filter(|_| self.feature(id).is_none()).map(String::as_str)
    }

    /// The refusal of a reference to the feature `id`, a `what` that another `pick` replaces, once
    /// it was deleted ([`DocError::Deleted`]). `None` unless `id` was deleted
    /// ([`Self::deleted_feature_name`]): the caller's own refusal stands then.
    pub fn deleted_reference(&self, id: u64, what: &'static str, pick: &'static str) -> Option<DocError> {
        let name = self.deleted_feature_name(id)?.to_string();
        Some(DocError::Deleted { what, name, pick })
    }

    /// The one feature `keep` accepts that the text `r` names, for a feature of `component`. Every
    /// lookup of a typed name or a pick uses this one rule, in this order:
    /// - the exact name in `component`, since a name belongs to the component that holds the
    ///   feature (#11258);
    /// - the exact name anywhere in the design;
    /// - the id the text reads as: an exact name wins over an id it looks like (#9748);
    /// - the name in any letter case, in `component` first, for older scripts.
    ///
    /// The first step that finds any feature decides. Several features found there are ambiguous:
    /// `Err` lists their ids, for the caller to refuse the name and ask for an id (#28953). `None`
    /// for `component` skips the component's own steps. `Ok(None)`: nothing found.
    pub fn find_one_feature_in(
        &self,
        r: &str,
        component: Option<u64>,
        keep: impl Fn(&Feature) -> bool,
    ) -> std::result::Result<Option<&Feature>, Vec<u64>> {
        self.find_one_preferring(r, component, keep, |_| false)
    }

    /// [`Self::find_one_feature_in`], where several features found at one step count as one when
    /// exactly one of them is one `prefer` accepts.
    fn find_one_preferring(
        &self,
        r: &str,
        component: Option<u64>,
        keep: impl Fn(&Feature) -> bool,
        prefer: impl Fn(&Feature) -> bool,
    ) -> std::result::Result<Option<&Feature>, Vec<u64>> {
        let own = |f: &Feature| component.is_some_and(|c| f.component == c);
        let exact = |f: &Feature| f.name == r;
        let any_case = |f: &Feature| same_feature_name(&f.name, r);
        let by_id = |f: &Feature| r.parse::<u64>().is_ok_and(|id| f.id == id);
        let steps: [&dyn Fn(&Feature) -> bool; 5] = [&|f| own(f) && exact(f), &exact, &by_id, &|f| own(f) && any_case(f), &any_case];
        for step in steps {
            let found: Vec<&Feature> = self.features.iter().filter(|f| keep(f) && step(f)).collect();
            let preferred: Vec<&Feature> = found.iter().copied().filter(|f| prefer(f)).collect();
            match (&found[..], &preferred[..]) {
                ([], _) => {}
                ([f], _) | (_, [f]) => return Ok(Some(*f)),
                _ => return Err(found.iter().map(|f| f.id).collect()),
            }
        }
        Ok(None)
    }

    /// The one feature [`Self::find_one_feature_in`] finds, or why there is none: `what` names
    /// the kind of feature in the message.
    fn one_feature<'a>(r: &str, what: &str, found: std::result::Result<Option<&'a Feature>, Vec<u64>>) -> Result<&'a Feature> {
        match found {
            Ok(Some(f)) => Ok(f),
            Ok(None) => Err(DocError::Invalid(format!("no {what} `{r}`"))),
            Err(ids) => {
                let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                Err(DocError::Invalid(format!("ambiguous {what} `{r}`: the features {ids} have that name. Use its numeric id")))
            }
        }
    }

    pub fn find_feature(&self, r: &str) -> Option<&Feature> {
        if let Ok(id) = r.parse::<u64>()
            && let Some(f) = self.feature(id)
        {
            return Some(f);
        }
        self.features.iter().find(|f| same_feature_name(&f.name, r))
    }

    /// Whether a new feature of `kind` called `name` would be ambiguous in `component`. Plane
    /// references share the feature namespace, and sketches are also referenced by name (`extrude`
    /// by sketch name takes the first match), so a duplicate would silently select the first
    /// feature. Other shared names (a sketch and its extrude) remain supported. Two sketches
    /// clash the way lookup matches them (ASCII case does not matter); a plane clashes on the
    /// exact name, as it always has.
    ///
    /// A name belongs to the component that holds the feature (#11258): only the features of
    /// `component` are compared, so two components may hold features with the same name and each
    /// of them finds its own.
    pub fn name_clash(&self, kind: &FeatureKind, name: &str, component: u64) -> bool {
        self.name_clash_where(kind, name, Some(component))
    }

    /// Whether a new feature of `kind` called `name` would be ambiguous anywhere in the
    /// design. The copies of an imported file are numbered, so each copy keeps its own name
    /// even when the copies live in different components (#11258).
    pub fn name_clash_anywhere(&self, kind: &FeatureKind, name: &str) -> bool {
        self.name_clash_where(kind, name, None)
    }

    fn name_clash_where(&self, kind: &FeatureKind, name: &str, component: Option<u64>) -> bool {
        let is_plane = matches!(kind, FeatureKind::ConstructionPlane { .. });
        let is_sketch = matches!(kind, FeatureKind::Sketch { .. });
        self.features.iter().filter(|f| component.is_none_or(|c| f.component == c)).any(|f| {
            let other_sketch = matches!(f.kind, FeatureKind::Sketch { .. });
            let other_plane = matches!(f.kind, FeatureKind::ConstructionPlane { .. });
            (is_sketch && other_sketch && same_feature_name(&f.name, name)) || ((is_plane || other_plane) && f.name == name)
        })
    }

    /// `name` if no other sketch has it, else the first free `name (2)`, `name (3)` ...
    pub fn free_sketch_name(&self, name: &str) -> String {
        let taken = |n: &str| self.features.iter().any(|f| matches!(f.kind, FeatureKind::Sketch { .. }) && same_feature_name(&f.name, n));
        if taken(name) { copy_name(name, taken) } else { name.to_string() }
    }

    /// Resolve a textual timeline reference, by [`Self::find_one_feature_in`]'s rule. An exact
    /// name wins even when it looks like an id. Older scripts also pass ids as strings or use a
    /// different case for a unique name.
    pub fn resolve_feature_name(&self, name: &str) -> Result<&Feature> {
        Self::one_feature(name, "feature", self.find_one_feature_in(name, None, |_| true))
    }

    /// [`Self::resolve_feature_name`] for the component that asks: its own feature of that name
    /// wins, since a name belongs to the component that holds the feature (#11258).
    pub fn resolve_feature_name_in(&self, name: &str, component: u64) -> Result<&Feature> {
        Self::one_feature(name, "feature", self.find_one_feature_in(name, Some(component), |_| true))
    }

    /// The feature a pattern or mirror seed names, by [`Self::find_one_feature_in`]'s rule, as
    /// `replay()` resolved seed names before seeds were keyed by id (#1134): where a feature that
    /// is not a sketch or a construction plane shares the name, it wins. A sketch and its extrude
    /// often share a name, and the feature that makes geometry is the one to copy.
    pub fn seed_feature(&self, name: &str) -> Result<&Feature> {
        self.seed_feature_with(name, None)
    }

    /// [`Self::seed_feature`] for the component that asks: its own feature of that name wins,
    /// since a name belongs to the component that holds the feature (#11258).
    pub fn seed_feature_in(&self, name: &str, component: u64) -> Result<&Feature> {
        self.seed_feature_with(name, Some(component))
    }

    fn seed_feature_with(&self, name: &str, component: Option<u64>) -> Result<&Feature> {
        let geometry = |x: &Feature| !matches!(x.kind, FeatureKind::Sketch { .. } | FeatureKind::ConstructionPlane { .. });
        Self::one_feature(name, "feature", self.find_one_preferring(name, component, |_| true, geometry))
    }

    /// The name a new feature of `base`'s kind gets (`Extrude` → `Extrude3`): the first number not taken.
    pub fn unique_name(&self, base: &str) -> String {
        // The numbers taken after `base`, gathered once: the thousandth cylinder of a design
        // tried Cylinder1, Cylinder2 … each against every feature's name. A name in another letter
        // case takes its number too: two sketches clash in any case (`name_clash`).
        let after_base = self
            .features
            .iter()
            .filter_map(|f| f.name.get(..base.len()).filter(|start| same_feature_name(start, base)).and_then(|_| f.name.get(base.len()..)));
        let taken = crate::params::numbers_after("", after_base);
        let n = (1..).find(|n| !taken.contains(n)).unwrap_or(1);
        format!("{base}{n}")
    }

    /// The deepest timeline folder spanning the insertion slot between `marker - 1` and
    /// `marker`. A slot at a folder's outer boundary is not inside that folder.
    fn timeline_group_at_insertion(&self, marker: usize) -> Option<ObjectId> {
        let before = self.features.get(marker.checked_sub(1)?)?.id;
        let after = self.features.get(marker)?.id;
        let direct = |feature| self.timeline_groups.iter().find(|group| group.features.contains(&feature)).map(|group| group.id);
        let parents: std::collections::BTreeMap<ObjectId, Option<ObjectId>> =
            self.timeline_groups.iter().map(|group| (group.id, group.parent)).collect();

        let mut before_ancestors = std::collections::BTreeSet::new();
        let mut current = direct(before);
        let mut steps = 0usize;
        while let Some(id) = current {
            if !before_ancestors.insert(id) || steps >= self.timeline_groups.len() {
                return None;
            }
            current = parents.get(&id).copied().flatten();
            steps = steps.saturating_add(1);
        }

        current = direct(after);
        steps = 0;
        while let Some(id) = current {
            if before_ancestors.contains(&id) {
                return Some(id);
            }
            if steps >= self.timeline_groups.len() {
                return None;
            }
            current = parents.get(&id).copied().flatten();
            steps = steps.saturating_add(1);
        }
        None
    }

    /// Insert a feature at the marker (or the end) and return its id.
    pub fn add_feature(&mut self, kind: FeatureKind, name: Option<&str>) -> Result<u64> {
        self.add_feature_in(kind, name, 0)
    }

    /// Insert a feature at the marker (or the end) and return its id, in `component` (0 is the
    /// root). The name is checked against the features of that component: a name belongs to the
    /// component that holds the feature (#11258).
    pub fn add_feature_in(&mut self, mut kind: FeatureKind, name: Option<&str>, component: u64) -> Result<u64> {
        if self.features.len() >= MAX_FEATURES {
            return Err(DocError::Invalid("too many features".into()));
        }
        self.check_form_pattern_order(&kind)?;
        crate::normalise_box_turn(&mut kind)?;
        let component = if let FeatureKind::BodyTransfer { bodies, from, to, transform } = &kind {
            crate::validate_body_transfer(self, &crate::plain(bodies), *from, *to, transform)?;
            *to
        } else {
            component
        };
        let name = match name {
            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
            _ => self.unique_name(kind.base_name()),
        };
        if self.name_clash(&kind, &name, component) {
            return Err(DocError::Invalid(format!("another feature is called `{name}`")));
        }
        let id = self.allocate_model_id()?;
        let reads_step = matches!(&kind, FeatureKind::Import { records: None, .. });
        let f = Feature {
            id,
            name,
            suppressed: false,
            body_names: Vec::new(),
            requested_body_names: Vec::new(),
            param_names: Vec::new(),
            component,
            started_component: 0,
            edge_refs: Vec::new(),
            edge_names: Vec::new(),
            face_names: Vec::new(),
            plain_face_names: false,
            piece_face_names: false,
            sheet_by_order: false,
            old_cap_names: Vec::new(),
            require_sheet_faces: matches!(kind, FeatureKind::SheetRecognize { .. }),
            exact_box_pick: false,
            participants: Vec::new(),
            participant_features: Vec::new(),
            shell_piece_order: false,
            kernel_piece_order: false,
            least_face_piece_order: false,
            guessed_side_names: false,
            numbered_piece_order: false,
            piece_axes: Vec::new(),
            name_kept_by: None,
            section_face_order: false,
            section_whole_sides: false,
            equal_piece_by_place: false,
            sheet_walls: Vec::new(),
            continuous_pipe_seat: false,
            plate_face_history: false,
            network_face_history: false,
            geometry_face_names: false,
            closed_surface_models: reads_step,
            complex_unit_factors: reads_step,
            pattern_names_in_order: false,
            pattern_names_by_place: false,
            names_by_pick: false,
            pieces_by_face: Vec::new(),
            copy_places: Vec::new(),
            inactive_pattern_pieces: None,
            made_component: None,
            link_faces: Default::default(),
            link_face_numbers: Default::default(),
            link_threads: Vec::new(),
            touching: Touching::Separate,
            keep_removed: false,
            kept_names: Vec::new(),
            requested_kept_names: Vec::new(),
            split_names: Vec::new(),
            profile_frame: None,
            added_by_open: None,
            material: None,
            scan_mesh_source: None,
            kind,
        };
        self.place_feature(f);
        Ok(id)
    }

    /// Add the Remove feature `name` for `bodies`, which opening the design adds and the user did
    /// not ask for: a body of them that is gone when it builds is no error
    /// ([`Feature::added_by_open`]).
    pub fn add_remove_for_open(&mut self, bodies: Vec<BodyName>, name: &str) -> Result<u64> {
        let id = self.add_feature(FeatureKind::Remove { bodies, body_features: Vec::new() }, Some(name))?;
        if let Some(f) = self.feature_mut(id) {
            f.added_by_open = Some(Vec::new());
        }
        Ok(id)
    }

    /// Insert a feature as given, keeping its id, name, parameter names and stored edge and
    /// face names, at the marker (or the end), with the model parameters its sketch dimensions
    /// use: a feature replayed from a script (`timeline.add`) is the feature the design had.
    /// An id of 0 or an empty name gets a new one. The name is kept even when another feature
    /// has it, as a sketch and the feature built from it often share one (#1990). Refused,
    /// changing nothing, when the id or a parameter name is already used, or the feature
    /// belongs to a component this design does not have.
    pub fn insert_feature(&mut self, mut f: Feature, params: Vec<Param>) -> Result<u64> {
        if self.features.len() >= MAX_FEATURES {
            return Err(DocError::Invalid("too many features".into()));
        }
        self.check_form_pattern_order(&f.kind)?;
        crate::normalise_box_turn(&mut f.kind)?;
        if f.id == 0 {
            // Reserved below, with a kept id, once nothing refuses the feature.
            f.id = self.next_model_id();
        } else if f.id > MAX_FEATURE_ID {
            return Err(DocError::Invalid(format!("feature id {} is out of range", f.id)));
        } else if self.feature(f.id).is_some() || self.user_parameter_groups.groups().iter().any(|group| group.id == f.id) {
            return Err(DocError::Invalid(format!("feature id {} is already used", f.id)));
        }
        f.name = f.name.trim().to_string();
        if f.name.is_empty() {
            f.name = self.unique_name(f.kind.base_name());
        }
        if f.component != 0 && !self.components.iter().any(|c| c.id == f.component) {
            return Err(DocError::Invalid(format!("feature `{}` belongs to an unknown component", f.name)));
        }
        if let FeatureKind::BodyTransfer { bodies, from, to, transform } = &f.kind {
            crate::validate_body_transfer(self, &crate::plain(bodies), *from, *to, transform)?;
            if f.component != *to {
                return Err(DocError::Invalid("a body transfer belongs to its destination component".into()));
            }
        }
        let mut own = std::collections::BTreeSet::new();
        for n in f.param_names.iter().filter(|n| !n.is_empty()) {
            if let Some(why) = Self::param_name_problem(n) {
                return Err(DocError::Invalid(why));
            }
            if self.name_taken(n) || !own.insert(n) {
                return Err(DocError::Invalid(format!("parameter name `{n}` is already used")));
            }
        }
        if self.params.len().saturating_add(params.len()) > MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        for p in &params {
            if let Some(why) = Self::param_name_problem(&p.name) {
                return Err(DocError::Invalid(why));
            }
            if self.name_taken(&p.name) || !own.insert(&p.name) {
                return Err(DocError::Invalid(format!("parameter name `{}` is already used", p.name)));
            }
            if p.expr.len() > 4096 || p.comment.len() > 4096 {
                return Err(DocError::Expr(format!("parameter `{}`: expression or comment too long", p.name)));
            }
            if let Some(why) = expr::unit_problem(&p.unit) {
                return Err(DocError::Invalid(format!("parameter `{}`: {why}", p.name)));
            }
        }
        let id = f.id;
        self.next_id = self.next_id.max(id.saturating_add(1));
        self.params.extend(params.into_iter().map(|p| Param { model: true, ..p }));
        self.place_feature(f);
        Ok(id)
    }

    fn check_form_pattern_order(&self, kind: &FeatureKind) -> Result<()> {
        if let (Some(marker), FeatureKind::Pattern { features, .. }) = (self.marker, kind)
            && self
                .features
                .iter()
                .skip(marker)
                .any(|source| matches!(source.kind, FeatureKind::Form { .. }) && features.iter().any(|id| id.0 == source.id))
        {
            return Err(DocError::Invalid("put the Form before its pattern in the timeline".into()));
        }
        Ok(())
    }

    /// Put a feature at the marker (or the end), in the timeline folder that spans that slot,
    /// and name its inputs.
    fn place_feature(&mut self, f: Feature) {
        let id = f.id;
        let insertion_group = self.marker.and_then(|marker| self.timeline_group_at_insertion(marker));
        match self.marker {
            // A marker right after the last feature moves on past a feature added there, or the
            // new feature would be added rolled back (#7741).
            Some(marker) => {
                let position = marker.min(self.features.len());
                self.features.insert(position, f);
                self.marker = Some(position + 1);
            }
            None => self.features.push(f),
        }
        if let Some(group_id) = insertion_group {
            let positions: std::collections::BTreeMap<u64, usize> =
                self.features.iter().enumerate().map(|(index, feature)| (feature.id, index)).collect();
            if let Some(group) = self.timeline_groups.iter_mut().find(|group| group.id == group_id) {
                group.features.push(id);
                group.features.sort_by_key(|feature| positions.get(feature).copied().unwrap_or(usize::MAX));
            }
        }
        self.name_feature_inputs(id);
    }

    /// Delete a feature (and, for a sketch, the features that use it). The feature of an inserted
    /// file or a linked design takes the component tree it made with it: everything in that tree
    /// and every assembly record that refers to it ([`Document::remove_component_tree`]). Other
    /// imported bodies (a copied component's independent base) go alone.
    pub fn delete_feature(&mut self, id: u64) -> Result<Vec<u64>> {
        let owned = self.feature(id).filter(|f| self.feature_owns_component(f)).map(|f| f.component);
        match owned {
            Some(root) => Ok(self.remove_component_tree(root)?.deleted),
            None => self.delete_features(&[id]),
        }
    }

    /// Delete features `ids` and the features whose sketches they are (but a T-spline Surface
    /// whose sides run along them: [`FeatureKind::deleted_with_sketches`]), and a deleted flange's
    /// profile sketch that nothing else uses. Returns every deleted id, `ids` first.
    pub(crate) fn delete_features(&mut self, ids: &[u64]) -> Result<Vec<u64>> {
        let mut gone: Vec<u64> = Vec::with_capacity(ids.len());
        for id in ids {
            if self.feature_index(*id).is_none() {
                return Err(DocError::Unknown(format!("feature {id}")));
            }
            if !gone.contains(id) {
                gone.push(*id);
            }
        }
        let dependants: Vec<u64> = self
            .features
            .iter()
            .filter(|f| !gone.contains(&f.id) && f.kind.deleted_with_sketches().iter().any(|sketch| gone.contains(sketch)))
            .map(|f| f.id)
            .collect();
        gone.extend(dependants);
        // A flange takes its profile sketch with it (#3516): the sketch only shapes that flange.
        // One another feature still uses stays.
        let profiles: Vec<u64> = self
            .features
            .iter()
            .filter(|f| gone.contains(&f.id))
            .filter_map(|f| match &f.kind {
                FeatureKind::SheetFlange { profile: Some(sketch), .. } => Some(sketch.0),
                _ => None,
            })
            .filter(|sketch| {
                !gone.contains(sketch) && !self.features.iter().any(|f| !gone.contains(&f.id) && f.kind.input_sketches().contains(sketch))
            })
            .collect();
        for sketch in profiles {
            if !gone.contains(&sketch) {
                gone.push(sketch);
            }
        }
        // How many of them come before the rollback marker: it keeps its place among the rest.
        let before_marker = self.marker.map(|m| self.features.iter().take(m).filter(|f| gone.contains(&f.id)).count());
        let gone_params: Vec<String> = self.features.iter().filter(|f| gone.contains(&f.id)).flat_map(|f| f.param_names.clone()).collect();
        // A Pattern of components takes the occurrences it made with it (#12116).
        let patterned: std::collections::BTreeSet<u64> = self
            .features
            .iter()
            .filter(|f| gone.contains(&f.id))
            .filter_map(|f| match &f.kind {
                FeatureKind::Pattern { occurrences, .. } if !occurrences.is_empty() => Some(occurrences.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        if !patterned.is_empty() {
            self.remove_occurrences(&patterned);
        }
        self.configs
            .rules
            .retain(|rule| !rule.references_features(&gone) && !rule.parameter_references().iter().any(|name| gone_params.contains(name)));
        // Their names, kept by id: a reference to one of them then fails naming it (#28953).
        for f in self.features.iter().filter(|f| gone.contains(&f.id)) {
            self.deleted_feature_names.insert(f.id, f.name.clone());
        }
        self.features.retain(|f| !gone.contains(&f.id));
        for group in &mut self.timeline_groups {
            group.features.retain(|feature| !gone.contains(feature));
        }
        // A deleted plane's size goes with it: a plane added later under its id is not drawn at it.
        self.plane_extents.retain(|id, _| !gone.contains(id));
        self.identification.features.retain(|id, _| !gone.contains(id));
        // Configuration columns of deleted features go with them.
        let keep: Vec<bool> = self
            .configs
            .columns
            .iter()
            .map(|c| match c {
                crate::config::Column::Suppress(id) => !gone.contains(id),
                crate::config::Column::Param(name) => !gone_params.contains(name),
                crate::config::Column::FaceAppearance(target) => !gone.contains(&target.origin_feature),
                _ => true,
            })
            .collect();
        self.appearances.faces.retain(|face| {
            !face.strict_name || !face.name.as_ref().and_then(|name| crate::persistent_name::made_by(name)).is_some_and(|made| gone.contains(&made))
        });
        if keep.contains(&false) {
            let mut k = keep.iter();
            self.configs.columns.retain(|_| k.next().copied().unwrap_or(true));
            for r in &mut self.configs.rows {
                let r = std::sync::Arc::make_mut(r);
                let mut k = keep.iter();
                r.cells.retain(|_| k.next().copied().unwrap_or(true));
            }
        }
        if let (Some(m), Some(n)) = (self.marker, before_marker) {
            self.marker = Some(m.saturating_sub(n));
        }
        // Drop model parameters nobody references any more.
        self.prune_model_params();
        Ok(gone)
    }

    /// Remove model parameters not referenced by any dimension, feature or other parameter,
    /// and their places among the favourites.
    pub fn prune_model_params(&mut self) {
        let used = self.referenced_names();
        let favorites = &mut self.favorites;
        self.params.retain(|p| {
            #[cfg(test)]
            if p.model {
                crate::prune_params_tests::count_lookup();
            }
            let keep = !p.model || used.contains(&p.name);
            if !keep {
                favorites.remove(&p.name);
            }
            keep
        });
    }

    /// [`Self::prune_model_params`] for a tool that takes dimensions away as part of its work (Trim,
    /// Break, Merge Lines): a parameter that anything [`Self::param_users`] lists still uses stays
    /// too, such as one that a saved section's offset or a part's quantity reads.
    pub fn prune_model_params_without_users(&mut self) {
        let used = self.referenced_names();
        let unused = |p: &&Param| p.model && !used.contains(&p.name) && self.param_users(&p.name).is_empty();
        let gone: std::collections::HashSet<String> = self.params.iter().filter(unused).map(|p| p.name.clone()).collect();
        self.params.retain(|p| !gone.contains(&p.name));
        for name in &gone {
            self.favorites.remove(name);
        }
    }

    /// Forget the comment and favourite of each of `inputs`, the feature inputs of deleted
    /// features, that no longer names anything: a later feature may take the name.
    pub fn forget_input_marks(&mut self, inputs: &[String]) {
        let gone: Vec<&String> = inputs.iter().filter(|name| !self.name_taken(name)).collect();
        for name in gone {
            self.param_comments.remove(name);
            self.favorites.remove(name);
        }
    }

    pub(crate) fn referenced_names(&self) -> std::collections::HashSet<String> {
        let mut used = std::collections::HashSet::new();
        for rule in &self.configs.rules {
            used.extend(rule.parameter_references());
        }
        for (index, column) in self.configs.columns.iter().enumerate() {
            if let crate::config::Column::Param(name) = column {
                used.insert(name.clone());
                for row in &self.configs.rows {
                    if let Some(value) = row.cells.get(index) {
                        used.extend(expr::references(value));
                    }
                }
            }
        }
        for f in &self.features {
            for e in f.kind.expressions() {
                used.extend(expr::references(e));
            }
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                used.extend(sketch.dimension_params().into_iter().cloned());
                used.extend(sketch.text_exprs().into_iter().flat_map(|(_, e)| expr::references(e)));
                // The words of a text read parameters in their own syntax (`'Size ' + number(w)`).
                used.extend(sketch.text_word_exprs().into_iter().flat_map(|e| crate::text_params::references(e)));
            }
            if let FeatureKind::CapturePosition { joints, .. } = &f.kind {
                used.extend(joints.iter().flat_map(|cj| cj.exprs.iter().flatten()).flat_map(|e| expr::references(e)));
            }
        }
        used.extend(self.assembly.exprs().into_iter().flat_map(|(_, _, e)| expr::references(e)));
        used.extend(self.assembly.study_curve_exprs().into_iter().flat_map(expr::references).filter(|name| name != "step" && name != "t"));
        for study in &self.assembly.studies {
            for pk in &study.params {
                used.insert(pk.name.clone());
                used.extend(expr::references(&pk.value));
            }
        }
        for p in &self.params {
            used.extend(expr::references(&p.expr));
        }
        // A text parameter built from parameters (`'Size ' + number(w)`) is never pruned, so what it
        // reads stays, whether or not a sketch word uses it.
        for p in self.text_params.iter().filter(|p| p.built) {
            used.extend(crate::text_params::references(&p.text));
        }
        used.extend(self.drawings.iter().flat_map(|d| &d.sketches).flat_map(|s| s.parameters()));
        used
    }

    pub fn param(&self, name: &str) -> Option<&Param> {
        #[cfg(test)]
        crate::params::param_rows_tests::count_param_search();
        self.params.iter().find(|p| p.name == name)
    }

    /// Why a name cannot be a parameter name (None = fine).
    pub fn param_name_problem(name: &str) -> Option<String> {
        if !expr::is_name_shaped(name) {
            return Some(format!("`{name}` is not a valid parameter name (letters, digits and _, starting with a letter)"));
        }
        if name.len() > 64 {
            return Some("parameter names are at most 64 characters".into());
        }
        match expr::reserved_kind(name) {
            Some("constant") => Some(format!("`{name}` is a constant, so it cannot be a parameter name")),
            Some(kind) => Some(format!("`{name}` is a {kind} name, so it cannot be a parameter name")),
            None => None,
        }
    }

    /// Add or change a parameter. Fails if the result would not evaluate. A new parameter
    /// without a unit takes the unit of its value (a length in the design's units, deg or none).
    pub fn set_param(&mut self, name: &str, expr_s: &str, unit: Option<&str>, comment: Option<&str>) -> Result<()> {
        // A text parameter: one with the text unit, or an existing one when no unit is given.
        match (unit.map(crate::text_params::is_text_unit), self.text_param(name).is_some()) {
            (Some(true), _) | (None, true) => return self.set_text_param(name, expr_s, comment),
            (Some(false), true) => return Err(DocError::Invalid(format!("`{name}` is a text parameter"))),
            _ => {}
        }
        let namespace = self.user_parameter_namespace(name)?;
        if expr_s.len() > 4096 {
            return Err(DocError::Expr("expression too long".into()));
        }
        if expr_s.trim().is_empty() {
            return Err(DocError::Expr("empty expression".into()));
        }
        if let Some(why) = unit.and_then(expr::unit_problem) {
            return Err(DocError::Expr(why));
        }
        if comment.is_some_and(|c| c.len() > 4096) {
            return Err(DocError::Invalid("comment too long".into()));
        }
        if self.is_driven_param(name) {
            return Err(DocError::Invalid(format!("`{name}` is a read-only driven dimension parameter and cannot be edited")));
        }
        if self.features.iter().any(|f| f.param_names.iter().any(|n| n == name)) {
            return Err(DocError::Invalid(format!("`{name}` is a feature's parameter")));
        }
        // A new parameter that reads nothing has a value of its own: it is tried by itself, without
        // copying the design or evaluating its other parameters, so adding one costs no more the
        // more there are.
        if expr::references(expr_s).is_empty() && expr::point_members(expr_s).is_empty() && !self.params.iter().any(|p| p.name == name) {
            return self.push_constant_param(name, expr_s, unit, comment, namespace);
        }
        let mut next = self.clone();
        let inferred = match unit {
            Some(u) => u.trim().to_string(),
            None => next.infer_unit(expr_s),
        };
        match next.params.iter_mut().find(|p| p.name == name) {
            Some(p) => {
                p.expr = expr_s.trim().to_string();
                if let Some(u) = unit {
                    p.unit = u.trim().to_string();
                }
                if let Some(c) = comment {
                    p.comment = c.to_string();
                }
            }
            None => {
                if next.params.len() >= MAX_PARAMS {
                    return Err(DocError::Invalid("too many parameters".into()));
                }
                next.params.push(Param {
                    name: name.into(),
                    expr: expr_s.trim().into(),
                    unit: inferred,
                    comment: comment.unwrap_or_default().into(),
                    model: false,
                })
            }
        }
        next.user_parameter_groups.bind(name, namespace);
        let (_, errors) = next.param_values();
        if let Some(e) = errors.get(name) {
            return Err(DocError::Expr(e.clone()));
        }
        next.check_driven_timeline()?;
        *self = next;
        Ok(())
    }

    /// [`Document::set_param`] for a new parameter whose expression reads nothing: the same checks
    /// and errors, in the same order.
    fn push_constant_param(&mut self, name: &str, expr_s: &str, unit: Option<&str>, comment: Option<&str>, namespace: Option<u64>) -> Result<()> {
        if self.params.len() >= MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        let unit = match unit {
            Some(u) => u.trim().to_string(),
            None => Self::infer_unit_in(&Default::default(), expr_s, &self.units),
        };
        let param = Param { name: name.into(), expr: expr_s.trim().into(), unit, comment: comment.unwrap_or_default().into(), model: false };
        self.check_constant_param(&param)?;
        self.check_driven_timeline()?;
        self.user_parameter_groups.bind(name, namespace);
        self.params.push(param);
        Ok(())
    }

    /// Create the next free model parameter `dN` with the given expression and unit.
    pub fn new_model_param(&mut self, expr_s: &str, unit: &str) -> Result<String> {
        if self.params.len() >= MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        let name = self.next_d_name();
        self.params.push(Param { name: name.clone(), expr: expr_s.into(), unit: unit.into(), comment: String::new(), model: true });
        Ok(name)
    }

    /// Create a model parameter with a name the caller chose (checked: valid and free).
    pub fn new_named_model_param(&mut self, name: &str, expr_s: &str, unit: &str) -> Result<String> {
        if self.params.len() >= MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        if let Some(why) = Self::param_name_problem(name) {
            return Err(DocError::Invalid(why));
        }
        if self.name_taken(name) {
            return Err(DocError::Invalid(format!("there is already a parameter `{name}`")));
        }
        self.params.push(Param { name: name.into(), expr: expr_s.into(), unit: unit.into(), comment: String::new(), model: true });
        Ok(name.into())
    }

    /// Evaluate an expression against the document's parameters.
    pub fn eval(&self, e: &str, kind: Kind) -> Result<f64> {
        // The parameters are evaluated only when the expression names one: most expressions an
        // agent sends are plain values, and evaluating every parameter of a large design for
        // each of them made every new feature cost more than the last. Then only the ones it
        // reads are: a field that names a parameter is evaluated on every frame, and evaluating
        // them all took milliseconds each time in a large design.
        let read: std::cell::RefCell<Option<std::collections::BTreeMap<String, Option<expr::Value>>>> = std::cell::RefCell::new(None);
        expr::eval_with(e, &|n| {
            let known = read.borrow().as_ref().and_then(|read| read.get(n).copied());
            let value = match known {
                Some(value) => value,
                None => {
                    // All the names the expression reads at once, the first time.
                    let mut names = if read.borrow().is_none() { expr::references(e) } else { Vec::new() };
                    names.push(n.to_string());
                    let wanted: Vec<&str> = names.iter().map(String::as_str).collect();
                    let vals = self.param_values_of(&wanted);
                    let mut read = read.borrow_mut();
                    let read = read.get_or_insert_with(Default::default);
                    for name in &names {
                        read.insert(name.clone(), vals.get(name).copied());
                    }
                    vals.get(n).copied()
                }
            };
            value.ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`")))
        })?
        .to_kind(kind)
    }

    pub fn eval_in(vals: &std::collections::BTreeMap<String, expr::Value>, e: &str, kind: Kind) -> Result<f64> {
        expr::eval_with(e, &|n| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))))?.to_kind(kind)
    }

    /// The warning for a plane turned by an angle (a Plane at Angle in `p` or in the chain of
    /// planes it is built on) too large for its stored value to stand for the angle typed.
    ///
    /// The plane always turns by the stored angle: `sin` and `cos` reduce any finite value by
    /// whole turns exactly, so a multi-turn angle builds the plane of its remainder, and only a
    /// value that is not a finite number is refused (by the expression itself). What a large
    /// angle loses is earlier: an expression holds angles in radians, so `D deg` is stored as
    /// `D` times π/180, with up to three roundings (the decimal `D`, π/180 and the product), each
    /// at most half of `f64::EPSILON` of the stored value. Once that error,
    /// `1.5 * f64::EPSILON * |angle|`, can pass [`AT_ANGLE_TURN_TOL`], the plane may face away
    /// from the typed angle by more than that, so it says so and names the angle; it still builds
    /// as it always did, and older designs keep their planes.
    pub fn at_angle_precision_note(vals: &std::collections::BTreeMap<String, expr::Value>, p: &PlaneRef) -> Option<String> {
        let mut p = p;
        for _ in 0..=32 {
            p = match p {
                PlaneRef::AtAngle { base, angle, .. } => {
                    if let Ok(a) = Self::eval_in(vals, angle, Kind::Angle)
                        && a.abs() > AT_ANGLE_EXACT_LIMIT
                    {
                        // An angle past about 3e306 rad has no finite value in degrees.
                        let shown = match a.to_degrees() {
                            d if d.is_finite() => format!("{d:.3e} deg"),
                            _ => format!("{a:.3e} rad"),
                        };
                        return Some(format!(
                            "the plane's angle, {shown}, is too large to be held exactly: past {:.3e} deg the stored angle can be \
                             off the typed one by more than {AT_ANGLE_TURN_TOL:.0e} rad, so the plane may not face the way you meant; \
                             take whole turns (360 deg) off the angle",
                            AT_ANGLE_EXACT_LIMIT.to_degrees(),
                        ));
                    }
                    base
                }
                PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => base,
                _ => return None,
            };
        }
        None
    }

    /// Resolve a plane reference (in the world: the root's frame).
    pub fn resolve_plane(&self, vals: &std::collections::BTreeMap<String, expr::Value>, p: &PlaneRef, depth: usize) -> Result<Plane> {
        self.resolve_plane_in(vals, p, depth, 0, None)
    }

    /// Resolve a plane; planes built from model geometry (edges, faces, construction axes and
    /// points) need the model state `st`, and construction planes are read from it when given.
    /// `component` is the frame the plane is read for: a component origin datum resolves as
    /// that component sees it ([`crate::construct::resolve_datum_in`]), since a feature places
    /// what it read into the world again through its own frame. The root (0) is the world.
    pub fn resolve_plane_in(
        &self,
        vals: &std::collections::BTreeMap<String, expr::Value>,
        p: &PlaneRef,
        depth: usize,
        component: u64,
        st: Option<&crate::ModelState>,
    ) -> Result<Plane> {
        if depth > 32 {
            return Err(DocError::Invalid("plane offsets nested too deeply".into()));
        }
        // A length as a feature reads it: a bare number beside a parameter (`1 - w`) is in the
        // design's unit when `vals` carries it (#9015), as a box's corner or an extrude's distance.
        let length = |e: &str| crate::eval::val(vals, e, Kind::Length);
        match p {
            PlaneRef::Origin { name } => Plane::named(name).ok_or_else(|| DocError::Unknown(format!("plane `{name}`"))),
            PlaneRef::Face { plane, at, name: Some(name), anchor: None, .. } if crate::sheet::split_sheet_face_name(name).is_some() => {
                st.and_then(|st| crate::sheet::recover_face_plane(st, name, plane, *at)).ok_or_else(|| crate::eval::lost_sheet_face(p))
            }
            PlaneRef::Custom { plane } | PlaneRef::Face { plane, .. } => {
                Plane::new(plane.origin, plane.x, plane.y).ok_or_else(|| DocError::Invalid("degenerate plane".into()))
            }
            PlaneRef::Placed { origin, x_dir, y_dir } => {
                let [x, y, z] = origin;
                let o = Vec3::new(length(x)?, length(y)?, length(z)?);
                if ![o.x, o.y, o.z].iter().all(|c| c.is_finite() && c.abs() < 1e9) {
                    return Err(DocError::Invalid("the plane's origin is out of range".into()));
                }
                Plane::new(o, *x_dir, *y_dir).ok_or_else(|| DocError::Invalid("degenerate plane".into()))
            }
            PlaneRef::Datum { datum } => match crate::construct::resolve_datum_in(self, datum, component)? {
                crate::construct::ConstructGeom::Plane(p) => Ok(p),
                _ => Err(DocError::Invalid("the datum is not a plane (pick the XY, XZ or YZ of a component)".into())),
            },
            PlaneRef::Attached { base, attachment } => {
                let support = self.resolve_plane_in(vals, base, depth + 1, component, st)?;
                self.attached_plane(vals, support, attachment, depth, component, st)
            }
            PlaneRef::Offset { base, distance } => {
                let b = self.resolve_plane_in(vals, base, depth + 1, component, st)?;
                Ok(b.offset(length(distance)?))
            }
            PlaneRef::AtAngle { base, axis_origin, axis_dir, angle, line, direction_only, pivot, through_axis, auto_base, along_line } => {
                let b = self.resolve_plane_in(vals, base, depth + 1, component, st)?;
                let a = Self::eval_in(vals, angle, Kind::Angle)?;
                let (axis_origin, axis_dir) = match line {
                    Some(g) => {
                        let st = st.ok_or_else(|| DocError::Invalid("this plane is built from the model: evaluate first".into()))?;
                        crate::construct::turning_axis_in(self, st, g, component, *along_line)?
                    }
                    None => {
                        let [x, y, z] = axis_origin;
                        let o = Vec3::new(length(x)?, length(y)?, length(z)?);
                        // Up to and including 1e9 mm, the largest number a design file holds: an
                        // origin saved at exactly that distance rebuilt before this check existed.
                        if ![o.x, o.y, o.z].iter().all(|c| c.is_finite() && c.abs() <= 1e9) {
                            return Err(DocError::Invalid("the plane's axis origin is out of range".into()));
                        }
                        (o, *axis_dir)
                    }
                };
                let (axis_origin, d) = if *direction_only {
                    let n = b.normal();
                    let in_plane = axis_dir - n * n.dot(axis_dir);
                    let d = in_plane
                        .normalized()
                        .ok_or_else(|| DocError::Invalid("the axis is square to the plane, so it has no direction in the plane".into()))?;
                    let pivot = match pivot {
                        Some(g) => {
                            let st = st.ok_or_else(|| DocError::Invalid("this plane is built from the model: evaluate first".into()))?;
                            crate::construct::point(&crate::construct::Ctx { doc: self, vals, st, depth, component }, g)?
                        }
                        None => b.origin,
                    };
                    // Keep the pivot in the base so a slightly off pick still turns about an in-plane line.
                    let pivot = pivot - n * n.dot(pivot - b.origin);
                    (pivot, d)
                } else {
                    let d = axis_dir.normalized().ok_or_else(|| DocError::Invalid("rotation axis".into()))?;
                    (axis_origin, d)
                };
                let b = if *through_axis && !*direction_only {
                    if *auto_base { angle_axis_plane(b, axis_origin, d)? } else { onto_axis(b, axis_origin, d)? }
                } else {
                    b
                };
                solidcraft_kernel::datum::plane_at_angle(&b, (axis_origin, d), a).map_err(DocError::from)
            }
            PlaneRef::Flipped { base, about_y } => Ok(self.resolve_plane_in(vals, base, depth + 1, component, st)?.flipped(*about_y)),
            PlaneRef::Construction { feature, placement } => {
                if placement.as_ref().is_some_and(|matrix| !crate::is_placement(matrix)) {
                    return Err(DocError::Invalid("invalid captured construction plane placement".into()));
                }
                // Evaluated already: as it came out.
                if let Some(c) = st.and_then(|st| st.construct.iter().find(|c| c.feature == feature.0))
                    && let crate::construct::ConstructGeom::Plane(pl) = &c.geom
                {
                    return match placement {
                        Some(matrix) => crate::eval::placed_plane(matrix, pl),
                        None => Ok(*pl),
                    };
                }
                match self.feature(feature.0) {
                    Some(Feature { kind: FeatureKind::ConstructionPlane { plane }, component: owner, name, .. }) => {
                        // Not built (suppressed or failed). One on a body's face saved the frame the
                        // face had when the plane was made: where the face is now is not known here.
                        // One that comes later in the timeline than what uses it has not failed: it is
                        // used where it was saved, as designs with a sketch on such a plane need.
                        if st.is_some_and(|st| !self.still_to_come(feature.0, st)) && crate::face_anchor::plane_face_anchor(plane).is_some() {
                            return Err(DocError::Invalid(format!(
                                "construction plane `{name}` is on a face and is not built (suppressed or failed)"
                            )));
                        }
                        let resolved = self.resolve_plane_in(vals, plane, depth + 1, if placement.is_some() { *owner } else { component }, st)?;
                        match placement {
                            Some(matrix) => crate::eval::placed_plane(matrix, &resolved),
                            None => Ok(resolved),
                        }
                    }
                    // A deleted plane is named as it was. A name that could not be resolved when an
                    // older design opened keeps id 0, which no feature has (#1134): the reference
                    // dangles, as it always did.
                    _ => Err(self.deleted_reference(feature.0, "construction plane", "plane").unwrap_or_else(|| {
                        let shown = self.feature(feature.0).map(|f| f.name.clone()).unwrap_or_else(|| feature.to_string());
                        DocError::Unknown(format!("construction plane `{shown}`"))
                    })),
                }
            }
            PlaneRef::Midplane { .. }
            | PlaneRef::TwoEdges { .. }
            | PlaneRef::AxisPoint { .. }
            | PlaneRef::ThreePoints { .. }
            | PlaneRef::BestFit { .. }
            | PlaneRef::Tangent { .. }
            | PlaneRef::AlongPath { .. }
            | PlaneRef::Perpendicular { .. }
            | PlaneRef::SquareToLine { .. }
            | PlaneRef::Sketch { .. }
            | PlaneRef::ThroughPoint { .. } => {
                let st = st.ok_or_else(|| DocError::Invalid("this plane is built from the model: evaluate first".into()))?;
                crate::construct::resolve_geo_plane(&crate::construct::Ctx { doc: self, vals, st, depth, component }, p)
            }
        }
    }

    /// The plane `sketch` lies on, given as `plane`, with the offset it was pasted at. The offset
    /// moves the support of an attachment and the picks are read after it: a point copied with the
    /// sketch has moved already, and moving the attached plane would count its move twice.
    pub fn resolve_sketch_plane_in(
        &self,
        vals: &std::collections::BTreeMap<String, expr::Value>,
        plane: &PlaneRef,
        sketch: &Sketch,
        component: u64,
        st: Option<&crate::ModelState>,
    ) -> Result<Plane> {
        let PlaneRef::Attached { base, attachment } = plane else {
            return crate::project::translated_sketch_plane(self.resolve_plane_in(vals, plane, 0, component, st)?, sketch);
        };
        let support = crate::project::translated_sketch_plane(self.resolve_plane_in(vals, base, 1, component, st)?, sketch)?;
        self.attached_plane(vals, support, attachment, 0, component, st)
    }

    /// `support` with an attachment's picks, offset and rotation applied.
    fn attached_plane(
        &self,
        vals: &std::collections::BTreeMap<String, expr::Value>,
        mut support: Plane,
        attachment: &crate::construct::PlaneAttachment,
        depth: usize,
        component: u64,
        st: Option<&crate::ModelState>,
    ) -> Result<Plane> {
        if attachment.refs().next().is_some() {
            let st = st.ok_or_else(|| DocError::Invalid("this attachment needs the evaluated model".into()))?;
            attachment.align(&crate::construct::Ctx { doc: self, vals, st, depth, component }, &mut support)?;
        }
        attachment.place(vals, support)
    }

    /// Mutable access to a sketch feature's sketch, or an annotation plane's (RFC 0025: a plane's
    /// id is a sketch id to every sketch command).
    pub fn sketch_mut(&mut self, id: u64) -> Result<&mut Sketch> {
        if self.feature(id).is_none() {
            return self.annotations.plane_mut(id).map(|plane| &mut plane.sketch).ok_or_else(|| DocError::Unknown(format!("sketch {id}")));
        }
        match self.feature_mut(id).map(|f| &mut f.kind) {
            Some(FeatureKind::Sketch { sketch, .. }) => Ok(sketch),
            Some(_) => Err(DocError::Invalid(format!("feature {id} is not a sketch"))),
            None => Err(DocError::Unknown(format!("sketch {id}"))),
        }
    }
    pub fn sketch(&self, id: u64) -> Result<&Sketch> {
        match self.feature(id).map(|f| &f.kind) {
            Some(FeatureKind::Sketch { sketch, .. }) => Ok(sketch),
            Some(_) => Err(DocError::Invalid(format!("feature {id} is not a sketch"))),
            None => self.annotations.plane(id).map(|plane| &plane.sketch).ok_or_else(|| DocError::Unknown(format!("sketch {id}"))),
        }
    }

    /// The component sketch `id` belongs to: its feature's, or its annotation plane's; 0 (the
    /// root) for neither.
    pub fn sketch_component(&self, id: u64) -> u64 {
        match self.feature(id) {
            Some(f) => f.component,
            None => self.annotations.plane(id).map_or(0, |plane| plane.component),
        }
    }

    /// The colour sketch `id` was given (#18115), if it is a sketch and has one. Display reads
    /// it from the design, not from the model's solved copy: evaluation leaves the colour out of
    /// the sketch's fingerprint, so the solved copy may still hold the colour it had before.
    pub fn sketch_color(&self, id: u64) -> Option<[u8; 3]> {
        self.sketch(id).ok().and_then(|sketch| sketch.view.color)
    }

    /// Apply parameter values to every dimension in a sketch, to its points placed by parameters
    /// and to its equation curves (in place).
    pub fn apply_dimension_values(&self, vals: &std::collections::BTreeMap<String, expr::Value>, sk: &mut Sketch) -> Result<()> {
        self.apply_point_values(vals, sk)?;
        self.apply_equation_values(vals, sk)?;
        self.apply_pattern_values(vals, sk)?;
        for c in &mut sk.constraints {
            if let (Some(p), false) = (&c.param, c.driven) {
                let kind = if c.kind.is_angle() { Kind::Angle } else { Kind::Length };
                let v = vals.get(p).copied().ok_or_else(|| DocError::Unknown(format!("parameter `{p}`")))?.to_kind(kind)?;
                c.kind.set_value(v);
            }
        }
        for c in &sk.constraints {
            sk.validate(&c.kind)?;
        }
        sk.refresh_pattern_spacings()?;
        self.apply_wire_values(vals, sk)
    }

    /// Apply parameter values to a sketch's 3D dimensions and to its 3D points placed by
    /// expressions (#10608), in place.
    pub fn apply_wire_values(&self, vals: &std::collections::BTreeMap<String, expr::Value>, sk: &mut Sketch) -> Result<()> {
        if sk.wire_constraints.is_empty() {
            return Ok(());
        }
        let mut wires = std::mem::take(&mut sk.wire_constraints);
        let applied = (|| -> Result<()> {
            for c in &mut wires {
                if let (Some(p), false) = (&c.param, c.driven) {
                    let kind = if c.kind.is_angle() { Kind::Angle } else { Kind::Length };
                    let v = vals.get(p).copied().ok_or_else(|| DocError::Unknown(format!("parameter `{p}`")))?.to_kind(kind)?;
                    c.kind.set_value(v);
                }
                if let solidcraft_sketch::WireConstraintKind::Fix { at, exprs: Some(e), .. } = &mut c.kind {
                    let [x, y, z] = e.by_axis();
                    let value = |e: Option<&String>, keep: f64| -> Result<f64> {
                        match e {
                            Some(e) => crate::eval::val(vals, &expr::Expr::new(e.as_str()), Kind::Length),
                            None => Ok(keep),
                        }
                    };
                    *at = cad_values::Vec3::new(value(x, at.x)?, value(y, at.y)?, value(z, at.z)?);
                }
            }
            Ok(())
        })();
        sk.wire_constraints = wires;
        applied?;
        // A driven dimension's value need only be a number: it measures (#10608).
        sk.validate_wire_constraints().map_err(|e| DocError::Invalid(e.to_string()))
    }

    /// Resolve circular Quantity expressions before solving. Rebuilding the copies here also
    /// covers cold document evaluation and configuration changes, without an engine dependency.
    pub fn apply_pattern_quantities(&self, vals: &std::collections::BTreeMap<String, expr::Value>, sk: &mut Sketch) -> Result<()> {
        let counts: Vec<_> = sk
            .patterns
            .iter()
            .filter(|p| !sk.is_closed_group_pattern(&p.id) && !sk.pattern_has_open_seed_group(p))
            .filter_map(|p| p.count_expression.as_ref().map(|e| (p.id.clone(), e)))
            .map(|(id, e)| {
                let n = crate::eval::val(vals, e, Kind::Unitless)?;
                Ok((id, solidcraft_sketch::SketchPattern::circular_quantity(n)?))
            })
            .collect::<Result<_>>()?;
        for (id, count) in counts {
            sk.resize_circular_pattern(&id, count)?;
        }
        Ok(())
    }

    /// Evaluate the retained pattern inputs before solving its associative relations.
    pub fn apply_pattern_values(&self, vals: &std::collections::BTreeMap<String, expr::Value>, sk: &mut Sketch) -> Result<()> {
        use solidcraft_sketch::SketchPatternKind;
        self.apply_pattern_quantities(vals, sk)?;
        let pattern_ids: Vec<String> = sk.patterns.iter().map(|p| p.id.clone()).collect();
        // Updating a pattern keeps its index unless it prunes dependent patterns.
        // Only build an index for the remaining IDs when that happens.
        let mut remapped: Option<std::collections::HashMap<String, usize>> = None;
        for (original, pat_id) in pattern_ids.into_iter().enumerate() {
            let index = match &remapped {
                Some(indices) => {
                    let Some(&index) = indices.get(&pat_id) else { continue };
                    index
                }
                None => original,
            };
            let Some(pattern) = sk.patterns.get(index) else { continue };
            if sk.is_closed_group_pattern(&pattern.id) || sk.pattern_has_open_seed_group(pattern) {
                continue;
            }
            let mut kind = pattern.kind.clone();
            for (key, expression) in &pattern.expressions {
                let unit = match key.as_str() {
                    "count" | "count2" => Kind::Unitless,
                    "spacing" | "spacing2" => Kind::Length,
                    "angle" => Kind::Angle,
                    _ => return Err(DocError::Invalid(format!("unknown sketch pattern input `{key}`"))),
                };
                let value = crate::eval::val(vals, expression, unit).map_err(|e| DocError::Expr(format!("pattern {} `{key}`: {e}", pattern.id)))?;
                let count = || -> Result<usize> {
                    if !(1.0..=500.0).contains(&value) || value.fract() != 0.0 {
                        return Err(DocError::Invalid(format!("pattern `{key}` must be a positive integer from 1 to 500")));
                    }
                    Ok(value as usize)
                };
                match (&mut kind, key.as_str()) {
                    (SketchPatternKind::Circular { count: n, .. } | SketchPatternKind::Rectangular { count: n, .. }, "count") => *n = count()?,
                    (SketchPatternKind::Rectangular { count2, .. }, "count2") => *count2 = count()?,
                    (SketchPatternKind::Rectangular { spacing, .. }, "spacing") => *spacing = value,
                    (SketchPatternKind::Rectangular { spacing2, .. }, "spacing2") => *spacing2 = value,
                    (SketchPatternKind::Circular { angle, .. }, "angle") => *angle = value.to_degrees(),
                    _ => return Err(DocError::Invalid(format!("invalid sketch pattern input `{key}`"))),
                }
            }
            crate::eval::resolve_sketch_pattern_rows(vals, &mut kind, &pattern.expressions)
                .map_err(|e| DocError::Invalid(format!("pattern {}: {e}", pattern.id)))?;
            if kind != pattern.kind {
                let before = sk.patterns.len();
                sk.update_pattern(index, kind)?;
                if sk.patterns.len() != before {
                    remapped = Some(sk.patterns.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect());
                }
            }
        }
        Ok(())
    }

    /// Move the points placed by parameters to where their expressions come to (in place). Such
    /// a point is fixed, so the solve keeps it there. A point's expression may read another
    /// point's coordinate (`p1.x`), so the points are worked out in the order those names
    /// allow (#19232).
    pub fn apply_point_values(&self, vals: &std::collections::BTreeMap<String, expr::Value>, sk: &mut Sketch) -> Result<()> {
        use crate::eval::val_with;
        use crate::point_expr;
        let placed: Vec<usize> = sk.points.iter().enumerate().filter_map(|(i, p)| p.exprs.as_ref().map(|_| i)).collect();
        if placed.is_empty() {
            return Ok(());
        }
        // The points each point's expressions read: a point waits for them.
        let names: Vec<Vec<String>> = placed.iter().map(|&i| point_expr::reads(sk, i)).collect();
        let order = point_expr::order(&placed, &names, sk)?;
        for i in order {
            let (id, exprs, start) = match sk.points.get(i) {
                Some(p) => (p.id.clone(), p.exprs.as_deref().map(|e| (e.x.clone(), e.y.clone())), p.pos),
                None => continue,
            };
            let Some((ex, ey)) = exprs else { continue };
            let (x, y) = {
                let members = |point: &str, member: &str| point_expr::coordinate(sk, point, member);
                let x = match &ex {
                    Some(e) => val_with(vals, e, Kind::Length, Some(&members)).map_err(|error| DocError::Expr(format!("point {} X: {error}", id)))?,
                    None => start.x,
                };
                let y = match &ey {
                    Some(e) => val_with(vals, e, Kind::Length, Some(&members)).map_err(|error| DocError::Expr(format!("point {} Y: {error}", id)))?,
                    None => start.y,
                };
                (x, y)
            };
            let pos = Vec2::new(x, y);
            if !(pos.is_finite() && pos.x.abs() < solidcraft_sketch::MAX_COORD && pos.y.abs() < solidcraft_sketch::MAX_COORD) {
                return Err(DocError::Invalid(format!("point {} is placed out of range", id)));
            }
            sk.points[i].pos = pos;
            sk.points[i].fixed = true;
        }
        Ok(())
    }

    /// Evaluate the numbers, words and font families of sketch texts before the link refresh
    /// rebuilds their outlines. Literal values stay as typed.
    pub fn apply_text_values(&self, vals: &std::collections::BTreeMap<String, expr::Value>, sk: &mut Sketch) -> Result<()> {
        use crate::eval::val;
        let grouped: std::collections::HashSet<String> =
            sk.groups.iter().filter(|b| !b.is_open()).flat_map(|b| b.texts.iter().map(|t| t.link.clone())).collect();
        // The sketch editor uses the valid results even when model evaluation reports an error.
        let mut font_error = None;
        for link in &mut sk.links {
            let held_pose = grouped.contains(link.id.as_str());
            let solidcraft_sketch::LinkSource::Text { text, at, height, angle, font, style, exprs, .. } = &mut link.source else { continue };
            // Validate before changing any of this label's values. An invalid value or missing
            // parameter keeps the last good source without blocking the remaining labels; an
            // uninstalled family still updates `font` so the link refresh keeps outlines and warns.
            let family = match exprs.font.as_deref().map(|name| self.text_font(name, vals)).transpose() {
                Ok(family) => family,
                Err(error) => {
                    font_error.get_or_insert(error);
                    continue;
                }
            };
            let number = |e: &Option<String>, kind: Kind, what: &str| -> Result<Option<f64>> {
                match e {
                    None => Ok(None),
                    Some(e) => val(vals, e, kind).map(Some).map_err(|error| DocError::Expr(format!("{what}: {error}"))),
                }
            };
            if !held_pose {
                if let Some(v) = number(&exprs.x, Kind::Length, "text X")? {
                    at.x = v;
                }
                if let Some(v) = number(&exprs.y, Kind::Length, "text Y")? {
                    at.y = v;
                }
                if let Some(v) = number(&exprs.height, Kind::Length, "text height")? {
                    *height = v;
                }
                if let Some(v) = number(&exprs.angle, Kind::Angle, "text angle")? {
                    *angle = v;
                }
                if exprs.height.is_some() && !(*height > 1e-6 && *height < 1e5) {
                    let why = if *height >= 1e5 { "a text's height must be less than 100000 mm" } else { "a text's height must be positive" };
                    return Err(DocError::Invalid(why.into()));
                }
                if let Some(v) = number(&exprs.letter_spacing, Kind::Length, "text letter spacing")? {
                    style.letter_spacing = v;
                }
                if exprs.letter_spacing.is_some() && !style.letter_spacing.is_finite() {
                    return Err(DocError::Invalid("a text's letter spacing must be a finite length".into()));
                }
                if let Some(v) = number(&exprs.width, Kind::Length, "text width")? {
                    style.width = v;
                }
                if exprs.width.is_some() && !(0.0..=solidcraft_sketch::MAX_BOX_WIDTH).contains(&style.width) {
                    let most = solidcraft_sketch::MAX_BOX_WIDTH;
                    return Err(DocError::Invalid(format!("a text's width must be positive and at most {most} mm, or 0 for none")));
                }
            }
            if let Some(v) = number(&exprs.line_spacing, Kind::Unitless, "text line spacing")? {
                style.line_spacing = v;
            }
            if exprs.line_spacing.is_some() && !(style.line_spacing.is_finite() && style.line_spacing > 0.0) {
                return Err(DocError::Invalid("a text's line spacing must be a positive factor".into()));
            }
            if let Some(e) = &exprs.text {
                let words = self.eval_words(e, vals).map_err(|error| DocError::Expr(format!("text: {error}")))?;
                let words = solidcraft_sketch::clean_text(&words);
                if words.trim().is_empty() || words.chars().count() > solidcraft_sketch::MAX_TEXT_CHARS {
                    return Err(DocError::Invalid(format!("text: `{e}` gives no words, or too many")));
                }
                *text = words;
            }
            if let Some(family) = family {
                *font = Some(family);
            }
        }
        font_error.map_or(Ok(()), Err)
    }

    /// Apply parameter values to a sketch's dimensions and solve it. `stored` are the values
    /// its geometry is solved for (the stored sketch's): what the solve cannot reach in one
    /// jump it reaches by stepping the changed values from there, and an edit that would turn
    /// the sketch over is refused. Offsets whose sources moved are refreshed and solved again:
    /// from the stored state again after a refused or failed first solve (the geometry is still
    /// the stored one), from the solved one otherwise.
    ///
    /// `moved_from`: the stored sketch, when `sk` is that sketch with its links refreshed. A
    /// link's points are where their source is now; the sides and turns the solve keeps are
    /// those of the stored state ([`Sketch::positions_in`]), not the ones read beside a line
    /// that has moved past a point. Where the links moved so far that the solve fails or turns
    /// part of the sketch over, they are walked there in steps
    /// ([`solidcraft_sketch::solve_after_link_move`]).
    pub fn solve_sketch(
        &self,
        vals: &std::collections::BTreeMap<String, expr::Value>,
        sk: &mut Sketch,
        stored: &solidcraft_sketch::DrivingValues,
        moved_from: Option<&Sketch>,
    ) -> Result<solidcraft_sketch::SolveReport> {
        self.solve_sketch_with_analysis(vals, sk, stored, moved_from, solidcraft_sketch::Analysis::Full)
    }

    /// Take out of sketch `id`'s 3D report the freedoms of its motion traces' curves (#10608):
    /// the motion places them and they take no 3D constraints, so they are no freedoms to show.
    pub fn discount_traces(&self, id: u64, sk: &Sketch, report: &mut solidcraft_sketch::SolveReport) {
        let Some(w) = report.wires.as_mut() else { return };
        let fits: usize = self
            .assembly
            .traces
            .iter()
            .filter(|t| t.sketch == id)
            .filter_map(|t| sk.wires.iter().find(|w| w.id == t.wire && w.link.is_none()))
            .map(|w| w.fit.len())
            .sum();
        w.dof = w.dof.saturating_sub(fits.saturating_mul(3));
    }

    /// [`Self::solve_sketch`] with the diagnostics needed by an internal edit. Parameter
    /// application, continuation and offset refreshes run regardless of the requested level.
    /// Model evaluation uses `solve_sketch` so its published report always has full diagnostics.
    pub fn solve_sketch_with_analysis(
        &self,
        vals: &std::collections::BTreeMap<String, expr::Value>,
        sk: &mut Sketch,
        stored: &solidcraft_sketch::DrivingValues,
        moved_from: Option<&Sketch>,
        analysis: solidcraft_sketch::Analysis,
    ) -> Result<solidcraft_sketch::SolveReport> {
        // Where links moved the lines already, the labels still stand beside where they were.
        let labels = solidcraft_sketch::angle_labels(moved_from.unwrap_or(sk));
        // The solve stops with the evaluation it runs for: the app's Cancel, a design that closed.
        let report = match solidcraft_kernel::stop_token() {
            Some(token) => solidcraft_sketch::cancel::within(&token, || self.solve_sketch_settled(vals, sk, stored, moved_from, analysis)),
            None => self.solve_sketch_settled(vals, sk, stored, moved_from, analysis),
        }?;
        solidcraft_sketch::keep_angle_labels(sk, &labels);
        Ok(report)
    }

    /// The solve, then again while the sketch's dimensions that use its own driven dimensions
    /// change what those measure (#11138).
    fn solve_sketch_settled(
        &self,
        vals: &std::collections::BTreeMap<String, expr::Value>,
        sk: &mut Sketch,
        stored: &solidcraft_sketch::DrivingValues,
        moved_from: Option<&Sketch>,
        analysis: solidcraft_sketch::Analysis,
    ) -> Result<solidcraft_sketch::SolveReport> {
        let readings = solidcraft_sketch::DrivenReadings::of(sk);
        let report = self.solve_sketch_once(vals, sk, stored, moved_from, analysis)?;
        self.settle_own_driven(vals, sk, &readings, report, analysis)
    }

    /// One solve of [`Self::solve_sketch_with_analysis`], with the values in `vals`.
    pub(crate) fn solve_sketch_once(
        &self,
        vals: &std::collections::BTreeMap<String, expr::Value>,
        sk: &mut Sketch,
        stored: &solidcraft_sketch::DrivingValues,
        moved_from: Option<&Sketch>,
        analysis: solidcraft_sketch::Analysis,
    ) -> Result<solidcraft_sketch::SolveReport> {
        self.apply_dimension_values(vals, sk)?;
        // A text built anew since it was stored (an expression gave it other words) has other
        // outline entities: the stored sketch is taken with this sketch's, so the points still
        // pair up for the side checks and the walk below.
        let paired = moved_from.and_then(|from| sk.stored_with_rebuilt_texts(from));
        let moved_from = paired.as_ref().or(moved_from);
        let was = |sk: &Sketch| moved_from.and_then(|from| sk.positions_in(from));
        let offsets = !sk.offsets.is_empty() || !sk.freeform_offsets.is_empty() || !sk.freeform_chain_offsets.is_empty();
        // Offsets always require another solve after refresh. Only that last report is
        // published; the first report only decides which state the second solve starts from.
        let first_analysis = if offsets { solidcraft_sketch::Analysis::StatusOnly } else { analysis };
        // A linked or fixed point is not where the stored sketch has it, or a linked circle's
        // radius is not the stored one (a projected face border grew or shrank about a centre
        // that stays put: the walk steps such radii too).
        let given_moved = moved_from.is_some_and(|from| {
            sk.points.iter().zip(&from.points).any(|(p, q)| (p.fixed || p.link.is_some()) && p.id == q.id && p.pos != q.pos)
                || sk.curves.iter().zip(&from.curves).any(|(c, s)| c.link.is_some() && c.id == s.id && linked_radius(c) != linked_radius(s))
        });
        let mut readings = solidcraft_sketch::DrivenReadings::of(sk);
        let before = offsets.then(|| sk.clone());
        let mut report = solidcraft_sketch::solve_after_edit_with_analysis(sk, stored, was(sk).as_deref(), first_analysis);
        // Links that moved far (a large change of a size upstream): when the jump fails, or
        // lands on the mirror image of a side or turn the stored sketch has, or turns a line
        // parallel or square to another end for end, walked there in steps; a side or turn the
        // walk cannot avoid either is reported as one. A sense is not: the links may run its
        // line through zero length, which turns it end for end as the only solution.
        if let Some(from) = moved_from.filter(|_| given_moved) {
            let flips = if report.ok() { solidcraft_sketch::flips_from_stored(sk, from) } else { Vec::new() };
            if !report.keeps_orientation() || !flips.is_empty() {
                match solidcraft_sketch::solve_after_link_move(sk, from, stored, first_analysis) {
                    Some(walked) => report = walked,
                    None => {
                        let sides = if flips.is_empty() { Vec::new() } else { solidcraft_sketch::side_flips_from_stored(sk, from) };
                        for id in sides {
                            if !report.failing.contains(&id) {
                                report.failing.push(id.clone());
                            }
                            if !report.folded.contains(&id) {
                                report.folded.push(id);
                            }
                        }
                    }
                }
            }
        }
        if offsets {
            // The solve so far is not published: what the driven angles read there says nothing
            // about how the next one reads them. The refresh may renumber the curves they name.
            readings.restore_angles(sk);
            // Source dimensions may have moved curves during the solve.
            sk.refresh_offsets()?;
            readings.take(sk);
            report = if report.ok() {
                // This solve starts from the first one's result and compares nothing with the
                // stored state: a smooth joint the first one doubled back is still a refusal
                // where it stays so with the offsets in place (#39654).
                let folded = report.folded;
                let mut again = solidcraft_sketch::solve_with(sk, &solidcraft_sketch::Hold::default(), None, analysis, None);
                if again.ok()
                    && !folded.is_empty()
                    && let Some(before) = &before
                {
                    for id in solidcraft_sketch::joints_doubled_back(before, sk).into_iter().filter(|id| folded.contains(id)) {
                        if !again.failing.contains(&id) {
                            again.failing.push(id.clone());
                        }
                        if !again.folded.contains(&id) {
                            again.folded.push(id);
                        }
                    }
                }
                again
            } else {
                solidcraft_sketch::solve_after_edit_with_analysis(sk, stored, was(sk).as_deref(), analysis)
            };
            // An attachment to the old offset can prevent the source from moving at all.
            // Retry from a source-only seed, adopting it only if every constraint still holds.
            if !report.ok() && report.oversized.is_none() {
                let mut retry = sk.clone();
                readings.restore_angles(&mut retry);
                if let Some(retried) = retry.solve_after_offset_edit(stored, was(sk).as_deref(), analysis) {
                    *sk = retry;
                    report = retried;
                }
            }
        }
        // The 3D constraints (#10608), reported apart: the planar report is the planar sketch's,
        // which planar edits compare their freedoms and conflicts with.
        if sk.wires.iter().any(|w| w.link.is_none() && !w.fit.is_empty()) {
            report.wires = Some(sk.solve_wires_with(None, analysis != solidcraft_sketch::Analysis::StatusOnly));
        }
        Ok(report)
    }
}

/// A circle's or ellipse's radius, which a linked one keeps as a constant (other curves: none).
fn linked_radius(c: &solidcraft_sketch::Curve) -> Option<f64> {
    match c.kind {
        solidcraft_sketch::CurveKind::Circle { r, .. } | solidcraft_sketch::CurveKind::Ellipse { r, .. } => Some(r),
        _ => None,
    }
}

/// The seeds of a joined copy have different materials, so it has none of theirs.
struct SeedsDisagree;

pub(crate) enum CopyMaterialSources<'a> {
    None,
    Single(&'a str),
    Unanimous(&'a [BodyName]),
}

/// Where [`BodyCreators::copy_material_sources`] finds the feature that created a body: the
/// last active one whose `body_names` holds it, with the body's first slot there. One lookup
/// searches the timeline from its end ([`BodyCreators::search`]); resolving the material of
/// every body indexes it once instead ([`BodyCreators::indexed`]), as searching it for each
/// body and each seed it was copied from grew with the bodies times the timeline.
pub(crate) struct BodyCreators<'a> {
    features: &'a [Feature],
    /// How many of `features` are before the marker, where a body is looked for among those behind it
    /// and the suppressed ones too, after the active ones ([`BodyCreators::with_inactive`]).
    inactive_from: Option<usize>,
    /// [`Document::copied_bodies`].
    copied_bodies: &'a std::collections::BTreeMap<u64, Vec<String>>,
    has_occurrences: bool,
    /// The index, built on the first lookup; `None` searches the timeline for each lookup.
    index: Option<std::cell::OnceCell<std::collections::HashMap<&'a str, (&'a Feature, usize)>>>,
    /// The active features by id, for [`Self::step`]; built and used as `index` is.
    steps: std::cell::OnceCell<std::collections::HashMap<u64, &'a Feature>>,
}

impl<'a> BodyCreators<'a> {
    /// For a single lookup: the timeline is searched.
    pub(crate) fn search(doc: &'a Document) -> Self {
        BodyCreators {
            features: doc.lineage_features(),
            inactive_from: None,
            copied_bodies: &doc.copied_bodies,
            has_occurrences: !doc.occurrences.is_empty(),
            index: None,
            steps: std::cell::OnceCell::new(),
        }
    }

    /// The active feature `id`.
    pub(crate) fn step(&self, id: u64) -> Option<&'a Feature> {
        if self.index.is_none() {
            return self.features.iter().find(|f| f.id == id);
        }
        self.steps.get_or_init(|| self.features.iter().map(|f| (f.id, f)).collect()).get(&id).copied()
    }

    /// For many lookups: the timeline is indexed on the first one.
    pub(crate) fn indexed(doc: &'a Document) -> Self {
        BodyCreators { index: Some(std::cell::OnceCell::new()), ..Self::search(doc) }
    }

    /// As [`BodyCreators::indexed`], with the bodies that suppressed and rolled back features would
    /// make. A name an active feature holds is still that one's.
    fn with_inactive(doc: &'a Document) -> Self {
        BodyCreators { features: &doc.features[..], inactive_from: Some(doc.lineage_features().len()), ..Self::indexed(doc) }
    }

    /// The last active feature whose `body_names` holds `body`, and the first slot it has there.
    ///
    /// The index walks the features from the last one back and keeps the first slot each name
    /// is seen at, so a name maps to the last active feature that holds it and to its first
    /// slot in that feature: what the search, which stops at that feature and at that slot,
    /// returns. Names are compared exactly, as the search compares them.
    pub(crate) fn find(&self, body: &str) -> Option<(&'a Feature, usize)> {
        let features = self.features;
        let Some(index) = &self.index else {
            return features.iter().rev().filter(|f| !f.suppressed).find_map(|f| {
                let slot = f.body_names.iter().position(|n| {
                    #[cfg(test)]
                    crate::tests::copy_lineage::count(|c| c.compared += 1);
                    n == body
                })?;
                Some((f, slot))
            });
        };
        let index = index.get_or_init(|| {
            #[cfg(test)]
            crate::tests::copy_lineage::count(|c| c.indexes += 1);
            let mut map = std::collections::HashMap::new();
            let (active, behind) = features.split_at(self.inactive_from.unwrap_or(features.len()));
            let off = behind.iter().rev().chain(active.iter().rev().filter(|f| f.suppressed)).filter(|_| self.inactive_from.is_some());
            for f in active.iter().rev().filter(|f| !f.suppressed).chain(off) {
                for (slot, name) in f.body_names.iter().enumerate() {
                    #[cfg(test)]
                    crate::tests::copy_lineage::count(|c| c.indexed += 1);
                    map.entry(name.as_str()).or_insert((f, slot));
                }
            }
            map
        });
        index.get(body).copied()
    }

    /// The copy-lineage source(s) of `body` from the active feature that created it
    /// (`Pattern`, `Mirror`, or `Move` with `copy: true`).
    ///
    /// A multi-seed `Pattern` with `join: true` (or `Mirror` with `combine: true`) splits
    /// disconnected `lumps()` without a fixed per-seed slot layout in `body_names`; unmerged
    /// lumps resolve unanimously when every seed carries the same material.
    pub(crate) fn copy_material_sources(&self, body: &str) -> CopyMaterialSources<'a> {
        if body.is_empty() {
            return CopyMaterialSources::None;
        }
        let Some((f, idx)) = self.find(body) else {
            return CopyMaterialSources::None;
        };
        let sources = match &f.kind {
            FeatureKind::Pattern { bodies, components, occurrences, join, .. }
                if !bodies.is_empty() && components.is_empty() && occurrences.is_empty() =>
            {
                if bodies.len() == 1 {
                    (bodies[0].0.as_str() != body).then_some(CopyMaterialSources::Single(bodies[0].0.as_str()))
                } else if *join {
                    (!bodies.iter().any(|b| b.0.as_str() == body)).then_some(CopyMaterialSources::Unanimous(bodies.as_slice()))
                } else if f.body_names.len().is_multiple_of(bodies.len()) {
                    let per = f.body_names.len() / bodies.len();
                    bodies.get(idx / per).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                } else {
                    None
                }
            }
            FeatureKind::Mirror { bodies, combine, .. } if !bodies.is_empty() => {
                if !*combine {
                    bodies.get(idx).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                } else if bodies.len() == 1 {
                    (bodies[0].0.as_str() != body).then_some(CopyMaterialSources::Single(bodies[0].0.as_str()))
                } else {
                    (!bodies.iter().any(|b| b.0.as_str() == body)).then_some(CopyMaterialSources::Unanimous(bodies.as_slice()))
                }
            }
            FeatureKind::Move { bodies, body_features, copy: true, .. } if !bodies.is_empty() || !body_features.is_empty() => {
                if body_features.is_empty() {
                    bodies.get(idx).map(|b| b.0.as_str()).filter(|s| *s != body).map(CopyMaterialSources::Single)
                } else {
                    let seed = match self.copied_bodies.get(&f.id) {
                        Some(copied) => copied.get(idx).map(String::as_str),
                        // Not evaluated: what the timeline tells holds only while it has a source for
                        // each copy. A body it misses would shift the ones after it.
                        None => {
                            let seeds =
                                |all_on| self.move_copy_seeds(f.id, bodies, body_features, all_on).filter(|seeds| seeds.len() == f.body_names.len());
                            // A copy of what a suppressed feature makes is found with that feature on.
                            seeds(false).or_else(|| self.inactive_from.and_then(|_| seeds(true))).and_then(|seeds| seeds.get(idx).copied())
                        }
                    };
                    seed.filter(|s| *s != body).map(CopyMaterialSources::Single)
                }
            }
            FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. } if f.repeats_features() => {
                let seed = match self.copied_bodies.get(&f.id) {
                    Some(copied) => copied.get(idx).map(String::as_str).filter(|s| !s.is_empty()),
                    None => self.only_body_of(features),
                };
                seed.filter(|s| *s != body).map(CopyMaterialSources::Single)
            }
            _ => None,
        };
        sources.unwrap_or(CopyMaterialSources::None)
    }

    /// The body `features` made, when the timeline has one body for all of them: what each body a
    /// Pattern or Mirror made from them is a copy of, for a design no evaluation has told it for
    /// ([`Document::copied_bodies`]). With more than one, the timeline does not tell which copy is of
    /// which, so none is given rather than another's.
    fn only_body_of(&self, features: &[FeatureId]) -> Option<&'a str> {
        // A copier that is off made its copies when what is off now may have been on.
        let counts = |g: &Feature| self.inactive_from.is_some() || !g.suppressed;
        let listed = self.features.iter().filter(|g| counts(g) && features.iter().any(|id| id.0 == g.id));
        let mut made = listed.flat_map(|g| g.body_names.iter().chain(&g.kept_names)).map(String::as_str).filter(|name| !name.is_empty());
        let first = made.next()?;
        made.next().is_none().then_some(first)
    }

    /// What the timeline tells of the bodies a `Move` copy that references `body_features` copied, for a
    /// design no evaluation has noted them for ([`Document::copied_bodies`]). It misses the bodies a
    /// join or cut only changed, and the pieces a join left apart.
    ///
    /// The names are in the order of `resolve_body_inputs`, so each copy has its source body's material even
    /// when an earlier static or feature seed is suppressed, removed, or consumed. Returns `None`
    /// if an explicit seed might come from a placed occurrence whose liveness cannot be proven
    /// from `self.features` alone, preventing misaligned material inheritance.
    ///
    /// With `all_on`, the bodies of suppressed features are there too, and no suppressed feature takes a body
    /// away: a Remove that was off when the copies were made would leave the next body in place of the one that was
    /// copied. One that was on only makes the list longer than the copies, and then none is taken.
    fn move_copy_seeds(&self, move_id: u64, bodies: &'a [BodyName], body_features: &'a [FeatureId], all_on: bool) -> Option<Vec<&'a str>> {
        let mut live: Vec<&'a str> = Vec::new();
        let mut ever_seen: Vec<&'a str> = Vec::new();
        let mut feature_bodies: std::collections::HashMap<u64, Vec<&'a str>> = std::collections::HashMap::new();
        let resolve = |live: &[&'a str],
                       ever_seen: &[&'a str],
                       feature_bodies: &std::collections::HashMap<u64, Vec<&'a str>>,
                       explicit: &'a [BodyName],
                       features: &'a [FeatureId],
                       strict_unknown: bool|
         -> Option<Vec<&'a str>> {
            let mut out = Vec::with_capacity(explicit.len() + features.len());
            for b in explicit {
                let name = b.0.as_str();
                if live.contains(&name) {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                } else if strict_unknown && self.has_occurrences && !ever_seen.contains(&name) {
                    return None;
                }
            }
            for id in features {
                if let Some(names) = feature_bodies.get(&id.0) {
                    // Emit in `live` (model) order, matching `ModelState::feature_body_names`.
                    for &name in live {
                        if names.contains(&name) && !out.contains(&name) {
                            out.push(name);
                        }
                    }
                }
            }
            Some(out)
        };
        for g in self.features.iter().take_while(|g| g.id != move_id) {
            for name in g.body_names.iter().chain(&g.kept_names) {
                let s = name.as_str();
                if !s.is_empty() && !ever_seen.contains(&s) {
                    ever_seen.push(s);
                }
            }
            if g.suppressed && !all_on {
                continue;
            }
            match &g.kind {
                _ if g.suppressed => {}
                FeatureKind::Remove { bodies, body_features } => {
                    let gone = resolve(&live, &ever_seen, &feature_bodies, bodies, body_features, false).unwrap_or_default();
                    live.retain(|n| !gone.contains(n));
                }
                FeatureKind::Combine { target, tools, tool_features, keep_tools: false, .. } => {
                    let gone = resolve(&live, &ever_seen, &feature_bodies, tools, tool_features, false).unwrap_or_default();
                    live.retain(|n| *n == target.0.as_str() || !gone.contains(n));
                }
                FeatureKind::BoundaryFill { tools, tool_features, remove_tools: true, .. } => {
                    let gone = resolve(&live, &ever_seen, &feature_bodies, tools, tool_features, false).unwrap_or_default();
                    live.retain(|n| !gone.contains(n));
                }
                _ => {}
            }
            let mut owned: Vec<&'a str> = Vec::new();
            for name in g.body_names.iter().chain(&g.kept_names) {
                let s = name.as_str();
                if s.is_empty() {
                    continue;
                }
                if !live.contains(&s) {
                    live.push(s);
                }
                if !owned.contains(&s) {
                    owned.push(s);
                }
            }
            match &g.kind {
                FeatureKind::Combine { target, .. } => {
                    let s = target.0.as_str();
                    if live.contains(&s) && !owned.contains(&s) {
                        owned.push(s);
                    }
                }
                FeatureKind::Split { body, .. } => {
                    let s = body.0.as_str();
                    if live.contains(&s) && !owned.contains(&s) {
                        owned.push(s);
                    }
                }
                FeatureKind::Move { bodies, body_features, copy: false, .. }
                | FeatureKind::Scale { bodies, body_features, .. }
                | FeatureKind::Align { bodies, body_features, .. }
                    if owned.is_empty() =>
                {
                    owned = resolve(&live, &ever_seen, &feature_bodies, bodies, body_features, false).unwrap_or_default();
                }
                FeatureKind::Fillet { body: Some(b), .. }
                | FeatureKind::Chamfer { body: Some(b), .. }
                | FeatureKind::Shell { body: Some(b), .. }
                | FeatureKind::Draft { body: Some(b), .. }
                | FeatureKind::OffsetFace { body: Some(b), .. }
                | FeatureKind::SheetPerforate { body: Some(b), .. }
                    if owned.is_empty() =>
                {
                    let s = b.0.as_str();
                    if live.contains(&s) {
                        owned.push(s);
                    }
                }
                _ => {}
            }
            if !owned.is_empty() {
                feature_bodies.insert(g.id, owned);
            }
        }
        resolve(&live, &ever_seen, &feature_bodies, bodies, body_features, true)
    }

    /// The feature that made `body` as a copy of a body picked at a placement (a body pattern or a
    /// mirror whose `placements` give that body a non-empty occurrence path), the seed's name and
    /// that path. `None` for any other body, and for copies a pattern joins or a mirror combines,
    /// which have no single seed.
    pub(crate) fn placed_copy_source(&self, body: &str) -> Option<(&'a Feature, &'a str, &'a [u64])> {
        let (f, idx) = self.find(body)?;
        let (bodies, placements, i) = match &f.kind {
            FeatureKind::Pattern { bodies, placements, components, occurrences, join: false, .. }
                if !bodies.is_empty() && components.is_empty() && occurrences.is_empty() =>
            {
                let per = f.body_names.len() / bodies.len();
                if per == 0 || !f.body_names.len().is_multiple_of(bodies.len()) {
                    return None;
                }
                (bodies, placements, idx / per)
            }
            FeatureKind::Mirror { bodies, placements, combine: false, .. } => (bodies, placements, idx),
            _ => return None,
        };
        let seed = bodies.get(i)?.0.as_str();
        let path = placements.get(i).filter(|path| !path.is_empty())?;
        (seed != body).then_some((f, seed, path.as_slice()))
    }
}

/// The built-in material library: (name, density), and each material's colour.
#[path = "../embedded/assets/materials/library.rs"]
mod materials;
pub use materials::{DEFAULT_DENSITY, DEFAULT_MATERIAL, MATERIALS};

/// A physical material defined in a design (`material.create`): its name, its density and,
/// optionally, the look it gives bodies without an appearance of their own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserMaterial {
    pub name: String,
    /// Density (g/cm³).
    pub density: f64,
    /// The library entry it was copied from, when a command copied it from one (`library.entry.status`).
    #[serde(default, deserialize_with = "crate::library_origin::read", skip_serializing_if = "crate::library_origin::unsaved")]
    pub origin: Option<crate::library_origin::LibraryOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<crate::appearance::Look>,
    /// Candidate engineering data; independent of assigned mass density and optics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_card: Option<crate::physical_material::ValidatedCard>,
}

/// How a material touches others in a simulation (`material.contact`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ContactProperties {
    /// The friction coefficient before sliding starts.
    pub static_friction: f64,
    /// The friction coefficient while sliding.
    pub dynamic_friction: f64,
    /// The share of the approach speed a bounce keeps, 0 to 1.
    #[serde(default)]
    pub restitution: f64,
}

impl ContactProperties {
    /// The largest friction coefficient one can hold.
    pub const MAX_FRICTION: f64 = 100.0;

    /// Whether these are numbers a command accepts, unlike what a hand-edited file could hold.
    pub fn is_sane(&self) -> bool {
        let friction = |f: f64| f.is_finite() && (0.0..=Self::MAX_FRICTION).contains(&f);
        friction(self.static_friction) && friction(self.dynamic_friction) && (0.0..=1.0).contains(&self.restitution)
    }
}

/// Bound design-owned definitions consistently in commands and normal file loading.
pub const MAX_USER_MATERIALS: usize = 1000;

/// Largest density a material may have (g/cm³); the densest elements are about 22.6.
pub const MAX_DENSITY: f64 = 1000.0;

/// A density a material can have: finite, above zero and at most [`MAX_DENSITY`] g/cm³.
pub fn valid_density(d: f64) -> bool {
    d.is_finite() && d > 0.0 && d <= MAX_DENSITY
}

/// Density of a built-in physical material (g/cm³).
pub fn material_density(name: &str) -> Option<f64> {
    MATERIALS.iter().find(|(n, ..)| n.eq_ignore_ascii_case(name.trim())).map(|(_, d, _)| *d)
}

/// How a textual reference matches a feature name: ASCII case does not matter.
pub fn same_feature_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}
