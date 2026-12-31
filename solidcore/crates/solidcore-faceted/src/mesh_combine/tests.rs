//! Expected volumes are worked out by hand beside each case; the round ones by what a volume
//! must obey: the join and the intersection of two bodies hold as much as the two do, and a cut
//! takes away exactly the intersection.

// Test shapes only: no expected value depends on their last digits.
#![allow(clippy::disallowed_methods)]

use super::*;

type Solid = (Vec<P>, Vec<Tri>);

fn cuboid(from: P, size: P) -> Solid {
    let positions = (0..8)
        .map(|i| [0, 1, 2].map(|k| from[k] + if i >> k & 1 == 1 { size[k] } else { 0.0 }))
        .collect();
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles = quads
        .iter()
        .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
        .collect();
    (positions, triangles)
}

/// A ball of `rings` times `2 rings` quads.
fn ball(centre: P, radius: f64, rings: u32) -> Solid {
    use std::f64::consts::PI;
    let around = 2 * rings;
    let mut positions = vec![[centre[0], centre[1], centre[2] - radius]];
    for i in 1..rings {
        let up = PI * f64::from(i) / f64::from(rings);
        for j in 0..around {
            let turn = 2.0 * PI * f64::from(j) / f64::from(around);
            positions.push([
                centre[0] + radius * up.sin() * turn.cos(),
                centre[1] + radius * up.sin() * turn.sin(),
                centre[2] - radius * up.cos(),
            ]);
        }
    }
    let top = positions.len() as u32;
    positions.push([centre[0], centre[1], centre[2] + radius]);
    let at = |i: u32, j: u32| 1 + (i - 1) * around + j % around;
    let mut triangles = Vec::new();
    for j in 0..around {
        triangles.push([0, at(1, j + 1), at(1, j)]);
        triangles.push([top, at(rings - 1, j), at(rings - 1, j + 1)]);
        for i in 1..rings - 1 {
            triangles.push([at(i, j), at(i, j + 1), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i + 1, j)]);
        }
    }
    (positions, triangles)
}

fn turned((mut positions, triangles): Solid, angle: f64) -> Solid {
    let (s, c) = angle.sin_cos();
    for [x, y, z] in &mut positions {
        (*x, *y) = (c * *x - s * *y, s * *x + c * *y);
        (*y, *z) = (c * *y - s * *z, s * *y + c * *z);
    }
    (positions, triangles)
}

fn volume_of(positions: &[P], triangles: &[Tri]) -> f64 {
    let six: f64 = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            a[0] * (b[1] * c[2] - b[2] * c[1])
                + a[1] * (b[2] * c[0] - b[0] * c[2])
                + a[2] * (b[0] * c[1] - b[1] * c[0])
        })
        .sum();
    six / 6.0
}

fn made(a: &Solid, b: &Solid, operation: Operation) -> Result<Combined> {
    combine(
        (&a.0, &a.1),
        (&b.0, &b.1),
        operation,
        &mut MOST_WORK.clone(),
        &mut || false,
    )
}

/// The volumes of join, cut and intersection, each checked to be closed by `combine` itself.
fn volumes(a: &Solid, b: &Solid) -> [f64; 3] {
    [Operation::Join, Operation::Cut, Operation::Intersect].map(|operation| {
        let c = made(a, b, operation).unwrap_or_else(|e| panic!("{operation:?}: {e:?}"));
        assert_eq!(c.triangles.len(), c.sources.len());
        volume_of(&c.positions, &c.triangles)
    })
}

#[track_caller]
fn near(got: [f64; 3], want: [f64; 3]) {
    for (g, w) in got.iter().zip(want) {
        assert!(
            (g - w).abs() <= 1.0e-9 * w.abs().max(1.0),
            "{got:?} is not {want:?}"
        );
    }
}

