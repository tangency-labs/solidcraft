//! The size a reduced round was saved with. A fillet with `fit: reduce` gets the largest radius
//! that builds, which is this version's to find: another version may build a larger one. A design
//! another version saved holds the radii it used in its model cache, with the bodies it rounded.
//! Reading the file puts both on the fillet ([`Document::keep_saved_radii`]): each edge's radius
//! and the shape of the edge and of the faces beside it. While the fillet rounds edges of that
//! same shape it keeps those radii, so what was made on it after still fits, whatever this
//! version could build. Where the shape is another (an earlier step or a parameter changed it, or
//! another configuration row is active) the radius is solved for as a new fillet's is, and the
//! shape coming back brings the saved radii back.
use std::collections::BTreeMap;

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::{self as kernel, Body};

use crate::expr::Kind;
use crate::{Document, FeatureKind, FilletFit, FilletStyle};

/// The least radius a saved size is taken at (mm).
const LEAST: f64 = 1e-6;
/// How far apart two lengths (mm), or two cosines, of one shape may be: over what two builds'
/// rounding differs by, far under an edit.
const SAME: f64 = 1e-6;
/// And how far apart relative to their size: a face's area is held to this part of itself.
const SAME_PART: f64 = 1e-8;
/// How many shapes a fillet's radii are kept for: one is added each time another version opens a
/// design saved with another shape of the round (another row active). The oldest go first.
const MOST: usize = 16;

/// The radii a reduced fillet was saved with, and what it rounded then.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedRadii {
    /// The radius the fillet asked for then (mm).
    pub asked: f64,
    /// Each edge it rounded.
    pub edges: Vec<SavedRound>,
}

/// One edge a reduced fillet was saved with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedRound {
    /// The radius it got (mm).
    pub radius: f64,
    /// The middle of the edge: which of two edges of the same shape this is.
    pub at: [f64; 3],
    pub shape: RoundedShape,
}

/// The shape of a rounded edge and the faces beside it, wherever they lie: a round moved with its
/// body is the same round.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoundedShape {
    /// From the edge's middle to its two ends (mm), the nearer first.
    pub ends: [f64; 2],
    /// The cosine of the angle between the two faces' normals at the edge's middle.
    pub turn: f64,
    /// The faces beside the edge.
    pub faces: Vec<BesideFace>,
}

/// A face beside a rounded edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BesideFace {
    /// Its area (mm²).
    pub area: f64,
    /// From the rounded edge's middle to its centroid (mm).
    pub centre: f64,
    /// How many edges bound it, and how far their middles are from the rounded edge's (mm), as
    /// the mean and the mean of the squares' root.
    pub rim: (usize, f64, f64),
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME + SAME_PART * a.abs().max(b.abs())
}

impl BesideFace {
    fn same(&self, other: &Self) -> bool {
        self.rim.0 == other.rim.0
            && near(self.area, other.area)
            && near(self.centre, other.centre)
            && near(self.rim.1, other.rim.1)
            && near(self.rim.2, other.rim.2)
    }
}

impl RoundedShape {
    fn same(&self, other: &Self) -> bool {
        let faces = match (self.faces.as_slice(), other.faces.as_slice()) {
            ([a, b], [c, d]) => (a.same(c) && b.same(d)) || (a.same(d) && b.same(c)),
            ([a], [b]) => a.same(b),
            _ => false,
        };
        faces && near(self.ends[0], other.ends[0]) && near(self.ends[1], other.ends[1]) && near(self.turn, other.turn)
    }
}

