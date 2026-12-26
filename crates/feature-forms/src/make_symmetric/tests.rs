//! What happens to the controls is tested in cad-geom's `cage_symmetry`; here the creases, the
//! record and the refusals as the user reads them.
use super::*;
use crate::primitives::Parameters;
use cad_values::Vec3;
use solidcraft_geom::prelude::*;

fn block(dimensions: [f64; 3], segments: [usize; 3]) -> Cage {
    Parameters { dimensions, segments, ..Default::default() }.build().unwrap()
}
/// 48 controls: eight columns of six, 45 degrees apart, the first on +X.
fn tube() -> Cage {
    Parameters { kind: "tube".into(), dimensions: [40.0, 40.0, 30.0], segments: [2, 2, 1], radii: [20.0, 12.0], ..Default::default() }
        .build()
        .unwrap()
}
fn turned(degrees: f64) -> impl Fn(Vec3) -> Vec3 {
    let (s, c) = cad_geom::det::sin_cos(degrees.to_radians());
    move |p| Vec3::new(p.x * c - p.y * s, p.x * s + p.y * c, p.z)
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
fn about_z(sectors: usize) -> CircularAxis {
    CircularAxis::new(Vec3::ZERO, Vec3::Z, sectors).unwrap()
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

/// Eight sectors leave one column of the tube in the kept one. The edges to both columns beside it
/// touch it, and the sharper one is copied. Its vertex crease is copied, not the one farther away.
#[test]
fn a_circular_repeat_copies_the_creases_of_the_kept_sector() {
    let cage = tube();
    // The outer top rim, one control every 45 degrees from +X on.
    let rim: Vec<usize> = (16..24).collect();
    assert!(rim.iter().enumerate().all(|(k, &v)| cage.points[v].dist(turned(45.0 * k as f64)(Vec3::new(20.0, 0.0, 15.0))) < 1e-12));
    let around = |k: usize| [rim[k % 8], rim[(k + 1) % 8]];
    let all: Vec<[usize; 2]> = (0..8).map(around).collect();
    let creased = cage.with_creases(&[around(1)], &[rim[2]], 2.0).unwrap().with_creases(&[around(2)], &[rim[5]], 5.0).unwrap();
    let keep = CircularKeep::Sector;
    for (keep, edge, vertex) in [(keep(rim[2]), 5.0, 2.0), (keep(rim[1]), 2.0, 0.0), (keep(rim[3]), 5.0, 0.0), (CircularKeep::Average, 5.0, 5.0)] {
        let Made { cage: made, symmetry, .. } = repeat(&creased, about_z(8), keep, 1e-6).unwrap();
        symmetry.validate_reflection(&made).unwrap();
        assert_eq!(sharpness(&made, &all), [edge; 8], "{keep:?}");
        assert_eq!((made.edge_creases.len(), made.vertex_creases.len()), (8, if vertex > 0.0 { 8 } else { 0 }));
        assert!(made.vertex_creases.iter().all(|c| rim.contains(&c.vertex) && c.sharpness == vertex));
    }
    // A sector without a crease takes the others' away.
    let bare = repeat(&creased, about_z(8), keep(rim[6]), 1e-6).unwrap().cage;
    assert!(bare.edge_creases.is_empty() && bare.vertex_creases.is_empty());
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
    let text = |fits: Option<&[usize]>| refused(Unsymmetric::NotRepeated { sectors: 3, fits: fits.map(<[_]>::to_vec) }).to_string();
    let repeats = "subdivision: the cage layout does not repeat 3 times around this axis";
    assert_eq!(text(Some(&[2, 4, 8])), format!("{repeats}; it repeats 2, 4 or 8 times"));
    assert_eq!(text(Some(&[5])), format!("{repeats}; it repeats 5 times"));
    assert!(text(Some(&[])).starts_with(&format!("{repeats}, nor any other number of times")));
    assert_eq!(text(None), format!("{repeats}; the cage is too large to try other numbers"));
    // What is tested for a fold, and no more: copies that overlap elsewhere are made.
    assert_eq!(
        refused(Unsymmetric::Folded).to_string(),
        "subdivision: the result would fold (a face turned over, an edge across the axis, or the axis through a face that is not its own copy); \
         move the axis to the middle of the cage, keep another sector or average all sectors"
    );
    assert_eq!(
        refused(Unsymmetric::OnAxis(2)).to_string(),
        "subdivision: points that belong around the axis would meet their copies on it (groups of copies: 2); move them off the axis, keep one \
         sector instead of the average or move the axis"
    );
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
