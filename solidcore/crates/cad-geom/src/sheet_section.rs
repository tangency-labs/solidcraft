//! What a bent sheet's flat panels and bends look like to a flat panel that stands square to them:
//! rectangles and pieces of a ring in that panel's chart, and those grown by a gap, so that the
//! panel can be cut clear of them.
//!
//! The panel seen from is `view`: its chart is the frame's xy plane, its metal the slab from 0 to
//! the thickness along the frame's z. A panel square to it, or a bend whose axis runs along its
//! z, passes through that slab in one constant section.

use crate::det;
use crate::profile::Loop2Geom;
use crate::rigid::Rigid3;
use crate::vec_geom::{Vec2Geom, Vec3Geom};
use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};

/// How far from square (the sine of the angle) a panel may stand and still count as square.
const SQUARE: f64 = 1e-7;
/// Two pieces' ends within this of each other (mm) are one.
const SAME_END: f64 = 1e-6;

/// One piece of a bent sheet's section.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SectionPiece {
    /// A flat panel: the corners of each of its two ends, one on each face of the sheet.
    Flat([[Vec2; 2]; 2]),
    /// A bend: the piece of the ring round `center` between the two `radii` (the smaller first),
    /// from the angle `start` through `sweep` (signed, counter-clockwise positive).
    Ring {
        /// The bend's axis.
        center: Vec2,
        /// The inside and the outside radius.
        radii: (f64, f64),
        /// The angle it starts at.
        start: f64,
        /// How far it turns.
        sweep: f64,
    },
}

/// The point of `view`'s chart below `p`.
fn seen(view: &Rigid3, p: Vec3) -> Vec2 {
    let d = p - view.shift;
    Vec2::new(d.dot(view.x), d.dot(view.y))
}

/// Where along the line `origin + s * way` it lies in the slab of `view`, `t` thick: the least and
/// the greatest `s`. `None` unless the line (`way` a unit vector) runs square through the slab.
#[must_use]
pub fn through_slab(view: &Rigid3, origin: Vec3, way: Vec3, t: f64) -> Option<(f64, f64)> {
    let along = way.dot(view.z);
    if way.cross(view.z).len() > SQUARE {
        return None;
    }
    let from = -(origin - view.shift).dot(view.z) * along;
    let to = from + t * along;
    Some((from.min(to), from.max(to)))
}

/// The band of a flat panel's chart (the panel standing in the frame `panel`) that lies in the
/// slab of `view`, `t` thick: a unit vector `n` and the least and the greatest `p · n`. `None`
/// unless the two stand square to each other.
#[must_use]
pub fn panel_band(view: &Rigid3, panel: &Rigid3, t: f64) -> Option<(Vec2, f64, f64)> {
    if panel.z.dot(view.z).abs() > SQUARE {
        return None;
    }
    let n = Vec2::new(view.z.dot(panel.x), view.z.dot(panel.y)).normalized()?;
    let from = (view.shift - panel.shift).dot(view.z);
    Some((n, from, from + t))
}

/// The section of a flat panel `t` thick standing in the frame `panel`, its material between
/// `from` and `to` along `way` in its chart.
#[must_use]
pub fn flat_piece(
    view: &Rigid3,
    panel: &Rigid3,
    way: Vec2,
    (from, to): (f64, f64),
    t: f64,
) -> SectionPiece {
    let end = |s: f64| {
        let p = way * s;
        [0.0, t].map(|z| seen(view, panel.point(Vec3::new(p.x, p.y, z))))
    };
    SectionPiece::Flat([end(from), end(to)])
}

