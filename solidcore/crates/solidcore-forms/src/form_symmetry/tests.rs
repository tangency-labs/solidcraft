//! Expected positions are the cage before it was pulled apart, or written out by hand.
use super::*;
use crate::form_cage::{build, CageGeometry, Primitive};
use cad_geom::det;
use cad_geom::symmetry::{CircularAxis, MirrorPlane};
use cad_geom::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// A cage that owns its controls and faces.
#[derive(Clone, Default)]
struct Net {
    points: Vec<Vec3>,
    faces: Vec<Vec<usize>>,
}
impl Net {
    fn view(&self) -> Cage<'_> {
        Cage {
            points: &self.points,
            faces: &self.faces,
        }
    }
}

fn primitive(kind: Primitive, dimensions: [f64; 3], segments: [usize; 3], radii: [f64; 2]) -> Net {
    let CageGeometry { points, faces } = build(kind, dimensions, segments, radii, &[]).unwrap();
    let points = points.into_iter().map(|p| p.to_array().into()).collect();
    Net { points, faces }
}
fn block(dimensions: [f64; 3], segments: [usize; 3]) -> Net {
    primitive(Primitive::Box, dimensions, segments, [0.0; 2])
}
/// 48 controls: eight columns of six, 45 degrees apart, the first on +X.
fn tube() -> Net {
    primitive(Primitive::Tube, [40.0, 40.0, 30.0], [2, 2, 1], [20.0, 12.0])
}
/// Flat rings of eight controls at the given radii about Z, joined by quads.
fn rings(radii: &[f64]) -> Net {
    let mut net = Net::default();
    for (ring, &r) in radii.iter().enumerate() {
        for k in 0..8 {
            net.points
                .push(turned(45.0 * k as f64)(Vec3::new(r, 0.0, 0.0)));
            if ring > 0 {
                let (inner, outer, on) = (8 * (ring - 1), 8 * ring, (k + 1) % 8);
                net.faces
                    .push(vec![inner + k, outer + k, outer + on, inner + on]);
            }
        }
    }
    net
}
/// The cage once for each map, as separate pieces.
fn pieces(net: &Net, maps: &[&dyn Fn(Vec3) -> Vec3]) -> Net {
    let mut out = Net::default();
    for map in maps {
        let first = out.points.len();
        out.points.extend(net.points.iter().map(|&p| map(p)));
        out.faces.extend(
            net.faces
                .iter()
                .map(|face| face.iter().map(|v| v + first).collect()),
        );
    }
    out
}
fn turned(degrees: f64) -> impl Fn(Vec3) -> Vec3 {
    let (s, c) = det::sin_cos(degrees.to_radians());
    move |p| Vec3::new(p.x * c - p.y * s, p.x * s + p.y * c, p.z)
}
fn across_x(p: Vec3) -> Vec3 {
    Vec3::new(-p.x, p.y, p.z)
}
/// The partner of each control by brute force: the control nearest its image.
fn nearest(net: &Net, image: impl Fn(Vec3) -> Vec3) -> Vec<usize> {
    let points = &net.points;
    let near = |q: Vec3| {
        (0..points.len()).min_by(|&a, &b| points[a].dist(q).total_cmp(&points[b].dist(q)))
    };
    points.iter().map(|&p| near(image(p)).unwrap()).collect()
}
fn find(net: &Net, wanted: impl Fn(Vec3) -> bool) -> usize {
    net.points.iter().position(|&p| wanted(p)).unwrap()
}
fn plane(normal: Vec3, offset: f64) -> MirrorPlane {
    MirrorPlane::new(normal, offset).unwrap()
}
fn about_z(sectors: usize) -> CircularAxis {
    CircularAxis::new(Vec3::ZERO, Vec3::Z, sectors).unwrap()
}
fn assert_points(after: &[Vec3], expected: &Net) {
    assert_eq!(after.len(), expected.points.len());
    for (a, b) in after.iter().zip(&expected.points) {
        assert!(a.dist(*b) < 1e-12, "{a:?} {b:?}");
    }
}

/// One side pulled 25 mm out and 3 mm down, one seam control 0.4 mm off the plane.
#[test]
fn a_pulled_side_returns_to_the_kept_half() {
    let original = block([350.0, 80.0, 80.0], [6, 2, 2]);
    let mut net = original.clone();
    let mut pulled = 0;
    for p in net.points.iter_mut().filter(|p| p.y > 1.0) {
        *p += Vec3::new(0.0, 25.0, -3.0);
        pulled += 1;
    }
    let seam = find(&original, |p| p.y == 0.0 && p.x > 100.0);
    net.points[seam].y = 0.4;
    let made = mirrored(
        net.view(),
        plane(Vec3::Y * 2.0, 0.0),
        MirrorKeep::Negative,
        1e-6,
    )
    .unwrap();
    assert_points(&made.points, &original);
    assert_eq!(
        made.partners,
        nearest(&original, |p| Vec3::new(p.x, -p.y, p.z))
    );
    let fixed = original.points.iter().filter(|p| p.y == 0.0).count();
    let report = made.report;
    assert_eq!(
        (report.groups, report.fixed),
        ((original.points.len() - fixed) / 2, fixed)
    );
    assert_eq!(
        (report.moved, report.mismatched),
        (pulled + 1, 2 * pulled + 1)
    );
    // The pulled controls miss by the pull, 25 and 3 mm.
    assert!(
        (report.largest_move - 634.0_f64.sqrt()).abs() < 1e-12
            && (report.deviation - 634.0_f64.sqrt()).abs() < 1e-12
    );

    // The seam belongs to either kept side.
    for (keep, sign) in [(MirrorKeep::Negative, -1.0), (MirrorKeep::Positive, 1.0)] {
        let made = mirrored(original.view(), plane(Vec3::Y, 0.0), keep, 1e-6).unwrap();
        let kept: Vec<bool> = original.points.iter().map(|p| p.y * sign >= 0.0).collect();
        assert_eq!(made.kept, kept);
    }
}

/// Odd segment counts put no control on x = 0: the faces that cross it go onto themselves.
#[test]
fn a_plane_through_face_centres_pairs_across_the_faces() {
    for segments in [[1, 1, 1], [3, 2, 1]] {
        let original = block([6.0, 4.0, 2.0], segments);
        let mut net = original.clone();
        let pulled = find(&original, |p| p.x < 0.0);
        net.points[pulled] += Vec3::new(-0.5, 0.25, 0.0);
        let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Positive, 1e-6).unwrap();
        assert_eq!(made.partners, nearest(&original, across_x));
        assert_eq!(made.report.fixed, 0);
        assert_points(&made.points, &original);
    }
}

#[test]
fn a_tilted_plane_keeps_the_pairs_of_the_layout() {
    let net = block([4.0, 2.0, 2.0], [2, 1, 1]);
    let (sin, cos) = det::sin_cos(20.0_f64.to_radians());
    let (normal, offset) = (Vec3::new(cos, 0.0, sin), 0.1 * cos);
    let height = |p: Vec3| normal.dot(p) - offset;
    let made = mirrored(
        net.view(),
        plane(normal, offset),
        MirrorKeep::Positive,
        1e-6,
    )
    .unwrap();
    assert_eq!(made.partners, nearest(&net, across_x));
    assert_eq!(made.report.fixed, 4);
    for (v, &w) in made.partners.iter().enumerate() {
        let (p, q) = (made.points[v], made.points[w]);
        assert!((p - normal * (2.0 * height(p))).dist(q) < 1e-12);
        if height(net.points[v]) > height(net.points[w]) {
            assert_eq!(p, net.points[v]);
        }
    }
}

