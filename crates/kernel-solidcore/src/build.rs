//! Building bodies: extrude and revolve planar regions, primitives, lofts and sweeps, each
//! through SMLib ([`crate::smlib_sweeps`]); a profile face as its schema 4 record
//! ([`planar_face_record`]).

use cad_geom::det::DetMath;
use cad_geom::loop_corner::{arc_between, circles_cross, moved_corner, opening_corner};
use cad_geom::rational_piece::{chord_points, even_chord_points};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::ArcMap;
use solidcraft_geom::prelude::*;

pub use solidcore_ops::prism::symmetric_offset_probe_points;

use crate::body::Body;
use crate::draft_corners::DraftCorner;
use crate::loft_shape::{self, LoftShape, LoftShown, Pins};
use crate::numbered::{self, Chords, NumberedLoop, NumberedRegion};
use crate::sweep_path::RailFit;
use crate::{KernelError, Result};

pub(crate) const MAX_SEGS: usize = 20_000;
pub use solidcraft_kernel_api::op_values::{BUILD_PARAMETER_LIMIT, SEAM_ANGLE};

pub(crate) fn build_parameter_in_range(x: f64) -> bool {
    x.is_finite() && x.abs() < BUILD_PARAMETER_LIMIT
}

fn finite(x: f64, what: &str) -> Result<f64> {
    if build_parameter_in_range(x) { Ok(x) } else { Err(KernelError::Invalid(format!("{what} = {x}"))) }
}

/// A region numbered on its own, as given.
fn numbered_region(r: &Region2) -> Result<NumberedRegion> {
    numbered::number_regions(std::slice::from_ref(r)).pop().ok_or_else(|| KernelError::Invalid("profile".into()))
}

/// A region numbered on its own and oriented as the builders build it.
fn oriented(r: &Region2) -> Result<NumberedRegion> {
    numbered_region(r).map(|n| n.oriented())
}

/// `build` with a profile's weighted pieces in chords that keep to their bound, and where that is
/// refused and there is such a piece (`weighted`) in the coarser ones a sketch curve is drawn in:
/// many short sides closing at once can stop a wall that fewer of them build. Stopped work is passed
/// on, not tried again.
pub(crate) fn in_either_chords<T>(weighted: bool, build: impl Fn(Chords) -> Result<T>) -> Result<T> {
    match build(chord_points) {
        Err(e) if weighted && !matches!(e, KernelError::Stopped(_)) => build(even_chord_points),
        made => made,
    }
}

/// Whether `lp` has a weighted spline piece.
fn weighted(lp: &Loop2) -> bool {
    lp.segs.iter().any(|s| matches!(s, Seg2::Rational { .. }))
}

/// The outer loop a tapered extrusion takes ([`oriented_to_taper`]).
pub(crate) fn oriented_outer(r: &Region2) -> Result<Loop2> {
    Ok(oriented_to_taper(r, chord_points)?.outer.lp)
}

/// [`oriented`] for a tapered extrusion: its curves end to end, each weighted spline piece in
/// `chords` ([`NumberedLoop::in_chords`]) numbered as the piece, collinear lines merged.
///
/// SMLib drafts a line exactly, whatever the corner. A free curve's wall it does not: beside a
/// corner that is cut back the wall strays from the true one, and past the curve's bend it is
/// refused. The chords lean as the curve does to within their bound, and build in both cases.
///
/// The ends are put together before the chords are taken. The piece's end control point moves, so
/// no point of it moves further than that end, and the chords are those of the curve that meets its
/// neighbours. Of chords already taken only the one at the gap would move, turned by the gap over
/// its own short length.
///
/// A loop with a weighted piece is closed whatever its gap, not only from [`TAPER_GAP`] on. Two
/// chords meet at a small angle, so the walls of two that miss each other by a gap cross that gap
/// over the angle's sine away from the corner, and the kernel refuses the seam: for 5e-7 mm and the
/// 4° between the chords of a quarter circle, 8e-6 mm away. Two smooth curves have no such seam.
pub(crate) fn oriented_to_taper(r: &Region2, chords: Chords) -> Result<NumberedRegion> {
    Ok(oriented(r)?.map_loops(|l| {
        let open = if weighted(&l.lp) { 0.0 } else { TAPER_GAP };
        l.end_to_end(open, JOINT_MOVE).in_chords(chords).merged_lines(continues_straight)
    }))
}

/// How far apart (mm) the ends of a tapered extrusion's curves are left: a little under the 1e-6
/// the kernel's draft takes for one closed loop, for the rounding of the ends. A loop with a
/// weighted piece is closed all the way ([`oriented_to_taper`]).
const TAPER_GAP: f64 = 0.9e-6;

/// How far apart the ends of a straight extrusion's curves are left, as a part of the kernel's
/// zone tolerance, within which it takes two ends for one vertex: a little under it, likewise.
const STRAIGHT_GAP: f64 = 0.9;

/// How far (mm) a point of a profile's curve may move to put its end on the next one's: as far as
/// a path's ([`solidcraft_kernel_api::PATH_JOIN`]). The sketch joins ends up to 1e-4 apart, or
/// 2.5e-4 where two curves touch.
const JOINT_MOVE: f64 = solidcraft_kernel_api::PATH_JOIN;

/// A profile the kernel can build on: an area above the square of the kernel's zone tolerance (a
/// square no wider than the tolerance has none it can tell from a point), and finite numbers.
pub(crate) fn region_ok(r: &Region2) -> Result<()> {
    let tol = solidcore_ops::sweep::zone_tolerance().map_err(|e| KernelError::Failed(format!("profile area: zone tolerance: {e}")))?;
    if r.area().abs() <= tol * tol {
        return Err(KernelError::Invalid("profile has no area".into()));
    }
    if !std::iter::once(&r.outer).chain(&r.holes).flat_map(|l| &l.segs).all(seg_ok) {
        return Err(KernelError::Invalid("non-finite profile".into()));
    }
    Ok(())
}

/// A segment with finite, well-formed numbers.
fn seg_ok(s: &Seg2) -> bool {
    match *s {
        Seg2::Line { a, b } => a.is_finite() && b.is_finite(),
        Seg2::Arc { center, radius, start, sweep } => {
            center.is_finite() && radius.is_finite() && radius > 1e-9 && start.is_finite() && sweep.is_finite()
        }
        Seg2::Cubic { p0, p1, p2, p3 } => p0.is_finite() && p1.is_finite() && p2.is_finite() && p3.is_finite(),
        Seg2::Conic { a, apex, b, w } => a.is_finite() && apex.is_finite() && b.is_finite() && w.is_finite() && w > 1e-9,
        Seg2::Bezier { n, p } => (4..=solidcore_record::MAX_BEZIER_DEGREE as u8).contains(&n) && p.iter().all(|q| q.is_finite()),
        Seg2::Rational { n, p, w } => {
            (3..=solidcore_record::MAX_BEZIER_DEGREE as u8).contains(&n)
                && p.iter().all(|q| q.is_finite())
                && w.iter().take(usize::from(n) + 1).all(|k| k.is_finite() && *k > 1e-9)
        }
    }
}

/// A finite, orthonormal sketch frame.
pub(crate) fn frame_ok(plane: &Plane) -> bool {
    plane.origin.is_finite()
        && plane.x.is_finite()
        && plane.y.is_finite()
        && (plane.x.len2() - 1.).abs() <= 1e-8
        && (plane.y.len2() - 1.).abs() <= 1e-8
        && plane.x.dot(plane.y).abs() <= 1e-8
}

/// Extrude each region from `start` to `end` along the plane normal (offsets in mm, `end > start`).
pub fn extrude(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "extrude");
    extrude_with(plane, regions, start, end, None)
}

/// [`extrude`] with each run of profile lines that continue one another in a straight line (a side
/// drawn in two pieces, a mirrored half meeting its mirror image) swept into one side face over
/// all its pieces, rather than coplanar faces with an edge between them (#1788), and each run of
/// free-form segments (conics, Béziers) that `one_curve` says are pieces of one curve (an
/// ellipse's four quarters, a spline's spans) swept as that one curve into one wall. The side's
/// history lists every piece under it. For the Extrude feature; other builders (sheet metal's
/// flat pattern, tools) keep a face per segment.
pub fn extrude_whole_sides(plane: &Plane, regions: &[Region2], start: f64, end: f64, one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "extrude_whole_sides");
    extrude_with(plane, regions, start, end, Some(one_curve))
}

/// The degree of a free-form segment (a conic or a Bézier), none for a line or an arc.
pub(crate) fn free_form_degree(s: &Seg2) -> Option<u8> {
    match *s {
        Seg2::Conic { .. } => Some(2),
        Seg2::Cubic { .. } => Some(3),
        Seg2::Bezier { n, .. } | Seg2::Rational { n, .. } => Some(n),
        Seg2::Line { .. } | Seg2::Arc { .. } => None,
    }
}

fn extrude_with(plane: &Plane, regions: &[Region2], start: f64, end: f64, one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>) -> Result<Vec<Body>> {
    extrusion_plans(plane, regions, start, end, one_curve, |x| x.build(plane))
}

/// One region of an extrusion as the kernel sweeps it: its pieces (lines continuing one another
/// joined and runs of one curve marked where the caller asks), from `from` along the plane's
/// normal for `distance`.
pub(crate) struct ExtrusionPlan<'a> {
    pub pieces: Vec<crate::smlib_sweeps::Piece>,
    pub region: &'a Region2,
    pub from: f64,
    pub distance: f64,
}

impl ExtrusionPlan<'_> {
    pub(crate) fn build(&self, plane: &Plane) -> Result<Body> {
        crate::smlib_sweeps::extrude(plane, &self.pieces, Some(self.region), self.from, self.distance, 1.0, None)
    }

    /// Whether the sweep [`Self::build`] makes keeps to the numbers the kernel's sweep takes:
    /// its distance under the sweep's largest coordinate, and every point of the profile, at the
    /// sweep's start and at its end, and every arc's radius and start angle, within the limits
    /// its curves are checked against (`solidcore_ops::sweep::MAX_COORD`). A plan outside them
    /// is refused when it is built; a caller that answers without building it (a probe whose
    /// box shows it misses a body) builds it instead, for that refusal.
    pub(crate) fn within_sweep_limits(&self, plane: &Plane) -> bool {
        let most = solidcore_ops::sweep::MAX_COORD;
        let coordinate_ok = |p: Vec3| [p.x, p.y, p.z].iter().all(|x| x.is_finite() && x.abs() <= most);
        let ends = [plane.offset(self.from), plane.offset(self.from + self.distance)];
        let at = |q: Vec2| ends.iter().all(|end| coordinate_ok(end.to_world(q)));
        let seg_ok = |s: &Seg2| match *s {
            Seg2::Line { a, b } => at(a) && at(b),
            Seg2::Arc { center, radius, start, .. } => at(center) && radius < most && start.abs() <= 1e6,
            Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].into_iter().all(at),
            Seg2::Conic { a, apex, b, .. } => [a, apex, b].into_iter().all(at),
            Seg2::Bezier { n, p } | Seg2::Rational { n, p, .. } => p.iter().take(usize::from(n) + 1).copied().all(at),
        };
        self.distance.is_finite()
            && self.distance < most
            && std::iter::once(&self.region.outer).chain(&self.region.holes).flat_map(|l| &l.segs).all(seg_ok)
    }
}

/// What an extrusion refuses before it looks at its regions: the plane's frame, its offsets and
/// their distance. Gives the offsets in order. `ops::half_space_part` asks the same before it
/// leaves out a box it has no use for.
pub(crate) fn check_extrude_inputs(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<(f64, f64)> {
    if !frame_ok(plane) {
        return Err(KernelError::Invalid("extrude frame is not finite and orthonormal".into()));
    }
    let (start, end) = (finite(start, "start")?, finite(end, "end")?);
    let (lo, hi) = if end >= start { (start, end) } else { (end, start) };
    if hi - lo == 0.0 {
        return Err(KernelError::Invalid("extrude distance is zero".into()));
    }
    // Within the kernel's tolerance (1e-5 mm) the two ends are one: no walls are left (#42645).
    if hi - lo <= 1e-5 {
        return Err(KernelError::Invalid("the extrusion is too thin: its distance must be longer than 0.00001 mm".into()));
    }
    if regions.is_empty() {
        return Err(KernelError::Invalid("no profile selected".into()));
    }
    Ok((lo, hi))
}

/// The extrusion of `regions` from `start` to `end`, checked and planned region by region as
/// [`extrude`] and [`extrude_whole_sides`] build it, each plan handed to `each` as soon as it is
/// made: what another kernel builds the same solids from, and what names them after.
pub(crate) fn extrusion_plans<'a, T>(
    plane: &Plane,
    regions: &'a [Region2],
    start: f64,
    end: f64,
    one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
    mut each: impl FnMut(ExtrusionPlan<'a>) -> Result<T>,
) -> Result<Vec<T>> {
    let (lo, hi) = check_extrude_inputs(plane, regions, start, end)?;
    let zone = solidcore_ops::sweep::zone_tolerance().map_err(|e| KernelError::Failed(format!("extrude: zone tolerance: {e}")))?;
    let open = STRAIGHT_GAP * zone;
    regions
        .iter()
        .map(|r| {
            region_ok(r)?;
            let drawn = oriented(r)?;
            let pieces = drawn.map_loops(|l| l.end_to_end(open, JOINT_MOVE));
            let plan = |pieces| ExtrusionPlan { pieces, region: r, from: lo, distance: hi - lo };
            let Some(one_curve) = one_curve else {
                return each(plan(crate::smlib_sweeps::region_pieces(&pieces, &drawn)));
            };
            each(plan(whole_side_pieces(&pieces, &drawn, one_curve)))
        })
        .collect()
}

/// The pieces of the oriented region `pieces` for walls that follow whole sides: each run of
/// lines that carry on one another in a straight line one piece, and each run of free-form
/// segments of one degree that `one_curve` says are pieces of one curve marked to go in as one
/// curve ([`crate::smlib_sweeps::Piece::joins_previous`]). Each loop starts where such a run
/// starts, so no run wraps round its end. `drawn` is the region before its ends were put together.
fn whole_side_pieces(pieces: &NumberedRegion, drawn: &NumberedRegion, one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> Vec<crate::smlib_sweeps::Piece> {
    let joins = |s: &Seg2, t: &Seg2| free_form_degree(s).is_some_and(|d| free_form_degree(t) == Some(d)) && one_curve(s, t);
    let numbered = pieces.map_loops(|l| l.merged_lines(continues_straight).starting_a_run(joins));
    let mut swept = crate::smlib_sweeps::region_pieces(&numbered, drawn);
    let mut k = 0;
    for l in numbered.loops() {
        for i in 1..l.lp.segs.len() {
            if let (Some(s), Some(t)) = (l.lp.segs.get(i - 1), l.lp.segs.get(i))
                && let Some(x) = swept.get_mut(k + i)
            {
                x.joins_previous = joins(s, t);
            }
        }
        k += l.lp.segs.len();
    }
    swept
}

/// `t` carries on from `s` in the same straight line (solidcraft-math's, under its old path).
pub use solidcraft_math::numbered::continues_straight;

/// Choose the per-profile axis sign whose positive rotation follows the sketch normal.
pub fn canonical_revolve_axis(plane: &Plane, region: &Region2, axis_origin: Vec2, axis_dir: Vec2) -> Result<Vec3> {
    if !axis_origin.is_finite() || !axis_dir.is_finite() || !plane.origin.is_finite() || !plane.x.is_finite() || !plane.y.is_finite() {
        return Err(KernelError::Invalid("non-finite revolve frame".into()));
    }
    if (plane.x.len2() - 1.).abs() > 1e-8 || (plane.y.len2() - 1.).abs() > 1e-8 || plane.x.dot(plane.y).abs() > 1e-8 {
        return Err(KernelError::Invalid("revolve frame is not orthonormal".into()));
    }
    region_ok(region)?;
    let direction = axis_dir.normalized().ok_or_else(|| KernelError::Invalid("revolve axis has no direction".into()))?;
    let axis = plane.dir_to_world(direction).normalized().ok_or_else(|| KernelError::Invalid("revolve frame has no axis".into()))?;
    let origin = plane.to_world(axis_origin);
    let center = plane.to_world(region.centroid());
    let radial = center - origin - axis * (center - origin).dot(axis);
    Ok(if axis.cross(radial).dot(plane.normal()) < 0. { -axis } else { axis })
}

/// Revolve each region about the sketch axis by `angle` radians.
/// This legacy API preserves its historical sweep sign behavior.
pub fn revolve(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "revolve");
    revolve_regions(plane, regions, axis_origin, axis_dir, angle, RevolveProfile::AsDrawn)
}

/// The solid of revolution about the line through `at` along `dir` of the profile `pts`, each point
/// as (distance from the axis, height above `at` against `dir`). Nothing when no solid can be made.
pub fn revolve_about_axis(at: Vec3, dir: Vec3, pts: &[[f64; 2]]) -> Vec<Body> {
    let up = -dir;
    let Some(plane) = Plane::new(at, up.any_perp(), up) else { return Vec::new() };
    let pts: Vec<Vec2> = pts.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
    revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap_or_default()
}

/// [`revolve`] for bodies that are final (new bodies, not a boolean's tools), with each planar
/// face whole (#726): SMLib's revolution makes one face of each profile segment and of each
/// cap, so this is [`revolve`].
pub fn revolve_whole(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "revolve_whole");
    revolve_regions(plane, regions, axis_origin, axis_dir, angle, RevolveProfile::AsDrawn)
}