/// The middle and the shape of each edge of `body` that `picks` take, in their order; `None`
/// where one of them cannot be read. A stopped evaluation passes up.
pub(crate) fn rounded_shapes(body: &Body, picks: &[Vec3]) -> crate::Result<Option<Vec<(Vec3, RoundedShape)>>> {
    let read = || -> kernel::Result<Option<Vec<(Vec3, RoundedShape)>>> {
        if body.is_mesh() {
            return Ok(None);
        }
        let (edges, middles) = (kernel::blend_edges(body, picks)?, kernel::blend_edge_middles(body, picks)?);
        let (topology, query) = (body.topology(), kernel::query::Query::of(body));
        let mut shapes = Vec::with_capacity(edges.len());
        for (&edge, &at) in edges.iter().zip(&middles) {
            let Some([t0, t1]) = query.edge_interval(edge) else { return Ok(None) };
            let (Some((a, _)), Some((b, _))) = (query.edge_at(edge, t0), query.edge_at(edge, t1)) else { return Ok(None) };
            let mut ends = [at.dist(a), at.dist(b)];
            ends.sort_by(f64::total_cmp);
            let mut beside = topology.edge_faces(edge);
            beside.dedup();
            let (mut faces, mut normals) = (Vec::new(), Vec::new());
            for &face in &beside {
                let Some((area, centre)) = body.face_centroid(face)? else { return Ok(None) };
                let Some(normal) = body.face_normal_at(face, at)? else { return Ok(None) };
                normals.push(normal);
                let (mut n, mut sum, mut squares) = (0usize, 0.0, 0.0);
                for e in topology.face_edge_loops(face).into_iter().flatten().flatten().map(|(e, _)| e) {
                    let Some(middle) = usize::try_from(e).ok().map(|e| kernel::edge_middle(body, e)).transpose()?.flatten() else { return Ok(None) };
                    let d = at.dist(middle);
                    n += 1;
                    sum += d;
                    squares += d * d;
                }
                #[allow(clippy::cast_precision_loss)]
                let count = n.max(1) as f64;
                faces.push(BesideFace { area, centre: at.dist(centre), rim: (n, sum / count, (squares / count).sqrt()) });
            }
            let turn = match normals.as_slice() {
                [a, b] => cad_geom::vector::dot((*a).into(), (*b).into()),
                _ => 1.0,
            };
            let shape = RoundedShape { ends, turn, faces };
            if !shape.sound() || !(at.x.is_finite() && at.y.is_finite() && at.z.is_finite()) {
                return Ok(None);
            }
            shapes.push((at, shape));
        }
        Ok(Some(shapes))
    };
    match read() {
        Ok(shapes) => Ok(shapes),
        Err(e) if kernel::watch::cancelled() || crate::progress::cancelled() => Err(e.into()),
        Err(e) => {
            log::info!("the shape of a rounded edge cannot be read: {e}");
            Ok(None)
        }
    }
}

impl RoundedShape {
    /// Whether every number is one: JSON has no other, and a file can hold anything.
    fn sound(&self) -> bool {
        let faces = self.faces.iter().flat_map(|f| [f.area, f.centre, f.rim.1, f.rim.2]);
        !self.faces.is_empty() && self.ends.iter().copied().chain([self.turn]).chain(faces).all(f64::is_finite)
    }
}

impl SavedRadii {
    /// `edges` for a fillet asking for `asked`; `None` unless they are sizes a reduced round can
    /// have, at least one of them reduced.
    fn new(asked: f64, edges: Vec<SavedRound>) -> Option<Self> {
        let saved = SavedRadii { asked, edges };
        saved.sound().then_some(saved)
    }

    /// Whether these are sizes a reduced round can have: a file can hold anything.
    fn sound(&self) -> bool {
        self.asked.is_finite()
            && self.edges.iter().all(|e| e.radius > LEAST && e.radius <= self.asked && e.shape.sound())
            && self.edges.iter().any(|e| e.radius < self.asked)
    }

    /// The radius of each edge of `now` (its middle and shape), where every one of them is an
    /// edge these radii were saved for, each taken once: of several of its shape, the nearest.
    fn radii_for(&self, now: &[(Vec3, RoundedShape)]) -> Option<Vec<f64>> {
        let mut free: Vec<&SavedRound> = self.edges.iter().collect();
        now.iter()
            .map(|(at, shape)| {
                let nearest = free
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.shape.same(shape))
                    .min_by(|(_, a), (_, b)| at.dist(Vec3::from(a.at)).total_cmp(&at.dist(Vec3::from(b.at))))
                    .map(|(i, _)| i)?;
                Some(free.swap_remove(nearest).radius)
            })
            .collect()
    }

    /// The radii `saved` has for a fillet of `edges` edges in all asking for `asked`, on the body
    /// whose edges are `now`: the newest whose shape is theirs.
    pub(crate) fn held(saved: &[Self], asked: f64, edges: usize, now: &[(Vec3, RoundedShape)]) -> Option<Vec<f64>> {
        let for_it = |s: &&Self| (s.asked - asked).abs() <= 1e-9 * asked.abs() && s.edges.len() == edges && s.sound();
        saved.iter().rev().filter(for_it).find_map(|s| s.radii_for(now))
    }

    /// The least and the greatest radius they hold.
    pub(crate) fn range(&self) -> (f64, f64) {
        self.edges.iter().fold((f64::INFINITY, 0.0), |(lo, hi), e| (lo.min(e.radius), hi.max(e.radius)))
    }

    /// Whether `self` was saved for the same round as `other`.
    fn same_round(&self, other: &Self) -> bool {
        let now: Vec<(Vec3, RoundedShape)> = other.edges.iter().map(|e| (Vec3::from(e.at), e.shape.clone())).collect();
        self.asked.to_bits() == other.asked.to_bits() && self.edges.len() == now.len() && self.radii_for(&now).is_some()
    }
}

