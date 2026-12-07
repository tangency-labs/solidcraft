//! Snapping a moving set of points onto fixed ones on screen: the picking half of a drag that
//! snaps (Assemble mode's part drag). Each moving point, shifted by the drag, looks for the fixed
//! point nearest it on screen within a reach; how far the two lie apart in depth counts as screen
//! distance too, so a point hidden behind the one in view does not pull the drag through the
//! model. A moving point with an axis also slides onto a fixed point's parallel axis, a weaker
//! pull that wins only where no point is near. Which points take part is the caller's choice.

use cad_values::Vec3;

use crate::vec::Vec3Ops as _;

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
    let view = view.normalized()?;
    let side = perpendicular(view);
    let dist = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
    // The fixed points on screen, by x, so each moving point looks only at those in reach.
    let mut shown: Vec<((f32, f32), usize)> =
        fixed.iter().enumerate().filter(|(_, f)| f.point).filter_map(|(i, f)| Some((to_screen(f.at)?, i))).collect();
    shown.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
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
        let depth = |q: Vec3| ((q - moved).dot(view).abs() as f32) * scale;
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
        let Some(axis) = m.axis.and_then(|a| a.normalized()) else { continue };
        for (j, f) in fixed.iter().enumerate() {
            let Some(other) = f.axis.and_then(|b| b.normalized()).filter(|b| b.dot(axis).abs() >= 1.0 - PARALLEL) else { continue };
            let on = f.at + other * (moved - f.at).dot(other);
            let Some(d) = to_screen(on).map(|p| dist(p, screen)).filter(|d| *d <= reach) else { continue };
            // An axis is a weaker pull than a point: it only wins where no point is near.
            keep(d + depth(on) + reach, SnapFound { delta: on - m.at, at: on, from: i, to: j, on_axis: true });
        }
    }
    best.map(|(_, found)| found)
}

/// A unit vector square to the unit vector `v`.
fn perpendicular(v: Vec3) -> Vec3 {
    let other = if v.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    v.cross(other).normalized().unwrap_or(other)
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
}
