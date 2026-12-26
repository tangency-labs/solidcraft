//! Parts described in plain numbers, against gaps worked out by hand. The parts a kernel makes, and
//! placements against its solids, are in the application's `feature-contact` tests.
use super::geom::Frame;
use super::*;
use crate::det::DetMath;
use crate::prelude::*;

pub(super) const TOUCH: f64 = 2e-5;
type Mat = [[f64; 4]; 4];

fn shift(x: f64, y: f64, z: f64) -> Mat {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, z, 1.0],
    ]
}

/// A part of one whole surface, its material inside it.
fn whole(surface: Analytic, size: f64) -> Curved {
    let faces = [GivenFace {
        surface,
        loops: Vec::new(),
    }];
    Curved::new(&Given {
        size,
        points: &[],
        edges: &[],
        faces: &faces,
        outward: &|_, p| Some(Vec3::from(surface.unit_normal(p.into()))),
        on_face: &|_, _, _| None,
    })
    .unwrap()
}

fn ball(radius: f64) -> Curved {
    let center = [0.0; 3];
    whole(Analytic::Sphere { center, radius }, 2.0 * radius)
}

/// A solid turned about z: the side `surface` between its circles at `ends` (height and radius, the
/// lower first), closed by a flat disc at each.
fn turned(surface: Analytic, ends: [[f64; 2]; 2]) -> Curved {
    let points = ends.map(|[z, r]| Vec3::new(r, 0.0, z));
    let circle = |i: usize| GivenEdge {
        curve: GivenCurve::Circle {
            center: Vec3::Z * ends[i][0],
            axis: Vec3::Z,
            start: points[i],
            radius: ends[i][1],
            span: std::f64::consts::TAU,
        },
        faces: [0, i + 1],
        ends: [i, i],
    };
    let seam = GivenEdge {
        curve: GivenCurve::Line,
        faces: [0, 0],
        ends: [0, 1],
    };
    let disc = |i: usize, up: f64| GivenFace {
        surface: Analytic::Plane {
            origin: [0.0, 0.0, ends[i][0]],
            normal: [0.0, 0.0, up],
        },
        loops: vec![vec![(i as u32, up > 0.0)]],
    };
    let side = GivenFace {
        surface,
        loops: vec![vec![(0, true), (2, true), (1, false), (2, false)]],
    };
    Curved::new(&Given {
        size: 2.0 * ends[0][1].max(ends[1][1]).max(ends[1][0] - ends[0][0]),
        points: &points,
        edges: &[circle(0), circle(1), seam],
        faces: &[side, disc(0, -1.0), disc(1, 1.0)],
        outward: &|f, p| {
            Some(match f {
                0 => Vec3::from(surface.unit_normal(p.into())),
                1 => -Vec3::Z,
                _ => Vec3::Z,
            })
        },
        on_face: &|_, _, _| None,
    })
    .unwrap()
}

/// The cube of half-size `h` about the origin.
pub(super) fn cube(h: f64) -> Curved {
    cube_with(h, 0.0).unwrap()
}

