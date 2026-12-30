//! Evaluation of Edit Face (`FeatureKind::EditFace`, `kernel::nets::field_face`): one face of a
//! body (a B-spline face, or an analytic face on its exact NURBS form) displaced in place by the offset field the feature keeps, added again on every
//! evaluation, so the edit follows the face through upstream changes (never baked). Where it
//! cannot follow, the feature fails naming what changed: the face gone, split or merged where it
//! was picked, reversed, trimmed, on a surface with no net (a blend by its definition), or its net
//! changed under a moved side.

use super::*;
use crate::saved_net_corners::{backward_along_v, corners, laid_on, transposed};
use crate::{DrivenMove, EditFaceBase, EditField, NetCounts, SavedLoftNet};
use kernel::nets::{FaceField, FaceNet, NetEditRefused, NetRefused, WeightedMove};

/// The most control points an Edit Face's field holds along u or v, as Rebuild Surface's nets.
pub(crate) const MAX_FIELD_POINTS: u32 = super::net_edit::MAX_REBUILD_POINTS;

/// The highest degree an Edit Face's field holds along u or v.
pub(crate) const MAX_FIELD_DEGREE: u32 = super::net_edit::MAX_REBUILD_DEGREE;

/// Why `field` is not a field a face can take, or `None`: degrees 1 to [`MAX_FIELD_DEGREE`],
/// counts above the degree and at most [`MAX_FIELD_POINTS`], knots as many as the counts and
/// degrees ask for, rising from 0 to 1, and `count.u * count.v` finite displacements.
pub(crate) fn field_problem(field: &EditField) -> Option<&'static str> {
    let EditField { degree, count, knots, vectors } = field;
    let ok_degree = |d: u32| (1..=MAX_FIELD_DEGREE).contains(&d);
    if !ok_degree(degree.u) || !ok_degree(degree.v) {
        return Some("each degree must be 1 to 16");
    }
    if count.u <= degree.u || count.v <= degree.v || count.u > MAX_FIELD_POINTS || count.v > MAX_FIELD_POINTS {
        return Some("each count must be more than its degree and at most 4096");
    }
    let rising = |k: &[f64], n: u32, d: u32| {
        k.len() == (n as usize) + (d as usize) + 1
            && k.iter().all(|x| x.is_finite())
            && k.windows(2).all(|w| w.first() <= w.get(1))
            && k.first() == Some(&0.0)
            && k.last() == Some(&1.0)
    };
    if !rising(&knots.u, count.u, degree.u) || !rising(&knots.v, count.v, degree.v) {
        return Some("the knots must rise from 0 to 1, count plus degree plus 1 of them each way");
    }
    let points = (count.u as usize).checked_mul(count.v as usize);
    if points != Some(vectors.len()) || !vectors.iter().flatten().all(|c| c.is_finite()) {
        return Some("the field needs count.u * count.v finite displacements");
    }
    None
}

/// The design's field as the kernel's.
pub(crate) fn kernel_field(field: &EditField) -> FaceField {
    FaceField {
        degree: [field.degree.u as usize, field.degree.v as usize],
        count: [field.count.u as usize, field.count.v as usize],
        knots: [field.knots.u.clone(), field.knots.v.clone()],
        vectors: field.vectors.clone(),
    }
}

/// The moves given as expressions with the values their expressions have now.
fn driven_moves(vals: &BTreeMap<String, Value>, driven: &[DrivenMove]) -> Result<Vec<WeightedMove>> {
    driven
        .iter()
        .map(|d| {
            let mut by = [0.0; 3];
            for (value, expr) in by.iter_mut().zip(&d.by) {
                *value = val(vals, expr, Kind::Length)?;
                if !(value.is_finite() && value.abs() < 1e9) {
                    return Err(DocError::Invalid(format!("Edit Face: the offset `{expr}` is out of range")));
                }
            }
            Ok(WeightedMove { points: d.points.iter().map(|p| ([p.at[0] as usize, p.at[1] as usize], p.weight)).collect(), by })
        })
        .collect()
}

/// A net's point counts as words: `7 x 7`.
fn counts(c: NetCounts) -> String {
    format!("{} x {}", c.u, c.v)
}

