//! Fillets beyond a constant radius: a radius that varies along the edge (from one end to the
//! other) and chord-length fillets (the width across the blend given instead of the radius).
//! SMLib builds both ([`crate::blend_smlib`]): a variable round as its variable-radius solver on a
//! B-spline radius law, a chord fillet as its constant-chord solver. On a straight edge between
//! two planar faces the band a radius law takes from the faces is checked against the faces
//! first, which also gives a [`taper`] its room along the edge.

use cad_geom::det::DetMath;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

use crate::blend::{Faces, too_large, unsupported};
use crate::body::Body;
use crate::{KernelError, Result, guard};

/// The two planar faces at an edge, the in-face directions away from it (`t1`, `t2`), the
/// angle between the directions.
struct EdgeFrame {
    i1: usize,
    i2: usize,
    t1: Vec3,
    t2: Vec3,
    phi: f64,
}

fn edge_frame(rec: &Faces, e: usize) -> Result<EdgeFrame> {
    let faces: Vec<usize> = rec.faces_of(e).into_iter().map(|f| f as usize).collect();
    let [i1, i2] = faces[..] else { return Err(unsupported("the edge is not between two faces")) };
    let (Some(n1), Some(n2)) = (rec.plane_normal(i1), rec.plane_normal(i2)) else {
        return Err(unsupported("both faces next to the edge must be planar"));
    };
    let into = |f: usize| -> Option<Vec3> {
        let mut uses = rec.uses(f).filter(|u| u.edge as usize == e);
        let u = uses.next()?;
        if uses.next().is_some() {
            return None;
        }
        rec.direction_into_face(f, u)
    };
    let (Some(t1), Some(t2)) = (into(i1), into(i2)) else { return Err(KernelError::Failed("blend: edge direction".into())) };
    let phi = t1.dot(t2).clamp(-1.0, 1.0).det_acos();
    let convex = n1.dot(t2) < -1e-9 && n2.dot(t1) < -1e-9;
    let concave = n1.dot(t2) > 1e-9 && n2.dot(t1) > 1e-9;
    if !(phi > 1e-3 && phi < std::f64::consts::PI - 1e-3) || !(convex || concave) {
        return Err(unsupported("the faces at the edge are tangent or the edge is ambiguous"));
    }
    Ok(EdgeFrame { i1, i2, t1, t2, phi })
}

/// Fillet one straight edge with radius `r0` at its end nearest `start` and `r1` at the other.
pub fn fillet_variable(body: &Body, edge_at: Vec3, start: Vec3, r0: f64, r1: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable");
    fillet_variable_points(body, edge_at, start, &[(0.0, r0), (1.0, r1)], false)
}

pub use solidcraft_kernel_api::op_values::RadiusSpline;

/// Fillet one straight edge with a radius that varies along it: (position, radius) points with
/// positions 0 (the end nearest `start`) to 1 (the other end) and any between, the radius
/// straight between them or `smooth`. One end's radius may be zero.
pub fn fillet_variable_points(body: &Body, edge_at: Vec3, start: Vec3, points: &[(f64, f64)], smooth: bool) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_points");
    fillet_variable_spline(body, edge_at, start, &RadiusSpline::of_points(points, smooth)?)
}

/// Shape and extent of a variable chamfer.
#[derive(Clone, Debug, Default)]
pub struct VariableChamferOptions {
    /// Smooth interpolation through interior profile points.
    pub smooth: bool,
    /// Exchange the supporting faces assigned to the two distances.
    pub flip: bool,
    /// Unmodified length from the end nearest the start pick, in millimetres.
    pub start_offset: f64,
    /// Unmodified length from the opposite end, in millimetres.
    pub end_offset: f64,
    /// Reserved; explicit transitions are unsupported.
    pub transition_length: Option<f64>,
}

/// Chamfer with the same setback on both faces at each profile position.
pub fn chamfer_variable_points(body: &Body, edge_at: Vec3, start: Vec3, points: &[(f64, f64)], smooth: bool) -> Result<Body> {
    if points.len() > 100 {
        return Err(KernelError::Invalid("a variable chamfer takes at most 100 points".into()));
    }
    let pairs: Vec<_> = points.iter().map(|&(t, d)| (t, d, d)).collect();
    chamfer_variable_two_distances(body, edge_at, start, &pairs, &VariableChamferOptions { smooth, ..Default::default() })
}

/// Chamfer with two independent setback values per profile point. Positions run from the
/// end nearest `start` and the first distance is on the face facing up most (reversed by `flip`).
///
/// Supports linear or smooth independent positive setbacks along a full-length convex
/// polyhedral edge with square ends. Other profiles and partial extents are refused.
pub fn chamfer_variable_two_distances(
    body: &Body,
    edge: Vec3,
    start: Vec3,
    points: &[(f64, f64, f64)],
    options: &VariableChamferOptions,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "chamfer_variable_two_distances");
    body.require_brep("variable chamfer")?;
    let valid_distance = |d: f64| d.is_finite() && (0.0..1e6).contains(&d);
    if !(edge.is_finite() && start.is_finite())
        || !(2..=100).contains(&points.len())
        || points
            .iter()
            .any(|&(t, a, b)| !t.is_finite() || !(0.0..=1.0).contains(&t) || !valid_distance(a) || !valid_distance(b) || (a == 0.0) != (b == 0.0))
        || ![options.start_offset, options.end_offset].into_iter().all(valid_distance)
    {
        return Err(KernelError::Invalid("invalid variable chamfer pick, profile or extent".into()));
    }
    let mut profile = points.to_vec();
    profile.sort_by(|a, b| a.0.total_cmp(&b.0));
    if profile.first().map(|p| p.0) != Some(0.0)
        || profile.last().map(|p| p.0) != Some(1.0)
        || profile.windows(2).any(|p| matches!(p, [a, b] if b.0 - a.0 < 1e-9))
    {
        return Err(KernelError::Invalid("give distinct chamfer profile positions, including 0 and 1".into()));
    }
    let unsupported_profile = |why: &str| KernelError::Invalid(format!("variable chamfer not supported: {why}"));
    if options.transition_length.is_some() {
        return Err(unsupported_profile("transition_length must be omitted"));
    }
    if options.start_offset > 0.0 || options.end_offset > 0.0 {
        return Err(unsupported_profile("partial edge extents need setback transitions"));
    }
    let (Some(&(_, a, _)), Some(&(_, c, _))) = (profile.first(), profile.last()) else {
        return Err(KernelError::Invalid("give both chamfer profile ends".into()));
    };
    if a == 0.0 || c == 0.0 {
        return Err(unsupported_profile("zero-size ends need a setback transition"));
    }
    guard("variable chamfer", || {
        let form = body.ops_body().ok_or_else(|| KernelError::Failed("variable chamfer: no kernel body".into()))?;
        let point = |p: Vec3| [p.x, p.y, p.z];
        let map_err = |e| match e {
            solidcore_ops::Error::Unsupported(why) => unsupported_profile(why),
            solidcore_ops::Error::Argument => KernelError::Invalid("variable chamfer: no edge at the pick or invalid geometry".into()),
            solidcore_ops::Error::Internal(why) => KernelError::Internal(format!("variable chamfer: {why}")),
            solidcore_ops::Error::TooLarge { size, face, .. } => {
                let fit = if size > 0.0 { format!("; scale all setbacks by {size:.8}") } else { String::new() };
                let obstacle = face.map_or_else(|| "another edge or vertex".into(), |[x, y, z]| format!("geometry at ({x}, {y}, {z})"));
                KernelError::TooLarge(format!("variable chamfer at the requested scale 1 reaches or cannot be cleared from {obstacle}{fit}"))
            }
            _ => KernelError::Failed(format!("variable chamfer: {e}")),
        };
        let result = solidcore_ops::split::planar_variable_chamfer(
            &form.0,
            point(edge),
            body.size() * 0.05 + 1e-3,
            point(start),
            [1e-6, 1e-3, 1.0],
            options.flip,
            &profile,
            options.smooth,
        )
        .map_err(map_err)?;
        let (record, _) = result.to_record().map_err(map_err)?;
        Body::from_record(record)
    })
}

/// Fillet one edge with the radius `spline` along it, its positions from the end nearest
/// `start`. One end's radius may be zero. A law whose round would leave the faces beside the
/// edge is SMLib's refusal ([`KernelError::TooLarge`]).
pub fn fillet_variable_spline(body: &Body, edge_at: Vec3, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_spline");
    let checked = || crate::checks::fillet_variable(edge_at, start, spline);
    body.require_brep("fillet")?;
    checked()?;
    crate::blend_smlib::fillet_variable(body, edge_at, start, spline)
}

/// Fillet the edges at `edges`, one tangent chain (as [`crate::tangent_chain`] gives it), with
/// one radius `spline` along the whole chain: 0 at the chain's end nearest `start`, 1 at its
/// other end, each edge taking the part its share of the chain's length gives, so the radius
/// agrees where two edges meet. One end's radius may be zero. A closed chain, or edges that do
/// not join end to end, are not supported, and a round SMLib's check refuses is refused.
pub fn fillet_variable_spline_chain(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_spline_chain");
    let checked = || crate::checks::fillet_variable_chain(edges, start, spline);
    body.require_brep("fillet")?;
    checked()?;
    checked_chain(crate::blend_smlib::fillet_variable_chain(body, edges, start, spline)?)
}

