use super::*;
use crate::faceted_exchange::mend::shown_closed;
use crate::math::det;

thread_local! {
    /// The probe stage (0 centres, 1 corners, 2 nudged centres) that placed each shell
    /// `by_nesting` placed on this thread, in order: a test reads which stage decided.
    pub(super) static DECIDED_BY: std::cell::RefCell<Vec<u8>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

const NEVER: &dyn Fn() -> bool = &|| false;

/// A closed box from `low` to `high`, facing out.
fn cuboid(low: V3, high: V3) -> (Vec<V3>, Vec<Tri>) {
    let [x0, y0, z0] = low;
    let [x1, y1, z1] = high;
    let points = vec![
        [x0, y0, z0],
        [x1, y0, z0],
        [x1, y1, z0],
        [x0, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x1, y1, z1],
        [x0, y1, z1],
    ];
    let triangles = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    (points, triangles)
}

#[test]
fn repair_identifies_closed_shells_sharing_edges_instead_of_only_reporting_holes() {
    // The box above plugs the square opening of a plate, touching its top rim but sharing
    // no faces. Use separate corners at the contact, as an STL gives them.
    let outer = [[-15., -15.], [15., -15.], [15., 15.], [-15., 15.]];
    let inner = [[-5., -5.], [5., -5.], [5., 5.], [-5., 5.]];
    let mut points = Vec::new();
    for (ring, z) in [(outer, 0.), (outer, 10.), (inner, 0.), (inner, 10.)] {
        points.extend(ring.map(|[x, y]| [x, y, z]));
    }
    let mut triangles = Vec::new();
    let mut quad = |[a, b, c, d]: [u32; 4]| triangles.extend([[a, b, c], [a, c, d]]);
    for i in 0..4 {
        let j = (i + 1) % 4;
        quad([i, j, 4 + j, 4 + i]); // Outer wall.
        quad([8 + j, 8 + i, 12 + i, 12 + j]); // Hole wall.
        quad([4 + i, 4 + j, 12 + j, 12 + i]); // Top of plate.
        quad([j, i, 8 + i, 8 + j]); // Bottom of plate.
    }
    let (box_points, box_triangles) = cuboid([-5., -5., 10.], [5., 5., 20.]);
    points.extend(box_points);
    triangles.extend(box_triangles.into_iter().map(|t| t.map(|c| c + 16)));

    let answer = repair(&points, &triangles, NEVER).unwrap();
    assert!(!answer.report.closed(), "{:?}", answer.report);
    assert!(answer.report.shells_sharing_edges, "{:?}", answer.report);

    // A genuinely open input and one with a duplicate facet are not diagnosed as shells.
    assert!(!shells_sharing_edges(&points, &triangles[1..], NEVER).unwrap());
    triangles.push(triangles[0]);
    assert!(!shells_sharing_edges(&points, &triangles, NEVER).unwrap());
}

#[test]
fn repair_says_where_one_closed_surface_touches_itself_along_an_edge() {
    // #33929: five 10 mm cubes as one shell, its own corners to each facet as an STL gives them.
    // The cubes at (0, 0, 0) and (1, 1, 0) meet only along the edge x = y = 10, z 0..10, which
    // has four facets; the cubes above join them into one surface. The repair cannot close it,
    // and says where it touches itself.
    let (points, mut triangles) = skin(&[[0, 0, 0], [1, 1, 0], [0, 0, 1], [0, 1, 1], [1, 1, 1]]);
    let answer = repair(&points, &triangles, NEVER).unwrap();
    assert!(!answer.report.closed(), "{:?}", answer.report);
    assert!(!answer.report.shells_sharing_edges, "{:?}", answer.report);
    assert_eq!(answer.report.pinched_edges, 1, "{:?}", answer.report);
    assert_eq!(
        answer.report.first_pinched_edge,
        Some([[10., 10., 0.], [10., 10., 10.]])
    );

    // Two boxes meeting along an edge are shells sharing it, said as such; an open mesh and a
    // facet given twice are no such surface.
    let (shells, shell_triangles) = together(&[
        cuboid([0., 0., 0.], [10., 10., 10.]),
        cuboid([10., 10., 0.], [20., 20., 10.]),
    ]);
    assert_eq!(
        pinched_edges(&shells, &shell_triangles, NEVER).unwrap(),
        None
    );
    let shared = repair(&shells, &shell_triangles, NEVER).unwrap().report;
    assert!(!shared.closed(), "{shared:?}");
    assert!(
        shared.shells_sharing_edges
            && shared.pinched_edges == 0
            && shared.first_pinched_edge.is_none(),
        "{shared:?}"
    );
    assert_eq!(
        pinched_edges(&points, &triangles[1..], NEVER).unwrap(),
        None
    );
    triangles.push(triangles[0]);
    assert_eq!(pinched_edges(&points, &triangles, NEVER).unwrap(), None);
}

/// 10 mm cubes at `cells` as one skin: the faces no two of them share, each of two facets over
/// four corners of its own, cell by cell.
fn skin(cells: &[[i32; 3]]) -> (Vec<V3>, Vec<Tri>) {
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for c in cells {
        for axis in 0..3 {
            for side in [0, 1] {
                let mut beyond = *c;
                beyond[axis] += if side == 1 { 1 } else { -1 };
                if cells.contains(&beyond) {
                    continue;
                }
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let mut corners = [[0, 0], [1, 0], [1, 1], [0, 1]];
                if side == 0 {
                    corners.reverse();
                }
                let first = u32::try_from(points.len()).unwrap();
                for [du, dv] in corners {
                    let mut p = *c;
                    p[axis] += side;
                    p[u] += du;
                    p[v] += dv;
                    points.push(p.map(|k| f64::from(k) * 10.0));
                }
                triangles.extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
            }
        }
    }
    (points, triangles)
}

/// The meshes `parts` as one, each over corners of its own.
fn together(parts: &[(Vec<V3>, Vec<Tri>)]) -> (Vec<V3>, Vec<Tri>) {
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    for (p, t) in parts {
        let first = u32::try_from(points.len()).unwrap();
        points.extend_from_slice(p);
        triangles.extend(t.iter().map(|t| t.map(|c| c + first)));
    }
    (points, triangles)
}

/// A plate of 570 mm³, 1 mm thick, its edge at x = 19, z = 30 along the y axis.
fn plate_of_570() -> (Vec<V3>, Vec<Tri>) {
    cuboid([0.0; 3], [19.0, 1.0, 30.0])
}

/// A 1 mm cube and, after it, the plate it touches along that edge.
fn cube_on_a_plate() -> (Vec<V3>, Vec<Tri>) {
    together(&[cuboid([19.0, 0.0, 30.0], [20.0, 1.0, 31.0]), plate_of_570()])
}

/// The 10 mm cube at `cell`, its sides `turned` cut along their other diagonals ([`recut`]).
fn cube(cell: [i32; 3], turned: &[usize]) -> (Vec<V3>, Vec<Tri>) {
    let low = cell.map(|k| 10.0 * f64::from(k));
    recut(cuboid(low, low.map(|x| x + 10.0)), turned)
}

/// The box with its sides `turned` (below, above, front, right, back, left) cut along their other
/// diagonals.
fn recut((points, mut triangles): (Vec<V3>, Vec<Tri>), turned: &[usize]) -> (Vec<V3>, Vec<Tri>) {
    for side in turned {
        let (one, other) = (
            2 * side + usize::from(*side == 0),
            2 * side + usize::from(*side > 0),
        );
        let ([a, b, c], [_, _, d]) = (triangles[one], triangles[other]);
        (triangles[one], triangles[other]) = ([a, b, d], [b, c, d]);
    }
    (points, triangles)
}

/// A wedge 10 mm high, facing out: its edge stands on `at`, and its two sides run 10 mm from it
/// at `from` and `to` degrees. It holds 500 mm³ times the sine of the angle between them.
fn wedge(at: [f64; 2], from: f64, to: f64) -> (Vec<V3>, Vec<Tri>) {
    let foot = |degrees: f64| {
        let a = degrees.to_radians();
        [at[0] + 10.0 * det::cos(a), at[1] + 10.0 * det::sin(a)]
    };
    upright([at, foot(from), foot(to)])
}

/// A roof 100 mm wide, 8.8 mm high and 10 mm long, 4400 mm³, its ridge of 160 degrees on the z axis
/// moved by `y` and pointing the way `to` says: up (1) or down (-1).
fn roof(to: f64, y: f64) -> (Vec<V3>, Vec<Tri>) {
    upright([[0.0, 0.0], [-50.0, -8.8], [50.0, -8.8]].map(|p| [to * p[0], to * p[1] + y]))
}

/// A prism 10 mm high over the triangle `base`, given anticlockwise, facing out.
fn upright(base: [[f64; 2]; 3]) -> (Vec<V3>, Vec<Tri>) {
    let points = [0.0, 10.0]
        .iter()
        .flat_map(|z| base.map(|[x, y]| [x, y, *z]))
        .collect();
    let triangles = vec![
        [0, 2, 1],
        [3, 4, 5],
        [0, 1, 4],
        [0, 4, 3],
        [1, 2, 5],
        [1, 5, 4],
        [2, 0, 3],
        [2, 3, 5],
    ];
    (points, triangles)
}

/// A hollow of four facets, facing in, with one edge 20 mm up from `[at, at, 0]`. It is
/// 20 x (10 x 10 - 3 x 3) / 6 = 303.333 mm³.
fn hollow(at: f64) -> (Vec<V3>, Vec<Tri>) {
    let points = vec![
        [at, at, 0.0],
        [at, at, 20.0],
        [at + 10.0, at + 3.0, 10.0],
        [at + 3.0, at + 10.0, 10.0],
    ];
    (points, vec![[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]])
}

/// A bar 10 mm thick and 5 mm high with one of its upright edges at x = `at` in the plane y = 0,
/// on the side of it that `to` says: left (1) or right (-1).
fn bar(sides: u32, to: f64, at: f64) -> (Vec<V3>, Vec<Tri>) {
    let (points, triangles) = cylinder(sides, 5.0, 5.0);
    let moved = |[x, y, z]: V3| [to * (x - 5.0) + at, to * y, z];
    (points.into_iter().map(moved).collect(), triangles)
}

/// The mesh turned inside out.
fn inside_out((points, triangles): (Vec<V3>, Vec<Tri>)) -> (Vec<V3>, Vec<Tri>) {
    let turned = triangles.iter().map(|[a, b, c]| [*a, *c, *b]).collect();
    (points, turned)
}

/// The mesh with its facet `turned` the other way round.
fn with_turned((points, mut triangles): (Vec<V3>, Vec<Tri>), turned: usize) -> (Vec<V3>, Vec<Tri>) {
    let [a, b, c] = triangles[turned];
    triangles[turned] = [a, c, b];
    (points, triangles)
}

/// The mesh without its facet `gone`.
fn without((points, mut triangles): (Vec<V3>, Vec<Tri>), gone: usize) -> (Vec<V3>, Vec<Tri>) {
    triangles.remove(gone);
    (points, triangles)
}

/// The mesh turned 30 degrees about the z axis.
fn on_the_slant((points, triangles): (Vec<V3>, Vec<Tri>)) -> (Vec<V3>, Vec<Tri>) {
    let a = 30f64.to_radians();
    let (c, s) = (det::cos(a), det::sin(a));
    let turn = |[x, y, z]: V3| [x * c - y * s, x * s + y * c, z];
    (points.into_iter().map(turn).collect(), triangles)
}

#[test]
fn solids_that_share_an_edge_are_not_closed_by_taking_facets_off_it() {
    // #45543: two 10 mm cubes that meet along one edge, which has four facets. Two went and the
    // hole was filled, one facet of each cube taken with the other's: 1833.333 mm³ for 2000, and
    // nothing said. Now every facet stays, and the mesh is refused for the edge.
    let low = || cuboid([0.0; 3], [10.0; 3]);
    let across = || cuboid([10.0, 10.0, 0.0], [20.0, 20.0, 10.0]);
    let edge = [0.0, 0.0];
    // Two plates face to face, the faces between them cut along different diagonals.
    let plate = cuboid([0.0; 3], [10.0, 10.0, 1.0]);
    let mut upper = cuboid([0.0, 0.0, 1.0], [10.0, 10.0, 2.0]);
    upper.1[0] = [0, 3, 1];
    upper.1[1] = [1, 3, 2];
    // Each with how many facets go (the walls where two solids stand face to face), and whether
    // the repair says that shells share edges (it does where no edge has more than four facets).
    let cases = [
        ("cubes", together(&[low(), across()]), 0, true),
        (
            "cubes on the slant",
            on_the_slant(together(&[low(), across()])),
            0,
            true,
        ),
        (
            "boxes of 756 and 528 mm³",
            together(&[
                cuboid([0.0; 3], [14.0, 9.0, 6.0]),
                cuboid([14.0, 9.0, 0.0], [22.0, 20.0, 6.0]),
            ]),
            0,
            true,
        ),
        (
            "three wedges",
            together(&[
                wedge(edge, 0.0, 60.0),
                wedge(edge, 120.0, 180.0),
                wedge(edge, 240.0, 300.0),
            ]),
            0,
            false,
        ),
        (
            "two wedges face to face, and one across",
            together(&[
                wedge(edge, 0.0, 60.0),
                wedge(edge, 60.0, 120.0),
                wedge(edge, 210.0, 270.0),
            ]),
            4,
            false,
        ),
        (
            "two plates face to face, and one across",
            together(&[plate, upper, cuboid([10.0, 10.0, 0.0], [20.0, 20.0, 1.0])]),
            4,
            false,
        ),
        (
            "two bars of six sides",
            together(&[bar(6, 1.0, 0.0), bar(6, -1.0, 0.0)]),
            0,
            true,
        ),
        (
            "two roofs, ridge on ridge",
            together(&[roof(1.0, 0.0), roof(-1.0, 0.0)]),
            0,
            true,
        ),
        (
            "cubes, one facet the other way round",
            with_turned(together(&[low(), across()]), 0),
            0,
            false,
        ),
        (
            "cubes, far from a block a hundred times their size",
            together(&[low(), across(), cuboid([100.0; 3], [210.0; 3])]),
            0,
            true,
        ),
        // One given inside out: 120 mm³ came back for 600 + 720, and 569 for 571.
        (
            "a box beside one inside out",
            together(&[
                recut(cuboid([0.0; 3], [10.0, 10.0, 6.0]), &[4]),
                inside_out(cuboid([10.0, 10.0, 0.0], [25.0, 18.0, 6.0])),
            ]),
            0,
            true,
        ),
        (
            "a 1 mm cube, inside out, on an edge of a plate",
            together(&[
                inside_out(cuboid([19.0, 0.0, 30.0], [20.0, 1.0, 31.0])),
                plate_of_570(),
            ]),
            0,
            true,
        ),
        // 476 mm³ came back for 571, as the plate lost a sixth; 570.833 if it is given first.
        (
            "a 1 mm cube on an edge of a plate",
            cube_on_a_plate(),
            0,
            true,
        ),
        (
            "a cube and a hollow in it",
            together(&[cuboid([0.0; 3], [20.0; 3]), hollow(0.0)]),
            0,
            true,
        ),
        (
            "two hollows in a block",
            together(&[
                cuboid([-15.0, -15.0, -5.0], [25.0, 25.0, 15.0]),
                inside_out(low()),
                inside_out(across()),
            ]),
            0,
            true,
        ),
    ];
    for (name, (points, triangles), gone, shells) in cases {
        let r = repaired(&points, &triangles).report;
        assert!(!r.closed(), "{name}: {r:?}");
        assert_eq!((r.crowded_edges, r.open_edges), (1, 0), "{name}: {r:?}");
        assert_eq!(r.triangles_after, triangles.len() - gone, "{name}: {r:?}");
        assert_eq!(r.shells_sharing_edges, shells, "{name}: {r:?}");
    }

    // A tetrahedron with three more on the sides of one of its faces, which has no other edge and
    // faces one way: 290 mm³, and 587.5 came back, also without that face.
    let tetra = |corners: [V3; 4]| {
        let facets = vec![[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]];
        (corners.to_vec(), facets)
    };
    let (a, b, c) = ([0.0; 3], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
    let four = together(&[
        tetra([a, b, [0.0, 0.0, 10.0], c]),
        tetra([a, b, [5.0, -2.0, -5.0], [5.0, -5.0, -2.0]]),
        tetra([a, c, [-5.0, 5.0, -2.0], [-2.0, 5.0, -5.0]]),
        tetra([b, c, [7.0, 7.0, -5.0], [9.0, 9.0, -2.0]]),
    ]);
    for (points, triangles) in [without(four.clone(), 2), four] {
        let r = repaired(&points, &triangles).report;
        assert!(!r.closed(), "{r:?}");
        assert_eq!((r.crowded_edges, r.open_edges), (3, 0), "{r:?}");
        assert_eq!(r.triangles_after, triangles.len(), "{r:?}");
    }

    // Five cubes, two of which share the edge x = y = 10, z 10..20. Facets on it are on other edges
    // of four too, and stay there: taken off, 5166.667 mm³ came back for 5000.
    let r = repaired_parts(&[
        cube([0, 1, 1], &[4, 5]),
        cube([0, 0, 2], &[0, 3, 4]),
        cube([0, 0, 1], &[4]),
        cube([1, 0, 2], &[4]),
        cube([1, 1, 1], &[]),
    ]);
    assert_eq!(
        (r.report.crowded_edges, r.report.open_edges),
        (1, 0),
        "{:?}",
        r.report
    );

    // The same with one facet missing: one of the top, far from the edge, and one at the edge,
    // which leaves it an odd number. Of the cube on the plate it can be any of the 24: 476,
    // 574.167 or 576 mm³ came back for 571. So did 697.426 for the two bars, 715.468 by hand,
    // and 873.333 for the cube with a blade standing half in it, 1020 by hand.
    let mut lacking = vec![
        ("top".into(), together(&[low(), without(across(), 2)])),
        (
            "at the edge".into(),
            together(&[low(), without(across(), 5)]),
        ),
        (
            "top, a hair apart".into(),
            together(&[
                low(),
                without(cuboid([10.0005, 10.0005, 0.0], [20.0005, 20.0005, 10.0]), 2),
            ]),
        ),
        (
            "one of three wedges, at the edge".into(),
            together(&[
                wedge(edge, 0.0, 60.0),
                wedge(edge, 120.0, 180.0),
                without(wedge(edge, 240.0, 300.0), 2),
            ]),
        ),
        (
            "a bar of six sides, at the edge, beside one of 36".into(),
            together(&[without(bar(6, 1.0, 0.0), 8), bar(36, -1.0, 0.0)]),
        ),
        (
            "a cube, at the edge, and a blade half in it".into(),
            together(&[
                without(low(), 6),
                tetra([
                    [10.0, 10.0, 0.0],
                    [10.0, 10.0, 10.0],
                    [4.0, 8.0, 5.0],
                    [4.0, 12.0, 5.0],
                ]),
            ]),
        ),
    ];
    for gone in 0..24 {
        let name = format!("the cube on the plate, facet {gone}");
        lacking.push((name, without(cube_on_a_plate(), gone)));
    }
    for (name, (points, triangles)) in lacking {
        let r = repaired(&points, &triangles).report;
        assert!(!r.closed(), "{name}: {r:?}");
        assert_eq!(
            (r.crowded_edges, r.facets_unhooked),
            (1, 0),
            "{name}: {r:?}"
        );
    }

    // A cube with a wedge of 480 mm³ on each of two edges that meet, without the facet between
    // them: two of its sides are shared edges, which keep three facets and are not open.
    // 2326.667 mm³ came back for 1960.
    let beside = upright([[10.0, 10.0], [20.0, 12.0], [12.0, 20.0]]);
    let lying = beside.0.iter().map(|[x, y, z]| [*y, *z, *x]).collect();
    let over = (lying, beside.1.clone());
    let r = repaired_parts(&[without(cube([0; 3], &[3]), 7), beside, over]).report;
    assert!(!r.closed(), "{r:?}");
    assert_eq!((r.crowded_edges, r.facets_unhooked), (2, 0), "{r:?}");
}

#[test]
fn solids_a_hair_apart_along_an_edge_stay_as_they_were_given() {
    // #45543: the same cubes 0.0005 mm apart, nearer than two corners that are one: 2166.725 mm³
    // came back for 2000. Each row's volume is its solids' added up (a hollow's taken off).
    let low = || cuboid([0.0; 3], [10.0; 3]);
    let across = |gap: f64| {
        cuboid(
            [10.0 + gap, 10.0 + gap, 0.0],
            [20.0 + gap, 20.0 + gap, 10.0],
        )
    };
    // Seven cubes in a ring that is open at one corner, where the last one's corner is moved
    // 0.0005 mm in from the first's: 7000 mm³ less 10 x 10 x 0.0005.
    let ring = [
        [0, 0, 0],
        [-1, 0, 0],
        [-1, 1, 0],
        [-1, 2, 0],
        [0, 2, 0],
        [1, 2, 0],
        [1, 1, 0],
    ];
    let (mut ring_points, ring_triangles) = skin(&ring);
    let last = ring_points.len() - 5 * 4;
    for p in &mut ring_points[last..] {
        if p[0] == 10.0 && p[1] == 10.0 {
            *p = [10.0005, 10.0005, p[2]];
        }
    }
    let wedges = 1500.0 * det::sin(60f64.to_radians());
    // Two cylinders of 24 sides, one of them 0.0005 mm off the line at the top alone.
    let cylinders = 3000.0 * det::sin(15f64.to_radians());
    let mut leaning = bar(24, -1.0, 0.0);
    for p in &mut leaning.0 {
        p[0] += 0.0001 * p[2];
    }
    for (name, (points, triangles), volume) in [
        ("cubes", together(&[low(), across(0.0005)]), 2000.0),
        (
            "cubes on the slant",
            on_the_slant(together(&[low(), across(0.0005)])),
            2000.0,
        ),
        (
            "cubes a millionth apart",
            together(&[low(), across(0.000001)]),
            2000.0,
        ),
        (
            "a 1 mm cube and a plate",
            together(&[
                cuboid([19.0005, 0.0, 30.0005], [20.0005, 1.0, 31.0005]),
                plate_of_570(),
            ]),
            571.0,
        ),
        (
            "cubes, one given inside out",
            together(&[low(), inside_out(across(0.0005))]),
            2000.0,
        ),
        (
            "boxes",
            together(&[
                cuboid([0.0; 3], [14.0, 9.0, 6.0]),
                cuboid([14.0004, 9.0004, 0.0], [22.0004, 20.0004, 6.0]),
            ]),
            756.0 + 528.0,
        ),
        (
            "three wedges",
            together(&[
                wedge([0.0, 0.0], 0.0, 60.0),
                wedge([-0.0005, 0.0003], 120.0, 180.0),
                wedge([0.0, -0.0006], 240.0, 300.0),
            ]),
            wedges,
        ),
        (
            "a cube and a hollow in it",
            together(&[cuboid([0.0; 3], [20.0; 3]), hollow(0.0005)]),
            8000.0 - 20.0 * 91.0 / 6.0,
        ),
        (
            "two hollows in a block",
            together(&[
                cuboid([-15.0, -15.0, -5.0], [25.0, 25.0, 15.0]),
                inside_out(low()),
                inside_out(across(0.0005)),
            ]),
            32000.0 - 2000.0,
        ),
        (
            "roofs, ridge on ridge",
            together(&[roof(1.0, 0.0), roof(-1.0, 0.0005)]),
            8800.0,
        ),
        (
            "cylinders",
            together(&[bar(24, 1.0, 0.0), bar(24, -1.0, 0.0005)]),
            cylinders,
        ),
        (
            "cylinders that meet at one end of the line",
            together(&[bar(24, 1.0, 0.0), leaning]),
            cylinders,
        ),
        (
            "cubes, far from a block a hundred times their size",
            together(&[low(), across(0.0005), cuboid([100.0; 3], [210.0; 3])]),
            2000.0 + 1_331_000.0,
        ),
        (
            "one solid beside itself",
            (ring_points, ring_triangles),
            7000.0 - 0.05,
        ),
    ] {
        let r = repaired(&points, &triangles);
        assert_eq!(r.report.triangles_after, triangles.len(), "{name}");
        assert_eq!(r.report.triangles_removed, 0, "{name}: {:?}", r.report);
        assert!(r.report.closed(), "{name}: {:?}", r.report);
        assert!(shown_closed(&r.mesh), "{name}");
        let v = r.mesh.volume_mm3();
        assert!((v - volume).abs() < 1e-6, "{name}: {v} for {volume}");
    }
}

#[test]
fn walls_flaps_and_solids_in_one_another_are_still_put_right() {
    // What an edge of more than two facets is otherwise: none of these only touch there.
    let low = || cuboid([0.0; 3], [10.0; 3]);
    // Side by side, the faces between them cut along different diagonals.
    let beside = |gap: f64| cuboid([10.0 + gap, 0.0, 0.0], [20.0 + gap, 10.0, 10.0]);
    let flaps = |x: f64, y: f64| {
        let points = vec![[0.0; 3], [x, y, 0.0], [x, y, 10.0], [0.0, 0.0, 10.0]];
        (points, vec![[0, 1, 2], [0, 2, 3]])
    };
    let wall = (
        vec![
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [10.0, 10.0, 10.0],
            [10.0, 0.0, 10.0],
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    for (name, (points, triangles), volume) in [
        ("face to face", together(&[low(), beside(0.0)]), 2000.0),
        (
            "face to face but for a hair",
            together(&[low(), beside(0.0005)]),
            2000.05,
        ),
        // The wedge keeps two thirds of its 383 mm³, inside the cube, and Convert Mesh unites them.
        (
            "a wedge inside a cube, on its edge",
            together(&[low(), wedge([0.0, 0.0], 20.0, 70.0)]),
            1000.0 + 1000.0 / 3.0 * det::sin(50f64.to_radians()),
        ),
        (
            "two flaps on an edge of a cube",
            together(&[low(), flaps(-1.0, 0.0), inside_out(flaps(0.0, -1.0))]),
            1000.0,
        ),
        (
            "a wall across a box",
            together(&[skin(&[[0, 0, 0], [1, 0, 0]]), wall]),
            2000.0,
        ),
    ] {
        let r = repaired(&points, &triangles);
        assert!(r.report.closed(), "{name}: {:?}", r.report);
        assert!(shown_closed(&r.mesh), "{name}");
        let v = r.mesh.volume_mm3();
        assert!((v - volume).abs() < 1e-6, "{name}: {v} for {volume}");
    }

    // A cube on another without the face it stands on: three facets at each edge between them.
    // Any other facet of it missing, the upper cube is open, but not at such an edge.
    let upper = without(without(cuboid([0.0, 0.0, 10.0], [10.0, 10.0, 20.0]), 0), 0);
    assert_solid(&repaired_parts(&[low(), upper.clone()]), 2000.0, 1e-6);
    for gone in 0..upper.1.len() {
        let open = without(upper.clone(), gone);
        assert_solid(&repaired_parts(&[low(), open]), 2000.0, 1e-6);
    }
}

#[test]
fn a_speck_on_an_edge_of_a_solid_is_still_debris() {
    // Four facets 0.1 mm high on the diagonal of a 10 mm cube's top: 4.4 mm² beside 600. The edge
    // keeps the cube's two, and the speck goes, as it did before solids that only touch were kept
    // (#45543).
    let speck = |gap: f64| {
        let (foot, top) = (10.0 + gap, 10.1 + gap);
        let points = vec![
            [0.0, 0.0, foot],
            [10.0, 10.0, foot],
            [5.1, 4.9, top],
            [4.9, 5.1, top],
        ];
        (points, vec![[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]])
    };
    for gap in [0.0, 0.0005] {
        let r = repaired_parts(&[cuboid([0.0; 3], [10.0; 3]), speck(gap)]);
        assert_eq!(r.mesh.triangles.len(), 12, "{gap}: {:?}", r.report);
        assert_solid(&r, 1000.0, 1e-6);
    }
}

#[test]
fn corners_are_not_made_one_where_that_makes_a_solid_touch_itself() {
    // A 10 mm cube with one corner pushed in to 0.004 mm from another: 333.4 mm³. The surface folds
    // there, and its corners were made one, which gave an edge four facets: 666.667 came back.
    let (mut points, triangles) = cube([0, 0, 0], &[2]);
    points[7] = [10.0, 0.0, 0.004];
    let r = repaired(&points, &triangles);
    assert_eq!(r.report.corners_merged, 0, "{:?}", r.report);
    assert_solid(&r, 333.4, 1e-6);
}

fn repaired_parts(parts: &[(Vec<V3>, Vec<Tri>)]) -> Repaired {
    let (points, triangles) = together(parts);
    repaired(&points, &triangles)
}

#[test]
fn round_solids_that_touch_along_a_line_are_still_closed() {
    // Two cylinders side by side, and two bores, of 24 sides each. The edge they share can lose
    // two facets: 0.367 mm³ of the 776.457 and 903.543 by hand, where the 24 sides leave out 8.9
    // of the circles' 785.398. Exactly on one line, a millionth of a millimetre from it, which
    // Convert Mesh takes for the line, and without a facet at the edge. Of three in a row the
    // middle one is on the line with one and a hair from the other: both lines are repaired, as
    // the middle one cannot be held out of one alone.
    let left = || bar(24, 1.0, 0.0);
    let block = || cuboid([-12.0, -7.0, 0.0], [12.0, 7.0, 5.0]);
    for (name, parts, volume) in [
        ("cylinders", vec![left(), bar(24, -1.0, 0.0)], 776.0897),
        ("a hair apart", vec![left(), bar(24, -1.0, 1e-6)], 776.0897),
        (
            "three in a row",
            vec![bar(24, 1.0, -10.0005), left(), bar(24, -1.0, 1e-6)],
            1163.953,
        ),
        (
            "a facet missing",
            vec![left(), without(bar(24, -1.0, 0.0), 26)],
            776.0897,
        ),
        // 2.521 mm³ came back for 778.937: the whole bar was turned with its first facet.
        (
            "the first facet the other way round",
            vec![with_turned(left(), 0), bar(36, -1.0, 0.0)],
            778.5698,
        ),
        (
            "bores",
            vec![block(), inside_out(left()), inside_out(bar(24, -1.0, 0.0))],
            903.9103,
        ),
    ] {
        let r = repaired_parts(&parts);
        assert!(r.report.closed(), "{name}: {:?}", r.report);
        assert_solid(&r, volume, 1e-3);
    }

    // Three of 12 sides in a row: 0.7 % would go from the middle one at each of its two lines.
    // And two, one of them inside out.
    let twelve = |to: f64, at: f64| bar(12, to, at);
    for (name, parts, edges) in [
        (
            "three of 12 sides",
            vec![twelve(1.0, -10.0), twelve(1.0, 0.0), twelve(-1.0, 0.0)],
            2,
        ),
        (
            "one inside out",
            vec![left(), inside_out(bar(24, -1.0, 0.0))],
            1,
        ),
    ] {
        let r = repaired_parts(&parts).report;
        assert!(!r.closed(), "{name}: {r:?}");
        assert_eq!((r.crowded_edges, r.open_edges), (edges, 0), "{name}: {r:?}");
    }
}

#[test]
fn facets_round_an_edge_are_read_in_order_without_the_walls() {
    // Facets on the edge from corner 0 to corner 1, by where their third corner lies round it
    // and whether they run from 0 to 1.
    let read = |facets: &[([f64; 2], bool)]| -> Option<Vec<(usize, bool)>> {
        let mut points = vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]];
        let mut on = Vec::new();
        for (number, ([x, y], forth)) in facets.iter().enumerate() {
            let c = u32::try_from(points.len()).unwrap();
            points.push([*x, *y, 3.0]);
            on.push((number, if *forth { [0, 1, c] } else { [1, 0, c] }));
        }
        let round = round_edge(&points, (0, 1), &on)?;
        Some(round.iter().map(|(n, way, _)| (*n, *way)).collect())
    };
    let (east, north, west, south) = ([10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]);
    assert_eq!(
        read(&[(east, true), (west, true), (north, false), (south, false)]),
        Some(vec![(3, false), (0, true), (2, false), (1, true)])
    );
    // Two that lie on one another to a millionth, run opposite ways and are left out, beside the
    // first and across from it, where the turn ends.
    let hair = |[x, y]: [f64; 2]| [x, y + 1e-6];
    let under = |[x, y]: [f64; 2]| [x, y - 1e-6];
    assert_eq!(
        read(&[
            (east, true),
            (hair(east), false),
            (north, true),
            (south, false)
        ]),
        Some(vec![(3, false), (2, true)])
    );
    assert_eq!(
        read(&[
            (east, true),
            (hair(west), true),
            (under(west), false),
            (north, false)
        ]),
        Some(vec![(0, true), (3, false)])
    );
    // Two that run the same way say nothing, nor does a facet no higher than a weld.
    assert_eq!(
        read(&[(east, true), (hair(east), true), (north, false)]),
        None
    );
    assert_eq!(
        read(&[(east, true), (hair(west), true), (under(west), true)]),
        None
    );
    assert_eq!(
        read(&[(east, true), ([0.0005, 0.0], false), (north, false)]),
        None
    );
}

/// A closed prism of `sides` round a circle of `radius` (mm) from z = 0 to `height`, facing out;
/// each cap is a fan about its centre. The bottom cap's triangles come first.
fn cylinder(sides: u32, radius: f64, height: f64) -> (Vec<V3>, Vec<Tri>) {
    let mut points = vec![[0.0, 0.0, 0.0], [0.0, 0.0, height]];
    for i in 0..sides {
        let a = std::f64::consts::TAU * f64::from(i) / f64::from(sides);
        points.push([radius * det::cos(a), radius * det::sin(a), 0.0]);
        points.push([radius * det::cos(a), radius * det::sin(a), height]);
    }
    let low = |i: u32| 2 + 2 * (i % sides);
    let high = |i: u32| 3 + 2 * (i % sides);
    let mut triangles = Vec::new();
    for i in 0..sides {
        triangles.push([0, low(i + 1), low(i)]);
    }
    for i in 0..sides {
        triangles.push([1, high(i), high(i + 1)]);
        triangles.push([low(i), low(i + 1), high(i + 1)]);
        triangles.push([low(i), high(i + 1), high(i)]);
    }
    (points, triangles)
}

/// A closed sphere of `radius` (mm) about the origin in `rings` bands of `segments` facets,
/// facing out. The first `segments` triangles are the fan round the south pole.
fn sphere(rings: u32, segments: u32, radius: f64) -> (Vec<V3>, Vec<Tri>) {
    let mut points = vec![[0.0, 0.0, -radius], [0.0, 0.0, radius]];
    for r in 1..rings {
        let polar = std::f64::consts::PI * f64::from(r) / f64::from(rings);
        for s in 0..segments {
            let a = std::f64::consts::TAU * f64::from(s) / f64::from(segments);
            points.push([
                radius * det::sin(polar) * det::cos(a),
                radius * det::sin(polar) * det::sin(a),
                -radius * det::cos(polar),
            ]);
        }
    }
    let at = |r: u32, s: u32| 2 + (r - 1) * segments + s % segments;
    let mut triangles = Vec::new();
    for s in 0..segments {
        triangles.push([0, at(1, s + 1), at(1, s)]);
    }
    for r in 1..rings - 1 {
        for s in 0..segments {
            triangles.push([at(r, s), at(r, s + 1), at(r + 1, s + 1)]);
            triangles.push([at(r, s), at(r + 1, s + 1), at(r + 1, s)]);
        }
    }
    for s in 0..segments {
        triangles.push([1, at(rings - 1, s), at(rings - 1, s + 1)]);
    }
    (points, triangles)
}

/// The volume `triangles` hold, in mm³, measured from their own first corner: no copy of
/// `points`, and no digits lost to a far origin.
fn volume(points: &[V3], triangles: &[Tri]) -> f64 {
    let at = |i: u32| points.get(i as usize).copied().unwrap_or([0.0; 3]);
    let Some(o) = triangles.first().map(|t| at(t[0])) else {
        return 0.0;
    };
    triangles
        .iter()
        .map(|t| {
            let [p, q, r] = t.map(|i| sub(at(i), o));
            dot(p, cross(q, r))
        })
        .sum::<f64>()
        / 6.0
}

/// The records [`split_at_corners`] makes when it splits `whole` along its side between `a`
/// and `b` at the corners `on` (in order from `a`): the fan from the third corner, each piece
/// beside `whole`, running round as it does.
fn split_records(whole: Tri, a: u32, b: u32, on: &[u32]) -> Vec<(Tri, Tri)> {
    let Some(i) = (0..3).find(|i| {
        let (x, y) = (whole[*i], whole[(*i + 1) % 3]);
        (x, y) == (a, b) || (x, y) == (b, a)
    }) else {
        return Vec::new();
    };
    let (from, to, apex) = (whole[i], whole[(i + 1) % 3], whole[(i + 2) % 3]);
    let mut corners: Vec<u32> = on.to_vec();
    if from != a {
        corners.reverse();
    }
    corners.push(to);
    let mut out = Vec::new();
    let mut at = from;
    for c in corners {
        out.push((whole, [at, c, apex]));
        at = c;
    }
    out
}

/// Each facet's corners from its smallest corner on, in their cyclic order: two facets with
/// one winding have one key, so comparing keys compares how every facet is turned.
fn windings(triangles: &[Tri]) -> Vec<Tri> {
    triangles
        .iter()
        .map(|t| {
            let first = (0..3).min_by_key(|i| t[*i]).unwrap_or(0);
            [t[first], t[(first + 1) % 3], t[(first + 2) % 3]]
        })
        .collect()
}

fn repaired(points: &[V3], triangles: &[Tri]) -> Repaired {
    repair(points, triangles, NEVER).unwrap()
}

/// The repaired mesh is closed, faces out and holds `expected` mm³.
fn assert_solid(r: &Repaired, expected: f64, within: f64) {
    assert!(r.report.closed(), "{:?}", r.report);
    assert!(shown_closed(&r.mesh), "{:?}", r.report);
    let v = r.mesh.volume_mm3();
    assert!(
        (v - expected).abs() <= within,
        "volume {v}, expected {expected} ± {within}"
    );
}

#[test]
fn a_closed_mesh_comes_back_as_it_was() {
    let (points, triangles) = cuboid([0.0; 3], [10.0, 20.0, 30.0]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 6000.0, 1e-9);
    assert_eq!(
        r.report,
        RepairReport {
            triangles_before: 12,
            triangles_after: 12,
            ..RepairReport::default()
        }
    );
}

#[test]
fn a_missing_face_is_filled_flat_with_two_triangles() {
    let (points, mut triangles) = cuboid([0.0; 3], [10.0, 10.0, 10.0]);
    triangles.drain(2..4);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(
        (
            r.report.holes_filled,
            r.report.triangles_added,
            r.report.triangles_after
        ),
        (1, 2, 12)
    );
}

#[test]
fn a_missing_cap_is_filled_in_its_plane_and_the_rest_keeps_its_place() {
    for sides in [5, 24, 96] {
        let (points, triangles) = cylinder(sides, 8.0, 15.0);
        let whole = volume(&points, &triangles);
        let open = triangles[sides as usize..].to_vec();
        let r = repaired(&points, &open);
        assert_solid(&r, whole, whole * 1e-12);
        assert_eq!(r.report.holes_filled, 1);
        assert_eq!(
            r.report.triangles_added,
            sides as usize - 2,
            "the cap's own corners, no new ones"
        );
        // The facets the fill added (those over corners no facet given has) all lie in the
        // cap's plane.
        let sorted = |t: &Tri| {
            let mut c = t.map(|i| r.mesh.positions[i as usize].map(f64::to_bits));
            c.sort_unstable();
            c
        };
        let given: BTreeSet<[[u64; 3]; 3]> = open
            .iter()
            .map(|t| {
                let mut c = t.map(|i| points[i as usize].map(f64::to_bits));
                c.sort_unstable();
                c
            })
            .collect();
        let added: Vec<&Tri> = r
            .mesh
            .triangles
            .iter()
            .filter(|t| !given.contains(&sorted(t)))
            .collect();
        assert_eq!(added.len(), sides as usize - 2);
        for t in added {
            let z = t.map(|i| r.mesh.positions[i as usize][2]);
            assert!(z.iter().all(|z| *z == 0.0), "{z:?}");
        }
        // No corner moved.
        for p in &r.mesh.positions {
            assert!(
                points.iter().any(|q| q == p),
                "{p:?} is not a corner of the mesh given"
            );
        }
    }
}

#[test]
fn a_hole_too_large_for_the_optimal_fill_is_filled_ear_by_ear() {
    let sides = MOST_OPTIMAL as u32 + 100;
    let (points, triangles) = cylinder(sides, 40.0, 5.0);
    let whole = volume(&points, &triangles);
    let r = repaired(&points, &triangles[sides as usize..]);
    assert_solid(&r, whole, whole * 1e-12);
    assert_eq!(r.report.triangles_added, sides as usize - 2);
}

#[test]
fn a_hole_in_a_curved_surface_is_filled_close_to_it() {
    let (points, triangles) = sphere(24, 32, 10.0);
    let whole = volume(&points, &triangles);
    // The south pole's fan and the band above it gone: a hole of 32 edges on a curved rim.
    let open = triangles[32 + 64..].to_vec();
    let r = repaired(&points, &open);
    // The fill spans the hole: it leaves out at most the spherical cap it stands for.
    let h = 10.0 * (1.0 - det::cos(std::f64::consts::TAU / 24.0));
    let cap = std::f64::consts::PI * h * h * (30.0 - h) / 3.0;
    assert_solid(&r, whole, cap);
    assert_eq!(r.report.holes_filled, 1);
}

#[test]
fn turned_doubled_and_split_corners_are_put_right() {
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0, 10.0, 10.0]);
    // Two facets turned inside out, one facet given twice.
    for t in [1, 7] {
        triangles[t].swap(1, 2);
    }
    triangles.push(triangles[4]);
    // The top's corners written again, a fraction of a micrometre off, for its two facets.
    let base = points.len() as u32;
    for i in 4..8 {
        let p = points[i];
        points.push([p[0] + 3e-4, p[1] - 2e-4, p[2] + 1e-4]);
    }
    triangles[2] = [base, base + 1, base + 2];
    triangles[3] = [base, base + 2, base + 3];
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-2);
    assert_eq!(r.report.triangles_after, 12);
}

