use super::*;
use solidcore_record::brep::Surface;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    [a[0] / n, a[1] / n, a[2] / n]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A box of `size` from the origin as its faces: six planes, each bounded by four line edges run
/// counter-clockwise seen from outside, its normal outward.
fn box_solid(size: f64) -> faces::Solid {
    // vertex x + 2y + 4z at (x, y, z) * size
    let vertices: Vec<[f64; 3]> = (0..8).map(|i| [(i & 1) as f64 * size, ((i >> 1) & 1) as f64 * size, ((i >> 2) & 1) as f64 * size]).collect();
    let corners = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut edges: Vec<faces::Edge> = Vec::new();
    let mut faces_out = Vec::new();
    for c in corners {
        let mut lp = Vec::new();
        for k in 0..4 {
            let (from, to) = (c[k], c[(k + 1) % 4]);
            let (start, end) = (from.min(to), from.max(to));
            let e = match edges.iter().position(|e| (e.start, e.end) == (start, end)) {
                Some(e) => e,
                None => {
                    let d = sub(vertices[end], vertices[start]);
                    edges.push(faces::Edge { start, end, curve: faces::Curve::Line { origin: vertices[start], dir: unit(d), length: size } });
                    edges.len() - 1
                }
            };
            lp.push((e, start == from));
        }
        let (a, b, d) = (vertices[c[0]], vertices[c[1]], vertices[c[2]]);
        let frame = Frame { origin: a, axis: unit(cross(sub(b, a), sub(d, b))), ref_dir: unit(sub(b, a)) };
        faces_out.push(faces::Face { surface: faces::Surface::Plane { frame }, same_sense: true, loops: vec![lp] });
    }
    faces::Solid { tolerance: 1e-6, vertices, edges, faces: faces_out, voids: Vec::new() }
}

#[test]
fn a_box_given_as_its_faces_is_a_closed_body_of_its_volume() {
    let body = solid_from_faces(&box_solid(10.0)).unwrap();
    let record = body.record();
    assert_eq!(record.faces.len(), 6);
    assert!(record.faces.iter().all(|f| matches!(f.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. })));
    let volume = body.volume_at(1e-6).unwrap();
    assert!((volume - 1000.0).abs() < 1e-6, "volume {volume}");
}

/// `solid` moved by `by`.
fn moved(mut solid: faces::Solid, by: [f64; 3]) -> faces::Solid {
    let to = |p: &mut [f64; 3]| (0..3).for_each(|i| p[i] += by[i]);
    solid.vertices.iter_mut().for_each(to);
    for edge in &mut solid.edges {
        if let faces::Curve::Line { origin, .. } = &mut edge.curve {
            to(origin);
        }
    }
    for face in &mut solid.faces {
        if let faces::Surface::Plane { frame } = &mut face.surface {
            to(&mut frame.origin);
        }
    }
    solid
}

/// #36008: the hollows of a solid are cut out of it, each given as the solid that fills it: one
/// body of the outside's volume less theirs, with every shell's faces.
#[test]
fn the_voids_of_a_solid_are_hollows_in_one_body() {
    let mut solid = box_solid(10.0);
    solid.voids = vec![moved(box_solid(2.0), [1.0, 1.0, 1.0]), moved(box_solid(3.0), [5.0, 5.0, 5.0])];
    let body = solid_from_faces(&solid).unwrap();
    assert_eq!(body.record().faces.len(), 18);
    let volume = body.volume_at(1e-6).unwrap();
    assert!((volume - (1000.0 - 8.0 - 27.0)).abs() < 1e-6, "volume {volume}");
    // A hollow has none of its own: the inner one was left out without a word (#38132 review).
    let mut nested = solid.clone();
    nested.voids[1].voids = vec![moved(box_solid(1.0), [6.0, 6.0, 6.0])];
    let refused = solid_from_faces(&nested).map(|_| ()).unwrap_err();
    assert!(matches!(&refused, KernelError::Invalid(why) if why.contains("a hollow of its own")), "{refused:?}");
    // An open hollow is refused like an open outside.
    solid.voids[1].faces.pop();
    assert!(solid_from_faces(&solid).is_err());
}

