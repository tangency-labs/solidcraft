//! Evaluation of Edit Face (`FeatureKind::EditFace`, `kernel::nets::field_face`): one face of a
//! body (a B-spline face, or an analytic face on its exact NURBS form) displaced in place by the offset field the feature keeps, added again on every
//! evaluation, so the edit follows the face through upstream changes (never baked). Where it
//! cannot follow, the feature fails naming what changed: the face gone, split or merged where it
//! was picked, reversed, trimmed, on a surface with no net (a blend by its definition), or its net
//! changed under a moved side.

use super::*;
use crate::{EditFaceBase, EditField, NetCounts};
use kernel::nets::{FaceField, NetEditRefused, NetRefused};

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

/// A net's point counts as words: `7 x 7`.
fn counts(c: NetCounts) -> String {
    format!("{} x {}", c.u, c.v)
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

/// Why the face's net, read now, can no longer take the edit, in the words of what changed.
fn changed_face(why: &NetRefused) -> String {
    match why {
        NetRefused::NotSpline { kind } => {
            format!("it is now a {kind} surface, which has no control net to edit")
        }
        NetRefused::Trimmed => "it is now trimmed: an upstream change cut or split it inside its surface".to_owned(),
        why => why.to_string(),
    }
}

/// The kernel's refusal of the field as the design's error: stopped work is the kernel's, a net
/// changed under a moved side says what it was and is, any other refusal keeps its code.
fn refused(why: NetEditRefused, made_on: &EditFaceBase, now: NetCounts) -> DocError {
    match why {
        NetEditRefused::Stopped(words) => DocError::Kernel(kernel::KernelError::Stopped(format!("Edit Face: {words}"))),
        NetEditRefused::NetChanged { .. } => DocError::Invalid(format!(
            "Edit Face can't follow its face: its control net changed from {} to {} points, and the edit moves its edges; edit the face again (net_changed)",
            counts(made_on.count),
            counts(now)
        )),
        NetEditRefused::Net { why, .. } => DocError::Invalid(format!("Edit Face can't follow its face: {} ({})", changed_face(&why), why.code())),
        why => DocError::Invalid(format!("Edit Face: {why} ({})", why.code())),
    }
}

/// `EditFace`: the face of `body` at the feature's pick displaced by its field.
pub(super) fn eval(f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::EditFace { body, face, field, made_on, freeform } = &f.kind else {
        return Err(DocError::Invalid("Edit Face: not an Edit Face".into()));
    };
    if let Some(why) = field_problem(field) {
        return Err(DocError::Invalid(format!("Edit Face: {why}")));
    }
    let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let fi = followed_face(body, &mb, face.0)?;
    // An analytic face is taken on its exact form, and an offset on its certified net, only where
    // Convert to freeform was picked.
    if !freeform {
        let kind = match kernel::nets::face_net(&mb.body, fi, usize::MAX) {
            Err(NetRefused::NotSpline { kind }) => Some(format!("a {kind} surface")),
            Ok(net) if net.offset => Some("kept as an offset of another surface".to_owned()),
            _ => None,
        };
        if let Some(kind) = kind {
            return Err(DocError::Invalid(format!(
                "Edit Face can't follow its face: it is now {kind}; edit it again with Convert to freeform (not_spline)"
            )));
        }
    }
    let net = kernel::nets::edit_net(&mb.body, fi, usize::MAX)
        .map_err(|why| DocError::Invalid(format!("Edit Face can't follow its face: {} ({})", changed_face(&why), why.code())))?;
    if let (Some(then), Some(now)) = (made_on.same_sense, net.same_sense)
        && then != now
    {
        return Err(DocError::Invalid(
            "Edit Face can't follow its face: it was reversed since the edit was made (its surface now runs the other way); edit the face again"
                .into(),
        ));
    }
    let as_counts = |c: [usize; 2]| NetCounts { u: u32::try_from(c[0]).unwrap_or(u32::MAX), v: u32::try_from(c[1]).unwrap_or(u32::MAX) };
    let (now_count, now_degree) = (as_counts(net.count), as_counts(net.degree));
    let edited = kernel::nets::field_face(&mb.body, fi, &kernel_field(field)).map_err(|why| refused(why, made_on, now_count))?;
    if now_count != made_on.count || now_degree != made_on.degree {
        let note = format!(
            "Edit Face followed a changed face: its net was {} points, now {}; the edit's shape is kept over the new net",
            counts(made_on.count),
            counts(now_count)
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

    /// The ways an Edit Face can't follow its face each say what changed.
    #[test]
    fn can_t_follow_errors_say_what_changed() {
        let base = EditFaceBase { degree: NetCounts { u: 3, v: 3 }, count: NetCounts { u: 7, v: 7 }, same_sense: Some(true) };
        let net = refused(NetEditRefused::NetChanged { face: 2 }, &base, NetCounts { u: 9, v: 7 });
        assert!(matches!(&net, DocError::Invalid(w) if w.contains("from 7 x 7 to 9 x 7") && w.contains("net_changed")), "{net:?}");
        let plane = refused(NetEditRefused::Net { face: 0, why: NetRefused::NotSpline { kind: "plane" } }, &base, base.count);
        assert!(matches!(&plane, DocError::Invalid(w) if w.contains("now a plane surface") && w.contains("no control net to edit")), "{plane:?}");
        let trimmed = refused(NetEditRefused::Net { face: 0, why: NetRefused::Trimmed }, &base, base.count);
        assert!(matches!(&trimmed, DocError::Invalid(w) if w.contains("now trimmed")), "{trimmed:?}");
        assert_eq!(
            refused(NetEditRefused::Stopped("cancelled".into()), &base, base.count),
            DocError::Kernel(kernel::KernelError::Stopped("Edit Face: cancelled".into()))
        );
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