#[test]
fn a_fin_of_two_facets_that_face_each_other_goes() {
    // round_maze_simple_master.stl (#22922): a closed mesh with one sliver given twice, the two
    // copies facing each other, so two edges have four triangles.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0, 10.0, 10.0]);
    points.push([5.0, 5.0, 10.0]);
    triangles.push([4, 5, 8]);
    triangles.push([4, 8, 5]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
}

#[test]
fn loose_open_debris_goes_and_a_small_closed_part_stays() {
    let (mut points, mut triangles) = cuboid([0.0; 3], [100.0, 100.0, 100.0]);
    let (small, small_triangles) = cuboid([200.0, 0.0, 0.0], [201.0, 1.0, 1.0]);
    let base = points.len() as u32;
    points.extend(small);
    triangles.extend(small_triangles.iter().map(|t| t.map(|i| i + base)));
    // A stray facet and a stray strip of two, apart from both.
    let base = points.len() as u32;
    points.extend([
        [300.0, 0.0, 0.0],
        [301.0, 0.0, 0.0],
        [300.0, 1.0, 0.0],
        [310.0, 0.0, 0.0],
        [311.0, 0.0, 0.0],
        [311.0, 0.0, 1.0],
        [310.0, 0.0, 1.0],
    ]);
    triangles.push([base, base + 1, base + 2]);
    triangles.push([base + 3, base + 4, base + 5]);
    triangles.push([base + 3, base + 5, base + 6]);
    // The stray facet goes. The strip is flat to within rounding: whether it encloses anything
    // cannot be told, so it stays, open, and is reported rather than taken out.
    let r = repaired(&points, &triangles);
    assert!(!r.report.closed());
    assert_eq!(
        (
            r.report.triangles_after,
            r.report.pieces_removed,
            r.report.sheets_left_open
        ),
        (26, 1, 1)
    );
    // Without the strip, the mesh closes: the two boxes, and the stray facet gone.
    triangles.truncate(triangles.len() - 2);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1e6 + 1.0, 1e-6);
    assert_eq!(r.report.triangles_after, 24);
}

#[test]
fn a_cavity_stays_a_cavity_when_its_hole_is_filled() {
    let (mut points, mut triangles) = cuboid([0.0; 3], [30.0, 30.0, 30.0]);
    let (inner, inner_triangles) = cuboid([10.0; 3], [20.0; 3]);
    let base = points.len() as u32;
    points.extend(inner);
    // The cavity's skin looks into it, and one of its faces is missing.
    triangles.extend(
        inner_triangles
            .iter()
            .skip(2)
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    let r = repaired(&points, &triangles);
    assert_solid(&r, 27000.0 - 1000.0, 1e-9);
    assert_eq!(r.report.holes_filled, 1);
}

#[test]
fn a_needle_given_looking_in_inside_a_void_is_a_solid_and_inside_material_a_cavity() {
    // A review case on #26759: the box with a cavity whose missing face is filled (above),
    // and a needle given inside out, whose short edge is within the weld (so it is held and
    // put back after the fill). In the cavity's void (at 14, 14, 14) it lies inside two shells,
    // the box and the cavity, so in space: it is a solid, turned out, and adds its volume. In
    // the box's material (at 3, 3, 3) it lies inside one shell: it stays a cavity, and takes
    // its volume away. Before, a shell given looking in stayed so once it lay inside any shell,
    // so the needle in the void was kept looking in, and its volume taken away.
    for (at, solid) in [([14.0, 14.0, 14.0], true), ([3.0, 3.0, 3.0], false)] {
        let (mut points, mut triangles) = cuboid([0.0; 3], [30.0, 30.0, 30.0]);
        let (inner, inner_triangles) = cuboid([10.0; 3], [20.0; 3]);
        let base = points.len() as u32;
        points.extend(inner);
        triangles.extend(
            inner_triangles
                .iter()
                .skip(2)
                .map(|&[a, b, c]| [a + base, c + base, b + base]),
        );
        let (needle_points, needle_triangles) = needle(0.0005);
        let whole = volume(&needle_points, &needle_triangles);
        assert!(whole > 0.0);
        let base = points.len() as u32;
        points.extend(
            needle_points
                .iter()
                .map(|p| [p[0] + at[0], p[1] + at[1], p[2] + at[2]]),
        );
        triangles.extend(
            needle_triangles
                .iter()
                .map(|&[a, b, c]| [a + base, c + base, b + base]),
        );
        let r = repaired(&points, &triangles);
        let expected = if solid {
            27000.0 - 1000.0 + whole
        } else {
            27000.0 - 1000.0 - whole
        };
        assert_solid(&r, expected, 1e-9);
    }
}

#[test]
fn a_needle_given_looking_in_inside_two_solids_one_in_the_other_stays_a_cavity() {
    // A review case on #26759: a box (0 to 30 mm) and a smaller box inside it (5 to 25 mm),
    // both given looking out (two solids, one in the other), and a needle given inside out,
    // held by the weld, at (14, 14, 14): inside both, so in material twice over. The winding
    // of the shells round it is 2, so it stays a cavity and takes its volume away. By the
    // parity of the shells round it (two, so in space) it was turned out and added its volume.
    let (mut points, mut triangles) = cuboid([0.0; 3], [30.0; 3]);
    let (inner, inner_triangles) = cuboid([5.0; 3], [25.0; 3]);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(inner_triangles.iter().map(|t| t.map(|c| c + base)));
    let (needle_points, needle_triangles) = needle(0.0005);
    let whole = volume(&needle_points, &needle_triangles);
    assert!(whole > 0.0);
    let base = points.len() as u32;
    points.extend(
        needle_points
            .iter()
            .map(|p| [p[0] + 14.0, p[1] + 14.0, p[2] + 14.0]),
    );
    triangles.extend(
        needle_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    let r = repaired(&points, &triangles);
    assert_solid(&r, 27000.0 + 8000.0 - whole, 1e-9);
}

#[test]
fn a_needle_given_looking_in_inside_a_cube_and_an_octahedron_of_one_size_stays_a_cavity() {
    // A review case on #26759: a cube (0 to 30 mm) and an octahedron with the same bounds
    // (its corners at the cube's face centres), both given looking out, and a needle given
    // inside out, held by the weld, at (14, 14, 14), inside both. The two holders have one
    // size, so neither is told to lie right round the other, and each is read: both look out,
    // so the winding round the needle is 2, material, and it stays a cavity. Taken to
    // alternate (two shells, so space), it was turned out and added its volume.
    let (mut points, mut triangles) = cuboid([0.0; 3], [30.0; 3]);
    let base = points.len() as u32;
    points.extend([
        [30.0, 15.0, 15.0],
        [0.0, 15.0, 15.0],
        [15.0, 30.0, 15.0],
        [15.0, 0.0, 15.0],
        [15.0, 15.0, 30.0],
        [15.0, 15.0, 0.0],
    ]);
    let mut octahedron: Vec<Tri> = Vec::new();
    for (x, y) in [(0, 2), (2, 1), (1, 3), (3, 0)] {
        octahedron.push([x, y, 4]);
        octahedron.push([y, x, 5]);
    }
    let mut octahedron: Vec<Tri> = octahedron.iter().map(|t| t.map(|c| c + base)).collect();
    if volume(&points, &octahedron) < 0.0 {
        for t in &mut octahedron {
            t.swap(1, 2);
        }
    }
    let solid = volume(&points, &octahedron);
    assert!((solid - 4500.0).abs() < 1e-9, "{solid}");
    triangles.extend(&octahedron);
    let (needle_points, needle_triangles) = needle(0.0005);
    let whole = volume(&needle_points, &needle_triangles);
    assert!(whole > 0.0);
    let base = points.len() as u32;
    points.extend(
        needle_points
            .iter()
            .map(|p| [p[0] + 14.0, p[1] + 14.0, p[2] + 14.0]),
    );
    triangles.extend(
        needle_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    let r = repaired(&points, &triangles);
    assert_solid(&r, 27000.0 + 4500.0 - whole, 1e-9);
}

#[test]
fn shells_round_a_shell_are_placed_before_it_in_any_order() {
    // A review case on #26759: a cube (0 to 30 mm) given looking in, an octahedron with the
    // same bounds given looking out, and a 2 mm cube inside both given looking in. The big cube
    // lies inside no shell, so it is turned out; the octahedron lies inside it and stays out;
    // the small cube lies inside both, of one size, so both are placed before it and their
    // ways summed: 2, material, so it stays a cavity, whichever shell comes first. Read before
    // the big cube was placed, its way was not known, and two shells taken to alternate made
    // the small cube a solid when it came first.
    let (mut points, big) = cuboid([0.0; 3], [30.0; 3]);
    let base = points.len() as u32;
    points.extend([
        [30.0, 15.0, 15.0],
        [0.0, 15.0, 15.0],
        [15.0, 30.0, 15.0],
        [15.0, 0.0, 15.0],
        [15.0, 15.0, 30.0],
        [15.0, 15.0, 0.0],
    ]);
    let mut octahedron: Vec<Tri> = Vec::new();
    for (x, y) in [(0, 2), (2, 1), (1, 3), (3, 0)] {
        octahedron.push([x + base, y + base, 4 + base]);
        octahedron.push([y + base, x + base, 5 + base]);
    }
    if volume(&points, &octahedron) < 0.0 {
        for t in &mut octahedron {
            t.swap(1, 2);
        }
    }
    let (small_points, small) = cuboid([14.0; 3], [16.0; 3]);
    let base = points.len() as u32;
    points.extend(small_points);
    let small: Vec<Tri> = small.iter().map(|t| t.map(|c| c + base)).collect();
    let flip = |t: &Tri| [t[0], t[2], t[1]];
    let expected = 27000.0 + 4500.0 - 8.0;
    for small_first in [true, false] {
        let mut given: Vec<Tri> = Vec::new();
        if small_first {
            given.extend(small.iter().map(flip));
        }
        given.extend(big.iter().map(flip));
        given.extend(&octahedron);
        if !small_first {
            given.extend(small.iter().map(flip));
        }
        let mut tris = given.clone();
        by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
        let v = volume(&points, &tris);
        assert!(
            (v - expected).abs() < 1e-9,
            "small cube first {small_first}: {v} vs {expected}"
        );
    }
}

#[test]
fn a_fill_over_a_split_facet_s_corners_does_not_take_its_vote() {
    // A review case on #26759: a flat tetrahedron A-B-C-M in a box, M 0.7 µm off the edge A-B
    // and off the plane of A-B-C. The facet A-B-C was given and split at M into A-M-C and
    // M-B-C, which run its way; a facet over A-B-C is laid again (a hole's fill), the other
    // way round. The given facet votes through its pieces alone: they run the way the shell
    // looks out, so it stays a solid. Read off the new facet over its corners, the vote was
    // the other way, and the tetrahedron was made a cavity.
    let (mut points, box_tris) = cuboid([-5.0; 3], [15.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, m) = (base, base + 1, base + 2, base + 3);
    points.extend([
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [5.0, 0.0007, 0.0007],
    ]);
    let mut tetra = vec![[a, b, c], [a, m, b], [b, m, c], [c, m, a]];
    if volume(&points, &tetra) < 0.0 {
        for t in &mut tetra {
            t.swap(1, 2);
        }
    }
    let solid = volume(&points, &tetra);
    // The facet given over A-B-C runs against the face the shell has there now (the fill),
    // so its pieces run with the faces A-M-C and M-B-C of the shell.
    let fill = tetra[0];
    let given_abc = [fill[0], fill[2], fill[1]];
    let splits = split_records(given_abc, a, b, &[m]);
    for (_, piece) in &splits {
        assert!(
            tetra.iter().any(|t| sorted_tri(*t) == sorted_tri(*piece)
                && runs_forward(*t) == runs_forward(*piece)),
            "{piece:?} runs with the shell"
        );
    }
    let mut given = box_tris.clone();
    given.push(given_abc);
    let mut tris = box_tris.clone();
    tris.extend(&tetra);
    by_nesting(&points, &mut tris, &given, &splits, NEVER).unwrap();
    let v = volume(&points, &tris);
    let expected = 8000.0 + solid;
    assert!((v - expected).abs() < 1e-9, "{v} vs {expected}");
}

#[test]
fn two_shells_on_one_surface_keep_the_way_they_were_given_in_either_order() {
    // A review case on #26759: two cubes over the same corners' places (each its own
    // corners), both given looking in. Each lies round the other, so neither can be placed,
    // and each keeps the way it was given, whichever is looked at first. Taking the first
    // one met again as placed, looking in, turned the other out.
    for order in [false, true] {
        let (mut points, first) = cuboid([0.0; 3], [10.0; 3]);
        let (second_points, second) = cuboid([0.0; 3], [10.0; 3]);
        let base = points.len() as u32;
        points.extend(second_points);
        let second: Vec<Tri> = second.iter().map(|t| t.map(|c| c + base)).collect();
        let flip = |t: &Tri| [t[0], t[2], t[1]];
        let mut given: Vec<Tri> = Vec::new();
        if order {
            given.extend(second.iter().map(flip));
            given.extend(first.iter().map(flip));
        } else {
            given.extend(first.iter().map(flip));
            given.extend(second.iter().map(flip));
        }
        let mut tris = given.clone();
        by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
        assert!(tris == given, "a cube was turned (second first {order})");
    }
}

#[test]
fn a_closed_cavity_stays_a_cavity() {
    // Every edge has two facets, so the cavity is a closed shell of its own, looking into it.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let (inner, inner_triangles) = cuboid([3.0; 3], [7.0; 3]);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    assert!((volume(&points, &triangles) - 936.0).abs() < 1e-9);
    assert_solid(&repaired(&points, &triangles), 1000.0 - 64.0, 1e-9);
}

#[test]
fn a_bore_given_as_a_second_shell_stays_a_bore() {
    // A tube as an outer prism and an inner one looking in, their caps in the same planes and
    // their cap fans sharing the two centre corners: two shells that touch at a point.
    let (mut points, mut triangles) = cylinder(64, 5.0, 10.0);
    let (inner, inner_triangles) = cylinder(64, 3.0, 10.0);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    let given = volume(&points, &triangles);
    assert!(given > 0.0);
    assert_solid(&repaired(&points, &triangles), given, 1e-6);
}

#[test]
fn a_bore_whose_cap_centres_round_off_its_plane_stays_a_bore() {
    // CodeRabbit's case: the tube above moved 0.7 mm up. The caps still share their planes, but
    // a bore cap facet's centre, (0.7 + 0.7 + 0.7) / 3, rounds a hair below the bottom plane,
    // and a ray up from there enters and leaves the outer prism: it reads outside. Such a
    // centre is not used; a side wall's centre places the bore inside, and it stays a bore.
    let (mut points, mut triangles) = cylinder(64, 5.0, 10.0);
    let (inner, inner_triangles) = cylinder(64, 3.0, 10.0);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    for p in &mut points {
        p[2] += 0.7;
    }
    let given = volume(&points, &triangles);
    assert!(given > 0.0);
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert_eq!(volume(&points, &tris), given);
    assert_solid(&repaired(&points, &triangles), given, 1e-6);
}

#[test]
fn a_bore_a_hair_off_zero_is_placed_by_centres_on_its_caps_as_given() {
    // CodeRabbit's case: the bore above moved up 0.7 * 2^-266 mm instead (exactly the same
    // rounding, scaled), so its bottom caps lie below 1e-80 mm. Snapped, a bottom cap's centre
    // lies on its cap; as given, it rounds a hair below it, and a ray up from there reads
    // outside the outer prism. The centre is checked in the corners as given, the way it is
    // read, so it is not used, and the bore stays a bore.
    let (mut points, mut triangles) = cylinder(64, 5.0, 10.0);
    let (inner, inner_triangles) = cylinder(64, 3.0, 10.0);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    let up = 0.7 * f64::from_bits((1023 - 266) << 52);
    for p in &mut points {
        p[2] += up;
    }
    let given = volume(&points, &triangles);
    assert!(given > 0.0);
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert!(tris == triangles, "the bore was turned out");
}

#[test]
fn a_cancel_after_the_last_reading_is_seen_before_the_mesh_returns() {
    // A box with a cavity given looking in: the cavity is read once and kept, in far fewer
    // than 4,096 units, so the cancel is asked twice: once before the shells are read, and
    // once after the last reading, before the turned mesh returns. A cancel asked for only
    // then still stops the pass.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let (inner, inner_triangles) = cuboid([3.0; 3], [7.0; 3]);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    let polls = std::cell::Cell::new(0u64);
    let counting = || {
        polls.set(polls.get() + 1);
        false
    };
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &triangles, &[], &counting).unwrap();
    assert_eq!(polls.get(), 2);
    let asked = std::cell::Cell::new(0u64);
    let cancel_at_last = || {
        asked.set(asked.get() + 1);
        asked.get() >= 2
    };
    let mut tris = triangles.clone();
    assert_eq!(
        by_nesting(&points, &mut tris, &triangles, &[], &cancel_at_last),
        Err(RepairError::Cancelled)
    );
}

#[test]
fn an_inside_out_outer_shell_is_turned_and_a_nested_shell_keeps_its_way() {
    // The outer box given inside out, its cavity rightly looking in: the box is turned, the
    // cavity kept.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    for t in &mut triangles {
        t.swap(1, 2);
    }
    let (inner, inner_triangles) = cuboid([3.0; 3], [7.0; 3]);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|&[a, b, c]| [a + base, c + base, b + base]),
    );
    assert_solid(&repaired(&points, &triangles), 1000.0 - 64.0, 1e-9);
    // A box given looking out inside another is material over material, as it is without the
    // repair.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let (inner, inner_triangles) = cuboid([3.0; 3], [7.0; 3]);
    let base = points.len() as u32;
    points.extend(inner);
    triangles.extend(inner_triangles.iter().map(|t| t.map(|i| i + base)));
    assert_solid(&repaired(&points, &triangles), 1000.0 + 64.0, 1e-9);
}