/// The section of a bend about the axis through `axis`: `start` its start on each of its two
/// faces, `mid` a point at half its turn, and `turn` how far it turns (radians). `None` where a
/// point lies on the axis.
#[must_use]
pub fn ring_piece(
    view: &Rigid3,
    axis: Vec3,
    start: [Vec3; 2],
    mid: Vec3,
    turn: f64,
) -> Option<SectionPiece> {
    let center = seen(view, axis);
    let [a, b] = start.map(|p| seen(view, p) - center);
    let (ra, rb) = (a.len(), b.len());
    let from = if ra > rb { a } else { b };
    let side = from.cross(seen(view, mid) - center);
    if ra.max(rb).is_nan() || ra.max(rb) <= SAME_END || side == 0.0 {
        return None;
    }
    Some(SectionPiece::Ring {
        center,
        radii: (ra.min(rb), ra.max(rb)),
        start: det::atan2(from.y, from.x),
        sweep: turn.abs() * side.signum(),
    })
}

impl SectionPiece {
    /// The corners of its two ends, one on each face of the sheet.
    #[must_use]
    pub fn ends(&self) -> [[Vec2; 2]; 2] {
        match *self {
            SectionPiece::Flat(ends) => ends,
            SectionPiece::Ring {
                center,
                radii,
                start,
                sweep,
            } => [start, start + sweep].map(|a| {
                let d = Vec2::from_angle(a);
                [center + d * radii.0, center + d * radii.1]
            }),
        }
    }

    /// Its outline as it is.
    #[must_use]
    pub fn outline(&self) -> Region2 {
        self.widened(&[], 0.0)
    }

    /// Whether an end of it lies on an end of `other`: the sheet runs on from one to the other.
    #[must_use]
    pub fn meets(&self, other: &SectionPiece) -> bool {
        self.ends().iter().any(|e| other.end_at(e).is_some())
    }

    /// Which of its ends lies on `end`, and whether the two run the same way across the sheet.
    fn end_at(&self, [a, b]: &[Vec2; 2]) -> Option<(usize, bool)> {
        self.ends().iter().enumerate().find_map(|(k, [c, d])| {
            if a.dist(*c) <= SAME_END && b.dist(*d) <= SAME_END {
                Some((k, true))
            } else {
                (a.dist(*d) <= SAME_END && b.dist(*c) <= SAME_END).then_some((k, false))
            }
        })
    }

    /// Its end `k` (0, else 1) with each face moved out by `by`, never past a bend's axis.
    fn wide_end(&self, k: usize, by: f64) -> [Vec2; 2] {
        match *self {
            SectionPiece::Flat([a, b]) => stretched(if k == 0 { a } else { b }, by),
            SectionPiece::Ring {
                center,
                radii,
                start,
                sweep,
            } => {
                let d = Vec2::from_angle(if k == 0 { start } else { start + sweep });
                [
                    center + d * (radii.0 - by).max(0.0),
                    center + d * (radii.1 + by),
                ]
            }
        }
    }

    /// Its outline with each face moved out by `by`, its ends where they are. A flat piece takes
    /// its corners from the bend of `chain` it runs on into, so that the two share that edge to
    /// the last digit.
    fn widened(&self, chain: &[SectionPiece], by: f64) -> Region2 {
        match *self {
            SectionPiece::Flat(ends) => {
                let across = |k: usize, end: &[Vec2; 2]| {
                    let own = self.wide_end(k, by);
                    let bend = chain
                        .iter()
                        .filter(|x| matches!(x, SectionPiece::Ring { .. }))
                        .find_map(|x| x.end_at(end).map(|(at, same)| (x.wide_end(at, by), same)));
                    let Some(([inner, outer], same)) = bend else {
                        return own.to_vec();
                    };
                    let [p, q] = if same { own } else { [own[1], own[0]] };
                    // Past the bend's axis, where the bend's outline stops and this one goes on.
                    let mut pts = if p.dist(inner) > SAME_END {
                        vec![p]
                    } else {
                        Vec::new()
                    };
                    pts.push(inner);
                    pts.push(if q.dist(outer) > SAME_END { q } else { outer });
                    if !same {
                        pts.reverse();
                    }
                    pts
                };
                let mut pts = across(1, &ends[1]);
                pts.extend(across(0, &ends[0]).into_iter().rev());
                polygon(&pts)
            }
            SectionPiece::Ring {
                center,
                radii,
                start,
                sweep,
            } => {
                let (inner, outer) = ((radii.0 - by).max(0.0), radii.1 + by);
                let ([a0, a1], [b0, b1]) = (self.wide_end(0, by), self.wide_end(1, by));
                let mut segs = vec![
                    Seg2::Arc {
                        center,
                        radius: outer,
                        start,
                        sweep,
                    },
                    Seg2::Line { a: b1, b: b0 },
                ];
                if inner > SAME_END {
                    segs.push(Seg2::Arc {
                        center,
                        radius: inner,
                        start: start + sweep,
                        sweep: -sweep,
                    });
                }
                segs.push(Seg2::Line { a: a0, b: a1 });
                let outer = Loop2 { segs };
                Region2 {
                    outer: if sweep < 0.0 { outer.reversed() } else { outer },
                    holes: Vec::new(),
                }
            }
        }
    }