/// Volumes that must agree whatever the shapes are.
#[track_caller]
fn agree(a: &Solid, b: &Solid) {
    let (va, vb) = (volume_of(&a.0, &a.1), volume_of(&b.0, &b.1));
    let [join, cut, both] = volumes(a, b);
    near([join + both, cut + both, 0.0], [va + vb, va, 0.0]);
    let [_, other, _] = volumes(b, a);
    near([other + both, 0.0, 0.0], [vb, 0.0, 0.0]);
}

#[test]
fn boxes_that_overlap_touch_or_miss() {
    let a = cuboid([0.0; 3], [10.0; 3]);
    // 5 x 8 x 8 = 320 in common.
    near(
        volumes(&a, &cuboid([5.0, 2.0, 2.0], [10.0; 3])),
        [1680.0, 680.0, 320.0],
    );
    // Flush on four sides: 5 x 10 x 10 in common.
    near(
        volumes(&a, &cuboid([5.0, 0.0, 0.0], [10.0; 3])),
        [1500.0, 500.0, 500.0],
    );
    // Side by side: the wall goes.
    let side = cuboid([10.0, 0.0, 0.0], [10.0; 3]);
    near(volumes(&a, &side), [2000.0, 1000.0, 0.0]);
    let joined = made(&a, &side, Operation::Join).unwrap();
    assert!(joined.triangles.iter().all(|t| {
        t.iter()
            .any(|&i| (joined.positions[i as usize][0] - 10.0).abs() > 1.0e-12)
    }));
    // Part of a wall, an edge, a corner, nothing.
    near(
        volumes(&a, &cuboid([10.0, 3.0, 4.0], [10.0; 3])),
        [2000.0, 1000.0, 0.0],
    );
    near(
        volumes(&a, &cuboid([10.0, 10.0, 0.0], [10.0; 3])),
        [2000.0, 1000.0, 0.0],
    );
    near(
        volumes(&a, &cuboid([10.0; 3], [10.0; 3])),
        [2000.0, 1000.0, 0.0],
    );
    near(
        volumes(&a, &cuboid([20.0; 3], [10.0; 3])),
        [2000.0, 1000.0, 0.0],
    );
}

#[test]
fn a_box_within_another_leaves_a_hollow() {
    let a = cuboid([0.0; 3], [10.0; 3]);
    let inner = cuboid([3.0; 3], [4.0; 3]);
    near(volumes(&a, &inner), [1000.0, 936.0, 64.0]);
    // Standing on the floor inside, and a slot right through.
    near(
        volumes(&a, &cuboid([3.0, 3.0, 0.0], [4.0; 3])),
        [1000.0, 936.0, 64.0],
    );
    near(
        volumes(&a, &cuboid([3.0, 3.0, 0.0], [4.0, 4.0, 10.0])),
        [1000.0, 840.0, 160.0],
    );
    assert!(made(&inner, &a, Operation::Cut)
        .unwrap()
        .triangles
        .is_empty());
}

#[test]
fn a_mesh_and_itself() {
    for solid in [
        cuboid([0.1; 3], [10.0; 3]),
        turned(ball([1.0; 3], 5.0, 8), 0.3),
    ] {
        let v = volume_of(&solid.0, &solid.1);
        near(volumes(&solid, &solid), [v, 0.0, v]);
        assert!(made(&solid, &solid, Operation::Cut)
            .unwrap()
            .triangles
            .is_empty());
    }
}

#[test]
fn round_and_turned_meshes_keep_their_volumes() {
    let a = ball([0.0; 3], 5.0, 16);
    agree(&a, &ball([3.0, 1.0, 0.5], 4.0, 12));
    agree(&a, &cuboid([0.0; 3], [10.0; 3]));
    agree(&a, &turned(a.clone(), 0.01));
    for step in 1..12 {
        let angle = f64::from(step) * 0.37;
        agree(
            &cuboid([-5.0; 3], [10.0; 3]),
            &turned(cuboid([-5.0; 3], [10.0; 3]), angle),
        );
        agree(
            &turned(a.clone(), angle),
            &turned(cuboid([0.0; 3], [7.0; 3]), 2.0 * angle),
        );
    }
}

