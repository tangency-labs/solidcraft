//! The target body's faces as a tree of pieces, each enclosed by its control points.
//!
//! The pieces start as the Bézier patches [`solidcore_kernel::query::distance_bound::pieces_about`] makes of
//! each face (positive weights, every coefficient's error carried) and are halved where a cell of
//! the Form comes near, once for all cells. Above them a tree of boxes keeps a cell from meeting
//! every patch. A piece with no trim curve near and its middle off the face is dropped: a hole is
//! no material.
//!
//! **Trimmed pieces.** A piece a trim curve crosses holds surface the face does not have, as far
//! out as the piece is long. Two facts bound the face's own part more closely.
//!
//! 1. Let `c` be the piece's UV rectangle, `n` a UV direction and `h` at least `n . q` for every
//!    control point `q` of the trim curves' parts that meet `c`. The part of `c` with `n . uv > h`
//!    is convex and no trim curve enters it, so all of it is on the face or all of it is off. One
//!    of its points classified off the face proves that the face has no point there.
//! 2. With `phi = h - n . uv`, not negative on the face by 1, `X_ij`, `W_ij` the piece's control
//!    points and weights, `phi_ij` the value of `phi` at `(i / p, j / q)` and any `l >= 0`: if
//!    `u . X_ij + l phi_ij / W_ij <= s` for all `i, j`, then `u . x <= s` for every point `x` of the
//!    face's part. A linear function's Bernstein coefficients are those values, so
//!    `u . H - s W + l phi <= 0` on `c`, hence `u . H - s W <= -l phi <= 0` where `phi >= 0`.
//!
//! Trim curves that run along a side of `c` do not enter it and are left out of 1. Such a curve
//! can still be off the side, by its rounding and by [`UV_MARGIN`], and what of the face is between
//! the two is then in no piece's bound. Let the curve be within the fraction `t` of `c` from the
//! side `s = 0`. With `x_0` the point of the side across from a point `x` of that strip and `D` the
//! diameter of the control points, `x - x_0` is the mean of the `X_ij - x_0`, each at most `D`, by
//! the weights `W_ij B_i(t) B_j`, and those of the side's own row sum to nothing. The others are at
//! most `1 - (1 - t)^p <= p t` of the whole, times the largest weight over the least. So `x` is
//! within `p t D W_max / W_min` of the side, where the next piece goes on. A curve counts as
//! beside `c` only where that is at most [`Target::strip`], and that much is taken off every
//! distance. Only a face narrower than the strip could hide from the next piece too. The strip is
//! no wider than the body's tolerance, so that face's edges would be one edge to the body.
//!
//! So a trimmed piece's bound along `u` is off by the bend of its trim curve, not by the piece's
//! length. A piece to which 1 does not apply (a corner of the trim, a classification not decided)
//! keeps its whole surface: never less than the face.

use solidcore_kernel::sort::SliceSort as _;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::form_limit::patch_bends;
use solidcore_kernel::eval::plan::EvalSurface;
use solidcore_kernel::eval::query::{halves, HALVING_UNDERFLOW};
use solidcore_kernel::eval::vec::VecExt;
use solidcore_kernel::geom::certified::{above, gamma};
use solidcore_kernel::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::intersect::point_class::PointClassType;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::mass::integrator::properties::region_material;
use solidcore_kernel::prism::measure::outward_is_natural;
use solidcore_kernel::query::api_queries::face_classify_uv;
use solidcore_kernel::query::contact::{boxes_apart, trim_segments};
use solidcore_kernel::query::distance_bound::{measurable, pieces_about, quotient_error};
use solidcore_kernel::topology::brep::p2::create_missing_uv_trim_curves;
use solidcore_kernel::topology::face::p2::{self as face_p2, face_side_regions};
use solidcore_kernel::topology::{edgeuse::p1 as eu1, loopuse, Brep, FaceId};
use solidcore_kernel::{Point3, Result, SolidError, Vec3};

use super::round::{nearest, nearest_on, patch, Foot, Round};
use super::separate::{between, gap};

const OP: &str = "query::clearance";

/// The most nodes a target's tree grows to; past it pieces are no longer halved.
const MAX_NODES: usize = 1 << 18;
/// The nodes of the tree a walk visits between two polls of the cancel token, the first at once.
const POLL_EVERY: usize = 64;
/// How far (of a piece's UV rectangle) a trim curve may be from a piece and still count as
/// meeting it: far above the rounding of both, far below any size that matters.
const UV_MARGIN: f64 = 1e-9;

/// The largest |coordinate| sum of a direction.
fn norm1(u: Vec3) -> f64 {
    u.x.abs() + u.y.abs() + u.z.abs()
}

/// The largest coordinate of homogeneous control points.
fn largest<const N: usize>(controls: &[[f64; N]]) -> f64 {
    let all = controls.iter().flatten();
    all.fold(0.0_f64, |m, x| m.max(x.abs()))
}

/// The error of `controls` within `error` once [`halves`] has cut them in lines of `count`. It
/// takes `count - 1` levels of means: a mean passes on no more than its points' error, rounds
/// once, in its sum, and loses [`HALVING_UNDERFLOW`] where its halves underflow, which no share
/// of the controls' size covers. One level more than there are, for the rounding of this bound.
fn halved_error<const N: usize>(controls: &[[f64; N]], count: usize, error: f64) -> f64 {
    error + gamma(count) * (largest(controls) + error) + count as f64 * HALVING_UNDERFLOW
}

/// A part of a UV trim curve: the homogeneous `[u, v, w]` of its control points.
#[derive(Clone, Debug)]
struct Part {
    controls: Vec<[f64; 3]>,
    /// The bound on every coordinate's error.
    error: f64,
    halves: Option<[usize; 2]>,
}

impl Part {
    fn points(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.controls.iter().map(|&[u, v, w]| [u / w, v / w])
    }

    /// How far a computed point may be from the exact one in rectangle `uv`, whose sides are
    /// means of means and round too.
    fn widening(&self, uv: [f64; 4]) -> f64 {
        let weight = self.controls.iter().fold(f64::INFINITY, |m, c| m.min(c[2]));
        let size = self.points().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
        quotient_error(self.error, weight, size).unwrap_or(f64::INFINITY)
            + gamma(64) * largest(&[uv])
    }

    /// Its point at `t`.
    fn at(&self, t: f64) -> [f64; 2] {
        let mut level = self.controls.clone();
        while level.len() > 1 {
            level = level
                .windows(2)
                .filter_map(|pair| match pair {
                    [a, b] => Some([
                        (1.0 - t) * a[0] + t * b[0],
                        (1.0 - t) * a[1] + t * b[1],
                        (1.0 - t) * a[2] + t * b[2],
                    ]),
                    _ => None,
                })
                .collect();
        }
        level.first().map_or([0.0; 2], |&[u, v, w]| [u / w, v / w])
    }

    /// The halves of the part (de Casteljau).
    fn halved(&self) -> [Self; 2] {
        let (low, high) = halves(&self.controls);
        let error = halved_error(&self.controls, self.controls.len(), self.error);
        [low, high].map(|controls| Self {
            controls,
            error,
            halves: None,
        })
    }
}

/// The bound of a trimmed piece's own part (module docs): `phi_ij / W_ij`, what its error adds,
/// the UV direction and, to look for directions with only, the cut rectangle's corners in space.
#[derive(Clone, Debug)]
struct Clip {
    phi: Vec<f64>,
    phi_error: f64,
    normal: [f64; 2],
    corners: Vec<Vec3>,
}

/// A piece of a face.
#[derive(Clone, Debug)]
struct Piece {
    face: usize,
    /// Degrees in U and V.
    degrees: [usize; 2],
    /// Homogeneous control points about the origin, V fastest.
    controls: Vec<[f64; 4]>,
    /// The bound on every coefficient's error.
    error: f64,
    /// The Euclidean control points.
    points: Vec<Vec3>,
    /// How far a coordinate of a point of the face may be outside the hull of `points`.
    widening: f64,
    /// `[u0, u1, v0, v1]`.
    uv: [f64; 4],
    /// The trim curves' parts that meet the rectangle.
    parts: Vec<usize>,
    clip: Option<Clip>,
    /// How far the piece is from flat along U and V, and what is left of it beyond its trim, in mm.
    /// They tell which pieces are worth halving.
    bends: [f64; 2],
    sag: f64,
    halves: Option<[usize; 2]>,
}

impl Piece {
    /// The four corners, `[00, 01, 10, 11]` by U then V.
    fn corners(&self) -> Option<[Vec3; 4]> {
        let row = self.degrees[1] + 1;
        let p = |i: usize, j: usize| self.points.get(i * row + j).copied();
        let [du, dv] = self.degrees;
        Some([p(0, 0)?, p(0, dv)?, p(du, 0)?, p(du, dv)?])
    }

