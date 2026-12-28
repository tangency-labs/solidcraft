//! Tests of telling a mesh's separate parts and their hollows apart ([`super`]).

use solidcore_kernel::kernel::CancelToken;
use solidcore_kernel::math::det::sin_cos;

use super::super::faceted::WINDING_COUNTS;
use super::*;

/// The box from `lo` to `hi`, wound outward, or into it (a hollow) when `hollow`, added to
/// `mesh` with every facet's corners written on their own, as an STL file has them.
fn add_box(mesh: &mut TriMesh, lo: [f64; 3], hi: [f64; 3], hollow: bool) {
    let corner = |i: usize| {
        let of = |axis: usize| {
            if (i >> axis) & 1 == 0 {
                lo[axis]
            } else {
                hi[axis]
            }
        };
        Vec3::new(of(0), of(1), of(2))
    };
    let sides = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    for [a, b, c, d] in sides {
        for [a, b, c] in [[a, b, c], [a, c, d]] {
            let [b, c] = if hollow { [c, b] } else { [b, c] };
            let n = mesh.positions.len() as u32;
            mesh.positions.extend([a, b, c].map(corner));
            mesh.triangles.push([n, n + 1, n + 2]);
        }
    }
}

/// A mesh of boxes, each `(lowest corner, highest corner, whether it is a hollow)`.
fn boxes(of: &[([f64; 3], [f64; 3], bool)]) -> TriMesh {
    let mut mesh = TriMesh::default();
    for &(lo, hi, hollow) in of {
        add_box(&mut mesh, lo, hi, hollow);
    }
    mesh
}

/// `mesh` with one facet's corner off the one it shares by a billionth of a millimetre, as a file may
/// round it: the facets no longer meet to the last digit, and only near corners join them.
fn rounded_apart(mesh: &TriMesh) -> TriMesh {
    let mut mesh = mesh.clone();
    mesh.positions[mesh.triangles[0][0] as usize].x += 1e-9;
    mesh
}

fn parts_of(mesh: &TriMesh) -> std::result::Result<Vec<MeshPart>, ReconstructionError> {
    separate_parts(&Kernel::default(), &mesh.positions, &mesh.triangles)
}

/// The volume each shell of each part encloses, negative for a hollow.
fn volumes(parts: &[MeshPart]) -> Vec<Vec<f64>> {
    let of = |part: &MeshPart, triangles: &Vec<[u32; 3]>| {
        let mesh = TriMesh {
            positions: part.positions.clone(),
            triangles: triangles.clone(),
        };
        let all: Vec<usize> = (0..triangles.len()).collect();
        volume(&mesh, &all).round()
    };
    parts
        .iter()
        .map(|part| part.shells.iter().map(|s| of(part, s)).collect())
        .collect()
}

/// Parts are told apart by the sides their facets share: also where they stand in one line, touch
/// along a whole edge (four facets on it), touch at a corner, or pass through each other. They
/// come in the file's order, each over its own eight corners.
#[test]
fn parts_apart_touching_and_crossing_are_each_one_part_in_file_order() {
    let mesh = boxes(&[
        ([0., 0., 0.], [10., 10., 10.], false),
        // along the first one's edge at x = 10, y = 10
        ([10., 10., 0.], [30., 20., 10.], false),
        // at the second one's corner (30, 20, 10)
        ([30., 20., 10.], [31., 21., 11.], false),
        // through the first one's wall
        ([-5., 2., 2.], [5., 4., 4.], false),
        ([200., 0., 0.], [203., 1., 1.], false),
    ]);
    let parts = parts_of(&mesh).unwrap();
    assert_eq!(
        volumes(&parts),
        [vec![1000.], vec![2000.], vec![1.], vec![40.], vec![3.]]
    );
    assert!(parts.iter().all(|part| part.positions.len() == 8));
}

/// #38132 review: a kilometre out, a few digits of text may move a corner by 9 mm, so boxes of 10 mm
/// counted as walls folded flat, and two that share a wall were taken for one body.
#[test]
fn parts_far_from_the_origin_that_share_a_wall() {
    for far in [0., 1e6] {
        let ten = |x: f64| ([far + x, 0., 0.], [far + x + 10., 10., 10.], false);
        let mesh = boxes(&[ten(0.), ten(10.)]);
        let parts = parts_of(&mesh).unwrap();
        assert_eq!(volumes(&parts), vec![vec![1000.]; 2], "{far} mm out");
    }
}

