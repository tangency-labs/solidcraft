use super::*;
use crate::history::BodyHistory;
use cad_geom::det::DetMath;
use solidcore_record::brep::Surface;
use solidcore_record::{Loop2, Plane, Region2, Vec2};

/// `p` moved by the column-major affine `matrix`.
fn moved(matrix: [[f64; 4]; 4], p: [f64; 3]) -> Vec3 {
    Vec3::new(
        matrix[0][0] * p[0] + matrix[1][0] * p[1] + matrix[2][0] * p[2] + matrix[3][0],
        matrix[0][1] * p[0] + matrix[1][1] * p[1] + matrix[2][1] * p[2] + matrix[3][1],
        matrix[0][2] * p[0] + matrix[1][2] * p[1] + matrix[2][2] * p[2] + matrix[3][2],
    )
}

/// A rigid placement moves the record and nothing else: the same regions, shells, faces' loops
/// (edges, directions and pcurves: each surface moves with its parameters), edges' ends and uses;
/// every vertex moved by the motion; and the history the identity's.
fn assert_topology(source: &Body, placed: &Body, matrix: [[f64; 4]; 4]) {
    let (a, b) = (source.record(), placed.record());
    assert_eq!(a.regions, b.regions);
    assert_eq!(a.shells, b.shells);
    assert_eq!(a.faces.len(), b.faces.len());
    for (fa, fb) in a.faces.iter().zip(&b.faces) {
        assert_eq!(fa.loops, fb.loops);
        assert_eq!(fa.domain, fb.domain);
    }
    assert_eq!(a.edges.len(), b.edges.len());
    for (ea, eb) in a.edges.iter().zip(&b.edges) {
        assert_eq!((ea.vertices, &ea.uses, ea.interval), (eb.vertices, &eb.uses, eb.interval));
    }
    assert_eq!(a.vertices.len(), b.vertices.len());
    for (va, vb) in a.vertices.iter().zip(&b.vertices) {
        assert!(Vec3::from(vb.point).dist(moved(matrix, va.point)) < 1e-9);
    }
    assert_eq!(placed.history(), Some(&<crate::history::History as BodyHistory>::identity(source)));
}

/// A cylinder whose wall is one face with a seam: the seam edge is used twice by the wall's loop.
fn periodic_cylinder() -> Body {
    crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap()
}

#[test]
fn periodic_step_seam_survives_identity_rotation_and_translation() {
    let source = periodic_cylinder();
    let bytes = crate::step_export(&[&source], "placement regression").unwrap();
    let imported = crate::step_import(&bytes).unwrap();
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    let body = &imported.bodies.first().unwrap().body;
    // A face whose loop uses an edge twice (the seam).
    let seamed = body.record().faces.iter().any(|f| {
        f.loops.iter().any(|l| match l {
            solidcore_record::brep::Loop::Edges { edges } => edges.iter().any(|u| edges.iter().filter(|w| w.edge == u.edge).count() > 1),
            solidcore_record::brep::Loop::Vertex { .. } => false,
        })
    });
    assert!(seamed);
    let unchanged = crate::step_export(&[body], "source snapshot").unwrap();
    let before = body.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
    assert!((before - 2000. * std::f64::consts::PI).abs() < 1.);
    let matrices = [
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]],
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [10., 10., 0., 1.]],
        [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [10., 10., 30., 1.]],
    ];
    std::thread::scope(|scope| {
        let h_rigid = scope.spawn(|| {
            let rigid = transform(body, Vec3::new(10., 10., 30.), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2).unwrap();
            assert_topology(body, &rigid, [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [10., 10., 30., 1.]]);
        });
        let hs: Vec<_> = matrices
            .into_iter()
            .map(|matrix| {
                scope.spawn(move || {
                    let moved = transform_matrix(body, matrix).unwrap();
                    assert_topology(body, &moved, matrix);
                    let after = moved.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
                    assert!((after - before).abs() < 1e-5, "{after} vs {before}");
                    let roundtrip = crate::step_import(&crate::step_export(&[&moved], "placement regression").unwrap()).unwrap();
                    assert!(roundtrip.warnings.is_empty(), "{:?}", roundtrip.warnings);
                    assert!(
                        (roundtrip.bodies.first().unwrap().body.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume - before).abs()
                            < 1e-4
                    );
                })
            })
            .collect();
        h_rigid.join().unwrap();
        for h in hs {
            h.join().unwrap();
        }
    });
    assert_eq!(crate::step_export(&[body], "source snapshot").unwrap(), unchanged);
}

/// A body mirrored in SMLib reads back from its record as the same valid solid: a plate with a
/// through hole (the hole's cylinder comes out inside out) and a box with two rounds meeting at a
/// corner (their intersection edge has a tolerance of its own, wider than the body's). Read back
/// from the record, the hole's cylinder swept the wrong way about its axis 30 mm off its NURBS,
/// and the rounds' shared edge lost its tolerance to the body's.
#[test]
fn mirrored_bodies_read_back_from_their_records_valid() {
    let plate = crate::box_solid(Vec3::ZERO, Vec3::new(30., 40., 20.)).unwrap();
    let hole = crate::cylinder(Vec3::new(20., 20., -5.), Vec3::Z, 5.0, 30.0).unwrap();
    let holed = crate::boolean(&plate, &hole, crate::BoolOp::Cut).unwrap().unwrap();
    let rounded = crate::fillet(&plate, &[Vec3::new(15., 0., 20.), Vec3::new(0., 0., 10.)], 3.0).unwrap();
    // The mirror in x = 30.
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [60., 0., 0., 1.]];
    for (what, body) in [("holed plate", holed), ("rounded box", rounded)] {
        let mirrored = transform_matrix(&body, mirror).unwrap();
        let read_back = Body::from_record(mirrored.record().clone()).unwrap();
        assert!(matches!(crate::validity(&read_back).smlib, Some(crate::SmlibCheck::Valid)), "{what}: {:?}", crate::validity(&read_back).smlib);
        let (want, got) = (crate::measure(&body).unwrap().volume, crate::measure(&read_back).unwrap().volume);
        assert!((got - want).abs() < 1e-6 * want, "{what}: volume {got}, expected {want}");
    }
}

/// A long body mirrored in SMLib measures as its source does, exactly. SMLib's mirror gives each
/// line as a B-spline over the line's whole parameter range (control points 1,234,567 edge
/// lengths out): a box 50 x 900 x 50 mirrored in x = 0 could not be measured ("invalid B-rep
/// record: flat arrays", past 1e9 from an edge of 810 mm; #14413). Every straight edge comes
/// back as the line between its vertices.
#[test]
fn a_long_mirrored_body_measures_as_its_source() {
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    for (what, corner, size) in [
        ("short box", Vec3::new(100., 0., 0.), Vec3::new(50., 500., 50.)),
        ("box along y", Vec3::new(100., 0., 0.), Vec3::new(50., 900., 50.)),
        ("box along y, far from the plane", Vec3::new(3000., -450., 0.), Vec3::new(50., 1100., 50.)),
        ("box along x", Vec3::new(100., 0., 0.), Vec3::new(2000., 50., 50.)),
        ("box along z", Vec3::new(100., 0., 0.), Vec3::new(50., 50., 2000.)),
    ] {
        let body = crate::box_solid(corner, corner + size).unwrap();
        let mirrored = transform_matrix(&body, mirror).unwrap();
        assert!(
            mirrored.record().edges.iter().all(|e| matches!(e.curve, solidcore_record::brep::Curve::Line { .. }) && e.nurbs.is_none()),
            "{what}: a straight edge is not a line"
        );
        let (want, got) = (crate::measure(&body).unwrap(), crate::measure(&mirrored).unwrap_or_else(|e| panic!("{what}: {e}")));
        assert!((got.volume - want.volume).abs() < 1e-9 * want.volume, "{what}: volume {}, expected {}", got.volume, want.volume);
        let (lo, hi) = (got.bbox.min, got.bbox.max);
        let (wlo, whi) = (want.bbox.min, want.bbox.max);
        let expected = (Vec3::new(-whi.x, wlo.y, wlo.z), Vec3::new(-wlo.x, whi.y, whi.z));
        assert!(lo.dist(expected.0) < 1e-9 && hi.dist(expected.1) < 1e-9, "{what}: box {lo:?}..{hi:?}, expected {expected:?}");
        let read_back = Body::from_record(mirrored.record().clone()).unwrap();
        assert!(matches!(crate::validity(&read_back).smlib, Some(crate::SmlibCheck::Valid)), "{what}: {:?}", crate::validity(&read_back).smlib);
    }
}