#[test]
fn a_result_can_be_combined_again() {
    let mut body = cuboid([0.0; 3], [40.0, 10.0, 10.0]);
    let mut volume = 4000.0;
    for step in 0..8 {
        let x = 4.0 + 4.5 * f64::from(step);
        let tool = turned(ball([x, 5.0, 9.0], 2.5, 10), 0.01 * f64::from(step));
        let common = made(&body, &tool, Operation::Intersect).unwrap();
        let cut = made(&body, &tool, Operation::Cut).unwrap();
        volume -= volume_of(&common.positions, &common.triangles);
        body = (cut.positions, cut.triangles);
        near([volume_of(&body.0, &body.1), 0.0, 0.0], [volume, 0.0, 0.0]);
    }
}

#[test]
fn a_triangle_of_no_area_is_no_hindrance() {
    // The box with a corner added on one edge, and the flat triangle that closes the gap.
    let mut a = cuboid([0.0; 3], [10.0; 3]);
    let t =
        a.1.iter()
            .position(|t| edges(*t).contains(&[0, 1]))
            .unwrap();
    let [p, q, r] = a.1[t];
    let [p, q, r] = if [p, q] == [0, 1] {
        [p, q, r]
    } else if [q, r] == [0, 1] {
        [q, r, p]
    } else {
        [r, p, q]
    };
    a.0.push([4.0, 0.0, 0.0]);
    a.1[t] = [p, 8, r];
    a.1.extend([[8, q, r], [p, q, 8]]);
    near(
        volumes(&a, &cuboid([2.0, -5.0, -5.0], [4.0, 10.0, 10.0])),
        [1300.0, 900.0, 100.0],
    );
}

/// Two boxes through each other in one mesh hold what either of them holds: where the first box
/// meets them, 4.5 long and 4 x 4 + 6 x 6 - 3 x 3 = 43 across.
#[test]
fn a_mesh_through_itself_holds_what_its_parts_hold() {
    let mut twice = cuboid([5.0, 2.0, 2.0], [10.0, 4.0, 4.0]);
    let more = cuboid([5.0, 3.0, 3.0], [10.0, 6.0, 6.0]);
    twice.1.extend(more.1.iter().map(|t| t.map(|i| i + 8)));
    twice.0.extend(more.0);
    let shifted = cuboid([-0.5, 0.25, 0.125], [10.0; 3]);
    near(volumes(&shifted, &twice), [1236.5, 806.5, 193.5]);
}

/// Two shells in one mesh.
fn both(mut a: Solid, b: Solid) -> Solid {
    let first = a.0.len() as u32;
    a.1.extend(b.1.iter().map(|t| t.map(|i| i + first)));
    a.0.extend(b.0);
    a
}

/// A shell within another the same way round adds nothing to what the mesh holds, whether or not
/// the other mesh comes near it: 20 x 20 x 20 less 10 x 10 x 10. One turned inward is a hollow.
#[test]
fn a_shell_within_a_shell_counts_once() {
    let block = cuboid([0.0; 3], [20.0; 3]);
    let nested = both(cuboid([5.0; 3], [10.0; 3]), cuboid([7.0; 3], [2.0; 3]));
    near(volumes(&block, &nested), [8000.0, 7000.0, 1000.0]);
    let far = both(cuboid([50.0; 3], [10.0; 3]), cuboid([52.0; 3], [2.0; 3]));
    near(volumes(&block, &far), [9000.0, 8000.0, 0.0]);
    let crossed = both(cuboid([5.0; 3], [4.0; 3]), cuboid([7.0; 3], [4.0; 3]));
    near(volumes(&block, &crossed), [8000.0, 7880.0, 120.0]);
    let (positions, mut inner) = cuboid([7.0; 3], [2.0; 3]);
    for t in &mut inner {
        t.swap(1, 2);
    }
    let hollow = both(cuboid([5.0; 3], [10.0; 3]), (positions, inner));
    near(volumes(&block, &hollow), [8000.0, 7008.0, 992.0]);
}

