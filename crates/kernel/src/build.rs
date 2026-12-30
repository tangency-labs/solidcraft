//! Building bodies: extrude and revolve planar regions, primitives, lofts and sweeps, each
//! through [`crate::sweeps`]; a profile face as an scx sheet ([`planar_face_record`]).

use scx_brep::op::Outcome as _;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_math::loop_corner::{arc_between, circles_cross, moved_corner, opening_corner};
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::body::Body;
use crate::draft_corners::DraftCorner;
use crate::loft_shape::{self, LoftShape};
use crate::numbered::{self, NumberedLoop, NumberedRegion};
use crate::sweep_path::RailFit;
use crate::{KernelError, Result};

pub(crate) const MAX_SEGS: usize = 20_000;
pub const BUILD_PARAMETER_LIMIT: f64 = 1e7;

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

/// The outer loop a tapered extrusion takes: counterclockwise, collinear lines merged.
pub(crate) fn oriented_outer(r: &Region2) -> Result<Loop2> {
    Ok(oriented(r)?.map_loops(|l| l.merged_lines(continues_straight)).outer.lp)
}

/// A profile the kernel can build on: an area above the square of the kernel's zone tolerance (a
/// square no wider than the tolerance has none it can tell from a point), and finite numbers.
pub(crate) fn region_ok(r: &Region2) -> Result<()> {
    let tol = scx_num::units::Resolution::DEFAULT.zone().mm();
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
        Seg2::Bezier { n, p } => (4..=solidcraft_values::MAX_BEZIER_DEGREE as u8).contains(&n) && p.iter().all(|q| q.is_finite()),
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
        Seg2::Bezier { n, .. } => Some(n),
        Seg2::Line { .. } | Seg2::Arc { .. } => None,
    }
}

/// Whether the free-form segment `t` goes on in one wall with `s` before it: both of one degree, pieces
/// of one curve as `one_curve` says, and `t` leaves the way `s` arrives within half a degree
/// ([`crate::smooth_edges::ANGLE`], what the check asks of a wall). A profile that follows a curve
/// which crosses itself turns from one piece of it to another at the crossing: a corner, so an edge.
pub(crate) fn makes_one_wall(s: &Seg2, t: &Seg2, one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> bool {
    free_form_degree(s).is_some_and(|d| free_form_degree(t) == Some(d)) && one_curve(s, t) && !turns_a_corner(s, t)
}

/// Whether the segments `s` and `t`, one after the other, meet at more than half a degree.
fn turns_a_corner(s: &Seg2, t: &Seg2) -> bool {
    s.end_tangent().angle_between(t.start_tangent()) > crate::smooth_edges::ANGLE
}

fn extrude_with(plane: &Plane, regions: &[Region2], start: f64, end: f64, one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>) -> Result<Vec<Body>> {
    extrusion_plans(plane, regions, start, end, one_curve, |x| {
        crate::sweeps::extrude(plane, &x.pieces, Some(x.region), x.from, x.distance, 1.0, None)
    })
}

/// One region of an extrusion as the kernel sweeps it: its pieces (lines continuing one another
/// joined and runs of one curve marked where the caller asks), from `from` along the plane's
/// normal for `distance`.
pub(crate) struct ExtrusionPlan<'a> {
    pub pieces: Vec<crate::sweeps::Piece>,
    pub region: &'a Region2,
    pub from: f64,
    pub distance: f64,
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
    if hi - lo < 1e-6 {
        return Err(KernelError::Invalid("extrude distance is zero".into()));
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
    regions
        .iter()
        .map(|r| {
            region_ok(r)?;
            let pieces = oriented(r)?;
            let plan = |pieces| ExtrusionPlan { pieces, region: r, from: lo, distance: hi - lo };
            let Some(one_curve) = one_curve else {
                return each(plan(crate::sweeps::region_pieces(&pieces, &pieces)));
            };
            each(plan(whole_side_pieces(&pieces, one_curve)))
        })
        .collect()
}

/// The pieces of `drawn` with whole sides: each run of lines that carry on one another in a
/// straight line joined into one line, and each run of free-form segments of one degree that
/// `one_curve` says are pieces of one curve marked [`crate::sweeps::Piece::joins_previous`].
/// Each loop starts where such a run starts, so no run wraps round its end.
fn whole_side_pieces(drawn: &NumberedRegion, one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> Vec<crate::sweeps::Piece> {
    let joins = |s: &Seg2, t: &Seg2| makes_one_wall(s, t, one_curve);
    let numbered = drawn.map_loops(|l| l.merged_lines(continues_straight).starting_a_run(joins));
    let mut swept = crate::sweeps::region_pieces(&numbered, drawn);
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

/// `t` carries on from `s` in the same straight line: the turn at their meeting point is within
/// rounding of none, measured against both lengths.
pub fn continues_straight(s: &Seg2, t: &Seg2) -> bool {
    let (u, v) = (s.end() - s.start(), t.end() - t.start());
    let (lu, lv) = (u.len(), v.len());
    lu > 0.0 && lv > 0.0 && s.end().dist(t.start()) <= 1e-9 * (lu + lv) && u.dot(v) > 0.0 && u.cross(v).abs() <= 1e-9 * lu * lv
}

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
/// face whole (#726): scx's revolution makes one face of each profile segment and of each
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

/// [`revolve_joining_arcs`] and [`revolve_whole_sides`] at once: contiguous pieces of one circle
/// joined, and each run of free-form segments that `one_curve` says are pieces of one curve turned
/// as that curve into one face. For the Revolve feature.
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
/// where their ends are this near it, and an end [`solidcraft_math::sketch::loop_ends_onto_line`]
/// moves lands this near.
const ON_AXIS: f64 = 1e-9;

enum RevolveProfile<'a> {
    AsDrawn,
    JoinArcs,
    JoinFreeForm(&'a dyn Fn(&Seg2, &Seg2) -> bool),
    /// Both at once: arcs of one circle joined, and runs of one free-form curve turned whole.
    JoinArcsAndFreeForm(&'a dyn Fn(&Seg2, &Seg2) -> bool),
}

/// Each region revolved through scx ([`crate::sweeps::revolve`]).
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
        crate::sweeps::revolve(plane, &x.pieces, x.origin, x.axis, x.angle, join_arcs)
    })
}

/// One region of a revolution as the kernel turns it: its pieces (on-axis points snapped, runs
/// of one curve marked where the caller asks), turned by `angle` about the axis through `origin`
/// along `axis` (world coordinates; the angle's sign turns it toward the sketch normal).
pub(crate) struct RevolutionPlan {
    pub pieces: Vec<crate::sweeps::Piece>,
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
            outer: Loop2 { segs: solidcraft_math::sketch::loop_ends_onto_line(&r.outer.segs, axis_origin, d, AXIS_SNAP, ON_AXIS) },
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
            let reach = crate::route::affine::region_extent_along(&outline, Vec2::new(-d.y, d.x), 1e-9)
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
            let pieces = crate::sweeps::pieces(given.oriented().loops());
            out.push(each(RevolutionPlan { pieces, origin: o, axis, angle })?);
            continue;
        };
        // Pieces of one curve: free-form segments of one degree that the caller says are one curve,
        // asked of each segment as drawn (run the way the loop now runs). Each loop starts where
        // such a run starts, so no run wraps round its end.
        let joins = |s: &Seg2, t: &Seg2| makes_one_wall(s, t, one_curve);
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
        // Which loops orienting runs the other way ([`NumberedRegion::oriented`]).
        let reversed: Vec<bool> = std::iter::once(!given.outer.lp.is_ccw()).chain(given.holes.iter().map(|h| h.lp.is_ccw())).collect();
        let mut loops = Vec::new();
        for (l, reversed) in given.oriented().loops().zip(reversed) {
            let (mut swept, mut seen) = (l.clone(), as_drawn(l, reversed));
            // Started where a run of the segments as drawn starts ([`NumberedLoop::starting_a_run`]).
            let start = {
                let segs = &seen.lp.segs;
                let n = segs.len();
                let joined = |i: usize| matches!((segs.get((i + n - 1) % n), segs.get(i)), (Some(s), Some(t)) if joins(s, t));
                (0..n).find(|&i| !joined(i))
            };
            if let Some(k) = start {
                swept.rotate_left(k);
                seen.rotate_left(k);
            }
            loops.push((swept, seen));
        }
        let mut swept = crate::sweeps::pieces(loops.iter().map(|(l, _)| l));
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

/// The shortest side (mm) a box may have: what scx's bodies resolve.
const THINNEST_BOX: f64 = 1e-5;

/// Refused unless the box between corners `a` and `b` has a finite size within the model's and no
/// side under [`THINNEST_BOX`] in x, y and z: SolidCraft's own check, before any kernel sees the box.
pub(crate) fn box_size_ok(a: Vec3, b: Vec3) -> Result<()> {
    let s = a.max(b) - a.min(b);
    if !(s.x > 1e-6 && s.y > 1e-6 && s.z > 1e-6 && s.is_finite() && s.len() < 1e7) {
        return Err(KernelError::Invalid("box needs a positive size in x, y and z".into()));
    }
    // Two sides nearer than scx resolves (1e-5 mm) are one side, so no box is left (main's #42630).
    // A side of exactly that length is a box (behaviour decision 218).
    if s.x.min(s.y).min(s.z) < THINNEST_BOX {
        return Err(KernelError::Invalid("the box is too thin: each side must be at least 0.00001 mm".into()));
    }
    Ok(())
}

/// The wedge of the axis-aligned box `size` from `corner`: its face at y = `size.y` spans x in
/// `top_x` and z in `top_z` (`[low, high]`, from `corner`; a span past the box flares the face),
/// built of exact planes by scx (`scx_make::wedge`, the port of the same routine).
///
/// # Errors
/// [`KernelError::Invalid`] for a number that is not finite, a size not above zero, a span not
/// ordered, or both spans collapsed (an apex); [`KernelError::Failed`] for a body scx could not
/// finish.
pub(crate) fn wedge(corner: Vec3, size: Vec3, top_x: [f64; 2], top_z: [f64; 2]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "wedge");
    if !(corner.is_finite() && size.is_finite()) {
        return Err(KernelError::Invalid("wedge: a corner or size that is not finite".into()));
    }
    use scx_num::units::Length;
    let origin = scx_num::vector3d::Point3::new(corner.x, corner.y, corner.z);
    let frame = scx_num::frame::Frame::new(origin, scx_num::vector3d::Vec3::new(0.0, 0.0, 1.0), scx_num::vector3d::Vec3::new(1.0, 0.0, 0.0))
        .ok_or_else(|| KernelError::Failed("wedge: no frame".into()))?;
    let mm = |v: f64| Length::from_mm(v);
    let made = crate::scx::with_cx(|cx| scx_make::wedge(&frame, [mm(size.x), mm(size.y), mm(size.z)], top_x.map(mm), top_z.map(mm), cx))
        .map_err(|e| loft_shape::make_error("wedge", e))?;
    Ok(Body::of_brep(made.body))
}

