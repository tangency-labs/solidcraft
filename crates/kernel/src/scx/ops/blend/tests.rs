use solidcraft_math::det::DetMath as _;
use solidcraft_values::{Loop2, Plane, Region2, Vec2, Vec3};

use super::*;
use crate::history::{Change, FaceOrigin};
use crate::{box_solid, measure};

const QUARTER: f64 = 1.0 - std::f64::consts::FRAC_PI_4;

fn cube() -> Body {
    box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap()
}

fn volume(b: &Body) -> f64 {
    measure(b).unwrap().volume
}

fn near(got: f64, want: f64) -> bool {
    (got - want).abs() <= 5e-6 * want.abs()
}

fn edge_at(b: &Body, p: Vec3) -> usize {
    b.nearest_edge(p, 1e-3).unwrap().unwrap().0
}

#[test]
fn a_round_loses_its_corner_and_its_face_comes_from_the_edge() {
    let b = cube();
    let at = Vec3::new(10.0, 20.0, 20.0);
    let r = imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[at], &[2.0]).unwrap();
    assert!(near(volume(&r), 8000.0 - QUARTER * 4.0 * 20.0), "{}", volume(&r));
    assert_eq!(r.face_count(), 7);
    let h = r.history().expect("a history");
    let blends: Vec<_> = h.faces.iter().filter(|f| f.change == Change::Generated).collect();
    assert_eq!(blends.len(), 1);
    assert_eq!(blends[0].origins, vec![FaceOrigin::Edge { operand: 0, edge: edge_at(&b, at) }]);
}

#[test]
fn a_pick_at_a_vertex_takes_an_edge_and_a_far_pick_none() {
    let b = cube();
    assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(20.0, 20.0, 20.0)], &[1.0]).is_ok());
    assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(60.0, 60.0, 60.0)], &[1.0]).is_err());
}

#[test]
fn a_pick_where_a_seam_meets_a_rim_takes_the_rim() {
    let c = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 8.0, 10.0).unwrap();
    for k in 0..8 {
        let a = k as f64 * std::f64::consts::FRAC_PI_4;
        let picked = imp::resolve(&c, &[Vec3::new(8.0 * a.det_cos(), 8.0 * a.det_sin(), 10.0)]).unwrap();
        let [_, _, z] = picked.points[0];
        assert!((z - 10.0).abs() < 1e-9, "the pick at {a} took an edge through z = {z}");
    }
}

#[test]
fn each_edge_takes_its_own_size() {
    let b = cube();
    let picks = [Vec3::new(10.0, 20.0, 20.0), Vec3::new(10.0, 0.0, 20.0)];
    let r = imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &picks, &[2.0, 3.0]).unwrap();
    assert!(near(volume(&r), 8000.0 - QUARTER * 13.0 * 20.0), "{}", volume(&r));
    let c = imp::blend(&b, "chamfer", Kind::Chamfer, &picks, &[2.0, 3.0]).unwrap();
    assert!(near(volume(&c), 8000.0 - 0.5 * 13.0 * 20.0), "{}", volume(&c));
    assert_eq!(c.history().map(|h| h.faces.iter().filter(|f| matches!(f.origins[..], [FaceOrigin::Edge { .. }])).count()), Some(2));
}

/// A chamfer 5 back along the top and 2 down the side of the cube's edge y = 20, z = 20 (or
/// 2 along the top and 5 down with `flip`): a 5 x 2 / 2 triangle along the 20 mm edge, its
/// face coming from the edge.
#[test]
fn a_chamfer_takes_its_two_setbacks() {
    let b = cube();
    let at = Vec3::new(10.0, 20.0, 20.0);
    for flip in [false, true] {
        let r = imp::sides(&b, &[at], 5.0, crate::ChamferSide::Distance(2.0), flip).unwrap();
        assert!(near(volume(&r), 8000.0 - 100.0), "{}", volume(&r));
        let top = if flip { 18.0 } else { 15.0 };
        assert!(r.edges(0.01).unwrap().iter().any(|e| e.points.iter().all(|p| (p.y - top).abs() < 1e-6 && (p.z - 20.0).abs() < 1e-6)), "flip {flip}");
        let h = r.history().unwrap();
        assert!(h.faces.iter().any(|f| f.origins == [FaceOrigin::Edge { operand: 0, edge: edge_at(&b, at) }]));
    }
    let r = imp::sides(&b, &[at], 5.0, crate::ChamferSide::Angle(45f64.to_radians()), false).unwrap();
    assert!(near(volume(&r), 8000.0 - 12.5 * 20.0), "{}", volume(&r));
}

#[test]
fn bad_sizes_and_picks_are_refused() {
    let b = cube();
    assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(10.0, 20.0, 20.0)], &[f64::NAN]).is_err());
    assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(f64::NAN, 20.0, 20.0)], &[1.0]).is_err());
    assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[], &[]).is_err());
}

/// The distance from `p` to edge `e` of `b`, on its exact curve.
fn exact_distance(b: &Body, e: usize, p: Vec3) -> f64 {
    let brep = b.scx().unwrap();
    let id = b.edge_id(e).unwrap();
    crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::edge_distance(brep, id, crate::blend::to_point(p), &mut budget, cx.stop).unwrap().mm()
    })
}

/// A ball's rim on a block's back face, tangent to the back face's bottom edge at (2.5, 22.5, 0).
/// Near there the two are closer than a mesh's chord, which can't tell them apart.
#[test]
fn a_pick_on_a_rim_tangent_to_a_straight_edge_takes_the_rim() {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 22.5, 17.5)).unwrap();
    let ball = crate::sphere(Vec3::new(2.5, 22.5, 5.0), 5.0).unwrap();
    let b = crate::boolean(&block, &ball, crate::BoolOp::Cut).unwrap().unwrap();
    let on_rim = |[x, y, z]: [f64; 3]| (y - 22.5).abs() < 1e-6 && ((x - 2.5).det_hypot(z - 5.0) - 5.0).abs() < 1e-3;
    for degrees in [2.0f64, 5.0, 10.0, 20.0, 45.0] {
        let a = degrees.to_radians();
        let pick = Vec3::new(2.5 + 5.0 * a.det_sin(), 22.5, 5.0 - 5.0 * a.det_cos());
        let picked = imp::resolve(&b, &[pick]).unwrap();
        assert!(on_rim(picked.points[0]), "{degrees} degrees from the tangent point: took the edge through {:?}", picked.points[0]);
        let beside = imp::resolve(&b, &[Vec3::new(pick.x, 22.5, 0.0)]).unwrap();
        assert!(beside.points[0][2].abs() < 1e-9, "the straight edge under it: took the edge through {:?}", beside.points[0]);
    }
}

#[test]
fn a_pick_where_a_bosss_seam_meets_its_base_takes_the_base_circle() {
    // A boss joined onto a block, as the ladder's running part has (07-fillets/017 picks
    // its base circle where the seam starts): its side lies on both sides of its seam.
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let boss = crate::cylinder(Vec3::new(15.0, 15.0, 20.0), Vec3::new(0.0, 0.0, 1.0), 8.0, 10.0).unwrap();
    let b = crate::boolean(&block, &boss, crate::BoolOp::Union).unwrap().unwrap();
    let rec = crate::blend::Faces::of(&b).unwrap();
    let seams: Vec<usize> = (0..rec.edge_count())
        .filter(|&e| rec.faces_of(e).len() == 1 && rec.brep().edge(rec.edge_id(e).unwrap()).unwrap().fins().count() == 2)
        .collect();
    assert_eq!(seams.len(), 1, "the boss's side meets itself along its seam");
    for &i in &seams {
        // Its end on the base circle, where a pick takes the circle.
        let (a, z) = rec.ends(i).unwrap();
        let foot = if (a.z - 20.0).abs() < 1e-6 { a } else { z };
        assert!((foot.z - 20.0).abs() < 1e-6, "{a:?} {z:?}");
        let picked = imp::resolve(&b, &[foot]).unwrap();
        let [_, _, z] = picked.points[0];
        assert!((z - 20.0).abs() < 1e-9, "the pick at {foot:?} took an edge through z = {z}");
    }
}

/// The 60 x 30 x 10 block with its four uprights rounded at r = 2.5 and a chamfer of distance d
/// round all eight edges of its top (four straight, four corner arcs), and the volume it leaves.
fn chamfered_rounded_block(d: f64) -> (Result<Body>, f64) {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 30.0, 10.0)).unwrap();
    let uprights = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(60.0, 0.0, 5.0), Vec3::new(60.0, 30.0, 5.0), Vec3::new(0.0, 30.0, 5.0)];
    let rounded = crate::fillet(&block, &uprights, 2.5).unwrap();
    let c = 2.5 - 2.5 * std::f64::consts::FRAC_1_SQRT_2;
    let top = [
        Vec3::new(30.0, 0.0, 10.0),
        Vec3::new(60.0, 15.0, 10.0),
        Vec3::new(30.0, 30.0, 10.0),
        Vec3::new(0.0, 15.0, 10.0),
        Vec3::new(c, c, 10.0),
        Vec3::new(60.0 - c, c, 10.0),
        Vec3::new(60.0 - c, 30.0 - c, 10.0),
        Vec3::new(c, 30.0 - c, 10.0),
    ];
    (imp::blend(&rounded, "chamfer", Kind::Chamfer, &top, &[d; 8]), chamfered_rounded_block_volume(d))
}

