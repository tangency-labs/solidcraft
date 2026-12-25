//! Parts described in plain numbers, against gaps worked out by hand. The parts a kernel makes, and
//! placements against its solids, are in the application's `feature-contact` tests.
use super::*;
use crate::det::DetMath;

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