/// (#36008) Parts that share a whole face, with the same corners and the same diagonal or not, are parts
/// of their own: two in a row, three, four round one edge, and a small one beside one with a hollow. Each side of a
/// shared face has four facets, which says nothing of which belong together; where the material lies does.
/// It holds for a mesh written inside out, one turned in space, and one with a corner rounded apart.
#[test]
fn parts_that_share_a_whole_face_are_told_apart() {
    let ten = |x: f64, y: f64| ([x, y, 0.], [x + 10., y + 10., 10.], false);
    let row = |n: usize| boxes(&[ten(0., 0.), ten(10., 0.), ten(20., 0.)][..n]);
    let round = boxes(&[ten(0., 0.), ten(10., 0.), ten(0., 10.), ten(10., 10.)]);
    let hollow = boxes(&[
        ten(0., 0.),
        ([2., 2., 2.], [8., 8., 8.], true),
        ten(10., 0.),
    ]);
    // the second box's half of the shared face, split along the other diagonal
    let mut crossed = row(2);
    let corners: Vec<u32> = (0..crossed.positions.len() as u32)
        .filter(|&i| i >= 36 && crossed.positions[i as usize].x == 10.)
        .collect();
    let on_face = |t: &[u32; 3]| t.iter().all(|i| corners.contains(i));
    let halves: Vec<usize> = (0..crossed.triangles.len())
        .filter(|&i| on_face(&crossed.triangles[i]))
        .collect();
    let &[one, other] = &halves[..] else {
        panic!("{halves:?}")
    };
    // quad a b c d in halves a b c and a c d, now a b d and b c d
    let ([a, b, c], [_, _, d]) = (crossed.triangles[one], crossed.triangles[other]);
    (crossed.triangles[one], crossed.triangles[other]) = ([a, b, d], [b, c, d]);
    let thousand = |n: usize| vec![vec![1000.]; n];
    for (name, mesh, expected) in [
        ("two", row(2), thousand(2)),
        ("three", row(3), thousand(3)),
        ("four round an edge", round, thousand(4)),
        ("two diagonals", crossed, thousand(2)),
        ("a hollow", hollow, vec![vec![1000., -216.], vec![1000.]]),
    ] {
        assert_eq!(volumes(&parts_of(&mesh).unwrap()), expected, "{name}");
        let mut inside_out = mesh.clone();
        for t in &mut inside_out.triangles {
            t.swap(1, 2);
        }
        let parts = parts_of(&inside_out).unwrap();
        assert_eq!(volumes(&parts), expected, "{name}, inside out");
        // turned by the 3-4-5 triangle about z and then about x
        let mut turned = mesh.clone();
        for p in &mut turned.positions {
            let q = Vec3::new(0.6 * p.x - 0.8 * p.y, 0.8 * p.x + 0.6 * p.y, p.z);
            *p = Vec3::new(q.x, 0.6 * q.y - 0.8 * q.z, 0.8 * q.y + 0.6 * q.z);
        }
        assert_eq!(
            volumes(&parts_of(&turned).unwrap()),
            expected,
            "{name}, turned"
        );
        let parts = parts_of(&rounded_apart(&mesh)).unwrap();
        assert_eq!(volumes(&parts), expected, "{name}, rounded apart");
    }
}

/// #38132 review: two blocks with one whole wall in common, its halves split along different diagonals,
/// turned freely, from 4 to 400 mm, written outward and inside out, are two parts also where the file
/// rounded the corners, to single precision or to six digits. The rounding turns the halves of the wall
/// by more than the last digit, and which lay behind the other was then left to chance: a side read the
/// wrong way made one part of both.
#[test]
fn turned_parts_that_share_a_wall_are_told_apart_with_rounded_corners() {
    let mut mesh = boxes(&[
        ([0., 0., 0.], [1., 1., 1.], false),
        ([1., 0., 0.], [1.7, 1., 1.], false),
    ]);
    // the second block's half of the wall: its first two facets on x = 1
    let wall: Vec<usize> = (12..24)
        .filter(|&i| {
            mesh.triangles[i]
                .iter()
                .all(|&c| mesh.positions[c as usize].x == 1.)
        })
        .collect();
    let ([a, b, c], [_, _, d]) = (mesh.triangles[wall[0]], mesh.triangles[wall[1]]);
    (mesh.triangles[wall[0]], mesh.triangles[wall[1]]) = ([a, b, d], [b, c, d]);
    let single = |c: f64| f64::from(c as f32);
    let digits = |c: f64| format!("{c:.5e}").parse::<f64>().unwrap();
    let roundings: [(&str, &dyn Fn(f64) -> f64); 2] =
        [("single", &single), ("six digits", &digits)];
    for turn in 0..12 {
        // slanted axes and turns with no whole numbers in them
        let k = f64::from(turn);
        let (s1, c1) = sin_cos(0.31 + 0.53 * k);
        let (s2, c2) = sin_cos(0.97 + 0.37 * k);
        for size in [4., 37., 400.] {
            for (name, round) in &roundings {
                for inside_out in [false, true] {
                    let mut mesh = mesh.clone();
                    for p in &mut mesh.positions {
                        let q = Vec3::new(c1 * p.x - s1 * p.y, s1 * p.x + c1 * p.y, p.z);
                        let q = Vec3::new(q.x, c2 * q.y - s2 * q.z, s2 * q.y + c2 * q.z) * size;
                        *p = Vec3::from(q.to_array().map(round));
                    }
                    if inside_out {
                        mesh.triangles.iter_mut().for_each(|t| t.swap(1, 2));
                    }
                    let what = format!("{name}, turn {turn}, {size} mm, inside out {inside_out}");
                    let parts = parts_of(&mesh).unwrap();
                    let found: Vec<f64> = parts
                        .iter()
                        .map(|part| {
                            let all: Vec<usize> = (0..part.shells[0].len()).collect();
                            let of = TriMesh {
                                positions: part.positions.clone(),
                                triangles: part.shells[0].clone(),
                            };
                            volume(&of, &all) / (size * size * size)
                        })
                        .collect();
                    let right = found.len() == 2
                        && found
                            .iter()
                            .zip([1., 0.7])
                            .all(|(v, want)| (v - want).abs() < 1e-4);
                    assert!(right, "{what}: {found:?}");
                }
            }
        }
    }
}

