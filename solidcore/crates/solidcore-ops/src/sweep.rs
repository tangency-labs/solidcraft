//! Sweeps: planar faces, extrusion (straight or drafted), revolution, sweep along a path, loft
//! through sections or to a point, the sweep of a profile placed at stations, the screw sweep
//! of a thread or coil, and curves projected onto or sectioning a face (named by its record
//! index through the body's [`Order`]). Profiles, paths and sections are lists of [`Curve`]s;
//! each sweep returns a new body.
//!
//! Each call makes its curves from the list (the kernel's constructors), checks its numbers
//! before the kernel sees them, runs the kernel's sweep and hands the result over only when it
//! is what was asked for ([`finish_closed`], [`crate::Contract::Closed`]): a closed manifold
//! solid when the ends are capped, by the topology test alone, never a body without faces. No
//! proof is made, so a caller that wants the result proved valid and facing out asks for it
//! ([`Body::check_solid`]). Two calls differ: [`sweep_placed`] proves its solid and keeps the
//! proof, and [`curve_sweep`] runs under the contract its caller names.
//!
//! What a path is (one line, arcs about one axis, lines and arcs turning with it) is the
//! kernel's certified query; a path it leaves undecided is refused, naming the piece and the
//! comparison, never fitted instead ([`sweep_placed`]).
//!
//! The arcs of a profile on one circle: whether to make them one wall is the application's
//! rule; [`arcs_on_one_circle`], [`curves_meet`] and [`join_arcs`] answer and build for it.

// The range tests refuse NaN by negation (`!(x > y)`), kept as written.
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::nonminimal_bool)]

use std::collections::BTreeMap;
use std::f64::consts::PI;

use solidcore::boolean::api_brep as kboolean;
use solidcore::curve::arc::{self, ArcDefinition, FlatPiece};
use solidcore::curve::curve::{compute_crvs_normal, Curve as KCurve, CurveKind};
use solidcore::curve::from_parameters::record_of;
use solidcore::curve::line::Line;
use solidcore::curve::path::{self, LinePath, PathDoubt, PathPiece, PathShape, PathTolerances};
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::tol::{context_zone_tol_3d, SmallTopoType, USE_DEFAULT, ZONE_TOL_3D};
use solidcore::geom::vector3d::{Point3, Vec3};
use solidcore::heal::stitch::p1::api_stitch_into_solid;
use solidcore::kernel::Kernel;
use solidcore::mass::integrator::properties::{
    brep_mass_properties_estimated, MassPropertyRequest,
};
use solidcore::math::Transform;
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
};
use solidcore::nurbs::b_spline_surface_n_lib::p2::SkinnedSurfaceOptions;
use solidcore::primitive::primitive_creation::p2::points_on_a_line;
use solidcore::primitive::primitive_creation::p3::join_collinear_path_lines;
use solidcore::primitive::primitive_creation::SweepOptions;
use solidcore::prism::profile as kp;
use solidcore::query::path_drop;
use solidcore::surface::surface::p4::NoObject;
use solidcore::surface::surface::Surface;
pub use solidcore::sweep::api_brep::EdgeMatching;
use solidcore::sweep::api_brep::{
    create_curve_sweep_with_placements, create_rotational_sweep, CheckedLinearSweepProfile,
    CornerRefusal as KRefusal, OffsetCornerType, TaperExtrude,
};
use solidcore::sweep::api_surfaces::{
    create_loft_primitive, create_skin_primitive, create_skin_primitive_with_sources,
    create_skin_primitive_with_sources_and_ends, refuse_folded_wall, SkinSources,
};
use solidcore::sweep::directed;
use solidcore::sweep::extrude::{self as kextrude, Draft, ExtrudeTolerances};
use solidcore::sweep::past_face;
use solidcore::sweep::point_dome::dome_wall_net;
use solidcore::sweep::screw;
use solidcore::sweep::segments::{
    build_faces, line_placements, section_past_corner, segments_square_to, sweep_along_segments,
    sweep_round_closed_segments, turn_placements,
};
use solidcore::sweep::skin_ends::{SectionMatch, SkinEnd, SkinStarts};
use solidcore::sweep::skin_flat_walls::refuse_crossed_sections;
use solidcore::sweep::skin_round_walls::{arc_round_wall, walls_as_cylinders, RoundWall};
/// What becomes of a loft whose wall runs through itself, and the words such a loft is refused
/// with.
pub use solidcore::sweep::skin_through_stack::{LoftWalls, WALLS_CROSS};

/// Whether `e` refuses a loft because its walls run through each other ([`WALLS_CROSS`]).
#[must_use]
pub fn is_walls_cross(e: &Error) -> bool {
    matches!(e, Error::Refused { reason, .. } if *reason == WALLS_CROSS)
}

use solidcore::topology::brep::p1::ParallelProjectionOptions;
use solidcore::topology::brep::p3::new_brep;
use solidcore::topology::brep::p4::stitch_faces;
use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use solidcore::topology::brep::p8::{
    create_face_from_surface, create_planar_face_with_3d_curves,
    create_planar_faces_with_3d_curves, FaceBuildEnv,
};
use solidcore::topology::brep::planar_section::{PlanarSectionOptions, SectionOutputs};
use solidcore::topology::brep::validation::{
    check_brep, update_tolerances_after_boolean, CheckLevel,
};
use solidcore::topology::{Brep, FaceId};
use solidcore::SolidError;
use solidcore_convert as convert;

pub use solidcore::curve::arc::{Join, OnOneCircle};
/// Which comparison of a path the kernel left undecided ([`Error::PathUndecided`]).
pub use solidcore::curve::path::PathCheck;
pub use solidcore::geom::certified::Verdict;
/// The part of a drafted profile whose wall closes before the far end.
pub use solidcore::sweep::api_brep::ClosingPart;
/// Why [`DraftCorner::Curvature`] could not close a corner ([`Error::DraftCornerRefused`]): the
/// kernel's own reasons.
pub use solidcore::sweep::api_brep::TaperCornerRefusal as CornerRefusal;
/// A station map of [`skin_with_round_walls`]: a point `p` goes to `columns[0] p.x +
/// columns[1] p.y + columns[2] p.z + translation`.
pub use solidcore::sweep::skin_round_walls::StationMap;

/// A profile arc of [`skin_with_round_walls`]: its centre, its axis and its radius.
pub type ProfileArc = ([f64; 3], [f64; 3], f64);

use crate::body::{finish_closed, finish_proved, finish_under, Body, Contract, Expect, Outward};
use crate::error::status;
use crate::measure::centroidal_properties;
use crate::order::{self, Order};
use crate::session::{read_body, run, with_body};
use crate::{Error, Result};

/// A call's own refusal, else the value: as the kernel's calls answer inside [`run`].
type Out<T> = std::result::Result<T, Error>;

pub mod birail;
pub mod centerline;
pub mod controlled;
pub mod railed;
mod record;

/// A coordinate no larger than this (mm, 1000 km), so that the kernel's tolerances stay
/// meaningful.
pub const MAX_COORD: f64 = 1e9;

/// Most reals a curve list may hold.
pub const FLAT_MAX_LEN: usize = 1 << 27;

/// Most stations of one [`sweep_stations`].
pub const MAX_STATIONS: usize = 4096;

/// Most profile curves times stations of one [`sweep_stations`].
pub const MAX_STATION_CURVES: usize = 400_000;

/// Most curves one list may hold.
pub const MAX_CURVES: usize = 16_384;

/// Highest degree of a [`Curve::Nurbs`].
pub const CURVE_MAX_DEGREE: usize = 25;

/// Most control points of a [`Curve::Nurbs`].
pub const CURVE_MAX_POINTS: usize = 100_000;

/// The steepest draft an extrude takes, radians: just short of a quarter turn.
#[allow(
    clippy::float_arithmetic,
    reason = "an input bound ops chooses, not a geometric quantity"
)]
const DRAFT_LIMIT: f64 = PI / 2.0 - 1e-6;

/// The largest angle a revolve takes, radians: a whole turn, to rounding.
#[allow(
    clippy::float_arithmetic,
    reason = "an input bound ops chooses, not a geometric quantity"
)]
const TURN_LIMIT: f64 = std::f64::consts::TAU * (1.0 + 1e-12);

/// Most turns of a screw sweep: the kernel's, as many as its spans hold
/// (`sweep::screw::MAX_TURNS`).
pub const SCREW_MAX_TURNS: f64 = screw::MAX_TURNS;

/// Most pairs of a screw sweep's radial law.
pub const SCREW_MAX_LAW: usize = 1024;

/// The tolerances a sweep path is read with: ends, and a straight or round path's points from
/// its line or circle, within 1e-9; segments leaving in the direction the one before arrives
/// in within 1e-12 of parallel; lines longer than 1e-12; open when its ends are more than 1e-6
/// apart (and closed round when they meet within that).
const PATH: PathTolerances = PathTolerances {
    gap: 1e-9,
    turn: 1e-12,
    length: 1e-12,
    closed: 1e-6,
};

/// The tolerances a drafted profile is checked with: one loop to 1e-6, square to the direction
/// to 1e-9.
const DRAFT: ExtrudeTolerances = ExtrudeTolerances {
    loop_gap: 1e-6,
    parallel: 1e-9,
};

/// A 3D curve of a profile, path or section.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    /// From `start` to `end`.
    Line {
        /// Its start.
        start: [f64; 3],
        /// Its end.
        end: [f64; 3],
    },
    /// Counter-clockwise about the unit `axis` from angle `start` to `end` (radians,
    /// 0 < end - start <= 2 pi), angle 0 along the unit `reference` (square to `axis`).
    Arc {
        /// The centre.
        center: [f64; 3],
        /// The axis.
        axis: [f64; 3],
        /// The direction of angle 0.
        reference: [f64; 3],
        /// The radius.
        radius: f64,
        /// The start angle, radians.
        start: f64,
        /// The end angle, radians.
        end: f64,
    },
    /// Control points (x, y, z, weight > 0) and the clamped knot vector (points + degree + 1
    /// knots).
    Nurbs {
        /// The degree.
        degree: usize,
        /// The control points and weights.
        points: Vec<[f64; 4]>,
        /// The knots.
        knots: Vec<f64>,
    },
}

impl Curve {
    /// A planar profile segment placed on `plane` as a sweep curve.
    ///
    /// Lines and arcs stay analytic: a line keeps its two ends, and an arc keeps
    /// its centre, radius and angles, with a negative sweep expressed about the
    /// reversed normal. Cubic and higher Bézier segments become non-rational
    /// [`Curve::Nurbs`] curves; a conic becomes a rational quadratic NURBS that
    /// keeps its weight. Every control point is placed through the plane's
    /// sketch frame: `plane.x` is sketch x, `plane.y` is sketch y and
    /// `plane.origin` is sketch zero.
    ///
    /// Returns `None` for a zero-sweep arc, a conic whose weight is not finite
    /// and positive, and a Bézier whose degree is outside `1..=`[`solidcore_record::MAX_BEZIER_DEGREE`].
    #[must_use]
    pub fn from_seg2(
        segment: &solidcore_record::Seg2,
        plane: &solidcore_record::Plane,
    ) -> Option<Curve> {
        let v3 = |p: Point3| [p.x, p.y, p.z];
        // the kernel places the segment ([`solidcore::prism::profile::seg_on_frame`]); this
        // is its record, field for field
        Some(
            match kp::seg_on_frame(&convert::plane(plane), 0.0, &convert::seg2(segment))? {
                kp::PlacedSeg::Line { a, b } => Curve::Line {
                    start: v3(a),
                    end: v3(b),
                },
                kp::PlacedSeg::Arc {
                    center,
                    axis,
                    reference,
                    radius,
                    start,
                    end,
                } => Curve::Arc {
                    center: v3(center),
                    axis: v3(axis),
                    reference: v3(reference),
                    radius,
                    start,
                    end,
                },
                kp::PlacedSeg::Nurbs {
                    degree,
                    points,
                    knots,
                } => Curve::Nurbs {
                    degree,
                    points,
                    knots,
                },
            },
        )
    }
}

/// `radians` in degrees, for the kernel calls that take degrees: `radians * 180 / PI`.
#[allow(
    clippy::float_arithmetic,
    reason = "the kernel call takes degrees: a unit conversion, not geometry (ruled in #3145)"
)]
fn degrees(radians: f64) -> f64 {
    radians * 180.0 / PI
}

/// How a drafted [`extrude`] closes the gap its offset opens at a sharp corner of the profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DraftCorner {
    /// Each wall continues as itself (a line's plane, an arc's cone) until it meets its
    /// neighbour.
    #[default]
    Curvature,
    /// Each offset curve continues straight along its end tangent.
    Tangent,
    /// An arc about the corner.
    Round,
}

/// Which sweep a [`sweep_placed`] took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SweepRoute {
    /// The linear sweep along a path that is one line, its lines along one line to the zone
    /// tolerance joined first: exact for that line.
    Line,
    /// The rotational sweep along arcs proved about one axis: exact.
    Arc,
    /// The sweep piece by piece along lines and arcs proved end to end (open, or closed
    /// round a loop) and turning with it: exact.
    Segments,
    /// The kernel's curve sweep along the path joined into one curve, carried as the frame
    /// says. With [`SweepFrame::Translate`] it is exact for the joined curve; with
    /// [`SweepFrame::Follow`] or [`SweepFrame::Upright`] it is fitted to a tolerance and
    /// carries no certified bound (see [`sweep_placed`]).
    Curve(SweepFrame),
}

/// How the profile is carried along a [`sweep_placed`] path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SweepFrame {
    /// It turns with the path, keeping its attitude to the path's tangent: the path's
    /// rotation-minimising frame (exact along lines and arcs; the kernel's projection-normal
    /// frame along any other path, which the kernel brings back to its start round a closed
    /// one, so the sheet closes).
    Follow,
    /// It only moves along the path, keeping its orientation.
    Translate,
    /// It stays upright: square to the path, keeping the up direction (any length; the
    /// kernel makes it unit) made square to the path's tangent, so it turns only about the up
    /// direction as the path turns (a screen or a canopy along an outline). Drawn at the
    /// path's start, it is swept as drawn there. A path running along the up direction is
    /// refused.
    Upright([f64; 3]),
}

/// How the ends of a [`sweep_stations`] close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    /// Left open: the swept sheet.
    Open,
    /// Capped by the first and last sections: a closed solid.
    Capped,
    /// Joined: the last section lies on the first, the walls' ends glued to their starts.
    Joined,
}

/// An affine map: a point `x` goes to `m[0] x + m[1] y + m[2] z + t` (`m[i]` the image of
/// axis `i`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    /// The images of the axes.
    pub m: [[f64; 3]; 3],
    /// The translation.
    pub t: [f64; 3],
}

impl Affine {
    fn of(t: &Transform) -> Affine {
        let r = |i: usize| t.m.get(i).map_or([0.0; 3], |row| [row[0], row[1], row[2]]);
        Affine {
            m: [r(0), r(1), r(2)],
            t: r(3),
        }
    }

    fn transform(&self) -> Transform {
        let [x, y, z] = self.m;
        let row = |a: [f64; 3], w: f64| [a[0], a[1], a[2], w];
        Transform {
            m: [row(x, 0.0), row(y, 0.0), row(z, 0.0), row(self.t, 1.0)],
        }
    }
}

/// Every coordinate finite and within [`MAX_COORD`].
pub(crate) fn coord_ok(p: &[f64]) -> bool {
    p.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORD)
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn called<T>(r: solidcore::Result<T>) -> Out<T> {
    r.map_err(status)
}

/// The kernel's refusal of a number this family passed on as given (a direction, a segment's
/// ends: `solidcore::sweep::directed`) as [`Error::Argument`], any other error as its status.
fn directed_or_status(e: SolidError) -> Error {
    match e {
        SolidError::InvalidInput { operation, .. } if operation == directed::OP => Error::Argument,
        e => status(e),
    }
}

/// A kernel refusal of the arguments as [`Error::Argument`], any other error as its status.
fn argument_or_status(e: SolidError) -> Error {
    match e {
        SolidError::InvalidInput { .. } => Error::Argument,
        e => status(e),
    }
}

fn line(start: [f64; 3], end: [f64; 3]) -> Out<KCurve> {
    if !coord_ok(&start) || !coord_ok(&end) {
        return Err(Error::Argument);
    }
    directed::segment_apart(v3(start), v3(end), 1e-9)
        .map(KCurve::from)
        .map_err(directed_or_status)
}

/// An arc's definition as the kernel takes it.
fn definition(
    center: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    radius: f64,
    start: f64,
    end: f64,
) -> ArcDefinition {
    ArcDefinition {
        centre: v3(center),
        axis: v3(axis),
        reference: v3(reference),
        radius,
        start,
        end,
    }
}

/// An arc's piece: its curve made from its definition by the kernel ([`PathPiece::of_arc`]).
/// TODO(d0b44726f): an exact circle at bound 0 by its label until the kernel proves it.
fn arc(k: &Kernel, d: &ArcDefinition) -> Out<PathPiece> {
    let c = [d.centre.x, d.centre.y, d.centre.z];
    if !coord_ok(&c) || !(d.radius < MAX_COORD) || d.start.abs() > 1e6 {
        return Err(Error::Argument);
    }
    PathPiece::of_arc(k, d).map_err(argument_or_status)
}

fn nurbs(degree: usize, points: &[[f64; 4]], knots: &[f64]) -> Out<KCurve> {
    let count = points.len();
    if !(1..=CURVE_MAX_DEGREE).contains(&degree) || count < degree + 1 || count > CURVE_MAX_POINTS {
        return Err(Error::Argument);
    }
    let mut ps = Vec::new();
    let mut weights = Vec::new();
    let mut rational = false;
    for p in points {
        if !coord_ok(&p[..3]) || !p[3].is_finite() || !(p[3] > 1e-12 && p[3] < 1e12) {
            return Err(Error::Argument);
        }
        ps.push(Vec3::new(p[0], p[1], p[2]));
        weights.push(p[3]);
        rational = rational || p[3] != 1.0;
    }
    if knots.len() != count + degree + 1 || !knots.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    let (mut unique, mut mult): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
    for (i, &u) in knots.iter().enumerate() {
        match (i.checked_sub(1).and_then(|j| knots.get(j)), mult.last_mut()) {
            (Some(&prev), _) if u < prev => return Err(Error::Argument),
            (Some(&prev), Some(m)) if u == prev => *m += 1,
            _ => {
                unique.push(u);
                mult.push(1);
            }
        }
    }
    let (Some(&first), Some(&last), Some(&m0), Some(&m1)) =
        (unique.first(), unique.last(), mult.first(), mult.last())
    else {
        return Err(Error::Argument);
    };
    #[allow(
        clippy::float_arithmetic,
        reason = "an input check: the knots span more than 1e-12"
    )]
    let spans = last - first > 1e-12;
    if unique.len() < 2 || m0 != degree + 1 || m1 != degree + 1 || !spans {
        return Err(Error::Argument);
    }
    if mult
        .iter()
        .skip(1)
        .take(mult.len().saturating_sub(2))
        .any(|&m| m > degree)
    {
        return Err(Error::Argument);
    }
    let data = CanonicalData {
        dim: 3,
        degree,
        control_points: &ps,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &mult,
        knots: &unique,
        knot_type: KnotType::Unspecified,
        weights: rational.then_some(weights.as_slice()),
        trim: None,
    };
    called(BSplineCurve::create_canonical(&data)).map(KCurve::from)
}

/// A curve list made: each piece (an arc with its definition), and the curves alone.
struct Made {
    pieces: Vec<PathPiece>,
    curves: Vec<KCurve>,
}

impl Made {
    fn refs(&self) -> Vec<Option<&KCurve>> {
        self.curves.iter().map(Some).collect()
    }
}

/// The curves of a curve list. A list of none, more than [`MAX_CURVES`] or more reals than
/// [`FLAT_MAX_LEN`] is [`Error::Argument`].
fn parse(k: &Kernel, curves: &[Curve]) -> Out<Made> {
    if curves.is_empty() || curves.len() > MAX_CURVES {
        return Err(Error::Argument);
    }
    let mut reals = 0usize;
    let mut made = Made {
        pieces: Vec::new(),
        curves: Vec::new(),
    };
    for c in curves {
        let piece = match c {
            Curve::Line { start, end } => {
                reals += 6;
                PathPiece::of_curve(line(*start, *end)?)
            }
            Curve::Arc {
                center,
                axis,
                reference,
                radius,
                start,
                end,
            } => {
                reals += 12;
                if ![*radius, *start, *end].iter().all(|x| x.is_finite()) {
                    return Err(Error::Argument);
                }
                arc(
                    k,
                    &definition(*center, *axis, *reference, *radius, *start, *end),
                )?
            }
            Curve::Nurbs {
                degree,
                points,
                knots,
            } => {
                // (the degree, the counts and the knots are checked by `nurbs`)
                reals = reals
                    .saturating_add(points.len().saturating_mul(5))
                    .saturating_add(knots.len());
                if reals > FLAT_MAX_LEN {
                    return Err(Error::Argument);
                }
                PathPiece::of_curve(nurbs(*degree, points, knots)?)
            }
        };
        if reals > FLAT_MAX_LEN {
            return Err(Error::Argument);
        }
        made.curves.push(piece.curve().clone());
        made.pieces.push(piece);
    }
    Ok(made)
}

/// The kernel's curves of a curve list, as [`parse`] makes them, for the families outside this
/// module that take one (a face trimmed along curves on it, `crate::trim`).
pub(crate) fn kernel_curves(
    k: &Kernel,
    curves: &[Curve],
) -> std::result::Result<Vec<KCurve>, Error> {
    parse(k, curves).map(|made| made.curves)
}

/// Runs a call that makes a new body.
fn making(
    call: &'static str,
    f: impl FnOnce(&mut Kernel) -> solidcore::Result<Out<Brep>>,
) -> Result<Body> {
    run(call, f)?.map(Body::new)
}

/// [`making`], the new body keeping the proof its result test made ([`finish_proved`],
/// [`finish_under`]), so the next proved operation that takes it does not prove it again.
fn making_held(
    call: &'static str,
    f: impl FnOnce(&mut Kernel) -> solidcore::Result<Out<(Brep, Option<Outward>)>>,
) -> Result<Body> {
    run(call, f)?.map(|(b, proof)| Body::held(b, proof))
}

/// A curve list's own refusal inside a kernel call.
macro_rules! parsed {
    ($e:expr) => {
        match $e {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        }
    };
}

/// A sheet of planar faces bounded by the closed `loops` (`SmApiCreatePlanarFaces`).
///
/// # Errors
/// [`Error::Argument`] for a curve list refused; the kernel's status; [`Error::Empty`].
pub fn planar_faces(loops: &[Curve]) -> Result<Body> {
    making("planar_faces", |k| {
        let made = parsed!(parse(k, loops));
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        let region = b.infinite_region();
        // (the tolerance is not used: the kernel takes the B-rep's)
        let built = build_faces(&mut b, |b, fenv| {
            create_planar_faces_with_3d_curves(k, b, region, &made.curves, 0.01, fenv)
        });
        if let Err(e) = built {
            return Ok(Err(status(e)));
        }
        b.refresh_cached_topology();
        finish_closed(k, b, Expect::FACES)
    })
}

/// The model's zone tolerance, within which consecutive profile curves meet: the tolerance
/// the arcs of a straight extrusion's profile are compared with.
///
/// # Errors
/// Those of the session.
pub fn zone_tolerance() -> Result<f64> {
    run("zone_tolerance", |k| {
        Ok(context_zone_tol_3d(k, None, SmallTopoType::NormalSize))
    })
}

/// Whether the two ends of a sweep lie back to back in one plane and share area there: the
/// section `section` (its loops' segments one after another, the outer loop first) drawn on
/// `start`, where the sweep begins, and on `end`, where the path leaves it
/// ([`kp::sections_back_to_back`], at the model's zone tolerance, within which the two caps
/// are one plane to a boolean). Where they do, the sweep made in one piece has two caps over
/// the area they share, and the swept solid goes on through both: its caller builds it in two
/// stretches and joins them. `None` where the kernel leaves it undecided: two ends in one
/// plane, facing the same way, whose segments do not make closed loops or whose shared area
/// is not decided.
///
/// # Errors
/// Those of the session.
pub fn ends_back_to_back(
    section: &[solidcore_record::Seg2],
    start: &solidcore_record::Plane,
    end: &solidcore_record::Plane,
) -> Result<Option<bool>> {
    let tol = zone_tolerance()?;
    let segs: Vec<kp::Seg2> = section.iter().map(convert::seg2).collect();
    Ok(kp::sections_back_to_back(
        &segs,
        &convert::plane(start),
        &convert::plane(end),
        tol,
    ))
}

/// Whether two arcs of a curve list lie on one circle to `tol` (certified), and whether they
/// share a frame; `None` when either is no arc.
///
/// # Errors
/// [`Error::Argument`] for an arc without an axis or reference.
pub fn arcs_on_one_circle(a: &Curve, b: &Curve, tol: f64) -> Result<Option<OnOneCircle>> {
    let (Some(a), Some(b)) = (arc_definition(a), arc_definition(b)) else {
        return Ok(None);
    };
    arc::arcs_on_one_circle(&a, &b, tol)
        .map(Some)
        .map_err(argument_or_status)
}

/// Whether the end of curve `a` meets the start of curve `b` to `tol` (certified).
///
/// # Errors
/// [`Error::Argument`] for a curve refused; the kernel's error.
pub fn curves_meet(a: &Curve, b: &Curve, tol: f64) -> Result<Verdict> {
    run("curves_meet", |k| {
        let made = parsed!(parse(k, &[a.clone(), b.clone()]));
        let (Some(x), Some(y)) = (made.curves.first(), made.curves.get(1)) else {
            return Ok(Err(Error::Argument));
        };
        arc::curves_meet(k, x, y, tol).map(Ok)
    })?
}

/// The one arc of a run of arcs on one circle (end to end, proved to `tol`), open or round the
/// full circle with its seam as `join` says.
///
/// # Errors
/// [`Error::Argument`] for a run that is not arcs proved on one circle and end to end.
pub fn join_arcs(run_of: &[Curve], join: Join, tol: f64) -> Result<Curve> {
    run("join_arcs", |k| {
        let made = parsed!(parse(k, run_of));
        Ok(match arc::join_arcs(k, &made.pieces, join, tol) {
            Ok((d, _)) => Ok(Curve::Arc {
                center: [d.centre.x, d.centre.y, d.centre.z],
                axis: [d.axis.x, d.axis.y, d.axis.z],
                reference: [d.reference.x, d.reference.y, d.reference.z],
                radius: d.radius,
                start: d.start,
                end: d.end,
            }),
            Err(e) => Err(argument_or_status(e)),
        })
    })?
}

/// `profile` with each run of consecutive arcs on one circle made one arc ([`join_arcs`]), so
/// that the run's wall is one face as a single arc's is: a circle drawn in pieces (split where
/// another curve ends on it) sweeps the one cylinder it lies on, not a face per piece meeting
/// the next along a line that is no edge of the shape.
///
/// The profile's loops are its runs of curves end to end ([`curves_meet`] to `tol`), each
/// closed where its last curve meets its first. Two consecutive arcs of a loop join where they
/// meet end to end and lie on one circle ([`arcs_on_one_circle`]), both proved to `tol`; a
/// verdict the kernel leaves undecided joins nothing. A run that is its whole loop is the full
/// circle, its seam at angle 0 of the pieces' frame when they share one, else at the middle of
/// the longest piece ([`Join`]); any other run is the open arc through its pieces. A run the
/// kernel's join refuses stays as its pieces. Every other curve is as given, in order.
///
/// # Errors
/// [`Error::Argument`] for a curve list refused; the kernel's error.
pub fn join_circle_runs(profile: &[Curve], tol: f64) -> Result<Vec<Curve>> {
    circle_runs_joined(profile, tol, false)
}

/// [`join_circle_runs`] for the loops round one planar region: arcs stay apart where another
/// curve of the profile starts or ends at their joint too. Loops that touch there (two holes in
/// a line) bound the region as one loop, which needs a vertex at that point; an arc drawn through
/// it, or a circle with its seam elsewhere, leaves two loops of a face touching, and that face
/// is not valid. A circle touched at one point only is the full circle with its seam there. A line
/// or arc touched between its ends (a round hole against the side of a slot) is cut there first
/// ([`arc::cuts_where_touching`]).
///
/// # Errors
/// [`join_circle_runs`]'s.
pub fn join_circle_runs_of_region(profile: &[Curve], tol: f64) -> Result<Vec<Curve>> {
    circle_runs_joined(&cut_where_touching(profile, tol), tol, true)
}

/// `profile` with each line and arc cut where another touches it between its ends. One with a
/// curve that is no line or arc of its kind (no length, no axis) is as given: reading it reports
/// that.
fn cut_where_touching(profile: &[Curve], tol: f64) -> Vec<Curve> {
    let arcs: Vec<Option<ArcDefinition>> = profile.iter().map(arc_definition).collect();
    let pieces: Vec<Option<FlatPiece<'_>>> = profile
        .iter()
        .zip(&arcs)
        .map(|(c, arc)| match c {
            Curve::Line { start, end } => Some(FlatPiece::Line([v3(*start), v3(*end)])),
            _ => arc.as_ref().map(FlatPiece::Arc),
        })
        .collect();
    let Ok(cuts) = arc::cuts_where_touching(&pieces, tol) else {
        return profile.to_vec();
    };
    let mut out = Vec::with_capacity(profile.len());
    for (c, cuts) in profile.iter().zip(cuts) {
        let mut rest = c.clone();
        for cut in cuts {
            let mut before = rest.clone();
            match (&mut before, &mut rest) {
                (Curve::Line { end, .. }, Curve::Line { start, .. }) => {
                    *end = [cut.point.x, cut.point.y, cut.point.z];
                    *start = *end;
                }
                (Curve::Arc { end, .. }, Curve::Arc { start, .. }) => {
                    *end = cut.at;
                    *start = *end;
                }
                _ => continue,
            }
            out.push(before);
        }
        out.push(rest);
    }
    out
}

/// [`join_circle_runs`], or with `region` [`join_circle_runs_of_region`].
fn circle_runs_joined(profile: &[Curve], tol: f64, region: bool) -> Result<Vec<Curve>> {
    run("join_circle_runs", |k| {
        let made = parsed!(parse(k, profile));
        let n = made.curves.len();
        let mut ends = Vec::new();
        if region {
            for c in &made.curves {
                ends.push(c.ends(k)?);
            }
        }
        let meets = |i: usize, j: usize| -> solidcore::Result<bool> {
            Ok(match (made.curves.get(i), made.curves.get(j)) {
                (Some(a), Some(b)) => arc::curves_meet(k, a, b, tol)? == Verdict::Yes,
                _ => false,
            })
        };
        let circle = |i: usize, j: usize| -> solidcore::Result<Option<OnOneCircle>> {
            match (
                made.pieces.get(i).and_then(PathPiece::arc),
                made.pieces.get(j).and_then(PathPiece::arc),
            ) {
                (Some(a), Some(b)) => arc::arcs_on_one_circle(a, b, tol).map(Some),
                _ => Ok(None),
            }
        };
        let joins = |i: usize, j: usize| -> solidcore::Result<bool> {
            Ok(meets(i, j)?
                && circle(i, j)?.is_some_and(|c| c.circle == Verdict::Yes)
                && !(region && arc::others_at_joint(&ends, i, j, tol)))
        };
        // The one arc of the pieces `run` (indices of `profile`), as `join` says; `None` where
        // the kernel's join refuses it.
        let joined = |run: &[usize], join: Join| -> solidcore::Result<Option<Curve>> {
            let pieces: Vec<PathPiece> = run
                .iter()
                .filter_map(|&i| made.pieces.get(i).cloned())
                .collect();
            Ok(match arc::join_arcs(k, &pieces, join, tol) {
                Ok((d, _)) => Some(Curve::Arc {
                    center: [d.centre.x, d.centre.y, d.centre.z],
                    axis: [d.axis.x, d.axis.y, d.axis.z],
                    reference: [d.reference.x, d.reference.y, d.reference.z],
                    radius: d.radius,
                    start: d.start,
                    end: d.end,
                }),
                Err(SolidError::InvalidInput { .. }) => None,
                Err(e) => return Err(e),
            })
        };
        let given = |run: &[usize]| -> Vec<Curve> {
            run.iter()
                .filter_map(|&i| profile.get(i).cloned())
                .collect()
        };
        let mut out = Vec::with_capacity(n);
        let mut first = 0;
        while first < n {
            // the loop from `first`: its curves end to end until one ends at its start
            let mut last = first;
            while last + 1 < n && !meets(last, first)? && meets(last, last + 1)? {
                last += 1;
            }
            let len = last - first + 1;
            let closed = meets(last, first)?;
            let at = |j: usize| first + j % len;
            // whether two of the loop's arcs go on on one circle
            let mut any = false;
            let mut j = 0;
            while !any && (j + 1 < len || (closed && len > 1 && j < len)) {
                any = joins(at(j), at(j + 1))?;
                j += 1;
            }
            if !any {
                out.extend(given(&(first..=last).collect::<Vec<_>>()));
                first = last + 1;
                continue;
            }
            // a run starts where its curve does not go on from the one before it round the loop
            let mut begin = 0;
            if closed {
                while begin < len && joins(at(begin + len - 1), at(begin))? {
                    begin += 1;
                }
            }
            if begin == len {
                // the whole loop: the full circle, its seam where the pieces' shared frame
                // starts, else at the middle of the longest
                let run: Vec<usize> = (first..=last).collect();
                let mut one_frame = true;
                for &i in &run {
                    one_frame =
                        one_frame && circle(first, i)?.is_some_and(|c| c.frame == Verdict::Yes);
                }
                let join = if one_frame {
                    Join::ClosedAtFrameStart
                } else {
                    Join::ClosedAtMiddleOfLongest
                };
                match joined(&run, join)? {
                    Some(c) => out.push(c),
                    None => out.extend(given(&run)),
                }
            } else {
                let mut kk = 0;
                while kk < len {
                    // the arcs from here round the loop that go on on its circle
                    let mut m = 1;
                    while kk + m < len && joins(at(begin + kk + m - 1), at(begin + kk + m))? {
                        m += 1;
                    }
                    let run: Vec<usize> = (0..m).map(|x| at(begin + kk + x)).collect();
                    if m == 1 {
                        out.extend(given(&run));
                    } else {
                        let (from, to) = (at(begin + kk), at(begin + kk + m - 1));
                        let join = if region && meets(to, from)? {
                            Join::ClosedAtRunStart
                        } else {
                            Join::Open
                        };
                        match joined(&run, join)? {
                            Some(c) => out.push(c),
                            None => out.extend(given(&run)),
                        }
                    }
                    kk += m;
                }
            }
            first = last + 1;
        }
        Ok(Ok(out))
    })?
}

