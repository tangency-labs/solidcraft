//! Planar cells that fill a shape side by side, drawn twice (the shape at one end of a run and, a little
//! changed, at the other), each cell paired with itself corner by corner. A wall ruled from every side of a
//! cell to its partner is then the wall the cell beside it gets there, so the bodies between the two drawings
//! meet: as exactly as the walls are made (a loft may draw two sides that run on into each other anew).

use std::f64::consts::PI;

use cad_values::{Loop2, Seg2, Vec2};

use crate::aabb2::Aabb2;
use crate::profile::{Loop2Geom as _, Seg2Geom as _};
use crate::vec_geom::Vec2Geom as _;

/// The cells `first`, each with its partner in `last` (the cell in the same place there), both counter-clockwise
/// and of as many sides, side `k` of the one going to side `k` of the other. Pieces of one curve that meet end
/// to end count as one side, and a side is cut at every corner of another cell that lies on it, so two cells
/// share whole sides only. `tol`: how far apart two reads of one corner may lie; a shorter side is left out.
///
/// `None` where the two drawings do not have the same corners: a different number of cells, a cell with more
/// sides in one than in the other, or a corner that two cells would take to different places.
#[must_use]
pub fn paired_cells(first: &[Loop2], last: &[Loop2], tol: f64) -> Option<Vec<[Loop2; 2]>> {
    if first.len() != last.len() {
        return None;
    }
    let (here, there) = (Drawing::of(first, tol), Drawing::of(last, tol));
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut pairs = Vec::with_capacity(first.len());
    for (cell, partner) in here.cells.iter().zip(&there.cells) {
        let partner = started_alike(cell, partner)?;
        for (side, other) in cell.segs.iter().zip(&partner.segs) {
            let pair = (here.corner(side.start())?, there.corner(other.start())?);
            if taken.iter().any(|t| (t.0 == pair.0) != (t.1 == pair.1)) {
                return None;
            }
            if !taken.contains(&pair) {
                taken.push(pair);
            }
        }
        pairs.push([cell.clone(), partner]);
    }
    Some(pairs)
}

/// One drawing of the cells: every side whole between two corners.
struct Drawing {
    cells: Vec<Loop2>,
    corners: Vec<Vec2>,
    tol: f64,
}

impl Drawing {
    fn of(cells: &[Loop2], tol: f64) -> Self {
        let whole: Vec<Loop2> = cells
            .iter()
            .map(|cell| whole_sides(&cell.ccw(), tol))
            .collect();
        let mut drawn = Self {
            cells: Vec::new(),
            corners: Vec::new(),
            tol,
        };
        for side in whole.iter().flat_map(|cell| &cell.segs) {
            if drawn.corner(side.start()).is_none() {
                drawn.corners.push(side.start());
            }
        }
        drawn.cells = whole
            .iter()
            .map(|cell| Loop2 {
                segs: cell.segs.iter().flat_map(|side| drawn.cut(side)).collect(),
            })
            .collect();
        drawn
    }

    /// Which corner `p` is.
    fn corner(&self, p: Vec2) -> Option<usize> {
        self.corners.iter().position(|c| c.dist(p) <= self.tol)
    }

    /// `side` cut at the corners that lie on it, away from its own two ends.
    fn cut(&self, side: &Seg2) -> Vec<Seg2> {
        let (reach, ends) = (side.bounds().inflated(self.tol), [side.start(), side.end()]);
        let inside = |p: Vec2| reach.contains(p) && ends.iter().all(|end| end.dist(p) > self.tol);
        let mut at: Vec<f64> = self
            .corners
            .iter()
            .filter(|p| inside(**p))
            .map(|p| (side.closest_param(*p), p))
            .filter(|(t, p)| side.point_at(*t).dist(**p) <= self.tol)
            .map(|(t, _)| t)
            .collect();
        at.sort_by(f64::total_cmp);
        at.push(1.0);
        let mut from = 0.0;
        let mut pieces = Vec::with_capacity(at.len());
        for to in at {
            pieces.push(side.part(from, to));
            from = to;
        }
        pieces
    }
}