/// The same with its first corner, and the ends of the edges there, `off` out along z from where its
/// faces meet; `None` where it is not read.
fn cube_with(h: f64, off: f64) -> Option<Curved> {
    let corner = |i: usize| {
        let on = |bit: usize| if i & bit == 0 { -h } else { h };
        Vec3::new(on(1), on(2), on(4))
    };
    let mut points: Vec<Vec3> = (0..8).map(corner).collect();
    points[0].z -= off;
    // Each face's corners, turning left seen from outside.
    let rounds = [
        ([0, 4, 6, 2], [-1.0, 0.0, 0.0]),
        ([1, 3, 7, 5], [1.0, 0.0, 0.0]),
        ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
        ([2, 6, 7, 3], [0.0, 1.0, 0.0]),
        ([0, 2, 3, 1], [0.0, 0.0, -1.0]),
        ([4, 5, 7, 6], [0.0, 0.0, 1.0]),
    ];
    let mut edges: Vec<GivenEdge> = Vec::new();
    let mut faces = Vec::new();
    for (f, (round, normal)) in rounds.iter().enumerate() {
        let mut one = Vec::new();
        for i in 0..4 {
            let (a, b) = (round[i], round[(i + 1) % 4]);
            if let Some(e) = edges.iter().position(|e| e.ends == [b, a]) {
                edges[e].faces[1] = f;
                one.push((e as u32, false));
            } else {
                one.push((edges.len() as u32, true));
                edges.push(GivenEdge {
                    curve: GivenCurve::Line,
                    faces: [f, f],
                    ends: [a, b],
                });
            }
        }
        faces.push(GivenFace {
            surface: Analytic::Plane {
                origin: corner(round[0]).into(),
                normal: *normal,
            },
            loops: vec![one],
        });
    }
    assert_eq!(edges.len(), 12);
    Curved::new(&Given {
        size: 2.0 * h,
        points: &points,
        edges: &edges,
        faces: &faces,
        outward: &|f, _| Some(Vec3::from(rounds[f].1)),
        on_face: &|_, _, _| None,
    })
}

/// `a` where it is and `b` moved by (x, y, z): clear by exactly `gap`, both ways round.
fn clear(a: &Curved, b: &Curved, [x, y, z]: [f64; 3], gap: f64) {
    let stay = shift(0.0, 0.0, 0.0);
    let ways = [
        a.contact(&stay, b, &shift(x, y, z), TOUCH),
        b.contact(&stay, a, &shift(-x, -y, -z), TOUCH),
    ];
    for got in ways {
        let CurvedContact::Clear {
            gap: found,
            exact: true,
        } = got
        else {
            panic!("{got:?}, true gap {gap}")
        };
        assert!(
            found <= gap + 1e-14 && found >= gap - GAP_EPS - 1e-14,
            "{found}, true {gap}"
        );
    }
}

#[test]
fn balls_cubes_and_rings_at_known_gaps() {
    let (one, two, box5) = (ball(1.0), ball(2.0), cube(5.0));
    clear(&one, &two, [3.0, 4.0, 0.0], 2.0);
    // Over a face, an edge and a corner.
    clear(&box5, &one, [1.0, 2.0, 6.5], 0.5);
    clear(&box5, &one, [7.0, 7.0, 1.0], 2.0 * 2f64.sqrt() - 1.0);
    clear(&box5, &one, [7.0, 7.0, 7.0], 2.0 * 3f64.sqrt() - 1.0);
    clear(&box5, &box5, [10.25, 1.0, -2.0], 0.25);
    let ring = whole(
        Analytic::Torus {
            axis: [0.0, 0.0, 1.0],
            center: [0.0; 3],
            major: 10.0,
            minor: 2.0,
        },
        24.0,
    );
    // In the ring's middle, and beside its tube.
    clear(&ring, &one, [0.0, 0.0, 0.0], 7.0);
    clear(&ring, &one, [10.0, 0.0, 3.5], 0.5);
}

#[test]
fn overlaps_and_one_part_in_another() {
    let (one, box5) = (ball(1.0), cube(5.0));
    let stay = shift(0.0, 0.0, 0.0);
    for at in [[0.0, 0.0, 5.5], [5.2, 5.2, 0.0], [1.0, 2.0, 3.0]] {
        let got = box5.contact(&stay, &one, &shift(at[0], at[1], at[2]), TOUCH);
        assert!(
            matches!(got, CurvedContact::Overlap { depth } if depth > TOUCH),
            "{at:?}: {got:?}"
        );
    }
    // Touching: left to the caller.
    let got = box5.contact(&stay, &one, &shift(0.0, 0.0, 6.0), TOUCH);
    assert_eq!(got, CurvedContact::Undecided);
}

#[test]
fn a_placement_that_is_no_turn_is_undecided() {
    let one = ball(1.0);
    let mut mirror = shift(5.0, 0.0, 0.0);
    mirror[0][0] = -1.0;
    let got = one.contact(&shift(0.0, 0.0, 0.0), &one, &mirror, TOUCH);
    assert_eq!(got, CurvedContact::Undecided);
}