/// A disc 60 mm across and 8 mm thick as its three faces: a wall round the z axis between two
/// closed circles whose centres lie `off` it (below, above), each starting at `angle`.
fn disc(angle: f64, off: [[f64; 2]; 2], tolerance: f64) -> faces::Solid {
    let (up, start) = ([0.0, 0.0, 1.0], [cad_geom::det::cos(angle), cad_geom::det::sin(angle), 0.0]);
    let level = |z: f64| Frame { origin: [0.0, 0.0, z], axis: up, ref_dir: [1.0, 0.0, 0.0] };
    let centres = [[off[0][0], off[0][1], 0.0], [off[1][0], off[1][1], 8.0]];
    let edge = |i: usize| faces::Edge {
        start: i,
        end: i,
        curve: faces::Curve::Circle { frame: Frame { origin: centres[i], axis: up, ref_dir: start }, radius: 30.0 },
    };
    let cap =
        |z: f64, i: usize, up: bool| faces::Face { surface: faces::Surface::Plane { frame: level(z) }, same_sense: up, loops: vec![vec![(i, up)]] };
    let wall = faces::Surface::Cylinder { frame: level(0.0), radius: 30.0 };
    faces::Solid {
        tolerance,
        vertices: centres.iter().map(|c| [c[0] + 30.0 * start[0], c[1] + 30.0 * start[1], c[2]]).collect(),
        edges: vec![edge(0), edge(1)],
        faces: vec![
            cap(0.0, 0, false),
            faces::Face { surface: wall, same_sense: true, loops: vec![vec![(0, true)], vec![(1, false)]] },
            cap(8.0, 1, true),
        ],
        voids: Vec::new(),
    }
}

/// #36008: a fit to a mesh puts the rims of a turned part beside its axis, within its tolerance.
/// The seam between their starts then lay beside the wall's own ruling, and SMLib's check refused
/// the disc: the first two for the seam, the third for its edges. The volume is that of the disc
/// between its surfaces; an exact disc is built as it is given.
#[test]
fn a_disc_whose_rims_the_fit_put_beside_its_axis_is_built() {
    let quarter = std::f64::consts::FRAC_PI_2;
    for (angle, off) in [
        (quarter, [[0.0034, -0.0067], [0.0093, 0.0081]]),
        (quarter, [[-0.0064, -0.0085], [0.0029, -0.0009]]),
        (1.0, [[-0.0099, 0.0045], [0.0013, -0.0091]]),
        (0.3, [[0.0, 0.0], [0.0, 0.0]]),
    ] {
        let body = solid_from_faces(&disc(angle, off, 0.01)).unwrap_or_else(|e| panic!("{off:?}: {e}"));
        let record = body.record();
        assert_eq!((record.faces.len(), record.edges.len()), (3, 3), "{off:?}");
        let volume = body.volume_at(1e-6).unwrap();
        assert!((volume - std::f64::consts::PI * 900.0 * 8.0).abs() < 1e-3, "{off:?}: volume {volume}");
    }
}

#[test]
fn faces_naming_what_is_not_there_are_refused_not_panicked_on() {
    let mut bad = box_solid(10.0);
    bad.edges[0].start = 99;
    assert!(matches!(solid_from_faces(&bad), Err(KernelError::Invalid(_))));
    let mut bad = box_solid(10.0);
    bad.faces[0].loops[0][0].0 = 99;
    assert!(matches!(solid_from_faces(&bad), Err(KernelError::Invalid(_))));
    let mut bad = box_solid(10.0);
    bad.vertices[0] = [f64::NAN, 0.0, 0.0];
    assert!(matches!(solid_from_faces(&bad), Err(KernelError::Invalid(_))));
    // open: a face left out
    let mut open = box_solid(10.0);
    open.faces.pop();
    assert!(solid_from_faces(&open).is_err());
    assert!(solid_from_faces(&faces::Solid::default()).is_err());
}

