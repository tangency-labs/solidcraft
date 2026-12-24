//! The faces a T-spline sheet is assembled from, with their sides keyed sheet-wide (T-spline
//! Surface): every sheet, plain or attached, is a list of [`SheetFace`]s, and
//! the kernel adapter makes one body of any such list the same way (vertices by point key, edges
//! by their two point keys and their line, each edge's curve from the first face that meets it).
//!
//! # Faces
//!
//! A plain sheet ([`TSpline::sheet_faces`]) is today's rule: one clamped tensor face when the
//! T-mesh has no T-junctions (its four sides whole), else one face per Bézier element
//! ([`TSpline::bezier_elements`]) in its own parameters `[0, 1]²`. An attached sheet's faces are
//! rectangles of the sheet's `(s, t)` on their own clamped surfaces (`solidcore_ops::
//! tspline_attach`), keyed by [`keyed`] the same way. Each face says how the curves of its side
//! pieces are cut ([`SideCut`]), so every kind keeps the arithmetic it had: a whole side of the one
//! tensor face is its net's boundary row, a piece of a Bézier element's side the de Casteljau
//! segment of that side's row, a piece of a rectangle's side its iso-curve segment.
//!
//! # Keys
//!
//! A cage of one chart keys a point by the bits of its `(s, t)` (knot values are shared, so equal
//! points have equal bits) and a line by its direction and the bits of its value; both are
//! numbered in the order the faces' sides first meet them. A side is broken at every face corner
//! that lies on its line strictly inside it, in increasing order. An edge is `(key, key, line)`:
//! the line is in the key because two pieces with the same ends on different lines are two edges.
//! An atlas keys points by their classes under the joins and lines by
//! their sheet line classes instead (the `atlas` module notes); the faces and the adapter stay as
//! they are.
//!
//! # Edge floors
//!
//! Each piece carries its edge's rounding floor: how far the edge's curve can be from each face
//! it bounds, by the rounding of the constructions alone (every one of them exact in exact
//! arithmetic), in the bound's own terms (Higham, *Accuracy and Stability of Numerical
//! Algorithms*, §3.1, `γ_n = n u / (1 − n u)`; definitions-and-certificates.md §4.4). With `δ` the
//! rounding of the curve cut from the face that makes the edge and `ε_i` the rounding of face
//! `i`'s net from the exact sheet, the curve is within `δ` of the first face's net and, both nets
//! being the same sheet along the line in exact arithmetic, within `δ + ε_1 + ε_2` of the second:
//!
//! - `δ` of a whole side's boundary row is 0: the curve is the face's own coefficients.
//! - `δ` of a Bézier piece: `bezier_segment` subdivides the side's row twice (at `b`, then the left
//!   part at `a/b`), `d` de Casteljau levels each, every level `(1 − x)P + xQ` with `x ∈ [0, 1]`:
//!   four roundings, and the points stay in the row's hull, so `γ_(8d) A` with `A` the row's
//!   largest coordinate of that kind (`x·w`, `y·w`, `z·w`; or `w`). The piece's ends are computed
//!   parameters (`(x − lo)/(hi − lo)` and `a/b`, four roundings, so within `γ_4` of the exact
//!   ones), and a degree-`d` curve in that hull moves at most `2dA` per unit parameter, adding
//!   `2d γ_4 A ≤ γ_(8d) A`. In all `γ_(16d) A`.
//! - `ε` of a Bézier element is [`BezierPatch::rounding`] (derived where
//!   [`TSpline::bezier_elements`] computes it).
//! - A rectangle's iso-curve segments and the nets of an attached sheet (cut from the one tensor,
//!   then made exact along their sides by `solidcore::nurbs::srf_attach`'s degree elevation, knot
//!   refinement and corner blocks) have no counted rounding yet: their floor is `None`, and such
//!   an edge carries the body's tolerance alone. Their count belongs with those constructions
//!   and is not made here.
//!
//! A bound on homogeneous coordinates becomes a distance through the projection (`moved`). The
//! adapter raises each floor to the body's tolerance, as every local tolerance is
//! (validity-and-tolerances.md §5.2: an edge's tolerance is its deviation bound raised to the
//! body's).
//!
//! Not upstream. The plain sheets' face lists are made here and not in `solidcore-ops`
//! (`tspline_sheet.rs`), beside the extraction whose rounding they count, because
//! ops computes no geometry. A side's breaks are taken in increasing value; the assemblies before
//! took them in the order of their bits, which is the same for non-negative parameters (every
//! cage the editor makes has its domain from 0) and out of order for negative ones.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::bezier::HPoint;
use cad_geom::interval::gamma;