/// The volume [`chamfered_rounded_block`] leaves, derived. The block's plan is the 60 x 30
/// rectangle with corners rounded at r = 2.5: area A0 = L W - (4 - pi) r^2, so the rounded block
/// holds 10 A0. The chamfer of distance d cuts the top by planes at 45 degrees along the straight
/// edges, so at depth d - s below its top edge (s from 0 at the side to d at the top) the
/// section is the rectangle (L - 2s)(W - 2s) with each corner rounded at rho(s), and the chamfer
/// takes away the integral over s in [0, d] of A0 - A(s), A(s) = (L - 2s)(W - 2s) - (4 - pi) rho(s)^2.
/// At a corner the chamfer face joins the corner's round on the side (radius r) to the corner of
/// the top's setback, where the straight setbacks meet:
/// - d <= r: a right cone about the round's axis, rho(s) = r - s, and
///   integral (4 - pi)(r - s)^2 ds = (4 - pi)(r^3 - (r - d)^3) / 3.
/// - d > r: the straight setbacks meet at a sharp corner d in from both sides, and the face is the
///   cone from the round to that point (the pin's chamfer past its corner rounds, #12127): the
///   section of the cone at s is the round shrunk towards the point, rho(s) = r (1 - s / d),
///   still tangent to both straight sides (its centre is r + (d - r) s / d = s + rho(s) in from
///   each), and integral (4 - pi) r^2 (1 - s / d)^2 ds = (4 - pi) r^2 d / 3.
///   Both give (4 - pi)(2/3) r^3 at d = r.
///
/// With integral (L - 2s)(W - 2s) ds = L W d - (L + W) d^2 + 4 d^3 / 3, the chamfer takes away
/// (L + W) d^2 - 4 d^3 / 3 - (4 - pi) r^2 d + that corner integral.
fn chamfered_rounded_block_volume(d: f64) -> f64 {
    let (l, w, h, r) = (60.0, 30.0, 10.0, 2.5);
    let k = 4.0 - std::f64::consts::PI;
    let corners = if d <= r { k * (r * r * r - (r - d) * (r - d) * (r - d)) / 3.0 } else { k * r * r * d / 3.0 };
    let removed = (l + w) * d * d - 4.0 * d * d * d / 3.0 - k * r * r * d + corners;
    h * (l * w - k * r * r) - removed
}

/// The reporter's case of #12128: a chamfer round the top of a block whose upright corners are
/// rounded at 2.5 mm. Test change (scx PF3899, behaviour decision 50): this asserted a 3 mm
/// chamfer is refused naming a fit of at most 2.5 (the rounds' radius). scx now builds an equal
/// chamfer past its corner rounds, as the pin does (#12127): each corner face is the cone from
/// the corner's round to the corner of the top's setback. It asserts the build at 2 (inside the
/// rounds), 3 and 9.5 (past them): a valid body, Full check clean, 18 faces (the block's 6 and
/// the 4 rounds, a face for each of the 8 chamfered edges), and the volume derived in
/// [`chamfered_rounded_block_volume`] to 1e-9 of it.
#[test]
fn a_chamfer_wider_than_the_rounded_corners_builds_a_cone_to_the_setback_corner() {
    for d in [2.0, 3.0, 9.5] {
        let (built, expected) = chamfered_rounded_block(d);
        let b = built.unwrap_or_else(|e| panic!("d {d}: {e:?}"));
        assert_eq!(crate::validation::full_check_findings(&b).unwrap(), None, "d {d}: Full check");
        assert_eq!(b.face_count(), 18, "d {d}");
        let v = b.volume_at(0.0).unwrap();
        assert!((v - expected).abs() <= 1e-9 * expected, "d {d}: volume {v}, derived {expected}");
    }
}

/// Behaviour decision 239: a chamfer round the foot of a drafted box has the distance asked at
/// the rounded corner too, where the angle between the wall and the foot is not the one of the
/// straight sides (solidcore makes 2.148 mm there at -10 degrees and 1.862 mm at 10, for 2).
///
/// The box is 60 x 40 at its foot, 20 high, with one upright edge rounded at 5. The round is a
/// cylinder along the line where the walls met, (t, t, 1) with t the taper's tangent. The foot
/// cuts it in an ellipse of half axes 5 and 5 sqrt(1 + 2 t^2), its longer one on the corner's
/// diagonal, so the middle of the corner is E = (30 - 5 / cos + 5 sqrt(1/2 + t^2)) in x, and 10
/// less in y. There the chamfer ends 2 mm from E along the diagonal on the foot, and 2 mm from E
/// along the cylinder's own straight line on the wall. The volumes are the chamfer's section, 2
/// along each face, summed along the edge by a numerical integration from these dimensions alone.
#[test]
fn a_foot_chamfer_keeps_its_distance_round_a_leaning_rounded_corner() {
    for (degrees, expected) in [(-10.0_f64, 40985.782451), (10.0, 55090.124430)] {
        let a = degrees.to_radians();
        let (cos, t) = (a.det_cos(), a.det_tan());
        let foot = [(-30.0, -20.0), (30.0, -20.0), (30.0, 20.0), (-30.0, 20.0)].map(|(x, y)| Vec2::new(x, y));
        let region = Region2 { outer: Loop2::polygon(&foot), holes: Vec::new() };
        let b = crate::extrude_tapered_between(&Plane::XY, &region, 0.0, 20.0, 0.0, 1.0, a, crate::DraftCorner::default()).unwrap();
        let b = crate::fillet(&b, &[Vec3::new(30.0 + 10.0 * t, 20.0 + 10.0 * t, 10.0)], 5.0).unwrap();
        let x = 30.0 - 5.0 / cos + 5.0 * (0.5 + t * t).sqrt();
        let corner = Vec3::new(x, x - 10.0, 0.0);
        let picks = [Vec3::new(0.0, 20.0, 0.0), corner, Vec3::new(30.0, 0.0, 0.0)];
        let c = imp::blend(&b, "chamfer", Kind::Chamfer, &picks, &[2.0; 3]).unwrap();
        assert_eq!(crate::validation::full_check_findings(&c).unwrap(), None, "{degrees}: Full check");
        let (k, l) = (2.0 * std::f64::consts::FRAC_1_SQRT_2, 2.0 / (1.0 + 2.0 * t * t).sqrt());
        let on_foot = Vec3::new(corner.x - k, corner.y - k, 0.0);
        let on_wall = Vec3::new(corner.x + t * l, corner.y + t * l, l);
        for (what, p) in [("foot", on_foot), ("wall", on_wall)] {
            let (_, off) = c.nearest_edge(p, 1e-5).unwrap().unwrap();
            assert!(off < 1e-4, "{degrees}: the chamfer's border on the {what} is {off} mm from its place");
        }
        let v = c.volume_at(0.0).unwrap();
        assert!((v - expected).abs() < 1e-3, "{degrees}: volume {v}, by hand {expected}");
    }
}

/// The refusal kept from the test above, on a chamfer that is still too large: at d = 10 the
/// chamfer reaches the bottom of the 10 mm sides, so it is refused as too large, in a chamfer's
/// words (no rolling ball, which a chamfer has not), naming the largest distance that fits. A
/// distance of 9.5 builds (the test above), so the fit named lies in [9.5, 10).
///
/// Ignored: scx names 2.5 mm (the rounds' radius) here, exactly as the pin does; the true fit is
/// just under 10. scx filed it as PF4477 (tier X, beyond the pin).
#[test]
#[ignore = "scx PF4477: a chamfer too wide names 2.5 where 9.5 fits (was: scx PF4477 (tier X): the pin names 2.5 mm too; the true fit is just under 10)"]
fn a_chamfer_too_wide_for_the_rounded_corners_is_refused_in_its_own_words() {
    let (built, _) = chamfered_rounded_block(10.0);
    let e = built.unwrap_err();
    let KernelError::TooLarge(text) = &e else { panic!("{e:?}") };
    assert!(text.contains("it builds at a distance of "), "{text}");
    assert!(!text.contains("ball") && !text.contains("roll"), "{text}");
    let fit = crate::named_fit(text).unwrap();
    assert!((9.5..10.0).contains(&fit), "{text}");
}