/// `partner` started at the corner that lies where `cell` starts, each corner seen in its own cell's box.
fn started_alike(cell: &Loop2, partner: &Loop2) -> Option<Loop2> {
    if cell.segs.len() != partner.segs.len() {
        return None;
    }
    let placed = |l: &Loop2| -> Vec<Vec2> {
        let all = l
            .segs
            .iter()
            .fold(Aabb2::EMPTY, |all, side| all.union(&side.bounds()));
        l.segs
            .iter()
            .map(|side| all.relative(side.start()))
            .collect()
    };
    let (here, there) = (placed(cell), placed(partner));
    let off = |by: usize| -> f64 {
        let turned = there.iter().cycle().skip(by);
        here.iter().zip(turned).map(|(p, q)| p.dist(*q)).sum()
    };
    let by = (0..there.len()).min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
    let segs = partner.segs.iter().cycle().skip(by).take(there.len());
    Some(Loop2 {
        segs: segs.copied().collect(),
    })
}

/// `cell` with the pieces of one curve that follow each other made one side, and no side shorter than `tol`.
fn whole_sides(cell: &Loop2, tol: f64) -> Loop2 {
    let mut segs: Vec<Seg2> = Vec::with_capacity(cell.segs.len());
    for side in cell.segs.iter().filter(|side| side.length() > tol) {
        match segs.last().and_then(|last| one_curve(last, side, tol)) {
            Some(whole) => {
                segs.pop();
                segs.push(whole);
            }
            None => segs.push(*side),
        }
    }
    // (the loop may start within a curve)
    let round = match segs.as_slice() {
        [first, .., last] => one_curve(last, first, tol),
        _ => None,
    };
    if let (Some(whole), Some(first)) = (round, segs.first_mut()) {
        *first = whole;
        segs.pop();
    }
    Loop2 { segs }
}