#[test]
fn two_holes_that_touch_at_a_corner_are_filled_as_two() {
    // The top of a box in four squares round its centre: two opposite squares are gone, so two
    // holes of four edges meet at the centre and nowhere else.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0, 10.0, 10.0]);
    triangles.drain(2..4);
    points.extend([
        [5.0, 5.0, 10.0],
        [5.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [5.0, 10.0, 10.0],
        [0.0, 5.0, 10.0],
    ]);
    let (centre, front, right, back, left) = (8, 9, 10, 11, 12);
    // The square from x 5 to 10, y 0 to 5, and the one from x 0 to 5, y 5 to 10.
    triangles.extend([
        [front, 5, right],
        [front, right, centre],
        [left, centre, back],
        [left, back, 7],
    ]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(r.report.holes_filled, 2);
}

#[test]
fn a_lone_sheet_is_not_closed_onto_its_own_back() {
    // Two facets alone bound no material: filling their rim would give them a back of the
    // same shape and a "solid" of no volume. The sheet stays open, and is counted.
    let points = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [5.0, 0.0, 0.0],
    ];
    let r = repaired(&points, &[[0, 1, 2], [1, 3, 2]]);
    assert!(!r.report.closed());
    assert_eq!(
        (
            r.report.open_edges,
            r.report.holes_filled,
            r.report.triangles_after
        ),
        (4, 0, 2)
    );
    // A flat square of two facets: its fill over the other diagonal would be a back of the same
    // shape. It is not kept, and the hole is reported as a lone sheet's rim.
    let square = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let r = repaired(&square, &[[0, 1, 2], [0, 2, 3]]);
    assert!(!r.report.closed());
    assert_eq!(
        (
            r.report.holes_filled,
            r.report.triangles_after,
            r.report.sheets_left_open
        ),
        (0, 2, 1)
    );
    // The same in a tilted plane, far from the origin: its corners are in the plane only up
    // to rounding, and it is still a sheet.
    let tilt = |[x, y, _]: [f64; 3]| {
        let (u, v) = ([0.6, 0.0, 0.8], [0.48, 0.6, -0.36]);
        [
            1_000.0 + x * u[0] + y * v[0],
            -2_000.0 + x * u[1] + y * v[1],
            3_000.0 + x * u[2] + y * v[2],
        ]
    };
    let r = repaired(&points.map(tilt), &[[0, 1, 2], [1, 3, 2]]);
    assert!(!r.report.closed());
    assert_eq!(
        (
            r.report.holes_filled,
            r.report.triangles_after,
            r.report.sheets_left_open
        ),
        (0, 2, 1)
    );
}

#[test]
fn malformed_input_and_cancelling_are_refused() {
    let (points, triangles) = cuboid([0.0; 3], [1.0; 3]);
    assert_eq!(
        repair(&points, &[], NEVER).unwrap_err(),
        RepairError::Invalid
    );
    assert_eq!(
        repair(&points, &[[0, 1, 99]], NEVER).unwrap_err(),
        RepairError::Invalid
    );
    let mut bad = points.clone();
    bad[3][1] = f64::NAN;
    assert_eq!(
        repair(&bad, &triangles, NEVER).unwrap_err(),
        RepairError::Invalid
    );
    assert_eq!(
        repair(&points, &triangles, &|| true).unwrap_err(),
        RepairError::Cancelled
    );
    assert_eq!(
        repair(&points, &vec![[0, 1, 2]; MOST_TRIANGLES + 1], NEVER).unwrap_err(),
        RepairError::Limit
    );
}

#[test]
fn loops_part_where_a_corner_has_two_ways_on() {
    // A figure of eight through corner 0: 0→1→2→0 and 0→3→4→0.
    let onward = BTreeMap::from([
        (0, vec![1, 3]),
        (1, vec![2]),
        (2, vec![0]),
        (3, vec![4]),
        (4, vec![0]),
    ]);
    let (mut found, dead) = loops(onward);
    assert!(dead.is_empty());
    for l in &mut found {
        let least = l
            .iter()
            .enumerate()
            .min_by_key(|(_, c)| **c)
            .map_or(0, |(i, _)| i);
        l.rotate_left(least);
    }
    found.sort();
    assert_eq!(found, vec![vec![0, 1, 2], vec![0, 3, 4]]);
}

/// A check on a real file named by `REPAIR_STL`: `cargo test --release ... -- --ignored`.
/// No facet of the mesh is thinner than [`SLIVER`].
fn assert_no_slivers(mesh: &Mesh) {
    for t in &mesh.triangles {
        assert!(
            sliver(&mesh.positions, *t).is_none(),
            "sliver {t:?} left in the mesh"
        );
    }
}

/// A 10 mm cube whose top front edge (from corner 4 to corner 5) has an extra corner at `along`
/// (0 to 1) on it: the top meets that corner, the front does not, and a facet of no area from
/// 4 to 5 to the extra corner closes the gap, as some exports leave it.
fn cube_with_a_flat_facet(along: f64) -> (Vec<V3>, Vec<Tri>) {
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.push([10.0 * along, 0.0, 10.0]);
    // The top's [4, 5, 6] becomes [4, 8, 6] and [8, 5, 6].
    triangles.retain(|t| *t != [4, 5, 6]);
    triangles.extend([[4, 8, 6], [8, 5, 6], [4, 5, 8]]);
    (points, triangles)
}

#[test]
fn a_facet_of_no_area_on_an_edge_goes_and_the_edge_is_split_at_its_corner() {
    let (points, triangles) = cube_with_a_flat_facet(0.5);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_no_slivers(&r.mesh);
    assert_eq!(r.report.slivers_removed, 1, "{:?}", r.report);
    assert_eq!(
        r.report.corners_merged, 0,
        "no corner moves: {:?}",
        r.report
    );
}

#[test]
fn a_needle_of_two_corners_microns_apart_is_collapsed() {
    // The extra corner lies 5 µm from corner 4.
    let (points, triangles) = cube_with_a_flat_facet(0.0005);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_no_slivers(&r.mesh);
    assert_eq!(
        r.mesh.triangles.len(),
        12,
        "the cube as it was: {:?}",
        r.report
    );
}

#[test]
fn a_surface_folded_back_on_itself_in_its_plane_is_laid_flat_and_keeps_its_shape() {
    // The top of a 10 mm cube as a fan about a corner pushed out past its right edge: the fan's
    // facet on that edge looks down, under the others.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.push([15.0, 5.0, 10.0]);
    triangles.retain(|t| *t != [4, 5, 6] && *t != [4, 6, 7]);
    triangles.extend([[4, 5, 8], [5, 6, 8], [6, 7, 8], [7, 4, 8]]);
    assert!(volume(&points, &triangles) > 999.0);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(r.report.folds_laid_flat, 1, "{:?}", r.report);
    let top: Vec<&Tri> = r
        .mesh
        .triangles
        .iter()
        .filter(|t| t.iter().all(|c| r.mesh.positions[*c as usize][2] == 10.0))
        .collect();
    assert_eq!(top.len(), 2, "the top laid as two facets: {top:?}");
    for t in top {
        assert!(area_vector(&r.mesh.positions, t[0], t[1], t[2])[2] > 0.0);
    }
}

#[test]
fn the_facets_of_a_fold_laid_flat_are_held_to_the_work_limit() {
    // The cube of the test above, its folded top laid again within the limit and one unit past it.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.push([15.0, 5.0, 10.0]);
    triangles.retain(|t| *t != [4, 5, 6] && *t != [4, 6, 7]);
    triangles.extend([[4, 5, 8], [5, 6, 8], [6, 7, 8], [7, 4, 8]]);
    let laid = |spent: u64| {
        let (mut tris, mut splits, mut work) = (triangles.clone(), Vec::new(), spent);
        let folds = unfold(&points, &mut tris, &mut 0, &mut splits, &mut work, &|| {
            Ok(())
        });
        (folds, splits.len() as u64, work)
    };
    let (folds, recorded, work) = laid(0);
    assert_eq!(folds, Ok(1));
    assert!(recorded > 0 && work >= recorded, "{recorded} pairs, {work}");
    assert_eq!(laid(MOST_FILL_WORK - work).0, Ok(1));
    let (past, recorded, _) = laid(MOST_FILL_WORK - work + 1);
    assert_eq!((past, recorded), (Err(RepairError::Limit), 0));
}

/// A box (0 to 30 mm) and a smaller box inside it (5 to 25 mm), both looking out: two solids,
/// one in the other. The inner box's top is a fan about a corner pushed out past its right
/// edge, so the fan's facet on that edge looks down, under the others (a fold), and
/// [`unfold`] lays the top again as two facets without that corner. The inner box's other ten
/// facets at `turned` are given turned the other way (five of them cancel the rest out, so the
/// fan's facets decide its vote: three look out and one in). `top_first` puts the fan before
/// the rest of the box in the given facets.
fn two_boxes_with_a_folded_top(turned: &[usize], top_first: bool) -> (Vec<V3>, Vec<Tri>) {
    let (mut points, mut triangles) = cuboid([0.0; 3], [30.0; 3]);
    let (mut inner, inner_triangles) = cuboid([5.0; 3], [25.0; 3]);
    inner.push([30.0, 15.0, 25.0]);
    let mut sides: Vec<Tri> = inner_triangles
        .iter()
        .copied()
        .filter(|t| *t != [4, 5, 6] && *t != [4, 6, 7])
        .collect();
    for (i, t) in sides.iter_mut().enumerate() {
        if turned.contains(&i) {
            t.swap(1, 2);
        }
    }
    let top: Vec<Tri> = vec![[4, 5, 8], [5, 6, 8], [6, 7, 8], [7, 4, 8]];
    let mut box_triangles = if top_first {
        [top, sides].concat()
    } else {
        [sides, top].concat()
    };
    let base = points.len() as u32;
    points.extend(inner);
    for t in &mut box_triangles {
        *t = t.map(|c| c + base);
    }
    triangles.extend(box_triangles);
    (points, triangles)
}

#[test]
fn a_fold_laid_flat_keeps_the_votes_of_its_facets_for_the_shell_s_way() {
    // #26940: [`unfold`] takes a folded patch out and lays it again, and the facets it took
    // out vote through the facets laid in their place. Here the inner box's vote rests on its
    // folded top alone (three facets of it look out, one in; the other ten cancel), so the
    // inner box was given looking out and stays a solid inside the outer one: 27,000 + 8,000
    // mm³. With the top's votes lost, the vote is a tie, and the box was placed by the
    // winding of the shells round it (1, material), so it was made a cavity: 27,000 - 8,000.
    // Both orders of the facets, and two choices of the five turned facets, give one answer.
    for turned in [[0, 2, 4, 6, 8], [1, 3, 5, 7, 9]] {
        for top_first in [false, true] {
            let (points, triangles) = two_boxes_with_a_folded_top(&turned, top_first);
            let r = repaired(&points, &triangles);
            assert_eq!(r.report.folds_laid_flat, 1, "{:?}", r.report);
            assert_solid(&r, 27000.0 + 8000.0, 1e-9);
        }
    }
}

#[test]
fn a_fold_laid_flat_does_not_outvote_the_rest_of_its_shell() {
    // The same boxes, with six of the inner box's ten other facets turned: those ten vote -2,
    // the top's four +2 (three look out, one in), so the vote is a tie and the box is placed
    // by the winding round it (1, material): a cavity, 27,000 - 8,000 mm³. The top is laid
    // again as two facets, and each facet taken out votes once, by the way it ran: had each
    // counted both facets laid in its place (+4), or all four counted as looking out (+4),
    // the box would have been kept a solid.
    let (points, triangles) = two_boxes_with_a_folded_top(&[0, 1, 2, 3, 4, 5], false);
    let r = repaired(&points, &triangles);
    assert_eq!(r.report.folds_laid_flat, 1, "{:?}", r.report);
    assert_solid(&r, 27000.0 - 8000.0, 1e-9);
}

/// A small deterministic generator (a linear congruential one) for the damage below.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n as u64) as usize
    }
}

#[test]
fn a_sphere_damaged_at_random_is_closed_again_close_to_its_shape() {
    let (points, whole) = sphere(24, 48, 20.0);
    let full = volume(&points, &whole);
    for seed in 0..24 {
        let mut dice = Dice(seed);
        let mut triangles = whole.clone();
        // Holes, one to three facets wide, apart from each other.
        for _ in 0..6 {
            let at = dice.below(triangles.len());
            let take = 1 + dice.below(3);
            triangles.drain(at..(at + take).min(triangles.len()));
        }
        // Facets turned over and facets given twice.
        for _ in 0..8 {
            let at = dice.below(triangles.len());
            let [a, b, c] = triangles[at];
            triangles[at] = [a, c, b];
        }
        for _ in 0..4 {
            let at = dice.below(triangles.len());
            triangles.push(triangles[at]);
        }
        let r = repaired(&points, &triangles);
        assert_solid(&r, full, full * 0.01);
        assert_no_slivers(&r.mesh);
        assert_eq!(r.report.corners_merged, 0, "seed {seed}: {:?}", r.report);
    }
}

#[test]
fn coordinates_that_are_not_numbers_are_refused() {
    let (mut points, triangles) = cuboid([0.0; 3], [10.0; 3]);
    points[3] = [f64::NAN, 0.0, 0.0];
    assert!(matches!(
        repair(&points, &triangles, NEVER),
        Err(RepairError::Invalid)
    ));
    points[3] = [f64::INFINITY, 0.0, 0.0];
    assert!(matches!(
        repair(&points, &triangles, NEVER),
        Err(RepairError::Invalid)
    ));
}

#[test]
fn a_needle_whose_collapse_would_double_a_facet_stays() {
    // A tetrahedron whose edge AB is 5 µm long: collapsing it would leave two copies of ACD,
    // as CD is across from both A and B.
    let points = vec![
        [0.0, 0.0, 0.0],
        [0.005, 0.0, 0.0],
        [1.0, 0.001, 0.0],
        [0.0, 1.0, 1.0],
    ];
    let mut triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    if volume(&points, &triangles) < 0.0 {
        for t in &mut triangles {
            t.swap(1, 2);
        }
    }
    // The needle is not collapsed.
    let mut tris = triangles.clone();
    let mut dropped = 0;
    let mut reach = vec![0.0; points.len()];
    assert_eq!(
        remove_slivers(
            &points,
            &mut tris,
            &mut reach,
            &mut dropped,
            &mut Vec::new(),
            &mut 0,
            &|| Ok(())
        ),
        Ok(0)
    );
    assert_eq!(tris, triangles);
    let whole = volume(&points, &triangles);
    let r = repaired(&points, &triangles);
    assert_solid(&r, whole, 1e-15);
    assert_eq!(r.mesh.triangles.len(), 4, "{:?}", r.report);
    let mut seen = BTreeSet::new();
    for t in &r.mesh.triangles {
        let mut c = *t;
        c.sort_unstable();
        assert!(seen.insert(c), "{t:?} twice");
    }
}

#[test]
fn a_hole_every_fill_of_which_crosses_the_mesh_stays_open() {
    // A four-edge rim whose two diagonals the mesh already has.
    let points = vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
    let rim = HashMap::new();
    let mut edges = HashMap::new();
    let mut work = 0;
    assert_eq!(
        least_bending(&points, &[0, 1, 2, 3], &rim, &edges, &mut work, &|| Ok(()))
            .unwrap()
            .len(),
        2
    );
    edges.insert(key(0, 2), 2);
    let one = least_bending(&points, &[0, 1, 2, 3], &rim, &edges, &mut work, &|| Ok(())).unwrap();
    assert_eq!(one.len(), 2, "the free diagonal is used");
    assert!(one.iter().all(|t| t.contains(&1) && t.contains(&3)));
    edges.insert(key(1, 3), 2);
    assert!(
        least_bending(&points, &[0, 1, 2, 3], &rim, &edges, &mut work, &|| Ok(()))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_large_hole_with_a_deep_notch_is_filled_inside_its_rim() {
    // A 100 mm square rim, its bottom edge in 400 pieces, with a V-notch 0.2 mm wide down to
    // y = 10 from the middle of its top edge: anticlockwise, in z = 0.
    let mut ring: Vec<V3> = (0..400)
        .map(|i| [100.0 * f64::from(i) / 400.0, 0.0, 0.0])
        .collect();
    ring.extend([
        [100.0, 0.0, 0.0],
        [100.0, 100.0, 0.0],
        [50.1, 100.0, 0.0],
        [50.0, 10.0, 0.0],
        [49.9, 100.0, 0.0],
        [0.0, 100.0, 0.0],
    ]);
    let hole: Vec<u32> = (0..ring.len() as u32).collect();
    let mut work = 0;
    let fill = by_ears(&ring, &hole, &HashMap::new(), &mut work, &|| Ok(())).unwrap();
    assert_eq!(fill.len(), ring.len() - 2);
    let twice = |t: &Tri| area_vector(&ring, t[0], t[1], t[2])[2];
    for t in &fill {
        assert!(twice(t) > 0.0, "{t:?} lies outside the rim");
    }
    let area: f64 = fill.iter().map(twice).sum::<f64>() / 2.0;
    let notch = 0.2 * 90.0 / 2.0;
    assert!((area - (10_000.0 - notch)).abs() < 1e-6, "area {area}");
}

#[test]
fn a_corner_no_facet_uses_does_not_undo_a_fill() {
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    triangles.drain(2..4);
    points.push([1e8, 0.0, 0.0]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(r.report.triangles_added, 2);
}

#[test]
fn removed_triangles_are_counted_where_they_go() {
    // A missing top and one side given twice: one goes, two are added.
    let (points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    triangles.drain(2..4);
    triangles.push(triangles[4]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(
        (r.report.triangles_removed, r.report.triangles_added),
        (1, 2)
    );
    // A facet split at a corner on its edge takes nothing out.
    let (points, triangles) = cube_with_a_flat_facet(0.5);
    let r = repaired(&points, &triangles);
    assert_eq!(r.report.triangles_removed, 1, "only the facet of no area");
}

#[test]
fn an_edge_of_thousands_of_facets_is_untangled_within_the_work_limit_and_can_be_cancelled() {
    // 1,500 facets each way on the edge from corner 0 to corner 1, fanned round it.
    let mut points = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let mut fan = Vec::new();
    for i in 0..3_000u32 {
        let a = std::f64::consts::TAU * f64::from(i) / 3_000.0;
        points.push([0.5, det::cos(a), det::sin(a)]);
        let c = i + 2;
        fan.push(if i % 2 == 0 { [0, 1, c] } else { [1, 0, c] });
    }
    let go = &|| Ok(());
    let mut triangles = fan.clone();
    let mut work = 0;
    let none = BTreeMap::new();
    assert_eq!(
        untangle(&points, &mut triangles, &none, &mut work, go),
        Ok(3_000 - 2)
    );
    assert_eq!(edge_uses(&triangles).get(&key(0, 1)), Some(&2));
    // Every pair of the most held facets is weighed, and charged.
    assert_eq!(work, 1_500 * 1_500);
    // The two kept are the pair that bends least: they lie across the fan from each other, so
    // they continue each other as one flat sheet (1,500 corners apart, give or take one).
    assert_eq!(
        triangles[0][2].abs_diff(triangles[1][2]).abs_diff(1_500),
        1,
        "{triangles:?}"
    );
    // Past the work limit the repair stops, and it stops when cancelled.
    let mut work = MOST_FILL_WORK;
    assert_eq!(
        untangle(&points, &mut fan.clone(), &none, &mut work, go),
        Err(RepairError::Limit)
    );
    let mut work = 0;
    let cancelled = &|| Err(RepairError::Cancelled);
    assert_eq!(
        untangle(&points, &mut fan.clone(), &none, &mut work, cancelled),
        Err(RepairError::Cancelled)
    );
}

#[test]
fn a_thin_solid_keeps_its_fill() {
    // A plate 10,000 mm square and 5 µm thick with its top missing.
    let (points, mut triangles) = cuboid([0.0; 3], [10_000.0, 10_000.0, 0.005]);
    triangles.drain(2..4);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 10_000.0 * 10_000.0 * 0.005, 1e-3);
    assert_eq!(r.report.triangles_added, 2);
}

#[test]
fn a_collapse_that_would_take_a_corner_past_the_limit_is_not_made() {
    // A needle 5 µm long from corner 8 to corner 4 on the cube's top front edge.
    let (points, triangles) = cube_with_a_flat_facet(0.0005);
    let mut dropped = 0;
    // Corner 8's triangles were already taken 6 µm: 6 + 5 is past the limit.
    let mut reach = vec![0.0; points.len()];
    reach[8] = 0.006;
    let mut tris = triangles.clone();
    let mut moves = Vec::new();
    assert_eq!(
        remove_slivers(
            &points,
            &mut tris,
            &mut reach,
            &mut dropped,
            &mut moves,
            &mut 0,
            &|| Ok(())
        ),
        Ok(0)
    );
    assert_eq!(tris, triangles);
    assert!(
        moves.is_empty(),
        "a collapse not made is not recorded: {moves:?}"
    );
    // From where it was, the collapse is made, corner 4 now reaches 5 µm, and the facets it
    // moved are recorded for step 7 (see the next test).
    let mut reach = vec![0.0; points.len()];
    assert_eq!(
        remove_slivers(
            &points,
            &mut tris,
            &mut reach,
            &mut dropped,
            &mut moves,
            &mut 0,
            &|| Ok(())
        ),
        Ok(1)
    );
    assert!((reach[4] - 0.005).abs() < 1e-12, "{}", reach[4]);
    assert!(!moves.is_empty());
}

#[test]
fn a_collapse_records_each_facet_it_moves() {
    // The needle from corner 8 to corner 4 on the cube's top front edge collapsed: each facet
    // that had corner 8 and keeps an area is recorded beside the facet it became (8 put as 4,
    // the corners in their order), so step 7 follows a facet given over corner 8 to it; the
    // two facets on the needle's edge go, and are not recorded.
    let (points, triangles) = cube_with_a_flat_facet(0.0005);
    let mut tris = triangles.clone();
    let (mut reach, mut dropped) = (vec![0.0; points.len()], 0);
    let mut splits = Vec::new();
    assert_eq!(
        remove_slivers(
            &points,
            &mut tris,
            &mut reach,
            &mut dropped,
            &mut splits,
            &mut 0,
            &|| Ok(())
        ),
        Ok(1)
    );
    let moved: Vec<(Tri, Tri)> = triangles
        .iter()
        .filter(|t| t.contains(&8) && !t.contains(&4))
        .map(|t| (*t, t.map(|c| if c == 8 { 4 } else { c })))
        .collect();
    assert!(!moved.is_empty());
    assert_eq!(splits, moved);
    for (_, after) in &moved {
        assert!(tris.contains(after), "{after:?}");
    }
}

#[test]
fn a_facet_renamed_split_and_renamed_again_keeps_its_vote() {
    // CodeRabbit's case: a facet A-B-C, its corner A collapsed into D (A-B-C became D-B-C),
    // D-B-C then split on D-B at M, and B then collapsed into F: of the pieces, M-B-C lives
    // on as M-F-C, so the second rename changes the keys of the piece that survives (a review
    // on #26759: a rename that left it as it was tested nothing). The records follow it over
    // the corners of each time, so the facet's vote reaches M-F-C exactly, whatever the
    // corners were called after. Here M-F-C is a facet of a tetrahedron M-F-C-E in a box:
    // with that vote for its way and one other facet given each way, it stays a solid;
    // without the vote (the last rename's records dropped, so the walk ends at M-B-C, which
    // is no facet) the votes tie, and parity makes it a cavity.
    let (mut points, mut triangles) = cuboid([0.0; 3], [20.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d, m, e, f) = (
        base,
        base + 1,
        base + 2,
        base + 3,
        base + 4,
        base + 5,
        base + 6,
    );
    points.extend([
        [5.0, 5.0, 5.0],
        [15.0, 5.0, 5.0],
        [5.0, 15.0, 5.0],
        [5.0, 5.0, 5.0],
        [10.0, 5.0, 5.0],
        [10.0, 8.0, 12.0],
        [15.0, 5.0, 5.0],
    ]);
    let mut tetra = vec![[m, f, c], [m, c, e], [f, m, e], [c, f, e]];
    if volume(&points, &tetra) < 0.0 {
        for t in &mut tetra {
            t.swap(1, 2);
        }
    }
    let solid = volume(&points, &tetra);
    let up = tetra[0];
    // The given facet, the way that leaves M-F-C running as it does in the tetrahedron.
    let given_abc = if runs_forward(up) == runs_forward([m, f, c]) {
        [a, b, c]
    } else {
        [a, c, b]
    };
    let moved_once = given_abc.map(|x| if x == a { d } else { x });
    let mut first = vec![(given_abc, moved_once)];
    first.extend(split_records(moved_once, d, b, &[m]));
    let pieces: Vec<Tri> = first.iter().skip(1).map(|(_, p)| *p).collect();
    let mut last = Vec::new();
    for piece in pieces {
        let after = piece.map(|x| if x == b { f } else { x });
        if after != piece {
            last.push((piece, after));
        }
    }
    // the last rename changes the keys of the piece that becomes M-F-C
    assert!(
        last.iter()
            .any(|(_, after)| runs_forward(*after) == runs_forward(up)
                && after.contains(&m)
                && after.contains(&f)
                && after.contains(&c)),
        "{last:?}"
    );
    let mut given = triangles.clone();
    let flip = |x: Tri| [x[0], x[2], x[1]];
    given.extend([given_abc, tetra[1], flip(tetra[2])]);
    triangles.extend(&tetra);
    for (records, kept) in [(true, true), (false, false)] {
        let mut splits = first.clone();
        if records {
            splits.extend(&last);
        }
        let mut tris = triangles.clone();
        by_nesting(&points, &mut tris, &given, &splits, NEVER).unwrap();
        let v = volume(&points, &tris);
        let expected = if kept { 8000.0 + solid } else { 8000.0 - solid };
        assert!(
            (v - expected).abs() < 1e-9,
            "records of the last rename {records}: {v} vs {expected}"
        );
    }
}

/// A comb-shaped rim with `teeth` teeth: each tooth's tip is a convex corner, and each gap
/// between teeth turns back, so reading the rim checks every tip against every gap.
fn comb(teeth: u32) -> (Vec<V3>, Vec<u32>) {
    let top = 2 * teeth;
    let mut points = vec![[0.0, 0.0, 0.0], [f64::from(top), 0.0, 0.0]];
    for x in (0..top).rev() {
        let y = if x % 2 == 1 { 10.0 } else { 1.0 };
        points.push([f64::from(x), y, 0.0]);
    }
    let hole = (0..u32::try_from(points.len()).unwrap()).collect();
    (points, hole)
}

#[test]
fn reading_a_large_rim_is_held_to_the_work_limit_and_cancel_as_it_goes() {
    let (points, hole) = comb(1_000);
    let edges = HashMap::new();
    let go = || Ok(());
    // Left alone, the comb is filled; reading it costs a million checks and more.
    let mut work = 0;
    let fill = by_ears(&points, &hole, &edges, &mut work, &go).unwrap();
    assert_eq!(fill.len(), hole.len() - 2);
    assert!(work > 1_000_000, "{work}");
    // Cancel is checked every 65,536 checks: cancelled at its second check, it stops there,
    // while the rim is still being read.
    let checks = std::cell::Cell::new(0);
    let stop = || {
        checks.set(checks.get() + 1);
        if checks.get() >= 3 {
            Err(RepairError::Cancelled)
        } else {
            Ok(())
        }
    };
    let mut work = 0;
    assert_eq!(
        by_ears(&points, &hole, &edges, &mut work, &stop),
        Err(RepairError::Cancelled)
    );
    // One check before the rim is read, then one at 65,536 and the last at 131,072.
    assert_eq!((checks.get(), work), (3, 2 * 65_536));
    // Near the limit, it refuses before it makes a check past it.
    let mut work = MOST_FILL_WORK - 1_000;
    assert_eq!(
        by_ears(&points, &hole, &edges, &mut work, &go),
        Err(RepairError::Limit)
    );
    assert_eq!(work, MOST_FILL_WORK + 1);
}

#[test]
fn the_weld_counts_toward_the_limit_on_how_far_a_corner_is_taken() {
    // A needle 9.5 µm long from corner 8 to corner 4: within the limit, it is collapsed.
    let (points, triangles) = cube_with_a_flat_facet(0.00095);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(r.report.slivers_removed, 1, "{:?}", r.report);
    // The same needle, but its facet names a point 0.9 µm beyond corner 8, which the weld makes
    // corner 8: 0.9 + 9.5 µm is past the limit, so that point's facet keeps its corner.
    let (mut points, mut triangles) = cube_with_a_flat_facet(0.00095);
    points.push([0.0104, 0.0, 10.0]);
    for t in &mut triangles {
        if *t == [4, 5, 8] {
            *t = [4, 5, 9];
        }
    }
    let r = repaired(&points, &triangles);
    assert!(r.report.closed(), "{:?}", r.report);
    assert_eq!(r.report.slivers_removed, 0, "{:?}", r.report);
    // A point 0.9 µm out that no facet names moves no facet: the needle is still collapsed.
    let (mut points, triangles) = cube_with_a_flat_facet(0.00095);
    points.push([0.0104, 0.0, 10.0]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(r.report.slivers_removed, 1, "{:?}", r.report);
}

#[test]
fn a_facet_the_weld_leaves_without_area_is_counted_as_removed() {
    // A closed cube and one more facet two of whose corners are 0.5 µm apart: the weld makes
    // them one, and the facet goes.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let first = u32::try_from(points.len()).unwrap();
    points.extend([[20.0, 0.0, 0.0], [20.0005, 0.0, 0.0], [20.0, 1.0, 0.0]]);
    triangles.push([first, first + 1, first + 2]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
    assert_eq!(
        (
            r.report.triangles_before,
            r.report.triangles_after,
            r.report.triangles_removed
        ),
        (13, 12, 1)
    );
    // A weld that only makes corners one, with every facet kept, removes nothing.
    let (mut points, triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.push([10.0003, 10.0, 10.0]);
    let r = repaired(&points, &triangles);
    assert_eq!(r.report.triangles_removed, 0);
}

#[test]
fn fills_of_holes_never_give_an_edge_more_than_two_facets() {
    // Two flat square holes that share two opposite corners, 0 and 2, in planes at right
    // angles: each fill may take the diagonal 0-2, but only one may, and no edge ends with
    // more than two facets.
    let points = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 1.0, -1.0],
        [0.5, 0.5, -2.0],
        [0.5, 0.5, 2.0],
    ];
    // The rims 0-1-2-3 and 0-4-2-5, each closed below or above by a fan to an apex.
    let mut triangles = Vec::new();
    for (rim, apex) in [([0, 1, 2, 3], 6), ([0, 4, 2, 5], 7)] {
        for k in 0..4 {
            triangles.push([rim[(k + 1) % 4], rim[k], apex]);
        }
    }
    let mut work = 0;
    let fills = fill_holes(&points, &triangles, &mut work, &|| Ok(())).unwrap();
    let mut all = triangles.clone();
    all.extend(fills.into_iter().flatten());
    assert!(edge_uses(&all).values().all(|n| *n <= 2), "{all:?}");
}

#[test]
fn a_flat_rim_whose_inner_diagonal_is_taken_is_left_open() {
    // The rim (0,0), (1,1), (2,0), (1,3): its one inner diagonal, from corner 1 to corner 3, is
    // an edge of two facets already, so the least-bending fill takes the outer one and lays a
    // facet outside the rim. Ear clipping is used then, and finds no ear: the rim stays open.
    let points = [
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [2.0, 0.0, 0.0],
        [1.0, 3.0, 0.0],
    ];
    let hole = [0, 1, 2, 3];
    let edges = HashMap::from([(key(1, 3), 2)]);
    let mut work = 0;
    let fill = least_bending(&points, &hole, &HashMap::new(), &edges, &mut work, &|| {
        Ok(())
    })
    .unwrap();
    assert!(folds_over_flat_rim(&points, &hole, &fill), "{fill:?}");
    assert!(by_ears(&points, &hole, &edges, &mut work, &|| Ok(()))
        .unwrap()
        .is_empty());
    // With the diagonal free, the fill takes it and lies inside the rim.
    let fill = least_bending(
        &points,
        &hole,
        &HashMap::new(),
        &HashMap::new(),
        &mut work,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(fill.len(), 2);
    assert!(!folds_over_flat_rim(&points, &hole, &fill), "{fill:?}");
}

#[test]
fn a_large_rim_far_from_the_origin_is_still_filled() {
    // A 1 mm square rim, one side in 512 steps, 10⁸ mm along x and y.
    let mut points = Vec::new();
    for k in 0..=512 {
        points.push([f64::from(k) / 512.0, 0.0, 0.0]);
    }
    points.extend([[1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
    let points: Vec<V3> = points
        .into_iter()
        .map(|[x, y, z]| [x + 1e8, y + 1e8, z])
        .collect();
    let hole: Vec<u32> = (0..u32::try_from(points.len()).unwrap()).collect();
    let mut work = 0;
    let fill = by_ears(&points, &hole, &HashMap::new(), &mut work, &|| Ok(())).unwrap();
    assert_eq!(fill.len(), hole.len() - 2);
}

#[test]
fn many_small_sheets_are_kept_rather_than_all_taken_out() {
    // 101 separate triangles: none can be filled (each fill would double it), and each is under
    // 1% of the whole, but taking them all out would leave nothing: they are kept, open.
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for k in 0..101u32 {
        let x = f64::from(k) * 10.0;
        points.extend([[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]);
        triangles.push([3 * k, 3 * k + 1, 3 * k + 2]);
    }
    let r = repaired(&points, &triangles);
    assert!(!r.report.closed());
    assert_eq!(
        (r.report.triangles_after, r.report.pieces_removed),
        (101, 0)
    );
}

#[test]
fn a_small_flat_part_beside_a_solid_is_kept_and_reported_not_taken_out() {
    // A closed box and, apart from it, a flat square of two facets far under 1% of its area:
    // whether the square encloses anything cannot be told, so it is kept, open, and counted,
    // and the mesh is not reported closed without it.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.extend([
        [20.0, 0.0, 0.0],
        [20.1, 0.0, 0.0],
        [20.1, 0.1, 0.0],
        [20.0, 0.1, 0.0],
    ]);
    triangles.extend([[8, 9, 10], [8, 10, 11]]);
    let r = repaired(&points, &triangles);
    assert!(!r.report.closed());
    assert_eq!(
        (
            r.report.triangles_after,
            r.report.pieces_removed,
            r.report.sheets_left_open
        ),
        (14, 0, 1)
    );
    // With a held needle given inside out beside them: the rest stays open, and the needle is
    // turned out among the held pieces alone.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.extend([
        [20.0, 0.0, 0.0],
        [20.1, 0.0, 0.0],
        [20.1, 0.1, 0.0],
        [20.0, 0.1, 0.0],
    ]);
    triangles.extend([[8, 9, 10], [8, 10, 11]]);
    let (needle_points, needle_triangles) = needle(0.0005);
    let base = points.len() as u32;
    points.extend(needle_points.iter().map(|p| [p[0] + 30.0, p[1], p[2]]));
    triangles.extend(
        needle_triangles
            .iter()
            .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
    );
    let r = repaired(&points, &triangles);
    assert!(!r.report.closed());
    let needle_facets: Vec<Tri> = r
        .mesh
        .triangles
        .iter()
        .filter(|t| t.iter().all(|c| r.mesh.positions[*c as usize][0] >= 29.0))
        .copied()
        .collect();
    assert_eq!(needle_facets.len(), 4);
    assert!(
        volume(&r.mesh.positions, &needle_facets) > 0.0,
        "the needle looks out"
    );
    // Loose debris that is no such part still goes.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.extend([[20.0, 0.0, 0.0], [20.1, 0.0, 0.0], [20.0, 0.1, 0.0]]);
    triangles.push([8, 9, 10]);
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0, 1e-9);
}

#[test]
fn a_held_piece_inside_a_closed_shell_of_an_open_rest_is_turned_among_the_held_alone() {
    // The documented exception (module contract, step 7): when the repaired rest stays open,
    // the closed pieces held whole are turned among themselves alone. Here the held needle is
    // given inside out *inside* the closed box, beside the open flat square: it is turned out,
    // as if the box did not hold it, and the box is left as it was repaired.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.extend([
        [20.0, 0.0, 0.0],
        [20.1, 0.0, 0.0],
        [20.1, 0.1, 0.0],
        [20.0, 0.1, 0.0],
    ]);
    triangles.extend([[8, 9, 10], [8, 10, 11]]);
    let (needle_points, needle_triangles) = needle(0.0005);
    let base = points.len() as u32;
    points.extend(
        needle_points
            .iter()
            .map(|p| [p[0] + 4.0, p[1] + 4.0, p[2] + 4.0]),
    );
    triangles.extend(
        needle_triangles
            .iter()
            .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
    );
    let r = repaired(&points, &triangles);
    assert!(!r.report.closed());
    let inside = |t: &Tri| {
        t.iter().all(|c| {
            let p = r.mesh.positions[*c as usize];
            p.iter().all(|x| (3.5..=6.5).contains(x))
        })
    };
    let needle_facets: Vec<Tri> = r
        .mesh
        .triangles
        .iter()
        .filter(|t| inside(t))
        .copied()
        .collect();
    assert_eq!(needle_facets.len(), 4);
    assert!(
        volume(&r.mesh.positions, &needle_facets) > 0.0,
        "the held needle is turned out, as if no shell of the open rest lay round it"
    );
    let box_facets: Vec<Tri> = r
        .mesh
        .triangles
        .iter()
        .filter(|t| t.iter().all(|c| r.mesh.positions[*c as usize][0] <= 10.0) && !inside(t))
        .copied()
        .collect();
    assert_eq!(box_facets.len(), 12);
    assert!(
        (volume(&r.mesh.positions, &box_facets) - 1000.0).abs() < 1e-9,
        "the box looks out"
    );
}

#[test]
fn a_small_flat_part_whose_facets_also_fold_is_kept_through_cleanup() {
    // Beside a closed box, a tetrahedron 1e-15 mm high with its fourth face missing: its fill
    // is flat to within rounding, and its three facets also fold onto each other, which the
    // cleanup of folds would lay flat into one. The part is kept as it is, open, and reported,
    // through the cleanup and the later passes.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.extend([
        [20.0, 0.0, 0.0],
        [20.1, 0.0, 0.0],
        [20.0, 0.1, 0.0],
        [20.1, 0.1, 1e-15],
    ]);
    triangles.extend([[8, 11, 10], [8, 9, 11], [8, 10, 9]]);
    let r = repaired(&points, &triangles);
    assert!(!r.report.closed());
    assert_eq!(
        (
            r.report.triangles_after,
            r.report.pieces_removed,
            r.report.folds_laid_flat,
            r.report.sheets_left_open
        ),
        (15, 0, 0, 1)
    );
}

#[test]
fn a_facet_s_own_corner_never_splits_it() {
    // One open facet whose third corner lies 0.5 µm from the side across from it: the corner is
    // the facet's own, so its sides are no second face along that side, and nothing is split.
    let points = vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [2.0, 0.0005, 0.0]];
    let mut triangles = vec![[0, 1, 2]];
    let mut work = 0;
    assert_eq!(
        split_at_corners(&points, &mut triangles, &mut work, &mut Vec::new(), &|| Ok(
            ()
        )),
        Ok(0)
    );
    assert_eq!(triangles, vec![[0, 1, 2]]);
}

#[test]
fn the_search_for_the_least_bending_fill_is_held_to_cancel() {
    // A rim of 100 corners on a circle: the search weighs about 160,000 candidate facets, and
    // Cancel is polled as it goes.
    let n = 100u32;
    let points: Vec<V3> = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            [det::cos(a) * 10.0, det::sin(a) * 10.0, 0.0]
        })
        .collect();
    let hole: Vec<u32> = (0..n).collect();
    let mut work = 0;
    assert_eq!(
        least_bending(
            &points,
            &hole,
            &HashMap::new(),
            &HashMap::new(),
            &mut work,
            &|| { Err(RepairError::Cancelled) }
        ),
        Err(RepairError::Cancelled)
    );
    let mut work = 0;
    let fill = least_bending(
        &points,
        &hole,
        &HashMap::new(),
        &HashMap::new(),
        &mut work,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(fill.len(), 98);
}

