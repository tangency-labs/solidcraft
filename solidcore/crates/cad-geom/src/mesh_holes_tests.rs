use super::*;
use std::collections::HashMap;

// An ear clipping good enough for these outlines; the app passes its kernel's planar mesher.
fn ears(points: Vec<[f64; 2]>) -> Option<Triangulated> {
    ears_round(&[points])
}

// Also round islands, each joined to the outline by a cut between their nearest corners.
fn ears_round(outlines: &[Vec<[f64; 2]>]) -> Option<Triangulated> {
    let points: Vec<[f64; 2]> = outlines.concat();
    let mut left: Vec<usize> = (0..outlines[0].len()).collect();
    let mut from = left.len();
    for island in &outlines[1..] {
        let own = from..from + island.len();
        from = own.end;
        let far = |k: usize, i: usize| {
            let ([ax, ay], [bx, by]) = (points[left[k]], points[i]);
            (ax - bx) * (ax - bx) + (ay - by) * (ay - by)
        };
        let pairs = (0..left.len()).flat_map(|k| own.clone().map(move |i| (k, i)));
        let (k, i) = pairs.min_by(|a, b| far(a.0, a.1).total_cmp(&far(b.0, b.1)))?;
        let mut cut: Vec<usize> = (i..own.end).chain(own.start..=i).collect();
        cut.push(left[k]);
        let after = left.split_off(k + 1);
        left.extend(cut.into_iter().chain(after));
    }
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let mut out = Vec::new();
    while left.len() > 2 {
        let n = left.len();
        let k = (0..n).find(|&k| {
            let ear = [left[(k + n - 1) % n], left[k], left[(k + 1) % n]];
            let [a, b, c] = ear.map(|i| points[i]);
            turn(a, b, c) > 1e-12
                && left.iter().filter(|i| !ear.contains(i)).all(|&i| {
                    let p = points[i];
                    turn(a, b, p) < -1e-12 || turn(b, c, p) < -1e-12 || turn(c, a, p) < -1e-12
                })
        })?;
        out.push([left[(k + n - 1) % n], left[k], left[(k + 1) % n]].map(|i| i as u32));
        left.remove(k);
    }
    Some((points, out))
}

#[derive(Default)]
struct Shape {
    points: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    index: HashMap<[u64; 3], u32>,
}

impl Shape {
    fn corner(&mut self, p: [f64; 3]) -> u32 {
        *self
            .index
            .entry(p.map(|x| (x + 0.0).to_bits()))
            .or_insert_with(|| {
                self.points.push(p.into());
                self.points.len() as u32 - 1
            })
    }

    fn quad(&mut self, corners: [[f64; 3]; 4]) {
        let [a, b, c, d] = corners.map(|p| self.corner(p));
        self.triangles.extend([[a, b, c], [a, c, d]]);
    }