/// A corner 0.2 mm off: two controls miss for a tolerance of 0.15 mm, none for 0.3 mm.
#[test]
fn averaging_meets_halfway_and_the_tolerance_only_counts() {
    let mut net = block([4.0, 2.0, 2.0], [2, 1, 1]);
    let corner = find(&net, |p| p.x > 1.0 && p.y > 0.0 && p.z > 0.0);
    net.points[corner].x = 2.2;
    for (tolerance, counted) in [(0.15, (2, 0)), (0.3, (0, 0)), (0.01, (2, 2))] {
        let made = mirrored(
            net.view(),
            plane(Vec3::X, 0.0),
            MirrorKeep::Average,
            tolerance,
        )
        .unwrap();
        assert_eq!(
            (made.report.mismatched, made.report.moved),
            counted,
            "{tolerance}"
        );
        assert!(
            (made.report.deviation - 0.2).abs() < 1e-12
                && (made.report.largest_move - 0.1).abs() < 1e-12
        );
        let partner = made.partners[corner];
        assert!(made.points[corner].dist(Vec3::new(2.1, 1.0, 1.0)) < 1e-12);
        assert!(made.points[partner].dist(Vec3::new(-2.1, 1.0, 1.0)) < 1e-12);
    }
}

#[test]
fn cages_that_are_not_mirrored_are_refused() {
    let refused = |net: &Net, x: f64| {
        mirrored(net.view(), plane(Vec3::X, x), MirrorKeep::Positive, 1e-6).unwrap_err()
    };
    // A quad with a triangle on one edge and a quad on the next.
    let xy = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [2.0, 0.5],
        [1.0, 2.0],
        [0.0, 2.0],
    ];
    let uneven = Net {
        points: xy.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
        faces: vec![vec![0, 1, 2, 3], vec![2, 1, 4], vec![3, 2, 5, 6]],
    };
    assert_eq!(refused(&uneven, 0.5), Unsymmetric::NotMirrored);
    // A quad and a triangle in a row along x. The layout mirrors about y = 0 only, which leaves
    // every control on its side of x = 1.
    let xy = [[0.0, -1.0], [2.0, -1.0], [2.0, 1.0], [0.0, 1.0], [3.0, 0.0]];
    let row = Net {
        points: xy.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
        faces: vec![vec![0, 1, 2, 3], vec![2, 1, 4]],
    };
    assert_eq!(refused(&row, 1.0), Unsymmetric::NotMirrored);
    // Beside the cage, and touching its end faces.
    for x in [5.0, -5.0, 2.0, -2.0] {
        assert_eq!(
            refused(&block([4.0, 2.0, 2.0], [2, 1, 1]), x),
            Unsymmetric::PlaneMisses
        );
    }
}

/// Two controls of the ring at x = 1 drift to `x`: across the plane, level with their partners or
/// exactly onto it. The layout still knows their side, so either half returns.
#[test]
fn controls_drifted_across_or_onto_the_plane_return() {
    let original = block([6.0, 2.0, 2.0], [3, 1, 1]);
    for x in [-0.2, -1.0, 0.0, 1e-10] {
        let mut net = original.clone();
        let ring = net.points.iter_mut().filter(|p| (p.x - 1.0).abs() < 1e-9);
        ring.filter(|p| p.z > 0.0).for_each(|p| p.x = x);
        for keep in [MirrorKeep::Negative, MirrorKeep::Positive] {
            let made = mirrored(net.view(), plane(Vec3::X, 0.0), keep, 0.01).unwrap();
            assert_eq!(made.partners, nearest(&original, across_x));
            assert_eq!((made.report.mismatched, made.report.fixed), (4, 0));
            // The image of (x, ..) is at -x, its partner at -1.
            assert!((made.report.deviation - (1.0 - x)).abs() < 1e-12);
            assert_points(&made.points, &original);
        }
    }
}

/// A strayed control of the kept half is placed as most of its neighbours are, not as the one that
/// was pulled away.
#[test]
fn a_strayed_control_ignores_one_pulled_neighbour() {
    let mut expected = block([6.0, 4.0, 2.0], [3, 2, 1]);
    let pulled = find(&expected, |p| p.x > 2.0 && p.y == 0.0 && p.z > 0.0);
    let strayed = find(&expected, |p| {
        (p.x - 1.0).abs() < 1e-9 && p.y == 0.0 && p.z > 0.0
    });
    let partners = nearest(&expected, across_x);
    let mut net = expected.clone();
    net.points[pulled].z += 5.0;
    net.points[strayed].x = -0.5;
    expected.points[pulled].z += 5.0;
    expected.points[partners[pulled]].z += 5.0;
    let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Positive, 1e-6).unwrap();
    assert_points(&made.points, &expected);
}

/// Rings at x = -3, -1, 1 and 3. A plane between the two middle rings passes between the halves:
/// either one is kept, or both move to the plane. On a middle ring or beyond it the halves meet
/// beside the plane, so the layout is not mirrored about it. The tolerance changes nothing.
#[test]
fn a_plane_off_the_middle_must_pass_between_the_halves() {
    let net = block([6.0, 2.0, 2.0], [3, 1, 1]);
    let planes = [
        (0.6, true),
        (-0.9, true),
        (1.0, false),
        (-1.0, false),
        (1.4, false),
        (2.9, false),
    ];
    for (x, between) in planes {
        for tolerance in [0.0, 10.0] {
            let made = |keep| mirrored(net.view(), plane(Vec3::X, x), keep, tolerance);
            if !between {
                for keep in [
                    MirrorKeep::Negative,
                    MirrorKeep::Average,
                    MirrorKeep::Positive,
                ] {
                    assert_eq!(made(keep).unwrap_err(), Unsymmetric::NotMirrored, "{x}");
                }
                continue;
            }
            let check = |keep, image: &dyn Fn(f64) -> f64| {
                let points = made(keep).unwrap().points;
                for (p, q) in points.iter().zip(&net.points) {
                    assert!(p.dist(Vec3::new(image(q.x), q.y, q.z)) < 1e-12, "{x}");
                }
            };
            check(MirrorKeep::Negative, &|at| {
                if at < 0.0 {
                    at
                } else {
                    2.0 * x + at
                }
            });
            // Both halves move to the plane.
            check(MirrorKeep::Average, &|at| at + x);
            check(MirrorKeep::Positive, &|at| {
                if at > 0.0 {
                    at
                } else {
                    2.0 * x + at
                }
            });
        }
    }
}

/// A box of two segments with one end extruded by 8 mm has its rings at x = -20, 0, 20 and 28. Its
/// layout is mirrored between the rings at 0 and 20. About the ring at x = 0, the middle of the box
/// before, it is not, whichever side is kept; nor is the box extruded twice, whose middle ring is the
/// one at x = 20. A plane between the rings at 0 and 20 mirrors the kept half.
#[test]
fn a_box_with_an_extruded_end_is_not_mirrored_about_its_old_middle() {
    let bar = |rings: &[f64]| {
        let segments = rings.len() - 1;
        let mut net = block([segments as f64, 20.0, 20.0], [segments, 1, 1]);
        // The rings of the block are 1 mm apart.
        for p in &mut net.points {
            p.x = rings[(p.x + segments as f64 / 2.0).round() as usize];
        }
        net
    };
    let once = bar(&[-20.0, 0.0, 20.0, 28.0]);
    let twice = bar(&[-20.0, 0.0, 20.0, 28.0, 36.0]);
    for keep in [
        MirrorKeep::Positive,
        MirrorKeep::Negative,
        MirrorKeep::Average,
    ] {
        // A ring within 1e-10 mm of the plane lies on it.
        let on_a_ring = [0.0, 1e-10, 20.0, 20.0 - 1e-10].map(|x| (&once, x));
        for (net, x) in on_a_ring.into_iter().chain([(&twice, 0.0)]) {
            let made = mirrored(net.view(), plane(Vec3::X, x), keep, 1e-6);
            assert_eq!(made.unwrap_err(), Unsymmetric::NotMirrored, "{x}");
        }
    }
    // The rings at 20 and 28 stay, their images about x = 5 lie at -10 and -18.
    let made = mirrored(once.view(), plane(Vec3::X, 5.0), MirrorKeep::Positive, 1e-6).unwrap();
    for (p, q) in made.points.iter().zip(&once.points) {
        let x = [(-20.0, -18.0), (0.0, -10.0), (20.0, 20.0), (28.0, 28.0)]
            .into_iter()
            .find(|&(before, _)| before == q.x)
            .unwrap()
            .1;
        assert!(p.dist(Vec3::new(x, q.y, q.z)) < 1e-12);
    }
}

