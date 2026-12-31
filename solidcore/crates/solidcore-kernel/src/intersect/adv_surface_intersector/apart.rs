//! The proof that two surfaces lie apart over a leaf pair (#27461, #45571).
//!
//! Not upstream. The pseudo boxes of two leaves can meet where the surfaces do not: a large patch
//! of a curved face (a lofted side, 75 mm wide and curving 8 mm off its chord) has a box thicker
//! than the gap to a parallel surface 2 mm away (its shell's offset), and meets the boxes of
//! dozens of the patches across it. Each such pair otherwise costs a local solve and a
//! tangent-contact search that find nothing.
//!
//! Two pieces are apart when some direction shows a gap wider than the margin between them (a
//! separating axis): one of the three of their boxes, or either piece's normal. The ranges are
//! certified: a rational patch with positive weights lies in the convex hull of its control points
//! (Piegl and Tiller, *The NURBS Book*, 2nd ed., section 4.4), and [`Piece::extent_along`] widens
//! each range by the rounding of its arithmetic. Two pieces no direction separates are followed
//! into the halves of one of them, and the pair is apart when all its halves are (the fat-plane
//! refinement of Bezier clipping, Sederberg and Nishita, *Curve intersection using Bezier
//! clipping*, 1990).
//!
//! What keeps two parallel pieces from being separated is how far each bends out of its plane, so
//! the piece that bends more is halved, the way it bends more: a quarter of the bend is left. A
//! wall lofted through a few rings is one patch over its whole height, and bends far more up it
//! than along the short stretch it covers round it: halved both ways, most of its pieces would be
//! spent on that stretch.
//!
//! A piece is made and measured once and kept for every other pair its leaf is in.

use std::cell::OnceCell;
use std::collections::HashMap;

use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::tree::NodeId;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::surface::distance_bound::{BezierPatches, Piece};
use crate::surface::surface::Surface;

/// How many pairs of pieces may be compared for one leaf pair before it is given up. The wavy
/// walls of #45571 need at most 49 where their radii differ by 1 mm, 221 where they differ by
/// 0.5 mm and 503 where they differ by 0.4 mm.
const MOST_COMPARED: u64 = 1024;

/// How many times a leaf's piece may be halved. Pieces that meet are followed down to here at once,
/// so this bounds what two surfaces that do cross cost.
const MOST_HALVINGS: usize = 12;

/// How many pieces are kept (some 60 MB) before all are dropped, to be made again as needed.
const MOST_KEPT: usize = 1 << 16;

#[cfg(test)]
thread_local! {
    /// How many pieces to keep, [`MOST_KEPT`] unless a test asks for fewer, and the most that were
    /// kept when a pair was asked about.
    pub(super) static KEPT_IN_TEST: std::cell::Cell<(usize, usize)> =
        const { std::cell::Cell::new((MOST_KEPT, 0)) };
}

/// Whether `kept` pieces are more than may be kept.
#[cfg(not(test))]
const fn too_many(kept: usize) -> bool {
    kept > MOST_KEPT
}

#[cfg(test)]
fn too_many(kept: usize) -> bool {
    let (most, seen) = KEPT_IN_TEST.with(std::cell::Cell::get);
    KEPT_IN_TEST.with(|c| c.set((most, seen.max(kept))));
    kept > most
}

/// A piece of a leaf's patch and what the comparisons read of it.
#[derive(Debug, Clone)]
struct Part {
    piece: Piece,
    /// The box every point of the piece lies in.
    low: [f64; 3],
    high: [f64; 3],
    /// A unit direction across the piece; `None` where its corners span no plane.
    normal: Option<[f64; 3]>,
    /// The largest second difference of its control points along `u` and along `v`.
    bend: [f64; 2],
    /// The largest distance between two ends of its control net along `u` and along `v`.
    length: [f64; 2],
    /// Where its two halves are, once made.
    halves: Option<[usize; 2]>,
}