/// A hollow belongs to the smallest part around it, and a part inside a hollow is a part: a box
/// with a hollow, in it a smaller box with a hollow of its own, beside a box with two hollows,
/// whichever comes first in the file.
#[test]
fn a_hollow_goes_with_the_smallest_part_around_it() {
    let nested = [
        ([0., 0., 0.], [100., 100., 100.], false),
        ([10., 10., 10.], [90., 90., 90.], true),
        ([20., 20., 20.], [80., 80., 80.], false),
        ([30., 30., 30.], [70., 70., 70.], true),
        ([200., 0., 0.], [230., 10., 10.], false),
        ([202., 2., 2.], [204., 4., 4.], true),
        ([210., 2., 2.], [213., 5., 5.], true),
    ];
    let expected = [
        vec![1e6, -512e3],
        vec![216e3, -64e3],
        vec![3000., -8., -27.],
    ];
    assert_eq!(volumes(&parts_of(&boxes(&nested)).unwrap()), expected);
    let mut turned = nested;
    turned.reverse();
    let expected = [
        vec![3000., -27., -8.],
        vec![216e3, -64e3],
        vec![1e6, -512e3],
    ];
    assert_eq!(volumes(&parts_of(&boxes(&turned)).unwrap()), expected);
}

/// A hollow belongs to the part it is in as written, not to one that joining moves it into: a
/// tetrahedron 0.2 mm off the corner of a small box, in the wall of a large one round it, beside a
/// box a kilometre off, where corners within 1 mm are one. Its first corner became the small box's,
/// with the rest of it inside that box.
#[test]
fn a_hollow_near_the_corner_of_another_part_stays_in_its_own() {
    let mut mesh = boxes(&[
        ([1e6, 0., 0.], [1e6 + 10., 10., 10.], false),
        ([0., 0., 0.], [10., 10., 10.], false),
        ([-5., -5., -5.], [20., 20., 20.], false),
    ]);
    let tip = [10.2, 10.2, 10.2];
    let (a, b, c) = ([8., 8., 9.], [8., 9., 8.], [9., 8., 8.]);
    for facet in [[tip, b, a], [tip, c, b], [tip, a, c], [a, b, c]] {
        let n = mesh.positions.len() as u32;
        mesh.positions.extend(facet.map(Vec3::from));
        mesh.triangles.push([n, n + 1, n + 2]);
    }
    let own: Vec<usize> = (mesh.triangles.len() - 4..mesh.triangles.len()).collect();
    if volume(&mesh, &own) > 0. {
        for i in own {
            mesh.triangles[i].swap(1, 2);
        }
    }
    for mesh in [&mesh, &rounded_apart(&mesh)] {
        let shells: Vec<usize> = parts_of(mesh)
            .unwrap()
            .iter()
            .map(|part| part.shells.len())
            .collect();
        assert_eq!(shells, [1, 1, 2]);
    }
}

