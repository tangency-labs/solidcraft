use super::*;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A mesh of flat quads given by their corners, its edges shared by the corners they join.
fn quads(corners: &[Vec3], faces: &[&[usize]]) -> Mesh {
    let mut mesh = Mesh::default();
    let mut at: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (f, face) in faces.iter().enumerate() {
        let first = mesh.positions.len() as u32;
        mesh.positions.extend(face.iter().map(|c| corners[*c]));
        for k in 1..face.len() as u32 - 1 {
            mesh.push_triangle([first, first + k, first + k + 1], f as u32);
        }
        for k in 0..face.len() {
            let (a, b) = (face[k], face[(k + 1) % face.len()]);
            let e = *at.entry((a.min(b), a.max(b))).or_insert_with(|| {
                mesh.edges.push(vec![corners[a], corners[b]]);
                mesh.edge_faces.push(Vec::new());
                mesh.edges.len() - 1
            });
            mesh.edge_faces[e].push(f as u32);
        }
    }
    mesh
}

/// The places of face `f`'s corners: (point, along, across).
fn places(mesh: &Mesh, found: &Strips, f: u32) -> Vec<(Vec3, f64, f64)> {
    let of = mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .zip(&found.corners);
    of.filter(|((_, face), _)| **face == f)
        .flat_map(|((t, _), at)| {
            let (tri, at) = (mesh.tri(t).unwrap(), at.unwrap());
            [0, 1, 2].map(|k| (tri[k], f64::from(at[k][0]), f64::from(at[k][1])))
        })
        .collect()
}

/// A bar of triangular section, as a fillet bead is, `long` mm along X with legs of 6.
fn bar(long: f64) -> Mesh {
    let corners = [
        v(0., 0., 0.),
        v(0., 6., 0.),
        v(0., 0., 6.),
        v(long, 0., 0.),
        v(long, 6., 0.),
        v(long, 0., 6.),
    ];
    quads(
        &corners,
        &[
            &[0, 2, 1],
            &[3, 4, 5],
            &[0, 1, 4, 3],
            &[0, 3, 5, 2],
            &[1, 2, 5, 4],
        ],
    )
}

#[test]
fn a_straight_bar_s_places_run_along_it_and_on_down_its_ends() {
    let mesh = bar(100.);
    let found = strips(&mesh);
    // an end goes on from the crown: as wide, its root as far on as it lies below the crown's edge
    assert_eq!(
        (found.widths[&0], found.widths[&1]),
        (found.widths[&4], found.widths[&4])
    );
    for f in [0, 1] {
        let end = places(&mesh, &found, f);
        let of = |y: f64, z: f64| end.iter().find(|(p, ..)| p.y == y && p.z == z).unwrap();
        let (root, toes) = (of(0., 0.), [of(6., 0.), of(0., 6.)]);
        assert!(
            (root.1 - toes[0].1 - 18f64.sqrt()).abs() < 1e-3 && root.2.abs() < 1e-6,
            "{end:?}"
        );
        assert!((toes[0].1 - toes[1].1).abs() < 1e-3 && (toes[0].2 + toes[1].2).abs() < 1e-6);
        let crown = places(&mesh, &found, 4);
        let same = crown
            .iter()
            .find(|(p, ..)| p.dist(toes[0].0) < 1e-9)
            .unwrap();
        assert!(
            (same.1 - toes[0].1).abs() < 1e-3 && (same.2 - toes[0].2).abs() < 1e-6,
            "no step at the edge"
        );
    }
    assert!((found.widths[&4] - 72f64.sqrt()).abs() < 1e-9);
    let face = places(&mesh, &found, 4);
    // the way along may be either; across is -1 on one side and 1 on the other
    let forward = face.iter().any(|(p, s, _)| p.x < 1. && *s < 1.);
    for (p, s, across) in &face {
        let want = if forward { p.x } else { 100. - p.x };
        assert!((s - want).abs() < 1e-3, "{p:?} at {s}");
        assert!((across.abs() - 1.).abs() < 1e-6);
    }
    let side = |z: f64| face.iter().find(|(p, ..)| p.z == z).unwrap().2;
    assert!((side(0.) + side(6.)).abs() < 1e-6);
}

#[test]
fn a_square_bar_s_end_caps_go_on_from_a_side() {
    let (w, l) = (5., 40.);
    let c = [
        v(0., 0., 0.),
        v(0., w, 0.),
        v(0., w, w),
        v(0., 0., w),
        v(l, 0., 0.),
        v(l, w, 0.),
        v(l, w, w),
        v(l, 0., w),
    ];
    let mesh = quads(
        &c,
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
    );
    let found = strips(&mesh);
    assert_eq!(
        found.widths.keys().copied().collect::<Vec<_>>(),
        [0, 1, 2, 3, 4, 5]
    );
}

#[test]
fn places_count_on_round_a_mitre_onto_a_leg_shorter_than_it_is_wide() {
    // a fillet bead outside a corner: 60 along X, then 4 along Y, its face 8.5 wide
    let c = [
        v(0., 0., 0.),
        v(0., -6., 0.),
        v(0., 0., 6.),
        v(60., 0., 0.),
        v(66., -6., 0.),
        v(60., 0., 6.),
        v(60., 4., 0.),
        v(66., 4., 0.),
        v(60., 4., 6.),
    ];
    let mesh = quads(
        &c,
        &[
            &[0, 2, 1],
            &[6, 7, 8],
            &[0, 1, 4, 3],
            &[0, 3, 5, 2],
            &[1, 4, 5, 2],
            &[3, 4, 7, 6],
            &[3, 6, 8, 5],
            &[4, 7, 8, 5],
        ],
    );
    let found = strips(&mesh);
    let (long, short) = (places(&mesh, &found, 4), places(&mesh, &found, 7));
    let mean = |at: &[(Vec3, f64, f64)], end: &dyn Fn(Vec3) -> bool| {
        let s: Vec<f64> = at.iter().filter(|a| end(a.0)).map(|a| a.1).collect();
        s.iter().sum::<f64>() / s.len() as f64
    };
    let start = mean(&long, &|p| p.x < 1.);
    let corner = mean(&long, &|p| p.x > 59.);
    let on = mean(&short, &|p| p.y <= 0.);
    let end = mean(&short, &|p| p.y > 3.);
    assert!((corner - on).abs() < 3., "{corner} {on}");
    // the short leg runs on the same way, along Y and not across
    assert!((on - corner).abs() < (end - start).abs());
    assert!(
        (end - on) * (corner - start) > 0.,
        "{start} {corner} {on} {end}"
    );
}

