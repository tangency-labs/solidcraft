//! The stepped shaft of #37828: (2,0) → (6,0) → (6,10) → (4,10) → (4,18) → (2,18) → close, turned
//! about z. Its volume is π(36−4)·10 + π(16−4)·8 = 416π.

use super::*;
use crate::vec_geom::Vec2Geom;

const TOL: Tolerance = Tolerance {
    length: 1e-6,
    angle: 1e-9,
    area: 1e-6,
};

fn ring(radius: f64, z: f64, from: f64, to: f64) -> Vec<Vec3> {
    (0..=16)
        .map(|i| from + (to - from) * f64::from(i) / 16.0)
        .map(|a| Vec3::new(radius * a.det_cos(), radius * a.det_sin(), z))
        .collect()
}

/// The part of a land or shoulder between two angles.
fn land(radius: f64, [lo, hi]: [f64; 2], outward: bool, [from, to]: [f64; 2]) -> Face {
    let shape = Shape::Cylinder {
        origin: Vec3::new(0.0, 0.0, 3.0),
        axis: Vec3::new(0.0, 0.0, -1.0),
        radius,
        outward,
    };
    Face {
        shape,
        area: radius * (to - from) * (hi - lo),
        rim: [ring(radius, lo, from, to), ring(radius, hi, from, to)].concat(),
    }
}

fn shoulder(z: f64, [inner, outer]: [f64; 2], up: bool, [from, to]: [f64; 2]) -> Face {
    let normal = Vec3::new(0.0, 0.0, if up { 1.0 } else { -1.0 });
    let mut rim = ring(outer, z, from, to);
    if inner > 0.0 {
        rim.extend(ring(inner, z, from, to));
    }
    Face {
        shape: Shape::Plane {
            point: Vec3::new(9.0, 1.0, z),
            normal,
        },
        area: 0.5 * (to - from) * (outer * outer - inner * inner),
        rim,
    }
}

const ROUND: [f64; 2] = [0.0, TAU];

fn shaft() -> Vec<Face> {
    vec![
        // The large land in halves, as a file splits it.
        land(6.0, [0.0, 10.0], true, [0.0, PI]),
        land(6.0, [0.0, 10.0], true, [PI, TAU]),
        land(4.0, [10.0, 18.0], true, ROUND),
        land(2.0, [0.0, 18.0], false, ROUND),
        shoulder(0.0, [2.0, 6.0], false, ROUND),
        shoulder(10.0, [4.0, 6.0], true, ROUND),
        shoulder(18.0, [2.0, 4.0], true, ROUND),
    ]
}

fn about(faces: &[Face]) -> HalfSection {
    let axes = suggest_axes(faces, &TOL);
    half_section(faces, axes[0].axis, &TOL).unwrap()
}

/// The outline from its lowest, innermost corner.
fn from_lowest(outline: &[Vec2]) -> Vec<[f64; 2]> {
    let mut p: Vec<[f64; 2]> = outline.iter().map(|p| [p.x, p.y]).collect();
    let at = (0..p.len())
        .min_by(|&a, &b| (p[a][1], p[a][0]).partial_cmp(&(p[b][1], p[b][0])).unwrap())
        .unwrap();
    p.rotate_left(at);
    p
}

fn near(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9)
}

#[test]
fn a_stepped_shaft_gives_back_the_section_it_was_turned_from() {
    let faces = shaft();
    let axes = suggest_axes(&faces, &TOL);
    assert_eq!(axes.len(), 1);
    assert_eq!(
        (axes[0].cylinders.clone(), axes[0].planes.clone()),
        (vec![0, 1, 2, 3], vec![4, 5, 6])
    );
    assert!((axes[0].share - 1.0).abs() < 1e-12 && axes[0].axis.direction.z == 1.0);
    let s = about(&faces);
    // Measured from the first cylinder's own origin, at z = 3.
    let want = [
        [2.0, -3.0],
        [6.0, -3.0],
        [6.0, 7.0],
        [4.0, 7.0],
        [4.0, 15.0],
        [2.0, 15.0],
    ];
    assert!(near(&from_lowest(&s.outline), &want), "{:?}", s.outline);
    assert!(s.unresolved.is_empty(), "{:?}", s.unresolved);
    assert_eq!((s.lands.len(), s.shoulders.len()), (3, 3));
    assert!((turned_volume(&s.outline) - 416.0 * PI).abs() < 1e-9);
}