fn arc_definition(c: &Curve) -> Option<ArcDefinition> {
    match c {
        Curve::Arc {
            center,
            axis,
            reference,
            radius,
            start,
            end,
        } => Some(definition(
            *center, *axis, *reference, *radius, *start, *end,
        )),
        _ => None,
    }
}

/// Join contiguous pieces of the same circular profile arc before sweeping one wall over them.
///
/// Only arcs with identical circle definitions are candidates. The kernel's round-path query
/// must certify the whole run on its first circle, including its accumulated end angles.
/// Other curves and runs not certified are kept as given. Closed loops are handled separately,
/// including runs crossing a loop's starting index. A single curve keeps its seam unchanged.
/// Callers retain the original profile for construction history.
///
/// # Errors
/// [`Error::Argument`] for invalid or oversized curve lists; errors of the kernel queries and
/// arc construction.
pub fn join_profile_arcs(profile: &[Curve]) -> Result<Vec<Curve>> {
    fn same_circle(a: &Curve, b: &Curve) -> bool {
        matches!((a, b), (
            Curve::Arc { center: a, axis: u, reference: x, radius: r, .. },
            Curve::Arc { center: b, axis: v, reference: y, radius: s, .. }
        ) if a == b && u == v && x == y && r == s)
    }
    run("join_profile_arcs", |k| {
        let made = parsed!(parse(k, profile));
        let tol = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
        let piece = |i: usize| {
            made.pieces
                .get(i)
                .ok_or_else(|| SolidError::invalid_input("join_profile_arcs", "piece out of range"))
        };
        let meets = |i, j| {
            arc::curves_meet(k, piece(i)?.curve(), piece(j)?.curve(), tol).map(Verdict::is_yes)
        };
        let joins = |i, j| -> solidcore::Result<bool> {
            Ok(
                matches!(profile.get(i).zip(profile.get(j)), Some((a, b)) if same_circle(a, b))
                    && meets(i, j)?,
            )
        };
        let mut out = Vec::new();
        let mut first = 0;
        while first < profile.len() {
            let mut last = first;
            while last + 1 < profile.len() && !meets(last, first)? && meets(last, last + 1)? {
                last += 1;
            }
            let len = last - first + 1;
            let at = |i: usize| first + i % len;
            let mut begin = 0;
            if len > 1 && meets(last, first)? {
                while begin < len && joins(at(begin + len - 1), at(begin))? {
                    begin += 1;
                }
                if begin == len {
                    begin = 0;
                }
            }
            let mut loop_out = Vec::new();
            let mut merged = false;
            let mut used = 0;
            while used < len {
                let mut count = 1;
                while used + count < len
                    && joins(at(begin + used + count - 1), at(begin + used + count))?
                {
                    count += 1;
                }
                let indices = (0..count).map(|j| at(begin + used + j));
                if count > 1 {
                    let pieces = indices
                        .clone()
                        .map(|i| piece(i).cloned())
                        .collect::<solidcore::Result<Vec<_>>>()?;
                    let tolerances = PathTolerances { gap: tol, ..PATH };
                    if matches!(
                        path::path_as_arc(k, &pieces, &tolerances)?,
                        PathShape::Is(_)
                    ) {
                        let (d, _) = arc::join_arcs(k, &pieces, Join::Open, tol)?;
                        loop_out.push(Curve::Arc {
                            center: [d.centre.x, d.centre.y, d.centre.z],
                            axis: [d.axis.x, d.axis.y, d.axis.z],
                            reference: [d.reference.x, d.reference.y, d.reference.z],
                            radius: d.radius,
                            start: d.start,
                            end: d.end,
                        });
                        merged = true;
                    } else {
                        loop_out.extend(indices.filter_map(|i| profile.get(i)).cloned());
                    }
                } else {
                    loop_out.extend(indices.filter_map(|i| profile.get(i)).cloned());
                }
                used += count;
            }
            if merged {
                out.extend(loop_out);
            } else {
                out.extend(profile.get(first..=last).into_iter().flatten().cloned());
            }
            first = last + 1;
        }
        Ok(Ok(out))
    })?
}

/// The planar `profile` extruded `distance` along `direction` (any length; square to the
/// profile's plane), straight (`draft` 0) or drafted (`draft` radians; positive inward), its
/// corners closed by `corner`. The arcs of a straight extrusion's profile are taken as given:
/// an application that wants a circle drawn in pieces to sweep one wall joins them first
/// ([`join_arcs`]).
///
/// # Errors
/// [`Error::Argument`] for a number or curve list refused, or a drafted profile not one closed
/// loop square to the direction; [`Error::DraftCornerRefused`] for a refused corner; the kernel's status;
/// [`Error::Empty`], [`Error::NotSolid`].
pub fn extrude(
    profile: &[Curve],
    direction: [f64; 3],
    distance: f64,
    draft: f64,
    corner: DraftCorner,
    cap: bool,
) -> Result<Body> {
    if !distance.is_finite()
        || !(distance > 1e-9 && distance < MAX_COORD)
        || !draft.is_finite()
        || draft.abs() >= DRAFT_LIMIT
    {
        return Err(Error::Argument);
    }
    let build =
        |matching| extrude_matching(profile, direction, distance, draft, corner, cap, matching);
    if draft == 0.0 || !cap || corner == DraftCorner::Round {
        return build(EdgeMatching::Wide);
    }
    narrowest_cap_kept(build, |made| match made {
        Ok(body) => body
            .check(crate::CheckLevel::All)
            .is_ok_and(|c| c.is_valid()),
        Err(e) => matches!(
            e,
            Error::Argument
                | Error::DraftCornerRefused { .. }
                | Error::Cancelled
                | Error::Unported(_)
        ),
    })
}

/// [`extrude`] with a draft's walls matched one way ([`EdgeMatching`]).
fn extrude_matching(
    profile: &[Curve],
    direction: [f64; 3],
    distance: f64,
    draft: f64,
    corner: DraftCorner,
    cap: bool,
    matching: EdgeMatching,
) -> Result<Body> {
    making("extrude", |k| {
        let made = parsed!(parse(k, profile));
        let drafted = (draft != 0.0).then(|| Draft {
            angle_deg: degrees(draft),
            corner: match corner {
                DraftCorner::Curvature => OffsetCornerType::CurveExtension,
                DraftCorner::Tangent => OffsetCornerType::LinearExtension,
                DraftCorner::Round => OffsetCornerType::FilletCorner,
            },
        });
        let expect = if cap { Expect::SOLID } else { Expect::FACES };
        match kextrude::extrude_matching(
            k,
            &made.curves,
            v3(direction),
            distance,
            drafted,
            cap,
            &DRAFT,
            matching,
        ) {
            Ok(TaperExtrude::Solid(r)) => finish_closed(k, r, expect),
            Ok(TaperExtrude::Refused(r)) => Ok(Err(refused(r))),
            Err(SolidError::InvalidInput { operation, .. }) if operation == kextrude::OP => {
                Ok(Err(Error::Argument))
            }
            Err(e) => Ok(Err(status(e))),
        }
    })
}

/// A drafted solid whose far cap may be about as narrow as the tolerance (#32256), made by
/// `build` with its walls' edges matched one way or the other. Matched as any faces' are
/// ([`EdgeMatching::Wide`]), the sides of such a cap are taken for one another: mostly the cap
/// then closes to an edge or a point within the tolerance, and that solid is the result. Where
/// it does not stand, it is built once more with the edges matched within the tolerance itself
/// ([`EdgeMatching::Exact`]), which keeps the cap. Where that does not stand either, or its cap
/// is a point to everything that reads the solid later ([`has_point_face`]), the first outcome is
/// the result.
///
/// `stands` says whether an outcome is final: a solid valid in the form the caller keeps, or an
/// error the other matching cannot mend (a refused corner, a cancellation).
pub fn narrowest_cap_kept<E>(
    build: impl Fn(EdgeMatching) -> std::result::Result<Body, E>,
    stands: impl Fn(&std::result::Result<Body, E>) -> bool,
) -> std::result::Result<Body, E> {
    let wide = build(EdgeMatching::Wide);
    if stands(&wide) {
        return wide;
    }
    let exact = build(EdgeMatching::Exact);
    let whole = exact
        .as_ref()
        .is_ok_and(|body| has_point_face(body).is_ok_and(|found| !found));
    if whole && stands(&exact) {
        exact
    } else {
        wide
    }
}

/// [`kextrude::has_point_face`] of `body`.
fn has_point_face(body: &Body) -> Result<bool> {
    read_body("point faces", body, kextrude::has_point_face)
}

/// A refused draft corner: [`Error::DraftCornerRefused`], always, with the corner's point when
/// it is finite.
fn refused(r: KRefusal) -> Error {
    let at = [r.corner.x, r.corner.y, r.corner.z];
    Error::DraftCornerRefused {
        why: r.reason,
        at: at.iter().all(|x| x.is_finite()).then_some(at),
    }
}

/// The planar `profile` turned `angle` radians (0 < angle <= 2 pi) right-handed about the axis
/// through `origin` along `axis` (`SmApiCreateRotationalSweep`).
///
/// # Errors
/// [`Error::Argument`] for a number or curve list refused; the kernel's status;
/// [`Error::Empty`], [`Error::NotSolid`].
pub fn revolve(
    profile: &[Curve],
    origin: [f64; 3],
    axis: [f64; 3],
    angle: f64,
    cap: bool,
) -> Result<Body> {
    if !coord_ok(&origin) || !angle.is_finite() || !(angle > 1e-9 && angle <= TURN_LIMIT) {
        return Err(Error::Argument);
    }
    making("revolve", |k| {
        let made = parsed!(parse(k, profile));
        // a whole turn at most
        let degrees = degrees(angle).min(360.0);
        match directed::revolve(k, &made.refs(), v3(origin), v3(axis), degrees, cap) {
            Ok(r) => finish_closed(k, r, if cap { Expect::SOLID } else { Expect::FACES }),
            Err(e) => Ok(Err(directed_or_status(e))),
        }
    })
}

/// A curve's B-spline (lines and circles are B-splines too); `None` for another kind.
fn bspline(c: &KCurve) -> solidcore::Result<Option<BSplineCurve>> {
    Ok(match c.kind() {
        CurveKind::BSpline(b) => Some(b.clone()),
        CurveKind::Line(l) => Some(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Some(e.base().clone()),
        _ => None,
    })
}

/// A path of end-to-end curves as one B-spline (the curve sweep takes one curve); `None` for a
/// curve with no B-spline form. Each run of collinear lines is joined into one line first
/// ([`join_collinear_path_lines`]), so the walls swept along it have no hidden knot. The run is
/// that line to `ZONE_TOL_3D`, the brep tolerance the curve sweep joins a profile's collinear
/// lines to. The kernel's error of the join is returned as it is.
fn one_bspline(path: &[KCurve]) -> solidcore::Result<Option<BSplineCurve>> {
    let mut parts = Vec::new();
    for c in path {
        let Some(b) = bspline(c)? else {
            return Ok(None);
        };
        parts.push(b);
    }
    let mut parts = join_collinear_path_lines(&parts, ZONE_TOL_3D)?;
    if parts.len() == 1 {
        return Ok(parts.pop());
    }
    BSplineCurve::create_path_by_joining(&mut parts).map(Some)
}

/// [`one_bspline`], a curve with no B-spline form [`Error::Argument`] and the join's error its
/// status.
fn joined(path: &[KCurve]) -> Out<BSplineCurve> {
    match one_bspline(path) {
        Ok(Some(b)) => Ok(b),
        Ok(None) => Err(Error::Argument),
        Err(e) => Err(status(e)),
    }
}

/// The identity placements of a sweep that has not run.
fn unplaced() -> [Affine; 3] {
    [Affine::of(&Transform::IDENTITY); 3]
}

/// [`Error::SectionPastCorner`] for a section (the profile's pieces) that the kernel proves to
/// reach past the centre of an arc of the path of `segments`, carried along it turning with it
/// ([`section_past_corner`], for a section square to the path to the tolerance a drafted
/// profile is read square with); `None` for one that does not.
fn past_corner(
    k: &Kernel,
    section: &[PathPiece],
    segments: &[path::Segment],
) -> solidcore::Result<Option<Error>> {
    let past = section_past_corner(k, section, segments, DRAFT.parallel)?;
    Ok(past.map(|p| Error::SectionPastCorner {
        piece: p.segment,
        reach: p.reach,
        radius: p.radius,
    }))
}

/// [`past_corner`] along `path` when it is lines and arcs end to end, open
/// ([`path::path_as_segments`]) or closed ([`path::path_as_closed_segments`]), and not arcs
/// about one axis ([`path::path_as_arc`]: a revolve, whose section may lie wholly past the
/// axis); `None` for any other path.
fn past_corner_along(
    k: &Kernel,
    section: &[PathPiece],
    path: &[PathPiece],
) -> solidcore::Result<Option<Error>> {
    past_corner_where(k, section, path, |_| true)
}

/// [`past_corner_along`] for a sweep kept upright about `up` ([`SweepFrame::Upright`]), along a
/// path of lines and arcs lying square to `up` ([`segments_square_to`], to [`DRAFT`]'s parallel
/// tolerance). There the upright frame turns the section about `up` as the path turns, as
/// [`SweepFrame::Follow`] does, so the section carried round each arc is the same and passes
/// its centre the same way (tangency-labs/solidcraft#23824). `None` for any other path: off that
/// plane the upright section no longer turns with the path, and the test does not apply.
fn past_corner_upright(
    k: &Kernel,
    section: &[PathPiece],
    path: &[PathPiece],
    up: Vec3,
) -> solidcore::Result<Option<Error>> {
    past_corner_where(k, section, path, |segs| {
        segments_square_to(segs, up, DRAFT.parallel)
    })
}

/// [`past_corner`] along `path` as [`past_corner_along`] takes it, when its segments pass
/// `keep`; `None` for any other path.
fn past_corner_where(
    k: &Kernel,
    section: &[PathPiece],
    path: &[PathPiece],
    keep: impl Fn(&[path::Segment]) -> bool,
) -> solidcore::Result<Option<Error>> {
    if path::path_as_arc(k, path, &PATH)? != PathShape::Not {
        return Ok(None);
    }
    let segs = match path::path_as_segments(k, path, &PATH)? {
        PathShape::Is(segs) => segs,
        _ => match path::path_as_closed_segments(k, path, &PATH)? {
            PathShape::Is(segs) => segs,
            _ => return Ok(None),
        },
    };
    if !keep(&segs) {
        return Ok(None);
    }
    past_corner(k, section, &segs)
}

/// [`past_corner_along`] for a sweep with `frame`: any such path turning with it
/// ([`SweepFrame::Follow`]), one square to the up direction kept upright
/// ([`past_corner_upright`]); `None` for a section that only moves along it
/// ([`SweepFrame::Translate`]), which does not turn round the arcs.
fn past_corner_framed(
    k: &Kernel,
    section: &[PathPiece],
    path: &[PathPiece],
    frame: SweepFrame,
) -> solidcore::Result<Option<Error>> {
    match frame {
        SweepFrame::Follow => past_corner_along(k, section, path),
        SweepFrame::Upright(u) => past_corner_upright(k, section, path, v3(u)),
        SweepFrame::Translate => Ok(None),
    }
}

/// `profile` swept round `path` turning with it ([`SweepFrame::Follow`]), when the path is one
/// [`sweep_placed`] sweeps piece by piece round a closed loop: lines and arcs proved end to end
/// round one closed loop, each joining the next (and the last the first) tangentially, and not
/// arcs about one axis (those are the rotational sweep). Then the solid (with `cap`; else the
/// sheet), as [`sweep_placed`] gives it along that path, with the motions that placed the profile
/// at the start, half way round and back at the start; `None` for any other path or a curve list
/// refused, which [`sweep_placed`] answers. For a caller with a sweep of its own along the other
/// paths, so that round a closed path of lines and arcs both sweep the same way.
///
/// Round a closed path each closed loop of the profile sweeps a tube closing on itself, with no
/// cap to join an outline to its holes: so for a solid each loop is swept on its own and the
/// holes' tubes (the loops after the first, in the profile's order) are taken from the first's.
///
/// # Errors
/// The kernel's status; [`Error::NotSolid`] for walls that do not close into a solid with `cap`;
/// [`Error::SectionPastCorner`] for a profile, square to the path where it starts, reaching past
/// the centre of an arc of the path;
/// the boolean's errors taking a hole's tube away.
pub fn sweep_round_closed_path(
    profile: &[Curve],
    path: &[Curve],
    cap: bool,
) -> Result<Option<(Body, [Affine; 3])>> {
    let made = run("sweep_round_closed_path", |k| {
        let (Ok(made), Ok(along)) = (parse(k, profile), parse(k, path)) else {
            return Ok(None);
        };
        let lines: Vec<&KCurve> = along.curves.iter().collect();
        if path::path_as_line(k, &lines, &PATH)? != PathShape::Not
            || path::path_as_arc(k, &along.pieces, &PATH)? != PathShape::Not
        {
            return Ok(None);
        }
        let PathShape::Is(segs) = path::path_as_closed_segments(k, &along.pieces, &PATH)? else {
            return Ok(None);
        };
        if let Some(e) = past_corner(k, &made.pieces, &segs)? {
            return Ok(Some(Err(e)));
        }
        let groups = if cap {
            loops_of(k, &made.curves)?
        } else {
            std::iter::once(0..made.curves.len()).collect()
        };
        let mut tubes = Vec::with_capacity(groups.len());
        for g in groups {
            let Some(curves) = made.curves.get(g) else {
                return Ok(Some(Err(Error::Argument)));
            };
            match round_closed_segments(k, curves, &segs, cap)? {
                Ok(t) => tubes.push(t),
                Err(e) => return Ok(Some(Err(e))),
            }
        }
        Ok(Some(Ok(tubes)))
    })?;
    let tubes = match made {
        None => return Ok(None),
        Some(r) => r?,
    };
    let mut tubes = tubes.into_iter();
    let Some((first, proof, placed)) = tubes.next() else {
        return Err(Error::Argument);
    };
    // the first loop's tube keeps the proof its result test made, as `sweep_placed`'s other
    // routes do, and each hole's tube is taken away under a proved contract, so the holed solid
    // is proved too (the curve sweep's holed solid is)
    let mut whole = Body::held(first, proof);
    for (hole, hole_proof, _) in tubes {
        whole = match crate::boolean::boolean_with(
            whole,
            Body::held(hole, hole_proof),
            crate::BooleanOp::Subtract,
            Contract::Proved,
        )? {
            Some(b) => b,
            None => return Err(Error::Empty),
        };
    }
    Ok(Some((whole, placed)))
}

/// The runs of `curves` that each close a loop, in order: each run's curves proved end to end,
/// the last's end proved to meet the first's start (to the path gap). One run of all of them
/// when they do not split into closed loops.
fn loops_of(k: &Kernel, curves: &[KCurve]) -> solidcore::Result<Vec<std::ops::Range<usize>>> {
    let mut out = Vec::new();
    let mut from = 0;
    for (i, c) in curves.iter().enumerate() {
        let Some(first) = curves.get(from) else {
            break;
        };
        if arc::curves_meet(k, c, first, PATH.gap)?.is_yes() {
            out.push(from..i + 1);
            from = i + 1;
        }
    }
    if from != curves.len() || out.is_empty() {
        return Ok(std::iter::once(0..curves.len()).collect());
    }
    Ok(out)
}

/// One loop's tube round a closed path: its walls, the proof its result test made and the
/// motions that placed the profile.
type Tube = (Brep, Option<Outward>, [Affine; 3]);

/// The profile's `curves` swept round the closed `segments` ([`sweep_round_closed_segments`]),
/// finished as a solid with `cap` (else a sheet), with the proof its result test made and its
/// motions.
fn round_closed_segments(
    k: &mut Kernel,
    curves: &[KCurve],
    segs: &[path::Segment],
    cap: bool,
) -> solidcore::Result<Out<Tube>> {
    let expect = if cap { Expect::SOLID } else { Expect::FACES };
    match sweep_round_closed_segments(k, curves, segs, cap, &PATH) {
        Ok((b, motions)) => Ok(finish_proved(k, b, expect)?
            .map(|(b, proof)| (b, proof, motions.map(|t| Affine::of(&t))))),
        Err(e) => Ok(Err(status(e))),
    }
}

/// [`Error::Argument`] for an up direction that is not finite.
fn frame_ok(frame: SweepFrame) -> Result<()> {
    match frame {
        SweepFrame::Upright(u) if !u.iter().all(|x| x.is_finite()) => Err(Error::Argument),
        _ => Ok(()),
    }
}

/// A path's exact sweep: the swept B-rep with the proof its result test made, the motions that
/// placed the profile at the start, half way and the end, and the route.
struct ExactSweep {
    swept: (Brep, Option<Outward>),
    placed: [Affine; 3],
    route: SweepRoute,
}

/// A path's exact sweep, when it has one ([`exact_open_sweep`]).
enum ExactOpen {
    /// The sweep.
    Swept(Box<ExactSweep>),
    /// None of the exact open shapes, with the first comparison left undecided, if any.
    Not(Option<PathDoubt>),
}

/// A path of lines proved to meet that run one way along one line to `ZONE_TOL_3D`, as the line
/// from its start to its end: the curve sweep's rule for a path's collinear lines
/// ([`join_collinear_path_lines`], [`one_bspline`]). `None` for any other path.
fn joined_line(k: &Kernel, path: &[KCurve]) -> solidcore::Result<Option<KCurve>> {
    let mut parts = Vec::new();
    for c in path {
        let CurveKind::Line(l) = c.kind() else {
            return Ok(None);
        };
        parts.push(l.base_with_nurb()?.into_owned());
    }
    for (a, b) in path.iter().zip(path.iter().skip(1)) {
        if !arc::curves_meet(k, a, b, PATH.gap)?.is_yes() {
            return Ok(None);
        }
    }
    let joined = join_collinear_path_lines(&parts, ZONE_TOL_3D)?;
    let (Some(first), Some(last), [_]) = (path.first(), path.last(), joined.as_slice()) else {
        return Ok(None);
    };
    let (start, end) = (first.ends(k)?.start, last.ends(k)?.end);
    directed::segment_apart(start, end, PATH.length).map(|l| Some(KCurve::from(l)))
}

/// Whether a path is one line ([`path::path_as_line`]), its collinear lines joined first
/// ([`joined_line`]): so the sweep along them ends where the path does, with one wall a curve.
fn one_line(k: &Kernel, path: &[KCurve]) -> solidcore::Result<PathShape<LinePath>> {
    match joined_line(k, path)? {
        Some(line) => path::path_as_line(k, &[&line], &PATH),
        None => path::path_as_line(k, &path.iter().collect::<Vec<_>>(), &PATH),
    }
}

/// The exact sweep of a profile along an open path: the linear sweep along a path that is one
/// line ([`one_line`]), and with [`SweepFrame::Follow`] the rotational sweep along arcs proved
/// about one axis and the sweep piece by piece along lines and arcs proved end to end; the
/// result under `contract`.
fn exact_open_sweep(
    k: &mut Kernel,
    made: &Made,
    along: &Made,
    frame: SweepFrame,
    cap: bool,
    contract: Contract,
) -> solidcore::Result<Out<ExactOpen>> {
    let expect = if cap { Expect::SOLID } else { Expect::FACES };
    let refs = made.refs();
    let mut doubt: Option<PathDoubt> = None;
    let (swept, placed, route) = 'swept: {
        match one_line(k, &along.curves)? {
            PathShape::Is(l) => {
                let r = CheckedLinearSweepProfile::check(k, &refs)
                    .and_then(|checked| checked.sweep(k, &refs, l.direction, l.length, cap));
                break 'swept (r, line_placements(l.direction, l.length), SweepRoute::Line);
            }
            PathShape::Undecided(d) => doubt = Some(d),
            PathShape::Not => {}
        }
        if frame != SweepFrame::Follow {
            return Ok(Ok(ExactOpen::Not(doubt)));
        }
        match path::path_as_arc(k, &along.pieces, &PATH)? {
            PathShape::Is(a) => {
                // a whole turn at most
                let degrees = degrees(a.angle).min(360.0);
                let r = create_rotational_sweep(k, &refs, a.centre, a.axis, degrees, cap);
                let Ok(placed) = turn_placements(a.centre, a.axis, degrees) else {
                    return Ok(Err(Error::Argument));
                };
                break 'swept (r, placed, SweepRoute::Arc);
            }
            PathShape::Undecided(d) => doubt = doubt.or(Some(d)),
            PathShape::Not => {}
        }
        match path::path_as_segments(k, &along.pieces, &PATH)? {
            PathShape::Is(segs) => {
                // past an arc's centre the walls turn back through each other: no solid, but a
                // sheet is still each curve's walls end to end
                if cap {
                    if let Some(e) = past_corner(k, &made.pieces, &segs)? {
                        return Ok(Err(e));
                    }
                }
                match sweep_along_segments(k, &made.curves, &segs, cap, &PATH) {
                    Ok((b, placed)) => break 'swept (Ok(b), placed, SweepRoute::Segments),
                    Err(e) => return Ok(Err(status(e))),
                }
            }
            PathShape::Undecided(d) => doubt = doubt.or(Some(d)),
            PathShape::Not => {}
        }
        return Ok(Ok(ExactOpen::Not(doubt)));
    };
    let swept = match swept {
        Ok(b) => finish_under(k, b, expect, contract)?,
        Err(e) => Err(status(e)),
    };
    let placed = placed.map(|t| Affine::of(&t));
    Ok(swept.map(|swept| {
        ExactOpen::Swept(Box::new(ExactSweep {
            swept,
            placed,
            route,
        }))
    }))
}

/// `profile` swept along `path` when [`sweep_placed`] sweeps it exactly from the path's start to
/// its end: a path that is one line, and with [`SweepFrame::Follow`] arcs about one axis (a whole
/// turn at most) or an open run of lines and arcs end to end, each leaving in the direction the
/// one before arrives in. Then the solid (with
/// `cap`; else the sheet) under `contract`, with the motions that placed the profile at the
/// start, half way and the end. `None` for any other path, and for one the kernel leaves
/// undecided. For a caller with a sweep of its own along the other paths, as
/// [`sweep_round_closed_path`] is round a closed one.
///
/// # Errors
/// [`Error::Argument`] for a curve list refused or an up direction not finite; the kernel's
/// status; [`Error::Empty`]; [`Error::NotSolid`] for walls that are no solid with `cap`;
/// [`Error::SectionPastCorner`] with `cap` for a section, square to a path of lines and arcs
/// where it starts, reaching past the centre of one of the arcs; [`Error::Refused`] for a sweep that
/// runs into itself at its ends ([`RUNS_INTO_ITSELF`]).
pub fn sweep_along_open_path(
    profile: &[Curve],
    path: &[Curve],
    frame: SweepFrame,
    cap: bool,
    contract: Contract,
) -> Result<Option<(Body, [Affine; 3])>> {
    frame_ok(frame)?;
    let swept = run("sweep_along_open_path", |k| {
        let (made, along) = (parsed!(parse(k, profile)), parsed!(parse(k, path)));
        exact_open_sweep(k, &made, &along, frame, cap, contract)
    })??;
    let ExactOpen::Swept(made) = swept else {
        return Ok(None);
    };
    let ExactSweep {
        swept: (b, proof),
        placed,
        ..
    } = *made;
    let body = Body::held(b, proof);
    if cap {
        ends_clear(&body, profile, path, &placed)?;
    }
    Ok(Some((body, placed)))
}

