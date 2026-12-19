//! Snapping a moving set of points onto fixed ones on screen: the picking half of a drag that
//! snaps (Assemble mode's part drag). Each moving point, shifted by the drag, looks for the fixed
//! point nearest it on screen within a reach; how far the two lie apart in depth counts as screen
//! distance too, so a point hidden behind the one in view does not pull the drag through the
//! model. A moving point with an axis also slides onto a fixed point's parallel axis, a weaker
//! pull that wins only where no point is near. Which points take part is the caller's choice.
//!
//! A moving flat face also comes flush against a fixed flat face it faces ([`snap_faces`]), when
//! the gap between them is within the reach on screen and the two faces overlap seen along their
//! normal: the drag's move then goes on along that normal by the gap. Whether two faces face and
//! overlap, and the gap, are `cad_geom::plane_geom::flush_gap`'s; this picks the pair on screen.

use cad_geom::affine::row_at;
use cad_geom::plane_geom::{FlatOutline, FlushTarget, flush_gap};
use cad_geom::vec_geom::screen_distance;
use cad_geom::vector::{distance_along, dot, length, unit, unit_ortho_vectors};
use cad_values::Vec3;

/// A point taking part in a snap, in world coordinates: whether it snaps as a point, and its
/// axis when it snaps onto (or takes) a parallel axis (a hole's or a pin's centre).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapPoint {
    pub at: Vec3,
    pub point: bool,
    pub axis: Option<Vec3>,
}

/// A snap found: the move that puts the moving point `from` on `at`, which is the fixed point
/// `to` itself, or a point on its axis when `on_axis`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapFound {
    pub delta: Vec3,
    pub at: Vec3,
    pub from: usize,
    pub to: usize,
    pub on_axis: bool,
}

/// Axes closer to parallel than this (1 - |cos|) are parallel.
const PARALLEL: f64 = 1e-6;

/// A screen map that is affine (a parallel view): screen x and y, each a row times `[p, 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AffineScreen {
    pub x: [f64; 4],
    pub y: [f64; 4],
}

impl AffineScreen {
    fn at(&self, p: [f64; 3]) -> (f64, f64) {
        (row_at(self.x, p), row_at(self.y, p))
    }

    /// How far a unit step along `u` moves a point on screen.
    fn along(&self, u: [f64; 3]) -> (f64, f64) {
        (dot([self.x[0], self.x[1], self.x[2]], u), dot([self.y[0], self.y[1], self.y[2]], u))
    }
}

/// Screen units a fixed axis's place, as [`AxisLines`] works it out, may lie off `to_screen`'s
/// (both round, and `to_screen` rounds to `f32`), on top of a millionth of the coordinates.
const SKIP_MARGIN: f64 = 1.0;

/// The fixed points' axes seen through an affine screen map, for a moving centre to find the ones
/// it may slide onto without measuring every one. The point a centre at `p` slides to on the axis
/// through `f` along `u` is `f + u ((p - f) . u)`, and an affine map puts it on screen at
/// `foot + (p . u) step`: `foot` the screen point of `f - u (f . u)`, `step` the screen move of `u`.
/// So, for one `u`, the axes in reach are those whose foot lies within reach of the centre's
/// screen point less `(p . u) step`: found by sorting the feet, as the points are.
struct AxisLines {
    groups: Vec<AxisGroup>,
}

/// The fixed axes along one unit direction (bit for bit, as `unit` gives it).
struct AxisGroup {
    axis: [f64; 3],
    step: (f64, f64),
    /// Worst cancellation/projection error bound across the stored feet.
    max_err: f64,
    /// Each axis's foot on screen and its fixed point, by x.
    feet: Vec<(f64, f64, usize)>,
}