/// A cube 10 m across, whose touch band is 1e-3 mm: a corner 5e-4 mm off its faces is within 1e-7 of
/// its size, but two parts read that loosely could be told apart by the band while they overlap. It
/// is not read; one a tenth as far off is, and gaps between such parts are as near as between small
/// ones.
#[test]
fn a_large_part_is_read_no_more_loosely_than_the_touch_band_allows() {
    let h = 5000.0;
    assert!(cube_with(h, 5e-4).is_none());
    let large = cube_with(h, 5e-5).unwrap();
    let one = ball(1.0);
    for gap in [1.0, 2e-3] {
        let got = large.contact(
            &shift(0.0, 0.0, 0.0),
            &one,
            &shift(30.0, 20.0, h + 1.0 + gap),
            1e-3,
        );
        let CurvedContact::Clear {
            gap: found,
            exact: true,
        } = got
        else {
            panic!("{got:?}, true gap {gap}")
        };
        assert!((found - gap).abs() < 1e-8, "{found}, true {gap}");
    }
}

/// A cone cut off short of its apex, and a cube with a corner exactly where the apex would be: that
/// point is on the cone's whole surface but not on the part, whose nearest point is on the disc that
/// ends it.
#[test]
fn the_apex_a_cone_is_cut_off_from_is_not_part_of_it() {
    let half_angle = std::f64::consts::FRAC_PI_4;
    let cone = Analytic::Cone {
        axis: [0.0, 0.0, 1.0],
        apex: [0.0; 3],
        half_angle,
    };
    // From 1 to 2 along its lines.
    let (near, far) = (0.5f64.sqrt(), 2f64.sqrt());
    let frustum = turned(cone, [[near, near], [far, far]]);
    let h = 1.5;
    clear(&frustum, &cube(h), [-h; 3], near);
    let away = frustum.signed_distance(Vec3::ZERO).unwrap();
    assert!((away - near).abs() < 1e-12, "{away}");
    // A large ring through that point, tilted: the same gap whichever of the two is searched over.
    let (sn, cs) = 1.2f64.det_sin_cos();
    let ring = whole(
        Analytic::Torus {
            axis: [sn, 0.0, cs],
            center: [11.0 * cs, 0.0, -11.0 * sn],
            major: 10.0,
            minor: 1.0,
        },
        22.0,
    );
    let stay = shift(0.0, 0.0, 0.0);
    let ways = [
        frustum.contact(&stay, &ring, &stay, TOUCH),
        ring.contact(&stay, &frustum, &stay, TOUCH),
    ];
    let [
        CurvedContact::Clear {
            gap: one,
            exact: true,
        },
        CurvedContact::Clear {
            gap: other,
            exact: true,
        },
    ] = ways
    else {
        panic!("{ways:?}")
    };
    assert!(one > 0.6 && (one - other).abs() <= GAP_EPS, "{ways:?}");
}

/// A pin and a ring round it, tilted by 45 degrees, whose core circle's distance from the pin's axis
/// is flat to the third order where it is least: too many pieces of the circle may hold the nearest
/// point for it to be worked out, and the faces are searched. The gap is still never above the true one.
#[test]
fn a_ring_nearly_as_near_along_a_stretch_is_searched() {
    let pin = turned(
        Analytic::Cylinder {
            axis: [0.0, 0.0, 1.0],
            point: [0.0; 3],
            radius: 0.2,
        },
        [[-3.0, 0.2], [3.0, 0.2]],
    );
    let s = 0.5f64.sqrt();
    for off in [0.0, 1e-9, 1e-6] {
        let ring = whole(
            Analytic::Torus {
                axis: [0.0, -s, s],
                center: [-0.5, off * s, 0.0],
                major: 1.0,
                minor: 0.1,
            },
            2.2,
        );
        let stay = shift(0.0, 0.0, 0.0);
        let got = pin.contact(&stay, &ring, &stay, TOUCH);
        // Moving the ring by `off * s` changes the gap by no more.
        let CurvedContact::Clear { gap, .. } = got else {
            panic!("{got:?}")
        };
        assert!(
            gap <= 0.2 + off * s + 1e-14 && gap > 0.2 - 1e-6,
            "{off:e}: {gap}"
        );
    }
}