use super::{BezierPatch, SplineError, SplineResult, TSpline};
use crate::spline::{
    bezier_segment, Dir as SurfaceDir, NurbsSurface, SplineError as SurfaceError,
    SplineResult as SurfaceResult,
};

/// A break on a face's side: the sheet-wide point there and its parameter along the side, in
/// the face's own parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidePoint {
    /// The point's sheet-wide key.
    pub key: u32,
    /// Its parameter along the side.
    pub at: f64,
}

/// How the curves of a face's side pieces are cut from its surface, each kind as it always was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideCut {
    /// A side that is one piece takes its curve as the net's boundary row on the face's knots
    /// (the one clamped tensor face of a sheet); a side broken into pieces takes each piece as its
    /// iso-curve segment, side by side (an atlas's faces with star points: a star face's unbroken
    /// spokes keep the curve its neighbour across shares bit for bit).
    Boundary,
    /// The face is one Bézier patch on `[0, 1]²`: a piece is the de Casteljau segment of its
    /// side's row, on `[0, 1]` knots.
    Bezier,
    /// A piece is the face's iso-curve segment.
    Iso,
}

/// One face of a sheet with its sides keyed (module notes).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetFace {
    /// The face's surface, in its own parameters.
    pub surface: NurbsSurface,
    /// Its domain in those parameters, `[[u₀, u₁], [v₀, v₁]]`.
    pub rect: [[f64; 2]; 2],
    /// The breaks along each side, ends included: `0` v = v₀ (u rising), `1` u = u₁ (v rising),
    /// `2` v = v₁ (u rising), `3` u = u₀ (v rising).
    pub sides: [Vec<SidePoint>; 4],
    /// The sheet line each side lies on.
    pub lines: [u32; 4],
    /// Per side, per piece between its breaks: the edge's rounding floor (module notes), `None`
    /// where it is not counted.
    pub tolerance: [Vec<Option<f64>>; 4],
    /// How its pieces' curves are cut.
    pub cut: SideCut,
}

/// A face before its sides are keyed: its surface, its rectangle in the sheet's `(s, t)`, how its
/// pieces are cut and how far its net can be from the exact sheet by rounding (a distance; `None`
/// where not counted). A [`SideCut::Bezier`] face's own parameters are `[0, 1]²` over that
/// rectangle; the others' are the sheet's.
#[derive(Clone, Debug)]
pub struct Unkeyed {
    /// The face's surface.
    pub surface: NurbsSurface,
    /// Its rectangle in the sheet's `(s, t)`.
    pub sheet: [[f64; 2]; 2],
    /// How its pieces' curves are cut.
    pub cut: SideCut,
    /// The rounding of its net from the exact sheet, as a distance.
    pub rounding: Option<f64>,
}

impl SheetFace {
    /// The point of `side` at the parameter `at` along it, in the face's own parameters.
    pub fn uv(&self, side: usize, at: f64) -> [f64; 2] {
        let fixed = self.fixed(side);
        if matches!(side, 0 | 2) {
            [at, fixed]
        } else {
            [fixed, at]
        }
    }

    /// The fixed parameter of `side`: v₀, u₁, v₁ or u₀.
    fn fixed(&self, side: usize) -> f64 {
        let [[u0, u1], [v0, v1]] = self.rect;
        match side {
            0 => v0,
            1 => u1,
            2 => v1,
            _ => u0,
        }
    }

