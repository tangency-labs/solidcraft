use super::*;
use crate::history::BodyHistory;

/// `p` moved by the column-major affine `matrix`.
fn moved(matrix: [[f64; 4]; 4], p: Vec3) -> Vec3 {
    Vec3::new(
        matrix[0][0] * p.x + matrix[1][0] * p.y + matrix[2][0] * p.z + matrix[3][0],
        matrix[0][1] * p.x + matrix[1][1] * p.y + matrix[2][1] * p.z + matrix[3][1],
        matrix[0][2] * p.x + matrix[1][2] * p.y + matrix[2][2] * p.z + matrix[3][2],
    )
}

/// A placement moves the body and nothing else: the same faces, edges and vertices in the same
/// order, every vertex moved by the matrix, and the history the identity's.
fn assert_topology(source: &Body, placed: &Body, matrix: [[f64; 4]; 4]) {
    assert_eq!(source.face_count(), placed.face_count());
    assert_eq!(source.edge_count(), placed.edge_count());
    assert_eq!(source.vertex_count(), placed.vertex_count());
    for v in 0..source.vertex_count() {
        let (a, b) = (source.vertex_point(v).unwrap(), placed.vertex_point(v).unwrap());
        assert!(b.dist(moved(matrix, a)) < 1e-9, "vertex {v}: {b:?} vs {:?}", moved(matrix, a));
    }
    assert_eq!(placed.history(), Some(&<crate::history::History as BodyHistory>::identity(source)));
}

/// A cylinder whose wall is one face with a seam.
fn periodic_cylinder() -> Body {
    crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap()
}

#[test]
fn a_rigid_motion_keeps_the_topology_and_volume() {
    let body = periodic_cylinder();
    let before = crate::measure(&body).unwrap().volume;
    for matrix in [
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]],
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [10., 10., 0., 1.]],
        [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [10., 10., 30., 1.]],
    ] {
        let placed = transform_matrix(&body, matrix).unwrap();
        assert_topology(&body, &placed, matrix);
        let after = crate::measure(&placed).unwrap().volume;
        assert!((after - before).abs() < 1e-6 * before, "{after} vs {before}");
    }
    let rigid = transform(&body, Vec3::new(10., 10., 30.), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2).unwrap();
    assert_topology(&body, &rigid, [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [10., 10., 30., 1.]]);
}

/// A copy of a rod moved along and turned a quarter about the axes takes the rod's exact box,
/// moved, as its own; one turned 30 degrees about Y a box around it: the rod's box, x and y -10 to
/// 10 and z 0 to 20, reaches 10 cos 30 + 20 sin 30 in x. The rod's box is measured once: a copy of
/// a copy still reads it.
#[test]
fn a_placed_copy_takes_its_sources_box_moved() {
    let body = periodic_cylinder();
    let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-6;
    let quarter = [[0., 0., -1., 0.], [0., 1., 0., 0.], [1., 0., 0., 0.], [5., 0., 0., 1.]];
    let turned = transform_matrix(&body, quarter).unwrap();
    let (b, exact) = turned.conservative_bounds().unwrap();
    assert!(exact && near(b.min, Vec3::new(5., -10., -10.)) && near(b.max, Vec3::new(25., 10., 10.)), "{b:?}");
    assert!(body.has_cached_bounds(), "the rod's own box was measured");
    let own = Body::of_brep(turned.scx().unwrap().clone()).exact_bounds().unwrap();
    assert!(near(b.min, own.min) && near(b.max, own.max), "{b:?} against {own:?}");
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    let tilt = [[cos, 0., -sin, 0.], [0., 1., 0., 0.], [sin, 0., cos, 0.], [0., 0., 0., 1.]];
    let tilted =
        transform_matrix(&transform_matrix(&body, [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 7., 0., 1.]]).unwrap(), tilt).unwrap();
    let (b, exact) = tilted.conservative_bounds().unwrap();
    assert!(
        !exact && near(b.min, Vec3::new(-10. * cos, -3., -10. * sin)) && near(b.max, Vec3::new(10. * cos + 20. * sin, 17., 20. * cos + 10. * sin)),
        "{b:?}"
    );
}

