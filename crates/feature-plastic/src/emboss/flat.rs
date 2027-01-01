//! The planes a partial wall's wrap carries on onto (#5358, Task 3): a plane face tangent to the
//! wall across one of its lines along the axis continues the wall as one developable strip. In
//! wall coordinates (arc length round the wall from the sketch's radial, height along the axis)
//! the plane past a seam at `x` is the strip from `x` on, laid flat: a point (s, z) on it is
//! `foot + dir · side · (s - x) + axis · z`, a rigid placement, so profile curves stay exact there.
//! A second outside round tangent to the wall there carries a raised wrap on the same way: past the
//! seam the strip is rolled round that round's own axis ([`Flat::round`]).
use cad_geom::det::DetMath;
use cad_values::{Loop2, Seg2, Vec2, Vec3};
use solidcraft_kernel::Body;
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::offset::Surf;
use solidcraft_math::prelude::*;

use super::angle;

/// A wall about `axis` through `o` of radius `r`, seen from the sketch: angles from `radial`
/// towards `tangent`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Axes {
    pub o: Vec3,
    pub axis: Vec3,
    pub radial: Vec3,
    pub tangent: Vec3,
    pub r: f64,
}

impl Axes {
    /// The direction from the axis at angle `theta`, and the direction round the wall there.
    fn at(&self, theta: f64) -> (Vec3, Vec3) {
        let (s, c) = theta.det_sin_cos();
        (self.radial * c + self.tangent * s, self.tangent * c - self.radial * s)
    }
}

/// A plane face, or a second round, tangent to the wall along one of the wall's lines.
#[derive(Clone, Debug)]
pub(super) struct Flat {
    /// The face, and the record's edge it shares with the wall (the seam).
    pub face: usize,
    pub seam: usize,
    /// The seam's wall coordinate; `side` is +1 when the plane carries on past the wall's last
    /// angle, -1 before its first.
    pub x: f64,
    pub side: f64,
    /// How far the plane runs on from the seam, square to the axis.
    pub width: f64,
    /// The seam's point at height 0 (level with `o`), the direction along the plane away from
    /// the wall, and the plane's normal out of the material (the wall's radial at the seam).
    pub foot: Vec3,
    pub dir: Vec3,
    pub normal: Vec3,
    /// A second round's axes, its angles from the seam (`radial` is `normal`) and increasing with
    /// the wall coordinate: the point at `s` is at its angle `(s - x) / r`. `None` for a plane.
    pub round: Option<Axes>,
    /// The face's loop in wall coordinates with its seam replaced by a detour back across the
    /// wall and the other plane, and the face's edges other than the seam: a cut can notch the
    /// plane, so a profile is checked against these, not only its width.
    pub outline: Loop2,
    pub edges: Vec<Seg2>,
}

impl Flat {
    /// Whether wall-coordinate segment `s` keeps clear of the face's own edges (its seam aside)
    /// by more than `tol` and lies on the plane or before its seam. Clear of those edges and
    /// between the wall's heights, the segment is wholly inside [`Flat::outline`] or wholly
    /// outside it, so its middle decides.
    pub(super) fn holds(&self, s: Seg2, tol: f64, budget: &mut usize) -> bool {
        !self.edges.iter().any(|e| super::segs_meet(s, *e, tol, budget)) && self.outline.contains(s.point_at(0.5))
    }
}

/// The faces of `body` whose loops use edge `edge`, in face order.
fn faces_of_edge(body: &Body, edge: usize) -> Vec<usize> {
    let topology = body.topology();
    (0..topology.face_count())
        .filter(|f| topology.face_edge_loops(*f).is_some_and(|loops| loops.iter().flatten().any(|(e, _)| *e as usize == edge)))
        .collect()
}