    /// The curve of piece `piece` of `side` (between its breaks `piece` and `piece + 1`), rising
    /// along the side: its knots and its homogeneous control points, cut as [`SideCut`] says.
    pub fn piece_curve(&self, side: usize, piece: usize) -> SurfaceResult<(Vec<f64>, Vec<HPoint>)> {
        let points = self.sides.get(side);
        let ends = points.and_then(|p| Some((p.get(piece)?, p.get(piece + 1)?)));
        let Some((a, b)) = ends else {
            return Err(SurfaceError::Invalid(format!(
                "a face's side {side} has no piece {piece}"
            )));
        };
        let along_u = matches!(side, 0 | 2);
        match self.cut {
            SideCut::Boundary if points.is_some_and(|p| p.len() == 2) => {
                let [ku, kv] = self.surface.knots().clone();
                let knots = if along_u { ku } else { kv };
                Ok((knots, side_row(&self.surface, side)))
            }
            SideCut::Bezier => {
                let seg = bezier_segment(&side_row(&self.surface, side), a.at, b.at)?;
                let degree = seg.len().saturating_sub(1);
                let knots = std::iter::repeat_n(0.0, degree + 1)
                    .chain(std::iter::repeat_n(1.0, degree + 1))
                    .collect();
                Ok((knots, seg))
            }
            SideCut::Boundary | SideCut::Iso => {
                let dir = if along_u {
                    SurfaceDir::S
                } else {
                    SurfaceDir::T
                };
                self.surface
                    .iso_curve_segment(dir, self.fixed(side), [a.at, b.at])
            }
        }
    }

    /// The rounding of a curve cut from `side` by this face (module notes), as a distance.
    fn cut_rounding(&self, side: usize) -> Option<f64> {
        let whole = self.sides.get(side).is_some_and(|p| p.len() == 2);
        match self.cut {
            SideCut::Boundary if whole => Some(0.0),
            SideCut::Boundary | SideCut::Iso => None,
            SideCut::Bezier => {
                let row = side_row(&self.surface, side);
                let g = gamma(16 * row.len().saturating_sub(1));
                let size = sizes(&row);
                let [xyz, w] = size.homogeneous;
                moved([g * xyz, g * w], &size)
            }
        }
    }
}

/// The control points of one side of a net, rising along it: `0` the row at v₀, `1` the column at
/// u₁, `2` the row at v₁, `3` the column at u₀.
pub fn side_row(n: &NurbsSurface, side: usize) -> Vec<HPoint> {
    let [nu, nv] = n.count();
    match side {
        0 => (0..nu).map(|i| n.point(i, 0)).collect(),
        1 => (0..nv).map(|j| n.point(nu.saturating_sub(1), j)).collect(),
        2 => (0..nu).map(|i| n.point(i, nv.saturating_sub(1))).collect(),
        _ => (0..nv).map(|j| n.point(0, j)).collect(),
    }
}

/// A net's sizes for the floors.
#[derive(Clone, Copy, Debug)]
struct Sizes {
    /// Its largest homogeneous coordinate among `x·w`, `y·w`, `z·w`, and its largest weight.
    homogeneous: [f64; 2],
    /// Its largest Cartesian coordinate.
    cartesian: f64,
    /// Its least weight.
    weight: f64,
}

/// The sizes of the net `points`.
fn sizes(points: &[HPoint]) -> Sizes {
    let mut out = Sizes {
        homogeneous: [0.0, 0.0],
        cartesian: 0.0,
        weight: f64::INFINITY,
    };
    for h in points {
        let [xyz, w] = out.homogeneous;
        out.homogeneous = [
            xyz.max(h.x.abs()).max(h.y.abs()).max(h.z.abs()),
            w.max(h.w.abs()),
        ];
        out.cartesian = match h.project() {
            Some(p) => out.cartesian.max(p.x.abs()).max(p.y.abs()).max(p.z.abs()),
            None => f64::INFINITY,
        };
        out.weight = out.weight.min(h.w);
    }
    out
}

/// How far a point of a rational net, or of the curve or surface it defines, can move when its
/// homogeneous coordinates move by at most `e = [e_xyz, e_w]` (`x·w`, `y·w`, `z·w`; `w`), for a net
/// of the sizes `size`: computed Cartesian coordinates at most `x`, weights at least `w`. A
/// Cartesian coordinate is `X/W`; it moves by `|ΔX − (X/W) ΔW| / Ŵ ≤ (e_xyz + |X/W| e_w) / Ŵ`,
/// and `|X/W|` is at most `x` plus that move, so by at most `(e_xyz + x e_w)/(w − e_w)`. A curve
/// or surface point is a convex combination of the net (non-negative basis summing to 1), so the
/// same holds for it. `√3` turns the coordinates' bound into a length, `1 + γ_8` covers this
/// formula's own rounding. `None` when the bound says nothing (`e_w` reaching `w`, or a number
/// not finite).
fn moved(e: [f64; 2], size: &Sizes) -> Option<f64> {
    let ([e_xyz, e_w], x, w) = (e, size.cartesian, size.weight);
    let d = 3f64.sqrt() * (e_xyz + x * e_w) / (w - e_w) * (1.0 + gamma(8));
    (w > e_w && d.is_finite() && d >= 0.0).then_some(d)
}