/// Behaviour decision 51 (main's #30466): a lone round scx refuses keeping a face's far edge
/// (`InsertError::KeptEdge`, forced here as scx refuses one whose region does not finish) is
/// built again rolling past the edge, with main's notice; unforced, the same round says nothing.
/// The round of one edge of a 20 mm cube at 3 mm takes 20 x 3^2 (1 - pi/4) away either way (no
/// face beside it is narrower than the radius, so rolling past and keeping build the same).
#[test]
fn a_lone_round_that_cannot_keep_the_edge_rolls_past_it_with_a_notice() {
    let cube = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let edge = [Vec3::new(10.0, 0.0, 20.0)];
    let r = 3.0;
    let expected = 8000.0 - 20.0 * r * r * (1.0 - std::f64::consts::FRAC_PI_4);
    // keeping the edge is a Fillet feature's default, held as its scope
    let _keeping = super::fillet_overflow_scope(FilletOverflow::KeepEdges);
    let _ = crate::validation::take_feature_notices();
    let kept = crate::fillet(&cube, &edge, r).unwrap();
    assert!(crate::validation::take_feature_notices().is_empty(), "kept: no notice");
    let forced = {
        super::KEPT_EDGE_FAILS.with(|f| f.set(true));
        let out = crate::fillet(&cube, &edge, r);
        super::KEPT_EDGE_FAILS.with(|f| f.set(false));
        out
    };
    let rolled = forced.expect("rolled past");
    assert_eq!(crate::validation::take_feature_notices(), vec![super::KEEP_EDGES_ROLLED_PAST.to_string()]);
    for (what, b) in [("kept", &kept), ("rolled", &rolled)] {
        let v = b.volume_at(0.0).unwrap();
        assert!((v - expected).abs() <= 1e-9 * expected, "{what}: {v} vs {expected}");
        assert_eq!(b.face_count(), 7, "{what}");
    }
}

/// #30466: a fillet overflow scope sets the overflow of the blends made while it is held and
/// restores the one before when dropped. Rolling past, the forced kept-edge refusal (which only
/// a blend keeping edges meets) is never met, so the round builds with no notice; a round with
/// room on both faces keeps no edge, so neither scope reports one kept.
#[test]
fn a_fillet_overflow_scope_sets_the_blends_overflow_and_restores_the_one_before() {
    let asked = BlendOptions::default();
    // no scope: rolling past, as the pin's kernel with none held (#30466)
    assert_eq!(scoped_options(&asked).edge_overflow, scx_blend::EdgeOverflow::RollPast, "no scope: rolls past");
    {
        let rolling = fillet_overflow_scope(FilletOverflow::RollPast);
        assert_eq!(scoped_options(&asked).edge_overflow, scx_blend::EdgeOverflow::RollPast);
        {
            let _keeping = fillet_overflow_scope(FilletOverflow::KeepEdges);
            assert_eq!(scoped_options(&asked).edge_overflow, scx_blend::EdgeOverflow::KeepEdges);
        }
        assert_eq!(scoped_options(&asked).edge_overflow, scx_blend::EdgeOverflow::RollPast, "the outer scope is back");
        let _ = crate::validation::take_feature_notices();
        KEPT_EDGE_FAILS.with(|f| f.set(true));
        let out = crate::fillet(&cube(), &[Vec3::new(10.0, 0.0, 20.0)], 3.0);
        KEPT_EDGE_FAILS.with(|f| f.set(false));
        let rolled = out.expect("rolling past is not refused as keeping the edge");
        assert!(crate::validation::take_feature_notices().is_empty(), "asked rolling past: no notice");
        assert!(near(volume(&rolled), 8000.0 - 20.0 * 9.0 * QUARTER));
        assert!(!rolling.kept_edges(), "a round with room keeps no edge");
    }
    assert_eq!(scoped_options(&asked).edge_overflow, scx_blend::EdgeOverflow::RollPast, "every scope dropped: rolls past");
    let keeping = fillet_overflow_scope(FilletOverflow::KeepEdges);
    crate::fillet(&cube(), &[Vec3::new(10.0, 0.0, 20.0)], 3.0).expect("round");
    assert!(!keeping.kept_edges(), "a round with room keeps no edge");
}

/// #16404: a 35 mm boss on a 50 mm base, 7.5 mm off its centre, so the boss's base circle
/// touches the base's rim at (0, -25, 15) and the top face between them narrows to a point
/// there. A round of the boss's base circle builds, cut off by the base's wall carried up: each
/// ring of it about the boss's axis, at distance s, kept over the angles inside the base's
/// cylinder, so it adds ∫ s h(s) (π − 2 asin((s² + off² − 625) / (2 off s))) ds over
/// s in [17.5, 17.5 + r], h(s) = r − √(r² − (17.5 + r − s)²). With the boss 1 mm clear of the
/// rim (off 6.5) it builds the same way.
#[test]
fn a_round_beside_a_face_that_narrows_to_a_point_is_cut_off_by_the_base_s_wall() {
    let on_base = |offset: f64| {
        let base = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 25.0, 15.0).unwrap();
        let boss = crate::cylinder(Vec3::new(0.0, -offset, 15.0), Vec3::new(0.0, 0.0, 1.0), 17.5, 25.0).unwrap();
        crate::boolean(&base, &boss, crate::BoolOp::Union).unwrap().unwrap()
    };
    // Test change (PF5488 from scx PF5476): the round builds at every radius here. The refusal
    // was the SolidCraft scx adapter's own (54db668be8); the pin (solidcore 3c52d2d4a3) never
    // refused it and builds these volumes, scx and the pin agreeing to 1e-12. Added volumes are
    // the integral above (midpoint rule); held to 1e-6 of each.
    let rounded = |body: &Body, offset: f64, radius: f64, added: f64| {
        let before = volume(body);
        let r = imp::blend(body, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(17.5, -offset, 15.0)], &[radius])
            .unwrap_or_else(|e| panic!("off {offset} r{radius}: {e}"));
        assert_eq!(r.shell_count(), 1, "off {offset} r{radius}");
        assert!(r.validity().is_empty(), "off {offset} r{radius}: {:?}", r.validity());
        let got = volume(&r) - before;
        assert!((got - added).abs() <= 1e-6 * added, "off {offset} r{radius}: {got} vs {added}");
    };
    let touching = on_base(7.5);
    for (radius, added) in [(0.5, 5.584424304), (1.0, 21.887610264), (2.0, 85.232984566)] {
        rounded(&touching, 7.5, radius, added);
    }
    rounded(&on_base(6.5), 6.5, 2.0, 95.840540745);
}

/// A fixed-angle chamfer too wide for the strip's top face is refused as too large; given
/// by angle it names the largest first distance that fits.
#[test]
fn a_distance_angle_refusal_names_the_largest_first_distance() {
    let body = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 0.6, 10.0)).unwrap();
    let picks = [Vec3::new(15.0, 0.0, 10.0), Vec3::new(15.0, 0.6, 10.0)];
    let angle = 80.0_f64.to_radians();
    for second in [crate::ChamferSide::Angle(angle), crate::ChamferSide::Distance(angle.det_tan())] {
        let e = imp::sides(&body, &picks, 1.0, second, false).unwrap_err();
        let KernelError::TooLarge(text) = e.peeled() else { panic!("{e:?}") };
        if let crate::ChamferSide::Angle(_) = second {
            let named = crate::named_fit(text).unwrap();
            assert!(named > 0.29 && named <= 0.3, "{text}");
        }
    }
}

#[test]
fn a_linear_radius_runs_from_the_start_end() {
    // 3 at x = 0 to 1 at x = 20: the balls' union, a cone, takes 18.5377834, from either end
    // given as the start with the law reversed.
    let b = cube();
    let at = Vec3::new(10.0, 20.0, 20.0);
    let law = RadiusSpline { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], radii: vec![3.0, 1.0] };
    let r = imp::variable(&b, at, Vec3::new(0.0, 20.0, 20.0), &law).unwrap();
    let want = 8000.0 - 18.5377834;
    assert!((volume(&r) - want).abs() < 0.01, "{}", volume(&r));
    let back = imp::variable(&b, at, Vec3::new(20.0, 20.0, 20.0), &law.reversed()).unwrap();
    assert!((volume(&back) - volume(&r)).abs() < 1e-6 * 8000.0);
}

/// #18204: a round beside a 0.8 mm chamfer on the neighbouring top edge, with a radius a hair
/// over the chamfer's size, is built and valid, like the radii just under and over that band.
#[test]
fn a_round_a_hair_larger_than_the_chamfer_beside_it_is_built() {
    let b = box_solid(Vec3::new(0.0, -4.15, 0.0), Vec3::new(33.0, 4.15, 9.7)).unwrap();
    let c = imp::blend(&b, "chamfer", Kind::Chamfer, &[Vec3::new(33.0, 0.0, 9.7)], &[0.8]).unwrap();
    for g in [1.3e-5, 1.5e-5, 1.8e-5, 2.0e-5, 2.5e-5, 3.0e-5] {
        let r = match imp::blend(&c, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(16.5, 4.15, 9.7)], &[0.8 + g]) {
            Ok(r) => r,
            Err(e) => panic!("g {g}: {e}"),
        };
        assert_eq!(r.face_count(), 8, "g {g}");
        assert!(r.validity().is_empty(), "g {g}: {:?}", r.validity());
    }
}