/// A straight edge's two ends, measured on its curve: a line, or a spline whose control points
/// all lie within `tol` of the line through its first and last (a chamfer's or a boolean's
/// straight edge; the curve lies in their hull).
fn line_ends(body: &Body, edge: usize, tol: f64) -> Option<(Vec3, Vec3)> {
    let e = body.edge_exact(edge)?;
    match &e.curve {
        Curve::Line { .. } => {}
        Curve::Spline { points, .. } => {
            let (a, b) = (Vec3::from(*points.first()?), Vec3::from(*points.last()?));
            let d = (b - a).normalized()?;
            if points.iter().any(|p| {
                let w = Vec3::from(*p) - a;
                (w - d * w.dot(d)).len() > tol
            }) {
                return None;
            }
        }
        _ => return None,
    }
    let [t0, t1] = e.interval;
    let point = |t: f64| super::curve_point(e.parameters(), t).ok().flatten();
    Some((point(t0)?, point(t1)?))
}

/// The planes tangent to the outside wall face `face` (a rectangle in angle and height, angles
/// `span` from `wall.radial`, heights `heights` along the axis from `wall.o`) across its two lines
/// along the axis, each one loop of straight edges (a rectangle, or one a cut has notched) between
/// the same heights, wholly past the seam, with its material on the wall's side. Any other
/// neighbour is left out: the wrap stops at its seam. With `rounds`, a second outside round tangent
/// to the wall there, a rectangle in angle and height between the same heights, is one too.
#[allow(clippy::too_many_arguments)]
pub(super) fn tangent_flats(
    body: &Body,
    surfaces: &[Option<Surf>],
    face: usize,
    wall: &Axes,
    span: (f64, f64),
    heights: (f64, f64),
    rounds: bool,
    tol: f64,
) -> Vec<Flat> {
    let mut out = Vec::new();
    let mut found = Vec::new();
    let topology = body.topology();
    let Some(loops) = topology.face_loops(face) else { return out };
    let [TopoLoop::Edges(edges)] = loops.as_slice() else { return out };
    if topology.face_count() > 50_000 {
        return out;
    }
    let along = |p: Vec3, q: Vec3| (q - p).normalized().is_some_and(|d| d.dot(wall.axis).abs() > 1.0 - 1e-9);
    let height = |p: Vec3| (p - wall.o).dot(wall.axis);
    for (edge, _) in edges {
        let seam = *edge as usize;
        let Some((p, q)) = line_ends(body, seam, tol) else { continue };
        if !along(p, q) {
            continue;
        }
        // Which of the wall's ends the line is at.
        let a = angle(p, wall.o, wall.axis, wall.radial, wall.tangent);
        let near =
            |end: f64| ((a - end + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI).abs() * wall.r <= tol * 10.0;
        let (side, end) = if near(span.1) {
            (1.0, span.1)
        } else if near(span.0) {
            (-1.0, span.0)
        } else {
            continue;
        };
        let (normal, round) = wall.at(end);
        let dir = round * side;
        let others: Vec<usize> = faces_of_edge(body, seam).into_iter().filter(|g| *g != face).collect();
        let [g] = others.as_slice() else { continue };
        let foot = wall.o + normal * wall.r;
        if rounds && let Some(Some(Surf::Cylinder { o, a, r, convex: true })) = surfaces.get(*g) {
            if let Some((axes, width)) = tangent_round(body, *g, (*o, *a, *r), (foot, normal, round), side, wall.axis, heights, tol) {
                let flat = Flat {
                    face: *g,
                    seam,
                    x: end * wall.r,
                    side,
                    width,
                    foot,
                    dir,
                    normal,
                    round: Some(axes),
                    outline: Loop2 { segs: Vec::new() },
                    edges: Vec::new(),
                };
                found.push((flat, Vec::new(), Vec::new()));
            }
            continue;
        }
        // Tangent, its material on the wall's side.
        let Some(Some(Surf::Plane { n, .. })) = surfaces.get(*g) else { continue };
        if n.dot(normal) < 1.0 - 1e-9 {
            continue;
        }
        // One loop of straight edges: a rectangle, or one a cut has notched.
        let Some(side_loops) = topology.face_loops(*g) else { continue };
        let [TopoLoop::Edges(sides)] = side_loops.as_slice() else { continue };
        if sides.len() < 4 || sides.len() > 1024 {
            continue;
        }
        let ends: Option<Vec<(Vec3, Vec3)>> = sides.iter().map(|(s, _)| line_ends(body, *s as usize, tol)).collect();
        let Some(ends) = ends else { continue };
        let reach: Vec<f64> = ends.iter().flat_map(|(a, b)| [*a, *b]).map(|v| (v - foot).dot(dir)).collect();
        let width = reach.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if reach.iter().any(|d| *d < -tol * 10.0) || !width.is_finite() || width <= tol * 10.0 {
            continue;
        }
        // Between the wall's heights.
        let same = |a: f64, b: f64| (a - b).abs() <= tol * 10.0;
        let (h0, h1) = (height(p).min(height(q)), height(p).max(height(q)));
        if !same(h0, heights.0) || !same(h1, heights.1) {
            continue;
        }
        // The plane's own heights, from its edges' trimmed ends (every edge is straight).
        let (lo, hi) =
            ends.iter().flat_map(|(a, b)| [height(*a), height(*b)]).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), z| (l.min(z), h.max(z)));
        if !same(lo, heights.0) || !same(hi, heights.1) {
            continue;
        }
        let flat = Flat {
            face: *g,
            seam,
            x: end * wall.r,
            side,
            width,
            foot,
            dir,
            normal,
            round: None,
            outline: Loop2 { segs: Vec::new() },
            edges: Vec::new(),
        };
        found.push((flat, sides.to_vec(), ends));
    }
    // Each plane's loop in wall coordinates, each edge run the way the loop uses it, and its seam
    // replaced by a detour back past the wall and every other plane: one loop round the plane and
    // the whole strip before its seam, so one containment test says whether a point is on the
    // plane or before it.
    let back = std::f64::consts::TAU * wall.r + found.iter().map(|(f, _, _)| f.width).sum::<f64>() + 1.0;
    let to_wall = |(x, side, foot, dir): (f64, f64, Vec3, Vec3), v: Vec3| Vec2::new(x + side * (v - foot).dot(dir), height(v));
    for (mut f, sides, ends) in found {
        if f.round.is_some() {
            // A rectangle in wall coordinates, from its far edge back past the seam.
            let (far, before) = (f.x + f.side * f.width, f.x - f.side * back);
            let [near_lo, far_lo, far_hi, near_hi] =
                [(f.x, heights.0), (far, heights.0), (far, heights.1), (f.x, heights.1)].map(|(x, z)| Vec2::new(x, z));
            f.edges = [(near_lo, far_lo), (far_lo, far_hi), (far_hi, near_hi)].map(|(a, b)| Seg2::Line { a, b }).to_vec();
            f.outline = Loop2::polygon(&[Vec2::new(before, heights.0), far_lo, far_hi, Vec2::new(before, heights.1)]);
            out.push(f);
            continue;
        }
        let frame = (f.x, f.side, f.foot, f.dir);
        let mut segs = Vec::with_capacity(sides.len() + 2);
        for ((s, forward), (a, b)) in sides.iter().zip(&ends) {
            let (a, b) = if *forward { (*a, *b) } else { (*b, *a) };
            if *s as usize == f.seam {
                let (ba, bb) = (a - f.dir * back, b - f.dir * back);
                segs.extend([(a, ba), (ba, bb), (bb, b)].map(|(p, q)| Seg2::Line { a: to_wall(frame, p), b: to_wall(frame, q) }));
            } else {
                let line = Seg2::Line { a: to_wall(frame, a), b: to_wall(frame, b) };
                f.edges.push(line);
                segs.push(line);
            }
        }
        f.outline = Loop2 { segs };
        out.push(f);
    }
    out
}