/// A fillet bead 60 long, legs of 6, its end at x = 60 rounded by an ellipsoid round the root that
/// ends at (66, 0, 0); the crown and the legs go on into the rounded end with no edge between, so
/// their outlines have no corner there.
fn rounded_bar() -> Mesh {
    let n = 16;
    let arc = |f: &dyn Fn(f64) -> Vec3| -> Vec<Vec3> {
        (0..=n).map(|k| f(f64::from(k) / f64::from(n))).collect()
    };
    let turn = std::f64::consts::PI;
    // on the ellipsoid: x - 60 = sqrt(36 - r^2) for a point r from the root
    let on = |y: f64, z: f64| v(60. + (36. - y * y - z * z).max(0.).sqrt(), y, z);
    let crown = arc(&|f| on(6. * (1. - f), 6. * f));
    let floor = arc(&|f| {
        v(
            60. + 6. * (f * turn / 2.).det_sin(),
            6. * (f * turn / 2.).det_cos(),
            0.,
        )
    });
    let wall = arc(&|f| {
        v(
            60. + 6. * (f * turn / 2.).det_sin(),
            0.,
            6. * (f * turn / 2.).det_cos(),
        )
    });
    let (o, y, z, tip) = (v(0., 0., 0.), v(0., 6., 0.), v(0., 0., 6.), v(66., 0., 0.));
    let mut mesh = Mesh {
        edges: vec![
            vec![y, v(60., 6., 0.)],
            vec![z, v(60., 0., 6.)],
            vec![o, tip],
            crown.clone(),
            floor.clone(),
            wall.clone(),
            vec![y, z],
            vec![o, y],
            vec![o, z],
        ],
        // 0 the crown, 1 the floor, 2 the wall, 3 the square start, 4 the rounded end
        edge_faces: vec![
            vec![0, 1],
            vec![0, 2],
            vec![1, 2],
            vec![0, 4],
            vec![1, 4],
            vec![2, 4],
            vec![0, 3],
            vec![1, 3],
            vec![2, 3],
        ],
        ..Mesh::default()
    };
    let mut fan = |face: u32, at: Vec3, rim: &[Vec3]| {
        for w in rim.windows(2) {
            let first = mesh.positions.len() as u32;
            mesh.positions.extend([at, w[0], w[1]]);
            mesh.push_triangle([first, first + 1, first + 2], face);
        }
    };
    fan(0, y, &[&crown[..], &[z]].concat());
    fan(1, o, &[&[y][..], &floor].concat());
    fan(2, o, &[&[z][..], &wall].concat());
    fan(3, o, &[y, z]);
    fan(4, tip, &crown);
    mesh
}

#[test]
fn a_rounded_end_goes_on_from_the_crown_to_its_tip() {
    let mesh = rounded_bar();
    let found = strips(&mesh);
    assert_eq!(
        found.widths.keys().copied().collect::<Vec<_>>(),
        [0, 1, 2, 3, 4],
        "the square start too"
    );
    let width = 72f64.sqrt();
    assert!(
        (found.widths[&0] - width).abs() < 0.01 && (found.widths[&4] - width).abs() < 0.01,
        "{:?}",
        found.widths
    );
    let place = |f: u32, p: Vec3| {
        places(&mesh, &found, f)
            .into_iter()
            .find(|(q, ..)| q.dist(p) < 1e-9)
            .unwrap()
            .1
    };
    let start = place(0, v(0., 6., 0.));
    let toe = place(4, v(60., 6., 0.));
    let tip = place(4, v(66., 0., 0.));
    assert!(
        (tip - toe) * (toe - start) > 0.,
        "the end runs on the same way: {start} {toe} {tip}"
    );
    assert!(
        (place(0, v(60., 6., 0.)) - toe).abs() < 6.,
        "and from where the crown got to"
    );
    assert!((toe - start).abs() > 50.);
}

#[test]
fn a_ramped_end_and_a_square_one_are_laid_out() {
    // the bar's end at x = 60 ramped down to (66, 0, 0) in place of a square cap
    let mut mesh = bar(60.);
    let tip = v(66., 0., 0.);
    let root = v(60., 0., 0.);
    for p in mesh
        .positions
        .iter_mut()
        .chain(mesh.edges.iter_mut().flatten())
    {
        if p.dist(root) < 1e-9 {
            *p = tip;
        }
    }
    let found = strips(&mesh);
    assert_eq!(
        found.widths.keys().copied().collect::<Vec<_>>(),
        [0, 1, 2, 3, 4],
        "the square start too"
    );
    assert!((found.widths[&1] - 72f64.sqrt()).abs() < 1e-6);
}

#[test]
fn a_side_cut_up_by_its_neighbours_still_runs_along() {
    // a flat crown 100 by 8 whose lower side steps in round a part 10 wide and 2 deep, and whose
    // right end is two edges with a corner between them
    let c = [
        v(0., 0., 0.),
        v(40., 0., 0.),
        v(40., 2., 0.),
        v(50., 2., 0.),
        v(50., 0., 0.),
        v(100., 0., 0.),
        v(103., 4., 0.),
        v(100., 8., 0.),
        v(0., 8., 0.),
    ];
    let mesh = quads(&c, &[&[0, 1, 2, 3, 4, 5, 6, 7, 8]]);
    let found = strips(&mesh);
    let face = places(&mesh, &found, 0);
    let forward = face.iter().any(|(p, s, _)| p.x < 1. && *s < 20.);
    let at = |x: f64, y: f64| {
        face.iter()
            .find(|(p, ..)| p.dist(v(x, y, 0.)) < 1e-9)
            .unwrap()
    };
    for (x, y) in [(0., 0.), (100., 0.), (100., 8.), (0., 8.)] {
        let s = at(x, y).1;
        let s = if forward { s } else { 100. - s };
        assert!((s - x).abs() < 8., "({x}, {y}) at {s}");
    }
    assert!(at(0., 0.).2 * at(0., 8.).2 < -0.9, "one side each");
}