/// Axis-aligned box between two corners.
pub fn box_solid(a: Vec3, b: Vec3) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "box_solid");
    box_size_ok(a, b)?;
    let (lo, hi) = (a.min(b), a.max(b));
    let r = Region2 {
        outer: Loop2::polygon(&[Vec2::new(lo.x, lo.y), Vec2::new(hi.x, lo.y), Vec2::new(hi.x, hi.y), Vec2::new(lo.x, hi.y)]),
        holes: vec![],
    };
    let mut v = extrude(&Plane::XY, &[r], lo.z, hi.z)?;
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

/// Where primitives start their circles (radians from the frame's x axis).
pub const SEAM_ANGLE: f64 = 0.6131;

/// Cylinder with base centre `base`, axis direction `axis`, radius and height.
pub fn cylinder(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "cylinder");
    let c = cylinder_plan(base, axis, radius, height)?;
    crate::sweeps::cylinder(&c.plane, c.radius, c.lo, c.hi, &c.region)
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

/// Sphere: scx's own (`scx_make::sphere`), each face swept from the arc (segment 0) of the half
/// disc a sphere revolves.
pub fn sphere(center: Vec3, radius: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sphere");
    let radius = finite(radius, "radius")?;
    if radius <= 1e-6 || !center.is_finite() || center.len() >= 1e7 {
        return Err(KernelError::Invalid("radius must be positive".into()));
    }
    crate::scx::ops::sweeps::sphere(center, radius)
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
    crate::scx::ops::sweeps::torus(center, major, minor)
}

/// Offset every segment of a loop to its right by `d` (outward for a region's outer loop and
/// holes alike), each segment as one of the same kind (`None`: a line the offset swallows, whose
/// neighbours now meet at one point). Loops of arcs on one circle, and loops of lines, arcs and
/// free curves (spline and conic pieces, such as the outlines of text) where the arcs meet their
/// neighbours tangentially are supported.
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
    offset_segments(lp, d, None, &mut Vec::new())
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
    let pieces = offset_segments(lp, d, Some(corner), &mut extra)?;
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
            let k = (n as usize).clamp(1, solidcraft_values::MAX_BEZIER_DEGREE);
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
        Seg2::Line { .. } | Seg2::Arc { .. } => return None,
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
            if let Some(last) = q.get_mut((n as usize).clamp(1, solidcraft_values::MAX_BEZIER_DEGREE)) {
                *last = x;
            }
            Seg2::Bezier { n, p: q }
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
        Seg2::Arc { .. } => *s,
    }
}

/// Points a free curve is sampled at by [`meet`].
const MEET_SAMPLES: usize = 48;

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
    drafted_extrusion(plane, region, from, to, foot, dir_sign.signum(), taper, corner)
}

/// [`extrude_tapered_between`] through the draft extrusion, its section at `from` the
/// profile offset by the taper, after any straight foot. The draft extrusion takes one loop:
/// a region with holes is its outer loop drafted, less each hole drafted the other way (every
/// wall leaning by the taper on the material's side). A hole that meets the outer wall, meets
/// another hole, or pinches shut partway up is still cut away: the solid is whatever remains
/// (#33460). A loop the offset closes at the start is refused, and so is a cut that leaves
/// nothing.
#[allow(clippy::too_many_arguments)]
fn drafted_extrusion(plane: &Plane, region: &Region2, from: f64, to: f64, foot: f64, sign: f64, taper: f64, corner: DraftCorner) -> Result<Body> {
    let joined = oriented(region)?.map_loops(|l| l.merged_lines(continues_straight));
    // A loop's section `at` along the extrusion: counter-clockwise, grown by `taper` (a hole's
    // the other way, as the wall of the material round it leans).
    let section = |l: &NumberedLoop, at: f64, taper: f64| -> Result<NumberedLoop> {
        let ccw = l.oriented(false);
        if at == 0.0 || taper == 0.0 {
            return Ok(ccw);
        }
        let segs: Option<Vec<Seg2>> = offset_loop(&ccw.lp, at * taper.det_tan())?.into_iter().collect();
        let segs = segs.ok_or_else(|| crate::sweeps::refuse("draft extrusion that starts before its profile where the taper closes a side"))?;
        Ok(NumberedLoop { lp: Loop2 { segs }, from: ccw.from })
    };
    let outer = section(&joined.outer, from, taper)?;
    let draft = (taper != 0.0).then_some(crate::sweeps::Draft { taper, foot, corner });
    if joined.holes.is_empty() {
        return crate::sweeps::extrude(plane, &crate::sweeps::pieces([&outer]), Some(region), from * sign, to - from, sign, draft);
    }
    let Some(draft) = draft else {
        return Err(KernelError::Invalid("a tapered extrusion needs a taper".into()));
    };
    let holes: Vec<NumberedLoop> = joined.holes.iter().map(|h| section(h, from, -taper)).collect::<Result<_>>()?;
    let all: Vec<NumberedLoop> = std::iter::once(outer.clone()).chain(holes.iter().map(|h| h.oriented(true))).collect();
    crate::sweeps::extrude_drafted_with_holes(
        plane,
        &crate::sweeps::pieces([&outer]),
        &holes.iter().map(|h| crate::sweeps::pieces([h])).collect::<Vec<_>>(),
        &crate::sweeps::pieces(all.iter()),
        from * sign,
        to - from,
        sign,
        draft,
    )
}

