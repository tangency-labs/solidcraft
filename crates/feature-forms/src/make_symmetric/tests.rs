//! What happens to the controls is tested in the kernel's `form_symmetry`; here the creases, the
//! record and the refusals as the user reads them.
use super::*;
use crate::primitives::Parameters;
use cad_values::Vec3;
use solidcraft_geom::prelude::*;

fn block(dimensions: [f64; 3], segments: [usize; 3]) -> Cage {
    Parameters { dimensions, segments, ..Default::default() }.build().unwrap()
}
fn find(cage: &Cage, wanted: impl Fn(Vec3) -> bool) -> usize {
    cage.points.iter().position(|&p| wanted(p)).unwrap()
}
/// The sharpness on each of the given edges.
fn sharpness(cage: &Cage, edges: &[[usize; 2]]) -> Vec<f64> {
    let on = |edge: &[usize; 2]| cage.edge_creases.iter().find(|c| c.edge == *edge || c.edge == [edge[1], edge[0]]);
    edges.iter().map(|edge| on(edge).map_or(0.0, |c| c.sharpness)).collect()
}
fn plane(normal: Vec3, offset: f64) -> MirrorPlane {
    MirrorPlane::new(normal, offset).unwrap()
}

/// Sharpness 2 on a corner at -X, 5 on its partner, 3 on an edge at -X only.
#[test]
fn a_mirror_copies_the_creases_of_the_kept_side() {
    let cage = block([40.0; 3], [2; 3]);
    let partners = Symmetry::new(&cage, 0).unwrap().partners;
    let corner = find(&cage, |p| p.x < -1.0 && p.y > 1.0 && p.z > 1.0);
    let edge = cage.edges().unwrap().into_iter().find(|e| e.iter().all(|&v| cage.points[v].x < -1.0)).unwrap();
    let edges = [edge, edge.map(|v| partners[v])];
    let seam = find(&cage, |p| p.x == 0.0);
    let creased = cage.with_creases(&[edge], &[], 3.0).unwrap();
    let creased = creased.with_creases(&[], &[corner], 2.0).unwrap().with_creases(&[], &[partners[corner]], 5.0).unwrap();
    let creased = creased.with_creases(&[], &[seam], 1.0).unwrap();
    for (keep, corners, on_edges) in
        [(MirrorKeep::Positive, 5.0, [0.0, 0.0]), (MirrorKeep::Negative, 2.0, [3.0, 3.0]), (MirrorKeep::Average, 5.0, [3.0, 3.0])]
    {
        let Made { cage: made, symmetry, .. } = mirror(&creased, plane(Vec3::X, 0.0), keep, 1e-6).unwrap();
        symmetry.validate_reflection(&made).unwrap();
        let vertices: BTreeMap<_, _> = made.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        assert_eq!(vertices, BTreeMap::from([(corner, corners), (partners[corner], corners), (seam, 1.0)]), "{keep:?}");
        assert_eq!(sharpness(&made, &edges), on_edges, "{keep:?}");
        // A crease only on the side that gives way is dropped, not written with sharpness 0.
        assert_eq!(made.edge_creases.len(), if on_edges[0] > 0.0 { 2 } else { 0 }, "{keep:?}");
    }
    // Averaged, the sharper of the two corners wins, whichever of them comes first.
    for (a, b) in [(2.0, 5.0), (5.0, 2.0)] {
        let creased = cage.with_creases(&[], &[corner], a).unwrap().with_creases(&[], &[partners[corner]], b).unwrap();
        let made = mirror(&creased, plane(Vec3::X, 0.0), MirrorKeep::Average, 1e-6).unwrap().cage;
        let vertices: BTreeMap<_, _> = made.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        assert_eq!(vertices, BTreeMap::from([(corner, 5.0), (partners[corner], 5.0)]), "{a} {b}");
    }
    // Creases that are mirrored already stay as they were written.
    let mut mirrored = cage.with_creases(&edges, &[], 4.0).unwrap();
    mirrored.edge_creases.reverse();
    assert_eq!(mirror(&mirrored, plane(Vec3::X, 0.0), MirrorKeep::Positive, 1e-6).unwrap().cage.edge_creases, mirrored.edge_creases);
}

#[test]
fn the_partners_are_recorded_and_the_kept_half_stays() {
    let original = block([6.0, 4.0, 2.0], [2, 2, 1]);
    let mut cage = original.clone();
    let pulled = find(&original, |p| p.y > 1.0);
    cage.points[pulled] += Vec3::new(0.0, 3.0, -4.0);
    let made = mirror(&cage, plane(Vec3::Y * 2.0, 0.0), MirrorKeep::Negative, 1e-6).unwrap();
    assert_eq!(made.symmetry, Symmetry::new(&original, 1).unwrap());
    assert!(made.cage.points.iter().zip(&original.points).all(|(a, b)| a.dist(*b) < 1e-12));
    assert_eq!((made.report.moved, made.report.largest_move), (1, 5.0));
}

#[test]
fn refusals_name_the_reason() {
    let error = |cage: &Cage, x: f64| mirror(cage, plane(Vec3::X, x), MirrorKeep::Positive, 1e-6).unwrap_err().to_string();
    assert_eq!(error(&block([4.0, 2.0, 2.0], [2, 1, 1]), 5.0), "subdivision: the mirror plane does not pass through the Form");
    // Both controls of each inner pair on the plane would end in one place.
    let mut flat = block([6.0, 2.0, 2.0], [3, 1, 1]);
    flat.points.iter_mut().filter(|p| p.x.abs() < 2.0).for_each(|p| p.x = 0.0);
    assert!(error(&flat, 0.0).contains("meet on it or cross it: 4)"));
    // Two corners of the kept side in one place.
    let mut doubled = block([6.0, 2.0, 2.0], [3, 1, 1]);
    let corners: Vec<usize> = (0..doubled.points.len()).filter(|&v| doubled.points[v].x > 2.0).collect();
    doubled.points[corners[0]] = doubled.points[corners[1]];
    assert!(error(&doubled, 0.0).contains("coincident"));
}