/// A fillet's radii as a saved model's records hold them.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedRound {
    /// Each edge's middle and radius.
    edges: Vec<(Vec3, f64)>,
    /// The bodies of the model before the fillet, by their index in the saved model.
    before: Vec<usize>,
}

/// The rounds of the fitted fillets, by feature id, in a saved model's records.
pub fn rounds_in_records(records: &Value) -> BTreeMap<u64, RecordedRound> {
    let list = |k: &str| records.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let index = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let (states, bodies) = (list("states"), list("model_bodies"));
    let state_of = |f: &Value| f.get("state").and_then(index).and_then(|i| states.get(i));
    let mut found = BTreeMap::new();
    let mut before: Option<&Value> = None;
    for f in list("features") {
        let state = state_of(f);
        if let (Some(id), Some(now), Some(then)) = (f.get("id").and_then(Value::as_u64), state, before)
            && let Some(round) = recorded_round(now, then, bodies, id)
        {
            found.insert(id, round);
        }
        before = state.or(before);
    }
    found
}

fn recorded_round(now: &Value, before: &Value, bodies: &[Value], id: u64) -> Option<RecordedRound> {
    let own = |k: &str| now.get(k)?.get(id.to_string())?.as_array();
    let radii = own("fitted")?.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>()?;
    let points = own("blend_edges")?.iter().map(|p| <[f64; 3]>::deserialize(p).ok().map(Vec3::from)).collect::<Option<Vec<Vec3>>>()?;
    let before =
        before.get("bodies")?.as_array()?.iter().filter_map(|b| bodies.get(usize::try_from(b.get(0)?.as_u64()?).ok()?)?.get("body")?.as_u64());
    let before: Vec<usize> = before.filter_map(|b| usize::try_from(b).ok()).collect();
    (radii.len() == points.len() && !before.is_empty()).then(|| RecordedRound { edges: points.into_iter().zip(radii).collect(), before })
}

impl RecordedRound {
    /// The round as a fillet keeps it: each edge found on the body it was on, which `body` reads.
    fn saved(&self, asked: f64, body: &mut dyn FnMut(usize) -> Option<Body>) -> Option<SavedRadii> {
        // Nothing reduced, so nothing to keep: no body is read for it.
        if !self.edges.iter().any(|(_, r)| *r < asked) {
            return None;
        }
        let mut left = self.edges.clone();
        let mut edges = Vec::with_capacity(left.len());
        for &b in &self.before {
            if left.is_empty() {
                break;
            }
            let Some(b) = body(b).filter(|b| !b.is_mesh()) else { continue };
            left.retain(|&(at, radius)| {
                let found = rounded_shapes(&b, &[at]).ok().flatten().and_then(|mut s| s.pop()).filter(|(m, _)| m.dist(at) <= 1e-5);
                let Some((at, shape)) = found else { return true };
                edges.push(SavedRound { radius, at: [at.x, at.y, at.z], shape });
                false
            });
        }
        if left.is_empty() { SavedRadii::new(asked, edges) } else { None }
    }
}

fn reduces(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::Fillet { fit: FilletFit::Reduce, style: FilletStyle::Constant, .. })
}

impl Document {
    /// The names of the fillets that reduce their radius to fit and keep no saved size.
    pub fn fillets_without_saved_radii(&self) -> Vec<&str> {
        let bare = |k: &FeatureKind| reduces(k) && matches!(k, FeatureKind::Fillet { saved_radii, .. } if saved_radii.is_empty());
        self.features.iter().filter(|f| !f.suppressed && bare(&f.kind)).map(|f| f.name.as_str()).collect()
    }

    /// Whether any fillet reduces its radius to fit.
    pub fn reduces_fillets(&self) -> bool {
        self.features.iter().any(|f| reduces(&f.kind))
    }