/// A planar region on `plane` as one open sheet face (`scx_make::sheet`): the outer loop
/// counter-clockwise and the holes clockwise, its normal the sketch's.
pub fn planar_face_record(plane: &Plane, r: &Region2) -> Result<scx_brep::Brep> {
    if !frame_ok(plane) {
        return Err(KernelError::Invalid("the face's plane is not finite and orthonormal".into()));
    }
    region_ok(r)?;
    let region = crate::prism::loose::checked(r, scx_num::units::Resolution::default())?;
    let v = |p: Vec3| scx_num::vector3d::Vec3::new(p.x, p.y, p.z);
    let frame =
        scx_num::frame::Frame::new(scx_num::vector3d::Point3::new(plane.origin.x, plane.origin.y, plane.origin.z), v(plane.normal()), v(plane.x))
            .ok_or_else(|| KernelError::Invalid("the face's plane is not finite and orthonormal".into()))?;
    crate::scx::with_cx(|cx| scx_make::sheet(&[region], &frame, cx))
        .map(|made| made.body)
        .map_err(|e| KernelError::Failed(format!("profile face: {e}")))
}

/// A solid loft through two or more planar sections (outer loops only), built by scx
/// (`scx_make::loft::loft`), which matches the sections itself: every section wound alike, cut
/// where another's lone vertices land, circles split at their neighbour's directions. Each wall
/// is named by the section segments it runs over (`LoftFaces::sources`), numbered section after
/// section in the order given; the first section's cap is the start cap.
///
/// Here every segment is a curve of its own: each matched piece is skinned at its own parameter
/// (`scx_make::loft::loft_piecewise`, solidcore's plain skin). [`loft_regions_joined`] and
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
/// through every section's curve; `scx_make::loft::loft_rails`), `fit` saying how they reshape
/// the sections between. Without rails, the plain loft.
pub fn loft_with_rails(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    loft_with_rails_by(sections, None, rails, fit, &LoftShape::default())
}

/// [`loft_with_rails`] where the pieces of one drawn curve are one curve for the loft (#17014):
/// `joins` as [`LoftJoins`] says (`scx_make::loft::Section::with_joins`).
pub fn loft_with_rails_joined(sections: &[(Plane, Loop2)], joins: &[bool], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    loft_with_rails_by(sections, Some(joins), rails, fit, &LoftShape::default())
}

/// [`loft_with_rails_joined`] with its shape control (#16528): `shape`'s connectors pair across
/// the sections (`scx_make::loft::Loft::with_connectors`), and its ends leave as it says (an end
/// angle or strength refused with rails; ends above g0 taken along one or two rails, #7830).
pub(crate) fn loft_with_rails_shaped(
    sections: &[(Plane, Loop2)],
    joins: &[bool],
    rails: &[Vec<Vec3>],
    fit: RailFit,
    shape: &LoftShape,
) -> Result<Body> {
    loft_with_rails_by(sections, Some(joins), rails, fit, shape)
}

/// The refusal of shape control on a loft whose sections' pieces each go as a curve of their own.
fn refuse_shape_unjoined(joins: LoftJoins, shape: &LoftShape) -> Result<()> {
    if joins.is_none() && !shape.is_plain() {
        return Err(KernelError::Invalid("a loft's connectors and end angles need its sections' runs of one curve".into()));
    }
    Ok(())
}

/// The sections as scx's, in the order given, each with its runs of one drawn curve where
/// `joins` gives them (flag `base + i` for segment `i` of a section whose segments are numbered
/// from `base`).
fn loft_sections(sections: &[(Plane, Loop2)], joins: LoftJoins) -> Result<Vec<scx_make::loft::Section>> {
    let mut base = 0;
    let mut out = Vec::with_capacity(sections.len());
    for (plane, lp) in sections {
        let mut s = loft_shape::section_of(plane, &lp.segs)?;
        if let Some(flags) = joins {
            s = s.with_joins((0..lp.segs.len()).map(|i| flags.get(base + i).copied().unwrap_or(false)).collect());
        }
        base += lp.segs.len();
        out.push(s);
    }
    Ok(out)
}

/// The loft's connectors and ends as scx takes them, the sections in the order given.
pub(crate) fn loft_how(shape: &LoftShape) -> Result<scx_make::loft::Loft> {
    let (connectors, _) = loft_shape::Pins { connectors: &shape.connectors, guides: &[] }.ops(false);
    let mut how = loft_shape::loft_by(shape.angle_rule).with_connectors(connectors);
    if let Some([a, b]) = shape.ends(false)? {
        how = how.with_ends(a, b);
    } else if !shape.leaves_default() {
        let [a, b] = shape.leaves(false)?;
        how = how.with_ends(scx_make::loft::LoftEnd::Leave(a), scx_make::loft::LoftEnd::Leave(b));
    }
    Ok(how)
}

/// scx's refusal of a solid loft in the app's words.
fn loft_error(e: scx_make::MakeError, count: usize) -> KernelError {
    if let scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(r)) = &e {
        return loft_shape::refusal(r, count, false);
    }
    if let Some(k) = loft_shape::leave_refused(&e, false) {
        return k;
    }
    loft_shape::make_error("loft", e)
}

/// [`loft_error`] of a loft along the guide rails `rails`, which says how far a rail misses a
/// section ([`loft_shape::rail_off_section`]).
fn railed_loft_error(e: scx_make::MakeError, sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>]) -> KernelError {
    let given: Vec<(&Plane, &[Seg2])> = sections.iter().map(|(p, l)| (p, l.segs.as_slice())).collect();
    loft_shape::rail_off_section(&e, &given, rails, false).unwrap_or_else(|| loft_error(e, sections.len()))
}

/// The loft's sections checked as a loft takes them: 2…50, none empty or too large, no two
/// neighbours in one plane.
fn loft_sections_ok(sections: &[(Plane, Loop2)]) -> Result<()> {
    loft_reversed(sections)?;
    for (plane, lp) in sections {
        if !frame_ok(plane) {
            return Err(KernelError::Invalid("a loft section's frame is not finite and orthonormal".into()));
        }
        if lp.segs.is_empty() || lp.segs.len() > MAX_SEGS || !lp.segs.iter().all(seg_ok) {
            return Err(KernelError::Invalid("a loft section is empty, too large or not finite".into()));
        }
    }
    Ok(())
}

/// scx's rail fit. scx warps along three or more rails one way only, square to them, for new and
/// saved lofts alike (#36339, decision 115), so the saved lofts' leaning warp is the same fit.
const fn rail_fit(fit: RailFit) -> scx_make::RailFit {
    match fit {
        RailFit::Scale | RailFit::LeaningWarp => scx_make::RailFit::Scale,
        RailFit::Stretch => scx_make::RailFit::Stretch,
    }
}

fn loft_with_rails_by(sections: &[(Plane, Loop2)], joins: LoftJoins, rails: &[Vec<Vec3>], fit: RailFit, shape: &LoftShape) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_with_rails");
    refuse_shape_unjoined(joins, shape)?;
    loft_sections_ok(sections)?;
    if !rails.is_empty() {
        crate::sweeps::check_rail_count(rails.len())?;
        shape.refuse_angle_with_rails(rails.len())?;
        shape.refuse_ends_with_many_rails(rails.len())?;
        if rails.len() > 2 && !shape.connectors.is_empty() {
            return Err(loft_shape::refuse_many_rails());
        }
    }
    let given = loft_sections(sections, joins)?;
    let how = loft_how(shape)?;
    let drawn = rails;
    let rails = drawn.iter().map(|r| loft_shape::rail_curve(r, sections.first().map(|(p, _)| p))).collect::<Result<Vec<_>>>()?;
    let fit = rail_fit(fit);
    let made = crate::scx::with_cx(|cx| {
        if rails.is_empty() && joins.is_none() {
            // Every segment a curve of its own (no joins, so no shape control either): each
            // matched piece skinned at its own parameter, as solidcore's plain skin
            // (`smlib_sweeps::loft`) builds it.
            scx_make::loft::loft_piecewise(&given, cx)
        } else if rails.is_empty() {
            scx_make::loft::loft(&given, &how, cx)
        } else {
            let size = loft_shape::sections_size(sections.iter().map(|(p, l)| (p, l.segs.as_slice())));
            let tolerance = loft_shape::rail_tolerance(cx, size)?;
            scx_make::loft::loft_rails(&given, &how, &rails, fit, tolerance, cx)
        }
    })
    .map_err(|e| railed_loft_error(e, sections, drawn))?;
    let counts: Vec<usize> = sections.iter().map(|(_, l)| l.segs.len()).collect();
    loft_shape::loft_body(made, &counts)
}

