//! Contracts and the analysis reply for Midsurface (`surface.midsurface`,
//! `surface.midsurface_analyze`) in `cmd/surface.rs` (#11439). `surface.midsurface` replies with
//! the plain feature reply, [`super::features::FeatureResult`], whose `warning` says what the
//! sheets leave out; `surface.midsurface_analyze` replies with [`MidsurfaceAnalysis`].
//!
//! Whether the body exists, the points lie on its faces, two faces pair, and the expressions
//! evaluate are the handler's to check.

use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::types::{FeatureCommon, LengthExpr, Point3, feature_common};

/// The handler's message for `body` when it isn't text.
fn body<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom(whole("`body` is required"))),
    }
}

/// Make the mid-surfaces of a thin-walled solid: for each pair of faces that face each other
/// across material (flat walls; drafted walls, two planes tilted apart by up to 10 degrees, whose
/// surface is the plane bisecting them; round walls; and freeform walls, two faces of any kind one
/// the other's offset, within `tolerance`), the surface halfway between them, joined where flat and
/// round walls meet (a freeform wall's sheet keeps its own edges: see `joints`), holes through
/// both faces carried. Without `pairs`, the pairs the analysis is sure
/// of are built (see `surface.midsurface_analyze`); pairs that need a decision are left out unless
/// `include_review_pairs`. The feature stores the pairs chosen, including a chosen round pair that
/// is not built yet (its `warning` names it on every rebuild, and an edit that makes its two faces
/// cover the same part of the wall builds it): a rebuild chooses no other pairs, and checks the
/// stored ones again (a pair that no longer faces across a wall within the thickness limits makes
/// the rebuild fail). The reply's `warning` lists what is not covered. A new body: with `stitch`
/// one, a solid where the sewn sheets close up and otherwise a surface body; without it a surface
/// body per sheet, or per piece of a sheet a joint cut in pieces. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MidsurfaceParams {
    /// The solid, by name.
    #[serde(deserialize_with = "body")]
    pub body: String,
    /// The thickest wall to pair across. A wall is taken when its thickness (a drafted wall's
    /// thickest section, two faces tilted apart) is no more than this plus the analysis's
    /// tolerance (about a millionth of the body's size), so a wall reported a hair over it can
    /// still be taken. Default: the analysis's suggestion (the thickest confident
    /// wall thickness found, half as much again, below the next one).
    #[serde(default)]
    pub max_thickness: Option<LengthExpr>,
    /// The thinnest wall to pair across. A wall is taken when its thickness (a drafted wall's
    /// thinnest section) is no less than this less the analysis's tolerance. Default: 0.
    #[serde(default)]
    pub min_thickness: Option<LengthExpr>,
    /// Walls whose span is less than this many times their thickness (a drafted wall's thickest)
    /// need a decision (chunky, not shell-like). Default: 5. With `pairs`, it only decides which of the pairs not chosen
    /// the `warning` says need a decision.
    #[serde(default)]
    pub min_aspect: Option<f64>,
    /// The pairs to build, each two points `[[x,y,z], [x,y,z]]`, one on each face (as
    /// `surface.midsurface_analyze` lists them), 1 to 10,000 of them. Default: the confident
    /// pairs.
    #[serde(default)]
    #[schemars(length(min = 1, max = 10000))]
    pub pairs: Option<Vec<[Point3; 2]>>,
    /// Points on faces whose pairs are not built, 10,000 at most. Default: none.
    #[serde(default)]
    #[schemars(length(max = 10000))]
    pub exclude: Option<Vec<Point3>>,
    /// Pairs not to build, given as in `pairs`, 10,000 at most. With `steps: one_level` they also
    /// stay out of the sheet that runs through their wall: the way to leave one thickness out of it
    /// that has its flat side in common with the others. An edit of a feature that is on one level
    /// already keeps out what it was made without, unless `pairs` names it. Default: none.
    #[serde(default)]
    #[schemars(length(max = 10000))]
    pub exclude_pairs: Option<Vec<[Point3; 2]>>,
    /// Also build the pairs that need a decision (chunky, partial, competing, blocked). A round
    /// wall whose two faces do not cover the same part of the wall (partial, or an opening in one
    /// face only) is not built even then: the reply's `warning` names its faces. Default: false.
    /// Ignored with `pairs`.
    #[serde(default)]
    pub include_review_pairs: Option<bool>,
    /// Carry holes through both faces into the sheets. Default: true. A round wall's holes cannot
    /// be filled yet: false with a built round pair that has holes refuses the build, whatever
    /// their size; keep the holes, or leave that pair out (`exclude`).
    #[serde(default)]
    pub carry_holes: Option<bool>,
    /// Fill holes no wider than this. Default: 0 (keep all). Any size above 0 with a built round
    /// pair that has holes refuses the build, even when every hole is wider: keep all holes, or
    /// leave that pair out (`exclude`).
    #[serde(default)]
    pub suppress_holes_below: Option<LengthExpr>,
    /// Keep the solid. Default: true.
    #[serde(default)]
    pub keep_original: Option<bool>,
    /// Sew the sheets where they meet into one body (edges where three sheets meet stay open): a
    /// solid where the sewn sheets close up, as a sealed hollow box's six walls do, otherwise a
    /// surface body. False: a surface body per sheet, and one per piece of a sheet that a joint
    /// cut in pieces across a carried hole. Default: true.
    #[serde(default)]
    pub stitch: Option<bool>,
    /// Default true: two sheets that run on into each other across a seam a third ends on are joined
    /// there, so they face the same way whatever the order they come in. False: sewn in that order,
    /// as features saved before it keep.
    #[serde(default)]
    pub faces_one_way: Option<bool>,
    /// How far the sheet of a freeform wall may lie from the wall's true mid-surface (the centres
    /// of the balls that touch both faces). A freeform wall is two faces, at least one neither a
    /// plane nor a cylinder (a sphere, cone, torus or spline), one the other's offset: its sheet is
    /// one face offset by half the wall, built when the other face is proved within twice this of
    /// that offset (the wall is then `thickness` ± twice this thick everywhere, and the sheet within
    /// this of the true mid-surface; the pair's `deviation` is the bound proved). A wall whose
    /// thickness varies by more is left for review with its thickness field. Default: each wall's
    /// own, 1% of its thickness and at most 0.05 mm. A shell element carries the wall's stiffness at
    /// its mid-surface: a sheet off it by 1% of the thickness changes the wall's bending stiffness by
    /// about 0.1%, and the cap keeps a thick wall's sheet within what an exchanged model's own
    /// tolerance can tell. Flat, drafted and round walls' sheets are exact and do not read it.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    /// What the sheets do where a wall steps in thickness: at a pad, a boss, a recess or a change
    /// of plate, where one flat side runs on under two thicknesses. Default: `apart`. With
    /// `one_level` or `connected`, a pad or recess no longer leaves its wall needing a decision,
    /// however much of it it covers.
    #[serde(default)]
    pub steps: Option<MidsurfaceSteps>,
    /// With `steps: one_level`, how far the sheet lies from the wall's flat side (the face both
    /// thicknesses have in common): 0 on it, at most the wall's thickest. It holds for every wall
    /// that steps, and no other. Refused for a wall that steps on both sides, which has no flat
    /// side. Default: halfway through the wall's main thickness, the one whose sheets cover the
    /// most, what pads stand on counted in; the thinner of two that cover as much.
    #[serde(default)]
    pub level: Option<LengthExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// What Midsurface's sheets do where a wall steps in thickness.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MidsurfaceSteps {
    /// Each thickness is a wall of its own, its sheet halfway through it: the sheets either side
    /// of a step stand apart, and where two cover the same part neither is built without being
    /// chosen.
    Apart,
    /// One sheet runs through the whole wall on one level (`level`) and carries the main wall's
    /// thickness; the reply's `warning` names each thickness it runs through. The feature stores
    /// the pairs of all the thicknesses, also those needing a decision, except those `exclude` or
    /// `exclude_pairs` leaves out.
    OneLevel,
    /// Each thickness has its sheet halfway through it, over its own part of the wall, and a face
    /// joins the two sheets' edges at the step: across a straight step, square or leaning, or
    /// round a whole pad or recess with square sides. Any other step along a curve is not
    /// connected, nor is one with a step on the wall's other side too, and the reply's `warning`
    /// says so. The faces between come after the sheets.
    Connected,
}

