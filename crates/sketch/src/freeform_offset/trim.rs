//! Offsets of free-form curves and chains that a single linked spline cannot follow.
//!
//! Where the distance is larger than a bend's radius, the plain normal offset turns back
//! on itself and makes a small loop; distant parts of a curve can cross the same way. A
//! chain of curves (an imported SVG outline, say) also has corners. The offset here is the
//! parallel boundary: the plain offset of every piece, joined round each corner by an arc
//! about the corner, keeping only the points that no point of the source is nearer to than
//! the offset distance. The kept arcs meet at the plain offset's own crossings, where they
//! form sharp corners. Each kept run is fitted with a spline, periodic when the run covers a smooth loop, and certified
//! like a linked offset; a corner's arc is exact. Every pair of fitted spans is proven
//! apart except at the nodes they share. The result is ordinary curves: it is not linked
//! to its source.
use super::{
    Certificate, H, MAX_CHAIN_PIECES, MAX_OFFSET_WORK, MAX_PIECES, OFFSET_TOLERANCE, Result, bad, certify, certify_hermite, normal_point,
    too_many_pieces,
};
use crate::{CurveKind, Sketch, fit_beziers_mode};
use cad_geom::{det::DetMath, moved_end::moved_end_error};
use cad_values::{Seg2, Vec2};
use solidcraft_geom::prelude::*;

/// Samples of the plain offset used to find its crossings (whole chain).
const MAX_SAMPLES: usize = 32_768;
const MAX_CROSSINGS: usize = 256;
/// Pairs compared while searching for crossings and while proving the result simple.
const MAX_PAIR_WORK: usize = 4_000_000;
/// Chunk box pairs passed over while searching a long outline ([`Raw::long`]) for crossings.
const MAX_LONG_BOX_PAIRS: usize = 64_000_000;
/// The most source pieces of a long outline ([`Raw::long`]) fitted as one spline, which holds
/// at most [`crate::MAX_SPLINE_POINTS`] points.
const RUN_PIECES: usize = 128;
/// Source parameter below which a piece of a kept arc is too short to fit on its own.
const SLIVER: f64 = 1e-6;
/// The widest source gap between consecutive chained curves.
const SNAP: f64 = OFFSET_TOLERANCE / 8.0;
/// How far a source end whose parameter speed vanishes (a zero-length Bézier handle) may
/// bulge from the straight line that replaces it. Such an end has infinite curvature and
/// no certifiable normal, so its tail is replaced by its chord; the offset is then that of
/// a source at most `TAIL` from the given one, and fits are certified to what is left.
const TAIL: f64 = OFFSET_TOLERANCE / 4.0;
const FIT_TOLERANCE: f64 = OFFSET_TOLERANCE - TAIL;
/// How far joining pieces too short to offset ([`join_short_pieces`]) may move the offset of the
/// piece they are joined to. A piece with a tail to replace takes none, so it spends the share of the
/// tolerance that `TAIL` leaves out of the fit.
const SHORT: f64 = TAIL;
/// Joints whose two offset ends are at most this far apart (a kink of a fraction of a
/// degree, common where drawing programs join Bézier curves) are joined directly instead
/// of round a corner arc. The shared node sits midway, so each side's certificate carries
/// half the step.
const KINK: f64 = OFFSET_TOLERANCE * 0.8;

/// What an offset of a free-form curve produced.
#[derive(Clone, Debug, PartialEq)]
pub enum FreeformOffsetOutput {
    /// One spline that follows its source (an associative offset).
    Linked(usize),
    /// Open splines (and corner arcs) meeting where the plain offset's loops were trimmed
    /// away. They are ordinary curves, not linked to the source.
    Unlinked(Vec<usize>),
}

/// One piece of the plain offset.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // a rational piece's weights make `Seg2` large; these are short-lived and few
enum Src {
    /// An exact source piece, offset along its normal.
    Seg(Seg2),
    /// A corner of the source: the offset turns about `at` on a circle of radius `|d|`,
    /// from the displacement `from` through `sweep` radians (backwards at an inner corner,
    /// where trimming removes it again).
    Corner { at: Vec2, from: Vec2, sweep: f64 },
}

fn rotate(v: Vec2, angle: f64) -> Vec2 {
    v * angle.det_cos() + v.perp() * angle.det_sin()
}

/// The plain offset of a chain, by a global parameter `u = piece index + local parameter`.
struct Raw {
    pieces: Vec<Src>,
    /// What each piece of `pieces` was in the sketch: a line or an arc of a source keeps that
    /// form in the offset (#4590 on the tracker); everything else, a corner and a bridge
    /// between pieces included, is free-form.
    kinds: Vec<Kind>,
    /// Which curve of the chain (its place in the order given) each piece of `pieces` comes
    /// from; a corner or a bridge after a curve counts as that curve's.
    curves: Vec<usize>,
    d: f64,
    closed: bool,
    /// The sources have more than [`MAX_PIECES`] exact pieces in all.
    long: bool,
}

/// What a source piece was drawn as.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Free,
    /// A source line: its offset is the parallel line.
    Line,
    /// A quarter turn (at most) of a source arc of this circle, run counter-clockwise or not:
    /// its offset is an arc about the same centre.
    Circle {
        center: Vec2,
        radius: f64,
        ccw: bool,
    },
}

impl Raw {
    fn span(&self) -> f64 {
        self.pieces.len() as f64
    }
    fn locate(&self, u: f64) -> Result<(usize, f64)> {
        if !u.is_finite() || self.pieces.is_empty() {
            return Err(bad("offset parameter out of range"));
        }
        let n = self.span();
        let u = if self.closed { u.rem_euclid(n) } else { u.clamp(0.0, n) };
        let i = (u.floor() as usize).min(self.pieces.len() - 1);
        Ok((i, (u - i as f64).clamp(0.0, 1.0)))
    }
    fn piece(&self, i: usize) -> Result<&Src> {
        self.pieces.get(i).ok_or_else(|| bad("offset piece out of range"))
    }
    fn piece_point(&self, i: usize, t: f64) -> Result<Vec2> {
        match self.piece(i)? {
            Src::Seg(seg) => normal_point(seg, t, self.d),
            Src::Corner { at, from, sweep } => Ok(*at + rotate(*from, sweep * t)),
        }
    }
    fn point(&self, u: f64) -> Result<Vec2> {
        let (i, t) = self.locate(u)?;
        self.piece_point(i, t)
    }
    fn source(&self, u: f64) -> Result<Vec2> {
        let (i, t) = self.locate(u)?;
        Ok(match self.piece(i)? {
            Src::Seg(seg) => seg.point_at(t),
            Src::Corner { at, .. } => *at,
        })
    }
    /// Source velocity and signed curvature (`None` on a corner).
    fn local(&self, u: f64) -> Result<Option<(Vec2, f64)>> {
        let (i, t) = self.locate(u)?;
        let Src::Seg(seg) = self.piece(i)? else { return Ok(None) };
        let d = seg.derivatives(t, 2).ok_or_else(|| bad("nonfinite offset derivative"))?;
        let (v, a) = (d.first().copied().unwrap_or_default(), d.get(1).copied().unwrap_or_default());
        let speed = v.len();
        if !(speed > 1e-12) || !speed.is_finite() {
            return Err(bad("offset source has a stationary tangent"));
        }
        Ok(Some((v, v.cross(a) / speed.det_powi(3))))
    }
    /// Velocity of the plain offset. On a piece it is the source velocity scaled by
    /// `1 - d·k`, negative where the offset runs backwards inside a fold.
    fn velocity(&self, u: f64) -> Result<Vec2> {
        if let Some((v, k)) = self.local(u)? {
            return Ok(v * (1.0 - self.d * k));
        }
        let (i, t) = self.locate(u)?;
        match self.piece(i)? {
            Src::Corner { from, sweep, .. } => Ok(rotate(*from, sweep * t).perp() * *sweep),
            Src::Seg(_) => Err(bad("offset piece changed kind")),
        }
    }
    /// Cyclic (closed) or plain distance between two parameters.
    fn gap(&self, a: f64, b: f64) -> f64 {
        let g = (a - b).abs();
        if self.closed { g.min(self.span() - g) } else { g }
    }

    /// The plain offset of the oriented curves of a chain.
    fn chain(sk: &Sketch, order: &[(usize, bool)], d: f64) -> Result<Self> {
        Self::build(sk, order, d, false)
    }
    /// [`Raw::chain`] with the pieces too short to offset joined to their neighbours. `None` when
    /// the chain has none, or cannot be offset at all.
    fn joined(sk: &Sketch, order: &[(usize, bool)], d: f64) -> Option<Self> {
        Self::build(sk, order, d, true).ok()
    }
    fn build(sk: &Sketch, order: &[(usize, bool)], d: f64, join: bool) -> Result<Self> {
        if order.is_empty() || !d.is_finite() || d.abs() < 1e-9 {
            return Err(bad("invalid offset"));
        }
        let mut segs = Vec::new();
        let mut seg_kinds = Vec::new();
        let mut seg_curves = Vec::new();
        // Counted to the end of the chain when it is over the limit, so the refusal can say
        // how many pieces it has (#30286).
        let mut count = 0usize;
        for (place, (curve, forward)) in order.iter().enumerate() {
            // Lines and arcs of the chain come from their analytic form, free-form curves exactly.
            let mut pieces = sk.exact_pieces(*curve);
            if pieces.is_empty() {
                return Err(bad("offset source has a curve with no exact pieces"));
            }
            if !forward {
                pieces.reverse();
                pieces = pieces.into_iter().map(|p| p.reversed()).collect();
            }
            for piece in pieces {
                let kind = match piece {
                    Seg2::Line { .. } => Kind::Line,
                    Seg2::Arc { center, radius, sweep, .. } => Kind::Circle { center, radius, ccw: sweep > 0.0 },
                    _ => Kind::Free,
                };
                let exact = exact_pieces(piece)?;
                count = count.saturating_add(exact.len());
                if count <= MAX_CHAIN_PIECES {
                    seg_kinds.extend(std::iter::repeat_n(kind, exact.len()));
                    seg_curves.extend(std::iter::repeat_n(place, exact.len()));
                    segs.extend(exact);
                }
            }
        }
        if count > MAX_CHAIN_PIECES {
            return Err(too_many_pieces(count, order.len(), MAX_CHAIN_PIECES));
        }
        if join && !join_short_pieces(&mut segs, &mut seg_kinds, &mut seg_curves, d) {
            return Err(bad("the offset chain has no piece to join to its neighbour"));
        }
        // The joints as given, before any stationary tail is replaced.
        let ends: Vec<(Vec2, Vec2)> = segs.iter().map(|s: &Seg2| (s.point_at(0.0), s.point_at(1.0))).collect();
        let given = segs.clone();
        let segs = segs.into_iter().map(resolve_stationary_ends).collect::<Result<Vec<_>>>()?;
        let (Some(first), Some(last)) = (ends.first(), ends.last()) else {
            return Err(bad("offset source has no pieces"));
        };
        let closed = first.0.dist(last.1) <= SNAP;
        if !closed && rational_end_cut(&given, &segs, first.0, last.1) {
            return Err(bad("an open offset chain ends on a weighted piece whose end does not turn"));
        }
        let mut pieces = Vec::with_capacity(segs.len() * 2);
        let mut kinds = Vec::with_capacity(segs.len() * 2);
        let mut curves = Vec::with_capacity(segs.len() * 2);
        for (i, seg) in segs.iter().enumerate() {
            let place = seg_curves.get(i).copied().unwrap_or(0);
            pieces.push(Src::Seg(*seg));
            kinds.push(seg_kinds.get(i).copied().unwrap_or(Kind::Free));
            curves.push(place);
            let j = if i + 1 < segs.len() {
                i + 1
            } else if closed {
                0
            } else {
                continue;
            };
            let (Some(next), Some(joint), Some(next_start)) = (segs.get(j), ends.get(i).map(|e| e.1), ends.get(j).map(|e| e.0)) else { continue };
            if joint.dist(next_start) > SNAP {
                return Err(bad("the offset chain has a gap between consecutive curves"));
            }
            // Replaced tails and any gap are bridged by straight lines through the joints
            // as given, so the chain stays exactly continuous.
            let mut path = vec![seg.point_at(1.0)];
            for p in [joint, next_start, next.point_at(0.0)] {
                // A gap shorter than sketch coincidence (a few 1e-12 between two curves of a saved
                // design) is no piece: a line that short has no tangent (#11597).
                if path.last().is_some_and(|q: &Vec2| q.dist(p) > 1e-9) {
                    path.push(p);
                }
            }
            let mut previous = *seg;
            for w in path.windows(2) {
                let line = Seg2::Line { a: w[0], b: w[1] };
                if let Some(c) = corner(&previous, &line, d)? {
                    pieces.push(c);
                    kinds.push(Kind::Free);
                    curves.push(place);
                }
                pieces.push(Src::Seg(line));
                kinds.push(Kind::Free);
                curves.push(place);
                previous = line;
            }
            if let Some(c) = corner(&previous, next, d)? {
                pieces.push(c);
                kinds.push(Kind::Free);
                curves.push(place);
            }
        }
        Ok(Self { pieces, kinds, curves, d, closed, long: count > MAX_PIECES })
    }
}

/// Leave out the free-form pieces too short to offset, moving the end of a neighbour over each.
/// Imported outlines have them: two knots a millionth apart, where a control point that is off by
/// less than a rounding of the file bends the curve far more than the outline bends anywhere. The
/// piece is then a fold of the offset, or two nodes of a fit that nearly coincide, though the
/// outline is smooth there.
///
/// A piece is joined to the longer of its polynomial neighbours that can take it: the parallel
/// curve of that neighbour moves by at most `SHORT` in all ([`moved_end_error`], added up over the
/// pieces it takes). Lines and arcs keep their form, so they take none. In a closed chain the
/// first and the last piece are neighbours too; an open chain keeps its ends. Whether any piece
/// was joined.
fn join_short_pieces(segs: &mut Vec<Seg2>, kinds: &mut Vec<Kind>, curves: &mut Vec<usize>, d: f64) -> bool {
    let mut spent = vec![0.0_f64; segs.len()];
    let count = segs.len();
    let closed = segs.first().zip(segs.last()).is_some_and(|(a, b)| a.point_at(0.0).dist(b.point_at(1.0)) <= SNAP);
    let mut i = 0;
    while i < segs.len() && segs.len() > 1 {
        let Some(short) = segs.get(i).filter(|_| kinds.get(i) == Some(&Kind::Free)).and_then(bezier_controls) else {
            i += 1;
            continue;
        };
        let span = short.windows(2).map(|p| p[0].dist(p[1])).sum::<f64>();
        // The end of the piece before moves to this piece's end, or the start of the piece after to
        // its start.
        let mut takers = Vec::new();
        if span <= SHORT {
            let last = segs.len() - 1;
            let before = if i > 0 { Some(i - 1) } else { closed.then_some(last) };
            let after = if i < last { Some(i + 1) } else { closed.then_some(0) };
            for (j, at_end) in [(before, true), (after, false)] {
                let Some(j) = j.filter(|j| kinds.get(*j) == Some(&Kind::Free)) else { continue };
                let Some(mut controls) = segs.get(j).and_then(bezier_controls) else { continue };
                let to = if at_end { short.last() } else { short.first() };
                let end = if at_end { controls.last_mut() } else { controls.first_mut() };
                let (Some(to), Some(end)) = (to.copied(), end) else { continue };
                let shift = to - *end;
                *end = to;
                let Some(seg) = segs.get(j) else { continue };
                // An end without speed is cut back later ([`resolve_stationary_ends`]), by far more
                // than the end moves here: neither the piece nor what it becomes may have one.
                let resting = |seg: &Seg2| [0.0, 1.0].into_iter().any(|t| stationary(seg, t, seg.length()));
                let Some(moved) = bezier_of(seg, &controls).filter(|moved| !resting(seg) && !resting(moved)) else {
                    continue;
                };
                let error = bezier_controls(seg).and_then(|given| moved_end_error(&given, shift, d));
                let total = error.map(|error| error + spent.get(j).copied().unwrap_or(0.0));
                if let Some(total) = total.filter(|total| *total <= SHORT) {
                    takers.push((seg.length(), j, moved, total));
                }
            }
        }
        let Some((_, j, moved, total)) = takers.into_iter().reduce(|a, b| if b.0 > a.0 { b } else { a }) else {
            i += 1;
            continue;
        };
        segs[j] = moved;
        spent[j] = total;
        segs.remove(i);
        kinds.remove(i);
        curves.remove(i);
        spent.remove(i);
    }
    segs.len() < count
}

/// The control points of a polynomial free-form piece.
fn bezier_controls(seg: &Seg2) -> Option<Vec<Vec2>> {
    match *seg {
        Seg2::Cubic { p0, p1, p2, p3 } => Some(vec![p0, p1, p2, p3]),
        // A quadratic without weights comes as a conic of weight 1.
        Seg2::Conic { a, apex, b, w: 1.0 } => Some(vec![a, apex, b]),
        Seg2::Bezier { n, p } => p.get(..=usize::from(n)).map(<[Vec2]>::to_vec),
        _ => None,
    }
}

/// The piece over `controls`, of the form [`bezier_controls`] read them from.
fn bezier_of(like: &Seg2, controls: &[Vec2]) -> Option<Seg2> {
    match (*like, controls) {
        (Seg2::Cubic { .. }, &[p0, p1, p2, p3]) => Some(Seg2::Cubic { p0, p1, p2, p3 }),
        (Seg2::Conic { w: 1.0, .. }, &[a, apex, b]) => Some(Seg2::Conic { a, apex, b, w: 1.0 }),
        (Seg2::Bezier { n, mut p }, _) => {
            p.get_mut(..controls.len())?.copy_from_slice(controls);
            Some(Seg2::Bezier { n, p })
        }
        _ => None,
    }
}

/// Source pieces the certificate understands: arcs become exact rational quadratics of at
/// most a quarter turn each; everything else is kept as it is.
fn exact_pieces(seg: Seg2) -> Result<Vec<Seg2>> {
    match seg {
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius > 1e-9) || !sweep.is_finite() || !(sweep.abs() > 1e-12) {
                return Err(bad("degenerate arc in offset source"));
            }
            let parts = (sweep.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
            let step = sweep / parts as f64;
            Ok((0..parts)
                .map(|k| {
                    let a0 = start + step * k as f64;
                    let half = step / 2.0;
                    Seg2::Conic {
                        a: center + Vec2::from_angle(a0) * radius,
                        apex: center + Vec2::from_angle(a0 + half) * (radius / half.det_cos()),
                        b: center + Vec2::from_angle(a0 + step) * radius,
                        w: half.det_cos(),
                    }
                })
                .collect())
        }
        // A line shorter than sketch coincidence is the gap between two pieces that meet (a few 1e-12
        // apart in a saved design), not a piece: it has no tangent (#11597).
        Seg2::Line { a, b } if a.dist(b) < 1e-9 => Ok(Vec::new()),
        other => Ok(vec![other]),
    }
}

/// Whether an open chain's first or last piece is a rational one whose stationary end
/// [`resolve_stationary_ends`] cut away (`given` the pieces before, `segs` after, `start` and
/// `end` the chain's ends): an open end is not bridged back to where it was, so the offset would
/// start or stop short of the source's end (#34064).
fn rational_end_cut(given: &[Seg2], segs: &[Seg2], start: Vec2, end: Vec2) -> bool {
    let moved = |g: Option<&Seg2>, s: Option<&Seg2>, at: f64, to: Vec2| {
        matches!(g, Some(Seg2::Rational { .. })) && s.is_some_and(|s| s.point_at(at).dist(to) > SNAP)
    };
    moved(given.first(), segs.first(), 0.0, start) || moved(given.last(), segs.last(), 1.0, end)
}

/// Whether the parameter speed of a piece of length `scale` vanishes at its end `t` (0 or 1).
fn stationary(seg: &Seg2, t: f64, scale: f64) -> bool {
    !(seg.derivative(t).len() > 1e-6 * scale)
}

/// A piece whose parameter speed vanishes at an end (a zero-length Bézier handle) has a
/// well-defined tangent there but infinite curvature and no certifiable normal. The longest
/// end tail that bulges at most `TAIL` from its chord is cut off; the chain bridges it with
/// that chord.
fn resolve_stationary_ends(seg: Seg2) -> Result<Seg2> {
    let scale = seg.length();
    if !(scale > 1e-9) || !scale.is_finite() {
        return Err(bad("offset source has a degenerate piece"));
    }
    let mut seg = seg;
    for at_end in [false, true] {
        let end = if at_end { 1.0 } else { 0.0 };
        if !stationary(&seg, end, scale) {
            continue;
        }
        let at = |eps: f64| if at_end { 1.0 - eps } else { eps };
        // How far the tail of length `eps` strays from its chord (it grows with `eps`).
        let bulge = |eps: f64| {
            let (p, q) = (seg.point_at(at(eps)), seg.point_at(end));
            let chord = q - p;
            (1..32)
                .map(|k| {
                    let r = seg.point_at(at(eps * k as f64 / 32.0)) - p;
                    let along = (r.dot(chord) / chord.len2().max(1e-300)).clamp(0.0, 1.0);
                    (r - chord * along).len()
                })
                .fold(0.0_f64, f64::max)
        };
        let (mut lo, mut hi) = (0.0_f64, 0.25_f64);
        if bulge(hi) <= TAIL {
            lo = hi;
        } else {
            for _ in 0..60 {
                let mid = (lo + hi) / 2.0;
                if bulge(mid) <= TAIL { lo = mid } else { hi = mid }
            }
        }
        let cut = at(lo);
        if !(lo > 0.0) || !(seg.derivative(cut).len() > 1e-6 * scale) {
            return Err(bad("offset source has a stationary end that cannot be resolved"));
        }
        seg = if at_end { seg.split_at(cut).0 } else { seg.split_at(cut).1 };
    }
    Ok(seg)
}

/// The corner between two consecutive source pieces, unless they meet smoothly enough
/// (their offset ends at most `KINK` apart) to be joined directly.
fn corner(a: &Seg2, b: &Seg2, d: f64) -> Result<Option<Src>> {
    let at = a.point_at(1.0);
    let ta = a.derivative(1.0).normalized().ok_or_else(|| bad("offset source has a stationary tangent"))?;
    let tb = b.derivative(0.0).normalized().ok_or_else(|| bad("offset source has a stationary tangent"))?;
    let sweep = ta.cross(tb).det_atan2(ta.dot(tb));
    if sweep.abs() > std::f64::consts::PI - 1e-6 {
        return Err(bad("the offset source turns back on itself at a joint"));
    }
    let step = d.abs() * 2.0 * (sweep.abs() / 2.0).det_sin();
    if step <= KINK {
        return Ok(None);
    }
    Ok(Some(Src::Corner { at, from: ta.perp() * d, sweep }))
}

/// Where the trimmed result could not be made, and why.
enum Trim {
    /// The plain offset never crosses itself: trimming has nothing to remove.
    NothingToTrim,
    Failed(crate::SketchError),
}
impl From<crate::SketchError> for Trim {
    fn from(error: crate::SketchError) -> Self {
        Trim::Failed(error)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    /// An end of an open chain's offset.
    Free,
    /// Where a closed offset without crossings starts and ends.
    Seam,
    Crossing(usize),
}

struct Crossing {
    u: f64,
    w: f64,
    at: Vec2,
}

/// The sketch spline of a fitted run: through its nodes, or over its control points and knots.
fn spline_kind(pts: Vec<usize>, periodic: bool, knots: &Option<Vec<f64>>) -> CurveKind {
    match knots {
        Some(knots) => CurveKind::Spline {
            pts,
            control: true,
            degree: 3,
            periodic: false,
            nurbs: Some(crate::Nurbs { knots: knots.clone(), weights: Vec::new() }),
            handles: Vec::new(),
        },
        None => CurveKind::Spline { pts, control: false, degree: 3, periodic, nurbs: None, handles: Vec::new() },
    }
}

/// One kept arc: the global parameters it runs between, and what is at its ends.
struct Arc {
    a: f64,
    b: f64,
    start: End,
    end: End,
}

/// One output curve of a kept arc.
enum Out {
    /// `nodes` are the fit points the spline runs through, or with `knots` the control points
    /// of the cubic B-spline over those knots.
    Spline {
        nodes: Vec<Vec2>,
        cubics: Vec<[Vec2; 4]>,
        periodic: bool,
        knots: Option<Vec<f64>>,
    },
    Arc {
        center: Vec2,
        start: Vec2,
        end: Vec2,
        sweep: f64,
    },
    /// The offset of a source line: the parallel line.
    Line {
        start: Vec2,
        end: Vec2,
    },
}

impl Out {
    fn ends(&self) -> (Vec2, Vec2) {
        match self {
            Out::Spline { nodes, .. } => (nodes.first().copied().unwrap_or_default(), nodes.last().copied().unwrap_or_default()),
            Out::Arc { start, end, .. } | Out::Line { start, end } => (*start, *end),
        }
    }
    /// Whether a sketch curve of `kind` holds this output, so a rebuild moves it in place.
    fn fits(&self, kind: &CurveKind) -> bool {
        matches!(
            (self, kind),
            (Out::Spline { .. }, CurveKind::Spline { .. }) | (Out::Arc { .. }, CurveKind::Arc { .. }) | (Out::Line { .. }, CurveKind::Line { .. })
        )
    }
}

/// How a kept run of the plain offset is fitted.
#[derive(Clone, Copy, PartialEq)]
enum Fit {
    /// As offsets were made before #4590 on the tracker: every run a spline through nodes. A
    /// design saved then rebuilds the curves it holds, point for point.
    Legacy,
    /// The offset of a source line is a line and of a source arc an arc; a free-form open run is
    /// one cubic B-spline on the source's pieces ([`hermite_run`]).
    Exact,
}

/// A fitted kept arc: its curves in order, and what is at its ends.
struct Fitted {
    outs: Vec<Out>,
    start: End,
    end: End,
}

fn segment_crossing(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> Option<(f64, f64)> {
    let (r, s) = (a1 - a0, b1 - b0);
    let den = r.cross(s);
    if !(den.abs() > 1e-300) {
        return None;
    }
    let q = b0 - a0;
    let (t, w) = (q.cross(s) / den, q.cross(r) / den);
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&w)).then_some((t, w))
}