    /// The longest side along U and along V.
    fn lengths(&self) -> [f64; 2] {
        self.corners().map_or([0.0; 2], |[a, b, c, d]| {
            [
                a.distance(c).max(b.distance(d)),
                a.distance(b).max(c.distance(d)),
            ]
        })
    }

    fn size(&self) -> f64 {
        let [u, v] = self.lengths();
        u + v
    }
}

#[derive(Clone, Debug)]
enum Kind {
    /// Two nodes' box.
    Group([usize; 2]),
    Piece(Box<Piece>),
    /// A piece proved off its face.
    Off,
}

#[derive(Clone, Debug)]
struct Node {
    low: Vec3,
    high: Vec3,
    kind: Kind,
}

/// A face's facts its pieces need.
#[derive(Clone, Debug)]
struct Face {
    id: FaceId,
    /// Whether the surface's own normal leads out of the material; `None` for a sheet.
    outward: Option<bool>,
    /// How far the face may be from the form its pieces are made of.
    slack: f64,
    /// Whether its trim curves are known.
    trimmed: bool,
    /// The hull of its whole surface, for a round one.
    round: Option<Round>,
}

/// The body a Form is proved clear of, as a tree of pieces about a common origin.
#[derive(Debug)]
pub(super) struct Target {
    pub(super) origin: Point3,
    nodes: Vec<Node>,
    root: usize,
    faces: Vec<Face>,
    parts: Vec<Part>,
    /// The largest tolerance of the body, its edges and its vertices.
    pub(super) tolerance: f64,
    /// Whether the body has material (a sheet has none).
    pub(super) solid: bool,
    /// The largest coordinate about the origin.
    size: f64,
}

/// How a cell and a piece stand.
enum Parting {
    /// A plane keeps them apart as far as asked.
    Clear,
    /// The cell's middle is far enough from all of the piece's round: the cell is to be cut.
    CellBends,
    /// Neither.
    Open,
}

/// What a cell still has to be kept from: a node of the tree and the direction that came
/// nearest to keeping them apart.
pub(super) type Near = (usize, Vec3);

/// The target as seen from a point, to the accuracy asked for. A guide, never a proof.
#[derive(Clone, Copy, Debug)]
pub(super) struct Seen {
    /// The distance from the material, negative inside it (a sheet's is never negative).
    pub(super) distance: f64,
    /// The unit direction in which that distance grows fastest.
    pub(super) away: Vec3,
}

/// The points' box, grown by `by`.
pub(super) fn boxed(points: &[Vec3], by: f64) -> (Vec3, Vec3) {
    let mut low = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut high = -low;
    for p in points {
        low = Vec3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z));
        high = Vec3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z));
    }
    let by = Vec3::new(by, by, by);
    (low - by, high + by)
}

/// The eight corners of a box.
fn box_corners(low: [f64; 3], high: [f64; 3]) -> impl Iterator<Item = Vec3> {
    (0..8).map(move |i| {
        let pick = |bit: i32, axis: usize| {
            let side = if i & bit == 0 { &low } else { &high };
            side.get(axis).copied().unwrap_or(0.0)
        };
        Vec3::new(pick(1, 0), pick(2, 1), pick(4, 2))
    })
}