/// Each triangle of the result names the given one it came from, also after one that is skipped.
#[test]
fn sources_are_the_given_triangles() {
    let (positions, triangles) = cuboid([0.0; 3], [10.0; 3]);
    let with_point = [&[[0, 0, 0]][..], &triangles].concat();
    let far = cuboid([50.0; 3], [1.0; 3]);
    let cut = made(&(positions, with_point), &far, Operation::Cut).unwrap();
    let mut sources: Vec<_> = cut.sources.iter().map(|s| format!("{s:?}")).collect();
    sources.sort();
    sources.dedup();
    assert_eq!(sources.len(), 12);
    assert!(
        !sources.contains(&format!("{:?}", (false, 0u32))),
        "{sources:?}"
    );
}

#[test]
fn what_cannot_be_combined_is_said() {
    let a = cuboid([0.0; 3], [10.0; 3]);
    let mut open = cuboid([5.0; 3], [10.0; 3]);
    open.1.pop();
    assert!(matches!(
        made(&a, &open, Operation::Join),
        Err(CombineError::Open { second: true, .. })
    ));
    let mut bad = a.clone();
    bad.0[3][1] = f64::NAN;
    assert_eq!(made(&bad, &a, Operation::Join), Err(CombineError::Invalid));
    let stopped = combine(
        (&a.0, &a.1),
        (&a.0, &a.1),
        Operation::Join,
        &mut MOST_WORK.clone(),
        &mut || true,
    );
    assert_eq!(stopped, Err(CombineError::Cancelled));
    // Turned inside out as a whole: as if it were not.
    let mut inward = a.clone();
    inward.1.iter_mut().for_each(|t| t.swap(0, 1));
    near(
        volumes(&inward, &cuboid([5.0, 2.0, 2.0], [10.0; 3])),
        [1680.0, 680.0, 320.0],
    );
}

#[test]
fn sizes_far_apart_and_far_out() {
    for scale in [1.0e-6, 1.0e-3, 1.0e5] {
        let a = turned(cuboid([0.0; 3], [scale; 3]), 0.4);
        let b = turned(cuboid([scale * 0.5; 3], [scale; 3]), 0.4);
        let got = volumes(&a, &b).map(|v| v / scale.powi(3));
        near(got, [1.875, 0.875, 0.125]);
    }
}

#[test]
#[ignore = "a measurement: run with --release"]
fn how_long_large_meshes_take() {
    for rings in [50, 100, 220] {
        let (a, b) = (
            ball([0.0; 3], 5.0, rings),
            ball([3.0, 1.0, 0.5], 4.0, rings),
        );
        let mut left = MOST_WORK;
        let (first, second) = ((&a.0[..], &a.1[..]), (&b.0[..], &b.1[..]));
        let from = std::time::Instant::now();
        let c = combine(first, second, Operation::Cut, &mut left, &mut || false).unwrap();
        eprintln!(
            "{} + {} -> {} in {:?}, {} steps",
            a.1.len(),
            b.1.len(),
            c.triangles.len(),
            from.elapsed(),
            MOST_WORK - left
        );
        let slab = cuboid([-20.0, -20.0, -20.0], [40.0, 40.0, 20.1]);
        let from = std::time::Instant::now();
        let c = made(&a, &slab, Operation::Cut).unwrap();
        eprintln!(
            "  by a slab -> {} in {:?}",
            c.triangles.len(),
            from.elapsed()
        );
    }
}

