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
    faces::Solid { tolerance: 1e-6, vertices, edges, faces: faces_out }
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