#[test]
fn a_merge_of_corners_that_would_erase_a_closed_needle_is_undone() {
    // The closed needle of `a_needle_whose_collapse_would_double_a_facet_stays`, beside a closed
    // box: merging the needle's two close corners would leave one facet twice, both copies
    // dropped, and the needle gone while the box still closes. The needle stays.
    let mut points = vec![
        [0.0, 0.0, 0.0],
        [0.005, 0.0, 0.0],
        [1.0, 0.001, 0.0],
        [0.0, 1.0, 1.0],
    ];
    let mut triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    if volume(&points, &triangles) < 0.0 {
        for t in &mut triangles {
            t.swap(1, 2);
        }
    }
    let needle = volume(&points, &triangles);
    let (box_points, box_triangles) = cuboid([10.0; 3], [20.0; 3]);
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|i| i + 4)));
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0 + needle, 1e-9);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);
}

#[test]
fn a_merge_that_would_erase_a_needle_touching_a_box_at_a_corner_is_undone() {
    // The closed needle of `a_needle_whose_collapse_would_double_a_facet_stays`, touching a
    // closed box at one corner, the origin: the box keeps that corner when the needle goes, and
    // must not hide the loss. The needle stays.
    let mut points = vec![
        [0.0, 0.0, 0.0],
        [0.005, 0.0, 0.0],
        [1.0, 0.001, 0.0],
        [0.0, 1.0, 1.0],
    ];
    let mut triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    if volume(&points, &triangles) < 0.0 {
        for t in &mut triangles {
            t.swap(1, 2);
        }
    }
    let needle = volume(&points, &triangles);
    let (box_points, box_triangles) = cuboid([-10.0; 3], [0.0; 3]);
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|i| i + 4)));
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0 + needle, 1e-9);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);
}

#[test]
fn a_closed_piece_is_followed_by_its_own_facets_through_a_merge() {
    // A closed box (corners 0..8) and a closed needle (corners 8..12). Merging the needle's two
    // close corners leaves one of its facets twice, one each way, both dropped: the needle is
    // gone. Left as they are, nothing is.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    points.extend([
        [20.0, 0.0, 0.0],
        [20.005, 0.0, 0.0],
        [21.0, 0.001, 0.0],
        [20.0, 1.0, 1.0],
    ]);
    triangles.extend([[8, 10, 9], [8, 9, 11], [8, 11, 10], [9, 10, 11]]);
    let closed = closed_pieces(&points, &triangles);
    assert_eq!(closed.members.len(), 2);
    let lost = lost_to_map(
        &points,
        &points,
        &triangles,
        &triangles,
        &closed.members,
        &|c| {
            if c == 9 {
                8
            } else {
                c
            }
        },
    );
    assert_eq!(lost.len(), 1);
    assert_eq!(closed.members[lost[0]], vec![12, 13, 14, 15]);
    assert!(lost_to_map(
        &points,
        &points,
        &triangles,
        &triangles,
        &closed.members,
        &|c| c
    )
    .is_empty());
}

/// The needle of `a_needle_whose_collapse_would_double_a_facet_stays` with its short edge
/// `short` (mm) long, facing out.
fn needle(short: f64) -> (Vec<V3>, Vec<Tri>) {
    let points = vec![
        [0.0, 0.0, 0.0],
        [short, 0.0, 0.0],
        [1.0, 0.001, 0.0],
        [0.0, 1.0, 1.0],
    ];
    let mut triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    if volume(&points, &triangles) < 0.0 {
        for t in &mut triangles {
            t.swap(1, 2);
        }
    }
    (points, triangles)
}

#[test]
fn a_closed_needle_shorter_than_the_weld_is_kept_beside_a_box() {
    // The needle's short edge, 0.5 µm, is within the weld: welding drops two of its facets and
    // leaves the other two one facet each way, both dropped, while the box still closes. The
    // needle is kept as given.
    let (mut points, mut triangles) = needle(0.0005);
    let whole = volume(&points, &triangles);
    assert!(whole > 0.0);
    let (box_points, box_triangles) = cuboid([10.0; 3], [20.0; 3]);
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|i| i + 4)));
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1000.0 + whole, 1e-9);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);
    assert_eq!(r.report.triangles_before, 16);
    assert_eq!(r.report.triangles_after, 16);

    // The same as an STL gives it, each facet with its own corners.
    let mut soup_points = Vec::new();
    let mut soup = Vec::new();
    for t in &triangles {
        let at = soup_points.len() as u32;
        soup_points.extend(t.map(|c| points[c as usize]));
        soup.push([at, at + 1, at + 2]);
    }
    let r = repaired(&soup_points, &soup);
    assert_solid(&r, 1000.0 + whole, 1e-9);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);

    // The needle alone is kept as given too, not refused as a mesh with nothing left.
    let (points, triangles) = needle(0.0005);
    let r = repaired(&points, &triangles);
    assert_solid(&r, whole, 1e-15);
    assert_eq!(r.mesh.triangles.len(), 4, "{:?}", r.report);
}

#[test]
fn a_box_the_weld_gives_two_of_a_needle_s_corners_does_not_hide_its_loss() {
    // A needle with a 0.5 µm edge sitting on a unit box: they share one corner as given, the
    // origin, and the weld makes the needle's corner at (1, 0.0005, 0) one with the box's at
    // (1, 0, 0), so a box edge then runs between two of the needle's corners. The needle's own
    // facets all go in the weld, and the box's edge must not stand in for them: the needle is
    // kept as given.
    let mut points = vec![
        [0.0, 0.0, 0.0],
        [0.0005, 0.0, 0.0],
        [1.0, 0.0005, 0.0],
        [0.0, 2.0, 2.0],
    ];
    let mut triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    if volume(&points, &triangles) < 0.0 {
        for t in &mut triangles {
            t.swap(1, 2);
        }
    }
    let whole = volume(&points, &triangles);
    assert!(whole > 0.0);
    let (box_points, box_triangles) = cuboid([0.0, 0.0, -1.0], [1.0, 1.0, 0.0]);
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|i| i + 4)));
    let r = repaired(&points, &triangles);
    // The weld moves the box's corner by 0.5 µm.
    assert_solid(&r, 1.0 + whole, 1e-3);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);
    let kept = r
        .mesh
        .triangles
        .iter()
        .filter(|t| {
            t.iter()
                .any(|c| r.mesh.positions[*c as usize] == [0.0, 2.0, 2.0])
        })
        .count();
    assert_eq!(kept, 3, "the needle's facets at its far corner");
}

#[test]
fn a_loose_facet_the_weld_lays_on_a_needle_s_facet_does_not_stand_in_for_it() {
    // A loose triangle given before the needle lies 0.2 µm from one of the needle's facets, so
    // the weld lays it on that facet. Of the copies over those corners, `drop_doubles` keeps
    // the loose one, which comes first; the needle's other facets go in the weld. The loose
    // triangle must not count as the needle's: the needle is kept as given, and the loose
    // triangle goes as debris.
    let (needle_points, needle_triangles) = needle(0.0005);
    let whole = volume(&needle_points, &needle_triangles);
    let mut points = needle_points.clone();
    points.extend([[0.0, 0.0, 0.0002], [0.0, 1.0, 1.0002], [1.0, 0.001, 0.0002]]);
    let mut triangles = vec![[4, 5, 6]];
    triangles.extend(&needle_triangles);
    let (box_points, box_triangles) = cuboid([10.0; 3], [110.0; 3]);
    let at = points.len() as u32;
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|i| i + at)));
    let r = repaired(&points, &triangles);
    assert_solid(&r, 1e6 + whole, 1e-6);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);
    // The needle's own facets, each over its own corners as given.
    for t in &needle_triangles {
        let mut corners: Vec<V3> = t.iter().map(|c| needle_points[*c as usize]).collect();
        corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(
            r.mesh.triangles.iter().any(|m| {
                let mut got: Vec<V3> = m.iter().map(|c| r.mesh.positions[*c as usize]).collect();
                got.sort_by(|a, b| a.partial_cmp(b).unwrap());
                got == corners
            }),
            "the needle's facet {t:?} is gone"
        );
    }
}

#[test]
fn a_piece_the_weld_flattens_is_kept_as_given() {
    // A box 0.5 µm high whose top facets are given as [4, 5, 7] and [5, 6, 7]: the weld lays
    // each top corner on the bottom one below it, and the four facets of the sides that stay
    // pair up over the bottom's plane, each edge with two of them, enclosing nothing. The box
    // encloses 0.0005 mm³ as given; it is kept as given, not flattened away.
    let (points, mut triangles) = cuboid([0.0; 3], [1.0, 1.0, 0.0005]);
    triangles[2] = [4, 5, 7];
    triangles[3] = [5, 6, 7];
    let whole = volume(&points, &triangles);
    assert!((whole - 0.0005).abs() < 1e-12, "{whole}");
    let r = repaired(&points, &triangles);
    assert_solid(&r, 0.0005, 1e-12);
    assert_eq!(r.mesh.triangles.len(), 12, "{:?}", r.report);
}

#[test]
fn a_kept_needle_is_not_welded_again_when_turned_out() {
    // The needle of `a_closed_needle_shorter_than_the_weld_is_kept_beside_a_box`, given inside
    // out: turning it out must not weld its 0.5 µm edge again.
    let (points, mut triangles) = needle(0.0005);
    let whole = volume(&points, &triangles);
    for t in &mut triangles {
        t.swap(1, 2);
    }
    let r = repaired(&points, &triangles);
    assert!(r.report.closed(), "{:?}", r.report);
    assert_solid(&r, whole, 1e-15);
    assert_eq!(r.mesh.triangles.len(), 4, "{:?}", r.report);
    assert_eq!(r.report.triangles_after, 4);
}

/// Whether `r` has a facet over exactly the corners `corners`, in any order.
fn has_facet(r: &Repaired, corners: [V3; 3]) -> bool {
    let mut want = corners.to_vec();
    want.sort_by(|a, b| a.partial_cmp(b).unwrap());
    r.mesh.triangles.iter().any(|t| {
        let mut got: Vec<V3> = t.iter().map(|c| r.mesh.positions[*c as usize]).collect();
        got.sort_by(|a, b| a.partial_cmp(b).unwrap());
        got == want
    })
}

#[test]
fn a_kept_needle_inside_a_box_stays_a_cavity() {
    // The 0.5 µm needle given inside out, as a cavity, in a closed box. It is held out of the
    // weld and put back as a cavity, still looking into the box's material.
    let (mut points, mut triangles) = needle(0.0005);
    let whole = volume(&points, &triangles);
    for t in &mut triangles {
        t.swap(1, 2);
    }
    let (box_points, box_triangles) = cuboid([-10.0; 3], [10.0; 3]);
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|i| i + 4)));
    let r = repaired(&points, &triangles);
    assert_solid(&r, 8000.0 - whole, 1e-9);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);
}

#[test]
fn a_needle_far_from_the_origin_is_followed_and_kept() {
    // The 0.5 µm needle 10⁸ mm out along x, beside a unit box: its volume, about 8.3e-8 mm³,
    // is far below what rounding allows a piece that size, but it is a solid and is kept.
    let (needle_points, triangles) = needle(0.0005);
    let far: Vec<V3> = needle_points
        .iter()
        .map(|p| [p[0] + 1e8, p[1], p[2]])
        .collect();
    let mut points = far.clone();
    let mut all = triangles.clone();
    let (box_points, box_triangles) = cuboid([0.0; 3], [1.0; 3]);
    points.extend(box_points);
    all.extend(box_triangles.iter().map(|t| t.map(|i| i + 4)));
    let r = repaired(&points, &all);
    assert!(r.report.closed(), "{:?}", r.report);
    assert!(shown_closed(&r.mesh), "{:?}", r.report);
    assert_eq!(r.mesh.triangles.len(), 16, "{:?}", r.report);
    for t in &triangles {
        assert!(has_facet(&r, t.map(|c| far[c as usize])), "{t:?} is gone");
    }
}

#[test]
fn a_flattened_piece_given_with_facets_the_wrong_way_is_still_kept() {
    // The box 0.5 µm high of `a_piece_the_weld_flattens_is_kept_as_given`, with three of its
    // facets given the wrong way round, so its facets as given enclose next to nothing. Turned
    // one way it encloses 0.0005 mm³; the weld flattens it, and it is kept as given.
    let (points, mut triangles) = cuboid([0.0; 3], [1.0, 1.0, 0.0005]);
    triangles[2] = [4, 5, 7];
    triangles[3] = [5, 6, 7];
    for i in [2, 3, 7] {
        triangles[i].swap(1, 2);
    }
    let r = repaired(&points, &triangles);
    assert_solid(&r, 0.0005, 1e-12);
    assert_eq!(r.mesh.triangles.len(), 12, "{:?}", r.report);
}

#[test]
fn held_pieces_nested_in_each_other_keep_their_cavity() {
    // A plate 0.5 µm thick and, inside it, a cavity 0.3 µm thick given inside out: the weld
    // flattens both, so both are held. The cavity stays one inside the plate.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0, 10.0, 0.0005]);
    let (inner_points, inner_triangles) = cuboid([1.0, 1.0, 0.0001], [9.0, 9.0, 0.0004]);
    points.extend(inner_points);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|t| [t[0] + 8, t[2] + 8, t[1] + 8]),
    );
    let r = repaired(&points, &triangles);
    assert_solid(&r, 0.05 - 0.0192, 1e-12);
    assert_eq!(r.mesh.triangles.len(), 24, "{:?}", r.report);
}

/// A prism `height` (mm) high over a U of width 3 and height 3 whose arms, 1 wide, leave a
/// gap 1 wide from y = 1 up: 7 mm² of floor, facing out.
fn u_prism(height: f64) -> (Vec<V3>, Vec<Tri>) {
    let floor: [[f64; 2]; 10] = [
        [0.0, 0.0],
        [1.0, 0.0],
        [2.0, 0.0],
        [3.0, 0.0],
        [3.0, 3.0],
        [2.0, 3.0],
        [2.0, 1.0],
        [1.0, 1.0],
        [1.0, 3.0],
        [0.0, 3.0],
    ];
    let mut points: Vec<V3> = floor.iter().map(|p| [p[0], p[1], 0.0]).collect();
    points.extend(floor.iter().map(|p| [p[0], p[1], height]));
    let top = [
        [0, 1, 7],
        [0, 7, 8],
        [0, 8, 9],
        [1, 2, 6],
        [1, 6, 7],
        [2, 3, 4],
        [2, 4, 5],
        [2, 5, 6],
    ];
    let mut triangles: Vec<Tri> = top
        .iter()
        .map(|t| [t[0] + 10, t[1] + 10, t[2] + 10])
        .collect();
    triangles.extend(top.iter().map(|t| [t[0], t[2], t[1]]));
    for i in 0..10u32 {
        let j = (i + 1) % 10;
        triangles.push([i, j, j + 10]);
        triangles.push([i, j + 10, i + 10]);
    }
    (points, triangles)
}

#[test]
fn a_held_u_round_a_separate_box_keeps_looking_out() {
    // A U 0.5 µm high, flattened by the weld and held, round a separate box standing in its
    // gap. The average of the U's corners, (1.5, 1.4), lies in the box, but the U is no cavity
    // of it: it keeps looking out.
    let (mut points, mut triangles) = u_prism(0.0005);
    assert!((volume(&points, &triangles) - 0.0035).abs() < 1e-12);
    let (box_points, box_triangles) = cuboid([1.2, 1.2, -1.0], [1.8, 2.5, 1.0]);
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|i| i + 20)));
    let r = repaired(&points, &triangles);
    assert_solid(&r, 0.0035 + 0.6 * 1.3 * 2.0, 1e-9);
    assert_eq!(r.mesh.triangles.len(), 48, "{:?}", r.report);
}

#[test]
fn a_separate_held_needle_given_inside_out_is_turned_out() {
    // A needle given inside out, alone: its short edge (0.5 µm) is within the weld, so the
    // repair holds it as given and puts it back (`attempt` reports it lost), and as it lies
    // inside no other shell it is turned to look out.
    let (points, mut triangles) = needle(0.0005);
    let whole = volume(&points, &triangles);
    for t in &mut triangles {
        t.swap(1, 2);
    }
    assert!(matches!(
        attempt(&points, &triangles, 0, NEVER),
        Ok(Attempt::Lost(_))
    ));
    let r = repaired(&points, &triangles);
    assert!(
        (r.mesh.volume_mm3() - whole).abs() < 1e-15,
        "{:?}",
        r.report
    );
}

#[test]
fn held_pieces_nested_with_the_outer_one_inside_out_keep_their_cavity() {
    // The plate and cavity of `held_pieces_nested_in_each_other_keep_their_cavity`, the plate
    // given inside out too: the plate is turned out, and the cavity, given looking in, stays a
    // cavity (0.0308 mm³, not both turned out to 0.0692).
    let (mut points, triangles) = cuboid([0.0; 3], [10.0, 10.0, 0.0005]);
    let mut triangles: Vec<Tri> = triangles.iter().map(|t| [t[0], t[2], t[1]]).collect();
    let (inner_points, inner_triangles) = cuboid([1.0, 1.0, 0.0001], [9.0, 9.0, 0.0004]);
    points.extend(inner_points);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|t| [t[0] + 8, t[2] + 8, t[1] + 8]),
    );
    let r = repaired(&points, &triangles);
    assert_solid(&r, 0.05 - 0.0192, 1e-12);
}

#[test]
fn a_cavity_of_the_rest_inside_a_held_plate_stays_a_cavity() {
    // A plate 0.5 µm thick, held, and inside it a tetrahedron given looking in, repaired with
    // the rest. On its own the rest's tetrahedron lies inside nothing; with the plate put back
    // it lies inside it, so it is the plate's cavity: 0.05 - 0.0008 mm³.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0, 10.0, 0.0005]);
    let base = points.len() as u32;
    points.extend([
        [1.0, 1.0, 0.0001],
        [5.0, 1.0, 0.0001],
        [1.0, 5.0, 0.0001],
        [2.0, 2.0, 0.0004],
    ]);
    let mut tetra: Vec<Tri> = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    if volume(&points[base as usize..], &tetra) > 0.0 {
        for t in &mut tetra {
            t.swap(1, 2);
        }
    }
    triangles.extend(tetra.iter().map(|t| t.map(|i| i + base)));
    let r = repaired(&points, &triangles);
    assert_solid(&r, 0.05 - 0.0008, 1e-12);
}

#[test]
fn a_thin_wide_cavity_close_to_its_box_stays_a_cavity() {
    // A cavity 100 m wide and 10 µm thick, 5 µm from its box above and below. Its facets are so
    // large that a point nudged into the cavity by a fixed share of a facet's size (0.1 mm)
    // would cross the cavity and the box and read outside: the cavity would be turned out and
    // counted as material.
    let (mut points, mut triangles) = cuboid([0.0; 3], [100_002.0, 100_002.0, 0.02]);
    let (inner_points, mut inner_triangles) =
        cuboid([1.0, 1.0, 0.005], [100_001.0, 100_001.0, 0.015]);
    // Its wide facets first, so they are the ones weighed.
    let area = |t: &Tri| {
        let [a, b, c] = t.map(|i| inner_points[i as usize]);
        let n = cross(sub(b, a), sub(c, a));
        dot(n, n)
    };
    inner_triangles.sort_by(|x, y| area(y).total_cmp(&area(x)));
    points.extend(inner_points);
    triangles.extend(
        inner_triangles
            .iter()
            .map(|t| [t[0] + 8, t[2] + 8, t[1] + 8]),
    );
    let given = 100_002.0 * 100_002.0 * 0.02 - 100_000.0 * 100_000.0 * 0.01;
    assert!((volume(&points, &triangles) - given).abs() < 1.0);
    assert_solid(&repaired(&points, &triangles), given, 1.0);
}

#[test]
fn a_flat_shell_placed_only_by_a_nudge_is_placed() {
    // A review case on #26759: the thin wide cavity above is placed by a facet centre, so it
    // never reaches the nudge, and its cap is not tested there. Here nothing else places the
    // shell. The L-shaped prism of the tests above, and in its notch, outside its material, a
    // flat tetrahedron 6 mm wide and under 2 µm thick, given looking in. Each corner lies on a
    // wall of the notch (x = 4 or y = 4), where it reads neither in nor out, and no facet
    // centre lies in its facet's plane once rounded, so each goes unread. Only a centre nudged
    // into the tetrahedron's own material places it: outside the prism, so it is turned out.
    // Without the cap, the nudge (a millionth of a facet's size, about 3 µm) leaves the
    // tetrahedron, its own winding number rejects every probe, nothing places it, and it keeps
    // the way it was given, looking in.
    let outline = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 4.0],
        [4.0, 4.0],
        [4.0, 10.0],
        [0.0, 10.0],
    ];
    let mut points: Vec<V3> = outline.iter().map(|p| [p[0], p[1], 0.0]).collect();
    points.extend(outline.iter().map(|p| [p[0], p[1], 10.0]));
    let mut prism = Vec::new();
    for i in 1..5u32 {
        prism.push([0, i + 1, i]);
        prism.push([6, 6 + i, 6 + i + 1]);
    }
    for i in 0..6u32 {
        let j = (i + 1) % 6;
        prism.push([i, j, 6 + j]);
        prism.push([i, 6 + j, 6 + i]);
    }
    let base = points.len() as u32;
    points.extend([
        [4.0, 5.0, 5.0],
        [9.0, 4.0, 5.000_000_3],
        [4.0, 9.5, 5.000_000_7],
        [7.0, 4.0, 5.000_001_9],
    ]);
    let mut out: Vec<Tri> = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
        .map(|t: Tri| t.map(|c| c + base))
        .to_vec();
    if volume(&points, &out) < 0.0 {
        for t in &mut out {
            t.swap(1, 2);
        }
    }
    for t in &out {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let centre = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
        assert_ne!(side_of_plane(&points, *t, centre), Some(0), "{t:?}");
    }
    let mut given = prism.clone();
    given.extend(out.iter().map(|t| [t[0], t[2], t[1]]));
    let mut expected = prism.clone();
    expected.extend(&out);
    let mut tris = given.clone();
    by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert_eq!(
        windings(&tris),
        windings(&expected),
        "the prism looks out and the flat tetrahedron in its notch is turned out"
    );
}

#[test]
fn a_cavity_given_with_doubled_facets_keeps_the_way_most_copies_run() {
    // #26138's hollow box, each facet of its inner box given three times: twice looking in and
    // once looking out, and then twice looking out and once, last, looking in. The copies most
    // run decide: a cavity (936 mm³), then a solid inside the box, material over material
    // (1064 mm³). In the second, the last copy alone, or no vote at all (a tie at depth one,
    // turned in by parity), would give 936.
    for (copies, held) in [
        ([true, false, true], 1000.0 - 64.0),
        ([false, false, true], 1000.0 + 64.0),
    ] {
        let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
        let (inner, inner_triangles) = cuboid([3.0; 3], [7.0; 3]);
        let base = points.len() as u32;
        points.extend(inner);
        for &[a, b, c] in &inner_triangles {
            let (a, b, c) = (a + base, b + base, c + base);
            triangles.extend(copies.map(
                |looking_in| {
                    if looking_in {
                        [a, c, b]
                    } else {
                        [a, b, c]
                    }
                },
            ));
        }
        assert_solid(&repaired(&points, &triangles), held, 1e-9);
    }
}

#[test]
fn a_facet_split_on_all_three_sides_still_counts_its_way() {
    // CodeRabbit's case: the tetrahedron's base A-C-B meets T-junctions at the middle of all
    // three of its sides, so the repair leaves no side of it whole. Four of its seven given
    // facets look out and three look in: without the base's vote, a tie would turn the
    // tetrahedron inward by its nesting.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d) = (base, base + 1, base + 2, base + 3);
    let (mab, mbc, mca) = (base + 4, base + 5, base + 6);
    points.extend([
        [4.0, 4.0, 4.0],
        [6.0, 4.0, 4.0],
        [4.0, 6.0, 4.0],
        [4.0, 4.0, 6.0],
        [5.0, 4.0, 4.0],
        [5.0, 5.0, 4.0],
        [4.0, 5.0, 4.0],
    ]);
    triangles.extend([
        [a, c, b],
        [a, d, mab],
        [mab, b, d],
        [b, d, mbc],
        [mbc, c, d],
        [c, d, mca],
        [mca, a, d],
    ]);
    assert_solid(&repaired(&points, &triangles), 1000.0 + 8.0 / 6.0, 1e-9);
}