    /// Give each fillet that reduces its radius the radii in `rounds` (by feature id,
    /// [`rounds_in_records`]): those it had in the model another version saved with this design,
    /// whose bodies `body` reads by their index there. A size it keeps for another shape of the
    /// round stays with it.
    pub fn keep_saved_radii(&mut self, rounds: &BTreeMap<u64, RecordedRound>, body: &mut dyn FnMut(usize) -> Option<Body>) {
        if rounds.is_empty() || !self.reduces_fillets() {
            return;
        }
        let vals = self.evaluation_values();
        for f in &mut self.features {
            let Some(round) = rounds.get(&f.id).filter(|_| reduces(&f.kind)) else { continue };
            if let FeatureKind::Fillet { radius, saved_radii, .. } = &mut f.kind
                && let Ok(asked) = Document::eval_as_features(&vals, radius, Kind::Length)
                && let Some(saved) = round.saved(asked, body)
            {
                saved_radii.retain(|s| !s.same_round(&saved));
                saved_radii.push(saved);
                let over = saved_radii.len().saturating_sub(MOST);
                saved_radii.drain(..over);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shape(width: f64) -> RoundedShape {
        let face = |area: f64| BesideFace { area, centre: area / 2.0, rim: (4, 1.0, 2.0) };
        RoundedShape { ends: [5.0, 5.0], turn: 0.0, faces: vec![face(width), face(20.0)] }
    }

    fn round(radius: f64, x: f64, width: f64) -> SavedRound {
        SavedRound { radius, at: [x, 0.0, 0.0], shape: shape(width) }
    }

    fn at(x: f64, width: f64) -> (Vec3, RoundedShape) {
        (Vec3::new(x, 0.0, 0.0), shape(width))
    }

    /// The records' rounds are read by feature, with the bodies of the state before; what is not
    /// a list of numbers is left out.
    #[test]
    fn a_saved_models_rounds_are_read_by_feature() {
        let state = |body: usize, fitted: Value| json!({"bodies": [[body, 1]], "fitted": fitted, "blend_edges": {"9": [[1, 2, 3], [4, 5, 6]], "12": [[0, 0, 0]]}});
        let records = json!({
            "features": [{"id": 1, "state": 0}, {"id": 9, "state": 1}, {"id": 12, "state": 2}, {"id": 13}, 7],
            "states": [state(0, json!({})), state(1, json!({"9": [0.5, 1.0]})), state(1, json!({"9": [0.5, 1.0], "12": ["a"]}))],
            "model_bodies": [{"body": 4}, {"body": 5}],
        });
        let edges = vec![(Vec3::new(1.0, 2.0, 3.0), 0.5), (Vec3::new(4.0, 5.0, 6.0), 1.0)];
        assert_eq!(rounds_in_records(&records), BTreeMap::from([(9, RecordedRound { edges, before: vec![4] })]));
        assert!(rounds_in_records(&json!(null)).is_empty());
    }

    /// Saved radii go to edges of the shape they were saved for, in any order, for the radius
    /// asked then only; a file's own numbers are not trusted.
    #[test]
    fn saved_radii_are_for_the_same_shape_and_radius() {
        let small = SavedRadii::new(1.0, vec![round(0.5, 0.0, 3.0), round(1.0, 9.0, 7.0), round(0.25, 20.0, 3.0)]).unwrap();
        let large = SavedRadii::new(1.0, vec![round(0.75, 0.0, 4.0), round(1.0, 9.0, 7.0), round(0.75, 20.0, 4.0)]).unwrap();
        let saved = [small, large];
        let held = |asked: f64, now: &[(Vec3, RoundedShape)]| SavedRadii::held(&saved, asked, 3, now);
        assert_eq!(held(1.0, &[at(9.0, 7.0), at(19.0, 3.0), at(1.0, 3.0)]), Some(vec![1.0, 0.25, 0.5]), "the nearest of a shape");
        assert_eq!(held(1.0, &[at(0.0, 4.0)]), Some(vec![0.75]), "the other shape, one body's edges");
        assert_eq!(held(1.0, &[at(0.0, 3.0), at(9.0, 7.0), at(20.0, 4.0)]), None, "of two shapes at once");
        assert_eq!(held(1.0, &[at(0.0, 3.00001)]), None, "another width");
        assert_eq!(held(1.5, &[at(0.0, 3.0)]), None, "another radius");
        assert_eq!(SavedRadii::held(&saved, 1.0, 2, &[at(0.0, 3.0)]), None, "another number of edges");
        for radii in [&[][..], &[1.0], &[0.0, 0.5], &[-1.0], &[2.0, 0.5], &[f64::NAN, 0.5]] {
            assert_eq!(SavedRadii::new(1.0, radii.iter().map(|r| round(*r, 0.0, 3.0)).collect()), None, "{radii:?}");
        }
        let hostile = SavedRadii { asked: 1.0, edges: vec![round(5.0, 0.0, 3.0)] };
        assert_eq!(SavedRadii::held(&[hostile], 1.0, 1, &[at(0.0, 3.0)]), None);
    }
}