/// A hollow that meets the part round it in one corner only is that part's: a tetrahedron from the
/// corner of a large box through the wall of a small one in it. It was refused, as its first corner was
/// asked for the side it is on, and that lies on the large box's surface. Beside it, one that stops
/// short of the corner, and one that sticks out of both.
#[test]
fn a_hollow_that_touches_its_part_in_a_corner_is_that_parts() {
    for (tip, held) in [(-5., true), (-4.9, true), (-6., false)] {
        let mut mesh = boxes(&[
            ([0., 0., 0.], [10., 10., 10.], false),
            ([-5., -5., -5.], [20., 20., 20.], false),
        ]);
        let tip = [tip; 3];
        let (a, b, c) = ([6., 2., 2.], [2., 6., 2.], [2., 2., 6.]);
        for facet in [[tip, b, a], [tip, c, b], [tip, a, c], [a, b, c]] {
            let n = mesh.positions.len() as u32;
            mesh.positions.extend(facet.map(Vec3::from));
            mesh.triangles.push([n, n + 1, n + 2]);
        }
        let own: Vec<usize> = (mesh.triangles.len() - 4..mesh.triangles.len()).collect();
        if volume(&mesh, &own) > 0. {
            for i in own {
                mesh.triangles[i].swap(1, 2);
            }
        }
        for mesh in [&mesh, &rounded_apart(&mesh)] {
            let parts = parts_of(mesh);
            if !held {
                assert!(parts.is_err(), "a hollow out of both boxes");
                continue;
            }
            let shells: Vec<usize> = parts
                .unwrap()
                .iter()
                .map(|part| part.shells.len())
                .collect();
            assert_eq!(shells, [1, 2], "from {tip:?}");
        }
    }
}

/// A mesh written inside out, every facet the wrong way round, reads as the one it was made from.
#[test]
fn a_mesh_written_inside_out_reads_the_same() {
    let mesh = boxes(&[
        ([0., 0., 0.], [20., 20., 20.], true),
        ([5., 5., 5.], [15., 15., 15.], false),
        ([40., 0., 0.], [50., 10., 10.], true),
    ]);
    assert_eq!(
        volumes(&parts_of(&mesh).unwrap()),
        [vec![8000., -1000.], vec![1000.]]
    );
}

/// Which way round a mesh is written is read off its corners as written: joining near corners moves
/// the top of the flat pyramid here, 0.1 mm over a base of 1000 mm, to the other side of the base, so
/// that it encloses less than nothing, and more of it than the two boxes enclose.
#[test]
fn a_part_that_joining_turns_does_not_turn_the_mesh() {
    let mut mesh = boxes(&[([333., 333., -2.1], [335., 335., -0.1], false)]);
    let corners = [
        [0., 0., 0.],
        [1000., 0., 0.],
        [0., 1000., 0.],
        [333., 333., 0.1],
    ];
    for facet in [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] {
        let n = mesh.positions.len() as u32;
        mesh.positions
            .extend(facet.map(|i: usize| Vec3::from(corners[i])));
        mesh.triangles.push([n, n + 1, n + 2]);
    }
    let far = mesh.positions.len();
    add_box(
        &mut mesh,
        [1_000_000., 0., 0.],
        [1_000_010., 10., 10.],
        false,
    );
    mesh.positions[far].x += 1e-9;
    let volumes = volumes(&parts_of(&mesh).unwrap());
    let exact = [8., 1e5 / 6., 1000.];
    assert_eq!(volumes.len(), exact.len(), "{volumes:?}");
    for (found, exact) in volumes.iter().zip(exact) {
        assert!(
            matches!(found[..], [v] if (v - exact).abs() < 1e-3 * exact),
            "{volumes:?}"
        );
    }
}

/// #38132 review: joining near corners lays the top of the flat pyramid on its base, where the box
/// under it has a corner. It encloses nothing then, though 16 667 mm³ as written, and the three parts
/// were taken for one body.
#[test]
fn a_part_that_joining_flattens_is_still_a_part() {
    let mut mesh = boxes(&[([333., 333., -2.], [335., 335., 0.], false)]);
    let corners = [
        [0., 0., 0.],
        [1000., 0., 0.],
        [0., 1000., 0.],
        [333., 333., 0.1],
    ];
    for facet in [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] {
        let n = mesh.positions.len() as u32;
        mesh.positions
            .extend(facet.map(|i: usize| Vec3::from(corners[i])));
        mesh.triangles.push([n, n + 1, n + 2]);
    }
    let far = mesh.positions.len();
    let (from, to) = ([1_000_000., 0., 0.], [1_000_010., 10., 10.]);
    add_box(&mut mesh, from, to, false);
    mesh.positions[far].x += 1e-9;
    let volumes = volumes(&parts_of(&mesh).unwrap());
    let exact = [8., 1e5 / 6., 1000.];
    assert_eq!(volumes.len(), exact.len(), "{volumes:?}");
    for (found, exact) in volumes.iter().zip(exact) {
        assert!(
            matches!(found[..], [v] if (v - exact).abs() < 1e-3 * exact),
            "{volumes:?}"
        );
    }
}