/// `profile` swept along `path`, with the rigid motions that placed it at the start, half way
/// and the end, and the route taken ([`SweepRoute`]). Along a path proved straight, or of lines
/// that meet and lie on one line to the zone tolerance, the sweep is the linear sweep; with
/// [`SweepFrame::Follow`], along arcs proved about one axis the rotational sweep, and along lines
/// and arcs proved end to end the exact sweep piece by piece, open or round one closed loop
/// ([`sweep_round_closed_path`]; where that refuses round a closed loop, the curve sweep is
/// tried). Any other path takes the kernel's curve sweep,
/// once every join of the path is proved to meet (to the path gap).
///
/// With [`SweepFrame::Upright`] a straight path is the linear sweep as with any frame, and any
/// other path the kernel's curve sweep kept upright.
///
/// The curve sweep is exact for [`SweepFrame::Translate`] (for the path joined into one curve)
/// but not for [`SweepFrame::Follow`]: there it samples the path and skins the sections it
/// places, to a tolerance its own sampling can widen, and returns no bound (the kernel's curve
/// sweep, filed as a solidcore issue). So with `Follow` a path the kernel leaves undecided for
/// every exact shape it is tried as is refused ([`Error::PathUndecided`]) rather than fitted;
/// a path of other curves, or of lines and arcs proved to be none of those shapes (a corner),
/// keeps the curve sweep until that issue is fixed.
///
/// # Errors
/// [`Error::Argument`] for a curve list refused or an up direction not finite;
/// [`Error::PathUndecided`] for a `Follow` path
/// left undecided; [`Error::PathGap`] for a curve-sweep path whose join is not proved to meet,
/// or whose ends neither meet to the path gap nor are proved apart (the closing join, the last);
/// [`Error::SectionPastCorner`] for a `Follow` path of lines and arcs, open (with `cap`) or
/// closed (not arcs about one axis), whose section, square to it where it starts, reaches past
/// the centre of one of its arcs, and for such a path kept `Upright` when it lies square to the
/// up direction;
/// the kernel's status (an upright path running along its up direction: [`Error::Unsupported`]);
/// [`Error::Empty`], [`Error::NotSolid`].
pub fn sweep_placed(
    profile: &[Curve],
    path: &[Curve],
    frame: SweepFrame,
    cap: bool,
) -> Result<(Body, [Affine; 3], SweepRoute)> {
    frame_ok(frame)?;
    // Round a closed loop of lines and arcs, turning with it, the walls are built exactly piece
    // by piece, planes along lines and cylinders, cones or tori round arcs, where the curve sweep
    // fits B-spline walls (tangency-labs/solidcraft#11224). Where the exact sweep refuses, the
    // curve sweep below is tried; where that refuses too, the exact sweep's refusal is the one
    // returned, as smlib's sweep returns it.
    let exact = if frame == SweepFrame::Follow {
        sweep_round_closed_path(profile, path, cap)
    } else {
        Ok(None)
    };
    if let Ok(Some((b, placed))) = exact {
        return Ok((b, placed, SweepRoute::Segments));
    }
    let mut placed = unplaced();
    let mut route = SweepRoute::Curve(frame);
    let expect = if cap { Expect::SOLID } else { Expect::FACES };
    let body = making_held("sweep", |k| {
        let (made, along) = match (parse(k, profile), parse(k, path)) {
            (Ok(c), Ok(p)) => (c, p),
            (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
        };
        let doubt = match exact_open_sweep(k, &made, &along, frame, cap, Contract::Proved)? {
            Ok(ExactOpen::Swept(made)) => {
                (placed, route) = (made.placed, made.route);
                return Ok(Ok(made.swept));
            }
            Ok(ExactOpen::Not(doubt)) => doubt,
            Err(e) => return Ok(Err(e)),
        };
        let pieces = &along.pieces;
        if frame == SweepFrame::Follow {
            if let Some(PathDoubt { piece, check }) = doubt {
                return Ok(Err(Error::PathUndecided { piece, check }));
            }
            // round a closed path of lines and arcs the curve sweep turns the section as the
            // exact sweep does
            if let PathShape::Is(segs) = path::path_as_closed_segments(k, pieces, &PATH)? {
                if let Some(e) = past_corner(k, &made.pieces, &segs)? {
                    return Ok(Err(e));
                }
            }
        }
        // kept upright about the normal of a flat path, the curve sweep turns the section as
        // Follow does (tangency-labs/solidcraft#23824)
        if let SweepFrame::Upright(u) = frame {
            if let Some(e) = past_corner_upright(k, &made.pieces, pieces, v3(u))? {
                return Ok(Err(e));
            }
        }
        // The curve sweep joins the path into one curve, which would close gaps far wider than
        // the path's: every join must be proved to meet first.
        for (i, (a, b)) in along
            .curves
            .iter()
            .zip(along.curves.iter().skip(1))
            .enumerate()
        {
            if !arc::curves_meet(k, a, b, PATH.gap)?.is_yes() {
                return Ok(Err(Error::PathGap { join: i }));
            }
        }
        let path_curve = match joined(&along.curves) {
            Ok(b) => KCurve::from(b),
            Err(e) => return Ok(Err(e)),
        };
        // Round a closed path the profile comes back onto itself: the walls close on each other
        // there, where caps would lie on top of each other inside the solid. Closed only when its
        // ends are proved to meet to the path gap, open only when proved apart by more than
        // PATH.closed; between the two the closing join is a gap the stitch would close.
        let (Some(head), Some(tail)) = (along.curves.first(), along.curves.last()) else {
            return Ok(Err(Error::Argument));
        };
        let closed = if arc::curves_meet(k, tail, head, PATH.gap)?.is_yes() {
            true
        } else if arc::curves_meet(k, tail, head, PATH.closed)? == Verdict::No {
            false
        } else {
            return Ok(Err(Error::PathGap {
                join: along.curves.len().saturating_sub(1),
            }));
        };
        let options = SweepOptions {
            cap_ends: cap && !closed,
            translational_sweep: frame == SweepFrame::Translate,
            profile_at_path_start: true,
            up: match frame {
                SweepFrame::Upright(u) => Some(v3(u)),
                SweepFrame::Follow | SweepFrame::Translate => None,
            },
            ..SweepOptions::default()
        };
        Ok(
            match curve_swept(k, &made.curves, &path_curve, closed, cap, &options) {
                Ok(Ok((b, motions))) => {
                    placed = motions;
                    finish_proved(k, b, expect)?
                }
                Ok(Err(e)) => Err(e),
                Err(e) => Err(status(e)),
            },
        )
    });
    match (body, exact) {
        (Ok(body), _) => {
            if cap {
                ends_clear(&body, profile, path, &placed)?;
            }
            Ok((body, placed, route))
        }
        (Err(_), Err(refused)) => Err(refused),
        (Err(e), Ok(_)) => Err(e),
    }
}

/// Why a capped sweep whose end section lies inside the tube its path brings back past it is
/// refused ([`ends_clear`]).
pub const RUNS_INTO_ITSELF: &str =
    "the sweep runs into itself: its walls cross where the path comes back past them";

/// A capped sweep's solid whose faces do not cross at its ends (not upstream): no edge of an end
/// section meets a face it shares no vertex with (the kernel's
/// `sweep::sweep_clearance::an_end_edge_pierces_a_face`). A sweep whose path comes back
/// past its start can carry its start section into the returning tube: its walls cross there,
/// though each face is sound and its check passes (a disc swept leaning along a path that comes
/// back behind its start, found by SCX's truth catalogue).
///
/// Only a crossing found refuses: a test that gives up (out of fuel, not certified, a solve that
/// fails) decides nothing, and the solid is kept as the sweep made it.
///
/// # Errors
/// [`Error::Refused`] for faces that cross; [`Error::Cancelled`] for the caller's stop.
fn ends_clear(body: &Body, profile: &[Curve], path: &[Curve], placed: &[Affine; 3]) -> Result<()> {
    use solidcore::sweep::sweep_clearance::an_end_edge_pierces_a_face;
    let [start, _, end] = placed;
    let read = read_body("sweep clearance", body, |k, b| {
        let (made, along) = match (parse(k, profile), parse(k, path)) {
            (Ok(c), Ok(p)) => (c, p),
            (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
        };
        Ok(Ok(an_end_edge_pierces_a_face(
            k,
            b,
            &made.curves,
            &along.curves,
            &start.transform(),
            &end.transform(),
        )?))
    });
    let inside = match read {
        Ok(Ok(inside)) => inside,
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        // (gave up: decides nothing)
        Ok(Err(_)) | Err(_) => false,
    };
    if inside {
        return Err(Error::Refused {
            operation: "sweep",
            reason: RUNS_INTO_ITSELF,
        });
    }
    Ok(())
}

/// The kernel's curve sweep of the profile `curves` along `path` (one curve), with the
/// placements of the profile's first loop at the start, half way and the end
/// ([`SweepRoute::Curve`]), before the result contract; a kernel error of any step as it is.
///
/// Round a `closed` path the walls close on each other: each tube is stitched along where
/// they meet, and a solid asked for (`cap`) must have no free edge left. There, capped, each
/// loop of the profile is swept on its own: the curve sweep makes every loop's tube bound a
/// solid of its own, so a hole's tube would add its volume instead of taking it away. The
/// holes' tubes, the loops after the first as a region lists them ([`path::loop_runs`], to
/// [`PathTolerances::closed`]), are subtracted from the first loop's ([`subtracted`]).
fn curve_swept(
    k: &mut Kernel,
    curves: &[KCurve],
    path: &KCurve,
    closed: bool,
    cap: bool,
    options: &SweepOptions,
) -> solidcore::Result<Out<(Brep, [Affine; 3])>> {
    let mut placed = unplaced();
    let runs = if closed && cap {
        path::loop_runs(k, curves, PATH.closed)?
    } else {
        std::iter::once(0..curves.len()).collect()
    };
    let mut whole: Option<Brep> = None;
    for (i, run) in runs.into_iter().enumerate() {
        let Some(curves) = curves.get(run) else {
            return Ok(Err(Error::Argument));
        };
        let refs: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
        let r =
            create_curve_sweep_with_placements(k, &refs, Some(path), None, None, Some(options))?;
        if i == 0 {
            for (m, p) in placed.iter_mut().zip(&r.placements) {
                *m = Affine::of(&Transform::of_placement(p));
            }
        }
        let mut b = r.sweep.brep;
        if closed {
            let tol = b.tolerance();
            let s = stitch_faces(k, &mut b, tol, None, false)?;
            // a solid asked for has no free edge left; a sheet (an open profile, or one not
            // capped) keeps the profile's own ends free
            if cap && s.lamina_edges != 0 {
                return Ok(Err(Error::NotSolid));
            }
            b.refresh_cached_topology();
        }
        whole = Some(match whole {
            None => b,
            Some(outer) => subtracted(k, outer, b)?,
        });
    }
    Ok(whole.map(|b| (b, placed)).ok_or(Error::Argument))
}

/// `a` less `b`, the kernel's boolean (both consumed), as [`curve_swept`] takes a hole's tube
/// from the outer loop's: the tubes are swept in one kernel along one path, so no tolerance
/// matching first; then the tolerance update a boolean's result gets
/// ([`update_tolerances_after_boolean`]).
fn subtracted(k: &mut Kernel, a: Brep, b: Brep) -> solidcore::Result<Brep> {
    let mut r = kboolean::boolean(k, a, b, BooleanOperation::Difference)?.result;
    update_tolerances_after_boolean(k, &mut r)?;
    Ok(r)
}

/// How near a [`curve_sweep`] path's last end must come to its first start for the path to
/// be closed (the plain distance, [`path::ends_meet`]).
pub const CURVE_SWEEP_CLOSED: f64 = 1e-6;

/// `profile` swept along `path` by the kernel's curve sweep alone ([`SweepRoute::Curve`]),
/// whatever shape the path has, with the rigid motions that placed the profile (its first
/// loop) at the start, half way and the end; the result under `contract`. For a caller that
/// picks the exact routes itself (the linear, rotational and piecewise sweeps
/// [`sweep_placed`] tries first), or wants the curve sweep where [`sweep_placed`] would take
/// one of them.
///
/// The path's curves are joined end to end into one B-spline as given, with no join proved
/// to meet first: [`sweep_placed`] refuses a path whose joins it cannot prove
/// ([`Error::PathGap`]), this takes the join the kernel makes. The path is closed when its
/// last end lies within [`CURVE_SWEEP_CLOSED`] of its first start; round a closed path the
/// result has no caps, the walls closing on each other, and a capped profile of several loops
/// has its holes (the loops after the first) taken away, each loop swept on its own, as
/// [`sweep_placed`] does round a closed path.
///
/// # Errors
/// [`Error::Argument`] for a curve list refused, a path curve the sweep cannot join, or an up
/// direction not finite; the kernel's status; [`Error::Empty`]; [`Error::NotSolid`] (with
/// `cap`: a result that is not a solid under `contract`, or round a closed path a tube left
/// with a free edge); under [`Contract::Proved`], [`Error::NotSolidBecause`] too;
/// [`Error::SectionPastCorner`] for a `Follow` path of lines and arcs (not arcs about one axis)
/// whose section, square to it where it starts, reaches past the centre of one of its arcs, and
/// for such a path kept `Upright` when it lies square to the up direction.
///
/// # Examples
///
/// A 4 x 2 rectangle with a 2 x 1 hole swept round a closed rounded rectangle (60 x 40,
/// corners of radius 8): the hole's tube is taken from the outer one's.
///
/// ```
/// use solidcore_ops::body::Contract;
/// use solidcore_ops::sweep::{curve_sweep, Curve, SweepFrame};
///
/// let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
/// let corner = |c: [f64; 2], r: [f64; 3]| Curve::Arc {
///     center: [c[0], c[1], 0.0], axis: [0.0, 0.0, 1.0], reference: r, radius: 8.0,
///     start: 0.0, end: std::f64::consts::FRAC_PI_2,
/// };
/// let path = vec![
///     line([0.0, -20.0], [22.0, -20.0]), corner([22.0, -12.0], [0.0, -1.0, 0.0]),
///     line([30.0, -12.0], [30.0, 12.0]), corner([22.0, 12.0], [1.0, 0.0, 0.0]),
///     line([22.0, 20.0], [-22.0, 20.0]), corner([-22.0, 12.0], [0.0, 1.0, 0.0]),
///     line([-30.0, 12.0], [-30.0, -12.0]), corner([-22.0, -12.0], [-1.0, 0.0, 0.0]),
///     line([-22.0, -20.0], [0.0, -20.0]),
/// ];
/// // a rectangle square to the path where it starts, (0, -20, 0)
/// let rect = |w: f64, h: f64| {
///     let p = [[0.0, -20.0 - w, -h], [0.0, -20.0 + w, -h], [0.0, -20.0 + w, h], [0.0, -20.0 - w, h]];
///     (0..4).map(|i| Curve::Line { start: p[i], end: p[(i + 1) % 4] }).collect::<Vec<_>>()
/// };
/// let sweep = |p: &[Curve]| curve_sweep(p, &path, SweepFrame::Follow, true, Contract::Closed);
/// let (holed, _placed) = sweep(&[rect(2.0, 1.0), rect(1.0, 0.5)].concat())?;
/// let (outer, _) = sweep(&rect(2.0, 1.0))?;
/// let (hole, _) = sweep(&rect(1.0, 0.5))?;
/// let (h, o, i) = (holed.volume(1e-8)?, outer.volume(1e-8)?, hole.volume(1e-8)?);
/// assert!((h - (o - i)).abs() < 1e-6 * o, "{h} = {o} - {i}");
/// # Ok::<(), solidcore_ops::Error>(())
/// ```
pub fn curve_sweep(
    profile: &[Curve],
    path: &[Curve],
    frame: SweepFrame,
    cap: bool,
    contract: Contract,
) -> Result<(Body, [Affine; 3])> {
    let mut placed = unplaced();
    let expect = if cap { Expect::SOLID } else { Expect::FACES };
    let body = making_held("curve_sweep", |k| {
        let (made, along) = match (parse(k, profile), parse(k, path)) {
            (Ok(c), Ok(p)) => (c, p),
            (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
        };
        if let Some(e) = past_corner_framed(k, &made.pieces, &along.pieces, frame)? {
            return Ok(Err(e));
        }
        Ok(
            match curve_sweep_in(k, &made.curves, &along.curves, frame, cap) {
                Ok(Ok((b, motions))) => {
                    placed = motions;
                    finish_under(k, b, expect, contract)?
                }
                Ok(Err(e)) => Err(e),
                Err(e) => Err(status(e)),
            },
        )
    })?;
    if cap {
        ends_clear(&body, profile, path, &placed)?;
    }
    Ok((body, placed))
}

/// [`curve_sweep`] in the kernel `k`, of the curves made from its lists, before the result
/// contract: the swept B-rep and the placements.
///
/// # Errors
/// The kernel's error of any step, as it is (the outer error). Inside: [`Error::Argument`]
/// for no profile or path, a path curve with no B-spline form or an up direction not finite;
/// [`Error::NotSolid`] for a capped tube round a closed path left with a free edge.
fn curve_sweep_in(
    k: &mut Kernel,
    profile: &[KCurve],
    path: &[KCurve],
    frame: SweepFrame,
    cap: bool,
) -> solidcore::Result<Result<(Brep, [Affine; 3])>> {
    if let SweepFrame::Upright(u) = frame {
        if !u.iter().all(|x| x.is_finite()) {
            return Ok(Err(Error::Argument));
        }
    }
    if profile.is_empty() || path.is_empty() {
        return Ok(Err(Error::Argument));
    }
    let Some(path_curve) = one_bspline(path)? else {
        return Ok(Err(Error::Argument));
    };
    let path_curve = KCurve::from(path_curve);
    let closed = path::ends_meet(k, path, CURVE_SWEEP_CLOSED)?;
    let options = SweepOptions {
        cap_ends: cap && !closed,
        translational_sweep: frame == SweepFrame::Translate,
        profile_at_path_start: true,
        up: match frame {
            SweepFrame::Upright(u) => Some(v3(u)),
            SweepFrame::Follow | SweepFrame::Translate => None,
        },
        ..SweepOptions::default()
    };
    curve_swept(k, profile, &path_curve, closed, cap, &options)
}

/// Whether an ordered sketch chain's last and first endpoints meet within `tol`.
/// Empty chains do not close; interior joins are not rechecked here.
#[must_use]
pub fn loft_section_closed(chain: &[solidcore_record::Seg2], tol: f64) -> bool {
    use solidcore::sweep::loft_sections::section_ends_meet;
    chain
        .first()
        .zip(chain.last())
        .is_some_and(|(first, last)| {
            section_ends_meet(&convert::seg2(first), &convert::seg2(last), tol)
        })
}

/// Whether an ordered sketch chain spans a plane of its own: it has a segment that is not a line,
/// or lines that do not all lie on one line (to `1e-9` of its size). A loft's square end
/// ([`LoftEnd::Square`]) takes its section's plane from the section itself, so a straight
/// section has none to be square to.
#[must_use]
pub fn loft_section_spans_plane(chain: &[solidcore_record::Seg2]) -> bool {
    use solidcore::sweep::loft_sections::section_spans_plane;
    let segs: Vec<_> = chain.iter().map(convert::seg2).collect();
    section_spans_plane(&segs)
}

/// A closed loft section for [`match_loft_sections`]: its sketch plane and its loop in the
/// plane's coordinates, end to end.
#[derive(Clone, Debug)]
pub struct LoftSection {
    /// The section's plane.
    pub plane: solidcore_record::Plane,
    /// The loop, in the plane's coordinates.
    pub segs: Vec<solidcore_record::Seg2>,
}

/// A section as a loft's walls are built through it ([`match_loft_sections`]): its segments,
/// and for each the indices of the given section's segments it runs over (increasing).
#[derive(Clone, Debug, PartialEq)]
pub struct MatchedSection {
    /// The segments, in the plane's coordinates.
    pub segs: Vec<solidcore_record::Seg2>,
    /// For each segment, the given segments it runs over.
    pub from: Vec<Vec<usize>>,
    /// For each segment, whether it goes on the run of one drawn curve of the segment before it
    /// ([`match_loft_section_runs`]): the same in every section, never at 0; all `false` from
    /// [`match_loft_sections`].
    pub joins: Vec<bool>,
}

/// A loft's closed sections, in loft order, matched as its walls are built through them (the
/// kernel's `sweep::loft_sections::match_loft_sections`): each wound the way the one before it
/// is, cut to the vertices it shares with the others (a corner pairs with the corner it lines up
/// with, a vertex only one section has splits the others' segments where it lands, a full circle
/// splits at the directions of the section it follows), and started at the segment that joins the
/// first segment of the section before it. `None` when the match would give a section more than
/// `max_segments` segments, or the sections are too large to pair: valid sections the caller
/// builds another way.
///
/// # Errors
/// [`Error::Argument`] for a section with no segments, no length or a point that is not finite,
/// plane axes that move its points by more than the zone tolerance (their skew from a frame of
/// perpendicular unit vectors times the section's extent past 1e-5), or a circle whose centre,
/// radius or angles are not finite; [`Error::Invariant`] when the pairing breaks down.
pub fn match_loft_sections(
    sections: &[LoftSection],
    max_segments: usize,
) -> Result<Option<Vec<MatchedSection>>> {
    Ok(
        match match_loft_section_runs(sections, &[], &[], &[], max_segments)? {
            LoftMatched::Matched(m) => Some(m.sections),
            // (no connectors or rails to refuse)
            LoftMatched::TooLarge | LoftMatched::Refused(_) => None,
        },
    )
}

/// A point of a loft section as given: its piece (a [`LoftSection::segs`] index) and the
/// fraction of that piece's own parameter in [0, 1]; and a connector the match shows, with its
/// vertex in the matched sections and its point on each section as given (the kernel's
/// `sweep::loft_sections`).
pub use solidcore::sweep::loft_sections::{
    SectionPoint as LoftSectionPoint, ShownConnector as LoftShownConnector,
};

/// The place of the longest of the pieces of a loft section, which is cut in half where another
/// section has more: the last of equal ones, `by_rounding` as [`loft_runs`]. `None` for no pieces.
pub fn longest_loft_piece(
    lengths: impl Iterator<Item = f64> + Clone,
    by_rounding: bool,
) -> Option<usize> {
    solidcore::sweep::loft_sections::runs::longest(lengths, by_rounding)
}

/// Loft sections matched by [`match_loft_section_runs`], and the connectors the match shows.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftMatch {
    /// The matched sections, in loft order.
    pub sections: Vec<MatchedSection>,
    /// Every connector given and every vertex pair the match found by itself, in the order of
    /// their vertices.
    pub shown: Vec<LoftShownConnector>,
}

/// Why [`match_loft_section_runs`] refuses its connectors or rails. Connectors and rails are
/// numbered by their place in the lists given, sections in loft order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoftPointRefusal {
    /// A connector's point is not on its section (no such piece, a fraction outside [0, 1]),
    /// or the connector has not one point a section.
    ConnectorOffSection {
        /// The connector.
        connector: usize,
        /// The section.
        section: usize,
    },
    /// A rail's point is not on its section, as for a connector.
    RailOffSection {
        /// The rail.
        rail: usize,
        /// The section.
        section: usize,
    },
    /// Two connectors meet on `section` but not on every section.
    ConnectorsCoincide {
        /// The first connector.
        first: usize,
        /// The second connector.
        second: usize,
        /// A section where they meet.
        section: usize,
    },
    /// Two connectors come round `section` in another order than round the first section.
    ConnectorsCross {
        /// One connector.
        first: usize,
        /// The other.
        second: usize,
        /// The section.
        section: usize,
    },
    /// A connector comes round `section` on the other side of a rail than round the first.
    ConnectorCrossesRail {
        /// The connector.
        connector: usize,
        /// The rail.
        rail: usize,
        /// The section.
        section: usize,
    },
    /// Two rails come round `section` in another order than round the first section.
    RailsCross {
        /// One rail.
        first: usize,
        /// The other.
        second: usize,
        /// The section.
        section: usize,
    },
    /// Sections with connectors whose pairing grid is past the whole-grid bound (`most`
    /// cells): connectors are not taken there.
    ConnectorsTooLarge {
        /// The first section's segments.
        first: usize,
        /// The second section's segments.
        second: usize,
        /// The most cells.
        most: usize,
    },
    /// The walls between `section` and the next, paired as matched, would fold through
    /// themselves: the outlines run opposite ways at paired points, and no start of a smooth
    /// section pairs them without it.
    WallsFold {
        /// The first of the two sections.
        section: usize,
    },
}

impl LoftPointRefusal {
    /// The refusal the kernel's error `e` is, if it is one.
    fn of(e: &SolidError) -> Option<Self> {
        use solidcore::error::sweep::SweepFailure;
        use solidcore::error::Reason;
        let SolidError::Failed(f) = e else {
            return None;
        };
        let Reason::Sweep(failure) = &f.reason else {
            return None;
        };
        Some(match *failure {
            SweepFailure::LoftConnectorOffSection { connector, section } => {
                Self::ConnectorOffSection { connector, section }
            }
            SweepFailure::LoftRailOffSection { rail, section } => {
                Self::RailOffSection { rail, section }
            }
            SweepFailure::LoftConnectorsCoincide {
                first,
                second,
                section,
            } => Self::ConnectorsCoincide {
                first,
                second,
                section,
            },
            SweepFailure::LoftConnectorsCross {
                first,
                second,
                section,
            } => Self::ConnectorsCross {
                first,
                second,
                section,
            },
            SweepFailure::LoftConnectorCrossesRail {
                connector,
                rail,
                section,
            } => Self::ConnectorCrossesRail {
                connector,
                rail,
                section,
            },
            SweepFailure::LoftRailsCross {
                first,
                second,
                section,
            } => Self::RailsCross {
                first,
                second,
                section,
            },
            SweepFailure::LoftConnectorsTooLarge {
                first,
                second,
                most,
            } => Self::ConnectorsTooLarge {
                first,
                second,
                most,
            },
            SweepFailure::LoftWallsFold { section } => Self::WallsFold { section },
            _ => return None,
        })
    }
}

/// What [`match_loft_section_runs`] gives.
#[derive(Clone, Debug, PartialEq)]
pub enum LoftMatched {
    /// The sections matched.
    Matched(LoftMatch),
    /// The match would give a section more than `max_segments` segments, or the sections are
    /// too large to pair: valid sections the caller builds another way.
    TooLarge,
    /// The connectors or rails are refused.
    Refused(LoftPointRefusal),
}

/// The kernel's sections for a list of [`LoftSection`].
fn kernel_sections(sections: &[LoftSection]) -> Vec<solidcore::sweep::loft_sections::LoftSection> {
    sections.iter().map(kernel_section).collect()
}

/// The kernel's section for a [`LoftSection`].
fn kernel_section(s: &LoftSection) -> solidcore::sweep::loft_sections::LoftSection {
    solidcore::sweep::loft_sections::LoftSection {
        origin: convert::vec3(s.plane.origin),
        x: convert::vec3(s.plane.x),
        y: convert::vec3(s.plane.y),
        segs: s.segs.iter().map(convert::seg2).collect(),
    }
}

/// A kernel match as ops' answer: the match, too large, or the connectors refused.
fn matched_answer(
    r: solidcore::Result<solidcore::sweep::loft_sections::LoftMatch>,
) -> Result<LoftMatched> {
    use solidcore::sweep::loft_sections as kl;
    let matched = match r {
        Err(e) if kl::too_large(&e) => return Ok(LoftMatched::TooLarge),
        Err(e) => match LoftPointRefusal::of(&e) {
            Some(r) => return Ok(LoftMatched::Refused(r)),
            None => return Err(argument_or_status(e)),
        },
        Ok(m) => m,
    };
    Ok(LoftMatched::Matched(LoftMatch {
        sections: matched
            .sections
            .into_iter()
            .map(|m| MatchedSection {
                segs: m.segs.iter().map(convert::record_seg2).collect(),
                from: m.from,
                joins: m.joins,
            })
            .collect(),
        shown: matched.shown,
    }))
}

/// Open loft sections matched as [`match_loft_section_runs`] matches closed ones (the kernel's
/// `sweep::loft_sections::open::match_open_loft_sections`): each turned to run the way the one
/// before it does, cut at the connectors (one point a section), and given the same number of
/// runs in every strip between them (the connectors and the sections' ends bound the strips;
/// runs break where `joins` says and at corners). Without connectors, a section of separately
/// drawn pieces with fewer than another has its longest piece halved until the counts match and
/// joined runs are left to [`loft_runs`]. The matched sections' pieces need not be as many on
/// every section, their runs are; a shown connector's `vertex` is its run joint (0 the starts,
/// the number of runs the ends), and the starts and the ends are shown too. `by_rounding` as
/// [`loft_runs`].
///
/// # Errors
/// [`Error::Argument`] for a section refused (no pieces, a point not finite, axes not a frame).
pub fn match_open_loft_sections(
    sections: &[LoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<LoftSectionPoint>],
    max_segments: usize,
    by_rounding: bool,
) -> Result<LoftMatched> {
    matched_answer(
        solidcore::sweep::loft_sections::open::match_open_loft_sections(
            &kernel_sections(sections),
            joins,
            connectors,
            max_segments,
            by_rounding,
        ),
    )
}

/// An open loft section in space for [`match_open_space_loft_sections`] (its pieces, end to
/// end), and such sections as matched (the kernel's `sweep::loft_sections::open`).
pub use solidcore::sweep::loft_sections::open::{
    SpaceLoftMatch as LoftSpaceMatch, SpaceMatchedSection as LoftSpaceMatchedSection,
    SpaceSection as LoftSpaceSection,
};

/// What [`match_open_space_loft_sections`] gives.
#[derive(Clone, Debug, PartialEq)]
pub enum LoftSpaceMatched {
    /// The sections matched.
    Matched(LoftSpaceMatch),
    /// The match would give a section more than `max_segments` pieces: valid sections the
    /// caller builds another way.
    TooLarge,
    /// The connectors are refused.
    Refused(LoftPointRefusal),
}

/// Open loft sections in space (drawn as 3D curves, or a body's edges) matched as planar ones
/// are by [`match_open_loft_sections`] (the kernel's
/// `sweep::loft_sections::open::match_open_space_loft_sections`): each turned to run the way the
/// one before it does, cut at the connectors (one point a section: a piece and the fraction of
/// its own parameter, as [`space_loft_section_point`] gives it), and given the same number of
/// runs in every strip between them. Each matched piece is exactly part of the given piece it
/// comes from. `by_rounding` as [`loft_runs`].
///
/// # Errors
/// [`Error::Argument`] for a section refused (no sections, no pieces, a piece that does not
/// evaluate).
pub fn match_open_space_loft_sections(
    sections: &[LoftSpaceSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<LoftSectionPoint>],
    max_segments: usize,
    by_rounding: bool,
) -> Result<LoftSpaceMatched> {
    use solidcore::sweep::loft_sections as kl;
    match kl::open::match_open_space_loft_sections(
        sections,
        joins,
        connectors,
        max_segments,
        by_rounding,
    ) {
        Ok(m) => Ok(LoftSpaceMatched::Matched(m)),
        Err(e) if kl::too_large(&e) => Ok(LoftSpaceMatched::TooLarge),
        Err(e) => match LoftPointRefusal::of(&e) {
            Some(r) => Ok(LoftSpaceMatched::Refused(r)),
            None => Err(argument_or_status(e)),
        },
    }
}

/// The points a loft through open sections in space pairs with `point` on section `section`, one
/// on every section, through the sections matched with `connectors` (the kernel's
/// `sweep::loft_sections::open::space_paired_points`). `None` where there is no such point.
///
/// # Errors
/// [`Error::Argument`] for a section or a fraction refused; the kernel's status for connectors it
/// refuses ([`match_open_space_loft_sections`] names them).
pub fn space_loft_paired_points(
    sections: &[LoftSpaceSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<LoftSectionPoint>],
    section: usize,
    point: LoftSectionPoint,
    max_segments: usize,
    by_rounding: bool,
) -> Result<Option<Vec<LoftSectionPoint>>> {
    solidcore::sweep::loft_sections::open::space_paired_points(
        sections,
        joins,
        connectors,
        section,
        point,
        max_segments,
        by_rounding,
    )
    .map_err(argument_or_status)
}

/// The point of an open loft section in space nearest `point`: its piece and the fraction of
/// that piece's own parameter (as [`match_open_space_loft_sections`] takes it), and the
/// distance. `None` for a section with no pieces (the kernel's
/// `sweep::loft_sections::open::space_section_point_nearest`).
///
/// # Errors
/// [`Error::Argument`] for a point that is not finite or a piece that does not evaluate.
pub fn space_loft_section_point(
    section: &LoftSpaceSection,
    point: [f64; 3],
) -> Result<Option<(LoftSectionPoint, f64)>> {
    solidcore::sweep::loft_sections::open::space_section_point_nearest(section, point.into())
        .map_err(argument_or_status)
}

/// Where on a loft section in space a connector's point `point` lies: at `meant` if the section
/// passes through it there, else at the nearest place on the pieces `own`; `None` where it is
/// farther off than a millionth of the section's length and than `join` (the kernel's
/// `sweep::loft_sections::open::space_section_point_meant`).
///
/// # Errors
/// As [`space_loft_section_point`].
pub fn space_loft_section_point_meant(
    section: &LoftSpaceSection,
    own: std::ops::Range<usize>,
    meant: Option<LoftSectionPoint>,
    point: [f64; 3],
    join: f64,
) -> Result<Option<LoftSectionPoint>> {
    solidcore::sweep::loft_sections::open::space_section_point_meant(
        section,
        own,
        meant,
        point.into(),
        join,
    )
    .map_err(argument_or_status)
}

/// The point at `fraction` (0 to 1) of a curve drawn as the spans `spans`, each span taking the
/// same part of the fraction at its own parameter, as a connector's point on a drawn curve is
/// placed. `None` for no spans, a fraction that is not a number, or a span that does not
/// evaluate (the kernel's `sweep::loft_sections::open::space_curve_point`).
#[must_use]
pub fn space_loft_curve_point(
    spans: &[cad_geom::path::PathSpan],
    fraction: f64,
) -> Option<[f64; 3]> {
    solidcore::sweep::loft_sections::open::space_curve_point(spans, fraction).map(Into::into)
}

/// The fraction (0 to 1) of a curve drawn as the spans `spans` nearest `point`, each span an
/// equal share (the inverse of [`space_loft_curve_point`]), and the distance there. `None` for
/// no spans (the kernel's `sweep::loft_sections::open::space_curve_fraction`).
///
/// # Errors
/// [`Error::Argument`] for a point that is not finite or a span that does not evaluate.
pub fn space_loft_curve_fraction(
    spans: &[cad_geom::path::PathSpan],
    point: [f64; 3],
) -> Result<Option<(f64, f64)>> {
    solidcore::sweep::loft_sections::open::space_curve_fraction(spans, point.into())
        .map_err(argument_or_status)
}

/// The point of `section` as given nearest `point` (in space): its piece and the fraction of
/// that piece's own parameter, and the distance (off the plane included). `None` for a section
/// with no pieces (the kernel's `sweep::loft_sections::points::section_point_nearest`).
///
/// # Errors
/// [`Error::Argument`] for a point that is not finite.
pub fn loft_section_point(
    section: &LoftSection,
    point: [f64; 3],
) -> Result<Option<(LoftSectionPoint, f64)>> {
    solidcore::sweep::loft_sections::points::section_point_nearest(
        &kernel_section(section),
        v3(point),
    )
    .map_err(argument_or_status)
}

/// What a loft end's arrows are drawn from, and the directions they stand in (the kernel's
/// `sweep::loft_sections::handles`).
pub use solidcore::sweep::loft_sections::handles::{
    EndArrows as LoftEndArrows, EndArrowsGiven as LoftEndArrowsGiven,
};

/// The length along a loft section's outline polyline at each of its points, and whether it
/// closes (the kernel's `sweep::loft_sections::handles::outline_lengths`).
#[must_use]
pub fn loft_outline_lengths(points: &[[f64; 3]]) -> (Vec<f64>, bool) {
    solidcore::sweep::loft_sections::handles::outline_lengths(points)
}

/// The place along a loft section's outline polyline (its length from the first point) of its
/// point nearest `point` (the kernel's `sweep::loft_sections::handles::outline_place`).
#[must_use]
pub fn loft_outline_place(points: &[[f64; 3]], lengths: &[f64], point: [f64; 3]) -> f64 {
    solidcore::sweep::loft_sections::handles::outline_place(points, lengths, point)
}

/// The directions a loft end's arrows stand in (the kernel's
/// `sweep::loft_sections::handles::end_arrows`). `None` where none can be found.
#[must_use]
pub fn loft_end_arrows(given: &LoftEndArrowsGiven) -> Option<LoftEndArrows> {
    solidcore::sweep::loft_sections::handles::end_arrows(given)
}

/// The angle (degrees) a pointer's ray turns a loft end's angle arrow to (the kernel's
/// `sweep::loft_sections::handles::arrow_angle`). `None` where the ray runs nearly in the
/// arrows' plane.
#[must_use]
pub fn loft_arrow_angle(
    origin: [f64; 3],
    ray: [f64; 3],
    foot: [f64; 3],
    direction: [f64; 3],
    side: [f64; 3],
) -> Option<f64> {
    solidcore::sweep::loft_sections::handles::arrow_angle(origin, ray, foot, direction, side)
}

/// The point at `fraction` (0 to 1) of a curve given as `pieces` of equal share (the kernel's
/// `sweep::loft_sections::points::profile_point`).
///
/// # Errors
/// [`Error::Argument`] for no pieces or a fraction that is not a number in [0, 1].
pub fn profile_curve_point(
    pieces: &[solidcore_record::Seg2],
    fraction: f64,
) -> Result<solidcore_record::Vec2> {
    let given: Vec<kp::Seg2> = pieces.iter().map(convert::seg2).collect();
    solidcore::sweep::loft_sections::points::profile_point(&given, fraction)
        .map(convert::record_vec2)
        .map_err(argument_or_status)
}

/// The fraction (0 to 1) of a curve given as `pieces` of equal share nearest `point`, and the
/// distance: on every piece, or on piece `hint` alone where it is one (the kernel's
/// `sweep::loft_sections::points::profile_fraction`). `None` for no pieces.
///
/// # Errors
/// [`Error::Argument`] for a point that is not finite.
pub fn profile_curve_fraction(
    pieces: &[solidcore_record::Seg2],
    point: solidcore_record::Vec2,
    hint: Option<usize>,
) -> Result<Option<(f64, f64)>> {
    let given: Vec<kp::Seg2> = pieces.iter().map(convert::seg2).collect();
    solidcore::sweep::loft_sections::points::profile_fraction(&given, convert::vec2(point), hint)
        .map_err(argument_or_status)
}

/// The points the loft's skin pairs with `point` on section `section`, one on every section as
/// given (the kernel's `sweep::loft_sections::points::paired_points`): the sections matched as
/// the loft matches them (closed with `connectors` and `guides`, open with `connectors`), their
/// runs made as the skin takes them, and each section's point its run of the same column at the
/// same parameter. `None` where that cannot be read (the point off its section's runs by more
/// than the zone tolerance, runs refused, a section or point not on the sections).
///
/// # Errors
/// [`Error::Argument`] for a section refused or a fraction not in [0, 1]; the kernel's status
/// for connectors it refuses ([`match_loft_section_runs`] names them).
#[allow(clippy::too_many_arguments)] // one flag more than the match takes
pub fn loft_paired_points(
    sections: &[LoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<LoftSectionPoint>],
    guides: &[Vec<LoftSectionPoint>],
    section: usize,
    point: LoftSectionPoint,
    max_segments: usize,
    by_rounding: bool,
) -> Result<Option<Vec<LoftSectionPoint>>> {
    solidcore::sweep::loft_sections::points::paired_points(
        &kernel_sections(sections),
        joins,
        connectors,
        guides,
        section,
        point,
        max_segments,
        by_rounding,
    )
    .map_err(|e| match e {
        SolidError::InvalidInput { .. } => Error::Argument,
        e => status(e),
    })
}

/// [`match_loft_sections`] for sections whose pieces of one drawn curve are one curve for the
/// loft (the kernel's `sweep::loft_sections::match_loft_section_runs`): `joins[s][i]` says that
/// segment `i` of section `s` comes from the drawn curve of the segment before it (segment 0 from
/// that of the last). A vertex inside such a run without a corner pairs with no feature: it
/// pairs with such a vertex of the other section between the same features, or cuts it where it
/// has fewer; a section that is one smooth run starts at its point nearest the
/// start of the section before it. Every section comes back started at a feature, with the
/// matched `joins` saying which segments go on the run of the one before. No `joins`: as
/// [`match_loft_sections`].
///
/// `connectors`: points the walls join, each one point on every section in loft order; each is
/// a vertex of its section (cut there where it is inside a piece) and the points of one
/// connector pair, the vertices between two connectors pairing as without them. `guides`: a
/// loft's rails, each one point on every section where the rail meets it; a rail cuts nothing,
/// it turns a full circle's breaks (and the start of a section that is one smooth run) so the
/// rail's points pair. No connectors and no guides: the match is the one without them. The
/// match comes back with the connectors it shows (every one given, and every vertex pair it
/// found by itself).
///
/// # Errors
/// As [`match_loft_sections`].
pub fn match_loft_section_runs(
    sections: &[LoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<LoftSectionPoint>],
    guides: &[Vec<LoftSectionPoint>],
    max_segments: usize,
) -> Result<LoftMatched> {
    matched_answer(solidcore::sweep::loft_sections::match_loft_section_runs(
        &kernel_sections(sections),
        joins,
        connectors,
        guides,
        max_segments,
    ))
}

/// An exact curve of a loft section (degree, clamped knots, homogeneous control points), a
/// section as its pieces with which come from one drawn curve, and a run of a section as the
/// skin takes it: the kernel's `sweep::loft_sections::runs`.
pub use solidcore::sweep::loft_sections::runs::{
    RunSection as LoftRunSection, SectionCurve as LoftCurve, SectionRun as LoftRun,
};

/// A loft's sections as runs of one drawn curve each, every section with the same number, in
/// order (the kernel's `sweep::loft_sections::runs::loft_runs`): each section is cut into runs
/// where a piece does not come from the drawn curve of the piece before it ([`LoftRunSection`]'s
/// `joins`) and, for open sections, where it turns a corner; each run's pieces are joined into
/// one B-spline whose span widths keep the speed through every joint; every column of runs with
/// a joined run goes on one degree and one knot vector over `[0, 1]`, nearly equal knots of
/// different sections shared. Open sections with fewer runs have their longest run cut in half
/// until the counts match; closed sections must have the same number of runs. A section with no
/// pieces joined gives each piece back as it was (or its half). With `tangent_joints`, the joints
/// between runs where every section is tangent but their proportions differ are first made
/// tangent across the sections too: each run either side reparametrised exactly, at twice its
/// degree, to one speed ratio (a joint that cannot be stays as it is).
///
/// With `by_rounding`, what only a rounding tells apart is taken as it falls, as every loft was
/// before tangency-labs/solidcraft#38790: which of two equally long runs is cut, and whether a run
/// without weights has some afterwards. Without it, a connector moved by a hair changes neither.
///
/// # Errors
/// [`Error::Argument`] for an empty section, a curve that is not a valid clamped NURBS curve, a
/// run's joint with no speed on one side, or closed sections with different numbers of runs.
pub fn loft_runs(
    sections: &[LoftRunSection],
    closed: bool,
    tangent_joints: bool,
    by_rounding: bool,
) -> Result<Vec<Vec<LoftRun>>> {
    solidcore::sweep::loft_sections::runs::loft_runs(sections, closed, tangent_joints, by_rounding)
        .map_err(argument_or_status)
}

/// A profile's Bézier pieces of one degree ([`Curve::Nurbs`], each `degree + 1` points), end to
/// end, as the one B-spline they are, exactly (the kernel's
/// `sweep::loft_sections::runs::joined_pieces`): their points as given, each joint once, on knots
/// repeated the degree times at each joint, the first piece on a width of 1 and each next on the
/// width that keeps the speed through the joint, a rational piece's weights scaled to meet the
/// weight the one before ends with. The pieces of one curve so make one wall of a sweep.
///
/// # Errors
/// [`Error::Argument`] for no pieces, a piece that is not such a Bézier, pieces of different
/// degrees, or a joint whose weights do not meet at a positive finite ratio.
pub fn join_profile_pieces(pieces: &[Curve]) -> Result<Curve> {
    let given = pieces
        .iter()
        .map(|c| match c {
            Curve::Nurbs { degree, points, .. } => Ok((*degree, points.as_slice())),
            _ => Err(Error::Argument),
        })
        .collect::<Result<Vec<_>>>()?;
    let c =
        solidcore::sweep::loft_sections::runs::joined_pieces(&given).map_err(argument_or_status)?;
    Ok(Curve::Nurbs {
        degree: c.degree,
        points: c.points,
        knots: c.knots,
    })
}

/// Rational Bézier pieces of any degrees (each its homogeneous control points), end to end, as
/// the one B-spline they are, exactly (the kernel's
/// `sweep::loft_sections::runs::joined_any_degree`): each raised to the highest degree, then
/// joined as [`join_profile_pieces`] joins pieces of one degree. A loft section's matched piece
/// that runs across several drawn spans so becomes one curve.
///
/// # Errors
/// [`Error::Argument`] for no pieces, a piece of no degree or too high a degree, a weight that
/// is not positive and finite, a joint whose weights do not meet at a positive finite ratio, or
/// a piece left with no knot span of its own (a short piece after a very long one).
pub fn join_loft_piece_parts(pieces: &[Vec<[f64; 4]>]) -> Result<Curve> {
    let c = solidcore::sweep::loft_sections::runs::joined_any_degree(pieces)
        .map_err(argument_or_status)?;
    Ok(Curve::Nurbs {
        degree: c.degree,
        points: c.points,
        knots: c.knots,
    })
}

/// Every column of loft section curves (`columns[k][s]`, curve `k` of section `s`) on one degree
/// and one knot vector over `[0, 1]`, each curve the same curve; knots of different sections
/// that nearly agree are shared (the kernel's `sweep::loft_sections::runs::unify_curves`).
///
/// # Errors
/// [`Error::Argument`] for a curve that is not a valid clamped NURBS curve.
pub fn unify_loft_curves(columns: &[Vec<LoftCurve>]) -> Result<Vec<Vec<LoftCurve>>> {
    solidcore::sweep::loft_sections::runs::unify_curves(columns).map_err(argument_or_status)
}

/// A skin through `sections` (`SmApiCreateSkinPrimitive`), `degree` (1 to 3) across them.
///
/// # Errors
/// [`Error::Argument`] for a section or number refused; the kernel's status; [`Error::Empty`],
/// [`Error::NotSolid`].
pub fn loft(sections: &[Vec<Curve>], degree: u32, cap: bool) -> Result<Body> {
    loft_with(sections, degree, cap, LoftOptions::default())
}

/// Choices for [`loft_with`]; [`LoftOptions::default`] is [`loft`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoftOptions {
    /// A section loop that is one full circle, after a full circle on a parallel section, is
    /// started at the angle the circle before starts at (`true`, the default and [`loft`]'s), so
    /// where a circle was drawn from does not twist the wall between them (a bore between holed
    /// squares, tangency-labs/solidcraft#33724). `false` keeps each circle's start as given: a
    /// ruled loft between two circles started a quarter turn apart joins the point at angle θ
    /// on one to θ + 90° on the other, a hyperboloid of one sheet. Other loops are not touched
    /// either way (the kernel's `sweep::skin_ends::SkinStarts`).
    pub align_circle_seams: bool,
    /// The sections are spaced as before tangency-labs/solidcraft#33625, by the distances between
    /// their homogeneous control points, so a loft through arcs or conics keeps the shape it was
    /// made with then. `false` (the default and [`loft`]'s) spaces them by points on them, so
    /// where the loft lies does not change its shape
    /// (the kernel's `sweep::skin_ends::SkinStarts`).
    pub homogeneous_spacing: bool,
    /// The sections come matched ([`match_loft_section_runs`]), and one whose plane turns from the
    /// one before keeps its start as given. `false` (the default and [`loft`]'s) compares its
    /// starts with the section before, laid over it. Full circles, the sections after them, and
    /// sections on parallel planes are started alike either way (the kernel's
    /// `sweep::skin_ends::SectionMatch::Turns`).
    pub turns_matched: bool,
    /// What becomes of a loft whose wall runs through itself: made again by default.
    pub walls: LoftWalls,
}