/// A mirrored body measures as its source does, its box mirrored.
#[test]
fn a_mirrored_body_measures_as_its_source() {
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    for (what, body) in [
        ("long box", crate::box_solid(Vec3::new(100., 0., 0.), Vec3::new(150., 900., 50.)).unwrap()),
        ("cylinder", crate::cylinder(Vec3::new(50., 0., 0.), Vec3::Z, 10.0, 100.0).unwrap()),
    ] {
        let mirrored = transform_matrix(&body, mirror).unwrap();
        assert_topology(&body, &mirrored, mirror);
        let (want, got) = (crate::measure(&body).unwrap(), crate::measure(&mirrored).unwrap_or_else(|e| panic!("{what}: {e}")));
        assert!((got.volume - want.volume).abs() < 1e-9 * want.volume, "{what}: volume {}, expected {}", got.volume, want.volume);
    }
}

/// A mirrored cylinder keeps its two end circles as circles of the same radius.
#[test]
fn a_mirrored_cylinder_keeps_its_circles() {
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let body = crate::cylinder(Vec3::new(50., 0., 0.), Vec3::Z, 10.0, 100.0).unwrap();
    let mirrored = transform_matrix(&body, mirror).unwrap();
    let circles = (0..mirrored.edge_count())
        .filter_map(|e| match mirrored.edge_exact(e) {
            Some((scx_curve::Curve::Circle(c), _)) => Some(c),
            _ => None,
        })
        .inspect(|c| {
            assert!((c.radius().mm() - 10.).abs() < 1e-12);
            let o = c.frame().origin();
            assert!((o.x + 50.).abs() < 1e-12 && o.y.abs() < 1e-12, "centre {o:?}");
        })
        .count();
    assert_eq!(circles, 2);
}

/// A scaling or shear of a box keeps its faces planes and its topology; the volume is the
/// determinant's (#14422).
#[test]
fn a_box_scaled_or_sheared_keeps_its_planes() {
    let planes = |b: &Body| (0..b.face_count()).all(|f| matches!(b.face_exact(f), Some(scx_surface::Surface::Plane(_))));
    let volume = |b: &Body| crate::measure(b).unwrap().volume;
    let source = crate::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    assert!(planes(&source));
    for (matrix, want) in [
        ([[2., 0., 0., 0.], [0., 3., 0., 0.], [0., 0., 0.5, 0.], [0., 0., 0., 1.]], 3000.),
        ([[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1.0001, 0.], [5., 0., 0., 1.]], 1000.1),
        ([[1., 0., 0., 0.], [0.5, 1., 0., 0.], [0., 0., 2., 0.], [0., 0., 0., 1.]], 2000.),
        ([[-2., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]], 2000.),
    ] {
        let scaled = transform_matrix(&source, matrix).unwrap();
        assert_topology(&source, &scaled, matrix);
        assert!(planes(&scaled));
        assert!((volume(&scaled) - want).abs() < 1e-6, "{} vs {want}", volume(&scaled));
    }
    let stretched = transform_matrix(&periodic_cylinder(), [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 2., 0.], [0., 0., 0., 1.]]).unwrap();
    assert!((volume(&stretched) - 4000. * std::f64::consts::PI).abs() < 1e-6, "{}", volume(&stretched));
}

/// A turned L-block with a square hole, scaled by different factors, has faces whose planes' axes
/// are no longer square to each other. Each face still measures its own area and centroid: the
/// map takes the centroid with it, and the area grows by the length of the unit normal's image
/// under the map's cofactors. Equal factors, which keep the axes square, measure so too.
#[test]
fn a_turned_body_scaled_unevenly_measures_each_face() {
    use solidcraft_values::{Loop2, Region2, Vec2};
    let square = |a: f64, b: f64| vec![Vec2::new(a, a), Vec2::new(a, b), Vec2::new(b, b), Vec2::new(b, a)];
    let ell = [(0., 0.), (20., 0.), (20., 10.), (10., 10.), (10., 20.), (0., 20.)].map(|(x, y)| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&ell), holes: vec![Loop2::polygon(&square(2., 6.))] };
    let mut plane = solidcraft_values::Plane::XY;
    (plane.origin, plane.x, plane.y) = (Vec3::new(3., -2., 5.), Vec3::new(0.8, 0.6, 0.), Vec3::new(-0.36, 0.48, 0.8));
    let source = crate::extrude(&plane, &[region], 0.0, 4.0).unwrap().pop().unwrap();
    let before = source.faces(0.01).unwrap();
    assert_eq!(before.len(), 12);
    for by in [[2., 1., 1.], [0.5, 1., 1.], [1., 3., 0.25], [2., 2., 2.]] {
        let [a, b, c] = by;
        let matrix = [[a, 0., 0., 0.], [0., b, 0., 0.], [0., 0., c, 0.], [1., 2., 3., 1.]];
        let scaled = transform_matrix(&source, matrix).unwrap();
        for (was, is) in before.iter().zip(scaled.faces(0.01).unwrap()) {
            let n = was.plane_normal.unwrap();
            let area = was.area * Vec3::new(b * c * n.x, a * c * n.y, a * b * n.z).len();
            assert!((is.area - area).abs() < 1e-6 * area, "{by:?}, face {}: {} mm2, not {area}", is.index, is.area);
            let centre = moved(matrix, was.centroid);
            assert!(is.centroid.dist(centre) < 1e-6, "{by:?}, face {}: at {:?}, not {centre:?}", is.index, is.centroid);
        }
    }
}