/// A chamfer of a cylinder's top rim is valid, saved and reopened, and moved.
#[test]
fn a_rim_chamfer_is_valid_saved_and_moved() {
    let c = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let r = imp::blend(&c, "chamfer", Kind::Chamfer, &[Vec3::new(10.0, 0.0, 20.0)], &[2.0]).unwrap();
    assert!(r.validity().is_empty(), "{:?}", r.validity());
    let saved = crate::decode_native_body(&crate::encode_native_body(&r).unwrap()).unwrap();
    assert!(saved.validity().is_empty(), "{:?}", saved.validity());
    let moved = crate::transform_matrix(&saved, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 0.0, 0.0, 1.0]]).unwrap();
    assert!(moved.validity().is_empty(), "{:?}", moved.validity());
}

#[test]
fn a_radius_law_down_to_zero_is_refused() {
    let b = cube();
    // A radius law down to zero inside the edge would pinch the round to a point.
    let pinch = RadiusSpline { degree: 1, knots: vec![0.0, 0.0, 0.5, 1.0, 1.0], radii: vec![4.0, 0.0, 4.0] };
    assert!(imp::variable(&b, Vec3::new(10.0, 20.0, 20.0), Vec3::new(0.0, 20.0, 20.0), &pinch).is_err());
}

/// A convex and a concave round that meet at a vertex of four edges: the slab [0, 10] x
/// [-10, 10] x [-10, 0] with the riser [-5, 10] x [0, 10] x [0, 10] on it. Each round alone
/// builds; together scx builds them or refuses them (before the port to scx, the old kernel could not build them at all).
#[test]
fn a_convex_and_a_concave_round_at_a_vertex_of_four_edges_build_alone() {
    let slab = box_solid(Vec3::new(0.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 0.0)).unwrap();
    let riser = box_solid(Vec3::new(-5.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = crate::boolean(&slab, &riser, crate::BoolOp::Union).unwrap().unwrap();
    let picks = [Vec3::new(0.0, -5.0, 0.0), Vec3::new(5.0, 0.0, 0.0)];
    for p in picks {
        let alone = fillet(&b, &[p], 1.0, FilletTurn::Mitre).unwrap();
        assert!(volume(&alone) != volume(&b), "{p:?}");
    }
    match fillet(&b, &picks, 1.0, FilletTurn::Mitre) {
        Ok(both) => assert!(both.validity().is_empty(), "{:?}", both.validity()),
        Err(e) => assert!(!e.to_string().is_empty()),
    }
}

/// A smooth edge (a round's seam with the face it runs into) has nothing to round: refused,
/// saying so. An edge that runs on tangentially into one left out builds, and with its
/// tangent chain too; a vertical edge run on up a top round's end arc builds.
#[test]
fn smooth_edges_are_refused_and_tangent_runs_build() {
    let b = cube();
    let rounded = fillet(&b, &[Vec3::new(10.0, 20.0, 20.0)], 3.0, FilletTurn::Mitre).unwrap();
    let seam = imp::blend(&rounded, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(10.0, 17.0, 20.0)], &[1.0]).unwrap_err().to_string();
    assert!(seam.contains("is smooth: its faces meet tangentially, so there is nothing to round"), "{seam}");
    // The end face's top edge runs on into the round's end arc: its r1 round goes on along
    // y through the r3 round until that drops below it (the rig case's closed form).
    let top = Vec3::new(0.0, 8.0, 20.0);
    let alone = fillet(&rounded, &[top], 1.0, FilletTurn::Mitre).unwrap();
    assert!((volume(&alone) - 7957.505202).abs() < 1e-3, "{}", volume(&alone));
    let chain = crate::tangent_chain(&rounded, &[top]).unwrap();
    assert!(chain.len() > 1, "{chain:?}");
    let whole = fillet(&rounded, &chain, 1.0, FilletTurn::Mitre).unwrap();
    assert!(volume(&whole) < volume(&rounded));

    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
    let b = fillet(&b, &[Vec3::new(30.0, 40.0, 20.0)], 5.0, FilletTurn::Mitre).unwrap();
    let b = fillet(&b, &[Vec3::new(60.0, 20.0, 20.0)], 3.0, FilletTurn::Mitre).unwrap();
    let vertical = Vec3::new(60.0, 40.0, 8.0);
    let chain = crate::tangent_chain(&b, &[vertical]).unwrap();
    assert!(chain.len() > 1, "{chain:?}");
    let run_on = fillet(&b, &[vertical], 2.0, FilletTurn::Mitre).unwrap();
    assert!(volume(&run_on) < volume(&b));
}

/// Issue #22190: a 3x45 deg profile chamfer meeting an obliquely sloped outer wall joined
/// with a rectangular boss flush under the bottom flat, then R1 filleted on the chamfer's end
/// edges. At the sloped corner the top-face rail end projects cot(theta) = 61/13 past the
/// chamfer vertex, farther than the chamfer's 4.24 mm span.
#[test]
fn oblique_chamfer_end_fillet_after_joined_boss_succeeds() {
    use crate::BoolOp;
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};

    let make_bar = |len: f64| -> Body {
        let pts = [Vec2::new(-24.0, 40.0), Vec2::new(0.0, 3.0), Vec2::new(3.0, 0.0), Vec2::new(45.0, 0.0), Vec2::new(45.0, 40.0)];
        crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, len).unwrap().remove(0)
    };
    let make_boss = |y_top: f64, bevel45: bool, len: f64| -> Body {
        let h = 1.5;
        let pts = if bevel45 {
            [Vec2::new(3.0, y_top), Vec2::new(3.0 + h, y_top - h), Vec2::new(11.6, y_top - h), Vec2::new(11.6, y_top)]
        } else {
            [Vec2::new(3.0, y_top), Vec2::new(3.0, y_top - h), Vec2::new(11.6, y_top - h), Vec2::new(11.6, y_top)]
        };
        crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, len).unwrap().remove(0)
    };
    // Cross-section area of bar + boss: 2239.5 + 12.9 = 2252.4. One R1 end fillet along the
    // 3 sqrt(2) chamfer removes 3 sqrt(2) (1 - pi/4) + (61/13 - 1) (5/6 - pi/4).
    let one_end_removal = 3.0 * 2.0_f64.sqrt() * QUARTER + (48.0 / 13.0) * (5.0 / 6.0 - std::f64::consts::FRAC_PI_4);

    let joined_50 = crate::boolean(&make_bar(50.0), &make_boss(0.0, false, 50.0), BoolOp::Union).unwrap().unwrap();
    let r50 = fillet(&joined_50, &[Vec3::new(1.5, 1.5, 50.0)], 1.0, FilletTurn::Mitre).unwrap();
    assert!(r50.validity().is_empty(), "{:?}", r50.validity());
    let want_50 = 2252.4 * 50.0 - one_end_removal;
    assert!((volume(&r50) - want_50).abs() < 1e-3, "got {}, want {want_50}", volume(&r50));

    let joined_300 = crate::boolean(&make_bar(300.0), &make_boss(0.0, false, 300.0), BoolOp::Union).unwrap().unwrap();
    let r300 = fillet(&joined_300, &[Vec3::new(1.5, 1.5, 300.0), Vec3::new(1.5, 1.5, 0.0)], 1.0, FilletTurn::Mitre).unwrap();
    assert!(r300.validity().is_empty(), "{:?}", r300.validity());
    let want_300 = 2252.4 * 300.0 - 2.0 * one_end_removal;
    assert!((volume(&r300) - want_300).abs() < 1e-2, "got {}, want {want_300}", volume(&r300));

    let joined_bevel = crate::boolean(&make_bar(50.0), &make_boss(-5e-7, true, 50.0), BoolOp::Union).unwrap().unwrap();
    let seed = Vec3::new(1.5, 1.5, 50.0);
    let single = fillet(&joined_bevel, &[seed], 1.0, FilletTurn::Mitre).unwrap();
    assert!(single.validity().is_empty(), "{:?}", single.validity());
    assert!(volume(&single) < volume(&joined_bevel));
    // scx merges the chamfer and the boss's bevel (coplanar, 5e-7 apart, inside the 1e-5
    // resolution) into one face, so the end edge is one edge and its chain is the seed alone.
    assert_eq!(joined_bevel.face_count(), 9);
    let chain = crate::tangent_chain(&joined_bevel, &[seed]).unwrap();
    assert_eq!(chain.len(), 1, "{chain:?}");
    let chained = fillet(&joined_bevel, &chain, 1.0, FilletTurn::Mitre).unwrap();
    assert!(chained.validity().is_empty(), "{:?}", chained.validity());
    assert!(volume(&chained) < volume(&joined_bevel));
}

