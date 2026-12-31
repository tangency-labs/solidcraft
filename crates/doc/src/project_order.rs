//! Stable face projection order: outer boundary first, then holes by geometry.
//! B-rep edge indices depend on face enumeration and must not choose sketch curve IDs.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel::api::{Plane, Vec3};

use crate::{DocError, Result};

type Key = (i64, i64, i64);

/// How far apart two edge ends of `mesh` may be and still meet. A round's fitted edges end a few
/// 1e-5 mm short of their neighbours, far more than the tolerance that ranks equal areas (#8284).
pub(super) fn join_tolerance(mesh: &Mesh) -> f64 {
    let diagonal = mesh.bounds().diagonal();
    (diagonal * 1e-6).max(1e-9)
}

/// Boundary of the picked face as drawn: a closed surface cut into pieces (a cylinder or a
/// round's torus in halves) projects as the whole patch, since its seams are hidden. `slit`: see
/// [`boundary_edges`].
pub(super) fn face_edges(mesh: &Mesh, face: u32, plane: &Plane, slit: &dyn Fn(usize) -> bool) -> Result<Vec<usize>> {
    let patch = mesh.surface_patch(face as usize);
    if patch.len() > 1 {
        return family_edges(mesh, &patch.into_iter().collect(), plane, slit);
    }
    let edges = mesh.face_edges(face).into_iter().filter(|e| !mesh.seams.get(*e).copied().unwrap_or(false)).collect();
    boundary_edges(mesh, edges, &[face as usize].into_iter().collect(), plane, slit)
}

/// Full boundary of an explicitly selected analytic planar piece. Display seams
/// hide subdivisions for picking, but cannot remove a raw piece's closing edge.
pub(super) fn raw_face_edges(mesh: &Mesh, face: u32, plane: &Plane, slit: &dyn Fn(usize) -> bool) -> Result<Vec<usize>> {
    boundary_edges(mesh, mesh.face_edges(face), &[face as usize].into_iter().collect(), plane, slit)
}

/// Exterior of an exact current face family. Shared topological edges are internal;
/// geometric proximity never merges distinct edges or chooses a different face.
pub(super) fn family_edges(
    mesh: &Mesh,
    selected: &std::collections::BTreeSet<usize>,
    plane: &Plane,
    slit: &dyn Fn(usize) -> bool,
) -> Result<Vec<usize>> {
    let mut edges = Vec::new();
    for (index, faces) in mesh.edge_faces.iter().enumerate() {
        let count = faces.iter().filter(|face| selected.contains(&(**face as usize))).count();
        if count == 0 {
            continue;
        }
        if faces.len() > 2 || (faces.len() == 2 && faces.first() == faces.get(1)) {
            return Err(DocError::Invalid("face family has ambiguous edge adjacency".into()));
        }
        if count == 1 && !mesh.seams.get(index).copied().unwrap_or(false) {
            edges.push(index);
        }
    }
    boundary_edges(mesh, edges, selected, plane, slit)
}