/// A translation past what scx holds is refused, not stored.
#[test]
fn a_translation_past_the_coordinate_ceiling_is_refused() {
    let body = crate::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    let far = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [1e300, 0., 0., 1.]];
    assert!(transform_matrix(&body, far).is_err());
}

#[test]
fn rigid_reads_rotations_only() {
    let turn = [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [1., 2., 3., 1.]];
    let r = Rigid::of_matrix(&turn).unwrap();
    assert_eq!(r.matrix(), turn);
    assert_eq!(r.point([1., 0., 0.]), [1., 3., 3.]);
    assert!(Rigid::of_matrix(&[[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]).is_none());
    assert!(Rigid::of_matrix(&[[2., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]).is_none());
}

/// Rounded bodies, by what their rounds are: a cylinder's rim (the 900-copy pattern's part), a
/// box's edge, a boss on a plate, a tee of two cylinders and a round where a slanted plane cuts a
/// cylinder.
fn rounded_bodies() -> Vec<(&'static str, Body)> {
    let mut out = Vec::new();
    let rim = crate::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 6.0).unwrap();
    out.push(("cylinder rim", crate::fillet(&rim, &[Vec3::new(3.0, 0.0, 6.0)], 1.0).unwrap()));
    let block = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    out.push(("box edge", crate::fillet(&block, &[Vec3::new(5.0, 0.0, 10.0)], 2.0).unwrap()));
    let plate = crate::box_solid(Vec3::new(-10.0, -10.0, -4.0), Vec3::new(10.0, 10.0, 0.0)).unwrap();
    let boss = crate::cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 4.0, 7.0).unwrap();
    let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    out.push(("boss on a plate", crate::fillet(&bossed, &[Vec3::new(4.0, 0.0, 0.0)], 1.0).unwrap()));
    let post = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let arm = crate::cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
    let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
    let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
    out.push(("tee", crate::fillet(&tee, &[foot], 1.0).unwrap()));
    let tube = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let slant = solidcraft_values::Plane { origin: Vec3::new(0.0, 0.0, 10.0), x: Vec3::X, y: Vec3::new(0.0, 1.0, -0.5).normalized().unwrap() };
    if let Ok(parts) = split_by_plane(&tube, &slant)
        && let Some(lower) = parts.into_iter().find(|p| p.outline_bounds().min.z < 1.0)
        && let Ok(rounded) = crate::fillet(&lower, &[Vec3::new(5.0, 0.0, 10.0)], 1.5)
    {
        out.push(("slanted cut", rounded));
    }
    out
}

/// A rounded body moves as any other: the same topology and volume, and it is an operand like any
/// other (cut through a round, as the source is cut).
#[test]
fn a_rounded_body_moves_exactly() {
    let (c, s) = (0.7f64.det_cos(), 0.7f64.det_sin());
    let matrices = [
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [290., 290., 0., 1.]],
        [[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [10., -20., 30., 1.]],
    ];
    for (what, body) in rounded_bodies() {
        let before = crate::measure(&body).unwrap().volume;
        for m in matrices {
            let placed = transform_matrix(&body, m).unwrap();
            assert_topology(&body, &placed, m);
            let after = crate::measure(&placed).unwrap().volume;
            assert!((after - before).abs() < 1e-6 * before, "{what}: {after} vs {before}");
            let corner = crate::box_solid(Vec3::new(-50.0, -50.0, 3.0), Vec3::new(50.0, 1.0, 50.0)).unwrap();
            let cut = |b: &Body, tool: &Body| crate::measure(&boolean(b, tool, BoolOp::Cut).unwrap().unwrap()).unwrap().volume;
            let moved_cut = cut(&placed, &transform_matrix(&corner, m).unwrap());
            assert!((moved_cut - cut(&body, &corner)).abs() < 1e-5 * before, "{what}: cut {moved_cut}");
        }
    }
}