/// The distance of two boxes, rounded down.
fn apart(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> f64 {
    let corners = |(low, high): (Vec3, Vec3)| (low.to_array(), high.to_array());
    boxes_apart(corners(a), corners(b))
}

/// The part of segment `ab` in the unit square grown by `by`; `None` when it misses.
fn within_square(a: [f64; 2], b: [f64; 2], by: f64) -> Option<[[f64; 2]; 2]> {
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for (p, q) in a.into_iter().zip(b) {
        let d = q - p;
        if d != 0.0 {
            let (s, t) = ((-by - p) / d, (1.0 + by - p) / d);
            from = from.max(s.min(t));
            to = to.min(s.max(t));
        }
    }
    above(to, from)
        .then(|| [from, to].map(|t| [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]))
}

/// `[0, 1]` fractions of `x` in `a..b`.
fn fraction(x: f64, a: f64, b: f64) -> f64 {
    (x - a) / (b - a)
}

impl Target {
    /// The pieces of every face of `b` about `origin`; `None` when a face's surface has no form
    /// whose control points enclose it ([`measurable`]), or a face has no boundary to walk
    /// ([`walked`]). Makes the body's missing UV trim curves.
    pub(super) fn new(k: &Kernel, b: &mut Brep, origin: Point3) -> Result<Option<Self>> {
        match create_missing_uv_trim_curves(k, b) {
            Err(e) if e.is_cancelled() => return Err(e),
            _ => {}
        }
        let mut tolerance = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize).max(b.tolerance());
        for &e in b.edge_list() {
            tolerance = tolerance.max(b.edge(e)?.tolerance);
        }
        for &v in b.vertex_list() {
            tolerance = tolerance.max(b.vertex(v)?.tolerance);
        }
        let mut out = Self {
            origin,
            nodes: Vec::new(),
            root: 0,
            faces: Vec::new(),
            parts: Vec::new(),
            tolerance,
            solid: false,
            size: 0.0,
        };
        let mut solid = false;
        let mut tops = Vec::new();
        for id in b.face_list().to_vec() {
            k.check_cancelled(OP)?;
            let face = b.face(id)?;
            let surface = face
                .surface
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?;
            if !measurable(k, surface)? {
                return Ok(None);
            }
            // A face without a boundary to walk covers all its surface, and the kernel's
            // closest-point measure does not see it: a place too near it is never measured, so
            // looking closer at it would only use up the looks. Such a body is not judged.
            if !walked(b, id)? {
                return Ok(None);
            }
            let (patches, slack) = match pieces_about(k, surface, Some(&face.uv_domain), origin) {
                Err(SolidError::Unsupported { .. }) => return Ok(None),
                made => made?,
            };
            for side in face_side_regions(b, id)?.into_iter().flatten() {
                solid |= region_material(b, side)?;
            }
            let round = {
                let mut points = Vec::new();
                let mut by = 0.0_f64;
                for patch in &patches {
                    let (low, high) = patch.widened_box()?;
                    by = by.max(
                        gamma(8)
                            * Vec3::from_array(low)
                                .length()
                                .max(Vec3::from_array(high).length()),
                    );
                    points.extend(box_corners(low, high));
                }
                let surface = b.face(id)?.surface.as_ref();
                surface.and_then(|s| Round::of(s, origin, &points, by + slack))
            };
            let trims = out.trims(b, id)?;
            let index = out.faces.len();
            out.faces.push(Face {
                id,
                outward: outward_is_natural(b, id),
                slack,
                trimmed: trims.is_some(),
                round,
            });
            let trims = trims.unwrap_or_default();
            let mut leaves = Vec::new();
            for patch in patches {
                let [x, y, z, w] = &patch.h;
                let (du, dv) = w.degrees();
                let controls = x
                    .coefficients()
                    .iter()
                    .zip(y.coefficients())
                    .zip(z.coefficients())
                    .zip(w.coefficients())
                    .map(|(((&x, &y), &z), &w)| [x, y, z, w])
                    .collect();
                let made = out.piece(
                    k,
                    b,
                    index,
                    ([du, dv], controls, patch.err),
                    patch.uv,
                    (&trims, false),
                )?;
                let Some(node) = made else { return Ok(None) };
                if !matches!(node.kind, Kind::Off) {
                    leaves.push(out.add(node));
                }
            }
            if let Some(top) = out.grouped(leaves) {
                tops.push(top);
            }
        }
        out.solid = solid;
        if !solid {
            for face in &mut out.faces {
                face.outward = None;
            }
        }
        out.root = out
            .grouped(tops)
            .ok_or_else(|| SolidError::invalid_input(OP, "a body without faces"))?;
        Ok(Some(out))
    }

    fn add(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// A tree over `leaves`, neighbours along the longest way of their box first; its root.
    fn grouped(&mut self, leaves: Vec<usize>) -> Option<usize> {
        // (built from the top: each set of leaves is halved along its box's longest side, and
        // the groups are filled in from the last made to the first)
        let mut sets = vec![leaves];
        let mut shape: Vec<(usize, Option<[usize; 2]>)> = Vec::new();
        let mut next = 0;
        while let Some(set) = sets.get(next).cloned() {
            next += 1;
            if set.len() <= 1 {
                shape.push((set.first().copied()?, None));
                continue;
            }
            let middle = |i: usize| {
                self.nodes
                    .get(i)
                    .map_or(Vec3::ZERO, |n| (n.low + n.high) * 0.5)
            };
            let middles: Vec<Vec3> = set.iter().map(|&i| middle(i)).collect();
            let (low, high) = boxed(&middles, 0.0);
            let side = high - low;
            let along = move |p: Vec3| {
                if side.x >= side.y && side.x >= side.z {
                    p.x
                } else if side.y >= side.z {
                    p.y
                } else {
                    p.z
                }
            };
            let mut sorted = set;
            sorted.sort_by_erased(|&i, &j| along(middle(i)).total_cmp(&along(middle(j))));
            let upper: Vec<usize> = sorted.iter().copied().skip(sorted.len() / 2).collect();
            sorted.truncate(sorted.len() / 2);
            shape.push((0, Some([sets.len(), sets.len() + 1])));
            sets.push(sorted);
            sets.push(upper);
        }
        let mut made: Vec<usize> = vec![0; shape.len()];
        for (at, (leaf, children)) in shape.iter().enumerate().rev() {
            let node = match children {
                None => *leaf,
                Some([a, b]) => {
                    let (a, b) = (*made.get(*a)?, *made.get(*b)?);
                    let (p, q) = (self.nodes.get(a)?, self.nodes.get(b)?);
                    let (low, high) = boxed(&[p.low, p.high, q.low, q.high], 0.0);
                    self.add(Node {
                        low,
                        high,
                        kind: Kind::Group([a, b]),
                    })
                }
            };
            *made.get_mut(at)? = node;
        }
        made.first().copied()
    }

    /// The parts of face `f`'s UV trim curves; `None` where one is missing or has no hull.
    fn trims(&mut self, b: &Brep, f: FaceId) -> Result<Option<Vec<usize>>> {
        let Some(fu) = b.face(f)?.faceuse else {
            return Ok(None);
        };
        let mut made = Vec::new();
        for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
            for eu in loopuse::edgeuses(b, lu, None, None)? {
                let Some(c) = eu1::uv_trim_curve(b, eu)?.0 else {
                    return Ok(None);
                };
                let Some(segments) = trim_segments(c)? else {
                    return Ok(None);
                };
                for controls in segments {
                    // the extraction's knot insertions, as the surface pieces count them
                    let error = gamma(16 * controls.len()) * largest(&controls);
                    made.push(Part {
                        controls,
                        error,
                        halves: None,
                    });
                }
            }
        }
        let start = self.parts.len();
        self.parts.extend(made);
        Ok(Some((start..self.parts.len()).collect()))
    }

    /// The parts of `parts` that meet rectangle `uv`, cut until none is much longer than it.
    fn meeting(&mut self, parts: &[usize], uv: [f64; 4]) -> Vec<usize> {
        let mut work = parts.to_vec();
        let mut out = Vec::new();
        while let Some(id) = work.pop() {
            let Some(part) = self.parts.get(id) else {
                continue;
            };
            let widening = part.widening(uv);
            let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for [u, v] in part.points() {
                low = [low[0].min(u), low[1].min(v)];
                high = [high[0].max(u), high[1].max(v)];
            }
            let (wide, tall) = (uv[1] - uv[0], uv[3] - uv[2]);
            let (mu, mv) = (widening + UV_MARGIN * wide, widening + UV_MARGIN * tall);
            if high[0] + mu < uv[0]
                || low[0] - mu > uv[1]
                || high[1] + mv < uv[2]
                || low[1] - mv > uv[3]
            {
                continue;
            }
            let long = high[0] - low[0] > 0.5 * wide || high[1] - low[1] > 0.5 * tall;
            let straight = part.controls.len() <= 2;
            let halves = match part.halves {
                _ if !long || straight || self.parts.len() > MAX_NODES => None,
                Some(halves) => Some(halves),
                None => {
                    let [a, b] = part.halved();
                    let at = self.parts.len();
                    self.parts.push(a);
                    self.parts.push(b);
                    if let Some(part) = self.parts.get_mut(id) {
                        part.halves = Some([at, at + 1]);
                    }
                    Some([at, at + 1])
                }
            };
            match halves {
                Some(halves) => work.extend(halves),
                None => out.push(id),
            }
        }
        out
    }

    /// How far a point of the face can be from every piece's bound, beside a trim curve (module
    /// docs).
    fn strip(&self) -> f64 {
        (16.0 * UV_MARGIN * self.size).min(self.tolerance)
    }

    /// Whether trim part `id` does not enter rectangle `uv`: all of it beyond or on one side, as far
    /// as its rounding and [`UV_MARGIN`] can tell, and what that leaves out no wider than
    /// [`Target::strip`]. A fraction `t` of the rectangle is at most `t stretch` mm, along U and V.
    fn beside(&self, id: usize, uv: [f64; 4], stretch: [f64; 2]) -> bool {
        let Some(part) = self.parts.get(id) else {
            return false;
        };
        let widening = part.widening(uv);
        let along = |from: f64, to: f64, stretch: f64, of: fn([f64; 2]) -> f64| {
            let by = widening + UV_MARGIN * (to - from);
            // (the curve is that far again from its points)
            let hidden = 2.0 * by / (to - from);
            above(0.25, hidden)
                && hidden * stretch <= self.strip()
                && (part.points().all(|p| of(p) <= from + by)
                    || part.points().all(|p| of(p) >= to - by))
        };
        along(uv[0], uv[1], stretch[0], |p| p[0]) || along(uv[2], uv[3], stretch[1], |p| p[1])
    }

    /// The piece with these control points over `uv`, `parts` the trim parts that may meet it.
    /// `known` when it is part of a piece no trim meets, so on the face as a whole. `None` for
    /// weights not proved positive.
    fn piece(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        face: usize,
        (degrees, controls, error): ([usize; 2], Vec<[f64; 4]>, f64),
        uv: [f64; 4],
        (parts, known): (&[usize], bool),
    ) -> Result<Option<Node>> {
        // (a face of many patches and trims is long work with no look between: each piece asks)
        k.check_cancelled(OP)?;
        let weight = controls.iter().fold(f64::INFINITY, |m, c| m.min(c[3]));
        let points: Vec<Vec3> = controls
            .iter()
            .map(|&[x, y, z, w]| Vec3::new(x / w, y / w, z / w))
            .collect();
        let size = points
            .iter()
            .flat_map(|p| p.to_array())
            .fold(0.0_f64, |m, x| m.max(x.abs()));
        let facts = self
            .faces
            .get(face)
            .ok_or_else(|| SolidError::invalid_input(OP, "a piece without a face"))?;
        let (id, slack, trimmed) = (facts.id, facts.slack, facts.trimmed);
        let Some(off) = quotient_error(error, weight, size) else {
            return Ok(None);
        };
        // and what the form may be off its definition
        let widening = off + slack;
        if !(widening.is_finite() && size.is_finite()) {
            return Ok(None);
        }
        let (low, high) = boxed(&points, widening);
        self.size = self.size.max(norm1(low).max(norm1(high))).min(f64::MAX);
        let heaviest = controls.iter().fold(0.0_f64, |m, c| m.max(c[3]));
        let across = (high - low).length() * (heaviest + error) / (weight - error);
        let stretch = degrees.map(|d| d as f64 * across);
        let mut piece = Piece {
            face,
            degrees,
            bends: patch_bends(&points, degrees),
            controls,
            error,
            points,
            widening,
            uv,
            parts: if known {
                Vec::new()
            } else {
                self.meeting(parts, uv)
            },
            clip: None,
            sag: 0.0,
            halves: None,
        };
        // Trim curves that only run along the rectangle's sides leave its inside whole, as where
        // none is near: all of it is on the face or none.
        let mut entering = piece.parts.clone();
        entering.retain(|&p| !self.beside(p, uv, stretch));
        if !known && trimmed && entering.is_empty() {
            let middle = Point2::new(0.5 * (uv[0] + uv[1]), 0.5 * (uv[2] + uv[3]));
            if off_face(k, b, id, middle)? {
                return Ok(Some(Node {
                    low,
                    high,
                    kind: Kind::Off,
                }));
            }
            piece.parts.clear();
        }
        if !piece.parts.is_empty() {
            self.clip(k, b, id, &mut piece, (&entering, weight))?;
        }
        Ok(Some(Node {
            low,
            high,
            kind: Kind::Piece(Box::new(piece)),
        }))
    }

    /// Looks for the bound of a trimmed piece's own part (module docs, 1), and how far its trim
    /// is from straight.
    fn clip(
        &self,
        k: &Kernel,
        b: &mut Brep,
        id: FaceId,
        piece: &mut Piece,
        (entering, weight): (&[usize], f64),
    ) -> Result<()> {
        let [u0, u1, v0, v1] = piece.uv;
        if piece.degrees.contains(&0) {
            // (a linear function has no coefficients of degree 0)
            return Ok(());
        }
        // the trim parts in the rectangle's own [0, 1] x [0, 1]
        let mut chords: Vec<(f64, [f64; 2])> = Vec::new();
        let mut hull: Vec<[f64; 2]> = Vec::new();
        let mut runs: Vec<[f64; 2]> = Vec::new();
        let mut margin = UV_MARGIN;
        for part in entering.iter().filter_map(|&p| self.parts.get(p)) {
            let mut points: Vec<[f64; 2]> = part
                .points()
                .map(|[u, v]| [fraction(u, u0, u1), fraction(v, v0, v1)])
                .collect();
            if let [a, b] = points.as_slice() {
                // of a straight part only what is in the rectangle counts
                points = within_square(*a, *b, 0.25).unwrap_or([*a, *b]).to_vec();
            }
            // where the part itself runs in the rectangle: it may begin and end far outside
            let steps = if points.len() == 2 { 1 } else { 4 };
            let along: Vec<[f64; 2]> = (0..=steps)
                .map(|i| part.at(f64::from(i) / f64::from(steps)))
                .map(|[u, v]| [fraction(u, u0, u1), fraction(v, v0, v1)])
                .collect();
            let inside: Vec<[f64; 2]> = along
                .iter()
                .zip(along.iter().skip(1))
                .filter_map(|(a, b)| within_square(*a, *b, 0.0))
                .flatten()
                .collect();
            runs.extend(if inside.is_empty() { along } else { inside });
            let widening = part.widening(piece.uv);
            margin = margin.max(UV_MARGIN + widening / (u1 - u0) + widening / (v1 - v0));
            if let (Some(a), Some(b)) = (points.first(), points.last()) {
                let chord = [b[0] - a[0], b[1] - a[1]];
                let length = (chord[0] * chord[0] + chord[1] * chord[1]).sqrt();
                if length > 0.0 {
                    chords.push((length, [chord[1] / length, -chord[0] / length]));
                }
            }
            hull.extend(points);
        }
        // (a straight part was cut a quarter beyond the rectangle)
        if !above(0.25, margin) || hull.iter().flatten().any(|x| !x.is_finite()) {
            return Ok(());
        }
        chords.sort_by_erased(|a, b| b.0.total_cmp(&a.0));
        // each way across the longest parts: how much of the rectangle it would cut away
        let mut ways: Vec<(f64, f64, [f64; 2])> = Vec::new();
        for &(_, [x, y]) in chords.iter().take(4) {
            for n in [[x, y], [-x, -y]] {
                let h = hull
                    .iter()
                    .map(|q| n[0] * q[0] + n[1] * q[1])
                    .fold(f64::NEG_INFINITY, f64::max)
                    + 4.0 * margin;
                let most = n[0].max(0.0) + n[1].max(0.0);
                if most - h > 1e-6 {
                    ways.push((most - h, h, n));
                }
            }
        }
        ways.sort_by_erased(|a, b| b.0.total_cmp(&a.0));
        for (gain, h, n) in ways.into_iter().take(3) {
            // a point of the part beyond `h`: from its farthest corner half way back to `h`
            let corner = [f64::from(n[0] > 0.0), f64::from(n[1] > 0.0)];
            let inward = [0.5 - corner[0], 0.5 - corner[1]];
            let back = -(n[0] * inward[0] + n[1] * inward[1]);
            let t = if back > 0.0 {
                (0.5 * gain / back).min(1.0)
            } else {
                0.0
            };
            let at = [corner[0] + t * inward[0], corner[1] + t * inward[1]];
            if !above(n[0] * at[0] + n[1] * at[1], h) {
                continue;
            }
            let uv = Point2::new(u0 + at[0] * (u1 - u0), v0 + at[1] * (v1 - v0));
            if !off_face(k, b, id, uv)? {
                continue;
            }
            let [du, dv] = piece.degrees.map(|d| d as f64);
            let row = piece.degrees[1] + 1;
            let phi_at = |x: f64, y: f64| h - n[0] * x - n[1] * y;
            let mut phi = Vec::new();
            for i in 0..=piece.degrees[0] {
                for j in 0..row {
                    let w = piece.controls.get(i * row + j).map_or(weight, |c| c[3]);
                    phi.push(phi_at(i as f64 / du, j as f64 / dv) * weight / w);
                }
            }
            // |phi| <= 4 + |h| and weight / w <= 1; its rounding, and the weights' error
            let size = 4.0 + h.abs();
            let phi_error = size * (gamma(10) + piece.error / (weight - piece.error)) * 2.0;
            let Some([p00, p01, p10, p11]) = piece.corners() else {
                return Ok(());
            };
            let on = |x: f64, y: f64| {
                (p00 * (1.0 - y) + p01 * y) * (1.0 - x) + (p10 * (1.0 - y) + p11 * y) * x
            };
            let [long_u, long_v] = piece.lengths();
            // how far an end of the cut is from the trim: past a corner of it the cut goes on
            let from_trim = |p: [f64; 2]| {
                let off =
                    |q: &[f64; 2]| (p[0] - q[0]).abs() * long_u + (p[1] - q[1]).abs() * long_v;
                runs.iter().map(off).fold(f64::INFINITY, f64::min)
            };
            let square = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
            let (mut corners, mut past) = (Vec::new(), 0.0_f64);
            for (a, b) in square.iter().zip(square.iter().cycle().skip(1)) {
                let (fa, fb) = (phi_at(a[0], a[1]), phi_at(b[0], b[1]));
                if fa >= 0.0 {
                    corners.push(on(a[0], a[1]));
                }
                if fa * fb < 0.0 {
                    let t = fa / (fa - fb);
                    let end = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
                    corners.push(on(end[0], end[1]));
                    past = past.max(from_trim(end));
                }
            }
            let lowest = runs
                .iter()
                .map(|q| n[0] * q[0] + n[1] * q[1])
                .fold(h, f64::min);
            piece.sag = past + (h - lowest) * (n[0].abs() * long_u + n[1].abs() * long_v);
            if !corners.is_empty() {
                piece.clip = Some(Clip {
                    phi,
                    phi_error,
                    normal: n,
                    corners,
                });
            }
            return Ok(());
        }
        Ok(())
    }

    /// A piece's halves, made once; `None` when the tree is full or a half has no bound.
    fn halves(&mut self, k: &Kernel, b: &mut Brep, at: usize) -> Result<Option<[usize; 2]>> {
        let Some(Node {
            kind: Kind::Piece(piece),
            ..
        }) = self.nodes.get(at)
        else {
            return Ok(None);
        };
        if piece.halves.is_some() || self.nodes.len() >= MAX_NODES {
            return Ok(piece.halves);
        }
        let piece = piece.clone();
        let [bend_u, bend_v] = piece.bends;
        let [long_u, long_v] = piece.lengths();
        let across_u = if piece.parts.is_empty() && bend_u != bend_v {
            bend_u > bend_v
        } else {
            long_u >= long_v
        };
        let row = piece.degrees[1] + 1;
        let (mut low, mut high) = (piece.controls.clone(), piece.controls.clone());
        let lines: Vec<Vec<usize>> = if across_u {
            (0..row)
                .map(|j| (0..=piece.degrees[0]).map(|i| i * row + j).collect())
                .collect()
        } else {
            (0..=piece.degrees[0])
                .map(|i| (0..row).map(|j| i * row + j).collect())
                .collect()
        };
        let mut error = piece.error;
        for line in lines {
            let whole: Vec<[f64; 4]> = line
                .iter()
                .filter_map(|&i| piece.controls.get(i).copied())
                .collect();
            let (lower, upper) = halves(&whole);
            for ((&i, lower), upper) in line.iter().zip(lower).zip(upper) {
                if let (Some(a), Some(b)) = (low.get_mut(i), high.get_mut(i)) {
                    (*a, *b) = (lower, upper);
                }
            }
            error = error.max(halved_error(&whole, whole.len(), piece.error));
        }
        let [u0, u1, v0, v1] = piece.uv;
        let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let rectangles = if across_u {
            [[u0, um, v0, v1], [um, u1, v0, v1]]
        } else {
            [[u0, u1, v0, vm], [u0, u1, vm, v1]]
        };
        let known = piece.parts.is_empty();
        let mut made = [0; 2];
        for ((slot, controls), uv) in made.iter_mut().zip([low, high]).zip(rectangles) {
            let node = self.piece(
                k,
                b,
                piece.face,
                (piece.degrees, controls, error),
                uv,
                (&piece.parts, known),
            )?;
            let Some(node) = node else { return Ok(None) };
            *slot = self.add(node);
        }
        if let Some(Node {
            kind: Kind::Piece(piece),
            ..
        }) = self.nodes.get_mut(at)
        {
            piece.halves = Some(made);
        }
        Ok(Some(made))
    }

    /// The whole target, for a cell nothing is known of.
    pub(super) fn all(&self) -> Vec<Near> {
        vec![(self.root, Vec3::ZERO)]
    }

    /// The nodes of `near` that are not proved at least `want` from every point of the hull of
    /// `points` (each within `error` a coordinate, a cell bent by about `bend`). A node proved
    /// that far is gone for good: it holds its faces' points and the hull the cell's. Pieces
    /// looser than the cell are halved on the way.
    pub(super) fn not_clear(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        (points, error, bend): (&[Vec3], f64, f64),
        near: &[Near],
        (want, fine): (f64, f64),
    ) -> Result<Vec<Near>> {
        let cell = boxed(points, error);
        let size = (cell.1 - cell.0).length();
        // (the boxes have the points' errors, and not the strip beside a trim, module docs)
        let boxes = want + self.strip();
        let mut work = near.to_vec();
        let mut kept = Vec::new();
        let mut visited = 0_usize;
        while let Some((at, hint)) = work.pop() {
            // (one look can walk many nodes of the tree without a solve that would ask)
            if visited % POLL_EVERY == 0 {
                k.check_cancelled(OP)?;
            }
            visited += 1;
            let Some(node) = self.nodes.get(at) else {
                continue;
            };
            if apart(cell, (node.low, node.high)) >= boxes {
                continue;
            }
            let (loose, direction) = match &node.kind {
                Kind::Off => continue,
                Kind::Group(children) => {
                    work.extend(children.iter().map(|&c| (c, hint)));
                    continue;
                }
                Kind::Piece(piece) => {
                    let (parting, direction) = self.separated(points, error, piece, want, hint);
                    match parting {
                        Parting::Clear => continue,
                        Parting::CellBends => {
                            kept.push((at, direction));
                            continue;
                        }
                        Parting::Open => {}
                    }
                    let bent = piece.bends[0] + piece.bends[1];
                    let loose = if piece.parts.is_empty() || piece.clip.is_some() {
                        bent + piece.sag > bend.max(fine)
                    } else {
                        piece.size() >= size
                    };
                    (loose, direction)
                }
            };
            let halves = if loose { self.halves(k, b, at)? } else { None };
            match halves {
                Some(halves) => work.extend(halves.iter().map(|&h| (h, direction))),
                None => kept.push((at, direction)),
            }
        }
        Ok(kept)
    }

    /// What is taken off a gap of `want` between a cell and `piece`, for each coordinate of a unit
    /// direction: what the cell's points and the piece's may be off, the strip beside a trim
    /// curve that can hide from its clip (module docs), and the products' rounding.
    fn taken_off(&self, piece: &Piece, error: f64, want: f64) -> f64 {
        let off = error + piece.widening;
        off + self.strip() + gamma(40) * (self.size + off + want)
    }

    /// Whether a plane keeps the hull of `points` at least `want` from `piece`'s part of its face,
    /// and the best direction found. Along a direction each of three bounds of the part holds:
    /// its control points' hull, its trimmed hull (module docs) and its round's ([`Round`]).
    fn separated(
        &self,
        points: &[Vec3],
        error: f64,
        piece: &Piece,
        want: f64,
        hint: Vec3,
    ) -> (Parting, Vec3) {
        let slack = |u: Vec3| norm1(u) * self.taken_off(piece, error, want);
        // a gap along u is a distance of gap / |u|
        let enough = |gap: f64, u: Vec3| {
            let length = u.length() * (1.0 + gamma(4));
            length > 0.0 && (gap - slack(u)) / length * (1.0 - gamma(2)) >= want
        };
        let most = 1.8 * slack(Vec3::X);
        let round = self.faces.get(piece.face).and_then(|f| f.round.as_ref());
        let round_gap = |u: Vec3| {
            round.map_or(f64::NEG_INFINITY, |r| {
                let low = points
                    .iter()
                    .map(|p| p.dot(u))
                    .fold(f64::INFINITY, f64::min);
                low - r.reach(u)
            })
        };
        let parts = |u: Vec3| {
            u.length_squared() > 0.0
                && (enough(gap(points, &piece.points, u), u)
                    || enough(round_gap(u), u)
                    || piece
                        .clip
                        .as_ref()
                        .is_some_and(|clip| enough(clipped_gap(points, piece, clip, u), u)))
        };
        if parts(hint) {
            return (Parting::Clear, hint);
        }
        // from outside a round the direction to try is away from it; where its nearest point is
        // one of the piece's, what is then missing is the cell's own bend, and no smaller piece
        // would help
        if let Some(round) = round {
            let middle = points.iter().fold(Vec3::ZERO, |sum, &p| sum + p) / points.len() as f64;
            if let Some((foot, on_surface)) = round.nearest(middle) {
                let off = middle - foot;
                let u = off.normalized().unwrap_or(Vec3::ZERO);
                if parts(u) {
                    return (Parting::Clear, u);
                }
                let by = piece.widening + piece.bends[0] + piece.bends[1];
                let (low, high) = boxed(&piece.points, by);
                let of_piece = on_surface
                    && foot.x >= low.x
                    && foot.y >= low.y
                    && foot.z >= low.z
                    && foot.x <= high.x
                    && foot.y <= high.y
                    && foot.z <= high.z;
                if of_piece && piece.parts.is_empty() && off.length() >= want + most {
                    return (Parting::CellBends, u);
                }
            }
        }
        let (_, direction) = between(points, &piece.points, want + most, hint);
        if parts(direction) {
            return (Parting::Clear, direction);
        }
        if let Some(clip) = &piece.clip {
            // (the best direction, not the first that is enough for the corners: the bound along it
            // is looser than they are)
            let (_, toward) = between(points, &clip.corners, f64::INFINITY, hint);
            let parting = if parts(toward) {
                Parting::Clear
            } else {
                Parting::Open
            };
            return (parting, toward);
        }
        (Parting::Open, direction)
    }

    /// The target as seen from `x`. Pieces wait by a lower bound of their distance; the nearest
    /// point of one that bends little is found on it or on the trim curves that cross it
    /// ([`Target::foot`]), so the distance is that of a point of the target. At an edge two faces
    /// are as near, and the one seen most squarely tells the side.
    pub(super) fn seen(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        x: Vec3,
        accuracy: f64,
    ) -> Result<Option<Seen>> {
        let as_near = 0.1 * accuracy + 2.0 * self.tolerance;
        let mut heap = BinaryHeap::from([Nearest {
            distance: 0.0,
            node: self.root,
        }]);
        // the feet as near as the nearest so far, and its distance
        let mut feet: Vec<(f64, f64, Seen)> = Vec::new();
        let mut least: Option<f64> = None;
        let mut visited = 0_usize;
        while let Some(next) = heap.pop() {
            if least.is_some_and(|d| next.distance > d + as_near) {
                break;
            }
            if visited % POLL_EVERY == 0 {
                k.check_cancelled(OP)?;
            }
            visited += 1;
            let Some(node) = self.nodes.get(next.node) else {
                continue;
            };
            let children = match &node.kind {
                Kind::Off => continue,
                Kind::Group(children) => *children,
                Kind::Piece(piece) => match self.foot(k, b, piece, x, next.distance, accuracy)? {
                    Footing::At(foot) => {
                        let outward = self.faces.get(piece.face).and_then(|f| f.outward);
                        let normal = foot.along[0].cross(foot.along[1]).normalized();
                        let found = look(x, foot.at, normal, outward);
                        let nearest = least.map_or(found.0, |d| d.min(found.0));
                        least = Some(nearest);
                        feet.push(found);
                        feet.retain(|foot| foot.0 <= nearest + as_near);
                        continue;
                    }
                    Footing::None => continue,
                    Footing::Halve => match self.halves(k, b, next.node)? {
                        Some(halves) => halves,
                        // (the tree is full: this piece is seen no closer)
                        None => return Ok(None),
                    },
                },
            };
            for child in children {
                let Some(node) = self.nodes.get(child) else {
                    continue;
                };
                let boxes = apart((x, x), (node.low, node.high));
                let distance = match &node.kind {
                    Kind::Piece(piece) if least.is_none_or(|d| boxes <= d + as_near) => {
                        // (of a trimmed piece its part of the face, as flat as it is: what sticks
                        // out past an edge is nearer than the edge and would all be looked at)
                        let (points, bend) = match &piece.clip {
                            Some(clip) => (&clip.corners, piece.bends[0] + piece.bends[1]),
                            None => (&piece.points, 0.0),
                        };
                        boxes.max(between(&[x], points, f64::INFINITY, Vec3::ZERO).0 - bend)
                    }
                    _ => boxes,
                };
                heap.push(Nearest {
                    distance,
                    node: child,
                });
            }
        }
        Ok(told(&feet, as_near))
    }

    /// The point of `piece`'s part of its face nearest `x`: on the piece where the face has it,
    /// else on the trim curves that cross it.
    fn foot(
        &self,
        k: &Kernel,
        b: &mut Brep,
        piece: &Piece,
        x: Vec3,
        bound: f64,
        accuracy: f64,
    ) -> Result<Footing> {
        let bend = piece.bends[0] + piece.bends[1];
        let tiny = piece.size() <= accuracy;
        if !tiny && (bend > (0.1 * piece.size()).max(accuracy) || piece.parts.len() > MAX_TRIMS) {
            return Ok(Footing::Halve);
        }
        let patch = patch(&piece.controls, piece.degrees);
        let Some(inner) = nearest(&patch, x) else {
            return Ok(Footing::None);
        };
        if piece.parts.is_empty() {
            // (much farther than the hull's bound allows: another place of it may be nearer)
            return Ok(
                if tiny || inner.at.distance(x) <= bound + 2.0 * bend + accuracy {
                    Footing::At(inner)
                } else {
                    Footing::Halve
                },
            );
        }
        let [u0, u1, v0, v1] = piece.uv;
        let uv = Point2::new(u0 + inner.uv[0] * (u1 - u0), v0 + inner.uv[1] * (v1 - v0));
        let facts = self.faces.get(piece.face);
        if let Some(face) = facts {
            if !off_face(k, b, face.id, uv)? {
                return Ok(Footing::At(inner));
            }
        }
        let found = piece
            .parts
            .iter()
            .filter_map(|&p| self.parts.get(p))
            .filter_map(|part| trim_foot(&patch, part, piece.uv, x))
            .min_by(|a, b| a.at.distance(x).total_cmp(&b.at.distance(x)));
        Ok(found.map_or(Footing::None, Footing::At))
    }
}