impl Part {
    fn new(piece: Piece) -> Result<Self> {
        let (low, high) = piece.widened_box()?;
        let net = piece.control_net();
        let mut bend = [0.0_f64; 2];
        let mut length = [0.0_f64; 2];
        let second = |a: Vec3, b: Vec3, c: Vec3| (a - b * 2.0 + c).length();
        for rows in net.windows(3) {
            if let [a, b, c] = rows {
                for ((&a, &b), &c) in a.iter().zip(b).zip(c) {
                    bend[0] = bend[0].max(second(a, b, c));
                }
            }
        }
        for row in &net {
            for points in row.windows(3) {
                if let &[a, b, c] = points {
                    bend[1] = bend[1].max(second(a, b, c));
                }
            }
            if let (Some(&a), Some(&b)) = (row.first(), row.last()) {
                length[1] = length[1].max((b - a).length());
            }
        }
        let mut normal = None;
        if let (Some(first), Some(last)) = (net.first(), net.last()) {
            for (&a, &b) in first.iter().zip(last) {
                length[0] = length[0].max((b - a).length());
            }
            if let (Some(&a), Some(&b), Some(&c), Some(&d)) =
                (first.first(), first.last(), last.first(), last.last())
            {
                let across = (d - a).cross(b - c);
                let size = across.length();
                if size > 0.0 && size.is_finite() {
                    let n = across * (1.0 / size);
                    normal = Some([n.x, n.y, n.z]);
                }
            }
        }
        Ok(Self {
            piece,
            low,
            high,
            normal,
            bend,
            length,
            halves: None,
        })
    }