/// Every placement of a part has the identity history; a copy that shows its part's display (an
/// assembly's instance) keeps showing it when it is placed again, placed by both motions, and
/// meshes from it.
#[test]
fn a_placed_copy_keeps_its_parts_display() {
    let source = periodic_cylinder();
    let (c, s) = (0.6f64.det_cos(), 0.6f64.det_sin());
    let turn = [[c, s, 0.0, 0.0], [-s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, -3.0, 2.0, 1.0]];
    let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    let placed = transform_matrix(&source, turn).unwrap();
    assert_eq!(placed.history(), Some(&<crate::history::History as BodyHistory>::identity(&source)));
    let both: [[f64; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| turn[i][k] * shift[k][j]).sum()));
    let twice = transform_matrix(&placed, shift).unwrap();
    for v in 0..source.vertex_count() {
        assert!(twice.vertex_point(v).unwrap().dist(moved(both, source.vertex_point(v).unwrap())) < 1e-9, "moved by both motions");
    }
    let copy = source.clone().with_display_share(&crate::DisplayShare::new(source.clone()), turn);
    let again = transform_matrix(&copy, shift).unwrap();
    let (_, shown) = again.display_share().expect("still shares its part's display");
    assert_eq!(shown, both);
    let _ = again.mesh(&crate::MeshTolerance::chord(1e-2)).unwrap();
}

/// A shell of a spline outline, its inner wall the outer wall's offset, moves keeping its volume.
#[test]
fn a_hollowed_spline_part_moves_keeping_its_volume() {
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
    let (a, b, k) = (20.0, 14.0, 0.5523);
    let q = |x: f64, y: f64| Vec2::new(x, y);
    let segs = vec![
        Seg2::Cubic { p0: q(a, 0.0), p1: q(a, b * k), p2: q(a * k, b), p3: q(0.0, b) },
        Seg2::Cubic { p0: q(0.0, b), p1: q(-a * k, b), p2: q(-a, b * k), p3: q(-a, 0.0) },
        Seg2::Cubic { p0: q(-a, 0.0), p1: q(-a, -b * k), p2: q(-a * k, -b), p3: q(0.0, -b) },
        Seg2::Cubic { p0: q(0.0, -b), p1: q(a * k, -b), p2: q(a, -b * k), p3: q(a, 0.0) },
    ];
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let oval = crate::extrude(&Plane::XY, &[region], 0.0, 10.0).unwrap().pop().unwrap();
    let body = crate::shell(&oval, &[Vec3::new(0.0, 0.0, 10.0)], 1.0).unwrap();
    let (c, s) = (17f64.to_radians().det_cos(), 17f64.to_radians().det_sin());
    let turn = [[1., 0., 0., 0.], [0., c, s, 0.], [0., -s, c, 0.], [0., 0., 0., 1.]];
    let placed = transform_matrix(&body, turn).unwrap();
    assert_topology(&body, &placed, turn);
    let volume = |b: &Body| crate::measure(b).unwrap().volume;
    assert!((volume(&placed) - volume(&body)).abs() < 1e-6 * volume(&body));
}

/// The mirror in the plane y = 5.
const MIRROR_Y5: [[f64; 4]; 4] = [[1., 0., 0., 0.], [0., -1., 0., 0.], [0., 0., 1., 0.], [0., 10., 0., 1.]];

