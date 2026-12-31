//! Traversal-only subdivision for the curve/surface seed search.
//! The root and every ambiguous decision use the original certified Piece.
//! The private child net is never handed to the fitter, marcher, or public API.

use super::{boxes_apart, norm, OnceCell, Piece, H};
use crate::patches::piece::box_of;

pub(super) type Cache = OnceCell<Option<Box<[Tile; 2]>>>;

#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    pub(super) net: &'a Piece,
    tile: Option<&'a Tile>,
}

pub(super) struct Tile {
    net: Piece,
    path: u64,
    inner: [f64; 6],
    outer: [f64; 6],
    sizes: [f64; 2],
    children: Cache,
}

// Unit-weight bicubic only. At most 31 splits (two path bits per step).
// Starting at E <= 2^-40, all nominal components stay in [-1.5,1.5] by
// monotonicity. In units U=2^-52, re-expanding c_err costs <=1U, each
// directed midpoint and its nominal counterpart cost <=1U each (sum <4,
// exact halving except at tiny magnitudes), and resymmetrizing costs <=1U.
// Thus E' <= E+8U, including mixed rows in alternating directions; convex
// averaging never amplifies the previous maximum. W stays exactly 1.
// E <= (4096+31*8)U leaves ample space inside 2^-38=16384U for the
// legacy 2*EPSILON*p_max, directed box inflation and final RN endpoints.
const ROOT_ERR: f64 = f64::from_bits((1023 - 40) << 52);
const RADIUS: f64 = f64::from_bits((1023 - 38) << 52);

fn eligible(p: &Piece) -> bool {
    p.du == 3
        && p.dv == 3
        && p.c.len() == 16
        && p.c
            .iter()
            .all(|h| h[3] == 1. && h[..3].iter().all(|x| x.abs() <= 1.5))
        && p.hom_err[3] == 0.
        && p.hom_err.iter().all(|e| (0.0..=ROOT_ERR).contains(e))
        && p.c_err.as_ref().is_none_or(|es| {
            es.len() == 16
                && es.iter().all(|e| {
                    e.iter()
                        .zip(p.hom_err)
                        .all(|(&x, m)| (0.0..=m).contains(&x))
                })
        })
        && [p.u0, p.u1, p.v0, p.v1].iter().all(|x| x.abs() <= 1e300)
}

impl Tile {
    fn new(net: Piece, path: u64) -> Self {
        let net = net.with_hom_errs([RADIUS, RADIUS, RADIUS, 0.], None);
        let inner = box_of(net.points());
        let [x, y, z, a, b, c] = inner;
        let outer = [
            x - RADIUS,
            y - RADIUS,
            z - RADIUS,
            a + RADIUS,
            b + RADIUS,
            c + RADIUS,
        ];
        let size = |[x, y, z, a, b, c]: [f64; 6]| norm([a - x, b - y, c - z]);
        Self {
            net,
            path,
            inner,
            outer,
            sizes: [size(inner), size(outer)],
            children: Cache::new(),
        }
    }

    fn split(p: &Piece, dir: usize, path: u64) -> Option<Box<[Self; 2]>> {
        let mut left = vec![[0.0; 4]; 16];
        let mut right = vec![[0.0; 4]; 16];
        let idx = |i: usize, j: usize| if dir == 0 { 4 * i + j } else { 4 * j + i };
        let mid = |[a, b, c, d]: H, [e, f, g, h]: H| {
            [
                0.5 * a + 0.5 * e,
                0.5 * b + 0.5 * f,
                0.5 * c + 0.5 * g,
                0.5 * d + 0.5 * h,
            ]
        };
        for j in 0..4 {
            let get = |i| p.c.get(idx(i, j)).copied();
            let (a, b, c, d) = (get(0)?, get(1)?, get(2)?, get(3)?);
            let (e, f, g) = (mid(a, b), mid(b, c), mid(c, d));
            let (h, i) = (mid(e, f), mid(f, g));
            let x = mid(h, i);
            for (r, (l, t)) in [a, e, h, x].into_iter().zip([x, i, g, d]).enumerate() {
                *left.get_mut(idx(r, j))? = l;
                *right.get_mut(idx(r, j))? = t;
            }
        }
        let mut above = p.above;
        *above.get_mut(dir)? = true;
        let (u, v) = ((p.u0 + p.u1) / 2., (p.v0 + p.v1) / 2.);
        let (ul, vl) = if dir == 0 { (u, p.v1) } else { (p.u1, v) };
        let (ur, vr) = if dir == 0 { (u, p.v0) } else { (p.u0, v) };
        let code = (path << 2) | ((dir as u64) << 1);
        Some(Box::new([
            Self::new(
                Piece::new(p.patch, p.u0, ul, p.v0, vl, 3, 3, left, above),
                code,
            ),
            Self::new(
                Piece::new(p.patch, ur, p.u1, vr, p.v1, 3, 3, right, p.above),
                code | 1,
            ),
        ]))
    }
}