#[test]
#[ignore = "a measurement: run with --release"]
fn how_long_crowded_meshes_take() {
    for n in [25, 50, 70] {
        let (a, b) = (comb(n, 0), comb(n, 1));
        let mut left = MOST_WORK;
        let (first, second) = ((&a.0[..], &a.1[..]), (&b.0[..], &b.1[..]));
        let from = std::time::Instant::now();
        let c = combine(first, second, Operation::Intersect, &mut left, &mut || {
            false
        });
        eprintln!(
            "{n} by {n} slabs: {:?} in {:?}, {} steps",
            c.map(|c| c.triangles.len()),
            from.elapsed(),
            MOST_WORK - left
        );
    }
}

/// The narrowest triangle, as a part of the longest side of the mesh.
fn narrowest(c: &Combined) -> f64 {
    let size = c
        .positions
        .iter()
        .flatten()
        .fold(0.0, |m: f64, x| m.max(x.abs()));
    let widths = c
        .triangles
        .iter()
        .map(|&t| longest_first(&c.positions, t).unwrap().1);
    widths.fold(f64::INFINITY, f64::min) / size
}

/// A ball centred on an edge of a box has corners that should lie on the box's faces and stand off
/// them by rounding alone. The exact cut left triangles that narrow, which Reduce Mesh refused
/// ("numerically uncertain triangle"). The volume left is the box less a quarter of the ball.
#[test]
fn corners_a_rounding_off_a_face_leave_no_triangle_without_width() {
    let a = cuboid([-16.0, -11.0, 0.0], [36.0, 27.0, 17.0]);
    for (rings, step) in [
        (8, 0.0),
        (12, 0.0),
        (20, 0.0),
        (12, 1.0e-15),
        (12, -4.0e-15),
        (20, 7.0e-15),
    ] {
        let b = ball([2.0, -11.0 + step, 17.0 - step], 13.7, rings);
        for operation in [Operation::Join, Operation::Cut, Operation::Intersect] {
            let c = made(&a, &b, operation).unwrap();
            assert!(
                narrowest(&c) > NOISE,
                "{rings} {step} {operation:?}: {}",
                narrowest(&c)
            );
            let corners: Vec<u32> = c.triangles.iter().flatten().copied().collect();
            let half = c.triangles.len() / 2;
            crate::mesh_reduce::reduce_mesh(&c.positions, &corners, None, half).unwrap();
        }
        let quarter = volume_of(&b.0, &b.1) / 4.0;
        let cut = made(&a, &b, Operation::Cut).unwrap();
        let left = volume_of(&cut.positions, &cut.triangles);
        assert!(
            (left - (36.0 * 27.0 * 17.0 - quarter)).abs() < 1.0e-8,
            "{left}"
        );
    }
}

/// Two boxes with one edge in common, 1000 each, and a box over that edge that takes 5 x 5 x 6
/// from both.
#[test]
fn a_mesh_that_touches_itself_along_an_edge() {
    let mut twice = cuboid([0.0; 3], [10.0; 3]);
    let more = cuboid([10.0, 10.0, 0.0], [10.0; 3]);
    twice.1.extend(more.1.iter().map(|t| t.map(|i| i + 8)));
    twice.0.extend(more.0);
    let over = cuboid([5.0, 5.0, 2.0], [10.0, 10.0, 6.0]);
    near(volumes(&twice, &over), [2300.0, 1700.0, 300.0]);
    near(volumes(&over, &twice), [2300.0, 300.0, 300.0]);
}

/// One result cut and joined over and over, with shapes whose faces, edges and corners fall on
/// those before them, but for rounding: it comes to touch itself and to pass a rounding through
/// itself, and every step still keeps the volumes. The seeds are of chains that need this.
#[test]
fn a_chain_of_steps_on_a_grid() {
    for seed in [893_u64, 1316] {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut pick = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) % n
        };
        let mut whole = cuboid([-4.8; 3], [9.6; 3]);
        for step in 0..15 {
            let mut at = || 0.6 * (pick(17) as f64 - 8.0);
            let from = [at(), at(), at()];
            let mut size = || 0.6 * (1.0 + pick(5) as f64);
            let size = [size(), size(), size()];
            let tool = if pick(2) == 0 {
                cuboid(from, size)
            } else {
                ball(from, size[0], 6)
            };
            let [join, cut, both] = volumes(&whole, &tool);
            let (v, t) = (volume_of(&whole.0, &whole.1), volume_of(&tool.0, &tool.1));
            near([join + both, cut + both, 0.0], [v + t, v, 0.0]);
            let operation = if step % 3 == 0 {
                Operation::Join
            } else {
                Operation::Cut
            };
            let c = made(&whole, &tool, operation).expect("a step");
            whole = (c.positions, c.triangles);
        }
    }
}