/// Half of a solid turned about z, the half where y is above 0. `at` are the corners (radius and
/// height) of its section, turning left, and `round` the centre of each side that is an arc (its
/// shorter one) and not straight. Face `k` is turned by the side from corner `k` to the next; the two flat
/// ones where the solid is cut in half come last.
fn half_turned(at: &[[f64; 2]], round: &[Option<[f64; 2]>]) -> Curved {
    let n = at.len();
    let side = |k: usize| (at[k], at[(k + 1) % n], round[k]);
    // How far the arc from `a` to `b` about `c` turns, to the left above 0.
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let (u, v) = ([a[0] - c[0], a[1] - c[1]], [b[0] - c[0], b[1] - c[1]]);
        (u[0] * v[1] - u[1] * v[0]).det_atan2(u[0] * v[0] + u[1] * v[1])
    };
    let reach = |a: [f64; 2], c: [f64; 2]| (a[0] - c[0]).det_hypot(a[1] - c[1]);
    let axis = [0.0, 0.0, 1.0];
    let surface = |k: usize| match side(k) {
        (a, _, Some([0.0, z])) => Analytic::Sphere {
            center: [0.0, 0.0, z],
            radius: reach(a, [0.0, z]),
        },
        (a, _, Some([major, z])) => Analytic::Torus {
            axis,
            center: [0.0, 0.0, z],
            major,
            minor: reach(a, [major, z]),
        },
        ([r, _], [s, _], None) if r == s => Analytic::Cylinder {
            axis,
            point: [0.0; 3],
            radius: r,
        },
        ([r, z], [s, w], None) if z != w => {
            let slope = (w - z) / (s - r);
            Analytic::Cone {
                axis: [0.0, 0.0, slope.signum()],
                apex: [0.0, 0.0, z - r * slope],
                half_angle: (1.0 / slope.abs()).det_atan2(1.0),
            }
        }
        ([_, z], ..) => Analytic::Plane {
            origin: [0.0, 0.0, z],
            normal: axis,
        },
    };
    let points: Vec<Vec3> = [1.0, -1.0]
        .iter()
        .flat_map(|x| at.iter().map(move |[r, z]| Vec3::new(x * r, 0.0, *z)))
        .collect();
    // The arcs the corners turn along, then the sides of the section at either end of them.
    let mut edges: Vec<GivenEdge> = (0..n)
        .map(|k| GivenEdge {
            curve: GivenCurve::Circle {
                center: Vec3::Z * at[k][1],
                axis: Vec3::Z,
                start: points[k],
                radius: at[k][0],
                span: std::f64::consts::PI,
            },
            faces: [(k + n - 1) % n, k],
            ends: [k, n + k],
        })
        .collect();
    for (i, x) in [1.0, -1.0].into_iter().enumerate() {
        for k in 0..n {
            let curve = match side(k) {
                (_, _, None) => GivenCurve::Line,
                (a, b, Some(c)) => GivenCurve::Circle {
                    center: Vec3::new(x * c[0], 0.0, c[1]),
                    axis: Vec3::Y * (-x * turn(a, b, c).signum()),
                    start: points[i * n + k],
                    radius: reach(a, c),
                    span: turn(a, b, c).abs(),
                },
            };
            edges.push(GivenEdge {
                curve,
                faces: [k, n + i],
                ends: [i * n + k, i * n + (k + 1) % n],
            });
        }
    }
    let mut faces: Vec<GivenFace> = (0..n)
        .map(|k| {
            let (one, other, next) = ((n + k) as u32, (2 * n + k) as u32, ((k + 1) % n) as u32);
            GivenFace {
                surface: surface(k),
                loops: vec![vec![
                    (one, false),
                    (k as u32, true),
                    (other, true),
                    (next, false),
                ]],
            }
        })
        .collect();
    let cut = Analytic::Plane {
        origin: [0.0; 3],
        normal: [0.0, -1.0, 0.0],
    };
    let ends: [Vec<(u32, bool)>; 2] = [
        (0..n).map(|k| ((n + k) as u32, true)).collect(),
        (0..n).rev().map(|k| ((2 * n + k) as u32, false)).collect(),
    ];
    faces.extend(ends.map(|lp| GivenFace {
        surface: cut,
        loops: vec![lp],
    }));
    let section = |p: Vec3| [p.x.det_hypot(p.y), p.z];
    Curved::new(&Given {
        size: 20.0,
        points: &points,
        edges: &edges,
        faces: &faces,
        outward: &|f, p| {
            if f >= n {
                return Some(-Vec3::Y);
            }
            let ([r, z], (a, b, c)) = (section(p), side(f));
            // To the right of the way the side runs.
            let [u, w] = match c {
                None => [b[1] - a[1], a[0] - b[0]],
                Some(c) => [r - c[0], z - c[1]].map(|d| d * turn(a, b, c)),
            };
            Vec3::new(p.x / r * u, p.y / r * u, w).normalized()
        },
        on_face: &|f, p, _| {
            let (a, b, c) = side(f);
            let (c, q) = (c?, section(p));
            let (all, part) = (turn(a, b, c), turn(a, q, c));
            Some(p.y > 0.0 && part * all > 0.0 && part.abs() < all.abs())
        },
    })
    .unwrap()
}