/// A parameter value's key bits (`-0` taken as `0`).
fn bits(x: f64) -> u64 {
    (x + 0.0).to_bits()
}

/// The `(face, side, piece)` that use one edge.
type Uses = Vec<(usize, usize, usize)>;

/// Too many points or lines for 32-bit keys.
fn too_many() -> SplineError {
    SplineError::TooLarge("a sheet with more than 2^32 points or lines".into())
}

/// The faces with their sides keyed and their pieces' floors (module notes), in the order given.
/// Each face's sides are broken at the corners of the others on its lines.
pub fn keyed(faces: Vec<Unkeyed>) -> SplineResult<Vec<SheetFace>> {
    // Corner parameters on each line of constant t (their s values) and of constant s.
    let mut on_t: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    let mut on_s: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for f in &faces {
        let [ss, ts] = f.sheet;
        for s in ss {
            for t in ts {
                on_t.entry(bits(t)).or_default().insert(bits(s));
                on_s.entry(bits(s)).or_default().insert(bits(t));
            }
        }
    }
    let mut points: BTreeMap<(u64, u64), u32> = BTreeMap::new();
    let mut lines: BTreeMap<(bool, u64), u32> = BTreeMap::new();
    let mut out: Vec<SheetFace> = Vec::new();
    let mut rounding: Vec<Option<f64>> = Vec::new();
    for f in faces {
        let [[s0, s1], [t0, t1]] = f.sheet;
        let mut sides: [Vec<SidePoint>; 4] = Default::default();
        let mut tolerance: [Vec<Option<f64>>; 4] = Default::default();
        let mut side_lines = [0u32; 4];
        for (side, ((on, floors), line)) in sides
            .iter_mut()
            .zip(tolerance.iter_mut())
            .zip(side_lines.iter_mut())
            .enumerate()
        {
            // Side 0: t = t0, 1: s = s1, 2: t = t1, 3: s = s0; each with its parameter rising.
            let (along_s, fixed, [lo, hi]) = match side {
                0 => (true, t0, [s0, s1]),
                1 => (false, s1, [t0, t1]),
                2 => (true, t1, [s0, s1]),
                _ => (false, s0, [t0, t1]),
            };
            let corners = if along_s {
                on_t.get(&bits(fixed))
            } else {
                on_s.get(&bits(fixed))
            };
            let mut inner: Vec<f64> = corners
                .into_iter()
                .flatten()
                .map(|&b| f64::from_bits(b))
                .filter(|&x| x > lo && x < hi)
                .collect();
            inner.sort_by(f64::total_cmp);
            let next = u32::try_from(lines.len()).map_err(|_| too_many())?;
            *line = *lines.entry((along_s, bits(fixed))).or_insert(next);
            for x in std::iter::once(lo).chain(inner).chain(std::iter::once(hi)) {
                let point = if along_s {
                    (bits(x), bits(fixed))
                } else {
                    (bits(fixed), bits(x))
                };
                let next = u32::try_from(points.len()).map_err(|_| too_many())?;
                let key = *points.entry(point).or_insert(next);
                let at = match f.cut {
                    SideCut::Bezier => (x - lo) / (hi - lo),
                    SideCut::Boundary | SideCut::Iso => x,
                };
                on.push(SidePoint { key, at });
            }
            *floors = vec![None; on.len().saturating_sub(1)];
        }
        let rect = match f.cut {
            SideCut::Bezier => [[0.0, 1.0], [0.0, 1.0]],
            SideCut::Boundary | SideCut::Iso => f.sheet,
        };
        rounding.push(f.rounding);
        out.push(SheetFace {
            surface: f.surface,
            rect,
            sides,
            lines: side_lines,
            tolerance,
            cut: f.cut,
        });
    }
    edge_floors(&mut out, &rounding);
    Ok(out)
}

