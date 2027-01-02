//! Operands read at tolerances far apart, made to agree before a boolean where the coarser one
//! allows it (not upstream, tangency-labs/solidcore#3292).
//!
//! A boolean's result takes its operands' larger tolerance: entities the finer operand keeps
//! apart that lie closer than that are one in the result (the two vertices of a short edge
//! merge, its faces' edges run together), and the check refuses the body (`SmFace` test #34,
//! partially coincident edges). A part read from a file at the file's round tolerance
//! (0.01 mm) joined by one with edges of a few microns, such as a letter read finer for its
//! own short edges (`solidcore-step`'s feature tolerance), is the case.
//!
//! The same holds at one vertex: a vertex with a tolerance larger than its body's (an imported
//! corner whose tolerance covers its gap) may hold a whole edge of the other operand, which is
//! then one point in the result, and is squeezed before the boolean (`squeezed_into_balls`).

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use crate::boolean::merge::p4::points_in_face;
use crate::boolean::wall_strips::coaxial_circle_gap;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::RadialSupport;
use crate::curve::from_parameters::zone_tolerance;
use crate::error::{ignored, Result};
use crate::geom::certified::{distance, next_up, UNDERFLOW_ROOT};
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{
    coincidence_reach_3d, coincidence_tol_3d, contact_tol_3d, size_estimate_to_zone_tol_3d,
    xsect_tol_3d, zone_reach_3d, SmallTopoType, GAP_REMEASURE_ULPS, LARGE_SMALL_SIZE_RATIO,
    UNINIT_TOL, USE_DEFAULT, ZONE_TOL_3D,
};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::{calculate_bounding_box as face_box, proved_face_box};
use crate::query::face::p2::face_vertices as outline_vertices;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::edges as brep_edges;
use crate::topology::brep::p2::{
    cover_widest_tolerance, create_missing_uv_trim_curves, set_tolerance as brep_set_tolerance,
    widest_tolerance,
};
use crate::topology::brep::p3::brep_copy;
use crate::topology::brep::p5::combine_coincident_vertices;
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::brep::validation::{
    check_brep, tolerance_too_wide, update_tolerances_after_boolean, CheckLevel, GROWTH_PAST_RATIO,
};
use crate::topology::face::p3::set_tolerance as face_set_tolerance;
use crate::topology::face::p4::vertices as face_vertices;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, Snapshot};

/// How far the rounding of the stored coordinates of `p` and `q` can move `(p - q)` along
/// `direction`, times the length of `direction`. A body moved or turned into place stores each
/// coordinate to an ulp of its own size, so each axis counts by its share of `direction`: a
/// large coordinate square to `direction` moves nothing along it.
fn stored_rounding_along(direction: Point3, p: Point3, q: Point3) -> f64 {
    gamma(12)
        * (direction.x.abs() * (p.x.abs() + q.x.abs())
            + direction.y.abs() * (p.y.abs() + q.y.abs())
            + direction.z.abs() * (p.z.abs() + q.z.abs()))
}

/// Two different drops of a corner on the two straight edges of a planar corner are
/// two places. If both lie in the intersection search bands but past the edges' own
/// coincidence reach, imprinting the corner on either edge can also join it to the
/// other drop. Resolve their separation before any face pair is classified.
fn distinct_corner_feet(k: &Kernel, body: &Brep, other: &Balls, zone: f64) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    // A longer separation already fits the operands' feature resolution.
    let window = zone / FEATURE_MARGIN;
    let index = SpatialIndex::new(
        other
            .by_x
            .iter()
            .map(|(p, _)| Some(Extent3d::from_point(*p))),
    );
    for id in body.vertices().ids() {
        let v = body.vertex(id)?;
        k.check_cancelled("boolean::operand_tolerances::distinct_corner_feet")?;
        for candidate in index.near_point(v.point, window) {
            let Some(&(q, q_zone)) = other.by_x.get(candidate) else {
                continue;
            };
            let apart = distance(v.point, q);
            let separation = apart.value - apart.bound;
            // These are two different native corners even at the intersection search width.
            if !(separation > v.tolerance + q_zone && separation <= window) {
                continue;
            }
            for f in vertex::faces(body, id)? {
                let Some(SurfaceKind::Plane(plane)) =
                    body.face(f)?.surface.as_ref().map(Surface::kind)
                else {
                    continue;
                };
                let position = plane.position();
                let normal = position.z_axis();
                let len = normal.length();
                if !(len.is_finite() && len > 0.0) {
                    continue;
                }
                // A stored vertex can sit off its own face within its tolerance.
                // Both corners must lie on the actual plane to coordinate rounding.
                if ![v.point, q].into_iter().all(|p| {
                    let delta = p - position.origin();
                    let round = gamma(12) * delta.length() + UNDERFLOW_ROOT;
                    // The local offset does not show what a coordinate far from the
                    // origin was rounded by when it was stored.
                    let stored = stored_rounding_along(normal, p, position.origin());
                    delta.dot(normal).abs() <= round * len + stored
                }) {
                    continue;
                }
                let mut feet: Vec<(Point3, f64, f64, f64)> = Vec::new();
                for e in vertex::edges(body, id, Some(f))? {
                    let ed = body.edge(e)?;
                    let Some(CurveKind::Line(support)) = ed.curve.as_ref().map(Curve::kind) else {
                        continue;
                    };
                    // Evaluate both ends about q, retaining the line's native parameterisation.
                    // Subtraction rounds relative to the local offset; constructing a world
                    // foot and then subtracting q would introduce a second, world-sized rounding.
                    let origin = support.line_point() - q;
                    let direction = support.line_vector();
                    let scale = support.line_scale();
                    let endpoint = |t| {
                        let (step, size) = if let Some(step) = support.exact_step_parameter_at(t) {
                            (step, step.abs())
                        } else {
                            let step = support.convert_t_from_nurbs_to_step(t);
                            // The interpolated parameter is lo + offset. |lo| + |offset|
                            // is bounded by 2 |lo| + |step| even if those terms cancel.
                            (step, 2.0 * support.step_interval().min().abs() + step.abs())
                        };
                        (origin + (step * scale) * direction, size)
                    };
                    let (start, start_size) = endpoint(ed.interval.min());
                    let (end, end_size) = endpoint(ed.interval.max());
                    let line = end - start;
                    let len = line.length();
                    let coordinate_error = gamma(32)
                        * (origin.length()
                            + scale.abs() * direction.length() * (start_size + end_size))
                        + UNDERFLOW_ROOT;
                    if len.partial_cmp(&coordinate_error) != Some(core::cmp::Ordering::Greater) {
                        continue;
                    }
                    let from_start = -start;
                    let fraction = from_start.dot(line) / line.dot(line);
                    let rounding =
                        coordinate_error * (1.0 + from_start.length() / (len - coordinate_error));
                    if !(fraction * len > rounding && (1.0 - fraction) * len > rounding) {
                        continue;
                    }
                    let foot = start + fraction * line;
                    let gap = foot.length();
                    let contact = coincidence_tol_3d(k, q_zone, ed.tolerance);
                    // The foot is distinctly off this edge, but the wider intersection
                    // search still includes it (including rounding at the band's end, that
                    // of the stored coordinates too).
                    let stored = stored_rounding_along(foot, support.line_point(), q) / gap;
                    if !(gap - rounding > contact
                        && gap - rounding - stored <= q_zone + ed.tolerance)
                    {
                        continue;
                    }
                    for &(other_foot, other_zone, other_gap, other_error) in &feet {
                        let span = foot.distance(other_foot) - rounding - other_error;
                        if span > coincidence_tol_3d(k, ed.tolerance, other_zone) {
                            smallest = smallest.min(span).min(gap - rounding).min(other_gap);
                        }
                    }
                    feet.push((foot, ed.tolerance, gap - rounding, rounding));
                }
            }
        }
    }
    Ok(smallest)
}

/// The certified boxes of a body's faces ([`proved_face_box`]), each made when first asked for.
struct FaceBoxes<'a> {
    body: &'a Brep,
    scratch: Option<Brep>,
    held: BTreeMap<FaceId, Option<Extent3d>>,
}

impl<'a> FaceBoxes<'a> {
    const fn new(body: &'a Brep) -> Self {
        Self {
            body,
            scratch: None,
            held: BTreeMap::new(),
        }
    }

    /// The box of face `f`, or `None` when none is proved.
    ///
    /// # Errors
    /// A cancellation.
    fn of(&mut self, k: &Kernel, f: FaceId) -> Result<Option<Extent3d>> {
        if let Some(&held) = self.held.get(&f) {
            return Ok(held);
        }
        let made = proved_face_box(k, self.body, f, &mut self.scratch)?;
        self.held.insert(f, made);
        Ok(made)
    }
}

/// Distinct parallel analytic supports introduce a feature even when neither
/// operand has a short edge (a plane just inside a block is the simplest case).
/// Use a lower bound on their separation, excluding supports already coincident
/// at their declared tolerances. Resolving rounding alone would turn tolerated
/// offsets at a curved seam into artificial sliver features.
///
/// Turning a body rounds its stored normals, so two supports that were parallel lean by a
/// rounding, and a tool's face can lean on purpose by a hair. Such a pair counts where the planes
/// stay apart all over `a`'s box, by the least distance between them there
/// ([`least_gap_over`]): read at the box's corners, so a lean takes nothing off along the line
/// the two planes lean about, and the same wherever the planes' origins are stored. Planes that
/// could meet inside the box have no such distance and do not count, whatever their angle.
///
/// A plane goes on past its face: the end caps of two parallel rods 16 mm apart, tilted
/// 1.8e-6 rad, lie on planes 2.9e-5 mm apart, but no piece of either body is that thin. A thin
/// piece or a short edge between the planes has a point of each face at its two ends (their
/// boundaries included), so faces farther apart than the features the operands already resolve
/// make none that needs a finer tolerance. Counted all the same, such rods are joined at a third
/// of their tolerance, and rods whose axes miss by the tolerance they were made to then do not
/// join (#39015). Other bodies combine only at that finer tolerance. So such a pair counts at
/// first and is noted, and an operation that is refused is done again with them left out
/// ([`crate::kernel::FarPlanes`]).
///
/// Two bodies of thousands of flat faces make millions of pairs, nearly all of which either meet
/// among `a`'s vertices or stand no closer than a pair seen before. [`FlatFace::gap_over`] tells
/// those apart from the few that are measured (#18061). Neither kind counts or is noted once it is
/// measured, so passing over them changes nothing.
fn distinct_parallel_planes(k: &Kernel, a: &Brep, b: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    let far_planes = k.contact_readings().far_planes();
    // a clearance this long leaves both tolerances as they are (`tighten_for_clearance`)
    let resolved = 2.0 * a.tolerance().max(b.tolerance()) / FEATURE_MARGIN;
    let (mut a_boxes, mut b_boxes) = (FaceBoxes::new(a), FaceBoxes::new(b));
    let corners = vertex_box(a)?;
    // A body without vertices (a ball) has no such box, and each of its pairs is measured.
    let among = (!corners.is_init()).then(|| Within::of(&corners, corners.mid()));
    let centre = among.map_or(Point3::ZERO, |among| among.centre);
    let (flats, others) = (flat_faces(a, centre)?, flat_faces(b, centre)?);
    // `a`'s box, made for the first pair that needs it, and what it holds seen from `centre`.
    let mut a_box: Option<(Extent3d, Within)> = None;
    for (fa_id, fa) in &flats {
        k.check_cancelled("boolean::operand_tolerances::distinct_parallel_planes")?;
        let (n, len) = (fa.normal, fa.length);
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        for (fb_id, fb) in &others {
            // The two meet among `a`'s vertices, or are nowhere closer than a pair seen before.
            if among.is_some_and(|among| fa.gap_over(fb, &among)[1] < 0.0)
                || a_box.is_some_and(|(_, all)| fa.gap_over(fb, &all)[0] >= smallest)
            {
                continue;
            }
            k.work_counters.add_flat_face_pair();
            let (m, delta) = (fb.normal, fb.origin - fa.origin);
            let gap = delta.dot(n).abs() / len;
            // Three subtractions, three products, two additions and division;
            // gamma(12) also covers normal length and the final subtraction.
            let round = gamma(12) * (fa.origin.length() + fb.origin.length()) + UNDERFLOW_ROOT;
            let mut separation = gap - round;
            // An offset inside either face's declared coincidence reach is
            // already one place, not a feature to resolve more finely. In
            // particular, tightening to a fraction of such an offset would
            // invalidate the absorbed vertex balls used at curved seams.
            let size = fa.origin.length().max(fb.origin.length());
            let coincidence = coincidence_reach_3d(k, fa.tolerance, fb.tolerance, size);
            // Planes that lean: the least gap over the box, not the gap at `b`'s origin.
            if n.cross(m).length() != 0.0 {
                let m_len = fb.length;
                if !(m_len.is_finite() && m_len > 0.0) {
                    continue;
                }
                let (n, m) = (n * (1.0 / len), m * (1.0 / m_len));
                let (offset, q) = (delta.dot(n), fb.origin);
                // Every vertex lies in the box, so planes that come within the coincidence reach
                // over the vertices' box come within it over the box too, which then is not made.
                if !corners.is_init()
                    && least_gap_over(&corners, n, m, offset, q) - round <= coincidence
                {
                    continue;
                }
                let (a_box, _) = if let Some(made) = a_box {
                    made
                } else {
                    let made = calculate_bounding_box(k, a, BoundingBoxOptions::default())?;
                    *a_box.insert((made, Within::of(&made, centre)))
                };
                separation = least_gap_over(&a_box, n, m, offset, q) - round;
            }
            if !(separation > coincidence && separation < smallest) {
                continue;
            }
            // (a face with no proved box is taken as near; asked both ways round, as each rounds
            // for itself and the operands' order must not decide)
            let apart = separation < resolved
                && matches!(
                    (a_boxes.of(k, *fa_id)?, b_boxes.of(k, *fb_id)?),
                    (Some(x), Some(y)) if x.are_disjoint(&y, resolved) || y.are_disjoint(&x, resolved)
                );
            if apart {
                far_planes.note_met();
                if far_planes.left_out() {
                    continue;
                }
            }
            smallest = separation;
        }
    }
    Ok(smallest)
}

/// A box about `centre`, for [`FlatFace::gap_over`].
#[derive(Clone, Copy)]
struct Within {
    centre: Point3,
    /// Half the box's sides.
    half: Vec3,
    /// At least the distance from `centre` to any point of the box.
    reach: f64,
}

impl Within {
    /// The least box about `centre` that holds `b`.
    fn of(b: &Extent3d, centre: Point3) -> Self {
        let (up, down) = (b.max - centre, centre - b.min);
        let half = Vec3::new(up.x.max(down.x), up.y.max(down.y), up.z.max(down.z));
        Self {
            centre,
            half,
            reach: half.x + half.y + half.z,
        }
    }
}

/// A flat face as [`distinct_parallel_planes`] reads it: its plane, tolerance, and how the plane
/// stands to a point all the faces are measured from.
struct FlatFace {
    origin: Point3,
    /// The normal as stored, its length, and the unit normal.
    normal: Vec3,
    length: f64,
    unit: Vec3,
    tolerance: f64,
    /// The height of the common point over the plane, along `unit`.
    height: f64,
    /// The plane's origin's distances from zero and from the common point, which bound the
    /// rounding of `height`.
    far: f64,
}

/// The flat faces of `b`, measured from `centre`.
///
/// # Errors
/// Those of the face walk.
fn flat_faces(b: &Brep, centre: Point3) -> Result<Vec<(FaceId, FlatFace)>> {
    let mut found = Vec::new();
    for f in b.faces().ids() {
        let face = b.face(f)?;
        let Some(SurfaceKind::Plane(plane)) = face.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        let (origin, normal) = (plane.position().origin(), plane.position().z_axis());
        let length = normal.length();
        let unit = normal * (1.0 / length);
        let from = centre - origin;
        let flat = FlatFace {
            origin,
            normal,
            length,
            unit,
            tolerance: face.tolerance,
            height: from.dot(unit),
            far: origin.length() + from.length(),
        };
        found.push((f, flat));
    }
    Ok(found)
}

impl FlatFace {
    /// Bounds of the least distance between this plane and `other`'s over the box `within`, about
    /// the point both are measured from: at least the first, at most the second. Under zero the two
    /// may meet there ([`least_gap_over`], which measures it; this only adds and multiplies, and
    /// takes no root).
    ///
    /// Over a point `x` of the box the signed heights over the two planes differ by
    /// `h_b - h_a + (x - c)·(m - n)`, `c` the common point, which the box's half sides `s` move by
    /// at most `|m - n|·s` taken by axes; where the normals face apart the sum of the heights and of
    /// the normals take the place of the differences. Of two nearly square planes, for which the
    /// roundings may choose either, the bounds hold for both. Each height is read to a few roundings
    /// of `far` and the rest to a few of `reach`; 128 of their sum cover them, those
    /// `least_gap_over` takes off and its caller's.
    fn gap_over(&self, other: &Self, within: &Within) -> [f64; 2] {
        let (n, m, half) = (self.unit, other.unit, within.half);
        let over = |height: f64, lean: Vec3| {
            height.abs() - (lean.x.abs() * half.x + lean.y.abs() * half.y + lean.z.abs() * half.z)
        };
        let same = || over(other.height - self.height, m - n);
        let apart = || over(other.height + self.height, m + n);
        let (facing, slack) = (
            n.dot(m),
            gamma(128) * (self.far + other.far + within.reach) + 2.0 * UNDERFLOW_ROOT,
        );
        let (least, most) = if facing > 1e-6 {
            let gap = same();
            (gap, gap)
        } else if facing < -1e-6 {
            let gap = apart();
            (gap, gap)
        } else {
            let (same, apart) = (same(), apart());
            (same.min(apart), same.max(apart))
        };
        [least - slack, most + slack]
    }
}