/// Newton on `O(u) = O(w)` from a polyline estimate. Tangential contacts are refused: a
/// trimmed corner is only defined where the two branches really cross.
fn refine_crossing(raw: &Raw, mut u: f64, mut w: f64) -> Result<Crossing> {
    let limit = |x: f64| if raw.closed { x } else { x.clamp(0.0, raw.span()) };
    for _ in 0..50 {
        let (p, q) = (raw.point(u)?, raw.point(w)?);
        let f = p - q;
        let (du, dw) = (raw.velocity(u)?, raw.velocity(w)?);
        // Solve [du, -dw]·[x, y] = -f by Cramer's rule.
        let det = du.cross(dw * -1.0);
        if !(det.abs() > 1e-9 * du.len() * dw.len()) || !det.is_finite() {
            return Err(bad("the offset touches itself tangentially; change the distance slightly"));
        }
        let (x, y) = ((f * -1.0).cross(dw * -1.0) / det, du.cross(f * -1.0) / det);
        u = limit(u + x);
        w = limit(w + y);
        if f.len() <= 1e-12 * (1.0 + p.len()) && x.abs().max(y.abs()) < 1e-13 {
            break;
        }
    }
    let (p, q) = (raw.point(u)?, raw.point(w)?);
    if p.dist(q) > 1e-9 * (1.0 + p.len()) || raw.gap(u, w) < 1e-9 {
        return Err(bad("an offset crossing could not be located exactly"));
    }
    Ok(Crossing { u, w, at: p.lerp(q, 0.5) })
}

/// The same crossing, found twice (either way round).
fn same_crossing(raw: &Raw, a: &Crossing, b: &Crossing) -> bool {
    (raw.gap(a.u, b.u) < 1e-7 && raw.gap(a.w, b.w) < 1e-7) || (raw.gap(a.u, b.w) < 1e-7 && raw.gap(a.w, b.u) < 1e-7)
}

#[cfg(test)]
thread_local! {
    /// Box pairs whose overlap was tested (test counter).
    static BOX_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether two chunk boxes overlap (boxes that touch do).
fn boxes_overlap(a: &(Vec2, Vec2), b: &(Vec2, Vec2)) -> bool {
    #[cfg(test)]
    BOX_TESTS.with(|n| n.set(n.get() + 1));
    !(a.1.x < b.0.x || b.1.x < a.0.x || a.1.y < b.0.y || b.1.y < a.0.y)
}

/// For each box `a`, the boxes `b >= a` overlapping it, in order: the pairs the full scan does not
/// skip, from a sweep over `x` that only avoids testing pairs that cannot overlap. `None` where the
/// full scan must run instead: on non-finite boxes, and where there are more pairs than
/// `MAX_PAIR_WORK`, so the scan stops on its budget at the same pair as ever. The sweep thus never
/// tests or holds more pairs than that budget.
fn overlapping_boxes(boxes: &[(Vec2, Vec2)]) -> Option<Vec<Vec<usize>>> {
    let finite = boxes.iter().all(|(lo, hi)| [lo.x, lo.y, hi.x, hi.y].iter().all(|v| v.is_finite()));
    if !finite || boxes.len().saturating_mul(boxes.len() + 1) / 2 > MAX_PAIR_WORK {
        return None;
    }
    let mut rows = vec![Vec::new(); boxes.len()];
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&i, &j| boxes[i].0.x.total_cmp(&boxes[j].0.x));
    for (n, &i) in order.iter().enumerate() {
        for &j in order.iter().skip(n).take_while(|&&j| boxes[j].0.x <= boxes[i].1.x) {
            if boxes_overlap(&boxes[i], &boxes[j]) {
                rows[i.min(j)].push(i.max(j));
            }
        }
    }
    rows.iter_mut().for_each(|row| row.sort_unstable());
    Some(rows)
}

/// Every crossing of the plain offset with itself, from a dense polyline (pruned by chunk
/// bounding boxes) refined by Newton.
fn crossings(raw: &Raw, us: &[f64], pts: &[Vec2]) -> Result<Vec<Crossing>> {
    let segments = pts.len().saturating_sub(1);
    const CHUNK: usize = 8;
    let boxes: Vec<(Vec2, Vec2)> = (0..segments.div_ceil(CHUNK))
        .map(|c| {
            let slice = pts.get(c * CHUNK..((c + 1) * CHUNK + 1).min(pts.len())).unwrap_or(&[]);
            bounds(slice)
        })
        .collect();
    let mut found: Vec<Crossing> = Vec::new();
    // The segments of chunks `ca` and `cb`, whose boxes overlap, against each other.
    let mut search = |ca: usize, cb: usize| -> Result<()> {
        for j in ca * CHUNK..((ca + 1) * CHUNK).min(segments) {
            for k in (cb * CHUNK).max(j + 2)..((cb + 1) * CHUNK).min(segments) {
                if raw.closed && j == 0 && k + 1 == segments {
                    continue;
                }
                let (Some(a0), Some(a1), Some(b0), Some(b1)) = (pts.get(j), pts.get(j + 1), pts.get(k), pts.get(k + 1)) else { continue };
                let Some((s, t)) = segment_crossing(*a0, *a1, *b0, *b1) else { continue };
                let (Some(uj), Some(uj1), Some(uk), Some(uk1)) = (us.get(j), us.get(j + 1), us.get(k), us.get(k + 1)) else { continue };
                // Chords either side of a fold's tip, or of a tiny corner arc, can touch
                // without the offset crossing itself there: Newton then collapses onto
                // one point or stalls on a tangential contact. Such a candidate is not
                // a corner to trim at. Skipping a real one is safe: the result is
                // proven free of crossings before it is accepted.
                let crossing = match refine_crossing(raw, uj + (uj1 - uj) * s, uk + (uk1 - uk) * t) {
                    Ok(crossing) if raw.gap(crossing.u, crossing.w) >= 1e-4 => crossing,
                    _ => continue,
                };
                if !found.iter().any(|c| same_crossing(raw, c, &crossing)) {
                    if found.len() >= MAX_CROSSINGS {
                        return Err(bad("the offset crosses itself too many times"));
                    }
                    found.push(crossing);
                }
            }
        }
        Ok(())
    };
    if let Some(rows) = overlapping_boxes(&boxes) {
        // Every pair is within the budget: the overlapping ones, in the full scan's order.
        for (ca, partners) in rows.iter().enumerate() {
            for &cb in partners {
                search(ca, cb)?;
            }
        }
    } else {
        // The full scan, which counts every pair it passes, tested or not. A long outline has
        // too many pairs for that: only the overlapping ones, which are searched, count against
        // the pair budget, and passing over the others has a budget of its own.
        let (mut passed, mut work) = (0usize, 0usize);
        for (ca, a) in boxes.iter().enumerate() {
            for (cb, b) in boxes.iter().enumerate().skip(ca) {
                passed += 1;
                work += usize::from(!raw.long);
                if work > MAX_PAIR_WORK || passed > MAX_LONG_BOX_PAIRS {
                    return Err(bad("offset crossing search work limit exceeded"));
                }
                if boxes_overlap(a, b) {
                    work += usize::from(raw.long);
                    search(ca, cb)?;
                }
            }
        }
    }
    // At an inner corner the offsets either side always cross close to it; a small corner's
    // overlap can be far finer than the samples, so it is looked for from the corner itself.
    let n = raw.span();
    for (index, piece) in raw.pieces.iter().enumerate() {
        let Src::Corner { sweep, .. } = piece else { continue };
        if !(raw.d * sweep > 0.0) || (!raw.closed && (index == 0 || index + 1 >= raw.pieces.len())) {
            continue;
        }
        let (before, after) = (index as f64, index as f64 + 1.0);
        let near = |u: f64, w: f64| raw.gap(u, before) < 1.0 && raw.gap(w, after) < 1.0;
        if found.iter().any(|c| near(c.u, c.w) || near(c.w, c.u)) {
            continue;
        }
        for eps in [1e-7, 1e-5, 1e-3, 1e-1] {
            let start = if raw.closed { (before - eps).rem_euclid(n) } else { (before - eps).max(0.0) };
            let Ok(crossing) = refine_crossing(raw, start, after + eps) else { continue };
            let (u, w) = (crossing.u.rem_euclid(n), crossing.w.rem_euclid(n));
            // It must lie on the pieces either side of the corner, not on the corner's arc.
            if raw.gap(u, before) < 1.0 && raw.gap(w, after) < 1.0 && raw.gap(u, before) > 0.0 && raw.gap(w, after) > 0.0 {
                let (Ok((pu, _)), Ok((pw, _))) = (raw.locate(u), raw.locate(w)) else { continue };
                if found.iter().any(|c| same_crossing(raw, c, &crossing)) {
                    break;
                }
                if pu != index && pw != index {
                    if found.len() >= MAX_CROSSINGS {
                        return Err(bad("the offset crosses itself too many times"));
                    }
                    found.push(crossing);
                    break;
                }
            }
        }
    }
    Ok(found)
}