/// A loft through the closed planar `sections`, in order, closing at `apex` past the last (main's
/// `loft_sections_to_point`, #15860; `scx_make::loft::loft_to_point`, or
/// `scx_make::loft::loft_rails_to_point` along guide `rails` that run through every section to the
/// apex): scx matches the sections as
/// a plain loft's, `joins` as [`LoftJoins`] says (each drawn curve one wall). The first section is
/// the base: its cap is the start cap and the walls are named after its segments.
///
/// `point_first`: the point was picked first and the sections run last picked first, which only a
/// refusal of a rail reads, to name a section by its number as picked (#36713).
///
/// # Errors
/// As [`loft_with_rails`], and an apex in the base's plane or not past the last section.
pub fn loft_sections_to_point(
    sections: &[(Plane, Loop2)],
    joins: &[bool],
    apex: Vec3,
    rails: &[Vec<Vec3>],
    fit: RailFit,
    point_first: bool,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_sections_to_point");
    let (plane, base) = match sections {
        [] => return Err(KernelError::Invalid("loft to a point: no section".into())),
        [(plane, base)] => return crate::helix::loft_to_point_with_rails(plane, base, apex, rails, fit),
        [(plane, base), ..] => (plane, base),
    };
    loft_sections_ok(sections)?;
    if !apex.is_finite() {
        return Err(KernelError::Invalid("loft to a point: bad section or apex".into()));
    }
    crate::helix::apex_above(plane, apex)?;
    if !rails.is_empty() {
        crate::sweeps::check_rail_count(rails.len())?;
    }
    let given = loft_sections(sections, joins.contains(&true).then_some(joins))?;
    let end = scx_num::vector3d::Point3::new(apex.x, apex.y, apex.z);
    let drawn = rails;
    let rails = drawn.iter().map(|r| loft_shape::rail_curve(r, Some(plane))).collect::<Result<Vec<_>>>()?;
    let fit = rail_fit(fit);
    let made = crate::scx::with_cx(|cx| {
        if rails.is_empty() {
            return scx_make::loft::loft_to_point(&given, end, scx_make::loft::LoftEnd::Free, cx);
        }
        let size = loft_shape::sections_size(sections.iter().map(|(p, l)| (p, l.segs.as_slice())));
        let tolerance = loft_shape::rail_tolerance(cx, size)?;
        scx_make::loft::loft_rails_to_point(&given, end, &rails, fit, tolerance, cx)
    })
    .map_err(|e| match &e {
        scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(scx_make::loft::LoftRefusal::ApexNotAhead)) => {
            KernelError::Invalid("loft to a point: the point must lie past the last section, on the side away from the section before it".into())
        }
        // The point is the list's first section, so the numbers run from the other end.
        _ if point_first => {
            let given: Vec<(&Plane, &[Seg2])> = sections.iter().map(|(p, l)| (p, l.segs.as_slice())).collect();
            loft_shape::rail_off_section(&e, &given, drawn, true)
                .or_else(|| loft_shape::rail_refusal(&e, sections.len() + 1, true))
                .unwrap_or_else(|| loft_error(e, sections.len()))
        }
        _ => railed_loft_error(e, sections, drawn),
    })?;
    // Named after the base's segments alone, as a loft of one profile to a point.
    loft_shape::loft_body(made, &[base.segs.len()])
}