/// The section of a block 8 high round a hole of radius 2.931 with a chamfer of 1.992 at its top.
const COUNTERSINK: [[f64; 2]; 5] = [
    [2.931, 0.0],
    [10.0, 0.0],
    [10.0, 8.0],
    [4.923, 8.0],
    [2.931, 6.008],
];

/// A cone over a countersink cut in half, on its axis, its rims starting in the plane of the cut. It is
/// steeper than the countersink, so it comes down on the edge where that ends and the hole starts,
/// and with `left` to go that edge is `left` times the sine of its half-angle from its side. On the way
/// its lower rim, narrower than the hole, passes through the countersink's surface drawn on into the
/// hole, 0.496 before: that is not part of the block.
#[test]
fn a_cone_in_a_countersink_cut_in_half_is_as_near_as_its_edge() {
    let block = half_turned(&COUNTERSINK, &[None; 5]);
    let ([low, top], height) = ([2.014, 4.669], 4.091);
    let slope = (top - low) / height;
    let cone = turned(
        Analytic::Cone {
            axis: [0.0, 0.0, 1.0],
            apex: [0.0, 0.0, -low / slope],
            half_angle: slope.det_atan2(1.0),
        },
        [[0.0, low], [height, top]],
    );
    let [hole, edge] = COUNTERSINK[4];
    let rests = edge - (hole - low) / slope;
    assert!((25.979 - rests - 21.384).abs() < 5e-4, "{rests}");
    let sine = slope / 1f64.det_hypot(slope);
    // Where the rim is on the surface drawn on: a chamfer goes down 1 for each 1 in.
    let drawn_on = edge - (hole - low) - rests;
    assert!((drawn_on - 0.496).abs() < 5e-4, "{drawn_on}");
    for left in [0.7, drawn_on, 0.4, 0.1, 0.01] {
        clear(&block, &cone, [0.0, 0.0, rests + left], left * sine);
    }
}