/// The point nearest `x` of trim part `part` on the patch over `uv`, on the stretches of the part
/// that are within the patch. A part can go on past the patch (a straight one is never cut to
/// it), and there the patch's own polynomial is no longer the face: no foot is looked for there,
/// and none is found on a part that only passes the patch by.
fn trim_foot(patch: &EvalSurface, part: &Part, uv: [f64; 4], x: Vec3) -> Option<Foot> {
    let [u0, u1, v0, v1] = uv;
    let on = |t: f64| {
        let [u, v] = part.at(t);
        [fraction(u, u0, u1), fraction(v, v0, v1)]
    };
    if part.controls.len() <= 2 {
        // (a segment, of any length and with any weights: its stretch in the square is the
        // chord's, walked evenly)
        let [p, q] = within_square(on(0.0), on(1.0), UV_MARGIN)?;
        let chord = |t: f64| [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])];
        if !in_square(chord(0.5)) {
            return None;
        }
        return nearest_on(patch, x, chord);
    }
    // (a curved part can leave the patch and come back: the nearest foot of its stretches)
    stretches_in_square(&on)
        .into_iter()
        .filter_map(|[from, to]| nearest_on(patch, x, |t| on(from + (to - from) * t)))
        .min_by(|a, b| a.at.distance(x).total_cmp(&b.at.distance(x)))
}