/// The end frames of the loft [`loft_with_rails_shaped`] builds through `sections` without rails
/// ([`crate::loft_end_frames`]): scx's frames (`scx_make::loft::loft_end_frames`) at the middle
/// of each end section's first curve, in the order the sections are given.
pub(crate) fn loft_end_frames(sections: &[(Plane, Loop2)], joins: &[bool], shape: &LoftShape) -> Result<[crate::LoftEndFrame; 2]> {
    loft_sections_ok(sections)?;
    let given = loft_sections(sections, Some(joins))?;
    let how = loft_how(shape)?;
    let middle = scx_make::loft::SectionPoint { segment: 0, fraction: 0.5 };
    let frames =
        crate::scx::with_cx(|cx| scx_make::loft::loft_end_frames(&given, &how, [middle; 2], cx)).map_err(|e| loft_error(e, sections.len()))?;
    Ok(frames.map(crate::LoftEndFrame::of))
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
pub(crate) fn loft_regions_shaped(sections: &[(Plane, Region2)], joins: &[bool], shape: &LoftShape) -> Result<Body> {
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
    if holes > 128 || sections.iter().any(|(_, r)| numbered::profile_loops(std::slice::from_ref(r)).map(|l| l.segs.len()).sum::<usize>() > MAX_SEGS) {
        return Err(KernelError::Invalid("too many loops or segments in a loft section".into()));
    }
    for (_, r) in sections {
        region_ok(r)?;
    }
    if holes == 0 {
        let outlines: Vec<(Plane, Loop2)> = sections.iter().map(|(p, r)| (*p, r.outer.clone())).collect();
        return loft_with_rails_by(&outlines, joins, &[], RailFit::Scale, shape);
    }
    if !shape.connectors.is_empty() {
        return Err(loft_shape::refuse_holes());
    }
    if !shape.leaves_default() {
        return Err(loft_shape::refuse_angle_holes());
    }
    if !shape.free_ends() {
        return Err(KernelError::Invalid("not supported yet: an end above g0 on a loft whose sections have holes: set both ends to g0".into()));
    }
    let regions: Vec<Region2> = sections.iter().map(|(_, r)| r.clone()).collect();
    let mut numbered = numbered::number_regions(&regions);
    pair_holes(sections, &mut numbered)?;
    // Each loop matched across the sections as scx's loft matches it
    // (`scx_make::loft::matched_sections`), then lofted through the matched segments in every
    // section (`scx_make::loft::loft_capped_loops`), hole `k` of each section to hole `k` of the
    // next, capped by the end sections' planes. `from[s][l][j]`: the profile numbers matched
    // segment `j` of loop `l` in section `s` runs over.
    let mut loops: Vec<Vec<Vec<scx_make::PatchSide>>> = vec![Vec::with_capacity(holes + 1); sections.len()];
    let mut from: Vec<Vec<Vec<Vec<usize>>>> = vec![Vec::with_capacity(holes + 1); sections.len()];
    for l in 0..=holes {
        let given = sections
            .iter()
            .zip(&numbered)
            .map(|((plane, _), r)| r.loops().nth(l).map(|lp| (*plane, lp)).ok_or_else(|| KernelError::Invalid("missing loft hole".into())))
            .collect::<Result<Vec<_>>>()?;
        let scx_sections = given
            .iter()
            .map(|(plane, lp)| {
                let s = loft_shape::section_of(plane, &lp.lp.segs)?;
                Ok(match joins {
                    Some(flags) => s.with_joins(
                        (0..lp.lp.segs.len()).map(|i| lp.numbers(i).first().and_then(|n| flags.get(*n)).copied().unwrap_or(false)).collect(),
                    ),
                    None => s,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // The matching alone: sections with holes take no end angle.
        let how = loft_shape::loft_by(shape.angle_rule);
        let matched =
            crate::scx::with_cx(|cx| scx_make::loft::matched_sections(&scx_sections, &how, &[], cx)).map_err(|e| loft_error(e, sections.len()))?;
        if matched.len() != sections.len() {
            return Err(KernelError::Failed("loft: scx matched another number of sections".into()));
        }
        for (s, (m, (_, lp))) in matched.iter().zip(&given).enumerate() {
            let segs = matched_segs(m)?;
            let plane = frame_plane(&m.frame)?;
            loops[s].push(crate::surfaces::patch_sides(&crate::surfaces::chain_curves(&plane, &segs)?));
            from[s].push(m.sources.iter().map(|given| given.iter().flat_map(|i| lp.numbers(*i).iter().copied()).collect()).collect());
        }
    }
    let degree = (sections.len() - 1).min(3);
    let made = crate::scx::with_cx(|cx| scx_make::loft::loft_capped_loops(&loops, degree, cx)).map_err(|e| loft_error(e, sections.len()))?;
    crate::validation::loft_warnings(&made.warnings());
    // Each wall from the profile segments of the matched segments it covers.
    let mut roles: crate::surfaces::Roles = std::collections::HashMap::new();
    let mut name = |face: scx_brep::FaceId, sources: &[scx_make::loft::SectionCurve], l: usize| {
        let list = roles.entry(face).or_default();
        for c in sources {
            let numbers = from.get(c.section).and_then(|s| s.get(l)).and_then(|lp| lp.get(c.curve));
            list.extend(numbers.into_iter().flatten().map(|n| crate::history::FaceOrigin::Profile { segment: *n }));
        }
    };
    for w in &made.faces.walls {
        name(w.face, &w.sources, 0);
    }
    for (h, sheet) in made.faces.holes.iter().enumerate() {
        for w in &sheet.faces {
            name(w.face, &w.sources, h + 1);
        }
    }
    for (end, cap) in made.faces.caps.iter().enumerate() {
        if let Some(f) = cap {
            roles.entry(*f).or_default().push(crate::history::FaceOrigin::Cap { end: end == 1 });
        }
    }
    Ok(crate::surfaces::fresh(made.body, &roles, &[]))
}

/// A matched section's segments as SolidCraft's, one each: matching cuts lines, arcs, cubics and
/// conics into their own kinds, so an ellipse arc (several conics) is not met.
fn matched_segs(m: &scx_make::loft::MatchedSection) -> Result<Vec<Seg2>> {
    m.segments
        .iter()
        .map(|s| match s.to_loose().as_slice() {
            [one] => Ok(crate::scx_values::of_loose_seg(one)),
            _ => Err(KernelError::Failed("loft: scx matched a segment SolidCraft holds as more than one".into())),
        })
        .collect()
}

/// The plane of a frame scx's loft reads a section in.
fn frame_plane(f: &scx_num::frame::Frame) -> Result<Plane> {
    let v = |u: scx_num::vector3d::Vec3| Vec3::from(u.to_array());
    Plane::new(Vec3::from(f.origin().to_array()), v(f.x().into()), v(f.y().into()))
        .ok_or_else(|| KernelError::Failed("loft: a matched section's frame is not a plane".into()))
}

/// The holes of each section after the first put in the order of the holes they continue: each
/// paired with the hole of the section before nearest its place relative to the outline (its
/// centroid's offset from the outline's, over the outline's size). A hole with no unique nearest
/// partner is refused.
fn pair_holes(sections: &[(Plane, Region2)], numbered: &mut [crate::numbered::NumberedRegion]) -> Result<()> {
    let mut previous: Vec<Vec3> = Vec::new();
    for ((p, _), r) in sections.iter().zip(numbered.iter_mut()) {
        let centre = r.outer.lp.centroid();
        let scale = r.outer.lp.signed_area().abs().sqrt().max(1e-9);
        let position = |l: &crate::numbered::NumberedLoop| {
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
    Ok(())
}

/// Whether the loft through `sections` runs against the order given: the step from the first
/// section's centre to the last's has a negative largest component. Checked with it: 2…50
/// sections, none empty or too large, and no two neighbours in one plane (no volume between).
pub(crate) fn loft_reversed(sections: &[(Plane, Loop2)]) -> Result<bool> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(KernelError::Invalid("a loft needs 2…50 sections".into()));
    }
    let n = sections.iter().map(|(_, l)| l.segs.len()).max().unwrap_or(0);
    if n == 0 || n > MAX_SEGS {
        return Err(KernelError::Invalid("empty section".into()));
    }
    let centre = |(p, l): &(Plane, Loop2)| p.to_world(l.centroid());
    // Two consecutive sections in one plane span no volume between them.
    for (i, w) in sections.windows(2).enumerate() {
        let (a, b) = (&w[0], &w[1]);
        let n = a.0.normal();
        let size = (centre(a) - a.0.origin).len().max((centre(b) - b.0.origin).len()).max(1.0);
        let parallel = n.cross(b.0.normal()).len() < 1e-9;
        let in_plane = (centre(b) - centre(a)).dot(n).abs() < 1e-9 * size;
        if parallel && in_plane {
            return Err(KernelError::Invalid(format!("loft sections {} and {} lie in the same plane (no volume between them)", i + 1, i + 2)));
        }
    }
    let (Some(first), Some(last)) = (sections.first(), sections.last()) else { return Err(KernelError::Invalid("no sections".into())) };
    let step = centre(last) - centre(first);
    let big = [step.x, step.y, step.z].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.0);
    Ok(big < 0.0)
}

/// A 3D path segment for sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathSeg {
    Line {
        a: Vec3,
        b: Vec3,
    },
    /// Arc around `center`, rotating by `angle` about `axis` (right hand) from `a`.
    Arc {
        a: Vec3,
        center: Vec3,
        axis: Vec3,
        angle: f64,
    },
    /// A free-form curve of a sketch (a Bézier or conic piece): `seg` on `plane`.
    Curve {
        plane: Plane,
        seg: Seg2,
    },
    /// A rational Bézier span in space: a span of a drawn 3D sketch spline
    /// ([`crate::PathPiece::Spline`]) or of an edge's curve ([`crate::edge_path`]).
    Bezier(crate::point_path::SpaceBezier),
    /// A helix (scx PF5848, an edge on a helix curve): as an arc, turning `angle` about `axis`
    /// (right hand) round the axis line through `center` from `a`, rising `rise` along the unit
    /// axis per radian turned. Evaluated by scx's closed forms (`scx_paths::PathSeg::Helix`).
    Helix {
        a: Vec3,
        center: Vec3,
        axis: Vec3,
        angle: f64,
        rise: f64,
    },
}

impl PathSeg {
    /// A Bézier span that lies in one plane as the sketch curve on that plane that is the same
    /// curve: its controls within a picometre of the plane, and its weights what a sketch segment
    /// holds (all alike, or a conic's three). `None` for any other span (one that leaves every
    /// plane, or a straight one, which lies in many) and any other segment. (Main's
    /// `PathSpan::flat`, #35311.)
    #[must_use]
    pub fn flat(&self) -> Option<PathSeg> {
        let PathSeg::Bezier(b) = self else {
            return None;
        };
        let points: Vec<Vec3> = b.ctrl().iter().map(|q| q.project()).collect::<Option<_>>()?;
        let a = *points.first()?;
        let wide = |n: &Vec3| n.dot(*n);
        let length = |v: Vec3| v.dot(v).sqrt();
        // The widest triangle the controls make with the first, its normal the plane's.
        let (along, normal) = points
            .iter()
            .flat_map(|p| points.iter().map(move |q| (*p - a, (*p - a).cross(*q - a))))
            .max_by(|(_, m), (_, n)| wide(m).total_cmp(&wide(n)))?;
        let size = points.iter().map(|p| length(*p - a)).fold(0.0, f64::max);
        if length(normal) <= 1e-6 * size * size {
            return None;
        }
        let x = along.normalized()?;
        let n = x.cross(normal.cross(along)).normalized()?;
        let y = n.cross(x).normalized()?;
        if !a.is_finite() {
            return None;
        }
        let plane = Plane { origin: a, x, y };
        let up = x.cross(y);
        if points.iter().any(|p| (*p - a).dot(up).abs() > 1e-9) {
            return None;
        }
        let flat: Vec<Vec2> = points.iter().map(|p| Vec2::new((*p - a).dot(plane.x), (*p - a).dot(plane.y))).collect();
        let weights: Vec<f64> = b.ctrl().iter().map(|q| q.w).collect();
        let first = weights.first()?;
        let alike = weights.iter().all(|w| (w - first).abs() <= 1e-15 * first);
        let seg = match (flat.as_slice(), weights.as_slice()) {
            // (the weights of a conic's ends scaled to one, which only moves its parameter)
            ([a, apex, b], [w0, w1, w2]) => Seg2::Conic { a: *a, apex: *apex, b: *b, w: w1 / (w0 * w2).sqrt() },
            ([p0, p1, p2, p3], _) if alike => Seg2::Cubic { p0: *p0, p1: *p1, p2: *p2, p3: *p3 },
            (ctrl, _) if alike => {
                let mut p = [Vec2::new(0.0, 0.0); solidcraft_values::MAX_BEZIER_CTRL];
                p.get_mut(..ctrl.len())?.copy_from_slice(ctrl);
                Seg2::Bezier { n: u8::try_from(b.degree()).ok()?, p }
            }
            _ => return None,
        };
        Some(PathSeg::Curve { plane, seg })
    }

    /// The helix as scx holds it, whose closed forms evaluate it; `None` for another segment.
    fn scx_helix(&self) -> Option<scx_paths::PathSeg> {
        let PathSeg::Helix { a, center, axis, angle, rise } = *self else { return None };
        let p = |v: Vec3| scx_num::vector3d::Point3::new(v.x, v.y, v.z);
        Some(scx_paths::PathSeg::Helix { a: p(a), centre: p(center), axis: scx_num::vector3d::Vec3::new(axis.x, axis.y, axis.z), angle, rise })
    }

    /// Where the segment starts.
    pub fn start(&self) -> Vec3 {
        match *self {
            PathSeg::Line { a, .. } | PathSeg::Arc { a, .. } | PathSeg::Helix { a, .. } => a,
            PathSeg::Curve { plane, seg } => plane.to_world(seg.start()),
            PathSeg::Bezier(b) => b.start(),
        }
    }

    /// Where the segment ends.
    pub fn end(&self) -> Vec3 {
        match *self {
            PathSeg::Line { b, .. } => b,
            PathSeg::Arc { a, center, axis, angle } => axis.normalized().map_or(a, |k| rotate_about(a, center, k, angle)),
            PathSeg::Curve { plane, seg } => plane.to_world(seg.end()),
            PathSeg::Bezier(b) => b.end(),
            PathSeg::Helix { a, .. } => self.scx_helix().map_or(a, |h| p3(h.end())),
        }
    }

    /// Unit directions of the path where the segment starts and ends.
    pub fn tangents(&self) -> Option<(Vec3, Vec3)> {
        match *self {
            PathSeg::Line { a, b } => {
                let t = (b - a).normalized()?;
                Some((t, t))
            }
            PathSeg::Arc { a, center, axis, angle } => {
                let k = axis.normalized()?;
                let end = rotate_about(a, center, k, angle);
                Some((k.cross(a - center).normalized()?, k.cross(end - center).normalized()?))
            }
            PathSeg::Curve { plane, seg } => {
                Some((plane.dir_to_world(seg.start_tangent()).normalized()?, plane.dir_to_world(seg.end_tangent()).normalized()?))
            }
            PathSeg::Bezier(b) => Some((b.derivative(0.0)?.normalized()?, b.derivative(1.0)?.normalized()?)),
            // scx's unit directions.
            PathSeg::Helix { .. } => {
                let (s, e) = self.scx_helix()?.tangents()?;
                Some((v3(s), v3(e)))
            }
        }
    }

    /// The segment as the rational Bézier span in space that is the same curve on the same
    /// parameter: a sketch cubic, Bézier or conic carried onto its plane (an affine image keeps
    /// the weights). `None` for a line or an arc, which have closed forms of their own, and for a
    /// span that does not evaluate.
    pub(crate) fn space_bezier(&self) -> Option<crate::point_path::SpaceBezier> {
        use solidcraft_geom::bspline::HPoint;
        let PathSeg::Curve { plane, seg } = *self else {
            return match *self {
                PathSeg::Bezier(b) => Some(b),
                _ => None,
            };
        };
        let w = |p: Vec2, weight: f64| HPoint::weighted(plane.to_world(p), weight);
        match seg {
            Seg2::Cubic { p0, p1, p2, p3 } => crate::point_path::SpaceBezier::new(&[w(p0, 1.0), w(p1, 1.0), w(p2, 1.0), w(p3, 1.0)]),
            Seg2::Bezier { n, p } => {
                let ctrl: Vec<HPoint> = p.get(..=usize::from(n))?.iter().map(|q| w(*q, 1.0)).collect();
                crate::point_path::SpaceBezier::new(&ctrl)
            }
            Seg2::Conic { a, apex, b, w: weight } => crate::point_path::SpaceBezier::new(&[w(a, 1.0), w(apex, weight), w(b, 1.0)]),
            Seg2::Line { .. } | Seg2::Arc { .. } => None,
        }
    }

    /// The segment's length: a line's and an arc's in closed form, a free-form span's by its
    /// arc-length integral ([`crate::SpaceBezier::length`]). `None` for a segment that does not
    /// evaluate.
    pub fn length(&self) -> Option<f64> {
        let l = match *self {
            PathSeg::Line { a, b } => a.dist(b),
            PathSeg::Arc { a, center, angle, .. } => a.dist(center) * angle.abs(),
            PathSeg::Curve { plane, seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }) } => return PathSeg::of_sketch(&plane, &seg).length(),
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => self.space_bezier()?.length()?,
            PathSeg::Helix { .. } => self.scx_helix()?.length()?,
        };
        l.is_finite().then_some(l)
    }

    /// The point a fraction `f` (0…1) of the way along the segment by arc length, and the unit
    /// direction of travel there: a line's and an arc's in closed form (an arc's length grows
    /// with its angle), a free-form span's at the parameter where its arc-length integral reaches
    /// that fraction ([`crate::SpaceBezier::along`]). `None` for a segment that does not
    /// evaluate or has no direction.
    pub fn along(&self, f: f64) -> Option<(Vec3, Vec3)> {
        let f = f.clamp(0.0, 1.0);
        match *self {
            PathSeg::Line { a, b } => Some((a.lerp(b, f), (b - a).normalized()?)),
            PathSeg::Arc { a, center, axis, angle } => {
                let k = axis.normalized()?;
                let p = rotate_about(a, center, k, angle * f);
                Some((p, (k.cross(p - center) * angle.signum()).normalized()?))
            }
            PathSeg::Curve { plane, seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }) } => PathSeg::of_sketch(&plane, &seg).along(f),
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => self.space_bezier()?.along(f),
            // scx's point and unit direction.
            PathSeg::Helix { .. } => {
                let (p, t) = self.scx_helix()?.along(f)?;
                Some((p3(p), v3(t)))
            }
        }
    }

    /// The segment the other way round.
    pub fn reversed(&self) -> PathSeg {
        match *self {
            PathSeg::Line { a, b } => PathSeg::Line { a: b, b: a },
            PathSeg::Arc { center, axis, angle, .. } => PathSeg::Arc { a: self.end(), center, axis: axis * -1.0, angle },
            PathSeg::Curve { plane, seg } => PathSeg::Curve { plane, seg: seg.reversed() },
            PathSeg::Bezier(b) => PathSeg::Bezier(b.reversed()),
            // scx's helix the other way round: from its end, turning back, the rise per radian
            // kept (`scx_paths::PathSeg::reversed`).
            PathSeg::Helix { a, center, axis, angle, rise } => match self.scx_helix().map(|h| h.reversed()) {
                Some(scx_paths::PathSeg::Helix { a, centre, axis, angle, rise }) => {
                    PathSeg::Helix { a: p3(a), center: p3(centre), axis: v3(axis), angle, rise }
                }
                _ => PathSeg::Helix { a, center, axis, angle, rise },
            },
        }
    }

    /// The segment carried by the rigid motion `point` of points and `vector` of directions
    /// (a placement); `None` where a carried span no longer evaluates.
    pub fn mapped(&self, point: impl Fn(Vec3) -> Vec3, vector: impl Fn(Vec3) -> Vec3) -> Option<PathSeg> {
        Some(match *self {
            PathSeg::Line { a, b } => PathSeg::Line { a: point(a), b: point(b) },
            PathSeg::Arc { a, center, axis, angle } => PathSeg::Arc { a: point(a), center: point(center), axis: vector(axis), angle },
            PathSeg::Curve { plane, seg } => PathSeg::Curve { plane: Plane::new(point(plane.origin), vector(plane.x), vector(plane.y))?, seg },
            PathSeg::Bezier(b) => PathSeg::Bezier(b.mapped(point)?),
            // A rigid motion keeps the turn and the rise along the carried axis.
            PathSeg::Helix { a, center, axis, angle, rise } => PathSeg::Helix { a: point(a), center: point(center), axis: vector(axis), angle, rise },
        })
    }

    /// A sketch segment on `plane` as the path segment that is the same curve: a line, an arc
    /// about the plane's normal, or the free curve on its plane.
    pub fn of_sketch(plane: &Plane, s: &Seg2) -> PathSeg {
        let w = |p: Vec2| plane.to_world(p);
        match *s {
            Seg2::Line { a, b } => PathSeg::Line { a: w(a), b: w(b) },
            Seg2::Arc { center, sweep, .. } => {
                PathSeg::Arc { a: w(s.start()), center: w(center), axis: plane.normal() * sweep.signum(), angle: sweep.abs() }
            }
            Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => PathSeg::Curve { plane: *plane, seg: *s },
        }
    }

    /// The path with each free-form curve as the lines of its polyline within 0.01 mm, as the
    /// sheet sweeps follow it.
    pub fn flattened(path: &[PathSeg]) -> Vec<PathSeg> {
        path.iter()
            .flat_map(|s| match *s {
                PathSeg::Curve { plane, seg } => {
                    seg.polyline(1e-2).windows(2).map(|q| PathSeg::Line { a: plane.to_world(q[0]), b: plane.to_world(q[1]) }).collect()
                }
                _ => vec![*s],
            })
            .collect()
    }

    /// Which segment of `path` holds the point nearest `q`, and how far (0…1) along it: the one
    /// search a sweep uses to start where its profile is. `None` for no segments.
    pub fn nearest(path: &[PathSeg], q: Vec3) -> Option<(usize, f64)> {
        crate::sweeps::nearest_on_chain(path, q)
    }

    /// The unit normal of a plane the whole path lies in, within `tol` radians of its size
    /// (`scx_curve::plane_of`, proved from the segments' hulls). `None` for a path that leaves
    /// every plane, has no direction, or is straight (it lies in many planes).
    pub fn plane_normal(path: &[PathSeg], tol: f64) -> Option<Vec3> {
        let curves: Vec<(scx_curve::Curve, [f64; 2])> = path.iter().map(crate::scx::ops::sweeps::path_curve).collect::<Result<_>>().ok()?;
        let pieces: Vec<(&scx_curve::Curve, scx_num::extent1d::Extent1d)> =
            curves.iter().map(|(c, [a, b])| scx_num::extent1d::Extent1d::new(*a, *b).map(|e| (c, e))).collect::<Option<_>>()?;
        let start = path.first()?.start();
        let size = path.iter().flat_map(|s| s.points_after_start(1e-3)).map(|q| (q - start).len()).fold(0.0, f64::max);
        let found = scx_curve::plane_of::plane_of(&pieces, (tol * size).max(1e-12)).ok()??;
        let n = found.normal.as_vec();
        Some(Vec3::new(n.x, n.y, n.z))
    }

    /// Points along the segment (an arc within `tol` of its chords), without its start.
    pub fn points_after_start(&self, tol: f64) -> Vec<Vec3> {
        match *self {
            PathSeg::Line { b, .. } => vec![b],
            PathSeg::Curve { plane, seg } => seg.polyline(tol).into_iter().skip(1).map(|q| plane.to_world(q)).collect(),
            PathSeg::Bezier(b) => b.polyline(tol),
            // scx's exact points of the helix (`scx_paths::PathSeg::points_after_start`).
            PathSeg::Helix { .. } => self.scx_helix().map(|h| h.points_after_start(tol).into_iter().map(p3).collect()).unwrap_or_default(),
            PathSeg::Arc { a, center, axis, angle } => {
                let Some(k) = axis.normalized() else { return vec![a] };
                let r = (a - center).len();
                let step = if r > tol { 2.0 * (1.0 - tol / r).det_acos() } else { angle.abs() };
                let n = ((angle.abs() / step.max(1e-6)).ceil() as usize).clamp(1, 512);
                (1..=n).map(|i| rotate_about(a, center, k, angle * i as f64 / n as f64)).collect()
            }
        }
    }

    /// [`PathSeg::points_after_start`], with the exact points at which the segment crosses the
    /// `planes` (an origin and a normal each) between its ends, in order along it (main's #35852):
    /// the same points where it crosses none of them, and for a straight segment.
    pub fn points_after_start_at_planes(&self, tol: f64, planes: &[(Vec3, Vec3)]) -> Vec<Vec3> {
        self.with_plane_crossings(self.points_after_start(tol), planes)
    }

    /// `points`, evenly spaced in the segment's own parameter after its start, the last its end,
    /// with its crossings of `planes`. One a millionth of the segment or less from a point takes
    /// that point's place where it is nearer the plane, but for its end's.
    pub(crate) fn with_plane_crossings(&self, mut points: Vec<Vec3>, planes: &[(Vec3, Vec3)]) -> Vec<Vec3> {
        const SAME: f64 = 1e-6;
        let steps = points.len();
        let mut at: Vec<(f64, Vec3, (Vec3, Vec3))> =
            planes.iter().flat_map(|&(o, n)| self.plane_crossings(o, n).into_iter().map(move |(t, p)| (t, p, (o, n)))).collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        at.dedup_by(|a, b| a.0 - b.0 <= 1e-9);
        // From the last, so a place found stays the place.
        for (t, p, (origin, normal)) in at.into_iter().rev() {
            let off = |q: Vec3| (q - origin).dot(normal).abs();
            let place = t * steps as f64;
            let near = place.round();
            if (place - near).abs() <= SAME * steps as f64 && near >= 1.0 && near < steps as f64 {
                if let Some(q) = points.get_mut(near as usize - 1).filter(|q| off(p) < off(**q)) {
                    *q = p;
                }
            } else if (place.floor() as usize) < steps {
                points.insert(place.floor() as usize, p);
            }
        }
        points
    }

    /// Where a curved segment meets the plane through `origin` square to `normal` between its ends:
    /// how far along its own parameter (0 to 1) and the point. None for a straight segment, whose
    /// ends give every point of it, one that lies in the plane, and one scx has no exact curve of
    /// or no answer for, which keeps its points as they are.
    fn plane_crossings(&self, origin: Vec3, normal: Vec3) -> Vec<(f64, Vec3)> {
        if matches!(self, PathSeg::Line { .. } | PathSeg::Curve { seg: Seg2::Line { .. }, .. }) {
            return Vec::new();
        }
        let found = crate::scx::ops::sweeps::path_curve(self)
            .map_err(|e| e.to_string())
            .and_then(|(curve, over)| crate::route::curves::plane_parameters(&curve, over, origin, normal).map_err(|e| e.to_string()));
        match found {
            Ok(found) => found.into_iter().filter(|(t, _)| *t > 1e-12 && *t < 1.0 - 1e-12).collect(),
            Err(e) => {
                log::debug!("a rail's crossings of a section's plane: {e}");
                Vec::new()
            }
        }
    }
}

