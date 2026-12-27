//! What analytic surface a face of the schema 4 record lies on, with its outward side, and the
//! faces that continue a chosen face on the same surface (a hole's wall stored in halves).
//! Moving faces along their normals (offset faces, shell, draft) is SMLib's
//! (`crate::offset_backend`).

use solidcore_record::brep::{Brep, Surface};
use solidcraft_math::SliceSort as _;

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
            out.sort_erased();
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
            match (b.face_exact(i), b.face_exact(j), b.face_sense(i), b.face_sense(j)) {
                (Some(a), Some(c), Some(sa), Some(sb))
                    if matches!(
                        (&a.surface, &c.surface),
                        (
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                        )
                    ) =>
                {
                    solidcore_ops::face_surface::same_revolution(&a.surface, sa, &c.surface, sb, tol).unwrap_or(false)
                }
                _ => false,
            }
        } else {
            let record = b.record();
            match (record.faces.get(i), record.faces.get(j), record_face_sense(record, i), record_face_sense(record, j)) {
                (Some(a), Some(c), Some(sa), Some(sb))
                    if matches!(
                        (&a.surface, &c.surface),
                        (
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                        )
                    ) =>
                {
                    solidcore_ops::face_surface::same_revolution(&a.surface, sa, &c.surface, sb, tol).unwrap_or(false)
                }
                _ => false,
            }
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
