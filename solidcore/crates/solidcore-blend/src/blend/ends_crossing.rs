//! Whether concave rounds on runs of edges apart from each other cross at an opening their runs
//! end at, read from the body before anything is built.
//!
//! Not upstream (solidcore's; tangency-labs/solidcraft#42849). The foot of a pocket with a round
//! end is in two runs where a bore along the pocket's floor cuts it: each run ends on the bore,
//! and one face, the pocket's end wall, lies beside both. Between the two ends that face S is
//! bounded by the bore's edge, and the contact line of each round on S ends on it:
//! ```text
//!        S          rail A \   / rail B            rail B \ / rail A
//!                           \ /                            X
//!      ------- va ==========*=*========= vb ----   va ====*=*==== vb
//!       run A       the opening's edge     run B     they cross
//! ```
//! Each end is laid out on the edges the body has, so neither can end on the other round. Whether
//! they pass each other is a matter of the geometry alone. The ball that touches S at a point p
//! of the opening's edge and the other face G of a run has a radius that is zero at the run's end
//! and grows away from it, and the round's contact line passes the points where it is less than
//! the round's own ([`ball_off`], as the End itself is judged). Walked from each end, that is as
//! far as each round reaches, and the rounds cross where the two reaches overlap.
//!
//! Two rounds too wide for the face between them (the floor of a slot) cross at both ends of it
//! and all the way between: nothing is left of the face, which is another case, and is not
//! this one. So two runs with a crossing at every pair of ends they share, of two or more, have
//! none here.

use crate::blend::blend_corner::end::ball_off;
use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// How many times a stretch of an edge is halved to find a point on it: to the last digits of
/// its parameter.
const HALVINGS: usize = 60;

/// How far under the radius at which two rounds just meet the size named as fitting is, in
/// tolerances of the body: the margin of the End's own fits.
const FIT_MARGIN: f64 = 1000.0;

/// A place where the rounds of two runs cross at their ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndsCrossing {
    /// The point of the opening's edge where one ball touches the faces of both runs.
    pub at: Point3,
    /// The radius of that ball less the fit margin: rounds of one radius up to it do not cross
    /// here.
    pub apart_up_to: f64,
}

/// The free end of a run: its vertex, the picked edge that ends there by its place in the picks,
/// and the run.
#[derive(Clone, Copy)]
struct End {
    vertex: VertexId,
    pick: usize,
    run: usize,
}

/// Two free ends of different runs with one face beside both, and that face's edges from the
/// first to the second, none of them picked: each with whether it is walked from its start.
struct Opening {
    ends: [End; 2],
    face: FaceId,
    path: Vec<(EdgeId, bool)>,
}

/// The places in `ends` of the edges with these end vertices, in runs: two edges with a common
/// vertex are in one run. In the order of each run's first edge.
#[must_use]
pub fn runs(ends: &[[Option<VertexId>; 2]]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, own) in ends.iter().enumerate() {
        let meets = |run: &Vec<usize>| {
            run.iter()
                .filter_map(|&j| ends.get(j))
                .flatten()
                .flatten()
                .any(|v| own.contains(&Some(*v)))
        };
        let (met, mut apart): (Vec<_>, Vec<_>) = out.into_iter().partition(meets);
        let mut run: Vec<usize> = met.into_iter().flatten().collect();
        run.push(i);
        run.sort_unstable();
        apart.push(run);
        out = apart;
    }
    out.sort_unstable();
    out
}

/// The end vertices of each of `picks`.
///
/// # Errors
/// Those of the topology lookups.
pub fn ends_of(b: &Brep, picks: &[EdgeId]) -> Result<Vec<[Option<VertexId>; 2]>> {
    picks
        .iter()
        .map(|&e| edge::start_end_vertices(b, e).map(|(s, t)| [s, t]))
        .collect()
}

