//! Fillets beyond a constant radius: a radius that varies along the edge (from one end to the
//! other) and chord-length fillets (the width across the blend given instead of the radius).
//! scx builds both ([`crate::scx::ops::blend`]): a variable round on a B-spline radius law, a chord
//! fillet as a constant chord width. On a straight edge between
//! two planar faces the band a radius law takes from the faces is checked against the faces
//! first, which also gives a [`taper`] its room along the edge.

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::Vec3;
use solidcraft_values::wire::Arr;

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
        rec.direction_into_face(f, &u)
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

/// A fillet radius along an edge: a clamped B-spline of the position along it (0 at one end, 1
/// at the other), given by its degree, knots and control radii. The radius is a smooth curve
/// shaped by its control radii, each pulling it toward itself near its Greville position.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RadiusSpline {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub radii: Vec<f64>,
}

impl RadiusSpline {
    /// Through (position, radius) points sorted by position from 0 to 1: straight between them,
    /// or `smooth` (cubic pieces with Catmull-Rom slopes, C¹ through every point).
    pub fn through(pts: &[(f64, f64)], smooth: bool) -> RadiusSpline {
        if !smooth || pts.len() < 3 {
            let mut knots = vec![0.0];
            knots.extend(pts.iter().map(|p| p.0));
            knots.push(1.0);
            return RadiusSpline { degree: 1, knots, radii: pts.iter().map(|p| p.1).collect() };
        }
        let n = pts.len();
        let at = |i: usize| pts.get(i).copied().unwrap_or((0.0, 0.0));
        let slope = |i: usize| {
            let (a, b) = (at(i.saturating_sub(1)), at((i + 1).min(n - 1)));
            if b.0 > a.0 { (b.1 - a.1) / (b.0 - a.0) } else { 0.0 }
        };
        let mut knots = vec![0.0; 4];
        let mut radii = vec![at(0).1];
        for i in 0..n - 1 {
            let ((t0, r0), (t1, r1)) = (at(i), at(i + 1));
            let h = t1 - t0;
            radii.extend([r0 + slope(i) * h / 3.0, r1 - slope(i + 1) * h / 3.0, r1]);
            knots.extend(if i + 2 == n { vec![1.0; 4] } else { vec![t1; 3] });
        }
        RadiusSpline { degree: 3, knots, radii }
    }

    /// [`RadiusSpline::through`] (position, radius) points in any order, checked: 2 to 100 of
    /// them, positions from 0 to 1 with both ends given (points at one position are one).
    pub fn of_points(points: &[(f64, f64)], smooth: bool) -> Result<RadiusSpline> {
        if points.len() < 2 || points.len() > 100 {
            return Err(KernelError::Invalid("a variable radius needs 2…100 points".into()));
        }
        if points.iter().any(|(t, _)| !(t.is_finite() && (0.0..=1.0).contains(t))) {
            return Err(KernelError::Invalid("radius positions run from 0 to 1 along the edge".into()));
        }
        let mut pts = points.to_vec();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9);
        if pts.first().map(|p| p.0) != Some(0.0) || pts.last().map(|p| p.0) != Some(1.0) || pts.len() < 2 {
            return Err(KernelError::Invalid("give the radius at both ends of the edge".into()));
        }
        Ok(RadiusSpline::through(&pts, smooth))
    }

    /// Greville abscissae: where each control radius sits along the edge.
    pub fn greville(&self) -> Vec<f64> {
        (0..self.radii.len()).map(|j| self.knots.iter().skip(j + 1).take(self.degree).sum::<f64>() / self.degree as f64).collect()
    }

    /// The radius at position `t`.
    pub fn eval(&self, t: f64) -> f64 {
        use solidcraft_geom::bspline::{Side, local_basis};
        let t = t.clamp(0.0, 1.0);
        // At the end of the domain the closing span's left limit holds.
        let side = if t >= 1.0 { Side::Left } else { Side::Right };
        self.radii.iter().enumerate().filter_map(|(j, r)| Some(local_basis(self.knots.get(j..=j + self.degree + 1)?, t, side, 0).first()? * r)).sum()
    }

    /// The same radius with its positions taken from the other end.
    pub fn reversed(&self) -> RadiusSpline {
        RadiusSpline {
            degree: self.degree,
            knots: self.knots.iter().rev().map(|k| 1.0 - k).collect(),
            radii: self.radii.iter().rev().copied().collect(),
        }
    }

    /// The same radius with one more control radius: the knot `u` inserted (Boehm), which leaves
    /// the curve as it was. None for `u` at or beyond an end, on an existing knot, or a spline
    /// already at 100 control radii.
    pub fn insert(&self, u: f64) -> Option<RadiusSpline> {
        let (n, p) = (self.radii.len(), self.degree);
        if !(u > 1e-6 && u < 1.0 - 1e-6) || n >= 100 || self.knots.iter().any(|k| (k - u).abs() < 1e-6) {
            return None;
        }
        // The span holding u: knots[k] <= u < knots[k + 1], p <= k < n.
        let k = (p..n).rev().find(|i| self.knots.get(*i).is_some_and(|x| *x <= u))?;
        let mut radii = Vec::with_capacity(n + 1);
        radii.extend_from_slice(self.radii.get(..=k - p)?);
        for i in k - p + 1..=k {
            let (lo, hi) = (*self.knots.get(i)?, *self.knots.get(i + p)?);
            let a = (u - lo) / (hi - lo);
            radii.push((1.0 - a) * self.radii.get(i - 1)? + a * self.radii.get(i)?);
        }
        radii.extend_from_slice(self.radii.get(k..)?);
        let mut knots = self.knots.clone();
        knots.insert(k + 1, u);
        Some(RadiusSpline { degree: self.degree, knots, radii })
    }

    /// The part of this radius from position `a` to `b` (0 ≤ a < b ≤ 1), its positions taken
    /// afresh from 0 at `a` to 1 at `b`: the same radius there, as a spline of the same degree
    /// (decision 103: a law along a chain of edges gives each edge the part over its span).
    /// Each end is inserted as a knot until the curve breaks there (Boehm), so the part's control
    /// radii are the curve's own. None for positions out of order or out of 0…1.
    pub fn slice(&self, a: f64, b: f64) -> Option<RadiusSpline> {
        let p = self.degree;
        if !(a.is_finite() && b.is_finite() && 0.0 <= a && a < b && b <= 1.0) || p == 0 {
            return None;
        }
        let (mut knots, mut radii) = (self.knots.clone(), self.radii.clone());
        for u in [a, b] {
            if u > 0.0 && u < 1.0 {
                while knots.iter().filter(|k| **k == u).count() < p {
                    insert_knot(&mut knots, &mut radii, p, u)?;
                }
            }
        }
        // `a` closes the knots before the part: the control radius at `a` is the one before its
        // last p copies; `b` opens the knots after it, its radius the one before its first copy.
        let last_a = knots.iter().rposition(|k| *k == a)?;
        let s = (last_a + 1).checked_sub(p)?;
        let t = knots.iter().position(|k| *k == b)?;
        let part = radii.get(s.checked_sub(1)?..t)?.to_vec();
        let inner = knots.get(s + p..t)?;
        let span = b - a;
        let mut out = vec![0.0; p + 1];
        out.extend(inner.iter().map(|k| (k - a) / span).map(|k| k.clamp(0.0, 1.0)));
        out.extend(std::iter::repeat_n(1.0, p + 1));
        (out.len() == part.len() + p + 1).then_some(RadiusSpline { degree: p, knots: out, radii: part })
    }

    /// The same spline without control radius `j` and the inner knot nearest its position: the
    /// curve changes around it, the ends stay. None for an end radius or a spline with no inner
    /// knot to remove.
    pub fn remove(&self, j: usize) -> Option<RadiusSpline> {
        let (n, p) = (self.radii.len(), self.degree);
        if j == 0 || j + 1 >= n || n <= p + 1 {
            return None;
        }
        let at = *self.greville().get(j)?;
        let inner = p + 1..n;
        let drop = inner.min_by(|a, b| (self.knots[*a] - at).abs().total_cmp(&(self.knots[*b] - at).abs()))?;
        let mut knots = self.knots.clone();
        knots.remove(drop);
        let mut radii = self.radii.clone();
        radii.remove(j);
        Some(RadiusSpline { degree: self.degree, knots, radii })
    }

    /// Refused unless it is a clamped B-spline from 0 to 1 of degree 1 to 3 with 2 to 100 control
    /// radii, positive along the edge; either end's, or both, may be zero.
    fn check(&self) -> Result<()> {
        let (n, deg) = (self.radii.len(), self.degree);
        if !(1..=3).contains(&deg) || !(2..=100).contains(&n) || n <= deg || self.knots.len() != n + deg + 1 {
            return Err(KernelError::Invalid("a radius spline has degree 1…3, 2…100 control radii and as many knots as both and one more".into()));
        }
        let clamped = self.knots.iter().take(deg + 1).all(|k| *k == 0.0) && self.knots.iter().skip(n).all(|k| *k == 1.0);
        if !clamped || !self.knots.iter().all(|k| k.is_finite()) || self.knots.windows(2).any(|w| w[1] < w[0]) {
            return Err(KernelError::Invalid("radius spline knots rise from 0 to 1, repeated degree + 1 times at each end".into()));
        }
        if self.radii.iter().any(|r| !(r.is_finite() && (*r == 0.0 || *r > 1e-6) && *r < 1e6)) {
            return Err(KernelError::Invalid("fillet radii must be positive (zero only at an end)".into()));
        }
        let zeros: Vec<usize> = (0..n).filter(|i| self.radii.get(*i) == Some(&0.0)).collect();
        if zeros.iter().any(|i| *i != 0 && *i != n - 1) {
            return Err(KernelError::Invalid("the radius may be zero only at an end of the edge, not along it".into()));
        }
        // Positive inside the edge (a zero end is given exactly, as a control radius).
        if (1..200).any(|k| self.eval(k as f64 / 200.0) <= 1e-6) {
            return Err(KernelError::Invalid("the radius must stay positive along the edge".into()));
        }
        Ok(())
    }
}

