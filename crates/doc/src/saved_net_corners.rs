//! Which corner of a flat or round face each corner of an Edit Face's field was made at. An
//! analytic face's control net starts at a corner the kernel chooses, and solidcore chooses another
//! than scx: on the top of an extruded triangle the corner before scx's. Its field names points by
//! their index in that net, so taken as it is it would raise another corner than the one edited.
//!
//! A design solidcore saved holds the edited face in its model cache: that net less the field is
//! the net the edit was made on. Reading the file puts its four corners on the edit
//! ([`Document::keep_edited_corners`], [`crate::EditFaceBase::corners`]), and an evaluation lays the
//! field on the face as it has its corners now ([`laid_on`]).
use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::nets::{self, FaceNet};
use solidcraft_kernel::{Body, nets::NetRefused};
use solidcraft_values::Vec3;

use crate::{Document, EditField, FeatureKind, NetCounts};

/// The corners of a net: its points at the first and last index along u and v, u major.
pub type Corners = [Vec3; 4];

/// How far apart two kernels' places of one corner may be (mm): 0.70.0 left the two points of a
/// triangle's pole 8e-10 mm apart.
const SAME: f64 = 1e-5;

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).len2() <= SAME * SAME
}

pub(crate) fn corners(net: &FaceNet) -> Option<Corners> {
    let [u, v] = net.count.map(|n| n.saturating_sub(1));
    let at = |i, j| net.point(i, j).map(Vec3::from);
    Some([at(0, 0)?, at(0, v)?, at(u, 0)?, at(u, v)?])
}

/// The displacements of a field's corners, laid as [`Corners`] are.
fn moved(field: &EditField) -> Option<Corners> {
    let (rows, columns) = (field.count.u as usize, field.count.v as usize);
    let at = |i: usize, j: usize| field.vectors.get(i.checked_mul(columns)?.checked_add(j)?).copied().map(Vec3::from);
    let (u, v) = (rows.checked_sub(1)?, columns.checked_sub(1)?);
    Some([at(0, 0)?, at(0, v)?, at(u, 0)?, at(u, v)?])
}

/// `field` with u and v swapped: the same displacement at the same point of the face.
pub(crate) fn transposed(field: &EditField) -> EditField {
    let EditField { degree, count, knots, vectors } = field;
    let (rows, columns) = (count.u as usize, count.v as usize);
    EditField {
        degree: NetCounts { u: degree.v, v: degree.u },
        count: NetCounts { u: count.v, v: count.u },
        knots: crate::EditKnots { u: knots.v.clone(), v: knots.u.clone() },
        vectors: (0..columns).flat_map(|j| (0..rows).filter_map(move |i| vectors.get(i * columns + j).copied())).collect(),
    }
}

/// `field` with v run the other way: the same displacement at the same point of the face.
pub(crate) fn backward_along_v(mut field: EditField) -> EditField {
    let columns = (field.count.v as usize).max(1);
    field.vectors.chunks_mut(columns).for_each(<[_]>::reverse);
    field.knots.v = field.knots.v.iter().rev().map(|k| 1.0 - k).collect();
    field
}

/// `field` laid one of the eight ways a net can lie on one face.
fn laid(field: &EditField, swapped: bool, back_u: bool, back_v: bool) -> EditField {
    let mut field = if swapped { transposed(field) } else { field.clone() };
    if back_v {
        field = backward_along_v(field);
    }
    if back_u {
        field = transposed(&backward_along_v(transposed(&field)));
    }
    field
}

/// The three corners of a net drawn to a point along one side, and which of them each of its four
/// is; `None` for a net with four.
fn triangle(corners: &Corners) -> Option<([Vec3; 3], [usize; 4])> {
    let mut own: Vec<Vec3> = Vec::with_capacity(4);
    let which = corners.map(|c| {
        own.iter().position(|o| near(*o, c)).unwrap_or_else(|| {
            let last = own.len();
            own.push(c);
            last
        })
    });
    Some((own.try_into().ok()?, which))
}

/// How many places a net's corners have: fewer than three for a face closed on itself.
fn places(corners: &Corners) -> usize {
    let first = |(i, c): &(usize, &Vec3)| !corners.iter().take(*i).any(|o| near(*o, **c));
    corners.iter().enumerate().filter(first).count()
}

