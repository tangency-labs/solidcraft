//! A path on a writer's grid as straight lines (#4890, A4), for a writer that draws only lines
//! (PNG): every point of every curve lies within the tolerance of them, and a path that would need
//! more than [`MAX_PATH_POINTS`] points is refused, never drawn coarser. It is the one flattener for
//! the paper scene: a writer that needs a curve as lines (DXF, for what it can't hold) uses it.
//!
//! Each piece becomes the [`Seg2`] it is ([`seg`], which the PDF writer reads too) and takes its
//! `chords` steps, the bound `Seg2::polyline` uses too. `polyline` itself doesn't fit here: it
//! floors an arc's tolerance at a millionth of its radius and caps a piece at 4096 steps, both
//! coarser than asked, without a word.

use cad_geom::det::DetMath;
use cad_values::{Seg2, Vec2};
use solidcraft_geom::paper::{GridPath, GridPoint, Invalid, Piece};
use solidcraft_geom::prelude::*;

type Result<T> = std::result::Result<T, Invalid>;

/// The most points one path may flatten to.
pub const MAX_PATH_POINTS: usize = 1 << 20;

/// `path`'s points, from its start, joined by lines within `tolerance` steps (above 0) of its
/// curves. A closed path's closing line is left to the reader, as on the grid.
pub fn flatten(path: &GridPath, tolerance: f64) -> Result<Vec<Vec2>> {
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return Err(Invalid("a flattening tolerance is above 0"));
    }
    let mut points = vec![vec(path.start)];
    let mut at = path.start;
    for piece in &path.pieces {
        let seg = seg(piece, at);
        let n = steps(seg.chords(tolerance), points.len())?;
        points.extend((1..n).map(|i| seg.point_at(i as f64 / n as f64)));
        points.push(vec(piece.to()));
        at = piece.to();
    }
    Ok(points)
}

/// The curve `piece` is, from `from`, in steps. An arc's ends, radius and direction fix its
/// centre, well conditioned up to the walk's quarter turns.
pub(super) fn seg(piece: &Piece, from: GridPoint) -> Seg2 {
    let (at, to) = (vec(from), vec(piece.to()));
    match *piece {
        Piece::Line { .. } => Seg2::Line { a: at, b: to },
        Piece::Arc { radius, clockwise, .. } => {
            let r = radius as f64;
            let half = at.dist(to) / 2.0;
            // The centre sits off the chord's middle, left of it for an anticlockwise turn.
            let off = (r * r - half * half).max(0.0).sqrt();
            let side = (to - at).normalized().map_or(Vec2::new(0.0, 0.0), Vec2::perp);
            let center = (at + to) / 2.0 + side * if clockwise { -off } else { off };
            let sweep = 2.0 * (half / r).min(1.0).det_asin() * if clockwise { -1.0 } else { 1.0 };
            Seg2::Arc { center, radius: r, start: (at - center).angle(), sweep }
        }
        Piece::Cubic { c1, c2, .. } => Seg2::Cubic { p0: at, p1: vec(c1), p2: vec(c2), p3: to },
        Piece::Quadratic { c, .. } => Seg2::Conic { a: at, apex: vec(c), b: to, w: 1.0 },
    }
}

/// `p` in steps, as a [`Vec2`].
pub(super) fn vec(p: GridPoint) -> Vec2 {
    Vec2::new(p.x as f64, p.y as f64)
}