/// Enough triangles to go to several threads, whose turn it is must not show.
#[test]
fn a_result_is_the_same_every_time() {
    let (a, b) = (ball([0.0; 3], 5.0, 30), ball([3.0, 1.0, 0.5], 4.0, 30));
    let first = made(&a, &b, Operation::Cut);
    assert!(first.is_ok());
    for _ in 0..3 {
        assert_eq!(first, made(&a, &b, Operation::Cut));
    }
}

/// A hole leaves the corners of its two rims, and none where the drill crossed the edges of the
/// plate's own triangles. A drill of 12 sides adds 24 corners, and so 2 * 24 + 4 = 52 triangles
/// (V - E + F = 2 - 2 holes, with 2 E = 3 F).
#[test]
fn many_holes_leave_only_the_corners_they_need() {
    let drill = |x: f64, y: f64| {
        let around = 12u32;
        let ring = |z: f64| {
            (0..around).map(move |j| {
                let turn = 2.0 * std::f64::consts::PI * f64::from(j) / f64::from(around);
                [x + 3.0 * turn.cos(), y + 3.0 * turn.sin(), z]
            })
        };
        let positions: Vec<P> = ring(-1.0).chain(ring(3.0)).collect();
        let mut triangles = Vec::new();
        for j in 0..around {
            let k = (j + 1) % around;
            triangles.extend([[j, k, around + k], [j, around + k, around + j]]);
            if j > 0 && k > 0 {
                triangles.extend([[0, k, j], [around, around + j, around + k]]);
            }
        }
        (positions, triangles)
    };
    for angle in [0.0, 0.3] {
        let mut plate = turned(cuboid([0.0; 3], [40.0, 40.0, 2.0]), angle);
        for n in 0..16 {
            let at = |n: u32| 5.0 + 10.0 * f64::from(n);
            let tool = turned(drill(at(n % 4), at(n / 4)), angle);
            let c = made(&plate, &tool, Operation::Cut).expect("a hole");
            assert_eq!(c.positions.len(), 8 + 24 * (n as usize + 1), "{angle} {n}");
            assert_eq!(c.triangles.len(), 12 + 52 * (n as usize + 1), "{angle} {n}");
            plate = (c.positions, c.triangles);
        }
        // A regular 12-gon of radius 3 has the area 12 / 2 * 9 * sin 30° = 27.
        let volume = volume_of(&plate.0, &plate.1);
        assert!((volume - (3200.0 - 16.0 * 54.0)).abs() < 1.0e-8, "{volume}");
    }
}

/// Slices put together again leave no wall between them, although the height of a cut from above and
/// of the one from below are a last digit apart.
#[test]
fn slices_put_together_again_leave_no_walls() {
    let mut rest = ball([0.0; 3], 10.0, 12);
    let whole = volume_of(&rest.0, &rest.1);
    let mut joined: Option<Solid> = None;
    for k in 0..25 {
        let slab = cuboid(
            [-20.0, -20.0, -10.0 + 0.8 * f64::from(k)],
            [40.0, 40.0, 0.8],
        );
        let slice = made(&rest, &slab, Operation::Intersect).expect("a slice");
        let left = made(&rest, &slab, Operation::Cut).expect("the rest");
        rest = (left.positions, left.triangles);
        let slice = (slice.positions, slice.triangles);
        joined = Some(match joined {
            None => slice,
            Some(below) => {
                let c = made(&below, &slice, Operation::Join).expect("a join");
                assert_eq!(c.touching, 0, "slice {k}");
                (c.positions, c.triangles)
            }
        });
    }
    let (positions, triangles) = joined.expect("slices");
    assert!((volume_of(&positions, &triangles) - whole).abs() < 1.0e-8);
}