/// The knot `u` (strictly inside 0…1) inserted into the clamped B-spline of degree `p` with
/// `knots` and control `radii` (Boehm), the curve unchanged; `u` may repeat a knot. None where
/// the knots do not hold `u`'s span.
fn insert_knot(knots: &mut Vec<f64>, radii: &mut Vec<f64>, p: usize, u: f64) -> Option<()> {
    let n = radii.len();
    // The span holding u: knots[k] <= u < knots[k + 1], p <= k < n.
    let k = (p..n).rev().find(|i| knots.get(*i).is_some_and(|x| *x <= u))?;
    let mut out = Vec::with_capacity(n + 1);
    out.extend_from_slice(radii.get(..=k - p)?);
    for i in k - p + 1..=k {
        let (lo, hi) = (*knots.get(i)?, *knots.get(i + p)?);
        if hi <= lo {
            return None;
        }
        let w = (u - lo) / (hi - lo);
        out.push((1.0 - w) * radii.get(i - 1)? + w * radii.get(i)?);
    }
    out.extend_from_slice(radii.get(k..)?);
    knots.insert(k + 1, u);
    *radii = out;
    Some(())
}

/// Fillet one straight edge with a radius that varies along it: (position, radius) points with
/// positions 0 (the end nearest `start`) to 1 (the other end) and any between, the radius
/// straight between them or `smooth`. The radius may be zero at either end, or both.
pub fn fillet_variable_points(body: &Body, edge_at: Vec3, start: Vec3, points: &[(f64, f64)], smooth: bool) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_points");
    fillet_variable_spline(body, edge_at, start, &RadiusSpline::of_points(points, smooth)?)
}

/// Fillet one edge with the radius `spline` along it, its positions from the end nearest
/// `start`. The radius may be zero at either end, or both. A law whose round would leave the faces beside the
/// edge is scx's refusal ([`KernelError::TooLarge`]).
pub fn fillet_variable_spline(body: &Body, edge_at: Vec3, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_spline");
    body.require_brep("fillet")?;
    spline.check()?;
    if !(edge_at.is_finite() && start.is_finite()) {
        return Err(KernelError::Invalid("the edge pick and the start point must be finite".into()));
    }
    crate::scx::ops::blend::fillet_variable(body, edge_at, start, spline)
}