#[test]
fn a_pyramid_whose_apex_a_needle_collapse_moves_keeps_its_way() {
    // A square pyramid inside a box. Its apex is given twice: D in side A-B-D, and E, 5.7 µm
    // from D on the line D-B, in sides E-B-C, E-C-F and E-F-A, closed by a needle D-B-E (0 µm
    // high, under `SLIVER`) and a facet A-D-E. The repair collapses the needle's short edge, E
    // into D, so E-C-F and E-F-A then lie 4.2 µm off the planes they were given in. As given,
    // the base looks out, A-B-D and E-B-C look in, E-C-F and E-F-A look out: four out of six.
    // Followed through the collapse, the pyramid stays a solid; without E-C-F and E-F-A the
    // vote would tie and its nesting would turn it inward.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, f, d, e) = (base, base + 1, base + 2, base + 3, base + 4, base + 5);
    let apex = [5.0, 5.0, 6.0];
    let toward_b = [1.0, -1.0, -2.0].map(|x: f64| x * 0.0057 / 6.0_f64.sqrt());
    points.extend([
        [4.0, 4.0, 4.0],
        [6.0, 4.0, 4.0],
        [6.0, 6.0, 4.0],
        [4.0, 6.0, 4.0],
        apex,
        [
            apex[0] + toward_b[0],
            apex[1] + toward_b[1],
            apex[2] + toward_b[2],
        ],
    ]);
    // The pyramid closed over D, looking out, to set the way of every facet.
    let mut closed = vec![
        [a, c, b],
        [a, f, c],
        [a, b, d],
        [b, c, d],
        [c, f, d],
        [f, a, d],
    ];
    if volume(&points, &closed) < 0.0 {
        for t in &mut closed {
            t.swap(1, 2);
        }
    }
    let solid = volume(&points, &closed);
    let to_e = |t: Tri| t.map(|x| if x == d { e } else { x });
    let (ab, bc, cf, fa) = (closed[2], to_e(closed[3]), to_e(closed[4]), to_e(closed[5]));
    // The needle and A-D-E close the seam between D and E the way the sides run.
    let seam_db = if ab.contains(&b) && sides(ab).contains(&(b, d)) {
        [d, b, e]
    } else {
        [b, d, e]
    };
    let seam_ad = if sides(ab).contains(&(d, a)) {
        [a, d, e]
    } else {
        [d, a, e]
    };
    let flip = |t: Tri| [t[0], t[2], t[1]];
    triangles.extend([
        closed[0],
        closed[1],
        flip(ab),
        flip(bc),
        cf,
        fa,
        seam_db,
        seam_ad,
    ]);
    let r = repaired(&points, &triangles);
    assert!(r.report.slivers_removed > 0, "{:?}", r.report);
    assert_solid(&r, 1000.0 + solid, 1e-6);
}

#[test]
fn a_facet_whose_corner_the_passes_renamed_keeps_its_way() {
    // A tetrahedron inside a box, as the passes leave it, and its facets as given: two of them
    // named corner E, 5.7 µm from D, which a collapse made D (recorded for each facet it
    // moved, as `remove_slivers` records it). Moved to D they lie up
    // to 4.6 µm off the planes they were given in, too far to be found there; followed through
    // the records, they are found whole and keep their votes. A-C-B, B-C-E and C-A-E look out
    // and A-B-D looks in, so the tetrahedron stays a solid; without B-C-E and C-A-E the vote
    // would tie and its nesting would turn it inward.
    let (mut points, triangles) = cuboid([0.0; 3], [10.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d, e) = (base, base + 1, base + 2, base + 3, base + 4);
    points.extend([
        [4.0, 4.0, 4.0],
        [6.0, 4.0, 4.0],
        [4.0, 6.0, 4.0],
        [4.0, 4.0, 6.0],
        [3.996, 4.0, 5.996],
    ]);
    let mut tetra = vec![[a, c, b], [a, b, d], [b, c, d], [c, a, d]];
    if volume(&points, &tetra) < 0.0 {
        for t in &mut tetra {
            t.swap(1, 2);
        }
    }
    let mut given = triangles.clone();
    for (k, t) in tetra.iter().enumerate() {
        let t = t.map(|x| if x == d && k >= 2 { e } else { x });
        given.push(if k == 1 { [t[0], t[2], t[1]] } else { t });
    }
    let mut mesh = triangles;
    mesh.extend(tetra.iter().copied());
    let moves: Vec<(Tri, Tri)> = given
        .iter()
        .filter(|t| t.contains(&e))
        .map(|t| (*t, t.map(|x| if x == e { d } else { x })))
        .collect();
    let solid = volume(&points, &tetra);
    let mut tris = mesh.clone();
    by_nesting(&points, &mut tris, &given, &moves, NEVER).unwrap();
    assert!(
        (volume(&points, &tris) - (1000.0 + solid)).abs() < 1e-9,
        "{}",
        volume(&points, &tris)
    );
    // Not followed, the two facets have no vote and the tetrahedron turns inward.
    let mut tris = mesh;
    by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(
        (volume(&points, &tris) - (1000.0 - solid)).abs() < 1e-9,
        "{}",
        volume(&points, &tris)
    );
}

#[test]
fn a_split_corner_near_two_sides_keeps_the_side_it_was_split_on() {
    // CodeRabbit's case: the base A-C-B is 1.4 µm wide, and M, where it is split, lies within
    // the weld of both A-B (0.86 µm) and A-C (0.58 µm). Read on A-C, the piece A-C-M would lie
    // all on that side, with no area in the facet, so M is read on A-B, where the split put it,
    // and the piece runs the base's way. With A-M-D and C-A-D given reversed, the base is one
    // of three votes out of five, and the tetrahedron stays a solid, its volume added.
    // In both mirror images, so the facets run round both ways.
    for mirror in [1.0, -1.0] {
        let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
        let base = points.len() as u32;
        let (a, b, c, d, m) = (base, base + 1, base + 2, base + 3, base + 4);
        let at = |p: V3| [p[0] + 4.0, mirror * p[1] + 5.0, p[2] + 4.0];
        points.extend([
            at([0.0, 0.0, 0.0]),
            at([2.0, 0.0, 0.0]),
            at([1.4, 0.0014, 0.0]),
            at([0.0, 0.0, 2.0]),
            at([1.0, 0.0007, 0.0005]),
        ]);
        let mut closed = vec![
            [a, c, m],
            [m, c, b],
            [a, m, d],
            [m, b, d],
            [b, c, d],
            [c, a, d],
        ];
        let mut tetra = vec![[a, c, b], [a, m, d], [m, b, d], [b, c, d], [c, a, d]];
        if volume(&points, &closed) < 0.0 {
            for t in closed.iter_mut().chain(tetra.iter_mut()) {
                t.swap(1, 2);
            }
        }
        let solid = volume(&points, &closed);
        for t in tetra.iter_mut().skip(1).step_by(3) {
            t.swap(1, 2);
        }
        triangles.extend(tetra);
        let r = repaired(&points, &triangles);
        assert_solid(&r, 1000.0 + solid, 1e-9);
    }
}

#[test]
fn a_narrow_facet_split_across_its_edge_keeps_its_way() {
    // CodeRabbit's case: the base A-C-B is 0.3 µm wide, and its open edge A-B is split at M,
    // 0.9 µm outside it (the splitter takes a corner up to a weld off an edge). Both pieces
    // then have their centres outside the base, yet their corners lie round its edge and go
    // its way, so it keeps its vote; with A-M-D and C-A-D given reversed it is one of three
    // votes out of five, and the tetrahedron stays a solid, its volume added. In both mirror
    // images, so the facets run round both ways.
    for mirror in [1.0, -1.0] {
        let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
        let base = points.len() as u32;
        let (a, b, c, d, m) = (base, base + 1, base + 2, base + 3, base + 4);
        let at = |p: V3| [p[0] + 4.0, mirror * p[1] + 5.0, p[2] + 4.0];
        points.extend([
            at([0.0, 0.0, 0.0]),
            at([2.0, 0.0, 0.0]),
            at([1.4, 0.0003, 0.0]),
            at([0.0, 0.0, 2.0]),
            at([1.0, -0.0009, 0.0]),
        ]);
        let mut closed = vec![
            [a, c, m],
            [m, c, b],
            [a, m, d],
            [m, b, d],
            [b, c, d],
            [c, a, d],
        ];
        let mut tetra = vec![[a, c, b], [a, m, d], [m, b, d], [b, c, d], [c, a, d]];
        if volume(&points, &closed) < 0.0 {
            for t in closed.iter_mut().chain(tetra.iter_mut()) {
                t.swap(1, 2);
            }
        }
        let solid = volume(&points, &closed);
        for t in tetra.iter_mut().skip(1).step_by(3) {
            t.swap(1, 2);
        }
        triangles.extend(tetra);
        let r = repaired(&points, &triangles);
        assert_solid(&r, 1000.0 + solid, 1e-9);
    }
}

#[test]
fn reading_the_shells_bounds_is_charged_and_polled() {
    // Two cubes apart, given looking out: nothing to search for, yet each of the 24 facets is
    // read four times, for its shell's bounds, for the index of facets, for its vote and to
    // look itself up, and
    // each read is charged (so polled).
    let (mut points, mut triangles) = cuboid([0.0; 3], [1.0; 3]);
    let (far_points, far_triangles) = cuboid([5.0; 3], [6.0; 3]);
    let base = points.len() as u32;
    points.extend(far_points);
    triangles.extend(far_triangles.iter().map(|t| t.map(|c| c + base)));
    let mut tris = triangles.clone();
    assert_eq!(
        by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap(),
        96
    );
    // 400 cubes apart, 4,800 facets: 19,200 units, so the cancel is asked at 4,096, 8,192,
    // 12,288 and 16,384, the first while the bounds are read (a cancel there stops the pass
    // before any facet is indexed), once before that, when the shells are grouped, and once
    // after the votes, before the mesh returns. Without the bounds charged it would be asked
    // five times.
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    for i in 0..400u32 {
        let (p, t) = cuboid(
            [f64::from(i) * 2.0, 0.0, 0.0],
            [f64::from(i) * 2.0 + 1.0, 1.0, 1.0],
        );
        let base = points.len() as u32;
        points.extend(p);
        triangles.extend(t.iter().map(|t| t.map(|c| c + base)));
    }
    let asked = std::cell::Cell::new(0);
    let count = || {
        asked.set(asked.get() + 1);
        false
    };
    let mut tris = triangles.clone();
    assert_eq!(
        by_nesting(&points, &mut tris, &triangles, &[], &count).unwrap(),
        19_200
    );
    assert_eq!(asked.get(), 6);
}

#[test]
fn a_piece_with_two_corners_at_one_place_says_nothing_of_the_way() {
    // CodeRabbit's case: the base A-B-C of a tetrahedron is split on A-B at two corners, M1
    // and M2, 0.9 µm below and above its midpoint. The pieces A-M1-C, M1-M2-C and M2-B-C, as
    // the split recorded them, all run the base's way (M1-M2-C, with two corners at one place
    // round the edge, could not tell its way by where its corners lie), so the base votes. The
    // tetrahedron lies in a box's material (one deep), its base given the way it runs and two
    // of its four sides reversed: the base's vote is the one that tells it was given looking
    // out, and it stays so (without that vote, a tie, parity would make it a cavity). (It lay
    // in a cavity of the box before, given inside out, and stayed so: a review on #26759 made a
    // shell in a void a solid whatever its votes, so the case moved into material, where the
    // votes still decide.)
    let (mut points, box_tris) = cuboid([0.0; 3], [10.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d, m1, m2) = (base, base + 1, base + 2, base + 3, base + 4, base + 5);
    points.extend([
        [4.0, 4.0, 4.0],
        [6.0, 4.0, 4.0],
        [4.0, 6.0, 4.0],
        [4.0, 4.0, 6.0],
        [5.0, 4.0, 3.9991],
        [5.0, 4.0, 4.0009],
    ]);
    let mut closed = vec![
        [a, m1, c],
        [m1, m2, c],
        [m2, b, c],
        [a, d, m1],
        [m1, d, m2],
        [m2, d, b],
        [b, d, c],
        [c, d, a],
    ];
    let mut tetra = vec![[a, b, c], [a, d, m1], [m2, d, b], [b, d, c], [c, d, a]];
    if volume(&points, &closed) < 0.0 {
        for t in closed.iter_mut().chain(tetra.iter_mut()) {
            t.swap(1, 2);
        }
    }
    let solid = volume(&points, &closed);
    let splits = split_records(tetra[0], a, b, &[m1, m2]);
    for t in tetra.iter_mut().skip(1).step_by(2) {
        t.swap(1, 2);
    }
    let mut given = box_tris.clone();
    given.extend(&tetra);
    let mut tris = box_tris.clone();
    tris.extend(&closed);
    by_nesting(&points, &mut tris, &given, &splits, NEVER).unwrap();
    let v = volume(&points, &tris);
    let held = 1000.0 + solid;
    assert!((v - held).abs() < 1e-9, "{v} vs {held}");
}

#[test]
fn shells_that_hold_only_a_corner_of_another_are_passed_over() {
    // CodeRabbit's case, smaller: 3,000 long thin tetrahedra side by side along a diagonal,
    // each given inside out. Each one's lowest corner lies within the bounds of every one
    // before it, but its whole bounds within none, so the tree, asked for what can hold the
    // whole bounds, passes them over; asked for the lowest corner it would weigh 4.5 million
    // pairs.
    let (mut points, mut given, mut expected) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..3_000u32 {
        let d = f64::from(i) * 3.0;
        let base = points.len() as u32;
        points.extend([
            [0.0, d, 0.0],
            [200_000.0, 200_000.0 + d, 0.0],
            [0.0, 1.0 + d, 0.0],
            [0.0, d, 1.0],
        ]);
        let mut out = vec![[0, 1, 2], [0, 3, 1], [1, 3, 2], [2, 3, 0]]
            .into_iter()
            .map(|t: Tri| t.map(|c| c + base))
            .collect::<Vec<_>>();
        if volume(&points, &out) < 0.0 {
            for t in &mut out {
                t.swap(1, 2);
            }
        }
        given.extend(out.iter().map(|t| [t[0], t[2], t[1]]));
        expected.extend(out);
    }
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(tris == expected, "every shell looks out");
    assert!(work < 1_000_000, "{work}");
}

#[test]
fn a_ray_reads_inside_outside_on_a_facet_and_grazing_an_edge() {
    // A 10 mm cube looking out: a ray up from its middle leaves through the top (1), one from
    // beside it meets nothing (0), and one from below it enters and leaves (0); a point on the
    // top lies on a facet; a ray up the line where the top's two facets meet is taken as moved
    // an infinitesimal step, through exactly one of them, and reads 1, as the solid angle of
    // every facet does.
    let (points, triangles) = cuboid([0.0; 3], [10.0; 3]);
    let mut work = 0;
    let grid = FacetGrid::new(&points, &triangles, &mut work, NEVER).unwrap();
    let read = |at: V3| ray_reading(&points, &triangles, &grid, at, &mut 0, NEVER).unwrap();
    assert_eq!(read([2.0, 7.0, 5.0]), Reading::Number(1.0));
    assert_eq!(read([12.0, 7.0, 5.0]), Reading::Number(0.0));
    assert_eq!(read([2.0, 7.0, -5.0]), Reading::Number(0.0));
    assert_eq!(read([2.0, 7.0, 10.0]), Reading::On);
    // (5, 5) lies on the line where the top's two facets meet.
    let edge_up = [5.0, 5.0, 5.0];
    assert_eq!(read(edge_up), Reading::Number(1.0));
    assert!(matches!(
        winding(&points, &triangles, edge_up, &mut 0, NEVER).unwrap(),
        Reading::Number(w) if (w - 1.0).abs() < 1e-9
    ));
}

#[test]
fn a_facet_split_at_a_cap_keeps_its_vote() {
    // CodeRabbit's case: a tetrahedron A-B-C-D in a box, its base split at M, 50 nm inside the
    // base off the 10 mm edge A-B, into A-C-M and M-C-B, with the cap A-M-B filling the gap
    // (a sliver: it goes, and the facet A-B-D across its long edge is split at M). With C-A-M
    // and C-A-D given reversed, the base's other piece, B-C-D and A-B-D give three votes to
    // two for the way it was given, if A-B-D's pieces still count for it: the tetrahedron
    // stays a solid, its volume added. Without them the votes tie, and parity makes it a
    // cavity.
    let (mut points, mut triangles) = cuboid([0.0; 3], [20.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d, m) = (base, base + 1, base + 2, base + 3, base + 4);
    points.extend([
        [5.0, 5.0, 5.0],
        [15.0, 5.0, 5.0],
        [5.0, 15.0, 5.0],
        [5.0, 5.0, 15.0],
        [10.0, 5.000_05, 5.0],
    ]);
    let after = [
        [a, c, m],
        [m, c, b],
        [b, c, d],
        [c, a, d],
        [a, m, d],
        [m, b, d],
    ];
    let solid = volume(&points, &after);
    assert!(solid > 0.0);
    triangles.extend([
        [a, b, d],
        [a, m, b],
        [c, a, m],
        [m, c, b],
        [b, c, d],
        [a, c, d],
    ]);
    let r = repaired(&points, &triangles);
    assert_eq!(r.report.slivers_removed, 1, "{:?}", r.report);
    assert_solid(&r, 8000.0 + solid, 1e-9);
}

#[test]
fn a_cancel_before_one_shell_returns_is_seen() {
    // A mesh of one shell returns before any work is charged, so the cancel is asked there.
    let (points, triangles) = cuboid([0.0; 3], [10.0; 3]);
    let mut tris = triangles.clone();
    assert_eq!(
        by_nesting(&points, &mut tris, &triangles, &[], &|| true),
        Err(RepairError::Cancelled)
    );
    assert_eq!(
        by_nesting(&points, &mut tris, &triangles, &[], NEVER),
        Ok(0)
    );
}

#[test]
fn a_point_on_a_facet_or_its_edge_reads_on_and_one_beside_it_does_not() {
    // CodeRabbit's case: the cube [0, 2]³ and the point (1, 1, 2), on the diagonal the top's
    // two facets share. In the top's plane exactly, the point lies on both facets' edge: on
    // the shell, not a number, by the ray (moved an infinitesimal step into one of the two) and
    // by the solid angle (where the rounded `sqrt(2) sqrt(2)` made the corners seem seen round
    // less than a half turn). A point in that plane beside the cube is not on it, and reads 0.
    let (points, triangles) = cuboid([0.0; 3], [2.0; 3]);
    let grid = FacetGrid::new(&points, &triangles, &mut 0, NEVER).unwrap();
    let on_edge = [1.0, 1.0, 2.0];
    assert_eq!(
        ray_reading(&points, &triangles, &grid, on_edge, &mut 0, NEVER),
        Ok(Reading::On)
    );
    assert_eq!(
        winding(&points, &triangles, on_edge, &mut 0, NEVER),
        Ok(Reading::On)
    );
    assert_eq!(
        winding(&points, &triangles, [0.5, 1.5, 2.0], &mut 0, NEVER),
        Ok(Reading::On)
    );
    assert!(matches!(
        winding(&points, &triangles, [3.0, 1.0, 2.0], &mut 0, NEVER),
        Ok(Reading::Number(w)) if w.abs() < 1e-9
    ));
}

#[test]
fn a_side_with_a_subnormal_corner_is_decided_in_whole_numbers() {
    // A facet with a corner at 1e-310 mm (subnormal), whose products floating-point expansions
    // cannot make: the side is decided in whole numbers instead (each coordinate a whole
    // multiple of 2^-1074), so a point in its plane well off its edges reads On, by the ray and
    // by the solid angle alike, and one a subnormal off the plane is off it.
    let tiny = 1e-310;
    let points = vec![
        [tiny, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, -10.0],
    ];
    let triangles = vec![[0, 1, 2], [0, 3, 1], [1, 3, 2], [2, 3, 0]];
    let at = [2.0, 3.0, 0.0];
    assert_eq!(side_of_plane(&points, [0, 1, 2], at), Some(0));
    assert_eq!(
        side_of_plane(&points, [0, 1, 2], [2.0, 3.0, tiny]),
        Some(-1)
    );
    assert_eq!(
        side_of_plane(&points, [0, 1, 2], [2.0, 3.0, -tiny]),
        Some(1)
    );
    assert_eq!(
        winding(&points, &triangles, at, &mut 0, NEVER),
        Ok(Reading::On)
    );
    let grid = FacetGrid::new(&points, &triangles, &mut 0, NEVER).unwrap();
    assert_eq!(
        ray_reading(&points, &triangles, &grid, at, &mut 0, NEVER),
        Ok(Reading::On)
    );
    // The turns and volumes in whole numbers themselves, where every product is subnormal.
    assert_eq!(exact::turn([0.0, 0.0], [1.0, 0.0], [0.5, tiny]), Some(1));
    assert_eq!(exact::turn([0.0, 0.0], [1.0, 0.0], [0.5, -tiny]), Some(-1));
    assert_eq!(exact::turn([0.0, 0.0], [1.0, 0.0], [0.5, 0.0]), Some(0));
    assert_eq!(
        exact::turn(
            [tiny, tiny],
            [3.0 * tiny, 2.0 * tiny],
            [5.0 * tiny, 3.0 * tiny]
        ),
        Some(0)
    );
    let (a, b, c) = ([tiny, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert_eq!(exact::volume(a, b, c, [0.25, 0.25, tiny]), Some(-1));
    assert_eq!(exact::volume(a, b, c, [0.25, 0.25, 0.0]), Some(0));
    assert_eq!(exact::volume(a, b, c, [f64::NAN, 0.0, 0.0]), None);
    assert_eq!(
        exact::volume(a, b, c, [f64::MAX, f64::MAX, f64::MIN]),
        Some(1)
    );
}

#[test]
fn a_facet_on_a_line_adds_nothing() {
    // CodeRabbit's case: the facet (0, 0, 0), (0, 1, 0), (0, 2, 0) is a line (as the facet
    // (1e-90, 0, 0), (4e-90, 1, 0), (2e-90, 2, 0) became when its x was snapped to 0). A point on
    // that line, in the facet's plane, is on no area of it: it reads 0 there, not Unknown, so a
    // probe there is still read.
    let points: Vec<V3> = vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 2.0, 0.0]];
    assert!(matches!(
        winding(&points, &[[0, 1, 2]], [0.0, 0.5, 0.0], &mut 0, NEVER),
        Ok(Reading::Number(w)) if w == 0.0
    ));
}

#[test]
fn a_shell_given_inward_in_the_notch_of_a_concave_one_is_turned_out() {
    // CodeRabbit's case: an L-shaped prism (10 × 10 × 10 mm, a 6 × 6 mm notch) looking out, and
    // a unit tetrahedron in the notch, within the prism's bounds but outside its material,
    // given looking in. Its probes read 0 against the prism: it lies inside no shell, so it is
    // turned out, whatever way it was given.
    let outline = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 4.0],
        [4.0, 4.0],
        [4.0, 10.0],
        [0.0, 10.0],
    ];
    let mut points: Vec<V3> = outline.iter().map(|p| [p[0], p[1], 0.0]).collect();
    points.extend(outline.iter().map(|p| [p[0], p[1], 10.0]));
    let mut prism = Vec::new();
    for i in 1..5u32 {
        prism.push([0, i + 1, i]);
        prism.push([6, 6 + i, 6 + i + 1]);
    }
    for i in 0..6u32 {
        let j = (i + 1) % 6;
        prism.push([i, j, 6 + j]);
        prism.push([i, 6 + j, 6 + i]);
    }
    assert!(volume(&points, &prism) > 0.0);
    let base = points.len() as u32;
    points.extend([
        [6.0, 6.0, 4.0],
        [7.0, 6.0, 4.0],
        [6.0, 7.0, 4.0],
        [6.0, 6.0, 5.0],
    ]);
    let out: Vec<Tri> = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
        .map(|t: Tri| t.map(|c| c + base))
        .to_vec();
    let mut given = prism.clone();
    given.extend(out.iter().map(|t| [t[0], t[2], t[1]]));
    let mut expected = prism.clone();
    expected.extend(&out);
    let mut tris = given.clone();
    by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(
        tris == expected,
        "the tetrahedron in the notch was left looking in"
    );
    let r = repaired(&points, &given);
    assert_solid(&r, 640.0 + 1.0 / 6.0, 1e-9);
}

#[test]
fn a_shell_crossing_another_gets_one_way_whatever_facet_comes_first() {
    // #26939: an L-shaped prism (10 x 10 x 10 mm, a 6 x 6 mm notch) looking out, and a cuboid
    // from [1, 1, 4] to [7, 7, 6] given looking in. Its bounds lie inside the prism's, but it
    // crosses the prism's notch walls, so some of its probes lie in the prism's material and
    // some in the notch. The probe that decides used to be the first in the facets' order, so
    // the cuboid stayed a cavity or was turned out depending on which facet came first. Now the
    // probes go in the order of their corners' places, so every order gives one answer. The
    // test runs the cuboid's 12 facets starting at each of them, and each facet's corners
    // starting at each corner, and asserts the cuboid's signed volume is the same every time.
    let outline = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 4.0],
        [4.0, 4.0],
        [4.0, 10.0],
        [0.0, 10.0],
    ];
    let mut points: Vec<V3> = outline.iter().map(|p| [p[0], p[1], 0.0]).collect();
    points.extend(outline.iter().map(|p| [p[0], p[1], 10.0]));
    let mut prism = Vec::new();
    for i in 1..5u32 {
        prism.push([0, i + 1, i]);
        prism.push([6, 6 + i, 6 + i + 1]);
    }
    for i in 0..6u32 {
        let j = (i + 1) % 6;
        prism.push([i, j, 6 + j]);
        prism.push([i, 6 + j, 6 + i]);
    }
    let base = points.len() as u32;
    let (box_points, box_tris) = cuboid([1.0, 1.0, 4.0], [7.0, 7.0, 6.0]);
    points.extend(box_points);
    // given looking in
    let inward: Vec<Tri> = box_tris
        .iter()
        .map(|t| [t[0] + base, t[2] + base, t[1] + base])
        .collect();
    let mut ways = Vec::new();
    for start in 0..inward.len() {
        for turn in 0..3 {
            let mut order: Vec<Tri> = inward
                .iter()
                .cycle()
                .skip(start)
                .take(inward.len())
                .map(|t| {
                    let mut t = *t;
                    t.rotate_left(turn);
                    t
                })
                .collect();
            let mut given = prism.clone();
            given.append(&mut order);
            let mut tris = given.clone();
            by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
            let cuboid_volume = volume(&points, tris.get(prism.len()..).unwrap_or_default());
            ways.push((start, turn, cuboid_volume > 0.0));
        }
    }
    let first = ways.first().map(|w| w.2);
    let differing: Vec<_> = ways.iter().filter(|w| Some(w.2) != first).collect();
    assert!(
        differing.is_empty(),
        "the cuboid's way depends on the facet order: {} of {} orders (start, turn, out) differ from the first: {differing:?}",
        differing.len(),
        ways.len()
    );
}

#[test]
fn a_shell_whose_centres_all_round_off_its_planes_is_still_placed() {
    // CodeRabbit's case: the L-shaped prism above, and in its notch a tetrahedron whose corners
    // are such that no facet centre lies in its facet's plane exactly once rounded, so every
    // centre is passed over before the prism is read. Its corners, read exactly, place it
    // outside the prism, and it is turned out; given looking in inside the prism's material,
    // it stays a cavity. A centre nudged into either tetrahedron would place it the same way,
    // so the test also asserts (by `DECIDED_BY`) that a corner placed it: without the corner
    // stage, the nudge does, and the test fails.
    let outline = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 4.0],
        [4.0, 4.0],
        [4.0, 10.0],
        [0.0, 10.0],
    ];
    let mut points: Vec<V3> = outline.iter().map(|p| [p[0], p[1], 0.0]).collect();
    points.extend(outline.iter().map(|p| [p[0], p[1], 10.0]));
    let mut prism = Vec::new();
    for i in 1..5u32 {
        prism.push([0, i + 1, i]);
        prism.push([6, 6 + i, 6 + i + 1]);
    }
    for i in 0..6u32 {
        let j = (i + 1) % 6;
        prism.push([i, j, 6 + j]);
        prism.push([i, 6 + j, 6 + i]);
    }
    let corners = [
        [0.1, 0.2, 0.3],
        [1.3, 0.05, 0.1],
        [0.15, 1.4, 0.25],
        [0.2, 0.3, 1.35],
    ];
    let mut faces: Vec<Tri> = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    if volume(&corners, &faces) < 0.0 {
        for t in &mut faces {
            t.swap(1, 2);
        }
    }
    for (o, inside) in [([6.0, 6.0, 4.0], false), ([1.0, 1.0, 4.0], true)] {
        let mut points = points.clone();
        let base = points.len() as u32;
        points.extend(corners.map(|c| [c[0] + o[0], c[1] + o[1], c[2] + o[2]]));
        let out: Vec<Tri> = faces.iter().map(|t| t.map(|c| c + base)).collect();
        for t in &out {
            let [a, b, c] = t.map(|i| points[i as usize]);
            let centre = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
            assert_ne!(side_of_plane(&points, *t, centre), Some(0), "{t:?}");
        }
        let mut given = prism.clone();
        given.extend(out.iter().map(|t| [t[0], t[2], t[1]]));
        let mut expected = prism.clone();
        if inside {
            expected.extend(out.iter().map(|t| [t[0], t[2], t[1]]));
        } else {
            expected.extend(&out);
        }
        let mut tris = given.clone();
        DECIDED_BY.with(|d| d.borrow_mut().clear());
        by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
        assert!(
            tris == expected,
            "the tetrahedron at {o:?} was turned the wrong way"
        );
        // a review on #26759: the nudged centres would place it the same way, so the
        // corners are asserted to be what placed it
        assert_eq!(
            DECIDED_BY.with(|d| d.borrow().clone()),
            vec![1],
            "the tetrahedron at {o:?} was not placed by a corner"
        );
    }
}

#[test]
fn a_facet_is_not_taken_for_a_line_from_one_projection() {
    // CodeRabbit's case: e = 2^-27 and the facet (0, 0, 0), (0, 1, 1 + e), (0, 2(1 - e), 2),
    // whose rounded normal is 0, so the first projection tried is onto XY, where its exact turn
    // is 0. Onto YZ it has area: the point (0, 3/4 - e/2, 3/4 + e/4) inside it is on it.
    let e = 1.0 / 134_217_728.0;
    let points = vec![
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 1.0 + e],
        [0.0, 2.0 * (1.0 - e), 2.0],
    ];
    let at = [0.0, 0.75 - e / 2.0, 0.75 + e / 4.0];
    assert_eq!(side_of_plane(&points, [0, 1, 2], at), Some(0));
    assert_eq!(in_facet(&points, [0, 1, 2], at), Some(true));
    assert_eq!(
        winding(&points, &[[0, 1, 2]], at, &mut 0, NEVER),
        Ok(Reading::On)
    );
}