/// How far the corners `now` are from `then`, each from its middle, so that a face moved whole is
/// not far: the sum of the squares (mm²).
fn off<const N: usize>(then: &[Vec3; N], now: &[Vec3; N]) -> f64 {
    let apart: Vec<Vec3> = now.iter().zip(then).map(|(n, t)| *n - *t).collect();
    #[allow(clippy::cast_precision_loss)]
    let count = N.max(1) as f64;
    let mean = apart.iter().fold(Vec3::ZERO, |sum, a| sum + *a) / count;
    apart.iter().map(|a| (*a - mean).len2()).sum()
}

const TURNS: [[usize; 3]; 6] = [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 2, 1], [2, 1, 0], [1, 0, 2]];

/// `field`, made on a face with the corners `then`, as it lies on that face with the corners `now`,
/// and whether its u and v are swapped: each displacement at the corner it was made at, or the one
/// nearest it where the face changed since. `None` where that can't be told. A face closed on itself
/// (round a whole cylinder) has no corners to go by, and takes the field as it is.
pub(crate) fn laid_on(field: &EditField, then: &Corners, now: &Corners) -> Option<(EditField, bool)> {
    if places(then) < 3 || places(now) < 3 {
        return Some((field.clone(), false));
    }
    let mut ways: Vec<(f64, EditField, bool)> = Vec::new();
    let flat = (field.count.u, field.count.v, field.degree.u, field.degree.v) == (2, 2, 1, 1);
    match (triangle(then), triangle(now)) {
        // A flat triangle's displacement is linear over it, whichever corner its net is drawn to.
        (Some((was, at)), Some((is, on))) if flat => {
            let given = moved(field)?;
            // 0.70.0 could move one of the two points of the corner drawn to: the corner moved.
            let of = |corner: usize| {
                let own = given.iter().zip(at).filter(|(_, a)| *a == corner).map(|(v, _)| *v);
                own.max_by(|a, b| a.len2().total_cmp(&b.len2())).unwrap_or_default()
            };
            for turn in TURNS {
                let from = turn.map(|k| was.get(k).copied().unwrap_or_default());
                let vectors = on.map(|k| <[f64; 3]>::from(turn.get(k).map_or(Vec3::ZERO, |c| of(*c)))).to_vec();
                ways.push((off(&from, &is), EditField { vectors, ..field.clone() }, false));
            }
        }
        _ => {
            let spots = EditField {
                degree: NetCounts { u: 1, v: 1 },
                count: NetCounts { u: 2, v: 2 },
                knots: crate::EditKnots { u: vec![0.0, 0.0, 1.0, 1.0], v: vec![0.0, 0.0, 1.0, 1.0] },
                vectors: then.map(<[f64; 3]>::from).to_vec(),
            };
            for way in 0..8 {
                let (swapped, back_u, back_v) = (way & 4 != 0, way & 2 != 0, way & 1 != 0);
                let from = moved(&laid(&spots, swapped, back_u, back_v))?;
                ways.push((off(&from, now), laid(field, swapped, back_u, back_v), swapped));
            }
        }
    }
    ways.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (least, best, swapped) = ways.first()?;
    // Another way about as near leaves it open, unless it moves the same corners.
    let told = ways.iter().skip(1).all(|(off, field, _)| 2.0 * least < *off || field.vectors == best.vectors);
    told.then(|| (best.clone(), *swapped))
}

/// The bodies of a saved model before and after each feature, by feature id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordedBodies(BTreeMap<u64, [Vec<(String, usize)>; 2]>);

/// The bodies in a saved model's records, each its name and its index in the model.
pub fn bodies_in_records(records: &Value) -> RecordedBodies {
    let list = |k: &str| records.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let index = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let (states, bodies) = (list("states"), list("model_bodies"));
    let held = |state: Option<&Value>| -> Vec<(String, usize)> {
        let own = state.and_then(|s| s.get("bodies")?.as_array()).map(Vec::as_slice).unwrap_or_default();
        let one = |b: &Value| {
            let b = bodies.get(index(b.get(0)?)?)?;
            Some((b.get("name")?.as_str()?.to_owned(), index(b.get("body")?)?))
        };
        own.iter().filter_map(one).collect()
    };
    let mut found = BTreeMap::new();
    let mut before: Option<&Value> = None;
    for f in list("features") {
        let state = f.get("state").and_then(index).and_then(|i| states.get(i));
        if let (Some(id), Some(_)) = (f.get("id").and_then(Value::as_u64), state) {
            found.insert(id, [held(before), held(state)]);
        }
        before = state;
    }
    RecordedBodies(found)
}