/// The round `face` (its axis through `o` along `a`, its radius `r`) carrying a wall on past its line
/// through `foot`, where the wall's normal is `normal` and `round` runs round it: the round's axes, its
/// angles from that line, and how far it runs on round itself. `None` where it is not tangent to the
/// wall there, not a rectangle in angle and height between `heights`, or not wholly on side `side`.
#[allow(clippy::too_many_arguments)]
fn tangent_round(
    body: &Body,
    face: usize,
    (o, a, r): (Vec3, Vec3, f64),
    (foot, normal, round): (Vec3, Vec3, Vec3),
    side: f64,
    axis: Vec3,
    heights: (f64, f64),
    tol: f64,
) -> Option<(Axes, f64)> {
    // The wall's tangent plane at the line touches the round too: along the same line, the one the
    // two faces share.
    super::wall_frame(normal, foot - o, a, r, true, tol)?;
    if !super::rectangular_wall(body, face, axis) {
        return None;
    }
    let axes = Axes { o: foot - normal * r, axis, radial: normal, tangent: round, r };
    let (lo, hi) = super::wall_angles(body, face, axes.o, axis, normal, round)?;
    let (at_seam, far) = if side > 0.0 { (lo, hi) } else { (-hi, -lo) };
    let width = far * r;
    if at_seam.abs() * r > tol * 10.0 || width <= tol * 10.0 {
        return None;
    }
    let (bottom, top) = super::face_axial_bounds(body, face, axes.o, axis).ok()??;
    let same = |a: f64, b: f64| (a - b).abs() <= tol * 10.0;
    (same(bottom, heights.0) && same(top, heights.1)).then_some((axes, width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::offset::surf_of;

    #[test]
    fn the_planes_tangent_to_a_wall_carry_its_wrap_on() {
        let body = crate::emboss::tests::round_ended(15.);
        let rec = body.record();
        let surfaces: Vec<Option<Surf>> = (0..rec.faces.len()).map(|f| surf_of(rec, f)).collect();
        let wall = surfaces.iter().position(|s| matches!(s, Some(Surf::Cylinder { .. }))).unwrap();
        // Seen from a sketch tangent at x = -10, its x running towards -y.
        let axes = Axes { o: Vec3::ZERO, axis: Vec3::Z, radial: -Vec3::X, tangent: -Vec3::Y, r: 10. };
        let h = std::f64::consts::FRAC_PI_2;
        let flats = tangent_flats(&body, &surfaces, wall, &axes, (-h, h), (0., 20.), true, 1e-7);
        assert_eq!(flats.len(), 2, "{flats:?}");
        for f in &flats {
            assert!((f.x.abs() - 10. * h).abs() < 1e-9 && (f.x.signum() - f.side).abs() < 1e-12, "{f:?}");
            assert!((f.width - 15.).abs() < 1e-9 && (f.dir - Vec3::X).len() < 1e-9, "{f:?}");
            // Past the wall's last angle (towards -y) the plane is y = -10.
            let y = -10. * f.side;
            assert!((f.foot - Vec3::new(0., y, 0.)).len() < 1e-9 && (f.normal - Vec3::new(0., y / 10., 0.)).len() < 1e-9, "{f:?}");
            assert!(matches!(surfaces[f.face], Some(Surf::Plane { .. })));
        }
        // The far end's plane is not tangent, and a wall without its planes has none.
        let tube = solidcraft_kernel::boolean(
            &solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap(),
            &solidcraft_kernel::box_solid(Vec3::new(0., -20., -1.), Vec3::new(20., 20., 21.)).unwrap(),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let rec = tube.record();
        let surfaces: Vec<Option<Surf>> = (0..rec.faces.len()).map(|f| surf_of(rec, f)).collect();
        let wall = surfaces.iter().position(|s| matches!(s, Some(Surf::Cylinder { .. }))).unwrap();
        assert!(tangent_flats(&tube, &surfaces, wall, &axes, (-h, h), (0., 20.), true, 1e-7).is_empty());
    }
}