/// A plate with a shallow bottom pocket whose straight side edges are clipped symmetrically
/// by through-bores: a 0.5 mm chamfer on the clipped pocket edge runs over the bore's wall
/// and is the same on both sides.
#[test]
fn a_pocket_edge_clipped_by_symmetric_through_bores_chamfers_both_sides() {
    let plate = box_solid(Vec3::new(-100.0, -40.0, 0.0), Vec3::new(100.0, 40.0, 12.0)).unwrap();
    let pocket = box_solid(Vec3::new(-60.0, -20.0, -1.0), Vec3::new(60.0, 20.0, 4.0)).unwrap();
    let body = crate::boolean(&plate, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
    let bore_neg = crate::cylinder(Vec3::new(-68.0, -18.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 14.0).unwrap();
    let body = crate::boolean(&body, &bore_neg, crate::BoolOp::Cut).unwrap().unwrap();
    let bore_pos = crate::cylinder(Vec3::new(68.0, -18.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 14.0).unwrap();
    let body = crate::boolean(&body, &bore_pos, crate::BoolOp::Cut).unwrap().unwrap();
    let before = volume(&body);
    let (neg_pick, pos_pick) = (Vec3::new(-60.0, 4.0, 0.0), Vec3::new(60.0, 4.0, 0.0));
    let neg = chamfer(&body, &[neg_pick], 0.5).unwrap();
    let pos = chamfer(&body, &[pos_pick], 0.5).unwrap();
    let both = chamfer(&body, &[neg_pick, pos_pick], 0.5).unwrap();
    for (label, out) in [("neg", &neg), ("pos", &pos), ("both", &both)] {
        assert!(out.validity().is_empty(), "{label}: {:?}", out.validity());
    }
    let (removed_neg, removed_pos, removed_both) = (before - volume(&neg), before - volume(&pos), before - volume(&both));
    assert!(removed_neg > 3.5 && removed_neg < 4.5, "removed_neg={removed_neg}");
    assert!((removed_neg - removed_pos).abs() < 1e-4, "neg={removed_neg}, pos={removed_pos}");
    assert!((removed_both - 2.0 * removed_neg).abs() < 1e-3, "both={removed_both}, 2*neg={}", 2.0 * removed_neg);
}

/// The plate of #24999 in z 0..1, 1000 x 200: its outline the closed fit spline through 8
/// points, hollowed to a closed cavity 0.24 inside; and the outline's area and length (Green's
/// theorem and the speed, by 5-point Gauss-Legendre on 200 steps of each piece).
fn hollowed_fit_point_plate() -> (Body, f64, f64) {
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
    let fit = [[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [0.0, -110.0], [329.0, -65.7], [500.0, 0.0]];
    let fit: Vec<Vec2> = fit.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
    let pieces = crate::route::curves::fit_beziers(&fit, true).unwrap();
    const X: [f64; 5] = [0.0, -0.538_469_310_105_683_1, 0.538_469_310_105_683_1, -0.906_179_845_938_664, 0.906_179_845_938_664];
    const W: [f64; 5] = [0.568_888_888_888_888_9, 0.478_628_670_499_366_5, 0.478_628_670_499_366_5, 0.236_926_885_056_189_1, 0.236_926_885_056_189_1];
    let (mut area, mut length) = (0.0, 0.0);
    for [p0, p1, p2, p3] in &pieces {
        for i in 0..200 {
            let (a, b) = (f64::from(i) / 200.0, f64::from(i + 1) / 200.0);
            for (x, w) in X.iter().zip(W) {
                let t = 0.5 * (a + b) + 0.5 * (b - a) * x;
                let u = 1.0 - t;
                let at = |c: fn(&Vec2) -> f64| c(p0) * u * u * u + c(p1) * 3.0 * u * u * t + c(p2) * 3.0 * u * t * t + c(p3) * t * t * t;
                let rate = |c: fn(&Vec2) -> f64| 3.0 * (u * u * (c(p1) - c(p0)) + 2.0 * u * t * (c(p2) - c(p1)) + t * t * (c(p3) - c(p2)));
                let (dx, dy) = (rate(|v| v.x), rate(|v| v.y));
                let weight = 0.5 * (b - a) * w;
                length += weight * (dx * dx + dy * dy).sqrt();
                area += weight * 0.5 * (at(|v| v.x) * dy - at(|v| v.y) * dx);
            }
        }
    }
    let segs = pieces.iter().map(|&[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 }).collect();
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let plate = crate::extrude_whole_sides(&Plane::XY, &[region], 0.0, 1.0, &|_, _| true).unwrap().remove(0);
    (crate::shell(&plate, &[], 0.24).unwrap(), area, length)
}

/// #24999: the top outer rim of a 1000 x 200 x 1 plate hollowed to a 0.24 wall, chamfered
/// 0.2. The pick takes the rim itself, not the cavity's rim 0.24 in and 0.24 down; the
/// volume is expected by hand from the outline's area A and length L: the cavity is the
/// outline offset 0.24 inward, A - 0.24 L + pi 0.24^2, over 1 - 2 (0.24); the chamfer takes a
/// triangle of legs 0.2 whose centroid runs 0.2/3 in, so by Pappus 0.02 (L - 2 pi 0.2/3).
#[test]
fn a_chamfer_picks_the_rim_it_is_given_not_a_cavity_rim() {
    use std::f64::consts::PI;
    let (body, area, length) = hollowed_fit_point_plate();
    assert!((area - 160_562.243_8).abs() < 5e-5 && (length - 2_104.550_1).abs() < 5e-5, "A {area}, L {length}");
    let rim = Vec3::new(0.0, -110.0, 1.0);
    let picked = imp::resolve(&body, &[rim]).unwrap();
    let ([e], [[x, y, z]]) = (picked.edges.as_slice(), picked.points.as_slice()) else { panic!("one edge picked") };
    let point = Vec3::new(*x, *y, *z);
    let own = exact_distance(&body, *e, point);
    assert!(own < 1e-9, "the picked edge's middle is {own} off its edge");
    for other in (0..body.edge_count()).filter(|i| i != e) {
        let d = exact_distance(&body, other, point);
        assert!(d > 0.3, "edge {other} is {d} from the middle of edge {e}");
    }
    let wall = 0.24;
    let hollowed = area - (area - wall * length + PI * wall * wall) * (1.0 - 2.0 * wall);
    let want = hollowed - 0.02 * (length - 2.0 * PI * 0.2 / 3.0);
    let out = chamfer(&body, &[rim], 0.2).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
    assert!((volume(&out) - want).abs() < 1e-7 * want, "{} against {want}", volume(&out));
}

/// The words no refusal of the input's geometry may carry (decision 38): those of a missing
/// feature, or the operation's failure said twice.
fn reads_as_missing(words: &str) -> bool {
    words.contains("unported") || words.contains("not supported") || words.matches("the operation failed").count() > 1
}

/// A 14 x 6 x 10 bar and a point on each of its four upright edges: rounds of radius r on two
/// uprights of a 6 mm end face meet when 2r = 6, so 3 mm is the largest radius that fits.
fn bar() -> (Body, [Vec3; 4]) {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(14.0, 6.0, 10.0)).unwrap();
    (b, [Vec3::new(0.0, 0.0, 5.0), Vec3::new(14.0, 0.0, 5.0), Vec3::new(0.0, 6.0, 5.0), Vec3::new(14.0, 6.0, 5.0)])
}

/// A 20 x 20 x 10 block with a boss of radius 10 standing on it, its axis through the block's
/// centre: the boss's foot circle touches each side face of the block, where the top face beside
/// it narrows to a point, so no round of the foot's arc fits there at any size. The pick is on
/// the arc nearest the origin.
fn boss_touching_its_block() -> (Body, Vec3) {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
    let boss = crate::cylinder(Vec3::new(10.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let b = crate::boolean(&block, &boss, crate::BoolOp::Union).unwrap().unwrap();
    let c = 10.0 - 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    (b, Vec3::new(c, c, 10.0))
}

/// A 20 x 16 x 10 block with a slot 6 wide and 5 deep along x (y 5 to 11, from z 5 up), and a
/// point on each of the slot floor's two concave edges. A concave round's ball rests on the
/// floor and on its own wall, its centre r from both; it must clear the other wall, 6 away, so
/// the two rounds fit up to r = 3 (a half-round floor) and no round past 3 fits at all, alone or
/// with the other: past 3 the ball does not fit in the slot.
fn slot() -> (Body, [Vec3; 2]) {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 16.0, 10.0)).unwrap();
    let cutter = box_solid(Vec3::new(-1.0, 5.0, 5.0), Vec3::new(21.0, 11.0, 11.0)).unwrap();
    let b = crate::boolean(&b, &cutter, crate::BoolOp::Cut).unwrap().unwrap();
    (b, [Vec3::new(10.0, 5.0, 5.0), Vec3::new(10.0, 11.0, 5.0)])
}

/// Decision 38: rounds wider than the faces beside their edges are refused as too large, naming
/// the 3 mm that fits, and never as a missing feature.
///
/// Test change (decision 39 / rule B, Brett's 12-14 ruling via scx RB3 80e0e45151): the bar's
/// four uprights at 3.5 used to be refused naming 3; rule B now builds each 6 mm end's two
/// rounds as their `A ∩ B` (a pointed arch, `tests::fillet_consuming_a_side_face_makes_a_full_round`),
/// so they no longer show a refusal. The contract is kept on a round still too large under rule
/// B: the two concave rounds of a 6 mm slot's floor ([`slot`]), whose balls do not fit in the
/// slot past r = 3 (the half width), so 3.5 is refused naming 3.
#[test]
fn a_fillet_too_large_for_its_faces_is_refused_as_too_large_not_unported() {
    let (b, ups) = slot();
    assert!(fillet(&b, &ups, 2.5, FilletTurn::Mitre).is_ok(), "2.5 mm rounds fit the 6 mm slot");
    let e = fillet(&b, &ups, 3.5, FilletTurn::Mitre).unwrap_err();
    let KernelError::TooLarge(why) = e.peeled() else { panic!("{e:?}") };
    let fit = crate::named_fit(why).unwrap();
    assert!(fit > 2.5 && fit <= 3.0 + 1e-6, "{why}");
    let words = e.to_string();
    assert!(words.starts_with("too large: the fillet is larger than the faces beside its edges allow"), "{words}");
    assert!(!reads_as_missing(&words), "{words}");
    // Through the router, as a feature calls it.
    let routed = crate::fillet(&b, &ups, 3.5).unwrap_err().to_string();
    assert!(routed.contains("larger than the faces beside its edges allow") && !reads_as_missing(&routed), "{routed}");
}

/// Decision 38: a round beside a face that narrows to a point is refused for that, in scx's
/// words and with its name for the cause, never as unported or as the operation failing.
#[test]
fn a_round_beside_a_face_narrowing_to_a_point_is_refused_in_scxs_words() {
    let (b, at) = boss_touching_its_block();
    let e = imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[at], &[1.0]).unwrap_err();
    let words = e.to_string();
    assert!(matches!(e.peeled(), KernelError::Refused(_)), "{e:?}");
    assert!(words.starts_with("refused: the fillet cannot be built on the faces beside its edge: "), "{words}");
    assert!(words.contains("narrows to a point") && words.contains("(blend_face_closes_to_point)"), "{words}");
    assert!(!reads_as_missing(&words) && !words.contains("the operation failed"), "{words}");
}

/// The held kernel's blends ([`held`]) sort scx's answers as the kernel's own ([`imp`]) do, on
/// every path that runs scx: both build, or both refuse with the same kind, and never as a
/// missing feature where the geometry refuses. A chamfer by two sides is asked of the bar's two
/// long top edges (3.5 mm along the 6 mm top face from each side: too large), whose faces lean
/// apart along the chooser's direction, as the held kernel asks. (A set-back round runs on
/// solidcore until scx's corners agree, `SETBACK_CORNERS_AGREE`, so it has no scx refusal to
/// sort.)
#[test]
fn every_held_blend_path_classifies_refusals_as_the_kernel_does() {
    use solidcraft_kernel_api::{BackendError, HeldBody};
    let k = crate::scx::ScxKernel;
    let kind = |r: &std::result::Result<(), KernelError>| r.as_ref().err().map(|e| std::mem::discriminant(e.peeled()));
    let held = |r: Option<std::result::Result<std::sync::Arc<dyn HeldBody>, BackendError>>| -> std::result::Result<(), KernelError> {
        r.expect("scx takes the blend").map(|_| ()).map_err(KernelError::from)
    };
    let ours = |r: Result<Body>| r.map(|_| ());
    let round = Kind::Round(FilletTurn::Mitre);
    let sides = crate::ChamferSide::Distance(3.5);
    let (block, ups) = bar();
    let (boss, foot) = boss_touching_its_block();
    let mut refused = 0;
    let tops = [Vec3::new(7.0, 0.0, 10.0), Vec3::new(7.0, 6.0, 10.0)];
    for (body, picks, size, side_picks) in [(&block, &ups[..], 3.5, &tops[..]), (&boss, &[foot][..], 1.0, &[foot][..])] {
        let h = body.scx_held().unwrap();
        let sizes = vec![size; picks.len()];
        let fillet = ours(imp::blend(body, "fillet", round, picks, &sizes));
        let chamfer = ours(imp::blend(body, "chamfer", Kind::Chamfer, picks, &sizes));
        let by_sides = ours(imp::sides(body, side_picks, size, sides, false));
        assert_eq!(kind(&fillet), kind(&imp::blend_dropping(body, "fillet", round, picks, &sizes).map(|_| ())));
        let removing =
            held::fillet_removing(&k, h, picks, size, FilletTurn::Mitre).expect("scx takes the blend").map(|_| ()).map_err(KernelError::from);
        for (path, got, want) in [
            ("fillet", held(held::fillet(&k, h, picks, size, FilletTurn::Mitre)), &fillet),
            ("fillet_removing", removing, &fillet),
            ("fillet_each", held(held::fillet_each(&k, h, picks, &sizes, FilletTurn::Mitre)), &fillet),
            ("chamfer", held(held::chamfer(&k, h, picks, size)), &chamfer),
            ("chamfer_carrying_face", held(held::chamfer_carrying_face(&k, h, picks, size)), &chamfer),
            ("chamfer_sides", held(held::chamfer_sides(&k, h, side_picks, size, sides, false)), &by_sides),
            ("chamfer_sides_carrying_face", held(held::chamfer_sides_carrying_face(&k, h, side_picks, size, sides, false.into())), &by_sides),
        ] {
            assert_eq!(kind(&got), kind(want), "{path} at {picks:?}: held {got:?}, kernel {want:?}");
            if let Err(e @ (KernelError::TooLarge(_) | KernelError::Refused(_))) = &got {
                refused += 1;
                assert!(!reads_as_missing(&e.to_string()), "{path}: {e}");
            }
        }
    }
    assert!(refused >= 4, "both bodies' rounds are refused on each round path: {refused}");
}

/// Rounds of 1 and 1.2 on the two edges of a narrow face (a 0.1 chamfer along a cube's edge)
/// overlap on it, so the corner holds one round at the larger radius (scx PF4027, decision 44).
/// The body is that round's: the cube less 20 R² (1 - π/4), R = 1.2, the chamfer inside it.
/// The smaller pick is not honoured, and the feature says so, naming that pick's edge, the
/// radius asked and the radius built.
#[test]
fn a_smaller_round_across_a_narrow_face_is_built_at_the_larger_and_named() {
    let c = 0.1;
    let chamfered = chamfer(&cube(), &[Vec3::new(20.0, 20.0, 10.0)], c).unwrap();
    let (small, large) = (Vec3::new(20.0, 20.0 - c, 10.0), Vec3::new(20.0 - c, 20.0, 10.0));
    let _ = crate::take_feature_notices();
    let r = fillet_each(&chamfered, &[small, large], &[1.0, 1.2], FilletTurn::Mitre).unwrap();
    assert!(r.validity().is_empty(), "{:?}", r.validity());
    let want = 8000.0 - QUARTER * 1.44 * 20.0;
    assert!((volume(&r) - want).abs() <= 1e-6 * want, "{} vs {want}", volume(&r));
    let notices = crate::take_feature_notices();
    let [said] = notices.as_slice() else { panic!("{notices:?}") };
    let small_at = format!("({:.3}, {:.3}, {:.3})", small.x, small.y, small.z);
    let large_at = format!("({:.3}, {:.3}, {:.3})", large.x, large.y, large.z);
    assert!(said.contains(&format!("the 1 mm round on the edge at {small_at}")), "{said}");
    assert!(said.contains(&format!("the 1.2 mm round on the edge at {large_at}")), "{said}");
    assert!(said.contains("the 1 mm round was not made"), "{said}");
}

/// APP-7: a corner built at a larger round (scx's `CornerAtLarger`, PF4027) names both edges
/// with their places as data: each edge's middle and the edge itself on the body blended, so the
/// view draws them. The 20 mm cube's top front edge (y = 0, z = 20) asked at 1 mm, built at the
/// 2 mm of its top left edge (x = 0, z = 20): the warning says the picked edge, then the other.
#[test]
fn a_corner_built_at_a_larger_round_keeps_both_edges_as_its_places() {
    use scx_brep::op::{Mm, NotHonoured, Warning, WarningKind};
    let b = cube();
    let (front, left) = (edge_at(&b, Vec3::new(10.0, 0.0, 20.0)), edge_at(&b, Vec3::new(0.0, 10.0, 20.0)));
    let ids = b.ids().expect("scx ids");
    let id = |i: usize| ids.edges[i];
    let warning = Warning {
        entity: scx_brep::Entity::Edge(id(front)),
        kind: WarningKind::PickNotHonoured { why: NotHonoured::CornerAtLarger { by: id(left), asked: Mm::new(1.0), built: Mm::new(2.0) } },
    };
    let _ = (crate::take_feature_notices(), crate::take_warning_places());
    let taken = super::unhonoured(b.scx().unwrap(), &b, "fillet", &[warning]);
    assert!(taken.is_empty());
    assert_eq!(crate::take_feature_notices().len(), 1);
    let places = crate::take_warning_places();
    let edges: Vec<_> = places.iter().map(|p| p.edge.as_ref().and_then(|e| e.index)).collect();
    assert_eq!(edges, vec![Some(front), Some(left)], "{places:?}");
    assert_eq!(places.iter().map(|p| p.point).collect::<Vec<_>>(), vec![Some([10.0, 0.0, 20.0]), Some([0.0, 10.0, 20.0])]);
    let on_line = |p: &crate::FailureLocation, fixed: [(usize, f64); 2]| {
        let e = p.edge.as_ref().expect("an edge");
        e.solid == Some(b.solid_id()) && !e.lines.is_empty() && e.lines.iter().flatten().all(|q| fixed.iter().all(|&(i, v)| (q[i] - v).abs() < 1e-9))
    };
    assert!(on_line(&places[0], [(1, 0.0), (2, 20.0)]), "{:?}", places[0]);
    assert!(on_line(&places[1], [(0, 0.0), (2, 20.0)]), "{:?}", places[1]);
}

/// Decision 148 (scx PF6853): the top rim of a hole r 5, its axis 6 from the side x = 0 of a
/// 50 x 50 x 10 block, chamfered or rounded by 2. Its foot on the top is the circle of radius 7
/// about (6, 25), which leaves the block between y = 25 -+ sqrt(7² - 6²): the top's edge at x = 0
/// stops there, and the feature says both places, in words and as data. At 0.9 (radius 5.9) the
/// foot stays inside and nothing is said.
#[test]
fn a_blend_that_cuts_through_an_edge_nobody_picked_names_both_places() {
    let block = box_solid(Vec3::ZERO, Vec3::new(50.0, 50.0, 10.0)).unwrap();
    let hole = crate::cylinder(Vec3::new(6.0, 25.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
    let b = crate::boolean(&block, &hole, crate::BoolOp::Cut).unwrap().unwrap();
    let rim = [Vec3::new(6.0, 30.0, 10.0)];
    let made = |round: bool, size: f64| {
        let _ = (crate::take_feature_notices(), crate::take_warning_places());
        if round { fillet(&b, &rim, size, FilletTurn::Mitre) } else { chamfer(&b, &rim, size) }.unwrap();
        (crate::take_feature_notices(), crate::take_warning_places())
    };
    let half = 13f64.sqrt();
    for round in [false, true] {
        assert_eq!(made(round, 0.9).0, Vec::<String>::new(), "round {round}");
        let (said, places) = made(round, 2.0);
        let [said] = said.as_slice() else { panic!("round {round}: {said:?}") };
        let what = if round { "fillet" } else { "chamfer" };
        assert!(said.starts_with(&format!("the {what} cut through an edge that was not picked")), "{said}");
        assert!(said.contains(&format!("(0.000, {:.3}, 10.000)", 25.0 - half)), "{said}");
        assert!(said.contains(&format!("(0.000, {:.3}, 10.000)", 25.0 + half)), "{said}");
        let mut y: Vec<f64> = places.iter().filter_map(|p| p.point).map(|p| p[1]).collect();
        y.sort_by(f64::total_cmp);
        let [low, high] = y[..] else { panic!("round {round}: {places:?}") };
        assert!((low - 25.0 + half).abs() < 1e-5 && (high - 25.0 - half).abs() < 1e-5, "round {round}: {y:?}");
    }
}

/// A round that scx itself rolled past the edge it was asked to keep (`EdgeRolledPast`, PF9256)
/// says so in the words of a round we ask again rolling past, once for all its edges, and names them:
/// the middles of the cube's upright edge at (0, 0) and of its top edge y = 0.
#[test]
fn a_round_scx_rolls_past_the_edge_says_so_in_the_same_words() {
    use scx_brep::op::{NotHonoured, Warning, WarningKind};
    let b = cube();
    let [upright, top] = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 20.0)].map(|p| b.ids().expect("scx ids").edges[edge_at(&b, p)]);
    let _ = crate::take_feature_notices();
    let warn = |id| Warning { entity: scx_brep::Entity::Edge(id), kind: WarningKind::PickNotHonoured { why: NotHonoured::EdgeRolledPast } };
    let warning = warn(upright);
    for (warnings, place) in [
        (vec![warning], "It is beside the edge at (0.000, 0.000, 10.000)."),
        (vec![warning, warn(top)], "They are beside the edges at (0.000, 0.000, 10.000) and (10.000, 0.000, 20.000)."),
    ] {
        assert!(super::unhonoured(b.scx().unwrap(), &b, "fillet", &warnings).is_empty());
        assert_eq!(crate::take_feature_notices(), vec![format!("{} {place}", super::KEEP_EDGES_ROLLED_PAST)]);
    }
    // A chamfer in a chamfer's, once for all its edges.
    assert!(super::unhonoured(b.scx().unwrap(), &b, "chamfer", &[warning, warning]).is_empty());
    assert_eq!(crate::take_feature_notices(), vec![super::KEEP_EDGES_CHAMFER_CUT_PAST.to_string()]);
}

/// A blend whose read for cut edges ran out of work says that it is not known, not that nothing
/// was cut (scx's `BlendCutsUnread`).
#[test]
fn a_blend_not_read_for_cut_edges_says_so() {
    use scx_brep::op::{Warning, WarningKind};
    let b = cube();
    let id = b.ids().expect("scx ids").edges[0];
    let _ = crate::take_feature_notices();
    let warning = Warning { entity: scx_brep::Entity::Edge(id), kind: WarningKind::BlendCutsUnread };
    assert!(super::unhonoured(b.scx().unwrap(), &b, "fillet", &[warning]).is_empty());
    let said = crate::take_feature_notices();
    assert!(matches!(said.as_slice(), [s] if s.contains("the fillet is complete") && s.contains("no room left to look")), "{said:?}");
}

/// `r` on the edge of a face `wide` across, the other face deeper than the round: the area its section
/// loses keeping the face's far edge, and rolling past it. The ball is tangent to the deep face. Kept, it
/// passes through the far edge, its centre `c = sqrt(r^2 - (r - wide)^2)` along the deep face from the
/// picked edge, and `x` across the face it takes `c - sqrt(r^2 - (r - x)^2)`. Rolled past, it is tangent to
/// the face's plane, and takes `r - sqrt(r^2 - (r - x)^2)`.
fn wide_round(r: f64, wide: f64) -> (f64, f64) {
    let under = |u: f64| 0.5 * (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin());
    let chords = under(r) - under(r - wide);
    let c = (r * r - (r - wide) * (r - wide)).sqrt();
    (c * wide - chords, r * wide - chords)
}

/// What a round takes off a body, and what the feature says of it, by `overflow`.
fn taken(b: &Body, picks: &[Vec3], sizes: &[f64], overflow: FilletOverflow) -> Result<(f64, Vec<String>)> {
    let _scope = fillet_overflow_scope(overflow);
    let _ = crate::take_feature_notices();
    let made = crate::fillet_each(b, picks, sizes, FilletTurn::Mitre)?;
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    Ok((volume(b) - volume(&made), crate::take_feature_notices()))
}

/// Behaviour decision 214 (scx PF7336): a bar 3 wide, 20 long and 40 deep, a top edge rounded 5 with and
/// without the opposite bottom edge rounded 1. A round of 5 on the 3 mm top keeps the top's far edge
/// whatever else is picked (3.8393 mm2 of section). A fillet from before keeps it only alone, and
/// otherwise rolls past it (5.0916 mm2) and says so, naming the edge. An edge picked twice is one edge.
#[test]
fn a_wide_round_keeps_the_far_edge_beside_others_and_an_older_one_only_alone() {
    let bar = box_solid(Vec3::ZERO, Vec3::new(3.0, 20.0, 40.0)).unwrap();
    let (kept, rolled) = wide_round(5.0, 3.0);
    assert!((kept - 3.8393).abs() < 5e-5 && (rolled - 5.0916).abs() < 5e-5, "{kept} {rolled}");
    let (top, other) = (Vec3::new(0.0, 10.0, 40.0), Vec3::new(3.0, 10.0, 0.0));
    let small = QUARTER * 20.0;
    for (picks, sizes, overflow, want, says) in [
        (vec![top], vec![5.0], FilletOverflow::KeepEdges, 20.0 * kept, false),
        (vec![top], vec![5.0], FilletOverflow::KeepAlone, 20.0 * kept, false),
        (vec![top, top], vec![5.0, 5.0], FilletOverflow::KeepAlone, 20.0 * kept, false),
        (vec![top], vec![5.0], FilletOverflow::RollPast, 20.0 * rolled, false),
        (vec![top, other], vec![5.0, 1.0], FilletOverflow::KeepEdges, 20.0 * kept + small, false),
        (vec![top, other], vec![5.0, 1.0], FilletOverflow::KeepAlone, 20.0 * rolled + small, true),
        (vec![top, other], vec![5.0, 1.0], FilletOverflow::RollPast, 20.0 * rolled + small, false),
    ] {
        let (got, said) = taken(&bar, &picks, &sizes, overflow).unwrap();
        assert!((got - want).abs() < 1e-6, "{overflow:?} {sizes:?}: {got}, not {want}");
        match said.as_slice() {
            [] => assert!(!says, "{overflow:?} {sizes:?}"),
            [one] => assert!(
                says && one.contains("still rolls past that edge beside the edge at (0.000, 10.000, 40.000).")
                    && one.contains("Keep Edges off and on"),
                "{overflow:?} {sizes:?}: {one}"
            ),
            more => panic!("{more:?}"),
        }
    }
}

/// The same bar with its top edge in two pieces of one line, both picked. scx joins them, so it is a
/// blend of one edge before and after decision 214, and an older fillet keeps the far edge there too.
/// Beside another pick it rolls past.
#[test]
fn an_older_fillet_of_an_edge_in_pieces_keeps_the_far_edge_as_of_one() {
    let bar = box_solid(Vec3::ZERO, Vec3::new(3.0, 20.0, 40.0)).unwrap();
    let edge = bar.ids().unwrap().edges[edge_at(&bar, Vec3::new(0.0, 10.0, 40.0))];
    let brep = bar.scx().unwrap();
    let scx_brep::EdgeShape::Curve { interval, .. } = brep.edge(edge).unwrap().shape() else { panic!("a line") };
    let t = 0.5 * (interval.min() + interval.max());
    let halves = crate::scx::with_cx(|cx| scx_local::split_edge(brep, edge, t, cx)).unwrap();
    let bar = Body::of_scx(ScxBody::hold_with(halves.done.body, None));
    let (kept, rolled) = wide_round(5.0, 3.0);
    let pieces = [Vec3::new(0.0, 5.0, 40.0), Vec3::new(0.0, 15.0, 40.0)];
    assert_ne!(edge_at(&bar, pieces[0]), edge_at(&bar, pieces[1]));
    let (got, said) = taken(&bar, &pieces, &[5.0, 5.0], FilletOverflow::KeepAlone).unwrap();
    assert!((got - 20.0 * kept).abs() < 1e-6 && said.is_empty(), "{got}: {said:?}");
    let picks = [pieces[0], pieces[1], Vec3::new(3.0, 10.0, 0.0)];
    let (got, said) = taken(&bar, &picks, &[5.0, 5.0, 1.0], FilletOverflow::KeepAlone).unwrap();
    assert!((got - 20.0 * (rolled + QUARTER)).abs() < 1e-6 && said.len() == 1, "{got}: {said:?}");
}

/// A step 0.2 high on a block, its 10 mm top edge rounded 1 beside another edge rounded 1. A round of
/// several edges kept the step's foot before decision 214 too (179), so an older fillet does, and has
/// nothing to say. Rolling past, which its outside edges ask for, would cross the foot.
#[test]
fn an_older_fillet_of_several_edges_keeps_a_steps_foot_as_it_did() {
    let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 20.0)).unwrap();
    let step = box_solid(Vec3::new(0.0, 0.0, 20.0), Vec3::new(10.0, 10.0, 20.2)).unwrap();
    let part = crate::boolean(&block, &step, crate::BoolOp::Union).unwrap().unwrap();
    let foot = 10.0 * wide_round(1.0, 0.2).0;
    let past = 10.0 * wide_round(1.0, 0.2).1;
    let picks = [Vec3::new(10.0, 2.0, 20.2), Vec3::new(20.0, 5.0, 0.0)];
    for (overflow, want) in [(FilletOverflow::KeepEdges, foot), (FilletOverflow::KeepAlone, foot), (FilletOverflow::RollPast, past)] {
        let (got, said) = taken(&part, &picks, &[1.0, 1.0], overflow).unwrap();
        assert!((got - (want + 10.0 * QUARTER)).abs() < 1e-6, "{overflow:?}: {got}, not {want} and the other");
        assert!(said.is_empty(), "{overflow:?}: {said:?}");
    }
}