/// Propose the mid-surface pairs of a thin-walled solid, without changing the design: each pair
/// of faces that face each other across material, with its thickness, area, aspect, confidence
/// and notes; every other face with the reason it is in no pair (a rim of a wall is accounted
/// for); the wall thicknesses found, with a limit suggested for each; where walls meet and how
/// their sheets are joined there (the T, X and L joint lines between flat walls with their ends,
/// the circles where flat walls meet round ones) or why not; and what building the confident
/// pairs would leave out.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MidsurfaceAnalyzeParams {
    /// The solid, by name.
    #[serde(deserialize_with = "body")]
    pub body: String,
    /// The thickest wall to pair across. A wall is taken when its thickness (a drafted wall's
    /// thickest section, two faces tilted apart) is no more than this plus the analysis's
    /// tolerance (about a millionth of the body's size), so a wall reported a hair over it can
    /// still be taken. Default: the suggestion from a first look at the body.
    #[serde(default)]
    pub max_thickness: Option<LengthExpr>,
    /// The thinnest wall to pair across. A wall is taken when its thickness (a drafted wall's
    /// thinnest section) is no less than this less the analysis's tolerance. Default: 0.
    #[serde(default)]
    pub min_thickness: Option<LengthExpr>,
    /// Walls whose span is less than this many times their thickness (a drafted wall's thickest)
    /// need a decision. Default: 5.
    #[serde(default)]
    pub min_aspect: Option<f64>,
    /// How far a freeform wall's sheet may lie from its true mid-surface, as `surface.midsurface`
    /// takes it: a wall proved within it is `high`, one whose thickness varies by more is left for
    /// review (`varying`). Default: each wall's own, 1% of its thickness and at most 0.05 mm.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
}