/// Fillet several tangent chains in one blend, each of `chains` with the whole radius `spline`
/// along it as [`fillet_variable_spline_chain`] runs it along one. Chains that meet at a corner
/// (a rim and the notch cut through it) have their rounds joined there as a constant round's are.
pub fn fillet_variable_spline_chains(body: &Body, chains: &[Vec<Vec3>], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_spline_chains");
    let checked = || crate::checks::fillet_variable_chains(chains, start, spline);
    body.require_brep("fillet")?;
    checked()?;
    checked_chain(crate::blend_smlib::fillet_variable_chains(body, chains, start, spline)?)
}

/// A round along a chain, passed on where its body checks.
fn checked_chain(made: Body) -> Result<Body> {
    // SMLib can build a law that varies along a chain through a curved edge with its round's
    // edges off its surfaces; refused here, so a caller can round the picked edge alone instead
    // GATE: kept only on a check that ran; one SMLib's check does not run on is refused (gate)
    if let Some(failure) = crate::validation::failing_check(&made)?.gate()? {
        return Err(KernelError::Failed(format!("SMLib's check refuses the round along the chain: {failure}")));
    }
    Ok(made)
}

/// The seam at `edges` rounded with the rolling ball whose contact with one of its faces follows
/// the hold line `hold`: the law of [`hold_line_points`], which it is built with as read off the
/// seam, at the seam's own parameter. It keeps the round within the first of [`HOLD_SHARES`] of the
/// line's length whose law and round both come out: smooth where it can and straight between
/// points where the line has corners.
pub fn fillet_hold_line(body: &Body, edges: &[Vec3], hold: &[Vec3], first: usize, at: Vec3) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_hold_line");
    let points = hold_line_points(body, edges, hold, first, at)?;
    let start = hold.first().copied().unwrap_or(at);
    let length: f64 = hold.iter().zip(hold.iter().skip(1)).map(|(a, b)| a.dist(*b)).sum();
    let corner = has_corner(hold);
    let mut refused = None;
    // A law that keeps close to a corner turns too sharply for a round: only the loosest are tried.
    for share in HOLD_SHARES.into_iter().skip(if corner { 3 } else { 0 }) {
        let Some(law) = RadiusSpline::following(&points, share * length)? else { continue };
        crate::checks::fillet_variable_chain(edges, start, &law)?;
        match crate::blend_smlib::fillet_measured_chain(body, edges, start, &law).and_then(checked_chain) {
            Ok(made) => return Ok(made),
            Err(KernelError::TooLarge(_)) if !corner => {
                return Err(no_round("the round along it is larger than the surfaces beside the seam have room for: draw the line nearer the seam"));
            }
            Err(e @ (KernelError::Failed(_) | KernelError::Wrapper { .. } | KernelError::TooLarge(_))) => refused = Some(e),
            Err(e) => return Err(e),
        }
    }
    let Some(e) = refused else {
        return Err(no_round(if turns(hold).map(|(turn, _)| turn).sum::<f64>() > BENT {
            "it bends too often for the radius to follow it: use a line with fewer bends"
        } else {
            "the radius along it changes too often or too sharply to follow, as where the seam winds, or curves about as tightly as the round would: draw the line nearer the seam"
        }));
    };
    // A round refused without its proofs may build with them: this wording is not final then.
    if crate::rigor::rigor() == crate::rigor::Rigor::Fast && !matches!(e, KernelError::TooLarge(_)) {
        crate::rigor::worded_by_rigor();
    }
    Err(no_round(if corner {
        CORNER
    } else {
        "the round along it could not be built: draw the line nearer the seam, or give a radius (a line far from a seam that curves tightly asks for a round the seam has no room for)"
    }))
}

/// A hold line refused, `why` read after "the hold line gives no round".
fn no_round(why: &str) -> KernelError {
    KernelError::Invalid(format!("the hold line gives no round: {why}"))
}

/// Why a hold line with a corner whose round does not build is refused.
const CORNER: &str = "it has a corner, and the round cannot turn there: round the corner off with an arc, or draw the line as a spline";

/// How far (mm) a line of straight pieces may stray from a curve it is read from, taken well above
/// what the caller reads a hold line to (0.0001 mm): pieces that stray further meet in a corner.
const CORNER_STRAY: f64 = 1e-3;

/// The angle (radians) by which the pieces before and after each inner point of `hold` turn, with
/// the length of the shorter piece.
fn turns(hold: &[Vec3]) -> impl Iterator<Item = (f64, f64)> + '_ {
    hold.windows(3).filter_map(|w| {
        let [a, b, c] = w else { return None };
        let (before, after) = (*b - *a, *c - *b);
        let turn = solidcore_ops::affine::turn_between([before.x, before.y, before.z], [after.x, after.y, after.z]).map_or(0.0, |(_, turn)| turn);
        Some((turn, a.dist(*b).min(b.dist(*c))))
    })
}

/// Whether the line `hold` turns at a point by more than a smooth curve read as straight pieces
/// does: two pieces of length `l` turning by `t` stray by `l t / 8` from the curve through them.
fn has_corner(hold: &[Vec3]) -> bool {
    turns(hold).any(|(turn, length)| length * turn / 8.0 > CORNER_STRAY)
}

/// Whether the line whose law's points are `law` (each `[position, radius, reach]`) crosses the
/// chain between its ends: its distance from the chain, `reach`, comes down to a point and goes up
/// again as steeply, from less than the step between points.
fn crosses(law: &[[f64; 3]]) -> bool {
    law.windows(3).any(|w| {
        let [[_, _, a], [_, _, b], [_, _, c]] = w else { return false };
        b <= a && b <= c && *b <= (a - b).max(c - b)
    })
}

/// How far (radians) a line turns in all to be called bent.
const BENT: f64 = 0.02;

/// How close the round of a hold line keeps to it, as shares of the line's length, tried in turn
/// ([`fillet_hold_line`]): 0.01 mm to 0.06 mm on a line of 1 m. A share, so that a shape builds at
/// every size. The closest may ask for more radii than a law may have, and a round that does not
/// come out along one law often does along the next: its surface runs through other sections.
const HOLD_SHARES: [f64; 5] = [1e-5, 1.5e-5, 2.5e-5, 4e-5, 6e-5];

/// The radius along the edges at `edges` (one tangent chain between the same two faces of the
/// sewn body `body`), 0 at the chain's end nearest the first point of `hold`, of the rolling ball
/// whose contact with one of the faces follows the hold line `hold` (points on or near that face,
/// from one end of the chain to the other), as points `[position, radius, reach]`
/// ([`RadiusSpline::following`]).
/// The face is the one sewn from body `first` of the stitch that made `body` (0 or 1); where its
/// history does not say, the one nearest `at`. A hold line that gives no radius somewhere (it
/// touches the other face, turns back along the chain or stops short of an end) is refused with
/// why, and so is one wholly past the seam, on the part of its surface cut away.
fn hold_line_points(body: &Body, edges: &[Vec3], hold: &[Vec3], first: usize, at: Vec3) -> Result<Vec<[f64; 3]>> {
    let _span = solidcraft_profile::span("kernel", "hold_line_points");
    body.require_brep("fillet")?;
    let start = *hold.first().ok_or_else(|| KernelError::Invalid("a hold line needs its points".into()))?;
    let face = seam_face(body, edges, first)?;
    let on = match face {
        Some(face) => crate::splitface::inner_points(body)?.get(face).copied().flatten().unwrap_or(at),
        None => at,
    };
    let law = crate::blend_smlib::hold_line_radii(body, edges, start, hold, on)?;
    if crosses(&law) {
        return Err(no_round("it crosses the seam: keep it on the side of the seam that is kept"));
    }
    if let Some(face) = face
        && past_the_seam(body, edges, hold, face)?
    {
        return Err(no_round("it lies past where the surfaces meet, on the part of its surface that is cut away: draw it on the side kept"));
    }
    Ok(law)
}