/// One closed surface stays as it is, and so does a mesh with an open or a wrongly wound part:
/// the fitter reads those, and refuses them in its own words.
#[test]
fn one_surface_and_a_mesh_that_is_not_closed_stay_whole() {
    let one = ([0., 0., 0.], [10., 10., 10.], false);
    let two = ([20., 0., 0.], [30., 10., 10.], false);
    assert!(parts_of(&boxes(&[one])).unwrap().is_empty());
    assert!(parts_of(&TriMesh::default()).unwrap().is_empty());
    let mut open = boxes(&[one, two]);
    open.triangles.pop();
    assert!(parts_of(&open).unwrap().is_empty());
    let mut wrong = boxes(&[one, two]);
    wrong.triangles[13].swap(0, 1);
    assert!(parts_of(&wrong).unwrap().is_empty());
    let mut hostile = boxes(&[one, two]);
    hostile.triangles[3][1] = 9999;
    assert!(parts_of(&hostile).unwrap().is_empty());
    let mut endless = boxes(&[one, two]);
    endless.positions[4].y = f64::NAN;
    assert!(parts_of(&endless).unwrap().is_empty());
}

/// A corner no facet uses is no part of the mesh, whatever it holds: one that is no point does not
/// take the place of the corner at the origin, and the parts are told apart as without it.
#[test]
fn a_corner_no_facet_uses_is_joined_to_none() {
    let mut mesh = boxes(&[
        ([0., 0., 0.], [10., 10., 10.], false),
        ([20., 0., 0.], [22., 2., 2.], false),
    ]);
    mesh.positions.insert(0, Vec3::new(f64::NAN, 0., 0.));
    for corner in mesh.triangles.iter_mut().flatten() {
        *corner += 1;
    }
    for mesh in [&mesh, &rounded_apart(&mesh)] {
        assert_eq!(volumes(&parts_of(mesh).unwrap()), [vec![1000.], vec![8.]]);
    }
}

/// A corner no facet uses and that lies beside one in use does not take its place: the part keeps
/// the corners it was written with.
#[test]
fn a_corner_no_facet_uses_moves_none_beside_it() {
    let mut mesh = boxes(&[
        ([0., 0., 0.], [10., 10., 10.], false),
        ([20., 0., 0.], [22., 2., 2.], false),
    ]);
    // A quarter of the distance corners are joined over.
    mesh.positions.insert(0, Vec3::new(6e-6, 0., 0.));
    for corner in mesh.triangles.iter_mut().flatten() {
        *corner += 1;
    }
    let parts = parts_of(&mesh).unwrap();
    assert_eq!(volumes(&parts), [vec![1000.], vec![8.]]);
    let low = parts[0]
        .positions
        .iter()
        .map(|p| p.length())
        .fold(f64::INFINITY, f64::min);
    assert_eq!(low, 0.);
}

/// A part or a hollow is kept however small it is beside a mesh of parts far apart: here one of
/// 0.01 mm beside two boxes of 10 mm a kilometre apart, also in a mesh written inside out. Where a
/// corner of that mesh is rounded apart, near corners have to be joined, a whole 1 mm at that size:
/// the small one would be gone, so the mesh is refused. A mesh of one part beside the speck, rounded
/// apart, is told apart as before.
#[test]
fn a_part_too_small_beside_the_whole_mesh_is_kept_or_refused_never_left_out() {
    let one = ([0., 0., 0.], [10., 10., 10.], false);
    let far = ([1e6, 0., 0.], [1e6 + 10., 10., 10.], false);
    let speck = ([100., 0., 0.], [100.01, 0.01, 0.01], false);
    let hollow = ([5., 5., 5.], [5.01, 5.01, 5.01], true);
    let turned = |(lo, hi, hollow): ([f64; 3], [f64; 3], bool)| (lo, hi, !hollow);
    for (small, shells) in [(speck, vec![1, 1, 1]), (hollow, vec![2, 1])] {
        for mesh in [[one, small, far], [one, small, far].map(turned)] {
            let mesh = boxes(&mesh);
            let parts = parts_of(&mesh).unwrap();
            let count: Vec<usize> = parts.iter().map(|p| p.shells.len()).collect();
            assert_eq!(count, shells);
            let corners: usize = parts.iter().map(|p| p.positions.len()).sum();
            assert_eq!(corners, 24, "every corner is there");
            let why = format!("{:?}", parts_of(&rounded_apart(&mesh)).unwrap_err());
            assert!(why.contains("would be lost"), "{why}");
        }
    }
    let near = rounded_apart(&boxes(&[one, speck]));
    assert_eq!(parts_of(&near).unwrap().len(), 2);
    // The speck's own corner is the one rounded apart, so it is no closed shell to the last digit.
    for small in [speck, hollow] {
        let why = parts_of(&rounded_apart(&boxes(&[small, one, far]))).unwrap_err();
        assert!(format!("{why:?}").contains("would be lost"), "{why:?}");
    }
}