/// `faces`: the faces the edges bound. Where boundaries touch at a vertex (a pinch: an even number of
/// boundary edge ends meet there), the walk stays on the face it came along, or else takes the first
/// edge in geometric order; either way every loop closes. An odd number is a real branch.
///
/// `slit`: whether an edge has one face on both its sides, as the line where a hole behind a flat
/// face just touches it. Such an edge bounds nothing and is left out: where it ends on the real
/// boundary it would read as a branch (#24939). `mesh` alone cannot tell it from the open edge of a
/// sheet, since it lists a face once per edge.
fn boundary_edges(mesh: &Mesh, mut edges: Vec<usize>, faces: &BTreeSet<usize>, plane: &Plane, slit: &dyn Fn(usize) -> bool) -> Result<Vec<usize>> {
    edges.retain(|e| !(mesh.edge_faces.get(*e).is_some_and(|faces| faces.len() == 1) && slit(*e)));
    let bounds = mesh.bounds();
    let origin = bounds.min;
    let local_origin = plane.to_local(origin);
    let tol = (bounds.diagonal() * 1e-8).max(1e-9);
    let join = join_tolerance(mesh);
    if !tol.is_finite() || !join.is_finite() {
        return Err(DocError::Invalid("face projection has invalid bounds".into()));
    }
    let key = |p: Vec3| -> Key {
        let p = p - origin;
        ((p.x / join).round() as i64, (p.y / join).round() as i64, (p.z / join).round() as i64)
    };
    if edges.iter().any(|e| !mesh.edges.get(*e).is_some_and(|p| p.len() >= 2 && p.iter().all(|p| p.is_finite()))) {
        return Err(DocError::Invalid("face projection has an invalid boundary edge".into()));
    }
    if edges.len() > solidcraft_sketch::MAX_LINK_ENTITIES {
        return Err(DocError::Invalid("face projection exceeds the boundary edge limit".into()));
    }
    let geometry_key = |e: usize| {
        let pts = mesh.edges.get(e).map(Vec::as_slice).unwrap_or_default();
        let b: Aabb3 = pts.iter().copied().collect();
        (key(b.min), key(b.max))
    };
    // A round that dies away at a corner leaves an edge from a point to itself: it bounds nothing,
    // and left in, it reads as a branch where the real edges meet.
    edges.retain(|e| mesh.edges.get(*e).is_some_and(|p| p.len() > 2 || p.first().zip(p.last()).is_some_and(|(a, b)| a.dist(*b) > join)));
    edges.sort_by_key(|e| geometry_key(*e));
    let mut at: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for e in &edges {
        if let Some(pts) = mesh.edges.get(*e) {
            for point in [pts.first(), pts.last()].into_iter().flatten() {
                at.entry(key(*point)).or_default().push(*e);
            }
        }
    }
    let mut used = vec![false; mesh.edges.len()];
    let mut boundaries = Vec::new();
    for start_edge in &edges {
        if used.get(*start_edge).copied().unwrap_or(true) {
            continue;
        }
        let Some(pts) = mesh.edges.get(*start_edge) else { continue };
        let (Some(a), Some(b)) = (pts.first(), pts.last()) else { continue };
        let start = if key(*a) <= key(*b) { *a } else { *b };
        let mut current = start;
        let mut edge = *start_edge;
        let mut boundary = Vec::new();
        let mut twice_area = 0.0;
        for _ in 0..edges.len() {
            let Some(pts) = mesh.edges.get(edge) else { break };
            let (Some(a), Some(b)) = (pts.first(), pts.last()) else { break };
            let forward = current.dist(*a) <= current.dist(*b);
            for pair in pts.windows(2) {
                let (Some(a), Some(b)) = (pair.first(), pair.get(1)) else { continue };
                let (a, b) = (plane.to_local(*a) - local_origin, plane.to_local(*b) - local_origin);
                twice_area += if forward { a.cross(b) } else { b.cross(a) };
            }
            current = if forward { *b } else { *a };
            if let Some(slot) = used.get_mut(edge) {
                *slot = true;
            }
            boundary.push(edge);
            if current.dist(start) <= join {
                break;
            }
            // Neighbouring quantization cells cover points on either side of a rounding
            // boundary. Connectivity is checked in world space, not in the projection.
            let (x, y, z) = key(current);
            let mut incident = Vec::new();
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let cell = (x.saturating_add(dx), y.saturating_add(dy), z.saturating_add(dz));
                        if let Some(list) = at.get(&cell) {
                            incident.extend(list.iter().copied().filter(|e| {
                                mesh.edges.get(*e).is_some_and(|p| {
                                    p.first().is_some_and(|a| a.dist(current) <= join) || p.last().is_some_and(|b| b.dist(current) <= join)
                                })
                            }));
                        }
                    }
                }
            }
            incident.sort_by_key(|e| geometry_key(*e));
            incident.dedup();
            let mut candidates: Vec<usize> = incident.iter().copied().filter(|e| !used.get(*e).copied().unwrap_or(true)).collect();
            if candidates.len() > 1 {
                // A closed edge contributes two ends at this vertex, even though it is
                // only one candidate. Count incidences before deciding this is a branch.
                let degree = incident
                    .iter()
                    .filter_map(|e| mesh.edges.get(*e))
                    .map(|p| {
                        usize::from(p.first().is_some_and(|a| a.dist(current) <= join))
                            + usize::from(p.last().is_some_and(|b| b.dist(current) <= join))
                    })
                    .sum::<usize>();
                if degree % 2 != 0 {
                    return Err(DocError::Invalid("face projection has a branched boundary".into()));
                }
                let face_of = |e: usize| -> Vec<u32> {
                    mesh.edge_faces.get(e).map(|fs| fs.iter().copied().filter(|f| faces.contains(&(*f as usize))).collect()).unwrap_or_default()
                };
                let here = face_of(edge);
                let same: Vec<usize> = candidates.iter().copied().filter(|c| face_of(*c).iter().any(|f| here.contains(f))).collect();
                if same.len() == 1 {
                    candidates = same;
                }
            }
            let Some(next) = candidates.first() else { break };
            edge = *next;
        }
        boundary.sort_by_key(|e| geometry_key(*e));
        let closed = current.dist(start) <= join;
        if !closed || !twice_area.is_finite() {
            return Err(DocError::Invalid("face projection has an open or invalid boundary".into()));
        }
        // Equal-sized holes use their geometric key, not round-off from summing the
        // same area at different positions or walking their edges in reverse.
        let area = (twice_area.abs() / (tol * bounds.diagonal().max(tol))).round() as i64;
        let first = boundary.first().copied().map(geometry_key);
        boundaries.push((area, first, boundary));
    }
    boundaries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(boundaries.into_iter().flat_map(|(_, _, edges)| edges).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// [`super::face_edges`] of a face without slits.
    fn face_edges(mesh: &Mesh, face: u32, plane: &Plane) -> Result<Vec<usize>> {
        super::face_edges(mesh, face, plane, &|_| false)
    }

    /// [`super::family_edges`] of faces without slits.
    fn family_edges(mesh: &Mesh, selected: &BTreeSet<usize>, plane: &Plane) -> Result<Vec<usize>> {
        super::family_edges(mesh, selected, plane, &|_| false)
    }

    /// An edge with the face on both its sides bounds nothing, whether it ends on the boundary or
    /// inside the face, and the boundary is the same without it. A lone edge that the body does not
    /// have on both sides is still a branch.
    #[test]
    fn an_edge_with_the_face_on_both_sides_is_no_part_of_its_boundary() {
        let v = |x: f64, y: f64| Vec3::new(x, y, 0.);
        let mut mesh = Mesh::default();
        for (a, b) in [(v(0., 0.), v(4., 0.)), (v(4., 0.), v(4., 2.)), (v(4., 2.), v(2., 2.)), (v(2., 2.), v(0., 2.)), (v(0., 2.), v(0., 0.))] {
            mesh.positions.push(a);
            mesh.edges.push(vec![a, b]);
            mesh.edge_faces.push(vec![0]);
        }
        let boundary = face_edges(&mesh, 0, &Plane::XY).unwrap();
        assert_eq!(boundary.len(), 5);
        for (a, b) in [(v(2., 2.), v(2., 1.)), (v(1., 1.), v(1., 0.5))] {
            let mut slit = mesh.clone();
            slit.edges.push(vec![a, b]);
            slit.edge_faces.push(vec![0]);
            assert!(face_edges(&slit, 0, &Plane::XY).is_err());
            let is_slit = |e: usize| e == 5;
            assert_eq!(super::face_edges(&slit, 0, &Plane::XY, &is_slit).unwrap(), boundary);
            assert_eq!(super::raw_face_edges(&slit, 0, &Plane::XY, &is_slit).unwrap(), boundary);
            assert_eq!(super::family_edges(&slit, &[0].into_iter().collect(), &Plane::XY, &is_slit).unwrap(), boundary);
        }
    }

    /// A cube's outline from above is its four sides whatever normals its mesh carries: none, too
    /// few, zero or not numbers fall back to each triangle's own normal, and so do normals
    /// averaged across its creases, as an imported mesh may have them.
    #[test]
    fn a_silhouette_takes_the_triangles_own_normal_where_the_mesh_has_no_surface_normal() {
        let corner = |i: u32| Vec3::new(f64::from(i & 1), f64::from((i >> 1) & 1), f64::from((i >> 2) & 1)) * 10.0;
        let positions: Vec<Vec3> = (0..8).map(corner).collect();
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let triangles: Vec<[u32; 3]> = quads.iter().flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]]).collect();
        let averaged: Vec<Vec3> = positions.iter().map(|p| (*p - Vec3::new(5.0, 5.0, 5.0)).normalized().unwrap_or(Vec3::Z)).collect();
        let nan = Vec3::new(f64::NAN, 0.0, 0.0);
        for normals in [Vec::new(), vec![Vec3::Z; 3], vec![Vec3::ZERO; 8], vec![nan; 8], vec![Vec3::new(f64::INFINITY, 0.0, 0.0); 8], averaged] {
            let tri_face = vec![0; triangles.len()];
            let mesh = Mesh { positions: positions.clone(), normals: normals.clone(), triangles: triangles.clone(), tri_face, ..Mesh::default() };
            let outline = super::super::silhouette(&Plane::XY, &mesh, None);
            let sides = outline.iter().filter(|g| matches!(g, solidcraft_sketch::LinkGeom::Line(a, b) if (a.dist(*b) - 10.0).abs() < 1e-9)).count();
            assert_eq!((outline.len(), sides), (4, 4), "{normals:?}: {outline:?}");
        }
    }

    #[test]
    fn face_family_omits_only_exact_shared_topological_edges() {
        let mut mesh = Mesh::default();
        for (a, b, faces) in [
            ((0., 0.), (2., 0.), vec![0]),
            ((2., 0.), (2., 1.), vec![0]),
            ((2., 1.), (0., 1.), vec![0, 1]),
            ((0., 1.), (0., 0.), vec![0]),
            ((2., 1.), (2., 2.), vec![1]),
            ((2., 2.), (0., 2.), vec![1]),
            ((0., 2.), (0., 1.), vec![1]),
        ] {
            mesh.edges.push(vec![Vec3::new(a.0, a.1, 0.), Vec3::new(b.0, b.1, 0.)]);
            mesh.positions.extend([Vec3::new(a.0, a.1, 0.), Vec3::new(b.0, b.1, 0.)]);
            mesh.edge_faces.push(faces);
        }
        let selected = [0, 1].into_iter().collect();
        let edges = family_edges(&mesh, &selected, &Plane::XY).unwrap();
        assert_eq!(edges.len(), 6);
        assert!(!edges.contains(&2));
        let geometry: Vec<_> = edges.iter().flat_map(|edge| super::super::fit_world(&Plane::XY, &mesh.edges[*edge])).collect();
        assert_eq!(super::super::merge_family_lines(geometry).unwrap().len(), 4);
        assert_eq!(family_edges(&mesh, &[0].into_iter().collect(), &Plane::XY).unwrap().len(), 4);
        mesh.edge_faces[2] = vec![0, 1, 2];
        assert!(family_edges(&mesh, &selected, &Plane::XY).is_err());
        mesh.edge_faces[2] = vec![0, 0];
        assert!(family_edges(&mesh, &selected, &Plane::XY).is_err());
    }

    #[test]
    fn coarsely_tessellated_round_silhouette_fits_an_arc() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let on = |deg: f64| Vec2::new(5. + 5. * deg.to_radians().det_cos(), 5. + 5. * deg.to_radians().det_sin());
        let mut chain = vec![Vec2::new(0., -20.)];
        chain.extend([180., 169.5, 135., 100.5, 90.].map(on));
        chain.push(Vec2::new(45., 10.));
        let mut out = Vec::new();
        super::super::fit_chain_with_arcs(&chain, Some(0.05), &mut out, super::super::ChainFit::Close);
        assert!(out.iter().any(|g| matches!(g, LinkGeom::Arc { .. })), "{out:?}");
    }

    #[test]
    fn tangent_snapping_leaves_unrelated_collinear_lines_alone() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let v = Vec2::new;
        // A rounded corner of radius 2 meeting the top edge, and an unrelated collinear edge.
        let mut out = vec![
            LinkGeom::Line(v(21., 8.), v(25., 8.)),
            LinkGeom::Arc { c: v(2.0008, 5.9992), a: v(2.2808, 8.0), b: v(0., 6.0) },
            LinkGeom::Line(v(2.0668, 8.), v(48., 8.)),
        ];
        super::super::snap_tangent_arcs(&mut out, 0.05);
        assert_eq!(out.first(), Some(&LinkGeom::Line(v(21., 8.), v(25., 8.))));
        let (Some(LinkGeom::Arc { a, .. }), Some(LinkGeom::Line(p, _))) = (out.get(1), out.get(2)) else { panic!("{out:?}") };
        assert!(a.dist(*p) < 1e-9, "{out:?}");
    }

    #[test]
    fn tangent_snapping_leaves_a_line_further_along_alone() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let v = Vec2::new;
        let y = |x: f64| 2.0 - (4.0 - x * x).sqrt();
        // The arc's end at x = 0.5 already meets the next piece; the line along y = 0 ends at
        // x = 0.3, further along the outline the other way. Snapping onto it would pull the end
        // off the piece it meets.
        let mut out = vec![
            LinkGeom::Arc { c: v(0., 2.), a: v(0.5, y(0.5)), b: v(-1.5, y(-1.5)) },
            LinkGeom::Line(v(0.3, 0.), v(10., 0.)),
            LinkGeom::Line(v(0.5, y(0.5)), v(3., 3.)),
        ];
        let before = out.clone();
        super::super::snap_tangent_arcs(&mut out, 0.05);
        assert_eq!(out.get(1), before.get(1), "{out:?}");
        let (Some(LinkGeom::Arc { a, .. }), Some(LinkGeom::Line(p, _))) = (out.first(), out.get(2)) else { panic!("{out:?}") };
        assert!(a.dist(*p) < 1e-9, "{out:?}");
    }

    #[test]
    fn tangent_snapping_gives_one_line_to_one_end_of_an_arc() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let v = Vec2::new;
        let y = |x: f64| 2.0 - (4.0 - x * x).sqrt();
        // A short arc whose two ends both lie near the end of one line: both snapping onto it
        // would shrink the arc to the tangent point.
        let mut out = vec![LinkGeom::Arc { c: v(0., 2.), a: v(-0.2, y(-0.2)), b: v(0.2, y(0.2)) }, LinkGeom::Line(v(-10., 0.), v(0., 0.))];
        super::super::snap_tangent_arcs(&mut out, 0.05);
        let Some(LinkGeom::Arc { a, b, .. }) = out.first() else { panic!("{out:?}") };
        assert!(a.dist(*b) > 0.1, "{out:?}");
    }

    #[test]
    fn tangent_snapping_moves_the_other_end_of_an_arc_to_its_next_line() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let v = Vec2::new;
        let y = |x: f64| 2.0 - (4.0 - x * x).sqrt();
        let (a, b) = (v(-0.2, y(-0.2)), v(0.2, y(0.2)));
        // The line along y = 0 ends nearest both ends of the arc but nearer b, which keeps it; a
        // takes the next line, tangent to the circle at a and ending a little past it.
        let back = (v(0., 2.) - a).normalized().map(|n| v(-n.y, n.x)).unwrap_or(Vec2::X);
        let mut out =
            vec![LinkGeom::Arc { c: v(0., 2.), a, b }, LinkGeom::Line(v(0.1, 0.), v(10., 0.)), LinkGeom::Line(a + back * 10., a + back * 0.35)];
        super::super::snap_tangent_arcs(&mut out, 0.05);
        let (Some(LinkGeom::Arc { a, b, .. }), Some(LinkGeom::Line(p, _)), Some(LinkGeom::Line(_, q))) = (out.first(), out.get(1), out.get(2)) else {
            panic!("{out:?}")
        };
        assert!(b.dist(*p) < 1e-9 && a.dist(*q) < 1e-9 && a.dist(*b) > 0.1, "{out:?}");
    }

    #[test]
    fn tangent_snapping_closes_a_conic_corner_in_any_order() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        // A square of side 150 with a conic round of 10 mm legs at each corner, fitted with lines
        // and arcs the way a silhouette is, then snapped with the pieces in each order.
        for rho in [0.1, 0.15, 0.5, 0.8, 0.9] {
            let w = rho / (1. - rho);
            let conic = |s: Vec2, apex: Vec2, e: Vec2, t: f64| {
                let (b0, b1, b2) = ((1. - t) * (1. - t), 2. * t * (1. - t) * w, t * t);
                (s * b0 + apex * b1 + e * b2) * (1. / (b0 + b1 + b2))
            };
            let v = Vec2::new;
            let corners = [
                (v(-75., 65.), v(-75., 75.), v(-65., 75.)),
                (v(65., 75.), v(75., 75.), v(75., 65.)),
                (v(75., -65.), v(75., -75.), v(65., -75.)),
                (v(-65., -75.), v(-75., -75.), v(-75., -65.)),
            ];
            let mut chain = Vec::new();
            for (s, apex, e) in corners {
                chain.extend((0..=40).map(|k| conic(s, apex, e, f64::from(k) / 40.)));
            }
            if let Some(&first) = chain.first() {
                chain.push(first);
            }
            let mut fitted = Vec::new();
            super::super::fit_chain_with_arcs(&chain, Some(212. * 1e-5), &mut fitted, super::super::ChainFit::Close);
            assert!(fitted.iter().any(|g| matches!(g, LinkGeom::Arc { .. })), "{fitted:?}");
            let ends = |g: &LinkGeom| match *g {
                LinkGeom::Line(s, t) | LinkGeom::Arc { a: s, b: t, .. } => vec![s, t],
                _ => Vec::new(),
            };
            for k in 0..fitted.len() {
                let mut out = fitted.clone();
                out.rotate_left(k);
                super::super::snap_tangent_arcs(&mut out, 212. * 1e-3);
                // Every end still meets another piece's end. An end left without a line moves a little
                // when the arc's radius is set from the lines (well under 0.01 mm here); before, ends
                // pulled onto lines further along left gaps of 0.25 to 0.55 mm.
                for (i, g) in out.iter().enumerate() {
                    for e in ends(g) {
                        let gap = out
                            .iter()
                            .enumerate()
                            .filter(|(j, _)| *j != i)
                            .flat_map(|(_, h)| ends(h))
                            .map(|x| x.dist(e))
                            .fold(f64::INFINITY, f64::min);
                        assert!(gap < 212. * 1e-3 * 0.02, "rho {rho}, rotation {k}: gap {gap} at {e:?}: {out:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_round_refitted_to_the_exact_section_still_meets_its_neighbours() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let v = Vec2::new;
        // A 10 x 10 square with an R2 round at its top right corner, fitted from mesh crossings:
        // the arc misses the round's circle (centre (8, 8)) by 5e-4 but meets the sides exactly.
        // The exact crossings lie on the circle, and the refit puts the arc on it. The outline has
        // to stay closed: a profile joins ends only within 1e-4, so a wider gap leaves none (the
        // R2 rounds of a section at y = 20 through grooved walls, tangency-labs/solidcore#2908).
        let c = v(7.9995, 7.9995);
        let (p, q) = (v(10., c.y), v(c.x, 10.));
        let exact: Vec<Vec2> =
            (0..=8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_8 / 2.).map(|t| v(8. + 2. * t.det_cos(), 8. + 2. * t.det_sin())).collect();
        let square = |top: Vec<LinkGeom>| {
            let mut out = vec![LinkGeom::Line(v(0., 0.), v(10., 0.)), LinkGeom::Line(v(10., 0.), p), LinkGeom::Arc { c, a: p, b: q }];
            out.extend(top);
            out.push(LinkGeom::Line(v(0., 10.), v(0., 0.)));
            out
        };
        // The top side a line, or an arc of radius 10 (a shallow round on it) and then a line.
        let bulge = v(c.x, 20.);
        let from = bulge + v(-(10f64.to_radians().det_sin()), -(10f64.to_radians().det_cos())) * 10.;
        let cases =
            [square(vec![LinkGeom::Line(q, v(0., 10.))]), square(vec![LinkGeom::Arc { c: bulge, a: from, b: q }, LinkGeom::Line(from, v(0., 10.))])];
        // Ends as the sketch takes them: an arc ends on the circle through its start.
        let ends = |g: &LinkGeom| match *g {
            LinkGeom::Line(s, t) => vec![s, t],
            LinkGeom::Arc { c, a, b } => vec![a, c + (b - c).normalized().unwrap_or(Vec2::X) * c.dist(a)],
            _ => Vec::new(),
        };
        for (n, fitted) in cases.into_iter().enumerate() {
            // The size of the section: the square's diagonal.
            let out = super::super::refine_rounds(fitted, &exact, 200f64.sqrt());
            for (i, g) in out.iter().enumerate() {
                for e in ends(g) {
                    let gap =
                        out.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, h)| ends(h)).map(|x| x.dist(e)).fold(f64::INFINITY, f64::min);
                    assert!(gap < 1e-9, "case {n}: gap {gap} at {e:?}: {out:?}");
                }
            }
            // Where the round meets only lines, the arc lies on the round's circle.
            if n == 0 {
                let Some(LinkGeom::Arc { c, a, b }) = out.get(2) else { panic!("{out:?}") };
                assert!(c.dist(v(8., 8.)) < 1e-9 && (c.dist(*a) - 2.).abs() < 1e-9 && (c.dist(*b) - 2.).abs() < 1e-9, "{out:?}");
            }
        }
    }

    #[test]
    fn a_round_beside_another_arc_is_refitted_when_their_joint_stays_put() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let v = Vec2::new;
        // The R2 round of a 10 x 10 square misses its circle (centre (8, 8)) by `s`, and an arc of
        // radius 10 runs on from its end. The refit moves that joint by `s`. While that is within
        // the 1e-4 a profile joins ends across, the round is refitted as before the fix for
        // tangency-labs/solidcore#2908, and the profile still closes.
        let exact: Vec<Vec2> =
            (0..=8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_8 / 2.).map(|t| v(8. + 2. * t.det_cos(), 8. + 2. * t.det_sin())).collect();
        for s in [1e-8, 1e-6, 1e-5, 5e-5, 9e-5] {
            let c = v(8., 8. + s);
            let (p, q) = (v(10., c.y), v(8., 10. + s));
            let bulge = v(8., 20. + s);
            let from = bulge + v(-(10f64.to_radians().det_sin()), -(10f64.to_radians().det_cos())) * 10.;
            let fitted = vec![
                LinkGeom::Line(v(0., 0.), v(10., 0.)),
                LinkGeom::Line(v(10., 0.), p),
                LinkGeom::Arc { c, a: p, b: q },
                LinkGeom::Arc { c: bulge, a: from, b: q },
                LinkGeom::Line(from, v(0., 10.)),
                LinkGeom::Line(v(0., 10.), v(0., 0.)),
            ];
            let out = super::super::refine_rounds(fitted, &exact, 200f64.sqrt());
            let (Some(LinkGeom::Arc { c, b, .. }), Some(LinkGeom::Arc { b: joint, .. })) = (out.get(2), out.get(3)) else { panic!("{out:?}") };
            assert!(c.dist(v(8., 8.)) < 1e-12, "shift {s}: the round is refitted: {out:?}");
            assert!(b.dist(*joint) < 1e-4, "shift {s}: {out:?}");
        }
    }

    #[test]
    fn two_arcs_refitted_the_same_way_keep_their_joint() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let v = Vec2::new;
        // The R2 round of a 10 x 10 square and the arc of radius 10 running on from it both miss
        // their circles (centres (8, 8) and (8, 20)) by `s` in the same direction. Both refits move
        // their joint from (8, 10 + s) to (8, 10), so the two refitted arcs still meet, as they do
        // before the fix for tangency-labs/solidcore#2908, even where `s` is past a profile's 1e-4.
        let round = (0..=8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_8 / 2.).map(|t| v(8. + 2. * t.det_cos(), 8. + 2. * t.det_sin()));
        let side = [261., 263., 265., 267., 269.].map(|d: f64| v(8. + 10. * d.to_radians().det_cos(), 20. + 10. * d.to_radians().det_sin()));
        let exact: Vec<Vec2> = round.chain(side).collect();
        for s in [1e-5, 2e-4, 5e-4] {
            let c = v(8., 8. + s);
            let (p, q) = (v(10., c.y), v(8., 10. + s));
            let bulge = v(8., 20. + s);
            let from = bulge + v(-(10f64.to_radians().det_sin()), -(10f64.to_radians().det_cos())) * 10.;
            let fitted = vec![
                LinkGeom::Line(v(0., 0.), v(10., 0.)),
                LinkGeom::Line(v(10., 0.), p),
                LinkGeom::Arc { c, a: p, b: q },
                LinkGeom::Arc { c: bulge, a: from, b: q },
                LinkGeom::Line(from, v(0., 10.)),
                LinkGeom::Line(v(0., 10.), v(0., 0.)),
            ];
            let out = super::super::refine_rounds(fitted, &exact, 200f64.sqrt());
            let (Some(LinkGeom::Arc { c: c1, b: b1, .. }), Some(LinkGeom::Arc { c: c2, b: b2, .. })) = (out.get(2), out.get(3)) else {
                panic!("{out:?}")
            };
            assert!(c1.dist(v(8., 8.)) < 1e-9 && c2.dist(v(8., 20.)) < 1e-9, "shift {s}: both arcs are refitted: {out:?}");
            assert!(b1.dist(*b2) < 1e-4, "shift {s}: {out:?}");
            // The lines on the arcs' other ends move with them: the whole outline stays closed.
            let ends = |g: &LinkGeom| match *g {
                LinkGeom::Line(s, t) => vec![s, t],
                LinkGeom::Arc { c, a, b } => vec![a, c + (b - c).normalized().unwrap_or(Vec2::X) * c.dist(a)],
                _ => Vec::new(),
            };
            for (i, g) in out.iter().enumerate() {
                for e in ends(g) {
                    let gap =
                        out.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, h)| ends(h)).map(|x| x.dist(e)).fold(f64::INFINITY, f64::min);
                    assert!(gap < 1e-9, "shift {s}: gap {gap} at {e:?}: {out:?}");
                }
            }
        }
    }

    #[test]
    fn closed_edges_touching_a_boundary_count_both_ends() {
        // A square touches one or two closed triangular edges at (1, 1).
        // Their shared vertex has degree 4 or 6, despite only 3 or 4 distinct edges.
        for loops in 1..=2 {
            for reverse in [false, true] {
                let v = |x, y| Vec3::new(x, y, 0.);
                let mut edges = vec![
                    vec![v(0., 0.), v(1., 0.)],
                    vec![v(1., 0.), v(1., 1.)],
                    vec![v(1., 1.), v(0., 1.)],
                    vec![v(0., 1.), v(0., 0.)],
                    vec![v(1., 1.), v(2., 1.), v(2., 2.), v(1., 1.)],
                ];
                if loops == 2 {
                    edges.push(vec![v(1., 1.), v(1., 2.), v(0.5, 2.), v(1., 1.)]);
                }
                if reverse {
                    for edge in &mut edges {
                        edge.reverse();
                    }
                    edges.reverse();
                }
                let mesh =
                    Mesh { positions: edges.iter().flatten().copied().collect(), edge_faces: vec![vec![0]; edges.len()], edges, ..Mesh::default() };
                let ordered = face_edges(&mesh, 0, &Plane::XY).unwrap();
                let expected: BTreeSet<_> = (0..mesh.edges.len()).collect();
                assert_eq!(ordered.len(), expected.len());
                assert_eq!(ordered.into_iter().collect::<BTreeSet<_>>(), expected);
            }
        }
    }

    #[test]
    fn boundaries_touching_at_a_vertex_project() {
        // Two squares of one face family meet only at the corner (1, 1): four boundary edges meet
        // there (a pinch), and the walk keeps each square's loop on its own face.
        let mut mesh = Mesh::default();
        for (face, x, y) in [(0, 0., 0.), (1, 1., 1.)] {
            let corners = [Vec3::new(x, y, 0.), Vec3::new(x + 1., y, 0.), Vec3::new(x + 1., y + 1., 0.), Vec3::new(x, y + 1., 0.)];
            mesh.positions.extend(corners);
            for i in 0..4 {
                mesh.edges.push(vec![corners[i], corners[(i + 1) % 4]]);
                mesh.edge_faces.push(vec![face]);
            }
        }
        let edges = family_edges(&mesh, &[0, 1].into_iter().collect(), &Plane::XY).unwrap();
        assert_eq!(edges.len(), 8);
        // A third edge ending at the corner leaves an odd number there: a real branch.
        mesh.edges.push(vec![Vec3::new(1., 1., 0.), Vec3::new(3., 0., 0.)]);
        mesh.edge_faces.push(vec![1]);
        assert!(family_edges(&mesh, &[0, 1].into_iter().collect(), &Plane::XY).unwrap_err().to_string().contains("branched"));
    }

    #[test]
    fn distinct_crossing_boundaries_are_not_geometrically_cancelled() {
        let mut mesh = Mesh::default();
        for (face, x, y) in [(0, 0., 0.), (1, 1., 1.)] {
            let corners = [Vec3::new(x, y, 0.), Vec3::new(x + 2., y, 0.), Vec3::new(x + 2., y + 2., 0.), Vec3::new(x, y + 2., 0.)];
            mesh.positions.extend(corners);
            for i in 0..4 {
                mesh.edges.push(vec![corners[i], corners[(i + 1) % 4]]);
                mesh.edge_faces.push(vec![face]);
            }
        }
        let edges = family_edges(&mesh, &[0, 1].into_iter().collect(), &Plane::XY).unwrap();
        assert_eq!(edges.len(), 8);
        let geom: Vec<_> = edges.iter().flat_map(|edge| super::super::fit_world(&Plane::XY, &mesh.edges[*edge])).collect();
        let mut sk = solidcraft_sketch::Sketch::new();
        let link = sk
            .add_link(solidcraft_sketch::LinkKind::Project, solidcraft_sketch::LinkSource::Face { body: "ambiguous".into(), at: Vec3::ZERO }, &geom)
            .unwrap();
        assert!(sk.update_link(&link, &geom).is_err());
    }

    #[test]
    fn family_line_normalization_preserves_corners_arcs_branches_and_retracing() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let line = |a, b| LinkGeom::Line(Vec2::new(a, 0.), Vec2::new(b, 0.));
        assert_eq!(super::super::merge_family_lines(vec![line(0., 1.), line(2., 1.)]).unwrap(), vec![line(0., 2.)]);
        for geometry in [
            vec![line(0., 1.), line(1., 0.5)],
            vec![line(0., 1.), LinkGeom::Line(Vec2::new(1., 0.), Vec2::new(2., 1e-8))],
            vec![line(0., 1.), line(1., 2.), LinkGeom::Line(Vec2::new(1., 0.), Vec2::new(1., 1.))],
            vec![line(0., 1.), line(1., 2.), LinkGeom::Conic { a: Vec2::new(1., 0.), apex: Vec2::new(2., 1.), b: Vec2::new(3., 1.), rho: 0.5 }],
            vec![
                line(0., 1.),
                line(1., 2.),
                LinkGeom::Spline {
                    pts: vec![Vec2::new(1., 0.), Vec2::new(2., 1.), Vec2::new(3., 1.)],
                    control: false,
                    degree: 2,
                    periodic: false,
                    nurbs: None,
                },
            ],
            vec![line(0., 1.), LinkGeom::Arc { c: Vec2::new(1., 1.), a: Vec2::new(1., 0.), b: Vec2::new(2., 1.) }],
            vec![line(0., 1.), line(1.00001, 2.)],
        ] {
            assert_eq!(super::super::merge_family_lines(geometry.clone()).unwrap(), geometry);
        }
    }

    #[test]
    fn family_line_normalization_large_pocket_plate() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        // A plate outline and 600 disjoint square pockets. Split every straight
        // side at its midpoint to represent coplanar face subdivision: 4808
        // input pieces exceed the former pairwise-work cap, and yield 2404 sides.
        let mut geometry = Vec::new();
        let mut expected = Vec::new();
        let pockets = (0..600).map(|i| ((i % 30) as f64 * 4., (i / 30) as f64 * 4., 2.));
        for (x, y, size) in std::iter::once((-2., -2., 130.)).chain(pockets) {
            let corners = [Vec2::new(x, y), Vec2::new(x + size, y), Vec2::new(x + size, y + size), Vec2::new(x, y + size)];
            for side in 0..4 {
                let a = corners[side];
                let b = corners[(side + 1) % 4];
                let midpoint = (a + b) * 0.5;
                geometry.extend([LinkGeom::Line(a, midpoint), LinkGeom::Line(midpoint, b)]);
                expected.push(LinkGeom::Line(a, b));
            }
        }
        assert_eq!(super::super::merge_family_lines(geometry).unwrap(), expected);

        // Nearby endpoints in adjacent grid cells must still meet.
        let epsilon = f64::EPSILON * 32.;
        let a = Vec2::new(1. - epsilon, 0.);
        let b = Vec2::new(1. + epsilon, 0.);
        assert_eq!(
            super::super::merge_family_lines(vec![LinkGeom::Line(Vec2::ZERO, a), LinkGeom::Line(b, Vec2::new(2., 0.))]).unwrap(),
            vec![LinkGeom::Line(Vec2::ZERO, Vec2::new(2., 0.))]
        );
    }

    fn rectangles() -> Mesh {
        let mut mesh = Mesh::default();
        for (x, y) in [(40.0, 30.0), (38.0, 28.0), (4.0, 2.0)] {
            let pts = [Vec3::new(-x, -y, 0.0), Vec3::new(x, -y, 0.0), Vec3::new(x, y, 0.0), Vec3::new(-x, y, 0.0)];
            mesh.positions.extend(pts);
            for i in 0..4 {
                mesh.edges.push(vec![pts[i], pts[(i + 1) % 4]]);
                mesh.edge_faces.push(vec![7]);
            }
        }
        mesh
    }

    #[test]
    fn boundaries_and_edge_identity_are_independent_of_mesh_enumeration() {
        let baseline = rectangles();
        let expected: Vec<_> =
            face_edges(&baseline, 7, &Plane::XY).unwrap().into_iter().map(|e| super::super::fit_world(&Plane::XY, &baseline.edges[e])).collect();
        for shift in 0..baseline.edges.len() {
            for reverse in [false, true] {
                let mut mesh = baseline.clone();
                mesh.edges = (0..mesh.edges.len()).map(|i| baseline.edges[(i * 5) % baseline.edges.len()].clone()).collect();
                mesh.edges.rotate_left(shift);
                if reverse {
                    mesh.edges.reverse();
                    for pts in &mut mesh.edges {
                        pts.reverse();
                    }
                }
                let actual: Vec<_> = face_edges(&mesh, 7, &Plane::XY)
                    .unwrap()
                    .into_iter()
                    .map(|e| {
                        let mut pts = mesh.edges[e].clone();
                        // Lines' direction does not change their geometry.
                        if pts.first().unwrap().x > pts.last().unwrap().x || pts.first().unwrap().y > pts.last().unwrap().y {
                            pts.reverse();
                        }
                        super::super::fit_world(&Plane::XY, &pts)
                    })
                    .collect();
                let normalized: Vec<_> = expected
                    .iter()
                    .map(|g| {
                        let solidcraft_sketch::LinkGeom::Line(a, b) = g[0] else { panic!("line") };
                        if a.x > b.x || a.y > b.y { vec![solidcraft_sketch::LinkGeom::Line(b, a)] } else { g.clone() }
                    })
                    .collect();
                assert_eq!(actual, normalized);
                let ordered = face_edges(&mesh, 7, &Plane::XY).unwrap();
                for (loop_index, chunk) in ordered.chunks(4).enumerate() {
                    let want = [40.0, 38.0, 4.0][loop_index];
                    assert!(chunk.iter().flat_map(|e| &mesh.edges[*e]).all(|p| p.x.abs() <= want));
                    assert!(chunk.iter().flat_map(|e| &mesh.edges[*e]).any(|p| p.x.abs() == want));
                }
            }
        }
    }

    #[test]
    fn rounded_boundary_arc_sweeps_survive_individual_edge_reversal() {
        use solidcraft_kernel::api::{Seg2, Vec2};
        use solidcraft_sketch::LinkGeom;
        let mut mesh = Mesh::default();
        for (extent, radius) in [(10.0, 3.0), (8.0, 1.0)] {
            for k in 0..4 {
                let angle = k as f64 * std::f64::consts::FRAC_PI_2;
                let rotate = |p: Vec2| (0..k).fold(p, |p, _| p.perp());
                let centre = rotate(Vec2::new(extent - radius, extent - radius));
                let arc = Seg2::Arc { center: centre, radius, start: angle, sweep: std::f64::consts::FRAC_PI_2 };
                let line = Seg2::Line { a: arc.point_at(1.0), b: rotate(Vec2::new(-(extent - radius), extent)) };
                for seg in [arc, line] {
                    let pts: Vec<_> = (0..=16).map(|i| Plane::XY.to_world(seg.point_at(i as f64 / 16.0))).collect();
                    mesh.positions.extend(pts.iter().copied());
                    mesh.edges.push(pts);
                    mesh.edge_faces.push(vec![2]);
                }
            }
        }
        let normalized = |mesh: &Mesh| -> Vec<Vec<LinkGeom>> {
            face_edges(mesh, 2, &Plane::XY)
                .unwrap()
                .into_iter()
                .map(|e| {
                    super::super::fit_world(&Plane::XY, &mesh.edges[e])
                        .into_iter()
                        .map(|g| match g {
                            LinkGeom::Line(a, b) if (a.x, a.y) > (b.x, b.y) => LinkGeom::Line(b, a),
                            g => g,
                        })
                        .collect()
                })
                .collect()
        };
        let expected = normalized(&mesh);
        for shift in 0..mesh.edges.len() {
            let mut permuted = mesh.clone();
            permuted.edges = (0..mesh.edges.len()).map(|i| mesh.edges[(i * 5 + shift) % mesh.edges.len()].clone()).collect();
            for (i, points) in permuted.edges.iter_mut().enumerate() {
                if i % 2 == 0 {
                    points.reverse();
                }
            }
            let actual = normalized(&permuted);
            for (a, b) in actual.iter().zip(&expected) {
                assert_eq!(a.len(), b.len());
                for (a, b) in a.iter().zip(b) {
                    match (a, b) {
                        (LinkGeom::Line(a, b), LinkGeom::Line(c, d)) => assert!(a.dist(*c) < 1e-9 && b.dist(*d) < 1e-9),
                        (LinkGeom::Arc { c, a, b }, LinkGeom::Arc { c: cc, a: aa, b: bb }) => {
                            assert!(c.dist(*cc) < 1e-9 && a.dist(*aa) < 1e-9 && b.dist(*bb) < 1e-9);
                        }
                        _ => panic!("boundary changed kind"),
                    }
                }
            }
        }
    }

    /// A 100 mm square whose edges each end `gap` short of the next one's start.
    fn square_with_gaps(gap: f64) -> Mesh {
        let corners = [Vec3::new(0., 0., 0.), Vec3::new(100., 0., 0.), Vec3::new(100., 100., 0.), Vec3::new(0., 100., 0.)];
        let mut mesh = Mesh::default();
        mesh.positions.extend(corners);
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            let back = (a - b).normalized().unwrap() * gap;
            mesh.edges.push(vec![a, b + back]);
            mesh.edge_faces.push(vec![0]);
        }
        mesh
    }

    #[test]
    fn edges_of_a_round_that_end_a_hair_short_of_their_neighbours_still_close() {
        // A fitted round's edges end a few 1e-5 mm from the vertex they share (#8284).
        let mesh = square_with_gaps(3e-5);
        assert_eq!(face_edges(&mesh, 0, &Plane::XY).unwrap().len(), 4);
        // A real gap is still an open boundary.
        let open = square_with_gaps(1e-2);
        assert!(face_edges(&open, 0, &Plane::XY).unwrap_err().to_string().contains("open"));
    }

    #[test]
    fn an_edge_from_a_point_to_itself_is_not_a_branch() {
        // Where a round dies away at a corner, the mesh keeps a zero-length edge there (#8284).
        let mut mesh = square_with_gaps(0.);
        for corner in mesh.positions.clone() {
            mesh.edges.push(vec![corner, corner]);
            mesh.edge_faces.push(vec![0, 1]);
        }
        assert_eq!(face_edges(&mesh, 0, &Plane::XY).unwrap().len(), 4);
    }

    #[test]
    fn curve_ends_a_hair_apart_become_one_point_and_distant_ones_stay() {
        use solidcraft_kernel::api::Vec2;
        use solidcraft_sketch::LinkGeom;
        let mut geom = vec![
            LinkGeom::Line(Vec2::new(0., 0.), Vec2::new(10., 0.)),
            LinkGeom::Spline {
                pts: vec![Vec2::new(10. + 3e-5, 2e-5), Vec2::new(11., 1.), Vec2::new(12., 5.)],
                control: true,
                degree: 3,
                periodic: false,
                nurbs: None,
            },
            LinkGeom::Line(Vec2::new(12., 5. - 1e-5), Vec2::new(0., 0.1)),
        ];
        super::super::meet_at_shared_ends(&mut geom, 1e-4);
        assert_eq!(
            geom[1],
            LinkGeom::Spline {
                pts: vec![Vec2::new(10., 0.), Vec2::new(11., 1.), Vec2::new(12., 5.)],
                control: true,
                degree: 3,
                periodic: false,
                nurbs: None
            }
        );
        assert_eq!(geom[2], LinkGeom::Line(Vec2::new(12., 5.), Vec2::new(0., 0.1)));
    }

    #[test]
    fn incomplete_and_branched_boundaries_are_reported_without_partial_geometry() {
        let mut open = rectangles();
        open.edges.pop();
        open.edge_faces.pop();
        assert!(face_edges(&open, 7, &Plane::XY).unwrap_err().to_string().contains("open"));
        let mut branched = rectangles();
        branched.edges.push(vec![Vec3::new(-40.0, -30.0, 0.0), Vec3::ZERO]);
        branched.edge_faces.push(vec![7]);
        assert!(face_edges(&branched, 7, &Plane::XY).is_err());
        let mut invalid = rectangles();
        invalid.edges[0].push(Vec3::new(f64::NAN, 0.0, 0.0));
        assert!(face_edges(&invalid, 7, &Plane::XY).unwrap_err().to_string().contains("invalid"));
    }

    #[test]
    fn equal_area_holes_use_geometric_order_after_translation() {
        let mut baseline = rectangles();
        baseline.edges.truncate(4);
        baseline.edge_faces.truncate(4);
        for x in [-12.0, 12.0] {
            let pts = [Vec3::new(x - 2.0, -2.0, 0.0), Vec3::new(x + 2.0, -2.0, 0.0), Vec3::new(x + 2.0, 2.0, 0.0), Vec3::new(x - 2.0, 2.0, 0.0)];
            for i in 0..4 {
                baseline.edges.push(vec![pts[i], pts[(i + 1) % 4]]);
                baseline.edge_faces.push(vec![7]);
            }
        }
        let shift = Vec3::new(12345.6789, -23456.7891, 987.0);
        for p in &mut baseline.positions {
            *p += shift;
        }
        for points in &mut baseline.edges {
            for p in points {
                *p += shift;
            }
        }
        for offset in 0..baseline.edges.len() {
            let mut mesh = baseline.clone();
            mesh.edges = (0..mesh.edges.len()).map(|i| baseline.edges[(i * 5 + offset) % baseline.edges.len()].clone()).collect();
            for (i, points) in mesh.edges.iter_mut().enumerate() {
                if i % 2 == 0 {
                    points.reverse();
                }
            }
            let order = face_edges(&mesh, 7, &Plane::XY).unwrap();
            assert!(order[4..8].iter().flat_map(|e| &mesh.edges[*e]).all(|p| p.x < shift.x));
            assert!(order[8..12].iter().flat_map(|e| &mesh.edges[*e]).all(|p| p.x > shift.x));
        }
    }
}