/// The openings between the runs of `picks`, read from the topology alone.
/// None on a sheet: it has no material for a round to add to or a face to look out of.
fn openings(b: &Brep, picks: &[EdgeId]) -> Result<Vec<Opening>> {
    let at = ends_of(b, picks)?;
    let runs = runs(&at);
    if runs.len() < 2 || !is_manifold_solid(b)? {
        return Ok(Vec::new());
    }
    let mut free = Vec::new();
    for (run, members) in runs.iter().enumerate() {
        for &pick in members {
            for vertex in at.get(pick).into_iter().flatten().flatten().copied() {
                if at.iter().flatten().filter(|&&v| v == Some(vertex)).count() == 1 {
                    free.push(End { vertex, pick, run });
                }
            }
        }
    }
    let mut out = Vec::new();
    for (i, &from) in free.iter().enumerate() {
        let Some(&e) = picks.get(from.pick) else {
            continue;
        };
        for face in edge::faces(b, e, None)? {
            let bounds = face_p4::edges(b, face, None, false, None)?;
            let Some((path, last)) = walk(b, picks, &bounds, from.vertex)? else {
                continue;
            };
            // each opening once, from the end that comes first
            for &to in free.iter().skip(i + 1) {
                let beside = picks.get(to.pick).is_some_and(|e| bounds.contains(e));
                if to.vertex == last && to.run != from.run && beside {
                    out.push(Opening {
                        ends: [from, to],
                        face,
                        path: path.clone(),
                    });
                }
            }
        }
    }
    Ok(out)
}

/// The way from `from` along the edges `bounds` of a face that are not picked, to the first
/// vertex a picked one of them ends at, and that vertex; `None` where it forks, stops or comes
/// back.
#[allow(clippy::type_complexity)]
fn walk(
    b: &Brep,
    picks: &[EdgeId],
    bounds: &[EdgeId],
    from: VertexId,
) -> Result<Option<(Vec<(EdgeId, bool)>, VertexId)>> {
    let mut path: Vec<(EdgeId, bool)> = Vec::new();
    let mut here = from;
    while path.len() < bounds.len() {
        let around = vertex::edges(b, here, None)?;
        let mut on = around
            .iter()
            .filter(|&&e| bounds.contains(&e) && !picks.contains(&e))
            .filter(|&&e| path.last().is_none_or(|&(last, _)| last != e));
        let (Some(&next), None) = (on.next(), on.next()) else {
            return Ok(None);
        };
        let (forward, there) = match edge::start_end_vertices(b, next)? {
            (Some(s), Some(t)) if s == here && t != here => (true, t),
            (Some(s), Some(t)) if t == here && s != here => (false, s),
            _ => return Ok(None),
        };
        path.push((next, forward));
        if there == from {
            return Ok(None);
        }
        let ends = vertex::edges(b, there, None)?
            .iter()
            .any(|e| bounds.contains(e) && picks.contains(e));
        if ends {
            return Ok(Some((path, there)));
        }
        here = there;
    }
    Ok(None)
}

/// Whether [`crossing`] may find one for `picks`, read from the topology alone: a caller asks
/// this before it copies the body.
///
/// # Errors
/// Those of the topology lookups; a cancellation.
pub fn may_apply(k: &Kernel, b: &Brep, picks: &[EdgeId]) -> Result<bool> {
    k.check_cancelled("ends_crossing")?;
    Ok(!openings(b, picks)?.is_empty())
}

impl Opening {
    /// How long the way is, each of its edges one.
    #[allow(clippy::cast_precision_loss, reason = "a face's edges are few")]
    fn length(&self) -> f64 {
        self.path.len() as f64
    }

    /// The point `s` along the way, the whole part of `s` its edge and the rest how far along
    /// that, and the radius of the ball that touches the face there and the other face `other`:
    /// at most `cap`.
    fn ball(
        &self,
        k: &Kernel,
        b: &mut Brep,
        s: f64,
        other: FaceId,
        cap: f64,
    ) -> Result<Option<(Point3, f64)>> {
        let mut left = s;
        for (i, &(e, forward)) in self.path.iter().enumerate() {
            if left > 1.0 && i + 1 < self.path.len() {
                left -= 1.0;
                continue;
            }
            let along = if forward { left } else { 1.0 - left };
            let t = b.edge(e)?.interval.evaluate(along);
            let (Some(u), Some(curve)) = (
                edge::edgeuse_of_face(b, e, Some(self.face))?,
                edge::curve(b, e)?,
            ) else {
                return Ok(None);
            };
            let p = curve.evaluate_point(k, t)?;
            let (_, out) = outward(k, b, u, t)?;
            let Some((on, _, radius)) = ball_off(k, b, p, out, other, cap)? else {
                return Ok(None);
            };
            return Ok(Some((p, if on { 0.0 } else { radius })));
        }
        Ok(None)
    }