/// Whether a place of a patch is in its unit square, grown by [`UV_MARGIN`].
fn in_square(place: [f64; 2]) -> bool {
    let side = -UV_MARGIN..=1.0 + UV_MARGIN;
    place.iter().all(|x| side.contains(x))
}

/// The stretches of a curve `on` (over `0..=1`) in the unit square ([`in_square`]), each by the
/// parameters it is between; none where the curve is not in it. The curve is one
/// [`Target::meeting`] has cut to about the square's size: it is looked at in sixteenths, and
/// where it comes in and goes out is found by halving. A way out and back between two of those
/// steps is not seen; a foot there only guides the search.
fn stretches_in_square(on: &impl Fn(f64) -> [f64; 2]) -> Vec<[f64; 2]> {
    // the parameter between `out` (not in the square) and `at` (in it) where the curve crosses
    let crossing = |mut out: f64, mut at: f64| {
        for _ in 0..40 {
            let middle = 0.5 * (out + at);
            if in_square(on(middle)) {
                at = middle;
            } else {
                out = middle;
            }
        }
        at
    };
    let mut stretches: Vec<[f64; 2]> = Vec::new();
    // the step before, and whether the curve was in the square there
    let (mut last, mut within) = (0.0, false);
    for step in 0..=16 {
        let t = f64::from(step) / 16.0;
        let inside = in_square(on(t));
        if inside && !within {
            let from = if step == 0 { 0.0 } else { crossing(last, t) };
            stretches.push([from, 1.0]);
        } else if within && !inside {
            if let Some(stretch) = stretches.last_mut() {
                stretch[1] = crossing(t, last);
            }
        }
        (last, within) = (t, inside);
    }
    stretches
}