/// Revolve with contiguous pieces of the same circle joined before turning each profile.
pub fn revolve_joining_arcs(plane: &Plane, regions: &[Region2], axis_origin: Vec2, axis_dir: Vec2, angle: f64) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "revolve_joining_arcs");
    revolve_regions(plane, regions, axis_origin, axis_dir, angle, RevolveProfile::JoinArcs)
}

/// [`revolve`] with each run of free-form segments (conics, Béziers) that `one_curve` says are pieces of one curve
/// (a spline's spans) turned as that one curve into one face, as [`extrude_whole_sides`] sweeps them into one wall.
/// For tools whose faces must not multiply with the spans of the curves they are drawn with (#17693).
pub fn revolve_whole_sides(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "revolve_whole_sides");
    revolve_regions(plane, regions, axis_origin, axis_dir, angle, RevolveProfile::JoinFreeForm(one_curve))
}

/// [`revolve_joining_arcs`] and [`revolve_whole_sides`] at once: contiguous pieces of one circle joined, and each
/// run of free-form segments that `one_curve` says are pieces of one curve (a spline's spans) turned as that curve
/// into one face. For the Revolve feature, whose faces must not multiply with the spans of its splines (#27291), as
/// the Extrude feature's walls do not (#11687).
pub fn revolve_joining_arcs_and_curves(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "revolve_joining_arcs_and_curves");
    revolve_regions(plane, regions, axis_origin, axis_dir, angle, RevolveProfile::JoinArcsAndFreeForm(one_curve))
}

/// How near the axis (mm) a profile corner between two lines goes onto it when revolved. A sketch
/// leaves a corner 0.00001 mm off the axis line when no constraint holds it there. Revolved, that
/// corner made a cone face too thin to see, which broke STEP files and booleans (#17528). One
/// ten-thousandth of a millimetre is far below any shape someone draws on purpose.
const AXIS_SNAP: f64 = 1e-4;

/// How near the axis a point is on it once snapped: the axis edges of adjacent profiles join
/// where their ends are this near it, and an end [`cad_geom::sketch::loop_ends_onto_line`]
/// moves lands this near.
const ON_AXIS: f64 = 1e-9;

enum RevolveProfile<'a> {
    AsDrawn,
    JoinArcs,
    JoinFreeForm(&'a dyn Fn(&Seg2, &Seg2) -> bool),
    JoinArcsAndFreeForm(&'a dyn Fn(&Seg2, &Seg2) -> bool),
}

/// Each region revolved through SMLib ([`crate::smlib_sweeps::revolve`]).
fn revolve_regions(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    profile: RevolveProfile<'_>,
) -> Result<Vec<Body>> {
    let join_arcs = matches!(profile, RevolveProfile::JoinArcs | RevolveProfile::JoinArcsAndFreeForm(_));
    revolved(plane, regions, axis_origin, axis_dir, angle, profile, |x| {
        crate::smlib_sweeps::revolve(plane, &x.pieces, x.origin, x.axis, x.angle, join_arcs)
    })
}

/// One region of a revolution as the kernel turns it: its pieces (on-axis points snapped, runs
/// of one curve marked where the caller asks), turned by `angle` about the axis through `origin`
/// along `axis` (world coordinates; the angle's sign turns it toward the sketch normal).
pub(crate) struct RevolutionPlan {
    pub pieces: Vec<crate::smlib_sweeps::Piece>,
    pub origin: Vec3,
    pub axis: Vec3,
    pub angle: f64,
}

/// [`revolve`], [`revolve_whole`] and [`revolve_whole_sides`]'s revolution of `regions`, checked
/// and planned region by region (for [`revolve_joining_arcs`], the pieces before the arcs join):
/// what another kernel builds the same solids from, and what names them after.
#[cfg(feature = "backend-occt")]
pub(crate) fn revolution_plans_of(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
) -> Result<Vec<RevolutionPlan>> {
    let profile = match one_curve {
        Some(f) => RevolveProfile::JoinFreeForm(f),
        None => RevolveProfile::AsDrawn,
    };
    revolved(plane, regions, axis_origin, axis_dir, angle, profile, Ok)
}

/// The plans of [`revolution_plans_of`], each handed to `each` as soon as it is made: the
/// checks, on-axis snapping and side of the axis every revolve shares.
fn revolved<T>(
    plane: &Plane,
    regions: &[Region2],
    axis_origin: Vec2,
    axis_dir: Vec2,
    angle: f64,
    profile: RevolveProfile<'_>,
    mut each: impl FnMut(RevolutionPlan) -> Result<T>,
) -> Result<Vec<T>> {
    let angle = finite(angle, "angle")?;
    if angle.abs() < 1e-6 {
        return Err(KernelError::Invalid("revolve angle is zero".into()));
    }
    let d = axis_dir.normalized().ok_or_else(|| KernelError::Invalid("revolve axis has no direction".into()))?;
    if regions.is_empty() {
        return Err(KernelError::Invalid("no profile selected".into()));
    }
    let o = plane.to_world(axis_origin);
    let axis = plane.dir_to_world(d);
    let mut out = Vec::new();
    for r in regions {
        region_ok(r)?;
        // The profile's segments as drawn, numbered as below: whether two segments are one
        // curve is asked of these, as moving an end onto the axis leaves a span the caller's
        // curves no longer hold.
        let drawn: Vec<Seg2> = numbered::profile_loops(std::slice::from_ref(r)).flat_map(|l| l.segs.iter().copied()).collect();
        // An ellipse's or arc's end the sketch solver left a hair past the axis goes onto it
        // (tangency-labs/solidcore#3598).
        let r = &Region2 {
            outer: Loop2 { segs: cad_geom::sketch::loop_ends_onto_line(&r.outer.segs, axis_origin, d, AXIS_SNAP, ON_AXIS) },
            holes: r.holes.clone(),
        };
        // Points on the axis go exactly onto it, so the sweep does not create hair-thin faces.
        // An arc's end moves only within solver tolerance, since moving it would leave a gap
        // next to the arc. A corner between two lines moves within AXIS_SNAP (#17528).
        let curved_ends: Vec<Vec2> = std::iter::once(&r.outer)
            .chain(&r.holes)
            .flat_map(|l| &l.segs)
            .filter(|s| !matches!(s, Seg2::Line { .. }))
            .flat_map(|s| [s.start(), s.end()])
            .collect();
        let snap = |p: Vec2| {
            let along = (p - axis_origin).dot(d);
            let q = axis_origin + d * along;
            let reach = if curved_ends.iter().any(|c| c.dist(p) < 1e-9) { 1e-7 } else { AXIS_SNAP };
            if p.dist(q) < reach { q } else { p }
        };
        let snap_loop = |l: &NumberedLoop| {
            l.map_segs(|s| match *s {
                Seg2::Line { a, b } => Seg2::Line { a: snap(a), b: snap(b) },
                arc => arc,
            })
        };
        // Adjacent profiles revolved together leave the axis edge split where they met: one
        // edge again, so the builders for a profile with an edge on the axis take it (swept
        // pieces of the axis are zero-area faces that booleans fail on).
        let on_axis = |p: Vec2| d.cross(p - axis_origin).abs() < ON_AXIS;
        let axis_run = |s: &Seg2, t: &Seg2| {
            let (a, b, c) = (s.start(), s.end(), t.end());
            on_axis(a) && on_axis(b) && on_axis(c) && (b - a).dot(c - b) > 0.0
        };
        // Partial turns go toward the side the sketch normal points to (as features extrude
        // toward it).
        let given = numbered_region(r)?.map_loops(|l| snap_loop(l).merged_lines(axis_run));
        // The profile must lie on one side of the axis, once its corners are on it.
        let (mut neg, mut pos) = (false, false);
        let mut far = (0.0, r.centroid());
        // The farthest of these points on either side, to name one in the refusal.
        let (mut low, mut high) = ((0.0, axis_origin), (0.0, axis_origin));
        let across = |p: Vec2| d.cross(p - axis_origin);
        for p in given.outer.lp.polyline(1e-3) {
            let s = across(p);
            neg |= s < -1e-7;
            pos |= s > 1e-7;
            if s.abs() > far.0 {
                far = (s.abs(), p);
            }
            if s < low.0 {
                low = (s, p);
            }
            if s > high.0 {
                high = (s, p);
            }
        }
        if neg && pos {
            // How far the outline itself reaches on either side: the points above fall short of a
            // curve's farthest. The kernel measures from the plane's origin, `across` from the axis.
            let outline = Region2 { outer: given.outer.lp.clone(), holes: vec![] };
            let reach = solidcore_ops::prism::region_extent_along(&outline, Vec2::new(-d.y, d.x), 1e-9)
                .map(|(lo, hi)| (lo + across(Vec2::ZERO), hi + across(Vec2::ZERO)))
                .filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && *lo < 0.0 && *hi > 0.0);
            return Err(match reach {
                // The side it reaches less far on is the part past the axis: moving the profile
                // that far is the least that clears the axis.
                Some((lo, hi)) => {
                    let (past, near) = if -lo <= hi { (-lo, low.1) } else { (hi, high.1) };
                    KernelError::ProfileCrossesAxis { past, near: [near.x, near.y] }
                }
                None => KernelError::Invalid("the profile crosses the revolve axis".into()),
            });
        }
        // The side of the axis the profile is on: its point farthest from the axis, once its
        // corners are on it (the centroid of a sliver can lie on the other side).
        let c = plane.to_world(far.1);
        let radial = (c - o) - axis * (c - o).dot(axis);
        let angle = if axis.cross(radial).dot(plane.normal()) < 0.0 { -angle } else { angle };
        let (RevolveProfile::JoinFreeForm(one_curve) | RevolveProfile::JoinArcsAndFreeForm(one_curve)) = profile else {
            let pieces = crate::smlib_sweeps::pieces(given.oriented().loops());
            out.push(each(RevolutionPlan { pieces, origin: o, axis, angle })?);
            continue;
        };
        // Pieces of one curve: free-form segments of one degree that the caller says are one curve,
        // asked of each segment as drawn (run the way the loop now runs). Each loop starts where
        // such a run starts, so no run wraps round its end.
        let joins = |s: &Seg2, t: &Seg2| free_form_degree(s).is_some_and(|d| free_form_degree(t) == Some(d)) && one_curve(s, t);
        let as_drawn = |l: &NumberedLoop, reversed: bool| NumberedLoop {
            lp: Loop2 {
                segs: (l.lp.segs.iter().enumerate())
                    .map(|(i, s)| match (l.numbers(i), reversed) {
                        ([n], false) => drawn.get(*n).copied().unwrap_or(*s),
                        ([n], true) => drawn.get(*n).map_or(*s, |d| d.reversed()),
                        _ => *s,
                    })
                    .collect(),
            },
            from: l.from.clone(),
        };
        // Which loops orienting runs the other way ([`NumberedLoop::oriented`]).
        let reversed: Vec<bool> = std::iter::once(!given.outer.lp.is_ccw()).chain(given.holes.iter().map(|h| h.lp.is_ccw())).collect();
        let mut loops = Vec::new();
        for (l, reversed) in given.oriented().loops().zip(reversed) {
            let (mut swept, mut seen) = (l.clone(), as_drawn(l, reversed));
            if let Some(k) = seen.run_start(joins) {
                swept.rotate_left(k);
                seen.rotate_left(k);
            }
            loops.push((swept, seen));
        }
        let mut swept = crate::smlib_sweeps::pieces(loops.iter().map(|(l, _)| l));
        let mut k = 0;
        for (l, seen) in &loops {
            for i in 1..l.lp.segs.len() {
                if let (Some(s), Some(t)) = (seen.lp.segs.get(i - 1), seen.lp.segs.get(i))
                    && let Some(x) = swept.get_mut(k + i)
                {
                    x.joins_previous = joins(s, t);
                }
            }
            k += l.lp.segs.len();
        }
        out.push(each(RevolutionPlan { pieces: swept, origin: o, axis, angle })?);
    }
    Ok(out)
}

/// The construction source of the face of the box from `lo` to `hi` square to `axis` (0 x, 1 y,
/// 2 z) at its `high` end: its plane facing out of the box.
pub(crate) fn box_face_source(axis: u8, high: bool, lo: Vec3, hi: Vec3) -> crate::FaceSource {
    let sign = if high { 1. } else { -1. };
    let plane = match axis {
        0 => Plane { origin: Vec3::X * if high { hi.x } else { lo.x }, x: Vec3::Y, y: Vec3::Z * sign },
        1 => Plane { origin: Vec3::Y * if high { hi.y } else { lo.y }, x: Vec3::X, y: -Vec3::Z * sign },
        _ => Plane { origin: Vec3::Z * if high { hi.z } else { lo.z }, x: Vec3::X, y: Vec3::Y * sign },
    };
    crate::FaceSource::Box { producer: None, axis, high, plane }
}