/// The corners of the net `field` was made on: those of a face of `after`, less the field, which are
/// the corners of a face of `before`. `None` where no face has them, or faces with other ones do.
fn made_at(field: &EditField, before: &Body, after: &Body) -> Option<Corners> {
    let count = [field.count.u as usize, field.count.v as usize];
    let faces = |b: &Body, net: &dyn Fn(&Body, usize) -> Result<FaceNet, NetRefused>| -> Vec<FaceNet> {
        (0..b.face_count()).filter_map(|f| net(b, f).ok()).collect()
    };
    let were: Vec<Corners> = faces(before, &|b, f| nets::edit_net(b, f, nets::MAX_NET_POINTS)).iter().filter_map(corners).collect();
    let holds = |a: &Corners, b: &Corners| a.iter().all(|p| b.iter().any(|q| near(*p, *q)));
    let given = moved(field)?;
    let edited = faces(after, &|b, f| nets::face_net(b, f, nets::MAX_NET_POINTS));
    // An edit without `keeps_directions` could hand its face back with u and v swapped.
    [false, true].into_iter().find_map(|swapped| {
        let mut found: Option<Corners> = None;
        for net in &edited {
            let [u, v] = net.count;
            if (if swapped { [v, u] } else { [u, v] }) != count {
                continue;
            }
            let [a, b, c, d] = corners(net)?;
            let (b, c) = if swapped { (c, b) } else { (b, c) };
            let [p, q, r, s] = given;
            let was = [a - p, b - q, c - r, d - s];
            if !were.iter().any(|w| holds(w, &was) && holds(&was, w)) {
                continue;
            }
            if found.is_some_and(|f| !f.iter().zip(&was).all(|(a, b)| near(*a, *b))) {
                return None;
            }
            found = Some(was);
        }
        found
    })
}

/// Whether `kind` is an edit of an analytic face that doesn't say where its net had its corners. One
/// made here has its surface's box, and one on a spline face the sense it had.
fn bare(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::EditFace { made_on, .. } if made_on.domain.is_none() && made_on.same_sense.is_none() && made_on.corners.is_none())
}

impl Document {
    /// Whether an Edit Face of an analytic face doesn't say where its net had its corners.
    pub fn edits_without_corners(&self) -> bool {
        self.features.iter().any(|f| !f.suppressed && bare(&f.kind))
    }