/// A sheet of spline patches and a box mirrored in a plane: the same counts, area and volume,
/// every face where the source's mirrors to and facing the image of the side it faced, every face
/// kept in the history; mirrored back, the source again.
#[test]
fn a_mirrored_sheet_is_its_image() {
    let sheet = crate::iges_in::tests::patch_grid_sheet(4);
    let solid = crate::box_solid(Vec3::new(1., 2., 3.), Vec3::new(11., 22., 33.)).unwrap();
    for (what, body) in [("sheet", sheet), ("box", solid)] {
        let mirrored = transform_matrix(&body, MIRROR_Y5).unwrap();
        let (want, got) = (crate::measure(&body).unwrap(), crate::measure(&mirrored).unwrap());
        assert_eq!((got.faces, got.edges, got.vertices, got.shells), (want.faces, want.edges, want.vertices, want.shells), "{what}");
        assert!((got.area - want.area).abs() < 1e-9 * want.area, "{what}: area {} vs {}", got.area, want.area);
        assert!((got.volume - want.volume).abs() < 1e-9 * want.volume.abs().max(1.0), "{what}: volume {} vs {}", got.volume, want.volume);
        let direction = |n: Vec3| Vec3::new(n.x, -n.y, n.z);
        let lines = body.edge_polylines(1e-3).unwrap();
        for f in 0..body.face_count() {
            let corners: Vec<Vec3> = (0..body.edge_count())
                .filter(|&e| body.topology().edge_faces(e).contains(&f))
                .filter_map(|e| lines.get(e)?.first().copied())
                .collect();
            let middle = corners.iter().fold(Vec3::ZERO, |a, &p| a + p) * (1.0 / corners.len() as f64);
            let at = crate::point_closest(middle, &body, crate::Members::Faces(&[f])).unwrap().unwrap().to;
            let normal = body.face_normal_at(f, at).unwrap().unwrap();
            let image = moved(MIRROR_Y5, at);
            let n = mirrored.face_normal_at(f, image).unwrap().unwrap();
            assert!(n.dist(direction(normal)) < 1e-9, "{what}: face {f} faces {n:?}, not {:?}", direction(normal));
        }
        let history = mirrored.history().unwrap();
        assert_eq!(history.faces.len(), body.face_count());
        for (f, prov) in history.faces.iter().enumerate() {
            assert_eq!(prov.origins, [crate::history::FaceOrigin::Face { operand: 0, face: f }], "{what}");
        }
        let back = transform_matrix(&mirrored, MIRROR_Y5).unwrap();
        for v in 0..body.vertex_count() {
            assert!(back.vertex_point(v).unwrap().dist(body.vertex_point(v).unwrap()) < 1e-9, "{what}: mirrored twice, a vertex moved");
        }
    }
}

/// #26513: a rigidly moved part measures where the move puts it. By hand: a box
/// 10 x 20 x 30 from the origin holds 6000 with the area 2 (200 + 300 + 600) = 2200 and the centre
/// (5, 10, 15). The rotation takes x to (0.36, 0.48, -0.8), y to (-0.8, 0.6, 0) and z to (0.48,
/// 0.64, 0.6), so the box reaches from -16 to 3.6 + 14.4 along x, 0 to 4.8 + 12 + 19.2 along y and
/// -8 to 18 along z, its centre at (1, 18, 5); the move adds (5, -7, 3).
///
/// Test change (port): main's test also holds that its copy's record stays unmoved; scx has no such record.
#[test]
fn a_placed_copy_measures_where_it_is() {
    let turn = [[0.36, 0.48, -0.8, 0.0], [-0.8, 0.6, 0.0, 0.0], [0.48, 0.64, 0.6, 0.0], [5.0, -7.0, 3.0, 1.0]];
    let source = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let got = crate::measure_mass(&transform_matrix(&source, turn).unwrap()).unwrap();
    assert!((got.volume - 6000.0).abs() < 1e-9 * 6000.0 && (got.area - 2200.0).abs() < 1e-9 * 2200.0, "{got:?}");
    assert!(got.centroid.dist(Vec3::new(6.0, 11.0, 8.0)) < 1e-9, "{got:?}");
    assert!(got.bbox.min.dist(Vec3::new(-11.0, -7.0, -5.0)) < 1e-9 && got.bbox.max.dist(Vec3::new(23.0, 29.0, 21.0)) < 1e-9, "{got:?}");
    for (what, body) in rounded_bodies() {
        let before = crate::measure_mass(&body).unwrap();
        let after = crate::measure_mass(&transform_matrix(&body, turn).unwrap()).unwrap();
        assert!((after.volume - before.volume).abs() < 1e-7 * before.volume, "{what}: {} against {}", after.volume, before.volume);
        assert!((after.area - before.area).abs() < 1e-7 * before.area, "{what}: {} against {}", after.area, before.area);
        assert!(after.centroid.dist(moved(turn, before.centroid)) < 1e-6, "{what}: {after:?}");
    }
}

