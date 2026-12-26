use super::*;

/// The outside of an L-shaped bar (a step), 1 long: a floor of 2 x 1 and a wall standing on it to
/// z = 2 over x 0..1. Its outline in x, z runs anticlockwise seen from -y; each side is a face, then
/// the two ends. Edge `i` runs along y at outline corner `i`, between the sides that meet there.
fn step(flip: bool) -> Mesh {
    let outline = [
        [0.0, 0.0],
        [2.0, 0.0],
        [2.0, 1.0],
        [1.0, 1.0],
        [1.0, 2.0],
        [0.0, 2.0],
    ];
    let mut m = Mesh::default();
    let quad = |m: &mut Mesh, q: [Vec3; 4], n: Vec3, face: u32| {
        let k = m.positions.len() as u32;
        m.positions.extend(q);
        m.normals.extend([if flip { -n } else { n }; 4]);
        for t in [[k, k + 1, k + 2], [k, k + 2, k + 3]] {
            m.triangles.push(if flip { [t[0], t[2], t[1]] } else { t });
            m.tri_face.push(face);
        }
    };
    let p = |i: usize, y: f64| Vec3::new(outline[i % 6][0], y, outline[i % 6][1]);
    for i in 0..6 {
        let along = p(i + 1, 0.0) - p(i, 0.0);
        let n = Vec3::new(along.z, 0.0, -along.x).normalized().unwrap();
        quad(
            &mut m,
            [p(i, 0.0), p(i, 1.0), p(i + 1, 1.0), p(i + 1, 0.0)],
            n,
            i as u32,
        );
    }
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    for (x, z) in [([0.0, 2.0], [0.0, 1.0]), ([0.0, 1.0], [1.0, 2.0])] {
        quad(
            &mut m,
            [
                v(x[0], 0.0, z[0]),
                v(x[1], 0.0, z[0]),
                v(x[1], 0.0, z[1]),
                v(x[0], 0.0, z[1]),
            ],
            -Vec3::Y,
            6,
        );
        quad(
            &mut m,
            [
                v(x[0], 1.0, z[1]),
                v(x[1], 1.0, z[1]),
                v(x[1], 1.0, z[0]),
                v(x[0], 1.0, z[0]),
            ],
            Vec3::Y,
            7,
        );
    }
    for i in 0..6 {
        m.edges.push(vec![p(i, 0.0), p(i, 1.0)]);
        m.edge_faces.push(vec![((i + 5) % 6) as u32, i as u32]);
    }
    m
}

/// The inner corner (3) shows only to an eye in front of both faces that meet there; an outer
/// corner to an eye in front of either.
#[test]
fn an_edge_is_hidden_when_its_faces_turn_away() {
    let sides = edge_sides(&step(false));
    let sides: Vec<EdgeSides> = sides.into_iter().map(Option::unwrap).collect();
    assert_eq!(
        sides.iter().map(|s| s.inner).collect::<Vec<_>>(),
        [false, false, false, true, false, false]
    );
    let from = |x: f64, z: f64| {
        let toward = Vec3::new(x, 0.0, z).normalized().unwrap();
        sides
            .iter()
            .map(|s| s.hidden_from(toward))
            .collect::<Vec<_>>()
    };
    // From above right every edge shows but the lowest left one, whose faces look down and left.
    assert_eq!(from(1.0, 1.0), [true, false, false, false, false, false]);
    // From above left the inner corner is behind the wall, and so is nothing else but (2, 0).
    assert_eq!(from(-1.0, 1.0), [false, true, false, true, false, false]);
    // From below: the inner corner and the corners above the floor's rim are hidden.
    assert_eq!(from(0.3, -1.0), [false, false, false, true, false, true]);
    // Along a face's own plane nothing is decided by it.
    assert!(
        !sides[3].hidden_from(Vec3::X),
        "the wall faces the eye, the floor is seen edge on"
    );
}

/// A round boss under a flat plate: its rim is an inner corner told by the plate alone, so it is
/// hidden from every eye above the plate's underside. An open sheet and a mesh turned inside out
/// tell nothing.
#[test]
fn only_flat_faces_of_an_outward_solid_tell() {
    let mut m = step(false);
    // The wall's side (3) as if round: its normals differ.
    let wall: Vec<u32> = m
        .triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, f)| **f == 3)
        .flat_map(|(t, _)| *t)
        .collect();
    m.normals[wall[0] as usize] = Vec3::new(1.0, 0.1, 0.0).normalized().unwrap();
    let sides = edge_sides(&m);
    let inner = sides[3].unwrap();
    assert!(inner.inner && inner.normals[1] == Vec3::ZERO);
    assert!(inner.hidden_from(-Vec3::Z) && !inner.hidden_from(Vec3::Z));
    assert_eq!(sides[4], None, "an outer corner beside a round face");
    assert!(edge_sides(&step(true)).is_empty(), "inside out");
    let mut open = step(false);
    open.edge_faces[0] = vec![0];
    assert_eq!(edge_sides(&open)[0], None, "a rim with one face");
    assert!(edge_sides(&Mesh::default()).is_empty());
}