    // The squares of side `step` of [0, size]^2 seen from outside, without those in a hole.
    fn face(
        &mut self,
        cells: usize,
        step: f64,
        place: impl Fn(f64, f64) -> [f64; 3],
        hole: impl Fn(usize, usize) -> bool,
    ) {
        for i in 0..cells {
            for j in 0..cells {
                if !hole(i, j) {
                    let at = |a: usize, b: usize| place(a as f64 * step, b as f64 * step);
                    self.quad([at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
    }

    fn holes(&self) -> Vec<Hole> {
        holes(&self.points, &self.triangles, || false).unwrap()
    }

    fn fill(&self, tolerance: f64) -> Vec<Result<FlatFill, NoFill>> {
        let found = self.holes();
        let all: Vec<usize> = (0..found.len()).collect();
        fill_flat(
            &self.points,
            &self.triangles,
            (&found, &all),
            tolerance,
            ears,
            || false,
        )
        .unwrap()
    }

    fn filled(mut self, tolerance: f64) -> Self {
        for fill in self.fill(tolerance) {
            self.triangles.extend(fill.unwrap().facets);
        }
        self
    }

    fn volume(&self) -> f64 {
        let o = Vec3::new(3.0, -1.0, 7.0);
        self.triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| self.points[i as usize] - o);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }
}

// A cube of 20 mm in 2 mm squares, with the squares `top` names missing from its upper face.
fn cube(top: impl Fn(usize, usize) -> bool) -> Shape {
    let mut s = Shape::default();
    let whole = |_: usize, _: usize| false;
    s.face(10, 2.0, |u, v| [u, v, 20.0], top);
    s.face(10, 2.0, |u, v| [v, u, 0.0], whole);
    s.face(10, 2.0, |u, v| [u, 0.0, v], whole);
    s.face(10, 2.0, |u, v| [v, 20.0, u], whole);
    s.face(10, 2.0, |u, v| [0.0, v, u], whole);
    s.face(10, 2.0, |u, v| [20.0, u, v], whole);
    s
}

fn square(i: usize, j: usize) -> bool {
    (4..6).contains(&i) && (4..6).contains(&j)
}

#[test]
fn a_square_hole_in_a_cube_is_closed_flat() {
    let s = cube(square);
    let found = s.holes();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].edges, found[0].rim.len(), found[0].fault),
        (8, 8, None)
    );
    assert_eq!(found[0].center, Vec3::new(10.0, 10.0, 20.0));
    let plane = rim_plane(&s.points, &found[0]).unwrap();
    assert_eq!((plane.normal, plane.off), (Vec3::new(0.0, 0.0, 1.0), 0.0));
    let fill = s.fill(0.0).remove(0).unwrap();
    assert_eq!((fill.facets.len(), fill.off), (6, 0.0));
    assert!((fill.area - 16.0).abs() < 1e-12);
    let s = s.filled(0.0);
    assert!(s.holes().is_empty(), "closed");
    assert!((s.volume() - 8000.0).abs() < 1e-9);
}

#[test]
fn a_concave_hole_keeps_to_its_outline_on_a_leaning_face() {
    // An L of three squares, on a cube turned about two axes.
    let mut s = cube(|i, j| matches!((i, j), (4 | 5, 4) | (4, 5)));
    let (sin, cos) = crate::det::sin_cos(0.7);
    for p in &mut s.points {
        let (y, z) = (p.y * cos - p.z * sin, p.y * sin + p.z * cos);
        *p = Vec3::new(p.x * cos - z * sin, y, p.x * sin + z * cos);
    }
    let fill = s.fill(1e-6).remove(0).unwrap();
    assert!((fill.area - 12.0).abs() < 1e-9, "{}", fill.area);
    assert!((s.filled(1e-6).volume() - 8000.0).abs() < 1e-8);
}

#[test]
fn a_hole_is_named_by_a_point_near_its_middle() {
    let s = cube(|i, j| square(i, j) || (i, j) == (1, 1));
    let found = s.holes();
    assert_eq!(found.len(), 2);
    let named = |x, y, z| hole_at(&found, Vec3::new(x, y, z)).map(|i| found[i].edges);
    assert_eq!(named(10.0, 10.5, 20.0), Some(8));
    assert_eq!(named(3.0, 3.0, 20.3), Some(4));
    assert_eq!(named(16.0, 16.0, 20.0), None, "no hole there");
    assert_eq!(named(f64::NAN, 0.0, 0.0), None);
    // A sheet with a hole in its middle: its border has the same middle.
    let mut s = Shape::default();
    s.face(10, 2.0, |u, v| [u, v, 0.0], square);
    let found = s.holes();
    let i = hole_at(&found, Vec3::new(10.0, 10.0, 0.0)).unwrap();
    assert_eq!((found.len(), found[i].edges), (2, 8));
}

#[test]
fn both_ends_of_a_tube_are_closed_and_a_leaning_wall_is_not_in_the_way() {
    let mut s = Shape::default();
    let ring = |k: usize, r: f64, z: f64| {
        let (sin, cos) = crate::det::sin_cos((k % 24) as f64 * std::f64::consts::TAU / 24.0);
        [r * cos, r * sin, z]
    };
    // Narrower just below its upper end.
    for (lower, upper) in [((10.0, 0.0), (8.0, 9.99)), ((8.0, 9.99), (10.0, 10.0))] {
        for k in 0..24 {
            s.quad([
                ring(k, lower.0, lower.1),
                ring(k + 1, lower.0, lower.1),
                ring(k + 1, upper.0, upper.1),
                ring(k, upper.0, upper.1),
            ]);
        }
    }
    assert_eq!(s.holes().len(), 2);
    let s = s.filled(0.1);
    assert!(s.holes().is_empty());
}

#[test]
fn a_rim_off_its_plane_is_refused_with_the_distance() {
    // One corner of the square hole pulled up by 1 mm: the mean plane takes part of it.
    let mut s = cube(square);
    let up = s
        .points
        .iter()
        .position(|p| *p == Vec3::new(8.0, 8.0, 20.0))
        .unwrap();
    s.points[up].z += 1.0;
    let Err(NoFill::Off(off)) = s.fill(0.1).remove(0) else {
        panic!("refused")
    };
    assert!((0.5..1.0).contains(&off), "{off}");
    let fill = s.fill(1.0).remove(0).unwrap();
    assert_eq!(fill.off, off);
}

// A square ring open round a 4 mm square of the face, as a letter O leaves it: one fill goes round
// the island and joins it, with 24 + 8 corners and 32 triangles, and the cube is whole again.
#[test]
fn a_fill_goes_round_the_islands_in_its_hole() {
    let ring = |i: usize, j: usize| (2..8).contains(&i) && (2..8).contains(&j);
    let mut s = cube(|i, j| ring(i, j) && !square(i, j));
    let found = s.holes();
    let all: Vec<usize> = (0..found.len()).collect();
    let mut edges: Vec<usize> = found.iter().map(|h| h.edges).collect();
    edges.sort_unstable();
    assert_eq!(edges, [8, 24]);
    let grouped = with_islands(&s.points, (&found, &all), 0.1);
    assert_eq!(grouped.len(), 1);
    assert_eq!((grouped[0].len(), found[grouped[0][0]].edges), (2, 24));
    let fill = |s: &Shape, groups: &[Vec<usize>]| {
        fill_round_islands(
            &s.points,
            &s.triangles,
            (&found, groups),
            0.1,
            |outlines| ears_round(&outlines),
            || false,
        )
        .unwrap()
    };
    let fills = fill(&s, &grouped);
    let flat = fills[0].as_ref().unwrap();
    assert_eq!(flat.facets.len(), 32);
    assert!((flat.area - (144.0 - 16.0)).abs() < 1e-9, "{}", flat.area);
    // The other way round it is no fill.
    let turned = vec![grouped[0].iter().rev().copied().collect::<Vec<_>>()];
    assert!(fill(&s, &turned)[0].is_err());
    s.triangles.extend(flat.facets.clone());
    assert!(s.holes().is_empty());
    assert!((s.volume() - 8000.0).abs() < 1e-9);

    // An island 1 mm lower is none of this hole's.
    let lower = |i: u32| {
        let on = found.iter().find(|h| h.edges == 8).unwrap();
        on.rim.contains(&i)
    };
    let points: Vec<Vec3> = (0u32..)
        .zip(&s.points)
        .map(|(i, &p)| if lower(i) { p - Vec3::Z } else { p })
        .collect();
    assert_eq!(with_islands(&points, (&found, &all), 0.1).len(), 2);
}

#[test]
fn an_island_in_a_hole_and_a_wall_through_it_are_in_the_way() {
    let ring = |i: usize, j: usize| (2..8).contains(&i) && (2..8).contains(&j);
    let s = cube(|i, j| ring(i, j) && !square(i, j));
    let found = s.holes();
    assert_eq!(found.len(), 2, "the hole's rim and the island's border");
    let fills = s.fill(0.1);
    assert!(
        fills.iter().all(|f| *f == Err(NoFill::InTheWay)),
        "{fills:?}"
    );

    let mut s = cube(ring);
    s.quad([
        [9.0, 9.0, 15.0],
        [11.0, 9.0, 15.0],
        [11.0, 9.0, 25.0],
        [9.0, 9.0, 25.0],
    ]);
    let fills = s.fill(0.1);
    let upper = s.holes().iter().position(|h| h.edges == 24).unwrap();
    assert_eq!(fills[upper], Err(NoFill::InTheWay));
}

#[test]
fn a_triangle_across_a_hole_or_over_it_is_in_the_way_and_one_beside_it_is_not() {
    // The hole is [8, 12] x [8, 12] at z = 20. Each triangle stands for a part of the mesh there.
    let with = |corners: [[f64; 3]; 3]| {
        let mut s = cube(square);
        let found = s.holes().remove(0);
        let [a, b, c] = corners.map(|p| s.corner(p));
        // Both ways round, so that it has no open edges of its own.
        s.triangles.extend([[a, b, c], [c, b, a]]);
        let hole = [s.holes().iter().position(|h| h.rim == found.rim).unwrap()];
        let fill = fill_flat(
            &s.points,
            &s.triangles,
            (&s.holes(), &hole),
            0.1,
            ears,
            || false,
        );
        fill.unwrap().remove(0).map(|fill| fill.area)
    };
    // It cuts the plane from (5, 10) to (15, 10).
    let across = with([[0.5, 10.0, 15.0], [19.5, 10.0, 15.0], [10.0, 10.0, 25.0]]);
    assert_eq!(across, Err(NoFill::InTheWay));
    let over = with([[1.0, 1.0, 20.0], [31.0, 1.0, 20.0], [1.0, 31.0, 20.0]]);
    assert_eq!(over, Err(NoFill::InTheWay));
    // Level with the hole and across a corner of it, no corner or whole side in it.
    let clipped = with([[7.0, 9.5, 20.0], [9.5, 7.0, 20.0], [7.0, 7.0, 20.0]]);
    assert_eq!(clipped, Err(NoFill::InTheWay));
    // From a corner of the rim through the hole and out on the far side.
    let from_rim = with([[8.0, 8.0, 20.0], [15.0, 15.0, 15.0], [15.0, 15.0, 25.0]]);
    assert_eq!(from_rim, Err(NoFill::InTheWay));
    // Along a side of the rim, upright and level, and off a corner.
    for beside in [
        [[5.0, 8.0, 15.0], [15.0, 8.0, 15.0], [10.0, 8.0, 25.0]],
        [[5.0, 8.0, 20.0], [15.0, 8.0, 20.0], [10.0, 5.0, 20.0]],
        [[7.0, 9.0, 20.0], [9.0, 7.0, 20.0], [7.0, 7.0, 20.0]],
        [[8.0, 8.0, 20.0], [5.0, 5.0, 15.0], [5.0, 5.0, 25.0]],
    ] {
        assert!((with(beside).unwrap() - 16.0).abs() < 1e-12, "{beside:?}");
    }
}

#[test]
fn the_border_of_a_flat_sheet_is_no_hole_to_close() {
    for cells in [1, 2, 5] {
        let mut s = Shape::default();
        s.face(cells, 2.0, |u, v| [u, v, 0.0], |_, _| false);
        assert_eq!(s.fill(0.1), [Err(NoFill::InTheWay)], "{cells}");
    }
    let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(Vec3::from);
    let s = Shape {
        points: points.to_vec(),
        triangles: vec![[0, 1, 2]],
        ..Shape::default()
    };
    assert_eq!(s.fill(0.1), [Err(NoFill::InTheWay)]);
}

#[test]
fn holes_that_meet_at_a_corner_and_flipped_triangles_are_named() {
    let s = cube(|i, j| (i, j) == (4, 4) || (i, j) == (5, 5));
    assert_eq!(
        s.holes()
            .iter()
            .map(|h| (h.edges, h.fault))
            .collect::<Vec<_>>(),
        [(8, Some(RimFault::Branched))]
    );
    assert_eq!(s.fill(0.1), [Err(NoFill::Rim(RimFault::Branched))]);

    let mut s = cube(square);
    let first = s.holes()[0].rim[0];
    let t = s.triangles.iter().position(|t| t.contains(&first)).unwrap();
    // One triangle on the rim turned over.
    let on_rim = |t: &[u32; 3]| t.iter().filter(|v| s.holes()[0].rim.contains(v)).count() == 2;
    let t = s.triangles.iter().position(on_rim).unwrap_or(t);
    s.triangles[t].swap(0, 1);
    assert!(
        s.fill(0.1).contains(&Err(NoFill::Rim(RimFault::Wound))),
        "{:?}",
        s.holes()
    );
}

#[test]
fn a_crack_and_an_outline_that_crosses_itself_get_no_fill() {
    // A side split on one side only: three corners in a line.
    let mut s = Shape::default();
    let [a, b, m] = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [2.0, 0.0, 0.0]].map(|p| s.corner(p));
    let [up, down] = [[2.0, 3.0, 0.0], [2.0, -3.0, 0.0]].map(|p| s.corner(p));
    s.triangles = vec![
        [a, b, up],
        [a, down, m],
        [m, down, b],
        [a, up, down],
        [b, down, up],
    ];
    let found = s.holes();
    let crack = found.iter().position(|h| h.edges == 3).unwrap();
    assert_eq!(s.fill(0.1)[crack], Err(NoFill::NoArea));