/// #29105: faces whose STEP text would pass the reader's limit are refused before the read, in
/// Convert Mesh's terms with Reduce Mesh as the way round, not as a "STEP file too large". The
/// limit is the reader's own, so a raised Largest file to open lets the same faces through.
#[test]
fn faces_too_large_for_the_round_trip_are_refused_in_convert_mesh_terms() {
    let limit = solidcore_step::p21::MAX_BYTES;
    assert!(fits_the_reader(limit, limit).is_ok());
    assert!(fits_the_reader(1000, limit).is_ok());
    let Err(KernelError::Failed(why)) = fits_the_reader(817 << 20, limit) else { panic!("817 MB of faces is refused") };
    assert!(why.contains("817 MB") && why.contains("512 MB"), "{why}");
    assert!(why.contains("Reduce Mesh"), "{why}");
    assert!(!why.contains("STEP"), "{why}");
    // Largest file to open raised to 1024 MB: the reader takes 817 MB, so the faces build.
    assert!(fits_the_reader(817 << 20, 1024 << 20).is_ok());
    // The limit in use is at least the parser's default.
    assert!(crate::step_max_bytes() >= limit);
    // A box is far below it and builds as before.
    assert!(solid_from_faces(&box_solid(10.0)).is_ok());
}

/// #36314: more faces than the STEP reader takes in one solid (537,635 were reported, the most is
/// 500,000) are refused before they are written out, naming both numbers and Reduce Mesh, not as a
/// STEP import with no bodies. The faces here are a box's six over again: the count is all that is
/// read of them.
#[test]
fn more_faces_than_the_reader_takes_are_refused_naming_the_limit() {
    assert!(few_enough(500_000).is_ok());
    let mut many = box_solid(10.0);
    many.faces = many.faces.iter().cycle().take(537_635).cloned().collect();
    let Err(KernelError::Failed(why)) = solid_from_faces(&many) else { panic!("537,635 faces are refused") };
    assert!(why.contains("537635 faces") && why.contains("at most 500000"), "{why}");
    assert!(why.contains("Reduce Mesh") && !why.contains("STEP"), "{why}");
}

/// A solid of plane faces, each given as its corners in order round its outward normal (the
/// plane is through the first corner, its normal by Newell's sum), its edges lines.
fn planar_solid(vertices: Vec<[f64; 3]>, polygons: &[&[usize]], tolerance: f64) -> faces::Solid {
    let mut edges: Vec<faces::Edge> = Vec::new();
    let mut faces_out = Vec::new();
    for c in polygons {
        let mut lp = Vec::new();
        let mut normal = [0.0; 3];
        for k in 0..c.len() {
            let (from, to) = (c[k], c[(k + 1) % c.len()]);
            let (p, q) = (vertices[from], vertices[to]);
            normal =
                [normal[0] + (p[1] - q[1]) * (p[2] + q[2]), normal[1] + (p[2] - q[2]) * (p[0] + q[0]), normal[2] + (p[0] - q[0]) * (p[1] + q[1])];
            let (start, end) = (from.min(to), from.max(to));
            let e = match edges.iter().position(|e| (e.start, e.end) == (start, end)) {
                Some(e) => e,
                None => {
                    let d = sub(vertices[end], vertices[start]);
                    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    edges.push(faces::Edge { start, end, curve: faces::Curve::Line { origin: vertices[start], dir: unit(d), length } });
                    edges.len() - 1
                }
            };
            lp.push((e, start == from));
        }
        let (a, b) = (vertices[c[0]], vertices[c[1]]);
        let frame = Frame { origin: a, axis: unit(normal), ref_dir: unit(sub(b, a)) };
        faces_out.push(faces::Face { surface: faces::Surface::Plane { frame }, same_sense: true, loops: vec![lp] });
    }
    faces::Solid { tolerance, vertices, edges, faces: faces_out, voids: Vec::new() }
}