/// Joining corners says what belongs together and moves none: a box 0.28 mm from the corner of another
/// keeps its own corners and its 1000 mm3 beside a third box a kilometre off, where corners within
/// 1 mm are one. It took the first box's corners, and came back with 1020 mm3.
#[test]
fn a_part_keeps_the_corners_it_was_written_with() {
    let mesh = boxes(&[
        ([0., 0., 0.], [10., 10., 10.], false),
        ([10.2, 10.2, 0.], [20.2, 20.2, 10.], false),
        ([1e6, 0., 0.], [1e6 + 10., 10., 10.], false),
    ]);
    for mesh in [&mesh, &rounded_apart(&mesh)] {
        let parts = parts_of(mesh).unwrap();
        assert_eq!(volumes(&parts), vec![vec![1000.]; 3]);
        let low = parts[1]
            .positions
            .iter()
            .map(|p| p.x)
            .fold(f64::INFINITY, f64::min);
        assert_eq!(low, 10.2);
    }
}

/// The box of 10 mm at the origin with the edge at x = y = 0 cut off 0.1 mm wide, wound outward.
fn bevelled() -> TriMesh {
    // The outline from above, anticlockwise; the bevel is its last side.
    let outline = [[0.1, 0.], [10., 0.], [10., 10.], [0., 10.], [0., 0.1]];
    let at = |i: usize, z: f64| Vec3::new(outline[i % 5][0], outline[i % 5][1], z);
    let mut facets = Vec::new();
    for i in 0..5 {
        facets.push([at(i, 0.), at(i + 1, 0.), at(i + 1, 10.)]);
        facets.push([at(i, 0.), at(i + 1, 10.), at(i, 10.)]);
    }
    for i in 1..4 {
        facets.push([at(0, 10.), at(i, 10.), at(i + 1, 10.)]);
        facets.push([at(0, 0.), at(i + 1, 0.), at(i, 0.)]);
    }
    let mut mesh = TriMesh::default();
    for facet in facets {
        let n = mesh.positions.len() as u32;
        mesh.positions.extend(facet);
        mesh.triangles.push([n, n + 1, n + 2]);
    }
    mesh
}

/// #38132 review: a bevel of 0.14 mm beside a box a kilometre off, where corners within 1 mm are one,
/// comes back with its box: its two facets, and the narrow ones above and below it, fold away when
/// corners are joined, and the box came back open without them. The same mesh with its corners
/// exact, where nothing is joined, gives the same facets. The far box is written first, so the
/// folded facets are not the first shell's.
#[test]
fn a_bevel_that_joining_folds_away_comes_back_with_its_part() {
    let mut mesh = boxes(&[([1e6, 0., 0.], [1e6 + 10., 10., 10.], false)]);
    let (n, bevelled) = (mesh.positions.len() as u32, bevelled());
    mesh.positions.extend(&bevelled.positions);
    let moved = bevelled.triangles.iter().map(|t| t.map(|i| i + n));
    mesh.triangles.extend(moved);
    for (what, mesh) in [("exact", &mesh), ("rounded apart", &rounded_apart(&mesh))] {
        let parts = parts_of(mesh).unwrap();
        assert_eq!(parts.len(), 2, "{what}");
        let facets: Vec<usize> = parts.iter().map(|p| p.shells[0].len()).collect();
        assert_eq!(facets, [12, 16], "{what}");
        let of = TriMesh {
            positions: parts[1].positions.clone(),
            triangles: parts[1].shells[0].clone(),
        };
        let same = joined(&of.positions, &of.triangles, written_at).unwrap();
        let closed = closed_shells(&TriMesh {
            triangles: same.kept,
            ..of.clone()
        });
        assert_eq!(closed.map(|s| s.len()), Some(1), "{what}: one closed shell");
        let all: Vec<usize> = (0..16).collect();
        let size = volume(&of, &all);
        assert!((size - 999.95).abs() < 1e-6, "{what}: {size}");
    }
}

/// #38132 review: a part comes where its first facet stands in the file, also where that is a facet
/// of its hollow; its outside is still the first of its shells.
#[test]
fn a_part_written_from_its_hollow_comes_where_the_hollow_stands() {
    let mesh = boxes(&[
        ([2., 2., 2.], [4., 4., 4.], true),
        ([50., 0., 0.], [55., 5., 5.], false),
        ([0., 0., 0.], [10., 10., 10.], false),
    ]);
    for mesh in [&mesh, &rounded_apart(&mesh)] {
        let parts = parts_of(mesh).unwrap();
        assert_eq!(volumes(&parts), vec![vec![1000., -8.], vec![125.]]);
    }
}