/// The far end of a bar pushed through to x = -2 turns its faces over, and a kept control 1.5 mm
/// across the plane strays. Only faces that also turned against their own former side count as folded,
/// so the kept half returns.
#[test]
fn a_folded_far_end_still_returns_to_the_kept_half() {
    let original = block([6.0, 2.0, 2.0], [3, 1, 1]);
    let mut net = original.clone();
    for p in net.points.iter_mut().filter(|p| p.x > 2.5) {
        p.x = -2.0;
    }
    let inner = find(&original, |p| p.x < -0.5 && p.x > -1.5);
    net.points[inner].x = 0.5;
    let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Negative, 1e-6).unwrap();
    assert_points(&made.points, &original);
}

/// Averaging, a control dragged 2.5 mm across the plane and past its partner. The partner, placed by its
/// own neighbours first, brings it back.
#[test]
fn a_control_dragged_past_its_partner_is_averaged_back() {
    let original = block([6.0, 2.0, 2.0], [3, 1, 1]);
    let mut net = original.clone();
    let dragged = find(&original, |p| p.x > 0.5 && p.x < 1.5);
    net.points[dragged].x -= 2.5;
    let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Average, 1e-6).unwrap();
    assert_points(&made.points, &original);
}

/// Rings at x = -10 and x = 14, both within the tolerance of the plane.
#[test]
fn a_tolerance_wider_than_the_cage_still_pairs() {
    let original = block([20.0, 2.0, 2.0], [1, 1, 1]);
    let mut net = original.clone();
    net.points
        .iter_mut()
        .filter(|p| p.x > 0.0)
        .for_each(|p| p.x = 14.0);
    let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Positive, 12.0).unwrap();
    assert_eq!(made.partners, nearest(&original, across_x));
    assert_eq!(made.report.mismatched, 0);
    assert!(made.points.iter().all(|p| p.x.abs() == 14.0));
}

/// Parts of small cages moved farther than the cage is large. Each case needs another part of the
/// search: to count the controls that miss before adding up by how much, more than one image, the
/// face nearest to the plane as a start besides the farthest one, the farthest one, starts with rare
/// corners, and images taken in the order of their place in the shell.
#[test]
fn parts_moved_far_away_keep_their_pairs() {
    let check = |original: Net, moves: &dyn Fn(Vec3) -> bool, by: Vec3| {
        let mut net = original.clone();
        for p in net.points.iter_mut().filter(|p| moves(**p)) {
            *p += by;
        }
        let found = partners(net.view(), &plane(Vec3::X, 0.0)).unwrap();
        assert_eq!(found, nearest(&original, across_x));
    };
    let sheet = |rows: usize| {
        let size = [2.0, rows as f64, 1.0];
        primitive(Primitive::Plane, size, [2, rows, 1], [0.0; 2])
    };
    let right = |p: Vec3| p.x > 0.5;
    let left_top = |p: Vec3| p.z > 0.5 && p.x < -0.5;
    let right_top = |p: Vec3| p.z > 1.5 && p.x > -0.5 && p.y < 0.5;
    check(sheet(2), &right, Vec3::Y * 4.0);
    check(block([4.0; 3], [2, 2, 2]), &left_top, Vec3::X * 30.0);
    check(block([4.0; 3], [2, 2, 2]), &right_top, Vec3::Z * 30.0);
    check(sheet(8), &right, Vec3::Y * -40.0);
    let ring = primitive(Primitive::Torus, [40.0, 40.0, 30.0], [1, 1, 1], [20.0, 7.0]);
    check(ring, &right, Vec3::Y * 4.0);
}

/// The right end of a bar turned by half a turn. Each corner then lies exactly at the mirror image of the
/// opposite one, but those pairs do not split the bar into two halves.
#[test]
fn a_twisted_bar_is_untwisted() {
    let original = block([20.0, 4.0, 2.0], [1, 1, 1]);
    let mut net = original.clone();
    for p in net.points.iter_mut().filter(|p| p.x > 0.0) {
        *p = Vec3::new(p.x, -p.y, -p.z);
    }
    let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Negative, 1e-6).unwrap();
    assert_eq!(made.partners, nearest(&original, across_x));
    assert_points(&made.points, &original);
}

/// Two wing halves 10 mm apart with nothing on the plane, one tip pulled.
#[test]
fn separate_halves_pair_with_each_other() {
    let wing = block([4.0, 2.0, 2.0], [2, 1, 1]);
    let original = pieces(&wing, &[&|p| p + Vec3::X * 5.0, &|p| p - Vec3::X * 5.0]);
    let mut net = original.clone();
    let tip = find(&original, |p| p.x < -6.0);
    net.points[tip] += Vec3::new(-3.0, 0.5, 0.0);
    let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Positive, 1e-6).unwrap();
    assert_eq!(made.partners, nearest(&original, across_x));
    assert_eq!(
        (made.report.groups, made.report.mismatched),
        (wing.points.len(), 2)
    );
    assert_points(&made.points, &original);
}

/// Two halves 0.6 mm apart, the right one moved by 0.1 mm, so that every control misses its partner, and
/// one corner of each 0.1 mm across the plane: each half still pairs with the other one, not with
/// itself.
#[test]
fn drifted_separate_halves_pair_with_each_other() {
    let wing = block([4.0, 2.0, 2.0], [2, 1, 1]);
    let original = pieces(&wing, &[&|p| p + Vec3::X * 2.3, &|p| p - Vec3::X * 2.3]);
    let mut net = original.clone();
    for p in net.points.iter_mut().filter(|p| p.x > 0.0) {
        p.y += 0.1;
    }
    let inner = |side: f64| {
        find(&original, |p| {
            p.x.abs() < 1.0 && p.x * side > 0.0 && p.y * side > 0.0
        })
    };
    net.points[inner(1.0)].x -= 0.4;
    net.points[inner(-1.0)].x += 0.4;
    let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Average, 1e-6).unwrap();
    assert_eq!(made.partners, nearest(&original, across_x));
}

/// A bar across the plane and two equal sheets beside it, every second sheet listing its corners the
/// other way round, as a mirror image does. With both sheets on one side of the plane the layout
/// still pairs them, but the plane does not pass between them: that pairing would carry one sheet
/// across instead of mirroring it. So it is for two rows of two sheets, one row on either side and
/// 10 mm along the plane from the other, where each sheet is nearest to the image of its neighbour.
/// With one sheet on either side they mirror each other.
#[test]
fn separate_pieces_on_one_side_of_the_plane_are_not_mirrored() {
    // Unit sheets parallel to the plane at `x`, from `y` on.
    let with_sheets = |mut net: Net, sheets: &[[f64; 2]]| {
        for (index, &[x, y]) in sheets.iter().enumerate() {
            let first = net.points.len();
            let mut corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
                .map(|[along, up]| Vec3::new(x, y + along, up));
            if index % 2 == 1 {
                corners.reverse();
            }
            net.points.extend(corners);
            net.faces.push((first..first + 4).collect());
        }
        net
    };
    let bar = || block([4.0, 2.0, 2.0], [2, 1, 1]);
    let keeps = [
        MirrorKeep::Positive,
        MirrorKeep::Negative,
        MirrorKeep::Average,
    ];
    let rows = [[1.0, 0.0], [2.0, 0.0], [-1.0, 10.0], [-2.0, 10.0]];
    let on_one_side = [
        with_sheets(bar(), &[[5.0, 3.0], [6.0, 3.0]]),
        with_sheets(bar(), &[[-5.0, 3.0], [-6.0, 3.0]]),
        with_sheets(Net::default(), &rows),
    ];
    for (net, keep) in on_one_side
        .iter()
        .flat_map(|net| keeps.map(|keep| (net, keep)))
    {
        let made = mirrored(net.view(), plane(Vec3::X, 0.0), keep, 1e-6);
        assert_eq!(made.unwrap_err(), Unsymmetric::NotMirrored, "{keep:?}");
    }
    // Sheets at x = 5 and x = -6: the kept one stays, or both meet 5.5 mm from the plane.
    let net = with_sheets(bar(), &[[5.0, 3.0], [-6.0, 3.0]]);
    for (keep, x) in keeps.into_iter().zip([5.0, 6.0, 5.5]) {
        let made = mirrored(net.view(), plane(Vec3::X, 0.0), keep, 1e-6).unwrap();
        assert_points(&made.points, &with_sheets(bar(), &[[x, 3.0], [-x, 3.0]]));
    }
}