/// Axis-aligned box between two corners.
pub fn box_solid(a: Vec3, b: Vec3) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "box_solid");
    let (lo, hi) = (a.min(b), a.max(b));
    let s = hi - lo;
    if !(s.x > 1e-6 && s.y > 1e-6 && s.z > 1e-6 && s.is_finite() && s.len() < 1e7) {
        return Err(KernelError::Invalid("box needs a positive size in x, y and z".into()));
    }
    // Within the kernel's tolerance (1e-5 mm) two opposite sides are one: no box is left.
    if s.x.min(s.y).min(s.z) <= 1e-5 {
        return Err(KernelError::Invalid("the box is too thin: each side must be longer than 0.00001 mm".into()));
    }
    let r = Region2 {
        outer: Loop2::polygon(&[Vec2::new(lo.x, lo.y), Vec2::new(hi.x, lo.y), Vec2::new(hi.x, hi.y), Vec2::new(lo.x, hi.y)]),
        holes: vec![],
    };
    let mut v = extrusion_plans(&Plane::XY, &[r], lo.z, hi.z, None, |x| {
        crate::smlib_sweeps::extrude_box(&Plane::XY, &x.pieces, x.region, x.from, x.distance)
    })?;
    let body = v.pop().ok_or_else(|| KernelError::Failed("box".into()))?;
    let sources = body.face_sources().ok_or_else(|| KernelError::Failed("box construction source".into()))?;
    let mut roles = std::collections::HashSet::new();
    let mut certified = Vec::new();
    for source in sources {
        let role = match source {
            Some(crate::FaceSource::ExtrudeCap { high, .. }) => Some((2u8, *high)),
            Some(crate::FaceSource::ExtrudeSide { segment: Seg2::Line { a, b }, .. }) if a.x == b.x && a.x == lo.x => Some((0, false)),
            Some(crate::FaceSource::ExtrudeSide { segment: Seg2::Line { a, b }, .. }) if a.x == b.x && a.x == hi.x => Some((0, true)),
            Some(crate::FaceSource::ExtrudeSide { segment: Seg2::Line { a, b }, .. }) if a.y == b.y && a.y == lo.y => Some((1, false)),
            Some(crate::FaceSource::ExtrudeSide { segment: Seg2::Line { a, b }, .. }) if a.y == b.y && a.y == hi.y => Some((1, true)),
            _ => None,
        }
        .ok_or_else(|| KernelError::Failed("box role correspondence".into()))?;
        if !roles.insert(role) {
            return Err(KernelError::Failed("duplicate box role".into()));
        }
        let (axis, high) = role;
        certified.push(Some(box_face_source(axis, high, lo, hi)));
    }
    if roles.len() != 6 {
        return Err(KernelError::Failed("box role count".into()));
    }
    Ok(body.with_face_sources(Some(std::sync::Arc::new(certified))))
}

/// The wedge of the axis-aligned box `size` from `corner`: its face at y = `size.y` spans x in
/// `top_x` and z in `top_z` (`[low, high]`, from `corner`; a span past the box flares the face),
/// built of exact planes by the kernel ([`solidcore_ops::make_wedge`]).
///
/// # Errors
/// [`KernelError::Invalid`] for a number that is not finite, a size not above zero, a span not
/// ordered, or both spans collapsed (an apex); [`KernelError::Failed`] for a body the kernel
/// could not finish.
pub fn wedge(corner: Vec3, size: Vec3, top_x: [f64; 2], top_z: [f64; 2]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "wedge");
    // A refusal is the kernel's own words, which name the routine that refused.
    let refused = |e: solidcore_ops::Error| match e {
        e @ (solidcore_ops::Error::Refused { .. } | solidcore_ops::Error::Argument) => KernelError::Invalid(e.to_string()),
        e => KernelError::Failed(format!("wedge: {e}")),
    };
    crate::guard("wedge", || {
        let made = solidcore_ops::make_wedge([corner.x, corner.y, corner.z], [size.x, size.y, size.z], top_x, top_z).map_err(refused)?;
        let (record, _) = made.to_record().map_err(refused)?;
        Body::from_record(record)
    })
}

/// Cylinder with base centre `base`, axis direction `axis`, radius and height.
pub fn cylinder(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "cylinder");
    let c = cylinder_plan(base, axis, radius, height)?;
    crate::smlib_sweeps::cylinder(&c.plane, c.radius, c.lo, c.hi, &c.region)
}

/// A cylinder as [`cylinder`] builds it: its base plane, radius, the span along the axis and the
/// circle it extrudes (its seam at an odd angle), checked.
pub(crate) struct CylinderPlan {
    pub plane: Plane,
    pub radius: f64,
    pub lo: f64,
    pub hi: f64,
    pub region: Region2,
}

/// [`cylinder`]'s checks and plan: what another kernel builds the same cylinder from, and what
/// names it after.
pub(crate) fn cylinder_plan(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<CylinderPlan> {
    let plane = Plane::from_normal(base, axis).ok_or_else(|| KernelError::Invalid("cylinder axis".into()))?;
    if !frame_ok(&plane) {
        return Err(KernelError::Invalid("extrude frame is not finite and orthonormal".into()));
    }
    let radius = finite(radius, "radius")?;
    if radius <= 1e-6 {
        return Err(KernelError::Invalid("radius must be positive".into()));
    }
    let height = finite(height, "height")?;
    let (lo, hi) = if height >= 0.0 { (0.0, height) } else { (height, 0.0) };
    if hi - lo < 1e-6 {
        return Err(KernelError::Invalid("extrude distance is zero".into()));
    }
    // The seams at an odd angle: on the frame's axes they would lie exactly where faces placed
    // on a grid cut the cylinder (along a seam edge, which booleans don't survive).
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, radius, SEAM_ANGLE), holes: vec![] };
    region_ok(&region)?;
    Ok(CylinderPlan { plane, radius, lo, hi, region })
}

/// Sphere: SMLib's own (smlib_make_sphere), each face swept from the arc (segment 0) of the half
/// disc a sphere revolves.
pub fn sphere(center: Vec3, radius: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sphere");
    let radius = finite(radius, "radius")?;
    if radius <= 1e-6 || !center.is_finite() || center.len() >= 1e7 {
        return Err(KernelError::Invalid("radius must be positive".into()));
    }
    crate::smlib_sweeps::sphere(center, radius)
}

/// Torus about the Z axis through `center`.
pub fn torus(center: Vec3, major: f64, minor: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "torus");
    let (major, minor) = (finite(major, "major radius")?, finite(minor, "minor radius")?);
    if !center.is_finite() {
        return Err(KernelError::Invalid("torus center must be finite".into()));
    }
    if !(minor > 1e-6 && major > minor) {
        return Err(KernelError::Invalid("torus needs major > minor > 0".into()));
    }
    crate::smlib_sweeps::torus(center, major, minor)
}

/// Offset every segment of a loop to its right by `d` (outward for a region's outer loop and
/// holes alike), each segment as one of the same kind (`None`: a line the offset swallows, whose
/// neighbours now meet at one point), but a weighted spline piece ([`Seg2::Rational`]) as the
/// moved lines of its chords ([`chord_points`]), so there can be more segments than the loop has.
/// Loops of arcs on one circle, and loops of lines, arcs and free curves (spline and conic pieces,
/// such as the outlines of text) where the arcs meet their neighbours tangentially are supported.
pub fn offset_loop(lp: &Loop2, d: f64) -> Result<Vec<Option<Seg2>>> {
    if d == 0.0 {
        return Ok(lp.segs.iter().copied().map(Some).collect());
    }
    let all_arcs = lp.segs.iter().all(|s| matches!(s, Seg2::Arc { .. }));
    if all_arcs {
        let moved = lp
            .segs
            .iter()
            .map(|s| match *s {
                Seg2::Arc { center, radius, start, sweep } => {
                    let r = radius + sweep.signum() * d;
                    if r > 1e-6 {
                        Ok(Seg2::Arc { center, radius: r, start, sweep })
                    } else {
                        Err(KernelError::Invalid("the taper closes the profile".into()))
                    }
                }
                _ => Err(KernelError::Failed("taper: profile loop".into())),
            })
            .collect::<Result<Vec<_>>>()?;
        return arc_corners(lp, moved).map(|arcs| arcs.into_iter().map(Some).collect());
    }
    in_either_chords(weighted(lp), |chords| offset_segments(&numbered::in_chords(lp, chords), d, None, &mut Vec::new()))
}

/// A loop's section where its walls have moved `d` (to the right), for checks of where the walls
/// are, not for building them: as [`offset_loop`], and where an arc meets a neighbour at a corner,
/// the corner goes to where the moved circle crosses the neighbour's moved line or circle, nearest
/// the old corner, and the arc is cut there. At one height a cone's wall is that circle and a
/// plane's that line, so the section is exact there; the wall between them is a conic, which is
/// why [`offset_loop`] refuses such corners for the walls themselves (#32786).
///
/// A corner the walls open out at (not one they run into) is built as the draft's `corner` mode
/// says, so the section follows it there: [`DraftCorner::Round`] puts an arc of radius `|d|` about
/// the old corner between the two pieces' moved ends, as the wall's cone about the corner does,
/// and [`DraftCorner::Tangent`] runs each moved piece on along its end tangent until the two
/// meet, as the flat faces do. [`DraftCorner::PreserveCurvature`] continues each wall as itself,
/// as above. Each piece is followed by the corner pieces after it, in the loop's order. A loop of
/// one arc (a circle) has no corner, so every mode moves it as [`offset_loop`] does.
#[cfg(test)]
pub(crate) fn section_loop(lp: &Loop2, d: f64, corner: DraftCorner) -> Result<Vec<Seg2>> {
    let all_arcs = lp.segs.iter().all(|s| matches!(s, Seg2::Arc { .. }));
    if d == 0.0 || lp.segs.len() == 1 || (all_arcs && corner == DraftCorner::PreserveCurvature) {
        return Ok(offset_loop(lp, d)?.into_iter().flatten().collect());
    }
    let mut extra = Vec::new();
    let pieces = offset_segments(&numbered::in_chords(lp, chord_points), d, Some(corner), &mut extra)?;
    let mut out = Vec::with_capacity(pieces.len() + extra.len());
    for (i, piece) in pieces.into_iter().enumerate() {
        out.extend(piece);
        out.extend(extra.iter().filter(|(after, _)| *after == i).map(|&(_, s)| s));
    }
    Ok(out)
}

/// The moved arcs of an all-arc loop made to meet again: where two arcs of different circles meet
/// at a corner (a circle and the lobes on its sides), their moved circles no longer cross at the
/// arcs' old end angles, so the corner goes to where the moved circles cross, nearest the old
/// corner, and both arcs are cut there. Arcs meeting tangentially (or on one circle) keep their
/// angles: moved along their shared normal, they still meet.
fn arc_corners(lp: &Loop2, moved: Vec<Seg2>) -> Result<Vec<Seg2>> {
    let bad = || KernelError::Failed("taper: profile loop".into());
    let closes = || KernelError::Invalid("the taper closes the profile".into());
    let n = moved.len();
    // Each arc's start and end angle once moved.
    let mut ang: Vec<(f64, f64)> = moved
        .iter()
        .map(|s| match *s {
            Seg2::Arc { start, sweep, .. } => Ok((start, start + sweep)),
            _ => Err(bad()),
        })
        .collect::<Result<_>>()?;
    for i in 0..n {
        let k = (i + n - 1) % n;
        let (Some(prev), Some(this), Some(Seg2::Arc { center: c1, radius: r1, .. }), Some(Seg2::Arc { center: c2, radius: r2, .. })) =
            (lp.segs.get(k), lp.segs.get(i), moved.get(k).copied(), moved.get(i).copied())
        else {
            return Err(bad());
        };
        let (tin, tout) = (prev.end_tangent(), this.start_tangent());
        if tin.cross(tout).abs() < 1e-6 && tin.dot(tout) > 0.0 {
            continue;
        }
        let x = circles_cross(c1, r1, c2, r2, 1e-9, this.start()).ok_or_else(|| {
            KernelError::Failed("not supported yet: a taper this steep for arcs meeting at a corner (their moved circles part)".into())
        })?;
        if let Some(a) = ang.get_mut(k) {
            a.1 = (x - c1).angle();
        }
        if let Some(a) = ang.get_mut(i) {
            a.0 = (x - c2).angle();
        }
    }
    moved
        .iter()
        .zip(&ang)
        .map(|(s, &(a0, a1))| match *s {
            Seg2::Arc { center, radius, sweep, .. } => {
                // The same turning sense, the whole-turn equivalent nearest the old sweep.
                let tau = std::f64::consts::TAU;
                let mut sw = a1 - a0;
                sw += ((sweep - sw) / tau).round() * tau;
                if sw * sweep <= 0.0 || sw.abs() < 1e-9 {
                    return Err(closes());
                }
                Ok(Seg2::Arc { center, radius, start: a0, sweep: sw })
            }
            _ => Err(bad()),
        })
        .collect()
}

/// Where the line through `p` along `tin` and the one through `q` along `tout` meet once each
/// has moved `d` to its right (`q` moved, where they run on together).
fn mitre(p: Vec2, tin: Vec2, q: Vec2, tout: Vec2, d: f64) -> Vec2 {
    let right = |t: Vec2| Vec2::new(t.y, -t.x);
    let (p0, p1) = (p + right(tin) * d, q + right(tout) * d);
    let den = tin.cross(tout);
    if den.abs() < 1e-12 { p1 } else { p0 + tin * ((p1 - p0).cross(tout) / den) }
}

/// A free curve's control polygon moved `d` to its right, from `a` to `b` (where its moved
/// neighbours meet it): each leg moves `d` to its right and each inner control point goes where
/// its two moved legs meet. For a curve that turns little against `d` this stays close to the
/// true offset, and its ends run along the curve's end tangents, so its side meets its
/// neighbours' along straight rulings.
fn offset_polygon(ctrl: &[Vec2], a: Vec2, b: Vec2, d: f64) -> Option<Vec<Vec2>> {
    let legs: Vec<Option<Vec2>> = ctrl.iter().zip(ctrl.iter().skip(1)).map(|(p, q)| (*q - *p).normalized()).collect();
    // A leg of no length takes the direction of the nearest leg after it, else before it.
    let dirs: Vec<Vec2> = (0..legs.len())
        .map(|i| legs.iter().skip(i).flatten().next().or_else(|| legs.iter().take(i).rev().flatten().next()).copied())
        .collect::<Option<_>>()?;
    let m = ctrl.len();
    let mut out = Vec::with_capacity(m);
    for (i, p) in ctrl.iter().enumerate() {
        out.push(if i == 0 {
            a
        } else if i + 1 == m {
            b
        } else {
            mitre(*p, *dirs.get(i - 1)?, *p, *dirs.get(i)?, d)
        });
    }
    out.iter().all(|p| p.is_finite()).then_some(out)
}

/// Samples a moved free curve is fitted to, and checked against.
const OFFSET_SAMPLES: usize = 16;

/// Where the point at `t` of the free curve `s` goes once moved `d` to its right (along its
/// normal there). `None` where it has no tangent.
fn true_offset(s: &Seg2, t: f64, d: f64) -> Option<Vec2> {
    let tangent = s.derivative(t).normalized()?;
    Some(s.point_at(t) + Vec2::new(tangent.y, -tangent.x) * d)
}