/// Points of a face's surface past its ends, in line with the straight edges or arcs where it is cut
/// in half: none is on the face, whatever the surface.
#[test]
fn a_surface_past_the_end_of_its_face_is_off_it() {
    // The hole's wall, and what is between it and the top: a cone, a sphere, a torus.
    let cup = [
        COUNTERSINK[0],
        COUNTERSINK[1],
        COUNTERSINK[2],
        [24f64.sqrt(), 8.0],
        [2.931, 9.0 - (25.0 - 2.931 * 2.931f64).sqrt()],
    ];
    let rounded = [
        COUNTERSINK[0],
        COUNTERSINK[1],
        COUNTERSINK[2],
        [4.931, 8.0],
        [2.931, 6.0],
    ];
    for (at, centre) in [
        (COUNTERSINK, None),
        (cup, Some([0.0, 9.0])),
        (rounded, Some([4.931, 6.0])),
    ] {
        let half = half_turned(&at, &[None, None, None, centre, None]);
        let (a, b) = (at[3], at[4]);
        // The section's side from the top to the wall, `t` of the way along.
        let along = |t: f64| match centre {
            None => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t],
            Some(c) => {
                let angle = |p: [f64; 2]| (p[1] - c[1]).det_atan2(p[0] - c[0]);
                let (from, to) = (angle(a), angle(b));
                // The shorter way round.
                let by = (to - from + 3.0 * std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
                let (s, co) = (from + (by - std::f64::consts::PI) * t).det_sin_cos();
                let r = (a[0] - c[0]).det_hypot(a[1] - c[1]);
                [c[0] + r * co, c[1] + r * s]
            }
        };
        let wall = |z: f64| (4, [2.931, z], z > 0.0 && z < b[1]);
        let points = [-0.3, 0.5, 1.3].map(|t| (3, along(t), t > 0.0 && t < 1.0));
        for (f, [r, z], on) in points.into_iter().chain([wall(-1.0), wall(3.0), wall(7.0)]) {
            let told = |x: f64, y: f64| {
                let p = Vec3::new(x * r, y * r, z);
                trim::holds(&half.edges, half.scale, &half.faces[f], p)
            };
            for x in [1.0, -1.0] {
                // On the face the point is on its edge there: the edges decide.
                let want = (!on).then_some(false);
                assert_eq!(told(x, 0.0), want, "{centre:?}: face {f} at {r}, {z}");
            }
            assert_eq!(told(0.6, 0.8), Some(on), "{centre:?}: face {f} at {r}, {z}");
        }
    }
}

/// A cone up to its apex, its rim two arcs that meet at any angle: the apex is its nearest point to
/// one straight behind it.
#[test]
fn a_cone_holds_its_apex_wherever_its_rims_arcs_meet() {
    let surface = Analytic::Cone {
        axis: [0.0, 0.0, 1.0],
        apex: [0.0; 3],
        half_angle: std::f64::consts::FRAC_PI_4,
    };
    let frame = Frame::new(Vec3::ZERO, Vec3::Z).unwrap();
    for th in [0.0, 0.37, 1.0, 2.41, 4.53] {
        let points = [0.0, 2.0].map(|by| frame.radial(th + by) * 2.0 + Vec3::Z * 2.0);
        let arc = |i: usize, span: f64| GivenEdge {
            curve: GivenCurve::Circle {
                center: Vec3::Z * 2.0,
                axis: Vec3::Z,
                start: points[i],
                radius: 2.0,
                span,
            },
            faces: [0, 1],
            ends: [i, 1 - i],
        };
        let disc = Analytic::Plane {
            origin: [0.0, 0.0, 2.0],
            normal: [0.0, 0.0, 1.0],
        };
        let cone = Curved::new(&Given {
            size: 4.0,
            points: &points,
            edges: &[arc(0, 2.0), arc(1, std::f64::consts::TAU - 2.0)],
            faces: &[
                GivenFace {
                    surface,
                    loops: vec![vec![(1, false), (0, false)]],
                },
                GivenFace {
                    surface: disc,
                    loops: vec![vec![(0, true), (1, true)]],
                },
            ],
            outward: &|f, p| {
                Some(if f == 0 {
                    Vec3::from(surface.unit_normal(p.into()))
                } else {
                    Vec3::Z
                })
            },
            on_face: &|_, _, _| None,
        })
        .unwrap();
        let away = cone.signed_distance(-Vec3::Z).unwrap();
        assert!((away - 1.0).abs() < 1e-12, "arcs meeting at {th}: {away}");
    }
}