#[test]
fn a_hole_in_a_face_leaves_its_long_sides() {
    let mut mesh = bar(100.);
    let ring: Vec<Vec3> = (0..=12)
        .map(|k| {
            let a = std::f64::consts::TAU * f64::from(k % 12) / 12.;
            v(50. + a.det_cos(), 3. + a.det_sin(), 0.)
        })
        .collect();
    mesh.edges.push(ring);
    mesh.edge_faces.push(vec![2]);
    let found = strips(&mesh);
    let placed: Vec<_> = found.widths.keys().copied().collect();
    assert_eq!(placed, [0, 1, 2, 3, 4]);
}

/// Three closed faces of 48 pieces round Z between the circles `at` (radius, height): 0 from the
/// first to the second, 1 on to the third, 2 back to the first.
fn ring(at: [(f64, f64); 3]) -> Mesh {
    let n = 48;
    let circle = |r: f64, z: f64| -> Vec<Vec3> {
        (0..=n)
            .map(|k| {
                let a = std::f64::consts::TAU * f64::from(k % n) / f64::from(n);
                v(r * a.det_cos(), r * a.det_sin(), z)
            })
            .collect()
    };
    // (the second loop of each drawn backwards)
    let rings = at.map(|(r, z)| circle(r, z));
    let mut mesh = Mesh {
        edges: rings
            .iter()
            .map(|r| r.iter().rev().copied().collect())
            .collect(),
        ..Default::default()
    };
    mesh.edges[0].reverse();
    mesh.edge_faces = vec![vec![0, 2], vec![0, 1], vec![1, 2]];
    for (f, (a, b)) in [(0, 1), (1, 2), (2, 0)].into_iter().enumerate() {
        for k in 0..n as usize {
            let first = mesh.positions.len() as u32;
            mesh.positions
                .extend([rings[a][k], rings[a][k + 1], rings[b][k + 1], rings[b][k]]);
            mesh.push_triangle([first, first + 1, first + 2], f as u32);
            mesh.push_triangle([first, first + 2, first + 3], f as u32);
        }
    }
    mesh
}

/// A fillet round a tube of 40 with a deep root under it (s 6 a 3): it turns so little from its
/// face onto the root that the bead is drawn with no line there, a seam to the mesh. With the root
/// left out the face still runs once round between its toes: it was laid out flat from over it, as
/// wide as the whole ring, with its ripples straight across the tube.
#[test]
fn a_ring_over_a_deep_root_runs_round_between_its_toes() {
    let mut mesh = ring([(23., -3.), (26., 0.), (20., 6.)]);
    mesh.seams = vec![true; 3];
    let root = |p: &Vec3| p.x.det_hypot(p.y) + p.z < 25.;
    let found = strips_without(&mesh, |points| points.iter().all(root));
    let widths: Vec<(u32, f64)> = found.widths.iter().map(|(f, w)| (*f, *w)).collect();
    assert!(
        matches!(widths[..], [(1, w)] if (w - 8.485).abs() < 0.05),
        "{widths:?}"
    );
    let round = std::f64::consts::TAU * 23.;
    let all = places(&mesh, &found, 1);
    let far = all.iter().fold(0f64, |far, (_, s, _)| far.max(*s));
    assert!((far - round).abs() < 0.05 * round, "{far} of {round}");
}

/// A surfacing layer's rows, 5 apart and 40 long, the first and last cut in half by its rim: one
/// way along, one width, each row's middle at its crown.
#[test]
fn rows_side_by_side_have_one_way_and_one_width() {
    let mut mesh = Mesh::default();
    let height = |y: f64| {
        let off = y - 5. * (y / 5.).round();
        -0.1 * off * off
    };
    for (f, w) in [0, 2, 6, 8].windows(2).enumerate() {
        for k in w[0]..w[1] {
            let [y0, y1] = [k, k + 1].map(|k| 1.25 * f64::from(k));
            let first = mesh.positions.len() as u32;
            let at = [(0., y0), (40., y0), (40., y1), (0., y1)];
            mesh.positions.extend(at.map(|(x, y)| v(x, y, height(y))));
            mesh.push_triangle([first, first + 1, first + 2], f as u32);
            mesh.push_triangle([first, first + 2, first + 3], f as u32);
        }
    }
    for (f, y) in [(0, 2.5), (1, 7.5)] {
        let z = height(y);
        mesh.edges.push(vec![v(0., y, z), v(40., y, z)]);
        mesh.edge_faces.push(vec![f, f + 1]);
    }
    let found = rows(&mesh).unwrap();
    for f in 0..3 {
        assert!((found.widths[&f] - 5.).abs() < 1e-9);
        for (p, s, x) in places(&mesh, &found, f) {
            let want = (p.y - 5. * f64::from(f)) / 2.5;
            let off = (s - p.x).abs().max((x - want).abs());
            assert!(off < 1e-4, "{p:?} at {s}, {x}");
        }
    }
    // a smooth layer 60 long and 20 wide: one way, along its long edges
    let flat = quads(
        &[
            v(0., 0., 3.),
            v(20., 0., 3.),
            v(20., 60., 3.),
            v(0., 60., 3.),
        ],
        &[&[0, 1, 2, 3]],
    );
    let found = rows(&flat).unwrap();
    assert!((found.widths[&0] - 20.).abs() < 1e-9);
    for (p, s, x) in places(&flat, &found, 0) {
        assert!((s - p.y).abs() < 1e-4, "{p:?} at {s}");
        assert!((x.abs() - 1.).abs() < 1e-4, "{p:?} at {x}");
    }
}

#[test]
fn a_ring_s_places_go_once_round_and_do_not_jump_inside_a_triangle() {
    let n = 48;
    // a fillet round a tube of 40
    let mesh = ring([(20., 0.), (26., 0.), (20., 6.)]);
    let found = strips(&mesh);
    assert_eq!(found.widths.len(), 3);
    let round = std::f64::consts::TAU * 23.;
    let mut far = 0f64;
    for (at, f) in found.corners.iter().zip(&mesh.tri_face) {
        let s = at.unwrap().map(|c| f64::from(c[0]));
        let spread =
            s.iter().copied().fold(0., f64::max) - s.iter().copied().fold(f64::MAX, f64::min);
        assert!(
            spread < 2. * round / f64::from(n),
            "a triangle spans {spread} of {round}"
        );
        if *f == 1 {
            far = s.iter().copied().fold(far, f64::max);
        }
    }
    assert!((far - round).abs() < 0.05 * round, "{far} of {round}");
}