/// Whether every point of `hold` is as near the seam at `edges` as it is the face `face` beside
/// it: the face lies on the seam's other side, and the line on the part of its surface cut away.
fn past_the_seam(body: &Body, edges: &[Vec3], hold: &[Vec3], face: usize) -> Result<bool> {
    use crate::distance::{Members, point_closest};
    let seam = crate::blend_smlib::picked_edges(body, edges)?.0;
    let near = body.size() * 1e-9;
    for p in hold {
        let (Some(to_face), Some(to_seam)) = (point_closest(*p, body, Members::Faces(&[face]))?, point_closest(*p, body, Members::Edges(&seam))?)
        else {
            return Ok(false);
        };
        if to_face.distance < to_seam.distance - near {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The face beside the seam edge at `edges`' first point that was sewn from body `first` of the
/// stitch that made `body`; `None` where the stitch's history does not say.
fn seam_face(body: &Body, edges: &[Vec3], first: usize) -> Result<Option<usize>> {
    use crate::history::FaceOrigin;
    let Some(history) = body.history() else { return Ok(None) };
    let Some(&pick) = edges.first() else { return Ok(None) };
    let Some(&edge) = crate::blend_smlib::picked_edges(body, &[pick])?.0.first() else { return Ok(None) };
    let from_first = |f: usize| {
        history.faces.get(f).is_some_and(|h| {
            let mut operands = h.origins.iter().filter_map(|o| match o {
                FaceOrigin::Face { operand, .. } => Some(*operand),
                _ => None,
            });
            operands.next() == Some(first) && operands.all(|o| o == first)
        })
    };
    Ok(body.record().edges.get(edge).and_then(|e| e.uses.iter().map(|u| u.face as usize).find(|f| from_first(*f))))
}

/// A straight edge between two planar faces as the variable blend sees it: the body's record,
/// the frame at the edge, and its ends (start first).
struct EdgeSetup {
    rec: Faces,
    fr: EdgeFrame,
    edge: usize,
    v0: u32,
    v1: u32,
    p0: Vec3,
    p1: Vec3,
    d: Vec3,
    tol: f64,
}

impl EdgeSetup {
    /// The edge of `body` a pick at `at` takes, as the blend takes it.
    fn new(body: &Body, at: Vec3) -> Result<EdgeSetup> {
        let (picked, _) = crate::blend_smlib::picked_edges(body, &[at])?;
        let edge = *picked.first().ok_or_else(|| KernelError::Invalid(format!("no edge at {at}")))?;
        let rec = Faces::of(body)?;
        if !rec.straight(edge) {
            return Err(unsupported("only straight edges take a variable radius"));
        }
        let fr = edge_frame(&rec, edge)?;
        let [v0, v1] = rec.rec.edges.get(edge).ok_or_else(|| KernelError::Failed("edge not found".into()))?.vertices;
        let (p0, p1) = rec.ends(edge).ok_or_else(|| KernelError::Failed("edge not found".into()))?;
        let d = (p1 - p0).normalized().ok_or_else(|| KernelError::Failed("zero-length edge".into()))?;
        Ok(EdgeSetup { rec, fr, edge, v0, v1, p0, p1, d, tol: (body.size() * 1e-7).max(1e-9) })
    }

    /// How far a blend of radius `r` reaches into each face from the edge.
    fn back(&self, r: f64) -> f64 {
        r / (self.fr.phi / 2.0).det_tan()
    }

    /// Whether the band a blend of radius `r` takes from the faces at position `u` (strictly
    /// between the ends) stays inside both, clear of their other edges and holes.
    fn band_fits(&self, u: f64, r: f64) -> bool {
        let p = self.p0 + (self.p1 - self.p0) * u;
        let s = self.back(r);
        [(self.fr.i1, self.fr.t1), (self.fr.i2, self.fr.t2)].into_iter().all(|(i, t)| extension_fits(&self.rec, i, p, p + t * s, self.tol))
    }

    /// The largest radius up to `cap` whose band fits at position `u`.
    fn room(&self, u: f64, cap: f64) -> f64 {
        if self.band_fits(u, cap) {
            return cap;
        }
        let (mut lo, mut hi) = (0.0, cap);
        while hi - lo > self.tol {
            let mid = (lo + hi) / 2.0;
            if self.band_fits(u, mid) { lo = mid } else { hi = mid }
        }
        lo
    }

    /// The room at the end `v` (`out` pointing away from the edge there), as a radius: zero
    /// where a face closes to a point (its next side runs back along the edge), the reach of the
    /// sides along the faces where they are square to the edge, None where a side leans outward.
    fn end_room(&self, v: u32, out: Vec3) -> Option<f64> {
        let mut room = f64::INFINITY;
        for (i, t) in [(self.fr.i1, self.fr.t1), (self.fr.i2, self.fr.t2)] {
            let side = self
                .rec
                .uses(i)
                .map(|u| u.edge as usize)
                .find(|e| *e != self.edge && self.rec.rec.edges.get(*e).is_some_and(|x| x.vertices.contains(&v)))?;
            let [a, b] = self.rec.rec.edges.get(side)?.vertices;
            // The direction the side leaves `v` in.
            let dir = if a == v { self.rec.tangent(side, false)? } else { self.rec.tangent(side, true)? * -1.0 };
            let lean = dir.dot(out);
            if lean < -1e-9 {
                return Some(0.0);
            }
            if lean > 1e-9 || !self.rec.straight(side) {
                return None;
            }
            let other = if a == v { b } else { a };
            room = room.min((self.rec.point(other)? - self.rec.point(v)?).dot(t) * (self.fr.phi / 2.0).det_tan());
        }
        Some(room)
    }
}

/// The points of edge `e` from start to end: its ends for a line, else its curve divided until
/// each chord lies within `tol` of the curve at its middle (at most `MAX_POINTS`).
fn edge_points(rec: &Faces, e: usize, tol: f64) -> Option<Vec<Vec3>> {
    const MAX_POINTS: usize = 100_000;
    let (a, b) = rec.ends(e)?;
    if rec.straight(e) {
        return Some(vec![a, b]);
    }
    let edge = rec.rec.edges.get(e)?;
    let c = ExactCurve::read(edge.parameters()).ok()?;
    let [t0, t1] = edge.interval;
    // Start from 8 pieces (a closed or turning curve's chord says nothing of its middle).
    let mut out = vec![a];
    let mut stack: Vec<(f64, Vec3, f64, Vec3, usize)> = Vec::new();
    let pieces = 8;
    let at = |k: usize| t0 + (t1 - t0) * k as f64 / pieces as f64;
    for k in (0..pieces).rev() {
        stack.push((at(k), c.point(at(k))?, at(k + 1), c.point(at(k + 1))?, 0));
    }
    while let Some((ta, pa, tb, pb, depth)) = stack.pop() {
        let tm = (ta + tb) / 2.0;
        let pm = c.point(tm)?;
        if depth < 24 && pm.dist_to_segment(pa, pb) > tol {
            stack.push((tm, pm, tb, pb, depth + 1));
            stack.push((ta, pa, tm, pm, depth + 1));
            continue;
        }
        out.push(pb);
        if out.len() > MAX_POINTS {
            return None;
        }
    }
    Some(out)
}

/// An extended corner edge must stay in the trimmed planar face `f`, not just its infinite
/// plane: the segment from `p` (on its boundary) to `q` crosses or touches no boundary after
/// `p`, holes included, and `q` is inside. Curved boundaries are divided more finely than the
/// clearance.
fn extension_fits(rec: &Faces, f: usize, p: Vec3, q: Vec3, tol: f64) -> bool {
    let tol = tol.max(4e-6);
    let (Some(x), Some(n)) = ((q - p).normalized(), rec.plane_normal(f)) else { return false };
    let y = n.cross(x);
    let len = p.dist(q);
    if !len.is_finite() || len <= tol {
        return false;
    }
    let mut inside = false;
    for u in rec.uses(f) {
        let Some(points) = edge_points(rec, u.edge as usize, tol * 0.25) else { return false };
        if points.len() < 2 {
            return false;
        }
        for pair in points.windows(2) {
            let [a, b] = pair else { return false };
            let a = *a - p;
            let b = *b - p;
            let (ax, ay, bx, by) = (a.dot(x), a.dot(y), b.dot(x), b.dot(y));
            if ![ax, ay, bx, by].iter().all(|v| v.is_finite()) {
                return false;
            }
            // Contact/overlap with the extension, except its original endpoint.
            if (ay.abs() <= tol && by.abs() <= tol && ax.max(bx) > tol && ax.min(bx) <= len + tol)
                || [(ax, ay), (bx, by)].iter().any(|(u, v)| *u > tol && *u <= len + tol && v.abs() <= tol)
            {
                return false;
            }
            // Points within the clearance of the ray count as on it, so a shared endpoint
            // contributes one crossing.
            let ay = if ay.abs() <= tol { 0.0 } else { ay };
            let by = if by.abs() <= tol { 0.0 } else { by };
            if (ay > 0.0) != (by > 0.0) {
                let hit = ax - ay * (bx - ax) / (by - ay);
                if hit > tol && hit <= len + tol {
                    return false;
                }
                // Even-odd containment of q over all loops (outer boundary and holes).
                if hit > len {
                    inside = !inside;
                }
            }
        }
    }
    inside
}

/// How much of the room along an edge a taper takes: its band stays within this fraction of each
/// face's width, so the faces keep a strip beside the round, narrowing to nothing only where a
/// face closes to a point.
const TAPER_SHARE: f64 = 0.9;
/// Spans of the cubic radius spline a taper builds.
const TAPER_SPANS: usize = 8;

pub use solidcraft_kernel_api::op_values::Taper;

/// The radius spline that tapers `radius` on the straight edge at `edge_at` to the room along
/// it: `radius` where that fits, following the room down where it doesn't, to zero at an end
/// where a face closes to a point. Its control radii are the target min(radius, share × room)
/// at their Greville positions (Schoenberg's variation-diminishing spline), which stays under the
/// target wherever the room is concave along the edge (a convex face); the blend checks the rest.
pub fn taper(body: &Body, edge_at: Vec3, radius: f64) -> Result<Taper> {
    body.require_brep("fillet")?;
    if !(radius.is_finite() && radius > 1e-6 && radius < 1e6) {
        return Err(KernelError::Invalid("fillet radii must be positive".into()));
    }
    guard("taper", || {
        let s = EdgeSetup::new(body, edge_at)?;
        let leans = || unsupported("a taper needs each end of the edge square to it or closing to a point");
        let room0 = s.end_room(s.v0, s.d * -1.0).ok_or_else(leans)?;
        let room1 = s.end_room(s.v1, s.d).ok_or_else(leans)?;
        if room0 == 0.0 && room1 == 0.0 {
            return Err(too_large("the faces close to a point at both ends of the edge"));
        }
        let mut knots = vec![0.0; 4];
        knots.extend((1..TAPER_SPANS).map(|k| k as f64 / TAPER_SPANS as f64));
        knots.extend([1.0; 4]);
        let mut law = RadiusSpline { degree: 3, knots, radii: vec![0.0; TAPER_SPANS + 3] };
        let g = law.greville();
        let last = g.len() - 1;
        law.radii = g
            .iter()
            .enumerate()
            .map(|(j, u)| match j {
                0 => (TAPER_SHARE * room0).min(radius),
                j if j == last => (TAPER_SHARE * room1).min(radius),
                _ => TAPER_SHARE * s.room(*u, radius / TAPER_SHARE),
            })
            .collect();
        if law.radii.iter().take(last).skip(1).any(|r| *r <= 1e-6) {
            return Err(too_large("the room for the blend runs out inside the edge"));
        }
        law.check()?;
        Ok(Taper { start: s.p0, spline: law })
    })
}

/// A constant fillet of `edges` at `radius`; where that is too large, each edge it doesn't fit
/// on alone gets a [`taper`], and the rest the constant radius. The result and the taper of each
/// edge (in `edges`' order; None where the radius is constant).
pub fn fillet_tapered(body: &Body, edges: &[Vec3], radius: f64) -> Result<(Body, Vec<Option<Taper>>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_tapered");
    let why = match crate::fillet(body, edges, radius) {
        Err(KernelError::TooLarge(why)) => why,
        other => return other.map(|b| (b, vec![None; edges.len()])),
    };
    let mut tapers = vec![None; edges.len()];
    let mut constant = Vec::new();
    for (p, slot) in edges.iter().zip(tapers.iter_mut()) {
        match crate::fillet(body, &[*p], radius) {
            Ok(_) => constant.push(*p),
            Err(KernelError::TooLarge(_)) => *slot = Some(taper(body, *p, radius)?),
            Err(e) => return Err(e),
        }
    }
    // Each edge fits alone but not together: nothing to taper.
    if tapers.iter().all(Option::is_none) {
        return Err(KernelError::TooLarge(why));
    }
    // Each step's result carries its history over `[body]`.
    let counts = crate::record::counts(&[body]);
    let mut cur = crate::boolean_record::operand(body, 0, &counts);
    for (p, t) in edges.iter().zip(&tapers) {
        if let Some(t) = t {
            cur = crate::record::after(fillet_variable_spline(&cur, *p, t.start, &t.spline)?, &cur, &counts);
        }
    }
    if !constant.is_empty() {
        cur = crate::record::after(crate::fillet(&cur, &constant, radius)?, &cur, &counts);
    }
    Ok((cur, tapers))
}

/// Chord-length fillet: each edge rounded so that the blend is `chord` wide across, from contact
/// to contact at every station (SMLib's constant-chord round), its radius following the face
/// angle along the edge. The chord round of a single concave edge whose contact line runs off
/// the flat face it rolls on is built by carrying that face on ([`crate::blend::or_carried_on`]).
pub fn fillet_chord(body: &Body, edges: &[Vec3], chord: f64) -> Result<Body> {
    fillet_chord_removing(body, edges, chord).map(|(b, _)| b)
}

/// [`fillet_chord`], with the picks whose edges a larger, overflowing round removed whole.
pub fn fillet_chord_removing(body: &Body, edges: &[Vec3], chord: f64) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_chord");
    let checked = || crate::checks::fillet_chord(edges, chord);
    body.require_brep("fillet")?;
    checked()?;
    crate::blend::or_hole_named(body, edges, ("fillet", chord), |body| {
        crate::blend::then_at_end_rims(|| {
            let mut gone = Vec::new();
            let plain = crate::blend_smlib::fillet_chord_removing(body, edges, chord).map(|(b, dropped)| {
                gone = dropped;
                b
            });
            let b = crate::blend::or_carried_on(plain, body, edges, chord, |carried| crate::blend_smlib::fillet_chord(carried, edges, chord))?;
            Ok((b, gone))
        })
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::{box_solid, measure};
    use cad_geom::det::DetMath;

    /// The number of edge uses of each face of `b`, and its vertex points.
    fn faces_and_vertices(b: &Body) -> (Vec<usize>, Vec<Vec3>) {
        let rec = crate::native::brep_record(b).unwrap();
        let sides = rec
            .faces
            .iter()
            .map(|f| {
                f.loops
                    .iter()
                    .map(|l| match l {
                        solidcore_record::brep::Loop::Edges { edges } => edges.len(),
                        solidcore_record::brep::Loop::Vertex { .. } => 0,
                    })
                    .sum()
            })
            .collect();
        (sides, rec.vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect())
    }

    #[test]
    fn variable_chamfer_keeps_the_requested_planar_setbacks() {
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start, end) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0), Vec3::new(10.0, 20.0, 30.0));
        let check = |flip, start, profile: &[_]| {
            let options = VariableChamferOptions { flip, smooth: true, ..Default::default() };
            let result = chamfer_variable_two_distances(&body, at, start, profile, &options).unwrap();
            // Integrate the triangular sections: A(t) = (2 + 4t)(1 + 2t)/2.
            assert!((measure(&result).unwrap().volume - (6000.0 - 260.0 / 3.0)).abs() < 1e-5);
            assert_eq!(result.face_count(), 7);
            let feet = if flip {
                [[9.0, 0.0, 30.0], [10.0, 0.0, 28.0], [7.0, 20.0, 30.0], [10.0, 20.0, 24.0]]
            } else {
                [[8.0, 0.0, 30.0], [10.0, 0.0, 29.0], [4.0, 20.0, 30.0], [10.0, 20.0, 27.0]]
            };
            for foot in feet {
                assert!(result.record().vertices.iter().any(|v| Vec3::from(v.point).dist(Vec3::from(foot)) < 1e-6), "missing rail endpoint {foot:?}");
            }
        };
        check(false, start, &[(0.0, 2.0, 1.0), (1.0, 6.0, 3.0)]);
        check(true, end, &[(0.0, 6.0, 3.0), (1.0, 2.0, 1.0)]);
    }

    #[test]
    fn variable_chamfer_allows_a_distant_through_hole() {
        let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let hole = crate::cylinder(Vec3::new(3.0, 10.0, -1.0), Vec3::Z, 2.0, 32.0).unwrap();
        let body = crate::boolean(&block, &hole, crate::BoolOp::Cut).unwrap().unwrap();
        let at = Vec3::new(10.0, 10.0, 30.0);
        let start = Vec3::new(10.0, 0.0, 30.0);
        let initial = 6000.0 - 120.0 * std::f64::consts::PI;

        for (profile, removed) in [(vec![(0.0, 1.0, 1.0), (1.0, 1.0, 1.0)], 10.0), (vec![(0.0, 2.0, 1.0), (1.0, 6.0, 3.0)], 260.0 / 3.0)] {
            let result = chamfer_variable_two_distances(&body, at, start, &profile, &VariableChamferOptions::default())
                .unwrap_or_else(|error| panic!("profile {profile:?}: {error}"));
            let volume = measure(&result).unwrap().volume;
            assert!((volume - (initial - removed)).abs() < 0.01, "measured {volume}; expected {}", initial - removed);
        }
    }

    #[test]
    fn variable_chamfer_refuses_a_curved_face_crossed_by_the_extended_plane() {
        let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 30.0)).unwrap();
        let dome = crate::sphere(Vec3::new(12.0, 10.0, 30.0), 5.0).unwrap();
        let body = crate::boolean(&block, &dome, crate::BoolOp::Union).unwrap().unwrap();
        let error = chamfer_variable_two_distances(
            &body,
            Vec3::new(20.0, 10.0, 30.0),
            Vec3::new(20.0, 0.0, 30.0),
            &[(0.0, 2.0, 2.0), (1.0, 2.0, 2.0)],
            &VariableChamferOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(error, KernelError::Invalid(ref reason) if reason.contains("curved face intersects the extended chamfer cut")), "{error}");
    }

    #[test]
    fn variable_chamfer_keeps_peak_and_valley_stations() {
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let at = Vec3::new(10.0, 10.0, 30.0);
        let start = Vec3::new(10.0, 0.0, 30.0);
        for (end, middle) in [(1.0, 3.0), (3.0, 1.0)] {
            let profile = [(0.0, end, end), (0.25, middle, middle), (1.0, end, end)];
            let result = chamfer_variable_two_distances(&body, at, start, &profile, &Default::default()).unwrap();
            let removed = 20.0 * (end * end + end * middle + middle * middle) / 6.0;
            assert!((measure(&result).unwrap().volume - (6000.0 - removed)).abs() < 1e-5);
            assert_eq!(result.face_count(), 8);
            for foot in [[10.0 - middle, 5.0, 30.0], [10.0, 5.0, 30.0 - middle]] {
                assert!(result.record().vertices.iter().any(|v| Vec3::from(v.point).dist(Vec3::from(foot)) < 1e-6), "missing rail station {foot:?}");
            }
        }
    }

    #[test]
    fn variable_chamfer_smooths_a_six_millimetre_midpoint() {
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let result =
            chamfer_variable_points(&body, Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0), &[(0.0, 1.0), (0.5, 6.0), (1.0, 1.0)], true)
                .unwrap();
        // On each half, the setback is 1 + 5(x + x² − x³), from end to middle.
        // Integrate half its square along the 20 mm edge.
        let volume = measure(&result).unwrap().volume;
        assert!((volume - (6000.0 - 3760.0 / 21.0)).abs() < 0.01, "measured {volume}");
        assert_eq!(result.face_count(), 7);
    }

    #[test]
    fn variable_chamfer_keeps_independent_side_distances() {
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0));
        let profile = [(0.0, 1.0, 1.0), (0.25, 7.0, 1.0), (0.5, 3.0, 1.0), (0.75, 8.0, 1.0), (1.0, 1.0, 1.0)];
        for (smooth, removed, faces) in [(false, 47.5, 10), (true, 47.5 + 130.0 / 48.0, 7)] {
            let options = VariableChamferOptions { smooth, ..Default::default() };
            let part = chamfer_variable_two_distances(&body, at, start, &profile, &options).unwrap();
            let volume = measure(&part).unwrap().volume;
            assert!((volume - (6000.0 - removed)).abs() < 0.01, "smooth={smooth}: measured {volume}");
            assert_eq!(part.face_count(), faces);
        }
        let part = chamfer_variable_two_distances(&body, at, start, &[(0.0, 2.0, 1.0), (1.0, 6.0, 2.0)], &Default::default()).unwrap();
        let volume = measure(&part).unwrap().volume;
        // The triangular sections have area (2 + 4t)(1 + t)/2 on a 20 mm edge.
        assert!((volume - (6000.0 - 190.0 / 3.0)).abs() < 0.01, "measured {volume}");
        assert_eq!(part.face_count(), 7);
    }

    #[test]
    fn variable_chamfer_smooths_a_deep_valley_between_unequal_sides() {
        let body = box_solid(Vec3::ZERO, Vec3::new(30.0, 40.0, 30.0)).unwrap();
        let options = VariableChamferOptions { smooth: true, ..Default::default() };
        // Integrate half the product of the two cubic setbacks along the 40 mm edge.
        for (middle, peak, removed) in [
            (15.0, 18.0, 546_271.0 / 504.0),
            (12.0, 1.0, 130_195.0 / 336.0),
            (12.0, 2.0, 427_807.0 / 1008.0),
            (12.0, 14.0, 1_700_315.0 / 2016.0),
            (12.0, 15.0, 253_537.0 / 288.0),
        ] {
            let profile = [(0.0, 3.0, 10.0), (0.5, middle, 1.0), (0.75, 7.0, peak), (1.0, 1.0, 1.0)];
            let part = chamfer_variable_two_distances(&body, Vec3::new(30.0, 20.0, 30.0), Vec3::new(30.0, 0.0, 30.0), &profile, &options)
                .unwrap_or_else(|error| panic!("setbacks {middle}, {peak}: {error}"));
            let volume = measure(&part).unwrap().volume;
            assert!((volume - (36_000.0 - removed)).abs() < 0.01, "setbacks {middle}, {peak}: measured {volume}");
            assert_eq!(part.face_count(), 7);
        }
    }

    #[test]
    fn variable_chamfer_refuses_oversized_cuts_and_partial_extents() {
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0));
        let refused = |profile: &[_], options: &_| {
            assert!(matches!(
                chamfer_variable_two_distances(&body, at, start, profile, options),
                Err(KernelError::Invalid(reason)) if reason.starts_with("variable chamfer not supported:")
            ));
        };
        refused(&[(0.0, 2.0, 1.0), (1.0, 6.0, 3.0)], &VariableChamferOptions { end_offset: 2.0, ..Default::default() });
        refused(&[(0.0, 2.0, 1.0), (1.0, 6.0, 3.0)], &VariableChamferOptions { transition_length: Some(1.0), ..Default::default() });
        refused(&[(0.0, 0.0, 0.0), (1.0, 6.0, 3.0)], &Default::default());
        assert!(matches!(
            chamfer_variable_two_distances(&body, at, start, &[(0.0, 2.0, 1.0), (1.0, 12.0, 6.0)], &Default::default()),
            Err(KernelError::TooLarge(reason)) if reason.contains("0.833")
        ));
    }

    #[test]
    fn variable_chamfer_checks_clearance_at_its_own_stations() {
        let tapered = prism(&[(0.0, 0.0), (2.0, 0.0), (10.0, 20.0), (0.0, 20.0)], 20.0);
        let (at, start) = (Vec3::new(0.0, 10.0, 20.0), Vec3::new(0.0, 0.0, 20.0));
        chamfer_variable_points(&tapered, at, start, &[(0.0, 1.0), (0.5, 3.0), (1.0, 7.0)], false).unwrap();

        let concave = prism(&[(0.0, 0.0), (4.0, 0.0), (4.0, 6.0), (-2.0, 6.0), (-2.0, 4.0), (0.0, 2.0)], 10.0);
        let at = Vec3::new(0.0, 0.0, 5.0);
        let options = VariableChamferOptions { flip: true, ..Default::default() };
        let Err(error) = chamfer_variable_two_distances(&concave, at, Vec3::ZERO, &[(0.0, 0.25, 1.0), (1.0, 1.0, 1.0)], &options) else {
            panic!("the cutter must not reach the opposite concave boundary");
        };
        assert!(matches!(&error, KernelError::TooLarge(reason) if reason.contains("(-2,")), "{error}");
        chamfer_variable_points(&concave, at, Vec3::ZERO, &[(0.0, 1.0), (1.0, 1.0)], false).unwrap();
    }

    #[test]
    fn variable_chamfer_crosses_caps_without_extrapolating_setbacks() {
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0));
        for middle in [2.0, 3.0] {
            let profile = [(0.0, 1.0, 1.0), (0.00001, 3.0, middle), (1.0, 1.0, 1.0)];
            chamfer_variable_two_distances(&body, at, start, &profile, &Default::default()).unwrap();
        }
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    /// Inserting a knot keeps the curve and adds one control radius; removing a control radius
    /// takes out one inner knot and keeps the ends.
    #[test]
    fn radius_spline_knot_insertion_and_removal() {
        let law =
            RadiusSpline { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.6, 1.0, 1.0, 1.0, 1.0], radii: vec![2.0, 5.0, 1.5, 4.0, 1.0, 3.0] };
        for u in [0.1, 0.25 + 1e-3, 0.4, 0.9] {
            let more = law.insert(u).unwrap();
            assert_eq!((more.radii.len(), more.knots.len()), (7, 11));
            assert!(more.check().is_ok());
            let worst = (0..=400).map(|i| f64::from(i) / 400.0).map(|t| (more.eval(t) - law.eval(t)).abs()).fold(0.0, f64::max);
            assert!(worst < 1e-12, "insert {u}: off by {worst}");
            // Removing the control radius just added drops a knot again.
            let j = more.greville().iter().enumerate().min_by(|a, b| (a.1 - u).abs().total_cmp(&(b.1 - u).abs())).unwrap().0;
            let less = more.remove(j).unwrap();
            assert_eq!((less.radii.len(), less.knots.len()), (6, 10));
            assert!(less.check().is_ok());
        }
        // Not at an end, on a knot, or outside.
        assert!(law.insert(0.0).is_none() && law.insert(0.6).is_none() && law.insert(1.2).is_none());
        // Ends stay, and a single cubic span has no inner knot to give up.
        assert!(law.remove(0).is_none() && law.remove(5).is_none());
        let bare = RadiusSpline { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], radii: vec![2.0, 3.0, 3.0, 2.0] };
        assert!(bare.remove(1).is_none());
        let less = law.remove(2).unwrap();
        assert_eq!((less.eval(0.0), less.eval(1.0)), (2.0, 3.0));
    }

    /// The material a variable fillet removes from a right-angled edge, radius running r0 → r1:
    /// its balls' union (`removed_by_balls`; the balls' great circles, (1 − π/4) L (r0² + r0 r1 +
    /// r1²) / 3, take more), to 1e-4 of itself.
    #[test]
    fn variable_radius_on_a_box_edge() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        // The edge along y at x = 10, z = 30; radius 2 at y = 0, 5 at y = 20.
        let f = fillet_variable(&b, Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0), 2.0, 5.0).unwrap();
        let removed = removed_by_balls(20.0, &|u| 2.0 + 3.0 * u, &open, &[]);
        let v = measure(&f).unwrap().volume;
        assert!(rel(6000.0 - v, removed) < 1e-4, "{} removed vs {removed}", 6000.0 - v);
        // Started from the other end: the same solid.
        let h = fillet_variable(&b, Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 20.0, 30.0), 5.0, 2.0).unwrap();
        assert!(rel(measure(&h).unwrap().volume, v) < 1e-9);
        // Equal radii give the constant fillet.
        let g = fillet_variable(&b, Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0), 3.0, 3.0).unwrap();
        let k = crate::fillet(&b, &[Vec3::new(10.0, 10.0, 30.0)], 3.0).unwrap();
        assert!(rel(measure(&g).unwrap().volume, measure(&k).unwrap().volume) < 1e-6);
        // Wider than the faces: past r = 10 the contact on the top leaves it across its far edge
        // x = 0 (past r = 30 the one on the side across its bottom), cliffs. The round is built as
        // if the faces went on, and what it removes is cut from the box: the balls' union inside
        // the box's section, 10 along the top and 30 down the side (the great circles' would take
        // 2453.81, near twice as much).
        let w = fillet_variable(&b, Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0), 2.0, 50.0).unwrap();
        let removed_w = removed_by_balls(20.0, &|u| 2.0 + 48.0 * u, &slab, &[20.0 * 8.0 / 48.0, 20.0 * 28.0 / 48.0]);
        let vw = measure(&w).unwrap().volume;
        assert!(rel(6000.0 - vw, removed_w) < 1e-4, "{} removed vs {removed_w}", 6000.0 - vw);
    }

    /// A radius through a middle point, straight pieces 2 → 4 → 2: a corner in the law, where the
    /// two sides' rounds cross and each ends where they do; the balls' union takes 39.541034
    /// (the halves' great circles would take 40.0590).
    #[test]
    fn variable_radius_with_a_corner_through_a_middle_point() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0));
        let f = fillet_variable_points(&b, at, start, &[(0.0, 2.0), (0.5, 4.0), (1.0, 2.0)], false).unwrap();
        let removed = removed_by_balls(20.0, &|u| 4.0 - 4.0 * (u - 0.5).abs(), &open, &[10.0]);
        assert!((removed - 39.541034).abs() < 1e-5, "{removed}");
        let v = measure(&f).unwrap().volume;
        assert!(rel(6000.0 - v, removed) < 1e-4, "{} removed vs {removed}", 6000.0 - v);
        assert_eq!(f.unmeshed_faces(), 0);
        // At (10-d, y, 30-d) the rolling-ball envelope meets the diagonal when the least
        // (y-s)^2 + 2(d-r(s))^2 - r(s)^2 over both linear flanks is zero. Sample each
        // side and their intersection. The great-circle section would be 1.17157 at y=10.
        for (y, d) in [(5.0, 0.871530), (10.0, 1.162041), (15.0, 0.871530)] {
            for (offset, class) in [(-0.003, crate::PointClass::Outside), (0.003, crate::PointClass::Inside)] {
                let inset = d + offset;
                assert_eq!(f.classify_point(Vec3::new(10.0 - inset, y, 30.0 - inset)).unwrap(), class);
            }
        }
    }

    /// The issue #29712 commands: a 1 → 2 → 1 mm round must fit the notched Ø40 rim.
    #[test]
    fn variable_radius_on_a_notched_cylinder_rim() {
        use crate::{BoolOp, boolean, cylinder};

        let cylinder = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 20.0, 60.0).unwrap();
        let notch = box_solid(Vec3::new(-2.4, 17.6, 40.0), Vec3::new(2.4, 22.4, 60.0)).unwrap();
        let body = boolean(&cylinder, &notch, BoolOp::Cut).unwrap().unwrap();
        let at = Vec3::new(0.0, -20.0, 60.0);
        let start = Vec3::new(2.4, 19.8555, 60.0);
        // Only the circular rim is selected; the notch's three top edges stay sharp.
        // Both constant limiting radii fit, as does the monotone law in the report.
        for radius in [1.0, 2.0] {
            crate::fillet(&body, &[at], radius).unwrap();
        }
        let monotone = fillet_variable(&body, at, start, 1.0, 2.0).unwrap();
        let cornered = fillet_variable_points(&body, at, start, &[(0.0, 1.0), (0.5, 2.0), (1.0, 1.0)], false).unwrap();
        // The notch takes from the disc, over |x| <= a, the strip between y = y0 and the circle:
        // cap = a sqrt(R² - a²) + R² asin(a / R) - 2 a y0, over a depth of 20. A round of radius
        // at most 2 removes material only in the top ring 18 <= rho <= 20, 58 <= z <= 60.
        let a = 2.4_f64;
        let cap = a * (400.0 - a * a).sqrt() + 400.0 * (a / 20.0).det_asin() - 2.0 * a * 17.6;
        let original = std::f64::consts::PI * 400.0 * 60.0 - 20.0 * cap;
        let ring = std::f64::consts::PI * (400.0 - 324.0) * 2.0;
        for rounded in [monotone, cornered] {
            let volume = measure(&rounded).unwrap().volume;
            assert!(volume > original - ring && volume < original, "{volume}");
            assert_eq!(rounded.unmeshed_faces(), 0);
        }
    }

    /// A radius through a middle point, smooth: the removed volume is the balls' union.
    #[test]
    fn variable_radius_through_a_middle_point() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0));
        let pts = [(0.0, 2.0), (0.5, 4.0), (1.0, 2.0)];
        let s = fillet_variable_points(&b, at, start, &pts, true).unwrap();
        let law = RadiusSpline::through(&pts, true);
        assert!((law.eval(0.5) - 4.0).abs() < 1e-12 && (law.eval(0.0) - 2.0).abs() < 1e-12);
        let removed = removed(&law, 20.0);
        let v = measure(&s).unwrap().volume;
        assert!(rel(6000.0 - v, removed) < 1e-4, "{} removed vs {removed}", 6000.0 - v);
        // Unsorted, from the other end: the same.
        let r = fillet_variable_points(&b, at, Vec3::new(10.0, 20.0, 30.0), &[(1.0, 2.0), (0.0, 2.0), (0.5, 4.0)], true).unwrap();
        assert!(rel(measure(&r).unwrap().volume, v) < 1e-9);
        // A middle radius too big for the faces, missing ends, bad positions: refused.
        assert!(fillet_variable_points(&b, at, start, &[(0.0, 2.0), (0.5, 40.0), (1.0, 2.0)], false).is_err());
        assert!(fillet_variable_points(&b, at, start, &[(0.0, 2.0), (0.5, 4.0)], false).is_err());
        assert!(fillet_variable_points(&b, at, start, &[(0.0, 2.0), (f64::NAN, 4.0), (1.0, 2.0)], false).is_err());
        assert!(fillet_variable_points(&b, at, start, &[(0.0, 2.0), (1.0, -1.0)], false).is_err());
    }

    /// The radius running down to zero at one end: the blend closes to the corner, a three-sided
    /// face, and the end face there is untouched. Removed: the balls' union (a cone to its apex
    /// when linear, 22.594877; the great circles' (1 − π/4) L r0² / 3 would take 22.8945).
    #[test]
    fn variable_radius_down_to_zero_at_one_end() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start, end) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0), Vec3::new(10.0, 20.0, 30.0));
        let cone = removed_by_balls(20.0, &|u| 4.0 - 4.0 * u, &open, &[]);
        assert!((cone - 22.594877).abs() < 1e-5, "{cone}");
        for (r0, r1) in [(4.0, 0.0), (0.0, 4.0)] {
            let f = fillet_variable(&b, at, start, r0, r1).unwrap();
            let v = measure(&f).unwrap().volume;
            assert!(rel(6000.0 - v, cone) < 1e-4, "{r0} → {r1}: {} removed vs {cone}", 6000.0 - v);
            assert_eq!(f.unmeshed_faces(), 0);
            let (faces, vertices) = faces_and_vertices(&f);
            assert_eq!(faces.len(), 7);
            // The blend is three-sided; the closed end's corner is still a box corner.
            assert!(faces.contains(&3));
            let corner = if r1 == 0.0 { end } else { start };
            assert!(vertices.iter().any(|x| x.dist(corner) < 1e-9));
        }
        // Through a middle point, smooth, closing at the far end.
        let pts = [(0.0, 3.0), (0.5, 4.0), (1.0, 0.0)];
        let s = fillet_variable_points(&b, at, start, &pts, true).unwrap();
        let law = RadiusSpline::through(&pts, true);
        let removed = removed(&law, 20.0);
        let v = measure(&s).unwrap().volume;
        assert!(rel(6000.0 - v, removed) < 1e-4, "{} removed vs {removed}", 6000.0 - v);
        // Zero at both ends, zero in the middle, a smooth radius dipping below zero, or a radius
        // too small to build: refused.
        assert!(fillet_variable(&b, at, start, 0.0, 0.0).is_err());
        assert!(fillet_variable_points(&b, at, start, &[(0.0, 2.0), (0.5, 0.0), (1.0, 2.0)], false).is_err());
        let dip = [(0.0, 0.0), (0.2, 0.1), (0.4, 6.0), (1.0, 6.0)];
        assert!((1..200).any(|i| RadiusSpline::through(&dip, true).eval(i as f64 / 200.0) <= 1e-6));
        assert!(fillet_variable_points(&b, at, start, &dip, true).is_err());
        assert!(fillet_variable(&b, at, start, 4.0, 1e-9).is_err());
    }

    /// A prism of the polygon `pts` (in xy) from z = `z0` to `z1`.
    fn prism_between(pts: &[(f64, f64)], z0: f64, z1: f64) -> Body {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let outer = Loop2::polygon(&pts.iter().map(|(x, y)| Vec2::new(*x, *y)).collect::<Vec<_>>());
        crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], z0, z1).unwrap().pop().unwrap()
    }

    /// A prism of the polygon `pts` (in xy) from z = 0 to `h`.
    fn prism(pts: &[(f64, f64)], h: f64) -> Body {
        prism_between(pts, 0.0, h)
    }

    /// A plate 15 high whose top narrows from 20 to 2 mm along 40 mm (the trapezoid (0, 0),
    /// (40, 0), (40, 2), (0, 20)), against a wall standing behind its slanted side from z = -15
    /// to 30: the plate's top and bottom end on the wall in concave edges, so a blend of its
    /// front edges can't run past them (no cliff to cut over). 6600 + 20 · 38 · 45.
    fn ledge() -> Body {
        let plate = prism(&[(0.0, 0.0), (40.0, 0.0), (40.0, 2.0), (0.0, 20.0)], 15.0);
        let wall = prism_between(&[(40.0, 2.0), (0.0, 20.0), (0.0, 30.0), (40.0, 30.0)], -15.0, 30.0);
        crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap()
    }

    /// Simpson's rule for `f` on [a, b] in `n` (even) panels.
    fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> f64 {
        let h = (b - a) / n as f64;
        (0..=n)
            .map(|i| {
                f(a + i as f64 * h)
                    * if i == 0 || i == n {
                        1.0
                    } else if i % 2 == 1 {
                        4.0
                    } else {
                        2.0
                    }
            })
            .sum::<f64>()
            * h
            / 3.0
    }

    /// The material a variable round removes from a right-angled edge of length `len`: what no
    /// ball reaches, the round being the union of its balls (their envelope; each ball touches it
    /// along the circle square to the line of centres, not its great circle, as the radius
    /// varies). The ball at s along the edge has radius `law(s / len)` (the law going on past the
    /// ends along its end slopes) and its centre that far from both faces. In each plane square
    /// to the edge at x, the ray from the edge at angle θ from the first face meets the union
    /// first at the least entry over the balls, and the corner up to there is taken, as far as
    /// `room(x, θ)` (the body's section along the ray; ∞ where it does not end): ∫ ρ²/2 dθ,
    /// integrated over x, both by Simpson's rule, split at `kinks` (where the law turns).
    pub(crate) fn removed_by_balls(len: f64, law: &dyn Fn(f64) -> f64, room: &dyn Fn(f64, f64) -> f64, kinks: &[f64]) -> f64 {
        let h = 1e-7;
        let (k0, k1) = ((law(h) - law(0.0)) / (h * len), (law(1.0) - law(1.0 - h)) / (h * len));
        let r = |s: f64| {
            if s < 0.0 {
                law(0.0) + k0 * s
            } else if s > len {
                law(1.0) + k1 * (s - len)
            } else {
                law(s / len)
            }
        };
        let big = (0..=1000).map(|i| law(i as f64 / 1000.0)).fold(0.0f64, f64::max);
        let entry = |x: f64, c: f64, sn: f64, s: f64| {
            let rr = r(s);
            let p = rr * (c + sn);
            let disc = p * p - (x - s) * (x - s) - rr * rr;
            if rr > 0.0 && disc >= 0.0 { p - disc.sqrt() } else { f64::INFINITY }
        };
        let rho = |x: f64, t: f64| {
            let (c, sn) = (t.det_cos(), t.det_sin());
            let (lo, hi, scan) = (x - 1.5 * big, x + 1.5 * big, 400);
            let step = (hi - lo) / scan as f64;
            let (mut best, mut at) = (f64::INFINITY, x);
            for i in 0..=scan {
                let s = lo + i as f64 * step;
                let e = entry(x, c, sn, s);
                if e < best {
                    (best, at) = (e, s);
                }
            }
            let (mut a, mut b, g) = (at - step, at + step, (5f64.sqrt() - 1.0) / 2.0);
            for _ in 0..80 {
                let (m1, m2) = (b - g * (b - a), a + g * (b - a));
                if entry(x, c, sn, m1) < entry(x, c, sn, m2) {
                    b = m2;
                } else {
                    a = m1;
                }
            }
            best.min(entry(x, c, sn, 0.5 * (a + b)))
        };
        // The rays meet the union tangentially at the faces (ρ goes as the root of the angle
        // there): θ = π/4 (1 − cos(π q)) makes the integrand smooth in q.
        let area = |x: f64| {
            let q = std::f64::consts::PI;
            simpson(
                |u: f64| {
                    let t = q / 4.0 * (1.0 - (q * u).det_cos());
                    let p = rho(x, t).min(room(x, t));
                    let p = if p.is_finite() { p } else { 0.0 };
                    0.5 * p * p * q * q / 4.0 * (q * u).det_sin()
                },
                0.0,
                1.0,
                128,
            )
        };
        let mut ends = vec![0.0];
        ends.extend(kinks.iter().copied().filter(|k| *k > 0.0 && *k < len));
        ends.push(len);
        ends.windows(2).map(|w| simpson(area, w[0], w[1], 2 * ((64.0 * (w[1] - w[0]) / len).ceil() as usize).max(1))).sum()
    }

    /// No end to the body's section: the faces go on past the round.
    fn open(_x: f64, _t: f64) -> f64 {
        f64::INFINITY
    }

    /// The 10 x 20 x 30 box's section about its edge x = 10, z = 30: 10 along the top, 30 down
    /// the side.
    fn slab(_x: f64, t: f64) -> f64 {
        (10.0 / t.det_cos().max(1e-300)).min(30.0 / t.det_sin().max(1e-300))
    }

    /// The material a right-angled blend with the radius `law` removes along an edge of length L
    /// where the faces go on past it: the union of its balls.
    fn removed(law: &RadiusSpline, len: f64) -> f64 {
        removed_by_balls(len, &|u| law.eval(u), &open, &[])
    }

    /// The volume of a fine tessellation: at a blend closed to a point `measure` takes a
    /// coarser mesh of the blend, a few mm³ off on these parts.
    fn fine_volume(b: &Body) -> f64 {
        b.mesh(&crate::MeshTolerance::chord(5e-4)).unwrap().measure().volume
    }

    /// A taper on the top front edge of a wedge, whose top face narrows to a point, and of a
    /// plate against a wall, whose top face narrows to 2 mm: the radius asked for where it fits,
    /// below 0.9 of the room everywhere, down to zero at the wedge's tip and to 1.8 mm at the
    /// plate's narrow end; the volume integrates the spline. On the free-standing wedge R16 runs
    /// over the top's far edge and the front's bottom edge (cliffs), so it is built as if those
    /// faces went on and cut from the wedge (the blend-overflow decision, 237f0ae74), and a
    /// tapered fillet keeps it; against the wall the plate's R3 has no room at the narrow end
    /// and tapers.
    #[test]
    fn taper_follows_the_room_along_the_edge() {
        let (at, start) = (Vec3::new(20.0, 0.0, 15.0), Vec3::new(0.0, 0.0, 15.0));
        let plate = ledge();
        let full = 6600.0 + 20.0 * 38.0 * 45.0;
        assert!(matches!(crate::fillet(&plate, &[at], 3.0), Err(KernelError::TooLarge(_))));
        let (f, tapers) = fillet_tapered(&plate, &[at], 3.0).unwrap();
        let t = tapers.into_iter().flatten().next().unwrap();
        let law = if t.start.dist(start) < 1e-9 { t.spline } else { t.spline.reversed() };
        assert!((law.eval(0.0) - 3.0).abs() < 1e-9 && (law.eval(1.0) - 1.8).abs() < 1e-9);
        let v = fine_volume(&f);
        assert!(rel(v, full - removed(&law, 40.0)) < 1e-4, "{v} vs {}", full - removed(&law, 40.0));
        // A radius that fits stays constant.
        let (g, tapers) = fillet_tapered(&plate, &[at], 1.0).unwrap();
        assert_eq!(tapers, vec![None]);
        assert!(rel(measure(&g).unwrap().volume, measure(&crate::fillet(&plate, &[at], 1.0).unwrap()).unwrap().volume) < 1e-12);

        let wedge = prism(&[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0)], 15.0);
        // At x the section is the rectangle [0, w] × [0, 15], w = 20 (1 − x/40), less the part
        // of the 16 × 16 square at the edge outside the circle about (16, 16): integrated along x.
        let cut = |w: f64| {
            let (r, s, t) = (16.0f64, 16.0f64.min(w), 15.0);
            let f = |v: f64| 0.5 * (v * (r * r - v * v).max(0.0).sqrt() + r * r * (v / r).clamp(-1.0, 1.0).det_asin());
            let s1 = (r - (r * r - (r - t) * (r - t)).sqrt()).min(s);
            t * s1 + r * (s - s1) - (f(r - s1) - f(r - s))
        };
        let n = 20000;
        let removed16: f64 = (0..n).map(|i| cut(20.0 * (1.0 - (i as f64 + 0.5) / n as f64))).sum::<f64>() * 40.0 / n as f64;
        let (f, tapers) = fillet_tapered(&wedge, &[at], 16.0).unwrap();
        assert_eq!(tapers, vec![None]);
        let v = measure(&f).unwrap().volume;
        assert!(rel(v, 6000.0 - removed16) < 1e-6, "{v} vs {}", 6000.0 - removed16);
        // The taper the room gives: the top face is 20 (1 − u) wide, the front 15 high.
        let t = taper(&wedge, at, 16.0).unwrap();
        let law = if t.start.dist(start) < 1e-9 { t.spline.clone() } else { t.spline.reversed() };
        for i in 0..=100 {
            let u = i as f64 / 100.0;
            let r = law.eval(u);
            assert!(r <= 0.9 * (20.0 * (1.0 - u)).min(15.0) + 1e-9 && r <= 16.0, "{u}: {r}");
        }
        assert_eq!(law.eval(1.0), 0.0);
        assert!((law.eval(0.0) - 13.5).abs() < 1e-9);
        let f = fillet_variable_spline(&wedge, at, t.start, &t.spline).unwrap();
        let v = fine_volume(&f);
        assert!(rel(v, 6000.0 - removed(&law, 40.0)) < 1e-4, "{v} vs {}", 6000.0 - removed(&law, 40.0));
        assert!(f.validity().is_empty(), "{:?}", f.validity());
    }

    /// A radius spline given directly: a cubic with its control radii pulling the radius up in
    /// the middle; the same from the other end; refused when it isn't clamped or dips to zero.
    #[test]
    fn variable_radius_from_a_spline() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0));
        let law = RadiusSpline { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0], radii: vec![2.0, 2.0, 6.0, 3.0, 0.0] };
        let f = fillet_variable_spline(&b, at, start, &law).unwrap();
        let v = fine_volume(&f);
        assert!(rel(v, 6000.0 - removed(&law, 20.0)) < 1e-4, "{v} vs {}", 6000.0 - removed(&law, 20.0));
        let r = fillet_variable_spline(&b, at, Vec3::new(10.0, 20.0, 30.0), &law.reversed()).unwrap();
        assert!(rel(fine_volume(&r), v) < 1e-9);
        let unclamped = RadiusSpline { knots: vec![0.0, 0.0, 0.0, 0.1, 0.5, 1.0, 1.0, 1.0, 1.0], ..law.clone() };
        assert!(fillet_variable_spline(&b, at, start, &unclamped).is_err());
        let dips = RadiusSpline { radii: vec![2.0, 0.0, 0.0, 3.0, 2.0], ..law.clone() };
        assert!(fillet_variable_spline(&b, at, start, &dips).is_err());
        // A middle radius up to 21.25 (on the top 10 wide), rising and falling so fast that the
        // balls' envelope folds over itself at the peak: for the balls' family
        // F(y, p) = |p - c(y)|² - r(y)² the touch arc there has F_yy down to -8.88 (where the touch
        // circles move back along the edge). Refused, never built folded (the balls' great
        // circles, which never fold, built it to 726.53 removed against the union's 332.2).
        let big = RadiusSpline { radii: vec![2.0, 2.0, 40.0, 3.0, 2.0], ..law };
        assert!(matches!(fillet_variable_spline(&b, at, start, &big), Err(KernelError::TooLarge(_))));
    }

    /// #39682: a smooth radius (6.46, 8.61, 10.22, 5.00) along the free-form side of a pointed
    /// slab, wide enough to take the whole top. The round's contact line runs past the two
    /// straight sides, off the top face, over its whole length, and the round was refused for
    /// lack of room. It is one face, beside the bottom and the three walls: five in all.
    ///
    /// The second side has its derivatives rounded to three decimals: it still runs smoothly, but
    /// its curvature jumps by about 1e-5 per mm at its joints. One face was refused there; the
    /// round is built in several, so only its volume is asserted.
    ///
    /// Expected volume: over each point of the outline the body goes up to the highest of the
    /// balls there. The ball at a point of the edge has the law's radius `r` at that share of the
    /// edge's length, and its centre `r` in from the wall and `r` below the top.
    #[test]
    fn a_smooth_variable_round_takes_the_whole_top_of_a_pointed_slab() {
        // The side as a natural cubic spline: at each knot its point and its derivative. The
        // derivatives solve for a continuous curvature.
        let side = [
            (0.0, (101.594, 0.0), (-21.360364086810144, -3.1188158642493278)),
            (1.0, (80.427, -3.684), (-20.780271826379675, -4.814368271501344)),
            (1.901, (61.673, -8.459), (-21.406070639260324, -4.7425718479411545)),
            (3.063, (36.701, -8.487), (-20.17831315719267, 7.350028364363095)),
            (4.123, (16.175, 1.381), (-20.206943520030375, 4.078881578327678)),
            (4.879, (0.0, 0.0), (-21.98978220823882, -4.779520154243206)),
        ];
        let (round, volume) = whole_top_round(&side);
        assert_eq!(round.face_count(), 5);
        let v = measure(&round).unwrap().volume;
        assert!(rel(v, volume) < 1e-4, "{v} vs {volume}");

        let near = |x: f64| (x * 1e3).round() / 1e3;
        let jumping = side.map(|(t, at, (dx, dy))| (t, at, (near(dx), near(dy))));
        let (round, volume) = whole_top_round(&jumping);
        let v = measure(&round).unwrap().volume;
        assert!(rel(v, volume) < 1e-4, "curvature jumps: {v} vs {volume}");
    }

    /// #39682: a smooth radius through two middle points 0.0001 mm apart on a 100 mm edge. The law
    /// turns in the short piece between them by no more than rounding there allows, so its round is
    /// first made in one face. That was refused; divided at the joints it builds, as before.
    #[test]
    fn a_smooth_round_refused_as_one_face_is_built_in_strips() {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 40.0, 30.0)).unwrap();
        let radii = [(0.0, 3.0), (0.5, 4.0), (0.500001, 4.000002), (1.0, 5.0499999)];
        let f = fillet_variable_points(&b, Vec3::new(50.0, 0.0, 30.0), Vec3::new(0.0, 0.0, 30.0), &radii, true).unwrap();
        let (v, want) = (fine_volume(&f), removed(&RadiusSpline::through(&radii, true), 100.0));
        assert!(rel(120_000.0 - v, want) < 1e-3, "{} vs {want}", 120_000.0 - v);
        assert!(f.validity().is_empty(), "{:?}", f.validity());
    }

    /// The slab of [`a_smooth_variable_round_takes_the_whole_top_of_a_pointed_slab`] with the
    /// spline `side` (at each knot its point and its derivative), rounded, and the volume that
    /// leaves.
    fn whole_top_round(side: &[(f64, (f64, f64), (f64, f64)); 6]) -> (Body, f64) {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let height = 36.133;
        let apex = Vec2::new(50.797, -15.987);
        let point = |i: usize| Vec2::new(side[i].1.0, side[i].1.1);
        let pieces: Vec<[Vec2; 4]> = (0..5)
            .map(|i| {
                let (third, a, b) = ((side[i + 1].0 - side[i].0) / 3.0, side[i].2, side[i + 1].2);
                let (p, q) = (point(i), point(i + 1));
                [p, Vec2::new(p.x + a.0 * third, p.y + a.1 * third), Vec2::new(q.x - b.0 * third, q.y - b.1 * third), q]
            })
            .collect();
        let mut segs = vec![Seg2::Line { a: point(5), b: apex }, Seg2::Line { a: apex, b: point(0) }];
        segs.extend(pieces.iter().map(|p| Seg2::Cubic { p0: p[0], p1: p[1], p2: p[2], p3: p[3] }));
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let one_curve = |a: &Seg2, b: &Seg2| matches!((a, b), (Seg2::Cubic { .. }, Seg2::Cubic { .. }));
        let slab = crate::extrude_whole_sides(&Plane::XY, &[region], 0.0, height, &one_curve).unwrap().pop().unwrap();
        assert_eq!(slab.face_count(), 5);

        let radii = [(0.0, 6.457), (1.0 / 3.0, 8.606), (2.0 / 3.0, 10.218), (1.0, 4.995)];
        let at = Vec3::new(point(1).x, point(1).y, height);
        let round = fillet_variable_points(&slab, at, Vec3::new(point(0).x, point(0).y, height), &radii, true).unwrap();
        assert_eq!(round.unmeshed_faces(), 0);

        // The side's points and its directions, evenly in each piece's parameter.
        let per = 800;
        let mut edge: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            for j in usize::from(i > 0)..=per {
                let t = j as f64 / per as f64;
                let u = 1.0 - t;
                let on = |a: f64, b: f64, c: f64, d: f64| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
                let along = |a: f64, b: f64, c: f64, d: f64| u * u * (b - a) + 2.0 * u * t * (c - b) + t * t * (d - c);
                let (dx, dy) = (along(p[0].x, p[1].x, p[2].x, p[3].x), along(p[0].y, p[1].y, p[2].y, p[3].y));
                let l = cad_geom::det::hypot(dx, dy);
                edge.push((on(p[0].x, p[1].x, p[2].x, p[3].x), on(p[0].y, p[1].y, p[2].y, p[3].y), dx / l, dy / l));
            }
        }
        let mut length = vec![0.0];
        for w in edge.windows(2) {
            length.push(length[length.len() - 1] + cad_geom::det::hypot(w[1].0 - w[0].0, w[1].1 - w[0].1));
        }
        let whole = length[length.len() - 1];
        let law = RadiusSpline::through(&radii, true);
        // The outline runs counter-clockwise, so its inside is on the left of the direction.
        let balls: Vec<[f64; 3]> = edge
            .iter()
            .zip(&length)
            .map(|((x, y, dx, dy), l)| {
                let r = law.eval(l / whole);
                [x - r * dy, y + r * dx, r]
            })
            .collect();
        // How far below the top the ball `k` reaches over (x, y): its radius right at the wall,
        // where it touches in one point, and more than that where it is not there.
        let depth = |k: usize, x: f64, y: f64| {
            let [a, b, r] = balls[k];
            let d = r * r - (x - a) * (x - a) - (y - b) * (y - b);
            r - d.abs().sqrt().copysign(d)
        };
        let largest = balls.iter().map(|b| b[2]).fold(0.0, f64::max);
        // Columns across x; in each, points closer together towards the wall, where the round is
        // steep: y = top - (top - low) q^2.
        let (columns, rows, stride) = (300, 100, 20);
        let (wide, mut volume) = (point(0).x, 0.0);
        for i in 0..columns {
            let x = wide * (i as f64 + 0.5) / columns as f64;
            // The side runs towards smaller x all the way.
            let k = edge.partition_point(|e| e.0 > x);
            let (p, q) = (edge[k - 1], edge[k]);
            let top = p.1 + (q.1 - p.1) * (x - p.0) / (q.0 - p.0);
            let low = if x <= apex.x { apex.y * x / apex.x } else { apex.y * (wide - x) / (wide - apex.x) };
            for j in 0..rows {
                let q = (j as f64 + 0.5) / rows as f64;
                let y = top - (top - low) * q * q;
                let least = |ks: &mut dyn Iterator<Item = usize>| {
                    ks.map(|k| (depth(k, x, y), k)).fold((f64::INFINITY, 0), |a, b| if b.0 < a.0 { b } else { a })
                };
                let (_, near) = least(&mut (0..balls.len()).step_by(stride));
                let (d, _) = least(&mut (near.saturating_sub(stride)..(near + stride + 1).min(balls.len())));
                assert!(d < largest + 0.05, "no ball over ({x}, {y})");
                volume += (height - d) * (top - low) * 2.0 * q / rows as f64 * wide / columns as f64;
            }
        }
        (round, volume)
    }

    #[test]
    fn chord_length_on_a_right_angle() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        // A right angle: chord c gives radius c / √2.
        let f = fillet_chord(&b, &[Vec3::new(10.0, 10.0, 30.0)], 4.0).unwrap();
        let k = crate::fillet(&b, &[Vec3::new(10.0, 10.0, 30.0)], 4.0 / 2f64.sqrt()).unwrap();
        assert!(rel(measure(&f).unwrap().volume, measure(&k).unwrap().volume) < 1e-9);
    }
}

#[cfg(test)]
#[path = "taper_mesh_tests.rs"]
mod taper_mesh_tests;
