//! What analytic surface a face of the schema 4 record lies on, with its outward side, and the
//! faces that continue a chosen face on the same surface (a hole's wall stored in halves).
//! Moving faces along their normals (offset faces, shell, draft) is SMLib's
//! (`crate::offset_backend`).

use solidcore_record::brep::{Brep, Surface};

use crate::body::Body;

/// The analytic surface a face lies on, with its outward side: kernel-api's, under the path its
/// callers always used.
pub use solidcraft_kernel_api::brep_values::Surf;
pub(crate) use solidcraft_kernel_api::brep_values::surf_from;

/// What surface face `face` of the record `b` lies on, as its record says (planes, cylinders,
/// cones, spheres and tori; `None` for a free-form face). The record's analytic surfaces have
/// their natural normals away from their axis or centre, so a face is convex when its shell
/// uses its natural side.
pub fn surf_of(b: &Brep, face: usize) -> Option<Surf> {
    let f = b.faces.get(face)?;
    surf_from(&f.surface, record_face_sense(b, face)?)
}

/// Whether face `face` of the record `b` faces the way its surface does: its normal out of the
/// material is the surface's own normal. `forward` in a shell is about the face's NURBS form,
/// which may run against its surface.
pub(crate) fn record_face_sense(b: &Brep, face: usize) -> Option<bool> {
    let f = b.faces.get(face)?;
    Some(solidcraft_kernel_api::brep_values::natural_out(b, face)? != solidcore_ops::label::form_turns(f)?)
}

/// The record edges each face of `b` uses: kernel-api's, under the path its callers always used.
pub use solidcraft_kernel_api::brep_values::face_edges;

/// Whether two faces, each given by its surface and its NURBS form, lie on one surface of
/// revolution within `tol` and face the same way (`sides`, asked only of two faces that may).
/// `false` where either way is not known.
///
/// Two faces that keep their offsets ([`Surface::kept_offset`]) are asked by their definitions:
/// one turned face moved by one distance to one side. Their nets can't say it: the kernel turns
/// them on circles of degree 3, which the recognition of a revolution doesn't read, so an offset
/// held as its net alone is one of its own, as it always was. Any other face is asked by the
/// surface it counts as ([`Surface::modelled_on`]).
pub(crate) fn one_turned_surface(
    (a, a_form): (&Surface, Option<&Surface>),
    (c, c_form): (&Surface, Option<&Surface>),
    sides: impl FnOnce() -> Option<(bool, bool)>,
    tol: f64,
) -> bool {
    if let (Some(x), Some(y)) = (a.kept_offset(a_form), c.kept_offset(c_form)) {
        return sides().is_some_and(|(x_out, y_out)| solidcore_ops::face_surface::same_offset_revolution(x, x_out, y, y_out, tol).unwrap_or(false));
    }
    let (a, c) = (a.modelled_on(a_form), c.modelled_on(c_form));
    let turned = |s: &Surface| matches!(s, Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. });
    turned(a)
        && turned(c)
        && sides().is_some_and(|(a_out, c_out)| solidcore_ops::face_surface::same_revolution(a, a_out, c, c_out, tol).unwrap_or(false))
}

/// The chosen faces and every face on the same surface joined to them (the halves of a hole's
/// wall), as face indices. Pieces of a face split on purpose (Split Face) stay apart.
pub fn with_same_surface(b: &Body, chosen: &[usize]) -> Vec<usize> {
    if b.is_mesh() {
        return chosen.to_vec();
    }
    let tol = (b.size() * 1e-7).max(1e-9) * 100.0;
    let (surfs, edges): (Vec<Option<Surf>>, Vec<Vec<u32>>) = if b.held_body().is_some() {
        // What its kernel gives: each face's exact surface and side, and its loops.
        let topology = b.topology();
        let surf = |i: usize| {
            let exact = b.face_exact(i)?;
            surf_from(&exact.surface, true)?;
            surf_from(&exact.surface, b.face_sense(i)?)
        };
        let edges = |i: usize| {
            let mut out: Vec<u32> = topology.face_edge_loops(i).unwrap_or_default().into_iter().flatten().map(|(e, _)| e).collect();
            out.sort_unstable();
            out.dedup();
            out
        };
        ((0..topology.face_count()).map(surf).collect(), (0..topology.face_count()).map(edges).collect())
    } else {
        let record = b.record();
        ((0..record.faces.len()).map(|i| surf_of(record, i)).collect(), (0..record.faces.len()).map(|i| face_edges(record, i)).collect())
    };
    let keep = b.split_keep();
    let points = |e: u32| match b.held_body() {
        Some(_) => b.edge_exact(e as usize).map(|c| crate::heal::curve_points(c.parameters(), c.interval)).unwrap_or_default(),
        None => crate::heal::edge_points(b.record(), e),
    };
    let same_pair = |i: usize, j: usize| -> bool {
        if let (Some(Some(si)), Some(Some(sj))) = (surfs.get(i), surfs.get(j)) {
            return si.same(sj, tol);
        }
        if b.held_body().is_some() {
            let (Some(a), Some(c)) = (b.face_exact(i), b.face_exact(j)) else { return false };
            let sides = || b.face_sense(i).zip(b.face_sense(j));
            one_turned_surface((&a.surface, a.form.as_ref()), (&c.surface, c.form.as_ref()), sides, tol)
        } else {
            let record = b.record();
            let (Some(a), Some(c)) = (record.faces.get(i), record.faces.get(j)) else { return false };
            let sides = || record_face_sense(record, i).zip(record_face_sense(record, j));
            one_turned_surface((&a.surface, a.nurbs.as_ref()), (&c.surface, c.nurbs.as_ref()), sides, tol)
        }
    };
    let mut out: Vec<usize> = chosen.to_vec();
    let mut grew = true;
    while grew {
        grew = false;
        for i in 0..surfs.len() {
            if out.contains(&i) {
                continue;
            }
            let mine = edges.get(i).map(Vec::as_slice).unwrap_or(&[]);
            let joins = out.iter().any(|j| {
                edges.get(*j).is_some_and(|theirs| {
                    theirs.iter().any(|e| mine.binary_search(e).is_ok() && (keep.is_empty() || !crate::heal::on_split_line(&points(*e), keep)))
                }) && same_pair(i, *j)
            });
            if joins {
                out.push(i);
                grew = true;
            }
        }
    }
    out
}