/// `mesh` with each triangle's corners in the normal its face has.
fn lit(mut mesh: Mesh, normal: impl Fn(u32) -> Vec3) -> Mesh {
    mesh.normals = vec![Vec3::Z; mesh.positions.len()];
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        for v in t {
            mesh.normals[*v as usize] = normal(*f);
        }
    }
    mesh
}

#[test]
fn a_crown_and_its_blended_toes_are_one_face_across() {
    // a cap 60 long: a blend 2 wide, the crown 6, a blend 2, all in one normal; 3 is under it
    let across = [0., 2., 8., 10.];
    let c: Vec<Vec3> = across
        .iter()
        .flat_map(|y| [v(0., *y, 0.), v(60., *y, 0.)])
        .collect();
    let mesh = quads(
        &c,
        &[&[0, 1, 3, 2], &[2, 3, 5, 4], &[4, 5, 7, 6], &[0, 6, 7, 1]],
    );
    let mesh = lit(mesh, |f| if f == 3 { v(0., 0., -1.) } else { Vec3::Z });
    let found = strips(&mesh);
    for f in 0..3 {
        assert!((found.widths[&f] - 10.).abs() < 1e-6, "{:?}", found.widths);
    }
    let all: Vec<_> = (0..3).flat_map(|f| places(&mesh, &found, f)).collect();
    let up = all.iter().find(|(p, ..)| p.y == 0.).unwrap().2 < 0.;
    let forward = all.iter().find(|(p, ..)| p.x == 0.).unwrap().1 < 1.;
    for (p, s, x) in all {
        let want = (p.y - 5.) / 5.;
        assert!(
            (x - if up { want } else { -want }).abs() < 1e-5,
            "{p:?} at {x}"
        );
        assert!(
            (s - if forward { p.x } else { 60. - p.x }).abs() < 1e-2,
            "{p:?} at {s}"
        );
    }
    // the same faces with sharp edges between them each have their own
    let sharp = strips(&lit(mesh, |f| v(0., f64::from(f) - 1., 0.1)));
    assert!((sharp.widths[&1] - 6.).abs() < 1e-6 && (sharp.widths[&0] - 2.).abs() < 1e-6);
}

#[test]
fn a_blended_cap_round_a_ring_keeps_its_places_over_the_smooth_edges() {
    let n = 48usize;
    // each circle starts somewhere else and every other one goes round the other way
    let circle = |r: f64, from: usize, back: bool| -> Vec<Vec3> {
        (0..=n)
            .map(|k| {
                let k = if back { from + n - k } else { from + k };
                let a = std::f64::consts::TAU * (k % n) as f64 / n as f64;
                v(r * a.det_cos(), r * a.det_sin(), 0.)
            })
            .collect()
    };
    let radii = [20., 22., 28., 30.];
    let mut mesh = Mesh {
        edges: radii
            .iter()
            .enumerate()
            .map(|(i, r)| circle(*r, 5 * i, i % 2 == 1))
            .collect(),
        edge_faces: vec![vec![0], vec![0, 1], vec![1, 2], vec![2]],
        ..Mesh::default()
    };
    let at = |r: f64, k: usize| circle(r, 0, false)[k];
    for f in 0..3 {
        for k in 0..n {
            let first = mesh.positions.len() as u32;
            let (low, high) = (radii[f], radii[f + 1]);
            mesh.positions
                .extend([at(low, k), at(low, k + 1), at(high, k + 1), at(high, k)]);
            mesh.push_triangle([first, first + 1, first + 2], f as u32);
            mesh.push_triangle([first, first + 2, first + 3], f as u32);
        }
    }
    let mesh = lit(mesh, |_| Vec3::Z);
    let found = strips(&mesh);
    assert!(
        found.widths.values().all(|w| (w - 10.).abs() < 0.1),
        "{:?}",
        found.widths
    );
    // a point on a smooth edge has the same place from both its faces, but for the loop's start,
    // where the count begins again
    let places: Vec<Vec<_>> = (0..3).map(|f| places(&mesh, &found, f)).collect();
    let round = places.iter().flatten().map(|p| p.1).fold(0., f64::max);
    let mut checked = 0;
    for (f, g) in [(0, 1), (1, 2)] {
        for (p, s, x) in &places[f] {
            for (_, t, y) in places[g].iter().filter(|(q, ..)| q.dist(*p) < 1e-9) {
                let apart = (s - t).abs();
                assert!(
                    apart < 1.5 || (apart - round).abs() < 4.,
                    "{p:?}: {s} and {t}"
                );
                assert!((x - y).abs() < 1e-3, "{p:?}: {x} and {y} across");
                checked += 1;
            }
        }
    }
    assert!(checked > 100);
}

#[test]
fn a_mesh_with_no_edges_has_no_strips() {
    let mut mesh = bar(50.);
    mesh.edges.clear();
    mesh.edge_faces.clear();
    let found = strips(&mesh);
    assert!(found.widths.is_empty() && found.corners.iter().all(Option::is_none));
}

/// A seam's end and the next length of it are bodies of their own: placed along the seam's path,
/// both count on from one start and share its middle and its width.
#[test]
fn pieces_of_a_sweep_count_on_along_its_path() {
    let flat = |from: f64, to: f64| {
        let corners = [
            v(from, -2., 0.),
            v(to, -2., 0.),
            v(to, 2., 0.),
            v(from, 2., 0.),
        ];
        quads(&corners, &[&[0, 1, 2, 3]])
    };
    let course = Course {
        path: vec![v(0., 0., 0.), v(10., 0., 0.), v(10., 20., 0.)],
        up: v(0., 0., 1.),
        half: 2.,
    };
    let at = |mesh: &Mesh, p: Vec3| {
        let all = places(mesh, &along(mesh, &course), 0);
        all.into_iter()
            .find(|(q, ..)| q.dist(p) < 1e-9)
            .map(|(_, s, x)| (s, x))
            .unwrap()
    };
    let (end, next) = (flat(-2., 0.), flat(0., 5.));
    // the end lies before the path's start, 8 being the room left there
    assert_eq!(at(&end, v(-2., 2., 0.)), (6., -1.));
    assert_eq!(at(&end, v(0., 2., 0.)), at(&next, v(0., 2., 0.)));
    assert_eq!(at(&next, v(5., -2., 0.)), (13., 1.));
    assert_eq!(along(&next, &course).widths[&0], 4.);
    // no path, no places
    let none = Course {
        path: vec![v(0., 0., 0.)],
        ..course.clone()
    };
    assert!(along(&next, &none).corners.is_empty());
}