/// Bars at x = -20 and 20 with two cubes between them, whose faces have the same corners as the ends
/// of the bars. The right bar is three times as long, and moved along the plane by up to 500 mm.
#[test]
fn a_changed_part_finds_its_counterpart_among_others() {
    let (bar, cube) = (
        block([4.0, 2.0, 2.0], [2, 1, 1]),
        block([2.0; 3], [1, 1, 1]),
    );
    let parts = |right: &dyn Fn(Vec3) -> Vec3| {
        let mut net = pieces(&bar, &[&|p| p - Vec3::X * 20.0, right]);
        let cubes = pieces(&cube, &[&|p| p, &|p| p + Vec3::Z * 4.0]);
        let first = net.points.len();
        net.points.extend(cubes.points);
        let faces = cubes.faces.into_iter();
        net.faces
            .extend(faces.map(|face| face.iter().map(|v| v + first).collect()));
        net
    };
    let original = parts(&|p| p + Vec3::X * 20.0);
    for away in [0.0, 10.0, 500.0] {
        let net = parts(&|p| Vec3::new(3.0 * p.x + 20.0, p.y + away, p.z));
        let made = mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::Negative, 1e-6).unwrap();
        assert_points(&made.points, &original);
    }
}

/// A plane tilted until it cuts through the corners of both halves. The corners of the kept half
/// beyond it would fold the faces beside them, wherever they go.
#[test]
fn a_plane_through_the_corners_of_both_halves_is_refused() {
    let net = block([8.0, 4.0, 2.0], [1, 4, 1]);
    let tilted = |x: f64| {
        mirrored(
            net.view(),
            plane(Vec3::new(x, 24.0, 0.0), 0.0),
            MirrorKeep::Positive,
            1e-6,
        )
    };
    assert_eq!(tilted(7.0).unwrap_err(), Unsymmetric::Across(2));
    assert_eq!(
        tilted(3.0).unwrap().partners,
        nearest(&net, |p| Vec3::new(p.x, -p.y, p.z))
    );
}

/// The column of six controls on +X pulled by (9, 3, 2), the one a quarter turn on kept.
#[test]
fn a_pulled_sector_returns_to_the_kept_one() {
    let original = tube();
    let mut net = original.clone();
    let pull = Vec3::new(9.0, 3.0, 2.0);
    net.points
        .iter_mut()
        .filter(|p| p.x > 1.0 && p.y.abs() < 1e-9)
        .for_each(|p| *p += pull);
    let quarter = find(&original, |p| p.y > 1.0 && p.x.abs() < 1e-9);
    let made = repeated(net.view(), about_z(8), CircularKeep::Sector(quarter), 1e-6).unwrap();
    assert_points(&made.points, &original);
    assert_eq!(made.points[quarter], original.points[quarter]);
    assert_eq!(made.partners, nearest(&original, turned(45.0)));
    // A pulled control misses its partner, and so does the control turned onto it.
    let report = made.report;
    assert_eq!(
        (report.groups, report.fixed, report.moved, report.mismatched),
        (6, 0, 6, 12)
    );
    assert!((report.largest_move - 94.0_f64.sqrt()).abs() < 1e-12);
    // Averaged, every sector takes an eighth of the pull, turned with it.
    let averaged = repeated(net.view(), about_z(8), CircularKeep::Average, 1e-6).unwrap();
    let first = find(&original, |p| p.x > 1.0 && p.y.abs() < 1e-9);
    assert!(averaged.points[first].dist(original.points[first] + pull / 8.0) < 1e-12);
}

#[test]
fn a_refused_number_of_sectors_names_the_ones_that_fit() {
    let refused =
        |net: &Net, axis| repeated(net.view(), axis, CircularKeep::Average, 1e-6).unwrap_err();
    // A tube's faces also repeat 12 and 24 times when a turn about the axis goes with one around the
    // tube's own section; that is no turn about the axis.
    for sectors in [3, 5, 6, 12, 16, 24] {
        assert_eq!(
            refused(&tube(), about_z(sectors)),
            Unsymmetric::NotRepeated {
                sectors,
                fits: Some(vec![2, 4, 8])
            }
        );
    }
    for sectors in [2, 4, 8] {
        let report = repeated(tube().view(), about_z(sectors), CircularKeep::Average, 1e-6)
            .unwrap()
            .report;
        assert_eq!(
            (report.groups, report.fixed, report.moved, report.mismatched),
            (48 / sectors, 0, 0, 0)
        );
    }
    // The square grids of the cylinder's caps repeat four times; their centres lie on the axis.
    let cylinder = primitive(Primitive::Cylinder, [40.0, 40.0, 30.0], [1, 2, 1], [0.0; 2]);
    // A centre dragged off the axis changes nothing, since it would be put back.
    let centre = find(&cylinder, |p| p.x == 0.0 && p.y == 0.0);
    let mut dragged = cylinder.clone();
    dragged.points[centre].x = 1.0;
    for net in [&cylinder, &dragged] {
        assert_eq!(
            refused(net, about_z(8)),
            Unsymmetric::NotRepeated {
                sectors: 8,
                fits: Some(vec![2, 4])
            }
        );
    }
    assert_eq!(
        repeated(cylinder.view(), about_z(4), CircularKeep::Average, 1e-6)
            .unwrap()
            .report
            .fixed,
        2
    );
    // A cube turns three times about its diagonal. That is no turn about Z, also when the top has
    // drifted by 0.1 mm.
    let mut cube = block([20.0; 3], [1, 1, 1]);
    for p in cube.points.iter_mut().filter(|p| p.z > 0.0) {
        p.x += 0.1;
    }
    assert_eq!(
        refused(&cube, about_z(3)),
        Unsymmetric::NotRepeated {
            sectors: 3,
            fits: Some(vec![2, 4])
        }
    );
    // Four turns of the ring's faces also lead around an axis across the ring, but not by quarters.
    let ring = primitive(Primitive::Torus, [1.0; 3], [1, 1, 1], [20.0, 7.0]);
    assert_eq!(
        refused(&ring, CircularAxis::new(Vec3::ZERO, Vec3::X, 4).unwrap()),
        Unsymmetric::NotRepeated {
            sectors: 4,
            fits: Some(vec![2])
        }
    );
    let beside = CircularAxis::new(Vec3::X * 100.0, Vec3::Z, 4).unwrap();
    assert_eq!(refused(&tube(), beside), Unsymmetric::AxisMisses);
}

/// One quad with its corners at (9, -5), (-12, 16), (-15, 8) and (-13, 4). Its layout repeats twice
/// and four times. Its opposite corners (-12, 16) and (-13, 4) do not lie opposite each other, so
/// it is refused for two sectors: by where the corners lie, which says nothing about four. With
/// four, the corners meet at the mean of the first, the second turned back a quarter to (16, 12),
/// the third turned back a half to (15, -8) and the fourth turned on a quarter to (-4, -13): (9, -3.5).
/// Three is refused by the layout, which rules out six, and names four as well.
#[test]
fn a_number_the_positions_refuse_does_not_rule_out_its_multiples() {
    let net = |corners: [(f64, f64); 4]| Net {
        points: corners.map(|(x, y)| Vec3::new(x, y, 0.0)).to_vec(),
        faces: vec![vec![0, 1, 2, 3]],
    };
    let quad = net([(9.0, -5.0), (-12.0, 16.0), (-15.0, 8.0), (-13.0, 4.0)]);
    let made = |sectors| repeated(quad.view(), about_z(sectors), CircularKeep::Average, 1e-6);
    for sectors in [2, 3] {
        let fits = Some(vec![4]);
        assert_eq!(
            made(sectors).unwrap_err(),
            Unsymmetric::NotRepeated { sectors, fits }
        );
    }
    let square = net([(9.0, -3.5), (3.5, 9.0), (-9.0, 3.5), (-3.5, -9.0)]);
    assert_points(&made(4).unwrap().points, &square);
}