/// The exception decision 214 states: a ball of radius 10 in the ring groove (12, 5) of a turned cube, the
/// round of 1.25 between them kept on the groove's rim (scx's `past_the_rim_the_ball_rolls_on_it`: it adds
/// 15.561031532 mm3, by quadrature of the region), with a bar 3 wide on top whose edge is rounded 5 in
/// the same fillet. An older fillet rolled past the bar's far edge and kept the groove's rim, which no one
/// setting of scx gives. It keeps both now and says that its shape changed, naming the bar's edge. With a
/// narrow round on the bar instead there is nothing to choose, and nothing to say.
#[test]
fn an_older_fillet_with_a_grooves_rim_and_a_wide_round_says_that_its_shape_changed() {
    let join = |a: &Body, b: &Body, op| crate::boolean(a, b, op).unwrap().unwrap();
    let cube = box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let turned = crate::cylinder(Vec3::new(0.0, 0.0, -11.0), Vec3::new(0.0, 0.0, 1.0), 11.0, 22.0).unwrap();
    let waist = join(&cube, &turned, crate::BoolOp::Intersect);
    let groove = join(&waist, &crate::torus(Vec3::ZERO, 12.0, 5.0).unwrap(), crate::BoolOp::Cut);
    let ball = join(&groove, &crate::sphere(Vec3::ZERO, 10.0).unwrap(), crate::BoolOp::Union);
    let bar = box_solid(Vec3::new(-1.5, -4.0, 9.0), Vec3::new(1.5, 4.0, 50.0)).unwrap();
    let part = join(&ball, &bar, crate::BoolOp::Union);
    // where the ball meets the groove above z = 0, four points of the circle
    let rho = 219.0 / 24.0;
    let z = (100.0_f64 - rho * rho).sqrt();
    let d = rho * std::f64::consts::FRAC_1_SQRT_2;
    let ring = [[d, d], [-d, d], [-d, -d], [d, -d]].map(|[x, y]| Vec3::new(x, y, z));
    let picks: Vec<Vec3> = ring.into_iter().chain([Vec3::new(-1.5, 0.0, 50.0)]).collect();
    let added = 15.561_031_532;
    let (kept, _) = wide_round(5.0, 3.0);
    for (size, off, says) in [(5.0, 8.0 * kept, true), (1.0, 8.0 * QUARTER, false)] {
        let sizes = [1.25, 1.25, 1.25, 1.25, size];
        let (got, said) = taken(&part, &picks, &sizes, FilletOverflow::KeepAlone).unwrap();
        assert!((got - (off - added)).abs() < 2e-5, "{size}: {got}, not {}", off - added);
        match said.as_slice() {
            [] => assert!(!says),
            [one] => assert!(says && one.contains("its shape changed") && one.contains("(-1.500, 0.000, 50.000)"), "{one}"),
            more => panic!("{more:?}"),
        }
    }
}

