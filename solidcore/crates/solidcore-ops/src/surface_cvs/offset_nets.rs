//! Faces kept as an offset ([`Face::keeps_offset`]: a base, a distance and a bound, the certified
//! net beside them), read and edited on that net, the surface such a face counts as everywhere
//! ([`Face::modelled`]; tangency-labs/solidcraft#32919).
//!
//! A net read or edit is of the net a face lies on. Such a face lies on its certified net, within
//! the stated bound of the offset, so [`on_offset_nets`] gives the body with each of them a plain
//! spline face on that net, for every function of [`super`] to take as it takes any other; and
//! [`keep_offset_definitions`] gives the definition back to each face an edit left on the very net
//! it had. An edited face, and a neighbour that followed a moved side, is no longer the offset, so
//! it stays the plain spline the edit made. No other blend is read so: a round's net is not a net
//! its face was modelled with.

use std::borrow::Cow;

use solidcore_record::brep::{Brep, Face};

/// Whether `face` is kept as an offset with its certified net beside the definition
/// ([`Face::keeps_offset`]).
#[must_use]
pub fn keeps_offset(face: &Face) -> bool {
    face.keeps_offset()
}

/// `body` with every face kept as an offset ([`keeps_offset`]) a plain spline face on its
/// certified net, its domain and trims as they are (they are the net's); `body` itself where it
/// has none.
#[must_use]
pub fn on_offset_nets(body: &Brep) -> Cow<'_, Brep> {
    if !body.faces.iter().any(keeps_offset) {
        return Cow::Borrowed(body);
    }
    let mut out = body.clone();
    for face in &mut out.faces {
        if !keeps_offset(face) {
            continue;
        }
        if let Some(net) = face.nurbs.take() {
            face.surface = net.into_inner();
        }
    }
    Cow::Owned(out)
}

/// Gives each face of `after` its definition back where `before` keeps it as an offset
/// ([`keeps_offset`]) and an edit of `before`'s faces `edited`, made on [`on_offset_nets`], left
/// it on the very net it had. The faces are in `before`'s order. Returns the faces given their
/// definition back, ascending.
pub fn keep_offset_definitions(before: &Brep, after: &mut Brep, edited: &[usize]) -> Vec<usize> {
    let mut kept = Vec::new();
    for (i, (was, now)) in before.faces.iter().zip(&mut after.faces).enumerate() {
        let same = keeps_offset(was)
            && !edited.contains(&i)
            && now.nurbs.is_none()
            && was.nurbs.as_deref() == Some(&now.surface);
        if same {
            now.surface = was.surface.clone();
            now.nurbs.clone_from(&was.nurbs);
            kept.push(i);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::Body;
    use crate::offset::offset_sheet_defined;
    use crate::surface_cvs::{
        control_net, convert_faces, convert_faces_unchecked, face_surface_net, move_face_cvs,
        surface_kind, ConvertRefusal, FaceConverted, NetRefusal,
    };
    use crate::sweep::{loft_sheet, Curve};
    use crate::Contract;

    /// A sheet skinned between two cubic arches 30 apart along y, over x from 0 to 30, moved up
    /// by 2 and kept as that offset.
    fn moved() -> Brep {
        let fixes = solidcore::kernel::UpstreamFixes::NAMES;
        crate::session::set_thread_fixes(fixes.iter().copied()).unwrap();
        let arch = |y: f64, z: f64| {
            vec![Curve::Nurbs {
                degree: 3,
                points: vec![
                    [0.0, y, 0.0, 1.0],
                    [10.0, y, z, 1.0],
                    [20.0, y, z, 1.0],
                    [30.0, y, 0.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            }]
        };
        let sheet: Body = loft_sheet(&[arch(0.0, 6.0), arch(30.0, 5.0)], 1).unwrap().0;
        offset_sheet_defined(&sheet, 2.0, Contract::Closed).unwrap();
        sheet.to_record().unwrap().0
    }

    /// The kept offset's record is one face with its net beside its definition: read as it is it
    /// has no net of its own, on its nets it is a plain spline face on that very net, whose reads
    /// answer. Its definition goes back to it whole while the net is as it was, and not once the
    /// face is named edited or a point of its net has moved.
    #[test]
    fn a_kept_offset_is_read_on_its_net_and_keeps_its_definition_until_that_changes() {
        let body = moved();
        assert!(body.faces.iter().all(keeps_offset));
        let refused = face_surface_net(&body, 0, usize::MAX).unwrap_err();
        assert_eq!(refused, NetRefusal::NotSpline { kind: "blend" });
        let nets = on_offset_nets(&body).into_owned();
        assert_eq!(Some(&nets.faces[0].surface), body.faces[0].nurbs.as_deref());
        assert!(nets.faces[0].nurbs.is_none() && !keeps_offset(&nets.faces[0]));
        assert!(!face_surface_net(&nets, 0, usize::MAX).unwrap().trimmed);
        let net = control_net(&nets).unwrap();

        let mut back = nets.clone();
        assert_eq!(keep_offset_definitions(&body, &mut back, &[]), [0]);
        assert_eq!(back, body);
        let mut named = nets.clone();
        assert!(keep_offset_definitions(&body, &mut named, &[0]).is_empty());
        assert_eq!(named, nets);

        let [x, y, z] = net.points[net.cols + 1];
        let lifted = [((1, 1), [x, y, z + 1.0])];
        let mut edited = move_face_cvs(&nets, 0, &lifted).unwrap();
        assert!(keep_offset_definitions(&body, &mut edited, &[]).is_empty());
        assert!(edited.faces[0].nurbs.is_none());
    }

    /// A conversion to NURBS puts a kept offset on the very net it is read on, box and trims as
    /// they were, with its definition gone: it was an `offset`, so it is not one that was a spline
    /// already, which it is when asked again. The same where its bound was only sampled. A face
    /// whose record has the definition without the net keeps no offset, and is refused as a blend.
    #[test]
    fn a_kept_offset_converts_to_its_own_net() {
        let body = moved();
        let nets = on_offset_nets(&body).into_owned();
        let now = surface_kind(&nets.faces[0].surface);
        for unchecked in [&[][..], &[0]] {
            let (made, report) = convert_faces_unchecked(&body, &[0], unchecked).unwrap();
            assert_eq!(made, nets, "{unchecked:?}");
            let was = "offset";
            assert_eq!(report, [FaceConverted { face: 0, was, now }]);
            assert!(!report[0].already());
        }
        let (again, report) = convert_faces(&nets, &[0]).unwrap();
        assert_eq!(again, nets);
        assert!(report[0].already());

        let mut bare = body.clone();
        bare.faces[0].nurbs = None;
        let kind = "blend";
        assert_eq!(
            convert_faces(&bare, &[0]),
            Err(ConvertRefusal::Definition { face: 0, kind })
        );
    }

    /// A body with no kept offset is lent as it is.
    #[test]
    fn a_body_with_no_kept_offset_is_borrowed() {
        let mut body = moved();
        for face in &mut body.faces {
            face.surface = face.nurbs.take().unwrap().into_inner();
        }
        assert!(matches!(on_offset_nets(&body), Cow::Borrowed(_)));
    }
}