impl AxisLines {
    fn new(fixed: &[SnapPoint], screen: &AffineScreen) -> AxisLines {
        let mut groups: Vec<AxisGroup> = Vec::new();
        let mut by_axis: std::collections::HashMap<[u64; 3], usize> = std::collections::HashMap::new();
        for (j, f) in fixed.iter().enumerate() {
            let Some(u) = f.axis.and_then(|b| unit(b.into())) else { continue };
            let g = *by_axis.entry(u.map(f64::to_bits)).or_insert_with(|| {
                groups.push(AxisGroup { axis: u, step: screen.along(u), max_err: 0.0, feet: Vec::new() });
                groups.len() - 1
            });
            let Some(group) = groups.get_mut(g) else { continue };
            let along = dot(f.at.into(), u);
            let (x, y) = screen.at(f.at.into());
            let err = (x.abs() + y.abs() + (along * group.step.0).abs() + (along * group.step.1).abs()) * 1e-11;
            if err.is_finite() {
                group.max_err = group.max_err.max(err);
            } else {
                group.max_err = f64::INFINITY;
            }
            group.feet.push((x - along * group.step.0, y - along * group.step.1, j));
        }
        for g in &mut groups {
            g.feet.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        AxisLines { groups }
    }

    /// The fixed points (ascending) whose axes, parallel to the unit `axis`, a centre at `moved`
    /// (on screen at `screen`) may slide onto within `reach`: every one it can, with a few more.
    /// Returns `false` if the pre-cancellation rounding bound is unsafe so the caller can fall back
    /// to scanning all fixed axes.
    fn near(&self, axis: [f64; 3], moved: Vec3, screen: (f32, f32), reach: f32, out: &mut Vec<usize>) -> bool {
        out.clear();
        for g in &self.groups {
            // The same test the measure makes: a group that fails it has no axis to take.
            if dot(g.axis, axis).abs() < 1.0 - PARALLEL {
                continue;
            }
            let along = dot(moved.into(), g.axis);
            let (sx, sy) = (f64::from(screen.0), f64::from(screen.1));
            let (ax, ay) = (along * g.step.0, along * g.step.1);
            let (qx, qy) = (sx - ax, sy - ay);
            // Bound `f32` `screen` rounding and cancellation error from the pre-subtraction terms,
            // plus the group's stored foot error, rather than only the cancelled residual `qx`/`qy`.
            let pre_err = (sx.abs() + sy.abs() + ax.abs() + ay.abs()) * 1e-6;
            let r = f64::from(reach) + SKIP_MARGIN + pre_err + g.max_err;
            if !qx.is_finite() || !qy.is_finite() || !r.is_finite() {
                return false;
            }
            let from = g.feet.partition_point(|p| p.0 < qx - r);
            for &(x, y, j) in g.feet.get(from..).unwrap_or_default().iter().take_while(|p| p.0 <= qx + r) {
                let (dx, dy) = (x - qx, y - qy);
                if dx * dx + dy * dy <= r * r {
                    out.push(j);
                }
            }
        }
        out.sort_unstable();
        true
    }
}

#[cfg(test)]
thread_local! {
    /// Fixed axes measured against a moving centre ([`snap_points_in`]), to prove its cost.
    static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The snap for moving points (`moving`, where they are now) about to move by `delta`, onto
/// `fixed`, seen looking along `view` through `to_screen` (world point to screen point, `None`
/// behind the eye): the pair nearest within `reach` screen units.
pub fn snap_points(
    moving: &[SnapPoint],
    fixed: &[SnapPoint],
    delta: Vec3,
    view: Vec3,
    reach: f32,
    to_screen: impl Fn(Vec3) -> Option<(f32, f32)>,
) -> Option<SnapFound> {
    snap_points_in(moving, fixed, delta, view, reach, to_screen, None)
}

/// [`snap_points`], where `to_screen` is `affine` up to rounding when there is one (a parallel
/// view): a moving centre then measures only the fixed axes it may reach on screen
/// ([`AxisLines`]) instead of every one, and finds the same snap (#28543: a part with a few
/// hundred holes dragged over another measured hundreds of thousands of axes at every frame).
pub fn snap_points_in(
    moving: &[SnapPoint],
    fixed: &[SnapPoint],
    delta: Vec3,
    view: Vec3,
    reach: f32,
    to_screen: impl Fn(Vec3) -> Option<(f32, f32)>,
    affine: Option<&AffineScreen>,
) -> Option<SnapFound> {
    let view = unit(view.into())?;
    // A unit step square to the view, to measure screen units per model unit.
    let side: Vec3 = unit_ortho_vectors(view, None).ok()?[1].into();
    let dist = screen_distance;
    // The fixed points on screen, by x, so each moving point looks only at those in reach.
    let mut shown: Vec<((f32, f32), usize)> =
        fixed.iter().enumerate().filter(|(_, f)| f.point).filter_map(|(i, f)| Some((to_screen(f.at)?, i))).collect();
    shown.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    let lines = affine.map(|a| AxisLines::new(fixed, a));
    let mut near = Vec::new();
    let mut best: Option<(f32, SnapFound)> = None;
    let mut keep = |score: f32, found: SnapFound| {
        if best.as_ref().is_none_or(|(b, _)| score < *b) {
            best = Some((score, found));
        }
    };
    for (i, m) in moving.iter().enumerate() {
        let moved = m.at + delta;
        let Some(screen) = to_screen(moved) else { continue };
        // Screen units per model unit at the moving point, to weigh depth against the screen.
        let Some(scale) = to_screen(moved + side).map(|s| dist(s, screen)) else { continue };
        let depth = |q: Vec3| (distance_along(q.into(), moved.into(), view).abs() as f32) * scale;
        if m.point {
            let from = shown.partition_point(|(p, _)| p.0 < screen.0 - reach);
            for (p, j) in shown[from..].iter().take_while(|(p, _)| p.0 <= screen.0 + reach) {
                let d = dist(*p, screen);
                if d <= reach
                    && let Some(f) = fixed.get(*j)
                {
                    keep(d + depth(f.at), SnapFound { delta: f.at - m.at, at: f.at, from: i, to: *j, on_axis: false });
                }
            }
        }
        let Some(axis) = m.axis.and_then(|a| unit(a.into())) else { continue };
        let mut measure = |j: usize, f: &SnapPoint| {
            #[cfg(test)]
            MEASURED.with(|n| n.set(n.get() + 1));
            let Some(other) = f.axis.and_then(|b| unit(b.into())).filter(|b| dot(*b, axis).abs() >= 1.0 - PARALLEL) else { return };
            let on = f.at + Vec3::from(other) * distance_along(moved.into(), f.at.into(), other);
            let Some(d) = to_screen(on).map(|p| dist(p, screen)).filter(|d| *d <= reach) else { return };
            // An axis is a weaker pull than a point: it only wins where no point is near.
            keep(d + depth(on) + reach, SnapFound { delta: on - m.at, at: on, from: i, to: j, on_axis: true });
        };
        match &lines {
            Some(lines) if lines.near(axis, moved, screen, reach, &mut near) => {
                for &j in &near {
                    if let Some(f) = fixed.get(j) {
                        measure(j, f);
                    }
                }
            }
            _ => {
                for (j, f) in fixed.iter().enumerate() {
                    measure(j, f);
                }
            }
        }
    }
    best.map(|(_, found)| found)
}

/// A face snap found: the move that puts the moving face `from` flush on the fixed face `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceFound {
    pub delta: Vec3,
    pub from: usize,
    pub to: usize,
}

/// Faces whose normals are closer to opposite than this (1 + cos) face each other: within about
/// a degree.
const FACING: f64 = 2e-4;

/// The snap that brings one of the moving flat faces (`moving`, where they are now, about to move
/// by `delta`) flush against a fixed flat face it faces, seen looking along `view` through
/// `to_screen`: of the pairs that overlap seen along the fixed face's normal, the one with the
/// smallest gap, when that gap is within `reach` screen units at the moving face. The gap is
/// measured as its own length on screen, whichever way it runs, so a face straight below one seen
/// from above does not pull the part down from any height. The move found is `delta` and then
/// along the fixed face's normal by the gap: the faces end up in one plane, facing.
pub fn snap_faces(
    moving: &[FlatOutline],
    fixed: &[FlushTarget],
    delta: Vec3,
    view: Vec3,
    reach: f32,
    to_screen: impl Fn(Vec3) -> Option<(f32, f32)>,
) -> Option<FaceFound> {
    let view = unit(view.into())?;
    let side: Vec3 = unit_ortho_vectors(view, None).ok()?[1].into();
    let dist = |a: (f32, f32), b: (f32, f32)| length([f64::from(a.0 - b.0), f64::from(a.1 - b.1), 0.0]) as f32;
    let mut best: Option<(f32, FaceFound)> = None;
    for (j, f) in fixed.iter().enumerate() {
        for (i, m) in moving.iter().enumerate() {
            let Some((gap, n)) = flush_gap(m, delta, f, FACING) else { continue };
            let Some(at) = m.anchor().map(|p| p + delta) else { continue };
            let (Some(screen), Some(step)) = (to_screen(at), to_screen(at + side)) else { continue };
            let d = (gap.abs() as f32) * dist(screen, step);
            if d.is_finite() && d <= reach && best.as_ref().is_none_or(|(b, _)| d < *b) {
                best = Some((d, FaceFound { delta: delta - n * gap, from: i, to: j }));
            }
        }
    }
    best.map(|(_, found)| found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looking down -z, one screen unit per model unit.
    fn top(p: Vec3) -> Option<(f32, f32)> {
        Some((p.x as f32, p.y as f32))
    }

    fn at(x: f64, y: f64, z: f64) -> SnapPoint {
        SnapPoint { at: Vec3::new(x, y, z), point: true, axis: None }
    }

    #[test]
    fn a_moving_point_lands_exactly_on_the_nearest_fixed_point_in_reach() {
        let found = snap_points(
            &[at(0.0, 0.0, 0.0)],
            &[at(10.0, 0.0, 0.0), at(30.0, 0.0, 0.0)],
            Vec3::new(9.0, 0.5, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            3.0,
            top,
        );
        let found = found.expect("in reach");
        assert_eq!((found.to, found.delta), (0, Vec3::new(10.0, 0.0, 0.0)));
        assert!(snap_points(&[at(0.0, 0.0, 0.0)], &[at(10.0, 0.0, 0.0)], Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 3.0, top).is_none());
    }

    /// Two fixed points on one screen spot: the one level with the moving point wins over the one
    /// deeper down, so the drag does not pull the part through the model.
    #[test]
    fn a_point_behind_loses_to_the_one_in_view() {
        let fixed = [at(10.0, 0.0, -8.0), at(10.0, 0.0, 0.0)];
        let found = snap_points(&[at(0.0, 0.0, 0.0)], &fixed, Vec3::new(9.5, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 3.0, top);
        assert_eq!(found.map(|f| f.to), Some(1));
    }

    /// The square 0..10 at `z` facing up or down, by its four corners.
    fn square(z: f64, up: bool) -> FlatOutline {
        let points = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| Vec3::new(x, y, z)).to_vec();
        FlatOutline { normal: Vec3::new(0.0, 0.0, if up { 1.0 } else { -1.0 }), points, circles: Vec::new() }
    }

    fn target(f: &FlatOutline) -> FlushTarget {
        f.flush_target().expect("a target")
    }

    /// Seen from the side, one screen unit per model unit: x across, z up.
    fn side_on(p: Vec3) -> Option<(f32, f32)> {
        Some((p.x as f32, -p.z as f32))
    }

    /// A part's bottom face brought within reach of another's top face, overlapping it, lands
    /// flush on it: the move goes on along the top face's normal by exactly the gap, and the
    /// sideways part of the drag is kept.
    #[test]
    fn a_face_within_reach_lands_flush_on_the_face_it_faces() {
        let bottom = [square(12.0, false)];
        let top = [target(&square(10.0, true))];
        let view = Vec3::new(0.0, -1.0, 0.0);
        let found = snap_faces(&bottom, &top, Vec3::new(3.0, 0.0, -0.5), view, 3.0, side_on).expect("in reach");
        assert_eq!(found.delta, Vec3::new(3.0, 0.0, -2.0));
        // Out of reach, facing the same way, or beside it with no overlap: nothing.
        assert!(snap_faces(&bottom, &top, Vec3::new(0.0, 0.0, 5.0), view, 3.0, side_on).is_none());
        assert!(snap_faces(&[square(12.0, true)], &top, Vec3::ZERO, view, 3.0, side_on).is_none());
        assert!(snap_faces(&bottom, &top, Vec3::new(20.0, 0.0, -1.0), view, 3.0, side_on).is_none());
    }

    /// Seen straight down the normal, the gap still counts by its length: a face far below
    /// does not pull the part down.
    #[test]
    fn a_gap_along_the_view_counts_by_its_length() {
        let top_face = [target(&square(10.0, true))];
        let down = Vec3::new(0.0, 0.0, -1.0);
        assert!(snap_faces(&[square(40.0, false)], &top_face, Vec3::ZERO, down, 3.0, top).is_none());
        let found = snap_faces(&[square(11.0, false)], &top_face, Vec3::ZERO, down, 3.0, top);
        assert_eq!(found.map(|f| f.delta), Some(Vec3::new(0.0, 0.0, -1.0)));
    }

    /// A centre with an axis slides onto a parallel axis where no point is near: a pin over a hole
    /// keeps its height and lines up with the hole.
    #[test]
    fn a_centre_slides_onto_a_parallel_axis() {
        let pin = SnapPoint { at: Vec3::new(0.0, 0.0, 30.0), point: true, axis: Some(Vec3::new(0.0, 0.0, 1.0)) };
        let hole = SnapPoint { at: Vec3::new(10.0, 0.0, 0.0), point: true, axis: Some(Vec3::new(0.0, 0.0, -1.0)) };
        let view = Vec3::new(0.0, -1.0, 0.0);
        let side = |p: Vec3| Some((p.x as f32, -p.z as f32));
        let found = snap_points(&[pin], &[hole], Vec3::new(9.0, 0.0, 0.0), view, 3.0, side).expect("on the axis");
        assert!(found.on_axis);
        assert_eq!(found.at, Vec3::new(10.0, 0.0, 30.0));
    }

    /// Plates of holes: each hole's centres on both faces, with the faces' normals as axes, and a
    /// few holes across (along x), `z` apart.
    fn holes(plates: usize, z: f64, shift: f64) -> Vec<SnapPoint> {
        let mut out = Vec::new();
        for k in 0..plates {
            for i in 0..12 {
                for j in 0..9 {
                    let (x, y) = (8.0 + 6.0 * f64::from(i) + shift, 8.0 + 6.0 * f64::from(j) + shift);
                    let base = z + 10.0 * k as f64;
                    out.push(SnapPoint { at: Vec3::new(x, y, base + 6.0), point: true, axis: Some(Vec3::new(0.0, 0.0, 1.0)) });
                    out.push(SnapPoint { at: Vec3::new(x, y, base), point: true, axis: Some(Vec3::new(0.0, 0.0, -1.0)) });
                }
                out.push(SnapPoint { at: Vec3::new(0.0, 8.0 + 6.0 * f64::from(i), z + 3.0), point: false, axis: Some(Vec3::new(1.0, 0.0, 0.0)) });
            }
        }
        out
    }

    /// #28543: through an affine screen map (a parallel view) a moving centre measures only the
    /// fixed axes it may reach, a small share of them (seen from the front, a column of holes), and the snap found is the same, bit for bit,
    /// seen from the top, the front and askew, at every step of a drag.
    #[test]
    fn an_affine_view_measures_few_axes_and_finds_the_same_snap() {
        let moving = holes(2, 100.0, 0.0);
        let fixed = holes(4, 0.0, 0.25);
        let views = [
            (Vec3::new(0.0, 0.0, -1.0), AffineScreen { x: [4.0, 0.0, 0.0, 500.0], y: [0.0, -4.0, 0.0, 400.0] }),
            (Vec3::new(0.0, 1.0, 0.0), AffineScreen { x: [4.0, 0.0, 0.0, 500.0], y: [0.0, 0.0, -4.0, 400.0] }),
            (Vec3::new(-0.5, 0.6, -0.62), AffineScreen { x: [2.9, 2.4, 0.0, 512.3], y: [1.2, -1.45, -3.6, 380.7] }),
        ];
        for (view, screen) in views {
            let to_screen = |p: Vec3| {
                let (x, y) = screen.at(p.into());
                Some((x as f32, y as f32))
            };
            let (mut all, mut few, mut found) = (0, 0, 0);
            for k in 0..40 {
                let delta = Vec3::new(0.37 * f64::from(k) - 4.0, 0.11 * f64::from(k), -97.0 + 0.05 * f64::from(k));
                MEASURED.with(|n| n.set(0));
                let every = snap_points_in(&moving, &fixed, delta, view, 10.0, to_screen, None);
                all += MEASURED.with(std::cell::Cell::get);
                MEASURED.with(|n| n.set(0));
                let pruned = snap_points_in(&moving, &fixed, delta, view, 10.0, to_screen, Some(&screen));
                few += MEASURED.with(std::cell::Cell::get);
                assert_eq!(pruned, every, "view {view:?}, step {k}");
                found += usize::from(every.is_some());
            }
            assert!(found > 0, "view {view:?}: some steps snap");
            assert!(few * 8 < all, "view {view:?}: {few} axes measured of {all}");
        }
    }

    #[test]
    fn an_affine_view_keeps_a_large_coordinate_axis_cancelled_near_zero_on_screen() {
        let screen = AffineScreen { x: [1.0, 0.0, 0.0, 0.0], y: [0.0, 1.0, 0.0, 0.0] };
        let moving = [SnapPoint { at: Vec3::new(1_000_000_032.0, 0.0, 0.0), point: false, axis: Some(Vec3::new(1.0, 0.0, 0.0)) }];
        let fixed = [SnapPoint { at: Vec3::ZERO, point: false, axis: Some(Vec3::new(1.0, 0.0, 0.0)) }];
        let to_screen = |p: Vec3| {
            let (x, y) = screen.at(p.into());
            Some((x as f32, y as f32))
        };
        let full = snap_points_in(&moving, &fixed, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), 10.0, to_screen, None);
        let pruned = snap_points_in(&moving, &fixed, Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), 10.0, to_screen, Some(&screen));
        assert!(full.is_some(), "full scan finds the zero-distance axis");
        assert_eq!(pruned, full, "affine pruning must retain the axis across f32 coordinate rounding");
    }
}
