//! A face's parameter box divided along u and v ([`uv::divide`]), for the layouts that read the
//! lines. Each direction is divided when its lines are first read: lines taken from the boundary's
//! own nodes, a blend of four sides, a face cut along a seam and a plane's boundary alone read
//! one direction's or neither's.

use std::cell::OnceCell;

use super::{MAX_LINES, grid, poles, size, uv};

/// Most lines of one direction with which the grid is never thinned, however many the other has:
/// a division has at most one line more than the [`MAX_LINES`] it is made to.
#[cfg(test)]
const NEVER_THINNED: usize = grid::MAX_FACE_GRID / (MAX_LINES + 1);

/// The lines along u and v of one face's grid.
pub(crate) struct Division<'a> {
    s: &'a poles::Face,
    bbox: [(f64, f64); 2],
    rules: &'a size::Rules,
    h: f64,
    lines: [OnceCell<Vec<f64>>; 2],
}

impl<'a> Division<'a> {
    /// The division of the box `bbox` of `s`, at side `h`.
    pub(crate) fn new(s: &'a poles::Face, bbox: [(f64, f64); 2], rules: &'a size::Rules, h: f64) -> Division<'a> {
        Division { s, bbox, rules, h, lines: [const { OnceCell::new() }; 2] }
    }

    /// The lines along direction `d`, ends included.
    pub(crate) fn lines(&self, d: usize) -> &[f64] {
        let [u, v] = self.bbox;
        let (range, across) = if d == 0 { (u, v) } else { (v, u) };
        match self.lines.get(d) {
            Some(lines) => lines.get_or_init(|| uv::divide(self.s, d, range, across, self.rules, self.h, MAX_LINES)),
            None => &[],
        }
    }

    /// Thin the grid of the two directions' lines to [`grid::MAX_FACE_GRID`] points, where it has
    /// more; that bound, where it does. `boundary`: the face's nodes, which say which direction
    /// to divide first: few enough lines there and the grid is within the bound, however the
    /// other divides.
    #[cfg(test)]
    pub(crate) fn thin(&mut self, boundary: &[[f64; 2]]) -> Option<crate::Cap> {
        self.thin_to(boundary, grid::MAX_FACE_GRID)
    }

    /// Thin the grid of the two directions' lines to `cap` points, where it has more.
    pub(crate) fn thin_to(&mut self, boundary: &[[f64; 2]], cap: usize) -> Option<crate::Cap> {
        let never_thinned = cap / (MAX_LINES + 1);
        if self.lines(self.coarser(boundary)).len() <= never_thinned {
            return None;
        }
        let (mut us, mut vs) = (self.lines(0).to_vec(), self.lines(1).to_vec());
        let asked = [us.len(), vs.len()];
        grid::thin(&mut us, &mut vs, cap);
        let kept = [us.len(), vs.len()];
        if kept == asked {
            return None;
        }
        self.lines = [us.into(), vs.into()];
        Some(crate::Cap::GridThinned { asked, kept })
    }

    /// The direction fewer of the boundary's segments run along (each along the one it crosses
    /// more of the box in), so the one likely to have fewer lines.
    fn coarser(&self, boundary: &[[f64; 2]]) -> usize {
        let [(u0, u1), (v0, v1)] = self.bbox;
        let (mut along_u, mut along_v) = (0usize, 0usize);
        for w in boundary.windows(2) {
            let [p, q] = w else { continue };
            if (q[0] - p[0]).abs() * (v1 - v0) > (q[1] - p[1]).abs() * (u1 - u0) {
                along_u += 1;
            } else {
                along_v += 1;
            }
        }
        usize::from(along_v < along_u)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::Vec3;
    use solidcore::eval::plan::{EvalCurve, EvalSurface};

    /// A torus of radii 6 and 1.5: its section along u, its turn along v.
    fn torus() -> poles::Face {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (1.0, 0.0)];
        let ctrl = ring
            .iter()
            .enumerate()
            .map(|(i, (x, z))| {
                let w = if i % 2 == 0 { 1.0 } else { w };
                [(6.0 + 1.5 * x) * w, 0.0, 1.5 * z * w, w]
            })
            .collect();
        let s = EvalSurface::Revolved {
            profile: EvalCurve { degree: 2, knots: vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0], ctrl },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        };
        poles::Face::new(s, 0.0)
    }

    const BOX: [(f64, f64); 2] = [(0.0, 1.0), (0.0, std::f64::consts::TAU)];

    /// The lines and the bound named are those of both directions divided whole and thinned,
    /// whichever is divided first: at a tolerance with a few lines a direction, with tens
    /// under the bound, and with a grid past it.
    #[test]
    fn a_division_is_as_both_directions_divided_and_thinned() {
        // Boundaries with more nodes along u, and along v.
        let (by_u, by_v) = ([[0.0, 0.0], [0.5, 0.0], [1.0, 0.0]], [[0.0, 0.0], [0.0, 3.0], [0.0, 6.0]]);
        for (tol, bound) in [(0.5, false), (1e-2, false), (2e-5, true)] {
            let rules = size::Rules { tol, max_len: f64::INFINITY, turn: None, focus: None };
            let s = torus();
            let mut us = uv::divide(&s, 0, BOX[0], BOX[1], &rules, f64::INFINITY, MAX_LINES);
            let mut vs = uv::divide(&s, 1, BOX[1], BOX[0], &rules, f64::INFINITY, MAX_LINES);
            let asked = [us.len(), vs.len()];
            grid::thin(&mut us, &mut vs, grid::MAX_FACE_GRID);
            let kept = [us.len(), vs.len()];
            assert_eq!(kept != asked, bound, "{tol}: {asked:?} to {kept:?}");
            let want = bound.then_some(crate::Cap::GridThinned { asked, kept });
            for (boundary, first) in [(&by_u, 1), (&by_v, 0)] {
                let mut division = Division::new(&s, BOX, &rules, f64::INFINITY);
                assert_eq!(division.coarser(boundary), first);
                assert_eq!(division.thin(boundary), want, "{tol}");
                assert_eq!((division.lines(0), division.lines(1)), (us.as_slice(), vs.as_slice()), "{tol}");
            }
        }
    }

    /// A division asked for more lines than it may have stops at one more than that many, so the
    /// grid is whole beside [`NEVER_THINNED`] of them.
    #[test]
    fn a_division_has_at_most_one_line_more_than_its_bound() {
        let rules = size::Rules { tol: 1e-13, max_len: f64::INFINITY, turn: None, focus: None };
        let s = torus();
        let division = Division::new(&s, BOX, &rules, f64::INFINITY);
        for d in 0..2 {
            let n = division.lines(d).len();
            assert_eq!(n, MAX_LINES + 1, "along {d}");
            assert!(n * NEVER_THINNED <= grid::MAX_FACE_GRID);
        }
    }
}