/// The free curve `s` moved `d` to its right, as one curve of its kind from `a` to `b` (where
/// its moved neighbours meet it; its own moved ends where it runs on into them). It is fitted to
/// the true offset between the curve's own moved ends: a cubic keeps its end tangents and takes
/// the handle lengths that fit best (least squares over [`OFFSET_SAMPLES`] points); a conic or a
/// higher Bézier moves its control polygon ([`offset_polygon`]), its middle then put on the true
/// offset. Its ends then go to `a` and `b`, along its end tangents (where moved neighbours meet
/// it), their handles kept pointing the same way. Close for a curve that turns little against
/// `d`.
fn offset_curve(s: &Seg2, a: Vec2, b: Vec2, d: f64) -> Option<Seg2> {
    let (n0, n1) = (true_offset(s, 0.0, d)?, true_offset(s, 1.0, d)?);
    let (t0, t3) = (s.start_tangent(), s.end_tangent());
    let middle = |moved: &Seg2| Some(true_offset(s, 0.5, d)? - moved.point_at(0.5));
    // The control points fitted between the natural ends.
    let mut ctrl: Vec<Vec2> = match *s {
        Seg2::Cubic { p0, p1, p2, p3 } => {
            // The moved cubic n0·(B0+B1) + n1·(B2+B3) + α·t0·B1 − β·t3·B2: linear in α, β.
            let (mut m, mut r) = ([[0.0f64; 2]; 2], [0.0f64; 2]);
            for k in 1..OFFSET_SAMPLES {
                let t = k as f64 / OFFSET_SAMPLES as f64;
                let u = 1.0 - t;
                let (b0, b1, b2, b3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                let rest = true_offset(s, t, d)? - (n0 * (b0 + b1) + n1 * (b2 + b3));
                let (c1, c2) = (t0 * b1, t3 * -b2);
                m[0][0] += c1.dot(c1);
                m[0][1] += c1.dot(c2);
                m[1][1] += c2.dot(c2);
                r[0] += c1.dot(rest);
                r[1] += c2.dot(rest);
            }
            let det = m[0][0] * m[1][1] - m[0][1] * m[0][1];
            let (alpha, beta) = if det.abs() > 1e-12 * (m[0][0] * m[1][1]).max(1e-30) {
                ((r[0] * m[1][1] - r[1] * m[0][1]) / det, (m[0][0] * r[1] - m[0][1] * r[0]) / det)
            } else {
                (f64::NAN, f64::NAN)
            };
            if alpha.is_finite() && beta.is_finite() && alpha > 0.0 && beta > 0.0 {
                vec![n0, n0 + t0 * alpha, n1 - t3 * beta, n1]
            } else {
                // Handles that would turn back: the moved control polygon, its middle on the offset.
                let mut q = offset_polygon(&[p0, p1, p2, p3], n0, n1, d)?;
                let [q0, q1, q2, q3] = q[..] else { return None };
                let shift = middle(&Seg2::Cubic { p0: q0, p1: q1, p2: q2, p3: q3 })? * (8.0 / 6.0);
                for point in q.iter_mut().take(3).skip(1) {
                    *point += shift;
                }
                q
            }
        }
        Seg2::Conic { a: c0, apex, b: c1, w } => {
            let mut q = offset_polygon(&[c0, apex, c1], n0, n1, d)?;
            let [q0, qa, q1] = q[..] else { return None };
            // The middle is (a + 2w·apex + b) / (2 + 2w).
            let shift = middle(&Seg2::Conic { a: q0, apex: qa, b: q1, w })? * ((2.0 + 2.0 * w) / (2.0 * w));
            if let Some(apex) = q.get_mut(1) {
                *apex += shift;
            }
            q
        }
        Seg2::Bezier { n, p } => {
            let k = (n as usize).clamp(1, solidcore_record::MAX_BEZIER_DEGREE);
            let mut q = offset_polygon(p.get(..=k)?, n0, n1, d)?;
            let mut all = p;
            for (dst, src) in all.iter_mut().zip(&q) {
                *dst = *src;
            }
            // The middle weighs the inner points by binomials summing to 2^k − 2.
            let shift = middle(&Seg2::Bezier { n, p: all })? * (2f64.det_powi(k as i32) / (2f64.det_powi(k as i32) - 2.0));
            for point in q.iter_mut().take(k).skip(1) {
                *point += shift;
            }
            q
        }
        // A rational piece is offset in chords ([`offset_loop`]): one curve with its weights has no
        // bound on how far it strays.
        Seg2::Line { .. } | Seg2::Arc { .. } | Seg2::Rational { .. } => return None,
    };
    // The ends to where the neighbours meet; a handle the move would turn round goes with it.
    let last = ctrl.len().checked_sub(1)?;
    if last < 2 {
        return None;
    }
    let (ea, eb) = (a - n0, b - n1);
    if let Some(h) = ctrl.get_mut(1)
        && (*h - a).dot(t0) <= 0.0
    {
        *h += ea;
    }
    if let Some(h) = ctrl.get_mut(last - 1)
        && (b - *h).dot(t3) <= 0.0
    {
        *h += eb;
    }
    if let Some(first) = ctrl.first_mut() {
        *first = a;
    }
    if let Some(end) = ctrl.last_mut() {
        *end = b;
    }
    Some(match (*s, &ctrl[..]) {
        (Seg2::Cubic { .. }, &[p0, p1, p2, p3]) => Seg2::Cubic { p0, p1, p2, p3 },
        (Seg2::Conic { w, .. }, &[a, apex, b]) => Seg2::Conic { a, apex, b, w },
        (Seg2::Bezier { n, p }, q) => {
            let mut all = p;
            for (dst, src) in all.iter_mut().zip(q) {
                *dst = *src;
            }
            Seg2::Bezier { n, p: all }
        }
        _ => return None,
    })
}

/// [`offset_loop`] for a loop of lines, arcs and free curves. Each arc keeps its centre and
/// angles and its radius moves by `d` (so its side stays an exact cone), each line moves `d` to
/// its right, and each free curve moves its control polygon ([`offset_polygon`]). Where two
/// moved segments part (a corner the offset goes round) they are carried on along their end
/// tangents to where they meet; where they run into each other (a corner the offset goes into)
/// both are cut where they cross. A line shorter than the offset can turn around between its
/// moved neighbours (the flat tip of a letter's stroke): it goes, and its neighbours meet. An arc
/// has to meet its neighbours tangentially: at a corner its side would meet the next one along a
/// conic, not a straight ruling.
///
/// `section` is `None` for the walls ([`offset_loop`]); for a section ([`section_loop`]) it is the
/// draft's corner mode, and a corner the walls open out at gets that mode's corner pieces, pushed
/// to `extra` with the index of the piece they follow.
fn offset_segments(lp: &Loop2, d: f64, section: Option<DraftCorner>, extra: &mut Vec<(usize, Seg2)>) -> Result<Vec<Option<Seg2>>> {
    let arc_corners = section.is_some();
    let closes = || KernelError::Invalid("the taper closes the profile".into());
    let at_corner = || KernelError::Failed("not supported yet: tapered profiles where an arc meets another edge at a corner".into());
    let bad = || KernelError::Failed("taper: profile loop".into());
    let right = |t: Vec2| Vec2::new(t.y, -t.x);
    let n = lp.segs.len();
    let moved: Vec<Option<Seg2>> = lp
        .segs
        .iter()
        .map(|s| match *s {
            Seg2::Arc { center, radius, start, sweep } => {
                let r = radius + sweep.signum() * d;
                if r > 1e-6 { Ok(Some(Seg2::Arc { center, radius: r, start, sweep })) } else { Err(closes()) }
            }
            _ => Ok(None),
        })
        .collect::<Result<_>>()?;
    let mut gone = vec![false; n];
    // Each round takes away at least one line, or ends.
    let pieces = loop {
        let kept: Vec<usize> = (0..n).filter(|&i| !gone.get(i).copied().unwrap_or(true)).collect();
        if kept.len() < 2 {
            return Err(closes());
        }
        // Corner pieces are worked out again for this round's kept segments: a round that takes
        // a line away leaves the earlier round's pieces describing corners that changed.
        extra.clear();
        // Where each kept segment starts and ends once moved, and the corners where two moved
        // segments run into each other (the one before, the one after).
        let (mut starts, mut ends) = (vec![Vec2::ZERO; n], vec![Vec2::ZERO; n]);
        let mut into: Vec<(usize, usize)> = Vec::new();
        for (j, &i) in kept.iter().enumerate() {
            let Some(&k) = kept.get((j + kept.len() - 1) % kept.len()) else { return Err(bad()) };
            let (Some(prev), Some(s), Some(prev_moved), Some(this_moved)) = (lp.segs.get(k), lp.segs.get(i), moved.get(k), moved.get(i)) else {
                return Err(bad());
            };
            let (tin, tout) = (prev.end_tangent(), s.start_tangent());
            let adjacent = (k + 1) % n == i;
            let turn = tin.cross(tout);
            let tangent = adjacent && turn.abs() < 1e-6 && tin.dot(tout) > 0.0;
            let (end, start) = match (prev_moved, this_moved) {
                (Some(a), _) if tangent => (a.end(), a.end()),
                (None, Some(b)) if tangent => (b.start(), b.start()),
                // Two sides running back towards each other across a gone tip: the stroke is
                // thinner than the taper.
                (None, None) if !adjacent && turn.abs() < 1e-9 => return Err(closes()),
                // Running on smoothly (the pieces of one curve): both move to the same point.
                // (The tangents' crossing is ill-conditioned there.)
                (None, None) if tangent => {
                    let m = s.start() + right(tout) * d;
                    (m, m)
                }
                (None, None) if turn * d < 0.0 => {
                    into.push((k, i));
                    (prev.end() + right(tin) * d, s.start() + right(tout) * d)
                }
                // A corner the walls open out at, built round or with flat faces: each piece
                // keeps its own moved end, and the corner pieces join them.
                _ if adjacent && turn * d > 0.0 && matches!(section, Some(DraftCorner::Round | DraftCorner::Tangent)) => {
                    let c = opening_corner(prev.end(), tin, s.start(), tout, d, section == Some(DraftCorner::Round));
                    extra.extend(c.pieces.into_iter().flatten().map(|p| (k, p)));
                    (c.end, c.start)
                }
                (None, None) => {
                    let m = mitre(prev.end(), tin, s.start(), tout, d);
                    (m, m)
                }
                _ if arc_corners => {
                    let m = moved_corner(prev, prev_moved.as_ref(), s, this_moved.as_ref(), s.start(), d).ok_or_else(at_corner)?;
                    (m, m)
                }
                _ => return Err(at_corner()),
            };
            if let (Some(e), Some(st)) = (ends.get_mut(k), starts.get_mut(i)) {
                (*e, *st) = (end, start);
            }
        }
        let mut pieces: Vec<Option<Seg2>> = vec![None; n];
        for &i in &kept {
            let (Some(s), Some(m), Some(&a), Some(&b)) = (lp.segs.get(i), moved.get(i), starts.get(i), ends.get(i)) else { return Err(bad()) };
            let piece = match (m, *s) {
                (Some(arc), _) => {
                    if arc.start().dist(a) <= 1e-6 && arc.end().dist(b) <= 1e-6 {
                        *arc
                    } else if arc_corners {
                        arc_between(arc, a, b).ok_or_else(at_corner)?
                    } else {
                        return Err(at_corner());
                    }
                }
                (None, Seg2::Line { .. }) => Seg2::Line { a, b },
                (None, Seg2::Arc { .. }) => return Err(bad()),
                (None, curve) => offset_curve(&curve, a, b, d).ok_or_else(closes)?,
            };
            if let Some(slot) = pieces.get_mut(i) {
                *slot = Some(piece);
            }
        }
        // Cut the two pieces at each corner the offset goes into where they cross; pieces that
        // don't cross meet where their end tangents do.
        for &(k, i) in &into {
            let (Some(Some(p)), Some(Some(q))) = (pieces.get(k).copied(), pieces.get(i).copied()) else { return Err(bad()) };
            let (p, q) = match meet(&p, &q) {
                Some((tp, tq, x)) => (with_end(&p.split_at(tp).0, x), with_start(&q.split_at(tq).1, x)),
                None => {
                    let x = mitre(p.end(), p.end_tangent(), q.start(), q.start_tangent(), 0.0);
                    (with_end(&p, x), with_start(&q, x))
                }
            };
            if let Some(a) = pieces.get_mut(k) {
                *a = Some(p);
            }
            if let Some(b) = pieces.get_mut(i) {
                *b = Some(q);
            }
        }
        let mut more = false;
        for &i in &kept {
            // A line that turned around has been swallowed by its neighbours.
            if let (Some(Seg2::Line { a: s0, b: s1 }), Some(Some(Seg2::Line { a, b }))) = (lp.segs.get(i), pieces.get(i))
                && (*b - *a).dot(*s1 - *s0) <= 0.0
                && let Some(g) = gone.get_mut(i)
            {
                *g = true;
                more = true;
            }
        }
        if !more {
            break pieces;
        }
    };
    let out = Loop2 { segs: pieces.iter().flatten().copied().collect() };
    if out.signed_area().signum() != lp.signed_area().signum() || out.signed_area().abs() < 1e-9 {
        return Err(closes());
    }
    Ok(pieces)
}

/// Where the end of `p` crosses the start of `q`, nearest the corner between them: the
/// parameters on each and the point. On polylines of a few dozen points each, the point taken
/// on a line where one is, else half way between the two crossing pieces.
///
/// Its limit: curves are sampled at [`MEET_SAMPLES`] points, so two that cross twice within one
/// sample span (a tight curve against its neighbour) can be missed. The corner then gets the
/// mitre of the end tangents instead.
fn meet(p: &Seg2, q: &Seg2) -> Option<(f64, f64, Vec2)> {
    const SAMPLES: usize = MEET_SAMPLES;
    let samples = |s: &Seg2| -> Vec<(f64, Vec2)> {
        let n = if matches!(s, Seg2::Line { .. }) { 1 } else { SAMPLES };
        (0..=n).map(|k| k as f64 / n as f64).map(|t| (t, s.point_at(t))).collect()
    };
    let (sp, sq) = (samples(p), samples(q));
    let mut best: Option<(f64, f64)> = None;
    for (a, b) in sp.iter().zip(sp.iter().skip(1)) {
        for (c, e) in sq.iter().zip(sq.iter().skip(1)) {
            let (r, s) = (b.1 - a.1, e.1 - c.1);
            let den = r.cross(s);
            if den.abs() < 1e-15 {
                continue;
            }
            let (u, v) = ((c.1 - a.1).cross(s) / den, (c.1 - a.1).cross(r) / den);
            if !((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)) {
                continue;
            }
            let (tp, tq) = (a.0 + (b.0 - a.0) * u, c.0 + (e.0 - c.0) * v);
            // Nearest the corner: little of `p` left behind its crossing, little of `q` before.
            if best.is_none_or(|(bp, bq)| (1.0 - tp) + tq < (1.0 - bp) + bq) {
                best = Some((tp, tq));
            }
        }
    }
    let (tp, tq) = best?;
    // Not at an end: a piece cut to nothing has no length left to rule.
    if tp <= 1e-9 || tq >= 1.0 - 1e-9 {
        return None;
    }
    // On a line where one meets it, so a line stays on its line (its side stays flat).
    let x = match (p, q) {
        (Seg2::Line { .. }, _) => p.point_at(tp),
        (_, Seg2::Line { .. }) => q.point_at(tq),
        _ => (p.point_at(tp) + q.point_at(tq)) * 0.5,
    };
    Some((tp, tq, x))
}

/// `s` ending at `x` (its last control point moved there).
fn with_end(s: &Seg2, x: Vec2) -> Seg2 {
    match *s {
        Seg2::Line { a, .. } => Seg2::Line { a, b: x },
        Seg2::Cubic { p0, p1, p2, .. } => Seg2::Cubic { p0, p1, p2, p3: x },
        Seg2::Conic { a, apex, w, .. } => Seg2::Conic { a, apex, b: x, w },
        Seg2::Bezier { n, p } => {
            let mut q = p;
            if let Some(last) = q.get_mut((n as usize).clamp(1, solidcore_record::MAX_BEZIER_DEGREE)) {
                *last = x;
            }
            Seg2::Bezier { n, p: q }
        }
        Seg2::Rational { n, p, w } => {
            let mut q = p;
            if let Some(last) = q.get_mut((n as usize).clamp(1, solidcore_record::MAX_BEZIER_DEGREE)) {
                *last = x;
            }
            Seg2::Rational { n, p: q, w }
        }
        Seg2::Arc { .. } => *s,
    }
}

/// `s` starting at `x` (its first control point moved there).
fn with_start(s: &Seg2, x: Vec2) -> Seg2 {
    match *s {
        Seg2::Line { b, .. } => Seg2::Line { a: x, b },
        Seg2::Cubic { p1, p2, p3, .. } => Seg2::Cubic { p0: x, p1, p2, p3 },
        Seg2::Conic { apex, b, w, .. } => Seg2::Conic { a: x, apex, b, w },
        Seg2::Bezier { n, p } => {
            let mut q = p;
            if let Some(first) = q.first_mut() {
                *first = x;
            }
            Seg2::Bezier { n, p: q }
        }
        Seg2::Rational { n, p, w } => {
            let mut q = p;
            if let Some(first) = q.first_mut() {
                *first = x;
            }
            Seg2::Rational { n, p: q, w }
        }
        Seg2::Arc { .. } => *s,
    }
}

/// Points a free curve is sampled at by [`meet`].
const MEET_SAMPLES: usize = 48;

/// `region` extruded `length` along `dir_sign` × the plane's normal with its sides sloping by
/// `taper` (radians), sharp corners closed as `corner` says: [`extrude_tapered_between`] from 0.
pub fn extrude_tapered(plane: &Plane, region: &Region2, length: f64, dir_sign: f64, taper: f64, corner: DraftCorner) -> Result<Body> {
    extrude_tapered_between(plane, region, 0.0, length, 0.0, dir_sign, taper, corner)
}

/// One region extruded with a taper angle (radians; positive grows the profile), its sharp
/// corners closed by `corner` ([`crate::draft_corners`] says what each rule gives at each corner),
/// from `from` to `to` along `dir_sign` × the plane normal, the region
/// being the section at 0: its sides run on through it, so `from` below 0 starts the solid
/// that far before the profile (into a face the profile lies on), at the profile shrunk or
/// grown by the taper. With a `foot` (a height, less than `to - from`), the sides stand
/// straight for that height above `from` and only then slope, up to the same top: a face the
/// solid stands on can then be pushed into the body it joins, as a prism's can.
#[allow(clippy::too_many_arguments)]
pub fn extrude_tapered_between(
    plane: &Plane,
    region: &Region2,
    from: f64,
    to: f64,
    foot: f64,
    dir_sign: f64,
    taper: f64,
    corner: DraftCorner,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "extrude_tapered_between");
    let (from, to, foot, taper) = (finite(from, "start")?, finite(to, "distance")?, finite(foot, "foot")?, finite(taper, "taper")?);
    if to - from <= 1e-6 {
        return Err(KernelError::Invalid("extrude distance is zero".into()));
    }
    if !(0.0..(to - from) * 0.5).contains(&foot) {
        return Err(KernelError::Invalid(format!("taper foot = {foot}")));
    }
    if taper.abs() >= std::f64::consts::FRAC_PI_2 - 1e-3 {
        return Err(KernelError::Invalid("taper must be between −90° and 90°".into()));
    }
    region_ok(region)?;
    in_either_chords(region.loops().any(weighted), |chords| {
        smlib_tapered(plane, region, &oriented_to_taper(region, chords)?, from, to, foot, dir_sign.signum(), taper, corner)
    })
}

