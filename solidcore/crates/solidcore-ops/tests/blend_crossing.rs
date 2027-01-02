//! Rounds that overlap where a wall is thinner than both (SolidCraft #871): a plate with a
//! narrower block on top and a window through both, rounded along every edge of both end faces.
//! And rounds whose bands never meet, one of them ending at a crease (SolidCraft #16729).
//! And rounds on the top edges of a block whose corners a sphere trims, whose rails cross past
//! the edges' ends (SolidCraft #18563), mitred where they cross (SolidCraft #22798). And rounds
//! along a tab's two top edges, the outer one's tangent chain running on round a ring's top edge
//! to meet the inner one at a corner (SolidCraft #21749). And rounds of one radius either side of
//! a notch in a chamfered edge, on one cylinder, built in turns (SolidCraft #24996).
//! And rounds on a roof's two slopes, converging onto a hair-thin cap their rails run on to,
//! refused naming the size at which they meet there (SolidCraft #21345). And chamfers ending
//! either side of a short wall, their bands overlapping near both free ends, built in turns
//! (SolidCraft #19967).
//! And rounds on both edges of a boss's side wall as high as the radius, each band the whole
//! wall, refused and not built open (SolidCraft #20532).
//! And the lower edge of a box's chamfer rounded with the upright edge under its end, wider
//! than the chamfer, the upright round's rail running past the chamfer onto the top: the two
//! rounds built in turns, mitred where they cross (SolidCraft #37670).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers
use solidcore::math::det;

mod common;
/// #16735's leak checks on a result body read into the kernel: test code measuring geometry,
/// which this crate itself does not (docs/layers.md §4).
#[path = "../../solidcore/tests/support/volume_leak.rs"]
#[allow(clippy::disallowed_methods)]
mod volume_leak;

use solidcore::blend::definition_check::surface_kind_name;
use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::face_bounding_box;
use solidcore::surface::procedural_blend::BlendRef;
use solidcore::topology::proto_topology::p1::api_transform::{
    api_rotate, api_translate, TransformObject,
};
use solidcore::Vec3;

use common::*;
use solidcore::kernel::Kernel;
use solidcore_ops::affine::{rotation, translation};
use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::*;

const A: f64 = 12.744_373_655_385_26;
const B: f64 = 22.692_759_633_669_36;