/// Both poles of the sphere belong on the axis, so neither can name a sector.
#[test]
fn poles_go_onto_the_axis() {
    let mut net = primitive(Primitive::Sphere, [40.0; 3], [1, 1, 1], [0.0; 2]);
    let (north, south) = (0, net.points.len() - 1);
    assert_eq!(net.points[north], Vec3::Z * 20.0);
    net.points[north] += Vec3::new(300.0, -200.0, 5.0);
    let made = repeated(net.view(), about_z(4), CircularKeep::Average, 1e-6).unwrap();
    assert_eq!(made.points[north], Vec3::Z * 25.0);
    assert_eq!((made.report.fixed, made.report.mismatched), (2, 1));
    for (control, why) in [
        (north, Unsymmetric::NoSector),
        (south, Unsymmetric::NoSector),
        (south + 1, Unsymmetric::NoControl),
    ] {
        let keep = CircularKeep::Sector(control);
        assert_eq!(
            repeated(net.view(), about_z(4), keep, 1e-6).unwrap_err(),
            why
        );
    }
}

/// A hub ring of radius 0.5 whose controls drifted 0.3 mm sideways, one way and the other in turn:
/// none of them is about one sector on from the last, yet the layout repeats, and the drifts cancel.
#[test]
fn a_ring_drifted_near_the_axis_only_mismatches() {
    let original = rings(&[0.5, 10.0, 20.0]);
    let mut net = original.clone();
    for (k, p) in net.points.iter_mut().take(8).enumerate() {
        *p += Vec3::new(-p.y, p.x, 0.0) / 0.5 * if k % 2 == 0 { 0.3 } else { -0.3 };
    }
    let made = repeated(net.view(), about_z(8), CircularKeep::Average, 0.01).unwrap();
    assert_eq!(made.partners, nearest(&original, turned(45.0)));
    assert_eq!((made.report.fixed, made.report.mismatched), (0, 8));
    assert_points(&made.points, &original);
}

#[test]
fn a_ring_within_the_tolerance_of_the_axis_still_turns() {
    let net = rings(&[0.005, 10.0]);
    let made = repeated(net.view(), about_z(8), CircularKeep::Average, 0.01).unwrap();
    assert_eq!(made.partners, nearest(&net, turned(45.0)));
    assert_eq!((made.report.fixed, made.report.mismatched), (0, 0));
}

/// Four blades 10 mm out, a quarter turn apart, the tip of the second one pulled.
#[test]
fn separate_blades_turn_onto_each_other() {
    let blade = pieces(
        &block([8.0, 2.0, 1.0], [2, 1, 1]),
        &[&|p| p + Vec3::X * 10.0],
    );
    let original = pieces(
        &blade,
        &[&turned(0.0), &turned(90.0), &turned(180.0), &turned(270.0)],
    );
    let mut net = original.clone();
    let tip = find(&original, |p| p.y > 13.0);
    net.points[tip] += Vec3::new(0.5, 2.0, 0.0);
    let made = repeated(net.view(), about_z(4), CircularKeep::Sector(0), 1e-6).unwrap();
    assert_eq!(made.partners, nearest(&original, turned(90.0)));
    assert_eq!(
        (
            made.report.groups,
            made.report.fixed,
            made.report.mismatched
        ),
        (blade.points.len(), 0, 2)
    );
    assert_points(&made.points, &original);

    // Twice around, the edges do not lead from the kept blade to the two beside it. Of those the one
    // nearer by angle counts, at 90 degrees for a control at 4.
    let mut net = original.clone();
    let tip = find(&original, |p| p.y < -13.0);
    net.points[tip].y -= 2.0;
    let kept = CircularKeep::Sector(find(&original, |p| p.x > 13.0 && p.y > 0.0));
    let made = repeated(net.view(), about_z(2), kept, 1e-6).unwrap();
    assert_points(&made.points, &original);
}

/// The long edges run 157 degrees around the axis, from (10, 2) to (-10, 2), and nothing is folded.
#[test]
fn a_slender_bar_repeats_twice() {
    let bar = block([20.0, 4.0, 2.0], [1, 1, 1]);
    let made = repeated(bar.view(), about_z(2), CircularKeep::Average, 1e-6).unwrap();
    assert_eq!(made.partners, nearest(&bar, turned(180.0)));
    assert_points(&made.points, &bar);
}

/// A quarter around the control at 0 degrees ends at 45: the control there is kept, pulled out to 25
/// mm, and not the one at -45 degrees.
#[test]
fn the_kept_sector_reaches_half_a_sector_either_side() {
    let original = rings(&[10.0, 20.0]);
    let mut net = original.clone();
    net.points[9] = original.points[9] * 1.25;
    let made = repeated(net.view(), about_z(4), CircularKeep::Sector(8), 1e-6).unwrap();
    let mut expected = original;
    for k in [9, 11, 13, 15] {
        expected.points[k] = expected.points[k] * 1.25;
    }
    assert_points(&made.points, &expected);
}

/// Flat rings of radius 10 and 20, repeated about x = 12. The column at -X lies 22 and 32 mm from
/// that axis and repeats, although the whole inner ring lies on that side of the axis, its
/// control at +X at the very same angle. At +X the outer control lies 8 mm from the axis on one side
/// and its neighbour 2 mm on the other, so the turned edges would cross on the axis.
#[test]
fn an_axis_off_the_middle_keeps_a_sector_or_refuses() {
    let net = rings(&[10.0, 20.0]);
    let axis = CircularAxis::new(Vec3::X * 12.0, Vec3::Z, 8).unwrap();
    let made = |keep| repeated(net.view(), axis, keep, 1e-6);
    let mut expected = rings(&[22.0, 32.0]);
    for p in &mut expected.points {
        *p += Vec3::X * 12.0;
    }
    assert_points(&made(CircularKeep::Sector(12)).unwrap().points, &expected);
    assert_eq!(
        made(CircularKeep::Sector(8)).unwrap_err(),
        Unsymmetric::Folded
    );
    // Averaged, the rings move to the axis.
    let mut expected = net.clone();
    for p in &mut expected.points {
        *p += Vec3::X * 12.0;
    }
    assert_points(&made(CircularKeep::Average).unwrap().points, &expected);
}

/// The outer control at 90 degrees drifted to the angle of the one at 0: whichever of the two names
/// the sector stays.
#[test]
fn the_named_control_stays() {
    let mut net = rings(&[10.0, 20.0]);
    net.points[10] = Vec3::new(26.0, 1e-11, 0.0);
    for (control, radius) in [(8, 20.0), (10, 26.0)] {
        let made = repeated(net.view(), about_z(4), CircularKeep::Sector(control), 1e-6).unwrap();
        assert_eq!(made.points[control], net.points[control]);
        assert!(made.kept[control] && !made.kept[18 - control]);
        for (k, copy) in [(0, 8), (90, 10), (180, 12), (270, 14)] {
            let place = turned(f64::from(k))(Vec3::X * radius);
            // The copy at 90 degrees drifted to 0 and turns on from there.
            let from = if control == 10 { -90.0 } else { 0.0 };
            assert!(made.points[copy].dist(turned(from)(place)) < 1e-9);
        }
    }
}

/// A hub control dragged exactly onto the axis: the other sectors put it back.
#[test]
fn a_control_dragged_onto_the_axis_returns() {
    let original = rings(&[10.0, 20.0]);
    let mut net = original.clone();
    net.points[0] = Vec3::ZERO;
    for control in [8, 9, 12] {
        let made = repeated(net.view(), about_z(8), CircularKeep::Sector(control), 1e-6).unwrap();
        assert_eq!(made.report.fixed, 0);
        assert_points(&made.points, &original);
    }
    // On the axis it has no angle, so it cannot name a sector itself.
    assert_eq!(
        repeated(net.view(), about_z(8), CircularKeep::Sector(0), 1e-6).unwrap_err(),
        Unsymmetric::NoSector
    );
}