/// How far apart two knots on `[0, 1]` can be by rounding alone.
const SAME_KNOT: f64 = 1e-12;

/// A face's control net as it is now.
#[derive(Clone)]
struct NetNow {
    degree: NetCounts,
    count: NetCounts,
    /// Its knots along u and v on `[0, 1]`, as the kernel gives a field on this net; read only
    /// where the kernel refused a changed net.
    knots: Option<[Vec<f64>; 2]>,
    /// Whether its surface is rational: it then takes an edit only on the net it was made on,
    /// whether the edit moves an edge or not.
    rational: bool,
    /// Whether Untrim makes the whole face again as a body Edit Face takes ([`untrims_whole`]).
    untrims_whole: bool,
}

/// Whether Untrim with its outer boundary restored makes, of face `net` of `mb`, a body that is
/// that face whole and that Edit Face takes, which can then be cut again: the body is a sheet of
/// that one face (a face of a larger body is copied out, and the copy cut again is not that body),
/// on a clamped B-spline surface of its own (an analytic face has no such net to be whole on, and
/// a net that is not clamped is refused whole too).
fn untrims_whole(mb: &ModelBody, net: &FaceNet) -> bool {
    mb.body.is_surface() && mb.body.face_count() == 1 && net.same_sense.is_some() && net.clamped == [true, true] && net.periodic == [false, false]
}

/// Whether the knots `now` are not the knots `then`, both on `[0, 1]`.
fn knots_moved(then: &[f64], now: &[f64]) -> bool {
    then.len() != now.len() || then.iter().zip(now).any(|(a, b)| (a - b).abs() > SAME_KNOT)
}

/// What changed between the net an edit was made on and the face's net now, after "its control
/// net": its point counts, else its degrees, else the directions its knots moved in. `field` is on
/// the knots of the net it was made on.
fn net_change(made_on: &EditFaceBase, field: &EditField, now: &NetNow) -> String {
    let still = counts(now.count);
    if now.count != made_on.count {
        return format!("changed from {} to {still} points", counts(made_on.count));
    }
    if now.degree != made_on.degree {
        return format!("still has {still} points, but its degrees changed from {} to {}", counts(made_on.degree), counts(now.degree));
    }
    let along = match now.knots.as_ref().map(|[u, v]| (knots_moved(&field.knots.u, u), knots_moved(&field.knots.v, v))) {
        Some((true, true)) => "u and v",
        Some((true, false)) => "u",
        Some((false, true)) => "v",
        Some((false, false)) | None => return format!("still has {still} points, but is no longer the net the edit was made on"),
    };
    format!("still has {still} points, but its knots along {along} moved")
}

/// The face an Edit Face's pick names now, or the error saying how it can no longer be followed.
fn followed_face(body: &str, mb: &ModelBody, at: Vec3) -> Result<usize> {
    crate::appearance::one_face_at(mb, at).map_err(|held| {
        if held.is_empty() {
            DocError::Invalid(format!("Edit Face can't follow its face: it is gone from `{body}` (no face where it was picked)"))
        } else {
            DocError::Invalid(format!(
                "Edit Face can't follow its face: it was split or merged, {} faces of `{body}` now meet where it was picked; edit the face again",
                held.len()
            ))
        }
    })
}

/// Why the face's net, read now, can no longer take the edit, in the words of what changed. A
/// trimmed face names the way on where there is one ([`untrims_whole`]): editing it again is
/// refused too.
fn changed_face(why: &NetRefused, untrims_whole: bool) -> String {
    match why {
        NetRefused::NotSpline { kind } => {
            format!("it is now a {kind} surface, which has no control net to edit")
        }
        NetRefused::Trimmed => {
            let now = "it is now trimmed: an upstream feature cut or split it inside its surface, Convert to NURBS put it on a surface larger than the face, or it now keeps a cut that was lost before";
            if untrims_whole {
                format!(
                    "{now}. Edit Face takes only a whole face: use Untrim on it with Restore outer boundary, edit the new body that makes, then cut that body again"
                )
            } else {
                now.to_owned()
            }
        }
        why => why.to_string(),
    }
}