/// [`extrude_tapered_between`] through SMLib's draft extrusion, its section at `from` the
/// profile offset by the taper, after any straight foot. `joined` is `region` as it is drafted
/// ([`oriented_to_taper`]). SMLib's draft extrusion takes one loop:
/// a region with holes is its outer loop drafted, less each hole drafted the other way (every
/// wall leaning by the taper on the material's side). A hole that meets the outer wall, meets
/// another hole, or pinches shut partway up is still cut away: the solid is whatever remains
/// (#33460). A loop the offset closes at the start is refused, and so is a cut that leaves
/// nothing.
#[allow(clippy::too_many_arguments)]
fn smlib_tapered(
    plane: &Plane,
    region: &Region2,
    joined: &NumberedRegion,
    from: f64,
    to: f64,
    foot: f64,
    sign: f64,
    taper: f64,
    corner: DraftCorner,
) -> Result<Body> {
    if taper == 0.0 {
        // Straight walls, for the side of a two-sided extrusion that has no taper.
        let pieces = crate::smlib_sweeps::pieces(joined.loops());
        return crate::smlib_sweeps::extrude(plane, &pieces, Some(&joined.region()), from * sign, to - from, sign, None);
    }
    // A loop's section `at` along the extrusion: counter-clockwise, grown by `taper` (a hole's
    // the other way, as the wall of the material round it leans).
    let section = |l: &NumberedLoop, at: f64, taper: f64| -> Result<NumberedLoop> {
        let ccw = l.oriented(false);
        if at == 0.0 {
            return Ok(ccw);
        }
        let segs: Option<Vec<Seg2>> = offset_loop(&ccw.lp, at * taper.det_tan())?.into_iter().collect();
        let segs = segs.ok_or_else(|| crate::smlib_sweeps::refuse("draft extrusion that starts before its profile where the taper closes a side"))?;
        Ok(NumberedLoop { lp: Loop2 { segs }, from: ccw.from })
    };
    let outer = section(&joined.outer, from, taper)?;
    let draft = crate::smlib_sweeps::Draft { taper, foot, corner };
    if joined.holes.is_empty() {
        return crate::smlib_sweeps::extrude(plane, &crate::smlib_sweeps::pieces([&outer]), Some(region), from * sign, to - from, sign, Some(draft));
    }
    let holes: Vec<NumberedLoop> = joined.holes.iter().map(|h| section(h, from, -taper)).collect::<Result<_>>()?;
    let all: Vec<NumberedLoop> = std::iter::once(outer.clone()).chain(holes.iter().map(|h| h.oriented(true))).collect();
    crate::smlib_sweeps::extrude_drafted_with_holes(
        plane,
        &crate::smlib_sweeps::pieces([&outer]),
        &holes.iter().map(|h| crate::smlib_sweeps::pieces([h])).collect::<Vec<_>>(),
        &crate::smlib_sweeps::pieces(all.iter()),
        from * sign,
        to - from,
        sign,
        draft,
    )
}