/// A tack's dome has no long sides: its curved face is laid out along its longest extent.
#[test]
fn a_dome_is_laid_out_from_over_its_middle() {
    // a ridge: a low vault 12 long and 6 wide, its four faces one
    let mut dome = quads(
        &[
            v(0., 0., 0.),
            v(12., 0., 0.),
            v(12., 6., 0.),
            v(0., 6., 0.),
            v(4., 3., 2.),
            v(8., 3., 2.),
        ],
        &[
            &[0, 1, 5, 4],
            &[1, 2, 5],
            &[2, 3, 4, 5],
            &[3, 0, 4],
            &[0, 3, 2, 1],
        ],
    );
    for f in &mut dome.tri_face {
        *f = u32::from(*f == 4);
    }
    dome.edges.clear();
    dome.edge_faces.clear();
    let found = strips(&dome);
    assert_eq!(
        found.widths.keys().copied().collect::<Vec<_>>(),
        [0],
        "the flat bottom has none"
    );
    assert!((found.widths[&0] - 6.).abs() < 1e-6, "{:?}", found.widths);
    assert!(
        found.length.is_some_and(|l| (l - 12.).abs() < 1e-6),
        "{:?}",
        found.length
    );
    let at = places(&dome, &found, 0);
    let (lo, hi) = at.iter().fold((f64::INFINITY, 0_f64), |(lo, hi), p| {
        (lo.min(p.1), hi.max(p.1))
    });
    assert!(lo.abs() < 1e-5 && (hi - 12.).abs() < 1e-5, "{lo} {hi}");
    for (p, _, across) in at.iter().filter(|(p, ..)| p.z > 1.) {
        assert!(
            across.abs() < 1e-5,
            "the ridge is the middle: {p:?} {across}"
        );
    }
}

/// The crown of a bead built in pieces, each shorter than it is wide and cut in two along the
/// middle: laid out as one face, from one end to the other, not each piece across itself.
#[test]
fn a_crown_built_in_short_pieces_is_one_run() {
    let (pieces, step) = (20usize, 2.);
    let mut corners = Vec::new();
    for k in 0..=pieces {
        for y in [0., 4., 8.] {
            corners.push(v(step * k as f64, y, 0.));
        }
    }
    let faces: Vec<[usize; 4]> = (0..pieces)
        .flat_map(|k| [0, 1].map(|y| 3 * k + y))
        .map(|a| [a, a + 3, a + 4, a + 1])
        .collect();
    let faces: Vec<&[usize]> = faces.iter().map(<[usize; 4]>::as_slice).collect();
    let mesh = lit(quads(&corners, &faces), |_| Vec3::Z);
    let found = strips(&mesh);
    assert_eq!(found.widths.len(), 2 * pieces);
    assert!(found.widths.values().all(|w| (w - 8.).abs() < 1e-6));
    let all: Vec<_> = (0..2 * pieces as u32)
        .flat_map(|f| places(&mesh, &found, f))
        .collect();
    let forward = all.iter().find(|(p, ..)| p.x == 0.).unwrap().1 < 1.;
    let up = all.iter().find(|(p, ..)| p.y == 0.).unwrap().2 < 0.;
    let long = step * pieces as f64;
    for (p, s, x) in all {
        let want = if forward { p.x } else { long - p.x };
        assert!((s - want).abs() < 1e-3, "{p:?} at {s}");
        let want = (p.y - 4.) / 4.;
        let want = if up { want } else { -want };
        assert!((x - want).abs() < 1e-5, "{p:?} at {x} across");
    }
}

/// A fillet round a post of 40 with corners rounded at 6, a piece for each side and corner: once
/// round without a step, and the places of the two toes beside each other on each side.
#[test]
fn a_crown_round_a_rounded_post_has_no_steps_and_does_not_lean() {
    let n = 8usize;
    // the toe `out` from the post's skin, by its pieces: a side, a corner, a side, ...
    let toe = |out: f64, z: f64, piece: usize| -> Vec<Vec3> {
        let quarter = std::f64::consts::FRAC_PI_2;
        let at = |turn: f64, x: f64, y: f64| {
            let (sin, cos) = (turn.det_sin(), turn.det_cos());
            v(x * cos - y * sin, x * sin + y * cos, z)
        };
        let turn = quarter * (piece / 2) as f64;
        if piece.is_multiple_of(2) {
            vec![at(turn, 20. + out, -14.), at(turn, 20. + out, 14.)]
        } else {
            let arc = |k: usize| {
                let a = quarter * k as f64 / n as f64;
                let r = 6. + out;
                at(turn, 14. + r * a.det_cos(), 14. + r * a.det_sin())
            };
            (0..=n).map(arc).collect()
        }
    };
    let mut mesh = Mesh::default();
    for f in 0..8usize {
        let (low, high) = (toe(6., 0., f), toe(0., 6., f));
        for (a, b) in low.windows(2).zip(high.windows(2)) {
            let first = mesh.positions.len() as u32;
            mesh.positions.extend([a[0], a[1], b[1], b[0]]);
            mesh.push_triangle([first, first + 1, first + 2], f as u32);
            mesh.push_triangle([first, first + 2, first + 3], f as u32);
        }
        mesh.edges.extend([vec![low[0], high[0]], low, high]);
        let before = (f + 7) % 8;
        let own = f as u32;
        mesh.edge_faces
            .extend([vec![before as u32, own], vec![own], vec![own]]);
    }
    // out from the post and up, alike on both sides of a join
    mesh.normals = mesh
        .positions
        .iter()
        .map(|p| {
            let c = v(p.x.clamp(-14., 14.), p.y.clamp(-14., 14.), 0.);
            let out = v(p.x - c.x, p.y - c.y, 0.).normalized().unwrap();
            (out + Vec3::Z).normalized().unwrap()
        })
        .collect();
    let found = strips(&mesh);
    assert_eq!(found.widths.len(), 8);
    let round = 4. * 28. + std::f64::consts::TAU * 9.;
    let mut far = 0f64;
    for (at, f) in found.corners.iter().zip(&mesh.tri_face) {
        let s = at.unwrap().map(|c| f64::from(c[0]));
        let (lo, hi) = (s[0].min(s[1]).min(s[2]), s[0].max(s[1]).max(s[2]));
        let most = if f % 2 == 0 { 29. } else { 3. };
        assert!(hi - lo < most, "a triangle of piece {f} spans {}", hi - lo);
        far = far.max(hi);
    }
    // (a side the count starts in runs on past the whole way round)
    assert!(
        far > 0.95 * round && far < 1.05 * round + 29.,
        "{far} of {round}"
    );
    // straight across a side both toes have one place, but for a whole way round, and but for the
    // bend of the middle line where a corner's first straight piece begins: a toe 3 from it reads
    // that much farther on
    let bend = 3. * (std::f64::consts::FRAC_PI_2 / (2 * n) as f64).det_sin();
    for f in [0, 2, 4, 6] {
        let at = places(&mesh, &found, f);
        for (p, s, x) in &at {
            for (q, t, y) in &at {
                let beside = (p.x - q.x).abs() < 6.1 && (p.y - q.y).abs() < 6.1;
                if beside && x * y < 0. {
                    let apart = (s - t).abs();
                    assert!(
                        apart < bend + 1e-3 || (apart - round).abs() < 3.,
                        "{p:?} at {s}, {q:?} at {t}"
                    );
                }
            }
        }
    }
}