/// An scx point as the kernel's.
fn p3(p: scx_num::vector3d::Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// An scx vector as the kernel's.
fn v3(v: scx_num::vector3d::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// `p` turned by `angle` about the unit axis `k` through `center` (right hand).
pub(crate) fn rotate_about(p: Vec3, center: Vec3, k: Vec3, angle: f64) -> Vec3 {
    let v = p - center;
    let (s, c) = angle.det_sin_cos();
    center + v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c))
}

/// [`sweep_with`] through scx: its curve sweep for the profile turning with the path or only
/// moving along it (orientation parallel), the walls meeting in mitres at the path's corners; a
/// twist, an end scale, guide rails or an orientation direction place the profile at stations
/// along a path without corners ([`crate::sweeps::sweep_controlled`]).
fn swept_with(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &crate::SweepControl) -> Result<Body> {
    ctl.check()?;
    region_ok(region)?;
    if path.is_empty() || path.len() > 1000 {
        return Err(KernelError::Invalid("the path needs 1…1000 segments".into()));
    }
    if path.iter().any(|s| s.tangents().is_none()) {
        return Err(KernelError::Invalid("a path segment has no direction".into()));
    }
    let translate = match ctl.orientation {
        _ if ctl.varies() => return crate::sweeps::sweep_controlled(plane, &oriented(region)?, path, ctl),
        crate::SweepOrientation::Perpendicular => false,
        crate::SweepOrientation::Parallel => true,
        crate::SweepOrientation::Direction(_) => return crate::sweeps::sweep_controlled(plane, &oriented(region)?, path, ctl),
    };
    crate::sweeps::sweep(plane, &crate::sweeps::pieces(oriented(region)?.loops()), path, translate)
}