impl<'a> View<'a> {
    pub(super) fn original(net: &'a Piece) -> Self {
        Self { net, tile: None }
    }

    // Replay the complete ordered history, never a collapsed restriction.
    fn exact(self, root: &'a Piece) -> &'a Piece {
        let Some(t) = self.tile else { return self.net };
        let mut shift = t.path.checked_ilog2().unwrap_or(0);
        let mut result = root;
        while shift >= 2 {
            shift -= 2;
            let bits = t.path >> shift;
            let [lo, hi] = result.halves(((bits >> 1) & 1) as usize);
            result = if bits & 1 == 0 { lo } else { hi };
        }
        result
    }

    pub(super) fn apart(self, root: &Piece, b: &[f64; 6], pad: f64) -> bool {
        if let Some(t) = self.tile {
            if !boxes_apart(b, &t.inner, pad) {
                return false;
            }
            if boxes_apart(b, &t.outer, pad) {
                return true;
            }
        }
        boxes_apart(b, self.exact(root).bounds(), pad)
    }

    pub(super) fn size_test(self, root: &Piece, test: impl Fn(f64) -> bool) -> bool {
        if let Some(t) = self.tile {
            let [lo, hi] = t.sizes;
            if test(lo) == test(hi) {
                return test(lo);
            }
        }
        test(self.exact(root).size())
    }

    // The split axis depends only on this net's extents. Each cache is
    // local to one edge-search surface and is shared by its four curves.
    pub(super) fn halves(self, root: &'a Piece, cache: &'a Cache) -> [Self; 2] {
        let dir = usize::from(!(self.net.extent(0) >= self.net.extent(1)));
        let pending = match self.tile {
            Some(t) if t.path < (1u64 << 62) => Some((&t.children, t.path)),
            None if std::ptr::eq(self.net, root) => Some((cache, 1)),
            _ => None,
        };
        if let Some((slot, path)) = pending {
            if let Some(tiles) = slot.get_or_init(|| {
                if path == 1 && !eligible(root) {
                    return None;
                }
                Tile::split(self.net, dir, path)
            }) {
                return tiles.each_ref().map(|tile| Self {
                    net: &tile.net,
                    tile: Some(tile),
                });
            }
        }
        self.exact(root).halves(dir).each_ref().map(Self::original)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patches::piece::{next_dn_1ulp, next_up_1ulp};

    fn grid() -> Piece {
        let z = [-0., f64::from_bits(1), -f64::from_bits(3), 0.];
        let c = (0..16)
            .map(|i| [(i / 4) as f64 / 3., (i % 4) as f64 / 3., z[i % 4], 1.])
            .collect();
        Piece::new(0, 0., 1., 0., 1., 3, 3, c, [false; 2])
    }

    #[test]
    fn uncertain_thresholds_replay_the_ordered_halves() {
        let mut p = grid().with_hom_errs([ROOT_ERR, ROOT_ERR, ROOT_ERR, 0.], None);
        assert!(eligible(&p));
        p.hom_err[0] = next_up_1ulp(ROOT_ERR);
        assert!(!eligible(&p));
        p.hom_err[0] = ROOT_ERR;
        let cache = Cache::new();
        let (mut view, mut exact) = (View::original(&p), &p);
        for depth in 1..=32 {
            let dir = usize::from(!(exact.extent(0) >= exact.extent(1)));
            let side = usize::from(depth % 3 == 0);
            exact = &exact.halves(dir)[side];
            view = view.halves(&p, &cache)[side];
            assert_eq!(view.tile.is_some(), depth <= 31);
            assert!(std::ptr::eq(view.exact(&p), exact));
            let mut b = *exact.bounds();
            for gap in [b[3], next_up_1ulp(b[3])] {
                b[0] = gap;
                b[3] = gap;
                assert_eq!(view.apart(&p, &b, 0.), boxes_apart(&b, exact.bounds(), 0.));
            }
            let s = exact.size();
            for t in [next_dn_1ulp(s), s, next_up_1ulp(s)] {
                assert_eq!(view.size_test(&p, |x| x < t), s < t);
                assert_eq!(view.size_test(&p, |x| t >= x), t >= s);
            }
        }
    }

    #[test]
    fn tiny_poles_retain_signed_bits_and_enclose_the_old_box() {
        let p = grid();
        let cache = Cache::new();
        for child in View::original(&p).halves(&p, &cache) {
            let exact = child.exact(&p);
            let tile = child.tile.unwrap();
            for (x, y) in child.net.c.iter().zip(&exact.c) {
                assert_eq!(x.map(f64::to_bits), y.map(f64::to_bits));
            }
            assert!(tile.sizes[0] <= exact.size() && exact.size() <= tile.sizes[1]);
            let b = exact.bounds();
            for k in 0..3 {
                assert!(tile.outer[k] <= b[k] && b[k] <= tile.inner[k]);
                assert!(tile.inner[k + 3] <= b[k + 3] && b[k + 3] <= tile.outer[k + 3]);
            }
        }
    }
}
