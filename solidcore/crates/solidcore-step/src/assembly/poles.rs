//! Vertices written a little beside a pole of a face they bound (a dome's top point 0.002 mm off
//! its sphere's axis, in a file that states 0.005 mm).
//!
//! At a pole (a sphere's, a cone's apex, a revolution's point on its axis) every angle round the
//! axis is one point, so a seam may end there and a loop may jump a whole turn. Beside it neither
//! holds. Each later step asks for itself whether a vertex is at a pole, at a reach of its own: the
//! seams at the file's accuracy, the pcurves at the much finer accuracy they are fitted to, the
//! record's check finer still. A vertex between two of those reaches was a pole to one step and
//! none to the next: no seam was added and both uses of the one there was went on the same side,
//! so the face was lost and the part came in open.
//!
//! The question is answered once, here, before any of them: a vertex within its accuracy of a pole
//! is the pole. Its accuracy is the larger of what the file states for the part and one and a half
//! times what it states for that vertex ([`Assembly::state_vertex_tolerance`]). The vertex is put
//! on the pole, as a vertex made where an edge passes through a pole is
//! ([`Assembly::split_at_poles`]), and the edges that end at it run to the point of their curves
//! nearest the pole. A vertex farther away than its accuracy is left where it is.
//!
//! The other end of a seam that runs to a pole is settled with it. The check takes a vertex beside
//! a seam for one on it only where it can prove that the seam's edge runs along the seam, and that
//! proof has no answer at a pole, where the surface has no width (`SmFace` Test #36). So a vertex
//! within its accuracy of the seam it ends is put where the seam's curve ends.

use super::seams::axis;
use super::*;
use crate::kernel::CurveNearest;
use std::collections::BTreeSet;

/// The least distance (mm) of a vertex from a pole that is an offset and not the rounding of a
/// written coordinate: such a vertex is at the pole for every step already.
const ROUNDING: f64 = 1e-9;

/// How far a vertex reaches over the tolerance the file states for it alone. That tolerance holds
/// the vertex to the curves of its edges, across them; along them an edge simply ends at the point
/// nearest the vertex. A pole as far from it along the edge as the vertex may lie across it is the
/// square root of two of that tolerance away. It is the margin a vertex's record tolerance has over
/// its gap ([`VERTEX_GAP_MARGIN`]), at which the seams ask the same question, so that no vertex is
/// a pole to them that is none here.
const OWN_TOLERANCE_REACH: f64 = VERTEX_GAP_MARGIN;

/// Steps of the search for the point of a curve nearest a pole, from the end of an edge that lies
/// within a file's accuracy of it.
const STEPS: usize = 16;

/// The pole of `surface` nearest `at` that a vertex there stands for: one within `stated`, what the
/// file states for the part, or within [`OWN_TOLERANCE_REACH`] of `own`, the tolerance it states for
/// that vertex alone (0 where it states none). `None` for a surface without poles, and for a vertex
/// farther from each than its accuracy.
pub fn pole_stood_for(surface: &BSurface, at: [f64; 3], stated: f64, own: f64) -> Option<[f64; 3]> {
    let reach = pole_reach(stated, own);
    let at = Vec3::from(at);
    let poles = axis(surface)?.poles.into_iter().flatten().map(|p| (p.dist(at), p)).filter(|(gap, _)| *gap <= reach);
    poles.min_by(|(a, _), (b, _)| a.total_cmp(b)).map(|(_, p)| [p.x, p.y, p.z])
}

/// How far from a pole a vertex may stand for it ([`pole_stood_for`]).
fn pole_reach(stated: f64, own: f64) -> f64 {
    stated.max((OWN_TOLERANCE_REACH * own).min(MAX_TOLERANCE))
}

/// Whether the closed edge on `curve` over `interval`, its one vertex beside `pole`, lies wholly
/// within the reach of that vertex ([`pole_stood_for`]): the rim of a small face the file keeps there
/// (a cone's tip cut flat), and no edge that passes through the pole. With its vertex on the pole it
/// would go round nothing. A point of the curve beyond the reach shows that it does not; that it
/// does is proved of the whole curve, and a curve that proof can't bound is taken to.
pub fn closed_edge_stays_by(pole: [f64; 3], curve: &BCurve, interval: [f64; 2], stated: f64, own: f64) -> bool {
    let (pole, reach) = (Vec3::from(pole), pole_reach(stated, own) + ROUNDING);
    let middle = CurveEval::new(curve).ok().and_then(|c| c.point(0.5 * (interval[0] + interval[1])));
    middle.is_none_or(|p| p.dist(pole) <= reach)
        && CurveNearest::new(curve, interval).and_then(|mut c| c.farthest(pole)).is_none_or(|far| far <= reach)
}