/// One proposed pair of faces.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MidsurfacePair {
    /// The two faces' indices in the body.
    pub faces: [usize; 2],
    /// A point inside each face: what `pairs` takes to build this pair.
    pub points: [[f64; 3]; 2],
    /// The wall's thickness, mm. For a drafted wall, its mean over the sheet (what the sheet
    /// carries), measured along the sheet's normal: over what the two faces' outlines share less
    /// the openings through both, an opening in one face only (filled over, see
    /// `filled_over`) counted as the wall the two planes bound there. `thinnest` and
    /// `thickest` give its range over the same area.
    pub thickness: f64,
    /// The wall's thinnest over the sheet (the area `thickness` is taken over), mm: `thickness`
    /// for a flat or round wall. Where that area has a curved edge it is read through points on
    /// the edge at a sag s of 1e-4 × the body's size (its bounding-box diagonal, mm), never under
    /// 1e-4 mm: on an arc within s × 2 tan(draft / 2), under a micrometre for most parts. The
    /// points are a sample, not a bound: on a spline edge with an S-bend the value can be off by
    /// more. The thickness limits take a pair when its thinnest and thickest both lie within
    /// them (and the analysis's tolerance).
    pub thinnest: f64,
    /// The wall's thickest over the sheet (the area `thickness` is taken over), mm: `thickness`
    /// for a flat or round wall. Read as `thinnest` is. `aspect` is read against it.
    pub thickest: f64,
    /// The angle between the two faces, degrees: 0 for a flat or round wall; more than 0.5 and at
    /// most 10 for a drafted wall (two planes tilted apart, its sheet on the plane bisecting them).
    pub draft: f64,
    /// A point (mm, world coordinates) where the wall is `thickness` thick: for a drafted wall
    /// the centroid of its sheet before the joints, where its mean holds; for a flat wall a point
    /// of its mid-plane, for a round one a point of its axis. With `thickness_gradient` it gives
    /// the thickness anywhere on the sheet.
    pub thickness_origin: [f64; 3],
    /// How the thickness changes across the sheet, mm per mm (a vector in world coordinates):
    /// the wall at a point `p` of the sheet (on its plane, such as a mesh node of the
    /// mid-surface) is `thickness + thickness_gradient · (p - thickness_origin)` thick.
    /// `[0, 0, 0]` for a flat or round wall. For a drafted wall it lies in the sheet, square to
    /// the line where the two faces' planes meet, pointing the way the wall gets thicker (away
    /// from that line), and is `2 tan(draft / 2)` long: it is linear across the sheet, so this
    /// is exact, and an FE shell model reads its element or node thicknesses from it (the mean
    /// alone is wrong for a taper). Both fields are the pair's own, over its sheet before the joints: where a joint
    /// moves the sheet's edge into a neighbouring wall (a leg into its base plate), the field
    /// there extrapolates this pair's two planes; it does not measure the neighbour.
    pub thickness_gradient: [f64; 3],
    /// The sheet's area before its joints are made, mm² (a slanted bore's hole is its exact
    /// section on the halfway plane, an ellipse).
    pub area: f64,
    /// The share of the smaller face the other covers, 0 to 1.
    pub coverage: f64,
    /// The square root of the area over the thickness (`thickest`): below `min_aspect`, not
    /// shell-like.
    pub aspect: f64,
    /// `high` (built by default) or `review` (needs a decision: see `notes`).
    pub confidence: String,
    /// Whether the wall is round (two coaxial cylinders).
    pub round: bool,
    /// `flat`, `drafted`, `round`, or `freeform`: two faces of any kind (at least one neither a
    /// plane nor a cylinder), read through the balls that touch both. A freeform wall's
    /// `thickness` is its proved thickness where one face is proved the other's offset, else the
    /// mean of the balls read; `thinnest` and `thickest` are the least and greatest ball read (at a
    /// grid of points of both faces: a sample, not a bound); `draft` the largest angle its faces'
    /// normals lean from straight apart; `thickness_origin` a point of its mid-surface; `area` the
    /// mean of its faces' areas, times `coverage`, the share of the points read that met the other
    /// face. That mean is an estimate for the aspect, read before the sheet is made: it differs
    /// from the sheet's own area by `t² / 4` times the wall's total Gaussian curvature (Steiner's
    /// formula; 0 on a developable wall, 4π on a whole sphere, so 1448π against the sheet's 1444π
    /// mm² for radii 20 and 18).
    pub wall: String,
    /// For a freeform wall: whether one face is the other's offset exactly (concentric spheres,
    /// coaxial cones of one angle, tori of one ring, or a sheet whose offset definition is the
    /// other face: a thickened or shelled spline sheet), rather than proved within `deviation` (a
    /// fitted or exchanged face).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
    /// For a freeform wall one face of which is proved the other's offset: the bound on how far
    /// its sheet will lie from the true mid-surface, mm (half the proved bound on the wall's
    /// thickness, plus the fit asked of the sheet). Absent where nothing was proved (`varying`): it
    /// is not built. Building proves the sheet itself against the offset it stands for, reports
    /// half the wall's bound plus that proved distance, and refuses a sheet past the tolerance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deviation: Option<f64>,
    /// For a freeform wall: the tolerance it was proved against, mm (`tolerance`, or its default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<f64>,
    /// For a freeform wall: its thickness at points of its mid-surface, `[[x, y, z], t]` (mm),
    /// the balls read, at most 256 spread over both faces: what an FE shell model reads its
    /// thicknesses from where the wall varies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thickness_field: Vec<([f64; 3], f64)>,
    /// Openings that do not go straight through (in one face only, a boss's foot or a pocket; or
    /// closed or narrowing between the faces, a counterbored bore) the sheet is filled over, mm²,
    /// before its joints are made: a round wall joined to it (see `joints`) takes back its foot.
    pub filled_over: f64,
    /// Why the pair needs a decision, in words.
    pub notes: Vec<String>,
}