/// A box of four columns of five controls. The top one of the column at (10, 10) is dragged across
/// the top face, past the corner opposite, to (-15, -15): the top now faces down. Its corners are the
/// four copies of one control, so it is a square around the axis again wherever that control is kept.
/// The sector of a control in another column gives the box back. Averaged, the dragged control
/// counts a quarter: (3 * 10 - 15) / 4 = 3.75.
#[test]
fn a_face_around_the_axis_that_was_turned_over_is_put_back() {
    let original = block([20.0; 3], [1, 1, 4]);
    let dragged = find(&original, |p| p == Vec3::new(10.0, 10.0, 10.0));
    let mut net = original.clone();
    net.points[dragged] = Vec3::new(-15.0, -15.0, 10.0);
    let made = |keep| repeated(net.view(), about_z(4), keep, 1e-6);
    for kept in 0..original.points.len() {
        let p = original.points[kept];
        if p.x < 0.0 || p.y < 0.0 {
            let made = made(CircularKeep::Sector(kept)).unwrap();
            assert_points(&made.points, &original);
            assert_eq!((made.report.moved, made.report.mismatched), (1, 2));
        } else {
            // The sector of a control in the dragged one's column reaches it along their edge,
            // which runs from (10, 10) to (-15, -15), across the axis.
            let refused = made(CircularKeep::Sector(kept)).unwrap_err();
            assert_eq!(refused, Unsymmetric::Folded);
        }
    }
    let mut expected = original.clone();
    for p in expected.points.iter_mut().filter(|p| p.z == 10.0) {
        *p = Vec3::new(p.x * 0.375, p.y * 0.375, 10.0);
    }
    assert_points(&made(CircularKeep::Average).unwrap().points, &expected);
}

/// A cube, twice about X. Its end face at x = 10 lies around the axis: (10, 10), (-10, 10) and their
/// copies (-10, -10), (10, -10) in y and z. The control at (-10, 10) is dragged past its neighbour to
/// (12, 10). With its sector kept, its copy lands at (-12, -10) and the end face runs (10, 10),
/// (12, 10), (-10, -10), (-12, -10): the other way around, though no control was placed by its
/// neighbours and with two sectors no edge counts as across the axis.
#[test]
fn a_sector_dragged_over_its_neighbour_is_refused() {
    let mut net = block([20.0; 3], [1, 1, 1]);
    let dragged = find(&net, |p| p == Vec3::new(10.0, -10.0, 10.0));
    net.points[dragged] = Vec3::new(10.0, 12.0, 10.0);
    let axis = CircularAxis::new(Vec3::ZERO, Vec3::X, 2).unwrap();
    let made = repeated(net.view(), axis, CircularKeep::Sector(dragged), 1e-6);
    assert_eq!(made.unwrap_err(), Unsymmetric::Folded);
}

/// Two separate square sheets of 8 mm around (1, 0, 0) and (-1, 0, 0.1): the axis passes through
/// both. Each is the other's half-turn copy, so the copy of the kept one would lie in its plane and
/// cover it from x = -3 to 3. Around (5, 0, 0) and (-5, 0, 0.1) the axis passes between them and the
/// second becomes the copy of the first, at z = 0: its corner at (1, -4) goes to (-1, 4). The top of
/// a cube lies around the axis too, but it is its own copy; that of a block of two segments is two
/// faces that meet along an edge through the axis, which passes through neither.
#[test]
fn a_sheet_the_axis_passes_through_is_not_copied_onto_itself() {
    let sheets = |x: f64, z: f64| {
        let corners = [(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)];
        let square = |x: f64, z: f64| corners.map(|(dx, dy)| Vec3::new(x + dx, dy, z));
        Net {
            points: [square(x, 0.0), square(-x, z)].concat(),
            faces: vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]],
        }
    };
    for keep in [
        CircularKeep::Sector(0),
        CircularKeep::Sector(4),
        CircularKeep::Average,
    ] {
        let made = repeated(sheets(1.0, 0.1).view(), about_z(2), keep, 1e-6);
        assert_eq!(made.unwrap_err(), Unsymmetric::Folded);
    }
    let made = repeated(
        sheets(5.0, 0.1).view(),
        about_z(2),
        CircularKeep::Sector(0),
        1e-6,
    )
    .unwrap();
    assert_eq!(made.partners, [6, 7, 4, 5, 2, 3, 0, 1]);
    assert_points(&made.points, &sheets(5.0, 0.0));
    for segments in [[1, 1, 1], [2, 1, 1]] {
        let net = block([20.0; 3], segments);
        let made = repeated(net.view(), about_z(2), CircularKeep::Average, 1e-6).unwrap();
        assert_points(&made.points, &net);
    }
}

/// Faces are not tested against each other. Four separate sheets around the axis, at 0, 90, 180
/// and 270 degrees, each from 2 to 4 mm out and 60 degrees wide: with s = sqrt(3) the first has
/// its inner corners at (s, -1) and (s, 1) and its outer ones at (2 s, -2) and (2 s, 2). Its outer
/// corners are dragged to (2, -2 s) and (2, 2 s), 120 degrees apart, and its sector is kept. No
/// face is turned over, no edge runs across the axis (the widest turns 120 degrees around it) and
/// the axis passes through no face, so the other three become its quarter turns, and each lies
/// in the next for 30 degrees: (1.9, 1.9, 0) is in the kept sheet, which reaches y = 2.5 there,
/// and in its copy, which share no control. This pins that the result is made; a check of faces
/// against each other would refuse it.
#[test]
fn copies_that_overlap_away_from_the_axis_are_made() {
    let s = 3.0_f64.sqrt();
    let given = [(s, -1.0), (2.0 * s, -2.0), (2.0 * s, 2.0), (s, 1.0)];
    let dragged = [(s, -1.0), (2.0, -2.0 * s), (2.0, 2.0 * s), (s, 1.0)];
    // Quarter turns about Z.
    let turned = |k: usize, (x, y): (f64, f64)| match k {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    };
    let sheets = |first: [(f64, f64); 4], others: [(f64, f64); 4]| Net {
        points: (0..4)
            .flat_map(|k| if k == 0 { first } else { others }.map(|at| turned(k, at)))
            .map(|(x, y)| Vec3::new(x, y, 0.0))
            .collect(),
        faces: (0..4).map(|k| (4 * k..4 * k + 4).collect()).collect(),
    };
    let cage = sheets(dragged, given);
    assert!(cage.points[4].dist(Vec3::new(1.0, s, 0.0)) < 1e-15);
    assert!(cage.points[5].dist(Vec3::new(2.0, 2.0 * s, 0.0)) < 1e-15);
    let made = repeated(cage.view(), about_z(4), CircularKeep::Sector(0), 1e-6).unwrap();
    assert_eq!(
        made.partners,
        [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3]
    );
    assert_points(&made.points, &sheets(dragged, dragged));
    assert!(made.points[5].dist(Vec3::new(2.0 * s, 2.0, 0.0)) < 1e-12);
    // On the same side of all four edges of a sheet, which are in order around it.
    let covers = |sheet: usize, x: f64, y: f64| {
        let of = &made.points[4 * sheet..4 * sheet + 4];
        (0..4).all(|i| {
            let (a, b) = (of[i], of[(i + 1) % 4]);
            (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x) > 0.0
        })
    };
    assert!(covers(0, 1.9, 1.9) && covers(1, 1.9, 1.9));
    assert!(covers(0, 1.9, 2.5) && !covers(0, 1.9, 2.6) && !covers(0, 1.7, 0.0));
    assert!(!covers(2, 1.9, 1.9) && !covers(3, 1.9, 1.9));
    assert!((0..4).all(|sheet| !covers(sheet, 0.0, 0.0)));
}