/// [`sweep_with`] with each run of lines that carry on one another in a straight line one wall,
/// and each run of free-form segments that `one_curve` says are pieces of one curve swept as that
/// curve into one wall (`scx_make::sweep_joined`), as [`extrude_whole_sides`] makes an
/// extrusion's sides. A twist, an end scale, guide rails or an orientation direction sweep a wall
/// per segment of a run, as scx's joined sweep does under laws or rails.
pub fn sweep_whole_sides(
    plane: &Plane,
    region: &Region2,
    path: &[PathSeg],
    ctl: &crate::SweepControl,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_whole_sides");
    ctl.check()?;
    region_ok(region)?;
    if path.is_empty() || path.len() > 1000 {
        return Err(KernelError::Invalid("the path needs 1…1000 segments".into()));
    }
    if path.iter().any(|s| s.tangents().is_none()) {
        return Err(KernelError::Invalid("a path segment has no direction".into()));
    }
    let pieces = whole_side_pieces(&oriented(region)?, one_curve);
    match ctl.orientation {
        _ if ctl.varies() => crate::sweeps::sweep_pieces_controlled(plane, &pieces, path, ctl),
        crate::SweepOrientation::Perpendicular => crate::sweeps::sweep(plane, &pieces, path, false),
        crate::SweepOrientation::Parallel => crate::sweeps::sweep(plane, &pieces, path, true),
        crate::SweepOrientation::Direction(_) => crate::sweeps::sweep_pieces_controlled(plane, &pieces, path, ctl),
    }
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
/// the path (at sharp corners the walls meet in mitres), with sweep options: a twist, an end
/// scale, guide rails or an orientation direction place the profile at stations along the path.
pub fn sweep_with(plane: &Plane, region: &Region2, path: &[PathSeg], ctl: &crate::SweepControl) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_with");
    swept_with(plane, region, path, ctl)
}