/// A planar region on `plane` as the schema 4 record of one face (an open sheet): the plane's
/// own axes as its parameters (its natural normal the sketch's), the outer loop
/// counter-clockwise and the holes clockwise, each sketch segment one edge of its exact record
/// curve ([`crate::point_path::sketch_record_curve`]) with its exact pcurve on the plane. The record
/// equivalent of a profile face: SMLib takes it with `Brep::from_record`.
pub fn planar_face_record(plane: &Plane, r: &Region2) -> Result<solidcore_record::brep::Brep> {
    use solidcore_ops::pcurve;
    use solidcore_record::brep::{self as rec};
    if !frame_ok(plane) {
        return Err(KernelError::Invalid("the face's plane is not finite and orthonormal".into()));
    }
    region_ok(r)?;
    let region = oriented(r)?;
    let tolerance = 1e-7;
    let d = |v: Vec3| [v.x, v.y, v.z];
    let surface = rec::Surface::Plane { origin: d(plane.origin), u_axis: d(plane.x), v_axis: d(plane.y) };
    let bad = |what: &str| KernelError::Invalid(format!("profile {what}"));
    // Edges and vertices numbered as the face's loops first meet them.
    let mut edges: Vec<rec::Edge> = Vec::new();
    let mut vertices: Vec<rec::Vertex> = Vec::new();
    let mut loops: Vec<Vec<u32>> = Vec::new();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for (li, l) in region.loops().enumerate() {
        let segs = &l.lp.segs;
        let first = u32::try_from(vertices.len()).map_err(|_| bad("size"))?;
        let mut ids = Vec::with_capacity(segs.len());
        for (k, s) in segs.iter().enumerate() {
            let (curve, interval) = crate::point_path::sketch_record_curve(plane, s).ok_or_else(|| bad("curve"))?;
            let start = u32::try_from(vertices.len()).map_err(|_| bad("size"))?;
            vertices.push(rec::Vertex { point: d(plane.to_world(s.start())), tolerance });
            let end = if k + 1 == segs.len() { first } else { start + 1 };
            let e = u32::try_from(edges.len()).map_err(|_| bad("size"))?;
            let (li, k) = (u32::try_from(li).map_err(|_| bad("size"))?, u32::try_from(k).map_err(|_| bad("size"))?);
            edges.push(rec::Edge {
                nurbs: None,
                curve,
                interval,
                vertices: [start, end],
                tolerance,
                uses: vec![rec::EdgeUseRef { face: 0, r#loop: li, position: k, upper: false }],
            });
            ids.push(e);
            for q in s.polyline(tolerance) {
                for (i, x) in [q.x, q.y].into_iter().enumerate() {
                    if let (Some(a), Some(b)) = (lo.get_mut(i), hi.get_mut(i)) {
                        *a = a.min(x);
                        *b = b.max(x);
                    }
                }
            }
        }
        loops.push(ids);
    }
    let uses: Vec<Vec<pcurve::EdgeUse<'_>>> = loops
        .iter()
        .map(|ids| {
            ids.iter()
                .filter_map(|&e| {
                    let edge = edges.get(e as usize)?;
                    Some(pcurve::EdgeUse { edge: e, curve: edge.parameters(), interval: edge.interval, forward: true, tolerance, given: None })
                })
                .collect()
        })
        .collect();
    let pcurves = pcurve::pcurves(&surface, &uses, tolerance).map_err(|e| KernelError::Failed(format!("profile pcurves: {e}")))?;
    let face_loops = loops
        .iter()
        .zip(pcurves)
        .map(|(ids, pcs)| rec::Loop::Edges {
            edges: ids.iter().zip(pcs).map(|(&edge, pcurve)| rec::OrientedEdge { edge, forward: true, pcurve: pcurve.into() }).collect(),
        })
        .collect();
    let pad = tolerance * 10.0;
    let brep = rec::Brep {
        version: rec::VERSION,
        tolerance,
        regions: vec![rec::Region { shells: vec![0], void: false }],
        shells: vec![rec::Shell::Faces { faces: vec![rec::OrientedFace { face: 0, forward: true }], wires: vec![] }],
        faces: vec![rec::Face { nurbs: None, surface, domain: [[lo[0] - pad, hi[0] + pad], [lo[1] - pad, hi[1] + pad]], loops: face_loops }],
        edges,
        vertices,
    };
    solidcore_ops::record_check::validate(&brep).map_err(|e| KernelError::Failed(format!("profile face: {e}")))?;
    Ok(brep)
}

/// Ruled loft through two or more planar sections (outer loops only). The sections and the
/// same sections in reverse order give the same body.
///
/// Between paired vertices, for exactly two sections (`smlib_sweeps::loft` skins three at degree 2
/// and four or more at degree 3), the rule is: each wall is skinned through the two sections
/// (degree 1 across them, so a point at height `z` lies on the segment between the paired
/// points), and each pair of matched spans runs on its own parameter. A line's parameter is linear in its length,
/// an arc's is its rational Bezier parameter (not its angle or its arc length), and a span's
/// point at parameter `t` is paired with the other span's point at `t`. An arc is one rational
/// quadratic span below 91 degrees, two from 91 up to (not including) 181, three from 181 to 271
/// and four beyond, as NLib's conic count makes it (`conic_data` in
/// `solidcore/crates/solidcore/src/nurbs/crv_basic.rs`, the Piegl & Tiller quarter-turn bound), so
/// a 90.5 degree arc is one span and a 200 degree arc is three. Where an arc has two spans the
/// knot between them is a point of the wall, so a rectangle lofted to a circle has its x-sides'
/// middles at the circle's 0 and 180 degree points (pinned by
/// `loft_rectangle_to_circle_pairs_each_span_on_its_own_parameter`, #19478).
///
/// Here every segment is a curve of its own. [`loft_regions_joined`] and
/// [`loft_with_rails_joined`] take which segments come from one drawn curve, as the app gives
/// them: each such run is one curve for the skin (#22319, #17014).
pub fn loft(sections: &[(Plane, Loop2)]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft");
    loft_with_rails(sections, &[], RailFit::Scale)
}

/// Which segments of a loft's sections come from the same drawn sketch curve as the segment
/// before them in their loop (#17014): one flag per profile segment, section after section in
/// the order given and in each the outline's segments, then each hole's, as given. `None`: every
/// segment a curve of its own, as designs saved before them build.
pub type LoftJoins<'a> = Option<&'a [bool]>;

/// [`loft`] following 1…16 guide rails (polylines from the first section to the last,
/// through every section's curve; see [`crate::loft_rails`]), `fit` saying how they reshape the
type LoftPieces = Vec<(Plane, Vec<crate::smlib_sweeps::Piece>)>;

/// A loft's sections as the kernel lofts them: whether they run reversed, numbered, matched
/// into loops, and the index of the section given first.
#[allow(clippy::type_complexity)]
fn loft_start(sections: &[(Plane, Loop2)], joins: LoftJoins, pins: Pins) -> Result<(bool, Vec<(Plane, NumberedLoop)>, Matched, usize)> {
    let reversed = loft_reversed(sections)?;
    let numbered = sections.iter().map(|(p, _)| *p).zip(numbered::number_loops(sections.iter().map(|(_, l)| l))).collect::<Vec<_>>();
    let loops = loft_numbered_runs(&numbered, reversed, false, joins, pins)?;
    let first = if reversed { loops.len().saturating_sub(1) } else { 0 };
    Ok((reversed, numbered, loops, first))
}

/// The matched loops as the skin's pieces, each joining the one before it where the loop's run of
/// one curve goes on.
fn loft_pieces_of(loops: &Matched) -> LoftPieces {
    loops.iter().map(|(p, l, joins)| (*p, joined_pieces(l, joins))).collect()
}

/// The pieces of `l`, each joining the one before where `joins` says.
fn joined_pieces(l: &NumberedLoop, joins: &[bool]) -> Vec<crate::smlib_sweeps::Piece> {
    crate::smlib_sweeps::pieces([l])
        .into_iter()
        .zip(joins.iter().copied().chain(std::iter::repeat(false)))
        .map(|(x, j)| crate::smlib_sweeps::Piece { joins_previous: j, ..x })
        .collect()
}

/// [`loft`]'s sections as its skin takes them, and the index of the section given first: what
/// another kernel lofts, and what names it after.
pub(crate) fn loft_plan(sections: &[(Plane, Loop2)]) -> Result<(LoftPieces, usize)> {
    loft_plan_by(sections, None, Pins::default())
}

/// [`loft_plan`] with the sections' `joins`: the pieces of one drawn curve flagged as such.
pub(crate) fn loft_plan_joined(sections: &[(Plane, Loop2)], joins: LoftJoins) -> Result<(LoftPieces, usize)> {
    loft_plan_by(sections, joins, Pins::default())
}

/// [`loft_plan`] with the sections' `joins`, matched with `pins`.
fn loft_plan_by(sections: &[(Plane, Loop2)], joins: LoftJoins, pins: Pins) -> Result<(LoftPieces, usize)> {
    let (reversed, numbered, loops, first) = loft_start(sections, joins, pins)?;
    let mut pieces = loft_pieces_of(&loops);
    // The smlib wrapper's `MAX_CURVES` bounds the curves in all its sections (and stations): matching
    // can give each section more segments than the largest has, so past that bound the sections
    // are re-split instead, to no more than the largest has.
    if pieces.iter().map(|(_, p)| p.len()).sum::<usize>() > solidcraft_smlib::sweeps::MAX_CURVES {
        pieces = loft_pieces_of(&loft_numbered_runs(&numbered, reversed, true, joins, pins)?);
    }
    Ok((pieces, first))
}

/// sections between. Without rails, the plain loft.
pub fn loft_with_rails(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    loft_with_rails_by(sections, None, rails, fit, &LoftShape::default())
}

/// [`loft_with_rails`] where the pieces of one drawn curve are one curve for the loft (#17014):
/// `joins` as [`LoftJoins`] says. Without rails, each run of one curve that the sections' matching
/// keeps (`solidcore_ops::sweep::match_loft_section_runs`) is skinned as one curve, so points pair
/// by that curve's own parameter and the walls are as smooth as the sections; with one or two
/// guide rails, the stations are made from those runs too, and along three or more rails
/// solidcore's railed skin takes those runs (#25084).
pub fn loft_with_rails_joined(sections: &[(Plane, Loop2)], joins: &[bool], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    loft_with_rails_by(sections, Some(joins), rails, fit, &LoftShape::default())
}

/// [`loft_with_rails_joined`] with its shape control (#16528): `shape`'s connectors pair across
/// the sections, and its ends leave as it says (an end angle or strength refused with rails;
/// ends above g0 taken along rails, #7830). With one or two rails, each rail's point
/// on a section pairs with its point on the next: the rails turn the pairing of smooth sections
/// without cutting any.
pub fn loft_with_rails_shaped(sections: &[(Plane, Loop2)], joins: &[bool], rails: &[Vec<Vec3>], fit: RailFit, shape: &LoftShape) -> Result<Body> {
    loft_with_rails_by(sections, Some(joins), rails, fit, shape)
}

/// The refusal of shape control on a loft whose sections' pieces each go as a curve of their own:
/// the matching that takes connectors is the one of the runs of one curve.
fn refuse_shape_unjoined(joins: LoftJoins, shape: &LoftShape) -> Result<()> {
    if joins.is_none() && !shape.is_plain() {
        return Err(KernelError::Invalid("a loft's connectors and end angles need its sections' runs of one curve".into()));
    }
    Ok(())
}

/// How solidcore skins a loft of `shape`: how its sections are spaced, and whether each full circle
/// is lined up with the circle before.
fn skin_options(shape: &LoftShape) -> solidcore_ops::sweep::LoftOptions {
    solidcore_ops::sweep::LoftOptions {
        align_circle_seams: shape.align_circle_seams,
        homogeneous_spacing: shape.homogeneous_spacing,
        ..Default::default()
    }
}

fn loft_with_rails_by(sections: &[(Plane, Loop2)], joins: LoftJoins, rails: &[Vec<Vec3>], fit: RailFit, shape: &LoftShape) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_with_rails");
    refuse_shape_unjoined(joins, shape)?;
    if rails.is_empty() {
        let pins = Pins { connectors: &shape.connectors, guides: &[] };
        let (pieces, first) = if joins.is_some() { loft_plan_by(sections, joins, pins)? } else { loft_plan(sections)? };
        // The loft is built from the section given last when its first section is not the first
        // given ([`loft_reversed`]): its ends turn round with it.
        return if joins.is_some() {
            let (leaves, ends) = loft_shape::solid_ends(shape, first != 0)?;
            crate::smlib_sweeps::loft_joined(&pieces, first, leaves, ends, !shape.connectors.is_empty(), skin_options(shape))
        } else {
            crate::smlib_sweeps::loft(&pieces, first)
        };
    }
    loft_shape::refuse_angle_with_rails(shape, rails.len())?;
    if rails.len() > 2 {
        if !shape.connectors.is_empty() {
            return Err(loft_shape::refuse_many_rails());
        }
        // Along three or more rails too, each run of one curve goes to solidcore's railed skin as
        // one curve (#25084); ends above g0 leave square as along one or two (#7830).
        let (_, _, loops, first) = loft_start(sections, joins, Pins::default())?;
        let ends = loft_shape::ends(shape, first != 0)?;
        return crate::smlib_sweeps::loft_many_rails(&loft_pieces_of(&loops), first, rails, fit, joins.is_some(), ends, shape.homogeneous_spacing);
    }
    // Where each rail meets each section as given, for the matching: the rails turn the pairing of
    // smooth sections (#16528). A rail that misses a section is refused where the stations are
    // made, with the message it always had.
    let guides = if joins.is_some() { rail_guides(sections, rails) } else { Vec::new() };
    let pins = Pins { connectors: &shape.connectors, guides: &guides };
    let (reversed, numbered, loops, first) = loft_start(sections, joins, pins)?;
    let runs = joins.is_some();
    let mut pieces = loft_pieces_of(&loops);
    let mut all = crate::smlib_sweeps::rail_curves(&pieces, reversed, rails, fit, runs, shape.homogeneous_spacing)?;
    if all.curves.iter().map(Vec::len).sum::<usize>() > solidcraft_smlib::sweeps::MAX_CURVES {
        pieces = loft_pieces_of(&loft_numbered_runs(&numbered, reversed, true, joins, pins)?);
        all = crate::smlib_sweeps::rail_curves(&pieces, reversed, rails, fit, runs, shape.homogeneous_spacing)?;
    }
    // Ends above g0 leave their sections square (or along the walls' draft), as without rails:
    // solidcore conditions them on the skin through the sections and the rails' stations, so
    // the loft follows the rails from the first station in (#7830).
    let ends = loft_shape::ends(shape, first != 0)?;
    crate::smlib_sweeps::loft_curves(&pieces, first, &all, !shape.connectors.is_empty(), ends, shape.homogeneous_spacing)
}

/// The end frames of the loft [`loft_with_rails_shaped`] builds through `sections` without rails
/// ([`crate::loft_end_frames`]): planned and skinned through the same curves, the frames turned
/// back into the order the sections are given.
pub fn loft_end_frames(sections: &[(Plane, Loop2)], joins: &[bool], shape: &LoftShape) -> Result<[crate::LoftEndFrame; 2]> {
    let pins = Pins { connectors: &shape.connectors, guides: &[] };
    let (pieces, first) = loft_plan_by(sections, Some(joins), pins)?;
    // The loft is built from the section given last when its first section is not the first given.
    Ok(loft_shape::frames_given(crate::smlib_sweeps::loft_joined_end_frames(&pieces, shape.homogeneous_spacing)?, first != 0))
}

/// Where each of one or two `rails` meets each closed section as given
/// ([`crate::loft_rails::rail_points`]), none for a rail that misses a section or for more rails:
/// the railed loft refuses those with its own message.
pub(crate) fn rail_guides(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>]) -> Vec<Vec<crate::LoftPoint>> {
    if !(1..=2).contains(&rails.len()) {
        return Vec::new();
    }
    let given: Vec<(Plane, &[Seg2])> = sections.iter().map(|(p, l)| (*p, l.segs.as_slice())).collect();
    crate::loft_rails::rail_points(&given, rails).unwrap_or_default()
}

/// A loft through regions with matching hole counts. Hole walls are built alongside the
/// outline and share the end caps, so the result is one shell with open passages.
/// Holes are paired by their positions relative to the outline, independently of sketch
/// curve order. A hole cannot appear or disappear partway through a loft.
pub fn loft_regions(sections: &[(Plane, Region2)]) -> Result<Body> {
    loft_regions_by(sections, None, &LoftShape::default())
}

/// [`loft_regions`] where the pieces of one drawn curve are one curve for the loft (#17014):
/// `joins` as [`LoftJoins`] says, for the outlines and the holes.
pub fn loft_regions_joined(sections: &[(Plane, Region2)], joins: &[bool]) -> Result<Body> {
    loft_regions_by(sections, Some(joins), &LoftShape::default())
}

/// [`loft_regions_joined`] with its shape control (#16528), as [`loft_with_rails_shaped`] takes
/// it: connectors on sections with holes are refused.
pub fn loft_regions_shaped(sections: &[(Plane, Region2)], joins: &[bool], shape: &LoftShape) -> Result<Body> {
    loft_regions_by(sections, Some(joins), shape)
}

fn loft_regions_by(sections: &[(Plane, Region2)], joins: LoftJoins, shape: &LoftShape) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_regions");
    refuse_shape_unjoined(joins, shape)?;
    if !(2..=50).contains(&sections.len()) {
        return Err(KernelError::Invalid("a loft needs 2…50 sections".into()));
    }
    let holes = sections.first().map_or(0, |(_, r)| r.holes.len());
    if sections.iter().any(|(_, r)| r.holes.len() != holes) {
        return Err(KernelError::Invalid("every loft section must have the same number of holes".into()));
    }
    // Bound the quadratic matching work as well as the geometry built per section.
    if holes > 128 || sections.iter().any(|(_, r)| numbered::profile_loops(std::slice::from_ref(r)).map(|l| l.segs.len()).sum::<usize>() > MAX_SEGS) {
        return Err(KernelError::Invalid("too many loops or segments in a loft section".into()));
    }
    for (_, r) in sections {
        region_ok(r)?;
    }
    if holes == 0 {
        let outlines: Vec<(Plane, Loop2)> = sections.iter().map(|(p, r)| (*p, r.outer.clone())).collect();
        // The outlines alone are numbered without the holes' segments: none here.
        return match joins {
            None => loft(&outlines),
            Some(_) => loft_with_rails_by(&outlines, joins, &[], RailFit::Scale, shape),
        };
    }
    if !shape.connectors.is_empty() {
        return Err(loft_shape::refuse_holes());
    }
    if shape.leave.iter().any(|l| l.angle != 0.0) {
        return Err(loft_shape::refuse_angle_holes());
    }
    let regions: Vec<Region2> = sections.iter().map(|(_, r)| r.clone()).collect();
    let mut numbered = numbered::number_regions(&regions);
    let outlines: Vec<_> = sections.iter().map(|(p, _)| *p).zip(numbered.iter().map(|r| r.outer.clone())).collect();
    let reversed = loft_reversed(&sections.iter().map(|(p, r)| (*p, r.outer.clone())).collect::<Vec<_>>())?;
    // Match in canonical section order, so reversing the input cannot change the pairing.
    if reversed {
        numbered.reverse();
    }
    let planes: Vec<_> = if reversed { sections.iter().rev().map(|(p, _)| *p).collect() } else { sections.iter().map(|(p, _)| *p).collect() };
    let mut previous: Vec<Vec3> = Vec::new();
    for (p, r) in planes.iter().zip(&mut numbered) {
        let centre = r.outer.lp.centroid();
        let scale = r.outer.lp.signed_area().abs().sqrt().max(1e-9);
        let position = |l: &NumberedLoop| {
            let d = l.lp.centroid() - centre;
            (p.x * d.x + p.y * d.y) * (1.0 / scale)
        };
        if !previous.is_empty() {
            let positions: Vec<_> = r.holes.iter().map(position).collect();
            let mut used = vec![false; positions.len()];
            let mut order = Vec::new();
            for point in &previous {
                let (k, distance) = positions
                    .iter()
                    .enumerate()
                    .map(|(k, p)| (k, p.dist(*point)))
                    .min_by(|(_, a), (_, b)| a.total_cmp(b))
                    .ok_or_else(|| KernelError::Invalid("missing loft hole".into()))?;
                let occupied = used.get_mut(k).ok_or_else(|| KernelError::Invalid("missing loft hole".into()))?;
                if *occupied
                    || !distance.is_finite()
                    || positions.iter().enumerate().any(|(j, p)| j != k && (p.dist(*point) - distance).abs() <= 1e-9)
                {
                    return Err(KernelError::Invalid("loft hole correspondence is ambiguous; each hole needs a unique nearest match".into()));
                }
                *occupied = true;
                order.push(k);
            }
            let mut remaining: Vec<_> = std::mem::take(&mut r.holes).into_iter().map(Some).collect();
            for k in order {
                r.holes.push(remaining.get_mut(k).and_then(Option::take).ok_or_else(|| KernelError::Invalid("missing loft hole".into()))?);
            }
        }
        previous = r.holes.iter().map(position).collect();
    }
    // Matching gives each loop family at least as many segments as its largest section.
    // Different holes can be the large one in different sketches: bound the combined
    // result, not just each input section, before pairing (and again after it).
    let mut counts = vec![0usize; holes + 1];
    for r in &numbered {
        for (count, lp) in counts.iter_mut().zip(r.loops()) {
            *count = (*count).max(lp.lp.segs.len());
        }
    }
    if counts.iter().sum::<usize>() > MAX_SEGS {
        return Err(KernelError::Invalid("matching loft sections would create too many segments".into()));
    }
    let ends = loft_shape::solid_ends(shape, reversed)?;
    smlib_loft_regions_by(&outlines, &planes, &numbered, reversed, false, joins, ends, skin_options(shape))
}