/// Copies that would end on the axis are refused as that, not as a fold. A closed cage of six
/// faces between two poles on the axis, at z = 5 and -5: each face runs from the top pole down one
/// of six controls around the axis to the bottom pole and up the next, so those six have only the
/// poles for neighbours. Four of them lie at (17, 10, 0), (-17, 10, 0) and half a turn from each.
/// The other two should lie half a turn apart too, but one was dragged from (-5, 0, 0) to
/// (5, 0, 1), beside its partner at (5, 0, 0): turned back by half a turn it lies at (-5, 0, 1),
/// and the average of the two is (0, 0, 0.5), on the axis. The poles belong on the axis and say
/// nothing of where the pair belongs. Left at (-5, 0, 0) the cage is made as it is.
#[test]
fn copies_that_would_end_on_the_axis_with_no_neighbour_to_place_them_are_refused_as_that() {
    let melon = |dragged: Vec3| Net {
        points: vec![
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(0.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::new(17.0, 10.0, 0.0),
            Vec3::new(-17.0, 10.0, 0.0),
            dragged,
            Vec3::new(-17.0, -10.0, 0.0),
            Vec3::new(17.0, -10.0, 0.0),
        ],
        faces: (0..6).map(|k| vec![0, 2 + k, 1, 2 + (k + 1) % 6]).collect(),
    };
    let cancelling = melon(Vec3::new(5.0, 0.0, 1.0));
    let made = repeated(cancelling.view(), about_z(2), CircularKeep::Average, 1e-6);
    assert_eq!(made.unwrap_err(), Unsymmetric::OnAxis(1));
    let whole = melon(Vec3::new(-5.0, 0.0, 0.0));
    let made = repeated(whole.view(), about_z(2), CircularKeep::Average, 1e-6).unwrap();
    assert_eq!(made.partners, [0, 1, 5, 6, 7, 2, 3, 4]);
    assert_points(&made.points, &whole);
}

/// A control the cage does not have is refused before the layout is searched: a cube does not
/// repeat three times about Z.
#[test]
fn a_missing_control_is_refused_whatever_the_layout() {
    let cube = block([20.0; 3], [1, 1, 1]);
    for sectors in [3, 4] {
        let keep = CircularKeep::Sector(cube.points.len());
        assert_eq!(
            repeated(cube.view(), about_z(sectors), keep, 1e-6).unwrap_err(),
            Unsymmetric::NoControl
        );
    }
}

/// The other numbers that fit only word the refusal, so a large cage is refused without them: a
/// tube of 2176 controls in 64 columns repeats 2, 4, 8, 16, 32 and 64 times, and finding that takes
/// longer than the refusal is worth. For a torus of 256 controls in 16 columns they are named.
#[test]
fn a_large_cage_is_refused_without_the_numbers_that_fit() {
    let refused = |kind, segments, radii| {
        let net = primitive(kind, [40.0, 40.0, 30.0], segments, radii);
        let made = repeated(net.view(), about_z(3), CircularKeep::Average, 1e-6);
        (net.points.len(), made.unwrap_err())
    };
    let (sectors, fits) = (3, None);
    assert_eq!(
        refused(Primitive::Tube, [16, 16, 16], [20.0, 12.0]),
        (2176, Unsymmetric::NotRepeated { sectors, fits })
    );
    let fits = Some(vec![2, 4, 8, 16]);
    assert_eq!(
        refused(Primitive::Torus, [4, 4, 1], [20.0, 7.0]),
        (256, Unsymmetric::NotRepeated { sectors, fits })
    );
}

/// The faces of `net` that `wanted` takes by their middle, with the controls they use.
fn part(net: &Net, wanted: impl Fn(Vec3) -> bool) -> Net {
    let middle = |face: &&Vec<usize>| {
        let sum = face.iter().fold(Vec3::ZERO, |sum, &v| sum + net.points[v]);
        wanted(sum / face.len() as f64)
    };
    let faces: Vec<Vec<usize>> = net.faces.iter().filter(middle).cloned().collect();
    let mut used: Vec<usize> = faces.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    let place = |v: &usize| used.binary_search(v).unwrap();
    Net {
        points: used.iter().map(|&v| net.points[v]).collect(),
        faces: faces
            .iter()
            .map(|face| face.iter().map(place).collect())
            .collect(),
    }
}
/// A flat sheet of two faces side by side: x = 0, 10 and 20, y = 0 and 10.
fn sheet() -> Net {
    let row = |y: f64| [0.0, 10.0, 20.0].map(|x| Vec3::new(x, y, 0.0));
    Net {
        points: [row(0.0), row(10.0)].concat(),
        faces: vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]],
    }
}
/// Half a flat ring about Z between the radii 5 and 10: two faces of a quarter each.
fn half_ring() -> Net {
    let ray = |x: f64, y: f64| [5.0, 10.0].map(|r| Vec3::new(r * x, r * y, 0.0));
    Net {
        points: [ray(1.0, 0.0), ray(0.0, 1.0), ray(-1.0, 0.0)].concat(),
        faces: vec![vec![0, 1, 3, 2], vec![2, 3, 5, 4]],
    }
}

/// The rim is 0.008 mm off the plane at one end and goes onto it. The two controls there are
/// shared, the other four get a mirror image, in their order.
#[test]
fn a_half_gets_its_mirror_image_and_joins_it_along_the_plane() {
    let mut net = sheet();
    net.points[0].x = 0.008;
    let all = |net: &Net| mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::All, 0.01);
    let made = all(&net).unwrap();
    let mut expected = sheet();
    let added = [[-10.0, 0.0], [-20.0, 0.0], [-10.0, 10.0], [-20.0, 10.0]];
    expected
        .points
        .extend(added.map(|[x, y]| Vec3::new(x, y, 0.0)));
    assert_points(&made.points, &expected);
    let faces = [[0, 1, 4, 3], [1, 2, 5, 4], [0, 3, 8, 6], [6, 8, 9, 7]];
    assert_eq!(made.faces, faces.map(|face| face.to_vec()));
    assert_eq!(made.partners, [0, 6, 7, 3, 8, 9, 1, 2, 4, 5]);
    assert_eq!(made.kept, [[true; 6].as_slice(), &[false; 4]].concat());
    let report = made.report;
    assert_eq!((report.groups, report.fixed, report.joined), (4, 2, 1));
    assert_eq!(report.rim, 6);
    assert_eq!((report.moved, report.mismatched), (0, 0));
    assert_eq!((report.largest_move, report.deviation), (0.008, 0.0));
    // 0.02 mm off, that end no longer meets its image, and the other end alone joins no edge.
    net.points[0].x = 0.02;
    assert_eq!(all(&net).unwrap_err(), Unsymmetric::OffRim(vec![3]));
    // Beside the plane, both stay parts of their own.
    net.points.iter_mut().for_each(|p| p.x += 5.0);
    let made = all(&net).unwrap();
    assert_eq!((made.points.len(), made.faces.len()), (12, 4));
    assert_eq!((made.report.joined, made.report.fixed), (0, 0));
    assert_eq!(made.partners, [6, 7, 8, 9, 10, 11, 0, 1, 2, 3, 4, 5]);
}

/// A quarter of a flat square about its corner on the axis, its two rims 10 and 10.006 mm long:
/// both end at 10.003 mm. Four quarters share the control on the axis and one along each rim.
#[test]
fn a_sector_is_repeated_and_joined_at_every_seam() {
    let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.006]];
    let mut net = Net {
        points: square.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
        faces: vec![vec![0, 1, 2, 3]],
    };
    let all = |net: &Net, n| repeated(net.view(), about_z(n), CircularKeep::All, 0.01);
    let made = all(&net, 4).unwrap();
    let r = 10.003;
    let places = [
        [0.0, 0.0],
        [r, 0.0],
        [10.0, 10.0],
        [0.0, r],
        [-10.0, 10.0],
        [-r, 0.0],
        [-10.0, -10.0],
        [0.0, -r],
        [10.0, -10.0],
    ];
    let expected = Net {
        points: places.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
        faces: Vec::new(),
    };
    assert_points(&made.points, &expected);
    let faces = [[0, 1, 2, 3], [0, 3, 4, 5], [0, 5, 6, 7], [0, 7, 8, 1]];
    assert_eq!(made.faces, faces.map(|face| face.to_vec()));
    assert_eq!(made.partners, [0, 3, 4, 5, 6, 7, 8, 1, 2]);
    let report = made.report;
    assert_eq!((report.groups, report.fixed, report.joined), (2, 1, 2));
    assert_eq!(report.rim, 4);
    // Rims that differ by more meet on the axis alone, and so they do at another count.
    assert_eq!(all(&net, 3).unwrap_err(), Unsymmetric::OffRim(vec![0]));
    net.points[3].y = 10.02;
    assert_eq!(all(&net, 4).unwrap_err(), Unsymmetric::OffRim(vec![0]));
    // Away from the axis nothing meets: three parts.
    net.points.iter_mut().for_each(|p| p.x += 30.0);
    let made = all(&net, 3).unwrap();
    assert_eq!((made.points.len(), made.faces.len()), (12, 3));
    assert_eq!((made.report.joined, made.report.fixed), (0, 0));
}