/// The arc or conic that `s` and then `t` are pieces of, turning through less than half a turn; `None` for
/// two curves, and for lines.
fn one_curve(s: &Seg2, t: &Seg2, tol: f64) -> Option<Seg2> {
    let whole = match (*s, *t) {
        (
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            },
            Seg2::Arc {
                center: beside,
                radius: other,
                sweep: more,
                ..
            },
        ) => {
            let one = center.dist(beside) <= tol && (radius - other).abs() <= tol;
            if !one || sweep * more <= 0.0 || (sweep + more).abs() >= PI {
                return None;
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep: sweep + more,
            }
        }
        (Seg2::Conic { .. }, Seg2::Conic { .. } | Seg2::Arc { .. })
        | (Seg2::Arc { .. }, Seg2::Conic { .. }) => {
            // the longer piece run on to the other's far end: a short one's own ends say little of its curve, and a boolean reads one of a
            // few hundredths of a millimetre back as an arc
            let (long, far) = if s.length() >= t.length() {
                (*s, t.end())
            } else {
                (t.reversed(), s.start())
            };
            let Seg2::Conic {
                a: from,
                apex: control,
                b: to,
                w,
            } = long
            else {
                return None;
            };
            // that end as parts of the longer one's three control points, and how far on it lies as a share of its parameter's two parts
            let chord = to - from;
            let size = (control - from).cross(chord);
            let (middle, last) = (
                (far - from).cross(chord) / size,
                (control - from).cross(far - from) / size,
            );
            let on = middle / (2.0 * (1.0 - middle - last));
            let whole = 1.0 + on;
            let weight = (whole / (1.0 + 2.0 * on + (on / w) * (on / w)).sqrt()).abs();
            // (half a turn has no control point)
            if weight.is_nan() || weight <= 1e-6 {
                return None;
            }
            Seg2::Conic {
                a: s.start(),
                apex: (from + control * on) * (1.0 / whole),
                b: t.end(),
                w: weight,
            }
        }
        _ => return None,
    };
    [s.mid(), t.mid()]
        .iter()
        .all(|p| whole.distance_to(*p) <= tol)
        .then_some(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(p: &[(f64, f64)]) -> Loop2 {
        let p: Vec<Vec2> = p.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        Loop2::polygon(&p)
    }

    /// Three cells in a box `w` wide and 2 high: one along the bottom, two side by side on it that meet at
    /// `m`. The bottom one starts at its corner `turn`.
    fn three(w: f64, m: f64, turn: usize) -> Vec<Loop2> {
        let mut bottom = [(0.0, 0.0), (w, 0.0), (w, 1.0), (0.0, 1.0)];
        bottom.rotate_left(turn);
        vec![
            polygon(&bottom),
            polygon(&[(0.0, 1.0), (m, 1.0), (m, 2.0), (0.0, 2.0)]),
            polygon(&[(m, 1.0), (w, 1.0), (w, 2.0), (m, 2.0)]),
        ]
    }

    #[test]
    fn cells_drawn_twice_are_paired_corner_by_corner() {
        let pairs = paired_cells(&three(3.0, 1.0, 0), &three(6.0, 2.5, 2), 1e-6)
            .expect("one drawing, stretched");
        // the bottom cell's top side is cut where the two over it meet: five sides, the others four
        assert_eq!(
            pairs
                .iter()
                .map(|p| p.each_ref().map(|c| c.segs.len()))
                .collect::<Vec<_>>(),
            [[5, 5], [4, 4], [4, 4]]
        );
        // every corner goes where its x takes it: 0 to 0, 1 to 2.5, 3 to 6, at the same height
        for (side, partner) in pairs.iter().flat_map(|[a, b]| a.segs.iter().zip(&b.segs)) {
            let (p, q) = (side.start(), partner.start());
            let want = if p.x < 0.5 {
                0.0
            } else if p.x < 2.0 {
                2.5
            } else {
                6.0
            };
            assert!(
                (q.x - want).abs() < 1e-12 && (q.y - p.y).abs() < 1e-12,
                "{p:?} to {q:?}"
            );
        }
        // the two over it the other way round: the bottom's corner at 0 cannot go to 0 and to 2.5
        let mut crossed = three(6.0, 2.5, 0);
        crossed.swap(1, 2);
        assert!(paired_cells(&three(3.0, 1.0, 0), &crossed, 1e-6).is_none());
        // a cell short, and a corner more
        assert!(paired_cells(&three(3.0, 1.0, 0), &three(6.0, 2.5, 0)[..2], 1e-6).is_none());
        let level = vec![
            three(6.0, 2.5, 0)[0].clone(),
            polygon(&[(0.0, 1.0), (6.0, 1.0), (6.0, 2.0), (0.0, 2.0)]),
        ];
        assert!(paired_cells(&three(3.0, 1.0, 0)[..2], &level, 1e-6).is_none());
    }

    #[test]
    fn two_pieces_of_an_ellipse_are_one_side() {
        // a quarter of the ellipse of semi-axes 2 and 1: control point (2, 1), weight 1/√2
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = Seg2::Conic {
            a: Vec2::new(2.0, 0.0),
            apex: Vec2::new(2.0, 1.0),
            b: Vec2::new(0.0, 1.0),
            w,
        };
        let (s, t) = quarter.split_at(0.3);
        let Some(Seg2::Conic { a, apex, b, w: got }) = one_curve(&s, &t, 1e-9) else {
            panic!("{s:?} and {t:?}")
        };
        assert!(a.dist(Vec2::new(2.0, 0.0)) < 1e-12 && b.dist(Vec2::new(0.0, 1.0)) < 1e-12);
        assert!(
            apex.dist(Vec2::new(2.0, 1.0)) < 1e-9 && (got - w).abs() < 1e-9,
            "{apex:?}, {got}"
        );
        // a short piece whose end is read a hair off (1e-8): the longer one says what the curve is
        let (mut s, mut t) = quarter.split_at(0.995);
        for _ in 0..2 {
            if let Seg2::Conic { b, .. } = &mut t {
                b.x += 1e-8;
            }
            assert!(one_curve(&s, &t, 1e-6).is_some(), "{s:?} and {t:?}");
            (s, t) = quarter.split_at(0.005);
        }
        // a short piece read as the arc it lies on, of the radius 2² / 1 the ellipse has at (0, 1)
        let (s, t) = quarter.split_at(0.995);
        let from = (t.start() - Vec2::new(0.0, -3.0)).angle();
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, -3.0),
            radius: 4.0,
            start: from,
            sweep: PI / 2.0 - from,
        };
        assert!(arc.start().dist(t.start()) < 1e-8);
        for (one, other) in [(s, arc), (arc.reversed(), s.reversed())] {
            assert!(
                one_curve(&one, &other, 1e-6).is_some(),
                "{one:?} and {other:?}"
            );
        }
        let (s, _) = quarter.split_at(0.3);
        // the next quarter ends half a turn on: left as it is; so is a piece of another ellipse
        let next = Seg2::Conic {
            a: Vec2::new(0.0, 1.0),
            apex: Vec2::new(-2.0, 1.0),
            b: Vec2::new(-2.0, 0.0),
            w,
        };
        assert!(one_curve(&quarter, &next, 1e-9).is_none());
        let other = Seg2::Conic {
            a: Vec2::new(0.0, 1.0),
            apex: Vec2::new(-0.5, 1.0),
            b: Vec2::new(-0.9, 0.5),
            w,
        };
        assert!(one_curve(&s, &other, 1e-9).is_none());
    }
}