    /// What lies past its end `k` (0, else 1) by up to `by`, as wide as the piece widened by `by`.
    fn past_end(&self, k: usize, by: f64) -> Option<Region2> {
        let ends = self.ends();
        let (end, other) = if k == 0 {
            (ends[0], ends[1])
        } else {
            (ends[1], ends[0])
        };
        let away = match *self {
            SectionPiece::Flat(_) => (end[0] - other[0]).normalized()?,
            SectionPiece::Ring { sweep, .. } => {
                let turn = if k == 0 {
                    -sweep.signum()
                } else {
                    sweep.signum()
                };
                (end[1] - end[0]).normalized()?.perp() * turn
            }
        };
        let [a, b] = self.wide_end(k, by);
        Some(polygon(&[a, b, b + away * by, a + away * by]))
    }
}

/// The segment from `a` to `b`, longer by `by` at each end.
fn stretched([a, b]: [Vec2; 2], by: f64) -> [Vec2; 2] {
    match (b - a).normalized() {
        Some(d) => [a - d * by, b + d * by],
        None => [a, b],
    }
}

/// The region inside the corners `pts`, counter-clockwise whichever way they run.
fn polygon(pts: &[Vec2]) -> Region2 {
    let twice: f64 = pts
        .iter()
        .zip(pts.iter().cycle().skip(1))
        .map(|(a, b)| a.cross(*b))
        .sum();
    let outer = if twice < 0.0 {
        let back: Vec<Vec2> = pts.iter().rev().copied().collect();
        Loop2::polygon(&back)
    } else {
        Loop2::polygon(pts)
    };
    Region2 {
        outer,
        holes: Vec::new(),
    }
}

/// What a panel must leave out to keep `by` off `piece`: the piece with each face moved out by
/// `by`, and as much again past each end that is free: none of `chain` runs on from it, and
/// `settled` does not say that what does is kept off otherwise. The parts share edges and may
/// overlap.
#[must_use]
pub fn clearance(
    piece: &SectionPiece,
    chain: &[SectionPiece],
    settled: [bool; 2],
    by: f64,
) -> Vec<Region2> {
    let mut out = vec![piece.widened(chain, by)];
    for ((k, end), settled) in piece.ends().iter().enumerate().zip(settled) {
        if !settled && !chain.iter().any(|x| x != piece && x.end_at(end).is_some()) {
            out.extend(piece.past_end(k, by));
        }
    }
    out
}