/// A cylindrical face: its axis, as a point and a unit direction, its radius and its tolerance.
struct CylinderWall {
    face: FaceId,
    origin: Point3,
    axis: Point3,
    radius: f64,
    tolerance: f64,
}

/// The least and the largest height of `face`'s vertices along `wall`'s axis, from its origin.
fn heights(body: &Brep, face: FaceId, wall: &CylinderWall) -> Result<(f64, f64)> {
    let mut range = (f64::INFINITY, f64::NEG_INFINITY);
    for v in outline_vertices(body, face, false, None)? {
        let height = (body.vertex(v)?.point - wall.origin).dot(wall.axis);
        range = (range.0.min(height), range.1.max(height));
    }
    Ok(range)
}

fn cylinder_walls(k: &Kernel, body: &Brep) -> Result<Vec<CylinderWall>> {
    let mut walls = Vec::new();
    for face in body.faces().ids() {
        k.check_cancelled(OP_DISTINCT_CYLINDERS)?;
        let f = body.face(face)?;
        let Some(SurfaceKind::Cone(cylinder)) = f.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        if !cylinder.is_cylinder_class() {
            continue;
        }
        let position = cylinder.rev().position();
        let axis = position.z_axis();
        let len = axis.length();
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        walls.push(CylinderWall {
            face,
            origin: position.origin(),
            axis: axis * (1.0 / len),
            radius: cylinder.base_radius(),
            tolerance: f.tolerance,
        });
    }
    Ok(walls)
}

const OP_DISTINCT_CYLINDERS: &str = "boolean::operand_tolerances::distinct_parallel_cylinders";

/// Two cylinder walls of about one radius on parallel axes a hair apart, as a rod's through a
/// bore of its own radius: the walls cross in two lines, and between those either one stands
/// inside the other by a crescent, as thick at its middle as the axes are apart, less the
/// difference of the radii on one side. Past the coincidence reach that crescent is a feature,
/// as the slab between two parallel planes is ([`distinct_parallel_planes`]): at the operands'
/// own tolerances one step of the boolean reads the walls as two and the next, at the sum of
/// both tolerances, as one (tangency-labs/solidcore#3745).
///
/// The thinner crescent's thickness, bounded from below: the distance of the axes across them,
/// less the radii's difference, the rounding of the stored coordinates and what a lean of the
/// axes can take off it within `a`'s box. Walls that lie one inside the other all round bound
/// none, and nor do walls that stand too far apart anywhere to ask for a finer zone there: the
/// thicker crescent, the distance and the radii's difference together. Nor do faces whose corners
/// share no height along the axis, as two rods end to end: only their rims lie side by side, and
/// the operands' own tolerances build those. The crescent is that of the whole walls; the faces
/// may bound less of it.
fn distinct_parallel_cylinders(k: &Kernel, a: &Brep, b: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    let theirs = cylinder_walls(k, b)?;
    if theirs.is_empty() {
        return Ok(smallest);
    }
    let coarsest = a.tolerance().max(b.tolerance());
    let asks_for_finer = |apart: f64| zone_tolerance(FEATURE_MARGIN * apart) < coarsest;
    let mut a_box = None;
    for wall in cylinder_walls(k, a)? {
        k.check_cancelled(OP_DISTINCT_CYLINDERS)?;
        for other in &theirs {
            let delta = other.origin - wall.origin;
            let across = (delta - delta.dot(wall.axis) * wall.axis).length();
            let radii = (wall.radius.abs() - other.radius.abs()).abs();
            if !asks_for_finer(across + radii) {
                continue;
            }
            let size = wall.origin.length().max(other.origin.length())
                + wall.radius.abs().max(other.radius.abs());
            // The differences, the product along the axis and its subtraction, the length and
            // the radii each round relative to `size`; the unit axis is held to gamma(12).
            let round = gamma(32) * 2.0 * size + UNDERFLOW_ROOT;
            let reach = coincidence_reach_3d(k, wall.tolerance, other.tolerance, size);
            let mut thickness = across - radii - round;
            // (one that is no thinner than the smallest changes nothing)
            let counts = |thickness: f64| thickness > reach && thickness < smallest;
            if !counts(thickness) {
                continue;
            }
            if wall.axis.cross(other.axis).length() != 0.0 {
                let a_box = match a_box {
                    Some(a_box) => a_box,
                    None => {
                        *a_box.insert(calculate_bounding_box(k, a, BoundingBoxOptions::default())?)
                    }
                };
                let lean = (other.axis - wall.axis)
                    .length()
                    .min((other.axis + wall.axis).length())
                    + gamma(12);
                thickness -= lean * a_box.max_distance_to_point(other.origin);
                if !counts(thickness) {
                    continue;
                }
            }
            let (low, high) = heights(a, wall.face, &wall)?;
            let (other_low, other_high) = heights(b, other.face, &wall)?;
            if high.min(other_high) - low.max(other_low) > reach {
                smallest = thickness;
            }
        }
    }
    Ok(smallest)
}

const OP_SUNK_CYLINDERS: &str = "boolean::operand_tolerances::distinct_sunk_cylinders";
const OP_RESTS_PAST: &str = "boolean::operand_tolerances::rests_past";

/// The sine up to which the plane intersection takes two planes for parallel
/// (`Plane::intersect_with_plane`), so that they can be one.
const PARALLEL_SINE: f64 = 1e-8;

/// The support of a flat or a cylindrical face.
#[derive(Clone, Copy)]
enum Support {
    Flat {
        on: Point3,
        normal: Point3,
    },
    /// `along` is the stretch of the axis the surface covers, from `on`.
    Wall {
        on: Point3,
        axis: Point3,
        radius: f64,
        along: [f64; 2],
    },
}

impl Support {
    fn of(surface: &SurfaceKind) -> Option<Self> {
        match surface {
            SurfaceKind::Plane(plane) => Some(Self::Flat {
                on: plane.position().origin(),
                normal: plane.position().z_axis(),
            }),
            SurfaceKind::Cone(c) if c.is_cylinder_class() => {
                let along = c.rev().anal_uv_domain;
                let place = c.rev().position();
                Some(Self::Wall {
                    on: place.origin(),
                    axis: place.z_axis(),
                    radius: c.base_radius(),
                    along: [along.min().y, along.max().y],
                })
            }
            _ => None,
        }
    }
}

/// The flat and cylindrical faces of `b`.
fn supports(k: &Kernel, b: &Brep, operation: &'static str) -> Result<Vec<(FaceId, Support)>> {
    let mut found = Vec::new();
    for f in b.faces().ids() {
        k.check_cancelled(operation)?;
        if let Some(support) = b
            .face(f)?
            .surface
            .as_ref()
            .and_then(|s| Support::of(s.kind()))
        {
            found.push((f, support));
        }
    }
    Ok(found)
}

/// A cylinder lying along a flat face and crossing it by a depth past the coincidence
/// tolerance leaves a groove, or a ridge, that deep: its two lines on the plane and its lowest
/// line are three places. Up to the sum of the two zone tolerances the imprint's search and the
/// radial sectors still read the plane and the strip between the lines as one, since the two
/// part by no more than the depth anywhere between them, and a difference then keeps the flat
/// face whole. The smallest such depth of a flat face of `flats` and a cylindrical one of
/// `rounds`; infinite where there is none.
///
/// The rim circle at a height along the axis reaches `r cos φ` to either side of its centre,
/// square to the plane, where φ is the axis's angle to it. The depth is that less the centre's
/// distance from the plane, linear along the axis on either side of the plane, so its smallest
/// value over a stretch of the axis is at an end of it. The stretch is the one that both faces'
/// boxes reach: a wall trimmed shorter than its surface, or running on past the flat face, has
/// no groove there. An axis square to the plane has no reach, and no depth.
fn distinct_sunk_cylinders(k: &Kernel, flats: &Brep, rounds: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    let walls = supports(k, rounds, OP_SUNK_CYLINDERS)?;
    if !walls.iter().any(|(_, s)| matches!(s, Support::Wall { .. })) {
        return Ok(smallest);
    }
    let band = flats.tolerance() + rounds.tolerance();
    for (f, flat) in supports(k, flats, OP_SUNK_CYLINDERS)? {
        k.check_cancelled(OP_SUNK_CYLINDERS)?;
        let Support::Flat { on, normal } = flat else {
            continue;
        };
        for &(w, wall) in &walls {
            let Support::Wall {
                on: foot,
                axis,
                radius,
                along,
            } = wall
            else {
                continue;
            };
            let lean = axis.dot(normal);
            let level = (1.0 - lean * lean).max(0.0).sqrt();
            // the least and the greatest depth over a stretch of the axis
            let depths = |ends: [Point3; 2]| {
                let [p, q] = ends.map(|p| (p - on).dot(normal));
                let nearest = if (p < 0.0) == (q < 0.0) {
                    p.abs().min(q.abs())
                } else {
                    0.0
                };
                let farthest = p.abs().max(q.abs());
                [farthest, nearest].map(|h| radius * level - h)
            };
            let largest = |ends: [Point3; 2]| {
                ends.into_iter()
                    .fold(on.length(), |far, p| far.max(p.length()))
                    + radius
            };
            let one_place =
                coincidence_reach_3d(k, flats.face(f)?.tolerance, rounds.face(w)?.tolerance, 0.0);
            // Most pairs are far from it over the whole surface, and need no box.
            let whole = along.map(|h| foot + h * axis);
            let [least, greatest] = depths(whole);
            if !(greatest > one_place && least <= zone_reach_3d(band, largest(whole))) {
                continue;
            }
            let flat_box = face_box(k, flats, f, false)?;
            let wall_box = face_box(k, rounds, w, false)?;
            if flat_box.are_disjoint(&wall_box, band) {
                continue;
            }
            let [flat_from, flat_to] = flat_box.span_along(foot, axis);
            let [wall_from, wall_to] = wall_box.span_along(foot, axis);
            let from = along[0].max(flat_from).max(wall_from);
            let to = along[1].min(flat_to).min(wall_to);
            if from.partial_cmp(&to) != Some(core::cmp::Ordering::Less) {
                continue;
            }
            let ends = [from, to].map(|h| foot + h * axis);
            let size = largest(ends);
            // Unit vectors, two dot products and the reach: under 32 roundings of `size`.
            let depth = depths(ends)[0] - (gamma(32) * size + UNDERFLOW_ROOT);
            let one_place =
                coincidence_reach_3d(k, flats.face(f)?.tolerance, rounds.face(w)?.tolerance, size);
            if !(depth > one_place && depth <= zone_reach_3d(band, size) && depth < smallest) {
                continue;
            }
            // The strip between the two lines: half its width either side of the wall's line
            // farthest across the plane. It has to reach both faces.
            let across = (lean * axis - normal) * (radius / level);
            let [p, q] = ends.map(|p| {
                let side = if (p - on).dot(normal) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                p + side * across
            });
            let strip = Extent3d::from_points(p, q);
            let half_width = (depth * (2.0 * radius - depth)).max(0.0).sqrt() + band;
            if !strip.are_disjoint(&flat_box, half_width)
                && !strip.are_disjoint(&wall_box, half_width)
            {
                smallest = depth;
            }
        }
    }
    Ok(smallest)
}

/// The largest gap at which two flat faces of operands held to `zone` are joined as one: the
/// approximation tolerance, half the zone, within which the plane intersection reads them as
/// coincident, and the rounding of the copies past it.
fn joined_reach(zone: f64, size: f64) -> f64 {
    zone_reach_3d(0.5 * zone, size)
}

/// The least and the greatest distance over `within`, a box of `b`'s face, between two supports
/// that can be one surface: parallel planes, or two cylinders. `None` for any other pair. The
/// plane intersection reads two parallel planes at one point of them, so either distance may be
/// the one it finds; two cylinders are one only where they are along their whole length.
fn apart(a: &Support, b: &Support, within: &Extent3d) -> Option<[f64; 2]> {
    match (*a, *b) {
        (
            Support::Flat { on, normal },
            Support::Flat {
                on: other,
                normal: other_normal,
            },
        ) => {
            let sine = normal.cross(other_normal).length();
            if sine.partial_cmp(&PARALLEL_SINE) != Some(core::cmp::Ordering::Less) {
                return None;
            }
            let mid = within.mid();
            let mid = mid - (mid - other).dot(other_normal) * other_normal;
            let gap = (mid - on).dot(normal).abs();
            let lean = 0.5 * sine * within.size().length();
            Some([gap - lean, gap + lean])
        }
        (
            Support::Wall {
                on, axis, radius, ..
            },
            Support::Wall {
                on: other,
                axis: other_axis,
                radius: other_radius,
                ..
            },
        ) => {
            let off_axis = within
                .span_along(other, other_axis)
                .into_iter()
                .map(|h| (other + h * other_axis - on).cross(axis).length())
                .fold(0.0, f64::max);
            Some([(radius - other_radius).abs() + off_axis; 2])
        }
        _ => None,
    }
}