/// A pattern's or mirror's copy of an older fillet (decision 214) rolls past every edge, as copies did, and
/// names the edges where keeping them would have changed it: the 3 mm wide bar's far edge, alone or not,
/// and the 0.2 high step's foot. Where the round fits its faces it says nothing.
#[test]
fn a_copy_of_an_older_fillet_rolls_past_and_names_the_edges() {
    let bar = box_solid(Vec3::ZERO, Vec3::new(3.0, 20.0, 40.0)).unwrap();
    let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 20.0)).unwrap();
    let step = box_solid(Vec3::new(0.0, 0.0, 20.0), Vec3::new(10.0, 10.0, 20.2)).unwrap();
    let part = crate::boolean(&block, &step, crate::BoolOp::Union).unwrap().unwrap();
    let (top, other) = (Vec3::new(0.0, 10.0, 40.0), Vec3::new(3.0, 10.0, 0.0));
    let past = 20.0 * wide_round(5.0, 3.0).1;
    for (body, picks, sizes, want, names) in [
        (&bar, vec![top], vec![5.0], past, Some("beside the edge at (0.000, 10.000, 40.000).")),
        (&bar, vec![top, other], vec![5.0, 1.0], past + 20.0 * QUARTER, Some("beside the edge at (0.000, 10.000, 40.000).")),
        (&bar, vec![top, other], vec![1.0, 1.0], 40.0 * QUARTER, None),
        (&part, vec![Vec3::new(10.0, 2.0, 20.2)], vec![1.0], 10.0 * wide_round(1.0, 0.2).1, Some("beside the edge at (10.000, 5.000, 20.200).")),
    ] {
        let (got, said) = taken(body, &picks, &sizes, FilletOverflow::CopyRollsPast).unwrap();
        assert!((got - want).abs() < 1e-6, "{sizes:?}: {got}, not {want}");
        match (said.as_slice(), names) {
            ([], None) => {}
            ([one], Some(names)) => assert!(one.contains("its copy still rolls past that edge") && one.contains(names), "{one}"),
            other => panic!("{other:?}"),
        }
    }
}