/// A cylinder mirrored in x = 0 keeps its two end circles as circles of the same radius, centred
/// on the mirrored axis, not as the rational B-splines of their NURBs (WR-21139); its volume is
/// the source's, pi * 10^2 * 100, and it reads back valid.
#[test]
fn a_mirrored_cylinder_keeps_its_circles() {
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let body = crate::cylinder(Vec3::new(50., 0., 0.), Vec3::Z, 10.0, 100.0).unwrap();
    let mirrored = transform_matrix(&body, mirror).unwrap();
    let mut circles = 0;
    for e in &mirrored.record().edges {
        match &e.curve {
            solidcore_record::brep::Curve::Line { .. } => {}
            solidcore_record::brep::Curve::Circle { frame, radius } => {
                circles += 1;
                assert!((radius - 10.).abs() < 1e-12, "radius {radius}");
                let [x, y, _] = frame.origin;
                assert!((x + 50.).abs() < 1e-12 && y.abs() < 1e-12, "centre {:?}", frame.origin);
            }
            other => panic!("a curved edge of the mirrored cylinder is not a circle: {other:?}"),
        }
    }
    assert_eq!(circles, 2);
    let want = std::f64::consts::PI * 100. * 100.;
    let got = crate::measure(&mirrored).unwrap().volume;
    assert!((got - want).abs() < 1e-9 * want, "volume {got}, expected {want}");
    let read_back = Body::from_record(mirrored.record().clone()).unwrap();
    assert!(matches!(crate::validity(&read_back).smlib, Some(crate::SmlibCheck::Valid)), "{:?}", crate::validity(&read_back).smlib);
}

/// A scaling or shear of a box maps its record as a rigid motion does: its faces stay planes, on
/// the same parameters, and the volume is the determinant's (#14422). A reflection, or a body
/// with a cylinder, still goes through SMLib and keeps the right volume.
#[test]
fn a_box_scaled_or_sheared_keeps_its_planes() {
    let planes = |b: &Body| b.record().faces.iter().all(|f| matches!(f.surface, solidcore_record::brep::Surface::Plane { .. }));
    let volume = |b: &Body| b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
    let source = crate::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    assert!(planes(&source));
    let affine_cases = [
        ([[2., 0., 0., 0.], [0., 3., 0., 0.], [0., 0., 0.5, 0.], [0., 0., 0., 1.]], 3000.),
        ([[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1.0001, 0.], [5., 0., 0., 1.]], 1000.1),
        ([[1., 0., 0., 0.], [0.5, 1., 0., 0.], [0., 0., 2., 0.], [0., 0., 0., 1.]], 2000.),
    ];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(2, |w| w.get()).clamp(1, 5);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    match i {
                        0..=2 => {
                            let (matrix, want) = affine_cases[i];
                            let scaled = transform_matrix(&source, matrix).unwrap();
                            assert_topology(&source, &scaled, matrix);
                            assert!(planes(&scaled));
                            assert!((volume(&scaled) - want).abs() < 1e-6, "{} vs {want}", volume(&scaled));
                            assert!(scaled.record().tolerance >= source.record().tolerance);
                        }
                        3 => {
                            let mirrored =
                                transform_matrix(&source, [[-2., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]).unwrap();
                            assert!((volume(&mirrored) - 2000.).abs() < 1e-6);
                        }
                        4 => {
                            let stretched =
                                transform_matrix(&periodic_cylinder(), [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 2., 0.], [0., 0., 0., 1.]])
                                    .unwrap();
                            assert!((volume(&stretched) - 4000. * std::f64::consts::PI).abs() < 5., "{}", volume(&stretched));
                        }
                        _ => break,
                    }
                }
            });
        }
    });
}

/// A turned L-block with a square hole, scaled by different factors, has faces whose planes' axes
/// are no longer square to each other. Each face still measures its own area and centroid: the
/// map takes the centroid with it, and the area grows by the length of the unit normal's image
/// under the map's cofactors. Equal factors, which keep the axes square, measure so too.
#[test]
fn a_turned_body_scaled_unevenly_measures_each_face() {
    use solidcore_record::{Loop2, Region2, Vec2};
    let square = |a: f64, b: f64| vec![Vec2::new(a, a), Vec2::new(a, b), Vec2::new(b, b), Vec2::new(b, a)];
    let ell = [(0., 0.), (20., 0.), (20., 10.), (10., 10.), (10., 20.), (0., 20.)].map(|(x, y)| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&ell), holes: vec![Loop2::polygon(&square(2., 6.))] };
    let mut plane = solidcore_record::Plane::XY;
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
            let centre = moved(matrix, was.centroid.into());
            assert!(is.centroid.dist(centre) < 1e-6, "{by:?}, face {}: at {:?}, not {centre:?}", is.index, is.centroid);
        }
    }
}

/// The kind of each blend face's definition: "procedural" or "exact".
fn blend_kinds(body: &Body) -> Vec<&'static str> {
    use solidcore_record::brep::{Surface, blend::BlendDefinition};
    body.record()
        .faces
        .iter()
        .filter_map(|f| match &f.surface {
            Surface::Blend { definition } => Some(match definition.as_ref() {
                BlendDefinition::Procedural(_) => "procedural",
                BlendDefinition::ExactRound(_) => "exact",
                BlendDefinition::Offset(_) => "offset",
                BlendDefinition::BlendOffset(_) => "blend offset",
            }),
            _ => None,
        })
        .collect()
}

/// Rounded bodies, by what their rounds are: a cylinder's rim (the 900-copy pattern's part), a
/// box's edge, a boss on a plate, and a round where a slanted plane cuts a cylinder.
fn rounded_bodies() -> Vec<(&'static str, Body)> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Option<(&'static str, Body)>>>> = (0..5).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(2, |w| w.get()).clamp(1, 5);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let item = match i {
                        0 => {
                            let rim = crate::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 6.0).unwrap();
                            Some(("cylinder rim", crate::fillet(&rim, &[Vec3::new(3.0, 0.0, 6.0)], 1.0).unwrap()))
                        }
                        1 => {
                            let block = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
                            Some(("box edge", crate::fillet(&block, &[Vec3::new(5.0, 0.0, 10.0)], 2.0).unwrap()))
                        }
                        2 => {
                            let plate = crate::box_solid(Vec3::new(-10.0, -10.0, -4.0), Vec3::new(10.0, 10.0, 0.0)).unwrap();
                            let boss = crate::cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 4.0, 7.0).unwrap();
                            let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
                            Some(("boss on a plate", crate::fillet(&bossed, &[Vec3::new(4.0, 0.0, 0.0)], 1.0).unwrap()))
                        }
                        3 => {
                            // Two cylinders meeting at a tee: the round along their quartic edge is of no exact class.
                            let post = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
                            let arm = crate::cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::X, 3.0, 15.0).unwrap();
                            let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
                            let foot = Vec3::new((25.0f64 - 9.0).sqrt(), 0.0, 13.0);
                            Some(("tee", crate::fillet(&tee, &[foot], 1.0).unwrap()))
                        }
                        4 => {
                            let tube = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
                            let slant = solidcore_record::Plane {
                                origin: Vec3::new(0.0, 0.0, 10.0),
                                x: Vec3::X,
                                y: Vec3::new(0.0, 1.0, -0.5).normalized().unwrap(),
                            };
                            if let Ok(parts) = split_by_plane(&tube, &slant)
                                && let Some(lower) =
                                    parts.into_iter().find(|p| p.mesh(&crate::MeshTolerance::chord(0.1)).is_ok_and(|m| m.bounds().min.z < 1.0))
                                && let Ok(rounded) = crate::fillet(&lower, &[Vec3::new(5.0, 0.0, 10.0)], 1.5)
                            {
                                Some(("slanted cut", rounded))
                            } else {
                                None
                            }
                        }
                        _ => break,
                    };
                    *slots[i].lock().unwrap() = Some(item);
                }
            });
        }
    });
    slots.into_iter().filter_map(|s| s.into_inner().unwrap().unwrap()).collect()
}