/// #38132 review: the first facet of the file decides which part comes first, also where joining the
/// corners folds that facet away: one narrow facet of the bevelled box, then the far box, then the
/// rest of the bevelled one.
#[test]
fn a_part_whose_first_facet_folds_away_still_comes_first() {
    let bevelled = bevelled();
    let mut mesh = boxes(&[([1e6, 0., 0.], [1e6 + 10., 10., 10.], false)]);
    let n = mesh.positions.len() as u32;
    mesh.positions.extend(&bevelled.positions);
    let of_bevelled: Vec<[u32; 3]> = bevelled
        .triangles
        .iter()
        .map(|t| t.map(|i| i + n))
        .collect();
    let mut folds = 0;
    for at in 0..of_bevelled.len() {
        let mut own = of_bevelled.clone();
        let first = own.remove(at);
        let triangles: Vec<[u32; 3]> = std::iter::once(first)
            .chain(mesh.triangles.iter().copied())
            .chain(own)
            .collect();
        let [a, b, c] = first.map(|i| mesh.positions[i as usize]);
        let shortest = (a - b).length().min((b - c).length()).min((c - a).length());
        folds += usize::from(shortest < 0.5);
        let mesh = rounded_apart(&TriMesh {
            positions: mesh.positions.clone(),
            triangles,
        });
        let parts = parts_of(&mesh).unwrap();
        let facets: Vec<usize> = parts.iter().map(|p| p.shells[0].len()).collect();
        assert_eq!(facets, [16, 12], "facet {at} first");
    }
    assert!(folds >= 2, "{folds} of the facets fold away");
}

/// A hollow that lies in no part, or crosses the outside of the only part it meets, is refused:
/// guessing would add or take away material.
#[test]
fn a_hollow_in_no_part_or_across_its_wall_is_refused() {
    let block = ([0., 0., 0.], [10., 10., 10.], false);
    let refused = |hollow: ([f64; 3], [f64; 3], bool)| {
        format!("{:?}", parts_of(&boxes(&[block, hollow])).unwrap_err())
    };
    let beside = refused(([20., 0., 0.], [22., 2., 2.], true));
    assert!(beside.contains("lies in no part"), "{beside}");
    assert!(
        beside.contains("shell 2 of 2, around (21.0, 1.0, 1.0) mm"),
        "{beside}"
    );
    let across = refused(([8., 4., 4.], [12., 6., 6.], true));
    assert!(across.contains("cross"), "{across}");
    assert!(
        across.contains("shell 2 of 2, around (10.0, 5.0, 5.0) mm"),
        "{across}"
    );
}

/// A small facet on its own between two parts far apart, which joining folds away, is no part's: the
/// mesh is not all closed and stays whole, as with a larger one (#38132 review). So it is beside a
/// part, near enough to be taken for a facet of it, and on one of its corners. A flat piece with both
/// its sides written bounds no part either, and is left to the fitter with the whole mesh.
#[test]
fn a_loose_facet_that_joining_folds_away_leaves_the_mesh_whole() {
    let far = [1_000_000., 0., 0.];
    let two = boxes(&[
        ([0., 0., 0.], [10., 10., 10.], false),
        (far, [1_000_010., 10., 10.], false),
    ]);
    let with_at = |at: Vec3, size: f64, both_sides: bool| {
        let mut mesh = two.clone();
        let n = mesh.positions.len() as u32;
        for (x, y) in [(0., 0.), (size, 0.), (0., size)] {
            mesh.positions.push(at + Vec3::new(x, y, 0.));
        }
        mesh.triangles.push([n, n + 1, n + 2]);
        if both_sides {
            mesh.triangles.push([n, n + 2, n + 1]);
        }
        parts_of(&mesh).map(|parts| parts.len()).ok()
    };
    let with = |size, both_sides| with_at(Vec3::new(100., 0., 0.), size, both_sides);
    assert_eq!(parts_of(&two).map(|parts| parts.len()).ok(), Some(2));
    let beside = Vec3::new(10.1, 10.1, 10.1);
    assert_eq!(with_at(beside, 0.1, false), Some(0), "beside a part");
    let on_a_corner = Vec3::new(10., 10., 10.);
    assert_eq!(with_at(on_a_corner, 0.1, false), Some(0), "on its corner");
    assert_eq!(with(0.1, false), Some(0), "a small one");
    assert_eq!(with(2., false), Some(0), "a larger one");
    assert_eq!(with(0.1, true), Some(0), "both sides of it");
}