    /// Give each such edit the corners its face had in the model another version saved with this
    /// design ([`bodies_in_records`]), whose bodies `body` reads by their index there. One whose
    /// face isn't found there stays as it is.
    pub fn keep_edited_corners(&mut self, records: &RecordedBodies, body: &mut dyn FnMut(usize) -> Option<Body>) {
        for f in self.features.iter_mut().filter(|f| !f.suppressed && bare(&f.kind)) {
            let id = f.id;
            let FeatureKind::EditFace { body: name, field, made_on, .. } = &mut f.kind else { continue };
            let Some([before, after]) = records.0.get(&id) else { continue };
            let name: &str = name.as_ref();
            let own = |held: &[(String, usize)]| held.iter().find(|(n, _)| n == name).map(|(_, i)| *i);
            let (Some(before), Some(after)) = (own(before), own(after)) else { continue };
            if let (Some(before), Some(after)) = (body(before), body(after))
                && !before.is_mesh()
                && !after.is_mesh()
            {
                made_on.corners = made_at(field, &before, &after);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: [f64; 3] = [0.0, 0.0, 2.0];
    const STILL: [f64; 3] = [0.0; 3];

    fn field(vectors: [[f64; 3]; 4]) -> EditField {
        EditField {
            degree: NetCounts { u: 1, v: 1 },
            count: NetCounts { u: 2, v: 2 },
            knots: crate::EditKnots { u: vec![0.0, 0.0, 1.0, 1.0], v: vec![0.0, 0.0, 1.0, 1.0] },
            vectors: vectors.to_vec(),
        }
    }

    fn at(corners: [[f64; 3]; 4]) -> Corners {
        corners.map(Vec3::from)
    }

    /// Where the corners `now` are raised by `field` made on `then`.
    fn raised(field: &EditField, then: [[f64; 3]; 4], now: [[f64; 3]; 4]) -> Option<Vec<[f64; 3]>> {
        let (laid, _) = laid_on(field, &at(then), &at(now))?;
        let mut up: Vec<[f64; 3]> = laid.vectors.iter().zip(now).filter(|(v, _)| **v == UP).map(|(_, p)| p).collect();
        up.dedup();
        Some(up)
    }

    /// A triangle's net is drawn to C on solidcore and to A on scx: the corner B raised there is B
    /// here, also with the triangle moved, made larger or its net the other way round, and so is C,
    /// which has two points of the net, one of which 0.70.0 could raise alone.
    #[test]
    fn a_triangles_corner_is_raised_wherever_its_net_starts() {
        let (a, b, c) = ([0.0, 0.0, 8.0], [20.0, 0.0, 8.0], [10.0, 17.3, 8.0]);
        let (then, now) = ([c, c, a, b], [a, a, b, c]);
        assert_eq!(raised(&field([STILL, STILL, STILL, UP]), then, now), Some(vec![b]));
        assert_eq!(raised(&field([STILL, STILL, UP, STILL]), then, now), Some(vec![a]));
        assert_eq!(raised(&field([STILL, UP, STILL, STILL]), then, now), Some(vec![c]));
        assert_eq!(raised(&field([STILL, STILL, STILL, UP]), then, then), Some(vec![b]));
        let larger = |p: [f64; 3]| [1.3 * p[0] + 50.0, 1.3 * p[1] - 40.0, p[2] + 5.0];
        assert_eq!(raised(&field([STILL, STILL, STILL, UP]), then, [a, a, c, b].map(larger)), Some(vec![larger(b)]));
    }

    /// The four corners of a quadrilateral, its net started at any of them and run either way. One
    /// half way between two of the places it can have isn't told.
    #[test]
    fn a_quadrilaterals_corner_is_raised_wherever_its_net_starts() {
        let (a, b, c, d) = ([0.0, 0.0, 8.0], [20.0, 0.0, 8.0], [18.0, 9.0, 8.0], [2.0, 12.0, 8.0]);
        let then = [d, c, a, b];
        for now in [[a, d, b, c], [a, b, d, c], [d, c, a, b], [c, d, b, a], [b, a, c, d], [c, b, d, a]] {
            assert_eq!(raised(&field([STILL, STILL, STILL, UP]), then, now), Some(vec![b]), "{now:?}");
        }
        let square = [[-1.0, -1.0, 0.0], [-1.0, 1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0]];
        let half = std::f64::consts::SQRT_2;
        let turned = [[-half, 0.0, 0.0], [0.0, half, 0.0], [0.0, -half, 0.0], [half, 0.0, 0.0]];
        assert_eq!(laid_on(&field([STILL, STILL, STILL, UP]), &at(square), &at(turned)), None);
        assert!(laid_on(&field([UP; 4]), &at(square), &at(turned)).is_some(), "all four raised alike");
        let round = [a, a, [0.0, 0.0, 20.0], [0.0, 0.0, 20.0]];
        let one = field([UP, STILL, STILL, STILL]);
        assert_eq!(laid_on(&one, &at(round), &at(round)), Some((one.clone(), false)), "a face closed on itself has no corners");
    }

    /// The bodies before and after a feature are its own and the last feature's with a state.
    #[test]
    fn the_bodies_beside_a_feature_are_read() {
        let records = serde_json::json!({
            "features": [{"id": 1, "state": 0}, {"id": 5, "state": 1}, {"id": 6}],
            "states": [{"bodies": [[0, 1]]}, {"bodies": [[1, 1], ["x"], [9, 1]]}],
            "model_bodies": [{"name": "P", "body": 3}, {"name": "P", "body": 4}],
        });
        let at = |i: usize| vec![("P".to_owned(), i)];
        assert_eq!(bodies_in_records(&records).0, BTreeMap::from([(1, [Vec::new(), at(3)]), (5, [at(3), at(4)])]));
        assert_eq!(bodies_in_records(&Value::Null), RecordedBodies::default());
    }

    /// The top of a box with one corner raised: the corners the edit was made at come back from the
    /// box and the raised box.
    #[test]
    fn the_corners_an_edit_was_made_at_are_read_from_the_edited_body() {
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 8.0)).unwrap();
        let top = (0..block.face_count())
            .find(|f| nets::edit_net(&block, *f, 16).is_ok_and(|n| n.points.iter().all(|p| (p[2] - 8.0).abs() < 1e-9)))
            .unwrap();
        let was = corners(&nets::edit_net(&block, top, 16).unwrap()).unwrap();
        let moves = [nets::PointMove { at: [1, 1], by: UP }];
        let made = nets::face_field(&block, top, &moves, nets::FieldLocks::default()).unwrap();
        let edited = nets::field_face(&block, top, &made, true).unwrap();
        let found = made_at(&field([STILL, STILL, STILL, UP]), &block, &edited).unwrap();
        assert!(found.iter().zip(&was).all(|(a, b)| near(*a, *b)), "{found:?}, made on {was:?}");
        assert_eq!(made_at(&field([STILL; 4]), &block, &edited), None, "not the edit that raised it");
    }
}