/// A rounded body moves as exactly as any other: its rounds' definitions move with their nets
/// (supports, leader and centre; a procedural round's bound takes in the move's rounding), so a
/// copy is made without the kernel's rebuild, the kernel takes it as it is, and it is the body the
/// kernel's own move makes. A pattern of 900 rounded cylinders sent each copy through the kernel.
#[test]
fn a_rounded_body_moves_exactly_as_the_kernel_moves_it() {
    let (c, s) = (0.7f64.det_cos(), 0.7f64.det_sin());
    let matrices = [
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [290., 290., 0., 1.]],
        [[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [10., -20., 30., 1.]],
    ];
    let bodies = rounded_bodies();
    let corner = crate::box_solid(Vec3::new(-50.0, -50.0, 3.0), Vec3::new(50.0, 1.0, 50.0)).unwrap();
    let corner_moved = matrices.map(|m| transform_matrix(&corner, m).unwrap());
    let cut =
        |b: &Body, tool: &Body| boolean(b, tool, BoolOp::Cut).unwrap().unwrap().mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
    let founds: Vec<Vec<&'static str>> = bodies.iter().map(|(_, b)| blend_kinds(b)).collect();
    // Schedule 3 tasks per body (base mesh+cut, matrix 0, matrix 1), heaviest body (`tee`) first so
    // its 3 independent booleans/meshes run concurrently across cores.
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by_key(|&i| if bodies[i].0 == "tee" { 0usize } else { 1 + i });
    let mut tasks: Vec<(usize, usize)> = Vec::with_capacity(bodies.len() * 3);
    for &idx in &order {
        tasks.push((idx, 0));
        tasks.push((idx, 1));
        tasks.push((idx, 2));
    }
    let base_vals: Vec<std::sync::Mutex<Option<(f64, f64)>>> = (0..bodies.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let moved_vals: Vec<[std::sync::Mutex<Option<(f64, f64)>>; 2]> =
        (0..bodies.len()).map(|_| [std::sync::Mutex::new(None), std::sync::Mutex::new(None)]).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(2, |w| w.get()).min(tasks.len()).clamp(1, 8);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let t = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if t >= tasks.len() {
                        break;
                    }
                    let (idx, kind) = tasks[t];
                    let (what, ref body) = bodies[idx];
                    let found = &founds[idx];
                    if kind == 0 {
                        let before = body.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
                        let base_cut = cut(body, &corner);
                        if !found.is_empty() {
                            // A rotation only near orthonormal would move the net and its definition apart by
                            // more than rounding: that is left to the kernel, as before.
                            let mut near = matrices[1];
                            near[0][0] *= 1.0 + 1e-12;
                            let motion = crate::placement::Rigid::of_matrix(&near).unwrap();
                            assert!(crate::placement::moved(body.record(), &motion).is_none(), "{what}");
                        }
                        *base_vals[idx].lock().unwrap() = Some((before, base_cut));
                    } else {
                        let mi = kind - 1;
                        let m = matrices[mi];
                        let motion = crate::placement::Rigid::of_matrix(&m).unwrap();
                        assert!(crate::placement::moved(body.record(), &motion).is_some(), "{what} {found:?}: moved exactly");
                        let placed = transform_matrix(body, m).unwrap();
                        assert_topology(body, &placed, m);
                        assert_eq!(&blend_kinds(&placed), found, "{what}: the rounds stay rounds by their definitions");
                        assert!(placed.smlib().is_ok(), "{what}: the kernel takes the moved body: {:?}", placed.smlib_refusal());
                        let after = placed.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
                        // The kernel's own move gives the same body.
                        let kernels = transformed(body, &m).unwrap();
                        for (a, b) in placed.record().vertices.iter().zip(&kernels.record().vertices) {
                            assert!(Vec3::from(a.point).dist(Vec3::from(b.point)) < 1e-9, "{what}");
                        }
                        if mi == 0 && found.contains(&"procedural") {
                            // The bound takes in the move's rounding: it only widens.
                            let bounds = |b: &Body| -> Vec<f64> {
                                b.record()
                                    .faces
                                    .iter()
                                    .filter_map(|f| match &f.surface {
                                        solidcore_record::brep::Surface::Blend { definition } => match definition.as_ref() {
                                            solidcore_record::brep::blend::BlendDefinition::Procedural(d) => Some(d.bound),
                                            _ => None,
                                        },
                                        _ => None,
                                    })
                                    .collect()
                            };
                            assert!(
                                bounds(body).iter().zip(bounds(&placed)).all(|(a, b)| b > *a),
                                "{what}: {:?} -> {:?}",
                                bounds(body),
                                bounds(&placed)
                            );
                        }
                        // It is an operand like any other: cut through a round, as the source is cut.
                        let moved_cut = cut(&placed, &corner_moved[mi]);
                        *moved_vals[idx][mi].lock().unwrap() = Some((after, moved_cut));
                    }
                }
            });
        }
    });
    for idx in 0..bodies.len() {
        let what = bodies[idx].0;
        let (before, base_cut) = base_vals[idx].lock().unwrap().unwrap();
        for slot in &moved_vals[idx] {
            let (after, moved_cut) = slot.lock().unwrap().unwrap();
            assert!((after - before).abs() < 1e-6 * before, "{what}: {after} vs {before}");
            assert!((moved_cut - base_cut).abs() < 1e-5 * before, "{what}: cut {moved_cut}");
        }
    }
    let kinds: Vec<&'static str> = founds.into_iter().flatten().collect();
    assert!(kinds.contains(&"exact") && kinds.contains(&"procedural"), "{kinds:?}");
}