#[test]
fn a_cancel_while_the_votes_are_counted_is_seen_before_the_shortcut_returns() {
    // Two cubes given looking out: the votes say every shell keeps its way, so nothing is
    // searched for, in 96 units, too few to poll. The cancel is asked twice, before the shells
    // are read and before that shortcut returns; one asked for only the second time stops it.
    let (mut points, mut triangles) = cuboid([0.0; 3], [1.0; 3]);
    let (far_points, far_triangles) = cuboid([5.0; 3], [6.0; 3]);
    let base = points.len() as u32;
    points.extend(far_points);
    triangles.extend(far_triangles.iter().map(|t| t.map(|c| c + base)));
    let polls = std::cell::Cell::new(0u64);
    let counting = || {
        polls.set(polls.get() + 1);
        false
    };
    let mut tris = triangles.clone();
    assert_eq!(
        by_nesting(&points, &mut tris, &triangles, &[], &counting),
        Ok(96)
    );
    assert_eq!(polls.get(), 2);
    let asked = std::cell::Cell::new(0u64);
    let cancel_second = || {
        asked.set(asked.get() + 1);
        asked.get() >= 2
    };
    let mut tris = triangles.clone();
    assert_eq!(
        by_nesting(&points, &mut tris, &triangles, &[], &cancel_second),
        Err(RepairError::Cancelled)
    );
}

#[test]
fn the_tree_lookup_itself_sees_a_cancel() {
    // The lookup charges each node it looks at: started one unit short of a poll, it asks,
    // and a cancel stops the lookup itself.
    let bounds: Vec<(V3, V3)> = (0..100u32)
        .map(|i| {
            let o = [f64::from(i) * 2.0, 0.0, 0.0];
            (o, [o[0] + 1.0, 1.0, 1.0])
        })
        .collect();
    let tree = ShellTree::new(&bounds, &mut 0, NEVER).unwrap();
    let point = ([0.5, 0.5, 0.5], [0.5, 0.5, 0.5]);
    let mut work = WINDING_POLL - 1;
    assert!(matches!(
        tree.holding(point, &mut work, &|| true),
        Err(RepairError::Cancelled)
    ));
    let mut work = 0;
    assert_eq!(tree.holding(point, &mut work, &|| true), Ok(vec![0]));
}

#[test]
fn probes_up_the_axis_of_a_fan_are_read_without_a_full_scan() {
    // CodeRabbit's case: a cylinder of 120,000 facets (30,000 sides, its caps fans round centre
    // corners on its axis), 23,000 mm tall, looking out, and 11,000 tetrahedra stacked up the
    // axis, each with a facet whose centre lies on the axis, given inward. A ray up z from such
    // a centre would have every facet of both fans (60,000) beside it, and 11,000 of them 660
    // million units, past the limit; the ray runs along x instead, where only the few sides it
    // meets lie by it, so the cavities are found inside and kept. The grids along x and y are
    // made once.
    let (mut points, mut triangles) = cylinder(30_000, 10.0, 23_000.0);
    let mut expected = triangles.clone();
    for k in 0..11_000u32 {
        let z = 10.0 + 2.0 * f64::from(k);
        let base = points.len() as u32;
        points.extend([
            [-1.0, -1.0, z],
            [2.0, -1.0, z],
            [-1.0, 2.0, z],
            [0.0, 0.0, z + 1.0],
        ]);
        let mut out: Vec<Tri> = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
            .map(|t: Tri| t.map(|c| c + base))
            .to_vec();
        if volume(&points, &out) < 0.0 {
            for t in &mut out {
                t.swap(1, 2);
            }
        }
        let inward: Vec<Tri> = out.iter().map(|t| [t[0], t[2], t[1]]).collect();
        triangles.extend(&inward);
        expected.extend(&inward);
    }
    let mut tris = triangles.clone();
    let work = by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert!(tris == expected, "a cavity on the axis was turned out");
    assert!(work < 50_000_000, "{work}");
    eprintln!("work for 11,000 probes up a fan's axis: {work}");
}

#[test]
fn a_facet_two_of_whose_corners_became_one_still_counts_by_its_piece() {
    // CodeRabbit's case: the base A-C-B of a tetrahedron split at M, a weld off A-B, into
    // A-C-M and M-C-B, and C then collapsed into A: the base has no area left, and A-C-M none,
    // but M-C-B lives on as M-A-B (recorded as the collapse moved it), a facet of the thin
    // tetrahedron A-M-B-D left in a box. With A-M-D given looking out and M-B-D looking in, the
    // base's vote, by M-A-B, decides: the tetrahedron stays a solid. Without it the votes tie,
    // and parity makes it a cavity.
    let (mut points, mut triangles) = cuboid([0.0; 3], [20.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d, m) = (base, base + 1, base + 2, base + 3, base + 4);
    points.extend([
        [5.0, 5.0, 5.0],
        [15.0, 5.0, 5.0],
        [5.0, 15.0, 5.0],
        [5.0, 5.0, 15.0],
        [10.0, 5.0004, 5.0],
    ]);
    let mut tetra = vec![[a, b, m], [a, m, d], [m, b, d], [b, a, d]];
    if volume(&points, &tetra) < 0.0 {
        for t in &mut tetra {
            t.swap(1, 2);
        }
    }
    let solid = volume(&points, &tetra);
    let outward = |x: Tri| {
        tetra
            .iter()
            .any(|y| sorted_tri(*y) == sorted_tri(x) && runs_forward(*y) == runs_forward(x))
    };
    // The base as given, the way that leaves its piece M-A-B looking out.
    let whole = if outward([m, a, b]) {
        [a, c, b]
    } else {
        [a, b, c]
    };
    let mut splits = split_records(whole, a, b, &[m]);
    // The collapse of C into A, recorded for each piece it moved and left with an area.
    let moves: Vec<(Tri, Tri)> = splits
        .iter()
        .map(|(_, piece)| (*piece, piece.map(|x| if x == c { a } else { x })))
        .filter(|(_, moved)| moved[0] != moved[1] && moved[1] != moved[2] && moved[2] != moved[0])
        .collect();
    assert_eq!(moves.len(), 1);
    splits.extend(moves);
    let side = |x: Tri| if outward(x) { x } else { [x[0], x[2], x[1]] };
    let amd = side([a, m, d]);
    let mbd = side([m, b, d]);
    let mut given = triangles.clone();
    given.extend([whole, amd, [mbd[0], mbd[2], mbd[1]]]);
    triangles.extend(&tetra);
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &given, &splits, NEVER).unwrap();
    let v = volume(&points, &tris);
    assert!(
        (v - (8000.0 + solid)).abs() < 1e-9,
        "{v} vs {}",
        8000.0 + solid
    );
}