    /// Whether some direction shows a gap wider than `margin` between the two pieces.
    fn is_apart(&self, other: &Self, margin: f64) -> Result<bool> {
        let boxes = |a: &Self, b: &Self| a.low.iter().zip(b.high).any(|(l, h)| *l > h + margin);
        if boxes(self, other) || boxes(other, self) {
            return Ok(true);
        }
        for axis in [self.normal, other.normal].into_iter().flatten() {
            let (a, b) = (
                self.piece.extent_along(axis)?,
                other.piece.extent_along(axis)?,
            );
            if a.0 > b.1 + margin || b.0 > a.1 + margin {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// One surface's side of the proof.
#[derive(Debug, Clone, Default)]
struct Side {
    /// The surface's Bezier patches, made at the first use; `None` when it has no NURBS form of
    /// positive weights to measure.
    form: OnceCell<Option<BezierPatches>>,
    /// The pieces each leaf's domain is made of.
    leaves: HashMap<NodeId, Vec<usize>>,
    parts: Vec<Part>,
}

impl Side {
    fn keep(&mut self, piece: Piece) -> Option<usize> {
        self.parts.push(Part::new(piece).ok()?);
        Some(self.parts.len() - 1)
    }

    /// The pieces of the leaf `node` over `uv`, about `about`.
    fn leaf(&mut self, node: NodeId, uv: &Extent2d, about: Point3) -> Option<Vec<usize>> {
        if let Some(found) = self.leaves.get(&node) {
            return Some(found.clone());
        }
        let form = self.form.get()?.as_ref()?;
        let (pieces, _) = form.pieces_about(Some(uv), about).ok()?;
        let made: Vec<usize> = pieces
            .into_iter()
            .map(|p| self.keep(p))
            .collect::<Option<_>>()?;
        self.leaves.insert(node, made.clone());
        Some(made)
    }

    /// The halves of the piece `index`, the way it bends more, or the longer way where it bends
    /// less than `flat` both ways.
    fn halves(&mut self, index: usize, flat: f64) -> Option<[usize; 2]> {
        let part = self.parts.get(index)?;
        if part.halves.is_some() {
            return part.halves;
        }
        if part.piece.depth >= MOST_HALVINGS {
            return None;
        }
        let bent = part.bend[0].max(part.bend[1]) > flat;
        let [along_u, along_v] = if bent { part.bend } else { part.length };
        let [a, b] = part.piece.halves(along_u >= along_v).ok()?;
        let made = [self.keep(a)?, self.keep(b)?];
        self.parts.get_mut(index)?.halves = Some(made);
        Some(made)
    }
}

/// The proof over the leaf pairs of two surfaces, see the module.
#[derive(Debug, Clone, Default)]
pub(super) struct ApartProof {
    sides: [Side; 2],
    /// The point every piece is measured about, near both surfaces.
    about: Option<Point3>,
}

impl ApartProof {
    /// Drops the pieces, whose leaves are those of one solve's trees.
    pub(super) fn forget_pieces(&mut self) {
        for side in &mut self.sides {
            side.leaves.clear();
            side.parts.clear();
        }
    }

    /// Whether the patches of `surfaces` over the leaves' domains are proved farther apart than
    /// `tolerance`. Anything that cannot be measured proves nothing.
    pub(super) fn holds(
        &mut self,
        k: &Kernel,
        surfaces: [&Surface; 2],
        leaves: [(NodeId, Extent2d); 2],
        tolerance: f64,
    ) -> bool {
        if too_many(self.sides.iter().map(|s| s.parts.len()).sum()) {
            self.forget_pieces();
        }
        let mut compared = 0;
        let apart = self
            .compare(k, surfaces, leaves, tolerance, &mut compared)
            .unwrap_or(false);
        k.work_counters.add_ssi_apart_pieces(compared);
        if apart {
            k.work_counters.add_ssi_leaf_pair_apart();
        }
        apart
    }

    /// [`Self::holds`], with the pairs of pieces compared counted in `compared`; `None` where a
    /// piece cannot be measured or halved further.
    fn compare(
        &mut self,
        k: &Kernel,
        surfaces: [&Surface; 2],
        leaves: [(NodeId, Extent2d); 2],
        tolerance: f64,
        compared: &mut u64,
    ) -> Option<bool> {
        let mut margin = tolerance;
        for (side, surface) in self.sides.iter_mut().zip(surfaces) {
            let form = side.form.get_or_init(|| BezierPatches::of(k, surface).ok());
            margin += form.as_ref()?.slack();
        }
        let [(node1, uv1), (node2, uv2)] = leaves;
        let about = if let Some(p) = self.about {
            p
        } else {
            let [s1, s2] = surfaces;
            let p1 = s1.evaluate_point(k, uv1.evaluate(0.5, 0.5)).ok()?;
            let p2 = s2.evaluate_point(k, uv2.evaluate(0.5, 0.5)).ok()?;
            *self.about.insert((p1 + p2) * 0.5)
        };
        let [first, second] = &mut self.sides;
        let (ones, others) = (
            first.leaf(node1, &uv1, about)?,
            second.leaf(node2, &uv2, about)?,
        );
        let mut open: Vec<(usize, usize)> = ones
            .iter()
            .flat_map(|&i| others.iter().map(move |&j| (i, j)))
            .collect();
        while let Some((i, j)) = open.pop() {
            *compared += 1;
            let (a, b) = (first.parts.get(i)?, second.parts.get(j)?);
            if a.is_apart(b, margin).ok()? {
                continue;
            }
            if *compared >= MOST_COMPARED {
                return Some(false);
            }
            let most = |v: [f64; 2]| v[0].max(v[1]);
            let bends = [most(a.bend), most(b.bend)];
            let halve_first = if most(bends) > margin {
                bends[0] >= bends[1]
            } else {
                most(a.length) >= most(b.length)
            };
            if halve_first {
                open.extend(first.halves(i, margin)?.map(|i| (i, j)));
            } else {
                open.extend(second.halves(j, margin)?.map(|j| (i, j)));
            }
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::b_spline_surface_n_lib::p2::SkinnedSurfaceOptions;
    use crate::nurbs::crv_fit::p1::ParamMethod;

    /// The one piece of a patch, about the origin.
    fn piece(patch: BSplineSurface) -> Piece {
        let form = BezierPatches::of(&Kernel::default(), &Surface::from(patch)).unwrap();
        let (mut pieces, _) = form.pieces_about(None, Point3::new(0.0, 0.0, 0.0)).unwrap();
        assert_eq!(pieces.len(), 1);
        pieces.remove(0)
    }

    fn sheet(corners: [[f64; 3]; 4]) -> BSplineSurface {
        let [a, b, c, d] = corners.map(|[x, y, z]| Point3::new(x, y, z));
        BSplineSurface::create_bilinear_surface(a, b, c, d).unwrap()
    }

    fn flat(corners: [[f64; 3]; 4]) -> Piece {
        piece(sheet(corners))
    }

    /// A strip 100 mm long whose 10 mm across are a parabola 1 mm high.
    fn strip() -> BSplineSurface {
        let arc = |x: f64| {
            let points = [(0.0, 0.0), (5.0, 1.0), (10.0, 0.0)].map(|(y, z)| Point3::new(x, y, z));
            let par = ParamMethod::Uniform;
            BSplineCurve::interpolate_points(&points, None, 2, None, None, false, par).unwrap()
        };
        let options = SkinnedSurfaceOptions {
            degree: 1,
            ..Default::default()
        };
        let arcs = [arc(0.0), arc(100.0)];
        BSplineSurface::create_skinned_surface(&Kernel::default(), &arcs, options).unwrap()
    }

    /// Whether two whole patches are proved farther apart than `margin`, and after how many
    /// comparisons.
    fn proved(patches: [&BSplineSurface; 2], margin: f64) -> (bool, u64) {
        let k = Kernel::default();
        let [one, other] = patches.map(|s| Surface::from(s.clone()));
        let leaf = |s: &Surface| (NodeId(0), s.natural_uv_domain_with_nurb(&k).unwrap());
        let leaves = [leaf(&one), leaf(&other)];
        let apart = ApartProof::default().holds(&k, [&one, &other], leaves, margin);
        (apart, k.work_counters.ssi_apart_pieces())
    }

    /// Two squares leaning 45 degrees, 1 mm apart along their normal. Their boxes meet, so only
    /// the normal shows the gap: to a margin just below it, and to none above it.
    #[test]
    fn a_leaning_gap_is_shown_by_the_normal_up_to_the_margin() {
        let leaning = |gap: f64| {
            let g = gap * std::f64::consts::FRAC_1_SQRT_2;
            let at = |t: f64, y: f64| [t + g, y, t - g];
            Part::new(flat([
                at(0.0, 0.0),
                at(10.0, 0.0),
                at(0.0, 10.0),
                at(10.0, 10.0),
            ]))
            .unwrap()
        };
        let (one, other) = (leaning(0.0), leaning(1.0));
        assert!(one.normal.is_some());
        for (a, b) in [(&one, &other), (&other, &one)] {
            assert!(a.is_apart(b, 0.999).unwrap());
            assert!(!a.is_apart(b, 1.001).unwrap());
        }
    }

    /// A piece whose corners lie on one line has no normal, and its box still shows a gap.
    #[test]
    fn a_piece_that_spans_no_plane_is_measured_by_its_box() {
        let line = |z: f64| Part::new(flat([0.0, 10.0, 20.0, 30.0].map(|x| [x, 0.0, z]))).unwrap();
        let (one, other) = (line(0.0), line(1.0));
        assert!(one.normal.is_none() && other.normal.is_none());
        assert!(one.is_apart(&other, 0.999).unwrap());
        assert!(!one.is_apart(&other, 1.001).unwrap());
    }

    /// A strip 100 mm long that bends 4 mm across its 10 mm is halved across; to a margin its bend
    /// is within, along its length. Its halves are made once, and none past the last depth.
    #[test]
    fn a_piece_is_halved_the_way_it_bends_or_the_longer_way() {
        let strip = piece(strip());
        for (flat, long, wide) in [(3.9, 100.0, 5.0), (4.1, 50.0, 10.0)] {
            let mut side = Side::default();
            let whole = side.keep(strip.clone()).unwrap();
            let made = side.halves(whole, flat).unwrap();
            for index in made {
                let part = &side.parts[index];
                let size = |i: usize| part.high[i] - part.low[i];
                assert!((size(0) - long).abs() < 1e-9, "{flat}: {}", size(0));
                assert!((size(1) - wide).abs() < 1e-9, "{flat}: {}", size(1));
            }
            assert_eq!(side.halves(whole, flat), Some(made));
            assert_eq!(side.parts.len(), 3);
            let mut last = whole;
            for _ in 0..MOST_HALVINGS {
                [last, _] = side.halves(last, flat).unwrap();
            }
            assert_eq!(side.halves(last, flat), None);
        }
    }

    /// A flat wall 1 m wide lies 0.2 mm over the strip, whose control points reach 0.8 mm past it.
    /// Halving the strip once brings them back to its top; halving the wall would show nothing.
    #[test]
    fn the_piece_that_bends_more_is_halved_and_not_the_larger_one() {
        let wall = sheet([
            [-500.0, -500.0, 1.2],
            [500.0, -500.0, 1.2],
            [-500.0, 500.0, 1.2],
            [500.0, 500.0, 1.2],
        ]);
        let strip = strip();
        assert_eq!(proved([&wall, &strip], 0.1), (true, 3));
        assert_eq!(proved([&strip, &wall], 0.1), (true, 3));
    }

    /// Two flat rectangles 1 mm apart whose nearest edges cross askew: neither lies on one side of
    /// the other's plane, and their boxes meet. Halving only one of them would never show the gap.
    #[test]
    fn both_of_two_flat_pieces_are_halved() {
        let turned = |[x, y, z]: [f64; 3]| {
            let s = std::f64::consts::FRAC_1_SQRT_2;
            [(x - y) * s, (x + y) * s, z]
        };
        let one = [
            [-10.0, -5.0, 0.0],
            [0.0, -5.0, 0.0],
            [-10.0, 5.0, 0.0],
            [0.0, 5.0, 0.0],
        ];
        let other = [
            [1.0, -5.0, -5.0],
            [11.0, -5.0, -5.0],
            [1.0, 5.0, 5.0],
            [11.0, 5.0, 5.0],
        ];
        let [one, other] = [one, other].map(|c| sheet(c.map(turned)));
        for pair in [[&one, &other], [&other, &one]] {
            let (apart, compared) = proved(pair, 0.2);
            assert!(apart, "given up after {compared} comparisons");
        }
    }
}