impl Default for LoftOptions {
    fn default() -> Self {
        Self {
            align_circle_seams: true,
            homogeneous_spacing: false,
            turns_matched: false,
            walls: LoftWalls::MadeAgain,
        }
    }
}

/// [`loft`] with `options` ([`LoftOptions`]).
///
/// # Errors
/// As [`loft`].
pub fn loft_with(
    sections: &[Vec<Curve>],
    degree: u32,
    cap: bool,
    options: LoftOptions,
) -> Result<Body> {
    let starts = SkinStarts {
        align_circle_seams: options.align_circle_seams,
        homogeneous_spacing: options.homogeneous_spacing,
        matched: if options.turns_matched {
            SectionMatch::Turns
        } else {
            SectionMatch::Unmatched
        },
    };
    let leaves = [LoftLeave::default(); 2];
    skinned_loft(sections, degree, cap, leaves, starts, options.walls)
}

/// How a loft leaves its first section and arrives at its last, against the loft with no
/// condition there: today's derivative across the section turned by `angle` (radians, within
/// 85 degrees either way, positive from the section plane's normal towards the section's
/// outward normal; only on a section in a plane) and scaled by `strength` (above 0, below 3).
/// The default, `(0, 1)`, is the loft as without it (the kernel's `sweep::skin_ends::Leave`).
pub use solidcore::sweep::skin_ends::Leave as LoftLeave;

/// The kernel's ends for `leaves`: free where both are the default, else both conditioned.
fn leave_ends(leaves: [LoftLeave; 2]) -> [SkinEnd; 2] {
    if leaves.iter().all(LoftLeave::is_default) {
        [SkinEnd::Free; 2]
    } else {
        leaves.map(SkinEnd::Leave)
    }
}

/// The kernel's refusal of a loft's leaves as ops' error, in its words: which end, and why.
fn leave_refused(e: &SolidError) -> Option<Error> {
    use solidcore::error::sweep::SweepFailure;
    use solidcore::error::Reason;
    let SolidError::Failed(f) = e else {
        return None;
    };
    let Reason::Sweep(failure) = &f.reason else {
        return None;
    };
    let reason = match *failure {
        SweepFailure::LoftEndStrength { end: 0, .. } => {
            "the first section's strength is not a number above 0 and below 3"
        }
        SweepFailure::LoftEndStrength { .. } => {
            "the last section's strength is not a number above 0 and below 3"
        }
        SweepFailure::LoftEndAngle { end: 0, .. } => {
            "the first section's angle is not a number within 85 degrees either way"
        }
        SweepFailure::LoftEndAngle { .. } => {
            "the last section's angle is not a number within 85 degrees either way"
        }
        SweepFailure::LoftEndAngleOffPlane { end: 0 } => {
            "an angle at the first section needs a section that lies in a plane"
        }
        SweepFailure::LoftEndAngleOffPlane { .. } => {
            "an angle at the last section needs a section that lies in a plane"
        }
        SweepFailure::LoftEndTurnedFlat { end: 0 } => {
            "the first section's angle turns the loft into the section's plane"
        }
        SweepFailure::LoftEndTurnedFlat { .. } => {
            "the last section's angle turns the loft into the section's plane"
        }
        SweepFailure::LoftEndFolds {
            first: true,
            last: true,
        } => {
            "the loft's walls may fold with the angle and strength at both ends: lower the strength or the angle"
        }
        SweepFailure::LoftEndFolds { first: true, .. } => {
            "the loft's walls may fold with the angle and strength at the first section: lower the strength or the angle"
        }
        SweepFailure::LoftEndAngleWithHoles { .. } => "an angle at a loft end whose sections have holes",
        SweepFailure::LoftEndDegree { .. } => {
            "an angle or strength at a loft end needs the cubic loft across its sections"
        }
        SweepFailure::LoftEndFolds { .. } => {
            "the loft's walls may fold with the angle and strength at the last section: lower the strength or the angle"
        }
        SweepFailure::LoftWallsFold { .. } => "the loft's walls fold",
        _ => return None,
    };
    Some(Error::Refused {
        operation: "loft",
        reason,
    })
}

/// [`loft`] through sections matched and started alike
/// ([`match_loft_section_runs`]), leaving its first section and arriving at its last as
/// `leaves` say: with either not the default, both ends are conditioned against the loft
/// without them (as built, its parameters across the sections included) and the skin is cubic
/// across the sections; with both the default it is [`loft`]'s, except that a section whose
/// plane turns from the one before keeps its start (the match's pairing) where [`loft`] moves
/// it to the nearest start with the section planes superposed. A conditioned loft whose walls
/// are not proved regular is refused, in every mode.
///
/// # Errors
/// As [`loft`]; [`Error::Refused`] for a leave the kernel refuses (a strength or an angle out
/// of range, an angle at a section that does not lie in a plane or whose sections have holes,
/// an angle that turns the loft into the section's plane, walls not proved free of folds),
/// naming the end.
///
/// `homogeneous_spacing` as [`LoftOptions::homogeneous_spacing`].
pub fn loft_leaving(
    sections: &[Vec<Curve>],
    degree: u32,
    cap: bool,
    leaves: [LoftLeave; 2],
    homogeneous_spacing: bool,
) -> Result<Body> {
    let walls = LoftWalls::MadeAgain;
    loft_leaving_with(sections, degree, cap, leaves, homogeneous_spacing, walls)
}

/// [`loft_leaving`] with `walls` as [`LoftOptions::walls`]. A loft with a leave that is not the
/// default takes no notice of it.
///
/// # Errors
/// As [`loft_leaving`].
pub fn loft_leaving_with(
    sections: &[Vec<Curve>],
    degree: u32,
    cap: bool,
    leaves: [LoftLeave; 2],
    homogeneous_spacing: bool,
    walls: LoftWalls,
) -> Result<Body> {
    let starts = matched(homogeneous_spacing);
    skinned_loft(sections, degree, cap, leaves, starts, walls)
}

/// The starts of sections matched and started alike, spaced as
/// [`LoftOptions::homogeneous_spacing`] says.
fn matched(homogeneous_spacing: bool) -> SkinStarts {
    SkinStarts {
        homogeneous_spacing,
        ..SkinStarts::MATCHED
    }
}

/// The skin of [`loft`], [`loft_with`] and [`loft_leaving`], its sections started as `starts`
/// says.
fn skinned_loft(
    sections: &[Vec<Curve>],
    degree: u32,
    cap: bool,
    leaves: [LoftLeave; 2],
    starts: SkinStarts,
    walls: LoftWalls,
) -> Result<Body> {
    if sections.len() < 2 || sections.len() > MAX_CURVES || !(1..=3).contains(&degree) {
        return Err(Error::Argument);
    }
    let ends = leave_ends(leaves);
    let all: Vec<Curve> = sections.iter().flatten().cloned().collect();
    making("loft", |k| {
        let made = parsed!(parse(k, &all));
        if sections
            .iter()
            .any(|s| s.is_empty() || s.len() > MAX_CURVES)
        {
            return Ok(Err(Error::Argument));
        }
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        if ends == [SkinEnd::Free; 2] {
            if let Some(planar) = planar_sides(k, &counts, &made.curves, cap)? {
                return Ok(planar);
            }
        }
        let curves = made.refs();
        let (skin, remade) = k.with_loft_walls_noted(walls, |k| {
            create_loft_primitive(k, &counts, &curves, degree as usize, cap, ends, starts)
        });
        let stopped = matches!(&skin, Err(e) if e.is_unported_or_cancelled());
        let done = match skin {
            Ok(r) => finish_closed(k, r.brep, if cap { Expect::SOLID } else { Expect::FACES }),
            Err(e) => Ok(Err(leave_refused(&e).unwrap_or_else(|| status(e)))),
        };
        if remade && !stopped {
            return checked_remade(k, done?);
        }
        done
    })
}

/// A loft whose wall the kernel made again, as the first ran through itself
/// (tangency-labs/solidcraft#38194). Between sections it can only just join up, the new wall turns on
/// too sharp a rim or doubles back; the body is then no solid or fails the check, whose words
/// say nothing of the sections. Such a loft is refused with what to do about them.
fn checked_remade(k: &mut Kernel, made: Out<Brep>) -> solidcore::Result<Out<Brep>> {
    if let Ok(mut b) = made {
        match check_brep(k, &mut b, CheckLevel::Level2) {
            Ok(c) if c.pointers.is_passed() && c.assert_valid == Some(true) => return Ok(Ok(b)),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(Err(status(SolidError::invalid_input("loft", WALLS_CROSS))))
}

/// A loft of two sections of lines in equal number (three or more), each one closed loop,
/// whose every side (a line of the first section, its partner in the second and the lines
/// between their ends) is flat: the sides as planar faces on their lines and, with `cap`, the
/// sections as the caps, stitched and oriented. A side between parallel lines of different
/// lengths (a tapered duct) is a planar trapezoid, which the skin would make a bilinear
/// B-spline surface. Where the sections share a corner on their planes' common line (within
/// 1e-9) the side there is a triangle, and where they share a whole edge on it there is no side:
/// the caps meet along it (two equal rectangles on planes at an angle, sharing an edge on their
/// common line, loft to a wedge). `None` for any other loft, or where the kernel does not prove
/// a section closed, a quadrilateral side's fourth corner on the plane of the other three (the
/// kernel's [`path::point_off_plane_of`] at 1e-9 of its size), every side collapsed, or where
/// the planar faces do not build or stitch: the skin takes it. A side whose two lines cross
/// each other is refused as the skin refuses it (solidcraft#41818).
fn planar_sides(
    k: &mut Kernel,
    counts: &[usize],
    curves: &[KCurve],
    cap: bool,
) -> solidcore::Result<Option<Out<Brep>>> {
    let &[n0, n1] = counts else {
        return Ok(None);
    };
    if n0 != n1
        || n0 < 3
        || curves.len() != n0 + n1
        || curves
            .iter()
            .any(|c| !matches!(c.kind(), CurveKind::Line(_)))
    {
        return Ok(None);
    }
    let (first, second) = curves.split_at(n0);
    if !path::closed_loop(k, first, 1e-6)?.is_yes() || !path::closed_loop(k, second, 1e-6)?.is_yes()
    {
        return Ok(None);
    }
    let (mut bottom, mut top) = (Vec::new(), Vec::new());
    for c in first {
        bottom.push(c.ends(k)?.start);
    }
    for c in second {
        top.push(c.ends(k)?.start);
    }
    let corner = |pts: &[Point3], i: usize| pts.get(i % n0).copied();
    // each side's corners, a corner the two sections share (within 1e-9) taken once: four for a
    // quadrilateral, three for a triangle (the sections meet at a point of their planes'
    // common line), two where the side's lines are one line (the sections share an edge on
    // that line): no side there, the caps meet along it
    let side = |i: usize| -> Option<Vec<Point3>> {
        let (a0, a1, b0, b1) = (
            corner(&bottom, i)?,
            corner(&top, i)?,
            corner(&bottom, i + 1)?,
            corner(&top, i + 1)?,
        );
        // in order round the side: a0, the next bottom corner, its top partner, a0's partner
        let ring = [a0, b0, b1, a1];
        let mut pts: Vec<Point3> = Vec::new();
        for p in ring {
            let same = |q: &Point3| directed::segment_apart(*q, p, 1e-9).is_err();
            if !pts.last().is_some_and(same) {
                pts.push(p);
            }
        }
        if pts.len() > 1
            && pts
                .first()
                .zip(pts.last())
                .is_some_and(|(f, l)| directed::segment_apart(*f, *l, 1e-9).is_err())
        {
            pts.pop();
        }
        Some(pts)
    };
    let mut sides: Vec<Vec<Point3>> = Vec::new();
    for i in 0..n0 {
        let Some(pts) = side(i) else {
            return Ok(None);
        };
        match pts.len() {
            // the sections share this edge: no side
            0..=2 => {}
            3 => sides.push(pts),
            _ => {
                // its fourth corner on the plane of the other three
                let (Some(&p0), Some(&p1), Some(&p2), Some(&p3)) =
                    (pts.first(), pts.get(1), pts.get(2), pts.get(3))
                else {
                    return Ok(None);
                };
                let (Ok(s0), Ok(s1), Ok(s2)) = (
                    directed::segment_apart(p0, p1, 1e-9),
                    directed::segment_apart(p1, p2, 1e-9),
                    directed::segment_apart(p2, p0, 1e-9),
                ) else {
                    return Ok(None);
                };
                let triangle = [KCurve::from(s0), KCurve::from(s1), KCurve::from(s2)];
                if path::point_off_plane_of(k, &triangle, p3, 1e-9).ok() != Some(Verdict::No) {
                    return Ok(None);
                }
                sides.push(pts);
            }
        }
    }
    // a loft whose sides all collapse (the sections one loop) is no solid: the skin takes it
    if sides.is_empty() {
        return Ok(None);
    }
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    let region = b.infinite_region();
    let tol = 1e-6;
    let mut walls: Vec<FaceId> = Vec::new();
    let built = build_faces(&mut b, |b, fenv| -> Out<()> {
        let mut face = |b: &mut Brep,
                        fenv: &mut FaceBuildEnv<'_, '_>,
                        pts: &[Point3]|
         -> Out<Option<FaceId>> {
            let mut edges = Vec::new();
            for (i, &p) in pts.iter().enumerate() {
                let q = pts.get(i + 1).or_else(|| pts.first()).copied().unwrap_or(p);
                edges.push(KCurve::from(called(Line::create_line_segment(
                    3, p, q, None,
                ))?));
            }
            called(create_planar_face_with_3d_curves(
                k, b, region, &edges, tol, fenv,
            ))
        };
        if cap {
            face(b, fenv, &bottom)?;
            face(b, fenv, &top)?;
        }
        for pts in &sides {
            walls.extend(face(b, fenv, pts)?);
        }
        Ok(())
    });
    // a side the face builder will not take as planar (its own test is absolute, the flatness
    // proof above is relative to the loft's size) or a stitch that fails: the skin takes the
    // loft, as it takes any loft not proved planar, rather than the loft being refused
    if built.is_err() || stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()).is_err() {
        return Ok(None);
    }
    b.refresh_cached_topology();
    // a flat side whose two lines cross is two triangles that touch there, one of them inside out
    let lines: Vec<Option<&KCurve>> = curves.iter().map(Some).collect();
    for face in walls {
        if let Err(e) = refuse_crossed_sections(k, &b, face, &lines) {
            return Ok(Some(Err(leave_refused(&e).unwrap_or_else(|| status(e)))));
        }
    }
    finish_closed(k, b, if cap { Expect::SOLID } else { Expect::FACES }).map(Some)
}

/// Whether a loft section (its plane's normal and its middle) faces back from the section
/// before it (its normal as turned along the loft, and its middle): the kernel's
/// [`solidcore::geom::plane_height::faces_back`]. The application winds the section the other
/// way round when it does.
#[must_use]
pub fn loft_section_faces_back(
    before_normal: [f64; 3],
    before_middle: [f64; 3],
    normal: [f64; 3],
    middle: [f64; 3],
) -> bool {
    solidcore::geom::plane_height::faces_back(
        v3(before_normal),
        v3(before_middle),
        v3(normal),
        v3(middle),
    )
}

/// `directions`, taken in the plane of a loft section with the unit normal `from`, as they lie in
/// the plane of the next one with the unit normal `to`: turned by the least rotation between the
/// two, as sections are compared when they are matched
/// ([`solidcore::geom::plane_height::turned_between`]).
#[must_use]
pub fn loft_directions_turned(
    directions: &[[f64; 3]],
    from: [f64; 3],
    to: [f64; 3],
) -> Vec<[f64; 3]> {
    directions
        .iter()
        .map(|&d| {
            let d = solidcore::geom::plane_height::turned_between(v3(d), v3(from), v3(to));
            [d.x, d.y, d.z]
        })
        .collect()
}

/// Where the polyline `points` leaves the plane through `origin` with unit normal `normal`
/// (within `tol`), in order: the index of the segment and the point. The kernel's
/// [`solidcore::geom::plane_height::plane_departures`]; a loft opens a closed guide rail at
/// the first of them on its first section.
#[must_use]
pub fn polyline_plane_departures(
    points: &[[f64; 3]],
    origin: [f64; 3],
    normal: [f64; 3],
    tol: f64,
) -> Vec<(usize, [f64; 3])> {
    let points: Vec<Vec3> = points.iter().map(|p| v3(*p)).collect();
    solidcore::geom::plane_height::plane_departures(&points, v3(origin), v3(normal), tol)
        .into_iter()
        .map(|(k, p)| (k, [p.x, p.y, p.z]))
        .collect()
}

/// The kernel's trace of a skin: each side face with the curves it is skinned from, if traced.
type Traced = Option<Vec<(FaceId, Vec<usize>)>>;

/// A sheet skinned through `sections` as [`loft`] skins them, uncapped, and which curves each of
/// its record faces (in order) is skinned from: indices, ascending, into the sections' curves
/// taken section by section (curve `k` of section `s` is `s n + k`, for `n` curves a section);
/// `None` when the kernel did not trace the skin. Every section has the same number of curves,
/// joined end to end (open or closed). One skin takes its parameters across the sections from
/// every column at once, so neighbouring faces share their seam; columns skinned each on its own
/// take parameters of their own, and their seams part (tangency-labs/solidcraft#14048). The skin
/// joins each section's curves into one, each over its own parameter span, so a line is first a
/// NURBS line and every B-spline is reparameterised onto [0, 1] (the same curve): the sections
/// then join at the same knots. The sources are the kernel's trace of the skin
/// (`create_skin_primitive_with_sources`): a curve with a kink of its own runs along several
/// faces, curves that continue each other at the same speed can share one, and a closed section
/// the skin turns to match its neighbour gives a face other curves there than in the others.
///
/// # Errors
/// [`Error::Argument`] for fewer than two sections, sections of different counts of curves, a
/// degree outside 1 to 3, more than [`MAX_CURVES`] curves in all or a curve refused; the
/// kernel's status; [`Error::Empty`].
pub fn loft_sheet(sections: &[Vec<Curve>], degree: u32) -> Result<(Body, Option<Vec<Vec<usize>>>)> {
    skinned_sheet(sections, degree, [SkinEnd::Free; 2], SkinStarts::default())
}

/// [`loft_sheet`] through sections matched and started alike, leaving its first section and
/// arriving at its last as `leaves` say, as [`loft_leaving`] takes them (an angle needs an end
/// section that lies in a plane: a straight open section has none; a section whose plane turns
/// keeps its start).
///
/// # Errors
/// As [`loft_sheet`]; [`Error::Refused`] for a leave the kernel refuses, as [`loft_leaving`].
pub fn loft_sheet_leaving(
    sections: &[Vec<Curve>],
    degree: u32,
    leaves: [LoftLeave; 2],
    homogeneous_spacing: bool,
) -> Result<(Body, Option<Vec<Vec<usize>>>)> {
    let starts = matched(homogeneous_spacing);
    skinned_sheet(sections, degree, leave_ends(leaves), starts)
}

/// [`loft_sheet_leaving`] with how it leaves its first section and arrives at its last given
/// as [`loft_with_ends`] takes them (at least one [`LoftEnd::Square`]): the sheet of
/// [`loft_with_ends`]'s skin, uncapped, cubic across the sections (quartic for an end of
/// order 3), with the sources [`loft_sheet`] gives. Every section must lie in a plane for a
/// square end, as there.
///
/// # Errors
/// As [`loft_sheet`]; [`Error::Argument`] for no square end, a weight that is not a number above
/// 0 or an order outside 1 to [`LOFT_END_MOST_ORDER`].
pub fn loft_sheet_with_ends(
    sections: &[Vec<Curve>],
    ends: [LoftEnd; 2],
    homogeneous_spacing: bool,
) -> Result<(Body, Option<Vec<Vec<usize>>>)> {
    let starts = matched(homogeneous_spacing);
    skinned_sheet(sections, 3, square_ends(ends)?, starts)
}

/// `ends` as the kernel's skin takes them, checked: at least one square or drafted, each one's
/// weight a number above 0, its order 1 to [`LOFT_END_MOST_ORDER`] and its draft a number within
/// [`LOFT_END_MOST_DRAFT`] (a draft of 0 is square).
fn square_ends(ends: [LoftEnd; 2]) -> Result<[SkinEnd; 2]> {
    if ends == [LoftEnd::Free; 2] {
        return Err(Error::Argument);
    }
    let mut kernel_ends = [SkinEnd::Free; 2];
    for (to, end) in kernel_ends.iter_mut().zip(ends) {
        let (weight, order, angle) = match end {
            LoftEnd::Free => continue,
            LoftEnd::Square { weight, order, .. } => (weight, order, 0.0),
            LoftEnd::Drafted {
                angle,
                weight,
                order,
            } => (weight, order, angle),
        };
        if !(weight > 0.0 && weight.is_finite())
            || !(1..=LOFT_END_MOST_ORDER).contains(&order)
            || angle.is_nan()
            || angle.abs() > LOFT_END_MOST_DRAFT
        {
            return Err(Error::Argument);
        }
        *to = if angle == 0.0 {
            SkinEnd::Square {
                weight,
                order,
                by_control_points: matches!(
                    end,
                    LoftEnd::Square {
                        by_control_points: true,
                        ..
                    }
                ),
            }
        } else {
            SkinEnd::Drafted {
                angle,
                weight,
                order,
            }
        };
    }
    Ok(kernel_ends)
}

/// The first strip of a sheet loft through `sections` (each its curves, matched one to one as
/// [`loft_sheet`] takes them), skinned across them at `degree`, that has no area:
/// `Some((section, curve))` naming curve `curve` of sections `section` and `section + 1`. A ruled
/// skin (degree 1) has a strip between each two sections' matched curves, of no area where both
/// lie on one straight line. A skin of higher degree interpolates each column of matched curves
/// across every section, so a strip of it lies on a line only where the whole column does
/// (`section` 0 then); two sections of it on a line between others off it make a strip that
/// bends off the line. A curve lies on a line exactly when its control points do (the kernel's
/// [`points_on_a_line`], within `tol`); an arc never does. Such a strip is a line, not a
/// surface, so the skin through it is refused; a caller can say so before skinning.
#[must_use]
pub fn loft_strip_without_area(
    sections: &[Vec<Curve>],
    degree: u32,
    tol: f64,
) -> Option<(usize, usize)> {
    let points = |c: &Curve| -> Option<Vec<Vec3>> {
        match c {
            Curve::Line { start, end } => Some(vec![Vec3::from(*start), Vec3::from(*end)]),
            Curve::Arc { .. } => None,
            Curve::Nurbs { points, .. } => {
                Some(points.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect())
            }
        }
    };
    // The points of curve `j` of each of `rows`, `None` where one is an arc.
    let column = |rows: &[Vec<Curve>], j: usize| -> Option<Vec<Vec3>> {
        let mut pts = Vec::new();
        for row in rows {
            pts.extend(points(row.get(j)?)?);
        }
        Some(pts)
    };
    let curves = sections.first().map_or(0, Vec::len);
    let on_a_line = |rows: &[Vec<Curve>], j: usize| {
        column(rows, j).is_some_and(|pts| points_on_a_line(&pts, tol))
    };
    if degree > 1 {
        return (0..curves)
            .find(|j| on_a_line(sections, *j))
            .map(|j| (0, j));
    }
    sections
        .windows(2)
        .enumerate()
        .find_map(|(k, pair)| (0..curves).find(|j| on_a_line(pair, *j)).map(|j| (k, j)))
}

/// The skin of [`loft_sheet`], [`loft_sheet_leaving`] and [`loft_sheet_with_ends`], its sections
/// started as `starts` says.
fn skinned_sheet(
    sections: &[Vec<Curve>],
    degree: u32,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
) -> Result<(Body, Option<Vec<Vec<usize>>>)> {
    let n = sections.first().map_or(0, Vec::len);
    if sections.len() < 2
        || !(1..=3).contains(&degree)
        || n == 0
        || sections.iter().any(|s| s.len() != n)
    {
        return Err(Error::Argument);
    }
    let all: Vec<Curve> = sections.iter().flatten().map(nurbs_line).collect();
    let made = run(
        "loft_sheet",
        |k| -> solidcore::Result<Out<(Brep, Traced)>> {
            let mut made = parsed!(parse(k, &all));
            let unit = Extent1d::from_min_max(0.0, 1.0);
            for c in &mut made.curves {
                if matches!(c.kind(), CurveKind::BSpline(_)) {
                    c.edit_parameterization(k, &unit)?;
                }
            }
            let counts = vec![n; sections.len()];
            let refs = made.refs();
            let (skin, sources) = match create_skin_primitive_with_sources_and_ends(
                k,
                &counts,
                &refs,
                degree as usize,
                false,
                ends,
                starts,
            ) {
                Ok(r) => r,
                Err(e) => return Ok(Err(leave_refused(&e).unwrap_or_else(|| status(e)))),
            };
            if let Err(e) = refuse_folded_wall(k, &skin, &refs) {
                return Ok(Err(leave_refused(&e).unwrap_or_else(|| status(e))));
            }
            let traced = match sources {
                SkinSources::Traced(faces) => Some(faces),
                SkinSources::NotTraced { .. } => None,
            };
            let mut brep = skin.brep;
            // a ruling tangent to its section at the section's end (an oloid's patch, #30146)
            solidcore::topology::brep::flat_corners_off::moved_off_flat_corners(k, &mut brep)?;
            Ok(finish_closed(k, brep, Expect::FACES)?.map(|b| (b, traced)))
        },
    )?;
    let (brep, traced) = made?;
    let body = Body::new(brep);
    let Some(traced) = traced else {
        return Ok((body, None));
    };
    let (_, order) = body.to_record()?;
    let mut sources: BTreeMap<FaceId, Vec<usize>> = traced.into_iter().collect();
    // every face of an uncapped skin is a side face, traced
    let faces = order
        .faces
        .iter()
        .map(|f| sources.remove(f))
        .collect::<Option<Vec<_>>>()
        .ok_or(Error::Exception)?;
    Ok((body, Some(faces)))
}

/// A point of a loft's end section as its curves are given to the loft: the curve (an index
/// among that section's curves) and the fraction of that curve's own parameter range, in
/// [0, 1].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftEndAt {
    /// The curve, an index among the end section's curves.
    pub curve: usize,
    /// The fraction of the curve's parameter range.
    pub fraction: f64,
}