    /// How far along the way the round of radius `size` of the end `which`, against `other`,
    /// reaches from its end; `None` where it reaches past the whole of it.
    fn reach(
        &self,
        k: &Kernel,
        b: &mut Brep,
        which: usize,
        other: FaceId,
        size: f64,
    ) -> Result<Option<f64>> {
        let whole = self.length();
        let place = |walked: f64| if which == 0 { walked } else { whole - walked };
        let mut near = 0.0;
        while near < whole {
            let far = near + 1.0;
            let Some((_, radius)) = self.ball(k, b, place(far), other, size)? else {
                return Ok(None);
            };
            if radius < size {
                near = far;
                continue;
            }
            let (mut lo, mut hi) = (near, far);
            for _ in 0..HALVINGS {
                let mid = 0.5 * (lo + hi);
                match self.ball(k, b, place(mid), other, size)? {
                    Some((_, radius)) if radius < size => lo = mid,
                    Some(_) => hi = mid,
                    None => return Ok(None),
                }
            }
            return Ok(Some(place(0.5 * (lo + hi))));
        }
        Ok(None)
    }

    /// Where the rounds of `each` on `picks` cross here; `None` where they do not, by more than
    /// the body's tolerance, or where one reaches past the other's end.
    fn crossing(
        &self,
        k: &Kernel,
        b: &mut Brep,
        picks: &[EdgeId],
        each: &[f64],
    ) -> Result<Option<EndsCrossing>> {
        let mut sides = Vec::new();
        for (which, end) in self.ends.iter().enumerate() {
            let (Some(&e), Some(&size)) = (picks.get(end.pick), each.get(end.pick)) else {
                return Ok(None);
            };
            let faces = edge::faces(b, e, None)?;
            let Some(&other) = faces.iter().find(|&&f| f != self.face) else {
                return Ok(None);
            };
            let Some(reach) = self.reach(k, b, which, other, size)? else {
                return Ok(None);
            };
            sides.push((other, size, reach));
        }
        let &[(g, first, to), (h, second, from)] = sides.as_slice() else {
            return Ok(None);
        };
        if to <= from {
            return Ok(None);
        }
        let (Some((p, _)), Some((q, _))) = (
            self.ball(k, b, from, h, second)?,
            self.ball(k, b, to, g, first)?,
        ) else {
            return Ok(None);
        };
        if p.distance(q) <= b.tolerance() {
            return Ok(None);
        }
        // the two balls are one size somewhere between the reaches of rounds of the larger radius,
        // the first ball growing and the second shrinking; what rounds of two radii overlap in
        // need not hold that point
        let cap = first.max(second);
        let mut lo = self.reach(k, b, 1, h, cap)?.unwrap_or(0.0);
        let mut hi = self
            .reach(k, b, 0, g, cap)?
            .unwrap_or_else(|| self.length());
        let mut met = None;
        for _ in 0..HALVINGS {
            let mid = 0.5 * (lo + hi);
            let (Some((at, one)), Some((_, two))) =
                (self.ball(k, b, mid, g, cap)?, self.ball(k, b, mid, h, cap)?)
            else {
                return Ok(None);
            };
            met = Some((at, one.max(two)));
            if one < two {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let margin = FIT_MARGIN * b.tolerance();
        Ok(met.map(|(at, radius)| EndsCrossing {
            at,
            apart_up_to: (radius - margin).max(0.0),
        }))
    }
}

/// The first crossing of the rounds of `each` on the concave edges `picks` at an opening between
/// two runs of them, as the module's note says; `None` where there is none, or an edge is not
/// concave.
///
/// # Errors
/// The kernel's from the topology lookups and the evaluations; a cancellation.
pub fn crossing(
    k: &Kernel,
    b: &mut Brep,
    picks: &[EdgeId],
    each: &[f64],
) -> Result<Option<EndsCrossing>> {
    let openings = openings(b, picks)?;
    if openings.is_empty() {
        return Ok(None);
    }
    for &e in picks {
        if !is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    let mut found = Vec::new();
    for opening in &openings {
        k.check_cancelled("ends_crossing")?;
        let [one, two] = opening.ends;
        let between = [one.run.min(two.run), one.run.max(two.run)];
        found.push((between, opening.crossing(k, b, picks, each)?));
    }
    Ok(found.iter().find_map(|&(between, crossing)| {
        let mut shared = found.iter().filter(|(runs, _)| *runs == between);
        let parts = shared.clone().count() < 2 || shared.any(|(_, c)| c.is_none());
        crossing.filter(|_| parts)
    }))
}