#[test]
fn a_solid_shaft_closes_along_its_axis() {
    let faces = [
        land(5.0, [0.0, 7.0], true, ROUND),
        shoulder(0.0, [0.0, 5.0], false, ROUND),
        shoulder(7.0, [0.0, 5.0], true, ROUND),
    ];
    let s = about(&faces);
    assert!(
        near(
            &from_lowest(&s.outline),
            &[[0.0, -3.0], [5.0, -3.0], [5.0, 4.0], [0.0, 4.0]]
        ),
        "{:?}",
        s.outline
    );
    assert!((turned_volume(&s.outline) - 175.0 * PI).abs() < 1e-9);
}

/// Equal lands on both sides of a groove are two, and a blind bore ends on a disc.
#[test]
fn a_groove_and_a_blind_bore_are_followed() {
    let faces = [
        land(6.0, [0.0, 5.0], true, ROUND),
        land(4.0, [5.0, 8.0], true, ROUND),
        land(6.0, [8.0, 20.0], true, ROUND),
        land(2.0, [12.0, 20.0], false, ROUND),
        shoulder(0.0, [0.0, 6.0], false, ROUND),
        shoulder(5.0, [4.0, 6.0], true, ROUND),
        shoulder(8.0, [4.0, 6.0], false, ROUND),
        shoulder(12.0, [0.0, 2.0], true, ROUND),
        shoulder(20.0, [2.0, 6.0], true, ROUND),
    ];
    let s = about(&faces);
    assert_eq!((s.lands.len(), s.outline.len()), (4, 10));
    // π·36·(5 + 12) + π·16·3 − π·4·8
    assert!((turned_volume(&s.outline) - 628.0 * PI).abs() < 1e-9);
}