/// A 40 mm cube's bottom R26 and top R16 on one wall (SolidCraft #43203).
/// In the XZ section the large centre is (14,26), the small one (14+4 sqrt(6),24).
/// Their distance is 10 = 26-16; the common contact is (14+52 sqrt(6)/5,104/5).
/// Integrating the two tangent arcs gives area
/// 560 + 60 sqrt(6) + 233 pi - 210 asin(1/5), extruded 40 mm: 55867.01238 mm^3.
/// Mirroring the wall and reversing selection must preserve both the join and its volume.
#[test]
#[allow(clippy::disallowed_methods)] // closed form, not ops geometry
fn unequal_rounds_consuming_a_wall_join_smoothly_in_either_orientation() {
    all_fixes();
    let want = 22_400.0 + 2400.0 * 6.0_f64.sqrt() + 9320.0 * std::f64::consts::PI
        - 8400.0 * 0.2_f64.asin();
    for mirror in [false, true] {
        for reverse in [false, true] {
            let row = format!("mirror={mirror}, reverse={reverse}");
            let (corner, wall, sign) = if mirror {
                ([-40.0, 0.0, 0.0], -40.0, -1.0)
            } else {
                ([0.0; 3], 40.0, 1.0)
            };
            let b = make_box(corner, [40.0; 3]).unwrap_or_else(|e| panic!("{row}: {e:?}"));
            let bottom = edge_at(&b, [wall, 20.0, 0.0]);
            let top = edge_at(&b, [wall, 20.0, 40.0]);
            let (picks, radii) = if reverse {
                ([top, bottom], [16.0, 26.0])
            } else {
                ([bottom, top], [26.0, 16.0])
            };
            blend(&b, Blend::Round, &picks, &radii, &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{row}: {e:?}"));
            let check = b
                .check(CheckLevel::All)
                .unwrap_or_else(|e| panic!("{row}: {e:?}"));
            assert!(check.is_valid(), "{row}: {check:?}");
            let got = b.volume(1e-12).unwrap_or_else(|e| panic!("{row}: {e:?}"));
            assert!((got - want).abs() < 0.002, "{row}: {got} vs {want}");
            // At the smooth join z=20.8 the boundary is x=39.4746933, with its mirror.
            for (x, side) in [(39.47, PointClass::Inside), (39.49, PointClass::Outside)] {
                let got = b
                    .classify_point([sign * x, 20.0, 20.8])
                    .unwrap_or_else(|e| panic!("{row}, x={x}: {e:?}"));
                assert_eq!(got, side, "{row}, x={x}");
            }
        }
    }
}

/// The neighbouring R26/R12 pair leaves 2 mm of the original wall. Its two disjoint
/// quarter-round cuts remove (1-pi/4)(26^2+12^2)*40, leaving 31200+8200 pi mm^3.
#[test]
fn unequal_rounds_that_leave_a_wall_keep_their_separate_quarter_arcs() {
    all_fixes();
    let b = make_box([0.0; 3], [40.0; 3]).unwrap();
    let picks = [
        edge_at(&b, [40.0, 20.0, 0.0]),
        edge_at(&b, [40.0, 20.0, 40.0]),
    ];
    blend(
        &b,
        Blend::Round,
        &picks,
        &[26.0, 12.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let (got, want) = (
        b.volume(1e-12).unwrap(),
        31_200.0 + 8200.0 * std::f64::consts::PI,
    );
    assert!((got - want).abs() < 0.002, "{got} vs {want}");
    assert_eq!(
        b.classify_point([40.0, 20.0, 27.0]).unwrap(),
        PointClass::OnBoundary
    );
}

/// A radius-3 Z hole at (15,20) crosses only the larger round. Its removed volume is
/// 360 pi less the already removed piece below that round. Integrating the first two
/// terms of 26-sqrt(676-u^2) over the hole, 0<=u<=4, encloses the result in
/// [54737.65799,54737.65806] mm^3 (the remaining Taylor terms total <0.000061).
#[test]
fn unequal_rounds_over_a_hole_keep_the_smooth_join_and_the_hole() {
    all_fixes();
    let block = make_box([0.0; 3], [40.0; 3]).unwrap();
    let hole = make_cylinder([15.0, 20.0, 0.0], 3.0, 40.0).unwrap();
    let b = boolean(block, hole, BooleanOp::Subtract).unwrap().unwrap();
    let picks = [
        edge_at(&b, [40.0, 20.0, 0.0]),
        edge_at(&b, [40.0, 20.0, 40.0]),
    ];
    blend(
        &b,
        Blend::Round,
        &picks,
        &[26.0, 16.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let got = b.volume(1e-12).unwrap();
    assert!((got - 54_737.658_02).abs() < 0.002, "{got}");
    assert_eq!(
        b.classify_point([15.0, 20.0, 20.0]).unwrap(),
        PointClass::Outside
    );
}

/// The part from #871.
fn part() -> Body {
    built(|k| {
        let bx = |k: &mut Kernel, lo: [f64; 3], hi: [f64; 3]| {
            create_box(
                k,
                Vec3::new(lo[0], lo[1], lo[2]),
                hi[0] - lo[0],
                hi[1] - lo[1],
                hi[2] - lo[2],
            )
        };
        let base = bx(k, [9.5, 8.0, 0.0], [23.5, 29.5, 10.0])?;
        let top = bx(k, [9.5, A, 10.0], [23.5, B, 20.0])?;
        let joined = boolean_union(k, base, top)?;
        let window = bx(k, [9.5, 14.0, 7.0], [23.5, 19.2, 14.1])?;
        boolean_difference(k, joined, window)
    })
}

/// The 24 edges of both end faces.
fn end_edges(b: &Body) -> Vec<usize> {
    let yz = [
        (A, 15.0),
        (10.372_186_827_692_63, 10.0),
        (8.0, 5.0),
        (18.75, 0.0),
        (29.5, 5.0),
        (26.096_379_816_834_68, 10.0),
        (B, 15.0),
        (17.718_566_644_527_31, 20.0),
        (16.6, 7.0),
        (14.0, 10.55),
        (16.6, 14.1),
        (19.2, 10.55),
    ];
    [23.5, 9.5]
        .iter()
        .flat_map(|&x| yz.iter().map(move |&(y, z)| [x, y, z]))
        .map(|p| edge_at(b, p))
        .collect()
}

/// Radius 1 on both the window's edges and the block's sides: the wall between them is 1.26
/// thick, so the rounds would overlap and the end faces' boundaries cross. The kernel refuses
/// it before building (its bands overlap). Below half the wall the rounds fit (SolidCraft's
/// closed form: each end face's outline and window, 107.6 long together, give up
/// r^2 (1 - pi/4) per length at both ends, the mitred corners cancelling), and the rounds' faces
/// and their neighbours cross nowhere (`rounds_cross` passes, the check finds nothing).
#[test]
fn overlapping_rounds_are_refused_and_rounds_that_fit_close() {
    all_fixes();
    let p = part();
    let edges = end_edges(&p);
    let part_volume = 14.0 * (21.5 * 10.0 + (B - A) * 10.0 - 5.2 * 7.1);
    let v = p.volume(1e-8).unwrap();
    assert!((v - part_volume).abs() < 1e-9 * part_volume, "{v}");
    let c = p.copy().unwrap();
    match blend(&c, Blend::Round, &edges, &[1.0], &[], Corners::Filled) {
        Err(Error::TooLarge {
            why: Some(RoomReason::BandsOverlap),
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
    for r in [0.5, 0.62] {
        let c = p.copy().unwrap();
        blend(&c, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
        let length = 2.0 * (21.5 + 20.0) + 2.0 * (5.2 + 7.1);
        let removed = 2.0 * length * r * r * (1.0 - std::f64::consts::FRAC_PI_4);
        let v = c.volume(1e-8).unwrap();
        assert!(
            (v - (part_volume - removed)).abs() < 1e-7 * part_volume,
            "{r}: {v} vs {}",
            part_volume - removed
        );
        assert!(c.check(CheckLevel::All).unwrap().is_valid());
    }
}

/// The ring of SolidCraft #18178: a 40 high disc of radius 14.5 less an equilateral triangle of
/// side 21 about its axis (corners at radius 12.124), whose top ring is 2.376 wide at the
/// triangle's corners. Chamfered 0.8 on the outer circle and the triangle's three top edges,
/// the triangle's chamfers meet 0.8 / sin 30 = 1.6 out from each 60 degree corner, at radius
/// 13.724, past the outer chamfer's contact line at 13.7: the lines cross there for a few
/// hundredths, which the band check's samples step over, and the chamfer is refused as too
/// large for the faces (the pieces between the crossings judged too). At 0.5 the corners reach
/// 13.124 and the outer line lies at 14.0: the four chamfers on the one face stay apart and
/// build a valid body a little smaller than the part.
#[test]
fn chamfers_crossing_at_a_ring_corner_are_refused_and_apart_build() {
    const C: [[f64; 3]; 3] = [
        [12.124_355_652_982_143, 0.0, -1.0],
        [-6.062_177_826_491_071, 10.5, -1.0],
        [-6.062_177_826_491_071, -10.5, -1.0],
    ];
    const EDGES: [[f64; 3]; 4] = [
        [-14.5, 0.0, 40.0],
        [3.031_088_913_245_535_6, 5.25, 40.0],
        [-6.062_177_826_491_071, 0.0, 40.0],
        [3.031_088_913_245_535_6, -5.25, 40.0],
    ];
    all_fixes();
    let disc = make_cylinder([0.0; 3], 14.5, 40.0).unwrap();
    let sides: Vec<Curve> = (0..3)
        .map(|i| Curve::Line {
            start: C[i],
            end: C[(i + 1) % 3],
        })
        .collect();
    let triangle = extrude(
        &sides,
        [0.0, 0.0, 1.0],
        42.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let ring = boolean(disc, triangle, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let edges: Vec<usize> = EDGES.iter().map(|&p| edge_at(&ring, p)).collect();
    let c = ring.copy().unwrap();
    match blend(&c, Blend::Chamfer, &edges, &[0.8], &[], Corners::Filled) {
        Err(
            Error::NoRoomBecause {
                why: RoomReason::BandsOverlap,
                ..
            }
            | Error::TooLarge {
                why: Some(RoomReason::BandsOverlap),
                ..
            },
        ) => {}
        other => panic!("{other:?}"),
    }
    let whole = volume(&ring);
    let c = ring.copy().unwrap();
    blend(&c, Blend::Chamfer, &edges, &[0.5], &[], Corners::Filled).unwrap();
    let v = volume(&c);
    assert!(v > 0.99 * whole && v < whole, "{v} of {whole}");
    assert!(c.check(CheckLevel::All).unwrap().is_valid());
}

/// tan 4 degrees: the slope of the creased wall's turned piece.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn crease_t() -> f64 {
    det::tan(4.0_f64.to_radians())
}

/// The creased wall and arm of SolidCraft #16729: a block x -10..12, y 0..12, z 0..16 cut back
/// to a wall at y = 10 that turns 4 degrees about the vertical at x = `crease` (the plane y = 10
/// for x > `crease`, y = 10 + (`crease` - x) tan 4 for x < `crease`), and an arm x 0..12,
/// y 10..16, z 0..8 joined against it.
fn creased_wall_arm(crease: f64) -> Body {
    built(|k| {
        let bx = |k: &mut Kernel, lo: [f64; 3], hi: [f64; 3]| {
            create_box(
                k,
                Vec3::new(lo[0], lo[1], lo[2]),
                hi[0] - lo[0],
                hi[1] - lo[1],
                hi[2] - lo[2],
            )
        };
        let block = bx(k, [-10.0, 0.0, 0.0], [12.0, 12.0, 16.0])?;
        let straight = bx(k, [crease, 10.0, -1.0], [crease + 20.0, 20.0, 17.0])?;
        let block = boolean_difference(k, block, straight)?;
        let mut turned = bx(k, [-30.0, 0.0, -1.0], [0.0, 20.0, 17.0])?;
        let z = Vec3::new(0.0, 0.0, 1.0);
        api_rotate(
            k,
            Some(TransformObject::Brep(&mut turned)),
            Vec3::ZERO,
            z,
            -4.0,
        )?;
        let to_crease = Vec3::new(crease, 10.0, 0.0);
        api_translate(k, Some(TransformObject::Brep(&mut turned)), to_crease)?;
        let block = boolean_difference(k, block, turned)?;
        let arm = bx(k, [0.0, 10.0, 0.0], [12.0, 16.0, 8.0])?;
        boolean_union(k, block, arm)
    })
}

/// A body's face, edge, vertex and shell counts, volume and its faces' surface kinds, sorted. One
/// closed solid has a plain block's shells (the kernel's two, its inside and outside).
type Measured = ([usize; 4], f64, Vec<String>);

/// Rounds r 0.87 on the edges through `points` of the creased wall and arm, its crease at
/// x = 2.5: what [`Measured`] holds, or the refusal.
fn round_creased(points: &[[f64; 3]]) -> std::result::Result<Measured, String> {
    let b = creased_wall_arm(2.5);
    if !points.is_empty() {
        let edges: Vec<usize> = points.iter().map(|&p| edge_at(&b, p)).collect();
        blend(&b, Blend::Round, &edges, &[0.87], &[], Corners::Filled)
            .map_err(|e| e.to_string())?;
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{points:?}");
    }
    let (_, made) = kernel_copy(&b);
    let mut kinds: Vec<String> = made
        .face_list()
        .iter()
        .map(|&f| surface_kind_name(made.face(f).unwrap().surface.as_ref().unwrap()).to_string())
        .collect();
    kinds.sort();
    let [faces, edges, vertices] = b.counts().unwrap();
    let counts = [faces, edges, vertices, made.shells().len()];
    Ok((counts, b.volume(1e-10).unwrap(), kinds))
}

/// Three rounds r 0.87 on the creased wall and arm: A where the arm's top meets the straight wall
/// (x 2.5..12), which ends at the crease, where its edge runs on 4 degrees off line into the
/// short piece on the turned wall, left sharp; B where the arm's end face x = 0 meets the turned
/// wall; C, the arm's top end edge at x = 0. A's band on the arm's top lies on x >= 2.5 and C's
/// on x <= 0.87: the rounds never meet, so A with C, and A with B and C, build, and what each
/// changes adds up. The band check took A's rail on past the crease, where the corners had not
/// yet placed its end, through C's band, and refused them as overlapping.
///
/// The closed forms: the body before, the block less both cuts and the arm less its overlap
/// with the block (the wedge between the turned wall and y = 10 over 0 <= x <= 2.5),
/// `4096 + 1225 t` (`t = tan 4`). A, a concave round of a right angle 9.5 long, adds
/// `9.5 a r^2` (`a = 1 - pi/4`). C, a convex one, runs from the turned wall to the arm's side
/// y = 16; a point of its section `u` from its edge lies `6 - (2.5 - u) t` long, so it takes
/// `(6 - 2.5 t) a r^2 + t m r^3` (`m = 5/6 - pi/4`, the section's moment about its edge).
///
/// With the crease at x = 0.5, A's band on the arm's top starts at x = 0.5, inside C's: the
/// bands do overlap there, and A with C is still refused as overlapping.
#[test]
fn a_round_ending_at_a_crease_is_not_refused_over_rounds_it_never_reaches() {
    all_fixes();
    let (r, t) = (0.87, crease_t());
    let (a, m) = (
        1.0 - std::f64::consts::FRAC_PI_4,
        5.0 / 6.0 - std::f64::consts::FRAC_PI_4,
    );
    let edge_a = [6.0, 10.0, 8.0];
    let edge_b = [0.0, 10.0 + 2.5 * t, 4.0];
    let edge_c = [0.0, 13.0, 8.0];
    let before = round_creased(&[]).unwrap();
    let alone_a = round_creased(&[edge_a]).unwrap();
    let alone_c = round_creased(&[edge_c]).unwrap();
    let b_and_c = round_creased(&[edge_b, edge_c]).unwrap();
    let a_and_c = round_creased(&[edge_a, edge_c]);
    let all = round_creased(&[edge_a, edge_b, edge_c]);
    let solid = kernel_copy(&block()).1.shells().len();
    let v0 = 4096.0 + 1225.0 * t;
    let gain_a = 9.5 * a * r * r;
    let loss_c = (6.0 - 2.5 * t) * a * r * r + t * m * r * r * r;
    assert!(rel(before.1, v0) < 1e-12, "before: {}", before.1);
    assert!(rel(alone_a.1, v0 + gain_a) < 1e-9, "A: {}", alone_a.1);
    assert!(rel(alone_c.1, v0 - loss_c) < 1e-9, "C: {}", alone_c.1);
    // each round a cylinder (a cone of no angle), A's end at the crease a plane cap, B and C's
    // corner a patch; every other face a plane
    let kinds = |cones: usize, patches: usize, planes: usize| {
        let mut k = vec!["b-spline".to_string(); patches];
        k.extend(vec!["cone".to_string(); cones]);
        k.extend(vec!["plane".to_string(); planes]);
        k
    };
    assert_eq!(
        (before.0, &before.2),
        ([10, 24, 16, solid], &kinds(0, 0, 10))
    );
    assert_eq!(
        (alone_a.0, &alone_a.2),
        ([12, 29, 19, solid], &kinds(1, 0, 11))
    );
    assert_eq!(
        (alone_c.0, &alone_c.2),
        ([11, 27, 18, solid], &kinds(1, 0, 10))
    );
    assert_eq!(
        (b_and_c.0, &b_and_c.2),
        ([13, 32, 21, solid], &kinds(2, 1, 10))
    );
    let a_and_c = a_and_c.expect("A with C builds");
    assert!(
        rel(a_and_c.1, v0 + gain_a - loss_c) < 1e-9,
        "A C: {}",
        a_and_c.1
    );
    assert_eq!(
        (a_and_c.0, &a_and_c.2),
        ([13, 32, 21, solid], &kinds(2, 0, 11))
    );
    let all = all.expect("A with B and C builds");
    // A alone + B and C alone - the body before, and the counts the same sum
    assert!(
        rel(all.1, alone_a.1 + b_and_c.1 - before.1) < 1e-9,
        "A B C: {}",
        all.1
    );
    // The issue's figure, 4183.769446, came from the integrator before #16735, which leaked
    // through the tolerant edges' gaps, and from B and C's corner patch with the retired
    // `corner_patch_face_side_twist` on (4183.769449703 once #16735 closed the gaps). Pinned
    // at the default kernel's body (MEASURED: no closed form for B and C's corner patch), to
    // 1e-8: since #18640 retired that flag, the corner keeps the default kernel's patch, and
    // main with the flag off reads this value to the last digit. The flag-on patch read
    // farther from tangent on two of its sides (#18640). The move against the body's old
    // leak bound (sum g L max|z - o_z| over its edge uses, the gaps g sampled at the
    // closure's grid, `volume_leak::leak`) is printed as a diagnostic only; the volume's
    // independence of the origin is asserted.
    assert!(
        (all.1 - 4_183.775_516_040_999).abs() < 1e-8,
        "A B C: {}",
        all.1
    );
    {
        let b = creased_wall_arm(2.5);
        let edges: Vec<usize> = [edge_a, edge_b, edge_c]
            .iter()
            .map(|&p| edge_at(&b, p))
            .collect();
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
        let (k, mut made) = kernel_copy(&b);
        let l = volume_leak::leak(&k, &mut made, 1e-10, 8);
        eprintln!(
            "A B C (diagnostic, MEASURED): {} is {:e} from the issue's 4183.769446; old leak \
             bound {:e} (sampled), origin spread {:e} (allowance {:e})",
            all.1,
            (all.1 - 4183.769446).abs(),
            l.old_bound,
            l.origin_spread,
            l.origin_allowance
        );
        assert!(l.origin_spread <= l.origin_allowance, "A B C: {l:?}");
    }
    assert_eq!((all.0, &all.2), ([15, 37, 24, solid], &kinds(3, 1, 11)));

    let overlapping = creased_wall_arm(0.5);
    let edges = [edge_at(&overlapping, edge_a), edge_at(&overlapping, edge_c)];
    match blend(
        &overlapping,
        Blend::Round,
        &edges,
        &[r],
        &[],
        Corners::Filled,
    ) {
        Err(Error::TooLarge {
            why: Some(RoomReason::BandsOverlap),
            ..
        }) => {}
        other => panic!("crease at 0.5, A with C: {other:?}"),
    }
}

/// SolidCraft #18563: a 60 x 40 x 25 block (`s` times as large) and a sphere of radius 35.75
/// about its centre, intersected, so the sphere trims every vertical edge and the top face is
/// the rectangle less the corners outside the circle of radius `rho` with
/// `rho^2 = 35.75^2 - 12.5^2` about its centre. The four top edges end on the sphere and share
/// no vertex.
fn sphere_trimmed_block(s: f64) -> (Body, [usize; 4]) {
    all_fixes();
    let block = make_box([-30.0 * s, -20.0 * s, 0.0], [60.0 * s, 40.0 * s, 25.0 * s]).unwrap();
    let ball = make_sphere([0.0, 0.0, 12.5 * s], 35.75 * s).unwrap();
    let part = boolean(block, ball, BooleanOp::Intersect).unwrap().unwrap();
    let top = [
        [30.0, -10.0, 25.0],
        [-30.0, 10.0, 25.0],
        [-15.0, -20.0, 25.0],
        [15.0, 20.0, 25.0],
    ]
    .map(|p| edge_at(&part, p.map(|c| c * s)));
    (part, top)
}

/// The volume of [`sphere_trimmed_block`] (at scale 1) with the top edges on the sides `rounded`
/// (`+x`, `-x`, `+y`, `-y`) rounded `r`, the rounds meeting in mitres where their bands cross:
/// the closed form of SolidCraft #22798. The section at height `z` is the rectangle of the
/// block, each rounded side moved in by `g(z)`, cut by the sphere's disc of radius
/// `rho(z) = sqrt(35.75^2 - (z - 12.5)^2)`, where `g = 0` below `z = 25 - r` and
/// `g = r - sqrt(r^2 - (z - 25 + r)^2)` above it (each round's quarter circle): the mitred rounds
/// take off the union of what each takes off, so every section is that rectangle. The area of an
/// axis-aligned rectangle cut by a centred disc is closed form (the rectangle's strips and the
/// disc's segments, `F` below); the volume is its integral over `z`, by Simpson's rule in
/// `20 000` steps below the rounds and in `t` with `z = 25 - r + r sin t` across them. The same
/// integral gives 59826.9762 for the part and 59790.3724 at `r = 1` on all four edges, which
/// SolidCraft builds without mitres.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn mitred_sphere_block_volume(r: f64, rounded: [bool; 4]) -> f64 {
    // the area under the circle y = sqrt(rho^2 - x^2) from 0 to x
    let f = |x: f64, rho: f64| {
        let x = x.clamp(-rho, rho);
        0.5 * (x * (rho * rho - x * x).max(0.0).sqrt() + rho * rho * det::asin(x / rho))
    };
    // the area of [xl, xh] x [yl, yh] inside the disc of radius rho
    let area = |rho: f64, [xl, xh, yl, yh]: [f64; 4]| {
        if rho <= 0.0 {
            return 0.0;
        }
        let mut cuts = vec![xl, xh, -rho, rho];
        for b in [yl, yh] {
            if b.abs() < rho {
                let w = (rho * rho - b * b).sqrt();
                cuts.extend([w, -w]);
            }
        }
        cuts.retain(|&c| (xl..=xh).contains(&c));
        cuts.sort_by(f64::total_cmp);
        let mut sum = 0.0;
        for w in cuts.windows(2) {
            let (a, c) = (w[0], w[1]);
            let m = 0.5 * (a + c);
            if m.abs() >= rho {
                continue;
            }
            let h = (rho * rho - m * m).sqrt();
            let upper = if yh <= h {
                yh * (c - a)
            } else {
                f(c, rho) - f(a, rho)
            };
            let lower = if yl >= -h {
                yl * (c - a)
            } else {
                f(a, rho) - f(c, rho)
            };
            sum += upper - lower;
        }
        sum
    };
    let section = |z: f64, g: f64| {
        let rho = (det::powi(35.75_f64, 2) - det::powi(z - 12.5, 2))
            .max(0.0)
            .sqrt();
        let [px, mx, py, my] = rounded.map(|on| if on { g } else { 0.0 });
        area(rho, [-30.0 + mx, 30.0 - px, -20.0 + my, 20.0 - py])
    };
    let simpson = |f: &dyn Fn(f64) -> f64, a: f64, b: f64| {
        let n = 20_000;
        let h = (b - a) / f64::from(n);
        let mut sum = f(a) + f(b);
        for i in 1..n {
            sum += if i % 2 == 1 { 4.0 } else { 2.0 } * f(a + f64::from(i) * h);
        }
        sum * h / 3.0
    };
    let below = simpson(&|z| section(z, 0.0), 0.0, 25.0 - r);
    let across = simpson(
        &|t: f64| section(25.0 - r + r * det::sin(t), r - r * det::cos(t)) * r * det::cos(t),
        0.0,
        core::f64::consts::FRAC_PI_2,
    );
    below + across
}

/// Rounding the four top edges of [`sphere_trimmed_block`]: past the edges' ends, the rails of
/// two neighbouring rounds on the top face run on as the lines `x = 30 - r` and `y = 20 - r`
/// until they meet the sphere. They cross at `(30 - r, 20 - r)`, inside the top face while
/// `(30 - r)^2 + (20 - r)^2 < rho^2`, that is for `r` above
/// `25 - sqrt(625 - (1300 - rho^2) / 2)`, about 1.850. Below that the rounds' bands lie apart: a
/// valid closed body of 14 faces, 38 edges and 26 vertices, the part's 10 faces, 26 edges and 18
/// vertices (six planes and the four sphere faces between them; eight vertices round the top
/// face, eight round the bottom, and two that split the side circles on the faces x = 30 and
/// y = -20 at z = 12.5), and each round adds a face, three edges and two vertices.
///
/// Above it (SolidCraft #22798) two neighbouring rounds, whose edges share no vertex, are mitred
/// where they cross, as at a box corner whose upright edge is sharp: their cylinders meet in the
/// conic on the bisecting plane `x - (30 - r) = y - (20 - r)`, from the rails' crossing on the
/// top face down to the sphere, and the top face keeps the rectangle inside the rails. Each
/// corner's mitre takes the place of the top face's arc there, so the counts are as below the
/// crossing; the volume is [`mitred_sphere_block_volume`]'s. On two neighbours alone, and in
/// either order of selection, the same; two opposite edges never cross and build at 2 as before,
/// two faces, six edges and four vertices more than the part.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn rounds_whose_rails_cross_past_their_edges_ends_on_a_sphere_are_mitred() {
    let rho2 = det::powi(35.75_f64, 2) - det::powi(12.5_f64, 2);
    let fit = 25.0 - (625.0 - (1300.0 - rho2) / 2.0).sqrt();
    assert!((fit - 1.850).abs() < 1e-3, "{fit}");
    let all = [true; 4];
    // the issue's derivation, at its own 400 000 steps
    assert!(rel(mitred_sphere_block_volume(0.0, all), 59_826.976_152_287) < 1e-10);
    assert!(rel(mitred_sphere_block_volume(2.0, all), 59_677.697_9) < 1e-9);
    for s in [1.0, 40.0] {
        let (part, top) = sphere_trimmed_block(s);
        assert_eq!(part.counts().unwrap(), [10, 26, 18], "part at scale {s}");
        let s3 = det::powi(s, 3);
        // top: +x, -x, -y, +y
        let neighbours = [top[0], top[3]];
        let cases: [(&[usize], [bool; 4], [usize; 3]); 4] = [
            (&top, all, [14, 38, 26]),
            (&neighbours, [true, false, true, false], [12, 32, 22]),
            (&[top[3], top[0]], [true, false, true, false], [12, 32, 22]),
            (&[top[0], top[1]], [true, true, false, false], [12, 32, 22]),
        ];
        for (edges, rounded, counts) in cases {
            for r in [1.0, fit - 0.01, fit + 0.01, 2.0] {
                let c = part.copy().unwrap();
                let made = blend(&c, Blend::Round, edges, &[r * s], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("scale {s}, edges {edges:?}, round {r}: {e:?}"));
                // one face a round
                assert_eq!(
                    made.made.len(),
                    edges.len(),
                    "scale {s}, {edges:?}, round {r}"
                );
                assert_eq!(
                    c.counts().unwrap(),
                    counts,
                    "scale {s}, {edges:?}, round {r}"
                );
                assert!(
                    c.check(CheckLevel::All).unwrap().is_valid(),
                    "scale {s}, {edges:?}, round {r}"
                );
                let want = mitred_sphere_block_volume(r, rounded) * s3;
                assert!(
                    rel(volume(&c), want) < 1e-9,
                    "scale {s}, {edges:?}, round {r}: {} against {want}",
                    volume(&c)
                );
                // the mitre at the corner (30, 20) is the conic on the bisecting plane, exact:
                // its points are `m(t)` on the round about x = 30 - r, z = 25 - r, from the
                // rails' crossing (t = 0, inside the sphere) to the sphere, where `t_end` is
                // found by bisection; its point halfway lies on the result's edge there
                if r > fit && s == 1.0 && rounded[0] && rounded[2] {
                    let m = |t: f64| {
                        [
                            30.0 - r + r * det::sin(t),
                            20.0 - r + r * det::sin(t),
                            25.0 - r + r * det::cos(t),
                        ]
                    };
                    let outside = |p: [f64; 3]| {
                        p[0] * p[0] + p[1] * p[1] + det::powi(p[2] - 12.5, 2)
                            > det::powi(35.75_f64, 2)
                    };
                    let (mut lo, mut hi) = (0.0, core::f64::consts::FRAC_PI_2);
                    assert!(!outside(m(lo)) && outside(m(hi)), "round {r}");
                    for _ in 0..80 {
                        let mid = 0.5 * (lo + hi);
                        if outside(m(mid)) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    let on = m(0.5 * lo);
                    let (_, read) = kernel_copy(&c);
                    let mitre = read.edge_list()[edge_at(&c, on)];
                    let curve = read.edge(mitre).unwrap().curve.clone().unwrap();
                    assert!(
                        matches!(curve.kind(), solidcore::curve::curve::CurveKind::Ellipse(_)),
                        "{edges:?}, round {r}: the mitre is no conic"
                    );
                }
            }
        }
    }
}

/// SolidCraft #21417: a 230 x 96 x 18 slab with a slot cut down 13 mm from z = 18
/// (`(55, 2) -> (55 + skew, 11) -> (225, 11) -> (225, 2)`) and a trench cut 20 mm toward -X from
/// x = 54 (`y` in `[0.75, 12.25]`, `z` in `[11.25, 19]`), leaving a ~1 mm wide land between them on
/// z = 18.
fn skewed_land_part(skew: f64, trench_tilt: f64, with_hole: bool) -> (Body, [usize; 2]) {
    all_fixes();
    let base = make_box([0.0, 0.0, 0.0], [230.0, 96.0, 18.0]).unwrap();
    let slot_pts = [
        [55.0, 2.0, 18.0],
        [55.0 + skew, 11.0, 18.0],
        [225.0, 11.0, 18.0],
        [225.0, 2.0, 18.0],
    ];
    let slot_curves: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: slot_pts[i],
            end: slot_pts[(i + 1) % 4],
        })
        .collect();
    let slot = extrude(
        &slot_curves,
        [0.0, 0.0, -1.0],
        13.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let with_slot = boolean(base, slot, BooleanOp::Subtract).unwrap().unwrap();
    let trench = if trench_tilt == 0.0 {
        make_box([34.0, 0.75, 11.25], [20.0, 11.5, 7.75]).unwrap()
    } else {
        let pt = |u: f64, v: f64| [54.0 + u * trench_tilt, u, v];
        let corners = [
            pt(0.75, 11.25),
            pt(0.75, 19.0),
            pt(12.25, 19.0),
            pt(12.25, 11.25),
        ];
        let curves: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        // Extrude along the tilted plane's normal toward -X.
        extrude(
            &curves,
            [-1.0, trench_tilt, 0.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let mut part = boolean(with_slot, trench, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    if with_hole {
        let hole = make_cylinder([54.5, 6.5, 5.0], 0.25, 14.0).unwrap();
        part = boolean(part, hole, BooleanOp::Subtract).unwrap().unwrap();
    }
    let trench_mid = [54.0 + 6.5 * trench_tilt, 6.5, 18.0];
    let edges = [
        edge_at(&part, [55.0 + 0.5 * skew, 6.5, 18.0]),
        edge_at(&part, trench_mid),
    ];
    (part, edges)
}

#[test]
fn chamfers_consuming_a_skewed_land_are_refused_with_fit() {
    // Expected closed fits: `narrow_width * cos(theta) / (1 + cos(theta))`,
    // with `cos(theta) = 9 / sqrt(81 + skew^2)`.
    let cases = [
        (0.0, 0.5),
        (1.4e-14, 0.5),
        (1e-10, 0.5),
        (1e-6, 0.5),
        (1e-5, 0.5),
        (1e-4, 0.5),
        (1e-3, 0.499_999_998_456_793_9),
        (-1e-6, 0.499_999_5),
        (1.0, 0.498_466_243_236_750_5),
    ];
    for (skew, expected_fit) in cases {
        let (part, edges) = skewed_land_part(skew, 0.0, false);
        for d in [0.9, 1.0] {
            let c = part.copy().unwrap();
            let err = blend(&c, Blend::Chamfer, &edges, &[d], &[], Corners::Filled).unwrap_err();
            let Error::TooLarge {
                size,
                kind: FitKind::Distance,
                face: Some(_),
                why: Some(RoomReason::BandsOverlap),
                ..
            } = err
            else {
                panic!("skew={skew:e} d={d}: expected TooLarge(BandsOverlap), got {err:?}");
            };
            assert!(
                (size - expected_fit).abs() <= 1e-9,
                "skew={skew:e} d={d}: fit {size} vs {expected_fit}"
            );
        }
        // Control below the limit still builds a valid closed solid.
        let control = if skew == 1.0 { 0.498 } else { 0.49 };
        let c = part.copy().unwrap();
        blend(&c, Blend::Chamfer, &edges, &[control], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("skew={skew:e} d={control}: {e:?}"));
        assert!(
            c.check(CheckLevel::All).unwrap().is_valid(),
            "skew={skew:e} d={control} invalid"
        );
    }
}

#[test]
fn chamfers_on_a_land_with_tilted_trench_plane_or_hole_are_refused_with_fit() {
    for tilt in [1e-15, 1e-12, 1e-10] {
        let (part, edges) = skewed_land_part(0.0, tilt, false);
        let c = part.copy().unwrap();
        let err = blend(&c, Blend::Chamfer, &edges, &[1.0], &[], Corners::Filled).unwrap_err();
        let Error::TooLarge {
            size,
            kind: FitKind::Distance,
            face: Some(_),
            why: Some(RoomReason::BandsOverlap),
            ..
        } = err
        else {
            panic!("tilt={tilt:e}: expected TooLarge(BandsOverlap), got {err:?}");
        };
        assert!((size - 0.5).abs() <= 1e-7, "tilt={tilt:e}: fit {size}");
    }
    let (part, edges) = skewed_land_part(1e-6, 0.0, true);
    let c = part.copy().unwrap();
    let err = blend(&c, Blend::Chamfer, &edges, &[1.0], &[], Corners::Filled).unwrap_err();
    let Error::TooLarge {
        size,
        kind: FitKind::Distance,
        face: Some(_),
        why: Some(RoomReason::BandsOverlap),
        ..
    } = err
    else {
        panic!("hole: expected TooLarge(BandsOverlap), got {err:?}");
    };
    assert!((size - 0.5).abs() <= 1e-9, "hole: fit {size}");

    // Hole covering the narrow end (`y = 2`) of a tapered land (`skew = 1.0`,
    // width `1 + (y - 2) / 9`): the lower end of the bisector is off-face, so
    // the contact moves to the on-face hole rim at `y = 2.5` (`width = 1 + 0.5 / 9`).
    let (base_taper, _) = skewed_land_part(1.0, 0.0, false);
    let end_hole = make_cylinder([54.5, 2.0, 5.0], 0.5, 14.0).unwrap();
    let holed_end = boolean(base_taper, end_hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let holed_edges = [
        edge_at(&holed_end, [55.5, 6.5, 18.0]),
        edge_at(&holed_end, [54.0, 6.5, 18.0]),
    ];
    let err = blend(
        &holed_end,
        Blend::Chamfer,
        &holed_edges,
        &[1.0],
        &[],
        Corners::Filled,
    )
    .unwrap_err();
    let Error::TooLarge {
        size,
        kind: FitKind::Distance,
        face: Some(_),
        why: Some(RoomReason::BandsOverlap),
        ..
    } = err
    else {
        panic!("end hole: expected TooLarge(BandsOverlap), got {err:?}");
    };
    // At y ~ 2.5 the land is ~1.0556 wide, so the on-face bisector fit is ~0.526 mm
    // (strictly above the y = 2 cap fit 0.4985 mm, and well below 1.0 mm).
    assert!(size > 0.52 && size < 0.54, "end hole: fit {size}");
}

/// SolidCraft #21749: a ring (outer radius 13, inner 10, z 0 to 10) joined to a tab, the box
/// x -13..-10, y -30..0, z 0..10. The tab's outer face x = -13 runs tangentially into the
/// ring's outer cylinder at (-13, 0); its inner face x = -10 meets the cylinder at an angle at
/// (-10, -y0), y0 = sqrt(13^2 - 10^2). The cylinder's seam at +x splits the ring's outer top edge
/// in two arcs. The part has 8 faces (top, bottom, bore, the outer cylinder's two halves and the
/// tab's three side faces), 18 edges and 12 vertices; with the tab's two long top edges, the
/// four edges of their tangent chain are those two and the two arcs. Returns the part and those
/// four edges: inner, outer, the arc through (0, -13) and the arc through (0, 13).
fn ring_with_tab() -> (Body, [usize; 4]) {
    all_fixes();
    let part = built(|k| {
        let outer = create_cylinder(k, Vec3::new(0.0, 0.0, 0.0), 13.0, 10.0)?;
        let inner = create_cylinder(k, Vec3::new(0.0, 0.0, -1.0), 10.0, 12.0)?;
        let ring = boolean_difference(k, outer, inner)?;
        let tab = create_box(k, Vec3::new(-13.0, -30.0, 0.0), 3.0, 30.0, 10.0)?;
        boolean_union(k, ring, tab)
    });
    let edges = [
        [-10.0, -20.0, 10.0],
        [-13.0, -20.0, 10.0],
        [0.0, -13.0, 10.0],
        [0.0, 13.0, 10.0],
    ]
    .map(|p| edge_at(&part, p));
    (part, edges)
}

/// Rounding the four edges of [`ring_with_tab`]'s tangent chain with mitred corners. The inner
/// edge's round and the near arc's meet at the corner (-10, -y0, 10), where the tab's inner face
/// meets the cylinder in a concave side edge: past that corner both rails run on to their mitre,
/// and the near arc's rail runs on over the tab. The band check took that arc's band on past the
/// corner as a strip as wide as its section, across the tab's top, and found the outer edge's
/// rail (x = -13 + r) inside it from r = 1.3 on, refusing the round as larger than its faces
/// allow. Past an end where another rounded edge meets it the band ends at their mitre, so the
/// rounds build: a valid closed body of 12 faces, 27 edges and 17 vertices. Each round adds a
/// face (two cylinders on the straight edges, as cones, and two surfaces of revolution on the
/// arcs), and replaces its edge by two rails (+4 edges); the ends on the face y = -30 add two
/// edges and four vertices for the five top vertices the rounds take; the two smooth joins of
/// the chain (at (-13, 0) and at the seam) a section edge and two vertices each; the corner a
/// mitre edge from the rails' crossing on the top face down to the side edge, two vertices.
///
/// The volumes are SolidCraft 0.45.0's for this design, as the report gives them (2844.9272 at
/// 1.4 and 2841.1111 at 1.45), which matched the original part. A check from closed forms: the
/// part less the round's section `a r^2` (`a = 1 - pi/4`) swept along the straight edges
/// (30 and 30 - y0 long) and, by Pappus, round the arcs (the 2 pi - acos(10/13) the ring keeps,
/// at the section centroid's radius `13 - r + r / (6 a)`) leaves out what the mitre's run-on
/// takes past the corner, so the body is smaller than that.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed forms, not ops computing geometry
fn rounds_meeting_a_tangent_chain_at_a_tab_corner_build() {
    let (part, edges) = ring_with_tab();
    assert_eq!(part.counts().unwrap(), [8, 18, 12]);
    // 0.45.0's body before the round
    assert!((volume(&part) - 2897.31).abs() < 1e-4, "{}", volume(&part));
    let y0 = (det::powi(13.0_f64, 2) - det::powi(10.0_f64, 2)).sqrt();
    let a = 1.0 - std::f64::consts::FRAC_PI_4;
    for (r, want) in [(1.4, 2844.9272), (1.45, 2841.1111)] {
        let c = part.copy().unwrap();
        let made = blend(&c, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("round {r}: {e:?}"));
        assert_eq!(made.dropped, [false; 4], "round {r}");
        assert!(c.check(CheckLevel::All).unwrap().is_valid(), "round {r}");
        assert_eq!(c.solid_count().unwrap(), 1, "round {r}");
        assert_eq!(c.counts().unwrap(), [12, 27, 17], "round {r}");
        let (_, read) = kernel_copy(&c);
        let mut kinds: Vec<&str> = made
            .made
            .iter()
            .map(|&f| {
                let face = read.face_list()[f];
                surface_kind_name(read.face(face).unwrap().surface.as_ref().unwrap())
            })
            .collect();
        kinds.sort_unstable();
        assert_eq!(
            kinds,
            [
                "cone",
                "cone",
                "surface-of-revolution",
                "surface-of-revolution"
            ],
            "round {r}"
        );
        let v = volume(&c);
        assert!((v - want).abs() < 1e-4, "round {r}: {v}, 0.45.0 {want}");
        let section = a * r * r;
        let kept_turn = 2.0 * std::f64::consts::PI - det::acos(10.0_f64 / 13.0);
        let swept = section * (30.0 + 30.0 - y0) + section * kept_turn * (13.0 - r + r / (6.0 * a));
        assert!(v < volume(&part) - swept, "round {r}: {v}");
    }
}

/// What the band check still refuses on [`ring_with_tab`] at r = 1.4. Past the corner each
/// side of the top face keeps what lies beyond its round's rail (the tab x < -11.4, the ring
/// R < 11.6), so the corner takes off the rest near it: the lens in both bands (between the
/// inner rail, the arc's rail and the mitre), and the two wings beside it, the tab's part
/// past the ring's edge (R > 13) inside the inner rail and the ring's part past the tab's
/// edge (x > -10) outside the arc's rail. A small hole in each, its top rim rounded with the
/// chain, puts that rim's rail inside what the corner takes off: (-10.8, -6) radius 0.15, rim
/// 0.1, in the lens (0.6 in from the inner rail, R 12.355, 0.755 out from the arc's rail);
/// (-10.9, -7.85) radius 0.1, rim 0.05, in the tab's wing (R from 13.29, 0.4 in from the inner
/// rail); (-9.6, -7.2) radius 0.1, rim 0.05, in the ring's wing (x from -9.75, R 11.85 to
/// 12.15). Each is refused for want of room (the band check finds the overlap; it names no
/// size that fits), and the part is left as it was; each rim alone builds.
#[test]
fn rounds_overlapping_past_a_tab_corner_are_refused() {
    for (centre, hole, rim) in [
        ([-10.8, -6.0], 0.15, 0.1),
        ([-10.9, -7.85], 0.1, 0.05),
        ([-9.6, -7.2], 0.1, 0.05),
    ] {
        let holed = built(|k| {
            let outer = create_cylinder(k, Vec3::new(0.0, 0.0, 0.0), 13.0, 10.0)?;
            let inner = create_cylinder(k, Vec3::new(0.0, 0.0, -1.0), 10.0, 12.0)?;
            let ring = boolean_difference(k, outer, inner)?;
            let tab = create_box(k, Vec3::new(-13.0, -30.0, 0.0), 3.0, 30.0, 10.0)?;
            let joined = boolean_union(k, ring, tab)?;
            let drill = create_cylinder(k, Vec3::new(centre[0], centre[1], -1.0), hole, 12.0)?;
            boolean_difference(k, joined, drill)
        });
        let mut picked = [
            [-10.0, -20.0, 10.0],
            [-13.0, -20.0, 10.0],
            [0.0, -13.0, 10.0],
            [0.0, 13.0, 10.0],
        ]
        .map(|p| edge_at(&holed, p))
        .to_vec();
        picked.push(edge_at(&holed, [centre[0] + hole, centre[1], 10.0]));
        let c = holed.copy().unwrap();
        let before = (c.counts().unwrap(), volume(&c));
        let sizes = [1.4, 1.4, 1.4, 1.4, rim];
        match blend(&c, Blend::Round, &picked, &sizes, &[], Corners::Filled) {
            Err(Error::NoRoomBecause {
                why: RoomReason::BandsOverlap,
                ..
            }) => {}
            other => panic!("hole at {centre:?}: {other:?}"),
        }
        assert_eq!(c.counts().unwrap(), before.0, "hole at {centre:?}");
        assert!(rel(volume(&c), before.1) < 1e-12, "hole at {centre:?}");
        let c = holed.copy().unwrap();
        blend(&c, Blend::Round, &picked[4..], &[rim], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("rim alone at {centre:?}: {e:?}"));
        assert!(c.check(CheckLevel::All).unwrap().is_valid(), "{centre:?}");
    }
}

/// SolidCraft #24996: a 60 x 40 x 25 block, a notch `gap` wide, 2.4 deep and 12.5 tall in the
/// middle of its top +Y edge, and the top loop chamfered 4 across the top and 2 down the sides.
/// The chamfer's lower edges at y = 20, z = 23 run from the block's corners to the notch.
fn chamfered_notch(gap: f64) -> Body {
    let b = built(|k| {
        let stock = create_box(k, Vec3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0)?;
        let notch = create_box(k, Vec3::new(-gap / 2.0, 17.6, 12.5), gap, 2.4, 12.5)?;
        boolean_difference(k, stock, notch)
    });
    let mid = (30.0 + gap / 2.0) / 2.0;
    let top: Vec<usize> = [
        [0.0, -20.0, 25.0],
        [30.0, 0.0, 25.0],
        [-30.0, 0.0, 25.0],
        [-mid, 20.0, 25.0],
        [mid, 20.0, 25.0],
        [0.0, 17.6, 25.0],
        [-gap / 2.0, 18.8, 25.0],
        [gap / 2.0, 18.8, 25.0],
    ]
    .iter()
    .map(|&p| edge_at(&b, p))
    .collect();
    chamfer_sides_facing(&b, &top, 4.0, ChamferSecond::Distance(2.0), [0.0, 0.0, 1.0]).unwrap();
    b
}

/// What an R`r` round takes off the lower edge of the chamfer of [`chamfered_notch`], `length`
/// long, between the side y = 20 and the chamfer `(y - 20) + 2 (z - 23) = 0` (normals 63.43°
/// apart, cos = 1/sqrt 5), where each end of the edge is cut by a face of the same 2 : 1 slope
/// running square across it (the side chamfer at the notch, the end chamfer at the block's
/// corner: `x` within `2 (z - 23)` of the end goes for `z > 23`).
///
/// Along the edge the round takes the section `r^2 (tan(phi / 2) - phi / 2)`, `phi = atan 2`,
/// `tan(phi / 2) = (sqrt 5 - 1) / 2`. In the section (`u = y - 20`, `w = z - 23`) the ball's
/// centre is at `(-r, -c)`, `c = r (sqrt 5 - 1) / 2`, and above `w = 0` the section lies between
/// the circle and the chamfer, `-r + sqrt(r^2 - (w + c)^2) <= u <= -2 w`, up to the chamfer's
/// contact at `w_2 = 2 r / sqrt 5 - c`. Each end face has already taken `2 w` of the edge's
/// length at height `w`, so each end gives back `W = 2 int_0^w2 w (r - 2 w - sqrt(r^2 - (w +
/// c)^2)) dw`, whose antiderivative is closed: `int (s - c) sqrt(r^2 - s^2) ds = -(r^2 -
/// s^2)^(3/2) / 3 - c (s sqrt(r^2 - s^2) / 2 + r^2 asin(s / r) / 2)`, `s = w + c`. At R2:
/// 0.257838519 mm² a millimetre, W = 0.0270733215 mm³.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn round_off_chamfer_lower_edge(r: f64, length: f64) -> f64 {
    let s5 = 5.0_f64.sqrt();
    let section = r * r * ((s5 - 1.0) / 2.0 - det::atan(2.0) / 2.0);
    let c = r * (s5 - 1.0) / 2.0;
    let w2 = 2.0 * r / s5 - c;
    let f = |s: f64| {
        let root = (r * r - s * s).sqrt();
        -det::powi(root, 3) / 3.0 - c * (s * root / 2.0 + r * r * det::asin(s / r) / 2.0)
    };
    let ends = 2.0 * ((r * w2 * w2 / 2.0 - 2.0 * det::powi(w2, 3) / 3.0) - (f(c + w2) - f(c)));
    section * length - 2.0 * ends
}

/// SolidCraft #24996: rounds of one radius on the chamfer's lower edge either side of a notch
/// narrower than the run-on its blends' surfaces trace past their ends (half each edge's length)
/// lie on one cylinder: each round's run-on overlaps the other round, and in one merge both cut
/// the side chamfer at the notch along the same curve (a bare status 1001 before). Neither round
/// reaches the other, so they are built in turns: each takes off its closed form, and both what
/// the two take off apart.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn rounds_either_side_of_a_notch_in_one_chamfered_edge_build() {
    all_fixes();
    // at R2 the section and each end's give-back, against the quadrature above
    let one = round_off_chamfer_lower_edge(2.0, 1.0);
    let section = round_off_chamfer_lower_edge(2.0, 2.0) - one;
    assert!(
        (section - 0.257_838_519_411_398_8).abs() < 1e-12,
        "{section}"
    );
    assert!(
        ((section - one) / 2.0 - 0.027_073_321_465_7).abs() < 1e-10,
        "{one}"
    );
    for gap in [4.8, 8.0] {
        let length = 30.0 - gap / 2.0;
        let mid = (30.0 + gap / 2.0) / 2.0;
        let part = chamfered_notch(gap);
        let before = volume(&part);
        let edges = [
            edge_at(&part, [-mid, 20.0, 23.0]),
            edge_at(&part, [mid, 20.0, 23.0]),
        ];
        for picked in [&edges[..1], &edges[..]] {
            let c = part.copy().unwrap();
            let made = blend(&c, Blend::Round, picked, &[2.0], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("gap {gap}, {} rounds: {e:?}", picked.len()));
            // The rounds' faces: each within its band (between the side, 2 below the edge, and
            // the chamfer's contact, 1.236 in and 0.553 up), together spanning each edge. A
            // round made after the other may be split where the later one's run-on ends on it
            // (one surface), as two separate fillets on main are; no face is made elsewhere.
            let (kk, read) = kernel_copy(&c);
            // the ball's centre (18, 23 - c), c = sqrt 5 - 1; the chamfer's normal (0, 1, 2) / sqrt 5
            let s5 = 5.0_f64.sqrt();
            let (low_z, eps) = (23.0 - (s5 - 1.0), 1e-6);
            let (contact_y, contact_z) = (18.0 + 2.0 / s5, low_z + 4.0 / s5);
            let mut spans: Vec<[f64; 2]> = Vec::new();
            for &f in &made.made {
                let face = read.face_list()[f];
                let bb = face_bounding_box(&kk, &read, face, true).unwrap();
                let (lo, hi) = (bb.min(), bb.max());
                assert!(
                    lo.y > contact_y - eps
                        && hi.y < 20.0 + eps
                        && lo.z > low_z - eps
                        && hi.z < contact_z + eps,
                    "gap {gap}: a made face off the rounds' bands: {lo:?} .. {hi:?}"
                );
                spans.push([lo.x, hi.x]);
            }
            let covered = |from: f64, to: f64| {
                let mut x = from;
                let mut sorted = spans.clone();
                sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
                for [a, b] in sorted {
                    if a <= x + eps && b > x {
                        x = b;
                    }
                }
                x >= to - eps
            };
            assert!(covered(-30.0, -gap / 2.0), "gap {gap}: {spans:?}");
            if picked.len() == 2 {
                assert!(covered(gap / 2.0, 30.0), "gap {gap}: {spans:?}");
            }
            assert!(c.check(CheckLevel::All).unwrap().is_valid(), "gap {gap}");
            let want = picked.len() as f64 * round_off_chamfer_lower_edge(2.0, length);
            let took = before - volume(&c);
            assert!(
                (took - want).abs() < 1e-6,
                "gap {gap}, {} rounds: took {took}, want {want}",
                picked.len()
            );
        }
    }
}

/// SolidCraft #25137: the lower edge of the notch's side chamfer in [`chamfered_notch`] (gap 4.8,
/// so the notch is 2.4 deep), at x = -2.4 or 2.4, z = 23, y from 17.6 to 20, rounded alone.
///
/// In the section (`w = z - 23`) each end lies on two faces that meet at the edge's vertex, and
/// the round ends on both (#43468). The inner end is the back chamfer, y = 17.6 - 2 w, above the
/// edge and the notch's back wall, y = 17.6, below it; the outer end the outer chamfer,
/// y = 20 - 2 w, above and the block's side, y = 20, below. So the round is 2.4 long at every
/// height and takes its section over 2.4, on either side of the notch.
///
/// (The inner end was closed on one of its two faces, which one by the order of the vertex's
/// edges, so the two sides differed. At x = -2.4 it was the back chamfer carried on below the
/// edge, which left a sliver on the wall, 0.0739426 at R1.8, and refused R2 and R2.1, as that
/// end used up the wall's whole edge from 2.4 / (sqrt 5 - 1) = 1.9416408 on.)
#[test]
fn a_round_on_a_notch_sides_chamfered_lower_edge_alone_ends_on_both_faces_either_side() {
    all_fixes();
    let part = chamfered_notch(4.8);
    let before = volume(&part);
    for x in [-2.4, 2.4] {
        let edge = edge_at(&part, [x, 18.8, 23.0]);
        for r in [0.5, 1.0, 1.8, 1.95, 2.0, 2.1] {
            let c = part.copy().unwrap();
            blend(&c, Blend::Round, &[edge], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("x {x} R{r}: {e:?}"));
            assert!(c.check(CheckLevel::All).unwrap().is_valid(), "x {x} R{r}");
            let section =
                round_off_chamfer_lower_edge(r, 2.0) - round_off_chamfer_lower_edge(r, 1.0);
            let took = before - volume(&c);
            let want = 2.4 * section;
            assert!(
                (took - want).abs() < 1e-6,
                "x {x} R{r}: took {took}, want {want}"
            );
        }
    }
}

/// The roof of SolidCraft #21345: a 10 high prism on the hexagon (-45, 0) (45, 0) (45, 13)
/// (w, 70) (-w, 70) (-45, 13), its two slopes converging onto a cap 2w wide at y = 70 (a
/// pentagon for w = 0), with the four edges along its slopes.
fn roof(w: f64) -> (Body, Vec<usize>) {
    let mut corners = vec![
        (-45.0, 0.0),
        (45.0, 0.0),
        (45.0, 13.0),
        (w, 70.0),
        (-w, 70.0),
        (-45.0, 13.0),
    ];
    corners.dedup();
    let n = corners.len();
    let sides: Vec<Curve> = (0..n)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % n]);
            Curve::Line {
                start: [a.0, a.1, 0.0],
                end: [b.0, b.1, 0.0],
            }
        })
        .collect();
    let body = extrude(
        &sides,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let edges = [(-1.0, 0.0), (-1.0, 10.0), (1.0, 0.0), (1.0, 10.0)]
        .iter()
        .map(|&(s, z)| edge_at(&body, [s * (45.0 + w) / 2.0, 41.5, z]))
        .collect();
    (body, edges)
}

/// The length of the roof's slope from (45, 13) to (w, 70).
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn roof_slope(w: f64) -> f64 {
    ((45.0 - w) * (45.0 - w) + 57.0 * 57.0).sqrt()
}

/// Rounds on the roof's slopes, whose cap is 2w = 0.0158 wide (the issue's): each rail runs on
/// past its edge's end onto the cap, and the two first meet at the cap's middle (0, 70), at the
/// radius w cos(theta) = 57 w / hypot(45 - w, 57) = 0.0061957732, the distance from that point to
/// either slope. Every size above it is refused as the bands overlap, naming that size; it
/// builds (0.0062 built on main, 0.0063 did not). Main named 0.905673 at 2, where its stations
/// along the edges last overlapped, and no size at 0.9 and below. A wide cap (w = 2) names its
/// own 2 cos(theta) = 1.59663 at 3, which also builds; and a hair below the issue's size, 0.006,
/// builds as on main, giving up the closed form 4 L r^2 (1 - pi/4) for the slopes' length L.
#[test]
fn rounds_converging_onto_a_hair_thin_cap_name_the_size_their_bands_meet_at() {
    all_fixes();
    let meet = |w: f64| 57.0 * w / roof_slope(w);
    let thin = 45.0 * 0.01 / 57.01;
    assert!((meet(thin) - 0.006_195_773_2).abs() < 1e-10);
    for (w, radii) in [(thin, &[2.0, 0.9, 0.5, 0.1, 0.01][..]), (2.0, &[3.0][..])] {
        let (body, edges) = roof(w);
        let fit = meet(w);
        let mut named = Vec::new();
        for &r in radii {
            let c = body.copy().unwrap();
            let before = volume(&c);
            match blend(&c, Blend::Round, &edges, &[r], &[], Corners::Filled) {
                Err(Error::TooLarge {
                    size,
                    kind: FitKind::Radius,
                    why: Some(RoomReason::BandsOverlap),
                    ..
                }) => {
                    assert!(
                        (size - fit).abs() <= 1e-6 * fit,
                        "w {w} r {r}: {size} vs {fit}"
                    );
                    named.push(size);
                }
                other => panic!("w {w} r {r}: {other:?}"),
            }
            assert_eq!(volume(&c).to_bits(), before.to_bits(), "w {w} r {r}");
        }
        for size in &named {
            assert!((size - named[0]).abs() <= 1e-9 * fit, "w {w}: {named:?}");
        }
        let c = body.copy().unwrap();
        blend(&c, Blend::Round, &edges, &[named[0]], &[], Corners::Filled).unwrap();
        assert!(c.check(CheckLevel::All).unwrap().is_valid(), "w {w}");
        assert!(volume(&c) < volume(&body), "w {w}");
    }
    let (body, edges) = roof(thin);
    let c = body.copy().unwrap();
    blend(&c, Blend::Round, &edges, &[0.006], &[], Corners::Filled).unwrap();
    assert!(c.check(CheckLevel::All).unwrap().is_valid());
    let removed = volume(&body) - volume(&c);
    let closed = 4.0 * roof_slope(thin) * 0.006 * 0.006 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert!(
        (removed - closed).abs() < 0.01 * closed,
        "{removed} vs {closed}"
    );
}

/// The issue's control: the slopes meet at an apex (a pentagon), and rounds of 2 on them build
/// (11 faces), their edges sharing the apex.
#[test]
fn rounds_meeting_at_a_roof_apex_build() {
    all_fixes();
    let (body, edges) = roof(0.0);
    let c = body.copy().unwrap();
    blend(&c, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
    assert!(c.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(kernel_copy(&c).1.face_list().len(), 11);
    let v = volume(&c);
    assert!((v - 37_100.642).abs() < 1e-3, "{v}");
}

/// The area of the roof's section (`roof(w)`'s hexagon) with its slopes and cap moved in by `d`,
/// the sides square to the section: the polygon of the six side lines, the three picked moved in
/// `d` along their inward normals, each vertex where consecutive lines cross. Once the moved
/// cap's ends cross (the cap's band swallowed by the slopes'), the cap's line no longer bounds
/// the section and the moved slopes meet each other.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn roof_offset_area(w: f64, d: f64) -> f64 {
    let pts = [
        (-45.0, 0.0),
        (45.0, 0.0),
        (45.0, 13.0),
        (w, 70.0),
        (-w, 70.0),
        (-45.0, 13.0),
    ];
    let moved = [false, false, true, true, true, false];
    // each side as a point and a direction, moved along its inward (left) normal
    let line = |i: usize| {
        let (a, b) = (pts[i], pts[(i + 1) % 6]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        let (nx, ny) = (-dy / len, dx / len);
        let off = if moved[i] { d } else { 0.0 };
        ((a.0 + nx * off, a.1 + ny * off), (dx, dy))
    };
    let cross = |i: usize, j: usize| {
        let ((px, py), (ux, uy)) = line(i);
        let ((qx, qy), (vx, vy)) = line(j);
        let den = ux * vy - uy * vx;
        let t = ((qx - px) * vy - (qy - py) * vx) / den;
        (px + ux * t, py + uy * t)
    };
    // the cap (side 3) between its crossings with the slopes (sides 2 and 4)
    let (c0, c1) = (cross(2, 3), cross(3, 4));
    let swallowed = c1.0 > c0.0;
    let mut ring = vec![cross(5, 0), cross(0, 1), cross(1, 2)];
    if swallowed {
        ring.push(cross(2, 4));
    } else {
        ring.push(c0);
        ring.push(c1);
    }
    ring.push(cross(4, 5));
    let n = ring.len();
    0.5 * (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
}

/// The volume the roof's six edges rounded `r` take off, the slopes' rounds meeting across a cap
/// they swallow as a mitre: what the six edges' prisms take off together. Every picked edge lies
/// between the top (or bottom) and an upright side, so at a height `u` into the round from the
/// top (and the same from the bottom) the part is the section with the picked sides moved in
/// `d(u) = r - sqrt(r^2 - u^2)` ([`roof_offset_area`]). That area is a quadratic in `d` up to
/// the swallow at `d*` (the moved cap's length `2w - 2 d cot(a/2)` reaching 0, `a` the cap's
/// corner angle) and another past it, each read exactly from three of its values. The volume is
/// then `2 int_0^r (A(0) - A(d(u))) du`, with `int d = r u - S(u)` and
/// `int d^2 = 2 r^2 u - 2 r S(u) - u^3 / 3`, `S` the antiderivative of `sqrt(r^2 - u^2)`, taken
/// in closed form on each side of `u*`, where `d(u*) = d*`.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn roof_rounds_taken(w: f64, r: f64) -> f64 {
    let area = |d: f64| roof_offset_area(w, d);
    // d*: the cap's corner angle a between the cap (along -x) and the slope down to (45, 13)
    let (sx, sy) = (45.0 - w, -57.0);
    let cos_a = -sx / (sx * sx + sy * sy).sqrt();
    let half = 0.5 * cos_a.acos();
    let d_star = (w * half.tan()).min(r);
    // a quadratic through three values on [lo, hi]: its coefficients of 1, d, d^2
    let quad = |lo: f64, hi: f64| {
        let (x0, x1, x2) = (lo, 0.5 * (lo + hi), hi);
        let (y0, y1, y2) = (area(x0), area(x1), area(x2));
        let c2 = ((y2 - y1) / (x2 - x1) - (y1 - y0) / (x1 - x0)) / (x2 - x0);
        let c1 = (y1 - y0) / (x1 - x0) - c2 * (x0 + x1);
        let c0 = y0 - c1 * x0 - c2 * x0 * x0;
        (c0, c1, c2)
    };
    let s = |u: f64| 0.5 * (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).min(1.0).asin());
    let i0 = |a: f64, b: f64| b - a;
    let i1 = |a: f64, b: f64| r * (b - a) - (s(b) - s(a));
    let i2 = |a: f64, b: f64| {
        2.0 * r * r * (b - a) - 2.0 * r * (s(b) - s(a)) - (b * b * b - a * a * a) / 3.0
    };
    let u_star = (r * r - (r - d_star) * (r - d_star)).sqrt();
    let a0 = area(0.0);
    let mut taken = 0.0;
    for (lo, hi, ua, ub) in [(0.0, d_star, 0.0, u_star), (d_star, r, u_star, r)] {
        if hi - lo <= 0.0 {
            continue;
        }
        let (c0, c1, c2) = quad(lo, hi);
        taken += (a0 - c0) * i0(ua, ub) - c1 * i1(ua, ub) - c2 * i2(ua, ub);
    }
    2.0 * taken
}

/// The issue's roof with its two cap edges rounded too. The slopes' rails now meet the caps'
/// rounds before they run on to the cap, so the cap's middle is no limit: 0.016 builds. Past
/// the cap's swallow (`d* = w tan(a/2) = 0.01628`, [`roof_rounds_taken`]) the slopes' bands
/// cross the cap's whole on the top and bottom, and the six were refused (0.02 naming no size
/// below 0.016; 0.5 naming the size a pass of the slopes alone allows): they now build as the
/// mitre does, the slopes' rounds meeting each other in a crease above the cap's, the volume
/// taken the six prisms' together.
#[test]
fn rounds_converging_onto_a_rounded_cap_build_past_the_cap_s_swallow() {
    all_fixes();
    let w = 45.0 * 0.01 / 57.01;
    let (body, mut edges) = roof(w);
    edges.push(edge_at(&body, [0.0, 70.0, 0.0]));
    edges.push(edge_at(&body, [0.0, 70.0, 10.0]));
    let before = body.volume(1e-12).unwrap();
    for r in [0.016, 0.02, 0.5] {
        let c = body.copy().unwrap();
        blend(&c, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(c.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let took = before - c.volume(1e-12).unwrap();
        let want = roof_rounds_taken(w, r);
        assert!(
            (took - want).abs() < 1e-8 * want.max(1.0),
            "r {r}: took {took}, want {want}"
        );
    }
}

/// A disc r 20, 10 high, with a boss r 10, 1 high, on top and a bore r 6 through both, and the
/// edges at the boss wall's foot and top.
fn boss_on_disc() -> (Body, Vec<usize>) {
    let disc = make_cylinder([0.0; 3], 20.0, 10.0).unwrap();
    let boss = make_cylinder([0.0, 0.0, 10.0], 10.0, 1.0).unwrap();
    let joined = boolean(disc, boss, BooleanOp::Union).unwrap().unwrap();
    let bore = make_cylinder([0.0; 3], 6.0, 11.0).unwrap();
    let part = boolean(joined, bore, BooleanOp::Subtract).unwrap().unwrap();
    let edges = vec![
        edge_at(&part, [0.0, -10.0, 10.0]),
        edge_at(&part, [0.0, -10.0, 11.0]),
    ];
    (part, edges)
}

/// Both rounds of the 1 high boss wall at once: their bands on the wall meet at r 0.5. Past
/// that the two quarter rounds cross on the wall, and the body is the one at the wall's height:
/// the top's round, then the foot's on the floor and on it ([`boss_rounded_top_then_foot`]).
///
/// At r 0.6, heights from the floor, the top's ball centre is at (9.4, 0.4) and the foot's at
/// (9.4 + sqrt(1.4), 0.6), 1.2 apart: the two touch at height 0.5, on the top's round and past
/// the 0.4 of wall it leaves. By discs the top takes off pi*1.524425 and the foot adds
/// pi*1.395555 to the pi*3704 of the part: 11636.05. At r 0.99 the same body may be built, or
/// the rounds refused naming 0.5.
#[test]
fn rounds_that_overlap_on_a_boss_wall_lie_one_on_the_other() {
    all_fixes();
    let (part, edges) = boss_on_disc();
    let c = part.copy().unwrap();
    blend(&c, Blend::Round, &edges, &[0.5], &[], Corners::Filled).unwrap();
    assert!(c.check(CheckLevel::All).unwrap().is_valid());
    assert!((boss_rounded_top_then_foot(0.6, 0.6) - 11_636.05).abs() < 0.01);
    for picks in [[edges[0], edges[1]], [edges[1], edges[0]]] {
        for r in [0.6, 0.99] {
            let c = part.copy().unwrap();
            match blend(&c, Blend::Round, &picks, &[r], &[], Corners::Filled) {
                Ok(_) => {
                    let (got, want) = (volume(&c), boss_rounded_top_then_foot(r, r));
                    assert!(c.check(CheckLevel::All).unwrap().is_valid(), "{r}");
                    assert!(rel(got, want) < 1e-7, "{r}: {got} {want}");
                }
                Err(Error::TooLarge {
                    size,
                    why: Some(RoomReason::BandsOverlap),
                    ..
                }) if r > 0.6 && (size - 0.5).abs() < 1e-9 => {}
                other => panic!("{r}: {other:?}"),
            }
        }
    }
}

/// At the wall's height the top's round takes the whole wall and the foot's lies on it, as on
/// a straight step: a closed body of the volume [`low_boss_round_volumes`] gives, the disc and
/// boss less the bore being pi*(20^2*10 + 10^2*1 - 6^2*11). A radius 0.00001 to either side may
/// build that body too, or be refused; neither may leave an open one.
#[test]
fn rounds_as_high_as_a_boss_wall_on_both_its_edges_close() {
    all_fixes();
    let (part, edges) = boss_on_disc();
    let base = std::f64::consts::PI * (4000.0 + 100.0 - 396.0);
    let (off, added) = low_boss_round_volumes(10.0);
    let want = base - off + added;
    for r in [0.999_99, 1.0, 1.000_01] {
        let c = part.copy().unwrap();
        match blend(&c, Blend::Round, &edges, &[r], &[], Corners::Filled) {
            Ok(_) => {
                assert!(c.check(CheckLevel::All).unwrap().is_valid(), "{r}");
                assert!(rel(volume(&c), want) < 1e-7, "{r}: {}", volume(&c));
            }
            Err(
                Error::NoRoom
                | Error::TooLarge {
                    why: Some(RoomReason::BandsOverlap),
                    ..
                },
            ) if (r - 1.0).abs() > 1e-9 => {}
            other => panic!("{r}: {other:?}"),
        }
    }
}

/// The volume of [`boss_on_disc`] with the boss's top edge rounded by `top`, then its foot by
/// `foot`, whose ball touches the floor and the top's round (it is too high for the wall left,
/// 1 - `top`, and the two contacts are on the round, not past it).
///
/// In the plane of the axis the top's ball centre is at (a, zc) = (10 - `top`, 1 - `top`), heights
/// from the floor. The foot's is `foot` up and `top` + `foot` from it, so at
/// q = a + sqrt((`top` + `foot`)^2 - (`foot` - zc)^2). The two circles touch at the height
/// zt = zc + (`foot` - zc) `top` / (`top` + `foot`). By discs, with
/// G(c, s, r, t) the integral of (c + s sqrt(r^2 - t^2))^2 from 0 to t:
/// - the top's round takes off pi (10^2 `top` - G(a, 1, `top`, `top`));
/// - the foot's adds pi times G(q, -1, `foot`, t) over its height, t from -`foot` to zt - `foot`,
///   less the boss's own 10^2 zc and G(a, 1, `top`, zt - zc) there.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn boss_rounded_top_then_foot(top: f64, foot: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let g = |c: f64, s: f64, r: f64, t: f64| {
        let chord = (r * r - t * t).max(0.0).sqrt();
        c * c * t + s * c * (t * chord + r * r * det::asin(t / r)) + r * r * t - t * t * t / 3.0
    };
    let (a, zc) = (10.0 - top, 1.0 - top);
    let reach = top + foot;
    let q = a + (reach * reach - (foot - zc) * (foot - zc)).sqrt();
    let zt = zc + (foot - zc) * top / reach;
    let off = 100.0 * top - g(a, 1.0, top, top);
    let added = g(q, -1.0, foot, zt - foot)
        - g(q, -1.0, foot, -foot)
        - 100.0 * zc
        - g(a, 1.0, top, zt - zc);
    pi * (4000.0 + 100.0 - 396.0 - off + added)
}

/// A boss 1 high with its top edge rounded, then its foot by more than the wall left between
/// them: the foot's ball rolls on past the wall onto the top's round, a thin torus.
#[test]
fn a_boss_foot_round_rolls_onto_the_round_above_it() {
    all_fixes();
    for (top, foot) in [(0.8, 0.5), (0.6, 0.6), (0.6, 0.7)] {
        let (part, edges) = boss_on_disc();
        blend(
            &part,
            Blend::Round,
            &edges[1..],
            &[top],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let at = [edge_at(&part, [0.0, -10.0, 10.0])];
        blend(&part, Blend::Round, &at, &[foot], &[], Corners::Filled).unwrap();
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        let (got, want) = (volume(&part), boss_rounded_top_then_foot(top, foot));
        assert!(rel(got, want) < 1e-7, "{top} {foot}: {got} {want}");
    }
}

/// [`boss_rounded_top_then_foot`] on a boss of radius 36.09 and height 1.946 on a plate 7.218
/// thick of radius 81.1827, no bore: a ring 35 times its tube. The same sections give, with
/// a = 36.09 - 0.7227 and zc = 1.946 - 0.7227, the volume 157533.690.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_wide_low_boss_foot_round_rolls_onto_the_round_above_it() {
    all_fixes();
    let (radius, height, top, foot) = (36.09, 1.946, 0.7227, 1.9);
    let plate = make_cylinder([0.0; 3], 81.1827, 7.218).unwrap();
    let boss = make_cylinder([0.0, 0.0, 7.218], radius, height).unwrap();
    let part = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
    let at = [edge_at(&part, [0.0, -radius, 7.218 + height])];
    blend(&part, Blend::Round, &at, &[top], &[], Corners::Filled).unwrap();
    let at = [edge_at(&part, [0.0, -radius, 7.218])];
    blend(&part, Blend::Round, &at, &[foot], &[], Corners::Filled).unwrap();
    assert!(part.check(CheckLevel::All).unwrap().is_valid());
    let pi = std::f64::consts::PI;
    let g = |c: f64, s: f64, r: f64, t: f64| {
        let chord = (r * r - t * t).max(0.0).sqrt();
        c * c * t + s * c * (t * chord + r * r * det::asin(t / r)) + r * r * t - t * t * t / 3.0
    };
    let (a, zc) = (radius - top, height - top);
    let reach = top + foot;
    let q = a + (reach * reach - (foot - zc) * (foot - zc)).sqrt();
    let zt = zc + (foot - zc) * top / reach;
    let off = radius * radius * top - g(a, 1.0, top, top);
    let added = g(q, -1.0, foot, zt - foot)
        - g(q, -1.0, foot, -foot)
        - radius * radius * zc
        - g(a, 1.0, top, zt - zc);
    let want = pi * (81.1827 * 81.1827 * 7.218 + radius * radius * height - off + added);
    assert!((want - 157_533.690).abs() < 1e-3, "{want}");
    let got = volume(&part);
    assert!(rel(got, want) < 1e-7, "{got} {want}");
}

/// What rounding the top edge of a boss of radius `radius` and height `height` by `top`, then
/// its foot by `foot` onto that round, adds to the volume, over pi: the sections of
/// [`boss_rounded_top_then_foot`], with a = `radius` - `top` and zc = `height` - `top`.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn low_boss_rounds_change(radius: f64, height: f64, top: f64, foot: f64) -> f64 {
    let g = |c: f64, s: f64, r: f64, t: f64| {
        let chord = (r * r - t * t).max(0.0).sqrt();
        c * c * t + s * c * (t * chord + r * r * det::asin(t / r)) + r * r * t - t * t * t / 3.0
    };
    let (a, zc) = (radius - top, height - top);
    let reach = top + foot;
    let q = a + (reach * reach - (foot - zc) * (foot - zc)).sqrt();
    let zt = zc + (foot - zc) * top / reach;
    let off = radius * radius * top - g(a, 1.0, top, top);
    let added = g(q, -1.0, foot, zt - foot)
        - g(q, -1.0, foot, -foot)
        - radius * radius * zc
        - g(a, 1.0, top, zt - zc);
    added - off
}

/// A boss's foot rounded by more than the boss is high, after its top edge: the ball touches
/// the line of the boss wall above the wall's end, and rolls on the top's round (SolidCraft
/// #37515). The boss of radius 10, 1 high, on a disc r 20, 10 high: 12913.305. The wide boss
/// of radius 36.09, 1.946 high, on a disc r 81.1827, 7.218 thick: 157550.264.
#[test]
fn a_foot_round_taller_than_its_boss_rolls_onto_the_round_above_it() {
    all_fixes();
    let pi = std::f64::consts::PI;
    for (disc, thick, radius, height, top, foot, volume_wanted) in [
        (20.0, 10.0, 10.0, 1.0, 0.2, 2.5, 12_913.305),
        (81.1827, 7.218, 36.09, 1.946, 0.7227, 2.07, 157_550.264),
    ] {
        let plate = make_cylinder([0.0; 3], disc, thick).unwrap();
        let boss = make_cylinder([0.0, 0.0, thick], radius, height).unwrap();
        let part = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
        let at = [edge_at(&part, [0.0, -radius, thick + height])];
        blend(&part, Blend::Round, &at, &[top], &[], Corners::Filled).unwrap();
        let at = [edge_at(&part, [0.0, -radius, thick])];
        blend(&part, Blend::Round, &at, &[foot], &[], Corners::Filled).unwrap();
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        let want = pi
            * (disc * disc * thick
                + radius * radius * height
                + low_boss_rounds_change(radius, height, top, foot));
        assert!((want - volume_wanted).abs() < 1e-3, "{want}");
        let got = volume(&part);
        assert!(rel(got, want) < 1e-7, "{radius}: {got} {want}");
    }
}

/// A boss's foot rounded by more than the wall left under its top edge's round builds the same
/// wherever the boss's cylinder starts, at its foot or at its far end, on the plate or hanging
/// under it (SolidCraft #43033: a cylinder ending at the foot was refused). A boss of radius 10, 5
/// high, on a plate 40 by 40 by 10, its outer edge rounded by 2, then its foot; a foot round of 4
/// gives 17734.396 from the sections of [`boss_rounded_top_then_foot`].
#[test]
fn a_foot_round_rolls_onto_the_round_above_it_from_either_end_of_the_wall() {
    all_fixes();
    for foot_round in [3.1, 4.0, 4.9] {
        for hangs_under in [false, true] {
            for starts_at_foot in [true, false] {
                check_boss_on_plate(foot_round, hangs_under, starts_at_foot);
            }
        }
    }
}

/// Builds the part of the test above and checks its volume.
fn check_boss_on_plate(foot_round: f64, hangs_under: bool, starts_at_foot: bool) {
    let case = format!("foot {foot_round}, under {hangs_under}, from its foot {starts_at_foot}");
    let pi = std::f64::consts::PI;
    let radius = 10.0;
    let height = 5.0;
    let outer_round = 2.0;
    let plate_thickness = 10.0;

    let foot_z = if hangs_under { 0.0 } else { plate_thickness };
    let outer_z = if hangs_under {
        -height
    } else {
        plate_thickness + height
    };
    let lowest_z = f64::min(foot_z, outer_z);

    let plate = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, plate_thickness]).unwrap();
    // a cylinder starts at its lower end, unless it is turned over in place
    let boss = make_cylinder([0.0, 0.0, lowest_z], radius, height).unwrap();
    let foot_is_lower_end = !hangs_under;
    if starts_at_foot != foot_is_lower_end {
        let middle = [0.0, 0.0, lowest_z + height / 2.0];
        let turn_over = rotation(middle, [1.0, 0.0, 0.0], pi).unwrap();
        boss.transform(&turn_over).unwrap();
    }
    let part = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();

    let outer_edge = [edge_at(&part, [0.0, -radius, outer_z])];
    blend(
        &part,
        Blend::Round,
        &outer_edge,
        &[outer_round],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let foot_edge = [edge_at(&part, [0.0, -radius, foot_z])];
    blend(
        &part,
        Blend::Round,
        &foot_edge,
        &[foot_round],
        &[],
        Corners::Filled,
    )
    .unwrap_or_else(|e| panic!("{case}: {e:?}"));
    assert!(part.check(CheckLevel::All).unwrap().is_valid(), "{case}");

    let plate_volume = 40.0 * 40.0 * plate_thickness;
    let boss_volume = pi * radius * radius * height;
    let rounds_volume = pi * low_boss_rounds_change(radius, height, outer_round, foot_round);
    let want = plate_volume + boss_volume + rounds_volume;
    if foot_round == 4.0 {
        assert!((want - 17_734.396).abs() < 1e-3, "{want}");
    }
    let got = volume(&part);
    assert!(rel(got, want) < 1e-7, "{case}: {got} {want}");
}

/// A low boss's foot rounded by more than the boss is high rolls onto its top's round, a thin
/// torus (SolidCraft #37515, #43033): a boss of radius 10.538, 0.4748 high, on a disc r 20, 5
/// thick, its top rounded by 0.178, then its foot by 0.7084. The ball touches the top's round at
/// 0.2968 + 0.178 (0.7084 - 0.2968) / 0.8864 = 0.3795 above the plate, under the boss's top, so
/// the round exists: 6452.482551 by [`low_boss_rounds_change`]'s sections.
#[test]
fn a_foot_round_past_its_low_boss_rolls_onto_the_round_above_it() {
    all_fixes();
    let pi = std::f64::consts::PI;
    let disc_radius = 20.0;
    let disc_thickness = 5.0;
    let radius = 10.538;
    let height = 0.4748;
    let top_round = 0.178;
    let foot_round = 0.7084;

    let disc = make_cylinder([0.0; 3], disc_radius, disc_thickness).unwrap();
    let boss = make_cylinder([0.0, 0.0, disc_thickness], radius, height).unwrap();
    let part = boolean(disc, boss, BooleanOp::Union).unwrap().unwrap();

    let top_edge = [edge_at(&part, [0.0, -radius, disc_thickness + height])];
    blend(
        &part,
        Blend::Round,
        &top_edge,
        &[top_round],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let foot_edge = [edge_at(&part, [0.0, -radius, disc_thickness])];
    blend(
        &part,
        Blend::Round,
        &foot_edge,
        &[foot_round],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(part.check(CheckLevel::All).unwrap().is_valid());

    let disc_volume = pi * disc_radius * disc_radius * disc_thickness;
    let boss_volume = pi * radius * radius * height;
    let rounds_volume = pi * low_boss_rounds_change(radius, height, top_round, foot_round);
    let want = disc_volume + boss_volume + rounds_volume;
    assert!((want - 6_452.482_551).abs() < 1e-5, "{want}");
    let got = volume(&part);
    assert!(rel(got, want) < 1e-7, "{got} {want}");
}

/// SolidCraft #19967's block, 5 tall: a tangent chain (the wall x = 4.5 and the arc r 4.5 on to
/// `P`) and the V edge from `Q` to the origin, with a 0.687 wall `PQ` between them, and the
/// mirror image on the left. Returns the part and the bottom edges of the chain and of the V.
fn notched_arc_block() -> (Body, [usize; 3]) {
    let p: [f64; 2] = [3.995_872_981_732_775, 2.069_540_797_824_006];
    let q = [3.325_878_449_210_181, 2.222_280_932_078_408_7];
    // the arc's sweep, from (4.5, 0) to `P`
    let tp = 0.477_880_275_986_251_27;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let arc = |start: f64| Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 4.5,
        start,
        end: start + tp,
    };
    let profile = vec![
        line([2.5, -5.0], [2.5, -4.0]),
        line([2.5, -4.0], [3.7, -2.8]),
        line([3.7, -2.8], [4.5, -2.8]),
        line([4.5, -2.8], [4.5, 0.0]),
        arc(0.0),
        line(p, q),
        line(q, [0.0, 0.0]),
        line([0.0, 0.0], [-q[0], q[1]]),
        line([-q[0], q[1]], [-p[0], p[1]]),
        arc(core::f64::consts::PI - tp),
        line([-4.5, 0.0], [-4.5, -2.8]),
        line([-4.5, -2.8], [-3.7, -2.8]),
        line([-3.7, -2.8], [-2.5, -4.0]),
        line([-2.5, -4.0], [-2.5, -5.0]),
        line([-2.5, -5.0], [2.5, -5.0]),
    ];
    let part = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        5.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let edges = [
        [4.5, -1.4, 0.0],
        [4.372_152_125_543_98, 1.065_028_540_040_715, 0.0],
        [2.660_702_759_368_145, 1.777_824_745_662_727, 0.0],
    ]
    .map(|at| edge_at(&part, at));
    (part, edges)
}

/// SolidCraft #19967 case 4: chamfering the chain and the V edge of [`notched_arc_block`] in
/// one feature. From about 0.26 the V's band, near its end `Q`, runs inside the arc's near its
/// end `P`, and the arc's inside the V's: no corner trims them, as the wall `PQ` between them
/// is not chamfered. Each chamfer's edge stays whole while the other is cut, so the two built
/// one after the other, in either order, take off what both do, and one feature gives that body.
#[test]
fn chamfers_overlapping_near_free_ends_build_as_two_features_do() {
    all_fixes();
    let chamfer = |b: &Body, edges: &[usize], d: f64| {
        blend(b, Blend::Chamfer, edges, &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{edges:?} at {d}: {e:?}"));
    };
    let v_at = [2.660_702_759_368_145, 1.777_824_745_662_727, 0.0];
    let chain_at = [
        [4.5, -1.4, 0.0],
        [4.372_152_125_543_98, 1.065_028_540_040_715, 0.0],
    ];
    for d in [0.25, 0.4, 0.5] {
        let (part, [wall, arc, v]) = notched_arc_block();
        let one = part.copy().unwrap();
        chamfer(&one, &[wall, arc, v], d);
        assert!(one.check(CheckLevel::All).unwrap().is_valid(), "{d}");
        // the chain first, then the V on what it left
        let chain_first = part.copy().unwrap();
        chamfer(&chain_first, &[wall, arc], d);
        let v_then = edge_at(&chain_first, v_at);
        chamfer(&chain_first, &[v_then], d);
        assert!(
            rel(volume(&chain_first), volume(&one)) < 1e-10,
            "{d}: {} against {}",
            volume(&chain_first),
            volume(&one)
        );
        assert_eq!(chain_first.counts().unwrap(), one.counts().unwrap(), "{d}");
        // and the other way round, below the size at which the V's bevel reaches `P`
        if d < 0.49 {
            let v_first = part.copy().unwrap();
            chamfer(&v_first, &[v], d);
            let then = chain_at.map(|at| edge_at(&v_first, at));
            chamfer(&v_first, &then, d);
            assert!(
                rel(volume(&v_first), volume(&one)) < 1e-10,
                "{d}: {} against {}",
                volume(&v_first),
                volume(&one)
            );
        }
    }
    // rounds are refused there as before
    let (part, [wall, arc, v]) = notched_arc_block();
    match blend(
        &part,
        Blend::Round,
        &[wall, arc, v],
        &[0.4],
        &[],
        Corners::Filled,
    ) {
        Err(Error::TooLarge {
            why: Some(RoomReason::BandsOverlap),
            ..
        }) => {}
        other => panic!("round 0.4: {other:?}"),
    }
    // and a chamfer whose turns would cut into each other's edges
    let refused = blend(
        &part,
        Blend::Chamfer,
        &[wall, arc, v],
        &[1.2],
        &[],
        Corners::Filled,
    );
    assert!(
        matches!(refused, Err(Error::TooLarge { .. } | Error::NoRoom)),
        "chamfer 1.2 refused as too large"
    );
}

/// A plate with a boss of radius `large` about (0, 0) and one of radius `small` about `at`, both
/// 10 high, their seams 35 degrees from +X.
#[allow(clippy::disallowed_methods)] // the test's input, not ops computing geometry
fn two_bosses(large: f64, small: f64, at: [f64; 2]) -> Body {
    let mut b = make_box([-40.0, -40.0, 0.0], [80.0, 80.0, 20.0]).unwrap();
    for ([x, y], r) in [([0.0; 2], large), (at, small)] {
        let boss = make_cylinder([0.0; 3], r, 10.0).unwrap();
        boss.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], 35.0_f64.to_radians()).unwrap())
            .unwrap();
        boss.transform(&translation([x, y, 20.0]).unwrap()).unwrap();
        b = boolean(b, boss, BooleanOp::Union).unwrap().unwrap();
    }
    b
}

/// What a round of radius `r` adds at the foot of [`two_bosses`]' larger one, the smaller one
/// `apart` from it: at each height the ring between the boss and the round less its part inside
/// the smaller one, by Simpson's rule.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn foot_round_volume(large: f64, small: f64, apart: f64, r: f64) -> f64 {
    let half = |a: f64, b: f64| {
        let turn: f64 = (apart * apart + a * a - b * b) / (2.0 * apart * a);
        let turn = det::acos(turn.clamp(-1.0, 1.0));
        a * a * (turn - 0.5 * det::sin(2.0 * turn))
    };
    let free = |a: f64| std::f64::consts::PI * a * a - half(a, small) - half(small, a);
    // in t, the height r t^2: the round's section starts level with the plate
    let n = 4000;
    let sum: f64 = (0..=n)
        .map(|i| {
            let t = f64::from(i) / f64::from(n);
            let z = r * t * t;
            let weight = match i {
                i if i == 0 || i == n => 1.0,
                i if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            let out = large + r - (z * (2.0 * r - z)).sqrt();
            weight * (free(out) - free(large)) * 2.0 * r * t
        })
        .sum();
    sum / (3.0 * f64::from(n))
}

/// The round at a boss's foot that just reaches the far side of a smaller boss sunk into it, so
/// that its foot circle touches the smaller one's. The two circles meet in that point alone: they
/// are no boundary the round and the wall share, and the trace of the round across the wall does
/// not end there.
#[test]
#[allow(clippy::disallowed_methods)] // the test's input, not ops computing geometry
fn a_foot_round_that_just_reaches_the_far_side_of_the_boss_beside_it_builds() {
    all_fixes();
    let mut failed = Vec::new();
    for (large, small, apart) in [(8.0, 3.0, 6.0), (10.0, 4.0, 7.0), (9.0, 4.0, 6.5)] {
        let r = apart + small - large;
        let want = foot_round_volume(large, small, apart, r);
        for [x, y] in [
            [0.0, 1.0],
            [-1.0, 0.0],
            [0.0, -1.0],
            [-0.8, 0.6],
            [0.8, -0.6],
        ] {
            let b = two_bosses(large, small, [x * apart, y * apart]);
            let before = volume(&b);
            let foot = edge_at(&b, [-x * large, -y * large, 20.0]);
            let edges = tangent_chain(&b, None, &[foot], &[], 2.0_f64.to_radians())
                .unwrap()
                .members;
            let got = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled);
            match got.map(|_| volume(&b) - before) {
                Ok(added) if (added - want).abs() < 1e-3 => {
                    assert!(b.check(CheckLevel::All).unwrap().is_valid());
                }
                other => failed.push(format!("{small} at {x}, {y}: {other:?} for {want}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Four square spherical caps of R30 spheres centred 20 below their 20 x 20 squares, at
/// (0, 0), (20, 0), (0, 20) and (20, 20), joined at their sides. The valleys run along
/// x = 10 and y = 10 and meet at one vertex.
fn four_spherical_caps() -> Body {
    let cap = |x, y| {
        let sphere = make_sphere([x, y, -20.0], 30.0).unwrap();
        let box_ = make_box([x - 10.0, y - 10.0, 0.0], [20.0; 3]).unwrap();
        boolean(sphere, box_, BooleanOp::Intersect)
            .unwrap()
            .unwrap()
    };
    let row = |y| {
        boolean(cap(0.0, y), cap(20.0, y), BooleanOp::Union)
            .unwrap()
            .unwrap()
    };
    let body = boolean(row(0.0), row(20.0), BooleanOp::Union)
        .unwrap()
        .unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    body
}

/// The valley edges of [`four_spherical_caps`] picked at these stations: the x = 10 arm
/// at y = -5, 5, 15 and 25, then the y = 10 arm at x = -5, 5, 15 and 25. Each arm is
/// split at a meridian, so the eight stations are eight distinct edge pieces.
fn valley_edges(body: &Body, x_arm: &[f64], y_arm: &[f64]) -> Vec<usize> {
    // At these stations, the perpendicular distance to either sphere centre is sqrt(125)
    // in the XY plane. The shared edge lies on the upper hemisphere of both spheres.
    let z = det::sqrt(30.0 * 30.0 - 125.0) - 20.0;
    let mut edges: Vec<usize> = x_arm
        .iter()
        .map(|&y| edge_at(body, [10.0, y, z]))
        .chain(y_arm.iter().map(|&x| edge_at(body, [x, 10.0, z])))
        .collect();
    edges.sort_unstable();
    assert!(edges.windows(2).all(|pair| pair[0] != pair[1]));
    edges
}

const ARM: [f64; 4] = [-5.0, 5.0, 15.0, 25.0];

/// Four square spherical caps joined at their sides. The valleys meet at one vertex.
/// Each arm is split at a meridian, so all eight edge pieces are picked.
#[test]
fn a_round_builds_at_the_crossing_of_spherical_valleys() {
    all_fixes();
    let body = four_spherical_caps();
    let edges = valley_edges(&body, &ARM, &ARM);

    let made = blend(&body, Blend::Round, &edges, &[1.0], &[], Corners::Filled)
        .unwrap_or_else(|error| panic!("{error:?}: {:?}", session::take_failure_detail()));
    assert_eq!(made.dropped, vec![false; edges.len()]);
    assert_eq!(body.solid_count().unwrap(), 1);
    assert!(body.check(CheckLevel::All).unwrap().is_valid());

    let brep = body.kernel();
    assert_eq!(brep.face_list().len(), 19);
    assert_eq!(brep.edge_list().len(), 55);
    assert_eq!(brep.vertex_list().len(), 38);
    // Inside and outside of one closed solid.
    assert_eq!(brep.shells().len(), 2);

    // The corner ball touches the four caps externally. Their R31 offsets meet above the
    // crossing at (10, 10, sqrt(31² - 10² - 10²) - 20). Its four contacts bound two triangles.
    let centre = Vec3::new(10.0, 10.0, det::sqrt(31.0 * 31.0 - 200.0) - 20.0);
    let mut corner_faces = 0;
    for &face in brep.face_list() {
        let surface = brep.face(face).unwrap().surface.as_ref().unwrap();
        let Some(BlendRef::Corner { corner, .. }) = surface.procedural_blend() else {
            continue;
        };
        let Some(patch) = corner.as_ball() else {
            continue;
        };
        assert_eq!(patch.radius(), 1.0);
        let actual = patch.centre();
        assert!((actual.x - centre.x).abs() < 1e-8);
        assert!((actual.y - centre.y).abs() < 1e-8);
        assert!((actual.z - centre.z).abs() < 1e-8);
        corner_faces += 1;
    }
    assert_eq!(corner_faces, 2);
}

/// SolidCraft #35578: on a 30 × 25 × 15 mm box with a 2 mm chamfer along `(0, y, 0)`, filleting
/// the two edges that meet that chamfer at the origin corner — `(0, 0, z)` and `(x, 0, 0)` — at
/// radius 2 mm (equal to the chamfer distance) puts each blend's rail right along the other's
/// end section (`x = 2` and `z = 2` on `y = 0`). Nearby radii (1.9, 1.99, 2.01, 2.1) were
/// refused with `BandsOverlap`, while `r = 2.0` slipped between the interior-band and past-end
/// checks and built an open body. At `r = 1.0` both bands meet cleanly and close.
#[test]
fn rounds_meeting_chamfer_of_equal_size_do_not_build_open_body() {
    all_fixes();
    let base = make_box([0.0, 0.0, 0.0], [30.0, 25.0, 15.0]).unwrap();
    let chamfer_edge = edge_at(&base, [0.0, 12.5, 0.0]);
    blend(
        &base,
        Blend::Chamfer,
        &[chamfer_edge],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(base.check(CheckLevel::All).unwrap().is_valid());

    let upright = edge_at(&base, [0.0, 0.0, 8.5]);
    let bottom = edge_at(&base, [16.0, 0.0, 0.0]);

    // Radius 1 fits cleanly and builds a closed valid solid.
    let small = base.copy().unwrap();
    blend(
        &small,
        Blend::Round,
        &[upright, bottom],
        &[1.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(small.solid_count().unwrap(), 1);
    assert!(small.check(CheckLevel::All).unwrap().is_valid());

    // Either edge filleted alone at radius 2 still builds a valid closed solid.
    for edge in [upright, bottom] {
        let single = base.copy().unwrap();
        blend(&single, Blend::Round, &[edge], &[2.0], &[], Corners::Filled).unwrap();
        assert_eq!(single.solid_count().unwrap(), 1);
        assert!(single.check(CheckLevel::All).unwrap().is_valid());
    }

    // Both edges together at radius 2.0 (equal to the 2 mm chamfer) now enter `crossing_in_turns`
    // and build a valid closed mitred solid rather than failing with `Err(NotSolid)`.
    // Exact analytical volume:
    //   box - chamfer = 30*25*15 - 2*25 = 11200
    //   straight edges (13 + 28 = 41 mm of r = 2 quarter-round) = 41 * 4 * (1 - pi/4)
    //   corner triangle {0<=x,z<=2, x+z>=2} mitred on x=z (u = 2-x, v = 2-z, u+v <= 2,
    //   depth = 2 - sqrt(4 - max(u,v)^2)):
    //     2 * (int_0^1 v*(2 - sqrt(4-v^2)) dv + int_1^2 (2-v)*(2 - sqrt(4-v^2)) dv)
    //     = 6*sqrt(3) - 4/3 - 8*pi/3
    let exact_r2 = 11200.0
        - 164.0 * (1.0 - std::f64::consts::FRAC_PI_4)
        - (6.0 * det::sqrt(3.0) - 4.0 / 3.0 - 8.0 * std::f64::consts::PI / 3.0);
    let at_two = base.copy().unwrap();
    let made = blend(
        &at_two,
        Blend::Round,
        &[upright, bottom],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(made.dropped, vec![false, false]);
    assert_eq!(at_two.solid_count().unwrap(), 1);
    assert!(at_two.check(CheckLevel::All).unwrap().is_valid());
    let vol = at_two.volume(1e-7).unwrap();
    assert!(
        (vol - exact_r2).abs() < 1e-4,
        "r=2.0 volume {vol} vs exact {exact_r2}"
    );

    // Nearby radii (including within solver tolerance on either side of 2.0) either build a
    // valid closed solid or refuse cleanly with `BandsOverlap`, never failing with `NotSolid`.
    for r in [1.9, 1.99, 2.0 - 1e-6, 2.0 + 1e-6, 2.01, 2.1] {
        let copy = base.copy().unwrap();
        match blend(
            &copy,
            Blend::Round,
            &[upright, bottom],
            &[r],
            &[],
            Corners::Filled,
        ) {
            Ok(_) => {
                assert_eq!(
                    copy.solid_count().unwrap(),
                    1,
                    "r={r}: expected 1 closed solid"
                );
                assert!(
                    copy.check(CheckLevel::All).unwrap().is_valid(),
                    "r={r}: built body must be valid"
                );
            }
            Err(Error::TooLarge {
                why: Some(RoomReason::BandsOverlap),
                ..
            }) => {}
            other => {
                panic!("r={r}: expected valid closed solid or BandsOverlap refusal, got {other:?}")
            }
        }
    }
}

/// The radii and picks of #33159 that #33593 left out, on the caps of
/// [`a_round_builds_at_the_crossing_of_spherical_valleys`]: all eight pieces at r 0.5 and
/// r 4 meet in one ball on the shared offset centre, the issue's partial pick builds (the
/// whole x = 10 arm and the y = 10 arm's half at x < 10: five edges on the issue's design,
/// six pieces here, where each arm is split at a meridian), and each arm alone builds, the
/// two arms adding the same volume by symmetry.
#[test]
fn rounds_at_the_crossing_of_spherical_valleys_build_at_other_radii_and_picks() {
    all_fixes();
    let base = volume(&four_spherical_caps());
    // The round fills the valley, so it adds volume. The arguments are stations on the arms.
    let added = |x_arm: &[f64], y_arm: &[f64], r: f64| {
        let body = four_spherical_caps();
        let edges = valley_edges(&body, x_arm, y_arm);
        let made = blend(&body, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap_or_else(
            |error| panic!("r {r}: {error:?}: {:?}", session::take_failure_detail()),
        );
        assert_eq!(made.dropped, vec![false; edges.len()], "r {r}");
        assert_eq!(body.solid_count().unwrap(), 1, "r {r}");
        assert!(body.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let grown = volume(&body) - base;
        (body, grown)
    };

    let mut grown_by_radius = Vec::new();
    for r in [0.5, 4.0] {
        let (body, grown) = added(&ARM, &ARM, r);
        assert!(grown > 0.0, "r {r}: {grown}");
        // The four caps' R(30 + r) offsets meet above the crossing.
        let centre = Vec3::new(
            10.0,
            10.0,
            det::sqrt((30.0 + r) * (30.0 + r) - 200.0) - 20.0,
        );
        let brep = body.kernel();
        let mut balls = 0;
        for &face in brep.face_list() {
            let surface = brep.face(face).unwrap().surface.as_ref().unwrap();
            let Some(BlendRef::Corner { corner, .. }) = surface.procedural_blend() else {
                continue;
            };
            let Some(patch) = corner.as_ball() else {
                continue;
            };
            assert_eq!(patch.radius(), r);
            let actual = patch.centre();
            assert!((actual.x - centre.x).abs() < 1e-8, "r {r}: {actual:?}");
            assert!((actual.y - centre.y).abs() < 1e-8, "r {r}: {actual:?}");
            assert!((actual.z - centre.z).abs() < 1e-8, "r {r}: {actual:?}");
            balls += 1;
        }
        assert_eq!(balls, 2, "r {r}");
        grown_by_radius.push(grown);
    }

    let (_, x_arm_and_left_half) = added(&ARM, &ARM[..2], 1.0);
    let (_, x_arm) = added(&ARM, &[], 1.0);
    let (_, y_arm) = added(&[], &ARM, 1.0);
    let (_, all) = added(&ARM, &ARM, 1.0);
    assert!(rel(x_arm, y_arm) < 1e-9, "{x_arm} against {y_arm}");
    assert!(
        x_arm < x_arm_and_left_half && x_arm_and_left_half < all,
        "{x_arm} < {x_arm_and_left_half} < {all}"
    );
    // A larger ball fills more of the valley.
    assert!(
        grown_by_radius[0] < all && all < grown_by_radius[1],
        "{grown_by_radius:?} around {all}"
    );
}

/// Two rounds that meet where the edge turns by a fraction of a degree, just where the flat top runs
/// on into the round (radius 2) of the bar's end: the side wall turns there, to run
/// `rise` out or in over the last 2 (0.0035 is a tenth of a degree, 0.105 three). The two
/// rounds are tangent to the top, and so to each other, where their shared edge starts, and two
/// curves of their intersection cross at that point: the trace left along the top, and the round
/// was refused ("failure to calculate intersection of two fillet surfaces"). Along the straight
/// top the round takes `(1 - pi / 4) r^2` by the mm, and about that over the corner. Larger rounds at
/// the larger turns reach the seam of the side's two walls further apart than the tolerance, and are
/// refused for that.
#[test]
fn rounds_meet_at_a_slight_turn_where_the_top_bends_into_a_round() {
    all_fixes();
    let (all, small) = ([0.02, 0.1, 0.3, 1.0], [0.02, 0.1]);
    for (rise, rounds) in [
        (-0.035, &small[..]),
        (-0.0105, &all[..]),
        (0.0, &all[..]),
        (0.0035, &all[..]),
        (0.0105, &all[..]),
        (0.035, &small[..]),
        (0.105, &small[..1]),
    ] {
        let p = [
            [-20.0, 0.0],
            [-2.0, 0.0],
            [0.0, rise],
            [0.0, 15.0],
            [-20.0, 15.0],
        ];
        let sides: Vec<Curve> = (0..5)
            .map(|i| {
                let ([ax, ay], [bx, by]) = (p[i], p[(i + 1) % 5]);
                Curve::Line {
                    start: [ax, ay, 0.0],
                    end: [bx, by, 0.0],
                }
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let before = extrude(&sides, up, 8.0, 0.0, DraftCorner::Curvature, true).unwrap();
        let end = edge_at(&before, [0.0, 10.0, 8.0]);
        blend(&before, Blend::Round, &[end], &[2.0], &[], Corners::Filled).unwrap();
        for &r in rounds {
            let what = format!("rise {rise}, round {r}");
            let after = before.copy().unwrap();
            let top = edge_at(&after, [-10.0, 0.0, 8.0]);
            let chain = tangent_chain(&after, None, &[top], &[], 0.17).unwrap();
            assert_eq!(chain.members.len(), 3, "{what}: the chain");
            let radii = [r; 3];
            blend(
                &after,
                Blend::Round,
                &chain.members,
                &radii,
                &[],
                Corners::Filled,
            )
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            let within = |b: &Body, x: f64, length: f64| {
                let slab = make_box([x, -2.0, 4.0], [length, 8.0, 5.0]).unwrap();
                let b = b.copy().unwrap();
                let part = boolean(b, slab, BooleanOp::Intersect);
                part.unwrap().unwrap().volume(1e-12).unwrap()
            };
            let by_mm = (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
            let taken = |x, length| within(&before, x, length) - within(&after, x, length);
            let along = taken(-15.0, 10.0);
            assert!(
                (along - 10.0 * by_mm).abs() < 1e-7,
                "{what}: {along} along the top"
            );
            let corner = taken(-2.25, 0.5);
            let want = 0.5 * by_mm;
            assert!(
                (corner - want).abs() < 0.06 * want,
                "{what}: {corner}, not about {want}"
            );
        }
    }
}

/// While a caller only searches for a size that fits, a size is not tried one side first: the
/// wall's height, which builds when it is asked for, is refused there as too large, at once.
#[test]
fn a_size_search_does_not_round_a_boss_wall_one_side_first() {
    all_fixes();
    let (part, edges) = boss_on_disc();
    for r in [0.6, 1.0] {
        let c = part.copy().unwrap();
        let _ = attempts::take_jsonl();
        let refused = with_estimated_sizes(|| {
            blend(&c, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap_err()
        });
        let log = attempts::take_jsonl();
        assert!(
            matches!(refused, Error::TooLarge { .. }),
            "{r}: {refused:?}"
        );
        assert!(!log.contains("_first_in_turns"), "{r}");
    }
}

/// Bar 90 x 9 x 10, with the X-axis ring spanning x = 50..62.
/// Work in the ring's YZ section, with its centre translated to (0, 0).
/// Its outer circle has R = 25, the bar top is z = 5, its near side y = 23.5.
/// The unrounded union is the bar plus the annulus minus their overlap:
/// 90*9*10 + 12*pi*(25^2-20^2)
/// - 12*(5*sqrt(25^2-5^2) + 25^2*asin(5/25) - 10*23.5).
fn bar_with_near_ring_foot() -> Body {
    built(|k| {
        let outer = create_cylinder(k, Vec3::ZERO, 25.0, 12.0)?;
        let inner = create_cylinder(k, Vec3::new(0.0, 0.0, -1.0), 20.0, 14.0)?;
        let mut ring = boolean_difference(k, outer, inner)?;
        api_rotate(
            k,
            Some(TransformObject::Brep(&mut ring)),
            Vec3::ZERO,
            Vec3::new(0.0, 1.0, 0.0),
            90.0,
        )?;
        api_translate(
            k,
            Some(TransformObject::Brep(&mut ring)),
            Vec3::new(50.0, -23.5, 0.0),
        )?;
        let bar = create_box(k, Vec3::new(0.0, 0.0, -5.0), 90.0, 9.0, 10.0)?;
        boolean_union(k, bar, ring)
    })
}

/// The convex section removes a square minus a quadrant:
/// (1-pi/4)*r^2 per mm along x = 0..50.
///
/// For the concave cove let P=(a,5) be the original circle/top intersection,
/// a=sqrt(R^2-25). Its centre Q=(b,h), h=5+r, lies R+r from the ring centre,
/// so b=sqrt((R+r)^2-h^2). Its plane contact is U=(b,5) and circle contact
/// T=R*Q/(R+r). Write theta0=asin(5/R), theta1=asin(h/(R+r)).
/// The added area is bounded by P->U (line), U->T (clockwise cove arc),
/// T->P (clockwise ring arc). Integrating (y dz-z dy)/2 gives:
/// [-5(b-a) + b(Tz-5)-h(Ty-b) + r^2(theta1-pi/2)
///  + R^2(theta0-theta1)]/2. Multiply by the ring's 12 mm length.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn near_ring_round_volumes(r: f64) -> (f64, f64, f64) {
    let pi = std::f64::consts::PI;
    let a = (25.0_f64 * 25.0 - 25.0).sqrt();
    let base = 90.0 * 9.0 * 10.0 + 12.0 * pi * (25.0 * 25.0 - 20.0 * 20.0)
        - 12.0 * (5.0 * a + 25.0 * 25.0 * det::asin(5.0 / 25.0) - 10.0 * 23.5);
    let h = 5.0 + r;
    let b = ((25.0 + r) * (25.0 + r) - h * h).sqrt();
    let ty = 25.0 * b / (25.0 + r);
    let tz = 25.0 * h / (25.0 + r);
    let theta0 = det::asin(5.0 / 25.0);
    let theta1 = det::asin(h / (25.0 + r));
    let cove = 12.0
        * 0.5
        * (-5.0 * (b - a) + b * (tz - 5.0) - h * (ty - b)
            + r * r * (theta1 - pi / 2.0)
            + 25.0 * 25.0 * (theta0 - theta1));
    (base, cove, 50.0 * (1.0 - pi / 4.0) * r * r)
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn near_ring_foot_and_bar_round_in_both_pick_orders() {
    all_fixes();
    let part = bar_with_near_ring_foot();
    let a = (25.0_f64 * 25.0 - 25.0).sqrt() - 23.5;
    let picks = [
        edge_at(&part, [25.0, 0.0, 5.0]),
        edge_at(&part, [56.0, a, 5.0]),
    ];
    for r in [3.0, 1.1, 0.9] {
        let (base, cove, removed) = near_ring_round_volumes(r);
        assert!(rel(volume(&part), base) < 1e-7);
        let mut volumes = Vec::new();
        for edges in [picks, [picks[1], picks[0]]] {
            let out = part.copy().unwrap();
            let _ = attempts::take_jsonl();
            blend(&out, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
            let log = attempts::take_jsonl();
            if r == 0.9 {
                assert!(!log.contains("ops.blend.concave_first_in_turns"));
            }
            let got = volume(&out);
            assert!(rel(got, base + cove - removed) < 1e-7, "r={r}: {got}");
            volumes.push(got);
        }
        assert!(rel(volumes[0], volumes[1]) < 1e-10);
    }
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn near_ring_foot_and_bar_round_alone_keep_their_volumes() {
    all_fixes();
    let part = bar_with_near_ring_foot();
    let a = (25.0_f64 * 25.0 - 25.0).sqrt() - 23.5;
    let picks = [
        edge_at(&part, [25.0, 0.0, 5.0]),
        edge_at(&part, [56.0, a, 5.0]),
    ];
    for r in [3.0, 1.1, 0.9] {
        let (base, cove, removed) = near_ring_round_volumes(r);
        for (edge, want) in [(picks[0], base - removed), (picks[1], base + cove)] {
            let out = part.copy().unwrap();
            blend(&out, Blend::Round, &[edge], &[r], &[], Corners::Filled).unwrap();
            assert!(rel(volume(&out), want) < 1e-7);
        }
    }
}

/// The ring's foot and the bar's edge again, with a 3 mm hole through the bar at (10, 4). A round
/// of the edge wider than 2.5 runs across it, and the two were refused together (a contact line
/// leaves the face it rolls on) where one after the other built. The hole takes pi*1.5^2*10, less
/// what the round has already taken there: chord 2*sqrt(1.5^2-(y-4)^2) times the height
/// r-sqrt(r^2-(r-y)^2) over y = 2.5..r.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn near_ring_foot_and_bar_round_across_a_hole_in_both_pick_orders() {
    all_fixes();
    let hole = built(|k| create_cylinder(k, Vec3::new(10.0, 4.0, -8.0), 1.5, 16.0));
    let part = boolean(bar_with_near_ring_foot(), hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let a = (25.0_f64 * 25.0 - 25.0).sqrt() - 23.5;
    let picks = [
        edge_at(&part, [25.0, 0.0, 5.0]),
        edge_at(&part, [56.0, a, 5.0]),
    ];
    for r in [2.4, 2.6, 3.0, 3.5] {
        let (base, cove, removed) = near_ring_round_volumes(r);
        // y = 2.5 + t^2 takes the square root's end out of the integral; Simpson's rule in t
        let (n, end) = (4096, (r - 2.5).max(0.0).sqrt());
        let step = end / f64::from(n);
        let shared = |t: f64| {
            let u = t * t;
            let left = r - 2.5 - u;
            4.0 * u * (3.0 - u).sqrt() * (r - (r * r - left * left).sqrt())
        };
        let inner: f64 = (1..n)
            .map(|i| if i % 2 == 0 { 2.0 } else { 4.0 } * shared(f64::from(i) * step))
            .sum();
        let shared = (shared(0.0) + inner + shared(end)) * step / 3.0;
        let want = base + cove - removed - std::f64::consts::PI * 22.5 + shared;
        for edges in [picks, [picks[1], picks[0]]] {
            let out = part.copy().unwrap();
            blend(&out, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
            assert!(out.check(CheckLevel::All).unwrap().is_valid(), "r={r}");
            let got = volume(&out);
            assert!(rel(got, want) < 1e-7, "r={r}: {got} (want {want})");
        }
    }
}

/// Exact closed-form volume of a straight low step (`L x W x H0` base with a step from `y0` to
/// `W` of height `h`) rounded on both long edges (`r`, with `h < 2 r`) convex-first then concave,
/// minus a vertical through-hole of radius `hole_r` at `y = hole_y` (evaluated by Simpson's rule
/// over the disk).
///
/// The top convex cylinder centre sits at `(y0 + r, H0 + h - r)` and the foot concave cylinder
/// rolls onto it at `(y0 + r - dy, H0 + r)` where `dy = sqrt((2 r)^2 - (2 r - h)^2)`. Because the
/// S-curve is point-symmetric about its inflection point at `y_mid = y0 + r - dy / 2`, the net
/// section change without the hole is `-h * (r - dy / 2)`. Concave-first instead shifts the
/// inflection point to `y0 - r + dy / 2`, adding `+2 * L * h * (r - dy / 2)` too much volume.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops computing geometry
fn low_step_s_curve_volume(
    l: f64,
    w: f64,
    h0: f64,
    y0: f64,
    h: f64,
    r: f64,
    hole_y: f64,
    hole_r: f64,
) -> f64 {
    let dz = 2.0 * r - h;
    let dy = (4.0 * r * r - dz * dz).sqrt();
    let base_vol = l * (w * h0 + (w - y0) * h);
    let vol_no_hole = base_vol - l * h * (r - 0.5 * dy);
    let y_top_c = y0 + r;
    let y_bot_c = y_top_c - dy;
    let y_tan = 0.5 * (y_top_c + y_bot_c);
    let z_of = |y: f64| -> f64 {
        if y <= y_bot_c {
            h0
        } else if y <= y_tan {
            (h0 + r) - (r * r - (y - y_bot_c) * (y - y_bot_c)).max(0.0).sqrt()
        } else if y <= y_top_c {
            (h0 + h - r) + (r * r - (y - y_top_c) * (y - y_top_c)).max(0.0).sqrt()
        } else {
            h0 + h
        }
    };
    let n = 4096_u32;
    let mut hole_vol = 0.0;
    for i in 0..n {
        let t = -1.0 + 2.0 * (f64::from(i) + 0.5) / f64::from(n);
        let y = hole_y + hole_r * t;
        let chord = 2.0 * hole_r * (1.0 - t * t).max(0.0).sqrt();
        hole_vol += chord * z_of(y) * (2.0 * hole_r / f64::from(n));
    }
    vol_no_hole - hole_vol
}

/// #40031: rounding both long edges of a low step beside a hole in one Fillet must build the
/// outside (convex) round first and the foot (concave) round on it — matching two separate
/// Fillets and the closed-form S-curve volume — rather than running concave-first and silently
/// shifting the step outward.
#[test]
fn low_step_beside_a_hole_rounds_convex_first_in_both_pick_orders() {
    all_fixes();
    let cases = [
        // Issue #40031: hole in upper step beside top round (`8164.684 mm³`, not `8317.328`)
        (
            6.141_f64, 5.402_f64, 4.767_f64, 17.0_f64, 10.59_f64, 0.321_f64,
        ),
        // Issue #40031 comment: hole in lower floor beside foot round (`7958.071 mm³`, not `+3.437`)
        (8.0, 5.5, 3.0, 15.0, 5.4, 0.8),
    ];
    for (y0, h, r, hx, hy, hr) in cases {
        let base = make_box([0.0, 0.0, 0.0], [30.0, 20.0, 10.0]).unwrap();
        let step = make_box([0.0, y0, 10.0], [30.0, 20.0 - y0, h]).unwrap();
        let stepped = boolean(base, step, BooleanOp::Union).unwrap().unwrap();
        let hole = built(|k| create_cylinder(k, Vec3::new(hx, hy, -20.0), hr, 60.0));
        let part = boolean(stepped, hole, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let foot = edge_at(&part, [5.0, y0, 10.0]);
        let top = edge_at(&part, [5.0, y0, 10.0 + h]);
        let want = low_step_s_curve_volume(30.0, 20.0, 10.0, y0, h, r, hy, hr);

        let mut vols = Vec::new();
        for edges in [[foot, top], [top, foot]] {
            let out = part.copy().unwrap();
            blend(&out, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
            assert!(
                out.check(CheckLevel::All).unwrap().is_valid(),
                "y0={y0} r={r}"
            );
            let got = volume(&out);
            assert!(
                rel(got, want) < 1e-6,
                "y0={y0} r={r}: got {got:.6} vs want {want:.6}"
            );
            vols.push(got);
        }
        assert!(rel(vols[0], vols[1]) < 1e-10, "y0={y0} r={r}: {vols:?}");

        // A radius taller than the step (`r > h`) must be refused as too large, never silently
        // built concave-first or with lone-edge `KeepEdges` overflow.
        let too_big = part.copy().unwrap();
        let refused = blend(
            &too_big,
            Blend::Round,
            &[foot, top],
            &[h + 0.5],
            &[],
            Corners::Filled,
        )
        .unwrap_err();
        assert!(
            matches!(refused, Error::TooLarge { .. }),
            "y0={y0}: {refused:?}"
        );
        assert!(rel(volume(&too_big), volume(&part)) < 1e-12);
    }
}

/// #40038: rounding a low step's top edge and foot together when a small boss stands on the riser
/// wall across the foot's rail (`h = 6.161`, `r = 5.399`, `2 r > h`). The foot's rail crashes into
/// the boss (`concave_crash`), which must still report `BandsOverlap` before `overflow_first`
/// splits the edges so the convex top edge rounds before the concave foot, matching rounding the
/// step first and joining the boss after.
///
/// Closed-form volume of the rounded step without the boss (length `L = 30`, base `20 x 10`, step
/// width `12.148`, height `h = 6.161`, radius `r = 5.399`):
/// - base + step: `30 * (20 * 10 + 12.148 * h)`
/// - convex top round removes `30 * (1 - pi/4) * r^2`
/// - concave foot round rolling onto the top round (`dz = 2 r - h`, `dy = sqrt((2 r)^2 - dz^2)`,
///   `theta = asin(dz / (2 r))`) adds `30 * (dy * h / 2 - r * (h - r) - r^2 * pi / 4)`.
///
/// The small boss protrudes from `y = 6.992` into the step at `z = 15.151`, adding a small
/// positive protrusion bounded by `pi * 0.28^2 * (7.852 - 6.992)` beyond the unbossed rounded step.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form test expectation, not kernel geometry
fn low_step_with_boss_on_wall_rounds_convex_first_in_both_pick_orders() {
    all_fixes();
    let make_step = || {
        let base = make_box([0.0, 0.0, 0.0], [30.0, 20.0, 10.0]).unwrap();
        let step = make_box([0.0, 7.852, 10.0], [30.0, 20.0 - 7.852, 6.161]).unwrap();
        boolean(base, step, BooleanOp::Union).unwrap().unwrap()
    };
    let make_boss = || {
        built(|k| {
            let mut c = create_cylinder(k, Vec3::ZERO, 0.28, 4.86)?;
            api_rotate(
                k,
                Some(TransformObject::Brep(&mut c)),
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                -90.0,
            )?;
            api_translate(
                k,
                Some(TransformObject::Brep(&mut c)),
                Vec3::new(19.701, 6.992, 15.151),
            )?;
            Ok(c)
        })
    };

    let (l, h, r) = (30.0_f64, 6.161_f64, 5.399_f64);
    let pi = std::f64::consts::PI;
    let dz = 2.0 * r - h;
    let dy = ((2.0 * r) * (2.0 * r) - dz * dz).sqrt();
    let step_base = l * (20.0 * 10.0 + (20.0 - 7.852) * h);
    let top_off = l * (1.0 - pi / 4.0) * r * r;
    let foot_add = l * (0.5 * dy * h - r * (h - r) - 0.25 * pi * r * r);
    let rounded_step_closed_form = step_base - top_off + foot_add;

    // Reference: round the unbossed step first (checking the closed form), then join the boss.
    let ref_step = make_step();
    let r_top = edge_at(&ref_step, [3.0, 7.852, 16.161]);
    let r_foot = edge_at(&ref_step, [3.0, 7.852, 10.0]);
    blend(
        &ref_step,
        Blend::Round,
        &[r_top, r_foot],
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(
        rel(volume(&ref_step), rounded_step_closed_form) < 1e-7,
        "unbossed rounded step {} vs closed form {}",
        volume(&ref_step),
        rounded_step_closed_form
    );
    let ref_with_boss = boolean(ref_step, make_boss(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    let want_vol = volume(&ref_with_boss);
    let want_area = ref_with_boss.area(1e-9).unwrap();

    // Actual: boss joined first, then both edges rounded together in either pick order.
    let part = boolean(make_step(), make_boss(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    let top = edge_at(&part, [3.0, 7.852, 16.161]);
    let foot = edge_at(&part, [3.0, 7.852, 10.0]);
    for edges in [[top, foot], [foot, top]] {
        let out = part.copy().unwrap();
        blend(&out, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
        assert!(out.check(CheckLevel::All).unwrap().is_valid());
        assert!(
            rel(volume(&out), want_vol) < 1e-7,
            "edges {edges:?}: vol {} vs expected {want_vol}",
            volume(&out)
        );
        let got_area = out.area(1e-9).unwrap();
        assert!(
            rel(got_area, want_area) < 1e-6,
            "edges {edges:?}: area {got_area} vs expected {want_area}"
        );
    }
}

/// Control for #40038: when the riser wall is tall enough that the top and foot bands do not
/// overlap (`h = 20`, `r = 5.399`, `2 r < h`), the concave crash on the boss still splits via
/// `overflow_first` and both edges round cleanly to the exact volume.
#[test]
fn tall_step_with_boss_on_wall_rounds_both_edges_when_bands_clear() {
    all_fixes();
    let make_step = || {
        let base = make_box([0.0, 0.0, 0.0], [30.0, 20.0, 10.0]).unwrap();
        let step = make_box([0.0, 7.852, 10.0], [30.0, 20.0 - 7.852, 20.0]).unwrap();
        boolean(base, step, BooleanOp::Union).unwrap().unwrap()
    };
    let make_boss = || {
        built(|k| {
            let mut c = create_cylinder(k, Vec3::ZERO, 0.28, 4.86)?;
            api_rotate(
                k,
                Some(TransformObject::Brep(&mut c)),
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                -90.0,
            )?;
            api_translate(
                k,
                Some(TransformObject::Brep(&mut c)),
                Vec3::new(19.701, 6.992, 15.151),
            )?;
            Ok(c)
        })
    };

    let ref_step = make_step();
    let r_top = edge_at(&ref_step, [3.0, 7.852, 30.0]);
    let r_foot = edge_at(&ref_step, [3.0, 7.852, 10.0]);
    blend(
        &ref_step,
        Blend::Round,
        &[r_top, r_foot],
        &[5.399],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let ref_with_boss = boolean(ref_step, make_boss(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    let want_vol = volume(&ref_with_boss);

    let part = boolean(make_step(), make_boss(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    let top = edge_at(&part, [3.0, 7.852, 30.0]);
    let foot = edge_at(&part, [3.0, 7.852, 10.0]);
    for edges in [[top, foot], [foot, top]] {
        let out = part.copy().unwrap();
        blend(&out, Blend::Round, &edges, &[5.399], &[], Corners::Filled).unwrap();
        assert!(out.check(CheckLevel::All).unwrap().is_valid());
        assert!(
            rel(volume(&out), want_vol) < 1e-7,
            "edges {edges:?}: vol {} vs expected {want_vol}",
            volume(&out)
        );
    }
}

/// A 60 x 60 x 5 plate with a round boss of radius 12 standing 1 high on it.
fn plate_with_low_boss() -> Body {
    built(|k| {
        let plate = create_box(k, Vec3::new(-30.0, -30.0, 0.0), 60.0, 60.0, 5.0)?;
        let boss = create_cylinder(k, Vec3::ZERO, 12.0, 6.0)?;
        boolean_union(k, plate, boss)
    })
}

/// What the round of radius `r` = 1 on the top edge of a boss of this `radius`, 1 high, takes
/// off, and what the foot's then adds, by Pappus: 2*pi times each section's first moment about the axis.
///
/// The top's ball centre is at c = `radius` - r, level with the foot (the boss is r high), so its
/// round takes the whole wall. The section off is a square less a quadrant, both with their
/// corner at c: (1 - pi/4)*r^2 of area, r^3/2 - r^3/3 of moment about c.
///
/// The foot's ball touches the floor and the top's round, so its centre is r up and 2*r from
/// the top's: q = c + sqrt(3)*r. The section added is the triangle of (c, 0), (q, 0) and
/// (q, r) less a 30 degree sector of the top's circle and a 60 degree one of the foot's, whose
/// moments about their centres are r^3/6 and -r^3/6.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn low_boss_round_volumes(radius: f64) -> (f64, f64) {
    let pi = std::f64::consts::PI;
    let r = 1.0_f64;
    let c = radius - r;
    let q = c + 3.0_f64.sqrt() * r;
    let off = (1.0 - pi / 4.0) * r * r * c + r * r * r / 6.0;
    let triangle = 3.0_f64.sqrt() / 2.0 * r * r * (c + 2.0 * q) / 3.0;
    let added = triangle - pi / 12.0 * r * r * c - pi / 6.0 * r * r * q;
    (2.0 * pi * off, 2.0 * pi * added)
}

/// A low round step's top edge and its foot, rounded together by as much as the step is high:
/// the top's round takes the wall and the foot's lies on it, as on a straight step.
#[test]
fn a_low_boss_top_and_foot_round_in_both_pick_orders() {
    all_fixes();
    let part = plate_with_low_boss();
    let picks = [
        edge_at(&part, [0.0, -12.0, 6.0]),
        edge_at(&part, [0.0, -12.0, 5.0]),
    ];
    let base = 60.0 * 60.0 * 5.0 + std::f64::consts::PI * 144.0;
    let (off, added) = low_boss_round_volumes(12.0);
    assert!(rel(volume(&part), base) < 1e-7);
    let mut volumes = Vec::new();
    for edges in [picks, [picks[1], picks[0]]] {
        let out = part.copy().unwrap();
        blend(&out, Blend::Round, &edges, &[1.0], &[], Corners::Filled).unwrap();
        let got = volume(&out);
        assert!(rel(got, base - off + added) < 1e-7, "{got}");
        volumes.push(got);
    }
    assert!(rel(volumes[0], volumes[1]) < 1e-10);
}

/// A size at which the foot's round cannot be built on the top's keeps its refusal and size,
/// and one that leaves some of the wall never takes the two steps.
#[test]
fn a_low_boss_top_and_foot_keep_what_other_sizes_gave() {
    all_fixes();
    let part = plate_with_low_boss();
    let picks = [
        edge_at(&part, [0.0, -12.0, 6.0]),
        edge_at(&part, [0.0, -12.0, 5.0]),
    ];
    let out = part.copy().unwrap();
    let refused = blend(&out, Blend::Round, &picks, &[1.5], &[], Corners::Filled).unwrap_err();
    assert!(matches!(refused, Error::TooLarge { .. }), "{refused:?}");
    assert!(rel(volume(&out), volume(&part)) < 1e-12);

    let _ = attempts::take_jsonl();
    blend(&out, Blend::Round, &picks, &[0.4], &[], Corners::Filled).unwrap();
    assert!(!attempts::take_jsonl().contains("ops.blend.convex_first_in_turns"));
}

/// The same step the other way up, a round pocket 1 deep: its rim's round takes the wall and
/// the floor's lies on it. The rim's centre is at c = 12 + r and the floor's at
/// q = c - sqrt(3)*r, so each moment of [`low_boss_round_volumes`] changes side.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_shallow_pocket_rim_and_floor_round_together() {
    all_fixes();
    let part = built(|k| {
        let plate = create_box(k, Vec3::new(-30.0, -30.0, 0.0), 60.0, 60.0, 6.0)?;
        let tool = create_cylinder(k, Vec3::new(0.0, 0.0, 5.0), 12.0, 4.0)?;
        boolean_difference(k, plate, tool)
    });
    let pi = std::f64::consts::PI;
    let r = 1.0_f64;
    let c = 12.0 + r;
    let q = c - 3.0_f64.sqrt() * r;
    let off = (1.0 - pi / 4.0) * r * r * c - r * r * r / 6.0;
    let triangle = 3.0_f64.sqrt() / 2.0 * r * r * (c + 2.0 * q) / 3.0;
    let added = triangle - pi / 12.0 * r * r * c - pi / 6.0 * r * r * q;
    let base = 60.0 * 60.0 * 6.0 - pi * 144.0;
    assert!(rel(volume(&part), base) < 1e-7);
    let picks = [
        edge_at(&part, [0.0, -12.0, 6.0]),
        edge_at(&part, [0.0, -12.0, 5.0]),
    ];
    blend(&part, Blend::Round, &picks, &[1.0], &[], Corners::Filled).unwrap();
    let want = base + 2.0 * pi * (added - off);
    assert!(rel(volume(&part), want) < 1e-7, "{}", volume(&part));
}

/// A 60 x 60 x 8 plate with a slot-shaped boss standing 2 high on it: straight sides 16 long at
/// y = +-8 and half-turn ends of radius 8. With `pin`, a thin pin of radius 0.3 stands on the
/// plate at (0, 9.5), where the foot's round along y = 8 would go.
fn plate_with_slot_boss(pin: bool) -> Body {
    let plate = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 8.0]).unwrap();
    let line = |start: [f64; 2], end: [f64; 2]| Curve::Line {
        start: [start[0], start[1], 7.0],
        end: [end[0], end[1], 7.0],
    };
    let half_turn = |x: f64, start: f64| Curve::Arc {
        center: [x, 0.0, 7.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 8.0,
        start,
        end: start + std::f64::consts::PI,
    };
    let profile = [
        line([-8.0, -8.0], [8.0, -8.0]),
        half_turn(8.0, -std::f64::consts::FRAC_PI_2),
        line([8.0, 8.0], [-8.0, 8.0]),
        half_turn(-8.0, std::f64::consts::FRAC_PI_2),
    ];
    let boss = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        3.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let part = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
    if !pin {
        return part;
    }
    let post = make_cylinder([0.0, 9.5, 7.5], 0.3, 4.5).unwrap();
    boolean(part, post, BooleanOp::Union).unwrap().unwrap()
}

/// The top's and the foot's chains, each whole, as SolidCraft lists two picks on the y = -8
/// side with their tangent chains (the picks first, then the rest), the top picked first and
/// then the foot.
fn slot_boss_chains(part: &Body) -> [Vec<usize>; 2] {
    let at = |p: [f64; 2], z: f64| edge_at(part, [p[0], p[1], z]);
    let [top, foot] =
        [10.0, 8.0].map(|z| [[0.0, -8.0], [16.0, 0.0], [0.0, 8.0], [-16.0, 0.0]].map(|p| at(p, z)));
    let order = |first: [usize; 4], second: [usize; 4]| {
        let mut edges = vec![first[0], second[0]];
        edges.extend_from_slice(&first[1..]);
        edges.extend_from_slice(&second[1..]);
        edges
    };
    [order(top, foot), order(foot, top)]
}

/// The boss's top and foot rounded at its height. In the section across the wall (at u = 8),
/// with r = 2: the top's ball is centred at c = 8 - r, level with the foot, and the foot's at
/// q = c + sqrt(3)*r, r up.
///
/// The top takes off a square less a quadrant: (1 - pi/4)*r^2 of area, and about the axis of an
/// end (1 - pi/4)*r^2*c + r^3/6 of moment. The foot adds the triangle (c, 0), (q, 0), (q, r)
/// less a 30 degree sector of the top's circle and a 60 degree one of the foot's:
/// (sqrt(3)/2 - pi/4)*r^2 of area, and of moment that area times c, plus
/// r^3*(1 - sqrt(3)*pi/6).
///
/// The two straight sides are 16 long each, and the two half-turn ends make one whole turn
/// (Pappus): 32*(added - off area) + 2*pi*(added - off moment). The volumes without and with
/// the rounds.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn slot_boss_volumes() -> (f64, f64) {
    let pi = std::f64::consts::PI;
    let root3 = 3.0_f64.sqrt();
    let (r, c) = (2.0_f64, 6.0_f64);
    let off_area = (1.0 - pi / 4.0) * r * r;
    let off_moment = off_area * c + r * r * r / 6.0;
    let added_area = (root3 / 2.0 - pi / 4.0) * r * r;
    let added_moment = added_area * c + r * r * r * (1.0 - root3 * pi / 6.0);
    let base = 60.0 * 60.0 * 8.0 + 2.0 * (16.0 * 16.0 + pi * 64.0);
    let want = base + 32.0 * (added_area - off_area) + 2.0 * pi * (added_moment - off_moment);
    (base, want)
}

#[test]
fn a_slot_boss_top_and_foot_round_the_whole_of_both_chains() {
    all_fixes();
    let part = plate_with_slot_boss(false);
    let (base, want) = slot_boss_volumes();
    assert!(rel(volume(&part), base) < 1e-7);
    for edges in slot_boss_chains(&part) {
        let out = part.copy().unwrap();
        blend(&out, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
        assert!(out.check(CheckLevel::All).unwrap().is_valid());
        assert!(rel(volume(&out), want) < 1e-7, "{}", volume(&out));
    }
}

/// With the pin beside one straight side, in either pick order: refused with the part as it was,
/// or both chains rounded whole, never the top with only some of the foot. Whole, the volume is
/// the part's without the pin and at most the pin more, of which the foot's round may bury some;
/// an end of the foot left sharp is 8.4 mm³ short of that.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_slot_boss_with_a_pin_beside_its_foot_is_not_rounded_in_part() {
    all_fixes();
    let part = plate_with_slot_boss(true);
    for edges in slot_boss_chains(&part) {
        let out = part.copy().unwrap();
        let made = blend(&out, Blend::Round, &edges, &[2.0], &[], Corners::Filled);
        let got = volume(&out);
        if made.is_err() {
            assert!(rel(got, volume(&part)) < 1e-12, "{got}");
            continue;
        }
        let (_, whole) = slot_boss_volumes();
        let pin = std::f64::consts::PI * 0.3 * 0.3 * 4.0;
        assert!(out.check(CheckLevel::All).unwrap().is_valid());
        assert!(got > whole - 1e-3 && got < whole + pin + 1e-3, "{got}");
    }
}

/// solidcraft#43469: a low rib's top edge rounded with a radius larger than the rib is wide, and
/// then its foot on the other side with one larger than the rib is high. The ball of the foot's
/// round rolls on the rib's far top edge. The first guess of its section there was arbitrary, so
/// 23 of the 60 rounds on the rib as drawn were refused, changing with the length and the radius.
/// Here also with the rib the other way round, and turned in space.
#[test]
fn a_foot_round_rolls_onto_a_low_ribs_rounded_top_at_every_length() {
    all_fixes();
    let (width, height) = (1.0, 2.4);
    let turn = rotation([3.0, -2.0, 1.0], [0.36, 0.48, 0.8], 0.61).unwrap();
    for (mirrored, turned) in [(false, false), (true, false), (false, true)] {
        // flush with the plate's side, and 1 mm in from it
        for x in [0.0, 1.0] {
            for length in [5.0, 10.0, 20.0, 24.0, 28.0, 38.0] {
                // the rib's side whose top is rounded, and the side of the foot
                let (front, back) = if mirrored { (20.0, 19.0) } else { (10.0, 11.0) };
                let plate = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 5.0]).unwrap();
                let rib = make_box([x, f64::min(front, back), 5.0], [length, width, height]);
                let part = boolean(plate, rib.unwrap(), BooleanOp::Union);
                let part = part.unwrap().unwrap();
                let mid = x + length / 2.0;
                let top = edge_at(&part, [mid, front, 5.0 + height]);
                let foot = [mid, back, 5.0];
                blend(&part, Blend::Round, &[top], &[3.0], &[], Corners::Filled).unwrap();
                for radius in [2.5, 2.6, 2.8, 3.0, 3.4] {
                    let case = format!(
                        "x={x} length={length} radius={radius} mirrored={mirrored} turned={turned}"
                    );
                    let out = part.copy().unwrap();
                    let foot = edge_at(&out, foot);
                    if turned {
                        out.transform(&turn).unwrap();
                    }
                    blend(&out, Blend::Round, &[foot], &[radius], &[], Corners::Filled)
                        .unwrap_or_else(|e| panic!("{case}: {e}"));
                    assert!(out.check(CheckLevel::All).unwrap().is_valid(), "{case}");
                    let added = (volume(&out) - volume(&part)) / length;
                    let want = foot_round_on_a_top_edge(radius, height);
                    assert!((added - want).abs() < 1e-6, "{case}: {added}, want {want}");
                }
            }
        }
    }
}

/// The same on ribs a sixth to a twelfth of the radius wide, with an end flush with the plate's
/// side and without. The ball can take almost any direction at such a rib's top edge, and past the
/// edge's fan there is a second section, on the far side of the rib. With the trace's domains
/// extended at the plate's side, that one was found.
#[test]
fn a_foot_round_rolls_onto_a_thin_ribs_rounded_top_at_the_plates_side() {
    all_fixes();
    for (radius, width, height) in [
        (3.0, 0.5, 2.0),
        (4.0, 0.5, 2.4),
        (5.0, 0.5, 3.0),
        (5.0, 0.5, 3.5),
        (6.0, 0.5, 3.0),
        (6.0, 1.0, 4.0),
    ] {
        for (x, length) in [
            (0.0, 8.0),
            (0.0, 25.0),
            (0.0, 40.0),
            (0.0, 60.0),
            (35.0, 25.0),
            (0.01, 25.0),
            (5.0, 25.0),
        ] {
            let case = format!("r={radius} w={width} h={height} x={x} length={length}");
            let plate = make_box([0.0, 0.0, 0.0], [60.0, 30.0, 5.0]).unwrap();
            let rib = make_box([x, 10.0, 5.0], [length, width, height]).unwrap();
            let part = boolean(plate, rib, BooleanOp::Union).unwrap().unwrap();
            let mid = x + length / 2.0;
            let top = edge_at(&part, [mid, 10.0, 5.0 + height]);
            blend(&part, Blend::Round, &[top], &[radius], &[], Corners::Filled).unwrap();
            let before = volume(&part);
            let foot = edge_at(&part, [mid, 10.0 + width, 5.0]);
            blend(
                &part,
                Blend::Round,
                &[foot],
                &[radius],
                &[],
                Corners::Filled,
            )
            .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert!(part.check(CheckLevel::All).unwrap().is_valid(), "{case}");
            let added = (volume(&part) - before) / length;
            let want = foot_round_on_a_top_edge(radius, height);
            assert!((added - want).abs() < 1e-6, "{case}: {added}, want {want}");
        }
    }
}

/// The section a round of `radius` adds at the foot of a wall `height` high, lower than `radius`:
/// the ball touches the plate and rests on the wall's top edge.
#[allow(clippy::disallowed_methods)] // closed-form test expectation, not kernel geometry
fn foot_round_on_a_top_edge(radius: f64, height: f64) -> f64 {
    let over = radius - height;
    // from the wall to the contact on the plate
    let out = (radius * radius - over * over).sqrt();
    let turn = std::f64::consts::FRAC_PI_2 - (over / radius).asin();
    0.5 * out * (radius + height) - 0.5 * radius * radius * turn
}

/// #40031: a low step whose top slopes along it, with a hole through the band of its top round.
/// Neither order builds its two rounds in one blend: the top round first is refused, and the foot
/// round first moves the step (the fifth: 17.3 mm³ too much of 11443.659, integrated over the
/// section without the kernel). It is refused, the part left as it was.
#[test]
fn a_sloped_low_step_beside_a_hole_is_refused_not_built_foot_first() {
    all_fixes();
    // step width, wall height at y = 0 and y = 30, round radius, hole x, y and radius
    let cases = [
        (2.459, 6.35, 6.754, 5.623, 5.15, 17.49, 0.488),
        (0.781, 2.134, 2.548, 1.647, 1.704, 12.372, 0.331),
        (2.092, 2.803, 4.394, 2.364, 2.019, 23.465, 0.468),
        (1.467, 2.946, 3.787, 2.005, 1.909, 17.996, 0.248),
        (3.532, 7.229, 7.593, 5.216, 4.975, 4.16, 0.45),
        (0.736, 2.333, 3.018, 1.836, 1.59, 7.925, 0.349),
        (3.853, 5.853, 8.082, 4.766, 4.601, 7.989, 0.442),
    ];
    for (w, h0, h1, r, x, y, hole) in cases {
        let base = make_box([-w, 0.0, 0.0], [20.0 + w, 30.0, 10.0]).unwrap();
        let corners = [
            [0.0, 10.0],
            [30.0, 10.0],
            [30.0, 10.0 + h1],
            [0.0, 10.0 + h0],
        ];
        let sides: Vec<Curve> = (0..4)
            .map(|i| {
                let at = |i: usize| [0.0, corners[i % 4][0], corners[i % 4][1]];
                Curve::Line {
                    start: at(i),
                    end: at(i + 1),
                }
            })
            .collect();
        let step = extrude(
            &sides,
            [1.0, 0.0, 0.0],
            20.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let stepped = boolean(base, step, BooleanOp::Union).unwrap().unwrap();
        let bore = make_cylinder([x, y, -20.0], hole, 60.0).unwrap();
        let part = boolean(stepped, bore, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let foot = edge_at(&part, [0.0, 5.0, 10.0]);
        let top = edge_at(&part, [0.0, 5.0, 10.0 + h0 + (h1 - h0) / 6.0]);
        for edges in [[foot, top], [top, foot]] {
            let out = part.copy().unwrap();
            let built = blend(&out, Blend::Round, &edges, &[r], &[], Corners::Filled);
            assert!(
                built.is_err(),
                "w={w} r={r}: {} from {}",
                volume(&out),
                volume(&part)
            );
            assert!(rel(volume(&out), volume(&part)) < 1e-12, "w={w} r={r}");
        }
    }
}

/// False `BandsOverlap` refusal when a convex circular arc in a tangent chain shares a planar
/// face with a disjoint concave circular arc well clear of both bands: sequential chamfers build
/// cleanly, and the combined chamfer must build to the exact same volume and area.
#[test]
#[allow(clippy::disallowed_methods)] // the test's pick of an edge, not ops computing geometry
fn disjoint_concave_arc_clear_of_tangent_chain_chamfers_together() {
    all_fixes();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let r_outer = 20.0;
    let r_neck = 25.0;
    let cx = (r_outer + r_neck) * s;
    let cy = cx;
    let neck_x = cx - r_neck;
    let pi = std::f64::consts::PI;
    let profile = vec![
        // Outer convex arc centered at origin from 135 deg through -90 deg to 45 deg
        Curve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r_outer,
            start: 0.75 * pi,
            end: 2.25 * pi,
        },
        // Right concave neck arc tangent to outer arc at 45 deg, going to (neck_x, cy)
        Curve::Arc {
            center: [cx, cy, 0.0],
            axis: [0.0, 0.0, -1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r_neck,
            start: 0.75 * pi,
            end: pi,
        },
        // Top flat
        Curve::Line {
            start: [neck_x, cy, 0.0],
            end: [-neck_x, cy, 0.0],
        },
        // Left concave neck arc tangent to outer arc at 135 deg
        Curve::Arc {
            center: [-cx, cy, 0.0],
            axis: [0.0, 0.0, -1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r_neck,
            start: 0.0,
            end: 0.25 * pi,
        },
    ];
    let base = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    // Cut a central slot capped by a radius-21 cylinder around the origin
    let tunnel = built(|k| {
        let mut c = create_cylinder(k, Vec3::ZERO, 6.0, 50.0)?;
        api_translate(
            k,
            Some(TransformObject::Brep(&mut c)),
            Vec3::new(0.0, 0.0, -25.0),
        )?;
        api_rotate(
            k,
            Some(TransformObject::Brep(&mut c)),
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            -90.0,
        )?;
        Ok(c)
    });
    let cap = make_cylinder([0.0, 0.0, -15.0], 21.0, 30.0).unwrap();
    let cutter = boolean(tunnel, cap, BooleanOp::Intersect).unwrap().unwrap();
    let part = boolean(base, cutter, BooleanOp::Subtract).unwrap().unwrap();

    let e0 = edge_at(&part, [r_outer, 0.0, 0.0]);
    let mid_ang = 0.875 * pi;
    let e1 = edge_at(
        &part,
        [
            cx + r_neck * det::cos(mid_ang),
            cy - r_neck * det::sin(mid_ang),
            0.0,
        ],
    );
    let e2 = edge_at(&part, [0.0, 21.0, 0.0]);
    let d = 1.0;

    // Reference: sequential chamfers build cleanly
    let seq = part.copy().unwrap();
    blend(&seq, Blend::Chamfer, &[e0, e1], &[d], &[], Corners::Filled).unwrap();
    let seq_e2 = edge_at(&seq, [0.0, 21.0, 0.0]);
    blend(&seq, Blend::Chamfer, &[seq_e2], &[d], &[], Corners::Filled).unwrap();
    assert!(seq.check(CheckLevel::All).unwrap().is_valid());
    let want_vol = volume(&seq);
    let want_area = seq.area(1e-9).unwrap();

    // Combined: must build to the exact same volume and area
    let out = part.copy().unwrap();
    if let Err(err) = blend(
        &out,
        Blend::Chamfer,
        &[e0, e1, e2],
        &[d],
        &[],
        Corners::Filled,
    ) {
        panic!("combined chamfer failed: {err:#?}");
    }
    assert!(out.check(CheckLevel::All).unwrap().is_valid());
    assert!(
        rel(volume(&out), want_vol) < 1e-8,
        "vol {} vs {want_vol}",
        volume(&out)
    );
    assert!(
        rel(out.area(1e-9).unwrap(), want_area) < 1e-7,
        "area {} vs {want_area}",
        out.area(1e-9).unwrap()
    );
}

/// SolidCraft #37670: the 37.5 x 12.5 x 22.5 box with its top front edge (y = 0, z = 22.5)
/// chamfered `d`, its chamfer's lower edge (y = 0, z = 22.5 - d) and the upright front-left
/// edge (x = 0, y = 0) under that edge's end rounded together, R`r`.
fn chamfered_box(d: f64) -> (Body, [usize; 2]) {
    let b = make_box([0.0; 3], [37.5, 12.5, 22.5]).unwrap();
    let top = edge_at(&b, [18.75, 0.0, 22.5]);
    blend(&b, Blend::Chamfer, &[top], &[d], &[], Corners::Filled).unwrap();
    let edges = [
        edge_at(&b, [18.75, 0.0, 22.5 - d]),
        edge_at(&b, [0.0, 0.0, 10.0]),
    ];
    (b, edges)
}

/// The volume of [`chamfered_box`] rounded R`r` on both edges: the chamfered box less what
/// each round takes off its wedge, along its whole edge, less what the two take off together
/// where they cross (the mitre is the union of the two rounds' prisms, `docs/generic-blend.md`
/// §3.2).
///
/// - The upright round's section, `r^2 (1 - pi / 4)`, up to the chamfer (`z = 22.5 - d`);
///   above it the chamfer's plane `z - y = 22.5 - d` cuts the section at `y = t`, `t = z -
///   (22.5 - d)`, leaving `A(t) = r (r - t) - F(r - t)` up to `t = min(d, r)`, `F(a) = (a
///   sqrt(r^2 - a^2) + r^2 asin(a / r)) / 2`. Where `r > d` the section keeps `A(d) > 0` up to
///   the top: the round runs on past the chamfer onto the top face.
/// - The chamfer edge's round, between faces 135 degrees apart: `r^2 (tan(pi / 8) - pi / 8)`
///   along the box's 37.5.
/// - Both: over the chamfer round's section (`y` from 0 to `r (1 - 1 / sqrt 2)`, between its
///   arc and the chamfer), the upright round's depth `r - sqrt(r^2 - (r - y)^2)` along x.
///   With `u = r - y` and `s = sqrt(r^2 - u^2)` that is `int (r - s) (r sqrt 2 - u - s) du`
///   from `r / sqrt 2` to `r`, in closed form below.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn chamfered_box_rounded(d: f64, r: f64) -> f64 {
    let (l, w, h) = (37.5, 12.5, 22.5);
    let s2 = 2.0_f64.sqrt();
    let s = |u: f64| (r * r - u * u).max(0.0).sqrt();
    let pi = std::f64::consts::PI;
    let f = |a: f64| (a * s(a) + r * r * det::asin((a / r).min(1.0))) / 2.0;
    // an antiderivative of f
    let int_f = |a: f64| {
        (-det::powi(s(a), 3) / 3.0 + r * r * (a * det::asin((a / r).min(1.0)) + s(a))) / 2.0
    };
    let m = d.min(r);
    let upright = (h - d) * r * r * (1.0 - pi / 4.0)
        + ((r * r * r / 2.0 - int_f(r)) - (r * (r - m) * (r - m) / 2.0 - int_f(r - m)));
    let lower = r * r * (s2 - 1.0 - pi / 8.0) * l;
    // an antiderivative of (r - s)(r sqrt 2 - u - s) = r^2 sqrt 2 - r u - (1 + sqrt 2) r s
    // + u s + s^2
    let p = |u: f64| {
        r * r * s2 * u - r * u * u / 2.0 - (1.0 + s2) * r * f(u) - det::powi(s(u), 3) / 3.0
            + r * r * u
            - det::powi(u, 3) / 3.0
    };
    let both = p(r) - p(r / s2);
    l * w * h - d * d / 2.0 * l - (upright + lower - both)
}

/// SolidCraft #37670: [`chamfered_box`]'s two edges rounded together. Up to R = d the upright
/// round's rail on the left face (y = r) ends on the edge between that face and the chamfer,
/// which reaches y = d, and the Mitre Turn at their shared vertex builds them in one session.
/// Past it the rail runs past that edge's end onto the top face, where the round's end is cut
/// by the chamfer and the top both: no side face holds the mitre's end there (a bare status
/// 1001, `CalcFilletIntSideFace`, before). The session still fails there, and notes the two
/// blends as a pair of bands crossing past an end of the side edge, so the two rounds are
/// built in turns. Each order builds the same solid, the closed form of
/// [`chamfered_box_rounded`], and so does the session up to R = d: the volume runs on
/// continuously across R = d.
#[test]
fn a_chamfer_s_lower_edge_rounded_with_the_upright_edge_under_it_past_the_chamfer_builds() {
    all_fixes();
    for (d, r) in [
        (2.0, 1.0),
        (2.0, 2.0),
        (2.0, 2.01),
        (2.0, 2.5),
        (2.0, 3.0),
        (1.0, 0.9),
        (1.0, 1.5),
        (3.0, 2.5),
        (3.0, 3.1),
    ] {
        let want = chamfered_box_rounded(d, r);
        let (b, edges) = chamfered_box(d);
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("d {d}, R{r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "d {d}, R{r}");
        let got = volume(&b);
        assert!(
            (got - want).abs() < 1e-6,
            "d {d}, R{r}: volume {got}, want {want}"
        );
        // one round after the other, either way, builds the same solid
        let at = [[18.75, 0.0, 22.5 - d], [0.0, 0.0, 10.0]];
        for order in [[0, 1], [1, 0]] {
            let (b, _) = chamfered_box(d);
            for i in order {
                // the edge picked again: the first round renumbers the part's edges
                let edge = edge_at(&b, at[i]);
                blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("d {d}, R{r}, order {order:?}: {e:?}"));
            }
            let got = volume(&b);
            assert!(
                (got - want).abs() < 1e-6,
                "d {d}, R{r}, order {order:?}: volume {got}, want {want}"
            );
        }
    }
}

/// The section of a low rib over its plate, `w` wide and `h` high, its top edge on one side rounded
/// by `r > w` and its foot on the other by `foot`. The top round is wider than the rib and ends on
/// the rib's far top edge, `s` over its own axis there. The foot's round starts on the wall under
/// that edge, or where the wall is lower than `foot`, on the edge itself.
#[allow(clippy::disallowed_methods)] // closed-form test expectation, not kernel geometry
fn low_rib_section(r: f64, foot: f64, w: f64, h: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let s = (r * r - (r - w) * (r - w)).sqrt();
    let under_the_arc = 0.5 * (r * r * ((r - w) / r).acos() - (r - w) * s);
    // the foot's contact on the wall, and its axis `foot` over the plate, `out` from the wall
    let on_the_wall = h.min(foot);
    let out = (foot * foot - (foot - on_the_wall) * (foot - on_the_wall)).sqrt();
    // the foot, the plate's contact, the axis and the wall's contact, less the arc's sector
    let four = 0.5 * out * (foot + on_the_wall);
    let sector = 0.5 * foot * foot * (0.5 * pi - ((foot - on_the_wall) / foot).asin());
    w * (h - s) + under_the_arc + four - sector
}

/// A plate 40 x 30 x 8 with a rib on it, `length` x `w` x `h`.
fn plate_with_a_rib(length: f64, w: f64, h: f64) -> Body {
    let plate = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 8.0]).unwrap();
    let rib = make_box([1.5, 4.0, 8.0], [length, w, h]).unwrap();
    boolean(plate, rib, BooleanOp::Union).unwrap().unwrap()
}

/// `edges` of `part` rounded by `radii` in one blend: right, or refused with the part as it was.
/// Whether it was built.
fn right_or_refused(part: &Body, edges: &[usize], radii: &[f64], want: f64, case: &str) -> bool {
    let before = volume(part);
    match blend(part, Blend::Round, edges, radii, &[], Corners::Filled) {
        Ok(_) => {
            assert!(part.check(CheckLevel::All).unwrap().is_valid(), "{case}");
            let got = volume(part);
            assert!(rel(got, want) < 1e-7, "{case}: {got}, want {want}");
            true
        }
        Err(e) => {
            assert_eq!(volume(part), before, "{case}: {e}");
            false
        }
    }
}

/// What ribs `w` wide and `h` high gain by rounds of `r` on their outer top edges and at their
/// inner feet, all in one blend of several top edges. These roll past the ribs' far top edges, also
/// where `r > w`, and leave the inner walls lower. The foot's round is as large as that wall
/// allows: it rests on the wall's new top edge where the wall is lower than `r`. The top edges are
/// `outer` long and the feet `inner`, and both sections get shorter by `mitres` times their
/// distance from the wall's face there: 2 for an L, 8 for a frame, 0 for straight ribs.
#[allow(clippy::disallowed_methods)] // the closed form of a test, not kernel geometry
fn rolled_past(r: f64, [w, h]: [f64; 2], [outer, inner]: [f64; 2], mitres: f64) -> f64 {
    // under the arc of `r`, `u` from where it ends upright
    let taken = |u: f64| r - (r * r - (r - u) * (r - u)).sqrt();
    let strips = 20_000_u32;
    let across = |width: f64, strip: &dyn Fn(f64) -> f64| -> f64 {
        let step = width / f64::from(strips);
        let middles = (0..strips).map(|i| (f64::from(i) + 0.5) * step);
        middles.map(|at| strip(at) * step).sum()
    };
    let top = across(w.min(r), &|u| taken(u) * (outer - mitres * u));
    let wall = if w < r { h - taken(w) } else { h };
    let on_the_wall = wall.min(r);
    let out = (r * r - (r - on_the_wall) * (r - on_the_wall)).sqrt();
    let foot = |v: f64| r - (r * r - (out - v) * (out - v)).sqrt();
    across(out, &|v| foot(v) * (inner - mitres * v)) - top
}

/// solidcraft#43194: a low rib's top edge and its foot on the other side, rounded in one blend
/// with a radius near the rib's height. Built in turns the top round rolled past the rib's far top
/// edge, though the caller keeps edges, the foot's round rolled onto the lower edge it left, and the
/// rib came out too low without a word. Whether it did changed with the rib's length and place, by
/// the rounding of its coordinates, so many are tried. The kernel may refuse the blend: SolidCraft
/// then rounds one edge after the other.
#[test]
fn a_low_ribs_top_and_foot_rounded_together_are_never_built_too_low() {
    all_fixes();
    let turn = rotation([3.0, -2.0, 1.0], [0.36, 0.48, 0.8], 0.61).unwrap();
    for (r, w, h) in [
        (2.0, 1.0, 2.0),
        (2.0, 1.5, 2.0),
        (3.0, 2.5, 3.0),
        (5.0, 3.0, 5.0),
        // the rib higher than the radius, and lower
        (3.27, 1.18, 3.67),
        (4.29, 0.8, 2.88),
    ] {
        for length in [8.0, 18.0, 20.0, 21.0, 22.05, 30.0] {
            let want = 9600.0 + length * low_rib_section(r, r, w, h);
            for turned in [false, true] {
                let case = format!("r={r} w={w} h={h} length={length} turned={turned}");
                let part = plate_with_a_rib(length, w, h);
                let top = edge_at(&part, [1.5 + length / 2.0, 4.0, 8.0 + h]);
                let foot = edge_at(&part, [1.5 + length / 2.0, 4.0 + w, 8.0]);
                if turned {
                    part.transform(&turn).unwrap();
                }
                right_or_refused(&part, &[top, foot], &[r], want, &case);
            }
        }
    }
}

/// The same where the two radii differ a little. It came out too low; before #40901 it was refused.
#[test]
fn a_low_rib_rounded_by_two_radii_is_never_built_too_low() {
    all_fixes();
    for length in [18.0, 20.0, 21.0, 30.0] {
        let part = plate_with_a_rib(length, 1.5, 2.0);
        let top = edge_at(&part, [1.5 + length / 2.0, 4.0, 10.0]);
        let foot = edge_at(&part, [1.5 + length / 2.0, 5.5, 8.0]);
        let case = format!("two radii, length={length}");
        let want = 9600.0 + length * low_rib_section(2.0, 2.001, 1.5, 2.0);
        right_or_refused(&part, &[top, foot], &[2.0, 2.001], want, &case);
    }
}

/// Only a lone round keeps the far edge of a rib it is wider than. Round a frame the top rounds
/// roll past it in any blend, so the foot's rounds start on the lower edge they leave, as when the
/// feet are rounded in a second blend.
#[test]
fn a_low_frames_feet_never_start_on_an_edge_its_top_rounds_take() {
    all_fixes();
    let boxes = || {
        [
            make_box([0.0, 0.0, 0.0], [60.0, 50.0, 8.0]).unwrap(),
            make_box([21.57, 17.15, 8.0], [16.86, 15.7, 1.28]).unwrap(),
            make_box([22.28, 17.86, 8.0], [15.44, 14.28, 2.28]).unwrap(),
        ]
    };
    let picks = [
        [30.0, 17.15, 9.28],
        [30.0, 32.85, 9.28],
        [21.57, 25.0, 9.28],
        [38.43, 25.0, 9.28],
        [30.0, 17.86, 8.0],
        [30.0, 32.14, 8.0],
        [22.28, 25.0, 8.0],
        [37.72, 25.0, 8.0],
    ];
    let bare = 24_000.0 + 1.28 * (16.86 * 15.7 - 15.44 * 14.28);
    let along = [2.0 * (16.86 + 15.7), 2.0 * (15.44 + 14.28)];
    let want = bare + rolled_past(1.23, [0.71, 1.28], along, 8.0);
    assert!((want - 24_055.782_79).abs() < 1e-4, "{want}");
    // Whether the kernel builds this frame in one blend changes with the order of the picks and with
    // how the part was made, not with its shape, so it may refuse. A wrong volume it may not give.
    let [plate, outer, inner] = boxes();
    let block = boolean(plate, outer, BooleanOp::Union).unwrap().unwrap();
    let cut = boolean(block, inner, BooleanOp::Subtract).unwrap().unwrap();
    let edges = picks.map(|at| edge_at(&cut, at));
    let reversed = cut.copy().unwrap();
    right_or_refused(&cut, &edges, &[1.23], want, "frame cut out");
    let mut backwards = edges;
    backwards.reverse();
    let case = "frame cut out, picks reversed";
    right_or_refused(&reversed, &backwards, &[1.23], want, case);
    let [plate, outer, inner] = boxes();
    let frame = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
    let joined = boolean(plate, frame, BooleanOp::Union).unwrap().unwrap();
    let edges = picks.map(|at| edge_at(&joined, at));
    right_or_refused(&joined, &edges, &[1.23], want, "frame joined whole");
}

/// The same for an L-shaped rib: its two outer top edges meet, so their rounds roll past the far
/// edges, and the two feet inside the L start on the lower edges. The first part is from the
/// review of #43441.
#[test]
fn an_l_shaped_ribs_feet_start_on_the_edges_its_top_rounds_leave() {
    all_fixes();
    // the outer corner, the inner corner, the far ends of the legs, the height, the radius, and
    // what the blend adds
    let cases = [
        (
            [-2.306_421_111_028_907, -0.242_833_625_593_020_13],
            [-0.528_523_691_546_421_8, 1.535_063_793_889_465],
            [16.828_622_920_236_743, 27.684_217_557_495_593],
            9.135_716_878_101_274,
            8.508_105_073_905_17,
            101.436_2,
        ),
        (
            [3.271, 4.191],
            [6.245, 7.165],
            [41.451, 34.835],
            5.071,
            4.922,
            -16.916_3,
        ),
    ];
    for ([x, y], [xi, yi], [xe, ye], h, r, adds) in cases {
        let corners = [[x, y], [xe, y], [xe, yi], [xi, yi], [xi, ye], [x, ye]];
        let sides: Vec<Curve> = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(a, b)| Curve::Line {
                start: [a[0], a[1], 0.0],
                end: [b[0], b[1], 0.0],
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let rib = extrude(&sides, up, h, 0.0, DraftCorner::default(), true).unwrap();
        let plate = make_box([-60.0, -60.0, -20.0], [120.0, 120.0, 20.0]).unwrap();
        let part = boolean(plate, rib, BooleanOp::Union).unwrap().unwrap();
        let (mx, my) = (0.5 * (xi + xe), 0.5 * (yi + ye));
        let edges =
            [[mx, y, h], [x, my, h], [mx, yi, 0.0], [xi, my, 0.0]].map(|p| edge_at(&part, p));
        let outer = (xe - x) + (ye - y);
        let inner = (xe - xi) + (ye - yi);
        let change = rolled_past(r, [xi - x, h], [outer, inner], 2.0);
        assert!((change - adds).abs() < 1e-3, "r={r}: {change} by hand");
        let want = volume(&part) + change;
        let case = format!("r={r}");
        assert!(right_or_refused(&part, &edges, &[r], want, &case));
    }
}

/// And for two straight ribs apart from each other, all four edges in one blend: neither top round
/// is a lone one, so both roll past, though no two of the edges meet.
#[test]
fn two_ribs_feet_start_on_the_edges_their_top_rounds_leave() {
    all_fixes();
    let (r, w, h) = (3.0, 2.5, 3.0);
    for length in [8.0, 18.0, 20.0, 21.0, 30.0] {
        let mut part = make_box([0.0, 0.0, 0.0], [60.0, 60.0, 8.0]).unwrap();
        for y in [4.0, 30.0] {
            let rib = make_box([1.5, y, 8.0], [length, w, h]).unwrap();
            part = boolean(part, rib, BooleanOp::Union).unwrap().unwrap();
        }
        let mid = 1.5 + 0.5 * length;
        let edges = [
            [mid, 4.0, 8.0 + h],
            [mid, 30.0, 8.0 + h],
            [mid, 4.0 + w, 8.0],
            [mid, 30.0 + w, 8.0],
        ]
        .map(|p| edge_at(&part, p));
        let along = 2.0 * length;
        let want = 28_800.0 + along * w * h + rolled_past(r, [w, h], [along, along], 0.0);
        // the kernel may refuse the feet: SolidCraft then rounds them one after the other
        right_or_refused(&part, &edges, &[r], want, &format!("length={length}"));
    }
}

/// SolidCraft #45474: a prismatic hole through a leaning wall continues straight along its own
/// walls through a concave round or chamfer at the wall's foot (matching cutting the hole after
/// the blend in both volume and face count) rather than bending square to the leaning wall.
#[test]
fn a_hole_through_a_leaning_wall_continues_straight_through_its_foot_blend() {
    all_fixes();
    let wall_part = |top_y: f64| {
        let pts = [
            [0.0, 0.0, 0.0],
            [0.0, 30.0, 0.0],
            [0.0, 30.0, 18.0],
            [0.0, top_y, 18.0],
            [0.0, 15.0, 10.0],
            [0.0, 0.0, 10.0],
        ];
        let profile: Vec<Curve> = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(&start, &end)| Curve::Line { start, end })
            .collect();
        extrude(
            &profile,
            [1.0, 0.0, 0.0],
            30.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let round_hole = || {
        let cyl = make_cylinder([0.0; 3], 1.0, 60.0).unwrap();
        cyl.transform(&rotation([0.0; 3], [1.0, 0.0, 0.0], -std::f64::consts::FRAC_PI_2).unwrap())
            .unwrap();
        cyl.transform(&translation([15.0, -20.0, 12.0]).unwrap())
            .unwrap();
        cyl
    };
    let square_hole = || make_box([14.0, -20.0, 11.0], [2.0, 60.0, 2.0]).unwrap();
    let slot_hole = || {
        let mid = make_box([14.0, -20.0, 11.2], [2.0, 60.0, 1.6]).unwrap();
        let left = make_cylinder([0.0; 3], 0.8, 60.0).unwrap();
        left.transform(&rotation([0.0; 3], [1.0, 0.0, 0.0], -std::f64::consts::FRAC_PI_2).unwrap())
            .unwrap();
        left.transform(&translation([14.0, -20.0, 12.0]).unwrap())
            .unwrap();
        let right = make_cylinder([0.0; 3], 0.8, 60.0).unwrap();
        right
            .transform(&rotation([0.0; 3], [1.0, 0.0, 0.0], -std::f64::consts::FRAC_PI_2).unwrap())
            .unwrap();
        right
            .transform(&translation([16.0, -20.0, 12.0]).unwrap())
            .unwrap();
        let u = boolean(mid, left, BooleanOp::Union).unwrap().unwrap();
        boolean(u, right, BooleanOp::Union).unwrap().unwrap()
    };

    let check_case = |label: &str,
                      top_y: f64,
                      kind: Blend,
                      size: f64,
                      hole: &dyn Fn() -> Body,
                      expect_vol: Option<f64>| {
        // Hole first, then blend:
        let holed = boolean(wall_part(top_y), hole(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let e1 = edge_at(&holed, [28.0, 15.0, 10.0]);
        solidcore::blend::fillet_executive::session::with_features_kept_in_fills(|| {
            blend(&holed, kind, &[e1], &[size], &[], Corners::Filled)
        })
        .unwrap_or_else(|err| panic!("{label} (hole first): {err:?}"));
        assert!(
            holed.check(CheckLevel::All).unwrap().is_valid(),
            "{label}: hole-first invalid"
        );

        // Blend first, then hole (ground truth):
        let blended = wall_part(top_y);
        let e2 = edge_at(&blended, [28.0, 15.0, 10.0]);
        blend(&blended, kind, &[e2], &[size], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{label} (blend first): {err:?}"));
        let truth = boolean(blended, hole(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        assert!(
            truth.check(CheckLevel::All).unwrap().is_valid(),
            "{label}: truth invalid"
        );

        let got = volume(&holed);
        let want = volume(&truth);
        assert!(
            (got - want).abs() < 1e-4,
            "{label}: hole-first volume {got:.6} vs truth {want:.6} (diff {:+.6})",
            got - want
        );
        if let Some(exact) = expect_vol {
            assert!(
                (got - exact).abs() < 2e-3,
                "{label}: {got:.6} vs expected {exact:.6}"
            );
        }
    };

    // Report case: wall leaning 14° over floor (top_y = 13), round hole r=1, fillet r=5 -> 13,064.832 mm³, 10 faces
    check_case(
        "14deg-over-r5",
        13.0,
        Blend::Round,
        5.0,
        &round_hole,
        Some(13_064.832),
    );
    // Smaller fillets on the same 14° leaning wall
    check_case("14deg-over-r4", 13.0, Blend::Round, 4.0, &round_hole, None);
    check_case("14deg-over-r3", 13.0, Blend::Round, 3.0, &round_hole, None);
    // Square 2x2 hole and obround slot hole on the 14° leaning wall
    check_case(
        "14deg-over-square-r5",
        13.0,
        Blend::Round,
        5.0,
        &square_hole,
        None,
    );
    check_case(
        "14deg-over-slot-r5",
        13.0,
        Blend::Round,
        5.0,
        &slot_hole,
        None,
    );
    // 4 mm chamfer in place of the fillet
    check_case(
        "14deg-over-chamfer4",
        13.0,
        Blend::Chamfer,
        4.0,
        &round_hole,
        None,
    );
    // Other lean angles: 7° over, 27° over, upright, 7° away, 14° away, 27° away
    check_case("7deg-over-r5", 14.0, Blend::Round, 5.0, &round_hole, None);
    check_case("27deg-over-r5", 11.0, Blend::Round, 5.0, &round_hole, None);
    check_case(
        "upright-r5",
        15.0,
        Blend::Round,
        5.0,
        &round_hole,
        Some(12_710.528),
    );
    check_case("7deg-away-r5", 16.0, Blend::Round, 5.0, &round_hole, None);
    check_case("14deg-away-r5", 17.0, Blend::Round, 5.0, &round_hole, None);
    check_case("27deg-away-r5", 19.0, Blend::Round, 5.0, &round_hole, None);
}