/// `n` slabs side by side along `axis`, each across the whole of the other two.
fn comb(n: u32, axis: usize) -> Solid {
    let mut all = Solid::default();
    for i in 0..n {
        let (mut from, mut size) = ([0.0; 3], [2.0 * f64::from(n); 3]);
        from[axis] = 2.0 * f64::from(i) + 0.25 * axis as f64;
        size[axis] = 1.0;
        // The third way they are not quite as long, so that no faces lie on each other.
        from[2] = -0.5 * axis as f64;
        size[2] += axis as f64;
        all = both(all, cuboid(from, size));
    }
    all
}

/// Two small meshes can meet in very many places: the steps are counted while they are taken.
#[test]
fn more_work_than_allowed_is_refused() {
    let (a, b) = (comb(12, 0), comb(12, 1));
    let run = |work: &mut u64| {
        combine(
            (&a.0, &a.1),
            (&b.0, &b.1),
            Operation::Intersect,
            work,
            &mut || false,
        )
    };
    let mut left = MOST_WORK;
    assert!(run(&mut left).is_ok());
    let needed = MOST_WORK - left;
    assert!(needed > 100 * (a.1.len() + b.1.len()) as u64, "{needed}");
    // The same on any number of cores: exactly enough is enough, and one step less is not.
    let mut exact = needed;
    assert!(run(&mut exact).is_ok());
    assert_eq!(exact, 0);
    for work in [0, needed / 3, needed - 1] {
        let refused = run(&mut work.clone());
        assert_eq!(
            refused.unwrap_err(),
            CombineError::TooMuch,
            "{work} of {needed}"
        );
    }
}

/// The steps after the search and the split ask too, up to the last clean-up of the result.
#[test]
fn a_late_step_can_be_cancelled() {
    let (a, b) = (ball([0.0; 3], 10.0, 40), ball([3.0; 3], 10.0, 40));
    let mut points = Points::new(&Arc::new(Work {
        done: AtomicU64::new(0),
        most: MOST_WORK,
    }));
    let mesh = read(
        (&a.0, &a.1),
        false,
        &mut points,
        &mut HashMap::new(),
        &mut || false,
    )
    .unwrap();
    let kept: Vec<(Tri, (bool, u32))> = mesh.triangles.iter().map(|t| (*t, (false, 0))).collect();
    let stopped = Some(CombineError::Cancelled);
    assert_eq!(write(&points, &kept, &mut || true).err(), stopped);
    let mut done = write(&points, &kept, &mut || false).unwrap();
    assert_eq!(
        clean::walls(&mut done.clone(), 1.0e-9, &mut || true).err(),
        stopped
    );
    assert_eq!(
        widen(&mut done, 1.0e-9, &points, &mut || true).err(),
        stopped
    );

    // A whole run told to stop never gives a result, wherever it is by then. How often it asks
    // depends on how the cores share the work.
    let whole = |stop_at: usize| {
        let mut asked = 0;
        let mut cancel = || {
            asked += 1;
            asked >= stop_at
        };
        let work = &mut MOST_WORK.clone();
        let got = combine(
            (&a.0, &a.1),
            (&b.0, &b.1),
            Operation::Join,
            work,
            &mut cancel,
        );
        (got.err(), asked)
    };
    let (none, asked) = whole(usize::MAX);
    assert_eq!(none, None);
    for stop_at in [1, 5, asked / 2, asked - asked / 5] {
        let (got, asked) = whole(stop_at);
        let want = if asked >= stop_at { stopped } else { None };
        assert_eq!(got, want, "{asked} of {stop_at}");
    }
}