/// What a loft with no end condition does at a point of an end section: what
/// [`loft_leaving`]'s angle and strength act on there (the kernel's
/// `sweep::loft_end_frames::EndFrame`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftEndFrame {
    /// The point, on the loft.
    pub foot: [f64; 3],
    /// The unit direction the loft leaves the section in, into the loft (today's derivative
    /// across the section, negated at the last section).
    pub leaving: [f64; 3],
    /// That derivative's length when the parameter across the sections runs from 0 to 1.
    pub speed: f64,
    /// The section's unit tangent there.
    pub tangent: [f64; 3],
    /// The section plane's unit normal towards the loft; `None` where the section does not lie
    /// in a plane (or the loft leaves along it): an angle is refused there.
    pub normal: Option<[f64; 3]>,
    /// The section's outward unit normal in its plane there (the side a positive angle turns
    /// to); `None` with `normal`.
    pub outward: Option<[f64; 3]>,
}

impl LoftEndFrame {
    fn of(f: solidcore::sweep::loft_end_frames::EndFrame) -> Self {
        let a = |v: Vec3| [v.x, v.y, v.z];
        Self {
            foot: a(f.foot),
            leaving: a(f.leaving),
            speed: f.speed,
            tangent: a(f.tangent),
            normal: f.normal.map(a),
            outward: f.outward.map(a),
        }
    }
}

/// The frames at `at` (`at[0]` on the first section, `at[1]` on the last) of the loft
/// [`loft_leaving`] measures its leaves against: the skin through `sections` with no end
/// condition, `degree` across them, as [`loft_leaving`] builds it before conditioning it.
///
/// # Errors
/// [`Error::Argument`] for a section or number refused, a point not on its section (its curve
/// not one of the section's, its fraction outside [0, 1], or the loft not passing through it),
/// and a loft with no derivative there; the kernel's status.
pub fn loft_end_frames(
    sections: &[Vec<Curve>],
    degree: u32,
    cap: bool,
    at: [LoftEndAt; 2],
    homogeneous_spacing: bool,
) -> Result<[LoftEndFrame; 2]> {
    if sections.len() < 2 || sections.len() > MAX_CURVES || !(1..=3).contains(&degree) {
        return Err(Error::Argument);
    }
    let all: Vec<Curve> = sections.iter().flatten().cloned().collect();
    end_frames(
        "loft_end_frames",
        sections,
        &all,
        degree,
        cap,
        at,
        false,
        homogeneous_spacing,
    )
}

/// [`loft_end_frames`] for the sheet [`loft_sheet_leaving`] measures its leaves against: its
/// curves as [`loft_sheet`] takes them (a line as a NURBS line, a B-spline on [0, 1]),
/// uncapped.
///
/// # Errors
/// As [`loft_end_frames`].
pub fn loft_sheet_end_frames(
    sections: &[Vec<Curve>],
    degree: u32,
    at: [LoftEndAt; 2],
    homogeneous_spacing: bool,
) -> Result<[LoftEndFrame; 2]> {
    let n = sections.first().map_or(0, Vec::len);
    if sections.len() < 2
        || !(1..=3).contains(&degree)
        || n == 0
        || sections.iter().any(|s| s.len() != n)
    {
        return Err(Error::Argument);
    }
    let all: Vec<Curve> = sections.iter().flatten().map(nurbs_line).collect();
    end_frames(
        "loft_sheet_end_frames",
        sections,
        &all,
        degree,
        false,
        at,
        true,
        homogeneous_spacing,
    )
}

/// The kernel's end frames of the skin through `all` (the curves of `sections`, as the loft
/// takes them; with `unit`, each B-spline on [0, 1] as [`loft_sheet`] puts it).
fn end_frames(
    name: &'static str,
    sections: &[Vec<Curve>],
    all: &[Curve],
    degree: u32,
    cap: bool,
    at: [LoftEndAt; 2],
    unit: bool,
    homogeneous_spacing: bool,
) -> Result<[LoftEndFrame; 2]> {
    use solidcore::sweep::loft_end_frames::{loft_end_frames as frames, EndAt};
    run(name, |k| -> solidcore::Result<Out<[LoftEndFrame; 2]>> {
        let mut made = parsed!(parse(k, all));
        if unit {
            let range = Extent1d::from_min_max(0.0, 1.0);
            for c in &mut made.curves {
                if matches!(c.kind(), CurveKind::BSpline(_)) {
                    c.edit_parameterization(k, &range)?;
                }
            }
        }
        if sections
            .iter()
            .any(|s| s.is_empty() || s.len() > MAX_CURVES)
        {
            return Ok(Err(Error::Argument));
        }
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        let at = at.map(|a| EndAt {
            curve: a.curve,
            fraction: a.fraction,
        });
        match frames(
            k,
            &counts,
            &made.refs(),
            degree as usize,
            cap,
            at,
            homogeneous_spacing,
        ) {
            Ok(f) => Ok(Ok(f.map(LoftEndFrame::of))),
            Err(e) => Ok(Err(argument_or_status(e))),
        }
    })?
}

/// An exported sheet through two closed planar sections, tangent at one end along their centre connector.
/// `tangent_at` selects the section (0 or 1); `crown` scales the derivative at that end only.
/// With `faced`, orient the walls out of the sectioned region. The source lists are in the
/// returned record's face order, indexing the original curves flattened in section order.
///
/// # Errors
/// The kernel's refusals for invalid sections, a degenerate tangent or an invalid sheet.
pub fn loft_sheet_planar_g1(
    sections: &[LoftSection; 2],
    tangent_at: usize,
    crown: f64,
    faced: bool,
) -> Result<(solidcore_record::brep::Brep, Vec<Vec<usize>>)> {
    use solidcore::sweep::{loft_sections::LoftSection as Input, skin_planar_g1::skin_planar_g1};
    let given = sections.each_ref().map(|s| Input {
        origin: convert::vec3(s.plane.origin),
        x: convert::vec3(s.plane.x),
        y: convert::vec3(s.plane.y),
        segs: s.segs.iter().map(convert::seg2).collect(),
    });
    let made = run("loft_sheet_planar_g1", |k| {
        match skin_planar_g1(k, &given, tangent_at, crown, faced, MAX_CURVES) {
            Ok(skin) => Ok(finish_closed(k, skin.brep, Expect::FACES)?.map(|b| (b, skin.sources))),
            Err(e) => Ok(Err(status(e))),
        }
    })??;
    let (brep, sources) = made;
    let body = Body::new(brep);
    let report = body.check(crate::CheckLevel::All)?;
    if !report.is_valid() {
        return Err(Error::Internal(format!("loft_sheet_planar_g1: {report}")));
    }
    let (record, order) = body.to_record()?;
    let mut sources: BTreeMap<FaceId, Vec<usize>> = sources.into_iter().collect();
    let faces = order
        .faces
        .iter()
        .map(|f| sources.remove(f))
        .collect::<Option<Vec<_>>>()
        .ok_or(Error::Exception)?;
    Ok((record, faces))
}

/// `c` as [`loft_sheet`] skins it: a line as a NURBS line over [0, 1], any other curve as it is.
fn nurbs_line(c: &Curve) -> Curve {
    match c {
        Curve::Line { start, end } => Curve::Nurbs {
            degree: 1,
            points: vec![
                [start[0], start[1], start[2], 1.0],
                [end[0], end[1], end[2], 1.0],
            ],
            knots: vec![0.0, 0.0, 1.0, 1.0],
        },
        _ => c.clone(),
    }
}

/// How a [`loft_with_ends`] leaves its first section or arrives at its last.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LoftEnd {
    /// As the skin through the sections runs: no condition.
    #[default]
    Free,
    /// Square to the section's plane, towards the side the next section is on. Each point
    /// of the section leaves with `weight` times the speed of its straight way to the point it
    /// is joined to in the next section: 1 is that speed, less turns towards the next section
    /// sooner, more runs on square to the plane for longer. `order` is how many derivatives
    /// across the section it fixes: 1 the direction alone, tangent (G1) to the section's
    /// prism square to its plane (an extrusion of it); 2 also no bend across the section,
    /// curvature continuous (G2) with that prism; 3 also no change of that bend (G3). Orders
    /// past 1 make the skin of degree 3 (order 2) or 4 (order 3) across the sections.
    Square {
        /// The weight, above 0.
        weight: f64,
        /// The derivatives across the section fixed, 1 to [`LOFT_END_MOST_ORDER`].
        order: usize,
        /// Between two circles, the speeds are measured between their arcs' control points, as
        /// before tangency-labs/solidcraft#38055, which creases the wall at the arcs' ends: for
        /// a caller that keeps the shape of a loft it made then. `false` measures between the
        /// circles' points, and about one axis the wall is a surface of revolution.
        by_control_points: bool,
    },
    /// Along the section's drafted extrusion: as [`LoftEnd::Square`], each line of the section
    /// leaving along the plane through it that leans `angle` (radians) from square, outward
    /// from the section's inside (positive) or in over it (negative) on the way into the loft,
    /// each circle arc along the cone about its centre that leans so; with one length for the
    /// whole section, `weight` times the mean speed of its points' straight ways to the next
    /// section. It meets that drafted extrusion (a body's drafted walls, where the section is
    /// its face) with G1, G2 or G3 exactly. Only for sections of one closed loop of lines and
    /// circle arcs whose corners join two lines or are smooth, within
    /// [`LOFT_END_MOST_DRAFT`]; at angle 0 it is [`LoftEnd::Square`].
    Drafted {
        /// The draft, radians.
        angle: f64,
        /// The weight, above 0.
        weight: f64,
        /// The derivatives across the section fixed, 1 to [`LOFT_END_MOST_ORDER`].
        order: usize,
    },
}

/// The largest draft a [`LoftEnd::Drafted`] takes either way: 85 degrees, in radians.
pub const LOFT_END_MOST_DRAFT: f64 = solidcore::sweep::skin_ends::DRAFT_MOST_ANGLE;

/// The most derivatives across its section a [`LoftEnd::Square`] fixes: G3.
pub const LOFT_END_MOST_ORDER: usize = solidcore::sweep::skin_ends::SQUARE_MOST_ORDER;

/// A capped skin through `sections` as [`loft`] makes it, cubic across them, with how it
/// leaves its first section and arrives at its last (`ends`; at least one of them
/// [`LoftEnd::Square`]). Two sections and one square end make a quadratic skin: three
/// conditions.
///
/// # Errors
/// [`Error::Argument`] for a section or number refused, both ends free, a weight that is not a
/// number above 0 and an order outside 1 to [`LOFT_END_MOST_ORDER`]; the kernel's status
/// (an end section or its neighbour that does not span a unique plane, open sections when
/// `cap` is true or a drafted end is asked, an end whose next section's centre lies in its
/// plane, walls that cross or meet in one point between two sections); [`Error::Refused`] for
/// walls that fold; [`Error::Empty`], [`Error::NotSolid`]. With a capped loft and a square or
/// drafted end whose weight differs from 1, [`Error::Refused`] too for a crossing found between
/// its trimmed faces or within a face, and for a result with no volume. Unit weights keep the
/// existing acceptance unchanged.
pub fn loft_with_ends(
    sections: &[Vec<Curve>],
    cap: bool,
    ends: [LoftEnd; 2],
    homogeneous_spacing: bool,
) -> Result<Body> {
    let starts = SkinStarts {
        homogeneous_spacing,
        ..SkinStarts::default()
    };
    ended_loft(sections, cap, ends, starts, false)
}

/// [`loft_with_ends`] through sections matched and started alike
/// ([`match_loft_section_runs`]), each keeping its start as given, as [`loft_leaving`] keeps
/// it: curve `i` of every section bounds wall `i`. [`loft_with_ends`] starts a full circle where
/// the circle before it starts, and a section whose plane turns from the one before at the start
/// nearest that one's, which undoes a pairing the caller chose.
///
/// The farther apart across the paired points lie, the faster the walls leave, so that they can run
/// past the other end and back through its cap: such a solid is refused, whatever its strengths.
///
/// # Errors
/// As [`loft_with_ends`]; [`Error::Refused`] where the walls pass through a cap or themselves.
pub fn loft_matched_with_ends(
    sections: &[Vec<Curve>],
    cap: bool,
    ends: [LoftEnd; 2],
    homogeneous_spacing: bool,
) -> Result<Body> {
    ended_loft(sections, cap, ends, matched(homogeneous_spacing), true)
}

/// The loft of [`loft_with_ends`] and [`loft_matched_with_ends`], its sections started as
/// `starts` says; `paired` as [`finish_strengthened_loft`] takes it.
fn ended_loft(
    sections: &[Vec<Curve>],
    cap: bool,
    ends: [LoftEnd; 2],
    starts: SkinStarts,
    paired: bool,
) -> Result<Body> {
    if sections.len() < 2 || sections.len() > MAX_CURVES {
        return Err(Error::Argument);
    }
    let all: Vec<Curve> = sections.iter().flatten().cloned().collect();
    making("loft_with_ends", |k| {
        let made = parsed!(parse(k, &all));
        if sections
            .iter()
            .any(|s| s.is_empty() || s.len() > MAX_CURVES)
        {
            return Ok(Err(Error::Argument));
        }
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        match skin_ended(k, &counts, &made.refs(), cap, ends, starts) {
            Ok(Ok(b)) => finish_strengthened_loft(k, b, cap, ends, paired),
            Ok(Err(e)) => Ok(Err(e)),
            Err(e) => Ok(Err(leave_refused(&e).unwrap_or_else(|| status(e)))),
        }
    })
}

/// Whether an end's non-default strength needs the finished solid checked. Unit strengths
/// retain the construction and acceptance of saved lofts, including closely spaced sections.
fn strengthened_end(end: LoftEnd) -> bool {
    match end {
        LoftEnd::Free => false,
        LoftEnd::Square { weight, .. } | LoftEnd::Drafted { weight, .. } => weight != 1.0,
    }
}

/// The accuracy [`has_volume`] asks for: the application's own measure's, so a loft it passes
/// has a volume there too.
const LOFT_VOLUME_ACCURACY: f64 = 1e-8;

/// Whether the closed body `b` measures a volume above 0. A region the kernel is not sure is
/// material, no volume, and an integral that does not converge are all "no"; stopped work and
/// a call the kernel has not got are errors.
fn has_volume(k: &Kernel, b: &mut Brep) -> solidcore::Result<bool> {
    let request = MassPropertyRequest::centroidal();
    match centroidal_properties(|attributes| {
        brep_mass_properties_estimated(k, b, LOFT_VOLUME_ACCURACY, &request, attributes)
    }) {
        Ok(measured) => Ok(measured.volume > 0.0),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// Finish a solid with strengthened ends only after checking its trimmed faces for crossings.
/// Shared edges are not crossings, but an adjacent wall can cross the interior of its cap.
/// The queries return positive witnesses, not a certificate that every pair is disjoint, so a
/// closed result that measures no volume is refused too. A cancellation is never a refusal.
/// Sections `paired` by the caller's choice ([`loft_matched_with_ends`]) are checked at unit
/// strengths too.
pub(crate) fn finish_strengthened_loft(
    k: &mut Kernel,
    b: Brep,
    cap: bool,
    ends: [LoftEnd; 2],
    paired: bool,
) -> solidcore::Result<Out<Brep>> {
    use solidcore::topology::brep::validation::crossing::first_loft_crossing;

    let expect = if cap { Expect::SOLID } else { Expect::FACES };
    let changed = ends.map(strengthened_end);
    if !cap || (changed == [false; 2] && !paired) {
        return finish_closed(k, b, expect);
    }
    if first_loft_crossing(k, &b)?.is_none() {
        let mut made = match finish_closed(k, b, expect)? {
            Ok(b) => b,
            Err(e) => return Ok(Err(e)),
        };
        if has_volume(k, &mut made)? {
            return Ok(Ok(made));
        }
    }
    let reason = match changed {
        [true, true] => "the strengths at the first section and last section make the loft's walls pass through a cap or themselves: lower the strengths, or move the sections farther apart",
        [true, false] => "the strength at the first section makes the loft's walls pass through a cap or themselves: lower the strength, or move the sections farther apart",
        [false, true] => "the strength at the last section makes the loft's walls pass through a cap or themselves: lower the strength, or move the sections farther apart",
        [false, false] => "the loft's walls pass through a cap or themselves, as they leave square to a section and the points they join lie far apart across: move the sections farther apart, join points that lie closer, or set the ends to a lower continuity",
    };
    Ok(Err(Error::Refused {
        operation: "loft",
        reason,
    }))
}

/// The skin of [`loft_with_ends`] on the caller's kernel `k`, as the kernel made it (not yet
/// checked for faces or closedness): the profiles of `curves`, `counts` curves each, cubic
/// across them, `ends` as [`loft_with_ends`] takes them. One recipe for [`loft_with_ends`] and
/// for an application that runs its sweeps on its own kernel.
///
/// # Errors
/// The kernel's, as it reports them, a skin whose walls cross or meet in one point between two
/// sections among them; inside, [`Error::Argument`] for both ends free, a weight
/// that is not a number above 0, an order outside 1 to [`LOFT_END_MOST_ORDER`] and a draft
/// that is not a number within [`LOFT_END_MOST_DRAFT`].
pub fn skin_with_ends(
    k: &mut Kernel,
    counts: &[usize],
    curves: &[Option<&KCurve>],
    cap: bool,
    ends: [LoftEnd; 2],
    homogeneous_spacing: bool,
) -> solidcore::Result<std::result::Result<Brep, Error>> {
    let starts = SkinStarts {
        homogeneous_spacing,
        ..SkinStarts::default()
    };
    skin_ended(k, counts, curves, cap, ends, starts)
}

/// [`skin_with_ends`], its sections started as `starts` says.
fn skin_ended(
    k: &mut Kernel,
    counts: &[usize],
    curves: &[Option<&KCurve>],
    cap: bool,
    ends: [LoftEnd; 2],
    starts: SkinStarts,
) -> solidcore::Result<std::result::Result<Brep, Error>> {
    let kernel_ends = match square_ends(ends) {
        Ok(e) => e,
        Err(e) => return Ok(Err(e)),
    };
    create_loft_primitive(k, counts, curves, 3, cap, kernel_ends, starts).map(|r| Ok(r.brep))
}

/// How near its section's plane (mm) an apex lies in it, for [`apex_above`]: a distance, the
/// same `1e-9` [`loft_to_point`] proves an apex off a section of unit size by (there a ratio of
/// the section's size, at least 1).
pub const APEX_OFF_PLANE: f64 = 1e-9;

/// Whether `apex` lies on the side of the section's `plane` its normal (`plane.x × plane.y`)
/// points to: the side a loft of a section on `plane` to `apex` ([`loft_to_point`],
/// [`loft_to_point_through`]) rises to, which the application winds the section against. The
/// kernel proves the side past [`APEX_OFF_PLANE`] ([`kp::side`]).
///
/// # Errors
/// [`Error::Argument`] for an apex not proved off the plane: within [`APEX_OFF_PLANE`] of it,
/// too near that for the rounding to tell, or not finite; and for a plane with no side, its
/// axes parallel or not finite.
pub fn apex_above(plane: &solidcore_record::Plane, apex: solidcore_record::Vec3) -> Result<bool> {
    kp::side(&convert::plane(plane), convert::vec3(apex), APEX_OFF_PLANE).ok_or(Error::Argument)
}

/// A pyramid or cone from the planar `section` (one closed loop of curves, in order) to `apex`
/// (off the section's plane): the base on the section's own curves, a planar triangle on each
/// line, and on each arc or spline the ruled surface from it to the apex (to a curve of no
/// length there, the wall's pole), its face the surface's whole box; stitched and oriented. A
/// circle alone is a cone.
///
/// # Errors
/// [`Error::Argument`] for a section that is not one closed loop of lines, arcs and splines, or
/// an apex not proved off its plane; the kernel's status; [`Error::Empty`], [`Error::NotSolid`].
pub fn loft_to_point(section: &[Curve], apex: [f64; 3]) -> Result<Body> {
    if !coord_ok(&apex) {
        return Err(Error::Argument);
    }
    making("loft_to_point", |k| {
        let made = parsed!(parse(k, section));
        let curves = &made.curves;
        if curves.is_empty() || !path::closed_loop(k, curves, 1e-6)?.is_yes() {
            return Ok(Err(Error::Argument));
        }
        // each piece's start, the base's corners; a curved piece's B-spline, for its wall
        let mut corners = Vec::new();
        let mut walls: Vec<Option<BSplineCurve>> = Vec::new();
        for c in curves {
            corners.push(c.ends(k)?.start);
            walls.push(match c.kind() {
                CurveKind::Line(_) => None,
                CurveKind::Ellipse(e) => Some(e.base().clone()),
                CurveKind::BSpline(s) => Some(s.clone()),
                _ => return Ok(Err(Error::Argument)),
            });
        }
        let top: Point3 = v3(apex);
        match path::point_off_plane_of(k, curves, top, 1e-9) {
            Ok(v) if v.is_yes() => {}
            _ => return Ok(Err(Error::Argument)),
        }
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        let region = b.infinite_region();
        let tol = 1e-6;
        let built = build_faces(&mut b, |b, fenv| -> Out<()> {
            // the base, on the section's own curves
            called(create_planar_face_with_3d_curves(
                k, b, region, curves, tol, fenv,
            ))?;
            for (i, (&p, wall)) in corners.iter().zip(&walls).enumerate() {
                let q = corners
                    .get(i + 1)
                    .or_else(|| corners.first())
                    .copied()
                    .unwrap_or(p);
                match wall {
                    // a line: the planar triangle to the apex
                    None => {
                        let mut edges = Vec::new();
                        for (a, z) in [(p, q), (q, top), (top, p)] {
                            edges.push(KCurve::from(called(Line::create_line_segment(
                                3, a, z, None,
                            ))?));
                        }
                        called(create_planar_face_with_3d_curves(
                            k, b, region, &edges, tol, fenv,
                        ))?;
                    }
                    // an arc or a spline: the ruled surface to a curve of no length at the
                    // apex; u = 0 and u = 1 are the rulings from the piece's ends, so the face
                    // is the surface's whole box
                    Some(base) => {
                        let at_apex = [top, top];
                        let data = CanonicalData {
                            dim: 3,
                            degree: 1,
                            control_points: &at_apex,
                            form: BSplineCurveForm::Unspecified,
                            knot_multiplicities: &[2, 2],
                            knots: &[0.0, 1.0],
                            knot_type: KnotType::Unspecified,
                            weights: None,
                            trim: None,
                        };
                        let tip = called(BSplineCurve::create_canonical(&data))?;
                        let ruled = called(BSplineSurface::create_ruled_surface(
                            base,
                            &tip,
                            solidcore::nurbs::b_spline_surface::p1::SurfParamType::Unknown,
                        ))?;
                        let surface = Surface::from(ruled);
                        let bx = called(surface.natural_uv_domain_with_nurb(k))?;
                        called(create_face_from_surface(k, b, Some(surface), &bx, fenv))?;
                    }
                }
            }
            Ok(())
        });
        if let Err(e) = built {
            return Ok(Err(e));
        }
        if let Err(e) = stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()) {
            return Ok(Err(status(e)));
        }
        b.refresh_cached_topology();
        finish_closed(k, b, Expect::SOLID)
    })
}

/// A loft from the planar `section` (one closed loop of curves, in order) to `apex` (off the
/// section's plane) that closes in a dome instead of a point: the base on the section's own
/// curves, and on each curve one wall, a rational surface of degree 2 from the curve to the apex
/// (to a curve of no length there, the wall's pole), its face the surface's whole box; stitched
/// and oriented.
///
/// With `n` the section's unit normal and `F` the apex's foot on the section's plane, the walls
/// are `S(u, t) = F + cos t (C(u) - F) + sin t (apex - F)` for `t` from 0 to a quarter turn: a
/// quarter ellipse from each point `C(u)` of the section to the apex, as the rational quadratic
/// through `C(u)`, `C(u) + (apex - F)` and the apex with weights 1, cos 45° and 1 (times the
/// curve's own). So the walls leave the section square to its plane, and reach the apex tangent
/// to the plane through it parallel to the section's: `dS/dt` there is `F - C(u)`, which has no
/// part along `n`. The section at height `z` of `h = |apex - F|` is the base scaled about the
/// apex's foot by `sqrt(1 - (z / h)^2)`, so the volume is 2/3 of the base's area times `h`,
/// wherever the foot lies; a circle to a point its radius above its centre is a hemisphere.
///
/// # Errors
/// [`Error::Argument`] for a section that is not one closed loop of lines, arcs and splines, or
/// an apex not proved off its plane; the kernel's status; [`Error::Empty`], [`Error::NotSolid`].
pub fn loft_to_point_tangent(section: &[Curve], apex: [f64; 3]) -> Result<Body> {
    if !coord_ok(&apex) {
        return Err(Error::Argument);
    }
    making("loft_to_point_tangent", |k| {
        let made = parsed!(parse(k, section));
        let curves = &made.curves;
        if curves.is_empty() || !path::closed_loop(k, curves, 1e-6)?.is_yes() {
            return Ok(Err(Error::Argument));
        }
        let top: Point3 = v3(apex);
        match path::point_off_plane_of(k, curves, top, 1e-9) {
            Ok(v) if v.is_yes() => {}
            _ => return Ok(Err(Error::Argument)),
        }
        let Some((_, normal)) = compute_crvs_normal(k, curves)?.length_and_unit() else {
            return Ok(Err(Error::Argument));
        };
        // Each curve's wall: its control points, the same lifted into the apex's plane, and the
        // apex, with the quarter ellipse's weights across.
        let mut walls = Vec::new();
        for c in curves {
            let Some(base) = bspline(c)? else {
                return Ok(Err(Error::Argument));
            };
            let base = base.canonical()?;
            let (points, weights) = dome_wall_net(&base.control_points, &base.weights, normal, top);
            walls.push((base, points, weights));
        }
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        let region = b.infinite_region();
        let tol = 1e-6;
        let built = build_faces(&mut b, |b, fenv| -> Out<()> {
            // the base, on the section's own curves
            called(create_planar_face_with_3d_curves(
                k, b, region, curves, tol, fenv,
            ))?;
            for (base, points, weights) in &walls {
                let wall = called(BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: base.degree,
                    v_degree: 2,
                    control_points: points,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &base.knot_multiplicities,
                    v_multiplicities: &[3, 3],
                    u_knots: &base.knots,
                    v_knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: Some(weights),
                    uv_domain: None,
                }))?;
                let surface = Surface::from(wall);
                let domain = called(surface.natural_uv_domain_with_nurb(k))?;
                called(create_face_from_surface(k, b, Some(surface), &domain, fenv))?;
            }
            Ok(())
        });
        if let Err(e) = built {
            return Ok(Err(e));
        }
        if let Err(e) = stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()) {
            return Ok(Err(status(e)));
        }
        b.refresh_cached_topology();
        finish_closed(k, b, Expect::SOLID)
    })
}