/// Each edge's floor (module notes) set on every piece that uses it, the faces' own nets' rounding
/// given in `rounding` (a distance, `None` where not counted).
pub(super) fn edge_floors(out: &mut [SheetFace], rounding: &[Option<f64>]) {
    // Each edge, by its two point keys and its line: the rounding of the curve the first face to
    // meet it cuts, and every (face, side, piece) that uses it.
    let mut edges: BTreeMap<(u32, u32, u32), (Option<f64>, Uses)> = BTreeMap::new();
    for (fi, f) in out.iter().enumerate() {
        for (side, (on, &line)) in f.sides.iter().zip(&f.lines).enumerate() {
            for (piece, w) in on.windows(2).enumerate() {
                let [a, b] = w else { continue };
                let id = (a.key.min(b.key), a.key.max(b.key), line);
                edges
                    .entry(id)
                    .or_insert_with(|| (f.cut_rounding(side), Vec::new()))
                    .1
                    .push((fi, side, piece));
            }
        }
    }
    for (delta, uses) in edges.into_values() {
        let floor = if uses.len() < 2 {
            delta
        } else {
            delta.and_then(|d| {
                uses.iter().try_fold(d, |sum, &(fi, _, _)| {
                    rounding.get(fi).copied().flatten().map(|e| sum + e)
                })
            })
        };
        // The sum's own rounding: a few additions of non-negative bounds.
        let floor = floor.map(|x| x * (1.0 + gamma(uses.len() + 1)));
        for &(fi, side, piece) in &uses {
            let slot = out
                .get_mut(fi)
                .and_then(|f| f.tolerance.get_mut(side))
                .and_then(|t| t.get_mut(piece));
            if let Some(slot) = slot {
                *slot = floor;
            }
        }
    }
}

impl TSpline {
    /// The sheet's faces (module notes): one clamped tensor face when the T-mesh has no
    /// T-junctions, else one per Bézier element in its own parameters `[0, 1]²`, keyed. To have
    /// one face where the lines can be carried across, call it on [`TSpline::as_one_tensor`]. An
    /// atlas has one tensor face per chart (the `atlas` module notes); with star points, each
    /// chart's core rectangles and then each star square's face in its own `[0, 9]²` (the
    /// `star_atlas` module notes).
    pub fn sheet_faces(&self) -> SplineResult<Vec<SheetFace>> {
        if let Some(atlas) = self.atlas.as_deref() {
            return super::atlas::sheet_faces(atlas, self.ctrl.len());
        }
        if self.mesh.is_regular() {
            let t = self.to_tensor().and_then(|t| t.clamped())?;
            let n =
                NurbsSurface::from_homogeneous(t.degree, t.knots, t.ctrl).map_err(from_surface)?;
            let sheet = n.domain();
            return keyed(vec![Unkeyed {
                surface: n,
                sheet,
                cut: SideCut::Boundary,
                rounding: None,
            }]);
        }
        let patches = self.bezier_elements()?;
        let mut faces = Vec::new();
        for p in &patches {
            faces.push(bezier_face(p)?);
        }
        keyed(faces)
    }
}

/// A Bézier element as a face on `[0, 1]²` with its net's rounding as a distance.
fn bezier_face(p: &BezierPatch) -> SplineResult<Unkeyed> {
    let [ps, pt] = p.degree;
    let knots = |d: usize| {
        std::iter::repeat_n(0.0, d + 1)
            .chain(std::iter::repeat_n(1.0, d + 1))
            .collect::<Vec<_>>()
    };
    let ctrl: Vec<HPoint> = (0..=pt)
        .flat_map(|j| (0..=ps).map(move |i| (i, j)))
        .map(|(i, j)| p.point(i, j))
        .collect();
    let size = sizes(&ctrl);
    Ok(Unkeyed {
        surface: NurbsSurface::from_homogeneous([ps, pt], [knots(ps), knots(pt)], ctrl)
            .map_err(from_surface)?,
        sheet: [p.s, p.t],
        cut: SideCut::Bezier,
        rounding: moved(p.rounding, &size),
    })
}

/// A surface's refusal in the T-spline's words.
pub(super) fn from_surface(e: SurfaceError) -> SplineError {
    match e {
        SurfaceError::Invalid(m) => SplineError::Invalid(m),
        SurfaceError::Unsupported(m) => SplineError::Unsupported(m),
        SurfaceError::TooLarge(m) => SplineError::TooLarge(m),
    }
}