/// A hollow that runs through its part's wall along the wall's own edges is refused also where the
/// corners there are written a billionth of a millimetre apart, and close the part only once joined
/// (#38132 review): what facet is across an edge is read off the joined corners.
#[test]
fn a_hollow_through_a_wall_edge_to_edge_is_refused_with_corners_rounded_apart() {
    let block = ([0., 0., 0.], [10., 10., 10.], false);
    let exact = boxes(&[block, ([5., 0., 0.], [11., 10., 10.], true)]);
    let mut apart = exact.clone();
    // the four walls of the block beside its wall at x = 10
    for t in 0..12 {
        let corners = apart.triangles[t].map(|i| i as usize);
        if corners.iter().any(|&i| apart.positions[i].x < 5.) {
            for i in corners.into_iter().filter(|&i| exact.positions[i].x > 5.) {
                apart.positions[i].x -= 1e-9;
            }
        }
    }
    for (what, mesh) in [("exact", &exact), ("apart", &apart)] {
        let refused = format!("{:?}", parts_of(mesh).map(|parts| volumes(&parts)));
        assert!(
            refused.contains("the two shells cross"),
            "{what}: {refused}"
        );
    }
}

/// Far from the origin the hollow is still found in its part, and a stopped kernel stops.
#[test]
fn far_from_the_origin_a_hollow_keeps_its_part_and_cancelling_stops() {
    let far = |x: f64| [1e6 + x, -2e6 + x, 3e6 + x];
    let mesh = boxes(&[(far(0.), far(10.), false), (far(2.), far(4.), true)]);
    assert_eq!(volumes(&parts_of(&mesh).unwrap()), [vec![1000., -8.]]);
    let mut k = Kernel::default();
    let stop = CancelToken::new();
    stop.cancel();
    k.set_cancel_token(stop);
    assert!(separate_parts(&k, &mesh.positions, &mesh.triangles).is_err());
}

/// #38132 review: a hollow is compared only with the parts near it, also where every part has a corner
/// rounded apart. Of 27 boxes, each with a hollow in it, every hollow looks at itself, to find a point
/// inside, and at its own box alone, 54 looks in all; without the boxes of such parts it would look at
/// those before it too, 405.
#[test]
fn hollows_look_at_the_parts_near_them_also_with_corners_rounded_apart() {
    let mut whole = TriMesh::default();
    let mut apart = TriMesh::default();
    for i in 0..27 {
        let at = [i % 3, i / 3 % 3, i / 9].map(|n| f64::from(n) * 12.);
        let shell = |by: f64| (at.map(|c| c + by), at.map(|c| c + 10. - by));
        for (by, hollow) in [(0., false), (4., true)] {
            let (lo, hi) = shell(by);
            let first = apart.positions.len();
            add_box(&mut whole, lo, hi, hollow);
            add_box(&mut apart, lo, hi, hollow);
            if !hollow {
                apart.positions[first].x += 1e-9;
            }
        }
    }
    let read = |mesh: &TriMesh| {
        WINDING_COUNTS.with(|c| c.set((0, 0)));
        let parts = volumes(&parts_of(mesh).unwrap());
        (parts, WINDING_COUNTS.with(std::cell::Cell::get).0)
    };
    let expected = vec![vec![1000., -8.]; 27];
    assert_eq!(read(&whole), (expected.clone(), 54));
    assert_eq!(read(&apart), (expected, 54));
}

/// The box of a shell with corners rounded apart holds every corner as written, and its margin grows
/// with what the corners were moved by: a point in the strip that a moved corner sweeps is never
/// called outside.
#[test]
fn the_box_of_corners_rounded_apart_grows_with_what_they_moved_by() {
    let near = boxes(&[([0., 0., 0.], [10., 10., 10.], false)]);
    let shell: Vec<usize> = (0..12).collect();
    // The facets of `boxes` share no corner, so join them as `separate_parts` does.
    let joined_facets = joined(&near.positions, &near.triangles, written_at).unwrap();
    let near = TriMesh {
        positions: near.positions,
        triangles: joined_facets.kept,
    };
    for by in [1e-9, 1e-3, 1.] {
        let mut written = TriMesh {
            positions: near.positions.clone(),
            triangles: joined_facets.written.clone(),
        };
        written.positions[near.positions.len() - 1].x += by;
        let bounds = ShellBox::rounded_apart(&near, &written, &shell).unwrap();
        assert!(!bounds.excludes(Vec3::new(10. + by, 5., 5.)), "{by}");
        for q in [[13., 5., 5.], [5., -4., 5.], [30., 30., 30.]].map(Vec3::from) {
            let out = winding(&written, &shell, q).unwrap().abs();
            assert!(!bounds.excludes(q) || out < 0.25, "{by}: {q:?} winds {out}");
        }
        assert!(bounds.excludes(Vec3::new(30., 30., 30.)), "{by}");
    }
}