/// Whether a surface with the parameter box `now` is the one that had the box `then`, turned over:
/// scx reverses a face by running its surface the other way along one direction, whose interval is
/// then the old one negated, and the face's normal is its surface's own as before (`same_sense`
/// doesn't change). A point's place in the net is another point's then, and the edit would move that
/// one. An interval that is its own negative, `-1` to `1`, doesn't tell.
fn turned_over(then: [[f64; 2]; 2], now: [[f64; 2]; 2]) -> bool {
    then.into_iter().zip(now).any(|(then, now)| then != now && now == [-then[1], -then[0]])
}

/// How the net a saved step was made on lies to the face's net now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lies {
    /// The same way.
    Same,
    /// With u and v swapped; where `backward`, scx also runs v, which is across the loft's
    /// sections, the other way.
    Swapped { backward: bool },
    /// The steps before it don't tell.
    Untold,
}

/// How the net of a step solidcore made on a sheet loft (`loft_net`) lies to `net`, by what came
/// before the step and the sense its face had, never by the net's numbers. A backward face
/// (`same_sense` false) has the loft's own net; the first edit without `keeps_directions` swapped it
/// into scx's. A face that ran with its surface's normal was never swapped, and scx runs it backward
/// across the sections. Anything else was turned over since, and a loft of closed curves has a net on
/// solidcore whose directions don't follow the order of the sections: neither is told.
fn saved_net_lies(made_on: &EditFaceBase, loft_net: Option<SavedLoftNet>, net: &FaceNet) -> Lies {
    let Some(loft_net) = loft_net.filter(|_| made_on.domain.is_none()) else { return Lies::Same };
    if net.same_sense != Some(true) || closes_along_u(net) {
        return Lies::Untold;
    }
    let forward = net.domain.iter().all(|[start, _]| *start >= 0.0);
    let backward = super::net_edit::backward_across(net);
    match (loft_net, made_on.same_sense) {
        (SavedLoftNet::AsLofted, Some(false)) if forward => Lies::Swapped { backward: false },
        (_, Some(true)) if backward => Lies::Swapped { backward: true },
        (SavedLoftNet::Edited, Some(true)) if forward => Lies::Same,
        _ => Lies::Untold,
    }
}

/// Whether the net's first and last rows along u are the same points: a loft of closed curves.
fn closes_along_u(net: &FaceNet) -> bool {
    let [rows, columns] = net.count;
    let last = rows.saturating_sub(1);
    let near = |a: [f64; 3], b: [f64; 3]| Vec3::from(a).dist(Vec3::from(b)) <= 1e-6;
    (0..columns).all(|j| net.point(0, j).zip(net.point(last, j)).is_some_and(|(a, b)| near(a, b)))
}

/// The kernel's refusal of the field as the design's error: stopped work is the kernel's, a net
/// changed under a moved side says what changed ([`net_change`]), any other refusal keeps its code.
fn refused(why: NetEditRefused, made_on: &EditFaceBase, field: &EditField, now: &NetNow) -> DocError {
    match why {
        NetEditRefused::Stopped(words) => DocError::Kernel(kernel::KernelError::Stopped(format!("Edit Face: {words}"))),
        NetEditRefused::NetChanged { .. } => DocError::Invalid(format!(
            "Edit Face can't follow its face: its control net {}, and {}; edit the face again (net_changed)",
            net_change(made_on, field, now),
            if now.rational { "a rational surface takes an edit only on the net it was made on" } else { "the edit moves its edges" }
        )),
        NetEditRefused::Net { why, .. } => {
            DocError::Invalid(format!("Edit Face can't follow its face: {} ({})", changed_face(&why, now.untrims_whole), why.code()))
        }
        why => DocError::Invalid(format!("Edit Face: {why} ({})", why.code())),
    }
}