/// A keyway, a cross hole and a missing sector each leave a ring short of its area, and an off-axis
/// hole and a cone are named for what they are. None is passed over.
#[test]
fn what_the_section_does_not_explain_is_named() {
    let whys = |faces: &[Face]| about(faces).unresolved;
    let mut keyway = shaft();
    keyway[2].area -= 3.0;
    let covered = 1.0 - 3.0 / (TAU * 4.0 * 8.0);
    assert!(
        matches!(whys(&keyway).as_slice(), [(2, Why::Partial(c))] if (c - covered).abs() < 1e-12),
        "{:?}",
        whys(&keyway)
    );

    let mut sector = shaft();
    sector.remove(1);
    assert!(
        matches!(whys(&sector).as_slice(), [(0, Why::Partial(c))] if (c - 0.5).abs() < 1e-12),
        "{:?}",
        whys(&sector)
    );

    let mut hole = shaft();
    hole[5].area -= PI * 0.25;
    let mut wall = land(0.5, [0.0, 10.0], false, ROUND);
    wall.shape = Shape::Cylinder {
        origin: Vec3::new(5.0, 0.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        radius: 0.5,
        outward: false,
    };
    hole.extend([
        wall,
        Face {
            shape: Shape::Other,
            area: 1.0,
            rim: Vec::new(),
        },
    ]);
    assert!(
        matches!(
            whys(&hole).as_slice(),
            [(5, Why::Partial(_)), (7, Why::OffAxis), (8, Why::Kind)]
        ),
        "{:?}",
        whys(&hole)
    );
}

#[test]
fn an_outline_that_does_not_close_is_refused() {
    let mut open = shaft();
    open.remove(5);
    let axis = suggest_axes(&open, &TOL)[0].axis;
    assert_eq!(
        half_section(&open, axis, &TOL),
        Err(Unclosed {
            why: Refused::Open,
            unresolved: Vec::new()
        })
    );
    let elsewhere = Axis::new(Vec3::new(3.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
    let off = half_section(&shaft(), elsewhere, &TOL).unwrap_err();
    // Its cylinders are named even so.
    assert!(
        off.why == Refused::NoLand && off.unresolved.len() == 4,
        "{off:?}"
    );
    assert_eq!(
        Axis::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
        None
    );
}

/// Each edge of the outline is the land or shoulder it runs along, and the plane it is drawn in has
/// its lowest point at y = 0, the axis its y.
#[test]
fn the_outline_names_its_edges_and_its_plane() {
    let s = about(&shaft());
    for (k, e) in s.edges.iter().enumerate() {
        let (a, b) = (s.outline[k], s.outline[(k + 1) % s.outline.len()]);
        match e {
            Edge::Land(l) => assert!(a.x == s.lands[*l].radius && b.x == a.x, "{k}"),
            Edge::Shoulder(l) => assert!(a.y == s.shoulders[*l].at && b.y == a.y, "{k}"),
            Edge::Axis => panic!("the bore runs through"),
        }
    }
    let p = s.plane().unwrap();
    assert_eq!(
        (p.origin, p.x, p.y),
        (
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0)
        )
    );
}

/// 5 in place of 4 for the short land's radius moves that land and the two shoulders beside it.
#[test]
fn a_changed_land_is_found_on_both_sides() {
    let a = about(&shaft());
    assert_eq!(a.unmatched(&a, 1e-6), Vec::new());
    let mut other = shaft();
    other[2] = land(5.0, [10.0, 18.0], true, ROUND);
    other[5] = shoulder(10.0, [5.0, 6.0], true, ROUND);
    other[6] = shoulder(18.0, [2.0, 5.0], true, ROUND);
    let b = about(&other);
    assert!((turned_volume(&b.outline) - 488.0 * PI).abs() < 1e-9);
    let found = a.unmatched(&b, 1e-6);
    let count = |side| found.iter().filter(|f| f.0 == side).count();
    assert_eq!(
        (count(Only::First), count(Only::Second)),
        (3, 3),
        "{found:?}"
    );
}

/// From the axis and the lowest shoulder: ⌀12, 10, ⌀8, 18 and ⌀4, whatever is changed next.
#[test]
fn each_land_and_shoulder_has_a_dimension_of_its_own() {
    let s = about(&shaft());
    let mut found: Vec<(Size, f64)> = s
        .dimensions(1e-6)
        .iter()
        .map(|d| (d.size, d.measured))
        .collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    let want = [
        (Size::Diameter, 4.0),
        (Size::Diameter, 8.0),
        (Size::Position, 10.0),
        (Size::Diameter, 12.0),
        (Size::Length, 18.0),
    ];
    assert_eq!(found.len(), want.len());
    assert!(
        found
            .iter()
            .zip(want)
            .all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-12),
        "{found:?}"
    );
    assert!(near(
        &from_lowest(&s.drawn()),
        &[
            [2.0, 0.0],
            [6.0, 0.0],
            [6.0, 10.0],
            [4.0, 10.0],
            [4.0, 18.0],
            [2.0, 18.0]
        ]
    ));
}

#[test]
fn a_nominal_value_is_the_roundest_within_the_tolerance() {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
    assert!(
        near(nominal(7.998, 0.01), 8.0)
            && near(nominal(7.52, 0.03), 7.5)
            && near(nominal(3.301, 0.002), 3.3)
    );
    // Nothing round within the tolerance, or only zero: as measured.
    assert!(near(nominal(3.3037, 0.001), 3.3037) && near(nominal(0.004, 0.01), 0.004));
}

/// The shaft as a mesh of `n` flat sides.
fn mesh(n: u32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let outline = [
        [2.0, 0.0],
        [6.0, 0.0],
        [6.0, 10.0],
        [4.0, 10.0],
        [4.0, 18.0],
        [2.0, 18.0],
    ];
    let mut corners = Vec::new();
    for i in 0..n {
        let a = TAU * f64::from(i) / f64::from(n);
        corners.extend(outline.map(|[r, z]| Vec3::new(r * a.det_cos(), r * a.det_sin(), z)));
    }
    let mut triangles = Vec::new();
    for i in 0..n {
        for k in 0..6 {
            let at = |i: u32, k: u32| (i % n) * 6 + k % 6;
            triangles.extend([
                [at(i, k), at(i + 1, k), at(i + 1, k + 1)],
                [at(i, k), at(i + 1, k + 1), at(i, k + 1)],
            ]);
        }
    }
    (corners, triangles)
}

/// 24 sides stand 15° apart, their corners on the surface and their middles r(1 − cos 7.5°) inside.
#[test]
fn a_meshs_corners_and_cuts_show_how_well_it_holds_the_section() {
    let s = about(&shaft());
    let (corners, triangles) = mesh(24);
    for one in support(&s, &corners, 1e-6) {
        assert!(
            one.enough()
                && one.directions == 24
                && (one.gap - TAU / 24.0).abs() < 1e-9
                && one.most < 1e-9,
            "{one:?}"
        );
        assert!((one.sag(6.0) - 6.0 * (1.0 - (PI / 24.0).det_cos())).abs() < 1e-9);
    }
    // 24 cuts, the first at half a step, 7.5°: each runs through the middles of the sides, where the
    // ⌀12 land is the farthest off. Its corners stand 6 from the axis and 15° apart, so the middle
    // between two stands 6·cos 7.5° from it.
    let sag = 6.0 * (1.0 - (PI / 24.0).det_cos());
    assert!((sag - 0.051_330_831_757).abs() < 1e-9);
    let cuts = angular_cuts(
        &s,
        &Triangles {
            corners: corners.clone(),
            sides: triangles.clone(),
        },
        24,
    );
    assert_eq!(cuts.len(), 24);
    for c in &cuts {
        assert!(
            (c.off - sag).abs() < 1e-9 && (c.covered - 1.0).abs() < 0.02,
            "{c:?}"
        );
    }
    // A sixth of the round left out: a gap of 60° and more, and cuts that find nothing there.
    let some: Vec<[u32; 3]> = triangles
        .iter()
        .copied()
        .filter(|t| t.iter().all(|c| c / 6 >= 4))
        .collect();
    let left: Vec<Vec3> = corners.iter().copied().skip(4 * 6).collect();
    assert!(support(&s, &left, 1e-6).iter().all(|one| !one.enough()
        && one.directions == 20
        && (one.gap - 5.0 * TAU / 24.0).abs() < 1e-9));
    assert!(
        angular_cuts(
            &s,
            &Triangles {
                corners: corners.clone(),
                sides: some.clone()
            },
            12
        )
        .iter()
        .any(|c| c.off.is_infinite() && c.covered == 0.0)
    );
}

#[test]
fn picked_points_say_which_axis_is_meant() {
    let faces = shaft();
    let one = &suggest_axes(&faces, &TOL)[0];
    assert!(holds_points(
        &faces,
        one,
        &[Vec3::new(0.0, 4.0, 12.0), Vec3::new(5.0, 0.0, 10.0)],
        1e-6,
        0.0
    ));
    // Its faces run from one end of the shaft to the other.
    let ends = stretch(&faces, one).unwrap();
    assert!((ends[0].len() < 1e-9) && (ends[1] - Vec3::new(0.0, 0.0, 18.0)).len() < 1e-9);
    // On the middle of a mesh's facet, 24 round.
    assert!(holds_points(
        &faces,
        one,
        &[Vec3::new(0.0, 4.0 * (PI / 24.0).det_cos(), 12.0)],
        1e-6,
        0.035
    ));
    // Beyond the ⌀8 land's end, and off every surface.
    assert!(!holds_points(
        &faces,
        one,
        &[Vec3::new(0.0, 4.0, 5.0)],
        1e-6,
        0.0
    ));
    assert!(!holds_points(
        &faces,
        one,
        &[Vec3::new(3.0, 0.0, 14.0)],
        1e-6,
        0.0
    ));
    // In the plane of the shoulder at 10 mm, but past its outer round of ⌀12.
    assert!(!holds_points(
        &faces,
        one,
        &[Vec3::new(100.0, 0.0, 10.0)],
        1e-6,
        0.0
    ));
}

/// A disc with a hole beside the axis is still a disc: the hole's edge is not its inner one.
#[test]
fn a_hole_off_the_axis_does_not_open_a_disc() {
    let mut end = shoulder(7.0, [0.0, 5.0], true, ROUND);
    end.area -= PI;
    end.rim.extend(
        ring(1.0, 7.0, 0.0, TAU)
            .iter()
            .map(|p| Vec3::new(p.x + 3.0, p.y, p.z)),
    );
    let s = about(&[
        land(5.0, [0.0, 7.0], true, ROUND),
        shoulder(0.0, [0.0, 5.0], false, ROUND),
        end,
    ]);
    assert!(
        matches!(s.unresolved.as_slice(), [(2, Why::Partial(c))] if (c - 24.0 / 25.0).abs() < 1e-9),
        "{:?}",
        s.unresolved
    );
}

#[test]
fn a_cylinders_side_is_read_from_its_normal() {
    let side = |normal: Vec3| match Shape::cylinder(
        Vec3::new(1.0, 0.0, 9.0),
        Vec3::new(0.0, 0.0, 1.0),
        2.0,
        Vec3::new(3.0, 0.0, 0.0),
        normal,
    ) {
        Shape::Cylinder { outward, .. } => outward,
        _ => panic!("a cylinder"),
    };
    assert!(side(Vec3::new(1.0, 0.0, 0.0)) && !side(Vec3::new(-1.0, 0.0, 0.0)));
}

/// The ⌀8 land at ⌀10: only it has moved, though the shoulder beside it is narrower.
#[test]
fn only_the_land_with_another_radius_has_moved() {
    let about = Axis::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
    let turned = |r: f64| {
        let mut s = half_section(&shaft(), about, &TOL).unwrap();
        for l in s.lands.iter_mut().filter(|l| l.radius == 4.0) {
            l.radius = r;
        }
        for x in s.shoulders.iter_mut().flat_map(|s| &mut s.radii) {
            if *x == 4.0 {
                *x = r;
            }
        }
        s
    };
    let (before, after) = (turned(4.0), turned(5.0));
    let moved = before.moved(&after, 1e-6);
    let [Edge::Land(k)] = moved.as_slice() else {
        panic!("{moved:?}")
    };
    assert!((before.lands[*k].radius - 4.0).abs() < 1e-9);
    assert_eq!(before.moved(&before, 1e-6), []);
    for d in before.dimensions(1e-6) {
        let [a, b] = before.mark(&d);
        let whole = if d.size == Size::Diameter { 2.0 } else { 1.0 };
        assert!(((b - a).len() * whole - d.measured).abs() < 1e-9, "{d:?}");
    }
}

/// A coordinate that is no number refuses, wherever among the others it stands.
#[test]
fn a_rim_with_no_number_in_it_is_refused() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for at in 0..3 {
            let mut values = vec![0.0, 1.0];
            values.insert(at, bad);
            assert_eq!(reach(values.into_iter()), None, "{bad} at {at}");
        }
    }
    assert_eq!(reach([1.0, 0.0].into_iter()), Some([0.0, 1.0]));
    let whole = about(&shaft());
    for at in [0, shaft()[2].rim.len()] {
        let mut faces = shaft();
        faces[2]
            .rim
            .insert(at, Vec3::new(f64::NAN, f64::NAN, f64::NAN));
        match half_section(&faces, whole.axis, &TOL) {
            Ok(s) => assert!(s.unresolved.iter().any(|(f, _)| *f == 2), "{at}"),
            Err(open) => assert!(open.unresolved.iter().any(|(f, _)| *f == 2), "{at}"),
        }
    }
}