    let mut s = cube(square);
    let refused = |points: Vec<[f64; 2]>| Some((points, vec![[0, 1, 2]; 6]));
    let found = s.holes();
    let given = fill_flat(
        &s.points,
        &s.triangles,
        (&found, &[0]),
        0.1,
        refused,
        || false,
    )
    .unwrap();
    assert_eq!(
        given,
        [Err(NoFill::Crossed)],
        "a wrong triangulation is not taken"
    );
    // Two neighbouring corners of the rim change places.
    let find = |p: Vec3| s.points.iter().position(|q| *q == p).unwrap();
    let (i, j) = (
        find(Vec3::new(8.0, 8.0, 20.0)),
        find(Vec3::new(10.0, 8.0, 20.0)),
    );
    s.points.swap(i, j);
    assert!(s.fill(0.1)[0].is_err());
}

#[test]
fn a_stop_is_heeded_and_bad_input_is_no_hole() {
    let s = cube(square);
    assert_eq!(holes(&s.points, &s.triangles, || true), None);
    let found = s.holes();
    let stopped = fill_flat(&s.points, &s.triangles, (&found, &[0]), 0.1, ears, || true);
    assert_eq!(stopped, None);
    assert_eq!(holes(&[], &[[0, 1, 2]], || false), Some(Vec::new()));
    assert_eq!(
        holes(&s.points, &[[0, 0, 1], [0, 1, u32::MAX]], || false),
        Some(Vec::new())
    );
    let nan = [Vec3::new(f64::NAN, 0.0, 0.0); 3];
    let found = holes(&nan, &[[0, 1, 2]], || false).unwrap();
    let fills = fill_flat(&nan, &[[0, 1, 2]], (&found, &[0, 9]), 0.1, ears, || false).unwrap();
    assert_eq!(fills, [Err(NoFill::NoArea), Err(NoFill::NoArea)]);
}