/// Whether a flat or cylindrical face of `b` rests on one of the same kind of `a` with a gap
/// joined at the zones the operands came with ([`joined_reach`]) and open at `finer`.
fn rests_past(k: &Kernel, a: &Brep, b: &Brep, finer: f64) -> Result<bool> {
    let zone = a.tolerance().max(b.tolerance());
    let boxed = |body: &Brep| -> Result<Vec<(Support, Extent3d)>> {
        supports(k, body, OP_RESTS_PAST)?
            .into_iter()
            .map(|(f, support)| Ok((support, face_box(k, body, f, false)?)))
            .collect()
    };
    let (of_a, of_b) = (boxed(a)?, boxed(b)?);
    for (sa, box_a) in &of_a {
        k.check_cancelled(OP_RESTS_PAST)?;
        for (sb, box_b) in &of_b {
            if box_a.are_disjoint(box_b, zone) {
                continue;
            }
            let Some([least, greatest]) = apart(sa, sb, box_b) else {
                continue;
            };
            let size = box_b.min().length().max(box_b.max().length());
            if least <= joined_reach(zone, size) && greatest > joined_reach(finer, size) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether a cylinder of one of `a` and `b` lies along a flat face of the other and crosses it by
/// more than the coincidence tolerance and no more than the sum of their zones
/// ([`distinct_sunk_cylinders`]): the pairs [`Kernel::set_sunk_cylinders_apart`] is for.
///
/// # Errors
/// Those of the face walks and boxes; a cancellation.
pub fn has_sunk_cylinder(k: &Kernel, a: &Brep, b: &Brep) -> Result<bool> {
    Ok(distinct_sunk_cylinders(k, a, b)?.is_finite()
        || distinct_sunk_cylinders(k, b, a)?.is_finite())
}

/// Works at a zone that keeps a cylinder sunk a hair into a flat face apart from it
/// ([`distinct_sunk_cylinders`]), unless two flat faces, or two cylindrical ones, are in contact
/// only at the zones the operands came with ([`rests_past`]). The finer of those two zones, for the
/// result to go back to ([`CoarserTolerance::back_to`]), where the operands left it.
fn resolve_sunk_cylinders(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<Option<f64>> {
    let depth = distinct_sunk_cylinders(k, a, b)?.min(distinct_sunk_cylinders(k, b, a)?);
    if depth == f64::INFINITY || rests_past(k, a, b, zone_tolerance(FEATURE_MARGIN * depth))? {
        return Ok(None);
    }
    let came = a.tolerance().min(b.tolerance());
    tighten_for_clearance(k, a, b, depth)?;
    Ok((a.tolerance().min(b.tolerance()) < came).then_some(came))
}

/// The least distance from the plane through `q` square to the unit normal `m` of the points
/// of a plane square to the unit normal `n` that lie in the box `within`, `offset` being the
/// height of `q` above that plane along `n`; not positive where the two may meet in the box.
/// Such a point `x` lies at the signed distance `(x - q)·m = -offset + (x - q)·(m - n)` from the
/// plane through `q` (`offset + (x - q)·(m + n)` where the normals face apart), which is affine
/// in `x`. Over the box it takes the values between those at two corners
/// ([`Extent3d::span_along`]), and the least distance is how far that interval lies from zero.
/// A lean so takes nothing off along the line the planes lean about, and the answer does not
/// depend on where `q` lies on its plane. NaN where a value is not finite.
///
/// The rounding: each component of the unit normals is within 4 units in the last place of its
/// size, so over a corner `x` their difference moves the span by at most 8 units of rounding of
/// `|x - q|` (Cauchy-Schwarz). The difference taken is at most √2 long, and its own rounding,
/// the span's differences, products and sums and the sums with `offset` add at most 9 more units
/// of that distance and one of `offset`: 18 units of rounding of the distance from `q` to the
/// box's farthest corner and of `offset`. That of `offset` itself is the caller's.
pub(super) fn least_gap_over(
    within: &Extent3d,
    n: Point3,
    m: Point3,
    offset: f64,
    q: Point3,
) -> f64 {
    let (same, apart) = (m - n, m + n);
    let (at_q, lean) = if same.length() <= apart.length() {
        (-offset, same)
    } else {
        (offset, apart)
    };
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !(at_q.is_finite() && finite(lean) && finite(q) && finite(within.min) && finite(within.max))
    {
        return f64::NAN;
    }
    let [low, high] = within.span_along(q, lean);
    let (near, far) = (at_q + low, at_q + high);
    near.max(-far) - gamma(18) * (within.max_distance_to_point(q) + offset.abs())
}

/// The box of the vertices of `b`; the empty box ([`Extent3d::is_init`]) for a body with none.
///
/// # Errors
/// Those of the vertex walk.
fn vertex_box(b: &Brep) -> Result<Extent3d> {
    let mut corners = Extent3d::new();
    for v in b.vertices().ids().collect::<Vec<_>>() {
        corners.add_point(b.vertex(v)?.point);
    }
    Ok(corners)
}

type CircularRims = BTreeMap<[u64; 3], Vec<(RadialSupport, Point3, f64)>>;
const OP_DISTINCT_RIMS: &str = "boolean::operand_tolerances::distinct_circular_rims";
const OP_GROWN_CORNER: &str = "boolean::operand_tolerances::grown_corner_beside_an_edge";

/// A cap on a cylindrical wall. The wall continues at the rim's radius. On a sphere or
/// another varying-radius support, a radial gap at the cap can close immediately beside it.
fn is_cylindrical_cap_rim(body: &Brep, id: EdgeId, axis: Point3) -> Result<bool> {
    let faces = edge::faces(body, id, None)?;
    let [first, second] = faces.as_slice() else {
        return Ok(false);
    };
    let kind = |face| -> Result<_> { Ok(body.face(face)?.surface.as_ref().map(Surface::kind)) };
    let ((Some(SurfaceKind::Plane(_)), Some(SurfaceKind::Cone(cylinder)))
    | (Some(SurfaceKind::Cone(cylinder)), Some(SurfaceKind::Plane(_)))) =
        (kind(*first)?, kind(*second)?)
    else {
        return Ok(false);
    };
    // The closed circle already supplies the rim plane. A fitted cap plane need not
    // reproduce its normal bit for bit. The finer-zone check validates both face trims.
    let wall_axis = cylinder.rev().position().z_axis();
    Ok(cylinder.is_cylinder_class() && (wall_axis == axis || wall_axis == -axis))
}

/// Closed circular ends of cylindrical walls grouped by their exact centre.
fn circular_rims(k: &Kernel, body: &Brep) -> Result<CircularRims> {
    let mut rims = CircularRims::new();
    for id in body.edges().ids() {
        k.check_cancelled(OP_DISTINCT_RIMS)?;
        let edge = body.edge(id)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        let CurveKind::Ellipse(circle) = curve.kind() else {
            continue;
        };
        let radius = circle.radius();
        if !(circle.is_circle_class() && circle.radius_y == radius && radius > 0.0) {
            continue;
        }
        let (start, end) = edge::start_end_vertices(body, id)?;
        if start.is_none() || start != end {
            continue;
        }
        let axis = circle.position.z_axis();
        if !is_cylindrical_cap_rim(body, id, axis)? {
            continue;
        }
        let Some(radial) = RadialSupport::curve(curve) else {
            continue;
        };
        let center = circle.position.origin();
        let coords = [center.x, center.y, center.z];
        if !coords.into_iter().all(f64::is_finite) {
            continue;
        }
        let key = coords.map(|x| (x + 0.0).to_bits());
        rims.entry(key)
            .or_default()
            .push((radial, axis, edge.tolerance));
    }
    Ok(rims)
}

/// Two concentric rims in one plane are separated everywhere by their radius difference.
/// Where that gap fits inside the imprint's search band, the imprint can put the outer rim on
/// the inner rim's disc and discard the material between them. Lower the working zone only
/// for a positive gap proved after rounding, keeping exact coincidences as contacts.
///
/// A gap within the rounding of the rims' coordinates is a contact too: two evaluations of one
/// point of a rim can differ by [`GAP_REMEASURE_ULPS`] units in the last place of its largest
/// coordinate, so a narrower gap does not tell two places apart, and the operands need not be
/// provable at a zone finer than it. For a pin of radius 2.5 filling a hole 1.07e-12 wider, 3 m
/// from the origin, the attempt halved the trims until its budget was spent, and the operands
/// then kept their zones all the same (#36208).
fn distinct_circular_rims(k: &Kernel, a: &Brep, b: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    let b_rims = circular_rims(k, b)?;
    if b_rims.is_empty() {
        return Ok(smallest);
    }
    for (center, rims) in circular_rims(k, a)? {
        k.check_cancelled(OP_DISTINCT_RIMS)?;
        let Some(other_rims) = b_rims.get(&center) else {
            continue;
        };
        let far = center
            .into_iter()
            .fold(0.0f64, |far, x| far.max(f64::from_bits(x).abs()));
        for (rim, normal, tol) in rims {
            for &(other, other_normal, other_tol) in other_rims {
                k.check_cancelled(OP_DISTINCT_RIMS)?;
                if normal != other_normal && normal != -other_normal {
                    continue;
                }
                let Some((separation, size)) = rim.concentric_separation(other) else {
                    continue;
                };
                // The imprint can find an end vertex within the sum of its tolerance and
                // the source zone, even when the rims themselves are already distinct.
                let reach = coincidence_reach_3d(k, tol, other_tol, size)
                    .max(zone_reach_3d(tol + other_tol, size));
                let largest = far + size;
                let one_place = GAP_REMEASURE_ULPS * (next_up(largest) - largest);
                if separation > one_place && separation <= reach {
                    smallest = smallest.min(separation);
                }
            }
        }
    }
    Ok(smallest)
}

const OP_SMOOTH_CIRCLES: &str = "boolean::operand_tolerances::distinct_smooth_circles";

/// A circle, or an arc of one, with one surface on both its sides, so that the body's boundary
/// runs smoothly across it: a torus's own seam, or the circle a cylinder's wall was split at. Or
/// the end of a cylinder's wall, whatever lies past it.
struct SmoothCircle {
    centre: Point3,
    axis: Point3,
    radius: f64,
    /// Unit directions from the centre: to the edge's start, and square to it, the way the edge
    /// runs.
    along: [Vec3; 2],
    /// The angle the edge covers from its start, a full turn where it is closed.
    span: f64,
    tolerance: f64,
    /// Whether it is the end of a cylinder's wall, a corner of the body.
    end: bool,
}

impl SmoothCircle {
    /// Points of the edge, one in each piece it is cut in by its quarters and by the vertices of
    /// face `f` of `other`. Each side of a wall that goes only part of the way round ends at
    /// vertices of it, so a sector however narrow holds one of the points.
    fn points_beside(&self, other: &Brep, f: FaceId) -> Result<Vec<Point3>> {
        let [first, second] = self.along;
        let mut cuts: Vec<f64> = [0.0, 0.25, 0.5, 0.75, 1.0].map(|at| at * self.span).into();
        for v in face_vertices(other, f, None, false, None)? {
            let out = other.vertex(v)?.point - self.centre;
            let at = det::atan2(out.dot(second), out.dot(first));
            let at = if at < 0.0 { at + TAU } else { at };
            if at < self.span {
                cuts.push(at);
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        let middles = cuts.iter().zip(cuts.iter().skip(1)).map(|(from, to)| {
            let (sin, cos) = det::sin_cos(0.5 * (from + to));
            self.centre + self.radius * (cos * first + sin * second)
        });
        Ok(middles.collect())
    }
}

/// The [`SmoothCircle`]s among the edges of `body`.
fn smooth_circles(k: &Kernel, body: &Brep) -> Result<Vec<SmoothCircle>> {
    let mut found = Vec::new();
    for id in body.edges().ids() {
        k.check_cancelled(OP_SMOOTH_CIRCLES)?;
        let data = body.edge(id)?;
        let Some(curve) = data.curve.as_ref() else {
            continue;
        };
        let CurveKind::Ellipse(circle) = curve.kind() else {
            continue;
        };
        let radius = circle.radius();
        if !(circle.is_circle_class() && circle.radius_y == radius && radius > 0.0) {
            continue;
        }
        // a sheet's own edge has a face on one side only, and so a pair of uses, not two pairs
        if data.edgeuses.len() < 4 {
            continue;
        }
        let centre = circle.position.origin();
        let corner = Point3::new(radius, radius, radius);
        let region = Extent3d::from_points(centre - corner, centre + corner);
        let faces = edge::faces(body, id, None)?;
        let smooth = match faces.as_slice() {
            [_] => true,
            [first, second] => match (&body.face(*first)?.surface, &body.face(*second)?.surface) {
                (Some(first), Some(second)) => {
                    first.same_analytic_surface(second, contact_tol_3d(k), &region) == Some(true)
                }
                _ => false,
            },
            _ => false,
        };
        let mut wall_end = false;
        if !smooth {
            for f in faces {
                wall_end = wall_end || cylinder_radius(body, f)?.is_some();
            }
            if !wall_end {
                continue;
            }
        }
        let at = |at: f64| -> Result<Vec3> {
            let point = curve.evaluate_point(k, data.interval.evaluate(at))?;
            Ok((point - centre) / radius)
        };
        let axis = circle.position.z_axis();
        let (first, early, last) = (at(0.0)?, at(0.125)?, at(1.0)?);
        // an eighth of a circle is under half a turn, so it tells which way the edge runs
        let second = if axis.cross(first).dot(early) < 0.0 {
            first.cross(axis)
        } else {
            axis.cross(first)
        };
        let (start, end) = edge::start_end_vertices(body, id)?;
        let span = if start == end {
            TAU
        } else {
            let turn = det::atan2(last.dot(second), last.dot(first));
            if turn <= 0.0 {
                turn + TAU
            } else {
                turn
            }
        };
        found.push(SmoothCircle {
            centre,
            axis,
            radius,
            along: [first, second],
            span,
            tolerance: data.tolerance,
            end: wall_end,
        });
    }
    Ok(found)
}

/// The radius of face `f` of `body`, where it lies on a cylinder.
fn cylinder_radius(body: &Brep, f: FaceId) -> Result<Option<f64>> {
    let surface = body.face(f)?.surface.as_ref().map(Surface::kind);
    Ok(match surface {
        Some(SurfaceKind::Cone(cone)) if cone.is_cylinder() => Some(cone.radius(0.0)),
        _ => None,
    })
}

/// A smooth circle of one operand is one distance all round from a coaxial wall of the other.
/// Past the coincidence reach the two are apart, yet up to the sum of the operands' zones the
/// imprint takes the circle for lying on the wall and draws it there. Where the surface the
/// circle runs in crosses the wall a hair to either side, the thin band between the crossings
/// was then taken for a touch, and the result was refused or lost the band (#34750); and a rod
/// whose side is split by such a circle met the wall of the hole it stands clear in. Lower the
/// working zone for a gap proved after rounding, as [`distinct_circular_rims`] does for two rims.
///
/// Where the two axes lie a hair apart the gap differs round the circle. The two are told apart
/// by what it is about one axis, and the zone is lowered for the least of it.
///
/// A circle between two different surfaces is a corner of its body. Where a cylinder's wall ends
/// at one, the wall comes to it at the circle's own radius, so beside another cylinder the gap is
/// the two walls' all along: a pin's end was drawn on the wall of the hole it stands clear in, and
/// the pin was refused or taken for part of the plate. Any other corner is left alone here, and so
/// is that one beside a wall that comes nearer or falls away.
fn distinct_smooth_circles(k: &Kernel, a: &Brep, b: &Brep) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    let sideways = xsect_tol_3d(k, SmallTopoType::NormalSize);
    for (body, other) in [(a, b), (b, a)] {
        let circles = smooth_circles(k, body)?;
        if circles.is_empty() {
            continue;
        }
        let mut walls = Vec::new();
        for f in other.faces().ids() {
            walls.push((f, cylinder_radius(other, f)?));
        }
        for circle in circles {
            let place = (circle.centre, circle.axis, circle.radius);
            for &(f, cylinder) in &walls {
                k.check_cancelled(OP_SMOOTH_CIRCLES)?;
                if circle.end {
                    // A cheap look first: a part can have many holes. It passes all that can pass
                    // below, where the two axes' offset is taken off the gap: that is at most
                    // `sideways`, or the wall is not taken for coaxial.
                    let near = |radius: f64| -> Result<bool> {
                        let tolerance = circle.tolerance + other.face(f)?.tolerance;
                        let reach = zone_reach_3d(tolerance, circle.radius + radius);
                        Ok((radius - circle.radius).abs() <= 2.0 * (reach + sideways))
                    };
                    if !cylinder.map_or(Ok(false), near)? {
                        continue;
                    }
                }
                let Some(gap) = coaxial_circle_gap(k, other, f, place)? else {
                    continue;
                };
                // how far apart they are at the nearest, and as if about one axis
                let rounding = gamma(32) * gap.size + UNDERFLOW_ROOT;
                let separation = gap.about - gap.moved - rounding;
                let wall = other.face(f)?.tolerance;
                let reach = zone_reach_3d(circle.tolerance + wall, gap.size);
                let coincident = coincidence_reach_3d(k, circle.tolerance, wall, gap.size);
                if separation <= 0.0
                    || gap.about - rounding <= coincident
                    || separation > reach
                    || separation >= smallest
                {
                    continue;
                }
                // the wall may stop short of the circle, or go only part of the way round it
                for point in circle.points_beside(other, f)? {
                    if points_in_face(k, other, f, &[point], reach)? {
                        smallest = separation;
                        break;
                    }
                }
            }
        }
    }
    Ok(smallest)
}

/// The clearance of the corner feet of the two operands, and that of their parallel planes.
fn distinct_clearances(k: &Kernel, a: &Brep, b: &Brep) -> Result<(f64, f64)> {
    let zone = a.tolerance().min(b.tolerance());
    let first = distinct_corner_feet(k, a, &Balls::of(b)?, zone)?;
    let second = distinct_corner_feet(k, b, &Balls::of(a)?, zone)?;
    Ok((first.min(second), distinct_parallel_planes(k, a, b)?))
}

/// The operands as they were before the gap between two parallel planes, or between two rims,
/// tightened them, for a boolean that is refused at that finer tolerance
/// ([`matched_tolerances_or_without_gap`]).
pub struct WithoutGap {
    a: Snapshot,
    b: Snapshot,
    left_out: LeftOut,
}

/// The rule of [`matched_tolerances`] a [`WithoutGap`] leaves out.
enum LeftOut {
    /// The planes', with the clearance of the corner feet, which holds whatever the planes do.
    Planes { feet: f64 },
    /// The rims'. The rules before it have been applied.
    Rims,
}

impl WithoutGap {
    /// Both operands, matched by every rule of [`matched_tolerances`] but the one left out, and
    /// the zone it gives.
    ///
    /// # Errors
    /// As [`matched_tolerances`].
    pub fn matched(self, k: &mut Kernel) -> Result<(Brep, Brep, Option<f64>)> {
        let (mut a, mut b) = (Brep::new(), Brep::new());
        a.restore(self.a);
        b.restore(self.b);
        let came = match self.left_out {
            LeftOut::Planes { feet } => {
                tighten_for_clearance(k, &mut a, &mut b, feet)?;
                matched_after_clearance(k, &mut a, &mut b)?.0
            }
            LeftOut::Rims => matched_after_rims(k, &mut a, &mut b)?,
        };
        Ok((a, b, came))
    }
}

fn resolve_distinct_corner_feet(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
) -> Result<Option<WithoutGap>> {
    let (feet, planes) = distinct_clearances(k, a, b)?;
    let before = (a.tolerance(), b.tolerance());
    let need = zone_tolerance(FEATURE_MARGIN * planes);
    let kept = if planes < feet && need > 0.0 && need < before.0.max(before.1) {
        Some(WithoutGap {
            a: a.snapshot()?,
            b: b.snapshot()?,
            left_out: LeftOut::Planes { feet },
        })
    } else {
        None
    };
    tighten_for_clearance(k, a, b, feet.min(planes))?;
    Ok(kept.filter(|_| (a.tolerance(), b.tolerance()) != before))
}

/// Whether a corner of `body` wider than `need` stands beside a straight edge of `other`: no
/// nearer than half of `clearance` and within twice the two tolerances. An edge of the corner
/// that crosses the other one there takes the corner for the crossing, whatever the body's own
/// tolerance resolves.
fn grown_corner_beside_an_edge(
    k: &Kernel,
    body: &Brep,
    other: &Brep,
    need: f64,
    clearance: f64,
) -> Result<bool> {
    let mut grown = Balls::of(body)?.by_x;
    grown.retain(|&(_, zone)| zone > need);
    if grown.is_empty() {
        return Ok(false);
    }
    let mut straight = Vec::new();
    let mut widest = 0.0f64;
    for id in other.edges().ids() {
        k.check_cancelled(OP_GROWN_CORNER)?;
        let e = other.edge(id)?;
        let Some(curve) = e
            .curve
            .as_ref()
            .filter(|c| matches!(c.kind(), CurveKind::Line(_)))
        else {
            continue;
        };
        let start = curve.evaluate_point(k, e.interval.min())?;
        let end = curve.evaluate_point(k, e.interval.max())?;
        widest = widest.max(e.tolerance);
        straight.push((start, end, e.tolerance));
    }
    let index = SpatialIndex::new(
        straight
            .iter()
            .map(|&(p, q, _)| Some(Extent3d::from_points(p, q))),
    );
    let beside = |p: Point3, zone: f64, &(start, end, e_zone): &(Point3, Point3, f64)| {
        let line = end - start;
        let along = ((p - start).dot(line) / line.dot(line)).clamp(0.0, 1.0);
        let apart = p.distance(start + along * line);
        apart >= 0.5 * clearance && apart <= 2.0 * (zone + e_zone)
    };
    for (p, zone) in grown {
        k.check_cancelled(OP_GROWN_CORNER)?;
        let near = index.near_point(p, 2.0 * (zone + widest));
        if near
            .into_iter()
            .filter_map(|i| straight.get(i))
            .any(|edge| beside(p, zone, edge))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether [`tighten_grown_corners`] may change `a` or `b`: a corner of one, wider than its
/// body's tolerance, stands beside a straight edge of the other.
///
/// # Errors
/// Those of the topology walks and the curve evaluations; a cancellation.
pub(super) fn has_grown_corner(k: &Kernel, a: &Brep, b: &Brep) -> Result<bool> {
    Ok(grown_corner_beside_an_edge(k, a, b, a.tolerance(), 0.0)?
        || grown_corner_beside_an_edge(k, b, a, b.tolerance(), 0.0)?)
}

/// Tightens each operand that has a corner wider than the narrowest feature between the two
/// needs, beside a straight edge of the other ([`grown_corner_beside_an_edge`]), where both pass
/// the check so tightened. [`tighten_for_clearance`] compares the bodies' tolerances alone and
/// leaves such a corner wide. Returns whether an operand was tightened.
///
/// # Errors
/// Those of the clearance measurement, the copies and the tolerance updates; a cancellation.
pub(super) fn tighten_grown_corners(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<bool> {
    let (feet, planes) = distinct_clearances(k, a, b)?;
    let clearance = feet.min(planes);
    let need = zone_tolerance(FEATURE_MARGIN * clearance);
    if !(need > 0.0 && need.is_finite()) {
        return Ok(false);
    }
    let grown_a = grown_corner_beside_an_edge(k, a, b, need, clearance)?;
    let grown_b = grown_corner_beside_an_edge(k, b, a, need, clearance)?;
    if !(grown_a || grown_b)
        || !valid_when_tightened(k, a, grown_a.then_some(need))?
        || !valid_when_tightened(k, b, grown_b.then_some(need))?
    {
        return Ok(false);
    }
    if grown_a {
        tightened(k, a, need)?;
    }
    if grown_b {
        tightened(k, b, need)?;
    }
    Ok(true)
}

/// Whether features `clearance` apart are resolved at the zone tolerance `zone` already, so
/// that [`tighten_for_clearance`] leaves an operand of that tolerance alone.
pub(super) fn clearance_is_enough(clearance: f64, zone: f64) -> bool {
    zone_tolerance(FEATURE_MARGIN * clearance) >= zone
}

/// Both operands must validate at their resulting zones before either is changed.
/// An operand already within the clearance budget keeps its tolerances.
fn tighten_for_clearance(k: &mut Kernel, a: &mut Brep, b: &mut Brep, clearance: f64) -> Result<()> {
    let need = zone_tolerance(FEATURE_MARGIN * clearance);
    let refine_a = need < a.tolerance();
    let refine_b = need < b.tolerance();
    if need > 0.0
        && (refine_a || refine_b)
        && valid_at_zone(k, a, need)?
        && valid_at_zone(k, b, need)?
    {
        if refine_a {
            tightened(k, a, need)?;
        }
        if refine_b {
            tightened(k, b, need)?;
        }
    }
    Ok(())
}

fn valid_at_zone(k: &mut Kernel, body: &Brep, zone: f64) -> Result<bool> {
    valid_when_tightened(k, body, (zone < body.tolerance()).then_some(zone))
}

fn valid_when_tightened(k: &mut Kernel, body: &Brep, zone: Option<f64>) -> Result<bool> {
    let mut trial = brep_copy(k, body)?;
    if let Some(zone) = zone {
        tightened(k, &mut trial, zone)?;
    }
    is_valid(k, &mut trial)
}

fn is_valid(k: &mut Kernel, body: &mut Brep) -> Result<bool> {
    match check_brep(k, body, CheckLevel::Level2) {
        Ok(c) => Ok(c.is_valid()),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// The share of a body's shortest edge its tolerance may reach: solidcore-step reads a part
/// at this share of its shortest edge where the file's stated tolerance cannot tell its
/// features apart (`FEATURE_MARGIN` there), and the same holds for a boolean's result.
pub(super) const FEATURE_MARGIN: f64 = 0.25;

/// The shortest distance between the two vertices of an edge of `b` (a closed edge aside);
/// infinite for a body with none.
fn shortest_edge(b: &Brep) -> Result<f64> {
    let mut shortest = f64::INFINITY;
    for e in b.edges().ids().collect::<Vec<_>>() {
        let (Some(p), Some(q)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            continue;
        };
        if p == q {
            continue;
        }
        let d = b.vertex(p)?.point.distance(b.vertex(q)?.point);
        if d > 0.0 && d < shortest {
            shortest = d;
        }
    }
    Ok(shortest)
}

/// `a` and `b`, the operands of a boolean, made to agree on what each one's tolerance resolves:
/// on the whole body's tolerance where the two are far apart ([`tightened_to_finer`]), where
/// distinct boundaries require a finer imprint ([`tighten_for_clearance`]), then at a vertex
/// whose tolerance holds a whole edge of the other body ([`squeezed_into_balls`]).
///
/// The zone the result can go back to ([`CoarserTolerance::back_to`]), where the operands work at
/// a finer one only to tell a cylinder from the flat face it is sunk a hair into. That is done
/// only where the kernel is asked for it ([`Kernel::set_sunk_cylinders_apart`]).
///
/// A group of separate bodies is gathered without this where [`super::gathered`] shows that it
/// would change nothing. A rule added here that looks past the reach of the tolerances must be
/// added there too; test builds check each skipped call.
///
/// # Errors
/// Those of the topology walks, tolerance checks and squeezes.
pub fn matched_tolerances(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<Option<f64>> {
    matched_tolerances_or_without_gap(k, a, b).map(|(came, _)| came)
}

/// [`matched_tolerances`], and the operands to run the boolean on once more if it is refused.
///
/// A gap between two parallel planes that the operands' tolerances would take for one place is a
/// step to imprint, so it tightens both ([`distinct_parallel_planes`]). Where one body has a
/// curved side whose edges close only to the tolerance it came with, the finer one can leave the
/// boolean's loops open there: a box cut from beside a twisted leg, 0.000015 mm below the top of
/// the plate the leg stands on (#37439). At the tolerances the operands came with it builds.
///
/// So does a gap between two rims about one centre ([`distinct_circular_rims`]). A flange's rim
/// and the ring that is to cut it off, solved to 40.0000000001 and 40, left a skin that thin to
/// imprint, and the boolean was refused at the tolerance it asks for (SolidCraft #7549). At the
/// tolerances the operands came with, the two walls are one.
///
/// `None` for them where neither tightened anything. Where both did, only the planes' is left out.
///
/// # Errors
/// As [`matched_tolerances`].
pub fn matched_tolerances_or_without_gap(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
) -> Result<(Option<f64>, Option<WithoutGap>)> {
    tightened_to_finer(k, a, b)?;
    let without_planes = resolve_distinct_corner_feet(k, a, b)?;
    let (came, without_rims) = matched_after_clearance(k, a, b)?;
    Ok((came, without_planes.or(without_rims)))
}

/// The operands of a boolean as they came to [`resolve_cylinder_walls`].
pub struct AsGiven {
    a: Snapshot,
    b: Snapshot,
}

impl AsGiven {
    /// Puts both back in their places.
    pub fn put_back(self, a: &mut Brep, b: &mut Brep) {
        a.restore(self.a);
        b.restore(self.b);
    }
}

/// Tightens `a` and `b`, the operands of a boolean, to resolve the gap between two parallel
/// cylinder walls ([`distinct_parallel_cylinders`]) and matches them as [`matched_tolerances`]
/// does, for a first run of the boolean on them; what it returns puts them back for the run after
/// it. `None`, and both as they came, where no such gap asks for a finer tolerance than the other
/// clearances do, or an operand fails its check there.
///
/// A first run and no rule of [`matched_tolerances`]: the lines such walls cross in run nearly
/// along both, so where a wall's seam lies beside one of them, the finer tolerance can part what
/// the operands' own takes for one line, and the boolean may build at their own alone.
///
/// # Errors
/// As [`matched_tolerances`]; both operands are then as they came.
pub fn resolve_cylinder_walls(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
) -> Result<Option<AsGiven>> {
    let gap = distinct_parallel_cylinders(k, a, b)?;
    if gap == f64::INFINITY {
        return Ok(None);
    }
    let given = AsGiven {
        a: a.snapshot()?,
        b: b.snapshot()?,
    };
    match tightened_to_gap(k, a, b, gap) {
        Ok(true) => Ok(Some(given)),
        other => {
            given.put_back(a, b);
            other.map(|_| None)
        }
    }
}

/// `a` and `b` matched as [`matched_tolerances`] does, but to a clearance of `gap` where that is
/// smaller than the feet's and the planes'; false where it is not, or tightens neither.
fn tightened_to_gap(k: &mut Kernel, a: &mut Brep, b: &mut Brep, gap: f64) -> Result<bool> {
    tightened_to_finer(k, a, b)?;
    let (feet, planes) = distinct_clearances(k, a, b)?;
    if gap >= feet.min(planes) {
        return Ok(false);
    }
    let before = (a.tolerance(), b.tolerance());
    tighten_for_clearance(k, a, b, gap)?;
    if (a.tolerance(), b.tolerance()) == before {
        return Ok(false);
    }
    matched_after_clearance(k, a, b)?;
    Ok(true)
}

/// The rules of [`matched_tolerances`] after the feet's and the planes', and the zone it gives. With it
/// the operands as they were before the rims' rule, where it tightened them.
fn matched_after_clearance(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
) -> Result<(Option<f64>, Option<WithoutGap>)> {
    let rims = distinct_circular_rims(k, a, b)?;
    let before = (a.tolerance(), b.tolerance());
    let need = zone_tolerance(FEATURE_MARGIN * rims);
    let kept = if need > 0.0 && need < before.0.max(before.1) {
        Some(WithoutGap {
            a: a.snapshot()?,
            b: b.snapshot()?,
            left_out: LeftOut::Rims,
        })
    } else {
        None
    };
    tighten_for_clearance(k, a, b, rims)?;
    let kept = kept.filter(|_| (a.tolerance(), b.tolerance()) != before);
    let came = matched_after_rims(k, a, b)?;
    Ok((came, kept))
}

/// The rules of [`matched_tolerances`] after the rims', and the zone it gives.
fn matched_after_rims(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<Option<f64>> {
    let circle_clearance = distinct_smooth_circles(k, a, b)?;
    tighten_for_clearance(k, a, b, circle_clearance)?;
    let came = if k.sunk_cylinders_apart() {
        resolve_sunk_cylinders(k, a, b)?
    } else {
        None
    };
    squeezed_into_balls(k, b, a)?;
    squeezed_into_balls(k, a, b)?;
    Ok(came)
}

/// `a` and `b`, the operands of a boolean, made to agree on a tolerance that resolves the finer
/// one's features, where the coarser one allows it. When the coarser operand's tolerance is
/// over [`FEATURE_MARGIN`] of the finer operand's shortest edge (or the finer one's own
/// tolerance, if larger), every tolerance of the coarser one over that is set to it and then
/// each edge and vertex is grown back to what its own gaps need
/// ([`update_tolerances_after_boolean`]); a copy so set must pass the full check first. A
/// coarse operand whose geometry meets the finer tolerance (most of it does: a file states one
/// round number for everything) keeps its gaps covered where it has them and resolves the
/// finer operand's features everywhere else, so nothing of either is lost. Otherwise both stay
/// as they came, as before.
///
/// # Errors
/// Those of the edge walk, the copy and the tolerance updates; a cancellation or an unported
/// test in the check. A check that fails otherwise leaves the operands as they came.
fn tightened_to_finer(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    let (coarse, fine) = match a.tolerance().partial_cmp(&b.tolerance()) {
        Some(core::cmp::Ordering::Greater) => (a, b),
        Some(core::cmp::Ordering::Less) => (b, a),
        _ => return Ok(()),
    };
    // (the kernel holds a zone tolerance, half the intersection tolerance a record and a file
    // state)
    let need = zone_tolerance(FEATURE_MARGIN * shortest_edge(fine)?).max(fine.tolerance());
    if need.partial_cmp(&coarse.tolerance()) != Some(core::cmp::Ordering::Less) {
        return Ok(());
    }
    if valid_at_zone(k, coarse, need)? {
        tightened(k, coarse, need)?;
    }
    Ok(())
}

/// Whether one of `a` and `b` carries a valid sub-default zone tolerance strictly finer than the
/// other's, so a boolean refused with [`crate::error::boolean::BooleanFailure::FaceLoopsTouch`]
/// may be retried after tightening the coarser operand to that finer tolerance
/// ([`tighten_coarse_to_sub_default_finer`]).
pub(super) fn has_sub_default_finer(a: &Brep, b: &Brep) -> bool {
    let (ta, tb) = (a.tolerance(), b.tolerance());
    let (fine, coarse) = match ta.partial_cmp(&tb) {
        Some(core::cmp::Ordering::Less) => (ta, tb),
        Some(core::cmp::Ordering::Greater) => (tb, ta),
        _ => return false,
    };
    fine.is_finite()
        && fine > 0.0
        && fine != UNINIT_TOL
        && fine != USE_DEFAULT
        && fine < ZONE_TOL_3D
        && fine < coarse
}

/// Retry helper for [`crate::boolean::api_brep`]: after a boolean is refused with
/// [`crate::error::boolean::BooleanFailure::FaceLoopsTouch`], tighten the coarser operand to
/// the finer operand's sub-default zone tolerance when the coarser operand validates at that
/// zone. Returns `true` when the coarser operand's tolerance was strictly lowered.
///
/// Keeping [`tightened_to_finer`] at `main`'s `FEATURE_MARGIN * shortest_edge` on the first try
/// leaves ordinary joins of fine-tolerance STEP parts across nanometre/micron gaps untouched,
/// while letting sub-default operands whose loops touch at the default zone succeed on retry
/// regardless of operand order.
///
/// # Errors
/// Those of [`valid_at_zone`] and [`tightened`].
pub(super) fn tighten_coarse_to_sub_default_finer(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
) -> Result<bool> {
    if !has_sub_default_finer(a, b) {
        return Ok(false);
    }
    let (coarse, fine) = match a.tolerance().partial_cmp(&b.tolerance()) {
        Some(core::cmp::Ordering::Greater) => (a, b),
        Some(core::cmp::Ordering::Less) => (b, a),
        _ => return Ok(false),
    };
    let before = coarse.tolerance();
    let need = fine.tolerance();
    if valid_at_zone(k, coarse, need)? {
        tightened(k, coarse, need)?;
        return Ok(coarse.tolerance() < before);
    }
    Ok(false)
}

/// The edges of `into` that lie wholly within the tolerance of a vertex of `other`, each
/// squeezed into one vertex (`CombineCoincidentVertices`, as the healer squeezes a short edge),
/// and then every edge and vertex of `into` grown to what its own gaps need
/// ([`update_tolerances_after_boolean`]); the squeezed operand is kept only when every squeeze
/// was made and it passes the full check, else `into` stays as it came
/// ([`Brep::with_rollback_untouched`]). A vertex's tolerance says its exact point lies anywhere
/// in its ball, so an edge whose ends and curve all lie in that ball is one point at the
/// result's tolerance. Left in, the boolean pairs the vertex with both of the edge's ends, and
/// the grown tolerance of either pair reaches the edge's other end, a vertex it does not bound,
/// so the imprint refuses. A part read from a file whose corner carries a tolerance that covers
/// its gap (an imported chamfer corner 0.11 um off its edges, re-centred and covered by
/// repair), cut with a body whose own corner there has an edge 0.16 um long, is the case.
///
/// # Errors
/// Those of the entity walks and the snapshot; a cancellation or an unported step in the curve
/// boxes, the squeeze, the tolerance update or the check. Any other failure of those leaves
/// `into` as it came.
fn squeezed_into_balls(k: &mut Kernel, into: &mut Brep, other: &Brep) -> Result<()> {
    let balls = Balls::of(other)?;
    if edge_in_a_ball(k, into, &balls)?.is_none() {
        return Ok(());
    }
    let outcome = into.with_rollback_untouched(
        |b| {
            if !squeeze_edges_in_balls(k, b, &balls)? {
                return Ok(false);
            }
            match check_brep(k, b, CheckLevel::Level2) {
                Ok(c) => Ok(c.is_valid()),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(false),
            }
        },
        |kept| matches!(kept, Ok(true)),
    );
    match outcome {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Squeezes each edge of `b` lying in one of `balls` ([`edge_in_a_ball`]), one at a time, since
/// a squeeze deletes the edge and one of its vertices, and then grows every edge and vertex of
/// `b` to what its own gaps need. False, with the squeezes made so far, when a squeeze leaves
/// its edge in place (the edge is then no piece of one point, and `b` is not taken).
///
/// # Errors
/// Those of [`edge_in_a_ball`], the squeeze and the tolerance update.
fn squeeze_edges_in_balls(k: &mut Kernel, b: &mut Brep, balls: &Balls) -> Result<bool> {
    // each squeeze deletes an edge, so there are at most as many as edges
    let most = b.edges().ids().count();
    let mut squeezed = 0usize;
    while let Some(e) = edge_in_a_ball(k, b, balls)? {
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(false);
        };
        let mut deleted = None;
        combine_coincident_vertices(k, b, s, t, &mut deleted)?;
        squeezed += 1;
        if deleted != Some(e) || squeezed > most {
            return Ok(false);
        }
    }
    if squeezed > 0 {
        update_tolerances_after_boolean(k, b)?;
    }
    Ok(true)
}

/// The vertex balls of an operand, each a vertex's point and tolerance, in the order of their
/// points' x (ties in the vertices' order), with the widest tolerance: an edge's ends are
/// looked for only among the balls whose x lies within that of an end.
struct Balls {
    by_x: Vec<(Point3, f64)>,
    widest: f64,
}

impl Balls {
    /// The balls of every vertex of `b`.
    ///
    /// # Errors
    /// Those of the vertex walk.
    fn of(b: &Brep) -> Result<Self> {
        let mut by_x = Vec::new();
        for v in b.vertices().ids().collect::<Vec<_>>() {
            let x = b.vertex(v)?;
            by_x.push((x.point, x.tolerance));
        }
        // (a stable sort, so equal x keep the vertices' order; NaN last)
        by_x.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        let widest = by_x.iter().fold(0.0f64, |w, &(_, tol)| w.max(tol));
        Ok(Self { by_x, widest })
    }

    /// The balls whose point's x lies within twice the widest tolerance of `x`: every ball
    /// that can hold a point at `x`, the window's own rounding far inside the doubling.
    fn near(&self, x: f64) -> &[(Point3, f64)] {
        let reach = 2.0 * self.widest;
        let lo = self.by_x.partition_point(|b| b.0.x < x - reach);
        let hi = self.by_x.partition_point(|b| b.0.x <= x + reach);
        self.by_x.get(lo..hi).unwrap_or_default()
    }
}

/// Whether `p` lies within `tol` of `at`, the distance enclosed: its computed value plus the
/// bound on its rounding (three differences, their squares, two sums and a square root).
fn within(p: Point3, at: Point3, tol: f64) -> bool {
    p.distance(at) + gamma(8) * (p.length() + at.length()) <= tol
}

/// The first edge of `b` (an open one, between two vertices) whose two vertices and whose curve
/// over its interval all lie within the tolerance of one of `balls`; `None` when there is
/// none. The curve is held by its certified box (`Curve::certified_bounding_box`), whose
/// farthest point from the ball's centre is one of its corners; an edge whose curve has no
/// certified box (a curve on a surface, a tangent-field curve) is not proved to lie in a ball.
/// Every distance is enclosed ([`within`]).
///
/// # Errors
/// Those of the entity walks; a cancellation or an unported step in a curve's box.
fn edge_in_a_ball(k: &Kernel, b: &Brep, balls: &Balls) -> Result<Option<EdgeId>> {
    for e in b.edges().ids().collect::<Vec<_>>() {
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            continue;
        };
        if s == t {
            continue;
        }
        let (p, q) = (b.vertex(s)?.point, b.vertex(t)?.point);
        // (no ball holds two points farther apart than its diameter, nor a NaN distance)
        let short = p.distance(q) <= 2.0 * balls.widest;
        if !short {
            continue;
        }
        let ends_held = |at: Point3, tol: f64| within(p, at, tol) && within(q, at, tol);
        if !balls.near(p.x).iter().any(|&(at, tol)| ends_held(at, tol)) {
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let interval = edge::interval(b, e)?;
        let curve_box = match curve.certified_bounding_box(k, &interval) {
            Ok(c) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // (an edge whose curve has no certified box is not proved to lie in a ball)
            Err(_) => None,
        };
        let Some(curve_box) = curve_box else {
            continue;
        };
        let held = balls.near(p.x).iter().any(|&(at, tol)| {
            ends_held(at, tol) && curve_box.corners().into_iter().all(|c| within(c, at, tol))
        });
        if held {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// The smallest model size (the diagonal of the operands' joint box) the kernel's default
/// zone tolerance is meant for: SMLib's size bands (`SmTol::SizeEstimateToZoneTol3d`,
/// [`size_estimate_to_zone_tol_3d`]) give 1e-5 from 0.5 to 500, a tenth of that from 0.005
/// to 0.5 and a hundredth from 0.00005 to 0.005.
const NORMAL_SIZE: f64 = 0.5;

/// The diagonal of the joint box of `a` and `b` when every vertex of both lies within
/// [`NORMAL_SIZE`] of the others (the box is only computed then: a part of normal size is
/// told by its vertices alone); `None` for a part of normal size or larger.
fn small_joint_size(k: &Kernel, a: &Brep, b: &Brep) -> Result<Option<f64>> {
    let mut corners = Extent3d::new();
    for body in [a, b] {
        for v in body.vertices().ids().collect::<Vec<_>>() {
            corners = corners.union(&Extent3d::from_point(body.vertex(v)?.point));
        }
    }
    if !corners.is_init() && corners.size().length() >= NORMAL_SIZE {
        return Ok(None);
    }
    let opts = BoundingBoxOptions {
        expand_by_zone_tol_3d: false,
        ..BoundingBoxOptions::default()
    };
    let joint = calculate_bounding_box(k, a, opts)?.union(&calculate_bounding_box(k, b, opts)?);
    // (`is_init` answers whether the box is still the empty one it starts as)
    if joint.is_init() {
        return Ok(None);
    }
    let size = joint.size().length();
    Ok((size.is_finite() && size > 0.0 && size < NORMAL_SIZE).then_some(size))
}

/// `a` and `b`, the operands of a boolean of a part smaller than [`NORMAL_SIZE`] across, read
/// at the zone tolerance SMLib gives a model of that size (tangency-labs/solidcore#3528). A
/// fixed 1e-5 would make one of faces a hundredth of a 0.0015 part apart, and lose the slivers
/// between them. An operand coarser than that is tightened to it as [`matched_tolerances`]
/// tightens one, its copy checked first, and keeps the size as its model size estimate. Parts
/// of normal size or larger are untouched. It is for the operands a caller hands a boolean (the
/// bodies of a model), not for the pieces an operation booleans together inside itself, which
/// keep the tolerance of the body they are pieces of; [`matched_tolerances`] follows it.
///
/// # Errors
/// Those of the boxes, the entity walks, the copy and the tolerance updates; a cancellation or
/// an unported test in the check.
pub fn sized_tolerances(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    let Some(size) = small_joint_size(k, a, b)? else {
        return Ok(());
    };
    for body in [a, b] {
        sized_operand(k, body, size)?;
    }
    Ok(())
}

/// Size a default operand to the joint model when its peer already carries a
/// finer model-size tolerance. The peer keeps its own estimate and tolerances.
pub(super) fn size_default_peer(k: &mut Kernel, a: &mut Brep, b: &mut Brep) -> Result<()> {
    let defaults = |body: &Brep| {
        body.tolerance() == ZONE_TOL_3D && body.this_model_size_estimate(k, false) == USE_DEFAULT
    };
    let (sized, peer) = match (defaults(a), defaults(b)) {
        (true, false) => (b, a),
        (false, true) => (a, b),
        _ => return Ok(()),
    };
    let estimate = sized.this_model_size_estimate(k, false);
    if !(estimate > 0.0
        && estimate < NORMAL_SIZE
        && sized.tolerance() == size_estimate_to_zone_tol_3d(estimate))
    {
        return Ok(());
    }
    if let Some(joint) = small_joint_size(k, sized, peer)? {
        sized_operand(k, peer, joint.max(estimate))?;
    }
    Ok(())
}

fn sized_operand(k: &mut Kernel, body: &mut Brep, size: f64) -> Result<()> {
    let need = size_estimate_to_zone_tol_3d(size);
    if need.partial_cmp(&body.tolerance()) != Some(core::cmp::Ordering::Less) {
        return Ok(());
    }
    let mut trial = brep_copy(k, body)?;
    trial.set_this_model_size_estimate(size);
    tightened(k, &mut trial, need)?;
    let valid = match check_brep(k, &mut trial, CheckLevel::Level2) {
        Ok(c) => c.is_valid(),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => false,
    };
    if valid {
        body.set_this_model_size_estimate(size);
        tightened(k, body, need)?;
    }
    Ok(())
}

/// `b` with its tolerance and every face's, edge's and vertex's larger than `zone` set to
/// `zone` (a kernel zone tolerance), smaller ones as they are, and then every edge and vertex
/// grown to cover its own gaps.
///
/// # Errors
/// Those of the entity walks and the tolerance update.
fn tightened(k: &mut Kernel, b: &mut Brep, zone: f64) -> Result<()> {
    for f in b.faces().ids().collect::<Vec<_>>() {
        if b.face(f)?.tolerance > zone {
            face_set_tolerance(b, f, zone, false, false)?;
        }
    }
    for e in b.edges().ids().collect::<Vec<_>>() {
        if b.edge(e)?.tolerance > zone {
            edge::set_tolerance(b, e, zone, false, false)?;
        }
    }
    for v in b.vertices().ids().collect::<Vec<_>>() {
        if b.vertex(v)?.tolerance > zone {
            vertex::set_tolerance(b, v, zone, false, false)?;
        }
    }
    if b.tolerance() > zone {
        b.set_tolerance(zone);
    }
    // what the body's own gaps need, edge by edge and vertex by vertex
    update_tolerances_after_boolean(k, b)?;
    Ok(())
}

/// The coarser operand's tolerance in a boolean, for the check of the result's.
///
/// The kernel's result has its first operand's tolerance, and keeps each entity's or measures it
/// again. An imported part read at 0.003 mm can have an edge 0.08 mm off its face, which its
/// tolerance allows ([`LARGE_SMALL_SIZE_RATIO`] times it); cut from a box at the default
/// 0.00002 mm, that edge is past what the box's tolerance allows, and the check refused a sound
/// result (`SmBrep` tests #59 and #82), where the part cut by the box, with the part's tolerance,
/// was made (tangency-labs/solidcraft#32173).
#[derive(Debug, Clone, Copy)]
pub struct CoarserTolerance {
    coarser: f64,
    /// The zone tolerance the result goes back to ([`Self::back_to`]).
    came: Option<f64>,
}

impl CoarserTolerance {
    /// How far past what the coarser operand's tolerance allows an entity may have come, as a
    /// share of it. An edge's trims, made in the boolean where the operand had none, raise its
    /// tolerance by what their proved distance is above the edge's gap: about 1.5e-5 of it.
    /// Without this a result was refused or made by whether the operand had been measured before,
    /// which makes its trims (tangency-labs/solidcraft#38238).
    const HAIR: f64 = 1e-3;

    /// The most an edge's trims raise its tolerance by, once it covers the edge's gaps: to twice
    /// the gap, and a hair. An imported part's bowed edges, 0.00415 mm off their faces, came out
    /// of a boolean at that, and the check's trims made it 0.0083, past the result's limit; a part
    /// measured before had them at 0.0083 already and was covered (tangency-labs/solidcraft#38238).
    const TRIMS_RAISE: f64 = 2.0 * (1.0 + Self::HAIR);

    /// That of `operands` as they go into the boolean, after [`matched_tolerances`].
    #[must_use]
    pub fn of(operands: [&Brep; 2]) -> Self {
        let [a, b] = operands.map(Brep::tolerance);
        Self {
            coarser: a.max(b),
            came: None,
        }
    }

    /// With the zone tolerance the operands `came` with, where [`matched_tolerances`] made them
    /// finer for the boolean alone.
    #[must_use]
    pub fn back_to(self, came: Option<f64>) -> Self {
        Self { came, ..self }
    }

    /// Raises the tolerance of the result `r` just enough to cover its widest entity's
    /// ([`cover_widest_tolerance`]), where the coarser operand's allows that one, but for a hair
    /// ([`Self::HAIR`]): the check then says the same whichever operand came first. A wider one is
    /// left for it to refuse, and a result the check takes as it is ([`tolerance_too_wide`]) keeps
    /// its tolerance.
    ///
    /// An edge without trims is judged with them: they are made here where the raise they bring
    /// can matter, else the check makes them, after this.
    ///
    /// # Errors
    /// Those of [`cover_widest_tolerance`] and [`tolerance_too_wide`]; a cancellation or an
    /// unported step in making the trims. Trims that fail otherwise are left to the check.
    pub fn cover(self, k: &Kernel, r: &mut Brep) -> Result<()> {
        let mut widest = widest_tolerance(r)?;
        let limit = LARGE_SMALL_SIZE_RATIO * r.tolerance();
        if self.coarser > r.tolerance() && widest < limit && Self::TRIMS_RAISE * widest >= limit {
            match create_missing_uv_trim_curves(k, r) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(()) | Err(_) => widest = widest_tolerance(r)?,
            }
        }
        if widest >= LARGE_SMALL_SIZE_RATIO * r.tolerance()
            && widest < LARGE_SMALL_SIZE_RATIO * self.coarser * (1.0 + Self::HAIR)
            && tolerance_too_wide(k, r)?
        {
            cover_widest_tolerance(k, r)?;
        }
        Ok(())
    }

    /// Gives the result `r` the zone tolerance the operands came with ([`Self::back_to`]). The
    /// finer one served to place the result's faces and edges, which are now its own. Kept, it
    /// would hold every later operation on the body to it, and a shell of the join of a block
    /// and a pin a hair past its side was refused for that. A result that is valid only at the
    /// finer tolerance, such as a sliver no wider than the operands' own, keeps it.
    ///
    /// # Errors
    /// Those of the copy and the tolerance walks; a cancellation or an unported test in the check.
    pub fn give_back(self, k: &mut Kernel, r: &mut Brep) -> Result<()> {
        let Some(zone) = self.came else {
            return Ok(());
        };
        if zone <= r.tolerance() || r.faces().ids().next().is_none() {
            return Ok(());
        }
        let mut trial = brep_copy(k, r)?;
        brep_set_tolerance(k, &mut trial, zone, true, true)?;
        if is_valid(k, &mut trial)? {
            brep_set_tolerance(k, r, zone, true, true)?;
        }
        Ok(())
    }
}

/// The widest edge tolerance the operands of a boolean bring to it, for the edges of its result.
/// An operand allows an edge up to [`GROWTH_PAST_RATIO`] times what its own tolerance does
/// ([`LARGE_SMALL_SIZE_RATIO`] times it): building the UV trims of an edge that covers its gap
/// raises it to twice the gap, and an operand may come with its trims built.
#[derive(Debug, Clone, Copy)]
pub struct CarriedEdges(f64);

impl CarriedEdges {
    /// What `operands` bring, as they go into the boolean.
    ///
    /// # Errors
    /// Those of the entity walks.
    pub fn of<'b>(operands: impl IntoIterator<Item = &'b Brep>) -> Result<Self> {
        let mut most = 0.0_f64;
        for b in operands {
            let edge = widest_edge(b)?;
            if edge < GROWTH_PAST_RATIO * LARGE_SMALL_SIZE_RATIO * b.tolerance() {
                most = most.max(edge);
            }
        }
        Ok(Self(most))
    }

    /// Raises the tolerance of a boolean's finished result `r` to allow its edges, where the
    /// check would refuse one that an operand brought (`SmBrep` test #59: an edge as wide as
    /// [`LARGE_SMALL_SIZE_RATIO`] times the body's tolerance).
    ///
    /// An edge that lies off its face, read with a tolerance that just covers its gap, is raised
    /// to twice the gap once, when the face's UV trim is built on it: by the boolean, or by the
    /// first check or export of the result. That can take it past what the result's tolerance
    /// allows, as can the first operand's tolerance alone where it is the finer one, and with the
    /// edge its vertices, which need up to the same width (tangency-labs/solidcraft#38224).
    ///
    /// The rule: with every UV trim built, the widest edge is past the limit, and is at most twice
    /// the widest an operand brought. Then the body's tolerance goes to a thousandth of it with
    /// 1 % room, as [`cover_widest_tolerance`] sets it, and the vertices are grown to what they
    /// need ([`update_tolerances_after_boolean`]). The trims are built on a copy to ask, so every
    /// other result is left exactly as it is: one whose edges are all under the limit, which needs
    /// nothing, and one with a wider edge, which the boolean itself made and the check refuses.
    /// A result this changes is thus always one whose record, which has every trim, the check
    /// refuses unchanged.
    ///
    /// # Errors
    /// Those of the copy, the entity walks, [`brep_set_tolerance`] and the update; an unported step
    /// or a cancellation while the trims are built (another failure there is the check's to report).
    pub fn allow_in(self, k: &mut Kernel, r: &mut Brep) -> Result<()> {
        let limit = LARGE_SMALL_SIZE_RATIO * r.tolerance();
        let brought = 2.0 * self.0;
        if brought < limit {
            return Ok(());
        }
        let mut trimmed = brep_copy(k, r)?;
        ignored(create_missing_uv_trim_curves(k, &mut trimmed))?;
        let widest = widest_edge(&trimmed)?;
        if widest < limit || widest > brought {
            return Ok(());
        }
        ignored(create_missing_uv_trim_curves(k, r))?;
        brep_set_tolerance(k, r, widest * 1.01 / LARGE_SMALL_SIZE_RATIO, true, true)?;
        update_tolerances_after_boolean(k, r)?;
        Ok(())
    }
}

/// The widest tolerance of `b`'s edges; 0 for a body with none.
///
/// # Errors
/// Those of the entity walk.
fn widest_edge(b: &Brep) -> Result<f64> {
    let mut widest = 0.0_f64;
    for e in brep_edges(b, None)? {
        widest = widest.max(b.edge(e)?.tolerance);
    }
    Ok(widest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{ContactReadings, FarPlanes};

    fn coarser(coarser: f64) -> CoarserTolerance {
        CoarserTolerance {
            coarser,
            came: None,
        }
    }

    /// A result's widest tolerance is covered, by a thousandth of it, where the coarser operand's
    /// tolerance allows it, whichever operand that is; between operands as fine as the result, or
    /// past what the coarser allows, it stays for the check to refuse.
    #[test]
    fn a_tolerance_the_coarser_operand_allows_is_covered() {
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let plain = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let mut coarse = brep_copy(&mut k, &plain).unwrap();
        crate::topology::brep::p2::set_tolerance(&k, &mut coarse, 1e-3, true, true).unwrap();
        let mut wide = brep_copy(&mut k, &plain).unwrap();
        let e = wide.edges().ids().next().unwrap();
        edge::set_tolerance(&mut wide, e, 0.04, true, true).unwrap();
        let before = wide.tolerance();
        CoarserTolerance::of([&plain, &plain])
            .cover(&k, &mut wide)
            .unwrap();
        coarser(3.9e-5).cover(&k, &mut wide).unwrap();
        assert_eq!(wide.tolerance().to_bits(), before.to_bits());
        // A vertex past the limit whose ball reaches nothing else is not refused: left as it is.
        let mut excused = brep_copy(&mut k, &plain).unwrap();
        let v = excused.vertices().ids().next().unwrap();
        vertex::set_tolerance(&mut excused, v, 0.015, true, false).unwrap();
        CoarserTolerance::of([&plain, &coarse])
            .cover(&k, &mut excused)
            .unwrap();
        assert_eq!(excused.tolerance().to_bits(), before.to_bits());
        for operands in [[&plain, &coarse], [&coarse, &plain]] {
            let mut r = brep_copy(&mut k, &wide).unwrap();
            CoarserTolerance::of(operands).cover(&k, &mut r).unwrap();
            assert!(
                r.tolerance() > 4e-5 && r.tolerance() < 5e-5,
                "{}",
                r.tolerance()
            );
        }
        // An edge that came in just under its own body's limit, and is a hair past it once its
        // trims are made: covered, though neither operand is coarser than the result.
        let mut raised = brep_copy(&mut k, &wide).unwrap();
        coarser(4e-5 / (1.0 + 2e-5)).cover(&k, &mut raised).unwrap();
        assert!(raised.tolerance() > 4e-5, "{}", raised.tolerance());
        let mut own = brep_copy(&mut k, &plain).unwrap();
        let limit = LARGE_SMALL_SIZE_RATIO * own.tolerance();
        edge::set_tolerance(&mut own, e, limit * (1.0 + 2e-5), true, true).unwrap();
        CoarserTolerance::of([&plain, &plain])
            .cover(&k, &mut own)
            .unwrap();
        assert!(own.tolerance() > before, "{}", own.tolerance());
    }

    /// Parallel supports inside the native coincidence reach must not shrink
    /// an operand's tolerance. A gap past that reach still resolves a thin cut.
    #[test]
    fn parallel_support_features_respect_native_coincidence() {
        let mut k = Kernel::default();
        for gap in [-1.5e-9, -5e-10, 0.0, 5e-10, 1.5e-9, 5e-9, 2e-5] {
            let mut a =
                crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 0.6, 0.4, 0.25)
                    .unwrap();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::new(0.0, gap, 0.0),
                0.6,
                0.4,
                0.25,
            )
            .unwrap();
            let separation = distinct_parallel_planes(&k, &a, &b).unwrap();
            if gap == 2e-5 {
                assert!((separation - gap).abs() < gamma(64));
            } else {
                // Remaining distinct support pairs are separated by at least
                // the box height, not the tolerated displacement of its sides.
                assert!(separation > 0.2);
                let before = (a.tolerance(), b.tolerance());
                matched_tolerances(&mut k, &mut a, &mut b).unwrap();
                assert_eq!((a.tolerance(), b.tolerance()), before);
            }
        }
    }

    /// What tells the pairs of planes apart before one is measured holds on both sides of the
    /// measured distance ([`least_gap_over`]), so no pair is passed over that would have counted
    /// (#18061): for planes that face alike and apart, lean by a rounding, by a hair and by a lot,
    /// stand square to each other or a rounding beside square, a hair or far from each other, in
    /// boxes of three sizes at the origin and far from it, with normals stored longer than one.
    /// A plane that clears the box is told from one that meets in it wherever more than the
    /// roundings parts the two.
    #[test]
    fn the_glance_at_two_planes_holds_the_distance_measured_between_them() {
        let unit = |v: Point3| v * (1.0 / v.length());
        let flat = |origin: Point3, normal: Point3, centre: Point3| {
            let length = normal.length();
            let (unit, from) = (normal * (1.0 / length), centre - origin);
            FlatFace {
                origin,
                normal,
                length,
                unit,
                tolerance: 1e-5,
                height: from.dot(unit),
                far: origin.length() + from.length(),
            }
        };
        let (mut told, mut pairs) = ([0_u32; 2], 0_u32);
        for at in [Point3::ZERO, Point3::new(3e5, -2e5, 7e4)] {
            for size in [0.5, 40.0, 3e4] {
                let mut within = Extent3d::new();
                within.add_point(at - Point3::new(size, 0.3 * size, 0.1 * size));
                within.add_point(at + Point3::new(0.2 * size, size, 0.4 * size));
                let centre = within.mid();
                let among = Within::of(&within, centre);
                for n in [
                    Point3::Z,
                    unit(Point3::new(1.0, 2.0, -0.5)),
                    unit(Point3::new(-3.0, 0.1, 0.2)),
                ] {
                    let side = unit(n.cross(Point3::new(0.3, -0.2, 0.9)));
                    for lean in [0.0, 1e-16, 1e-9, 1e-3, 0.4, 3.0, 1e6, 1e17] {
                        for turned in [1.0, -1.0] {
                            let m = unit(n * turned + side * lean);
                            for gap in [0.0, 1e-9, 2e-5, 0.1 * size, 9.0 * size] {
                                let p = flat(at + side * (0.2 * size), n * 2.5, centre);
                                let origin = p.origin + n * gap - side * (0.7 * size);
                                let q = flat(origin, m * 0.3, centre);
                                let offset = (q.origin - p.origin).dot(p.unit);
                                let least =
                                    least_gap_over(&within, p.unit, q.unit, offset, q.origin);
                                let [low, high] = p.gap_over(&q, &among);
                                let what = format!("{size} at {at:?}: {n:?} {m:?} gap {gap}");
                                assert!(
                                    low <= least && least <= high,
                                    "{what}: {low} {least} {high}"
                                );
                                if lean == 0.0 {
                                    let apart = offset.abs();
                                    assert!(low <= apart && apart <= high, "{what}: {apart}");
                                }
                                pairs += 1;
                                told[0] += u32::from(high < 0.0);
                                told[1] += u32::from(low > 0.0);
                            }
                        }
                    }
                }
            }
        }
        // most pairs are told one way or the other: the rest stand within the roundings
        assert!(
            told[0] > pairs / 4 && told[1] > pairs / 10,
            "{told:?} of {pairs}"
        );
    }

    /// Two boxes, the second raised by 2e-5, more than the tolerance that makes two planes one.
    /// Side by side, their tops and bottoms make a step 2e-5 high, which the join must resolve.
    /// With 4.4 of air between them the planes are as near, but no face of one comes near a face
    /// of the other. Both pairs count at first, and only the one with air between is noted. Where
    /// far planes are left out, the step still counts and the boxes with air between them keep
    /// their tolerances (#39015): the nearest pair left is the first's top and the second's
    /// bottom, 0.25 less the rise apart.
    #[test]
    fn parallel_planes_of_faces_far_apart_are_noted_and_can_be_left_out() {
        let mut k = Kernel::default();
        let rise = 2e-5;
        for (x, near) in [(0.6, true), (5.0, false)] {
            for leave_out in [false, true] {
                let far_planes = if leave_out {
                    FarPlanes::leaving_out()
                } else {
                    FarPlanes::default()
                };
                k.set_contact_readings(ContactReadings::default().with_far_planes(&far_planes));
                let mut a = crate::primitive::api_primitives::create_box(
                    &mut k,
                    Point3::ZERO,
                    0.6,
                    0.4,
                    0.25,
                )
                .unwrap();
                let mut b = crate::primitive::api_primitives::create_box(
                    &mut k,
                    Point3::new(x, 0.0, rise),
                    0.6,
                    0.4,
                    0.25,
                )
                .unwrap();
                let before = (a.tolerance(), b.tolerance());
                // in both orders the same
                let found = [
                    distinct_parallel_planes(&k, &a, &b).unwrap(),
                    distinct_parallel_planes(&k, &b, &a).unwrap(),
                ];
                matched_tolerances(&mut k, &mut a, &mut b).unwrap();
                let after = (a.tolerance(), b.tolerance());
                if near || !leave_out {
                    assert!(found.iter().all(|s| (s - rise).abs() < gamma(64)));
                    assert!(after.0 < before.0 && after.1 < before.1);
                } else {
                    assert!(found.iter().all(|s| (s - (0.25 - rise)).abs() < gamma(256)));
                    assert_eq!(after, before);
                }
                assert_eq!(far_planes.any_met(), !near);
            }
        }
        k.set_contact_readings(ContactReadings::default());
    }

    /// The search for a grown corner beside an edge stops at a cancel among the corners too, not
    /// only among the edges it reads first.
    #[test]
    fn the_search_for_a_grown_corner_stops_at_a_cancel_among_the_corners() {
        use crate::error::SolidError;
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Point3::ZERO, 0.6, 0.4, 0.25).unwrap();
        let b = create_box(&mut k, Point3::new(5.0, 0.0, 0.0), 0.6, 0.4, 0.25).unwrap();
        let corners: Vec<_> = a.vertices().ids().collect();
        for &v in &corners {
            vertex::set_tolerance(&mut a, v, 1.6e-4, true, true).unwrap();
        }
        let need = 1e-5;
        let edges = u64::try_from(b.edges().ids().count()).unwrap();
        for corner in 1..=u64::try_from(corners.len()).unwrap() {
            k.set_cancel_token(CancelToken::after_polls(edges + corner));
            let found = grown_corner_beside_an_edge(&k, &a, &b, need, 0.0);
            assert!(
                matches!(found, Err(SolidError::Cancelled { .. })),
                "corner {corner}: {found:?}"
            );
        }
        k.set_cancel_token(CancelToken::after_polls(u64::MAX));
        assert!(!grown_corner_beside_an_edge(&k, &a, &b, need, 0.0).unwrap());
    }

    /// Two blocks whose faces stand 2e-4 apart, one with a corner grown to 1.6e-4: the matching
    /// before a boolean leaves the corner, the bodies' tolerances resolving the gap, and
    /// [`tighten_grown_corners`] tightens it. Where the other block ends short of the corner,
    /// nothing changes.
    #[test]
    fn a_grown_corner_is_tightened_only_beside_an_edge_of_the_other_operand() {
        use crate::primitive::api_primitives::create_box;

        let gap = 2e-4;
        let need = zone_tolerance(FEATURE_MARGIN * gap);
        for (width, beside) in [(0.4, true), (0.2, false)] {
            let mut k = Kernel::default();
            let mut a = create_box(&mut k, Point3::ZERO, 0.6, 0.4, 0.25).unwrap();
            let mut b = create_box(&mut k, Point3::new(gap, 0.0, 0.0), 0.6, width, 0.25).unwrap();
            assert!(!has_grown_corner(&k, &a, &b).unwrap());
            let v = {
                let far = |v: &crate::topology::VertexId| a.vertex(*v).unwrap().point.y > 0.3;
                a.vertices().ids().find(far).unwrap()
            };
            vertex::set_tolerance(&mut a, v, 1.6e-4, true, true).unwrap();
            assert!(a.tolerance() < need, "{}", a.tolerance());
            matched_tolerances(&mut k, &mut a, &mut b).unwrap();
            let grown = |a: &Brep| a.vertex(v).unwrap().tolerance;
            assert!((grown(&a) - 1.6e-4).abs() < 1e-12, "{}", grown(&a));
            assert_eq!(has_grown_corner(&k, &a, &b).unwrap(), beside);
            assert_eq!(
                tighten_grown_corners(&mut k, &mut a, &mut b).unwrap(),
                beside
            );
            assert_eq!(grown(&a) <= need, beside, "{} for {need}", grown(&a));
        }
    }

    /// #32094: a block and the same block lifted to overlap it by `gap`, turned together. Their
    /// normals lean by a rounding, and the gap between the first one's top and the other's
    /// bottom is still found, less at most what that lean adds across the block. A block whose
    /// bottom really leans, and meets the top inside it, bounds no gap. One whose bottom lies
    /// 1.2e-4 deep at one end of the top and 8e-5 at the other does, though 1.2e-4 alone, eight
    /// times the default zone and more, would ask for no finer one.
    #[test]
    fn supports_leaning_by_a_rounding_bound_the_gap_between_them() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        let (c, s) = (0.8, 0.6);
        // (each the product of two 3-4-5 turns)
        let x = Point3::new(c, s * c, s * s);
        let y = Point3::new(-s, c * c, c * s);
        for at in [Point3::ZERO, Point3::new(100_000.0, -200_000.0, 50_000.0)] {
            for size in [0.6, 60.0, 60_000.0] {
                let turn = Axis2Placement::new(at, x, y);
                let height = size * 5.0 / 12.0;
                let mut block = |corner: Point3, placement: &Axis2Placement| {
                    let mut b = create_box(&mut k, corner, size, size * 2.0 / 3.0, height).unwrap();
                    transform(&mut k, &mut b, placement, None, false).unwrap();
                    b
                };
                // a block whose bottom is `deep` under the top at one end, and `rise` less at
                // the other
                let leaning = |deep: f64, rise: f64| {
                    Axis2Placement::new(
                        at + turn.transform_vector(Point3::new(0.0, 0.0, height - deep)),
                        turn.transform_vector(Point3::new(1.0, 0.0, rise / size)),
                        turn.transform_vector(Point3::Y),
                    )
                };
                let gap = 2e-5;
                let a = block(Point3::ZERO, &turn);
                let lifted = block(Point3::new(0.0, 0.0, height - gap), &turn);
                let crossing = block(Point3::ZERO, &leaning(gap, 2.0 * gap));
                let apart = block(Point3::ZERO, &leaning(1.2e-4, 4e-5));
                let bound = |b: &Brep| distinct_parallel_planes(&k, &a, b).unwrap();
                let found = bound(&lifted);
                // Coordinates to 2.1e5 are held to 2.9e-11, a frame's axes to a few 1e-16.
                assert!(
                    found <= gap + 1e-9 && found > gap - 1e-9,
                    "size {size} at {at:?}: {found:e}"
                );
                let met = bound(&crossing);
                assert!(met > 1e-3 * size, "size {size} at {at:?}: {met:e}");
                // no more than the planes' least distance over the top, and past a contact
                let least = bound(&apart);
                assert!(
                    least <= 8e-5 + 1e-9 && least > 2e-5,
                    "size {size} at {at:?}: {least:e}"
                );
            }
        }
    }

    /// tangency-labs/solidcore#3745: the walls of two cylinders of one radius on axes `d` apart
    /// bound a crescent `d` thick, turned and far out too. Radii that differ take that off one of
    /// the two crescents. No gap: axes within the contact tolerance, a crescent too thick to ask
    /// for a finer zone, a wall inside the other all round, a thin rod against the bore's wall,
    /// walls end to end, and axes whose lean lets the walls meet inside the first one.
    #[test]
    fn two_cylinder_walls_a_hair_apart_bound_a_crescent() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        let turned = Point3::new(0.64, 0.48, 0.6);
        for at in [Point3::ZERO, Point3::new(1000.0, -2000.0, 500.0)] {
            for (x, y) in [
                (Point3::X, Point3::Y),
                (turned, Point3::new(-0.6, 0.8, 0.0)),
            ] {
                let turn = Axis2Placement::new(at, x, y);
                let mut gap = |offset: Point3, radius: f64, lean: f64| {
                    let mut a = create_cylinder(&mut k, Point3::ZERO, 12.7, 30.0).unwrap();
                    let mut b = create_cylinder(&mut k, Point3::ZERO, radius, 30.0).unwrap();
                    let leaning =
                        Axis2Placement::new(offset, Point3::new(1.0, 0.0, lean), Point3::Y);
                    transform(&mut k, &mut b, &leaning, None, false).unwrap();
                    transform(&mut k, &mut a, &turn, None, false).unwrap();
                    transform(&mut k, &mut b, &turn, None, false).unwrap();
                    distinct_parallel_cylinders(&k, &a, &b).unwrap()
                };
                for (offset, radius, want) in [
                    (Point3::new(1.5e-5, 0.0, 10.0), 12.7, 1.5e-5),
                    (Point3::new(-1.2e-5, 1.6e-5, 0.0), 12.7, 2e-5),
                    (Point3::new(3e-5, 0.0, 0.0), 12.7 - 1e-5, 2e-5),
                ] {
                    let found = gap(offset, radius, 0.0);
                    assert!(
                        found <= want + 1e-11 && found > want - 1e-9,
                        "{offset:?}, radius {radius} at {at:?}: {found:e} for {want:e}"
                    );
                }
                for (offset, radius, lean) in [
                    (Point3::new(9e-6, 0.0, 0.0), 12.7, 0.0),
                    (Point3::new(1e-3, 0.0, 0.0), 12.7, 0.0),
                    (Point3::new(1.5e-5, 0.0, 0.0), 12.6, 0.0),
                    (Point3::new(7.700_015, 0.0, 0.0), 5.0, 0.0),
                    (Point3::new(1.5e-5, 0.0, 30.0), 12.7, 0.0),
                    (Point3::new(1.5e-5, 0.0, 0.0), 12.7, 1e-6),
                ] {
                    let found = gap(offset, radius, lean);
                    assert!(
                        found.is_infinite(),
                        "{offset:?}, radius {radius}, lean {lean} at {at:?}: {found:e}"
                    );
                }
            }
        }
    }

    /// The search for a crescent stops at a cancel among the pairs of walls too, not only among the
    /// faces it reads first.
    #[test]
    fn the_search_for_a_crescent_stops_at_a_cancel_among_the_walls() {
        use crate::error::SolidError;
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let a = create_cylinder(&mut k, Point3::ZERO, 2.0, 3.0).unwrap();
        let b = create_cylinder(&mut k, Point3::new(1.0, 0.0, 0.0), 2.0, 3.0).unwrap();
        let faces = u64::try_from(a.faces().ids().count() + b.faces().ids().count()).unwrap();
        for polls in [1, faces + 1] {
            k.set_cancel_token(CancelToken::after_polls(polls));
            let found = distinct_parallel_cylinders(&k, &a, &b);
            assert!(
                matches!(found, Err(SolidError::Cancelled { .. })),
                "{polls}: {found:?}"
            );
        }
        k.set_cancel_token(CancelToken::after_polls(u64::MAX));
        assert!(distinct_parallel_cylinders(&k, &a, &b)
            .unwrap()
            .is_infinite());
    }

    /// A block whose side is the plane x = `at.x`, and an r 5 cylinder standing along it, `d`
    /// into it, 5 longer than the block at both ends.
    fn block_and_sunk_cylinder(k: &mut Kernel, at: Point3, d: f64) -> (Brep, Brep) {
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let block = create_box(k, at + Point3::new(0.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let axis = at + Point3::new(d - 5.0, 0.0, -5.0);
        (block, create_cylinder(k, axis, 5.0, 20.0).unwrap())
    }

    /// Between the coincidence tolerance, 1e-5, and the two zones' sum, 2e-5, the depth is
    /// found, at the origin and 1 km out (2^20, where 2^-16 = 1.526e-5 is stored exactly). At or
    /// under the first it is a contact, past the second every site tells the two apart, and a
    /// cylinder that stops 1e-5 short of the plane does not cross it.
    #[test]
    fn a_cylinder_sunk_past_the_coincidence_tolerance_is_a_feature() {
        let mut k = Kernel::default();
        let far = Point3::new(1_048_576.0, 0.0, 0.0);
        for (at, d) in [
            (Point3::ZERO, 1.01e-5),
            (Point3::ZERO, 1.99e-5),
            (Point3::ZERO, 1.0 / 65_536.0),
            (far, 1.0 / 65_536.0),
        ] {
            let (block, cylinder) = block_and_sunk_cylinder(&mut k, at, d);
            let found = distinct_sunk_cylinders(&k, &block, &cylinder).unwrap();
            // a depth from below, short by at most the rounding it is read with
            let round = gamma(64) * (at.length() + 50.0);
            assert!(found <= d + round && found >= d - round, "{d}: {found}");
            assert!(distinct_sunk_cylinders(&k, &cylinder, &block)
                .unwrap()
                .is_infinite());
        }
        for d in [-1.5e-5, -1e-5, 0.0, 5e-6, 1e-5, 2.01e-5, 1e-3, 5.0] {
            let (mut block, mut cylinder) = block_and_sunk_cylinder(&mut k, Point3::ZERO, d);
            assert!(
                distinct_sunk_cylinders(&k, &block, &cylinder)
                    .unwrap()
                    .is_infinite(),
                "{d}"
            );
            let zones = (block.tolerance(), cylinder.tolerance());
            resolve_sunk_cylinders(&mut k, &mut block, &mut cylinder).unwrap();
            assert_eq!((block.tolerance(), cylinder.tolerance()), zones, "{d}");
        }
    }

    /// The operands keep their zones until the kernel is asked to tell the two apart. Then both
    /// work at an eighth of the depth, so their sum is a quarter of it.
    #[test]
    fn a_sunk_cylinder_sets_the_zone_of_both_operands() {
        let mut k = Kernel::default();
        let d = 1.5e-5;
        let (mut block, mut cylinder) = block_and_sunk_cylinder(&mut k, Point3::ZERO, d);
        let own = block.tolerance();
        assert!(has_sunk_cylinder(&k, &block, &cylinder).unwrap());
        assert!(has_sunk_cylinder(&k, &cylinder, &block).unwrap());
        let came = matched_tolerances(&mut k, &mut block, &mut cylinder).unwrap();
        assert_eq!(came, None);
        assert_eq!((block.tolerance(), cylinder.tolerance()), (own, own));
        k.set_sunk_cylinders_apart(true);
        let came = matched_tolerances(&mut k, &mut block, &mut cylinder).unwrap();
        assert_eq!(came, Some(own));
        for zone in [block.tolerance(), cylinder.tolerance()] {
            assert!((zone - d / 8.0).abs() <= 1e-6 * d, "{zone}");
        }
    }

    /// A body made finer for the boolean goes back to the zone it came with, every face, edge and
    /// vertex with it; a pair that was not made finer leaves its result as it is; and a slab
    /// 1.5e-5 thick, whose two sides would be one at 1e-5 each, stays at the finer zone.
    #[test]
    fn a_result_goes_back_to_the_zone_its_operands_came_with() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 10.0).unwrap();
        let own = block.tolerance();
        let fine = zone_tolerance(FEATURE_MARGIN * 1.5e-5);
        tightened(&mut k, &mut block, fine).unwrap();
        coarser(own).give_back(&mut k, &mut block).unwrap();
        assert!(block.tolerance() < own);
        let back = coarser(own).back_to(Some(own));
        back.give_back(&mut k, &mut block).unwrap();
        assert_eq!(block.tolerance(), own);
        assert!(block
            .faces()
            .ids()
            .all(|f| block.face(f).unwrap().tolerance >= own));
        assert!(block
            .edges()
            .ids()
            .all(|e| block.edge(e).unwrap().tolerance >= own));
        assert!(block
            .vertices()
            .ids()
            .all(|v| block.vertex(v).unwrap().tolerance >= own));
        let mut slab = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 1.5e-5).unwrap();
        tightened(&mut k, &mut slab, fine).unwrap();
        back.give_back(&mut k, &mut slab).unwrap();
        assert!(slab.tolerance() < own);
    }

    /// A leaning cylinder is as deep as at its shallower end on the flat face. The block spans
    /// 5 to 15 along the 20 long axis, so a slope of 1e-7 leaves 1.5e-5 - 15e-7 there, and 3e-7
    /// leaves 1.05e-5, though the free end past the block is at 0.9e-5, a contact. A slope of
    /// 1e-6 takes the wall out of the plane at 15, and no groove runs along the face.
    #[test]
    fn a_leaning_cylinder_is_as_deep_as_its_shallow_end_on_the_face() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::{create_box, create_cylinder_on};
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let mut leaning = |slope: f64| {
            let frame = Axis2Placement::new(
                Point3::new(1.5e-5 - 5.0, 0.0, -5.0),
                Point3::new(1.0, 0.0, slope),
                Point3::Y,
            );
            let cylinder = create_cylinder_on(&mut k, &frame, 5.0, 20.0).unwrap();
            distinct_sunk_cylinders(&k, &block, &cylinder).unwrap()
        };
        for (slope, depth) in [(1e-7, 1.35e-5), (3e-7, 1.05e-5)] {
            let found = leaning(slope);
            assert!((found - depth).abs() < 1e-10, "{slope}: {found}");
        }
        assert!(leaning(1e-6).is_infinite());
    }

    /// The plane of the block's side runs on past it, but a cylinder that crosses it only there
    /// meets no material.
    #[test]
    fn a_cylinder_sunk_into_the_plane_beside_the_face_is_no_feature() {
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        for at in [
            Point3::new(1.5e-5 - 5.0, 11.0, -5.0),
            Point3::new(1.5e-5 - 5.0, 0.0, 11.0),
        ] {
            let cylinder = create_cylinder(&mut k, at, 5.0, 20.0).unwrap();
            assert!(distinct_sunk_cylinders(&k, &block, &cylinder)
                .unwrap()
                .is_infinite());
        }
    }

    /// A box resting on a block's top is joined to it up to a gap of half the zone, 5e-6 as the
    /// bodies come and 9.4e-7 at the finer one, whichever of the two is asked; so is a pin in a
    /// hole. Between the two gaps the finer zone would open the contact.
    #[test]
    fn a_face_resting_past_the_finer_zone_is_found() {
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let mut k = Kernel::default();
        let zone = zone_tolerance(FEATURE_MARGIN * 1.5e-5);
        for (gap, past) in [
            (0.0, false),
            (9e-7, false),
            (1e-6, true),
            (4.9e-6, true),
            (7e-6, false),
            (2e-5, false),
        ] {
            let plate = create_box(&mut k, Point3::ZERO, 40.0, 20.0, 5.0).unwrap();
            let foot =
                create_box(&mut k, Point3::new(4.0, 4.0, 5.0 + gap), 6.0, 12.0, 3.0).unwrap();
            assert_eq!(rests_past(&k, &plate, &foot, zone).unwrap(), past, "{gap}");
            assert_eq!(rests_past(&k, &foot, &plate, zone).unwrap(), past, "{gap}");
            let pin = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
            let bore = create_cylinder(&mut k, Point3::ZERO, 5.0 + gap, 10.0).unwrap();
            assert_eq!(rests_past(&k, &pin, &bore, zone).unwrap(), past, "{gap}");
        }
    }

    /// Faces that only cross or pass each other do not rest on one another, however near a vertex
    /// of the one lies to the other: the end disc of a cylinder, its one vertex 3e-6 over the top
    /// of a block it stands square to, and the wall of a cylinder beside a parallel one 0.006 off
    /// across their seams, whose seams are sqrt(25 + 0.006^2) - 5 = 3.6e-6 apart.
    #[test]
    fn a_vertex_near_a_face_does_not_rest_the_whole_face_on_it() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::{create_box, create_cylinder, create_cylinder_on};
        let mut k = Kernel::default();
        let zone = zone_tolerance(FEATURE_MARGIN * 1.5e-5);
        let block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 10.0).unwrap();
        // the seam lies along the frame's x axis
        let across = Point3::new(20.0, 15.0, 15.0 + 3e-6);
        let frame = Axis2Placement::new(across, -Point3::Z, Point3::Y);
        let lying = create_cylinder_on(&mut k, &frame, 5.0, 10.0).unwrap();
        let near = lying.vertices().ids().any(|v| {
            let height = lying.vertex(v).unwrap().point.z - 10.0;
            (height - 3e-6).abs() < 1e-12
        });
        assert!(near, "the seam is the lowest line");
        let pin = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let beside = create_cylinder(&mut k, Point3::new(0.0, 0.006, 20.0), 5.0, 10.0).unwrap();
        let passing = create_cylinder(&mut k, Point3::new(0.0, 0.006, 5.0), 5.0, 10.0).unwrap();
        for (a, b) in [(&block, &lying), (&pin, &beside), (&pin, &passing)] {
            assert!(!rests_past(&k, a, b, zone).unwrap());
            assert!(!rests_past(&k, b, a, zone).unwrap());
        }
    }

    #[test]
    fn the_sunk_cylinder_searches_poll() {
        use crate::error::SolidError;
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        let (block, cylinder) = block_and_sunk_cylinder(&mut k, Point3::ZERO, 1.5e-5);
        // one poll per face of the cylinder's body, then one per face of the block
        for fuel in [0, u64::try_from(cylinder.faces().ids().count()).unwrap()] {
            k.set_cancel_token(CancelToken::with_fuel(fuel));
            assert!(matches!(
                distinct_sunk_cylinders(&k, &block, &cylinder),
                Err(SolidError::OutOfFuel {
                    operation: OP_SUNK_CYLINDERS,
                    ..
                })
            ));
        }
        k.set_cancel_token(CancelToken::with_fuel(0));
        assert!(matches!(
            rests_past(&k, &block, &cylinder, 1e-6),
            Err(SolidError::OutOfFuel { .. })
        ));
    }

    /// A tool's foot that leans by `lean` about z beside a block's side (tangency-labs/solidcraft#43586):
    /// the block is 24 x 6 x 24, its side y = 6; the foot's plane passes 0.000021 under the side at
    /// x = 15 and rises by `lean` along x, the tool over z from 10 to 24. Over the block's box, x
    /// from 0 to 24, the plane is nearest the side at x = 24, 0.000021 - 9 lean under it: 0.000012
    /// for a lean of 1e-6, which bounds the gap, though the lean times the box's farthest corner
    /// from the foot's corner at x = 15 (21.4) is more than the gap. Across the block's height and
    /// depth the lean takes nothing off. The bound is the same for a tool from x = 30 back to 15,
    /// its plane's origin at x = 30 outside the box, where the plane is only 0.000006 under the
    /// side. A lean of 3e-6 brings the plane through the side inside the box, and the pair bounds
    /// nothing: the next nearest planes, the tool's end and the block's, are about 1 apart.
    #[test]
    fn a_plane_leaning_by_a_hair_about_a_line_bounds_the_gap_at_the_boxs_corners() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::ZERO, 24.0, 6.0, 24.0).unwrap();
        let foot = 6.0 - 0.000021;
        // a tool 3 deep and 14 high, along x from 15 to 23, or back from 30 to 15 (and from z = 24
        // down, to keep its frame right-handed)
        let tool = |k: &mut Kernel, lean: f64, back: bool| {
            let up = Point3::new(-lean, 1.0, 0.0);
            let (long, at, x) = if back {
                let at = Point3::new(30.0, foot + 15.0 * lean, 24.0);
                (15.0, at, Point3::new(-1.0, -lean, 0.0))
            } else {
                (
                    8.0,
                    Point3::new(15.0, foot, 10.0),
                    Point3::new(1.0, lean, 0.0),
                )
            };
            let mut b = create_box(k, Point3::ZERO, long, 3.0, 14.0).unwrap();
            transform(k, &mut b, &Axis2Placement::new(at, x, up), None, false).unwrap();
            b
        };
        for (lean, back, bound) in [
            (0.0, false, 0.000021),
            (1e-6, false, 0.000012),
            (1e-6, true, 0.000012),
            (3e-7, false, 0.0000183),
        ] {
            let t = tool(&mut k, lean, back);
            let found = distinct_parallel_planes(&k, &block, &t).unwrap();
            // the box reaches past x = 24 by its tolerance, which the lean takes 1e-11 more off;
            // the planes are held to a few 1e-15
            assert!(
                (found - bound).abs() < 1e-10,
                "lean {lean} {back}: {found:e}"
            );
        }
        let t = tool(&mut k, 3e-6, false);
        let met = distinct_parallel_planes(&k, &block, &t).unwrap();
        assert!(met > 0.9, "{met:e}");
    }

    #[test]
    fn a_fine_tool_does_not_prevent_refining_the_stock_rim() {
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let at = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let gap = 1.0 / 131_072.0;
        let fine_zone = 1e-7;
        let mut stock = create_cylinder(&mut k, at, 10_000.0, 30_000.0).unwrap();
        let mut tool =
            create_cylinder(&mut k, at + 15_000.0 * Point3::Z, 10_000.0 - gap, 15_000.0).unwrap();
        tightened(&mut k, &mut tool, fine_zone).unwrap();
        assert!(shortest_edge(&tool).unwrap() * FEATURE_MARGIN > stock.tolerance());

        matched_tolerances(&mut k, &mut stock, &mut tool).unwrap();
        // The rim rule budgets one quarter of the radial gap for the
        // intersection tolerance. The body zone is half of that.
        assert!(
            stock.tolerance() <= gap / 8.0,
            "stock zone {}, radial gap {gap}",
            stock.tolerance()
        );
        assert_eq!(tool.tolerance(), fine_zone);
    }

    /// #36208: 3 m from the origin two evaluations of a point can differ by 2^11 units in the
    /// last place of its largest coordinate, 2^11 * 2^-41 = 9.3e-10. Rims 1.07e-12 apart are one
    /// contact there, so no finer zone is tried: the match costs the polls of equal rims. Rims
    /// 1e-8 apart are two, as are rims 1.07e-12 apart about the origin, where the bound is
    /// 2^11 * 2^-51 = 9.1e-13.
    #[test]
    fn rims_closer_than_their_coordinates_resolve_are_one_contact() {
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_cylinder;

        let filled = 2.500_000_000_001_071_6;
        let far = Point3::new(3028.95, 3251.2, 2392.875);
        let clearance = |at, radius| {
            let mut k = Kernel::default();
            let a = create_cylinder(&mut k, at, radius, 12.7).unwrap();
            let b = create_cylinder(&mut k, at, 2.5, 12.7).unwrap();
            distinct_circular_rims(&k, &a, &b).unwrap()
        };
        assert!(clearance(far, filled).is_infinite());
        assert!(clearance(far, 2.5).is_infinite());
        let wide = clearance(far, 2.5 + 1e-8);
        assert!((wide - 1e-8).abs() < 1e-11, "{wide:e}");
        let near = clearance(Point3::ZERO, filled);
        assert!((near - (filled - 2.5)).abs() < 1e-13, "{near:e}");

        let polls = |radius| {
            let mut k = Kernel::default();
            let mut a = create_cylinder(&mut k, far, radius, 12.7).unwrap();
            let mut b = create_cylinder(&mut k, far, 2.5, 12.7).unwrap();
            let zones = (a.tolerance(), b.tolerance());
            let counted = CancelToken::after_polls(u64::MAX);
            k.set_cancel_token(counted.clone());
            matched_tolerances(&mut k, &mut a, &mut b).unwrap();
            assert_eq!((a.tolerance(), b.tolerance()), zones);
            counted.polls().unwrap()
        };
        assert_eq!(polls(filled), polls(2.5));
    }

    /// #34750: a torus of radii 30 and 8 has its own seam round its outer equator, a circle of
    /// radius 38. A coaxial cylinder's wall of radius 38 + g is g from it: two places where g is
    /// past the coincidence tolerance (1e-5) and within the two zones' sum (2e-5), whether the
    /// wall is outside the circle or inside it. One place below that, and too far to be confused
    /// above it. A wall that ends short of the circle's plane isn't beside it.
    #[test]
    fn a_torus_seam_a_hair_from_a_coaxial_wall_is_another_place() {
        use crate::primitive::api_primitives::{create_cylinder, create_torus};

        let clearance = |g: f64, low: f64| {
            let mut k = Kernel::default();
            let torus = create_torus(&mut k, Point3::ZERO, 30.0, 8.0).unwrap();
            let base = Point3::new(0.0, 0.0, low);
            let wall = create_cylinder(&mut k, base, 38.0 + g, 30.0).unwrap();
            let one = distinct_smooth_circles(&k, &torus, &wall).unwrap();
            let other = distinct_smooth_circles(&k, &wall, &torus).unwrap();
            assert!(one.to_bits() == other.to_bits(), "{one:e} {other:e}");
            one
        };
        for g in [1.2e-5_f64, 1.9e-5, -1.2e-5, -1.9e-5] {
            let found = clearance(g, -15.0);
            assert!((found - g.abs()).abs() < 1e-12, "{g:e}: {found:e}");
        }
        for g in [0.0, 5e-6, -5e-6, 3e-5, -3e-5] {
            assert!(clearance(g, -15.0).is_infinite(), "{g:e}");
        }
        assert!(clearance(1.5e-5, 1.0).is_infinite());
    }

    /// #34750: the same seam, of radius 38, beside a cylinder's wall of radius 38 + g whose axis
    /// stands m to one side of the torus's: the wall comes within g − m of the seam, not g, and
    /// that is the gap a finer zone has to resolve. With m past g the two cross.
    #[test]
    fn a_wall_moved_sideways_is_as_near_a_torus_seam_as_its_nearest_side() {
        use crate::primitive::api_primitives::{create_cylinder, create_torus};

        for (g, m, apart) in [
            (1.9e-5, 5e-6, true),
            (1.5e-5, 2e-6, true),
            (1.5e-5, 1e-5, true),
            (1.2e-5, 1.3e-5, false),
        ] {
            let mut k = Kernel::default();
            let torus = create_torus(&mut k, Point3::ZERO, 30.0, 8.0).unwrap();
            let base = Point3::new(0.6 * m, 0.8 * m, -15.0);
            let wall = create_cylinder(&mut k, base, 38.0 + g, 30.0).unwrap();
            let found = distinct_smooth_circles(&k, &torus, &wall).unwrap();
            if apart {
                assert!((found - (g - m)).abs() < 1e-12, "{g:e} {m:e}: {found:e}");
            } else {
                assert!(found.is_infinite(), "{g:e} {m:e}: {found:e}");
            }
        }
    }

    /// #34750: a circle of radius 0.04 lies g above a ball of radius 1e5, round its top. The gap
    /// is the difference of two numbers near 1e5, whose spacing is 2^-36 = 1.5e-11, so the size it
    /// is read at is the ball's and its centre's, not the circle's.
    #[test]
    fn the_gap_over_a_large_ball_is_read_at_the_balls_size() {
        use crate::primitive::api_primitives::create_sphere;

        let mut k = Kernel::default();
        let (ball, circle, g) = (1e5_f64, 0.04_f64, 1.5e-5);
        let height = ((ball - circle) * (ball + circle)).sqrt() + g;
        let round = create_sphere(&mut k, Point3::new(0.0, 0.0, -height), ball).unwrap();
        let f = round.faces().ids().next().unwrap();
        let place = (Point3::ZERO, Point3::new(0.0, 0.0, 1.0), circle);
        let gap = coaxial_circle_gap(&k, &round, f, place).unwrap().unwrap();
        assert!((gap.about - g).abs() < 1e-10, "{:e}", gap.about);
        assert!(gap.moved.abs() < 1e-15, "{:e}", gap.moved);
        assert!(gap.size > 2.0 * ball, "{:e}", gap.size);
    }

    /// #34750: a wall 1.5e-5 outside a torus's seam all round, kept only over a narrow sector, is
    /// beside the seam it faces, wherever round the seam that is.
    #[test]
    fn a_wall_over_a_narrow_sector_is_beside_the_seam_it_faces() {
        use crate::boolean::api_brep::boolean_intersection;
        use crate::primitive::api_primitives::{create_box, create_cylinder, create_torus};

        let clearance = |corner: [f64; 2], size: [f64; 2]| {
            let mut k = Kernel::default();
            let torus = create_torus(&mut k, Point3::ZERO, 30.0, 8.0).unwrap();
            let base = Point3::new(0.0, 0.0, -15.0);
            let rod = create_cylinder(&mut k, base, 38.0 + 1.5e-5, 30.0).unwrap();
            let corner = Point3::new(corner[0], corner[1], -20.0);
            let slab = create_box(&mut k, corner, size[0], size[1], 40.0).unwrap();
            let wall = boolean_intersection(&mut k, rod, slab).unwrap();
            distinct_smooth_circles(&k, &torus, &wall).unwrap()
        };
        // about 9 degrees of the wall, along x and along y, and a sliver of it
        for (corner, size) in [
            ([10.0, -3.0], [40.0, 6.0]),
            ([-3.0, 10.0], [6.0, 40.0]),
            ([-50.0, 1.0], [40.0, 0.5]),
        ] {
            let found = clearance(corner, size);
            assert!((found - 1.5e-5).abs() < 1e-12, "{corner:?}: {found:e}");
        }
        // a slab that ends inside the seam has none of the wall
        assert!(clearance([-3.0, 10.0], [6.0, 10.0]).is_infinite());
    }

    /// #34750: the ends of a pin of radius 5 are circles g from the wall of radius 5 + g it stands
    /// in: two places for g past the coincidence tolerance (1e-5) and within the two zones' sum
    /// (2e-5), and one, or too far to be confused, otherwise. A wall the pin stands clear past the
    /// end of isn't beside it. Nor is a ball of radius 5 + g about an end: it falls away from the
    /// pin's radius, and closes on it.
    #[test]
    fn a_pins_end_a_hair_from_a_coaxial_wall_is_another_place() {
        use crate::primitive::api_primitives::{create_cylinder, create_sphere};

        let clearance = |g: f64, low: f64| {
            let mut k = Kernel::default();
            let pin = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
            let base = Point3::new(0.0, 0.0, low);
            let wall = create_cylinder(&mut k, base, 5.0 + g, 14.0).unwrap();
            let one = distinct_smooth_circles(&k, &pin, &wall).unwrap();
            let other = distinct_smooth_circles(&k, &wall, &pin).unwrap();
            assert!(one.to_bits() == other.to_bits(), "{one:e} {other:e}");
            one
        };
        for g in [1.2e-5_f64, 1.9e-5, -1.2e-5, -1.9e-5] {
            for low in [-2.0, -7.0, 0.0] {
                let found = clearance(g, low);
                assert!((found - g.abs()).abs() < 1e-12, "{g:e} {low}: {found:e}");
            }
        }
        for g in [0.0, 5e-6, -5e-6, 3e-5, -3e-5] {
            assert!(clearance(g, -2.0).is_infinite(), "{g:e}");
        }
        assert!(clearance(1.5e-5, 11.0).is_infinite());

        let mut k = Kernel::default();
        let pin = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let ball = create_sphere(&mut k, Point3::ZERO, 5.0 + 1.5e-5).unwrap();
        assert!(distinct_smooth_circles(&k, &pin, &ball)
            .unwrap()
            .is_infinite());
    }

    #[test]
    fn the_rim_search_polls_even_when_the_centres_are_all_distinct() {
        use crate::error::SolidError;
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let a = create_cylinder(&mut k, Point3::ZERO, 2.0, 3.0).unwrap();
        let b = create_cylinder(&mut k, Point3::new(1.0, 0.0, 0.0), 2.0, 3.0).unwrap();
        // The build of the two lookups consumes one poll per edge. The next poll
        // must come from the search, even though no centre has a partner.
        let edges = a.edges().ids().count() + b.edges().ids().count();
        k.set_cancel_token(CancelToken::with_fuel(u64::try_from(edges).unwrap()));
        assert!(matches!(
            distinct_circular_rims(&k, &a, &b),
            Err(SolidError::OutOfFuel {
                operation: OP_DISTINCT_RIMS,
                ..
            })
        ));
    }

    /// Only the displaced diagonal corner has two distinct interior feet within
    /// the wide search band. A point on a single edge or its end keeps that contact.
    #[test]
    fn separate_drops_at_a_planar_corner_set_its_resolution() {
        let mut k = Kernel::default();
        let body =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 70.0, 35.0, 0.3)
                .unwrap();
        let zone = 1e-5;
        let feature = |q| {
            let other = Balls {
                by_x: vec![(q, zone)],
                widest: zone,
            };
            distinct_corner_feet(&k, &body, &other, zone).unwrap()
        };
        let d = 2e-5;
        let diagonal = feature(Point3::new(d, d, 0.0));
        assert!((diagonal - d).abs() < 1e-10);
        assert!(feature(Point3::new(d, 0.0, 0.0)).is_infinite());
        assert!(feature(Point3::ZERO).is_infinite());
    }

    #[test]
    fn translating_a_planar_corner_keeps_its_distinct_drops() {
        let mut k = Kernel::default();
        let zone = 1e-5;
        // The spacing at 1e9 is 2^-23. This shift is represented exactly both
        // there and at zero and lies strictly inside the 2e-5 intersection band.
        let d = 167.0 / 8_388_608.0;
        for x in [0.0, 1e9] {
            let corner = Point3::new(x, 0.0, 0.0);
            let body =
                crate::primitive::api_primitives::create_box(&mut k, corner, 70.0, 35.0, 0.3)
                    .unwrap();
            let feature = |q| {
                let other = Balls {
                    by_x: vec![(q, zone)],
                    widest: zone,
                };
                distinct_corner_feet(&k, &body, &other, zone).unwrap()
            };
            assert!((feature(corner + Point3::new(d, d, 0.0)) - d).abs() < 1e-10);
            assert!(feature(corner + Point3::new(d, 0.0, 0.0)).is_infinite());
            // A corner actually off the plane must stay off it after translation.
            assert!(feature(corner + Point3::new(d, d, 1e-7)).is_infinite());
        }
    }

    #[test]
    fn displaced_plate_union_has_the_nine_analytic_boundary_faces() {
        use crate::boolean::api_brep::boolean_union_constrained;
        use crate::geom::tol::USE_DEFAULT;
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::primitive_creation::p1::PrimitiveCreation;
        use crate::topology::brep::{p1, p2::is_manifold_solid, p3::new_brep};
        use crate::topology::face::p4::vertices;
        use std::collections::BTreeSet;

        let mut k = Kernel::default();
        let d = 2e-5;
        let ring = |shift, z| {
            [
                Point3::new(shift, shift, z),
                Point3::new(70.0, 0.0, z),
                Point3::new(70.0, 35.0, z),
                Point3::new(0.0, 35.0, z),
            ]
        };
        let mut plate = |corners: [Point3; 4], height| {
            let curves = (0..4)
                .map(|i| {
                    Curve::from(create_line_segment(corners[i], corners[(i + 1) % 4]).unwrap())
                })
                .collect();
            let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
            PrimitiveCreation::new(b.infinite_region(), 0, true)
                .create_linear_sweep(&mut k, &mut b, curves, Point3::Z, height, true)
                .unwrap();
            b.refresh_cached_topology();
            b
        };
        let mut upper = plate(ring(0.0, 0.0), 0.3);
        let mut lower = plate(ring(d, -0.6), 0.6);
        sized_tolerances(&mut k, &mut upper, &mut lower).unwrap();
        matched_tolerances(&mut k, &mut upper, &mut lower).unwrap();
        let mut joined = boolean_union_constrained(&mut k, upper, lower).unwrap();
        update_tolerances_after_boolean(&mut k, &mut joined).unwrap();
        assert!(is_manifold_solid(&joined).unwrap());
        assert!(check_brep(&mut k, &mut joined, CheckLevel::Level2)
            .unwrap()
            .is_valid());

        // Top and bottom rings supply eight corners. The interface supplies the
        // two displaced corners and both ends of the exposed ledge. The far back
        // corner continues straight through the interface and has no vertex there.
        let upper = ring(0.0, 0.3);
        let lower = ring(d, -0.6);
        let ledge = [
            Point3::ZERO,
            Point3::new(70.0, 0.0, 0.0),
            Point3::new(d, d, 0.0),
            Point3::new(0.0, 35.0, 0.0),
        ];
        let points = [upper, lower, ledge].concat();
        // Faces are top, bottom, ledge, two upper walls, two lower walls,
        // and the unbroken right and back walls. Euler then gives 19 edges.
        let borders: [&[usize]; 9] = [
            &[0, 1, 2, 3],
            &[4, 5, 6, 7],
            &[8, 9, 10, 11],
            &[0, 1, 8, 9],
            &[0, 3, 8, 11],
            &[4, 5, 9, 10],
            &[4, 7, 10, 11],
            &[1, 2, 5, 6, 9],
            &[2, 3, 6, 7, 11],
        ];
        let mut expected: BTreeSet<Vec<usize>> =
            borders.into_iter().map(<[usize]>::to_vec).collect();
        let faces = p1::faces(&joined, None).unwrap();
        assert_eq!(
            (
                faces.len(),
                p1::edges(&joined, None).unwrap().len(),
                p1::vertices(&joined, None).unwrap().len()
            ),
            (9, 19, 12)
        );
        let accuracy = gamma(128) * 70.0;
        for f in faces {
            let Some(SurfaceKind::Plane(plane)) =
                joined.face(f).unwrap().surface.as_ref().map(Surface::kind)
            else {
                panic!("each boundary patch has an analytic plane");
            };
            let pos = plane.position();
            let normal = pos.z_axis();
            let mut boundary = BTreeSet::new();
            for id in vertices(&joined, f, None, false, None).unwrap() {
                let p = joined.vertex(id).unwrap().point;
                let i = points
                    .iter()
                    .position(|q| p.distance(*q) <= accuracy)
                    .expect("vertex on the designed boundary");
                // The designed vertices enclose the entire trimmed planar patch:
                // their signed distances test the surface as well as its polygon.
                assert!((points[i] - pos.origin()).dot(normal).abs() <= accuracy * normal.length());
                boundary.insert(i);
            }
            assert!(expected.remove(&boundary.into_iter().collect::<Vec<_>>()));
        }
        assert!(expected.is_empty());
        let volume = brep_volume_default(&k, &mut joined, 1e-8).unwrap();
        let want = 70.0 * 35.0 * 0.3 + (70.0 * 35.0 - (70.0 + 35.0) * d / 2.0) * 0.6;
        assert!((volume - want).abs() < 1e-8);
    }

    /// The unit ball about the origin does not hold (1, 2^-27, 0) (2^27 = 134 217 728): the point lies
    /// sqrt(1 + 2^-54) from the centre, but that rounds to 1, so a plain comparison of the
    /// computed distance takes it in. The enclosed distance keeps it out, and a point a
    /// rounding's width inside still counts.
    #[test]
    fn a_point_a_rounding_past_the_ball_is_not_in_it() {
        let at = Point3::new(0.0, 0.0, 0.0);
        let past = Point3::new(1.0, 1.0 / 134_217_728.0, 0.0);
        assert!(
            past.distance(at) <= 1.0,
            "the plain distance rounds into the ball"
        );
        assert!(!within(past, at, 1.0));
        assert!(within(Point3::new(1.0 - 1e-12, 0.0, 0.0), at, 1.0));
    }

    /// The window of balls near an x holds every ball whose point is within the widest
    /// tolerance of it, in the order of x, and leaves out the balls farther than twice it.
    #[test]
    fn the_balls_near_an_x_hold_every_ball_that_can_reach_it() {
        let ball = |x: f64, tol: f64| (Point3::new(x, 1.0, 2.0), tol);
        let balls = Balls {
            by_x: vec![
                ball(-1.0, 1e-5),
                ball(9.9998, 1e-5),
                ball(10.0, 1e-4),
                ball(10.0001, 1e-5),
                ball(10.5, 1e-5),
            ],
            widest: 1e-4,
        };
        let near: Vec<f64> = balls.near(10.00005).iter().map(|b| b.0.x).collect();
        assert_eq!(near, vec![10.0, 10.0001]);
        let near: Vec<f64> = balls.near(9.9999).iter().map(|b| b.0.x).collect();
        assert_eq!(near, vec![9.9998, 10.0, 10.0001]);
        assert!(balls.near(5.0).is_empty());
    }

    /// On the first try, `matched_tolerances` keeps `main`'s edge-length budget and leaves a
    /// default peer untouched when the sub-default operand has long edges; the `FaceLoopsTouch`
    /// retry helper `tighten_coarse_to_sub_default_finer` tightens the default peer to the
    /// finer operand's zone tolerance in both operand orders.
    #[test]
    fn matched_tolerances_keeps_default_peer_until_finer_retry_both_orders() {
        let mut k = Kernel::default();
        let make_pair = |k: &mut Kernel| {
            let mut fine = crate::primitive::api_primitives::create_box(
                k,
                Point3::new(0.0, 0.0, 0.0),
                0.1,
                0.1,
                0.3,
            )
            .unwrap();
            tightened(k, &mut fine, 1e-6).unwrap();
            let coarse = crate::primitive::api_primitives::create_box(
                k,
                Point3::new(-2.0, -2.0, 0.0),
                4.0,
                4.0,
                1.0,
            )
            .unwrap();
            (fine, coarse)
        };
        let (mut fine, mut coarse) = make_pair(&mut k);
        matched_tolerances(&mut k, &mut fine, &mut coarse).unwrap();
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), ZONE_TOL_3D);
        assert!(tighten_coarse_to_sub_default_finer(&mut k, &mut fine, &mut coarse).unwrap());
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), 1e-6);

        let (mut fine, mut coarse) = make_pair(&mut k);
        matched_tolerances(&mut k, &mut coarse, &mut fine).unwrap();
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), ZONE_TOL_3D);
        assert!(tighten_coarse_to_sub_default_finer(&mut k, &mut coarse, &mut fine).unwrap());
        assert_eq!(fine.tolerance(), 1e-6);
        assert_eq!(coarse.tolerance(), 1e-6);
    }
}