/// Where a piece is nearest a point.
enum Footing {
    At(Foot),
    /// It is to be halved first: it bends much, or much of a trim crosses it.
    Halve,
    /// The face has nothing of it.
    None,
}

/// The most trim parts a piece is looked at with.
const MAX_TRIMS: usize = 4;

/// How `x` sees a point `foot` of a face with this normal: its distance, how squarely it looks at
/// the face, and the signed distance with the way it grows.
fn look(x: Vec3, foot: Vec3, normal: Option<Vec3>, outward: Option<bool>) -> (f64, f64, Seen) {
    let off = x - foot;
    let distance = off.length();
    let (Some(natural), Some(normal)) = (outward, normal) else {
        let away = off.normalized().or(normal).unwrap_or(Vec3::Z);
        return (distance, distance, Seen { distance, away });
    };
    let normal = if natural { normal } else { -normal };
    let side = off.dot(normal);
    let (signed, away) = if side < 0.0 {
        (-distance, -off)
    } else {
        (distance, off)
    };
    let away = away.normalized().unwrap_or(normal);
    (
        distance,
        side.abs(),
        Seen {
            distance: signed,
            away,
        },
    )
}

/// What `feet` (each [`look`]'s distance, how squarely it is seen, and what it sees) tell of the
/// target: the nearest one's distance, with the side and the direction of the foot seen most
/// squarely among those within `as_near` of that distance (the first of them where two are
/// seen alike). So the side and the direction told are always a foot's that is as near as the
/// nearest, however the feet came. `None` without feet.
fn told(feet: &[(f64, f64, Seen)], as_near: f64) -> Option<Seen> {
    let least = feet.iter().map(|foot| foot.0).fold(f64::INFINITY, f64::min);
    let mut best: Option<&(f64, f64, Seen)> = None;
    for foot in feet.iter().filter(|foot| foot.0 <= least + as_near) {
        if best.is_none_or(|b| foot.1 > b.1) {
            best = Some(foot);
        }
    }
    best.map(|(_, _, seen)| Seen {
        distance: if seen.distance < 0.0 { -least } else { least },
        ..*seen
    })
}