/// A body placed by a rigid motion keeps its part's record until its own geometry is read: its
/// counts, history and face sources come from the part's, and nothing is moved for them. Read,
/// its record is the one an eager move makes. Placed again (a part in a placed subassembly), it
/// moves by both motions at once. A motion orthonormal only to the looser bound is moved now, as
/// before. Moving every placement of a large assembly placed a hundred times took tens of
/// gigabytes.
#[test]
fn a_placed_body_is_moved_only_when_its_geometry_is_read() {
    let source = periodic_cylinder();
    assert!(std::sync::Arc::ptr_eq(&source.shared_record(), &source.shared_record()), "sharing a ready record keeps its allocation");
    let (c, s) = (0.6f64.det_cos(), 0.6f64.det_sin());
    let turn = [[c, s, 0.0, 0.0], [-s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, -3.0, 2.0, 1.0]];
    let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    let eager = |m: &[[f64; 4]; 4]| crate::placement::moved(source.record(), &crate::placement::Rigid::of_matrix(m).unwrap()).unwrap();
    let placed = transform_matrix(&source, turn).unwrap();
    assert!(placed.record.pending(), "placed without moving its record");
    assert_eq!((placed.face_count(), placed.edge_count(), placed.vertex_count()), (source.face_count(), source.edge_count(), source.vertex_count()));
    assert_eq!(placed.history(), Some(&<crate::history::History as BodyHistory>::identity(&source)));
    assert!(placed.record.pending(), "counts and history read the part's record");
    // Its outline (which frames the view while a design opens) is the part's, moved: it holds
    // the moved body and does not move the record.
    let outline = placed.outline_bounds();
    assert!(placed.record.pending(), "the outline does not move the record");
    for v in &eager(&turn).vertices {
        let p = Vec3::from(v.point);
        assert!(p.x >= outline.min.x - 1e-9 && p.x <= outline.max.x + 1e-9 && p.y >= outline.min.y - 1e-9 && p.y <= outline.max.y + 1e-9);
    }
    // Every placement of the part shares one history (a move keeps every face and edge).
    let elsewhere = transform_matrix(&source, shift).unwrap();
    assert!(std::sync::Arc::ptr_eq(placed.history.as_ref().unwrap(), elsewhere.history.as_ref().unwrap()), "one history for every placement");
    // An imported part's face sources hold no plane: its placements share them, unmoved.
    let imported = |face: usize| Some(crate::FaceSource::Imported { item: 1, face: face as u64, payload_sha256: None, producer: None });
    let tagged = source.clone().with_face_sources(Some(std::sync::Arc::new((0..source.face_count()).map(imported).collect())));
    let (a, b) = (transform_matrix(&tagged, turn).unwrap(), transform_matrix(&tagged, shift).unwrap());
    assert!(std::sync::Arc::ptr_eq(a.face_sources.as_ref().unwrap(), b.face_sources.as_ref().unwrap()), "imported sources shared");
    // Placed again: both motions at once, still not moved.
    let twice = transform_matrix(&placed, shift).unwrap();
    assert!(twice.record.pending() && placed.record.pending());
    // Read: exactly the eager move's record.
    let eager = |m: &[[f64; 4]; 4]| crate::placement::moved(source.record(), &crate::placement::Rigid::of_matrix(m).unwrap()).unwrap();
    let shared = placed.shared_record();
    assert_eq!(*shared, eager(&turn));
    assert!(std::sync::Arc::ptr_eq(&shared, &placed.clone().shared_record()), "the placed record is moved once and shared by clones");
    assert!(!placed.record.pending(), "sharing exact geometry resolves the lazy placement");
    assert_eq!(*placed.record(), eager(&turn));
    assert_topology(&source, &placed, turn);
    let both: [[f64; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| turn[i][k] * shift[k][j]).sum()));
    for v in &twice.record().vertices {
        assert!(source.record().vertices.iter().any(|s| Vec3::from(v.point).dist(moved(both, s.point)) < 1e-9), "moved by both motions");
    }
    assert!(placed.lazy_move_made() && twice.lazy_move_made(), "each moved once it was read");
    let volume = |b: &Body| b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
    assert!((volume(&twice) - volume(&source)).abs() < 1e-3 * volume(&source));
    // Orthonormal only to the looser bound (an imported assembly's rotations are, written to
    // a dozen digits): a part with no blend by its definition is still placed lazily, and reads
    // as the eager move; a rounded part is moved now, as before.
    let near = [[1.0 + 1e-12, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 1.0]];
    let later = transform_matrix(&source, near).unwrap();
    assert!(later.record.pending(), "a part with no blend is placed lazily by a near-rigid motion");
    assert_eq!(*later.record(), eager(&near));
    let rounded = rounded_bodies().into_iter().find(|(_, b)| !blend_kinds(b).is_empty()).map(|(_, b)| b).unwrap();
    let now = transform_matrix(&rounded, near).unwrap();
    assert!(!now.record.pending(), "a blend moves with its net only by an exact motion: moved now");
    assert!(transform_matrix(&rounded, shift).unwrap().record.pending(), "and lazily by an exact one");
    // A copy that shows its part's display (an assembly's instance) keeps showing it when it is
    // placed again, placed by both motions, and is meshed from it without moving its record.
    let copy = source.clone().with_display_share(&crate::DisplayShare::new(source.clone()), turn);
    let again = transform_matrix(&copy, shift).unwrap();
    assert!(again.record.pending(), "a copy sharing its part's display is placed lazily");
    let (_, shown) = again.display_share().expect("still shares its part's display");
    assert_eq!(shown, both);
    let _ = again.mesh(&crate::MeshTolerance::chord(1e-2)).unwrap();
    assert!(again.record.pending(), "meshed from the part's display");
}

/// A part whose numbers are small is asked once and then placed without its record being walked
/// (#35177); the answer has to be the walk's. Every kind of record here is near the origin, and so
/// fits after the longest turned motion the shortcut takes. A record or a motion past the
/// shortcut's own bounds is walked as before, and refused past the ceiling.
#[test]
fn a_part_near_the_origin_fits_the_ceiling_after_every_short_motion() {
    use crate::placement::{near_origin, within_coordinate_ceiling};
    let (sin, cos) = 0.7_f64.det_sin_cos();
    let turned = |x: f64| Rigid::of_matrix(&[[cos, sin, 0., 0.], [-sin, cos, 0., 0.], [0., 0., 1., 0.], [x, -x, x, 1.]]).unwrap();
    let mut bodies = rounded_bodies();
    bodies.push(("ball", crate::sphere(Vec3::ZERO, 4.0).unwrap()));
    for (name, body) in &bodies {
        assert!(near_origin(body.record()), "{name}");
        assert!(turned(1e8).is_short() && within_coordinate_ceiling(body.record(), &turned(1e8)), "{name}");
        assert!(!turned(1.01e8).is_short() && !turned(2e12).is_short(), "{name}");
        assert!(!within_coordinate_ceiling(body.record(), &turned(2e12)), "{name}");
        let mut far = body.record().clone();
        far.vertices[0].point[1] = 1.01e8;
        assert!(!near_origin(&far), "{name}: one far vertex");
        far.vertices[0].point[1] = f64::NAN;
        assert!(!near_origin(&far), "{name}: a vertex that is not a number");
    }
}

#[test]
fn a_lazy_placement_moves_the_exact_screw_offset_source() {
    use solidcore_record::brep::{Surface, sweep::NormalOffset};
    use solidcore_record::{Loop2, Plane, Region2, Vec2};

    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let region =
        Region2 { outer: Loop2::polygon(&[Vec2::new(10.0, -0.5), Vec2::new(11.0, -0.5), Vec2::new(11.0, 0.5), Vec2::new(10.0, 0.5)]), holes: vec![] };
    let body = crate::helix::sweep_helix(&plane, &region, Vec3::ZERO, Vec3::Z, 2.0, 0.25).unwrap();
    let mut record = body.record().clone();
    let far = Rigid::of_matrix(&[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [1e12 - 32., 0., 0., 1.]]).unwrap();
    assert!(crate::placement::within_coordinate_ceiling(&record, &far));

    // Exercise the record-only move with a synthetic source. Its points are farther from the
    // axis than any other stored coordinate, so they alone can cross the ceiling.
    let offset = NormalOffset { points: [[50., 0., -2.], [50.5, 0., 1.]], parameters: [2., 4.], distance: -0.05 };
    let (index, definition) = record
        .faces
        .iter_mut()
        .enumerate()
        .find_map(|(index, face)| match &mut face.surface {
            Surface::Sweep { definition } => Some((index, definition)),
            _ => None,
        })
        .unwrap();
    definition.normal_offset = Some(offset);
    assert!(!crate::placement::within_coordinate_ceiling(&record, &far));

    let source = Body::from_record_unheld(record).unwrap();
    let motion = [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [5., -3., 2., 1.]];
    let placed = transform_matrix(&source, motion).unwrap();
    assert!(placed.record.pending(), "the placement must move the record lazily");
    let Surface::Sweep { definition } = &placed.record().faces[index].surface else {
        panic!("the placed face lost its sweep definition");
    };
    let actual = definition.normal_offset.unwrap();
    assert_eq!(actual.points.map(Vec3::from), offset.points.map(|point| moved(motion, point)));
    assert_eq!(actual.parameters, offset.parameters);
    assert_eq!(actual.distance, offset.distance);
}

/// A shell of a spline outline: an oval of four cubic Béziers round the origin, 40 × 28,
/// extruded 10 and hollowed 1 thick, open at its top. Its inner wall is the outer wall's offset,
/// a face by its definition.
fn hollowed_oval() -> Body {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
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
    crate::shell(&oval, &[Vec3::new(0.0, 0.0, 10.0)], 1.0).unwrap()
}