#[test]
fn a_silhouette_corner_reads_on() {
    // CodeRabbit's case: a tetrahedron whose corner (1, 0, 0) lies on its shadow's outline. The
    // ray up from it, moved an infinitesimal step, misses every facet round it, but the corner
    // lies on the shell: On, not 0. A point beside it, (1.5, 0, 0), reads 0.
    let points = vec![
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let grid = FacetGrid::new(&points, &triangles, &mut 0, NEVER).unwrap();
    assert_eq!(
        ray_reading(&points, &triangles, &grid, points[0], &mut 0, NEVER),
        Ok(Reading::On)
    );
    assert_eq!(
        ray_reading(&points, &triangles, &grid, [1.5, 0.0, 0.0], &mut 0, NEVER),
        Ok(Reading::Number(0.0))
    );
    // And its other case: the tetrahedron (0, 0, 0), (4, 0, 1), (0, 4, 2), (1, 1, 4) at its
    // corner of greatest x.
    let points = vec![
        [0.0, 0.0, 0.0],
        [4.0, 0.0, 1.0],
        [0.0, 4.0, 2.0],
        [1.0, 1.0, 4.0],
    ];
    let mut triangles = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    if volume(&points, &triangles) < 0.0 {
        for t in &mut triangles {
            t.swap(1, 2);
        }
    }
    let grid = FacetGrid::new(&points, &triangles, &mut 0, NEVER).unwrap();
    assert_eq!(
        ray_reading(&points, &triangles, &grid, points[1], &mut 0, NEVER),
        Ok(Reading::On)
    );
}

#[test]
fn a_plate_a_hair_above_a_face_is_inside_not_on_it() {
    // CodeRabbit's case: a 10 mm cube looking out, and inside it a plate 2e-81 mm thick whose
    // bottom lies 2e-81 mm above the cube's bottom, given with as many facets each way. Read
    // over its corners as given, the plate lies inside the cube, not on its face (snapping
    // coordinates that small to 0 would put it there), so with the votes tied, parity makes it
    // a cavity of the cube.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let (plate_points, plate) = cuboid([2.0, 2.0, 2e-81], [8.0, 8.0, 4e-81]);
    let base = points.len() as u32;
    points.extend(plate_points);
    let plate: Vec<Tri> = plate.iter().map(|t| t.map(|c| c + base)).collect();
    let flip = |x: &Tri| [x[0], x[2], x[1]];
    let mut given = triangles.clone();
    given.extend(
        plate
            .iter()
            .enumerate()
            .map(|(i, x)| if i % 2 == 0 { *x } else { flip(x) }),
    );
    let mut expected = triangles.clone();
    expected.extend(plate.iter().map(flip));
    triangles.extend(&plate);
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(
        tris == expected,
        "the plate was not made a cavity of the cube"
    );
}

#[test]
fn shells_nested_round_one_centre_are_looked_up_without_a_full_scan() {
    // CodeRabbit's case, 3,001 deep: cubes nested round one centre, every other one given
    // looking in (the outermost looking out). All centres tie, so the tree halves them by size; a cube given looking in
    // looks in once it lies inside one shell, so its search stops at the first that holds it,
    // and the work stays far below weighing every larger cube for each (millions of units).
    let (mut points, mut triangles, mut given) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..3001u32 {
        let r = f64::from(i) + 1.0;
        let (p, cube) = cuboid([-r; 3], [r; 3]);
        let base = points.len() as u32;
        points.extend(p);
        for t in cube {
            let t = t.map(|c| c + base);
            triangles.push(t);
            given.push(if i % 2 == 1 { [t[0], t[2], t[1]] } else { t });
        }
    }
    let mut tris = triangles.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(tris == given, "a cube was turned");
    assert!(work < 1_000_000, "{work}");
    eprintln!("work for 3,001 nested cubes: {work}");
}

#[test]
fn copies_of_one_facet_split_into_many_pieces_are_followed_once() {
    // CodeRabbit's case, smaller: a box and a tetrahedron inside it whose facet A-B-C was split
    // at 5,000 corners along A-B (its neighbour B-A-D with it), given 5,000 times over, all one
    // way round, and once the other way; its two other facets given the other way. The copies
    // are followed through the 5,001 pieces once, not once each (25 million units), and their
    // sum (4,999 one way) still counts for the facet: 4,999 votes against 2, so the
    // tetrahedron stays as it was given, a solid in the box (counted once, the copies would be
    // outvoted 1 to 2, and it would be made a cavity).
    let (mut points, mut triangles) = cuboid([0.0, -10.0, -10.0], [6000.0, 20.0, 20.0]);
    let base = points.len() as u32;
    let (a, b, c, d) = (base, base + 1, base + 2, base + 3);
    points.extend([
        [20.0, 0.0, 0.0],
        [5020.0, 0.0, 0.0],
        [20.0, 10.0, 0.0],
        [20.0, 0.0, 10.0],
    ]);
    let mut tetra = vec![[a, c, b], [a, b, d], [b, c, d], [c, a, d]];
    if volume(&points, &tetra) < 0.0 {
        for x in &mut tetra {
            x.swap(1, 2);
        }
    }
    let on: Vec<u32> = (1..=5000u32)
        .map(|k| {
            points.push([20.0 + f64::from(k) * 0.999_8, 0.0, 0.0]);
            base + 3 + k
        })
        .collect();
    let (abc, abd) = (tetra[0], tetra[1]);
    let mut pieces = split_records(abc, a, b, &on);
    let mut splits = pieces.clone();
    let side = split_records(abd, a, b, &on);
    splits.extend(&side);
    pieces.extend(side);
    let mut given = triangles.clone();
    given.extend(std::iter::repeat_n(abc, 5000));
    given.push([abc[0], abc[2], abc[1]]);
    given.extend([tetra[2], tetra[3]].map(|x| [x[0], x[2], x[1]]));
    triangles.extend(pieces.iter().map(|(_, piece)| *piece));
    triangles.extend([tetra[2], tetra[3]]);
    let mut tris = triangles.clone();
    let work = by_nesting(&points, &mut tris, &given, &splits, NEVER).unwrap();
    assert!(tris == triangles, "the tetrahedron was turned");
    assert!(work < 1_000_000, "{work}");
    eprintln!("work for 5,001 copies of a facet split in 5,001 pieces: {work}");
}

#[test]
fn a_facet_reached_both_ways_round_by_its_pieces_has_no_vote() {
    // CodeRabbit's case, by its records: a facet G split into two pieces, which a merge of
    // crowded corners then moved onto one facet X of a tetrahedron, one piece each way round (a
    // third facet over X's corners outvoted the pair the merge made, so one copy survived, and
    // both pieces lead to it). G's pieces disagree, so G has no vote. The tetrahedron, in a box,
    // has two other facets given its way and one the other: with no vote from G, two to one,
    // it stays a solid. Followed only the first way met (against X), G would tie the votes, and
    // parity would make it a cavity of the box.
    let (mut points, mut triangles) = cuboid([0.0; 3], [20.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d) = (base, base + 1, base + 2, base + 3);
    points.extend([
        [5.0, 5.0, 5.0],
        [15.0, 5.0, 5.0],
        [5.0, 15.0, 5.0],
        [5.0, 5.0, 15.0],
    ]);
    let mut tetra = vec![[a, c, b], [a, b, d], [b, c, d], [c, a, d]];
    if volume(&points, &tetra) < 0.0 {
        for x in &mut tetra {
            x.swap(1, 2);
        }
    }
    let solid = volume(&points, &tetra);
    // G and its pieces, over corners of their own (as they were named before the merge).
    let (g, p, q) = (base + 4, base + 7, base + 10);
    points.extend([[1.0, 1.0, 1.0]; 9]);
    let whole = [g, g + 1, g + 2];
    let (first, second) = ([p, p + 1, p + 2], [q, q + 1, q + 2]);
    let x = tetra[0];
    let splits = vec![
        (whole, first),
        (whole, second),
        (first, x),
        (second, [x[0], x[2], x[1]]),
    ];
    let mut given = triangles.clone();
    given.extend([
        whole,
        tetra[1],
        tetra[2],
        [tetra[3][0], tetra[3][2], tetra[3][1]],
    ]);
    triangles.extend(&tetra);
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &given, &splits, NEVER).unwrap();
    let v = volume(&points, &tris);
    assert!(
        (v - (8000.0 + solid)).abs() < 1e-9,
        "{v} vs {}",
        8000.0 + solid
    );
}

#[test]
fn shells_nested_with_tied_votes_take_their_count_from_the_shell_round_them() {
    // CodeRabbit's case: 15,000 cubes nested round one centre, half-widths 1 to 15,000 mm, each
    // given with six facets looking out and six looking in, so every vote ties and each cube's
    // way is the parity of the cubes round it. Each cube reads the cube right round it (the
    // smallest round it) and counts one more than it, not every cube round it (each probe at
    // least 8 facets: 899 million units, past the limit). The outermost is a solid, the next a
    // cavity, and so on.
    let n = 15_000u32;
    let (mut points, mut triangles, mut given, mut expected) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..n {
        let r = f64::from(i) + 1.0;
        let (p, cube) = cuboid([-r; 3], [r; 3]);
        let base = points.len() as u32;
        points.extend(p);
        // Cubes round this one: n - 1 - i; inside an odd number, it is a cavity.
        let cavity = (n - 1 - i) % 2 == 1;
        for (k, x) in cube.iter().enumerate() {
            let x = x.map(|c| c + base);
            let turned = [x[0], x[2], x[1]];
            triangles.push(x);
            given.push(if k % 2 == 0 { x } else { turned });
            expected.push(if cavity { turned } else { x });
        }
    }
    let mut tris = triangles.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(tris == expected, "a cube was placed wrong");
    assert!(work < 20_000_000, "{work}");
    eprintln!("work for 15,000 nested cubes with tied votes: {work}");
}

/// A prism over the quadrilateral `ring` (its corners counterclockwise seen from above), from
/// `z = low` to `z = high`, facing out.
fn prism(ring: [[f64; 2]; 4], low: f64, high: f64) -> (Vec<V3>, Vec<Tri>) {
    let mut points: Vec<V3> = ring.iter().map(|[x, y]| [*x, *y, low]).collect();
    points.extend(ring.iter().map(|[x, y]| [*x, *y, high]));
    let mut tris = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for k in 0..4u32 {
        let next = (k + 1) % 4;
        tris.extend([[k, next, next + 4], [k, next + 4, k + 4]]);
    }
    (points, tris)
}

/// A square ring 1 mm tall, `inner` to `outer` mm from its axis (z), facing out.
fn square_ring(inner: f64, outer: f64) -> (Vec<V3>, Vec<Tri>) {
    let square = |h: f64| [[-h, -h], [h, -h], [h, h], [-h, h]];
    let mut points: Vec<V3> = Vec::new();
    for (h, z) in [(outer, 0.0), (outer, 1.0), (inner, 0.0), (inner, 1.0)] {
        points.extend(square(h).map(|[x, y]| [x, y, z]));
    }
    // Outer bottom 0..4, outer top 4..8, inner bottom 8..12, inner top 12..16.
    let mut tris = Vec::new();
    for k in 0..4u32 {
        let n = (k + 1) % 4;
        tris.extend([
            [k, n, n + 4],
            [k, n + 4, k + 4],
            [k + 8, n + 12, n + 8],
            [k + 8, k + 12, n + 12],
            [k + 4, n + 4, n + 12],
            [k + 4, n + 12, k + 12],
            [k, n + 8, n],
            [k, k + 8, n + 8],
        ]);
    }
    (points, tris)
}

#[test]
fn a_centre_rounded_off_its_facet_is_not_read() {
    // CodeRabbit's case: X = 2^29, u = 2^-23 (a unit in the last place at X). A tetrahedron
    // with its base (X, 0, 0), (X, 1, 0), (X + u, 8, 0) and apex (X, 0, 0.0005), given looking
    // in, its base first, in a prism from z = -1 to 2 over (X - u, -5.5), (X + 10, -5.5),
    // (X + 10, 10.5), (X + u, 10.5), whose slanted side passes a hair from the base. The base's
    // centre rounds to (X, 3, 0): in its plane, but beside the base and outside the prism. It
    // is not read, and a probe on its facet places the tetrahedron inside the prism: a cavity,
    // as it was given. Read, the rounded centre made it a solid.
    let x = f64::from_bits((1023 + 29) << 52);
    let u = f64::from_bits((1023 - 23) << 52);
    let (mut points, mut triangles) = prism(
        [
            [x - u, -5.5],
            [x + 10.0, -5.5],
            [x + 10.0, 10.5],
            [x + u, 10.5],
        ],
        -1.0,
        2.0,
    );
    let base = points.len() as u32;
    points.extend([
        [x, 0.0, 0.0],
        [x, 1.0, 0.0],
        [x + u, 8.0, 0.0],
        [x, 0.0, 0.0005],
    ]);
    let (a, b, c, d) = (base, base + 1, base + 2, base + 3);
    // Signed volume of facets, read from the tetrahedron's first corner (small differences,
    // exact).
    let shifted = |tris: &[Tri]| {
        let o = points[a as usize];
        let moved: Vec<V3> = points.iter().map(|p| sub(*p, o)).collect();
        volume(&moved, tris)
    };
    // Looking in: the base first.
    let mut tetra = vec![[a, b, c], [a, d, b], [b, d, c], [c, d, a]];
    if shifted(&tetra) > 0.0 {
        for t in &mut tetra {
            t.swap(1, 2);
        }
    }
    assert!(shifted(&tetra) < 0.0);
    assert!(tetra[0].iter().all(|k| *k != d), "the base comes first");
    triangles.extend(&tetra);
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    let start = triangles.len() - 4;
    assert!(shifted(&tris[start..]) < 0.0, "the cavity was turned out");
    assert!(shifted(&tris[..start]) > 0.0, "the prism was turned in");
}

#[test]
fn rings_round_one_axis_are_passed_over_without_reading_each_pair() {
    // CodeRabbit's case: 25,000 square rings 1 mm tall round one axis, ring i from 3i + 1 to
    // 3i + 2 mm from it (800,000 facets), given looking in. Each ring's bounds hold the bounds
    // of every smaller one, though no ring lies inside another. Past a few shells found by
    // bounds, only the shells a ray up from a corner of the ring meets are read: none, so
    // each ring is a solid, turned out, at about 25 million units, not one unit per pair of
    // rings (625 million, past the limit). Then the same rings in a box given looking out:
    // the ray meets the box's lid, so each ring is the box's cavity, and stays so.
    let n = 25_000u32;
    let (mut points, mut rings) = (Vec::new(), Vec::new());
    for i in 0..n {
        let r = f64::from(3 * i);
        let (p, ring) = square_ring(r + 1.0, r + 2.0);
        let base = points.len() as u32;
        points.extend(p);
        rings.extend(ring.iter().map(|x| x.map(|c| c + base)));
    }
    let solid = volume(&points, &rings);
    assert!(solid > 0.0);
    let given: Vec<Tri> = rings.iter().map(|x| [x[0], x[2], x[1]]).collect();
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    let v = volume(&points, &tris);
    assert!((v - solid).abs() < 1e-6 * solid, "{v} vs {solid}");
    assert_eq!(windings(&tris), windings(&rings), "each ring is turned out");
    assert!(work < 100_000_000, "{work}");
    eprintln!("work for 25,000 rings round one axis: {work}");
    // In a box, given looking out: each ring is a cavity.
    let edge = f64::from(3 * n) + 5.0;
    let (p, lid) = cuboid([-edge, -edge, -1.0], [edge, edge, 2.0]);
    let base = points.len() as u32;
    points.extend(p);
    let mut given = given;
    given.extend(lid.iter().map(|x| x.map(|c| c + base)));
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert_eq!(
        windings(&tris),
        windings(&given),
        "each ring stays a cavity, looking in, and the box looks out"
    );
    let whole = (2.0 * edge) * (2.0 * edge) * 3.0;
    let v = volume(&points, &tris);
    assert!(
        (v - (whole - solid)).abs() < 1e-6 * whole,
        "{v} vs {}",
        whole - solid
    );
    assert!(work < 200_000_000, "{work}");
    eprintln!("work for 25,000 rings in a box: {work}");
}

#[test]
fn rings_whose_ray_is_dense_ask_the_ray_once() {
    // CodeRabbit's case on #26759: 600 square rings of the test above turned so their common
    // axis is x, (x, y, z) -> (z, x, y), given looking in. A ray up from a ring now passes
    // through the shadows of every larger ring, so it finds too many facets and gives no list,
    // and the search by bounds goes on. The ray is asked once per ring, not again before every
    // larger ring still to give (which charged about a billion units for 2,000 rings, past the
    // limit). Each ring is a solid, turned out.
    let n = 600u32;
    let (mut points, mut rings) = (Vec::new(), Vec::new());
    for i in 0..n {
        let r = f64::from(3 * i);
        let (p, ring) = square_ring(r + 1.0, r + 2.0);
        let base = points.len() as u32;
        points.extend(p.iter().map(|q| [q[2], q[0], q[1]]));
        rings.extend(ring.iter().map(|x| x.map(|c| c + base)));
    }
    let solid = volume(&points, &rings);
    assert!(solid > 0.0);
    let given: Vec<Tri> = rings.iter().map(|x| [x[0], x[2], x[1]]).collect();
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    let v = volume(&points, &tris);
    assert!((v - solid).abs() < 1e-6 * solid, "{v} vs {solid}");
    eprintln!("work for {n} rings across the ray: {work}");
    assert_eq!(windings(&tris), windings(&rings), "each ring is turned out");
    // 7.1 million units; before the dense search was remembered, 52.1 million (and 2,000
    // rings went past the limit)
    assert!(work < 20_000_000, "{work}");
}

/// `n` square rings of [`square_ring`], ring i from 3i + 1 to 3i + 2 mm from their common
/// axis, all given looking in, with their coordinates turned by `turn` (so the common axis can
/// be x or y), and the volume they hold as solids.
fn rings_round_an_axis(n: u32, turn: fn(V3) -> V3) -> (Vec<V3>, Vec<Tri>, f64) {
    let (mut points, mut rings) = (Vec::new(), Vec::new());
    for i in 0..n {
        let r = f64::from(3 * i);
        let (p, ring) = square_ring(r + 1.0, r + 2.0);
        let base = points.len() as u32;
        points.extend(p.iter().map(|q| turn(*q)));
        rings.extend(ring.iter().map(|x| x.map(|c| c + base)));
    }
    let solid = volume(&points, &rings);
    let given: Vec<Tri> = rings.iter().map(|x| [x[0], x[2], x[1]]).collect();
    (points, given, solid)
}

#[test]
fn rings_round_x_or_y_are_searched_along_their_own_axis() {
    // #26934: 2,000 rings round x, or round y, given looking in. A ray up z from a ring passes
    // through the shadows of every larger ring, so the search for the shells round each ring
    // asked it, found too many facets, and went on through every larger ring by bounds: work
    // growing with the square of their number (73.5 million units for 2,000 rings round x,
    // and 25,000 rings went past the limit). The ray now runs along the first axis with few
    // facets by it: along the rings' own axis, a ray from a ring meets only that ring's
    // neighbours. Each ring is a solid, turned out.
    let round_x: fn(V3) -> V3 = |q| [q[2], q[0], q[1]];
    let round_y: fn(V3) -> V3 = |q| [q[1], q[2], q[0]];
    for (name, turn) in [("x", round_x), ("y", round_y)] {
        let (points, given, solid) = rings_round_an_axis(2000, turn);
        assert!(solid > 0.0);
        let mut tris = given.clone();
        let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
        let v = volume(&points, &tris);
        assert!(
            (v - solid).abs() < 1e-6 * solid,
            "round {name}: {v} vs {solid}"
        );
        let turned_out: Vec<Tri> = given.iter().map(|x| [x[0], x[2], x[1]]).collect();
        assert_eq!(
            windings(&tris),
            windings(&turned_out),
            "round {name}: each ring turned out"
        );
        eprintln!("work for 2,000 rings round {name}: {work}");
        assert!(work < 15_000_000, "round {name}: {work}");
    }
}

#[test]
fn a_side_a_move_would_change_is_not_read_moved() {
    // CodeRabbit's case, h = 2^-266 mm: a wedge over y = 1..9, its floor at z = -1 and its roof
    // through (x, z) = (1e-310, 0), (4, 2h), (16, 2), and two boxes given looking in: one at
    // x = 0.25..0.5, y = 2..4, z = h/2..1, strictly over the roof (but within the wedge's
    // bounds), its bottom facets first; one at x = 8..10, z = -0.5..0, strictly under it. Which
    // side of the roof the first box's bottom lies on cannot be told exactly (a product with a
    // subnormal factor), so that probe goes unread (snapped, it read inside), and a probe that
    // can be told places the box: over the roof, it is turned out; the box under the roof is a
    // cavity, and stays.
    let h = f64::from_bits((1023 - 266) << 52);
    let section = [
        [1e-310, -1.0],
        [16.0, -1.0],
        [16.0, 2.0],
        [4.0, 2.0 * h],
        [1e-310, 0.0],
    ];
    let mut points: Vec<V3> = Vec::new();
    for y in [1.0, 9.0] {
        points.extend(section.map(|[x, z]| [x, y, z]));
    }
    let mut wedge: Vec<Tri> = Vec::new();
    for k in 0..5u32 {
        let next = (k + 1) % 5;
        wedge.extend([[k, next, next + 5], [k, next + 5, k + 5]]);
    }
    wedge.extend([
        [0, 2, 1],
        [0, 3, 2],
        [0, 4, 3],
        [5, 6, 7],
        [5, 7, 8],
        [5, 8, 9],
    ]);
    if volume(&points, &wedge) < 0.0 {
        for x in &mut wedge {
            x.swap(1, 2);
        }
    }
    let mut triangles = wedge.clone();
    let mut expected = wedge.clone();
    for (low, high, cavity) in [
        ([0.25, 2.0, h / 2.0], [0.5, 4.0, 1.0], false),
        ([8.0, 2.0, -0.5], [10.0, 4.0, 0.0], true),
    ] {
        let (p, mut cube) = cuboid(low, high);
        let base = points.len() as u32;
        points.extend(p);
        // The bottom facets first.
        cube.sort_by_key(|x| x.iter().any(|c| points[(*c + base) as usize][2] != low[2]));
        for x in cube {
            let x = x.map(|c| c + base);
            let turned = [x[0], x[2], x[1]];
            triangles.push(turned);
            expected.push(if cavity { turned } else { x });
        }
    }
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert!(tris == expected, "a box was placed wrong");
}

#[test]
fn a_turn_whose_products_underflow_is_made_exactly() {
    // CodeRabbit's case: u the least subnormal, e = 2^-54, a = (1.5 + 4e, 9u), b = (0.5 + 2e,
    // 3u), c = (e, 0). The turn is exactly 0, but the rounded products are 5u and 4u and the
    // relative error bound rounds to 0: the filter would say counter-clockwise. Below its range
    // the turn is made exactly.
    let u = f64::from_bits(1);
    let e = f64::from_bits((1023 - 54) << 52);
    let (a, b, c) = ([1.5 + 4.0 * e, 9.0 * u], [0.5 + 2.0 * e, 3.0 * u], [e, 0.0]);
    assert_eq!(orient_xy(a, b, c), Some(0));
    assert_eq!(exact::turn(a, b, c), Some(0));
    // An ordinary turn still takes the rounded path's answer.
    assert_eq!(orient_xy([0.0, 0.0], [1.0, 0.0], [0.0, 1.0]), Some(1));
}

#[test]
fn cavities_under_fanned_faces_are_read_without_a_full_scan() {
    // CodeRabbit's case: a cube from -1 to 1 mm whose faces are fans of 10,000 facets round
    // their centres (2,500 along each edge), looking out, and 19,683 small tetrahedra in its
    // positive octant given looking in. A ray from a probe there along any axis has thousands
    // of a fan's slivers whose bounds hold it; cut into slabs, a sliver's bounds hold only the
    // points by it, so each probe looks at a few hundred facets at most, not 10,000 on each
    // axis (past the work limit). The cavities stay cavities.
    let n = 2500u32;
    let mut points: Vec<V3> = Vec::new();
    let mut corner_of: HashMap<[u64; 3], u32> = HashMap::new();
    let mut corner = |p: V3, points: &mut Vec<V3>| -> u32 {
        *corner_of.entry(p.map(f64::to_bits)).or_insert_with(|| {
            points.push(p);
            (points.len() - 1) as u32
        })
    };
    let at = |i: u32| -1.0 + 2.0 * f64::from(i) / f64::from(n);
    let mut cube: Vec<Tri> = Vec::new();
    for axis in 0..3usize {
        for side in [-1.0, 1.0] {
            let place = |u: f64, v: f64| -> V3 {
                let mut p = [0.0; 3];
                p[axis] = side;
                p[(axis + 1) % 3] = u;
                p[(axis + 2) % 3] = v;
                p
            };
            // The rim, once round the face.
            let mut rim: Vec<V3> = Vec::new();
            for i in 0..n {
                rim.push(place(at(i), -1.0));
            }
            for i in 0..n {
                rim.push(place(1.0, at(i)));
            }
            for i in 0..n {
                rim.push(place(at(n - i), 1.0));
            }
            for i in 0..n {
                rim.push(place(-1.0, at(n - i)));
            }
            let centre = corner(place(0.0, 0.0), &mut points);
            let ids: Vec<u32> = rim.iter().map(|p| corner(*p, &mut points)).collect();
            for k in 0..ids.len() {
                let (a, b) = (ids[k], ids[(k + 1) % ids.len()]);
                let mut t = [centre, a, b];
                let (pa, pb, pc) = (
                    points[t[0] as usize],
                    points[t[1] as usize],
                    points[t[2] as usize],
                );
                let normal = cross(sub(pb, pa), sub(pc, pa));
                if normal[axis] * side < 0.0 {
                    t.swap(1, 2);
                }
                cube.push(t);
            }
        }
    }
    let mut triangles = cube.clone();
    let mut expected = cube.clone();
    for i in 0..27u32 {
        for j in 0..27u32 {
            for k in 0..27u32 {
                let o = [i, j, k].map(|c| 0.02 + f64::from(c) / 28.0);
                let base = points.len() as u32;
                points.extend([
                    o,
                    [o[0] + 0.01, o[1], o[2]],
                    [o[0], o[1] + 0.01, o[2]],
                    [o[0], o[1], o[2] + 0.01],
                ]);
                let mut out: Vec<Tri> = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
                    .map(|t: Tri| t.map(|c| c + base))
                    .to_vec();
                if volume(&points, &out) < 0.0 {
                    for t in &mut out {
                        t.swap(1, 2);
                    }
                }
                let inward: Vec<Tri> = out.iter().map(|t| [t[0], t[2], t[1]]).collect();
                triangles.extend(&inward);
                expected.extend(&inward);
            }
        }
    }
    let mut tris = triangles.clone();
    let work = by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert!(tris == expected, "a cavity was turned out");
    assert!(work < 100_000_000, "{work}");
    eprintln!("work for 19,683 cavities under fanned faces: {work}");
}

#[test]
fn a_plate_over_a_roof_with_a_subnormal_corner_is_placed() {
    // CodeRabbit's case: the wedge above, its x and y 1e7 times larger (its least x still
    // 1e-310) and its roof flat at z = 0 from x = 1e-310 to 4e7, and two plates given looking
    // in: one at z = 1e-6..2e-6, strictly over the roof but within the wedge's bounds; one at
    // z = -0.5..-0.2, strictly under it. Every probe of the first plate meets a roof facet with
    // the subnormal corner: decided in whole numbers, it lies over it, so the plate is turned
    // out; the plate under the roof is a cavity, and stays.
    let section = [
        [1e-310, -1.0],
        [16e7, -1.0],
        [16e7, 2.0],
        [4e7, 0.0],
        [1e-310, 0.0],
    ];
    let mut points: Vec<V3> = Vec::new();
    for y in [1e7, 9e7] {
        points.extend(section.map(|[x, z]| [x, y, z]));
    }
    let mut wedge: Vec<Tri> = Vec::new();
    for k in 0..5u32 {
        let next = (k + 1) % 5;
        wedge.extend([[k, next, next + 5], [k, next + 5, k + 5]]);
    }
    wedge.extend([
        [0, 2, 1],
        [0, 3, 2],
        [0, 4, 3],
        [5, 6, 7],
        [5, 7, 8],
        [5, 8, 9],
    ]);
    if volume(&points, &wedge) < 0.0 {
        for x in &mut wedge {
            x.swap(1, 2);
        }
    }
    let mut triangles = wedge.clone();
    let mut expected = wedge.clone();
    for (low, high, cavity) in [
        ([2.5e6, 2e7, 1e-6], [5e6, 4e7, 2e-6], false),
        ([2.5e6, 2e7, -0.5], [5e6, 4e7, -0.2], true),
    ] {
        let (p, cube) = cuboid(low, high);
        let base = points.len() as u32;
        points.extend(p);
        for x in cube {
            let x = x.map(|c| c + base);
            let turned = [x[0], x[2], x[1]];
            triangles.push(turned);
            expected.push(if cavity { turned } else { x });
        }
    }
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert!(tris == expected, "a plate was placed wrong");
}

#[test]
fn parts_over_the_wide_roof_of_a_wedge_are_read_without_a_full_scan() {
    // CodeRabbit's case: a wedge 1,000 by 20,000 mm, its roof falling from z = 10 to 5 along x,
    // roof, floor and long sides cut into 10,000 strips along y, the sides once more at mid-
    // height, so its facets are typically no wider than 0 mm along x and the 40,000 roof and
    // floor strips each span 1,000 cells.
    // Over the roof, inside the wedge's bounds, 16,000 tetrahedra given inward, and under it a
    // cavity given inward. Each probe looks only at the strips near it, in a coarser grid,
    // not at all 40,000 (640 million units, past the limit): the tetrahedra over the roof are
    // turned out, the cavity stays.
    let strips = 10_000u32;
    let (length, width) = (20_000.0, 1_000.0);
    // Each cross-section: floor, the low side cut at mid-height, roof, the high side cut at
    // mid-height; so most facets (the sides', 80,000) are no wider than 0 mm along x.
    let ring = 6u32;
    let mut points: Vec<V3> = Vec::new();
    for i in 0..=strips {
        let y = length * f64::from(i) / f64::from(strips);
        points.extend([
            [0.0, y, 0.0],
            [width, y, 0.0],
            [width, y, 2.5],
            [width, y, 5.0],
            [0.0, y, 10.0],
            [0.0, y, 5.0],
        ]);
    }
    let mut wedge: Vec<Tri> = Vec::new();
    for i in 0..strips {
        let (s, n) = (ring * i, ring * i + ring);
        for k in 0..ring {
            let (p, q) = (s + k, s + (k + 1) % ring);
            let (pn, qn) = (n + k, n + (k + 1) % ring);
            wedge.extend([[p, q, qn], [p, qn, pn]]);
        }
    }
    // The ends, fanned round a centre each.
    for (s, y, near) in [(0, 0.0, true), (ring * strips, length, false)] {
        let centre = points.len() as u32;
        points.push([width / 2.0, y, 4.0]);
        for k in 0..ring {
            let (p, q) = (s + k, s + (k + 1) % ring);
            wedge.push(if near { [centre, q, p] } else { [centre, p, q] });
        }
    }
    if volume(&points, &wedge) < 0.0 {
        for t in &mut wedge {
            t.swap(1, 2);
        }
    }
    let mut triangles = wedge.clone();
    let mut expected = wedge.clone();
    let mut tetra_at =
        |o: V3, triangles: &mut Vec<Tri>, keep_inward: bool, expected: &mut Vec<Tri>| {
            let base = points.len() as u32;
            points.extend([
                o,
                [o[0] + 1.0, o[1], o[2]],
                [o[0], o[1] + 1.0, o[2]],
                [o[0], o[1], o[2] + 0.5],
            ]);
            let mut out: Vec<Tri> = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
                .map(|t: Tri| t.map(|c| c + base))
                .to_vec();
            if volume(&points, &out) < 0.0 {
                for t in &mut out {
                    t.swap(1, 2);
                }
            }
            let inward: Vec<Tri> = out.iter().map(|t| [t[0], t[2], t[1]]).collect();
            triangles.extend(&inward);
            expected.extend(if keep_inward { &inward } else { &out });
        };
    for k in 0..8000u32 {
        let y = 1.0 + 2.5 * f64::from(k);
        tetra_at([900.0, y, 7.0], &mut triangles, false, &mut expected);
        tetra_at([910.0, y, 7.0], &mut triangles, false, &mut expected);
    }
    tetra_at([100.0, 5000.0, 2.0], &mut triangles, true, &mut expected);
    let mut tris = triangles.clone();
    let work = by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert!(tris == expected, "a tetrahedron was placed wrong");
    assert!(work < 100_000_000, "{work}");
    eprintln!("work for 16,000 tetrahedra over a wedge's roof: {work}");
}

#[test]
fn parts_in_a_torus_opening_are_read_without_a_full_scan() {
    // CodeRabbit's case: a torus of 120,000 facets (major radius 500 mm, minor 50 mm) looking
    // out, 6,000 unit tetrahedra in a 100 × 60 grid at 2 mm pitch in its opening, and one in
    // its material, all given inside out. Every tetrahedron's bounds lie within the torus's,
    // so each is looked for inside it; a ray up from each reads only the torus facets over it
    // (none over the opening, one over the tube), not all 120,000 (720 million units, past the
    // limit). Those in the opening are turned out; the one in the material stays a cavity.
    let (rings, round) = (600u32, 100u32);
    let mut points = Vec::new();
    for i in 0..rings {
        let u = f64::from(i) / f64::from(rings) * std::f64::consts::TAU;
        for j in 0..round {
            let v = f64::from(j) / f64::from(round) * std::f64::consts::TAU;
            let r = 500.0 + 50.0 * det::cos(v);
            points.push([r * det::cos(u), r * det::sin(u), 50.0 * det::sin(v)]);
        }
    }
    let at = |i: u32, j: u32| (i % rings) * round + (j % round);
    let mut torus = Vec::new();
    for i in 0..rings {
        for j in 0..round {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            torus.extend([[a, b, c], [a, c, d]]);
        }
    }
    if volume(&points, &torus) < 0.0 {
        for t in &mut torus {
            t.swap(1, 2);
        }
    }
    let tetra = |o: V3, points: &mut Vec<V3>| -> Vec<Tri> {
        let base = points.len() as u32;
        points.extend([
            o,
            [o[0] + 1.0, o[1], o[2]],
            [o[0], o[1] + 1.0, o[2]],
            [o[0], o[1], o[2] + 1.0],
        ]);
        [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
            .map(|t: Tri| t.map(|c| c + base))
            .to_vec()
    };
    let (mut given, mut expected) = (torus.clone(), torus.clone());
    for i in 0..100u32 {
        for j in 0..60u32 {
            let o = [f64::from(i) * 2.0 - 100.0, f64::from(j) * 2.0 - 60.0, 0.0];
            let out = tetra(o, &mut points);
            given.extend(out.iter().map(|t| [t[0], t[2], t[1]]));
            expected.extend(out);
        }
    }
    let cavity = tetra([499.5, -0.5, -0.5], &mut points);
    let inward: Vec<Tri> = cavity.iter().map(|t| [t[0], t[2], t[1]]).collect();
    given.extend(&inward);
    expected.extend(&inward);
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(
        tris == expected,
        "a part in the opening stayed inside out, or the cavity turned"
    );
    assert!(work < 5_000_000, "{work}");
}

#[test]
fn a_nudged_probe_that_leaves_its_shell_is_not_used() {
    // Two shells on one surface: an L-shaped prism 1,000 mm tall, a 10 mm block with a flange
    // 0.1 µm thick and 1,000 mm long, given once looking in and once, over corners of its own,
    // looking out. Every facet centre of the first lies on a facet of the second, so a centre
    // is nudged into its own material, by a millionth of the facet's size: 1 µm on the
    // flange's face, through the flange and out of it. That probe is not used (the shell's own
    // winding number there is 0); the next, in the block, is, and the first shell is found
    // inside the second. Its votes tie (half its facets given each way), so that is what turns
    // it inward: found nowhere, or outside, it would be turned out.
    let outline = [
        [0.0, 0.0],
        [1000.0, 0.0],
        [1000.0, 1e-4],
        [10.0, 1e-4],
        [10.0, 10.0],
        [0.0, 10.0],
    ];
    let prism = |points: &mut Vec<V3>| -> Vec<Tri> {
        let base = points.len() as u32;
        for z in [0.0, 1000.0] {
            points.extend(outline.iter().map(|[x, y]| [*x, *y, z]));
        }
        let (lo, hi) = (|i: u32| base + i, |i: u32| base + 6 + i);
        // The sides first, the flange's long face the very first.
        let mut tris = Vec::new();
        for i in 0..6u32 {
            let j = (i + 1) % 6;
            tris.extend([[lo(i), lo(j), hi(j)], [lo(i), hi(j), hi(i)]]);
        }
        // The caps, as fans from the inner corner (3), which sees the whole L.
        for (i, j) in [(4, 5), (5, 0), (0, 1), (1, 2)] {
            tris.extend([[lo(3), lo(j), lo(i)], [hi(3), hi(i), hi(j)]]);
        }
        tris
    };
    let mut points = Vec::new();
    let mut first = prism(&mut points);
    let mut second = prism(&mut points);
    if volume(&points, &first) < 0.0 {
        for t in first.iter_mut().chain(second.iter_mut()) {
            t.swap(1, 2);
        }
    }
    assert!((volume(&points, &first) - (100.0 + 990.0 * 1e-4) * 1000.0).abs() < 1e-6);
    let mut given: Vec<Tri> = first
        .iter()
        .enumerate()
        .map(|(k, t)| if k % 2 == 0 { [t[0], t[2], t[1]] } else { *t })
        .collect();
    given.extend(&second);
    let mut expected: Vec<Tri> = first.iter().map(|t| [t[0], t[2], t[1]]).collect();
    expected.extend(&second);
    let mut tris = first.clone();
    tris.extend(&second);
    by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(tris == expected, "the first shell was turned out");
}

#[test]
fn a_cavity_a_hair_inside_a_huge_thin_box_stays_a_cavity() {
    // CodeRabbit's case: a box 8e8 mm across and 1e-6 mm thick, and a cavity 0.2 µm inside
    // each of its caps (its corners stay apart: the weld joins corners, not facets). The rounded volume a cap spans from a cavity facet's centre is too
    // small to tell its side, so the side is decided exactly, and the cavity is found inside.
    let (mut points, mut triangles) = cuboid([0.0; 3], [8e8, 8e8, 1e-6]);
    let (hole_points, hole_triangles) = cuboid([1e8, 5e7, 2e-7], [7e8, 6.5e8, 8e-7]);
    let base = points.len() as u32;
    points.extend(hole_points);
    triangles.extend(
        hole_triangles
            .iter()
            .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
    );
    let mut tris = triangles.clone();
    by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    assert!(tris == triangles, "the cavity was turned out");
    // And through the whole repair: 6.4e11 mm³ less the cavity's 2.16e11.
    let r = repaired(&points, &triangles);
    assert_solid(&r, 4.24e11, 1e-3);
}

#[test]
fn a_side_that_cannot_be_decided_is_not_taken_for_contact() {
    // CodeRabbit's case: the huge thin box with its lowest x at 1e-310 mm, a subnormal number
    // whose products floating-point expansions cannot make (and at 1e-200 mm, whose cube is too
    // small). Every side is decided in whole numbers, so the cavity is found inside the box and
    // stays a cavity, and the repair holds 6.4e11 mm³ less the cavity's 2.16e11. Taking an
    // undecided side for contact turned the cavity out. The cavity is given with tied votes
    // (half its facets each way), so only a decided reading keeps it a cavity: where it could
    // not be told, a tie turns it out (a review on #26759: given looking in, it stayed in
    // either way, and the test proved no reading).
    for least in [1e-310, 1e-200] {
        let (mut points, mut triangles) = cuboid([least, 0.0, 0.0], [8e8, 8e8, 1e-6]);
        let (hole_points, hole_triangles) = cuboid([1e8, 5e7, 2e-7], [7e8, 6.5e8, 8e-7]);
        let base = points.len() as u32;
        points.extend(hole_points);
        triangles.extend(
            hole_triangles
                .iter()
                .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
        );
        let mut tied = triangles.clone();
        for t in tied.iter_mut().skip(12).step_by(2) {
            t.swap(1, 2);
        }
        let mut tris = triangles.clone();
        by_nesting(&points, &mut tris, &tied, &[], NEVER).unwrap();
        assert!(tris == triangles, "the cavity was turned out at {least}");
        let r = repaired(&points, &triangles);
        assert_solid(&r, 4.24e11, 1e-3);
    }
}

#[test]
fn a_flat_facet_over_a_split_one_does_not_vote_for_it_in_any_order() {
    // CodeRabbit's cases: a flat tetrahedron (apex D 1.5 µm over its base) in a box, its base
    // A-C-B split at M; D first off the split edge, then right over M. The sides lie within
    // the weld of the base's plane and over it (with D over M, B-C-D and C-A-D even reach round
    // its edge), and run against it; the pieces A-C-M and M-C-B, which the split recorded as
    // the base's, run its way. Only the pieces vote for the base, whichever facet is met
    // first: with A-M-D and C-A-D given reversed, the base is one of three votes out of five,
    // and the tetrahedron stays a solid, in either order.
    for apex in [[7.0, 7.0, 5.0015], [10.0, 5.0, 5.0015]] {
        let (mut points, box_tris) = cuboid([0.0; 3], [20.0; 3]);
        let base = points.len() as u32;
        let (a, b, c, d, m) = (base, base + 1, base + 2, base + 3, base + 4);
        points.extend([
            [5.0, 5.0, 5.0],
            [15.0, 5.0, 5.0],
            [5.0, 15.0, 5.0],
            apex,
            [10.0, 5.0, 5.0],
        ]);
        let mut closed = vec![
            [a, m, d],
            [m, b, d],
            [b, c, d],
            [c, a, d],
            [a, c, m],
            [m, c, b],
        ];
        let mut tetra = vec![[a, c, b], [a, m, d], [m, b, d], [b, c, d], [c, a, d]];
        if volume(&points, &closed) < 0.0 {
            for t in closed.iter_mut().chain(tetra.iter_mut()) {
                t.swap(1, 2);
            }
        }
        let solid = volume(&points, &closed);
        let splits = split_records(tetra[0], a, b, &[m]);
        for t in tetra.iter_mut().skip(1).step_by(3) {
            t.swap(1, 2);
        }
        let mut given = box_tris.clone();
        given.extend(&tetra);
        for order in [closed.clone(), closed.iter().rev().copied().collect()] {
            let mut tris = box_tris.clone();
            tris.extend(&order);
            // `by_nesting` turns each shell out first, whatever way it is passed in.
            by_nesting(&points, &mut tris, &given, &splits, NEVER).unwrap();
            let v = volume(&points, &tris);
            let solid_kept = 8000.0 + solid;
            assert!((v - solid_kept).abs() < 1e-9, "{v} vs {solid_kept}");
        }
        // And through the whole repair, which makes the split itself.
        let mut triangles = box_tris.clone();
        triangles.extend(&tetra);
        let r = repaired(&points, &triangles);
        assert_solid(&r, 8000.0 + solid, 1e-9);
    }
}

#[test]
fn a_narrow_facet_split_off_its_plane_keeps_its_way() {
    // CodeRabbit's case: the base A-C-B is 0.2 µm wide (C 0.2 µm off A-B) and is split at M,
    // half the weld above A-B. Its pieces lean far off its plane, yet they run its way, so it
    // keeps its vote; with A-M-D and C-A-D given reversed it is one of three votes out of five,
    // and the tetrahedron stays a solid, its volume added.
    let (mut points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d, m) = (base, base + 1, base + 2, base + 3, base + 4);
    points.extend([
        [4.0, 4.0, 4.0],
        [6.0, 4.0, 4.0],
        [4.9, 4.0002, 4.0],
        [4.0, 4.0, 6.0],
        [5.0, 4.0, 4.0005],
    ]);
    // The closed tetrahedron the repair should make, and the facets as given.
    let mut closed = vec![
        [a, c, m],
        [m, c, b],
        [a, m, d],
        [m, b, d],
        [b, c, d],
        [c, a, d],
    ];
    let mut tetra = vec![[a, c, b], [a, m, d], [m, b, d], [b, c, d], [c, a, d]];
    if volume(&points, &closed) < 0.0 {
        for t in closed.iter_mut().chain(tetra.iter_mut()) {
            t.swap(1, 2);
        }
    }
    let solid = volume(&points, &closed);
    assert!(solid > 1e-4 && solid < 2e-4, "{solid}");
    for t in tetra.iter_mut().skip(1).step_by(3) {
        t.swap(1, 2);
    }
    triangles.extend(tetra);
    let r = repaired(&points, &triangles);
    // Turned inward, it would take `solid` away: 2.7e-4 mm³ from the right answer.
    assert_solid(&r, 1000.0 + solid, 1e-9);
}

#[test]
fn a_solid_split_at_a_t_junction_keeps_the_way_it_was_given() {
    // A tetrahedron given looking out inside a box (material over material, kept as given): its
    // facet A-B-C meets two facets that run to M, halfway along A-B, so the repair splits it. The
    // halves are not facets as given, but their corners are the tetrahedron's: it stays a solid,
    // its volume added, not taken away.
    let (mut points, triangles) = cuboid([0.0; 3], [10.0; 3]);
    let base = points.len() as u32;
    let (a, b, c, d, m) = (base, base + 1, base + 2, base + 3, base + 4);
    points.extend([
        [4.0, 4.0, 4.0],
        [6.0, 4.0, 4.0],
        [4.0, 6.0, 4.0],
        [4.0, 4.0, 6.0],
        [5.0, 4.0, 4.0],
    ]);
    let mut tetra = vec![[a, c, b], [a, m, d], [m, b, d], [b, c, d], [c, a, d]];
    if volume(&points, &tetra) < 0.0 {
        for t in &mut tetra {
            t.swap(1, 2);
        }
    }
    // As given, or with two of its five facets given the other way (A-M-D and C-A-D): most of
    // them still look out, so the tetrahedron stays a solid either way. And with M half the
    // weld off A-B (0.5 µm), which the repair still splits A-C-B at: its pieces then lean off
    // its plane, and still count its vote.
    for (reversed, lift) in [(false, 0.0), (true, 0.0), (true, 0.0005)] {
        let mut points = points.clone();
        if let Some(p) = points.get_mut(m as usize) {
            p[2] += lift;
        }
        let mut tetra = tetra.clone();
        if reversed {
            for t in tetra.iter_mut().skip(1).step_by(3) {
                t.swap(1, 2);
            }
        }
        let mut all = triangles.clone();
        all.extend(tetra);
        let r = repaired(&points, &all);
        // Lifting M by h takes the tetrahedron C-A-B-M away from it, 2h/3 mm³ (its base A-B-M
        // in the plane y = 4, h high, 2 mm from C): so M stays where it was (a split that put
        // it back on A-B would add that back); turned inward, the tetrahedron would take 4/3
        // mm³ away instead of adding it.
        assert_solid(&r, 1000.0 + 8.0 / 6.0 - 2.0 * lift / 3.0, 1e-9);
    }
}

#[test]
fn a_far_part_makes_no_cell_larger() {
    // 25,000 parts in a row given inside out, and one part 10⁸ mm away given looking out: each
    // part of the row is looked for, among shells the far one does not crowd together, so
    // every one is turned out within the work limit. Then the same with a box holding a cavity
    // given looking in: the cavity stays one. (Facets, not volumes, are compared: at 10⁸ mm a
    // volume sum loses its digits.) An index that put the whole row in one place would weigh
    // every part against every other, 625 million units, and fail with the work limit.
    let tetra = |o: V3, points: &mut Vec<V3>, triangles: &mut Vec<Tri>| {
        let base = points.len() as u32;
        points.extend([
            o,
            [o[0] + 1.0, o[1], o[2]],
            [o[0], o[1] + 1.0, o[2]],
            [o[0], o[1], o[2] + 1.0],
        ]);
        triangles
            .extend([[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]].map(|t: Tri| t.map(|c| c + base)));
    };
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    tetra([0.0; 3], &mut points, &mut triangles);
    assert!(
        (volume(&points, &triangles) - 1.0 / 6.0).abs() < 1e-12,
        "looking out"
    );
    for i in 1..25_000u32 {
        tetra([f64::from(i) * 3.0, 0.0, 0.0], &mut points, &mut triangles);
    }
    tetra([1e8, 1e8, 1e8], &mut points, &mut triangles);
    let mut given = triangles.clone();
    for t in given.iter_mut().take(4 * 25_000) {
        t.swap(1, 2);
    }
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(tris == triangles, "a part of the row was not turned out");
    assert!(work < 10_000_000, "{work}");
    let (box_points, box_triangles) = cuboid([-20.0, -20.0, -20.0], [-10.0, -10.0, -10.0]);
    let (hole_points, hole_triangles) = cuboid([-17.0, -17.0, -17.0], [-13.0, -13.0, -13.0]);
    let base = points.len() as u32;
    points.extend(box_points);
    triangles.extend(box_triangles.iter().map(|t| t.map(|c| c + base)));
    let base = points.len() as u32;
    points.extend(hole_points);
    triangles.extend(
        hole_triangles
            .iter()
            .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
    );
    let mut given = triangles.clone();
    for t in given.iter_mut().take(4 * 25_000) {
        t.swap(1, 2);
    }
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(
        tris == triangles,
        "a part was not turned out, or the cavity was"
    );
    assert!(work < 10_000_000, "{work}");
}

#[test]
fn shells_given_looking_out_are_not_looked_for() {
    // 25,000 long tetrahedra (100 × 1 × 1 mm) and 25,000 unit ones beside them, given looking
    // out, a cavity given looking in inside the first long one, and one unit tetrahedron far
    // off given inside out. That one has a vote against the way it was given, so the search
    // for what holds a shell runs; every other shell has a vote for its way and is not looked
    // for. The far one is turned out, the rest kept; the bound on the work sits between this
    // run and one that looks for every shell.
    let tetra = |o: V3, long: f64, points: &mut Vec<V3>, triangles: &mut Vec<Tri>| {
        let base = points.len() as u32;
        points.extend([
            o,
            [o[0] + long, o[1], o[2]],
            [o[0], o[1] + 1.0, o[2]],
            [o[0], o[1], o[2] + 1.0],
        ]);
        triangles
            .extend([[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]].map(|t: Tri| t.map(|c| c + base)));
    };
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..25_000u32 {
        tetra(
            [f64::from(i) * 110.0, 0.0, 0.0],
            100.0,
            &mut points,
            &mut triangles,
        );
        tetra(
            [f64::from(i) * 110.0, 3.0, 0.0],
            1.0,
            &mut points,
            &mut triangles,
        );
    }
    let base = points.len() as u32;
    points.extend([
        [1.0, 0.1, 0.1],
        [2.0, 0.1, 0.1],
        [1.0, 0.2, 0.1],
        [1.0, 0.1, 0.2],
    ]);
    triangles
        .extend([[0, 1, 2], [0, 3, 1], [1, 3, 2], [2, 3, 0]].map(|t: Tri| t.map(|c| c + base)));
    let mut given = triangles.clone();
    tetra([-1000.0; 3], 1.0, &mut points, &mut triangles);
    let far = triangles.len() - 4;
    given.extend(triangles.iter().skip(far).map(|t| [t[0], t[2], t[1]]));
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(
        tris == triangles,
        "the far shell was not turned out, or another was turned"
    );
    // 1.1 million units here; 2.9 million when every shell is looked for.
    assert!(work < 2_000_000, "{work}");
}

#[test]
fn large_shells_are_indexed_too() {
    // CodeRabbit's case: 25,000 long tetrahedra (100 × 1 × 1 mm) given looking out, and 25,001
    // unit ones beside them given inside out, each looked for. The long ones are too large for
    // the first level's cells (the median extent is 1 mm), so they go up to a second level,
    // with cells their own size, where each unit one meets a long one or two, not all 25,000
    // (625 million units, past the limit). The unit ones are turned out, the long ones kept.
    let tetra = |o: V3, long: f64, out: bool, points: &mut Vec<V3>, triangles: &mut Vec<Tri>| {
        let base = points.len() as u32;
        points.extend([
            o,
            [o[0] + long, o[1], o[2]],
            [o[0], o[1] + 1.0, o[2]],
            [o[0], o[1], o[2] + 1.0],
        ]);
        let way: [Tri; 4] = if out {
            [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
        } else {
            [[0, 1, 2], [0, 3, 1], [1, 3, 2], [2, 3, 0]]
        };
        triangles.extend(way.map(|t: Tri| t.map(|c| c + base)));
    };
    // The same shells, every one looking out: what the pass should give.
    let (mut points, mut given, mut expected) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..25_001u32 {
        let x = f64::from(i) * 110.0;
        if i < 25_000 {
            tetra([x, 0.0, 0.0], 100.0, true, &mut points, &mut given);
        }
        tetra([x, 3.0, 0.0], 1.0, false, &mut points, &mut given);
    }
    let mut scratch = Vec::new();
    for i in 0..25_001u32 {
        let x = f64::from(i) * 110.0;
        if i < 25_000 {
            tetra([x, 0.0, 0.0], 100.0, true, &mut scratch, &mut expected);
        }
        tetra([x, 3.0, 0.0], 1.0, true, &mut scratch, &mut expected);
    }
    assert_eq!(scratch, points);
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(tris == expected, "every shell looks out");
    assert!(work < 10_000_000, "{work}");
}

#[test]
fn long_shells_along_every_axis_are_indexed_too() {
    // CodeRabbit's case: 25,000 long tetrahedra along each of x, y and z, given looking out,
    // and 25,001 unit ones beside them given inside out, each looked for. Whatever their
    // shapes, each unit one meets a few of the others in the tree, not all 75,000, and is
    // turned out; the long ones are kept.
    let tetra = |o: V3, size: V3, out: bool, points: &mut Vec<V3>, triangles: &mut Vec<Tri>| {
        let base = points.len() as u32;
        points.extend([
            o,
            [o[0] + size[0], o[1], o[2]],
            [o[0], o[1] + size[1], o[2]],
            [o[0], o[1], o[2] + size[2]],
        ]);
        let way: [Tri; 4] = if out {
            [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
        } else {
            [[0, 1, 2], [0, 3, 1], [1, 3, 2], [2, 3, 0]]
        };
        triangles.extend(way.map(|t: Tri| t.map(|c| c + base)));
    };
    let build = |units_out: bool| {
        let (mut points, mut triangles) = (Vec::new(), Vec::new());
        for i in 0..25_001u32 {
            let x = f64::from(i) * 200.0;
            if i < 25_000 {
                tetra(
                    [x, 0.0, 0.0],
                    [100.0, 1.0, 1.0],
                    true,
                    &mut points,
                    &mut triangles,
                );
                tetra(
                    [x, 200.0, 0.0],
                    [1.0, 100.0, 1.0],
                    true,
                    &mut points,
                    &mut triangles,
                );
                tetra(
                    [x, 400.0, 0.0],
                    [1.0, 1.0, 100.0],
                    true,
                    &mut points,
                    &mut triangles,
                );
            }
            tetra(
                [x, 600.0, 0.0],
                [1.0, 1.0, 1.0],
                units_out,
                &mut points,
                &mut triangles,
            );
        }
        (points, triangles)
    };
    let (points, given) = build(false);
    let (_, expected) = build(true);
    let mut tris = given.clone();
    let work = by_nesting(&points, &mut tris, &given, &[], NEVER).unwrap();
    assert!(tris == expected, "every shell looks out");
    assert!(work < 20_000_000, "{work}");
}

#[test]
fn the_tree_is_polled_while_it_is_built_and_finds_what_holds_a_point() {
    // 30,000 parts: building the tree charges every part at every depth, so a cancel asked for
    // at the second poll stops it, before any containment search.
    let bounds: Vec<(V3, V3)> = (0..30_000u32)
        .map(|i| {
            let o = [f64::from(i % 100) * 2.0, f64::from(i / 100) * 2.0, 0.0];
            (o, [o[0] + 1.0, o[1] + 1.0, 1.0])
        })
        .collect();
    let asked = std::cell::Cell::new(0);
    let cancel_after_first = || {
        asked.set(asked.get() + 1);
        asked.get() > 1
    };
    let mut work = 0;
    assert!(matches!(
        ShellTree::new(&bounds, &mut work, &cancel_after_first),
        Err(RepairError::Cancelled)
    ));
    // With a shell over the whole sheet, and one to 1e300: a point inside part 5050 is held by
    // it and by both, and finding them looks at a few dozen nodes, not 30,000 shells.
    let mut more = bounds;
    more.push(([0.0, 0.0, 0.0], [200.0, 600.0, 1.0]));
    more.push(([0.0, 0.0, 0.0], [1e300, 1e300, 1e300]));
    let mut work = 0;
    let tree = ShellTree::new(&more, &mut work, NEVER).unwrap();
    let mut work = 0;
    let mut holding = tree
        .holding(([100.5, 100.5, 0.5], [100.5, 100.5, 0.5]), &mut work, NEVER)
        .unwrap();
    holding.sort_unstable();
    assert_eq!(holding, [5050, 30_000, 30_001]);
    assert!(work < 200, "{work}");
    // CodeRabbit's case for the grid: flat bounds 1e-300 mm high and one 5e8 mm tall above
    // them, whose top no cell index could hold. The tree compares bounds, no cells, and finds
    // the tall one for a point inside it.
    let flat = ([0.0; 3], [1.0, 1.0, 1e-300]);
    let bounds = [flat, flat, flat, ([0.0, 0.0, 1e-300], [1.0, 1.0, 5e8])];
    let tree = ShellTree::new(&bounds, &mut work, NEVER).unwrap();
    let holding = tree
        .holding(([0.5, 0.5, 1.0], [0.5, 0.5, 1.0]), &mut work, NEVER)
        .unwrap();
    assert_eq!(holding, [3]);
}

#[test]
fn parts_in_a_long_row_are_told_apart_cheaply() {
    // 25,000 separate tetrahedra in one row along x, given inside out: each is looked for
    // among the others, and covers a cell or two of the grid, not the whole of it, so the
    // repair turns them all out within its work limit.
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..25_000u32 {
        let o = [f64::from(i) * 3.0, 0.0, 0.0];
        let base = points.len() as u32;
        points.extend([
            o,
            [o[0] + 1.0, o[1], o[2]],
            [o[0], o[1] + 1.0, o[2]],
            [o[0], o[1], o[2] + 1.0],
        ]);
        let mut tetra: Vec<Tri> = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
            .map(|t: Tri| t.map(|c| c + base))
            .to_vec();
        if volume(&points, &tetra) > 0.0 {
            for t in &mut tetra {
                t.swap(1, 2);
            }
        }
        triangles.extend(tetra);
    }
    let r = repaired(&points, &triangles);
    assert!(
        (r.mesh.volume_mm3() - 25_000.0 / 6.0).abs() < 1e-6,
        "{:?}",
        r.report
    );
}

#[test]
fn many_separate_shells_are_told_apart_cheaply_and_can_be_cancelled() {
    // 20,000 separate tetrahedra, every one given inside out, so each is looked for among the
    // others: the grid keeps each to the few shells near it, so the work is about one unit a
    // shell, not one a pair (400 million), and a cancel at the last poll, the one just before
    // the turned mesh is returned, is seen. (A cancel inside the containment lookup itself is
    // `the_tree_lookup_itself_sees_a_cancel`: it seeds the work one unit short of a poll in
    // `Holding::next`, the lookup `by_nesting` runs for each shell.)
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..20_000u32 {
        let o = [f64::from(i % 200) * 3.0, f64::from(i / 200) * 3.0, 0.0];
        let base = points.len() as u32;
        points.extend([
            o,
            [o[0] + 1.0, o[1], o[2]],
            [o[0], o[1] + 1.0, o[2]],
            [o[0], o[1], o[2] + 1.0],
        ]);
        triangles
            .extend([[0, 1, 2], [0, 3, 1], [1, 3, 2], [2, 3, 0]].map(|t: Tri| t.map(|c| c + base)));
    }
    assert!(
        (volume(&points, &triangles) + 20_000.0 / 6.0).abs() < 1e-6,
        "given inside out"
    );
    let mut tris = triangles.clone();
    let ways = tris.clone();
    let polls = std::cell::Cell::new(0u64);
    let counting = || {
        polls.set(polls.get() + 1);
        false
    };
    let work = by_nesting(&points, &mut tris, &ways, &[], &counting).unwrap();
    assert!((volume(&points, &tris) - 20_000.0 / 6.0).abs() < 1e-6);
    assert!(work < 2_000_000, "{work}");
    let last = polls.get();
    let asked = std::cell::Cell::new(0u64);
    let cancel_at_last = || {
        asked.set(asked.get() + 1);
        asked.get() >= last
    };
    let mut tris = triangles;
    assert_eq!(
        by_nesting(&points, &mut tris, &ways, &[], &cancel_at_last),
        Err(RepairError::Cancelled)
    );
}

#[test]
fn thirteen_thousand_held_needles_given_inside_out_are_all_turned_out() {
    // CodeRabbit's case end to end through `repair`: 13,000 separate needles, each with a short
    // edge within the weld (so held) and given inside out, beside one box given looking out.
    // Every needle lies inside no other shell, so each is turned out: the volume is the box's
    // and every needle's, the work stays within the limit (no refusal), and nothing is lost.
    let (needle_points, needle_triangles) = needle(0.0005);
    let one = volume(&needle_points, &needle_triangles);
    let (mut points, mut triangles) = cuboid([-10.0, -10.0, -10.0], [-5.0, -5.0, -5.0]);
    for i in 0..13_000u32 {
        let o = [f64::from(i % 130) * 2.0, f64::from(i / 130) * 2.0, 0.0];
        let base = points.len() as u32;
        points.extend(
            needle_points
                .iter()
                .map(|p| [p[0] + o[0], p[1] + o[1], p[2] + o[2]]),
        );
        triangles.extend(
            needle_triangles
                .iter()
                .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
        );
    }
    assert!((volume(&points, &triangles) - (125.0 - 13_000.0 * one)).abs() < 1e-6);
    let r = repaired(&points, &triangles);
    assert!(r.report.closed(), "{:?}", r.report);
    assert_eq!(r.mesh.triangles.len(), triangles.len(), "{:?}", r.report);
    assert!(
        (r.mesh.volume_mm3() - (125.0 + 13_000.0 * one)).abs() < 1e-6,
        "{}",
        r.mesh.volume_mm3()
    );
    // Each shell on its own: the box and every needle look out (a needle is 1.7e-7 mm³, too
    // little to show in the total).
    let piece = pieces(&r.mesh.triangles);
    let mut shells: BTreeMap<usize, Vec<Tri>> = BTreeMap::new();
    for (t, of) in r.mesh.triangles.iter().zip(&piece) {
        shells.entry(*of).or_default().push(*t);
    }
    assert_eq!(shells.len(), 13_001);
    for shell in shells.values() {
        let v = volume(&r.mesh.positions, shell);
        assert!(
            v > 0.0 && ((v - one).abs() < one * 1e-3 || (v - 125.0).abs() < 1e-9),
            "{v}"
        );
    }
    // The nesting work, the same pass on the mesh as given: a unit for each candidate weighed
    // and each facet read, far below the limit (600 million).
    let mut tris = triangles.clone();
    let work = by_nesting(&points, &mut tris, &triangles, &[], NEVER).unwrap();
    println!("nesting work for 13,000 needles and a box: {work}");
    assert!(work < 1_000_000, "{work}");
}

#[test]
fn a_cancel_is_seen_while_one_large_shell_is_read() {
    // A small box inside a cylinder of 12,000 facets: weighing whether the box lies inside
    // reads every facet of the cylinder in one winding number. That read polls on the way (every
    // 4096 facets), so a cancel asked for after its first poll stops it, not its end.
    let (mut points, mut triangles) = cylinder(3000, 10.0, 10.0);
    let (box_points, box_triangles) = cuboid([-1.0, -1.0, 4.0], [1.0, 1.0, 6.0]);
    let base = points.len() as u32;
    points.extend(box_points);
    triangles.extend(
        box_triangles
            .iter()
            .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
    );
    // No facet given: only the winding number reads facets, and the box is a cavity by parity.
    let ways: Vec<Tri> = Vec::new();
    let asked = std::cell::Cell::new(0);
    let cancel_after_first = || {
        asked.set(asked.get() + 1);
        asked.get() > 1
    };
    let (mut work, at) = (0, [0.0, 0.0, 5.0]);
    let cylinder_triangles = &triangles[..triangles.len() - 12];
    assert_eq!(
        winding(
            &points,
            cylinder_triangles,
            at,
            &mut work,
            &cancel_after_first
        ),
        Err(RepairError::Cancelled)
    );
    assert_eq!(asked.get(), 2, "polled at 4096 and at 8192 facets");
    let mut work = 0;
    let w = winding(&points, cylinder_triangles, at, &mut work, NEVER).unwrap();
    assert!(
        matches!(w, Reading::Number(w) if (w - 1.0).abs() < 1e-9) && work == 12_000,
        "{w:?} {work}"
    );
    let mut tris = triangles;
    by_nesting(&points, &mut tris, &ways, &[], NEVER).unwrap();
    let whole = volume(&points, &tris[..tris.len() - 12]);
    assert!(
        (volume(&points, &tris) - (whole - 8.0)).abs() < 1e-9,
        "the box is the cylinder's cavity"
    );
    // The same through `repair`, on held-piece restoration: a needle (held, its short edge
    // within the weld) given as a cavity inside the cylinder. The final pass over the restored
    // mesh reads the cylinder's 12,000 facets into a grid to find the needle in it; a cancel
    // asked for at the last poll of a whole run is seen, not returned as repaired.
    let (mut points, mut triangles) = cylinder(3000, 10.0, 10.0);
    let (needle_points, needle_triangles) = needle(0.0005);
    let base = points.len() as u32;
    points.extend(
        needle_points
            .iter()
            .map(|p| [p[0] - 0.25, p[1] - 0.25, p[2] + 4.0]),
    );
    triangles.extend(
        needle_triangles
            .iter()
            .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
    );
    let given = volume(&points, &triangles);
    let polls = std::cell::Cell::new(0u64);
    let counting = || {
        polls.set(polls.get() + 1);
        false
    };
    let whole_run = repair(&points, &triangles, &counting).unwrap();
    assert!(
        (whole_run.mesh.volume_mm3() - given).abs() < 1e-9,
        "the needle stays a cavity"
    );
    let last = polls.get();
    // Putting the needle back weighs the shells' facets and the given ones (14 polls more than
    // the cylinder alone), then reads the cylinder's facets into the grid, polled on the way
    // (every 4096 units): 23 more in all. A grid made without polling would give 14.
    let (cylinder_points, cylinder_triangles) = cylinder(3000, 10.0, 10.0);
    polls.set(0);
    repair(&cylinder_points, &cylinder_triangles, &counting).unwrap();
    assert!(
        last >= polls.get() + 20,
        "{last} polls with the needle, {} without",
        polls.get()
    );
    let asked = std::cell::Cell::new(0u64);
    let cancel_at_last = || {
        asked.set(asked.get() + 1);
        asked.get() >= last
    };
    assert_eq!(
        repair(&points, &triangles, &cancel_at_last).map(|_| ()),
        Err(RepairError::Cancelled)
    );
}

#[test]
fn the_nesting_work_is_held_to_its_limit_and_polled() {
    let mut work = 0;
    assert_eq!(charge(&mut work, MOST_FILL_WORK, NEVER), Ok(()));
    assert_eq!(charge(&mut work, 1, NEVER), Err(RepairError::Limit));
    let mut work = WINDING_POLL - 1;
    assert_eq!(charge(&mut work, 1, &|| true), Err(RepairError::Cancelled));
    let mut work = 0;
    assert_eq!(
        charge(&mut work, 1, &|| true),
        Ok(()),
        "asked only every WINDING_POLL units"
    );
}

#[test]
fn the_weld_s_limit_is_reported_as_a_limit() {
    // The weld refuses with a limit only when it cannot reserve its buffers or runs out of
    // corner numbers, which no test mesh reaches: the mapping its refusal goes through is
    // checked on its own, and the repair's own weld refusal of invalid input below.
    assert_eq!(weld_refused(&Refusal::Limit), RepairError::Limit);
    assert_eq!(weld_refused(&Refusal::Invalid), RepairError::Invalid);
}

#[test]
fn two_caps_in_one_round_never_share_a_diagonal() {
    // Two slivers, A-B-C and E-F-C, whose corner C lies 0.05 µm from both AB and EF, each with
    // a neighbour across its long side that ends at D: both caps would take the diagonal C-D.
    // Only one may, so no edge gets more than two facets.
    let points = vec![
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [1.0, 0.00005, 0.0],
        [1.0, -1.0, 0.5],
        [1.0, 0.0001, -1.0],
        [1.0, 0.0001, 1.0],
    ];
    let mut tris = vec![[0, 1, 2], [1, 0, 3], [4, 5, 2], [5, 4, 3]];
    let mut reach = vec![0.0; points.len()];
    let mut dropped = 0;
    remove_slivers(
        &points,
        &mut tris,
        &mut reach,
        &mut dropped,
        &mut Vec::new(),
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert!(edge_uses(&tris).values().all(|n| *n <= 2), "{tris:?}");
}

#[test]
fn one_long_scan_for_corners_on_an_edge_is_held_to_cancel_and_the_limit() {
    // One large open triangle and, inside its first edge's reach, 100,000 corners of small
    // open triangles: the long edge is checked against them all, more than 65,536 tests in one
    // scan. Cancel is checked as the scan goes, and stops it at the 65,536th test.
    let mut points = vec![[0.0, 0.0, 0.0], [1_000.0, 0.0, 0.0], [0.0, 1_000.0, 0.0]];
    let mut triangles = vec![[0, 1, 2]];
    for k in 0..33_334u32 {
        let x = 1.0 + f64::from(k % 500) * 1.9;
        let y = 5.0 + f64::from(k / 500) * 1.9;
        let first = u32::try_from(points.len()).unwrap();
        points.extend([[x, y, 1.0], [x + 0.01, y, 1.0], [x, y + 0.01, 1.0]]);
        triangles.push([first, first + 1, first + 2]);
    }
    let stop = || Err(RepairError::Cancelled);
    let mut work = 0;
    let mut cut = triangles.clone();
    assert_eq!(
        split_at_corners(&points, &mut cut, &mut work, &mut Vec::new(), &stop),
        Err(RepairError::Cancelled)
    );
    // Every corner visited is counted, after the halt too: none is, so the scan stopped there.
    assert_eq!(work, 65_536);
    // A limit reached on the mesh's last triangle refuses too: one open triangle, the limit
    // all but spent.
    let mut work = MOST_FILL_WORK - 1;
    let mut one = vec![[0, 1, 2]];
    assert_eq!(
        split_at_corners(&points, &mut one, &mut work, &mut Vec::new(), &|| Ok(())),
        Err(RepairError::Limit)
    );
    assert_eq!(work, MOST_FILL_WORK + 1);
}

/// `long` facets whose open edges lie over one line, each a little longer than the one before,
/// and a strip of `strip` facets on the other side with its corners on that line.
fn long_edges_over_a_strip(long: u32, strip: u32) -> (Vec<V3>, Vec<Tri>) {
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    for i in 0..=strip {
        points.push([100.0 * f64::from(i) / f64::from(strip), 0.0, 0.0]);
    }
    for i in 0..strip {
        let apex = u32::try_from(points.len()).unwrap();
        points.push([100.0 * (f64::from(i) + 0.5) / f64::from(strip), 3.0, 0.0]);
        triangles.push([i + 1, i, apex]);
    }
    for i in 0..long {
        let (first, by) = (u32::try_from(points.len()).unwrap(), f64::from(i));
        let past = 0.005 * (by + 1.0);
        points.extend([[-past, 0.0, 0.0], [100.0 + past, 0.0, 0.0]]);
        points.push([50.0, -10.0 - 0.01 * by, 5.0 + 0.02 * by]);
        triangles.push([first, first + 1, first + 2]);
    }
    (points, triangles)
}

#[test]
fn the_facets_made_by_splitting_edges_are_held_to_a_limit() {
    // 300 long facets over a strip of 9,000: 9,300 facets, which splitting would make about 2.8
    // million, past the 2 million the work limit pays for (each long edge has the strip's 9,001 corners on it, and the longer edges the
    // ends of the shorter ones). The tests alone, about 24
    // million, are far below the limit.
    let (points, given) = long_edges_over_a_strip(300, 9_000);
    let (mut triangles, mut work, mut pieces) = (given.clone(), 0, Vec::new());
    assert_eq!(
        split_at_corners(&points, &mut triangles, &mut work, &mut pieces, &|| Ok(())),
        Err(RepairError::Limit)
    );
    assert!(
        work > MOST_FILL_WORK && pieces.len() < 2_000_000,
        "{}",
        pieces.len()
    );
    assert_eq!(
        repair(&points, &given, NEVER).unwrap_err(),
        RepairError::Limit
    );
    // One long facet over the same strip is an ordinary seam: split at all the corners on it.
    let (points, mut triangles) = long_edges_over_a_strip(1, 9_000);
    let mut pieces = Vec::new();
    assert_eq!(
        split_at_corners(&points, &mut triangles, &mut 0, &mut pieces, &|| Ok(())),
        Ok(1)
    );
    // The strip's 9,001 corners cut the long edge into 9,002.
    assert_eq!((pieces.len(), triangles.len()), (9_002, 18_002));
}

#[test]
fn a_test_made_in_a_round_that_splits_counts_once() {
    // 20 long facets over a strip of 9,000: every round tests many times POLL_CHECKS corners.
    let (points, mut triangles) = long_edges_over_a_strip(20, 9_000);
    let asked = std::cell::Cell::new(0u64);
    let ask = || {
        asked.set(asked.get() + 1);
        Ok(())
    };
    let (mut work, mut pieces) = (0, Vec::new());
    let split = split_at_corners(&points, &mut triangles, &mut work, &mut pieces, &ask).unwrap();
    assert!(split >= 20, "{split}");
    // Cancel is asked for once every POLL_CHECKS tests of a round, so the questions tell the
    // tests to within one POLL_CHECKS a round. What is left of the work is the facets made.
    let tests = work - pieces.len() as u64 * SPLIT_PIECE_WORK;
    let rounds = MOST_SPLIT_ROUNDS as u64;
    assert!(asked.get() > 4 * rounds, "{}", asked.get());
    assert!(
        (asked.get() * POLL_CHECKS..(asked.get() + rounds) * POLL_CHECKS).contains(&tests),
        "{tests} tests counted, {} questions",
        asked.get()
    );
}

#[test]
fn slivers_and_folds_are_held_to_cancel() {
    // Two thin tetrahedra apart, each with two needles over its 0.05 µm edge: a stop at the
    // second question ends the step there.
    let (mut points, mut tris) = (Vec::new(), Vec::new());
    for (x, first) in [(0.0, 0), (10.0, 4)] {
        points.extend([[x, 0.0, 0.0], [x + 0.000_05, 0.0, 0.0]]);
        points.extend([[x, 5.0, 0.0], [x, 2.5, 3.0]]);
        for t in [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] {
            tris.push(t.map(|c: u32| first + c));
        }
    }
    let asked = std::cell::Cell::new(0);
    let second = || {
        asked.set(asked.get() + 1);
        if asked.get() == 2 {
            Err(RepairError::Cancelled)
        } else {
            Ok(())
        }
    };
    let mut reach = vec![0.0; points.len()];
    assert_eq!(
        remove_slivers(
            &points,
            &mut tris,
            &mut reach,
            &mut 0,
            &mut Vec::new(),
            &mut 0,
            &second
        ),
        Err(RepairError::Cancelled)
    );
    assert_eq!(asked.get(), 2);
    // Two facets in one plane, on one side of the edge they share: a fold.
    let points = [
        [0.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
        [1.0, 3.0, 0.0],
        [3.0, 2.0, 0.0],
    ];
    let mut tris = vec![[0, 1, 2], [1, 0, 3]];
    let stopped = || Err(RepairError::Cancelled);
    assert_eq!(
        unfold(
            &points,
            &mut tris,
            &mut 0,
            &mut Vec::new(),
            &mut 0,
            &stopped
        ),
        Err(RepairError::Cancelled)
    );
}

#[test]
fn asking_whether_a_repair_closes_a_mesh_takes_a_thirtieth_of_its_work() {
    // A box without its top: closed by the repair, and said to be.
    let (points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    triangles.drain(2..4);
    assert_eq!(closes(&points, &triangles, NEVER), Ok(Some(true)));
    // A lone facet stays open.
    assert_eq!(closes(&points, &triangles[..1], NEVER), Ok(Some(false)));
    // Beside 100 long facets over a strip of 1,000 (about 100,000 facets made, within the
    // repair's limit and past a thirtieth of it), that is not enough to tell.
    let (mut points, mut triangles) = long_edges_over_a_strip(100, 1_000);
    assert!(repair(&points, &triangles, NEVER).is_ok());
    assert_eq!(closes(&points, &triangles, NEVER), Ok(None));
    points.clear();
    triangles.clear();
    assert_eq!(
        closes(&points, &triangles, NEVER),
        Err(RepairError::Invalid)
    );
    let (points, triangles) = cuboid([0.0; 3], [10.0; 3]);
    assert_eq!(
        closes(&points, &triangles, &|| true),
        Err(RepairError::Cancelled)
    );
}

#[test]
fn the_rounds_that_hold_out_pieces_are_held_to_a_limit() {
    // Thin closed pieces in a row. The short edge of each, 0.9 µm, is kept by the weld only
    // while the piece before is there to take its first corner, so each round holds out one
    // piece: 40 pieces of four facets, 40 rounds and one with none left.
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    let mut a: V3 = [0.0; 3];
    for k in 0..40u32 {
        let b = [a[0] + 0.0009, a[1], 0.0];
        let c = [a[0] + 0.05, if k % 2 == 0 { 5.0 } else { 0.0 }, 0.0];
        let first = u32::try_from(points.len()).unwrap();
        points.extend([a, b, c, [a[0] + 0.02, 2.5, 3.0]]);
        for t in [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] {
            triangles.push(t.map(|c: u32| first + c));
        }
        a = [c[0] + 0.0009, c[1], 0.0];
    }
    // With the limit as it is they are all kept as given.
    let whole = repair(&points, &triangles, NEVER).unwrap();
    assert_eq!(whole.mesh.triangles.len(), 160);
    assert!(whole.report.closed());
    // Fewer facets allowed than 40 rounds go through (160 + 156 + ... + 4 = 3,280): refused,
    // but never before every mesh's own rounds are up (19 pieces: 19 rounds and the last one).
    let within = |most| {
        let effort = Effort {
            spent: 0,
            round_facets: most,
        };
        repair_within(&points, &triangles, effort, NEVER).map(|r| r.report.closed())
    };
    assert_eq!(within(3_000), Err(RepairError::Limit));
    assert_eq!(within(3_280), Ok(true));
    let (points, triangles) = (&points[..76], &triangles[..76]);
    let none = Effort {
        spent: 0,
        round_facets: 0,
    };
    assert!(repair_within(points, triangles, none, NEVER).is_ok());
}

#[test]
fn the_search_for_corners_on_open_edges_is_held_to_the_work_limit() {
    // A cube with its top missing has open edges to search; with the limit already spent, the
    // search refuses rather than going on.
    let (points, mut triangles) = cuboid([0.0; 3], [10.0; 3]);
    triangles.truncate(10);
    let mut work = MOST_FILL_WORK;
    assert_eq!(
        split_at_corners(&points, &mut triangles, &mut work, &mut Vec::new(), &|| Ok(
            ()
        )),
        Err(RepairError::Limit)
    );
    let mut work = 0;
    assert_eq!(
        split_at_corners(&points, &mut triangles, &mut work, &mut Vec::new(), &|| Ok(
            ()
        )),
        Ok(0)
    );
    assert!(work > 0);
}

#[test]
fn cancel_stops_the_pair_search_on_one_edge_while_it_runs() {
    // 1,500 facets each way on one edge: 2,250,000 pairs, checked for Cancel every 65,536.
    let mut points = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let mut fan = Vec::new();
    for i in 0..3_000u32 {
        let a = std::f64::consts::TAU * f64::from(i) / 3_000.0;
        points.push([0.5, det::cos(a), det::sin(a)]);
        fan.push(if i % 2 == 0 {
            [0, 1, i + 2]
        } else {
            [1, 0, i + 2]
        });
    }
    // The first check (before the edge) lets it start; the next, inside the search, stops it.
    let checks = std::cell::Cell::new(0);
    let stop = || {
        checks.set(checks.get() + 1);
        if checks.get() > 1 {
            Err(RepairError::Cancelled)
        } else {
            Ok(())
        }
    };
    let mut work = 0;
    assert_eq!(
        untangle(&points, &mut fan, &BTreeMap::new(), &mut work, &stop),
        Err(RepairError::Cancelled)
    );
    assert_eq!(checks.get(), 2);
    assert!(work > 0, "the search had begun");
}

#[test]
fn a_thin_tetrahedron_keeps_its_fill_and_only_a_flat_sheet_loses_it() {
    // A tetrahedron 1 mm wide and 0.1 µm, 0.005 µm or 1 nm high at one corner, and one
    // 10,000 mm wide and 1 nm high, also 10⁸ mm from the origin and 1 nm or 0.2 nm high
    // there, its face [1, 2, 3] missing: it
    // has volume, so the face is filled, though it is far thinner than a sliver (the kernel
    // builds each as a solid of four faces).
    for (from, wide, high) in [
        (0.0, 1.0, 0.0001),
        (0.0, 1.0, 0.000005),
        (0.0, 1.0, 0.000001),
        (0.0, 10_000.0, 0.000001),
        (1e8, 10_000.0, 0.000001),
        (1e8, 10_000.0, 0.0000002),
    ] {
        let points = [
            [from, 0.0, 0.0],
            [from + wide, 0.0, 0.0],
            [from, wide, 0.0],
            [from + wide, wide, high],
        ];
        let triangles = [[0, 3, 2], [0, 1, 3], [0, 2, 1]];
        let r = repaired(&points, &triangles);
        assert!(r.report.closed(), "{:?}", r.report);
        assert_eq!(
            (
                r.report.holes_filled,
                r.report.triangles_after,
                r.report.sheets_left_open
            ),
            (1, 4, 0)
        );
        // Facing out, it holds exactly its volume (measured from its first corner, so far from
        // the origin as well).
        let exact = wide * wide * high / 6.0;
        let measured = r.mesh.volume_mm3();
        assert!(
            (measured - exact).abs() <= exact * 1e-6,
            "{from} {wide} {high}: {measured} against {exact}"
        );
    }
}

#[test]
#[ignore = "reads a local STL named by REPAIR_STL"]
fn zz_real_file() {
    let path = std::env::var("REPAIR_STL").unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let mut soup: Vec<V3> = Vec::new();
    // Binary when the record count in the header matches the length; a binary header may also
    // start with "solid".
    let binary = bytes.len() >= 84
        && 84 + 50 * u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize == bytes.len();
    let ascii = !binary;
    assert!(
        ascii || bytes.len() >= 84,
        "{path}: neither a binary nor an ASCII STL"
    );
    if ascii {
        let text = String::from_utf8_lossy(&bytes);
        for (number, line) in text.lines().enumerate() {
            let l = line.trim();
            if let Some(rest) = l.strip_prefix("vertex") {
                // A parse error, not a repair refusal: exactly three numbers, or the file and
                // line are named.
                let v: Result<Vec<f64>, _> = rest.split_whitespace().map(str::parse).collect();
                match v.as_deref() {
                    Ok(&[x, y, z]) => soup.push([x, y, z]),
                    _ => panic!("{path}:{}: a vertex needs three numbers: {l:?}", number + 1),
                }
            }
        }
    } else {
        let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        for i in 0..n {
            let at = 84 + i * 50 + 12;
            for k in 0..3 {
                let f = |o: usize| {
                    f64::from(f32::from_le_bytes(
                        bytes[at + k * 12 + o..at + k * 12 + o + 4]
                            .try_into()
                            .unwrap(),
                    ))
                };
                soup.push([f(0), f(4), f(8)]);
            }
        }
    }
    assert!(
        !soup.is_empty() && soup.len() % 3 == 0,
        "{path}: no triangles read ({} corners)",
        soup.len()
    );
    // Exact weld, as Insert Mesh does.
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut points = Vec::new();
    let mut tris = Vec::new();
    for t in soup.chunks(3) {
        let c: Vec<u32> = t
            .iter()
            .map(|p| {
                *ids.entry(p.map(f64::to_bits)).or_insert_with(|| {
                    points.push(*p);
                    points.len() as u32 - 1
                })
            })
            .collect();
        if c[0] != c[1] && c[1] != c[2] && c[0] != c[2] {
            tris.push([c[0], c[1], c[2]]);
        }
    }
    let uses = edge_uses(&tris);
    let before_open = uses.values().filter(|n| **n == 1).count();
    let before_crowded = uses.values().filter(|n| **n > 2).count();
    let mut dir: HashMap<(u32, u32), i32> = HashMap::new();
    for t in &tris {
        for (a, b) in sides(*t) {
            *dir.entry(key(a, b)).or_insert(0) += if a < b { 1 } else { -1 };
        }
    }
    let misoriented = uses.iter().filter(|(k, n)| **n == 2 && dir[k] != 0).count();
    let start = std::time::Instant::now();
    let r = repair(&points, &tris, NEVER);
    let took = start.elapsed();
    eprintln!("FILE {path}\n  in: {} tris, {} corners, open {before_open}, crowded {before_crowded}, misoriented {misoriented}, volume {:.3}", tris.len(), points.len(), volume(&points, &tris));
    match r {
        Ok(r) => eprintln!(
            "  out: {:?}\n  shown_closed {} volume {:.3} took {:.2?}",
            r.report,
            shown_closed(&r.mesh),
            r.mesh.volume_mm3(),
            took
        ),
        Err(e) => eprintln!("  error {e:?} took {took:.2?}"),
    }
}