/// `n·m` and `m` (`plane`'s normal), refused where the sign of `n·m` is within its rounding:
/// there the line along `n` may run along the plane and never meet it.
fn meeting(n: Vec3, plane: &Plane) -> Result<(f64, Vec3)> {
    let m = plane.x.cross(plane.y);
    let across = n.dot(m);
    let len = |v: Vec3| v.dot(v).sqrt();
    let n_1 = n.x.abs() + n.y.abs() + n.z.abs();
    let rounding = 5.0 * f64::EPSILON * (len(n) * len(m) + n_1 * len(plane.x) * len(plane.y));
    if across.abs() > rounding { Ok((across, m)) } else { Err(KernelError::Invalid("the plane runs along the extrusion".into())) }
}

/// A plane's level above a sketch, `at0 + slope · q` at sketch point `q`.
#[derive(Clone, Copy)]
struct Level {
    at0: f64,
    slope: Vec2,
}

impl Level {
    /// The level above `sketch` of `plane`'s point on the line along `sketch`'s normal through
    /// each sketch point.
    fn of(sketch: &Plane, plane: &Plane) -> Result<Level> {
        let n = sketch.x.cross(sketch.y);
        let (across, m) = meeting(n, plane)?;
        let nn = n.dot(n);
        let l = Level {
            at0: (plane.origin - sketch.origin).dot(m) / across * nn,
            slope: Vec2::new(sketch.x.dot(n) - sketch.x.dot(m) / across * nn, sketch.y.dot(n) - sketch.y.dot(m) / across * nn),
        };
        if l.at0.is_finite() && l.slope.x.is_finite() && l.slope.y.is_finite() {
            Ok(l)
        } else {
            Err(KernelError::Invalid("a level that is not finite".into()))
        }
    }

    /// The least and the most of the level over the outer loops of `regions`.
    fn extremes(self, regions: &[Region2]) -> Result<(f64, f64)> {
        let slope = scx_num::vector2d::Vec2::new(self.slope.x, self.slope.y);
        let size = slope.x.det_hypot(slope.y);
        let mut range: Option<(f64, f64)> = None;
        for r in regions {
            if r.outer.segs.is_empty() {
                continue;
            }
            let (lo, hi) = match slope.normalized() {
                Some(d) => {
                    let (lo, hi) =
                        crate::prism::loose::lp(&r.outer)?.extent_along(d, 1e-9).map_err(|e| KernelError::Invalid(format!("profile: {e}")))?;
                    (self.at0 + lo * size, self.at0 + hi * size)
                }
                None => (self.at0, self.at0),
            };
            let (a, b) = range.unwrap_or((lo, hi));
            range = Some((a.min(lo), b.max(hi)));
        }
        match range {
            Some((lo, hi)) if lo.is_finite() && hi.is_finite() => Ok((lo, hi)),
            Some(_) => Err(KernelError::Invalid("a malformed profile segment".into())),
            None => Err(KernelError::Invalid("no outer profile segment".into())),
        }
    }
}

/// Where the line along `sketch`'s normal through `point` meets `plane`, as a level along that
/// normal.
pub fn level_on_plane(sketch: &Plane, point: Vec3, plane: &Plane) -> Result<f64> {
    let n = sketch.x.cross(sketch.y);
    let (across, m) = meeting(n, plane)?;
    let level = (point - sketch.origin).dot(n) + (plane.origin - point).dot(m) / across * n.dot(n);
    if level.is_finite() { Ok(level) } else { Err(KernelError::Invalid("a level that is not finite".into())) }
}

/// How far off a plane a turn's axis may lie and the plane still hold it ([`half_planes_about`]):
/// the axis within this angle (radians) of the plane, its origin within this distance (mm) of it.
/// A sketch line or a placement from a solve is only as exact as the solve: SolidCraft's sketch
/// solver accepts a solution with residuals up to 1e-6 mm, so an axis it holds on a plane can lie
/// that far off it.
pub const HOLDS_AXIS: f64 = 1e-6;

/// A point on each half of `plane` either side of the axis through `origin` along `axis`: where a
/// revolve To the plane can end, one unit off the axis square to it in the plane
/// (`origin ± m̂ × â`, `m` the plane's normal `x × y`). Which it reaches first is the caller's to
/// choose, by the turn's own direction. Refused for an axis or a plane with no direction (not
/// finite, or not longer than 1e-12) and for a plane that does not hold the axis (the axis more
/// than [`HOLDS_AXIS`] radians off the plane, or `origin` more than [`HOLDS_AXIS`] from it).
pub fn half_planes_about(origin: Vec3, axis: Vec3, plane: &Plane) -> Result<[Vec3; 2]> {
    let unit = |v: Vec3| {
        let len = v.dot(v).sqrt();
        (v.is_finite() && len.is_finite() && len > 1e-12).then(|| v * (1.0 / len))
    };
    let (Some(a), Some(m)) = (unit(axis), unit(plane.x.cross(plane.y))) else {
        return Err(KernelError::Invalid("an axis or a plane with no direction".into()));
    };
    if !(origin.is_finite() && a.dot(m).abs() <= HOLDS_AXIS && (origin - plane.origin).dot(m).abs() <= HOLDS_AXIS) {
        return Err(KernelError::Invalid("the plane does not hold the axis".into()));
    }
    let across = m.cross(a);
    Ok([origin + across, origin - across])
}

/// The least and the most level of `plane` above `sketch` over the profiles' outer loops.
pub fn plane_rise(sketch: &Plane, plane: &Plane, regions: &[Region2]) -> Result<(f64, f64)> {
    Level::of(sketch, plane)?.extremes(regions)
}

/// The least and the most of `to`'s level above `sketch` less `from`'s over the profiles' outer
/// loops.
pub fn plane_gap(sketch: &Plane, from: &Plane, to: &Plane, regions: &[Region2]) -> Result<(f64, f64)> {
    let (from, to) = (Level::of(sketch, from)?, Level::of(sketch, to)?);
    Level { at0: to.at0 - from.at0, slope: to.slope - from.slope }.extremes(regions)
}

/// `plane` moved by `by` along `sketch`'s normal.
pub fn plane_raised(sketch: &Plane, plane: &Plane, by: f64) -> Result<Plane> {
    let n = sketch.x.cross(sketch.y);
    let origin = plane.origin + n * by;
    if !(n.is_finite() && n.dot(n) > 0.0 && plane.x.is_finite() && plane.y.is_finite()) {
        return Err(KernelError::Invalid("a frame with no normal or axes that are not finite".into()));
    }
    if !(by.is_finite() && origin.is_finite()) {
        return Err(KernelError::Invalid("a distance or an origin that is not finite".into()));
    }
    Ok(Plane { origin, ..*plane })
}

/// Which side of `from` and of `to` holds what lies between them along `travel`, `true` for the
/// side each plane's normal points to.
pub fn slab_sides(travel: Vec3, from: &Plane, to: &Plane) -> Result<(bool, bool)> {
    Ok((meeting(travel, from)?.0 > 0.0, meeting(travel, to)?.0 < 0.0))
}

/// Positive and negative wing `(start, end)` intervals for a symmetric-offset extrude with
/// clearance `gap` on each side of the symmetry plane and `half` distance per wing.
#[must_use]
pub fn symmetric_offset_intervals(gap: f64, half: f64) -> [(f64, f64); 2] {
    let gap = gap.abs();
    [(gap, gap + half), (-gap - half, -gap)]
}

/// Probe points along both wings of a symmetric-offset extrude, for choosing cut or join.
#[must_use]
pub fn symmetric_offset_probe_points(base: Vec3, n: Vec3, start: f64, d: f64, near_limit: f64) -> [Vec3; 4] {
    let gap = start.abs();
    let half = d.abs() * 0.5;
    let near = (half * 0.5).min(near_limit);
    let mid = half * 0.5;
    let at = |s: f64| base + n * s;
    [at(-start + gap + near), at(-start + gap + mid), at(-start - gap - near), at(-start - gap - mid)]
}