/// Each offset face's definition and net (its NURBS form), in face order.
fn offsets(body: &Body) -> Vec<(solidcore_record::brep::blend::OffsetDefinitionRecord, solidcore_record::brep::Surface)> {
    use solidcore_record::brep::{Surface, blend::BlendDefinition};
    body.record()
        .faces
        .iter()
        .filter_map(|f| match (&f.surface, &f.nurbs) {
            (Surface::Blend { definition }, Some(net)) => match definition.as_ref() {
                BlendDefinition::Offset(o) => Some(((**o).clone(), (**net).clone())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// An offset face (a shell's inner wall on a spline outline) moves with its definition: its base
/// moves with its net, its distance and map stay, and its bound is the distance the record's
/// reader proves for the moved numbers. A bound carried over the motion would hold, but the
/// reader proves the moved numbers again, and its proof could come out above it and refuse the
/// face. The proof runs when the moved record is first read, not when the body is moved. The
/// kernel then reads the moved body. A rotation of a hollowed, rounded part sent the whole body
/// through the kernel for that proof, 9 to 17 s each move (#24991).
#[test]
fn an_offset_face_moves_with_its_definition_proved_when_read() {
    let body = hollowed_oval();
    let kinds = blend_kinds(&body);
    assert!(kinds.contains(&"offset"), "{kinds:?}");
    // The issue's motion: 17° about x.
    let (c, s) = (17f64.to_radians().det_cos(), 17f64.to_radians().det_sin());
    let turn = [[1., 0., 0., 0.], [0., c, s, 0.], [0., -s, c, 0.], [0., 0., 0., 1.]];
    let placed = transform_matrix(&body, turn).unwrap();
    assert!(placed.record.pending(), "moved without moving its record or proving a bound");
    assert_eq!(blend_kinds(&placed), kinds, "the offsets stay offsets by their definitions");
    let kernels = std::thread::scope(|scope| {
        let h_kernels = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || transformed(&body, &turn).unwrap()).unwrap();
        let (after, before) = (offsets(&placed), offsets(&body));
        assert_eq!(after.len(), before.len());
        for ((m, net), (o, _)) in after.iter().zip(&before) {
            assert_eq!((m.distance, &m.map), (o.distance, &o.map), "the distance and the map stay");
            for (p, q) in m.base.points.iter().zip(&o.base.points) {
                // (a turn about the origin: a weighted point moves as its point does)
                assert!(Vec3::from(*p).dist(moved(turn, *q)) < 1e-9, "the base moves with the net");
            }
            let proved = solidcore_ops::blend_definition::offset_bound(m, net).unwrap();
            assert_eq!(proved.to_bits(), m.bound.to_bits(), "the bound stored is the reader's proof of the moved numbers");
        }
        assert_topology(&body, &placed, turn);
        assert!(placed.smlib().is_ok(), "the kernel reads the moved body: {:?}", placed.smlib_refusal());
        let volume = |b: &Body| b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
        let (v_placed, v_body) = std::thread::scope(|inner| {
            let hp = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(inner, || volume(&placed)).unwrap();
            let vb = volume(&body);
            (hp.join().unwrap(), vb)
        });
        assert!((v_placed - v_body).abs() < 1e-6 * v_body);
        h_kernels.join().unwrap()
    });
    for (a, b) in placed.record().vertices.iter().zip(&kernels.record().vertices) {
        assert!(Vec3::from(a.point).dist(Vec3::from(b.point)) < 1e-9);
    }
}

/// A translation that lands a vertex past `validate_built`'s ceiling (finite, absolute
/// value at most 1e12) is an error. The same cylinder translated by 1e9, or by 10 mm, stays a
/// lazy record: 1e9 plus the radius is still under the ceiling, which is not the 1e9 parameter cap.
#[test]
fn a_translation_past_the_coordinate_ceiling_is_refused() {
    let body = crate::cylinder(Vec3::ZERO, Vec3::Z, 4.0, 8.0).unwrap();
    let shift = |tx: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [tx, 0.0, 0.0, 1.0]];
    let err = transform_matrix(&body, shift(1e12)).unwrap_err();
    assert!(err.to_string().contains("excessive coordinate"), "{err}");
    let near = transform_matrix(&body, shift(1e9)).unwrap();
    assert!(near.record.pending(), "a 1e9 translation stays lazy");
    let short = transform_matrix(&body, shift(10.0)).unwrap();
    assert!(short.record.pending(), "a 10 mm translation stays lazy");
}

/// The mirror in the plane y = 5.
const MIRROR_Y5: [[f64; 4]; 4] = [[1., 0., 0., 0.], [0., -1., 0., 0.], [0., 0., 1., 0.], [0., 10., 0., 1.]];

/// For each face of `source`, a point inside it and its normal there (out of the material, or to
/// the side a sheet's face faces).
fn face_points_and_normals(source: &Body) -> Vec<(Vec3, Vec3)> {
    (0..source.face_count())
        .map(|f| {
            let face = &source.record().faces[f];
            let solidcore_record::brep::Loop::Edges { edges } = &face.loops[0] else { panic!("face {f} has no edge loop") };
            let corners: Vec<Vec3> = edges
                .iter()
                .map(|u| Vec3::from(source.record().vertices[source.record().edges[u.edge as usize].vertices[0] as usize].point))
                .collect();
            let middle = corners.iter().fold(Vec3::ZERO, |a, &p| a + p) * (1.0 / corners.len() as f64);
            let at = crate::point_closest(middle, source, crate::Members::Faces(&[f])).unwrap().unwrap().to;
            (at, source.face_normal_at(f, at).unwrap().unwrap())
        })
        .collect()
}

/// A sheet of spline patches and a box mirrored in a plane are their records reflected
/// ([`crate::placement::reflected`]), not SMLib's mirror, which makes every face's trim curves
/// again: a sheet of 3,000 patches took half an hour. The mirror image is the one SMLib makes:
/// the same counts, area and box, every face where the source's mirrors to and facing the image
/// of the side it faced; its edges numbered in canonical order and its history kept; valid read
/// back from its record.
#[test]
fn a_mirrored_sheet_is_its_record_reflected() {
    let sheet = crate::iges_in::tests::patch_grid_sheet(4);
    let solid = crate::box_solid(Vec3::new(1., 2., 3.), Vec3::new(11., 22., 33.)).unwrap();
    for (what, body) in [("sheet", sheet), ("box", solid)] {
        let mirrored = transform_matrix(&body, MIRROR_Y5).unwrap();
        let part = crate::placement::reflected(body.record(), &MIRROR_Y5).unwrap_or_else(|| panic!("{what}: not reflected"));
        assert_eq!(mirrored.record(), &part.brep, "{what}: not the reflected record");
        let by_smlib = transformed(&body, &MIRROR_Y5).unwrap();
        let (want, got) = (crate::measure(&by_smlib).unwrap(), crate::measure(&mirrored).unwrap());
        assert_eq!((got.faces, got.edges, got.vertices, got.shells), (want.faces, want.edges, want.vertices, want.shells), "{what}");
        assert!((got.area - want.area).abs() < 1e-9 * want.area, "{what}: area {} vs {}", got.area, want.area);
        assert!((got.volume - want.volume).abs() < 1e-9 * want.volume.abs().max(1.0), "{what}: volume {} vs {}", got.volume, want.volume);
        assert!(got.bbox.min.dist(want.bbox.min) < 1e-9 && got.bbox.max.dist(want.bbox.max) < 1e-9, "{what}: box");
        let reflect = |p: Vec3| moved(MIRROR_Y5, [p.x, p.y, p.z]);
        let direction = |n: Vec3| Vec3::new(n.x, -n.y, n.z);
        for (f, (at, normal)) in face_points_and_normals(&body).into_iter().enumerate() {
            let image = reflect(at);
            let fast = mirrored.face_normal_at(f, image).unwrap().unwrap_or_else(|| panic!("{what}: face {f} is not at the image of its point"));
            assert!(fast.dist(direction(normal)) < 1e-9, "{what}: face {f} faces {fast:?}, not {:?}", direction(normal));
            let near =
                crate::point_closest(image, &by_smlib, crate::Members::Faces(&(0..by_smlib.face_count()).collect::<Vec<_>>())).unwrap().unwrap();
            assert!(near.distance < 1e-9, "{what}: SMLib's mirror has no face at the image of face {f}");
        }
        // Every face and edge comes from the source's, kept.
        let history = mirrored.history().unwrap();
        assert_eq!(history.faces.len(), body.face_count());
        for (f, prov) in history.faces.iter().enumerate() {
            assert_eq!(prov.origins, [crate::history::FaceOrigin::Face { operand: 0, face: f }], "{what}");
        }
        assert_eq!(history.edges.len(), body.edge_count());
        let read_back = Body::from_record(mirrored.record().clone()).unwrap();
        assert!(matches!(crate::validity(&read_back).smlib, Some(crate::SmlibCheck::Valid)), "{what}: {:?}", crate::validity(&read_back).smlib);
        // Mirrored back, it is the source again.
        let back = transform_matrix(&mirrored, MIRROR_Y5).unwrap();
        assert_eq!(back.face_count(), body.face_count());
        for (a, b) in back.record().vertices.iter().zip(&body.record().vertices) {
            assert!(Vec3::from(a.point).dist(Vec3::from(b.point)) < 1e-9, "{what}: mirrored twice, a vertex moved");
        }
    }
}

/// A reflection the record cannot carry with its parameters goes through SMLib still: a mirror
/// that also scales, and a body with a cylinder.
#[test]
fn a_reflection_of_other_geometry_is_not_reflected_in_the_record() {
    let block = crate::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    assert!(crate::placement::reflected(block.record(), &[[-2., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]).is_none());
    assert!(crate::placement::reflected(periodic_cylinder().record(), &MIRROR_Y5).is_none());
    assert!(crate::placement::reflected(block.record(), &[[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]).is_none());
}

/// A box scaled or sheared first and then mirrored meshes whole, as the mirror image of the
/// scaled box (tangency-labs/solidcore#3675). The scale maps each plane's axes with their lengths
/// (half as long for a scale by 0.5) and keeps every pcurve; the reflection is the record
/// reflected with its parameters, so each plane keeps its axes' lengths and the angle between
/// them. Made unit and square again, every pcurve ran off its edge: the issue's steps (a 40 x 20 x
/// 10 sketch extruded, scaled by 0.5 and mirrored in x = 0) failed to mesh ("its pcurve is
/// 28.221467295083464 mm off the edge at t = 0"), and the body was left out of the STL. The
/// mirrors are in x = 0 and y = 0 (as in the issue) and in an oblique plane, whose matrix has
/// entries that round.
#[test]
fn a_scaled_box_mirrored_meshes_as_its_mirror_image() {
    use solidcore_record::brep::Surface;
    let source = crate::box_solid(Vec3::ZERO, Vec3::new(40., 20., 10.)).unwrap();
    let axes = |b: &Body| -> Vec<[Vec3; 2]> {
        b.record()
            .faces
            .iter()
            .map(|f| match f.surface {
                Surface::Plane { u_axis, v_axis, .. } => [Vec3::from(u_axis), Vec3::from(v_axis)],
                ref other => panic!("a face of the box is not a plane: {other:?}"),
            })
            .collect()
    };
    // The image of a direction under a linear `m` (no translation).
    let image = |m: [[f64; 4]; 4], d: Vec3| moved(m, [d.x, d.y, d.z]);
    let mirrors = [
        ("in x = 0", [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]),
        ("in y = 0", [[1., 0., 0., 0.], [0., -1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]),
        // I − 2nnᵀ for n = (1, 2, 2) / 3.
        (
            "in the plane through 0 square to (1, 2, 2)",
            [[7. / 9., -4. / 9., -4. / 9., 0.], [-4. / 9., 1. / 9., -8. / 9., 0.], [-4. / 9., -8. / 9., 1. / 9., 0.], [0., 0., 0., 1.]],
        ),
    ];
    // The box is 40 x 20 x 10 (8000 mm³): each map multiplies its volume by the determinant.
    for (map, matrix, want) in [
        ("scaled by 0.5", [[0.5, 0., 0., 0.], [0., 0.5, 0., 0.], [0., 0., 0.5, 0.], [0., 0., 0., 1.]], 1000.),
        ("scaled by 2, 3 and 0.5", [[2., 0., 0., 0.], [0., 3., 0., 0.], [0., 0., 0.5, 0.], [0., 0., 0., 1.]], 24000.),
        ("sheared x by y", [[1., 0., 0., 0.], [0.5, 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]], 8000.),
    ] {
        let scaled = transform_matrix(&source, matrix).unwrap();
        for (mirror, reflection) in mirrors {
            let what = format!("{map}, mirrored {mirror}");
            let mirrored = transform_matrix(&scaled, reflection).unwrap();
            let part = crate::placement::reflected(scaled.record(), &reflection).unwrap_or_else(|| panic!("{what}: not reflected"));
            assert_eq!(mirrored.record(), &part.brep, "{what}: not the reflected record");
            // Faces keep their order: each plane's axes are the images of the scaled plane's.
            for (f, ([u, v], [su, sv])) in axes(&mirrored).into_iter().zip(axes(&scaled)).enumerate() {
                let (iu, iv) = (image(reflection, su), image(reflection, sv));
                assert!(
                    u.dist(iu) < 1e-12 * su.length() && v.dist(iv) < 1e-12 * sv.length(),
                    "{what}: face {f} axes {u:?}, {v:?}, expected {iu:?}, {iv:?}"
                );
            }
            let mesh = mirrored.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap_or_else(|e| panic!("{what}: not meshed: {e}"));
            let volume = mesh.measure().volume;
            assert!((volume - want).abs() < 1e-6 * want, "{what}: meshed volume {volume}, expected {want}");
            let m = crate::measure(&mirrored).unwrap();
            assert_eq!((m.faces, m.edges, m.vertices, m.shells), (6, 12, 8, 1), "{what}");
            assert!((m.volume - want).abs() < 1e-9 * want, "{what}: volume {}, expected {want}", m.volume);
            // Every corner is the image of one of the scaled box's corners.
            for c in &mirrored.record().vertices {
                let c = Vec3::from(c.point);
                assert!(
                    scaled.record().vertices.iter().any(|s| image(reflection, Vec3::from(s.point)).dist(c) < 1e-9),
                    "{what}: corner {c:?} is not the image of a corner"
                );
            }
            let read_back = Body::from_record(mirrored.record().clone()).unwrap();
            assert!(matches!(crate::validity(&read_back).smlib, Some(crate::SmlibCheck::Valid)), "{what}: {:?}", crate::validity(&read_back).smlib);
        }
    }
}

/// Times mirroring an open sheet of `n` × `n` spline patches by reflecting its record and, alternating,
/// by SMLib's mirror, with a rotation for scale. Run by hand, without other builds running
/// (`MIRROR_BENCH_N` lists the sizes):
/// `cargo test -p solidcraft-kernel --profile profiling --lib benchmark_mirror_large_sheet -- --ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "benchmark: run by hand"]
fn benchmark_mirror_large_sheet() {
    let sizes: Vec<usize> = std::env::var("MIRROR_BENCH_N").ok().map_or(vec![10, 20, 30], |s| s.split(',').filter_map(|x| x.parse().ok()).collect());
    let rotate = [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [10., 20., 30., 1.]];
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    for n in sizes {
        let sheet = crate::iges_in::tests::patch_grid_sheet(n);
        for run in 0..3 {
            // Placed first, as in a design, so the body keeps no SMLib form yet.
            let placed = transform_matrix(&sheet, rotate).unwrap();
            let t = std::time::Instant::now();
            let _ = transform_matrix(&placed, rotate).unwrap().record().faces.len();
            let move_ms = ms(t);
            let order: [bool; 2] = if run % 2 == 0 { [true, false] } else { [false, true] };
            for fast in order {
                let placed = transform_matrix(&sheet, rotate).unwrap();
                solidcraft_profile::reset();
                solidcraft_profile::set_enabled(!fast && run == 0);
                let t = std::time::Instant::now();
                let mirrored = if fast { transform_matrix(&placed, MIRROR_Y5) } else { transformed(&placed, &MIRROR_Y5) }.unwrap();
                let mirror_ms = ms(t);
                solidcraft_profile::set_enabled(false);
                println!(
                    "MIRROR_BENCH n={n} faces={} run={run} reflected_record={fast} move_ms={move_ms:.2} mirror_ms={mirror_ms:.1} faces_out={}",
                    sheet.face_count(),
                    mirrored.face_count()
                );
                if !fast && run == 0 {
                    println!("{}", solidcraft_profile::report().table(20));
                }
            }
        }
    }
}

/// Regression for #29930: a cylinder of radius 10 and height 30 with a near-full rim fillet
/// (`r = 9.99999`, leaving a `1e-5` mm offset radius within `inputs.tol = 1e-5`) must build,
/// keep its exact volume, and still recertify and measure identically after any rigid motion
/// (translation, quarter turn about Z, quarter turn about X, or a general rotation).
#[test]
fn near_full_rim_fillet_measures_after_rotation() {
    let cyl = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
    let rounded = crate::fillet(&cyl, &[Vec3::new(6.0, 8.0, 30.0)], 9.99999).unwrap();
    let before = crate::measure(&rounded).unwrap();
    // Exact Pappus volume: pi * R^2 * (H - r) + pi * ((R - r)^2 * r + (R - r) * pi * r^2 / 2 + 2/3 * r^3)
    let r = 9.99999_f64;
    let d = 10.0 - r;
    let pi = std::f64::consts::PI;
    let expected_vol = pi * 100.0 * (30.0 - r) + pi * (d * d * r + 0.5 * d * pi * r * r + (2.0 / 3.0) * r * r * r);
    assert!(
        (before.volume - expected_vol).abs() < 1e-7,
        "unmoved volume {:.15} != expected {:.15} (faces={})",
        before.volume,
        expected_vol,
        before.faces
    );

    let trans = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, -7.0, 3.0, 1.0]];
    let rot_z = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let rot_x = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    // Orthonormal general rotation (0.36, 0.48, -0.8) x (-0.8, 0.6, 0.0) = (0.48, 0.64, 0.6).
    let rot_gen = [[0.36, 0.48, -0.8, 0.0], [-0.8, 0.6, 0.0, 0.0], [0.48, 0.64, 0.6, 0.0], [5.0, -7.0, 3.0, 1.0]];

    for (label, matrix) in [("translate", trans), ("rot_z", rot_z), ("rot_x", rot_x), ("rot_gen", rot_gen)] {
        let moved = transform_matrix(&rounded, matrix).unwrap();
        let after = crate::measure(&moved).unwrap_or_else(|e| panic!("{label}: measure failed: {e}"));
        assert_eq!(after.faces, before.faces, "{label}: face count changed");
        assert!((after.volume - expected_vol).abs() < 1e-7, "{label}: volume {:.15} != expected {:.15}", after.volume, expected_vol);
        let read_back = Body::from_record(moved.record().clone()).unwrap();
        assert!(
            matches!(crate::validity(&read_back).smlib, Some(crate::SmlibCheck::Valid)),
            "{label}: read_back validity {:?}",
            crate::validity(&read_back).smlib
        );
    }
}

/// #30729 review: a ray's box for a rigidly placed copy is its template's exact box, moved, which
/// every copy shares: working it out does not move the copy's record (a loose box would make each
/// copy's own record and kernel form, so retained geometry would grow with the copy count), and
/// the box is the template's, shifted.
#[test]
fn a_ray_box_of_a_placed_copy_leaves_its_record_unmoved() {
    let source = periodic_cylinder();
    let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    let placed = transform_matrix(&source, shift).unwrap();
    let bb = placed.ray_box().expect("a placed copy has a ray box");
    assert!(placed.record.pending() && !placed.lazy_move_made(), "the ray box does not move the record");
    let template = source.exact_bounds().unwrap();
    for (got, want) in [(bb.min, template.min), (bb.max, template.max)] {
        assert!((got.x - (want.x + 100.0)).abs() < 1e-6, "{got:?} against {want:?} moved 100 along x");
        assert!((got.y - want.y).abs() < 1e-6 && (got.z - want.z).abs() < 1e-6, "{got:?} against {want:?}");
    }
}

/// Whether two measures agree to the last digit, as a design saved with one and evaluated again
/// with the other is asked to.
fn same_digits(what: &str, got: &crate::MassMeasure, own: &crate::MassMeasure) {
    assert_eq!([got.volume, got.area].map(f64::to_bits), [own.volume, own.area].map(f64::to_bits), "{what}: {got:?} against {own:?}");
    assert_eq!((got.centroid, got.bbox), (own.centroid, own.bbox), "{what}");
}

/// #26513: the first measure of a rigidly moved part reads its record moved to be looked at, not
/// the copy's own, which takes seconds to write and read back where a face is an offset. So the
/// record is still unmoved after it, no form of the copy is kept, and the copy's own record
/// measures the same to the last digit. By hand: a box
/// 10 x 20 x 30 from the origin holds 6000 with the area 2 (200 + 300 + 600) = 2200 and the centre
/// (5, 10, 15). The rotation takes x to (0.36, 0.48, -0.8), y to (-0.8, 0.6, 0) and z to (0.48,
/// 0.64, 0.6), so the box reaches from -16 to 3.6 + 14.4 along x, 0 to 4.8 + 12 + 19.2 along y and
/// -8 to 18 along z, its centre at (1, 18, 5); the move adds (5, -7, 3).
#[test]
fn measuring_a_placed_copy_leaves_its_record_unmoved() {
    let turn = [[0.36, 0.48, -0.8, 0.0], [-0.8, 0.6, 0.0, 0.0], [0.48, 0.64, 0.6, 0.0], [5.0, -7.0, 3.0, 1.0]];
    let source = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    // The source's form at hand, then let go (as when the part has left the model).
    for released in [false, true] {
        source.smlib().unwrap();
        if released {
            source.release_kernel_form();
        }
        let placed = transform_matrix(&source, turn).unwrap();
        let got = crate::measure_mass(&placed).unwrap();
        assert!(placed.record.pending() && !placed.holds_kernel_form(), "released {released}: measured without the copy's record");
        assert!((got.volume - 6000.0).abs() < 1e-9 * 6000.0 && (got.area - 2200.0).abs() < 1e-9 * 2200.0, "{got:?}");
        assert!(got.centroid.dist(Vec3::new(6.0, 11.0, 8.0)) < 1e-9, "{got:?}");
        assert!(got.bbox.min.dist(Vec3::new(-11.0, -7.0, -5.0)) < 1e-9 && got.bbox.max.dist(Vec3::new(23.0, 29.0, 21.0)) < 1e-9, "{got:?}");
        // Read back from its own record, the copy measures the same.
        let own = crate::measure_mass(&Body::from_record(placed.record().clone()).unwrap()).unwrap();
        same_digits("the box", &got, &own);
    }
    // Rounded parts, their rounds held by definitions: a move keeps the volume and the area.
    let rounded = rounded_bodies();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(rounded.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let rounded = &rounded;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((what, body)) = rounded.get(idx) else { break };
                            let before = crate::measure_mass(body).unwrap();
                            let placed = transform_matrix(body, turn).unwrap();
                            let after = crate::measure(&placed).unwrap();
                            assert!(placed.record.pending(), "{what}: measured without moving the record");
                            // The merged counts are the ones the moved record gives.
                            placed.record();
                            assert!(!placed.record.pending(), "{what}");
                            assert_eq!(after.merged, crate::merged_topology(&placed).unwrap(), "{what}");
                            let own = crate::measure(&Body::from_record(placed.record().clone()).unwrap()).unwrap();
                            assert_eq!(
                                [after.volume, after.area].map(f64::to_bits),
                                [own.volume, own.area].map(f64::to_bits),
                                "{what}: {after:?} against {own:?}"
                            );
                            assert_eq!((after.centroid, after.bbox), (own.centroid, own.bbox), "{what}");
                            assert!(
                                (after.volume - before.volume).abs() < 1e-7 * before.volume,
                                "{what}: {} against {}",
                                after.volume,
                                before.volume
                            );
                            assert!((after.area - before.area).abs() < 1e-7 * before.area, "{what}: {} against {}", after.area, before.area);
                            let c = [before.centroid.x, before.centroid.y, before.centroid.z];
                            assert!(after.centroid.dist(moved(turn, c)) < 1e-6, "{what}: {after:?}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #26513: a measure of a placed copy stopped while its form is made ends as a stop; it
/// does not go on to write and read back the copy's own record, the slow way for a copy that is
/// not read so. Nothing of the stop is kept: the next measure gives the box its volume.
#[test]
fn a_stopped_measure_of_a_placed_copy_does_not_move_its_record() {
    let turn = [[0.6, 0.8, 0.0, 0.0], [-0.8, 0.6, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, -7.0, 3.0, 1.0]];
    let source = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    source.smlib().unwrap();
    let placed = transform_matrix(&source, turn).unwrap();
    let stop = crate::Stop::new();
    stop.stop();
    let stopped = stop.within(|| placed.measured_form().map(|_| ()));
    assert!(matches!(stopped, Err(crate::KernelError::Stopped(_))), "{stopped:?}");
    assert!(matches!(stop.within(|| crate::measure_mass(&placed)), Err(crate::KernelError::Stopped(_))));
    assert!(placed.record.pending() && !placed.holds_kernel_form(), "the stopped measure moved the copy's record");
    let volume = crate::measure_mass(&placed).unwrap().volume;
    assert!((volume - 6000.0).abs() < 1e-9 * 6000.0, "{volume}");
}

/// #26513: the kernel's own move takes a turn under 1e-12 for none and leaves the body, but far
/// from the origin such a turn moves it by more than rounding. By hand: a turn of 9e-13 about z
/// moves a point at x = 1e8 by 0.00009 along y, so the box 10 x 20 x 30 there reaches from
/// y = 0.00009 to 20.00009, its centre at 10.00009.
#[test]
fn a_tiny_turn_of_a_far_part_is_measured_where_it_moves_it() {
    let turn = [[1.0, 9e-13, 0.0, 0.0], [-9e-13, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let source = crate::box_solid(Vec3::new(1e8, 0.0, 0.0), Vec3::new(1e8 + 10.0, 20.0, 30.0)).unwrap();
    let placed = transform_matrix(&source, turn).unwrap();
    assert!(placed.record.pending(), "a rigid move, its record not moved yet");
    let got = crate::measure_mass(&placed).unwrap();
    assert!((got.bbox.min.y - 9e-5).abs() < 1e-9 && (got.bbox.max.y - 20.00009).abs() < 1e-9, "{got:?}");
    assert!((got.centroid.y - 10.00009).abs() < 1e-9 && (got.volume - 6000.0).abs() < 1e-9 * 6000.0, "{got:?}");
}

/// #42759: a scale with uneven factors makes a ball's face a spline whose parameter box is the
/// whole turn, not the face's own. A face of less than half a turn between the ball's two poles
/// was then read back one whole turn too wide: half a ball joined to the +X face of a box, whose
/// round is two faces of a quarter turn there, came out 10 % too large, and so did a slice cut
/// from a ball. By hand: the box and half a ball, or a quarter and three quarters of a ball,
/// times the three factors.
#[test]
fn an_uneven_scale_keeps_the_volume_of_part_of_a_ball() {
    let ball = 4.0 / 3.0 * std::f64::consts::PI * 15.0_f64.det_powi(3);
    let slab = crate::box_solid(Vec3::ZERO, Vec3::new(100.0, 70.0, 40.0)).unwrap();
    let mut parts = Vec::new();
    for at in [[100.0, 35.0, 20.0], [0.0, 35.0, 20.0], [50.0, 70.0, 20.0], [50.0, 0.0, 20.0], [50.0, 35.0, 40.0], [50.0, 35.0, 0.0]] {
        let round = crate::sphere(Vec3::from(at), 15.0).unwrap();
        let part = crate::boolean(&slab, &round, crate::BoolOp::Union).unwrap().unwrap();
        parts.push((format!("half a ball at {at:?}"), part, 280_000.0 + 0.5 * ball));
    }
    let round = crate::sphere(Vec3::ZERO, 15.0).unwrap();
    for (x, y) in [(0.0, 0.0), (-20.0, 0.0), (0.0, -20.0), (-20.0, -20.0)] {
        let quarter = crate::box_solid(Vec3::new(x, y, -20.0), Vec3::new(x + 20.0, y + 20.0, 20.0)).unwrap();
        for (op, share) in [(crate::BoolOp::Intersect, 0.25), (crate::BoolOp::Cut, 0.75)] {
            let part = crate::boolean(&round, &quarter, op).unwrap().unwrap();
            parts.push((format!("{share} of a ball, corner {x} {y}"), part, share * ball));
        }
    }
    for [x, y, z] in [[1.0, 1.0, 3.0], [1.0, 1.05, 1.0], [2.0, 0.5, 1.3]] {
        let matrix = [[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0], [0.0, 0.0, 0.0, 1.0]];
        for (what, part, volume) in &parts {
            let scaled = transform_matrix(part, matrix).unwrap();
            let want = volume * x * y * z;
            let got = crate::measure(&scaled).unwrap().volume;
            assert!((got - want).abs() < 1e-7 * want, "{what}, scaled {x} {y} {z}: {got}, not {want}");
            assert!(scaled.validity().is_empty(), "{what}, scaled {x} {y} {z}: {:?}", scaled.validity());
        }
    }
}

/// The cone of radius `5 s` and height `12 s` as Solid > Cone makes it: its half section turned about
/// z, then placed with its axis along (0, -0.6, 0.8) and its apex at the origin.
fn cone_with_its_apex_at_the_origin(s: f64) -> Body {
    let (radius, height) = (5.0 * s, 12.0 * s);
    let section = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(radius, 0.0), Vec2::new(0.0, height)]), holes: vec![] };
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let cone = crate::revolve(&plane, &[section], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().remove(0);
    let axis = Vec3::new(0.0, -0.6, 0.8).normalized().unwrap();
    let base = Vec3::new(0.0, 7.2 * s, -9.6 * s);
    let x = Plane::from_normal(base, axis).unwrap().x;
    let y = axis.cross(x);
    transform_matrix(&cone, [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [axis.x, axis.y, axis.z, 0.0], [base.x, base.y, base.z, 1.0]]).unwrap()
}

/// tangency-labs/solidcraft#41119: a placed cone of 2.5 to 10 m in radius is valid and its tip cuts
/// off flat, `2 s` below an apex at the origin. The placement moves the record's control points, and
/// those of the apex came out a few 1e-12 apart, more than the body check allows at the origin, so
/// some sizes gave no cone (5750: "Face Loop has bad orientation"). The tip's volume is
/// `pi d^3 (100 / 2197) / K^(3/2)`, `d = 2 s` and `K = 0.64 - 25/169`: the ellipse in which the
/// plane cuts a cone of slope 5/12 that leans by asin 0.6, on a height `d`.
#[test]
fn a_large_cone_placed_with_its_apex_at_the_origin_is_cut_flat_at_every_size() {
    for radius in [2500.0, 3250.0, 4418.0, 5000.0, 5500.0, 5750.0, 6500.0, 7250.0, 7774.0, 8250.0, 8500.0, 9750.0, 10000.0] {
        let s = radius / 5.0;
        let cone = cone_with_its_apex_at_the_origin(s);
        let valid = |body: &Body| matches!(crate::validity(body).smlib, Some(crate::SmlibCheck::Valid));
        assert!(valid(&cone), "radius {radius}: {:?}", crate::validity(&cone).smlib);
        let corner = Vec3::new(-40.0 * s, -40.0 * s, -2.0 * s);
        let above = crate::box_solid(corner, corner + Vec3::new(80.0 * s, 80.0 * s, 40.0 * s)).unwrap();
        let tip = crate::boolean(&cone, &above, crate::BoolOp::Intersect).unwrap().unwrap();
        assert!(valid(&tip), "radius {radius}: {:?}", crate::validity(&tip).smlib);
        let record = tip.record();
        assert_eq!((record.shells.len(), record.faces.len(), record.edges.len(), record.vertices.len()), (1, 2, 3, 3), "radius {radius}");
        let kinds = |is: fn(&Surface) -> bool| record.faces.iter().filter(|f| is(&f.surface)).count();
        assert_eq!((kinds(|s| matches!(s, Surface::Cone { .. })), kinds(|s| matches!(s, Surface::Plane { .. }))), (1, 1), "radius {radius}");
        let k = 0.64_f64 - 25.0 / 169.0;
        let want = std::f64::consts::PI * (8.0 * s * s * s) * (100.0 / 2197.0) / (k * k.sqrt());
        let got = crate::measure(&tip).unwrap().volume;
        assert!((got - want).abs() < 1e-9 * want, "radius {radius}: volume {got}, expected {want}");
    }
}