/// Half a turn carries either rim of half a ring onto the other. A quarter turn carries the first
/// rim into the middle and the middle onto the last rim.
#[test]
fn half_a_ring_joins_at_both_ends_and_is_no_quarter() {
    let net = half_ring();
    let all = |n| repeated(net.view(), about_z(n), CircularKeep::All, 0.01);
    let made = all(2).unwrap();
    let mut expected = half_ring();
    expected.points.extend([Vec3::Y * -5.0, Vec3::Y * -10.0]);
    assert_points(&made.points, &expected);
    let faces = [[0, 1, 3, 2], [2, 3, 5, 4], [4, 5, 7, 6], [6, 7, 1, 0]];
    assert_eq!(made.faces, faces.map(|face| face.to_vec()));
    assert_eq!(made.partners, [4, 5, 6, 7, 0, 1, 2, 3]);
    assert_eq!((made.report.groups, made.report.joined), (4, 2));
    assert!(matches!(all(4).unwrap_err(), Unsymmetric::OffRim(_)));
}

/// A block and a tube, each cut down to one half or one sector and made whole again: all edges
/// have two faces, and every control is where it was.
#[test]
fn a_cut_block_and_a_cut_tube_become_whole_again() {
    let whole = |made: Symmetric, original: &Net| {
        let net = Net {
            points: made.points,
            faces: made.faces,
        };
        assert_eq!(net.points.len(), original.points.len());
        for p in &original.points {
            assert!(net.points.iter().any(|q| p.dist(*q) < 1e-12), "{p:?}");
        }
        let mut edges = std::collections::BTreeSet::new();
        for face in &net.faces {
            for (k, &v) in face.iter().enumerate() {
                assert!(edges.insert((v, face[(k + 1) % face.len()])));
            }
        }
        assert!(edges.iter().all(|&(a, b)| edges.contains(&(b, a))));
        assert_eq!(net.faces.len(), original.faces.len());
        (made.partners, net)
    };
    let original = block([40.0, 20.0, 20.0], [4, 2, 2]);
    let half = part(&original, |p| p.x > 0.0);
    let made = mirrored(half.view(), plane(-Vec3::X, 0.0), MirrorKeep::All, 1e-6).unwrap();
    // The rim is eight edges round the plane.
    assert_eq!((made.report.joined, made.report.fixed), (8, 8));
    let (partners, net) = whole(made, &original);
    assert_eq!(partners, nearest(&net, across_x));
    let original = tube();
    for sectors in [2_usize, 4, 8] {
        let turn = 360.0 / sectors as f64;
        let angle = |p: Vec3| det::atan2(p.y, p.x).to_degrees().rem_euclid(360.0);
        let sector = part(&original, |p| angle(p) < turn);
        let keep = CircularKeep::All;
        let made = repeated(sector.view(), about_z(sectors), keep, 1e-6).unwrap();
        // Two rims of six edges: two layers outside and inside, one edge across each end.
        assert_eq!(made.report.joined, 12, "{sectors}");
        let (partners, net) = whole(made, &original);
        assert_eq!(partners, nearest(&net, turned(turn)), "{sectors}");
    }
}

#[test]
fn copies_that_meet_the_cage_off_its_open_rim_are_refused() {
    let all = |net: &Net| mirrored(net.view(), plane(Vec3::X, 0.0), MirrorKeep::All, 0.01);
    // Two controls on either side of the plane, then one on the left.
    let mut net = sheet();
    net.points.iter_mut().for_each(|p| p.x -= 10.0);
    let left = |net: &Net| {
        (0..6)
            .filter(|&v| net.points[v].x < 0.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(left(&net), [0, 3]);
    assert_eq!(all(&net).unwrap_err(), Unsymmetric::BothSides(vec![0, 3]));
    net.points[0].x = 1.0;
    assert_eq!(all(&net).unwrap_err(), Unsymmetric::BothSides(vec![3]));
    net.points.iter_mut().for_each(|p| p.x = -p.x);
    assert_eq!(all(&net).unwrap_err(), Unsymmetric::BothSides(vec![3]));
    // A closed block standing on the plane: the four corners there.
    let mut net = block([20.0; 3], [1; 3]);
    net.points.iter_mut().for_each(|p| p.x += 10.0);
    let base = (0..8).filter(|&v| net.points[v].x == 0.0).collect();
    assert_eq!(all(&net).unwrap_err(), Unsymmetric::OffRim(base));
    // A sheet in the plane, and one that touches it at a corner only.
    let mut net = sheet();
    net.points
        .iter_mut()
        .for_each(|p| *p = Vec3::new(0.0, p.y, p.x));
    let flat = Unsymmetric::OffRim((0..6).collect());
    assert_eq!(all(&net).unwrap_err(), flat);
    let mut net = sheet();
    net.points.iter_mut().for_each(|p| p.x += p.y);
    assert_eq!(all(&net).unwrap_err(), Unsymmetric::OffRim(vec![0]));
    // Both faces touch the plane along an edge of the rim, and so does the edge between them.
    let mut net = sheet();
    for (v, p) in net.points.iter_mut().enumerate() {
        *p = Vec3::new(if v == 0 || v == 5 { 10.0 } else { 0.0 }, p.x, p.y);
    }
    assert_eq!(all(&net).unwrap_err(), Unsymmetric::OffRim(vec![1, 4]));
    // Within 1 mm of the axis is on it: a control 1.1 mm off may not be carried onto one there.
    let near = [[0.0, 0.9], [1.1, 0.0], [10.0, 0.0], [0.0, 10.0]];
    let net = Net {
        points: near.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
        faces: vec![vec![0, 1, 2, 3]],
    };
    let wide = repeated(net.view(), about_z(4), CircularKeep::All, 1.0).unwrap_err();
    assert_eq!(wide, Unsymmetric::OffRim(vec![1]));
    // Turned half way round the axis, a flat face through it lies on itself, turned over, and each
    // of two faces beside it on the other one.
    let upright = |sides: &[[f64; 2]]| Net {
        points: sides
            .iter()
            .flat_map(|&[a, b]| [[a, 0.0], [b, 0.0], [b, 9.0], [a, 9.0]])
            .map(|[x, z]| Vec3::new(x, 0.0, z))
            .collect(),
        faces: (0..sides.len())
            .map(|k| (4 * k..4 * k + 4).collect())
            .collect(),
    };
    for net in [
        upright(&[[-5.0, 5.0]]),
        upright(&[[2.0, 5.0], [-5.0, -2.0]]),
    ] {
        let over = repeated(net.view(), about_z(2), CircularKeep::All, 0.01).unwrap_err();
        assert_eq!(over, Unsymmetric::OffRim((0..net.points.len()).collect()));
    }
    // All of a tube about its own axis is carried onto itself.
    let keep = CircularKeep::All;
    let whole = repeated(tube().view(), about_z(8), keep, 0.01).unwrap_err();
    assert_eq!(whole, Unsymmetric::OffRim((0..48).collect()));
    // Over two steps out of four a block of 40 x 20 mm covers itself, over one it does not.
    let slab = block([40.0, 20.0, 20.0], [1; 3]);
    let whole = repeated(slab.view(), about_z(4), keep, 0.01).unwrap_err();
    assert_eq!(whole, Unsymmetric::OffRim((0..8).collect()));
}