/// Is any point of the source nearer to `q` than `|d|`, by more than `slack`? The sampled source gives the
/// candidates; Newton on each nearby local minimum gives the exact distance.
fn nearer_than_offset(raw: &Raw, us: &[f64], src: &[Vec2], near: &Nearness, q: Vec2, slack: f64) -> Result<bool> {
    // A kept point's nearest source point is its own foot, exactly `|d|` away (to rounding);
    // a point inside a small inner corner is nearer by about `|d|·θ²/8`, which for any
    // corner not joined directly is far above this slack.
    let limit = raw.d.abs() * (1.0 - 1e-9) - 1e-12 - slack;
    let Some(candidates) = near_candidates(src, near, q, limit) else { return Ok(true) };
    for i in candidates {
        let Some(&u0) = us.get(i) else { continue };
        let (piece, t0) = raw.locate(u0)?;
        // A sample on a piece boundary is also the end of the previous piece.
        let mut starts = vec![(piece, t0)];
        if t0 == 0.0 {
            if piece > 0 {
                starts.push((piece - 1, 1.0));
            } else if raw.closed {
                starts.push((raw.pieces.len() - 1, 1.0));
            }
        }
        for (piece, mut t) in starts {
            // A corner's source is its single point, already sampled exactly.
            let Some(Src::Seg(seg)) = raw.pieces.get(piece) else { continue };
            for _ in 0..40 {
                let d = seg.derivatives(t, 2).ok_or_else(|| bad("nonfinite offset derivative"))?;
                let (v, a) = (d.first().copied().unwrap_or_default(), d.get(1).copied().unwrap_or_default());
                let h = seg.point_at(t) - q;
                let (f, df) = (h.dot(v), v.dot(v) + h.dot(a));
                if !(df.abs() > 1e-300) {
                    break;
                }
                let next = (t - f / df).clamp(0.0, 1.0);
                if (next - t).abs() < 1e-15 {
                    t = next;
                    break;
                }
                t = next;
            }
            if seg.point_at(t).dist(q) < limit {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Source samples per box of [`Nearness`].
const NEAR_CHUNK: usize = 32;

/// What [`nearer_than_offset`] needs of the sampled source whatever the point it tests, found
/// once per [`kept_arcs`] instead of on every test (#28654).
struct Nearness {
    /// `|d|` plus the longest step between consecutive samples: only samples nearer than this
    /// are refined.
    reach: f64,
    /// Whether each sample lies on a source piece (a piece's first sample included). A corner's
    /// samples all stand for its one point, measured exactly by the scan.
    on_piece: Vec<bool>,
    /// The bounds of each run of `NEAR_CHUNK` samples, grown by `reach` and a margin. Empty (every
    /// sample measured) when a sample or `reach` is not finite or is huge.
    boxes: Vec<solidcraft_geom::Aabb2>,
}

impl Nearness {
    fn new(raw: &Raw, us: &[f64], src: &[Vec2]) -> Nearness {
        let spacing = src.windows(2).map(|w| w[0].dist(w[1])).fold(0.0_f64, f64::max);
        let reach = raw.d.abs() + spacing;
        let on_piece = (0..src.len())
            .map(|i| us.get(i).and_then(|u| raw.locate(*u).ok()).is_some_and(|(p, _)| matches!(raw.pieces.get(p), Some(Src::Seg(_)))))
            .collect();
        let scale = src.iter().map(|p| p.x.abs().max(p.y.abs())).fold(reach, f64::max);
        let tame = reach.is_finite() && scale < 1e150 && src.iter().all(|p| p.x.is_finite() && p.y.is_finite());
        // The margin outweighs the rounding of the grown sides: past one, `q - p` still rounds to at
        // least `reach` on that axis for every sample `p` of the run, so its distance is no smaller.
        let grow = reach + 1e-9 * scale;
        let boxes = if tame {
            src.chunks(NEAR_CHUNK).map(|c| c.iter().copied().collect::<solidcraft_geom::Aabb2>().inflated(grow)).collect()
        } else {
            Vec::new()
        };
        Nearness { reach, on_piece, boxes }
    }
}

#[cfg(test)]
thread_local! {
    /// Distances from a tested point to a source sample (test counter).
    static NEAR_DISTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The samples [`nearer_than_offset`] refines for `q`, as a scan of every sample picks them: on a
/// source piece, nearer than the reach and no farther than either neighbour, nearest first, 64 at
/// most; `None` when a sample is nearer than `limit`. A run whose grown box misses `q` holds none
/// of these (`limit` is below the reach), so it is skipped; a neighbour is measured as it is.
fn near_candidates(src: &[Vec2], near: &Nearness, q: Vec2, limit: f64) -> Option<Vec<usize>> {
    let at = |i: usize| {
        #[cfg(test)]
        NEAR_DISTS.with(|n| n.set(n.get() + 1));
        src.get(i).map_or(f64::INFINITY, |p| p.dist(q))
    };
    let prune = q.x.is_finite() && q.y.is_finite() && !near.boxes.is_empty();
    let mut candidates: Vec<(usize, f64)> = Vec::new();
    for (c, chunk) in src.chunks(NEAR_CHUNK).enumerate() {
        if prune && near.boxes.get(c).is_some_and(|b| !b.contains(q)) {
            continue;
        }
        let first = c * NEAR_CHUNK;
        for i in first..first + chunk.len() {
            let here = at(i);
            if here < limit {
                return None;
            }
            if near.on_piece.get(i) == Some(&true) && here < near.reach {
                let before = if i == 0 { f64::INFINITY } else { at(i - 1) };
                if here <= before && here <= at(i + 1) {
                    candidates.push((i, here));
                }
            }
        }
    }
    // Stable, so equal distances keep the order of their samples, as before.
    candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
    candidates.truncate(64);
    Some(candidates.into_iter().map(|(i, _)| i).collect())
}

/// Where to test whether the stretch `a..b` of the plain offset is kept: the middle of its
/// longest stretch on an offset piece (a corner's arc can be a sliver at an inner corner).
fn test_parameter(raw: &Raw, a: f64, b: f64) -> f64 {
    let mut best = ((a + b) / 2.0, f64::NEG_INFINITY);
    let mut u = a;
    let mut guard = 0;
    while u < b && guard <= raw.pieces.len() + 1 {
        guard += 1;
        let next = (u.floor() + 1.0).min(b);
        let on_piece = raw.locate((u + next) / 2.0).is_ok_and(|(i, _)| matches!(raw.pieces.get(i), Some(Src::Seg(_))));
        if on_piece && next - u > best.1 {
            best = ((u + next) / 2.0, next - u);
        }
        u = next;
    }
    best.0
}

/// The kept arcs of the plain offset, between consecutive crossings.
/// `ends`: where an open offset starts and ends (`0` and the span, unless [`free_ends`] cut
/// them back); a closed one ignores them.
fn kept_arcs(raw: &Raw, crossings: &[Crossing], us: &[f64], src: &[Vec2], ends: (f64, f64)) -> Result<Vec<Arc>> {
    let n = raw.span();
    let norm = |u: f64| if raw.closed { u.rem_euclid(n) } else { u };
    let mut cuts: Vec<(f64, End)> =
        crossings.iter().enumerate().flat_map(|(i, c)| [(norm(c.u), End::Crossing(i)), (norm(c.w), End::Crossing(i))]).collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut bounds = Vec::new();
    if raw.closed {
        match cuts.first().copied() {
            None => bounds.push(((0.0, End::Seam), (n, End::Seam))),
            Some(first) => {
                for (i, cut) in cuts.iter().enumerate() {
                    let next = cuts.get(i + 1).copied().unwrap_or((first.0 + n, first.1));
                    bounds.push((*cut, next));
                }
            }
        }
    } else {
        let mut all = vec![(ends.0, End::Free)];
        all.extend(cuts.into_iter().filter(|c| c.0 > ends.0 && c.0 < ends.1));
        all.push((ends.1, End::Free));
        bounds.extend(all.windows(2).map(|w| (w[0], w[1])));
    }
    let near = Nearness::new(raw, us, src);
    let mut arcs = Vec::new();
    for ((a, start), (b, end)) in bounds {
        if b - a < 1e-9 {
            return Err(bad("the offset crosses itself at an ambiguous point; change the distance slightly"));
        }
        if !nearer_than_offset(raw, us, src, &near, raw.point(test_parameter(raw, a, b))?, 0.0)? {
            arcs.push(Arc { a, b, start, end });
        }
    }
    if arcs.is_empty() {
        return Err(bad("the offset distance leaves nothing on this side of the curve"));
    }
    for i in 0..crossings.len() {
        let ends = arcs.iter().map(|arc| usize::from(arc.start == End::Crossing(i)) + usize::from(arc.end == End::Crossing(i))).sum::<usize>();
        if ends > 2 {
            return Err(bad("the offset crosses itself at an ambiguous point; change the distance slightly"));
        }
    }
    Ok(arcs)
}

/// How much nearer than the distance a stretch of an open offset must come, somewhere, to be cut
/// out: less than a fit's error, more than the slack of two curves joined directly ([`KINK`]).
const DEEP: f64 = OFFSET_TOLERANCE / 4.0;
/// How far from a crossing, in the source's parameter, the points of an open offset are judged: at
/// the crossing itself the two distances are the same.
const NEXT_TO_CROSSING: f64 = 1e-5;

/// The kept arcs of an open plain offset, no point of them nearer to the source than the distance
/// (#36504). The offset stops being kept at its own crossings, and also where one of the source's
/// free ends is the distance away, or its other side is: there it has no crossing, and is cut.
/// `pts` are the offset's points at the samples `us`, `src` the source's.
fn clear_arcs(raw: &Raw, crossings: &[Crossing], us: &[f64], pts: &[Vec2], src: &[Vec2]) -> Result<Vec<Arc>> {
    let near = Nearness::new(raw, us, src);
    let mut tested = us.to_vec();
    // A stretch between two samples shows at its deepest point.
    tested.extend(cad_geom::offset_ends::close_approaches(raw.d.abs(), us, pts, src, |u| raw.point(u).ok().zip(raw.source(u).ok())));
    tested.sort_by(f64::total_cmp);
    let mut cuts: Vec<(f64, End)> = crossings.iter().enumerate().flat_map(|(i, c)| [(c.u, End::Crossing(i)), (c.w, End::Crossing(i))]).collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut all = vec![(0.0, End::Free)];
    all.extend(cuts.into_iter().filter(|c| c.0 > 0.0 && c.0 < raw.span()));
    all.push((raw.span(), End::Free));
    let judge = |slack: f64| {
        let near = &near;
        move |u: f64| raw.point(u).and_then(|q| nearer_than_offset(raw, us, src, near, q, slack)).ok()
    };
    let mut arcs = Vec::new();
    for ((a, start), (b, end)) in all.iter().copied().zip(all.iter().copied().skip(1)) {
        if b - a < 1e-9 {
            return Err(bad("the offset crosses itself at an ambiguous point; change the distance slightly"));
        }
        // A free end is judged where it is; a crossing just beside it.
        let margin = NEXT_TO_CROSSING.min((b - a) / 4.0);
        let from = if start == End::Free { a - 2.0 * margin } else { a };
        let to = if end == End::Free { b + 2.0 * margin } else { b };
        for (lo, hi) in cad_geom::offset_ends::clear_stretches((from, to), &tested, margin, judge(0.0), judge(DEEP)) {
            let (lo, start) = if lo <= a { (a, start) } else { (lo, End::Free) };
            let (hi, end) = if hi >= b { (b, end) } else { (hi, End::Free) };
            if hi - lo > SLIVER {
                arcs.push(Arc { a: lo, b: hi, start, end });
            }
        }
    }
    if arcs.is_empty() {
        return Err(bad("the offset distance leaves nothing on this side of the curve"));
    }
    Ok(arcs)
}

/// Whether the plain offset of an open curve is nowhere nearer to it than the distance. A closed
/// one has crossings wherever it is, and counts as clear here.
fn is_clear(raw: &Raw) -> Result<bool> {
    if raw.closed {
        return Ok(true);
    }
    let us = samples(raw);
    let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>()?;
    let src = us.iter().map(|u| raw.source(*u)).collect::<Result<Vec<_>>>()?;
    let arcs = clear_arcs(raw, &[], &us, &pts, &src);
    Ok(arcs.is_ok_and(|arcs| matches!(arcs[..], [Arc { a, b, .. }] if a <= 0.0 && b >= raw.span())))
}

/// [`is_clear`] of the plain offset of curve `source` of `sk`.
pub(super) fn keeps_distance(sk: &Sketch, source: usize, forward: bool, distance: f64) -> Result<bool> {
    is_clear(&Raw::chain(sk, &[(source, forward)], distance)?)
}

/// Where an open plain offset that never crosses itself is cut back at its free ends, when it
/// runs nearer to the source than the distance there: past a fold over a bend tighter than the
/// distance right at the end, say a spline whose last control points nearly meet, its tail
/// comes back over the source without crossing the rest of the offset (#33927). The cut is
/// solidcore's ([`cad_geom::offset_ends::cut_back_free_ends`]); this gives it the offset's
/// samples and the source-clearance test. `None` when neither end is cut, the offset is closed
/// or it crosses itself (its crossings trim it), or nothing would be left.
fn free_ends(raw: &Raw, us: &[f64], src: &[Vec2], crossings: &[Crossing]) -> Option<(f64, f64)> {
    if raw.closed || !crossings.is_empty() {
        return None;
    }
    let near = Nearness::new(raw, us, src);
    cad_geom::offset_ends::cut_back_free_ends(raw.span(), us, |u| raw.point(u).and_then(|q| nearer_than_offset(raw, us, src, &near, q, 0.0)).ok())
}

/// The plain-offset pieces a kept arc runs over: `(piece, from, to)` in local parameters.
fn arc_pieces(raw: &Raw, arc: &Arc) -> Result<Vec<(usize, f64, f64)>> {
    let mut out = Vec::new();
    let mut u = arc.a;
    while u < arc.b - 1e-12 {
        if out.len() > raw.pieces.len() + 1 {
            return Err(bad("offset arc walk did not terminate"));
        }
        let base = u.floor();
        let next = (base + 1.0).min(arc.b);
        let piece = (base as i64).rem_euclid(raw.pieces.len() as i64) as usize;
        out.push((piece, u - base, next - base));
        u = next;
    }
    // A sliver of a piece at either end is covered by its neighbour's span when both are
    // offset pieces; its end node is still placed exactly on the crossing.
    let seg = |p: Option<&(usize, f64, f64)>| p.is_some_and(|p| matches!(raw.pieces.get(p.0), Some(Src::Seg(_))));
    if out.len() > 1 && out.first().is_some_and(|p| p.2 - p.1 < SLIVER) && seg(out.first()) && seg(out.get(1)) {
        out.remove(0);
    }
    let len = out.len();
    if len > 1 && out.last().is_some_and(|p| p.2 - p.1 < SLIVER) && seg(out.last()) && seg(out.get(len - 2)) {
        out.pop();
    }
    if out.is_empty() || out.iter().any(|p| !(p.2 > p.1)) {
        return Err(bad("offset arc is too short to fit"));
    }
    Ok(out)
}

/// Fit and certify one run of offset pieces. It starts from a few uniform spans per piece
/// and halves only the spans whose certificate fails, refitting until every span passes:
/// sharp bends (a fold's neighbourhood, a set-aside tail) get dense nodes, the rest stays
/// sparse. `first` and `last` are its exact end nodes.
///
/// `fewer_than`: a fit that would hold that many nodes or more is of no use to the caller (it
/// keeps another fit unless this one holds fewer), so the refinement stops there with an error
/// instead of certifying on. Spans are only ever halved, so the count never comes back down.
#[allow(clippy::too_many_arguments)]
fn fit_run(
    raw: &Raw,
    run: &[(usize, f64, f64)],
    first: Vec2,
    last: Vec2,
    periodic: bool,
    divisions: u32,
    fewer_than: Option<usize>,
    work: &mut usize,
) -> Result<Out> {
    let segs = run
        .iter()
        .map(|(i, _, _)| match raw.piece(*i)? {
            Src::Seg(seg) => Ok(*seg),
            Src::Corner { .. } => Err(bad("offset run changed kind")),
        })
        .collect::<Result<Vec<_>>>()?;
    let homogeneous = segs.iter().map(H::from_seg).collect::<Result<Vec<_>>>()?;
    // A periodic fit needs three distinct samples before returning to its first point.
    let divisions = if periodic && run.len() == 1 { 4 } else { divisions };
    // Spans as (piece of the run, from, to) in that piece's parameter.
    let mut spans: Vec<(usize, f64, f64)> = run
        .iter()
        .enumerate()
        .flat_map(|(k, (_, from, to))| {
            (0..divisions).map(move |j| {
                (k, from + (to - from) * f64::from(j) / f64::from(divisions), from + (to - from) * f64::from(j + 1) / f64::from(divisions))
            })
        })
        .collect();
    let mut failure = bad("offset arc could not be fitted");
    for _ in 0..32 {
        if fewer_than.is_some_and(|cap| spans.len() + 1 >= cap) {
            return Err(bad("the offset fit through nodes holds no fewer points than the other fit"));
        }
        if spans.len() + 1 >= crate::MAX_SPLINE_POINTS {
            return Err(bad(&format!("the offset needs too many spline nodes to stay within {OFFSET_TOLERANCE} mm: {failure}")));
        }
        let mut nodes = vec![first];
        let mut ranges = Vec::with_capacity(spans.len());
        for (index, (k, a, b)) in spans.iter().enumerate() {
            let (Some(h), Some(seg)) = (homogeneous.get(*k), segs.get(*k)) else { return Err(bad("offset span out of range")) };
            ranges.push(h.range(*a, *b));
            let mut node = normal_point(seg, *b, raw.d)?;
            // A joint joined directly: the node sits midway between the two pieces' ends.
            if let Some((next, start_at, _)) = spans.get(index + 1)
                && next != k
                && let Some(following) = segs.get(*next)
            {
                node = node.lerp(normal_point(following, *start_at, raw.d)?, 0.5);
            }
            nodes.push(node);
        }
        if let Some(end) = nodes.last_mut() {
            *end = last;
        }
        let cubics = fit_beziers_mode(&nodes, periodic)?;
        if cubics.len() != ranges.len() {
            return Err(bad("offset arc fit has a mismatched span count"));
        }
        let mut failing = Vec::new();
        let mut near = first;
        for (index, (h, c)) in ranges.iter().zip(&cubics).enumerate() {
            if disproven(h, c, raw.d, FIT_TOLERANCE) {
                failure = bad("offset spline is farther from the offset than its tolerance");
                failing.push(index);
                near = c[0];
                continue;
            }
            // Each span's certificate stands on its own; either correspondence proves it.
            let proven = [false, true].into_iter().any(|align_midpoints| {
                match certify(h, c, raw.d, Certificate { tolerance: FIT_TOLERANCE, align_midpoints }, 0, work) {
                    Ok(()) => true,
                    Err(error) => {
                        failure = error;
                        false
                    }
                }
            });
            if !proven {
                failing.push(index);
                near = c[0];
            }
            if *work == 0 {
                return Err(bad("offset certificate work limit exceeded"));
            }
        }
        if failing.is_empty() {
            return Ok(Out::Spline { nodes, cubics, periodic, knots: None });
        }
        let located = |error: &crate::SketchError| {
            bad(&format!("the offset could not be fitted within {OFFSET_TOLERANCE} mm near ({:.3}, {:.3}): {error}", near.x, near.y))
        };
        let mut refined = Vec::with_capacity(spans.len() + failing.len());
        for (index, (k, a, b)) in spans.iter().copied().enumerate() {
            if failing.binary_search(&index).is_ok() {
                let mid = (a + b) / 2.0;
                if !(mid > a && mid < b) {
                    return Err(located(&failure));
                }
                refined.push((k, a, mid));
                refined.push((k, mid, b));
            } else {
                refined.push((k, a, b));
            }
        }
        spans = refined;
    }
    Err(failure)
}

/// Fit one kept arc: a spline for each run of offset pieces, an exact arc for each corner.
/// `held`: the curves a rebuild holds for this arc's outputs, in order (empty for a new offset).
/// A run whose held curve is a spline stays a spline: a source read back in another form (an
/// arc's projection read as a spline, or the other way round, #21018) rebuilds the curves it
/// made instead of refusing.
fn fit_arc(raw: &Raw, arc: &Arc, crossings: &[Crossing], mode: Fit, held: &[CurveKind], work: &mut usize) -> Result<Fitted> {
    let pieces = arc_pieces(raw, arc)?;
    let at = |end: End, u: f64| match end {
        End::Crossing(i) => crossings.get(i).map(|c| c.at).ok_or_else(|| bad("offset crossing vanished")),
        End::Free | End::Seam => raw.point(u),
    };
    let (first, last) = (at(arc.start, arc.a)?, at(arc.end, arc.b)?);
    let is_corner = |p: &(usize, f64, f64)| matches!(raw.pieces.get(p.0), Some(Src::Corner { .. }));
    // A fresh offset also ends a run where a source line or arc meets a piece of another kind
    // smoothly (no corner between them), so that line or arc keeps its form.
    let kind = |p: &(usize, f64, f64)| raw.kinds.get(p.0).copied().unwrap_or(Kind::Free);
    let splits = |a: &(usize, f64, f64), b: &(usize, f64, f64)| mode == Fit::Exact && (kind(a) != kind(b) || (kind(a) == Kind::Line && a.0 != b.0));
    let mut outs = Vec::new();
    let mut start = 0;
    let mut node = first;
    while start < pieces.len() {
        let corner = pieces.get(start).is_some_and(is_corner);
        let mut end = start + 1;
        while end < pieces.len()
            && !corner
            && !pieces.get(end).is_some_and(is_corner)
            && !pieces.get(end - 1).zip(pieces.get(end)).is_some_and(|(a, b)| splits(a, b))
        {
            end += 1;
        }
        // One spline cannot hold a long outline's run: it is fitted in near-equal parts.
        if raw.long {
            let length = end - start;
            end = start + length.div_ceil(length.div_ceil(RUN_PIECES));
        }
        let run = pieces.get(start..end).ok_or_else(|| bad("offset run out of range"))?;
        let (piece, from, to) = run.last().copied().ok_or_else(|| bad("empty offset run"))?;
        // Runs share their boundary node: the start of the following run, which for a
        // corner lies exactly on its arc. Two runs that meet without a corner share the point
        // midway between their ends, as two pieces of one run do (`fit_run`).
        let next = match pieces.get(end) {
            None => last,
            Some(following @ (index, start_at, _)) => {
                let starts = raw.piece_point(*index, *start_at)?;
                if corner || is_corner(following) { starts } else { raw.piece_point(piece, to)?.lerp(starts, 0.5) }
            }
        };
        if corner {
            let Src::Corner { at, sweep, .. } = raw.piece(piece)? else { return Err(bad("offset run changed kind")) };
            outs.push(Out::Arc { center: *at, start: node, end: next, sweep: sweep * (to - from) });
        } else if let Some(out) =
            (mode == Fit::Exact && !matches!(held.get(outs.len()), Some(CurveKind::Spline { .. }))).then(|| exact_run(raw, run, node, next)).flatten()
        {
            outs.push(out);
        } else {
            let periodic = arc.start == End::Seam && arc.end == End::Seam && start == 0 && end == pieces.len();
            if mode == Fit::Exact && !periodic {
                // The one of the two fits that holds fewer points: a B-spline of Hermite pieces
                // ([`hermite_run`]), or the spline through nodes from one span per piece.
                let size = |out: &Out| match out {
                    Out::Spline { nodes, .. } => nodes.len(),
                    _ => usize::MAX,
                };
                // A rebuild whose held curve is a spline of one of the two forms tries that form
                // first: the other is fitted only when it fails, as the rebuild keeps the form.
                let out = match held.get(outs.len()) {
                    Some(CurveKind::Spline { control: true, .. }) => hermite_run(raw, run, node, next, work).ok(),
                    Some(CurveKind::Spline { control: false, .. }) => fit_run(raw, run, node, next, false, 1, None, work).ok(),
                    _ => None,
                };
                if let Some(out) = out {
                    outs.push(out);
                    node = next;
                    start = end;
                    continue;
                }
                // The fit through nodes is kept only when it holds fewer points than the Hermite
                // one, so it stops refining once it cannot.
                let hermite = hermite_run(raw, run, node, next, work);
                let through = fit_run(raw, run, node, next, false, 1, hermite.as_ref().ok().map(size), work);
                let out = match (hermite, through) {
                    (Ok(a), Ok(b)) => {
                        if size(&b) < size(&a) {
                            b
                        } else {
                            a
                        }
                    }
                    (Ok(a), Err(_)) => a,
                    (Err(_), Ok(b)) => b,
                    (Err(_), Err(_)) => fit_run(raw, run, node, next, false, 2, None, work)?,
                };
                outs.push(out);
            } else {
                outs.push(fit_run(raw, run, node, next, periodic, 2, None, work)?);
            }
        }
        node = next;
        start = end;
    }
    Ok(Fitted { outs, start: arc.start, end: arc.end })
}

/// A run of the plain offset as one cubic B-spline on the source's own pieces (#4590 on the
/// tracker): each span is the cubic Hermite piece through the exact offset's points and
/// parameter derivatives at its ends (the source's velocity scaled by `1 - d k`), from one span
/// per source piece, and a span is halved only where its certificate fails, as `fit_run` does.
/// The spans share their end points; where two meet with one derivative (inside a source piece,
/// or across a joint the source crosses smoothly) they share a double knot, elsewhere a triple
/// one, so the curve is exactly its certified pieces. An offset of a Bezier takes a handful of
/// control points where a fit through nodes took 65.
fn hermite_run(raw: &Raw, run: &[(usize, f64, f64)], first: Vec2, last: Vec2, work: &mut usize) -> Result<Out> {
    let segs = run
        .iter()
        .map(|(i, _, _)| match raw.piece(*i)? {
            Src::Seg(seg) => Ok(*seg),
            Src::Corner { .. } => Err(bad("offset run changed kind")),
        })
        .collect::<Result<Vec<_>>>()?;
    let homogeneous = segs.iter().map(H::from_seg).collect::<Result<Vec<_>>>()?;
    // The exact offset's point and parameter derivative on piece `k` at `t`.
    let jet = |k: usize, t: f64| -> Result<(Vec2, Vec2)> {
        let seg = segs.get(k).ok_or_else(|| bad("offset span out of range"))?;
        let d = seg.derivatives(t, 2).ok_or_else(|| bad("nonfinite offset derivative"))?;
        let (v, a) = (d.first().copied().unwrap_or_default(), d.get(1).copied().unwrap_or_default());
        let speed = v.len();
        if !(speed > 1e-12) || !speed.is_finite() {
            return Err(bad("offset source has a stationary tangent"));
        }
        let curvature = v.cross(a) / speed.det_powi(3);
        let velocity = v * (1.0 - raw.d * curvature);
        // A span the offset runs backwards over (inside a fold) is not a span of this curve.
        if !(1.0 - raw.d * curvature > 0.0) {
            return Err(bad("offset runs backwards over a fold"));
        }
        Ok((normal_point(seg, t, raw.d)?, velocity))
    };
    let mut spans: Vec<(usize, f64, f64)> = run.iter().enumerate().map(|(k, (_, from, to))| (k, *from, *to)).collect();
    let mut failure = bad("offset arc could not be fitted");
    // Spans already proven, with the cubic proven: a span's cubic depends only on its own two
    // ends, so a span a refinement keeps is proven once.
    let mut proven_spans: Vec<((usize, u64, u64), [Vec2; 4])> = Vec::new();
    for _ in 0..32 {
        if 3 * spans.len() + 1 >= crate::MAX_SPLINE_POINTS {
            return Err(bad(&format!("the offset needs too many control points to stay within {OFFSET_TOLERANCE} mm: {failure}")));
        }
        let count = spans.len();
        // The node each span starts at: the run's own first node, a point of the offset inside
        // a piece, midway between two pieces' ends where they are joined directly.
        let mut nodes = Vec::with_capacity(count + 1);
        let mut jets = Vec::with_capacity(count);
        for (index, (k, a, b)) in spans.iter().enumerate() {
            let (start, start_velocity) = jet(*k, *a)?;
            let (end, end_velocity) = jet(*k, *b)?;
            if index == 0 {
                nodes.push(first);
            } else if let Some(previous) = nodes.last_mut()
                && spans.get(index - 1).is_some_and(|p| p.0 != *k)
            {
                *previous = previous.lerp(start, 0.5);
            }
            nodes.push(end);
            jets.push((start_velocity, end_velocity));
        }
        if let Some(end) = nodes.last_mut() {
            *end = last;
        }
        let mut cubics = Vec::with_capacity(count);
        let mut failing = Vec::new();
        for (index, ((k, a, b), (v0, v1))) in spans.iter().zip(&jets).enumerate() {
            let (Some(h), Some(&p0), Some(&p3)) = (homogeneous.get(*k), nodes.get(index), nodes.get(index + 1)) else {
                return Err(bad("offset span out of range"));
            };
            let third = (b - a) / 3.0;
            let cubic = [p0, p0 + *v0 * third, p3 - *v1 * third, p3];
            let key = (*k, a.to_bits(), b.to_bits());
            if proven_spans.iter().any(|(known, proven)| *known == key && *proven == cubic) {
                cubics.push(cubic);
                continue;
            }
            let range = h.range(*a, *b);
            if disproven(&range, &cubic, raw.d, FIT_TOLERANCE) {
                failure = bad("offset spline is farther from the offset than its tolerance");
                failing.push(index);
                cubics.push(cubic);
                continue;
            }
            // Either certificate proves a span: the Hermite one where the fit is close over a
            // long span, the chord one ([`certify`]) where the curves bend a lot but little. The
            // chord one goes first: it is the cheaper of the two, and the Hermite one fails on
            // most spans only after all its levels. A span is proven when either passes, so the
            // order changes only the time.
            let proven = [false, true].into_iter().any(|align_midpoints| {
                match certify(&range, &cubic, raw.d, Certificate { tolerance: FIT_TOLERANCE, align_midpoints }, 0, work) {
                    Ok(()) => true,
                    Err(error) => {
                        failure = error;
                        false
                    }
                }
            }) || certify_hermite(&range, &cubic, raw.d, FIT_TOLERANCE, work).is_ok();
            if proven {
                proven_spans.push((key, cubic));
            } else {
                failing.push(index);
            }
            if *work == 0 {
                return Err(bad("offset certificate work limit exceeded"));
            }
            cubics.push(cubic);
        }
        if failing.is_empty() {
            return Ok(bspline_of(&spans, cubics));
        }
        let mut refined = Vec::with_capacity(count + failing.len());
        for (index, (k, a, b)) in spans.iter().copied().enumerate() {
            if failing.binary_search(&index).is_ok() {
                let mid = (a + b) / 2.0;
                if !(mid > a && mid < b) {
                    return Err(failure);
                }
                refined.push((k, a, mid));
                refined.push((k, mid, b));
            } else {
                refined.push((k, a, b));
            }
        }
        spans = refined;
    }
    Err(failure)
}

/// Whether a span is certainly not within `tolerance` of the exact offset (of `h` at `distance`),
/// so no certificate can prove it: a point of the exact offset, at a quarter, the middle or
/// three quarters of the span, lies farther than `tolerance` from every point of `cubic`. Both
/// certificates prove that every point of the offset is within the tolerance of the cubic, so a
/// span this finds is one they fail on, after all their work (up to a thousand interval
/// enclosures for a long span); it is refined at once instead. A span it can't tell is
/// certified as before, so what is proven does not change.
fn disproven(h: &H, cubic: &[Vec2; 4], distance: f64, tolerance: f64) -> bool {
    [0.5, 0.25, 0.75].into_iter().any(|u| h.split(u).0.normal_end(true, distance).is_ok_and(|p| beyond(p, cubic, tolerance)))
}

/// Whether `p` is farther than `tolerance` (and rounding) from every point of the cubic Bézier
/// `cubic`: each half of a de Casteljau split lies in the box of its control points, so a box
/// that far away clears its half. `false` where a control polygon end is within the tolerance,
/// or the split runs 16 deep without clearing every half.
fn beyond(p: Vec2, cubic: &[Vec2; 4], tolerance: f64) -> bool {
    let far = tolerance + 1e-9;
    let mut stack = vec![(*cubic, 0u8)];
    while let Some((c, depth)) = stack.pop() {
        let (lo, hi) = bounds(&c);
        let gap = Vec2::new((lo.x - p.x).max(p.x - hi.x).max(0.0), (lo.y - p.y).max(p.y - hi.y).max(0.0));
        if gap.len() > far {
            continue;
        }
        if c[0].dist(p) <= far || c[3].dist(p) <= far || depth >= 16 {
            return false;
        }
        let half = |a: Vec2, b: Vec2| a.lerp(b, 0.5);
        let (m01, m12, m23) = (half(c[0], c[1]), half(c[1], c[2]), half(c[2], c[3]));
        let (m012, m123) = (half(m01, m12), half(m12, m23));
        let mid = half(m012, m123);
        stack.push(([c[0], m01, m012, mid], depth + 1));
        stack.push(([mid, m123, m23, c[3]], depth + 1));
    }
    true
}

/// The certified Hermite pieces `cubics` of `spans` as one clamped cubic B-spline over the
/// spans' parameter lengths: a triple knot where two pieces meet, double where they meet with
/// one derivative (the shared node then lies where the two inner control points put it, to
/// rounding), which drops that node from the control points.
fn bspline_of(spans: &[(usize, f64, f64)], cubics: Vec<[Vec2; 4]>) -> Out {
    let lengths: Vec<f64> = spans.iter().map(|(_, a, b)| b - a).collect();
    let scale = 1.0 + cubics.iter().flatten().fold(0.0_f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
    let mut controls = Vec::with_capacity(2 * cubics.len() + 2);
    let mut knots = vec![0.0; 4];
    let mut u = 0.0;
    for (index, cubic) in cubics.iter().enumerate() {
        if index == 0 {
            controls.push(cubic[0]);
        }
        controls.push(cubic[1]);
        controls.push(cubic[2]);
        u += lengths.get(index).copied().unwrap_or(1.0);
        match (cubics.get(index + 1), lengths.get(index), lengths.get(index + 1)) {
            (Some(next), Some(&h0), Some(&h1)) => {
                let smooth = (cubic[2] * h1 + next[1] * h0) * (1.0 / (h0 + h1));
                if smooth.dist(cubic[3]) <= 1e-9 * scale {
                    knots.extend([u, u]);
                } else {
                    controls.push(cubic[3]);
                    knots.extend([u, u, u]);
                }
            }
            _ => {
                controls.push(cubic[3]);
                knots.extend([u; 4]);
            }
        }
    }
    Out::Spline { nodes: controls, cubics, periodic: false, knots: Some(knots) }
}

/// The offset of a run that is all one source line, or all one source arc, as that line or an
/// arc about the arc's centre from `first` to `last`; `None` for any other run, and where an
/// end is not on the exact offset to rounding (a joint joined directly, a crossing found off
/// it), which is fitted as before. A run's ends are corners, crossings or the chain's ends, so
/// this gives as many curves as a fit does.
fn exact_run(raw: &Raw, run: &[(usize, f64, f64)], first: Vec2, last: Vec2) -> Option<Out> {
    let kind = *raw.kinds.get(run.first()?.0)?;
    if run.iter().any(|(i, _, _)| raw.kinds.get(*i) != Some(&kind)) {
        return None;
    }
    // Rounding of a point the size of the sketch, and a run too short to be a curve of its own.
    let scale = 1.0 + first.len().max(last.len());
    let rounding = 1e-9 * scale;
    if !(first.dist(last) > 1e3 * rounding) {
        return None;
    }
    match kind {
        Kind::Free => None,
        Kind::Line => {
            let [(i, _, _)] = run else { return None };
            let Ok(Src::Seg(seg @ Seg2::Line { .. })) = raw.piece(*i) else { return None };
            let (a, b) = (normal_point(seg, 0.0, raw.d).ok()?, normal_point(seg, 1.0, raw.d).ok()?);
            let direction = (b - a).normalized()?;
            let off = |p: Vec2| (p - a).cross(direction).abs();
            (off(first) <= rounding && off(last) <= rounding && (last - first).dot(direction) > 0.0).then_some(Out::Line { start: first, end: last })
        }
        Kind::Circle { center, radius, ccw } => {
            // The offset runs the source's way round while it stays on the source's side of
            // the centre; past it (a distance beyond the radius, inward) it turns back.
            let (r0, r1) = (center.dist(first), center.dist(last));
            let along = if ccw { radius - raw.d } else { radius + raw.d };
            if !(along > 1e3 * rounding) || (r0 - along).abs() > rounding || (r1 - along).abs() > rounding {
                return None;
            }
            let (u, v) = (first - center, last - center);
            let mut sweep = u.cross(v).det_atan2(u.dot(v));
            if ccw && sweep <= 0.0 {
                sweep += std::f64::consts::TAU;
            } else if !ccw && sweep >= 0.0 {
                sweep -= std::f64::consts::TAU;
            }
            // The source turns at most once round within one run.
            let turned: f64 = run
                .iter()
                .filter_map(|(i, from, to)| match raw.piece(*i) {
                    Ok(Src::Seg(Seg2::Conic { a, b, .. })) => {
                        let (p, q) = (*a - center, *b - center);
                        Some(p.cross(q).det_atan2(p.dot(q)).abs() * (to - from))
                    }
                    _ => None,
                })
                .sum();
            ((sweep.abs() - turned).abs() < 0.5).then_some(Out::Arc { center, start: first, end: last, sweep })
        }
    }
}

/// The kept arc of an open smooth plain offset with nothing to trim: the whole run, fitted as
/// `mode` fits it, and the fit proven simple.
fn smooth_fitted(raw: &Raw, mode: Fit, held: &[CurveKind]) -> Result<Vec<Fitted>> {
    if raw.closed || raw.pieces.iter().any(|p| matches!(p, Src::Corner { .. })) {
        return Err(bad("the offset is not one smooth open run"));
    }
    let arc = Arc { a: 0.0, b: raw.span(), start: End::Free, end: End::Free };
    let mut work = MAX_OFFSET_WORK;
    let fitted = vec![fit_arc(raw, &arc, &[], mode, held, &mut work)?];
    verify_trimmed(&fitted)?;
    Ok(fitted)
}

/// A fingerprint of everything a chain offset's rebuild reads ([`Sketch::rebuild_fit`]): the
/// plain offset, bit for bit (the source's exact pieces, the distance, the corners between them),
/// how many sources it runs over, the forms of the curves it holds, whether they hold a short piece
/// (`short`, [`Sketch::holds_short_piece`]), and the tolerance and work
/// budget the fit is certified with. Two 64-bit hashes, seeded apart, as the profile cache keys
/// its islands.
fn rebuild_key(raw: &Raw, sources: usize, held: &[CurveKind], short: bool, clear: bool) -> u128 {
    use std::hash::{Hash, Hasher};
    let mut h = [std::collections::hash_map::DefaultHasher::new(), std::collections::hash_map::DefaultHasher::new()];
    1u8.hash(&mut h[1]);
    let bits = |p: Vec2| (p.x.to_bits(), p.y.to_bits());
    for x in &mut h {
        (OFFSET_TOLERANCE.to_bits(), MAX_OFFSET_WORK, raw.d.to_bits(), raw.closed, clear, sources, raw.pieces.len(), raw.kinds.len()).hash(x);
        for piece in &raw.pieces {
            match piece {
                Src::Seg(seg) => {
                    0u8.hash(x);
                    crate::profiles::hash_seg(seg, x);
                }
                Src::Corner { at, from, sweep } => (1u8, bits(*at), bits(*from), sweep.to_bits()).hash(x),
            }
        }
        for kind in &raw.kinds {
            match kind {
                Kind::Free => 0u8.hash(x),
                Kind::Line => 1u8.hash(x),
                Kind::Circle { center, radius, ccw } => (2u8, bits(*center), radius.to_bits(), *ccw).hash(x),
            }
        }
        (held.len(), short).hash(x);
        for kind in held {
            std::mem::discriminant(kind).hash(x);
            if let CurveKind::Spline { pts, control, degree, periodic, nurbs, .. } = kind {
                (pts.len(), *control, *degree, *periodic, nurbs.is_some()).hash(x);
            }
        }
    }
    let [a, b] = h;
    (u128::from(a.finish()) << 64) | u128::from(b.finish())
}

/// The last chain offset rebuilds, by [`rebuild_key`]: a sketch is solved over and over (every
/// edit, every drag step, every preview), and a chain offset whose source and distance did not
/// change rebuilds to the very same curves, which the cache hands back instead of certifying
/// the fit again.
mod rebuilt {
    use std::sync::Arc;

    use super::Fitted;

    /// Enough for every chain offset of a few open sketches; the oldest goes first.
    const MAX_ENTRIES: usize = 64;

    type Entries = Vec<(u128, Arc<Vec<Fitted>>)>;

    /// The entries, shared by every thread (the app solves a sketch on whichever thread runs the
    /// edit).
    #[cfg(not(test))]
    pub(super) fn with_entries<T>(f: impl FnOnce(&mut Entries) -> T) -> Option<T> {
        use std::sync::{Mutex, OnceLock};
        static CACHE: OnceLock<Mutex<Entries>> = OnceLock::new();
        let mut entries = CACHE.get_or_init(Mutex::default).lock().ok()?;
        Some(f(&mut entries))
    }

    /// In tests, each test thread's own entries, so tests running beside each other never evict
    /// what another one counts on.
    #[cfg(test)]
    pub(super) fn with_entries<T>(f: impl FnOnce(&mut Entries) -> T) -> Option<T> {
        thread_local! {
            static CACHE: std::cell::RefCell<Entries> = const { std::cell::RefCell::new(Vec::new()) };
        }
        CACHE.with(|entries| entries.try_borrow_mut().ok().map(|mut entries| f(&mut entries)))
    }

    pub(super) fn get(key: u128) -> Option<Arc<Vec<Fitted>>> {
        with_entries(|entries| entries.iter().rev().find(|(k, _)| *k == key).map(|(_, fitted)| Arc::clone(fitted))).flatten()
    }

    pub(super) fn put(key: u128, fitted: &Arc<Vec<Fitted>>) {
        with_entries(|entries| {
            entries.retain(|(k, _)| *k != key);
            if entries.len() >= MAX_ENTRIES {
                entries.remove(0);
            }
            entries.push((key, Arc::clone(fitted)));
        });
    }

    // Fits a rebuild computed on this thread, the cache missed (tests count them).
    #[cfg(test)]
    thread_local! {
        pub(super) static FITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
}

fn bounds(points: &[Vec2]) -> (Vec2, Vec2) {
    let lo = points.iter().fold(Vec2::new(f64::INFINITY, f64::INFINITY), |m, p| Vec2::new(m.x.min(p.x), m.y.min(p.y)));
    let hi = points.iter().fold(Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY), |m, p| Vec2::new(m.x.max(p.x), m.y.max(p.y)));
    (lo, hi)
}

/// A piece of the result for the simplicity proof, with a convex hull that contains it.
#[derive(Clone, Copy)]
enum Prim {
    Cubic([Vec2; 4]),
    /// An arc of at most a quarter turn with its exact (shared) end nodes.
    Arc {
        center: Vec2,
        radius: f64,
        start_angle: f64,
        sweep: f64,
        p0: Vec2,
        p1: Vec2,
    },
}

/// At most four points (a hull, or some of its points), kept on the stack: the first `len`.
#[derive(Clone, Copy)]
struct Points {
    points: [Vec2; 4],
    len: usize,
}

impl Points {
    fn as_slice(&self) -> &[Vec2] {
        self.points.get(..self.len).unwrap_or(&self.points)
    }
}

impl Prim {
    fn hull(&self) -> Points {
        match *self {
            Prim::Cubic(c) => Points { points: c, len: 4 },
            Prim::Arc { center, radius, start_angle, sweep, p0, p1 } => {
                // The tangents at the ends meet at the apex; a little slack covers the
                // nodes' rounding off the exact circle.
                let half = sweep / 2.0;
                let apex = center + Vec2::from_angle(start_angle + half) * (radius / half.det_cos() * (1.0 + 1e-9) + 1e-9);
                Points { points: [p0, apex, p1, p1], len: 3 }
            }
        }
    }
    fn halves(&self) -> (Prim, Prim) {
        match *self {
            Prim::Cubic(c) => {
                let (ab, bc, cd) = (c[0].lerp(c[1], 0.5), c[1].lerp(c[2], 0.5), c[2].lerp(c[3], 0.5));
                let (abc, bcd) = (ab.lerp(bc, 0.5), bc.lerp(cd, 0.5));
                let m = abc.lerp(bcd, 0.5);
                (Prim::Cubic([c[0], ab, abc, m]), Prim::Cubic([m, bcd, cd, c[3]]))
            }
            Prim::Arc { center, radius, start_angle, sweep, p0, p1 } => {
                let half = sweep / 2.0;
                let mid = center + Vec2::from_angle(start_angle + half) * radius;
                (
                    Prim::Arc { center, radius, start_angle, sweep: half, p0, p1: mid },
                    Prim::Arc { center, radius, start_angle: start_angle + half, sweep: half, p0: mid, p1 },
                )
            }
        }
    }
    fn locally_simple(&self) -> bool {
        match self {
            Prim::Cubic(c) => {
                let chord = c[3] - c[0];
                c.windows(2).all(|p| (p[1] - p[0]).dot(chord) > 1e-18)
            }
            Prim::Arc { sweep, .. } => sweep.abs() <= std::f64::consts::FRAC_PI_2 + 1e-12,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Calls of [`apart`], subdivisions included (test counter).
    static APART_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Do the convex hulls of two pieces meet nowhere except (when given) at the one node
/// they share? Proven by bounding boxes, separating axes, and a separating line through
/// the shared node, subdividing where those are not yet decisive.
fn apart(a: &Prim, b: &Prim, depth: u8, work: &mut usize) -> bool {
    #[cfg(test)]
    APART_CALLS.with(|n| n.set(n.get() + 1));
    if *work == 0 {
        return false;
    }
    *work -= 1;
    let (ha, hb) = (a.hull(), b.hull());
    let (ha, hb) = (ha.as_slice(), hb.as_slice());
    let (Some(&a0), Some(&a1), Some(&b0), Some(&b1)) = (ha.first(), ha.last(), hb.first(), hb.last()) else { return false };
    let shared = [a0, a1].into_iter().find(|p| *p == b0 || *p == b1);
    let (la, ua) = bounds(ha);
    let (lb, ub) = bounds(hb);
    if shared.is_none() && (ua.x < lb.x || ub.x < la.x || ua.y < lb.y || ub.y < la.y) {
        return true;
    }
    let apart_along = |n: Vec2| {
        let range = |h: &[Vec2]| h.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.dot(n)), hi.max(p.dot(n))));
        let ((alo, ahi), (blo, bhi)) = (range(ha), range(hb));
        ahi < blo || bhi < alo
    };
    match shared {
        None => {
            if [a1 - a0, b1 - b0].iter().any(|d| apart_along(d.perp())) {
                return true;
            }
        }
        Some(x) => {
            let others = |h: &[Vec2]| {
                let mut others = Points { points: [x; 4], len: 0 };
                for p in h.iter().filter(|p| **p != x) {
                    if let Some(slot) = others.points.get_mut(others.len) {
                        *slot = *p;
                        others.len += 1;
                    }
                }
                others
            };
            let (oa, ob) = (others(ha), others(hb));
            let (oa, ob) = (oa.as_slice(), ob.as_slice());
            // Both ends at the shared node means the pieces close a loop on themselves.
            if oa.len() + 1 < ha.len() || ob.len() + 1 < hb.len() || oa.is_empty() || ob.is_empty() {
                return false;
            }
            let leg = |o: &[Vec2]| o.iter().fold(Vec2::ZERO, |s, p| s + (*p - x)).normalized();
            let near = |h: &[Vec2]| {
                let p = if h.first() == Some(&x) { h.get(1) } else { h.len().checked_sub(2).and_then(|i| h.get(i)) };
                p.and_then(|p| (*p - x).normalized())
            };
            let candidates = [leg(ob).zip(leg(oa)).map(|(b, a)| b - a), near(hb).zip(near(ha)).map(|(b, a)| b - a)];
            let separates = |n: Vec2| {
                n.normalized().is_some_and(|n| {
                    let scale = 1e-12 * (1.0 + x.len());
                    oa.iter().all(|p| (*p - x).dot(n) < -scale) && ob.iter().all(|p| (*p - x).dot(n) > scale)
                })
            };
            if candidates.into_iter().flatten().any(separates) {
                return true;
            }
        }
    }
    if depth >= 14 {
        return false;
    }
    // Split the larger piece; a half that no longer holds the shared node is compared plainly.
    if (ua - la).len() >= (ub - lb).len() {
        let (a0, a1) = a.halves();
        apart(&a0, b, depth + 1, work) && apart(&a1, b, depth + 1, work)
    } else {
        let (b0, b1) = b.halves();
        apart(a, &b0, depth + 1, work) && apart(a, &b1, depth + 1, work)
    }
}

/// Every piece locally simple, and no two pieces of the result meeting anywhere but at a
/// node they share.
fn verify_trimmed(fitted: &[Fitted]) -> Result<()> {
    let mut prims = Vec::new();
    for out in fitted.iter().flat_map(|f| f.outs.iter()) {
        match out {
            Out::Spline { cubics, .. } => prims.extend(cubics.iter().map(|c| Prim::Cubic(*c))),
            Out::Line { start, end } => prims.push(Prim::Cubic([*start, start.lerp(*end, 1.0 / 3.0), start.lerp(*end, 2.0 / 3.0), *end])),
            Out::Arc { center, start, end, sweep } => {
                let mut pending = vec![Prim::Arc {
                    center: *center,
                    radius: center.dist(*start),
                    start_angle: (*start - *center).angle(),
                    sweep: *sweep,
                    p0: *start,
                    p1: *end,
                }];
                while let Some(prim) = pending.pop() {
                    match prim {
                        Prim::Arc { sweep, .. } if sweep.abs() > std::f64::consts::FRAC_PI_4 => {
                            let (a, b) = prim.halves();
                            pending.push(b);
                            pending.push(a);
                        }
                        _ => prims.push(prim),
                    }
                }
            }
        }
    }
    if prims.iter().any(|p| !p.locally_simple()) {
        return Err(bad("trimmed offset spline cannot be certified locally simple"));
    }
    pairs_apart(&prims, MAX_PAIR_WORK)
}

/// Whether every two pieces are [`apart`], tried in order within `budget` units of work in all.
fn pairs_apart(prims: &[Prim], budget: usize) -> Result<()> {
    const LIMIT: &str = "trimmed offset certificate work limit exceeded";
    let mut work = budget;
    let check = |i: usize, j: usize, work: &mut usize| {
        let (Some(a), Some(b)) = (prims.get(i), prims.get(j)) else { return Ok(()) };
        if apart(a, b, 0, work) {
            return Ok(());
        }
        Err(bad(if *work == 0 { LIMIT } else { "trimmed offset self-intersection or ambiguous close contact" }))
    };
    // A pair whose hull boxes are apart shares no node (one would lie in both boxes): `apart`
    // passes it on its first test, for one unit of work. The sweep skips such pairs and only
    // spends that work. With more pairs than the budget the scan fails within it anyway: it then
    // runs pair by pair as before (as on non-finite boxes), so the sweep never holds more pairs
    // than the budget.
    let boxes: Vec<(Vec2, Vec2)> = prims.iter().map(|p| bounds(p.hull().as_slice())).collect();
    let pairs = prims.len().saturating_mul(prims.len().saturating_sub(1)) / 2;
    let Some(rows) = (pairs <= budget).then(|| overlapping_boxes(&boxes)).flatten() else {
        for i in 0..prims.len() {
            for j in i + 1..prims.len() {
                check(i, j, &mut work)?;
            }
        }
        return Ok(());
    };
    for (i, row) in rows.iter().enumerate() {
        // `next`: the first pair of this row not yet accounted for.
        let mut next = i + 1;
        for &j in row.iter().filter(|&&j| j > i) {
            work = work.checked_sub(j - next).ok_or_else(|| bad(LIMIT))?;
            check(i, j, &mut work)?;
            next = j + 1;
        }
        work = work.checked_sub(prims.len() - next).ok_or_else(|| bad(LIMIT))?;
    }
    Ok(())
}

/// Whether the plain offset folds at one of a few points of each piece (32 per piece, evenly):
/// the distance at least the radius of the bend there on the offset's side. A point found is a
/// fold; a fold between the points is not looked for (the caller then goes on as if none).
fn folds_at_a_sample(raw: &Raw) -> bool {
    const PER: usize = 32;
    let n = raw.pieces.len();
    (0..=n * PER).any(|j| {
        let u = (j as f64 / PER as f64).min(raw.span());
        matches!(raw.local(u), Ok(Some((_, k))) if raw.d * k >= 1.0)
    })
}

/// The tightest bend on the offset side (radius and the source point there), if the
/// distance is larger than it.
fn tightest_fold(raw: &Raw, us: &[f64]) -> Option<(f64, Vec2, f64)> {
    let mut worst: Option<(f64, Vec2, f64)> = None;
    for u in us {
        let Ok(Some((_, k))) = raw.local(*u) else { continue };
        if raw.d * k >= 1.0 {
            let radius = 1.0 / k.abs();
            if worst.is_none_or(|(r, _, _)| radius < r)
                && let Ok(p) = raw.source(*u)
            {
                worst = Some((radius, p, *u));
            }
        }
    }
    worst
}

/// Parameters at which the plain offset is sampled: uniform, refined wherever the offset
/// turns sharply or reverses between two samples, so a small fold (near a zero-length
/// handle, say) is not stepped over.
fn samples(raw: &Raw) -> Vec<f64> {
    let per = (MAX_SAMPLES / 4 / raw.pieces.len().max(1)).clamp(16, 512);
    let mut out = Vec::new();
    let direction = |u: f64| raw.velocity(u).ok().and_then(Vec2::normalized);
    let mut budget = MAX_SAMPLES;
    for j in 0..raw.pieces.len() * per {
        let (a, b) = (j as f64 / per as f64, (j + 1) as f64 / per as f64);
        out.push(a);
        // Depth-first refinement of [a, b], emitting interior samples in order.
        let mut stack = vec![(a, b, 0u8)];
        while let Some((lo, hi, depth)) = stack.pop() {
            let turn = match (direction(lo), direction(hi)) {
                (Some(p), Some(q)) => p.cross(q).det_atan2(p.dot(q)).abs(),
                _ => f64::INFINITY,
            };
            if turn <= 0.35 || depth >= 16 || budget == 0 {
                if lo > a {
                    out.push(lo);
                }
                continue;
            }
            budget -= 1;
            let mid = (lo + hi) / 2.0;
            stack.push((mid, hi, depth + 1));
            stack.push((lo, mid, depth + 1));
        }
    }
    out.push(raw.span());
    out.dedup();
    out
}

/// An error that names the bend the offset folds over, when it does, and the curve of the chain
/// `order` it is on, so a long outline says which curve to redraw (#33927).
fn explain(sk: &Sketch, order: &[(usize, bool)], raw: &Raw, us: &[f64], distance: f64, error: crate::SketchError) -> crate::SketchError {
    match tightest_fold(raw, us) {
        Some((radius, at, u)) => {
            let curve = raw
                .locate(u)
                .ok()
                .and_then(|(piece, _)| raw.curves.get(piece))
                .and_then(|place| order.get(*place))
                .and_then(|(curve, _)| sk.curves.get(*curve))
                .map(|curve| format!(" of {}", curve.id))
                .unwrap_or_default();
            bad(&format!(
                "the offset distance {:.4} mm is larger than the tightest bend on that side{curve} (radius {radius:.4} mm near ({:.3}, {:.3})), and the offset could not be trimmed there: {error}",
                distance.abs(),
                at.x,
                at.y
            ))
        }
        None => error,
    }
}

impl Sketch {
    /// Offset a free-form curve. An open smooth curve whose plain offset neither folds nor
    /// crosses itself gets that offset as one compact spline ([`hermite_run`], #26663's fit: a
    /// handful of control points on the source's own pieces, where the linked offset held one fit
    /// point per subdivided span), certified within the offset tolerance and proven simple. It is
    /// not linked: the caller keeps it with its source ([`Sketch::record_freeform_chain_offset`]),
    /// so it rebuilds when the source or the distance changes, as a trimmed offset does. A closed
    /// curve whose plain offset is smooth and simple gets the linked offset
    /// ([`Sketch::add_freeform_offset`]). Where the plain offset folds over a bend tighter than the
    /// distance, or crosses itself, its loops are trimmed away and the result is open splines
    /// meeting at sharp corners. A curve with a corner of its own is offset the same way, its outer
    /// corners rounded.
    pub fn offset_freeform(&mut self, source: usize, forward: bool, distance: f64) -> Result<FreeformOffsetOutput> {
        // A fold stops the compact fit's certificate and a crossing its proof that it is simple:
        // either leaves it to the offsets below.
        // A plain offset that folds runs backwards there, which no compact fit certifies: it
        // refined until it ran out of nodes (40-50 ms) before the offsets below made the result.
        // Checked at a few points of each piece; a fold between them is left to the fit as before.
        let folds = Raw::chain(self, &[(source, forward)], distance).is_ok_and(|raw| folds_at_a_sample(&raw));
        let mut compact = self.clone();
        if !folds && let Ok(curves) = compact.add_smooth_offset(source, forward, distance) {
            compact.mark_clear(&curves);
            *self = compact;
            return Ok(FreeformOffsetOutput::Unlinked(curves));
        }
        let mut linked = self.clone();
        let plain = match linked.add_freeform_offset(source, forward, distance) {
            // An open one that comes too near to its source elsewhere is trimmed below instead.
            Ok(output) if keeps_distance(self, source, forward, distance)? => {
                if linked.freeform_offsets.last().is_some_and(|o| !o.closed) {
                    linked.mark_clear(&[output]);
                }
                *self = linked;
                return Ok(FreeformOffsetOutput::Linked(output));
            }
            Ok(_) => bad("the offset comes nearer to its source than its distance"),
            Err(error) => error,
        };
        let raw = match Raw::chain(self, &[(source, forward)], distance) {
            Ok(raw) => raw,
            // Past the trimmed offset's limit, its refusal is the one that says what is taken.
            Err(error) => {
                let error = if self.exact_pieces(source).len() > MAX_CHAIN_PIECES { error } else { plain };
                return self.offset_joined(&[(source, forward)], distance).map(FreeformOffsetOutput::Unlinked).ok_or(error);
            }
        };
        let us = samples(&raw);
        // A corner of the curve itself (a closed spline's seam, #26196, or an interior kink) has no
        // linked offset on either side: like a chain's corner, it is rounded where it is outer.
        let cornered = raw.pieces.iter().any(|p| matches!(p, Src::Corner { .. }));
        // A long closed curve has no linked offset either, so it may have nothing to trim.
        match self.add_trimmed_offset(&raw, &us, !cornered && !raw.long, None) {
            Ok(curves) => Ok(FreeformOffsetOutput::Unlinked(curves)),
            Err(error) => match self.offset_joined(&[(source, forward)], distance) {
                Some(curves) => Ok(FreeformOffsetOutput::Unlinked(curves)),
                None => {
                    let error = if let Trim::Failed(error) = error { error } else { plain };
                    Err(explain(self, &[(source, forward)], &raw, &us, distance, error))
                }
            },
        }
    }

    /// Keep the new open offset that made `curves` clear of its whole source on every rebuild.
    fn mark_clear(&mut self, curves: &[usize]) {
        if let Some(id) = curves.first().and_then(|c| self.curves.get(*c)).map(|c| c.id.clone()) {
            self.push_clear(id);
        }
    }

    /// The offset of an open smooth free-form curve whose plain offset is already proven simple
    /// (the linked offset's certificate), as the curves of a trimmed offset with nothing to trim.
    fn add_smooth_offset(&mut self, source: usize, forward: bool, distance: f64) -> Result<Vec<usize>> {
        let raw = Raw::chain(self, &[(source, forward)], distance)?;
        let fitted = smooth_fitted(&raw, Fit::Exact, &[])?;
        if !is_clear(&raw)? {
            return Err(bad("the offset comes nearer to its source than its distance"));
        }
        let curves = self.add_fitted(&fitted, 0)?;
        // The rebuild that follows (the solve after the command) fits the curve in the form it
        // was made in, which is this very fit: it finds it here instead of certifying it again.
        let held = curves.iter().filter_map(|c| self.curves.get(*c)).map(|c| c.kind.clone()).collect::<Vec<_>>();
        rebuilt::put(rebuild_key(&raw, 1, &held, self.holds_short_piece(&held), true), &std::sync::Arc::new(fitted));
        Ok(curves)
    }

    /// Offset a chain of curves (oriented, in order) that includes free-form curves: every
    /// piece's normal offset, joined round the chain's corners by arcs and trimmed where it
    /// folds or crosses. The result is ordinary curves, not linked to the chain.
    ///
    /// Pieces too short to offset are left out ([`Sketch::offset_joined`]) where the chain cannot be
    /// offset with them, or where that gives the same curves. They depend on the distance, so an
    /// offset that got other curves without them could not follow a larger one.
    pub fn offset_freeform_chain(&mut self, order: &[(usize, bool)], distance: f64) -> Result<Vec<usize>> {
        let mut without = self.clone();
        let Some(joined) = without.offset_joined(order, distance) else {
            return self.offset_whole_chain(order, distance);
        };
        let mut with = self.clone();
        let other = match with.offset_whole_chain(order, distance) {
            Ok(whole) => {
                let kinds = |sk: &Sketch, curves: &[usize]| {
                    curves.iter().map(|c| sk.curves.get(*c).map(|c| std::mem::discriminant(&c.kind))).collect::<Vec<_>>()
                };
                if kinds(&with, &whole) == kinds(&without, &joined) { None } else { Some(whole) }
            }
            Err(_) => None,
        };
        match other {
            Some(whole) => {
                *self = with;
                Ok(whole)
            }
            None => {
                *self = without;
                Ok(joined)
            }
        }
    }

    /// [`Sketch::offset_freeform_chain`] with every piece of the chain, however short.
    fn offset_whole_chain(&mut self, order: &[(usize, bool)], distance: f64) -> Result<Vec<usize>> {
        let raw = Raw::chain(self, order, distance)?;
        let us = samples(&raw);
        match self.add_trimmed_offset(&raw, &us, false, None) {
            Ok(curves) => Ok(curves),
            Err(Trim::NothingToTrim) => Err(bad("offset chain produced nothing")),
            Err(Trim::Failed(error)) => Err(explain(self, order, &raw, &us, distance, error)),
        }
    }

    /// The offset of a chain with the pieces too short to offset joined to their neighbours
    /// ([`join_short_pieces`]); `None` where it has none. Kept, such a piece gives the offset nodes
    /// that nearly coincide and a kink there, and a body made from it an edge as short that no
    /// Fillet can follow (tangency-labs/solidcraft#44426).
    fn offset_joined(&mut self, order: &[(usize, bool)], distance: f64) -> Option<Vec<usize>> {
        let raw = Raw::joined(self, order, distance)?;
        self.add_trimmed_offset(&raw, &samples(&raw), false, None).ok()
    }

    /// `known`: the plain offset's crossings when the caller already knows them (none, for an
    /// offset proven simple), else they are searched for.
    fn add_trimmed_offset(
        &mut self,
        raw: &Raw,
        us: &[f64],
        require_crossing: bool,
        known: Option<Vec<Crossing>>,
    ) -> std::result::Result<Vec<usize>, Trim> {
        let crossings = match known {
            Some(crossings) => crossings,
            None => {
                let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>()?;
                crossings(raw, us, &pts)?
            }
        };
        // Nothing to trim: no point is deeply nearer than the distance, and no free end folds
        // back over the source (a fold too shallow for `is_clear`, which no fit certifies, #33927).
        if crossings.is_empty() && require_crossing && is_clear(raw)? {
            let src = us.iter().map(|u| raw.source(*u)).collect::<Result<Vec<_>>>()?;
            if free_ends(raw, us, &src, &crossings).is_none() {
                return Err(Trim::NothingToTrim);
            }
        }
        let fitted = match self.kept_curves(raw, us, &crossings, Fit::Exact, &[], !raw.closed) {
            Ok(fitted) => fitted,
            Err(error) => return Err(Trim::Failed(error)),
        };
        let curves = self.add_fitted(&fitted, crossings.len())?;
        if !raw.closed {
            self.mark_clear(&curves);
        }
        Ok(curves)
    }

    /// Add the curves of a fitted offset, its kept arcs meeting at its `crossings` crossings.
    fn add_fitted(&mut self, fitted: &[Fitted], crossings: usize) -> Result<Vec<usize>> {
        let mut candidate = self.clone();
        let mut corners: Vec<Option<usize>> = vec![None; crossings];
        let mut outputs = Vec::new();
        for arc in fitted {
            let mut shared = |end: End, at: Vec2, candidate: &mut Sketch| -> Result<usize> {
                match end {
                    End::Crossing(i) => match corners.get(i).copied().flatten() {
                        Some(index) => Ok(index),
                        None => {
                            let index = candidate.add_point(at, None)?;
                            if let Some(slot) = corners.get_mut(i) {
                                *slot = Some(index);
                            }
                            Ok(index)
                        }
                    },
                    End::Free | End::Seam => candidate.add_point(at, None),
                }
            };
            let (first_at, _) = arc.outs.first().map(Out::ends).ok_or_else(|| bad("empty offset arc"))?;
            let arc_start = shared(arc.start, first_at, &mut candidate)?;
            let mut node = arc_start;
            let count = arc.outs.len();
            for (k, out) in arc.outs.iter().enumerate() {
                let (_, end_at) = out.ends();
                let end = if k + 1 < count {
                    candidate.add_point(end_at, None)?
                } else if arc.end == End::Seam {
                    arc_start
                } else {
                    shared(arc.end, end_at, &mut candidate)?
                };
                let kind = match out {
                    Out::Spline { nodes, periodic, knots, .. } => {
                        let mut pts = vec![node];
                        for p in nodes.iter().skip(1).take(nodes.len().saturating_sub(2)) {
                            pts.push(candidate.add_point(*p, None)?);
                        }
                        pts.push(end);
                        spline_kind(pts, *periodic, knots)
                    }
                    Out::Arc { center, sweep, .. } => {
                        let c = candidate.add_point(*center, None)?;
                        // Sketch arcs run counter-clockwise from `a` to `b`.
                        if *sweep >= 0.0 { CurveKind::Arc { c, a: node, b: end } } else { CurveKind::Arc { c, a: end, b: node } }
                    }
                    Out::Line { .. } => CurveKind::Line { a: node, b: end },
                };
                outputs.push(candidate.add_curve(kind, None)?);
                node = end;
            }
        }
        // The result is derived geometry, fixed like a linked offset's nodes: a drag must not
        // bend it away from the certified distance. Its points are its own.
        let made = candidate.points.len();
        for point in candidate.points.iter_mut().skip(self.points.len()).take(made) {
            point.fixed = true;
        }
        *self = candidate;
        Ok(outputs)
    }

    /// The curves the trimmed offset is made of: the runs of the plain offset that are kept
    /// between its crossings, each fitted and certified.
    /// `clear`: an open offset is also cut where it comes nearer to its source without crossing
    /// itself ([`clear_arcs`]); one saved before that was done is not ([`Sketch::clear_offsets`]).
    fn kept_curves(&self, raw: &Raw, us: &[f64], crossings: &[Crossing], mode: Fit, held: &[CurveKind], clear: bool) -> Result<Vec<Fitted>> {
        let src = us.iter().map(|u| raw.source(*u)).collect::<Result<Vec<_>>>()?;
        if clear && !raw.closed {
            let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>()?;
            let mut arcs = clear_arcs(raw, crossings, us, &pts, &src)?;
            return match self.fit_arcs(raw, &arcs, crossings, mode, held) {
                Ok(fitted) => Ok(fitted),
                // As below: a fold at a free end too shallow to count as nearer is still cut back.
                Err(error) => match free_ends(raw, us, &src, crossings) {
                    Some((lo, hi)) => {
                        for arc in &mut arcs {
                            arc.a = if arc.start == End::Free { arc.a.max(lo) } else { arc.a };
                            arc.b = if arc.end == End::Free { arc.b.min(hi) } else { arc.b };
                        }
                        arcs.retain(|arc| arc.b - arc.a > SLIVER);
                        if arcs.is_empty() { Err(error) } else { self.fit_arcs(raw, &arcs, crossings, mode, held).map_err(|_| error) }
                    }
                    None => Err(error),
                },
            };
        }
        match self.kept_curves_between(raw, us, &src, crossings, mode, held, (0.0, raw.span())) {
            Ok(fitted) => Ok(fitted),
            // An open offset whose end comes back nearer to the source than the distance cannot be
            // fitted whole (it folds there): it is fitted between the ends cut back (#33927).
            Err(error) => match free_ends(raw, us, &src, crossings) {
                Some(ends) => self.kept_curves_between(raw, us, &src, crossings, mode, held, ends).map_err(|_| error),
                None => Err(error),
            },
        }
    }

    /// [`Sketch::kept_curves`] of an open offset run from `ends.0` to `ends.1`.
    #[allow(clippy::too_many_arguments)]
    fn kept_curves_between(
        &self,
        raw: &Raw,
        us: &[f64],
        src: &[Vec2],
        crossings: &[Crossing],
        mode: Fit,
        held: &[CurveKind],
        ends: (f64, f64),
    ) -> Result<Vec<Fitted>> {
        self.fit_arcs(raw, &kept_arcs(raw, crossings, us, src, ends)?, crossings, mode, held)
    }

    /// The kept `arcs` fitted, certified and proven apart.
    fn fit_arcs(&self, raw: &Raw, arcs: &[Arc], crossings: &[Crossing], mode: Fit, held: &[CurveKind]) -> Result<Vec<Fitted>> {
        let mut work = MAX_OFFSET_WORK;
        let mut fitted = Vec::with_capacity(arcs.len());
        let mut made = 0usize;
        for arc in arcs {
            let arc = fit_arc(raw, arc, crossings, mode, held.get(made..).unwrap_or(&[]), &mut work)?;
            made += arc.outs.len();
            fitted.push(arc);
        }
        verify_trimmed(&fitted)?;
        Ok(fitted)
    }

    /// Rebuild a trimmed chain offset at its distance, keeping the curves it made: their ids
    /// stay, so a profile that uses them still finds them after the rebuild (#12294).
    pub(crate) fn rebuild_freeform_chain_offset(&mut self, record: &crate::freeform_offset::FreeformChainOffset) -> Result<()> {
        let mut order = Vec::with_capacity(record.sources.len());
        for (id, forward) in &record.sources {
            let index = self.curve_index(id).ok_or_else(|| bad("an offset source vanished"))?;
            order.push((index, *forward));
        }
        let raw = Raw::chain(self, &order, record.distance).or_else(|error| Raw::joined(self, &order, record.distance).ok_or(error))?;
        // The curves it holds: a design saved before lines and arcs kept their form (#4590 on
        // the tracker) holds splines there, and rebuilds them as it made them.
        let held = record
            .outputs
            .iter()
            .map(|id| self.curve_index(id).and_then(|c| self.curves.get(c)).map(|c| c.kind.clone()).ok_or_else(|| bad("an offset output vanished")))
            .collect::<Result<Vec<_>>>()?;
        // A rebuild reads nothing but the plain offset and the forms of the curves it holds: a
        // solve that changed neither (every solve of a sketch that holds the offset runs this)
        // looks the fit up instead of certifying it again.
        let clear = record.outputs.first().is_some_and(|id| self.keeps_clear(id));
        let key = rebuild_key(&raw, order.len(), &held, self.holds_short_piece(&held), clear);
        if let Some(fitted) = rebuilt::get(key) {
            return self.move_chain_outputs(record, &fitted);
        }
        #[cfg(test)]
        rebuilt::FITS.with(|fits| fits.set(fits.get() + 1));
        let (fitted, settled) = self.rebuild_fit(&raw, &order, &held, clear)?;
        let fitted = std::sync::Arc::new(fitted);
        rebuilt::put(key, &fitted);
        self.move_chain_outputs(record, &fitted)?;
        // The rebuild may have changed the form its curves are held in (more or fewer points).
        // Where the fit is one the rebuild gives back for that form too, the next solve finds it
        // under the form the curves have now.
        if settled {
            let now = record
                .outputs
                .iter()
                .map(|id| {
                    self.curve_index(id).and_then(|c| self.curves.get(c)).map(|c| c.kind.clone()).ok_or_else(|| bad("an offset output vanished"))
                })
                .collect::<Result<Vec<_>>>()?;
            let moved = rebuild_key(&raw, order.len(), &now, self.holds_short_piece(&now), clear);
            if moved != key {
                rebuilt::put(moved, &fitted);
            }
        }
        Ok(())
    }

    /// The curves a chain offset's rebuild moves its outputs to: the plain offset `raw` fitted,
    /// its curves in the forms of the `held` ones. With them, whether a rebuild that held the
    /// curves in the forms of these would give these very curves back. That holds for one open
    /// smooth curve fitted whole: its fit tries the held form first and keeps it when it is
    /// certified (else the other form, certified), and a rebuild holding the result tries the
    /// result's form first, which gives the same fit again. A legacy fit, or a trimmed chain's
    /// curves, are not claimed.
    fn rebuild_fit(&self, raw: &Raw, sources: &[(usize, bool)], held: &[CurveKind], clear: bool) -> Result<(Vec<Fitted>, bool)> {
        // Whether `fitted` gives the held curves back in kind, and with the very points.
        let matches = |fitted: &[Fitted], points: bool| {
            let outs: Vec<&Out> = fitted.iter().flat_map(|arc| arc.outs.iter()).collect();
            outs.len() == held.len()
                && outs.iter().zip(held).all(|(out, kind)| {
                    out.fits(kind)
                        && (!points
                            || !matches!((out, kind), (Out::Spline { nodes, knots, .. }, CurveKind::Spline { pts, control, .. })
                                if nodes.len() != pts.len() || knots.is_some() != *control))
                })
        };
        // One open smooth curve's offset held as one curve (a compact offset, [`Sketch::offset_freeform`])
        // is fitted whole, with no search for crossings: a fold stops the fit's certificate, and a
        // crossing the fit's proof that it is simple ([`verify_trimmed`]), and either sends the
        // rebuild on to the search.
        if let ([_], [_]) = (sources, held)
            && let Ok(exact) = smooth_fitted(raw, Fit::Exact, held)
        {
            // The fit in the held curve's form (the other form where that one fails), with as
            // many points as it needs now. No legacy fit is tried, as it is below: a design saved before #4590 on the
            // tracker holds a chain offset only where its offset was trimmed (a single smooth
            // curve's offset was linked then), so never one open curve with nothing to trim.
            if matches(&exact, false) && (!clear || is_clear(raw)?) {
                return Ok((exact, true));
            }
        }
        let search = |raw: &Raw| -> Result<(Vec<f64>, Vec<Crossing>)> {
            let us = samples(raw);
            let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>()?;
            let found = crossings(raw, &us, &pts)?;
            Ok((us, found))
        };
        // The fit of an offset that was made with its short pieces joined ([`Sketch::offset_joined`]).
        let joined = || {
            let raw = Raw::joined(self, sources, raw.d)?;
            let (us, crossings) = search(&raw).ok()?;
            self.kept_curves(&raw, &us, &crossings, Fit::Exact, held, clear).ok().filter(|fitted| matches(fitted, false))
        };
        let (us, crossings) = match search(raw) {
            Ok(found) => found,
            Err(error) => return joined().map(|fitted| (fitted, false)).ok_or(error),
        };
        // An offset made without its short pieces stays without them. One that holds them, from a
        // design saved before they were left out, keeps them, and with them its points and edges.
        if !self.holds_short_piece(held)
            && let Some(fitted) = joined()
        {
            return Ok((fitted, false));
        }
        let exact = self.kept_curves(raw, &us, &crossings, Fit::Exact, held, clear);
        let fitted = match exact {
            Ok(fitted) if matches(&fitted, true) => fitted,
            exact => {
                let legacy = self.kept_curves(raw, &us, &crossings, Fit::Legacy, &[], clear);
                match (exact, legacy) {
                    (_, Ok(legacy)) if matches(&legacy, true) => legacy,
                    (Ok(exact), _) if matches(&exact, false) => exact,
                    (exact, legacy) => match (exact.is_err().then(joined).flatten(), legacy) {
                        (Some(joined), _) => joined,
                        (None, Ok(legacy)) if matches(&legacy, false) => legacy,
                        (None, Err(error)) => return Err(error),
                        _ => return Err(bad("the offset's shape changed at this distance; break the offset and make it again")),
                    },
                }
            }
        };
        Ok((fitted, false))
    }

    /// Whether one of the curves an offset holds has two neighbouring points as near to each other
    /// as the ends of a piece too short to offset.
    fn holds_short_piece(&self, held: &[CurveKind]) -> bool {
        held.iter().any(|kind| {
            let CurveKind::Spline { pts, .. } = kind else { return false };
            pts.windows(2).any(|pair| {
                let [Some(p), Some(q)] = [pair.first(), pair.get(1)].map(|i| i.and_then(|i| self.points.get(*i))) else { return false };
                p.pos.dist(q.pos) <= SHORT
            })
        })
    }

    /// Move the curves of a chain offset to its rebuilt `fitted` curves, in order.
    fn move_chain_outputs(&mut self, record: &crate::freeform_offset::FreeformChainOffset, fitted: &[Fitted]) -> Result<()> {
        // The first curve's own start point is the chain's; every other start point is the
        // previous curve's end point, which that curve set.
        let mut first = true;
        let mut index = 0usize;
        for arc in fitted {
            let outs = arc.outs.len();
            for (k, out) in arc.outs.iter().enumerate() {
                let Some(id) = record.outputs.get(index) else {
                    return Err(bad("an offset output vanished"));
                };
                index += 1;
                let curve = self.curve_index(id).ok_or_else(|| bad("an offset output vanished"))?;
                // A closed chain's last curve ends where its first one starts: that point is
                // the first curve's, and the first curve set it.
                let seam = k + 1 == outs && arc.end == End::Seam;
                // So does a stretch that starts where the one before it was cut off.
                let starts = first || (k == 0 && arc.start == End::Free);
                self.move_chain_output(curve, out, starts, !seam)?;
                first = false;
            }
        }
        Ok(())
    }

    /// Move one curve of a trimmed offset to the geometry it has now: its points keep their
    /// ids, so the curve keeps its place in the sketch. `set_start` and `set_end` say whether
    /// this curve owns the point at each of its ends.
    fn move_chain_output(&mut self, curve: usize, out: &Out, set_start: bool, set_end: bool) -> Result<()> {
        let kind = self.curves.get(curve).ok_or_else(|| bad("an offset output vanished"))?.kind.clone();
        match (kind, out) {
            (CurveKind::Spline { pts, .. }, Out::Spline { nodes, periodic, knots, .. }) => {
                let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) else {
                    return Err(bad("an offset output has no points"));
                };
                if nodes.len() < 2 {
                    return Err(bad("an offset output has no nodes"));
                }
                // The fit's interior nodes: the curve keeps the points it has and takes new
                // ones where the fit needs more.
                let interior = nodes.len() - 2;
                let mut points = Vec::with_capacity(interior + 2);
                points.push(first);
                let mut old_interior = pts.iter().skip(1).take(pts.len().saturating_sub(2));
                for i in 0..interior {
                    let index = match old_interior.next() {
                        Some(index) => *index,
                        None => self.add_point(nodes[1 + i], None)?,
                    };
                    points.push(index);
                }
                points.push(last);
                // The points the fit no longer uses are only noted: removing them here would renumber
                // the points under whoever solves. `drop_offset_leftovers` takes them out later.
                for point in pts.iter().filter(|p| !points.contains(p)).filter_map(|p| self.points.get(*p)) {
                    self.offset_leftovers.insert(point.id.clone());
                }
                if set_start {
                    self.hold_point(first, nodes[0]);
                }
                for (i, index) in points.iter().enumerate().skip(1).take(interior) {
                    self.hold_point(*index, nodes[i]);
                }
                if set_end {
                    self.hold_point(last, nodes[nodes.len() - 1]);
                }
                if let Some(curve) = self.curves.get_mut(curve) {
                    curve.kind = spline_kind(points, *periodic, knots);
                }
                Ok(())
            }
            (CurveKind::Line { a, b }, Out::Line { start: start_at, end: end_at }) => {
                if set_start {
                    self.hold_point(a, *start_at);
                }
                if set_end {
                    self.hold_point(b, *end_at);
                }
                Ok(())
            }
            (CurveKind::Arc { c, a, b }, Out::Arc { center, start: start_at, end: end_at, sweep }) => {
                // Sketch arcs run counter-clockwise from `a` to `b`: a positive sweep puts the
                // run's start at `a` and a negative one at `b`.
                let (from, to) = if *sweep >= 0.0 { (a, b) } else { (b, a) };
                self.hold_point(c, *center);
                if set_start {
                    self.hold_point(from, *start_at);
                }
                if set_end {
                    self.hold_point(to, *end_at);
                }
                Ok(())
            }
            _ => Err(bad("the offset's shape changed at this distance; break the offset and make it again")),
        }
    }

    /// Remove the points that rebuilt offsets left behind (#41288), but none that a curve, a
    /// constraint or anything else of the sketch uses. For the end of an edit, when nobody holds a
    /// point by its index any more. Returns the indices the points had, ascending.
    pub fn drop_offset_leftovers(&mut self) -> Vec<usize> {
        let left = std::mem::take(&mut self.offset_leftovers);
        if left.is_empty() {
            return Vec::new();
        }
        let mut unused: std::collections::BTreeSet<usize> =
            self.points.iter().enumerate().filter(|(i, point)| *i != 0 && left.contains(&point.id)).map(|(i, _)| i).collect();
        for p in self.curves.iter().flat_map(|curve| curve.kind.point_ids()) {
            unused.remove(&p);
        }
        let unused = std::cell::RefCell::new(unused);
        for constraint in &self.constraints {
            constraint.kind.clone().remap(
                &|p| {
                    unused.borrow_mut().remove(&p);
                    Some(p)
                },
                &Some,
            );
        }
        let mut unused = unused.into_inner();
        if !unused.is_empty() {
            // Patterns, groups and the 3D constraints name this sketch's points by id; a link's own
            // points carry the link. A link's source may name a point of another sketch.
            let mut named = std::collections::BTreeSet::new();
            for pattern in &self.patterns {
                named.extend(pattern.entities.iter().map(String::as_str));
                if let crate::pattern::SketchPatternKind::Circular { center, .. } = &pattern.kind {
                    named.insert(center);
                }
                named.extend(pattern.instances.iter().flat_map(|i| &i.points).flat_map(|(from, to)| [from.as_str(), to.as_str()]));
            }
            for group in &self.groups {
                named.extend(group.points.iter().map(|(point, _)| point.as_str()).chain(group.loose.iter().map(String::as_str)));
            }
            named.extend(self.wire_constraints.iter().flat_map(|c| c.kind.wires()));
            unused.retain(|p| self.points.get(*p).is_some_and(|point| point.link.is_none() && !named.contains(point.id.as_str())));
        }
        let unused: Vec<usize> = unused.into_iter().collect();
        self.remove_points(&unused);
        unused
    }

    /// Hold a point of a rebuilt offset where the offset now runs.
    fn hold_point(&mut self, index: usize, at: Vec2) {
        if let Some(point) = self.points.get_mut(index) {
            point.pos = at;
            point.fixed = true;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
#[path = "trim_crossings_tests.rs"]
mod crossings_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    /// #34064: the review's open rational cubic, controls (0, 0), (1, 1e-4), (2, 1e-4), (3, 0)
    /// and weights 1, 1e-7, 1, 1, has a start that does not turn (its derivative there about
    /// 9e-7, under 1e-6 of its length): the tail is cut, so at an open chain's end it is
    /// refused rather than offset from short of its start; the same piece unweighted is not.
    #[test]
    fn an_open_rational_end_that_does_not_turn_is_refused() {
        let (mut p, mut w) = ([Vec2::ZERO; cad_values::MAX_BEZIER_CTRL], [0.0; cad_values::MAX_BEZIER_CTRL]);
        p[..4].copy_from_slice(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 1e-4), Vec2::new(2.0, 1e-4), Vec2::new(3.0, 0.0)]);
        for (weights, cut) in [([1.0, 1e-7, 1.0, 1.0], true), ([1.0, 1.0, 1.0, 1.0], false)] {
            w[..4].copy_from_slice(&weights);
            let given = [Seg2::Rational { n: 3, p, w }];
            let segs = [resolve_stationary_ends(given[0]).unwrap()];
            assert_eq!(rational_end_cut(&given, &segs, p[0], p[3]), cut, "{weights:?}");
        }
    }

    fn spline(coords: &[(f64, f64)], periodic: bool) -> (Sketch, usize) {
        let mut sk = Sketch::new();
        let pts = coords.iter().map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
        let source = sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic, nurbs: None, handles: Vec::new() }, None).unwrap();
        (sk, source)
    }

    /// Distance from `p` to the source by dense sampling (independent of the code under test).
    fn source_distance(segs: &[Seg2], p: Vec2) -> f64 {
        segs.iter().flat_map(|s| (0..=4000).map(move |j| s.point_at(j as f64 / 4000.0).dist(p))).fold(f64::INFINITY, f64::min)
    }

    /// Every output curve stays the offset distance from the source, and (when `closed`)
    /// every output end meets another output's end.
    fn check_offset(sk: &Sketch, source: &[Seg2], curves: &[usize], distance: f64, closed: bool) {
        for c in curves {
            for seg in sk.exact_pieces(*c) {
                for j in 0..=16 {
                    let p = seg.point_at(j as f64 / 16.0);
                    let found = source_distance(source, p);
                    assert!((found - distance).abs() < OFFSET_TOLERANCE, "distance {found} at {p:?}");
                }
            }
        }
        if closed {
            let ends: Vec<Vec2> = curves
                .iter()
                .flat_map(|c| {
                    let segs = sk.exact_pieces(*c);
                    [segs.first().unwrap().start(), segs.last().unwrap().end()]
                })
                .collect();
            for end in &ends {
                assert!(ends.iter().filter(|e| e.dist(*end) < 1e-9).count() >= 2, "an output end at {end:?} joins nothing");
            }
        }
    }

    /// The cookie-cutter outline from the report: a closed spline whose notch near
    /// (4.2, 36) bends with a radius of about 0.3 mm, offset 1.26 mm outwards.
    const COOKIE: [(f64, f64); 16] = [
        (0.0, 0.0),
        (-1.6, 12.8),
        (-7.4, 23.4),
        (-4.8, 26.6),
        (-8.6, 39.0),
        (2.8, 41.6),
        (4.2, 36.0),
        (11.8, 43.2),
        (17.2, 43.2),
        (37.2, 24.6),
        (38.6, 23.0),
        (35.8, 16.4),
        (35.8, 0.0),
        (24.2, 0.0),
        (9.6, 0.0),
        (0.0, 0.0),
    ];

    /// #35681: the outline of a 150 x 50 face whose top edge was projected as a spline of 301
    /// fit points (300 pieces) along the straight line. Offset 8.2 mm inwards it is the
    /// rectangle from (8.2, 8.2) to (141.8, 41.8): 150 - 8.2 and 50 - 8.2.
    #[test]
    fn an_outline_with_a_spline_of_300_pieces_offsets() {
        let mut sk = Sketch::new();
        let mut point = |x: f64, y: f64| sk.add_point(Vec2::new(x, y), None).unwrap();
        let (a, b) = (point(0.0, 0.0), point(150.0, 0.0));
        let top: Vec<usize> = (0..=300).map(|i| point(150.0 - 0.5 * f64::from(i), 50.0)).collect();
        let (c, d) = (top[0], top[300]);
        let mut add = |kind| sk.add_curve(kind, None).unwrap();
        let bottom = add(CurveKind::Line { a, b });
        let right = add(CurveKind::Line { a: b, b: c });
        let spline = add(CurveKind::Spline { pts: top, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() });
        let left = add(CurveKind::Line { a: d, b: a });
        let curves = sk.offset_freeform_chain(&[(bottom, true), (right, true), (spline, true), (left, true)], 8.2).unwrap();
        let mut ends = Vec::new();
        for curve in &curves {
            let segs = sk.exact_pieces(*curve);
            ends.extend([segs.first().unwrap().start(), segs.last().unwrap().end()]);
            for seg in segs {
                for j in 0..=8 {
                    let p = seg.point_at(f64::from(j) / 8.0);
                    let outside = (8.2 - p.x).max(p.x - 141.8).max(8.2 - p.y).max(p.y - 41.8);
                    // On the rectangle: not outside it, and on one of its four sides.
                    assert!(outside.abs() < OFFSET_TOLERANCE, "{p:?}");
                }
            }
        }
        for corner in [Vec2::new(8.2, 8.2), Vec2::new(141.8, 8.2), Vec2::new(141.8, 41.8), Vec2::new(8.2, 41.8)] {
            assert!(ends.iter().any(|end| end.dist(corner) < OFFSET_TOLERANCE), "no curve ends at {corner:?}");
        }
    }

    /// #35681: a closed spline through 300 points of a circle of radius 30 has more pieces than
    /// a linked offset takes, and nothing to trim. 2 mm inwards it is the circle of radius 28.
    #[test]
    fn a_closed_spline_of_300_pieces_offsets() {
        let mut sk = Sketch::new();
        let mut pts: Vec<usize> = (0..300)
            .map(|i| {
                let a = f64::from(i) / 300.0 * std::f64::consts::TAU;
                sk.add_point(Vec2::new(30.0 * a.det_cos(), 30.0 * a.det_sin()), None).unwrap()
            })
            .collect();
        pts.push(pts[0]);
        let source =
            sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, None).unwrap();
        let ring = sk.exact_pieces(source);
        let FreeformOffsetOutput::Unlinked(curves) = sk.offset_freeform(source, true, 2.0).unwrap() else { panic!("unlinked") };
        // At the distance all along, and every end joined to another.
        check_offset(&sk, &ring, &curves, 2.0, true);
        let mut length = 0.0;
        for curve in curves {
            for seg in sk.exact_pieces(curve) {
                for j in 0..=8 {
                    let p = seg.point_at(f64::from(j) / 8.0);
                    assert!((p.len() - 28.0).abs() < OFFSET_TOLERANCE, "{p:?}");
                    if j > 0 {
                        length += p.dist(seg.point_at(f64::from(j - 1) / 8.0));
                    }
                }
            }
        }
        // Once round: 2π·28. The chords are short of the arc by far less than 0.01.
        assert!((length - 28.0 * std::f64::consts::TAU).abs() < 0.1, "{length}");
    }

    /// An offset of more curves than a saved sketch may record is refused when it is made, not
    /// when the design is opened again.
    #[test]
    fn an_offset_of_too_many_curves_is_not_recorded() {
        let mut sk = Sketch::new();
        let (a, b) = (sk.add_point(Vec2::new(0.0, 0.0), None).unwrap(), sk.add_point(Vec2::new(1.0, 0.0), None).unwrap());
        let line = sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
        let before = sk.clone();
        for (sources, outputs) in [(513, 1), (1, 513)] {
            let error = sk.record_freeform_chain_offset(&vec![(line, true); sources], &vec![line; outputs], 1.0).unwrap_err().to_string();
            assert!(error.contains("513 curves") && error.contains("at most 512"), "{error}");
            assert_eq!(sk, before);
        }
    }

    /// #30286: a chain of two splines of 130 fit points each (the halves of an ellipse) has
    /// 129 pieces each. Sixteen of them are 2064 pieces, more in all than an offset takes. The
    /// refusal says how many it has, the limit and how to get under it, as it does for one
    /// curve, and leaves the sketch as it was.
    #[test]
    fn a_chain_with_too_many_pieces_names_its_count_the_limit_and_the_remedy() {
        let mut sk = Sketch::new();
        let at = |i: usize| {
            let a = i as f64 / 258.0 * std::f64::consts::TAU;
            Vec2::new(20.0 * a.det_cos(), 12.5 * a.det_sin())
        };
        let points: Vec<usize> = (0..258).map(|i| sk.add_point(at(i), None).unwrap()).collect();
        let half = |sk: &mut Sketch, pts: Vec<usize>| {
            sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap()
        };
        let upper = half(&mut sk, points[..130].to_vec());
        let lower = half(&mut sk, points[129..].iter().copied().chain([points[0]]).collect());
        let order = [(upper, true), (lower, true)].repeat(8);
        let pieces: usize = order.iter().map(|(curve, _)| sk.exact_pieces(*curve).len()).sum();
        assert_eq!(pieces, 2064);
        let before = sk.clone();
        let error = sk.offset_freeform_chain(&order, -0.5).unwrap_err().to_string();
        // #32834: both curves may have been picked explicitly with Chain already off.
        assert!(error.contains("pick fewer curves"), "{error}");
        // One pick with Chain on can also expand to this same pair.
        assert!(error.contains("only the selected curves"), "{error}");
        for part in [format!("{pieces} pieces"), format!("at most {MAX_CHAIN_PIECES}"), "sketch.spline.fit_tolerance".into(), "Chain".into()] {
            assert!(error.contains(&part), "{part}: {error}");
        }
        assert_eq!(sk, before);
    }

    #[test]
    fn trimmed_offset_of_closed_spline_with_tight_notch() {
        let (mut sk, source) = spline(&COOKIE, true);
        let before = sk.clone();
        let FreeformOffsetOutput::Unlinked(curves) = sk.offset_freeform(source, true, 1.26).unwrap() else {
            panic!("a 1.26 mm offset over a 0.3 mm notch must be trimmed");
        };
        assert!(sk.freeform_offsets.is_empty(), "a trimmed offset is not linked");
        assert_eq!(&sk.points[..before.points.len()], &before.points);
        let exact = sk.exact_segs(source).unwrap();
        check_offset(&sk, &exact, &curves, 1.26, true);
        // The corner left where the loop was cut lies outside the notch, the full
        // distance from the source.
        let CurveKind::Spline { pts, .. } = &sk.curves[curves[0]].kind else { panic!("spline output") };
        assert!((source_distance(&exact, sk.points[pts[0]].pos) - 1.26).abs() < 1e-6);
    }

    /// #26196: a closed clamped spline whose first and last control point coincide has a
    /// corner at its seam. Its offset is the trimmed boundary on both sides: rounded where
    /// the corner is outer, trimmed where it is inner.
    #[test]
    fn closed_spline_with_a_corner_at_its_seam_offsets_both_ways() {
        let mut sk = Sketch::new();
        let mut pts: Vec<_> = [(0., 0.), (10., -15.), (30., -20.), (45., 0.), (30., 20.), (10., 15.)]
            .into_iter()
            .map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap())
            .collect();
        pts.push(pts[0]);
        let nurbs = crate::Nurbs { knots: vec![0., 0., 0., 0., 0.25, 0.5, 0.75, 1., 1., 1., 1.], weights: Vec::new() };
        let source = sk
            .add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() }, None)
            .unwrap();
        let exact = sk.exact_segs(source).unwrap();
        for distance in [2.0, -2.0] {
            let mut sk = sk.clone();
            let FreeformOffsetOutput::Unlinked(curves) = sk.offset_freeform(source, true, distance).unwrap() else {
                panic!("a seam corner leaves no smooth linked offset ({distance})");
            };
            check_offset(&sk, &exact, &curves, 2.0, true);
        }
    }

    /// One open spline offset on its own (#26663's named follow-up): one compact spline over the
    /// source's own pieces, as a chain's offset is, instead of the linked offset's fit spline with
    /// a node for every subdivided span (65 for this 4-span spline). It stays within the offset
    /// tolerance of the true offset, and rebuilds in place when its distance changes (a smaller
    /// one, which folds nowhere the first did not).
    #[test]
    fn a_single_open_spline_offsets_to_one_compact_spline() {
        let points = [(0.0, 0.0), (10.0, 5.0), (20.0, -3.0), (30.0, 4.0), (40.0, 0.0)];
        for control in [false, true] {
            for d in [2.0, -2.0, 0.5] {
                let mut sk = Sketch::new();
                let pts = points.iter().map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
                let source =
                    sk.add_curve(CurveKind::Spline { pts, control, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
                let held = |sk: &Sketch, c: usize| match &sk.curves[c].kind {
                    CurveKind::Spline { pts, .. } => pts.len(),
                    kind => panic!("a spline: {kind:?}"),
                };
                let mut linked = sk.clone();
                let plain = linked.add_freeform_offset(source, true, d).unwrap();
                let FreeformOffsetOutput::Unlinked(curves) = sk.offset_freeform(source, true, d).unwrap() else {
                    panic!("control {control}, {d}: the compact offset")
                };
                assert_eq!(curves.len(), 1, "control {control}, {d}: one curve");
                assert!(held(&sk, curves[0]) < held(&linked, plain), "control {control}, {d}: {} points", held(&sk, curves[0]));
                let exact = sk.exact_segs(source).unwrap();
                check_offset(&sk, &exact, &curves, d.abs(), false);
                let id = sk.curves[curves[0]].id.clone();
                sk.record_freeform_chain_offset(&[(source, true)], &curves, d).unwrap();
                sk.freeform_chain_offsets[0].distance = 0.75 * d;
                sk.refresh_freeform_chain_offsets().unwrap();
                let rebuilt = sk.curve_index(&id).unwrap();
                check_offset(&sk, &exact, &[rebuilt], 0.75 * d.abs(), false);
            }
        }
    }

    /// The 4-span fit point spline of [`a_single_open_spline_offsets_to_one_compact_spline`] and
    /// its compact `d` offset, kept with it as a chain offset: (sketch, source, offset).
    fn compact(d: f64) -> (Sketch, usize, usize) {
        let mut sk = Sketch::new();
        let pts = [(0.0, 0.0), (10.0, 5.0), (20.0, -3.0), (30.0, 4.0), (40.0, 0.0)]
            .iter()
            .map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap())
            .collect();
        let source =
            sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        let FreeformOffsetOutput::Unlinked(curves) = sk.offset_freeform(source, true, d).unwrap() else { panic!("the compact offset") };
        sk.record_freeform_chain_offset(&[(source, true)], &curves, d).unwrap();
        (sk, source, curves[0])
    }

    fn fits() -> usize {
        rebuilt::FITS.with(std::cell::Cell::get)
    }

    /// Where curve `c`'s points are.
    fn shape(sk: &Sketch, c: usize) -> Vec<Vec2> {
        sk.curves[c].kind.point_ids().iter().map(|p| sk.points[*p].pos).collect()
    }

    /// Every solve of a sketch that holds a chain offset rebuilds it. A rebuild whose source and
    /// distance did not change is looked up, not fitted and certified again: the first one after
    /// the offset is made too (the offset command stores its fit). A changed distance or a moved
    /// source point fits once, and the next unchanged rebuild is a lookup again; what it gives
    /// back is what fitting gives.
    #[test]
    fn a_compact_offset_rebuilds_from_the_cache_while_its_source_and_distance_stay() {
        let (mut sk, _, output) = compact(2.0);
        let made = shape(&sk, output);
        let fitted = fits();
        sk.refresh_freeform_chain_offsets().unwrap();
        sk.refresh_freeform_chain_offsets().unwrap();
        assert_eq!(fits(), fitted, "no fit while nothing changed");
        assert_eq!(shape(&sk, output), made, "the rebuild put back what the command made");
        sk.freeform_chain_offsets[0].distance = 1.5;
        sk.refresh_freeform_chain_offsets().unwrap();
        assert_eq!(fits(), fitted + 1, "a new distance is fitted once");
        sk.refresh_freeform_chain_offsets().unwrap();
        assert_eq!(fits(), fitted + 1);
        let CurveKind::Spline { pts, .. } = &sk.curves[0].kind else { panic!("the source") };
        let moved = pts[2];
        sk.points[moved].pos = Vec2::new(20.0, -1.0);
        sk.refresh_freeform_chain_offsets().unwrap();
        assert_eq!(fits(), fitted + 2, "a moved source point is fitted once");
        let cached = shape(&sk, output);
        sk.refresh_freeform_chain_offsets().unwrap();
        assert_eq!(fits(), fitted + 2);
        assert_eq!(shape(&sk, output), cached);
        // The looked-up curve is the fitted one, point for point.
        rebuilt::with_entries(Vec::clear);
        sk.refresh_freeform_chain_offsets().unwrap();
        assert_eq!(fits(), fitted + 3);
        assert_eq!(shape(&sk, output), cached);
        let exact = sk.exact_segs(0).unwrap();
        check_offset(&sk, &exact, &[output], 1.5, false);
    }

    /// A rebuild keeps the points its curve no longer needs, so indices stay valid during a solve;
    /// `drop_offset_leftovers` then removes them, but not one that a dimension uses (#41288).
    #[test]
    fn points_a_rebuilt_offset_no_longer_needs_go_unless_something_uses_them() {
        let (mut sk, _, output) = compact(2.0);
        let nodes = |sk: &Sketch| match &sk.curves[output].kind {
            CurveKind::Spline { pts, .. } => pts.clone(),
            _ => panic!("the offset is a spline"),
        };
        // Three nodes more than the fit needs, as after a shape that needed them.
        let at = sk.points[nodes(&sk)[1]].pos;
        let extra = [(); 3].map(|()| sk.add_point(at, None).unwrap());
        let ids = extra.map(|p| sk.points[p].id.clone());
        let mut longer = nodes(&sk);
        let last = longer.pop().unwrap();
        longer.extend(extra);
        longer.push(last);
        let CurveKind::Spline { pts, .. } = &mut sk.curves[output].kind else { panic!("the offset is a spline") };
        *pts = longer;
        sk.freeform_chain_offsets[0].distance = 2.0 + 1e-9;
        let count = sk.points.len();
        sk.refresh_freeform_chain_offsets().unwrap();
        assert_eq!(sk.points.len(), count, "a rebuild renumbers no point");
        assert!(extra.iter().all(|p| !nodes(&sk).contains(p)), "the fit needs none of them");
        sk.add_constraint(crate::ConstraintKind::Distance { p: 0, q: extra[1], value: 5.0 }, None).unwrap();
        // A 3D constraint names the third. A link to a point of another sketch, which has the first
        // one's id there, does not use it.
        let held = crate::wire_solve::WirePoint { wire: ids[2].clone(), index: 0 };
        sk.wire_constraints.push(crate::wire_solve::WireConstraint {
            id: "w1".into(),
            kind: crate::wire_solve::WireConstraintKind::Fix { p: held, at: cad_values::Vec3::ZERO, exprs: None },
            param: None,
            driven: false,
            driven_param: None,
        });
        sk.links.push(crate::link::Link::new(
            "k1".into(),
            crate::link::LinkKind::Project,
            crate::link::LinkSource::SketchPoint { sketch: 1, point: ids[0].clone() },
        ));
        let kept = [1, 2].map(|i| sk.points[extra[i]].clone());
        let (drawn, constraints) = (shape(&sk, output), sk.constraints.len());
        assert_eq!(sk.drop_offset_leftovers(), [extra[0]]);
        assert_eq!(sk.points.len(), count - 1);
        assert!(sk.points.iter().all(|p| p.id != ids[0]));
        assert!(kept.iter().all(|p| sk.points.contains(p)), "the points with a dimension and a 3D constraint stay");
        assert_eq!(sk.constraints.len(), constraints);
        assert_eq!(shape(&sk, output), drawn, "the offset stays as it is");
        assert!(sk.drop_offset_leftovers().is_empty());
    }

    /// [`beyond`] clears a point only when every point of the cubic is farther than the
    /// tolerance: it never clears one the cubic passes within the tolerance of, so a span it
    /// disproves is one no certificate proves.
    #[test]
    fn a_point_is_beyond_a_cubic_only_when_all_of_it_is_farther_than_the_tolerance() {
        let cubic = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0), Vec2::new(3.0, 2.0), Vec2::new(4.0, 0.0)];
        let top = Seg2::Cubic { p0: cubic[0], p1: cubic[1], p2: cubic[2], p3: cubic[3] }.point_at(0.5);
        for (offset, tolerance, clear) in [(0.0, 1e-3, false), (0.9e-3, 1e-3, false), (1.1e-3, 1e-3, true), (0.5, 1e-3, true), (-0.5, 0.4, true)] {
            let p = top + Vec2::new(0.0, offset);
            assert_eq!(beyond(p, &cubic, tolerance), clear, "{offset} above the top, tolerance {tolerance}");
        }
        // The ends, and a point near the curve's side, are not cleared.
        assert!(!beyond(cubic[3] + Vec2::new(1e-4, 0.0), &cubic, 1e-3));
        let side = Seg2::Cubic { p0: cubic[0], p1: cubic[1], p2: cubic[2], p3: cubic[3] }.point_at(0.2);
        assert!(!beyond(side + Vec2::new(-1e-4, 1e-4), &cubic, 1e-3));
    }

    /// A compact offset's curve is held as a linked offset's is: it does not drag on its own
    /// ([`Sketch::curve_locked`]), and tangent handles added to every fit spline pass it over.
    #[test]
    fn a_compact_offset_is_locked_and_takes_no_tangent_handles() {
        let (mut sk, source, output) = compact(2.0);
        assert!(sk.curve_locked(output));
        assert!(!sk.curve_locked(source));
        sk.add_missing_spline_handles().unwrap();
        let handles = |sk: &Sketch, c: usize| match &sk.curves[c].kind {
            CurveKind::Spline { handles, .. } => handles.len(),
            kind => panic!("a spline: {kind:?}"),
        };
        assert_eq!(handles(&sk, output), 0, "the offset's spline has no handles");
        assert!(handles(&sk, source) > 0, "its source has");
    }

    /// Removing a compact offset's end point removes its curve and the points only it held, as
    /// for a linked offset: none is left behind on its own.
    #[test]
    fn a_compact_offset_removed_takes_its_own_points() {
        let (mut sk, source, output) = compact(2.0);
        let (_, end) = sk.curves[output].kind.ends().unwrap();
        sk.remove_points(&[end]);
        assert_eq!(sk.curves.len(), 1, "the source alone is left");
        let used: std::collections::BTreeSet<usize> = sk.curves.iter().flat_map(|c| c.kind.point_ids()).collect();
        let orphans = (0..sk.points.len()).filter(|i| *i != 0 && !used.contains(i)).count();
        assert_eq!(orphans, 0, "{} points, the source holds {}", sk.points.len(), used.len());
        assert_eq!(sk.curves[source].kind.point_ids().len(), 5);
    }

    #[test]
    fn untrimmed_offsets_stay_linked_and_inward_is_unchanged() {
        let (mut sk, source) = spline(&COOKIE, true);
        assert!(matches!(sk.offset_freeform(source, true, -1.26).unwrap(), FreeformOffsetOutput::Linked(_)));
        assert_eq!(sk.freeform_offsets.len(), 1);
    }

    #[test]
    fn trimmed_offset_of_open_spline_hairpin() {
        let (mut sk, source) = spline(&[(-25.0, -26.0), (2.6, 3.0), (10.9, 10.7), (-13.9, -3.8)], false);
        let FreeformOffsetOutput::Unlinked(curves) = sk.offset_freeform(source, true, 0.6).unwrap() else {
            panic!("the hairpin offset must be trimmed");
        };
        let exact = sk.exact_segs(source).unwrap();
        check_offset(&sk, &exact, &curves, 0.6, false);
    }

    /// A closed chain of cubic Bézier curves, the way SVG outlines import.
    fn chain_of(beziers: &[[(f64, f64); 4]]) -> (Sketch, Vec<(usize, bool)>) {
        let mut sk = Sketch::new();
        let first = sk.add_point(Vec2::new(beziers[0][0].0, beziers[0][0].1), None).unwrap();
        let mut start = first;
        let mut order = Vec::new();
        for (k, b) in beziers.iter().enumerate() {
            let mid = [1, 2].map(|i| sk.add_point(Vec2::new(b[i].0, b[i].1), None).unwrap());
            let end = if k + 1 == beziers.len() { first } else { sk.add_point(Vec2::new(b[3].0, b[3].1), None).unwrap() };
            let c = sk
                .add_curve(
                    CurveKind::Spline {
                        pts: vec![start, mid[0], mid[1], end],
                        control: true,
                        degree: 3,
                        periodic: false,
                        nurbs: None,
                        handles: Vec::new(),
                    },
                    None,
                )
                .unwrap();
            order.push((c, true));
            start = end;
        }
        (sk, order)
    }

    #[test]
    fn an_offset_of_a_smooth_closed_chain_keeps_its_periodic_fit() {
        let (mut sk, order) = chain_of(&[
            [(30.0, 0.0), (30.0, 8.0), (14.0, 16.0), (0.0, 16.0)],
            [(0.0, 16.0), (-12.0, 16.0), (-30.0, 10.0), (-30.0, 0.0)],
            [(-30.0, 0.0), (-30.0, -9.0), (-14.0, -16.0), (0.0, -16.0)],
            [(0.0, -16.0), (16.0, -16.0), (30.0, -12.0), (30.0, 0.0)],
        ]);
        let outputs = sk.offset_freeform_chain(&order, -3.0).unwrap();
        let &[rim] = outputs.as_slice() else { panic!("one smooth rim") };
        sk.record_freeform_chain_offset(&order, &outputs, -3.0).unwrap();
        let assert_periodic = |sk: &Sketch| {
            let CurveKind::Spline { periodic, pts, .. } = &sk.curves[rim].kind else { panic!("spline rim") };
            assert!(*periodic);
            assert_eq!(pts.first(), pts.last());
            assert!(!pts[1..pts.len() - 1].contains(&pts[0]), "the seam point belongs only at the ends");
        };
        assert_periodic(&sk);

        // Rebuild an older nonperiodic output with fewer interior nodes.
        let CurveKind::Spline { periodic, pts, .. } = &mut sk.curves[rim].kind else { panic!("spline rim") };
        *periodic = false;
        pts.drain(1..3);
        sk.refresh_freeform_chain_offsets().unwrap();
        sk.validate_periodic_splines().unwrap();
        assert_periodic(&sk);
    }

    #[test]
    fn a_single_closed_bezier_piece_can_make_a_periodic_offset() {
        let mut sk = Sketch::new();
        let mut pts: Vec<_> =
            [(0., 0.), (20., 0.), (0., 40.), (-20., 0.)].into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        pts.push(pts[0]);
        let source =
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 4, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        let output = sk.offset_freeform_chain(&[(source, true)], -1.0).unwrap();
        let &[rim] = output.as_slice() else { panic!("one smooth rim") };
        assert!(matches!(sk.curves[rim].kind, CurveKind::Spline { periodic: true, .. }));
    }

    /// An outline like an imported SVG: real corners both ways, a joint with a tiny kink,
    /// and a zero-length handle (pointing roughly along its curve, as drawing programs make
    /// them).
    fn bezier_chain() -> (Sketch, Vec<(usize, bool)>) {
        chain_of(&[
            [(0.0, 0.0), (10.0, -5.0), (20.0, -5.0), (30.0, 0.0)],
            // Corner at (30, 0).
            [(30.0, 0.0), (35.0, 10.0), (35.0, 20.0), (30.0, 30.0)],
            // A tiny kink at (30, 30), a few thousandths of a degree off the incoming tangent.
            [(30.0, 30.0), (25.0 + 0.0002, 40.0), (10.0, 40.0), (5.0, 35.0)],
            // A zero-length handle at the end of this piece.
            [(5.0, 35.0), (4.0, 31.0), (8.0, 20.0), (8.0, 20.0)],
            // Corner at (8, 20), then back to the start (a corner there too).
            [(8.0, 20.0), (0.0, 15.0), (-5.0, 5.0), (0.0, 0.0)],
        ])
    }

    #[test]
    fn chain_offset_rounds_outer_corners_and_trims_inner_ones() {
        for distance in [1.26, -1.26] {
            let (mut sk, order) = bezier_chain();
            let before = sk.clone();
            let source: Vec<Seg2> = order.iter().flat_map(|(c, _)| sk.exact_segs(*c).unwrap()).collect();
            let curves = sk.offset_freeform_chain(&order, distance).unwrap();
            assert_eq!(&sk.points[..before.points.len()], &before.points);
            check_offset(&sk, &source, &curves, distance.abs(), true);
            let arcs = curves.iter().filter(|c| matches!(sk.curves[**c].kind, CurveKind::Arc { .. })).count();
            assert!(arcs >= 1, "an outer corner is rounded on each side ({distance})");
        }
    }

    /// A closed outline of four sides and four corners, from an imported part. Each side is the cubic
    /// (-15, 35), (-5, 37), (5, 37), (15, 35) with double knots at every sixteenth and a pair of
    /// them only 2.2e-6 apart, and its control points are up to `off` from the exact ones. The
    /// Bezier control points of its pieces are the cubic's blossom at the piece's ends, two of the
    /// one and one of the other. A corner is one cubic, tangent to both sides.
    fn outline_with_short_pieces(off: f64) -> (Sketch, Vec<(usize, bool)>, Vec<Seg2>) {
        let mut sk = Sketch::new();
        let side = [(-15.0, 35.0), (-5.0, 37.0), (5.0, 37.0), (15.0, 35.0)].map(|(x, y)| Vec2::new(x, y));
        let blossom = |r: f64, s: f64, t: f64| {
            let [a, b, c, d] = side;
            let (ab, bc, cd) = (a.lerp(b, r), b.lerp(c, r), c.lerp(d, r));
            ab.lerp(bc, s).lerp(bc.lerp(cd, s), t)
        };
        let mut cuts: Vec<f64> = (0..=16).map(|k| f64::from(k) / 16.0).collect();
        cuts.insert(4, 3.0 / 16.0 + 2.2e-6);
        let along = (Vec2::new(10.0, -2.0)).normalized().unwrap() * 14.0;
        let corner = [side[3], side[3] + along, Vec2::new(35.0, 15.0) + Vec2::new(-along.y.abs(), along.x), Vec2::new(35.0, 15.0)];
        let mut state = 1u64;
        let mut noise = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) as f64 / f64::from(1u32 << 31) * 2.0 - 1.0) * off
        };
        let mut chain = Vec::new();
        let mut exact = Vec::new();
        let first = sk.add_point(side[0], None).unwrap();
        let mut start = first;
        for q in 0..4 {
            // A quarter turn clockwise each time.
            let turn = |p: Vec2| (0..q).fold(p, |p, _| Vec2::new(p.y, -p.x));
            let [a, b, c, d] = side.map(turn);
            exact.push(Seg2::Cubic { p0: a, p1: b, p2: c, p3: d });
            let mut inner = Vec::new();
            for cut in cuts.windows(2) {
                for p in [blossom(cut[0], cut[0], cut[1]), blossom(cut[0], cut[1], cut[1])] {
                    inner.push(turn(p) + Vec2::new(noise(), noise()));
                }
            }
            let mut knots = vec![0.0; 4];
            knots.extend(cuts[1..cuts.len() - 1].iter().flat_map(|t| [*t, *t]));
            knots.extend([1.0; 4]);
            let [_, e, f, g] = corner.map(turn);
            exact.push(Seg2::Cubic { p0: d, p1: e, p2: f, p3: g });
            for (inner, end, knots) in [(inner, d, knots), (vec![e, f], g, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])] {
                let mut pts = vec![start];
                pts.extend(inner.into_iter().map(|p| sk.add_point(p, None).unwrap()));
                start = if q == 3 && end.dist(side[0]) < 1e-9 { first } else { sk.add_point(end, None).unwrap() };
                pts.push(start);
                let nurbs = crate::Nurbs { knots, weights: Vec::new() };
                let curve = CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() };
                chain.push((sk.add_curve(curve, None).unwrap(), true));
            }
        }
        (sk, chain, exact)
    }

    /// An outline with pieces of 0.00007 mm, whose control points are off by a rounding of the
    /// file, is offset like the exact outline: outwards and inwards, one closed curve at the
    /// distance from it. The area between a smooth convex closed curve of length L and its parallel
    /// curve is `L d + pi d^2` outwards and `L d - pi d^2` inwards (Steiner), and a curve within the
    /// tolerance of it is off by at most the tolerance times its own length, `L + 2 pi d`.
    #[test]
    fn an_outline_with_pieces_too_short_to_offset_is_offset() {
        // The shoelace area and the length of a closed chain, from chords.
        let measure = |segs: &[Seg2]| {
            let points: Vec<Vec2> = segs.iter().flat_map(|s| (0..2000).map(move |k| s.point_at(f64::from(k) / 2000.0))).collect();
            (0..points.len()).fold((0.0, 0.0), |(area, length), i| {
                let (p, q) = (points[i], points[(i + 1) % points.len()]);
                (area + p.cross(q) / 2.0, length + p.dist(q))
            })
        };
        for off in [0.0, 1e-10, 1e-9] {
            let (sk, chain, exact) = outline_with_short_pieces(off);
            let (area, length) = measure(&exact);
            // The outline runs clockwise, so a positive distance is outwards.
            for d in [0.8, 2.0, 5.0, -0.8, -2.0, -5.0] {
                let mut sk = sk.clone();
                let curves = sk.offset_freeform_chain(&chain, d).unwrap_or_else(|e| panic!("{off}, {d}: {e}"));
                assert_eq!(curves.len(), 1, "{off}, {d}");
                let check = |sk: &Sketch, d: f64| {
                    let made = sk.exact_pieces(curves[0]);
                    let between = measure(&made).0.abs() - area.abs();
                    let want = length * d + std::f64::consts::PI * d * d;
                    let slack = OFFSET_TOLERANCE * (length + 2.0 * std::f64::consts::PI * d.abs());
                    assert!((between - want).abs() <= slack, "{off}, {d}: {between} for {want}");
                    for seg in made.iter().step_by(5) {
                        let found = source_distance(&exact, seg.point_at(0.3));
                        assert!((found - d.abs()).abs() < OFFSET_TOLERANCE + 1e-5, "{off}, {d}: {found}");
                    }
                };
                check(&sk, d);
                // It follows a new distance.
                sk.record_freeform_chain_offset(&chain, &curves, d).unwrap();
                sk.freeform_chain_offsets[0].distance = 0.9 * d;
                sk.refresh_freeform_chain_offsets().unwrap();
                check(&sk, 0.9 * d);
            }
        }
    }

    /// tangency-labs/solidcraft#44426: the offset of that outline has no piece as short as the
    /// outline's, at 0.8 mm either, where one that keeps them can be made. That stays so when a solve
    /// changes nothing and at another distance. An offset saved with its short pieces keeps them, so
    /// a design that uses its points and edges stays as it is.
    #[test]
    fn an_offset_leaves_out_the_pieces_too_short_to_offset() {
        let shortest =
            |sk: &Sketch, curve: usize| sk.exact_pieces(curve).iter().map(|s| s.point_at(0.0).dist(s.point_at(1.0))).fold(f64::INFINITY, f64::min);
        let (outline, chain, _) = outline_with_short_pieces(1e-10);
        for d in [0.3, 0.8, -0.8, 2.0] {
            let mut sk = outline.clone();
            let curves = sk.offset_freeform_chain(&chain, d).unwrap();
            assert!(shortest(&sk, curves[0]) > 0.01, "{d}: {}", shortest(&sk, curves[0]));
            sk.record_freeform_chain_offset(&chain, &curves, d).unwrap();
            let before = shape(&sk, curves[0]);
            sk.refresh_freeform_chain_offsets().unwrap();
            assert_eq!(shape(&sk, curves[0]), before, "{d}");
            for k in [1.01, 0.9, 1.0] {
                sk.freeform_chain_offsets[0].distance = k * d;
                sk.refresh_freeform_chain_offsets().unwrap();
                assert!(shortest(&sk, curves[0]) > 0.01, "{k} * {d}: {}", shortest(&sk, curves[0]));
            }
        }
        for d in [0.8, -0.8] {
            let mut sk = outline.clone();
            let raw = Raw::chain(&sk, &chain, d).unwrap();
            let Ok(curves) = sk.add_trimmed_offset(&raw, &samples(&raw), false, None) else { panic!("{d}") };
            assert!(shortest(&sk, curves[0]) < 1e-4, "{d}: {}", shortest(&sk, curves[0]));
            sk.record_freeform_chain_offset(&chain, &curves, d).unwrap();
            let before = shape(&sk, curves[0]);
            sk.refresh_freeform_chain_offsets().unwrap();
            assert_eq!(shape(&sk, curves[0]), before, "{d}");
            for k in [1.01, 0.9] {
                sk.freeform_chain_offsets[0].distance = k * d;
                sk.refresh_freeform_chain_offsets().unwrap();
                assert!(shortest(&sk, curves[0]) < 1e-4, "{k} * {d}: {}", shortest(&sk, curves[0]));
            }
        }
    }

    /// A piece of 0.0002 mm that stands at an angle between two smooth ones. How far it may be left
    /// out depends on the distance, and with it the offset has other curves than without: it is made
    /// with it, so that it follows a larger distance.
    #[test]
    fn an_offset_with_a_short_piece_at_an_angle_follows_a_larger_distance() {
        let (t, x) = (2e-4, 10.0);
        let (sk, mut order) = chain_of(&[
            [(0.0, 0.0), (3.0, 1.0), (7.0, 1.0), (x, 1.0)],
            [(x, 1.0), (x + 0.3 * t, 1.0 + 0.2 * t), (x + 0.6 * t, 1.0 + 0.4 * t), (x + 0.9 * t, 1.0 + 0.6 * t)],
            [(x + 0.9 * t, 1.0 + 0.6 * t), (13.0, 1.0 + 0.6 * t), (17.0, 1.0), (20.0, 0.0)],
            [(20.0, 0.0), (20.0, -9.0), (0.0, -9.0), (0.0, 0.0)],
        ]);
        order.pop();
        assert!(Raw::joined(&sk, &order, 1.0).is_some() && Raw::joined(&sk, &order, 12.0).is_none());
        let mut followed = 0;
        for d in [6.0, 9.0, 12.0, -6.0, -9.0, -12.0_f64] {
            let made = sk.clone().offset_whole_chain(&order, d).is_ok();
            let mut sk = sk.clone();
            let curves = sk.offset_freeform_chain(&order, d.signum()).unwrap();
            sk.record_freeform_chain_offset(&order, &curves, d.signum()).unwrap();
            sk.freeform_chain_offsets[0].distance = d;
            let moved = sk.refresh_freeform_chain_offsets();
            assert!(moved.is_ok() || !made, "{d}: {moved:?}");
            followed += usize::from(moved.is_ok());
        }
        assert!(followed >= 3, "{followed}");
    }

    /// A piece of 0.00007 mm that runs backwards between two smooth ones: the chain cannot even be
    /// laid out ("turns back on itself"), and its offset is still that of the two. A solve that
    /// changes nothing gives the same curve back.
    #[test]
    fn a_short_piece_that_runs_backwards_is_left_out_of_the_offset() {
        let (t, x) = (7e-5, 10.0);
        let (mut sk, mut order) = chain_of(&[
            [(0.0, 0.0), (3.0, 1.0), (7.0, 1.0), (x, 1.0)],
            [(x, 1.0), (x - t, 1.0), (x + 2.0 * t, 1.0), (x + t, 1.0)],
            [(x + t, 1.0), (13.0, 1.0), (17.0, 1.0), (20.0, 0.0)],
            [(20.0, 0.0), (20.0, -9.0), (0.0, -9.0), (0.0, 0.0)],
        ]);
        // `chain_of` closes the chain: without its last curve it is open.
        order.pop();
        let source: Vec<Seg2> = [0, 2].iter().flat_map(|k| sk.exact_pieces(order[*k].0)).collect();
        for d in [2.0, -2.0] {
            assert!(Raw::chain(&sk, &order, d).is_err());
            let mut sk = sk.clone();
            let curves = sk.offset_freeform_chain(&order, d).unwrap();
            assert_eq!(curves.len(), 1);
            check_offset(&sk, &source, &curves, 2.0, false);
            sk.record_freeform_chain_offset(&order, &curves, d).unwrap();
            let before = shape(&sk, curves[0]);
            sk.refresh_freeform_chain_offsets().unwrap();
            assert_eq!(shape(&sk, curves[0]), before);
        }
        assert!(sk.offset_freeform(order[1].0, true, 2.0).is_err(), "the short piece alone has nothing to join");
    }

    /// Which neighbour takes a short piece: across the seam of a closed chain, a quadratic (a conic
    /// of weight 1) as well, never a line, a weighted conic or beyond the end of an open chain.
    #[test]
    fn a_short_piece_joins_the_neighbour_that_can_take_it() {
        let v = Vec2::new;
        let t = 5e-5;
        let short = Seg2::Conic { a: v(0.0, 0.0), apex: v(t / 2.0, 0.0), b: v(t, 0.0), w: 1.0 };
        let conic = |w: f64| Seg2::Conic { a: v(t, 0.0), apex: v(10.0, 0.0), b: v(10.0, 10.0), w };
        let line = Seg2::Line { a: v(t, 0.0), b: v(10.0, 10.0) };
        let back = Seg2::Cubic { p0: v(10.0, 10.0), p1: v(8.0, 6.0), p2: v(3.0, 0.0), p3: v(0.0, 0.0) };
        let open = Seg2::Cubic { p0: v(10.0, 10.0), p1: v(9.0, 14.0), p2: v(6.0, 16.0), p3: v(3.0, 17.0) };
        let join = |pieces: &[(Seg2, Kind)]| {
            let mut segs: Vec<Seg2> = pieces.iter().map(|p| p.0).collect();
            let mut kinds: Vec<Kind> = pieces.iter().map(|p| p.1).collect();
            let mut curves: Vec<usize> = (0..pieces.len()).collect();
            let joined = join_short_pieces(&mut segs, &mut kinds, &mut curves, 1.0);
            assert_eq!((segs.len(), kinds.len()), (curves.len(), curves.len()));
            (joined, segs, curves)
        };
        // The quadratic after it takes it, and then starts where the short piece did.
        let (joined, segs, curves) = join(&[(short, Kind::Free), (conic(1.0), Kind::Free), (open, Kind::Free)]);
        assert!(joined);
        assert_eq!(curves, [1, 2]);
        assert_eq!(segs[0], Seg2::Conic { a: v(0.0, 0.0), apex: v(10.0, 0.0), b: v(10.0, 10.0), w: 1.0 });
        // A line or a weighted conic cannot take it: in a closed chain the last piece does.
        for (next, kind) in [(line, Kind::Line), (conic(0.8), Kind::Free)] {
            let (joined, segs, curves) = join(&[(short, Kind::Free), (next, kind), (back, Kind::Free)]);
            assert!(joined);
            assert_eq!(curves, [1, 2]);
            assert_eq!(segs[1].point_at(1.0), v(t, 0.0));
            // An open chain has nothing there.
            let (joined, segs, _) = join(&[(short, Kind::Free), (next, kind), (open, Kind::Free)]);
            assert!(!joined);
            assert_eq!(segs.len(), 3);
        }
        // Nor does a piece whose end would all but stop: its first handle is 4e-6 long, and moved over
        // a short piece of 1.5e-6 it is left with a speed under a millionth of its length. Such an
        // end is cut back, here by a quarter of the piece. With a handle twice as long it takes it.
        let u = 1e-6;
        let folded = Seg2::Cubic { p0: v(1.5 * u, 0.0), p1: v(u, 0.0), p2: v(0.5 * u, 0.0), p3: v(0.0, 0.0) };
        for (handle, taken) in [(4.0 * u, false), (8.0 * u, true)] {
            let next = Seg2::Cubic { p0: v(0.0, 0.0), p1: v(handle, 0.0), p2: v(5.0, 0.0), p3: v(10.0, 0.0) };
            assert_eq!(join(&[(folded, Kind::Free), (next, Kind::Free)]).0, taken, "{handle}");
        }
    }

    #[test]
    fn sharply_curling_zero_handle_at_a_corner() {
        // A zero-length handle far off its curve's line curls the curve's end sharply
        // (infinite curvature at the end), right before a corner, on both sides.
        let beziers = [
            [(0.0, 0.0), (10.0, -5.0), (20.0, -5.0), (30.0, 0.0)],
            [(30.0, 0.0), (35.0, 10.0), (35.0, 20.0), (30.0, 30.0)],
            [(30.0, 30.0), (25.0, 40.0), (10.0, 40.0), (5.0, 35.0)],
            [(5.0, 35.0), (2.0, 32.0), (8.0, 20.0), (8.0, 20.0)],
            [(8.0, 20.0), (0.0, 15.0), (-5.0, 5.0), (0.0, 0.0)],
        ];
        for distance in [0.5, -0.5, 1.26, -1.26, 3.0, -3.0] {
            let (mut sk, order) = chain_of(&beziers);
            let source: Vec<Seg2> = order.iter().flat_map(|(c, _)| sk.exact_segs(*c).unwrap()).collect();
            let curves = sk.offset_freeform_chain(&order, distance).unwrap();
            check_offset(&sk, &source, &curves, distance.abs(), true);
        }
    }

    #[test]
    fn untrimmable_fold_reports_the_bend() {
        // A single hairpin piece whose offset folds near its open end without crossing back.
        let (mut sk, source) = spline(&[(0.0, 0.0), (10.0, 0.0), (10.2, 0.4)], false);
        let before = sk.clone();
        if let Err(error) = sk.offset_freeform(source, true, 5.0) {
            assert!(error.to_string().contains("bend"), "{error}");
            assert_eq!(sk, before, "a refused offset leaves the sketch unchanged");
        }
    }

    #[test]
    fn a_hook_at_an_open_splines_end_is_trimmed_from_its_offset() {
        // #33927: the last two control points nearly meet, so the spline ends in a hook far
        // smaller than the distance. On the hook's inner side the plain offset folds and its tail
        // runs back over the source without crossing the rest: it was refused. It is cut back
        // where it stops being the distance from the source. (The hook's outer side, where the
        // offset swings round it, is a fit of its own and not this.)
        let d = 0.5;
        for last in [(19.996, 0.003), (19.9, 0.01), (19.0, 0.1)] {
            let mut sk = Sketch::new();
            let pts = [(0.0, 0.0), (10.0, 1.0), (20.0, 0.0), last].iter().map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
            let source =
                sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
            let exact = sk.exact_segs(source).unwrap();
            let curves = match sk.offset_freeform(source, true, d) {
                Ok(FreeformOffsetOutput::Unlinked(curves)) => curves,
                Ok(FreeformOffsetOutput::Linked(curve)) => vec![curve],
                Err(error) => panic!("{last:?}: {error}"),
            };
            check_offset(&sk, &exact, &curves, d, false);
            // Only the hook is trimmed: the offset runs on past the long span's middle.
            let reach = curves.iter().flat_map(|c| sk.exact_pieces(*c)).map(|g| g.start().x.max(g.end().x)).fold(f64::NEG_INFINITY, f64::max);
            assert!(reach > 18.0, "{last:?}: the offset stops at x = {reach}");
        }
    }

    #[test]
    fn a_cut_back_offset_keeps_its_distance_from_the_whole_spline() {
        // #33927 review: where the free ends are cut back, what is kept between the cuts is the
        // distance from all of the source, also where the source's other end comes back near it.
        // Open control point splines from a fixed-seed walk, with a hook (two points nearly
        // meeting, folded back) at the start, the end or both, offset to either side.
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut cut = 0;
        for case in 0..48 {
            let count = 5 + (next() * 5.0) as usize;
            let (mut at, mut heading) = (Vec2::new(0.0, 0.0), next() * std::f64::consts::TAU);
            let mut pts = vec![at];
            for _ in 1..count {
                heading += (next() - 0.5) * 2.6;
                let (s, c) = heading.det_sin_cos();
                at += Vec2::new(c, s) * (3.0 + next() * 4.0);
                pts.push(at);
            }
            let hook = |a: Vec2, b: Vec2, len: f64, turn: f64| a + rotate((b - a).normalized().unwrap_or(Vec2::new(1.0, 0.0)), turn) * len;
            let ends = case % 3;
            if ends != 1 {
                let start = hook(pts[0], pts[1], 0.002 + next() * 0.8, (next() - 0.5) * 1.2);
                pts.insert(0, start);
            }
            if ends != 0 {
                let n = pts.len();
                let end = hook(pts[n - 1], pts[n - 2], 0.002 + next() * 0.8, (next() - 0.5) * 1.2);
                pts.push(end);
            }
            let mut sk = Sketch::new();
            let ids = pts.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
            let source = sk
                .add_curve(CurveKind::Spline { pts: ids, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
                .unwrap();
            let exact = sk.exact_segs(source).unwrap();
            let size = 0.3 + next() * 1.7;
            for d in [size, -size] {
                let Ok(raw) = Raw::chain(&sk, &[(source, true)], d) else { continue };
                let us = samples(&raw);
                let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>().unwrap();
                let Ok(found) = crossings(&raw, &us, &pts) else { continue };
                let src = us.iter().map(|u| raw.source(*u)).collect::<Result<Vec<_>>>().unwrap();
                let Some((lo, hi)) = free_ends(&raw, &us, &src, &found) else { continue };
                cut += 1;
                for k in 0..=200 {
                    let u = lo + (hi - lo) * f64::from(k) / 200.0;
                    let q = raw.point(u).unwrap();
                    let gap =
                        exact.iter().flat_map(|s| (0..=1000).map(move |j| s.point_at(f64::from(j) / 1000.0).dist(q))).fold(f64::INFINITY, f64::min);
                    assert!(gap >= d.abs() - 0.004, "case {case}, d {d}: {gap} from the spline at {q:?} (kept {lo}..{hi})");
                }
            }
        }
        assert!(cut >= 8, "only {cut} offsets were cut back");
    }

    /// An open control point spline.
    fn over(coords: &[(f64, f64)]) -> (Sketch, usize) {
        let mut sk = Sketch::new();
        let pts = coords.iter().map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
        let source =
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        (sk, source)
    }

    /// The splines of #36504: one end curls back over the middle.
    const CURL: [(f64, f64); 10] = [(-20., 0.), (-10., 0.), (0., 0.), (10., 0.), (20., 0.), (20., 10.), (10., 14.), (0., 12.), (0., 8.), (0., 3.)];
    const HOOK: [(f64, f64); 10] = [(-15., 0.), (-5., 0.), (0., 0.), (5., 0.), (9., 0.), (10., -5.), (6., -8.), (1., -6.), (1., -5.), (0., -2.)];

    /// Offset as the command does: made, and kept with its source.
    fn recorded(sk: &mut Sketch, source: usize, d: f64) -> Vec<usize> {
        let FreeformOffsetOutput::Unlinked(curves) = sk.offset_freeform(source, true, d).unwrap() else { panic!("a linked offset") };
        sk.record_freeform_chain_offset(&[(source, true)], &curves, d).unwrap();
        curves
    }

    /// The record of `curves` as a design saved before #36504 holds it: one whole plain offset.
    fn saved_before(coords: &[(f64, f64)], d: f64) -> (Sketch, usize) {
        let (mut sk, source) = over(coords);
        let raw = Raw::chain(&sk, &[(source, true)], d).unwrap();
        let curves = sk.add_fitted(&smooth_fitted(&raw, Fit::Exact, &[]).unwrap(), 0).unwrap();
        sk.record_freeform_chain_offset(&[(source, true)], &curves, d).unwrap();
        (sk, curves[0])
    }

    #[test]
    fn an_offset_is_cut_where_the_splines_own_end_comes_back_near_it() {
        // Each offset runs along y = d past the spline's end on x = 0, `gap` from it: it is cut
        // where it is `d` from that end, at x = -r and r with r^2 = d^2 - gap^2.
        for (coords, d, end) in [(CURL, 2.0, 3.0), (CURL, 2.5, 3.0), (HOOK, -1.5, -2.0)] {
            let (mut sk, source) = over(&coords);
            let exact = sk.exact_segs(source).unwrap();
            let curves = recorded(&mut sk, source, d);
            assert_eq!(curves.len(), 2, "d {d}");
            check_offset(&sk, &exact, &curves, d.abs(), false);
            let r = (d * d - (end - d) * (end - d)).sqrt();
            let segs: Vec<_> = curves.iter().map(|c| sk.exact_pieces(*c)).collect();
            let (left, right) = (segs[0].last().unwrap().end(), segs[1].first().unwrap().start());
            assert!(left.dist(Vec2::new(-r, d)) < 1e-6 && right.dist(Vec2::new(r, d)) < 1e-6, "d {d}: {left:?} {right:?}, r {r}");
            // Every rebuild gives the same two curves, and they follow the spline when it moves.
            let made = sk.clone();
            sk.refresh_offsets().unwrap();
            for (p, q) in sk.points.iter().zip(&made.points) {
                assert!(p.pos.dist(q.pos) < 1e-9, "{} moved", p.id);
            }
            for p in sk.points.iter_mut().skip(1).take(coords.len()) {
                p.pos += Vec2::new(5.0, 1.0);
            }
            sk.refresh_offsets().unwrap();
            let start = sk.exact_pieces(curves[1])[0].start();
            assert!(start.dist(Vec2::new(r + 5.0, d + 1.0)) < 1e-6, "{start:?}");
        }
    }

    #[test]
    fn an_offset_that_keeps_its_distance_is_not_cut() {
        let (mut sk, source) = over(&HOOK);
        let exact = sk.exact_segs(source).unwrap();
        let curves = recorded(&mut sk, source, -1.0);
        assert_eq!(curves.len(), 1);
        check_offset(&sk, &exact, &curves, 1.0, false);
        let (before, whole) = saved_before(&HOOK, -1.0);
        let shape = |sk: &Sketch, c: usize| sk.exact_pieces(c);
        assert_eq!(shape(&sk, curves[0]), shape(&before, whole));
    }

    #[test]
    fn an_offset_saved_too_near_keeps_its_shape_until_its_distance_is_edited() {
        for (coords, d) in [(CURL, 2.0), (CURL, 2.5), (HOOK, -1.5)] {
            let (mut sk, curve) = saved_before(&coords, d);
            let text = serde_json::to_string(&sk).unwrap();
            assert!(!text.contains("clear_offsets"));
            let mut opened: Sketch = serde_json::from_str(&text).unwrap();
            opened.refresh_offsets().unwrap();
            assert_eq!(opened, sk);
            let id = sk.curves[curve].id.clone();
            sk.keep_offset_clear(&id);
            let error = sk.refresh_offsets().unwrap_err().to_string();
            assert!(error.contains("break the offset and make it again"), "{error}");
            // At a distance the whole offset keeps, the edit goes through.
            sk.freeform_chain_offsets[0].distance = d.signum() * 0.9;
            sk.refresh_offsets().unwrap();
            assert_eq!(sk.clear_offsets, [id]);
        }
    }

    #[test]
    fn a_copy_of_an_offset_is_kept_clear_only_with_its_source() {
        let (mut sk, source) = over(&CURL);
        let curves = recorded(&mut sk, source, 2.0);
        let ids: Vec<String> = [source, curves[0], curves[1]].iter().map(|c| sk.curves[*c].id.clone()).collect();
        let copy = |sk: &Sketch, of: &[String]| {
            let copied = sk.offsets_among(&of.iter().map(String::as_str).collect());
            let mut names = of.iter().map(|id| (id.clone(), format!("{id}_copy"))).collect();
            let mut to = Sketch::default();
            to.add_copied_offsets(&copied, &mut names).unwrap();
            to
        };
        let whole = copy(&sk, &ids);
        assert_eq!((whole.freeform_chain_offsets.len(), &whole.clear_offsets), (1, &vec![format!("{}_copy", ids[1])]));
        // The curves of the offset alone are plain geometry.
        let plain = copy(&sk, &ids[1..]);
        assert!(plain.freeform_chain_offsets.is_empty() && plain.clear_offsets.is_empty());
    }

    #[test]
    fn a_stretch_too_near_between_two_samples_is_cut_out() {
        // The curl's end clear of the offset, then nearer to it than the distance by less than a
        // fit's error (one curve still), then by more, at one place 0.18 mm long and one 1.25 mm.
        let end = |y: f64| {
            let mut coords = CURL;
            coords[9].1 = y;
            coords
        };
        for (y, pieces) in [(4.001, 1), (3.9998, 1), (3.998, 2), (3.9, 2)] {
            let (mut sk, source) = over(&end(y));
            let exact = sk.exact_segs(source).unwrap();
            let curves = recorded(&mut sk, source, 2.0);
            assert_eq!(curves.len(), pieces, "end at {y}");
            check_offset(&sk, &exact, &curves, 2.0, false);
        }
        // With so few samples that none is in the stretch, its deepest point still shows. The end
        // is put over the middle between two of them (which it does not move: they are far off).
        let count = |raw: &Raw| (0..=raw.pieces.len() * 7).map(|k| k as f64 / 7.0).collect::<Vec<f64>>();
        let mut coords = end(3.998);
        let (sk, source) = over(&coords);
        let raw = Raw::chain(&sk, &[(source, true)], 2.0).unwrap();
        let along: Vec<f64> = count(&raw).iter().map(|u| raw.point(*u).unwrap()).filter(|p| (p.y - 2.0).abs() < 0.05).map(|p| p.x).collect();
        let k = along.iter().position(|x| *x > 0.0).unwrap();
        coords[9].0 = (along[k - 1] + along[k]) / 2.0;
        let (sk, source) = over(&coords);
        let raw = Raw::chain(&sk, &[(source, true)], 2.0).unwrap();
        let us = count(&raw);
        let pts: Vec<Vec2> = us.iter().map(|u| raw.point(*u).unwrap()).collect();
        let src: Vec<Vec2> = us.iter().map(|u| raw.source(*u).unwrap()).collect();
        assert!(pts.iter().filter(|p| p.y < 2.5).all(|p| p.dist(Vec2::new(coords[9].0, 3.998)) > 2.0));
        assert_eq!(clear_arcs(&raw, &[], &us, &pts, &src).unwrap().len(), 2);
    }

    #[test]
    fn open_offsets_keep_their_distance_from_the_whole_spline() {
        // Open splines from a fixed-seed walk, most of them curling back near themselves.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut made, mut cut) = (0, 0);
        for case in 0..36 {
            let (mut at, mut heading, turn) = (Vec2::ZERO, next() * std::f64::consts::TAU, 0.5 + next() * 0.5);
            let mut coords = vec![(0.0, 0.0)];
            for _ in 0..6 + (next() * 4.0) as usize {
                heading += turn + (next() - 0.5) * 0.8;
                let (s, c) = heading.det_sin_cos();
                at += Vec2::new(c, s) * (3.0 + next() * 4.0);
                coords.push((at.x, at.y));
            }
            let size = 0.5 + next() * 2.5;
            for d in [size, -size] {
                let (mut sk, source) = over(&coords);
                let exact = sk.exact_segs(source).unwrap();
                let Ok(FreeformOffsetOutput::Unlinked(curves)) = sk.offset_freeform(source, true, d) else { continue };
                made += 1;
                cut += usize::from(curves.len() > 1);
                for q in curves.iter().flat_map(|c| sk.exact_pieces(*c)).flat_map(|s| (0..=8).map(move |j| s.point_at(f64::from(j) / 8.0))) {
                    let gap = exact.iter().map(|s| s.point_at(s.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min);
                    assert!((gap - size).abs() < OFFSET_TOLERANCE, "case {case}, d {d}: {gap} from the spline at {q:?}");
                }
            }
        }
        assert!(made >= 36 && cut >= 6, "{made} made, {cut} cut");
    }

    #[test]
    fn a_fold_refusal_names_the_curve_of_the_chain_it_is_on() {
        // #33927: in a long outline the refusal named only a point; it names the curve as well.
        // A gentle span, then one ending in a hook far tighter than the distance.
        let mut sk = Sketch::new();
        let p = [(0.0, 0.0), (10.0, 1.0), (20.0, 0.0), (30.0, 0.0), (40.0, 1.0), (50.0, 0.0), (49.996, 0.003)]
            .map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap());
        let spline = |pts: Vec<usize>| CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        let gentle = sk.add_curve(spline(p[..4].to_vec()), None).unwrap();
        let hooked = sk.add_curve(spline(p[3..].to_vec()), None).unwrap();
        let order = [(gentle, true), (hooked, true)];
        let mut named = 0;
        for d in [0.5, -0.5] {
            let raw = Raw::chain(&sk, &order, d).unwrap();
            let us = samples(&raw);
            let error = explain(&sk, &order, &raw, &us, d, bad("x")).to_string();
            if error.contains("tightest bend") {
                assert!(error.contains(&format!("on that side of {} (", sk.curves[hooked].id)), "{error}");
                named += 1;
            }
        }
        assert_eq!(named, 1, "the hook folds the offset on its inner side only");
    }

    #[test]
    fn hostile_offsets_never_panic() {
        let (sk, source) = spline(&COOKIE, true);
        let (chain, order) = bezier_chain();
        let reversed: Vec<(usize, bool)> = order.iter().rev().map(|(c, f)| (*c, !f)).collect();
        for d in [f64::NAN, f64::INFINITY, 0.0, 1e-12, 1e6, -1e6, 50.0, -50.0, 19.0, 1.26, -1.8, 1.8] {
            for forward in [true, false] {
                let _ = sk.clone().offset_freeform(source, forward, d);
                let _ = chain.clone().offset_freeform_chain(if forward { &order } else { &reversed }, d);
            }
        }
        let _ = chain.clone().offset_freeform_chain(&[], 1.0);
    }

    /// A spline and the line that closes it: the chain of the report, offset as one.
    fn spline_and_line() -> (Sketch, Vec<(usize, bool)>) {
        let mut sk = Sketch::new();
        let pts: Vec<usize> =
            [(-20.0, 0.0), (-10.0, 15.0), (10.0, 15.0), (20.0, 0.0)].iter().map(|p| sk.add_point(Vec2::new(p.0, p.1), None).unwrap()).collect();
        let spline = sk
            .add_curve(CurveKind::Spline { pts: pts.clone(), control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        let line = sk.add_line_pts(pts[3], pts[0], None).unwrap();
        (sk, vec![(spline, true), (line, true)])
    }

    /// A trimmed chain offset is rebuilt from its sources when its distance changes, and the
    /// curves it made keep their ids (#12294).
    #[test]
    fn a_trimmed_chain_offset_is_rebuilt_at_its_distance() {
        let (mut sk, order) = spline_and_line();
        let source: Vec<Seg2> = order.iter().flat_map(|(c, _)| sk.exact_pieces(*c)).collect();
        let curves = sk.offset_freeform_chain(&order, 1.0).unwrap();
        sk.record_freeform_chain_offset(&order, &curves, 1.0).unwrap();
        let ids: Vec<String> = curves.iter().map(|c| sk.curves[*c].id.clone()).collect();
        check_offset(&sk, &source, &curves, 1.0, true);
        // The distance changes: the offset is rebuilt at the new distance, in place.
        sk.freeform_chain_offsets[0].distance = 2.0;
        sk.refresh_freeform_chain_offsets().unwrap();
        assert!(ids.iter().all(|id| sk.curve_index(id).is_some()), "the offset keeps its curves");
        check_offset(&sk, &source, &curves, 2.0, true);
    }

    /// A line, an arc tangent to it and a spline, cornered where the spline meets them.
    fn line_arc_spline() -> (Sketch, Vec<(usize, bool)>) {
        let mut sk = Sketch::new();
        let p = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(Vec2::new(x, y), None).unwrap();
        let (a, b, c, e) = (p(&mut sk, 0.0, 0.0), p(&mut sk, 20.0, 0.0), p(&mut sk, 20.0, 10.0), p(&mut sk, 30.0, 10.0));
        let line = sk.add_line_pts(a, b, None).unwrap();
        // A quarter turn counter-clockwise about (20, 10), leaving the line along its tangent.
        let arc = sk.add_curve(CurveKind::Arc { c, a: b, b: e }, None).unwrap();
        let pts = vec![e, p(&mut sk, 25.0, 25.0), p(&mut sk, 5.0, 22.0), a];
        let spline =
            sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        (sk, vec![(line, true), (arc, true), (spline, true)])
    }

    /// The offset of a chain keeps a source line a line and a source arc an arc about the same
    /// centre (#4590 on the tracker: the offset round a sketch's outline came back as splines of
    /// hundreds of points, its lines among them), and a free-form run takes no more nodes than
    /// its certificate needs.
    #[test]
    fn a_chain_offset_keeps_lines_lines_and_arcs_arcs() {
        for distance in [1.0, -1.0] {
            let (mut sk, order) = line_arc_spline();
            let source: Vec<Seg2> = order.iter().flat_map(|(c, _)| sk.exact_pieces(*c)).collect();
            let curves = sk.offset_freeform_chain(&order, distance).unwrap();
            check_offset(&sk, &source, &curves, distance.abs(), true);
            let kinds: Vec<&CurveKind> = curves.iter().map(|c| &sk.curves[*c].kind).collect();
            let lines = kinds.iter().filter(|k| matches!(k, CurveKind::Line { .. })).count();
            assert_eq!(lines, 1, "the line's offset is a line ({distance})");
            // The arc's offset is an arc about (20, 10), of radius 10 -/+ the distance; any other
            // arc is a corner's, about a corner of the source.
            let about = kinds
                .iter()
                .filter_map(|k| match k {
                    CurveKind::Arc { c, a, b } => Some((sk.points[*c].pos, sk.points[*a].pos, sk.points[*b].pos)),
                    _ => None,
                })
                .filter(|(c, _, _)| c.dist(Vec2::new(20.0, 10.0)) < 1e-12)
                .collect::<Vec<_>>();
            assert_eq!(about.len(), 1, "the arc's offset is one arc ({distance})");
            let (c, a, b) = about[0];
            for end in [a, b] {
                assert!((c.dist(end) - (10.0 - distance)).abs() < 1e-9, "radius {} ({distance})", c.dist(end));
            }
            // The spline's offset: one spline, not two spans per piece up front.
            let splines: Vec<usize> = kinds
                .iter()
                .filter_map(|k| match k {
                    CurveKind::Spline { pts, .. } => Some(pts.len()),
                    _ => None,
                })
                .collect();
            assert_eq!(splines.len(), 1, "{distance}");
            let legacy = line_arc_spline().0;
            let raw = Raw::chain(&legacy, &order, distance).unwrap();
            let us = samples(&raw);
            let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>().unwrap();
            let crossings = crossings(&raw, &us, &pts).unwrap();
            let before: usize = legacy
                .kept_curves(&raw, &us, &crossings, Fit::Legacy, &[], false)
                .unwrap()
                .iter()
                .flat_map(|f| f.outs.iter())
                .map(|o| match o {
                    Out::Spline { nodes, .. } => nodes.len(),
                    _ => 0,
                })
                .max()
                .unwrap();
            assert!(splines[0] <= before, "{} nodes, {before} before ({distance})", splines[0]);
        }
    }

    /// A Bezier closed by a line offsets to one cubic B-spline on the Bezier's own piece, the
    /// line's parallel line and two corner arcs, every curve within the offset tolerance (#4590
    /// on the tracker: the Bezier's offset was a spline through dozens of nodes and the line's a
    /// spline too).
    #[test]
    fn a_bezier_closed_by_a_line_offsets_to_one_compact_spline_and_a_line() {
        for distance in [2.0, -2.0] {
            let mut sk = Sketch::new();
            let pts: Vec<usize> =
                [(0.0, 0.0), (10.0, 20.0), (30.0, 20.0), (40.0, 0.0)].iter().map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
            let (a, b) = (pts[0], pts[3]);
            let bezier =
                sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
            let line = sk.add_line_pts(b, a, None).unwrap();
            let order = vec![(bezier, true), (line, true)];
            let source: Vec<Seg2> = order.iter().flat_map(|(c, _)| sk.exact_pieces(*c)).collect();
            let curves = sk.offset_freeform_chain(&order, distance).unwrap();
            check_offset(&sk, &source, &curves, distance.abs(), true);
            let splines: Vec<usize> = curves
                .iter()
                .filter_map(|c| match &sk.curves[*c].kind {
                    CurveKind::Spline { pts, control: true, degree: 3, nurbs: Some(_), .. } => Some(pts.len()),
                    _ => None,
                })
                .collect();
            assert_eq!(splines.len(), 1, "one control point spline ({distance})");
            assert!(splines[0] <= 16, "{} control points ({distance})", splines[0]);
            assert_eq!(curves.iter().filter(|c| matches!(sk.curves[**c].kind, CurveKind::Line { .. })).count(), 1, "{distance}");
        }
    }

    /// A chain offset saved before lines kept their form holds a spline for the line's offset:
    /// a rebuild gives it back as that spline, point for point, and a new distance still moves
    /// it in place.
    #[test]
    fn a_saved_chain_offset_with_a_spline_for_its_line_rebuilds_as_it_was() {
        let (mut sk, order) = spline_and_line();
        let source: Vec<Seg2> = order.iter().flat_map(|(c, _)| sk.exact_pieces(*c)).collect();
        let curves = sk.offset_freeform_chain(&order, 1.0).unwrap();
        sk.record_freeform_chain_offset(&order, &curves, 1.0).unwrap();
        // As it was saved: the trimmed offset fitted the old way, every run a spline.
        let raw = Raw::chain(&sk, &order, 1.0).unwrap();
        let us = samples(&raw);
        let pts = us.iter().map(|u| raw.point(*u)).collect::<Result<Vec<_>>>().unwrap();
        let crossings = crossings(&raw, &us, &pts).unwrap();
        let legacy = sk.kept_curves(&raw, &us, &crossings, Fit::Legacy, &[], false).unwrap();
        let outs: Vec<&Out> = legacy.iter().flat_map(|f| f.outs.iter()).collect();
        assert_eq!(outs.len(), curves.len());
        let mut lines = 0;
        for (curve, out) in curves.iter().zip(&outs) {
            let (a, b) = match sk.curves[*curve].kind.clone() {
                CurveKind::Line { a, b } => {
                    lines += 1;
                    (a, b)
                }
                CurveKind::Spline { pts, .. } => (pts[0], pts[pts.len() - 1]),
                _ => continue,
            };
            let Out::Spline { nodes, .. } = out else { panic!("the old fit makes splines") };
            let mut pts = vec![a];
            for n in nodes.iter().skip(1).take(nodes.len() - 2) {
                pts.push(sk.add_point(*n, None).unwrap());
            }
            pts.push(b);
            sk.curves[*curve].kind = CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        }
        assert_eq!(lines, 1, "a fresh offset keeps the line a line");
        let saved = sk.clone();
        sk.refresh_freeform_chain_offsets().unwrap();
        for (now, then) in sk.curves.iter().zip(&saved.curves) {
            assert_eq!(now.kind, then.kind, "{} keeps its kind and points", now.id);
        }
        for (now, then) in sk.points.iter().zip(&saved.points) {
            assert!(now.pos.dist(then.pos) < 1e-12, "{} stays at {:?}", now.id, then.pos);
        }
        sk.freeform_chain_offsets[0].distance = 2.0;
        sk.refresh_freeform_chain_offsets().unwrap();
        check_offset(&sk, &source, &curves, 2.0, true);
    }

    /// `pairs_apart` as it was, the reference for its box sweep: every pair, in order.
    fn old_pairs_apart(prims: &[Prim], budget: usize) -> Result<()> {
        let mut work = budget;
        for i in 0..prims.len() {
            for j in i + 1..prims.len() {
                if !apart(&prims[i], &prims[j], 0, &mut work) {
                    return Err(bad(if work == 0 {
                        "trimmed offset certificate work limit exceeded"
                    } else {
                        "trimmed offset self-intersection or ambiguous close contact"
                    }));
                }
            }
        }
        Ok(())
    }

    /// A pair scan's outcome, and how many times it called `apart`.
    fn scan(f: fn(&[Prim], usize) -> Result<()>, prims: &[Prim], budget: usize) -> (String, usize) {
        APART_CALLS.with(|n| n.set(0));
        let outcome = format!("{:?}", f(prims, budget));
        (outcome, APART_CALLS.with(std::cell::Cell::get))
    }

    /// `n` pieces end to end round a circle on shared nodes, as a fit makes them: cubics, and
    /// every third piece an arc.
    fn ring(n: usize, r: f64) -> Vec<Prim> {
        let step = std::f64::consts::TAU / n as f64;
        let node = |k: usize| Vec2::from_angle((k % n) as f64 * step) * r;
        let handle = 4.0 / 3.0 * (step / 4.0).det_tan() * r;
        (0..n)
            .map(|k| {
                let (a, b) = (k as f64 * step, (k + 1) as f64 * step);
                let (p0, p1) = (node(k), node(k + 1));
                if k % 3 == 2 {
                    Prim::Arc { center: Vec2::ZERO, radius: r, start_angle: a, sweep: step, p0, p1 }
                } else {
                    Prim::Cubic([p0, p0 + Vec2::from_angle(a).perp() * handle, p1 - Vec2::from_angle(b).perp() * handle, p1])
                }
            })
            .collect()
    }

    fn rng(state: &mut u64) -> f64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        (*state >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The box sweep against the full scan, on rings (some with a piece pulled across its
    /// neighbours), scattered pieces, and hostile ones (a duplicate, a point-like piece, boxes
    /// that just touch, NaN, infinity), at budgets from none to past the work the scan needs:
    /// the same outcome every time, the same error first, and never more calls of `apart`.
    #[test]
    fn pairs_apart_matches_the_full_scan() {
        let mut state = 0x2865_3000_9E37_79B9_u64;
        let line = |a: Vec2, b: Vec2| Prim::Cubic([a, a.lerp(b, 1.0 / 3.0), a.lerp(b, 2.0 / 3.0), b]);
        // Ok, a contact, the work limit.
        let mut outcomes = [0usize; 3];
        for case in 0..160 {
            let n = 6 + case % 30;
            let mut prims = if case % 2 == 0 {
                ring(n, 10.0 + 40.0 * rng(&mut state))
            } else {
                (0..n)
                    .map(|_| {
                        let p0 = Vec2::new(60.0 * rng(&mut state), 60.0 * rng(&mut state));
                        let s = 20.0 * rng(&mut state);
                        let mut c = [p0; 4];
                        for p in c.iter_mut().skip(1) {
                            *p = p0 + Vec2::new(s * rng(&mut state), s * (rng(&mut state) - 0.5));
                        }
                        Prim::Cubic(c)
                    })
                    .collect()
            };
            // A ring's first piece is a cubic: pull a handle across its neighbours.
            if let (2, Some(Prim::Cubic(c))) = (case % 4, prims.first_mut()) {
                c[1] = c[1] * (1.0 + rng(&mut state));
            }
            let at = (rng(&mut state) * n as f64) as usize;
            let p = Vec2::new(60.0 * rng(&mut state), 60.0 * rng(&mut state));
            match case % 7 {
                1 => {
                    prims.insert(at, line(p + Vec2::new(1.0, 0.0), p + Vec2::new(2.0, 1.0)));
                    prims.insert(at, line(p, p + Vec2::new(1.0, 1.0)));
                }
                2 => prims.insert(at, prims[0]),
                3 => prims.insert(at, Prim::Cubic([p; 4])),
                4 => prims.insert(at, Prim::Cubic([p, Vec2::new(f64::NAN, p.y), p + Vec2::new(1.0, 0.0), p + Vec2::new(2.0, 0.0)])),
                5 => prims.insert(at, line(p, Vec2::new(f64::INFINITY, p.y))),
                _ => {}
            }
            let pairs = prims.len() * (prims.len() - 1) / 2;
            let (reference, needed) = scan(old_pairs_apart, &prims, MAX_PAIR_WORK);
            let step = (needed.saturating_sub(pairs) / 40).max(1);
            for budget in [0, 1, pairs - 1].into_iter().chain((pairs..=needed + 1).step_by(step)).chain([needed, MAX_PAIR_WORK]) {
                let (old, old_calls) = scan(old_pairs_apart, &prims, budget);
                let (new, new_calls) = scan(pairs_apart, &prims, budget);
                assert_eq!(new, old, "case {case}, budget {budget}");
                assert!(new_calls <= old_calls, "case {case}, budget {budget}: {new_calls} calls, {old_calls} before");
                let outcome = match old.as_str() {
                    "Ok(())" => 0,
                    error if error.contains("work limit") => 2,
                    _ => 1,
                };
                outcomes[outcome] += 1;
            }
            assert_eq!(scan(pairs_apart, &prims, MAX_PAIR_WORK).0, reference, "case {case}");
        }
        assert!(outcomes.iter().all(|&count| count > 0), "{outcomes:?}");
    }

    /// A ring of 1200 pieces, as a long fitted offset makes: the full scan compares all 719 400
    /// pairs, the sweep only pieces whose boxes overlap.
    #[test]
    fn pairs_apart_compares_only_pieces_whose_boxes_overlap() {
        let prims = ring(1200, 100.0);
        let (old, old_calls) = scan(old_pairs_apart, &prims, MAX_PAIR_WORK);
        BOX_TESTS.with(|n| n.set(0));
        let (new, new_calls) = scan(pairs_apart, &prims, MAX_PAIR_WORK);
        let boxes = BOX_TESTS.with(std::cell::Cell::get);
        eprintln!("calls of apart: {old_calls} before, {new_calls} after ({boxes} box pairs tested)");
        assert_eq!(old, "Ok(())");
        assert_eq!(new, old);
        assert!(new_calls * 100 <= old_calls, "{new_calls} calls of apart, {old_calls} before");
    }

    /// #28654: `nearer_than_offset` measures only the source samples whose run's box reaches the
    /// tested point, the spacing and the piece flags found once per `kept_arcs`.
    mod nearness {
        use super::*;

        /// The scan before #28654, compact: every sample measured, the spacing and the piece flags
        /// found again, on every test.
        fn old_candidates(raw: &Raw, us: &[f64], src: &[Vec2], q: Vec2, limit: f64) -> Option<Vec<usize>> {
            let dist: Vec<f64> = src.iter().map(|p| p.dist(q)).collect();
            if dist.iter().any(|d| *d < limit) {
                return None;
            }
            let spacing = src.windows(2).map(|w| w[0].dist(w[1])).fold(0.0_f64, f64::max);
            let at = |i: usize| dist.get(i).copied().unwrap_or(f64::INFINITY);
            let piece = |i: usize| us.get(i).and_then(|u| raw.locate(*u).ok()).is_some_and(|(p, _)| matches!(raw.pieces.get(p), Some(Src::Seg(_))));
            let mut found: Vec<usize> = (0..dist.len())
                .filter(|i| {
                    let before = if *i == 0 { f64::INFINITY } else { at(i - 1) };
                    piece(*i) && at(*i) <= before && at(*i) <= at(i + 1) && at(*i) < raw.d.abs() + spacing
                })
                .collect();
            found.sort_by(|a, b| at(*a).total_cmp(&at(*b)));
            found.truncate(64);
            Some(found)
        }

        fn limit(raw: &Raw) -> f64 {
            raw.d.abs() * (1.0 - 1e-9) - 1e-12
        }

        fn sampled(sk: &Sketch, order: &[(usize, bool)], distance: f64) -> (Raw, Vec<f64>, Vec<Vec2>) {
            let raw = Raw::chain(sk, order, distance).unwrap();
            let us = samples(&raw);
            let src = us.iter().map(|u| raw.source(*u)).collect::<Result<Vec<_>>>().unwrap();
            (raw, us, src)
        }

        /// The new scan against the old one at each of `probes`.
        fn same_as_before(raw: &Raw, us: &[f64], src: &[Vec2], probes: &[Vec2]) {
            let near = Nearness::new(raw, us, src);
            for q in probes {
                assert_eq!(near_candidates(src, &near, *q, limit(raw)), old_candidates(raw, us, src, *q, limit(raw)), "at {q:?}");
            }
        }

        /// Random points on the offset and about the source (fixed seed), and points exactly the
        /// limit, the distance, the reach or a grown box's side away: the same samples in the same
        /// order, or the same early answer.
        #[test]
        fn candidates_match_the_full_scan() {
            let (cookie, source) = spline(&COOKIE, true);
            let (chain, order) = line_arc_spline();
            let cases = [(&cookie, vec![(source, true)], 1.26), (&chain, order.clone(), 1.0), (&chain, order, -1.0)];
            let mut seed = 28_654_u64;
            let mut rnd = move || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (seed >> 11) as f64 / (1u64 << 53) as f64
            };
            for (sk, order, distance) in cases {
                let (raw, us, src) = sampled(sk, &order, distance);
                let near = Nearness::new(&raw, &us, &src);
                assert!(!near.boxes.is_empty());
                let mut probes = Vec::new();
                for _ in 0..200 {
                    probes.push(raw.point(rnd() * raw.span()).unwrap());
                    let p = src[(rnd() * src.len() as f64) as usize];
                    probes.push(p + Vec2::new(rnd() - 0.5, rnd() - 0.5) * (4.0 * distance.abs()));
                }
                for k in [0, src.len() / 3, src.len() - 1] {
                    for r in [limit(&raw), distance.abs(), near.reach] {
                        probes.extend([src[k] + Vec2::new(r, 0.0), src[k] - Vec2::new(0.0, r)]);
                    }
                }
                for b in near.boxes.iter().step_by(7) {
                    probes.extend([b.max, b.min, Vec2::new(b.max.x + 1e-12, b.min.y), Vec2::new(b.min.x, b.max.y + 1e-12)]);
                }
                same_as_before(&raw, &us, &src, &probes);
            }
        }

        /// Tied minima past the cap of 64, doubled samples, one point repeated, and points that are
        /// not finite or huge (every sample measured then): the same as before.
        #[test]
        fn candidates_match_at_ties_the_cap_and_odd_values() {
            let (cookie, source) = spline(&COOKIE, true);
            let (raw, us, _) = sampled(&cookie, &[(source, true)], 1.26);
            let q = Vec2::new(10.0, 10.0);
            // 200 samples round `q` on the first piece, every other one the distance away: 100 tied minima.
            let ring: Vec<Vec2> =
                (0..200).map(|k| q + Vec2::from_angle(k as f64 * std::f64::consts::TAU / 200.0) * if k % 2 == 0 { 1.26 } else { 1.3 }).collect();
            let near = Nearness::new(&raw, &us[..200], &ring);
            assert_eq!(near_candidates(&ring, &near, q, limit(&raw)).unwrap().len(), 64, "the cap is reached");
            let doubled: Vec<Vec2> = ring.iter().flat_map(|p| [*p, *p]).collect();
            let mut odd = ring.clone();
            odd[5] = Vec2::new(f64::NAN, 0.0);
            odd[50] = Vec2::new(f64::INFINITY, 3.0);
            let huge: Vec<Vec2> = ring.iter().map(|p| *p * 1e200).collect();
            let one = vec![q; 100];
            let probes = [q, q + Vec2::new(1.26, 0.0), Vec2::new(f64::NAN, 1.0), Vec2::new(f64::INFINITY, 0.0), q * 1e200];
            for src in [&ring, &doubled, &odd, &huge, &one] {
                same_as_before(&raw, &us[..src.len()], src, &probes);
            }
        }

        /// Two hundred tests along the cookie's offset measure a small share of the samples the full
        /// scan measured (every one on every test, and as many steps again for the spacing).
        #[test]
        fn a_test_measures_only_the_samples_near_it() {
            let (cookie, source) = spline(&COOKIE, true);
            let (raw, us, src) = sampled(&cookie, &[(source, true)], 1.26);
            let near = Nearness::new(&raw, &us, &src);
            NEAR_DISTS.with(|n| n.set(0));
            let mut found = 0;
            for k in 0..200 {
                let q = raw.point(k as f64 * raw.span() / 200.0).unwrap();
                found += near_candidates(&src, &near, q, limit(&raw)).map_or(0, |c| c.len());
            }
            let (measured, before) = (NEAR_DISTS.with(|n| n.get()), 200 * src.len());
            println!("#28654: {measured} distances measured for 200 tests ({found} candidates), {before} before");
            assert!(measured * 10 < before, "{measured} distances measured, {before} before");
        }
    }

    #[test]
    fn a_shallow_fold_at_a_splines_free_end_is_cut_from_its_offset() {
        // #35967 review: a bend of radius 1.286 at the spline's end. At distances a little over
        // it the offset's tail folds back, too little to count as nearer than the distance, and
        // the whole offset could not be certified: it was refused.
        const TIGHT_END: [(f64, f64); 7] = [(0., 0.), (18., 0.), (30., 6.), (28., 15.), (18., 14.), (15., 8.), (14.8, 7.3)];
        for d in [1.35, 1.5, 1.6, 1.7021, 1.8, 1.85] {
            let (mut sk, source) = over(&TIGHT_END);
            let exact = sk.exact_segs(source).unwrap();
            let curves = recorded(&mut sk, source, d);
            check_offset(&sk, &exact, &curves, d, false);
            // Only the end is trimmed, and a rebuild gives the same points.
            let made = sk.clone();
            sk.refresh_offsets().unwrap();
            assert_eq!(sk.points.len(), made.points.len(), "d {d}");
            for (p, q) in sk.points.iter().zip(&made.points) {
                assert!(p.pos.dist(q.pos) < 1e-9, "d {d}: {} moved", p.id);
            }
        }
    }
}