/// #26513: far from the origin even a turn under 1e-12 moves a part by more than rounding. By
/// hand: a turn of 9e-13 about z moves a point at x = 1e8 by 0.00009 along y, so the box
/// 10 x 20 x 30 there reaches from y = 0.00009 to 20.00009, its centre at 10.00009.
#[test]
fn a_tiny_turn_of_a_far_part_is_measured_where_it_moves_it() {
    let turn = [[1.0, 9e-13, 0.0, 0.0], [-9e-13, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let source = crate::box_solid(Vec3::new(1e8, 0.0, 0.0), Vec3::new(1e8 + 10.0, 20.0, 30.0)).unwrap();
    let got = crate::measure_mass(&transform_matrix(&source, turn).unwrap()).unwrap();
    assert!((got.bbox.min.y - 9e-5).abs() < 1e-9 && (got.bbox.max.y - 20.00009).abs() < 1e-9, "{got:?}");
    assert!((got.centroid.y - 10.00009).abs() < 1e-9 && (got.volume - 6000.0).abs() < 1e-9 * 6000.0, "{got:?}");
}

/// The cone of radius `5 s` and height `12 s` as Solid > Cone makes it: its half section turned about
/// z, then placed with its axis along (0, -0.6, 0.8) and its apex at the origin.
fn cone_with_its_apex_at_the_origin(s: f64) -> Body {
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};
    let (radius, height) = (5.0 * s, 12.0 * s);
    let section = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(radius, 0.0), Vec2::new(0.0, height)]), holes: vec![] };
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let cone = crate::revolve(&plane, &[section], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().remove(0);
    let axis = Vec3::new(0.0, -0.6, 0.8);
    let base = Vec3::new(0.0, 7.2 * s, -9.6 * s);
    let x = Vec3::X;
    let y = axis.cross(x);
    transform_matrix(&cone, [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [axis.x, axis.y, axis.z, 0.0], [base.x, base.y, base.z, 1.0]]).unwrap()
}

/// tangency-labs/solidcraft#41119: a placed cone of 2.5 to 10 m in radius is valid and its tip cuts
/// off flat, `2 s` below an apex at the origin. The tip's volume is `pi d^3 (100 / 2197) / K^(3/2)`,
/// `d = 2 s` and `K = 0.64 - 25/169`: the ellipse in which the plane cuts a cone of slope 5/12 that
/// leans by asin 0.6, on a height `d`.
#[test]
fn a_large_cone_placed_with_its_apex_at_the_origin_is_cut_flat_at_every_size() {
    for radius in [2500.0, 3250.0, 4418.0, 5000.0, 5500.0, 5750.0, 6500.0, 7250.0, 7774.0, 8250.0, 8500.0, 9750.0, 10000.0] {
        let s = radius / 5.0;
        let cone = cone_with_its_apex_at_the_origin(s);
        assert!(cone.validity().is_empty(), "radius {radius}: {:?}", cone.validity());
        let corner = Vec3::new(-40.0 * s, -40.0 * s, -2.0 * s);
        let above = crate::box_solid(corner, corner + Vec3::new(80.0 * s, 80.0 * s, 40.0 * s)).unwrap();
        let tip = crate::boolean(&cone, &above, crate::BoolOp::Intersect).unwrap().unwrap();
        assert!(tip.validity().is_empty(), "radius {radius}: {:?}", tip.validity());
        assert_eq!(tip.face_count(), 2, "radius {radius}");
        let kinds = |is: fn(&crate::FaceSurface) -> bool| (0..2).filter(|f| crate::face_surface(&tip, *f).is_some_and(|s| is(&s))).count();
        assert_eq!(
            (kinds(|s| matches!(s, crate::FaceSurface::Cone { .. })), kinds(|s| matches!(s, crate::FaceSurface::Plane { .. }))),
            (1, 1),
            "radius {radius}"
        );
        let k = 0.64_f64 - 25.0 / 169.0;
        let want = std::f64::consts::PI * (8.0 * s * s * s) * (100.0 / 2197.0) / (k * k.sqrt());
        let got = crate::measure(&tip).unwrap().volume;
        assert!((got - want).abs() < 1e-9 * want, "radius {radius}: volume {got}, expected {want}");
    }
}