/// Fillet the edges at `edges`, one tangent chain (as [`crate::tangent_chain`] gives it), with
/// one radius `spline` along the whole chain: 0 at the chain's end nearest `start`, 1 at its
/// other end, each edge taking the part its share of the chain's length gives, so the radius
/// agrees where two edges meet. The radius may be zero at either end, or both. A closed chain, or edges that do
/// not join end to end, are not supported, and a round the kernel's check refuses is refused.
pub fn fillet_variable_spline_chain(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_spline_chain");
    body.require_brep("fillet")?;
    spline.check()?;
    if edges.is_empty() || !(edges.iter().all(|p| p.is_finite()) && start.is_finite()) {
        return Err(KernelError::Invalid("the edge picks and the start point must be finite, and at least one edge picked".into()));
    }
    let made = crate::scx::ops::blend::fillet_variable_chain(body, edges, start, spline)?;
    // A law along a chain through a curved edge may leave its round's edges off its surfaces;
    // refused here, so a caller can round the picked edge alone instead
    if let Some(failure) = crate::validation::failing_check(&made)?.into_failure() {
        return Err(KernelError::Failed(format!("the body check refuses the round along the chain: {failure}")));
    }
    Ok(made)
}

/// Fillet the edges at `edges` with one radius `spline` along the run of edges they make, in one
/// blend (decision 103): 0 at the run's end nearest `start`, 1 at its other end, measured along
/// the edges as picked, each edge taking the part over its own span, so two edges that meet at
/// a sharp corner both take the radius the law has there and the order of the picks does not
/// matter. A closed loop runs from its vertex nearest `start`, anticlockwise about +z (else +y,
/// else +x), its end meeting its start there. Edges joined smoothly take their part as one
/// tangent chain ([`fillet_variable_spline_chain`], whose round a lone open chain is, and
/// whose body check applies to a round with such a chain). Separate runs each take the whole
/// law; picked edges that branch at a vertex each take the whole law from their end nearest
/// `start`. The radius may be zero at either end, or both, but not on a closed loop.
pub fn fillet_variable_spline_along(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_variable_spline_along");
    body.require_brep("fillet")?;
    spline.check()?;
    if edges.is_empty() || !(edges.iter().all(|p| p.is_finite()) && start.is_finite()) {
        return Err(KernelError::Invalid("the edge picks and the start point must be finite, and at least one edge picked".into()));
    }
    let (made, chained) = crate::scx::ops::blend::fillet_variable_along(body, edges, start, spline)?;
    if chained && let Some(failure) = crate::validation::failing_check(&made)?.into_failure() {
        return Err(KernelError::Failed(format!("the body check refuses the round along the chain: {failure}")));
    }
    Ok(made)
}