/// Where each row of a loft to a point lies along it (#15860), for [`loft_to_point_through`]'s
/// `params`: `sections` are the rows, each given by points on it (its pieces' starts), and
/// `apex` the point past the last. Each row is placed at its centre (the mean of its points), and
/// the rows and the apex are spaced by the straight distances between those centres, divided by
/// their sum: 0 at the first row, 1 at the apex. On a cone or pyramid through the apex, rows
/// spaced by distance keep each skinned wall on its straight generator, so sections on one cone
/// loft into that cone, not a bulged wall.
///
/// # Errors
/// [`Error::Argument`] for no row, a row with no point, more rows than [`MAX_STATIONS`],
/// coordinates out of range, or centres and apex not strictly apart in order (a zero or
/// non-finite length).
pub fn loft_row_params(sections: &[Vec<[f64; 3]>], apex: [f64; 3]) -> Result<Vec<f64>> {
    if !coord_ok(&apex)
        || sections.len() > MAX_STATIONS
        || sections
            .iter()
            .any(|row| row.len() > MAX_STATION_CURVES || !row.iter().all(|q| coord_ok(q)))
    {
        return Err(Error::Argument);
    }
    let point = |&[x, y, z]: &[f64; 3]| Vec3::new(x, y, z);
    let rows: Vec<Vec<Vec3>> = sections
        .iter()
        .map(|row| row.iter().map(point).collect())
        .collect();
    solidcore::sweep::loft_sections::loft_row_params(&rows, point(&apex)).ok_or(Error::Argument)
}

/// A loft from the planar first of `sections` (one closed loop of curves, in order) through the
/// rest, its stations (each as many curves as the first, need not be planar), to `apex` (off the
/// first's plane): the base on the first section's curves, and on each of its curves one wall
/// skinned (cubic across, or as high as the rows allow) through that curve, the stations' curves
/// in its column, and the curve shrunk onto the apex (the wall's pole), one face over the
/// surface's whole box; stitched and oriented. `params` places each row along the loft, the
/// sections' then the apex's (increasing, from 0 at the first section to 1 at the apex): every
/// wall is skinned at those parameters, so neighbouring walls, whose curves share their ends,
/// meet on the same boundary curves. They do as long as, at each corner, the weights of the two
/// curves that meet there keep one ratio through the rows, as rows moved from one profile (its
/// weights kept) do; walls that do not meet leave no solid, and the call is refused. A loft to a
/// point that follows guide rails gives the stations and where they lie.
///
/// # Errors
/// [`Error::Argument`] for fewer than two sections or more than [`MAX_STATIONS`], sections of
/// different counts, parameters that are not one a row increasing from 0 to 1, a curve list
/// refused, a first section that is not one closed loop, or an apex not proved off its plane;
/// the kernel's status; [`Error::Empty`], [`Error::NotSolid`].
pub fn loft_to_point_through(
    sections: &[Vec<Curve>],
    apex: [f64; 3],
    params: &[f64],
) -> Result<Body> {
    if !coord_ok(&apex) || !(2..=MAX_STATIONS).contains(&sections.len()) {
        return Err(Error::Argument);
    }
    if params.len() != sections.len() + 1
        || params.first() != Some(&0.0)
        || params.last() != Some(&1.0)
        || params.windows(2).any(|w| !matches!(w, [a, b] if a < b))
    {
        return Err(Error::Argument);
    }
    let n = sections.first().map_or(0, Vec::len);
    if n == 0
        || sections.iter().any(|s| s.len() != n)
        || sections.len().saturating_mul(n) > MAX_STATION_CURVES
    {
        return Err(Error::Argument);
    }
    making("loft_to_point_through", |k| {
        let mut rows = Vec::with_capacity(sections.len() + 1);
        for s in sections {
            let made = parsed!(parse(k, s));
            let mut row = Vec::with_capacity(n);
            for c in &made.curves {
                let Some(b) = bspline(c)? else {
                    return Ok(Err(Error::Argument));
                };
                row.push(b);
            }
            rows.push((made.curves, row));
        }
        let Some((base, base_splines)) = rows.first() else {
            return Ok(Err(Error::Argument));
        };
        if !path::closed_loop(k, base, 1e-6)?.is_yes() {
            return Ok(Err(Error::Argument));
        }
        let top: Point3 = v3(apex);
        match path::point_off_plane_of(k, base, top, 1e-9) {
            Ok(v) if v.is_yes() => {}
            _ => return Ok(Err(Error::Argument)),
        }
        // The apex row: each base curve with every control point on the apex (its own weights
        // and knots).
        let mut tip = Vec::with_capacity(n);
        for b in base_splines {
            let c = b.canonical()?;
            let at_apex = vec![top; c.control_points.len()];
            let data = CanonicalData {
                dim: 3,
                degree: c.degree,
                control_points: &at_apex,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &c.knot_multiplicities,
                knots: &c.knots,
                knot_type: KnotType::Unspecified,
                weights: (!c.weights.is_empty()).then_some(c.weights.as_slice()),
                trim: None,
            };
            tip.push(BSplineCurve::create_canonical(&data)?);
        }
        let mut columns: Vec<Vec<BSplineCurve>> = vec![Vec::with_capacity(rows.len() + 1); n];
        for (_, row) in &rows {
            for (column, b) in columns.iter_mut().zip(row) {
                column.push(b.clone());
            }
        }
        for (column, b) in columns.iter_mut().zip(tip) {
            column.push(b);
        }
        let degree = (params.len() - 1).min(3);
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        let region = b.infinite_region();
        let tol = 1e-6;
        let built = build_faces(&mut b, |b, fenv| -> Out<()> {
            called(create_planar_face_with_3d_curves(
                k, b, region, base, tol, fenv,
            ))?;
            for column in &columns {
                let wall = called(BSplineSurface::create_skinned_surface(
                    k,
                    column,
                    SkinnedSurfaceOptions {
                        deriv_surfs: Some([None, None]),
                        degree,
                        section_params: Some(params),
                        ..Default::default()
                    },
                ))?;
                let surface = Surface::from(wall);
                let domain = called(surface.natural_uv_domain_with_nurb(k))?;
                called(create_face_from_surface(k, b, Some(surface), &domain, fenv))?;
            }
            Ok(())
        });
        if let Err(e) = built {
            return Ok(Err(e));
        }
        if let Err(e) = stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()) {
            return Ok(Err(status(e)));
        }
        b.refresh_cached_topology();
        finish_closed(k, b, Expect::SOLID)
    })
}

/// Each station map finite, its translation within [`MAX_COORD`], its rows shorter than 1e6,
/// and proved regular to 1e-9 of its rows' lengths' product.
fn maps_ok(stations: &[Affine]) -> bool {
    stations.iter().all(|s| {
        let t = s.transform();
        coord_ok(&s.t) && t.row_lengths().iter().all(|&l| l < 1e6) && t.is_regular(1e-9).is_yes()
    })
}

/// The profile placed by each station (an affine map, carried exactly by its control points),
/// its sections skinned through (cubic across them or as high as their number allows), the
/// ends capped, or joined by `SmApiStitchIntoSolid`.
///
/// # Errors
/// [`Error::Argument`] for a station or curve list refused; the kernel's status;
/// [`Error::Empty`], [`Error::NotSolid`].
pub fn sweep_stations(profile: &[Curve], stations: &[Affine], end: Ends) -> Result<Body> {
    if !(2..=MAX_STATIONS).contains(&stations.len()) {
        return Err(Error::Argument);
    }
    making("sweep_stations", |k| {
        if !maps_ok(stations) {
            return Ok(Err(Error::Argument));
        }
        let made = parsed!(parse(k, profile));
        if made.curves.len().saturating_mul(stations.len()) > MAX_STATION_CURVES {
            return Ok(Err(Error::Argument));
        }
        let mut sections = Vec::new();
        let mut counts = Vec::new();
        for s in stations {
            let t = s.transform();
            for c in &made.curves {
                let Some(b) = bspline(c)? else {
                    return Ok(Err(Error::Argument));
                };
                match b.affine_image(&t) {
                    Ok((image, _)) => sections.push(KCurve::from(image)),
                    Err(e) => return Ok(Err(argument_or_status(e))),
                }
            }
            counts.push(made.curves.len());
        }
        let degree = (stations.len() - 1).min(3);
        let refs: Vec<Option<&KCurve>> = sections.iter().map(Some).collect();
        let mut r = match create_skin_primitive(k, &counts, &refs, degree, end == Ends::Capped) {
            Ok(r) => r.brep,
            Err(e) => return Ok(Err(status(e))),
        };
        if end == Ends::Joined {
            match api_stitch_into_solid(k, Some(&mut r)) {
                Ok(s) if s.produces_a_solid => {}
                Ok(_) => return Ok(Err(Error::NotSolid)),
                Err(e) => return Ok(Err(status(e))),
            }
        }
        finish_closed(
            k,
            r,
            if end == Ends::Open {
                Expect::FACES
            } else {
                Expect::SOLID
            },
        )
    })
}

/// The skin through `curves` (`counts[i]` curves a section, interpolated across the sections at
/// `degree`, the ends capped when `cap`: `SmApiCreateSkinPrimitive`), the sections the profile
/// placed by each of `stations`, each side wall swept from profile arcs that every station
/// carries onto one cylinder made that cylinder where it is proved to lie on it. `arcs` names,
/// per profile curve (a section's curves in order), the arc it is (`(centre, axis, radius)`),
/// `None` for any other curve; which arcs the stations carry onto a cylinder is the kernel's
/// test (`arc_round_wall`), and a wall that is not proved on its cylinder, or whose replacement
/// fails, stays the skin's B-spline (`solidcore::sweep::skin_round_walls`). With no such arc,
/// the plain skin.
///
/// # Errors
/// The skin's; a wall's rollback snapshot.
#[allow(clippy::too_many_arguments)] // the skin's arguments, the arcs and the stations
pub fn skin_with_round_walls(
    k: &mut Kernel,
    counts: &[usize],
    curves: &[Option<&KCurve>],
    degree: usize,
    cap: bool,
    arcs: &[Option<ProfileArc>],
    stations: &[StationMap],
) -> std::result::Result<Brep, SolidError> {
    let round: Vec<Option<RoundWall>> = arcs
        .iter()
        .map(|arc| arc.and_then(|(c, a, r)| arc_round_wall(c, a, r, stations)))
        .collect();
    if !round.iter().any(Option::is_some) {
        return create_skin_primitive(k, counts, curves, degree, cap).map(|r| r.brep);
    }
    let (skin, sources) = create_skin_primitive_with_sources(k, counts, curves, degree, cap)?;
    let mut brep = skin.brep;
    if let SkinSources::Traced(faces) = sources {
        let walls = round_walls(&faces, &round);
        if !walls.is_empty() {
            walls_as_cylinders(k, &mut brep, &walls)?;
        }
    }
    Ok(brep)
}

/// The side faces of a traced skin swept from curves of one cylinder only (`round`, per profile
/// curve; a face's curves are indices into every section's curves, `round.len()` a section), each
/// with that cylinder.
fn round_walls(
    faces: &[(FaceId, Vec<usize>)],
    round: &[Option<RoundWall>],
) -> Vec<(FaceId, RoundWall)> {
    let n = round.len();
    if n == 0 {
        return Vec::new();
    }
    faces
        .iter()
        .filter_map(|(f, curves)| {
            let wall = (*round.get(curves.first()? % n)?)?;
            curves
                .iter()
                .all(|&i| round.get(i % n).copied().flatten() == Some(wall))
                .then_some((*f, wall))
        })
        .collect()
}

/// The screw sweep of `profile` about the axis through `origin` along `axis`: `turns` turns
/// rising `pitch` each, the walls within `tolerance` of their screw surfaces, capped; with a
/// `law`, the section moved off the axis by the piecewise linear offset of its (turn, offset)
/// pairs as it turns (`sweep::screw`). Its walls are laid out a face per piece
/// ([`ScrewWalls::Pieces`]); [`screw_sweep_with`] chooses.
///
/// # Errors
/// [`Error::Argument`] for a number, law or curve list refused; [`Error::Refused`] for the
/// kernel's refusals, in its words (an axis without a usable length, a profile on the axis,
/// more turns than the spans hold at the tolerance); the kernel's status; [`Error::Empty`],
/// [`Error::NotSolid`].
pub fn screw_sweep(
    profile: &[Curve],
    origin: [f64; 3],
    axis: [f64; 3],
    pitch: f64,
    turns: f64,
    law: Option<&[(f64, f64)]>,
    tolerance: f64,
) -> Result<Body> {
    screw_sweep_with(
        profile,
        origin,
        axis,
        pitch,
        turns,
        &ScrewSweepOptions {
            law,
            tolerance,
            walls: ScrewWalls::Pieces,
        },
    )
}

/// How a screw sweep lays its B-spline walls out in faces (`sweep::screw::Walls`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScrewWalls {
    /// A face per piece: every wall breaks at a radial law's angles and, when a profile line
    /// along the axis sweeps a cylinder, every half turn.
    #[default]
    Pieces,
    /// A B-spline wall runs on as one face across the half turns only the cylinders need,
    /// breaking at a law's angles only: a thread's flanks as one continuous face each. The
    /// surface and its edges are the same curves as the pieces'; cylinder walls keep their
    /// half-turn faces.
    Joined,
}

/// The options of [`screw_sweep_with`].
#[derive(Debug, Clone, Copy)]
pub struct ScrewSweepOptions<'a> {
    /// The radial law as (turn, offset) pairs, turns ascending within `[0, turns]`; `None`
    /// for none.
    pub law: Option<&'a [(f64, f64)]>,
    /// How far a wall may stray from its screw surface, mm (`1e-6` up to `1e3`).
    pub tolerance: f64,
    /// The walls' faces.
    pub walls: ScrewWalls,
}

/// [`screw_sweep`] with its options: the law, the tolerance and the walls' layout.
///
/// ```
/// use solidcore_ops::sweep::{screw_sweep_with, Curve, ScrewSweepOptions, ScrewWalls};
/// // a square thread 1 x 1 from radius 5 to 6, two turns of pitch 2: its inner and outer
/// // walls are cylinders, which come in half turns
/// let corners = [[5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [6.0, 0.0, 1.0], [5.0, 0.0, 1.0]];
/// let profile: Vec<Curve> = (0..4)
///     .map(|i| Curve::Line { start: corners[i], end: corners[(i + 1) % 4] })
///     .collect();
/// let thread = |walls| {
///     let options = ScrewSweepOptions { law: None, tolerance: 1e-5, walls };
///     screw_sweep_with(&profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0, 2.0, &options)
/// };
/// // four half turns of four walls, and two caps
/// assert_eq!(thread(ScrewWalls::Pieces)?.counts()?[0], 18);
/// // the flanks run on as one face each; the cylinders keep their half turns
/// assert_eq!(thread(ScrewWalls::Joined)?.counts()?[0], 12);
/// # Ok::<(), solidcore_ops::Error>(())
/// ```
///
/// # Errors
/// Those of [`screw_sweep`].
pub fn screw_sweep_with(
    profile: &[Curve],
    origin: [f64; 3],
    axis: [f64; 3],
    pitch: f64,
    turns: f64,
    options: &ScrewSweepOptions<'_>,
) -> Result<Body> {
    // the walls' profile curves are not asked for: the body is not read back for them
    screw_swept(profile, origin, axis, pitch, turns, options).map(|(body, _)| body)
}

/// [`screw_sweep_with`] with the profile curve each face comes from: entry `i` is the index
/// into `profile` of the curve that face `i` of the body's record (the order its faces are
/// numbered in) is a wall of, and `None` for a cap. A trimmed wall keeps the index of the wall
/// it comes from.
///
/// # Errors
/// Those of [`screw_sweep_with`].
pub fn screw_sweep_faces_with(
    profile: &[Curve],
    origin: [f64; 3],
    axis: [f64; 3],
    pitch: f64,
    turns: f64,
    options: &ScrewSweepOptions<'_>,
) -> Result<(Body, Vec<Option<usize>>)> {
    let (body, walls) = screw_swept(profile, origin, axis, pitch, turns, options)?;
    // The faces in the order the record lists them, which is the order a body's record reads.
    let curves = body.with_record(screw_call(options), |_, _, order| {
        Ok(wall_curves(&order.faces, &walls))
    })??;
    Ok((body, curves))
}