/// [`loft_regions`] through SMLib's skin, which lofts a section's loops (its outline, then its
/// holes, in the order given) to the loops in the same place in the next: the outline and each
/// hole matched as above, every section's loops one profile, the holes turned against the
/// outline. `outlines` are as given, `planes` and the holes of `numbered` in canonical order.
/// Every loop is re-split ([`resplit_numbered_loops`]) when `resplit`; `joins` as [`LoftJoins`]
/// says. The matched loops can have more segments than [`MAX_SEGS`] a section, or than the smlib wrapper's
/// `MAX_CURVES` in all, where the re-split ones (the largest section's count of each loop) do not: those are
/// re-split. `leaves` are the ends as the loft is built and `options` how it is skinned
/// ([`skin_options`]).
#[allow(clippy::too_many_arguments)]
fn smlib_loft_regions_by(
    outlines: &[(Plane, NumberedLoop)],
    planes: &[Plane],
    numbered: &[NumberedRegion],
    reversed: bool,
    resplit: bool,
    joins: LoftJoins,
    (leaves, ends): ([solidcore_ops::sweep::LoftLeave; 2], [solidcore_ops::sweep::LoftEnd; 2]),
    options: solidcore_ops::sweep::LoftOptions,
) -> Result<Body> {
    let mut sections: Vec<(Plane, Vec<crate::smlib_sweeps::Piece>)> =
        loft_pieces_of(&loft_numbered_runs(outlines, reversed, resplit, joins, Pins::default())?);
    let holes = numbered.first().map_or(0, |r| r.holes.len());
    for i in 0..holes {
        let secs = planes
            .iter()
            .zip(numbered)
            .map(|(p, r)| r.holes.get(i).cloned().map(|h| (*p, h)).ok_or_else(|| KernelError::Invalid("missing loft hole".into())))
            .collect::<Result<Vec<_>>>()?;
        let hole = loft_numbered_runs(&secs, false, resplit, joins, Pins::default())?;
        if hole.len() != sections.len() {
            return Err(KernelError::Invalid("missing loft hole".into()));
        }
        for ((_, pieces), (_, h, j)) in sections.iter_mut().zip(&hole) {
            // Turned against the outline: segment i of the turned loop follows on segment i - 1 as
            // segment n - i followed on n - i - 1 (the loop closes, so 0 stays 0).
            let n = j.len();
            let turned: Vec<bool> = (0..n).map(|i| j.get((n - i) % n).copied().unwrap_or(false)).collect();
            pieces.extend(joined_pieces(&h.reversed(), &turned));
        }
    }
    // Pairing can give a loop more segments than any of its sections has: past the bound on a
    // section, or the smlib wrapper's `MAX_CURVES` on all the curves, the loops are re-split instead, to the counts
    // `loft_regions` bounded.
    if !resplit
        && (sections.iter().any(|(_, pieces)| pieces.len() > MAX_SEGS)
            || sections.iter().map(|(_, pieces)| pieces.len()).sum::<usize>() > solidcraft_smlib::sweeps::MAX_CURVES)
    {
        return smlib_loft_regions_by(outlines, planes, numbered, reversed, true, joins, (leaves, ends), options);
    }
    let first = if reversed { sections.len().saturating_sub(1) } else { 0 };
    if joins.is_some() {
        crate::smlib_sweeps::loft_joined(&sections, first, leaves, ends, false, options)
    } else {
        crate::smlib_sweeps::loft(&sections, first)
    }
}

/// The order a loft's closed sections are taken in, and which of them share a plane.
struct LoftOrder {
    /// The last section given comes first.
    reversed: bool,
    /// The first two neighbours in one plane, by the place of the first.
    level: Option<usize>,
    /// All of them are in one plane.
    all_level: bool,
}

/// Whether a solid loft takes its `sections` last first ([`loft_order`]). Two neighbours in one
/// plane span no volume between them: a loft through them used to build a flat, zero-volume body
/// and report success, and is refused.
pub(crate) fn loft_reversed(sections: &[(Plane, Loop2)]) -> Result<bool> {
    let order = loft_order(sections)?;
    match order.level {
        Some(i) => Err(KernelError::Invalid(format!("loft sections {} and {} lie in the same plane (no volume between them)", i + 1, i + 2))),
        None => Ok(order.reversed),
    }
}

/// [`loft_reversed`] of a sheet loft with free ends and no rails (#33031): sections all in one
/// plane ([`all_in_one_plane`]) bound a ring, where nothing says which comes first but the order
/// given. The matcher winds each section as the one before by the step between them, which says
/// nothing there, so the `sections` are given in the first one's axes, the same curves piece for
/// piece. Two neighbours in one plane with another section off it are refused, as for a solid.
fn sheet_loft_reversed(sections: &mut [(Plane, Loop2)]) -> Result<bool> {
    if !all_in_one_plane(sections) {
        return loft_reversed(sections);
    }
    if let Some(((first, _), rest)) = sections.split_first_mut() {
        for (plane, l) in rest {
            let to = Plane { origin: plane.origin, x: first.x, y: first.y };
            *l = placed_in(l, plane, &to);
            *plane = to;
        }
    }
    Ok(false)
}

/// Whether a loft takes its closed `sections` last first. With `ring` (a sheet with free ends and no
/// rails, [`crate::loft_shape::makes_ring`]) sections all in one plane are taken as given, once each
/// is known to lie inside the next or to hold it ([`refuse_unless_nested`], [`sheet_loft_reversed`]);
/// else two neighbours in one plane are refused ([`loft_reversed`]). What the loft is built by, and
/// what its handles are shown by.
pub(crate) fn closed_loft_reversed(sections: &mut [(Plane, Loop2)], ring: bool) -> Result<bool> {
    if !ring {
        return loft_reversed(sections);
    }
    refuse_unless_nested(sections)?;
    sheet_loft_reversed(sections)
}

/// The loop `l` drawn on `own`, in the coordinates of `to`, the same plane.
fn placed_in(l: &Loop2, own: &Plane, to: &Plane) -> Loop2 {
    let place = |p: Vec2| to.to_local(own.to_world(p));
    let arcs = ArcMap::rigid(place);
    Loop2 { segs: l.segs.iter().map(|s| s.mapped(place, arcs)).collect() }
}

/// How far apart (mm) the outlines of a sheet loft in one plane must be: what a 3D sketch's loops
/// are flat to and its curves meet to. Nearer, they touch.
const RING_GAP: f64 = 1e-5;

/// Refuses closed sections of a sheet loft that all lie in one plane (#33031; a 3D section's its
/// mean plane) unless each lies strictly inside the next, or each holds the next
/// ([`solidcore_ops::prism::loop_nesting`]). The rings between nested outlines lie side by side,
/// so a sheet can cover them once; between outlines that cross, touch, lie beside each other or
/// grow and then shrink it lies over itself or has no width somewhere.
fn refuse_unless_nested(sections: &[(Plane, Loop2)]) -> Result<()> {
    use solidcore_ops::prism::Nesting;
    let Some((first, _)) = sections.first().filter(|_| all_in_one_plane(sections)) else { return Ok(()) };
    let loops: Vec<Loop2> = sections.iter().map(|(plane, l)| placed_in(l, plane, first)).collect();
    let refused = |why: String| {
        KernelError::Invalid(format!("the closed loft sections lie in one plane, so each must lie inside the next, or each hold the next: {why}"))
    };
    match solidcore_ops::prism::loop_nesting(&loops, RING_GAP) {
        Some(Nesting::Nested) => Ok(()),
        Some(Nesting::Meets(i)) => Err(refused(format!("sections {} and {} cross, touch or lie beside each other", i + 1, i + 2))),
        Some(Nesting::InsideBoth(i)) => Err(refused(format!("section {} lies inside both section {i} and section {}", i + 1, i + 2))),
        Some(Nesting::HoldsBoth(i)) => Err(refused(format!("sections {i} and {} both lie inside section {}", i + 2, i + 1))),
        None => Err(refused("it could not be decided whether they do".into())),
    }
}

/// Whether a loft's closed sections all lie in one plane, a 3D section's its mean plane.
pub(crate) fn all_in_one_plane(sections: &[(Plane, Loop2)]) -> bool {
    loft_order(sections).is_ok_and(|order| order.all_level)
}

fn loft_order(sections: &[(Plane, Loop2)]) -> Result<LoftOrder> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(KernelError::Invalid("a loft needs 2…50 sections".into()));
    }
    let n = sections.iter().map(|(_, l)| l.segs.len()).max().unwrap_or(0);
    if n == 0 || n > MAX_SEGS {
        return Err(KernelError::Invalid("empty section".into()));
    }
    // A canonical order, so that reversing the sections changes nothing: the one whose
    // first-to-last step has a positive largest component. The side faces' parameterisation
    // follows the order, and the boolean worked on one and failed on the other (a cut whose
    // loft touches the body along an edge: an internal panic, or "shell not oriented and
    // closed").
    let centre = |(p, l): &(Plane, Loop2)| p.to_world(l.centroid());
    let in_one_plane = |a: &(Plane, Loop2), b: &(Plane, Loop2)| {
        let n = a.0.normal();
        let size = (centre(a) - a.0.origin).len().max((centre(b) - b.0.origin).len()).max(1.0);
        let parallel = n.cross(b.0.normal()).len() < 1e-9;
        let in_plane = (centre(b) - centre(a)).dot(n).abs() < 1e-9 * size;
        parallel && in_plane
    };
    let level: Vec<bool> = sections.windows(2).map(|w| matches!(w, [a, b] if in_one_plane(a, b))).collect();
    let (Some(first), Some(last)) = (sections.first(), sections.last()) else { return Err(KernelError::Invalid("no sections".into())) };
    let step = centre(last) - centre(first);
    let big = [step.x, step.y, step.z].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.0);
    Ok(LoftOrder { reversed: big < 0.0, level: level.iter().position(|l| *l), all_level: level.iter().all(|l| *l) })
}

/// The loft's sections as the walls are built through them: in canonical order (`reversed`
/// turns them round), each wound the way the one before it is, cut to the vertices it shares
/// with the others and started at the segment that joins the first segment of the section before
/// it, by solidcore's matching ([`solidcore_ops::sweep::match_loft_sections`]). Sections whose
/// match would have more than [`MAX_SEGS`] segments, or that are too large to pair, are
/// re-split instead ([`resplit_numbered_loops`]), which needs no more segments than the largest
/// section has; the builders re-split too where the matched sections are more curves in all than
/// the smlib wrapper's `MAX_CURVES` allows ([`loft_with_rails`], [`loft_regions`]). So no loft is refused for its size
/// that the re-splitting builds.
pub(crate) fn loft_numbered_loops(sections: &[(Plane, NumberedLoop)], reversed: bool) -> Result<Vec<(Plane, NumberedLoop)>> {
    loft_numbered_loops_by(sections, reversed, false)
}

/// Matched loops, each with which of its segments go on the run of one curve of the segment
/// before ([`solidcore_ops::sweep::MatchedSection::joins`]).
pub(crate) type Matched = Vec<(Plane, NumberedLoop, Vec<bool>)>;

/// [`loft_numbered_loops`] where `joins` says which given segments (by their profile numbers)
/// come from the drawn curve of the segment before them: matched as runs of one curve
/// (`solidcore_ops::sweep::match_loft_section_runs`), each loop with which of its segments go on
/// the run of the one before. Without `joins`, or re-split, no segment does.
pub(crate) fn loft_numbered_runs(sections: &[(Plane, NumberedLoop)], reversed: bool, resplit: bool, joins: LoftJoins, pins: Pins) -> Result<Matched> {
    loft_numbered_runs_shown(sections, reversed, resplit, joins, pins).map(|(m, _)| m)
}

/// [`loft_numbered_runs`] matched with `pins` (connectors and the rails' points, on the sections
/// as given, in the order given; #16528), and the connectors the matching shows, their points in
/// the order given (none where the sections are not matched: without `joins`, or re-split). A
/// refusal of the connectors is an error with its reason; connectors where the sections are too
/// large to match are refused, not dropped. Rails that cannot pair leave a loft with no connector
/// matched as without them.
pub(crate) fn loft_numbered_runs_shown(
    sections: &[(Plane, NumberedLoop)],
    reversed: bool,
    resplit: bool,
    joins: LoftJoins,
    pins: Pins,
) -> Result<(Matched, Vec<LoftShown>)> {
    let unjoined = |v: Vec<(Plane, NumberedLoop)>| -> Matched {
        v.into_iter()
            .map(|(p, l)| {
                let n = l.lp.segs.len();
                (p, l, vec![false; n])
            })
            .collect()
    };
    let Some(flags) = joins else {
        if !pins.connectors.is_empty() {
            return Err(KernelError::Invalid("a loft's connectors need its sections' runs of one curve".into()));
        }
        return loft_numbered_loops_by(sections, reversed, resplit).map(|v| (unjoined(v), Vec::new()));
    };
    let most = sections.iter().map(|(_, l)| l.lp.segs.len()).max().unwrap_or(0);
    if most == 0 || most > MAX_SEGS {
        return Err(KernelError::Invalid("empty section".into()));
    }
    let mut ordered: Vec<_> = sections.iter().map(|(p, l)| (*p, l.clone())).collect();
    if reversed {
        ordered.reverse();
    }
    if resplit {
        if !pins.connectors.is_empty() {
            return Err(loft_shape::refuse_resplit());
        }
        return resplit_numbered_loops(&ordered).map(|v| (unjoined(v), Vec::new()));
    }
    let given: Vec<_> = ordered.iter().map(|(p, l)| solidcore_ops::sweep::LoftSection { plane: *p, segs: l.lp.segs.clone() }).collect();
    let given_joins: Vec<Vec<bool>> = ordered
        .iter()
        .map(|(_, l)| (0..l.lp.segs.len()).map(|i| l.numbers(i).first().and_then(|k| flags.get(*k)).copied().unwrap_or(false)).collect())
        .collect();
    let run = |pins: Pins| {
        let (connectors, guides) = pins.ops(reversed);
        solidcore_ops::sweep::match_loft_section_runs(&given, &given_joins, &connectors, &guides, MAX_SEGS).map_err(|e| match e {
            solidcore_ops::Error::Argument => {
                KernelError::Invalid("these loft sections cannot be matched (no length, or plane axes that are not a frame)".into())
            }
            e => KernelError::Failed(format!("loft sections could not be paired: {e}")),
        })
    };
    // Rails only turn the pairing: where the match they turn refuses or fails, a loft with no
    // connector is matched as before rails turned the pairing, its stations still made along the
    // rails. A rail never makes a loft fail that built without it.
    let unguided = pins.connectors.is_empty() && !pins.guides.is_empty();
    let matched = match run(pins) {
        Ok(solidcore_ops::sweep::LoftMatched::Refused(_)) | Err(_) if unguided => run(Pins::default())?,
        other => other?,
    };
    match matched {
        solidcore_ops::sweep::LoftMatched::Matched(m) => {
            let loops = ordered.iter().zip(m.sections).map(|((p, l), s)| (*p, l.matched(s.segs, &s.from), s.joins)).collect();
            Ok((loops, loft_shape::shown(m.shown, reversed)))
        }
        solidcore_ops::sweep::LoftMatched::Refused(r) => Err(loft_shape::refusal(&r, ordered.len(), reversed)),
        solidcore_ops::sweep::LoftMatched::TooLarge if !pins.connectors.is_empty() => Err(loft_shape::refuse_resplit()),
        // Sections too large to pair are re-split, every piece a curve of its own: such a loft
        // builds as designs saved before the section rules build it, creased where its sections'
        // spans divide their curves unlike.
        solidcore_ops::sweep::LoftMatched::TooLarge => resplit_numbered_loops(&ordered).map(|v| (unjoined(v), Vec::new())),
    }
}