/// The seam at `edges` (one tangent chain between the same two faces of the sewn body `body`)
/// rounded with the rolling ball whose contact with one of its faces follows the hold line `hold`:
/// points on or near that face, from one end of the chain to the other. The face is the one sewn
/// from body `first` of the stitch that made `body` (0 or 1), or the one nearest `at` where its
/// history does not say.
///
/// # Errors
/// Always, once its input is one a round could take: scx reads no radius off a hold line, and
/// no other round is made in its place.
pub fn fillet_hold_line(body: &Body, edges: &[Vec3], hold: &[Vec3], first: usize, at: Vec3) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_hold_line");
    // Which face the line is on makes no difference to a round that is not built.
    let _ = first;
    body.require_brep("fillet")?;
    if edges.is_empty() || !(edges.iter().chain(hold).all(|p| p.is_finite()) && at.is_finite()) {
        return Err(KernelError::Invalid("the edge picks and the hold line's points must be finite, and at least one edge picked".into()));
    }
    if hold.len() < 2 {
        return Err(KernelError::Invalid("a hold line needs its points".into()));
    }
    Err(crate::scx::gaps::unported(crate::scx::gaps::Gap::Helper, "a round whose edge follows a hold line: give the round a radius instead").into())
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
        let (picked, _) = crate::scx::ops::blend::picked_edges(body, &[at])?;
        let edge = *picked.first().ok_or_else(|| KernelError::Invalid(format!("no edge at {at}")))?;
        let rec = Faces::of(body)?;
        if !rec.straight(edge) {
            return Err(unsupported("only straight edges take a variable radius"));
        }
        let fr = edge_frame(&rec, edge)?;
        let [v0, v1] = rec.edge_vertices(edge).ok_or_else(|| KernelError::Failed("edge not found".into()))?;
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
            let side =
                self.rec.uses(i).map(|u| u.edge as usize).find(|e| *e != self.edge && self.rec.edge_vertices(*e).is_some_and(|x| x.contains(&v)))?;
            let [a, b] = self.rec.edge_vertices(side)?;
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
    let (c, [t0, t1]) = rec.curve(e)?;
    let point = |t: f64| Some(crate::blend::of_point(c.point(t))).filter(|p| p.is_finite());
    // Start from 8 pieces (a closed or turning curve's chord says nothing of its middle).
    let mut out = vec![a];
    let mut stack: Vec<(f64, Vec3, f64, Vec3, usize)> = Vec::new();
    let pieces = 8;
    let at = |k: usize| t0 + (t1 - t0) * k as f64 / pieces as f64;
    for k in (0..pieces).rev() {
        stack.push((at(k), point(at(k))?, at(k + 1), point(at(k + 1))?, 0));
    }
    while let Some((ta, pa, tb, pb, depth)) = stack.pop() {
        let tm = (ta + tb) / 2.0;
        let pm = point(tm)?;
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

/// The radius a taper gives one edge: its positions from `start`.
#[serde_with::serde_as]
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Taper {
    #[serde_as(as = "Arr")]
    pub start: Vec3,
    pub spline: RadiusSpline,
}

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
    let (filleted, at) = crate::failure::location::set_apart(crate::fillet(body, edges, radius));
    let why = match filleted {
        Err(KernelError::TooLarge(why)) => why,
        other => return crate::failure::location::placed_again(other, at).map(|b| (b, vec![None; edges.len()])),
    };
    let mut tapers = vec![None; edges.len()];
    let mut constant = Vec::new();
    for (p, slot) in edges.iter().zip(tapers.iter_mut()) {
        let (alone, at_p) = crate::failure::location::set_apart(crate::fillet(body, &[*p], radius));
        match alone {
            Ok(_) => constant.push(*p),
            Err(KernelError::TooLarge(_)) => *slot = Some(taper(body, *p, radius)?),
            Err(e) => return crate::failure::location::placed_again(Err(e), at_p),
        }
    }
    // Each edge fits alone but not together: nothing to taper.
    if tapers.iter().all(Option::is_none) {
        return crate::failure::location::placed_again(Err(KernelError::TooLarge(why)), at);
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
/// to contact at every station (scx's constant-chord round), its radius following the face
/// angle along the edge. The chord round of a single concave edge whose contact line runs off
/// the flat face it rolls on is built by carrying that face on ([`crate::blend::or_carried_on`]).
pub fn fillet_chord(body: &Body, edges: &[Vec3], chord: f64) -> Result<Body> {
    fillet_chord_removing(body, edges, chord).map(|(b, _)| b)
}

/// [`fillet_chord`], with the picks whose edges a larger, overflowing round removed whole.
pub fn fillet_chord_removing(body: &Body, edges: &[Vec3], chord: f64) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_chord");
    body.require_brep("fillet")?;
    if !crate::checks::blend_size_ok(chord) {
        return Err(crate::checks::blend_size_refusal(chord, "the chord length", "the chord length must be positive"));
    }
    if edges.is_empty() || edges.len() > crate::blend::MAX_BLEND_EDGES {
        return Err(KernelError::Invalid(format!("select 1…{} edges", crate::blend::MAX_BLEND_EDGES)));
    }
    let mut gone = Vec::new();
    let plain = crate::scx::ops::blend::fillet_chord_removing(body, edges, chord).map(|(b, dropped)| {
        gone = dropped;
        b
    });
    let b = crate::blend::or_carried_on(plain, body, edges, chord, |carried| crate::scx::ops::blend::fillet_chord(carried, edges, chord))?;
    Ok((b, gone))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::{box_solid, measure};
    use solidcraft_math::det::DetMath;

    /// The number of edge uses of each face of `b`, and its vertex points.
    fn faces_and_vertices(b: &Body) -> (Vec<usize>, Vec<Vec3>) {
        let brep = b.scx().unwrap();
        // A face's sides, less any edge collapsed to a point (scx closes a round's zero end so).
        let sides = brep.faces().map(|f| f.uses().filter(|u| !matches!(u.edge().shape(), scx_brep::EdgeShape::Collapsed)).count()).collect();
        (sides, brep.vertices().map(|v| crate::blend::of_point(v.point())).collect())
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
    ///
    /// Test change: a middle radius of 40 on faces 10 and 30 wide was asserted refused. scx runs the round on
    /// over both faces, and what it takes is the balls' union as anywhere else.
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
        // A middle radius wider than both faces runs on over them: the balls' union within the box.
        let wide = [(0.0, 2.0), (0.5, 40.0), (1.0, 2.0)];
        let s = fillet_variable_points(&b, at, start, &wide, false).unwrap();
        let room = |_: f64, t: f64| (10.0 / t.det_cos()).min(30.0 / t.det_sin());
        let removed = removed_by_balls(20.0, &|u| 40.0 - 76.0 * (u - 0.5).abs(), &room, &[0.5]);
        let v = measure(&s).unwrap().volume;
        assert!(rel(6000.0 - v, removed) < 1e-4, "{} removed vs {removed}", 6000.0 - v);
        // The same radii on a smooth law, whose balls fold over one another, missing ends, bad positions: refused.
        assert!(fillet_variable_points(&b, at, start, &wide, true).is_err());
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
            assert!(faces.contains(&3), "{faces:?}");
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
        // Zero all along, zero in the middle, a smooth radius dipping below zero, or a radius
        // too small to build: refused.
        assert!(fillet_variable(&b, at, start, 0.0, 0.0).is_err());
        assert!(fillet_variable_points(&b, at, start, &[(0.0, 2.0), (0.5, 0.0), (1.0, 2.0)], false).is_err());
        let dip = [(0.0, 0.0), (0.2, 0.1), (0.4, 6.0), (1.0, 6.0)];
        assert!((1..200).any(|i| RadiusSpline::through(&dip, true).eval(i as f64 / 200.0) <= 1e-6));
        assert!(fillet_variable_points(&b, at, start, &dip, true).is_err());
        assert!(fillet_variable(&b, at, start, 4.0, 1e-9).is_err());
    }

    /// The section, summed along an edge of length `len`, between two walls at `angle` and the balls
    /// of a variable round between them: what a round takes off an outside edge and fills an inside
    /// one with. As [`removed_by_balls`] for a right angle, but by the ray's angle from the line
    /// halving the walls, on which the ball of radius r has its centre r / sin(angle / 2) from the
    /// edge. `law` is 0 at both ends, so no ball lies past them, and turns at the middle at most.
    fn between_walls(len: f64, angle: f64, law: &dyn Fn(f64) -> f64) -> f64 {
        let (half, big) = (angle / 2.0, (0..=1000).map(|i| law(i as f64 / 1000.0)).fold(0.0f64, f64::max));
        let nearest = |x: f64, turn: f64| {
            let entry = |s: f64| {
                let r = law((s / len).clamp(0.0, 1.0));
                let (along, off) = (r / half.det_sin() * turn.det_cos(), r / half.det_sin() * turn.det_sin());
                let left = r * r - (x - s) * (x - s) - off * off;
                if r > 0.0 && left >= 0.0 { along - left.sqrt() } else { f64::INFINITY }
            };
            let (lo, hi) = ((x - 1.5 * big).max(0.0), (x + 1.5 * big).min(len));
            let step = (hi - lo) / 400.0;
            let at = (0..=400).map(|i| lo + f64::from(i) * step).chain([x]).min_by(|a, b| entry(*a).total_cmp(&entry(*b))).unwrap();
            let (mut a, mut b, g) = ((at - step).max(lo), (at + step).min(hi), (5f64.sqrt() - 1.0) / 2.0);
            for _ in 0..60 {
                let (m1, m2) = (b - g * (b - a), a + g * (b - a));
                if entry(m1) < entry(m2) { b = m2 } else { a = m1 }
            }
            entry(at).min(entry(0.5 * (a + b)))
        };
        // The rays touch the balls at the walls, where the entry goes as the root of the angle left.
        let area = |x: f64| {
            let ray = |q: f64| {
                let near = nearest(x, half * (1.0 - q * q));
                if near.is_finite() { near * near * 2.0 * q * half } else { 0.0 }
            };
            simpson(ray, 0.0, 1.0, 40)
        };
        simpson(area, 0.0, len / 2.0, 60) + simpson(area, len / 2.0, len, 60)
    }

    /// The radius zero at both ends of the edge and 3 in the middle, straight and smooth, on an
    /// outside edge between walls at 60, 90 and 120 degrees and in an inside corner: the round
    /// closes to a point at each end, both corners stay, and it takes (or fills) what lies between
    /// the walls and its balls.
    #[test]
    fn variable_radius_down_to_zero_at_both_ends() {
        let slanted = |degrees: f64| {
            let run = 20.0 / degrees.to_radians().det_tan();
            (prism(&[(0.0, 20.0), (run, 0.0), (40.0, 0.0), (40.0, 20.0)], 30.0), 30.0 * (800.0 - 10.0 * run))
        };
        let inside = (prism(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (15.0, 20.0), (15.0, 5.0), (0.0, 5.0)], 30.0), 30.0 * 175.0);
        for smooth in [false, true] {
            let pts = [(0.0, 0.0), (0.5, 3.0), (1.0, 0.0)];
            let law = RadiusSpline::through(&pts, smooth);
            let right = between_walls(30.0, std::f64::consts::PI / 2.0, &|t| law.eval(t));
            for (what, (body, before), edge, change) in [
                ("60 degrees", slanted(60.0), (0.0, 20.0), -between_walls(30.0, std::f64::consts::PI / 3.0, &|t| law.eval(t))),
                ("a right angle", slanted(90.0), (0.0, 20.0), -right),
                ("120 degrees", slanted(120.0), (0.0, 20.0), -between_walls(30.0, std::f64::consts::PI / 1.5, &|t| law.eval(t))),
                ("an inside corner", inside.clone(), (15.0, 5.0), right),
            ] {
                let on = |z: f64| Vec3::new(edge.0, edge.1, z);
                assert!((measure(&body).unwrap().volume - before).abs() < 1e-6, "{what}: {before}");
                let f = fillet_variable_points(&body, on(15.0), on(0.0), &pts, smooth).unwrap_or_else(|e| panic!("{what}, smooth {smooth}: {e}"));
                let v = measure(&f).unwrap().volume;
                assert!((v - before - change).abs() < 1e-3, "{what}, smooth {smooth}: {v} against {}", before + change);
                assert_eq!((f.unmeshed_faces(), f.validity()), (0, Vec::<String>::new()), "{what}, smooth {smooth}");
                let (_, vertices) = faces_and_vertices(&f);
                assert!([0.0, 30.0].iter().all(|z| vertices.iter().any(|p| p.dist(on(*z)) < 1e-9)), "{what}, smooth {smooth}: {vertices:?}");
            }
        }
    }

    /// A zero radius along the edge, or on a rim that closes on itself, is refused in plain words.
    #[test]
    fn a_zero_radius_away_from_an_end_is_refused_in_plain_words() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (at, start) = (Vec3::new(10.0, 10.0, 30.0), Vec3::new(10.0, 0.0, 30.0));
        for pts in [&[(0.0, 2.0), (0.5, 0.0), (1.0, 2.0)][..], &[(0.0, 0.0), (0.25, 3.0), (0.5, 0.0), (0.75, 3.0), (1.0, 0.0)]] {
            let said = fillet_variable_points(&b, at, start, pts, false).unwrap_err().to_string();
            assert!(said.contains("zero only at an end of the edge"), "{pts:?}: {said}");
        }
        let rod = crate::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 15.0, 20.0).unwrap();
        let rim = Vec3::new(15.0, 0.0, 20.0);
        for end in [0.0, 1.0] {
            let said = fillet_variable_points(&rod, rim, rim, &[(0.0, 0.0), (0.5, 3.0), (1.0, end)], false).unwrap_err().to_string();
            assert!(said.contains("the radius falls to zero") && !said.contains("size law") && !said.contains("trace_"), "0 to 3 to {end}: {said}");
        }
    }

    /// A prism of the polygon `pts` (in xy) from z = `z0` to `z1`.
    fn prism_between(pts: &[(f64, f64)], z0: f64, z1: f64) -> Body {
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};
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

    /// The body's exact volume (`measure`, scx's integral over the B-rep).
    ///
    /// Test change (scx PF3378, gate 764): this was the volume of a 5e-4 mm chord mesh, from when
    /// `measure` took a coarser mesh at a blend closed to a point. A B-rep's volume is the exact
    /// integral; a display mesh that leaves a face out (a hole the plan names, decision 30) is
    /// short by that face's share, which is what failed here (5552.5 against 5957.7). Measured
    /// exactly, the tests' bounds are unchanged.
    fn fine_volume(b: &Body) -> f64 {
        crate::measure(b).unwrap().volume
    }

    /// A taper on the top front edge of a wedge, whose top face narrows to a point, and of a
    /// plate against a wall, whose top face narrows to 2 mm: the radius asked for where it fits,
    /// below 0.9 of the room everywhere, down to zero at the wedge's tip and to 1.8 mm at the
    /// plate's narrow end; the volume integrates the spline. On the free-standing wedge R16 runs
    /// over the top's far edge and the front's bottom edge (cliffs), so it is built as if those
    /// faces went on and cut from the wedge (the blend-overflow decision, 237f0ae74), and a
    /// tapered fillet keeps it. Against the wall the plate's R3 runs under the wall's foot at the
    /// narrow end and is cut off by the wall carried on down (scx's into-wall rule), so it builds
    /// constant; the taper the room gives it still runs from 3 down to 1.8 mm.
    ///
    /// Test change (PF5401, scx PF5378/TWL1, round 31): the ledge's R3 was asserted refused as
    /// too large, the case the taper was written for (#293, #749). scx builds it now by the
    /// into-wall rule (rows IW2/TWL1): a round that runs under a wall's foot is cut off by the
    /// wall carried on down, as a user modelling the ledge expects of the R3 they asked for
    /// (the pin refuses it). The test now asserts that build at its closed form, sound, with its
    /// faces, and keeps the taper law and its round as a direct call.
    #[test]
    fn taper_follows_the_room_along_the_edge() {
        let (at, start) = (Vec3::new(20.0, 0.0, 15.0), Vec3::new(0.0, 0.0, 15.0));
        let plate = ledge();
        let full = 6600.0 + 20.0 * 38.0 * 45.0;
        // R3 builds. At x the top is w = 20 − 0.45 x wide (narrower than 3 past x = 340/9), and
        // the section removed is the edge's 3 × 3 corner less the ball's quarter disc, as far as
        // m = min(3, w) from the front (the wall cuts off the rest): 3 m − (F(3) − F(3 − m)),
        // F(v) = (v √(9 − v²) + 9 asin(v/3)) / 2, the area under the circle about (3, 3) from
        // 3 − m to 3; integrated along the 40 mm edge (midpoint rule, the kink at 340/9 costs
        // under 1e-9). Where m = 3 it is the full (1 − π/4)·9.
        let big_f = |v: f64| 0.5 * (v * (9.0 - v * v).max(0.0).sqrt() + 9.0 * (v / 3.0).det_asin());
        let n = 200_000;
        let removed3: f64 = (0..n)
            .map(|i| {
                let m = (20.0 - 0.45 * 40.0 * (i as f64 + 0.5) / n as f64).min(3.0);
                3.0 * m - (big_f(3.0) - big_f(3.0 - m))
            })
            .sum::<f64>()
            * 40.0
            / n as f64;
        let r3 = crate::fillet(&plate, &[at], 3.0).unwrap();
        let v = fine_volume(&r3);
        assert!(rel(v, full - removed3) < 1e-6, "{v} vs {}", full - removed3);
        assert!(r3.validity().is_empty(), "{:?}", r3.validity());
        // The ledge's 10 faces and the round: 11 (the top and front are trimmed, none is lost).
        assert_eq!(r3.face_count(), plate.face_count() + 1, "{} faces from {}", r3.face_count(), plate.face_count());
        // It fits, so the tapered fillet keeps it constant.
        let (f, tapers) = fillet_tapered(&plate, &[at], 3.0).unwrap();
        assert_eq!(tapers, vec![None]);
        assert!(rel(fine_volume(&f), v) < 1e-12);
        // The taper the room gives R3 (0.9 of the 2 mm top at the narrow end), built as asked.
        let t = taper(&plate, at, 3.0).unwrap();
        let law = if t.start.dist(start) < 1e-9 { t.spline.clone() } else { t.spline.reversed() };
        assert!((law.eval(0.0) - 3.0).abs() < 1e-9 && (law.eval(1.0) - 1.8).abs() < 1e-9);
        let f = fillet_variable_spline(&plate, at, t.start, &t.spline).unwrap();
        assert!(f.validity().is_empty(), "{:?}", f.validity());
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
        let case = "blend_variable_wedge_corner_solve";
        crate::test_repro::dump(case, &[("wedge", &wedge)]);
        crate::test_repro::note(case, &format!("edge picked at {at:?}, law starts at {:?}, radius law {:?}", t.start, t.spline));
        let made = fillet_variable_spline(&wedge, at, t.start, &t.spline);
        crate::test_repro::note(case, &format!("result: {:?}", made.as_ref().map(|b| measure(b).map(|m| m.volume))));
        let f = made.unwrap();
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
        let folded = fillet_variable_spline(&b, at, start, &big);
        assert!(matches!(folded, Err(KernelError::TooLarge(_))), "{:?}", folded.map(|f| measure(&f).map(|m| m.volume)));
    }

    /// A law's part over [a, b] (decision 103) is the law there, its positions from 0 at a to 1
    /// at b, for linear, smooth and cubic laws; parts over the spans of edges laid end to end
    /// agree where the edges meet, and the first starts and the last ends as the law does.
    #[test]
    fn a_law_sliced_along_edges_agrees_at_every_corner() {
        let cubic =
            RadiusSpline { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.6, 1.0, 1.0, 1.0, 1.0], radii: vec![4.0, 5.0, 7.0, 3.0, 6.0, 4.0] };
        let laws = [
            RadiusSpline::of_points(&[(0.0, 4.0), (0.5, 6.0), (1.0, 4.0)], false).unwrap(),
            RadiusSpline::of_points(&[(0.0, 4.0), (1.0, 6.0)], false).unwrap(),
            RadiusSpline::of_points(&[(0.0, 4.0), (0.25, 6.0), (0.7, 3.0), (1.0, 4.0)], true).unwrap(),
            cubic,
        ];
        for law in &laws {
            for lengths in [[50.0, 50.0, 50.0, 50.0], [30.0, 70.0, 20.0, 80.0]] {
                let total: f64 = lengths.iter().sum();
                let mut at = 0.0;
                let mut parts = Vec::new();
                for l in lengths {
                    let (a, b) = (at / total, (at + l) / total);
                    let part = law.slice(a, b).unwrap();
                    part.check().unwrap();
                    assert_eq!(part.degree, law.degree);
                    for k in 0..=40 {
                        let u = k as f64 / 40.0;
                        let want = law.eval(a + u * (b - a));
                        assert!((part.eval(u) - want).abs() < 1e-12, "{law:?} [{a}, {b}] at {u}: {} vs {want}", part.eval(u));
                    }
                    parts.push(part);
                    at += l;
                }
                for pair in parts.windows(2) {
                    assert!((pair[0].eval(1.0) - pair[1].eval(0.0)).abs() < 1e-12, "{law:?}");
                }
                assert!((parts[0].eval(0.0) - law.eval(0.0)).abs() < 1e-12 && (parts[3].eval(1.0) - law.eval(1.0)).abs() < 1e-12);
            }
            // The whole law is itself; positions out of order or range give none.
            let whole = law.slice(0.0, 1.0).unwrap();
            assert!((0..=20).all(|k| (whole.eval(k as f64 / 20.0) - law.eval(k as f64 / 20.0)).abs() < 1e-12));
            assert!(law.slice(0.5, 0.5).is_none() && law.slice(-0.1, 0.5).is_none() && law.slice(0.2, 1.1).is_none());
        }
    }

    /// The pocket of user case 40: an 80 x 80 x 16 block at (-40, -40, -8) with a 50 x 50 pocket
    /// 10 deep cut in its top, its floor at z = -2, its walls at x, y = ±25.
    fn pocket() -> Body {
        let block = box_solid(Vec3::new(-40.0, -40.0, -8.0), Vec3::new(40.0, 40.0, 8.0)).unwrap();
        let cut = box_solid(Vec3::new(-25.0, -25.0, -2.0), Vec3::new(25.0, 25.0, 8.0)).unwrap();
        crate::boolean(&block, &cut, crate::BoolOp::Cut).unwrap().unwrap()
    }

    /// The pocket's four floor edges, picked at their middles: +y, -x, -y, +x.
    const FLOOR: [Vec3; 4] = [Vec3::new(0.0, 25.0, -2.0), Vec3::new(-25.0, 0.0, -2.0), Vec3::new(0.0, -25.0, -2.0), Vec3::new(25.0, 0.0, -2.0)];

    /// The pocket's corners, anticlockwise from (25, 25), with the distance along the floor
    /// loop to each from there (the law runs anticlockwise about +z, decision 103), and whether
    /// the edge along x there (the wall y = ±25) is the one after the corner on the loop.
    const CORNERS: [((f64, f64), f64, bool); 4] =
        [((25.0, 25.0), 0.0, true), ((-25.0, 25.0), 50.0, false), ((-25.0, -25.0), 100.0, true), ((25.0, -25.0), 150.0, false)];

    /// The slope dr/ds of `law` run over `length` mm at position `u`, from the side after `u`
    /// (`after`) or before it, for a law straight between its stations near `u`.
    fn slope(law: &RadiusSpline, length: f64, u: f64, after: bool) -> f64 {
        let h = 1e-6;
        if after { (law.eval(u + h) - law.eval(u)) / (h * length) } else { (law.eval(u) - law.eval(u - h)) / (h * length) }
    }

    /// Whether two concave rounds meet at the pocket floor corner (cx, cy) as rounds of radius
    /// `r` there, each changing by `kx` (the round along the wall y = cy) and `ky` (along
    /// x = cy) per mm away from the corner along its wall. Round x's floor rail is r + kx t from
    /// its wall at t mm from the corner, round y's r + ky u, so the rails cross where
    /// t = r + ky u and u = r + kx t: t = r (1 + ky) / (1 − kx ky), u = r (1 + kx) / (1 − kx ky).
    /// The wall rails meet on the corner's upright at r up from the floor (z = −2 + r). Both
    /// points to 1e-9 place r on each side: a round of another radius at the corner would move
    /// both.
    fn meets_at(f: &Body, corner: (f64, f64), r: f64, kx: f64, ky: f64) -> bool {
        let (_, vertices) = faces_and_vertices(f);
        let (cx, cy) = corner;
        let d = 1.0 - kx * ky;
        let (t, u) = (r * (1.0 + ky) / d, r * (1.0 + kx) / d);
        let floor = Vec3::new(cx - cx.signum() * t, cy - cy.signum() * u, -2.0);
        let wall = Vec3::new(cx, cy, -2.0 + r);
        vertices.iter().any(|v| v.dist(floor) < 1e-9) && vertices.iter().any(|v| v.dist(wall) < 1e-9)
    }

    /// `meets_at` for the corner at `s` mm along a run of `length` mm taking `law`, where the
    /// run continues both ways from the corner (a closed loop wraps: s = 0 is also s = length).
    fn meets_on_law(f: &Body, corner: ((f64, f64), f64, bool), law: &RadiusSpline, length: f64) -> bool {
        let ((cx, cy), s, x_after) = corner;
        let u = s / length;
        let ahead = slope(law, length, u, true);
        // Away from the corner along the edge before it runs back down the law.
        let behind = if s == 0.0 { -slope(law, length, 1.0, false) } else { -slope(law, length, u, false) };
        let (kx, ky) = if x_after { (ahead, behind) } else { (behind, ahead) };
        meets_at(f, (cx, cy), law.eval(u), kx, ky)
    }

    /// Decision 103 (user case 40): a law on the pocket's floor loop runs once round the loop's
    /// 200 mm from the start corner, each floor edge taking the law over its own 50 mm, so at
    /// every corner both rounds take the law's radius there: 4 at the start, 5, 6 at the
    /// opposite corner, 5 (4 → 6 → 4). The law 4 → 6 round the loop (R40e) meets at 4.5, 5,
    /// 5.5 at the inner corners and wraps at the start, where 6 (the law's end) meets 4 (its
    /// start). Open chains of the same edges: 4 → 6 along +y, -x and -y (150 mm: 4 + 2/3 and
    /// 5 + 1/3 at the inner corners), and 4 → 6 → 4 along +y and -x (100 mm: 6 at the corner
    /// between them).
    #[test]
    fn a_law_round_a_pocket_loop_meets_at_each_corner() {
        let b = pocket();
        let start = Vec3::new(25.0, 25.0, -2.0);
        let law = RadiusSpline::of_points(&[(0.0, 4.0), (0.5, 6.0), (1.0, 4.0)], false).unwrap();
        let f = fillet_variable_spline_along(&b, &FLOOR, start, &law).unwrap();
        for corner in CORNERS {
            assert!(meets_on_law(&f, corner, &law, 200.0), "loop 4 -> 6 -> 4: corner {corner:?} not met at r {}", law.eval(corner.1 / 200.0));
        }
        let rising = RadiusSpline::of_points(&[(0.0, 4.0), (1.0, 6.0)], false).unwrap();
        let wrap = fillet_variable_spline_along(&b, &FLOOR, start, &rising).unwrap();
        for corner in &CORNERS[1..] {
            assert!(meets_on_law(&wrap, *corner, &rising, 200.0), "loop 4 -> 6: corner {corner:?} not met at r {}", rising.eval(corner.1 / 200.0));
        }
        // The start corner: the round along x ends there at 6 up the wall, the one along y at 4.
        let (_, vertices) = faces_and_vertices(&wrap);
        assert!(vertices.iter().any(|v| v.dist(Vec3::new(25.0, 25.0, 4.0)) < 1e-9), "loop 4 -> 6: 6 at the end of the loop");
        let three = fillet_variable_spline_along(&b, &FLOOR[..3], start, &rising).unwrap();
        for corner in &CORNERS[1..3] {
            assert!(meets_on_law(&three, *corner, &rising, 150.0), "chain 4 -> 6: corner {corner:?} not met at r {}", rising.eval(corner.1 / 150.0));
        }
        let two = fillet_variable_spline_along(&b, &FLOOR[..2], start, &law).unwrap();
        assert!(meets_on_law(&two, CORNERS[1], &law, 100.0), "chain 4 -> 6 -> 4 over two edges");
        assert!((law.eval(0.5) - 6.0).abs() < 1e-12);
    }

    /// Decision 103: the law's way round a closed loop and its start come from the geometry and
    /// `start`, never from the order of the picks: the picks in any order make the same body.
    /// The law 4 → 6 (at a quarter of the way) → 4 is not symmetric, so a loop run the other
    /// way, or from another corner, would put 6 elsewhere. The end of the loop meets its start:
    /// both rounds at the start corner take 4, the law's two ends.
    #[test]
    fn a_law_round_a_closed_loop_wraps_whatever_the_pick_order() {
        let b = pocket();
        let start = Vec3::new(25.0, 25.0, -2.0);
        let law = RadiusSpline::of_points(&[(0.0, 4.0), (0.25, 6.0), (1.0, 4.0)], false).unwrap();
        let [a, c, d, e] = FLOOR;
        let orders = [[a, c, d, e], [e, d, c, a], [d, a, e, c], [c, e, a, d]];
        let first = fillet_variable_spline_along(&b, &orders[0], start, &law).unwrap();
        let volume = measure(&first).unwrap().volume;
        let (faces, mut vertices) = faces_and_vertices(&first);
        for corner in CORNERS {
            assert!(meets_on_law(&first, corner, &law, 200.0), "corner {corner:?} not met at r {}", law.eval(corner.1 / 200.0));
        }
        let key = |v: &Vec3| (v.x, v.y, v.z);
        vertices.sort_by(|p, q| key(p).partial_cmp(&key(q)).unwrap());
        for picks in &orders[1..] {
            let f = fillet_variable_spline_along(&b, picks, start, &law).unwrap();
            assert!(rel(measure(&f).unwrap().volume, volume) < 1e-12, "{picks:?}");
            let (other_faces, mut other) = faces_and_vertices(&f);
            assert_eq!(other_faces.len(), faces.len(), "{picks:?}");
            other.sort_by(|p, q| key(p).partial_cmp(&key(q)).unwrap());
            assert_eq!(other.len(), vertices.len());
            assert!(other.iter().zip(&vertices).all(|(p, q)| p.dist(*q) < 1e-9), "{picks:?}");
        }
    }

    /// A constant law round the pocket's floor loop (4 → 4) is the constant round: each floor
    /// edge's section, the square r x r less the quarter disc, of area (1 − π/4) r², is swept
    /// along its 50 mm edge and cut by the 45° mitre planes at both corners, which leaves its
    /// area times the length of its centroid's line between the planes. The centroid lies
    /// r (10 − 3π) / (12 − 3π) from the wall and the floor (the square's r/2 less the quarter
    /// disc's r − 4r/3π, by their areas), so the line is 50 − 2 r (10 − 3π) / (12 − 3π) long. The
    /// block less the pocket is 80 · 80 · 16 − 50 · 50 · 10 = 77400.
    #[test]
    fn a_constant_law_round_a_pocket_loop_is_the_mitred_round() {
        let b = pocket();
        let r = 4.0;
        let pi = std::f64::consts::PI;
        let area = (1.0 - pi / 4.0) * r * r;
        let centroid = r * (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi);
        let want = 77400.0 + 4.0 * area * (50.0 - 2.0 * centroid);
        let law = RadiusSpline::of_points(&[(0.0, r), (1.0, r)], false).unwrap();
        let f = fillet_variable_spline_along(&b, &FLOOR, Vec3::new(25.0, 25.0, -2.0), &law).unwrap();
        let v = measure(&f).unwrap().volume;
        assert!(rel(v, want) < 1e-9, "{v} vs {want}");
        let k = crate::fillet(&b, &FLOOR, r).unwrap();
        assert!(rel(measure(&k).unwrap().volume, want) < 1e-9);
    }

    /// A lone open tangent chain (a box's top front line, the R10 quarter round at its corner
    /// and the side's top line) takes the law as before decision 103: the round along picked
    /// edges is the chain's round, for a constant, a linear and a smooth law (scx refuses some
    /// laws through the quarter round: then both refuse alike), and at least one builds.
    #[test]
    fn a_law_along_a_lone_tangent_chain_is_the_chains_round() {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap();
        let b = crate::fillet(&b, &[Vec3::new(100.0, 0.0, 15.0)], 10.0).unwrap();
        let start = Vec3::new(0.0, 0.0, 30.0);
        let chain = [
            Vec3::new(50.0, 0.0, 30.0),
            Vec3::new(100.0 - 10.0 + 10.0 * std::f64::consts::FRAC_1_SQRT_2, 10.0 - 10.0 * std::f64::consts::FRAC_1_SQRT_2, 30.0),
            Vec3::new(100.0, 30.0, 30.0),
        ];
        let laws = [
            RadiusSpline::of_points(&[(0.0, 2.0), (1.0, 2.0)], false).unwrap(),
            RadiusSpline::of_points(&[(0.0, 2.0), (1.0, 1.0)], false).unwrap(),
            RadiusSpline::of_points(&[(0.0, 2.0), (0.5, 2.5), (1.0, 2.0)], true).unwrap(),
        ];
        let mut built = 0;
        for law in &laws {
            let before = fillet_variable_spline_chain(&b, &chain, start, law);
            let now = fillet_variable_spline_along(&b, &chain, start, law);
            match (before, now) {
                (Ok(x), Ok(y)) => {
                    assert!(rel(measure(&x).unwrap().volume, measure(&y).unwrap().volume) < 1e-12, "{law:?}");
                    assert_eq!(faces_and_vertices(&x).0.len(), faces_and_vertices(&y).0.len(), "{law:?}");
                    built += 1;
                }
                (Err(x), Err(y)) => assert_eq!(x.to_string(), y.to_string(), "{law:?}"),
                (x, y) => panic!("{law:?}: the chain's round and the round along its edges differ: {:?} vs {:?}", x.map(|_| ()), y.map(|_| ())),
            }
        }
        assert!(built > 0, "no law builds along the chain");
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
        use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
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
                let l = dx.det_hypot(dy);
                edge.push((on(p[0].x, p[1].x, p[2].x, p[3].x), on(p[0].y, p[1].y, p[2].y, p[3].y), dx / l, dy / l));
            }
        }
        let mut length = vec![0.0];
        for w in edge.windows(2) {
            length.push(length[length.len() - 1] + (w[1].0 - w[0].0).det_hypot(w[1].1 - w[0].1));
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
