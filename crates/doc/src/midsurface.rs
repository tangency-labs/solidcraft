//! Midsurface: the sheets halfway between the faces of a thin-walled solid that face each other
//! across material, for a shell model (FEA). Two steps: [`analyze`] is read-only and proposes
//! pairs of faces with the evidence for each (thickness, overlap, aspect, confidence, notes) and
//! says why every other face is in no pair; a caller (a person, an agent, or [`confident`]) then
//! chooses the pairs, and [`sheets`] and [`surface_body`] build them.
//!
//! Flat walls (two planes), drafted walls (two planes tilted apart by up to
//! [`MAX_DRAFT_DEGREES`], their sheet on the bisector) and round walls (two coaxial cylinders)
//! pair. So do the two rounds of a bend whose axes lie a little apart: no more than the wall's
//! mid-surface tolerance ([`free_tolerance`]) to be built, half its thickness to be listed with the
//! reason it is not. A round wall whose two
//! faces differ only in how far they run along the axis (a tube's outside standing on a plate,
//! its bore running on through the plate) is built from the shorter face. Where a flat wall
//! square to a round wall's axis meets it (a tube on a plate, a ring round a tube, a cup's
//! bottom), the sheets are joined on the circle the halfway plane and the halfway cylinder meet
//! in: the round sheet's end is carried along its axis to the plane and the flat sheet ends on the
//! circle ([`JointKind::Circle`]). A straight bore through a flat wall at a slant is carried as
//! the exact ellipse it cuts the halfway plane in. A drafted wall's round holes and rounded corners
//! are likewise the exact curves its halfway plane cuts their cylinders and cones in, and its
//! straight-sided holes are as wide as they are on that plane ([`ClosingFaces`]). Not joined yet, and said so
//! ([`JointKind::Open`]): a flat wall along a round wall's axis (a rib on a tube) or across it at
//! a slant, a flat wall square to a round wall that does not go all the way round its axis (half
//! a tube: the joint is an arc), and round walls meeting round walls. Flat walls are joined on the
//! line their halfway planes meet in, at whatever angle they meet, over the part of a side that
//! meets the other wall where only part does ([`Standing`]); a flat sheet's side that no
//! other wall's sheet meets ends on the line its halfway plane meets the face closing the wall
//! in (a bevelled top, a cut end). [`flat_joints`] lists those joints (a corner, a T, an X) as
//! the build's own joining makes them, with each line's ends, and the ones it does not make, with
//! why. Every decision is made on
//! the exact faces: the overlap is an exact region boolean, "is anything in between?" an exact
//! ray. A rim is checked against its walls at edge points and, on a flat face, an interior point
//! (solidcore's `mid_sheet::wall_holds`). The geometry itself (facing faces, joints and the curves they lie on,
//! areas, projections) is
//! solidcore's (through `solidcraft_kernel::midsurface`); this module chooses and
//! sequences.

use cad_geom::affine::PARALLEL_ANGLE;
use cad_geom::stepped_lines::{
    Part, Stretch, ahead, cut_in_the_way, cut_strips, joined_parts, line_changes, nearest_on_line, offset_from_line, part_of_side, point_on_line,
    same_direction, span_on_line, spans_overlap,
};
use cad_geom::symmetry::MirrorPlane;
use cad_geom::vector::{cross, direction_between, distance_along};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::api::{OffsetWall, WallLimits, WallRelation};
use solidcraft_kernel::datum::edge_line;
use solidcraft_kernel::history::FaceOrigin;
pub use solidcraft_kernel::midsurface::WallsMeet;
use solidcraft_kernel::midsurface::{
    self as ms, Along, CurvedSide, CylinderFace, DraftedPlanes, EdgeMove, FacingCylinders, Frame, JointCircle, Line, Meeting, MidRefused,
    OutwardPlane, PlaneCylinder, SheetOnPlane, Wall, along_axis_to_plane, axial_range_in, drafted_contact_offset, drafted_planes, drafted_thickness,
    drafted_thickness_gradient, ellipse_in_frame, facing_cylinders, facing_cylinders_within, facing_planes, inset, join_on_circles, joint_lines,
    material_toward_axis, move_side_onto_line, onto_cylinder, plane_meets_cylinder, planes_angle, planes_meeting, round_directions, step_side_beside,
    wall_steps,
};
use solidcraft_kernel::{
    Body, BoolOp, ExtendLimit, ExtendMode, ExtendOptions, FaceSurface, KernelError, direction_cosine, extend_surface, face_surface, offset_surface,
    patch_region, planar_regions_boolean, reverse_faces, smooth_picks, split_sheet_where_it_cuts, stitch, stitch_distance, stitch_order,
    stitch_ranked, stitch_sheets, stitch_two_sided,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::sheet_surface_convert::{cylinder_chart, cylinder_chart_in, face_region, planar_face};
use crate::{DocError, Result};
use solidcraft_feature_sheet_metal::Query;

/// The most faces a body may have to be analysed.
pub const MAX_FACES: usize = 20_000;

/// The largest draft (degrees) between a wall's two planar faces that pairs: a moulded or cast
/// wall's sides are drafted a few degrees, and a wall whose sides lean further apart is a taper
/// or a wedge a shell of one thickness models poorly. Two faces facing each other across material
/// within the thickness limits but tilted further apart are left unpaired, as
/// [`Reason::Steep`]. Faces whose lean apart moves the far end of their reach by no more than the
/// kernel's zone tolerance are a flat wall; any more, however small the angle, is drafted.
pub const MAX_DRAFT_DEGREES: f64 = 10.0;

/// How far past [`MAX_DRAFT_DEGREES`] a draft read from two faces' normals may come out and still
/// be at it (degrees): the rounding of the kernel's angle (an arctangent of two normals' products,
/// in degrees), far below any draft a part is drawn with, so a wall drawn at 10 degrees pairs.
const DRAFT_ROUNDING_DEGREES: f64 = 1e-9;

/// `degrees`, a draft past [`MAX_DRAFT_DEGREES`], written with as many decimals as show it past
/// the limit (one where that is enough, up to nine): 10.01 is never written 10.0.
fn past_limit(degrees: f64) -> String {
    (1..=9).map(|p| format!("{degrees:.p$}")).find(|t| t.parse::<f64>().is_ok_and(|v| v > MAX_DRAFT_DEGREES)).unwrap_or_else(|| format!("{degrees}"))
}

/// Whether faces `degrees` apart lean further than a drafted wall's faces may.
fn past_largest_draft(degrees: f64) -> bool {
    degrees > MAX_DRAFT_DEGREES + DRAFT_ROUNDING_DEGREES
}

/// Past this draft (degrees) two planar faces are not looked at as a wall at all, not even to
/// report them steep: they are a chamfer, a slope or a corner, not a wall's two sides.
const STEEP_LOOK_DEGREES: f64 = 45.0;

/// What to look for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Smallest and largest thickness to pair across (mm).
    pub min_thickness: f64,
    pub max_thickness: f64,
    /// Pairs whose in-plane span over thickness is below this are flagged for review: a chunky
    /// region is not shell-like, and a shell model of it is a judgement call.
    pub min_aspect: f64,
    /// Slack on distances (mm); 0 picks one from the body's size.
    pub tolerance: f64,
    /// How far a freeform wall's sheet may lie from the wall's true mid-surface (mm); 0 takes each
    /// wall's default ([`free_tolerance`]). It is also how far apart the axes of a round wall's two
    /// faces may lie. The sheets of flat walls, and of round walls with one axis, are exact and do
    /// not read it.
    pub mid_tolerance: f64,
}

impl Default for Options {
    /// The recommended limits: any thickness up to 10 mm, aspect 5, tolerance from the body, each
    /// freeform wall's own mid-surface tolerance.
    fn default() -> Options {
        Options { min_thickness: 0.0, max_thickness: 10.0, min_aspect: 5.0, tolerance: 0.0, mid_tolerance: 0.0 }
    }
}

/// Minimum overlap share of the smaller face for a flat or drafted pair to be confident.
const MIN_COVERAGE: f64 = 0.5;
/// Relative slack for dimensionless confidence thresholds (`MIN_COVERAGE` and `min_aspect`), so
/// exact boundary geometries (a 50% stepped plate or a 5:1 wall) do not flip under rigid
/// rotations from floating-point rounding (#41483).
const RATIO_TOL: f64 = 1e-6;

/// The share of a freeform wall's thickness its sheet may lie off the true mid-surface by default.
pub const FREE_TOLERANCE_SHARE: f64 = 0.01;

/// The most a freeform wall's sheet may lie off the true mid-surface by default (mm).
pub const FREE_TOLERANCE_CAP: f64 = 0.05;

/// The mid-surface tolerance of a freeform wall `thickness` thick (mm): `asked` when it is given
/// (more than 0), else 1% of the thickness, at most 0.05 mm. A shell element carries the wall's
/// stiffness at its mid-surface: a sheet off it by `d` moves the wall's bending axis by `d`, which
/// changes its bending stiffness by about `12 (d / t)^2`, 0.12% at 1% of the thickness, well within
/// what a shell model of a real part is trusted to. The cap keeps a thick wall's sheet within what
/// an exchanged model's own tolerance (0.01 to 0.1 mm in STEP files) can tell.
pub fn free_tolerance(asked: f64, thickness: f64) -> f64 {
    if asked > 0.0 { asked } else { (FREE_TOLERANCE_SHARE * thickness).min(FREE_TOLERANCE_CAP) }
}

/// How far off concentric two round faces may be, as a share of the difference of their radii, and
/// still be read as one wall (half, so that the wall is nowhere under half as thick): past the
/// mid-surface tolerance such a wall is listed with the reason it is not built.
const OFF_CONCENTRIC_SHARE: f64 = 0.5;

/// How far a pair can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    /// Shell-like, the faces overlapping on half the smaller one or more, nothing in between.
    High,
    /// Needs a decision: see the pair's notes.
    Review,
}

/// Two faces facing each other across material.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    /// The two faces, as indices into the analysed body's faces.
    pub faces: [usize; 2],
    /// A point inside each face (on it, off its edges): how a design stores the pair, so that a
    /// rebuild finds the same faces without pairing again.
    pub points: [[f64; 3]; 2],
    /// Distance between the faces (mm): the shell's thickness. For a drafted wall, its mean over
    /// the sheet the pair gives (the thickness at the sheet's centroid: it varies linearly across
    /// it): what the two faces' outlines share, less the openings through both. An opening in one
    /// face only (a blind pocket, a boss's foot) is filled over, as the sheet covers it, and so is
    /// in the mean as the wall the two planes bound there; `filled_over` says how much. A joint
    /// that moves the sheet's edge onto a neighbouring wall's mid-plane reaches into that wall's
    /// material, so the mean is not taken over it.
    pub thickness: f64,
    /// The thinnest and the thickest the wall is over the sheet the pair gives (mm, the area
    /// `thickness` is taken over): both `thickness` for a flat wall or a round one with one axis;
    /// for a round wall whose faces' axes lie apart, bounds that far each way; for a drafted wall,
    /// at that area's corners nearest and farthest from the line the two planes meet in. A curved edge of that area is read through
    /// the kernel's points on it at a sag of 1e-4 × the body's size (its bounding-box diagonal),
    /// never under 1e-4 mm: on an arc the two are read within that × 2 tan(draft / 2) (under a
    /// micrometre for a 40 mm body at 9 degrees). The points are a sample, not a bound: an S-bend
    /// in a spline edge can stand off them by more, and the two are then off by that × 2
    /// tan(draft / 2). The thickness limits take the wall when both lie within them.
    pub thinnest: f64,
    /// See `thinnest`.
    pub thickest: f64,
    /// The angle between the two faces (degrees): 0 for a flat or round wall, up to
    /// [`MAX_DRAFT_DEGREES`] for a drafted one.
    pub draft: f64,
    /// A point where the wall is `thickness` thick (mm): for a drafted wall the sheet's centroid
    /// on its bisector, where the mean holds; for a flat wall a point of its mid-plane, for a
    /// round one a point of its axis (the thickness is the same everywhere, or, with its faces'
    /// axes apart, taken for the same: `thinnest` and `thickest` bound it).
    pub thickness_origin: [f64; 3],
    /// How the thickness changes across the sheet (mm per mm): the wall at a point `p` of the
    /// sheet is `thickness + thickness_gradient · (p - thickness_origin)` thick. Zero for a flat
    /// or round wall (of a round wall whose faces' axes lie apart, that gives only the thickness its
    /// sheet is made for); for a drafted one it lies in the sheet, square to the line its faces meet
    /// in, pointing away from it, `2 tan(draft / 2)` long (the kernel's
    /// `drafted_thickness_gradient`). A shell model takes its thickness from this field, not from
    /// the mean alone. Both are the pair's own, over the sheet before its joints: where a joint
    /// moves the sheet's edge into a neighbouring wall, the field there extrapolates this pair's
    /// two planes, not the neighbour's material.
    pub thickness_gradient: [f64; 3],
    /// Area of the sheet the pair gives before its joints are made (mm²).
    pub overlap_area: f64,
    /// Share of the smaller face the overlap covers (0…1).
    pub coverage: f64,
    /// Square root of the overlap area over the thickness (the thickest, for a drafted wall): how
    /// thin the wall is for its size.
    pub aspect: f64,
    /// [`Confidence::High`]: nothing in the evidence needs a decision, and [`confident`] builds
    /// it. [`Confidence::Review`]: `notes` say what needs a decision; it is built only when a
    /// caller chooses it.
    pub confidence: Confidence,
    /// Why a pair needs review, in words an analyst or an agent can act on.
    pub notes: Vec<String>,
    /// Area of openings in only one of the two faces (a boss's foot, a blind pocket's mouth)
    /// that the sheet is filled over (mm²): the material there is not this wall's to model.
    pub filled_over: f64,
    /// Where the sheet is filled over, in `frame`'s coordinates: a round wall joined to this one
    /// takes back its foot.
    filled: Vec<Region2>,
    /// The `stepped` and `blocked` notes, each with what made it: a round wall joined to this one
    /// that holds the edge point, or is the face the ray met, is the joint (a tube through a
    /// ring), no step and no blockage.
    marks: Vec<(Mark, String)>,
    /// The `stepped` and `blocked` notes a round wall joined to this one on a circle explains,
    /// each with that round pair's faces: dropped from `notes` because the joint accounts for
    /// them, and said again by [`report_chosen`] for a build that leaves the round wall out or
    /// does not make the joint.
    explained: Vec<([usize; 2], String)>,
    /// The exact points of the edges of the slanted bores the sheet carries: the wall's own
    /// boundary, never something between its faces.
    bore_points: Vec<[f64; 3]>,
    /// The plane halfway between the faces, its normal toward the first face (a drafted wall's
    /// bisector).
    mid: OutwardPlane,
    /// The first face's plane frame (a drafted wall's: the bisector's), and the first face's
    /// outward normal: what `shared` is read in.
    frame: Plane,
    out: Vec3,
    /// What the sheet covers, in `frame`'s coordinates.
    shared: Vec<Region2>,
    /// The material between the two faces.
    wall: Wall,
    /// For a round wall (two coaxial cylinders) or a freeform one: what the sheet is built from, one
    /// face offset halfway into the material. `None` for flat.
    round: Option<Round>,
    /// For a freeform wall (`round` then says which face's offset is its sheet): what the kernel
    /// proved of it. `None` for a flat or round wall. Its `wall` is not read: whether a point lies
    /// in it is the kernel's reading of its two faces ([`Body::offset_wall_holds`]).
    free: Option<Free>,
    /// Whether a face's curved edges were read as chords into `shared` (a drafted wall's are,
    /// except where [`ClosingFaces`] gives their exact curve), so a comparison of it is on chords even
    /// where `shared` has no curve of its own.
    chords: bool,
    /// Virtual sharp root edges reconstructed across concave root fillets bordering this pair's
    /// faces: fed into [`join_flat`] and [`meeting_anywhere`] alongside real B-rep edges.
    bridged: Vec<BridgedEdge>,
    /// For a drafted wall whose faces have a curved edge, or openings that meet: what its sheet's
    /// round edges and holes are taken from. `None` for any other wall.
    rounds: Option<ClosingFaces>,
}

/// A virtual sharp root edge reconstructed across a concave root fillet between two planar wall
/// faces: the two bridged faces (sorted `[lo, hi]`) and the sharp root edge's two endpoints.
#[derive(Clone, Debug, PartialEq)]
struct BridgedEdge {
    faces: [usize; 2],
    ends: [[f64; 3]; 2],
    /// The faces the fillet ends on.
    end_faces: Vec<usize>,
    /// Where the fillet leaves each wall face at each of its ends, and the end of the sharp edge
    /// there: (the face, the corner of the fillet, the sharp corner).
    corners: [(usize, [f64; 3], [f64; 3]); 4],
}

impl BridgedEdge {
    /// The face the fillet joins `face` to, `None` where it is not one of its two.
    fn other(&self, face: usize) -> Option<usize> {
        match self.faces {
            [a, b] if a == face => Some(b),
            [a, b] if b == face => Some(a),
            _ => None,
        }
    }

    /// The ends of the solid edge between `faces`, one at a corner of the bridged fillet carried on to
    /// the sharp corner: the edge a wall's face has with the face the fillet ends on stops where the
    /// fillet starts, and the wall's sheet runs on to the sharp corner along the same line.
    fn carried(&self, faces: [usize; 2], ends: [[f64; 3]; 2], tol: f64) -> [[f64; 3]; 2] {
        let [fa, fb] = faces;
        ends.map(|end| {
            let at = |(wall, corner, _): &&(usize, [f64; 3], [f64; 3])| {
                ((fa == *wall && self.end_faces.contains(&fb)) || (fb == *wall && self.end_faces.contains(&fa))) && near(*corner, end, tol)
            };
            self.corners.iter().find(at).map_or(end, |(_, _, sharp)| *sharp)
        })
    }
}

/// The `ends` of the solid edge between `faces`, each carried on to the sharp corner of the `bridged`
/// fillet it stops at ([`BridgedEdge::carried`]).
fn carried_on(bridged: &[&BridgedEdge], faces: [usize; 2], ends: [[f64; 3]; 2], tol: f64) -> [[f64; 3]; 2] {
    bridged.iter().fold(ends, |ends, be| be.carried(faces, ends, tol))
}

/// A concave cylindrical root fillet face bridged between two planar wall faces.
struct BridgedFillet {
    face: usize,
    wall_faces: [usize; 2],
    end_faces: Vec<usize>,
    rf: ms::RootFillet,
    pairs_a: Vec<usize>,
    pairs_b: Vec<usize>,
}

impl Pair {
    /// What the sheet covers, as its joints are made on: `shared`, with a drafted wall's round
    /// outline still the polygon it was read as ([`ClosingFaces`]).
    fn to_join(&self) -> &[Region2] {
        self.rounds.as_ref().map_or(&self.shared, |r| &r.polygons)
    }

    /// Whether the wall is round (two coaxial cylinders).
    pub fn is_round(&self) -> bool {
        self.round.is_some() && self.free.is_none()
    }

    /// Whether the wall is flat or drafted (two planes).
    pub fn is_flat(&self) -> bool {
        self.round.is_none()
    }

    /// A freeform wall's proof: `None` for a flat or round wall.
    pub fn free(&self) -> Option<&Free> {
        self.free.as_ref()
    }
}

/// Where a drafted wall's round edges and its holes come from. Its two faces lean from the halfway plane, so
/// their outlines are read there as polygons: enough to say which of the faces closing the wall
/// each side of the sheet comes from. The sheet's own edge is then the exact curve the halfway
/// plane cuts that face in, which the kernel gives ([`ms::exact_outline`]).
#[derive(Clone, Debug, PartialEq)]
struct ClosingFaces {
    /// The faces that close the wall: planes, cylinders, and cones bordering both of its faces.
    walls: Vec<ms::ClosingWall>,
    /// The straight edges two of them share.
    edges: Vec<ms::SharedEdge>,
    /// The two faces' edges that border one of `walls`, as the polygons have them, in the pair's
    /// frame.
    rims: Vec<ms::RimPiece>,
    /// The two faces' curved edges as the polygons have them, whatever they border (each `wall`
    /// is 0 and says nothing).
    curved: Vec<ms::RimPiece>,
    /// How far a side of a region made from the polygons may stand off the edge it came from.
    slack: f64,
    /// What the sheet covers, its outline still a polygon: the joints with other walls' sheets
    /// move straight sides, and the exact curves are put back after them ([`exact_rounds`]).
    polygons: Vec<Region2>,
}

impl ClosingFaces {
    /// Whether a face closing the wall is round.
    fn any_round(&self) -> bool {
        self.walls.iter().any(|w| !matches!(w, ms::ClosingWall::Flat))
    }

    /// The wall each side of the polygon `corners` comes from; `None` when the kernel cannot read
    /// it.
    fn sides_of(&self, corners: &[[f64; 2]], what: &str) -> Result<Option<Vec<Option<usize>>>> {
        or_stopped(ms::sides_of(corners, &self.rims, self.slack), what)
    }

    /// The exact loop of the polygon `lp`, read in `frame`, before any joint has moved it; `None`
    /// when nothing better than the polygon is known.
    fn exact(&self, frame: &Frame, lp: &Loop2, what: &str) -> Result<Option<Loop2>> {
        let Some(corners) = polygon_corners(lp) else { return Ok(None) };
        let Some(sides) = self.sides_of(&corners, what)? else { return Ok(None) };
        let outline = ms::SheetOutline { corners: &corners, sides: &sides, placed: false };
        Ok(or_stopped(ms::exact_outline(frame, &self.walls, &self.edges, &outline), what)?.flatten())
    }

    /// Whether a straight side of `lp` stands for a part of a curved edge, or may: a loop the
    /// kernel cannot read is not known to have none.
    fn has_chord(&self, lp: &Loop2, what: &str) -> Result<bool> {
        if self.curved.is_empty() || lp.segs.len() < 3 || !lp.segs.iter().any(|s| matches!(s, Seg2::Line { .. })) {
            return Ok(false);
        }
        let corners: Vec<[f64; 2]> = lp.segs.iter().map(Seg2::start).map(|p| [p.x, p.y]).collect();
        let Some(on) = or_stopped(ms::sides_of(&corners, &self.curved, self.slack), what)? else { return Ok(true) };
        Ok(lp.segs.iter().zip(&on).any(|(s, on)| on.is_some() && matches!(s, Seg2::Line { .. })))
    }
}

/// The corners of a loop of straight sides, three at least; `None` for any other.
fn polygon_corners(lp: &Loop2) -> Option<Vec<[f64; 2]>> {
    if lp.segs.len() < 3 {
        return None;
    }
    lp.segs.iter().map(|s| if let Seg2::Line { a, .. } = s { Some([a.x, a.y]) } else { None }).collect()
}

/// The kernel's answer `r`, or `None` for input it refuses: the caller keeps what it has. Work
/// that was stopped is passed on.
fn or_stopped<T>(r: std::result::Result<T, MidRefused>, what: &str) -> Result<Option<T>> {
    match r {
        Ok(x) => Ok(Some(x)),
        Err(e) if stops(&e) => Err(ops_error(what, e)),
        Err(_) => Ok(None),
    }
}

/// What the kernel proved of a freeform wall: two faces, not two planes or two coaxial cylinders,
/// one the other's offset ([`analyze`]'s freeform pass).
#[derive(Clone, Debug, PartialEq)]
pub struct Free {
    /// Whether one face is the other's offset exactly: by closed form (concentric spheres, coaxial
    /// cones of one angle, tori of one ring) or by definition (a thickened or shelled sheet).
    /// Otherwise it is proved within `deviation` (a fitted or exchanged face).
    pub exact: bool,
    /// The bound on how far the sheet lies from the wall's true mid-surface (mm): half the proved
    /// bound on the wall's thickness, plus the fit asked of the sheet's offset. `None` when nothing
    /// was proved (the wall varies more than the tolerance takes, or a step was refused): then it
    /// is not built. The build reports the sheet's own: half that bound plus its offset's proved
    /// bound ([`sheet_bound`]), and refuses a sheet past the tolerance.
    pub deviation: Option<f64>,
    /// Half the proved bound on the wall's thickness (mm), where it was proved.
    pub half_bound: Option<f64>,
    /// The tolerance the wall was proved against (mm): asked for, or the wall's default
    /// ([`free_tolerance`]).
    pub tolerance: f64,
    /// The wall's thickness at points of its mid-surface, as the balls touching both faces read it:
    /// a point and the thickness there. At most 256, spread over both faces.
    pub field: Vec<([f64; 3], f64)>,
    /// The wall's rims: the faces that close it between its two faces' edges (a frustum's end
    /// rings, a hole's wall through it), where its true mid-surface ends ([`free_ends`]). Empty
    /// for a closed wall (a hollow sphere or torus).
    pub rims: Vec<usize>,
    /// The rims the sheet is cut at: every rim of an analytic wall, whose sheet is its whole
    /// mid-surface cut by them ([`analytic_sheet`]). Empty for any other wall, whose sheet face's
    /// offset ends on its rims, or for one with none.
    pub cut_at: Vec<usize>,
}

/// What made a flat pair's `stepped` or `blocked` note.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    /// An edge of the body at this point inside an opening through both faces.
    Step([f64; 3]),
    /// An edge of the body at this point between the faces, inside the sheet.
    EdgeBlock([f64; 3]),
    /// This face, met by the ray between the faces.
    FaceBlock(usize),
}

/// A round wall: one of its cylinder faces is offset by half the wall into the material to make
/// the sheet.
#[derive(Clone, Debug, PartialEq)]
struct Round {
    /// The face whose offset is the sheet: the outer face of a wall whose two faces cover the
    /// same part of it; of a wall whose faces differ only in how far they run along the axis (a
    /// tube standing on a plate, its bore running on through the plate), the shorter, all of
    /// which the other faces across the wall.
    sheet_face: usize,
    /// Whether the sheet face's offset is the wall's sheet: the two faces cover the same part of
    /// the wall, or one covers all of the other's and runs on only past its ends along the axis.
    whole: bool,
    /// Whether the sheet face goes all the way round the axis (its chart sweeps a whole turn): a
    /// tube, not a bend or another arc of a cylinder. Only such a wall meets a flat one on a
    /// whole circle.
    full: bool,
    /// How many holes the sheet face has (openings in its chart): the offset carries them all.
    holes: usize,
}

/// Why a face is in no pair.
#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    /// Neither a plane nor a cylinder: no wall is paired across it.
    NotPlanar,
    /// A face looks back at it, but farther than `max_thickness` (mm).
    OutOfRange { gap: f64 },
    /// A face looks back at it, but nearer than `min_thickness` (mm).
    TooThin { gap: f64 },
    /// A face looks back at it within the thickness limits (`gap` mm away), but the two share no
    /// area seen across the wall: their outlines do not overlap.
    NoOverlap { gap: f64 },
    /// A planar face looks back at it across material within the thickness limits and the two
    /// overlap, but they are tilted `draft` degrees apart, past [`MAX_DRAFT_DEGREES`]: a taper,
    /// not a drafted wall. `gap` is the wall's thinnest (mm).
    Steep { draft: f64, gap: f64 },
    /// A planar face tilted toward it (a drafted wall's other side, perhaps) looks back, but the
    /// candidate could not be checked exactly (`why` says which test: the overlap of the two, or
    /// a ray between them meeting a face it cannot test): the pair is not proposed, and the rest
    /// of the body is still analysed.
    Unchecked { why: String },
    /// Nothing looks back at it.
    NoFacingFace,
    /// The thin end of a wall: it borders the pairs listed (indices into [`Analysis::pairs`]) and
    /// lies within their walls, so their sheets account for it. Not a gap.
    Rim { pairs: Vec<usize> },
    /// A concave cylindrical root fillet between flat or drafted walls that was bridged to their
    /// sharp root corner: it borders the pairs listed (indices into [`Analysis::pairs`]), so their
    /// extended and joined sheets account for it. Not a gap.
    RootFillet { pairs: Vec<usize> },
}

/// A face in no pair, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Leftover {
    /// The face, as an index into the analysed body's faces.
    pub face: usize,
    /// Why it is in no pair.
    pub reason: Reason,
    /// For a rim: for the points checked on it, the sets of pairs (indices into
    /// [`Analysis::pairs`]) whose walls hold them, each set once. The rim is covered when every
    /// set has a built pair: a rim two walls share is not covered by one of them alone.
    held_by: Vec<Vec<usize>>,
    /// For a [`Reason::RootFillet`]: the reconstructed sharp root edge's endpoints, used to verify
    /// that a build's flat joint actually connects this fillet's walls along its span.
    sharp_edge: Option<[[f64; 3]; 2]>,
}

/// What [`analyze`] found: every face of the body is in at least one pair or in exactly one
/// leftover, never both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Analysis {
    /// The proposed pairs (a face may be in more than one: a flange split by its web).
    pub pairs: Vec<Pair>,
    /// The faces in no pair, each with its reason.
    pub leftovers: Vec<Leftover>,
    /// How many faces the body has.
    pub faces: usize,
    /// The slack the distances were decided with (mm): two thicknesses closer than this are one.
    pub tolerance: f64,
    /// The distances (mm) between two faces facing each other across material past the largest
    /// thickness looked for, thinnest first: the walls the analysis saw but left out. A suggested
    /// limit stays short of the first one it can tell apart from its cluster. Only those a cluster
    /// could still take as its own (within 1% and twice the slack of the limit plus the slack) are
    /// all kept, and the first past them: no cluster can tell a thicker one apart before it.
    pub beyond: Vec<f64>,
    /// Where a flat wall meets a round one, or two round walls meet (an edge of the body between
    /// their faces), each pair of walls once: the proposed joint, read before any sheet is built
    /// (how their sheets would be joined, or why they are not). A [`JointKind::Circle`] is a
    /// proposal: whether a build made it is in that build's report ([`report_chosen`] of the
    /// sheets [`sheets_with`] built), which names each joint not made and why (no loop of the
    /// flat sheet runs round the wall, the flat wall does not reach all the way round it, the
    /// round sheet's end could not be carried to the plane).
    pub joints: Vec<Joint>,
}

/// Where a flat wall meets a round wall, or two round walls meet, as [`Analysis::joints`] and the
/// build read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    /// The flat wall's pair and the round wall's, as indices into the pairs read; for two round
    /// walls, their two pairs, the lower index first.
    pub pairs: [usize; 2],
    /// How their sheets meet.
    pub kind: JointKind,
}

/// How the sheets of a flat wall and a round wall meet.
#[derive(Clone, Debug, PartialEq)]
pub enum JointKind {
    /// The flat wall is square to the round wall's axis (a tube standing on a plate, a ring
    /// round a tube; the kernel's `square`: the round sheet's end, a circle square to the axis,
    /// lies within its zone tolerance of the halfway plane all round): the sheets are to be
    /// joined (a proposal, see [`Analysis::joints`]) on the circle where the flat wall's halfway plane
    /// meets the round wall's halfway cylinder, `centre` on the axis, of the halfway `radius`.
    /// The round sheet's end is carried along the axis to the plane, and the flat sheet's loop
    /// round the wall (a hole or its outline) moved onto the circle.
    Circle { centre: [f64; 3], radius: f64 },
    /// The faces meet tangentially (a bend and its leg): the sheets meet on the tangent line, no
    /// joint to make.
    Tangent,
    /// Not joined: why, in words.
    Open(String),
}

/// Where flat walls meet, as a build of every analysed pair joins them ([`flat_joints`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FlatJoint {
    /// The pairs, as indices into the analysis's pairs. For a joint made: every pair with a sheet
    /// on the joint line (a wall split by the others is several pairs), in increasing order. For
    /// one not made: two pairs; when the build names it in its warning, the pair whose sheet it
    /// names first, then the pair it meets; when the build would fail, or the two sheets share no
    /// stretch of the line, the lower index first. For one not read: two pairs, the lower index
    /// first.
    pub pairs: Vec<usize>,
    /// How their sheets meet.
    pub kind: FlatJointKind,
}

/// How the sheets of flat walls meet ([`FlatJoint`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FlatJointKind {
    /// Joined on the line the walls' halfway planes meet in, from `ends[0]` to `ends[1]` (mm):
    /// the sheets' edges there were moved onto it, or the line runs across a sheet that goes on
    /// past it on both sides. `meet` says how the walls meet: a corner (L), a wall ending on
    /// another (T), two walls crossing (X), or three walls or more. `warning` is what the build's
    /// warning still says about it (a sheet the line runs across has no edge of its own there, and
    /// the build names the joint not made on that sheet), when it says anything: "on the sheet of
    /// faces [a, b]: " and then the build's note on that sheet word for word, several joined by
    /// "; ". Every joint made that holds both pairs the note names carries it.
    Made { meet: WallsMeet, ends: [[f64; 3]; 2], warning: Option<String> },
    /// Not joined: why, in words (when the build's warning names it, it does on the first pair's
    /// sheet).
    Open(String),
    /// Not known: the survey could not read how the build joins these walls, why in words (a
    /// reading of the joint lines that was refused). The build may still join them; nothing is
    /// said either way.
    Unread(String),
}

/// A round sheet's end at a [`JointKind::Circle`] joint: the round pair and the flat one (indices
/// into the pairs read), a point on the end's edge of the sheet (its face's edge carried onto the
/// halfway radius) and how far along the axis the joint's plane lies from it. An edge between a
/// face two flat pairs share and the round wall gives one end for each flat pair.
#[derive(Clone, Copy, Debug)]
struct RoundEnd {
    round: usize,
    flat: usize,
    at: [f64; 3],
    distance: f64,
}

/// The joints between the flat and the round walls of `pairs`, and between two round walls,
/// read on the body's edges between their faces, and the ends of the round sheets that the
/// circle joints carry to their planes.
/// The kernel decides every geometric question: whether the faces meet tangentially, where the
/// halfway plane meets the halfway cylinder, how far an end lies from it.
fn round_joints(body: &Body, q: &Query, pairs: &[Pair]) -> (Vec<Joint>, Vec<RoundEnd>) {
    let mut joints: Vec<Joint> = Vec::new();
    let mut ends: Vec<RoundEnd> = Vec::new();
    let tol = (body.size() * 1e-6).max(1e-6);
    for &Between { faces: [fa, fb], middle, smooth } in &edges_between(body, q, pairs) {
        // The kernel decides whether the two faces meet tangentially along the edge: asked
        // already for every edge a joint is read on (`edges_between`), else for this one alone.
        let is_tangent = || middle.is_some_and(|m| smooth.unwrap_or_else(|| smooth_all(body, &[m]).is_some_and(|s| s.first() == Some(&true))));
        for (flat_face, round_face) in [(fa, fb), (fb, fa)] {
            for (fi, pf) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(&flat_face)) {
                for (ri, pr) in pairs.iter().enumerate().filter(|(_, p)| p.faces.contains(&round_face)) {
                    let (Some(round), Wall::Round { axis_point, axis, inner, outer }) = (&pr.round, pr.wall) else { continue };
                    let tangent = is_tangent();
                    let radius = 0.5 * (inner + outer);
                    let met = plane_meets_cylinder(&pf.mid, axis_point, axis, radius);
                    let kind = match (&met, tangent) {
                        (_, true) => JointKind::Tangent,
                        // A circle joint needs a wall that goes all the way round: `whole` says
                        // only that its two faces cover the same part of it.
                        (Ok(Some(PlaneCylinder::Ellipse { ellipse, square: true, .. })), false) if round.whole && round.full => {
                            JointKind::Circle { centre: ellipse.centre, radius }
                        }
                        (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) if round.whole => JointKind::Open(
                            "the round wall does not go all the way round its axis (the joint is an arc of a circle): not joined yet".to_string(),
                        ),
                        (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) => {
                            JointKind::Open("the round wall is not built (see its pair's notes)".to_string())
                        }
                        (Ok(Some(PlaneCylinder::Ellipse { .. })), false) => JointKind::Open(
                            "they meet at an angle, the flat wall across the round wall's axis at a slant (the joint is an ellipse): not joined yet".to_string(),
                        ),
                        (Ok(Some(PlaneCylinder::Lines(_))), false) => JointKind::Open(
                            "they meet at an angle, the flat wall along the round wall's axis (the joint is a straight line on the round sheet): not joined yet".to_string(),
                        ),
                        (Ok(None), false) => JointKind::Open("they meet at an angle, and their halfway surfaces do not meet".to_string()),
                        (Err(err), false) => JointKind::Open(format!("they meet at an angle, and where their halfway surfaces meet could not be read: {err}")),
                    };
                    // The sheet face's edge on the flat wall is an end of the round sheet: carried
                    // along the axis to the flat wall's halfway plane.
                    if let (JointKind::Circle { .. }, Some(m)) = (&kind, middle)
                        && round_face == round.sheet_face
                    {
                        let distance = along_axis_to_plane(&pf.mid, array(m), axis).ok().flatten();
                        let at = onto_cylinder(axis_point, axis, radius, array(m)).ok();
                        // One end per flat wall: two flat pairs sharing the face on this edge (a
                        // plate stepped underneath) each keep theirs, and the build carries the
                        // end only to the one its sheet is joined to.
                        if let (Some(distance), Some(at)) = (distance, at)
                            && distance.abs() > tol
                            && !ends.iter().any(|x| x.round == ri && x.flat == fi && near(x.at, at, tol * 100.0))
                        {
                            ends.push(RoundEnd { round: ri, flat: fi, at, distance: distance.abs() });
                        }
                    }
                    record(&mut joints, [fi, ri], kind);
                }
            }
        }
        // Two round walls meeting on this edge (a branch pipe on a tube): not joined yet, and
        // said so, each two walls once (the lower index first). Pairs sharing a face are one wall
        // split along it (a tube's outside cut in two by a ring), not two walls meeting.
        if fa == fb {
            continue;
        }
        for (ia, pa) in pairs.iter().enumerate().filter(|(_, p)| p.is_round() && p.faces.contains(&fa)) {
            for (ib, pb) in pairs.iter().enumerate().filter(|(_, p)| p.is_round() && p.faces.contains(&fb)) {
                if ia == ib || pa.faces.iter().any(|f| pb.faces.contains(f)) {
                    continue;
                }
                let kind = if is_tangent() {
                    JointKind::Tangent
                } else {
                    JointKind::Open("two round walls meet (the joint is a curve on both round sheets): not joined yet".to_string())
                };
                record(&mut joints, [ia.min(ib), ia.max(ib)], kind);
            }
        }
        // A freeform wall meeting any other wall on this edge: its sheet is one face's offset,
        // whose edges are not moved onto another sheet yet.
        for (ia, pa) in pairs.iter().enumerate().filter(|(_, p)| p.faces.contains(&fa)) {
            for (ib, pb) in pairs.iter().enumerate().filter(|(_, p)| p.faces.contains(&fb)) {
                if ia == ib || (pa.free.is_none() && pb.free.is_none()) || pa.faces.iter().any(|f| pb.faces.contains(f)) {
                    continue;
                }
                let kind = if is_tangent() {
                    JointKind::Tangent
                } else {
                    JointKind::Open("a freeform wall meets another wall (the joint is a curve on its sheet): not joined yet".to_string())
                };
                record(&mut joints, [ia.min(ib), ia.max(ib)], kind);
            }
        }
    }
    (joints, ends)
}

#[cfg(test)]
thread_local! {
    /// How many times [`smooth_all`] has asked the kernel on this thread.
    static SMOOTH_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// An edge of the body between two faces, as [`round_joints`] reads a joint on it: its faces,
/// the point halfway along it and, where it was asked, whether its faces meet tangentially there.
#[derive(Clone, Copy)]
struct Between {
    faces: [usize; 2],
    middle: Option<Vec3>,
    smooth: Option<bool>,
}

/// The edges of `body` between two faces, in the body's order, with whether the faces meet
/// tangentially at the middle of each edge a joint of `pairs` is read on ([`asks_tangent`]).
/// [`smooth_picks`] takes the body's whole mesh and kernel form on every call, so those middles
/// are asked in one call rather than one call each.
///
/// The answers are those of a call for each middle alone, bit for bit. The kernel resolves each
/// pick to its edge on its own, against the same mesh and edge flags, and decides each edge's
/// smoothness on its own, on its own budget of points: a pick's answer does not depend on the
/// others. A call that fails fails for all its picks (a pick that is not finite or finds no
/// edge, a mesh body, a cancel): then nothing is filled in, and [`round_joints`] asks each middle
/// alone, as before. Only finite middles are asked together (one that is not is refused alone).
fn edges_between(body: &Body, q: &Query, pairs: &[Pair]) -> Vec<Between> {
    let mut between: Vec<Between> = (0..body.edge_count())
        .filter_map(|e| {
            let on = q.edge_faces(e);
            let [fa, fb] = on.as_slice() else { return None };
            let middle = q.edge_interval(e).and_then(|[t0, t1]| q.edge_at(e, 0.5 * (t0 + t1))).map(|(m, _)| m);
            Some(Between { faces: [*fa, *fb], middle, smooth: None })
        })
        .collect();
    let asked: Vec<(usize, Vec3)> =
        between.iter().enumerate().filter_map(|(i, b)| b.middle.filter(|m| m.is_finite() && asks_tangent(pairs, b.faces)).map(|m| (i, m))).collect();
    if asked.is_empty() {
        return between;
    }
    let picks: Vec<Vec3> = asked.iter().map(|&(_, m)| m).collect();
    if let Some(smooth) = smooth_all(body, &picks).filter(|s| s.len() == asked.len()) {
        for (&(i, _), s) in asked.iter().zip(smooth) {
            if let Some(b) = between.get_mut(i) {
                b.smooth = Some(s);
            }
        }
    }
    between
}

/// Whether [`round_joints`] asks if the faces meet tangentially on an edge between `faces`: a
/// flat pair holds one face and a round pair with a round wall the other, or two round pairs
/// sharing no face hold one each.
fn asks_tangent(pairs: &[Pair], [fa, fb]: [usize; 2]) -> bool {
    let flat = |f: usize| pairs.iter().any(|p| p.round.is_none() && p.faces.contains(&f));
    let round = |f: usize| pairs.iter().any(|p| p.round.is_some() && matches!(p.wall, Wall::Round { .. }) && p.faces.contains(&f));
    // Two round walls, or a freeform wall and any other, sharing no face.
    let meeting = |first: &dyn Fn(&Pair) -> bool, second: &dyn Fn(&Pair) -> bool| {
        fa != fb
            && pairs.iter().enumerate().any(|(ia, pa)| {
                pa.faces.contains(&fa)
                    && pairs.iter().enumerate().any(|(ib, pb)| {
                        ia != ib && pb.faces.contains(&fb) && first(pa) && second(pb) && !pa.faces.iter().any(|f| pb.faces.contains(f))
                    })
            })
    };
    let rounds = || meeting(&|p| p.is_round(), &|p| p.is_round());
    let free = || meeting(&|p| p.free.is_some(), &|_| true) || meeting(&|_| true, &|p| p.free.is_some());
    (flat(fa) && round(fb)) || (flat(fb) && round(fa)) || rounds() || free()
}

/// [`smooth_picks`] for `picks`, `None` where the kernel refuses them.
fn smooth_all(body: &Body, picks: &[Vec3]) -> Option<Vec<bool>> {
    #[cfg(test)]
    SMOOTH_ASKS.set(SMOOTH_ASKS.get() + 1);
    smooth_picks(body, picks).ok()
}

/// Records the joint of `pairs` read on one edge. A joint read on several edges keeps the first
/// reading, unless a later edge finds the faces at an angle where the first found them tangent.
fn record(joints: &mut Vec<Joint>, pairs: [usize; 2], kind: JointKind) {
    match joints.iter_mut().find(|j| j.pairs == pairs) {
        Some(j) => {
            if j.kind == JointKind::Tangent && kind != JointKind::Tangent {
                j.kind = kind;
            }
        }
        None => joints.push(Joint { pairs, kind }),
    }
}

/// What every pairing step looks at: the body, a query on its record, the options and the
/// distance under which two points count as one.
#[derive(Clone, Copy)]
struct Look<'a> {
    body: &'a Body,
    q: &'a Query<'a>,
    opts: &'a Options,
    tol: f64,
    /// The exact points of every edge of the body (each edge's ends and seven between).
    samples: &'a [([f64; 3], usize)],
}

/// The nearest face looking back at a face, by how it failed: nearer than the thinnest wall
/// asked for, farther than the thickest, or within the limits with no area shared.
#[derive(Clone, Copy, Default, PartialEq)]
struct Nearest {
    too_thin: Option<f64>,
    too_far: Option<f64>,
    no_overlap: Option<f64>,
    /// The least steep face looking back past the largest draft: its draft and the wall's
    /// thinnest.
    steep: Option<(f64, f64)>,
}

fn nearer(slot: &mut Option<f64>, gap: f64) {
    *slot = Some(slot.map_or(gap, |x| x.min(gap)));
}

/// Records a wall `gap` thick past the analysis's limit in `beyond` (sorted, thinnest first).
/// Every cluster lies within the limit plus the slack, so a wall past `past` (1% and twice the
/// slack beyond that) is told apart from each of them: of those only the thinnest is kept. Those
/// up to `past` are all kept, as some clusters can tell them apart and others cannot.
fn note_beyond(beyond: &mut Vec<f64>, gap: f64, past: f64) {
    if gap > past {
        match beyond.last_mut() {
            Some(last) if *last > past => *last = last.min(gap),
            _ => beyond.push(gap),
        }
        return;
    }
    let at = beyond.partition_point(|t| *t < gap);
    if beyond.get(at) != Some(&gap) {
        beyond.insert(at, gap);
    }
}

/// A planar face as the analysis sees it.
struct Flat {
    plane: Plane,
    out: Vec3,
    region: Region2,
}

/// A cylindrical face as the analysis sees it: its cylinder, with the side its material lies on
/// read from the record (the kernel's `face_surface` does not say which side).
struct RoundFace {
    cylinder: CylinderFace,
    axis: Vec3,
}

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn vec3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn frame_of(p: &Plane) -> Frame {
    Frame { origin: array(p.origin), x: array(p.x), y: array(p.y) }
}

fn ops_err(what: &str) -> impl Fn(MidRefused) -> DocError + '_ {
    move |e| ops_error(what, e)
}

/// Whether the ops error `e` stopped the work (cancelled, out of fuel, or a call made inside
/// another) rather than refused the input.
fn stops(e: &MidRefused) -> bool {
    e.stopped
}

/// The doc error for the ops error `e`, met at `what`. Work that was stopped ([`stops`]) is the
/// kernel's failure, [`DocError::Kernel`]; a refusal of the input is [`DocError::Invalid`]. Every
/// ops error here is mapped through this, so the survey [`flat_joints`] reads tells the two apart
/// ([`stopped`]) and passes a stop on rather than listing it as a joint not made.
fn ops_error(what: impl std::fmt::Display, e: MidRefused) -> DocError {
    let words = format!("midsurface: {what}: {e}");
    if stops(&e) { DocError::Kernel(KernelError::Stopped(words)) } else { DocError::Invalid(words) }
}

/// The kernel's error `e` from a step of the freeform walls, or `refused(e)` when it is not work
/// that was stopped: a cancelled or out-of-fuel call passes on as the kernel's
/// ([`DocError::Kernel`], as [`ops_error`] passes on a stop), never as a note, a point not held or
/// a refusal of the wall.
fn stop_or(e: KernelError, refused: impl FnOnce(KernelError) -> DocError) -> DocError {
    if matches!(e, KernelError::Stopped(_)) { DocError::Kernel(e) } else { refused(e) }
}

/// What the kernel answered, `None` for a refusal: work that was stopped is the error ([`stop_or`]).
fn unless_stopped<T>(answer: std::result::Result<T, KernelError>) -> Result<Option<T>> {
    match answer {
        Ok(t) => Ok(Some(t)),
        Err(e @ KernelError::Stopped(_)) => Err(DocError::Kernel(e)),
        Err(_) => Ok(None),
    }
}

/// Whether `e`, from the sheets' construction, is work that was stopped ([`ops_error`]): the only
/// kernel failure it gives. Its refusals of the geometry are [`DocError::Invalid`].
fn stopped(e: &DocError) -> bool {
    matches!(e, DocError::Kernel(_))
}

/// The faces' edges of face `f`, in its loops' order.
fn face_edges(q: &Query, f: usize) -> Vec<usize> {
    q.face_loops(f)
        .into_iter()
        .flatten()
        .flat_map(|l| match l {
            TopoLoop::Edges(edges) => edges,
            TopoLoop::Vertex(_) => Vec::new(),
        })
        .map(|(e, _)| e as usize)
        .collect()
}

fn round_face(body: &Body, q: &Query, f: usize, tol: f64) -> Option<RoundFace> {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, f) else { return None };
    let axis: Vec3 = *axis;
    // A point of the face (halfway along its first edge), and the face's outward normal there.
    let e = *face_edges(q, f).first()?;
    let [t0, t1] = q.edge_interval(e)?;
    let (p, _) = q.edge_at(e, 0.5 * (t0 + t1))?;
    let n = q.face_normal(f, q.face_uv(f, p, tol)?)?;
    let cylinder = CylinderFace {
        axis_point: array(origin),
        axis: array(axis),
        radius,
        // The kernel reads the side from the outward normal there: pointing away from the axis,
        // the material is toward it.
        material_toward_axis: material_toward_axis(array(origin), array(axis), array(p), array(n)).ok()?,
    };
    Some(RoundFace { cylinder, axis })
}

/// A point inside face `f`, decided on the face by the kernel: a flat face's region's inner
/// point; a round face's first edge's middle, moved a little along the axis or round it, onto
/// whichever side the face lies.
/// `None` when the kernel names none; work that was stopped is the error.
fn inside_point(body: &Body, q: &Query, f: usize, flat: Option<&Flat>, axis: Option<Vec3>, tol: f64) -> Result<Option<[f64; 3]>> {
    if let Some(flat) = flat {
        let p = flat.region.interior_point();
        return Ok(ms::from_frame(&frame_of(&flat.plane), [p.x, p.y]).ok());
    }
    let start = || {
        let axis = axis?;
        let e = *face_edges(q, f).first()?;
        let [t0, t1] = q.edge_interval(e)?;
        let (p, tangent) = q.edge_at(e, 0.5 * (t0 + t1))?;
        Some((p, round_directions(array(axis), array(tangent)).ok()?))
    };
    let Some((p, directions)) = start() else { return Ok(None) };
    // A narrow wall (a short band, a small radius in a large body) holds no probe a thousandth of
    // the body out: each failed round tries a quarter as far, down to ten times the slack.
    let floor = tol * 10.0;
    for step in std::iter::successors(Some((body.size() * 1e-3).max(floor)), |s| Some(s * 0.25).filter(|s| *s >= floor)) {
        for d in &directions {
            if let Some(at) = unless_stopped(body.point_lies_on_face(f, p + vec3(*d) * step, step * 0.5))?.flatten() {
                return Ok(Some(array(at)));
            }
        }
    }
    Ok(None)
}

/// A side of a face's polygon ([`polygon_region`]): the edge it was read from and its two ends.
type RimOn = (usize, [f64; 2], [f64; 2]);

/// Face `f`'s loops read in `frame` as closed polygons through its edges' exact points (a
/// straight edge gives its two ends; a curved one the kernel's points at `sag`, a sample, not a
/// bound: an S-bend in a spline edge can stand off its chords by more), in each loop's order:
/// the largest loop the outline, the others its holes. A loop whose points at `sag` enclose no
/// area (fewer than three: a lens-shaped hole of two shallow arcs, each read as its two ends; or
/// three in a line: a shallow arc's start and the two halves of a straight chord across it) is
/// read again at a quarter of the sag, and again, until its polygon encloses some (more than a
/// millionth of `sag` squared). `None` when an edge cannot be read or a loop still encloses
/// none: never a loop left out, nor one kept with no area. Also each side of the polygons with
/// the edge it was read from.
fn polygon_region(q: &Query, f: usize, frame: &Frame, sag: f64) -> Option<(Region2, Vec<RimOn>)> {
    let read_loop = |edges: &[(u32, bool)], sag: f64| -> Option<Vec<(Vec2, usize)>> {
        let mut points: Vec<(Vec2, usize)> = Vec::new();
        for &(e, forward) in edges {
            let mut read = q.edge_points(e as usize, sag)?;
            if !forward {
                read.reverse();
            }
            // Each edge's last point is the next one's first (a closed edge's, its own first).
            let n = read.len().saturating_sub(1);
            for (_, p) in read.into_iter().take(n) {
                let [x, y] = ms::in_frame(frame, array(p)).ok()?;
                points.push((Vec2::new(x, y), e as usize));
            }
        }
        Some(points)
    };
    let polygon = |points: &[(Vec2, usize)]| Loop2::polygon(&points.iter().map(|(p, _)| *p).collect::<Vec<_>>());
    let mut loops: Vec<Loop2> = Vec::new();
    let mut rims: Vec<RimOn> = Vec::new();
    for l in q.face_loops(f)? {
        let TopoLoop::Edges(edges) = l else { continue };
        let points = std::iter::successors(Some(sag), |s| Some(s * 0.25))
            .take(12)
            .map(|s| read_loop(&edges, s))
            .find(|p| p.as_ref().is_none_or(|p| p.len() >= 3 && polygon(p).signed_area().abs() > sag * sag * 1e-6))??;
        rims.extend(points.iter().zip(points.iter().cycle().skip(1)).map(|((p, e), (next, _))| (*e, [p.x, p.y], [next.x, next.y])));
        loops.push(polygon(&points));
    }
    loops.sort_by(|x, y| y.signed_area().abs().total_cmp(&x.signed_area().abs()));
    let mut it = loops.into_iter();
    let outer = it.next()?.ccw();
    Some((Region2 { outer, holes: it.map(|h| h.ccw().reversed()).collect() }, rims))
}

/// The exact points of face `f`'s edges as its outline is read: each edge's points at `sag` (a
/// straight edge's two ends; a curved edge's a sample, as [`polygon_region`] reads them), a traced
/// intersection edge's included. `None` when an edge cannot be read.
fn outline_points(q: &Query, f: usize, sag: f64) -> Option<Vec<[f64; 3]>> {
    let mut points = Vec::new();
    for e in face_edges(q, f) {
        points.extend(q.edge_points(e, sag)?.into_iter().map(|(_, p)| array(p)));
    }
    Some(points)
}

/// Whether every edge of face `f` is a straight line, as the record names its curve.
fn straight_edged(q: &Query, f: usize) -> bool {
    face_edges(q, f).into_iter().all(|e| q.edge_is_line(e))
}

/// Whether edge `e` is straight: the record names its curve a line, or the two faces it joins are
/// planes that cross. Their edge lies on the line they meet in, whatever curve a build stored for
/// it (a tapered extrude's corners are not stored as lines).
fn straight_edge(body: &Body, q: &Query, e: usize) -> bool {
    if q.edge_is_line(e) {
        return true;
    }
    let plane = |f: usize| match face_surface(body, f) {
        Some(FaceSurface::Plane { normal, point }) => Some(OutwardPlane { point: array(point), outward: array(normal.vec()) }),
        _ => None,
    };
    let [f, g] = q.edge_faces(e)[..] else { return false };
    plane(f).zip(plane(g)).is_some_and(|(a, b)| matches!(planes_meeting(&a, &b), Ok(Some(_))))
}

/// The exact points of face `f`'s edges: each edge's ends and seven points between (an arc's
/// bulge shows). `None` when an edge cannot be read.
fn edge_points(q: &Query, f: usize) -> Option<Vec<[f64; 3]>> {
    let mut points = Vec::new();
    for e in face_edges(q, f) {
        let [t0, t1] = q.edge_interval(e)?;
        for k in 0..=8 {
            let t = t0 + (t1 - t0) * (f64::from(k) / 8.0);
            points.push(array(q.edge_at(e, t)?.0));
        }
    }
    Some(points)
}

/// The area regions `x` and `y` (outlines without holes, charted on one cylinder chart) have in
/// common round the axis. The charts unwrap each outline on its own turn, so `y` is also compared
/// a turn either way; the three turned copies do not overlap, so their shares add up.
fn common_round(x: &[Region2], y: &[Region2], slack: f64, what: &str) -> Result<f64> {
    if x.is_empty() || y.is_empty() {
        return Ok(0.0);
    }
    let mut common = 0.0;
    for turns in [-1.0, 0.0, 1.0] {
        let turned = solidcraft_feature_sheet_metal::Rigid2::shifted(Vec2::new(0.0, turns * std::f64::consts::TAU));
        let moved: Vec<Region2> = y.iter().map(|r| Region2 { outer: turned.loop2(&r.outer), holes: Vec::new() }).collect();
        let shared = planar_regions_boolean(x, &moved, BoolOp::Intersect, slack)
            .map_err(|e| DocError::Invalid(format!("midsurface: {what} compared round their axis: {e}")))?;
        common += shared.iter().map(|r| r.area()).sum::<f64>();
    }
    Ok(common)
}

/// Whether every loop of each of the two faces `faces` reaches the other face, read on the
/// body's topology (no geometry): some edge of the loop is shared with the other face, or with a
/// face that borders it. A hole drilled through the wall has its bore's face on both; a blind
/// pocket's mouth (or a boss's foot) leads only to its own side and floor, so it is an opening in
/// one face only, which the outer face's offset would carry as a hole the wall has not. (A chart
/// cannot be used here: a hole a drill cuts in a cylinder is a curve no chart loop holds.)
///
/// A loop whose every edge borders a plane square to the wall's axis is the wall's end where it
/// stands on a flat face (a tube on a plate, a bore's floor, a ring round it): no opening either.
fn openings_match(look: &Look, faces: [usize; 2], axis_point: [f64; 3], axis: [f64; 3]) -> bool {
    let q = look.q;
    let borders = |g: usize, other: usize| face_edges(q, g).into_iter().any(|e| q.edge_faces(e).contains(&other));
    let reaches = |f: usize, other: usize| {
        let Some(loops) = q.face_loops(f) else { return false };
        loops.iter().all(|l| match l {
            TopoLoop::Edges(edges) => {
                edges.iter().any(|&(e, _)| q.edge_faces(e as usize).into_iter().any(|g| g == other || (g != f && borders(g, other))))
                    || edges.iter().all(|&(e, _)| q.edge_faces(e as usize).into_iter().any(|g| g != f && square_plane(look, g, axis_point, axis)))
            }
            TopoLoop::Vertex(_) => true,
        })
    };
    reaches(faces[0], faces[1]) && reaches(faces[1], faces[0])
}

/// Whether face `g` is a plane square to the axis through `axis_point` along `axis` (the
/// kernel decides, within its angular tolerance).
fn square_plane(look: &Look, g: usize, axis_point: [f64; 3], axis: [f64; 3]) -> bool {
    let Some((plane, out)) = planar_face(look.body, look.q, g, look.tol) else { return false };
    let on = OutwardPlane { point: array(plane.origin), outward: array(out) };
    matches!(plane_meets_cylinder(&on, axis_point, axis, 1.0), Ok(Some(PlaneCylinder::Ellipse { square: true, .. })))
}

/// The body's round faces: each face's cylinder (`None` for the others), and the round ones as
/// (radius, index) sorted by radius, so that "is anything between these two radii?" looks only
/// between them.
struct Rounds {
    faces: Vec<Option<RoundFace>>,
    radii: Vec<(f64, usize)>,
}

impl Rounds {
    fn new(faces: Vec<Option<RoundFace>>) -> Rounds {
        let mut radii: Vec<(f64, usize)> = faces.iter().enumerate().filter_map(|(g, c)| c.as_ref().map(|c| (c.cylinder.radius, g))).collect();
        radii.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        Rounds { faces, radii }
    }
}

/// A face among `rounds` (not one of `faces`) on the wall's axis whose radius lies strictly
/// between the wall's `inner` and `outer` and whose outline overlaps the first face's `chart`
/// (its outline, holes filled) round the axis: a gap or another wall between the two faces, not
/// material. Its index and radius. Only the faces between the two radii are looked at, nearest
/// the inner first: nested tubes do not make every pair read every cylinder.
fn round_between(look: &Look, rounds: &Rounds, faces: [usize; 2], chart: &Region2, inner: f64, outer: f64) -> Result<Option<(usize, f64)>> {
    let Look { body, q, tol, .. } = *look;
    let Some(Some(a)) = rounds.faces.get(faces[0]) else { return Ok(None) };
    // The kernel decides "on the same axis": `c` taken as an outer face faces the inner one.
    let inside = CylinderFace { radius: inner, material_toward_axis: false, ..a.cylinder };
    let slack = tol.clamp(1e-9, 1e-4);
    let from = rounds.radii.partition_point(|(r, _)| *r <= inner + tol);
    let candidates = rounds.radii.iter().skip(from).take_while(|(r, _)| *r < outer - tol);
    for (g, c) in candidates.filter_map(|(_, g)| rounds.faces.get(*g).and_then(Option::as_ref).map(|c| (*g, c))) {
        if faces.contains(&g) {
            continue;
        }
        let probe = CylinderFace { material_toward_axis: true, ..c.cylinder };
        if facing_cylinders(&inside, &probe).map_err(|e| ops_err(&format!("faces {} and {g}", faces[0]))(e))?.is_none() {
            continue;
        }
        let Some(chart_c) = cylinder_chart_in(body, q, g, faces[0], tol) else { continue };
        let what = format!("faces {} and {g}", faces[0]);
        if common_round(std::slice::from_ref(chart), &[filled(&chart_c)], slack, &what)? > tol * tol {
            return Ok(Some((g, c.cylinder.radius)));
        }
    }
    Ok(None)
}

/// What lies inside the round wall between faces `faces` (radii `inner` and `outer` about
/// `cylinder`'s axis), of any surface: a void or another face the sheet would span, as a note for
/// review; `None` when the wall is clear. Any other face has edges there: an exact point of an
/// edge strictly between the two radii (more than a margin from each) and well within the wall (the
/// kernel finds the nearest points of both faces a thickness apart through it, and through it moved
/// a quarter of the thickness along the axis or round it) is one. The edges of the two faces
/// and of every face bordering them are the wall's rims and bores, not inside it. An edge or a
/// point the kernel cannot read leaves the wall unchecked, which is said too.
fn edge_in_round_wall(look: &Look, faces: [usize; 2], outer_face: usize, cylinder: &CylinderFace, inner: f64, outer: f64) -> Option<String> {
    let Look { body, q, tol, .. } = *look;
    let inner_face = if faces[0] == outer_face { faces[1] } else { faces[0] };
    let margin = (tol * 100.0).min((outer - inner) * 0.25);
    let shell = Wall::Round { axis_point: cylinder.axis_point, axis: cylinder.axis, inner: inner + margin, outer: outer - margin };
    let mut near: Vec<usize> = faces.to_vec();
    for f in faces {
        for e in face_edges(q, f) {
            near.extend(q.edge_faces(e));
        }
    }
    let unchecked =
        |what: String| Some(format!("unchecked: {what} could not be tested for whether it lies inside the round wall of faces {faces:?}"));
    // The axis must have a direction to step along (the kernel's reading, as `wall_steps` needs).
    if round_directions(cylinder.axis, [0.0; 3]).is_err() {
        return unchecked("its axis".to_string());
    }
    let nudge = (outer - inner) * 0.25;
    let reach = outer - inner + tol;
    // Inside the wall, the nearest points of the two faces lie on one line through the point,
    // the wall's thickness apart: past the wall's end (beside it) they are its rims, and farther.
    // The outer face's nearest point when the point is inside; `Err` when the kernel cannot tell.
    let within = |p: Vec3| -> std::result::Result<Option<Vec3>, ()> {
        let on_outer = body.point_lies_on_face(outer_face, p, reach).map_err(|_| ())?;
        let on_inner = body.point_lies_on_face(inner_face, p, reach).map_err(|_| ())?;
        Ok(on_outer.zip(on_inner).filter(|(o, i)| p.dist(*o) + p.dist(*i) <= outer - inner + tol).map(|(o, _)| o))
    };
    for e in 0..body.edge_count() {
        if q.edge_faces(e).into_iter().any(|g| near.contains(&g)) {
            continue;
        }
        let Some([t0, t1]) = q.edge_interval(e) else { return unchecked(format!("edge {e}")) };
        for k in 0..=8 {
            let Some((p, _)) = q.edge_at(e, t0 + (t1 - t0) * (f64::from(k) / 8.0)) else { return unchecked(format!("edge {e}")) };
            match ms::wall_holds(&shell, &[array(p)], 0.0) {
                Ok(false) => continue,
                Ok(true) => {}
                Err(_) => return unchecked(format!("edge {e}")),
            }
            let o = match within(p) {
                Ok(Some(o)) => o,
                Ok(None) => continue,
                Err(()) => return unchecked(format!("edge {e}")),
            };
            // Well inside, not on the wall's end or its sides: moved a quarter of the thickness
            // along the axis or round it (the kernel's directions, across being toward `o`), either
            // way, the point is still inside.
            let Ok(steps) = wall_steps(cylinder.axis, array(o - p)) else { return unchecked(format!("edge {e}")) };
            let mut all = true;
            for d in steps {
                match within(p + vec3(d) * nudge) {
                    Ok(Some(_)) => {}
                    Ok(None) => all = false,
                    Err(()) => return unchecked(format!("edge {e}")),
                }
            }
            if all {
                return Some(format!(
                    "blocked: an edge of the body runs inside the round wall of faces {faces:?} at ({:.3}, {:.3}, {:.3}): a void or another face lies between them",
                    p.x, p.y, p.z
                ));
            }
        }
    }
    None
}

/// A chart region's extent: its x range and its y range.
fn extent(r: &Region2, tol: f64) -> Option<([f64; 2], [f64; 2])> {
    let poly = r.outer.polyline(tol);
    let mut it = poly.iter();
    let first = it.next()?;
    let (mut x, mut y) = ([first.x, first.x], [first.y, first.y]);
    for p in it {
        x = [x[0].min(p.x), x[1].max(p.x)];
        y = [y[0].min(p.y), y[1].max(p.y)];
    }
    Some((x, y))
}

/// The pair of two coaxial cylinders `a` and `b`, or `None` when their outlines, read on one
/// chart, share no area. The sheet is the outer face offset half the wall inward, so only faces
/// with the same extent along the axis and the same sweep round it (a tube, a bend) are trusted:
/// others are listed for review, not built.
fn round_pair(
    look: &Look,
    rounds: &Rounds,
    faces: [usize; 2],
    a: &RoundFace,
    b: &RoundFace,
    facing: &FacingCylinders,
    beside: Beside,
) -> Result<Option<Pair>> {
    let Look { body, q, opts, tol, .. } = *look;
    let Beside { thickness, uneven } = beside;
    let (mid_radius, apart) = (facing.mid_radius, facing.apart);
    let [outer_face, inner_face] = if a.cylinder.material_toward_axis { faces } else { [faces[1], faces[0]] };
    let mut notes = Vec::new();
    let len_tol = (body.size() * 1e-5).max(1e-6);
    let slack = tol.clamp(1e-9, 1e-4);
    let (inner, outer) = (a.cylinder.radius.min(b.cylinder.radius), a.cylinder.radius.max(b.cylinder.radius));
    let (ca, cb) = (cylinder_chart(body, q, faces[0], tol), cylinder_chart(body, q, faces[1], tol));
    let mut area = 0.0;
    let mut coverage = 0.0;
    let mut whole = false;
    let mut full = false;
    let mut sheet_face = outer_face;
    let mut holes = 0;
    let outline_a = ca.as_ref().and_then(|r| extent(r, tol).map(|e| (r, e)));
    // `b`'s axial range read in `a`'s coordinates (its origin may differ, and its axis run the
    // other way), by the kernel.
    let outline_b = cb
        .as_ref()
        .and_then(|r| extent(r, tol).map(|e| (r, e)))
        .and_then(|(r, (x, y))| axial_range_in(&a.cylinder, &b.cylinder, x).ok().map(|x| (r, (x, y))));
    match (outline_a, outline_b) {
        (Some((ra, (xa, ya))), Some((rb, (xb, yb)))) => {
            // The outlines (holes filled: an opening through both does not change which part of
            // the wall they cover), both on the first face's chart: the share of the smaller the
            // two have in common. The same sweep is not the same angles (0 to 90 degrees against
            // 45 to 135), and a whole turn's extent along the axis may differ from angle to
            // angle, so every pair is compared on the chart.
            let b_in_a = cylinder_chart_in(body, q, faces[1], faces[0], tol);
            let (fa, fb) = (filled(ra), filled(rb));
            let common = match &b_in_a {
                Some(r) => common_round(std::slice::from_ref(&fa), &[filled(r)], slack, &format!("the round faces {faces:?}"))?,
                None => 0.0,
            };
            // Both outlines read and nothing in common (a bore and an outside at different
            // places along the axis): no wall between them, as for two flat faces.
            if b_in_a.is_some() && common * mid_radius <= tol * tol {
                return Ok(None);
            }
            let (smaller, larger) = (fa.area().min(fb.area()), fa.area().max(fb.area()));
            coverage = (common / smaller.max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
            let (sweep_a, sweep_b) = (ya[1] - ya[0], yb[1] - yb[0]);
            let same_axial = (xa[0] - xb[0]).abs() <= len_tol && (xa[1] - xb[1]).abs() <= len_tol;
            let same_sweep = (sweep_a - sweep_b).abs() <= 1e-4;
            let same_angles = larger > 0.0 && common >= larger * (1.0 - 1e-3);
            let aligned = same_axial && same_sweep && same_angles;
            // One face's length along the axis within the other's, the same angles round it, and
            // all of the shorter one faced by the other: the wall is the shorter face's, and the
            // longer runs on past its ends only (a bore on through the plate a tube stands on).
            let within = |x: [f64; 2], y: [f64; 2]| x[0] >= y[0] - len_tol && x[1] <= y[1] + len_tol;
            let shorter = if within(xa, xb) {
                Some(faces[0])
            } else if within(xb, xa) {
                Some(faces[1])
            } else {
                None
            };
            let contained = !aligned && same_sweep && smaller > 0.0 && common >= smaller * (1.0 - 1e-3);
            let shorter = shorter.filter(|_| contained);
            // An opening in one face only has no partner across the wall: the sheet face's offset
            // would carry it as a hole the wall does not have (or miss one it has).
            let matched = openings_match(look, faces, a.cylinder.axis_point, a.cylinder.axis);
            whole = (aligned || shorter.is_some()) && matched;
            if let Some(f) = shorter {
                sheet_face = f;
            }
            // Of two rounds off concentric between the same two walls, one ends nearer the bend.
            // The walls reach only as far as both their faces do, so the sheet is the offset of
            // the round that ends where they do: the outer when the radii differ by more than the
            // wall is thick, else the inner.
            if apart > 0.0 && aligned && facing.thickness < thickness {
                sheet_face = inner_face;
            }
            let sheet_chart = if sheet_face == faces[0] { ca.as_ref() } else { cb.as_ref() };
            holes = sheet_chart.map_or(0, |r| r.holes.len());
            // The chart's angles: a whole turn, to the same 1e-4 rad the sweeps are compared to.
            let sheet_sweep = if sheet_face == faces[0] { sweep_a } else { sweep_b };
            full = whole && (sheet_sweep - std::f64::consts::TAU).abs() <= 1e-4;
            // A whole wall's sheet is the sheet face's offset, holes and all; of any other pair,
            // what the two outlines share (it is not built, and no more of the wall is in it).
            area = if whole { sheet_chart.map_or(0.0, |r| r.area()) } else { common };
            if (aligned || shorter.is_some()) && !matched {
                notes.push(format!(
                    "opening: faces {faces:?} have openings that do not match across the wall (a blind pocket or a boss in one face); a round wall with one is not built yet"
                ));
            }
            if let Some((g, r)) = round_between(look, rounds, faces, &fa, inner, outer)? {
                notes.push(format!(
                    "blocked: face {g}, round at radius {r:.3} on the same axis, lies between radii {inner:.3} and {outer:.3}: the two faces may be separate walls with a gap between"
                ));
            } else if let Some(note) = edge_in_round_wall(look, faces, outer_face, &a.cylinder, inner, outer) {
                notes.push(note);
            }
            if !aligned && shorter.is_none() {
                notes.push(format!(
                    "partial: the two faces differ in length along the axis ({:.3} to {:.3} against {:.3} to {:.3}), in the angles they sweep ({:.4} against {:.4} rad) or in how much of the wall they cover ({:.2}% in common); a sheet for part of a round wall is not built yet",
                    xa[0],
                    xa[1],
                    xb[0],
                    xb[1],
                    sweep_a,
                    sweep_b,
                    coverage * 100.0
                ));
            }
        }
        _ => notes.push("the faces' outlines could not be read round the axis".to_string()),
    }
    let allowed = free_tolerance(opts.mid_tolerance, thickness);
    if apart > allowed {
        whole = false;
        notes.push(format!(
            "varying: the two round faces' axes lie {apart:.4} mm apart, so the wall is not one thickness ({:.4} mm by the radii, up to {apart:.4} mm more or less), and a sheet of one thickness may lie further than the tolerance ({allowed:.4} mm) from the true mid-surface; it is not built",
            facing.thickness
        ));
    }
    if let Some([least, most]) = uneven {
        whole = false;
        notes.push(format!(
            "varying: the flat walls it runs into are not equally thick ({least:.4} and {most:.4} mm), so a sheet of one thickness does not end on both their sheets; it is not built"
        ));
    }
    // The radii of the wall the sheet is halfway through: those of the faces, or with the axes
    // apart the sheet face's and the one its thickness away, about the sheet face's own axis.
    let (inner, outer, sheet_radius) = if apart == 0.0 {
        (inner, outer, mid_radius)
    } else if sheet_face == outer_face {
        (outer - thickness, outer, outer - thickness * 0.5)
    } else {
        (inner, inner + thickness, inner + thickness * 0.5)
    };
    let (thinnest, thickest) = (thickness.min(facing.thickness - apart), thickness.max(facing.thickness + apart));
    let overlap_area = area * sheet_radius;
    let aspect = overlap_area.sqrt() / thickest;
    if aspect < opts.min_aspect * (1.0 - RATIO_TOL) {
        notes.push(format!(
            "chunky: spans about {:.1} times its thickness ({:.3} mm), below {:.1}; a shell may not represent it",
            aspect, thickest, opts.min_aspect
        ));
    }
    let confidence = if notes.is_empty() { Confidence::High } else { Confidence::Review };
    // Two rounds a hair off concentric are a bend's: a point on its end is its leg's as much, so
    // each is named well inside.
    let point = |f: usize, axis: Vec3| -> Result<Option<[f64; 3]>> {
        let well_inside = if apart > 0.0 { unless_stopped(body.point_inside_face(f))?.map(array) } else { None };
        if well_inside.is_some() { Ok(well_inside) } else { inside_point(body, q, f, None, Some(axis), tol) }
    };
    let (pa, pb) = (point(faces[0], a.axis)?, point(faces[1], b.axis)?);
    // As for two flat faces: a pair that cannot be named is left out, and the scan goes on.
    let (Some(pa), Some(pb)) = (pa, pb) else { return Ok(None) };
    // The axis its sheet turns about: the sheet face's, when the two faces' lie apart.
    let about = if apart > 0.0 && sheet_face == faces[1] { &b.cylinder } else { &a.cylinder };
    Ok(Some(Pair {
        faces,
        points: [pa, pb],
        thickness,
        thinnest,
        thickest,
        draft: 0.0,
        thickness_origin: about.axis_point,
        thickness_gradient: [0.0; 3],
        overlap_area,
        coverage,
        aspect,
        confidence,
        notes,
        filled_over: 0.0,
        filled: Vec::new(),
        marks: Vec::new(),
        explained: Vec::new(),
        bore_points: Vec::new(),
        mid: OutwardPlane { point: about.axis_point, outward: about.axis },
        frame: Plane::XY,
        out: Vec3::new(0.0, 0.0, 0.0),
        shared: Vec::new(),
        wall: Wall::Round { axis_point: about.axis_point, axis: about.axis, inner, outer },
        round: Some(Round { sheet_face, whole, full, holes }),
        free: None,
        chords: false,
        bridged: Vec::new(),
        rounds: None,
    }))
}

/// The thickness a round wall's sheet is made for, and what of the walls beside it speaks against
/// one ([`thickness_beside`]).
#[derive(Clone, Copy)]
struct Beside {
    thickness: f64,
    /// The thinnest and thickest of the flat walls it runs into, when they are not equally thick:
    /// no sheet halfway through one thickness then ends on both their halfway planes.
    uneven: Option<[f64; 2]>,
}

/// The thickness the sheet of the round wall `facing` between `faces` is made for, its two axes
/// apart: that of the flat walls along its axis it runs into (a bend's legs, their mean when they
/// differ), so that the sheets meet, when they are as thick as the round wall can be somewhere;
/// else the difference of the radii. A flat wall across the axis (a cup's floor) has a thickness
/// of its own.
fn thickness_beside(q: &Query, pairs: &[Pair], faces: [usize; 2], facing: &FacingCylinders, tol: f64) -> Beside {
    let [a, b] = faces.map(|f| neighbours(q, f));
    let across =
        |p: &Pair| matches!(plane_meets_cylinder(&p.mid, facing.axis_point, facing.axis, facing.mid_radius), Ok(Some(PlaneCylinder::Ellipse { .. })));
    let beside: Vec<f64> = pairs
        .iter()
        .filter(|p| p.round.is_none() && p.draft == 0.0)
        .filter(|p| p.faces.iter().any(|f| a.contains(f)) && p.faces.iter().any(|f| b.contains(f)))
        .filter(|p| (p.thickness - facing.thickness).abs() <= facing.apart + tol && !across(p))
        .map(|p| p.thickness)
        .collect();
    let Some(least) = beside.iter().copied().reduce(f64::min) else { return Beside { thickness: facing.thickness, uneven: None } };
    let most = beside.iter().copied().fold(least, f64::max);
    Beside { thickness: beside.iter().sum::<f64>() / beside.len() as f64, uneven: (most - least > tol).then_some([least, most]) }
}

/// What the freeform pass made of the kernel's reading of two faces ([`free_pair`]).
enum FreeRead {
    /// A wall.
    Pair(Box<Pair>),
    /// A face across, `gap` away, that makes no wall with it: tilted `steep` degrees apart past
    /// the largest draft, when that is why.
    Missed { gap: f64, steep: Option<f64> },
    /// Nothing across within reach.
    NoWall,
    /// The kernel refused to read them, in its words.
    Refused(String),
}

/// The least share of a face's points read that must meet the other face, on one face of the two
/// at least, for a freeform pair that is not whole to be listed for review: one cell of the
/// kernel's first, coarse reading (3 × 3), below which it does not read a pair further either.
const FREE_LEAST_SHARE: f64 = 1.0 / 9.0;

/// The limits the freeform pass reads walls with: the analysis's thicknesses, the largest draft
/// and slack, and the mid-surface tolerance asked for or each wall's default ([`free_tolerance`]).
fn free_limits(opts: &Options, tol: f64) -> WallLimits {
    let (tolerance, tolerance_share) = if opts.mid_tolerance > 0.0 { (opts.mid_tolerance, 0.0) } else { (FREE_TOLERANCE_CAP, FREE_TOLERANCE_SHARE) };
    WallLimits {
        min_thickness: opts.min_thickness,
        max_thickness: opts.max_thickness,
        max_draft_degrees: MAX_DRAFT_DEGREES,
        slack: tol,
        tolerance,
        tolerance_share,
    }
}

/// The share of the points read that met, over the two faces' interiors (0 with none read).
fn met_share(w: &OffsetWall) -> f64 {
    let [a, b] = &w.sides;
    let share = |met: usize, of: usize| if of == 0 { 0.0 } else { met as f64 / of as f64 };
    share(a.met, a.interior).min(share(b.met, b.interior))
}

/// The pair the kernel's reading `w` of two faces gives (module docs of
/// `solidcore::query::offset_wall`): a wall where points of both faces met the other, built
/// when every point read met, their holes match, nothing lies between them, and one face is
/// proved the other's offset within twice the wall's tolerance. Its sheet is then one face offset
/// halfway into the material, as a round wall's is, within the tolerance of the true mid-surface.
fn free_pair(look: &Look, w: &OffsetWall) -> Result<FreeRead> {
    let Look { body, opts, tol, .. } = *look;
    if let Some(why) = &w.refused {
        return Ok(FreeRead::Refused(why.clone()));
    }
    let faces = w.faces;
    let [sa, sb] = &w.sides;
    let draft = sa.draft_degrees.max(sb.draft_degrees);
    let (Some([mean, least, most]), [Some(pa), Some(pb)]) = (w.thickness, w.inside) else {
        // No point met: a face across that the balls touched square but too steep, thin or thick
        // (the kernel's nearest is only such a ball), else nothing across.
        return Ok(match w.nearest {
            Some(gap) if sa.steep > 0 && sa.steep >= sa.too_thin + sa.too_thick => FreeRead::Missed { gap, steep: Some(draft) },
            Some(gap) => FreeRead::Missed { gap, steep: None },
            None => FreeRead::NoWall,
        });
    };
    let whole = w.whole();
    // Points of each face met on less than a coarse cell's share (a ninth) of both faces: a touch
    // between two faces (a void's face near a wall's face), not a wall to review.
    let share = |m: usize, of: usize| if of == 0 { 0.0 } else { m as f64 / of as f64 };
    if !whole && share(sa.met, sa.interior).max(share(sb.met, sb.interior)) < FREE_LEAST_SHARE {
        return Ok(FreeRead::NoWall);
    }
    let (relation, exact) = match w.relation {
        WallRelation::Exact { thickness, bound } => (Some((thickness, bound)), true),
        WallRelation::Certified { thickness, bound } => (Some((thickness, bound)), false),
        WallRelation::Unproved => (None, false),
    };
    let thickness = relation.map_or(mean, |(t, _)| t);
    // The sheet is one face offset by half the wall, fitted within a quarter of the tolerance;
    // an analytic face's offset is analytic, exact, with no fit.
    // (`face_surface` gives a face's analytic surface, and nothing for any other)
    // A lemon (a turned barrel's side, #34092) is held as a spline and is fitted, as before it was
    // read as a torus.
    let analytic = faces.iter().all(|f| face_surface(body, *f).is_some_and(|s| !s.is_lemon()));
    let fit = if exact && analytic { 0.0 } else { free_fit(w.tolerance) };
    // Built only when the sheet, fit included, is proved within the tolerance itself.
    let deviation = relation.map(|(_, bound)| 0.5 * bound + fit).filter(|d| *d <= w.tolerance);
    let mut notes = Vec::new();
    let [ha, hb] = w.holes;
    if ha != hb {
        notes.push(format!(
            "opening: faces {faces:?} have {ha} and {hb} holes, openings that do not match across the wall (a blind pocket or a boss in one face); a freeform wall with one is not built yet"
        ));
    }
    if let Some((g, at)) = w.blocked {
        notes.push(format!(
            "blocked: face {g} lies between faces {faces:?} at ({:.3}, {:.3}, {:.3}): a void or another face lies between them",
            at[0], at[1], at[2]
        ));
    }
    if !(sa.whole() && sb.whole()) {
        notes.push(format!(
            "partial: of the points read, {} of {} inside face {} and {} of {} inside face {} face the other across the wall ({} of {} and {} of {} of their edges); a sheet for part of a freeform wall is not built yet",
            sa.met, sa.interior, faces[0], sb.met, sb.interior, faces[1], sa.edges_met, sa.edges, sb.edges_met, sb.edges
        ));
    }
    // Where the sheet ends: on the wall's rims. An analytic sheet is its whole surface cut by
    // them, made here so that a wall it cannot be made for is left for review.
    let mut ends = if whole { free_ends(look, faces, thickness, fit, exact && analytic) } else { Ok(FreeEnds::default()) };
    if let Ok(e) = &ends
        && !e.cut_at.is_empty()
        && let Err(why) = analytic_sheet(body, look.q, faces[0], pa, thickness, &e.rims, tol)?
    {
        ends = Err(why);
    }
    let ends = match ends {
        Ok(ends) => Some(ends),
        Err(why) => {
            notes.push(why);
            None
        }
    };
    if whole && deviation.is_none() {
        notes.push(format!(
            "varying: the wall runs from {least:.4} to {most:.4} mm thick where it was read, and one face is not proved the other's offset closely enough for a sheet of one thickness to lie within the tolerance ({:.4} mm) of the true mid-surface; it is not built (see its thickness field)",
            w.tolerance
        ));
    }
    if w.unproved_balls > 0 {
        notes.push(format!(
            "unchecked: {} of the balls read across the wall were not proved clear of the other face, so the thickness read there may be short",
            w.unproved_balls
        ));
    }
    // The sheet's area as the mean of the two faces' (the mid-surface lies between them).
    let area = match (body.face_area(faces[0]), body.face_area(faces[1])) {
        (Ok(Some(x)), Ok(Some(y))) => 0.5 * (x + y),
        _ => 0.0,
    };
    let coverage = met_share(w);
    let overlap_area = area * coverage;
    let aspect = overlap_area.sqrt() / thickness;
    if aspect < opts.min_aspect * (1.0 - RATIO_TOL) {
        notes.push(format!(
            "chunky: spans about {aspect:.1} times its thickness ({thickness:.3} mm), below {:.1}; a shell may not represent it",
            opts.min_aspect
        ));
    }
    let confidence = if notes.is_empty() { Confidence::High } else { Confidence::Review };
    let origin = w.field.first().map_or(pa, |(p, _)| *p);
    Ok(FreeRead::Pair(Box::new(Pair {
        faces,
        points: [pa, pb],
        thickness,
        thinnest: least,
        thickest: most,
        draft,
        thickness_origin: origin,
        thickness_gradient: [0.0; 3],
        overlap_area,
        coverage,
        aspect,
        confidence,
        notes,
        filled_over: 0.0,
        filled: Vec::new(),
        marks: Vec::new(),
        explained: Vec::new(),
        bore_points: Vec::new(),
        // Not read for a freeform wall: its points are held by the kernel's reading of its faces.
        mid: OutwardPlane { point: origin, outward: [0.0, 0.0, 1.0] },
        frame: Plane::XY,
        out: Vec3::new(0.0, 0.0, 0.0),
        shared: Vec::new(),
        wall: Wall::Flat { face: OutwardPlane { point: origin, outward: [0.0, 0.0, 1.0] }, thickness },
        round: Some(Round { sheet_face: faces[0], whole: whole && deviation.is_some() && ends.is_some(), full: false, holes: ha }),
        free: Some(Free {
            exact,
            deviation,
            half_bound: relation.map(|(_, bound)| 0.5 * bound),
            tolerance: w.tolerance,
            field: w.field.clone(),
            rims: ends.as_ref().map(|e| e.rims.clone()).unwrap_or_default(),
            cut_at: ends.map(|e| e.cut_at).unwrap_or_default(),
        }),
        chords: false,
        bridged: Vec::new(),
        rounds: None,
    })))
}

/// Where a freeform wall's sheet ends ([`free_ends`]).
#[derive(Default)]
struct FreeEnds {
    /// The wall's rims ([`Free::rims`]).
    rims: Vec<usize>,
    /// The rims its sheet is cut at ([`Free::cut_at`]).
    cut_at: Vec<usize>,
}

/// Points read along each edge where a sheet's end is checked on its rim: its ends and seven
/// between, as a rim's points are read ([`edge_points`]).
const END_POINTS: u32 = 8;

/// The rims of the wall between `faces` (`thickness` thick) and which of them its sheet must be
/// cut at. The true mid-surface ends where it meets the faces that close the wall (its rims), so
/// the sheet does too. The sheet is the first face offset halfway into the material: at each
/// edge of that face, the face across it must close the wall (it also meets the second face, so
/// it is a rim), and the edge's offset is read on it at points along the edge (within `fit`, the
/// sheet's own fit, or the analysis' slack). A thickened or shelled wall's sides run along the
/// normals, so its offset ends on them. A rim crossing the wall at a slant (a frustum's end
/// ring square to the axis, a sphere's cut off its centre) holds no such point, and such a
/// sheet is not built. An `analytic` sheet is not read so: it is its whole surface cut by every
/// rim ([`analytic_sheet`]), all of them in `cut_at`. An edge that is not a rim (the face across it does not meet the
/// second face: another wall joins there) leaves where the sheet ends undecided: not built
/// either. `Err` is the pair's note, why.
fn free_ends(look: &Look, faces: [usize; 2], thickness: f64, fit: f64, analytic: bool) -> std::result::Result<FreeEnds, String> {
    let Look { q, tol, .. } = *look;
    let [a, b] = faces;
    let accept = fit.max(tol);
    let mut ends = FreeEnds::default();
    for e in face_edges(q, a) {
        let across: Vec<usize> = q.edge_faces(e).into_iter().filter(|f| *f != a).collect();
        // a seam of the face, or an edge of a sheet: no face across
        let Some(&rim) = across.first() else { continue };
        if rim == b {
            return Err(format!("ends: faces {faces:?} meet along an edge, so the wall closes to nothing there; it is not built"));
        }
        if !face_edges(q, rim).iter().any(|r| q.edge_faces(*r).contains(&b)) {
            return Err(format!(
                "ends: face {a} meets face {rim}, which does not reach face {b}: no rim closes the wall there, so where its sheet ends is not decided; it is not built"
            ));
        }
        if !ends.rims.contains(&rim) {
            ends.rims.push(rim);
        }
        if analytic {
            continue;
        }
        let Some([t0, t1]) = q.edge_interval(e) else {
            return Err(format!("ends: the edge of face {a} at face {rim} could not be read; it is not built"));
        };
        let on = (0..=END_POINTS).all(|k| {
            let t = t0 + (t1 - t0) * (f64::from(k) / f64::from(END_POINTS));
            q.edge_at(e, t)
                .and_then(|(p, _)| Some((p, q.face_normal(a, q.face_uv(a, p, tol)?)?)))
                .is_some_and(|(p, n)| q.face_contains(rim, p - n * (0.5 * thickness), accept))
        });
        if !on {
            return Err(format!(
                "ends: face {rim} crosses the wall at a slant, so face {a}'s offset ends off the wall's mid-line there; a freeform sheet is not carried to its rim yet, so it is not built"
            ));
        }
    }
    if analytic {
        ends.cut_at = ends.rims.clone();
    }
    Ok(ends)
}

/// The proved bound on how far the sheet `made`, face `face` of `body` offset by `depth` into its
/// material, lies from that face's exact offset (mm), within `budget`: 0 for an analytic face (its
/// offset is analytic, exact), otherwise the kernel's proof of each of its faces against the
/// offset ([`Body::offset_sheet_bound`]). `None` where any is not proved within `budget`.
fn sheet_bound(body: &Body, face: usize, made: &Body, depth: f64, budget: f64) -> std::result::Result<Option<f64>, KernelError> {
    use solidcraft_kernel::api::record::brep::Surface as S;
    let mut most = 0.0_f64;
    // A mesh body counts as one face, but has no exact one.
    let faces = if made.is_mesh() { 0 } else { made.face_count() };
    for i in 0..faces {
        if matches!(
            made.face_exact(i).map(|f| f.surface),
            Some(
                S::Plane { .. }
                    | S::PlaneThrough { .. }
                    | S::Cylinder { .. }
                    | S::Cone { .. }
                    | S::Sphere { .. }
                    | S::Torus { .. }
                    | S::BallPatch { .. }
            )
        ) {
            continue;
        }
        match body.offset_sheet_bound(face, made, i, depth, budget)? {
            Some(b) => most = most.max(b),
            None => return Ok(None),
        }
    }
    Ok(Some(most))
}

/// Points along each open edge of the sheet `sheet` ([`END_POINTS`] spans each): its ends. `None`
/// where an edge cannot be read.
fn open_edge_points(sheet: &Body) -> Option<Vec<Vec<Vec3>>> {
    let q = Query::of(sheet);
    let mut out = Vec::new();
    for e in 0..sheet.edge_count() {
        if q.edge_faces(e).len() != 1 {
            continue;
        }
        let [t0, t1] = q.edge_interval(e)?;
        let points = (0..=END_POINTS).map(|k| q.edge_at(e, t0 + (t1 - t0) * (f64::from(k) / f64::from(END_POINTS))).map(|(p, _)| p));
        out.push(points.collect::<Option<Vec<_>>>()?);
    }
    Some(out)
}

/// The sheet of the analytic wall whose first face is `face` (`thickness` thick, `inside` a
/// point of that face): the whole surface halfway through it, as the kernel makes it
/// ([`Body::offset_mid_surface`]: the concentric sphere, the coaxial cone, the torus of the same
/// ring), cut by copies of its rims `rims`, and the piece that holds the point halfway across from
/// `inside` kept. It ends where the true mid-surface meets the rims, at a slant or not, holes
/// included: one construction for a cone, a sphere and a torus. Every open edge of the piece must
/// then lie on a rim at the points read along it. `Ok(Err(why))` where it cannot be made or fails
/// that check: the wall's "ends" note, never a sheet that ends off the mid-line; `Err` is work
/// that was stopped.
fn analytic_sheet(
    body: &Body,
    q: &Query,
    face: usize,
    inside: [f64; 3],
    thickness: f64,
    rims: &[usize],
    tol: f64,
) -> Result<std::result::Result<Body, String>> {
    let not = |why: String| Ok(Err(format!("ends: {why}; it is not built")));
    let kernel = |e: KernelError, what: &str| match e {
        e @ KernelError::Stopped(_) => Err(DocError::Kernel(e)),
        e => Ok(Err(format!("ends: {what} ({e}); it is not built"))),
    };
    let (whole, mid) = match body.offset_mid_surface(face, rims, inside, thickness) {
        Ok(Some(made)) => made,
        Ok(None) => return not(format!("face {face} is not a sphere, cone or torus the kernel reads")),
        Err(e) => return kernel(e, "the whole surface halfway through the wall could not be made"),
    };
    let cutter = match offset_surface(body, rims, 0.0, tol) {
        Ok(c) => c,
        Err(e) => return kernel(e, &format!("rim faces {rims:?} could not be copied to cut it")),
    };
    let parts = match split_sheet_where_it_cuts(&whole, &cutter) {
        Ok(Some(parts)) => parts,
        Ok(None) => return not(format!("rim faces {rims:?} do not cut the surface halfway through the wall")),
        Err(e) => return kernel(e, &format!("the surface halfway through the wall could not be cut at rim faces {rims:?}")),
    };
    let accept = tol.max(1e-6);
    let mut holding = parts.into_iter().filter(|part| !Query::of(part).faces_at(vec3(mid), accept * 100.0).is_empty());
    let (Some(sheet), None) = (holding.next(), holding.next()) else {
        return not(format!("rim faces {rims:?} do not cut one piece of the surface halfway through the wall"));
    };
    let on_rim = |x: &Vec3| rims.iter().any(|r| q.face_contains(*r, *x, accept));
    match open_edge_points(&sheet) {
        Some(ends) if ends.iter().all(|points| points.iter().all(on_rim)) => Ok(Ok(sheet)),
        _ => not(format!("the sheet cut at rim faces {rims:?} does not end on them all round")),
    }
}

/// The tolerance a freeform wall's sheet is fitted within (mm): a quarter of the wall's, within
/// what the offset construction takes (1e-6 to 1e-3 mm, as a round wall's sheet).
fn free_fit(tolerance: f64) -> f64 {
    (0.25 * tolerance).clamp(1e-6, 1e-3)
}

/// The face's plane as the kernel's pairing takes it.
fn outward(f: &Flat) -> OutwardPlane {
    OutwardPlane { point: array(f.plane.origin), outward: array(f.out) }
}

/// How far face `f`'s points lie from its plane's point (mm): the far corner of its outline's
/// extent in the plane's own frame, or the body's size when the outline gives none. The kernel
/// takes two faces' planes as parallel only when the lean between them moves the far end of this
/// reach by no more than its zone tolerance (`facing_planes`), so a tall wall leaning a fraction
/// of a degree is paired as the drafted wall it is.
fn reach(f: &Flat, body: &Body, tol: f64) -> f64 {
    extent(&f.region, tol).map_or(body.size(), |(x, y)| std::f64::consts::SQRT_2 * x[0].abs().max(x[1].abs()).max(y[0].abs()).max(y[1].abs()))
}

fn check(opts: &Options) -> Result<()> {
    let bad = |m: &str| DocError::Invalid(format!("midsurface: {m}"));
    if !(opts.min_thickness.is_finite()
        && opts.max_thickness.is_finite()
        && opts.min_aspect.is_finite()
        && opts.tolerance.is_finite()
        && opts.mid_tolerance.is_finite())
    {
        return Err(bad("every limit must be a finite number"));
    }
    if opts.min_thickness < 0.0
        || opts.max_thickness <= opts.min_thickness
        || opts.min_aspect < 0.0
        || opts.tolerance < 0.0
        || opts.mid_tolerance < 0.0
    {
        return Err(bad("thickness must run from 0 or more up to a larger value, and the other limits cannot be negative"));
    }
    Ok(())
}

/// The slack the analysis decides distances with.
fn slack_of(body: &Body, opts: &Options) -> f64 {
    if opts.tolerance > 0.0 { opts.tolerance } else { (body.size() * 1e-6).max(1e-6) }
}

/// The pairs and leftovers of `body`. Errors only for a hostile request or a body that cannot be
/// read; a body with nothing to pair gives an `Analysis` of leftovers.
pub fn analyze(body: &Body, opts: &Options) -> Result<Analysis> {
    analyze_with(body, opts, true)
}

/// [`analyze`], with the root fillets between walls bridged to their sharp corners when `bridge`;
/// otherwise each wall ends where its fillet starts and the fillets are faces in no pair.
///
/// # Errors
/// As [`analyze`].
pub fn analyze_with(body: &Body, opts: &Options, bridge: bool) -> Result<Analysis> {
    let bad = |m: &str| DocError::Invalid(format!("midsurface: {m}"));
    check(opts)?;
    if body.is_mesh() {
        return Err(bad("a mesh body has no exact faces to pair"));
    }
    let n = body.face_count();
    if n > MAX_FACES {
        return Err(bad("too many faces to pair"));
    }
    let tol = slack_of(body, opts);
    let q = Query::of(body);
    // Every edge's exact points, read once, each with its edge: what the blocking test looks for
    // between two faces.
    let mut samples: Vec<([f64; 3], usize)> = Vec::new();
    for e in 0..body.edge_count() {
        let Some([t0, t1]) = q.edge_interval(e) else { continue };
        for k in 0..=8 {
            if let Some((p, _)) = q.edge_at(e, t0 + (t1 - t0) * (f64::from(k) / 8.0)) {
                samples.push((array(p), e));
            }
        }
    }
    let look = Look { body, q: &q, opts, tol, samples: &samples };
    let flats: Vec<Option<Flat>> = (0..n)
        .map(|f| {
            let (plane, out) = planar_face(body, &q, f, tol)?;
            let region = face_region(body, &q, &plane, out, f, tol)?;
            Some(Flat { plane, out, region })
        })
        .collect();

    let mut pairs: Vec<Pair> = Vec::new();
    let mut nearest: Vec<Nearest> = vec![Nearest::default(); n];
    // Why a drafted candidate of each face could not be settled, kept apart from `nearest` (which
    // `missed` holds while the scan runs).
    let mut unchecked: Vec<Option<String>> = vec![None; n];
    let mut beyond: Vec<f64> = Vec::new();
    // Past this, a wall is told apart from every cluster (see `thickness_clusters`).
    let past = (opts.max_thickness + tol) * 1.01 + 1e-6 + 2.0 * tol;
    // Records, for faces `f` and `g`, a face looking back `gap` away that made no pair: tilted
    // `steep` degrees apart, past the largest draft, when that is why. Only a wall some thickness
    // limit could take (`fits`: not one past the largest draft, whatever its thickness) counts
    // toward `beyond`, which keeps a suggested limit short of it.
    let mut missed = |f: usize, g: usize, gap: f64, steep: Option<f64>, fits: bool| {
        if let Some(draft) = steep {
            for slot in [f, g] {
                if let Some(near) = nearest.get_mut(slot)
                    && near.steep.is_none_or(|(d, _)| draft < d)
                {
                    near.steep = Some((draft, gap));
                }
            }
            return;
        }
        if fits && gap > opts.max_thickness + tol {
            note_beyond(&mut beyond, gap, past);
        }
        for slot in [f, g] {
            if let Some(near) = nearest.get_mut(slot) {
                let which = if gap < opts.min_thickness - tol {
                    &mut near.too_thin
                } else if gap > opts.max_thickness + tol {
                    &mut near.too_far
                } else {
                    &mut near.no_overlap
                };
                nearer(which, gap);
            }
        }
    };
    for (f, a) in flats.iter().enumerate() {
        let Some(a) = a else { continue };
        for (g, b) in flats.iter().enumerate().skip(f + 1) {
            let Some(b) = b else { continue };
            // The kernel decides whether the two planes face each other across material, and
            // how far apart they are.
            // The message is made only on an error: this runs for every two flat faces.
            let over = [reach(a, body, tol), reach(b, body, tol)];
            let facing = facing_planes(&outward(a), &outward(b), over).map_err(|e| ops_err(&format!("faces {f} and {g}"))(e))?;
            let Some(facing) = facing else {
                // Not parallel: a drafted wall when the kernel finds the two leaning apart, by less
                // than a chamfer does.
                let drafted = drafted_planes(&outward(a), &outward(b), over).map_err(|e| ops_err(&format!("faces {f} and {g}"))(e))?;
                if let Some(d) = drafted.filter(|d| d.draft_degrees < STEEP_LOOK_DEGREES) {
                    // One candidate the exact test cannot settle (a region boolean refused, say
                    // past its segment budget on a face with many holes) is recorded against its
                    // two faces, and the scan goes on: the rest of the body is still analysed.
                    match drafted_pair(&look, [f, g], a, b, &d) {
                        Ok(Drafted::Pair(p)) => pairs.push(*p),
                        // Too thick and past the largest draft: said as too thick, but no
                        // thickness limit could take it.
                        Ok(Drafted::Missed(gap)) => missed(f, g, gap, None, !past_largest_draft(d.draft_degrees)),
                        Ok(Drafted::Unproven(gap)) => missed(f, g, gap, None, false),
                        Ok(Drafted::Steep { draft, gap }) => missed(f, g, gap, Some(draft), false),
                        Ok(Drafted::NoWall) => {}
                        Err(e) => {
                            for slot in [f, g] {
                                if let Some(near) = unchecked.get_mut(slot)
                                    && near.is_none()
                                {
                                    *near = Some(e.to_string());
                                }
                            }
                        }
                    }
                }
                continue;
            };
            let gap = facing.thickness;
            if gap < opts.min_thickness - tol || gap > opts.max_thickness + tol {
                missed(f, g, gap, None, true);
                continue;
            }
            let mid = OutwardPlane { point: facing.mid_point, outward: facing.toward_first };
            match pair_of(&look, [f, g], a, b, gap, mid)? {
                Some(p) => pairs.push(p),
                None => missed(f, g, gap, None, true),
            }
        }
    }
    // Round walls: two coaxial cylinders, the outer's material toward the axis, the inner's away.
    let rounds = Rounds::new((0..n).map(|f| if flats.get(f).is_some_and(Option::is_some) { None } else { round_face(body, &q, f, tol) }).collect());
    for (f, a) in rounds.faces.iter().enumerate() {
        let Some(a) = a else { continue };
        for (g, b) in rounds.faces.iter().enumerate().skip(f + 1) {
            let Some(b) = b else { continue };
            let facing = facing_cylinders(&a.cylinder, &b.cylinder).map_err(|e| ops_err(&format!("faces {f} and {g}"))(e))?;
            let Some(facing) = facing else { continue };
            if facing.thickness < opts.min_thickness - tol || facing.thickness > opts.max_thickness + tol {
                missed(f, g, facing.thickness, None, true);
                continue;
            }
            match round_pair(&look, &rounds, [f, g], a, b, &facing, Beside { thickness: facing.thickness, uneven: None })? {
                Some(p) => pairs.push(p),
                None => missed(f, g, facing.thickness, None, true),
            }
        }
    }
    // Round walls whose two axes lie a little apart (a bend's rounds of radii that do not differ by
    // its thickness): only between faces no wall holds yet.
    let free_rounds: Vec<(usize, &RoundFace)> = rounds
        .faces
        .iter()
        .enumerate()
        .filter_map(|(f, r)| Some((f, r.as_ref()?)))
        .filter(|(f, _)| !pairs.iter().any(|p| p.faces.contains(f)))
        .collect();
    for (i, &(f, a)) in free_rounds.iter().enumerate() {
        for &(g, b) in free_rounds.iter().skip(i + 1) {
            if a.cylinder.material_toward_axis == b.cylinder.material_toward_axis {
                continue;
            }
            let radii = (a.cylinder.radius - b.cylinder.radius).abs();
            let within = (OFF_CONCENTRIC_SHARE * radii).max(free_tolerance(opts.mid_tolerance, radii));
            let facing = facing_cylinders_within(&a.cylinder, &b.cylinder, within).map_err(|e| ops_err(&format!("faces {f} and {g}"))(e))?;
            let Some(facing) = facing.filter(|w| w.apart > 0.0) else { continue };
            let beside = thickness_beside(&q, &pairs, [f, g], &facing, tol);
            let thickness = beside.thickness;
            // A wall past the limits, or none, is only worth a word when another limit builds it.
            let near = facing.apart <= free_tolerance(opts.mid_tolerance, thickness);
            let within_limits = thickness >= opts.min_thickness - tol && thickness <= opts.max_thickness + tol;
            let pair = if within_limits { round_pair(&look, &rounds, [f, g], a, b, &facing, beside)? } else { None };
            match pair {
                Some(p) => pairs.push(p),
                None if near => missed(f, g, thickness, None, true),
                None => {}
            }
        }
    }
    // Freeform walls: two faces, one of them neither a plane nor a cylinder, read by the kernel
    // (the ball that touches both at a grid of points of each) and proved one the other's offset
    // within the wall's tolerance. Faces already in a pair are left to it, except freeform ones.
    let freeform: Vec<usize> =
        (0..n).filter(|f| flats.get(*f).is_none_or(Option::is_none) && rounds.faces.get(*f).is_none_or(Option::is_none)).collect();
    if !freeform.is_empty() {
        let offered: Vec<usize> = (0..n).filter(|f| freeform.contains(f) || !pairs.iter().any(|p| p.faces.contains(f))).collect();
        match body.offset_walls(&offered, &freeform, &free_limits(opts, tol)) {
            Ok(walls) => {
                for w in &walls {
                    let [f, g] = w.faces;
                    match free_pair(&look, w)? {
                        FreeRead::Pair(p) => pairs.push(*p),
                        // A plane or a cylinder has its own reason from its own pass: the miss is
                        // the freeform face's (both, when both are).
                        FreeRead::Missed { gap, steep } => {
                            let (x, y) = match (freeform.contains(&f), freeform.contains(&g)) {
                                (true, false) => (f, f),
                                (false, true) => (g, g),
                                _ => (f, g),
                            };
                            missed(x, y, gap, steep, steep.is_none());
                        }
                        FreeRead::NoWall => {}
                        FreeRead::Refused(why) => {
                            for slot in [f, g] {
                                if let Some(near) = unchecked.get_mut(slot)
                                    && near.is_none()
                                {
                                    *near = Some(format!("the freeform wall of faces {:?}: {why}", w.faces));
                                }
                            }
                        }
                    }
                }
            }
            // Work that was stopped stops the analysis.
            Err(e @ KernelError::Stopped(_)) => return Err(DocError::Kernel(e)),
            // The rest of the body is still analysed: the freeform faces say why they are not.
            Err(e) => {
                for f in &freeform {
                    if let Some(near) = unchecked.get_mut(*f)
                        && near.is_none()
                    {
                        *near = Some(format!("the freeform walls: {e}"));
                    }
                }
            }
        }
    }
    let bridged_fillets = if bridge { bridge_root_fillets(&look, &flats, &rounds, &mut pairs)? } else { Vec::new() };
    for (wall, patches) in rivalries(&mut pairs, tol)? {
        let a = pairs.get(wall).and_then(|p| p.faces.first()).and_then(|f| flats.get(*f)).and_then(Option::as_ref);
        if let Some(a) = a {
            unblock_from_patches(&q, a, &mut pairs, (wall, &patches), &samples, tol);
        }
    }
    let in_pair = |f: usize| pairs.iter().any(|p| p.faces.contains(&f));
    let mut leftovers = Vec::new();
    for face in (0..n).filter(|f| !in_pair(*f)) {
        if let Some(bf) = bridged_fillets.iter().find(|bf| bf.face == face) {
            let mut pair_list: Vec<usize> = bf.pairs_a.iter().chain(&bf.pairs_b).copied().collect();
            pair_list.sort_unstable();
            pair_list.dedup();
            let held_by = vec![bf.pairs_a.clone(), bf.pairs_b.clone()];
            leftovers.push(Leftover { face, reason: Reason::RootFillet { pairs: pair_list }, held_by, sharp_edge: Some(bf.rf.sharp_edge) });
            continue;
        }
        let flat = flats.get(face).and_then(Option::as_ref);
        let round = rounds.faces.get(face).and_then(Option::as_ref);
        let (rim, held_by) = rim_of(body, &q, face, flat, &pairs, &bridged_fillets, tol)?;
        let near = nearest.get(face).copied().unwrap_or_default();
        let read = near != Nearest::default() || unchecked.get(face).is_some_and(Option::is_some);
        let reason = if !rim.is_empty() {
            Reason::Rim { pairs: rim }
        } else if flat.is_none() && round.is_none() && !read {
            Reason::NotPlanar
        } else {
            // A wall left out for its draft says most (its draft is why), then one that could not be
            // checked, then within the limits but sharing nothing, then too far, then too thin.
            let why = unchecked.get(face).cloned().flatten();
            match (nearest.get(face).copied().unwrap_or_default(), why) {
                (Nearest { steep: Some((draft, gap)), .. }, _) => Reason::Steep { draft, gap },
                (_, Some(why)) => Reason::Unchecked { why },
                (Nearest { no_overlap: Some(gap), .. }, None) => Reason::NoOverlap { gap },
                (Nearest { too_far: Some(gap), .. }, None) => Reason::OutOfRange { gap },
                (Nearest { too_thin: Some(gap), .. }, None) => Reason::TooThin { gap },
                (Nearest { .. }, None) => Reason::NoFacingFace,
            }
        };
        leftovers.push(Leftover { face, reason, held_by, sharp_edge: None });
    }
    let (joints, _) = round_joints(body, &q, &pairs);
    // A round wall joined to a flat one on a circle runs into it (a tube through a ring, on a
    // plate): its edges and faces between the flat wall's faces are the joint's, no step or
    // blockage to review. Notes they made are dropped, and the edge test is made again without
    // them, so that anything else between the faces is still seen.
    for flat in 0..pairs.len() {
        let joined: Vec<usize> =
            joints.iter().filter(|j| j.pairs[0] == flat && matches!(j.kind, JointKind::Circle { .. })).map(|j| j.pairs[1]).collect();
        if joined.is_empty() {
            continue;
        }
        let walls: Vec<(Wall, [usize; 2])> = joined.iter().filter_map(|r| pairs.get(*r)).map(|r| (r.wall, r.faces)).collect();
        // The faces of the joined round wall that holds the point, if one does.
        let holder = |at: [f64; 3]| -> Result<Option<[usize; 2]>> {
            for (wall, faces) in &walls {
                if ms::wall_holds(wall, &[at], tol * 100.0).map_err(ops_err(&format!("the joints of pair {flat}")))? {
                    return Ok(Some(*faces));
                }
            }
            Ok(None)
        };
        let Some(p) = pairs.get(flat) else { continue };
        let mut kept = Vec::new();
        let mut dropped: Vec<String> = Vec::new();
        // The notes dropped, with the round wall whose joint accounts for each: a build without
        // that joint says them again.
        let mut explained_by: Vec<([usize; 2], String)> = Vec::new();
        let mut recheck = false;
        for (mark, note) in &p.marks {
            let by = match mark {
                Mark::Step(at) => holder(*at)?,
                Mark::EdgeBlock(at) => holder(*at)?,
                Mark::FaceBlock(f) => walls.iter().find(|(_, faces)| faces.contains(f)).map(|(_, faces)| *faces),
            };
            if let Some(by) = by {
                recheck |= !matches!(mark, Mark::Step(_));
                dropped.push(note.clone());
                explained_by.push((by, note.clone()));
            } else {
                kept.push((*mark, note.clone()));
            }
        }
        if dropped.is_empty() {
            continue;
        }
        let mut found = None;
        if recheck && let Some(a) = p.faces.first().and_then(|f| flats.get(*f)).and_then(Option::as_ref) {
            let mut pool = Vec::new();
            for s in &samples {
                if !p.bore_points.contains(&s.0) && holder(s.0)?.is_none() {
                    pool.push(*s);
                }
            }
            found = edge_block(&mut HalfWalls::new(&pool, a, &p.mid, p.thickness, tol * 100.0), &p.shared, &[], p.faces);
        }
        let Some(p) = pairs.get_mut(flat) else { continue };
        p.notes.retain(|n| !dropped.contains(n));
        p.explained.extend(explained_by);
        if let Some((at, note)) = found {
            kept.push((Mark::EdgeBlock(at), note.clone()));
            p.notes.push(note);
        }
        p.marks = kept;
        p.confidence = if p.notes.is_empty() { Confidence::High } else { Confidence::Review };
    }
    Ok(Analysis { pairs, leftovers, faces: n, tolerance: tol, beyond, joints })
}

/// The most of a flat wall's sheet that patches on it (pads, shallow recesses) may cover together
/// for the wall to be built without asking: one twentieth. The wall's sheet then has the wall's
/// own thickness over at least 95% of its area, so building it is not a choice between two walls.
/// Past that the second thickness is a feature of the wall that the analyst has to weigh (a
/// reinforcement pad around a hole, two halves of a wall).
const PATCH_SHARE: f64 = 0.05;

/// Whether what `patch` covers is a small part of what `wall` covers, and no other part: of two
/// competing flat pairs that share `area` mm².
fn patch_on(patch: &Pair, wall: &Pair, area: f64, sag: f64) -> bool {
    // `area` is read on chords within `sag`: a round patch is measured the same way, or its exact
    // area would always look larger than what it shares.
    let own = if has_curves(patch) {
        in_frame(patch, &patch.frame, sag).map_or(patch.overlap_area, |on| on.iter().map(|r| r.area()).sum())
    } else {
        patch.overlap_area
    };
    patch.draft == 0.0 && wall.draft == 0.0 && area >= own * (1.0 - 1e-6) && patch.overlap_area <= wall.overlap_area * PATCH_SHARE
}

/// A recess that is a patch on flat pair `wall` has its floor and sides between the wall's two
/// faces: that is the recess, not something else in the way. The wall's `blocked` note it made is
/// dropped, and the edge test made again without the edges of the patches' own faces and of the
/// faces between them and the wall's, so that anything else between the faces is still seen. A face
/// the ray met that is no patch's own keeps every note.
fn unblock_from_patches(q: &Query, a: &Flat, pairs: &mut [Pair], (wall, patches): (usize, &[usize]), samples: &[([f64; 3], usize)], tol: f64) {
    let Some(shared_faces) = pairs.get(wall).map(|p| p.faces) else { return };
    let own: Vec<usize> = patches.iter().filter_map(|i| pairs.get(*i)).flat_map(|r| r.faces).filter(|f| !shared_faces.contains(f)).collect();
    let Some(p) = pairs.get_mut(wall) else { return };
    let ours = |mark: &Mark| match mark {
        Mark::FaceBlock(f) => own.contains(f),
        Mark::EdgeBlock(_) => true,
        Mark::Step(_) => false,
    };
    let another = p.marks.iter().any(|(mark, _)| matches!(mark, Mark::FaceBlock(f) if !own.contains(f)));
    if another || !p.marks.iter().any(|(mark, _)| ours(mark)) {
        return;
    }
    // (a bore that breaks into a recess borders its floor, too, but not the wall's face)
    let side = |f: &usize| neighbours(q, *f).iter().any(|g| shared_faces.contains(g));
    let round_them = own.iter().flat_map(|f| neighbours(q, *f)).filter(side);
    let skipped: HashSet<usize> = round_them.chain(own.iter().copied()).flat_map(|f| face_edges(q, f)).collect();
    let pool: Vec<([f64; 3], usize)> = samples.iter().filter(|(_, e)| !skipped.contains(e)).copied().collect();
    let found = edge_block(&mut HalfWalls::new(&pool, a, &p.mid, p.thickness, tol * 100.0), &p.shared, &p.bore_points, p.faces);
    let dropped: Vec<String> = p.marks.iter().filter(|(mark, _)| ours(mark)).map(|(_, note)| note.clone()).collect();
    p.marks.retain(|(mark, _)| !ours(mark));
    p.notes.retain(|n| !dropped.contains(n));
    if let Some((at, note)) = found {
        p.marks.push((Mark::EdgeBlock(at), note.clone()));
        p.notes.push(note);
    }
    p.confidence = if p.notes.is_empty() { Confidence::High } else { Confidence::Review };
}

/// The area of `wall`'s sheet that `patches` on it stand on, each place counted once: what they
/// share with it, and the openings of its faces they stand in (a tapered recess's mouth is wider
/// than its floor). `None` when that cannot be read.
fn patched_area(wall: &Pair, patches: &[&Pair], sag: f64, slack: f64) -> Option<f64> {
    let add = |mut to: Vec<Region2>, r: Region2| {
        if to.is_empty() {
            to.push(r);
            return Some(to);
        }
        planar_regions_boolean(&to, std::slice::from_ref(&r), BoolOp::Union, slack).ok()
    };
    let mut cover = Vec::new();
    for patch in patches {
        for r in in_frame(patch, &wall.frame, sag)? {
            cover = add(cover, r)?;
        }
    }
    for opening in &wall.filled {
        let met = planar_regions_boolean(&cover, std::slice::from_ref(opening), BoolOp::Intersect, slack).ok()?;
        if !met.is_empty() {
            cover = add(cover, opening.clone())?;
        }
    }
    Some(cover.iter().map(|r| r.area()).sum())
}

/// The share of a flat pair that thinner walls on one of its faces cover together for the pair to
/// be taken as one across a hollow, whose walls they are: two thirds, as in a square tube whose
/// walls are a sixth of its width. Under that (the skin over a void in a plate with a wide rim),
/// which of them the part is made of is a decision.
const HOLLOW_SHARE: f64 = 2.0 / 3.0;

/// The area (mm²) where flat pair `wall` hides a hollow from `across`, a thicker flat pair on one of
/// its faces that it shares a region with: going in from that face, the wall ends before the other
/// face of `across` is reached, with nothing but a hollow behind it. Where either is filled over
/// there is none: the material goes on from the wall's (the foot of a pad), or the other face of
/// `across` is missing (a pocket open on that side). `None` where there is none, or it cannot be
/// read.
fn hollow_behind(wall: &Pair, across: &Pair, tol: f64, sag: f64, slack: f64) -> Option<f64> {
    let flat = |p: &Pair| p.draft == 0.0 && p.round.is_none();
    let blocked = wall.marks.iter().any(|(mark, _)| matches!(mark, Mark::FaceBlock(_) | Mark::EdgeBlock(_)));
    // Filled over, but not where: nothing of it is known to be a hollow.
    let unread = |p: &Pair| p.filled_over > 0.0 && p.filled.is_empty();
    if !flat(wall) || !flat(across) || blocked || unread(wall) || unread(across) || wall.thickness >= across.thickness - tol {
        return None;
    }
    let mut on = planar_regions_boolean(&in_frame(wall, &across.frame, sag)?, &across.shared, BoolOp::Intersect, slack).ok()?;
    for filled in [&regions_in_frame(&wall.filled, &wall.frame, &across.frame, sag)?, &across.filled] {
        if !on.is_empty() && !filled.is_empty() {
            on = planar_regions_boolean(&on, filled, BoolOp::Cut, slack).ok()?;
        }
    }
    let area: f64 = on.iter().map(|r| r.area()).sum();
    (area > 0.0).then_some(area)
}

/// Pairs that share a face are fine when they cover different parts of it (a flange split by its
/// web); they compete when what they share overlaps (a stepped wall): that is a decision. Regions
/// with curved edges are compared on chords; an overlap no wider than the two regions' readings
/// can stand apart (a drafted pair beside a flat one) is where they meet, not a competition.
///
/// A flat pair whose only competitors are patches on it ([`patch_on`]), together standing on no
/// more than [`PATCH_SHARE`] of it ([`patched_area`]), is not left for a decision: the patches are.
///
/// Nor are walls round a hollow left for one because of the pair straight across it (a square
/// tube's outer faces, #44385): that pair does not compete with the walls on one of its faces that
/// hide the hollow ([`hollow_behind`]) over [`HOLLOW_SHARE`] of it or more. The pair itself is.
/// Returns each such pair with its patches.
fn rivalries(pairs: &mut [Pair], tol: f64) -> Result<Vec<(usize, Vec<usize>)>> {
    let slack = tol.clamp(1e-9, 1e-4);
    // Curved edges are compared on chords as fine as the outlines are read.
    let sag = tol * 100.0;
    let mut rivalry: Vec<Vec<String>> = vec![Vec::new(); pairs.len()];
    // Only pairs that share a face can compete: the flat pairs of each face, compared within.
    let mut by_face: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, p) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none()) {
        for f in p.faces {
            by_face.entry(f).or_default().push(i);
        }
    }
    // Each comparison is an exact region boolean: past this many, the pairs of a crowded face
    // (a stack of plates within one thickness limit) are left for a decision, not compared.
    let mut budget: usize = 200_000;
    let mut checks: Vec<(usize, usize)> = Vec::new();
    for (f, list) in &by_face {
        let count = list.len().saturating_sub(1).saturating_mul(list.len()) / 2;
        if count > budget {
            for i in list {
                if let Some(slot) = rivalry.get_mut(*i) {
                    slot.push(format!(
                        "shares face {f} with {} other pairs, too many to compare: choose which to build",
                        list.len().saturating_sub(1)
                    ));
                }
            }
            continue;
        }
        budget -= count;
        for (k, i) in list.iter().enumerate() {
            for j in list.iter().skip(k + 1) {
                // Two pairs sharing both faces meet in two lists: compared once, in the first.
                let (Some(p), Some(r)) = (pairs.get(*i), pairs.get(*j)) else { continue };
                if p.faces.iter().filter(|g| r.faces.contains(g)).min() == Some(f) {
                    checks.push((*i, *j));
                }
            }
        }
    }
    checks.sort_unstable();
    // For each pair, the competitors that are patches on it.
    let mut patches: Vec<Vec<usize>> = vec![Vec::new(); pairs.len()];
    // For each pair and each of its faces, the walls there that hide a hollow from it: the wall, the
    // area, and the note the wall got.
    let mut hollows: std::collections::BTreeMap<(usize, usize), Vec<(usize, f64, String)>> = std::collections::BTreeMap::new();
    for (i, j) in checks {
        let (Some(p), Some(r)) = (pairs.get(i), pairs.get(j)) else { continue };
        // A sliver no wider than how far the two regions' readings can stand apart is where the
        // walls meet, not a wall both cover ([`competing_area`]): a piece of the overlap counts
        // when any part of it is wider, so a sliver never hides a wall both cover, beside it or
        // joined to it.
        // Curved edges are compared on chords, which can stand off each other by twice their sag
        // anywhere a curve is, so that much more is taken as touching. An overlap that allowance
        // dismisses is compared again on chords an eighth as far off, and again, while the
        // allowance stays within what the region boolean reads robustly (four times its slack,
        // and no finer than the tolerance): a sliver the chords made narrows with them, a wall
        // both cover (a straight strip far from any curve) does not. Whatever the last allowance
        // still dismisses that is wider on average than the drafted readings' own offset plus the
        // tolerance (dismissed only for the chords) cannot be told from where the walls meet: the
        // pairs need a decision. Narrower than that, they meet.
        let compare = |sag: f64| -> std::result::Result<Option<(f64, f64)>, String> {
            let contact = touching_slack(p, r, sag)?;
            // Without the chords' share: how far apart the drafted readings alone can stand.
            let drafted = touching_slack(p, r, 0.0)?;
            shared_overlap(p, r, slack, sag)?
                .map(|v| competing_area(&v, contact, tol, slack).map(|a| (a, undecided_area(&v, drafted + tol))))
                .transpose()
        };
        let curved = has_curves(p) || has_curves(r);
        let floor = (4.0 * slack).max(tol);
        let mut finer = sag;
        let mut outcome = compare(sag);
        while curved && 2.0 * finer * 0.125 >= floor && matches!(outcome, Ok(Some((area, _))) if area <= 0.0) {
            finer *= 0.125;
            outcome = compare(finer);
        }
        let outcome = outcome.map(|o| {
            o.map(|(area, undecided)| match (area > 0.0, curved && undecided > 0.0) {
                (true, _) => Ok(area),
                (false, true) => Err(undecided),
                (false, false) => Ok(0.0),
            })
        });
        let other = r.faces;
        let note = match outcome {
            Ok(Some(Ok(area))) => {
                if area <= 0.0 {
                    continue;
                }
                for (patch, wall, under) in [(i, j, r), (j, i, p)] {
                    if pairs.get(patch).is_some_and(|x| patch_on(x, under, area, finer))
                        && let Some(slot) = patches.get_mut(wall)
                    {
                        slot.push(patch);
                    }
                }
                format!("competes with the pair of faces {other:?}: they share {area:.1} mm² of the same wall; choose which to build")
            }
            Ok(Some(Err(area))) => format!(
                "may compete with the pair of faces {other:?}: {area:.3} mm² they share cannot be told from where the walls meet (curved edges read on chords within {:.4} mm); choose which to build",
                finer
            ),
            Ok(None) => format!("could not be compared with the pair of faces {other:?} (curved edges)"),
            // One comparison refused (past the boolean's segment budget, say) leaves both pairs
            // for a decision; the rest of the body is still analysed.
            Err(e) => format!("could not be compared with the pair of faces {other:?} ({e}); choose which to build"),
        };
        let back = note.replace(&format!("{other:?}"), &format!("{:?}", p.faces));
        for (wall, across, said) in [(i, j, &note), (j, i, &back)] {
            let (Some(w), Some(a)) = (pairs.get(wall), pairs.get(across)) else { continue };
            if let Some(area) = hollow_behind(w, a, tol, finer, slack)
                && let Some(face) = w.faces.into_iter().find(|f| a.faces.contains(f))
            {
                hollows.entry((across, face)).or_default().push((wall, area, said.clone()));
            }
        }
        if let Some(slot) = rivalry.get_mut(i) {
            slot.push(note);
        }
        if let Some(slot) = rivalry.get_mut(j) {
            slot.push(back);
        }
    }
    for ((across, _), round_it) in hollows {
        // Going in from one point of the face, the first hollow lies behind one wall, and where that
        // is filled over it is not counted, so the areas are added up. A place counts twice only
        // where a wall has another's hollow in it that its `blocked` test missed; those two walls
        // compete with each other.
        let hidden: f64 = round_it.iter().map(|(_, area, _)| area).sum();
        if pairs.get(across).is_some_and(|p| hidden >= p.overlap_area * HOLLOW_SHARE * (1.0 - 1e-6)) {
            for (wall, _, said) in round_it {
                if let Some(notes) = rivalry.get_mut(wall) {
                    notes.retain(|n| *n != said);
                }
                // It is no competitor of the wall's any more, so no patch on it either.
                if let Some(on_it) = patches.get_mut(wall) {
                    on_it.retain(|patch| *patch != across);
                }
            }
        }
    }
    let mut walls = Vec::new();
    for (i, (notes, on_it)) in rivalry.iter_mut().zip(patches).enumerate() {
        if on_it.is_empty() || on_it.len() != notes.len() {
            continue;
        }
        let under: Vec<&Pair> = on_it.iter().filter_map(|j| pairs.get(*j)).collect();
        let wall = pairs.get(i).is_some_and(|p| patched_area(p, &under, sag, slack).is_some_and(|a| a <= p.overlap_area * PATCH_SHARE));
        if wall {
            notes.clear();
            walls.push((i, on_it));
        }
    }
    for (p, notes) in pairs.iter_mut().zip(rivalry) {
        if !notes.is_empty() {
            p.confidence = Confidence::Review;
            p.notes.extend(notes);
        }
    }
    Ok(walls)
}

/// Extends `region` (in `frame`) by uniting it with every 3D quad in `strips` projected into
/// `frame`.
fn extend_region_in_frame(region: &Region2, frame: &Frame, strips: &[[[f64; 3]; 4]], slack: f64, what: &str) -> Result<Region2> {
    if strips.is_empty() {
        return Ok(region.clone());
    }
    let mut current = vec![region.clone()];
    for quad in strips {
        let mut pts = Vec::with_capacity(4);
        for p in quad {
            let [u, v] = ms::in_frame(frame, *p).map_err(ops_err(what))?;
            pts.push(Vec2::new(u, v));
        }
        let lp = Loop2::polygon(&pts).ccw();
        if lp.signed_area().abs() <= slack * slack {
            continue;
        }
        let qr = Region2 { outer: lp, holes: Vec::new() };
        current = planar_regions_boolean(&current, std::slice::from_ref(&qr), BoolOp::Union, slack)
            .map_err(|e| DocError::Invalid(format!("midsurface: {what}: {e}")))?;
    }
    current
        .into_iter()
        .max_by(|x, y| x.area().total_cmp(&y.area()))
        .ok_or_else(|| DocError::Invalid(format!("midsurface: {what}: empty extended region")))
}

/// Runs the sides `rims` of a face's polygon (in `frame`) on along the sides of the quads `strips`
/// that extend the face ([`extend_region_in_frame`]) where they go straight on from them: the side
/// of the extended outline is still told by the wall it comes from ([`ms::sides_of`]), and a round
/// that ends on it keeps its exact curve.
fn run_rims_on(rims: &mut [RimOn], frame: &Frame, strips: &[[[f64; 3]; 4]], slack: f64, what: &str) -> Result<()> {
    for quad in strips {
        let mut at = Vec::with_capacity(4);
        for p in quad {
            at.push(ms::in_frame(frame, *p).map_err(ops_err(what))?);
        }
        for (a, b) in at.iter().zip(at.iter().cycle().skip(1)) {
            for (near, far) in [(*a, *b), (*b, *a)] {
                for (_, rim_from, rim_to) in rims.iter_mut() {
                    let (from, to) = (*rim_from, *rim_to);
                    for (start, end) in [(from, to), (to, from)] {
                        // The strip's side leaves from the rim's end, and the whole way from the
                        // rim's start to the far corner is one straight side holding both.
                        if Vec2::new(end[0], end[1]).dist(Vec2::new(near[0], near[1])) > slack {
                            continue;
                        }
                        let whole = [ms::RimPiece { from: start, to: far, wall: 0 }];
                        let on = or_stopped(ms::sides_of(&[start, end, far], &whole, slack), what)?;
                        if on.is_some_and(|on| on.iter().all(Option::is_some)) {
                            (*rim_from, *rim_to) = if end == to { (from, far) } else { (far, to) };
                            break;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Whether two coaxial cylindrical faces `f` and `g` overlap on their shared cylinder chart.
/// When either chart cannot be read, returns `Ok(true)` conservatively so an out-of-range bend is
/// not misclassified as a root fillet.
fn coaxial_cylinders_overlap(look: &Look, f: usize, g: usize, mid_radius: f64) -> Result<bool> {
    let Look { body, q, tol, .. } = *look;
    let slack = tol.clamp(1e-9, 1e-4);
    let (Some(ca), Some(b_in_a)) = (cylinder_chart(body, q, f, tol), cylinder_chart_in(body, q, g, f, tol)) else {
        return Ok(true);
    };
    let common = common_round(std::slice::from_ref(&filled(&ca)), &[filled(&b_in_a)], slack, &format!("the round faces [{f}, {g}]"))?;
    Ok(common * mid_radius > tol * tol)
}

/// Classifies `probes` against `body` (batch first, single-point fallback on non-stop refusals),
/// propagating stopped work (`KernelError::Stopped`) as `Err(DocError::Kernel(_))` rather than
/// discarding it as a geometric rejection.
fn classify_probes(body: &Body, probes: &[[f64; 3]]) -> Result<Vec<Option<bool>>> {
    if probes.is_empty() {
        return Ok(Vec::new());
    }
    let at: Vec<Vec3> = probes.iter().map(|p| vec3(*p)).collect();
    if at.len() > 1 && body.held_body().is_none() {
        match body.classify_points(&at) {
            Ok(classes) => return Ok(classes.into_iter().map(air).collect()),
            Err(e @ KernelError::Stopped(_)) => return Err(DocError::Kernel(e)),
            Err(_) => {}
        }
    }
    let mut out = Vec::with_capacity(at.len());
    for p in at {
        match body.classify_point(p) {
            Ok(c) => out.push(air(c)),
            Err(e @ KernelError::Stopped(_)) => return Err(DocError::Kernel(e)),
            Err(_) => out.push(None),
        }
    }
    Ok(out)
}

/// Detects unpaired concave cylindrical root fillets between flat or drafted walls, reconstructs
/// their virtual sharp root corners and extension strips via the kernel (`ms::root_fillet`),
/// verifies uninterrupted solid material across the full bridge span, extends affected wall
/// regions up to the virtual sharp root edges, re-evaluates affected pairs, and records the
/// virtual sharp edges on them for flat joining.
fn bridge_root_fillets(look: &Look, flats: &[Option<Flat>], rounds: &Rounds, pairs: &mut [Pair]) -> Result<Vec<BridgedFillet>> {
    let in_pair = |f: usize| pairs.iter().any(|p| p.faces.contains(&f));
    let slack = look.tol.clamp(1e-9, 1e-4);
    let accept = look.tol * 100.0;
    let mut candidates: Vec<BridgedFillet> = Vec::new();
    for f in 0..rounds.faces.len() {
        if in_pair(f) {
            continue;
        }
        let Some(round) = rounds.faces.get(f).and_then(Option::as_ref) else { continue };
        // Concave root fillets have material away from the cylinder axis.
        if round.cylinder.material_toward_axis {
            continue;
        }
        // A clean, uninterrupted root fillet face has a single outer loop (no holes/inner loops)
        // composed of two straight tangent edges bordering two planar walls and planar end trims
        // at its two ends.
        let Some(loops) = look.q.face_loops(f) else { continue };
        let [TopoLoop::Edges(loop_edges)] = loops.as_slice() else { continue };
        let mut straight: Vec<(usize, [[f64; 3]; 2])> = Vec::new();
        let mut end_edges: Vec<usize> = Vec::new();
        let mut topology_ok = true;
        for &(e, _) in loop_edges {
            let e = e as usize;
            let other: Vec<usize> = look.q.edge_faces(e).into_iter().filter(|g| *g != f).collect();
            let [g] = other.as_slice() else {
                topology_ok = false;
                break;
            };
            if look.q.edge_is_line(e) {
                let Some([t0, t1]) = look.q.edge_interval(e) else {
                    topology_ok = false;
                    break;
                };
                let (Some((p0, _)), Some((p1, _))) = (look.q.edge_at(e, t0), look.q.edge_at(e, t1)) else {
                    topology_ok = false;
                    break;
                };
                straight.push((*g, [array(p0), array(p1)]));
            } else {
                end_edges.push(e);
            }
        }
        if !topology_ok || end_edges.is_empty() {
            continue;
        }
        // A clean root fillet between two walls has exactly two ruling edges bordering two
        // distinct planar faces.
        let [(fa, edge_a), (fb, edge_b)] = straight.as_slice() else { continue };
        let (fa, fb) = (*fa, *fb);
        if fa == fb {
            continue;
        }
        let (Some(flat_a), Some(flat_b)) = (flats.get(fa).and_then(Option::as_ref), flats.get(fb).and_then(Option::as_ref)) else {
            continue;
        };
        // Every non-tangent edge on the fillet's outer loop must lie cleanly on a planar end face
        // (exactly two distinct end planes: the low and high ends). Any curved trim (such as a
        // bore biting into the end) or extra cut plane disqualifies the fillet.
        let mut end_faces: Vec<usize> = Vec::new();
        let mut raw_ends: Vec<(OutwardPlane, Vec<[f64; 3]>)> = Vec::new();
        let mut ends_ok = true;
        for e in end_edges {
            let other: Vec<usize> = look.q.edge_faces(e).into_iter().filter(|g| *g != f).collect();
            let [g] = other.as_slice() else {
                ends_ok = false;
                break;
            };
            let Some(flat_end) = flats.get(*g).and_then(Option::as_ref) else {
                ends_ok = false;
                break;
            };
            let Some([t0, t1]) = look.q.edge_interval(e) else {
                ends_ok = false;
                break;
            };
            let mut pts = Vec::with_capacity(9);
            for k in 0..=8 {
                let t = t0 + (t1 - t0) * (f64::from(k) / 8.0);
                let Some((p, _)) = look.q.edge_at(e, t) else {
                    ends_ok = false;
                    break;
                };
                pts.push(array(p));
            }
            if !ends_ok {
                break;
            }
            if !end_faces.contains(g) {
                end_faces.push(*g);
            }
            raw_ends.push((outward(flat_end), pts));
        }
        if !ends_ok {
            continue;
        }
        let end_planes = match ms::fillet_end_planes(&raw_ends, accept) {
            Ok(Some(eps)) => eps,
            Ok(None) => continue,
            Err(e) if stops(&e) => return Err(ops_error(format!("root fillet face {f}"), e)),
            Err(_) => continue,
        };
        let pairs_a: Vec<usize> = pairs.iter().enumerate().filter(|(_, p)| p.is_flat() && p.faces.contains(&fa)).map(|(i, _)| i).collect();
        let pairs_b: Vec<usize> = pairs.iter().enumerate().filter(|(_, p)| p.is_flat() && p.faces.contains(&fb)).map(|(i, _)| i).collect();
        if pairs_a.is_empty() || pairs_b.is_empty() {
            continue;
        }
        // The two faces must belong to different walls (no shared pair and no shared face).
        let disjoint = pairs_a.iter().all(|ia| {
            pairs_b
                .iter()
                .all(|ib| ia != ib && pairs.get(*ia).zip(pairs.get(*ib)).is_some_and(|(pa, pb)| !pa.faces.iter().any(|x| pb.faces.contains(x))))
        });
        if !disjoint {
            continue;
        }
        // Leave alone any cylinder with an overlapping coaxial facing partner (such as an
        // out-of-range sheet-metal bend), while allowing unrelated coaxial features at another
        // axial station that share no chart area with this fillet.
        let mut has_bend_partner = false;
        for (g, other) in rounds.faces.iter().enumerate() {
            if g == f {
                continue;
            }
            let Some(other) = other else { continue };
            let facing = facing_cylinders(&round.cylinder, &other.cylinder).map_err(|e| ops_err(&format!("faces {f} and {g}"))(e))?;
            if let Some(facing) = facing
                && coaxial_cylinders_overlap(look, f, g, facing.mid_radius)?
            {
                has_bend_partner = true;
                break;
            }
        }
        if has_bend_partner {
            continue;
        }
        let [ep0, ep1] = &end_planes;
        let rf = match ms::root_fillet(&round.cylinder, &outward(flat_a), *edge_a, &outward(flat_b), *edge_b, [Some(ep0), Some(ep1)], accept) {
            Ok(Some(rf)) => rf,
            Ok(None) => continue,
            Err(e) if stops(&e) => return Err(ops_error(format!("root fillet face {f}"), e)),
            Err(_) => continue,
        };
        // Both virtual strips must extend outside the existing unextended face regions.
        let strip_clear = |flat: &Flat, quad: &[[f64; 3]; 4]| -> Result<bool> {
            let frame = frame_of(&flat.plane);
            let mut pts = Vec::with_capacity(4);
            for p in quad {
                let [u, v] = match ms::in_frame(&frame, *p) {
                    Ok(uv) => uv,
                    Err(e) if stops(&e) => return Err(ops_error(format!("root fillet face {f}"), e)),
                    Err(_) => return Ok(false),
                };
                pts.push(Vec2::new(u, v));
            }
            let qr = Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() };
            if qr.area() <= look.tol * look.tol {
                return Ok(false);
            }
            let inter = planar_regions_boolean(std::slice::from_ref(&flat.region), std::slice::from_ref(&qr), BoolOp::Intersect, slack)
                .map_err(|e| DocError::Invalid(format!("midsurface: root fillet strip check on face {f}: {e}")))?;
            let area: f64 = inter.iter().map(Region2::area).sum();
            Ok(area <= look.tol * look.tol)
        };
        if !strip_clear(flat_a, &rf.strip_a)? || !strip_clear(flat_b, &rf.strip_b)? {
            continue;
        }
        candidates.push(BridgedFillet { face: f, wall_faces: [fa, fb], end_faces, rf, pairs_a, pairs_b });
    }
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    // A concave root fillet adds uninterrupted solid material behind the arc: all three midpoint
    // probes must lie strictly inside solid material (`PointClass::Inside`, i.e. `Some(false)`),
    // exact rays along the full sharp edge and both strip midlines must meet no face strictly
    // between their ends, and no unrelated body edge may enter the fillet corner wedge.
    let mut probes: Vec<[f64; 3]> = Vec::with_capacity(candidates.len() * 3);
    for c in &candidates {
        probes.push(c.rf.probe_a);
        probes.push(c.rf.probe_b);
        probes.push(c.rf.probe_corner);
    }
    let airs = classify_probes(look.body, &probes)?;
    let ray_clear = |line: ms::Line, len: f64| -> bool {
        let margin = accept.min(0.05 * len);
        let (hits, untested) = ray_answered(look.q, vec3(line.point), vec3(line.direction), look.tol.min(1e-6), len);
        untested.is_none() && !hits.iter().any(|(s, _, _)| *s > margin && *s < len - margin)
    };
    let mut bridged: Vec<BridgedFillet> = Vec::new();
    for (idx, c) in candidates.into_iter().enumerate() {
        let base = idx * 3;
        if airs.get(base).copied().flatten() != Some(false)
            || airs.get(base + 1).copied().flatten() != Some(false)
            || airs.get(base + 2).copied().flatten() != Some(false)
        {
            continue;
        }
        if !c.rf.span_rays.iter().all(|(line, len)| ray_clear(*line, *len)) {
            continue;
        }
        let mut own_faces = vec![c.face, c.wall_faces[0], c.wall_faces[1]];
        own_faces.extend(&c.end_faces);
        let other_points: Vec<[f64; 3]> = look
            .samples
            .iter()
            .filter(|(_, edge_idx)| !look.q.edge_faces(*edge_idx).into_iter().any(|g| own_faces.contains(&g)))
            .map(|(pt, _)| *pt)
            .collect();
        let wedge_clear = match ms::fillet_wedge_interior(&c.rf.wedge, &other_points, accept) {
            Ok(inside) => !inside,
            Err(e) if stops(&e) => return Err(ops_error(format!("root fillet face {}", c.face), e)),
            Err(_) => false,
        };
        if wedge_clear {
            bridged.push(c);
        }
    }
    // Accumulate all strips per face and re-evaluate every affected pair; if any pair fails to
    // re-evaluate (for example, a drafted wall whose extended root now exceeds `max_thickness`),
    // drop the fillets touching that pair and retry.
    loop {
        if bridged.is_empty() {
            return Ok(Vec::new());
        }
        let mut strips_by_face: std::collections::BTreeMap<usize, Vec<[[f64; 3]; 4]>> = std::collections::BTreeMap::new();
        let mut edges_by_pair: std::collections::BTreeMap<usize, Vec<BridgedEdge>> = std::collections::BTreeMap::new();
        let mut affected_pairs: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        for bf in &bridged {
            let [fa, fb] = bf.wall_faces;
            strips_by_face.entry(fa).or_default().push(bf.rf.strip_a);
            strips_by_face.entry(fb).or_default().push(bf.rf.strip_b);
            // Each strip's corners in order: two on the fillet, then the sharp edge's two back.
            let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (bf.rf.strip_a, bf.rf.strip_b);
            let be = BridgedEdge {
                faces: if fa <= fb { [fa, fb] } else { [fb, fa] },
                ends: bf.rf.sharp_edge,
                end_faces: bf.end_faces.clone(),
                corners: [(fa, a0, a3), (fa, a1, a2), (fb, b0, b3), (fb, b1, b2)],
            };
            for &pi in bf.pairs_a.iter().chain(&bf.pairs_b) {
                affected_pairs.insert(pi);
                let list = edges_by_pair.entry(pi).or_default();
                if !list.contains(&be) {
                    list.push(be.clone());
                }
            }
        }
        let mut updated: Vec<(usize, Pair)> = Vec::with_capacity(affected_pairs.len());
        let mut failed_pair: Option<usize> = None;
        for pi in affected_pairs {
            let Some(p) = pairs.get(pi) else { continue };
            let [f0, f1] = p.faces;
            let (Some(flat0), Some(flat1)) = (flats.get(f0).and_then(Option::as_ref), flats.get(f1).and_then(Option::as_ref)) else {
                failed_pair = Some(pi);
                break;
            };
            let s0 = strips_by_face.get(&f0).map(Vec::as_slice).unwrap_or(&[]);
            let s1 = strips_by_face.get(&f1).map(Vec::as_slice).unwrap_or(&[]);
            let rebuilt = if p.draft == 0.0 {
                match pair_of_with_strips(look, [f0, f1], flat0, flat1, p.thickness, p.mid, s0, s1) {
                    Ok(np) => np,
                    Err(e) if stopped(&e) => return Err(e),
                    Err(_) => None,
                }
            } else {
                let over = [reach(flat0, look.body, look.tol), reach(flat1, look.body, look.tol)];
                let Some(d) = drafted_planes(&outward(flat0), &outward(flat1), over).map_err(|e| ops_err(&format!("faces {f0} and {f1}"))(e))? else {
                    failed_pair = Some(pi);
                    break;
                };
                match drafted_pair_with_strips(look, [f0, f1], flat0, flat1, &d, s0, s1) {
                    Ok(Drafted::Pair(np)) => Some(*np),
                    Ok(_) => None,
                    Err(e) if stopped(&e) => return Err(e),
                    Err(_) => None,
                }
            };
            match rebuilt {
                Some(mut np) => {
                    np.bridged = edges_by_pair.remove(&pi).unwrap_or_default();
                    updated.push((pi, np));
                }
                None => {
                    failed_pair = Some(pi);
                    break;
                }
            }
        }
        if let Some(bad_pi) = failed_pair {
            bridged.retain(|bf| !bf.pairs_a.contains(&bad_pi) && !bf.pairs_b.contains(&bad_pi));
            continue;
        }
        for (pi, np) in updated {
            if let Some(slot) = pairs.get_mut(pi) {
                *slot = np;
            }
        }
        return Ok(bridged);
    }
}

/// The pairs (indices) whose walls hold face `face`, when it borders them and every point of its
/// edges we check, plus an interior point on a flat face, lies in one of them (or in the corner
/// wedge of a bridged root fillet bordering `face`). With them, the distinct sets of those pairs
/// that hold each point (see [`Leftover`]). Empty otherwise.
fn rim_of(
    body: &Body,
    q: &Query,
    face: usize,
    flat: Option<&Flat>,
    pairs: &[Pair],
    bridged: &[BridgedFillet],
    tol: f64,
) -> Result<(Vec<usize>, Vec<Vec<usize>>)> {
    let none = || (Vec::new(), Vec::new());
    let edges = face_edges(q, face);
    let mut near: Vec<usize> = Vec::new();
    let mut near_fillets: Vec<&BridgedFillet> = Vec::new();
    for e in &edges {
        for g in q.edge_faces(*e) {
            if g == face {
                continue;
            }
            for (i, p) in pairs.iter().enumerate() {
                if p.faces.contains(&g) && !near.contains(&i) {
                    near.push(i);
                }
            }
            if let Some(bf) = bridged.iter().find(|bf| bf.face == g) {
                if !near_fillets.iter().any(|x| x.face == bf.face) {
                    near_fillets.push(bf);
                }
                for &i in bf.pairs_a.iter().chain(&bf.pairs_b) {
                    if !near.contains(&i) {
                        near.push(i);
                    }
                }
            }
        }
    }
    if near.is_empty() {
        return Ok(none());
    }
    // The edges' exact points: their ends and seven between (an arc's bulge shows).
    let Some(mut points) = edge_points(q, face) else { return Ok(none()) };
    if points.is_empty() {
        return Ok(none());
    }
    // A tray's walls hold every edge of its floor, but leave the middle uncovered.
    // Use an interior point verified on the exact trimmed face so a polyline scan
    // cannot miss a thin curved rim (like a narrow tube end) and drop it.
    points.extend(inside_point(body, q, face, flat, None, tol)?.filter(|&p| q.face_contains(face, vec3(p), tol)));
    let slack = tol * 100.0;
    // A freeform wall's material is read on its two faces by the kernel, all the points at once
    // first: a wall that holds them all is asked no more. A point it cannot read is not held;
    // work that was stopped stops.
    let free_holds = |pair: &Pair, points: &[[f64; 3]]| -> Result<bool> {
        match body.offset_wall_holds(pair.faces, pair.thickness, points, slack) {
            Ok(h) => Ok(h),
            Err(e @ KernelError::Stopped(_)) => Err(DocError::Kernel(e)),
            Err(_) => Ok(false),
        }
    };
    let mut holds_all: Vec<bool> = Vec::with_capacity(near.len());
    for i in &near {
        holds_all.push(match pairs.get(*i) {
            Some(pair) if pair.free.is_some() => free_holds(pair, &points)?,
            _ => false,
        });
    }
    let mut held_by: Vec<Vec<usize>> = Vec::new();
    for p in &points {
        let mut holders = Vec::new();
        for (n, i) in near.iter().enumerate() {
            let Some(pair) = pairs.get(*i) else { continue };
            // A point a wall's test refuses is not held by it; work that was stopped stops.
            let holds = if holds_all.get(n).copied().unwrap_or(false) {
                true
            } else if pair.free.is_some() {
                free_holds(pair, std::slice::from_ref(p))?
            } else {
                match ms::wall_holds(&pair.wall, std::slice::from_ref(p), slack) {
                    Ok(h) => h,
                    Err(e) if stops(&e) => return Err(ops_error(format!("the rim test of face {face}"), e)),
                    Err(_) => false,
                }
            };
            if holds {
                holders.push(*i);
            }
        }
        if !holders.is_empty() {
            if !held_by.contains(&holders) {
                held_by.push(holders);
            }
            continue;
        }
        // A point on a bridged root fillet's end arc lies outside both wall slabs, inside the
        // fillet's corner wedge: it is covered when both walls meeting at that fillet are built.
        let mut in_wedge = false;
        for bf in &near_fillets {
            let holds = match ms::fillet_wedge_holds(&bf.rf.wedge, std::slice::from_ref(p), slack) {
                Ok(h) => h,
                Err(e) if stops(&e) => return Err(ops_error(format!("the rim test of face {face}"), e)),
                Err(_) => false,
            };
            if holds {
                in_wedge = true;
                if !held_by.contains(&bf.pairs_a) {
                    held_by.push(bf.pairs_a.clone());
                }
                if !held_by.contains(&bf.pairs_b) {
                    held_by.push(bf.pairs_b.clone());
                }
                break;
            }
        }
        if !in_wedge {
            return Ok(none());
        }
    }
    Ok((near, held_by))
}

/// What `q` shares, read in `to`'s coordinates; `None` when it has a curved edge.
fn in_frame(q: &Pair, to: &Plane, sag: f64) -> Option<Vec<Region2>> {
    regions_in_frame(&q.shared, &q.frame, to, sag)
}

/// `regions`, in `from`'s coordinates, in `to`'s: curved edges on chords within `sag`.
fn regions_in_frame(regions: &[Region2], from: &Plane, to: &Plane, sag: f64) -> Option<Vec<Region2>> {
    let (from, to) = (frame_of(from), frame_of(to));
    // A straight segment by its start; a curved one by its points within `sag` (each segment's
    // last point is the next one's first).
    let map = |lp: &Loop2| -> Option<Loop2> {
        let mut pts: Vec<Vec2> = Vec::new();
        for seg in &lp.segs {
            let along: Vec<Vec2> = match seg {
                Seg2::Line { a, .. } => vec![*a],
                _ => {
                    let mut p = seg.polyline(sag);
                    p.pop();
                    p
                }
            };
            for a in along {
                let p = ms::from_frame(&from, [a.x, a.y]).ok()?;
                let [u, v] = ms::in_frame(&to, p).ok()?;
                pts.push(Vec2::new(u, v));
            }
        }
        (pts.len() >= 3).then(|| Loop2::polygon(&pts))
    };
    regions
        .iter()
        .map(|r| {
            let outer = map(&r.outer)?.ccw();
            let holes = r.holes.iter().map(|h| map(h).map(|l| l.ccw().reversed())).collect::<Option<Vec<_>>>()?;
            Some(Region2 { outer, holes })
        })
        .collect()
}

/// What two pairs' shared regions have in common, piece by piece. `None` when they cannot be
/// compared; the boolean's refusal, as its message, when it refuses. Curved edges are read within
/// `sag`.
fn shared_overlap(p: &Pair, q: &Pair, slack: f64, sag: f64) -> std::result::Result<Option<Vec<Region2>>, String> {
    // Read in a flat pair's frame where there is one: it is parallel to the face the two share,
    // so the other's region, wherever it was read, lands where it lies on that face (to within
    // a drafted region's own offset). A drafted pair's bisector is tilted to that face: a flat
    // neighbour's region, read on its other face a whole thickness away, would stand off by
    // that thickness times sin(draft / 2) there.
    let frame = if p.draft == 0.0 || q.draft != 0.0 { &p.frame } else { &q.frame };
    let Some(theirs) = in_frame(q, frame, sag) else { return Ok(None) };
    let Some(ours) = in_frame(p, frame, sag) else { return Ok(None) };
    planar_regions_boolean(&ours, &theirs, BoolOp::Intersect, slack).map(Some).map_err(|e| e.to_string())
}

/// The area of the pieces of an overlap (`pieces`) wider on average than `width` (twice their
/// area over the length round them): pieces that, taken as where two walls meet, are so only
/// within the chords' allowance, not within the drafted readings' offset and the tolerance.
fn undecided_area(pieces: &[Region2], width: f64) -> f64 {
    pieces
        .iter()
        .map(|r| (r.area(), r.loops().flat_map(|l| l.segs.iter()).map(|s| s.length()).sum::<f64>()))
        .filter(|(a, round)| *round > 0.0 && 2.0 * a / round > width)
        .map(|(a, _)| a)
        .sum()
}

/// The area of the pieces of an overlap (`pieces`) that are a wall both pairs cover, not where
/// they only touch: a piece counts when some part of it is wider than `contact`, how far apart the
/// two regions' readings can stand where they touch. A piece wider than that on average (twice
/// its area over the length round it) has such a part; any other is worn down by `contact` (the
/// kernel's [`ms::eroded`]) and counts if anything is left. A piece no larger than `tol` squared
/// never counts; with no contact slack (two flat, straight-edged pairs) every other piece does.
/// The kernel's refusal, as its message.
fn competing_area(pieces: &[Region2], contact: f64, tol: f64, slack: f64) -> std::result::Result<f64, String> {
    let mut area = 0.0;
    for r in pieces {
        let (a, round) = (r.area(), r.loops().flat_map(|l| l.segs.iter()).map(|s| s.length()).sum::<f64>());
        if a <= tol * tol {
            continue;
        }
        let wide = contact <= 0.0
            || round <= 0.0
            || 2.0 * a / round > contact
            || ms::eroded(std::slice::from_ref(r), contact, slack).map_err(|e| e.to_string())?.iter().any(|left| left.area() > 0.0);
        if wide {
            area += a;
        }
    }
    Ok(area)
}

/// Whether a pair's shared region has a curved edge (read as chords when compared).
fn has_curves(p: &Pair) -> bool {
    p.chords || p.shared.iter().flat_map(|r| r.loops()).flat_map(|l| l.segs.iter()).any(|s| !matches!(s, Seg2::Line { .. }))
}

/// How far apart two pairs' regions can stand where they only touch, as their reading leaves
/// them: a drafted pair's region is its faces seen along its bisector's normal, which stands off a
/// neighbour's (seen along its own) by up to half its thickness times tan(draft / 2); counted
/// generously as its thickest times the draft (radians) over 2. Curved edges read as chords within
/// `sag` add twice that. Zero for two flat pairs with straight edges: they touch exactly. Two
/// drafted pairs are read on one's bisector (there is no flat frame), where the other's region,
/// tilted by both drafts, stands off by up to half its thickness times sin of half their sum:
/// counted as the thicker's thickest at the mean of the two drafts.
fn touching_slack(p: &Pair, q: &Pair, sag: f64) -> std::result::Result<f64, String> {
    let drafted = |t: f64, d: f64| drafted_contact_offset(t, d).map_err(|e| e.to_string());
    let chords = if has_curves(p) || has_curves(q) { 2.0 * sag } else { 0.0 };
    let own = drafted(p.thickest, p.draft)?.max(drafted(q.thickest, q.draft)?);
    let across = if p.draft > 0.0 && q.draft > 0.0 { drafted(p.thickest.max(q.thickest), 0.5 * (p.draft + q.draft))? } else { 0.0 };
    Ok(own.max(across) + chords)
}

/// A region's outline alone, its holes filled.
fn filled(r: &Region2) -> Region2 {
    Region2 { outer: r.outer.clone(), holes: Vec::new() }
}

/// A region's holes, each as a region of its own.
fn openings(r: &Region2) -> Vec<Region2> {
    r.holes.iter().map(|h| Region2 { outer: h.ccw(), holes: Vec::new() }).collect()
}

/// Whether `p` lies in `r` and at least `margin` from each of its edges (not on its outline or a
/// hole's, where a wall's own rim and bores have their edges).
fn well_inside(r: &Region2, p: Vec2, margin: f64) -> bool {
    r.contains(p) && clear_of_edges(r, p, margin)
}

/// Whether `p` lies at least `margin` from each edge of `r`.
fn clear_of_edges(r: &Region2, p: Vec2, margin: f64) -> bool {
    r.loops().flat_map(|l| l.segs.iter()).all(|s| s.point_at(s.closest_param(p)).dist(p) >= margin)
}

#[cfg(test)]
thread_local! {
    /// How many times [`HalfWalls`] has asked the kernel's wall test on this thread.
    static HALF_WALL_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many loops [`HalfWalls::first`] has prepared on this thread: a polyline each at most.
    static LOOPS_PREPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many points it has tested on this thread: each made at least one polyline before.
    static POINTS_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test switch: it tests each point with [`well_inside`], as before.
    static TESTED_AS_BEFORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The samples (exact points of the body's edges) between the two faces of a flat wall `gap`
/// thick, read in face `a`'s frame. `mid` is the plane halfway between the faces; the kernel's
/// wall test reads the two halves of the wall either side of it, each `margin` short of its face.
/// Whether a sample lies in a half depends on the wall alone, not on the region searched: it is
/// asked once per sample and kept for every opening of the pair, so each search makes the same
/// tests on the same points, in the same order, as asking afresh.
struct HalfWalls<'a> {
    samples: &'a [([f64; 3], usize)],
    frame: Frame,
    halves: [Wall; 2],
    margin: f64,
    /// Each sample's answer once asked: its point in `frame` when it lies in a half, else `None`.
    seen: Vec<Option<Option<Vec2>>>,
}

impl<'a> HalfWalls<'a> {
    fn new(samples: &'a [([f64; 3], usize)], a: &Flat, mid: &OutwardPlane, gap: f64, margin: f64) -> Self {
        let margin = margin.min(gap * 0.25);
        let half = gap * 0.5 - margin;
        let [x, y, z] = mid.outward;
        let halves = [
            Wall::Flat { face: *mid, thickness: half },
            Wall::Flat { face: OutwardPlane { point: mid.point, outward: [-x, -y, -z] }, thickness: half },
        ];
        HalfWalls { samples, frame: frame_of(&a.plane), halves, margin, seen: vec![None; samples.len()] }
    }

    /// The first sample, not one of `skip`, that lies strictly between the two faces, more than
    /// the margin from either, and well inside `shared`. `None` when there is none. The regions'
    /// polylines are made once for the search, when a sample first needs them.
    fn first(&mut self, shared: &[Region2], skip: &[[f64; 3]]) -> Option<[f64; 3]> {
        let HalfWalls { samples, frame, halves, margin, seen } = self;
        let (frame, halves, margin) = (&*frame, &halves[..], *margin);
        #[cfg(test)]
        if TESTED_AS_BEFORE.get() {
            return samples.iter().zip(seen.iter_mut()).filter(|((p, _), _)| !skip.contains(p)).find_map(|((p, _), seen)| {
                let at = *seen.get_or_insert_with(|| in_half(halves, frame, *p));
                at.filter(|uv| shared.iter().any(|r| well_inside(r, *uv, margin))).map(|_| *p)
            });
        }
        let mut regions: Option<Vec<_>> = None;
        samples.iter().zip(seen.iter_mut()).filter(|((p, _), _)| !skip.contains(p)).find_map(|((p, _), seen)| {
            let uv = (*seen.get_or_insert_with(|| in_half(halves, frame, *p)))?;
            let regions = regions.get_or_insert_with(|| {
                #[cfg(test)]
                LOOPS_PREPARED.with(|n| n.set(n.get() + shared.iter().flat_map(Region2::loops).count()));
                shared.iter().map(|r| (r, r.prepared())).collect()
            });
            let inside = regions.iter().any(|(r, prepared)| {
                #[cfg(test)]
                POINTS_TESTED.with(|n| n.set(n.get() + 1));
                prepared.contains(uv) && clear_of_edges(r, uv, margin)
            });
            inside.then_some(*p)
        })
    }
}

/// Where `p` lies in `frame` when it lies in one of `halves` (the kernel's test, no slack).
fn in_half(halves: &[Wall], frame: &Frame, p: [f64; 3]) -> Option<Vec2> {
    let inside = halves.iter().any(|w| {
        #[cfg(test)]
        HALF_WALL_ASKS.with(|n| n.set(n.get() + 1));
        ms::wall_holds(w, std::slice::from_ref(&p), 0.0).unwrap_or(false)
    });
    if !inside {
        return None;
    }
    let [u, v] = ms::in_frame(frame, p).ok()?;
    Some(Vec2::new(u, v))
}

/// The first of `samples` (each a point and its edge) that lies in one of `walls` (the kernel's
/// test, no slack) and well inside `shared` (read in `frame`), `margin` from its edges, and whose
/// edge `skip` does not pass over.
fn edge_inside(
    samples: &[([f64; 3], usize)],
    frame: &Plane,
    walls: &[Wall],
    shared: &[Region2],
    margin: f64,
    skip: &dyn Fn(usize) -> bool,
) -> Option<[f64; 3]> {
    let frame = frame_of(frame);
    samples.iter().filter(|(_, e)| !skip(*e)).map(|(p, _)| *p).find(|s| {
        let inside = walls.iter().any(|w| ms::wall_holds(w, std::slice::from_ref(s), 0.0).unwrap_or(false));
        if !inside {
            return false;
        }
        let Ok([u, v]) = ms::in_frame(&frame, *s) else { return false };
        shared.iter().any(|r| well_inside(r, Vec2::new(u, v), margin))
    })
}

/// Whether `p` lies in air (outside the body's material, or in a cavity), by the body's exact
/// point classification: `Some(false)` in its material, `None` on its boundary or where the
/// classification refuses.
fn air_at(body: &Body, p: [f64; 3]) -> Option<bool> {
    #[cfg(test)]
    AIR_ASKS.with(|n| n.set(n.get() + 1));
    air(body.classify_point(vec3(p)).ok()?)
}

/// [`air_at`]'s answer for a point of class `c`.
fn air(c: solidcraft_kernel::PointClass) -> Option<bool> {
    match c {
        solidcraft_kernel::PointClass::Outside => Some(true),
        solidcraft_kernel::PointClass::Inside => Some(false),
        solidcraft_kernel::PointClass::OnBoundary => None,
    }
}

#[cfg(test)]
thread_local! {
    /// How many times the openings' middle points were classified on this thread (a batch counts
    /// once).
    static AIR_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test switch: [`Airs`] classifies each point on its own, as before the batch.
    static AIR_ONE_BY_ONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`air_at`] at the middle point of each opening of a wall (`None`: it has none), with all the
/// points classified in one call ([`Body::classify_points`]: one classification of the body, not
/// one a point). The batch gives each point the class [`Body::classify_point`] gives it. When it
/// fails (as a whole, on the first point it cannot classify) or another kernel holds the body
/// (which the single call asks first), each point is classified on its own when it is read.
struct Airs<'a> {
    body: &'a Body,
    middles: Vec<Option<[f64; 3]>>,
    /// Each opening's class from the batch, when it answered.
    batch: Option<Vec<Option<solidcraft_kernel::PointClass>>>,
}

impl<'a> Airs<'a> {
    fn of(body: &'a Body, middles: Vec<Option<[f64; 3]>>) -> Self {
        let at: Vec<Vec3> = middles.iter().flatten().map(|p| vec3(*p)).collect();
        #[cfg(test)]
        if AIR_ONE_BY_ONE.get() {
            return Airs { body, middles, batch: None };
        }
        let batch = if at.len() > 1 && body.held_body().is_none() {
            #[cfg(test)]
            AIR_ASKS.with(|n| n.set(n.get() + 1));
            body.classify_points(&at).ok().map(|classes| {
                let mut classes = classes.into_iter();
                middles.iter().map(|p| p.and_then(|_| classes.next())).collect()
            })
        } else {
            None
        };
        Airs { body, middles, batch }
    }

    /// [`air_at`] at opening `i`'s middle point; `None` when it has none.
    fn at(&self, i: usize) -> Option<bool> {
        match &self.batch {
            Some(classes) => air(classes.get(i).copied().flatten()?),
            None => air_at(self.body, self.middles.get(i).copied().flatten()?),
        }
    }
}

/// The kernel's exact ray from `o` along `d` to `reach` ([`Query::ray_known_in_segment`]): the meetings
/// with every face it meets exactly, nearest first, and the first face it could not test, if any.
/// A face met is certain, whatever face was left untested (a torus whose box holds the start).
fn ray_answered(q: &Query, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
    q.ray_known_in_segment(o, d, accept, reach)
}

/// The pair of `a` (face `faces[0]`) and `b`, or `None` when they share no area. The sheet covers
/// what the two faces' outlines share, less the openings through both (a hole); an opening in one
/// face only (a boss's foot, a blind pocket), or in both with material between, is filled over
/// and counted in `filled_over`.
fn pair_of(look: &Look, faces: [usize; 2], a: &Flat, b: &Flat, gap: f64, mid: OutwardPlane) -> Result<Option<Pair>> {
    pair_of_with_strips(look, faces, a, b, gap, mid, &[], &[])
}

/// [`pair_of`], extending `faces[0]` by `strips_a` and `faces[1]` by `strips_b` (virtual
/// sharp-corner strips from bridged root fillets) before overlapping, while keeping `Pair.points`
/// strictly on the original unextended B-rep faces.
#[allow(clippy::too_many_arguments)]
fn pair_of_with_strips(
    look: &Look,
    faces: [usize; 2],
    a: &Flat,
    b: &Flat,
    gap: f64,
    mid: OutwardPlane,
    strips_a: &[[[f64; 3]; 4]],
    strips_b: &[[[f64; 3]; 4]],
) -> Result<Option<Pair>> {
    let Look { body, q, opts, tol, samples } = *look;
    let slack = tol.clamp(1e-9, 1e-4);
    let frame_a = frame_of(&a.plane);
    let region_a = extend_region_in_frame(&a.region, &frame_a, strips_a, slack, &format!("root fillet extension on face {}", faces[0]))?;
    // `b` in `a`'s coordinates.
    let Some(raw_b_in_a) = face_region(body, q, &a.plane, b.out, faces[1], tol) else { return Ok(None) };
    let b_in_a = extend_region_in_frame(&raw_b_in_a, &frame_a, strips_b, slack, &format!("root fillet extension on face {}", faces[1]))?;
    let boolean = |x: &[Region2], y: &[Region2], op: BoolOp| {
        planar_regions_boolean(x, y, op, slack)
            .map_err(|e| DocError::Invalid(format!("midsurface: overlap of faces {} and {}: {e}", faces[0], faces[1])))
    };
    // The first face (not the pair's own, nor one of `skip`: the slanted bores' own faces, the
    // wall's boundary) the kernel's exact ray from `a`'s plane at `p` (in its frame) meets before
    // the partner: its depth and index, or the face it could not test.
    let between = |p: Vec2, skip: &[usize]| -> std::result::Result<Option<(f64, usize)>, usize> {
        let Ok(on_a) = ms::from_frame(&frame_of(&a.plane), [p.x, p.y]) else { return Ok(None) };
        // Only as far as the partner: a face past it (or a freeform one only past it) is not
        // asked. The partner stands where the kernel measures it from this point: faces paired as
        // parallel stand off from each other by up to the zone tolerance far along the wall.
        // (`on_a` is on `a`'s face: every point of it lies within twice its reach of `on_a`)
        let over = [2.0 * reach(a, body, tol), reach(b, body, tol)];
        let here = facing_planes(&OutwardPlane { point: on_a, outward: array(a.out) }, &outward(b), over).ok().flatten().map_or(gap, |f| f.thickness);
        // A face found before one the kernel could not test is still a blocker.
        // From `tol` out (or 1e-6, the face test's own reach, when that is nearer): every face
        // the filter below takes is asked for.
        let (hits, untested) = ray_answered(q, vec3(on_a), -a.out, tol.min(1e-6), here);
        match hits.iter().find(|(s, f, _)| *s > tol && *s < here - tol && *f != faces[0] && *f != faces[1] && !skip.contains(f)) {
            Some((s, f, _)) => Ok(Some((*s, *f))),
            None => untested.filter(|f| !skip.contains(f)).map_or(Ok(None), Err),
        }
    };
    let mut notes = Vec::new();
    let outline = boolean(&[filled(&region_a)], &[filled(&b_in_a)], BoolOp::Intersect)?;
    let (holes_a, holes_b) = (openings(&region_a), openings(&b_in_a));
    let mouths = if holes_a.is_empty() || holes_b.is_empty() { Vec::new() } else { boolean(&holes_a, &holes_b, BoolOp::Intersect)? };
    // Openings in both faces are a hole only where nothing lies between them: two blind pockets
    // facing each other across a floor of material are filled over, not cut out. One ray sees one
    // point: an opening that narrows between the faces (counterbores either side of a smaller
    // bore) has edges of the body strictly between the faces well inside the mouth; it is filled
    // over and listed for review rather than cut out whole.
    //
    // A straight bore through the wall at a slant opens the two faces in two ellipses side by
    // side: what they share is not the hole the halfway plane has. The bore's own section there
    // (the exact ellipse the kernel finds) is cut out instead, and the openings it explains are
    // no openings filled over. A steep bore's two mouths may share nothing at all (a radius-1
    // bore at 60 degrees through 4 mm opens the faces about 6.9 apart, each mouth 4 long): the
    // bore is found from the faces it borders, not from its mouths.
    let mut through = Vec::new();
    let mut marks: Vec<(Mark, String)> = Vec::new();
    // Points inside the faces' openings a slanted bore explains (those openings are closed, and
    // the bore's section cut out instead).
    let mut bored: Vec<Vec2> = Vec::new();
    // The exact points of the edges of the slanted bores cut out: the wall's own boundary.
    let mut bore_points: Vec<[f64; 3]> = Vec::new();
    // The faces of the slanted bores cut out: the wall's own boundary, never between its faces.
    let mut bore_faces: Vec<usize> = Vec::new();
    let mut sections: Vec<Region2> = Vec::new();
    let (bores, unplaced) = slanted_bores(look, faces, a, b, (&mid, &frame_of(&a.plane)));
    for g in unplaced {
        notes.push(format!(
            "unchecked: the bore of face {g} through faces {} and {} could not be placed exactly in their halfway plane; its openings are filled over",
            faces[0], faces[1]
        ));
    }
    // A bore's own edges' exact points (its seam runs between the faces: no step in it).
    let own_points = |gs: &[usize]| -> Vec<[f64; 3]> { gs.iter().filter_map(|g| edge_points(q, *g)).flatten().collect() };
    let step_note = |at: [f64; 3]| {
        format!(
            "stepped: an opening through faces {} and {} narrows between them (an edge of the body at ({:.3}, {:.3}, {:.3})); it is filled over, not cut out",
            faces[0], faces[1], at[0], at[1], at[2]
        )
    };
    // The edges' points between the faces, tested once for every opening below and the blocking
    // test after them.
    let mut walls = HalfWalls::new(samples, a, &mid, gap, tol * 100.0);
    // Nothing met between the faces is the same for air (a bore) and for solid (a pin, a boss on
    // each face): the body's exact point classification says which, at the mouth's middle on the
    // mid-plane. Every mouth's middle is classified in one call.
    let middles = mouths
        .iter()
        .map(|r| ms::from_frame(&frame_of(&a.plane), [r.interior_point().x, r.interior_point().y]).and_then(|p| ms::onto_plane(&mid, p)).ok())
        .collect();
    let airs = Airs::of(body, middles);
    for (i, r) in mouths.iter().enumerate() {
        // The one bore behind the mouth (its section's centre in it), if just one.
        let behind: Vec<&Bore> = bores.iter().filter(|x| r.contains(x.centre)).collect();
        let bore = if let [one] = behind.as_slice() { Some(*one) } else { None };
        let cut = bore.map_or(r, |x| &x.section);
        let own = bore.map(|x| own_points(&x.faces)).unwrap_or_default();
        match between(r.interior_point(), &[]) {
            Ok(None) => match airs.at(i) {
                Some(false) => {}
                None => notes.push(format!(
                    "unchecked: whether an opening in faces {} and {} goes through air or solid could not be told; it is filled over",
                    faces[0], faces[1]
                )),
                Some(true) => match walls.first(std::slice::from_ref(cut), &own) {
                    None => {
                        if let Some(x) = bore {
                            bored.push(r.interior_point());
                            sections.push(x.section.clone());
                            through.push(x.section.clone());
                            bore_points.extend(own);
                            bore_faces.extend(&x.faces);
                        } else {
                            through.push(r.clone());
                        }
                    }
                    Some(at) => {
                        let note = step_note(at);
                        marks.push((Mark::Step(at), note.clone()));
                        notes.push(note);
                    }
                },
            },
            Ok(Some(_)) => {}
            Err(f) => notes.push(format!("unchecked: face {f} could not be tested exactly for whether an opening goes through; it is filled over")),
        }
    }
    // Steep bores: no mouth shares their section's centre, and it lies within the wall. Nothing
    // but the bore itself between the faces there, and no edge of the body inside its section
    // between them: a hole, cut out as its section.
    for x in bores.iter().filter(|x| !mouths.iter().any(|r| r.contains(x.centre)) && outline.iter().any(|o| o.contains(x.centre))) {
        let own = own_points(&x.faces);
        match between(x.centre, &x.faces) {
            Ok(None) => match walls.first(std::slice::from_ref(&x.section), &own) {
                None => {
                    bored.extend(x.mouths);
                    sections.push(x.section.clone());
                    through.push(x.section.clone());
                    bore_points.extend(own);
                    bore_faces.extend(&x.faces);
                }
                Some(at) => {
                    let note = step_note(at);
                    marks.push((Mark::Step(at), note.clone()));
                    notes.push(note);
                }
            },
            // Something else lies between the faces in the bore: its openings are filled over
            // (and counted as such).
            Ok(Some(_)) => {}
            Err(f) => {
                notes.push(format!("unchecked: face {f} could not be tested exactly for whether a slanted bore goes through; it is filled over"))
            }
        }
    }
    let shared = if through.is_empty() || outline.is_empty() { outline } else { boolean(&outline, &through, BoolOp::Cut)? };
    let overlap_area: f64 = shared.iter().map(|r| r.area()).sum();
    if overlap_area <= tol * tol {
        return Ok(None);
    }
    // What both faces cover: the faces' own regions in common, or with a slanted bore's openings
    // closed and its section cut out instead.
    let both = if bored.is_empty() {
        boolean(std::slice::from_ref(&region_a), std::slice::from_ref(&b_in_a), BoolOp::Intersect)?
    } else {
        let unbored = |reg: &Region2| Region2 {
            outer: reg.outer.clone(),
            holes: reg.holes.iter().filter(|h| !bored.iter().any(|p| Region2 { outer: h.ccw(), holes: Vec::new() }.contains(*p))).cloned().collect(),
        };
        let closed = boolean(&[unbored(&region_a)], &[unbored(&b_in_a)], BoolOp::Intersect)?;
        if closed.is_empty() { closed } else { boolean(&closed, &sections, BoolOp::Cut)? }
    };
    let exact: f64 = both.iter().map(|r| r.area()).sum();
    let filled_over = if overlap_area - exact > tol * tol { overlap_area - exact } else { 0.0 };
    // Where the sheet is filled over, for a joint to take its share back (a tube's foot).
    let filled_regions = if filled_over > 0.0 && !both.is_empty() { boolean(&shared, &both, BoolOp::Cut)? } else { Vec::new() };
    let smaller = region_a.area().min(b_in_a.area()).max(f64::MIN_POSITIVE);
    let coverage = (exact / smaller).clamp(0.0, 1.0);
    let aspect = overlap_area.sqrt() / gap;
    if aspect < opts.min_aspect * (1.0 - RATIO_TOL) {
        notes.push(format!(
            "chunky: spans about {:.1} times its thickness ({:.3} mm), below {:.1}; a shell may not represent it",
            aspect, gap, opts.min_aspect
        ));
    }
    if coverage < MIN_COVERAGE - RATIO_TOL {
        notes.push(format!("partial: the faces overlap on only {:.0}% of the smaller one", coverage * 100.0));
    }
    // Anything solid-side between the two faces, seen from the middle of the biggest overlap?
    let biggest = shared.iter().max_by(|x, y| x.area().total_cmp(&y.area()));
    let mut blocked = false;
    if let Some(r) = biggest {
        match between(r.interior_point(), &bore_faces) {
            Ok(Some((s, f))) => {
                blocked = true;
                let note = format!("blocked: face {f} lies {s:.3} mm below face {} before the partner is reached", faces[0]);
                marks.push((Mark::FaceBlock(f), note.clone()));
                notes.push(note);
            }
            Ok(None) => {}
            Err(f) => notes.push(format!("unchecked: face {f} could not be tested for blocking exactly")),
        }
    }
    // One ray sees one point. Any other face between the two (a web under one point, a skin
    // inside) has edges there: an exact point of the body's edges strictly between the two
    // planes and well inside the shared region is material, or a void, the sheet would span. A
    // slanted bore's own edges are the wall's boundary.
    if !blocked && let Some((at, note)) = edge_block(&mut walls, &shared, &bore_points, faces) {
        marks.push((Mark::EdgeBlock(at), note.clone()));
        notes.push(note);
    }
    let confidence = if notes.is_empty() { Confidence::High } else { Confidence::Review };
    let point_b = face_region(body, q, &b.plane, b.out, faces[1], tol)
        .and_then(|r| ms::from_frame(&frame_of(&b.plane), [r.interior_point().x, r.interior_point().y]).ok());
    let point_a = inside_point(body, q, faces[0], Some(a), None, tol)?;
    let (Some(pa), Some(pb)) = (point_a, point_b) else { return Ok(None) };
    let wall = Wall::Flat { face: outward(a), thickness: gap };
    Ok(Some(Pair {
        faces,
        points: [pa, pb],
        thickness: gap,
        thinnest: gap,
        thickest: gap,
        draft: 0.0,
        thickness_origin: mid.point,
        thickness_gradient: [0.0; 3],
        overlap_area,
        coverage,
        aspect,
        confidence,
        notes,
        filled_over,
        filled: filled_regions,
        marks,
        explained: Vec::new(),
        bore_points,
        mid,
        frame: a.plane,
        out: a.out,
        shared,
        wall,
        round: None,
        free: None,
        chords: false,
        bridged: Vec::new(),
        rounds: None,
    }))
}

/// The first of the samples between the faces of flat pair `faces` (`walls`), not one of
/// `skip`, well inside `shared`, and the `blocked` note it makes.
fn edge_block(walls: &mut HalfWalls<'_>, shared: &[Region2], skip: &[[f64; 3]], faces: [usize; 2]) -> Option<([f64; 3], String)> {
    let at = walls.first(shared, skip)?;
    let note = format!(
        "blocked: an edge of the body runs between faces {} and {} at ({:.3}, {:.3}, {:.3}), inside the wall the sheet would span",
        faces[0], faces[1], at[0], at[1], at[2]
    );
    Some((at, note))
}

/// The faces of the body that share an edge with face `f`.
fn neighbours(q: &Query, f: usize) -> Vec<usize> {
    let mut out: Vec<usize> = face_edges(q, f).into_iter().flat_map(|e| q.edge_faces(e)).filter(|g| *g != f).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// [`neighbours`] of face `f` of `pair`, and the faces its bridged root fillets join it to: with the
/// fillet gone, the two meet at the sharp corner behind it.
fn neighbours_past_fillets(q: &Query, pair: &Pair, f: usize) -> Vec<usize> {
    let mut out = neighbours(q, f);
    out.extend(pair.bridged.iter().filter_map(|be| be.other(f)));
    out.sort_unstable();
    out.dedup();
    out
}

/// A straight bore through a flat pair at a slant ([`slanted_bores`]), read in the first face's
/// frame.
struct Bore {
    /// Its section in the halfway plane: four exact conic quarters.
    section: Region2,
    /// The section's centre, on the bore's axis.
    centre: Vec2,
    /// The bore's faces (one cylinder may be split in several).
    faces: Vec<usize>,
    /// The centres of its mouths in the two faces (where its axis crosses their planes): each
    /// lies in the opening the bore makes in that face.
    mouths: [Vec2; 2],
    /// Its cylinder (of its first face), which tells its other faces.
    cylinder: CylinderFace,
}

/// The bores of straight holes through the flat or drafted pair `faces` (first face `a`, second
/// `b`; sections and centres are read in `frame`, on the halfway plane or parallel to it) at a
/// slant: each a cylinder face bordering both faces, its material away from its axis, that
/// crosses the halfway plane `mid` tilted from square to its axis at all (the kernel's exact
/// section; a bore square to the wall opens both faces in its own section, and keeps their
/// openings). However slight the tilt, the two mouths lie apart and what they share is not the
/// section: the circle-joint tolerance does not decide this. Found from the faces they border,
/// whether or not their two mouths share anything. The faces of one cylinder (split in several,
/// as a STEP file often keeps it: two halves along its axis, or two pieces stacked across it,
/// each bordering one face) are one bore: the same radius and axis, and so the same section
/// centre. A bore is the faces of one cylinder that together border both faces. Also the
/// cylinder faces whose section could not be placed and that border both faces, alone or with
/// a face of a cylinder of the same radius and axis direction: a refusal to say, never taken for
/// no bore.
fn slanted_bores(look: &Look, faces: [usize; 2], a: &Flat, b: &Flat, (mid, frame): (&OutwardPlane, &Frame)) -> (Vec<Bore>, Vec<usize>) {
    let Look { body, q, tol, .. } = *look;
    let (first, second) = (neighbours(q, faces[0]), neighbours(q, faces[1]));
    let mut candidates: Vec<usize> = first.iter().chain(&second).copied().filter(|g| !faces.contains(g)).collect();
    candidates.sort_unstable();
    candidates.dedup();
    // Each cylinder found, with which of the two faces its faces border.
    let mut found: Vec<(Bore, [bool; 2])> = Vec::new();
    // The faces whose section could not be placed, with their cylinder and the faces they border.
    let mut refused: Vec<(usize, CylinderFace, [bool; 2])> = Vec::new();
    let same = (body.size() * 1e-9).max(1e-12);
    // The same radius and axis direction (either way along it): a comparison of the faces' own
    // numbers.
    let alike = |x: &CylinderFace, c: &CylinderFace| {
        (x.radius - c.radius).abs() <= same && (near(x.axis, c.axis, 1e-9) || near(x.axis, c.axis.map(|v| -v), 1e-9))
    };
    // Where the bore's axis crosses `plane`, in `frame`.
    let centre_in = |plane: &OutwardPlane, c: &CylinderFace| -> Option<Vec2> {
        let Ok(Some(PlaneCylinder::Ellipse { ellipse, .. })) = plane_meets_cylinder(plane, c.axis_point, c.axis, c.radius) else { return None };
        ms::in_frame(frame, ellipse.centre).ok().map(|[u, v]| Vec2::new(u, v))
    };
    for g in candidates {
        let borders = [first.contains(&g), second.contains(&g)];
        let Some(bore) = round_face(body, q, g, tol) else { continue };
        let c = bore.cylinder;
        // A bore's material lies away from its axis (the kernel decided it): a slanted round
        // outline of the wall, its material toward the axis, is no hole.
        if c.material_toward_axis {
            continue;
        }
        let ellipse = match plane_meets_cylinder(mid, c.axis_point, c.axis, c.radius) {
            Ok(Some(PlaneCylinder::Ellipse { ellipse, tilted: true, .. })) => ellipse,
            Err(_) => {
                refused.push((g, c, borders));
                continue;
            }
            Ok(_) => continue,
        };
        let Ok([u, v]) = ms::in_frame(frame, ellipse.centre) else {
            refused.push((g, c, borders));
            continue;
        };
        let centre = Vec2::new(u, v);
        // The same cylinder split in faces: the same radius and axis (either way along it), so
        // the same section, read to rounding. Two cylinders whose sections lie close are two
        // bores, whatever the tolerance asked for.
        if let Some((x, seen)) = found.iter_mut().find(|(x, _)| alike(&x.cylinder, &c) && near([x.centre.x, x.centre.y, 0.0], [u, v, 0.0], same)) {
            x.faces.push(g);
            seen[0] |= borders[0];
            seen[1] |= borders[1];
            continue;
        }
        let (Ok(quarters), Some(ma), Some(mb)) = (ellipse_in_frame(frame, &ellipse), centre_in(&outward(a), &c), centre_in(&outward(b), &c)) else {
            refused.push((g, c, borders));
            continue;
        };
        let segs = quarters
            .iter()
            .map(|k| Seg2::Conic { a: Vec2::new(k.a[0], k.a[1]), apex: Vec2::new(k.apex[0], k.apex[1]), b: Vec2::new(k.b[0], k.b[1]), w: k.w })
            .collect();
        found.push((
            Bore { section: Region2 { outer: Loop2 { segs }, holes: Vec::new() }, centre, faces: vec![g], mouths: [ma, mb], cylinder: c },
            borders,
        ));
    }
    // A face that could not be placed is said when it borders both faces, or one while another
    // face of a cylinder like its own borders the other (the same cylinder, perhaps: not known
    // without its section, so said rather than dropped).
    let unplaced = refused
        .iter()
        .filter(|(g, c, borders)| {
            let others = found.iter().filter(|(x, _)| alike(&x.cylinder, c)).map(|(_, s)| *s);
            let more = refused.iter().filter(|(h, d, _)| h != g && alike(d, c)).map(|(_, _, s)| *s);
            let all = others.chain(more).fold(*borders, |acc, s| [acc[0] || s[0], acc[1] || s[1]]);
            all[0] && all[1]
        })
        .map(|(g, _, _)| *g)
        .collect();
    (found.into_iter().filter(|(_, [x, y])| *x && *y).map(|(bore, _)| bore).collect(), unplaced)
}

/// What two drafted planar faces gave.
enum Drafted {
    /// A drafted wall.
    Pair(Box<Pair>),
    /// They overlap across material, but the wall's thinnest or thickest lies past the limits: as a
    /// flat wall's miss, at that thickness (mm).
    Missed(f64),
    /// Said as a miss at this thickness or gap (mm), but not shown to be one wall a larger
    /// thickness limit could take, so it does not hold a suggested limit down: the two share no
    /// area, the first look passed them over before their overlap was read, or, too thick, a
    /// face stands between them (or could not be tested for it).
    Unproven(f64),
    /// A wall within the limits, but its faces lean further apart than [`MAX_DRAFT_DEGREES`].
    Steep { draft: f64, gap: f64 },
    /// No wall: air between them, or the two cross where they overlap.
    NoWall,
}

/// The drafted wall of `a` (face `faces[0]`) and `b`, two planes tilted apart (`d`, the kernel's
/// bisector). As [`pair_of`] for a flat wall, but both faces are read on the bisector, where the
/// sheet lies: what their outlines share, less the openings through both, is the sheet. The
/// kernel gives the wall's thickness at each corner of it; the wall is one only where that is
/// positive everywhere (the material lies between the faces all over the sheet).
fn drafted_pair(look: &Look, faces: [usize; 2], a: &Flat, b: &Flat, d: &DraftedPlanes) -> Result<Drafted> {
    drafted_pair_with_strips(look, faces, a, b, d, &[], &[])
}

/// [`drafted_pair`], extending `faces[0]` by `strips_a` and `faces[1]` by `strips_b` (virtual
/// sharp-corner strips from bridged root fillets) in the bisector frame, while keeping
/// `Pair.points` strictly on the original unextended B-rep faces.
fn drafted_pair_with_strips(
    look: &Look,
    faces: [usize; 2],
    a: &Flat,
    b: &Flat,
    d: &DraftedPlanes,
    strips_a: &[[[f64; 3]; 4]],
    strips_b: &[[[f64; 3]; 4]],
) -> Result<Drafted> {
    let Look { body, q, opts, tol, samples } = *look;
    let what = format!("faces {} and {}", faces[0], faces[1]);
    let (pa, pb) = (outward(a), outward(b));
    let thick = |points: &[[f64; 3]]| drafted_thickness(&pa, &pb, points).map_err(ops_err(&what));
    // A first look, before the region booleans, for two faces bounded by straight edges alone.
    // The thickness is linear across the bisector, and a face's thickness carries over to its
    // image there, so over what the two faces share it lies between the larger of the two faces'
    // least and the smaller of their greatest, and a straight-edged face's least and greatest are
    // at its corners, which its edges' points include: the bound is exact. Only when that whole
    // range is far out is the pair passed over: its least past three times the limit, or its
    // greatest behind both faces by more than the limit (air between, or the faces' far side). A
    // curved edge's points can miss its extremes, so a face with one gets no first look: its pair
    // goes to the exact test below. The range is read for every pair all the same: a pair whose
    // faces turn out to share nothing reports its least as the gap it was missed at.
    // Read as the outlines are read below (a traced intersection edge, which has no tangent to
    // evaluate, is read too), at the sag they are read at.
    let sag = (body.size() * 1e-4).max(1e-4);
    // An edge the kernel cannot read leaves the candidate unchecked (the scan records it against
    // both faces), not passed over.
    let outline_of =
        |f: usize| outline_points(q, f, sag).ok_or_else(|| DocError::Invalid(format!("midsurface: {what}: face {f}'s edges could not be read")));
    let (mut edge_a, mut edge_b) = (outline_of(faces[0])?, outline_of(faces[1])?);
    edge_a.extend(strips_a.iter().flatten().copied());
    edge_b.extend(strips_b.iter().flatten().copied());
    let range = |points: &[[f64; 3]]| -> Result<(f64, f64)> {
        let t = thick(points)?;
        Ok((t.iter().copied().fold(f64::INFINITY, f64::min), t.iter().copied().fold(f64::NEG_INFINITY, f64::max)))
    };
    let ((least_a, most_a), (least_b, most_b)) = (range(&edge_a)?, range(&edge_b)?);
    let (least, most) = (least_a.max(least_b), most_a.min(most_b));
    if !(least.is_finite() && most.is_finite()) {
        return Ok(Drafted::NoWall);
    }
    if straight_edged(q, faces[0]) && straight_edged(q, faces[1]) {
        if most < -(opts.max_thickness + tol) {
            return Ok(Drafted::NoWall);
        }
        if least > opts.max_thickness * 3.0 + tol {
            return Ok(Drafted::Unproven(least));
        }
    }
    let plane = Plane { origin: vec3(d.bisector.point), x: vec3(d.x), y: vec3(d.y) };
    let frame = frame_of(&plane);
    // Both faces read on the bisector, which neither is parallel to: a round edge seen there is
    // not the sheet's own (each face shows it a little to its side), so each face is read as
    // polygons through its edges' exact points (a straight edge's two ends: exact), at the sag
    // face outlines are read at. They say which closing face each side of the sheet comes from;
    // where that is a cylinder or a cone, the sheet's edge is the exact curve the bisector cuts it in
    // ([`ClosingFaces`]). Any other curved edge stays its points, a sample: an S-bend in a spline edge
    // can stand off them by more than the sag, and the region, and the thickness the wall's
    // corners give, by as much (times the draft's tangent for the thickness).
    // A face that cannot be read so (an edge the kernel cannot read, a loop too small for three
    // points even at a fine sag) leaves the candidate unchecked: the scan records it against
    // both faces, never drops it.
    let read = |f: usize| {
        polygon_region(q, f, &frame, sag)
            .ok_or_else(|| DocError::Invalid(format!("midsurface: {what}: face {f}'s edges could not be read as polygons")))
    };
    let ((raw_a, mut rims_a), (raw_b, mut rims_b)) = (read(faces[0])?, read(faces[1])?);
    let slack = tol.clamp(1e-9, 1e-4);
    run_rims_on(&mut rims_a, &frame, strips_a, slack, &what)?;
    run_rims_on(&mut rims_b, &frame, strips_b, slack, &what)?;
    let ra = extend_region_in_frame(&raw_a, &frame, strips_a, slack, &format!("root fillet extension on face {}", faces[0]))?;
    let rb = extend_region_in_frame(&raw_b, &frame, strips_b, slack, &format!("root fillet extension on face {}", faces[1]))?;
    let boolean = |x: &[Region2], y: &[Region2], op: BoolOp| {
        planar_regions_boolean(x, y, op, slack).map_err(|e| DocError::Invalid(format!("midsurface: overlap of {what}: {e}")))
    };
    let thickness_at = |p: Vec2| -> Result<f64> {
        let on = ms::from_frame(&frame, [p.x, p.y]).map_err(ops_err(&what))?;
        Ok(thick(&[on])?.first().copied().unwrap_or(0.0))
    };
    // The first face (not the pair's own) the kernel's exact rays from the bisector at `p` (in its
    // frame) meet before either face is reached, along its normal both ways: its distance from the
    // bisector and its index, or the face it could not test.
    // Never one of `own`, the faces of a bore cut out there.
    let between = |p: Vec2, own: &[usize]| -> Result<std::result::Result<Option<(f64, usize)>, usize>> {
        let on = ms::from_frame(&frame, [p.x, p.y]).map_err(ops_err(&what))?;
        let half = thick(&[on])?.first().copied().unwrap_or(0.0) * 0.5;
        // A face found either way is the answer; one that could not be tested is only when
        // neither way finds one.
        let mut untested = None;
        for way in [vec3(d.bisector.outward), -vec3(d.bisector.outward)] {
            // Only as far as the faces, half the wall either way; a face found before one the
            // kernel could not test is still the answer.
            // From `tol` out (or 1e-6 when that is nearer), as the filter below asks.
            let (hits, refused) = ray_answered(q, vec3(on), way, tol.min(1e-6), half);
            if let Some((s, f, _)) = hits.iter().find(|(s, f, _)| *s > tol && *s < half - tol && !faces.contains(f) && !own.contains(f)) {
                return Ok(Ok(Some((*s, *f))));
            }
            untested = untested.or(refused);
        }
        // A wall no thicker than four times the tolerance here leaves no distance a face could
        // be found at (past `tol` from the bisector, short of `tol` from either face): nothing
        // was looked for, which is not nothing found. Unchecked, as an untested face is (the
        // first face, as the one the probe could not look past).
        if half - tol <= tol {
            return Ok(Err(untested.unwrap_or(faces[0])));
        }
        Ok(untested.map_or(Ok(None), Err))
    };
    let mut notes = Vec::new();
    let outline = boolean(&[filled(&ra)], &[filled(&rb)], BoolOp::Intersect)?;
    if outline.iter().map(Region2::area).sum::<f64>() <= tol * tol {
        // Sharing nothing: a gap without overlap when material lies between them, measured; air
        // between (no thickness anywhere) is no wall at all.
        return Ok(if least > tol { Drafted::Unproven(least) } else { Drafted::NoWall });
    }
    // The wall's thickness at every corner of what the two share (an arc's points too): linear
    // across the bisector, so its least and greatest are there.
    let mut corners = Vec::new();
    for r in &outline {
        for p in r.outer.polyline(tol).iter() {
            corners.push(ms::from_frame(&frame, [p.x, p.y]).map_err(ops_err(&what))?);
        }
    }
    let at_corners = thick(&corners)?;
    let thinnest = at_corners.iter().copied().fold(f64::INFINITY, f64::min);
    let thickest = at_corners.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !(thinnest.is_finite() && thickest.is_finite()) || thickest <= tol {
        return Ok(Drafted::NoWall);
    }
    // The two faces cross inside what they share: no wall there. Meeting at a sharp edge of the
    // wall (a knife edge) is a wall down to nothing. Judged where both have material (holes
    // left out): where one face's outline ends inside an opening of the other (under a boss's
    // foot), the planes may cross there, in the opening the sheet fills over, with a wall all
    // round it; that is still the wall, down to nothing where they meet.
    if thinnest < -tol {
        let both = boolean(std::slice::from_ref(&ra), std::slice::from_ref(&rb), BoolOp::Intersect)?;
        let mut held = Vec::new();
        for r in &both {
            for l in r.loops() {
                for p in l.polyline(tol).iter() {
                    held.push(ms::from_frame(&frame, [p.x, p.y]).map_err(ops_err(&what))?);
                }
            }
        }
        let least_held = thick(&held)?.into_iter().fold(f64::INFINITY, f64::min);
        if both.is_empty() || !(least_held >= -tol) {
            return Ok(Drafted::NoWall);
        }
    }
    let thinnest = thinnest.max(0.0);
    if thinnest < opts.min_thickness - tol {
        return Ok(Drafted::Missed(thinnest));
    }
    let too_thick = thickest > opts.max_thickness + tol;
    let steep = past_largest_draft(d.draft_degrees);
    if too_thick || steep {
        // One wall only when nothing stands between the two faces: two plates apart, one tilted,
        // have their own faces in between, and air. Probed where both faces have material (their
        // openings left out), so a blind pocket in one of them, whose floor lies between, does
        // not hide the wall round it; where they share no material at all, in their outlines.
        let material = boolean(std::slice::from_ref(&ra), std::slice::from_ref(&rb), BoolOp::Intersect)?;
        let largest = |rs: &[Region2]| rs.iter().max_by(|x, y| x.area().total_cmp(&y.area())).cloned();
        let biggest = largest(&material).filter(|r| r.area() > tol * tol).or_else(|| largest(&outline));
        let probe = match &biggest {
            Some(r) => between(r.interior_point(), &[])?,
            None => Ok(None),
        };
        // Too thick: said so whatever the probe found, but only a wall with nothing between its
        // faces is one a larger limit could take.
        if too_thick {
            return Ok(match probe {
                Ok(None) => Drafted::Missed(thickest),
                _ => Drafted::Unproven(thickest),
            });
        }
        // Steep: when a face could not be tested, whether the two bound one wall is not known:
        // the candidate is unchecked (the scan records it against both faces), not too steep.
        match probe {
            Ok(Some(_)) => return Ok(Drafted::NoWall),
            Ok(None) => {}
            Err(f) => {
                return Err(DocError::Invalid(format!(
                    "midsurface: {what}: face {f} could not be tested exactly for whether it stands between them"
                )));
            }
        }
        return Ok(Drafted::Steep { draft: d.draft_degrees, gap: thinnest });
    }
    let (holes_a, holes_b) = (openings(&ra), openings(&rb));
    let mouths = if holes_a.is_empty() || holes_b.is_empty() { Vec::new() } else { boolean(&holes_a, &holes_b, BoolOp::Intersect)? };
    // Inside the wall, `margin` from both faces: the kernel's wedge between them, each face moved
    // in by twice the tolerance, which keeps the faces' own edges (on them within rounding) out
    // and nothing else: a void a little way in from a face still has its edges inside. The
    // tolerance's own scale, not the wall's, so its thin end is not blind either.
    let margin = tol * 2.0;
    let (ia, ib) = (inset(&pa, margin).map_err(ops_err(&what))?, inset(&pb, margin).map_err(ops_err(&what))?);
    // Where the inset faces meet or cross (the room between them, which the kernel measures at
    // the sheet's corners along the bisector's normal, is gone: each inset takes the margin
    // along its own face's normal, a little more than that across the wall), an edge inside the
    // wall cannot be told from the faces' own, and is not looked for. Said, so the pair is not
    // taken as checked there.
    let room = drafted_thickness(&ia, &ib, &corners).map_err(ops_err(&what))?.into_iter().fold(f64::INFINITY, f64::min);
    if room <= 0.0 {
        notes.push(format!(
            "unchecked: the wall is {thinnest:.4} mm thick at its thinnest, where the wedge kept clear of its faces' own edges ({:.4} mm in from each) leaves no room; an edge inside it there cannot be told from its faces' own, and that part is not checked for anything between them",
            margin
        ));
    }
    let inner = [Wall::Drafted { first: ia, second: ib }];
    // A plane, a cylinder, or a cone that borders both faces spans the wall: an opening through it
    // (a straight or a tapered bore, a slot) or one of its ends, never material inside it, and
    // never narrower between the faces than at one of them. Its edges are passed over: a bore square to one face is not square to
    // the bisector, so seen along the bisector's normal its two mouths stand apart by the wall's
    // thickness times sin(draft / 2), and its own edges (a seam along it) would read as an edge
    // inside the wall. Any other face that borders both (a sphere, a torus: an opening that may
    // narrow between the faces) keeps its edges in the test.
    let borders = |f: usize| -> Vec<usize> { face_edges(q, f).into_iter().flat_map(|e| q.edge_faces(e)).filter(|g| *g != f).collect() };
    let near_b = borders(faces[1]);
    let straight_through =
        |g: usize| matches!(face_surface(body, g), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }));
    let spanning: Vec<usize> = borders(faces[0]).into_iter().filter(|g| near_b.contains(g) && !faces.contains(g) && straight_through(*g)).collect();
    // The edges of the spanning faces (a bore's seam, its mouths' rims, an end face's edges), by
    // the body's topology, not by nearness: an edge of a void beside an end face is still looked
    // at. Read once for the candidate.
    let spanning_edges: std::collections::BTreeSet<usize> = spanning.iter().flat_map(|g| face_edges(q, *g)).collect();
    let on_spanning = |e: usize| spanning_edges.contains(&e);
    // Nothing to take from the closing faces where all is straight and no opening goes through.
    let plain = mouths.is_empty() && straight_edged(q, faces[0]) && straight_edged(q, faces[1]);
    let mut rounds = (!plain).then(|| closing_walls(look, &spanning, &spanning_edges, [rims_a, rims_b], slack * 2.0));
    // As for a flat wall: an opening through both faces is a hole only where nothing lies between
    // them along the bisector's normal, and no edge of the body stands inside its mouth.
    let mut through = Vec::new();
    // As for a flat wall: air (a bore) or solid (a pin) at the mouth's middle on the bisector,
    // every mouth's middle classified in one call.
    let middles: Vec<Vec2> = mouths.iter().map(Region2::interior_point).collect();
    let airs = Airs::of(body, middles.iter().map(|p| ms::from_frame(&frame, [p.x, p.y]).ok()).collect());
    // The mouths in each opening of each face. A mouth alone in its opening on both sides is cut
    // out as its walls' exact section, and both openings are closed below: the section stands
    // for them.
    let held = |holes: &[Region2]| -> Vec<Vec<usize>> {
        holes.iter().map(|h| middles.iter().enumerate().filter(|(_, p)| h.contains(**p)).map(|(i, _)| i).collect()).collect()
    };
    let (held_a, held_b) = if rounds.is_some() { (held(&holes_a), held(&holes_b)) } else { (Vec::new(), Vec::new()) };
    let mut sections: Vec<Region2> = Vec::new();
    let mut exact_mouths = vec![false; mouths.len()];
    // A steep bore's two mouths may share nothing, or not its section's middle: it is found from
    // the faces it borders, as for a flat wall, once the mouths are read.
    let (bores, unplaced) = slanted_bores(look, faces, a, b, (&d.bisector, &frame));
    let steep: Vec<Bore> =
        bores.into_iter().filter(|x| !mouths.iter().any(|r| r.contains(x.centre)) && outline.iter().any(|o| o.contains(x.centre))).collect();
    for g in unplaced {
        notes.push(format!(
            "unchecked: the bore of face {g} through faces {} and {} could not be placed exactly in their halfway plane; its openings are filled over",
            faces[0], faces[1]
        ));
    }
    for (i, r) in mouths.into_iter().enumerate() {
        match between(r.interior_point(), &[])? {
            Ok(None) => match airs.at(i) {
                Some(false) => {}
                None => notes.push(format!(
                    "unchecked: whether an opening in faces {} and {} goes through air or solid could not be told; it is filled over",
                    faces[0], faces[1]
                )),
                Some(true) => {
                    let alone = held_a.iter().chain(&held_b).all(|h| h.len() == 1 || !h.contains(&i));
                    let exact = match &rounds {
                        Some(x) if alone && r.holes.is_empty() => x.exact(&frame, &r.outer, &what)?,
                        _ => None,
                    };
                    let section = exact.map(|l| Region2 { outer: l.ccw(), holes: Vec::new() });
                    match edge_inside(samples, &plane, &inner, std::slice::from_ref(section.as_ref().unwrap_or(&r)), margin, &on_spanning) {
                        None => {
                            if let Some(x) = section {
                                if let Some(done) = exact_mouths.get_mut(i) {
                                    *done = true;
                                }
                                sections.push(x.clone());
                                through.push(x);
                            } else {
                                through.push(r);
                            }
                        }
                        Some(at) => notes.push(format!(
                            "stepped: an opening through faces {} and {} narrows between them (an edge of the body at ({:.3}, {:.3}, {:.3})); it is filled over, not cut out",
                            faces[0], faces[1], at[0], at[1], at[2]
                        )),
                    }
                }
            },
            Ok(Some(_)) => {}
            Err(f) => notes.push(format!("unchecked: face {f} could not be tested exactly for whether an opening goes through; it is filled over")),
        }
    }
    // The steep bores: nothing but the bore itself between the faces at its section's middle, and
    // no edge of the body but its own inside the section, is a hole, cut out as its section.
    let mut bored: Vec<Vec2> = Vec::new();
    let mut bore_faces: Vec<usize> = Vec::new();
    let mut bore_edges: HashSet<usize> = HashSet::new();
    for x in steep {
        if sections.iter().any(|s| s.contains(x.centre)) {
            continue;
        }
        let own: HashSet<usize> = x.faces.iter().flat_map(|g| face_edges(q, *g)).collect();
        match between(x.centre, &x.faces)? {
            Ok(None) => match edge_inside(samples, &plane, &inner, std::slice::from_ref(&x.section), margin, &|e| on_spanning(e) || own.contains(&e)) {
                None => {
                    bored.extend(x.mouths);
                    bore_faces.extend(&x.faces);
                    bore_edges.extend(own);
                    sections.push(x.section.clone());
                    through.push(x.section);
                }
                Some(at) => notes.push(format!(
                    "stepped: an opening through faces {} and {} narrows between them (an edge of the body at ({:.3}, {:.3}, {:.3})); it is filled over, not cut out",
                    faces[0], faces[1], at[0], at[1], at[2]
                )),
            },
            // Something else lies between the faces in the bore: its openings are filled over.
            Ok(Some(_)) => {}
            Err(f) => {
                notes.push(format!("unchecked: face {f} could not be tested exactly for whether a slanted bore goes through; it is filled over"))
            }
        }
    }
    // The sheet with its outline still a polygon, and as it is: its round sides on the curves the
    // bisector cuts the faces closing the wall in. An outline of straight sides alone stays the
    // part both faces share: its sheet's sides are moved onto the faces closing it as the joints
    // are made.
    let polygons = if through.is_empty() { outline } else { boolean(&outline, &through, BoolOp::Cut)? };
    let polygon_area: f64 = polygons.iter().map(Region2::area).sum();
    if polygon_area <= tol * tol {
        return Ok(Drafted::Unproven(thinnest));
    }
    let shared = match &rounds {
        Some(x) => {
            let mut exact = Vec::new();
            for r in &polygons {
                let round = x.exact(&frame, &r.outer, &what)?.filter(|l| l.segs.iter().any(|s| !matches!(s, Seg2::Line { .. })));
                let outer = round.unwrap_or_else(|| r.outer.clone());
                exact.push(Region2 { outer, holes: r.holes.clone() });
            }
            exact
        }
        None => polygons.clone(),
    };
    let overlap_area: f64 = shared.iter().map(Region2::area).sum();
    // Linear across the sheet: its mean is its value at the sheet's centroid (its pieces'
    // centroids weighed by their areas), and the kernel's gradient gives it everywhere else.
    let mut weighed = Vec2::new(0.0, 0.0);
    for r in &shared {
        weighed += r.centroid() * r.area();
    }
    let centroid = weighed * (1.0 / overlap_area);
    let thickness = thickness_at(centroid)?.clamp(thinnest, thickest);
    let thickness_origin = ms::from_frame(&frame, [centroid.x, centroid.y]).map_err(ops_err(&what))?;
    let thickness_gradient = drafted_thickness_gradient(&pa, &pb).map_err(ops_err(&what))?;
    // What both faces have material over (their openings left out, those an exact section stands
    // for as that section): its area for the coverage and what is filled over, its largest piece
    // for the probe below.
    let material = if sections.is_empty() {
        boolean(std::slice::from_ref(&ra), std::slice::from_ref(&rb), BoolOp::Intersect)?
    } else {
        let explained = |h: &Loop2, held: &[usize]| {
            held.iter().any(|i| exact_mouths.get(*i).copied().unwrap_or(false))
                || (!bored.is_empty() && {
                    let opening = Region2 { outer: h.ccw(), holes: Vec::new() };
                    bored.iter().any(|p| opening.contains(*p))
                })
        };
        let closed = |reg: &Region2, held: &[Vec<usize>]| Region2 {
            outer: reg.outer.clone(),
            holes: reg.holes.iter().zip(held).filter(|(h, held)| !explained(h, held)).map(|(h, _)| h.clone()).collect(),
        };
        let both = boolean(&[closed(&ra, &held_a)], &[closed(&rb, &held_b)], BoolOp::Intersect)?;
        if both.is_empty() { both } else { boolean(&both, &sections, BoolOp::Cut)? }
    };
    let exact: f64 = material.iter().map(Region2::area).sum();
    let filled_over = if polygon_area - exact > tol * tol { polygon_area - exact } else { 0.0 };
    let smaller = ra.area().min(rb.area()).max(f64::MIN_POSITIVE);
    let coverage = (exact / smaller).clamp(0.0, 1.0);
    let aspect = overlap_area.sqrt() / thickest;
    if aspect < opts.min_aspect * (1.0 - RATIO_TOL) {
        notes.push(format!(
            "chunky: spans about {:.1} times its thickest ({:.3} mm), below {:.1}; a shell may not represent it",
            aspect, thickest, opts.min_aspect
        ));
    }
    if coverage < MIN_COVERAGE - RATIO_TOL {
        notes.push(format!("partial: the faces overlap on only {:.0}% of the smaller one", coverage * 100.0));
    }
    // Probed where both faces have material (their openings left out), as the steep check is:
    // over a blind pocket's filled footprint the ray would meet the pocket's floor, and between a
    // tapered window's section and its wider opening the window's own side. Where they share no
    // material, in the sheet.
    let largest = |rs: &[Region2]| rs.iter().max_by(|x, y| x.area().total_cmp(&y.area())).cloned();
    let open = if sections.is_empty() { Vec::new() } else { boolean(std::slice::from_ref(&ra), std::slice::from_ref(&rb), BoolOp::Intersect)? };
    let biggest = [&open, &material].into_iter().find_map(|rs| largest(rs).filter(|r| r.area() > tol * tol)).or_else(|| largest(&polygons));
    let mut blocked = false;
    if let Some(r) = &biggest {
        match between(r.interior_point(), &bore_faces)? {
            Ok(Some((s, f))) => {
                blocked = true;
                notes.push(format!(
                    "blocked: face {f} lies {s:.3} mm from the plane halfway between faces {} and {}, inside the wall",
                    faces[0], faces[1]
                ));
            }
            Ok(None) => {}
            Err(f) => notes.push(format!("unchecked: face {f} could not be tested for blocking exactly")),
        }
    }
    if !blocked && let Some(at) = edge_inside(samples, &plane, &inner, &polygons, margin, &|e| on_spanning(e) || bore_edges.contains(&e)) {
        notes.push(format!(
            "blocked: an edge of the body runs between faces {} and {} at ({:.3}, {:.3}, {:.3}), inside the wall the sheet would span",
            faces[0], faces[1], at[0], at[1], at[2]
        ));
    }
    let confidence = if notes.is_empty() { Confidence::High } else { Confidence::Review };
    let point_b = face_region(body, q, &b.plane, b.out, faces[1], tol)
        .and_then(|r| ms::from_frame(&frame_of(&b.plane), [r.interior_point().x, r.interior_point().y]).ok());
    let point_a = inside_point(body, q, faces[0], Some(a), None, tol)?;
    // A face with no point the kernel can name inside it leaves the candidate unchecked (the
    // scan records it against both faces), not passed over.
    let (Some(point_a), Some(point_b)) = (point_a, point_b) else {
        return Err(DocError::Invalid(format!("midsurface: {what}: no point inside one of the faces could be read")));
    };
    let filled = if filled_over > 0.0 && !material.is_empty() { boolean(&polygons, &material, BoolOp::Cut)? } else { Vec::new() };
    if let Some(x) = &mut rounds {
        x.polygons = polygons;
    }
    Ok(Drafted::Pair(Box::new(Pair {
        faces,
        points: [point_a, point_b],
        thickness,
        thinnest,
        thickest,
        draft: d.draft_degrees,
        thickness_origin,
        thickness_gradient,
        overlap_area,
        coverage,
        aspect,
        confidence,
        notes,
        filled_over,
        // Where the sheet is filled over (what both faces lack): a round wall joined to this one
        // takes back its foot, as for a flat wall.
        filled,
        // A drafted wall's notes are not tied to a round wall's joint (circle joints are a flat
        // wall's), and it carries no slanted bores.
        marks: Vec::new(),
        explained: Vec::new(),
        bore_points: Vec::new(),
        mid: d.bisector,
        frame: plane,
        out: a.out,
        shared,
        wall: Wall::Drafted { first: pa, second: pb },
        round: None,
        free: None,
        // Read as polygons through the faces' edge points: a curved edge no exact curve is known
        // for is chords here.
        chords: !(straight_edged(q, faces[0]) && straight_edged(q, faces[1])),
        bridged: Vec::new(),
        rounds,
    })))
}

/// What the round edges and the holes of the sheet between two drafted faces are taken from
/// ([`ClosingFaces`], its polygons not made yet): the faces `spanning` it, the straight ones among their
/// edges that two of them share, and the sides `rims` of the two faces' polygons.
fn closing_walls(
    look: &Look,
    spanning: &[usize],
    spanning_edges: &std::collections::BTreeSet<usize>,
    rims: [Vec<RimOn>; 2],
    slack: f64,
) -> ClosingFaces {
    let Look { body, q, tol, .. } = *look;
    let mut closing = spanning.to_vec();
    closing.sort_unstable();
    closing.dedup();
    let wall_of = |g: &usize| closing.binary_search(g).ok();
    // The closing walls across edge `e` of the two faces, or the two it joins.
    let across = |e: usize| q.edge_faces(e).iter().filter_map(wall_of).collect::<Vec<_>>();
    let sides: Vec<(RimOn, bool)> = {
        let mut lines: HashMap<usize, bool> = HashMap::new();
        rims.into_iter().flatten().map(|s| (s, *lines.entry(s.0).or_insert_with(|| straight_edge(body, q, s.0)))).collect()
    };
    // A cylinder or a cone the faces run along (a wall's end rounded over, whose edges are
    // straight) shows no round edge: the bisector cuts it along its axis.
    let mut along = vec![false; closing.len()];
    let mut walls_on: HashMap<usize, Option<usize>> = HashMap::new();
    let (mut on_walls, mut curved) = (Vec::new(), Vec::new());
    for ((e, from, to), line) in sides {
        let wall = *walls_on.entry(e).or_insert_with(|| across(e).first().copied());
        if let Some(wall) = wall {
            on_walls.push(ms::RimPiece { from, to, wall });
            if line && let Some(a) = along.get_mut(wall) {
                *a = true;
            }
        }
        if !line {
            curved.push(ms::RimPiece { from, to, wall: 0 });
        }
    }
    let walls = closing
        .iter()
        .zip(&along)
        .map(|(g, along)| match face_surface(body, *g) {
            Some(FaceSurface::Cylinder { origin, axis, radius }) if !along => {
                ms::ClosingWall::Round { axis_point: array(origin), axis: array(*axis), radius }
            }
            Some(FaceSurface::Cone { apex, axis, half_angle }) if !along => {
                ms::ClosingWall::Cone { apex: array(apex), axis: array(*axis), half_angle }
            }
            _ => ms::ClosingWall::Flat,
        })
        .collect();
    let edges = spanning_edges
        .iter()
        .filter(|e| straight_edge(body, q, **e))
        .filter_map(|e| {
            let both = across(*e);
            let [i, j] = both.as_slice() else { return None };
            // A bore's seam joins its face to itself.
            if i == j {
                return None;
            }
            // Its points, not its curve at the ends of its interval: a traced edge has no curve to ask.
            let points = q.edge_points(*e, tol)?;
            Some(ms::SharedEdge { walls: [*i, *j], ends: [array(points.first()?.1), array(points.last()?.1)] })
        })
        .collect();
    ClosingFaces { walls, edges, rims: on_walls, curved, slack, polygons: Vec::new() }
}

/// A mid-sheet: the part of the plane halfway between a pair of faces that the pair shares, as a
/// polygon, with its edges at the joints with other walls' sheets moved onto the line the two
/// halfway planes meet in.
#[derive(Clone, Debug)]
pub struct Sheet {
    /// The sheet already built as a body: a round wall's own face, offset to halfway. Flat sheets
    /// are built from their outline when the surface body is made.
    pub body: Option<Body>,
    /// The pair of faces it lies between.
    pub faces: [usize; 2],
    /// The wall's thickness (mm), for the shell's property.
    pub thickness: f64,
    /// The polygon's corners, in order (a curved outline's segments' start points).
    pub corners: Vec<[f64; 3]>,
    /// The outline as the shared region has it, in `frame`'s coordinates.
    pub outline: Loop2,
    /// Whether the outline has curved edges. A joint moves such a sheet's straight edges, where the
    /// edges either side are straight too, or parts of them ([`Standing`]), and leaves the curved ones
    /// as `outline` has them: a side of `outline` for each of `corners`.
    pub curved: bool,
    /// Whether the outline's curved edges are a drafted wall's, put in after the joints: they
    /// were made on its polygon, so `curved` leaves nothing of them out.
    pub rounded: bool,
    /// Which face closing a drafted wall each side of the polygon `corners` comes from
    /// ([`ClosingFaces::sides_of`]), for the exact curves put in after the joints ([`exact_rounds`]).
    /// Kept in step where a side is moved in parts ([`Standing`]); `None` where it is not known.
    sides: Option<Vec<Option<usize>>>,
    /// Whether the joints left nothing of the sheet (a wall no taller than the plate it stands
    /// in): it is not built, and the walls it joins hold its material.
    pub collapsed: bool,
    /// Whether a side of the sheet was moved in parts onto the walls it stands on ([`Standing`]), or
    /// it runs on past one, level with its underside, and they end on one line in several pieces: where they end on its line in several pieces, they are sewn to each other first
    /// ([`joined_first`]).
    pub stood: bool,
    /// The sheet's corners where no side of any sheet is moved in parts, as releases up to 0.75.0
    /// made it (none where nothing was left of it): they number the sewn sheets ([`bodies_and_patches`]).
    /// With them the outline of a sheet with curved edges, as `outline` has it. `None` where no sheet
    /// was moved so.
    pub earlier: Option<(Vec<[f64; 3]>, Loop2)>,
    /// What the build asked of its holes: the ones its joints close ([`slot_holes`]) are kept or
    /// filled as the ones it came with were.
    asked: Asked,
    /// The sheet's unit normal: toward the first face of its pair.
    pub normal: [f64; 3],
    /// The sheet's plane frame: the halfway plane, in the coordinates `holes` are read in.
    pub frame: Plane,
    /// The holes through the sheet (an opening through both faces of the pair), in `frame`'s
    /// coordinates: round ones stay round.
    pub holes: Vec<Loop2>,
    /// What the analyst should know: what was left out.
    pub notes: Vec<String>,
    /// Flat partner face-pairs whose sheets actually met this sheet along a sharp joint line
    /// (with the joint line's endpoints): populated by [`make_sheets`] when any built pair carries
    /// a reconstructed root fillet.
    bridged_joints: Vec<([usize; 2], [[f64; 3]; 2])>,
}

impl Sheet {
    /// Whether it is a flat sheet the joints left standing.
    fn stands(&self) -> bool {
        self.body.is_none() && !self.collapsed
    }

    /// Whether side `k` of a flat sheet is straight.
    fn straight(&self, k: usize) -> bool {
        !self.curved || matches!(self.outline.segs.get(k), Some(Seg2::Line { .. }))
    }

    /// A flat sheet's curved sides, as the kernel reads them. No joint moves one.
    fn curves(&self) -> Vec<CurvedSide> {
        if !self.curved {
            return Vec::new();
        }
        let frame = frame_of(&self.frame);
        let sides = self.outline.segs.iter().enumerate();
        sides.filter(|(_, s)| !matches!(s, Seg2::Line { .. })).map(|(side, s)| CurvedSide { side, curve: *s, frame }).collect()
    }
}

/// A flat sheet's outline as the kernel reads it: three corners at least.
struct Outline {
    corners: Vec<[f64; 3]>,
    curves: Vec<CurvedSide>,
    /// The sheet's side each side here is, or is part of.
    side_of: Vec<usize>,
}

/// The outline of `sheet` as it is now. One of fewer than three corners (a disc, a half disc: no
/// joint has moved it) has its curved edges halved until there are three.
fn outline_of(sheet: &Sheet) -> std::result::Result<Outline, MidRefused> {
    let n = sheet.corners.len();
    if n >= 3 || !sheet.curved {
        return Ok(Outline { corners: sheet.corners.clone(), curves: sheet.curves(), side_of: (0..n).collect() });
    }
    let mut parts: Vec<(Seg2, usize)> = sheet.outline.segs.iter().copied().zip(0..).collect();
    // One curved edge in two gives three edges of two, and four of one.
    for _ in 0..2 {
        if parts.len() < 3 {
            let halved = |(s, k): (Seg2, usize)| match s {
                Seg2::Line { .. } => vec![(s, k)],
                _ => {
                    let (a, b) = s.split_half();
                    vec![(a, k), (b, k)]
                }
            };
            parts = parts.into_iter().flat_map(halved).collect();
        }
    }
    let frame = frame_of(&sheet.frame);
    let mut out = Outline { corners: Vec::new(), curves: Vec::new(), side_of: Vec::new() };
    for (side, (curve, k)) in parts.into_iter().enumerate() {
        let a = curve.start();
        out.corners.push(ms::from_frame(&frame, [a.x, a.y])?);
        out.side_of.push(k);
        if !matches!(curve, Seg2::Line { .. }) {
            out.curves.push(CurvedSide { side, curve, frame });
        }
    }
    Ok(out)
}

/// The straight sides of a flat sheet that lie on `line`, within the kernel's zone tolerance.
fn straight_sides_on(sheet: &Sheet, line: &Line) -> std::result::Result<Vec<usize>, MidRefused> {
    if !sheet.curved {
        return ms::sides_on_line(&sheet.corners, line);
    }
    let read = outline_of(sheet)?;
    let on = ms::sides_on_line(&read.corners, line)?;
    Ok(on.into_iter().filter_map(|side| read.side_of.get(side).copied()).filter(|k| sheet.straight(*k)).collect())
}

/// Whether both sides of a wall's foot, or of a frame's opening, left a slit in `sheet`'s outline.
fn has_slit(sheet: &Sheet) -> bool {
    matches!(ms::whole_outline_beside(&sheet.corners, &sheet.curves()), Ok(Some(_)))
}

/// The outline of a sheet with curved edges after its joints ([`joined_loops`]).
fn joined_outline(sheet: &Sheet) -> Result<Option<Loop2>> {
    Ok(joined_loops(sheet)?.map(|(outline, _)| outline))
}

/// The outline of a sheet with curved edges after its joints, and the holes its slits led in to
/// ([`ms::whole_outline_beside`]: a slot under a wall): its curved edges as they were, its straight
/// ones between the corners the joints left, without slits. `None` when no joint moved it.
fn joined_loops(sheet: &Sheet) -> Result<Option<(Loop2, Vec<Loop2>)>> {
    let frame = frame_of(&sheet.frame);
    let segs = &sheet.outline.segs;
    let mut moved = segs.len() != sheet.corners.len();
    for (s, corner) in segs.iter().zip(&sheet.corners) {
        let a = s.start();
        // The corners were read from the outline by this same reading: one not moved is the same.
        moved |= ms::from_frame(&frame, [a.x, a.y]).map_err(ops_err("a sheet's corner"))? != *corner;
    }
    if !moved {
        return Ok(None);
    }
    let curves = sheet.curves();
    let whole = ms::whole_outline_beside(&sheet.corners, &curves).map_err(ops_err("a slit in a sheet's outline"))?;
    let (outline, holes) = match whole {
        Some(whole) => (whole.outline, whole.holes),
        None => {
            let curve = |k: usize| curves.iter().any(|c| c.side == k).then_some(k);
            (sheet.corners.iter().enumerate().map(|(k, c)| (*c, curve(k))).collect(), Vec::new())
        }
    };
    let holes = holes.into_iter().map(|ring| loop_beside(&frame, segs, ring)).collect::<Result<_>>()?;
    Ok(Some((loop_beside(&frame, segs, outline)?, holes)))
}

/// The loop through `corners`, each with the edge of `segs` that leaves it if that one is curved.
fn loop_beside(frame: &Frame, segs: &[Seg2], corners: Vec<ms::OutlineCorner>) -> Result<Loop2> {
    // Each corner left, with the curved edge that leaves it.
    let mut left: Vec<(Vec2, Option<Seg2>)> = Vec::with_capacity(corners.len());
    for (corner, curve) in corners {
        let curve = curve.and_then(|k| segs.get(k).copied());
        let at = match &curve {
            Some(c) => c.start(),
            None => {
                let [u, v] = ms::in_frame(frame, corner).map_err(ops_err("a sheet's corner"))?;
                Vec2::new(u, v)
            }
        };
        left.push((at, curve));
    }
    // Corners the joints brought together are one corner: a straight edge of no length is none.
    let next: Vec<Vec2> = left.iter().cycle().skip(1).take(left.len()).map(|(p, _)| *p).collect();
    let mut keep = left.iter().zip(&next).map(|((p, curve), to)| curve.is_some() || p.dist(*to) > 1e-7).collect::<Vec<_>>().into_iter();
    left.retain(|_| keep.next().unwrap_or(true));
    let ends = left.iter().cycle().skip(1).map(|(p, _)| *p);
    Ok(Loop2 { segs: left.iter().zip(ends).map(|((a, curve), b)| curve.unwrap_or(Seg2::Line { a: *a, b })).collect() })
}

/// Whether two points agree within `tol` in every coordinate (a comparison, no geometry).
fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
}

/// The circle joints of flat pair `i` among `pairs`, read in its frame: each the round pair (an
/// index into the pairs read) and the circle (its centre, the halfway radius, the round wall's
/// inner and outer radii).
fn joint_circles(pairs: &[Pair], joints: &[Joint], i: usize) -> Result<Vec<(usize, JointCircle)>> {
    let Some(p) = pairs.get(i) else { return Ok(Vec::new()) };
    let frame = frame_of(&p.frame);
    let mut out = Vec::new();
    for j in joints.iter().filter(|j| j.pairs[0] == i) {
        let (JointKind::Circle { centre, radius }, Some(Wall::Round { inner, outer, .. })) = (&j.kind, pairs.get(j.pairs[1]).map(|r| r.wall)) else {
            continue;
        };
        // The halfway plane has the frame's axes: a point on it reads the same in both.
        let [u, v] = ms::in_frame(&frame, *centre).map_err(ops_err("a joint's centre"))?;
        out.push((j.pairs[1], JointCircle { centre: Vec2::new(u, v), radius: *radius, inner, outer }));
    }
    Ok(out)
}

/// A flat pair's sheet with its circle joints made: what it covers, what of it is still filled
/// over openings, the round pairs it was joined to, and those it was not joined to because the
/// flat wall does not reach all the way round them.
struct Joined {
    shared: Vec<Region2>,
    filled_over: f64,
    rounds: Vec<usize>,
    partial: Vec<usize>,
}

/// Flat pair `p`'s sheet ended on each of `circles` (each with its round pair), on the side the
/// flat wall lies: solidcore's construction (`mid_joint::join_on_circles`: a plate reaches in to
/// the circle from outside, a bore's floor out to it from inside, and only a flat wall that
/// reaches all the way round the round wall is joined to it). This names the round pairs back
/// from the circles' places.
fn joined(p: &Pair, circles: &[(usize, JointCircle)], tol: f64) -> Result<Joined> {
    let only: Vec<JointCircle> = circles.iter().map(|(_, c)| *c).collect();
    let made = join_on_circles(p.to_join(), &p.filled, p.filled_over, &only, tol)
        .map_err(|e| ops_error(format_args!("the joints of the sheet of faces {:?}", p.faces), e))?;
    let rounds_of = |at: &[usize]| at.iter().filter_map(|k| circles.get(*k).map(|(r, _)| *r)).collect();
    Ok(Joined { rounds: rounds_of(&made.joined), partial: rounds_of(&made.partial), shared: made.shared, filled_over: made.filled_over })
}

/// Whether loop `lp` runs whole round `c`: arcs about it alone (their stored centres agreeing
/// with `c` within `slack` in each coordinate), of stored radii from `inner` to `outer`, turning
/// once in all (a comparison of the loop's own numbers, no distance or other geometry).
fn round_about(lp: &Loop2, c: Vec2, inner: f64, outer: f64, slack: f64) -> bool {
    let mut turn = 0.0;
    for s in &lp.segs {
        match s {
            Seg2::Arc { center, radius, sweep, .. }
                if (center.x - c.x).abs() <= slack && (center.y - c.y).abs() <= slack && *radius >= inner - slack && *radius <= outer + slack =>
            {
                turn += sweep.abs();
            }
            _ => return false,
        }
    }
    !lp.segs.is_empty() && (turn - std::f64::consts::TAU).abs() <= 1e-6
}

/// What a caller may ask of the sheets beyond the pairs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Build {
    /// Carry holes through both faces into the sheets (off: every sheet is filled).
    pub carry_holes: bool,
    /// Holes no larger across than this (mm) are filled over; 0 keeps all.
    pub suppress_holes_below: f64,
}

impl Default for Build {
    fn default() -> Build {
        Build { carry_holes: true, suppress_holes_below: 0.0 }
    }
}

impl Build {
    /// Whether every hole is kept, whatever its size.
    fn keeps_all(&self) -> bool {
        self.carry_holes && self.suppress_holes_below <= 0.0
    }

    /// Whether the hole `h` of a flat sheet is kept, not filled over. With no size asked for, every
    /// hole is kept without measuring it.
    fn keeps(&self, h: &Loop2, tol: f64) -> bool {
        self.keeps_all() || (self.carry_holes && hole_size(h, tol) > self.suppress_holes_below)
    }
}

/// What was asked of a sheet's holes, and how many were filled over for it.
#[derive(Clone, Copy, Debug, Default)]
struct Asked {
    build: Build,
    /// The tolerance holes are measured to ([`hole_size`]).
    tol: f64,
    filled: usize,
}

impl Asked {
    /// Those of `holes` that are kept, and how many are not.
    fn kept(&self, mut holes: Vec<Loop2>) -> (Vec<Loop2>, usize) {
        let all = holes.len();
        holes.retain(|h| self.build.keeps(h, self.tol));
        let filled = all - holes.len();
        (holes, filled)
    }
}

/// The note on a sheet with `n` holes filled over.
fn filled_note(n: usize) -> String {
    format!("{n} holes were filled over, as asked")
}

/// Says that `n` more holes of `sheet` were filled over, in the one note that counts them.
fn say_filled(sheet: &mut Sheet, n: usize) {
    if n == 0 {
        return;
    }
    let said = filled_note(sheet.asked.filled);
    sheet.asked.filled += n;
    let now = filled_note(sheet.asked.filled);
    match sheet.notes.iter_mut().find(|note| **note == said) {
        Some(note) => *note = now,
        None => sheet.notes.push(now),
    }
}

/// [`sheets_with`] with the default [`Build`]: holes carried, none suppressed.
pub fn sheets(body: &Body, pairs: &[Pair]) -> Result<Vec<Sheet>> {
    sheets_with(body, pairs, &Build::default())
}

/// A round sheet's ends `ends` in the groups one extension each carries: a distance and the
/// points on the edges it moves. The edges of one end (and of both ends, when as far) go
/// together, but only when their distances agree within `tol`, the joint tolerance, so each end
/// reaches its own plane to within it (ends 2 and 2.001 mm short of theirs are carried apart).
fn carried_together(mut ends: Vec<RoundEnd>, tol: f64) -> Vec<(f64, Vec<[f64; 3]>)> {
    let mut groups = Vec::new();
    while let Some(first) = ends.first().copied() {
        let (now, rest): (Vec<RoundEnd>, Vec<RoundEnd>) = ends.into_iter().partition(|x| (x.distance - first.distance).abs() <= tol);
        ends = rest;
        groups.push((first.distance, now.iter().map(|x| x.at).collect()));
    }
    groups
}

/// Round pair `round`'s sheet `made` with its ends (among `ends`) carried along its axis to the
/// halfway planes of the flat walls they meet, one extension per distance
/// ([`carried_together`]): the sheet, its notes, and the flat pairs whose joint with it was not
/// made on the round side, with why (in words, for the flat sheet's note).
///
/// The flat wall an end meets is the one whose sheet was joined to the round wall (`joined_to`:
/// (flat pair, round pair), the kernel's `join_on_circles` found a loop of that sheet running
/// round it), never merely the first pair holding the face the wall stands on: a plate stepped
/// underneath is two flat pairs sharing its top, and only the one under the wall reaches round
/// it. An end two joined flat walls both claim is carried to neither. An extension is kept only
/// when the kernel finds a rim of the extended sheet lying whole on each flat wall's halfway plane
/// ([`rim_on`]); otherwise the sheet keeps its end and the joint is reported not made, and
/// [`sheets_with`] then builds that flat sheet without the joint too.
fn carry_ends(
    mut made: Body,
    ends: &[RoundEnd],
    pairs: &[Pair],
    round: usize,
    joined_to: &[(usize, usize)],
    tol: f64,
) -> (Body, Vec<String>, Vec<(usize, String)>) {
    let mut notes = Vec::new();
    let mut missed: Vec<(usize, String)> = Vec::new();
    if !matches!(pairs.get(round).map(|p| p.wall), Some(Wall::Round { .. })) {
        return (made, notes, missed);
    }
    let candidates: Vec<RoundEnd> = ends.iter().filter(|x| x.round == round && joined_to.contains(&(x.flat, round))).copied().collect();
    let (clear, torn): (Vec<RoundEnd>, Vec<RoundEnd>) =
        candidates.iter().copied().partition(|x| !candidates.iter().any(|y| y.flat != x.flat && near(y.at, x.at, tol * 100.0)));
    let mut miss = |flat: usize, why: String| {
        if !missed.iter().any(|(f, _)| *f == flat) {
            missed.push((flat, why));
        }
    };
    for x in &torn {
        miss(
            x.flat,
            "the sheets of two flat walls run round the round wall at the same end, so which halfway plane its sheet ends on is not decided (it keeps its own end)".to_string(),
        );
    }
    for (distance, at) in carried_together(clear.clone(), tol) {
        let mut flats: Vec<usize> = Vec::new();
        for x in clear.iter().filter(|x| at.contains(&x.at)) {
            if !flats.contains(&x.flat) {
                flats.push(x.flat);
            }
        }
        let points: Vec<Vec3> = at.into_iter().map(vec3).collect();
        let opts = ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::Distance(distance), neighbours: true, angle: 0.0, face: None };
        match extend_surface(&made, &points, &opts) {
            Ok(longer) if flats.iter().all(|f| pairs.get(*f).is_some_and(|p| rim_on(&longer, &p.mid, tol))) => made = longer,
            Ok(_) => {
                notes.push(format!(
                    "a joint with a flat wall was not made: the end carried {distance:.3} mm along the axis does not lie on the flat wall's halfway plane, so it keeps its own end"
                ));
                for f in &flats {
                    miss(
                        *f,
                        format!(
                            "the round sheet's end, carried {distance:.3} mm along its axis, does not lie on this sheet's halfway plane (it keeps its own end)"
                        ),
                    );
                }
            }
            Err(e) => {
                notes.push(format!(
                    "a joint with a flat wall was not made: the end could not be carried {distance:.3} mm along the axis to the flat wall's halfway plane ({e})"
                ));
                for f in &flats {
                    miss(
                        *f,
                        format!("the round sheet's end could not be carried {distance:.3} mm along its axis to this sheet's halfway plane ({e})"),
                    );
                }
            }
        }
    }
    (made, notes, missed)
}

/// Whether an open edge of sheet `sheet` (its rim) is a circle lying whole within `tol` of
/// `plane`: the kernel's exact bound ([`Body::rim_on_plane`]), no points sampled. A rim the
/// kernel cannot read (input it refuses) does not count as on the plane: the end is not carried.
fn rim_on(sheet: &Body, plane: &OutwardPlane, tol: f64) -> bool {
    sheet.rim_on_plane(Vec3::from(plane.point), Vec3::from(plane.outward), tol).is_ok_and(|on| on)
}

/// The widest a hole is: the largest distance between two points of its outline, whatever way
/// it is turned (a slot at 45 degrees is as long as the same slot along an axis). Straight edges
/// are exact; arcs are read at a ten-thousandth of the hole's size.
fn hole_size(h: &Loop2, tol: f64) -> f64 {
    let rough = extent(&Region2 { outer: h.clone(), holes: Vec::new() }, tol).map_or(0.0, |(x, y)| (x[1] - x[0]).max(y[1] - y[0]));
    let pts = h.polyline((rough * 1e-4).max(tol));
    let pts: Vec<Vec2> = pts.iter().copied().collect();
    pts.iter().enumerate().flat_map(|(i, p)| pts.iter().skip(i + 1).map(move |q| p.dist(*q))).fold(0.0, f64::max)
}

/// Whether `build` would fill a hole of a round wall's outer face `outer_face`: one no wider than
/// its size to fill below, as [`hole_size`] fills a flat hole. A drilled hole's outline is a curve
/// no chart loop holds, so each loop of the face is measured on its exact edges (the largest
/// distance between two of their points, never more than the outline's length on the face): when
/// every loop is wider than the size, so is every hole, and none is filled. Otherwise, or when a
/// loop cannot be read, true: the build refuses rather than carry a hole it was asked to fill.
fn round_hole_filled(body: &Body, outer_face: usize, build: &Build) -> bool {
    let q = Query::of(body);
    let Some(loops) = q.face_loops(outer_face) else { return true };
    let below = build.suppress_holes_below;
    loops.iter().any(|l| {
        let TopoLoop::Edges(edges) = l else { return true };
        let mut points: Vec<Vec3> = Vec::new();
        for &(e, _) in edges {
            let e = e as usize;
            let Some([t0, t1]) = q.edge_interval(e) else { return true };
            for k in 0..=8 {
                let Some((p, _)) = q.edge_at(e, t0 + (t1 - t0) * (f64::from(k) / 8.0)) else { return true };
                points.push(p);
            }
        }
        // Wider than `below` as soon as two points are farther apart.
        !points.iter().enumerate().any(|(i, a)| points.iter().skip(i + 1).any(|b| a.dist(*b) > below))
    })
}

/// The mid-sheets of `pairs` (a choice among an [`Analysis`]'s pairs), joined: where a solid edge
/// joins faces of two different pairs and lies along one of the sheets' edges, that edge is moved
/// onto the line the two halfway planes meet in (the sheet grows at an inside corner, and is
/// trimmed where it ran past). Where a flat wall square to a round wall's axis meets it, the two
/// are joined on the circle their halfway surfaces meet in ([`JointKind::Circle`]).
pub fn sheets_with(body: &Body, pairs: &[Pair], build: &Build) -> Result<Vec<Sheet>> {
    sheets_carried(body, pairs, build, carry_ends)
}

/// The type of [`carry_ends`].
type Carry = fn(Body, &[RoundEnd], &[Pair], usize, &[(usize, usize)], f64) -> (Body, Vec<String>, Vec<(usize, String)>);

/// [`sheets_with`], the round sheets' ends carried by `carry` ([`carry_ends`]; a test gives one
/// that misses the plane, to see both sheets keep their own edges).
fn sheets_carried(body: &Body, pairs: &[Pair], build: &Build, carry: Carry) -> Result<Vec<Sheet>> {
    Ok(make_sheets(body, pairs, build, Run::Build(carry), true)?.0.into_iter().map(|(_, s)| s).collect())
}

/// The sheets of `pairs` ([`sheets_with`]) and the bodies made of them with their patches
/// ([`bodies_and_patches`]), or why none could be. Sheets cut at a step ([`split_at_steps`]) that
/// cannot be made bodies (the kernel refuses to sew them) are built uncut, and those are sewn: the
/// cut never fails a build that does without it. Where that fails too, the first answer stands.
/// Work that was stopped is not tried again. With `one_way`, the sheets sewn face one way
/// ([`surface_body_facing_one_way`]).
/// A sheet with edges left open on another's ([`left_open`]) says so in its notes.
///
/// # Errors
/// Those of [`sheets_with`].
fn sheets_and_bodies(body: &Body, pairs: &[Pair], build: &Build, sew: bool, one_way: bool) -> Result<(Vec<Sheet>, Result<(Vec<Body>, Vec<Patch>)>)> {
    let made = |cut: bool| -> Result<(Vec<Sheet>, bool, Result<(Vec<Body>, Vec<Patch>)>)> {
        let (built, joining) = make_sheets(body, pairs, build, Run::Build(carry_ends), cut)?;
        let mut sheets: Vec<Sheet> = built.into_iter().map(|(_, s)| s).collect();
        let how = if one_way { Sew::OneWay } else { Sew::InOrder };
        let bodies = bodies_and_patches(&sheets, sew.then_some(how)).map(|made| {
            for (sheet, note) in made.open {
                if let Some(sheet) = sheets.get_mut(sheet) {
                    say(sheet, note);
                }
            }
            (made.bodies, made.patches)
        });
        Ok((sheets, joining.cut, bodies))
    };
    let (sheets, cut, bodies) = made(true)?;
    if !cut || !bodies.as_ref().is_err_and(|e| !stopped(e)) {
        return Ok((sheets, bodies));
    }
    match made(false) {
        Ok((uncut, _, Ok(sewn))) => Ok((uncut, Ok(sewn))),
        Ok((_, _, Err(e))) | Err(e) if stopped(&e) => Err(e),
        _ => Ok((sheets, bodies)),
    }
}

/// How [`make_sheets`] runs.
#[derive(Clone, Copy)]
enum Run {
    /// A build: the round sheets made and their ends carried by the [`Carry`] given, and the first
    /// refusal ends it.
    Build(Carry),
    /// A survey for [`flat_joints`]: no round sheet is made (a round sheet is never moved by a
    /// flat joint), and a flat joint the kernel refuses to make is recorded with why while the
    /// others are made.
    Survey,
}

/// What the joints between flat walls did ([`join_flat`]).
#[derive(Default)]
struct FlatJoining {
    /// For each two flat pairs that meet (owner, other): whether the owner's sheet was joined to
    /// the other's, on some edge or with a side on the line their halfway planes meet in.
    meets: Vec<(usize, usize, bool)>,
    /// Each two flat pairs whose sheets were tried on an edge, once, with the line their halfway
    /// planes meet in.
    tried: Vec<(Line, usize, usize)>,
    /// In a survey: the joints the kernel refused, (pair, pair, why), the lower index first, each
    /// two pairs once, in the order the survey met them (a build fails at the first instead).
    failed: Vec<(usize, usize, String)>,
    /// The joints whose move the kernel did not make, and why ([`Side::Kept`]): (owner, other,
    /// why), each once. The note of the joint, if the owner's sheet is not joined to the other's.
    kept: Vec<(usize, usize, &'static str)>,
    /// Two flat pairs meeting on an edge whose halfway planes meet in no line, being within the
    /// angular tolerance of parallel, but are not parallel (a slight kink): (pair, pair, the angle
    /// in degrees), the lower index first, each two once.
    kinks: Vec<(usize, usize, f64)>,
    /// The flat pairs whose sheet is said not to be joined to another flat pair it meets, (owner,
    /// other, why), each once ([`unjoined`]): the build's note on the owner's sheet.
    unjoined: Vec<(usize, usize, &'static str)>,
    /// Whether a sheet was cut at a step and made one again ([`split_at_steps`]).
    cut: bool,
}

impl FlatJoining {
    /// The kernel refused the joint of pairs `a` and `b` (`why`): recorded the lower index first,
    /// unless those two pairs are recorded already (seen on another edge, either way round).
    fn refused(&mut self, a: usize, b: usize, why: String) {
        let (lo, hi) = (a.min(b), a.max(b));
        if !self.failed.iter().any(|(x, y, _)| (*x, *y) == (lo, hi)) {
            self.failed.push((lo, hi, why));
        }
    }

    /// The owner's sheet was moved off its joint with `other` by a later move, for `why`
    /// ([`MOVED_OFF`], [`CLOSED_BESIDE`]): not joined there, unless a side of it lies on their
    /// line after all (read once every move is made).
    fn lose(&mut self, owner: usize, other: usize, why: &'static str) {
        if let Some(slot) = self.meets.iter_mut().find(|(o, w, _)| (*o, *w) == (owner, other)) {
            slot.2 = false;
        }
        self.keep(owner, other, why);
    }

    /// The owner's sheet kept its edge on the joint with `other`, for `why`: recorded once.
    fn keep(&mut self, owner: usize, other: usize, why: &'static str) {
        if !self.kept.iter().any(|(o, w, _)| (*o, *w) == (owner, other)) {
            self.kept.push((owner, other, why));
        }
    }

    /// Pairs `a` and `b` meet at a slight kink of `degrees`: recorded the lower index first, once.
    fn kink(&mut self, a: usize, b: usize, degrees: f64) {
        let (lo, hi) = (a.min(b), a.max(b));
        if !self.kinks.iter().any(|(x, y, _)| (*x, *y) == (lo, hi)) {
            self.kinks.push((lo, hi, degrees));
        }
    }
}

/// The sheets of `pairs`, each with its pair (an index into `pairs`), and what their flat joints
/// did: the build ([`Run::Build`]) or the survey [`flat_joints`] reads ([`Run::Survey`]). Without
/// `cut` no sheet is cut at a step ([`split_at_steps`]).
fn make_sheets(body: &Body, pairs: &[Pair], build: &Build, run: Run, cut: bool) -> Result<(Vec<(usize, Sheet)>, FlatJoining)> {
    let bad = |m: String| DocError::Invalid(format!("midsurface: {m}"));
    if body.is_mesh() {
        return Err(bad("a mesh body has no exact faces to join".into()));
    }
    if !(build.suppress_holes_below.is_finite() && build.suppress_holes_below >= 0.0) {
        return Err(bad("the size below which holes are filled must be a finite number, zero or more".into()));
    }
    let n = body.face_count();
    if let Some(p) = pairs.iter().find(|p| p.faces.iter().any(|f| *f >= n) || p.faces[0] == p.faces[1]) {
        return Err(bad(format!("the pair of faces {:?} is not a pair of this body's {n} faces", p.faces)));
    }
    let tol = (body.size() * 1e-6).max(1e-6);
    let matching = tol * 100.0;
    let q = Query::of(body);
    // Where flat walls meet round ones: the circles their sheets are joined on, and the round
    // sheets' ends carried there.
    let (joints, ends) = round_joints(body, &q, pairs);
    // The circle joints each flat sheet's loops were moved onto: (flat pair, round pair).
    let mut circled: Vec<(usize, usize)> = Vec::new();
    // The joints whose round side was not made, with why: (flat pair, round pair, why). The round
    // sheet's end was not carried to the flat wall's halfway plane, so the flat sheet is built
    // without that joint too: both keep their own edges there, as the report says.
    let mut missed: Vec<(usize, usize, String)> = Vec::new();
    // The flat sheets' circle joints are made before any round sheet is built: a round sheet's
    // end is not carried to a flat wall that does not reach all the way round it (those are
    // `partial`: (flat pair, round pair)), nor to one whose sheet has no loop round it (two flat
    // pairs sharing the face the round wall stands on: only the one under the wall is joined).
    // `joined_to` are the joints made on the flat side: (flat pair, round pair). Then the round
    // sheets are built and their ends carried. A joint whose end was not carried is taken out of
    // the flat sheet's circles and both are made again; each time round at least one more joint
    // is left out, so this ends (at the latest when no circle joint is left). A round sheet's
    // notes are kept from every time round: once its end is left out, it is not tried again.
    let mut round_notes: Vec<Vec<String>> = vec![Vec::new(); pairs.len()];
    let (mut joins, partial, mut rounds) = loop {
        let mut joins: Vec<Option<(Vec<(usize, JointCircle)>, Joined)>> = Vec::with_capacity(pairs.len());
        let mut partial: Vec<(usize, usize)> = Vec::new();
        let mut joined_to: Vec<(usize, usize)> = Vec::new();
        for (i, p) in pairs.iter().enumerate() {
            if p.round.is_some() {
                joins.push(None);
                continue;
            }
            let mut circles = joint_circles(pairs, &joints, i)?;
            circles.retain(|(r, _)| !missed.iter().any(|(f, m, _)| *f == i && m == r));
            let made = joined(p, &circles, tol)?;
            partial.extend(made.partial.iter().map(|r| (i, *r)));
            joined_to.extend(made.rounds.iter().map(|r| (i, *r)));
            joins.push(Some((circles, made)));
        }
        let mut rounds: Vec<Option<Sheet>> = (0..pairs.len()).map(|_| None).collect();
        let mut fresh: Vec<(usize, usize, String)> = Vec::new();
        for (i, p) in pairs.iter().enumerate() {
            let Some(round) = &p.round else { continue };
            let Run::Build(carry) = run else { continue };
            // The faces cover different parts of the wall: the outer face's offset would add the
            // parts with no inner face. Not built (`report` names its faces), even when accepted.
            if !round.whole {
                continue;
            }
            // The offset carries every hole of the outer face: holes cannot be filled over yet. A
            // size to fill below that every hole is wider than fills none of them.
            let what = if p.free.is_some() { "freeform" } else { "round" };
            if round.holes > 0 && (!build.carry_holes || (build.suppress_holes_below > 0.0 && round_hole_filled(body, round.sheet_face, build))) {
                return Err(bad(format!(
                    "the {what} wall of faces {:?} has {} holes, and holes in a {what} wall cannot be filled over yet: build it with holes carried and none suppressed, or leave the pair out",
                    p.faces, round.holes
                )));
            }
            // The sheet face of the round wall, taken halfway into the material: a cylinder stays
            // a cylinder. A freeform wall's is fitted within a quarter of its tolerance: with half
            // the proved bound on its thickness, its deviation from the true mid-surface.
            let fit = p.free.as_ref().map_or(1e-3, |f| free_fit(f.tolerance));
            // An analytic wall with rims: its whole mid-surface cut by them ([`analytic_sheet`]).
            let made = match &p.free {
                Some(free) if !free.cut_at.is_empty() => analytic_sheet(body, &q, round.sheet_face, p.points[0], p.thickness, &free.rims, tol)?
                    .map_err(|why| bad(format!("the {what} wall of faces {:?}: {why}", p.faces)))?,
                _ => offset_surface(body, &[round.sheet_face], -(p.thickness * 0.5), fit)
                    .map_err(|e| stop_or(e, |e| bad(format!("the {what} wall of faces {:?}: {e}", p.faces))))?,
            };
            // A freeform sheet's own deviation from the true mid-surface: half the wall's proved
            // bound, and the sheet's proved distance from the exact offset it stands for.
            let sheet_deviation = match &p.free {
                Some(Free { half_bound: Some(half), tolerance, .. }) => {
                    let budget = tolerance - half;
                    let proved = if budget > 0.0 {
                        sheet_bound(body, round.sheet_face, &made, p.thickness * 0.5, budget)
                            .map_err(|e| stop_or(e, |e| bad(format!("the sheet of the freeform wall of faces {:?}: {e}", p.faces))))?
                    } else {
                        None
                    };
                    let Some(b) = proved else {
                        return Err(bad(format!(
                            "the freeform wall of faces {:?}: its sheet is not proved within {:.6} mm of its face's offset, so it is not within the tolerance {tolerance:.6} mm of the true mid-surface; give a larger tolerance or leave the pair out",
                            p.faces,
                            budget.max(0.0)
                        )));
                    };
                    Some(half + b)
                }
                _ => None,
            };
            // Its ends at flat walls square to its axis, carried along the axis (the cylinder
            // continued, exactly) to their halfway planes ([`carry_ends`]).
            let (made, mut notes, not_reached) = carry(made, &ends, pairs, i, &joined_to, tol);
            if let (Some(Free { exact, rims, cut_at, .. }), Some(d)) = (&p.free, sheet_deviation) {
                let how = if *exact { "one face is the other's offset exactly" } else { "one face is proved within the bound of the other's offset" };
                // Where it ends: nowhere (a closed wall), or on its rims' mid-line ([`free_ends`]).
                let ends = if rims.is_empty() {
                    String::new()
                } else if cut_at.is_empty() {
                    format!(", and it ends on the mid-line of rim faces {rims:?}, read at points along its ends")
                } else {
                    format!(", and it ends on the mid-line of rim faces {rims:?}, its whole surface cut where it meets faces {cut_at:?}")
                };
                let note = format!("a freeform wall ({how}): the sheet lies within {d:.6} mm of its true mid-surface{ends}");
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            if p.is_round() && p.thickest > p.thinnest {
                let note = format!(
                    "a round wall between {:.6} and {:.6} mm thick (its two faces are not quite concentric): the sheet is made for {:.6} mm",
                    p.thinnest, p.thickest, p.thickness
                );
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            fresh.extend(
                not_reached.into_iter().filter(|(flat, _)| !missed.iter().any(|(f, r, _)| f == flat && *r == i)).map(|(flat, why)| (flat, i, why)),
            );
            let notes = match round_notes.get_mut(i) {
                Some(kept) => {
                    for n in notes {
                        if !kept.contains(&n) {
                            kept.push(n);
                        }
                    }
                    kept.clone()
                }
                None => notes,
            };
            if let Some(slot) = rounds.get_mut(i) {
                *slot = Some(Sheet {
                    body: Some(made),
                    faces: p.faces,
                    thickness: p.thickness,
                    corners: Vec::new(),
                    outline: Loop2::default(),
                    curved: true,
                    rounded: false,
                    sides: None,
                    collapsed: false,
                    stood: false,
                    earlier: None,
                    asked: Asked::default(),
                    normal: [0.0, 0.0, 0.0],
                    frame: Plane::XY,
                    holes: Vec::new(),
                    notes,
                    bridged_joints: Vec::new(),
                });
            }
        }
        if fresh.is_empty() {
            break (joins, partial, rounds);
        }
        missed.extend(fresh);
    };
    // One polygon per piece a pair shares, and the closing walls a drafted one's sides come from:
    // a joint moves a side and keeps its place among them.
    let mut built: Vec<(usize, Sheet)> = Vec::new();
    for (i, p) in pairs.iter().enumerate() {
        if p.round.is_some() {
            if let Some(sheet) = rounds.get_mut(i).and_then(Option::take) {
                built.push((i, sheet));
            }
            continue;
        }
        // The halfway plane has the first face's axes; its origin is the first face's dropped
        // onto it, so the holes' and the outline's coordinates are the same there.
        let origin = ms::onto_plane(&p.mid, array(p.frame.origin)).map_err(ops_err("the halfway plane"))?;
        let frame = Plane { origin: vec3(origin), x: p.frame.x, y: p.frame.y };
        let sheet_frame = frame_of(&frame);
        let Some((circles, Joined { shared, filled_over, rounds, .. })) = joins.get_mut(i).and_then(Option::take) else { continue };
        circled.extend(rounds.into_iter().map(|r| (i, r)));
        for region in &shared {
            let mut corners = Vec::new();
            let mut curved = false;
            for seg in &region.outer.segs {
                curved |= !matches!(seg, Seg2::Line { .. });
                let a = seg.start();
                corners.push(ms::from_frame(&sheet_frame, [a.x, a.y]).map_err(ops_err("a sheet's corner"))?);
            }
            let mut notes = Vec::new();
            let mut holes = Vec::new();
            let mut dropped = 0;
            for h in &region.holes {
                // A hole round a joined wall is the joint, never filled.
                if circles.iter().any(|(_, c)| round_about(h, c.centre, c.radius, c.radius, matching)) {
                    holes.push(h.clone());
                    continue;
                }
                if build.keeps(h, tol) {
                    holes.push(h.clone());
                } else {
                    dropped += 1;
                }
            }
            if dropped > 0 {
                notes.push(filled_note(dropped));
            }
            if p.draft > 0.0 {
                notes.push(format!(
                    "a drafted wall ({:.2} degrees between its faces): {:.3} to {:.3} mm thick across the area its faces share, and the sheet carries its mean there, {:.3} mm",
                    p.draft, p.thinnest, p.thickest, p.thickness
                ));
            }
            if filled_over > 0.0 {
                notes.push(format!(
                    "filled over {:.1} mm² of openings that do not go straight through (in one face only, or closed or narrowing between the faces: a boss, rib, pocket or counterbore stands there): model that part separately",
                    filled_over
                ));
            }
            let sides = match (&p.rounds, polygon_corners(&region.outer), run) {
                (Some(x), Some(at), Run::Build(_)) if x.any_round() => x.sides_of(&at, "a drafted sheet's round edges")?,
                _ => None,
            };
            built.push((
                i,
                Sheet {
                    body: None,
                    faces: p.faces,
                    thickness: p.thickness,
                    corners,
                    normal: p.mid.outward,
                    frame,
                    outline: region.outer.clone(),
                    curved,
                    rounded: false,
                    sides,
                    collapsed: false,
                    stood: false,
                    earlier: None,
                    asked: Asked { build: *build, tol, filled: dropped },
                    holes,
                    notes,
                    bridged_joints: Vec::new(),
                },
            ));
        }
    }
    // A sheet beside a wall whose halfway plane steps is cut there, to be joined piece by piece. A
    // pair whose pieces cannot be joined or made one sheet again is built uncut (`whole`): the cut
    // never fails a build that does without it. Each time round at least one more pair is left
    // whole, so this ends.
    let uncut = built;
    let joined_up = |in_parts: bool| -> Result<(Vec<(usize, Sheet)>, FlatJoining)> {
        let mut whole: HashSet<usize> = if cut { HashSet::new() } else { (0..pairs.len()).collect() };
        loop {
            let mut built = uncut.clone();
            let split = split_at_steps(&q, pairs, &mut built, &whole, matching, body.size())?;
            let parted: Vec<usize> = split.groups.iter().filter_map(|g| built.get(g.start).map(|(i, _)| *i)).collect();
            // The joints, and the faces closing the walls ([`join_flat`]).
            let FlatPass { original, mut joining, by_joint, past_on } =
                match join_flat(body, &q, pairs, &mut built, &split, [tol, matching], matches!(run, Run::Survey), in_parts) {
                    Ok(pass) if parted.is_empty() || pass.joining.failed.is_empty() => pass,
                    Err(e) if parted.is_empty() || stopped(&e) => return Err(e),
                    _ => {
                        whole.extend(parted);
                        continue;
                    }
                };
            // A wall no taller than the plate it stands in (a rib between slots) has both its edges
            // moved onto the plate's halfway line: nothing is left of it, and the plate already holds
            // that material. Only a sheet a joint moved: a small plate no joint touched keeps its
            // sheet, and so does one only moved onto the face closing its wall (no wall holds it).
            for (((_, sheet), before), joint) in built.iter_mut().zip(&original).zip(&by_joint) {
                if absorbed(sheet, before, *joint, matching)? {
                    sheet.collapsed = true;
                    sheet.notes.push("its edges met on the joint lines: it lies within the walls it joins and is absorbed into them".to_string());
                }
            }
            let refused = merge_pieces(&mut built, split.groups)?;
            if refused.is_empty() {
                mark_in_pieces(&mut built, &past_on, matching)?;
                joining.cut = !parted.is_empty();
                return Ok((built, joining));
            }
            whole.extend(refused);
        }
    };
    let (mut built, mut joining) = joined_up(true)?;
    // The outlines without a side moved in parts, as releases up to 0.75.0 made them, number the
    // sheets as those did ([`bodies_and_patches`]).
    if matches!(run, Run::Build(_)) && built.iter().any(|(_, s)| s.stood) {
        match joined_up(false) {
            Err(e) if stopped(&e) => return Err(e),
            Ok((was, _)) if was.iter().map(|(i, _)| i).eq(built.iter().map(|(i, _)| i)) => {
                for ((_, sheet), (_, was)) in built.iter_mut().zip(was) {
                    sheet.earlier = Some((if was.collapsed { Vec::new() } else { was.corners }, was.outline));
                }
            }
            // Refused, or in other pieces: no release numbered these sheets.
            _ => {}
        }
    }
    // A slot a joint closed in a sheet is a hole as any other: filled over where that was asked, as
    // the sheet is built ([`bodies_and_patches`]), and said here.
    if !build.keeps_all() {
        for (_, sheet) in built.iter_mut().filter(|(_, s)| s.stands()) {
            if sheet.curved {
                let closed = joined_loops(sheet)?.map_or_else(Vec::new, |(_, holes)| holes);
                let (_, filled) = sheet.asked.kept(closed);
                say_filled(sheet, filled);
            } else if let Some(whole) = ms::whole_outline(&sheet.corners).map_err(ops_err("a slit in a sheet's outline"))? {
                let (_, filled) = slot_holes(sheet, &whole.holes)?;
                say_filled(sheet, filled);
            }
        }
    }
    // Never silent: a flat wall meeting a round one at an angle that is not joined keeps its own
    // edge there, and says why; so does the first of two round walls that meet.
    for j in &joints {
        let [flat, round] = j.pairs;
        // A flat pair sharing its face with another flat pair that was joined to this round wall
        // (a plate stepped underneath, the wall standing over the other step): the wall stands on
        // the other pair's part of the face, not on this one's.
        let elsewhere = || {
            let Some(mine) = pairs.get(flat) else { return false };
            circled
                .iter()
                .any(|(o, r)| *r == round && *o != flat && pairs.get(*o).is_some_and(|other| other.faces.iter().any(|f| mine.faces.contains(f))))
        };
        let why = match &j.kind {
            JointKind::Tangent => continue,
            // Made on both sides only when the round sheet's end reached the flat wall's plane.
            JointKind::Circle { .. } => match missed.iter().find(|(f, r, _)| *f == flat && *r == round) {
                Some((_, _, why)) => why.clone(),
                None if circled.contains(&(flat, round)) => continue,
                None if partial.contains(&(flat, round)) => {
                    "the flat wall does not reach all the way round the round wall, so joining would carry this sheet past its own outline (each sheet keeps its own edge there)".to_string()
                }
                None if elsewhere() => continue,
                None => "no loop of this sheet runs whole round the round wall (only a hole or an outline all the way round it is moved onto the joint's circle yet)".to_string(),
            },
            JointKind::Open(why) => why.clone(),
        };
        let Some(round_faces) = pairs.get(round).map(|p| p.faces) else { continue };
        for (_, sheet) in built.iter_mut().filter(|(i, s)| *i == flat && !s.collapsed) {
            sheet.notes.push(format!("a joint with the round wall of faces {round_faces:?} was not made: {why}"));
        }
    }
    // Never silent: a wall that meets another but whose sheet was not joined to it (a wall
    // absorbed into the other needs no joint of its own), with why.
    joining.unjoined = unjoined(&joining, &built);
    for (owner, other, why) in &joining.unjoined {
        let Some(theirs) = pairs.get(*other).map(|p| p.faces) else { continue };
        if let Some((_, sheet)) = built.iter_mut().find(|(i, s)| i == owner && s.stands()) {
            sheet.notes.push(unjoined_note(theirs, why));
        }
    }
    // Never silent: two walls meeting at a slight kink are not joined.
    for (a, b, degrees) in &joining.kinks {
        for (owner, other) in [(*a, *b), (*b, *a)] {
            let Some(theirs) = pairs.get(other).map(|p| p.faces) else { continue };
            if let Some((_, sheet)) = built.iter_mut().find(|(i, s)| *i == owner && s.stands()) {
                sheet.notes.push(kink_note(theirs, *degrees));
            }
        }
    }
    // When any pair carries a reconstructed root fillet, verify which flat sheets actually met on
    // a joint line so completeness and build reports count a fillet as bridged only when its
    // walls' sheets truly meet.
    if pairs.iter().any(|p| !p.bridged.is_empty()) && joining.failed.is_empty() {
        let mut on: Vec<SheetOnPlane> = Vec::new();
        let mut of_pair: Vec<usize> = Vec::new();
        let mut index: Vec<Option<usize>> = Vec::with_capacity(built.len());
        for (i, s) in &built {
            match pairs.get(*i) {
                Some(p) if s.stands() => {
                    let read = outline_of(s).map_err(ops_err("a sheet's outline"))?;
                    if read.corners.len() < 3 {
                        index.push(None);
                        continue;
                    }
                    index.push(Some(on.len()));
                    on.push(SheetOnPlane { corners: read.corners, curves: read.curves, plane: p.mid });
                    of_pair.push(*i);
                }
                _ => index.push(None),
            }
        }
        let meetings: Vec<Meeting> = joining
            .tried
            .iter()
            .map(|(line, a, b)| Meeting {
                line: *line,
                sheets: built.iter().zip(&index).filter(|((i, _), _)| i == a || i == b).filter_map(|(_, k)| *k).collect(),
            })
            .collect();
        if !meetings.is_empty() && !on.is_empty() {
            match joint_lines(&on, &meetings) {
                Ok(lines) => {
                    for l in lines {
                        let mut on_line: Vec<usize> = l.sheets.iter().filter_map(|s| of_pair.get(*s).copied()).collect();
                        on_line.sort_unstable();
                        on_line.dedup();
                        for (pos, &ia) in on_line.iter().enumerate() {
                            for &ib in on_line.iter().skip(pos + 1) {
                                let (Some(fa), Some(fb)) = (pairs.get(ia).map(|p| p.faces), pairs.get(ib).map(|p| p.faces)) else { continue };
                                for (idx, s) in &mut built {
                                    if *idx == ia && !s.bridged_joints.contains(&(fb, l.ends)) {
                                        s.bridged_joints.push((fb, l.ends));
                                    } else if *idx == ib && !s.bridged_joints.contains(&(fa, l.ends)) {
                                        s.bridged_joints.push((fa, l.ends));
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) if stops(&e) => return Err(ops_error("where the sheets meet", e)),
                Err(_) => {}
            }
        }
    }
    // The joints are made: a drafted wall's round sides take their exact curves.
    if matches!(run, Run::Build(_)) {
        for (i, sheet) in &mut built {
            if let Some(x) = pairs.get(*i).and_then(|p| p.rounds.as_ref())
                && !sheet.collapsed
            {
                exact_rounds(sheet, x)?;
            }
        }
    }
    Ok((built, joining))
}

/// Drafted `sheet`, its joints made, with the round sides of its outline on the exact curves of
/// the closing walls they come from ([`Sheet::sides`]), up to its straight sides
/// where the joints left them. Never silent: a curved edge no exact curve is known for (a ball's,
/// a spline's) stays a row of short straight sides, and the sheet says so. So does the
/// outline of a sheet that runs on under a wall that starts at its edge ([`surface_bodies`]),
/// whose slit is taken out of a polygon only.
fn exact_rounds(sheet: &mut Sheet, rounds: &ClosingFaces) -> Result<()> {
    let what = "a drafted sheet's round edges";
    let frame = frame_of(&sheet.frame);
    let mut corners = Vec::new();
    for c in &sheet.corners {
        corners.push(ms::in_frame(&frame, *c).map_err(ops_err(what))?);
    }
    if let Some(sides) = &sheet.sides
        && !sheet.curved
        && matches!(ms::whole_outline(&sheet.corners), Ok(None))
    {
        let outline = ms::SheetOutline { corners: &corners, sides, placed: true };
        if let Some(exact) = or_stopped(ms::exact_outline(&frame, &rounds.walls, &rounds.edges, &outline), what)?.flatten() {
            let mut starts = Vec::new();
            for s in &exact.segs {
                let a = s.start();
                starts.push(ms::from_frame(&frame, [a.x, a.y]).map_err(ops_err(what))?);
            }
            sheet.corners = starts;
            sheet.outline = exact;
            sheet.curved = true;
            sheet.rounded = true;
        }
    }
    let outline =
        if sheet.curved { sheet.outline.clone() } else { Loop2::polygon(&corners.iter().map(|[x, y]| Vec2::new(*x, *y)).collect::<Vec<_>>()) };
    for lp in std::iter::once(&outline).chain(&sheet.holes) {
        if rounds.has_chord(lp, what)? {
            sheet.notes.push(CHORDS.to_string());
            break;
        }
    }
    Ok(())
}

/// A drafted sheet's note when a curved edge of it is not on its exact curve.
const CHORDS: &str = "a curved edge of this drafted wall is made as many short straight edges, because the exact curve there is not known: it is close to the wall's edge, not on it";

/// Why a joint is not made when no side of the owner's sheet lies along it.
const NO_EDGE: &str = "no edge of this sheet lies along it, so the two sheets may not meet";

/// Why a joint is not made when the owner's side along it is not parallel to the line the two
/// halfway planes meet in, or an edge beside it is ([`EdgeMove::NotParallel`]: a drafted wall's
/// crossing, say, or a side split in two along the line).
const NOT_PARALLEL: &str = "this sheet's edge there is not parallel to the line the two halfway planes meet in (further from it than the angular tolerance), or an edge beside it is parallel to that line and never reaches it, so the sheet keeps its own edge there";

/// Why a side is not moved onto its line when the move would fold the sheet ([`EdgeMove::Folds`]).
const FOLDS: &str =
    "moving this sheet's edge onto the line would turn an edge round and fold the sheet over itself, so the sheet keeps its own edge there";

/// Why a joint is not made when a later joint moved the same side of the sheet onto another line
/// (a wall that steps in thickness where this sheet meets it).
const MOVED_OFF: &str = "this sheet's edge there was moved onto its joint with another sheet, on another line (the wall it meets steps in thickness there, say), so the two sheets do not meet";

/// Why a joint is not made when a later move of the side beside the one moved onto it closed
/// that side up: the sheet touches the line at a point only.
const CLOSED_BESIDE: &str = "a later move of the edge beside this sheet's edge there closed it up to a point, so the two sheets meet at a point only";

/// Why a side is not moved onto the line its halfway plane meets the face closing the wall in,
/// when it is not parallel to that line ([`EdgeMove::NotParallel`]).
const RIM_NOT_PARALLEL: &str = "it is not parallel to the line the halfway plane meets that face in (further from it than the angular tolerance), or an edge beside it is parallel to that line and never reaches it, so the sheet keeps its own edge there";

/// Why a side is not moved onto its line when the moved outline would cross itself
/// ([`EdgeMove::Crosses`]: the line runs through a notch in the sheet).
const CROSSES: &str = "moving this sheet's edge onto the line would carry it across another edge of the sheet (the line runs through a notch in it), so the sheet keeps its own edge there";

/// Why a side is not moved onto its line when it or a side beside it is curved
/// ([`EdgeMove::Curved`]: a rounded corner at the end of the edge).
const CURVED_BESIDE: &str = "this sheet's edge there is curved, or an edge beside it is (a rounded corner), and only a straight edge between two straight ones is moved, so the sheet keeps its own edge there";

/// Why a side is not moved onto the line its halfway plane meets the face closing the wall in,
/// when the face is within the angular tolerance of the halfway plane: the kernel places no line
/// there ([`planes_meeting`] gives none).
const RIM_SLIGHT: &str =
    "that face is within the angular tolerance of the halfway plane, so where they meet is not placed and the sheet keeps its own edge there";

/// Why a side is not moved onto its line when a side beside it has no length
/// ([`EdgeMove::Collapsed`]).
const CLOSED_UP: &str = "an edge beside this sheet's edge there was already closed up by another joint, so where the edge would end on the line is not known and the sheet keeps its own edge there";

/// The build's note on a flat sheet not joined to the sheet of faces `theirs` it meets, for `why`
/// ([`unjoined`]); [`flat_joints`] gives the same words as a joint's warning.
fn unjoined_note(theirs: [usize; 2], why: &str) -> String {
    format!("a joint with the sheet of faces {theirs:?} was not made: {why}")
}

/// The build's note on a flat sheet meeting the sheet of faces `theirs` at a slight kink of
/// `degrees`: their halfway planes are within the kernel's angular tolerance of one plane, so
/// they meet in no joint line.
fn kink_note(theirs: [usize; 2], degrees: f64) -> String {
    format!(
        "it meets the sheet of faces {theirs:?} at {degrees:.3} degrees, within the angular tolerance of one plane: no joint line is made between them, so each sheet keeps its own edge there"
    )
}

/// How [`flat_joints`] begins the reason two walls meeting at a slight kink are not joined.
const SLIGHT_KINK: &str = "the two walls meet at a slight kink, within the angular tolerance of one plane";

/// Why [`flat_joints`] lists two walls meeting at a slight kink of `degrees` not joined: the
/// build's [`kink_note`] on both sheets, as one entry.
fn kink_why(degrees: f64) -> String {
    format!("{SLIGHT_KINK} ({degrees:.3} degrees): no joint line is made between them, so the build leaves each sheet its own edge there and says so")
}

/// The build's note on a flat sheet whose side where face `face` closes the wall was not moved
/// onto the line the face meets its halfway plane in, for `why`.
fn rim_note(face: usize, why: &str) -> String {
    format!("its edge where face {face} closes the wall was not moved onto that face: {why}")
}

/// Why a joint is not made where a side lies on the other wall along part of its length only and
/// [`Standing`] could not move that part alone: the face where the part ends is not flat.
const PART_ENDS_CURVED: &str = "only part of this sheet's edge there lies on the other wall, and the face where that part ends is not flat, so there is no straight line to step the edge along: the sheet keeps its own edge there, whole";

/// As [`PART_ENDS_CURVED`]: the wall beside the other one where the part ends lies along the joint
/// within the angular tolerance (a plate that bends by less than that), so no place on it is where
/// the other wall's sheet ends.
const PART_ENDS_SLIGHT: &str = "only part of this sheet's edge there lies on the other wall, and where that part ends the other wall runs on into one at so slight an angle to it (within the angular tolerance) that no place can be given where its sheet ends: the sheet keeps its own edge there, whole";

/// As [`PART_ENDS_CURVED`]: two parts that touch, on walls whose halfway planes this sheet meets in
/// two lines.
const PARTS_ON_TWO_LINES: &str = "this sheet's edge there lies on two walls that touch, and it meets their sheets in two different lines: the sheet keeps its own edge there, whole";

/// As [`PART_ENDS_CURVED`]: the kernel makes no outline of the steps ([`step_side`]).
const NO_STEP: &str = "only part of this sheet's edge there lies on the other wall, and stepping the edge where that part ends would miss the edge, or fold the outline over or have it cross itself: the sheet keeps its own edge there, whole";

/// Why [`flat_joints`] lists two flat pairs not joined when the build moved their sheets onto the
/// line their halfway planes meet in, or tried to, and gives no warning, but the sheets share no
/// stretch of that line.
const NO_STRETCH: &str = "the two sheets share no stretch of the line their halfway planes meet in, so no joint is made there";

/// Puts the build's note of each joint not made in `unjoined` (owner, other) on every joint made
/// in `out` that holds both pairs, as its warning: the note word for word, after the faces of the
/// owner's sheet it is on (`faces` gives a pair's faces). Returns the ones no joint made holds.
fn warn_unjoined(
    out: &mut [FlatJoint],
    unjoined: &[(usize, usize, &'static str)],
    faces: impl Fn(usize) -> Option<[usize; 2]>,
) -> Vec<(usize, usize, &'static str)> {
    let mut lone = Vec::new();
    for (owner, other, why) in unjoined {
        let (Some(mine), Some(theirs)) = (faces(*owner), faces(*other)) else {
            lone.push((*owner, *other, *why));
            continue;
        };
        let said = format!("on the sheet of faces {mine:?}: {}", unjoined_note(theirs, why));
        let mut on_line = false;
        for j in out.iter_mut().filter(|j| j.pairs.contains(owner) && j.pairs.contains(other)) {
            if let FlatJointKind::Made { warning, .. } = &mut j.kind {
                on_line = true;
                *warning = Some(match warning.take() {
                    Some(before) => format!("{before}; {said}"),
                    None => said.clone(),
                });
            }
        }
        if !on_line {
            lone.push((*owner, *other, *why));
        }
    }
    lone
}

/// The two pairs of each joint in `tried`, the lower index first, each two once, whose sheets
/// both stand (`stands`) but that no entry of `listed` holds both of: their sheets share no
/// stretch of the line, and the build says nothing about them.
fn unlisted(tried: &[(Line, usize, usize)], listed: &[FlatJoint], stands: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (_, a, b) in tried {
        let (lo, hi) = ((*a).min(*b), (*a).max(*b));
        if stands(lo) && stands(hi) && !out.contains(&(lo, hi)) && !listed.iter().any(|j| j.pairs.contains(&lo) && j.pairs.contains(&hi)) {
            out.push((lo, hi));
        }
    }
    out
}

/// The pairs whose sheets stand (a flat sheet the joints did not absorb) among `built`.
fn standing(built: &[(usize, Sheet)], i: usize) -> bool {
    built.iter().any(|(j, s)| *j == i && s.stands())
}

/// The flat pairs the joining's `meets` (owner, other, joined) says are not joined to another
/// flat pair they meet, (owner, other, why), each once: both sheets stand ([`standing`]; a wall
/// absorbed into the other needs no joint of its own) and the owner's sheet was not joined to
/// the other's. Why: the kernel's reason a move was not made ([`FlatJoining::kept`]), or else
/// that no side of the owner's sheet lies along the joint. The build names each on the owner's
/// sheet.
fn unjoined(joining: &FlatJoining, built: &[(usize, Sheet)]) -> Vec<(usize, usize, &'static str)> {
    let why = |o: usize, w: usize| joining.kept.iter().find(|(a, b, _)| (*a, *b) == (o, w)).map_or(NO_EDGE, |(_, _, why)| *why);
    joining
        .meets
        .iter()
        .filter(|(o, w, joined)| !joined && standing(built, *o) && standing(built, *w))
        .map(|(o, w, _)| (*o, *w, why(*o, *w)))
        .collect()
}

/// What [`join_flat`] did: the sheets' corners as they were before any flat joint moved a whole
/// side, and what the joints did.
struct FlatPass {
    original: Vec<Vec<[f64; 3]>>,
    joining: FlatJoining,
    /// Whether a joint moved each sheet (a move onto the face closing its wall alone does not
    /// count): only such a sheet can be absorbed into the walls it joins.
    by_joint: Vec<bool>,
    /// The pairs whose sheet runs on past a wall's that it is flush with, each with a line it is joined
    /// on ([`mark_in_pieces`]).
    past_on: Vec<(usize, Line)>,
}

/// How moving a sheet's side onto a line went ([`join_side`]).
enum Side {
    /// The side was moved onto the line.
    Moved,
    /// The side lies on the line already, or the sheet was absorbed: nothing moved.
    Joined,
    /// The side is not parallel to the line: the sheet keeps its edge there.
    Apart,
    /// The side was not moved, for this reason ([`FOLDS`], [`CLOSED_UP`]): the sheet keeps its
    /// edge there, whole.
    Kept(&'static str),
}

/// Where a side is moved to ([`join_side`]).
#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// The line two walls' halfway planes meet in: moved there, also when an earlier joint has
    /// put it there already (a corner where three walls meet), as every joint is.
    Joint,
    /// The line the halfway plane meets a face closing the wall in: a side already on it (within
    /// the kernel's zone tolerance, as every side is where the face is square to the halfway
    /// plane) keeps the corners the faces gave it, as a move would only round them again.
    Rim,
}

/// Whether `sheet` (its corners `before` any move) is absorbed into the walls it joins: a joint
/// moved it (`by_joint`), and its area is now no more than `matching` squared (a rib as tall as
/// the plate, both its edges on the plate's halfway line). A sheet only moved onto the face
/// closing its wall is never absorbed: no wall holds it.
fn absorbed(sheet: &Sheet, before: &[[f64; 3]], by_joint: bool, matching: f64) -> Result<bool> {
    if !by_joint || sheet.corners == *before {
        return Ok(false);
    }
    let area = if sheet.curved {
        joined_outline(sheet)?.map_or(f64::INFINITY, |outer| Region2 { outer, holes: Vec::new() }.area().abs())
    } else {
        ms::corners_area(&sheet.corners).map_err(ops_err("a sheet's area"))?
    };
    Ok(area <= matching * matching)
}

/// Side `k` of the sheet `sheet` (its corners `before` any joint moved it) moved onto `line`,
/// unless an earlier joint closed the sheet up (`by_joint`: whether a joint has moved it): how it
/// went. One the kernel does not move leaves the corners as they are.
fn join_side(sheet: &mut Sheet, before: &[[f64; 3]], k: usize, (line, target): (&Line, Target), matching: f64, by_joint: bool) -> Result<Side> {
    // A sheet its earlier joints already closed up (a rib as tall as the plate) has no edge left
    // to move: it is absorbed, and needs no more joints.
    if absorbed(sheet, before, by_joint, matching)? {
        return Ok(Side::Joined);
    }
    let faces = sheet.faces;
    let what = |e| ops_error(format!("moving an edge of the sheet of faces {faces:?}"), e);
    if target == Target::Rim && straight_sides_on(sheet, line).map_err(what)?.contains(&k) {
        return Ok(Side::Joined);
    }
    // Two edges, one of them curved (a half disc): each is beside the other.
    if sheet.curved && sheet.corners.len() < 3 {
        return Ok(Side::Kept(CURVED_BESIDE));
    }
    Ok(match move_side_onto_line(&sheet.corners, &sheet.curves(), k, line).map_err(what)? {
        EdgeMove::Moved(corners) => {
            sheet.corners = corners;
            Side::Moved
        }
        EdgeMove::NotParallel => Side::Apart,
        EdgeMove::Folds { .. } => Side::Kept(FOLDS),
        EdgeMove::Collapsed { .. } => Side::Kept(CLOSED_UP),
        EdgeMove::Crosses { .. } => Side::Kept(CROSSES),
        EdgeMove::Curved { .. } => Side::Kept(CURVED_BESIDE),
    })
}

/// The moves made on a sheet's sides, in an order the kernel makes them in.
type Moves = Vec<(usize, Line, Target)>;

/// [`join_side`] for a side the kernel does not move since a side beside it has no length
/// ([`CLOSED_UP`]): the moves made on the sheet (`moves`) again from the corners `before` them,
/// this one first. Beside a wall whose thick part is twice its thin part, the edge along the thick
/// part moves onto the line the thin part's edge still lies on, and the step between them has no
/// length until that one moves too (#38813). The sheet changes only when every move is made; a
/// side moved before stays where it is.
fn join_side_first(
    sheet: &mut Sheet,
    before: &[[f64; 3]],
    k: usize,
    (line, target): (&Line, Target),
    matching: f64,
    moves: &mut Moves,
) -> Result<Side> {
    if moves.iter().any(|(side, ..)| *side == k) {
        return Ok(Side::Kept(CLOSED_UP));
    }
    let now = std::mem::replace(&mut sheet.corners, before.to_vec());
    moves.insert(0, (k, *line, target));
    let mut made = Ok(true);
    for (side, line, target) in moves.iter() {
        made = join_side(sheet, before, *side, (line, *target), matching, false).map(|went| matches!(went, Side::Moved | Side::Joined));
        if !matches!(made, Ok(true)) {
            break;
        }
    }
    if matches!(made, Ok(true)) {
        return Ok(Side::Moved);
    }
    sheet.corners = now;
    moves.remove(0);
    made.map(|_| Side::Kept(CLOSED_UP))
}

/// The length of side `k` of `corners`, from its first corner to the next.
fn side_length(corners: &[[f64; 3]], k: usize) -> f64 {
    let (Some(a), Some(b)) = (corners.get(k), corners.get((k + 1) % corners.len().max(1))) else { return 0.0 };
    Vec3::new(b[0] - a[0], b[1] - a[1], b[2] - a[2]).length()
}

/// A move the kernel did not make when it was first tried ([`Side::Kept`]), tried again once the
/// others are made: side `k` of sheet `n` (an index into the sheets built) onto `line`, for the
/// joint of flat pairs (owner, other) or for the face closing the wall.
struct Waiting {
    n: usize,
    k: usize,
    line: Line,
    on: WaitingFor,
}

/// What a [`Waiting`] move is for.
#[derive(Clone, Copy)]
enum WaitingFor {
    /// The joint of the owner's sheet with the other's: (owner, other).
    Joint(usize, usize),
    /// The face that closes the wall.
    Rim(usize),
}

/// The sides moved onto joint lines, by (sheet, side): each line with its joint (owner, other).
type Placed = HashMap<(usize, usize), Vec<(Line, (usize, usize))>>;

/// Side `k` of sheet `n` (`sheet` as it is now) was moved again: each joint that had put it, or
/// a side beside it, on a line it no longer lies on is not made after all
/// ([`FlatJoining::lose`]). The side moves onto one line only (a rib standing across a floor that
/// steps in thickness: on one step's halfway plane, not both). A side beside it keeps its line
/// (its moved corner slides along it), but the move can close it up to a point, which lies on no
/// line ([`CLOSED_BESIDE`]).
fn moved_off(placed: &mut Placed, sheet: &Sheet, n: usize, k: usize, out: &mut FlatJoining) -> Result<()> {
    let count = sheet.corners.len();
    let beside = [if k == 0 { count.saturating_sub(1) } else { k - 1 }, if k + 1 >= count { 0 } else { k + 1 }];
    for (side, why) in [(k, MOVED_OFF), (beside[0], CLOSED_BESIDE), (beside[1], CLOSED_BESIDE)] {
        let Some(lines) = placed.get_mut(&(n, side)) else { continue };
        let mut still = Vec::with_capacity(lines.len());
        for (line, (owner, other)) in std::mem::take(lines) {
            match ms::sides_on_line(&sheet.corners, &line) {
                Ok(on) if !on.contains(&side) => out.lose(owner, other, why),
                Err(e) if stops(&e) => return Err(ops_error("which sides of a sheet lie on a joint line", e)),
                _ => still.push((line, (owner, other))),
            }
        }
        *lines = still;
    }
    Ok(())
}

/// `note` on `sheet`, once.
fn say(sheet: &mut Sheet, note: String) {
    if !sheet.notes.contains(&note) {
        sheet.notes.push(note);
    }
}

/// The sides of `before` (a sheet's corners before any joint) lying along `seen` (a solid edge
/// seen on its halfway plane) within `matching`: none for a refusal that is not stopped work.
fn sides_on(before: &[[f64; 3]], seen: [[f64; 3]; 2], matching: f64) -> Result<Vec<usize>> {
    match ms::sides_along(before, &Along::Segment(seen), matching) {
        Ok(sides) => Ok(sides),
        Err(e) if stops(&e) => Err(ops_error("which sides of a sheet lie along an edge", e)),
        Err(_) => Ok(Vec::new()),
    }
}

/// The walls beside a flat sheet whose halfway planes meet its own in parallel lines that step
/// (a wall thicker on one side over part of its length).
struct Steps {
    /// The face next to the sheet that the walls share.
    face: usize,
    /// A point of the first of the lines, and their direction.
    point: [f64; 3],
    along: [f64; 3],
    /// Each wall (a pair's index) with a stretch it runs, along the lines from `point`.
    walls: Vec<(usize, [f64; 2])>,
    /// Where along them one line gives way to another.
    cuts: Vec<f64>,
}

/// The steps beside flat pair `i`'s sheet ([`Steps`]), one for each face next to it that several
/// walls share. Only where a second sheet lies in the same plane across those walls (a floor
/// either side of one): each side is then joined to the walls stretch by stretch, so that the two
/// cover the floor once. Walls whose stretches overlap on different lines compete: no step.
fn steps_beside(q: &Query, pairs: &[Pair], on: &HashMap<usize, Vec<usize>>, i: usize, matching: f64) -> Result<Vec<Steps>> {
    let Some(p) = pairs.get(i).filter(|p| p.round.is_none()) else { return Ok(Vec::new()) };
    let mut beside: Vec<usize> = p.faces.iter().flat_map(|f| neighbours_past_fillets(q, p, *f)).filter(|g| !p.faces.contains(g)).collect();
    beside.sort_unstable();
    beside.dedup();
    // Only a face several walls share has lines that can step: most have one wall, or none.
    beside.retain(|g| on.get(g).is_some_and(|walls| walls.len() > 1));
    if beside.is_empty() {
        return Ok(Vec::new());
    }
    let height = |at: [f64; 3]| distance_along(at, p.mid.point, p.mid.outward);
    let mates: Vec<&Pair> = pairs
        .iter()
        .enumerate()
        .filter(|(j, m)| *j != i && m.round.is_none() && same_direction(m.mid.outward, p.mid.outward) && height(m.mid.point).abs() <= matching)
        .map(|(_, m)| m)
        .collect();
    if mates.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    'faces: for g in beside {
        let mut first: Option<([f64; 3], [f64; 3])> = None;
        // Each stretch a wall runs, on its line, and which wall.
        let mut stretches: Vec<Stretch> = Vec::new();
        let mut walls: Vec<(usize, [f64; 2])> = Vec::new();
        for w in on.get(&g).into_iter().flatten().copied() {
            let Some(wall) = pairs.get(w) else { continue };
            if wall.faces.iter().any(|f| p.faces.contains(f)) {
                continue;
            }
            // A mate runs along the wall's other face: the sheet across the wall.
            let faces_mate = |f: &usize| mates.iter().any(|m| m.faces.contains(f));
            let across = wall.faces.iter().filter(|h| **h != g).any(|h| neighbours_past_fillets(q, wall, *h).iter().any(faces_mate));
            if !across {
                continue;
            }
            let line = match planes_meeting(&p.mid, &wall.mid) {
                Ok(Some(line)) => line,
                Err(e) if stops(&e) => return Err(ops_error("where a sheet meets the walls beside it", e)),
                Ok(None) | Err(_) => continue,
            };
            let (point, along) = *first.get_or_insert((line.point, line.direction));
            if !same_direction(along, line.direction) {
                continue 'faces;
            }
            let offset = offset_from_line(line.point, point, along);
            let frame = frame_of(&wall.frame);
            for region in &wall.shared {
                let corners = outline_in_space(&frame, region, matching)?;
                let reaches = corners.iter().any(|at| height(*at).abs() <= p.thickness * 0.5 + matching);
                if let Some(span) = span_on_line(&corners, point, along).filter(|_| reaches) {
                    stretches.push(Stretch { span, offset });
                    walls.push((w, span));
                }
            }
        }
        let Some((point, along)) = first else { continue };
        // Walls side by side on different lines compete: no step.
        let Some(cuts) = line_changes(&stretches, matching) else { continue };
        if !cuts.is_empty() {
            out.push(Steps { face: g, point, along, walls, cuts });
        }
    }
    Ok(out)
}

/// Points round `region`'s outline, read in `frame`: its corners, and along each curve within
/// `sag` of it, so that an arc bulging past its ends is not missed.
fn outline_in_space(frame: &Frame, region: &Region2, sag: f64) -> Result<Vec<[f64; 3]>> {
    region.outer.polyline(sag).iter().map(|a| ms::from_frame(frame, [a.x, a.y]).map_err(ops_err("a wall's outline"))).collect()
}

/// A flat sheet's `corners` in `frame`'s coordinates, those the joints brought together as one.
fn distinct_corners(frame: &Frame, corners: &[[f64; 3]]) -> Result<Vec<Vec2>> {
    let mut pts: Vec<Vec2> = Vec::with_capacity(corners.len());
    for c in corners {
        let [u, v] = ms::in_frame(frame, *c).map_err(ops_err("a sheet's corner"))?;
        pts.push(Vec2::new(u, v));
    }
    pts.dedup_by(|a, b| a.dist(*b) <= 1e-7);
    if pts.len() > 1 && pts.first().zip(pts.last()).is_some_and(|(f, l)| f.dist(*l) <= 1e-7) {
        pts.pop();
    }
    Ok(pts)
}

/// The `holes` a sheet's slits led in to (each its corners), in `frame`'s coordinates.
fn rings(frame: &Frame, holes: &[Vec<[f64; 3]>]) -> Result<Vec<Loop2>> {
    holes.iter().map(|ring| Ok(Loop2::polygon(&distinct_corners(frame, ring)?))).collect()
}

/// The `holes` (each its corners) the slits in `sheet`'s outline led in to that are kept, in its
/// frame, and how many are filled over, as was asked of all its holes ([`Asked`]).
fn slot_holes(sheet: &Sheet, holes: &[Vec<[f64; 3]>]) -> Result<(Vec<Loop2>, usize)> {
    Ok(sheet.asked.kept(rings(&frame_of(&sheet.frame), holes)?))
}

/// What [`split_at_steps`] did.
struct Split {
    /// The pieces of each sheet cut, as ranges of the sheets built, in order.
    groups: Vec<Range<usize>>,
    /// (piece, pair): the wall runs beside another piece of that sheet, not this one.
    apart: HashSet<(usize, usize)>,
    /// (pair, face, wall): the walls sharing a face next to a pair whose sheet was cut, each to be
    /// joined to the pieces beside it.
    walls: Vec<(usize, usize, usize)>,
}

impl Split {
    /// Whether sheet `n` of the sheets built is a piece of one that was cut.
    fn is_piece(&self, n: usize) -> bool {
        self.groups.iter().any(|g| g.contains(&n))
    }
}

/// Whether a joint would carry a side of flat pair `i`'s sheet (its `corners` before any joint)
/// past a cut of `step`, or off one it lies on: a rib elsewhere on the floor whose foot stands
/// across the cut. The pieces either side then hold only part of the notch it leaves, and neither
/// closes it.
fn moved_past_a_cut(
    q: &Query,
    pairs: &[Pair],
    on: &HashMap<usize, Vec<usize>>,
    i: usize,
    corners: &[[f64; 3]],
    step: &Steps,
    matching: f64,
) -> Result<bool> {
    let Some(p) = pairs.get(i) else { return Ok(false) };
    let place = |at: [f64; 3]| distance_along(at, step.point, step.along);
    for f in p.faces {
        let solid = face_edges(q, f).into_iter().filter_map(|e| {
            let g = q.edge_faces(e).into_iter().find(|g| *g != f)?;
            let [t0, t1] = q.edge_interval(e)?;
            Some((g, [array(q.edge_at(e, t0)?.0), array(q.edge_at(e, t1)?.0)]))
        });
        // The sharp edge behind a bridged root fillet is an edge of the sheet as those are.
        let sharp = p.bridged.iter().filter_map(|be| Some((be.other(f)?, be.ends)));
        for (g, [p0, p1]) in solid.chain(sharp) {
            let Some(walls) = on.get(&g) else { continue };
            let seen = match (ms::onto_plane(&p.mid, p0), ms::onto_plane(&p.mid, p1)) {
                (Ok(s0), Ok(s1)) => [s0, s1],
                (Err(e), _) | (_, Err(e)) if stops(&e) => return Err(ops_error("an edge seen on a halfway plane", e)),
                _ => continue,
            };
            let sides = sides_on(corners, seen, matching)?;
            if sides.is_empty() {
                continue;
            }
            for wall in walls.iter().filter(|w| **w != i).filter_map(|w| pairs.get(*w)) {
                let line = match planes_meeting(&p.mid, &wall.mid) {
                    Ok(Some(line)) => line,
                    Err(e) if stops(&e) => return Err(ops_error("where a sheet meets the walls beside it", e)),
                    Ok(None) | Err(_) => continue,
                };
                for k in &sides {
                    let ends = [corners.get(*k), corners.get(*k + 1).or_else(|| corners.first())];
                    for at in ends.into_iter().flatten() {
                        let to = nearest_on_line(*at, line.point, line.direction);
                        if cut_in_the_way(place(*at), place(to), &step.cuts, matching) {
                            return Ok(true);
                        }
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Each straight flat sheet beside a step ([`steps_beside`]) cut across where the walls' lines
/// change, so that each piece's side is moved onto the line of the wall beside it
/// ([`join_flat`]); [`merge_pieces`] makes them one sheet again. The first piece holds the
/// sheet's holes and notes. A sheet stays uncut when its pair is one of `whole`, when a cut stands
/// in the way of another joint ([`moved_past_a_cut`]), or when the kernel refuses to cut it.
fn split_at_steps(q: &Query, pairs: &[Pair], built: &mut Vec<(usize, Sheet)>, whole: &HashSet<usize>, matching: f64, size: f64) -> Result<Split> {
    let mut split = Split { groups: Vec::new(), apart: HashSet::new(), walls: Vec::new() };
    let mut out: Vec<(usize, Sheet)> = Vec::with_capacity(built.len());
    let mut steps: HashMap<usize, Vec<Steps>> = HashMap::new();
    // The flat pairs each face is in.
    let mut on: HashMap<usize, Vec<usize>> = HashMap::new();
    for (w, wall) in pairs.iter().enumerate().filter(|(_, wall)| wall.round.is_none()) {
        for f in wall.faces {
            on.entry(f).or_default().push(w);
        }
    }
    'sheets: for (i, sheet) in std::mem::take(built) {
        if sheet.curved || whole.contains(&i) {
            out.push((i, sheet));
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(slot) = steps.entry(i) {
            slot.insert(steps_beside(q, pairs, &on, i, matching)?);
        }
        let beside = steps.get(&i).map_or(&[][..], Vec::as_slice);
        if beside.is_empty() {
            out.push((i, sheet));
            continue;
        }
        for step in beside {
            if moved_past_a_cut(q, pairs, &on, i, &sheet.corners, step, matching)? {
                out.push((i, sheet));
                continue 'sheets;
            }
        }
        let frame = frame_of(&sheet.frame);
        let read = |at: [f64; 3]| -> Result<Vec2> {
            let [u, v] = ms::in_frame(&frame, at).map_err(ops_err("a sheet's corner"))?;
            Ok(Vec2::new(u, v))
        };
        let corners: Vec<Vec2> = sheet.corners.iter().map(|c| read(*c)).collect::<Result<_>>()?;
        let mut pieces = vec![Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }];
        // Farther than any corner of the sheet from a cut through it.
        let far = 4.0 * size + 1.0;
        for step in beside {
            let strips = cut_strips(read(step.point)?, read(ahead(step.point, step.along))?, &step.cuts, far);
            if strips.is_empty() {
                continue;
            }
            let mut cut = Vec::new();
            for piece in &pieces {
                for strip in &strips {
                    match planar_regions_boolean(std::slice::from_ref(piece), std::slice::from_ref(strip), BoolOp::Intersect, 1e-7) {
                        Ok(parts) => cut.extend(parts),
                        Err(e @ KernelError::Stopped(_)) => return Err(DocError::Kernel(e)),
                        Err(_) => {
                            out.push((i, sheet));
                            continue 'sheets;
                        }
                    }
                }
            }
            pieces = cut;
        }
        if pieces.len() < 2 {
            out.push((i, sheet));
            continue;
        }
        let start = out.len();
        for (k, piece) in pieces.into_iter().enumerate() {
            let mut part = sheet.clone();
            part.corners = piece
                .outer
                .segs
                .iter()
                .map(|s| ms::from_frame(&frame, [s.start().x, s.start().y]).map_err(ops_err("a sheet's corner")))
                .collect::<Result<_>>()?;
            part.outline = piece.outer;
            if k > 0 {
                part.holes.clear();
                part.notes.clear();
                part.asked.filled = 0;
            }
            for step in beside {
                let piece = span_on_line(&part.corners, step.point, step.along);
                let runs = |span: [f64; 2]| piece.is_some_and(|piece| spans_overlap(span, piece, matching));
                for (w, _) in &step.walls {
                    if !step.walls.iter().any(|(x, span)| x == w && runs(*span)) {
                        split.apart.insert((out.len(), *w));
                    }
                }
            }
            out.push((i, part));
        }
        split.groups.push(start..out.len());
        for (w, face) in beside.iter().flat_map(|step| step.walls.iter().map(|(w, _)| (*w, step.face))) {
            if !split.walls.contains(&(i, face, w)) {
                split.walls.push((i, face, w));
            }
        }
    }
    *built = out;
    Ok(split)
}

/// Said of a sheet [`merge_pieces`] made whole under a wall that starts at its edge and stops
/// inside it ([`report_chosen`] tells the user).
const RUNS_UNDER: &str = "it runs on under a wall that starts at its edge and stops inside it";

/// The pieces of each sheet [`split_at_steps`] cut, as the joints left them, made one sheet again
/// ([`one_sheet`]). The pairs whose pieces could not be, for whatever refusal, are given back,
/// their pieces left as they are; only work that was stopped ([`stopped`]) is an error.
fn merge_pieces(built: &mut Vec<(usize, Sheet)>, groups: Vec<Range<usize>>) -> Result<Vec<usize>> {
    let mut refused = Vec::new();
    // Last first, so that the ranges before stay where they are.
    for group in groups.into_iter().rev() {
        let Some(pieces) = built.get(group.clone()) else { continue };
        match one_sheet(pieces) {
            Ok(Some(merged)) => {
                built.splice(group, merged);
            }
            Ok(None) => {}
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => refused.extend(pieces.first().map(|(i, _)| *i)),
        }
    }
    Ok(refused)
}

/// The `pieces` of one sheet as one (one per region, should they have come apart), with all their
/// holes and notes; `None` when the joints left nothing of any. A rib that starts at the wall and
/// stops inside the floor leaves a slit in its piece's outline, both sides of its foot on one
/// line. A slit has no area, so its loop has no way round for the union to read: the sheet is
/// made without it, as [`surface_bodies`] builds every sheet, and says so ([`RUNS_UNDER`]). A slot
/// the slit leads in to is a hole, and so is a gap the pieces close between them: each kept or
/// filled over as was asked of every hole ([`Asked`]).
fn one_sheet(pieces: &[(usize, Sheet)]) -> Result<Option<Vec<(usize, Sheet)>>> {
    let Some((i, mut whole)) = pieces.iter().find(|(_, s)| !s.collapsed).cloned() else { return Ok(None) };
    let frame = frame_of(&whole.frame);
    let mut regions = Vec::new();
    whole.holes.clear();
    whole.notes.clear();
    whole.stood = pieces.iter().any(|(_, s)| s.stood);
    // Moved in parts, a piece has other sides than the sheet it was cut from.
    if whole.stood {
        whole.sides = None;
    }
    whole.asked.filled = 0;
    let mut filled = 0;
    for (_, s) in pieces {
        whole.holes.extend(s.holes.iter().cloned());
        if s.collapsed {
            continue;
        }
        // (its note comes with the piece's others)
        whole.asked.filled += s.asked.filled;
        for note in &s.notes {
            say(&mut whole, note.clone());
        }
        let open = ms::whole_outline(&s.corners).map_err(ops_err("a slit in a sheet's outline"))?;
        if let Some(open) = &open {
            say(&mut whole, RUNS_UNDER.to_string());
            let (kept, not) = slot_holes(s, &open.holes)?;
            whole.holes.extend(kept);
            filled += not;
        }
        // A joint that closed a side left its two corners in one place: no edge for the union.
        let corners = distinct_corners(&frame, open.as_ref().map_or(&s.corners, |open| &open.outline))?;
        if corners.len() < 3 {
            continue;
        }
        regions.push(Region2 { outer: Loop2::polygon(&corners).ccw(), holes: Vec::new() });
    }
    say_filled(&mut whole, filled);
    let what = |why: String| DocError::Invalid(format!("midsurface: joining the pieces of the sheet of faces {:?}: {why}", whole.faces));
    let Some((head, rest)) = regions.split_first() else { return Err(what("no piece has an outline".into())) };
    let union = planar_regions_boolean(std::slice::from_ref(head), rest, BoolOp::Union, 1e-7).map_err(|e| stop_or(e, |e| what(e.to_string())))?;
    let mut merged = Vec::with_capacity(union.len());
    for region in union {
        let mut sheet = whole.clone();
        sheet.corners = region
            .outer
            .segs
            .iter()
            .map(|s| ms::from_frame(&frame, [s.start().x, s.start().y]).map_err(ops_err("a sheet's corner")))
            .collect::<Result<_>>()?;
        sheet.outline = region.outer;
        let (kept, filled) = sheet.asked.kept(region.holes);
        sheet.holes.extend(kept);
        say_filled(&mut sheet, filled);
        merged.push((i, sheet));
    }
    Ok(Some(merged))
}

/// Where a flat pair's wall meets another flat wall along a straight edge of the solid, or along
/// the sharp edge behind a bridged root fillet ([`Standing::contacts`]).
struct WallContact {
    /// The other wall's pair (an index into the pairs built).
    wall: usize,
    /// The line their halfway planes meet in.
    line: Line,
    /// The edge ([`Standing::edges_of`]), the other wall's face beside it, and its ends.
    edge: usize,
    face: usize,
    ends: [[f64; 3]; 2],
    /// The edge seen on this pair's halfway plane, and its direction there.
    seen: [[f64; 3]; 2],
    along: [f64; 3],
}

/// The two ends of edge `e`, when the kernel reads its curve as a straight line
/// ([`edge_line`]: a line, or a spline all of whose control points lie on one); work that was
/// stopped stops.
fn straight_ends(body: &Body, q: &Query, e: usize) -> Result<Option<[[f64; 3]; 2]>> {
    match edge_line(body, e) {
        Ok(_) => {}
        Err(e @ KernelError::Stopped(_)) => return Err(DocError::Kernel(e)),
        Err(_) => return Ok(None),
    }
    let at = |t: f64| q.edge_at(e, t).map(|(p, _)| array(p));
    Ok(q.edge_interval(e).and_then(|[t0, t1]| Some([at(t0)?, at(t1)?])))
}

/// An edge's `ends` seen on pair `on`'s halfway plane: `None` where they are not (a refusal);
/// work that was stopped stops.
fn seen_on(on: &Pair, ends: [[f64; 3]; 2]) -> Result<Option<[[f64; 3]; 2]>> {
    match (ms::onto_plane(&on.mid, ends[0]), ms::onto_plane(&on.mid, ends[1])) {
        (Ok(a), Ok(b)) => Ok(Some([a, b])),
        (Err(e), _) | (_, Err(e)) if stops(&e) => Err(ops_error("an edge seen on a halfway plane", e)),
        _ => Ok(None),
    }
}

/// The sides of flat sheets that lie on another wall along part of their length only: a wall that
/// runs past the plate it stands on, its underside level with the plate; one that ends on a lower
/// wall; one across a slot. No solid edge holds such a side whole, so no joint would move it.
/// [`Standing::sheet`] moves each part that lies on another wall onto their joint's line, and the
/// outline steps to it from the rest, which stays, where the other wall's sheet ends
/// ([`Standing::step_at`]), so that the two sheets' edges are one length. Both faces of a
/// wall are read: a part is where either stands on the other wall.
struct Standing<'a> {
    body: &'a Body,
    q: &'a Query<'a>,
    pairs: &'a [Pair],
    /// The pairs each face is in, and the flat sheets of each pair, as [`join_flat`] reads them.
    pairs_of: &'a [Vec<usize>],
    sheets_of: &'a [Vec<usize>],
    /// The faces each face borders on the solid's edges.
    borders: &'a [Vec<usize>],
    /// The sharp edges behind the bridged root fillets: a wall with such a fillet at its foot
    /// stands on the plate along them, and no edge of the solid joins the two.
    bridged: &'a [&'a BridgedEdge],
    /// The sheets' corners before any joint and any part moved, and the sheets with curved edges as
    /// they were then.
    original: &'a [Vec<[f64; 3]>],
    curved: &'a HashMap<usize, Outline>,
    split: &'a Split,
    tol: f64,
    matching: f64,
    /// The sides moved onto a joint's line: (sheet, side).
    on: HashSet<(usize, usize)>,
    /// The sides that lie on another wall in part and were left whole: (pair, other pair, sheet,
    /// side), and why.
    left: Vec<((usize, usize, usize, usize), &'static str)>,
}

/// What is read of a side to be stepped, or why it stays whole.
type OrWhy<T> = std::result::Result<T, &'static str>;

impl Standing<'_> {
    /// Every flat sheet's sides moved in parts ([`Standing`]). The sheets `built` get the new
    /// outlines, and `cut` (their corners before any joint, as `original`) the same corners where
    /// they were cut on the side, so that [`join_flat`] matches each part to its edge as it does
    /// any side.
    fn all(&mut self, cut: &mut [Vec<[f64; 3]>], built: &mut [(usize, Sheet)]) -> Result<()> {
        let sheets_of = self.sheets_of;
        let mut contacts = Vec::with_capacity(sheets_of.len());
        for (i, sheets) in sheets_of.iter().enumerate() {
            contacts.push(if sheets.is_empty() { Vec::new() } else { self.contacts(i)? });
        }
        for (i, contacts) in contacts.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
            for n in sheets_of.get(i).into_iter().flatten().copied() {
                if let (Some(before), Some((_, sheet))) = (cut.get_mut(n), built.get_mut(n)) {
                    self.sheet([i, n], contacts, before, sheet)?;
                }
            }
        }
        Ok(())
    }

    /// The edges of face `f`, each with the face across it: the solid's, by their index there, then
    /// the sharp edges behind the bridged root fillets that `f` ends on, numbered after them all.
    fn edges_of(&self, f: usize) -> Vec<(usize, usize)> {
        let across = |e: usize| Some((e, self.q.edge_faces(e).iter().copied().find(|g| *g != f)?));
        let sharp = self.bridged.iter().enumerate().filter_map(|(k, be)| Some((self.body.edge_count() + k, be.other(f)?)));
        face_edges(self.q, f).into_iter().filter_map(across).chain(sharp).collect()
    }

    /// The two ends of `edge` between `faces` ([`Standing::edges_of`]), when it is straight: a solid
    /// edge that stops where a bridged root fillet starts runs on to the sharp corner behind it, as
    /// the sheets beside it do.
    fn ends_of(&self, edge: usize, faces: [usize; 2]) -> Result<Option<[[f64; 3]; 2]>> {
        match edge.checked_sub(self.body.edge_count()) {
            Some(k) => Ok(self.bridged.get(k).map(|be| be.ends)),
            None => Ok(straight_ends(self.body, self.q, edge)?.map(|ends| carried_on(self.bridged, faces, ends, self.matching))),
        }
    }

    /// Whether `edge` between `faces` ([`Standing::edges_of`]), straight or not, ends at `at`.
    fn ends_at(&self, edge: usize, faces: [usize; 2], at: [f64; 3]) -> bool {
        let ends = match edge.checked_sub(self.body.edge_count()) {
            Some(k) => self.bridged.get(k).map(|be| be.ends),
            None => self.q.edge_interval(edge).and_then(|[t0, t1]| {
                let ends = [array(self.q.edge_at(edge, t0)?.0), array(self.q.edge_at(edge, t1)?.0)];
                Some(carried_on(self.bridged, faces, ends, self.matching))
            }),
        };
        ends.is_some_and(|ends| ends.iter().any(|end| near(*end, at, self.matching)))
    }

    /// The straight edges flat pair `i`'s faces share with other flat walls, once for each pair
    /// holding the face across whose sheet has a side along the edge: a wall that steps in
    /// thickness on its far side is two pairs with one face, on two lines, and a sheet cut there
    /// ([`split_at_steps`]) has a piece beside each ([`Standing::sheet`] takes each piece's own). A
    /// face can run on past its pair's sheet (the top of a block that is thin over a pocket alone):
    /// where no sheet runs along the edge there is none to be joined to, and the edge is no
    /// contact. Nor is one between walls whose halfway planes meet in no line.
    fn contacts(&self, i: usize) -> Result<Vec<WallContact>> {
        let mut out = Vec::new();
        let Some(p) = self.pairs.get(i).filter(|p| p.round.is_none()) else { return Ok(out) };
        for f in p.faces {
            for (edge, face) in self.edges_of(f) {
                let holding: Vec<(usize, &Pair)> = self
                    .pairs_of
                    .get(face)
                    .into_iter()
                    .flatten()
                    .filter(|w| **w != i)
                    .filter_map(|w| Some((*w, self.pairs.get(*w)?)))
                    .filter(|(_, wall)| wall.round.is_none() && !wall.faces.iter().any(|g| p.faces.contains(g)))
                    .collect();
                if holding.is_empty() {
                    continue;
                }
                let Some(ends) = self.ends_of(edge, [f, face])? else { continue };
                let Some(seen) = seen_on(p, ends)? else { continue };
                let Some(along) = direction_between(seen[0], seen[1]) else { continue };
                for (wall, theirs) in holding {
                    if !self.runs_along(wall, theirs, ends)? {
                        continue;
                    }
                    let line = match planes_meeting(&p.mid, &theirs.mid) {
                        Ok(Some(line)) => line,
                        Err(e) if stops(&e) => return Err(ops_error(format_args!("joint of pairs {i} and {wall}"), e)),
                        Ok(None) | Err(_) => continue,
                    };
                    out.push(WallContact { wall, line, edge, face, ends, seen, along });
                }
            }
        }
        Ok(out)
    }

    /// The corners of sheet `n` before any joint, and its straight sides that lie along `seen` (an edge
    /// seen on its halfway plane). A curved edge lies along none, though its two ends may.
    fn beside(&self, n: usize, seen: [[f64; 3]; 2]) -> Result<Option<(&[[f64; 3]], Vec<usize>)>> {
        let round = self.curved.get(&n);
        let Some(corners) = round.map(|r| &r.corners).or_else(|| self.original.get(n)) else { return Ok(None) };
        let mut sides = sides_on(corners, seen, self.matching)?;
        sides.retain(|k| round.is_none_or(|r| r.curves.iter().all(|c| c.side != *k)));
        Ok(Some((corners.as_slice(), sides)))
    }

    /// Whether a sheet of pair `w` (`wall`) has a side along the edge with these `ends`.
    fn runs_along(&self, w: usize, wall: &Pair, ends: [[f64; 3]; 2]) -> Result<bool> {
        let Some(seen) = seen_on(wall, ends)? else { return Ok(false) };
        for n in self.sheets_of.get(w).into_iter().flatten() {
            if self.beside(*n, seen)?.is_some_and(|(_, sides)| !sides.is_empty()) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The flat pair whose halfway plane the sheets on face `from` are moved to along its `edge`
    /// ([`Standing::edges_of`]) with face `face`, as [`join_flat`] moves them: of the pairs holding
    /// `face`, those whose sheet runs along the edge, or all where none does; the last, whose move is
    /// the one that stays. None where `face` only closes the wall there ([`only_closes`]).
    fn wall_across(&self, edge: usize, [from, face]: [usize; 2]) -> Result<Option<&Pair>> {
        let ends = self.ends_of(edge, [from, face])?;
        let mut found: Option<(bool, &Pair)> = None;
        for w in self.pairs_of.get(face).into_iter().flatten().copied() {
            let Some(wall) = self.pairs.get(w).filter(|wall| wall.round.is_none()) else { continue };
            let along = match ends {
                Some(ends) => self.runs_along(w, wall, ends)?,
                None => false,
            };
            if along || found.is_none_or(|(along, _)| !along) {
                found = Some((along, wall));
            }
        }
        if let (Some((false, _)), Some(ends)) = (found, ends)
            && edge < self.body.edge_count()
        {
            for i in self.pairs_of.get(from).into_iter().flatten().copied() {
                let Some(p) = self.pairs.get(i).filter(|p| p.round.is_none() && closes(self.borders, face, p)) else { continue };
                if self.runs_along(i, p, ends)? {
                    let holding = self.pairs_of.get(face).map_or(&[][..], Vec::as_slice);
                    if only_closes(self.q, self.pairs, holding, [edge, face], [self.tol, self.matching]) {
                        return Ok(None);
                    }
                    break;
                }
            }
        }
        Ok(found.map(|(_, wall)| wall))
    }

    /// The edge the sheet beside `contact` ends on at the contact's end `end`, the face of that sheet's
    /// pair on it, and the face across. Of the sheets on the contact's face with a side along the
    /// contact, the one that reaches nearest to that end, and of its edges the one the next side
    /// round lies on: the contact's face can run on past it (the top of a plate over a wall that hangs
    /// under part of its end). Of several such edges, one that holds the side end for end, then one with
    /// a wall across, then the last, as [`join_flat`] moves the side. `None` where no edge is read there,
    /// as where that side is curved (a plate's rounded corner).
    /// With them, where the face across does not close that sheet's wall (a round or a chamfer along one
    /// edge of a plate's end): the plane through that side, square to the sheet, as nothing moves it.
    fn end_beside(&self, contact: &WallContact, end: usize) -> Result<Option<(usize, [usize; 2], Option<OutwardPlane>)>> {
        // How far the sheet ends from the contact's end, the sheet, its next side, and its pair.
        let mut nearest: Option<(f64, usize, usize, &Pair)> = None;
        for w in self.pairs_of.get(contact.face).into_iter().flatten().copied() {
            let Some(wall) = self.pairs.get(w).filter(|wall| wall.round.is_none()) else { continue };
            let Some(seen) = seen_on(wall, contact.ends)? else { continue };
            let (Some(along), Some(at)) = (direction_between(seen[0], seen[1]), seen.get(end)) else { continue };
            for n in self.sheets_of.get(w).into_iter().flatten().copied() {
                let Some((before, sides)) = self.beside(n, seen)? else { continue };
                let count = before.len();
                for k in sides {
                    let (last, next) = (if k == 0 { count.saturating_sub(1) } else { k - 1 }, if k + 1 >= count { 0 } else { k + 1 });
                    for (corner, side) in [(k, last), (next, next)] {
                        let Some(corner) = before.get(corner) else { continue };
                        let off = distance_along(*corner, *at, along).abs();
                        if nearest.is_none_or(|(least, ..)| off < least) {
                            nearest = Some((off, n, side, wall));
                        }
                    }
                }
            }
        }
        let Some((_, n, side, wall)) = nearest else { return Ok(None) };
        let Some(before) = self.curved.get(&n).map(|r| &r.corners).or_else(|| self.original.get(n)) else { return Ok(None) };
        let (Some(a), Some(b)) = (before.get(side), before.get(side + 1).or_else(|| before.first())) else { return Ok(None) };
        let mut found: Option<((bool, bool), (usize, [usize; 2]))> = None;
        for from in wall.faces {
            for (edge, face) in self.edges_of(from).into_iter().filter(|(e, _)| *e != contact.edge) {
                let Some(ends) = self.ends_of(edge, [from, face])? else { continue };
                let Some(seen) = seen_on(wall, ends)? else { continue };
                if !self.beside(n, seen)?.is_some_and(|(_, sides)| sides.contains(&side)) {
                    continue;
                }
                let is = |c: [f64; 3], d: [f64; 3]| near(*a, c, self.matching) && near(*b, d, self.matching);
                let whole = is(seen[0], seen[1]) || is(seen[1], seen[0]);
                let rank = (whole, self.wall_across(edge, [from, face])?.is_some());
                if found.is_none_or(|(best, (last, _))| (rank, edge) > (best, last)) {
                    found = Some((rank, (edge, [from, face])));
                }
            }
        }
        let Some((_, (edge, faces @ [_, face]))) = found else { return Ok(None) };
        let closed = closes(self.borders, face, wall) && planar_face(self.body, self.q, face, self.tol).is_some();
        let own = direction_between(*a, *b).filter(|_| !closed).map(|side| OutwardPlane { point: *a, outward: cross(side, wall.mid.outward) });
        Ok(Some((edge, faces, own)))
    }

    /// The line flat pair `p`'s outline steps along at end `end` of its `contact`, where the other
    /// wall's sheet ends ([`Standing::end_beside`]; where that is not read, at the edge the contact
    /// ends on), and where it crosses the contact's line. Where the face there closes the
    /// other wall (a plate's end, the top of a lower wall), the sheet ends on that face: the step runs
    /// where the face meets `p`'s halfway plane. Where the face is another wall's, the sheet ends on the
    /// line the two walls' halfway planes meet in: the step runs square to the joint from the point the
    /// three halfway planes meet in, not along that wall's plane, which at a shallow bend comes
    /// back over the other wall a long way before it reaches the side. Where the face neither closes the
    /// wall nor is another's (a round or a chamfer under a plate's end), the sheet ends on its own side
    /// there, and the step runs square to the joint from where that side meets it.
    fn step_at(&self, p: &Pair, contact: &WallContact, end: usize) -> Result<OrWhy<(Line, [f64; 3])>> {
        let q = self.q;
        let (next, [from, beside], own) = if let Some(at) = self.end_beside(contact, end)? {
            at
        } else {
            let Some(at) = contact.ends.get(end).copied() else { return Ok(Err(NO_STEP)) };
            let mut others = self.edges_of(contact.face).into_iter().filter(|(e, _)| *e != contact.edge);
            let Some((next, beside)) = others.find(|(e, g)| self.ends_at(*e, [contact.face, *g], at)) else { return Ok(Err(NO_STEP)) };
            (next, [contact.face, beside], None)
        };
        let what = |e| ops_error(format_args!("where face {beside} ends the joint of the sheet of faces {:?}", p.faces), e);
        let Line { point, direction } = contact.line;
        // Where the other sheet ends, and what is said where no place on the joint is that; the step
        // runs along a face closing the wall, else square to the joint.
        let (plane, square, none) = if let Some(wall) = self.wall_across(next, [from, beside])? {
            (wall.mid, true, PART_ENDS_SLIGHT)
        } else if let Some(own) = own {
            (own, true, NO_STEP)
        } else {
            let Some((plane, out)) = planar_face(self.body, q, beside, self.tol) else { return Ok(Err(PART_ENDS_CURVED)) };
            (OutwardPlane { point: array(plane.origin), outward: array(out) }, false, NO_STEP)
        };
        let far = match along_axis_to_plane(&plane, point, direction) {
            Ok(Some(far)) => point_on_line(point, direction, far),
            Err(e) if stops(&e) => return Err(what(e)),
            Ok(None) | Err(_) => return Ok(Err(none)),
        };
        let plane = if square { OutwardPlane { point: far, outward: direction } } else { plane };
        match planes_meeting(&p.mid, &plane) {
            Err(e) if stops(&e) => Err(what(e)),
            met => Ok(met.ok().flatten().map(|line| (line, far)).ok_or(NO_STEP)),
        }
    }

    /// What the `parts` of the side with these `ends` (each with its contact, an index into
    /// `contacts`) are moved onto, in order along it, or why the side stays whole: a step has no line,
    /// or two parts that touch go to different ones. Where several parts end at one place, on sheets
    /// that end at different ones (a wall hangs under one half of the plate's end and not the other),
    /// the side steps where the farthest of them does: beside each it lies on that one's line as far
    /// as it goes, so the farther one is joined to it all along.
    fn moves(&self, p: &Pair, ends: [[f64; 3]; 2], parts: &[(Part, usize)], contacts: &[WallContact]) -> Result<OrWhy<Vec<ms::Contact>>> {
        let [origin, stop] = ends;
        let Some(along) = direction_between(origin, stop) else { return Ok(Err(NO_STEP)) };
        let on: Vec<(Part, &WallContact)> = parts.iter().filter_map(|(part, c)| Some((*part, contacts.get(*c)?))).collect();
        let lines: Vec<(Part, [f64; 3])> =
            on.iter().map(|(part, contact)| (*part, offset_from_line(contact.line.point, origin, contact.along))).collect();
        let Some(joined) = joined_parts(&lines, self.matching) else { return Ok(Err(PARTS_ON_TWO_LINES)) };
        let mut out = Vec::with_capacity(joined.len());
        for run in joined {
            let (Some((first, from)), Some((last, _))) = (on.get(run.first), on.get(run.last)) else { return Ok(Err(NO_STEP)) };
            let mut steps = [None, None];
            for (slot, (extreme, starts)) in steps.iter_mut().zip([(first, true), (last, false)]) {
                // How far out the part goes at this end, and which of its edge's ends that is.
                let at_end = |part: &Part| if starts { (-part.span[0], part.ends[0]) } else { (part.span[1], part.ends[1]) };
                let (reach, Some(_)) = at_end(extreme) else { continue };
                // The step farthest out so far, and how far that is.
                let mut best: Option<(f64, Line)> = None;
                let mut why = NO_STEP;
                for (part, contact) in &on {
                    let (its, Some(end)) = at_end(part) else { continue };
                    if (its - reach).abs() > self.matching {
                        continue;
                    }
                    match self.step_at(p, contact, end)? {
                        Ok((line, at)) => {
                            let place = distance_along(at, origin, along);
                            let out = if starts { -place } else { place };
                            if best.is_none_or(|(most, _)| out > most) {
                                best = Some((out, line));
                            }
                        }
                        Err(no) => why = no,
                    }
                }
                let Some((_, line)) = best else { return Ok(Err(why)) };
                *slot = Some(line);
            }
            out.push(ms::Contact { line: from.line, ends: steps });
        }
        Ok(Ok(out))
    }

    /// Sheet `n` of pair `i` (`sheet`, its corners `before` any joint): each side that lies on
    /// other walls in part (`contacts`) moved in parts. Of the walls along one edge the sheet goes
    /// to the first that does not run beside another piece of it: a sheet left uncut, or whose
    /// piece runs along two of them, has one line there. A side that lies within one edge whole is
    /// [`join_flat`]'s. One that cannot be moved in parts stays whole, in [`Standing::left`].
    ///
    /// A straight side of a sheet with curved edges is moved so too, and every curved edge stays where
    /// it is: a part of the side may end anywhere along it, but not at a corner it shares with a curved
    /// edge, which would have to slide along the curve. Such a side stays whole ([`CURVED_BESIDE`]).
    fn sheet(&mut self, [i, n]: [usize; 2], contacts: &[WallContact], before: &mut Vec<[f64; 3]>, sheet: &mut Sheet) -> Result<()> {
        let Some(p) = self.pairs.get(i) else { return Ok(()) };
        // The parts of each side on another wall, each with its contact.
        let mut on_side: Vec<Vec<(Part, usize)>> = vec![Vec::new(); before.len()];
        // An edge's contacts follow one another ([`Standing::contacts`]).
        let mut taken = None;
        for (c, contact) in contacts.iter().enumerate().filter(|(_, c)| !self.split.apart.contains(&(n, c.wall))) {
            if taken.replace(contact.edge) == Some(contact.edge) {
                continue;
            }
            let line = Line { point: contact.seen[0], direction: contact.along };
            let sides = match ms::sides_along(before, &Along::Line(line), self.matching) {
                Ok(sides) => sides,
                Err(e) if stops(&e) => return Err(ops_error("which sides of a sheet lie along an edge", e)),
                Err(_) => continue,
            };
            for k in sides.into_iter().filter(|k| sheet.straight(*k)) {
                let (Some(a), Some(b)) = (before.get(k), before.get(k + 1).or_else(|| before.first())) else { continue };
                if let (Some(part), Some(slot)) = (part_of_side([*a, *b], contact.seen, self.matching), on_side.get_mut(k)) {
                    slot.push((part, c));
                }
            }
        }
        // The last side first: the corners put into one leave the sides before it their places.
        let (mut on, mut left): (Vec<usize>, Vec<(usize, usize, &'static str)>) = (Vec::new(), Vec::new());
        for (k, parts) in on_side.iter().enumerate().rev() {
            if parts.is_empty() || parts.iter().any(|(part, _)| part.is_whole()) {
                continue;
            }
            let (Some(a), Some(b)) = (before.get(k).copied(), before.get(k + 1).or_else(|| before.first()).copied()) else { continue };
            let made = match self.moves(p, [a, b], parts, contacts)? {
                Err(why) => Err(why),
                Ok(moves) => match step_side_beside(&sheet.corners, &sheet.curves(), k, &moves) {
                    Err(e) if stops(&e) => return Err(ops_error(format_args!("stepping an edge of the sheet of faces {:?}", p.faces), e)),
                    made => made.ok().flatten().ok_or_else(|| {
                        let last = if k == 0 { before.len().saturating_sub(1) } else { k - 1 };
                        let next = if k + 1 >= before.len() { 0 } else { k + 1 };
                        let runs_to = |end: usize| moves.iter().any(|m| m.ends.get(end).is_some_and(Option::is_none));
                        let round = (runs_to(0) && !sheet.straight(last)) || (runs_to(1) && !sheet.straight(next));
                        if round { CURVED_BESIDE } else { NO_STEP }
                    }),
                },
            };
            let made = match made {
                Ok(made) => made,
                Err(why) => {
                    left.extend(parts.iter().filter_map(|(_, c)| contacts.get(*c).map(|contact| (contact.wall, k, why))));
                    continue;
                }
            };
            let added = made.cuts.len();
            // Every part of the side, and the steps between them, come from the wall it came from.
            if let Some(sides) = &mut sheet.sides
                && let Some(from) = sides.get(k).copied()
            {
                sides.splice(k + 1..k + 1, std::iter::repeat_n(from, added));
            }
            for later in on.iter_mut().chain(left.iter_mut().map(|(_, side, _)| side)).filter(|side| **side > k) {
                *later += added;
            }
            on.extend(made.parts);
            if sheet.curved {
                cut_side(sheet, k, &made.cuts)?;
            }
            before.splice(k + 1..k + 1, made.cuts);
            sheet.corners = made.corners;
            sheet.stood = true;
        }
        self.on.extend(on.into_iter().map(|side| (n, side)));
        self.left.extend(left.into_iter().map(|(wall, side, why)| ((i, wall, n, side), why)));
        Ok(())
    }
}

/// Side `k` of `sheet`'s outline, a straight one, cut at `cuts` (points along it, in order): the
/// outline keeps its shape and a side for each of the sheet's corners.
fn cut_side(sheet: &mut Sheet, k: usize, cuts: &[[f64; 3]]) -> Result<()> {
    let frame = frame_of(&sheet.frame);
    let Some(Seg2::Line { a, b }) = sheet.outline.segs.get(k).copied() else { return Ok(()) };
    let mut at = vec![a];
    for cut in cuts {
        let [u, v] = ms::in_frame(&frame, *cut).map_err(ops_err("a sheet's corner"))?;
        at.push(Vec2::new(u, v));
    }
    let ends: Vec<Vec2> = at.iter().copied().skip(1).chain([b]).collect();
    sheet.outline.segs.splice(k..=k, at.into_iter().zip(ends).map(|(a, b)| Seg2::Line { a, b }));
    Ok(())
}

/// The edge midpoint already lies on one skin. Reflecting it across the halfway plane
/// (the bisector for a drafted pair) gives the point with the same planar coordinates on
/// the other skin. Test its exact trim, including holes and arcs, even for a sheet whose
/// curved outline cannot be moved. An unreadable projection cannot rule out a joint.
fn pair_reaches_edge(q: &Query, pair: &Pair, face: usize, middle: Vec3, matching: f64) -> bool {
    let Some(other) = pair.faces.iter().copied().find(|f| *f != face) else { return true };
    let Some(plane) = MirrorPlane::through(vec3(pair.mid.point), vec3(pair.mid.outward)) else { return true };
    let across = plane.reflect(middle);
    q.face_uv(other, across, matching).is_none() || q.face_contains(other, across, matching)
}

/// Whether face `f` borders both faces of pair `p` (`borders`: the faces each face borders).
fn closes(borders: &[Vec<usize>], f: usize, p: &Pair) -> bool {
    p.faces.iter().all(|x| borders.get(f).is_some_and(|b| b.contains(x)))
}

/// Whether at edge `e` face `f`, which closes the wall there, does no more, though the pairs
/// `holding` it have sheets: the edge is an outward one and none of them reaches it, as on a flush
/// underside that continues across a slot or beyond the plate (#40145). No sheet is joined to
/// theirs there ([`join_flat`]), nor steps along them ([`Standing::wall_across`]).
fn only_closes(q: &Query, pairs: &[Pair], holding: &[usize], [e, f]: [usize; 2], [tol, matching]: [f64; 2]) -> bool {
    q.sharp_edge_side(e, PARALLEL_ANGLE, tol) == Some(true)
        && q.edge_interval(e).and_then(|[a, b]| q.edge_at(e, a.midpoint(b))).is_some_and(|(middle, _)| {
            holding.iter().all(|i| pairs.get(*i).is_some_and(|p| p.is_flat() && !pair_reaches_edge(q, p, f, middle, matching)))
        })
}

/// The joints between flat walls, and the faces closing them: one rule for every side of a flat
/// sheet. A sheet's side lies along a solid edge between one of its pair's faces and a face
/// across (seen on its halfway plane, within the edge's ends; a side that is such an edge end
/// for end lies along that edge only, not along a longer one it is part of); its target is the line its
/// halfway plane meets the other wall's in, where the face across is another flat pair's (a
/// joint, at any angle), or the line it meets the face across in, where that face borders
/// both faces of the wall and has no sheet there (it closes the wall at a top, end or bevel).
/// Square to the halfway plane, such a face already holds the side, which stays as it is. Each
/// edge is matched against the sheets' corners as they were before any joint moved them (at a
/// corner where three walls meet, the first joint moves the corner the second's edge ends at);
/// the move is made on the corners as they are now, at the same place (a move keeps the number
/// of corners). A move the kernel does not make (it would fold the sheet, or a side beside it
/// has no length) waits until the others are made, as one may move the side's neighbour out of
/// the way (a corner two moves bring to one place, whichever comes first); tried again while any
/// is made, what is still not made leaves the side where it is, said why. A side moved onto a
/// second joint's line, off the first's, is not joined to the first, nor is one a move beside it
/// closed up to a point. Then a sheet not joined to
/// another is joined when a side of it lies on their line within the zone tolerance (a rib's
/// foot moved onto it on one floor pair's edge lies on the other floor pair's line too).
/// The pieces of a sheet cut at a step (`split`) are each joined to the walls beside them alone.
/// A side that lies on another wall along part of its length is first put in parts
/// ([`Standing`]), each then a side of its own.
/// In a `survey` a joint the kernel refuses is recorded and the others are made; in a build the
/// refusal is the error. Work that was stopped ([`stopped`]) is the error in both. `tol` is the
/// body's own tolerance, `matching` how near a side lies along an edge. Without `in_parts` no side is
/// moved in parts ([`Standing`]).
fn join_flat(
    body: &Body,
    q: &Query,
    pairs: &[Pair],
    built: &mut [(usize, Sheet)],
    split: &Split,
    [tol, matching]: [f64; 2],
    survey: bool,
    in_parts: bool,
) -> Result<FlatPass> {
    let mut original: Vec<Vec<[f64; 3]>> = built.iter().map(|(_, s)| s.corners.clone()).collect();
    let mut by_joint = vec![false; built.len()];
    let mut out = FlatJoining::default();
    // Read once: the pairs each face is in (in order), the flat sheets of each pair
    // (indices into `built`), and the faces each face borders on real B-rep edges.
    let faces = body.face_count();
    let mut pairs_of: Vec<Vec<usize>> = vec![Vec::new(); faces];
    for (i, p) in pairs.iter().enumerate() {
        for f in p.faces {
            if let Some(list) = pairs_of.get_mut(f).filter(|l| !l.contains(&i)) {
                list.push(i);
            }
        }
    }
    let mut sheets_of: Vec<Vec<usize>> = vec![Vec::new(); pairs.len()];
    for (n, (i, s)) in built.iter().enumerate() {
        if let Some(list) = sheets_of.get_mut(*i).filter(|_| s.body.is_none() && pairs.get(*i).is_some_and(|p| p.round.is_none())) {
            list.push(n);
        }
    }
    let mut borders: Vec<Vec<usize>> = vec![Vec::new(); faces];
    for e in 0..body.edge_count() {
        if let [fa, fb] = q.edge_faces(e).as_slice() {
            for (f, g) in [(*fa, *fb), (*fb, *fa)] {
                if let Some(list) = borders.get_mut(f).filter(|l| !l.contains(&g)) {
                    list.push(g);
                }
            }
        }
    }
    // The sharp edges behind the bridged root fillets, each once.
    let mut bridged: Vec<&BridgedEdge> = Vec::new();
    for be in pairs.iter().flat_map(|p| &p.bridged) {
        if !bridged.contains(&be) {
            bridged.push(be);
        }
    }
    let uncut = original.clone();
    let mut curved: HashMap<usize, Outline> = HashMap::new();
    for (n, (_, s)) in built.iter().enumerate().filter(|(_, (_, s))| s.curved && s.body.is_none()) {
        curved.insert(n, outline_of(s).map_err(ops_err("a sheet's outline"))?);
    }
    let mut standing = Standing {
        body,
        q,
        pairs,
        pairs_of: &pairs_of,
        sheets_of: &sheets_of,
        borders: &borders,
        bridged: &bridged,
        original: &uncut,
        curved: &curved,
        split,
        tol,
        matching,
        on: HashSet::new(),
        left: Vec::new(),
    };
    if in_parts {
        standing.all(&mut original, built)?;
    }
    let Standing { on: stands, left, .. } = standing;
    let mut short: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(left.len());
    for (side @ (owner, other, ..), why) in left {
        out.keep(owner, other, why);
        short.push(side);
    }
    // The corners the moves below start from: those of `original`, but for the parts of sides
    // that stand on another wall already.
    let start: Vec<Vec<[f64; 3]>> = built.iter().map(|(_, s)| s.corners.clone()).collect();
    // Every real two-face B-rep edge, followed by reconstructed sharp root-fillet edges (with no
    // edge of the body, so they join paired walls without acting as closing rim edges).
    let mut edges: Vec<([usize; 2], Option<(Vec3, Vec3)>, Option<usize>)> = (0..body.edge_count())
        .filter_map(|e| {
            let on = q.edge_faces(e);
            let [fa, fb] = on.as_slice() else { return None };
            let ends = q.edge_interval(e).and_then(|[t0, t1]| Some((q.edge_at(e, t0)?.0, q.edge_at(e, t1)?.0)));
            Some(([*fa, *fb], ends, Some(e)))
        })
        .collect();
    edges.extend(bridged.iter().map(|be| (be.faces, Some((vec3(be.ends[0]), vec3(be.ends[1]))), None)));
    // A real edge that stops where a bridged fillet starts runs on to the sharp corner, as the
    // sheets beside it now do: a side is matched against its whole length.
    for (on, ends, real) in &mut edges {
        let Some((p0, p1)) = ends.as_mut().filter(|_| real.is_some()) else { continue };
        let [s0, s1] = carried_on(&bridged, *on, [array(*p0), array(*p1)], matching);
        (*p0, *p1) = (vec3(s0), vec3(s1));
    }
    let none: &[usize] = &[];
    // Which sides of the sheets lie along each edge between two faces, read once on the corners
    // before any joint: (sheet, its sides). A side lies along an edge seen on its halfway plane
    // when it lies on that line within the edge's ends, whatever the angle the wall's faces end
    // at. A side that is an edge seen on the plane end for end (as every side is where the faces
    // closing the wall are square to it) lies along that edge alone, not along a longer edge it
    // is part of as well: square walls are joined on the edges they always were.
    let mut along_edges: Vec<Vec<(usize, Vec<(usize, bool)>)>> = vec![Vec::new(); edges.len()];
    // A sheet with curved edges is read through its straight ones: a rounded corner's chord lies
    // along nothing. One of three corners or more by its corners in `original`, cut where a side of
    // it was moved in parts; a disc or a half disc, which none was, by the halves of its curves.
    let mut with_curves = curved;
    with_curves.retain(|n, _| original.get(*n).is_some_and(|corners| corners.len() < 3));
    let mut direct: HashMap<(usize, usize), bool> = HashMap::new();
    // A plate crossing the wall at a slant can reach farther on one skin at one end,
    // farther on the other at the other end. Keep the two contacts in the sheet's frame.
    let mut contacts: Vec<Vec<(usize, usize, Seg2)>> = vec![Vec::new(); built.len()];
    for (at, (([fa, fb], ends, real), slot)) in edges.iter().zip(&mut along_edges).enumerate() {
        let Some((p0, p1)) = *ends else { continue };
        let mut holding: Vec<usize> = Vec::new();
        for i in [*fa, *fb].iter().flat_map(|f| pairs_of.get(*f).map_or(none, Vec::as_slice)) {
            if !holding.contains(i) {
                holding.push(*i);
            }
        }
        for i in holding {
            let Some(p) = pairs.get(i).filter(|p| p.round.is_none()) else { continue };
            // The edge seen on the pair's halfway plane: not seen (a refusal) is no side along it;
            // work that was stopped stops.
            let (s0, s1) = match (ms::onto_plane(&p.mid, array(p0)), ms::onto_plane(&p.mid, array(p1))) {
                (Ok(s0), Ok(s1)) => (s0, s1),
                (Err(e), _) | (_, Err(e)) if stops(&e) => return Err(ops_error("an edge seen on a halfway plane", e)),
                _ => continue,
            };
            for n in sheets_of.get(i).map_or(none, Vec::as_slice).iter().copied() {
                let Some(before) = original.get(n) else { continue };
                let read = with_curves.get(&n);
                let before = read.map_or(before, |r| &r.corners);
                let mut sides = Vec::new();
                for side in sides_on(before, [s0, s1], matching)? {
                    let k = read.and_then(|r| r.side_of.get(side).copied()).unwrap_or(side);
                    if !built.get(n).is_some_and(|(_, s)| s.straight(k)) {
                        continue;
                    }
                    let (Some(a), Some(b)) = (before.get(side), before.get(side + 1).or_else(|| before.first())) else { continue };
                    let whole = (near(*a, s0, matching) && near(*b, s1, matching)) || (near(*a, s1, matching) && near(*b, s0, matching));
                    *direct.entry((n, k)).or_default() |= whole;
                    sides.push((k, whole));
                }
                if !sides.is_empty() {
                    slot.push((n, sides));
                } else if let Some(list) = contacts.get_mut(n)
                    && real.is_some_and(|e| q.edge_is_line(e) && q.sharp_edge_side(e, PARALLEL_ANGLE, tol) == Some(false))
                {
                    let (skin, across) = if p.faces.contains(fa) { (*fa, *fb) } else { (*fb, *fa) };
                    if pairs_of.get(across).into_iter().flatten().any(|j| pairs.get(*j).is_some_and(Pair::is_flat)) {
                        list.push((at, skin, Seg2::Line { a: p.frame.to_local(vec3(s0)), b: p.frame.to_local(vec3(s1)) }));
                    }
                }
            }
        }
    }
    // Neither edge alone holds the side. Join on both only where edges on opposite skins
    // cover it together, with no gap across an opening or a step.
    for (n, edges) in contacts.iter().enumerate().filter(|(_, edges)| edges.len() >= 2) {
        // (the corners before any joint and any part moved, as the edges are matched to)
        let (Some((i, sheet)), Some(corners)) = (built.get(n), original.get(n)) else { continue };
        let Some(p) = pairs.get(*i) else { continue };
        let read = with_curves.get(&n);
        let corners = read.map_or(corners, |r| &r.corners);
        for (nth, (a, b)) in corners.iter().zip(corners.iter().cycle().skip(1)).enumerate() {
            let k = read.and_then(|r| r.side_of.get(nth).copied()).unwrap_or(nth);
            if direct.contains_key(&(n, k)) || !sheet.straight(k) {
                continue;
            }
            let side = Seg2::Line { a: p.frame.to_local(vec3(*a)), b: p.frame.to_local(vec3(*b)) };
            let on_side = |at| side.distance_to(at) <= matching;
            let along: Vec<_> = edges.iter().filter(|(_, _, edge)| on_side(edge.start()) && on_side(edge.end())).collect();
            let [(e1, skin1, first), (e2, skin2, second)] = along.as_slice() else { continue };
            if skin1 != skin2 && side.uncovered_by(&[*first, *second], matching).is_empty() {
                for edge in [e1, e2] {
                    if let Some(slot) = along_edges.get_mut(*edge) {
                        slot.push((n, vec![(k, false)]));
                    }
                }
            }
        }
    }
    let along_edges: Vec<Vec<(usize, Vec<usize>)>> = along_edges
        .into_iter()
        .map(|on_edge| {
            on_edge
                .into_iter()
                .map(|(n, sides)| {
                    let keep = |(k, whole): &(usize, bool)| *whole || direct.get(&(n, *k)) != Some(&true);
                    (n, sides.into_iter().filter(keep).map(|(k, _)| k).collect())
                })
                .collect()
        })
        .collect();
    // The plane of each face closing a wall, read when first needed.
    let mut rim_planes: Vec<Option<OutwardPlane>> = vec![None; faces];
    let mut rim_read = vec![false; faces];
    // The moves not made yet, tried again after the others; the sides moved onto joint lines.
    let mut waiting: Vec<Waiting> = Vec::new();
    let mut placed: Placed = HashMap::new();
    let mut moves: Vec<Moves> = vec![Moves::new(); built.len()];
    // The sheets with a side left where a face that has a sheet of its own only closes the wall.
    let mut past = vec![false; built.len()];
    for (e, ([fa, fb], ends, real)) in edges.iter().enumerate() {
        let has_ends = ends.is_some();
        let on_edge = along_edges.get(e).map_or(&[][..], Vec::as_slice);
        // The sides of sheet `n` along this edge.
        let sides_of = |n: usize| on_edge.iter().find(|(m, _)| *m == n).map_or(none, |(_, ks)| ks.as_slice());
        // Whether flat pair `i`'s sheet has a side along this edge.
        let runs_along = |i: usize| sheets_of.get(i).map_or(none, Vec::as_slice).iter().any(|n| !sides_of(*n).is_empty());
        // The pairs holding a face. Prefer sheets running along the edge; otherwise keep all
        // candidates unless an outward edge closes the wall across from it without reaching any
        // of this face's pairs (a flush underside continuing across a slot or past a plate,
        // #40145).
        let owners = |f: usize, g: usize| -> Vec<usize> {
            let all = pairs_of.get(f).map_or(none, Vec::as_slice);
            let along: Vec<usize> = all.iter().copied().filter(|i| runs_along(*i)).collect();
            if all.is_empty() || !along.is_empty() {
                return along;
            }
            if pairs_of.get(g).into_iter().flatten().any(|i| runs_along(*i) && pairs.get(*i).is_some_and(|p| closes(&borders, f, p)))
                && let Some(e) = *real
                && only_closes(q, pairs, all, [e, f], [tol, matching])
            {
                return Vec::new();
            }
            all.to_vec()
        };
        let (side_a, side_b) = (owners(*fa, *fb), owners(*fb, *fa));
        // At an outside corner no sheet may reach the edge. If a face is shared (a divided
        // tray's bottom), use the edges between the inside faces to tell which pairs meet,
        // including across a single unpaired face (an internal round or chamfer) that borders
        // both inside faces and neither outside face `fa` nor `fb`. Only drop a candidate when
        // one of its pairs already has an inside-face mate across this edge.
        let inside = |i: usize, face: &usize| pairs.get(i).filter(|p| p.is_flat())?.faces.into_iter().find(|f| f != face);
        let meet_inside = |(a, b)| {
            let (Some(x), Some(y)) = (inside(a, fa), inside(b, fb)) else { return false };
            let Some(neighbours) = borders.get(x) else { return false };
            if neighbours.contains(&y) {
                return true;
            }
            neighbours.iter().any(|&bridge| {
                bridge != *fa
                    && bridge != *fb
                    && pairs_of.get(bridge).is_some_and(Vec::is_empty)
                    && borders.get(bridge).is_some_and(|nb| nb.contains(&y) && !nb.contains(fa) && !nb.contains(fb))
            })
        };
        let candidates = side_a.iter().flat_map(|ia| side_b.iter().map(move |ib| (*ia, *ib)));
        let by_inside = on_edge.is_empty() && (side_a.len() > 1 || side_b.len() > 1);
        let keep_candidate = |(ia, ib): (usize, usize)| {
            if !by_inside || meet_inside((ia, ib)) {
                return true;
            }
            let a_has_mate = side_b.iter().any(|&b| b != ia && meet_inside((ia, b)));
            let b_has_mate = side_a.iter().any(|&a| a != ib && meet_inside((a, ib)));
            !a_has_mate && !b_has_mate
        };
        // The two pairs meeting, and whether only the pieces of a cut sheet do.
        let mut meeting: Vec<(usize, usize, bool)> = candidates.filter(|&pair| keep_candidate(pair)).map(|(ia, ib)| (ia, ib, false)).collect();
        // A wall whose foot is another edge end for end (its other face starts and stops with it)
        // is no owner of this one, though it runs beside a piece of the floor cut here for it: a
        // wall thicker on one side, then on the other. Each such wall meets its pieces, but not where
        // the face they share only closes the floor.
        for (floor, face, first, holding) in [(fa, fb, true, &side_b), (fb, fa, false, &side_a)] {
            if holding.is_empty() {
                continue;
            }
            let beside = |i: &usize| pairs_of.get(*floor).is_some_and(|l| l.contains(i));
            for (i, _, w) in split.walls.iter().filter(|(i, g, _)| g == face && beside(i)) {
                let (a, b) = if first { (*i, *w) } else { (*w, *i) };
                if !meeting.iter().any(|(x, y, _)| (*x, *y) == (a, b)) {
                    meeting.push((a, b, true));
                }
            }
        }
        for (ia, ib, pieces_only) in meeting {
            if ia == ib {
                continue;
            }
            let (Some(pa), Some(pb)) = (pairs.get(ia), pairs.get(ib)) else { continue };
            // A flat wall meeting a round one is joined (or said not to be) by its joint above.
            if pa.round.is_some() || pb.round.is_some() {
                continue;
            }
            let joint = match planes_meeting(&pa.mid, &pb.mid) {
                Ok(joint) => joint,
                // A survey records the refusal and goes on; work that was stopped stops it.
                Err(e) if survey && !stops(&e) => {
                    out.refused(ia, ib, format!("where their halfway planes meet could not be read: {e}"));
                    continue;
                }
                Err(e) => return Err(ops_error(format_args!("joint of pairs {ia} and {ib}"), e)),
            };
            let Some(joint) = joint else {
                // Two walls (not one split by others: no face in common) within the angular
                // tolerance of one plane but not parallel: a slight kink, said.
                if !pa.faces.iter().any(|f| pb.faces.contains(f)) {
                    match planes_angle(&pa.mid, &pb.mid) {
                        Ok(angle) if !angle.parallel => out.kink(ia, ib, angle.angle.to_degrees()),
                        Err(e) if stops(&e) => return Err(ops_error("the angle between two walls", e)),
                        _ => {}
                    }
                }
                continue;
            };
            if !has_ends {
                continue;
            }
            // Surveys (and builds carrying reconstructed root fillets) record tried meetings so
            // [`joint_lines`] can verify which sheets actually meet along their sharp joint lines.
            if (survey || !bridged.is_empty()) && !out.tried.iter().any(|(_, x, y)| (*x, *y) == (ia, ib) || (*x, *y) == (ib, ia)) {
                out.tried.push((joint, ia, ib));
            }
            for (owner_index, other) in [(ia, ib), (ib, ia)] {
                let mut joined = false;
                for n in sheets_of.get(owner_index).map_or(none, Vec::as_slice).iter().copied() {
                    let (Some(before), Some((_, sheet))) = (start.get(n), built.get_mut(n)) else { continue };
                    // A piece cut at a step is not joined to a wall that runs beside another piece.
                    if before.len() != sheet.corners.len() || split.apart.contains(&(n, other)) || (pieces_only && !split.is_piece(n)) {
                        continue;
                    }
                    for k in sides_of(n).iter().copied() {
                        match join_side(sheet, before, k, (&joint, Target::Joint), matching, by_joint.get(n).copied().unwrap_or(false)) {
                            Ok(Side::Moved) => {
                                joined = true;
                                if let Some(b) = by_joint.get_mut(n) {
                                    *b = true;
                                }
                                if let Some(m) = moves.get_mut(n) {
                                    m.push((k, joint, Target::Joint));
                                }
                                moved_off(&mut placed, sheet, n, k, &mut out)?;
                                placed.entry((n, k)).or_default().push((joint, (owner_index, other)));
                            }
                            Ok(Side::Joined) => joined = true,
                            Ok(Side::Apart) => out.keep(owner_index, other, NOT_PARALLEL),
                            Ok(Side::Kept(_)) => waiting.push(Waiting { n, k, line: joint, on: WaitingFor::Joint(owner_index, other) }),
                            Err(e) if survey && !stopped(&e) => out.refused(ia, ib, e.to_string()),
                            Err(e) => return Err(e),
                        }
                    }
                }
                match out.meets.iter_mut().find(|(o, w, _)| *o == owner_index && *w == other) {
                    Some(slot) => slot.2 |= joined,
                    None => out.meets.push((owner_index, other, joined)),
                }
            }
        }
        // A face closes a wall where it borders both faces of the pair and no sheet of its own
        // reaches this edge. Square to the halfway plane it already holds the
        // side (nothing moves); at a slant the side moves onto the line they meet in. Virtual
        // bridged root-fillet edges never act as closing rims.
        if real.is_none() {
            continue;
        }
        for (f, g, across) in [(*fa, *fb, &side_b), (*fb, *fa, &side_a)] {
            if !across.is_empty() {
                continue;
            }
            for i in pairs_of.get(f).map_or(none, Vec::as_slice).iter().copied() {
                let Some(p) = pairs.get(i).filter(|p| p.round.is_none()) else { continue };
                if !runs_along(i) || !closes(&borders, g, p) {
                    continue;
                }
                if let (Some(read), Some(slot)) = (rim_read.get_mut(g), rim_planes.get_mut(g))
                    && !*read
                {
                    *read = true;
                    *slot = planar_face(body, q, g, tol).map(|(plane, out)| OutwardPlane { point: array(plane.origin), outward: array(out) });
                }
                let Some(plane) = rim_planes.get(g).copied().flatten() else { continue };
                let line = match planes_meeting(&p.mid, &plane) {
                    Ok(Some(line)) => Ok(line),
                    // A face closing the wall at a slight angle to its halfway plane: no line is
                    // placed (the kink cutoff of two walls), so a side along it is not moved, said.
                    Ok(None) => Err(RIM_SLIGHT.to_string()),
                    Err(e) if stops(&e) => return Err(ops_error(format_args!("where face {g} meets the halfway plane of pair {i}"), e)),
                    Err(e) => Err(format!("where the halfway plane meets it could not be read ({e}), so the sheet keeps its own edge there")),
                };
                for n in sheets_of.get(i).map_or(none, Vec::as_slice).iter().copied() {
                    let (Some(before), Some((_, sheet))) = (start.get(n), built.get_mut(n)) else { continue };
                    if before.len() != sheet.corners.len() || sides_of(n).is_empty() {
                        continue;
                    }
                    // The face has a sheet, and here the wall runs on past it.
                    if let Some(past) = past.get_mut(n) {
                        *past |= pairs_of.get(g).is_some_and(|holding| !holding.is_empty());
                    }
                    let line = match &line {
                        Ok(line) => *line,
                        Err(why) => {
                            say(sheet, rim_note(g, why));
                            continue;
                        }
                    };
                    // A part that stands on another wall is that joint's, though a face closing the
                    // wall runs beside it too (a plate under half the wall's thickness).
                    for k in sides_of(n).iter().copied().filter(|k| !stands.contains(&(n, *k))) {
                        match join_side(sheet, before, k, (&line, Target::Rim), matching, by_joint.get(n).copied().unwrap_or(false)) {
                            Ok(Side::Moved) => {
                                if let Some(m) = moves.get_mut(n) {
                                    m.push((k, line, Target::Rim));
                                }
                                moved_off(&mut placed, sheet, n, k, &mut out)?;
                            }
                            Ok(Side::Joined) => {}
                            Ok(Side::Apart) => say(sheet, rim_note(g, RIM_NOT_PARALLEL)),
                            Ok(Side::Kept(_)) => waiting.push(Waiting { n, k, line, on: WaitingFor::Rim(g) }),
                            Err(e) if stopped(&e) => return Err(e),
                            // Never a refusal of the build: the side stays where it is, said.
                            Err(e) => say(sheet, rim_note(g, &format!("{e}, so the sheet keeps its own edge there"))),
                        }
                    }
                }
            }
        }
    }
    // The moves that waited, again while any is made, and when none is, once more ahead of the moves
    // made on their sheet ([`join_side_first`]); those still not made keep their sides.
    let mut first = false;
    loop {
        let mut still: Vec<(Waiting, &'static str)> = Vec::new();
        let mut made = false;
        for w in std::mem::take(&mut waiting) {
            let (Some(before), Some((_, sheet)), Some(moves)) = (start.get(w.n), built.get_mut(w.n), moves.get_mut(w.n)) else { continue };
            let target = match w.on {
                WaitingFor::Joint(..) => Target::Joint,
                WaitingFor::Rim(_) => Target::Rim,
            };
            let joint = by_joint.get(w.n).copied().unwrap_or(false);
            let went = match join_side(sheet, before, w.k, (&w.line, target), matching, joint) {
                Ok(Side::Kept(CLOSED_UP)) if first => join_side_first(sheet, before, w.k, (&w.line, target), matching, moves),
                Ok(Side::Moved) => {
                    moves.push((w.k, w.line, target));
                    Ok(Side::Moved)
                }
                went => went,
            };
            match (went, w.on) {
                (Ok(side @ (Side::Moved | Side::Joined)), WaitingFor::Joint(owner, other)) => {
                    made = true;
                    if matches!(side, Side::Moved)
                        && let Some(b) = by_joint.get_mut(w.n)
                    {
                        *b = true;
                    }
                    if let Some(slot) = out.meets.iter_mut().find(|(o, x, _)| (*o, *x) == (owner, other)) {
                        slot.2 = true;
                    }
                    moved_off(&mut placed, sheet, w.n, w.k, &mut out)?;
                    placed.entry((w.n, w.k)).or_default().push((w.line, (owner, other)));
                }
                (Ok(Side::Moved | Side::Joined), WaitingFor::Rim(_)) => {
                    made = true;
                    moved_off(&mut placed, sheet, w.n, w.k, &mut out)?;
                }
                (Ok(Side::Apart), WaitingFor::Joint(owner, other)) => out.keep(owner, other, NOT_PARALLEL),
                (Ok(Side::Apart), WaitingFor::Rim(g)) => say(sheet, rim_note(g, RIM_NOT_PARALLEL)),
                (Ok(Side::Kept(why)), _) => still.push((w, why)),
                (Err(e), _) if stopped(&e) => return Err(e),
                (Err(e), WaitingFor::Joint(owner, other)) if survey => out.refused(owner, other, e.to_string()),
                (Err(e), WaitingFor::Joint(..)) => return Err(e),
                (Err(e), WaitingFor::Rim(g)) => say(sheet, rim_note(g, &format!("{e}, so the sheet keeps its own edge there"))),
            }
        }
        if !still.is_empty() && (made || !first) {
            first = !made;
            waiting = still.into_iter().map(|(w, _)| w).collect();
            continue;
        }
        for (w, why) in still {
            match w.on {
                WaitingFor::Joint(owner, other) => {
                    out.keep(owner, other, why);
                    short.push((owner, other, w.n, w.k));
                }
                WaitingFor::Rim(g) => {
                    if let Some((_, sheet)) = built.get_mut(w.n) {
                        say(sheet, rim_note(g, why));
                    }
                }
            }
        }
        break;
    }
    // The lines such a wall's sheet is joined on ([`mark_in_pieces`]).
    let mut past_on: Vec<(usize, Line)> = Vec::new();
    for (((i, _), moves), _) in built.iter().zip(&moves).zip(past).filter(|(_, past)| *past) {
        past_on.extend(moves.iter().filter(|(_, _, target)| *target == Target::Joint).map(|(_, line, _)| (*i, *line)));
    }
    // A sheet not joined to another (on no edge, or moved off their line since) is joined when a
    // side of it lies on the line their halfway planes meet in, within the zone tolerance: a
    // rib's foot moved onto it on one floor pair's edge lies on the other floor pair's line too.
    // It is not joined, whatever other side lies there, where a side meant for that line kept its
    // place off it (`short`): beside a wall that steps, along one length of it and not another.
    let is_short = |o: usize, x: usize| short.iter().any(|(a, b, ..)| (*a, *b) == (o, x));
    for (owner, other, joined) in out.meets.iter_mut().filter(|m| !m.2 || is_short(m.0, m.1)) {
        let (Some(po), Some(pw)) = (pairs.get(*owner), pairs.get(*other)) else { continue };
        let line = match planes_meeting(&po.mid, &pw.mid) {
            Ok(Some(line)) => line,
            Ok(None) => continue,
            Err(e) if stops(&e) => return Err(ops_error(format_args!("joint of pairs {owner} and {other}"), e)),
            Err(_) => continue,
        };
        for n in sheets_of.get(*owner).map_or(none, Vec::as_slice) {
            let Some((_, sheet)) = built.get(*n) else { continue };
            match straight_sides_on(sheet, &line) {
                Ok(on) => {
                    // (a side of no length leaves no gap)
                    let gap = |k: usize| !on.contains(&k) && side_length(&sheet.corners, k) > matching;
                    if short.iter().any(|(o, x, m, k)| (o, x, m) == (&*owner, &*other, n) && gap(*k)) {
                        *joined = false;
                        break;
                    }
                    *joined |= !on.is_empty();
                }
                Err(e) if stops(&e) => return Err(ops_error("which sides of a sheet lie on a joint line", e)),
                _ => {}
            }
        }
    }
    Ok(FlatPass { original: start, joining: out, by_joint, past_on })
}

/// Marks the sheets that run on past a plate, level with its underside, to be sewn as one moved in
/// parts is ([`Sheet::stood`]): where such a wall (`past_on`: its pair, and a line its sheet is joined
/// on) and the plate's halves end on that line in several pieces, over slots: the wall's foot or, at
/// slots on one side of it alone, only that half. A sheet elsewhere on the line, beside no side of the
/// wall's, counts for nothing.
fn mark_in_pieces(built: &mut [(usize, Sheet)], past_on: &[(usize, Line)], matching: f64) -> Result<()> {
    for (i, line) in past_on {
        // The sides of each sheet on the line.
        let mut on_line: Vec<Vec<[[f64; 3]; 2]>> = Vec::with_capacity(built.len());
        for (_, sheet) in built.iter() {
            let on = if sheet.collapsed { Ok(Vec::new()) } else { straight_sides_on(sheet, line) };
            let on = match on {
                Err(e) if stops(&e) => return Err(ops_error("which sides of a sheet lie on a joint line", e)),
                on => on.unwrap_or_default(),
            };
            let corners = &sheet.corners;
            on_line.push(on.into_iter().filter_map(|k| Some([*corners.get(k)?, *corners.get(k + 1).or_else(|| corners.first())?])).collect());
        }
        for ((_, sheet), mine) in built.iter_mut().zip(&on_line).filter(|((j, _), _)| j == i) {
            let beside = |theirs: &[[f64; 3]; 2]| mine.iter().any(|side| part_of_side(*side, *theirs, matching).is_some());
            sheet.stood |= on_line.iter().any(|sides| sides.iter().filter(|side| beside(side)).count() > 1);
        }
    }
    Ok(())
}

/// The joints a build of every pair of `analysis` (as `include_review_pairs` builds) makes
/// between flat walls, and those it does not make, with why. They are read from the build's own
/// joining ([`make_sheets`] as a survey: the same sheets, the same edges moved onto the same
/// lines; no round sheet is made, as no flat joint moves one), and each joint line from the sheets
/// the build leaves (the kernel's `mid_joint::joint_lines`: its two ends and how the walls meet).
/// A joint the kernel refuses to make fails the whole build: then every flat joint is listed not
/// made, each two pairs once with the lower index first, the first refusal with the build's
/// error. A joint the build makes is listed made whatever the angle between the walls; one it
/// does not make says why, as the build does. The build's note of a joint not made is
/// the warning of every joint made that holds both its pairs. Two standing sheets the build
/// moved onto a line but that share no stretch of it are listed not made. A build of fewer pairs makes only the
/// joints between the pairs it builds, and their ends may then lie elsewhere.
///
/// What the survey cannot read is listed unread ([`FlatJointKind::Unread`]), never not made: every
/// two flat walls meeting when the kernel refuses to read the joint lines (too many meetings).
///
/// # Errors
/// The work stopped while the survey ran (cancelled, out of fuel, or a call made inside another):
/// no joint is listed, made or not, from a survey that did not finish.
pub fn flat_joints(body: &Body, analysis: &Analysis) -> Result<Vec<FlatJoint>> {
    let pairs = &analysis.pairs;
    let (built, joining) = match make_sheets(body, pairs, &Build::default(), Run::Survey, true) {
        Ok(made) => made,
        Err(e) if stopped(&e) => return Err(e),
        Err(e) => {
            let why = format!("the build fails before it joins flat walls ({e}), so no joint between them is made");
            return Ok(meeting_anywhere(body, pairs, &FlatJointKind::Open(why)));
        }
    };
    // A joint not made, `a` and `b` in the order given.
    let open = |a: usize, b: usize, why: String| FlatJoint { pairs: vec![a, b], kind: FlatJointKind::Open(why) };
    // The build stops at the first joint the kernel refuses: no joint is made at all. Each two
    // pairs once, the lower index first; the first holds the build's error.
    if let Some((fa, fb, _)) = joining.failed.first() {
        let fails = format!("not made: the build fails at the joint of pairs {fa} and {fb}, so no joint is made");
        let mut out: Vec<FlatJoint> = Vec::new();
        for (n, (a, b, why)) in joining.failed.iter().enumerate() {
            out.push(match n {
                0 => open(*a, *b, format!("the build fails here: {why}")),
                _ => open(*a, *b, format!("{fails} (this joint is refused too: {why})")),
            });
        }
        for (_, a, b) in &joining.tried {
            let (lo, hi) = (*a.min(b), *a.max(b));
            if !out.iter().any(|j| j.pairs == [lo, hi]) {
                out.push(open(lo, hi, fails.clone()));
            }
        }
        return Ok(out);
    }
    // The flat sheets the joints left standing, each with its pair, as the kernel reads them.
    let mut on: Vec<SheetOnPlane> = Vec::new();
    let mut of_pair: Vec<usize> = Vec::new();
    let mut index: Vec<Option<usize>> = Vec::with_capacity(built.len());
    for (i, s) in &built {
        match pairs.get(*i) {
            Some(p) if s.stands() => {
                let read = outline_of(s).map_err(ops_err("a sheet's outline"))?;
                if read.corners.len() < 3 {
                    index.push(None);
                    continue;
                }
                index.push(Some(on.len()));
                on.push(SheetOnPlane { corners: read.corners, curves: read.curves, plane: p.mid });
                of_pair.push(*i);
            }
            _ => index.push(None),
        }
    }
    let meetings: Vec<Meeting> = joining
        .tried
        .iter()
        .map(|(line, a, b)| Meeting {
            line: *line,
            sheets: built.iter().zip(&index).filter(|((i, _), _)| i == a || i == b).filter_map(|(_, k)| *k).collect(),
        })
        .collect();
    let lines = match joint_lines(&on, &meetings) {
        Ok(lines) => lines,
        Err(e) => return lines_unread(body, pairs, e),
    };
    let mut out: Vec<FlatJoint> = lines
        .into_iter()
        .map(|l| {
            let mut on_line: Vec<usize> = l.sheets.iter().filter_map(|s| of_pair.get(*s).copied()).collect();
            on_line.sort_unstable();
            on_line.dedup();
            FlatJoint { pairs: on_line, kind: FlatJointKind::Made { meet: l.meet, ends: l.ends, warning: None } }
        })
        .collect();
    // The build's notes of joints not made: on every joint line both pairs are on (a floor the
    // line runs across, whose sheet has no edge there), the build's warning about it, word for
    // word; otherwise a joint not made.
    for (owner, other, why) in warn_unjoined(&mut out, &joining.unjoined, |i| pairs.get(i).map(|p| p.faces)) {
        out.push(open(
            owner,
            other,
            if why == NO_EDGE {
                "no edge of the first pair's sheet lies along the second's, so the build leaves it its own edge there and says the joint was not made (the two sheets may not meet)".to_string()
            } else {
                format!("the build does not move the first pair's sheet onto the line the two halfway planes meet in, and says the joint was not made: {why}")
            },
        ));
    }
    // Two walls the build joined on both sides whose sheets share no stretch of the line: not
    // joined, though the build says nothing.
    for (a, b) in unlisted(&joining.tried, &out, |i| standing(&built, i)) {
        out.push(open(a, b, NO_STRETCH.to_string()));
    }
    // Two walls meeting at a slight kink: the build makes no joint line between them and says so
    // on both sheets ([`kink_note`]); listed not joined, with the angle, the lower index first.
    for (a, b, degrees) in &joining.kinks {
        if standing(&built, *a) && standing(&built, *b) && !out.iter().any(|j| j.pairs.contains(a) && j.pairs.contains(b)) {
            out.push(open(*a, *b, kink_why(*degrees)));
        }
    }
    Ok(out)
}

/// What [`flat_joints`] gives when the kernel does not read the joint lines (`e`): work that was
/// stopped is the error; a refusal (too many meetings to read) lists every two flat walls
/// meeting unread, as the build itself never reads the lines and its joints are not known.
fn lines_unread(body: &Body, pairs: &[Pair], e: MidRefused) -> Result<Vec<FlatJoint>> {
    if stops(&e) {
        return Err(ops_error("where the sheets meet", e));
    }
    let why = format!("where the sheets meet could not be read ({e}), so whether the build joins these walls is not known");
    Ok(meeting_anywhere(body, pairs, &FlatJointKind::Unread(why)))
}

/// Every two flat pairs of `pairs` whose faces meet on an edge of `body` (pairs sharing a face
/// are one wall split by others, not two meeting), each once, lower index first, each with
/// `kind`: what [`flat_joints`] lists when the build fails before it joins them, or when the
/// joint lines it makes cannot be read.
fn meeting_anywhere(body: &Body, pairs: &[Pair], kind: &FlatJointKind) -> Vec<FlatJoint> {
    let q = Query::of(body);
    let mut out: Vec<FlatJoint> = Vec::new();
    let mut face_pairs: Vec<[usize; 2]> = (0..body.edge_count())
        .filter_map(|e| {
            let on = q.edge_faces(e);
            let [fa, fb] = on.as_slice() else { return None };
            Some([*fa, *fb])
        })
        .collect();
    for p in pairs {
        for be in &p.bridged {
            if !face_pairs.contains(&be.faces) {
                face_pairs.push(be.faces);
            }
        }
    }
    for [fa, fb] in face_pairs {
        let (fa, fb) = (&fa, &fb);
        for (ia, pa) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(fa)) {
            for (ib, pb) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(fb)) {
                let key = vec![ia.min(ib), ia.max(ib)];
                if ia == ib || pa.faces.iter().any(|f| pb.faces.contains(f)) || out.iter().any(|j| j.pairs == key) {
                    continue;
                }
                out.push(FlatJoint { pairs: key, kind: kind.clone() });
            }
        }
    }
    out
}

/// The pairs that need no decision: what to build when nobody has chosen. The ones for review
/// (a chunky rib, a competing pair) wait for a person or an agent to accept them.
pub fn confident(analysis: &Analysis) -> Vec<Pair> {
    analysis.pairs.iter().filter(|p| p.confidence == Confidence::High).cloned().collect()
}

/// The face of `body` at `p` (within a hundred-thousandth of its size), decided by the kernel
/// on the exact faces; the nearest when `p` lies on an edge. `None` off the body.
pub fn face_at(body: &Body, p: [f64; 3]) -> Option<usize> {
    let tol = (body.size() * 1e-5).max(1e-5);
    (0..body.face_count())
        .filter_map(|f| body.point_lies_on_face(f, vec3(p), tol).ok().flatten().map(|on| ((on - vec3(p)).len(), f)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, f)| f)
}

/// The pairs of `analysis` whose faces hold `points` (one pair of points per pair, as a design
/// stores them): the pairs a feature built, found again without the heuristics. A pair is matched
/// by its faces whatever its confidence.
///
/// # Errors
/// A point on no face, or two faces that are no pair of the analysis (the design changed so that
/// they no longer face each other within the limits).
pub fn pairs_at(body: &Body, analysis: &Analysis, points: &[[[f64; 3]; 2]]) -> Result<Vec<Pair>> {
    let face_at = |p: [f64; 3]| face_at(body, p);
    let mut out: Vec<Pair> = Vec::new();
    for [a, b] in points {
        let (Some(fa), Some(fb)) = (face_at(*a), face_at(*b)) else {
            return Err(DocError::Invalid(format!("midsurface: no face of the body at {a:?} or {b:?}")));
        };
        let found = analysis.pairs.iter().find(|p| p.faces.contains(&fa) && p.faces.contains(&fb) && fa != fb);
        let Some(found) = found else {
            return Err(DocError::Invalid(format!(
                "midsurface: faces {fa} and {fb} (at {a:?} and {b:?}) no longer face each other within the thickness limits"
            )));
        };
        if !out.iter().any(|p| p.faces == found.faces) {
            out.push(found.clone());
        }
    }
    Ok(out)
}

/// Where every face of the body went: in a built pair, the rim of a built wall, a bridged root
/// fillet between built walls, or reported.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completeness {
    /// How many faces the body has: `paired`, `rims`, `bridged` and `reported` together hold each
    /// once.
    pub faces: usize,
    /// Faces of the pairs built.
    pub paired: Vec<usize>,
    /// Faces that are the thin ends of built walls.
    pub rims: Vec<usize>,
    /// Concave root fillet faces bridged between built walls.
    pub bridged: Vec<usize>,
    /// Every other face, with the reason it is not covered.
    pub reported: Vec<(usize, String)>,
}

impl Completeness {
    /// Whether every face is accounted for: paired, a rim, bridged, or reported (always true by
    /// construction; the count check guards it).
    pub fn accounts_for_every_face(&self) -> bool {
        self.paired.len() + self.rims.len() + self.bridged.len() + self.reported.len() == self.faces
    }
}

/// Whether a reconstructed root fillet's `sharp_edge` overlaps a flat joint line's `joint_ends`
/// along the joint line's direction by more than `tol`.
fn sharp_edge_meets_joint(sharp_edge: Option<[[f64; 3]; 2]>, joint_ends: [[f64; 3]; 2], tol: f64) -> Result<bool> {
    let Some(sharp) = sharp_edge else { return Ok(false) };
    match ms::sharp_edge_meets_joint(sharp, joint_ends, tol) {
        Ok(met) => Ok(met),
        Err(e) if stops(&e) => Err(ops_error("root fillet joint check", e)),
        Err(_) => Ok(false),
    }
}

/// Core implementation of [`completeness`], [`completeness_of_sheets`], [`completeness_with_joints`],
/// and [`completeness_for_body`]. `joint_made(pairs_a, pairs_b, sharp_edge)` returns:
/// - `Ok(Some(true))` when the selected sheets actually met at a sharp joint along `sharp_edge`,
/// - `Ok(Some(false))` when both walls were selected/built but their sheets did not meet,
/// - `Ok(None)` when no build or joint survey was supplied to verify whether the sheets meet.
fn try_completeness_with<E>(
    analysis: &Analysis,
    built: &[Pair],
    joint_made: impl Fn(&[usize], &[usize], Option<[[f64; 3]; 2]>) -> std::result::Result<Option<bool>, E>,
) -> std::result::Result<Completeness, E> {
    let built_index = |i: &usize| analysis.pairs.get(*i).is_some_and(|p| built.iter().any(|b| b.faces == p.faces));
    // A rim is covered when every point checked lies in a built wall: a rim two walls share
    // (an L bracket's end) is not covered by one of them alone.
    let rim_covered = |l: &Leftover| !l.held_by.is_empty() && l.held_by.iter().all(|set| set.iter().any(built_index));
    let mut c = Completeness { faces: analysis.faces, ..Completeness::default() };
    for f in 0..analysis.faces {
        if built.iter().any(|p| p.faces.contains(&f)) {
            c.paired.push(f);
            continue;
        }
        if let Some(p) = analysis.pairs.iter().find(|p| p.faces.contains(&f)) {
            let why = if p.confidence == Confidence::Review {
                format!("in a pair that needs a decision and was not built (the pair of faces {:?})", p.faces)
            } else {
                format!("in a pair that was not chosen (the pair of faces {:?})", p.faces)
            };
            c.reported.push((f, why));
            continue;
        }
        let leftover = analysis.leftovers.iter().find(|l| l.face == f);
        match leftover.map(|l| &l.reason) {
            Some(Reason::Rim { .. }) if leftover.is_some_and(rim_covered) => c.rims.push(f),
            Some(Reason::Rim { pairs }) if pairs.iter().any(built_index) => {
                c.reported.push((f, "the rim of walls only some of which were built: part of it lies outside them".to_string()));
            }
            Some(Reason::Rim { .. }) => c.reported.push((f, "the rim of a wall that was not built".to_string())),
            Some(Reason::RootFillet { .. }) if leftover.is_some_and(rim_covered) => {
                let status = match leftover.map(|l| (l.held_by.as_slice(), l.sharp_edge)) {
                    Some(([pairs_a, pairs_b], sharp)) => joint_made(pairs_a, pairs_b, sharp)?,
                    Some(_) => Some(false),
                    None => None,
                };
                match status {
                    Some(true) => c.bridged.push(f),
                    Some(false) => {
                        c.reported.push((f, "a root fillet between built walls whose sheets did not meet at a sharp joint".to_string()));
                    }
                    None => {
                        c.reported.push((
                            f,
                            "a root fillet between built walls (whether their sheets meet at a sharp joint has not been checked)".to_string(),
                        ));
                    }
                }
            }
            Some(Reason::RootFillet { pairs }) if pairs.iter().any(built_index) => {
                c.reported.push((f, "a root fillet between walls only one of which was built".to_string()));
            }
            Some(Reason::RootFillet { .. }) => {
                c.reported.push((f, "a root fillet between walls that were not built".to_string()));
            }
            Some(Reason::NotPlanar) => c.reported.push((f, "curved, neither a plane nor a cylinder: not covered".to_string())),
            Some(Reason::OutOfRange { gap }) => {
                let at_least = (gap * 1000.0 - 1e-6).ceil().max(0.0) / 1000.0;
                c.reported
                    .push((f, format!("its facing face is past the thickness limit. To check it, set max_thickness to at least {at_least:.3} mm")));
            }
            Some(Reason::TooThin { gap }) => {
                c.reported.push((f, format!("its facing face is nearer than the thinnest wall asked for ({gap:.3} mm away)")));
            }
            Some(Reason::NoOverlap { gap }) => {
                c.reported.push((f, format!("its facing face is within the thickness limits but they do not overlap ({gap:.3} mm away)")));
            }
            Some(Reason::Steep { draft, .. }) => c.reported.push((
                f,
                format!(
                    "its facing face leans past the largest draft a wall pairs across ({} degrees, more than {MAX_DRAFT_DEGREES})",
                    past_limit(*draft)
                ),
            )),
            Some(Reason::Unchecked { why }) => {
                c.reported.push((f, format!("a face tilted toward it could not be checked as a drafted wall (unchecked: {why}): not covered")))
            }
            Some(Reason::NoFacingFace) => c.reported.push((f, "nothing faces it across material".to_string())),
            None => c.reported.push((f, "not analysed".to_string())),
        }
    }
    Ok(c)
}

fn completeness_with(
    analysis: &Analysis,
    built: &[Pair],
    joint_made: impl Fn(&[usize], &[usize], Option<[[f64; 3]; 2]>) -> Option<bool>,
) -> Completeness {
    match try_completeness_with::<std::convert::Infallible>(analysis, built, |a, b, s| Ok(joint_made(a, b, s))) {
        Ok(c) => c,
        Err(never) => match never {},
    }
}

/// Where each face of the analysed body went when `built` (pairs of `analysis`) are built.
/// Without built sheets or a flat-joint survey, root fillets whose walls are both in `built` are
/// reported rather than counted as `bridged` (use [`completeness_of_sheets`],
/// [`completeness_with_joints`], or [`completeness_for_body`] to count confirmed bridged joints).
pub fn completeness(analysis: &Analysis, built: &[Pair]) -> Completeness {
    completeness_with(analysis, built, |_, _, _| None)
}

/// [`completeness`] for a finished build (`sheets`): counts a root fillet in [`Completeness::bridged`]
/// only when its walls' built sheets actually met at a sharp joint along the fillet's span.
pub fn completeness_of_sheets(analysis: &Analysis, sheets: &[Sheet]) -> Completeness {
    let built: Vec<Pair> = analysis.pairs.iter().filter(|p| sheets.iter().any(|s| s.faces == p.faces)).cloned().collect();
    let tol = analysis.tolerance.max(1e-6);
    completeness_with(analysis, &built, |pairs_a, pairs_b, sharp| {
        let met = pairs_a.iter().any(|&ia| {
            let Some(pa) = analysis.pairs.get(ia) else { return false };
            pairs_b.iter().any(|&ib| {
                let Some(pb) = analysis.pairs.get(ib) else { return false };
                sheets.iter().any(|s| {
                    s.faces == pa.faces
                        && s.bridged_joints
                            .iter()
                            .any(|(other, ends)| *other == pb.faces && sharp_edge_meets_joint(sharp, *ends, tol).unwrap_or(false))
                })
            })
        });
        Some(met)
    })
}

/// [`completeness`] paired with a [`flat_joints`] survey of `analysis`: counts a root fillet in
/// [`Completeness::bridged`] only when `joints` contains a [`FlatJointKind::Made`] line linking
/// built walls from both sides of the fillet along its span.
pub fn completeness_with_joints(analysis: &Analysis, built: &[Pair], joints: &[FlatJoint]) -> Completeness {
    let built_index = |i: &usize| analysis.pairs.get(*i).is_some_and(|p| built.iter().any(|b| b.faces == p.faces));
    let tol = analysis.tolerance.max(1e-6);
    completeness_with(analysis, built, |pairs_a, pairs_b, sharp| {
        let met = pairs_a.iter().filter(|ia| built_index(ia)).any(|ia| {
            pairs_b.iter().filter(|ib| built_index(ib)).any(|ib| {
                joints.iter().any(|j| match j.kind {
                    FlatJointKind::Made { ends, .. } => {
                        j.pairs.contains(ia) && j.pairs.contains(ib) && sharp_edge_meets_joint(sharp, ends, tol).unwrap_or(false)
                    }
                    _ => false,
                })
            })
        });
        Some(met)
    })
}

/// [`completeness`] for a chosen subset `built` of `analysis` on `body`: when `analysis` has any
/// reconstructed root fillet whose walls are both in `built`, surveys flat joining on `built` so
/// each fillet is counted in [`Completeness::bridged`] only when the selected sheets actually meet.
///
/// # Errors
/// Work stopped while surveying flat joints (cancelled, out of fuel, or reentered).
pub fn completeness_for_body(body: &Body, analysis: &Analysis, built: &[Pair]) -> Result<Completeness> {
    let built_index = |i: &usize| analysis.pairs.get(*i).is_some_and(|p| built.iter().any(|b| b.faces == p.faces));
    let needs_survey = analysis
        .leftovers
        .iter()
        .any(|l| matches!(l.reason, Reason::RootFillet { .. }) && !l.held_by.is_empty() && l.held_by.iter().all(|set| set.iter().any(built_index)));
    if !needs_survey {
        return Ok(completeness(analysis, built));
    }
    let made_sheets: Vec<Sheet> = match make_sheets(body, built, &Build::default(), Run::Survey, true) {
        Ok((made, _)) => made.into_iter().map(|(_, s)| s).collect(),
        Err(e) if stopped(&e) => return Err(e),
        Err(_) => return Ok(completeness_with(analysis, built, |_, _, _| Some(false))),
    };
    let tol = analysis.tolerance.max(1e-6);
    try_completeness_with(analysis, built, |pairs_a, pairs_b, sharp| {
        for &ia in pairs_a {
            let Some(pa) = analysis.pairs.get(ia) else { continue };
            for &ib in pairs_b {
                let Some(pb) = analysis.pairs.get(ib) else { continue };
                for s in &made_sheets {
                    if s.faces != pa.faces {
                        continue;
                    }
                    for (other, ends) in &s.bridged_joints {
                        if *other == pb.faces && sharp_edge_meets_joint(sharp, *ends, tol)? {
                            return Ok(Some(true));
                        }
                    }
                }
            }
        }
        Ok(Some(false))
    })
}

/// A wall thickness found among the confident pairs, and how much sheet it gives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cluster {
    /// The thickness (mm): the thinnest of the cluster's pairs (a drafted wall by its thinnest).
    pub thickness: f64,
    /// The largest thickness in the cluster (mm), a drafted wall by its thickest.
    pub up_to: f64,
    /// The pairs' total overlap area (mm²).
    pub area: f64,
    /// How many pairs.
    pub pairs: usize,
    /// A thickness limit that takes this cluster and the thinner ones: half as much again as the
    /// cluster, but short of the next thicker pair (the next cluster's, one that needs a
    /// decision, or a wall past the analysis's limit) where a limit can part them. The scan takes
    /// a wall up to the limit plus the analysis's slack: past twice the slack, the limit is the
    /// middle of the two; closer, the middle of what parts them (no less than the cluster's
    /// thickest less the slack, and above zero, less than the next less the slack). Where nothing
    /// parts them (the next within the slack of the cluster), the cluster's own is given, and it
    /// takes the next as well.
    pub suggested_limit: f64,
}

/// The distinct wall thicknesses among `analysis`'s confident pairs, thinnest first. A pair joins
/// the cluster before it when its thinnest lies within 1% of the cluster's first, or within twice
/// the analysis's slack of its thickest; the cluster then reaches the pair's thickest too, and
/// its limit takes all of it. A drafted pair's whole range is so kept with its thinnest's
/// cluster, even where a limit could part its thicker end from the rest.
pub fn thickness_clusters(analysis: &Analysis) -> Vec<Cluster> {
    let slack = analysis.tolerance.max(0.0);
    // Each pair by its thinnest and thickest: one thickness for a flat or round wall, a range for a
    // drafted one, all of which a limit must take.
    let mut ts: Vec<(f64, f64, f64)> =
        analysis.pairs.iter().filter(|p| p.confidence == Confidence::High).map(|p| (p.thinnest, p.thickest, p.overlap_area)).collect();
    ts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<Cluster> = Vec::new();
    for (t, top, area) in ts {
        match out.last_mut() {
            Some(c) if t <= c.thickness * 1.01 + 1e-6 || t <= c.up_to + 2.0 * slack => {
                c.up_to = c.up_to.max(top);
                c.area += area;
                c.pairs += 1;
            }
            _ => out.push(Cluster { thickness: t, up_to: top, area, pairs: 1, suggested_limit: 0.0 }),
        }
    }
    for c in &mut out {
        let own = c.up_to * 1.5;
        // The next thicker pair of any confidence: the next cluster's, or one that needs a
        // decision (chunky, competing, blocked) and could become confident at a lower limit (its
        // rival left out). Only one a limit can tell apart from this cluster: past 1% of its first
        // and past its thickest. A wall past the analysis's own limit is no pair, but a larger
        // limit would take it: the thinnest one it saw counts too.
        let next = analysis
            .pairs
            .iter()
            // A limit leaves a pair out when it lies below the pair's thickest.
            .map(|p| p.thickest)
            .chain(analysis.beyond.iter().copied())
            .filter(|t| *t > c.thickness * 1.01 + 1e-6 && *t > c.up_to)
            .min_by(f64::total_cmp);
        // The scan takes what lies within the limit plus the slack: the limit takes this cluster
        // when it is no less than its thickest less the slack, and leaves the next out when it is
        // less than the next less the slack. Halfway between the two when they are more than
        // twice the slack apart (the middle, as for any two thicknesses); closer, halfway along
        // what is left, the middle less the slack.
        // Closer, the limit must lie in [thickest - slack, next - slack), and above nothing (no
        // limit is zero or less): halfway along what is left of that, or, where nothing is left,
        // no limit parts them and the cluster's own is suggested.
        let between = |n: f64| -> Option<f64> {
            if n > c.up_to + 2.0 * slack {
                return Some(0.5 * (c.up_to + n));
            }
            let (lo, hi) = ((c.up_to - slack).max(0.0), n - slack);
            (hi > lo).then_some(0.5 * (lo + hi))
        };
        c.suggested_limit = next.and_then(between).map_or(own, |l| own.min(l));
    }
    out
}

/// The largest thickness [`suggested_max_thickness`] probes for: a fifth of the body's size.
/// Also the limit to fall back on when the probe finds no confident pair, so the two searches
/// look as far.
pub fn probe_max_thickness(body: &Body) -> f64 {
    (body.size() * 0.2).max(1e-3)
}

/// The limit to use when none is given: probe the body with a generous limit (a fifth of its
/// size, past which no wall is shell-like at the default aspect) and take the thickest confident
/// cluster's suggestion. The probe takes no wall thinner than `min_thickness`, the minimum the
/// scan will use, so every cluster is at least that thick and its suggestion lies past it. `None`
/// when the probe finds no confident pair, or the minimum is past the probe's limit.
pub fn suggested_max_thickness(body: &Body, min_thickness: f64) -> Result<Option<f64>> {
    let max_thickness = probe_max_thickness(body);
    if !(min_thickness.is_finite() && min_thickness < max_thickness) {
        return Ok(None);
    }
    let probe = Options { min_thickness: min_thickness.max(0.0), max_thickness, ..Options::default() };
    let a = analyze(body, &probe)?;
    Ok(thickness_clusters(&a).last().map(|c| c.suggested_limit))
}

/// What a result leaves out or leaves to the analyst, in words: faces it does not cover, pairs
/// that need a decision, sheets built though something lies between their faces, sheets whose
/// joints were not made, and drafted walls' sheets, which carry their mean thickness (a note
/// even when nothing is missing). Empty only when there is no warning and no such note.
pub fn report(analysis: &Analysis, sheets: &[Sheet]) -> Vec<String> {
    report_chosen(analysis, &[], sheets)
}

/// [`report`] of a build of `chosen` (pairs of `analysis`): a chosen pair that was not built (a
/// round wall whose faces cover different parts of it) is named with the reason, a pair
/// built though something lies between its faces keeps its `blocked` note (and one filled over a
/// bore that narrows between its faces its `stepped` note, one whose faces overlap on only part
/// of them its `partial` note, and one a face of which could not be tested exactly its
/// `unchecked` note), and only the pairs neither chosen nor
/// built are counted as needing a decision.
pub fn report_chosen(analysis: &Analysis, chosen: &[Pair], sheets: &[Sheet]) -> Vec<String> {
    let mut out = Vec::new();
    for p in chosen.iter().filter(|p| !sheets.iter().any(|s| s.faces == p.faces)) {
        let why: Vec<&str> = p
            .notes
            .iter()
            .filter(|n| {
                n.starts_with("partial")
                    || n.starts_with("opening")
                    || n.starts_with("varying")
                    || n.starts_with("ends")
                    || (p.free.is_some() && n.starts_with("blocked"))
            })
            .map(String::as_str)
            .collect();
        let why = if why.is_empty() { "its faces do not cover the same part of the wall".to_string() } else { why.join("; ") };
        out.push(format!("the pair of faces {:?} was chosen but not built: {why}", p.faces));
    }
    let built: Vec<Pair> = analysis.pairs.iter().filter(|p| sheets.iter().any(|s| s.faces == p.faces)).cloned().collect();
    // Building a blocked pair builds it, but its sheet still spans what lies between its faces
    // (air beside a web, another wall): said for each one built, chosen or not (the pairs are
    // found from the sheets, so [`report`] says it too). So is a bore through both faces that
    // narrows between them (counterbores either side): the sheet fills it.
    let chosen_built = chosen.iter().filter(|p| sheets.iter().any(|s| s.faces == p.faces) && !built.iter().any(|b| b.faces == p.faces));
    for p in built.iter().chain(chosen_built) {
        for note in p.notes.iter().filter(|n| n.starts_with("blocked")) {
            out.push(format!("the sheet of faces {:?} was built though it is {note}", p.faces));
        }
        for note in p.notes.iter().filter(|n| n.starts_with("stepped")) {
            out.push(format!("the sheet of faces {:?} was built over a bore: {note}", p.faces));
        }
        // Faces that overlap on only part of the smaller one: the sheet covers that part alone,
        // and the rest of each face is in no sheet.
        for note in p.notes.iter().filter(|n| n.starts_with("partial")) {
            out.push(format!("the sheet of faces {:?} covers only part of them: {note}", p.faces));
        }
        // A face the exact tests could not read: nothing found between is no proof of nothing.
        for note in p.notes.iter().filter(|n| n.starts_with("unchecked")) {
            out.push(format!("the sheet of faces {:?} was built, but {note}", p.faces));
        }
        // A step or blockage the joint with a round wall accounts for: said again when this build
        // leaves that round wall out, or does not make this joint. Whether this joint was made is
        // read on this flat sheet, which names every joint with a round wall not made (an end of
        // the round sheet not carried to it included). The round sheet's own notes are not read:
        // they do not say which flat wall an end was not carried to, and a round sheet with two
        // ends may be joined to one flat wall and not the other.
        for (by, note) in &p.explained {
            let not_made = format!("a joint with the round wall of faces {by:?} was not made");
            let round_built = sheets.iter().any(|s| s.faces == *by && !s.collapsed);
            let flat_says_not = sheets.iter().any(|s| s.faces == p.faces && s.notes.iter().any(|n| n.starts_with(&not_made)));
            if round_built && !flat_says_not {
                continue;
            }
            let how = if note.starts_with("stepped") { "was built over a bore:" } else { "was built though it is" };
            out.push(format!(
                "the sheet of faces {:?} {how} {note} (the joint with the round wall of faces {by:?} that accounts for it is not made)",
                p.faces
            ));
        }
    }
    let c = completeness_of_sheets(analysis, sheets);
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (f, why) in &c.reported {
        // One line per kind of reason: the kind is the text before the face's own details in
        // brackets. An unchecked candidate keeps its details (which test could not be made, and
        // on which face): one line for each.
        let kind = if why.contains("(unchecked: ") { why.clone() } else { why.split(" (").next().unwrap_or(why).to_string() };
        match groups.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, faces)) => faces.push(*f),
            None => groups.push((kind, vec![*f])),
        }
    }
    for (kind, faces) in groups {
        let what = if kind.starts_with("curved") { format!("{kind} (bends, bores, bosses: the surface has gaps there)") } else { kind };
        out.push(format!("{} faces {:?}: {what}", faces.len(), faces));
    }
    if !c.bridged.is_empty() {
        out.push(format!(
            "{} root fillet faces {:?} were bridged to sharp wall joints (the fillet material is not modelled separately)",
            c.bridged.len(),
            c.bridged
        ));
    }
    let review: Vec<&Pair> = analysis
        .pairs
        .iter()
        .filter(|p| p.confidence == Confidence::Review && !chosen.iter().any(|c| c.faces == p.faces) && !built.iter().any(|b| b.faces == p.faces))
        .collect();
    if !review.is_empty() {
        out.push(format!("{} pairs need a decision (see their notes)", review.len()));
    }
    // A bend whose rounds are too far off concentric: no decision builds it, so its reason is said.
    for p in review.iter().filter(|p| p.is_round()) {
        for note in p.notes.iter().filter(|n| n.starts_with("varying")) {
            out.push(format!("the pair of faces {:?} is {note}", p.faces));
        }
    }
    let absorbed = sheets.iter().filter(|s| s.collapsed).count();
    if absorbed > 0 {
        out.push(format!("{absorbed} short walls lie within the plate they join and were absorbed into it (no sheet of their own)"));
    }
    for s in sheets.iter().filter(|s| !s.collapsed) {
        for note in s.notes.iter().filter(|n| n.starts_with("filled over")) {
            out.push(format!("the sheet of faces {:?} {note}", s.faces));
        }
        // A joint not made, a slight kink between two walls, a face closing the wall the sheet
        // was not moved onto: each keeps the sheet's own edge there. Or an edge left as chords.
        for note in s.notes.iter().filter(|n| {
            n.starts_with("a joint") || n.starts_with("it meets the sheet of faces") || n.starts_with("its edge where face") || *n == CHORDS
        }) {
            out.push(format!("the sheet of faces {:?}: {note}", s.faces));
        }
        // A wall that starts at the sheet's edge and stops inside it ([`surface_bodies`]): the
        // sheet is whole under it, so the two have no edge in common to be sewn along.
        if s.body.is_none() && (s.notes.iter().any(|n| n == RUNS_UNDER) || has_slit(s)) {
            out.push(format!(
                "the sheet of faces {:?} runs on under a wall that starts at its edge and stops inside it: the two lie together there, but are not sewn",
                s.faces
            ));
        }
        // A tapered wall's shell carries one thickness: the analyst decides whether that will do.
        // A freeform wall's sheet is within a proved bound of its mid-surface: said with it.
        for note in
            s.notes.iter().filter(|n| n.starts_with("a drafted wall") || n.starts_with("a freeform wall") || n.starts_with("a round wall between"))
        {
            out.push(format!("the sheet of faces {:?} is {note}", s.faces));
        }
    }
    out
}

/// Fails when `sheets` hold no sheet to build (each pair chosen is one not built yet, such as a
/// partial round wall), with `notes` (the build's [`report_chosen`]) saying why, rather than only
/// that there is no sheet.
pub fn something_built(sheets: &[Sheet], notes: &[String]) -> Result<()> {
    if sheets.iter().any(|s| !s.collapsed) {
        return Ok(());
    }
    let why = if notes.is_empty() { "no sheet could be made".to_string() } else { notes.join("; ") };
    Err(DocError::Invalid(format!("Midsurface: nothing to build: {why}")))
}

/// One surface body for `sheets`: each sheet a planar patch at its own corners, sewn where they
/// share an edge. Sheets that meet nowhere stay separate faces of the one body; edges that more
/// than two sheets meet along are left open (a T junction), which an FEA pre-processor merges.
pub fn surface_body(sheets: &[Sheet]) -> Result<Body> {
    only_body(surface_bodies(sheets, true)?)
}

/// [`surface_body`] with no sheet facing the opposite way to the one it runs on into across a seam
/// a wall's sheet stands on ([`stitch_sheets`]).
pub fn surface_body_facing_one_way(sheets: &[Sheet]) -> Result<Body> {
    only_body(bodies_and_patches(sheets, Some(Sew::OneWay))?.bodies)
}

/// The one body the sheets were sewn into.
fn only_body(mut bodies: Vec<Body>) -> Result<Body> {
    match (bodies.pop(), bodies.is_empty()) {
        (Some(b), true) => Ok(b),
        _ => Err(DocError::Invalid("midsurface: the sheets did not make one body".into())),
    }
}

/// A flat sheet's region with its holes inside its outline. A joint that trims a sheet where it
/// ran past the joint line can cut across a hole the pair carried: the kernel's exact boolean then
/// cuts the holes out of the outline (the sheet is notched there, or in pieces), rather than a
/// patch with a hole outside its outline. A region whose holes all lie inside is kept as it is.
fn holes_within(region: Region2, faces: [usize; 2]) -> Result<Vec<Region2>> {
    let slack = 1e-7;
    let what = |e| DocError::Invalid(format!("midsurface: the holes of the sheet of faces {faces:?}: {e}"));
    let outline = Region2 { outer: region.outer.ccw(), holes: Vec::new() };
    let holes = openings(&region);
    let outside: f64 =
        planar_regions_boolean(&holes, std::slice::from_ref(&outline), BoolOp::Cut, slack).map_err(what)?.iter().map(|r| r.area()).sum();
    if outside <= slack * slack {
        return Ok(vec![region]);
    }
    planar_regions_boolean(std::slice::from_ref(&outline), &holes, BoolOp::Cut, slack).map_err(what)
}

/// What [`build_at`] made.
#[derive(Clone, Debug)]
pub struct Built {
    pub bodies: Vec<Body>,
    /// What the sheets leave out, in words ([`report_chosen`]).
    pub notes: Vec<String>,
    /// The number of each face of the one body, where it is not its place in it: later steps keep a
    /// sheet by its number ([`by_wall`]).
    pub numbers: Option<Vec<usize>>,
}

/// The surface bodies of a Midsurface of `body` and what they leave out, in words
/// ([`report_chosen`]): the pairs [`analyze`] finds with `opts` whose faces hold `points`
/// ([`pairs_at`]), their sheets built as `build` says ([`sheets_with`]) and sewn when `sew`
/// ([`surface_bodies`]), facing one way with `one_way` ([`surface_body_facing_one_way`]).
///
/// With `bridge`, walls joined by a root fillet are carried to the sharp corner behind it, where their
/// sheets meet. Sheets that cannot be made or joined with the root fillets bridged are built without
/// bridging, each wall ending at its fillet, and the words say so ([`or_unbridged`]). Either way the sheets
/// of one body are numbered by their walls ([`by_wall`]), as an edit can change which of the two is
/// built. Work that was stopped ([`stopped`]) is passed on, never built again. Without `bridge`, as a
/// Midsurface saved before root fillets were bridged asks, each wall ends at its fillet.
///
/// # Errors
/// As [`analyze`], [`pairs_at`], [`sheets_with`] and [`surface_bodies`]; [`DocError::Invalid`] when there
/// is no sheet to build ([`something_built`]).
pub fn build_at(body: &Body, opts: &Options, points: &[[[f64; 3]; 2]], build: &Build, sew: bool, one_way: bool, bridge: bool) -> Result<Built> {
    let made = |analysis: &Analysis| -> Result<(Built, Vec<Patch>)> {
        let chosen = pairs_at(body, analysis, points)?;
        let (sheets, bodies) = sheets_and_bodies(body, &chosen, build, sew, one_way)?;
        let notes = report_chosen(analysis, &chosen, &sheets);
        something_built(&sheets, &notes)?;
        let (bodies, patches) = bodies?;
        Ok((Built { bodies, notes, numbers: None }, patches))
    };
    let analysis = analyze_with(body, opts, bridge)?;
    let fillets: Vec<usize> = analysis.leftovers.iter().filter(|l| matches!(l.reason, Reason::RootFillet { .. })).map(|l| l.face).collect();
    if fillets.is_empty() {
        return Ok(made(&analysis)?.0);
    }
    // Bridged sheets are refused where one can't be made, where they can't be sewn, or by the kernel's
    // check of the sewn body (where a wall stands on others in parts, a joint that would turn them over
    // is left open instead, and said so: [`left_open`]). An evaluation leaves that check to the end of
    // the feature, past the choice made here, so it runs with the sewing.
    let bridged = solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || made(&analysis)).0;
    let (built, patches) = or_unbridged(bridged, &fillets, || made(&analyze_with(body, opts, false)?))?;
    by_wall(built, &patches)
}

/// The sheets built with the root fillets of faces `fillets` `bridged`, or, where those were refused,
/// `without` bridging, which says so.
///
/// # Errors
/// Stopped work, never built again; those of `without`.
fn or_unbridged<T>(bridged: Result<(Built, T)>, fillets: &[usize], without: impl FnOnce() -> Result<(Built, T)>) -> Result<(Built, T)> {
    match bridged {
        Err(e @ DocError::Kernel(KernelError::Stopped(_))) => Err(e),
        Err(_) => {
            let (mut built, patches) = without()?;
            built.notes.push(format!(
                "{} root fillet faces {fillets:?} were not bridged: the sheets extended to the sharp corners could not be joined",
                fillets.len()
            ));
            Ok((built, patches))
        }
        Ok(made) => Ok(made),
    }
}

/// One sheet's patch of a surface body, before it is sewn.
#[derive(Clone)]
struct Patch {
    /// The number of the sheet, of those asked for.
    sheet: usize,
    /// The corners of its outline, and three points along each curved edge of it (a drafted wall's: its
    /// ends alone); none for a sheet that came as a body.
    corners: Vec<[f64; 3]>,
    body: Body,
}

/// A face of a body sewn from patches ([`sewn_sheets`]).
#[derive(Clone, Copy)]
struct SewnSheet {
    /// The number of its sheet, of those asked for.
    sheet: usize,
    /// A point of it, clear of its edges.
    at: Vec3,
    /// Whether the sewing turned it over: its patch faces the other way.
    turned: bool,
}

/// What each face of `body`, sewn from `patches`, is, in its face order: read from a point of each patch
/// and the way it faces there, as the kernel does not always say which patch a sewn face was. `None`
/// unless each patch is one face of the body and each face one patch.
///
/// # Errors
/// Stopped work.
fn sewn_sheets(body: &Body, patches: &[Patch]) -> Result<Option<Vec<SewnSheet>>> {
    let answer = |r: std::result::Result<Option<Vec3>, KernelError>| match r {
        Err(e @ KernelError::Stopped(_)) => Err(DocError::Kernel(e)),
        r => Ok(r.ok().flatten()),
    };
    let Ok(record) = body.try_record() else { return Ok(None) };
    let q = Query::new(record);
    let close = (body.size() * 1e-5).max(1e-5);
    let mut sheets: Vec<Option<SewnSheet>> = vec![None; body.face_count()];
    for patch in patches {
        let edge = patch.body.face_edge_polylines(0).into_iter().next().and_then(|edge| edge.first().copied());
        let Some(edge) = edge.filter(|_| patch.body.face_count() == 1) else { return Ok(None) };
        let Some(at) = answer(patch.body.face_point_clear_of_edges(0, edge, patch.body.size() * 1e-2))? else { return Ok(None) };
        let Some(faces) = answer(patch.body.face_normal_at(0, at))? else { return Ok(None) };
        // The face there that lies along the patch, not one that only crosses it at that point.
        let mut along: Option<(f64, usize)> = None;
        for (_, face) in q.faces_at(at, close) {
            let Some(normal) = answer(body.face_normal_at(face, at))? else { continue };
            let Some(cosine) = direction_cosine(normal.into(), faces.into()) else { continue };
            if cosine.abs() > 0.999 && along.is_none_or(|(best, _)| cosine.abs() > best.abs()) {
                along = Some((cosine, face));
            }
        }
        let Some((cosine, slot)) = along.and_then(|(cosine, face)| Some((cosine, sheets.get_mut(face)?))) else { return Ok(None) };
        if slot.replace(SewnSheet { sheet: patch.sheet, at, turned: cosine < 0.0 }).is_some() {
            return Ok(None);
        }
    }
    Ok(sheets.into_iter().collect())
}

/// `built` with each face of its one body numbered by the wall its sheet is of (the walls in the order
/// asked for, a further piece of a wall's sheet after them all), and facing the way the sheet was made
/// where it can. The sewing puts the sheets in an order, and turns some over, by which of them it joins
/// first, which a change of a dimension can change; a later step keeps a sheet by its number and builds
/// to the side it faces. Sheets joined two to an edge must face one way: they are turned together, the
/// way most of them were made, or the first of them where as many were made each way. Several bodies are
/// a sheet each, and keep their places; so does a body whose sheets cannot be told apart.
///
/// # Errors
/// Stopped work.
fn by_wall(mut built: Built, patches: &[Patch]) -> Result<Built> {
    let [body] = built.bodies.as_slice() else { return Ok(built) };
    let Some(mut sheets) = sewn_sheets(body, patches)? else { return Ok(built) };
    // A closed body is a solid, whose faces face out of it.
    let mut turn: Vec<Vec3> = Vec::new();
    for group in facing_together(body).into_iter().filter(|_| body.is_surface()) {
        let faces: Vec<SewnSheet> = group.iter().filter_map(|f| sheets.get(*f).copied()).collect();
        let over = faces.iter().filter(|s| s.turned).count();
        let first = faces.iter().min_by_key(|s| s.sheet).is_some_and(|s| s.turned);
        if 2 * over > faces.len() || (2 * over == faces.len() && first) {
            turn.extend(faces.iter().map(|s| s.at));
        }
    }
    if !turn.is_empty() {
        let turned = reverse_faces(body, &turn).map_err(|e| stop_or(e, |e| DocError::Invalid(format!("midsurface: turning the sheets: {e}"))))?;
        // Read again: the turned body may have its faces in another order.
        let Some(now) = sewn_sheets(&turned, patches)? else { return Ok(built) };
        sheets = now;
        built.bodies = vec![turned];
    }
    let mut taken: HashSet<usize> = HashSet::new();
    let mut more = patches.iter().map(|p| p.sheet + 1).max().unwrap_or(0)..;
    built.numbers = sheets.iter().map(|s| if taken.insert(s.sheet) { Some(s.sheet) } else { more.next() }).collect();
    Ok(built)
}

/// The faces of `body` in groups that must face one way: joined along edges only two faces meet on.
fn facing_together(body: &Body) -> Vec<Vec<usize>> {
    let faces = body.face_count();
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); faces];
    if let Ok(record) = body.try_record() {
        let q = Query::new(record);
        for e in 0..body.edge_count() {
            if let [fa, fb] = q.edge_faces(e).as_slice() {
                for (f, g) in [(*fa, *fb), (*fb, *fa)] {
                    if let Some(list) = beside.get_mut(f) {
                        list.push(g);
                    }
                }
            }
        }
    }
    let mut seen = vec![false; faces];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for start in 0..faces {
        let mut group: Vec<usize> = Vec::new();
        let mut next = vec![start];
        while let Some(f) = next.pop() {
            let Some(slot) = seen.get_mut(f).filter(|s| !**s) else { continue };
            *slot = true;
            group.push(f);
            next.extend(beside.get(f).into_iter().flatten());
        }
        if !group.is_empty() {
            groups.push(group);
        }
    }
    groups
}

/// The planar patches of the flat or curved `sheet`, its straight outline through `corners` and the
/// holes `more` beside its own (one with curved edges, as its joints left it, with the slots they
/// closed in it: [`joined_loops`]): one, or several where its holes cut the outline. `number` is the
/// sheet's.
fn sheet_patches(number: usize, sheet: &Sheet, corners: &[[f64; 3]], more: Vec<Loop2>) -> Result<Vec<Patch>> {
    let bad = |m: String| DocError::Invalid(format!("midsurface: {m}"));
    // The sheet's own frame: its corners and holes are read in it.
    let plane = sheet.frame;
    let frame = frame_of(&plane);
    // Corners the joints brought together are one corner.
    let pts = distinct_corners(&frame, corners)?;
    if !sheet.curved && pts.len() < 3 {
        return Err(bad(format!("the sheet of faces {:?} has fewer than three distinct corners", sheet.faces)));
    }
    // A drafted wall's curves were put in after the joints, up to where they left its straight sides.
    let joined = if sheet.curved && !sheet.rounded { joined_loops(sheet)? } else { None };
    // A curved outline no joint moved: its holes are where the pair put them.
    let as_paired = sheet.curved && !sheet.rounded && joined.is_none();
    let (outer, slots) = match joined {
        Some((outline, closed)) => (outline, sheet.asked.kept(closed).0),
        None if sheet.curved => (sheet.outline.clone(), more),
        None => (Loop2::polygon(&pts), more),
    };
    let mut region = Region2 { outer, holes: sheet.holes.clone() };
    region.holes.extend(slots);
    let regions = if as_paired || region.holes.is_empty() { vec![region] } else { holes_within(region, sheet.faces)? };
    let patch = |r: &Region2| patch_region(&plane, r).map_err(|e| stop_or(e, |e| bad(format!("sheet of faces {:?}: {e}", sheet.faces))));
    let corner = |s: &Seg2| ms::from_frame(&frame, [s.start().x, s.start().y]).map_err(ops_err("a sheet's corner"));
    let made = |r: &Region2| -> Result<Patch> {
        // Along a curved edge too, but for a drafted wall's: its chord may lie on a line the edge does not.
        let quarters = |s: &Seg2| -> Vec<Seg2> {
            if sheet.rounded || matches!(s, Seg2::Line { .. }) {
                return vec![*s];
            }
            let (a, b) = s.split_half();
            [a.split_half(), b.split_half()].into_iter().flat_map(|(a, b)| [a, b]).collect()
        };
        let corners = r.outer.segs.iter().flat_map(quarters).map(|s| corner(&s)).collect::<Result<_>>()?;
        Ok(Patch { sheet: number, corners, body: patch(r)? })
    };
    regions.iter().map(made).collect()
}

/// Where each sheet comes in the body sewn from `patches`: the place of its
/// first face. `None` where they do not sew, or the sewing keeps no history.
fn sewn_places(patches: &[Patch], sheets: usize) -> Option<Vec<usize>> {
    let refs: Vec<&Body> = patches.iter().map(|p| &p.body).collect();
    let mut places = vec![usize::MAX; sheets];
    for (at, patch) in stitch_order(&refs, 0.0).ok()??.into_iter().enumerate() {
        if let Some(place) = patches.get(patch).and_then(|p| places.get_mut(p.sheet)) {
            *place = (*place).min(at);
        }
    }
    Some(places)
}

/// The surface bodies of `sheets`: one, sewn where they meet, when `sew`; otherwise a body per
/// sheet, joined to none. Sheets that close up when sewn (a sealed hollow box's six walls) give a
/// solid, as every sewing does (`surface.stitch`): the same faces, with the side they bound.
pub fn surface_bodies(sheets: &[Sheet], sew: bool) -> Result<Vec<Body>> {
    Ok(bodies_and_patches(sheets, sew.then_some(Sew::InOrder))?.bodies)
}

/// How sheets are sewn.
#[derive(Clone, Copy)]
enum Sew {
    /// In the order they come ([`stitch`]).
    InOrder,
    /// None facing the opposite way to the one it runs on into ([`stitch_sheets`]).
    OneWay,
}

/// What is sewn: one sheet's patch, or some sewn already.
struct Piece {
    /// The sheet each face is of.
    of: Vec<usize>,
    /// The rank each face is numbered by, where they are ranked ([`stitch_ranked`]).
    rank: Vec<usize>,
    body: Body,
}

/// `pieces` sewn into one body, in the order they come: each face numbered by its rank when `ranked`.
/// With `stood` (a sheet stands on others in parts, [`Sheet::stood`]) two edges stay open where sewn
/// they would close a ring of sheets that turns over ([`stitch_two_sided`]).
fn sewn_into_one(pieces: &[&Piece], ranked: bool, sew: Sew, stood: bool) -> std::result::Result<Piece, KernelError> {
    let refs: Vec<&Body> = pieces.iter().map(|p| &p.body).collect();
    let mut rank: Vec<usize> = pieces.iter().flat_map(|p| p.rank.iter().copied()).collect();
    let body = match (ranked, sew) {
        _ if stood => stitch_two_sided(&refs, 0.0, ranked.then_some(rank.as_slice()), matches!(sew, Sew::OneWay))?,
        (true, _) => stitch_ranked(&refs, 0.0, &rank)?,
        (false, Sew::InOrder) => stitch(&refs, 0.0)?,
        (false, Sew::OneWay) => stitch_sheets(&refs, 0.0)?,
    };
    let from = |f: usize| {
        body.history()?.faces.get(f)?.origins.iter().find_map(|o| match o {
            FaceOrigin::Face { operand, face } => pieces.get(*operand)?.of.get(*face).copied(),
            _ => None,
        })
    };
    let of = (0..body.face_count()).map(|f| from(f).unwrap_or(usize::MAX)).collect();
    // Sewn along a line, they are one shell: its faces came in the order of their ranks.
    rank.sort_unstable();
    Ok(Piece { of, rank, body })
}

/// `pieces` with those to be sewn before the rest sewn: where a wall that stands on others in parts
/// ([`Sheet::stood`]) ends on a line with two of them in several pieces (a plate's two halves either
/// side of a wall over a slot), those two, so that they are joined at every piece and the wall at none
/// ([`ms::sewn_first`]). Left to one sewing, each piece joins the two it comes to first, and three
/// sheets joined two and two in turn face no one way. The two made one take the place of the first,
/// each face with its own rank. `outlines` holds the corners of each flat patch, by its place, and
/// whether its sheet stands on others in parts.
fn joined_first(pieces: Vec<Piece>, outlines: &[(usize, Vec<[f64; 3]>, bool)], ranked: bool) -> Result<Vec<Piece>> {
    if !outlines.iter().any(|(_, _, stood)| *stood) {
        return Ok(pieces);
    }
    let read: Vec<(&[[f64; 3]], bool)> = outlines.iter().map(|(_, corners, stood)| (corners.as_slice(), *stood)).collect();
    let pairs = ms::sewn_first(&read).map_err(ops_err("which sheets are sewn first"))?;
    // Where each patch is now, and what is there.
    let mut place: Vec<usize> = (0..pieces.len()).collect();
    let mut held: Vec<Option<Piece>> = pieces.into_iter().map(Some).collect();
    for [a, b] in pairs {
        let at = |n: usize| outlines.get(n).and_then(|(patch, ..)| place.get(*patch)).copied();
        let (Some(a), Some(b)) = (at(a), at(b)) else { continue };
        let (first, second) = (a.min(b), a.max(b));
        if first == second {
            continue;
        }
        let Some(with) = held.get_mut(second).and_then(Option::take) else { continue };
        if let Some(Some(piece)) = held.get_mut(first) {
            let sewn = sewn_into_one(&[piece, &with], ranked, Sew::InOrder, true);
            *piece = sewn.map_err(|e| stop_or(e, |e| DocError::Invalid(format!("midsurface: sewing the sheets either side of a wall: {e}"))))?;
        }
        for p in place.iter_mut().filter(|p| **p == second) {
            *p = first;
        }
    }
    Ok(held.into_iter().flatten().collect())
}

/// The notes on the `sheets` whose edges in `sewn` lie on another's and are not sewn to it, each with
/// its sheet: where slots or openings lie on both sides of a wall, its sheet can be joined to the
/// sheets on the one side of it only ([`stitch_two_sided`]). Said once of two sheets, on the one that
/// stands on the other. `tol` is the distance the edges were sewn at.
fn left_open(sewn: &Piece, sheets: &[Sheet], tol: f64) -> Result<Vec<(usize, String)>> {
    let q = Query::of(&sewn.body);
    let on_each_other = sewn.body.open_edges_on_each_other(tol);
    let on_each_other =
        on_each_other.map_err(|e| stop_or(e, |e| DocError::Invalid(format!("midsurface: reading the sewn sheets' open edges: {e}"))))?;
    let sheet_of = |e: usize| q.edge_faces(e).first().and_then(|f| sewn.of.get(*f)).copied().unwrap_or(usize::MAX);
    let stood = |k: usize| sheets.get(k).is_some_and(|s| s.stood);
    let mut pairs: Vec<[usize; 2]> = Vec::new();
    for [e, o] in on_each_other {
        let (k, l) = (sheet_of(e), sheet_of(o));
        let pair = if stood(k) == stood(l) {
            [k.min(l), k.max(l)]
        } else if stood(l) {
            [l, k]
        } else {
            [k, l]
        };
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    pairs.sort_unstable();
    let first = sheets.iter().position(|s| s.stood).unwrap_or(0);
    let note = |[k, l]: [usize; 2]| match (sheets.get(k), sheets.get(l)) {
        (Some(_), Some(other)) => (k, format!("a joint with the sheet of faces {:?} {MADE_IN_PART}", other.faces)),
        // (a sewing that kept no history of its faces)
        _ => (first, format!("a joint of two sheets {MADE_IN_PART}")),
    };
    Ok(pairs.into_iter().map(note).collect())
}

/// What [`left_open`] says of a joint.
const MADE_IN_PART: &str = "was made in part: sewn all along, the sheets would hang in a ring that turns over and face no one way (openings on both sides of a wall do that), so along part of their line the two edges lie on each other and are not sewn";

/// What [`bodies_and_patches`] made of the sheets.
struct Sewn {
    /// The one body sewn, or a body per patch.
    bodies: Vec<Body>,
    /// The patches they are made of, in order.
    patches: Vec<Patch>,
    /// What the sewing left open, each with its sheet ([`left_open`]).
    open: Vec<(usize, String)>,
}

/// [`surface_bodies`], sewn with `sew` (a body per patch without), with the patches they are made of
/// and what the sewing left open.
fn bodies_and_patches(sheets: &[Sheet], sew: Option<Sew>) -> Result<Sewn> {
    let bad = |m: String| DocError::Invalid(format!("midsurface: {m}"));
    let mut patches: Vec<Patch> = Vec::with_capacity(sheets.len());
    // The patches as an earlier release had them, `None` where they do not build: every slit left in,
    // and no side moved in parts ([`Sheet::earlier`]).
    let mut earlier: Option<Vec<Patch>> = Some(Vec::new());
    let mut differs = false;
    // The corners of each flat patch ([`Patch::corners`], for [`joined_first`]): the
    // sheet's own, or each piece's where its holes cut it into several.
    let mut outlines: Vec<(usize, Vec<[f64; 3]>, bool)> = Vec::new();
    for (k, sheet) in sheets.iter().enumerate().filter(|(_, s)| !s.collapsed) {
        if let Some(made) = &sheet.body {
            patches.push(Patch { sheet: k, corners: Vec::new(), body: made.clone() });
            if let Some(earlier) = &mut earlier {
                earlier.push(Patch { sheet: k, corners: Vec::new(), body: made.clone() });
            }
            continue;
        }
        // A polygon has three corners at least; a curved outline may be one arc (a full circle).
        if (sheet.curved && sheet.outline.segs.is_empty()) || (!sheet.curved && sheet.corners.len() < 3) {
            return Err(bad("a sheet needs an outline: three corners at least, or a curved edge".into()));
        }
        // A wall that starts at the sheet's edge and stops inside it leaves a slit in the outline
        // (both sides of its foot are on its halfway plane): the sheet runs on under it, whole. A
        // slot its foot runs over is a hole in it, unless holes are filled ([`slot_holes`]).
        let whole = if sheet.curved { None } else { ms::whole_outline(&sheet.corners).map_err(ops_err("a slit in a sheet's outline"))? };
        let corners = whole.as_ref().map_or(&sheet.corners, |whole| &whole.outline);
        let (slots, _) = slot_holes(sheet, whole.as_ref().map_or(&[][..], |whole| whole.holes.as_slice()))?;
        let made = sheet_patches(k, sheet, corners, slots)?;
        let read = match made.as_slice() {
            [_] if !sheet.curved || sheet.rounded => vec![corners],
            several => several.iter().map(|p| &p.corners).collect(),
        };
        let read = read.into_iter().enumerate().filter(|(_, corners)| corners.len() >= 3);
        outlines.extend(read.map(|(at, corners)| (patches.len() + at, corners.clone(), sheet.stood)));
        let same = whole.is_none() && sheet.earlier.is_none();
        differs |= !same;
        earlier = earlier.and_then(|mut earlier| {
            let (corners, outline) = sheet.earlier.as_ref().map_or((&sheet.corners, &sheet.outline), |(corners, outline)| (corners, outline));
            let then = if same {
                made.clone()
            } else if corners.is_empty() {
                Vec::new()
            } else {
                // (a drafted wall's round edges were short straight sides then)
                let curved = sheet.curved && !sheet.rounded;
                let was = Sheet { curved, rounded: false, corners: corners.clone(), outline: outline.clone(), ..sheet.clone() };
                sheet_patches(k, &was, corners, Vec::new()).ok()?
            };
            earlier.extend(then);
            Some(earlier)
        });
        patches.extend(made);
    }
    let (bodies, open) = match (patches.as_slice(), sew) {
        ([], _) => return Err(bad("no sheets to make a body of".into())),
        ([_], _) | (_, None) => (patches.iter().map(|p| p.body.clone()).collect(), Vec::new()),
        (_, Some(sew)) => {
            // Up to 0.71.0 a slit stayed in the sheet, sewn to its wall, and up to 0.75.0 a wall partly on
            // a plate was not sewn to it: the faces came in the order that gave. A saved design picks a
            // sheet by its number, so where the sheets sewed that way they keep those numbers (#39192).
            // No design of then has its sheets facing one way.
            let places = match sew {
                Sew::InOrder if differs => earlier.and_then(|earlier| sewn_places(&earlier, sheets.len())),
                _ => None,
            };
            let place = |k: usize| places.as_ref().and_then(|places| places.get(k)).copied().unwrap_or(usize::MAX);
            let pieces = patches.iter().map(|Patch { sheet, body, .. }| {
                let faces = body.face_count();
                Piece { of: vec![*sheet; faces], rank: vec![place(*sheet); faces], body: body.clone() }
            });
            let many = joined_first(pieces.collect(), &outlines, places.is_some())?;
            let refs: Vec<&Piece> = many.iter().collect();
            let stood = patches.iter().any(|p| sheets.get(p.sheet).is_some_and(|s| s.stood));
            let sewn = sewn_into_one(&refs, places.is_some(), sew, stood).map_err(|e| stop_or(e, |e| bad(format!("sewing the sheets: {e}"))))?;
            let distance = stitch_distance(&refs.iter().map(|p| &p.body).collect::<Vec<_>>(), 0.0);
            let open = if stood { left_open(&sewn, sheets, distance)? } else { Vec::new() };
            (vec![sewn.body], open)
        }
    };
    Ok(Sewn { bodies, patches, open })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use cad_values::{Loop2, Vec2};
    use solidcraft_kernel::extrude;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn rect(w: f64, h: f64) -> Region2 {
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)]), holes: vec![] }
    }

    fn block(w: f64, h: f64, t: f64) -> Body {
        extrude(&Plane::XY, &[rect(w, h)], 0.0, t).unwrap().pop().unwrap()
    }

    /// A block whose bottom side is a cubic from (0, 0) to (30, 0) with its two inner points `bulge`
    /// above and below the chord: with 5 it is an S whose middle lies on the chord, and its two edges
    /// are not straight; with 0 all twelve are.
    #[test]
    fn an_edge_is_straight_over_its_whole_length_not_at_its_middle_alone() {
        for (bulge, straight) in [(5.0, 10), (0.0, 12)] {
            let p = |x: f64, y: f64| Vec2::new(x, y);
            let bottom = Seg2::Cubic { p0: p(0.0, 0.0), p1: p(10.0, bulge), p2: p(20.0, -bulge), p3: p(30.0, 0.0) };
            let sides = [(p(30.0, 0.0), p(30.0, 20.0)), (p(30.0, 20.0), p(0.0, 20.0)), (p(0.0, 20.0), p(0.0, 0.0))];
            let segs = std::iter::once(bottom).chain(sides.map(|(a, b)| Seg2::Line { a, b })).collect();
            let body = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
            let q = Query::of(&body);
            let found = (0..body.edge_count()).filter(|e| straight_ends(&body, &q, *e).unwrap().is_some()).count();
            assert_eq!((body.edge_count(), found), (12, straight), "{bulge}");
        }
    }

    fn opts(max: f64) -> Options {
        Options { min_thickness: 0.0, max_thickness: max, min_aspect: 5.0, tolerance: 0.0, mid_tolerance: 0.0 }
    }

    fn rims(a: &Analysis) -> usize {
        a.leftovers.iter().filter(|l| matches!(l.reason, Reason::Rim { .. })).count()
    }

    #[test]
    fn a_plate_pairs_its_two_faces() {
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        let p = &a.pairs[0];
        assert!((p.thickness - 2.0).abs() < 1e-6, "{p:?}");
        assert!((p.overlap_area - 1200.0).abs() < 1e-3, "{p:?}");
        assert!((p.coverage - 1.0).abs() < 1e-6);
        assert_eq!(p.confidence, Confidence::High, "{p:?}");
        assert_eq!(p.filled_over, 0.0);
        // The four end faces are 2 wide, as thick as the wall they end: rims, not gaps.
        assert_eq!(a.leftovers.len(), 4, "{a:?}");
        assert_eq!(rims(&a), 4, "{a:?}");
        // The pick points lie on the pair's own faces: z = 2 and z = 0, inside 40 x 30.
        for (pt, f) in p.points.iter().zip(p.faces) {
            assert!(pt[2].abs() < 1e-9 || (pt[2] - 2.0).abs() < 1e-9, "{pt:?}");
            assert!(pt[0] > 0.0 && pt[0] < 40.0 && pt[1] > 0.0 && pt[1] < 30.0, "{pt:?} of face {f}");
        }
        let c = completeness(&a, &confident(&a));
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (2, 4, 0), "{c:?}");
        assert!(c.accounts_for_every_face());
        let built = sheets(&block(40.0, 30.0, 2.0), &a.pairs).unwrap();
        assert!(report(&a, &built).is_empty());
        // A pair built though a face could not be tested for blocking says so: the build is no
        // warning-free proof that nothing lies between its faces.
        let mut untested = a.clone();
        let note = "unchecked: face 7 could not be tested for blocking exactly".to_string();
        untested.pairs[0].notes.push(note.clone());
        for notes in [report(&untested, &built), report_chosen(&untested, &untested.pairs, &built)] {
            assert_eq!(notes.iter().filter(|n| n.ends_with(&note)).count(), 1, "{notes:?}");
        }
        // So does a pair built though its faces overlap on only part of the smaller one (two
        // skins shifted along each other): the rest of each face is in no sheet. The whole plate
        // above (coverage 1) has no such note and its report is empty.
        let mut shifted = a.clone();
        let note = "partial: the faces overlap on only 25% of the smaller one".to_string();
        shifted.pairs[0].notes.push(note.clone());
        for notes in [report(&shifted, &built), report_chosen(&shifted, &shifted.pairs, &built)] {
            assert_eq!(notes.iter().filter(|n| n.contains("covers only part") && n.ends_with(&note)).count(), 1, "{notes:?}");
        }
    }

    fn less(a: &Body, b: &Body) -> Body {
        solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap()
    }

    /// The thicknesses of `a`'s pairs that need no decision, and of those that do, thinnest first.
    fn settled(a: &Analysis) -> [Vec<f64>; 2] {
        [Confidence::High, Confidence::Review].map(|c| {
            let mut t: Vec<f64> = a.pairs.iter().filter(|p| p.confidence == c).map(|p| (p.thickness * 1e6).round() / 1e6).collect();
            t.sort_by(f64::total_cmp);
            t
        })
    }

    /// #44385: a 60 x 60 tube with 3 mm walls, 300 long and open at both ends. The pairs straight
    /// across it, 60 apart, run through its hollow: they left all four walls for a decision, and
    /// the default limit took them in.
    #[test]
    fn a_square_tubes_walls_do_not_compete_with_the_pairs_across_its_hollow() {
        let tube = less(&cuboid([0.0, 0.0, 0.0], [300.0, 60.0, 60.0]), &cuboid([-1.0, 3.0, 3.0], [301.0, 57.0, 57.0]));
        let a = analyze(&tube, &opts(probe_max_thickness(&tube))).unwrap();
        assert_eq!(settled(&a), [vec![3.0; 4], vec![60.0; 2]], "{:?}", a.pairs);
        // Half as much again as the walls.
        let limit = suggested_max_thickness(&tube, 0.0).unwrap().unwrap();
        assert!((limit - 4.5).abs() < 1e-9, "{limit}");
        assert_eq!(settled(&analyze(&tube, &opts(limit)).unwrap()), [vec![3.0; 4], vec![]]);
    }

    /// Two hollows side by side, 47 x 36 each behind 2 mm walls: either one's wall is less than two
    /// thirds of the pair 40 apart, both together are more.
    #[test]
    fn the_walls_of_two_hollows_side_by_side_do_not_compete_with_the_pair_across_both() {
        let bar = cuboid([0.0, 0.0, 0.0], [200.0, 100.0, 40.0]);
        let one = less(&bar, &cuboid([-1.0, 2.0, 2.0], [201.0, 49.0, 38.0]));
        let two = less(&one, &cuboid([-1.0, 51.0, 2.0], [201.0, 98.0, 38.0]));
        let a = analyze(&two, &opts(45.0)).unwrap();
        // Two walls above, two below, one at each side and the web.
        assert_eq!(settled(&a), [vec![2.0; 7], vec![40.0]], "{:?}", a.pairs);
    }

    /// A 20 x 20 x 2 void 2 mm under a 100 x 100 x 10 plate's face: the skin over it covers 400 of
    /// the plate's 10000 mm². It is no wall of its own, and the two stay a decision.
    #[test]
    fn the_skin_over_a_small_void_still_competes_with_the_plate() {
        let plate = less(&cuboid([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]), &cuboid([40.0, 40.0, 6.0], [60.0, 60.0, 8.0]));
        let a = analyze(&plate, &opts(12.0)).unwrap();
        assert_eq!(settled(&a), [vec![], vec![2.0, 6.0, 10.0]], "{:?}", a.pairs);
    }

    /// The same tube with 10 mm walls: they cover two thirds of the pairs across it.
    #[test]
    fn a_thick_square_tubes_walls_are_clear_too() {
        let tube = less(&cuboid([0.0, 0.0, 0.0], [300.0, 60.0, 60.0]), &cuboid([-1.0, 10.0, 10.0], [301.0, 50.0, 50.0]));
        let a = analyze(&tube, &opts(probe_max_thickness(&tube))).unwrap();
        assert_eq!(settled(&a), [vec![10.0; 4], vec![60.0; 2]], "{:?}", a.pairs);
    }

    /// A 72 x 72 x 6 void in the middle of a 100 x 100 x 10 plate: its 2 mm skins cover 5184 of
    /// 10000 mm², and the solid rim nearly as much. Two loose skins are not the whole of it.
    #[test]
    fn the_skins_of_a_void_inside_a_wide_rim_still_compete_with_the_plate() {
        let plate = less(&cuboid([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]), &cuboid([14.0, 14.0, 2.0], [86.0, 86.0, 8.0]));
        let a = analyze(&plate, &opts(12.0)).unwrap();
        assert_eq!(settled(&a), [vec![], vec![2.0, 2.0, 10.0]], "{:?}", a.pairs);
    }

    /// A pad on a 100 x 100 x 2 plate, 3 high: the plate's pair is filled over the pad's foot, where
    /// the material goes on. That is no hollow, however large the pad.
    #[test]
    fn a_plate_still_competes_with_the_pad_on_it() {
        for (lo, hi) in [(25.0, 75.0), (2.0, 98.0)] {
            let plate = cuboid([0.0, 0.0, 0.0], [100.0, 100.0, 2.0]);
            let a = analyze(&union(&plate, &cuboid([lo, lo, 2.0], [hi, hi, 5.0])), &opts(8.0)).unwrap();
            assert_eq!(settled(&a), [vec![], vec![2.0, 5.0]], "{lo}: {:?}", a.pairs);
        }
    }

    /// A 300 x 300 x 2 plate with a 20 x 20 tube under it, 100 long and open at both ends, the plate
    /// its fourth wall, and a pad on it, 3 high. The pair across the tube is small enough for a patch
    /// on the plate, but no longer competes with it: it says nothing of the pad. A pad on a ninth of
    /// the plate leaves it for a decision, one of 10 x 10 doesn't.
    #[test]
    fn a_tube_under_a_plate_does_not_change_what_a_pad_on_it_means() {
        let plate = cuboid([0.0, 0.0, 0.0], [300.0, 300.0, 2.0]);
        let channel = less(&cuboid([200.0, 100.0, -18.0], [220.0, 200.0, 0.0]), &cuboid([202.0, 99.0, -16.0], [218.0, 201.0, 1.0]));
        let part = union(&plate, &channel);
        // The tube's bottom and sides; the pairs across it, both ways.
        let (tube, across) = ([2.0; 3], [20.0; 2]);
        let large = analyze(&union(&part, &cuboid([20.0, 20.0, 2.0], [120.0, 120.0, 5.0])), &opts(21.0)).unwrap();
        assert_eq!(settled(&large), [tube.to_vec(), [&[2.0, 5.0][..], &across].concat()], "{:?}", large.pairs);
        // The small pad's sides are 10 apart.
        let small = analyze(&union(&part, &cuboid([20.0, 20.0, 2.0], [30.0, 30.0, 5.0])), &opts(21.0)).unwrap();
        assert_eq!(settled(&small), [[&[2.0][..], &tube].concat(), [&[5.0, 10.0, 10.0][..], &across].concat()], "{:?}", small.pairs);
    }

    /// A closed channel round a solid core in a 100 x 100 x 10 plate, 86 x 86 outside and 60 x 60
    /// inside: the skins over it reach over 7396 of the plate's 10000 mm² with the core, but hide a
    /// hollow over 3796 only.
    #[test]
    fn the_skins_over_a_channel_round_a_solid_core_still_compete_with_the_plate() {
        let ring = less(&cuboid([7.0, 7.0, 2.0], [93.0, 93.0, 8.0]), &cuboid([20.0, 20.0, 1.0], [80.0, 80.0, 9.0]));
        let a = analyze(&less(&cuboid([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]), &ring), &opts(12.0)).unwrap();
        // The skins, the plate's four sides 7 from the channel's, and the plate.
        assert_eq!(settled(&a), [vec![], [vec![2.0; 2], vec![7.0; 4], vec![10.0]].concat()], "{:?}", a.pairs);
    }

    /// A 50 x 50 pocket in a 60 x 60 x 10 plate, its floor 2 mm thick: open on one side, so the
    /// plate's pair crosses no hollow there. Which of the two to build stays a decision, though the
    /// floor covers more than half of the plate.
    #[test]
    fn the_floor_of_a_wide_pocket_still_competes_with_the_plate() {
        let plate = less(&cuboid([0.0, 0.0, 0.0], [60.0, 60.0, 10.0]), &cuboid([5.0, 5.0, 2.0], [55.0, 55.0, 11.0]));
        let a = analyze(&plate, &opts(12.0)).unwrap();
        let both: Vec<_> = a.pairs.iter().filter(|p| p.notes.iter().any(|n| n.starts_with("competes"))).map(|p| p.thickness.round()).collect();
        assert!(both.contains(&2.0) && both.contains(&10.0), "{:?}", a.pairs);
    }

    #[test]
    fn a_chunky_block_is_offered_for_review() {
        let a = analyze(&block(40.0, 30.0, 20.0), &opts(25.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        assert_eq!(a.pairs[0].confidence, Confidence::Review);
        assert!(a.pairs[0].notes.iter().any(|n| n.starts_with("chunky")), "{a:?}");
        // Not built, so its faces and rims are reported, each with a reason.
        let c = completeness(&a, &confident(&a));
        assert_eq!(c.reported.len(), 6, "{c:?}");
        assert!(c.accounts_for_every_face());
    }

    #[test]
    fn nothing_in_range_pairs_nothing() {
        let a = analyze(&block(40.0, 30.0, 20.0), &opts(5.0)).unwrap();
        assert!(a.pairs.is_empty());
        assert_eq!(a.leftovers.len(), 6);
        assert!(a.leftovers.iter().all(|l| matches!(l.reason, Reason::OutOfRange { .. })), "{a:?}");
    }

    /// The area of a planar polygon of 3D corners.
    fn area(corners: &[[f64; 3]]) -> f64 {
        let v = |c: [f64; 3]| Vec3::new(c[0], c[1], c[2]);
        let mut sum = Vec3::new(0.0, 0.0, 0.0);
        for i in 0..corners.len() {
            sum += v(corners[i]).cross(v(corners[(i + 1) % corners.len()]));
        }
        sum.len() * 0.5
    }

    fn l_bracket() -> Body {
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 2.0), Vec2::new(2.0, 2.0), Vec2::new(2.0, 30.0), Vec2::new(0.0, 30.0)];
        extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
    }

    #[test]
    fn a_plates_sheet_is_its_faces_shared_area_halfway_between() {
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let s = sheets(&block(40.0, 30.0, 2.0), &a.pairs).unwrap();
        assert_eq!(s.len(), 1, "{s:?}");
        assert!((area(&s[0].corners) - 1200.0).abs() < 1e-6, "{s:?}");
        assert!(s[0].corners.iter().all(|c| (c[2] - 1.0).abs() < 1e-9), "{s:?}");
        assert!((s[0].thickness - 2.0).abs() < 1e-9);
    }

    #[test]
    fn an_l_brackets_sheets_meet_on_the_joint_and_total_the_closed_form() {
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        // Before joining: 38 x 20 and 28 x 20.
        let mut areas: Vec<f64> = a.pairs.iter().map(|p| p.overlap_area).collect();
        areas.sort_by(f64::total_cmp);
        assert!((areas[0] - 560.0).abs() < 1e-6 && (areas[1] - 760.0).abs() < 1e-6, "{areas:?}");
        // Joined: 39 x 20 and 29 x 20 = w (L1 + L2 - t) = 20 x 68 = 1360.
        let s = sheets(&bracket, &a.pairs).unwrap();
        assert_eq!(s.len(), 2, "{s:?}");
        let total: f64 = s.iter().map(|x| area(&x.corners)).sum();
        assert!((total - 1360.0).abs() < 1e-6, "{total} {s:?}");
        // Both sheets reach the line x = 1, y = 1.
        for sheet in &s {
            assert!(sheet.corners.iter().any(|c| (c[0] - 1.0).abs() < 1e-9 && (c[1] - 1.0).abs() < 1e-9), "{sheet:?}");
        }
        // Listed as an L on that line, the bracket's full depth.
        let listed = flat_joints_as_built(&bracket, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(made_between(&listed, [1.0, 1.0, 0.0], [1.0, 1.0, 20.0]), (WallsMeet::Corner, vec![0, 1]));
    }

    #[test]
    fn an_l_brackets_rims_are_its_leg_ends_and_its_two_l_shaped_ends() {
        // 6 profile sides and 2 ends: 4 faces in the two pairs; the two leg tips (2 wide) and the
        // two L-shaped ends (2 wide all along) lie within the legs' walls.
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        assert_eq!(a.faces, 8);
        assert_eq!(rims(&a), 4, "{:?}", a.leftovers);
        let c = completeness(&a, &a.pairs);
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (4, 4, 0), "{c:?}");
    }

    #[test]
    fn a_plates_sheet_becomes_a_surface_body_that_exports() {
        let plate = block(40.0, 30.0, 2.0);
        let a = analyze(&plate, &opts(5.0)).unwrap();
        let body = surface_body(&sheets(&plate, &a.pairs).unwrap()).unwrap();
        assert!(body.is_surface());
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 1200.0).abs() < 1e-6, "{m:?}");
        assert_eq!(m.faces, 1);
        let step = solidcraft_kernel::step_export(&[&body], "SolidCraft").unwrap();
        assert!(step.contains("FACE"), "{}", &step[..step.len().min(400)]);
    }

    #[test]
    fn a_small_plate_no_joint_moved_keeps_its_sheet_in_a_large_body() {
        // A strip 20000 x 20 x 0.2 and, apart from it, a plate 1 x 1 x 0.1 at (0..1, 100..101):
        // one body about 20000 across, so the matching distance is 100 x 20000e-6 = 2 mm and the
        // collapse cutoff 4 mm². The plate's 1 mm² sheet is under it, but no joint moved it (it
        // meets nothing): it is no rib absorbed into a wall and stays. With a 0.5 limit the two
        // plates are the only pairs (the rims face each other 1 and 20 mm apart): 400000 + 1 mm².
        let strip = block(20000.0, 20.0, 0.2);
        let square = Loop2::polygon(&[Vec2::new(0.0, 100.0), Vec2::new(1.0, 100.0), Vec2::new(1.0, 101.0), Vec2::new(0.0, 101.0)]);
        let small = extrude(&Plane::XY, &[Region2 { outer: square, holes: vec![] }], 0.0, 0.1).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&strip, &small, BoolOp::Union).unwrap().unwrap();
        let a = analyze(&part, &opts(0.5)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        let s = sheets(&part, &a.pairs).unwrap();
        let plate = s.iter().find(|x| (x.thickness - 0.1).abs() < 1e-9).unwrap_or_else(|| panic!("{s:?}"));
        assert!(!plate.collapsed, "{plate:?}");
        let total: f64 = surface_bodies(&s, false).unwrap().iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum();
        assert!((total - 400_001.0).abs() < 1e-6, "{total}");
    }

    #[test]
    fn an_l_brackets_sheets_sew_into_one_surface_body() {
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        let s = sheets(&bracket, &a.pairs).unwrap();
        let body = surface_body(&s).unwrap();
        assert!(body.is_surface());
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 1360.0).abs() < 1e-6, "{m:?}");
        assert_eq!(m.faces, 2, "{m:?}");
        // Two sheets of four edges share one: seven edges, six on the boundary.
        assert_eq!(m.edges, 7, "{m:?}");
        assert_eq!(body.open_edge_count().unwrap(), 6);
        // Not sewn: a body per sheet, the same area.
        let apart = surface_bodies(&s, false).unwrap();
        assert_eq!(apart.len(), 2);
        let total: f64 = apart.iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum();
        assert!((total - 1360.0).abs() < 1e-6, "{total}");
    }

    #[test]
    fn a_hole_through_a_plate_is_carried_to_its_surface_round() {
        let hole = Loop2::circle(Vec2::new(20.0, 15.0), 5.0);
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![hole] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&plate, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        assert_eq!(a.pairs[0].confidence, Confidence::High, "{a:?}");
        let expected = 1200.0 - PI * 25.0;
        assert!((a.pairs[0].overlap_area - expected).abs() < 1e-6, "{:?}", a.pairs[0]);
        assert_eq!(a.pairs[0].filled_over, 0.0, "a hole through both faces is no one-sided opening");
        // The bore (2 tall) is a rim of the plate, as its four ends are.
        let c = completeness(&a, &a.pairs);
        assert!(c.reported.is_empty() && c.accounts_for_every_face(), "{c:?} {:?}", a.leftovers);
        let s = sheets(&plate, &a.pairs).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].holes.len(), 1);
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert_eq!(m.faces, 1);
        assert!((m.area - expected).abs() < 0.05, "{} vs {expected}", m.area);
        let open = body.open_edge_count().unwrap();
        assert_eq!(open, m.edges);
        assert!(open >= 5, "{open}");
        // Holes up to 10 across filled over on request (the hole is 10 across): the full 1200.
        let filled = sheets_with(&plate, &a.pairs, &Build { carry_holes: true, suppress_holes_below: 10.5 }).unwrap();
        assert!(filled[0].holes.is_empty());
        let m = solidcraft_kernel::measure(&surface_body(&filled).unwrap()).unwrap();
        assert!((m.area - 1200.0).abs() < 1e-6, "{m:?}");
        let kept = sheets_with(&plate, &a.pairs, &Build { carry_holes: true, suppress_holes_below: 9.5 }).unwrap();
        assert_eq!(kept[0].holes.len(), 1);
    }

    /// The half-wall search as it was before [`HalfWalls`] kept each sample's answer: every search
    /// asks the kernel's wall test afresh for each point of `pool`, counted in `asks`.
    fn half_wall_search_as_before(
        pool: &[([f64; 3], usize)],
        a: &Flat,
        mid: &OutwardPlane,
        gap: f64,
        shared: &[Region2],
        margin: f64,
        asks: &mut usize,
    ) -> Option<[f64; 3]> {
        let margin = margin.min(gap * 0.25);
        let half = gap * 0.5 - margin;
        let [x, y, z] = mid.outward;
        let halves = [
            Wall::Flat { face: *mid, thickness: half },
            Wall::Flat { face: OutwardPlane { point: mid.point, outward: [-x, -y, -z] }, thickness: half },
        ];
        let frame = frame_of(&a.plane);
        pool.iter().map(|(p, _)| *p).find(|s| {
            let inside = halves.iter().any(|w| {
                *asks += 1;
                ms::wall_holds(w, std::slice::from_ref(s), 0.0).unwrap_or(false)
            });
            inside && ms::in_frame(&frame, *s).is_ok_and(|[u, v]| shared.iter().any(|r| well_inside(r, Vec2::new(u, v), margin)))
        })
    }

    #[test]
    fn half_walls_find_what_each_search_found_before_and_test_each_point_once() {
        // A wall 2 thick between z = 0 and z = 2 (halfway plane z = 1), read in the XY frame.
        let a = Flat { plane: Plane::XY, out: Vec3::new(0.0, 0.0, 1.0), region: rect(40.0, 30.0) };
        let mid = OutwardPlane { point: [0.0, 0.0, 1.0], outward: [0.0, 0.0, 1.0] };
        let (gap, margin) = (2.0, 0.1);
        let mut seed = 28_829_u64;
        let mut unit = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut samples: Vec<([f64; 3], usize)> = (0..400).map(|e| ([40.0 * unit(), 30.0 * unit(), 3.0 * unit() - 0.5], e)).collect();
        // Points exactly at the halves' ends (the margin from either face), on the halfway plane
        // and on the faces, a duplicate under another edge, and points the kernel refuses (not
        // finite, huge): never between.
        let edge_cases = [[10.0, 12.0, 0.1], [11.0, 12.0, 1.9], [12.0, 12.0, 1.0], [13.0, 12.0, 0.0], [14.0, 12.0, 2.0], [15.0, 12.0, f64::NAN]];
        for (i, p) in edge_cases.into_iter().enumerate() {
            samples.insert(37 * i, (p, 1000 + i));
        }
        samples.extend([(samples[37].0, 2000), ([f64::INFINITY, 5.0, 1.0], 2001), ([1e300, 5.0, 1.0], 2002)]);
        let mut walls = HalfWalls::new(&samples, &a, &mid, gap, margin);
        let mut before = 0;
        HALF_WALL_ASKS.with(|n| n.set(0));
        for k in 0..60 {
            // Mostly an opening's size, where little is found; every tenth the whole face, and
            // once round the points above.
            let (cx, cy, r) = match k {
                5 => (12.5, 12.0, 3.5),
                _ if k % 10 == 0 => (40.0 * unit(), 30.0 * unit(), 60.0),
                _ => (40.0 * unit(), 30.0 * unit(), 0.5 + 2.0 * unit()),
            };
            let shared = [Region2 { outer: Loop2::circle(Vec2::new(cx, cy), r), holes: vec![] }];
            // A bore's own points, left out of the search.
            let skip: Vec<[f64; 3]> = samples.iter().map(|(p, _)| *p).filter(|_| unit() < 0.1).collect();
            let pool: Vec<([f64; 3], usize)> = samples.iter().filter(|(p, _)| !skip.contains(p)).copied().collect();
            let old = half_wall_search_as_before(&pool, &a, &mid, gap, &shared, margin, &mut before);
            let new = walls.first(&shared, &skip);
            assert_eq!(old.map(|p| p.map(f64::to_bits)), new.map(|p| p.map(f64::to_bits)), "search {k}");
        }
        let now = HALF_WALL_ASKS.with(std::cell::Cell::get);
        assert!(now <= 2 * samples.len(), "{now} tests for {} points", samples.len());
        println!("half-wall tests over 60 searches of {} points: {before} before, {now} now", samples.len());
        assert!(before >= 10 * now, "{before} tests before, {now} now");
    }

    #[test]
    fn a_plate_with_a_grid_of_holes_tests_each_edge_point_once_not_once_per_hole() {
        // A plate 100 x 100 x 4 with 4 x 4 holes of radius 3: one flat pair, 16 mouths, each
        // searched for an edge between the faces, then the whole sheet.
        let holes = (0..16_u32).map(|i| Loop2::circle(Vec2::new(20.0 + 20.0 * f64::from(i % 4), 20.0 + 20.0 * f64::from(i / 4)), 3.0)).collect();
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(100.0, 100.0).outer, holes }], 0.0, 4.0).unwrap().pop().unwrap();
        HALF_WALL_ASKS.with(|n| n.set(0));
        let a = analyze(&plate, &opts(5.0)).unwrap();
        let asks = HALF_WALL_ASKS.with(std::cell::Cell::get);
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        let p = &a.pairs[0];
        assert_eq!(p.confidence, Confidence::High, "{p:?}");
        assert!((p.overlap_area - (10_000.0 - 16.0 * 9.0 * PI)).abs() < 1e-6, "{p:?}");
        // At most both halves per edge point (9 per edge), once for the pair. Asked afresh, the
        // 17 searches each passed over every point.
        let points = 9 * plate.edge_count();
        println!("half-wall tests for 16 holes: {asks} for {points} edge points");
        assert!(asks > 0 && asks <= 2 * points, "{asks} tests for {points} points");
    }

    #[test]
    fn half_wall_searches_over_regions_with_holes_find_what_they_found_before() {
        // The wall of the half-wall test above, searched over its face less holes, as a sheet's
        // region is: up to 30 holes placed at random (fixed seed), some points left out.
        let a = Flat { plane: Plane::XY, out: Vec3::new(0.0, 0.0, 1.0), region: rect(40.0, 30.0) };
        let mid = OutwardPlane { point: [0.0, 0.0, 1.0], outward: [0.0, 0.0, 1.0] };
        let (gap, margin) = (2.0, 0.1);
        let mut seed = 2_995_001_u64;
        let mut unit = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let samples: Vec<([f64; 3], usize)> = (0..300).map(|e| ([40.0 * unit(), 30.0 * unit(), 3.0 * unit() - 0.5], e)).collect();
        let mut walls = HalfWalls::new(&samples, &a, &mid, gap, margin);
        let mut asks = 0;
        for k in 0..30_u32 {
            let holes = (0..=k).map(|_| Loop2::circle(Vec2::new(40.0 * unit(), 30.0 * unit()), 0.5 + 4.0 * unit())).collect();
            let shared = [Region2 { outer: rect(40.0, 30.0).outer, holes }];
            let skip: Vec<[f64; 3]> = samples.iter().map(|(p, _)| *p).filter(|_| unit() < 0.3).collect();
            let pool: Vec<([f64; 3], usize)> = samples.iter().filter(|(p, _)| !skip.contains(p)).copied().collect();
            let old = half_wall_search_as_before(&pool, &a, &mid, gap, &shared, margin, &mut asks);
            let new = walls.first(&shared, &skip);
            assert_eq!(old.map(|p| p.map(f64::to_bits)), new.map(|p| p.map(f64::to_bits)), "search {k}");
        }
    }

    #[test]
    fn a_plate_with_a_grid_of_holes_makes_each_loop_polyline_once_per_search() {
        // The plate above: 16 mouths searched for an edge between the faces, then the sheet with
        // its 16 holes. The old test of each point and the new one give the same analysis and
        // the same sheets.
        let holes = (0..16_u32).map(|i| Loop2::circle(Vec2::new(20.0 + 20.0 * f64::from(i % 4), 20.0 + 20.0 * f64::from(i / 4)), 3.0)).collect();
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(100.0, 100.0).outer, holes }], 0.0, 4.0).unwrap().pop().unwrap();
        let run = |before: bool| {
            TESTED_AS_BEFORE.with(|s| s.set(before));
            LOOPS_PREPARED.with(|n| n.set(0));
            POINTS_TESTED.with(|n| n.set(0));
            let a = analyze(&plate, &opts(5.0)).unwrap();
            TESTED_AS_BEFORE.with(|s| s.set(false));
            let made = (LOOPS_PREPARED.with(std::cell::Cell::get), POINTS_TESTED.with(std::cell::Cell::get));
            let built = sheets(&plate, &a.pairs).unwrap();
            (format!("{a:?}"), format!("{built:?}"), made)
        };
        let (before, before_sheets, _) = run(true);
        let (now, now_sheets, (polylines, tests)) = run(false);
        assert_eq!(now, before);
        assert_eq!(now_sheets, before_sheets);
        // Each search makes its regions' polylines once: a mouth's circle, then the sheet's
        // outline and its 16 holes. Before, each point tested made at least the outline's.
        println!("loop polylines for 16 holes: {polylines} now, at least {tests} before ({tests} points tested)");
        assert!(polylines > 0 && polylines <= 16 + 17, "{polylines}");
        assert!(tests >= 10 * polylines, "{tests} points tested, {polylines} polylines");
    }

    #[test]
    fn a_sheet_trimmed_across_its_hole_is_notched_not_left_with_a_hole_outside_it() {
        // A plate 40 x 30 x 2 with a hole of radius 2 through it at (36, 15): one sheet carrying
        // the hole. Its outline's x = 40 side moved to x = 36, as a joint trimming the sheet
        // moves an edge, runs through the hole's centre: the sheet is 36 x 30 less the half of
        // the hole inside it, 1080 - 2 pi (the whole hole taken off would be 1080 - 4 pi).
        let hole = Loop2::circle(Vec2::new(36.0, 15.0), 2.0);
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![hole] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&plate, &opts(5.0)).unwrap();
        let mut s = sheets(&plate, &a.pairs).unwrap();
        assert!(s.len() == 1 && s[0].holes.len() == 1, "{s:?}");
        for c in &mut s[0].corners {
            if (c[0] - 40.0).abs() < 1e-9 {
                c[0] = 36.0;
            }
        }
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        let expected = 1080.0 - 2.0 * PI;
        assert!((m.area - expected).abs() < 0.05, "{} vs {expected}", m.area);
    }

    #[test]
    fn a_boss_on_a_plate_is_filled_over_and_reported_not_left_as_a_hole() {
        // A plate 40 x 30 x 2 and a boss of radius 5, 8 tall, on its top at (20, 15): the top face
        // has an opening where the boss stands, the bottom none. The sheet covers all 1200 mm²,
        // filled over the boss's foot of 25 pi.
        let plate = block(40.0, 30.0, 2.0);
        let boss =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(20.0, 15.0), 5.0), holes: vec![] }], 2.0, 8.0).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        assert!((flat[0].overlap_area - 1200.0).abs() < 1e-6, "{:?}", flat[0]);
        assert!((flat[0].filled_over - 25.0 * PI).abs() < 1e-3, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert!(s.iter().all(|x| x.holes.is_empty()), "{s:?}");
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("filled over")), "{notes:?}");
        // The boss's side and top are reported, not silently dropped.
        let c = completeness(&a, &confident(&a));
        assert!(c.accounts_for_every_face());
        assert!(c.reported.len() >= 2, "{c:?}");
    }

    #[test]
    fn a_round_plate_gives_a_round_sheet() {
        let disc =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 20.0), holes: vec![] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&disc, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        let s = sheets(&disc, &a.pairs).unwrap();
        assert_eq!(s.len(), 1);
        assert!(s[0].curved);
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        let expected = PI * 400.0;
        assert!((m.area - expected).abs() < 0.05, "{} vs {expected}", m.area);
        // The round side, 2 tall, is the disc's rim: nothing is missing.
        let c = completeness(&a, &a.pairs);
        assert!(c.reported.is_empty(), "{c:?}");
    }

    #[test]
    fn a_tubes_wall_becomes_the_cylinder_halfway_between_its_faces() {
        // Outer radius 10, bore radius 8, 50 long: wall 2, mid radius 9, area 2 pi 9 50.
        let tube = extrude(
            &Plane::XY,
            &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 10.0), holes: vec![Loop2::circle(Vec2::new(0.0, 0.0), 8.0)] }],
            0.0,
            50.0,
        )
        .unwrap()
        .pop()
        .unwrap();
        let a = analyze(&tube, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{a:?}");
        assert!((round[0].thickness - 2.0).abs() < 1e-9, "{:?}", round[0]);
        assert_eq!(round[0].confidence, Confidence::High, "{:?}", round[0]);
        let expected = 2.0 * PI * 9.0 * 50.0;
        assert!((round[0].overlap_area - expected).abs() < expected * 1e-3, "{} vs {expected}", round[0].overlap_area);
        // The pick points lie on radius 10 and 8.
        let radii: Vec<f64> = round[0].points.iter().map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt()).collect();
        assert!(radii.iter().any(|r| (r - 10.0).abs() < 1e-6) && radii.iter().any(|r| (r - 8.0).abs() < 1e-6), "{radii:?}");
        let s = sheets(&tube, &confident(&a)).unwrap();
        assert_eq!(s.len(), 1);
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - expected).abs() < expected * 2e-3, "{} vs {expected}", m.area);
        assert!(body.is_surface());
        // The two end rings lie between radii 8 and 10: rims.
        let c = completeness(&a, &confident(&a));
        assert!(c.reported.is_empty() && c.rims.len() == 2, "{c:?}");
    }

    #[test]
    fn a_quarter_round_bend_gives_its_mid_radius_sheet() {
        // A sheet bent a quarter turn: inside radius 3, outside 5, 20 wide; wall 2, mid radius 4.
        let section = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(0.0, 3.0) },
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 3.0, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(3.0, 0.0), b: Vec2::new(5.0, 0.0) },
            ],
        };
        let bend = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&bend, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{a:?}");
        assert_eq!(round[0].confidence, Confidence::High, "{:?}", round[0]);
        let expected = 4.0 * FRAC_PI_2 * 20.0;
        assert!((round[0].overlap_area - expected).abs() < expected * 1e-3, "{} vs {expected}", round[0].overlap_area);
        let s = sheets(&bend, &confident(&a)).unwrap();
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - expected).abs() < expected * 2e-3, "{} vs {expected}", m.area);
        assert!(!report(&a, &s).iter().any(|n| n.contains("curved")), "{:?}", report(&a, &s));
    }

    /// A sheet 2 thick, 20 wide (along z): a flat leg 30 long on y = 0..2 (x -30..0), a quarter
    /// bend about (0, 5) of inside radius 3 and outside 5, and a flat leg 25 long on x = 3..5
    /// (y 5..30).
    fn leg_bend_leg() -> Body {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let section = Loop2 {
            segs: vec![
                Seg2::Line { a: p(-30.0, 0.0), b: p(0.0, 0.0) },
                Seg2::Arc { center: p(0.0, 5.0), radius: 5.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
                Seg2::Line { a: p(5.0, 5.0), b: p(5.0, 30.0) },
                Seg2::Line { a: p(5.0, 30.0), b: p(3.0, 30.0) },
                Seg2::Line { a: p(3.0, 30.0), b: p(3.0, 5.0) },
                Seg2::Arc { center: p(0.0, 5.0), radius: 3.0, start: 0.0, sweep: -FRAC_PI_2 },
                Seg2::Line { a: p(0.0, 2.0), b: p(-30.0, 2.0) },
                Seg2::Line { a: p(-30.0, 2.0), b: p(-30.0, 0.0) },
            ],
        };
        extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
    }

    #[test]
    fn a_leg_a_bend_and_a_leg_give_their_developed_area_sewn_at_the_tangent_lines() {
        // Mid-surface: the legs' 30 and 25 at y = 1 and x = 4, and the bend's quarter of radius 4
        // (2 pi long), all 20 wide: 20 (30 + 25 + 2 pi) = 1100 + 40 pi. (The same as the
        // volume over the thickness: 20 (2 * 55 + pi (25 - 9) / 4) / 2.)
        let part = leg_bend_leg();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        let s = sheets(&part, &confident(&a)).unwrap();
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        let expected = 1100.0 + 40.0 * PI;
        assert!((m.area - expected).abs() < expected * 1e-4, "{} vs {expected}", m.area);
        // Three sheets of four edges sewn along the two tangent lines: 10 edges, 8 open.
        assert_eq!(m.faces, 3, "{m:?}");
        assert_eq!(m.edges, 10, "{m:?}");
        assert_eq!(body.open_edge_count().unwrap(), 8);
        // The legs meet the bend tangentially: no joint is missing.
        assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        // 8 profile sides and 2 ends: 6 paired; the leg tips and the two ends are rims.
        let c = completeness(&a, &confident(&a));
        assert_eq!((c.faces, c.paired.len(), c.rims.len(), c.reported.len()), (10, 6, 4, 0), "{c:?}");
    }

    /// The part of [`leg_bend_leg`] with its bend's outside round of `radius` (5 there): it still
    /// runs into both legs, so its axis lies at (5 - radius, radius), off the inside round's at
    /// (0, 5) by `(radius - 5) sqrt(2)`.
    fn bend_with_outside(radius: f64) -> Body {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let section = Loop2 {
            segs: vec![
                Seg2::Line { a: p(-30.0, 0.0), b: p(5.0 - radius, 0.0) },
                Seg2::Arc { center: p(5.0 - radius, radius), radius, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
                Seg2::Line { a: p(5.0, radius), b: p(5.0, 30.0) },
                Seg2::Line { a: p(5.0, 30.0), b: p(3.0, 30.0) },
                Seg2::Line { a: p(3.0, 30.0), b: p(3.0, 5.0) },
                Seg2::Arc { center: p(0.0, 5.0), radius: 3.0, start: 0.0, sweep: -FRAC_PI_2 },
                Seg2::Line { a: p(0.0, 2.0), b: p(-30.0, 2.0) },
                Seg2::Line { a: p(-30.0, 2.0), b: p(-30.0, 0.0) },
            ],
        };
        extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
    }

    #[test]
    fn a_bend_whose_two_rounds_are_a_hair_off_concentric_is_built_with_its_legs() {
        // #38601. The legs' sheets lie on y = 1 and x = 4 and end where both their faces do. An
        // outside round `off` larger ends `off` further along each leg, and its offset by half the
        // legs' thickness has radius 4 + off: 20 ((30 - off) + (25 - off) + pi / 2 (4 + off)). One
        // smaller leaves the legs their ends at the inside round, whose offset has radius 4.
        for off in [1e-5_f64, 1e-4, 1e-3, 0.01, -1e-5, -1e-3, -0.01] {
            let part = bend_with_outside(5.0 + off);
            let a = analyze(&part, &opts(5.0)).unwrap();
            assert_eq!(a.pairs.len(), 3, "{off}: {:?}", a.pairs);
            assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{off}: {:?}", a.pairs);
            let round = a.pairs.iter().find(|p| p.is_round()).unwrap();
            // Along the diagonal the wall is off - off sqrt(2) thicker than the legs' 2.
            let diagonal = 2.0 + off - off * 2.0_f64.sqrt();
            assert!(round.thinnest <= diagonal + 1e-9 && diagonal <= round.thickest + 1e-9, "{off}: {round:?}");
            // The area told is the built sheet's (its radius 4 + off, or 4), and its aspect is read
            // against the thickest the wall may be, which decides the review too.
            let area = 20.0 * FRAC_PI_2 * (4.0 + off.max(0.0));
            assert!((round.overlap_area - area).abs() < 1e-6, "{off}: {} vs {area}", round.overlap_area);
            assert!((round.aspect - area.sqrt() / round.thickest).abs() < 1e-6, "{off}: {round:?}");
            let between = 0.5 * (area.sqrt() / round.thickest + area.sqrt() / round.thickness);
            let strict = analyze(&part, &Options { min_aspect: between, ..opts(5.0) }).unwrap();
            let strict = strict.pairs.iter().find(|p| p.is_round()).unwrap();
            assert!(strict.notes.iter().any(|n| n.starts_with("chunky")), "{off}: {strict:?}");
            let s = sheets(&part, &confident(&a)).unwrap();
            let body = surface_body(&s).unwrap();
            let m = solidcraft_kernel::measure(&body).unwrap();
            let past = off.max(0.0);
            let expected = 20.0 * (55.0 - 2.0 * past + FRAC_PI_2 * (4.0 + past));
            assert!((m.area - expected).abs() < 1e-3, "{off}: {} vs {expected}", m.area);
            // Three sheets sewn along the two lines where the bend starts, as with one axis.
            assert_eq!((m.faces, m.edges, body.open_edge_count().unwrap()), (3, 10, 8), "{off}");
            // Named by points well inside its faces, so that a saved Midsurface finds them again.
            assert_eq!(round.points.map(|p| face_at(&part, p)), round.faces.map(Some), "{off}");
            let c = completeness(&a, &confident(&a));
            assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (6, 4, 0), "{off}: {c:?}");
        }
    }

    #[test]
    fn a_bend_too_far_off_concentric_is_left_for_review_with_the_reason() {
        // An outside round 0.05 larger: the axes lie 0.0707 apart, past 1% of the wall's 2.
        let part = bend_with_outside(5.05);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round = a.pairs.iter().find(|p| p.is_round()).unwrap();
        assert_eq!(round.confidence, Confidence::Review, "{round:?}");
        assert!(round.notes.iter().any(|n| n.starts_with("varying: the two round faces' axes lie 0.0707 mm apart")), "{round:?}");
        // The legs alone are built, and the report says why the bend is not.
        let s = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(s.len(), 2);
        assert!(report(&a, &s).iter().any(|n| n.contains("is varying: the two round faces' axes lie 0.0707 mm apart")), "{:?}", report(&a, &s));
        // Chosen all the same, it is not built, and the reason is said.
        let s = sheets(&part, &a.pairs).unwrap();
        assert_eq!(s.len(), 2);
        assert!(report_chosen(&a, &a.pairs, &s).iter().any(|n| n.contains("was chosen but not built: varying")));
        // A larger tolerance takes it: the axes lie closer than 0.1 mm.
        let a = analyze(&part, &Options { mid_tolerance: 0.1, ..opts(5.0) }).unwrap();
        assert!(a.pairs.len() == 3 && a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        // So is one 0.5 larger (0.707 apart, the radii 2.5). At 9 the axes lie 5.657 apart, more than
        // half the radii's 6: no wall to speak of.
        let a = analyze(&bend_with_outside(5.5), &opts(5.0)).unwrap();
        let round = a.pairs.iter().find(|p| p.is_round()).unwrap();
        assert!(round.notes.iter().any(|n| n.starts_with("varying: the two round faces' axes lie 0.7071 mm apart")), "{round:?}");
        let a = analyze(&bend_with_outside(9.0), &opts(10.0)).unwrap();
        assert!(!a.pairs.iter().any(Pair::is_round), "{:?}", a.pairs);
    }

    #[test]
    fn a_bend_between_legs_of_two_thicknesses_is_left_for_review() {
        // Legs 2 and 2.015625 thick, the outside round of 5 tangent to both: the axes lie 0.015625
        // apart, within 1% of the wall, but no sheet of one thickness ends on both legs' sheets.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let more = 0.015625;
        let section = Loop2 {
            segs: vec![
                Seg2::Line { a: p(-30.0, 0.0), b: p(more, 0.0) },
                Seg2::Arc { center: p(more, 5.0), radius: 5.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
                Seg2::Line { a: p(5.0 + more, 5.0), b: p(5.0 + more, 30.0) },
                Seg2::Line { a: p(5.0 + more, 30.0), b: p(3.0, 30.0) },
                Seg2::Line { a: p(3.0, 30.0), b: p(3.0, 5.0) },
                Seg2::Arc { center: p(0.0, 5.0), radius: 3.0, start: 0.0, sweep: -FRAC_PI_2 },
                Seg2::Line { a: p(0.0, 2.0), b: p(-30.0, 2.0) },
                Seg2::Line { a: p(-30.0, 2.0), b: p(-30.0, 0.0) },
            ],
        };
        let part = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        // A larger tolerance does not bring the edges together either.
        for mid_tolerance in [0.0, 0.1] {
            let a = analyze(&part, &Options { mid_tolerance, ..opts(5.0) }).unwrap();
            assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
            let round = a.pairs.iter().find(|p| p.is_round()).unwrap();
            assert_eq!(round.confidence, Confidence::Review, "{round:?}");
            let why = "varying: the flat walls it runs into are not equally thick (2.0000 and 2.0156 mm)";
            assert!(round.notes.iter().any(|n| n.starts_with(why)), "{round:?}");
            // Not built with a gap at a leg, chosen or not; the legs are, and the report says why.
            for chosen in [confident(&a), a.pairs.clone()] {
                let s = sheets(&part, &chosen).unwrap();
                assert_eq!(s.len(), 2, "{s:?}");
                let said = report_chosen(&a, &chosen, &s);
                assert!(said.iter().any(|n| n.contains(why)), "{said:?}");
            }
        }
    }

    #[test]
    fn a_cancel_while_a_bends_points_are_named_is_the_kernels_stop() {
        // The rounds a hair off concentric are named by points inside their faces: a cancel there
        // stops the analysis, never leaves the bend out.
        let part = bend_with_outside(5.01);
        let whole = analyze(&part, &opts(5.0)).unwrap();
        let is_stop = |e: &DocError| matches!(e, DocError::Kernel(KernelError::Stopped(_)));
        // What the kernel stopped is passed on; what it refused is a point it did not name.
        assert!(is_stop(&unless_stopped::<()>(Err(KernelError::Stopped("cancelled".into()))).unwrap_err()));
        assert_eq!(unless_stopped::<()>(Err(KernelError::Invalid("refused".into()))).unwrap(), None);
        assert_eq!(unless_stopped(Ok(1)).unwrap(), Some(1));
        let stop = solidcraft_kernel::Stop::new();
        stop.stop();
        assert!(is_stop(&stop.within(|| analyze(&part, &opts(5.0))).unwrap_err()));
        // Stopped part way through the analysis at every few of the kernel's checks: the full answer
        // or the stop, never the pairs without the bend.
        let mut spent = 0;
        for polls in 1..40 {
            match solidcraft_kernel::within_polls(polls, || analyze(&part, &opts(5.0))) {
                (Err(e), true) => {
                    assert!(is_stop(&e), "{polls}: {e:?}");
                    spent += 1;
                }
                (r, _) => assert!(r.as_ref() == Ok(&whole), "{polls}: {r:?}"),
            }
        }
        assert!(spent > 0, "no analysis was stopped part way");
    }

    #[test]
    fn a_cup_bored_a_hair_off_its_outside_is_joined_to_its_floor_about_the_sheets_own_axis() {
        // The cup of `a_cups_bottom_reaches_out_to_the_circle_of_its_walls_halfway_radius`, its
        // hollow 0.01 off the outside's axis. The hollow is the shorter face, so the wall's sheet
        // is its offset, of radius 19 about its axis, and the floor's sheet ends on that circle:
        // 1482 pi and 361 pi. A floor 2.005 thick, as the wall is somewhere, has a thickness of its
        // own: the wall's stays 2 and its sheet, 0.0025 shorter, on the same circle.
        for (outside, hollow, thick) in [(0.0, 0.01, 2.0), (0.01, 0.0, 2.0), (0.0, 0.01, 2.005), (0.01, 0.0, 2.005)] {
            let part = cut(&disc_at(Vec2::new(outside, 0.0), 20.0, 0.0, 40.0), &disc_at(Vec2::new(hollow, 0.0), 18.0, thick, 41.0));
            let a = analyze(&part, &opts(5.0)).unwrap();
            assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
            assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
            let round = a.pairs.iter().find(|p| p.is_round()).unwrap();
            assert!((round.thinnest - 1.99).abs() < 1e-9 && (round.thickest - 2.01).abs() < 1e-9, "{round:?}");
            let s = sheets(&part, &confident(&a)).unwrap();
            let expected = (38.0 * (40.0 - 0.5 * thick) + 361.0) * PI;
            assert!((sheet_area(&s) - expected).abs() < expected * 1e-6, "{} against {expected}", sheet_area(&s));
            // One body, the wall sewn to the floor along the circle, open at the rim alone.
            let body = surface_body(&s).unwrap();
            assert_eq!((body.face_count(), body.open_edge_count().unwrap()), (2, 1), "{s:?}");
            let floor = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
            assert!(round_about(&floor.outline, Vec2::new(hollow, 0.0), 19.0, 19.0, 1e-6), "{floor:?}");
            let notes = report(&a, &s);
            assert!(notes.iter().any(|n| n.contains("a round wall between 1.990000 and 2.010000 mm thick")), "{notes:?}");
            assert!(!notes.iter().any(|n| n.contains("a joint")), "{notes:?}");
        }
    }

    /// A plate 40 x 30 x 3 with two slots 12 x 20 (x 4..16 and 24..36, y 5..25).
    fn slotted_plate() -> Body {
        let slot = |x0: f64| Loop2::polygon(&[Vec2::new(x0, 5.0), Vec2::new(x0 + 12.0, 5.0), Vec2::new(x0 + 12.0, 25.0), Vec2::new(x0, 25.0)]);
        extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![slot(4.0), slot(24.0)] }], 0.0, 3.0).unwrap().pop().unwrap()
    }

    #[test]
    fn the_ribs_between_slots_are_offered_for_review_and_the_plate_is_built_without_them() {
        let plate = slotted_plate();
        let a = analyze(&plate, &opts(10.0)).unwrap();
        let chosen = confident(&a);
        assert_eq!(chosen.len(), 1, "{:?}", a.pairs.iter().map(|p| (p.faces, p.thickness, p.confidence)).collect::<Vec<_>>());
        assert!(a.pairs.len() > 1, "the ribs are candidates, for review");
        assert!(a.pairs.iter().filter(|p| p.confidence == Confidence::Review).all(|p| p.notes.iter().any(|n| n.starts_with("chunky"))));
        let s = sheets(&plate, &chosen).unwrap();
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 720.0).abs() < 1e-6, "{m:?}");
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("need a decision")), "{notes:?}");
        // The ribs' faces are named with the whole reason, one line for all of them.
        assert_eq!(notes.iter().filter(|n| n.ends_with(": in a pair that needs a decision and was not built")).count(), 1, "{notes:?}");
    }

    #[test]
    fn ribs_as_tall_as_the_plate_collapse_when_built_and_never_make_an_empty_sheet() {
        let plate = slotted_plate();
        let a = analyze(&plate, &opts(10.0)).unwrap();
        // Everything accepted: the ribs' sheets have both edges moved onto the plate's halfway line.
        let s = sheets(&plate, &a.pairs).unwrap();
        assert!(s.iter().any(|x| x.collapsed), "{:?}", s.iter().map(|x| (x.faces, x.collapsed)).collect::<Vec<_>>());
        surface_body(&s).unwrap();
        assert!(report(&a, &s).iter().any(|n| n.contains("absorbed")));
    }

    /// An I beam 100 long: flanges 40 x 4, web 3 thick, 60 tall, the web centred at x = 20.
    fn i_beam() -> Body {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let pts = [
            p(0.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 4.0),
            p(21.5, 4.0),
            p(21.5, 56.0),
            p(40.0, 56.0),
            p(40.0, 60.0),
            p(0.0, 60.0),
            p(0.0, 56.0),
            p(18.5, 56.0),
            p(18.5, 4.0),
            p(0.0, 4.0),
        ];
        extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 100.0).unwrap().pop().unwrap()
    }

    #[test]
    fn an_i_beam_gives_a_web_and_two_flanges_each_in_two_halves() {
        let beam = i_beam();
        let a = analyze(&beam, &opts(5.0)).unwrap();
        // The web and four flange pieces; the flanges' outer faces are each in two pairs.
        assert_eq!(a.pairs.len(), 5, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        // 12 profile sides and 2 ends: 8 in pairs; the four flange tips (4 tall) and the two
        // I-shaped ends are rims.
        let c = completeness(&a, &a.pairs);
        assert_eq!((c.faces, c.paired.len(), c.rims.len(), c.reported.len()), (14, 8, 6, 0), "{c:?}");
        // Joined: flanges 2 x 40 x 100 and the web between their middles, 56 x 100.
        let s = sheets(&beam, &a.pairs).unwrap();
        assert_eq!(s.len(), 5, "{s:?}");
        let total: f64 = s.iter().map(|x| area(&x.corners)).sum();
        assert!((total - 13600.0).abs() < 1e-6, "{total}");
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 13600.0).abs() < 1e-6, "{m:?}");
        assert_eq!(m.faces, 5);
        // Listed: the web stands on each flange's halfway plane in a T, the flange's two halves
        // either side of it, on x = 20 at y = 2 and y = 58, the beam's whole length.
        let listed = flat_joints_as_built(&beam, &a);
        assert_eq!((listed.len(), made_count(&listed)), (2, 2), "{listed:?}");
        let web = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9);
        for y in [2.0, 58.0] {
            let flange = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9 && (p.mid.point[1] - y).abs() < 1e-9);
            assert_eq!(flange.len(), 2, "{:?}", a.pairs);
            assert_eq!(made_between(&listed, [20.0, y, 0.0], [20.0, y, 100.0]), (WallsMeet::Tee, sorted([flange, web.clone()].concat())));
        }
    }

    #[test]
    fn an_i_beams_two_thicknesses_are_two_clusters_with_a_limit_each() {
        // The web: 3 thick, 52 x 100 = 5200 mm². The flanges: 4 thick, four halves of 18.5 x 100,
        // 7400 mm². Limits: 3 x 1.5 = 4.5 is past the middle 3.5 between 3 and 4, so 3.5; and
        // 4 x 1.5 = 6.
        let a = analyze(&i_beam(), &opts(5.0)).unwrap();
        let c = thickness_clusters(&a);
        assert_eq!(c.len(), 2, "{c:?}");
        assert!((c[0].thickness - 3.0).abs() < 1e-9 && (c[0].area - 5200.0).abs() < 1e-6 && c[0].pairs == 1, "{c:?}");
        assert!((c[1].thickness - 4.0).abs() < 1e-9 && (c[1].area - 7400.0).abs() < 1e-6 && c[1].pairs == 4, "{c:?}");
        assert!((c[0].suggested_limit - 3.5).abs() < 1e-9 && (c[1].suggested_limit - 6.0).abs() < 1e-9, "{c:?}");
        // The beam is 40 x 60 x 100: a fifth of its size is past 4, so the probe sees both.
        let max = suggested_max_thickness(&i_beam(), 0.0).unwrap();
        assert!(max.is_some_and(|m| (m - 6.0).abs() < 1e-9), "{max:?}");
        // A minimum of 3.5 leaves the web (3) out of the probe: the flanges alone, still 6.
        let max = suggested_max_thickness(&i_beam(), 3.5).unwrap();
        assert!(max.is_some_and(|m| (m - 6.0).abs() < 1e-9), "{max:?}");
        // A minimum of 7 is past the flanges' 6: no wall is that thick, so nothing is suggested,
        // where a probe from 0 offered 6, a limit below the minimum the scan would refuse.
        let max = suggested_max_thickness(&i_beam(), 7.0).unwrap();
        assert_eq!(max, None);
    }

    #[test]
    fn a_suggested_limit_leaves_out_the_next_cluster_under_the_scans_slack() {
        // Slack 0.3: 4 is 1 past 3, more than twice 0.3, so two clusters; the limit 3.5 takes walls
        // up to 3.5 + 0.3 = 3.8: the web (3), not the flanges (4).
        let loose = |max: f64, tolerance: f64| Options { tolerance, ..opts(max) };
        let c = thickness_clusters(&analyze(&i_beam(), &loose(5.0, 0.3)).unwrap());
        assert!(c.len() == 2 && (c[0].suggested_limit - 3.5).abs() < 1e-9, "{c:?}");
        let web = analyze(&i_beam(), &loose(c[0].suggested_limit, 0.3)).unwrap();
        assert!(!web.pairs.is_empty() && web.pairs.iter().all(|p| (p.thickness - 3.0).abs() < 1e-9), "{:?}", web.pairs);
        // Slack 0.6: a limit of 3.5 would take walls up to 4.1, the flanges too. 4 lies within
        // twice 0.6 of 3, so no limit parts them under that slack: one cluster, limit 4 x 1.5 = 6.
        let c = thickness_clusters(&analyze(&i_beam(), &loose(5.0, 0.6)).unwrap());
        assert!(c.len() == 1 && (c[0].suggested_limit - 6.0).abs() < 1e-9 && c[0].pairs == 5, "{c:?}");
    }

    #[test]
    fn a_suggested_limit_leaves_out_a_thicker_pair_that_needs_a_decision() {
        // A plate 40 x 30 x 2: one confident pair, limit 2 x 1.5 = 3. Beside it a pair 2.5 thick
        // that needs a decision (a rival, say, that a lower limit leaves out, so it could become
        // confident): the limit stops at the middle, (2 + 2.5) / 2 = 2.25, and leaves it out. A
        // pair 2.01 thick (within 1% of 2) cannot be told apart by any limit and changes nothing.
        let mut a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{:?}", a.pairs);
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 3.0).abs() < 1e-9, "{c:?}");
        let plate = a.pairs[0].clone();
        let review = |t: f64| Pair { thickness: t, thinnest: t, thickest: t, confidence: Confidence::Review, ..plate.clone() };
        a.pairs.push(review(2.01));
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 3.0).abs() < 1e-9, "{c:?}");
        a.pairs.push(review(2.5));
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && c[0].pairs == 1 && (c[0].suggested_limit - 2.25).abs() < 1e-9, "{c:?}");
    }

    #[test]
    fn a_wall_two_pairs_both_cover_is_found_beside_a_sliver_where_they_only_touch() {
        // Two stand-in pairs on one face, drafted 5 degrees and 2 thick: where they only touch
        // their regions may stand 2 x 5 (radians) / 2 = 0.087 apart. They share a 1 x 1 square
        // (as wide as 2 x 1 / 4 = 0.5: a wall both cover) and, apart from it, a strip 100 x 0.01
        // (0.01 wide: where they touch). Taken together, twice the area over the length round it
        // is 2 x 2 / 204 = 0.02, a sliver; each piece is judged on its own, so the square is said.
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let plate = a.pairs[0].clone();
        let at = |x0: f64, y0: f64, x1: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let stand_in = |faces: [usize; 2], shared: Vec<Region2>| Pair { faces, shared, draft: 5.0, thickest: 2.0, ..plate.clone() };
        let first = stand_in(plate.faces, vec![at(0.0, 0.0, 200.0, 10.0)]);
        let other = [plate.faces[0], 99];
        let mut pairs = vec![first.clone(), stand_in(other, vec![at(-1.0, -1.0, 1.0, 1.0), at(50.0, 9.99, 150.0, 15.0)])];
        rivalries(&mut pairs, 1e-6).unwrap();
        assert!(pairs.iter().all(|p| p.confidence == Confidence::Review), "{pairs:?}");
        assert!(pairs[0].notes.iter().any(|n| n.contains("competes") && n.contains("1.0 mm²")), "{:?}", pairs[0].notes);
        // The square joined to the strip (one piece, as wide on average as 2 x 2 / 202 = 0.02):
        // the square is still a wall both cover.
        let joined = planar_regions_boolean(&[at(-1.0, -1.0, 1.0, 1.0)], &[at(0.5, 0.5, 150.0, 0.51)], BoolOp::Union, 1e-6).unwrap();
        assert_eq!(joined.len(), 1, "{joined:?}");
        let mut pairs = vec![first.clone(), stand_in(other, joined)];
        rivalries(&mut pairs, 1e-6).unwrap();
        assert!(pairs.iter().all(|p| p.confidence == Confidence::Review), "{pairs:?}");
        assert!(pairs[0].notes.iter().any(|n| n.contains("competes")), "{:?}", pairs[0].notes);
        // The strip alone is where they touch: no decision.
        let mut pairs = vec![first.clone(), stand_in(other, vec![at(50.0, 9.99, 150.0, 15.0)])];
        rivalries(&mut pairs, 1e-6).unwrap();
        assert!(pairs.iter().all(|p| p.confidence == Confidence::High && p.notes.is_empty()), "{pairs:?}");
    }

    /// The plate's pair made to cover 100 x 40 with `filled` openings, and a pair on one of its
    /// faces for each of `patches`.
    fn wall_with_patches(filled: Vec<Region2>, patches: &[Region2]) -> Vec<Pair> {
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let plate = a.pairs[0].clone();
        let stand_in = |faces: [usize; 2], region: Region2, filled: Vec<Region2>| Pair {
            faces,
            overlap_area: region.area(),
            shared: vec![region],
            filled,
            ..plate.clone()
        };
        let mut pairs = vec![stand_in(plate.faces, rect(100.0, 40.0), filled)];
        for (i, r) in patches.iter().enumerate() {
            pairs.push(stand_in([plate.faces[0], 90 + i], r.clone(), Vec::new()));
        }
        pairs
    }

    #[test]
    fn patches_over_one_another_are_counted_once() {
        // Patches of 10 x 10, 9 x 9 and 8 x 8 from one corner: 245 mm2 added up, past a
        // twentieth of the wall's 4000, but they stand on 100.
        let mut pairs = wall_with_patches(Vec::new(), &[rect(10.0, 10.0), rect(9.0, 9.0), rect(8.0, 8.0)]);
        rivalries(&mut pairs, 1e-6).unwrap();
        assert_eq!(pairs[0].confidence, Confidence::High, "{:?}", pairs[0].notes);
    }

    #[test]
    fn a_patch_counts_the_opening_it_stands_in() {
        // A 10 x 10 floor in a 20 x 20 mouth stands on 400 mm2 of the wall's 4000, past a
        // twentieth (200); in a mouth its own size, on 100.
        for (mouth, confidence) in [(20.0, Confidence::Review), (10.0, Confidence::High)] {
            let mut pairs = wall_with_patches(vec![rect(mouth, mouth)], &[rect(10.0, 10.0)]);
            rivalries(&mut pairs, 1e-6).unwrap();
            assert_eq!(pairs[0].confidence, confidence, "{mouth}: {:?}", pairs[0].notes);
        }
    }

    #[test]
    fn a_piece_wider_than_the_contact_slack_counts_however_little_wearing_leaves() {
        // A square 0.104 on a side against a contact slack of 0.1 (twice its area over the length
        // round it is 0.052: narrow on average): worn down, 0.004 x 0.004 = 0.000016 is left,
        // less than tol squared (0.0001), but something is: the square counts, all of it.
        let square = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(0.104, 0.0), Vec2::new(0.104, 0.104), Vec2::new(0.0, 0.104)]),
            holes: vec![],
        };
        let area = competing_area(std::slice::from_ref(&square), 0.1, 0.01, 1e-6).unwrap();
        assert!((area - 0.104 * 0.104).abs() < 1e-12, "{area}");
        // A strip 0.09 wide (under 0.92 x 0.1) wears away: it does not count.
        let strip =
            Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 0.09), Vec2::new(0.0, 0.09)]), holes: vec![] };
        assert_eq!(competing_area(&[strip], 0.1, 0.01, 1e-6).unwrap(), 0.0);
    }

    #[test]
    fn a_curve_elsewhere_does_not_hide_a_straight_overlap() {
        // Two stand-in pairs on one face, flat, at a tolerance of 0.0005 (chords read at a sag of
        // 0.05, so a comparison with a curve anywhere takes 0.1 more as touching). The first has
        // a round region (a disc) besides its rectangle; the second overlaps the rectangle in a
        // straight strip 5 x 0.09, far from the disc. Compared again on finer chords (the
        // allowance an eighth, then a sixty-fourth), the strip is still there: a wall both cover.
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let plate = a.pairs[0].clone();
        let at = |x0: f64, y0: f64, x1: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let disc = Region2 { outer: Loop2::circle(Vec2::new(-50.0, 0.0), 5.0), holes: vec![] };
        let first = Pair { shared: vec![at(0.0, 0.0, 20.0, 10.0), disc], ..plate.clone() };
        let second = Pair { faces: [plate.faces[0], 99], shared: vec![at(5.0, 9.91, 10.0, 20.0)], ..plate.clone() };
        let mut pairs = vec![first, second];
        rivalries(&mut pairs, 0.0005).unwrap();
        assert!(pairs.iter().all(|p| p.confidence == Confidence::Review), "{pairs:?}");
        assert!(pairs[0].notes.iter().any(|n| n.contains("competes")), "{:?}", pairs[0].notes);
    }

    #[test]
    fn a_strip_narrower_than_the_chords_allowance_but_wider_than_the_tolerance_competes() {
        // As above, at a tolerance of 0.0005, but the straight overlap only 5 x 0.001: past the
        // allowance of chords an eighth and a sixty-fourth as far off. Compared on chords as fine
        // as the region boolean reads robustly, what is left is wider on average than the
        // tolerance, so it cannot be taken as where they meet: the pairs need a decision (it may
        // compete, or the boolean could not compare so thin a strip). Never both confident.
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let plate = a.pairs[0].clone();
        let at = |x0: f64, y0: f64, x1: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let disc = Region2 { outer: Loop2::circle(Vec2::new(-50.0, 0.0), 5.0), holes: vec![] };
        let first = Pair { shared: vec![at(0.0, 0.0, 20.0, 10.0), disc], ..plate.clone() };
        let second = Pair { faces: [plate.faces[0], 99], shared: vec![at(5.0, 9.999, 10.0, 20.0)], ..plate.clone() };
        let mut pairs = vec![first, second];
        rivalries(&mut pairs, 0.0005).unwrap();
        assert!(pairs.iter().all(|p| p.confidence == Confidence::Review), "{pairs:?}");
    }

    #[test]
    fn a_review_pair_just_past_a_cluster_is_left_out_by_its_suggested_limit() {
        // Slack 0.125: a confident drafted pair 2 to 4, and a pair that needs a decision 4.1875
        // thick, less than twice the slack past it. A limit takes what lies within it plus the
        // slack, so one between 4 - 0.125 and 4.1875 - 0.125 parts them: halfway along that,
        // (4 + 4.1875) / 2 - 0.125 = 3.96875, not 6 (which takes both).
        let mut a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        a.tolerance = 0.125;
        let plate = a.pairs[0].clone();
        a.pairs = vec![
            Pair { thickness: 3.0, thinnest: 2.0, thickest: 4.0, draft: 3.0, ..plate.clone() },
            Pair { thickness: 4.1875, thinnest: 4.1875, thickest: 4.1875, confidence: Confidence::Review, ..plate.clone() },
        ];
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 3.96875).abs() < 1e-12, "{c:?}");
        let limit = c[0].suggested_limit + a.tolerance;
        assert!((4.0..4.1875).contains(&limit), "{limit}");
    }

    #[test]
    fn a_drafted_pair_and_a_thick_flat_neighbour_are_compared_on_the_face_they_share() {
        // Stand-ins sharing the face z = 0. A drafted pair, 10 degrees, 1 thick at most, its
        // region on its bisector (tilted 5 degrees about y) covering x = 0 to 10 of that face; a
        // flat pair 20 thick, its region read on its other face (z = 20), covering x = 10 to 30.
        // They only touch at x = 10. Read on the bisector, the flat region, 20 away, would stand
        // off by 20 sin 5 = 1.74 and overlap the drafted one 1.8 wide; read in the flat pair's
        // frame (parallel to the shared face) they touch. Neither needs a decision.
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let plate = a.pairs[0].clone();
        let (c, s5) = (5.0_f64.to_radians().det_cos(), 5.0_f64.to_radians().det_sin());
        let at = |x0: f64, y0: f64, x1: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let bisector = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(c, 0.0, -s5), y: Vec3::new(0.0, 1.0, 0.0) };
        let far = Plane { origin: Vec3::new(0.0, 0.0, 20.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let drafted = Pair {
            faces: [7, 0],
            frame: bisector,
            shared: vec![at(0.0, 0.0, 10.0 / c, 10.0)],
            draft: 10.0,
            thickest: 1.0,
            thinnest: 0.2,
            ..plate.clone()
        };
        let flat = Pair {
            faces: [8, 0],
            frame: far,
            shared: vec![at(10.0, 0.0, 30.0, 10.0)],
            thickness: 20.0,
            thinnest: 20.0,
            thickest: 20.0,
            ..plate.clone()
        };
        for pairs in [vec![drafted.clone(), flat.clone()], vec![flat.clone(), drafted.clone()]] {
            let mut pairs = pairs;
            rivalries(&mut pairs, 1e-6).unwrap();
            assert!(pairs.iter().all(|p| p.confidence == Confidence::High && p.notes.is_empty()), "{pairs:?}");
        }
    }

    #[test]
    fn two_pairs_the_region_boolean_cannot_compare_are_left_for_a_decision() {
        // A stand-in pair whose region has 9000 corners, past the region boolean's 8192
        // segments: the comparison is refused, and both pairs need a decision; the analysis goes on.
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let plate = a.pairs[0].clone();
        let n = 9000;
        let round: Vec<Vec2> = (0..n).map(|k| Vec2::from_angle(std::f64::consts::TAU * f64::from(k) / f64::from(n)) * 10.0).collect();
        let crowded = Pair { faces: [plate.faces[0], 99], shared: vec![Region2 { outer: Loop2::polygon(&round), holes: vec![] }], ..plate.clone() };
        let mut pairs = vec![plate, crowded];
        rivalries(&mut pairs, 1e-6).unwrap();
        for p in &pairs {
            assert!(p.confidence == Confidence::Review && p.notes.iter().any(|n| n.starts_with("could not be compared")), "{p:?}");
        }
    }

    #[test]
    fn a_suggested_limit_leaves_out_a_wall_past_the_analysis_limit() {
        // Two plates 40 x 30 apart along x, 2 and 2.5 thick, analysed up to 2.1: the 2.5 wall is
        // no pair, but a limit of 2 x 1.5 = 3 would take it. The analysis saw it 2.5 thick, so
        // the limit stops at the middle, (2 + 2.5) / 2 = 2.25, and analysed with it the 2 mm
        // plate is the only pair.
        let part = union(&cuboid([0.0, 0.0, 0.0], [40.0, 30.0, 2.0]), &cuboid([100.0, 0.0, 0.0], [140.0, 30.0, 2.5]));
        let a = analyze(&part, &opts(2.1)).unwrap();
        assert!(a.pairs.len() == 1 && (a.pairs[0].thickness - 2.0).abs() < 1e-9, "{:?}", a.pairs);
        // 2.5 is past 2.1 by more than 1% and twice the slack: the 30 and 40 mm walls (the
        // plates' sides) lie past it and are not kept.
        assert!(a.beyond.len() == 1 && (a.beyond[0] - 2.5).abs() < 1e-9, "{:?}", a.beyond);
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 2.25).abs() < 1e-9, "{c:?}");
        let again = analyze(&part, &opts(c[0].suggested_limit)).unwrap();
        assert!(again.pairs.len() == 1 && (again.pairs[0].thickness - 2.0).abs() < 1e-9, "{:?}", again.pairs);
    }

    #[test]
    fn a_suggested_limit_looks_past_a_wall_no_limit_tells_apart_from_its_cluster() {
        // Three plates 40 x 30, 2, 2.01 and 2.5 thick, analysed up to 2.005 with a slack of
        // 0.001: the 2 mm plate is the only pair; 2.01 and 2.5 lie past the limit. 2.01 is within
        // 1% of 2 (2.02), so no limit parts it from the cluster: the limit stops at the middle to
        // the next one, (2 + 2.5) / 2 = 2.25, not at 2 x 1.5 = 3, which would take the 2.5 wall.
        let plates = union(
            &union(&cuboid([0.0, 0.0, 0.0], [40.0, 30.0, 2.0]), &cuboid([100.0, 0.0, 0.0], [140.0, 30.0, 2.01])),
            &cuboid([200.0, 0.0, 0.0], [240.0, 30.0, 2.5]),
        );
        let scan = |max: f64| Options { tolerance: 0.001, ..opts(max) };
        let a = analyze(&plates, &scan(2.005)).unwrap();
        assert!(a.pairs.len() == 1 && (a.pairs[0].thickness - 2.0).abs() < 1e-9, "{:?}", a.pairs);
        // Kept: 2.01 (a cluster up to 2.006 could still take it) and the first wall past
        // 2.006 x 1.01 + 0.002 = 2.0281, the 2.5.
        assert!(a.beyond.len() == 2 && (a.beyond[0] - 2.01).abs() < 1e-9 && (a.beyond[1] - 2.5).abs() < 1e-9, "{:?}", a.beyond);
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 2.25).abs() < 1e-9, "{c:?}");
        // Scanned with it (walls up to 2.251), the 2.5 plate is still left out.
        let again = analyze(&plates, &scan(c[0].suggested_limit)).unwrap();
        assert!(!again.pairs.is_empty() && again.pairs.iter().all(|p| p.thickness < 2.1), "{:?}", again.pairs);
    }

    #[test]
    fn stored_points_find_the_same_pairs_again() {
        let beam = i_beam();
        let a = analyze(&beam, &opts(5.0)).unwrap();
        let points: Vec<[[f64; 3]; 2]> = a.pairs.iter().map(|p| p.points).collect();
        let again = pairs_at(&beam, &a, &points).unwrap();
        assert_eq!(again.iter().map(|p| p.faces).collect::<Vec<_>>(), a.pairs.iter().map(|p| p.faces).collect::<Vec<_>>());
        // A point off the body, and two faces that are no pair, are refused.
        assert!(pairs_at(&beam, &a, &[[[500.0, 0.0, 0.0], [0.0, 0.0, 0.0]]]).is_err());
        let not_a_pair = [a.pairs[0].points[0], [0.0, 30.0, 50.0]];
        assert!(pairs_at(&beam, &a, &[not_a_pair]).is_err());
    }

    /// The pairs' thicknesses and areas, sorted: what a body's analysis says whatever its faces'
    /// order.
    fn walls(a: &Analysis) -> Vec<(f64, f64, Confidence)> {
        let mut w: Vec<(f64, f64, Confidence)> = a.pairs.iter().map(|p| (p.thickness, p.overlap_area, p.confidence)).collect();
        w.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
        w
    }

    #[test]
    fn a_solid_read_back_from_step_gives_the_same_pairs_and_area() {
        // The L bracket's joined sheets are 1360 mm² and the I beam's 13600 mm² (tests above).
        for (solid, expected) in [(l_bracket(), 1360.0), (i_beam(), 13600.0)] {
            let step = solidcraft_kernel::step_export(&[&solid], "SolidCraft").unwrap();
            let read = solidcraft_kernel::step_import(&step).unwrap();
            let back = &read.bodies[0].body;
            assert!(!back.is_mesh());
            let (a, b) = (analyze(&solid, &opts(5.0)).unwrap(), analyze(back, &opts(5.0)).unwrap());
            let (wa, wb) = (walls(&a), walls(&b));
            assert_eq!(wa.len(), wb.len(), "{wa:?} against {wb:?}");
            for (x, y) in wa.iter().zip(&wb) {
                assert!((x.0 - y.0).abs() < 1e-6 && (x.1 - y.1).abs() < 1e-6 && x.2 == y.2, "{wa:?} against {wb:?}");
            }
            let c = completeness(&b, &confident(&b));
            assert!(c.reported.is_empty(), "{c:?}");
            let m = solidcraft_kernel::measure(&surface_body(&sheets(back, &confident(&b)).unwrap()).unwrap()).unwrap();
            assert!((m.area - expected).abs() < 1e-6, "{} against {expected}", m.area);
        }
    }

    #[test]
    fn the_conformance_plate_with_100_holes_gives_one_sheet_carrying_them_all() {
        // tests/step-conformance/plate_100_holes.step: 100 x 100 x 10, its four vertical corners
        // rounded to radius 4 (its 8 circles of radius 4) and 100 holes of radius 3 (its 200
        // circles of radius 3); the importer's test reads its volume as 71588.321 = 10 x this area.
        // The sheet: 10000 - 4 (16 - 4 pi) - 100 (9 pi) = 9936 - 884 pi mm², with 100 holes.
        let read = solidcraft_kernel::step_import(&std::fs::read_to_string(solidcraft_kernel::STEP_PLATE_100_HOLES_PATH).unwrap()).unwrap();
        let plate = &read.bodies[0].body;
        assert!(!plate.is_mesh());
        assert_eq!(plate.face_count(), 110);
        let a = analyze(plate, &opts(20.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{:?}", a.pairs);
        assert_eq!(a.pairs[0].confidence, Confidence::High, "{:?}", a.pairs[0]);
        assert!((a.pairs[0].thickness - 10.0).abs() < 1e-6);
        // The four sides, four corners and 100 bores are 10 tall, as thick as the wall: rims.
        let c = completeness(&a, &confident(&a));
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (2, 108, 0), "{c:?}");
        let s = sheets(plate, &confident(&a)).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].holes.len(), 100);
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        let expected = 9936.0 - 884.0 * PI;
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
        assert_eq!(m.faces, 1);
    }

    /// A box from (x0, y0, z0) to (x1, y1, z1).
    fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Body {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let outer = Loop2::polygon(&[p(lo[0], lo[1]), p(hi[0], lo[1]), p(hi[0], hi[1]), p(lo[0], hi[1])]);
        extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], lo[2], hi[2]).unwrap().pop().unwrap()
    }

    fn union(a: &Body, b: &Body) -> Body {
        solidcraft_kernel::boolean(a, b, BoolOp::Union).unwrap().unwrap()
    }

    #[test]
    fn a_flush_overhang_keeps_the_full_wall_height_past_the_plate() {
        // Only the length over the plate loses half its thickness (#40145).
        for (length, width, t, height, left, right, expected) in [
            // 90*90 + 90*22 + 20*24
            (90.0, 90.0, 4.0, 24.0, 10.0, 10.0, 10560.0),
            // 70*60 + 70*18.5 plus 12*20 for each overhanging end
            (70.0, 60.0, 3.0, 20.0, 12.0, 12.0, 5975.0),
            (70.0, 60.0, 3.0, 20.0, 0.0, 12.0, 5735.0),
            (70.0, 60.0, 3.0, 20.0, 0.0, 0.0, 5495.0),
        ] {
            let plate = cuboid([0.0; 3], [length, width, t]);
            let wall = cuboid([-left, 28.0, 0.0], [length + right, 28.0 + t, height]);
            let part = union(&plate, &wall);
            let a = analyze(&part, &opts(5.0)).unwrap();
            let built = sheets(&part, &confident(&a)).unwrap();
            let area = solidcraft_kernel::measure(&surface_body(&built).unwrap()).unwrap().area;
            assert!((area - expected).abs() < expected * 1e-9, "{area} against {expected}");
            assert!(not_made(&built).is_empty(), "{built:?}");
            let wall = built.iter().find(|s| s.normal[1].abs() > 0.5).unwrap();
            let corner = |x, z| wall.corners.iter().any(|c| near(*c, [x, 28.0 + t / 2.0, z], 1e-9));
            assert!(corner(0.0, t / 2.0) && corner(length, t / 2.0), "{wall:?}");
            if left > 0.0 {
                assert!(corner(-left, 0.0) && corner(0.0, 0.0), "{wall:?}");
            }
            if right > 0.0 {
                assert!(corner(length, 0.0) && corner(length + right, 0.0), "{wall:?}");
            }
        }
    }

    // A wall 24 high over a plate 4 thick. Check the wall itself even when the plate has
    // curves and its own outline cannot be extended to the joint.
    fn overhanging_wall(plate: &Body, wall: &Body) -> Sheet {
        let part = union(plate, wall);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let built = sheets(&part, &confident(&a)).unwrap();
        assert!(built.iter().any(|s| s.normal[2].abs() > 0.99), "{a:?}");
        built.into_iter().find(|s| s.normal[2].abs() < 0.01).unwrap()
    }

    #[test]
    fn a_diagonal_overhang_keeps_both_ends_below_the_joint() {
        // The centre line y = x + 30 crosses the square from (0,30) to (60,90).
        // Both ends lie within the square's span along the diagonal.
        let plate = block(90.0, 90.0, 4.0);
        let p = |x, y| Vec2::new(x, y);
        let outer = Loop2::polygon(&[p(-9.0, 19.0), p(71.0, 99.0), p(69.0, 101.0), p(-11.0, 21.0)]);
        let wall = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 24.0).unwrap().pop().unwrap();
        let sheet = overhanging_wall(&plate, &wall);
        for end in [[-10.0, 20.0, 0.0], [70.0, 100.0, 0.0]] {
            assert!(sheet.corners.iter().any(|c| near(*c, end, 1e-8)), "{sheet:?}");
        }
        assert!(sheet.corners.iter().any(|c| (c[2] - 2.0).abs() < 1e-8), "{sheet:?}");
    }

    #[test]
    fn a_shallow_angle_overhang_keeps_both_ends_below_the_joint() {
        // Turn the plate 10 degrees under the wall so its span along x exceeds the
        // length of the contact on both sides.
        let outer = cad_geom::buffer::rounded_rectangle(90.0, 90.0, 0.0).unwrap();
        let plane = Plane::XY.turned(10.0_f64.to_radians());
        let plate = extrude(&plane, &[Region2 { outer, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
        let wall = cuboid([-55.0, -2.0, 0.0], [55.0, 2.0, 24.0]);
        check_overhang_ends(&plate, &wall);
    }

    #[test]
    fn an_overhang_on_a_drafted_plate_keeps_the_joint_on_the_bisector() {
        // Top z = 3 + x/50. At the wall's centre x = 45 the distances to the two skins
        // are equal where z = (195 - 50 z) / sqrt(2501).
        let p = |x, z: f64| Vec2::new(x, -z);
        let outer = Loop2::polygon(&[p(0.0, 0.0), p(90.0, 0.0), p(90.0, 4.8), p(0.0, 3.0)]);
        let plate = extrude(&Plane::XZ, &[Region2 { outer, holes: vec![] }], 0.0, 90.0).unwrap().pop().unwrap();
        let sheet = overhanging_wall(&plate, &cuboid([43.0, -10.0, 0.0], [47.0, 100.0, 24.0]));
        let joint = 195.0 / (50.0 + 2501.0_f64.sqrt());
        for (y, z) in [(-10.0, 0.0), (0.0, joint), (90.0, joint), (100.0, 0.0)] {
            assert!(sheet.corners.iter().any(|c| near(*c, [45.0, y, z], 1e-8)), "{sheet:?}");
        }
    }

    #[test]
    fn a_wall_overhanging_a_through_slot_reaches_the_underside_in_the_slot() {
        let plate = cut(&block(90.0, 90.0, 4.0), &cuboid([30.0, 20.0, -1.0], [60.0, 70.0, 5.0]));
        let sheet = overhanging_wall(&plate, &cuboid([0.0, 43.0, 0.0], [90.0, 47.0, 24.0]));
        // Two 30 mm lengths on the plate, 30 mm across the slot.
        assert!((area(&sheet.corners) - (60.0 * 22.0 + 30.0 * 24.0)).abs() < 1e-6, "{sheet:?}");
        for x in [30.0, 60.0] {
            assert!(sheet.corners.iter().any(|c| near(*c, [x, 45.0, 0.0], 1e-8)), "{sheet:?}");
        }
    }

    #[test]
    fn a_wall_overhanging_the_missing_corner_of_an_l_plate_keeps_its_end() {
        let plate = cut(&block(90.0, 90.0, 4.0), &cuboid([50.0, 30.0, -1.0], [100.0, 100.0, 5.0]));
        let sheet = overhanging_wall(&plate, &cuboid([0.0, 58.0, 0.0], [80.0, 62.0, 24.0]));
        // The other leg reaches x = 90, but at y = 60 the plate stops at x = 50.
        assert!((area(&sheet.corners) - (50.0 * 22.0 + 30.0 * 24.0)).abs() < 1e-6, "{sheet:?}");
    }

    #[test]
    fn an_overhang_on_a_round_or_corner_filleted_plate_keeps_both_ends() {
        let outer = cad_geom::buffer::rounded_rectangle(90.0, 90.0, 8.0).unwrap();
        let rounded = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
        let wall = cuboid([-55.0, -2.0, 0.0], [55.0, 2.0, 24.0]);
        for plate in [disc(45.0, 0.0, 4.0), rounded] {
            check_overhang_ends(&plate, &wall);
        }
    }

    fn check_overhang_ends(plate: &Body, wall: &Body) {
        let sheet = overhanging_wall(plate, wall);
        for x in [-55.0, 55.0] {
            assert!(sheet.corners.iter().any(|c| near(*c, [x, 0.0, 0.0], 1e-8)), "{sheet:?}");
        }
        assert!(sheet.corners.iter().any(|c| (c[2] - 2.0).abs() < 1e-8), "{sheet:?}");
    }

    #[test]
    fn three_walls_meeting_at_a_corner_are_each_joined_to_both_others() {
        // A floor 40 x 40 x 2 and two walls 2 thick, 30 tall, along its x = 0 and y = 0 edges.
        // Before joining: the floor 38 x 38, each wall 38 x 28. Each sheet meets the other two;
        // the second joint of each starts at the corner the first moved. Joined, every sheet
        // reaches the halfway lines x = 1, y = 1, z = 1: the floor 39 x 39 = 1521 and each wall
        // 39 x 29 = 1131, 3783 in all.
        let corner = union(
            &union(&cuboid([0.0, 0.0, 0.0], [40.0, 40.0, 2.0]), &cuboid([0.0, 0.0, 0.0], [2.0, 40.0, 30.0])),
            &cuboid([0.0, 0.0, 0.0], [40.0, 2.0, 30.0]),
        );
        let a = analyze(&corner, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        for pairs in [a.pairs.clone(), a.pairs.iter().rev().cloned().collect()] {
            let s = sheets(&corner, &pairs).unwrap();
            let mut areas: Vec<f64> = s.iter().map(|x| area(&x.corners)).collect();
            areas.sort_by(f64::total_cmp);
            assert!((areas[0] - 1131.0).abs() < 1e-6 && (areas[1] - 1131.0).abs() < 1e-6 && (areas[2] - 1521.0).abs() < 1e-6, "{areas:?}");
            assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        }
        // Listed: three Ls from the corner (1, 1, 1), along each wall's foot on the floor and up
        // where the walls meet.
        let listed = flat_joints_as_built(&corner, &a);
        assert_eq!((listed.len(), made_count(&listed)), (3, 3), "{listed:?}");
        for to in [[1.0, 40.0, 1.0], [40.0, 1.0, 1.0], [1.0, 1.0, 30.0]] {
            assert_eq!(made_between(&listed, [1.0, 1.0, 1.0], to).0, WallsMeet::Corner, "{to:?}");
        }
    }

    #[test]
    fn round_faces_of_the_same_sweep_at_different_angles_are_not_a_whole_wall() {
        // Outside radius 10 over 0 to 90 degrees, inside radius 8 over 45 to 135, 20 long: the
        // same length, the same sweep and the same chart area, but only 45 to 90 degrees has
        // material between the two. Offsetting the whole outer face would add 0 to 45 degrees.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let section = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(-8.0 * c, 8.0 * c) },
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start: 3.0 * PI / 4.0, sweep: -FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(8.0 * c, 8.0 * c), b: Vec2::new(10.0, 0.0) },
            ],
        };
        let part = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert_eq!(round[0].confidence, Confidence::Review, "{:?}", round[0]);
        assert!(round[0].notes.iter().any(|n| n.starts_with("partial")), "{:?}", round[0]);
        // Its area is what the two share: 45 to 90 degrees (pi / 4) over the 20, at the mid
        // radius 9: 9 x 20 x pi / 4 = 45 pi, not the first face's whole quarter (90 pi).
        assert!((round[0].overlap_area - 45.0 * PI).abs() < 1e-6, "{:?}", round[0]);
        // Accepted anyway, it is not built, and its faces are reported.
        let s = sheets(&part, &a.pairs).unwrap();
        assert!(!s.iter().any(|x| x.faces == round[0].faces), "{s:?}");
        let c = completeness(&a, &s.iter().filter_map(|x| a.pairs.iter().find(|p| p.faces == x.faces).cloned()).collect::<Vec<_>>());
        assert!(round[0].faces.iter().all(|f| c.reported.iter().any(|(g, _)| g == f)), "{c:?}");
        // Chosen, the report names it and why, and does not ask for a decision already made.
        let notes = report_chosen(&a, &a.pairs, &s);
        let named = format!("the pair of faces {:?} was chosen but not built: partial", round[0].faces);
        assert!(notes.iter().any(|n| n.starts_with(&named)), "{notes:?}");
        assert!(!notes.iter().any(|n| n.contains("need a decision")), "{notes:?}");
        // Chosen alone, nothing is built: the build fails, and says why.
        let alone = std::slice::from_ref(round[0]);
        let s = sheets(&part, alone).unwrap();
        let error = something_built(&s, &report_chosen(&a, alone, &s)).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(&named), "{error}");
    }

    #[test]
    fn a_wall_meeting_a_skin_two_pairs_share_is_joined_whatever_the_pairs_order() {
        // A plate 40 long, y 0..2, with a wall 2 thick up from its right end (x 38..40, y 0..30)
        // and a rib 2 thick down from its middle (x 19..21, y -10..0), all 20 deep. The top face
        // (y = 2, x 0..38) is in two pairs: with the bottom left of the rib (x 0..19) and right of
        // it (x 21..40). Only the right one's sheet (x 21..38) reaches the wall, along the edge
        // where the top meets the wall's inner face. Joined, each sheet reaches the halfway lines
        // x = 39, x = 20 and y = 1: left 20 x 20 = 400, right 19 x 20 = 380, wall 29 x 20 = 580,
        // rib 11 x 20 = 220; 1580 in all, whichever of the two pairs comes first.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let pts = [
            p(0.0, 0.0),
            p(19.0, 0.0),
            p(19.0, -10.0),
            p(21.0, -10.0),
            p(21.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 30.0),
            p(38.0, 30.0),
            p(38.0, 2.0),
            p(0.0, 2.0),
        ];
        let part = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 4, "{:?}", a.pairs);
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        for pairs in [a.pairs.clone(), a.pairs.iter().rev().cloned().collect()] {
            let s = sheets(&part, &pairs).unwrap();
            let mut areas: Vec<f64> = s.iter().map(|x| area(&x.corners)).collect();
            areas.sort_by(f64::total_cmp);
            let expected = [220.0, 380.0, 400.0, 580.0];
            assert!(areas.len() == 4 && areas.iter().zip(expected).all(|(x, y)| (x - y).abs() < 1e-6), "{areas:?}");
            assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        }
    }

    #[test]
    fn a_round_wall_with_holes_is_refused_when_its_holes_were_asked_to_be_filled() {
        // The tube of radii 10 and 8, 50 long, drilled across at z = 25 (radius 1) through both
        // sides: the outer face has holes, which the offset carries; it cannot fill them. (The
        // holes take about pi/10 and pi/8 of the two faces' charts of 2 pi x 50 each, 0.05%
        // apart, within the 0.1% a whole wall allows; a wider drill makes the wall partial.)
        let tube = extrude(
            &Plane::XY,
            &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 10.0), holes: vec![Loop2::circle(Vec2::new(0.0, 0.0), 8.0)] }],
            0.0,
            50.0,
        )
        .unwrap()
        .pop()
        .unwrap();
        // Along y (the front plane's sketch y is -z), clear of the faces' seam at +x.
        let drill =
            extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, -25.0), 1.0), holes: vec![] }], -15.0, 30.0).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&tube, &drill, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<Pair> = a.pairs.iter().filter(|p| p.is_round()).cloned().collect();
        assert!(!round.is_empty() && round.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        assert!(sheets_with(&part, &round, &Build { carry_holes: false, suppress_holes_below: 0.0 }).is_err(), "{round:?}");
        assert!(sheets_with(&part, &round, &Build { carry_holes: true, suppress_holes_below: 5.0 }).is_err());
        assert!(sheets_with(&part, &round, &Build::default()).is_ok());
        // Each hole is about 2 wide on the outer face (the drill's diameter, along the axis and
        // round it): a size to fill below of 0.01 fills none of them, so the wall is built as
        // with none asked for; 2.5 would fill them, and is refused.
        assert!(sheets_with(&part, &round, &Build { carry_holes: true, suppress_holes_below: 0.01 }).is_ok());
        assert!(sheets_with(&part, &round, &Build { carry_holes: true, suppress_holes_below: 2.5 }).is_err());
    }

    #[test]
    fn two_blind_pockets_facing_each_other_are_filled_over_not_cut_through() {
        // A plate 40 x 30 x 2 with pockets of radius 5, 0.5 deep, at (20, 15) in its top and its
        // bottom: 1 mm of material between their floors. The two faces' openings coincide, but
        // nothing goes through: the sheet is the whole 1200 mm², filled over the 25 pi of mouth.
        let plate = block(40.0, 30.0, 2.0);
        let pocket = |z: f64| {
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(20.0, 15.0), 5.0), holes: vec![] }], z, z + 0.5).unwrap().pop().unwrap()
        };
        let cut = |b: &Body, t: &Body| solidcraft_kernel::boolean(b, t, BoolOp::Cut).unwrap().unwrap();
        let part = cut(&cut(&plate, &pocket(1.5)), &pocket(0.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let main = a.pairs.iter().find(|p| (p.thickness - 2.0).abs() < 1e-9).unwrap_or_else(|| panic!("{:?}", a.pairs));
        assert!((main.overlap_area - 1200.0).abs() < 1e-6, "{main:?}");
        assert!((main.filled_over - 25.0 * PI).abs() < 1e-3, "{main:?}");
        let s = sheets(&part, std::slice::from_ref(main)).unwrap();
        assert!(s.iter().all(|x| x.holes.is_empty()), "{s:?}");
        // A hole through the plate is still carried (a_hole_through_a_plate_... above).
    }

    #[test]
    fn a_web_between_two_skins_is_seen_wherever_the_ray_falls() {
        // The I beam's two outer flange faces, 60 apart, with the limits round 60 and no aspect
        // limit: between them is the web under one strip and air beside it. One ray down the
        // web's middle meets nothing; the inner flange faces' and the web's edges lie between.
        let beam = i_beam();
        let a = analyze(&beam, &Options { min_thickness: 50.0, max_thickness: 65.0, min_aspect: 0.0, tolerance: 0.0, mid_tolerance: 0.0 }).unwrap();
        assert_eq!(a.pairs.len(), 1, "{:?}", a.pairs);
        assert_eq!(a.pairs[0].confidence, Confidence::Review, "{:?}", a.pairs[0]);
        assert!(a.pairs[0].notes.iter().any(|n| n.starts_with("blocked")), "{:?}", a.pairs[0]);
        // Chosen anyway, it is built, and the report still says that its sheet spans air.
        let s = sheets(&beam, &a.pairs).unwrap();
        assert!(s.iter().any(|x| x.faces == a.pairs[0].faces), "{s:?}");
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(notes.iter().any(|n| n.contains("was built though it is blocked")), "{notes:?}");
        // The plain report finds the pair from its sheet and says so too.
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("was built though it is blocked")), "{notes:?}");
    }

    #[test]
    fn a_slots_width_does_not_depend_on_which_way_it_is_turned() {
        // A slot 6 long and 1 wide at 45 degrees through a plate: 6.08 across corner to corner
        // (the square root of 37), whichever way it is turned; its box along the axes is only
        // 4.95 on each side. Holes up to 5.5 filled: it is kept; up to 6.5: filled.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let (u, v) = (Vec2::new(c, c), Vec2::new(-c, c));
        let at = |s: f64, t: f64| Vec2::new(20.0 + u.x * s + v.x * t, 15.0 + u.y * s + v.y * t);
        let slot = Loop2::polygon(&[at(-3.0, -0.5), at(3.0, -0.5), at(3.0, 0.5), at(-3.0, 0.5)]);
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![slot] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&plate, &opts(5.0)).unwrap();
        let kept = sheets_with(&plate, &confident(&a), &Build { carry_holes: true, suppress_holes_below: 5.5 }).unwrap();
        assert_eq!(kept.iter().map(|s| s.holes.len()).sum::<usize>(), 1, "{kept:?}");
        let filled = sheets_with(&plate, &confident(&a), &Build { carry_holes: true, suppress_holes_below: 6.5 }).unwrap();
        assert_eq!(filled.iter().map(|s| s.holes.len()).sum::<usize>(), 0, "{filled:?}");
    }

    #[test]
    fn a_face_too_near_its_partner_says_so_not_that_it_is_too_far() {
        // A 2 mm plate with the limits 3 to 5: its big faces are 2 apart, below the thinnest.
        let a = analyze(&block(40.0, 30.0, 2.0), &Options { min_thickness: 3.0, ..opts(5.0) }).unwrap();
        let thin: Vec<&Leftover> = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::TooThin { .. })).collect();
        assert_eq!(thin.len(), 2, "{a:?}");
        assert!(thin.iter().all(|l| l.reason == Reason::TooThin { gap: 2.0 }), "{a:?}");
        let c = completeness(&a, &[]);
        assert!(c.reported.iter().filter(|(_, why)| why.contains("nearer than the thinnest")).count() == 2, "{c:?}");
    }

    #[test]
    fn faces_within_the_limits_that_do_not_overlap_say_so() {
        // Two blocks side by side, 10 apart along x: one 2 tall, the other from z = 1 to 11. The
        // first's top (z = 2) and the second's bottom (z = 1) face away from each other 1 apart,
        // within 0.5 to 1.5, but nothing of one lies across from the other.
        let part = union(&cuboid([0.0, 0.0, 0.0], [10.0, 10.0, 2.0]), &cuboid([20.0, 0.0, 1.0], [30.0, 10.0, 11.0]));
        assert_eq!(part.face_count(), 12);
        let a = analyze(&part, &Options { min_thickness: 0.5, ..opts(1.5) }).unwrap();
        assert!(a.pairs.is_empty(), "{:?}", a.pairs);
        let apart: Vec<&Leftover> = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::NoOverlap { .. })).collect();
        assert_eq!(apart.len(), 2, "{a:?}");
        assert!(apart.iter().all(|l| l.reason == Reason::NoOverlap { gap: 1.0 }), "{a:?}");
    }

    #[test]
    fn a_rim_two_walls_share_is_covered_only_when_both_are_built() {
        // The L bracket built with its 40 long leg alone (38 x 20 before joining): that leg's tip
        // is its rim, but the two L-shaped ends run up the other leg too, which is not built.
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        let long = a.pairs.iter().find(|p| (p.overlap_area - 760.0).abs() < 1e-6).cloned().unwrap_or_else(|| panic!("{:?}", a.pairs));
        let c = completeness(&a, &[long]);
        // Paired: its 2 faces; rims: its tip; reported: the other leg's 2 faces, its tip and the
        // two L-shaped ends.
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (2, 1, 5), "{c:?}");
        assert!(c.accounts_for_every_face());
        // Both built: all four are rims (an_l_brackets_rims_are_... above).
        assert_eq!(completeness(&a, &a.pairs).rims.len(), 4);
    }

    #[test]
    fn hostile_limits_are_refused() {
        let body = block(10.0, 10.0, 1.0);
        for o in [
            Options { min_thickness: f64::NAN, ..opts(5.0) },
            Options { max_thickness: f64::INFINITY, ..opts(5.0) },
            Options { min_thickness: 3.0, ..opts(2.0) },
            Options { tolerance: -1.0, ..opts(5.0) },
            Options { min_aspect: f64::NAN, ..opts(5.0) },
            Options { min_thickness: -1.0, ..opts(5.0) },
        ] {
            assert!(analyze(&body, &o).is_err(), "{o:?}");
        }
    }

    #[test]
    fn hostile_inputs_to_the_build_are_refused_not_panics() {
        let plate = block(40.0, 30.0, 2.0);
        let a = analyze(&plate, &opts(5.0)).unwrap();
        // No pairs: no sheets, and no body to make of them.
        assert!(sheets(&plate, &[]).unwrap().is_empty());
        assert!(surface_body(&[]).is_err());
        // Pairs of another body: the I-beam's faces 9 and 13 are past the plate's 6.
        let beam = i_beam();
        let other = analyze(&beam, &opts(5.0)).unwrap();
        assert!(sheets(&plate, &other.pairs).is_err());
        // A bad hole size.
        assert!(sheets_with(&plate, &a.pairs, &Build { carry_holes: true, suppress_holes_below: f64::NAN }).is_err());
        // A sheet with no corners.
        let mut s = sheets(&plate, &a.pairs).unwrap();
        s[0].corners.clear();
        assert!(surface_body(&s).is_err());
        // A sheet with NaN corners.
        let mut s = sheets(&plate, &a.pairs).unwrap();
        s[0].corners[0] = [f64::NAN, 0.0, 0.0];
        assert!(surface_body(&s).is_err());
        // A one-face surface body: nothing faces it, nothing pairs.
        let one = surface_body(&sheets(&plate, &a.pairs).unwrap()).unwrap();
        let alone = analyze(&one, &opts(5.0)).unwrap();
        assert!(alone.pairs.is_empty());
        assert_eq!(alone.leftovers.len(), 1, "{alone:?}");
        // A mesh body has no exact faces.
        let tri = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = solidcraft_kernel::mesh_body(&tri, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert!(analyze(&mesh, &opts(5.0)).is_err());
        assert!(sheets(&mesh, &[]).is_err());
        // Stored points on nothing.
        assert!(pairs_at(&plate, &a, &[[[f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0]]]).is_err());
    }

    /// A tube of radii `inner` and `outer` about the z axis, from `z0` to `z1`.
    fn tube(inner: f64, outer: f64, z0: f64, z1: f64) -> Body {
        let ring = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), outer), holes: vec![Loop2::circle(Vec2::new(0.0, 0.0), inner)] };
        extrude(&Plane::XY, &[ring], z0, z1).unwrap().pop().unwrap()
    }

    #[test]
    fn a_bore_stepped_between_two_counterbores_is_not_cut_out_at_the_counterbores_width() {
        // A plate 40 x 30 x 4 with counterbores of radius 5, 1 deep, at (20, 15) in its top and
        // its bottom, and a bore of radius 1 through between them. The faces' openings are both
        // radius 5, but at mid-thickness the wall is solid from radius 1 out: cutting the radius-5
        // mouth would take 24 pi of wall away. Not cut: the sheet is the whole 1200 mm², filled
        // over the 25 pi of mouth, and the pair needs a decision.
        let plate = block(40.0, 30.0, 4.0);
        let disc = |r: f64, z0: f64, z1: f64| {
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(20.0, 15.0), r), holes: vec![] }], z0, z1).unwrap().pop().unwrap()
        };
        let cut = |b: &Body, t: &Body| solidcraft_kernel::boolean(b, t, BoolOp::Cut).unwrap().unwrap();
        // The cutters run past the faces they open.
        let part = cut(&cut(&cut(&plate, &disc(5.0, 3.0, 5.0)), &disc(5.0, -1.0, 1.0)), &disc(1.0, -1.0, 5.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let main = a.pairs.iter().find(|p| (p.thickness - 4.0).abs() < 1e-9).unwrap_or_else(|| panic!("{:?}", a.pairs));
        assert!((main.overlap_area - 1200.0).abs() < 1e-6, "{main:?}");
        assert!((main.filled_over - 25.0 * PI).abs() < 1e-3, "{main:?}");
        assert_eq!(main.confidence, Confidence::Review, "{main:?}");
        let s = sheets(&part, std::slice::from_ref(main)).unwrap();
        assert!(s.iter().all(|x| x.holes.is_empty()), "{s:?}");
        // Built on request, the reply says the sheet fills the stepped bore, and the pair, built,
        // is no longer one that needs a decision (by `report`, which knows no choice, too).
        let notes = report_chosen(&a, std::slice::from_ref(main), &s);
        assert!(notes.iter().any(|n| n.contains("built over a bore: stepped")), "{notes:?}");
        // The other pairs for review (none built) are still counted: all but `main`.
        let others = a.pairs.iter().filter(|p| p.confidence == Confidence::Review && p.faces != main.faces).count();
        let counted = |notes: &[String]| notes.iter().any(|n| n.contains("need a decision"));
        let expected = format!("{others} pairs need a decision");
        for notes in [notes.clone(), report(&a, &s)] {
            assert_eq!(counted(&notes), others > 0, "{notes:?}");
            assert!(others == 0 || notes.iter().any(|n| n.starts_with(&expected)), "{notes:?}");
        }
    }

    #[test]
    fn a_faces_edges_are_read_loop_by_loop_in_the_records_order() {
        use solidcraft_kernel::api::record::brep::Loop;
        // A plate, the plate with two round holes, a tube and a cone.
        let plate = cuboid([0.0, 0.0, 0.0], [40.0, 30.0, 2.0]);
        let drill = |x: f64| solidcraft_kernel::cylinder(Vec3::new(x, 15.0, -1.0), Vec3::Z, 3.0, 4.0).unwrap();
        let cut = |b: &Body, t: &Body| solidcraft_kernel::boolean(b, t, BoolOp::Cut).unwrap().unwrap();
        let drilled = cut(&cut(&plate, &drill(10.0)), &drill(30.0));
        let half = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(5.0, 0.0), Vec2::new(0.0, 10.0)]), holes: vec![] };
        let cone = solidcraft_kernel::revolve(&Plane::XZ, &[half], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
        let mut most_loops = 0;
        for body in [&plate, &drilled, &tube(8.0, 10.0, 0.0, 50.0), &cone] {
            let q = Query::of(body);
            let faces = &body.try_record().unwrap().faces;
            assert_eq!(faces.len(), body.face_count());
            for (f, face) in faces.iter().enumerate() {
                let mut want = Vec::new();
                for l in &face.loops {
                    match l {
                        Loop::Edges { edges } => want.extend(edges.iter().map(|u| u.edge as usize)),
                        Loop::Vertex { .. } => {}
                    }
                }
                most_loops = most_loops.max(face.loops.len());
                assert_eq!(face_edges(&q, f), want, "face {f}");
            }
            assert!(face_edges(&q, faces.len()).is_empty(), "no face past the last");
        }
        // The drilled plate's top has its outline and two holes.
        assert_eq!(most_loops, 3);
        // A loop of one vertex, put first in a face of the plate, has no edge and is passed over.
        let mut record = plate.try_record().unwrap().clone();
        let edges = face_edges(&Query::new(&record), 0);
        record.faces[0].loops.insert(0, Loop::Vertex { vertex: 0 });
        assert_eq!((edges.len(), face_edges(&Query::new(&record), 0)), (4, edges));
    }

    // The stub build has no solidcore to answer the held bodies' queries, nor the helper that holds them.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_held_bodys_loops_are_read_without_its_record() {
        // Bodies another kernel holds, which answers their queries: the same answers as for the
        // bodies themselves, and their records are never read.
        let hold = |b: &Body| crate::sheet_surface_shadow::tests::sampled_once::hold(b, true);
        let cut = |b: &Body, t: &Body| solidcraft_kernel::boolean(b, t, BoolOp::Cut).unwrap().unwrap();
        // The tube of radii 8 and 10, 50 long, drilled across through both sides (radius 1).
        let drill =
            extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, -25.0), 1.0), holes: vec![] }], -15.0, 30.0).unwrap().pop().unwrap();
        let part = cut(&tube(8.0, 10.0, 0.0, 50.0), &drill);
        let held = hold(&part);
        let (own, q) = (Query::of(&part), Query::of(&held));
        for f in 0..part.face_count() {
            let edges = face_edges(&q, f);
            assert!(!edges.is_empty() && edges == face_edges(&own, f), "face {f}: {edges:?}");
        }
        let wall = |r: f64| {
            let round = |f: &usize| matches!(face_surface(&part, *f), Some(FaceSurface::Cylinder { radius, .. }) if (radius - r).abs() < 1e-9);
            (0..part.face_count()).find(round).unwrap()
        };
        let (inner, outer) = (wall(8.0), wall(10.0));
        // Every opening of either wall leads through to the other one.
        let options = opts(5.0);
        let look = Look { body: &held, q: &q, opts: &options, tol: 1e-6, samples: &[] };
        assert!(openings_match(&look, [outer, inner], [0.0; 3], [0.0, 0.0, 1.0]));
        // Each hole is about 2 wide: a size to fill below of 0.01 fills none, 2.5 fills them.
        let filled = |below: f64| round_hole_filled(&held, outer, &Build { carry_holes: true, suppress_holes_below: below });
        assert!(!filled(0.01) && filled(2.5));
        assert_eq!(held.held_record_reads(), Some((false, 0)), "the tube's record");
        // The top of a plate 40 x 30 with a square opening 10 x 10: 1100 mm², a hole, eight sides.
        let plate = cut(&block(40.0, 30.0, 2.0), &cuboid([10.0, 10.0, -1.0], [20.0, 20.0, 3.0]));
        let top = face_at(&plate, [30.0, 5.0, 2.0]).unwrap();
        let held = hold(&plate);
        let frame = Frame { origin: [0.0, 0.0, 2.0], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0] };
        let (region, sides) = polygon_region(&Query::of(&held), top, &frame, 1e-3).unwrap();
        assert!((region.area() - 1100.0).abs() < 1e-9, "{region:?}");
        assert_eq!((region.holes.len(), sides.len()), (1, 8));
        assert_eq!(held.held_record_reads(), Some((false, 0)), "the plate's record");
    }

    /// Bodies another kernel holds that have no record to give.
    // The stub build has no solidcore to answer their queries.
    #[cfg(feature = "solidcore")]
    pub(crate) mod no_record {
        use solidcraft_kernel::api::eval::{CurveEval as _, RecordEval as _};
        use solidcraft_kernel::api::{BackendError, BackendId, EdgeExact, Exported, HeldBody, HeldCurve, HeldQueries, HeldSurface, HeldTopology};
        use solidcraft_kernel::{Body, FaceExact, FaceSurface, RecordEvaluator, face_surface};

        use super::array;

        /// It answers its topology, its queries, its surfaces and its edges' curves as `own` does
        /// (each face's exact surface from `surfaces`), and refuses its record.
        #[derive(Debug)]
        struct Held {
            own: Body,
            asked: Body,
            surfaces: Vec<FaceExact>,
        }

        /// `b`, held without a record.
        pub(crate) fn hold(b: &Body) -> Body {
            hold_on(b, (0..b.face_count()).map(|f| b.face_exact(f).unwrap()).collect())
        }

        /// [`hold`], its faces said to lie on `surfaces`.
        pub(crate) fn hold_on(b: &Body, surfaces: Vec<FaceExact>) -> Body {
            let asked = crate::sheet_surface_shadow::tests::sampled_once::hold(b, true);
            Body::held(std::sync::Arc::new(Held { own: b.clone(), asked, surfaces }))
        }

        fn ix(id: u64) -> Option<usize> {
            usize::try_from(id).ok()
        }

        impl HeldBody for Held {
            fn backend(&self) -> BackendId {
                BackendId("no record")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Err(BackendError::Unsupported("this kernel gives no record".into()))
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
                self.asked.held_body()?.topology()
            }
            fn tolerance(&self) -> Option<f64> {
                Some(self.own.tolerance())
            }
            fn is_sheet(&self) -> Option<bool> {
                Some(self.own.is_surface())
            }
            fn queries(&self) -> Option<Result<Box<dyn HeldQueries + '_>, BackendError>> {
                self.asked.held_body()?.queries()
            }
            fn face_surface(&self, face: u64) -> Option<Result<HeldSurface, BackendError>> {
                Some(Ok(match face_surface(&self.own, ix(face)?) {
                    Some(FaceSurface::Plane { normal, point }) => HeldSurface::Plane { point: array(point), normal: array(*normal) },
                    Some(FaceSurface::Cylinder { origin, axis, radius }) => {
                        HeldSurface::Cylinder { origin: array(origin), axis: array(*axis), radius }
                    }
                    Some(other) => panic!("a surface no test here holds: {other:?}"),
                    None => HeldSurface::Spline,
                }))
            }
            fn face_exact(&self, face: u64) -> Option<Result<FaceExact, BackendError>> {
                self.surfaces.get(ix(face)?).cloned().map(Ok)
            }
            fn vertex_point(&self, vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
                self.own.vertex_point(ix(vertex)?).map(|p| Ok(array(p)))
            }
            fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
                Some(Ok(Box::new(Along(self.own.edge_exact(ix(edge)?)?))))
            }
            fn edge_tolerance(&self, edge: u64) -> Option<Result<f64, BackendError>> {
                self.own.edge_tolerance(ix(edge)?).map(Ok)
            }
        }

        /// The curve of one edge.
        #[derive(Debug)]
        struct Along(EdgeExact);

        impl HeldCurve for Along {
            fn interval(&self) -> [f64; 2] {
                self.0.interval
            }
            fn point(&self, t: f64) -> Option<[f64; 3]> {
                RecordEvaluator::default().curve(self.0.parameters()).ok()?.point(t).map(array)
            }
            fn tangent(&self, _: f64) -> Option<[f64; 3]> {
                None
            }
            fn exact(&self) -> Option<EdgeExact> {
                Some(self.0.clone())
            }
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_sheets_bound_is_read_from_the_kind_of_each_face_and_not_from_a_record() {
        use solidcraft_kernel::FaceExact;
        use solidcraft_kernel::api::record::brep::{Frame, Surface as S};
        // The sheet halfway through a plate 40 x 30 x 2, one flat face: it is exact.
        let plate = block(40.0, 30.0, 2.0);
        let sheet = surface_body(&sheets(&plate, &analyze(&plate, &opts(5.0)).unwrap().pairs).unwrap()).unwrap();
        assert_eq!(sheet.face_count(), 1);
        let bound = |made: &Body| sheet_bound(&plate, 0, made, 1.0, 0.1);
        assert_eq!(bound(&sheet).unwrap(), Some(0.0));
        // The same sheet held by a kernel that gives no record, its face named as each kind of surface.
        let named = |surface: S| no_record::hold_on(&sheet, vec![FaceExact { surface, form: None }]);
        let (o, x, y) = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let frame = || Frame { origin: o, x_axis: x, y_axis: y };
        for exact in [
            S::Plane { origin: o, u_axis: x, v_axis: y },
            S::PlaneThrough { origin: o, u_point: x, v_point: y },
            S::Cylinder { frame: frame(), radius: 5.0 },
            S::Cone { frame: frame(), radius_at_origin: 5.0, half_angle: 0.5 },
            S::Sphere { frame: frame(), radius: 5.0 },
            S::Torus { frame: frame(), major_radius: 5.0, minor_radius: 2.0, tube_start: 0.0 },
            S::BallPatch { center: o, radius: 5.0 },
        ] {
            let held = named(exact.clone());
            assert_eq!(bound(&held).unwrap(), Some(0.0), "{exact:?}");
            assert_eq!(held.held_record_reads(), Some((false, 0)), "{exact:?}");
        }
        // A freeform face is no exact one: it is measured. A block with one bowed side, and that
        // side's sheet 1 inside it: proved within 0.01 for the depth it was made at, not for 1.5.
        // A kernel that gives no record can't have it measured, and is no proof that it is exact.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let bow = Seg2::Cubic { p0: p(40.0, 0.0), p1: p(44.0, 10.0), p2: p(44.0, 20.0), p3: p(40.0, 30.0) };
        let segs = vec![line(p(0.0, 0.0), p(40.0, 0.0)), bow, line(p(40.0, 30.0), p(0.0, 30.0)), line(p(0.0, 30.0), p(0.0, 0.0))];
        let bowed = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let sides: Vec<usize> = (0..bowed.face_count()).filter(|f| face_surface(&bowed, *f).is_none()).collect();
        let &[side] = sides.as_slice() else { panic!("one bowed side, not {sides:?}") };
        let inside = offset_surface(&bowed, &[side], -1.0, 1e-3).unwrap();
        let proved = sheet_bound(&bowed, side, &inside, 1.0, 0.01).unwrap();
        assert!(proved.is_some_and(|b| b <= 0.01), "{proved:?}");
        assert_eq!(sheet_bound(&bowed, side, &inside, 1.5, 0.01).unwrap(), None);
        assert!(sheet_bound(&bowed, side, &no_record::hold(&inside), 1.0, 0.01).is_err());
        // Nor is a round about a circle, which is held as a blend, though its shape is a torus.
        let pin = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let rounded = solidcraft_kernel::fillet(&pin, &[Vec3::new(10.0, 0.0, 20.0)], 2.0).unwrap();
        let blends = (0..rounded.face_count()).filter(|f| matches!(rounded.face_exact(*f).unwrap().surface, S::Blend { .. })).count();
        assert_eq!((rounded.face_count(), blends), (4, 1));
        assert!(!matches!(bound(&rounded), Ok(Some(_))), "{:?}", bound(&rounded));
        // A mesh body has no exact face to measure.
        let tri = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = solidcraft_kernel::mesh_body(&tri, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert_eq!(bound(&mesh).unwrap(), Some(0.0));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn walls_that_meet_are_found_in_a_body_without_a_record() {
        // An L of two walls, which meet once, and a U of three: each side wall meets the floor
        // between them, and the two side walls do not meet.
        let ell = l_bracket();
        let pts = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (38.0, 30.0), (38.0, 2.0), (2.0, 2.0), (2.0, 30.0), (0.0, 30.0)];
        let outline = Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y)));
        let channel = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let kind = FlatJointKind::Unread("not read".into());
        for (part, walls) in [(&ell, 2), (&channel, 3)] {
            let pairs = analyze(part, &opts(5.0)).unwrap().pairs;
            assert_eq!(pairs.len(), walls);
            let found = meeting_anywhere(part, &pairs, &kind);
            // The floor is the wall whose faces lie at y = 0 and y = 2.
            let floor = pairs.iter().position(|p| p.points.iter().all(|at| at[1] < 2.0 + 1e-6)).unwrap();
            let mut meeting: Vec<Vec<usize>> = found.iter().map(|j| j.pairs.clone()).collect();
            meeting.sort();
            let want: Vec<Vec<usize>> = (0..walls).filter(|w| *w != floor).map(|w| vec![w.min(floor), w.max(floor)]).collect();
            assert_eq!(meeting, want);
            // The same joints in the same order, and the record is never asked for.
            let held = no_record::hold(part);
            assert_eq!(meeting_anywhere(&held, &pairs, &kind), found);
            assert_eq!(held.held_record_reads(), Some((false, 0)));
        }
    }

    #[test]
    fn a_sheets_four_open_edges_are_read_and_a_solid_or_a_mesh_body_has_none() {
        // The sheet halfway through a plate 40 x 30 x 2: its outline at z = 1, one open edge a side.
        let plate = block(40.0, 30.0, 2.0);
        let sheet = surface_body(&sheets(&plate, &analyze(&plate, &opts(5.0)).unwrap().pairs).unwrap()).unwrap();
        let ends = open_edge_points(&sheet).unwrap();
        assert_eq!(ends.len(), 4, "{ends:?}");
        let corners = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)].map(|(x, y)| Vec3::new(x, y, 1.0));
        for side in 0..4 {
            // Nine points evenly along the side, one way or the other.
            let (from, to) = (corners[side], corners[(side + 1) % 4]);
            let along = |points: &[Vec3], a: Vec3, b: Vec3| {
                points.len() == 9 && points.iter().zip(0..9).all(|(p, k)| p.dist(a + (b - a) * (f64::from(k) / 8.0)) < 1e-9)
            };
            let on_side = ends.iter().filter(|points| along(points, from, to) || along(points, to, from)).count();
            assert_eq!(on_side, 1, "side {side}: {ends:?}");
        }
        // Each edge of the solid plate bounds two faces.
        assert!(open_edge_points(&plate).unwrap().is_empty());
        // A mesh body has no exact edges.
        let tri = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = solidcraft_kernel::mesh_body(&tri, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert!(open_edge_points(&mesh).unwrap().is_empty());
    }

    #[test]
    fn a_blind_pocket_in_a_tubes_outside_keeps_the_round_wall_from_being_built() {
        // The tube of radii 8 and 10, 50 long, with a pocket of radius 1 from outside at z = 25,
        // its floor 9.5 from the axis: the outer face has an opening the bore has not. Its chart
        // area changes by about pi in 2 pi x 500, so the extents and areas still agree; the
        // openings do not. The outer face's offset would carry a hole the wall has not.
        let pocket =
            extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, -25.0), 1.0), holes: vec![] }], 9.5, 14.5).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&tube(8.0, 10.0, 0.0, 50.0), &pocket, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert_eq!(round[0].confidence, Confidence::Review, "{:?}", round[0]);
        assert!(round[0].notes.iter().any(|n| n.starts_with("opening")), "{:?}", round[0]);
        // Accepted anyway, it is not built.
        let s = sheets(&part, &a.pairs).unwrap();
        assert!(!s.iter().any(|x| x.faces == round[0].faces), "{s:?}");
    }

    #[test]
    fn a_cavity_closed_inside_a_tubes_wall_needs_a_decision() {
        // The tube of radii 8 and 10, 50 long, with a closed box-shaped void inside its wall:
        // x -0.4..0.4, y 8.6..9.4, z 20..30 (its corners lie 8.6 to 9.41 from the axis, all
        // inside). Neither face's outline or openings change, and its faces are flat, so no
        // round face lies between the two; its edges do: the pair needs a decision.
        let void = cuboid([-0.4, 8.6, 20.0], [0.4, 9.4, 30.0]);
        let part = solidcraft_kernel::boolean(&tube(8.0, 10.0, 0.0, 50.0), &void, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert_eq!(round[0].confidence, Confidence::Review, "{:?}", round[0]);
        assert!(round[0].notes.iter().any(|n| n.starts_with("blocked")), "{:?}", round[0]);
        // The same tube without the void is one wall, built without a decision.
        let clear = analyze(&tube(8.0, 10.0, 0.0, 50.0), &opts(5.0)).unwrap();
        assert!(clear.pairs.iter().any(|p| p.is_round() && p.confidence == Confidence::High), "{:?}", clear.pairs);
    }

    #[test]
    fn a_cavity_is_found_in_a_tubes_wall_when_its_edges_come_after_many_others() {
        // The tube of radii 8 and 10, 50 long, standing on a plate with 12 sides, 20 thick, and the
        // same void inside its wall. The body has far more edges than faces, and the void's are its
        // last: a search that stops at the number of faces reads none of them.
        let corner = |k: u32| {
            let angle = f64::from(k) * PI / 6.0;
            Vec2::new(30.0 * angle.det_cos(), 30.0 * angle.det_sin())
        };
        let twelve = Region2 { outer: Loop2::polygon(&(0..12).map(corner).collect::<Vec<_>>()), holes: vec![] };
        let plate = extrude(&Plane::XY, &[twelve], -20.0, 0.0).unwrap().pop().unwrap();
        let clear = union(&plate, &tube(8.0, 10.0, 0.0, 50.0));
        let part = solidcraft_kernel::boolean(&clear, &cuboid([-0.4, 8.6, 20.0], [0.4, 9.4, 30.0]), BoolOp::Cut).unwrap().unwrap();
        // The void adds 6 faces and 12 edges; every edge read inside its box is one of those 12.
        assert_eq!((part.face_count(), part.edge_count()), (clear.face_count() + 6, clear.edge_count() + 12));
        let q = Query::of(&part);
        let of_void: Vec<usize> = (0..part.edge_count())
            .filter(|e| {
                let [t0, t1] = q.edge_interval(*e).unwrap();
                let (p, _) = q.edge_at(*e, 0.5 * (t0 + t1)).unwrap();
                p.x.abs() < 0.5 && (8.5..9.5).contains(&p.y) && (19.5..30.5).contains(&p.z)
            })
            .collect();
        assert_eq!(of_void.len(), 12, "{of_void:?}");
        assert!(of_void[0] >= part.face_count(), "edges {of_void:?} of {} faces", part.face_count());
        let blocked = |body: &Body| {
            let a = analyze(body, &opts(5.0)).unwrap();
            let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
            assert_eq!(round.len(), 1, "{:?}", a.pairs);
            round[0].notes.iter().any(|n| n.starts_with("blocked: an edge of the body runs inside the round wall"))
        };
        assert!(blocked(&part));
        assert!(!blocked(&clear));
    }

    #[test]
    fn a_short_small_ring_on_a_long_plate_is_still_paired() {
        // A plate 10,000 x 20 x 2 with a ring of radii 3 and 5, 2 tall (z = 2 to 4), standing on
        // it at the origin. A thousandth of the body is about 10: a probe that far from the
        // ring's faces misses a band 2 tall along the axis, and round a radius of 3 or 5 leaves
        // the cylinder by far more than half of it. The ring is still one round wall 2 thick.
        let part = union(&cuboid([-10.0, -10.0, 0.0], [9990.0, 10.0, 2.0]), &tube(3.0, 5.0, 2.0, 4.0));
        let loose = Options { min_thickness: 0.0, max_thickness: 2.5, min_aspect: 0.0, tolerance: 0.0, mid_tolerance: 0.0 };
        let a = analyze(&part, &loose).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert!((round[0].thickness - 2.0).abs() < 1e-9, "{:?}", round[0]);
        // Its pick points lie on radii 5 and 3, on the band.
        for p in round[0].points {
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!(((r - 5.0).abs() < 1e-6 || (r - 3.0).abs() < 1e-6) && (2.0..=4.0).contains(&p[2]), "{p:?}");
        }
        // The plate's own wall is paired too.
        assert!(a.pairs.iter().any(|p| !p.is_round() && (p.thickness - 2.0).abs() < 1e-9), "{:?}", a.pairs);
    }

    #[test]
    fn two_tubes_one_inside_the_other_are_not_one_thick_wall() {
        // Tubes of radii 8 to 10 and 12 to 14, 50 long, joined by a ring of radii 8 to 14 from
        // z = 50 to 52. With limits up to 7 and no aspect limit, the bore (8) and the outside
        // (14) face each other 6 apart over the same length, but the faces at 10 and 12 lie
        // between them over it: air between two walls, not one wall 6 thick.
        let part = union(&union(&tube(8.0, 10.0, 0.0, 50.0), &tube(12.0, 14.0, 0.0, 50.0)), &tube(8.0, 14.0, 50.0, 52.0));
        let loose = Options { min_thickness: 0.0, max_thickness: 7.0, min_aspect: 0.0, tolerance: 0.0, mid_tolerance: 0.0 };
        let a = analyze(&part, &loose).unwrap();
        let across: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round() && (p.thickness - 6.0).abs() < 1e-9).collect();
        assert!(!across.is_empty(), "{:?}", a.pairs);
        for p in across {
            assert_eq!(p.confidence, Confidence::Review, "{p:?}");
            assert!(p.notes.iter().any(|n| n.starts_with("blocked")), "{p:?}");
        }
        // One tube of radii 8 to 14: one wall 6 thick, its sheet at radius 11.
        let solid = tube(8.0, 14.0, 0.0, 50.0);
        let a = analyze(&solid, &loose).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert!(round.len() == 1 && round[0].confidence == Confidence::High && (round[0].thickness - 6.0).abs() < 1e-9, "{:?}", a.pairs);
        let s = sheets(&solid, &confident(&a)).unwrap();
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        // 2 pi 11 x 50 = 1100 pi.
        assert!((m.area - 1100.0 * PI).abs() < 1100.0 * PI * 1e-3, "{m:?}");
    }

    #[test]
    fn a_bore_and_an_outside_at_different_places_along_the_axis_are_no_pair() {
        // A tube of radii 8 to 20 from z = 0 to 10 on a solid round of radius 14 from z = 10 to
        // 30: the bore (8) and the round's outside (14) face each other 6 apart, within 0 to 7,
        // but over z 0..10 and z 10..30: they share no area, so they are no pair, and both say
        // that a face 6 away does not overlap them.
        let round =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 14.0), holes: vec![] }], 10.0, 20.0).unwrap().pop().unwrap();
        let part = union(&tube(8.0, 20.0, 0.0, 10.0), &round);
        let loose = Options { min_thickness: 0.0, max_thickness: 7.0, min_aspect: 0.0, tolerance: 0.0, mid_tolerance: 0.0 };
        let a = analyze(&part, &loose).unwrap();
        assert!(!a.pairs.iter().any(Pair::is_round), "{:?}", a.pairs);
        let apart = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::NoOverlap { gap } if (gap - 6.0).abs() < 1e-9)).count();
        assert_eq!(apart, 2, "{:?}", a.leftovers);
    }

    /// A disc of radius `r` about the z axis from `z0` to `z1`.
    fn disc(r: f64, z0: f64, z1: f64) -> Body {
        extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), r), holes: vec![] }], z0, z1).unwrap().pop().unwrap()
    }

    fn cut(a: &Body, b: &Body) -> Body {
        solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap()
    }

    /// The total area of the sheets, each a body of its own.
    fn sheet_area(s: &[Sheet]) -> f64 {
        surface_bodies(s, false).unwrap().iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum()
    }

    /// A plate 60 x 60 x 4 (z 0..4) and a tube of radii 8 and 10 standing on it at the origin up
    /// to z = 40, its bore of radius 8 running on through the plate.
    fn tube_on_plate() -> Body {
        let part = union(&cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, 4.0]), &tube(8.0, 10.0, 2.0, 40.0));
        cut(&part, &disc(8.0, -1.0, 41.0))
    }

    #[test]
    fn a_tube_on_a_plate_is_joined_on_the_circle_its_halfway_cylinder_meets_the_plates_halfway_plane() {
        // The plate's sheet at z = 2 reaches in to the tube's halfway radius 9: 3600 - 81 pi. The
        // tube's sheet, radius 9, runs from its top (z = 40) down to the plate's halfway plane
        // (z = 2): 2 pi 9 38 = 684 pi. Before the joint the tube's sheet stood on the plate's top
        // (z = 4, 648 pi) and the plate's sheet had the bore's hole (3600 - 64 pi).
        let part = tube_on_plate();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!((round.len(), flat.len()), (1, 1), "{:?}", a.pairs);
        // The tube's wall: its outside (z 4..40) is all faced by the bore (z 0..40), which runs on
        // only past its end: one wall, built from the outside's offset.
        assert_eq!(round[0].confidence, Confidence::High, "{:?}", round[0]);
        assert!((round[0].overlap_area - 648.0 * PI).abs() < 648.0 * PI * 1e-3, "{:?}", round[0]);
        assert_eq!(flat[0].confidence, Confidence::High, "{:?}", flat[0]);
        assert!((flat[0].overlap_area - (3600.0 - 64.0 * PI)).abs() < 1e-3, "{:?}", flat[0]);
        // No two flat walls meet: no joint between flat walls is listed.
        assert!(flat_joints_as_built(&part, &a).is_empty());
        // One joint, a circle of radius 9 about (0, 0, 2).
        assert_eq!(a.joints.len(), 1, "{:?}", a.joints);
        let JointKind::Circle { centre, radius } = a.joints[0].kind.clone() else { panic!("{:?}", a.joints) };
        assert!((radius - 9.0).abs() < 1e-9 && near(centre, [0.0, 0.0, 2.0], 1e-9), "{:?}", a.joints);
        let s = sheets(&part, &confident(&a)).unwrap();
        let expected = 3600.0 + 603.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected}");
        let plate = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        assert_eq!(plate.holes.len(), 1, "{plate:?}");
        assert!(round_about(&plate.holes[0], Vec2::new(0.0, 0.0), 9.0, 9.0, 1e-6), "{plate:?}");
        // Nothing is left unjoined or filled over: the tube's foot is the joint's.
        let notes = report(&a, &s);
        assert!(!notes.iter().any(|n| n.contains("a joint") || n.contains("filled over")), "{notes:?}");
        // Sewn into one body, the same area.
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-4, "{m:?}");
    }

    #[test]
    fn round_ends_needing_different_travels_are_carried_each_its_own_distance() {
        // A tube between plates 4 and 4.002 thick: its sheet's ends travel 2 and 2.001 to the
        // plates' halfway planes. In a body about 94 across the joint tolerance is about 1e-4;
        // the old grouping slack (100 times it, about 1e-2) took both ends together and carried
        // both 2, so the second stopped 0.001 short. Now two extensions, each its own distance.
        // Two edges of one end (the same 2, to rounding) are still carried together.
        let tol = 94.0 * 1e-6;
        let end = |flat: usize, z: f64, distance: f64| RoundEnd { round: 2, flat, at: [9.0, 0.0, z], distance };
        let ends = vec![end(0, 4.0, 2.0), end(1, 36.0, 2.001), end(0, 4.0, 2.0 + 1e-12)];
        let groups = carried_together(ends, tol);
        assert_eq!(groups.len(), 2, "{groups:?}");
        assert_eq!(groups[0].0, 2.0, "{groups:?}");
        assert_eq!(groups[0].1.len(), 2, "{groups:?}");
        assert_eq!(groups[1], (2.001, vec![[9.0, 0.0, 36.0]]), "{groups:?}");
        // Ends as far as each other (within tol) go in one extension.
        let both = carried_together(vec![end(0, 4.0, 2.0), end(1, 36.0, 2.0 + tol * 0.5)], tol);
        assert_eq!(both.len(), 1, "{both:?}");
        assert!(carried_together(Vec::new(), tol).is_empty());
    }

    #[test]
    fn half_a_tube_on_a_plate_is_not_joined_on_a_circle_but_the_whole_tube_is() {
        // Half a tube (radii 8 and 10, angles 0 to 180 degrees, z 2..40) standing on the plate
        // 60 x 60 x 4: its two faces cover the same half of the wall, so it is a whole wall, but
        // it does not go round its axis. The plate's halfway plane z = 2 meets its halfway
        // cylinder in an arc only: no circle joint, reported not joined (in the analysis and the
        // build), and the plate's sheet keeps its own edge there.
        let half = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(8.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
                    Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(-8.0, 0.0) },
                    Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start: PI, sweep: -PI },
                ],
            },
            holes: vec![],
        };
        let wall = extrude(&Plane::XY, &[half], 2.0, 40.0).unwrap().pop().unwrap();
        let part = union(&cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, 4.0]), &wall);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<usize> = a.pairs.iter().enumerate().filter(|(_, p)| p.is_round()).map(|(i, _)| i).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert!(a.pairs[round[0]].round.as_ref().is_some_and(|r| r.whole && !r.full), "{:?}", a.pairs[round[0]]);
        assert!(!a.joints.iter().any(|j| matches!(j.kind, JointKind::Circle { .. })), "{:?}", a.joints);
        let arc = a
            .joints
            .iter()
            .filter(|j| j.pairs[1] == round[0] && matches!(&j.kind, JointKind::Open(why) if why.contains("does not go all the way round")))
            .count();
        assert_eq!(arc, 1, "{:?}", a.joints);
        let s = sheets(&part, &a.pairs).unwrap();
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(notes.iter().any(|n| n.contains("a joint with the round wall") && n.contains("does not go all the way round")), "{notes:?}");
        // The round sheet stands on the plate's top, z 4..40, uncarried: pi 9 36 = 324 pi.
        let tube_sheet = s.iter().find(|x| x.body.is_some()).unwrap_or_else(|| panic!("{s:?}"));
        let m = solidcraft_kernel::measure(tube_sheet.body.as_ref().unwrap()).unwrap();
        assert!((m.area - 324.0 * PI).abs() < 324.0 * PI * 1e-4, "{m:?}");
        // The whole tube still is joined on the circle.
        let a = analyze(&tube_on_plate(), &opts(5.0)).unwrap();
        assert!(a.pairs.iter().any(|p| p.round.as_ref().is_some_and(|r| r.full)), "{:?}", a.pairs);
        assert!(a.joints.iter().any(|j| matches!(j.kind, JointKind::Circle { .. })), "{:?}", a.joints);
    }

    #[test]
    fn a_ring_round_a_tube_is_a_t_joined_on_the_circle_of_the_tubes_halfway_radius() {
        // A tube of radii 8 and 10, z 0..40, with a ring of radii 10 to 30, z 18..22, round it.
        // The ring's sheet at z = 20 reaches in to radius 9: pi (900 - 81) = 819 pi. The tube's
        // outside is cut in two by the ring; each half's sheet runs to z = 20, together the whole
        // 2 pi 9 40 = 720 pi. In all 1539 pi.
        let part = union(&tube(8.0, 10.0, 0.0, 40.0), &tube(9.0, 30.0, 18.0, 22.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!((round.len(), flat.len()), (2, 1), "{:?}", a.pairs);
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        let circles = a.joints.iter().filter(|j| matches!(j.kind, JointKind::Circle { radius, .. } if (radius - 9.0).abs() < 1e-9)).count();
        assert_eq!((a.joints.len(), circles), (2, 2), "{:?}", a.joints);
        let s = sheets(&part, &confident(&a)).unwrap();
        let expected = 1539.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected}");
        let notes = report(&a, &s);
        assert!(!notes.iter().any(|n| n.contains("a joint") || n.contains("filled over")), "{notes:?}");
        // The ring's step (the tube's wall between its faces) is the joint's while the tube is
        // built with it, and said again when the ring is built without the tube.
        let ring = flat[0];
        assert!(!ring.explained.is_empty(), "{ring:?}");
        assert!(!notes.iter().any(|n| n.contains("that accounts for it is not made")), "{notes:?}");
        let alone = sheets(&part, std::slice::from_ref(ring)).unwrap();
        let notes = report_chosen(&a, std::slice::from_ref(ring), &alone);
        assert!(notes.iter().any(|n| n.contains("that accounts for it is not made")), "{notes:?}");
    }

    #[test]
    fn a_cups_bottom_reaches_out_to_the_circle_of_its_walls_halfway_radius() {
        // A cup: a bottom of radius 20, z 0..2, and a wall of radii 18 and 20 up to z = 40. The
        // bottom's sheet at z = 1 reaches out from its floor's radius 18 to 19: 361 pi. The
        // wall's, radius 19, runs from z = 40 down to z = 1: 2 pi 19 39 = 1482 pi. In all 1843 pi.
        let part = union(&disc(20.0, 0.0, 2.0), &tube(18.0, 20.0, 1.0, 40.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        let s = sheets(&part, &confident(&a)).unwrap();
        let expected = 1843.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected} {:?} {:?}", a.pairs, a.joints);
        assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        // The bottom's sheet reaches radius 19 and no farther.
        let floor = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        assert!(round_about(&floor.outline, Vec2::new(0.0, 0.0), 19.0, 19.0, 1e-6), "{floor:?}");
        // A hole of radius 2 through the bottom, 8 off the axis, stays open: the bottom's sheet
        // is 361 pi - 4 pi = 357 pi, the whole 1839 pi.
        let hole =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(8.0, 0.0), 2.0), holes: vec![] }], -1.0, 3.0).unwrap().pop().unwrap();
        let holed = cut(&part, &hole);
        let a = analyze(&holed, &opts(5.0)).unwrap();
        let s = sheets(&holed, &confident(&a)).unwrap();
        let floor = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        assert_eq!(floor.holes.len(), 1, "{floor:?}");
        assert!(round_about(&floor.holes[0], Vec2::new(8.0, 0.0), 2.0, 2.0, 1e-6), "{floor:?}");
        let expected = 1839.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected} {:?} {:?}", a.pairs, a.joints);
    }

    #[test]
    fn a_slanted_bore_through_a_plate_is_carried_as_the_ellipse_it_cuts_the_halfway_plane_in() {
        // A plate 40 x 30 x 2 with a bore of radius 3 through (20, 15, 1), its axis tilted 30
        // degrees from z: the halfway plane z = 1 cuts it in an ellipse of semi-axes 3 and
        // 3 / cos 30, centred at (20, 15). The sheet is 1200 - 9 pi / cos 30. The two faces'
        // openings are that ellipse moved 1 tan 30 either way; what they share is smaller.
        let (s30, c30) = (30f64.to_radians().det_sin(), 30f64.to_radians().det_cos());
        let axis = Vec3::new(s30, 0.0, c30);
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 1.0) - axis * 10.0, axis, 3.0, 20.0).unwrap();
        let part = cut(&block(40.0, 30.0, 2.0), &drill);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - 9.0 * PI / c30;
        assert!((flat[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].confidence, Confidence::High, "{:?}", flat[0]);
        // The bore's slant is no opening filled over.
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 1, "{s:?}");
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
        // Square to the plate, the bore's own section is the openings': 1200 - 9 pi, as before.
        let square =
            cut(&block(40.0, 30.0, 2.0), &solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 4.0).unwrap());
        let a = analyze(&square, &opts(5.0)).unwrap();
        let m = solidcraft_kernel::measure(&surface_body(&sheets(&square, &confident(&a)).unwrap()).unwrap()).unwrap();
        assert!((m.area - (1200.0 - 9.0 * PI)).abs() < 0.05, "{m:?}");
    }

    #[test]
    fn a_steep_bore_whose_mouths_share_nothing_is_still_carried_as_its_ellipse() {
        // A plate 40 x 30 x 4 with a bore of radius 1 through (20, 15, 2), its axis tilted 60
        // degrees from z: each face's mouth is an ellipse 4 long (2 / cos 60) whose centres lie
        // 2 tan 60 = 3.46 either side of (20, 15), so the two mouths share nothing. The halfway
        // plane z = 2 cuts the bore in the ellipse of semi-axes 1 and 1 / cos 60 = 2: the sheet
        // is 1200 - 2 pi, one hole, nothing filled over.
        let (s60, c60) = (3f64.sqrt() / 2.0, 0.5);
        let axis = Vec3::new(s60, 0.0, c60);
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 2.0) - axis * 10.0, axis, 1.0, 20.0).unwrap();
        let part = cut(&block(40.0, 30.0, 4.0), &drill);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - 2.0 * PI;
        assert!((flat[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        assert_eq!(flat[0].confidence, Confidence::High, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 1, "{s:?}");
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
    }

    #[test]
    fn a_bore_tilted_one_in_4096_is_cut_as_its_halfway_section() {
        // A plate 40 x 30 x 4 with a bore of radius 1 through (20, 15, 2), its axis (1, 0, 4096):
        // the halfway plane z = 2 cuts it in the ellipse of semi-axes 1 and √(1 + 2^-24) (the two
        // differ by about 3e-8, within the circle-joint tolerance), but its mouths lie 4 / 4096
        // = 0.00098 apart, and what they share is about 0.002 mm² short of the section. The
        // sheet is 1200 - pi √(1 + 2^-24), one hole, nothing filled over.
        let axis = Vec3::new(1.0, 0.0, 4096.0) * (1.0 / (1.0f64 + 4096.0 * 4096.0).sqrt());
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 2.0) - axis * 10.0, axis, 1.0, 20.0).unwrap();
        let part = cut(&block(40.0, 30.0, 4.0), &drill);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - PI * (1.0f64 + 1.0 / (4096.0 * 4096.0)).sqrt();
        assert!((flat[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 1, "{s:?}");
    }

    #[test]
    fn two_parallel_slanted_bores_close_together_are_two_holes() {
        // A plate 40 x 30 x 4 with two bores of radius 1, their axes tilted 30 degrees from z
        // toward x, through (20, 15, 2) and (20, 18, 2): 3 apart across the tilt, within 100
        // times a tolerance of 0.04. Two cylinders, two sections: each the ellipse of semi-axes 1
        // and 1 / cos 30, so the sheet is 1200 - 2 pi / cos 30, two holes.
        let (s30, c30) = (0.5, 3f64.sqrt() / 2.0);
        let axis = Vec3::new(s30, 0.0, c30);
        let drill = |y: f64| solidcraft_kernel::cylinder(Vec3::new(20.0, y, 2.0) - axis * 10.0, axis, 1.0, 20.0).unwrap();
        let part = cut(&cut(&block(40.0, 30.0, 4.0), &drill(15.0)), &drill(18.0));
        let loose = Options { tolerance: 0.04, ..opts(5.0) };
        let a = analyze(&part, &loose).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - 2.0 * PI / c30;
        assert!((flat[0].overlap_area - expected).abs() < 1e-3, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        let s = sheets(&part, std::slice::from_ref(flat[0])).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 2, "{s:?}");
    }

    /// The plate of `a_slanted_bore_through_a_plate_is_carried_as_the_ellipse_it_cuts_the_halfway_plane_in`
    /// (40 x 30 x 2, a bore of radius 3 through (20, 15, 1) tilted 30 degrees from z toward x),
    /// and the bore's axis.
    fn slanted_bore_plate() -> (Body, Vec3) {
        let (s30, c30) = (0.5, 3f64.sqrt() / 2.0);
        let axis = Vec3::new(s30, 0.0, c30);
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 1.0) - axis * 10.0, axis, 3.0, 20.0).unwrap();
        (cut(&block(40.0, 30.0, 2.0), &drill), axis)
    }

    /// The faces of `b` that are not flat.
    fn curved_faces(b: &Body) -> Vec<usize> {
        b.faces(0.01).unwrap().iter().enumerate().filter(|(_, f)| f.plane_normal.is_none()).map(|(i, _)| i).collect()
    }

    /// Whether two loops are the same segments, their numbers equal to `tol`.
    fn same_loop(x: &Loop2, y: &Loop2, tol: f64) -> bool {
        let p = |v: &Vec2, w: &Vec2| (v.x - w.x).abs() <= tol && (v.y - w.y).abs() <= tol;
        x.segs.len() == y.segs.len()
            && x.segs.iter().zip(&y.segs).all(|pair| match pair {
                (Seg2::Conic { a, apex, b, w }, Seg2::Conic { a: a2, apex: apex2, b: b2, w: w2 }) => {
                    p(a, a2) && p(apex, apex2) && p(b, b2) && (w - w2).abs() <= tol
                }
                (s, t) => s == t,
            })
    }

    /// The slanted bore's plate's flat pair and its sheets, checked against the one-face bore's:
    /// the same overlap (1200 - 9 pi / cos 30), nothing filled over, and the same exact ellipse
    /// hole.
    fn same_as_one_face_bore(part: &Body) {
        let (whole, _) = slanted_bore_plate();
        let read = |b: &Body| {
            let a = analyze(b, &opts(5.0)).unwrap();
            let flat: Vec<Pair> = a.pairs.iter().filter(|p| !p.is_round()).cloned().collect();
            assert_eq!(flat.len(), 1, "{:?}", a.pairs);
            let s = sheets(b, &flat).unwrap();
            (flat, s)
        };
        let ((one, s1), (split, s2)) = (read(&whole), read(part));
        let expected = 1200.0 - 9.0 * PI / (3f64.sqrt() / 2.0);
        assert!((split[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", split[0].overlap_area, split[0]);
        assert!((split[0].overlap_area - one[0].overlap_area).abs() < 1e-9, "{:?} against {:?}", split[0], one[0]);
        assert_eq!(split[0].filled_over, 0.0, "{:?}", split[0]);
        assert_eq!(split[0].confidence, Confidence::High, "{:?}", split[0]);
        assert!(split[0].notes.is_empty(), "{:?}", split[0].notes);
        assert_eq!((s1.len(), s2.len()), (1, 1), "{s2:?}");
        assert_eq!(s2[0].holes.len(), 1, "{s2:?}");
        assert!(s2[0].holes[0].segs.iter().all(|x| matches!(x, Seg2::Conic { .. })), "{s2:?}");
        assert!(same_loop(&s2[0].holes[0], &s1[0].holes[0], 1e-9), "{:?} against {:?}", s2[0].holes, s1[0].holes);
        let m = solidcraft_kernel::measure(&surface_body(&s2).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
    }

    #[test]
    fn a_slanted_bore_in_two_halves_along_its_axis_is_cut_as_one_ellipse() {
        // The slanted bore's cylinder split in two halves by the plane through its axis and y
        // (the kernel's split gives three pieces here, a half perhaps also cut at the face's own
        // seam):
        // each piece borders both faces. One bore, cut as the same ellipse as the one face.
        let (part, axis) = slanted_bore_plate();
        let round = curved_faces(&part);
        assert_eq!(round.len(), 1);
        let along = Plane { origin: Vec3::new(20.0, 15.0, 1.0), x: axis, y: Vec3::new(0.0, 1.0, 0.0) };
        let halves = solidcraft_kernel::split_faces(&part, &round, &solidcraft_kernel::SplitTool::Plane(along)).unwrap();
        assert!(curved_faces(&halves).len() >= 2, "{}", curved_faces(&halves).len());
        same_as_one_face_bore(&halves);
    }

    #[test]
    fn a_slanted_bore_in_two_pieces_stacked_across_its_axis_is_cut_as_one_ellipse() {
        // The slanted bore's cylinder split by the plane z = 0.5, across its axis: the lower
        // piece borders only the bottom face, the upper only the top. Together they border both:
        // one bore, cut as the same ellipse as the one face.
        let (part, _) = slanted_bore_plate();
        let round = curved_faces(&part);
        let across = Plane { origin: Vec3::new(0.0, 0.0, 0.5), ..Plane::XY };
        let stacked = solidcraft_kernel::split_faces(&part, &round, &solidcraft_kernel::SplitTool::Plane(across)).unwrap();
        assert_eq!(curved_faces(&stacked).len(), 2);
        same_as_one_face_bore(&stacked);
    }

    #[test]
    fn plates_with_round_and_slanted_holes_read_back_from_step_give_the_same_mid_surface() {
        // The round-hole plate of `a_hole_through_a_plate_is_carried_to_its_surface_round`
        // (1200 - 25 pi, a hole of radius 5) and the slanted-bore plate (1200 - 9 pi / cos 30, its
        // ellipse), each written to STEP and read back (which may keep a bore as several faces):
        // the same pair, sheet, holes and area as before export.
        let hole = Loop2::circle(Vec2::new(20.0, 15.0), 5.0);
        let round = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![hole] }], 0.0, 2.0).unwrap().pop().unwrap();
        let (slanted, _) = slanted_bore_plate();
        for (solid, expected) in [(round, 1200.0 - 25.0 * PI), (slanted, 1200.0 - 9.0 * PI / (3f64.sqrt() / 2.0))] {
            let step = solidcraft_kernel::step_export(&[&solid], "SolidCraft").unwrap();
            let read = solidcraft_kernel::step_import(&step).unwrap();
            let back = &read.bodies[0].body;
            assert!(!back.is_mesh());
            let mid = |b: &Body| {
                let a = analyze(b, &opts(5.0)).unwrap();
                let s = sheets(b, &confident(&a)).unwrap();
                let holes: Vec<f64> = s.iter().flat_map(|x| &x.holes).map(|h| Region2 { outer: h.ccw(), holes: Vec::new() }.area()).collect();
                let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
                (walls(&a), s.len(), holes, m.area)
            };
            let ((wa, na, ha, ma), (wb, nb, hb, mb)) = (mid(&solid), mid(back));
            assert_eq!(wa.len(), 1, "{wa:?}");
            assert_eq!(wa.len(), wb.len(), "{wa:?} against {wb:?}");
            for (x, y) in wa.iter().zip(&wb) {
                assert!((x.0 - y.0).abs() < 1e-6 && (x.1 - y.1).abs() < 1e-6 && x.2 == y.2, "{wa:?} against {wb:?}");
            }
            assert_eq!((na, ha.len()), (nb, hb.len()), "{ha:?} against {hb:?}");
            assert_eq!(ha.len(), 1, "{ha:?}");
            assert!(ha.iter().zip(&hb).all(|(x, y)| (x - y).abs() < 1e-6), "{ha:?} against {hb:?}");
            assert!((ma - expected).abs() < 0.05 && (mb - ma).abs() < 1e-6, "{mb} against {ma} and {expected}");
        }
    }

    #[test]
    fn a_tube_at_a_plates_edge_is_not_joined_past_the_plates_outline() {
        // The plate of `tube_on_plate` (60 x 60 x 4) with the tube of radii 8 and 10 standing at
        // (19, 0), its bore running on through: the ring a wall thickness outside the tube (radii
        // 10 to 12) runs past the plate's edge x = 30 (to x = 31). Joining would add the tube's
        // foot to the plate's sheet out there: not joined, and said why. The plate's sheet keeps
        // the bore's hole (3600 - 64 pi) and the tube's sheet stands on the plate's top (z 4..40,
        // 2 pi 9 36 = 648 pi): 3600 + 584 pi in all.
        let o = Vec2::new(19.0, 0.0);
        let ring = Region2 { outer: Loop2::circle(o, 10.0), holes: vec![Loop2::circle(o, 8.0)] };
        let tube = extrude(&Plane::XY, &[ring], 2.0, 40.0).unwrap().pop().unwrap();
        let bore = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(o, 8.0), holes: vec![] }], -1.0, 41.0).unwrap().pop().unwrap();
        let part = cut(&union(&cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, 4.0]), &tube), &bore);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert!(a.joints.iter().any(|j| matches!(j.kind, JointKind::Circle { .. })), "{:?}", a.joints);
        let chosen: Vec<Pair> = a.pairs.iter().filter(|p| p.is_round() || (p.thickness - 4.0).abs() < 1e-9).cloned().collect();
        let s = sheets(&part, &chosen).unwrap();
        let expected = 3600.0 + 584.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected}");
        let notes = report_chosen(&a, &chosen, &s);
        assert!(notes.iter().any(|n| n.contains("a joint with the round wall") && n.contains("does not reach all the way round")), "{notes:?}");
    }

    /// A plate 120 x 60 x 4 (x -30..90, z 0..4) stepped underneath: from x = 30 on its bottom is
    /// at z = 1. Its top is one face, in two flat pairs: 4 thick (halfway plane z = 2) over x
    /// -30..30 and 3 thick (z = 2.5) over 30..90. A tube of radii 8 and 10 stands on the top at
    /// `o` up to z = 40, its bore of radius 8 running on through the plate.
    fn tube_on_stepped_plate(o: Vec2) -> Body {
        let slab = cuboid([-30.0, -30.0, 0.0], [90.0, 30.0, 4.0]);
        let step = cuboid([30.0, -31.0, 0.0], [91.0, 31.0, 1.0]);
        let ring = Region2 { outer: Loop2::circle(o, 10.0), holes: vec![Loop2::circle(o, 8.0)] };
        let tube = extrude(&Plane::XY, &[ring], 2.0, 40.0).unwrap().pop().unwrap();
        let bore = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(o, 8.0), holes: vec![] }], -1.0, 41.0).unwrap().pop().unwrap();
        cut(&union(&cut(&slab, &step), &tube), &bore)
    }

    #[test]
    fn a_tube_on_a_stepped_plate_is_carried_to_the_halfway_plane_of_the_step_it_stands_on() {
        // The tube's foot edge lies between the plate's top and the tube's outside: an end for
        // each of the two flat pairs holding the top. Only the step under the tube runs round it,
        // so the tube's sheet is carried to that step's halfway plane, whichever pair comes first:
        // standing over the 4 thick step, from z = 40 down to 2 (2 pi 9 38 = 684 pi); over the 3
        // thick one, down to 2.5 (2 pi 9 37.5 = 675 pi). Carried to the other step's plane it
        // would be 675 pi and 684 pi. Every joint is made and none is reported otherwise.
        for (o, down_to) in [(Vec2::new(0.0, 0.0), 2.0), (Vec2::new(60.0, 0.0), 2.5)] {
            let part = tube_on_stepped_plate(o);
            let a = analyze(&part, &opts(5.0)).unwrap();
            let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
            assert_eq!(flat.len(), 2, "{:?}", a.pairs);
            assert_eq!(flat[0].faces.iter().filter(|f| flat[1].faces.contains(f)).count(), 1, "{flat:?}");
            assert_eq!(a.pairs.iter().filter(|p| p.is_round()).count(), 1, "{:?}", a.pairs);
            // A circle joint read for each flat pair: the analysis cannot tell which is under it.
            assert_eq!(a.joints.iter().filter(|j| matches!(j.kind, JointKind::Circle { .. })).count(), 2, "{:?}", a.joints);
            let expected = 2.0 * PI * 9.0 * (40.0 - down_to);
            for pairs in [a.pairs.clone(), a.pairs.iter().rev().cloned().collect()] {
                let s = sheets(&part, &pairs).unwrap();
                let tube_sheet = s.iter().find(|x| x.body.is_some()).unwrap_or_else(|| panic!("{s:?}"));
                let m = solidcraft_kernel::measure(tube_sheet.body.as_ref().unwrap()).unwrap();
                assert!((m.area - expected).abs() < expected * 1e-4, "at {o:?}: {} against {expected}", m.area);
                let notes = report_chosen(&a, &pairs, &s);
                assert!(!notes.iter().any(|n| n.contains("a joint")), "at {o:?}: {notes:?}");
            }
        }
    }

    #[test]
    fn a_round_end_that_misses_the_flat_walls_plane_is_not_carried_and_the_joint_is_not_made() {
        // The tube on the plate (`tube_on_plate`): its sheet's foot at z = 4 is 2 from the
        // plate's halfway plane z = 2. Carried 2, its rim lies on the plane: kept (684 pi), the
        // joint made. Told to travel 1.5, the extension works but its rim lies at z = 2.5, off
        // the plane: the sheet keeps its own end (2 pi 9 36 = 648 pi) and the joint is named not
        // made, with why. An end two joined flat walls both claim is carried to neither.
        let part = tube_on_plate();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let ri = a.pairs.iter().position(Pair::is_round).unwrap();
        let fi = a.pairs.iter().position(|p| !p.is_round()).unwrap();
        let (_, ends) = round_joints(&part, &Query::new(part.try_record().unwrap()), &a.pairs);
        assert!(!ends.is_empty() && ends.iter().all(|x| x.round == ri && x.flat == fi && (x.distance - 2.0).abs() < 1e-9), "{ends:?}");
        let p = &a.pairs[ri];
        let sheet = || offset_surface(&part, &[p.round.as_ref().unwrap().sheet_face], -(p.thickness * 0.5), 1e-3).unwrap();
        let tol = (part.size() * 1e-6).max(1e-6);
        let area = |b: &Body| solidcraft_kernel::measure(b).unwrap().area;
        let (made, notes, missed) = carry_ends(sheet(), &ends, &a.pairs, ri, &[(fi, ri)], tol);
        assert!(notes.is_empty() && missed.is_empty(), "{notes:?} {missed:?}");
        assert!((area(&made) - 684.0 * PI).abs() < 684.0 * PI * 1e-4, "{}", area(&made));
        assert!(rim_on(&made, &a.pairs[fi].mid, tol));
        // Not joined on the flat side: not carried at all.
        let (made, notes, missed) = carry_ends(sheet(), &ends, &a.pairs, ri, &[], tol);
        assert!(notes.is_empty() && missed.is_empty(), "{notes:?} {missed:?}");
        assert!((area(&made) - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", area(&made));
        assert!(!rim_on(&made, &a.pairs[fi].mid, tol));
        // Short of the plane.
        let short: Vec<RoundEnd> = ends.iter().map(|x| RoundEnd { distance: 1.5, ..*x }).collect();
        let (made, notes, missed) = carry_ends(sheet(), &short, &a.pairs, ri, &[(fi, ri)], tol);
        assert!((area(&made) - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", area(&made));
        assert!(notes.iter().any(|n| n.contains("does not lie on the flat wall's halfway plane")), "{notes:?}");
        assert_eq!(missed.len(), 1, "{missed:?}");
        assert!(missed[0].0 == fi && missed[0].1.contains("does not lie on this sheet's halfway plane"), "{missed:?}");
        // Claimed by a second joined flat pair at the same place: carried to neither.
        let mut both = ends.clone();
        both.extend(ends.iter().map(|x| RoundEnd { flat: fi + 100, ..*x }));
        let (made, _, missed) = carry_ends(sheet(), &both, &a.pairs, ri, &[(fi, ri), (fi + 100, ri)], tol);
        assert!((area(&made) - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", area(&made));
        let mut flats: Vec<usize> = missed.iter().map(|(f, _)| *f).collect();
        flats.sort_unstable();
        assert_eq!(flats, vec![fi, fi + 100], "{missed:?}");
        assert!(missed.iter().all(|(_, why)| why.contains("not decided")), "{missed:?}");
    }

    #[test]
    fn a_round_end_not_carried_leaves_the_flat_sheet_its_own_outline() {
        // The tube on the plate (`tube_on_plate`), its end told to travel 1.5 instead of 2: the
        // extended rim lies at z = 2.5, off the plate's halfway plane z = 2, and the kernel's rim
        // check refuses it. Both sheets keep their own edges: the tube's stands on the plate's
        // top (2 pi 9 36 = 648 pi), and the plate's is exactly the sheet built without the joint
        // (the plate chosen alone): the bore's hole of radius 8, not the joint's circle of
        // radius 9. The joint is named not made, with why.
        let part = tube_on_plate();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let short: Carry = |made, ends, pairs, round, joined_to, tol| {
            let short: Vec<RoundEnd> = ends.iter().map(|x| RoundEnd { distance: 1.5, ..*x }).collect();
            carry_ends(made, &short, pairs, round, joined_to, tol)
        };
        let s = sheets_carried(&part, &a.pairs, &Build::default(), short).unwrap();
        let plate = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        let tube_sheet = s.iter().find_map(|x| x.body.as_ref()).unwrap_or_else(|| panic!("{s:?}"));
        let flat_only: Vec<Pair> = a.pairs.iter().filter(|p| !p.is_round()).cloned().collect();
        let alone = sheets(&part, &flat_only).unwrap();
        assert_eq!(alone.len(), 1, "{alone:?}");
        assert_eq!(plate.outline, alone[0].outline);
        assert_eq!(plate.holes, alone[0].holes);
        assert_eq!(plate.corners, alone[0].corners);
        assert_eq!(plate.holes.len(), 1, "{plate:?}");
        assert!(round_about(&plate.holes[0], Vec2::new(0.0, 0.0), 8.0, 8.0, 1e-6), "{plate:?}");
        let (with, without) = (sheet_area(std::slice::from_ref(plate)), sheet_area(&alone));
        assert_eq!(with, without);
        assert!((with - (3600.0 - 64.0 * PI)).abs() < 1e-3, "{with}");
        let m = solidcraft_kernel::measure(tube_sheet).unwrap();
        assert!((m.area - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", m.area);
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(
            notes.iter().any(|n| n.contains("a joint with the round wall") && n.contains("does not lie on this sheet's halfway plane")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_round_sheet_joined_at_one_end_only_keeps_the_joined_walls_step_explained() {
        // The ring round the tube (`a_ring_round_a_tube_...`): the ring's step is explained by
        // the joints with the tube's two round walls, both made. A round sheet with two ends,
        // joined to this ring at one and not carried to another flat wall at the other, keeps
        // that other end's note ("a joint with a flat wall was not made", which does not say
        // which flat wall). The ring's own sheet names every joint with a round wall not made,
        // and names none here: its step stays explained. Only when the ring's sheet says this
        // joint was not made is the step said again, once per note the joint accounts for.
        // (A round wall between two flat walls reads as one to review today, its faces' openings
        // not matched across the wall, so the two-ended sheet is given its note here rather
        // than built.)
        let part = union(&tube(8.0, 10.0, 0.0, 40.0), &tube(9.0, 30.0, 18.0, 22.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let s = sheets(&part, &confident(&a)).unwrap();
        let ring = a.pairs.iter().find(|p| !p.is_round()).unwrap_or_else(|| panic!("{:?}", a.pairs));
        let by = ring.explained.first().map(|(by, _)| *by).unwrap_or_else(|| panic!("{ring:?}"));
        let accounted = ring.explained.iter().filter(|(b, _)| *b == by).count();
        assert!(accounted >= 1, "{ring:?}");
        let again = |sheets: &[Sheet]| {
            let not_made = format!("(the joint with the round wall of faces {by:?} that accounts for it is not made)");
            report_chosen(&a, &confident(&a), sheets).iter().filter(|n| n.ends_with(&not_made)).count()
        };
        assert_eq!(again(&s), 0);
        // The round sheet's other end not carried: the ring's joint is still made.
        let mut other_end = s.clone();
        let round = other_end.iter_mut().find(|x| x.faces == by).unwrap_or_else(|| panic!("{s:?}"));
        round.notes.push(
            "a joint with a flat wall was not made: the end carried 2.000 mm along the axis does not lie on the flat wall's halfway plane, so it keeps its own end"
                .to_string(),
        );
        assert_eq!(again(&other_end), 0);
        // The ring's sheet says the joint with this round wall was not made: said again.
        let plate = other_end.iter_mut().find(|x| x.faces == ring.faces).unwrap_or_else(|| panic!("{s:?}"));
        plate.notes.push(format!(
            "a joint with the round wall of faces {by:?} was not made: the round sheet's end, carried 2.000 mm along its axis, does not lie on this sheet's halfway plane (it keeps its own end)"
        ));
        assert_eq!(again(&other_end), accounted);
    }

    #[test]
    fn two_round_walls_meeting_are_reported_not_joined() {
        // A tube of radii 8 and 10 along z (z 0..40) and a branch of radii 3 and 5 along x out to
        // x = 30 at z = 20: the branch's outside starts at x = 8.5 inside the tube's wall (its
        // end disc lies within radii 8.5 to 9.9) and ends on the tube's outside; its bore runs on
        // through the wall into the tube's bore. Two round walls meeting: not joined yet, and
        // said so in the analysis.
        let branch_axis = Vec3::new(1.0, 0.0, 0.0);
        let outer = solidcraft_kernel::cylinder(Vec3::new(8.5, 0.0, 20.0), branch_axis, 5.0, 21.5).unwrap();
        let inner = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 20.0), branch_axis, 3.0, 31.0).unwrap();
        let part = cut(&union(&tube(8.0, 10.0, 0.0, 40.0), &outer), &inner);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<usize> = a.pairs.iter().enumerate().filter(|(_, p)| p.is_round()).map(|(i, _)| i).collect();
        assert!(round.len() >= 2, "{:?}", a.pairs);
        let meeting = a
            .joints
            .iter()
            .filter(|j| round.contains(&j.pairs[0]) && round.contains(&j.pairs[1]) && j.pairs[0] < j.pairs[1])
            .filter(|j| matches!(&j.kind, JointKind::Open(why) if why.contains("two round walls meet")))
            .count();
        assert!(meeting >= 1, "{:?} {:?}", a.joints, a.pairs);
    }

    #[test]
    fn a_rib_along_a_tube_is_reported_not_joined() {
        // A rib 2 thick (x -1..1) standing along a tube of radii 8 and 10 (y 9..30, z 0..40):
        // its halfway plane x = 0 runs along the tube's axis, the joint would be a straight line
        // on the tube's sheet. Not joined yet: said, in the analysis and the build.
        let rib = extrude(
            &Plane::XY,
            &[Region2 {
                outer: Loop2::polygon(&[Vec2::new(-1.0, 9.0), Vec2::new(1.0, 9.0), Vec2::new(1.0, 30.0), Vec2::new(-1.0, 30.0)]),
                holes: vec![],
            }],
            0.0,
            40.0,
        )
        .unwrap()
        .pop()
        .unwrap();
        let part = union(&tube(8.0, 10.0, 0.0, 40.0), &rib);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let along = a.joints.iter().filter(|j| matches!(&j.kind, JointKind::Open(why) if why.contains("along the round wall's axis"))).count();
        let not_built = a.joints.iter().filter(|j| matches!(&j.kind, JointKind::Open(why) if why.contains("not built"))).count();
        assert!(along + not_built >= 1, "{:?}", a.joints);
        let s = sheets(&part, &a.pairs).unwrap();
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(notes.iter().any(|n| n.contains("a joint with the round wall")), "{notes:?}");
    }

    #[test]
    fn a_flat_leg_meeting_a_bend_at_an_angle_is_reported_not_taken_as_tangent() {
        // A quarter bend of radii 8 and 10 about the z axis (0 to 90 degrees), 20 tall, with a
        // flat leg leaving its 0-degree end at 45 degrees down: its sides run from (8, 0) and
        // (10, 0) along (1, -1) / sqrt 2. The bend runs along y there, so leg and bend meet at
        // 45 degrees on both edges: no tangent line, and no joint is made. Said, not silent.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let section = Loop2 {
            segs: vec![
                Seg2::Arc { center: p(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: p(0.0, 10.0), b: p(0.0, 8.0) },
                Seg2::Arc { center: p(0.0, 0.0), radius: 8.0, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
                Seg2::Line { a: p(8.0, 0.0), b: p(8.0 + 20.0 * c, -20.0 * c) },
                Seg2::Line { a: p(8.0 + 20.0 * c, -20.0 * c), b: p(10.0 + 20.0 * c, -20.0 * c) },
                Seg2::Line { a: p(10.0 + 20.0 * c, -20.0 * c), b: p(10.0, 0.0) },
            ],
        };
        let part = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert!(a.pairs.iter().any(|p| p.is_round()) && a.pairs.iter().any(|p| !p.is_round()), "{:?}", a.pairs);
        let s = sheets(&part, &a.pairs).unwrap();
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("meet at an angle")), "{notes:?}");
    }

    /// The joints between flat walls the analysis lists for `part` ([`flat_joints`]), checked
    /// against a build of every pair it analysed, which is what they describe. Each joint made has
    /// two pairs at least, in increasing order; its ends lie on the halfway planes of all its
    /// pairs and on edges of its pairs' built sheets, each at a corner of a built sheet (where the
    /// build moved their edges to, or where another sheet ends on the line), and its middle on an
    /// edge of one of its pairs' sheets. The joints listed not made are exactly the build's
    /// notes of joints not made, each on the first pair's sheet naming the second's faces; a note
    /// about two pairs that are both on a joint made is that joint's warning. A build that fails
    /// lists every joint not made, each two pairs once with the lower index first, exactly one of
    /// them where the build fails, with its own error.
    fn flat_joints_as_built(part: &Body, a: &Analysis) -> Vec<FlatJoint> {
        let listed = flat_joints(part, a).unwrap();
        let built = match sheets(part, &a.pairs) {
            Ok(s) => s,
            Err(e) => {
                assert!(!listed.is_empty() && listed.iter().all(|j| matches!(j.kind, FlatJointKind::Open(_))), "{listed:?}");
                let e = e.to_string();
                // Exactly one entry is where the build fails, with its error; each two pairs
                // once, the lower index first.
                let fails = listed
                    .iter()
                    .filter(|j| matches!(&j.kind, FlatJointKind::Open(why) if why.contains("the build fails here: ")))
                    .collect::<Vec<_>>();
                assert!(
                    fails.len() == 1 && matches!(&fails[0].kind, FlatJointKind::Open(why) if why.contains(&format!("the build fails here: {e}"))),
                    "{e}: {listed:?}"
                );
                for (n, j) in listed.iter().enumerate() {
                    assert!(j.pairs.len() == 2 && j.pairs[0] < j.pairs[1], "{j:?}");
                    assert!(!listed[..n].iter().any(|k| k.pairs == j.pairs), "{listed:?}");
                }
                return listed;
            }
        };
        // Whether `p` lies on the plane of pair `i`'s halfway plane, and on an edge of `corners`.
        let on_plane = |i: usize, p: [f64; 3]| {
            let (o, n) = (a.pairs[i].mid.point, a.pairs[i].mid.outward);
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            ((p[0] - o[0]) * n[0] + (p[1] - o[1]) * n[1] + (p[2] - o[2]) * n[2]).abs() / length < 1e-9
        };
        let on_edge = |corners: &[[f64; 3]], p: [f64; 3]| {
            (0..corners.len()).any(|k| {
                let (s, e) = (corners[k], corners[(k + 1) % corners.len()]);
                let d = [e[0] - s[0], e[1] - s[1], e[2] - s[2]];
                let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                let t = ((p[0] - s[0]) * d[0] + (p[1] - s[1]) * d[1] + (p[2] - s[2]) * d[2]) / dd;
                (0.0..=1.0).contains(&t) && near([s[0] + d[0] * t, s[1] + d[1] * t, s[2] + d[2] * t], p, 1e-9)
            })
        };
        let standing = |i: usize| built.iter().filter(move |s| s.faces == a.pairs[i].faces && !s.collapsed);
        let says_not_made = |owner: usize, other: usize| {
            let note = format!("a joint with the sheet of faces {:?} was not made", a.pairs[other].faces);
            standing(owner).any(|s| s.notes.iter().any(|n| n.starts_with(&note)))
        };
        for j in &listed {
            match &j.kind {
                FlatJointKind::Made { ends, warning, .. } => {
                    assert!(j.pairs.len() >= 2 && j.pairs.windows(2).all(|w| w[0] < w[1]), "{j:?}");
                    assert!(!near(ends[0], ends[1], 1e-6), "{j:?}");
                    for end in ends {
                        // Where an edge the build moved there starts or ends: on an edge of its
                        // pairs' sheets, at a corner of a sheet (its own, or one ending on the
                        // line where the walls on it change).
                        assert!(j.pairs.iter().any(|i| standing(*i).any(|s| on_edge(&s.corners, *end))), "{end:?} of {j:?}");
                        assert!(built.iter().any(|s| !s.collapsed && s.corners.iter().any(|c| near(*c, *end, 1e-9))), "{end:?} of {j:?}");
                        // On the line every wall on it meets in.
                        assert!(j.pairs.iter().all(|i| on_plane(*i, *end)), "{end:?} of {j:?}");
                    }
                    // Its middle on an edge some joint moved there (no stretch without one).
                    let middle = [(ends[0][0] + ends[1][0]) / 2.0, (ends[0][1] + ends[1][1]) / 2.0, (ends[0][2] + ends[1][2]) / 2.0];
                    assert!(j.pairs.iter().any(|i| standing(*i).any(|s| on_edge(&s.corners, middle))), "{middle:?} of {j:?}");
                    let named = j.pairs.iter().any(|o| j.pairs.iter().any(|w| o != w && says_not_made(*o, *w)));
                    assert_eq!(warning.is_some(), named, "{j:?}");
                }
                // Two standing sheets the build joined on both sides that share no stretch of
                // the line: listed though the build says nothing, the lower index first, and on
                // no joint made.
                FlatJointKind::Open(why) if why == NO_STRETCH => {
                    let [lo, hi] = j.pairs[..] else { panic!("{j:?}") };
                    assert!(lo < hi && standing(lo).next().is_some() && standing(hi).next().is_some(), "{j:?}");
                    assert!(!says_not_made(lo, hi) && !says_not_made(hi, lo), "{j:?}");
                }
                // Two walls at a slight kink: both sheets say so, the lower index first.
                FlatJointKind::Open(why) if why.starts_with(SLIGHT_KINK) => {
                    let [lo, hi] = j.pairs[..] else { panic!("{j:?}") };
                    let says_kink = |owner: usize, other: usize| {
                        let note = format!("it meets the sheet of faces {:?} at ", a.pairs[other].faces);
                        standing(owner).any(|s| s.notes.iter().any(|n| n.starts_with(&note)))
                    };
                    assert!(lo < hi && says_kink(lo, hi) && says_kink(hi, lo), "{j:?}");
                }
                FlatJointKind::Open(_) => {
                    let [owner, other] = j.pairs[..] else { panic!("{j:?}") };
                    assert!(says_not_made(owner, other), "{j:?}");
                }
                // Only a reading the kernel refused is listed unread: none here.
                FlatJointKind::Unread(_) => panic!("{j:?}"),
            }
        }
        for s in &built {
            for n in s.notes.iter().filter(|n| n.starts_with("a joint with the sheet of faces")) {
                let owner = a.pairs.iter().position(|p| p.faces == s.faces).unwrap();
                let other = a.pairs.iter().position(|p| n.starts_with(&format!("a joint with the sheet of faces {:?} ", p.faces))).unwrap();
                let listed_so = listed.iter().any(|j| match &j.kind {
                    FlatJointKind::Open(_) => j.pairs == [owner, other],
                    FlatJointKind::Unread(_) => false,
                    FlatJointKind::Made { warning, .. } => j.pairs.contains(&owner) && j.pairs.contains(&other) && warning.is_some(),
                });
                assert!(listed_so, "{n}: {listed:?}");
            }
        }
        listed
    }

    /// The joint made between `from` and `to` (either way round) among `listed`: how the walls
    /// meet and the pairs on it.
    fn made_between(listed: &[FlatJoint], from: [f64; 3], to: [f64; 3]) -> (WallsMeet, Vec<usize>) {
        listed
            .iter()
            .find_map(|j| match &j.kind {
                FlatJointKind::Made { meet, ends, .. }
                    if (near(ends[0], from, 1e-9) && near(ends[1], to, 1e-9)) || (near(ends[0], to, 1e-9) && near(ends[1], from, 1e-9)) =>
                {
                    Some((*meet, j.pairs.clone()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no joint from {from:?} to {to:?}: {listed:?}"))
    }

    /// The pairs of `a` that `keep` keeps, in increasing order.
    fn pairs_where(a: &Analysis, keep: impl Fn(&Pair) -> bool) -> Vec<usize> {
        a.pairs.iter().enumerate().filter(|(_, p)| keep(p)).map(|(i, _)| i).collect()
    }

    fn sorted(mut v: Vec<usize>) -> Vec<usize> {
        v.sort_unstable();
        v
    }

    fn made_count(listed: &[FlatJoint]) -> usize {
        listed.iter().filter(|j| matches!(j.kind, FlatJointKind::Made { .. })).count()
    }

    /// A floor 100 x 100 x 4 (z 0 to 4, centred on the origin) and `ribs` standing through it.
    fn floor_with(ribs: &[([f64; 3], [f64; 3])]) -> Body {
        ribs.iter().fold(cuboid([-50.0, -50.0, 0.0], [50.0, 50.0, 4.0]), |part, (lo, hi)| union(&part, &cuboid(*lo, *hi)))
    }

    /// An open tray 60 x 40 x 20, walls and floor 2 thick.
    fn tray() -> Body {
        solidcraft_kernel::boolean(&cuboid([0.0, 0.0, 0.0], [60.0, 40.0, 20.0]), &cuboid([2.0, 2.0, 2.0], [58.0, 38.0, 30.0]), BoolOp::Cut)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn crossing_ribs_on_a_floor_are_listed_as_two_tees_on_its_halfway_plane_and_a_cross() {
        // Two ribs 3 thick and 20 tall (to z = 24) through the whole floor, one along x and one
        // along y. They cut the floor's top in four, so the floor is four pairs, and each rib is
        // two pairs, either side of the crossing. Built, every sheet reaches the halfway planes
        // z = 2, y = 0 and x = 0. Listed as the build joins them: the rib along x stands on the
        // floor in a T on y = 0, z = 2 from x = -50 to 50 (the four floor pairs and its two on
        // it), the rib along y the same on x = 0, and the ribs cross in an X on x = y = 0 from
        // z = 2 to z = 24. Nothing is left not joined.
        let part = floor_with(&[([-50.0, -1.5, 0.0], [50.0, 1.5, 24.0]), ([-1.5, -50.0, 0.0], [1.5, 50.0, 24.0])]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 8, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!((listed.len(), made_count(&listed)), (3, 3), "{listed:?}");
        let floor = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9);
        let along_x = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.mid.outward[1].abs() > 0.5);
        let along_y = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.mid.outward[0].abs() > 0.5);
        assert_eq!((floor.len(), along_x.len(), along_y.len()), (4, 2, 2), "{:?}", a.pairs);
        let tee_x = made_between(&listed, [-50.0, 0.0, 2.0], [50.0, 0.0, 2.0]);
        assert_eq!(tee_x, (WallsMeet::Tee, sorted([floor.clone(), along_x.clone()].concat())));
        let tee_y = made_between(&listed, [0.0, -50.0, 2.0], [0.0, 50.0, 2.0]);
        assert_eq!(tee_y, (WallsMeet::Tee, sorted([floor, along_y.clone()].concat())));
        let cross = made_between(&listed, [0.0, 0.0, 2.0], [0.0, 0.0, 24.0]);
        assert_eq!(cross, (WallsMeet::Cross, sorted([along_x, along_y].concat())));
        assert!(report(&a, &sheets(&part, &a.pairs).unwrap()).is_empty());
    }

    #[test]
    fn a_trays_floor_past_the_thickness_limit_is_not_a_rim() {
        let part = cut(&cuboid([0.0; 3], [102.0, 82.0, 22.5]), &cuboid([2.0, 2.0, 2.5], [100.0, 80.0, 23.5]));
        let limit = suggested_max_thickness(&part, 0.0).unwrap().unwrap();
        assert!((limit - 2.25).abs() < 1e-6);
        let a = analyze(&part, &opts(limit)).unwrap();
        let chosen = confident(&a);
        let built = sheets(&part, &chosen).unwrap();
        let c = completeness(&a, &chosen);
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (8, 1, 2), "{c:?}");
        assert_eq!(a.leftovers.iter().filter(|l| matches!(l.reason, Reason::OutOfRange { gap } if (gap - 2.5).abs() < 1e-6)).count(), 2);
        let notes = report_chosen(&a, &chosen, &built);
        assert!(notes.iter().any(|n| n.contains("max_thickness to at least 2.500 mm")), "{notes:?}");
        // Floor 100 x 80, wall perimeter 360 and height 20 plus half the floor thickness.
        let full = analyze(&part, &opts(3.0)).unwrap();
        let all = sheets(&part, &confident(&full)).unwrap();
        assert!((sheet_area(&all) - 15650.0).abs() < 1e-6);
        assert!(report(&full, &all).is_empty());

        // A very thin annular end rim (0.199 / 0.200 mm tube, 0.2 mm long) must stay a covered
        // rim even when a coarse 2D polyline interior scan lands in the bore.
        let tube = cut(
            &solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 0.200, 0.2).unwrap(),
            &solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, -0.1), Vec3::Z, 0.199, 0.4).unwrap(),
        );
        let ta = analyze(&tube, &opts(0.01)).unwrap();
        let tchosen = confident(&ta);
        let tbuilt = sheets(&tube, &tchosen).unwrap();
        let tc = completeness(&ta, &tchosen);
        assert_eq!((tc.paired.len(), tc.rims.len(), tc.reported.len()), (2, 2, 0), "{tc:?}");
        assert!(report_chosen(&ta, &tchosen, &tbuilt).is_empty());
    }

    #[test]
    fn an_open_trays_walls_meet_each_other_and_its_floor_in_corners() {
        // Halfway planes: the floor's z = 1, the walls' x = 1, x = 59, y = 1 and y = 39. Every two
        // walls meet in an L: the floor and each wall along its foot on z = 1, and each two walls
        // at a corner from the floor's halfway plane up to the top, (1, 1, 1) to (1, 1, 20) and so
        // on. Eight corners, all made.
        let part = tray();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 5, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!((listed.len(), made_count(&listed)), (8, 8), "{listed:?}");
        let floor = pairs_where(&a, |p| p.mid.outward[2].abs() > 0.5);
        // The wall whose halfway plane is square to axis `k` at `at`.
        let wall = |k: usize, at: f64| pairs_where(&a, |p| p.mid.outward[k].abs() > 0.5 && (p.mid.point[k] - at).abs() < 1e-9);
        let (west, east, south, north) = (wall(0, 1.0), wall(0, 59.0), wall(1, 1.0), wall(1, 39.0));
        let corners = [
            ([1.0, 1.0, 1.0], [1.0, 1.0, 20.0], [west.clone(), south.clone()]),
            ([59.0, 1.0, 1.0], [59.0, 1.0, 20.0], [east.clone(), south.clone()]),
            ([59.0, 39.0, 1.0], [59.0, 39.0, 20.0], [east.clone(), north.clone()]),
            ([1.0, 39.0, 1.0], [1.0, 39.0, 20.0], [west.clone(), north.clone()]),
            ([1.0, 1.0, 1.0], [1.0, 39.0, 1.0], [floor.clone(), west]),
            ([59.0, 1.0, 1.0], [59.0, 39.0, 1.0], [floor.clone(), east]),
            ([1.0, 1.0, 1.0], [59.0, 1.0, 1.0], [floor.clone(), south]),
            ([1.0, 39.0, 1.0], [59.0, 39.0, 1.0], [floor, north]),
        ];
        for (from, to, walls) in corners {
            assert_eq!(made_between(&listed, from, to), (WallsMeet::Corner, sorted(walls.concat())), "{from:?} to {to:?}");
        }
    }

    #[test]
    fn a_divided_tray_has_no_joints_across_the_divider() {
        // The floor and both long walls each have one outside face and two inside faces.
        let mut part = cuboid([-1.0, -1.0, -2.5], [101.0, 81.0, 0.0]);
        for (lo, hi) in [
            ([-1.0, -1.0, 0.0], [101.0, 1.0, 20.0]),
            ([-1.0, 79.0, 0.0], [101.0, 81.0, 20.0]),
            ([-1.0, -1.0, 0.0], [1.0, 81.0, 20.0]),
            ([99.0, -1.0, 0.0], [101.0, 81.0, 20.0]),
            ([49.0, 0.0, 0.0], [51.0, 80.0, 20.0]),
        ] {
            part = union(&part, &cuboid(lo, hi));
        }
        let a = analyze(&part, &opts(3.0)).unwrap();
        let chosen = confident(&a);
        let built = sheets(&part, &chosen).unwrap();
        let m = solidcraft_kernel::measure(&surface_body(&built).unwrap()).unwrap();
        // Floor 100 x 80, perimeter 360 and divider 80 from z = -1.25 to 20.
        assert!((m.area - 17350.0).abs() < 1e-6, "{m:?}");
        assert_eq!(m.shells, 1);
        let notes = report_chosen(&a, &chosen, &built);
        assert!(notes.is_empty(), "{notes:?}");
        // Eight corners and three tees where the divider meets the floor and long walls.
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!((listed.len(), made_count(&listed)), (11, 11), "{listed:?}");
    }

    #[test]
    fn a_split_wall_with_an_internal_fillet_still_reports_its_open_floor_joint() {
        // A rib splits the west wall but not the floor, and a 4 mm fillet runs along the inside
        // corner between the floor and the west wall's north half. The real gap between the
        // north half and the floor past the fillet must stay listed, while the false joint
        // between the north half and the south wall across the rib stays gone. With the fillet
        // bridged the same gap is closed, and that joint stays gone too.
        let mut part = cuboid([-1.0, -1.0, -2.5], [101.0, 81.0, 0.0]);
        for (lo, hi) in [
            ([-1.0, -1.0, 0.0], [101.0, 1.0, 20.0]),
            ([-1.0, 79.0, 0.0], [101.0, 81.0, 20.0]),
            ([-1.0, -1.0, 0.0], [1.0, 81.0, 20.0]),
            ([99.0, -1.0, 0.0], [101.0, 81.0, 20.0]),
            ([0.0, 38.5, 0.0], [60.0, 41.5, 20.0]),
        ] {
            part = union(&part, &cuboid(lo, hi));
        }
        let part = solidcraft_kernel::fillet(&part, &[Vec3::new(1.0, 60.0, 0.0)], 4.0).unwrap();
        let a = analyze_with(&part, &opts(3.5), false).unwrap();
        let chosen = confident(&a);
        let built = sheets(&part, &chosen).unwrap();
        let listed = flat_joints_as_built(&part, &a);

        let floor = pairs_where(&a, |p| p.mid.outward[2].abs() > 0.5);
        let south = pairs_where(&a, |p| p.mid.outward[1].abs() > 0.5 && p.mid.point[1].abs() < 1.0);
        let west = pairs_where(&a, |p| p.mid.outward[0].abs() > 0.5 && p.mid.point[0].abs() < 1.0);
        assert_eq!((floor.len(), south.len(), west.len()), (1, 1, 2), "{:?}", a.pairs);
        // The north half of the west wall is shorter in z because of the 4 mm floor fillet.
        let west_north = west.iter().copied().min_by(|&i, &j| a.pairs[i].overlap_area.total_cmp(&a.pairs[j].overlap_area)).unwrap();
        let floor_id = floor[0];
        let south_id = south[0];

        let open: Vec<&FlatJoint> = listed.iter().filter(|j| matches!(j.kind, FlatJointKind::Open(_))).collect();
        // The fillet also rounds the lower west corner of the rib's sheet and of the north wall's.
        // Neither the edge on the floor (z = 0) nor the one at the west wall (x = 1) beside that
        // round is moved, so these sheets stop 1.25 above the floor's sheet (z = -1.25) and 1 short
        // of the west wall's (x = 0), and each gap is listed. The rib's is named by both halves of
        // the west wall.
        let rib = pairs_where(&a, |p| p.mid.outward[1].abs() > 0.5 && (p.mid.point[1] - 40.0).abs() < 1.0)[0];
        let north = pairs_where(&a, |p| p.mid.outward[1].abs() > 0.5 && (p.mid.point[1] - 80.0).abs() < 1.0)[0];
        let west_south = west.iter().copied().find(|i| *i != west_north).unwrap();
        let mut gaps: Vec<(Vec<usize>, bool)> =
            open.iter().map(|j| (sorted(j.pairs.clone()), matches!(&j.kind, FlatJointKind::Open(why) if why.contains(CURVED_BESIDE)))).collect();
        gaps.sort();
        // Whether each is one of an edge beside the round.
        let mut want: Vec<(Vec<usize>, bool)> = [
            (west_north, floor_id, false),
            (rib, floor_id, true),
            (rib, west_north, true),
            (rib, west_south, false),
            (north, floor_id, true),
            (north, west_north, true),
        ]
        .map(|(x, y, beside)| (sorted(vec![x, y]), beside))
        .to_vec();
        want.sort();
        assert_eq!(gaps, want, "{open:?}");
        assert!(
            !listed.iter().any(|j| j.pairs.contains(&west_north) && j.pairs.contains(&south_id)),
            "false joint between north half of west wall and south wall across rib: {listed:?}"
        );
        // The build says each of them once.
        assert_eq!(not_made(&built).len(), gaps.len(), "{:?}", not_made(&built));

        let a = analyze(&part, &opts(3.5)).unwrap();
        let listed = flat_joints_as_built(&part, &a);
        let west_north = pairs_where(&a, |p| p.mid.outward[0].abs() > 0.5 && p.mid.point[0].abs() < 1.0 && p.points.iter().any(|at| at[1] > 41.5));
        let floors = pairs_where(&a, |p| p.mid.outward[2].abs() > 0.5);
        let souths = pairs_where(&a, |p| p.mid.outward[1].abs() > 0.5 && p.mid.point[1].abs() < 1.0);
        let ([north], [floor], [south]) = (west_north.as_slice(), floors.as_slice(), souths.as_slice()) else { panic!("{:?}", a.pairs) };
        let between = |i: &usize, j: &usize| listed.iter().filter(|l| l.pairs.contains(i) && l.pairs.contains(j)).collect::<Vec<_>>();
        assert!(matches!(between(north, floor).as_slice(), [FlatJoint { kind: FlatJointKind::Made { .. }, .. }]), "{listed:?}");
        assert!(between(north, south).is_empty(), "{listed:?}");
        // The floor's 100 x 80 and the west, south and east walls' 260 from z = -1.25 to 20 are whole.
        // The fillet ends on the north wall and on the rib and rounds a corner of each. The edges
        // beside that round stay, so all the gaps above but the bridged one are said. The north
        // wall's far edge is straight between two straight ones and moves 1 to the east wall's
        // sheet: 99 x 20 and 59 x 20 are left, less 4 x 4 - 4 pi each.
        let built = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(not_made(&built).len(), gaps.len() - 1, "{:?}", not_made(&built));
        let m = solidcraft_kernel::measure(&surface_body(&built).unwrap()).unwrap();
        let whole = 8_000.0 + 260.0 * 21.25;
        let rounded = (99.0 + 59.0) * 20.0 - 2.0 * (16.0 - 4.0 * std::f64::consts::PI);
        assert!((m.area - whole - rounded).abs() < 1e-6, "{m:?}");
    }

    #[test]
    fn a_rib_stopping_short_of_the_opposite_wall_is_a_tee_to_the_floor_and_to_its_wall() {
        // The tray with a rib 3 thick on y = 20 from its x = 0 wall to x = 40, short of the far
        // wall (x = 58 inside), as tall as the walls. The rib cuts the x = 0 wall's inside in two,
        // so that wall is two pairs. The rib stands on the floor in a T on y = 20, z = 1 from the
        // wall's halfway plane x = 1 to its free end x = 40, and on the wall in a T on x = 1,
        // y = 20 from z = 1 to 20; its end at x = 40 meets nothing. The eight corners stay.
        // Each half of the west wall meets just the end wall on its side of the rib.
        let part = union(&tray(), &cuboid([2.0, 18.5, 0.0], [40.0, 21.5, 20.0]));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 7, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!((listed.len(), made_count(&listed)), (10, 10), "{listed:?}");
        let floor = pairs_where(&a, |p| p.mid.outward[2].abs() > 0.5);
        let rib = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9);
        let west = pairs_where(&a, |p| p.mid.outward[0].abs() > 0.5 && (p.mid.point[0] - 1.0).abs() < 1e-9);
        assert_eq!((floor.len(), rib.len(), west.len()), (1, 1, 2), "{:?}", a.pairs);
        assert_eq!(made_between(&listed, [1.0, 20.0, 1.0], [40.0, 20.0, 1.0]), (WallsMeet::Tee, sorted([floor.clone(), rib.clone()].concat())));
        assert_eq!(made_between(&listed, [1.0, 20.0, 1.0], [1.0, 20.0, 20.0]), (WallsMeet::Tee, sorted([west.clone(), rib].concat())));
        // The floor's corner with the split wall: both halves on it.
        assert_eq!(made_between(&listed, [1.0, 1.0, 1.0], [1.0, 39.0, 1.0]), (WallsMeet::Corner, sorted([floor, west.clone()].concat())));
        for y in [1.0, 39.0] {
            let (meet, corner) = made_between(&listed, [1.0, y, 1.0], [1.0, y, 20.0]);
            assert_eq!(meet, WallsMeet::Corner);
            assert_eq!(corner.iter().filter(|i| west.contains(i)).count(), 1, "{corner:?}");
        }
        assert!(not_made(&sheets(&part, &a.pairs).unwrap()).is_empty());
    }

    #[test]
    fn a_rib_standing_inside_a_floor_is_a_tee_whose_warning_the_build_still_gives() {
        // A rib 3 thick and 20 tall from x = -20 to 20 standing on the middle of the floor: its foot
        // is an opening in the floor's top only, so the floor's sheet is filled over it and has
        // no edge there. The rib's sheet is carried down to the floor's halfway plane and ends
        // inside the floor's sheet: a T on y = 0, z = 2 from x = -20 to 20. The build still says
        // the floor's side of it was not made (its sheet has no edge there): the T says so.
        let part = floor_with(&[([-20.0, -1.5, 0.0], [20.0, 1.5, 24.0])]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(made_between(&listed, [-20.0, 0.0, 2.0], [20.0, 0.0, 2.0]), (WallsMeet::Tee, vec![0, 1]));
        let FlatJointKind::Made { warning: Some(warning), .. } = &listed[0].kind else { panic!("{listed:?}") };
        // The build's own note on the floor's sheet, word for word, after the floor's faces.
        let floor = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9)[0];
        let (mine, theirs) = (a.pairs[floor].faces, a.pairs[1 - floor].faces);
        let note =
            format!("a joint with the sheet of faces {theirs:?} was not made: no edge of this sheet lies along it, so the two sheets may not meet");
        assert_eq!(warning, &format!("on the sheet of faces {mine:?}: {note}"));
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(built.iter().any(|s| s.faces == mine && s.notes.contains(&note)), "{built:?}");
    }

    #[test]
    fn the_builds_note_is_every_joint_lines_warning_that_holds_both_pairs() {
        // Pairs 0 (faces [0, 1]) and 1 (faces [2, 3]) are on two joint lines, a T and an X (a
        // floor under a short rib and a long one, all on one line); the build notes pair 0's
        // sheet not joined to pair 1's. Both lines carry the note; a line without pair 1 does
        // not. Pair 4 is on no joint made with pair 2: listed on its own.
        let made = |pairs: Vec<usize>, meet: WallsMeet| FlatJoint {
            pairs,
            kind: FlatJointKind::Made { meet, ends: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], warning: None },
        };
        let mut out = vec![made(vec![0, 1, 2], WallsMeet::Tee), made(vec![0, 1, 2, 3], WallsMeet::Cross), made(vec![0, 2], WallsMeet::Corner)];
        let lone = warn_unjoined(&mut out, &[(0, 1, NO_EDGE), (4, 2, NO_EDGE)], |i| Some([2 * i, 2 * i + 1]));
        assert_eq!(lone, vec![(4, 2, NO_EDGE)]);
        let note = "on the sheet of faces [0, 1]: a joint with the sheet of faces [2, 3] was not made: no edge of this sheet lies along it, so the two sheets may not meet";
        let warnings: Vec<Option<&str>> = out
            .iter()
            .map(|j| match &j.kind {
                FlatJointKind::Made { warning, .. } => warning.as_deref(),
                FlatJointKind::Open(_) | FlatJointKind::Unread(_) => None,
            })
            .collect();
        assert_eq!(warnings, vec![Some(note), Some(note), None]);
        // Two notes on one line are joined by "; ".
        let mut one = vec![made(vec![0, 1], WallsMeet::Tee)];
        assert!(warn_unjoined(&mut one, &[(0, 1, NO_EDGE), (1, 0, NO_EDGE)], |i| Some([2 * i, 2 * i + 1])).is_empty());
        let FlatJointKind::Made { warning: Some(both), .. } = &one[0].kind else { panic!("{one:?}") };
        assert_eq!(
            both,
            &format!(
                "{note}; on the sheet of faces [2, 3]: a joint with the sheet of faces [0, 1] was not made: no edge of this sheet lies along it, so the two sheets may not meet"
            )
        );
    }

    #[test]
    fn a_rib_on_a_floor_with_rounded_corners_is_the_tee_it_is_on_a_square_one() {
        // The rib of `a_rib_standing_inside_a_floor_is_a_tee_whose_warning_the_build_still_gives`
        // on a floor whose four outer corners are rounded (radius 5), far from the rib: the same T,
        // with the same warning on the floor's side.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let arc = |cx: f64, cy: f64, start: f64| Seg2::Arc { center: p(cx, cy), radius: 5.0, start, sweep: FRAC_PI_2 };
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let outline = Loop2 {
            segs: vec![
                line(p(-45.0, -50.0), p(45.0, -50.0)),
                arc(45.0, -45.0, -FRAC_PI_2),
                line(p(50.0, -45.0), p(50.0, 45.0)),
                arc(45.0, 45.0, 0.0),
                line(p(45.0, 50.0), p(-45.0, 50.0)),
                arc(-45.0, 45.0, FRAC_PI_2),
                line(p(-50.0, 45.0), p(-50.0, -45.0)),
                arc(-45.0, -45.0, PI),
            ],
        };
        let floor = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
        let part = union(&floor, &cuboid([-20.0, -1.5, 0.0], [20.0, 1.5, 24.0]));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let floor = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9)[0];
        assert_eq!(made_between(&listed, [-20.0, 0.0, 2.0], [20.0, 0.0, 2.0]), (WallsMeet::Tee, vec![0, 1]));
        let FlatJointKind::Made { warning: Some(warning), .. } = &listed[0].kind else { panic!("{listed:?}") };
        assert!(warning.contains(&format!("on the sheet of faces {:?}", a.pairs[floor].faces)) && warning.contains(NO_EDGE), "{warning}");
    }

    /// #24360: a cancel during the freeform pass is the kernel's stop, passed on as the kernel's
    /// error, never a note on the faces, a point not held or a refusal of the wall. Two
    /// concentric spheres are a freeform wall alone, so the analysis' kernel work is that pass
    /// (the walls read, the rims tested) and the build's the sheet's offset and its proof. Stopped
    /// at once, or part way at each of a few counts of the kernel's checks: whatever a run gives
    /// is the full answer or the stop.
    #[test]
    fn a_cancel_during_the_freeform_pass_is_the_kernels_stop() {
        let hollow = cut(&solidcraft_kernel::sphere(Vec3::ZERO, 20.0).unwrap(), &solidcraft_kernel::sphere(Vec3::ZERO, 18.0).unwrap());
        let o = opts(5.0);
        let a = analyze(&hollow, &o).unwrap();
        assert!(a.pairs.len() == 1 && a.pairs[0].free.is_some(), "{a:?}");
        let built = sheets(&hollow, &a.pairs).unwrap();
        let is_stop = |e: &DocError| matches!(e, DocError::Kernel(KernelError::Stopped(_)));
        let stop = solidcraft_kernel::Stop::new();
        stop.stop();
        let e = stop.within(|| analyze(&hollow, &o)).unwrap_err();
        assert!(is_stop(&e), "{e:?}");
        let e = stop.within(|| sheets(&hollow, &a.pairs)).unwrap_err();
        assert!(is_stop(&e), "{e:?}");
        let mut spent = 0;
        for polls in [1, 10, 100, 1000] {
            match solidcraft_kernel::within_polls(polls, || analyze(&hollow, &o)) {
                (Err(e), true) => assert!(is_stop(&e), "{polls}: {e:?}"),
                (r, stopped) => assert!(!stopped && r.as_ref() == Ok(&a), "{polls}: {r:?}"),
            }
            match solidcraft_kernel::within_polls(polls, || sheets(&hollow, &a.pairs)) {
                (Err(e), true) => {
                    assert!(is_stop(&e), "{polls}: {e:?}");
                    spent += 1;
                }
                (r, stopped) => assert!(!stopped && r.as_ref().is_ok_and(|s| s.len() == built.len()), "{polls}: {r:?}"),
            }
        }
        assert!(spent > 0, "no build was stopped part way");
    }

    #[test]
    fn a_stopped_survey_is_an_error_and_a_refused_reading_lists_the_joints_unread() {
        // Stopped work (cancelled, out of fuel, a call inside another) is the kernel's failure,
        // which the survey passes on; a refusal of the input is invalid input.
        let refused = || MidRefused::refusal("surface::mid_joint::joint_lines refused: too many sheets or meetings");
        for e in [MidRefused::stop("cancelled"), MidRefused::stop("mid_joint::joint_lines ran out of fuel"), MidRefused::stop("reentered")] {
            assert!(stopped(&ops_error("x", e)));
        }
        assert!(!stopped(&ops_error("x", refused())));
        // The crossing ribs on a floor: read with the joint lines refused, every two flat walls
        // that meet are listed unread (the build makes its joints whether or not they are read),
        // never not made; stopped, the survey is an error.
        let part = floor_with(&[([-50.0, -1.5, 0.0], [50.0, 1.5, 24.0]), ([-1.5, -50.0, 0.0], [1.5, 50.0, 24.0])]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let listed = lines_unread(&part, &a.pairs, refused()).unwrap();
        assert!(!listed.is_empty(), "{listed:?}");
        assert!(listed.iter().all(|j| matches!(&j.kind, FlatJointKind::Unread(why) if why.contains("too many sheets or meetings"))), "{listed:?}");
        assert!(matches!(lines_unread(&part, &a.pairs, MidRefused::stop("cancelled")), Err(DocError::Kernel(_))));
    }

    #[test]
    fn two_standing_sheets_tried_on_a_line_they_share_no_stretch_of_are_listed_not_joined() {
        // Joints tried between pairs (2, 0), (0, 1), (1, 3) and (0, 2) again. Pairs 0 and 1 are on
        // a joint made; 0 and 2 are on none, both standing: listed once, 0 first; 1 and 3 are on
        // none, but pair 3's sheet does not stand (absorbed): not listed.
        let line = Line { point: [0.0, 0.0, 0.0], direction: [1.0, 0.0, 0.0] };
        let listed = vec![FlatJoint {
            pairs: vec![0, 1],
            kind: FlatJointKind::Made { meet: WallsMeet::Corner, ends: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], warning: None },
        }];
        let tried = [(line, 2, 0), (line, 0, 1), (line, 1, 3), (line, 0, 2)];
        assert_eq!(unlisted(&tried, &listed, |i| i != 3), vec![(0, 2)]);
        // A joint not made already listed for two pairs covers them.
        let open = FlatJoint { pairs: vec![2, 0], kind: FlatJointKind::Open("no edge".into()) };
        assert!(unlisted(&tried, &[listed[0].clone(), open], |i| i != 3).is_empty());
    }

    #[test]
    fn a_wall_leaning_at_a_slant_is_listed_as_the_build_joins_it_and_built_past_the_floors_edge() {
        // A wall 3 thick across its faces, leaning 15 degrees from upright, standing through the
        // floor (its foot 3 / cos 15 wide on the floor's bottom, centred on x = 0, its top at
        // z = 24). Its halfway plane, x = z tan 15, meets the floor's z = 2 at 75 degrees, on
        // x = 2 tan 15 = 0.5358983848622454. The wall splits the floor's top, so the floor is two
        // pairs.
        let (sin, cos) = (15.0_f64.to_radians().det_sin(), 15.0_f64.to_radians().det_cos());
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let lean = |z: f64| z * sin / cos;
        // The front plane's sketch y runs down: -z.
        let section = Loop2::polygon(&[p(-1.5 / cos, 0.0), p(1.5 / cos, 0.0), p(1.5 / cos + lean(24.0), -24.0), p(-1.5 / cos + lean(24.0), -24.0)]);
        let leaning = |to: f64| {
            let wall = extrude(&Plane::XZ, &[Region2 { outer: section.clone(), holes: vec![] }], -50.0, to).unwrap().pop().unwrap();
            union(&floor_with(&[]), &wall)
        };
        // From y = -50 to 50, as wide as the floor: the build joins it, a T from y = -50 to 50
        // with the floor's two pairs and the wall's on it, listed made whatever the angle.
        let part = leaning(50.0);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let x = 0.535_898_384_862_245_4;
        assert_eq!(made_between(&listed, [x, -50.0, 2.0], [x, 50.0, 2.0]), (WallsMeet::Tee, vec![0, 1, 2]));
        // The same T from y = -50 to 50 when the wall runs on to y = 100. Past the floor
        // the foot meets the underside on the wall's halfway plane, x = z tan 15 = 0.
        let part = leaning(100.0);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(made_between(&listed, [x, -50.0, 2.0], [x, 50.0, 2.0]), (WallsMeet::Tee, vec![0, 1, 2]));
        let built = sheets(&part, &a.pairs).unwrap();
        let wall = built.iter().find(|s| s.normal[0].abs() > 0.5).unwrap();
        for y in [50.0, 100.0] {
            assert!(wall.corners.iter().any(|c| near(*c, [0.0, y, 0.0], 1e-9)), "{wall:?}");
        }
    }

    #[test]
    fn a_rib_above_and_one_below_on_one_line_cross_only_where_both_are() {
        // The floor with a rib 3 thick under it along y = 0 its whole length (z -20 to 0) and a
        // short one on top on the same line (x -20 to 20, z 4 to 24). The rib under it splits the
        // floor's bottom, so the floor is two pairs. Both ribs' halfway planes are y = 0: one
        // wall, running on past the floor's halfway plane z = 2 on both sides only where the short
        // rib stands. So an X from (-20, 0, 2) to (20, 0, 2), all four pairs on it, and on either
        // side a T of the rib under it on the floor, its two pairs and the floor's two.
        // A block from `lo` to `hi` (the extrude runs from z = lo to z = hi).
        let block = |lo: [f64; 2], hi: [f64; 2], z0: f64, z1: f64| {
            let p = |x: f64, y: f64| Vec2::new(x, y);
            let outer = Loop2::polygon(&[p(lo[0], lo[1]), p(hi[0], lo[1]), p(hi[0], hi[1]), p(lo[0], hi[1])]);
            extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], z0, z1).unwrap().pop().unwrap()
        };
        let part = union(&union(&floor_with(&[]), &block([-20.0, -1.5], [20.0, 1.5], 4.0, 24.0)), &block([-50.0, -1.5], [50.0, 1.5], -20.0, 0.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 4, "{:?}", a.pairs);
        let floor = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9);
        let under = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.points[0][2] < 0.0);
        let above = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.points[0][2] > 4.0);
        assert_eq!((floor.len(), under.len(), above.len()), (2, 1, 1), "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(made_count(&listed), 3, "{listed:?}");
        let tee = sorted([floor.clone(), under.clone()].concat());
        assert_eq!(made_between(&listed, [-50.0, 0.0, 2.0], [-20.0, 0.0, 2.0]), (WallsMeet::Tee, tee.clone()));
        assert_eq!(made_between(&listed, [-20.0, 0.0, 2.0], [20.0, 0.0, 2.0]), (WallsMeet::Cross, sorted([floor, under, above].concat())));
        assert_eq!(made_between(&listed, [20.0, 0.0, 2.0], [50.0, 0.0, 2.0]), (WallsMeet::Tee, tee));
    }

    #[test]
    fn a_rib_on_a_plate_a_tube_stands_on_is_listed_as_the_build_with_the_round_sheet_joins_it() {
        // The tube on the plate, and a rib 3 thick on y = 20 through the plate its whole width
        // (x -30 to 30, up to z = 24), clear of the tube (radius 10). The rib splits the plate's
        // top, so the plate is two pairs; the tube stands on one of them. The survey makes no
        // round sheet; the build makes the tube's and joins it on the circle of radius 9, which
        // changes only the plate's hole. Listed as the build joins the flat walls: a T on y = 20,
        // z = 2 from x = -30 to 30, the plate's two pairs and the rib's on it; nothing else.
        let part = union(&tube_on_plate(), &cuboid([-30.0, 18.5, 0.0], [30.0, 21.5, 24.0]));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let plate = pairs_where(&a, |p| !p.is_round() && (p.thickness - 4.0).abs() < 1e-9);
        let rib = pairs_where(&a, |p| !p.is_round() && (p.thickness - 3.0).abs() < 1e-9);
        assert_eq!((plate.len(), rib.len(), a.pairs.iter().filter(|p| p.is_round()).count()), (2, 1, 1), "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(made_between(&listed, [-30.0, 20.0, 2.0], [30.0, 20.0, 2.0]), (WallsMeet::Tee, sorted([plate, rib].concat())));
    }

    #[test]
    fn walls_at_a_slant_the_build_joins_are_listed_as_made() {
        // A plate 2 thick bent up at 120 degrees: a floor z 0 to 2 from x = 0 to 40, and a leg
        // leaning out from its x = 0 end at 60 degrees from the floor, up to z = 30, 2 thick
        // across its faces (its outer face through the origin, sin 60 x + cos 60 z = 0, its inner
        // face = 2), y -50 to 50. Halfway planes z = 1 and sin 60 x + cos 60 z = 1: they meet on
        // z = 1, x = (1 - cos 60) / sin 60 = 1 / sqrt 3, 60 degrees apart. The build moves both
        // sheets' edges onto that line: an L from y = -50 to 50, listed made like a square one.
        let (sin, cos) = (3.0_f64.sqrt() / 2.0, 0.5);
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        // The front plane's sketch y runs down: -z.
        let section = Loop2::polygon(&[
            p(0.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 2.0),
            p((2.0 - 2.0 * cos) / sin, 2.0),
            p((2.0 - 30.0 * cos) / sin, 30.0),
            p(-30.0 * cos / sin, 30.0),
        ]);
        let part = extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        assert!(!planes_angle(&a.pairs[0].mid, &a.pairs[1].mid).unwrap().square);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let x = 1.0 / 3.0_f64.sqrt();
        assert_eq!(made_between(&listed, [x, -50.0, 1.0], [x, 50.0, 1.0]), (WallsMeet::Corner, vec![0, 1]));
    }

    /// A plate 40 tall standing on XY, its profile a wedge: the face y = 0 and a face from (0, 2)
    /// to (`len`, 2 + `len` tan `deg`), drafted `deg` against it.
    fn wedge(len: f64, deg: f64) -> Body {
        let rise = len * deg.to_radians().det_tan();
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(len, 0.0), Vec2::new(len, 2.0 + rise), Vec2::new(0.0, 2.0)];
        extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap()
    }

    #[test]
    fn a_wedge_pairs_on_its_bisector_with_its_thinnest_and_thickest_sections() {
        // Drafted d = 3 degrees, 60 long, 40 tall. The faces meet on the line x = -D, D = 2 / tan d.
        // Along the bisector from that line, s, the wall is 2 s tan(d / 2) thick. The face y = 0
        // reaches s from D c to (60 + D) c, c = cos(d / 2), and the drafted face from D c / cos d
        // to (60 + D) c / cos d: they share D c / cos d to (60 + D) c.
        let (len, deg) = (60.0, 3.0_f64);
        let body = wedge(len, deg);
        let a = analyze(&body, &opts(10.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        let p = &a.pairs[0];
        let d = deg.to_radians();
        let (big_d, c, h) = (2.0 / d.det_tan(), (d / 2.0).det_cos(), (d / 2.0).det_tan());
        let (s0, s1) = (big_d * c / d.det_cos(), (len + big_d) * c);
        assert!((p.draft - deg).abs() < 1e-9, "{p:?}");
        assert!((p.thinnest - 2.0 * s0 * h).abs() < 1e-6, "{p:?}");
        assert!((p.thickest - 2.0 * s1 * h).abs() < 1e-6, "{p:?}");
        assert!((p.thickness - (s0 + s1) * h).abs() < 1e-6, "{p:?}");
        assert!((p.overlap_area - 40.0 * (s1 - s0)).abs() < 1e-3, "{p:?}");
        assert_eq!(p.confidence, Confidence::High, "{p:?}");
        assert!((p.aspect - p.overlap_area.sqrt() / p.thickest).abs() < 1e-9);
        // The two ends (x = 0 and 60) and the top and bottom (z = 0 and 40, the wedge's own
        // profile) lie within the wedge: rims, all four.
        assert_eq!(rims(&a), 4, "{a:?}");
        assert_eq!(a.leftovers.len(), 4, "{a:?}");
        let c = completeness(&a, &confident(&a));
        assert!(c.accounts_for_every_face(), "{c:?}");
        // The sheet lies on the bisector, its normal half the draft off the y axis, and carries
        // the mean thickness and says the range.
        // The sheet runs from end to end: its sides there on the lines the bisector meets the end
        // faces x = 0 and 60 in, half the draft off square to it, 60 / cos(d / 2) apart, more
        // than the faces share (their ends seen on the bisector lie inside the ends).
        let s = sheets(&body, &a.pairs).unwrap();
        assert_eq!(s.len(), 1, "{s:?}");
        let whole = 40.0 * len / (d / 2.0).det_cos();
        assert!((area(&s[0].corners) - whole).abs() < whole * 1e-9, "{s:?}");
        // Its ends on the lines the bisector meets the end faces in: two corners on x = 0, two on
        // x = 60.
        let on_end = |x: f64| s[0].corners.iter().filter(|c| (c[0] - x).abs() < 1e-9).count();
        assert_eq!((on_end(0.0), on_end(len)), (2, 2), "{s:?}");
        let n = s[0].normal;
        assert!((n[2]).abs() < 1e-12 && (n[0].abs() - (d / 2.0).det_sin()).abs() < 1e-9, "{n:?}");
        assert!((s[0].thickness - p.thickness).abs() < 1e-12);
        assert!(s[0].notes.iter().any(|x| x.starts_with("a drafted wall")), "{s:?}");
        let said = report(&a, &s);
        assert_eq!(said.iter().filter(|n| n.contains("is a drafted wall (3.00 degrees between its faces)")).count(), 1, "{said:?}");
        // Its corners are as far behind one face as behind the other.
        let behind_bottom = |q: [f64; 3]| q[1];
        let behind_top = |q: [f64; 3]| (2.0 + q[0] * d.det_tan() - q[1]) * d.det_cos();
        for q in &s[0].corners {
            assert!((behind_bottom(*q) - behind_top(*q)).abs() < 1e-9, "{q:?}");
        }
        assert!(surface_body(&s).is_ok());
    }

    #[test]
    fn a_drafted_wall_is_held_to_the_thickness_limits_by_its_thickest_and_thinnest() {
        // 60 long at 3 degrees: 2.0 thin to about 5.15 thick. A limit of 4 leaves it out.
        let body = wedge(60.0, 3.0);
        let a = analyze(&body, &opts(4.0)).unwrap();
        assert!(a.pairs.is_empty(), "{a:?}");
        assert!(a.leftovers.iter().any(|l| matches!(l.reason, Reason::OutOfRange { gap } if gap > 5.0)), "{a:?}");
        let thin = Options { min_thickness: 2.5, ..opts(10.0) };
        let a = analyze(&body, &thin).unwrap();
        assert!(a.pairs.is_empty(), "{a:?}");
        assert!(a.leftovers.iter().any(|l| matches!(l.reason, Reason::TooThin { gap } if gap < 2.5)), "{a:?}");
        // The suggested limit takes the whole wall: its thickest, half as much again.
        let a = analyze(&body, &opts(10.0)).unwrap();
        let k = thickness_clusters(&a);
        assert_eq!(k.len(), 1, "{k:?}");
        assert!((k[0].thickness - a.pairs[0].thinnest).abs() < 1e-12 && (k[0].up_to - a.pairs[0].thickest).abs() < 1e-12, "{k:?}");
        assert!(k[0].suggested_limit >= a.pairs[0].thickest, "{k:?}");
    }

    #[test]
    fn a_wall_drafted_past_the_largest_draft_is_left_unpaired_and_says_so() {
        // 15 degrees, 20 long: 2 to 7.4 thick, within the limit, but steeper than 10 degrees.
        let body = wedge(20.0, 15.0);
        let a = analyze(&body, &opts(10.0)).unwrap();
        assert!(a.pairs.is_empty(), "{a:?}");
        let steep: Vec<(f64, f64)> = a
            .leftovers
            .iter()
            .filter_map(|l| match l.reason {
                Reason::Steep { draft, gap } => Some((draft, gap)),
                _ => None,
            })
            .collect();
        assert_eq!(steep.len(), 2, "{a:?}");
        for (draft, gap) in steep {
            assert!((draft - 15.0).abs() < 1e-9 && gap > 1.9 && gap < 2.1, "{draft} {gap}");
        }
        let c = completeness(&a, &confident(&a));
        assert!(c.reported.iter().any(|(_, why)| why.contains("past the largest draft")), "{c:?}");
        // Just under 10 degrees it pairs.
        let a = analyze(&wedge(20.0, 9.5), &opts(10.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
    }

    #[test]
    fn a_drafted_leg_joins_its_base_on_the_line_the_two_halfway_planes_meet_in() {
        // An L bracket 20 deep: a base 2 thick (y = 0 to 2, x = 0 to 40) and a leg along x = 0
        // whose inner face runs from (3, 2) up to (2, 30), drafted atan(1 / 28) against x = 0.
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 2.0), Vec2::new(3.0, 2.0), Vec2::new(2.0, 30.0), Vec2::new(0.0, 30.0)];
        let body = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&body, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        let leg = a.pairs.iter().find(|p| p.draft > 0.0).unwrap();
        let base = a.pairs.iter().find(|p| p.draft == 0.0).unwrap();
        let d = (1.0_f64 / 28.0).det_atan();
        assert!((leg.draft - d.to_degrees()).abs() < 1e-9, "{leg:?}");
        // On the bisector the wall is twice the distance to x = 0 over cos(d / 2): 3 at the base's
        // top corner (3, 2), 2 at the leg's inner tip (2, 30), whose ends bound the sheet.
        assert!((leg.thickest - 3.0 / (d / 2.0).det_cos()).abs() < 1e-6, "{leg:?}");
        assert!((leg.thinnest - 2.0 / (d / 2.0).det_cos()).abs() < 1e-6, "{leg:?}");
        assert!((base.thickness - 2.0).abs() < 1e-9);
        // The base's halfway plane y = 1 meets the leg's bisector, -x = (28 (x - 3) + (y - 2)) /
        // sqrt 785, at x = 85 / (28 + sqrt 785). Both sheets reach that line.
        let x = 85.0 / (28.0 + 785.0_f64.sqrt());
        let s = sheets(&body, &a.pairs).unwrap();
        assert_eq!(s.len(), 2, "{s:?}");
        for sheet in &s {
            assert!(sheet.corners.iter().any(|c| (c[0] - x).abs() < 1e-6 && (c[1] - 1.0).abs() < 1e-6), "{x}: {sheet:?}");
            assert!(!sheet.notes.iter().any(|n| n.contains("was not made")), "{sheet:?}");
        }
        // The tip and the two ends are rims; every face is accounted for.
        let c = completeness(&a, &a.pairs);
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (4, 4, 0), "{c:?}");
    }

    #[test]
    fn a_frame_with_one_drafted_wall_joins_all_four_sheets_at_its_corners() {
        // A frame 60 x 40, 3 thick, 20 deep, its top wall's inner face drafted from (57, 37) to
        // (3, 37 - 54 tan 2 degrees): 3 thick at the right, about 4.9 at the left.
        let t = 2.0_f64.to_radians().det_tan();
        let outer = [Vec2::new(0.0, 0.0), Vec2::new(60.0, 0.0), Vec2::new(60.0, 40.0), Vec2::new(0.0, 40.0)];
        let inner = [Vec2::new(3.0, 3.0), Vec2::new(3.0, 37.0 - 54.0 * t), Vec2::new(57.0, 37.0), Vec2::new(57.0, 3.0)];
        let region = Region2 { outer: Loop2::polygon(&outer).ccw(), holes: vec![Loop2::polygon(&inner).ccw().reversed()] };
        let body = extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&body, &opts(6.0)).unwrap();
        assert_eq!(a.pairs.len(), 4, "{a:?}");
        assert_eq!(a.pairs.iter().filter(|p| p.draft > 0.0).count(), 1, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        let s = sheets(&body, &a.pairs).unwrap();
        assert_eq!(s.len(), 4, "{s:?}");
        assert!(s.iter().all(|x| !x.notes.iter().any(|n| n.contains("was not made"))), "{s:?}");
        // The top wall's bisector meets the side walls' halfway planes x = 1.5 and x = 58.5: the
        // top sheet reaches both, and each side sheet reaches it there.
        let top = s.iter().find(|x| x.notes.iter().any(|n| n.starts_with("a drafted wall"))).unwrap();
        for side_x in [1.5, 58.5] {
            let corner = top.corners.iter().find(|c| (c[0] - side_x).abs() < 1e-6).copied();
            let Some(corner) = corner else { panic!("{side_x}: {top:?}") };
            let side = s.iter().find(|x| x.corners.iter().all(|c| (c[0] - side_x).abs() < 1e-6)).unwrap();
            assert!(side.corners.iter().any(|c| (c[1] - corner[1]).abs() < 1e-6), "{corner:?}: {side:?}");
        }
        assert!(surface_body(&s).is_ok());
    }

    #[test]
    fn a_drafted_wall_pairs_when_both_faces_reach_far_past_what_they_share() {
        // Two blocks 40 deep offset like a Z, joined by a wall only 10 long: the bottom face y = 0
        // runs from x = 0 to 400 under the right block, and the face drafted 3 degrees over it,
        // y = 2 + x tan 3, runs from x = 10 back to -390 over the left block. They share x = 0 to
        // 10, where the wall is 2 to 2.5 thick. Neither face's middle lies there: at the bottom's
        // (x = 200) the drafted plane is about 12.5 away, past three times the 3 mm limit; the
        // drafted face's (x = -190) lies below the bottom's plane, with no material between. The
        // first look must read the faces' whole extents, not one point of either.
        let t = 3.0_f64.to_radians().det_tan();
        let y = |x: f64| 2.0 + x * t;
        let pts = [
            Vec2::new(0.0, 0.0),
            Vec2::new(400.0, 0.0),
            Vec2::new(400.0, 30.0),
            Vec2::new(10.0, 30.0),
            Vec2::new(10.0, y(10.0)),
            Vec2::new(-390.0, y(-390.0)),
            Vec2::new(-390.0, -30.0),
            Vec2::new(0.0, -30.0),
        ];
        let body = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let a = analyze(&body, &opts(3.0)).unwrap();
        let drafted: Vec<&Pair> = a.pairs.iter().filter(|p| p.draft > 0.0).collect();
        assert_eq!(drafted.len(), 1, "{a:?}");
        let p = drafted[0];
        assert!((p.draft - 3.0).abs() < 1e-9, "{p:?}");
        assert!(p.thinnest > 1.9 && p.thickest < 2.6 && p.thinnest < p.thickest, "{p:?}");
        // The sheet covers what the faces share: about 10 by 40.
        assert!((p.overlap_area - 400.0).abs() < 5.0, "{p:?}");
    }

    #[test]
    fn a_hole_through_a_drafted_wall_is_carried_into_its_sheet() {
        // The 3 degree wedge plate, drilled straight through along y: radius 4 at x = 30, z = 20.
        // Its two faces now have round edges, so the pair skips the first look and is decided by
        // the exact test. The bore is square to the face y = 0, not to the bisector: seen along the
        // bisector's normal its two mouths stand about 3.57 sin 1.5 degrees = 0.09 apart, and the
        // bore's own seam between them is not material in the wall. The sheet's hole is the bore's
        // section by the bisector, an ellipse of semi-axes 4 and 4 / cos 1.5 degrees.
        // Test change: the hole was expected to be the mouths' common part, pi 4^2 cos 1.5 degrees
        // - 2 4 d (49.50, d = 0.09), on polygons within 0.1. That is what both faces show open, not
        // where the bore meets the sheet: pi 4^2 / cos 1.5 degrees (50.283).
        let plate = wedge(60.0, 3.0);
        let whole = analyze(&plate, &opts(10.0)).unwrap().pairs[0].overlap_area;
        let bore =
            extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(30.0, -20.0), 4.0), holes: vec![] }], -10.0, 30.0).unwrap().pop().unwrap();
        let drilled = solidcraft_kernel::boolean(&plate, &bore, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&drilled, &opts(10.0)).unwrap();
        let drafted: Vec<&Pair> = a.pairs.iter().filter(|p| p.draft > 0.0).collect();
        assert_eq!(drafted.len(), 1, "{a:?}");
        let p = drafted[0];
        assert_eq!(p.confidence, Confidence::High, "{p:?}");
        let half = 1.5_f64.to_radians();
        let hole = PI * 16.0 / half.det_cos();
        assert!((whole - p.overlap_area - hole).abs() < 1e-6, "{whole} - {} against {hole}", p.overlap_area);
        assert!(p.filled_over < 1e-6, "{p:?}");
        let s = sheets(&drilled, std::slice::from_ref(p)).unwrap();
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].holes.len(), 1, "{s:?}");
        assert!(surface_body(&s).is_ok());
    }

    /// A wall 100 x 80 (y -50 to 50, z 0 to 80), 6 thick at its foot, its side at x = 3 drafted in
    /// by `lean[0]` degrees and the one at x = -3 by `lean[1]`.
    fn leaning_wall(lean: [f64; 2]) -> Body {
        let [a, b] = lean.map(|d| 80.0 * d.to_radians().det_tan());
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        let section = Loop2::polygon(&[p(-3.0, 0.0), p(3.0, 0.0), p(3.0 - a, 80.0), p(b - 3.0, 80.0)]);
        extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap()
    }

    /// `outline` (in y and z) through every x of the walls here.
    fn across(outer: Loop2) -> Body {
        extrude(&Plane::YZ, &[Region2 { outer, holes: vec![] }], -20.0, 20.0).unwrap().pop().unwrap()
    }

    /// The rectangle y -50 to 50, z `lo` to `hi`, with its corners at `hi` rounded to `r`, and
    /// those at `lo` when `all`.
    fn rounded(lo: f64, hi: f64, r: f64, all: bool) -> Loop2 {
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let arc = |y: f64, z: f64, start: f64| Seg2::Arc { center: Vec2::new(y, z), radius: r, start, sweep: FRAC_PI_2 };
        let foot = if all { r } else { 0.0 };
        let mut segs = vec![
            line([foot - 50.0, lo], [50.0 - foot, lo]),
            line([50.0, lo + foot], [50.0, hi - r]),
            arc(50.0 - r, hi - r, 0.0),
            line([50.0 - r, hi], [r - 50.0, hi]),
            arc(r - 50.0, hi - r, FRAC_PI_2),
            line([-50.0, hi - r], [-50.0, lo + foot]),
        ];
        if all {
            segs.insert(1, arc(50.0 - r, lo + r, -FRAC_PI_2));
            segs.push(arc(r - 50.0, lo + r, PI));
        }
        Loop2 { segs }
    }

    /// The one sheet of drafted wall `part`, and its pair.
    fn drafted_sheet(part: &Body) -> (Pair, Vec<Sheet>) {
        let a = analyze(part, &opts(10.0)).unwrap();
        let [pair] = a.pairs.as_slice() else { panic!("one pair: {:?}", a.pairs) };
        assert!(pair.draft > 0.0 && pair.confidence == Confidence::High && pair.filled_over < 1e-6, "{pair:?}");
        let built = sheets(part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty() && !built.iter().any(|s| s.notes.iter().any(|n| n == CHORDS)), "{built:?}");
        (pair.clone(), built)
    }

    #[test]
    fn a_sheet_whose_edge_stays_chords_says_so_in_the_features_report() {
        let part = cut(&leaning_wall([1.5; 2]), &across(Loop2::circle(Vec2::new(4.0, 40.0), 10.0)));
        let a = analyze(&part, &opts(10.0)).unwrap();
        let (_, mut built) = drafted_sheet(&part);
        assert!(!report_chosen(&a, &a.pairs, &built).iter().any(|n| n.ends_with(CHORDS)));
        built[0].notes.push(CHORDS.to_string());
        let said = report_chosen(&a, &a.pairs, &built);
        assert_eq!(said.iter().filter(|n| n.ends_with(CHORDS)).count(), 1, "{said:?}");
    }

    #[test]
    fn a_round_hole_through_a_drafted_wall_is_a_true_circle_on_its_sheet() {
        // The wall drafted alike on both sides: its bisector is the upright plane x = 0, square to
        // the bore, so the sheet is 100 x 80 less a circle of the bore's own radius, with the
        // edges the wall with no draft gives: four sides and the hole's two halves (before
        // #38544, 88 short sides for the hole at radius 10, and 7686.109 for 7685.841).
        for (draft, r) in [(1.5, 10.0), (0.01, 10.0), (1.5, 1.0), (1.5, 20.0)] {
            let part = cut(&leaning_wall([draft; 2]), &across(Loop2::circle(Vec2::new(4.0, 40.0), r)));
            let (pair, built) = drafted_sheet(&part);
            let want = 8000.0 - PI * r * r;
            assert!((pair.overlap_area - want).abs() < want * 1e-7, "{draft} {r}: {} against {want}", pair.overlap_area);
            assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{draft} {r}: {} against {want}", sheet_area(&built));
            assert_eq!(built[0].holes[0].segs.len(), 2, "{draft} {r}: {:?}", built[0].holes);
            assert_eq!(surface_body(&built).unwrap().edge_count(), 6, "{draft} {r}");
        }
    }

    #[test]
    fn a_drafted_walls_rounded_corners_slot_and_leaning_hole_are_exact() {
        // Every opening and side runs along x, so the sheet, on a bisector leaning l from upright,
        // has the area of the wall seen along x over cos l: exact round sides whatever the lean.
        // Corners of radius 12 leave out (4 - pi) 144; a slot 20 between centres and 5 in radius,
        // 200 + 25 pi; a hole of radius 10, 100 pi. Drafted alike on both sides l = 0; 3 degrees
        // on one side only, l = 1.5 degrees, and the hole is an ellipse.
        let slot = |y: f64, z: f64| {
            let end = |y: f64, start: f64| Seg2::Arc { center: Vec2::new(y, z), radius: 5.0, start, sweep: PI };
            let line = |y0: f64, y1: f64, z: f64| Seg2::Line { a: Vec2::new(y0, z), b: Vec2::new(y1, z) };
            Loop2 {
                segs: vec![line(y - 10.0, y + 10.0, z - 5.0), end(y + 10.0, -FRAC_PI_2), line(y + 10.0, y - 10.0, z + 5.0), end(y - 10.0, FRAC_PI_2)],
            }
        };
        let seen = 8000.0 - (4.0 - PI) * 144.0 - (200.0 + 25.0 * PI) - 100.0 * PI;
        for (lean, l) in [([1.5, 1.5], 0.0_f64), ([3.0, 0.0], 1.5)] {
            let plate = across(rounded(0.0, 80.0, 12.0, true));
            let wall = solidcraft_kernel::boolean(&leaning_wall(lean), &plate, BoolOp::Intersect).unwrap().unwrap();
            let part = cut(&cut(&wall, &across(slot(20.0, 50.0))), &across(Loop2::circle(Vec2::new(-20.0, 30.0), 10.0)));
            let (_, built) = drafted_sheet(&part);
            let want = seen / l.to_radians().det_cos();
            assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{lean:?}: {} against {want}", sheet_area(&built));
            assert!(built[0].rounded && built[0].outline.segs.iter().any(|s| !matches!(s, Seg2::Line { .. })), "{built:?}");
        }
    }

    #[test]
    fn a_tapered_hole_through_a_drafted_wall_is_as_wide_as_on_the_halfway_plane() {
        // The wall drafted 1.5 degrees on both sides (its halfway plane x = 0), with a hole about
        // the x axis at z = 40 widening 1 in 20, of radius 10 at x = 0: its narrower opening, about
        // 9.9 in radius, was the sheet's hole, and the cone's own edges read as edges inside the
        // wall. The sheet's is the circle of radius 10.
        let profile = Loop2::polygon(&[Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 11.0), Vec2::new(-20.0, 9.0)]);
        let at = Plane { origin: Vec3::new(0.0, 0.0, 40.0), ..Plane::XY };
        let profile = Region2 { outer: profile, holes: vec![] };
        let cone = solidcraft_kernel::revolve(&at, &[profile], Vec2::ZERO, Vec2::new(1.0, 0.0), 2.0 * PI).unwrap().pop().unwrap();
        let (pair, built) = drafted_sheet(&cut(&leaning_wall([1.5; 2]), &cone));
        let want = 8000.0 - 100.0 * PI;
        assert!((pair.overlap_area - want).abs() < want * 1e-7, "{} against {want}", pair.overlap_area);
        assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{} against {want}", sheet_area(&built));
        assert_eq!(surface_body(&built).unwrap().edge_count(), 6, "{built:?}");
    }

    #[test]
    fn a_straight_sided_hole_through_a_drafted_wall_is_as_wide_as_on_the_halfway_plane() {
        // A window z 30 to 50 through the wall drafted alike on both sides (halfway plane x = 0),
        // its sides y = -(10 + x / 20) and 10 + x / 20: 20 x 20 at x = 0, where its narrower
        // opening is about 19.8 wide.
        let tapered = Loop2::polygon(&[Vec2::new(-20.0, -9.0), Vec2::new(20.0, -11.0), Vec2::new(20.0, 11.0), Vec2::new(-20.0, 9.0)]);
        let window = extrude(&Plane::XY, &[Region2 { outer: tapered, holes: vec![] }], 30.0, 50.0).unwrap().pop().unwrap();
        // And a straight one, 20 x 20, through the wall drafted 3 degrees on one side: every side
        // runs along x, so on the halfway plane, leaning 1.5 degrees, all areas are those seen
        // along x over cos 1.5 degrees. What both faces show open is less by the window's shift
        // between them.
        let straight = cuboid([-20.0, -10.0, 30.0], [20.0, 10.0, 50.0]);
        for (lean, tool, l) in [([1.5, 1.5], window, 0.0_f64), ([3.0, 0.0], straight, 1.5)] {
            let (pair, built) = drafted_sheet(&cut(&leaning_wall(lean), &tool));
            let cos = l.to_radians().det_cos();
            let want = 7600.0 / cos;
            assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{lean:?}: {} against {want}", sheet_area(&built));
            let hole: f64 = built[0].holes.iter().map(|h| h.signed_area().abs()).sum();
            assert!(built[0].holes.len() == 1 && (hole - 400.0 / cos).abs() < 1e-6, "{lean:?}: {hole}");
            assert!(pair.notes.is_empty(), "{pair:?}");
        }
    }

    #[test]
    fn a_wall_is_not_blocked_by_the_sloping_sides_of_its_own_window() {
        // A wall 80 x 100 (x 0 to 80, z -50 to 50), y = 0 to 9.54 thick at x = 0 and drafted 2.55
        // degrees on that side alone, so its halfway plane is y = (9.54 / tan 2.55 - x) h with
        // h = tan 1.275. The window is w = 16.0144 by 18.944545 at y = -2 and closes by
        // t = tan 11.6 on every side: at x it reaches k(x) = t (2 + y) in from there. On the halfway plane its
        // sides are at x = l and x = r, where x = 29.336491 + k and x = 45.350891 - k; between
        // them its height 18.944545 - 2 k is linear in x. The sheet is (8000 - (r - l) times the
        // mean height) / cos 1.275 = 7777.7928. Its middle lies outside that window but inside the
        // window's wider opening, so straight across the wall from there is the window's own side.
        let [draft, half, taper] = [2.55_f64, 1.275, 11.6].map(|d| d.to_radians().det_tan());
        let section = Loop2::polygon(&[Vec2::ZERO, Vec2::new(80.0, 0.0), Vec2::new(80.0, 9.54 - 80.0 * draft), Vec2::new(0.0, 9.54)]);
        let wall = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap();
        let (x0, x1, z0, z1) = (29.336491, 45.350891, -0.931724, 18.012821);
        let corners = [[x0, z0], [x1, z0], [x1, z1], [x0, z1]].map(|[x, z]| Vec2::new(x, z));
        let at = Plane { origin: Vec3::new(0.0, -2.0, 0.0), ..Plane::XZ };
        let outline = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
        let tool = solidcraft_kernel::extrude_tapered(&at, &outline, 13.54, 1.0, -11.6_f64.to_radians(), Default::default()).unwrap();
        let (pair, built) = drafted_sheet(&cut(&wall, &tool));
        let k = |x: f64| taper * (2.0 + (9.54 / draft - x) * half);
        let (l, r) = ((x0 + k(0.0)) / (1.0 + taper * half), (x1 - k(0.0)) / (1.0 - taper * half));
        let window = (r - l) * (z1 - z0 - k(l) - k(r));
        let want = (8000.0 - window) / 1.275_f64.to_radians().det_cos();
        assert!((want - 7777.7928).abs() < 1e-3, "{want}");
        assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{} against {want}", sheet_area(&built));
        assert!(pair.notes.is_empty(), "{pair:?}");
    }

    #[test]
    fn a_steep_hole_through_a_drafted_wall_is_cut_out_though_its_openings_share_nothing() {
        // The wall drafted 1.5 degrees on both sides, 3.9 thick at z = 40, with a hole of radius 1
        // through (0, 0, 40) at 60 degrees from square: it opens the two sides about 3.9 tan 60 =
        // 6.8 apart, each opening 4 long, so they share nothing. The sheet's hole is the hole's
        // section by x = 0, pi / cos 60 degrees = 2 pi, and nothing is filled over.
        let (sin, cos) = (3.0_f64.sqrt() / 2.0, 0.5);
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 40.0), x: Vec3::new(0.0, 0.0, 1.0), y: Vec3::new(sin, -cos, 0.0) };
        let hole = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 1.0), holes: vec![] };
        let part = cut(&leaning_wall([1.5; 2]), &extrude(&plane, &[hole], -30.0, 30.0).unwrap().pop().unwrap());
        let (pair, built) = drafted_sheet(&part);
        let want = 8000.0 - 2.0 * PI;
        assert!((pair.overlap_area - want).abs() < want * 1e-7, "{} against {want}", pair.overlap_area);
        assert_eq!(built[0].holes.len(), 1, "{built:?}");
        assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{} against {want}", sheet_area(&built));
    }

    #[test]
    fn a_drafted_rib_with_a_rounded_top_is_joined_to_its_floor_and_keeps_its_round_corners() {
        // A rib 6 thick at z = 0 on a floor 4 thick (z 0 to 4, 80 x 100), 1.5 degrees in on both
        // sides, its two top corners rounded 12. Its sheet stands on x = 0 from the floor's
        // halfway plane z = 2 to z = 80: 100 x 78 less (2 - pi / 2) 144. The floor's is 8000.
        let shape = across(rounded(0.0, 80.0, 12.0, false));
        let rib = solidcraft_kernel::boolean(&leaning_wall([1.5; 2]), &shape, BoolOp::Intersect).unwrap().unwrap();
        let part = union(&cuboid([-40.0, -50.0, 0.0], [40.0, 50.0, 4.0]), &rib);
        let a = analyze(&part, &opts(6.5)).unwrap();
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        let want = 8000.0 + 7800.0 - (2.0 - PI / 2.0) * 144.0;
        assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{} against {want}", sheet_area(&built));
        let rib = built.iter().find(|s| s.rounded).unwrap();
        assert!(rib.corners.iter().any(|c| (c[2] - 2.0).abs() < 1e-9), "{rib:?}");
    }

    #[test]
    fn a_drafted_rib_over_a_slot_steps_onto_its_floor_and_keeps_its_round_corners() {
        // The rib above from z = 4 on the same floor, over a slot 20 x 20 through its middle, and over
        // two, 10 x 20 at y = -30 to -20 and 20 to 30. Its foot goes down to the floor's halfway plane
        // z = 2 where it stands on the floor and stays at z = 4 over the slots: 100 x 76 less
        // (2 - pi / 2) 144, and 2 more over what is left of the floor under it. The floor's two halves
        // are 8000 less the slots. All are sewn on x = 0, z = 2 into one body of three faces.
        let shape = across(rounded(4.0, 80.0, 12.0, false));
        let rib = solidcraft_kernel::boolean(&leaning_wall([1.5; 2]), &shape, BoolOp::Intersect).unwrap().unwrap();
        for slots in [&[[-10.0, 10.0]][..], &[[-30.0, -20.0], [20.0, 30.0]]] {
            let mut floor = cuboid([-40.0, -50.0, 0.0], [40.0, 50.0, 4.0]);
            let mut open = 0.0;
            for [from, to] in slots {
                floor = cut(&floor, &cuboid([-10.0, *from, -1.0], [10.0, *to, 5.0]));
                open += to - from;
            }
            let part = union(&floor, &rib);
            let a = analyze(&part, &opts(6.5)).unwrap();
            let built = sheets(&part, &a.pairs).unwrap();
            assert!(not_made(&built).is_empty() && !built.iter().any(|s| s.notes.iter().any(|n| n == CHORDS)), "{slots:?}: {built:?}");
            let want = 8000.0 - 20.0 * open + 7600.0 - (2.0 - PI / 2.0) * 144.0 + 2.0 * (100.0 - open);
            assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{slots:?}: {} against {want}", sheet_area(&built));
            let rib = built.iter().find(|s| s.rounded).unwrap();
            assert!(rib.stood, "{slots:?}: {rib:?}");
            for body in [surface_body(&built).unwrap(), surface_body_facing_one_way(&built).unwrap()] {
                assert_eq!(body.face_count(), built.len(), "{slots:?}");
                let area = solidcraft_kernel::measure(&body).unwrap().area;
                assert!((area - want).abs() < want * 1e-7, "{slots:?}: {area} against {want}");
            }
        }
    }

    #[test]
    fn a_drafted_rib_over_a_slot_keeps_its_tapered_and_square_holes_at_their_full_size() {
        // The rib and the slots above, its top square or rounded, with a hole about the x axis at z = 40
        // widening 1 in 20, a window z 30 to 50 widening alike, or both, the window beside the hole. On
        // the rib's halfway plane x = 0 the hole has radius 10 and the window is 20 x 20, though the
        // rib's foot steps between z = 2 and z = 4 below them.
        let profile = Loop2::polygon(&[Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 11.0), Vec2::new(-20.0, 9.0)]);
        let at = Plane { origin: Vec3::new(0.0, 0.0, 40.0), ..Plane::XY };
        let profile = Region2 { outer: profile, holes: vec![] };
        let cone = solidcraft_kernel::revolve(&at, &[profile], Vec2::ZERO, Vec2::new(1.0, 0.0), 2.0 * PI).unwrap().pop().unwrap();
        let window = |y: f64| {
            let sides = Loop2::polygon(&[Vec2::new(-20.0, y - 9.0), Vec2::new(20.0, y - 11.0), Vec2::new(20.0, y + 11.0), Vec2::new(-20.0, y + 9.0)]);
            extrude(&Plane::XY, &[Region2 { outer: sides, holes: vec![] }], 30.0, 50.0).unwrap().pop().unwrap()
        };
        let (round, square) = (100.0 * PI, 400.0);
        let tools = [(vec![cone.clone()], round), (vec![window(0.0)], square), (vec![cone, window(30.0)], round + square)];
        for radius in [0.0, 12.0] {
            let shape = if radius > 0.0 { across(rounded(4.0, 80.0, radius, false)) } else { cuboid([-20.0, -60.0, 4.0], [20.0, 60.0, 90.0]) };
            let rib = solidcraft_kernel::boolean(&leaning_wall([1.5; 2]), &shape, BoolOp::Intersect).unwrap().unwrap();
            for (cuts, gone) in &tools {
                let rib = cuts.iter().fold(rib.clone(), |rib, tool| cut(&rib, tool));
                for slots in [&[[-10.0, 10.0]][..], &[[-30.0, -20.0], [20.0, 30.0]]] {
                    let mut floor = cuboid([-40.0, -50.0, 0.0], [40.0, 50.0, 4.0]);
                    let mut open = 0.0;
                    for [from, to] in slots {
                        floor = cut(&floor, &cuboid([-10.0, *from, -1.0], [10.0, *to, 5.0]));
                        open += to - from;
                    }
                    let part = union(&floor, &rib);
                    let what = format!("top rounded {radius}, {gone} cut out, {slots:?}");
                    let a = analyze(&part, &opts(6.5)).unwrap();
                    let built = sheets(&part, &a.pairs).unwrap();
                    assert!(not_made(&built).is_empty() && !built.iter().any(|s| s.notes.iter().any(|n| n == CHORDS)), "{what}: {built:?}");
                    let rib = built.iter().find(|s| s.stood).unwrap_or_else(|| panic!("{what}: {built:?}"));
                    assert_eq!(rib.holes.len(), cuts.len(), "{what}: {rib:?}");
                    let want = 8000.0 - 20.0 * open + 7600.0 - (2.0 - PI / 2.0) * radius * radius + 2.0 * (100.0 - open) - gone;
                    for body in [surface_body(&built).unwrap(), surface_body_facing_one_way(&built).unwrap()] {
                        assert_eq!(body.face_count(), built.len(), "{what}");
                        let area = solidcraft_kernel::measure(&body).unwrap().area;
                        assert!((area - want).abs() < want * 1e-7, "{what}: {area} against {want}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_drafted_rib_with_root_fillets_keeps_its_round_corners_exact() {
        // The rib above with a bore of radius 4 along x at z = 40 as well, and its feet at z = 4
        // rounded 2 on one side or on both: the sheet has the same exact area, less the bore's
        // circle, as with sharp feet, and its two round corners are arcs.
        let shape = across(rounded(0.0, 80.0, 12.0, false));
        let rib = solidcraft_kernel::boolean(&leaning_wall([1.5; 2]), &shape, BoolOp::Intersect).unwrap().unwrap();
        let rib = cut(&rib, &across(Loop2::circle(Vec2::new(0.0, 40.0), 4.0)));
        let sharp = union(&cuboid([-40.0, -50.0, 0.0], [40.0, 50.0, 4.0]), &rib);
        let foot = 3.0 - 4.0 * 1.5_f64.to_radians().det_tan();
        let feet = [Vec3::new(-foot, 0.0, 4.0), Vec3::new(foot, 0.0, 4.0)];
        for edges in [&feet[..1], &feet[1..], &feet[..]] {
            let part = solidcraft_kernel::fillet(&sharp, edges, 2.0).unwrap();
            let a = analyze(&part, &opts(6.5)).unwrap();
            let built = sheets(&part, &a.pairs).unwrap();
            assert!(not_made(&built).is_empty(), "{edges:?}: {built:?}");
            let want = 8000.0 + 7800.0 - (2.0 - PI / 2.0) * 144.0 - 16.0 * PI;
            assert!((sheet_area(&built) - want).abs() < want * 1e-7, "{edges:?}: {} against {want}", sheet_area(&built));
            let rib = built.iter().find(|s| s.rounded).unwrap_or_else(|| panic!("{edges:?}: {built:?}"));
            assert!(!rib.notes.iter().any(|n| n == CHORDS), "{edges:?}: {rib:?}");
        }
    }

    #[test]
    fn a_pin_through_a_wall_is_filled_over_not_cut_out() {
        // A pin of radius 2 through the 3 degree wedge (along y at x = 30, z = 20) and through a
        // flat plate 2 thick (along z at x = 20, y = 15), standing out of both faces: each face
        // has an opening at its foot, and nothing lies between the faces there, but it is solid,
        // not a bore. The body's point classification says so: the sheet fills it over (it is
        // counted in filled_over), and has no hole.
        let pin_y =
            extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(30.0, -20.0), 2.0), holes: vec![] }], -10.0, 30.0).unwrap().pop().unwrap();
        let wedge_pinned = union(&wedge(60.0, 3.0), &pin_y);
        let pin_z =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(20.0, 15.0), 2.0), holes: vec![] }], -3.0, 5.0).unwrap().pop().unwrap();
        let plate_pinned = union(&block(40.0, 30.0, 2.0), &pin_z);
        for (body, draft) in [(wedge_pinned, 3.0), (plate_pinned, 0.0)] {
            let a = analyze(&body, &opts(10.0)).unwrap();
            let wall = a.pairs.iter().filter(|p| (p.draft - draft).abs() < 1e-9).max_by(|x, y| x.overlap_area.total_cmp(&y.overlap_area));
            let wall = wall.unwrap_or_else(|| panic!("{draft}: {a:?}")).clone();
            assert!(wall.filled_over > 10.0, "{draft}: {wall:?}");
            let s = sheets(&body, std::slice::from_ref(&wall)).unwrap();
            assert!(s.len() == 1 && s[0].holes.is_empty(), "{draft}: {s:?}");
        }
    }

    #[test]
    fn a_lens_shaped_hole_of_two_shallow_arcs_is_not_dropped_from_a_drafted_wall() {
        // The 3 degree wedge plate drilled along y by a lens 10 long and 0.01 wide at x = 30,
        // z = 20: two arcs of radius 2500 bulging 0.005 each, under the outlines' sag (1e-4 of
        // the body's size, about 0.0072), so each reads as its two ends and the hole's loop as two
        // points. It is read again finer, and carried into the sheet as a hole.
        let plate = wedge(60.0, 3.0);
        let r = 2500.0;
        let disc = |z: f64| Region2 { outer: Loop2::circle(Vec2::new(30.0, z), r), holes: vec![] };
        let lens = planar_regions_boolean(&[disc(-20.0 + r - 0.005)], &[disc(-20.0 - r + 0.005)], BoolOp::Intersect, 1e-6).unwrap();
        assert_eq!(lens.len(), 1, "{lens:?}");
        let bore = extrude(&Plane::XZ, &lens, -10.0, 30.0).unwrap().pop().unwrap();
        let drilled = solidcraft_kernel::boolean(&plate, &bore, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&drilled, &opts(10.0)).unwrap();
        let drafted: Vec<&Pair> = a.pairs.iter().filter(|p| p.draft > 0.0).collect();
        assert_eq!(drafted.len(), 1, "{a:?}");
        let s = sheets(&drilled, &[drafted[0].clone()]).unwrap();
        assert!(s.len() == 1 && s[0].holes.len() == 1, "{s:?}");
    }

    #[test]
    fn drafted_faces_with_a_curved_edge_that_share_nothing_report_their_gap() {
        // The Z-shaped part with its drafted face ending at x = -1 short of the bottom's x = 0, so
        // the two share nothing, and the bottom drilled through (radius 3 at x = 200), so it has a
        // round edge and skips the first look. Where they come closest (x = 0 and x = -1) they
        // stand 2 apart: past the thinnest asked for (1), so they are a gap without overlap, not
        // a wall too thin.
        let t = 3.0_f64.to_radians().det_tan();
        let y = |x: f64| 2.0 + x * t;
        let pts = [
            Vec2::new(0.0, 0.0),
            Vec2::new(400.0, 0.0),
            Vec2::new(400.0, 30.0),
            Vec2::new(-1.0, 30.0),
            Vec2::new(-1.0, y(-1.0)),
            Vec2::new(-390.0, y(-390.0)),
            Vec2::new(-390.0, -30.0),
            Vec2::new(0.0, -30.0),
        ];
        let part = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let bore = extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(200.0, -20.0), 3.0), holes: vec![] }], -10.0, 50.0)
            .unwrap()
            .pop()
            .unwrap();
        let body = solidcraft_kernel::boolean(&part, &bore, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&body, &Options { min_thickness: 1.0, ..opts(5.0) }).unwrap();
        let drafted = face_at(&body, [-200.0, y(-200.0), 20.0]).unwrap();
        let reason = a.leftovers.iter().find(|l| l.face == drafted).map(|l| l.reason.clone());
        assert!(matches!(reason, Some(Reason::NoOverlap { gap }) if (gap - 2.0).abs() < 0.1), "{reason:?}: {a:?}");
    }

    #[test]
    fn drafted_faces_that_share_nothing_do_not_hold_the_suggested_limit_down() {
        // The Z-shaped part as above, its drafted face 5.5 from the bottom where they come
        // closest, beside a 4 mm plate, analysed up to 5. The two faces are said as a miss at
        // 5.5 (past the limit), but no limit could make them a wall: the suggested limit is the
        // plate's, 4 x 1.5 = 6, not halfway to 5.5 (4.75).
        let t = 3.0_f64.to_radians().det_tan();
        let y = |x: f64| 5.5 + x * t;
        let pts = [
            Vec2::new(0.0, 0.0),
            Vec2::new(400.0, 0.0),
            Vec2::new(400.0, 30.0),
            Vec2::new(-1.0, 30.0),
            Vec2::new(-1.0, y(-1.0)),
            Vec2::new(-390.0, y(-390.0)),
            Vec2::new(-390.0, -30.0),
            Vec2::new(0.0, -30.0),
        ];
        let part = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let body = union(&part, &cuboid([500.0, 0.0, 0.0], [540.0, 4.0, 40.0]));
        let a = analyze(&body, &opts(5.0)).unwrap();
        let drafted = face_at(&body, [-200.0, y(-200.0), 20.0]).unwrap();
        let reason = a.leftovers.iter().find(|l| l.face == drafted).map(|l| l.reason.clone());
        assert!(matches!(reason, Some(Reason::OutOfRange { gap }) if (gap - 5.5).abs() < 0.1), "{reason:?}");
        assert!(a.beyond.first().is_some_and(|b| *b > 6.0), "{:?}", a.beyond);
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 6.0).abs() < 1e-9, "{c:?}");
    }

    #[test]
    fn two_plates_that_look_like_one_thick_drafted_wall_do_not_hold_the_suggested_limit_down() {
        // A plate 1 thick (y = 0 to 1) and, 2 above it, a plate whose top is tilted 3 degrees
        // (y = 3 up to 4 + x tan 3, x = 0 to 40): the first's bottom and the second's top look
        // like one drafted wall 4 to 6.1 thick, past a limit of 5. The probe finds the plates'
        // inner faces between them: said as too thick, but no limit could make it one wall, so
        // the thinnest wall left out is no longer 6.1.
        let t = 3.0_f64.to_radians().det_tan();
        let lower = cuboid([0.0, 0.0, 0.0], [40.0, 1.0, 40.0]);
        let pts = [Vec2::new(0.0, 3.0), Vec2::new(40.0, 3.0), Vec2::new(40.0, 4.0 + 40.0 * t), Vec2::new(0.0, 4.0)];
        let upper = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let a = analyze(&union(&lower, &upper), &opts(5.0)).unwrap();
        assert!(a.beyond.first().is_some_and(|b| *b > 6.5), "{:?}", a.beyond);
    }

    #[test]
    fn faces_the_first_look_passes_over_do_not_hold_the_suggested_limit_down() {
        // The Z-shaped part with its drafted face 16 from the bottom where they come closest,
        // straight-edged, analysed up to 5: past three times the limit, the first look passes
        // them over before their overlap (none) is read. They are said as too far, but the
        // thinnest wall left out is the part's own 30 between its bottom and top, not 16.
        let t = 3.0_f64.to_radians().det_tan();
        let y = |x: f64| 16.0 + x * t;
        let pts = [
            Vec2::new(0.0, 0.0),
            Vec2::new(400.0, 0.0),
            Vec2::new(400.0, 30.0),
            Vec2::new(-1.0, 30.0),
            Vec2::new(-1.0, y(-1.0)),
            Vec2::new(-390.0, y(-390.0)),
            Vec2::new(-390.0, -30.0),
            Vec2::new(0.0, -30.0),
        ];
        let part = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let drafted = face_at(&part, [-200.0, y(-200.0), 20.0]).unwrap();
        let reason = a.leftovers.iter().find(|l| l.face == drafted).map(|l| l.reason.clone());
        assert!(matches!(reason, Some(Reason::OutOfRange { .. })), "{reason:?}");
        assert!(a.beyond.first().is_some_and(|b| *b > 20.0), "{:?}", a.beyond);
    }

    #[test]
    fn a_drafted_walls_thickness_field_gives_its_thickness_anywhere_on_the_sheet() {
        // The 3 degree wedge 60 long: the thickness grows 2 tan 1.5 degrees per mm along the
        // sheet, square to z (the line the faces meet in runs along z), away from that line (+x
        // on the whole). From the mean at the sheet's centroid, the field gives the thinnest and
        // thickest at the sheet's two ends, a distance (thickest - thinnest) / 2 tan 1.5 apart.
        let p = analyze(&wedge(60.0, 3.0), &opts(10.0)).unwrap().pairs[0].clone();
        let g = Vec3::new(p.thickness_gradient[0], p.thickness_gradient[1], p.thickness_gradient[2]);
        let rate = 2.0 * 1.5_f64.to_radians().det_tan();
        assert!((g.len() - rate).abs() < 1e-9 && g.z.abs() < 1e-12 && g.x > 0.0, "{g:?}");
        // The centroid lies halfway across the sheet's length, where the linear thickness is the
        // mean of its ends.
        assert!((p.thickness - 0.5 * (p.thinnest + p.thickest)).abs() < 1e-9, "{p:?}");
        assert!((p.thickness_origin[2] - 20.0).abs() < 1e-9, "{:?}", p.thickness_origin);
        // A flat plate has no gradient, and its origin is on its mid-plane.
        let plate = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap().pairs[0].clone();
        assert_eq!(plate.thickness_gradient, [0.0; 3]);
        assert!((plate.thickness_origin[2] - 1.0).abs() < 1e-9, "{:?}", plate.thickness_origin);
    }

    #[test]
    fn an_edged_void_in_a_drafted_walls_thin_end_is_found_as_in_its_thick_end() {
        // A 9 degree wedge 60 long, 2 to 11.5 thick, analysed at a tolerance of 0.03 (its margin
        // from the faces at most 3): a box-shaped void 2 wide (z 10 to 14) near the thin end (x 4
        // to 6, y 1.0 to 1.8, the wall 2.6 to 2.95 thick there), off the probe in the middle. A
        // margin taken from the thickest (11.5 / 4 = 2.9) left no room inside the wall there; one
        // from the thinnest (2 / 4 = 0.5) does: its edges are found, as the same void's are near
        // the thick end.
        let loose = Options { tolerance: 0.03, ..opts(15.0) };
        // And one 0.1 from the bottom face (y 0.1 to 0.3), nearer it than the old margin.
        for (x0, y0) in [(4.0, 1.0), (54.0, 4.0), (4.0, 0.1)] {
            // The near-face void ends at y = 0.3, inside the old margin; the others are 0.8 tall.
            let tall = if y0 < 0.5 { 0.2 } else { 0.8 };
            let body =
                solidcraft_kernel::boolean(&wedge(60.0, 9.0), &cuboid([x0, y0, 10.0], [x0 + 2.0, y0 + tall, 14.0]), BoolOp::Cut).unwrap().unwrap();
            let a = analyze(&body, &loose).unwrap();
            let wall = a.pairs.iter().find(|p| (p.draft - 9.0).abs() < 1e-9 && p.faces.contains(&face_at(&body, [30.0, 0.0, 30.0]).unwrap()));
            let notes = wall.map(|p| p.notes.clone()).unwrap_or_default();
            assert!(notes.iter().any(|n| n.starts_with("blocked")), "{x0}: {:?}", a.pairs);
        }
    }

    #[test]
    fn a_blind_pocket_under_a_drafted_walls_middle_does_not_block_it() {
        // The 3 degree wedge 60 long with a pocket 0.5 deep in its bottom face under the middle
        // of what the faces share (x 28 to 32, z 18 to 22): the sheet fills it over, and the
        // probe goes where both faces have material, beside it, so the pocket's floor is not
        // taken for a face between them. The pair still needs a decision, rightly: the pocket's
        // own edges lie inside the wall, and its floor makes a thinner wall with the top face.
        let body = solidcraft_kernel::boolean(&wedge(60.0, 3.0), &cuboid([28.0, 0.0, 18.0], [32.0, 0.5, 22.0]), BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&body, &opts(10.0)).unwrap();
        let wall = a.pairs.iter().find(|p| (p.draft - 3.0).abs() < 1e-9).unwrap_or_else(|| panic!("{a:?}"));
        assert!(!wall.notes.iter().any(|n| n.starts_with("blocked: face")), "{wall:?}");
        assert!(wall.notes.iter().any(|n| n.starts_with("blocked: an edge")), "{wall:?}");
        assert!(wall.filled_over > 15.0, "{wall:?}");
    }

    #[test]
    fn a_suggested_limit_stays_above_zero_and_parts_only_what_it_can() {
        // A huge slack (2.75): a confident plate 2 thick and one that needs a decision 3 thick.
        // A limit takes what lies within it plus the slack, so it must lie in [0, 0.25) and above
        // zero: halfway along that, 0.125, never the -0.25 the middle less the slack would give.
        // With the next 2.5 past less than the slack, nothing parts them: the cluster's own.
        let mut a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let plate = a.pairs[0].clone();
        a.tolerance = 2.75;
        let review = |t: f64| Pair { thickness: t, thinnest: t, thickest: t, confidence: Confidence::Review, ..plate.clone() };
        a.pairs = vec![plate.clone(), review(3.0)];
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 0.125).abs() < 1e-12, "{c:?}");
        a.pairs = vec![plate.clone(), review(2.5)];
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 3.0).abs() < 1e-12, "{c:?}");
    }

    #[test]
    fn a_void_beside_a_drafted_walls_end_face_is_not_taken_for_the_end_faces_own() {
        // The 3 degree wedge 60 long at a tolerance of 0.03, a box void at x = 0.12 to 0.22 (y 0.8
        // to 1.1, z 10 to 14), beside the end face x = 0, which spans the wall: every point of
        // the void's edges is within 0.3 of that face, but none is an edge of it. Only an edge of
        // a spanning face is passed over, by the body's topology: the void is found.
        let loose = Options { tolerance: 0.03, ..opts(10.0) };
        let body = solidcraft_kernel::boolean(&wedge(60.0, 3.0), &cuboid([0.12, 0.8, 10.0], [0.22, 1.1, 14.0]), BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&body, &loose).unwrap();
        let wall = a.pairs.iter().find(|p| (p.draft - 3.0).abs() < 1e-9 && p.faces.contains(&face_at(&body, [30.0, 0.0, 30.0]).unwrap()));
        let notes = wall.map(|p| p.notes.clone()).unwrap_or_default();
        assert!(notes.iter().any(|n| n.starts_with("blocked")), "{:?}", a.pairs);
    }

    #[test]
    fn a_drafted_wall_thinner_than_four_tolerances_somewhere_is_unchecked_there() {
        // A wedge 0.1 thick at x = 0 growing at 3 degrees to 3.24 at x = 60, analysed at a
        // tolerance of 0.03 (four of them 0.12): at its thin end the wedge that keeps the faces'
        // own edges out leaves no room, so it says so, and the pair needs a decision. The same
        // wedge from 2 thick is checked everywhere.
        let loose = Options { tolerance: 0.03, ..opts(10.0) };
        let t = 3.0_f64.to_radians().det_tan();
        for (start, unchecked) in [(0.1, true), (2.0, false)] {
            let pts = [Vec2::new(0.0, 0.0), Vec2::new(60.0, 0.0), Vec2::new(60.0, start + 60.0 * t), Vec2::new(0.0, start)];
            let body = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
            let a = analyze(&body, &loose).unwrap();
            let wall = a.pairs.iter().find(|p| p.draft > 0.0).unwrap_or_else(|| panic!("{start}: {a:?}"));
            assert_eq!(wall.notes.iter().any(|n| n.starts_with("unchecked: the wall is")), unchecked, "{start}: {wall:?}");
        }
    }

    #[test]
    fn the_unchecked_gate_counts_the_room_the_drafted_insets_leave() {
        // At a tolerance of 0.03 the faces are inset 0.06 each, along their own normals: across a
        // wall drafted 9.5 degrees that is 2 x 0.06 / cos 4.75 = 0.12041. A wedge whose sheet is
        // 0.1201 thick at its thinnest (the wedge 0.1197 at x = 0; the faces share from a little
        // in) is thicker than twice the margin (0.12), but the insets leave it no room there.
        let loose = Options { tolerance: 0.03, ..opts(15.0) };
        let t = 9.5_f64.to_radians().det_tan();
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(60.0, 0.0), Vec2::new(60.0, 0.1197 + 60.0 * t), Vec2::new(0.0, 0.1197)];
        let body = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let a = analyze(&body, &loose).unwrap();
        let wall = a.pairs.iter().find(|p| p.draft > 0.0).unwrap_or_else(|| panic!("{a:?}"));
        assert!(wall.thinnest > 0.12 && wall.thinnest < 0.1204, "{wall:?}");
        assert!(wall.notes.iter().any(|n| n.starts_with("unchecked: the wall is")), "{wall:?}");
    }

    #[test]
    fn a_steep_wall_too_thin_to_probe_is_unchecked_not_steep() {
        // A wedge 11 degrees, 0.1 thick at x = 0 to 0.49 at x = 2, at a tolerance of 0.125 and a
        // limit of 1 (so its ends, 2 apart, are no wall): the probe accepts a face only past the
        // tolerance from the bisector and short of it from either face, which a wall under four
        // tolerances (0.5) leaves no room for. Nothing was looked for between the faces, so
        // whether they bound one wall is not known: unchecked, not too steep.
        let loose = Options { tolerance: 0.125, ..opts(1.0) };
        let t = 11.0_f64.to_radians().det_tan();
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 0.1 + 2.0 * t), Vec2::new(0.0, 0.1)];
        let body = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let a = analyze(&body, &loose).unwrap();
        let bottom = face_at(&body, [1.0, 0.0, 20.0]).unwrap();
        let reason = a.leftovers.iter().find(|l| l.face == bottom).map(|l| l.reason.clone());
        assert!(matches!(reason, Some(Reason::Unchecked { .. })), "{reason:?}: {a:?}");
    }

    #[test]
    fn a_wall_drafted_exactly_the_largest_draft_pairs() {
        // 10 degrees, 20 long: 2 to 5.5 thick. Read from the two faces' normals the draft may
        // come out a few units in the last place past 10; it still pairs.
        let a = analyze(&wedge(20.0, 10.0), &opts(10.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        assert!((a.pairs[0].draft - 10.0).abs() < 1e-9, "{:?}", a.pairs[0]);
        // A hundredth of a degree past it does not, and says so in figures that show it past.
        let a = analyze(&wedge(20.0, 10.01), &opts(10.0)).unwrap();
        assert!(a.pairs.is_empty() && a.leftovers.iter().any(|l| matches!(l.reason, Reason::Steep { .. })), "{a:?}");
        let c = completeness(&a, &confident(&a));
        assert!(c.reported.iter().any(|(_, why)| why.contains("(10.01 degrees, more than 10)")), "{c:?}");
        assert_eq!(past_limit(10.0004), "10.0004");
    }

    #[test]
    fn a_ball_shaped_opening_through_a_drafted_wall_is_not_taken_for_a_straight_bore() {
        // The 3 degree wedge plate with a ball of radius 6 cut out of its middle (x = 30, z = 20,
        // halfway through the wall): the opening's wall is a zone of the sphere, wider between the
        // faces than at either mouth. The sheet's hole is the mouths' common part, so the sheet
        // would span void inside the wall there: the sphere's edges inside the wall are read, and
        // the pair needs a decision.
        let plate = wedge(60.0, 3.0);
        let middle = 0.5 * (2.0 + 30.0 * 3.0_f64.to_radians().det_tan());
        let ball = solidcraft_kernel::sphere(Vec3::new(30.0, middle, 20.0), 6.0).unwrap();
        let cut = solidcraft_kernel::boolean(&plate, &ball, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&cut, &opts(10.0)).unwrap();
        let drafted: Vec<&Pair> = a.pairs.iter().filter(|p| p.draft > 0.0).collect();
        assert_eq!(drafted.len(), 1, "{a:?}");
        assert_eq!(drafted[0].confidence, Confidence::Review, "{:?}", drafted[0]);
        assert!(drafted[0].notes.iter().any(|n| n.starts_with("blocked") || n.starts_with("stepped")), "{:?}", drafted[0]);
    }

    #[test]
    fn drafted_faces_across_air_that_share_nothing_are_no_wall() {
        // A right block whose top y = 0 (facing up) runs x = 0 to 400, and a left block whose
        // underside, drafted 3 degrees (y = 2 + x tan 3), runs x = -390 to -1 over air: the two face
        // each other across air and share nothing. Joined by a spine and a base so the part is one
        // solid. With a thinnest of 1 they are no wall, not a wall too thin.
        let t = 3.0_f64.to_radians().det_tan();
        let y = |x: f64| 2.0 + x * t;
        let pts = [
            Vec2::new(-400.0, -40.0),
            Vec2::new(400.0, -40.0),
            Vec2::new(400.0, 0.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, -30.0),
            Vec2::new(-390.0, -30.0),
            Vec2::new(-390.0, y(-390.0)),
            Vec2::new(-1.0, y(-1.0)),
            Vec2::new(-1.0, 40.0),
            Vec2::new(-400.0, 40.0),
        ];
        let body = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        // Each face also has a partner past the limit, whose `out_of_range` would mask a wrong
        // `too_thin`: the pair itself is asked.
        let o = Options { min_thickness: 1.0, ..opts(5.0) };
        let q = Query::new(body.try_record().unwrap());
        let tol = slack_of(&body, &o);
        let look = Look { body: &body, q: &q, opts: &o, tol, samples: &[] };
        let faces = [face_at(&body, [200.0, 0.0, 20.0]).unwrap(), face_at(&body, [-200.0, y(-200.0), 20.0]).unwrap()];
        let flat = |f: usize| {
            let (plane, out) = planar_face(&body, &q, f, tol).unwrap();
            Flat { plane, out, region: face_region(&body, &q, &plane, out, f, tol).unwrap() }
        };
        let (fa, fb) = (flat(faces[0]), flat(faces[1]));
        let d = drafted_planes(&outward(&fa), &outward(&fb), [reach(&fa, &body, tol), reach(&fb, &body, tol)]).unwrap().unwrap();
        assert!(matches!(drafted_pair(&look, faces, &fa, &fb, &d), Ok(Drafted::NoWall)));
    }

    #[test]
    fn two_plates_apart_one_tilted_past_the_draft_are_not_one_steep_wall() {
        // A plate 40 x 40 x 1 on the floor, and a plate 1 thick above it tilted 15 degrees (its
        // underside z = 3 + x tan 15), air between. The floor plate's underside and the tilted
        // plate's top lean 15 degrees apart within the limits (2 to 20), but the plates' own faces
        // and the air lie between them: not one steep wall. Each plate is 1 thick, under the
        // thinnest asked for.
        let (t, c) = (15.0_f64.to_radians().det_tan(), 15.0_f64.to_radians().det_cos());
        let low = |x: f64| 3.0 + x * t;
        let high = |x: f64| low(x) + 1.0 / c;
        // Plane::XZ reads (u, v) as (x, -z) and extrudes along +y.
        let profile =
            Loop2::polygon(&[Vec2::new(0.0, -low(0.0)), Vec2::new(0.0, -high(0.0)), Vec2::new(40.0, -high(40.0)), Vec2::new(40.0, -low(40.0))]).ccw();
        let tilted = extrude(&Plane::XZ, &[Region2 { outer: profile, holes: vec![] }], 0.0, 40.0).unwrap().pop().unwrap();
        let body = union(&cuboid([0.0, 0.0, 0.0], [40.0, 40.0, 1.0]), &tilted);
        let a = analyze(&body, &Options { min_thickness: 2.0, ..opts(20.0) }).unwrap();
        let steep: Vec<&Leftover> = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::Steep { .. })).collect();
        assert!(steep.is_empty(), "{steep:?}");
        let floor_underside = face_at(&body, [20.0, 20.0, 0.0]).unwrap();
        let reason = a.leftovers.iter().find(|l| l.face == floor_underside).map(|l| l.reason.clone());
        assert!(matches!(reason, Some(Reason::TooThin { .. })), "{reason:?}");
    }

    #[test]
    fn a_probe_far_along_a_nearly_parallel_wall_reaches_the_partner_where_it_stands() {
        // Faces 0.4 degrees apart, 500 long: 2 thick at x = 0 and 2 + 500 tan 0.4 = 5.49 at
        // x = 500, so 3.75 at the probe in the middle
        // (x = 250, z = 20). A ring-shaped void there (a torus, which the kernel cannot meet
        // exactly), more than 2 from one face: past the wall's thickness where it was measured,
        // inside it where the probe is. Near the bottom, then near the top, so one of the two lies
        // that far from whichever face is the first: the probe reaches it, and says so.
        for ring_y in [0.8, 2.95] {
            let ring = solidcraft_kernel::torus(Vec3::new(250.0, ring_y, 20.0), 0.4, 0.1).unwrap();
            let body = solidcraft_kernel::boolean(&wedge(500.0, 0.4), &ring, BoolOp::Cut).unwrap().unwrap();
            let a = analyze(&body, &opts(10.0)).unwrap();
            let wall = a.pairs.iter().find(|p| p.faces.contains(&face_at(&body, [250.0, 0.0, 10.0]).unwrap())).unwrap();
            // Test change: this was `draft == 0.0 && thickness < 3.0`, a flat wall 2 thick, as the
            // kernel's old half-degree window paired the faces; their lean moves the far end 3.49
            // off parallel over the wall's 500, so they are the drafted wall they are now: draft
            // 0.4, 2 to 2 + 500 tan 0.4 thick, 2 + 250 tan 0.4 at the middle.
            let tan = 0.4_f64.to_radians().det_tan();
            assert!((wall.draft - 0.4).abs() < 1e-9, "{wall:?}");
            assert!((wall.thinnest - 2.0).abs() < 1e-3 && (wall.thickest - (2.0 + 500.0 * tan)).abs() < 1e-3, "{wall:?}");
            assert!((wall.thickness - (2.0 + 250.0 * tan)).abs() < 1e-3, "{wall:?}");
            assert!(wall.notes.iter().any(|n| n.starts_with("unchecked") || n.starts_with("blocked")), "{ring_y}: {:?}", wall.notes);
        }
    }

    #[test]
    fn a_blind_pocket_under_the_probe_does_not_hide_a_steep_wall() {
        // The 15 degree wedge with a pocket 1 deep in its bottom face (x 8 to 12, z 18 to 22)
        // where the middle of what the two outlines share lies (x = 10, z = 20). The probe goes
        // where both faces have material, beside the pocket: nothing between, so the wall is
        // still too steep, not passed over as two faces with something between them.
        let body = solidcraft_kernel::boolean(&wedge(20.0, 15.0), &cuboid([8.0, 0.0, 18.0], [12.0, 1.0, 22.0]), BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&body, &opts(10.0)).unwrap();
        let bottom = face_at(&body, [2.0, 0.0, 2.0]).unwrap();
        let reason = a.leftovers.iter().find(|l| l.face == bottom).map(|l| l.reason.clone());
        assert!(matches!(reason, Some(Reason::Steep { draft, .. }) if (draft - 15.0).abs() < 1e-9), "{reason:?}");
    }

    #[test]
    fn a_blocker_nearer_than_a_face_the_ray_cannot_test_is_still_found() {
        // The 3 degree wedge 20 long (bisector at y = 1.261 at x = 10, top face at 2.524), with a
        // box-shaped void from y = 1.4 to 1.6 there and, on the same side further out, a ring-shaped
        // void (a torus, major 0.3, minor 0.08, at y = 2.1: 1.72 to 2.48). The ray up from the
        // bisector meets the box's floor 0.14 out, before it reaches the torus's box: the pair
        // is blocked by it, not unchecked for the torus.
        let ring = solidcraft_kernel::torus(Vec3::new(10.0, 2.1, 20.0), 0.3, 0.08).unwrap();
        let cut = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let body = cut(&cut(&wedge(20.0, 3.0), &ring), &cuboid([9.0, 1.4, 19.0], [11.0, 1.6, 21.0]));
        let a = analyze(&body, &opts(10.0)).unwrap();
        let wall = a.pairs.iter().find(|p| (p.draft - 3.0).abs() < 1e-9 && p.faces.contains(&face_at(&body, [2.0, 0.0, 2.0]).unwrap()));
        let notes = wall.map(|p| p.notes.clone()).unwrap_or_default();
        assert!(notes.iter().any(|n| n.starts_with("blocked: face")), "{:?}", a.pairs);
        assert!(!notes.iter().any(|n| n.starts_with("unchecked")), "{notes:?}");
    }

    #[test]
    fn a_blocker_is_found_when_the_probe_starts_inside_an_untested_faces_box() {
        // The 3 degree wedge 20 long (bisector at y = 1.261 at x = 10, z = 20) with a ring-shaped
        // void (a torus, major 0.3, minor 0.08, round z at (10, 1.261, 20.3)) whose box holds the
        // probe's start but which the probe ray (at z = 20) never meets, and a box-shaped void
        // below the bisector from y = 0.3 to 0.6. Every ray from the probe reaches the torus's box,
        // so none is fully answered; the ray down still meets the box's top face, a certain
        // blocker: the pair is blocked, not unchecked.
        let ring = solidcraft_kernel::torus(Vec3::new(10.0, 1.261, 20.3), 0.3, 0.08).unwrap();
        let cut = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let body = cut(&cut(&wedge(20.0, 3.0), &ring), &cuboid([9.0, 0.3, 19.0], [11.0, 0.6, 21.0]));
        let a = analyze(&body, &opts(10.0)).unwrap();
        let wall = a.pairs.iter().find(|p| (p.draft - 3.0).abs() < 1e-9 && p.faces.contains(&face_at(&body, [2.0, 0.0, 2.0]).unwrap()));
        let notes = wall.map(|p| p.notes.clone()).unwrap_or_default();
        assert!(notes.iter().any(|n| n.starts_with("blocked: face")), "{:?}", a.pairs);
        assert!(!notes.iter().any(|n| n.starts_with("unchecked")), "{notes:?}");
    }

    #[test]
    fn a_steep_wall_too_thick_for_the_limit_does_not_hold_the_suggested_limit_down() {
        // A 4 mm plate beside the 15 degree wedge 20 long (2 to 7.4 thick), analysed up to 5:
        // the wedge's sides are too thick there and steep anywhere, so no limit could take
        // them, and the thinnest wall left out is the wedge's own ends, 20 apart (it was 7.4).
        // The suggested limit is the plate's, 4 x 1.5 = 6, not halfway to 7.4 (5.7).
        let body = union(&wedge(20.0, 15.0), &cuboid([40.0, 0.0, 0.0], [80.0, 4.0, 40.0]));
        let a = analyze(&body, &opts(5.0)).unwrap();
        assert!(a.beyond.first().is_some_and(|t| (t - 20.0).abs() < 1e-9), "{:?}", a.beyond);
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 6.0).abs() < 1e-9, "{c:?}");
    }

    #[test]
    fn a_steep_wall_whose_probe_meets_a_face_it_cannot_test_is_unchecked_not_steep() {
        // The 15 degree wedge (as above) with a ring-shaped void inside it (a torus, major radius
        // 1.2, minor 0.4, round z) where the probe between the two faces passes, at the middle of
        // what they share: x = 10, on the bisector (y = (10 + 2 / tan 15) tan 7.5 = 2.30), z = 20.
        // The kernel cannot meet a torus exactly, so whether the two faces bound one wall is not
        // known: both are unchecked, not too steep.
        let ring = solidcraft_kernel::torus(Vec3::new(10.0, 2.3, 20.0), 1.2, 0.4).unwrap();
        let body = solidcraft_kernel::boolean(&wedge(20.0, 15.0), &ring, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&body, &opts(10.0)).unwrap();
        assert!(a.pairs.is_empty(), "{:?}", a.pairs);
        for at in [[10.0, 0.0, 10.0], [10.0, 2.0 + 10.0 * 15.0_f64.to_radians().det_tan(), 10.0]] {
            let f = face_at(&body, at).unwrap();
            let reason = a.leftovers.iter().find(|l| l.face == f).map(|l| l.reason.clone());
            assert!(matches!(&reason, Some(Reason::Unchecked { why }) if why.contains("could not be tested")), "{at:?}: {reason:?}");
        }
        // The build report keeps which test could not be made, and on which face.
        let said = report(&a, &[]);
        assert!(said.iter().any(|l| l.contains("unchecked:") && l.contains("could not be tested exactly")), "{said:?}");
    }

    #[test]
    fn a_blocker_on_either_side_of_a_drafted_wall_is_found_past_a_face_it_cannot_test() {
        // A 3 degree wedge 20 long (2 to 3.05 thick); at x = 10 the bisector is at
        // y = (10 + 2 / tan 3) tan 1.5 = 1.261 and the top face at 2 + 10 tan 3 = 2.524. On one
        // side of the bisector a ring-shaped void (a torus, major 0.4, minor 0.1, round z: 0.08
        // or more clear of it), which the kernel cannot meet exactly; on the other a box-shaped
        // void, which it can. Either way round, the probe from the bisector finds the box's face
        // inside the wall: the pair is blocked, not unchecked.
        for (ring_y, block) in [(1.261 + 0.58, [0.3, 0.9]), (1.261 - 0.58, [1.6, 2.2])] {
            let ring = solidcraft_kernel::torus(Vec3::new(10.0, ring_y, 20.0), 0.4, 0.1).unwrap();
            let cut = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap();
            let body = cut(&cut(&wedge(20.0, 3.0), &ring), &cuboid([9.0, block[0], 19.0], [11.0, block[1], 21.0]));
            let a = analyze(&body, &opts(10.0)).unwrap();
            let wall = a.pairs.iter().find(|p| (p.draft - 3.0).abs() < 1e-9);
            let notes = wall.map(|p| p.notes.clone()).unwrap_or_default();
            assert!(notes.iter().any(|n| n.starts_with("blocked")), "{ring_y}: {:?}", a.pairs);
            assert!(!notes.iter().any(|n| n.starts_with("unchecked")), "{ring_y}: {notes:?}");
        }
    }

    #[test]
    fn a_steep_partner_is_said_before_a_partner_that_shares_nothing() {
        // The 15 degree wedge (2 to 7.4 thick), and apart from it a block whose top y = 3 faces its
        // bottom y = 0 across material, 3 away, but sharing nothing (x = 30 to 40 against 0 to 20).
        // The bottom face is left out for its draft, and says so.
        let body = union(&wedge(20.0, 15.0), &cuboid([30.0, -5.0, 0.0], [40.0, 3.0, 40.0]));
        let a = analyze(&body, &opts(10.0)).unwrap();
        let bottom = face_at(&body, [10.0, 0.0, 20.0]).unwrap();
        let reason = a.leftovers.iter().find(|l| l.face == bottom).map(|l| l.reason.clone());
        assert!(matches!(reason, Some(Reason::Steep { draft, .. }) if (draft - 15.0).abs() < 1e-9), "{reason:?}");
    }

    // round_joints asks the kernel whether faces meet tangentially once for all the edges a joint is
    // read on (#28137): the joints and the round ends are those of the old code, which asked once
    // for every joint read on every edge, bit for bit; the asks are counted.

    thread_local! {
        /// How many times [`old_round_joints`] has asked the kernel on this thread.
        static OLD_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The old [`round_joints`], as it was but for counting its asks: the reference.
    fn old_round_joints(body: &Body, q: &Query, pairs: &[Pair]) -> (Vec<Joint>, Vec<RoundEnd>) {
        let mut joints: Vec<Joint> = Vec::new();
        let mut ends: Vec<RoundEnd> = Vec::new();
        let tol = (body.size() * 1e-6).max(1e-6);
        for e in 0..body.edge_count() {
            let on = q.edge_faces(e);
            let [fa, fb] = on.as_slice() else { continue };
            let middle = q.edge_interval(e).and_then(|[t0, t1]| q.edge_at(e, 0.5 * (t0 + t1))).map(|(m, _)| m);
            for (flat_face, round_face) in [(*fa, *fb), (*fb, *fa)] {
                for (fi, pf) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(&flat_face)) {
                    for (ri, pr) in pairs.iter().enumerate().filter(|(_, p)| p.faces.contains(&round_face)) {
                        let (Some(round), Wall::Round { axis_point, axis, inner, outer }) = (&pr.round, pr.wall) else { continue };
                        // The kernel decides whether the two faces meet tangentially along the edge.
                        let tangent = middle.is_some_and(|m| {
                            OLD_ASKS.set(OLD_ASKS.get() + 1);
                            smooth_picks(body, &[m]).is_ok_and(|s| s.first() == Some(&true))
                        });
                        let radius = 0.5 * (inner + outer);
                        let met = plane_meets_cylinder(&pf.mid, axis_point, axis, radius);
                        let kind = match (&met, tangent) {
                            (_, true) => JointKind::Tangent,
                            // A circle joint needs a wall that goes all the way round: `whole` says
                            // only that its two faces cover the same part of it.
                            (Ok(Some(PlaneCylinder::Ellipse { ellipse, square: true, .. })), false) if round.whole && round.full => {
                                JointKind::Circle { centre: ellipse.centre, radius }
                            }
                            (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) if round.whole => JointKind::Open(
                                "the round wall does not go all the way round its axis (the joint is an arc of a circle): not joined yet".to_string(),
                            ),
                            (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) => {
                                JointKind::Open("the round wall is not built (see its pair's notes)".to_string())
                            }
                            (Ok(Some(PlaneCylinder::Ellipse { .. })), false) => JointKind::Open(
                                "they meet at an angle, the flat wall across the round wall's axis at a slant (the joint is an ellipse): not joined yet".to_string(),
                            ),
                            (Ok(Some(PlaneCylinder::Lines(_))), false) => JointKind::Open(
                                "they meet at an angle, the flat wall along the round wall's axis (the joint is a straight line on the round sheet): not joined yet".to_string(),
                            ),
                            (Ok(None), false) => JointKind::Open("they meet at an angle, and their halfway surfaces do not meet".to_string()),
                            (Err(err), false) => JointKind::Open(format!("they meet at an angle, and where their halfway surfaces meet could not be read: {err}")),
                        };
                        // The sheet face's edge on the flat wall is an end of the round sheet: carried
                        // along the axis to the flat wall's halfway plane.
                        if let (JointKind::Circle { .. }, Some(m)) = (&kind, middle)
                            && round_face == round.sheet_face
                        {
                            let distance = along_axis_to_plane(&pf.mid, array(m), axis).ok().flatten();
                            let at = onto_cylinder(axis_point, axis, radius, array(m)).ok();
                            // One end per flat wall: two flat pairs sharing the face on this edge (a
                            // plate stepped underneath) each keep theirs, and the build carries the
                            // end only to the one its sheet is joined to.
                            if let (Some(distance), Some(at)) = (distance, at)
                                && distance.abs() > tol
                                && !ends.iter().any(|x| x.round == ri && x.flat == fi && near(x.at, at, tol * 100.0))
                            {
                                ends.push(RoundEnd { round: ri, flat: fi, at, distance: distance.abs() });
                            }
                        }
                        record(&mut joints, [fi, ri], kind);
                    }
                }
            }
            // Two round walls meeting on this edge (a branch pipe on a tube): not joined yet, and
            // said so, each two walls once (the lower index first). Pairs sharing a face are one wall
            // split along it (a tube's outside cut in two by a ring), not two walls meeting.
            if fa == fb {
                continue;
            }
            for (ia, pa) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_some() && p.faces.contains(fa)) {
                for (ib, pb) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_some() && p.faces.contains(fb)) {
                    if ia == ib || pa.faces.iter().any(|f| pb.faces.contains(f)) {
                        continue;
                    }
                    // The kernel decides whether the two faces meet tangentially along the edge.
                    let tangent = middle.is_some_and(|m| {
                        OLD_ASKS.set(OLD_ASKS.get() + 1);
                        smooth_picks(body, &[m]).is_ok_and(|s| s.first() == Some(&true))
                    });
                    let kind = if tangent {
                        JointKind::Tangent
                    } else {
                        JointKind::Open("two round walls meet (the joint is a curve on both round sheets): not joined yet".to_string())
                    };
                    record(&mut joints, [ia.min(ib), ia.max(ib)], kind);
                }
            }
        }
        (joints, ends)
    }

    /// A disc of radius `r` about `o` from `z0` to `z1`.
    fn disc_at(o: Vec2, r: f64, z0: f64, z1: f64) -> Body {
        extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(o, r), holes: vec![] }], z0, z1).unwrap().pop().unwrap()
    }

    /// A tube of radii `inner` and `outer` about `o` from `z0` to `z1`.
    fn tube_at(o: Vec2, inner: f64, outer: f64, z0: f64, z1: f64) -> Body {
        let ring = Region2 { outer: Loop2::circle(o, outer), holes: vec![Loop2::circle(o, inner)] };
        extrude(&Plane::XY, &[ring], z0, z1).unwrap().pop().unwrap()
    }

    /// A plate 4 thick (z 0..4) from `lo` to `hi` and a tube of radii 8 and 10 standing on it at each
    /// of `centres` up to z = 40, its bore of radius 8 running on through the plate.
    fn tubes_on_plate(lo: [f64; 2], hi: [f64; 2], centres: &[Vec2]) -> Body {
        let mut part = cuboid([lo[0], lo[1], 0.0], [hi[0], hi[1], 4.0]);
        for &o in centres {
            part = union(&part, &tube_at(o, 8.0, 10.0, 2.0, 40.0));
        }
        for &o in centres {
            part = cut(&part, &disc_at(o, 8.0, -1.0, 41.0));
        }
        part
    }

    /// `k` by `k` tubes 30 apart on a plate 30 `k` square.
    fn grid(k: usize) -> Body {
        let half = 15.0 * k as f64;
        let centres: Vec<Vec2> = (0..k * k).map(|i| Vec2::new(30.0 * (i % k) as f64 + 15.0 - half, 30.0 * (i / k) as f64 + 15.0 - half)).collect();
        tubes_on_plate([-half, -half], [half, half], &centres)
    }

    /// A tube of radii 8 and 10 along z (z 0..40) and a branch of radii 3 and 5 along x at z = 20:
    /// two round walls meeting.
    fn branch_on_tube() -> Body {
        let branch_axis = Vec3::new(1.0, 0.0, 0.0);
        let outer = solidcraft_kernel::cylinder(Vec3::new(8.5, 0.0, 20.0), branch_axis, 5.0, 21.5).unwrap();
        let inner = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 20.0), branch_axis, 3.0, 31.0).unwrap();
        cut(&union(&tube(8.0, 10.0, 0.0, 40.0), &outer), &inner)
    }

    /// A fixed-seed generator (xorshift64*): the same inputs on every run.
    struct Rng(u64);

    impl Rng {
        fn step(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        /// A number in `0..n` (`n` > 0).
        fn below(&mut self, n: usize) -> usize {
            (self.step() % n as u64) as usize
        }

        /// A number in `[-1, 1)`.
        fn signed(&mut self) -> f64 {
            (self.step() >> 11) as f64 / (1u64 << 52) as f64 - 1.0
        }
    }

    /// One to three tubes on a plate 90 x 60, each in a cell of its own, moved about in it.
    fn random_tubes(rng: &mut Rng) -> Body {
        let cells = [Vec2::new(-30.0, -15.0), Vec2::new(0.0, -15.0), Vec2::new(30.0, -15.0), Vec2::new(-30.0, 15.0), Vec2::new(0.0, 15.0)];
        let count = 1 + rng.below(3);
        let first = rng.below(cells.len());
        let centres: Vec<Vec2> = (0..count)
            .map(|i| {
                let c = cells[(first + 2 * i) % cells.len()];
                Vec2::new(c.x + 2.0 * rng.signed(), c.y + 2.0 * rng.signed())
            })
            .collect();
        tubes_on_plate([-45.0, -30.0], [45.0, 30.0], &centres)
    }

    /// The pairs as read, and read otherwise: reversed, shuffled, some left out, each twice, none,
    /// and hostile (a round pair read as flat, a flat one as round, a round pair with a flat wall,
    /// faces swapped, a face past the body's).
    fn readings(pairs: &[Pair], rng: &mut Rng) -> Vec<Vec<Pair>> {
        let mut out = vec![pairs.to_vec(), pairs.iter().rev().cloned().collect(), Vec::new()];
        let mut shuffled = pairs.to_vec();
        for i in (1..shuffled.len()).rev() {
            shuffled.swap(i, rng.below(i + 1));
        }
        out.push(shuffled);
        for _ in 0..3 {
            out.push(pairs.iter().filter(|_| rng.below(2) == 0).cloned().collect());
        }
        out.push(pairs.iter().chain(pairs).cloned().collect());
        let flat_wall = pairs.iter().find(|p| p.round.is_none()).map(|p| p.wall);
        let round_pair = pairs.iter().find(|p| p.round.is_some()).cloned();
        for _ in 0..3 {
            let mut odd = pairs.to_vec();
            for p in &mut odd {
                match rng.below(6) {
                    0 => p.round = None,
                    1 => p.faces.swap(0, 1),
                    2 => p.faces = [usize::MAX, p.faces[0]],
                    3 => {
                        if let Some(w) = flat_wall {
                            p.wall = w;
                        }
                    }
                    4 => {
                        if let Some(r) = &round_pair {
                            p.round = r.round.clone();
                            p.wall = r.wall;
                        }
                    }
                    _ => {}
                }
            }
            out.push(odd);
        }
        out
    }

    type JointKey = ([usize; 2], String, Vec<u64>);

    /// The joints, their numbers as bits.
    fn joint_keys(joints: &[Joint]) -> Vec<JointKey> {
        joints
            .iter()
            .map(|j| match &j.kind {
                JointKind::Circle { centre, radius } => {
                    (j.pairs, "circle".to_string(), vec![centre[0].to_bits(), centre[1].to_bits(), centre[2].to_bits(), radius.to_bits()])
                }
                JointKind::Tangent => (j.pairs, "tangent".to_string(), Vec::new()),
                JointKind::Open(why) => (j.pairs, format!("open: {why}"), Vec::new()),
            })
            .collect()
    }

    /// The round ends, their numbers as bits.
    fn end_keys(ends: &[RoundEnd]) -> Vec<(usize, usize, [u64; 3], u64)> {
        ends.iter().map(|x| (x.round, x.flat, x.at.map(f64::to_bits), x.distance.to_bits())).collect()
    }

    /// Runs the old code and the new on `pairs` of `body`, checks they agree bit for bit, and gives
    /// how many times each asked the kernel.
    fn agree(body: &Body, pairs: &[Pair]) -> (usize, usize) {
        let q = Query::new(body.try_record().unwrap());
        OLD_ASKS.set(0);
        let (old_joints, old_ends) = old_round_joints(body, &q, pairs);
        let before = OLD_ASKS.get();
        SMOOTH_ASKS.set(0);
        let (joints, ends) = round_joints(body, &q, pairs);
        let after = SMOOTH_ASKS.get();
        assert_eq!(joint_keys(&joints), joint_keys(&old_joints));
        assert_eq!(format!("{joints:?}"), format!("{old_joints:?}"));
        assert_eq!(end_keys(&ends), end_keys(&old_ends));
        (before, after)
    }

    #[test]
    fn joints_and_round_ends_match_the_old_code_on_every_reading_of_the_pairs() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut parts = vec![tube_on_plate(), tube_on_stepped_plate(Vec2::new(0.0, 0.0)), tube_on_stepped_plate(Vec2::new(60.0, 0.0))];
        parts.extend([leg_bend_leg(), branch_on_tube()]);
        for _ in 0..3 {
            parts.push(random_tubes(&mut rng));
        }
        let (mut circles, mut tangents, mut rounds_meeting) = (0, 0, 0);
        for part in &parts {
            let pairs = analyze(part, &opts(5.0)).unwrap().pairs;
            let q = Query::new(part.try_record().unwrap());
            for j in round_joints(part, &q, &pairs).0 {
                match &j.kind {
                    JointKind::Circle { .. } => circles += 1,
                    JointKind::Tangent => tangents += 1,
                    JointKind::Open(why) if why.contains("two round walls meet") => rounds_meeting += 1,
                    JointKind::Open(_) => {}
                }
            }
            for reading in readings(&pairs, &mut rng) {
                let (before, after) = agree(part, &reading);
                // One ask where the old code asked at all, and none where it did not: the edges
                // asked together are exactly those it asked about.
                assert_eq!(after, usize::from(before > 0), "{before} asks before");
            }
        }
        // Every kind of joint the kernel's answer decides was read.
        assert!(circles > 0 && tangents > 0 && rounds_meeting > 0, "{circles} {tangents} {rounds_meeting}");
    }

    #[test]
    fn nothing_is_asked_where_no_joint_is_read() {
        let part = tube_on_plate();
        assert_eq!(agree(&part, &[]), (0, 0));
        let plate = cuboid([0.0, 0.0, 0.0], [40.0, 30.0, 3.0]);
        let pairs = analyze(&plate, &opts(5.0)).unwrap().pairs;
        assert_eq!(agree(&plate, &pairs), (0, 0));
    }

    #[test]
    fn the_kernel_is_asked_once_for_all_the_edges_of_many_tubes() {
        // Four tubes on a plate: each tube's foot and its bore's mouth under the plate are edges
        // between the plate's flat pair and the tube's round pair. The old code asked for each of
        // them, the body's whole mesh and kernel form taken each time; now once for all.
        let part = grid(2);
        let pairs = analyze(&part, &opts(5.0)).unwrap().pairs;
        let (before, after) = agree(&part, &pairs);
        assert!(before >= 8, "{before}");
        assert_eq!(after, 1);
    }

    #[test]
    #[ignore = "bench: cargo test -p solidcraft-doc --lib midsurface::tests::bench_round_joints_asks -- --ignored --nocapture"]
    fn bench_round_joints_asks() {
        let scenarios: Vec<(&str, Body)> = vec![
            ("tube on plate", tube_on_plate()),
            ("tube on stepped plate", tube_on_stepped_plate(Vec2::new(0.0, 0.0))),
            ("branch on tube", branch_on_tube()),
            ("2 x 2 tubes", grid(2)),
            ("3 x 3 tubes", grid(3)),
            ("4 x 4 tubes", grid(4)),
        ];
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        let mut times = Vec::new();
        for (name, part) in &scenarios {
            let pairs = analyze(part, &opts(5.0)).unwrap().pairs;
            let q = Query::new(part.try_record().unwrap());
            let start = std::time::Instant::now();
            let _ = old_round_joints(part, &q, &pairs);
            let old_time = start.elapsed();
            let start = std::time::Instant::now();
            let _ = round_joints(part, &q, &pairs);
            let new_time = start.elapsed();
            let (before, after) = agree(part, &pairs);
            println!("| {name} (kernel asks) | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
            times.push((name, old_time, new_time));
        }
        println!();
        println!("| Scenario | Before (ms) | After (ms) |");
        println!("|---|---|---|");
        for (name, old_time, new_time) in times {
            println!("| {name} | {:.1} | {:.1} |", old_time.as_secs_f64() * 1e3, new_time.as_secs_f64() * 1e3);
        }
    }

    /// A plate 100 x 100 x 4 with 4 x 4 through holes of radius 3, centred 20 apart from (20, 20).
    fn plate_with_16_holes() -> Body {
        let holes = (0..16_u32).map(|i| Loop2::circle(Vec2::new(20.0 + 20.0 * f64::from(i % 4), 20.0 + 20.0 * f64::from(i / 4)), 3.0)).collect();
        extrude(&Plane::XY, &[Region2 { outer: rect(100.0, 100.0).outer, holes }], 0.0, 4.0).unwrap().pop().unwrap()
    }

    #[test]
    fn the_middles_of_the_openings_get_the_class_each_point_gets_on_its_own() {
        let plate = plate_with_16_holes();
        let mut seed = 29_924_u64;
        let mut unit = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        // Random points in and around the plate (in a hole, in the material, outside), a hole's
        // middle, points on the top face, on a side face and on a hole's wall, a duplicate, and
        // no point at all.
        let mut points: Vec<Option<[f64; 3]>> = (0..40).map(|_| Some([110.0 * unit() - 5.0, 110.0 * unit() - 5.0, 6.0 * unit() - 1.0])).collect();
        points.extend([
            Some([20.0, 20.0, 2.0]),
            Some([30.0, 30.0, 4.0]),
            Some([0.0, 50.0, 2.0]),
            Some([23.0, 20.0, 2.0]),
            Some([20.0, 20.0, 2.0]),
            None,
        ]);
        let airs = Airs::of(&plate, points.clone());
        assert!(airs.batch.is_some(), "the batch answered");
        let answers: Vec<Option<bool>> = (0..points.len()).map(|i| airs.at(i)).collect();
        let one_by_one: Vec<Option<bool>> = points.iter().map(|p| p.and_then(|p| air_at(&plate, p))).collect();
        assert_eq!(answers, one_by_one);
        assert!(answers.contains(&Some(true)) && answers.contains(&Some(false)) && answers.contains(&None), "{answers:?}");
        // A point the kernel refuses fails the batch as a whole: every point is then asked alone,
        // with the same answers.
        points.insert(7, Some([f64::NAN, 50.0, 2.0]));
        let airs = Airs::of(&plate, points.clone());
        assert!(airs.batch.is_none());
        let answers: Vec<Option<bool>> = (0..points.len()).map(|i| airs.at(i)).collect();
        assert_eq!(answers, points.iter().map(|p| p.and_then(|p| air_at(&plate, p))).collect::<Vec<_>>());
        assert_eq!(answers[7], None);
    }

    #[test]
    fn a_plate_with_a_grid_of_holes_classifies_its_openings_in_one_call_and_builds_the_same_sheet() {
        let plate = plate_with_16_holes();
        let run = |one_by_one: bool| {
            AIR_ONE_BY_ONE.with(|s| s.set(one_by_one));
            AIR_ASKS.with(|n| n.set(0));
            let a = analyze(&plate, &opts(5.0)).unwrap();
            let asks = AIR_ASKS.with(std::cell::Cell::get);
            AIR_ONE_BY_ONE.with(|s| s.set(false));
            let built = sheets(&plate, &a.pairs).unwrap();
            (format!("{a:?}"), format!("{built:?}"), asks)
        };
        let (before, before_sheets, asks_before) = run(true);
        let (now, now_sheets, asks_now) = run(false);
        println!("classifications of the 16 openings' middles: {asks_before} before, {asks_now} now");
        assert_eq!(now, before);
        assert_eq!(now_sheets, before_sheets);
        assert!(now.contains("High"), "{now}");
        assert_eq!((asks_before, asks_now), (16, 1));
    }

    /// #24285: a rib `t` thick standing along y (y -50 to 50), its halfway plane through x = 0 on
    /// the floor's top (z = `tf`) leaning `deg` toward +x, x = (z - tf) tan deg; its section is cut
    /// square to the floor, so its foot (on the floor's halfway plane z = tf / 2, inside the
    /// floor) and its top (`slope` up its slope from the floor's top, z = tf + slope cos deg) are
    /// level.
    fn leaning_rib(deg: f64, t: f64, tf: f64, slope: f64) -> Body {
        let a = deg.to_radians();
        let (sin, cos) = (a.det_sin(), a.det_cos());
        let (h, foot, top) = (t / (2.0 * cos), tf / 2.0, tf + slope * cos);
        let x = |z: f64| (z - tf) * sin / cos;
        // The front plane's sketch y runs down: -z.
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        let section = Loop2::polygon(&[p(x(foot) - h, foot), p(x(foot) + h, foot), p(x(top) + h, top), p(x(top) - h, top)]);
        extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap()
    }

    /// The leaning rib on a floor `tf` thick from x = `floor[0]` to `floor[1]`, y -50 to 50: its
    /// ends flush with the floor's.
    fn leaning_tee(deg: f64, t: f64, tf: f64, slope: f64, floor: [f64; 2]) -> Body {
        union(&cuboid([floor[0], -50.0, 0.0], [floor[1], 50.0, tf]), &leaning_rib(deg, t, tf, slope))
    }

    /// Where a leaning tee's rib sheet ends, in closed form: its foot on the floor's halfway plane
    /// (x, z) = (-(tf / 2) tan, tf / 2), its top on its top face (slope sin, tf + slope cos); and
    /// its area, 100 long, (top - foot) / cos up its slope.
    fn leaning_tee_rib(deg: f64, tf: f64, slope: f64) -> ([f64; 2], [f64; 2], f64) {
        let a = deg.to_radians();
        let (sin, cos) = (a.det_sin(), a.det_cos());
        let (foot, top) = ([-(tf / 2.0) * sin / cos, tf / 2.0], [slope * sin, tf + slope * cos]);
        (foot, top, 100.0 * (top[1] - foot[1]) / cos)
    }

    /// `a` with only the pairs `keep` keeps: the pairs chosen, as a caller chooses them.
    fn choosing(a: &Analysis, keep: impl Fn(&Pair) -> bool) -> Analysis {
        let mut chosen = a.clone();
        chosen.pairs.retain(|p| keep(p));
        chosen
    }

    /// The notes saying a joint or a closing face was not made, on any of `built`.
    fn not_made(built: &[Sheet]) -> Vec<&String> {
        built.iter().flat_map(|s| &s.notes).filter(|n| n.contains("was not made") || n.contains("was not moved")).collect()
    }

    /// A leaning tee built from the pairs of `a` (its floor's two pairs and its rib's), checked
    /// against its closed form (the rib `t` thick): the floor's sheets `floor` in all and the rib's to its foot and
    /// top lines, the rib's corners on those lines within `within`, one T on the foot line the
    /// floor's pairs and the rib's are on, and no joint said not made.
    fn assert_leaning_tee(part: &Body, a: &Analysis, [deg, t, tf, slope]: [f64; 4], floor: f64, within: f64) {
        let (foot, top, rib) = leaning_tee_rib(deg, tf, slope);
        let built = sheets(part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{deg}: {built:?}");
        let total = sheet_area(&built);
        assert!((total - (floor + rib)).abs() < (floor + rib) * 1e-9, "{deg}: {total} against {}", floor + rib);
        let ribs: Vec<&Sheet> = built.iter().filter(|s| (s.thickness - t).abs() < 1e-6).collect();
        assert_eq!(ribs.len(), 1, "{deg}: {built:?}");
        for c in &ribs[0].corners {
            let on = |[x, z]: [f64; 2]| {
                (c[0] - x).abs() < within && (c[2] - z).abs() < within && ((c[1] + 50.0).abs() < within || (c[1] - 50.0).abs() < within)
            };
            assert!(on(foot) || on(top), "{deg}: {c:?} is on neither {foot:?} nor {top:?}");
        }
        let listed = flat_joints_as_built(part, a);
        assert_eq!(listed.len(), 1, "{deg}: {listed:?}");
        let (meet, on_it) = made_between(&listed, [foot[0], -50.0, foot[1]], [foot[0], 50.0, foot[1]]);
        assert_eq!((meet, on_it.len()), (WallsMeet::Tee, 3), "{deg}: {listed:?}");
    }

    #[test]
    fn a_square_tee_is_joined_as_before_whichever_way_it_is_turned() {
        // The rib upright: its sheet from the floor's halfway plane z = 2 to its top z = 24, x = 0,
        // corners (0, +-50, 2) and (0, +-50, 24) to rounding; the floor 80 x 100 whole. 10200.
        let part = leaning_tee(0.0, 3.0, 4.0, 20.0, [-40.0, 40.0]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        assert_leaning_tee(&part, &a, [0.0, 3.0, 4.0, 20.0], 8000.0, 1e-12);
        // Turned 37 degrees about (1, 2, 3) and moved: no joint is square in the axes' frame, and
        // the build is the same, 10200, one T and no note.
        let turned = solidcraft_kernel::transform(
            &part,
            Vec3::new(10.0, -20.0, 30.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 2.0, 3.0),
            37.0_f64.to_radians(),
        )
        .unwrap();
        let a = analyze(&turned, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let built = sheets(&turned, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        assert!((sheet_area(&built) - 10200.0).abs() < 10200.0 * 1e-9, "{}", sheet_area(&built));
        let listed = flat_joints_as_built(&turned, &a);
        assert!(listed.len() == 1 && made_count(&listed) == 1, "{listed:?}");
    }

    #[test]
    fn a_leaning_tee_ends_on_the_floors_halfway_plane_at_any_lean() {
        // The rib leaning 15 and 45 degrees either way, and 75 (its faces overlap on less than
        // half of them seen square on, so its pair waits for review; chosen, it is built): its
        // foot on the line its halfway plane meets the floor's in, x = -2 tan, z = 2; its top on
        // its top face, (20 sin, 4 + 20 cos). The floor 80 x 100 whole, both its pairs on the
        // joint. Before #24285 the rib's top stood short by 1.5 tan (its two faces end at the top
        // face 3 tan apart, seen on the halfway plane), and the floor's far pair said not joined.
        for deg in [15.0, -15.0, 45.0, 75.0] {
            let part = leaning_tee(deg, 3.0, 4.0, 20.0, [-40.0, 40.0]);
            let a = choosing(&analyze(&part, &opts(5.0)).unwrap(), |p| p.draft == 0.0 && [3.0, 4.0].iter().any(|t| (p.thickness - t).abs() < 1e-6));
            assert_eq!(a.pairs.len(), 3, "{deg}: {:?}", a.pairs);
            assert_leaning_tee(&part, &a, [deg, 3.0, 4.0, 20.0], 8000.0, 1e-9);
        }
    }

    #[test]
    fn walls_of_different_thickness_and_a_wall_at_five_degrees_to_its_floor_meet_on_their_halfway_planes() {
        // A rib 2 thick leaning 30 degrees on a floor 6 thick: the joint on x = -3 tan 30, z = 3.
        let part = leaning_tee(30.0, 2.0, 6.0, 20.0, [-40.0, 40.0]);
        let a = choosing(&analyze(&part, &opts(7.0)).unwrap(), |p| p.draft == 0.0);
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        assert_leaning_tee(&part, &a, [30.0, 2.0, 6.0, 20.0], 8000.0, 1e-9);
        // A rib 3 thick at 5 degrees to its floor (leaning 85), 60 up its slope, on a floor from
        // x = -60 to 100: the joint on x = -2 tan 85 = -22.86. The wedges between the rib's
        // underside and the floor's top pair as drafted walls; the floor's pairs and the rib's
        // are chosen.
        let part = leaning_tee(85.0, 3.0, 4.0, 60.0, [-60.0, 100.0]);
        let a = choosing(&analyze(&part, &opts(5.0)).unwrap(), |p| p.draft == 0.0 && [3.0, 4.0].iter().any(|t| (p.thickness - t).abs() < 1e-6));
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        assert_leaning_tee(&part, &a, [85.0, 3.0, 4.0, 60.0], 16000.0, 1e-9);
    }

    #[test]
    fn a_near_square_tee_moves_what_lies_off_its_lines_and_keeps_what_lies_on_them() {
        // Leaning 0.001 degrees: the rib's two faces end at its top 3 tan 0.001 = 5.2e-5 apart
        // seen on its halfway plane, its top side 2.6e-5 off its line, past the zone tolerance
        // (1e-5): moved on. 10200.00000003.
        let part = leaning_tee(0.001, 3.0, 4.0, 20.0, [-40.0, 40.0]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_leaning_tee(&part, &a, [0.001, 3.0, 4.0, 20.0], 8000.0, 1e-9);
        // Leaning 0.0001 degrees: the top side 2.6e-6 off its line, within the zone tolerance:
        // left where it is, as the kernel's "already there" (its corners as the faces' overlap
        // has them, not moved). The foot, 2 off, is moved onto the joint.
        let deg = 0.0001_f64;
        let part = leaning_tee(deg, 3.0, 4.0, 20.0, [-40.0, 40.0]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        let (foot, top, _) = leaning_tee_rib(deg, 4.0, 20.0);
        let rib = built.iter().find(|s| (s.thickness - 3.0).abs() < 1e-6).unwrap();
        let off = 1.5 * deg.to_radians().det_tan();
        for c in &rib.corners {
            if c[2] < 3.0 {
                assert!((c[0] - foot[0]).abs() < 1e-9 && (c[2] - foot[1]).abs() < 1e-9, "{c:?}");
            } else {
                // Off the top line by 1.5 tan, along the halfway plane: kept.
                let gap = (c[0] - top[0]).det_hypot(c[2] - top[1]);
                assert!((gap - off).abs() < 1e-9 && gap < 1e-5, "{c:?}: {gap} against {off}");
            }
        }
    }

    #[test]
    fn a_tee_on_a_tilted_floor_ends_on_the_floors_halfway_plane() {
        // A floor 100 x 60 x 4 turned 20 degrees about x, and an upright rib 3 thick on y = 0, its
        // foot on the floor's halfway plane where y = 0, z = 2 / cos 20, its top at z = 20. The
        // floor's sheet 6000 whole, the rib's 100 (20 - 2 / cos 20): 7787.1644455. Before #24285
        // the area was right but the floor's far pair said not joined.
        let floor = solidcraft_kernel::transform(
            &cuboid([-50.0, -30.0, 0.0], [50.0, 30.0, 4.0]),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            20.0_f64.to_radians(),
        )
        .unwrap();
        let z = 2.0 / 20.0_f64.to_radians().det_cos();
        let part = union(&floor, &cuboid([-50.0, -1.5, z], [50.0, 1.5, 20.0]));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        let want = 6000.0 + 100.0 * (20.0 - z);
        assert!((sheet_area(&built) - want).abs() < want * 1e-9, "{} against {want}", sheet_area(&built));
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(made_between(&listed, [-50.0, 0.0, z], [50.0, 0.0, z]).0, WallsMeet::Tee);
    }

    #[test]
    fn crossing_leaning_ribs_meet_on_the_line_their_halfway_planes_meet_in() {
        // Issue #24285: a floor 100 x 100 x 4 and two ribs 3 thick crossing, each leaning 15
        // degrees (one toward +x, standing along y, the other toward +y, along x), their halfway
        // planes through x = 0 and y = 0 on the floor's top, their tops at z = 24. The halfway
        // planes x = tan 15 (z - 4) and y = tan 15 (z - 4) meet on x = y = tan 15 (z - 4): the X
        // from z = 2 to 24. Each rib's halves, cut there: (1100 -+ 198 tan 15) / cos 15 (the
        // crossing line moves 22 tan 15 across the rib from foot to top, 198 = the integral of
        // z - 4 from 2 to 24). With the floor: 10000 + 4400 / cos 15 = 14555.2151938.
        let (tan, cos) = (15.0_f64.to_radians().det_tan(), 15.0_f64.to_radians().det_cos());
        let along_y = leaning_rib(15.0, 3.0, 4.0, 20.0 / cos);
        let along_x =
            solidcraft_kernel::transform(&along_y, Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), FRAC_PI_2).unwrap();
        let part = union(&union(&cuboid([-50.0, -50.0, 0.0], [50.0, 50.0, 4.0]), &along_y), &along_x);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 8, "{:?}", a.pairs);
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        let want = 10000.0 + 4400.0 / cos;
        assert!((sheet_area(&built) - want).abs() < want * 1e-9, "{} against {want}", sheet_area(&built));
        let mut halves: Vec<f64> = built.iter().filter(|s| (s.thickness - 3.0).abs() < 1e-6).map(|s| ms::corners_area(&s.corners).unwrap()).collect();
        halves.sort_by(f64::total_cmp);
        let (short, long) = ((1100.0 - 198.0 * tan) / cos, (1100.0 + 198.0 * tan) / cos);
        assert_eq!(halves.len(), 4, "{halves:?}");
        assert!(halves.iter().zip([short, short, long, long]).all(|(h, w)| (h - w).abs() < 1e-9), "{halves:?} against {short} and {long}");
        let listed = flat_joints_as_built(&part, &a);
        let ribs = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-6);
        let (b, t) = (-2.0 * tan, 20.0 * tan);
        assert_eq!(made_between(&listed, [b, b, 2.0], [t, t, 24.0]), (WallsMeet::Cross, ribs));
        let (meet, on_it) = made_between(&listed, [-50.0, b, 2.0], [50.0, b, 2.0]);
        assert_eq!((meet, on_it.len()), (WallsMeet::Tee, 6), "{listed:?}");
        let (meet, on_it) = made_between(&listed, [b, -50.0, 2.0], [b, 50.0, 2.0]);
        assert_eq!((meet, on_it.len()), (WallsMeet::Tee, 6), "{listed:?}");
        assert_eq!(listed.len(), 3, "{listed:?}");
    }

    /// An L 2 thick bent up at 120 degrees (the floor z 0 to 2, x 0 to 40, and a leg leaning out
    /// from its x = 0 end at 60 degrees from the floor up to z = 30), y -50 to 50, as
    /// `walls_at_a_slant_the_build_joins_are_listed_as_made` has it.
    fn bent_up_plate() -> Body {
        let (sin, cos) = (3.0_f64.sqrt() / 2.0, 0.5);
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        let section = Loop2::polygon(&[
            p(0.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 2.0),
            p((2.0 - 2.0 * cos) / sin, 2.0),
            p((2.0 - 30.0 * cos) / sin, 30.0),
            p(-30.0 * cos / sin, 30.0),
        ]);
        extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap()
    }

    #[test]
    fn an_l_at_120_degrees_with_its_end_cut_at_a_slant_closes_on_its_halfway_planes_and_the_cut() {
        // The halfway planes z = 1 and sin 60 x + cos 60 z = 1 meet on x = 1 / sqrt 3, z = 1. Up
        // the leg's sheet from there, s: z = 1 + s sin 60, to its top z = 30 at s = 29 / sin 60.
        // Square ends: the floor's sheet 100 (40 - 1 / sqrt 3), the leg's 100 x 29 / sin 60.
        let (sin60, tan30, x) = (3.0_f64.sqrt() / 2.0, 1.0 / 3.0_f64.sqrt(), 1.0 / 3.0_f64.sqrt());
        let top = 29.0 / sin60;
        let part = bent_up_plate();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let built = sheets(&part, &a.pairs).unwrap();
        let want = 100.0 * (40.0 - x) + 100.0 * top;
        assert!((sheet_area(&built) - want).abs() < want * 1e-9, "{} against {want}", sheet_area(&built));
        // Its y = 50 end cut at 30 degrees from upright, y = 45 - tan 30 z: neither halfway plane
        // is square to the cut, so each sheet's end moves onto the line it meets the cut in. The
        // floor's to y = 45 - tan 30 (z = 1): (40 - 1 / sqrt 3)(95 - tan 30). The leg's to
        // y = 45 - tan 30 (1 + s sin 60) = 45 - tan 30 - s / 2: (95 - tan 30) top - top^2 / 4.
        let slab = solidcraft_kernel::transform(
            &cuboid([-100.0, 45.0, -100.0], [100.0, 200.0, 200.0]),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 45.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            30.0_f64.to_radians(),
        )
        .unwrap();
        let part = cut(&part, &slab);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        let (floor, leg) = ((40.0 - x) * (95.0 - tan30), (95.0 - tan30) * top - top * top / 4.0);
        assert!((sheet_area(&built) - (floor + leg)).abs() < (floor + leg) * 1e-9, "{} against {}", sheet_area(&built), floor + leg);
        // Both sheets end on the corner line at the same point, on the cut.
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(made_between(&listed, [x, -50.0, 1.0], [x, 45.0 - tan30, 1.0]), (WallsMeet::Corner, vec![0, 1]));
    }

    #[test]
    fn a_square_rib_with_a_bevelled_top_ends_where_its_halfway_plane_meets_the_bevel() {
        // An upright rib 3 thick whose top is cut at 30 degrees across it (z = 24 + x tan 30): its
        // halfway plane x = 0 meets the bevel on z = 24. The faces end at 24 -+ 1.5 tan 30; the
        // sheet ends on z = 24, not on the lower (before #24285: 86.6 short). 8000 + 2200.
        let g = 30.0_f64.to_radians().det_tan();
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        let section = Loop2::polygon(&[p(-1.5, 2.0), p(1.5, 2.0), p(1.5, 24.0 + 1.5 * g), p(-1.5, 24.0 - 1.5 * g)]);
        let rib = extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap();
        let part = union(&cuboid([-40.0, -50.0, 0.0], [40.0, 50.0, 4.0]), &rib);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        assert!((sheet_area(&built) - 10200.0).abs() < 10200.0 * 1e-9, "{}", sheet_area(&built));
        let rib = built.iter().find(|s| (s.thickness - 3.0).abs() < 1e-6).unwrap();
        assert!(rib.corners.iter().all(|c| c[0].abs() < 1e-9 && ((c[2] - 2.0).abs() < 1e-9 || (c[2] - 24.0).abs() < 1e-9)), "{rib:?}");
    }

    #[test]
    fn a_one_sided_drafted_rib_ends_on_the_floor_and_its_top() {
        // A rib with one face upright (x = -1.5) and the other drafted 3 degrees in (x = 1.5 -
        // tan 3 (z - 4)): its sheet on the bisector, which leans 1.5 degrees, from the floor's
        // halfway plane z = 2 to its top z = 24: 100 x 22 / cos 1.5. Before #24285 its top and
        // foot stood off those lines (2.6 short in all) and the floor's far pair said not joined.
        let d = 3.0_f64.to_radians().det_tan();
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        let section = Loop2::polygon(&[p(-1.5, 2.0), p(1.5 + 2.0 * d, 2.0), p(1.5 - 20.0 * d, 24.0), p(-1.5, 24.0)]);
        let rib = extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap();
        let part = union(&cuboid([-40.0, -50.0, 0.0], [40.0, 50.0, 4.0]), &rib);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        let want = 8000.0 + 2200.0 / 1.5_f64.to_radians().det_cos();
        assert!((sheet_area(&built) - want).abs() < want * 1e-9, "{} against {want}", sheet_area(&built));
        let rib = built.iter().find(|s| s.thickness < 3.5 && s.thickness > 2.0).unwrap();
        assert!(rib.corners.iter().all(|c| (c[2] - 2.0).abs() < 1e-9 || (c[2] - 24.0).abs() < 1e-9), "{rib:?}");
    }

    #[test]
    fn walls_meeting_at_a_slight_kink_keep_their_edges_and_say_so() {
        // A plate 2 thick from x = 0 to 40, bent up 0.3 degrees on to x = 80 (its second part's
        // faces 0.3 degrees from the first's): their halfway planes are within the angular
        // tolerance (0.5 degrees) of one plane, so they meet in no joint line. Each sheet keeps
        // its own edge and says so; nothing else changes.
        let (tan, cos) = (0.3_f64.to_radians().det_tan(), 0.3_f64.to_radians().det_cos());
        let kink = 40.0 - (2.0 / cos - 2.0) / tan;
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        let section = Loop2::polygon(&[p(0.0, 0.0), p(40.0, 0.0), p(80.0, 40.0 * tan), p(80.0, 40.0 * tan + 2.0 / cos), p(kink, 2.0), p(0.0, 2.0)]);
        let part = extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap();
        // Each part's own faces pair (high); the analysis also pairs one part's face with the
        // other's across the kink (review, partial): the two chosen are the parts'.
        let a = choosing(&analyze(&part, &opts(5.0)).unwrap(), |p| p.confidence == Confidence::High);
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        let built = sheets(&part, &a.pairs).unwrap();
        for (mine, theirs) in [(0, 1), (1, 0)] {
            let note = format!("it meets the sheet of faces {:?} at 0.300 degrees, within the angular tolerance of one plane", a.pairs[theirs].faces);
            assert!(built.iter().any(|s| s.faces == a.pairs[mine].faces && s.notes.iter().any(|n| n.starts_with(&note))), "{built:?}");
        }
        assert!(not_made(&built).is_empty(), "{built:?}");
        // The survey lists the two walls not joined, once, with the angle.
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].pairs, vec![0, 1]);
        assert!(matches!(&listed[0].kind, FlatJointKind::Open(why) if *why == kink_why(0.3) && why.contains("(0.300 degrees)")), "{listed:?}");
        // The feature's warning says it, for each sheet.
        let said = report_chosen(&a, &a.pairs, &built);
        for (mine, theirs) in [(0, 1), (1, 0)] {
            let line =
                format!("the sheet of faces {:?}: it meets the sheet of faces {:?} at 0.300 degrees", a.pairs[mine].faces, a.pairs[theirs].faces);
            assert_eq!(said.iter().filter(|n| n.starts_with(&line)).count(), 1, "{said:?}");
        }
    }

    #[test]
    fn a_side_beside_one_closed_up_is_left_whole_and_said_why() {
        // A sheet 40 x 20 whose left side (corner 3 to 4) an earlier joint closed up: moving its
        // top side (corner 2 to 3) onto y = 25 would slide corner 3 along a side with no length.
        // Not moved: the corners are as they were, every one, and the reason is the kernel's.
        let corners = vec![[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 20.0, 0.0], [0.0, 20.0, 0.0], [0.0, 20.0, 0.0]];
        let mut sheet = Sheet {
            body: None,
            faces: [0, 1],
            thickness: 1.0,
            corners: corners.clone(),
            outline: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]),
            curved: false,
            rounded: false,
            sides: None,
            collapsed: false,
            stood: false,
            earlier: None,
            asked: Asked::default(),
            normal: [0.0, 0.0, 1.0],
            frame: Plane::XY,
            holes: vec![],
            notes: vec![],
            bridged_joints: vec![],
        };
        let line = Line { point: [0.0, 25.0, 0.0], direction: [1.0, 0.0, 0.0] };
        let got = join_side(&mut sheet, &corners, 2, (&line, Target::Joint), 1e-4, true).unwrap();
        assert!(matches!(got, Side::Kept(why) if why == CLOSED_UP));
        assert_eq!(sheet.corners, corners);
        // The bottom side onto y = -5 moves: its neighbours have length.
        assert!(matches!(
            join_side(&mut sheet, &corners, 0, (&Line { point: [0.0, -5.0, 0.0], direction: [1.0, 0.0, 0.0] }, Target::Joint), 1e-4, true).unwrap(),
            Side::Moved
        ));
        assert_eq!(sheet.corners[0], [0.0, -5.0, 0.0]);
        assert_eq!(sheet.corners[1], [40.0, -5.0, 0.0]);
        assert_eq!(sheet.corners[2..], corners[2..]);
        // A face closing the wall that the side was not moved onto says why, in the feature's
        // warning too.
        sheet.notes.push(rim_note(7, CLOSED_UP));
        let said = report_chosen(&Analysis::default(), &[], std::slice::from_ref(&sheet));
        let line = format!("the sheet of faces [0, 1]: its edge where face 7 closes the wall was not moved onto that face: {CLOSED_UP}");
        assert!(said.contains(&line), "{said:?}");
    }

    #[test]
    fn an_edge_beside_a_rounded_corner_is_left_and_the_others_move() {
        // A 40 x 20 sheet, its two top corners rounded with radius 5. Its bottom onto y = -2 moves,
        // and the outline is the rounded one 22 high: 40 x 22 - 2 (25 - 25 pi / 4) = 830 + 12.5 pi.
        // Its top, between the two rounds, stays, and the note says why.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let arc = |x: f64, start: f64| Seg2::Arc { center: p(x, 15.0), radius: 5.0, start, sweep: FRAC_PI_2 };
        let sheet = |segs: Vec<Seg2>| Sheet {
            body: None,
            faces: [0, 1],
            thickness: 1.0,
            corners: segs.iter().map(|s| [s.start().x, s.start().y, 0.0]).collect(),
            outline: Loop2 { segs },
            curved: true,
            rounded: false,
            sides: None,
            collapsed: false,
            stood: false,
            earlier: None,
            asked: Asked::default(),
            normal: [0.0, 0.0, 1.0],
            frame: Plane::XY,
            holes: vec![],
            notes: vec![],
            bridged_joints: vec![],
        };
        let mut plate = sheet(vec![
            Seg2::Line { a: p(0.0, 0.0), b: p(40.0, 0.0) },
            Seg2::Line { a: p(40.0, 0.0), b: p(40.0, 15.0) },
            arc(35.0, 0.0),
            Seg2::Line { a: p(35.0, 20.0), b: p(5.0, 20.0) },
            arc(5.0, FRAC_PI_2),
            Seg2::Line { a: p(0.0, 15.0), b: p(0.0, 0.0) },
        ]);
        let before = plate.corners.clone();
        assert_eq!(joined_outline(&plate).unwrap(), None);
        let level = |y: f64| Line { point: [0.0, y, 0.0], direction: [1.0, 0.0, 0.0] };
        assert!(matches!(join_side(&mut plate, &before, 0, (&level(-2.0), Target::Joint), 1e-4, false).unwrap(), Side::Moved));
        let top = join_side(&mut plate, &before, 3, (&level(25.0), Target::Joint), 1e-4, true).unwrap();
        assert!(matches!(top, Side::Kept(why) if why == CURVED_BESIDE));
        let outer = joined_outline(&plate).unwrap().unwrap();
        assert_eq!((outer.segs[2], outer.segs[4]), (plate.outline.segs[2], plate.outline.segs[4]));
        let area = Region2 { outer, holes: vec![] }.area();
        assert!((area - (830.0 + 12.5 * PI)).abs() < 1e-9, "{area}");
        // A half disc has one straight edge, and its curve is on both sides of it: left as it is.
        // The edge is found on its own line, the curve on none.
        let mut half =
            sheet(vec![Seg2::Line { a: p(-5.0, 0.0), b: p(5.0, 0.0) }, Seg2::Arc { center: p(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI }]);
        let before = half.corners.clone();
        assert_eq!(straight_sides_on(&half, &level(0.0)).unwrap(), vec![0]);
        assert!(straight_sides_on(&half, &level(5.0)).unwrap().is_empty());
        let foot = join_side(&mut half, &before, 0, (&level(-2.0), Target::Joint), 1e-4, false).unwrap();
        assert!(matches!(foot, Side::Kept(why) if why == CURVED_BESIDE));
    }

    #[test]
    fn only_a_sheet_a_joint_moved_is_absorbed() {
        // A sheet moved down to a sliver 1e-3 by 1e-3 (area 1e-6, below a matching of 2 squared,
        // as on a body about 20,000 across): absorbed when a joint moved it, kept when only the
        // face closing its wall did (no wall holds it). One not moved at all is kept either way.
        let before = vec![[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 20.0, 0.0], [0.0, 20.0, 0.0]];
        let sliver = vec![[0.0, 0.0, 0.0], [1e-3, 0.0, 0.0], [1e-3, 1e-3, 0.0], [0.0, 1e-3, 0.0]];
        let sheet = |corners: Vec<[f64; 3]>| Sheet {
            body: None,
            faces: [0, 1],
            thickness: 1.0,
            corners,
            outline: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]),
            curved: false,
            rounded: false,
            sides: None,
            collapsed: false,
            stood: false,
            earlier: None,
            asked: Asked::default(),
            normal: [0.0, 0.0, 1.0],
            frame: Plane::XY,
            holes: vec![],
            notes: vec![],
            bridged_joints: vec![],
        };
        assert!(absorbed(&sheet(sliver.clone()), &before, true, 2.0).unwrap());
        assert!(!absorbed(&sheet(sliver), &before, false, 2.0).unwrap());
        assert!(!absorbed(&sheet(before.clone()), &before, true, 2.0).unwrap());
    }

    #[test]
    fn a_joint_through_a_notch_in_the_sheet_keeps_its_edge_and_says_why() {
        // A 10 x 10 sheet notched from its top down to y = 3 between x = 3 and 7: its bottom onto
        // y = 5 would cross the notch's side at (7, 5). Kept, the sheet as it was; onto y = 2 it
        // moves.
        let corners = vec![
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [7.0, 10.0, 0.0],
            [7.0, 3.0, 0.0],
            [3.0, 3.0, 0.0],
            [3.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ];
        let mut sheet = Sheet {
            body: None,
            faces: [0, 1],
            thickness: 1.0,
            corners: corners.clone(),
            outline: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            curved: false,
            rounded: false,
            sides: None,
            collapsed: false,
            stood: false,
            earlier: None,
            asked: Asked::default(),
            normal: [0.0, 0.0, 1.0],
            frame: Plane::XY,
            holes: vec![],
            notes: vec![],
            bridged_joints: vec![],
        };
        let at = |y: f64| Line { point: [0.0, y, 0.0], direction: [1.0, 0.0, 0.0] };
        let got = join_side(&mut sheet, &corners, 0, (&at(5.0), Target::Joint), 1e-4, false).unwrap();
        assert!(matches!(got, Side::Kept(why) if why == CROSSES));
        assert_eq!(sheet.corners, corners);
        assert!(matches!(join_side(&mut sheet, &corners, 0, (&at(2.0), Target::Joint), 1e-4, false).unwrap(), Side::Moved));
        assert_eq!(sheet.corners[..2], [[0.0, 2.0, 0.0], [10.0, 2.0, 0.0]]);
    }

    /// #38813: a floor's edge beside a wall 3 thick (y = 0 to 3) that is 6 thick from x = 10 to 20
    /// (y = 0 to 6). Its halfway planes are y = 1.5 and y = 3, where the thin lengths' edges lie. The
    /// edge along the thick length moved before the last thin one leaves the step at x = 20 no
    /// length; moved again with that one first, each edge ends on its own line.
    #[test]
    fn a_side_beside_a_step_another_move_closed_up_is_moved_first() {
        let before: Vec<[f64; 3]> = [(0.0, 3.0), (10.0, 3.0), (10.0, 6.0), (20.0, 6.0), (20.0, 3.0), (30.0, 3.0), (30.0, 30.0), (0.0, 30.0)]
            .map(|(x, y)| [x, y, 0.0])
            .to_vec();
        let mut sheet = Sheet {
            body: None,
            faces: [0, 1],
            thickness: 1.0,
            corners: before.clone(),
            outline: Loop2::polygon(&before.iter().map(|c| Vec2::new(c[0], c[1])).collect::<Vec<_>>()),
            curved: false,
            rounded: false,
            sides: None,
            collapsed: false,
            stood: false,
            earlier: None,
            asked: Asked::default(),
            normal: [0.0, 0.0, 1.0],
            frame: Plane::XY,
            holes: vec![],
            notes: vec![],
            bridged_joints: Vec::new(),
        };
        let at = |y: f64| Line { point: [0.0, y, 0.0], direction: [1.0, 0.0, 0.0] };
        let mut moves = Moves::new();
        for (k, y) in [(0, 1.5), (2, 3.0)] {
            assert!(matches!(join_side(&mut sheet, &before, k, (&at(y), Target::Joint), 1e-4, false).unwrap(), Side::Moved));
            moves.push((k, at(y), Target::Joint));
        }
        let stuck = sheet.corners.clone();
        assert!(matches!(join_side(&mut sheet, &before, 4, (&at(1.5), Target::Joint), 1e-4, false).unwrap(), Side::Kept(CLOSED_UP)));
        // A side that is on another line already is not taken off it.
        assert!(matches!(join_side_first(&mut sheet, &before, 2, (&at(1.5), Target::Joint), 1e-4, &mut moves).unwrap(), Side::Kept(CLOSED_UP)));
        // One the kernel never makes (across the sheet's direction) changes nothing.
        let across = Line { point: [25.0, 0.0, 0.0], direction: [0.0, 1.0, 0.0] };
        assert!(matches!(join_side_first(&mut sheet, &before, 4, (&across, Target::Joint), 1e-4, &mut moves).unwrap(), Side::Kept(CLOSED_UP)));
        assert_eq!((&sheet.corners, moves.len()), (&stuck, 2));
        assert!(matches!(join_side_first(&mut sheet, &before, 4, (&at(1.5), Target::Joint), 1e-4, &mut moves).unwrap(), Side::Moved));
        assert_eq!(moves.len(), 3);
        // 30 x 30 = 900, less 1.5 along the thin lengths' 20 and 3 along the thick one's 10.
        assert!((area(&sheet.corners) - 840.0).abs() < 1e-9, "{:?}", sheet.corners);
        let ys: Vec<f64> = sheet.corners.iter().map(|c| c[1]).collect();
        assert_eq!(ys, [1.5, 1.5, 3.0, 3.0, 1.5, 1.5, 30.0, 30.0]);
    }

    #[test]
    fn a_joint_whose_side_a_move_beside_it_closes_up_is_not_made() {
        // A sheet with corners (0, 0), (10, 0), (10, 10), (-10, 10) (pair 0). Its bottom side
        // onto y = 2 (its joint with pair 1): the slanted left side y = -x meets y = 2 at
        // (-2, 2), so the bottom runs from (-2, 2) to (10, 2). Its right side then onto x = -2:
        // the bottom's moved corner slides along y = 2 to (-2, 2), onto its other corner, and the
        // bottom closes up to a point. The triangle (-2, 2), (-2, 10), (-10, 10) left has area
        // 8 · 8 / 2 = 32, so the sheet stands, but it meets pair 1's line at a point only: that
        // joint is not made, and says why. Onto x = 5 instead the bottom keeps 7 of its length on
        // y = 2, and the joint stays made.
        let corners = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]];
        // Corners met again on a slanted side round in their last bits.
        let close = |got: &[[f64; 3]], want: &[[f64; 3]]| {
            got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-12))
        };
        let start = |right: f64| {
            let mut sheet = Sheet {
                body: None,
                faces: [0, 1],
                thickness: 1.0,
                corners: corners.clone(),
                outline: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0)]),
                curved: false,
                rounded: false,
                sides: None,
                collapsed: false,
                stood: false,
                earlier: None,
                asked: Asked::default(),
                normal: [0.0, 0.0, 1.0],
                frame: Plane::XY,
                holes: vec![],
                notes: vec![],
                bridged_joints: vec![],
            };
            let bottom = Line { point: [0.0, 2.0, 0.0], direction: [1.0, 0.0, 0.0] };
            let mut out = FlatJoining::default();
            let mut placed: Placed = HashMap::new();
            assert!(matches!(join_side(&mut sheet, &corners, 0, (&bottom, Target::Joint), 1e-4, false).unwrap(), Side::Moved));
            assert!(close(&sheet.corners[..2], &[[-2.0, 2.0, 0.0], [10.0, 2.0, 0.0]]), "{:?}", sheet.corners);
            moved_off(&mut placed, &sheet, 0, 0, &mut out).unwrap();
            placed.entry((0, 0)).or_default().push((bottom, (0, 1)));
            out.meets.push((0, 1, true));
            let side = Line { point: [right, 0.0, 0.0], direction: [0.0, 1.0, 0.0] };
            assert!(matches!(join_side(&mut sheet, &corners, 1, (&side, Target::Joint), 1e-4, true).unwrap(), Side::Moved));
            moved_off(&mut placed, &sheet, 0, 1, &mut out).unwrap();
            (sheet, out)
        };
        let (closed, out) = start(-2.0);
        assert!(close(&closed.corners, &[[-2.0, 2.0, 0.0], [-2.0, 2.0, 0.0], [-2.0, 10.0, 0.0], [-10.0, 10.0, 0.0]]), "{:?}", closed.corners);
        assert!((ms::corners_area(&closed.corners).unwrap() - 32.0).abs() < 1e-9);
        assert_eq!(out.meets, [(0, 1, false)]);
        assert_eq!(out.kept, [(0, 1, CLOSED_BESIDE)]);
        let (open, out) = start(5.0);
        assert!(close(&open.corners[..2], &[[-2.0, 2.0, 0.0], [5.0, 2.0, 0.0]]), "{:?}", open.corners);
        assert_eq!(out.meets, [(0, 1, true)]);
        assert!(out.kept.is_empty());
    }

    #[test]
    fn a_tube_through_a_tilted_floor_still_says_its_joint_is_not_made() {
        // A tube of radii 8 and 10 standing upright through a floor 4 thick turned 20 degrees
        // about x: the floor's halfway plane crosses the tube's axis at a slant, so the joint is
        // an ellipse on the halfway cylinder. Round joints are not this change's: the analysis
        // still lists it not joined, says why, and the build still makes the sheets.
        let floor = solidcraft_kernel::transform(
            &cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, 4.0]),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            20.0_f64.to_radians(),
        )
        .unwrap();
        let part = cut(&union(&floor, &tube(8.0, 10.0, -20.0, 40.0)), &disc(8.0, -21.0, 41.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert!(a.pairs.iter().any(Pair::is_round), "{:?}", a.pairs);
        let ellipse =
            a.joints.iter().filter(|j| matches!(&j.kind, JointKind::Open(why) if why.contains("(the joint is an ellipse): not joined yet"))).count();
        assert!(ellipse > 0, "{:?}", a.joints);
        assert!(sheets(&part, &a.pairs).is_ok());
    }

    #[test]
    fn a_walls_stretch_reaches_to_the_top_of_an_arc_past_its_ends() {
        // A 10 x 5 outline whose end at x = 10 is a half circle of radius 2.5 about (10, 2.5): it
        // runs to x = 12.5, though no corner is past x = 10.
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let arc = Seg2::Arc { center: Vec2::new(10.0, 2.5), radius: 2.5, start: -FRAC_PI_2, sweep: PI };
        let segs = vec![line((0.0, 0.0), (10.0, 0.0)), arc, line((10.0, 5.0), (0.0, 5.0)), line((0.0, 5.0), (0.0, 0.0))];
        let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        let points = outline_in_space(&frame_of(&Plane::XY), &region, 1e-4).unwrap();
        let [lo, hi] = span_on_line(&points, [0.0; 3], [1.0, 0.0, 0.0]).unwrap();
        assert!(lo.abs() < 1e-9 && (hi - 12.5).abs() < 2e-4, "{lo} {hi}");
    }

    /// The number of holes the notes of `sheet` say were filled over, as asked.
    fn filled_over(sheet: &Sheet) -> Vec<&str> {
        sheet.notes.iter().filter_map(|n| n.strip_suffix(" holes were filled over, as asked")).collect()
    }

    /// A wall 4 thick and 20 high on y = 30 from x = -10 to 70, over two slots in a plate 90 x 90 x 4: 10 x
    /// 10 (14.1 across) at x = 20 and 10 x 20 (22.4 across) at x = 40. Its foot leads in from the plate's
    /// end to both, and they are holes of the plate's sheet, kept or filled as any hole is. The plate
    /// is 8100 less the slots kept; the wall is 80 x 20, and 2 more over the 50 of the plate under it,
    /// which filling a slot does not change. Sewn into one body, and a body per sheet.
    #[test]
    fn a_slot_under_a_wall_is_kept_or_filled_as_every_hole_is() {
        let plate = cuboid([0.0; 3], [90.0, 90.0, 4.0]);
        let plate = cut(&cut(&plate, &cuboid([20.0, 25.0, -1.0], [30.0, 35.0, 5.0])), &cuboid([40.0, 20.0, -1.0], [50.0, 40.0, 5.0]));
        let part = union(&plate, &cuboid([-10.0, 28.0, 4.0], [70.0, 32.0, 24.0]));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let pairs = confident(&a);
        let wall = 80.0 * 20.0 + 50.0 * 2.0;
        for (carry_holes, suppress_holes_below, slots, filled) in
            [(true, 0.0, 300.0, 0), (true, 14.0, 300.0, 0), (true, 15.0, 200.0, 1), (true, 23.0, 0.0, 2), (false, 0.0, 0.0, 2)]
        {
            let build = Build { carry_holes, suppress_holes_below };
            for sew in [true, false] {
                let (sheets, bodies) = sheets_and_bodies(&part, &pairs, &build, sew, false).unwrap();
                let (bodies, _) = bodies.unwrap();
                assert_eq!(bodies.len(), if sew { 1 } else { 2 }, "{build:?}");
                let area: f64 = bodies.iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum();
                assert!((area - (8100.0 - slots + wall)).abs() < 1e-6, "{build:?}, sewn {sew}: {area}");
                let said: Vec<&str> = sheets.iter().flat_map(filled_over).collect();
                let want: Vec<String> = (filled > 0).then(|| filled.to_string()).into_iter().collect();
                assert_eq!(said, want, "{build:?}, sewn {sew}");
                assert!(not_made(&sheets).is_empty(), "{build:?}, sewn {sew}: {sheets:?}");
            }
        }
    }

    /// A sheet 60 x 20 in two pieces, cut at x = 40: a slit leads in from x = 0 to a slot 10 x 4 (10.8
    /// across) in the first, and a notch 2 x 2 in each at the cut makes a hole 4 x 2 (4.5 across) of
    /// the two. Made one sheet, both are kept or filled as every hole is, with one note for them all.
    #[test]
    fn the_holes_of_pieces_made_one_sheet_are_kept_or_filled_as_every_hole_is() {
        for (carry_holes, suppress_holes_below, want, filled) in
            [(true, 0.0, 1152.0, 0), (true, 4.0, 1152.0, 0), (true, 5.0, 1160.0, 1), (true, 11.0, 1200.0, 2), (false, 0.0, 1200.0, 2)]
        {
            let build = Build { carry_holes, suppress_holes_below };
            let sheet = |corners: &[[f64; 2]]| Sheet {
                asked: Asked { build, tol: 1e-6, filled: 0 },
                ..sheet_through(corners.iter().map(|[x, y]| [*x, *y, 0.0]).collect(), Plane::XY)
            };
            let slot = [[0.0, 10.0], [10.0, 10.0], [10.0, 12.0], [20.0, 12.0], [20.0, 8.0], [10.0, 8.0], [10.0, 10.0], [0.0, 10.0]];
            let mut left = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [38.0, 5.0], [38.0, 7.0], [40.0, 7.0], [40.0, 20.0], [0.0, 20.0]];
            left.extend(slot);
            let right = [[40.0, 0.0], [60.0, 0.0], [60.0, 20.0], [40.0, 20.0], [40.0, 7.0], [42.0, 7.0], [42.0, 5.0], [40.0, 5.0]];
            let mut built = vec![(0, sheet(&left)), (0, sheet(&right))];
            assert!(merge_pieces(&mut built, std::iter::once(0..2).collect()).unwrap().is_empty(), "{build:?}");
            let [(_, one)] = built.as_slice() else { panic!("{build:?}: {built:?}") };
            assert_eq!(one.holes.len(), 2 - filled, "{build:?}: {one:?}");
            let area = sheet_area(std::slice::from_ref(one));
            assert!((area - want).abs() < 1e-6, "{build:?}: {area}");
            let said: Vec<String> = (filled > 0).then(|| filled.to_string()).into_iter().collect();
            assert_eq!(filled_over(one), said, "{build:?}");
        }
    }

    /// A flat sheet through `corners`, in the plane of `frame`.
    fn sheet_through(corners: Vec<[f64; 3]>, frame: Plane) -> Sheet {
        Sheet {
            body: None,
            faces: [0, 1],
            thickness: 1.0,
            corners,
            outline: Loop2::default(),
            curved: false,
            rounded: false,
            sides: None,
            collapsed: false,
            stood: false,
            earlier: None,
            asked: Asked::default(),
            normal: array(frame.x.cross(frame.y)),
            frame,
            holes: Vec::new(),
            notes: Vec::new(),
            bridged_joints: Vec::new(),
        }
    }

    /// A plate's halves either side of y = 30 and a wall on that line, the near half with a corner at x =
    /// 45 in its straight side: the sewing parts the edges of all three there, and chooses at each of
    /// the two which sheets it joins. The halves are sewn to each other at both, in every order the
    /// three come in, and nothing is said to be left open.
    #[test]
    fn a_corner_in_a_straight_side_does_not_part_the_joint_of_two_halves() {
        let level = Plane { origin: Vec3::new(0.0, 0.0, 2.0), ..Plane::XY };
        let upright = Plane { origin: Vec3::new(0.0, 30.0, 0.0), x: Vec3::X, y: Vec3::new(0.0, 0.0, 1.0) };
        let near = sheet_through(vec![[0.0, 0.0, 2.0], [90.0, 0.0, 2.0], [90.0, 30.0, 2.0], [45.0, 30.0, 2.0], [0.0, 30.0, 2.0]], level);
        let far = sheet_through(vec![[0.0, 30.0, 2.0], [90.0, 30.0, 2.0], [90.0, 90.0, 2.0], [0.0, 90.0, 2.0]], level);
        let wall = sheet_through(vec![[0.0, 30.0, 2.0], [90.0, 30.0, 2.0], [90.0, 30.0, 24.0], [0.0, 30.0, 24.0]], upright);
        let wall = Sheet { stood: true, ..wall };
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let three = order.map(|i| [&near, &far, &wall][i].clone());
            let Sewn { bodies, open, .. } = bodies_and_patches(&three, Some(Sew::InOrder)).unwrap();
            assert!(open.is_empty(), "{order:?}: {open:?}");
            let [body] = bodies.as_slice() else { panic!("{order:?}: {} bodies", bodies.len()) };
            let q = &Query::of(body);
            let ends = |e: usize| {
                let [t0, t1] = q.edge_interval(e).unwrap();
                [q.edge_at(e, t0).unwrap().0, q.edge_at(e, t1).unwrap().0]
            };
            let of = |f: usize| (0..body.edge_count()).filter(move |e| q.edge_faces(*e).contains(&f));
            let shared: Vec<usize> = (0..body.edge_count()).filter(|e| q.edge_faces(*e).len() == 2).collect();
            assert_eq!(shared.len(), 2, "{order:?}");
            for e in shared {
                for f in q.edge_faces(e) {
                    assert!(of(f).all(|e| ends(e).iter().all(|p| (p.z - 2.0).abs() < 1e-9)), "{order:?}: edge {e}");
                }
            }
        }
    }

    /// The plate's halves with a slot in each, and the wall over both cut in two by a hole across its whole
    /// height: `90 x 30` less `10 x 10` and `5 x 10`, `90 x 60` less `6 x 10`, and the wall's `90 x 20` less
    /// `5 x 20`. The wall's longer part ends with the one half alone at x 10 to 20 and with the other alone
    /// at x 30 to 36: joined at both, the three would turn over. The halves are sewn to each other and the
    /// wall at the longer of the two, and the other is said to be open, in every order they come in.
    #[test]
    fn a_wall_its_hole_cuts_in_two_is_joined_in_part_and_says_so() {
        let level = Plane { origin: Vec3::new(0.0, 0.0, 2.0), ..Plane::XY };
        let upright = Plane { origin: Vec3::new(0.0, 30.0, 0.0), x: Vec3::X, y: Vec3::new(0.0, 0.0, 1.0) };
        let flat = |c: &[[f64; 2]]| c.iter().map(|[x, y]| [*x, *y, 2.0]).collect::<Vec<_>>();
        let slot = |x0: f64, x1: f64, to: f64| [[x0, 30.0], [x0, to], [x1, to], [x1, 30.0]];
        let near = [&[[0.0, 0.0], [0.0, 30.0]][..], &slot(10.0, 20.0, 20.0), &slot(75.0, 80.0, 20.0), &[[90.0, 30.0], [90.0, 0.0]]].concat();
        let far = [&[[0.0, 90.0], [0.0, 30.0]][..], &slot(30.0, 36.0, 40.0), &[[90.0, 30.0], [90.0, 90.0]]].concat();
        let near = Sheet { faces: [0, 1], ..sheet_through(flat(&near), level) };
        let far = Sheet { faces: [2, 3], ..sheet_through(flat(&far), level) };
        let wall = sheet_through(vec![[0.0, 30.0, 2.0], [90.0, 30.0, 2.0], [90.0, 30.0, 22.0], [0.0, 30.0, 22.0]], upright);
        let across = Loop2::polygon(&[[60.0, 0.0], [60.0, 24.0], [65.0, 24.0], [65.0, 0.0]].map(|[x, z]| Vec2::new(x, z)));
        let wall = Sheet { faces: [4, 5], stood: true, holes: vec![across], ..wall };
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let three = order.map(|i| [&near, &far, &wall][i].clone());
            for sew in [Sew::InOrder, Sew::OneWay] {
                let Sewn { bodies, patches, open } = bodies_and_patches(&three, Some(sew)).unwrap();
                let [body] = bodies.as_slice() else { panic!("{order:?}: {} bodies", bodies.len()) };
                assert_eq!((patches.len(), body.face_count(), body.shell_count()), (4, 4, 1), "{order:?}");
                let area = solidcraft_kernel::measure(body).unwrap().area;
                assert!((area - (2550.0 + 5340.0 + 1700.0)).abs() < 1e-6, "{order:?}: {area}");
                let [(on, note)] = open.as_slice() else { panic!("{order:?}: {open:?}") };
                assert_eq!(three[*on].faces, wall.faces, "{order:?}: {note}");
                assert_eq!(*note, format!("a joint with the sheet of faces {:?} {MADE_IN_PART}", near.faces), "{order:?}");
                let q = &Query::of(body);
                let shared = |e: &usize| q.edge_faces(*e).len() == 2;
                let long = |e: usize| {
                    let [t0, t1] = q.edge_interval(e).unwrap();
                    q.edge_at(e, t0).unwrap().0.dist(q.edge_at(e, t1).unwrap().0)
                };
                // The halves at 0..10, 20..30, 36..75 and 80..90, the wall at 10..20 and at 75..80.
                let sewn: f64 = (0..body.edge_count()).filter(shared).map(long).sum();
                assert!((sewn - (69.0 + 10.0 + 5.0)).abs() < 1e-6, "{order:?}: {sewn}");
            }
        }
    }

    #[test]
    fn pieces_with_a_side_a_joint_closed_are_merged() {
        // Two 2 x 2 squares side by side, one with a corner stored twice and the other with its
        // first corner again at the end: one 4 x 2 sheet, 8 mm².
        let sheet = |corners: &[[f64; 2]]| Sheet {
            body: None,
            faces: [0, 1],
            thickness: 1.0,
            corners: corners.iter().map(|[x, y]| [*x, *y, 0.0]).collect(),
            outline: Loop2::default(),
            curved: false,
            rounded: false,
            sides: None,
            collapsed: false,
            stood: false,
            earlier: None,
            asked: Asked::default(),
            normal: [0.0, 0.0, 1.0],
            frame: Plane::XY,
            holes: Vec::new(),
            notes: Vec::new(),
            bridged_joints: Vec::new(),
        };
        let left = sheet(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [2.0, 2.0], [0.0, 2.0]]);
        let right = sheet(&[[2.0, 0.0], [4.0, 0.0], [4.0, 2.0], [2.0, 2.0], [2.0, 0.0]]);
        let mut built = vec![(0, left), (0, right)];
        merge_pieces(&mut built, std::iter::once(0..2).collect()).unwrap();
        assert_eq!(built.len(), 1, "{built:?}");
        assert!((area(&built[0].1.corners) - 8.0).abs() < 1e-9, "{built:?}");
    }

    /// The sheets of `built` `t` thick.
    fn sheets_of_thickness(built: &[Sheet], t: f64) -> Vec<&Sheet> {
        built.iter().filter(|s| (s.thickness - t).abs() < 1e-6).collect()
    }

    /// The faces of the pairs of `a` `t` thick, as the notes name them.
    fn faces_of_thickness(a: &Analysis, t: f64) -> Vec<String> {
        a.pairs.iter().filter(|p| (p.thickness - t).abs() < 1e-6).map(|p| format!("{:?}", p.faces)).collect()
    }

    #[test]
    fn a_leaning_rib_across_a_floor_that_steps_joins_one_step_and_names_the_other() {
        // A floor whose top (z = 4) is flat and whose bottom steps: 4 thick where y < 0 (its
        // halfway plane z = 2), 3 where y > 0 (z = 2.5). A rib 2 thick leaning 15 degrees stands
        // across the step, along y. Its foot is one side of its sheet, moved onto one step's
        // line: (x, z) = (-2 tan 15, 2) or (-1.5 tan 15, 2.5), at both its ends (which one is the
        // order of the edges: a limit, #32886). The joints with the other step's pairs are not
        // made, and the rib's sheet says so, naming them: the one it was moved off, and the one
        // across its other face.
        let tan = 15.0_f64.to_radians().det_tan();
        let floor = union(&cuboid([-40.0, -50.0, 0.0], [40.0, 0.0, 4.0]), &cuboid([-40.0, 0.0, 1.0], [40.0, 50.0, 4.0]));
        let part = union(&floor, &leaning_rib(15.0, 2.0, 4.0, 20.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let built = sheets(&part, &a.pairs).unwrap();
        let ribs = sheets_of_thickness(&built, 2.0);
        assert_eq!(ribs.len(), 1, "{built:?}");
        let rib = ribs[0];
        let feet: Vec<&[f64; 3]> = rib.corners.iter().filter(|c| c[2] < 3.0).collect();
        assert_eq!(feet.len(), 2, "{:?}", rib.corners);
        let on = |[x, z]: [f64; 2]| feet.iter().all(|c| (c[0] - x).abs() < 1e-9 && (c[2] - z).abs() < 1e-9);
        let (met, apart) = if on([-2.0 * tan, 2.0]) {
            (4.0, 3.0)
        } else {
            assert!(on([-1.5 * tan, 2.5]), "{feet:?}");
            (3.0, 4.0)
        };
        let named = |t: f64| faces_of_thickness(&a, t).iter().filter(|f| rib.notes.iter().any(|n| n.contains(&format!("{f} was not made")))).count();
        // Both of the other step's pairs (the floor's top is in two pieces, either side of the
        // rib), each once.
        assert_eq!(named(apart), 2, "{:?}", rib.notes);
        assert_eq!(named(met), 0, "{:?}", rib.notes);
        assert!(rib.notes.iter().any(|n| n.contains(MOVED_OFF) || n.contains(NO_EDGE)), "{:?}", rib.notes);
    }

    /// A floor 100 x 100, its top at z = 4 and its bottom at z = 0 where x < 0 and at `bottom`
    /// where x > 0; a square rib 3 thick on x = 0 along y, up to z = 24; and a second rib 3
    /// thick on y = 0 butting the first's face x = -1.5 from the -x side, as tall: the first
    /// rib's face x = -1.5 is in two pieces, its face x = 1.5 whole.
    fn rib_with_one_face_split(bottom: f64) -> Body {
        let floor = union(&cuboid([-50.0, -50.0, 0.0], [0.0, 50.0, 4.0]), &cuboid([0.0, -50.0, bottom], [50.0, 50.0, 4.0]));
        let ribs = union(&cuboid([-1.5, -50.0, 4.0], [1.5, 50.0, 24.0]), &cuboid([-50.0, -1.5, 4.0], [-1.5, 1.5, 24.0]));
        union(&floor, &ribs)
    }

    #[test]
    fn a_square_rib_with_one_face_split_is_joined_on_the_edges_its_sheets_end_on() {
        // Each half of the first rib (its face x = -1.5 piece with the whole face x = 1.5) ends
        // where that piece ends: its foot is that piece's edge on the floor, end for end, and lies
        // inside the longer edge of the face x = 1.5 too. It is joined on its own edge, as before:
        // the foot on (0, 2) to the last bit. The floor 4 thick both sides: the line on the
        // other side is the same one, so that joint is made too, and nothing is said. The
        // sheets: the floor 10000, the first rib 100 x 22, the second 50 x 22: 13300.
        let part = rib_with_one_face_split(0.0);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        assert!((sheet_area(&built) - 13300.0).abs() < 13300.0 * 1e-9, "{}", sheet_area(&built));
        let feet: Vec<[f64; 3]> = built
            .iter()
            .filter(|s| (s.thickness - 3.0).abs() < 1e-6)
            .flat_map(|s| s.corners.clone())
            .filter(|c| c[2] < 3.0 && c[0].abs() < 1.0)
            .collect();
        assert!(!feet.is_empty() && feet.iter().all(|c| c[0].abs() < 1e-12 && (c[2] - 2.0).abs() < 1e-12), "{feet:?}");
        // The floor 6 thick where x > 0 (its halfway plane z = 1): the halves' feet stay on the
        // halfway plane of the floor their own edge stands on, z = 2, as before, not on z = 1
        // (the longer edge's floor), and the joint with that floor's sheet is said not made.
        let part = rib_with_one_face_split(-2.0);
        let a = analyze(&part, &opts(7.0)).unwrap();
        let built = sheets(&part, &a.pairs).unwrap();
        let feet: Vec<[f64; 3]> = built
            .iter()
            .filter(|s| (s.thickness - 3.0).abs() < 1e-6)
            .flat_map(|s| s.corners.clone())
            .filter(|c| c[2] < 3.0 && c[0].abs() < 1.0)
            .collect();
        assert!(!feet.is_empty() && feet.iter().all(|c| c[0].abs() < 1e-12 && (c[2] - 2.0).abs() < 1e-12), "{feet:?}");
        let six = faces_of_thickness(&a, 6.0);
        assert!(!six.is_empty(), "{:?}", a.pairs);
        let halves: Vec<&Sheet> = built.iter().filter(|s| (s.thickness - 3.0).abs() < 1e-6 && s.corners.iter().all(|c| c[0].abs() < 1e-6)).collect();
        assert_eq!(halves.len(), 2, "{built:?}");
        for half in halves {
            assert!(six.iter().any(|f| half.notes.iter().any(|n| n.contains(&format!("{f} was not made")))), "{:?}", half.notes);
        }
    }

    /// The issue #34068 panel: a 100 x 100 x 4 floor with two 3 x 20 ribs at x = 30 and x = 70.
    fn ribbed_panel_34068() -> Body {
        let floor = cuboid([0.0, 0.0, 0.0], [100.0, 100.0, 4.0]);
        let rib1 = cuboid([28.5, 0.0, 4.0], [31.5, 100.0, 24.0]);
        let rib2 = cuboid([68.5, 0.0, 4.0], [71.5, 100.0, 24.0]);
        union(&union(&floor, &rib1), &rib2)
    }

    /// Issue #34068 with R2 concave root fillets along all four rib-floor roots.
    fn filleted_panel_34068() -> Body {
        let sharp = ribbed_panel_34068();
        let edges = [Vec3::new(28.5, 50.0, 4.0), Vec3::new(31.5, 50.0, 4.0), Vec3::new(68.5, 50.0, 4.0), Vec3::new(71.5, 50.0, 4.0)];
        solidcraft_kernel::fillet(&sharp, &edges, 2.0).unwrap()
    }

    #[test]
    fn root_fillets_between_ribs_and_floor_match_the_sharp_panel() {
        let sharp = ribbed_panel_34068();
        let sharp_a = analyze(&sharp, &opts(5.0)).unwrap();
        let sharp_surf = surface_body(&sheets(&sharp, &confident(&sharp_a)).unwrap()).unwrap();
        let sharp_m = solidcraft_kernel::measure(&sharp_surf).unwrap();
        assert!((sharp_m.area - 14400.0).abs() < 1e-3, "{sharp_m:?}");
        assert_eq!((sharp_m.faces, sharp_m.shells), (5, 1), "{sharp_m:?}");

        let filleted = filleted_panel_34068();
        let a = analyze(&filleted, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 5, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        let rf_leftovers: Vec<&Leftover> = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::RootFillet { .. })).collect();
        assert_eq!(rf_leftovers.len(), 4, "{a:?}");

        let chosen = confident(&a);
        // Without built sheets or a joint survey, 2-arg `completeness` does not assume sheets meet.
        let c_unchecked = completeness(&a, &chosen);
        assert!(c_unchecked.accounts_for_every_face() && c_unchecked.bridged.is_empty(), "{c_unchecked:?}");

        // Every stored pair point must resolve back to its exact B-rep face.
        let picks: Vec<[[f64; 3]; 2]> = chosen.iter().map(|p| p.points).collect();
        let found = pairs_at(&filleted, &a, &picks).unwrap();
        assert_eq!(found.len(), 5);

        let fjoints = flat_joints(&filleted, &a).unwrap();
        let tees: Vec<&FlatJoint> = fjoints.iter().filter(|j| matches!(j.kind, FlatJointKind::Made { meet: WallsMeet::Tee, .. })).collect();
        assert_eq!(tees.len(), 2, "{fjoints:?}");
        let c_joints = completeness_with_joints(&a, &chosen, &fjoints);
        assert!(c_joints.accounts_for_every_face() && c_joints.bridged.len() == 4 && c_joints.reported.is_empty(), "{c_joints:?}");

        let built = sheets(&filleted, &chosen).unwrap();
        let c = completeness_of_sheets(&a, &built);
        assert!(c.accounts_for_every_face() && c.bridged.len() == 4 && c.reported.is_empty(), "{c:?}");
        let surf = surface_body(&built).unwrap();
        let m = solidcraft_kernel::measure(&surf).unwrap();
        assert!((m.area - 14400.0).abs() < 1e-3, "{m:?}");
        assert_eq!((m.faces, m.shells), (5, 1), "{m:?}");
        let notes = report(&a, &built);
        assert!(notes.iter().any(|n| n.contains("4 root fillet faces") && n.contains("bridged")), "{notes:?}");
    }

    /// `plate` (4 thick, its top at z = 4) with a rib 3 thick and 20 high standing on it at x = 50 over
    /// `y`, sharp and with both long roots rounded 2.
    fn plate_with_a_rib(plate: &Body, y: [f64; 2]) -> [Body; 2] {
        let sharp = union(plate, &cuboid([48.5, y[0], 4.0], [51.5, y[1], 24.0]));
        let mid = (y[0] + y[1]) / 2.0;
        let round = solidcraft_kernel::fillet(&sharp, &[Vec3::new(48.5, mid, 4.0), Vec3::new(51.5, mid, 4.0)], 2.0).unwrap();
        [sharp, round]
    }

    /// A rib right across a 100 x 60 plate joins its sheet in the sharp corner: `100 x 60` and `60` by the
    /// `22` from the plate's middle to the rib's top. One that stops 20 short comes out as with sharp
    /// roots: the plate's sheet whole under it and the rib's `22 x 40` standing on it, and the build says
    /// that the two are not sewn. One from a 20 x 10 hole to the back edge leads the plate's outline in to
    /// the hole along the rib's foot: the outline is closed there and the hole stays one
    /// ([`ms::whole_outline`]), so the plate's sheet is whole but for the hole and the rib's `22 x 40`
    /// stands on it. Stopped work is an error, never a second build.
    #[test]
    fn a_rib_with_root_fillets_joins_its_plate_across_it_partway_and_from_a_hole() {
        let plate = cuboid([0.0, 0.0, 0.0], [100.0, 60.0, 4.0]);
        let make = |part: &Body| {
            let a = analyze(part, &opts(7.0)).unwrap();
            let picks: Vec<[[f64; 3]; 2]> = confident(&a).iter().map(|p| p.points).collect();
            let made = build_at(part, &opts(7.0), &picks, &Build::default(), true, true, true);
            (picks, made)
        };
        let area = |bodies: &[Body]| bodies.iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum::<f64>();
        let [_, through] = plate_with_a_rib(&plate, [0.0, 60.0]);
        let (_, made) = make(&through);
        let Built { bodies, notes, numbers } = made.unwrap();
        // Each face keeps the number its wall has without bridging: the plate's left and right, the rib.
        let mids: Vec<f64> = (0..3)
            .map(|n| {
                let at = numbers.as_ref().map_or(Some(n), |m| m.iter().position(|&k| k == n)).unwrap();
                let of = bodies[0].face_boxes().unwrap()[at];
                (of.min.x + of.max.x) / 2.0
            })
            .collect();
        assert!(mids.iter().zip([25.0, 75.0, 50.0]).all(|(m, x)| (m - x).abs() < 1e-3), "{mids:?} {numbers:?}");
        assert!((area(&bodies) - (6000.0 + 60.0 * 22.0)).abs() < 1e-6, "{notes:?}");
        assert!(notes.iter().any(|n| n.starts_with("2 root fillet faces") && n.contains("were bridged")), "{notes:?}");

        for (rounded, part) in plate_with_a_rib(&plate, [0.0, 40.0]).iter().enumerate() {
            let Built { bodies, notes, .. } = make(part).1.unwrap();
            let shape = solidcraft_kernel::measure(&bodies[0]).unwrap();
            assert!(bodies.len() == 1 && (shape.faces, shape.shells) == (2, 1), "{shape:?} {notes:?}");
            assert!((shape.area - (6000.0 + 22.0 * 40.0)).abs() < 1e-6, "{shape:?} {notes:?}");
            assert_eq!(notes.iter().any(|n| n.starts_with("2 root fillet faces") && n.contains("were bridged")), rounded == 1, "{notes:?}");
            assert!(notes.iter().any(|n| n.contains("runs on under a wall") && n.contains("are not sewn")), "{notes:?}");
        }

        let holed = cut(&plate, &cuboid([40.0, 10.0, -1.0], [60.0, 20.0, 5.0]));
        let [_, part] = plate_with_a_rib(&holed, [20.0, 60.0]);
        let (picks, made) = make(&part);
        let Built { bodies, notes, .. } = made.unwrap();
        assert!((area(&bodies) - (6000.0 - 200.0 + 22.0 * 40.0)).abs() < 1e-6, "{notes:?}");
        assert!(notes.iter().any(|n| n.starts_with("2 root fillet faces") && n.contains("were bridged")), "{notes:?}");
        assert!(!notes.iter().any(|n| n.contains("were not bridged")), "{notes:?}");
        assert!(notes.iter().any(|n| n.contains("runs on under a wall") && n.contains("are not sewn")), "{notes:?}");

        let mut spent = 0;
        for polls in [1, 10, 100, 1000, 10_000, 100_000] {
            match solidcraft_kernel::within_polls(polls, || build_at(&part, &opts(7.0), &picks, &Build::default(), true, true, true)) {
                (Err(e), true) => {
                    assert!(matches!(e, DocError::Kernel(KernelError::Stopped(_))), "{polls}: {e:?}");
                    spent += 1;
                }
                (made, stopped) => assert!(!stopped && made.is_ok_and(|b| b.bodies.len() == bodies.len() && b.notes == notes), "{polls}"),
            }
        }
        assert!(spent > 0, "no build was stopped part way");
    }

    /// Sheets refused with the root fillets bridged are built without bridging, and say so; stopped
    /// work is passed on and nothing is built again; sheets that were made are kept as they are.
    #[test]
    fn sheets_that_cannot_be_joined_are_built_without_bridging_their_root_fillets() {
        let built = |note: &str| (Built { bodies: Vec::new(), notes: vec![note.to_string()], numbers: None }, ());
        let refused = || Err(DocError::Invalid("the joint cannot be sewn".into()));
        let (made, ()) = or_unbridged(refused(), &[4, 7], || Ok(built("plain"))).unwrap();
        let [plain, said] = made.notes.as_slice() else { panic!("{:?}", made.notes) };
        assert_eq!(plain, "plain");
        assert!(said.starts_with("2 root fillet faces [4, 7] were not bridged"), "{said}");
        assert!(or_unbridged::<()>(refused(), &[4], refused).is_err());

        let (made, ()) = or_unbridged(Ok(built("joined")), &[4], || panic!("built again")).unwrap();
        assert_eq!(made.notes, ["joined"]);

        let stop = Err(DocError::Kernel(KernelError::Stopped("cancelled".into())));
        let e = or_unbridged::<()>(stop, &[4], || panic!("built again")).unwrap_err();
        assert!(matches!(e, DocError::Kernel(KernelError::Stopped(_))), "{e:?}");
    }

    /// Ribs 3 thick up to 20 above a 100 x 60 x 4 plate, their undersides level with its top or with its
    /// underside, that stand on it along part of their length only, with sharp roots, both rounded 2 and
    /// one: past the plate's front edge by 10 to its back, past both edges, past the front and stopping 20
    /// short of the back, right across a slot 20 x 10, and past both edges over it. The fillets stop where
    /// the plate does, at its edge or the slot's side. The part of the foot over the plate goes to its
    /// halfway plane, z = 2, from the sharp corner behind the fillets, and the rest stays at the underside:
    /// the rib is 22 high over the plate and as high as it was drawn past it, on the whole of the plate's
    /// sheet, in one body.
    #[test]
    fn a_rib_with_root_fillets_that_runs_past_its_plate_comes_down_to_the_plates_sheet() {
        // (the plate, the rib's ends, where it stands on the plate, the plate's sheet, whether it stops inside it)
        type Case<'a> = (&'a Body, [f64; 2], &'a [[f64; 2]], f64, bool);
        let plate = cuboid([0.0, 0.0, 0.0], [100.0, 60.0, 4.0]);
        let slotted = cut(&plate, &cuboid([40.0, 25.0, -1.0], [60.0, 35.0, 5.0]));
        let cases: [Case; 5] = [
            (&plate, [-10.0, 60.0], &[[0.0, 60.0]], 6000.0, false),
            (&plate, [-10.0, 70.0], &[[0.0, 60.0]], 6000.0, false),
            (&plate, [-10.0, 40.0], &[[0.0, 40.0]], 6000.0, true),
            (&slotted, [0.0, 60.0], &[[0.0, 25.0], [35.0, 60.0]], 5800.0, false),
            (&slotted, [-10.0, 70.0], &[[0.0, 25.0], [35.0, 60.0]], 5800.0, false),
        ];
        for ((plate, [y0, y1], over, floor, stops), bottom) in cases.into_iter().flat_map(|case| [(case, 4.0), (case, 0.0)]) {
            let sharp = union(plate, &cuboid([48.5, y0, bottom], [51.5, y1, 24.0]));
            let roots = |x: f64| over.iter().map(move |[a, b]| Vec3::new(x, (a + b) / 2.0, 4.0));
            let one: Vec<Vec3> = roots(48.5).collect();
            let both: Vec<Vec3> = roots(48.5).chain(roots(51.5)).collect();
            let foot: f64 = over.iter().map(|[a, b]| b - a).sum();
            let want = floor + (24.0 - bottom) * (y1 - y0 - foot) + 22.0 * foot;
            for picks in [Vec::new(), both, one] {
                let what = format!("a rib from {y0} to {y1}, from z = {bottom} up, {} roots rounded", picks.len());
                let part = if picks.is_empty() { sharp.clone() } else { solidcraft_kernel::fillet(&sharp, &picks, 2.0).unwrap() };
                let a = analyze(&part, &opts(7.0)).unwrap();
                let points: Vec<[[f64; 3]; 2]> = confident(&a).iter().map(|p| p.points).collect();
                let Built { bodies, notes, .. } = build_at(&part, &opts(7.0), &points, &Build::default(), true, false, true).unwrap();
                let [body] = bodies.as_slice() else { panic!("{what}: {} bodies", bodies.len()) };
                let shape = solidcraft_kernel::measure(body).unwrap();
                assert!((shape.area - want).abs() < 1e-6, "{what}: {} against {want}: {notes:?}", shape.area);
                assert_eq!((shape.faces, shape.shells), (if stops { 2 } else { 3 }, 1), "{what}: {notes:?}");
                assert!(!notes.iter().any(|n| n.contains("was not made") || n.contains("were not bridged")), "{what}: {notes:?}");
                let said = format!("{} root fillet faces", picks.len());
                assert_eq!(notes.iter().any(|n| n.starts_with(&said) && n.contains("were bridged")), !picks.is_empty(), "{what}: {notes:?}");
            }
        }
    }

    /// A 60 x 60 x 4 floor with two walls 3 thick up to z = 24 along x = 0 and y = 0, only the upright
    /// corner between them rounded 2, which the floor's top ends: the walls' edges on the floor stop at
    /// the fillet, their sheets run on to the sharp corner. Each still reaches the floor's middle, z = 2
    /// (`58.5 x 22`, not `58.5 x 20` from the floor's top).
    #[test]
    fn walls_whose_corner_is_rounded_still_reach_the_floor_they_stand_on() {
        let walls = union(&cuboid([0.0, 0.0, 4.0], [3.0, 60.0, 24.0]), &cuboid([3.0, 0.0, 4.0], [60.0, 3.0, 24.0]));
        let sharp = union(&cuboid([0.0, 0.0, 0.0], [60.0, 60.0, 4.0]), &walls);
        let part = solidcraft_kernel::fillet(&sharp, &[Vec3::new(3.0, 3.0, 14.0)], 2.0).unwrap();
        let a = analyze(&part, &opts(7.0)).unwrap();
        let built = sheets(&part, &confident(&a)).unwrap();
        let standing = sheets_of_thickness(&built, 3.0);
        assert_eq!(standing.len(), 2, "{built:?}");
        for wall in standing {
            let low = wall.corners.iter().map(|c| c[2]).fold(f64::INFINITY, f64::min);
            assert!((low - 2.0).abs() < 1e-9, "{:?}", wall.corners);
            let area = ms::corners_area(&wall.corners).unwrap();
            assert!((area - 58.5 * 22.0).abs() < 1e-6, "{area}: {:?}", wall.corners);
        }
    }

    /// A 100 x 60 x 4 plate with a wall 3 thick across its back and a rib 3 thick from the front to that
    /// wall, both 20 high, only the rib's roots on the plate rounded 2: the rib and the plate end on the
    /// wall's face, along edges that stop at the fillets, and still reach the wall's middle, y = 58.5.
    /// The wall's face ends on the fillets' round ends, so its sheet is built as it is: `100 x 20` less
    /// the rib's `3 x 20` and the two fillets' ends, `4 - pi` each.
    #[test]
    fn a_rib_with_rounded_roots_still_reaches_the_sharp_wall_it_runs_into() {
        let walls = union(&cuboid([0.0, 57.0, 4.0], [100.0, 60.0, 24.0]), &cuboid([48.5, 0.0, 4.0], [51.5, 57.0, 24.0]));
        let sharp = union(&cuboid([0.0, 0.0, 0.0], [100.0, 60.0, 4.0]), &walls);
        let part = solidcraft_kernel::fillet(&sharp, &[Vec3::new(48.5, 28.0, 4.0), Vec3::new(51.5, 28.0, 4.0)], 2.0).unwrap();
        let a = analyze(&part, &opts(7.0)).unwrap();
        let built = sheets(&part, &confident(&a)).unwrap();
        let (plate, rib) = (100.0 * 58.5, 58.5 * 22.0);
        let wall = 97.0 * 20.0 - 2.0 * (4.0 - PI);
        assert!((sheet_area(&built) - (plate + rib + wall)).abs() < 1e-6, "{} against {plate} + {rib} + {wall}", sheet_area(&built));
    }

    #[test]
    fn a_one_sided_root_fillet_bridges_and_joins_to_the_sharp_side() {
        let sharp = ribbed_panel_34068();
        let one = solidcraft_kernel::fillet(&sharp, &[Vec3::new(28.5, 50.0, 4.0)], 2.0).unwrap();
        let a = analyze(&one, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 5, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        let built = sheets(&one, &confident(&a)).unwrap();
        let c = completeness_of_sheets(&a, &built);
        assert!(c.accounts_for_every_face() && c.reported.is_empty() && c.bridged.len() == 1, "{c:?}");
        let surf = surface_body(&built).unwrap();
        let m = solidcraft_kernel::measure(&surf).unwrap();
        assert!((m.area - 14400.0).abs() < 1e-3, "{m:?}");
        assert_eq!((m.faces, m.shells), (5, 1), "{m:?}");
    }

    #[test]
    fn an_l_bracket_with_an_inside_root_fillet_bridges_to_a_sharp_l_joint() {
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 4.0), Vec2::new(4.0, 4.0), Vec2::new(4.0, 30.0), Vec2::new(0.0, 30.0)];
        let sharp = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(4.0, 4.0, 10.0)], 2.0).unwrap();
        let a = analyze(&filleted, &opts(6.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        let fjoints = flat_joints(&filleted, &a).unwrap();
        assert!(fjoints.iter().any(|j| matches!(j.kind, FlatJointKind::Made { meet: WallsMeet::Corner, .. })), "{fjoints:?}");
        let built = sheets(&filleted, &confident(&a)).unwrap();
        let c = completeness_of_sheets(&a, &built);
        assert!(c.accounts_for_every_face() && c.reported.is_empty() && c.bridged.len() == 1, "{c:?}");
        let surf = surface_body(&built).unwrap();
        let m = solidcraft_kernel::measure(&surf).unwrap();
        // Horizontal sheet: (40 - 2) * 20 = 760; vertical sheet: (30 - 2) * 20 = 560; total = 1320.
        assert!((m.area - 1320.0).abs() < 1e-3, "{m:?}");
        assert_eq!((m.faces, m.shells), (2, 1), "{m:?}");
    }

    #[test]
    fn drafted_rib_with_root_fillets_bridges_to_a_t_joint() {
        // A 100 x 100 x 4 floor with a drafted rib (width 4 at z = 4 tapering 3 deg per side up to
        // z = 24, so 4.0 mm at z = 4 and 1.904 mm at z = 24), plus R2 concave root fillets on both
        // sides of the rib.
        let floor = cuboid([0.0, 0.0, 0.0], [100.0, 100.0, 4.0]);
        let dx = 20.0 * 3.0_f64.to_radians().det_tan();
        let profile = Loop2::polygon(&[Vec2::new(48.0, 4.0), Vec2::new(52.0, 4.0), Vec2::new(52.0 - dx, 24.0), Vec2::new(48.0 + dx, 24.0)]);
        let xz = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        // Plane normal is x × y = (0, -1, 0), so extruding -100..0 covers y = 0..100.
        let rib = extrude(&xz, &[Region2 { outer: profile, holes: vec![] }], -100.0, 0.0).unwrap().pop().unwrap();
        let sharp = union(&floor, &rib);
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(48.0, 50.0, 4.0), Vec3::new(52.0, 50.0, 4.0)], 2.0).unwrap();
        let a = analyze(&filleted, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        let drafted_rib = a.pairs.iter().find(|p| p.draft > 0.0).expect("drafted rib pair");
        assert!((drafted_rib.draft - 6.0).abs() < 1e-6, "{drafted_rib:?}");
        assert!((drafted_rib.thickest - 4.0).abs() < 1e-3, "{drafted_rib:?}");
        let fjoints = flat_joints(&filleted, &a).unwrap();
        assert!(fjoints.iter().any(|j| matches!(j.kind, FlatJointKind::Made { meet: WallsMeet::Tee, .. })), "{fjoints:?}");
        let built = sheets(&filleted, &confident(&a)).unwrap();
        let c = completeness_of_sheets(&a, &built);
        assert!(c.accounts_for_every_face() && c.reported.is_empty() && c.bridged.len() == 2, "{c:?}");
        let surf = surface_body(&built).unwrap();
        let m = solidcraft_kernel::measure(&surf).unwrap();
        // Floor: 100 * 100 = 10000; rib from z = 2 to z = 24: 22 * 100 = 2200; total = 12200.
        assert!((m.area - 12200.0).abs() < 1e-2, "{m:?}");
        assert_eq!((m.faces, m.shells), (3, 1), "{m:?}");
    }

    #[test]
    fn excluding_a_rib_reports_its_root_fillets_and_shared_end_rims() {
        let filleted = filleted_panel_34068();
        let a = analyze(&filleted, &opts(5.0)).unwrap();
        // Omit one of the two 3 mm ribs from the built set.
        let omitted_rib = a.pairs.iter().position(|p| (p.thickness - 3.0).abs() < 1e-6).unwrap();
        let built_pairs: Vec<Pair> = a.pairs.iter().enumerate().filter(|(i, _)| *i != omitted_rib).map(|(_, p)| p.clone()).collect();
        let built_sheets = sheets(&filleted, &built_pairs).unwrap();
        for c in [completeness_of_sheets(&a, &built_sheets), completeness_for_body(&filleted, &a, &built_pairs).unwrap()] {
            assert!(c.accounts_for_every_face(), "{c:?}");
            // Only the 2 root fillets on the kept rib remain bridged; the other 2 are reported.
            assert_eq!(c.bridged.len(), 2, "{c:?}");
            assert_eq!(c.reported.iter().filter(|(_, why)| why == "a root fillet between walls only one of which was built").count(), 2, "{c:?}");
            // The two y = 0 / y = 100 end faces border the omitted rib and its fillets, so they are
            // reported as partially covered rims rather than counted as covered rims.
            assert_eq!(c.reported.iter().filter(|(_, why)| why.starts_with("the rim of walls only some of which were built")).count(), 2, "{c:?}");
        }
    }

    #[test]
    fn a_sheet_metal_bend_and_convex_outer_fillet_are_never_bridged() {
        // Sheet-metal bend (inner R2, outer R4, thickness 2): paired at max_thickness 5, and
        // out_of_range (never RootFillet) at max_thickness 1.
        let bend = leg_bend_leg();
        for max in [5.0, 1.0] {
            let a = analyze(&bend, &opts(max)).unwrap();
            assert!(
                !a.leftovers.iter().any(|l| matches!(l.reason, Reason::RootFillet { .. })),
                "max {max}: sheet-metal bend must not be bridged as root fillet: {a:?}"
            );
        }

        // Convex outer fillet on an L-bracket's outside corner (x = 0, y = 0): material lies
        // toward its axis, so it must never be bridged.
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 4.0), Vec2::new(4.0, 4.0), Vec2::new(4.0, 30.0), Vec2::new(0.0, 30.0)];
        let sharp = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let convex = solidcraft_kernel::fillet(&sharp, &[Vec3::new(0.0, 0.0, 10.0)], 2.0).unwrap();
        let a = analyze(&convex, &opts(6.0)).unwrap();
        assert!(!a.leftovers.iter().any(|l| matches!(l.reason, Reason::RootFillet { .. })), "convex outer fillet must not be bridged: {a:?}");
    }

    #[test]
    fn a_coaxial_cylinder_at_another_station_does_not_suppress_a_root_fillet() {
        // L-bracket with R2 root fillet along axis (6, 6, z) for z = 0..20, plus a coaxial outer
        // disc at z = 40..42 (no chart overlap with the fillet). Both an in-range gap (R3 -> 1 mm
        // gap, no_overlap) and an out-of-range gap (R10 -> 8 mm gap, too_far) must leave the
        // bracket's root fillet bridged.
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 4.0), Vec2::new(4.0, 4.0), Vec2::new(4.0, 30.0), Vec2::new(0.0, 30.0)];
        let sharp = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(4.0, 4.0, 10.0)], 2.0).unwrap();
        let post = cuboid([0.0, 0.0, 20.0], [4.0, 4.0, 42.0]);
        for radius in [3.0, 10.0] {
            let disc = solidcraft_kernel::cylinder(Vec3::new(6.0, 6.0, 40.0), Vec3::new(0.0, 0.0, 1.0), radius, 2.0).unwrap();
            let part = union(&union(&filleted, &post), &disc);
            let a = analyze(&part, &opts(6.0)).unwrap();
            assert!(
                a.leftovers.iter().any(|l| matches!(l.reason, Reason::RootFillet { .. })),
                "coaxial R{radius} disc at z = 40..42 must not suppress the R2 root fillet at z = 0..20: {a:?}"
            );
        }
    }

    #[test]
    fn a_root_fillet_interrupted_by_a_through_hole_is_not_bridged() {
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 4.0), Vec2::new(4.0, 4.0), Vec2::new(4.0, 30.0), Vec2::new(0.0, 30.0)];
        let sharp = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(4.0, 4.0, 10.0)], 2.0).unwrap();
        // Centered bore through (4, 4, 10) AND off-center radius-0.6 bore through (4, 4, 5) that
        // cuts the fillet between its tangent edges while leaving the midpoint at z = 10 solid.
        for (z, r) in [(10.0, 1.5), (5.0, 0.6)] {
            let hole = solidcraft_kernel::cylinder(Vec3::new(-2.0, -2.0, z), Vec3::new(1.0, 1.0, 0.0), r, 16.0).unwrap();
            let notched = cut(&filleted, &hole);
            let a = analyze(&notched, &opts(6.0)).unwrap();
            assert!(
                !a.leftovers.iter().any(|l| matches!(l.reason, Reason::RootFillet { .. })),
                "bore at z = {z} (r = {r}) must leave the interrupted root fillet unbridged: {a:?}"
            );
            assert!(a.pairs.iter().all(|p| p.bridged.is_empty()), "no virtual sharp edge may cross the bore at z = {z}: {a:?}");
        }
    }

    #[test]
    fn an_oblique_cut_root_fillet_clips_its_sharp_edge_and_strips_to_the_cut_plane() {
        // Inside R2 root between z = 0 and x = 0 (axis through (2, y, 2) along +Y), cut at
        // y = x - z (keeping y >= x - z) up to y = 30. Tangent edges start at y = 2 and y = -2,
        // while the cut meets the sharp root line (0, y, 0) at y = 0.
        let pts =
            [Vec2::new(-4.0, -4.0), Vec2::new(30.0, -4.0), Vec2::new(30.0, 0.0), Vec2::new(0.0, 0.0), Vec2::new(0.0, 30.0), Vec2::new(-4.0, 30.0)];
        let xz = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        // Plane normal is (0, -1, 0), so extruding -30..10 covers y = -10..30.
        let sharp = extrude(&xz, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], -30.0, 10.0).unwrap().pop().unwrap();
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(0.0, 10.0, 0.0)], 2.0).unwrap();
        // Cutter plane y = x - z with orthonormal axes whose normal `cx × cy = (1, -1, -1)/√3`
        // points into `y < x - z`.
        let cx = Vec3::new(1.0, 1.0, 0.0) * (1.0 / 2.0_f64.sqrt());
        let cy = Vec3::new(1.0, -1.0, 2.0) * (1.0 / 6.0_f64.sqrt());
        let cut_plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: cx, y: cy };
        let big = Loop2::polygon(&[Vec2::new(-100.0, -100.0), Vec2::new(100.0, -100.0), Vec2::new(100.0, 100.0), Vec2::new(-100.0, 100.0)]);
        let cutter = extrude(&cut_plane, &[Region2 { outer: big, holes: vec![] }], 0.0, 100.0).unwrap().pop().unwrap();
        let beveled = cut(&filleted, &cutter);

        let a = analyze(&beveled, &opts(6.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{a:?}");
        assert_eq!(a.leftovers.iter().filter(|l| matches!(l.reason, Reason::RootFillet { .. })).count(), 1, "{a:?}");
        let be = a.pairs.iter().flat_map(|p| &p.bridged).next().expect("bridged sharp edge");
        let y_lo = be.ends[0][1].min(be.ends[1][1]);
        let y_hi = be.ends[0][1].max(be.ends[1][1]);
        assert!(y_lo.abs() < 1e-3, "sharp edge must start at y = 0 on the cut plane, not y = -2: {be:?}");
        assert!((y_hi - 30.0).abs() < 1e-3, "{be:?}");
        // Every corner of both extended pairs' shared regions must stay on the kept side
        // (`y >= x - z`), never overrunning across the oblique cut plane into air.
        for p in &a.pairs {
            let frame = frame_of(&p.frame);
            for r in &p.shared {
                for seg in &r.outer.segs {
                    let pt = ms::from_frame(&frame, [seg.start().x, seg.start().y]).unwrap();
                    assert!(pt[1] >= pt[0] - pt[2] - 1e-3, "extended strip overran cut plane y = x - z at {pt:?}");
                }
            }
        }
        // With angled wall joining (#32890), both legs move onto the sharp joint line
        // `x = -2, z = -2`, staying on the kept side `y >= x - z` and joining in 1 shell of 2
        // faces along `[-2, 0, -2]..[-2, 30, -2]`, each leg's slanted side on the line its halfway
        // plane meets the cut plane in: the horizontal leg on `z = -2`, `y >= x + 2` from x = -2 to
        // 28, 30 x 30 / 2 = 450; the vertical leg on `x = -2`, `y >= -2 - z`, 32 x 40 less the
        // corner 10 x 10 / 2 below y = 0 at z = -2, 1230; 1680 in all, as with a sharp corner.
        let sharp_cut = cut(&sharp, &cutter);
        let sharp_a = analyze(&sharp_cut, &opts(6.0)).unwrap();
        assert!((sheet_area(&sheets(&sharp_cut, &sharp_a.pairs).unwrap()) - 1680.0).abs() < 1e-3);
        let built = sheets(&beveled, &a.pairs).unwrap();
        assert!(not_made(&built).is_empty(), "{built:?}");
        for s in &built {
            for c in &s.corners {
                assert!(c[1] >= c[0] - c[2] - 1e-6, "built sheet corner overran cut plane y = x - z at {c:?}");
            }
        }
        let surf = surface_body(&built).unwrap();
        let m = solidcraft_kernel::measure(&surf).unwrap();
        assert!((m.area - 1680.0).abs() < 1e-3, "{m:?}");
        assert_eq!((m.faces, m.shells), (2, 1), "{m:?}");
        let listed = flat_joints_as_built(&beveled, &a);
        assert_eq!(made_between(&listed, [-2.0, 0.0, -2.0], [-2.0, 30.0, -2.0]), (WallsMeet::Corner, vec![0, 1]));
        for c in [
            completeness_of_sheets(&a, &built),
            completeness_with_joints(&a, &a.pairs, &listed),
            completeness_for_body(&beveled, &a, &a.pairs).unwrap(),
        ] {
            assert!(c.accounts_for_every_face(), "{c:?}");
            assert_eq!(c.bridged.len(), 1, "{c:?}");
            assert!(c.reported.is_empty(), "{c:?}");
        }
    }

    #[test]
    fn a_root_fillet_is_bridged_when_a_leg_is_notched_at_its_far_end() {
        // Semicircular notch at the far tip (x = 40) of the R2 L-bracket's horizontal leg puts an
        // arc in that sheet's outline. Its edge at the root lies between two straight ones, so
        // `join_flat` moves it to x = 2 and the vertical leg's to y = 2: the two sheets meet, and
        // every completeness helper and the report count the root fillet as bridged.
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 4.0), Vec2::new(4.0, 4.0), Vec2::new(4.0, 30.0), Vec2::new(0.0, 30.0)];
        let sharp = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(4.0, 4.0, 10.0)], 2.0).unwrap();
        let notch = solidcraft_kernel::cylinder(Vec3::new(40.0, -1.0, 10.0), Vec3::new(0.0, 1.0, 0.0), 3.0, 6.0).unwrap();
        let notched = cut(&filleted, &notch);

        let a = analyze(&notched, &opts(6.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{a:?}");
        assert_eq!(a.leftovers.iter().filter(|l| matches!(l.reason, Reason::RootFillet { .. })).count(), 1, "{a:?}");

        let chosen = confident(&a);
        let built = sheets(&notched, &chosen).unwrap();
        assert!(built.iter().any(|s| s.curved), "notched leg sheet must have a curved outline: {built:?}");
        // 38 x 20 and 28 x 20, less half a disc of radius 3.
        let area = 66.0 * 20.0 - 4.5 * std::f64::consts::PI;
        assert!((sheet_area(&built) - area).abs() < 1e-6, "{}", sheet_area(&built));
        let fjoints = flat_joints(&notched, &a).unwrap();
        for (label, c) in [
            ("completeness_of_sheets", completeness_of_sheets(&a, &built)),
            ("completeness_with_joints", completeness_with_joints(&a, &chosen, &fjoints)),
            ("completeness_for_body", completeness_for_body(&notched, &a, &chosen).unwrap()),
        ] {
            assert!(c.accounts_for_every_face(), "{label}: {c:?}");
            assert_eq!(c.bridged.len(), 1, "{label}: {c:?}");
            assert!(!c.reported.iter().any(|(_, why)| why.contains("did not meet at a sharp joint")), "{label}: {c:?}");
        }

        let notes = report(&a, &built);
        assert!(notes.iter().any(|n| n.contains("were bridged to sharp wall joints")), "{notes:?}");
        assert!(!notes.iter().any(|n| n.contains("did not meet at a sharp joint")), "{notes:?}");
    }

    #[test]
    fn a_root_fillet_on_a_collapsed_web_is_not_counted_as_bridged() {
        // A 6 mm floor (z = 0..6, x = 0..40, y = 4..44) with a semicircular notch on its far edge,
        // joined to a wider, taller 4 mm vertical end-flange (x = -6..46, y = 0..4, z = -12..18)
        // whose outer boundary stays a standing 4-corner rectangle. Two slots through the floor leave a short 3 mm web
        // (x = 18.5..21.5, y = 4..24, z = 0..6) with one R1 vertical concave root fillet at
        // (18.5, 4, 3); the unfilleted x = 21.5 side keeps its full y = 4..24 top and bottom edges
        // so the 3 mm web collapses onto the floor's z = 3 midplane while the flange stays
        // standing. Because the web collapses onto the floor rather than meeting the flange,
        // every completeness helper and the report must agree the fillet is not bridged.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let floor_pts = [
            p(0.0, 4.0),
            p(6.0, 4.0),
            p(6.0, 24.0),
            p(18.5, 24.0),
            p(18.5, 4.0),
            p(21.5, 4.0),
            p(21.5, 24.0),
            p(34.0, 24.0),
            p(34.0, 4.0),
            p(40.0, 4.0),
            p(40.0, 44.0),
            p(0.0, 44.0),
        ];
        let floor = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&floor_pts), holes: vec![] }], 0.0, 6.0).unwrap().pop().unwrap();
        let flange = cuboid([-6.0, 0.0, -12.0], [46.0, 4.0, 18.0]);
        let notch = solidcraft_kernel::cylinder(Vec3::new(20.0, 44.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 8.0).unwrap();
        let sharp = cut(&union(&floor, &flange), &notch);
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(18.5, 4.0, 3.0)], 1.0).unwrap();

        let a = analyze(&filleted, &opts(8.0)).unwrap();
        assert_eq!(a.leftovers.iter().filter(|l| matches!(l.reason, Reason::RootFillet { .. })).count(), 1, "{a:?}");

        let built = sheets(&filleted, &a.pairs).unwrap();
        assert!(built.iter().any(|s| s.collapsed && (s.thickness - 3.0).abs() < 1e-6), "the 3 mm web must collapse onto the floor: {built:?}");
        assert!(
            built.iter().any(|s| !s.curved && !s.collapsed && (s.thickness - 4.0).abs() < 1e-6),
            "the 4 mm flange must remain standing: {built:?}"
        );
        surface_body(&built).unwrap();
        let fjoints = flat_joints(&filleted, &a).unwrap();
        for (label, c) in [
            ("completeness_of_sheets", completeness_of_sheets(&a, &built)),
            ("completeness_with_joints", completeness_with_joints(&a, &a.pairs, &fjoints)),
            ("completeness_for_body", completeness_for_body(&filleted, &a, &a.pairs).unwrap()),
        ] {
            assert!(c.accounts_for_every_face(), "{label}: {c:?}");
            assert!(c.bridged.is_empty(), "{label}: collapsed-web fillet must not count as bridged: {c:?}");
            assert_eq!(
                c.reported.iter().filter(|(_, why)| why.contains("did not meet at a sharp joint")).count(),
                1,
                "{label}: collapsed-web fillet must be reported not bridged: {c:?}"
            );
        }
        let notes = report(&a, &built);
        assert!(!notes.iter().any(|n| n.contains("were bridged to sharp wall joints")), "{notes:?}");
        assert!(notes.iter().any(|n| n.contains("did not meet at a sharp joint")), "{notes:?}");
    }

    #[test]
    fn a_leaning_tee_with_concave_root_fillets_bridges_and_joins_on_its_halfway_planes() {
        // #32890 + #34709: a 3 mm rib leaning 15 degrees on a 4 mm floor (x in -40..40, y in
        // -50..50, slope 20 mm) with R2 concave root fillets along both rib-floor roots (one obtuse
        // 105-degree corner, one acute 75-degree corner). Both root fillets bridge to the sharp
        // roots and the sheets join cleanly on the angled halfway-plane T-joint line.
        let deg = 15.0_f64;
        let h = 3.0 / (2.0 * deg.to_radians().det_cos());
        let sharp = leaning_tee(deg, 3.0, 4.0, 20.0, [-40.0, 40.0]);
        let filleted = solidcraft_kernel::fillet(&sharp, &[Vec3::new(-h, 0.0, 4.0), Vec3::new(h, 0.0, 4.0)], 2.0).unwrap();

        let a = choosing(&analyze(&filleted, &opts(5.0)).unwrap(), |p| p.draft == 0.0 && [3.0, 4.0].iter().any(|t| (p.thickness - t).abs() < 1e-6));
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        assert_eq!(a.leftovers.iter().filter(|l| matches!(l.reason, Reason::RootFillet { .. })).count(), 2, "{:?}", a.leftovers);

        assert_leaning_tee(&filleted, &a, [deg, 3.0, 4.0, 20.0], 8000.0, 1e-6);

        let built = sheets(&filleted, &a.pairs).unwrap();
        let surf = surface_body(&built).unwrap();
        let m = solidcraft_kernel::measure(&surf).unwrap();
        let (_, _, rib_area) = leaning_tee_rib(deg, 4.0, 20.0);
        let want = 8000.0 + rib_area;
        assert!((m.area - want).abs() < want * 1e-6, "{m:?} against {want}");
        assert_eq!((m.faces, m.shells), (3, 1), "{m:?}");

        let fjoints = flat_joints(&filleted, &a).unwrap();
        for c in [
            completeness_of_sheets(&a, &built),
            completeness_with_joints(&a, &a.pairs, &fjoints),
            completeness_for_body(&filleted, &a, &a.pairs).unwrap(),
        ] {
            assert!(c.accounts_for_every_face(), "{c:?}");
            assert_eq!(c.bridged.len(), 2, "{c:?}");
        }
    }

    /// #41483: a stepped plate whose top faces overlap each bottom half by exactly 50% (and a
    /// wall whose aspect ratio sits exactly on `min_aspect`) must keep the same confidence and
    /// full sheet area under arbitrary rigid rotations and translations, while genuinely smaller
    /// overlaps or chunkier walls still report for review.
    #[test]
    fn a_stepped_plate_keeps_all_its_pairs_when_turned() {
        let rect_at = |x0: f64, y0: f64, x1: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let build_stepped = |origin: Vec3, x_dir: Vec3, y_dir: Vec3, split: f64| -> Body {
            let z_dir = x_dir.cross(y_dir);
            let p0 = Plane { origin, x: x_dir, y: y_dir };
            let p1 = Plane { origin: origin + z_dir, x: x_dir, y: y_dir };
            let p3 = Plane { origin: origin + z_dir * 3.0, x: x_dir, y: y_dir };
            let left = extrude(&p0, &[rect_at(0.0, 0.0, split, 60.0)], 0.0, 3.0).unwrap().pop().unwrap();
            let right = extrude(&p1, &[rect_at(split, 0.0, 100.0, 60.0)], 0.0, 2.0).unwrap().pop().unwrap();
            let wall = extrude(&p3, &[rect_at(0.0, 28.5, 100.0, 31.5)], 0.0, 20.0).unwrap().pop().unwrap();
            union(&union(&left, &right), &wall)
        };
        // Exact 37 deg rotation about (1, 2, 3) from #41483, plus another translated 3D frame.
        let turned_x = Vec3::new(0.8130186879010576, 0.5112918471750422, -0.2785341274170473);
        let turned_y = Vec3::new(-0.45375913575998295, 0.856168221462352, 0.24714089761175967);
        let other_x = Vec3::new(2.0, -1.0, 5.0).normalized().unwrap();
        let other_y = Vec3::new(1.0, 3.0, 0.2).cross(other_x).normalized().unwrap();
        let frames = [
            ("aligned", Vec3::ZERO, Vec3::X, Vec3::Y),
            ("turned-37", Vec3::ZERO, turned_x, turned_y),
            ("translated-tilted", Vec3::new(1000.0, -500.0, 250.0), other_x, other_y),
        ];
        // Analytic total area: 6000 mm² for the 100 x 60 plate plus 2100 mm² for the 100 x 21 wall
        // sheet joined to the 2 mm step's mid-plane = 8100 mm².
        for (label, origin, x_dir, y_dir) in frames {
            let part = build_stepped(origin, x_dir, y_dir, 50.0);
            let a = analyze(&part, &Options::default()).unwrap();
            assert_eq!(a.pairs.len(), 5, "{label}: {a:?}");
            assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High && p.notes.is_empty()), "{label}: {:?}", a.pairs);
            let conf = confident(&a);
            assert_eq!(conf.len(), 5, "{label}");
            let built = sheets(&part, &conf).unwrap();
            assert!((sheet_area(&built) - 8100.0).abs() < 1e-3, "{label}: area {}", sheet_area(&built));

            // Safety control: genuinely below 50% overlap (split at 49.9 mm -> 49.9% on left half)
            // still reports for review with a partial note in every orientation.
            let partial = build_stepped(origin, x_dir, y_dir, 49.9);
            let ap = analyze(&partial, &Options::default()).unwrap();
            let partial_pairs: Vec<_> =
                ap.pairs.iter().filter(|p| p.confidence == Confidence::Review && p.notes.iter().any(|n| n.starts_with("partial:"))).collect();
            assert_eq!(partial_pairs.len(), 2, "{label}: left half (49.9%) has 2 partial pairs: {:?}", ap.pairs);

            // Boundary aspect ratio: 10 x 10 x 2 mm has aspect = sqrt(100)/2 = 5.0 == min_aspect.
            let p_sq = Plane { origin, x: x_dir, y: y_dir };
            let exact_aspect = extrude(&p_sq, &[rect_at(0.0, 0.0, 10.0, 10.0)], 0.0, 2.0).unwrap().pop().unwrap();
            let aa = analyze(&exact_aspect, &opts(5.0)).unwrap();
            assert_eq!(aa.pairs.len(), 1, "{label}");
            assert_eq!(aa.pairs[0].confidence, Confidence::High, "{label}: exact 5:1 wall stays high: {:?}", aa.pairs[0]);

            // Safety control: 9.9 x 9.9 x 2 mm (aspect = 4.95 < 5.0) stays chunky in every frame.
            let chunky = extrude(&p_sq, &[rect_at(0.0, 0.0, 9.9, 9.9)], 0.0, 2.0).unwrap().pop().unwrap();
            let ac = analyze(&chunky, &opts(5.0)).unwrap();
            assert_eq!(ac.pairs[0].confidence, Confidence::Review, "{label}: 4.95 wall stays chunky");
            assert!(ac.pairs[0].notes.iter().any(|n| n.starts_with("chunky:")), "{label}: {:?}", ac.pairs[0].notes);
        }
    }
}