/// [`loft_numbered_loops`], or with `resplit` always [`resplit_numbered_loops`].
fn loft_numbered_loops_by(sections: &[(Plane, NumberedLoop)], reversed: bool, resplit: bool) -> Result<Vec<(Plane, NumberedLoop)>> {
    let most = sections.iter().map(|(_, l)| l.lp.segs.len()).max().unwrap_or(0);
    if most == 0 || most > MAX_SEGS {
        return Err(KernelError::Invalid("empty section".into()));
    }
    // The sections' segments are numbered in the order given.
    let mut ordered: Vec<_> = sections.iter().map(|(p, l)| (*p, l.clone())).collect();
    if reversed {
        ordered.reverse();
    }
    if resplit {
        return resplit_numbered_loops(&ordered);
    }
    let given: Vec<_> = ordered.iter().map(|(p, l)| solidcore_ops::sweep::LoftSection { plane: *p, segs: l.lp.segs.clone() }).collect();
    let matched = solidcore_ops::sweep::match_loft_sections(&given, MAX_SEGS).map_err(|e| match e {
        solidcore_ops::Error::Argument => {
            KernelError::Invalid("these loft sections cannot be matched (no length, or plane axes that are not a frame)".into())
        }
        e => KernelError::Failed(format!("loft sections could not be paired: {e}")),
    })?;
    match matched {
        Some(matched) => Ok(ordered.iter().zip(matched).map(|((p, l), m)| (*p, l.matched(m.segs, &m.from))).collect()),
        None => resplit_numbered_loops(&ordered),
    }
}

/// The sections (in canonical order) matched without pairing their vertices, for sections too
/// large to pair within [`MAX_SEGS`]: every section re-split to the most segments any has (a
/// loop that is not a full circle by splitting its longest segment in half until it has them,
/// a full circle at the directions of the section before it), each wound as the section before it
/// about the normal they share, and the numbering turned once to start where every vertex lines
/// up best with the one of the same number in the section before it, the two planes laid over each
/// other. The first section is matched to the one with the most segments.
pub(crate) fn resplit_numbered_loops(ordered: &[(Plane, NumberedLoop)]) -> Result<Vec<(Plane, NumberedLoop)>> {
    let n = ordered.iter().map(|(_, l)| l.lp.segs.len()).max().unwrap_or(0);
    if n == 0 || n > MAX_SEGS {
        return Err(KernelError::Invalid("empty section".into()));
    }
    let lead = ordered.iter().max_by_key(|(_, l)| l.lp.segs.len()).ok_or_else(|| KernelError::Invalid("no sections".into()))?;
    let corners = |p: &Plane, l: &NumberedLoop| -> (Vec3, Vec<Vec3>) {
        let c = p.to_world(l.lp.centroid());
        (c, l.lp.segs.iter().map(|s| p.to_world(s.start()) - c).collect())
    };
    let first_normal = ordered.first().map(|(p, _)| p.normal()).ok_or_else(|| KernelError::Invalid("no sections".into()))?;
    // What each section is matched to: the normal the windings share, and the corners' directions
    // from the centre (the lead's for the first section, then the section before) with the normal
    // of the plane they lie in, from which they are turned onto the section's own.
    let lead_back = lead.0.normal().dot(first_normal) < 0.0;
    let (mut normal, mut dirs) = (first_normal, corners(&lead.0, &lead.1.oriented(lead_back)).1);
    let mut dirs_normal = if lead_back { lead.0.normal() * -1.0 } else { lead.0.normal() };
    // The share of the lead's perimeter before each of its vertices: where a circle section
    // breaks when the matched directions do not go round in order.
    let lead_len: f64 = lead.1.lp.segs.iter().map(Seg2::length).sum();
    let fractions: Vec<f64> = lead
        .1
        .lp
        .segs
        .iter()
        .scan(0.0, |before, s| {
            let f = *before / lead_len;
            *before += s.length();
            Some(f)
        })
        .collect();
    let mut out = Vec::with_capacity(ordered.len());
    let mut before: Option<Vec3> = None;
    for (p, l) in ordered {
        let centre = p.to_world(l.lp.centroid());
        let back =
            before.is_some_and(|c: Vec3| solidcore_ops::sweep::loft_section_faces_back(normal.into(), c.into(), p.normal().into(), centre.into()));
        before = Some(centre);
        let own_normal = if back { p.normal() * -1.0 } else { p.normal() };
        let turned: Vec<[f64; 3]> = dirs.iter().map(|d| (*d).into()).collect();
        let local: Vec<Vec2> = solidcore_ops::sweep::loft_directions_turned(&turned, dirs_normal.into(), own_normal.into())
            .into_iter()
            .map(|d| {
                let d = Vec3::from(d);
                Vec2::new(d.dot(p.x), d.dot(p.y))
            })
            .collect();
        // Break angles: the matched corners seen in this plane. A re-split circle runs counter-
        // clockwise in its plane; wound the other way when the plane faces back.
        let angles: Vec<f64> = local.iter().map(|d| d.angle()).collect();
        let mut r = l.oriented(back).resample(n, &angles, &fractions, false).oriented(back);
        // Start where every vertex lines up best with the matched one of the same number (the
        // largest sum of dot products of their directions from the centroids): the single vertex
        // closest in direction twisted non-convex sections (#881).
        let c = r.lp.centroid();
        let m = r.lp.segs.len();
        let fit =
            |k: usize| -> f64 { local.iter().enumerate().filter_map(|(i, d)| r.lp.segs.get((i + k) % m).map(|s| (s.start() - c).dot(*d))).sum() };
        if let Some(k) = (0..m).min_by(|a, b| fit(*b).total_cmp(&fit(*a))) {
            r.rotate_left(k);
        }
        (normal, dirs_normal) = (own_normal, own_normal);
        dirs = corners(p, &r).1;
        out.push((*p, r));
    }
    Ok(out)
}

/// A 3D path segment for sweeps: the kernel interface's one type, with its maths in `cad-geom`.
pub use solidcraft_kernel_api::PathSpan as PathSeg;

/// `p` turned by `angle` about the unit axis `k` through `center` (right hand).
pub(crate) use cad_geom::path::rotate_about;

/// Which segment of `path` holds the point nearest `q`, and how far (0…1) along it: the one
/// search a sweep uses to start where its profile is. `None` for no segments.
pub fn path_nearest(path: &[PathSeg], q: Vec3) -> Option<(usize, f64)> {
    crate::smlib_sweeps::nearest_on_chain(path, q)
}

/// The unit normal of a plane the whole path lies in, within `tol` radians: the axis of its
/// first arc, or else the turn between its first two directions of travel that are not
/// parallel, checked against every segment over its whole length: a line's direction, an
/// arc's axis, and a free-form segment's control points ([`control_points`]). A
/// straight path lies in many planes and gets one of them. `None` for a path that leaves
/// every plane, or has no direction. Solidcore decides it
/// ([`solidcore_ops::path_plane::plane_normal`]); this reads the segments for it.
pub fn path_plane_normal(path: &[PathSeg], tol: f64) -> Option<Vec3> {
    use solidcore_ops::path_plane::{PathPlanePiece, PieceFit};
    let directions = |s: &PathSeg| -> Vec<[f64; 3]> {
        match s {
            PathSeg::Line { .. } | PathSeg::Arc { .. } => s.tangents().map(|(a, b)| vec![point3(a), point3(b)]).unwrap_or_default(),
            _ => (0..=8).filter_map(|i| s.along(f64::from(i) / 8.0).map(|(_, d)| point3(d))).collect(),
        }
    };
    let fit = |s: &PathSeg| match *s {
        PathSeg::Arc { axis, .. } => PieceFit::Axis(point3(axis)),
        PathSeg::Line { .. } => PieceFit::Directions(directions(s)),
        PathSeg::Curve { .. } | PathSeg::Bezier(_) => control_points(s),
    };
    let pieces: Vec<PathPlanePiece> = path
        .iter()
        .map(|s| PathPlanePiece {
            directions: directions(s),
            arc_axis: if let PathSeg::Arc { axis, .. } = *s { Some(point3(axis)) } else { None },
            // A sketch line or arc carried as a curve is checked as the line or arc it is.
            fit: match *s {
                PathSeg::Curve { plane, seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }) } => fit(&PathSeg::of_sketch(&plane, &seg)),
                _ => fit(s),
            },
        })
        .collect();
    let [x, y, z] = solidcore_ops::path_plane::plane_normal(&pieces, tol)?;
    Some(Vec3::new(x, y, z))
}

/// A free-form segment as [`path_plane_normal`] checks it against a plane: its start and
/// its control points in space (a rational Bézier span with positive weights lies in their
/// hull, so they decide the whole span). A segment that is no free-form span, or a control
/// point with no point in space, gives no points, which fit no plane.
fn control_points(seg: &PathSeg) -> solidcore_ops::path_plane::PieceFit {
    let Some(b) = seg.space_bezier() else {
        return solidcore_ops::path_plane::PieceFit::ControlPoints { start: point3(seg.start()), points: None };
    };
    let points = b.ctrl().iter().map(|q| q.project().map(point3)).collect();
    solidcore_ops::path_plane::PieceFit::ControlPoints { start: point3(b.start()), points }
}

/// A point or a direction as the plain numbers solidcore-ops takes.
fn point3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// [`sweep_with`] through SMLib: its curve sweep for the profile turning with the path or only
/// moving along it (orientation parallel), the walls meeting in mitres at the path's corners; a
/// twist, an end scale, guide rails or an orientation direction place the profile at stations
/// along a path without corners ([`crate::smlib_sweeps::sweep_controlled`]).
fn smlib_sweep(
    plane: &Plane,
    region: &Region2,
    path: &[PathSeg],
    ctl: &crate::SweepOptions,
    one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
) -> Result<Body> {
    ctl.check()?;
    region_ok(region)?;
    if path.is_empty() || path.len() > 1000 {
        return Err(KernelError::Invalid("the path needs 1…1000 segments".into()));
    }
    if path.iter().any(|s| s.tangents().is_none()) {
        return Err(KernelError::Invalid("a path segment has no direction".into()));
    }
    if ctl.varies() || ctl.is_placed() {
        return crate::smlib_sweeps::sweep_controlled(plane, &oriented(region)?, path, ctl);
    }
    let translate = ctl.orientation == crate::SweepOrientation::Parallel;
    let pieces = oriented(region)?;
    let pieces = match one_curve {
        Some(one_curve) => whole_side_pieces(&pieces, &pieces, one_curve),
        None => crate::smlib_sweeps::pieces(pieces.loops()),
    };
    crate::smlib_sweeps::sweep(plane, &pieces, path, translate)
}

/// The path as a polyline: its first point, then each segment's points (arcs within 0.01 mm of
/// their chords).
pub fn path_polyline(path: &[PathSeg]) -> Result<Vec<Vec3>> {
    path_polyline_at_planes(path, &[])
}

/// [`path_polyline`], also inserting exact interior crossing points where curved segments meet
/// any plane `(origin, normal)` in `planes` (#35852).
pub fn path_polyline_at_planes(path: &[PathSeg], planes: &[(Vec3, Vec3)]) -> Result<Vec<Vec3>> {
    let first = path.first().map(PathSeg::start).ok_or_else(|| KernelError::Invalid("the path needs 1…1000 segments".into()))?;
    let mut pts = vec![first];
    for seg in path {
        pts.extend(seg.points_after_start_at_planes(1e-2, planes));
    }
    Ok(pts)
}

/// Sweep a planar region along a chain of path segments, keeping the profile perpendicular to
/// the path; at sharp corners the walls meet in mitres. [`sweep_with`] with the default options.
pub fn sweep(plane: &Plane, region: &Region2, path: &[PathSeg]) -> Result<Body> {
    sweep_with(plane, region, path, &crate::SweepOptions::default())
}

/// Sweep a planar region along a chain of path segments, keeping the profile perpendicular to
/// the path (at sharp corners the walls meet in mitres), with sweep options: a twist, an end
/// scale, guide rails or an orientation direction place the profile at stations along the path.
pub fn sweep_with(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &crate::SweepOptions) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_with");
    smlib_sweep(plane, region, path, ctl, None)
}

/// [`sweep_with`] with whole walls, as [`extrude_whole_sides`] makes an extrusion's: each run of
/// lines that carry on one another in a straight line, and each run of free-form segments that
/// `one_curve` says are pieces of one curve (the spans of one spline or ellipse), swept into one
/// wall. A twist, an end scale, guide rails or an orientation direction place the profile at
/// stations along the path, as [`sweep_with`] does, whatever `one_curve` says.
pub fn sweep_whole_sides(
    plane: &Plane,
    region: &Region2,
    path: &[PathSeg],
    ctl: &crate::SweepOptions,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_whole_sides");
    smlib_sweep(plane, region, path, ctl, Some(one_curve))
}

/// Where the line along `sketch`'s normal through `point` meets `plane`, as a level along that
/// normal ([`solidcore_ops::prism::level_on_plane`]).
pub fn level_on_plane(sketch: &Plane, point: Vec3, plane: &Plane) -> Result<f64> {
    solidcore_ops::prism::level_on_plane(sketch, point, plane).map_err(|e| KernelError::Invalid(e.to_string()))
}

/// A point on each half of `plane` either side of the axis through `origin` along `axis`
/// ([`solidcore_ops::prism::half_planes_about`]): where a revolve To the plane can end. Refused
/// for a plane that does not hold the axis.
pub fn half_planes_about(origin: Vec3, axis: Vec3, plane: &Plane) -> Result<[Vec3; 2]> {
    solidcore_ops::prism::half_planes_about(origin, axis, plane).map_err(|e| KernelError::Invalid(e.to_string()))
}

/// The least and the most level of `plane` above `sketch` over the profiles' outer loops
/// ([`solidcore_ops::prism::plane_rise`]).
pub fn plane_rise(sketch: &Plane, plane: &Plane, regions: &[Region2]) -> Result<(f64, f64)> {
    solidcore_ops::prism::plane_rise(sketch, plane, regions).map_err(|e| KernelError::Invalid(e.to_string()))
}

/// The least and the most of `to`'s level above `sketch` less `from`'s over the profiles' outer
/// loops ([`solidcore_ops::prism::plane_gap`]).
pub fn plane_gap(sketch: &Plane, from: &Plane, to: &Plane, regions: &[Region2]) -> Result<(f64, f64)> {
    solidcore_ops::prism::plane_gap(sketch, from, to, regions).map_err(|e| KernelError::Invalid(e.to_string()))
}

/// `plane` moved by `by` along `sketch`'s normal ([`solidcore_ops::prism::plane_raised`]).
pub fn plane_raised(sketch: &Plane, plane: &Plane, by: f64) -> Result<Plane> {
    solidcore_ops::prism::plane_raised(sketch, plane, by).map_err(|e| KernelError::Invalid(e.to_string()))
}

/// Which side of `from` and of `to` holds what lies between them along `travel`, `true` for the
/// side each plane's normal points to ([`solidcore_ops::prism::slab_sides`]).
pub fn slab_sides(travel: Vec3, from: &Plane, to: &Plane) -> Result<(bool, bool)> {
    solidcore_ops::prism::slab_sides(travel, from, to).map_err(|e| KernelError::Invalid(e.to_string()))
}