/// A vertex to put on a pole.
struct Seat {
    pole: Vec3,
    gap: f64,
}

impl Assembly<'_> {
    /// State the accuracy `tolerance` (mm) of vertex `v` alone, where the producer gives one: the
    /// vertex stands for every point within it. One that is not a positive number states nothing,
    /// and no vertex stands for points farther away than a record's tolerance may be.
    pub fn state_vertex_tolerance(&mut self, v: u32, tolerance: f64) {
        if tolerance > 0.0 {
            self.stated_vertices.insert(v, tolerance.min(MAX_TOLERANCE));
        }
    }

    /// Put each vertex that lies within its accuracy of a pole of a face it bounds on the pole,
    /// and the other end of each seam that runs to a pole on the seam (see the module). Returns
    /// how many were moved.
    pub(super) fn seat_vertices_on_poles(&mut self) -> R<usize> {
        Ok(self.seat_on_poles()? + self.seat_on_pole_seams()?)
    }

    fn seat_on_poles(&mut self) -> R<usize> {
        let seats = self.pole_seats()?;
        // One on its pole already has nowhere to go: it is there for its neighbours to ask about.
        let beside: Vec<(u32, &Seat)> = seats.iter().filter(|(_, s)| s.gap > ROUNDING).map(|(v, s)| (*v, s)).collect();
        if beside.is_empty() {
            return Ok(0);
        }
        let mut at: BTreeMap<u32, Vec<(usize, usize)>> = BTreeMap::new();
        for (e, edge) in self.edges.iter().enumerate() {
            for (k, v) in edge.vertices.iter().enumerate() {
                if seats.contains_key(v) {
                    at.entry(*v).or_default().push((e, k));
                }
            }
        }
        let off = self.off_a_face(&seats)?;
        let mut moved = 0;
        for (v, seat) in beside {
            moved += usize::from(self.seat(v, seat, at.get(&v).map_or(&[], Vec::as_slice), &seats, off.contains(&v))?);
        }
        Ok(moved)
    }

    /// The vertices within their accuracy of a pole of a face they bound, those on one already
    /// included, each with the nearest.
    fn pole_seats(&self) -> R<BTreeMap<u32, Seat>> {
        let mut seats: BTreeMap<u32, Seat> = BTreeMap::new();
        for face in &self.faces {
            if axis(&face.surface).is_none_or(|ax| ax.poles.iter().flatten().next().is_none()) {
                continue;
            }
            let mut near = |v: u32| -> R<()> {
                let at = self.vertex_at(v)?;
                let Some(pole) = pole_stood_for(&face.surface, [at.x, at.y, at.z], self.tol.max(self.stated), self.own_tolerance(v)) else {
                    return Ok(());
                };
                let pole = Vec3::from(pole);
                let gap = at.dist(pole);
                if seats.get(&v).is_none_or(|s| gap < s.gap) {
                    seats.insert(v, Seat { pole, gap });
                }
                Ok(())
            };
            for l in &face.loops {
                match l {
                    Bound::Vertex(v) => near(*v)?,
                    Bound::Edges(es) => {
                        for (e, _) in es {
                            for v in self.edges.get(*e as usize).ok_or("edge reference")?.vertices {
                                near(v)?;
                            }
                        }
                    }
                }
            }
        }
        Ok(seats)
    }

    /// Put the vertex at the other end of each edge that a face uses both ways to one of its poles
    /// (the face's seam) at the end of the edge's curve, where it lies within its accuracy of it.
    /// One where two seams end apart (two halves of a ball, their seams drawn a little round from
    /// each other) stays where it is, on one of them or between them: put on the one it could be
    /// farther off the other than that.
    fn seat_on_pole_seams(&mut self) -> R<usize> {
        let mut ends: BTreeMap<u32, (Vec3, f64)> = BTreeMap::new();
        let mut torn: BTreeSet<u32> = BTreeSet::new();
        for face in &self.faces {
            let Some(ax) = axis(&face.surface) else { continue };
            let pole = |p: Vec3| ax.poles.iter().flatten().any(|q| q.dist(p) <= ROUNDING);
            for l in &face.loops {
                let Bound::Edges(es) = l else { continue };
                let back: BTreeSet<u32> = es.iter().filter(|(_, forward)| !forward).map(|(e, _)| *e).collect();
                for (e, _) in es.iter().filter(|(e, forward)| *forward && back.contains(e)) {
                    let edge = self.edges.get(*e as usize).ok_or("edge reference")?;
                    let [a, b] = edge.vertices;
                    let (at_a, at_b) = (pole(self.vertex_at(a)?), pole(self.vertex_at(b)?));
                    let (v, t) = match (at_a, at_b) {
                        (true, false) => (b, edge.interval[1]),
                        (false, true) => (a, edge.interval[0]),
                        _ => continue,
                    };
                    let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                    let Some(end) = curve.point(t) else { continue };
                    let gap = end.dist(self.vertex_at(v)?);
                    if gap <= self.vertex_accuracy(v) && ends.entry(v).or_insert((end, gap)).0.dist(end) > ROUNDING {
                        torn.insert(v);
                    }
                }
            }
        }
        ends.retain(|v, (_, gap)| *gap > ROUNDING && !torn.contains(v));
        if ends.is_empty() {
            return Ok(0);
        }
        // The other edges at the vertex run to their points nearest it too. They and the faces keep
        // it as far off them as it is then and as it was moved.
        let mut covers: BTreeMap<u32, [f64; 2]> = ends.iter().map(|(v, (_, moved))| (*v, [0.0, *moved])).collect();
        for edge in &mut self.edges {
            if !edge.vertices.iter().any(|v| ends.contains_key(v)) {
                continue;
            }
            let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let natural = edge.curve.natural();
            let was = edge.interval;
            let mut run = was;
            for (k, v) in edge.vertices.into_iter().enumerate() {
                let (Some((end, _)), Some([before, after]), Some(from)) = (ends.get(&v), covers.get_mut(&v), was.get(k)) else { continue };
                let at = Vec3::from(self.vertices.get(v as usize).ok_or("vertex reference")?.point);
                *before = before.max(curve.point(*from).ok_or("edge point")?.dist(at));
                let Some((t, gap)) = nearest_from(&curve, natural, was, k, *end) else { continue };
                *after = after.max(gap);
                if let Some(x) = run.get_mut(k) {
                    *x = t;
                }
            }
            let ([from, to], [start, end]) = (was, run);
            // A closed edge stays one whole turn of its curve, from the vertex to itself.
            edge.interval = if edge.vertices.first() == edge.vertices.last() { [start, to + (start - from)] } else { [start, end] };
        }
        for (v, (end, _)) in &ends {
            let [before, after] = covers.get(v).copied().unwrap_or_default();
            self.put(*v, *end, before, after)?;
        }
        Ok(ends.len())
    }

    /// How far from its written point vertex `v` may stand for a pole: what the file states for
    /// the part, and [`OWN_TOLERANCE_REACH`] of what it states for the vertex.
    fn vertex_accuracy(&self, v: u32) -> f64 {
        pole_reach(self.tol.max(self.stated), self.own_tolerance(v))
    }

    fn own_tolerance(&self, v: u32) -> f64 {
        self.stated_vertices.get(&v).copied().unwrap_or(0.0)
    }

    fn vertex_at(&self, v: u32) -> R<Vec3> {
        self.vertices.get(v as usize).map(|x| Vec3::from(x.point)).ok_or_else(|| "vertex reference".to_string())
    }

    /// Put vertex `v` on the pole of `seat`, the edge ends `ends` (edge, end) at it run to the
    /// pole; `off_a_face` says that it also bounds a face without the pole. Left as it is where
    /// that would leave an edge no length (both its vertices beside one pole: a small edge the file
    /// keeps there) or nothing to go round (a closed one all beside the pole: a small face's rim), or
    /// put it farther off a curve than a record's tolerance covers.
    fn seat(&mut self, v: u32, seat: &Seat, ends: &[(usize, usize)], seats: &BTreeMap<u32, Seat>, off_a_face: bool) -> R<bool> {
        let mut intervals: BTreeMap<usize, [f64; 2]> = BTreeMap::new();
        let (at, mut before, mut cover) = (self.vertex_at(v)?, 0.0_f64, 0.0_f64);
        for &(e, k) in ends {
            let edge = self.edges.get(e).ok_or("edge reference")?;
            let [a, b] = edge.vertices;
            let other = if k == 0 { b } else { a };
            if other != v && seats.get(&other).is_some_and(|s| s.pole.dist(seat.pole) <= self.vertex_accuracy(v)) {
                return Ok(false);
            }
            let (stated, own) = (self.tol.max(self.stated), self.own_tolerance(v));
            let pole = [seat.pole.x, seat.pole.y, seat.pole.z];
            if other == v && k == 0 && closed_edge_stays_by(pole, &edge.curve, edge.interval, stated, own) {
                return Ok(false);
            }
            let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let interval = intervals.entry(e).or_insert(edge.interval);
            let end = edge.interval.get(k).and_then(|t| curve.point(*t)).ok_or("edge point")?;
            before = before.max(end.dist(at));
            let Some((t, gap)) = nearest_from(&curve, edge.curve.natural(), *interval, k, seat.pole) else { return Ok(false) };
            if let Some(end) = interval.get_mut(k) {
                *end = t;
            }
            cover = cover.max(gap);
        }
        // A face that does not have this pole keeps the vertex as far off it as it was moved.
        if off_a_face {
            cover = cover.max(seat.gap);
        }
        if !(VERTEX_GAP_MARGIN * cover <= MAX_TOLERANCE) {
            return Ok(false);
        }
        for (e, interval) in intervals {
            if let Some(edge) = self.edges.get_mut(e) {
                edge.interval = interval;
            }
        }
        self.put(v, seat.pole, before, cover)?;
        Ok(true)
    }

    /// Move vertex `v` to `to`. Its tolerance covers `after`, its gap there; one that covered no more
    /// than `before`, its gap where it was, is not kept: a vertex on a pole is held to it, and the
    /// check takes one of a wide tolerance for a defect of its own (`SmBrep` Test #82).
    fn put(&mut self, v: u32, to: Vec3, before: f64, after: f64) -> R<()> {
        let (tol, stated) = (self.tol, self.stated);
        let x = self.vertices.get_mut(v as usize).ok_or("vertex reference")?;
        x.point = [to.x, to.y, to.z];
        // The same gap measured twice is the same to rounding.
        let for_the_gap = x.tolerance <= vertex_cover(before, stated).max(tol) * (1.0 + 1e-9);
        let kept = if for_the_gap { tol } else { x.tolerance };
        x.tolerance = kept.max(vertex_cover(after, stated));
        Ok(())
    }

    /// The vertices of `seats` that also bound a face without their pole.
    fn off_a_face(&self, seats: &BTreeMap<u32, Seat>) -> R<BTreeSet<u32>> {
        let mut off = BTreeSet::new();
        for face in &self.faces {
            let poles: Vec<Vec3> = axis(&face.surface).iter().flat_map(|ax| ax.poles).flatten().collect();
            let mut look = |v: u32| {
                if seats.get(&v).is_some_and(|s| !poles.iter().any(|p| p.dist(s.pole) <= ROUNDING)) {
                    off.insert(v);
                }
            };
            for l in &face.loops {
                match l {
                    Bound::Vertex(v) => look(*v),
                    Bound::Edges(es) => {
                        for (e, _) in es {
                            self.edges.get(*e as usize).ok_or("edge reference")?.vertices.into_iter().for_each(&mut look);
                        }
                    }
                }
            }
        }
        Ok(off)
    }
}