/// `bound` rounded up to whole steps, at least one, refused when a path that has `so_far` points
/// would go over [`MAX_PATH_POINTS`].
fn steps(bound: f64, so_far: usize) -> Result<usize> {
    let n = bound.ceil().max(1.0);
    if n.is_finite() && so_far as f64 + n <= MAX_PATH_POINTS as f64 {
        Ok(n as usize)
    } else {
        Err(Invalid("a curve needs over 1,048,576 points at this resolution"))
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    use super::*;
    use solidcraft_geom::paper::{Grid, GridItem, Group, Item, ObjectKind, Scene};

    /// The scene's one stroke along `seg` on the nanometre grid.
    fn on_grid(seg: Seg2) -> GridPath {
        let scene = Scene::new(
            Vec2::new(420.0, 297.0),
            vec![Group {
                object: 1,
                kind: ObjectKind::DrawingBorder,
                items: vec![Item::Stroke { path: vec![seg], closed: false, width_mm: 0.35, pattern: None }],
            }],
        );
        let on = scene.prepare().unwrap().on_grid(Grid::NANOMETRE).unwrap();
        let GridItem::Stroke { path, .. } = &on.groups[0].items[0] else { panic!("a stroke") };
        path.clone()
    }

    fn distance_to_lines(p: Vec2, points: &[Vec2]) -> f64 {
        let mut best_sq = f64::INFINITY;
        for w in points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (abx, aby) = (b.x - a.x, b.y - a.y);
            let (apx, apy) = (p.x - a.x, p.y - a.y);
            let len_sq = abx * abx + aby * aby;
            let (dx, dy) = if len_sq == 0.0 {
                (apx, apy)
            } else {
                let t = ((apx * abx + apy * aby) / len_sq).clamp(0.0, 1.0);
                (apx - t * abx, apy - t * aby)
            };
            let d_sq = dx * dx + dy * dy;
            if d_sq < best_sq {
                best_sq = d_sq;
            }
        }
        best_sq.sqrt()
    }

    fn check_samples_parallel(points: &[Vec2], tolerance: f64, sample: impl Fn(usize) -> Vec2 + Sync, label: impl Fn(usize) -> String + Sync) {
        let workers = if points.len() >= 256 { std::thread::available_parallelism().map_or(1, usize::from).min(16) } else { 1 };
        if workers <= 1 {
            for k in 0..=1000 {
                let d = distance_to_lines(sample(k), points);
                assert!(d <= tolerance + 2.0, "{}: {d}", label(k));
            }
            return;
        }
        let chunk = 1001_usize.div_ceil(workers);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|w| {
                    let start = w * chunk;
                    let end = (start + chunk).min(1001);
                    let sample = &sample;
                    let label = &label;
                    scope.spawn(move || {
                        for k in start..end {
                            let d = distance_to_lines(sample(k), points);
                            assert!(d <= tolerance + 2.0, "{}: {d}", label(k));
                        }
                    })
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }

    /// Every curve point within the tolerance of the lines, every line point on (or, for a chord,
    /// within the tolerance of) the curve, in nanometres: arcs either way round of every size,
    /// cubics and parabolas.
    #[test]
    fn every_curve_lies_within_the_tolerance_of_its_lines() {
        let p = Vec2::new;
        let mm = |x: f64| x * 1e6;
        for tolerance in [1.0, 132.3, 1323.0, 1e5] {
            for (radius, start, sweep) in [(10.0, 0.0, FRAC_PI_2), (10.0, 1.0, -FRAC_PI_2), (0.01, 0.3, TAU), (1e4, -2.0, -PI), (250.0, 0.2, 1e-4)] {
                let center = p(100.0, 100.0);
                let points = flatten(&on_grid(Seg2::Arc { center, radius, start, sweep }), tolerance).unwrap();
                let c = p(mm(center.x), mm(center.y));
                for q in &points {
                    assert!((q.dist(c) - mm(radius)).abs() < 4.0, "a point on the circle: r {radius}, {:?}", q);
                }
                check_samples_parallel(
                    &points,
                    tolerance,
                    |k| c + Vec2::from_angle(start + sweep * f64::from(k as u32) / 1000.0) * mm(radius),
                    |_| format!("arc r {radius} sweep {sweep}, tolerance {tolerance}"),
                );
            }
            let cubic = [p(0.0, 0.0), p(10.0, 40.0), p(30.0, -20.0), p(40.0, 0.0)];
            let points = flatten(&on_grid(Seg2::Cubic { p0: cubic[0], p1: cubic[1], p2: cubic[2], p3: cubic[3] }), tolerance).unwrap();
            check_samples_parallel(
                &points,
                tolerance,
                |k| {
                    let (t, s) = (f64::from(k as u32) / 1000.0, 1.0 - f64::from(k as u32) / 1000.0);
                    let q = cubic[0] * (s * s * s) + cubic[1] * (3.0 * s * s * t) + cubic[2] * (3.0 * s * t * t) + cubic[3] * (t * t * t);
                    p(mm(q.x), mm(q.y))
                },
                |k| format!("cubic at {}, tolerance {tolerance}", f64::from(k as u32) / 1000.0),
            );
            let (a, c, b) = (p(0.0, 0.0), p(10.0, 30.0), p(20.0, 0.0));
            let points = flatten(&on_grid(Seg2::Conic { a, apex: c, b, w: 1.0 }), tolerance).unwrap();
            check_samples_parallel(
                &points,
                tolerance,
                |k| {
                    let (t, s) = (f64::from(k as u32) / 1000.0, 1.0 - f64::from(k as u32) / 1000.0);
                    let q = a * (s * s) + c * (2.0 * s * t) + b * (t * t);
                    p(mm(q.x), mm(q.y))
                },
                |k| format!("parabola at {}, tolerance {tolerance}", f64::from(k as u32) / 1000.0),
            );
        }
    }

    /// As few points as the bounds allow, the last each piece's own end; lines as they are.
    #[test]
    fn the_point_counts_are_the_bounds() {
        let p = Vec2::new;
        // A quarter turn of 10 mm within 1 µm: 2·acos(1 − 1e3 / 1e7) a step, 56 steps.
        let quarter = on_grid(Seg2::Arc { center: p(50.0, 50.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 });
        let points = flatten(&quarter, 1e3).unwrap();
        assert_eq!(points.len(), 57);
        assert_eq!(points.last().copied(), Some(vec(quarter.pieces[0].to())));
        // A cubic whose largest second difference is √1700 ≈ 41.2 mm, within 1 µm: √(0.75 · 4.12e7 / 1e3) → 176.
        let cubic = on_grid(Seg2::Cubic { p0: p(0.0, 0.0), p1: p(10.0, 40.0), p2: p(30.0, 40.0), p3: p(40.0, 0.0) });
        assert_eq!(flatten(&cubic, 1e3).unwrap().len(), 1 + 176);
        // A parabola whose second difference is 60 mm, within 1 µm: √(0.25 · 6e7 / 1e3) → 123.
        let parabola = on_grid(Seg2::Conic { a: p(0.0, 0.0), apex: p(10.0, 30.0), b: p(20.0, 0.0), w: 1.0 });
        assert_eq!(flatten(&parabola, 1e3).unwrap().len(), 1 + 123);
        let line = on_grid(Seg2::Line { a: p(1.0, 2.0), b: p(3.0, 4.0) });
        assert_eq!(flatten(&line, 1e3).unwrap(), [p(1e6, 2e6), p(3e6, 4e6)]);
        // A tolerance wider than the radius: eighth turns, so one chord for half a radian.
        let tiny = on_grid(Seg2::Arc { center: p(50.0, 50.0), radius: 1e-3, start: 0.0, sweep: 0.5 });
        assert_eq!(flatten(&tiny, 1e4).unwrap().len(), 2);
    }

    /// Over the cap is refused, never coarser; a tolerance must be above 0.
    #[test]
    fn too_many_points_or_no_tolerance_is_refused() {
        let circle = on_grid(Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 1e5, start: 0.0, sweep: TAU });
        assert!(flatten(&circle, 1e3).is_ok());
        let e = flatten(&circle, 0.1).unwrap_err();
        assert!(e.0.contains("1,048,576"), "{e}");
        for tolerance in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(flatten(&circle, tolerance).is_err(), "{tolerance}");
        }
        // The cap counts the points a path already has: it may reach the cap, never pass it.
        assert_eq!(steps(10.0, MAX_PATH_POINTS - 10).ok(), Some(10));
        assert!(steps(10.0, MAX_PATH_POINTS - 9).is_err());
        assert!(steps(0.5, MAX_PATH_POINTS).is_err(), "a curve is at least one step");
    }
}