/// The call's name: the radial sweep's with a law, the screw sweep's without.
fn screw_call(options: &ScrewSweepOptions<'_>) -> &'static str {
    if options.law.is_some() {
        "screw_sweep_radial"
    } else {
        "screw_sweep"
    }
}

/// [`screw_sweep_with`]'s body and its walls' faces, each with its profile curve's index.
fn screw_swept(
    profile: &[Curve],
    origin: [f64; 3],
    axis: [f64; 3],
    pitch: f64,
    turns: f64,
    options: &ScrewSweepOptions<'_>,
) -> Result<(Body, Vec<(FaceId, usize)>)> {
    let ScrewSweepOptions {
        law,
        tolerance,
        walls,
    } = *options;
    let ok = coord_ok(&origin)
        && pitch.is_finite()
        && pitch.abs() > 1e-6
        && pitch.abs() < MAX_COORD
        && turns.is_finite()
        && (1e-3..=SCREW_MAX_TURNS).contains(&turns)
        && tolerance.is_finite()
        && (1e-6..1e3).contains(&tolerance);
    if !ok {
        return Err(Error::Argument);
    }
    if let Some(law) = law {
        if law.is_empty()
            || law.len() > SCREW_MAX_LAW
            || !law.iter().all(|(t, o)| t.is_finite() && o.is_finite())
        {
            return Err(Error::Argument);
        }
        for (i, (t, o)) in law.iter().enumerate() {
            let ascending = i == 0 || law.get(i - 1).is_some_and(|(p, _)| t > p);
            if !(*t >= 0.0 && *t <= turns) || !ascending || !(o.abs() < MAX_COORD) {
                return Err(Error::Argument);
            }
        }
    }
    let call = screw_call(options);
    let walls = match walls {
        ScrewWalls::Pieces => screw::Walls::Pieces,
        ScrewWalls::Joined => screw::Walls::Joined,
    };
    let built = run(call, |k| {
        let made = parsed!(parse(k, profile));
        let built = screw::screw_sweep_with_walls(
            k,
            &made.curves,
            v3(origin),
            v3(axis),
            pitch,
            turns,
            law,
            tolerance,
            walls,
        );
        match built {
            Ok(swept) => Ok(finish_closed(k, swept.brep, Expect::SOLID)?.map(|b| (b, swept.walls))),
            Err(e) => Ok(Err(status(e))),
        }
    })?;
    let (brep, walls) = built?;
    Ok((Body::new(brep), walls))
}

/// Whether the section's curves lie in one half-plane through the axis (through `origin` along
/// `axis`): the screw sweep's own test, so a caller's check and the sweep judge a plane alike.
///
/// # Errors
/// [`Error::Argument`] for a non-finite origin, or an axis without a usable length; [`Error::Refused`]
/// for a profile the sweep refuses (on the axis, or a curve it cannot read); [`Error::Empty`] for an
/// empty profile.
pub fn screw_section_holds_axis(
    profile: &[Curve],
    origin: [f64; 3],
    axis: [f64; 3],
) -> Result<bool> {
    if !coord_ok(&origin) {
        return Err(Error::Argument);
    }
    run("screw_section_holds_axis", |k| {
        let made = parsed!(parse(k, profile));
        match screw::holds_axis(&made.curves, v3(origin), v3(axis)) {
            Ok(holds) => Ok(Ok(holds)),
            Err(e) => Ok(Err(status(e))),
        }
    })?
}

/// Each of `faces` (the record's face order): the profile curve index of `walls`' entry for it,
/// or `None` for a face that is no wall (a cap).
///
/// # Errors
/// [`Error::Internal`] if a listed wall is not one of `faces`.
fn wall_curves(faces: &[FaceId], walls: &[(FaceId, usize)]) -> Out<Vec<Option<usize>>> {
    let curves: Vec<Option<usize>> = faces
        .iter()
        .map(|f| walls.iter().find(|(w, _)| w == f).map(|(_, curve)| *curve))
        .collect();
    if curves.iter().flatten().count() != walls.len() {
        return Err(Error::Internal(
            "screw sweep: a wall is not a face of the body".into(),
        ));
    }
    Ok(curves)
}

/// `c` as the NURBS it is, with its interval; [`Error::Unsupported`] for a curve that is no
/// B-spline or whose knots are not clamped.
fn put_curve(c: &KCurve) -> solidcore::Result<Out<(Curve, [f64; 2])>> {
    let Some(b) = bspline(c)? else {
        return Ok(Err(Error::Unsupported("a curve that is no B-spline")));
    };
    let can = b.canonical()?;
    let degree = can.degree;
    let count = can.control_points.len();
    let mut knots = Vec::new();
    for (&u, &m) in can.knots.iter().zip(&can.knot_multiplicities) {
        knots.extend(std::iter::repeat_n(u, m));
    }
    let clamped = can.knot_multiplicities.first().is_some_and(|&m| m > degree)
        && can.knot_multiplicities.last().is_some_and(|&m| m > degree);
    if !(1..=CURVE_MAX_DEGREE).contains(&degree)
        || count < degree + 1
        || count > CURVE_MAX_POINTS
        || knots.len() != count + degree + 1
        || !clamped
    {
        return Ok(Err(Error::Unsupported(
            "a curve whose degree, points or knots are out of range or not clamped",
        )));
    }
    let points = can
        .control_points
        .iter()
        .enumerate()
        .map(|(i, p)| [p.x, p.y, p.z, can.weights.get(i).copied().unwrap_or(1.0)])
        .collect();
    let ivl = c.natural_interval();
    Ok(Ok((
        Curve::Nurbs {
            degree,
            points,
            knots,
        },
        [ivl.min(), ivl.max()],
    )))
}

/// The kernel face of `b` that record index `i` names through `order` (the [`Order`] of `b`'s
/// record): an index past the record's faces, or one naming a face `b` does not have (an
/// order taken before an edit removed it), is [`Error::Argument`].
fn face_of(b: &Brep, order: &Order, i: usize) -> Result<FaceId> {
    let f = order::face(order, i)?;
    if b.face_list().contains(&f) {
        Ok(f)
    } else {
        Err(Error::Argument)
    }
}

/// The curve tolerance of [`project_curves`] and [`face_section`], and of the curves a face is
/// trimmed along (`crate::trim`).
pub(crate) fn tolerance_ok(tolerance: f64) -> bool {
    tolerance.is_finite() && (1e-9..1e3).contains(&tolerance)
}

/// `curves` projected along `direction` (any length; from them toward the face) onto record
/// face `face` of `body` (through `order`, its record's [`Order`]:
/// `SmBrep::CreateParallelProjectionCurves` on that face), each within `tolerance` of the true
/// projection, as NURBS with their intervals.
///
/// # Errors
/// [`Error::Argument`] for a number or curve list refused, or an index past the record's faces
/// or naming a face the body does not have; the kernel's status;
/// [`Error::Empty`] when nothing projects.
pub fn project_curves(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(Curve, [f64; 2])>> {
    if !direction.iter().all(|x| x.is_finite()) || !tolerance_ok(tolerance) {
        return Err(Error::Argument);
    }
    let made = projected_with(body, order, face, curves, direction, tolerance, false)?;
    Ok(made
        .into_iter()
        .map(|(c, interval, _)| (c, interval))
        .collect())
}

/// A projected curve, its interval, and its turns: the parameters inside it, in order, where it
/// turns back at the outline of the face's surface seen along the projection.
pub type Turning = (Curve, [f64; 2], Vec<f64>);

/// [`project_curves`], each curve with its turns ([`past_face::turns`]): between two of them it
/// lies on the side of the face the projection meets first, or on the side behind. A curve whose
/// turns cannot be found has none.
///
/// # Errors
/// As [`project_curves`].
pub fn project_curves_with_turns(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<Vec<Turning>> {
    if !direction.iter().all(|x| x.is_finite()) || !tolerance_ok(tolerance) {
        return Err(Error::Argument);
    }
    projected_with(body, order, face, curves, direction, tolerance, true)
}

/// [`project_curves`] and [`project_curves_with_turns`] (`turns`), their numbers checked.
fn projected_with(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    direction: [f64; 3],
    tolerance: f64,
    turns: bool,
) -> Result<Vec<Turning>> {
    with_body("project_curves", body, |k, b| {
        let given = parsed!(parse(k, curves));
        let face = parsed!(face_of(b, order, face));
        let faces = [face];
        let opts = ParallelProjectionOptions {
            approx_tol_3d: Some(tolerance),
            subset_faces: Some(&faces),
            want_3d: true,
            ..ParallelProjectionOptions::default()
        };
        let mut out = Vec::new();
        for c in &given.curves {
            // a line, an arc and a B-spline are their own root curve, and go in as themselves
            if !matches!(
                c.kind(),
                CurveKind::BSpline(_) | CurveKind::Line(_) | CurveKind::Ellipse(_)
            ) {
                return Ok(Err(Error::Argument));
            }
            let projected = match directed::project_along(k, b, c, v3(direction), &opts) {
                Ok(m) => m.curves_3d.unwrap_or_default(),
                Err(e) => return Ok(Err(directed_or_status(e))),
            };
            for m in &projected {
                let turned = if turns {
                    match past_face::turns(k, c, m, v3(direction), tolerance) {
                        Ok(t) => t,
                        Err(e) if e.is_cancelled() => return Err(e),
                        Err(_) => Vec::new(),
                    }
                } else {
                    Vec::new()
                };
                match put_curve(m)? {
                    Ok((c, interval)) => out.push((c, interval, turned)),
                    Err(e) => return Ok(Err(e)),
                }
            }
        }
        Ok(if out.is_empty() {
            Err(Error::Empty)
        } else {
            Ok(out)
        })
    })?
}

/// One piece of [`project_curves_past_face`]: the projection onto the face and its continuation
/// past the face's edges.
#[derive(Debug, Clone, PartialEq)]
pub struct PastFace {
    /// The projection onto the face, cut at its edges (one or more pieces, as
    /// [`project_curves`] gives them).
    pub on_face: Vec<(Curve, [f64; 2])>,
    /// The same projection continued past the face's edges on the face's surface extended,
    /// holding every piece of [`PastFace::on_face`]; `None` where it could not be continued.
    pub whole: Option<(Curve, [f64; 2])>,
    /// It stops short of the source's end at a limit of the surface's extension (not at a
    /// fold, where the surface turns away seen along the projection).
    pub cut: bool,
}

/// [`project_curves`] with each piece on the face continued past the face's edges on the face's
/// surface extended, untrimmed, until the curve ends or the projection reaches a fold
/// (`solidcore::sweep::past_face`). A piece that cannot be continued is given as the face cuts
/// it, never refused.
///
/// Where curves that run on into each other (the spans of one spline) meet past the face's edge, one
/// may go on past the face in the other: a curve that misses the face altogether, or one whose own
/// pieces do not come back to where they meet. They are projected as one curve
/// ([`runs_past_face`]).
///
/// # Errors
/// As [`project_curves`].
pub fn project_curves_past_face(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<Vec<PastFace>> {
    if !direction.iter().all(|x| x.is_finite()) || !tolerance_ok(tolerance) {
        return Err(Error::Argument);
    }
    with_body("project_curves_past_face", body, |k, b| {
        let given = parsed!(parse(k, curves));
        let face = parsed!(face_of(b, order, face));
        let mut made = Vec::with_capacity(given.curves.len());
        for c in &given.curves {
            if !matches!(
                c.kind(),
                CurveKind::BSpline(_) | CurveKind::Line(_) | CurveKind::Ellipse(_)
            ) {
                return Ok(Err(Error::Argument));
            }
            made.push(parsed!(past_face_pieces(
                k, b, face, c, direction, tolerance
            )?));
        }
        let mut out = Vec::new();
        for run in runs_past_face(k, curves, &given.curves, &made, tolerance)? {
            let mut alone = Vec::new();
            for &i in &run {
                if let Some(m) = made.get_mut(i) {
                    alone.append(&mut m.pieces);
                }
            }
            if run.len() == 1 || alone.is_empty() {
                out.append(&mut alone);
                continue;
            }
            let one = joined_spans(curves, &run)
                .and_then(|c| parse(k, &[c]).ok())
                .and_then(|one| one.curves.into_iter().next());
            let together = match one {
                Some(c) => past_face_pieces(k, b, face, &c, direction, tolerance)?
                    .map_or_else(|_| Vec::new(), |m| m.pieces),
                None => Vec::new(),
            };
            if together.iter().any(|p| p.whole.is_some()) {
                out.extend(together);
            } else {
                // the curves on the face stand, short of where the run goes
                out.extend(alone.into_iter().map(|p| PastFace { cut: true, ..p }));
            }
        }
        Ok(if out.is_empty() {
            Err(Error::Empty)
        } else {
            Ok(out)
        })
    })?
}

/// What one curve projects to ([`past_face_pieces`]).
struct SpanMade {
    /// The pieces on the face and what they go on as past it; none where the curve misses it.
    pieces: Vec<PastFace>,
    /// Whether the pieces, continued, reach the point where the curve starts, and where it ends.
    reached: [bool; 2],
}

/// The pieces of `c` on `face` and what they go on as past it, in the record's terms.
fn past_face_pieces(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    c: &KCurve,
    direction: [f64; 3],
    tolerance: f64,
) -> solidcore::Result<Out<SpanMade>> {
    let pieces = match past_face::project_past_face(k, b, face, c, v3(direction), tolerance) {
        Ok(p) => p,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(SolidError::InvalidInput { operation, .. }) if operation == past_face::OP => {
            return Ok(Err(Error::Argument))
        }
        Err(e) => return Ok(Err(status(e))),
    };
    let reached = past_face::reached_ends(k, &pieces, c, v3(direction), tolerance)?;
    let mut out = Vec::with_capacity(pieces.len());
    for p in pieces {
        let mut on_face = Vec::with_capacity(p.on_face.len());
        for m in &p.on_face {
            on_face.push(parsed!(put_curve(m)?));
        }
        // a continuation the record cannot hold leaves the face's pieces
        let whole = match p.whole.as_ref().map(put_curve).transpose()? {
            Some(Ok(x)) => Some(x),
            Some(Err(_)) | None => None,
        };
        out.push(PastFace {
            on_face,
            whole,
            cut: p.cut,
        });
    }
    Ok(Ok(SpanMade {
        pieces: out,
        reached,
    }))
}

/// The indices of `curves` (`given` the kernel's, `made` what each projects to alone) in runs, each
/// to be projected as one curve: two spans that meet end to end within `tolerance` are one run
/// where one of them misses the face, or only one of the two reaches the point where they meet (the
/// other turns away behind the surface first, seen along the projection). The list may close on
/// itself. An arc is a curve of its own, in no run.
fn runs_past_face(
    k: &Kernel,
    curves: &[Curve],
    given: &[KCurve],
    made: &[SpanMade],
    tolerance: f64,
) -> solidcore::Result<Vec<Vec<usize>>> {
    let n = curves.len();
    let after = |i: usize| (i + 1) % n;
    let parts = |i: usize, j: usize| match (made.get(i), made.get(j)) {
        (Some(a), Some(b)) => {
            a.pieces.is_empty() || b.pieces.is_empty() || a.reached[1] != b.reached[0]
        }
        _ => false,
    };
    let span = |i: usize| !matches!(curves.get(i), None | Some(Curve::Arc { .. }));
    // whether each curve and the one after it are one run
    let mut joins = Vec::with_capacity(n);
    for i in 0..n {
        let j = after(i);
        joins.push(match (given.get(i), given.get(j)) {
            (Some(a), Some(b)) if n > 1 && parts(i, j) && span(i) && span(j) => {
                arc::curves_meet(k, a, b, tolerance)?.is_yes()
            }
            _ => false,
        });
    }
    // from just past a break, or from the first where the whole list is one closed run
    let first = joins.iter().position(|j| !j).map_or(0, after);
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut on = false;
    for step in 0..n {
        let i = (first + step) % n;
        match runs.last_mut() {
            Some(run) if on => run.push(i),
            _ => runs.push(vec![i]),
        }
        on = joins.get(i).copied().unwrap_or(false);
    }
    Ok(runs)
}

/// The spans `run` of `curves` as one curve ([`join_profile_pieces`]); `None` where they are not
/// Béziers of one degree.
fn joined_spans(curves: &[Curve], run: &[usize]) -> Option<Curve> {
    let spans = run
        .iter()
        .map(|&i| {
            Some(match curves.get(i)? {
                Curve::Line { start, end } => Curve::Nurbs {
                    degree: 1,
                    points: [start, end].map(|p| [p[0], p[1], p[2], 1.0]).to_vec(),
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                },
                c => c.clone(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    join_profile_pieces(&spans).ok()
}

/// The section of record face `face` of `body` (through `order`, its record's [`Order`]) by the
/// plane through `plane_point` square to `plane_normal` (any length), as NURBS with their
/// intervals.
///
/// # Errors
/// [`Error::Argument`] for a number refused, or an index past the record's faces or naming a
/// face the body does not have; the kernel's status;
/// [`Error::Unsupported`] when the kernel does not say which face each curve lies on;
/// [`Error::Empty`] when the plane misses the face.
pub fn face_section(
    body: &Body,
    order: &Order,
    face: usize,
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(Curve, [f64; 2])>> {
    // Validate the selected face even when the plane misses the whole body.
    order::face(order, face)?;
    let out: Vec<_> =
        selected_sections(body, order, &[face], plane_point, plane_normal, tolerance)?
            .into_iter()
            .filter(|(index, _, _)| *index == face)
            .map(|(_, curve, interval)| (curve, interval))
            .collect();
    if out.is_empty() {
        Err(Error::Empty)
    } else {
        Ok(out)
    }
}

/// Exact plane sections grouped by record face index. Shared boundary curves occur for
/// each incident face, so selecting either face retains its boundary.
///
/// # Errors
/// The same argument, conversion and section errors as [`face_section`].
pub fn body_sections(
    body: &Body,
    order: &Order,
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(usize, Curve, [f64; 2])>> {
    sections(body, order, None, plane_point, plane_normal, tolerance)
}

/// Exact sections of only the selected record faces. Other faces are never intersected
/// or converted; shared boundaries remain present for each selected incident face.
///
/// # Errors
/// The same errors as [`body_sections`], including invalid selected face indices.
pub fn selected_sections(
    body: &Body,
    order: &Order,
    faces: &[usize],
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(usize, Curve, [f64; 2])>> {
    sections(
        body,
        order,
        Some(faces),
        plane_point,
        plane_normal,
        tolerance,
    )
}

fn sections(
    body: &Body,
    order: &Order,
    selected: Option<&[usize]>,
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(usize, Curve, [f64; 2])>> {
    if !plane_point
        .iter()
        .chain(&plane_normal)
        .all(|x| x.is_finite())
        || !tolerance_ok(tolerance)
    {
        return Err(Error::Argument);
    }
    with_body("body_sections", body, |k, b| {
        for index in 0..order.faces.len() {
            parsed!(face_of(b, order, index));
        }
        let subset_faces = match selected {
            Some(indices) => {
                let mut faces = Vec::new();
                for &index in indices {
                    faces.push(parsed!(face_of(b, order, index)));
                }
                Some(faces)
            }
            None => None,
        };
        // UV curves are asked for, so the classify is forced: an analytic face's intersector
        // makes none, and without it the trim drops the whole section (solidcore#1769).
        let opts = PlanarSectionOptions {
            subset_faces,
            approx_tol_3d: Some(tolerance),
            outputs: SectionOutputs {
                curves_3d: true,
                uv_curves: true,
                faces: true,
            },
            shared_for_each_face: true,
            force_uv_classify: true,
            ..PlanarSectionOptions::default()
        };
        let made = match directed::section_square_to(k, b, v3(plane_point), v3(plane_normal), &opts)
        {
            Ok(m) => m,
            Err(e) => return Ok(Err(directed_or_status(e))),
        };
        let curves = made.curves_3d.unwrap_or_default();
        let faces = made.faces.unwrap_or_default();
        if faces.len() != curves.len() {
            return Ok(Err(Error::Unsupported(
                "the kernel does not say which face each section curve lies on",
            )));
        }
        let mut out = Vec::new();
        for (c, &f) in curves.iter().zip(&faces) {
            if let Some(index) = order.faces.iter().position(|id| *id == f) {
                match put_curve(c)? {
                    Ok((curve, interval)) => out.push((index, curve, interval)),
                    Err(e) => return Ok(Err(e)),
                }
            }
        }
        Ok(if out.is_empty() {
            Err(Error::Empty)
        } else {
            Ok(out)
        })
    })?
}

/// `curves` dropped onto record face `face` of `body` (through `order`, its record's [`Order`])
/// square to its surface: the kernel's surface drop of a curve (`DropAndTrimCurve` over the
/// face's parameter box, every piece kept, on a standalone copy of the face's surface: the face's
/// trims do not cut it) lifted back to 3D (`LiftCurve`), each within
/// `tolerance`, as NURBS with their intervals. A curve over the face lands on the foot of each of
/// its points.
///
/// # Errors
/// [`Error::Argument`] for a number or curve list refused, or an index past the record's faces
/// or naming a face the body does not have; the kernel's status; [`Error::Empty`] when no curve
/// lands on the face.
pub fn drop_curves(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    tolerance: f64,
) -> Result<Vec<(Curve, [f64; 2])>> {
    if !tolerance_ok(tolerance) {
        return Err(Error::Argument);
    }
    read_body("drop_curves", body, |k, b| {
        let given = parsed!(parse(k, curves));
        let face = parsed!(face_of(b, order, face));
        let dropped = parsed!(dropped_on(k, b, face, &given.curves, tolerance)?);
        let mut out = Vec::new();
        for c in dropped.iter().flatten() {
            match put_curve(c)? {
                Ok(x) => out.push(x),
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(if out.is_empty() {
            Err(Error::Empty)
        } else {
            Ok(out)
        })
    })?
}

/// What [`drop_path`] makes of a path.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DroppedPath {
    /// The path's feet, as the curves the kernel made of them with their intervals. They run over
    /// the face's parameter box: a trim of the face can still cut them.
    Whole(Vec<(Curve, [f64; 2])>),
    /// Some of the path's feet lie on the face and others do not.
    RunsOff,
    /// The feet lie on the face, but the drop gives no curve through some of them.
    Incomplete,
}

/// `curves`, the spans of a path, dropped onto record face `face` of `body` (through `order`, its
/// record's [`Order`]) square to its surface, as [`drop_curves`] drops them, and checked by the
/// kernel against the feet of points along each of them ([`path_drop::drop_path`]): a path
/// partly beside the face, or one whose drop lost a stretch, is told from one dropped whole.
///
/// # Errors
/// As [`drop_curves`]: [`Error::Empty`] when no point looked at has its foot on the face and the
/// drop gives no curve either.
pub fn drop_path(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    tolerance: f64,
) -> Result<DroppedPath> {
    if !tolerance_ok(tolerance) {
        return Err(Error::Argument);
    }
    with_body("drop_path", body, |k, b| {
        let given = parsed!(parse(k, curves));
        let face = parsed!(face_of(b, order, face));
        let made = match path_drop::drop_path(k, b, face, &given.curves, tolerance)? {
            path_drop::DroppedPath::Whole(made) => made,
            path_drop::DroppedPath::RunsOff => return Ok(Ok(DroppedPath::RunsOff)),
            path_drop::DroppedPath::Incomplete => return Ok(Ok(DroppedPath::Incomplete)),
        };
        let mut out = Vec::new();
        for c in &made {
            out.push(parsed!(put_curve(c)?));
        }
        Ok(if out.is_empty() {
            Err(Error::Empty)
        } else {
            Ok(DroppedPath::Whole(out))
        })
    })?
}

/// The kernel's curves of [`drop_curves`]: for each curve of `given`, in order, its pieces
/// dropped square onto the surface of `face` of `b` over the face's parameter box and lifted
/// back to 3D, each within `tolerance`; none for a curve that does not land on the box. For
/// the families outside this module that cut a face along them (`crate::trim`).
pub(crate) fn dropped_on(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    given: &[KCurve],
    tolerance: f64,
) -> solidcore::Result<Out<Vec<Vec<KCurve>>>> {
    let domain = b.face(face)?.uv_domain;
    let Some(owned) = b.face(face)?.surface.as_ref() else {
        return Ok(Err(Error::Argument));
    };
    // A standalone copy (its owner not copied): the drop and lift work over the face's
    // parameter box, and a face-owned surface's solves would ask for the face's trimmed
    // cache, which they are not given here.
    let surface = owned.copy(k)?;
    let mut out = Vec::new();
    for c in given {
        let dropped = match surface.drop_and_trim_curve::<NoObject>(
            k,
            &domain,
            c,
            &c.natural_interval(),
            tolerance,
            true,
            false,
            None,
        ) {
            Ok(d) => d,
            Err(e) => return Ok(Err(status(e))),
        };
        let mut pieces = Vec::new();
        for uv in &dropped.uv_curves {
            match surface.lift_curve(k, &domain, uv, &uv.natural_interval(), tolerance, false) {
                Ok(l) => pieces.push(l.curve),
                Err(e) => return Ok(Err(status(e))),
            }
        }
        out.push(pieces);
    }
    Ok(Ok(out))
}

/// A curve's record form ([`Curve::to_record`]): what it is, the NURBS form a circle's
/// parameter is on, and its interval in the record's parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedCurve {
    /// A line or circle label, or the spline (rational or not) itself.
    pub curve: solidcore_record::brep::Curve,
    /// The NURBS form of a circle, which `interval` is on.
    pub nurbs: Option<solidcore_record::brep::Curve>,
    /// The curve's interval in the record's parameter.
    pub interval: [f64; 2],
}

impl Curve {
    /// The record form of this curve over its natural range: the kernel's record of the curve it
    /// makes ([`solidcore::curve::from_parameters::record_of`]: a line as itself, an arc as its
    /// circle with that circle's NURBS form and the arc's interval, a NURBS as a spline, or as a
    /// rational spline of homogeneous points when weighted), converted as the record holds it.
    ///
    /// # Errors
    /// [`Error::Argument`] for a curve refused (as the sweeps refuse it); [`Error::Record`] for a
    /// curve the record cannot hold; the kernel's status.
    pub fn to_record(&self) -> Result<RecordedCurve> {
        let made = run("sweep::Curve::to_record", |k| {
            let given = parsed!(parse(k, std::slice::from_ref(self)));
            let Some(c) = given.curves.first() else {
                return Ok(Err(Error::Argument));
            };
            Ok(match record_of(k, c, &c.natural_interval()) {
                Ok(r) => Ok(r),
                Err(e) => Err(status(e)),
            })
        })??;
        let back = |c| convert::record_curve(c).map_err(|why| Error::Record(why.0.to_owned()));
        Ok(RecordedCurve {
            curve: back(made.curve)?,
            nurbs: made.nurbs.map(back).transpose()?,
            interval: made.interval,
        })
    }
}

#[cfg(test)]
mod tests {
    //! Tests for profile-segment placement and the loft it feeds.

    use super::*;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::tol::ANG_TOL_DEG;
    use solidcore::surface::surface::Surface as KSurface;
    use solidcore::sweep::api_surfaces::create_skin_primitive_with_ends;
    use solidcore_record::profile::Seg2;

    #[test]
    fn a_spline_path_is_not_certified_in_the_controlled_sweep() {
        let path = [controlled::Piece::Spline {
            degree: 2,
            points: vec![
                [0.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
                [2.0, 0.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        }];
        let result = controlled::sweep_controlled(
            &[],
            [0.0, 0.0, 1.0],
            &path,
            &controlled::ControlledSweep::default(),
        );
        assert!(matches!(result, Err(Error::Unsupported(why))
            if why == "a spline path: not certified in the controlled sweep"));
    }

    #[test]
    fn a_polynomial_centerline_keeps_its_polynomial_derivative() {
        use solidcore::sweep::stations::Piece as KernelPiece;

        let piece = controlled::Piece::Spline {
            degree: 3,
            points: vec![
                [0.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
                [2.0, 1.0, 0.0, 1.0],
                [3.0, 0.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let KernelPiece::Spline(curve) = controlled::kernel_piece(&piece).unwrap() else {
            panic!("a spline must remain a spline");
        };
        assert!(!curve.is_rational());
        let derivative = curve.rat_first_deriv().unwrap();
        // Differentiating a polynomial cubic gives a polynomial quadratic.
        assert!(!derivative.is_rational());
        assert_eq!(derivative.degree(), 2);
    }

    /// The end clearance test refuses only a crossing it finds. A disc of radius 1 leaning 60
    /// degrees, swept open along a path that comes back past its start 1.1 below it (up 10, a
    /// half turn of radius 5, down 6.1, a quarter turn of radius 5, back 15): its start rim
    /// passes through the returning tube, which the test finds with fuel enough. With too little
    /// fuel the test gives up, and that decides nothing: the sweep is kept, never refused for it
    /// (a sweep main builds must not fail because its clearance test ran out). Every fuel gives
    /// one or the other.
    #[test]
    fn an_end_clearance_test_that_runs_out_of_fuel_keeps_the_sweep() {
        use crate::fuel::{self, Fuel};
        let arc = |center: [f64; 3], reference: [f64; 3], end: f64| Curve::Arc {
            center,
            axis: [0.0, 0.0, -1.0],
            reference,
            radius: 5.0,
            start: 0.0,
            end,
        };
        let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
        let path = vec![
            line([0.0; 3], [0.0, 10.0, 0.0]),
            arc([5.0, 10.0, 0.0], [-1.0, 0.0, 0.0], PI),
            line([10.0, 10.0, 0.0], [10.0, 3.9, 0.0]),
            arc(
                [5.0, 3.9, 0.0],
                [1.0, 0.0, 0.0],
                std::f64::consts::FRAC_PI_2,
            ),
            line([5.0, -1.1, 0.0], [-10.0, -1.1, 0.0]),
        ];
        let (s, c) = (0.866_025_403_784_438_6, 0.5);
        let leaning = vec![Curve::Arc {
            center: [0.0; 3],
            axis: [s, c, 0.0],
            reference: [0.0, 0.0, 1.0],
            radius: 1.0,
            start: 0.0,
            end: std::f64::consts::TAU,
        }];
        let (open, placed) =
            curve_sweep(&leaning, &path, SweepFrame::Follow, false, Contract::Closed).unwrap();
        let found = ends_clear(&open, &leaning, &path, &placed);
        assert!(
            matches!(&found, Err(Error::Refused { reason, .. }) if *reason == RUNS_INTO_ITSELF),
            "with fuel enough the crossing is found: {found:?}"
        );
        let mut kept = 0;
        for limit in [
            0, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10_000,
        ] {
            let got = fuel::within(Fuel::Limit(limit), || {
                ends_clear(&open, &leaning, &path, &placed)
            });
            match got {
                Ok(()) => kept += 1,
                Err(Error::Refused { reason, .. }) if reason == RUNS_INTO_ITSELF => {}
                other => {
                    panic!("fuel {limit}: a test that gives up decides nothing, got {other:?}")
                }
            }
        }
        assert!(kept > 0, "some fuel runs the test out: it keeps the sweep");
        assert_eq!(
            fuel::within(Fuel::Limit(0), || ends_clear(
                &open, &leaning, &path, &placed
            )),
            Ok(())
        );
    }

    /// A 60 x 40 rounded rectangle (corner radius 8), closed, from the middle of its bottom
    /// line: Pappus' length 2 (44 + 24) + 4 (pi/2) 8.
    fn rounded_rectangle() -> (Vec<Curve>, f64) {
        let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
        let arc = |c: [f64; 3], r: [f64; 3]| Curve::Arc {
            center: c,
            axis: [0.0, 0.0, 1.0],
            reference: r,
            radius: 8.0,
            start: 0.0,
            end: std::f64::consts::FRAC_PI_2,
        };
        let path = vec![
            line([0.0, -20.0, 0.0], [22.0, -20.0, 0.0]),
            arc([22.0, -12.0, 0.0], [0.0, -1.0, 0.0]),
            line([30.0, -12.0, 0.0], [30.0, 12.0, 0.0]),
            arc([22.0, 12.0, 0.0], [1.0, 0.0, 0.0]),
            line([22.0, 20.0, 0.0], [-22.0, 20.0, 0.0]),
            arc([-22.0, 12.0, 0.0], [0.0, 1.0, 0.0]),
            line([-30.0, 12.0, 0.0], [-30.0, -12.0, 0.0]),
            arc([-22.0, -12.0, 0.0], [-1.0, 0.0, 0.0]),
            line([-22.0, -20.0, 0.0], [0.0, -20.0, 0.0]),
        ];
        (path, 2.0 * (44.0 + 24.0) + 16.0 * PI)
    }

    /// A `w` x `h` rectangle round the path's start (0, -20, 0), square to it, either way round.
    fn rectangle(w: f64, h: f64, backwards: bool) -> Vec<Curve> {
        let (y, z) = (w / 2.0, h / 2.0);
        let mut p = [
            [0.0, -20.0 - y, -z],
            [0.0, -20.0 + y, -z],
            [0.0, -20.0 + y, z],
            [0.0, -20.0 - y, z],
        ];
        if backwards {
            p.reverse();
        }
        (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect()
    }

    /// A 4 x 3 rectangle with a 2 x 1 hole swept round a closed path of lines and arcs, which
    /// takes the exact sweep piece by piece: each loop is swept on its own and the hole's tube
    /// taken from the outer one's, so the solid is the area between them times the path's length
    /// (Pappus: both loops are centred on the path). Until each loop was swept on its own, every
    /// loop's tube bounded a solid of its own and the hole's added its volume; `curve_sweep`
    /// takes the holes the same way.
    #[test]
    fn a_profile_s_holes_are_taken_away_round_a_closed_path() {
        let (path, length) = rounded_rectangle();
        let expected = (12.0 - 2.0) * length;
        for backwards in [false, true] {
            let profile = [rectangle(4.0, 3.0, false), rectangle(2.0, 1.0, backwards)].concat();
            let (body, _, route) = sweep_placed(&profile, &path, SweepFrame::Follow, true).unwrap();
            assert_eq!(route, SweepRoute::Segments);
            let v = body.volume(1e-8).unwrap();
            assert!(
                (v - expected).abs() < 1e-4 * expected,
                "sweep_placed: {v}, not {expected}"
            );
            let (body, _) =
                curve_sweep(&profile, &path, SweepFrame::Follow, true, Contract::Closed).unwrap();
            let v = body.volume(1e-8).unwrap();
            assert!(
                (v - expected).abs() < 1e-4 * expected,
                "curve_sweep: {v}, not {expected}"
            );
        }
        // one loop is swept as before, whole
        let (body, ..) =
            sweep_placed(&rectangle(4.0, 3.0, false), &path, SweepFrame::Follow, true).unwrap();
        let v = body.volume(1e-8).unwrap();
        assert!((v - 12.0 * length).abs() < 1e-4 * 12.0 * length, "{v}");
    }

    /// A swept solid keeps the proof its result test made: `sweep_placed`'s, and `curve_sweep`'s
    /// under [`Contract::Proved`], so the next proved operation does not prove it again. Under
    /// [`Contract::Closed`] no proof is made, so none is held.
    #[test]
    fn a_proved_sweep_keeps_its_proof() {
        let (path, _) = rounded_rectangle();
        let profile = rectangle(4.0, 3.0, false);
        let (body, ..) = sweep_placed(&profile, &path, SweepFrame::Follow, true).unwrap();
        assert!(body.holds_proof(), "sweep_placed");
        // and with a hole, whose tube is taken from the outer loop's (the #30761 review)
        let holed = [rectangle(4.0, 3.0, false), rectangle(2.0, 1.0, false)].concat();
        let (body, _, route) = sweep_placed(&holed, &path, SweepFrame::Follow, true).unwrap();
        assert_eq!(route, SweepRoute::Segments);
        assert!(body.holds_proof(), "sweep_placed, holed");
        let (body, _) =
            curve_sweep(&profile, &path, SweepFrame::Follow, true, Contract::Proved).unwrap();
        assert!(body.holds_proof(), "curve_sweep, proved");
        let (body, _) =
            curve_sweep(&profile, &path, SweepFrame::Follow, true, Contract::Closed).unwrap();
        assert!(!body.holds_proof(), "curve_sweep, closed");
    }

    /// The four lines of a square profile with the given half-width, in order.
    fn square(half: f64) -> Vec<Seg2> {
        let p = [
            solidcore_record::Vec2::new(-half, -half),
            solidcore_record::Vec2::new(half, -half),
            solidcore_record::Vec2::new(half, half),
            solidcore_record::Vec2::new(-half, half),
        ];
        (0..4)
            .map(|i| Seg2::Line {
                a: p[i],
                b: p[(i + 1) % 4],
            })
            .collect()
    }

    /// A profile line and arc take the plane's origin, axes and normal.
    #[test]
    fn a_profile_line_and_arc_place_on_the_plane() {
        let line = Curve::from_seg2(
            &Seg2::Line {
                a: solidcore_record::Vec2::new(0.0, 0.0),
                b: solidcore_record::Vec2::new(2.0, 0.0),
            },
            &solidcore_record::Plane::XY,
        )
        .expect("line");
        assert!(matches!(
            line,
            Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [2.0, 0.0, 0.0]
            }
        ));

        let arc = Curve::from_seg2(
            &Seg2::Arc {
                center: solidcore_record::Vec2::new(0.0, 0.0),
                radius: 1.0,
                start: 0.0,
                sweep: std::f64::consts::FRAC_PI_2,
            },
            &solidcore_record::Plane::XY,
        )
        .expect("arc");
        let Curve::Arc {
            axis, start, end, ..
        } = arc
        else {
            panic!("arc");
        };
        assert_eq!(axis, [0.0, 0.0, 1.0]);
        assert!((end - start - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    }

    /// Cubic, conic and higher Bézier segments become NURBS curves.
    #[test]
    fn curved_profile_segments_become_nurbs() {
        let v = |x, y| solidcore_record::Vec2::new(x, y);
        let cubic = Curve::from_seg2(
            &Seg2::Cubic {
                p0: v(0.0, 0.0),
                p1: v(1.0, 0.0),
                p2: v(1.0, 1.0),
                p3: v(0.0, 1.0),
            },
            &solidcore_record::Plane::XY,
        )
        .expect("cubic");
        let Curve::Nurbs {
            degree,
            points,
            knots,
        } = cubic
        else {
            panic!("cubic is a NURBS");
        };
        assert_eq!(degree, 3);
        assert_eq!(points.len(), 4);
        assert_eq!(knots, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert_eq!(points[1], [1.0, 0.0, 0.0, 1.0]);

        let conic = Curve::from_seg2(
            &Seg2::Conic {
                a: v(0.0, 0.0),
                apex: v(1.0, 1.0),
                b: v(2.0, 0.0),
                w: 0.5,
            },
            &solidcore_record::Plane::XY,
        )
        .expect("conic");
        let Curve::Nurbs {
            degree,
            points,
            knots,
        } = conic
        else {
            panic!("conic is a NURBS");
        };
        assert_eq!(degree, 2);
        assert_eq!(points[1], [1.0, 1.0, 0.0, 0.5]);
        assert_eq!(knots, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        // At t = 1/2 the rational quadratic's Euclidean point is
        // (a + 2 w apex + b) / (2 + 2 w), with the ends at weight 1.
        let at = |index: usize| points[index][..3].to_vec();
        let weight = points[1][3];
        let mid = [
            (at(0)[0] + 2.0 * weight * at(1)[0] + at(2)[0]) / (2.0 + 2.0 * weight),
            (at(0)[1] + 2.0 * weight * at(1)[1] + at(2)[1]) / (2.0 + 2.0 * weight),
            (at(0)[2] + 2.0 * weight * at(1)[2] + at(2)[2]) / (2.0 + 2.0 * weight),
        ];
        assert!((mid[0] - 1.0).abs() < 1.0e-12);
        assert!((mid[1] - 1.0 / 3.0).abs() < 1.0e-12);

        let mut bezier_points = [v(0.0, 0.0); solidcore_record::MAX_BEZIER_CTRL];
        for (index, point) in bezier_points.iter_mut().enumerate().take(5) {
            *point = v(index as f64, 0.0);
        }
        let bezier = Curve::from_seg2(
            &Seg2::Bezier {
                n: 4,
                p: bezier_points,
            },
            &solidcore_record::Plane::XY,
        )
        .expect("bezier");
        let Curve::Nurbs {
            degree,
            points,
            knots,
        } = bezier
        else {
            panic!("bezier is a NURBS");
        };
        assert_eq!(degree, 4);
        assert_eq!(points.len(), 5);
        assert_eq!(points[4], [4.0, 0.0, 0.0, 1.0]);
        assert_eq!(knots.len(), 10);

        assert!(Curve::from_seg2(
            &Seg2::Bezier {
                n: 0,
                p: bezier_points,
            },
            &solidcore_record::Plane::XY,
        )
        .is_none());
        assert!(Curve::from_seg2(
            &Seg2::Conic {
                a: v(0.0, 0.0),
                apex: v(1.0, 1.0),
                b: v(2.0, 0.0),
                w: 0.0,
            },
            &solidcore_record::Plane::XY,
        )
        .is_none());
    }

    /// Two square profile sections loft into the expected closed box.
    #[test]
    fn two_profile_sections_loft_to_a_closed_box() {
        let lower: Vec<Curve> = square(2.0)
            .iter()
            .map(|s| Curve::from_seg2(s, &solidcore_record::Plane::XY).expect("lower"))
            .collect();
        let upper: Vec<Curve> = square(2.0)
            .iter()
            .map(|s| {
                Curve::from_seg2(
                    s,
                    &solidcore_record::Plane {
                        origin: solidcore_record::Vec3::new(0.0, 0.0, 6.0),
                        ..solidcore_record::Plane::XY
                    },
                )
                .expect("upper")
            })
            .collect();
        let body = loft(&[lower, upper], 1, true).expect("loft");
        assert_eq!(body.counts().expect("counts"), [6, 12, 8]);
        assert!((body.volume(1.0e-3).expect("volume") - 96.0).abs() < 1.0e-6);
    }

    /// The issue's three YZ rectangles, with only their top corners rounded.
    /// The 50, 2, 2 mm top widths interpolate below zero between sections;
    /// equal radii keep a positive width and must still build.
    #[test]
    fn rounded_rectangle_loft_refuses_walls_crossing_between_sections() {
        fn section(x: f64, top: f64, r: f64) -> Vec<Curve> {
            let line = |y0, z0, y1, z1| Curve::Line {
                start: [x, y0, z0],
                end: [x, y1, z1],
            };
            let arc = |y, start, end| Curve::Arc {
                center: [x, y, top - r],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius: r,
                start,
                end,
            };
            let half = std::f64::consts::FRAC_PI_2;
            vec![
                line(-68.0, -60.0, 68.0, -60.0),
                line(68.0, -60.0, 68.0, top - r),
                arc(68.0 - r, 0.0, half),
                line(68.0 - r, top, -68.0 + r, top),
                arc(-68.0 + r, half, 2.0 * half),
                line(-68.0, top - r, -68.0, -60.0),
            ]
        }
        let sections = [
            section(70.0, 97.6, 43.0),
            section(120.0, 182.6, 67.0),
            section(200.0, 357.6, 67.0),
        ];
        // The crossing refusal belongs to Loft, not to the shared skin constructor
        // used by blends and corner patches. The same inputs still build a general skin.
        let mut kernel = Kernel::default();
        let all: Vec<Curve> = sections.iter().flatten().cloned().collect();
        let made = parse(&kernel, &all).expect("section curves");
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        create_skin_primitive_with_ends(
            &mut kernel,
            &counts,
            &made.refs(),
            2,
            true,
            [SkinEnd::Free; 2],
            SkinStarts::default(),
        )
        .expect("general skin retains its acceptance rules");
        let error = loft(&sections, 2, true).expect_err("the top wall reverses");
        let message = error.to_string();
        assert!(message.contains("walls cross"), "{message}");
        assert!(message.contains("widen"), "{message}");
        let valid = [
            section(70.0, 97.6, 43.0),
            section(120.0, 182.6, 43.0),
            section(200.0, 357.6, 43.0),
        ];
        assert!(loft(&valid, 2, true).is_ok());
    }

    /// The closed outline through `corners` at `x`.
    fn outline(x: f64, corners: &[[f64; 2]]) -> Vec<Curve> {
        let next = corners.iter().cycle().skip(1);
        corners
            .iter()
            .zip(next)
            .map(|(a, b)| Curve::Line {
                start: [x, a[0], a[1]],
                end: [x, b[0], b[1]],
            })
            .collect()
    }

    /// A step whose corner moves past the wall below it turns the step's edge round, but the walls
    /// at its ends leave it to opposite sides, so the outline is a plain step at every station and
    /// the loft builds. Its width w and step height h are the quadratics through the three
    /// sections, 60 mm apart in all, and its volume is 60 times the mean of 10 h + w (10 - h).
    #[test]
    fn a_loft_of_a_step_whose_corner_passes_the_wall_below_it_builds() {
        for (w, h, volume) in [
            ([8.0, 12.0, 8.0], [5.0, 7.0, 5.0], 6104.0),
            ([8.0, 11.0, 14.0], [5.0, 6.0, 5.0], 6260.0),
            ([12.0, 8.0, 12.0], [4.0, 5.0, 5.0], 5804.0),
        ] {
            let sections: Vec<Vec<Curve>> = [0.0, 30.0, 60.0]
                .into_iter()
                .zip(w.into_iter().zip(h))
                .map(|(x, (w, h))| {
                    let step = [
                        [0.0, 0.0],
                        [10.0, 0.0],
                        [10.0, h],
                        [w, h],
                        [w, 10.0],
                        [0.0, 10.0],
                    ];
                    outline(x, &step)
                })
                .collect();
            let body = loft(&sections, 2, true).expect("a step never crosses itself");
            let got = body.volume(1.0e-3).expect("volume");
            assert!(
                (got - volume).abs() < 0.01,
                "{w:?} {h:?}: {got} for {volume}"
            );
        }
    }

    /// The same step with one height at every section, so that its turning wall is flat, and between
    /// two sections, where that wall is ruled: neither is refused for that wall folding (#33629).
    /// The width and the height are linear or quadratic between the sections, 60 mm apart in all,
    /// and the volume is 60 times the mean of 10 h + w (10 - h).
    #[test]
    fn a_loft_of_a_step_whose_turning_wall_is_flat_or_ruled_builds() {
        for (what, w, h, volume) in [
            ("flat, ruled", vec![8.0, 12.0], vec![5.0, 5.0], 6000.0),
            ("slanted, ruled", vec![8.0, 12.0], vec![5.0, 6.0], 5980.0),
            ("flat", vec![8.0, 12.0, 8.0], vec![5.0; 3], 6200.0),
        ] {
            let spans = w.len() - 1;
            let sections: Vec<Vec<Curve>> = w
                .into_iter()
                .zip(h)
                .enumerate()
                .map(|(i, (w, h))| {
                    let step = [
                        [0.0, 0.0],
                        [10.0, 0.0],
                        [10.0, h],
                        [w, h],
                        [w, 10.0],
                        [0.0, 10.0],
                    ];
                    outline(60.0 * i as f64 / spans as f64, &step)
                })
                .collect();
            let body = loft(&sections, spans as u32, true).expect(what);
            let got = body.volume(1.0e-3).expect("volume");
            assert!((got - volume).abs() < 0.01, "{what}: {got} for {volume}");
        }
    }

    /// The bottom of a slot turns round between the last two sections (its width 8, 0.2, and 0.2 is
    /// a quadratic that dips below zero), and the slot's walls both stand on the same side of it, so
    /// they pass through each other. One of them is flat, a plane by the time the loft is made.
    #[test]
    fn a_loft_of_a_slot_whose_walls_pass_through_each_other_is_refused() {
        let slot = |x, width: f64, h: f64| {
            let right = 6.0 + width;
            outline(
                x,
                &[
                    [0.0, 0.0],
                    [20.0, 0.0],
                    [20.0, 10.0],
                    [right, 10.0],
                    [right, h],
                    [6.0, h],
                    [6.0, 10.0],
                    [0.0, 10.0],
                ],
            )
        };
        let sections = [
            slot(0.0, 8.0, 5.0),
            slot(30.0, 0.2, 3.0),
            slot(60.0, 0.2, 5.0),
        ];
        let message = loft(&sections, 2, true)
            .expect_err("the slot's walls cross")
            .to_string();
        assert!(message.contains("walls cross"), "{message}");
    }

    /// A plate 60 wide from `up` to `up + 30` at `x`, with a V-groove down to `up + floor`:
    /// its flat floor `width` wide, its mouth 10 wider.
    fn grooved(x: f64, width: f64, floor: f64, up: f64) -> Vec<Curve> {
        let (f, top) = (width / 2.0, up + 30.0);
        outline(
            x,
            &[
                [-30.0, up],
                [30.0, up],
                [30.0, top],
                [f + 5.0, top],
                [f, up + floor],
                [-f, up + floor],
                [-f - 5.0, top],
                [-30.0, top],
            ],
        )
    }

    /// The quadratic across three sections is one parabola, through the middle section at a
    /// parameter u that is near 1/2 (the sections are 30 apart and differ by at most a few mm).
    /// Through the floor widths a, b, b it is b + (a - b)(t - u)(t - 1)/u, least at
    /// t = (1 + u)/2, where it is b - (a - b)(1 - u)^2/(4u). For 10, 0.5, 0.5 and u = 1/2 that
    /// is 0.5 - 9.5/8 = -0.69: the floor's ends pass each other, and both sides of the groove
    /// leave it upwards, so they cross. It stays negative for every u below 0.8. For 10, 5, 5 it
    /// is 5 - 5/8 = 4.4, and the groove stays open.
    #[test]
    fn a_loft_of_a_groove_whose_flat_floor_turns_round_is_refused() {
        let sections = |widths: [f64; 3], floors: [f64; 3], up: f64| -> Vec<Vec<Curve>> {
            [0.0, 30.0, 60.0]
                .into_iter()
                .zip(widths.into_iter().zip(floors))
                .map(|(x, (width, floor))| grooved(x, width, floor, up))
                .collect()
        };
        // A floor at one height is a plane; one at 12, 18 and 15 is a curved wall, whose
        // equal coordinates rounding can part, more or less with where the sections lie.
        for floors in [[15.0, 15.0, 15.0], [12.0, 18.0, 15.0]] {
            for up in [0.0, 5.0] {
                let message = loft(&sections([10.0, 0.5, 0.5], floors, up), 2, true)
                    .expect_err("the groove's sides cross")
                    .to_string();
                assert!(
                    message.contains("walls cross"),
                    "{floors:?} {up}: {message}"
                );
                let open = loft(&sections([10.0, 5.0, 5.0], floors, up), 2, true);
                assert!(open.is_ok(), "{floors:?} {up}: {:?}", open.err());
            }
        }
    }

    /// `section`, of lines at one x, turned by `degrees` about the x axis.
    #[allow(
        clippy::disallowed_methods,
        reason = "a test turns its input, within rounding"
    )]
    fn turned(mut section: Vec<Curve>, degrees: f64) -> Vec<Curve> {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let turn = |p: &mut [f64; 3]| {
            let [x, y, z] = *p;
            *p = [x, cos * y - sin * z, sin * y + cos * z];
        };
        for curve in &mut section {
            if let Curve::Line { start, end } = curve {
                turn(start);
                turn(end);
            }
        }
        section
    }

    /// Turning every section alike turns the loft with them, so the groove whose sides cross (the
    /// test above) is refused at every angle, and the open one has one volume at every angle. So
    /// has the step whose edge turns round with its walls leaving to opposite sides, 6104 mm³ as
    /// in its own test.
    #[test]
    fn a_loft_whose_flat_wall_turns_round_is_judged_alike_at_every_angle() {
        let groove = |width: f64, degrees: f64| -> Vec<Vec<Curve>> {
            [(0.0, 10.0), (30.0, width), (60.0, width)]
                .into_iter()
                .map(|(x, w)| turned(grooved(x, w, 15.0, 0.0), degrees))
                .collect()
        };
        let step = |degrees: f64| -> Vec<Vec<Curve>> {
            [(0.0, 8.0, 5.0), (30.0, 12.0, 7.0), (60.0, 8.0, 5.0)]
                .into_iter()
                .map(|(x, w, h)| {
                    let corners = [
                        [0.0, 0.0],
                        [10.0, 0.0],
                        [10.0, h],
                        [w, h],
                        [w, 10.0],
                        [0.0, 10.0],
                    ];
                    turned(outline(x, &corners), degrees)
                })
                .collect()
        };
        let volume = |sections: &[Vec<Curve>]| {
            let body = loft(sections, 2, true).expect("nothing crosses");
            body.volume(1.0e-3).expect("volume")
        };
        let open = volume(&groove(5.0, 0.0));
        for degrees in [0.0, 17.0, 90.0] {
            let message = loft(&groove(0.5, degrees), 2, true)
                .expect_err("the groove's sides cross")
                .to_string();
            assert!(message.contains("walls cross"), "{degrees}: {message}");
            let got = volume(&groove(5.0, degrees));
            assert!((got - open).abs() < 0.01, "{degrees}: {got} for {open}");
            let got = volume(&step(degrees));
            assert!((got - 6104.0).abs() < 0.01, "{degrees}: {got}");
        }
    }

    /// The plate 60 by 30 with a V-groove 15 deep and 30 wide at its mouth, its flat floor `floor`
    /// wide at each of the sections at z = 0, 30 and 60, turned by `degrees` in its sketches, every
    /// corner then rounded to `decimals` places, as a person types it.
    #[allow(
        clippy::disallowed_methods,
        reason = "a test turns its input, within rounding"
    )]
    fn typed_groove(floor: [f64; 3], degrees: f64, decimals: i32) -> Vec<Vec<Curve>> {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let scale = (0..decimals).fold(1.0, |scale, _| scale * 10.0);
        [0.0, 30.0, 60.0]
            .into_iter()
            .zip(floor)
            .map(|(z, width)| {
                let f = width / 2.0;
                let corners = [
                    [-30.0, -15.0],
                    [30.0, -15.0],
                    [30.0, 15.0],
                    [15.0, 15.0],
                    [f, 0.0],
                    [-f, 0.0],
                    [-15.0, 15.0],
                    [-30.0, 15.0],
                ]
                .map(|[x, y]: [f64; 2]| {
                    let typed = |value: f64| (value * scale).round() / scale;
                    [typed(cos * x - sin * y), typed(sin * x + cos * y), z]
                });
                corners
                    .iter()
                    .zip(corners.iter().cycle().skip(1))
                    .map(|(a, b)| Curve::Line { start: *a, end: *b })
                    .collect()
            })
            .collect()
    }

    /// Rounded corners leave the floor's direction a little different from section to section (at
    /// 17 degrees and 4 places by 1e-5 radians), but its width is still the parabola through 10,
    /// 0.5 and 0.5, -0.69 at its least, and both sides of the groove leave it upwards: they cross.
    #[test]
    fn a_loft_of_a_groove_typed_as_rounded_numbers_is_refused_when_its_sides_cross() {
        for degrees in [17.0, 33.0] {
            for decimals in [2, 3, 4, 6] {
                let message = loft(&typed_groove([10.0, 0.5, 0.5], degrees, decimals), 2, true)
                    .expect_err("the groove's sides cross")
                    .to_string();
                assert!(
                    message.contains("walls cross"),
                    "{degrees} {decimals}: {message}"
                );
            }
        }
    }

    /// With its floor 10, f and f wide, the groove's floor is 9 (10 - f) / 8 under 10 at its least:
    /// f - (10 - f) / 8. At f = 1.107 that is -0.0046, so the sides, at 45 degrees, cross 0.0023
    /// over the floor: a piece nobody sees, and the loft builds. At f = 1.05 it is -0.0688, the
    /// piece 0.034 thick, and it is refused. The volume is 60 (1575 - 7.5 w) with w the floor's mean
    /// (10 + 5 f) / 6 = 2.589: 93 334.9, within the rounding and the middle section's place.
    #[test]
    fn a_loft_of_a_groove_whose_sides_cross_by_a_hair_builds() {
        for degrees in [17.0, 33.0] {
            let body = loft(&typed_groove([10.0, 1.107, 1.107], degrees, 4), 2, true)
                .expect("the sides cross by a hair only");
            let got = body.volume(1.0e-3).expect("volume");
            assert!((got - 93_334.9).abs() < 5.0, "{degrees}: {got}");
            let message = loft(&typed_groove([10.0, 1.05, 1.05], degrees, 4), 2, true)
                .expect_err("the sides cross")
                .to_string();
            assert!(message.contains("walls cross"), "{degrees}: {message}");
        }
    }

    /// The floor narrows through 10, 2.6 and 0.01: about 9.62 t² - 19.61 t + 10, which stays above
    /// 0 up to t = 1, so nothing turns round. The section's area is 1800 - 15 (30 + w)/2 =
    /// 1575 - 7.5 w, and with the mean of w 3.40 the volume is 60 (1575 - 25.5) = 92 969.
    #[test]
    fn a_loft_of_a_groove_narrowing_to_nearly_nothing_builds() {
        for (degrees, decimals) in [(0.0, 4), (17.0, 4), (33.0, 3)] {
            let body = loft(&typed_groove([10.0, 2.6, 0.01], degrees, decimals), 2, true)
                .expect("the sides stay apart");
            let got = body.volume(1.0e-3).expect("volume");
            assert!((got - 92_969.0).abs() < 30.0, "{degrees}: {got}");
        }
    }

    /// `section`, of lines, with every coordinate typed to the nearest `1 / scale`.
    fn typed(mut section: Vec<Curve>, scale: f64) -> Vec<Curve> {
        for curve in &mut section {
            if let Curve::Line { start, end } = curve {
                for c in start.iter_mut().chain(end) {
                    *c = (*c * scale).round() / scale;
                }
            }
        }
        section
    }

    /// The groove of the test above turned 17 and 33 degrees, its corners typed as rounded numbers.
    /// Its floor then turns a little from section to section (0.5 wide and typed to 0.01, by up to
    /// 0.014 / 0.5, over a degree), and its sides cross as before, by 0.69, far more than any
    /// rounding here.
    ///
    /// The open one, 10, 5 and 5 wide, still builds. With the middle section at parameter 1/2 its
    /// width has the mean (10 + 4 * 5 + 5) / 6 = 35/6, and the groove, 10 wider at its mouth and 15
    /// deep, the mean section 15 (35/6 + 5) = 162.5, so V = 60 (60 * 30 - 162.5) = 98250. The
    /// middle section really lies at the mean share of the corners' ways, 30.104 of 60.104 for the
    /// at most half of them that move 2.5 aside and 30 of 60 for the rest: at most 0.0005 off 1/2,
    /// which moves V by less than 1. A corner typed to 10^-n moves by at most 0.71 * 10^-n, and the
    /// curve through the sections carries at most 5/4 of that; along an outline of less than 210
    /// that is less than 60 * 210 * 0.71 * 5/4 * 10^-n, or 11200 * 10^-n.
    #[test]
    fn a_turned_groove_with_corners_typed_to_a_few_decimals_is_judged_alike() {
        let groove = |width: f64, degrees: f64, scale: f64| -> Vec<Vec<Curve>> {
            [(0.0, 10.0), (30.0, width), (60.0, width)]
                .into_iter()
                .map(|(x, w)| typed(turned(grooved(x, w, 15.0, 0.0), degrees), scale))
                .collect()
        };
        for degrees in [17.0, 33.0] {
            for scale in [1.0e2, 1.0e3, 1.0e4, 1.0e6, 1.0e8] {
                let message = loft(&groove(0.5, degrees, scale), 2, true)
                    .expect_err("the groove's sides cross")
                    .to_string();
                assert!(
                    message.contains("walls cross"),
                    "{degrees} {scale}: {message}"
                );
                let body = loft(&groove(5.0, degrees, scale), 2, true).expect("an open groove");
                let got = body.volume(1.0e-3).expect("volume");
                let within = 1.0 + 11_200.0 / scale;
                assert!((got - 98_250.0).abs() < within, "{degrees} {scale}: {got}");
            }
        }
    }

    /// The step whose edge turns round with its walls leaving to opposite sides never crosses,
    /// typed to a few decimals either: 6104 mm³ as in its own test, within the rounding of its
    /// corners (an outline of 40, as reckoned above: 60 * 40 * 0.71 * 5/4 * 10^-n).
    #[test]
    fn a_turned_step_with_corners_typed_to_a_few_decimals_builds() {
        for scale in [1.0e2, 1.0e3, 1.0e4, 1.0e6] {
            let sections: Vec<Vec<Curve>> = [(0.0, 8.0, 5.0), (30.0, 12.0, 7.0), (60.0, 8.0, 5.0)]
                .into_iter()
                .map(|(x, w, h)| {
                    let corners = [
                        [0.0, 0.0],
                        [10.0, 0.0],
                        [10.0, h],
                        [w, h],
                        [w, 10.0],
                        [0.0, 10.0],
                    ];
                    typed(turned(outline(x, &corners), 17.0), scale)
                })
                .collect();
            let body = loft(&sections, 2, true).expect("a step never crosses itself");
            let got = body.volume(1.0e-3).expect("volume");
            let within = 0.01 + 2_130.0 / scale;
            assert!((got - 6104.0).abs() < within, "{scale}: {got}");
        }
    }

    /// A square of side 20 turned 40 degrees from each section to the next, three sections 30
    /// apart: its edges turn round through 80 degrees, rightly. Equal turns space the middle
    /// section at parameter 1/2, so x = 60t, and with tau = 2t - 1 the corners at t are those of
    /// the middle square under [[a, -b], [b, a]], a = 1 - k tau², b = tau sin 40, k = 1 - cos 40.
    /// Its area is 400 (a² + b²) = 400 (1 - 2k tau² + k² tau⁴ + k (2 - k) tau²), whose mean over
    /// tau in [-1, 1] is 400 (1 - 2k²/15). So V = 24000 (1 - 2k²/15) = 23824.85.
    #[test]
    fn a_loft_of_a_twisted_square_builds() {
        let square = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let sections: Vec<Vec<Curve>> = [(0.0, -40.0), (30.0, 0.0), (60.0, 40.0)]
            .into_iter()
            .map(|(x, degrees)| turned(outline(x, &square), degrees))
            .collect();
        let body = loft(&sections, 2, true).expect("a twisted square never crosses itself");
        let got = body.volume(1.0e-3).expect("volume");
        assert!((got - 23_824.85).abs() < 0.1, "{got}");
    }

    /// A spline beside the axis (its plane misses it), revolved a whole turn, is a valid band
    /// whatever its knots start at: with parameter 0 inside them, the revolution's frame faces
    /// the point there and not the profile's start, from which its angles are measured.
    #[test]
    fn a_profile_beside_the_axis_revolves_whatever_its_knots() {
        for start in [0.0, -1.0] {
            let profile = [Curve::Nurbs {
                degree: 3,
                points: vec![
                    [2.0, -3.0, -3.0, 1.0],
                    [2.0, -1.0, -1.0, 1.0],
                    [2.5, 1.0, 1.0, 1.0],
                    [2.0, 3.0, 3.0, 1.0],
                ],
                knots: vec![start, start, start, start, 1.0, 1.0, 1.0, 1.0],
            }];
            let band = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false).unwrap();
            let report = band.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "knots from {start}: {report}");
        }
    }

    /// solidcraft#33592: a piece of a revolved ring with a spline bore offsets inwards twice, on
    /// either side of the axis. The second offset starts from a bore trimmed to the piece, a
    /// sweep that starts at 193 degrees on the far side; its offset was flipped to the near
    /// side and the solid refused. The volumes are the integral over z of the slice `x, y >= g`,
    /// `b(z) <= r <= R` (`g` from 0.5, `R` from 5, the height from 6, each moved by the offset,
    /// `b` the bore's profile moved along its normal), by Simpson's rule. At each step the bore
    /// alone also offsets by 0.1 as a valid sheet.
    #[test]
    fn a_ring_piece_offsets_alike_on_either_side_of_the_axis() {
        let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
        let profile = [
            Curve::Nurbs {
                degree: 3,
                points: vec![
                    [2.0, 0.0, -3.0, 1.0],
                    [2.3, 0.0, -1.0, 1.0],
                    [2.1, 0.0, 1.0, 1.0],
                    [2.5, 0.0, 3.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            },
            line([2.5, 0.0, 3.0], [5.0, 0.0, 3.0]),
            line([5.0, 0.0, 3.0], [5.0, 0.0, -3.0]),
            line([5.0, 0.0, -3.0], [2.0, 0.0, -3.0]),
        ];
        for side in [1.0, -1.0] {
            let ring = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();
            let p = [[0.5, 0.5], [6.0, 0.5], [6.0, 6.0], [0.5, 6.0]]
                .map(|[x, y]| [side * x, side * y, -4.0]);
            let square: Vec<Curve> = (0..4).map(|i| line(p[i], p[(i + 1) % 4])).collect();
            let up = [0.0, 0.0, 1.0];
            let tool = extrude(&square, up, 8.0, 0.0, DraftCorner::default(), true).unwrap();
            let piece = crate::boolean::boolean(ring, tool, crate::boolean::BooleanOp::Intersect)
                .unwrap()
                .unwrap();
            for (offsets, volume) in [(0, 77.704_636_612), (1, 66.682_791_27), (2, 56.682_902_68)] {
                if offsets > 0 {
                    crate::offset::offset_solid(&piece, -0.1, false)
                        .unwrap_or_else(|e| panic!("side {side}, offset {offsets}: {e}"));
                }
                let report = piece.check(crate::CheckLevel::All).unwrap();
                assert!(report.is_valid(), "side {side}, offset {offsets}: {report}");
                let made = piece.volume(1.0e-6).unwrap();
                assert!(
                    (made - volume).abs() <= 1.0e-5,
                    "side {side}, offset {offsets}: {made}"
                );
                // the bore alone offset as a sheet (case 1, row 4: refused after the first offset
                // on the -x -y side); at mid height the bore lies at radius 2.2125, the middle of
                // its profile, moved outwards by each offset
                let order = piece.to_record().unwrap().1;
                let r = (2.2125 + 0.1 * f64::from(offsets)) * std::f64::consts::FRAC_1_SQRT_2;
                let bore = piece
                    .face_at(&order, [side * r, side * r, 0.0], 0.3)
                    .unwrap()
                    .unwrap_or_else(|| panic!("side {side}, offset {offsets}: no bore"));
                let (sheet, _) =
                    crate::offset::offset_surface(&piece, &order, &[bore], 0.1, 1.0e-5)
                        .unwrap_or_else(|e| {
                            panic!("side {side}, offset {offsets}, the bore's sheet: {e}")
                        });
                let report = sheet.check(crate::CheckLevel::All).unwrap();
                assert!(
                    report.is_valid(),
                    "side {side}, offset {offsets}, the bore's sheet: {report}"
                );
            }
        }
    }

    /// solidcraft#33592: a turned ring whose bore is a spline of degree 11, past the degree the
    /// side test's spans take, shells closed at 0.3 drawn on either side of the axis. The bore
    /// is the Bezier with the controls `x_i = 2 + 0.3 sin(1.3 i)`, `z_i = -3 + 6 i / 11` (`x`
    /// from 1.95 to 2.30, curvature under 1, so its offset by 0.3 has no fold), the outer wall
    /// at radius 5, the ends at z = -3 and 3; drawn on the side of -x, the profile is the same
    /// mirrored. Its side is read from its control points; the shell was refused. The volume is
    /// that of the ring, `pi` times the integral over z of `5^2 - b(z)^2`, less the cavity's,
    /// the same with the radius 4.7, the ends at -2.7 and 2.7 and the bore moved 0.3 along its
    /// normal, each by Simpson's rule: 393.350296916 - 283.306736326. The cavity's bore is a
    /// net within the body's tolerance of the exact offset, so the volume is right to that
    /// tolerance times its area (under 100).
    #[test]
    fn a_ring_with_a_bore_of_degree_eleven_shells_closed_on_either_side_of_the_axis() {
        // `2 + 0.3 sin(1.3 i)` for i from 0 to 11
        const BORE: [f64; 12] = [
            2.0,
            2.289067455625158,
            2.1546504115464393,
            1.7936701522448077,
            1.734963603283954,
            2.0645359964263448,
            2.2995630036123815,
            2.095729508704806,
            1.751652059274304,
            1.7714049248242905,
            2.1260501110479924,
            2.296031589282384,
        ];
        let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
        for side in [1.0, -1.0] {
            let points = BORE
                .iter()
                .zip(0..12)
                .map(|(x, i)| [side * x, 0.0, -3.0 + 6.0 * f64::from(i) / 11.0, 1.0])
                .collect::<Vec<_>>();
            let (low, high) = (points[0], points[11]);
            let profile = [
                Curve::Nurbs {
                    degree: 11,
                    points,
                    knots: [[0.0; 12], [1.0; 12]].concat(),
                },
                line([high[0], 0.0, 3.0], [side * 5.0, 0.0, 3.0]),
                line([side * 5.0, 0.0, 3.0], [side * 5.0, 0.0, -3.0]),
                line([side * 5.0, 0.0, -3.0], [low[0], 0.0, -3.0]),
            ];
            let ring = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();
            let order = ring.to_record().unwrap().1;
            crate::offset::shell(&ring, &order, &[], -0.3)
                .unwrap_or_else(|e| panic!("side {side}: {e}"));
            let report = ring.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "side {side}: {report}");
            let made = ring.volume(1.0e-6).unwrap();
            let allowed = 100.0 * ring.lock().tolerance();
            let want = 393.350_296_916 - 283.306_736_326;
            assert!(
                (made - want).abs() <= allowed,
                "side {side}: {made}, not {want}"
            );
        }
    }

    /// solidcraft#33592: a band revolved from a spline beside the axis thickens along its own
    /// normals. The volume is that of `S + s N`, `s` from 0 to the thickness: `2 pi` times the
    /// integral over the profile and `s` of `(r + s n_r) l (1 - s k)`, with `r` the distance from
    /// the axis, `l` the length element and `k` the curvature of the meridian `(r, z)`, and
    /// `n_r` the radial part of its normal, by Simpson's rule. The offset sheet is stored as a net
    /// within the body's tolerance of the exact offset, so the volume is right to that tolerance
    /// times the area of the new faces (118 for the offset sheet, under 5 for the two side walls).
    #[test]
    fn a_band_beside_the_axis_thickens_along_its_normals() {
        for start in [0.0, -1.0] {
            let profile = [Curve::Nurbs {
                degree: 3,
                points: vec![
                    [2.0, -3.0, -3.0, 1.0],
                    [2.0, -1.0, -1.0, 1.0],
                    [2.5, 1.0, 1.0, 1.0],
                    [2.0, 3.0, 3.0, 1.0],
                ],
                knots: vec![start, start, start, start, 1.0, 1.0, 1.0, 1.0],
            }];
            for (d, volume) in [(0.1, 11.710_233_768), (-0.1, 11.535_492_230)] {
                let name = format!("knots from {start}, by {d}");
                let band = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false).unwrap();
                crate::offset::thicken(&band, d, false).unwrap_or_else(|e| panic!("{name}: {e}"));
                let report = band.check(crate::CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{name}: {report}");
                let made = band.volume(1.0e-6).unwrap();
                let allowed = 123.0 * band.lock().tolerance();
                assert!((made - volume).abs() <= allowed, "{name}: {made}");
            }
        }
    }

    /// A whole circle touching the revolve axis must not depend on the position of its seam.
    #[test]
    fn full_tangent_circle_revolve_is_independent_of_profile_seam() {
        let radius = 10.0;
        for (centre, reference) in [
            (-10.0, [1.0, 0.0, 0.0]),
            (10.01, [1.0, 0.0, 0.0]),
            (10.0, [-1.0, 0.0, 0.0]),
            (10.0, [1.0, 0.0, 0.0]),
            (10.0, [0.0, 0.0, 1.0]),
            (10.0000000001, [1.0, 0.0, 0.0]),
        ] {
            let circle = [Curve::Arc {
                center: [centre, 0.0, 15.91],
                axis: [0.0, -1.0, 0.0],
                reference,
                radius,
                start: 0.0,
                end: 2.0 * PI,
            }];
            let body = revolve(&circle, [0.0; 3], [0.0, 0.0, -1.0], 2.0 * PI, true).unwrap_or_else(
                |error| panic!("centre {centre}, reference {reference:?}: {error}"),
            );
            body.check_solid().unwrap_or_else(|error| {
                panic!("centre {centre}, reference {reference:?}: {error}")
            });
            assert_eq!(body.solid_count().expect("solid count"), 1);
            let volume = body.volume(1.0e-3).expect("volume");
            let expected = 2.0 * PI * PI * centre.abs() * radius * radius;
            assert!((volume - expected).abs() < 1.0e-3, "{volume} vs {expected}");
        }
    }

    /// #22655: a sweep's plain call tests its solid for closure only ([`finish_closed`],
    /// `Contract::Closed`), so it decides no volume sign. Since #21968 every extrusion and
    /// revolution SolidCraft made, a cut's tools among them, was proved valid and facing out,
    /// one decided volume sign each, and nothing read the proof. Counted on the kernel, so the
    /// same on every machine. A caller that wants the proof asks for it: `check_solid` on the
    /// same body decides one.
    #[test]
    fn a_plain_sweep_decides_no_volume_sign() {
        use crate::session::counted;
        use solidcore::kernel::WorkCounters;
        const Z: [f64; 3] = [0.0, 0.0, 1.0];
        let circle = [Curve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: Z,
            reference: [1.0, 0.0, 0.0],
            radius: 3.0,
            start: 0.0,
            end: 2.0 * PI,
        }];
        let (cylinder, decided) = counted(WorkCounters::volume_sign_decisions, || {
            extrude(&circle, Z, 2.0, 0.0, DraftCorner::default(), true)
        });
        let cylinder = cylinder.expect("extrude");
        assert_eq!(decided, 0, "the extrusion");
        // x 10 to 20, z 0 to 30 in the XZ plane, turned 270 degrees about Z
        let p = [[10.0, 0.0], [20.0, 0.0], [20.0, 30.0], [10.0, 30.0]];
        let rectangle: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: [p[i][0], 0.0, p[i][1]],
                end: [p[(i + 1) % 4][0], 0.0, p[(i + 1) % 4][1]],
            })
            .collect();
        let (ring, decided) = counted(WorkCounters::volume_sign_decisions, || {
            revolve(&rectangle, [0.0; 3], Z, 1.5 * PI, true)
        });
        ring.expect("revolve");
        assert_eq!(decided, 0, "the revolution");
        let (checked, decided) = counted(WorkCounters::volume_sign_decisions, || {
            cylinder.check_solid()
        });
        assert_eq!(checked, Ok(()));
        assert_eq!(decided, 1, "the proof asked for");
    }

    /// The single face of a loft sheet with its surface, its domain and its surface's natural
    /// box.
    fn only_face(sheet: &Body) -> (KSurface, Extent2d, Extent2d) {
        let k = Kernel::default();
        let b = sheet.lock();
        let faces = solidcore::topology::brep::p1::faces(&b, None).unwrap();
        assert_eq!(faces.len(), 1);
        let face = b.face(faces[0]).unwrap();
        let surface = face.surface.clone().unwrap();
        let natural = surface.natural_uv_domain_with_nurb(&k).unwrap();
        (surface, face.uv_domain, natural)
    }

    /// One patch of an oloid of radius 30 (#30146): its end rulings are tangent to both arcs,
    /// so the ruled surface through the arcs has flat corners there, which the check refuses.
    /// The loft continues the surface past its two end rulings (its v sides) and no further:
    /// the face keeps its own domain, inside which its trims and spans lie, and over it the
    /// surface is still the ruled surface between the arcs (straight in u, its u sides on the
    /// arcs).
    #[test]
    fn an_oloid_patch_lofts_off_its_flat_corners() {
        let r = 30.0;
        let arc = |center: [f64; 3], axis: [f64; 3], start: f64, end: f64| Curve::Arc {
            center,
            axis,
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start,
            end,
        };
        let one = arc([-r / 2.0, 0.0, 0.0], [0.0, -1.0, 0.0], PI / 3.0, PI);
        let two = arc([r / 2.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.0, 2.0 * PI / 3.0);
        let (sheet, _) = loft_sheet(&[vec![one], vec![two]], 1).expect("the patch lofts");
        let k = Kernel::default();
        let (surface, domain, natural) = only_face(&sheet);
        assert_eq!(
            surface.flat_corners(&k, ANG_TOL_DEG, false).unwrap().flags,
            0
        );
        // over the face: its u sides on the arcs (the sections), each ruling straight in u
        let at = |u: f64, v: f64| {
            surface
                .evaluate_point(&k, solidcore::math::Point2::new(u, v))
                .unwrap()
        };
        for i in 0..=8 {
            let v = domain.v_min() + (domain.v_max() - domain.v_min()) * f64::from(i) / 8.0;
            let (p, q) = (at(domain.u_min(), v), at(domain.u_max(), v));
            let (a, c) = (p.x + r / 2.0, p.z);
            assert!(p.y.abs() < 1e-9 && (a * a + c * c - r * r).abs() < 1e-9 * r);
            let (a, c) = (q.x - r / 2.0, q.y);
            assert!(q.z.abs() < 1e-9 && (a * a + c * c - r * r).abs() < 1e-9 * r);
            for j in 1..8 {
                let t = f64::from(j) / 8.0;
                let u = domain.u_min() + (domain.u_max() - domain.u_min()) * t;
                let on = p + (q - p) * t;
                let d = at(u, v) - on;
                assert!(
                    d.x.abs().max(d.y.abs()).max(d.z.abs()) < 1e-9,
                    "u {u} v {v}"
                );
            }
        }
        // the surface runs on past both end rulings (v), not past the sections (u)
        assert!(natural.v_min() < domain.v_min() && domain.v_max() < natural.v_max());
        assert_eq!(
            (natural.u_min(), natural.u_max()),
            (domain.u_min(), domain.u_max())
        );
        // the face covers what its trims bound, not the continuation
        let mut b = sheet.lock();
        let f = solidcore::topology::brep::p1::faces(&b, None).unwrap()[0];
        let fu = solidcore::topology::face::p2::upward_faceuse(&b, f)
            .unwrap()
            .unwrap();
        let mut trimmed =
            solidcore::topology::face::p4::TrimmedFace::new(&k, &mut b, f, fu).unwrap();
        let [[u0, u1], [v0, v1]] = trimmed.uv_bounds();
        assert_eq!(
            [[u0, u1], [v0, v1]],
            [
                [domain.u_min(), domain.u_max()],
                [domain.v_min(), domain.v_max()]
            ]
        );
        assert_eq!(trimmed.v_spans(0.5 * (u0 + u1)).unwrap(), vec![[v0, v1]]);
    }

    /// A loft whose rulings meet its sections at an angle has no flat corner: its surface is
    /// not continued, the face's domain is its surface's natural box.
    #[test]
    fn a_loft_without_a_flat_corner_keeps_its_surface() {
        let arc = |z: f64, radius: f64| Curve::Arc {
            center: [0.0, 0.0, z],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.0,
            end: PI / 2.0,
        };
        let (sheet, _) =
            loft_sheet(&[vec![arc(0.0, 20.0)], vec![arc(10.0, 10.0)]], 1).expect("the loft");
        let (_, domain, natural) = only_face(&sheet);
        assert_eq!(
            [
                domain.u_min(),
                domain.u_max(),
                domain.v_min(),
                domain.v_max()
            ],
            [
                natural.u_min(),
                natural.u_max(),
                natural.v_min(),
                natural.v_max()
            ]
        );
    }
}