/// A node waiting in [`Target::seen`], nearest first.
struct Nearest {
    distance: f64,
    node: usize,
}
impl PartialEq for Nearest {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Nearest {}
impl PartialOrd for Nearest {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Nearest {
    fn cmp(&self, o: &Self) -> Ordering {
        // (then by node, so the order is one)
        o.distance
            .total_cmp(&self.distance)
            .then_with(|| o.node.cmp(&self.node))
    }
}

/// The gap along `u` between `points` and a trimmed piece's part of its face (module docs, 2),
/// the largest over the factors `l` tried. Over a rectangle the bound of a
/// linear function can be least only where the factor cancels its slope across the trim, along
/// U or along V.
fn clipped_gap(points: &[Vec3], piece: &Piece, clip: &Clip, u: Vec3) -> f64 {
    let Some([a, b, c, d]) = piece.corners() else {
        return f64::NEG_INFINITY;
    };
    let slope = [
        u.dot((c + d) - (a + b)) * 0.5,
        u.dot((b + d) - (a + c)) * 0.5,
    ];
    let [n0, n1] = clip.normal;
    let low = points
        .iter()
        .map(|p| p.dot(u))
        .fold(f64::INFINITY, f64::min);
    [slope[0] * n0 + slope[1] * n1, slope[0] / n0, slope[1] / n1]
        .into_iter()
        .filter(|&l| (0.0..1e12).contains(&l))
        .map(|l| {
            let high = piece
                .points
                .iter()
                .zip(&clip.phi)
                .map(|(p, phi)| p.dot(u) + l * phi)
                .fold(f64::NEG_INFINITY, f64::max);
            low - high - l * clip.phi_error
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Whether face `id` is proved not to have `uv`: its boundary walked ([`walked`]) and the point
/// classified neither on the face nor near its boundary. A classification that fails proves
/// nothing, and neither does one of a face whose boundary decides nothing: the piece asked about
/// is then kept whole. ([`Target::new`] takes no body with such a face; this holds on its own.)
fn off_face(k: &Kernel, b: &mut Brep, id: FaceId, uv: Point2) -> Result<bool> {
    if !walked(b, id)? {
        return Ok(false);
    }
    match face_classify_uv(k, b, id, uv) {
        Ok(class) => Ok(class == PointClassType::Unknown),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// Whether the classifier's `Unknown` for a point of face `id` is an answer: the point outside
/// the outer loop or in a hole, found by walking a loop's edges. `Unknown` is also what the
/// classifier starts from and leaves where it decides nothing: for a face without loops (a whole
/// sphere or torus), and for one whose outer loop is a vertex alone, which contains no point
/// whatever the face covers. Those faces have no outside to prove.
fn walked(b: &Brep, id: FaceId) -> Result<bool> {
    if face_p2::loops(b, id, false, None)?.is_empty() {
        return Ok(false);
    }
    for l in face_p2::outer_loops(b, id)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            return Ok(false);
        };
        if loopuse::edgeuses(b, lu, None, None)?.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_kernel::math::det;
    use solidcore_kernel::primitive::api_primitives::{create_box, create_cylinder};

    /// Cubic rows 2^20 mm out in steps of 2^-32, halved: their halves are off the exact ones, and
    /// by no more than [`halved_error`] allows.
    #[test]
    fn halving_is_off_by_no_more_than_its_allowance() {
        // the points are whole multiples of 2^-32: in units of 2^-43 all three levels of means are
        // whole numbers
        let two = |n: i32| det::powi(2.0, n);
        let exact = |x: f64| (x * two(43)) as i128;
        let mut worst = 0.0_f64;
        for k in 1..=200 {
            let row: Vec<[f64; 1]> = (0..4)
                .map(|i| [two(20) + f64::from(k * (7 * i + 3) % 97) * two(-32)])
                .collect();
            let (lower, upper) = halves(&row);
            let mut level: Vec<i128> = row.iter().map(|p| exact(p[0])).collect();
            let (mut left, mut right) = (Vec::new(), Vec::new());
            while let (Some(&first), Some(&last)) = (level.first(), level.last()) {
                left.push(first);
                right.push(last);
                level = level.windows(2).map(|w| (w[0] + w[1]) / 2).collect();
            }
            right.reverse();
            let allowed = halved_error(&row, row.len(), 0.0);
            for (made, exact_one) in lower.iter().chain(&upper).zip(left.iter().chain(&right)) {
                let off = (exact(made[0]) - exact_one).abs() as f64 / two(43);
                assert!(off <= allowed, "{k}: {off} {allowed}");
                worst = worst.max(off);
            }
        }
        assert!(worst > 0.0, "nothing was rounded");
    }

    /// Two controls at the smallest positive number: both halves round to 0, so the join is at 0
    /// where the exact one is at that number. The allowance covers it, which no share of the
    /// controls' size does.
    #[test]
    fn halving_what_underflows_is_within_its_allowance() {
        let least = f64::from_bits(1);
        let (lower, upper) = halves(&[[least]; 2]);
        assert_eq!((lower, upper), (vec![[least], [0.0]], vec![[0.0], [least]]));
        let allowed = halved_error(&[[least]; 2], 2, 0.0);
        assert!(allowed >= least, "{allowed:e}");
        assert!(allowed <= 4.0 * least, "{allowed:e}");
    }

    /// Three feet, each nearer than the one before: 1, 0.95 and 0.88 mm, seen 0.9, 0.5 and 0.3
    /// squarely, the middle one from inside. Within 0.1 mm of the nearest are the last two, so
    /// the side and the way told are the middle one's, the squarer of them. (The first one's
    /// were told with the distance 0.88, though it is 0.12 mm farther.)
    #[test]
    fn what_is_told_of_the_target_is_a_foot_as_near_as_the_nearest() {
        let foot = |distance: f64, square: f64, signed: f64, away: Vec3| {
            let seen = Seen {
                distance: signed,
                away,
            };
            (distance, square, seen)
        };
        let feet = [
            foot(1.0, 0.9, 1.0, Vec3::X),
            foot(0.95, 0.5, -0.95, Vec3::Y),
            foot(0.88, 0.3, 0.88, Vec3::Z),
        ];
        let seen = told(&feet, 0.1).unwrap();
        assert_eq!((seen.distance, seen.away), (-0.88, Vec3::Y));
        // all three as near as each other: the squarest, the first
        let seen = told(&feet, 0.2).unwrap();
        assert_eq!((seen.distance, seen.away), (0.88, Vec3::X));
        // none as near as the nearest but itself
        let seen = told(&feet, 0.01).unwrap();
        assert_eq!((seen.distance, seen.away), (0.88, Vec3::Z));
        assert!(told(&[], 0.1).is_none());
    }

    /// The flat patch over the unit square and a straight trim across it at v = 0.5 that goes
    /// on past it, from u = -1 to u = 2. Seen from over (-0.5, 0.25), the trim's nearest point
    /// is at u = -0.5, where the patch is not the face; of its stretch on the patch it is the
    /// end at u = 0. A trim that passes the patch by has no foot on it, and a curved one is
    /// kept to the patch as well.
    #[test]
    fn a_trims_foot_is_on_its_stretch_within_the_patch() {
        // (V fastest: (u, v) = (0, 0), (0, 1), (1, 0), (1, 1))
        let flat = [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
        ];
        let patch = patch(&flat, [1, 1]);
        let part = |controls: &[[f64; 2]]| Part {
            controls: controls.iter().map(|&[u, v]| [u, v, 1.0]).collect(),
            error: 0.0,
            halves: None,
        };
        let unit = [0.0, 1.0, 0.0, 1.0];
        let x = Vec3::new(-0.5, 0.25, 1.0);
        let across = part(&[[-1.0, 0.5], [2.0, 0.5]]);
        let foot = trim_foot(&patch, &across, unit, x).unwrap();
        assert!(
            foot.at.distance(Vec3::new(0.0, 0.5, 0.0)) < 1e-7,
            "{foot:?}"
        );
        // from over the patch the foot is where it was: straight below, on the trim
        let over = Vec3::new(0.25, 0.4, 1.0);
        let foot = trim_foot(&patch, &across, unit, over).unwrap();
        assert!(
            foot.at.distance(Vec3::new(0.25, 0.5, 0.0)) < 1e-7,
            "{foot:?}"
        );
        let beside = part(&[[-1.0, 2.0], [2.0, 2.0]]);
        assert!(trim_foot(&patch, &beside, unit, x).is_none());
        // a quadratic along v = 0.25 from u = -1 to u = 2: on the patch from t = 1/3 to 2/3
        let curved = part(&[[-1.0, 0.25], [0.5, 0.25], [2.0, 0.25]]);
        let foot = trim_foot(&patch, &curved, unit, x).unwrap();
        assert!(
            foot.at.distance(Vec3::new(0.0, 0.25, 0.0)) < 1e-6,
            "{foot:?}"
        );
        let foot = trim_foot(&patch, &curved, unit, over).unwrap();
        assert!(
            foot.at.distance(Vec3::new(0.25, 0.25, 0.0)) < 1e-6,
            "{foot:?}"
        );
    }

    /// A quadratic trim that leaves the patch and comes back: with the controls (0.875, 0.25),
    /// (1.375, 0.5), (0.875, 0.75) it is at u = 0.875 + t (1 - t), v = 0.25 + t / 2, so past
    /// u = 1 between t = 1/2 -+ sqrt(1/8). Seen from over its middle at (1.125, 0.5), where the
    /// patch is not the face, the nearest points of its two stretches on the patch are their
    /// ends at u = 1, v = 1/2 -+ sqrt(1/32), as far as each other; from over (1.125, 0.75) the
    /// upper one is nearer.
    #[test]
    fn a_trim_that_leaves_the_patch_and_comes_back_has_no_foot_outside_it() {
        let flat = [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
        ];
        let patch = patch(&flat, [1, 1]);
        let bulge = Part {
            controls: vec![[0.875, 0.25, 1.0], [1.375, 0.5, 1.0], [0.875, 0.75, 1.0]],
            error: 0.0,
            halves: None,
        };
        let unit = [0.0, 1.0, 0.0, 1.0];
        let end = 0.176_776_695;
        let foot = trim_foot(&patch, &bulge, unit, Vec3::new(1.125, 0.5, 1.0)).unwrap();
        let [x, y, z] = foot.at.to_array();
        assert!(
            (x - 1.0).abs() < 1e-6 && ((y - 0.5).abs() - end).abs() < 1e-6 && z == 0.0,
            "{foot:?}"
        );
        let foot = trim_foot(&patch, &bulge, unit, Vec3::new(1.125, 0.75, 1.0)).unwrap();
        assert!(
            foot.at.distance(Vec3::new(1.0, 0.5 + end, 0.0)) < 1e-6,
            "{foot:?}"
        );
    }

    /// A cylinder seen from beside its rim, over its end, along its side and from inside: the
    /// distance, its sign and the way out by hand.
    #[test]
    fn the_target_is_seen_with_its_distance_and_side() {
        let mut k = Kernel::default();
        let b = &mut create_cylinder(&mut k, Vec3::new(0.0, 0.0, -12.0), 10.0, 24.0).unwrap();
        let mut target = Target::new(&k, b, Vec3::ZERO).unwrap().unwrap();
        for (x, distance, away) in [
            ((13.0, 0.0, 11.99), 3.0, (1.0, 0.0, 0.0)),
            ((0.0, 13.0, 16.0), 5.0, (0.0, 0.6, 0.8)),
            ((-9.0, 0.0, 14.0), 2.0, (0.0, 0.0, 1.0)),
            ((6.0, 8.0, 0.0), 0.0, (0.6, 0.8, 0.0)),
            ((6.6, 8.8, 3.0), 1.0, (0.6, 0.8, 0.0)),
            ((-5.4, 7.2, 1.0), -1.0, (-0.6, 0.8, 0.0)),
            ((1.0, 2.0, 11.0), -1.0, (0.0, 0.0, 1.0)),
        ] {
            let x = Vec3::new(x.0, x.1, x.2);
            let seen = target.seen(&k, b, x, 1e-4).unwrap().unwrap();
            assert!((seen.distance - distance).abs() < 2e-4, "{x:?} {seen:?}");
            let away = Vec3::new(away.0, away.1, away.2);
            assert!(seen.away.distance(away) < 1e-2, "{x:?} {seen:?}");
        }
    }

    #[test]
    fn every_allowance_is_taken_off_a_gap() {
        let mut k = Kernel::default();
        let b = &mut create_box(&mut k, Vec3::ZERO, 100.0, 100.0, 100.0).unwrap();
        let target = Target::new(&k, b, Vec3::ZERO).unwrap().unwrap();
        let piece = target.nodes.iter().find_map(|n| match &n.kind {
            Kind::Piece(piece) => Some(piece.as_ref().clone()),
            _ => None,
        });
        let mut piece = piece.unwrap();
        piece.widening = 0.25;
        // its far corner's coordinates sum to 300 mm: a strip of 16 billionths of that, below the
        // body's tolerance of 1e-5 mm, and roundings far below it
        let off = target.taken_off(&piece, 0.5, 1.0);
        assert!((0.75 + 4.8e-6..0.75 + 4.9e-6).contains(&off), "{off}");
    }

    /// The wall of a cylinder (radius 25, height 40) has its middle: a point of the wall is not
    /// off it. With its loops taken out, as the one face of a whole sphere or torus may come
    /// without any, the classifier answers "unknown" for every point of it. That is no proof
    /// that the point is off the face (it was taken for one, and the wall left out of the tree).
    #[test]
    fn a_face_without_loops_has_no_outside() {
        use solidcore_kernel::topology::face::p1::remove_loop;
        let mut k = Kernel::default();
        let b = &mut create_cylinder(&mut k, Vec3::ZERO, 25.0, 40.0).unwrap();
        let target = Target::new(&k, b, Vec3::ZERO).unwrap().unwrap();
        // the wall is the face whose pieces rise (an end's lie at one height)
        let found = target.nodes.iter().find_map(|n| match &n.kind {
            Kind::Piece(piece) => {
                let [u0, u1, v0, v1] = piece.uv;
                let uv = Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1));
                let (low, high) = piece
                    .points
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| {
                        (l.min(p.z), h.max(p.z))
                    });
                (high - low > 1.0).then_some((target.faces[piece.face].id, uv))
            }
            _ => None,
        });
        let (wall, uv) = found.expect("a piece of the wall");
        assert!(walked(b, wall).unwrap());
        assert!(!off_face(&k, b, wall, uv).unwrap());
        for l in face_p2::loops(b, wall, false, None).unwrap() {
            remove_loop(b, wall, l).unwrap();
        }
        assert!(!walked(b, wall).unwrap());
        assert!(!off_face(&k, b, wall, uv).unwrap());
        // and a body with such a face is not a target
        assert!(Target::new(&k, b, Vec3::ZERO).unwrap().is_none());
    }

    /// A trim curve on the side of a piece off the face leaves the piece out only where no more
    /// than the strip can hide between the two. With weights 1 and 1e9 a fraction of 2e-9 of the
    /// rectangle is 2e-9 * 1e9 / (1 + 2) = 2/3 of the piece; with an error of a millionth of the
    /// rectangle 2e-6 of 10 mm is above the 4.8e-6 mm taken off.
    #[test]
    fn a_piece_beside_a_trim_is_left_out_only_where_nothing_can_hide() {
        let mut k = Kernel::default();
        let b = &mut create_box(&mut k, Vec3::ZERO, 100.0, 100.0, 100.0).unwrap();
        let mut target = Target::new(&k, b, Vec3::ZERO).unwrap().unwrap();
        let found = target.nodes.iter().find_map(|n| match &n.kind {
            Kind::Piece(piece) => Some((piece.face, piece.uv)),
            _ => None,
        });
        let (face, [u0, u1, v0, v1]) = found.unwrap();
        let beyond = [u1, u1 + (u1 - u0), v0, v1];
        for (weight, error, off) in [(1.0, 0.0, true), (1e9, 0.0, false), (1.0, 1e-6, false)] {
            let side = target.parts.len();
            target.parts.push(Part {
                controls: vec![[u1, v0, 1.0], [u1, v1, 1.0]],
                error: error * (u1 - u0),
                halves: None,
            });
            let controls = vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 10.0, 0.0, 1.0],
                [10.0 * weight, 0.0, 0.0, weight],
                [10.0 * weight, 10.0 * weight, 0.0, weight],
            ];
            let made = target
                .piece(
                    &k,
                    b,
                    face,
                    ([1, 1], controls, 0.0),
                    beyond,
                    (&[side], false),
                )
                .unwrap()
                .unwrap();
            assert_eq!(matches!(made.kind, Kind::Off), off, "{weight} {error}");
        }
    }