/// `EditFace`: the face of `body` at the feature's pick displaced by its field and its moves
/// given as expressions.
pub(super) fn eval(vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::EditFace { body, face, field, made_on, freeform, keeps_directions, loft_net, driven } = &f.kind else {
        return Err(DocError::Invalid("Edit Face: not an Edit Face".into()));
    };
    if let Some(why) = field_problem(field) {
        return Err(DocError::Invalid(format!("Edit Face: {why}")));
    }
    let mut moves = driven_moves(vals, driven)?;
    let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let fi = followed_face(body, &mb, face.0)?;
    // An analytic face is taken on its exact form only where Convert to freeform was picked.
    if !freeform && let Err(NetRefused::NotSpline { kind }) = kernel::nets::face_net(&mb.body, fi, usize::MAX) {
        return Err(DocError::Invalid(format!(
            "Edit Face can't follow its face: it is now a {kind} surface; edit it again with Convert to freeform (not_spline)"
        )));
    }
    let net = kernel::nets::edit_net(&mb.body, fi, usize::MAX)
        .map_err(|why| DocError::Invalid(format!("Edit Face can't follow its face: {} ({})", changed_face(&why, false), why.code())))?;
    let as_counts = |c: [usize; 2]| NetCounts { u: u32::try_from(c[0]).unwrap_or(u32::MAX), v: u32::try_from(c[1]).unwrap_or(u32::MAX) };
    let now = NetNow {
        degree: as_counts(net.degree),
        count: as_counts(net.count),
        knots: None,
        rational: net.rational,
        untrims_whole: untrims_whole(&mb, &net),
    };
    let (swapped_field, swapped_base);
    let (field, made_on) = match saved_net_lies(made_on, *loft_net, &net) {
        Lies::Same => (field, made_on),
        Lies::Swapped { backward } => {
            swapped_field = if backward { backward_along_v(transposed(field)) } else { transposed(field) };
            for (at, _) in moves.iter_mut().flat_map(|m| &mut m.points) {
                at.swap(0, 1);
                if backward {
                    at[1] = (swapped_field.count.v as usize).saturating_sub(at[1] + 1);
                }
            }
            let turned = |c: NetCounts| NetCounts { u: c.v, v: c.u };
            swapped_base = EditFaceBase {
                degree: turned(made_on.degree),
                count: turned(made_on.count),
                same_sense: net.same_sense,
                domain: None,
                corners: None,
            };
            (&swapped_field, &swapped_base)
        }
        Lies::Untold => {
            return Err(DocError::Invalid(
                "Edit Face can't follow its face: another version of SolidCraft made the edit on this loft, and how its net ran then isn't known; edit the face again"
                    .into(),
            ));
        }
    };
    let (laid_field, laid_base);
    let (field, made_on) = match (made_on.corners, corners(&net)) {
        // (moves given as expressions name points of the net too: scx builds none yet, PF9511)
        (Some(then), Some(now)) if moves.is_empty() => {
            let Some((laid, swapped)) = laid_on(field, &then, &now) else {
                return Err(DocError::Invalid(
                    "Edit Face can't follow its face: another version of SolidCraft made the edit, and which corner is which can't be told since the face changed; edit the face again"
                        .into(),
                ));
            };
            laid_field = laid;
            let along = |c: NetCounts| if swapped { NetCounts { u: c.v, v: c.u } } else { c };
            laid_base = EditFaceBase { degree: along(made_on.degree), count: along(made_on.count), ..*made_on };
            (&laid_field, &laid_base)
        }
        _ => (field, made_on),
    };
    let turned = made_on.domain.is_some_and(|then| turned_over(then, net.domain))
        || made_on.same_sense.zip(net.same_sense).is_some_and(|(then, now)| then != now);
    if turned {
        // A face that is trimmed too is said to be that: edited again, as a reversed face can be,
        // it would be refused for its trims (#34302).
        if net.trimmed {
            return Err(refused(NetEditRefused::Net { face: fi, why: NetRefused::Trimmed }, made_on, field, &now));
        }
        return Err(DocError::Invalid(
            "Edit Face can't follow its face: it was reversed since the edit was made (its surface now runs the other way); edit the face again"
                .into(),
        ));
    }
    let refusal = |why: NetEditRefused| {
        // Only a changed net's message names the knots. A field that moves nothing is on the
        // face's net as it is now, its knots mapped as the saved field's were.
        let knots = match why {
            NetEditRefused::NetChanged { .. } => {
                kernel::nets::face_field(&mb.body, fi, &[], kernel::nets::FieldLocks::default()).ok().map(|still| still.knots)
            }
            _ => None,
        };
        refused(why, made_on, field, &NetNow { knots, ..now.clone() })
    };
    let whole = kernel::nets::field_plus(&kernel_field(field), &moves).map_err(refusal)?;
    let edited = kernel::nets::field_face(&mb.body, fi, &whole, *keeps_directions).map_err(refusal)?;
    if now.count != made_on.count || now.degree != made_on.degree {
        let note = format!(
            "Edit Face followed a changed face: its control net {}; the edit's shape is kept over the new net",
            net_change(made_on, field, &now)
        );
        *warning = Some(match warning.take() {
            Some(prior) => format!("{prior}; {note}"),
            None => note,
        });
    }
    // The kernel's history maps every face and edge to the one it was, so the body keeps its
    // names.
    let remade = mb.remade(mb.traced().then(edited));
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = remade;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field() -> EditField {
        EditField {
            degree: NetCounts { u: 1, v: 1 },
            count: NetCounts { u: 2, v: 2 },
            knots: crate::EditKnots { u: vec![0.0, 0.0, 1.0, 1.0], v: vec![0.0, 0.0, 1.0, 1.0] },
            vectors: vec![[0.0; 3]; 4],
        }
    }

    /// A field the design keeps is checked before the kernel sees it: its degrees, counts, knots
    /// and displacements each refused in their own words.
    #[test]
    fn a_field_that_is_not_a_net_is_refused_before_the_kernel() {
        assert_eq!(field_problem(&field()), None);
        let mut f = field();
        f.degree.u = 0;
        assert_eq!(field_problem(&f), Some("each degree must be 1 to 16"));
        let mut f = field();
        f.count.v = 1;
        assert!(field_problem(&f).is_some_and(|w| w.contains("count")));
        let mut f = field();
        f.knots.u = vec![0.0, 0.5, 0.2, 1.0];
        assert!(field_problem(&f).is_some_and(|w| w.contains("knots")), "falling knots");
        let mut f = field();
        f.knots.v = vec![0.0, 0.0, 1.0];
        assert!(field_problem(&f).is_some_and(|w| w.contains("knots")), "too few knots");
        let mut f = field();
        f.vectors.pop();
        assert!(field_problem(&f).is_some_and(|w| w.contains("displacements")));
        let mut f = field();
        f.vectors[2] = [f64::NAN, 0.0, 0.0];
        assert!(field_problem(&f).is_some_and(|w| w.contains("finite")));
    }

    /// scx turns a face over by negating the interval of one direction.
    #[test]
    fn a_surface_with_one_interval_negated_was_turned_over() {
        let then = [[0.0, 1.0], [-1.0, 0.0]];
        assert!(!turned_over(then, then));
        assert!(turned_over(then, [[0.0, 1.0], [0.0, 1.0]]));
        assert!(turned_over(then, [[-1.0, 0.0], [-1.0, 0.0]]));
        assert!(!turned_over(then, [[0.0, 2.0], [-3.0, 0.0]]), "another size");
        assert!(!turned_over([[-1.0, 1.0]; 2], [[-1.0, 1.0]; 2]));
    }

    /// A field of 2 by 3 points, the one at (1, 0) moved by x and the one at (0, 2) by y: with u and
    /// v swapped it is 3 by 2, the first at (0, 1) and the second at (2, 0). Swapped twice it is
    /// itself.
    #[test]
    fn a_transposed_field_moves_the_same_points() {
        let mut vectors = vec![[0.0; 3]; 6];
        vectors[3] = [1.0, 0.0, 0.0];
        vectors[2] = [0.0, 1.0, 0.0];
        let field = EditField {
            degree: NetCounts { u: 1, v: 2 },
            count: NetCounts { u: 2, v: 3 },
            knots: crate::EditKnots { u: vec![0.0, 0.0, 1.0, 1.0], v: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0] },
            vectors,
        };
        let swapped = transposed(&field);
        assert_eq!((swapped.degree, swapped.count), (NetCounts { u: 2, v: 1 }, NetCounts { u: 3, v: 2 }));
        assert_eq!((&swapped.knots.u, &swapped.knots.v), (&field.knots.v, &field.knots.u));
        let moved = |i: usize, j: usize| swapped.vectors[i * 2 + j];
        assert_eq!((moved(0, 1), moved(2, 0)), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assert_eq!(swapped.vectors.iter().filter(|v| **v != [0.0; 3]).count(), 2);
        assert_eq!(transposed(&swapped), field);
        // v the other way: (0, 1) is (0, 0), (2, 0) is (2, 1), and a knot at 0.25 is at 0.75
        let mut knotted = swapped;
        knotted.knots.v = vec![0.0, 0.0, 0.25, 1.0, 1.0];
        let back = backward_along_v(knotted);
        assert_eq!((back.vectors[0], back.vectors[2 * 2 + 1]), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assert_eq!(back.knots.v, [0.0, 0.0, 0.75, 1.0, 1.0]);
    }

    /// How a step solidcore made on a sheet loft lies to scx's net, also where the net has the same
    /// degrees and counts both ways, 2 by 2 here: by the steps before it and the sense it was saved
    /// with. A step made here (with its surface's box), and one nothing is told of, lies as it is.
    #[test]
    fn a_solidcore_edit_of_a_loft_lies_as_the_steps_before_it_say() {
        use SavedLoftNet::{AsLofted, Edited};
        let input = |points| kernel::nets::NetInput { degree: [1, 1], knots: None, points, weights: None };
        let sheet = |points| {
            let (body, _) = kernel::nets::sheet_from_net(&input(points)).unwrap();
            kernel::nets::face_net(&body, 0, usize::MAX).unwrap()
        };
        let open = sheet(vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]], vec![[30.0, 0.0, 0.0], [30.0, 5.0, 30.0]]]);
        assert!(!closes_along_u(&open));
        let base = |sense: bool| EditFaceBase {
            degree: NetCounts { u: 1, v: 1 },
            count: NetCounts { u: 2, v: 2 },
            same_sense: Some(sense),
            domain: None,
            corners: None,
        };
        let (forward, backward) = ([0.0, 1.0], [-1.0, 0.0]);
        for (across, loft_net, sense, want) in [
            (forward, Some(AsLofted), false, Lies::Swapped { backward: false }),
            (forward, Some(Edited), true, Lies::Same),
            (backward, Some(AsLofted), true, Lies::Swapped { backward: true }),
            (backward, Some(Edited), true, Lies::Swapped { backward: true }),
            // turned over since
            (backward, Some(AsLofted), false, Lies::Untold),
            (forward, Some(AsLofted), true, Lies::Untold),
            (forward, Some(Edited), false, Lies::Untold),
            (forward, None, false, Lies::Same),
            (forward, None, true, Lies::Same),
        ] {
            let mut net = open.clone();
            net.domain = [[0.0, 1.0], across];
            assert_eq!(saved_net_lies(&base(sense), loft_net, &net), want, "{across:?}, {loft_net:?}, {sense}");
            let here = EditFaceBase { domain: Some(net.domain), ..base(sense) };
            assert_eq!(saved_net_lies(&here, loft_net, &net), Lies::Same, "made here");
        }
        // a loft of closed curves: the first and last points of each curve are one
        let mut tube = open;
        tube.count = [3, 2];
        tube.points = vec![[0.0, 0.0, 0.0], [0.0, 0.0, 30.0], [30.0, 0.0, 0.0], [30.0, 5.0, 30.0], [0.0, 0.0, 0.0], [0.0, 0.0, 30.0]];
        tube.domain = [[0.0, 1.0], forward];
        assert_eq!(saved_net_lies(&base(false), Some(AsLofted), &tube), Lies::Untold);
    }

    /// The ways an Edit Face can't follow its face each say what changed.
    #[test]
    fn can_t_follow_errors_say_what_changed() {
        let base =
            EditFaceBase { degree: NetCounts { u: 3, v: 3 }, count: NetCounts { u: 7, v: 7 }, same_sense: Some(true), domain: None, corners: None };
        let clamped = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        let field =
            EditField { degree: base.degree, count: base.count, knots: crate::EditKnots { u: clamped.clone(), v: clamped.clone() }, vectors: vec![] };
        let mut moved = clamped.clone();
        moved[5] += 0.005;
        let now =
            NetNow { degree: base.degree, count: base.count, knots: Some([clamped.clone(), clamped.clone()]), rational: false, untrims_whole: false };
        let net = refused(NetEditRefused::NetChanged { face: 2 }, &base, &field, &NetNow { count: NetCounts { u: 9, v: 7 }, ..now.clone() });
        assert!(matches!(&net, DocError::Invalid(w) if w.contains("from 7 x 7 to 9 x 7") && w.contains("net_changed")), "{net:?}");
        // The same counts: never "from 7 x 7 to 7 x 7", but what did change (#36721).
        let says = |now: &NetNow, what: &str| {
            let net = refused(NetEditRefused::NetChanged { face: 2 }, &base, &field, now);
            let want = format!("its control net still has 7 x 7 points, but {what}, and the edit moves its edges");
            assert!(matches!(&net, DocError::Invalid(w) if w.contains(&want) && w.contains("net_changed")), "{net:?}, want {want}");
        };
        says(&NetNow { knots: Some([moved.clone(), clamped.clone()]), ..now.clone() }, "its knots along u moved");
        says(&NetNow { knots: Some([clamped.clone(), moved.clone()]), ..now.clone() }, "its knots along v moved");
        says(&NetNow { knots: Some([moved.clone(), moved.clone()]), ..now.clone() }, "its knots along u and v moved");
        says(&NetNow { degree: NetCounts { u: 2, v: 3 }, ..now.clone() }, "its degrees changed from 3 x 3 to 2 x 3");
        // Where no change is found, or the knots can't be read, the message names none.
        says(&now, "is no longer the net the edit was made on");
        says(&NetNow { knots: None, ..now.clone() }, "is no longer the net the edit was made on");
        // A rational surface refuses a changed net before it looks at the edges.
        let rational = NetNow { knots: Some([clamped, moved]), rational: true, ..now.clone() };
        let rational = refused(NetEditRefused::NetChanged { face: 2 }, &base, &field, &rational);
        let want = "its knots along v moved, and a rational surface takes an edit only on the net it was made on; edit the face again (net_changed)";
        assert!(matches!(&rational, DocError::Invalid(w) if w.ends_with(want)), "{rational:?}");
        let plane = refused(NetEditRefused::Net { face: 0, why: NetRefused::NotSpline { kind: "plane" } }, &base, &field, &now);
        assert!(matches!(&plane, DocError::Invalid(w) if w.contains("now a plane surface") && w.contains("no control net to edit")), "{plane:?}");
        let trimmed = refused(NetEditRefused::Net { face: 0, why: NetRefused::Trimmed }, &base, &field, &now);
        assert!(
            matches!(&trimmed, DocError::Invalid(w) if w.contains("now trimmed") && w.contains("Convert to NURBS") && !w.contains("Untrim")),
            "{trimmed:?}"
        );
        // Where Untrim makes the face whole again as a body Edit Face takes, the message says so.
        let sheet = NetNow { untrims_whole: true, ..now.clone() };
        let sheet = refused(NetEditRefused::Net { face: 0, why: NetRefused::Trimmed }, &base, &field, &sheet);
        let way = "use Untrim on it with Restore outer boundary, edit the new body that makes, then cut that body again (trimmed)";
        assert!(matches!(&sheet, DocError::Invalid(w) if w.contains("now trimmed") && w.ends_with(way)), "{sheet:?}");
        assert_eq!(
            refused(NetEditRefused::Stopped("cancelled".into()), &base, &field, &now),
            DocError::Kernel(kernel::KernelError::Stopped("Edit Face: cancelled".into()))
        );
    }

    /// A sheet from a 2 x 5 net, one of its corners moved by an Edit Face, then its inner knot along
    /// v moved from 0.5 to 0.6 of the way: the counts stay 2 x 5, and the refusal names the knots
    /// along v (#36721). The knots along both run three times as far as before, which moves none.
    /// The sheet is rational, so its edit is taken only on the net it was made on: on a sheet that
    /// is not, the edit follows, its moved edges being this face's alone.
    #[test]
    fn a_moved_knot_under_a_moved_side_is_named() {
        let net = |inner: f64, end: f64| crate::NetData {
            degree: NetCounts { u: 1, v: 3 },
            knots: Some(crate::NetKnots { u: vec![0.0, 0.0, end, end], v: vec![0.0, 0.0, 0.0, 0.0, inner * end, end, end, end, end] }),
            control_points: [0.0, 10.0].map(|x| [0.0, 5.0, 10.0, 15.0, 20.0].map(|y| Vec3::new(x, y, 0.1 * y * y)).to_vec()).to_vec(),
            weights: Some(vec![vec![1.0, 1.0, 2.0, 1.0, 1.0]; 2]),
        };
        let mut doc = crate::Document::default();
        let sheet = doc.add_feature(FeatureKind::SurfaceFromNet { net: std::sync::Arc::new(net(0.5, 1.0)) }, Some("Net")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let made = state.bodies.first().expect("the sheet");
        let face = kernel::nets::face_net(&made.body, 0, usize::MAX).unwrap();
        let moves = [kernel::nets::PointMove { at: [0, 0], by: [0.0, 0.0, 1.0] }];
        let field = kernel::nets::face_field(&made.body, 0, &moves, kernel::nets::FieldLocks::default()).unwrap();
        let as_counts = |[u, v]: [usize; 2]| NetCounts { u: u32::try_from(u).unwrap(), v: u32::try_from(v).unwrap() };
        let [u, v] = field.knots.clone();
        let edit = FeatureKind::EditFace {
            body: made.name.clone().into(),
            face: crate::FacePick(Vec3::from(face.points[0])),
            field: EditField {
                degree: as_counts(field.degree),
                count: as_counts(field.count),
                knots: crate::EditKnots { u, v },
                vectors: field.vectors,
            },
            made_on: EditFaceBase {
                degree: as_counts(face.degree),
                count: as_counts(face.count),
                same_sense: face.same_sense,
                domain: Some(face.domain),
                corners: None,
            },
            freeform: false,
            keeps_directions: true,
            loft_net: None,
            driven: Vec::new(),
        };
        doc.add_feature(edit, Some("Edit")).unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

        doc.feature_mut(sheet).unwrap().kind = FeatureKind::SurfaceFromNet { net: std::sync::Arc::new(net(0.6, 3.0)) };
        model.evaluate(&doc);
        let error = model.results.iter().find_map(|r| r.error.as_ref()).expect("the edit can't follow").to_string();
        // The body can come back with its face's u and v the other way round.
        let (size, along) = if face.count == [2, 5] { ("2 x 5", "v") } else { ("5 x 2", "u") };
        let want = format!("its control net still has {size} points, but its knots along {along} moved");
        assert!(error.contains(&want) && error.contains("net_changed"), "{error}, want {want}");
    }

    /// An Edit Face reads and writes as `edit_face`, its pick scoped to its own body.
    #[test]
    fn an_edit_face_round_trips_and_is_scoped_to_its_body() {
        let kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "edit_face",
            "body": "Wing",
            "face": [1.0, 2.0, 3.0],
            "field": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2}, "knots": {"u": [0.0, 0.0, 1.0, 1.0], "v": [0.0, 0.0, 1.0, 1.0]}, "vectors": [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]]},
            "made_on": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2}, "same_sense": true}
        }))
        .expect("an Edit Face");
        assert_eq!(kind.face_body(), Some("Wing"));
        assert_eq!(kind.face_point_fields(), &["face"]);
        let back = serde_json::to_value(&kind).expect("written");
        assert_eq!(back.get("type").and_then(|t| t.as_str()), Some("edit_face"));
        let again: FeatureKind = serde_json::from_value(back).expect("read back");
        assert_eq!(again, kind);
    }
}
