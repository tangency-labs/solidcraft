//! Parts described in plain numbers, against gaps worked out by hand. The parts a kernel makes, and
//! placements against its solids, are in the application's `feature-contact` tests.
use super::*;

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
