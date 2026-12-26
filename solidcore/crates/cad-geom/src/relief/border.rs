//! The triangle sides a border asks for: its lines cut into pieces, each asking a side of its own,
//! and the side asked at a point growing with its distance from the nearest piece that asks one.
//! An image raised right up to the border of the surface it lies on climbs from it there; the
//! border's pieces then ask triangles as fine as the climb takes, so it is a wall, not a slope.

use std::cell::Cell;

use crate::simplify::nearest::{Aabb3, Bvh};
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// The pieces of a border that ask a triangle side, each with the side it asks.
#[derive(Default)]
pub struct BorderSizes {
    tree: Option<Bvh>,
    pieces: Vec<[Vec3; 2]>,
    sides: Vec<f64>,
    grade: f64,
}

impl BorderSizes {
    /// The border `lines` (the straight pieces it is made of), cut into pieces at most `step`
    /// long, or as long as cuts the whole into `most_pieces`, whichever is longer. A piece from `p`
    /// to `q` asks the side `side(p, q)`, or none; the side asked grows by `grade` a millimetre
    /// away from it.
    pub fn new(
        lines: &[[Vec3; 2]],
        step: f64,
        most_pieces: f64,
        side: impl Fn(Vec3, Vec3) -> Option<f64>,
        grade: f64,
    ) -> BorderSizes {
        let long = |[a, b]: &[Vec3; 2]| a.dist(*b);
        let step = step.max(lines.iter().map(long).sum::<f64>() / most_pieces);
        let (mut pieces, mut sides) = (Vec::new(), Vec::new());
        for line in lines {
            let [a, b] = *line;
            let n = (long(line) / step).ceil().max(1.0);
            if !n.is_finite() {
                continue;
            }
            let at = |k: f64| a + (b - a) * (k / n);
            for k in 0..n as usize {
                let (p, q) = (at(k as f64), at(k as f64 + 1.0));
                if u32::try_from(pieces.len()).is_err() {
                    break;
                }
                if let Some(s) = side(p, q) {
                    pieces.push([p, q]);
                    sides.push(s);
                }
            }
        }
        let boxes: Vec<Aabb3> = pieces
            .iter()
            .map(|[p, q]| {
                let mut b = Aabb3::EMPTY;
                b.add(*p);
                b.add(*q);
                b
            })
            .collect();
        let tree = (!pieces.is_empty()).then(|| Bvh::new(&boxes));
        BorderSizes {
            tree,
            pieces,
            sides,
            grade,
        }
    }

    /// Whether no piece of the border asks a side.
    #[must_use]
    pub fn is_level(&self) -> bool {
        self.tree.is_none()
    }

    /// The distance from `p` to the nearest piece that asks a side, and that piece; `None` when
    /// none does or `p` is not finite.
    fn nearest(&self, p: Vec3) -> Option<(f64, usize)> {
        let tree = self.tree.as_ref()?;
        if !p.is_finite() {
            return None;
        }
        let best: Cell<(f64, Option<usize>)> = Cell::new((f64::INFINITY, None));
        let reach = |b: &Aabb3| {
            let off = (b.min - p).max(p - b.max).max(Vec3::ZERO);
            off.len2() <= best.get().0
        };
        tree.visit(reach, |i| {
            let i = i as usize;
            let Some([a, b]) = self.pieces.get(i) else {
                return;
            };
            let d = p.dist_to_segment(*a, *b);
            let d2 = d * d;
            let (far, at) = best.get();
            if d2 < far || (d2 == far && at.is_some_and(|at| i < at)) {
                best.set((d2, Some(i)));
            }
        });
        let (far, at) = best.get();
        Some((far.sqrt(), at?))
    }

    /// The longest triangle side asked at `p`: growing with the distance from the nearest piece
    /// that asks one. NaN when there is none.
    #[must_use]
    pub fn size(&self, p: Vec3) -> f64 {
        self.nearest(p)
            .and_then(|(far, piece)| Some(self.sides.get(piece)? + self.grade * far))
            .unwrap_or(f64::NAN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Along a border, the side asked is the piece's own; away from it, it grows by the grade.
    #[test]
    fn the_side_asked_grows_away_from_the_border() {
        let v = Vec3::new;
        let line = [[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)]];
        let sizes = BorderSizes::new(&line, 1.0, 1e6, |p, _| (p.x < 5.0).then_some(0.5), 0.25);
        assert!(!sizes.is_level());
        assert!((sizes.size(v(2.0, 0.0, 0.0)) - 0.5).abs() < 1e-12);
        assert!((sizes.size(v(2.0, 4.0, 0.0)) - 1.5).abs() < 1e-12);
        // Past the pieces that ask, from the nearest one's end.
        assert!((sizes.size(v(8.0, 0.0, 0.0)) - (0.5 + 0.25 * 3.0)).abs() < 1e-12);
        let level = BorderSizes::new(&line, 1.0, 1e6, |_, _| None, 0.25);
        assert!(level.is_level() && level.size(v(0.0, 0.0, 0.0)).is_nan());
    }
}