    /// The bound of a trimmed piece holds for factors `l >= 0` alone (module docs, 2). Of a flat
    /// piece 10 mm wide the face has the half up to x = 5. Seen from the right the factor that
    /// cancels the slope is 10 and the gap ends at the trim. Seen from the left it is -10: the
    /// face would seem to end at x = 5 there too, 5 mm farther off than its near side is.
    #[test]
    fn a_trimmed_pieces_gap_is_never_more_than_to_the_faces_own_part() {
        let mut k = Kernel::default();
        let b = &mut create_box(&mut k, Vec3::ZERO, 100.0, 100.0, 100.0).unwrap();
        let mut target = Target::new(&k, b, Vec3::ZERO).unwrap().unwrap();
        let found = target.nodes.iter().find_map(|n| match &n.kind {
            Kind::Piece(piece) => Some((piece.face, piece.uv)),
            _ => None,
        });
        let (face, [u0, u1, v0, v1]) = found.unwrap();
        let trim = target.parts.len();
        target.parts.push(Part {
            controls: vec![[u1, v0, 1.0], [u1, v1, 1.0]],
            error: 0.0,
            halves: None,
        });
        let controls = vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 10.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, 1.0],
            [10.0, 10.0, 0.0, 1.0],
        ];
        // (the rectangle goes on past the face as far as the face is wide)
        let uv = [u0, u1 + (u1 - u0), v0, v1];
        let made = target
            .piece(&k, b, face, ([1, 1], controls, 0.0), uv, (&[trim], false))
            .unwrap()
            .unwrap();
        let Kind::Piece(piece) = made.kind else {
            panic!("a piece with a trim across it");
        };
        let clip = piece.clip.as_ref().unwrap();
        let on_face = [(0.0, 0.0), (0.0, 10.0), (5.0, 0.0), (5.0, 10.0)];
        for (x, u, tight) in [
            (7.0, (1.0, 0.0, 0.0), true),
            (7.0, (0.8, 0.0, 0.6), true),
            (-1.0, (-1.0, 0.0, 0.0), false),
            (-1.0, (-0.8, 0.0, 0.6), false),
        ] {
            let u = Vec3::new(u.0, u.1, u.2);
            let cell = [2.0, 8.0].map(|y| Vec3::new(x, y, 1.0));
            let low = cell
                .map(|p| p.dot(u))
                .into_iter()
                .fold(f64::INFINITY, f64::min);
            let high = on_face
                .map(|(x, y)| Vec3::new(x, y, 0.0).dot(u))
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max);
            let gap = clipped_gap(&cell, &piece, clip, u);
            assert!(gap <= low - high + 1e-6, "{u:?}: {gap} of {}", low - high);
            assert!(!tight || gap >= low - high - 1e-6, "{u:?}: {gap}");
        }
    }

    /// What a form may be off its definition (`slack`) is in a piece's widening: a cell exactly
    /// as far off as asked is then no longer clear of it.
    #[test]
    fn a_pieces_widening_is_taken_off_its_distance() {
        let mut k = Kernel::default();
        let b = &mut create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let cell =
            [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)].map(|(x, y)| Vec3::new(x, y, 11.0));
        for (widening, clear) in [(0.0, true), (0.01, true), (0.03, false)] {
            let mut target = Target::new(&k, b, Vec3::ZERO).unwrap().unwrap();
            for node in &mut target.nodes {
                if let Kind::Piece(piece) = &mut node.kind {
                    piece.widening += widening;
                }
                let by = Vec3::new(widening, widening, widening);
                (node.low, node.high) = (node.low - by, node.high + by);
            }
            let all = target.all();
            let near = target
                .not_clear(&k, b, (&cell, 0.0, 0.0), &all, (0.98, 1e-3))
                .unwrap();
            assert_eq!(near.is_empty(), clear, "{widening}");
        }
    }
}