/// The parameter of the point of `curve` nearest `p` beside end `k` of `interval`, and its
/// distance: Newton's steps along the tangent from that end, kept on the curve and in the half
/// of the interval that end belongs to. The end itself where the curve has no tangent or no step
/// brings it nearer; `None` where the end has no point.
fn nearest_from(curve: &CurveEval, natural: brep::Natural, interval: [f64; 2], k: usize, p: Vec3) -> Option<(f64, f64)> {
    let [lo, hi] = interval;
    let middle = 0.5 * (lo + hi);
    let (mut from, mut to) = if k == 0 { (f64::NEG_INFINITY, middle) } else { (middle, f64::INFINITY) };
    if let brep::Natural::Range(a, b) = natural {
        (from, to) = (from.max(a), to.min(b));
    }
    let start = if k == 0 { lo } else { hi };
    let mut best = (start, curve.point(start)?.dist(p));
    for _ in 0..STEPS {
        let Some((at, d)) = curve.derivs(best.0) else { break };
        let t = best.0 + (p - at).dot(d) / d.dot(d);
        // No step where the tangent gives none, or where the end's half of the interval is empty.
        if !(t.is_finite() && from <= to) {
            break;
        }
        let t = t.max(from).min(to);
        let Some(gap) = curve.point(t).map(|x| x.dist(p)) else { break };
        if !(gap < best.1) {
            break;
        }
        best = (t, gap);
    }
    Some(best)
}