/// A face in no pair.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MidsurfaceLeftover {
    /// The face's index in the body.
    pub face: usize,
    /// `rim` (the thin end of a paired wall, of any surface kind: accounted for),
    /// `not_plane_or_cylinder` (a face neither a plane nor a cylinder that no face looks back at
    /// across material within reach),
    /// `out_of_range` (a face looks back, `gap` mm away, past `max_thickness`), `too_thin` (a face
    /// looks back nearer than `min_thickness`), `no_overlap` (a face looks back within the limits
    /// but the two do not overlap), `too_steep` (a planar face looks back across material within
    /// the limits, but the two lean `draft` degrees apart, past the 10 degrees a drafted wall may
    /// have), `unchecked` (a planar face tilted toward it looks back, but the candidate could not be
    /// checked exactly: what the two share, or a ray between them meeting a face the kernel cannot
    /// test; the pair is not proposed, and the completeness entry says which), or
    /// `no_facing_face` (also for two planar faces leaning 45 degrees or more apart: a chamfer or
    /// a slope is not looked at as a wall).
    pub reason: String,
    /// For `out_of_range`, `too_thin` and `no_overlap`: how far away the facing face is, mm. When
    /// the two are drafted (tilted apart), measured across the wall between them: for
    /// `out_of_range` its thickest (or, for a wall far past the limit, a thickness it is at
    /// least; for drafted faces that share no area, the least distance across, an estimate of
    /// the gap; for drafted faces too far apart with a face between them, the greatest distance
    /// across, which may span more than one wall: neither is one wall's thickness), for
    /// `too_thin` its thinnest, for `no_overlap` the least it would be between the two faces.
    /// For `too_steep`: the wall's thinnest, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// For `too_steep`: the angle between the two faces, degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<f64>,
    /// For `rim`: the pairs (indices into `pairs`) whose walls hold it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<usize>,
}