/// A tack is cut into other triangles at every zoom: its texture keeps its direction, also along X
/// and also where it is as long as wide.
#[test]
fn a_dome_keeps_its_direction_whatever_triangles_it_has() {
    let dome = |long: f64, wide: f64, turn: f64, n: usize| {
        let mut mesh = Mesh::default();
        let at = |k: usize| {
            // (uneven steps, as a mesher's are)
            let k = (k % n) as f64;
            let a = std::f64::consts::TAU * (k + 0.3 * (1.7 * k).det_sin()) / n as f64;
            let (x, y) = (long * a.det_cos(), wide * a.det_sin());
            let (sin, cos) = (turn.det_sin(), turn.det_cos());
            v(x * cos - y * sin, x * sin + y * cos, 0.)
        };
        for k in 0..n {
            let first = mesh.positions.len() as u32;
            mesh.positions.extend([v(0., 0., 2.), at(k), at(k + 1)]);
            mesh.push_triangle([first, first + 1, first + 2], 0);
        }
        mesh
    };
    // which way the places grow
    let way = |mesh: &Mesh| {
        let at = places(mesh, &strips(mesh), 0);
        let end = |a: &(Vec3, f64, f64), b: &(Vec3, f64, f64)| a.1.total_cmp(&b.1);
        let (lo, hi) = (
            at.iter().min_by(|a, b| end(a, b)),
            at.iter().max_by(|a, b| end(a, b)),
        );
        (hi.unwrap().0 - lo.unwrap().0).normalized().unwrap()
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    for (long, wide, turn) in [(8., 4., 0.), (8., 4., quarter), (8., 4., 0.8), (4., 4., 0.)] {
        let first = way(&dome(long, wide, turn, 48));
        for n in 40..72 {
            let now = way(&dome(long, wide, turn, n));
            assert!(
                now.dot(first) > 0.9,
                "{long} by {wide} turned {turn}, {n} triangles: {first:?} and {now:?}"
            );
        }
    }
}

/// How much farther along the places of `bar(60.)` are at its end than at its start, the bar
/// turned by `turn` and its edges cut into `pieces`.
fn along_turned_bar(turn: f64, pieces: u32) -> f64 {
    let (sin, cos) = (turn.det_sin(), turn.det_cos());
    let turned = |p: Vec3| {
        v(
            cos * p.x - sin * p.y + 13.7,
            sin * p.x + cos * p.y - 4.1,
            p.z + 2.3,
        )
    };
    let mut mesh = bar(60.);
    for p in &mut mesh.positions {
        *p = turned(*p);
    }
    for e in &mut mesh.edges {
        let (a, b) = (e[0], e[1]);
        *e = (0..=pieces)
            .map(|k| turned(a.lerp(b, f64::from(k) / f64::from(pieces))))
            .collect();
    }
    let crown = places(&mesh, &strips(&mesh), 4);
    let at = |x: f64| {
        let p = turned(v(x, 6., 0.));
        crown.iter().find(|(q, ..)| q.dist(p) < 1e-9).unwrap().1
    };
    at(60.) - at(0.)
}

/// So does a bead: its edges are cut into other pieces at every zoom, and of the two ways along it
/// always the same one is taken, however its lengths round.
#[test]
fn a_bar_keeps_its_direction_however_fine_its_edges_are() {
    let first = along_turned_bar(0.93, 1) > 0.;
    for pieces in 2..40 {
        assert_eq!(
            along_turned_bar(0.93, pieces) > 0.,
            first,
            "{pieces} pieces"
        );
    }
}

/// A bar is 60 long whichever way it lies: with rounding, the first two points of its middle line
/// lay a hair apart, and it ran on past its end any way that hair pointed.
#[test]
fn a_bar_s_places_are_its_length_whichever_way_it_lies() {
    for k in 0..=18 {
        let along = along_turned_bar(f64::from(5 * k).to_radians(), 1).abs();
        assert!((along - 60.).abs() < 1e-3, "{along} at {} degrees", 5 * k);
    }
}

/// Two sides of a bead one wide but for rounding, bent 45 degrees between them: 8, and 8.002 in
/// its middle. One width, and one place each side of the edge they share: a texture that repeats
/// by the width does not step there.
#[test]
fn faces_one_wide_but_for_rounding_have_one_width() {
    let c = [
        v(0., 0., 0.),
        v(60., 0., 0.),
        v(60., 8., 0.),
        v(0., 8., 0.),
        v(90., 0., -30.),
        v(90., 8.004, -30.),
    ];
    let mesh = quads(&c, &[&[0, 1, 2, 3], &[1, 4, 5, 2]]);
    let found = strips(&mesh);
    assert_eq!(found.widths[&0], found.widths[&1]);
    for p in [c[1], c[2]] {
        let at = |f: u32| {
            let all = places(&mesh, &found, f);
            all.iter().find(|(q, ..)| q.dist(p) < 1e-9).unwrap().1
        };
        assert!((at(0) - at(1)).abs() < 1e-3, "{} and {}", at(0), at(1));
    }
}

/// A crown that ends in a point, as each of three beads that meet in a corner does: its places go
/// on past its sides to the point, 4 beyond them.
#[test]
fn a_pointed_end_reads_on_past_the_sides() {
    let c = [
        v(0., 0., 0.),
        v(40., 0., 0.),
        v(44., 4., 0.),
        v(40., 8., 0.),
        v(0., 8., 0.),
    ];
    let mesh = quads(&c, &[&[0, 1, 2, 3, 4]]);
    let face = places(&mesh, &strips(&mesh), 0);
    let at = |x: f64| face.iter().find(|(p, ..)| p.x == x).unwrap().1;
    assert!(((at(44.) - at(0.)).abs() - 44.).abs() < 1e-3, "{face:?}");
    assert!(((at(40.) - at(0.)).abs() - 40.).abs() < 1e-3, "{face:?}");
}

/// A flat square frame, 40 inside and 52 outside, with a wall down from each outer side: a side of
/// its middle line is 46 long, and each wall takes that count, one after the other.
#[test]
fn the_sides_of_a_square_ring_are_counted_at_their_length() {
    let ring = |h: f64, z: f64| [v(-h, -h, z), v(h, -h, z), v(h, h, z), v(-h, h, z)];
    let corners = [ring(20., 0.), ring(26., 0.), ring(26., -6.)].concat();
    let mut faces: Vec<[usize; 4]> = Vec::new();
    for low in [0, 4] {
        for k in 0..4 {
            let on = (k + 1) % 4;
            faces.push([low + k, low + on, low + 4 + on, low + 4 + k]);
        }
    }
    let faces: Vec<&[usize]> = faces.iter().map(<[usize; 4]>::as_slice).collect();
    let mut mesh = quads(&corners, &faces);
    // the four pieces of the frame are one face
    for f in mesh
        .tri_face
        .iter_mut()
        .chain(mesh.edge_faces.iter_mut().flatten())
    {
        if *f < 4 {
            *f = 0;
        }
    }
    let found = strips(&mesh);
    for f in 4..8 {
        let top: Vec<f64> = places(&mesh, &found, f)
            .iter()
            .filter(|(p, ..)| p.z == 0.)
            .map(|a| a.1)
            .collect();
        let low = top.iter().copied().fold(f64::INFINITY, f64::min);
        let high = top.iter().copied().fold(0., f64::max);
        assert!((high - low - 46.).abs() < 1e-3, "wall {f}: {top:?}");
    }
}

/// A slot filled round a tab that ends below its top: the walls run round it, its top face is laid
/// out along the slot and not across it.
#[test]
fn a_filled_slot_s_top_runs_along_the_slot() {
    let ring = |x: f64, y: f64, z: f64| [v(-x, -y, z), v(x, -y, z), v(x, y, z), v(-x, y, z)];
    // the outline below and the tab's there, the outline on top, the tab's top
    let rings = [
        ring(20.3, 3.3, 0.),
        ring(20., 3., 0.),
        ring(20.3, 3.3, 6.),
        ring(20., 3., 4.),
    ];
    let corners = rings.concat();
    let mut faces: Vec<[usize; 4]> = Vec::new();
    for (low, high) in [(0, 4), (0, 8), (4, 12)] {
        for k in 0..4 {
            let on = (k + 1) % 4;
            faces.push([low + k, low + on, high + on, high + k]);
        }
    }
    faces.extend([[8, 9, 10, 11], [12, 13, 14, 15]]);
    let faces: Vec<&[usize]> = faces.iter().map(<[usize; 4]>::as_slice).collect();
    let mut mesh = quads(&corners, &faces);
    // the four pieces of the bottom are one face, with the tab's hole in it
    for f in mesh
        .tri_face
        .iter_mut()
        .chain(mesh.edge_faces.iter_mut().flatten())
    {
        if *f < 4 {
            *f = 0;
        }
    }
    let found = strips(&mesh);
    assert!((found.widths[&12] - 6.6).abs() < 1e-6, "{:?}", found.widths);
    let top = places(&mesh, &found, 12);
    for (p, s, x) in &top {
        for (q, t, y) in &top {
            assert!(
                ((s - t).abs() - (p.x - q.x).abs()).abs() < 1e-3,
                "{p:?} at {s}, {q:?} at {t}"
            );
            assert_eq!(p.y == q.y, (x - y).abs() < 1e-6, "{p:?} {x}, {q:?} {y}");
        }
    }
}

/// The corners of a section at x = 0 and at x = `long`, as a prism: its two ends, then its sides.
fn prism(section: &[(f64, f64)], long: f64) -> Mesh {
    let n = section.len();
    let at = |x: f64| section.iter().map(move |(y, z)| v(x, *y, *z));
    let corners: Vec<Vec3> = at(0.).chain(at(long)).collect();
    let mut faces: Vec<Vec<usize>> = vec![(0..n).collect(), (n..2 * n).collect()];
    faces.extend((0..n).map(|k| vec![k, (k + 1) % n, (k + 1) % n + n, k + n]));
    let faces: Vec<&[usize]> = faces.iter().map(Vec::as_slice).collect();
    quads(&corners, &faces)
}

/// Three fillets of legs 6 that meet in an inside corner, 70, 50 and 60 long: each one's face runs
/// along its own, whatever way the L-shaped walls under them were taken.
#[test]
fn three_beads_in_a_corner_each_run_along_their_own() {
    let c = [
        v(0., 0., 0.),
        v(70., 0., 0.),
        v(70., 6., 0.),
        v(70., 0., 6.),
        v(0., 50., 0.),
        v(6., 50., 0.),
        v(0., 50., 6.),
        v(0., 0., 60.),
        v(6., 0., 60.),
        v(0., 6., 60.),
        v(6., 6., 0.),
        v(6., 0., 6.),
        v(0., 6., 6.),
        v(3., 3., 3.),
    ];
    let faces: [&[usize]; 9] = [
        &[2, 3, 11, 13, 10],
        &[6, 5, 10, 13, 12],
        &[8, 9, 12, 13, 11],
        &[0, 1, 2, 10, 5, 4],
        &[0, 7, 8, 11, 3, 1],
        &[0, 4, 6, 12, 9, 7],
        &[1, 3, 2],
        &[4, 5, 6],
        &[7, 9, 8],
    ];
    let normals = [
        v(0., 1., 1.),
        v(1., 0., 1.),
        v(1., 1., 0.),
        v(0., 0., -1.),
        v(0., -1., 0.),
        v(-1., 0., 0.),
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
    ];
    let found = strips(&lit(quads(&c, &faces), |f| normals[f as usize]));
    for f in 0..3 {
        let width = found.widths[&f];
        assert!((width - 72f64.sqrt()).abs() < 1e-3, "face {f}: {width}");
    }
}

/// A pass's face runs smoothly into the round of the pass that the ones beside it hide, whose far
/// side lies close to its own: it is as wide as it is, not as that gap.
#[test]
fn a_face_that_goes_on_round_under_itself_keeps_its_own_width() {
    let mesh = prism(
        &[(10., 0.), (0., 0.), (-2., -2.), (5., -4.), (11., -3.)],
        80.,
    );
    let mesh = lit(mesh, |f| match f {
        0 => v(-1., 0., 0.),
        1 => Vec3::X,
        6 => Vec3::Y,
        _ => Vec3::Z,
    });
    let found = strips(&mesh);
    assert!((found.widths[&2] - 10.).abs() < 1e-6, "{:?}", found.widths);
}

#[test]
fn faces_end_to_end_have_one_width() {
    let c = [
        v(0., 0., 0.),
        v(0., -6., 0.),
        v(0., 0., 6.),
        v(60., 0., 0.),
        v(66., -6., 0.),
        v(60., 0., 6.),
        v(60., 40., 0.),
        v(72., 40., 0.),
        v(60., 40., 12.),
    ];
    let faces: [&[usize]; 8] = [
        &[0, 2, 1],
        &[6, 7, 8],
        &[0, 1, 4, 3],
        &[0, 3, 5, 2],
        &[1, 4, 5, 2],
        &[3, 4, 7, 6],
        &[3, 6, 8, 5],
        &[4, 7, 8, 5],
    ];
    let widths = strips(&quads(&c, &faces)).widths;
    assert!((widths[&4] - widths[&7]).abs() < 1e-9, "{widths:?}");
    assert!((9.0..12.0).contains(&widths[&4]), "{widths:?}");
}

#[test]
fn an_l_shaped_top_runs_along_both_its_legs() {
    let l = [
        (0., 0.),
        (50., 0.),
        (50., 14.),
        (14., 14.),
        (14., 45.),
        (0., 45.),
    ];
    let mut mesh = prism(&l, 8.);
    // (laid flat: the prism's end is the slot's top)
    for p in mesh
        .positions
        .iter_mut()
        .chain(mesh.edges.iter_mut().flatten())
    {
        *p = v(p.y, p.z, p.x);
    }
    let top = places(&mesh, &strips(&mesh), 1);
    let at = |x: f64, y: f64| top.iter().find(|(p, ..)| p.x == x && p.y == y).unwrap().1;
    assert!((at(0., 45.) - at(14., 45.)).abs() < 1., "{top:?}");
    assert!((at(14., 45.) - at(14., 14.)).abs() > 25., "{top:?}");
}

#[test]
fn an_end_wider_than_the_edge_it_goes_on_from_is_not_cut_off_at_its_sides() {
    let section = [
        (-3., 0.),
        (3., 0.),
        (6., -3.),
        (2.5, -6.),
        (-2.5, -6.),
        (-6., -3.),
    ];
    let mesh = prism(&section, 60.);
    let found = strips(&mesh);
    for (p, _, x) in places(&mesh, &found, 0) {
        let mm = x.abs() * found.widths[&0] / 2.;
        assert!((mm - p.y.abs()).abs() < 1e-5, "{p:?} at {mm}");
    }
}

#[test]
fn an_end_that_stands_out_a_little_keeps_the_width_of_the_face_it_goes_on_from() {
    // as a fillet with a throat 4, 6 with its penetration: 8 from toe to toe, 8.6 at its widest
    let section = [
        (-4., 0.),
        (4., 0.),
        (4.3, -1.7),
        (2., -6.),
        (-2., -6.),
        (-4.3, -1.7),
    ];
    let mesh = prism(&section, 100.);
    // (the ends are 0 and 1, the face 2, the root's sides the others)
    let found = without(&mesh, &(3..8).collect());
    assert_eq!(found.widths.len(), 3);
    assert!(
        found.widths.values().all(|w| (w - 8.).abs() < 1e-9),
        "{:?}",
        found.widths
    );
    for (p, _, x) in places(&mesh, &found, 0) {
        let want = (p.y.abs() / 4.).min(1.);
        assert!((x.abs() - want).abs() < 1e-5, "{p:?} at {x}");
    }
}

#[test]
fn a_line_goes_on_past_its_end_only_where_nothing_of_it_is_nearer() {
    // round a flange: its two ends point at each other's side
    let line = Rail::new(vec![
        v(10., 0., 0.),
        v(40., 0., 0.),
        v(40., -10., 0.),
        v(-40., -10., 0.),
        v(-40., 0., 0.),
        v(-10., 0., 0.),
    ]);
    assert!((line.foot(v(-30., 0., 0.), true).0 - 140.).abs() < 1e-9);
    assert!((line.foot(v(5., 1., 0.), true).0 + 5.).abs() < 1e-9);
}

#[test]
fn a_corner_of_a_side_is_read_where_its_triangle_lies() {
    // round an outside corner: the inner side turns at 0, the outer goes round it 8 off
    let mut outer = vec![v(-20., -8., 0.)];
    outer.extend((0..=8).map(|k| {
        let a = std::f64::consts::PI * f64::from(k) / 16.;
        v(8. * a.det_sin(), -8. * a.det_cos(), 0.)
    }));
    outer.push(v(8., 20., 0.));
    let inner = vec![v(-20., 0., 0.), v(0., 0., 0.), v(0., 20., 0.)];
    let strip = Strip::new(inner, outer, false, false).unwrap();
    for near in [
        [v(0., 0., 0.), v(-20., 0., 0.), v(0., -2., 0.)],
        [v(0., 0., 0.), v(0., 20., 0.), v(2., 0., 0.)],
    ] {
        let [corner, _, beside] = strip.within(near, near.map(|p| strip.raw(p)));
        assert!((corner[0] - beside[0]).abs() < 0.2, "{corner:?} {beside:?}");
    }
}

#[test]
fn places_grow_as_on_the_edge_beside_but_never_far_faster() {
    assert_eq!(
        [1.2, -0.8, 9.2, -40., 0.1].map(pace),
        [1.2, -0.8, 1., -1., 1.]
    );
}