/// The line `depth` past a bend's anchor line, in the chart of the panel the anchor is on (its
/// origin `origin`, its unit direction `dir`), and the bend's stretch of it: how far along the
/// unit vector `way`, square to `dir`, the line lies, and the least and the greatest place along
/// `dir` of the `length` the bend runs.
#[must_use]
pub fn bend_line(origin: Vec2, dir: Vec2, way: Vec2, depth: f64, length: f64) -> (f64, (f64, f64)) {
    let along = origin.dot(dir);
    (origin.dot(way) + depth, (along, along + length))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;

    fn area(r: &Region2) -> f64 {
        r.outer.segs.iter().map(Seg2Geom::area_term).sum::<f64>()
    }

    /// A panel seen along x, and a quarter bend of inside radius 1.5 in a sheet 1.5 thick with a
    /// 10.5 long lip hanging from it: the lip's section is 10.5 x 1.5, the bend's a quarter of the
    /// ring from 1.5 to 3. Grown by 1, the lip is 3.5 wide and 1 longer at its free end only, and
    /// the ring runs from 0.5 to 4.
    #[test]
    fn a_lip_and_its_bend_grow_by_the_gap_where_they_are_free() {
        // The view's x runs along the world's y, its y along z, its z along x, from x = 78.5.
        let view = Rigid3::frame(Vec3::new(78.5, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        // The lip's chart: x along the world's x, y along z; its metal y from 0 to -1.5.
        let lip = Rigid3::frame(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let (n, from, to) = panel_band(&view, &lip, 1.5).unwrap();
        assert!(
            (n.x - 1.0).abs() < 1e-12 && (from - 78.5).abs() < 1e-12 && (to - 80.0).abs() < 1e-12
        );
        let flat = flat_piece(&view, &lip, Vec2::new(0.0, 1.0), (58.0, 68.5), 1.5);
        assert!((area(&flat.outline()) - 10.5 * 1.5).abs() < 1e-9);
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let ring = ring_piece(
            &view,
            Vec3::new(0.0, -3.0, 68.5),
            [Vec3::new(0.0, 0.0, 68.5), Vec3::new(0.0, -1.5, 68.5)],
            Vec3::new(0.0, -3.0 + 3.0 * half, 68.5 + 3.0 * half),
            std::f64::consts::FRAC_PI_2,
        )
        .unwrap();
        let quarter = std::f64::consts::FRAC_PI_4;
        assert!((area(&ring.outline()) - quarter * (9.0 - 2.25)).abs() < 1e-9);
        assert!(flat.meets(&ring) && ring.meets(&flat));
        let chain = [flat, ring];
        let lip_parts: f64 = clearance(&flat, &chain, [false; 2], 1.0)
            .iter()
            .map(area)
            .sum();
        assert!(
            (lip_parts - (10.5 * 3.5 + 1.0 * 3.5)).abs() < 1e-9,
            "{lip_parts}"
        );
        let ring_parts: f64 = clearance(&ring, &chain, [false; 2], 1.0)
            .iter()
            .map(area)
            .sum();
        assert!(
            (ring_parts - (quarter * (16.0 - 0.25) + 1.0 * 3.5)).abs() < 1e-9,
            "{ring_parts}"
        );
        // The lip's outline has the bend's own corners where the two meet.
        let corners = ring.wide_end(0, 1.0);
        let lip = flat.widened(&chain, 1.0).outer;
        assert!(
            corners
                .iter()
                .all(|c| lip.segs.iter().any(|s| s.start() == *c))
        );
        // Grown by 2, past the bend's axis, the lip is still 5.5 wide where they meet.
        let wide = area(&flat.widened(&chain, 2.0));
        assert!((wide - 10.5 * 5.5).abs() < 1e-9, "{wide}");
        // An end that is kept off otherwise grows no further.
        assert_eq!(clearance(&ring, &chain, [false, true], 1.0).len(), 1);
        // A gap wider than the inside radius takes the whole of the bend's inside.
        assert!((area(&ring.widened(&[], 2.0)) - quarter * 25.0).abs() < 1e-9);
    }

    /// Only a line square through the slab has a stretch in it, and only a square panel a band.
    #[test]
    fn a_tilted_panel_or_axis_has_no_section() {
        let view = Rigid3::frame(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        assert_eq!(
            through_slab(&view, Vec3::ZERO, Vec3::X, 2.0),
            Some((5.0, 7.0))
        );
        assert_eq!(
            through_slab(&view, Vec3::ZERO, -Vec3::X, 2.0),
            Some((-7.0, -5.0))
        );
        assert_eq!(through_slab(&view, Vec3::ZERO, Vec3::Y, 2.0), None);
        let tilted = Rigid3::frame(Vec3::ZERO, Vec3::new(0.6, 0.8, 0.0), Vec3::Z).unwrap();
        assert!(panel_band(&view, &tilted, 2.0).is_none());
    }
}