/// A wall thickness found among the confident pairs.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MidsurfaceCluster {
    /// The thickness, mm (the thinnest in the cluster).
    pub thickness: f64,
    /// The thickest in the cluster, mm.
    pub up_to: f64,
    /// The pairs' total area, mm².
    pub area: f64,
    /// How many pairs.
    pub pairs: usize,
    /// A `max_thickness` that takes this wall thickness and thinner ones and, where a limit can
    /// part them, no thicker one: short of the next thicker pair (more than the analysis's
    /// tolerance past it); where the next lies within that tolerance, the cluster's own (half as
    /// much again), which takes the next as well.
    pub suggested_limit: f64,
}

/// Where walls meet, and how their sheets meet: a flat wall and a round wall, two round walls, or
/// flat walls (on a straight joint line).
#[derive(Debug, Serialize, JsonSchema)]
pub struct MidsurfaceJoint {
    /// The walls' pairs, as indices into `pairs`. A flat wall and a round wall: the flat wall's
    /// pair, then the round wall's. Two round walls, or a freeform wall and another: their two
    /// pairs, the lower index first. Flat
    /// walls joined (`l`, `t`, `x`, `star`): every pair with a sheet on the joint line, in
    /// increasing order (a wall the others cut in pieces is several pairs: a floor split by two
    /// crossing ribs is four, each rib two). Flat walls `not_joined`: two pairs; when the build's
    /// warning names the joint (it does on one pair's sheet), that pair first, then the one it
    /// meets; when the build would fail, the lower index first. Flat walls `unread`: two pairs, the
    /// lower index first. Round entries always have two pairs; flat ones made have two or more.
    pub pairs: Vec<usize>,
    /// A flat wall and a round wall, or two round walls: `circle` (proposed: the flat wall is
    /// square to the round wall's axis, and a build of both pairs joins the sheets on the circle
    /// where the flat wall's halfway plane meets the round wall's halfway cylinder), `tangent`
    /// (the faces meet smoothly, as a bend and its leg: the sheets meet on the tangent line, no
    /// joint to make) or `not_joined` (see `why`). This is the analysis, made before any pairs are
    /// chosen: whether a build made the joint is in that build's warning (a build that leaves
    /// either pair out, finds that the flat wall does not reach all the way round the round wall,
    /// or cannot carry the round sheet's end to the plane, says the joint was not made).
    ///
    /// A freeform wall and any other wall: `tangent`, or `not_joined` (its sheet is not joined to
    /// another yet).
    ///
    /// Flat walls, as a build of every pair listed in `pairs` (`include_review_pairs`) joins
    /// them, read from that build's own joining: the sheets meet on the straight line their
    /// halfway planes meet in, from one of `ends` to the other. `l`: two walls each ending on the
    /// line, a corner (two walls of a tray). `t`: one wall ending on the line and one running on
    /// past it on both sides (a rib standing on a floor). `x`: two walls each running on past the
    /// line on both sides (two ribs crossing). `star`: three walls or more on one line.
    /// A joint the build makes is listed made whatever the angle between the walls. `not_joined`
    /// (see `why`): the build leaves the first pair's sheet its own edge there and says so in its
    /// warning, or the build moved both sheets onto the line but they share no stretch of it (the
    /// lower index first; the build says nothing about it), or two walls meet at a slight kink
    /// (their halfway planes within the angular tolerance of one plane, so no joint line is made;
    /// `why` gives the angle). Walls meeting at a slant are joined like square ones, and when such
    /// a joint is not made `why` gives the build's reason. When the build would
    /// fail on one of these joints, every flat joint is `not_joined`, each two pairs once, and the
    /// first one's `why` holds the build's error. `unread` (see `why`): how the build joins the two
    /// flat walls is not known, so nothing is said either way (the build may join them): a sheet
    /// of either has curved edges in its outline, which joint lines are not read from yet (the
    /// build does not extend or trim such a sheet), or the joint lines could not be read at all
    /// (more than 10,000 meetings), when every two flat walls meeting are `unread`. A build of
    /// fewer pairs makes only the joints between the pairs it builds, and their ends may then lie
    /// elsewhere.
    pub kind: String,
    /// For `l`, `t`, `x` and `star`: the joint line's two ends, mm, `[[x, y, z], [x, y, z]]`, on
    /// the halfway planes of all the walls on it: where the stretch on which the same walls meet
    /// the same way, with a sheet's edge the build puts on the line all along it, starts and ends
    /// (a rib's foot on a floor: from one end of the rib to the other, on the floor's halfway
    /// plane; a line where two walls cross for part of its length and one ends on the other for
    /// the rest is an `x` and one or two `t`s).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<[[f64; 3]; 2]>,
    /// For `l`, `t`, `x` and `star`: what the build's warning still says about this joint, when it
    /// says anything (a floor the line runs across has no edge of its own there, so the build
    /// names the joint not made on the floor's sheet, though the rib's sheet ends on it): "on the
    /// sheet of faces [a, b]: " and then the build's note on that sheet word for word, several
    /// joined by "; ". Every joint line that holds both pairs the note names carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// For `circle`: the proposed joint circle's centre, on the round wall's axis in the flat
    /// wall's halfway plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre: Option<[f64; 3]>,
    /// For `circle`: the proposed joint circle's radius, the round wall's halfway radius, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// For `not_joined` and `unread`: why, in words (a flat wall along the round wall's axis or across it at a
    /// slant, a round wall that does not go all the way round its axis, and two round walls
    /// meeting, are not joined yet; a round wall that is not built; two flat walls meeting at a
    /// slant, with the angle between their halfway planes in degrees, or whose sheets the build
    /// leaves apart; a freeform wall meeting another wall, whose sheet keeps its own edges; the
    /// build's error, when it would fail; for `unread`, the sheet with curved edges, or why the
    /// joint lines could not be read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A face that building the confident pairs leaves uncovered.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MidsurfaceUncovered {
    /// The face's index in the body.
    pub face: usize,
    /// Why, in words.
    pub why: String,
}

