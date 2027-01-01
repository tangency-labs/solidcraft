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
//! is the pole. Its accuracy is the larger of what the file states for the part and what it states
//! for that vertex ([`Assembly::state_vertex_tolerance`]). The vertex is put on the pole, as a
//! vertex made where an edge passes through a pole is ([`Assembly::split_at_poles`]), and the edges
//! that end at it run to the point of their curves nearest the pole. A vertex farther away than its
//! accuracy is left where it is.
//!
//! The other end of a seam that runs to a pole is settled with it. The check takes a vertex beside
//! a seam for one on it only where it can prove that the seam's edge runs along the seam, and that
//! proof has no answer at a pole, where the surface has no width (`SmFace` Test #36). So a vertex
//! within its accuracy of the seam it ends is put where the seam's curve ends.

use super::seams::axis;
use super::*;

/// The least distance (mm) of a vertex from a pole that is an offset and not the rounding of a
/// written coordinate: such a vertex is at the pole for every step already.
const ROUNDING: f64 = 1e-9;

/// Steps of the search for the point of a curve nearest a pole, from the end of an edge that lies
/// within a file's accuracy of it.
const STEPS: usize = 16;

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
        if seats.is_empty() {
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
        let mut moved = 0;
        for (v, seat) in &seats {
            moved += usize::from(self.seat(*v, seat, at.get(v).map_or(&[], Vec::as_slice), &seats)?);
        }
        Ok(moved)
    }

    /// The vertices within their accuracy of a pole of a face they bound, each with the nearest.
    fn pole_seats(&self) -> R<BTreeMap<u32, Seat>> {
        let mut seats: BTreeMap<u32, Seat> = BTreeMap::new();
        for face in &self.faces {
            let Some(ax) = axis(&face.surface) else { continue };
            for pole in ax.poles.iter().flatten() {
                let mut near = |v: u32| -> R<()> {
                    let gap = self.vertex_at(v)?.dist(*pole);
                    if gap <= self.vertex_accuracy(v) && seats.get(&v).is_none_or(|s| gap < s.gap) {
                        seats.insert(v, Seat { pole: *pole, gap });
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
        }
        seats.retain(|_, s| s.gap > ROUNDING);
        Ok(seats)
    }

    /// Put the vertex at the other end of each edge that a face uses both ways to one of its poles
    /// (the face's seam) at the end of the edge's curve, where it lies within its accuracy of it.
    fn seat_on_pole_seams(&mut self) -> R<usize> {
        let mut ends: BTreeMap<u32, (Vec3, f64)> = BTreeMap::new();
        for face in &self.faces {
            let Some(ax) = axis(&face.surface) else { continue };
            let pole = |p: Vec3| ax.poles.iter().flatten().any(|q| q.dist(p) <= ROUNDING);
            for l in &face.loops {
                let Bound::Edges(es) = l else { continue };
                for (e, forward) in es {
                    if !forward || !es.contains(&(*e, false)) {
                        continue;
                    }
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
                    if gap > ROUNDING && gap <= self.vertex_accuracy(v) {
                        ends.entry(v).or_insert((end, gap));
                    }
                }
            }
        }
        for (v, (end, moved)) in &ends {
            // The other edges and faces at the vertex keep it as far off them as it was and as it
            // was moved.
            let mut cover: f64 = 0.0;
            for edge in self.edges.iter().filter(|e| e.vertices.contains(v)) {
                let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                for (t, x) in edge.interval.into_iter().zip(edge.vertices) {
                    if x == *v {
                        cover = cover.max(curve.point(t).ok_or("edge point")?.dist(*end));
                    }
                }
            }
            let stated = self.stated;
            let x = self.vertices.get_mut(*v as usize).ok_or("vertex reference")?;
            x.point = [end.x, end.y, end.z];
            x.tolerance = x.tolerance.max(vertex_cover(cover.max(*moved), stated));
        }
        Ok(ends.len())
    }

    /// How far from its written point vertex `v` may stand for a point.
    fn vertex_accuracy(&self, v: u32) -> f64 {
        self.tol.max(self.stated).max(self.stated_vertices.get(&v).copied().unwrap_or(0.0))
    }

    fn vertex_at(&self, v: u32) -> R<Vec3> {
        self.vertices.get(v as usize).map(|x| Vec3::from(x.point)).ok_or_else(|| "vertex reference".to_string())
    }

    /// Put vertex `v` on the pole of `seat`, the edge ends `ends` (edge, end) at it run to the
    /// pole. Left as it is where that would leave an edge no length (both its vertices beside one
    /// pole: a small edge the file keeps there), or put it farther off a curve than a record's
    /// tolerance covers.
    fn seat(&mut self, v: u32, seat: &Seat, ends: &[(usize, usize)], seats: &BTreeMap<u32, Seat>) -> R<bool> {
        let mut intervals: BTreeMap<usize, [f64; 2]> = BTreeMap::new();
        let mut cover: f64 = 0.0;
        for &(e, k) in ends {
            let edge = self.edges.get(e).ok_or("edge reference")?;
            let [a, b] = edge.vertices;
            let other = if k == 0 { b } else { a };
            if other != v && seats.get(&other).is_some_and(|s| s.pole.dist(seat.pole) <= self.vertex_accuracy(v)) {
                return Ok(false);
            }
            let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let interval = intervals.entry(e).or_insert(edge.interval);
            let Some((t, gap)) = nearest_from(&curve, edge.curve.natural(), *interval, k, seat.pole) else { return Ok(false) };
            if let Some(end) = interval.get_mut(k) {
                *end = t;
            }
            cover = cover.max(gap);
        }
        // A face that does not have this pole keeps the vertex as far off it as it was moved.
        if self.bounds_a_face_without(v, seat.pole)? {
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
        let stated = self.stated;
        let x = self.vertices.get_mut(v as usize).ok_or("vertex reference")?;
        x.point = [seat.pole.x, seat.pole.y, seat.pole.z];
        x.tolerance = x.tolerance.max(vertex_cover(cover, stated));
        Ok(true)
    }

    /// Whether `v` bounds a face that has no pole at `pole`.
    fn bounds_a_face_without(&self, v: u32, pole: Vec3) -> R<bool> {
        for face in &self.faces {
            let mut bounds = false;
            for l in &face.loops {
                match l {
                    Bound::Vertex(x) => bounds |= *x == v,
                    Bound::Edges(es) => {
                        for (e, _) in es {
                            bounds |= self.edges.get(*e as usize).ok_or("edge reference")?.vertices.contains(&v);
                        }
                    }
                }
            }
            if bounds && !axis(&face.surface).is_some_and(|ax| ax.poles.iter().flatten().any(|p| p.dist(pole) <= ROUNDING)) {
                return Ok(true);
            }
        }
        Ok(false)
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
        let t = (best.0 + (p - at).dot(d) / d.dot(d)).clamp(from, to);
        let Some(gap) = t.is_finite().then(|| curve.point(t)).flatten().map(|x| x.dist(p)) else { break };
        if !(gap < best.1) {
            break;
        }
        best = (t, gap);
    }
    Some(best)
}