/// A 10 mm box whose front face (y = 0) has a spike at its bottom right corner, as a
/// Reconstruct of RPI-TOP.STL left one (#31225): its outline runs the whole bottom edge to the
/// corner, then `back` mm back along it to M, `off` mm above it, before it goes up. The sliver
/// between M, the corner and the corner above is a face of its own on the same plane, so the
/// solid closes.
fn box_with_a_spike(back: f64, off: f64, tolerance: f64) -> faces::Solid {
    let s = 10.0;
    let mut vertices: Vec<[f64; 3]> = (0..8).map(|i| [(i & 1) as f64 * s, ((i >> 1) & 1) as f64 * s, ((i >> 2) & 1) as f64 * s]).collect();
    vertices.push([s - back, 0.0, off]); // M, vertex 8
    planar_solid(vertices, &[&[0, 2, 3, 1], &[4, 5, 7, 6], &[0, 1, 8, 5, 4], &[1, 5, 8], &[2, 6, 7, 3], &[0, 4, 6, 2], &[1, 3, 7, 5]], tolerance)
}

/// #31225: a solid whose check fails a test beyond the warnings is refused, naming the test
/// and the Standard method as the way round, instead of a body every later feature refuses; one
/// that fails only warnings of its curves (a kink at a knot), or passes, is kept. The failed
/// tests are those RPI-TOP.STL's solid gave, set as the known check of a box: a small solid
/// that fails them is not to be had (see the next test).
#[test]
fn a_closed_solid_that_fails_the_check_is_refused_with_the_standard_method_as_the_way_round() {
    use solidcore_record::Vec3;
    let checked = |text: &str| {
        let body = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let failures = text.lines().count();
        crate::validation::know(&body, |k| k.check = Some(solidcraft_smlib::CheckReport { failures, text: text.into() }));
        usable(body)
    };
    let coincident = "SmFace::Test #34 Face has partially Coincident Edges: Face has partially Coincident Edges. [owner SmFace]";
    let seam = "SmFace::Test #36 Face Near missing Seam: Face Surface Seam has suspicious Edge near seam [owner SmFace]";
    let kink = "SmBSplineCurve::Test #8 Bad CurveKink: 3D BSplineCurve Warning: Kink at interior knot (offset=0.9994289, tolerance=0.9998477) [owner SmBSplineCurve] [edge 6]";
    for (text, named) in [(coincident.to_string(), "Face has partially Coincident Edges"), (format!("{kink}\n{seam}"), "Face Near missing Seam")] {
        let Err(KernelError::Invalid(why)) = checked(&text) else { panic!("a solid failing {text:?} is refused") };
        assert!(why.contains(named), "{why}");
        assert!(why.contains("Standard method"), "{why}");
    }
    assert!(checked(kink).is_ok(), "a kink at a knot alone is a warning: the solid is kept");
    assert!(checked("").is_ok(), "a check that passes keeps the solid");
    // a check that does not run is no failure: the solid is kept, as the import keeps such a part
    let body = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    assert!(crate::validation::with_check_refused(|| usable(body)).is_ok());
}

/// A spike like the one that failed Test #34 in RPI-TOP.STL's solid (#31225), in a box: the
/// import's heal folds it, the check passes, and the solid builds as before, with its volume.
#[test]
fn a_spike_the_import_heals_still_builds() {
    for tolerance in [1e-6, 0.01] {
        let body = solid_from_faces(&box_with_a_spike(0.22, 0.003, tolerance)).unwrap();
        assert_eq!(crate::validation::failing_check(&body).unwrap(), crate::validation::Checked::Passed, "tolerance {tolerance}");
        let volume = body.volume_at(1e-6).unwrap();
        assert!((volume - 1000.0).abs() < 1e-3, "tolerance {tolerance}: volume {volume}");
    }
}