/// Where each face goes when the confident pairs are built.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MidsurfaceCompleteness {
    /// How many faces the body has.
    pub faces: usize,
    /// Faces in the confident pairs.
    pub paired: usize,
    /// Faces that are the thin ends of those walls.
    pub rims: usize,
    /// Every other face, with its reason: nothing is left out silently.
    pub uncovered: Vec<MidsurfaceUncovered>,
}

/// What `surface.midsurface_analyze` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MidsurfaceAnalysis {
    /// The body analysed.
    pub body: String,
    /// The thickness limit the analysis used: the thickest wall it pairs across, mm (the given
    /// `max_thickness` or the suggestion), not a measured thickness (see `pairs`).
    pub max_thickness: f64,
    /// The thickness limit the analysis used: the thinnest wall it pairs across, mm.
    pub min_thickness: f64,
    /// The pairs, in the order `rim` leftovers refer to.
    pub pairs: Vec<MidsurfacePair>,
    /// The faces in no pair, each with its reason; rims (the thin ends of paired walls) among
    /// them are accounted for by their pairs.
    pub leftovers: Vec<MidsurfaceLeftover>,
    /// The wall thicknesses found, thinnest first.
    pub clusters: Vec<MidsurfaceCluster>,
    /// Where walls meet, and how their sheets meet. First a flat wall meeting a round one, or two
    /// round walls meeting, each two walls once: a proposed circle joint, meeting tangentially, or
    /// not joined and why (the build's warning says which joints a build made). Then the flat
    /// walls, as a build of every pair joins them: each joint line (`l`, `t`, `x`, `star`, with
    /// its ends), each two flat walls the build does not join, with why, and each two whose
    /// joint could not be read (`unread`), with why.
    pub joints: Vec<MidsurfaceJoint>,
    /// What building the confident pairs would cover.
    pub completeness: MidsurfaceCompleteness,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
