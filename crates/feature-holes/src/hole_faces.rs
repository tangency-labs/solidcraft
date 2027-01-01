//! Every face of each hole of a body, from the walls of its bores ([`hole_faces`]).

use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{Body, face_edge_indices};

use crate::hole_stacks::{Bore, in_line, offset};

/// Faces that turn by no more than this across an edge, in radians (1°), meet smoothly there.
const SMOOTH: f64 = std::f64::consts::PI / 180.0;
/// A face looks to a hole's middle when a step out of it gets nearer by more than this share of the
/// step (a wall by all of it, a floor by nothing), and by the same to within it all round.
const LOOKS_IN: f64 = 0.1;
/// The length of that step, as a share of the hole's diameter.
const STEP: f64 = 1e-3;

/// The faces of each hole of `body`, ascending, from its bores
/// ([`crate::hole_stacks_route::hole_bores`]). From their walls a hole goes on with
///
/// - every face that turns inward: a step, a floor, a drill point;
/// - from one of its sides, a face that turns outward but still looks to the hole's middle: a
///   countersink, the sides of a keyway;
/// - from one of its sides, every face that goes on smoothly: the flat sides of a slot, a round at the
///   floor or the mouth, and from a round the floor it runs into, but not the face a mouth starts on;
/// - the next hole on the same line, as the hole under a counterbore.
///
/// So it ends at the edge of its mouth. Bores that share a floor are one hole.
#[must_use]
pub fn hole_faces(body: &Body, bores: &[Bore]) -> Vec<Vec<usize>> {
    let walk = Walk { body, query: Query::of(body), accept: (body.ray_tolerance().max(body.size() * 1e-9) * 10.0).max(1e-9) };
    let wall_of: BTreeMap<usize, &Bore> = bores.iter().flat_map(|b| b.faces.iter().map(move |f| (*f, b))).collect();
    let mut holes: Vec<BTreeSet<usize>> = Vec::new();
    // The hole each face is in, and the bore it was reached from.
    let mut found: BTreeMap<usize, (usize, &Bore)> = BTreeMap::new();
    // Narrowest first: a round between two bores is the mouth of the narrower one.
    let mut narrowest_first: Vec<&Bore> = bores.iter().collect();
    narrowest_first.sort_by(|a, b| a.d.total_cmp(&b.d));
    for bore in narrowest_first {
        if bore.faces.iter().all(|f| found.contains_key(f)) {
            continue;
        }
        let mut hole: BTreeMap<usize, &Bore> = bore.faces.iter().map(|f| (*f, bore)).collect();
        let mut open: Vec<(usize, &Bore, bool)> = bore.faces.iter().map(|f| (*f, bore, true)).collect();
        while let Some((face, bore, side)) = open.pop() {
            for edge in face_edge_indices(body, face) {
                for next in walk.query.edge_faces(edge) {
                    if hole.contains_key(&next) {
                        continue;
                    }
                    let other = found.get(&next).map(|(_, bore)| *bore).or_else(|| wall_of.get(&next).copied());
                    let Some(next_side) = walk.goes_on(bore, (face, side), edge, next, other) else { continue };
                    let (bore, side) = wall_of.get(&next).map_or((bore, next_side), |own| (*own, true));
                    hole.insert(next, bore);
                    open.push((next, bore, side));
                }
            }
        }
        // What an earlier bore reached too is one hole with this one.
        let met: BTreeSet<usize> = hole.keys().filter_map(|f| found.get(f).map(|(i, _)| *i)).collect();
        found.extend(hole.iter().map(|(f, bore)| (*f, (holes.len(), *bore))));
        let mut faces: BTreeSet<usize> = hole.into_keys().collect();
        for i in met {
            if let Some(other) = holes.get_mut(i) {
                faces.append(other);
            }
        }
        for f in &faces {
            if let Some((i, _)) = found.get_mut(f) {
                *i = holes.len();
            }
        }
        holes.push(faces);
    }
    holes.into_iter().filter(|h| !h.is_empty()).map(|h| h.into_iter().collect()).collect()
}

/// What the walk from face to face asks of the body.
struct Walk<'a> {
    body: &'a Body,
    query: Query<'a>,
    /// How near a point is to what it lies on, in mm.
    accept: f64,
}

impl Walk<'_> {
    /// Whether the hole of `bore` goes on from one of its faces over `edge` to `next`, and if so
    /// whether `next` is a side of it (a floor or a step is none). `side` tells that of the face it
    /// comes from; `other` is the bore `next` is a wall of or was reached from before.
    fn goes_on(&self, bore: &Bore, (face, side): (usize, bool), edge: usize, next: usize, other: Option<&Bore>) -> Option<bool> {
        if other.is_some_and(|other| in_line(bore, other)) {
            return Some(self.looks_in(bore, next, edge));
        }
        if let Some(outward) = self.query.sharp_edge_side(edge, SMOOTH, self.accept) {
            let looks_in = (!outward || side && other.is_none()) && self.looks_in(bore, next, edge);
            return (!outward || looks_in).then_some(looks_in);
        }
        // The curve two round faces cross at is traced, with no direction to tell the side from: the
        // floor of a hole stays within it, the face a hole opens into does not.
        if self.at(edge, 0.5).is_none() {
            return (!self.reaches_past(bore, next, edge)).then_some(false);
        }
        if !side {
            return None;
        }
        if self.looks_in(bore, next, edge) {
            return other.is_none().then_some(true);
        }
        // From a round on into what it joins the hole to: inward is the floor, outward the face beyond.
        self.reaches_past(bore, face, edge).then_some(false)
    }

    /// The point of `edge` at the share `s` of its length; `None` on a traced curve.
    fn at(&self, edge: usize, s: f64) -> Option<Vec3> {
        let [a, b] = self.query.edge_interval(edge)?;
        self.query.edge_at(edge, a + (b - a) * s).map(|(p, _)| p)
    }

    /// Whether `face` looks to the middle of the hole at its edge `edge`, as its sides do. A sloping
    /// face or the wall of another bore, which a hole can start on, looks there more in one place of
    /// the edge than in another.
    fn looks_in(&self, bore: &Bore, face: usize, edge: usize) -> bool {
        let step = bore.d * STEP;
        let nearer = |i: u32| {
            let p = self.at(edge, (f64::from(i) + 0.1) / 8.0)?;
            let normal = self.query.face_normal(face, self.query.face_uv(face, p, self.accept)?)?;
            Some((offset(p, bore.axis, bore) - offset(p + normal * step, bore.axis, bore)) / step)
        };
        let Some(all) = (0..8).map(nearer).collect::<Option<Vec<f64>>>() else { return false };
        let (least, most) = all.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
        least > LOOKS_IN && most - least < LOOKS_IN
    }

    /// Whether `face` has an edge that gets farther from the middle of the hole than its edge `edge`.
    fn reaches_past(&self, bore: &Bore, face: usize, edge: usize) -> bool {
        let reach = |edge: usize| {
            let points = self.query.edge_points(edge, self.body.size()).unwrap_or_default();
            points.into_iter().map(|(_, p)| offset(p, bore.axis, bore)).fold(0.0, f64::max)
        };
        let limit = reach(edge) + self.accept;
        face_edge_indices(self.body, face).into_iter().any(|e| reach(e) > limit)
    }
}
