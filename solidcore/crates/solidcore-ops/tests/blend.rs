//! Fillets and chamfers against closed forms (the cases of SolidCraft's `core/blend_tests.rs`,
//! on edge, face and vertex indices). Their own test binary: each holds the process kernel for
//! seconds.
#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)] // test helpers
use solidcore::math::det;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use common::*;

use std::f64::consts::PI;
use std::io::Read as _;

use solidcore::blend::definition_check::surface_kind_name;
use solidcore::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::Kernel;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::{edge_closest_point, face_bounding_box};
use solidcore::surface::ball_patch::{BallPatch, ON_SPHERE_REL_TOL};
use solidcore::surface::procedural_blend::{BlendRef, ProceduralBlend};
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::api_files::write_brep_to_file;
use solidcore::topology::brep_data_write::FromBrepEnv;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::EdgeuseId;
use solidcore::topology::{edge, loopuse};
use solidcore::{EdgeId, FaceId, Point2, Vec3};
use solidcore_record::brep::Brep as Record;

use solidcore_ops::blend::fillet_two_distances;
use solidcore_ops::sweep::{extrude, loft_to_point, Curve, DraftCorner, SweepFrame};
use solidcore_ops::{
    blend, blend_ordered, blend_with, chamfer_sides, chamfer_sides_facing, edge_faces_along,
    edges_share_wedge, fillet_variable, fillet_variable_from, make_box, make_cone, make_cylinder,
    tangent_chain, Blend, BlendOptions, Body, ChamferSecond, CheckLevel, Corners, EdgeOverflow,
    Error, FitKind, Order, SetBack, Turn, Unblendable,
};

#[test]
fn a_slotted_sphere_with_rounded_rims_can_round_its_floor_ring() {
    use solidcore::surface::procedural_blend::exact::ExactClass;
    use solidcore::topology::face::p2 as face;
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::PointClass::{Inside, Outside};
    use solidcore_ops::{make_sphere, BooleanOp};

    all_fixes();
    let sphere_radius = 25.0;
    let half_width = 7.5;
    let floor = 16.0;
    let radius = 1.0;
    let stock = make_sphere([0.0; 3], sphere_radius).unwrap();
    let tool = make_box([-half_width, -30.0, floor], [2.0 * half_width, 60.0, 30.0]).unwrap();
    let body = boolean(stock, tool, BooleanOp::Subtract).unwrap().unwrap();

    // Round both whole wall-to-sphere arcs, including pieces split by the sphere's seam.
    let rim_seeds = [-half_width, half_width].map(|x| {
        let y = 5.0;
        edge_at(
            &body,
            [x, y, (sphere_radius * sphere_radius - x * x - y * y).sqrt()],
        )
    });
    let rim = tangent_chain(&body, None, &rim_seeds, &[], 2.0_f64.to_radians())
        .unwrap()
        .members;
    blend(&body, Blend::Round, &rim, &[2.0], &[], Corners::Filled).unwrap();

    // The reproduction picks the two straight edges and the four turns on the rim
    // rounds directly. Its coordinates on the curved edges are approximate picks.
    let floor_picks = [
        [-half_width, 0.0, floor],
        [-8.195882457590468, 15.766073534529255, floor],
        [-8.195878090402207, -15.766078196027316, floor],
        [half_width, 0.0, floor],
        [8.195878069047849, 15.766078219386133, floor],
        [8.19588234118163, -15.766073659632859, floor],
    ];
    let (k, brep) = kernel_copy(&body);
    let ring = floor_picks.map(|pick| {
        let point = Vec3::from_array(pick);
        let (index, hit, tolerance) = brep
            .edge_list()
            .iter()
            .enumerate()
            .map(|(index, &edge)| {
                let hit = edge_closest_point(&k, &brep, edge, point).unwrap();
                (index, hit.closest, edge::tolerance(&brep, edge).unwrap())
            })
            .min_by(|a, b| a.1.distance.total_cmp(&b.1.distance))
            .unwrap();
        assert!(hit.distance < radius, "pick {pick:?}: {hit:?}");
        assert!((hit.point.z - floor).abs() <= brep.tolerance().max(tolerance));
        index
    });
    let distinct = ring.into_iter().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(distinct.len(), 6, "picks: {ring:?}");
    let rounded = blend(&body, Blend::Round, &ring, &[radius], &[], Corners::Filled).unwrap();
    assert_eq!(rounded.dropped, vec![false; 6]);
    body.check_solid().unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check:?}");
    assert_eq!(body.solid_count().unwrap(), 1);
    assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
    // The eight input faces stay and the six picks each add one band. The
    // wall-to-rim joins and the ends on the sphere each split four vertices in
    // two. The closed sphere boundary gives E = V + F - 2.
    assert_eq!(body.counts().unwrap(), [14, 34, 22]);

    // The two straight floor edges between planes give exact cylinders. The
    // other four floor edges turn on the R2 faces and give procedural rounds.
    {
        let brep = body.kernel();
        let mut cylinders = 0;
        let mut turns = 0;
        for &face_id in brep.face_list() {
            let surface = face::surface(&brep, face_id).unwrap().unwrap();
            match surface.procedural_blend() {
                Some(BlendRef::Exact { round, .. }) if round.class == ExactClass::Line => {
                    assert_eq!(round.radius().to_bits(), radius.to_bits());
                    cylinders += 1;
                }
                Some(BlendRef::Procedural(round)) => {
                    for side in [0, 1] {
                        assert_eq!(
                            round.offset(side).unwrap().abs().to_bits(),
                            radius.to_bits()
                        );
                    }
                    turns += 1;
                }
                _ => {}
            }
        }
        assert_eq!([cylinders, turns], [2, 4]);
    }

    // At y = 0 each concave round is a quarter circle with centre one radius in
    // from the wall and above the floor. The two diagonal probes lie at squared
    // distances 0.72 and 1.28 times r² from that centre.
    for sign in [-1.0, 1.0] {
        for (diagonal, class) in [(0.6, Outside), (0.8, Inside)] {
            let x = half_width - radius + diagonal * radius;
            let z = floor + radius - diagonal * radius;
            assert_eq!(body.classify_point([sign * x, 0.0, z]).unwrap(), class);
        }
    }

    // The rim cuts stop at the floor. The floor's blend balls touch that plane,
    // so the volume removed or added there lies within one diameter of the plane.
    // Below that band the sphere is intact. Above it the whole slot is empty.
    let sphere_volume = 4.0 * PI / 3.0 * sphere_radius.powi(3);
    let cap_height = sphere_radius - (floor - 2.0 * radius);
    let lower = sphere_volume - PI * cap_height.powi(2) * (sphere_radius - cap_height / 3.0);
    // In every section at |x| <= half_width the slot contains a circular segment
    // of at least the radius at |x| = half_width. Integrate that common segment
    // over the slot width to bound the missing volume from below.
    let slice_radius_sq = sphere_radius.powi(2) - half_width.powi(2);
    let z = floor + 2.0 * radius;
    let segment = slice_radius_sq * det::acos(z / slice_radius_sq.sqrt())
        - z * (slice_radius_sq - z * z).sqrt();
    let upper = sphere_volume - 2.0 * half_width * segment;
    let actual = volume(&body);
    assert!(
        (lower..upper).contains(&actual),
        "{actual} vs {lower}..{upper}"
    );
}

/// The two rails cut a triangle from the meridian of the revolved 35-degree lip (#25319).
/// Its area times the circumference at its centroid is the volume removed.
#[test]
fn an_unequal_chamfer_of_a_sharp_lip_cuts_the_triangle_of_its_feet() {
    all_fixes();
    let wedge = 35_f64.to_radians();
    let (bore, height) = (4.0, 8.0);
    let width = height * det::tan(wedge);
    let a = [0.0, bore, 0.0];
    let b = [0.0, bore, -height];
    let c = [0.0, bore + width, -height];
    let meridian = [(a, b), (b, c), (c, a)].map(|(start, end)| Curve::Line { start, end });
    let uncut = PI * height * width * (bore + width / 3.0);

    for (along_cone, second) in [
        (0.5, ChamferSecond::Angle(60_f64.to_radians())),
        (0.5, ChamferSecond::Angle(55_f64.to_radians())),
        (0.5, ChamferSecond::Angle(45_f64.to_radians())),
        (0.5, ChamferSecond::Angle(30_f64.to_radians())),
        (0.5, ChamferSecond::Angle(15_f64.to_radians())),
        (0.5, ChamferSecond::Distance(0.5)),
        // At this ratio the centre is on one support, while the two feet stay distinct.
        (0.5, ChamferSecond::Distance(0.5 * det::cos(wedge))),
        (0.5 * det::cos(wedge), ChamferSecond::Distance(0.5)),
        (0.5, ChamferSecond::Distance(0.2)),
        (0.2, ChamferSecond::Distance(0.5)),
    ] {
        let body =
            solidcore_ops::sweep::revolve(&meridian, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true)
                .unwrap();
        assert!((volume(&body) - uncut).abs() < 1e-9);
        let edge = edge_at(&body, [bore, 0.0, 0.0]);
        let along_bore = match second {
            ChamferSecond::Distance(d) => d,
            ChamferSecond::Angle(theta) => along_cone * det::sin(theta) / det::sin(wedge + theta),
        };
        let cut_area = 0.5 * along_cone * along_bore * det::sin(wedge);
        let centroid = bore + along_cone * det::sin(wedge) / 3.0;
        let expected = uncut - 2.0 * PI * centroid * cut_area;
        // Only the cone's outward normal has a positive Z component.
        chamfer_sides_facing(&body, &[edge], along_cone, second, [0.0, 0.0, 1.0])
            .unwrap_or_else(|e| panic!("{along_cone} / {second:?}: {e}"));
        let (record, _) = body.to_record().unwrap();
        // A new kernel must read the stored geometry without the writer's cached certificates.
        let reopened = built(|fresh| {
            Ok(solidcore_convert::brep::to_kernel(fresh, &record, true)
                .unwrap()
                .0)
        });
        for result in [&body, &reopened] {
            result.check_solid().unwrap();
            assert!(result.check(CheckLevel::All).unwrap().is_valid());
            let actual = volume(result);
            assert!(
                (actual - expected).abs() < 1e-9,
                "{along_cone} / {second:?}: {actual} vs {expected}"
            );
        }
    }
}

/// The block's top front edge, 30 long, between the top (z = 10) and the front (y = 0).
fn top_front(b: &Body) -> usize {
    edge_at(b, [15.0, 0.0, 10.0])
}

/// A caller's judge of a blend's result ([`BlendOptions::judge`]) gets a copy of the result
/// once, on a thread whose calls run as the blend's call: under its stop token and fuel, with
/// its fixes. A result it passes is taken without the level-2 check; one it does not pass still
/// goes to that check, which keeps a valid result; a judge stopping the blend's token stops the
/// blend, the body as it was.
#[test]
fn a_finish_judge_runs_as_the_blend_runs_and_never_refuses_a_valid_result() {
    use solidcore_ops::body::FinishJudge;
    use solidcore_ops::cancel::{self, CancelToken};
    use solidcore_ops::fuel::{self, Fuel};
    use std::sync::Mutex;

    /// Per judge call: the faces of the copy it got (counted by a call of its own), whether a
    /// token was over it, and its fuel.
    static SEEN: Mutex<Vec<(usize, bool, Fuel)>> = Mutex::new(Vec::new());
    fn seen(copy: &Body) {
        let faces = copy.counts().unwrap()[0];
        SEEN.lock()
            .unwrap()
            .push((faces, cancel::current().is_some(), fuel::current()));
    }
    // (each has the judge's signature, `fn(Body) -> Option<bool>`)
    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn passes(copy: Body) -> Option<bool> {
        seen(&copy);
        Some(true)
    }
    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn fails(copy: Body) -> Option<bool> {
        seen(&copy);
        Some(false)
    }
    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn stops(copy: Body) -> Option<bool> {
        seen(&copy);
        cancel::current().unwrap().cancel();
        Some(true)
    }

    all_fixes();
    let round = |judge: fn(Body) -> Option<bool>, fuel: Fuel| {
        let b = block();
        let options = BlendOptions {
            judge: Some(FinishJudge(judge)),
            ..BlendOptions::default()
        };
        let edge = top_front(&b);
        let token = CancelToken::new();
        let made = cancel::within(&token, || {
            fuel::within(fuel, || {
                blend_with(
                    &b,
                    Blend::Round,
                    &[edge],
                    &[2.0],
                    &[],
                    Corners::Filled,
                    options,
                )
            })
        });
        (b, made, std::mem::take(&mut *SEEN.lock().unwrap()))
    };
    // a quarter round of R2 along the 30-long edge: 2 * 2 * 30 * (1 - pi / 4)
    let volume = 6000.0 - 120.0 * (1.0 - PI / 4.0);
    let fuel = Fuel::Limit(1 << 40);
    for judge in [passes as fn(Body) -> Option<bool>, fails] {
        let (b, made, seen) = round(judge, fuel);
        made.unwrap();
        assert_eq!(seen, vec![(7, true, fuel)]);
        assert_eq!(b.counts().unwrap()[0], 7);
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert!(rel(b.volume(1e-10).unwrap(), volume) < 1e-9);
    }
    // (no fuel tank: the token over the blend's call is the caller's own)
    let (b, made, seen) = round(stops, Fuel::Default);
    assert!(matches!(made, Err(Error::Cancelled)), "{made:?}");
    assert_eq!(seen, vec![(7, true, Fuel::Default)]);
    assert_eq!(b.counts().unwrap()[0], 6, "the body as it was");
}

#[test]
fn unequal_upright_and_bottom_rounds_close_all_four_corners() {
    use solidcore_ops::continuity::ContinuityTolerances;
    use solidcore_ops::PointClass::{Inside, Outside};
    use solidcore_record::brep::Surface;

    all_fixes();
    let picks = [
        ([25.0, 0.0, 0.0], 0.5),
        ([50.0, 25.0, 0.0], 0.5),
        ([25.0, 50.0, 0.0], 0.5),
        ([0.0, 25.0, 0.0], 0.5),
        ([0.0, 0.0, 7.5], 2.0),
        ([0.0, 50.0, 7.5], 2.0),
        ([50.0, 0.0, 7.5], 2.0),
        ([50.0, 50.0, 7.5], 2.0),
    ];
    let round = |picks: &[([f64; 3], f64)]| {
        let body = make_box([0.0; 3], [50.0, 50.0, 15.0]).unwrap();
        let (edges, radii): (Vec<_>, Vec<_>) = picks
            .iter()
            .map(|&(point, radius)| (edge_at(&body, point), radius))
            .unzip();
        blend(&body, Blend::Round, &edges, &radii, &[], Corners::Filled).unwrap();
        body.check_solid().unwrap();
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        // The diagonal of an R2 upright crosses at 2 - sqrt(2) from both walls.
        let upright = 2.0 - 2.0_f64.sqrt();
        for (x, y) in [(0.0, 0.0), (0.0, 50.0), (50.0, 0.0), (50.0, 50.0)] {
            let inward = |d: f64| [(x - d).abs(), (y - d).abs(), 7.5];
            assert_eq!(
                body.classify_point(inward(upright - 0.001)).unwrap(),
                Outside
            );
            assert_eq!(
                body.classify_point(inward(upright + 0.001)).unwrap(),
                Inside
            );
        }
        // Away from the corner, the R0.5 rim crosses at 0.5 - 0.5 / sqrt(2).
        let rim = 0.5 - 0.5 / 2.0_f64.sqrt();
        for (d, side) in [(rim - 0.001, Outside), (rim + 0.001, Inside)] {
            for point in [
                [25.0, d, d],
                [25.0, 50.0 - d, d],
                [d, 25.0, d],
                [50.0 - d, 25.0, d],
            ] {
                assert_eq!(body.classify_point(point).unwrap(), side);
            }
        }
        let (record, order) = body.to_record().unwrap();
        let tori: Vec<bool> = record
            .faces
            .iter()
            .map(|face| matches!(face.surface, Surface::Blend { .. } | Surface::Torus { .. }))
            .collect();
        // Each of the four three-round corners is one exact analytic ring torus (major R - r = 1.5,
        // minor r = 0.5, stored as `SurfaceKind::SurfaceOfRevolution` / `Surface::Blend` in the
        // record) joining the vertical R2 cylinder to the R0.5 bottom rounds — zero B-spline
        // setback patches.
        assert_eq!(tori.iter().filter(|&&is_torus| is_torus).count(), 4);
        assert!(record.faces.iter().all(|face| !matches!(
            face.surface,
            Surface::Spline { .. } | Surface::RationalSpline { .. }
        )));
        let seams: Vec<_> = record
            .edges
            .iter()
            .enumerate()
            .filter_map(|(index, edge)| {
                edge.uses
                    .iter()
                    .any(|u| tori[u.face as usize])
                    .then_some(index)
            })
            .collect();
        // Each quarter-torus corner patch has four boundary seams (bottom plane, vertical cylinder,
        // and the two adjacent bottom-edge rounds).
        assert_eq!(seams.len(), 4 * 4);
        let report = body
            .continuity_report(
                &order,
                &seams,
                9,
                ContinuityTolerances {
                    gap_mm: 1e-3,
                    angle_rad: 1.0_f64.to_radians(),
                    curvature_per_mm: 0.0,
                    curvature_change_per_mm2: 0.0,
                    curvature_change_rate_per_mm3: 0.0,
                },
            )
            .unwrap();
        assert!(report.unmeasured.is_empty(), "{:?}", report.unmeasured);
        assert_eq!(report.seams.len(), seams.len());
        for seam in report.seams {
            assert_eq!(seam.stations.len(), 9, "edge {}", seam.edge);
            assert!(
                seam.order_at_stations.is_some_and(|order| order >= 1),
                "{seam:?}"
            );
        }
        // Closed-form Pappus volume for four R = 2 uprights and four r = 0.5 bottom rounds on the
        // 50 x 50 x 15 box:
        //   V = 50*50*15 - 4*15*R^2*(1 - pi/4) - 4*(50 - 2*R)*r^2*(1 - pi/4)
        //       - 2*pi*(R*r^2*(1 - pi/4) - r^3*(5/6 - pi/4)).
        let (big_r, small_r) = (2.0_f64, 0.5_f64);
        let spandrel = 1.0 - 0.25 * PI;
        let expected = 50.0 * 50.0 * 15.0
            - 4.0 * 15.0 * big_r * big_r * spandrel
            - 4.0 * (50.0 - 2.0 * big_r) * small_r * small_r * spandrel
            - 2.0
                * PI
                * (big_r * small_r * small_r * spandrel
                    - small_r.powi(3) * (5.0 / 6.0 - 0.25 * PI));
        let got = body.volume(1e-10).unwrap();
        assert!(rel(got, expected) < 1e-9, "{got} vs {expected}");
        got
    };
    let forward = round(&picks);
    let mut reversed = picks;
    reversed.reverse();
    let backward = round(&reversed);
    assert!(rel(forward, backward) < 1e-9, "{forward} vs {backward}");
}

/// Closed forms recorded in
/// finding `blend.fillet_solver_p5--neighbouring-chamfers-closed-forms`.
/// The overlap of the two removed triangular prisms is integrated over depth w.
fn neighbouring_chamfer_measures(l: f64, a: f64, b: f64, c: f64, d: f64) -> (f64, f64) {
    let m = b.min(d);
    let overlap = a * c * (m - m * m * (1.0 / b + 1.0 / d) / 2.0 + m * m * m / (3.0 * b * d));
    let volume = l * l * l - l * a * b / 2.0 - l * c * d / 2.0 + overlap;
    let area = l * l + (l - c) * (l - a) + l * (l - b)
        - c * det::powi((d - b).max(0.0), 2) / (2.0 * d)
        + l * l
        - c * d / 2.0
        + l * l
        - a * b / 2.0
        + l * (l - d)
        - a * det::powi((b - d).max(0.0), 2) / (2.0 * b)
        + det::hypot(a, b) * (l - c / b * (m - m * m / (2.0 * d)))
        + det::hypot(c, d) * (l - a / d * (m - m * m / (2.0 * b)));
    (volume, area)
}

#[test]
fn neighbouring_unequal_chamfers_build_in_either_history_order() {
    all_fixes();
    let mut failures = Vec::new();
    for scale in [1.0, 0.5, 2.0] {
        for flip_angle in [true, false] {
            for flip_distances in [false, true] {
                for reverse in [false, true] {
                    let case = (scale, flip_angle, flip_distances, reverse);
                    let b = make_box([0.0; 3], [10.0 * scale; 3]).unwrap();
                    let angle = || {
                        chamfer_sides_facing(
                            &b,
                            &[edge_at(&b, [5.0 * scale, 0.0, 10.0 * scale])],
                            scale,
                            ChamferSecond::Angle(PI / 6.0),
                            [0.0, 0.0, if flip_angle { -1.0 } else { 1.0 }],
                        )
                    };
                    let distances = || {
                        chamfer_sides_facing(
                            &b,
                            &[edge_at(&b, [10.0 * scale, 5.0 * scale, 10.0 * scale])],
                            scale,
                            ChamferSecond::Distance(3.0 * scale),
                            [0.0, 0.0, if flip_distances { -1.0 } else { 1.0 }],
                        )
                    };
                    let result = if reverse {
                        distances().unwrap();
                        angle()
                    } else {
                        angle().unwrap();
                        distances()
                    };
                    if let Err(error) = result {
                        failures.push((case, error));
                        continue;
                    }
                    let depth = scale * det::tan(PI / 6.0);
                    let (a, front) = if flip_angle {
                        (depth, scale)
                    } else {
                        (scale, depth)
                    };
                    let (c, right) = if flip_distances {
                        (3.0 * scale, scale)
                    } else {
                        (scale, 3.0 * scale)
                    };
                    let (want_volume, want_area) =
                        neighbouring_chamfer_measures(10.0 * scale, a, front, c, right);
                    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{case:?}");
                    assert_eq!(b.counts().unwrap()[0], 8, "{case:?}");
                    assert!(rel(volume(&b), want_volume) < 1e-9, "{case:?}");
                    assert!(rel(b.area(1e-8).unwrap(), want_area) < 1e-9, "{case:?}");
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn rounds_and_chamfers_take_their_closed_forms() {
    all_fixes();
    // a round of r 2 along 30: (1 - pi/4) r^2 off per unit length
    let b = block();
    let e = top_front(&b);
    let made = blend(&b, Blend::Round, &[e], &[2.0], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false]);
    assert!(made.holes.is_empty());
    assert!(rel(volume(&b), ABC - (1.0 - PI / 4.0) * 4.0 * 30.0) < 1e-9);
    // an equal chamfer of 2 along 30: d^2 / 2 off per unit length
    let b = block();
    blend(
        &b,
        Blend::Chamfer,
        &[top_front(&b)],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(rel(volume(&b), ABC - 2.0 * 30.0) < 1e-9);
    // a chord round of width 2 sqrt 2 between planes at 90 degrees is the round of r 2
    let b = block();
    blend(
        &b,
        Blend::Chord,
        &[top_front(&b)],
        &[2.0 * std::f64::consts::SQRT_2],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(rel(volume(&b), ABC - (1.0 - PI / 4.0) * 4.0 * 30.0) < 1e-8);
    // the curvature round builds and takes off the ball's area
    let b = block();
    blend(
        &b,
        Blend::Curvature,
        &[top_front(&b)],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(rel(volume(&b), ABC - (1.0 - PI / 4.0) * 4.0 * 30.0) < 1e-6);
}

/// #18204: a round on a box's top edge, beside a chamfer of 0.8 on the neighbouring top edge,
/// with a radius a hair over the chamfer's size. The round's lower rail then passes the
/// chamfer's lower corner by `g`, inside the blend's tolerance, and the round's end on the
/// chamfer closes onto that corner. Every radius builds a valid solid; none fails to map the
/// end edge.
///
/// The round takes (1 - pi/4) r^2 off per unit length of its edge, which the chamfer ends
/// between x = 32.2 (at the top) and x = 33 (at the chamfer's foot), so what it removes lies
/// between those two lengths' worth. A larger radius removes more.
#[test]
fn a_round_just_over_a_neighbouring_chamfer_builds() {
    all_fixes();
    let (l, w, h) = (33.0_f64, 8.3_f64, 9.7_f64);
    let chamfer = 0.8_f64;
    let chamfered = l * w * h - chamfer.powi(2) / 2.0 * w;
    let mut last = f64::INFINITY;
    for g in [1.3e-5, 1.5e-5, 1.8e-5, 2.0e-5, 2.5e-5] {
        let b = make_box([0.0, -w / 2.0, 0.0], [l, w, h]).unwrap();
        blend(
            &b,
            Blend::Chamfer,
            &[edge_at(&b, [l, 0.0, h])],
            &[chamfer],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert!(rel(volume(&b), chamfered) < 1e-9, "g {g}");
        let r = chamfer + g;
        let e = edge_at(&b, [l / 2.0, w / 2.0, h]);
        let made = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled);
        assert!(made.is_ok(), "g {g}: {:?}", made.err());
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "g {g}");
        let section = (1.0 - PI / 4.0) * r.powi(2);
        let v = volume(&b);
        assert!(
            v < chamfered - section * (l - chamfer) && v > chamfered - section * l,
            "g {g}: volume {v}"
        );
        assert!(v < last, "g {g}: volume {v} after {last}");
        last = v;
    }
}

/// A post on a plate. The aperture starts exactly at the shared endpoint of the foot edges.
fn post_foot(cutout: bool) -> Body {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    let plate = make_box([0.0; 3], [50.0, 50.0, 4.0]).unwrap();
    let post = make_box([0.0, 0.0, 4.0], [10.0, 10.0, 30.0]).unwrap();
    let joined = boolean(plate, post, BooleanOp::Union).unwrap().unwrap();
    if cutout {
        let aperture = make_box([10.0, 10.0, -1.0], [5.0, 5.0, 6.0]).unwrap();
        boolean(joined, aperture, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    } else {
        joined
    }
}

fn post_foot_edges(body: &Body) -> [usize; 2] {
    [
        edge_at(body, [10.0, 5.0, 4.0]),
        edge_at(body, [5.0, 10.0, 4.0]),
    ]
}

#[test]
fn post_foot_blends_stop_at_a_through_cut_corner() {
    use solidcore_ops::PointClass;
    all_fixes();
    let chamfer = 5.0_f64;
    let round = 2.0_f64;
    for (kind, size, section, diagonal) in [
        (
            Blend::Chamfer,
            chamfer,
            det::powi(chamfer, 2) / 2.0,
            chamfer / 2.0,
        ),
        (
            Blend::Round,
            round,
            det::powi(round, 2) * (1.0 - PI / 4.0),
            round * (1.0 - std::f64::consts::FRAC_1_SQRT_2),
        ),
    ] {
        for reverse in [false, true] {
            let body = post_foot(true);
            let mut edges = post_foot_edges(&body);
            if reverse {
                edges.reverse();
            }
            let made = blend(&body, kind, &edges, &[size], &[], Corners::Filled).unwrap();
            assert_eq!(made.dropped, [false, false]);
            assert!(made.holes.is_empty());
            assert_eq!(body.solid_count().unwrap(), 1);
            assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
            assert!(body.check(CheckLevel::All).unwrap().is_valid());

            // The two ten-unit extrusions occupy disjoint plan strips at the aperture.
            let base = 50.0 * 50.0 * 4.0 + 10.0 * 10.0 * 30.0 - 5.0 * 5.0 * 4.0;
            let expected = base + 20.0 * section;
            let actual = volume(&body);
            assert!(
                rel(actual, expected) < 1e-9,
                "{kind:?}: {actual} != {expected}"
            );

            // The aperture corner below the blend transition and the post corner above it
            // remain distinct edges. Both blends end at the vertex on that vertical line.
            let _ = vertex_at(&body, [10.0, 10.0, 4.0 + size]);
            assert_ne!(
                edge_at(&body, [10.0, 10.0, 2.0]),
                edge_at(&body, [10.0, 10.0, 5.0 + size])
            );
            for (offset, expected) in [
                (diagonal / 2.0, PointClass::Inside),
                (diagonal, PointClass::OnBoundary),
                (diagonal * 1.5, PointClass::Outside),
            ] {
                for point in [
                    [10.0 + offset, 9.5, 4.0 + offset],
                    [9.5, 10.0 + offset, 4.0 + offset],
                ] {
                    assert_eq!(
                        body.classify_point(point).unwrap(),
                        expected,
                        "{kind:?} at {point:?}"
                    );
                }
            }
            for z in [2.0, 4.25] {
                let point = [10.25, 10.25, z];
                assert_eq!(
                    body.classify_point(point).unwrap(),
                    PointClass::Outside,
                    "{kind:?} at {point:?}"
                );
            }
        }
    }
}

#[test]
fn post_foot_blends_end_separately_with_auto_turns() {
    all_fixes();
    let size = 2.0_f64;
    for (kind, area) in [(Blend::Chamfer, 0.5), (Blend::Round, 1.0 - PI / 4.0)] {
        let body = post_foot(true);
        let made = blend_with(
            &body,
            kind,
            &post_foot_edges(&body),
            &[size],
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Auto,
                ..BlendOptions::default()
            },
        )
        .unwrap();
        assert_eq!(made.dropped, [false; 2]);
        assert!(made.holes.is_empty());
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(body.solid_count().unwrap(), 1);
        let expected = 12_900.0 + 20.0 * area * det::powi(size, 2);
        assert!(rel(volume(&body), expected) < 1e-9, "{kind:?}");
    }
}

#[test]
fn post_foot_blends_at_a_triangular_opening() {
    use solidcore_ops::{boolean::boolean, BooleanOp, PointClass};

    all_fixes();
    let [a, b, c] = [[10.0, 10.0, -1.0], [15.0, 10.0, -1.0], [10.0, 15.0, -1.0]];
    let profile = [(a, b), (b, c), (c, a)].map(|(start, end)| Curve::Line { start, end });
    let original = boolean(
        post_foot(false),
        extrude(
            &profile,
            [0.0, 0.0, 1.0],
            6.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let record = original.to_record().unwrap().0;
    let base = 50.0 * 50.0 * 4.0 + 10.0 * 10.0 * 30.0 - 5.0 * 5.0 * 4.0 / 2.0;
    let to_blend = 4.2_f64;
    for (kind, area) in [
        (Blend::Chamfer, det::powi(to_blend, 2) / 2.0),
        (Blend::Round, det::powi(to_blend, 2) * (1.0 - PI / 4.0)),
    ] {
        let (body, _) = Body::from_record(&record, true).unwrap();
        let edges = post_foot_edges(&body);
        let result = blend(&body, kind, &edges, &[to_blend], &[], Corners::Filled).unwrap();
        assert_eq!(result.dropped, [false, false]);
        assert_eq!(body.solid_count().unwrap(), 1);
        assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        assert!(rel(volume(&body), base + 20.0 * area) < 1e-9, "{kind:?}");
        assert_eq!(
            body.classify_point([11.0, 11.0, 2.0]).unwrap(),
            PointClass::Outside
        );
    }
}

#[test]
fn post_foot_blends_keep_their_clearance_after_rotation() {
    use solidcore_ops::affine::{apply_point, rotation};
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();
    let map = rotation([0.0; 3], [0.0, 0.0, 1.0], PI / 6.0).unwrap();
    let query = [[10.0, 5.0, 4.0], [5.0, 10.0, 4.0]].map(|p| apply_point(&map, p));
    for (kind, section) in [(Blend::Chamfer, 0.5), (Blend::Round, 1.0 - PI / 4.0)] {
        for width in [2.0_f64, 4.2] {
            let clear = post_foot(true);
            clear.transform(&map).unwrap();
            let record = clear.to_record().unwrap().0;
            let (clear, _) = Body::from_record(&record, true).unwrap();
            let edges = query.map(|p| edge_at(&clear, p));
            let result = blend(&clear, kind, &edges, &[width], &[], Corners::Filled).unwrap();
            assert_eq!(result.dropped, [false, false]);
            assert_eq!(clear.to_record().unwrap().0.shells.len(), 1);
            assert!(clear.check(CheckLevel::All).unwrap().is_valid());
            assert!(
                rel(
                    volume(&clear),
                    12_900.0 + 20.0 * section * det::powi(width, 2)
                ) < 1e-9,
                "{kind:?}"
            );
        }

        let boss = make_box([10.5, 4.0, 4.0], [1.0, 2.0, 2.0]).unwrap();
        let blocked = boolean(post_foot(true), boss, BooleanOp::Union)
            .unwrap()
            .unwrap();
        blocked.transform(&map).unwrap();
        let record = blocked.to_record().unwrap().0;
        let edges = query.map(|p| edge_at(&blocked, p));
        let refused = blend(&blocked, kind, &edges, &[4.2], &[], Corners::Filled);
        assert_eq!(blocked.to_record().unwrap().0, record);
        let evidence = solidcore::error::blend::BlendFailure::CornerRefused;
        assert!(
            matches!(&refused, Err(Error::BlendFailed { class, status, phrase })
            if *class == evidence.class() && *status == solidcore::error::SM_ERR && phrase == &evidence.to_string()),
            "{kind:?}: {refused:?}"
        );
    }
}

#[test]
fn post_foot_blends_refuse_a_floor_trim_shifted_into_the_sweep() {
    use solidcore_ops::affine::{apply_point, rotation};
    use solidcore_record::brep::{Curve2, Loop, OrientedEdge, Surface};

    fn floor_loop(record: &mut Record) -> (&mut [OrientedEdge], usize) {
        record
            .faces
            .iter_mut()
            .filter(|face| {
                matches!(&face.surface, Surface::Plane { origin, u_axis, v_axis }
                if origin[2] == 4.0 && u_axis[2] == 0.0 && v_axis[2] == 0.0)
            })
            .flat_map(|face| &mut face.loops)
            .find_map(|ring| {
                let Loop::Edges { edges } = ring else {
                    return None;
                };
                let index = edges.iter().position(|occurrence| {
                    matches!(&occurrence.pcurve, Curve2::Spline { points, .. }
                        if matches!(points.as_slice(), [a, z] if a[0] == 0.0 && z[0] == 10.0))
                })?;
                Some((edges.as_mut_slice(), index))
            })
            .expect("the floor loop at the foot of the post")
    }

    fn uv(occurrence: &mut OrientedEdge) -> &mut [[f64; 2]] {
        let Curve2::Spline { points, .. } = &mut occurrence.pcurve else {
            panic!("the floor trim is a spline");
        };
        points.as_mut_slice()
    }

    all_fixes();
    let map = rotation([0.0; 3], [0.0, 0.0, 1.0], PI / 6.0).unwrap();
    let picks = [[10.0, 5.0, 4.0], [5.0, 10.0, 4.0]].map(|point| apply_point(&map, point));
    let original = post_foot(true);
    original.transform(&map).unwrap();
    let record = original.to_record().unwrap().0;
    for (count, join_neighbors, target_last) in [
        (1, false, false),
        (2, false, false),
        (2, true, false),
        (2, true, true),
    ] {
        let mut shifted = record.clone();
        let rotated_by = if join_neighbors {
            let (loop_edges, index) = floor_loop(&mut shifted);
            let start = (index + usize::from(target_last)) % loop_edges.len();
            loop_edges.rotate_left(start);
            start
        } else {
            0
        };
        let (loop_edges, index) = floor_loop(&mut shifted);
        let moved = if join_neighbors {
            10.0 + 1e-8
        } else {
            10.0_f64.next_up()
        };
        let trim = uv(&mut loop_edges[index]);
        assert_eq!(trim, [[0.0, 10.0], [10.0, 10.0]]);
        for point in trim.iter_mut().take(count) {
            point[1] = moved;
        }
        let expected = trim.to_vec();
        if join_neighbors {
            assert!(loop_edges[index].forward);
            let count = loop_edges.len();
            let previous = index.checked_sub(1).unwrap_or(count - 1);
            let next = (index + 1) % count;
            let neighbors = [(previous, true, 0.0), (next, false, 10.0)];
            for (neighbor, before, u) in neighbors {
                let occurrence = &mut loop_edges[neighbor];
                let slot = usize::from(occurrence.forward == before);
                let endpoint = &mut uv(occurrence)[slot];
                assert_eq!(endpoint[0], u);
                assert!((endpoint[1] - 10.0).abs() < 1e-13);
                endpoint[1] = moved;
            }
            // Records are stored in canonical order. Only the test's edit
            // accesses the circular neighbors from an arbitrary start.
            loop_edges.rotate_right(rotated_by);
        }
        assert_eq!(shifted.edges, record.edges);
        for kind in [Blend::Chamfer, Blend::Round] {
            let (body, _) = Body::from_record(&shifted, true).unwrap();
            let mut before = body.to_record().unwrap().0;
            let (loop_edges, index) = floor_loop(&mut before);
            assert_eq!(uv(&mut loop_edges[index]), expected);
            let edges = picks.map(|point| edge_at(&body, point));
            let result = blend(&body, kind, &edges, &[4.2], &[], Corners::Filled);
            assert!(
                matches!(result, Err(Error::CornerUnsupported { .. })),
                "{kind:?}, shifted endpoints={count}, joined={join_neighbors}: {result:?}"
            );
            assert_eq!(body.to_record().unwrap().0, before);
        }
    }
}

#[test]
fn post_foot_blends_report_a_usable_limit_after_rotation() {
    use solidcore_ops::affine::{apply_point, rotation};

    all_fixes();
    let map = rotation([0.0; 3], [0.0, 0.0, 1.0], PI / 6.0).unwrap();
    let query = [[10.0, 5.0, 4.0], [5.0, 10.0, 4.0]].map(|p| apply_point(&map, p));
    for (kind, fit_kind, section) in [
        (Blend::Chamfer, FitKind::Distance, 0.5),
        (Blend::Round, FitKind::Radius, 1.0 - PI / 4.0),
    ] {
        let original = post_foot(true);
        original.transform(&map).unwrap();
        let (body, _) = Body::from_record(&original.to_record().unwrap().0, true).unwrap();
        let edges = query.map(|p| edge_at(&body, p));
        let before = body.to_record().unwrap().0;
        let refused = blend(&body, kind, &edges, &[6.0], &[], Corners::Filled);
        let Err(Error::TooLarge {
            size,
            kind: reported,
            ..
        }) = refused
        else {
            panic!("{kind:?}: {refused:?}");
        };
        assert_eq!(reported, fit_kind);
        // Rotation preserves the 5 mm support length. The placed certificate
        // can reduce the suggestion by its rounding and tolerance margin.
        assert!(size > 4.2 && size <= 5.0, "{kind:?}: {size}");
        assert_eq!(body.to_record().unwrap().0, before);
        let made = blend(&body, kind, &edges, &[size], &[], Corners::Filled).unwrap();
        assert_eq!(made.dropped, [false; 2]);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        assert!(
            rel(
                volume(&body),
                12_900.0 + 20.0 * section * det::powi(size, 2)
            ) < 1e-9
        );
    }
}

#[test]
fn post_foot_blends_clear_a_distant_cylindrical_bore_after_rotation() {
    use solidcore_ops::affine::{apply_point, rotation};
    use solidcore_ops::{boolean::boolean, BooleanOp, PointClass};

    all_fixes();
    let map = rotation([0.0; 3], [0.0, 0.0, 1.0], PI / 6.0).unwrap();
    let query = [[10.0, 5.0, 4.0], [5.0, 10.0, 4.0]].map(|p| apply_point(&map, p));
    let radius = 1.5_f64;
    let width = 4.2_f64;
    for with_bore in [false, true] {
        let original = post_foot(true);
        let original = if with_bore {
            // Its two circular rims belong to the same plate faces as the cutout.
            let drill = make_cylinder([34.0, 30.0, -1.0], radius, 6.0).unwrap();
            boolean(original, drill, BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        } else {
            original
        };
        original.transform(&map).unwrap();
        let record = original.to_record().unwrap().0;
        let bore_volume = if with_bore {
            4.0 * PI * det::powi(radius, 2)
        } else {
            0.0
        };
        for (kind, section) in [(Blend::Chamfer, 0.5), (Blend::Round, 1.0 - PI / 4.0)] {
            let (body, _) = Body::from_record(&record, true).unwrap();
            let edges = query.map(|p| edge_at(&body, p));
            let result = blend(&body, kind, &edges, &[width], &[], Corners::Filled).unwrap();
            assert_eq!(result.dropped, [false, false], "{kind:?}, bore={with_bore}");
            assert_eq!(body.solid_count().unwrap(), 1);
            assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
            assert!(body.check(CheckLevel::All).unwrap().is_valid());
            let expected = 12_900.0 - bore_volume + 20.0 * section * det::powi(width, 2);
            assert!(
                rel(volume(&body), expected) < 1e-9,
                "{kind:?}, bore={with_bore}"
            );
            let bore_center = if with_bore {
                PointClass::Outside
            } else {
                PointClass::Inside
            };
            let offset = width / 8.0;
            for (point, expected) in [
                ([34.0, 30.0, 2.0], bore_center),
                ([37.0, 30.0, 2.0], PointClass::Inside),
                ([10.0 + offset, 5.0, 4.0 + offset], PointClass::Inside),
                ([5.0, 10.0 + offset, 4.0 + offset], PointClass::Inside),
            ] {
                let point = apply_point(&map, point);
                assert_eq!(body.classify_point(point).unwrap(), expected, "{point:?}");
            }
        }
    }
}

#[test]
fn post_foot_blends_clear_distant_pockets_at_the_same_level_after_rotation() {
    use solidcore_ops::affine::{apply_point, rotation};
    use solidcore_ops::{boolean::boolean, BooleanOp, PointClass};

    all_fixes();
    let map = rotation([0.0; 3], [0.0, 0.0, 1.0], PI / 6.0).unwrap();
    let query = [[10.0, 5.0, 4.0], [5.0, 10.0, 4.0]].map(|p| apply_point(&map, p));
    let width = 4.2_f64;
    for with_pockets in [false, true] {
        for (kind, section) in [(Blend::Chamfer, 0.5), (Blend::Round, 1.0 - PI / 4.0)] {
            let mut original = post_foot(true);
            if with_pockets {
                // The two blind floors lie at z = 2, with no shared vertices or walls.
                for (origin, size) in [
                    ([28.0, 30.0, 2.0], [4.0, 4.0, 3.0]),
                    ([39.0, 37.0, 2.0], [3.0, 5.0, 3.0]),
                ] {
                    let pocket = make_box(origin, size).unwrap();
                    original = boolean(original, pocket, BooleanOp::Subtract)
                        .unwrap()
                        .unwrap();
                }
            }
            original.transform(&map).unwrap();
            let pocket_volume = if with_pockets {
                2.0 * (4.0 * 4.0 + 3.0 * 5.0)
            } else {
                0.0
            };
            let body = original;
            let edges = query.map(|point| edge_at(&body, point));
            let result = blend(&body, kind, &edges, &[width], &[], Corners::Filled)
                .unwrap_or_else(|error| panic!("{kind:?}, pockets={with_pockets}: {error:?}"));
            assert_eq!(
                result.dropped,
                [false, false],
                "{kind:?}, pockets={with_pockets}"
            );
            assert_eq!(body.solid_count().unwrap(), 1);
            assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
            assert!(body.check(CheckLevel::All).unwrap().is_valid());
            let expected = 12_900.0 - pocket_volume + 20.0 * section * det::powi(width, 2);
            assert!(
                rel(volume(&body), expected) < 1e-9,
                "{kind:?}, pockets={with_pockets}"
            );
            for [x, y] in [[30.0, 32.0], [40.5, 39.5]] {
                for (z, class) in [
                    (1.0, PointClass::Inside),
                    (
                        3.0,
                        if with_pockets {
                            PointClass::Outside
                        } else {
                            PointClass::Inside
                        },
                    ),
                ] {
                    let point = apply_point(&map, [x, y, z]);
                    assert_eq!(
                        body.classify_point(point).unwrap(),
                        class,
                        "{kind:?}: {point:?}"
                    );
                }
            }
            let offset = width / 8.0;
            for point in [
                [10.0 + offset, 5.0, 4.0 + offset],
                [5.0, 10.0 + offset, 4.0 + offset],
            ] {
                let point = apply_point(&map, point);
                assert_eq!(body.classify_point(point).unwrap(), PointClass::Inside);
            }
        }
    }
}

#[test]
fn post_foot_blends_clear_a_distant_ramped_pocket_after_rotation() {
    use solidcore_ops::affine::{apply_point, rotation};
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();
    // A shallow ramp meets the plate top and has the same dominant normal
    // axis. The pocket is well outside both blend arms.
    let a = [30.0, 30.0, 2.0];
    let b = [35.0, 30.0, 3.0];
    let c = [35.0, 30.0, 5.0];
    let d = [30.0, 30.0, 5.0];
    let profile = [(a, b), (b, c), (c, d), (d, a)].map(|(start, end)| Curve::Line { start, end });
    let pocket = extrude(
        &profile,
        [0.0, 1.0, 0.0],
        4.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let original = boolean(post_foot(true), pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let cut_volume = 5.0 * 4.0 * (2.0 + 1.0) / 2.0;
    assert!(rel(volume(&original), 12_900.0 - cut_volume) < 1e-9);
    let map = rotation([0.0; 3], [0.0, 0.0, 1.0], PI / 6.0).unwrap();
    original.transform(&map).unwrap();
    let width = 4.2_f64;
    for (kind, section) in [(Blend::Chamfer, 0.5), (Blend::Round, 1.0 - PI / 4.0)] {
        let body = original.copy().unwrap();
        let edges =
            [[10.0, 5.0, 4.0], [5.0, 10.0, 4.0]].map(|p| edge_at(&body, apply_point(&map, p)));
        let result = blend(&body, kind, &edges, &[width], &[], Corners::Filled)
            .unwrap_or_else(|error| panic!("{kind:?}: {error:?}"));
        assert_eq!(result.dropped, [false, false]);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        let expected = 12_900.0 - cut_volume + 20.0 * section * det::powi(width, 2);
        assert!(rel(volume(&body), expected) < 1e-9, "{kind:?}");
    }
}

#[test]
fn post_foot_blends_leave_the_body_intact_when_the_opening_is_too_short() {
    all_fixes();
    for (kind, fit_kind, section) in [
        (Blend::Chamfer, FitKind::Distance, 25.0 / 2.0),
        (Blend::Round, FitKind::Radius, 25.0 * (1.0 - PI / 4.0)),
    ] {
        let body = post_foot(true);
        let counts = body.counts().unwrap();
        let edges = post_foot_edges(&body);
        let result = blend(&body, kind, &edges, &[6.0], &[], Corners::Filled);
        let Err(Error::TooLarge {
            size,
            kind: reported,
            at: Some(at),
            ..
        }) = result
        else {
            panic!("{result:?}");
        };
        assert_eq!(size, 5.0);
        assert_eq!(reported, fit_kind);
        assert!([[10.0, 5.0, 4.0], [5.0, 10.0, 4.0]].contains(&at));
        assert_eq!(body.counts().unwrap(), counts);
        assert!(rel(volume(&body), 12_900.0) < 1e-9);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());

        let made = blend(&body, kind, &edges, &[size], &[], Corners::Filled).unwrap();
        assert_eq!(made.dropped, [false; 2]);
        assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
        assert!(rel(volume(&body), 12_900.0 + 20.0 * section) < 1e-9);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
    }
}

#[test]
fn post_foot_blends_certify_the_limit_with_a_rounded_vertex() {
    all_fixes();
    let (mut record, _) = post_foot(true).to_record().unwrap();
    let exact = [10.0_f64, 0.0, 4.0];
    let displaced = [exact[0].next_down(), exact[1], exact[2]];
    // The application fixture's glued vertex is one ulp off the three exact planes.
    // Only the vertex is changed. The plane supports and line carriers stay exact.
    let vertex = record
        .vertices
        .iter_mut()
        .find(|vertex| vertex.point == exact)
        .unwrap();
    vertex.point = displaced;
    for (kind, fit_kind, section) in [
        (Blend::Chamfer, FitKind::Distance, 25.0 / 2.0),
        (Blend::Round, FitKind::Radius, 25.0 * (1.0 - PI / 4.0)),
    ] {
        let (input, _) = Body::from_record(&record, true).unwrap();
        let (before, _) = input.to_record().unwrap();
        assert!(before
            .vertices
            .iter()
            .any(|vertex| vertex.point == displaced));
        let refused = blend(
            &input,
            kind,
            &post_foot_edges(&input),
            &[6.0],
            &[],
            Corners::Filled,
        );
        assert!(
            matches!(refused, Err(Error::TooLarge { size, kind: reported, at: Some(_), .. })
                if size == 5.0 && reported == fit_kind),
            "{kind:?}: {refused:?}",
        );
        assert_eq!(input.to_record().unwrap().0, before);
        assert!(rel(volume(&input), 12_900.0) < 1e-9);
        assert!(input.check(CheckLevel::All).unwrap().is_valid());

        // The independently reopened input builds exactly at the advertised limit.
        let (body, _) = Body::from_record(&record, true).unwrap();
        let made = blend(
            &body,
            kind,
            &post_foot_edges(&body),
            &[5.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert_eq!(made.dropped, [false; 2]);
        assert!(made.holes.is_empty());
        assert_eq!(body.solid_count().unwrap(), 1);
        assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        assert!(rel(volume(&body), 12_900.0 + 20.0 * section) < 1e-9);
    }
}

#[test]
fn post_foot_blends_do_not_report_a_limit_with_an_obstructed_sweep() {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();
    for (kind, fit_kind, section) in [
        (Blend::Chamfer, FitKind::Distance, 1.0 / 2.0),
        (Blend::Round, FitKind::Radius, 1.0 - PI / 4.0),
    ] {
        for (point, obstructs) in [([10.5, 4.0, 4.0], true), ([20.0, 20.0, 4.0], false)] {
            for asked in [0.25, 4.75, 5.0, 6.0] {
                let boss = make_box(point, [1.0, 2.0, 2.0]).unwrap();
                let body = boolean(post_foot(true), boss, BooleanOp::Union)
                    .unwrap()
                    .unwrap();
                let edges = post_foot_edges(&body);
                let before = body.to_record().unwrap().0;
                let result = blend(&body, kind, &edges, &[asked], &[], Corners::Filled);
                if obstructs && asked >= 4.75 {
                    assert!(
                        result.is_err() && !matches!(result, Err(Error::TooLarge { .. })),
                        "{kind:?} at {point:?}, {asked} mm: {result:?}",
                    );
                } else if asked == 6.0 {
                    assert!(
                        matches!(result, Err(Error::TooLarge { size: 5.0, kind, .. }) if kind == fit_kind),
                        "{kind:?} at {point:?}, {asked} mm: {result:?}",
                    );
                } else {
                    let made = result.unwrap();
                    assert_eq!(made.dropped, [false, false]);
                    assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
                    // This boss stays separate from the two strips and contributes 4 mm³.
                    assert!(rel(volume(&body), 12_904.0 + 20.0 * section * asked * asked) < 1e-9);
                    assert!(body.check(CheckLevel::All).unwrap().is_valid());
                    continue;
                }
                assert_eq!(body.to_record().unwrap().0, before);
                assert!(rel(volume(&body), 12_904.0) < 1e-9);
                assert!(body.check(CheckLevel::All).unwrap().is_valid());
            }
        }
    }
}

#[test]
fn post_foot_blends_check_clearance_when_the_rail_coordinate_rounds() {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();
    let width = 4.2_f64;
    for (kind, section) in [
        (Blend::Chamfer, det::powi(width, 2) / 2.0),
        (Blend::Round, det::powi(width, 2) * (1.0 - PI / 4.0)),
    ] {
        let clear = post_foot(true);
        blend(
            &clear,
            kind,
            &post_foot_edges(&clear),
            &[width],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert!(rel(volume(&clear), 12_900.0 + 20.0 * section) < 1e-9);
        assert_eq!(clear.to_record().unwrap().0.shells.len(), 1);
        assert!(clear.check(CheckLevel::All).unwrap().is_valid());

        let raised = make_box([10.5, 4.0, 4.0], [1.0, 2.0, 2.0]).unwrap();
        let blocked = boolean(post_foot(true), raised, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let original = blocked.to_record().unwrap().0;
        let result = blend(
            &blocked,
            kind,
            &post_foot_edges(&blocked),
            &[width],
            &[],
            Corners::Filled,
        );
        let expected = solidcore::error::blend::BlendFailure::CornerRefused;
        let Err(Error::BlendFailed {
            class,
            status,
            phrase,
        }) = result
        else {
            panic!("{kind:?}: {result:?}");
        };
        assert_eq!(class, expected.class());
        assert_eq!(status, solidcore::error::SM_ERR);
        assert_eq!(phrase, expected.to_string());
        assert_eq!(blocked.to_record().unwrap().0, original);
        assert!(rel(volume(&blocked), 12_904.0) < 1e-9);
    }
}

#[test]
fn post_foot_blends_do_not_report_a_fit_below_section_resolution() {
    all_fixes();
    for (kind, zone, requests) in [
        (Blend::Chamfer, 1.0, [6.0, 9.0]),
        (Blend::Round, 1.0, [8.5, 9.0]),
    ] {
        // The plate still has exact supports. Its coarse B-rep zone puts the
        // 5 mm cross section below the preparation's resolution for this kind.
        let body = post_foot(true);
        body.kernel().set_tolerance(zone);
        let picks = post_foot_edges(&body);
        let before = body.to_record().unwrap().0;
        for asked in requests {
            let result = blend(&body, kind, &picks, &[asked], &[], Corners::Filled);
            match (kind, result) {
                (
                    Blend::Chamfer,
                    Err(Error::BlendFailed {
                        class,
                        status,
                        phrase,
                    }),
                ) => {
                    use solidcore::error::blend::BlendFailure;
                    let expected = BlendFailure::SizeBelowResolution {
                        size: 5.0,
                        tolerance: zone,
                    };
                    assert_eq!(class, expected.class());
                    assert_eq!(status, solidcore::error::SM_ERR_INVALID_INPUT);
                    assert_eq!(phrase, expected.to_string());
                }
                (
                    Blend::Round,
                    Err(Error::RoundTooSmall {
                        edge,
                        turn,
                        tolerance,
                        smallest,
                    }),
                ) => {
                    assert!(picks.contains(&edge));
                    assert!((turn - PI / 2.0).abs() < 1e-12);
                    assert_eq!(tolerance, zone);
                    // At a right angle the chord is sqrt(2) times the section
                    // radius. The minimum width is eight zones plus the
                    // kernel's one-part-per-million construction margin.
                    let chord_limit = 8.0 * zone * 1.000_001 / std::f64::consts::SQRT_2;
                    let sagitta_limit = zone / (std::f64::consts::SQRT_2 - 1.0);
                    assert!((smallest - chord_limit.max(sagitta_limit)).abs() < 1e-12);
                    assert!(5.0 < smallest && smallest < asked);
                }
                (_, other) => panic!("{kind:?} with zone {zone}, {asked} mm: {other:?}"),
            }
            assert_eq!(body.to_record().unwrap().0, before);
            assert_eq!(body.kernel().tolerance(), zone);
        }
    }
}

#[test]
fn post_foot_blends_report_the_shortest_support_across_independent_pairs() {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();
    for (kind, fit_kind, area) in [
        (Blend::Chamfer, FitKind::Distance, 9.0 / 2.0),
        (Blend::Round, FitKind::Radius, 9.0 * (1.0 - PI / 4.0)),
    ] {
        let post = make_box([40.0, 0.0, 4.0], [10.0, 10.0, 30.0]).unwrap();
        let aperture = make_box([37.0, 10.0, -1.0], [3.0, 5.0, 6.0]).unwrap();
        let joined = boolean(post_foot(true), post, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let body = boolean(joined, aperture, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let counts = body.counts().unwrap();
        let before = 15_840.0;
        let edges = [
            [10.0, 5.0, 4.0],
            [40.0, 5.0, 4.0],
            [5.0, 10.0, 4.0],
            [45.0, 10.0, 4.0],
        ]
        .map(|point| edge_at(&body, point));
        let result = blend(&body, kind, &edges, &[6.0], &[], Corners::Filled);
        let Err(Error::TooLarge {
            size,
            kind: reported,
            at: Some(at),
            ..
        }) = result
        else {
            panic!("{result:?}");
        };
        assert_eq!(size, 3.0);
        assert_eq!(reported, fit_kind);
        assert_eq!(at, [40.0, 5.0, 4.0]);
        assert_eq!(body.counts().unwrap(), counts);
        assert!(rel(volume(&body), before) < 1e-9);

        let made = blend(&body, kind, &edges, &[size], &[], Corners::Filled).unwrap();
        assert_eq!(made.dropped, [false; 4]);
        assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
        assert!(rel(volume(&body), before + 40.0 * area) < 1e-9);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
    }
}

#[test]
fn post_foot_blends_keep_the_mitre_without_a_through_cut() {
    use solidcore_ops::PointClass;
    all_fixes();
    for (kind, arms, mitre) in [
        (Blend::Chamfer, 10.0, 1.0 / 3.0),
        (Blend::Round, 20.0 * (1.0 - PI / 4.0), 5.0 / 3.0 - PI / 2.0),
    ] {
        let body = post_foot(false);
        blend(
            &body,
            kind,
            &post_foot_edges(&body),
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        // The ordinary mitre adds a square of the profile width at each height. For size one,
        // integrating (1 - z)^2 or (1 - sqrt(1 - (z - 1)^2))^2 gives the mitre volume above.
        let expected = 13_000.0 + arms + mitre;
        let actual = volume(&body);
        assert!(
            rel(actual, expected) < 1e-9,
            "{kind:?}: {actual} != {expected}"
        );
        assert_eq!(
            body.classify_point([10.25, 10.25, 4.25]).unwrap(),
            PointClass::Inside
        );
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
    }
}

#[test]
fn post_foot_blends_stop_at_two_independent_cutout_corners_in_one_call() {
    use solidcore_ops::PointClass;
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();
    let chamfer = 5.0_f64;
    let round = 2.0_f64;
    for (kind, size, section) in [
        (Blend::Chamfer, chamfer, det::powi(chamfer, 2) / 2.0),
        (Blend::Round, round, det::powi(round, 2) * (1.0 - PI / 4.0)),
    ] {
        // Reflect the post and aperture across x = 25, leaving both on one plate.
        let post = make_box([40.0, 0.0, 4.0], [10.0, 10.0, 30.0]).unwrap();
        let aperture = make_box([35.0, 10.0, -1.0], [5.0, 5.0, 6.0]).unwrap();
        let joined = boolean(post_foot(true), post, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let body = boolean(joined, aperture, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let (input, _) = body.to_record().unwrap();
        let pick = |body: &Body| {
            [
                [10.0, 5.0, 4.0],
                [40.0, 5.0, 4.0],
                [5.0, 10.0, 4.0],
                [45.0, 10.0, 4.0],
            ]
            .map(|point| edge_at(body, point))
        };
        let (reversed, _) = Body::from_record(&input, true).unwrap();
        let (ordered, _) = Body::from_record(&input, true).unwrap();
        let mut reversed_picks = pick(&reversed);
        reversed_picks.reverse();
        blend(
            &ordered,
            kind,
            &pick(&ordered),
            &[size],
            &[],
            Corners::Filled,
        )
        .unwrap();
        blend(
            &reversed,
            kind,
            &reversed_picks,
            &[size],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert_eq!(
            reversed.to_record().unwrap().0,
            ordered.to_record().unwrap().0
        );
        let made = blend(&body, kind, &pick(&body), &[size], &[], Corners::Filled).unwrap();
        assert_eq!(made.dropped, [false; 4]);
        assert!(made.holes.is_empty());
        assert_eq!(body.solid_count().unwrap(), 1);
        assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());

        // Four ten-unit arms have disjoint interiors. The two apertures leave the same void.
        let base = 50.0 * 50.0 * 4.0 + 2.0 * (10.0 * 10.0 * 30.0 - 5.0 * 5.0 * 4.0);
        let expected = base + 40.0 * section;
        let actual = volume(&body);
        assert!(
            rel(actual, expected) < 1e-9,
            "{kind:?}: {actual} != {expected}"
        );
        for x in [10.0, 40.0] {
            let _ = vertex_at(&body, [x, 10.0, 4.0 + size]);
        }
        for x in [10.25, 39.75] {
            let point = [x, 10.25, 4.25];
            assert_eq!(
                body.classify_point(point).unwrap(),
                PointClass::Outside,
                "{kind:?} at {point:?}"
            );
        }
    }
}

/// Rounds between planes that end square on a face or meet three at a corner are built in
/// closed form (`blend::exact_round`): every edge of the block, or one of them, takes exactly the
/// volume and area of the rounded block, and the result is a valid solid with the faces the
/// sessions make: a cylinder per edge, a ball patch per corner.
#[test]
fn a_block_s_rounds_between_planes_take_their_closed_forms() {
    all_fixes();
    let r: f64 = 2.0;
    let (a, b, c) = (30.0, 20.0, 10.0);
    let corner = 1.0 - PI / 6.0;
    let edge = 1.0 - PI / 4.0;
    // one edge, ending square on the two end faces
    let body = block();
    let e = top_front(&body);
    blend(&body, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    assert!(rel(volume(&body), ABC - edge * r * r * a) < 1e-9);
    assert_eq!(body.counts().unwrap(), [7, 15, 10]);
    // every edge: twelve cylinders, eight ball corners
    let body = block();
    let mut picks = Vec::new();
    for y in [0.0, b] {
        for z in [0.0, c] {
            picks.push(edge_at(&body, [a / 2.0, y, z]));
        }
    }
    for x in [0.0, a] {
        for z in [0.0, c] {
            picks.push(edge_at(&body, [x, b / 2.0, z]));
        }
        for y in [0.0, b] {
            picks.push(edge_at(&body, [x, y, c / 2.0]));
        }
    }
    blend(&body, Blend::Round, &picks, &[r], &[], Corners::Filled).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let lengths = 4.0 * (a + b + c - 6.0 * r);
    let want = ABC - edge * r * r * lengths - 8.0 * corner * r * r * r;
    assert!(
        rel(volume(&body), want) < 1e-9,
        "{} against {want}",
        volume(&body)
    );
    assert_eq!(body.counts().unwrap(), [26, 48, 24]);
    // the concave edge inside an L, ending square on the top and the bottom: material added
    let ell = || {
        let block = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
        let notch = make_box([20.0, 15.0, -1.0], [21.0, 16.0, 22.0]).unwrap();
        solidcore_ops::boolean::boolean(block, notch, solidcore_ops::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let body = ell();
    let e = edge_at(&body, [20.0, 15.0, 10.0]);
    blend(&body, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    assert!(rel(volume(&body), 18000.0 + edge * r * r * 20.0) < 1e-9);
}

/// tangency-labs/solidcraft#24294: rounds on the upright edges of a cavity sealed inside a
/// block, the pocket of an open block closed over by a lid. The block [-20, 20]^2 x [0, 21]
/// less the cavity [-8, 8] x [-6, 6] x [10, 20] holds 33600 - 1920 = 31680; each R2 round
/// of a right-angled inside corner fills the corner's square less its quarter disc,
/// (1 - pi/4) 2^2, along the cavity's height 10. The round sits on the cavity's shell: its
/// faces join the cavity's region, so the cavity stays empty and the corners it fills are
/// material. Counts: the block's 6 faces, 12 edges, 8 vertices beside the cavity's; each
/// round trades the cavity's upright edge for a face, two tangent lines, two arcs and two
/// more vertices.
#[test]
fn rounds_on_the_upright_edges_of_a_sealed_cavity_fill_its_corners() {
    use solidcore_ops::measure::PointClass as Class;
    all_fixes();
    let corners = [[-8.0, -6.0], [8.0, -6.0], [8.0, 6.0], [-8.0, 6.0]];
    let r = 2.0;
    for n in [1, 4] {
        let block = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 21.0]).unwrap();
        let cavity = make_box([-8.0, -6.0, 10.0], [16.0, 12.0, 10.0]).unwrap();
        let body =
            solidcore_ops::boolean::boolean(block, cavity, solidcore_ops::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        assert!(rel(volume(&body), 31680.0) < 1e-12);
        let edges: Vec<usize> = corners[..n]
            .iter()
            .map(|&[x, y]| edge_at(&body, [x, y, 15.0]))
            .collect();
        blend(&body, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
        assert!(
            body.check(CheckLevel::All).unwrap().is_valid(),
            "{n} rounds"
        );
        let want = 31680.0 + n as f64 * (1.0 - PI / 4.0) * r * r * 10.0;
        assert!(
            rel(volume(&body), want) < 1e-9,
            "{n} rounds: {} against {want}",
            volume(&body)
        );
        assert_eq!(
            body.counts().unwrap(),
            [6 + 6 + n, 12 + 12 + 3 * n, 8 + 8 + 2 * n],
            "{n} rounds"
        );
        // A point 0.2 in from both walls of a rounded corner is sqrt(2) 1.8 > R from the
        // round's axis: inside the material the round adds. The cavity's middle stays void,
        // under the lid and over the floor.
        for &[x, y] in &corners[..n] {
            let p = [x - 0.2 * x.signum(), y - 0.2 * y.signum(), 15.0];
            assert_eq!(body.classify_point(p).unwrap(), Class::Inside, "{p:?}");
        }
        for (p, class) in [
            ([0.0, 0.0, 15.0], Class::Outside),
            ([0.0, 0.0, 20.5], Class::Inside),
            ([0.0, 0.0, 5.0], Class::Inside),
            ([30.0, 0.0, 10.0], Class::Outside),
        ] {
            assert_eq!(body.classify_point(p).unwrap(), class, "{n} rounds, {p:?}");
        }
    }
}

#[test]
fn rounds_meet_a_chord_round_at_a_chamfered_notch() {
    all_fixes();
    let b = built(|k| {
        let stock = create_box(k, Vec3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 20.0)?;
        let notch = create_box(k, Vec3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?;
        boolean_difference(k, stock, notch)
    });
    blend(
        &b,
        Blend::Chamfer,
        &[edge_at(&b, [-5.0, 10.0, 0.0])],
        &[10.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    blend(
        &b,
        Blend::Chord,
        &[edge_at(&b, [0.0, 0.0, 5.0])],
        &[6.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let r = 6.0 / std::f64::consts::SQRT_2;
    // The cylinder meets the chamfer y=z. Its 45-degree point has
    // x=y=z=R-3, since (x-R)^2 + (y-R)^2 = R^2 = 18.
    let edges = [
        edge_at(&b, [0.0, (10.0 + r) / 2.0, (10.0 + r) / 2.0]),
        edge_at(&b, [r - 3.0, r - 3.0, r - 3.0]),
        edge_at(&b, [(10.0 + r) / 2.0, 0.0, 0.0]),
        edge_at(&b, [(-10.0 + r) / 2.0, 0.0, 0.0]),
    ];
    let (before_volume, before_faces) = (volume(&b), b.counts().unwrap()[0]);
    let made = blend(&b, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false; edges.len()]);
    assert!(made.holes.is_empty());
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // the four rounds and the corner's two faces are new, and the body changed by about the
    // rounds' slivers: (1 - pi/4) r^2 a length, under 4 of them at most 12 long
    assert!(
        b.counts().unwrap()[0] >= before_faces + 6,
        "{before_faces} faces before"
    );
    let change = (volume(&b) - before_volume).abs();
    assert!(
        change > 1e-3 && change < 4.0 * (1.0 - PI / 4.0) * 4.0 * 12.0,
        "{change}"
    );
    // the corner's faces, as the kernel reads the body back: the support torus of the
    // 2 mm round on the floor and the chord round's cylinder (R = 6/sqrt 2: major radius
    // R -+ 2, the ball beyond or within the cylinder), and the sphere patch on the ball
    // that touches floor, chamfer and cylinder (radius 2)
    let (_, made) = kernel_copy(&b);
    let (mut tori, mut balls) = (0, 0);
    for &f in made.face_list() {
        let surface = made.face(f).unwrap().surface.as_ref().unwrap();
        match surface.kind() {
            SurfaceKind::Torus(t) if (t.minor_radius() - 2.0).abs() < 1e-6 => {
                assert!(
                    [r - 2.0, r + 2.0]
                        .iter()
                        .any(|major| (t.major_radius() - major).abs() < 1e-6),
                    "a support torus of major radius {}",
                    t.major_radius()
                );
                tori += 1;
            }
            SurfaceKind::BallPatch(bp) if (bp.radius() - 2.0).abs() < 1e-6 => {
                assert!(BallPatch::is_on_sphere(
                    bp.net(),
                    bp.centre(),
                    bp.radius(),
                    ON_SPHERE_REL_TOL
                )
                .unwrap());
                balls += 1;
            }
            _ => {}
        }
    }
    assert!(tori >= 1, "no support torus");
    assert!(balls >= 1, "no sphere patch");
}

#[test]
fn three_rounds_meet_at_a_corner_filled_set_back_or_open() {
    all_fixes();
    let edges = |b: &Body| {
        [
            edge_at(b, [15.0, 20.0, 10.0]),
            edge_at(b, [30.0, 10.0, 10.0]),
            edge_at(b, [30.0, 20.0, 5.0]),
        ]
    };
    // the ball's corner
    let b = block();
    blend(&b, Blend::Round, &edges(&b), &[2.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let ball = volume(&b);
    // set back 3 at the corner: a different corner, a closed solid
    let b = block();
    let corner = vertex_at(&b, [30.0, 20.0, 10.0]);
    let back = [SetBack {
        vertex: corner,
        distance: 3.0,
    }];
    blend(&b, Blend::Round, &edges(&b), &[2.0], &back, Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert!(rel(volume(&b), ball) < 1e-3);
    // opened: the corner's hole, its edges closing one loop, each on a face outside it
    let b = block();
    let corner = vertex_at(&b, [30.0, 20.0, 10.0]);
    let back = [SetBack {
        vertex: corner,
        distance: 3.0,
    }];
    let made = blend(&b, Blend::Round, &edges(&b), &[2.0], &back, Corners::Open).unwrap();
    assert_eq!(made.holes.len(), 1);
    let [faces, edges_n, _] = b.counts().unwrap();
    for h in &made.holes[0].edges {
        assert!(h.edge < edges_n && h.face < faces);
    }
    assert!(made.holes[0].edges.len() >= 3);
}

/// The record order of `b`, and the record index of each edge of the loop through `corners`
/// (x, y) at height `z`, in the loop's order.
fn loop_edges(b: &Body, corners: [[f64; 2]; 4], z: f64) -> (Order, Vec<usize>) {
    let (record, order) = b.to_record().unwrap();
    let at = |i: u32, c: [f64; 2]| {
        let p = record.vertices[i as usize].point;
        (p[0] - c[0]).abs() + (p[1] - c[1]).abs() + (p[2] - z).abs() < 1e-9
    };
    let edges = (0..4)
        .map(|i| {
            let (a, c) = (corners[i], corners[(i + 1) % 4]);
            record
                .edges
                .iter()
                .position(|e| {
                    let [s, t] = e.vertices;
                    (at(s, a) && at(t, c)) || (at(s, c) && at(t, a))
                })
                .unwrap()
        })
        .collect();
    (order, edges)
}

/// The plate of [`blends_turn_round_a_shallow_sharp_corner`]: 2 thick, its top outline 50
/// along x and then 40 turning `kink` degrees (towards the plate for `convex`, away from it
/// else), with the record indices of those two top edges.
fn shallow_corner_plate(kink: f64, convex: bool) -> (Body, [usize; 2]) {
    let t = if convex { -kink } else { kink }.to_radians();
    let (u, n) = ([det::cos(t), det::sin(t)], [det::sin(t), -det::cos(t)]);
    let p = [
        [0.0, 0.0],
        [50.0, 0.0],
        [50.0 + 40.0 * u[0], 40.0 * u[1]],
        [50.0 + 40.0 * u[0] + 30.0 * n[0], 40.0 * u[1] + 30.0 * n[1]],
        [0.0, -30.0],
    ];
    let profile: Vec<Curve> = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            Curve::Line {
                start: [a[0], a[1], 0.0],
                end: [b[0], b[1], 0.0],
            }
        })
        .collect();
    let b = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        2.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let edges = [
        edge_at(&b, [25.0, 0.0, 2.0]),
        edge_at(&b, [50.0 + 20.0 * u[0], 20.0 * u[1], 2.0]),
    ];
    (b, edges)
}

/// A plate 2 thick whose top outline runs 50 along x and then 40 at a shallow angle off it,
/// turning `kink` degrees (towards the plate for `convex`, away from it else), its other sides
/// square to those two: the two top edges rounded r 1 or chamfered 1 turn round the sharp
/// upright edge between them, mitred. Each edge loses its section's area A along its length
/// (90 in all), and the mitre on the bisector takes the corner's part off one side and adds it
/// on the other: the section's first moment M about the upright edge times tan(kink / 2), twice,
/// off at the convex corner and on at the concave one. A round's A = (1 - pi/4) r^2 and
/// M = (5/6 - pi/4) r^3; a chamfer's A = d^2 / 2 and M = d^3 / 6. Edges a few degrees off
/// tangent used to be read as continuing each other (within the solvers' 10 degree tangency
/// tolerance) and given one shared section: the two balls stand the radius times the angle
/// apart there, the trim leaked and the blend failed with status 1001.
#[test]
fn blends_turn_round_a_shallow_sharp_corner() {
    all_fixes();
    let round = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
    let chamfer = (0.5, 1.0 / 6.0);
    for kink in [0.5, 1.5, 3.0, 6.0] {
        for convex in [true, false] {
            for (kind, (a, m)) in [(Blend::Round, round), (Blend::Chamfer, chamfer)] {
                let (b, edges) = shallow_corner_plate(kink, convex);
                let before = volume(&b);
                blend(&b, kind, &edges, &[1.0], &[], Corners::Filled).unwrap_or_else(|e| {
                    panic!("{kind:?} at a {kink} degree corner (convex {convex}): {e:?}")
                });
                let corner = 2.0 * m * det::tan(kink.to_radians() / 2.0);
                let want = 90.0 * a + if convex { -corner } else { corner };
                let off = before - volume(&b);
                assert!(
                    rel(off, want) < 1e-6,
                    "{kind:?} at a {kink} degree corner (convex {convex}): {off} off, want {want}"
                );
            }
        }
    }
}

/// A plate `t` thick whose top face, through the origin, is tilted `tilt` degrees about y,
/// bounded outside by two upright walls that meet in a shallow concave crease: the plane
/// y = -46 for x < 0, and that plane turned `crease` degrees about the upright line through
/// (0, -46) for x > 0. Inside it is bounded by y = -38, and it ends at x = +-30. The top meets the
/// walls at 90 degrees and at 90 - atan(sin(tilt) tan(crease)) degrees. Made as solidcraft-cli
/// makes it: boxes, turned and combined.
fn crease_plate(t: f64, tilt: f64, crease: f64) -> (Body, [usize; 2]) {
    let (d, c, l) = (46.0, 38.0, 30.0);
    let (a, k) = (tilt.to_radians(), crease.to_radians());
    // p' = p A + t: rows the images of x, y, z, then the translation
    let about_z = |th: f64, at: [f64; 3]| {
        let (cs, sn) = (det::cos(th), det::sin(th));
        let m = [[cs, sn, 0.0], [-sn, cs, 0.0], [0.0, 0.0, 1.0]];
        let tr = [0, 1, 2].map(|j| at[j] - (0..3).map(|i| at[i] * m[i][j]).sum::<f64>());
        [
            [m[0][0], m[0][1], m[0][2], 0.0],
            [m[1][0], m[1][1], m[1][2], 0.0],
            [m[2][0], m[2][1], m[2][2], 0.0],
            [tr[0], tr[1], tr[2], 1.0],
        ]
    };
    let outer = make_box([-l, -d, -200.0], [2.0 * l, d - c, 400.0]).unwrap();
    let turned = make_box([0.0, -d, -200.0], [2.0 * l, d - c + 10.0, 400.0]).unwrap();
    turned.transform(&about_z(-k, [0.0, -d, 0.0])).unwrap();
    let outer = solidcore_ops::boolean::boolean(outer, turned, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let keep = make_box([-l, -d - 40.0, -200.0], [2.0 * l, d + 40.0 - c, 400.0]).unwrap();
    let outer = solidcore_ops::boolean::boolean(outer, keep, solidcore_ops::BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let slab = make_box([-271.5, -271.5, -t], [543.0, 543.0, t]).unwrap();
    slab.transform(&[
        [det::cos(a), 0.0, -det::sin(a), 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [det::sin(a), 0.0, det::cos(a), 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let b = solidcore_ops::boolean::boolean(slab, outer, solidcore_ops::BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let top = |x: f64| -x * det::tan(a);
    let (xl, xr) = (-l / 2.0, l / 2.0 * det::cos(k));
    let edges = [
        edge_at(&b, [xl, -d, top(xl)]),
        edge_at(&b, [xr, -d - l / 2.0 * det::sin(k), top(xr)]),
    ];
    (b, edges)
}

/// The removed volume of [`crease_plate`]'s two top edges rounded `r`, as the prisms of their
/// sections mitred on the crease's bisector plane: each section the wedge of the top and its
/// wall less the ball's disc, cut off at the plate's bottom, in closed form; each prism measured
/// along its centroid line between its end plane and the bisector plane (exact for a prism cut
/// by planes). The corner's own construction departs from that mitre only within the ball
/// about the corner, so the removed volume lies within that ball's eighth, `pi r^3 / 6`, of it.
/// Values for the radii the test uses (the case's derivation, by hand).
const CREASE_PLATE_MITRE: [(f64, f64); 3] = [(3.0, 148.6327), (3.5, 201.0834), (4.0, 258.7033)];

/// A round wider than the plate's walls are tall (it overflows them, runs on past the plate's
/// bottom and is trimmed there), on two edges meeting at a shallow concave crease between the
/// walls. At the crease's corner the round's piece along the crease line ran past the crease
/// edge's lower end; the piece was the crease edge trimmed to its points' drops, both clamped
/// to that end, so it had no length and the corner's loop did not close ("Corner Geometry
/// Computation Failure"). The piece is now the crease line continued: the rounds build valid
/// at the full check, within the corner ball's eighth of the mitred prisms. Run under the
/// application's fix set (every fix on).
#[test]
fn rounds_overflowing_a_shallow_concave_crease_build() {
    for (r, mitre) in CREASE_PLATE_MITRE {
        rig_fixes();
        let (b, edges) = crease_plate(3.0, 25.0, 15.0);
        let before = volume(&b);
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let off = before - volume(&b);
        let bound = PI * r * r * r / 6.0;
        assert!(
            (off - mitre).abs() <= bound,
            "r {r}: {off} off, mitre {mitre}, bound {bound}"
        );
    }
    all_fixes();
}

/// Asserts that the faces of [`shallow_corner_plate`]`(kink, convex)` rounded r 1 that are not
/// planes are two cylinders, one per round, read from their definitions: radius 1, semi-angle
/// 0, the axis parallel to the round's edge and its origin on the line through the points 1 in
/// from both of the edge's faces (the edge moved 1 into the plate and 1 down), each within
/// 1e-12 (rounding of coordinates up to 90 and unit vectors). One round's surface extended over
/// both, as the cleanup used to make it, stands 1.7e-7 rad off the other axis at 1e-5 degrees.
fn rounds_on_their_cylinders(b: &Body, kink: f64, convex: bool) {
    use solidcore::topology::face::p2 as face;
    let t = if convex { -kink } else { kink }.to_radians();
    let (u, n) = ([det::cos(t), det::sin(t)], [det::sin(t), -det::cos(t)]);
    // (a point, the direction) of each round's axis
    let axes = [
        (Vec3::new(0.0, -1.0, 1.0), Vec3::new(1.0, 0.0, 0.0)),
        (
            Vec3::new(50.0 + n[0], n[1], 1.0),
            Vec3::new(u[0], u[1], 0.0),
        ),
    ];
    let (_k, brep) = kernel_copy(b);
    let mut on = Vec::new();
    for &f in brep.face_list() {
        let s = face::surface(&brep, f).unwrap().unwrap();
        let cone = match s.kind() {
            SurfaceKind::Plane(_) => continue,
            SurfaceKind::Cone(c) => c.canonical(),
            other => panic!("kink {kink} (convex {convex}): a round on {other:?}"),
        };
        assert!(
            (cone.radius - 1.0).abs() <= 1e-12 && cone.semi_angle_deg == 0.0,
            "kink {kink} (convex {convex}): radius {} semi-angle {}",
            cone.radius,
            cone.semi_angle_deg
        );
        let (origin, axis) = (cone.origin.origin(), cone.origin.z_axis());
        let off: Vec<(f64, f64)> = axes
            .iter()
            .map(|(a, d)| (axis.cross(*d).length(), (origin - *a).cross(*d).length()))
            .collect();
        let which = (0..2)
            .find(|&i| off[i].0 <= 1e-12 && off[i].1 <= 1e-12)
            .unwrap_or_else(|| {
                panic!("kink {kink} (convex {convex}): a round {off:?} off both axes")
            });
        on.push(which);
    }
    on.sort_unstable();
    assert_eq!(
        on,
        [0, 1],
        "kink {kink} (convex {convex}): rounds on cylinders {on:?}"
    );
}

/// #15418: the plate of [`blends_turn_round_a_shallow_sharp_corner`] with corners a hundred
/// thousandth to a few ten thousandths of a degree off straight. The two top edges rounded r 1
/// or chamfered 1 build and pass every check. Each round stays its own face on its own
/// closed-form cylinder: radius 1 about the line 1 in from the edge's two faces. The volume
/// taken off is the mitred corner's closed form (the section's area A along the 90 of edge,
/// the corner's first moment M times tan(kink / 2) twice, off at the convex corner and on at
/// the concave one) within the 1e-6 of the sibling test: these corners join on one section,
/// whose volume differs from the mitre's by a multiple of the kink. Rounds at a concave corner
/// 3e-5 to 2e-4 degrees off straight used to come out as one cylinder face, the boolean's
/// cleanup merging the second round into the first's extended surface: its far end stood the
/// first edge's length times the kink off it and failed the check (`SmVertex`'s gap test).
#[test]
fn blends_turn_round_a_corner_a_ten_thousandth_of_a_degree_off_straight() {
    all_fixes();
    let round = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
    let chamfer = (0.5, 1.0 / 6.0);
    for kink in [1e-5, 5e-5, 1e-4, 2e-4, 3e-4] {
        for convex in [false, true] {
            for (kind, (a, m)) in [(Blend::Round, round), (Blend::Chamfer, chamfer)] {
                let (b, edges) = shallow_corner_plate(kink, convex);
                let before = volume(&b);
                blend(&b, kind, &edges, &[1.0], &[], Corners::Filled).unwrap_or_else(|e| {
                    panic!("{kind:?} at a {kink} degree corner (convex {convex}): {e:?}")
                });
                assert!(
                    b.check(CheckLevel::All).unwrap().is_valid(),
                    "{kind:?} at a {kink} degree corner (convex {convex})"
                );
                if kind == Blend::Round {
                    rounds_on_their_cylinders(&b, kink, convex);
                }
                let corner = 2.0 * m * det::tan(kink.to_radians() / 2.0);
                let want = 90.0 * a + if convex { -corner } else { corner };
                let off = before - volume(&b);
                assert!(
                    rel(off, want) < 1e-6,
                    "{kind:?} at a {kink} degree corner (convex {convex}): {off} off, want {want}"
                );
            }
        }
    }
}

/// #16627: the plate of [`blends_turn_round_a_shallow_sharp_corner`] with corners a thousandth
/// to a hundredth of a degree off straight, both top edges rounded r 1 or chamfered 1. Each
/// result passes every check, each round lies on its own closed-form cylinder, and the volume
/// taken off is the mitred corner's closed form within the sibling tests' 1e-6. Where the two
/// blends' sections at the corner stand 1 x kink apart, a Join puts one vertex there for both,
/// which the check holds within the B-rep's intersection tolerance (2e-5): concave corners
/// 1.5e-3 and 2e-3 degrees off straight (2.6e-5 and 3.5e-5 apart) used to be joined and failed
/// `SmVertex`'s gap test; now they are mitred. The bound is 2e-5 rad, 1.146e-3 degrees:
/// 1.14e-3 still joins, 1.15e-3 is mitred (`wr697_end_and_join.rs` asserts which). Asymmetric
/// chamfers (setbacks 1 and 0.5 either way round) stand at most their larger setback times the
/// kink apart and pass the check on both sides of the bound too.
#[test]
fn blends_join_at_a_near_straight_corner_only_within_the_vertex_check() {
    all_fixes();
    let round = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
    let chamfer = (0.5, 1.0 / 6.0);
    for kink in [1e-3, 1.14e-3, 1.15e-3, 1.5e-3, 2e-3] {
        for convex in [false, true] {
            for (top, side) in [(1.0, 0.5), (0.5, 1.0)] {
                let (b, edges) = shallow_corner_plate(kink, convex);
                let along: Vec<usize> = edges
                    .iter()
                    .map(|&e| {
                        let faces = edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
                        if faces[0].1 > faces[1].1 {
                            faces[0].0
                        } else {
                            faces[1].0
                        }
                    })
                    .collect();
                chamfer_sides(&b, &edges, &along, top, ChamferSecond::Distance(side))
                    .unwrap_or_else(|e| {
                        panic!("chamfer {top} x {side} at {kink} degrees (convex {convex}): {e:?}")
                    });
                let report = b.check(CheckLevel::All).unwrap();
                assert!(
                    report.is_valid(),
                    "chamfer {top} x {side} at {kink} degrees (convex {convex}): {report}"
                );
            }
        }
    }
    for kink in [1e-3, 1.14e-3, 1.15e-3, 1.5e-3, 2e-3, 3e-3, 5e-3, 1e-2] {
        for convex in [false, true] {
            for (kind, (a, m)) in [(Blend::Round, round), (Blend::Chamfer, chamfer)] {
                let (b, edges) = shallow_corner_plate(kink, convex);
                let before = volume(&b);
                blend(&b, kind, &edges, &[1.0], &[], Corners::Filled).unwrap_or_else(|e| {
                    panic!("{kind:?} at a {kink} degree corner (convex {convex}): {e:?}")
                });
                let report = b.check(CheckLevel::All).unwrap();
                assert!(
                    report.is_valid(),
                    "{kind:?} at a {kink} degree corner (convex {convex}): {report}"
                );
                if kind == Blend::Round {
                    rounds_on_their_cylinders(&b, kink, convex);
                }
                let corner = 2.0 * m * det::tan(kink.to_radians() / 2.0);
                let want = 90.0 * a + if convex { -corner } else { corner };
                let off = before - volume(&b);
                assert!(
                    rel(off, want) < 1e-6,
                    "{kind:?} at a {kink} degree corner (convex {convex}): {off} off, want {want}"
                );
            }
        }
    }
}

/// A sketch outline with a near-tangent corner, the whole top rim rounded: a four-sided plate 5
/// thick, its top outline 40 along x, then 40 on at 3.8 degrees off it (two lines meeting at
/// 176.2 degrees), then back to (0, -30) and up to the start. All four top edges rounded r 1.5
/// and r 3, one closed chain through the 3.8 degree corner and the three sharp ones. Every corner
/// is convex and mitred: as in [`blends_turn_round_a_shallow_sharp_corner`], the rim loses
/// A = (1 - pi/4) r^2 along its perimeter P, less 2 M tan(theta / 2) at each corner turning
/// theta, M = (5/6 - pi/4) r^3. The rounds become 4 faces on the plate's 6. Before the shallow
/// corner was mitred, the two rounds meeting at it were given one shared section and the blend
/// failed with status 1001.
#[test]
fn a_rim_round_runs_through_a_near_tangent_corner() {
    all_fixes();
    let t = (-3.8_f64).to_radians();
    let p = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0 + 40.0 * det::cos(t), 40.0 * det::sin(t)],
        [0.0, -30.0],
    ];
    let side = |i: usize| {
        let (a, b) = (p[i], p[(i + 1) % 4]);
        [b[0] - a[0], b[1] - a[1]]
    };
    let len = |v: [f64; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
    let perimeter: f64 = (0..4).map(|i| len(side(i))).sum();
    // tan of half the turn at each corner, from the sides into and out of it
    let half_turns: f64 = (0..4)
        .map(|i| {
            let (a, b) = (side((i + 3) % 4), side(i));
            let cos = (a[0] * b[0] + a[1] * b[1]) / (len(a) * len(b));
            det::tan(det::acos(cos) / 2.0)
        })
        .sum();
    let area = 0.5
        * (0..4)
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % 4]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            .abs();
    for r in [1.5, 3.0] {
        let profile: Vec<Curve> = (0..4)
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % 4]);
                Curve::Line {
                    start: [a[0], a[1], 0.0],
                    end: [b[0], b[1], 0.0],
                }
            })
            .collect();
        let b = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            5.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let before = b.volume(1e-10).unwrap();
        assert!(rel(before, 5.0 * area) < 1e-12, "r {r}: plate {before}");
        let edges: Vec<usize> = (0..4)
            .map(|i| {
                let (a, c) = (p[i], p[(i + 1) % 4]);
                edge_at(&b, [(a[0] + c[0]) / 2.0, (a[1] + c[1]) / 2.0, 5.0])
            })
            .collect();
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        assert_eq!(b.counts().unwrap()[0], 10, "r {r}");
        let want = (1.0 - PI / 4.0) * r * r * perimeter
            - 2.0 * (5.0 / 6.0 - PI / 4.0) * det::powi(r, 3) * half_turns;
        let off = before - b.volume(1e-10).unwrap();
        assert!(rel(off, want) < 1e-9, "r {r}: {off} off, want {want}");
    }
}

/// The plate of [`a_window_rim_round_runs_through_its_near_tangent_joins`]: 240 x 10 x 160
/// (y 0..10), a window cut through it along y whose outline, in (x, z), is two cubic splines
/// of nine control points each on clamped uniform knots, meeting at x = 0 at z = 60 and
/// z = -40. The right half leaves and arrives along x; the left half's second and eighth
/// control points are raised by `d`, so its end tangents stand atan(d / 25) off x. With it the
/// record indices of the two rim edges in the front (y = 0), and the outline's length.
fn window_plate(d: f64) -> (Body, [usize; 2], f64) {
    let right = [
        [0.0, -40.0],
        [25.0, -40.0],
        [55.0, -38.0],
        [75.0, -20.0],
        [80.0, 10.0],
        [72.0, 40.0],
        [50.0, 58.0],
        [25.0, 60.0],
        [0.0, 60.0],
    ];
    let left = [
        [0.0, 60.0],
        [-25.0, 60.0 + d],
        [-50.0, 58.0],
        [-72.0, 40.0],
        [-80.0, 10.0],
        [-75.0, -20.0],
        [-55.0, -38.0],
        [-25.0, -40.0 + d],
        [0.0, -40.0],
    ];
    // nine points of degree 3: six spans, the knots 0 (x4), 1/6 .. 5/6, 1 (x4)
    let knots: Vec<f64> = [0.0; 3]
        .into_iter()
        .chain((0..=6).map(|i| f64::from(i) / 6.0))
        .chain([1.0; 3])
        .collect();
    let half = |p: &[[f64; 2]; 9]| Curve::Nurbs {
        degree: 3,
        points: p.iter().map(|p| [p[0], -10.0, p[1], 1.0]).collect(),
        knots: knots.clone(),
    };
    let tool = extrude(
        &[half(&right), half(&left)],
        [0.0, 1.0, 0.0],
        40.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let plate = make_box([-120.0, 0.0, -70.0], [240.0, 10.0, 160.0]).unwrap();
    let b = solidcore_ops::boolean::boolean(plate, tool, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let edges = [
        nearest_edge(&b, [80.0, 0.0, 10.0]),
        nearest_edge(&b, [-80.0, 0.0, 10.0]),
    ];
    // The length of a half: its speed integrated span by span (a cubic's speed on a span is
    // smooth, and 4 panels of 8 points take it past 1e-12). The derivative of a B-spline of
    // degree 3 is the B-spline of degree 2 on the inner knots with the control points
    // 3 (P[i+1] - P[i]) / (u[i+4] - u[i+1]) (Piegl and Tiller, The NURBS Book, eq. 3.4).
    let length = |p: &[[f64; 2]; 9]| {
        let q: Vec<[f64; 2]> = (0..8)
            .map(|i| {
                let w = 3.0 / (knots[i + 4] - knots[i + 1]);
                [w * (p[i + 1][0] - p[i][0]), w * (p[i + 1][1] - p[i][1])]
            })
            .collect();
        let u = &knots[1..knots.len() - 1];
        let speed = |t: f64| {
            // de Boor on the degree 2 curve, in the span [u[s], u[s + 1])
            let s = (2..8).rev().find(|&s| u[s] <= t).unwrap();
            let mut c = [q[s - 2], q[s - 1], q[s]];
            for r in 1..=2 {
                for j in (r..=2).rev() {
                    let i = s - 2 + j;
                    let a = (t - u[i]) / (u[i + 3 - r] - u[i]);
                    c[j] = [0, 1].map(|x| (1.0 - a) * c[j - 1][x] + a * c[j][x]);
                }
            }
            det::hypot(c[2][0], c[2][1])
        };
        (0..6)
            .map(|i| gauss(&speed, f64::from(i) / 6.0, f64::from(i + 1) / 6.0, 8, 4))
            .sum::<f64>()
    };
    (b, edges, length(&right) + length(&left))
}

/// #23151: a window whose outline is two splines meeting almost tangentially, its front rim
/// (both edges) rounded r 1. The joins stand atan(d / 25) off tangent: 0.0046, 0.046, 0.11
/// and 0.23 degrees for d = 0.002, 0.02, 0.05 and 0.1, with the exactly tangent outline and
/// one 0.46 degrees off (d = 0.2) as controls. The round was refused at each of the four
/// ("Corner Edge Computation Failure") at any radius; now each builds a closed solid that
/// passes every check.
///
/// The volume taken off: the round's section, the spandrel between the front and the
/// window's wall (square to each other), A = (1 - pi/4) r^2, stands in the outline's normal
/// plane with its centroid c outside the outline, A c = M = (5/6 - pi/4) r^3. Carried round a
/// convex outline of length L, whose tangent turns 2 pi in all, the centroid travels
/// L + 2 pi c, so the round takes A L + 2 pi M. A join of angle t, mitred, takes
/// 2 M tan(t / 2) where the sweep takes M t: they differ by M t^3 / 12, under 1e-9 here, and
/// the two joins turn opposite ways.
///
/// Every trim of the result maps onto its edge within the tolerance the corners are built to
/// here, 4e-5 (their solvers' 3D tolerance on this plate), proved over the whole edge
/// ([`Body::edge_trim_gap_bound`]). A Join's section runs across the second round a radius
/// times the sine of the angle from that round's own end at one rail and through it at the
/// other; joined by its two ends only, its trim stood up to 1e-3 from the edge at these
/// angles, which a closed solid and its volume do not show.
#[test]
fn a_window_rim_round_runs_through_its_near_tangent_joins() {
    const TRIM_TOL: f64 = 4e-5;
    all_fixes();
    let r: f64 = 1.0;
    for d in [0.0, 0.002, 0.02, 0.05, 0.1, 0.2] {
        let (b, edges, outline) = window_plate(d);
        let before = volume(&b);
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("d {d}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d {d}: {report}");
        let want = (1.0 - PI / 4.0) * r * r * outline
            + 2.0 * PI * (5.0 / 6.0 - PI / 4.0) * det::powi(r, 3);
        let off = before - volume(&b);
        assert!(rel(off, want) < 1e-6, "d {d}: {off} off, want {want}");
        // every trim maps onto its edge: the section a Join shares runs across the second
        // round, and a mitre ends where its two rounds touch
        let order = b.own_order();
        for edge in 0..order.edges.len() {
            let gap = b.edge_trim_gap_bound(&order, edge, TRIM_TOL).unwrap();
            assert!(
                gap.is_some(),
                "d {d}: edge {edge}'s trim is not proved on its edge"
            );
        }
    }
}

/// A 40 x 30 x 10 plate with a 10 x 10 x 5 boss on it (x 15..25, y 10..20), the boss's four
/// base edges rounded r 1: at each upright boss edge two concave rounds turn round the sharp
/// convex edge. Each base edge gains the spandrel A = (1 - pi/4) r^2 along its 10, and each
/// corner the rounds' part past both walls, whose section's first moment about the upright edge
/// is M = (5/6 - pi/4) r^3: mitred, 8 M in all; swept, the section revolved a quarter turn at
/// each, 2 pi M, its face a torus. Unequal rounds are not swept yet. Along a pocket's floor the
/// upright edges are sharp and concave: no ball turns round them, so the swept turn is refused
/// there and the mitre builds, 60 A - 8 M. A swept turn is a round's. A swept turn refused is
/// [`Error::TurnRefused`] with the kernel's reason: whether no radius builds it (the pocket)
/// or the corner is of a kind not built yet (the unequal rounds).
#[test]
fn rounds_turn_round_a_boss_edge_mitred_or_swept() {
    all_fixes();
    let bx = |k: &mut Kernel, lo: [f64; 3], size: [f64; 3]| {
        create_box(k, Vec3::new(lo[0], lo[1], lo[2]), size[0], size[1], size[2])
    };
    let boss = || {
        built(|k| {
            let plate = bx(k, [0.0; 3], [40.0, 30.0, 10.0])?;
            let boss = bx(k, [15.0, 10.0, 10.0], [10.0, 10.0, 5.0])?;
            boolean_union(k, plate, boss)
        })
    };
    let pocket = || {
        built(|k| {
            let plate = bx(k, [0.0; 3], [40.0, 30.0, 10.0])?;
            let cut = bx(k, [10.0, 10.0, 5.0], [20.0, 10.0, 6.0])?;
            boolean_difference(k, plate, cut)
        })
    };
    let base = [[15.0, 10.0], [25.0, 10.0], [25.0, 20.0], [15.0, 20.0]];
    let floor = [[10.0, 10.0], [30.0, 10.0], [30.0, 20.0], [10.0, 20.0]];
    let (a, m) = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
    assert_eq!(Turn::default(), Turn::Mitre);
    for (turn, corners, faces) in [(Turn::Mitre, 8.0 * m, 15), (Turn::Swept, 2.0 * PI * m, 19)] {
        let b = boss();
        let (order, edges) = loop_edges(&b, base, 10.0);
        blend_ordered(
            &b,
            &order,
            Blend::Round,
            &edges,
            &[1.0],
            &[],
            Corners::Filled,
            BlendOptions {
                turn,
                ..BlendOptions::default()
            },
        )
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{turn:?}");
        assert_eq!(b.counts().unwrap()[0], faces, "{turn:?}");
        let v = b.volume(1e-10).unwrap();
        assert!(rel(v, 12500.0 + 40.0 * a + corners) < 1e-9, "{turn:?}: {v}");
        // swept, the four corners' faces are exact horn tori (R = r = 1), as the kernel reads
        // the body back; mitred, there are none. That each blend face answers
        // procedural_blend() is the kernel's definition ledger
        // (crates/solidcore/tests/issue_2489_blend_faces_are_definitions.rs, the boss base with
        // mitred and swept turns): an ops body reads back through its .smb, which keeps the
        // exact rounds' and corners' forms but not their definitions
        let (_, made) = kernel_copy(&b);
        let tori: Vec<(f64, f64)> = made
            .face_list()
            .iter()
            .filter_map(|&f| match made.face(f).unwrap().surface.as_ref()?.kind() {
                SurfaceKind::Torus(t) => Some((t.major_radius(), t.minor_radius())),
                _ => None,
            })
            .collect();
        let want = if turn == Turn::Swept { 4 } else { 0 };
        assert_eq!(tori, vec![(1.0, 1.0); want], "{turn:?}");
    }
    let swept = |b: &Body, order: &Order, kind, edges: &[usize], sizes: &[f64]| {
        blend_ordered(
            b,
            order,
            kind,
            edges,
            sizes,
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Swept,
                ..BlendOptions::default()
            },
        )
        .err()
    };
    let b = boss();
    let (order, edges) = loop_edges(&b, base, 10.0);
    let unequal = [1.0, 1.5, 1.0, 1.5];
    let r = swept(&b, &order, Blend::Round, &edges, &unequal);
    // not built there yet, with the kernel's reason and the corner's point
    assert!(
        matches!(&r, Some(Error::TurnRefused { room: false, why, at: Some(_), side_edge: None, least_radius: None })
            if why.starts_with("a swept turn is built between constant rounds of one radius")),
        "{r:?}"
    );
    let r = swept(&b, &order, Blend::Chamfer, &edges, &[1.0]);
    assert_eq!(r, Some(Error::Argument));
    let p = pocket();
    let (order, edges) = loop_edges(&p, floor, 5.0);
    let before = p.to_record().unwrap().0;
    let r = swept(&p, &order, Blend::Round, &edges, &[1.0]);
    // no radius of the rounds passes the sharp concave edge: the kernel says what would, and
    // names it as data, the pocket's upright edge at the corner and the rounds' radius 1
    let Some(Error::TurnRefused {
        room: true,
        why,
        at: Some([x, y, _]),
        side_edge,
        least_radius,
    }) = &r
    else {
        panic!("{r:?}");
    };
    assert!(
        why.contains("round that edge at a radius of at least 1 first"),
        "{why}"
    );
    assert_eq!(*least_radius, Some(1.0));
    assert_eq!(*side_edge, Some(edge_at(&p, [*x, *y, 7.5])));
    assert_eq!(p.to_record().unwrap().0, before);
    blend_ordered(
        &p,
        &order,
        Blend::Round,
        &edges,
        &[1.0],
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Mitre,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    let v = p.volume(1e-10).unwrap();
    assert!(rel(v, 11000.0 + 60.0 * a - 8.0 * m) < 1e-9, "{v}");
}

/// [`Turn::Auto`] on the bodies of [`rounds_turn_round_a_boss_edge_mitred_or_swept`]: each turn
/// swept where the kernel builds it, mitred where not, and never refused for its turn. The
/// boss base's concave rounds turn round its convex upright edges, so they are swept, the
/// swept closed form 12500 + 40 A + 2 pi M with four horn tori. The pocket floor's concave
/// rounds meet concave upright edges, where no ball turns, so they are mitred, 11000 + 60 A -
/// 8 M, where every turn swept is refused. Chamfers have no swept turn: Auto mitres them,
/// 12500 + 40 A + 8 M with the chamfer's A = d^2 / 2 and M = d^3 / 6.
#[test]
fn auto_turns_are_swept_where_built_and_mitred_where_not() {
    all_fixes();
    let bx = |k: &mut Kernel, lo: [f64; 3], size: [f64; 3]| {
        create_box(k, Vec3::new(lo[0], lo[1], lo[2]), size[0], size[1], size[2])
    };
    let auto = |b: &Body, order: &Order, kind, edges: &[usize]| {
        blend_ordered(
            b,
            order,
            kind,
            edges,
            &[1.0],
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Auto,
                ..BlendOptions::default()
            },
        )
    };
    let (a, m) = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
    let boss = || {
        built(|k| {
            let plate = bx(k, [0.0; 3], [40.0, 30.0, 10.0])?;
            let boss = bx(k, [15.0, 10.0, 10.0], [10.0, 10.0, 5.0])?;
            boolean_union(k, plate, boss)
        })
    };
    let b = boss();
    let (order, edges) = loop_edges(
        &b,
        [[15.0, 10.0], [25.0, 10.0], [25.0, 20.0], [15.0, 20.0]],
        10.0,
    );
    auto(&b, &order, Blend::Round, &edges).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.counts().unwrap()[0], 19);
    let v = b.volume(1e-10).unwrap();
    assert!(rel(v, 12500.0 + 40.0 * a + 2.0 * PI * m) < 1e-9, "{v}");
    let p = built(|k| {
        let plate = bx(k, [0.0; 3], [40.0, 30.0, 10.0])?;
        let cut = bx(k, [10.0, 10.0, 5.0], [20.0, 10.0, 6.0])?;
        boolean_difference(k, plate, cut)
    });
    let (order, edges) = loop_edges(
        &p,
        [[10.0, 10.0], [30.0, 10.0], [30.0, 20.0], [10.0, 20.0]],
        5.0,
    );
    auto(&p, &order, Blend::Round, &edges).unwrap();
    assert!(p.check(CheckLevel::All).unwrap().is_valid());
    let v = p.volume(1e-10).unwrap();
    assert!(rel(v, 11000.0 + 60.0 * a - 8.0 * m) < 1e-9, "{v}");
    let c = boss();
    let (order, edges) = loop_edges(
        &c,
        [[15.0, 10.0], [25.0, 10.0], [25.0, 20.0], [15.0, 20.0]],
        10.0,
    );
    auto(&c, &order, Blend::Chamfer, &edges).unwrap();
    assert!(c.check(CheckLevel::All).unwrap().is_valid());
    // the chamfers mitred: each base edge gains the chamfer's triangle, A = d^2 / 2, along its
    // 10, and each upright edge the two chamfers' parts past both walls, whose section's first
    // moment about the upright edge is M = d^3 / 6 each (at s from the wall the triangle stands
    // d - s high and runs on s past each end: the integral of (d - s) (10 + 2 s) over 0..d is
    // 10 A + 2 M), so 12500 + 40 A + 8 M. Topology: the boss base's 11 faces, 24 edges and 16
    // vertices; each base edge becomes a chamfer face (15 faces) with its two edges on the wall
    // and on the plate, each base corner a foot on the upright edge and one on the plate (20
    // vertices), joined by the mitre's edge: 24 - 4 + 8 + 4 = 32 edges (20 - 32 + 15 = 3, the
    // plate's top keeping its inner loop round the boss)
    let (a, m) = (0.5, 1.0 / 6.0);
    let v = c.volume(1e-10).unwrap();
    assert!(rel(v, 12500.0 + 40.0 * a + 8.0 * m) < 1e-9, "{v}");
    assert_eq!(c.counts().unwrap(), [15, 32, 20]);
}

/// [`Turn::MitreFirst`] on the bodies of [`auto_turns_are_swept_where_built_and_mitred_where_not`]:
/// every turn mitred where the mitre builds, as it does on both (T-4834). The boss base's rounds
/// meet in mitres round its convex upright edges, 12500 + 40 A + 8 M with the boss's 15 faces
/// and no torus, where Auto sweeps them; along the pocket's floor the mitre, 11000 + 60 A - 8 M,
/// as Auto. Each is the body [`Turn::Mitre`] builds, to the last bit of its volume.
#[test]
fn mitre_first_turns_are_the_mitre_where_it_builds() {
    all_fixes();
    let bx = |k: &mut Kernel, lo: [f64; 3], size: [f64; 3]| {
        create_box(k, Vec3::new(lo[0], lo[1], lo[2]), size[0], size[1], size[2])
    };
    let turned = |b: &Body, order: &Order, edges: &[usize], turn: Turn| {
        blend_ordered(
            b,
            order,
            Blend::Round,
            edges,
            &[1.0],
            &[],
            Corners::Filled,
            BlendOptions {
                turn,
                ..BlendOptions::default()
            },
        )
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        (b.volume(1e-10).unwrap(), b.counts().unwrap()[0])
    };
    let (a, m) = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
    let boss = || {
        built(|k| {
            let plate = bx(k, [0.0; 3], [40.0, 30.0, 10.0])?;
            let boss = bx(k, [15.0, 10.0, 10.0], [10.0, 10.0, 5.0])?;
            boolean_union(k, plate, boss)
        })
    };
    let pocket = || {
        built(|k| {
            let plate = bx(k, [0.0; 3], [40.0, 30.0, 10.0])?;
            let cut = bx(k, [10.0, 10.0, 5.0], [20.0, 10.0, 6.0])?;
            boolean_difference(k, plate, cut)
        })
    };
    let boss_rim = [[15.0, 10.0], [25.0, 10.0], [25.0, 20.0], [15.0, 20.0]];
    let pocket_rim = [[10.0, 10.0], [30.0, 10.0], [30.0, 20.0], [10.0, 20.0]];
    let body = |on_boss: bool| if on_boss { boss() } else { pocket() };
    for (on_boss, rim, z, want, faces) in [
        (true, boss_rim, 10.0, 12500.0 + 40.0 * a + 8.0 * m, Some(15)),
        (false, pocket_rim, 5.0, 11000.0 + 60.0 * a - 8.0 * m, None),
    ] {
        let first = body(on_boss);
        let (order, edges) = loop_edges(&first, rim, z);
        let (v, n) = turned(&first, &order, &edges, Turn::MitreFirst);
        assert!(rel(v, want) < 1e-9, "{v} against {want}");
        if let Some(faces) = faces {
            assert_eq!(n, faces);
        }
        let mitre = body(on_boss);
        let (order, edges) = loop_edges(&mitre, rim, z);
        let (vm, nm) = turned(&mitre, &order, &edges, Turn::Mitre);
        assert_eq!((v.to_bits(), n), (vm.to_bits(), nm));
    }
}

/// [`Turn::Auto`] never refuses a round the mitre builds (stress corpus S3267, 0.50.0): a 60 x
/// 40 x 25 block with a 4.8 x 4.8 notch 12.5 deep centred on its top's +Y edge, the top's outer
/// loop rounded r 2.8. The notch's inner upright edges are concave under convex rounds, so the
/// blend corner sweeps the turns there; but the notch's side edges are 2.4 long, shorter than
/// the radius, and their rounds' rails, ended at the swept turn's section, are trimmed past it
/// by the mitre at the rim. Auto builds the mitred blend instead. Every wall upright and every
/// corner mitred, the top over a point at distance t inside the mitred offset outline drops by
/// g(t) = r - sqrt(r^2 - (r - t)^2), and that outline's perimeter is L0 - 8 t (six convex right
/// corners, two reflex ones, L0 = 204.8), so the rounds take off
/// L0 r^2 (1 - pi/4) - 8 r^3 (5/6 - pi/4) from 60 40 25 - 4.8 2.4 12.5 = 59856.
#[test]
fn auto_turns_mitre_where_a_swept_turn_leaves_a_short_round_no_room() {
    all_fixes();
    let b = built(|k| {
        let block = create_box(k, Vec3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0)?;
        let notch = create_box(k, Vec3::new(-2.4, 17.6, 12.5), 4.8, 4.8, 12.5)?;
        boolean_difference(k, block, notch)
    });
    let (record, order) = b.to_record().unwrap();
    // the top's outer loop: every edge of the record at z = 25 that is not on the notch's floor
    let top = |i: u32| (record.vertices[i as usize].point[2] - 25.0).abs() < 1e-9;
    let edges: Vec<usize> = (0..record.edges.len())
        .filter(|&i| {
            let [s, t] = record.edges[i].vertices;
            top(s) && top(t)
        })
        .collect();
    assert_eq!(edges.len(), 8);
    blend_ordered(
        &b,
        &order,
        Blend::Round,
        &edges,
        &[2.8],
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Auto,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let r: f64 = 2.8;
    let want =
        59856.0 - 204.8 * r * r * (1.0 - PI / 4.0) + 8.0 * det::powi(r, 3) * (5.0 / 6.0 - PI / 4.0);
    let v = b.volume(1e-10).unwrap();
    assert!(rel(v, want) < 1e-9, "{v} against {want}");
    // bottom, top, five sides (the +Y side split by the notch), the notch's three walls and
    // floor, and eight rounds
    assert_eq!(b.counts().unwrap()[0], 18);
}

/// tangency-labs/solidcraft#22795 (stress corpus S1409, S3776, S5016, S6582, S6937, S7015,
/// S7940): a 100 x 200 x 1 plate with a 1 x 1 notch 0.5 deep centred on its top's +Y edge (at
/// Y = 100), the top's outer loop rounded r 0.2 with [`Turn::Auto`]. The notch's two inner
/// upright edges are concave under convex rounds, so Auto sweeps the turns there: two horn
/// tori, each about its upright edge 100 from the origin. Their axis was the balls' centres'
/// common foot on the edge's line, taken from the line's own point far along it, and came out
/// 4.7e-11 above the centres: the torus tilted by 2.3e-10, which its polar converter read back
/// on its sweep circle of radius 0.047 as an end angle 2.3e-9 degrees past the surface's 90,
/// and the check refused the result (`SmSurfOfRevolution` Test 7).
///
/// The closed form, as in [`auto_turns_mitre_where_a_swept_turn_leaves_a_short_round_no_room`]:
/// every wall upright, the top over a point at distance t inside the offset outline drops by
/// g(t) = r - sqrt(r^2 - (r - t)^2), so the rounds take off the integral of g(t) P(t) dt over
/// 0..r, P(t) the offset outline's perimeter. Its six convex right corners are mitred, each
/// shortening it by 2 t; at the two reflex corners the swept turns make the offset a quarter
/// circle of radius t about the upright edge (the horn torus's depth at distance t from its
/// axis is g(t)), each adding pi t / 2 (a mitre would add 2 t). With L0 = 2 (100 + 200) + 1
/// = 601, P(t) = L0 - (12 - pi) t, and the integrals of g and t g over 0..r are r^2 (1 - pi/4)
/// and r^3 (5/6 - pi/4): V = 100 200 1 - 1 1 0.5 0.5 - L0 r^2 (1 - pi/4) + (12 - pi) r^3 (5/6
/// - pi/4). The notch's sides (0.5) and floor (1) stay longer than the offsets need (r and 2 r).
#[test]
fn auto_turns_swept_at_a_notch_far_from_the_origin_pass_the_check() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    all_fixes();
    let plate = make_box([-50.0, -100.0, 0.0], [100.0, 200.0, 1.0]).unwrap();
    let notch = make_box([-0.5, 99.5, 0.5], [1.0, 1.0, 0.5]).unwrap();
    let b = boolean(plate, notch, BooleanOp::Subtract).unwrap().unwrap();
    let edges: Vec<usize> = [
        [0.0, -100.0, 1.0],
        [50.0, 0.0, 1.0],
        [-50.0, 0.0, 1.0],
        [-25.0, 100.0, 1.0],
        [25.0, 100.0, 1.0],
        [0.0, 99.5, 1.0],
        [-0.5, 99.75, 1.0],
        [0.5, 99.75, 1.0],
    ]
    .iter()
    .map(|&p| edge_at(&b, p))
    .collect();
    blend_with(
        &b,
        Blend::Round,
        &edges,
        &[0.2],
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Auto,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // as the next feature reads it back
    let (back, _) = Body::from_record(&b.to_record().unwrap().0, true).unwrap();
    assert!(back.check(CheckLevel::All).unwrap().is_valid());
    let r: f64 = 0.2;
    let want = 19999.75 - 601.0 * r * r * (1.0 - PI / 4.0)
        + (12.0 - PI) * det::powi(r, 3) * (5.0 / 6.0 - PI / 4.0);
    let v = b.volume(1e-10).unwrap();
    assert!(rel(v, want) < 1e-9, "{v} against {want}");
    // bottom, top, five sides (the +Y side split by the notch), the notch's three walls and
    // floor, eight rounds and the two swept turns
    assert_eq!(b.counts().unwrap()[0], 20);
}

/// tangency-labs/solidcraft#22796 (stress corpus S3514, S2598): the notched block of
/// [`auto_turns_mitre_where_a_swept_turn_leaves_a_short_round_no_room`] with a 2 radius blind hole
/// 10 deep at x = -26, y = 0 (2 of wall to the -X side), the top's outer loop rounded r 2.8. The
/// round is past the notch's 2.4 side edges and into the hole at once; each alone builds. The
/// hole is 20 from the notch, so it changes the mitred volume of that test only by the hole,
/// less the part of it the -X round already takes off: in the round's section at x in
/// [-28, -27.2] the round takes off z from 22.2 + sqrt(r^2 - (x + 27.2)^2) to 25, across the
/// hole's chord 2 sqrt(4 - (x + 26)^2).
#[test]
fn a_round_past_a_short_notch_edge_and_into_a_hole_builds() {
    all_fixes();
    let r: f64 = 2.8;
    let mitred =
        59856.0 - 204.8 * r * r * (1.0 - PI / 4.0) + 8.0 * det::powi(r, 3) * (5.0 / 6.0 - PI / 4.0);
    let taken = |x: f64| {
        let c = 4.0 - (x + 26.0) * (x + 26.0);
        let s = r * r - (x + 30.0 - r) * (x + 30.0 - r);
        2.0 * c.max(0.0).sqrt() * (r - s.max(0.0).sqrt())
    };
    // composite Simpson's rule, the integrand smooth inside (-28, -27.2)
    let (a, z, n) = (-28.0, -30.0 + r, 20_000);
    let h = (z - a) / f64::from(n);
    let sum: f64 = (0..=n)
        .map(|i| {
            let w = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            w * taken(a + h * f64::from(i))
        })
        .sum();
    let want = mitred - 40.0 * PI + sum * h / 3.0;
    for turn in [Turn::Mitre, Turn::Auto] {
        let b = built(|k| {
            let block = create_box(k, Vec3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0)?;
            let hole = create_cylinder(k, Vec3::new(-26.0, 0.0, 15.0), 2.0, 10.0)?;
            let block = boolean_difference(k, block, hole)?;
            let notch = create_box(k, Vec3::new(-2.4, 17.6, 12.5), 4.8, 4.8, 12.5)?;
            boolean_difference(k, block, notch)
        });
        let edges: Vec<usize> = [
            [0.0, -20.0, 25.0],
            [30.0, 0.0, 25.0],
            [-30.0, 0.0, 25.0],
            [-15.0, 20.0, 25.0],
            [15.0, 20.0, 25.0],
            [0.0, 17.6, 25.0],
            [-2.4, 18.8, 25.0],
            [2.4, 18.8, 25.0],
        ]
        .into_iter()
        .map(|p| edge_at(&b, p))
        .collect();
        blend_with(
            &b,
            Blend::Round,
            &edges,
            &[r],
            &[],
            Corners::Filled,
            BlendOptions {
                turn,
                ..BlendOptions::default()
            },
        )
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let v = b.volume(1e-10).unwrap();
        assert!(rel(v, want) < 1e-9, "{turn:?}: {v} against {want}");
    }
}

/// tangency-labs/solidcraft#16897: an 80 x 60 x 10.5 plate with a 30 x 3 x 65 tab on it
/// (x -15..15, y -1.5..1.5), the tab's four base edges rounded. Past r 1.5 the rounds of the
/// tab's 3 long ends run on past their end face's own extent to meet the long sides' rounds in
/// their mitres (0.41 built them only up to r 1.5).
///
/// The closed form: the plate and tab hold 80 * 60 * 10.5 + 30 * 3 * 65 = 56250. Each base
/// edge gains the spandrel A = (1 - pi/4) r^2 (the square of side r less its quarter disc)
/// along its length, 2 * 30 + 2 * 3 = 66 in all. At each of the four upright tab edges the two
/// mitred rounds add their parts past both walls, 2 M with M = (5/6 - pi/4) r^3, as in
/// [`rounds_turn_round_a_boss_edge_mitred_or_swept`]. The corners at either end of a 3 long
/// edge lie on opposite sides of it (y > 1.5 and y < -1.5), so they never overlap however
/// large r is: V = 56250 + 66 A + 8 M.
#[test]
fn rounds_turn_round_a_thin_tab_wider_than_its_end() {
    all_fixes();
    let base = [[-15.0, -1.5], [15.0, -1.5], [15.0, 1.5], [-15.0, 1.5]];
    for r in [1.5, 2.0, 3.0] {
        let b = built(|k| {
            let plate = create_box(k, Vec3::new(-40.0, -30.0, 0.0), 80.0, 60.0, 10.5)?;
            let tab = create_box(k, Vec3::new(-15.0, -1.5, 10.5), 30.0, 3.0, 65.0)?;
            boolean_union(k, plate, tab)
        });
        let (order, edges) = loop_edges(&b, base, 10.5);
        blend_ordered(
            &b,
            &order,
            Blend::Round,
            &edges,
            &[r],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let (a, m) = ((1.0 - PI / 4.0) * r * r, (5.0 / 6.0 - PI / 4.0) * r * r * r);
        let v = b.volume(1e-10).unwrap();
        assert!(rel(v, 56250.0 + 66.0 * a + 8.0 * m) < 1e-9, "r {r}: {v}");
    }
}

/// [`blend_with`] takes the body's own edge indices and the options [`blend_ordered`] takes:
/// the boss of [`rounds_turn_round_a_boss_edge_mitred_or_swept`], its four base edges picked
/// by point ([`solidcore_ops::pick::edges`]) and rounded r 1, holds 12500 + 40 A + 8 M mitred
/// and 12500 + 40 A + 2 pi M swept (A = 1 - pi/4, M = 5/6 - pi/4), as through the record's
/// order.
#[test]
fn rounds_turn_as_asked_on_the_body_s_own_indices() {
    all_fixes();
    let boss = || {
        built(|k| {
            let plate = create_box(k, Vec3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0)?;
            let boss = create_box(k, Vec3::new(15.0, 10.0, 10.0), 10.0, 10.0, 5.0)?;
            boolean_union(k, plate, boss)
        })
    };
    let middles = [
        [20.0, 10.0, 10.0],
        [25.0, 15.0, 10.0],
        [20.0, 20.0, 10.0],
        [15.0, 15.0, 10.0],
    ];
    let (a, m) = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
    for (turn, corners) in [(Turn::Mitre, 8.0 * m), (Turn::Swept, 2.0 * PI * m)] {
        let b = boss();
        let edges = solidcore_ops::pick::edges(&b, &middles, 1e-6)
            .unwrap()
            .unwrap();
        assert_eq!(edges, middles.map(|p| edge_at(&b, p)));
        let options = BlendOptions {
            turn,
            ..BlendOptions::default()
        };
        blend_with(
            &b,
            Blend::Round,
            &edges,
            &[1.0],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{turn:?}");
        let v = b.volume(1e-10).unwrap();
        assert!(rel(v, 12500.0 + 40.0 * a + corners) < 1e-9, "{turn:?}: {v}");
    }
    // the options are checked as blend_ordered checks them
    let b = boss();
    let swept = BlendOptions {
        turn: Turn::Swept,
        ..BlendOptions::default()
    };
    let e = edge_at(&b, middles[0]);
    assert_eq!(
        blend_with(
            &b,
            Blend::Chamfer,
            &[e],
            &[1.0],
            &[],
            Corners::Filled,
            swept
        )
        .err(),
        Some(Error::Argument)
    );
}

/// [`edges_share_wedge`] on solidcore#2250's box (40 x 30 x 20, its top back edge chamfered
/// 5): the chamfer's top edge meets its faces at 135 degrees (the normals 45 degrees apart) and
/// the bottom front edge at 90, so the two share no wedge in either order; the bottom front and
/// top front edges are both square and share one; one edge, or none, shares its own. The
/// measure leaves the body as it was.
#[test]
fn edges_share_a_wedge_where_their_faces_meet_at_one_angle() {
    all_fixes();
    let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    let back = edge_at(&b, [20.0, 30.0, 20.0]);
    blend(&b, Blend::Chamfer, &[back], &[5.0], &[], Corners::Filled).unwrap();
    let before = b.to_record().unwrap().0;
    let a = edge_at(&b, [20.0, 25.0, 20.0]);
    let bottom = edge_at(&b, [20.0, 0.0, 0.0]);
    let top = edge_at(&b, [20.0, 0.0, 20.0]);
    assert_eq!(edges_share_wedge(&b, &[a, bottom]), Ok(false));
    assert_eq!(edges_share_wedge(&b, &[bottom, a]), Ok(false));
    assert_eq!(edges_share_wedge(&b, &[bottom, top]), Ok(true));
    assert_eq!(edges_share_wedge(&b, &[a]), Ok(true));
    assert_eq!(edges_share_wedge(&b, &[]), Ok(true));
    assert_eq!(edges_share_wedge(&b, &[999]), Err(Error::Argument));
    assert_eq!(b.to_record().unwrap().0, before);
}

/// [`chamfer_sides_facing`] takes each edge's first distance along the face that faces the
/// direction most: on the block's top front edge, 1 along the face facing up and 3 on the
/// other leaves the top its 19 (of 20); facing forward (-y), its 17. Either takes
/// d1 d2 / 2 = 1.5 off along the edge's 30, as [`chamfer_sides`] with that face named.
#[test]
fn chamfers_by_sides_take_the_face_facing_a_direction() {
    all_fixes();
    for (facing, leg) in [([0.0, 0.0, 1.0], 19.0), ([0.0, -1.0, 0.0], 17.0)] {
        let b = block();
        let e = top_front(&b);
        chamfer_sides_facing(&b, &[e], 1.0, ChamferSecond::Distance(3.0), facing).unwrap();
        assert!(rel(volume(&b), ABC - 1.5 * 30.0) < 1e-9, "{facing:?}");
        let (k, made) = kernel_copy(&b);
        let top = made
            .face_list()
            .iter()
            .find_map(|&f| {
                let bx = face_bounding_box(&k, &made, f, true).ok()?;
                ((bx.min().z - 10.0).abs() < 1e-9 && (bx.max().z - 10.0).abs() < 1e-9)
                    .then(|| bx.max().y - bx.min().y)
            })
            .unwrap();
        assert!((top - leg).abs() < 1e-9, "{facing:?}: {top}");
    }
    // the same body as naming the face
    let (named, faced) = (block(), block());
    let e = top_front(&named);
    let faces = edge_faces_along(&named, e, [0.0, 0.0, 1.0]).unwrap();
    let top = if faces[1].1 > faces[0].1 {
        faces[1].0
    } else {
        faces[0].0
    };
    chamfer_sides(&named, &[e], &[top], 1.0, ChamferSecond::Distance(3.0)).unwrap();
    chamfer_sides_facing(
        &faced,
        &[e],
        1.0,
        ChamferSecond::Distance(3.0),
        [0.0, 0.0, 1.0],
    )
    .unwrap();
    assert_eq!(faced.to_record().unwrap().0, named.to_record().unwrap().0);
    // a direction that is not finite or has no length is refused, the body untouched
    let b = block();
    let e = top_front(&b);
    for facing in [[0.0; 3], [f64::NAN, 0.0, 1.0], [0.0, f64::INFINITY, 0.0]] {
        assert_eq!(
            chamfer_sides_facing(&b, &[e], 1.0, ChamferSecond::Distance(3.0), facing),
            Err(Error::Argument),
            "{facing:?}"
        );
    }
    assert!(rel(volume(&b), ABC) < 1e-12);
}

/// The slot bar with a post on its rounded end of the kernel case
/// `24060-chamfer-slot-rim-running-into-post-foot` (its operand body `b8`), and its four top
/// edges: the rims y = 10 and y = -10, the left arc and the post's foot (the half circle
/// x <= 25 at z = 10), which the rims run into tangentially.
fn slot_and_post() -> (Body, [usize; 4]) {
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/",
        "24060-chamfer-slot-rim-running-into-post-foot.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b8"].clone()).unwrap();
    let (b, _) = Body::from_record(&record, true).unwrap();
    let edges = [
        [0.0, 10.0, 10.0],
        [-35.0, 0.0, 10.0],
        [0.0, -10.0, 10.0],
        [15.0, 0.0, 10.0],
    ]
    .map(|p| nearest_edge(&b, p));
    (b, edges)
}

/// The block of the kernel case `report-chamfer-wider-than-a-round-the-edge-ends-on` (its body
/// `b2`): its top edge at x = 14 ends on a 5 mm cove and a 5 mm round narrower than a 1.9 mm
/// chamfer, which the blend executives refuse and the run-out builds. Under either contract it
/// is built, to the case's analytic volume (its `method`: 14448 less 25.8 * 1.9^2 / 2), with
/// the run-out's faces among those it reports made: under [`Contract::Proved`] its result is
/// proved as the blend's own passes prove theirs. Picked through an order too, as the
/// application picks (`blend_ordered`): the run-out reads a copy of the body, whose entities are
/// numbered afresh, so the order's edges are mapped onto the copy's.
#[test]
fn a_chamfer_wider_than_the_round_its_edge_ends_on_runs_out_under_either_contract() {
    use solidcore_ops::Contract;
    const V: f64 = 14_448.0 - 25.8 * 1.9 * 1.9 / 2.0;
    all_fixes();
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/",
        "report-chamfer-wider-than-a-round-the-edge-ends-on.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b2"].clone()).unwrap();
    for contract in [Contract::Closed, Contract::Proved] {
        for ordered in [false, true] {
            let (b, _) = Body::from_record(&record, true).unwrap();
            let e = nearest_edge(&b, [14.0, 7.906_404_014_109_142_5, 29.0]);
            let options = BlendOptions {
                contract,
                ..BlendOptions::default()
            };
            let made = if ordered {
                let order = b.own_order();
                blend_ordered(
                    &b,
                    &order,
                    Blend::Chamfer,
                    &[e],
                    &[1.9],
                    &[],
                    Corners::Filled,
                    options,
                )
            } else {
                blend_with(
                    &b,
                    Blend::Chamfer,
                    &[e],
                    &[1.9],
                    &[],
                    Corners::Filled,
                    options,
                )
            }
            .unwrap();
            assert!(!made.made.is_empty(), "{contract:?} ordered {ordered}");
            assert!(
                rel(volume(&b), V) < 1e-9,
                "{contract:?} ordered {ordered}: {}",
                volume(&b)
            );
        }
    }
}

/// A chamfer deeper than the flat face its edge ends on runs on past that face's far edge into
/// the curved wall the face turns into tangentially, until it leaves the part: no wall is left
/// standing where the edge ends. The part is half a ring (radii 6 and 11, 12 high, x <= 0) with
/// a 3 x 5 tab on its end (x 0..3, y 6..11), whose top outer edge at x = 3 is chamfered 4. The
/// tab's face at y = 6 is tangent to the inner wall at (0, 6). The chamfer takes the 4 x 4
/// triangle along the tab's 5 (40), and of the inner wall's rim past y = 6, where the chamfer's
/// plane z = 11 - x is below the top for x in -1..0, the sliver
/// int_-1^0 (1 + x)(6 - sqrt(36 - x^2)) dx
/// = 3 - (sqrt 35 / 2 + 18 asin(1/6)) - (35^1.5 - 216) / 3.
#[test]
fn a_chamfer_deeper_than_the_face_its_edge_ends_on_runs_on_into_the_wall_past_it() {
    use solidcore::math::Point3;
    use solidcore::topology::brep::mirror::transform_matrix;
    all_fixes();
    // the tab's end square to its sides, then turned 7.6e-6 rad about its corner on the inner
    // wall as a sketch solved to its precision leaves it: the end face's plane then holds the
    // contact point only to within that angle
    for skew in [0.0f64, 7.6e-6] {
        let arm = built(|k| {
            let outer = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 11.0, 12.0)?;
            let inner = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 6.0, 12.0)?;
            let ring = boolean_difference(k, outer, inner)?;
            let half = create_box(k, Point3::new(0.0, -12.0, 0.0), 12.0, 24.0, 12.0)?;
            let half = boolean_difference(k, ring, half)?;
            let tab = create_box(k, Point3::new(0.0, 6.0, 0.0), 4.0, 5.0, 12.0)?;
            let mut end = create_box(k, Point3::new(-20.0, -20.0, -1.0), 23.0, 50.0, 14.0)?;
            let (s, c) = skew.sin_cos();
            let turn = [
                [c, s, 0.0, 0.0],
                [-s, c, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [
                    3.0 - (3.0 * c - 6.0 * s),
                    6.0 - (3.0 * s + 6.0 * c),
                    0.0,
                    1.0,
                ],
            ];
            transform_matrix(k, &mut end, &turn, true)?;
            let tab = boolean_intersection(k, tab, end)?;
            boolean_union(k, half, tab)
        });
        // the turned end takes a 5 x 5 tan(skew) / 2 triangle along the 12 of the tab
        let turned = 12.0 * 12.5 * skew.tan();
        let before = PI * (121.0 - 36.0) / 2.0 * 12.0 + 180.0 - turned;
        assert!(rel(volume(&arm), before) < 1e-9, "{}", volume(&arm));
        let sliver = 3.0
            - (35f64.sqrt() / 2.0 + 18.0 * (1.0f64 / 6.0).asin())
            - (35f64.powf(1.5) - 216.0) / 3.0;
        // where x < 0 the outer wall curves in before y = 11, so the 4 x 4 triangle along the
        // tab's 5 misses int_-1^0 (1 + x)(11 - sqrt(121 - x^2)) dx of air there
        let gap = 5.5
            - (120f64.sqrt() / 2.0 + 60.5 * (1.0f64 / 11.0).asin())
            - (120f64.powf(1.5) - 1331.0) / 3.0;
        let capped = before - 40.0 + gap;
        let e = nearest_edge(&arm, [3.0, 8.5, 12.0]);
        blend(&arm, Blend::Chamfer, &[e], &[4.0], &[], Corners::Filled).unwrap();
        let after = volume(&arm);
        // turned, the chamfer's own volume moves by far less than the 0.007 of the sliver
        let near = if skew == 0.0 { 1e-9 * after } else { 5e-4 };
        assert!(
            (after - (capped - sliver)).abs() < near,
            "skew {skew}: {after} vs {} (the capped chamfer leaves {capped})",
            capped - sliver,
        );
    }
}

/// #24691: on the slot whose rims run into the post's foot tangentially, the chamfers by sides
/// (as the application builds them, the first distance along the face facing up) are built in
/// two turns as the chamfer of one distance is. Every wedge is a right angle, so Two Distances
/// 1/1 and Distance + Angle 1/45 degrees are that chamfer: its 11 faces (the base's 7 and one
/// bevel per edge) and its hand-derived volume (the kernel case's `method`). With unequal
/// distances each edge keeps its first face through the turns: one step gives the convex edges
/// chamfered first and the foot after, each 1 along the face facing up and 0.5 on the other,
/// which the distances the other way round do not: the left arc's bevel and the foot's are
/// half turns of a triangle of area 0.25 about the axis at radius 10, their centroids a third
/// of the horizontal leg (1 or 0.5) off radius 10, so 1/6 apart (Pappus): the two results are
/// about 2 * 0.25 * pi / 6 = 0.26 mm^3 apart, 1.6e-5 of the volume.
#[test]
fn chamfers_by_sides_turn_over_where_a_rim_runs_into_a_post_foot() {
    const V: f64 = 16_230.653_924_441;
    all_fixes();
    let up = [0.0, 0.0, 1.0];
    // faces, edges, vertices
    let counts = |b: &Body| {
        let (_, r) = kernel_copy(b);
        (
            r.face_list().len(),
            r.edge_list().len(),
            r.vertex_list().len(),
        )
    };
    for second in [ChamferSecond::Distance(1.0), ChamferSecond::Angle(PI / 4.0)] {
        let (b, edges) = slot_and_post();
        chamfer_sides_facing(&b, &edges, 1.0, second, up).unwrap();
        assert_eq!(counts(&b), (11, 25, 16), "{second:?}");
        assert!(rel(volume(&b), V) < 1e-9, "{second:?}: {}", volume(&b));
    }
    let (one_step, edges) = slot_and_post();
    chamfer_sides_facing(&one_step, &edges, 1.0, ChamferSecond::Distance(0.5), up).unwrap();
    let (by_hand, edges) = slot_and_post();
    chamfer_sides_facing(&by_hand, &edges[..3], 1.0, ChamferSecond::Distance(0.5), up).unwrap();
    let foot = nearest_edge(&by_hand, [15.0, 0.0, 10.0]);
    chamfer_sides_facing(&by_hand, &[foot], 1.0, ChamferSecond::Distance(0.5), up).unwrap();
    let (swapped, edges) = slot_and_post();
    chamfer_sides_facing(&swapped, &edges, 0.5, ChamferSecond::Distance(1.0), up).unwrap();
    assert_eq!(counts(&one_step), (11, 25, 16));
    assert_eq!(counts(&one_step), counts(&by_hand));
    let v = volume(&one_step);
    assert!(rel(v, volume(&by_hand)) < 1e-9, "{v} {}", volume(&by_hand));
    assert!(rel(v, volume(&swapped)) > 1e-6, "{v} {}", volume(&swapped));
    // the same with each first face named through the body's order, as the rig replays it, and
    // with the angle whose tangent is 0.5: in a right-angle wedge, 0.5 on the other face
    let (named, edges) = slot_and_post();
    let order = named.own_order();
    let along = edges.map(|e| {
        let [(f0, l0), (f1, l1)] =
            solidcore_ops::edge_faces_along_ordered(&named, &order, e, up).unwrap();
        if l1 > l0 {
            f1
        } else {
            f0
        }
    });
    let half = ChamferSecond::Distance(0.5);
    solidcore_ops::chamfer_sides_ordered(&named, &order, &edges, &along, 1.0, half).unwrap();
    let (angled, edges) = slot_and_post();
    chamfer_sides_facing(
        &angled,
        &edges,
        1.0,
        ChamferSecond::Angle(0.5_f64.atan()),
        up,
    )
    .unwrap();
    for (name, b) in [("named", &named), ("angled", &angled)] {
        assert_eq!(counts(b), (11, 25, 16), "{name}");
        assert!(rel(volume(b), v) < 1e-9, "{name}: {} {v}", volume(b));
    }
}

/// The Ø40 x 60 cylinder of #24995, its top rim rounded R2, a Ø4.8 notch 20 deep cut into the
/// rim at +y (90 degrees from the seam), and the tangent chain of the notch's edge in the top
/// face: that edge, the two on the round and the two down the side, all on the notch's wall.
fn notched_rounded_rim() -> (Body, Vec<usize>) {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    let c = make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
    let rim = nearest_edge(&c, [0.0, -20.0, 60.0]);
    blend(&c, Blend::Round, &[rim], &[2.0], &[], Corners::Filled).unwrap();
    let notch = make_cylinder([0.0, 20.0, 40.0], 2.4, 20.0).unwrap();
    let b = boolean(c, notch, BooleanOp::Subtract).unwrap().unwrap();
    let top = nearest_edge(&b, [0.0, 17.6, 60.0]);
    let chain = tangent_chain(&b, None, &[top], &[], PI / 90.0).unwrap();
    (b, chain.members)
}

/// #24995: a chamfer by two distances along a tangent chain keeps its sides all along it. On
/// the notch cut through the rounded rim, the chain's edges in the top face and on the round
/// take the first distance on the top and the round (they face up more than the vertical
/// wall), but down the side both faces are vertical and lean alike, and each side edge used to
/// take whichever face came first: one the outer side, the other the wall. The sides swapped at
/// that edge's end and no size built. Now the side is carried on from the edge above: 1 on the
/// top, round and side and 0.5 on the wall (and with the direction down, 1 on the wall).
///
/// Expected, by containment: in each wedge the 1 x 0.5 triangle contains the 0.5 x 0.5 one and
/// lies within the 1 x 1 one (each leg along its face no longer than the larger's), so the body
/// lies strictly between the equal chamfers of 1 and of 0.5 along the same chain, whichever
/// face takes the 1; the two unequal ones differ (the 1 on other faces). Each result is a valid
/// solid.
#[test]
fn a_chamfer_by_sides_keeps_its_sides_along_a_notch_through_a_rounded_rim() {
    all_fixes();
    let (b, chain) = notched_rounded_rim();
    assert_eq!(chain.len(), 5);
    // down the side the two faces lean alike along up: the case the sides were left to chance
    let alike = chain
        .iter()
        .filter(|&&e| {
            let [(_, l0), (_, l1)] = edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
            l0.abs() < 1e-12 && l1.abs() < 1e-12
        })
        .count();
    assert_eq!(alike, 2);
    let chamfered = |d1: f64, d2: f64, up: f64| {
        let (b, chain) = notched_rounded_rim();
        chamfer_sides_facing(&b, &chain, d1, ChamferSecond::Distance(d2), [0.0, 0.0, up])
            .unwrap_or_else(|e| panic!("{d1} / {d2}, up {up}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{d1} / {d2}");
        volume(&b)
    };
    let (outer, inner) = (chamfered(1.0, 1.0, 1.0), chamfered(0.5, 0.5, 1.0));
    assert!(outer < inner, "{outer} {inner}");
    let mut unequal = Vec::new();
    for up in [1.0, -1.0] {
        let v = chamfered(1.0, 0.5, up);
        assert!(
            outer < v && v < inner,
            "up {up}: {v} not between {outer} and {inner}"
        );
        unequal.push(v);
    }
    assert!(rel(unequal[0], unequal[1]) > 1e-6, "{unequal:?}");
}

/// The chamfers by sides and the variable rounds take the contract in their `_with` forms: on
/// the block, whose results are valid solids facing out, [`Contract::Proved`] builds the body
/// [`Contract::Closed`] does (the plain call's), each of the six calls.
#[test]
fn chamfers_by_sides_and_variable_rounds_build_alike_under_either_contract() {
    use solidcore_ops::{
        chamfer_sides_facing_with, chamfer_sides_ordered_with, chamfer_sides_with,
        edge_faces_along_ordered, fillet_variable_from_with, fillet_variable_ordered_with,
        fillet_variable_with, Contract,
    };
    type Call<'a> = &'a dyn Fn(&Body, Contract);
    all_fixes();
    let (knots, radii) = ([0.0, 0.0, 1.0, 1.0], [1.0, 2.0]);
    let second = ChamferSecond::Distance(3.0);
    let up = [0.0, 0.0, 1.0];
    let near = [0.0, 0.0, 10.0];
    let record = |f: &dyn Fn(&Body, Contract)| {
        [Contract::Closed, Contract::Proved].map(|c| {
            let b = block();
            f(&b, c);
            b.to_record().unwrap().0
        })
    };
    let top = |b: &Body, e: usize| {
        let f = edge_faces_along(b, e, up).unwrap();
        if f[1].1 > f[0].1 {
            f[1].0
        } else {
            f[0].0
        }
    };
    // the record's order and its index of the top front edge, between (0, 0, 10) and (30, 0, 10)
    let record_top_front = |b: &Body| {
        let (record, order) = b.to_record().unwrap();
        let at = |i: u32, x: f64| {
            let p = record.vertices[i as usize].point;
            (p[0] - x).abs() + p[1].abs() + (p[2] - 10.0).abs() < 1e-9
        };
        let e = record
            .edges
            .iter()
            .position(|e| {
                let [s, t] = e.vertices;
                (at(s, 0.0) && at(t, 30.0)) || (at(s, 30.0) && at(t, 0.0))
            })
            .unwrap();
        (order, e)
    };
    let cases: [Call<'_>; 6] = [
        &|b, c| {
            let e = top_front(b);
            chamfer_sides_with(b, &[e], &[top(b, e)], 1.0, second, c).unwrap();
        },
        &|b, c| {
            let (order, e) = record_top_front(b);
            let f = edge_faces_along_ordered(b, &order, e, up).unwrap();
            let first = if f[1].1 > f[0].1 { f[1].0 } else { f[0].0 };
            chamfer_sides_ordered_with(b, &order, &[e], &[first], 1.0, second, c).unwrap();
        },
        &|b, c| chamfer_sides_facing_with(b, &[top_front(b)], 1.0, second, up, c).unwrap(),
        &|b, c| {
            let v = vertex_at(b, near);
            fillet_variable_with(b, top_front(b), v, 1, &knots, &radii, c).unwrap();
        },
        &|b, c| {
            let (order, e) = record_top_front(b);
            fillet_variable_ordered_with(b, &order, e, near, 1, &knots, &radii, c).unwrap();
        },
        &|b, c| fillet_variable_from_with(b, top_front(b), near, 1, &knots, &radii, c).unwrap(),
    ];
    for (i, f) in cases.iter().enumerate() {
        let [closed, proved] = record(*f);
        assert_eq!(closed, proved, "call {i}");
    }
}

/// [`fillet_variable_from`] runs the law from the end of the edge nearest a point, as
/// [`fillet_variable`] does from that end's vertex: r from 1 to 2 along the block's top front
/// edge from a point near (0, 0, 10) is the body that vertex gives, and from a point nearer
/// the other end the body that end's vertex gives.
#[test]
fn a_variable_round_runs_from_the_end_nearest_a_point() {
    all_fixes();
    let (knots, radii) = ([0.0, 0.0, 1.0, 1.0], [1.0, 2.0]);
    for (near, end) in [
        ([1.0, -2.0, 11.0], [0.0, 0.0, 10.0]),
        ([28.0, 3.0, 10.0], [30.0, 0.0, 10.0]),
    ] {
        let (by_vertex, by_point) = (block(), block());
        let e = top_front(&by_vertex);
        let start = vertex_at(&by_vertex, end);
        fillet_variable(&by_vertex, e, start, 1, &knots, &radii).unwrap();
        fillet_variable_from(&by_point, e, near, 1, &knots, &radii).unwrap();
        assert_eq!(
            by_point.to_record().unwrap().0,
            by_vertex.to_record().unwrap().0,
            "{near:?}"
        );
        assert!(by_point.check(CheckLevel::All).unwrap().is_valid());
    }
    let b = block();
    let e = top_front(&b);
    assert_eq!(
        fillet_variable_from(&b, e, [f64::NAN, 0.0, 0.0], 1, &knots, &radii),
        Err(Error::Argument)
    );
    assert_eq!(
        fillet_variable_from(&b, 99, [0.0; 3], 1, &knots, &radii),
        Err(Error::Argument)
    );
}

/// A cubic radius law that falls steeply along a straight edge (T-5031's shape: a 20 mm box's
/// top edge, the law's control radii 15.5, 4.2, 2.5, 2.5, 4.4 with a knot at the middle)
/// builds one valid body, with "Certify geometry" on and off. The round's skin is held to the
/// tolerance against its balls over every span (#15256), in rounds that add stations; the
/// round took 14 to 22 s. Its volume lies between the constant rounds' of the law's least and
/// largest control radii (the law stays inside its control radii, and a round of a larger
/// radius cuts more away).
#[test]
fn a_steep_spline_law_round_on_a_box_edge_builds() {
    all_fixes();
    let cube = || make_box([0.0; 3], [20.0; 3]).unwrap();
    let (at, start) = ([20.0, 10.0, 20.0], [20.0, 0.0, 20.0]);
    let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
    let radii = [15.5, 4.2, 2.5, 2.5, 4.4];
    // the cut of a constant round of r on the 20 long edge: 20 r^2 (1 - pi / 4)
    let cut = |r: f64| 20.0 * r * r * (1.0 - PI / 4.0);
    for certify in [true, false] {
        let b = cube();
        let e = edge_at(&b, at);
        let t = std::time::Instant::now();
        solidcore_ops::session::certifying(certify, || {
            fillet_variable_from(&b, e, start, 3, &knots, &radii)
        })
        .unwrap();
        eprintln!(
            "T-5031 shape, certify {certify}: round {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{certify}");
        let v = volume(&b);
        assert!(
            8000.0 - cut(15.5) < v && v < 8000.0 - cut(2.5),
            "certify {certify}: {v} not between {} and {}",
            8000.0 - cut(15.5),
            8000.0 - cut(2.5)
        );
    }
}

/// A variable round of a closed edge, a cylinder's top or bottom rim: a smooth law from 2 at
/// its seam, rising halfway round and back to 2, and 2 all round, builds a valid body whose
/// volume lies between the constant rounds' of 2 and 4 (the same as 2's for 2 all round). The
/// station closing the loop used to take t at the rim's start, not its end, and the round
/// failed with status 1001 (#18542).
#[test]
fn a_variable_round_of_a_closed_rim_builds() {
    all_fixes();
    let cylinder = || make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
    let constant = |e: usize, r: f64| {
        let b = cylinder();
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        volume(&b)
    };
    for e in [1, 2] {
        let (v2, v4) = (constant(e, 2.0), constant(e, 4.0));
        for (knots, radii) in [
            (
                &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0][..],
                &[2.0, 2.0, 4.0, 2.0, 2.0][..],
            ),
            (&[0.0, 0.0, 1.0, 1.0][..], &[2.0, 2.0][..]),
        ] {
            let b = cylinder();
            let degree = knots.len() - radii.len() - 1;
            fillet_variable_from(&b, e, [20.0, 0.0, 60.0], degree, knots, radii).unwrap();
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "edge {e}, {radii:?}"
            );
            let v = volume(&b);
            if radii.len() == 2 {
                assert!(rel(v, v2) < 1e-6, "edge {e}: {v} against {v2}");
            } else {
                assert!(v4 < v && v < v2, "edge {e}: {v} not between {v4} and {v2}");
            }
        }
    }
}

/// A variable round of a closed edge whose law ends at another radius than it starts at is
/// refused by name, and the body is left as it was: the edge's two ends are one vertex, where
/// the round would need both radii at once. Both ways round, on a cup's concave floor circle
/// (r 450 with an r 360 pocket, 1.6 to 0.8: status 1001, solidcore#3452) and on a cylinder's
/// convex top rim. On the same floor circle a law that comes back to its start radius, or ends
/// within the body's intersection tolerance of it, builds one valid body: the cup's 5 faces and
/// the round, its volume the closed form's of a constant round of 1.6.
#[test]
fn a_variable_round_of_a_closed_edge_ending_at_another_radius_is_refused() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    all_fixes();
    let cup = || {
        let pocket = make_cylinder([0.0, 0.0, 120.0], 360.0, 400.0).unwrap();
        let cup = make_cylinder([0.0; 3], 450.0, 500.0).unwrap();
        boolean(cup, pocket, BooleanOp::Subtract).unwrap().unwrap()
    };
    let rim = || make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
    let (floor, top) = ([0.0, -360.0, 120.0], [0.0, -20.0, 60.0]);
    let knots = [0.0, 0.0, 1.0, 1.0];
    for (b, at) in [(cup(), floor), (rim(), top)] {
        let e = edge_at(&b, at);
        let before = b.to_record().unwrap().0;
        for radii in [[1.6, 0.8], [0.8, 1.6]] {
            assert_eq!(
                fillet_variable_from(&b, e, at, 1, &knots, &radii),
                Err(Error::Unsupported(
                    "a radius law that ends at another radius than it starts at, on a closed edge \
                     (give both ends one radius)"
                )),
                "{at:?} {radii:?}"
            );
            assert_eq!(b.to_record().unwrap().0, before, "{at:?} {radii:?}");
        }
    }
    // ends one ball within the body's intersection tolerance build: equal ones, and ones a
    // rounding apart (1e-12, far below the tolerance). Pappus: the cup, plus the concave
    // round's corner of area r^2 (1 - pi/4) at its centroid's radius 360 - c r, c =
    // (10 - 3 pi) / (3 (4 - pi)), turned once round the axis
    let pi = PI;
    let cupped = pi * (450.0 * 450.0 * 500.0 - 360.0 * 360.0 * 380.0);
    let c = (10.0 - 3.0 * pi) / (3.0 * (4.0 - pi));
    let want = cupped + 2.0 * pi * (360.0 - c * 1.6) * 1.6 * 1.6 * (1.0 - pi / 4.0);
    for radii in [[1.6, 1.6], [1.6, 1.6 + 1e-12]] {
        let b = cup();
        fillet_variable_from(&b, edge_at(&b, floor), floor, 1, &knots, &radii).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{radii:?}");
        let v = volume(&b);
        assert!(rel(v, want) < 1e-9, "{radii:?}: {v} against {want}");
        let (_, made) = kernel_copy(&b);
        let faces = made.face_list();
        let rounds = faces.iter().filter(|&&f| {
            let s = made.face(f).unwrap().surface.as_ref().unwrap();
            s.procedural_blend().is_some()
        });
        assert_eq!((faces.len(), rounds.count()), (6, 1), "{radii:?}");
    }
}

/// A variable round of a closed edge whose law has a corner where the edge closes, which does
/// not build, is refused with that corner named and its own failure kept as the cause, and the
/// body is left as it was (#24765). The law 56 -> 112 -> 56 through its middle, on a half
/// torus's rims (major 1500, minor 400, cut at its equator: the
/// inner rim r 1100 and the outer r 1900), rises from the edge's start and falls back to it, so
/// its slope there is +112 at the start and -112 at the end (radius per unit of the law's
/// parameter): the round's two ends at the edge's one vertex are two touch circles of one
/// ball, apart along the edge by the ball's radius times the slopes' difference over the rim's
/// length (56 * 224 / (2 pi 1100), 1.8 mm on the inner rim), which a closed round, joined in one
/// section there, does not build: it fails after the trace, at its law's corners ("a law corner
/// piece has no face", status 1006), and that failure was all it said. (Where the two circles lie
/// close the join builds: the frustum rim's 0.14 -> 0.28 -> 0.14 in `boolean.rs`, 0.0125 mm
/// apart, builds as before.) The same on a cylinder's rim, with the corner in the
/// middle (2 -> 4 -> 2) and with none but where the edge closes (a quadratic law 2, 3, 2, whose
/// end slopes are +2 and -2: before, a body that is not a solid). A law whose slopes at the two
/// ends are one is not refused: 2 -> 3 -> 1 -> 2 in thirds turns twice inside the edge and
/// rises at both ends (+3), and builds one valid body, between the constant rounds of 1 and 3;
/// a law of 2 all round builds the constant round of 2. 56 -> 112 -> 56 on an open edge is built
/// as before (`a_variable_round_with_a_corner_in_its_law_is_its_balls_union`). Only a failure
/// with no reason of its own is given as the corner, and it is kept as the cause: a refusal of
/// its own passes as it is (2 -> 30 -> 2 on the cylinder's rim, wider than the rim, has no room).
#[test]
fn a_variable_round_of_a_closed_edge_whose_law_turns_where_it_closes_is_refused() {
    use solidcore_ops::{boolean::boolean, make_torus, BooleanOp};
    // the body, a point of the edge, its start, the law's knots and radii
    type Case<'a> = (Body, [f64; 3], [f64; 3], &'a [f64], &'a [f64]);
    all_fixes();
    let half_torus = || {
        let torus = make_torus([0.0; 3], 1500.0, 400.0).unwrap();
        let below = make_box([-1901.0, -1901.0, -401.0], [3802.0, 3802.0, 401.0]).unwrap();
        boolean(torus, below, BooleanOp::Subtract).unwrap().unwrap()
    };
    let cylinder = || make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
    let middle = [0.0, 0.0, 0.5, 1.0, 1.0];
    let quadratic = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let cases: [Case<'_>; 4] = [
        (
            half_torus(),
            [0.0, -1100.0, 0.0],
            [1100.0, 0.0, 0.0],
            &middle,
            &[56.0, 112.0, 56.0],
        ),
        (
            half_torus(),
            [0.0, -1900.0, 0.0],
            [1900.0, 0.0, 0.0],
            &middle,
            &[56.0, 112.0, 56.0],
        ),
        (
            cylinder(),
            [0.0, -20.0, 60.0],
            [20.0, 0.0, 60.0],
            &middle,
            &[2.0, 4.0, 2.0],
        ),
        (
            cylinder(),
            [0.0, -20.0, 60.0],
            [20.0, 0.0, 60.0],
            &quadratic,
            &[2.0, 3.0, 2.0],
        ),
    ];
    for (b, at, start, knots, radii) in cases {
        let e = edge_at(&b, at);
        let before = b.to_record().unwrap().0;
        let degree = knots.len() - radii.len() - 1;
        // the round's own failure is kept as the cause, a failure with no reason of its own
        match fillet_variable_from(&b, e, start, degree, knots, radii) {
            Err(Error::LawCornerWhereItCloses { edge, cause }) => {
                assert_eq!(edge, e, "{at:?} {radii:?}");
                assert!(
                    cause.is_generic_kernel_failure()
                        || matches!(
                            *cause,
                            Error::BlendFailed { .. }
                                | Error::NotSolid
                                | Error::NotSolidBecause { .. }
                        ),
                    "{at:?} {radii:?}: {cause:?}"
                );
            }
            other => panic!("{at:?} {radii:?}: {other:?}"),
        }
        assert_eq!(b.to_record().unwrap().0, before, "{at:?} {radii:?}");
    }
    // a refusal of its own is passed on as it is, the corner where the edge closes or not:
    // 2 -> 30 -> 2 on the cylinder's rim, a ball wider than the rim's radius 20, has no room
    let b = cylinder();
    let e = edge_at(&b, [0.0, -20.0, 60.0]);
    let before = b.to_record().unwrap().0;
    assert_eq!(
        fillet_variable_from(&b, e, [20.0, 0.0, 60.0], 1, &middle, &[2.0, 30.0, 2.0]),
        Err(Error::NoRoom)
    );
    assert_eq!(b.to_record().unwrap().0, before);
    // one slope at both ends: built, as before
    let constant = |r: f64| {
        let b = cylinder();
        blend(
            &b,
            Blend::Round,
            &[edge_at(&b, [0.0, -20.0, 60.0])],
            &[r],
            &[],
            Corners::Filled,
        )
        .unwrap();
        volume(&b)
    };
    let b = cylinder();
    let e = edge_at(&b, [0.0, -20.0, 60.0]);
    let thirds = [0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0];
    fillet_variable_from(&b, e, [20.0, 0.0, 60.0], 1, &thirds, &[2.0, 3.0, 1.0, 2.0]).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let (v, v1, v3) = (volume(&b), constant(1.0), constant(3.0));
    assert!(v3 < v && v < v1, "{v} not between {v3} and {v1}");
    let b = cylinder();
    let e = edge_at(&b, [0.0, -20.0, 60.0]);
    let flat = [0.0, 0.0, 1.0, 1.0];
    fillet_variable_from(&b, e, [20.0, 0.0, 60.0], 1, &flat, &[2.0, 2.0]).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let (v, v2) = (volume(&b), constant(2.0));
    assert!(rel(v, v2) < 1e-6, "{v} against {v2}");
}

/// A variable round of the rim of a spline plate with a boss at its tip, 0.28 to 0.56 and back
/// along it, as the app sends it (#26784), is refused where a face beside the rim narrows to a
/// point, as before, and the body is left as it was. Before, the round's trace along the rim
/// stopped advancing after a few hundred points and added some 58,000 more within a
/// box a few micrometres across until it ran out of points, about a minute's work; now it
/// stops once 200 points in a row walk ten times as far as they get within a thousandth of
/// what the trace has reached (they walk 119 times as far by then, within 6.1 micrometres
/// after 928 mm). The work is counted in the cancel token's polls, the same on every machine:
/// the refusal now comes after 355,837 of them, and before it came after 5,478,085, so a
/// token cancelled after 500,000 polls lets the refusal through now and stopped the call
/// before.
#[test]
fn a_variable_round_of_a_rim_narrowing_to_a_point_is_refused_without_a_stalled_trace() {
    use solidcore_ops::cancel::{within, CancelToken};
    all_fixes();
    let b = Body::from_smb(
        include_bytes!(
            "data/issue_26784_rim_of_a_spline_plate_with_a_boss_at_its_tip_from_the_app.smb"
        )
        .to_vec(),
        false,
    )
    .unwrap();
    let (k, brep) = kernel_copy(&b);
    let q = Vec3::new(0.0, -110.0, 1.0);
    let off = |i: usize| {
        edge_closest_point(&k, &brep, brep.edge_list()[i], q)
            .unwrap()
            .closest
            .distance
    };
    let rim = (0..brep.edge_list().len())
        .min_by(|&x, &y| off(x).total_cmp(&off(y)))
        .unwrap();
    assert!(off(rim) < 1e-3, "{}", off(rim));
    let before = b.to_record().unwrap().0;
    let token = CancelToken::after_polls(500_000);
    let r = within(&token, || {
        fillet_variable_from(
            &b,
            rim,
            [500.0, 0.0, 1.0],
            1,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
            &[0.28, 0.56, 0.28],
        )
    });
    eprintln!("polled {:?}", token.polls());
    let e = r.unwrap_err();
    assert!(
        matches!(e, Error::FaceClosesToPoint { at: Some(_) }),
        "{e:?}"
    );
    assert!(
        e.to_string().starts_with(
            "a face beside the blend's edge narrows to a point at (499.995, 0.048, 1.000)"
        ),
        "{e}"
    );
    assert_eq!(b.to_record().unwrap().0, before);
}

#[test]
fn chamfers_by_sides_take_the_face_asked() {
    all_fixes();
    // 1 back along the top, 3 down the front: d1 d2 / 2 off per unit length either way round,
    // and the top's leg is 1 when the top is asked first
    for up in [true, false] {
        let b = block();
        let e = top_front(&b);
        let faces = edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
        let top = if faces[0].1 > faces[1].1 {
            faces[0].0
        } else {
            faces[1].0
        };
        let front = if faces[0].1 > faces[1].1 {
            faces[1].0
        } else {
            faces[0].0
        };
        let first = if up { top } else { front };
        chamfer_sides(&b, &[e], &[first], 1.0, ChamferSecond::Distance(3.0)).unwrap();
        assert!(rel(volume(&b), ABC - 1.5 * 30.0) < 1e-9);
        // the top keeps its leg: (30 x (20 - 1)) when asked first, else 20 - 3
        let leg = if up { 19.0 } else { 17.0 };
        let (k, made) = kernel_copy(&b);
        let top_area = made
            .face_list()
            .iter()
            .find_map(|&f| {
                let bx = face_bounding_box(&k, &made, f, true).ok()?;
                ((bx.min().z - 10.0).abs() < 1e-9 && (bx.max().z - 10.0).abs() < 1e-9)
                    .then(|| bx.max().y - bx.min().y)
            })
            .unwrap();
        assert!((top_area - leg).abs() < 1e-9, "{top_area}");
    }
    // a 45 degree chamfer 2 back along the top is the equal one
    let b = block();
    let e = top_front(&b);
    let top = edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
    let top = if top[0].1 > top[1].1 {
        top[0].0
    } else {
        top[1].0
    };
    chamfer_sides(&b, &[e], &[top], 2.0, ChamferSecond::Angle(PI / 4.0)).unwrap();
    assert!(rel(volume(&b), ABC - 2.0 * 30.0) < 1e-9);
}

#[test]
fn a_variable_round_runs_from_its_start() {
    all_fixes();
    // r from 1 to 2 along the top front edge: between the constant rounds of 1 and 2
    let b = block();
    let e = top_front(&b);
    let start = vertex_at(&b, [0.0, 0.0, 10.0]);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0]).unwrap();
    let v = volume(&b);
    let off = |r: f64| (1.0 - PI / 4.0) * r * r * 30.0;
    assert!(v < ABC - off(1.0) && v > ABC - off(2.0), "{v}");
    assert!(b.check(CheckLevel::All).unwrap().is_valid());

    // a law zero inside, one that starts off the edge
    let b = block();
    let e = top_front(&b);
    let start = vertex_at(&b, [0.0, 0.0, 10.0]);
    let pinched = fillet_variable(
        &b,
        e,
        start,
        1,
        &[0.0, 0.0, 0.5, 1.0, 1.0],
        &[1.0, 0.0, 1.0],
    );
    assert!(matches!(pinched, Err(Error::Unsupported(_))), "{pinched:?}");
    let away = vertex_at(&b, [30.0, 20.0, 0.0]);
    let off_edge = fillet_variable(&b, e, away, 1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 2.0]);
    assert_eq!(off_edge, Err(Error::Argument));
    // refused: the body as it came in
    assert!(rel(volume(&b), ABC) < 1e-12);
}

/// tangency-labs/solidcore#3486: a variable round on an upright edge of a drafted boss. The
/// boss is the 20 x 20 square about (20, 20) extruded 40 up with a 2 degree inward draft, alone
/// or joined to the 40 x 40 x 10 plate under it, as the issue's design builds it; its edge
/// through (10, 10, 0) is rounded from 2 at its top to `end` at its foot (the plate's top, or
/// the boss's floor). The same rounds of the upright boss build; these were refused with status
/// 1001 ("Fillet Surface Computation Failure").
///
/// The round takes no less than the constant round of its smallest radius and no more than that
/// of its largest on the same edge: between two planes the region a ball of radius r cuts off
/// at the edge grows with r. The body has the upright boss's faces, edges and vertices; the round
/// is one face, which carries the round's definition as the upright boss's round does: a law
/// that runs out to nothing past the edge's foot (the plate's cases, and 2 to 0 alone) leaves
/// the upright round a skin held to the tolerance (#15256) without its definition too (that is
/// tangency-labs/solidcraft#15657), while 2 to 1 alone stays positive and keeps it.
#[test]
fn a_variable_round_on_a_drafted_boss_s_upright_edge_builds() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    all_fixes();
    let boss = |draft: f64, plate: bool| {
        let p = [[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [10.0, 30.0]];
        let profile: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: [p[i][0], p[i][1], 0.0],
                end: [p[(i + 1) % 4][0], p[(i + 1) % 4][1], 0.0],
            })
            .collect();
        let b = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            40.0,
            draft.to_radians(),
            DraftCorner::default(),
            true,
        )
        .unwrap();
        if !plate {
            return b;
        }
        let under = make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap();
        boolean(b, under, BooleanOp::Union).unwrap().unwrap()
    };
    let on_edge = |draft: f64, z: f64| {
        let run = z * det::tan(draft.to_radians());
        [10.0 + run, 10.0 + run, z]
    };
    let edge = |b: &Body, draft: f64| edge_at(b, on_edge(draft, 25.0));
    // the variable round from 2 to `end`: the volume it removes, whether each of its faces
    // carries its definition, and the body's faces, edges and vertices
    let round = |draft: f64, plate: bool, end: f64| {
        let b = boss(draft, plate);
        let before = volume(&b);
        let top = on_edge(draft, 40.0);
        let case = format!("draft {draft}, plate {plate}, 2 to {end}");
        fillet_variable_from(
            &b,
            edge(&b, draft),
            top,
            1,
            &[0.0, 0.0, 1.0, 1.0],
            &[2.0, end],
        )
        .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        b.check_solid().unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{case}");
        let (_, made) = kernel_copy(&b);
        let defined: Vec<bool> = made
            .face_list()
            .iter()
            .map(|&f| made.face(f).unwrap().surface.as_ref().unwrap())
            .filter(|s| !matches!(s.kind(), SurfaceKind::Plane(_)))
            .map(|s| s.procedural_blend().is_some())
            .collect();
        let counts = (
            made.face_list().len(),
            made.edge_list().len(),
            made.vertex_list().len(),
        );
        (before - volume(&b), defined, counts)
    };
    for (plate, end) in [
        (true, 0.0),
        (true, 0.1),
        (true, 1.0),
        (false, 0.0),
        (false, 1.0),
    ] {
        let case = format!("plate {plate}, 2 to {end}");
        let removed_by_constant = |r: f64| {
            let b = boss(2.0, plate);
            let before = volume(&b);
            blend(
                &b,
                Blend::Round,
                &[edge(&b, 2.0)],
                &[r],
                &[],
                Corners::Filled,
            )
            .unwrap_or_else(|e| panic!("{case}: the constant round of {r}: {e:?}"));
            before - volume(&b)
        };
        let (removed, defined, counts) = round(2.0, plate, end);
        let least = if end > 0.0 {
            removed_by_constant(end)
        } else {
            0.0
        };
        let most = removed_by_constant(2.0);
        assert!(
            removed > least && removed < most,
            "{case}: removed {removed}, not between {least} and {most}"
        );
        let (_, upright, upright_counts) = round(0.0, plate, end);
        assert_eq!(defined.len(), 1, "{case}: the round's faces");
        assert_eq!(defined, upright, "{case}: the round's definition");
        assert_eq!(counts, upright_counts, "{case}: faces, edges, vertices");
    }
}

/// #14405: a variable round's definition net is certified on wide pieces. Over a piece of
/// the round the touch circle's rows are bounded by Taylor models in s as well as by
/// interval series, which take the rails and the ball's centre (they move together) as
/// independent ranges: with those alone the circle proved only on pieces some hundredths of
/// the round long, and this round took 113 span certificates and 8,592 enclosures (about
/// 10 s at opt 3), its net 23 inner knots along the round; now 3 and 66 (0.6 s), and 1.
/// The net is the balls' envelope within its certified bound wherever sampled (its distance
/// from the law's balls, measured without the certificate: 1.6e-14, the bound 3.2e-6), and
/// the body is sound.
#[test]
fn a_variable_round_s_net_is_certified_on_wide_pieces() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let (from, middle) = ([10.0, 0.0, 30.0], [10.0, 10.0, 30.0]);
    let e = edge_at(&b, middle);
    let start = vertex_at(&b, from);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let (_, made) = kernel_copy(&b);
    // the ball of radius 2 at the start touches the faces x = 10 and z = 30
    let balls = LawPieces::new(from, middle, [[10.0, 0.0, 28.0], [8.0, 0.0, 30.0]], 2.0);
    let mut rounds = 0;
    for &f in made.face_list() {
        let s = made.face(f).unwrap().surface.as_ref().unwrap();
        let Some(round @ BlendRef::Procedural(pb)) = s.procedural_blend() else {
            continue;
        };
        rounds += 1;
        let net = pb.net();
        let d = net.natural_uv_domain();
        let (_, _, swapped) = pb.definition_map();
        let nurb = net.gw_nurb().unwrap();
        let (knots, lo, hi) = if swapped {
            (nurb.v_knots(), d.min().y, d.max().y)
        } else {
            (nurb.u_knots(), d.min().x, d.max().x)
        };
        let mut inner: Vec<f64> = knots
            .iter()
            .copied()
            .filter(|&x| x > lo && x < hi)
            .collect();
        inner.dedup();
        let bound = round.bound();
        let mut worst = 0.0_f64;
        for i in 0..=80 {
            for j in 0..=8 {
                let (a, c) = (f64::from(i) / 80.0, f64::from(j) / 8.0);
                let uv = Point2::new(
                    d.min().x + a * (d.max().x - d.min().x),
                    d.min().y + c * (d.max().y - d.min().y),
                );
                let p = net.evaluate_point(uv).unwrap();
                worst = worst.max(balls.off(p, |y| 2.0 + 3.0 * y));
            }
        }
        eprintln!(
            "{} inner knots, bound {bound:e}, off the balls {worst:e}",
            inner.len()
        );
        assert!(inner.len() <= 2, "{} inner knots", inner.len());
        assert!(worst <= bound, "{worst} over {bound}");
    }
    assert_eq!(rounds, 1);
}

/// tangency-labs/solidcraft#18324: a kernel a boolean copies for its workers shares the
/// certificates the parent finished. The design there reads its one round again on a kernel
/// another pool made (a copy, or the session's own), and paid the 4.5 s certificate a second
/// time for a record an identical key already held. A kernel sharing the parent's
/// recertify memo certifies nothing the parent certified, and builds the same body; with a
/// memo of its own it certifies again, as before.
#[test]
fn a_kernel_sharing_a_recertify_memo_certifies_nothing_the_parent_did() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = edge_at(&b, [10.0, 10.0, 30.0]);
    let start = vertex_at(&b, [10.0, 0.0, 30.0]);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
    let (record, _) = b.to_record().unwrap();
    let blends = record
        .faces
        .iter()
        .filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Blend { .. }))
        .count() as u64;
    assert!(blends > 0, "the variable round kept no definition");
    let mut parent = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    let certified = |k: &mut Kernel| {
        let before = k.work_counters.blends_recertified();
        let (mut made, _) = solidcore_convert::brep::to_kernel(k, &record, true).unwrap();
        let (again, _) = solidcore_convert::brep::to_record(k, &mut made).unwrap();
        (k.work_counters.blends_recertified() - before, again)
    };
    // the parent certifies every blend the record holds
    let (first, once) = certified(&mut parent);
    assert_eq!(first, blends, "the parent's read certifies each blend");
    // a kernel sharing the parent's memo (a boolean's copy of it) certifies none of them
    // again, and builds the same body
    let mut copy = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        memoize_curve_caches: true,
        certificates: std::sync::Arc::clone(&parent.certificates),
        ..Kernel::default()
    };
    let (second, twice) = certified(&mut copy);
    assert_eq!(
        second, 0,
        "the copy re-certified what the parent had finished"
    );
    assert_eq!(once, twice, "the copy's read built a different body");
    // a kernel with a memo of its own certifies them again, as a kernel on its own always did
    let mut own = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    let (third, thrice) = certified(&mut own);
    assert_eq!(third, blends, "an unrelated kernel certifies again");
    assert_eq!(once, thrice, "an unrelated kernel built a different body");
}

/// tangency-labs/solidcraft#17640: a kernel certifies a record's procedural blend once. Every
/// boolean in an application gives back a record that the next operation reads again, and each
/// read gave every blend its definition back and certified its net again (6 s a boolean on a
/// part of 60 such rounds). Read on one kernel twice, the variable round's record certifies its
/// blend the first time only, and builds the same body both times; with the memo off
/// (`memoize_curve_caches` false) each read certifies it.
#[test]
fn a_records_procedural_blend_is_certified_once_on_a_kernel() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = edge_at(&b, [10.0, 10.0, 30.0]);
    let start = vertex_at(&b, [10.0, 0.0, 30.0]);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
    let (record, _) = b.to_record().unwrap();
    let blends = record
        .faces
        .iter()
        .filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Blend { .. }))
        .count() as u64;
    assert!(blends > 0, "the variable round kept no definition");
    for memo in [true, false] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            memoize_curve_caches: memo,
            ..Kernel::default()
        };
        let read = |k: &mut Kernel| {
            let before = k.work_counters.blends_recertified();
            let (mut made, _) = solidcore_convert::brep::to_kernel(k, &record, true).unwrap();
            let (again, _) = solidcore_convert::brep::to_record(k, &mut made).unwrap();
            (k.work_counters.blends_recertified() - before, again)
        };
        let (first, once) = read(&mut k);
        let (second, twice) = read(&mut k);
        assert_eq!(
            first, blends,
            "memo {memo}: the first read certifies each blend"
        );
        assert_eq!(
            second,
            if memo { 0 } else { blends },
            "memo {memo}: the second read"
        );
        assert_eq!(
            once, twice,
            "memo {memo}: the two reads build different bodies"
        );
    }
    // A hit needs every input of the certificate to match. A net with one control point moved,
    // or the same record on a kernel of other tolerances, is certified again (whether or not it
    // certifies), however often the record was read before.
    let mut moved = record.clone();
    let face = moved
        .faces
        .iter_mut()
        .find(|f| matches!(f.surface, solidcore_record::brep::Surface::Blend { .. }))
        .unwrap();
    match face.nurbs.as_mut() {
        Some(solidcore_record::brep::Surface::Spline { points, .. }) => points[1][1][0] += 1e-9,
        Some(solidcore_record::brep::Surface::RationalSpline { homogeneous, .. }) => {
            homogeneous[1][1][0] += 1e-9;
        }
        other => panic!("the blend's net is {other:?}"),
    }
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        memoize_curve_caches: true,
        ..Kernel::default()
    };
    let certified = |k: &mut Kernel, r: &Record| {
        let before = k.work_counters.blends_recertified();
        let _ = solidcore_convert::brep::to_kernel(k, r, true);
        k.work_counters.blends_recertified() - before
    };
    assert_eq!(certified(&mut k, &record), blends);
    assert_eq!(certified(&mut k, &record), 0);
    assert!(
        certified(&mut k, &moved) >= 1,
        "a moved net was taken as certified"
    );
    k.tolerances.model_size_estimate *= 2.0;
    assert_eq!(
        certified(&mut k, &record),
        blends,
        "other tolerances were taken as the same"
    );
}

/// A kernel that writes a body to its record reads that record back without certifying its blends
/// again: every blend face of a body is certified within its bound (docs/definitions-and-certificates.md
/// §7 inv. 1) and its record rebuilds bit for bit (inv. 9), so the write keeps the certificate a
/// reader would prove. Each fillet in SolidCraft gave its result back as a record that the next
/// step (its own check, its bounds) read again, proving the round's net a second and a third time
/// (T-1613: 1.5 s of a 2 s fillet). The body read back is the one written; a kernel with the memo
/// off, or one that did not write the record, still certifies each blend.
#[test]
fn a_record_a_kernel_wrote_is_read_back_without_certifying_its_blends_again() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = edge_at(&b, [10.0, 10.0, 30.0]);
    let start = vertex_at(&b, [10.0, 0.0, 30.0]);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
    let (record, _) = b.to_record().unwrap();
    let blends = record
        .faces
        .iter()
        .filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Blend { .. }))
        .count() as u64;
    assert!(blends > 0, "the variable round kept no definition");
    let kernel = |memo: bool| Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        memoize_curve_caches: memo,
        ..Kernel::default()
    };
    let read = |k: &mut Kernel, r: &solidcore_record::brep::Brep| {
        let before = k.work_counters.blends_recertified();
        let (made, _) = solidcore_convert::brep::to_kernel(k, r, true).unwrap();
        (k.work_counters.blends_recertified() - before, made)
    };
    for memo in [true, false] {
        let mut k = kernel(memo);
        let (first, mut made) = read(&mut k, &record);
        assert_eq!(
            first, blends,
            "memo {memo}: the first read certifies each blend"
        );
        // what the read kept is let go: only the write below can keep a certificate
        *k.certificates.lock().unwrap() = solidcore::geom::certificates::Certificates::default();
        let (written, _) = solidcore_convert::brep::to_record(&mut k, &mut made).unwrap();
        let (certified, mut again) = read(&mut k, &written);
        assert_eq!(
            certified,
            if memo { 0 } else { blends },
            "memo {memo}: reading back the record the kernel wrote"
        );
        let (rewritten, _) = solidcore_convert::brep::to_record(&mut k, &mut again).unwrap();
        assert_eq!(
            written, rewritten,
            "memo {memo}: the body read back is another one"
        );
        // an unrelated kernel proves the record afresh
        let (fresh, _) = read(&mut kernel(true), &written);
        assert_eq!(
            fresh, blends,
            "memo {memo}: an unrelated kernel took the blends as certified"
        );
    }
}

/// A record's blend face keeps the UV trims the record gives its uses: the blend is its net with
/// the definition over it, on the net's parameters, so the trims the record holds on the net (the
/// blend's own, as written) are its trims still. Giving the face its definition back on read
/// (`adopt_definitions`, `SetSurface`) dropped them, and the first check or bounds of each body
/// read made them again, dropping points on the definition S and measuring each edge's gap on S
/// for the fit (T-1613: a fifth of a fillet feature's work).
#[test]
fn a_records_blend_faces_keep_their_uv_trims_on_read() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = edge_at(&b, [10.0, 10.0, 30.0]);
    let start = vertex_at(&b, [10.0, 0.0, 30.0]);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
    let (record, _) = b.to_record().unwrap();
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut made, _) = solidcore_convert::brep::to_kernel(&mut k, &record, true).unwrap();
    let blends: Vec<FaceId> = made
        .face_list()
        .iter()
        .copied()
        .filter(|&f| {
            made.face(f)
                .unwrap()
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::ProceduralBlend(_)))
        })
        .collect();
    assert!(
        !blends.is_empty(),
        "the variable round was read without its definition"
    );
    let before = k.work_counters.uv_trim_builds();
    for f in blends {
        solidcore::topology::face::p3::create_uv_trim_curves(&k, &mut made, f, false, None)
            .unwrap();
    }
    assert_eq!(
        k.work_counters.uv_trim_builds() - before,
        0,
        "a blend face read from its record made its UV trims again"
    );
}

/// [`a_records_blend_faces_keep_their_uv_trims_on_read`] for a record whose blend faces were built
/// with "Certify geometry" off, read as such (`to_kernel_unchecked`, `adopt_unchecked_definitions`):
/// the blend is still its net with the definition over it, so its uses keep the record's trims.
/// The fast path dropped them, and the first check, bounds or measure of every body read made each
/// again on the definition S (T-120: about 400 ms of a fillet feature's work after `blend_call`).
#[test]
fn a_records_unchecked_blend_faces_keep_their_uv_trims_on_read() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = edge_at(&b, [10.0, 10.0, 30.0]);
    let start = vertex_at(&b, [10.0, 0.0, 30.0]);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
    let (record, _) = b.to_record().unwrap();
    let unchecked: Vec<usize> = record
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| matches!(f.surface, solidcore_record::brep::Surface::Blend { .. }))
        .map(|(i, _)| i)
        .collect();
    assert!(
        !unchecked.is_empty(),
        "the variable round's record holds no blend face"
    );
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut made, _) =
        solidcore_convert::brep::to_kernel_unchecked(&mut k, &record, true, &unchecked).unwrap();
    let blends: Vec<FaceId> = made
        .face_list()
        .iter()
        .copied()
        .filter(|&f| {
            made.face(f).unwrap().surface.as_ref().is_some_and(
                |s| matches!(s.kind(), SurfaceKind::ProceduralBlend(pb) if pb.is_uncertified()),
            )
        })
        .collect();
    assert_eq!(
        blends.len(),
        unchecked.len(),
        "the variable round was read without its unchecked definitions"
    );
    let before = k.work_counters.uv_trim_builds();
    for f in blends {
        solidcore::topology::face::p3::create_uv_trim_curves(&k, &mut made, f, false, None)
            .unwrap();
    }
    assert_eq!(
        k.work_counters.uv_trim_builds() - before,
        0,
        "an unchecked blend face read from its record made its UV trims again"
    );
}

/// A law with a corner rounds its edge as the union of its balls (`docs/generic-blend.md` §3.2,
/// "Corners in a radius law"): at a peak the two sides' rounds cross and end on their crossing,
/// at a dip the corner ball's zone lies between them. Each removes its balls' union, integrated
/// numerically (SolidCraft's `variable_radius_with_a_corner_through_a_middle_point` for the
/// peak, the fork's capi cases for the others, as `wr685_law_corners` holds them), to that
/// test's 1e-4 relative; each keeps the law's radius at its start and is one sound body.
/// Each case runs on the box as made and on the box read back from its record, as SolidCraft
/// hands its bodies to the kernel (#22021): there the pieces' nets lie near their definitions
/// but not on them, and a dip's zone is still the corner ball's sphere.
#[test]
fn a_variable_round_with_a_corner_in_its_law_is_its_balls_union() {
    // box size, the edge's middle, its start, the start's rail ends, knots, radii, removed, faces
    type Case<'a> = (
        [f64; 3],
        [f64; 3],
        [f64; 3],
        [[f64; 3]; 2],
        &'a [f64],
        &'a [f64],
        f64,
        usize,
    );
    all_fixes();
    let peak = [0.0, 0.0, 0.5, 1.0, 1.0];
    let dip_then_peak = [0.0, 0.0, 0.25, 0.75, 1.0, 1.0];
    let cases: [Case<'_>; 6] = [
        // 2 -> 4 -> 2 on the 10 x 20 x 30 box's top edge x = 10, z = 30, from y = 0
        (
            [10.0, 20.0, 30.0],
            [10.0, 10.0, 30.0],
            [10.0, 0.0, 30.0],
            [[8.0, 0.0, 30.0], [10.0, 0.0, 28.0]],
            &peak,
            &[2.0, 4.0, 2.0],
            39.541034,
            8,
        ),
        // the same 28 times as large, #24765's law 56 -> 112 -> 56 on an open edge: built as
        // on a closed edge it is refused, its removed volume 28^3 times the case above's
        (
            [280.0, 560.0, 840.0],
            [280.0, 280.0, 840.0],
            [280.0, 0.0, 840.0],
            [[224.0, 0.0, 840.0], [280.0, 0.0, 784.0]],
            &peak,
            &[56.0, 112.0, 56.0],
            39.541034 * 21952.0,
            8,
        ),
        // 4 -> 2 -> 4 on the 20 cube's edge y = z = 20, from x = 0
        (
            [20.0; 3],
            [10.0, 20.0, 20.0],
            [0.0, 20.0, 20.0],
            [[0.0, 16.0, 20.0], [0.0, 20.0, 16.0]],
            &peak,
            &[4.0, 2.0, 4.0],
            39.542073,
            9,
        ),
        // the same law on the cube's upright edge x = 20, y = 0, from z = 0 (#22021): the
        // edge above turned onto it by the cube's symmetry
        (
            [20.0; 3],
            [20.0, 0.0, 10.0],
            [20.0, 0.0, 0.0],
            [[16.0, 0.0, 0.0], [20.0, 4.0, 0.0]],
            &peak,
            &[4.0, 2.0, 4.0],
            39.542073,
            9,
        ),
        // 4, 2, 4, 2 at 0, 0.25, 0.75, 1 on the same edge, from either end (mirror images)
        (
            [20.0; 3],
            [10.0, 20.0, 20.0],
            [0.0, 20.0, 20.0],
            [[0.0, 16.0, 20.0], [0.0, 20.0, 16.0]],
            &dip_then_peak,
            &[4.0, 2.0, 4.0, 2.0],
            38.818277,
            10,
        ),
        (
            [20.0; 3],
            [10.0, 20.0, 20.0],
            [20.0, 20.0, 20.0],
            [[20.0, 16.0, 20.0], [20.0, 20.0, 16.0]],
            &dip_then_peak,
            &[4.0, 2.0, 4.0, 2.0],
            38.818277,
            10,
        ),
    ];
    let runs = cases
        .into_iter()
        .flat_map(|case| [(case, false), (case, true)]);
    for ((size, middle, from, rails, knots, radii, want, faces), read_back) in runs {
        let cube = make_box([0.0; 3], size).unwrap();
        let b = if read_back {
            Body::from_record(&cube.to_record().unwrap().0, true)
                .unwrap()
                .0
        } else {
            cube
        };
        let e = edge_at(&b, middle);
        let start = vertex_at(&b, from);
        fillet_variable(&b, e, start, 1, knots, radii)
            .unwrap_or_else(|e| panic!("{radii:?} from {from:?}, read back {read_back}: {e:?}"));
        let removed = size[0] * size[1] * size[2] - volume(&b);
        eprintln!("{radii:?} from {from:?}, read back {read_back}: removed {removed}, want {want}");
        assert!(
            (removed - want).abs() <= 1e-4 * want,
            "{radii:?} from {from:?}: removed {removed}, want {want}"
        );
        assert_eq!(b.counts().unwrap()[0], faces, "{radii:?} from {from:?}");
        // the round's end at its start is a section of the law's first radius (read back, the
        // round's nets lie near its definitions: a vertex there within its own tolerance)
        for p in rails {
            if !read_back {
                vertex_at(&b, p);
                continue;
            }
            let (_, brep) = kernel_copy(&b);
            let q = Vec3::new(p[0], p[1], p[2]);
            let (off, tol) = brep
                .vertex_list()
                .iter()
                .map(|&v| {
                    use solidcore::topology::vertex::{point, tolerance};
                    let at = point(&brep, v).unwrap();
                    (at.distance(q), tolerance(&brep, v).unwrap())
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap();
            eprintln!("{radii:?} from {from:?}: rail end {p:?} {off:e} off, tolerance {tol:e}");
            assert!(
                off <= tol,
                "{radii:?} from {from:?}: rail end {p:?} {off:e} off, tolerance {tol:e}"
            );
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        // every face the split makes is the round's definition, not a trace of it: each piece
        // between the law's corners a rolling-ball round of its own piece of the law, and each
        // dip's zone the corner ball's patch
        let (k, made) = kernel_copy(&b);
        let corners: Vec<f64> = knots
            .windows(2)
            .filter(|w| w[0] != w[1])
            .map(|w| w[0])
            .collect();
        let corners = [corners.as_slice(), &[1.0]].concat();
        let dips = (1..radii.len() - 1)
            .filter(|&i| radii[i] < radii[i - 1] && radii[i] < radii[i + 1])
            .count();
        let piece_round = LawPieces::new(from, middle, rails, radii[0]);
        let (mut pieces, mut zones) = (Vec::new(), 0);
        for &f in made.face_list() {
            let s = made.face(f).unwrap().surface.as_ref().unwrap();
            match s.procedural_blend() {
                _ if matches!(s.kind(), SurfaceKind::Plane(_)) => {}
                Some(BlendRef::Procedural(pb)) => {
                    // the piece whose law every point of the definition rolls
                    let law = (0..radii.len() - 1).find(|&i| {
                        let r = |y: f64| {
                            let c = (y - corners[i]) / (corners[i + 1] - corners[i]);
                            radii[i] + c * (radii[i + 1] - radii[i])
                        };
                        definition_points(&k, pb)
                            .iter()
                            .all(|&p| piece_round.off(p, r) < 1e-6)
                    });
                    pieces.push(law);
                }
                // (the copy keeps the zone's ball patch, not the corner definition beside it):
                // the ball of one of the law's dips, its net on that ball's sphere
                None if surface_kind_name(s) == "ball-patch" => {
                    let SurfaceKind::BallPatch(bp) = s.kind() else {
                        panic!("{radii:?} from {from:?}: a ball patch named so is one");
                    };
                    let (centre, radius) = (bp.centre(), bp.radius());
                    let dip_ball = (1..radii.len() - 1).any(|i| {
                        let ball = piece_round.from
                            + piece_round.along * corners[i]
                            + piece_round.inward * radii[i];
                        radii[i] < radii[i - 1]
                            && radii[i] < radii[i + 1]
                            && centre.distance(ball) < 1e-6
                            && (radius - radii[i]).abs() < 1e-6
                    });
                    assert!(
                        dip_ball,
                        "{radii:?} from {from:?}: a zone on ({centre:?}, {radius})"
                    );
                    assert!(
                        BallPatch::is_on_sphere(bp.net(), centre, radius, ON_SPHERE_REL_TOL)
                            .unwrap(),
                        "{radii:?} from {from:?}: a zone's net off its sphere"
                    );
                    zones += 1;
                }
                _ => panic!("{radii:?} from {from:?}: {:?}", surface_kind_name(s)),
            }
        }
        pieces.sort_unstable();
        let want: Vec<Option<usize>> = (0..radii.len() - 1).map(Some).collect();
        assert_eq!(pieces, want, "{radii:?} from {from:?}");
        assert_eq!(zones, dips, "{radii:?} from {from:?}");
    }
}

/// A law with a corner rounds the edges of a slot and a step as it rounds a block's outside
/// edge (#21179): the trace lands on the law's corner, and takes the through point there
/// whatever its tangent's sign, which is the surfaces' and not the trace's. Each round adds
/// or removes its balls' union along the edge, the faces square to it going on past its ends
/// (the volumes the kernel's `wr685_law_corners` checks against the union's integral), and is
/// a valid body: a peak, a dip, and a corner off the middle.
#[test]
fn a_variable_round_with_a_corner_in_its_law_rounds_a_slots_and_a_steps_edge() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    all_fixes();
    let cut = |origin, size| {
        let block = make_box([-30.0, -9.5, 0.0], [30.0, 19.0, 30.0]).unwrap();
        let tool = make_box(origin, size).unwrap();
        boolean(block, tool, BooleanOp::Subtract).unwrap().unwrap()
    };
    let slot = cut([-5.0, -10.0, 12.0], [12.0, 20.0, 6.0]);
    let step = cut([-5.0, -10.0, 20.0], [12.0, 20.0, 20.0]);
    // the law's corner and its radii
    let laws = [
        (0.5, [1.0, 2.0, 1.0]),
        (0.5, [1.0, 0.5, 1.0]),
        (0.3, [1.0, 2.0, 1.0]),
    ];
    // the body, a point of the edge, its start, and what each law's round adds
    let (l6, l19, l10) = (
        [2.900200, 0.744330, 2.883669],
        [9.479435, 2.376334, 9.472978],
        [4.942629, 1.247737, 4.931130],
    );
    let edges = [
        (
            &slot,
            [-5.0, -9.5, 15.0],
            [-5.0, -9.5, 12.0],
            l6.map(|v| -v),
        ),
        (&slot, [-5.0, 0.0, 12.0], [-5.0, -9.5, 12.0], l19),
        (&step, [-5.0, 0.0, 20.0], [-5.0, -9.5, 20.0], l19),
        (
            &step,
            [-5.0, -9.5, 25.0],
            [-5.0, -9.5, 20.0],
            l10.map(|v| -v),
        ),
    ];
    for (body, at, start, added) in edges {
        for ((corner, radii), want) in laws.into_iter().zip(added) {
            let b = body.copy().unwrap();
            let before = volume(&b);
            let knots = [0.0, 0.0, corner, 1.0, 1.0];
            fillet_variable_from(&b, edge_at(&b, at), start, 1, &knots, &radii).unwrap();
            let got = volume(&b) - before;
            assert!(
                (got - want).abs() <= 1e-4 * want.abs(),
                "{at:?} {radii:?} at {corner}: {got}, want {want}"
            );
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "{at:?} {radii:?} at {corner}"
            );
        }
    }
}

/// A round of a linear radius law along a box's straight edge, between its two faces at a
/// right angle: the ball of radius r(y) at the edge's fraction y lies r(y) in from each face.
struct LawPieces {
    from: Vec3,
    along: Vec3,
    inward: Vec3,
}

impl LawPieces {
    /// The edge from `from` through its middle `middle`, its start's rail ends `rails` at
    /// radius `r0`.
    fn new(from: [f64; 3], middle: [f64; 3], rails: [[f64; 3]; 2], r0: f64) -> Self {
        let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
        let from = v(from);
        let [a, b] = rails.map(|p| (v(p) - from) / r0);
        Self {
            from,
            along: (v(middle) - from) * 2.0,
            inward: a + b,
        }
    }

    /// How far `p` is off the envelope of the balls of radius `r(y)` centred at
    /// C(y) = from + y along + r(y) inward: h(y) = |p − C(y)|² − r(y)² is at least 0 for
    /// every y exactly where p is outside every ball, and 0 where it touches one. For a linear
    /// `r` it is a quadratic in y whose leading coefficient is |along|² + r′² > 0 (the edge is
    /// square to its faces' normals), so a ternary search over the edge and a length past each
    /// end finds its least value, which is 2 r (|p − C| − r) to first order: halved over r, a
    /// distance.
    fn off(&self, p: Vec3, r: impl Fn(f64) -> f64) -> f64 {
        let h = |y: f64| {
            let d = p - (self.from + self.along * y + self.inward * r(y));
            d.x * d.x + d.y * d.y + d.z * d.z - r(y) * r(y)
        };
        let (mut lo, mut hi) = (-1.0, 2.0);
        for _ in 0..200 {
            let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if h(a) < h(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        let y = 0.5 * (lo + hi);
        (h(y) / (2.0 * r(y))).abs()
    }
}

/// Points of `pb`'s definition, on a 5 x 5 grid of its net.
fn definition_points(k: &Kernel, pb: &ProceduralBlend) -> Vec<Vec3> {
    let d = pb.net().natural_uv_domain();
    let (lo, hi) = (d.min(), d.max());
    let mut out = Vec::new();
    for i in 0..5 {
        for j in 0..5 {
            let (a, b) = (f64::from(i) / 4.0, f64::from(j) / 4.0);
            let uv = Point2::new(lo.x + a * (hi.x - lo.x), lo.y + b * (hi.y - lo.y));
            let st = pb.definition_parameters(uv);
            out.push(pb.evaluate_definition(k, st.x, st.y, 0, 0).unwrap()[0][0]);
        }
    }
    out
}

/// Select the cube's edge along x at y = z = 20, with its record Order.
fn variable_ordered_edge(b: &Body) -> (Order, usize) {
    let (record, order) = b.to_record().unwrap();
    let edge = record
        .edges
        .iter()
        .position(|e| {
            e.vertices.iter().all(|&v| {
                let p = record.vertices[usize::try_from(v).unwrap()].point;
                p[1] == 20.0 && p[2] == 20.0
            })
        })
        .unwrap();
    (order, edge)
}

#[test]
fn a_record_ordered_variable_round_keeps_its_selected_edge() {
    all_fixes();
    for permuted in [false, true] {
        let b = make_box([0.0; 3], [20.0; 3]).unwrap();
        let (mut order, edge) = variable_ordered_edge(&b);
        let selected = order.edges[edge];
        if permuted {
            order.edges.rotate_left(5);
        }
        let edge = order.edges.iter().position(|&e| e == selected).unwrap();
        solidcore_ops::fillet_variable_ordered(
            &b,
            &order,
            edge,
            [-10.0, 20.0, 20.0],
            1,
            &[0.0, 0.0, 1.0, 1.0],
            &[2.0, 2.0],
        )
        .unwrap();
        let want = 8000.0 - (1.0 - PI / 4.0) * 4.0 * 20.0;
        assert!((b.volume(1e-9).unwrap() - want).abs() <= want * 1e-9);
        for point in [
            [0.0, 18.0, 20.0],
            [0.0, 20.0, 18.0],
            [20.0, 18.0, 20.0],
            [20.0, 20.0, 18.0],
        ] {
            vertex_at(&b, point);
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
    }
}

/// Reversing this law leaves its total volume the same, so its start's radius-4 rail
/// vertices and its ten faces, not volume alone, prove which end receives the law.
#[test]
fn a_record_ordered_variable_round_keeps_the_near_end_and_tie_rule() {
    all_fixes();
    for point in [[-10.0, 20.0, 20.0], [30.0, 20.0, 20.0], [10.0, 20.0, 20.0]] {
        let b = make_box([0.0; 3], [20.0; 3]).unwrap();
        let (record, _) = b.to_record().unwrap();
        let (mut order, edge) = variable_ordered_edge(&b);
        let selected = order.edges[edge];
        let solidcore_record::brep::Curve::Line { start, .. } = record.edges[edge].curve else {
            panic!("the selected edge is a line");
        };
        let from_x = if point[0] < 0.0 {
            0.0
        } else if point[0] > 20.0 {
            20.0
        } else {
            start[0]
        };
        order.edges.reverse();
        let edge = order.edges.iter().position(|&e| e == selected).unwrap();
        solidcore_ops::fillet_variable_ordered(
            &b,
            &order,
            edge,
            point,
            1,
            &[0.0, 0.0, 0.25, 0.75, 1.0, 1.0],
            &[4.0, 2.0, 4.0, 2.0],
        )
        .unwrap();
        assert_eq!(b.counts().unwrap()[0], 10, "start {point:?}");
        vertex_at(&b, [from_x, 16.0, 20.0]);
        vertex_at(&b, [from_x, 20.0, 16.0]);
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
    }
}

#[test]
fn an_ordered_variable_round_rejects_bad_selection_without_editing() {
    all_fixes();
    let b = make_box([0.0; 3], [20.0; 3]).unwrap();
    let (before, _) = b.to_record().unwrap();
    let (order, edge) = variable_ordered_edge(&b);
    let law = |order: &Order, edge: usize, start| {
        solidcore_ops::fillet_variable_ordered(
            &b,
            order,
            edge,
            start,
            1,
            &[0.0, 0.0, 1.0, 1.0],
            &[2.0, 2.0],
        )
    };
    assert_eq!(
        law(&order, usize::MAX, [0.0, 20.0, 20.0]),
        Err(Error::Argument)
    );
    let mut missing = order.clone();
    missing.edges[edge] = EdgeId::from_index(1_000_000);
    assert_eq!(law(&missing, edge, [0.0, 20.0, 20.0]), Err(Error::Argument));
    assert_eq!(
        law(&order, edge, [f64::NAN, 20.0, 20.0]),
        Err(Error::Argument)
    );
    assert_eq!(b.to_record().unwrap().0, before);
}

#[test]
fn arguments_are_checked_before_the_kernel() {
    all_fixes();
    let b = block();
    let e = top_front(&b);
    let round = |edges: &[usize], sizes: &[f64]| {
        blend(&b, Blend::Round, edges, sizes, &[], Corners::Filled)
    };
    assert_eq!(round(&[], &[1.0]), Err(Error::Argument));
    assert_eq!(round(&[e, e], &[1.0]), Err(Error::Argument));
    assert_eq!(round(&[999], &[1.0]), Err(Error::Argument));
    assert_eq!(round(&[e], &[0.0]), Err(Error::Argument));
    assert_eq!(round(&[e], &[f64::NAN]), Err(Error::Argument));
    assert_eq!(round(&[e], &[2e6]), Err(Error::Argument));
    assert_eq!(round(&[e], &[1.0, 2.0]), Err(Error::Argument));
    let corner = vertex_at(&b, [30.0, 0.0, 10.0]);
    let back = [SetBack {
        vertex: corner,
        distance: 1.0,
    }];
    assert!(matches!(
        blend(&b, Blend::Chamfer, &[e], &[1.0], &back, Corners::Filled),
        Err(Error::Unsupported(_))
    ));
    // a setback at a vertex the kernel does not set back (the end of one round), however
    // long: that corner is refused (#3145: the length is the kernel's, at a real corner)
    let long = [SetBack {
        vertex: corner,
        distance: 50.0,
    }];
    assert_eq!(
        blend(&b, Blend::Round, &[e], &[1.0], &long, Corners::Filled),
        Err(Error::CornerRefused { corner: 0 })
    );
    assert_eq!(
        chamfer_sides(&b, &[e], &[], 1.0, ChamferSecond::Distance(1.0)),
        Err(Error::Argument)
    );
    assert_eq!(
        chamfer_sides(&b, &[e], &[0], 1.0, ChamferSecond::Angle(PI)),
        Err(Error::Argument)
    );
    assert_eq!(
        edge_faces_along(&b, e, [f64::NAN, 0.0, 0.0]),
        Err(Error::Argument)
    );
    assert_eq!(
        edge_faces_along(&b, 999, [0.0, 0.0, 1.0]),
        Err(Error::Argument)
    );
    // nothing changed the body
    assert!(rel(volume(&b), ABC) < 1e-12);
}

/// A distance and an angle whose chamfer runs out past the other face: the refusal names the
/// angle and the bound below which one meets that face, pi less the wedge between the faces.
#[test]
fn a_chamfer_angle_past_the_other_face_is_refused_naming_its_bound() {
    all_fixes();
    let refused = |b: &Body, e: usize, angle: f64, largest: f64| {
        let first = edge_faces_along(b, e, [0.0, 0.0, -1.0]).unwrap()[0].0;
        let before = volume(b);
        match chamfer_sides(b, &[e], &[first], 2.0, ChamferSecond::Angle(angle)) {
            Err(Error::ChamferAngleTooLarge {
                edge,
                angle: asked,
                largest: bound,
            }) => {
                assert_eq!(edge, e);
                assert_eq!(asked, angle);
                assert!(rel(bound, largest) < 1e-12, "{bound} against {largest}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(volume(b), before, "a refusal leaves the body as it came in");
    };
    // a right angle between the faces: the top rim of a cylinder at 90.573 degrees
    let b = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    refused(
        &b,
        edge_at(&b, [0.0, 10.0, 20.0]),
        1.580797063408824,
        PI / 2.0,
    );
    // and a straight edge, exactly at the bound as well as past it
    let b = block();
    let e = top_front(&b);
    refused(&b, e, PI / 2.0, PI / 2.0);
    refused(&b, e, 0.75 * PI, PI / 2.0);
    // 45 degrees between a frustum's base and its side: room for 135
    let b = make_cone([0.0; 3], 10.0, 5.0, 5.0).unwrap();
    refused(&b, edge_at(&b, [0.0, 10.0, 0.0]), 2.5, 0.75 * PI);
}

/// The index of the edge of `b` nearest `p` (a case's pick lies off its edge).
fn nearest_edge(b: &Body, p: [f64; 3]) -> usize {
    let (k, brep) = kernel_copy(b);
    let q = Vec3::new(p[0], p[1], p[2]);
    let distance = |&e: &EdgeId| {
        edge_closest_point(&k, &brep, e, q)
            .unwrap()
            .closest
            .distance
    };
    let list = brep.edge_list();
    let all = list.iter().map(distance);
    all.enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
        .0
}

/// A tangent chain chamfered 1 and 2 is one chamfer: the tilted cylinder's elliptical rim, in
/// two arcs whose middles have different wedges (the kernel case
/// `2893-chamfer-two-distances-elliptical-rim`), measured at the narrowest wedge at which no
/// station folds: the wedge opens to 90 degrees plus the tilt at the rim's far tip, inside an
/// arc, and the smallest setback there keeps 1000 edge tolerances. Its one pair of offsets
/// puts the ball's centre on the cylinder of radius 5 less the wall's offset, at the
/// top's offset under the plane z = 10, so the top's rail is that cylinder's ellipse there,
/// lifted to the plane: semi-axes `R` along y and `R sqrt(5) / 2` along x, centred at
/// x = 10 less half the top's offset (the axis runs 1 along x to 2 along z).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_tangent_chain_is_one_chamfer_measured_where_no_station_folds() {
    const SQRT_5: f64 = 2.236_067_977_499_79;
    all_fixes();
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/",
        "2893-chamfer-two-distances-elliptical-rim.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b12"].clone()).unwrap();
    let (b, _) = Body::from_record(&record, true).unwrap();
    let up = [0.0, 0.0, 1.0];
    let rim = [
        nearest_edge(
            &b,
            [12.397279543126551, 4.505296518190091, 9.999999999999998],
        ),
        nearest_edge(
            &b,
            [7.602194600606031, -4.505901858302108, 9.999999999999998],
        ),
    ];
    assert_ne!(rim[0], rim[1]);
    // each arc's faces at its middle: one is the top, whose normal is up
    let mut top = 0;
    for e in rim {
        let [a, c] = edge_faces_along(&b, e, up).unwrap();
        let t = if a.1 > c.1 { a } else { c };
        assert!(rel(t.1, 1.0) < 1e-12);
        top = t.0;
    }
    let (_k, before) = kernel_copy(&b);
    let tolerance = rim
        .iter()
        .map(|&e| edge::tolerance(&before, before.edge_list()[e]).unwrap())
        .fold(0.0, f64::max);
    // At the widest wedge cos w = -1 / sqrt 5, sin w = 2 / sqrt 5. The kernel encloses it from
    // above, its normals' cosine within a gap of `tolerance / (1 + 2)`, so the cos w it uses lies
    // in [cos w - gap, cos w]; `unfolded_wedge`'s bound at each end of that range gives the rail's
    // ellipse at each end, and the built one lies between.
    let gap = tolerance / 3.0;
    let ellipse = |cos_w: f64| {
        let sin_w = (1.0 - cos_w * cos_w).sqrt();
        let c = (1.0 + 2.0 * cos_w - 1000.0 * tolerance * sin_w) / (2.0 + cos_w);
        let s = det::sin(det::acos(c));
        let (r_top, r_wall) = ((2.0 - c) / s, (1.0 - 2.0 * c) / s);
        let radius = 5.0 - r_wall;
        let half_x = radius * SQRT_5 / 2.0;
        let middle = 10.0 - r_top / 2.0;
        [radius, middle + half_x, middle - half_x]
    };
    let ends = [ellipse(-1.0 / SQRT_5), ellipse(-1.0 / SQRT_5 - gap)];
    chamfer_sides(&b, &rim, &[top, top], 1.0, ChamferSecond::Distance(2.0)).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report:?}");
    let (k, made) = kernel_copy(&b);
    let bx = made
        .face_list()
        .iter()
        .find_map(|&f| {
            let bx = face_bounding_box(&k, &made, f, true).ok()?;
            ((bx.min().z - 10.0).abs() < 1e-9 && (bx.max().z - 10.0).abs() < 1e-9).then_some(bx)
        })
        .unwrap();
    // each measure between its values at the two ends, to 1e-8 of it
    let between = |got: f64, i: usize| {
        let (a, b) = (ends[0][i], ends[1][i]);
        got >= a.min(b) - 1e-8 * a.abs() && got <= a.max(b) + 1e-8 * a.abs()
    };
    assert!(between(bx.max().y, 0), "{} {ends:?}", bx.max().y);
    assert!(between(-bx.min().y, 0), "{} {ends:?}", bx.min().y);
    assert!(between(bx.max().x, 1), "{} {ends:?}", bx.max().x);
    assert!(between(bx.min().x, 2), "{} {ends:?}", bx.min().x);
}

#[test]
fn a_round_larger_than_its_faces_is_refused_with_the_size_that_fits() {
    all_fixes();
    // a 2 thick wall, both its top edges rounded 1.5: the two rounds' bands overlap on the top
    let b = make_box([0.0; 3], [30.0, 2.0, 10.0]).unwrap();
    let edges = [
        edge_at(&b, [15.0, 0.0, 10.0]),
        edge_at(&b, [15.0, 2.0, 10.0]),
    ];
    let r = blend(&b, Blend::Round, &edges, &[1.5], &[], Corners::Filled);
    match r {
        Err(Error::TooLarge { size, kind, at, .. }) => {
            assert_eq!(kind, FitKind::Radius);
            assert!(size > 0.0 && size <= 1.0 + 1e-9, "{size}");
            let at = at.unwrap();
            assert!((at[2] - 10.0).abs() < 1e-9, "{at:?}");
        }
        Err(Error::NoRoom) => {}
        other => panic!("{other:?}"),
    }
    // refused: the body as it came in
    assert!(rel(volume(&b), 600.0) < 1e-12);
}

/// #18190: an r 1.85 rod notched by an r 0.5 disc centred on the rod's surface, at
/// (0, -1.85), from z = 5 to 15; the notch's floor and roof edges are arcs that end on the
/// rod's side. Rounded at the notch's own radius, the ball's centre stays on the notch's axis
/// and it touches the floor (roof) at the one point below it, which lies on the rod's side:
/// the round's ends in the side run down to that point, so it would take the whole floor.
/// Refused as a collapsed offset, naming a radius below 0.5 (open), at which it builds, not
/// failed while intersecting the round with the side.
#[test]
fn a_round_at_a_notch_s_radius_ending_on_a_side_through_its_axis_names_the_size_below() {
    all_fixes();
    let b = built(|k| {
        let rod = create_cylinder(k, Vec3::new(0.0, 0.0, 0.0), 1.85, 20.0)?;
        let disc = create_cylinder(k, Vec3::new(0.0, -1.85, 5.0), 0.5, 10.0)?;
        boolean_difference(k, rod, disc)
    });
    let before = volume(&b);
    let edges = [
        edge_at(&b, [0.0, -1.35, 5.0]),
        edge_at(&b, [0.0, -1.35, 15.0]),
    ];
    let size = match blend(&b, Blend::Round, &edges, &[0.5], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size, kind, why, ..
        }) => {
            let got = format!("{size} {kind:?} {why:?}");
            assert_eq!(kind, FitKind::Radius, "{got}");
            assert_eq!(
                why,
                Some(solidcore_ops::RoomReason::OffsetCollapses),
                "{got}"
            );
            assert!((0.49..0.5).contains(&size), "{got}");
            size
        }
        other => panic!("{other:?}"),
    };
    assert!(rel(volume(&b), before) < 1e-12);
    blend(&b, Blend::Round, &edges, &[size], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert!(volume(&b) > before);
}

/// A body the kernel sweeps along +z, `height` high, from a closed profile in z = 0.
fn swept(profile: &[solidcore::curve::curve::Curve], height: f64) -> Body {
    swept_along(profile, Vec3::new(0.0, 0.0, 1.0), height)
}

/// A body the kernel sweeps along the unit `direction`, `length` long, from a closed profile in
/// z = 0.
fn swept_along(profile: &[solidcore::curve::curve::Curve], direction: Vec3, length: f64) -> Body {
    let mut k = Kernel::default();
    let refs: Vec<Option<&solidcore::curve::curve::Curve>> = profile.iter().map(Some).collect();
    let b = solidcore::sweep::api_brep::create_linear_sweep(&mut k, &refs, direction, length, true)
        .unwrap();
    let store = AttributeStore::default();
    let records = NotifyRecords::new();
    let env = FromBrepEnv {
        attributes: &store,
        key_of: &loopuse::notify_ref,
        records: &records,
        curve_key: &|_: EdgeId| ObjectKey(0),
        uv_curve_key: &|_: EdgeuseId| ObjectKey(0),
        surface_key: &|_: FaceId| ObjectKey(0),
    };
    Body::from_smb(
        write_brep_to_file(&k, Some(&b), &env, false).unwrap(),
        false,
    )
    .unwrap()
}

fn segment(a: (f64, f64), b: (f64, f64)) -> solidcore::curve::curve::Curve {
    solidcore::curve::curve::Curve::from(
        solidcore::primitive::api_curves::create_line_segment(
            Vec3::new(a.0, a.1, 0.0),
            Vec3::new(b.0, b.1, 0.0),
        )
        .unwrap(),
    )
}

/// The arc about `c` of radius `r` from `from` to `to` degrees.
fn arc_deg(c: (f64, f64), r: f64, from: f64, to: f64) -> solidcore::curve::curve::Curve {
    solidcore::curve::curve::Curve::from(
        solidcore::primitive::api_curves::create_arc(Vec3::new(c.0, c.1, 0.0), r, from, to)
            .unwrap(),
    )
}

/// Half a degree, in radians.
const HALF_DEGREE: f64 = 0.008_726_646_259_971_648;

/// A slot 2 high: two straights 10 long, 4 apart, joined by half circles of radius 2.
fn slot() -> Body {
    swept(
        &[
            segment((0.0, 0.0), (10.0, 0.0)),
            arc_deg((10.0, 2.0), 2.0, -90.0, 90.0),
            segment((10.0, 4.0), (0.0, 4.0)),
            arc_deg((0.0, 2.0), 2.0, 90.0, 270.0),
        ],
        2.0,
    )
}

/// The slot's top outline is one tangent chain: from its front straight, all four top edges;
/// a box edge runs on into nothing. Indices are checked before the kernel.
#[test]
fn the_tangent_chain_runs_round_the_slot() {
    all_fixes();
    let b = slot();
    let front = edge_at(&b, [5.0, 0.0, 2.0]);
    let chain = tangent_chain(&b, None, &[front], &[], HALF_DEGREE).unwrap();
    assert!(chain.undecided.is_empty(), "{chain:?}");
    let chain = chain.members;
    assert_eq!(chain.len(), 4, "{chain:?}");
    assert_eq!(chain[0], front);
    for p in [[5.0, 4.0, 2.0], [12.0, 2.0, 2.0], [-2.0, 2.0, 2.0]] {
        assert!(chain.contains(&edge_at(&b, p)), "{p:?}");
    }
    let bx = block();
    let e = top_front(&bx);
    let chain = |edges: &[usize], angle: f64| tangent_chain(&bx, None, edges, &[], angle);
    assert_eq!(chain(&[e], HALF_DEGREE).unwrap().members, vec![e]);
    assert_eq!(chain(&[99], 0.01), Err(Error::Argument));
    assert_eq!(chain(&[e], 0.0), Err(Error::Argument));
    assert_eq!(chain(&[], 0.01), Err(Error::Argument));
}

/// tangency-labs/solidcore#3540: a stadium, two half circles of radius `R` 5 joined by flat
/// sides `l` long, extruded 10, its top rim rounded 0.5 as one tangent chain. Each flat side
/// is a plane strip tangent to both arcs: it lies within `l^2 / 2R` of the arc's cylinder it
/// leaves, 1e-7 at `l` 0.001. From 0.005 down the cleanup before the blend took the strip at
/// one side for a split of the cylinder and merged the two faces, so that side's round became
/// a piece of the arc's torus swept 0.01 degrees, whose net the record could not read back.
/// At 0.005 the blend refused instead. Both flat sides stay planes, each with its own round.
/// The block's 6 faces, 12 edges and 8 vertices gain a face per rounded rim edge (10); each
/// rim edge becomes the round's two edges and each rim vertex two vertices with an edge
/// across the round between them (12 + 4 + 4 = 20 edges, 4 + 8 = 12 vertices, one shell).
///
/// The volume: the stadium's `10 (pi R^2 + 2 R l)` less the round's section
/// `s = r^2 (1 - pi/4)` along the two flat sides, `2 l s`, and by Pappus round the half
/// circles, whose section's centroid lies `r (10 - 3 pi) / (12 - 3 pi)` in from the rim:
/// `2 pi (R - r (10 - 3 pi) / (12 - 3 pi)) s`.
#[test]
fn a_stadium_with_sliver_sides_rounds_its_rim_and_keeps_its_flat_sides() {
    use solidcore_record::brep::Surface as RecordSurface;
    all_fixes();
    let (big, r) = (5.0_f64, 0.5_f64);
    for l in [0.01, 0.005, 0.001, 0.0005, 0.0001] {
        let profile = [
            Curve::Arc {
                center: [0.0, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: big,
                start: PI / 2.0,
                end: 1.5 * PI,
            },
            Curve::Line {
                start: [0.0, -big, 0.0],
                end: [l, -big, 0.0],
            },
            Curve::Arc {
                center: [l, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: big,
                start: -PI / 2.0,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [l, big, 0.0],
                end: [0.0, big, 0.0],
            },
        ];
        let b = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            10.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let pick = edge_at(&b, [-big, 0.0, 10.0]);
        let chain = tangent_chain(&b, None, &[pick], &[], HALF_DEGREE).unwrap();
        assert_eq!(chain.members.len(), 4, "l {l}: {chain:?}");
        let made = blend(&b, Blend::Round, &chain.members, &[r], &[], Corners::Filled);
        assert!(made.is_ok(), "l {l}: {made:?}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "l {l}");
        let s = r * r * (1.0 - PI / 4.0);
        let inset = r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
        let want =
            10.0 * (PI * big * big + 2.0 * big * l) - 2.0 * l * s - 2.0 * PI * (big - inset) * s;
        let v = volume(&b);
        assert!(rel(v, want) < 1e-9, "l {l}: volume {v}, closed form {want}");
        // top, bottom, the two flat sides and the two half cylinders, and the round's four
        // pieces; the planes are the top, the bottom and both flat sides
        let record = b.to_record().unwrap().0;
        let planes = record
            .faces
            .iter()
            .filter(|f| {
                matches!(
                    f.surface,
                    RecordSurface::Plane { .. } | RecordSurface::PlaneThrough { .. }
                )
            })
            .count();
        let counts = (
            record.faces.len(),
            record.edges.len(),
            record.vertices.len(),
            record.shells.len(),
        );
        assert_eq!((counts, planes), ((10, 20, 12, 1), 4), "l {l}");
        let back = Body::from_record(&record, true);
        assert!(back.is_ok(), "l {l}: read back: {:?}", back.err());
    }
}

/// A plate with a through slot 1.8 wide: its small end arc (radius 0.9) and the straight
/// next to it, both on the top face, take a 1 mm chamfer together. SolidCraft #22092: the
/// chamfer is wider than the slot is half-wide and the bands meet on the arc's tangent
/// seams, which refused with "Fillet Corner Error: Unable to Compute Geometry"; the
/// straight edge alone and the pair at 0.5 mm built. The slot is a run 8 long with a
/// half-cylinder end, so the top rim is a straight 8 long and a half circle of radius 0.9
/// that meet on the arc's tangent seams.
fn slotted_plate() -> Body {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;

    let plate = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
    let run = make_box([-0.9, 0.0, 0.0], [1.8, 8.0, 12.0]).unwrap();
    let end = make_cylinder([0.0, 8.0, 0.0], 0.9, 12.0).unwrap();
    let slot = boolean(run, end, BooleanOp::Union).unwrap().unwrap();
    boolean(plate, slot, BooleanOp::Subtract).unwrap().unwrap()
}

fn slotted_plate_top_rim(body: &Body) -> [usize; 2] {
    [
        edge_at(body, [0.9, 4.0, 10.0]),
        edge_at(body, [0.0, 8.9, 10.0]),
    ]
}

/// The pair builds, valid, one solid, nothing dropped, at 1 mm — the reported refusal —
/// and at 0.5 mm; the straight edge alone removes its bands' exact volume: a 45° chamfer
/// of distance d takes a d²/2 section along a straight rim, here 8 d²/2.
#[test]
fn a_chamfer_wider_than_half_the_slot_builds_on_the_arc_and_its_straight() {
    all_fixes();
    let before = volume(&slotted_plate());
    assert!(rel(before, 4000.0 - (1.8 * 8.0 + PI * 0.81 / 2.0) * 10.0) < 1e-9);
    for (edges, size) in [(&[0][..], 1.0), (&[0, 1][..], 0.5), (&[0, 1][..], 1.0)] {
        let body = slotted_plate();
        let rim = slotted_plate_top_rim(&body);
        let picked: Vec<usize> = edges.iter().map(|&i| rim[i]).collect();
        let made = blend(
            &body,
            Blend::Chamfer,
            &picked,
            &[size],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert_eq!(made.dropped, [false; 2][..edges.len()]);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(body.solid_count().unwrap(), 1);
        let after = volume(&body);
        assert!(after < before, "{edges:?} at {size}: nothing removed");
        if edges.len() == 1 {
            assert!(
                rel(after, before - 0.5 * size * size * 8.0) < 1e-9,
                "{edges:?} at {size}"
            );
        }
    }
}

/// The slot's seam, where its straight side runs into its round end, has no blend: its faces
/// meet tangentially all along it. Refused with its index, the body as it came in.
#[test]
fn an_edge_with_no_blend_is_named() {
    all_fixes();
    let b = slot();
    let seam = edge_at(&b, [10.0, 0.0, 1.0]);
    let before = volume(&b);
    let r = blend(&b, Blend::Round, &[seam], &[0.5], &[], Corners::Filled);
    assert_eq!(
        r,
        Err(Error::EdgeNotBlendable {
            edge: seam,
            reason: Unblendable::Smooth,
        })
    );
    assert!(rel(volume(&b), before) < 1e-12);
}

/// A crease whose faces turn by atan(0.0875) (5 degrees) at x = 10: a round of 1e-4 lies within
/// the edge's tolerance of it and is refused, naming the smallest radius that rounds it; a
/// round of 0.5 builds.
#[test]
fn a_round_too_small_to_change_the_part_is_refused() {
    all_fixes();
    let crease = || {
        swept(
            &[
                segment((0.0, 0.0), (10.0, 0.0)),
                segment((10.0, 0.0), (20.0, 0.875)),
                segment((20.0, 0.875), (20.0, 10.0)),
                segment((20.0, 10.0), (0.0, 10.0)),
                segment((0.0, 10.0), (0.0, 0.0)),
            ],
            5.0,
        )
    };
    let b = crease();
    let e = edge_at(&b, [10.0, 0.0, 2.5]);
    let before = volume(&b);
    match blend(&b, Blend::Round, &[e], &[1e-4], &[], Corners::Filled) {
        Err(Error::RoundTooSmall {
            edge,
            turn,
            tolerance,
            smallest,
        }) => {
            assert_eq!(edge, e);
            // atan(0.0875), to the kernel's evaluation
            assert!((turn - 0.087_277_712_949_461_45).abs() < 1e-12, "{turn}");
            assert!(tolerance > 0.0 && smallest > 1e-4, "{tolerance} {smallest}");
        }
        other => panic!("{other:?}"),
    }
    assert!(rel(volume(&b), before) < 1e-12);
    let b = crease();
    blend(&b, Blend::Round, &[e], &[0.5], &[], Corners::Filled).unwrap();
    assert!(volume(&b) < before);
}

/// #31046: a plate with a D-shaped hole (a circle of radius 3.03 cut flat at x = 2.25) whose rim
/// edges are rounded 0.06. Where the arc's round meets the flat's, the short edge between them
/// turns its faces by acos(2.25 / 3.03), 42 degrees, at its top and fades to tangent where both
/// rounds run into the plate's face. Rounds of 0.01 to 0.05 of it stand thousandths off the
/// crease at the top, far past its tolerance, and build; they were refused as too small, by the
/// turn at the station nearest the fading end (4.3 degrees).
#[test]
fn a_small_round_of_a_crease_that_fades_to_tangent_builds() {
    use solidcore_ops::boolean::{boolean, union_all};
    use solidcore_ops::BooleanOp;

    all_fixes();
    // The arc of radius `r` about the z axis from `a0` to `a1` in z = 0, as a rational
    // quadratic B-spline of `n` equal pieces.
    let arc = |r: f64, a0: f64, a1: f64, n: usize| {
        let d = (a1 - a0) / n as f64;
        let w = det::cos(d / 2.0);
        let mut points = vec![[r * det::cos(a0), r * det::sin(a0), 0.0, 1.0]];
        let mut knots = vec![0.0; 3];
        for i in 0..n {
            let (m, e) = (a0 + d * (i as f64 + 0.5), a0 + d * (i as f64 + 1.0));
            points.push([r / w * det::cos(m), r / w * det::sin(m), 0.0, w]);
            points.push([r * det::cos(e), r * det::sin(e), 0.0, 1.0]);
            if i + 1 < n {
                let k = (i + 1) as f64 / n as f64;
                knots.extend([k, k]);
            }
        }
        knots.extend([1.0; 3]);
        Curve::Nurbs {
            degree: 2,
            points,
            knots,
        }
    };
    let edges_where = |b: &Body, keep: &dyn Fn(&[[f64; 3]]) -> bool| -> Vec<usize> {
        let order = b.own_order();
        (0..b.counts().unwrap()[1])
            .filter(|&e| keep(&b.edge_points(&order, e, 5).unwrap()))
            .collect()
    };
    let (r, flat) = (3.03_f64, 2.25_f64);
    let t0 = det::acos(flat / r);
    let h = r * det::sin(t0);
    let d = vec![
        arc(r, t0, 2.0 * PI - t0, 4),
        Curve::Line {
            start: [flat, -h, 0.0],
            end: [flat, h, 0.0],
        },
    ];
    let prism =
        |dir: f64| extrude(&d, [0.0, 0.0, dir], 3.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let hole = union_all(vec![prism(1.0), prism(-1.0)]).unwrap();
    let plate = make_box([-5.0, -5.0, -1.5], [10.0, 10.0, 3.0]).unwrap();
    let body = boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap();
    let rims = edges_where(&body, &|q| {
        q.iter()
            .all(|p| (p[2].abs() - 1.5).abs() < 1e-9 && p[0].hypot(p[1]) < 4.0)
    });
    assert_eq!(rims.len(), 4);
    let mitre_first = BlendOptions {
        turn: Turn::MitreFirst,
        ..BlendOptions::default()
    };
    blend_with(
        &body,
        Blend::Round,
        &rims,
        &[0.06],
        &[],
        Corners::Filled,
        mitre_first,
    )
    .unwrap();
    let before = volume(&body);
    // the short edge at the top corner, from (2.25, -2.03, 1.44) to (2.31, -2.05, 1.5)
    let short = edges_where(&body, &|q| {
        q.iter()
            .all(|p| p[0] > 2.24 && p[0] < 2.32 && p[1] < -2.0 && p[1] > -2.1 && p[2] > 1.43)
            && (q[4][2] - q[0][2]).abs() > 0.02
    });
    assert_eq!(short.len(), 1);
    for size in [0.01, 0.03, 0.05] {
        let b = body.copy().unwrap();
        blend(&b, Blend::Round, &short, &[size], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("a round of {size} builds: {e:?}"));
        let added = volume(&b) - before;
        assert!(added > 0.0 && added < 1e-5, "{size}: {added}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{size}");
    }
}

/// #3351: on a square edge of a body of tolerance 1e-5, a round narrower across its faces
/// than eight tolerances (its chord, r*sqrt(2), below 8e-5) is refused as too small, naming
/// the smallest that builds, 8e-5/sqrt(2) and one part in a million: 2e-5 lies within
/// tolerance of the edge, 2.5e-5 failed with no fillet faces made and 4e-5 failed matching
/// its edges, untyped. A round of the smallest named builds exact, and so do rounds just
/// above it. So on a 120 degree turn, where a chord of exactly eight tolerances fails.
#[test]
fn a_round_narrower_than_eight_tolerances_is_refused_naming_one_that_builds() {
    all_fixes();
    let floor = 8e-5 / std::f64::consts::SQRT_2 * (1.0 + 1e-6);
    let mut smallest = 0.0;
    for r in [2e-5, 2.5e-5, 4e-5, 5.5e-5] {
        let b = block();
        let e = edge_at(&b, [15.0, 0.0, 0.0]);
        match blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            Err(Error::RoundTooSmall {
                edge, smallest: s, ..
            }) => {
                assert_eq!(edge, e);
                assert!((s - floor).abs() < 1e-9 * floor, "{r} {s}");
                smallest = s;
            }
            other => panic!("{r}: {other:?}"),
        }
        assert!(rel(volume(&b), ABC) < 1e-12, "{r}");
    }
    for r in [smallest, 5.7e-5, 6e-5] {
        let b = block();
        let e = edge_at(&b, [15.0, 0.0, 0.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("a round of {r} builds: {err}"));
        let removed = 30.0 * r * r * (1.0 - std::f64::consts::FRAC_PI_4);
        assert!(
            ((ABC - volume(&b)) - removed).abs() < 1e-3 * removed,
            "{r} {}",
            volume(&b)
        );
        assert_eq!(b.counts().unwrap(), [7, 15, 10], "{r}");
    }
    // a prism whose edge at the origin turns its faces by 120 degrees
    let a = 10.0 / det::tan(60f64.to_radians());
    let prism = || {
        swept(
            &[
                segment((0.0, 0.0), (20.0, 0.0)),
                segment((20.0, 0.0), (20.0, 10.0)),
                segment((20.0, 10.0), (a, 10.0)),
                segment((a, 10.0), (0.0, 0.0)),
            ],
            10.0,
        )
    };
    let turn = 120f64.to_radians();
    let floor = 8e-5 / (2.0 * det::sin(0.5 * turn)) * (1.0 + 1e-6);
    let b = prism();
    let before = volume(&b);
    let e = edge_at(&b, [0.0, 0.0, 5.0]);
    match blend(&b, Blend::Round, &[e], &[4.5e-5], &[], Corners::Filled) {
        Err(Error::RoundTooSmall {
            edge, smallest: s, ..
        }) => {
            assert_eq!(edge, e);
            assert!((s - floor).abs() < 1e-9 * floor, "{s}");
            smallest = s;
        }
        other => panic!("4.5e-5 at 120 degrees: {other:?}"),
    }
    assert!(rel(volume(&b), before) < 1e-12);
    for r in [smallest, 4.7e-5] {
        let b = prism();
        let e = edge_at(&b, [0.0, 0.0, 5.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("a round of {r} at 120 degrees builds: {err}"));
        let removed = 10.0 * r * r * (det::tan(0.5 * turn) - 0.5 * turn);
        assert!(
            ((before - volume(&b)) - removed).abs() < 1e-3 * removed,
            "{r}"
        );
    }
}

/// #17511: a round of 8 on a quarter circle of radius 10 that meets a straight side 16.7
/// degrees off tangent. On the top, the round of the arc touches the circle of radius 2 about
/// the arc's centre and the round of the side touches the line 8 in from it; they cross twice,
/// 2.4 apart, and the corner is where the arc's own round meets the side's: on the arc's side of
/// its end. The arc is shorter than twice the radius, so a guess measured along the edges lies
/// near the arc's far end, and the solve found the other crossing, a ball past the arc's end,
/// whose mitre with the side's round did not reach it. The crossing nearest the vertex builds.
#[test]
fn a_round_on_an_arc_shorter_than_its_diameter_meets_the_next_side_at_its_own_crossing() {
    all_fixes();
    let b = swept(
        &[
            segment((0.0, 0.0), (30.0, 0.0)),
            segment((30.0, 0.0), (30.0, 20.0)),
            arc_deg((20.0, 20.0), 10.0, 0.0, 90.0),
            segment((20.0, 30.0), (0.0, 24.0)),
            segment((0.0, 24.0), (0.0, 0.0)),
        ],
        10.0,
    );
    let half = 0.5_f64.sqrt() * 10.0;
    let edges = [
        edge_at(&b, [15.0, 0.0, 10.0]),
        edge_at(&b, [30.0, 10.0, 10.0]),
        edge_at(&b, [20.0 + half, 20.0 + half, 10.0]),
        edge_at(&b, [10.0, 27.0, 10.0]),
        edge_at(&b, [0.0, 12.0, 10.0]),
    ];
    let before = volume(&b);
    blend(&b, Blend::Round, &edges, &[8.0], &[], Corners::Filled).unwrap();
    assert!(volume(&b) < before);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // the side's unit direction from the arc's end and its normal into the part
    let len = 436.0_f64.sqrt();
    let (t, n) = ((-20.0 / len, -6.0 / len), (6.0 / len, -20.0 / len));
    // the round's contact circle about (20, 20) meets the side's contact line 8 in from it
    let h = 8.0 - 200.0 / len;
    let w = (4.0 - h * h).sqrt();
    let crossing = |sign: f64| {
        [
            20.0 + h * n.0 + sign * w * t.0,
            20.0 + h * n.1 + sign * w * t.1,
            10.0,
        ]
    };
    let nearest = |p: [f64; 3]| {
        let (_, brep) = kernel_copy(&b);
        brep.vertex_list()
            .iter()
            .map(|&v| {
                let q = solidcore::query::api_queries::vertex_get_point(&brep, v).unwrap();
                (det::powi(q.x - p[0], 2) + det::powi(q.y - p[1], 2) + det::powi(q.z - p[2], 2))
                    .sqrt()
            })
            .fold(f64::INFINITY, f64::min)
    };
    // on the arc's side of its end (x > 20): a vertex; past it: none
    assert!(
        nearest(crossing(-1.0)) < 1e-6,
        "{}",
        nearest(crossing(-1.0))
    );
    assert!(nearest(crossing(1.0)) > 1.0, "{}", nearest(crossing(1.0)));
}

/// solidcore#2250's box: 40 x 30 x 20, its top back edge chamfered 5 (V0 23500); A, the
/// chamfer's top edge (a 135 degree wedge), and B, the bottom front edge (90 degrees), rounded
/// curvature-continuously r 2 in one call, in either order. Each round takes off its own ball's
/// area, r^2 (cot(a/2) - (pi - a)/2) per unit length (0.0860579227 for A, 0.8584073464 for
/// B), along 40: the kernel resolves the equal-area thumbweight from each station's own wedge.
#[test]
fn curvature_rounds_over_mixed_wedges_each_take_their_own_balls_area() {
    all_fixes();
    let per_length = 0.086_057_922_7 + 0.858_407_346_4;
    let run = |a_first: bool| -> f64 {
        let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
        let back = edge_at(&b, [20.0, 30.0, 20.0]);
        blend(&b, Blend::Chamfer, &[back], &[5.0], &[], Corners::Filled).unwrap();
        assert!(rel(volume(&b), 23500.0) < 1e-9);
        let a = edge_at(&b, [20.0, 25.0, 20.0]);
        let bottom = edge_at(&b, [20.0, 0.0, 0.0]);
        let edges = if a_first { [a, bottom] } else { [bottom, a] };
        blend(&b, Blend::Curvature, &edges, &[2.0], &[], Corners::Filled).unwrap();
        23500.0 - volume(&b)
    };
    let ab = run(true);
    let ba = run(false);
    assert!((ab - 40.0 * per_length).abs() < 1e-5, "[A, B] took {ab}");
    assert!((ba - 40.0 * per_length).abs() < 1e-5, "[B, A] took {ba}");
    assert!((ab - ba).abs() < 1e-7, "{ab} {ba}");
}

/// #3145: a chamfer too large for its faces is refused with the distance that builds, which the
/// kernel reads through the chamfer's definition (its offsets linear in its sizes at the edge's
/// wedge), and that distance builds. A 2 thick wall, both its top edges chamfered 1.5 at
/// equal distances: square edges, so each chamfer's setback is its distance, and the two bands
/// on the top meet when the setbacks are 1 each: the fit is 1. Chamfered at it, each edge
/// loses the prism of the right triangle of side 1 along the wall's 30: `2 * 30 / 2` removed.
#[test]
fn a_chamfer_too_large_is_refused_with_the_distance_that_builds() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 2.0, 10.0]).unwrap();
    let edges = [
        edge_at(&b, [15.0, 0.0, 10.0]),
        edge_at(&b, [15.0, 2.0, 10.0]),
    ];
    let size = match blend(&b, Blend::Chamfer, &edges, &[1.5], &[], Corners::Filled) {
        Err(Error::TooLarge { size, kind, .. }) => {
            assert_eq!(kind, FitKind::Distance);
            size
        }
        other => panic!("{other:?}"),
    };
    // the kernel's fit read through the chamfer's offsets and back: lines, so no quadrature,
    // only the fit's and the conversions' rounding (measured 1.1e-13)
    assert!((size - 1.0).abs() <= 1e-12, "{size}");
    let before = volume(&b);
    blend(&b, Blend::Chamfer, &edges, &[size], &[], Corners::Filled).unwrap();
    let removed = before - volume(&b);
    let want = 30.0 * size * size;
    assert!(rel(removed, want) <= 1e-9, "{removed} vs {want}");
}

/// The two selected rims of a quadratic-ended extrusion approach across a 0.6 mm
/// terminal strip (#19108). A fixed-angle refusal names the first distance and a
/// point on the limiting top face; explicit two-distance input keeps its common scale.
#[test]
fn a_distance_angle_chamfer_on_a_curved_tip_names_its_distance_edge_and_limiting_face() {
    use solidcore::nurbs::b_spline_curve::BSplineCurve;
    use solidcore::nurbs::math::CPoint;
    use solidcore_ops::RoomReason;

    all_fixes();
    let outline = || {
        let quadratic = BSplineCurve::from_data(
            3,
            2,
            5,
            2,
            &[
                CPoint::new(10.0, 0.6, 0.0, 1.0),
                CPoint::new(5.0, 0.6, 0.0, 1.0),
                CPoint::new(0.0, 5.0, 0.0, 1.0),
            ],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let native = swept(
            &[
                segment((0.0, 0.0), (10.0, 0.0)),
                segment((10.0, 0.0), (10.0, 0.6)),
                solidcore::curve::curve::Curve::from(quadratic),
                segment((0.0, 5.0), (0.0, 0.0)),
            ],
            10.0,
        );
        // Application bodies pass through the record boundary: a native curved
        // extrusion wall returns as a B-spline with the same translated net.
        let (record, _) = native.to_record().unwrap();
        Body::from_record(&record, true).unwrap().0
    };
    let angle = 80.0_f64.to_radians();
    let mut distance_fit = None;
    for second in [
        ChamferSecond::Angle(angle),
        ChamferSecond::Distance(det::tan(angle)),
    ] {
        let b = outline();
        let before = b.to_record().unwrap().0;
        let picks = [edge_at(&b, [5.0, 0.0, 10.0]), edge_at(&b, [5.0, 1.7, 10.0])];
        let e = chamfer_sides_facing(&b, &picks, 1.0, second, [0.0, 0.0, 1.0]).unwrap_err();
        let Error::TooLarge {
            size,
            kind,
            at: Some(at),
            face: Some(face),
            why: Some(RoomReason::BandsOverlap),
            ..
        } = e
        else {
            panic!("{e:?}");
        };
        let expected_kind = match second {
            ChamferSecond::Angle(_) => FitKind::Distance,
            ChamferSecond::Distance(_) => FitKind::Scale,
        };
        assert_eq!(kind, expected_kind);
        // The terminal event is 0.6 / 2; the named open fit is below it.
        assert!(size > 0.29 && size < 0.3, "{size}");
        assert!((at[2] - 10.0).abs() < 1e-12, "edge {at:?}");
        assert!((face[2] - 10.0).abs() < 1e-12, "limiting top face {face:?}");
        assert!(face[0] > 0.0 && face[0] < 10.0 && face[1] > 0.0, "{face:?}");
        assert_eq!(
            b.to_record().unwrap().0,
            before,
            "a refusal leaves its input intact"
        );
        if kind == FitKind::Distance {
            distance_fit = Some(size);
        } else {
            assert!((size - distance_fit.unwrap()).abs() < 1e-12);
        }
    }
}

/// #3145: a setback longer than an edge at a real set-back corner is the kernel's refusal before
/// the trace, naming the largest that fits: the block's corner at (30, 0, 10) with its three
/// edges rounded 1 and set back 50, its shortest edge 10 long. A setback of 10 would leave that
/// edge's round no length (an open bound), so the size named is 10 less a thousand of the
/// edge's tolerances; set back that, the block builds, and just above it is refused. Without
/// the check the trace refused first, as a round too large (radius 19.99, the corners taking a
/// whole edge).
#[test]
fn a_setback_too_long_at_a_corner_is_refused_by_the_kernel() {
    all_fixes();
    let b = block();
    let edges = [
        edge_at(&b, [15.0, 0.0, 10.0]),
        edge_at(&b, [30.0, 10.0, 10.0]),
        edge_at(&b, [30.0, 0.0, 5.0]),
    ];
    let corner = vertex_at(&b, [30.0, 0.0, 10.0]);
    let set_back = |distance: f64| {
        [SetBack {
            vertex: corner,
            distance,
        }]
    };
    let tol = {
        let (_k, kb) = kernel_copy(&b);
        edge::tolerance(&kb, kb.edge_list()[edges[2]]).unwrap()
    };
    let named = match blend(
        &b,
        Blend::Round,
        &edges,
        &[1.0],
        &set_back(50.0),
        Corners::Filled,
    ) {
        Err(Error::SetbackTooLong { vertex, largest }) => {
            assert_eq!(vertex, corner);
            // the least of the three edges' lengths (lines: exact), the far ends set back none,
            // less the fit margin
            let want = 10.0 - 1000.0 * tol;
            assert!((largest - want).abs() <= 1e-12, "{largest} against {want}");
            largest
        }
        other => panic!("{other:?}"),
    };
    // just above the named size: refused by the same test, the block unchanged
    match blend(
        &b,
        Blend::Round,
        &edges,
        &[1.0],
        &set_back(named + 1e-9),
        Corners::Filled,
    ) {
        Err(Error::SetbackTooLong { vertex, .. }) => assert_eq!(vertex, corner),
        other => panic!("{other:?}"),
    }
    assert!(rel(volume(&b), 6000.0) < 1e-12);
    // at it: the block builds (the rounds take volume)
    blend(
        &b,
        Blend::Round,
        &edges,
        &[1.0],
        &set_back(named),
        Corners::Filled,
    )
    .unwrap();
    assert!(volume(&b) < 6000.0);
}

/// Cancel stops a long fillet promptly (solidcore#3247): a 2 mm round along one helical edge of
/// a 20-turn square coil, with its tangent chain (the whole edge), runs for minutes. Measured in
/// the token's polls, not in time: a token cancelled from its `m`-th poll
/// (`CancelToken::after_polls`) stops the fillet there. It returns `Cancelled`, which also shows
/// the fillet was still running at poll `m`, and the token is polled exactly once after the poll
/// that cancelled it: by the session as the call returns, asking whether it was cancelled
/// (`session::run_with`, or `with_body` deciding whether to keep its edit). Any further poll
/// would be work done after the cancel. `m` is a quarter of the 15,473 polls the fillet made in
/// its first second, measured on SolidCraft 9a342278 (cancel-timing round 1). Should the fillet
/// get fast enough to finish before `m`, this fails with `Ok`: then pick a longer case.
#[test]
fn a_cancelled_long_fillet_stops_promptly() {
    use solidcore_ops::cancel::{within, CancelToken};
    use solidcore_ops::sweep::{screw_sweep, Curve};
    all_fixes();
    let corners = [
        [19.0, 0.0, 0.0],
        [32.0, 0.0, 0.0],
        [32.0, 0.0, 13.0],
        [19.0, 0.0, 13.0],
    ];
    let square: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect();
    let coil = screw_sweep(
        &square,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        15.24,
        20.0,
        None,
        15.24e-4,
    )
    .unwrap();
    // the inner lower helix half a turn in, whichever way the sweep turns
    let (k, brep) = kernel_copy(&coil);
    let q = Vec3::new(-19.0, 0.0, 15.24 / 2.0);
    let edge = (0..brep.edge_list().len())
        .min_by(|&a, &b| {
            let d = |i: usize| {
                edge_closest_point(&k, &brep, brep.edge_list()[i], q)
                    .unwrap()
                    .closest
                    .distance
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap();
    let chain = tangent_chain(&coil, None, &[edge], &[], 0.1)
        .unwrap()
        .members;
    let m: u64 = 15_473 / 4;
    let token = CancelToken::after_polls(m);
    let r = within(&token, || {
        blend(&coil, Blend::Round, &chain, &[2.0], &[], Corners::Filled)
    });
    eprintln!("the fillet cancelled at {m}, polled {:?}", token.polls());
    assert_eq!(r.map(|_| ()), Err(Error::Cancelled));
    assert_eq!(token.polls(), Some(m + 1));
}

/// A failure the kernel types as not supported, after the session noted no room with a fit
/// (or an unsupported vertex), is its own cause: [`solidcore_ops::blend::session_refusal`]
/// gives it back rather than sizing it from the earlier note (SolidCraft's own mapping made it
/// `TooLarge` before it took ops'). The note is real: a 20 cube's three corner edges rounded
/// 20, refused naming 19.99 (the case of SolidCraft's `a_cliff_overflow_the_fork_refuses_has_no_room`).
#[test]
fn a_kernel_unsupported_after_a_no_room_note_is_its_own_cause() {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
    use solidcore::kernel::UpstreamFixes;
    use solidcore::SolidError;
    use solidcore_ops::blend::{session_refusal, Refusal, SessionCall};
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let mut b = create_box(&mut k, Vec3::ZERO, 20.0, 20.0, 20.0).unwrap();
    let at = [
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(0.0, 0.0, 10.0),
    ];
    let edges: Vec<EdgeId> = at
        .iter()
        .map(|&q| {
            b.edges()
                .ids()
                .min_by(|&x, &y| {
                    let d = |e| edge_closest_point(&k, &b, e, q).unwrap().closest.distance;
                    d(x).total_cmp(&d(y))
                })
                .unwrap()
        })
        .collect();
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    let circular = [FilletSurfaceGeneratorType::Circular];
    s.prepare_per_edge_constant_radius(&mut k, &edges, &[20.0; 3], &circular, 1, 1.0)
        .unwrap();
    s.create_corners(&k, None).unwrap();
    let refused = s.do_filleting(&mut k, None).unwrap_err();
    // the note: no room, with the fit
    let sized = session_refusal(&s, refused, SessionCall::default()).unwrap();
    let Refusal::TooLarge { size, .. } = sized.on(&k, s.target()).unwrap() else {
        panic!("not sized")
    };
    assert!((size - 19.99).abs() < 1e-9, "{size}");
    let unsupported = SolidError::Unsupported {
        operation: "test",
        reason: "a construction the kernel does not build",
    };
    for corner in [false, true] {
        let call = SessionCall {
            corner,
            ..SessionCall::default()
        };
        assert_eq!(
            session_refusal(&s, unsupported.clone(), call).map(|_| ()),
            Err(unsupported.clone()),
            "corner {corner}"
        );
    }
}

/// An L of legs 40 and width 20, 10 high: its inner upright edge at (20, 20) is concave between
/// two flat faces and ends on the flat top and bottom, so a round can be carried on past
/// either face: each is named by its index, with the slab's frame at the edge's start, the
/// edge's 10 along it, and `along` × `across` the face's outward normal (+x or +y). A convex
/// edge has none; an index past the edges and a radius that is not positive are refused before
/// the kernel.
#[test]
fn the_faces_a_round_is_carried_on_past_are_the_kernels() {
    all_fixes();
    let l = [
        (0.0, 0.0),
        (40.0, 0.0),
        (40.0, 20.0),
        (20.0, 20.0),
        (20.0, 40.0),
        (0.0, 40.0),
    ];
    let profile: Vec<_> = (0..l.len())
        .map(|i| segment(l[i], l[(i + 1) % l.len()]))
        .collect();
    let b = swept(&profile, 10.0);
    let inner = nearest_edge(&b, [20.0, 20.0, 5.0]);
    let found = solidcore_ops::carried_faces(&b, inner, 6.0).unwrap();
    assert_eq!(found.len(), 2);
    assert_ne!(found[0].face, found[1].face);
    let mut normals = Vec::new();
    for c in &found {
        assert!(c.face < b.to_record().unwrap().0.faces.len());
        assert!((c.origin[0] - 20.0).abs() < 1e-9 && (c.origin[1] - 20.0).abs() < 1e-9);
        assert_eq!(
            c.outline,
            [
                [0.0, -c.reach],
                [10.0, -c.reach],
                [10.0, c.reach],
                [0.0, c.reach]
            ]
        );
        assert_eq!(c.depth, [-c.reach, 0.0]);
        let (a, x) = (
            Vec3::new(c.along[0], c.along[1], c.along[2]),
            Vec3::new(c.across[0], c.across[1], c.across[2]),
        );
        normals.push(a.cross(x));
    }
    let is = |n: Vec3, x: f64, y: f64| (n - Vec3::new(x, y, 0.0)).length() < 1e-9;
    assert!(normals.iter().any(|&n| is(n, 1.0, 0.0)) && normals.iter().any(|&n| is(n, 0.0, 1.0)));
    let convex = nearest_edge(&b, [40.0, 0.0, 5.0]);
    assert!(solidcore_ops::carried_faces(&b, convex, 6.0)
        .unwrap()
        .is_empty());
    assert!(matches!(
        solidcore_ops::carried_faces(&b, 999, 6.0),
        Err(Error::Argument)
    ));
    assert!(matches!(
        solidcore_ops::carried_faces(&b, inner, 0.0),
        Err(Error::Argument)
    ));
}

/// The L of legs 40 and width 20, `height` high, less what lies above the plane through
/// (`x0`, `z0`) and (`x1`, `z1`) in the side view (x across, z up), from `x0` to `x1`.
fn l_cut_by_a_slope(height: f64, [x0, z0]: [f64; 2], [x1, z1]: [f64; 2]) -> Body {
    let l = [
        (0.0, 0.0),
        (40.0, 0.0),
        (40.0, 20.0),
        (20.0, 20.0),
        (20.0, 40.0),
        (0.0, 40.0),
    ];
    let profile: Vec<_> = (0..l.len())
        .map(|i| segment(l[i], l[(i + 1) % l.len()]))
        .collect();
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], -1.0, a[1]],
        end: [b[0], -1.0, b[1]],
    };
    let top = z0.max(z1) + height;
    let above = extrude(
        &[
            line([x0, z0], [x1, z1]),
            line([x1, z1], [x1, top]),
            line([x1, top], [x0, top]),
            line([x0, top], [x0, z0]),
        ],
        [0.0, 1.0, 0.0],
        42.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    solidcore_ops::boolean::boolean(
        swept(&profile, height),
        above,
        solidcore_ops::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap()
}

/// The L above, 30 high, its top cut off by the plane z = 15 + x / 4: the inner upright edge
/// at (20, 20) now runs from the flat bottom to that plane, 20 up. The plane holds the normal
/// of the edge's face y = 20 and not that of its face x = 20, so a round is carried on past
/// the first only. Its slab's outline lies in y = 20 with two corners on the bottom and two
/// on the sloped plane. The traces of the bottom and the plane cross at x = -60, 80 from the
/// edge, on the side x falls: a round of 6 has its slab reach (6 + 80) / 2 = 43 that way, to
/// x = -23 where the plane is 9.25 up, and the full reach the other way. A round of 81 has
/// its contact line past the crossing and nothing to carry on.
///
/// Cut off instead by a plane that rises 2 for 1 (z = 2 x - 10, from x = 10 on), 63.4
/// degrees from square to the edge, past the 60 the kernel takes, the edge carries nothing.
#[test]
fn a_round_is_carried_on_between_a_flat_end_and_a_sloped_one() {
    all_fixes();
    let b = l_cut_by_a_slope(30.0, [-1.0, 14.75], [41.0, 25.25]);
    let inner = nearest_edge(&b, [20.0, 20.0, 10.0]);
    let found = solidcore_ops::carried_faces(&b, inner, 6.0).unwrap();
    assert_eq!(found.len(), 1);
    let c = found[0];
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let (along, across) = (v(c.along), v(c.across));
    assert!((along.cross(across) - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-9);
    let corners = c.outline.map(|[a, x]| v(c.origin) + along * a + across * x);
    let has = |x: f64, z: f64| {
        corners
            .iter()
            .any(|p| (*p - Vec3::new(x, 20.0, z)).length() < 1e-6)
    };
    let far = 20.0 + c.reach;
    assert!(
        has(-23.0, 0.0) && has(-23.0, 9.25) && has(far, 0.0) && has(far, 15.0 + far / 4.0),
        "{corners:?}"
    );
    assert_eq!(c.depth, [-c.reach, 0.0]);
    // past the edge's line, 5 out on the other face's side, between the same two ends
    let past = c
        .past_edge(5.0)
        .unwrap()
        .map(|[a, x]| v(c.origin) + along * a + across * x);
    let x = 20.0 + 5.0 * c.other_side * across.dot(Vec3::new(1.0, 0.0, 0.0));
    for (px, pz) in [(20.0, 0.0), (20.0, 20.0), (x, 0.0), (x, 15.0 + x / 4.0)] {
        assert!(
            past.iter()
                .any(|p| (*p - Vec3::new(px, 20.0, pz)).length() < 1e-6),
            "({px}, {pz}) in {past:?}"
        );
    }
    assert!(matches!(c.past_edge(f64::NAN), Err(Error::Argument)));
    assert_eq!(
        solidcore_ops::carried_faces(&b, inner, 79.0).unwrap().len(),
        1
    );
    assert!(solidcore_ops::carried_faces(&b, inner, 81.0)
        .unwrap()
        .is_empty());
    let steep = l_cut_by_a_slope(70.0, [10.0, 10.0], [41.0, 72.0]);
    let inner = nearest_edge(&steep, [20.0, 20.0, 10.0]);
    assert!(solidcore_ops::carried_faces(&steep, inner, 6.0)
        .unwrap()
        .is_empty());
}

/// A block 60 x 25 x 40 at (-30, 0, 0) less a groove of radius 10 about z through the origin,
/// its top arc and both upright edges chamfered 0.5 (SolidCraft #12316). The top front edges
/// either side of the groove lie on one line, y = 0, z = 40.
fn chamfered_groove() -> Body {
    let b = make_box([-30.0, 0.0, 0.0], [60.0, 25.0, 40.0]).unwrap();
    let c = make_cylinder([0.0, 0.0, -1.0], 10.0, 42.0).unwrap();
    let b = solidcore_ops::boolean::boolean(b, c, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let groove: Vec<usize> = [[0.0, 10.0, 40.0], [-10.0, 0.0, 20.0], [10.0, 0.0, 20.0]]
        .iter()
        .map(|&p| edge_at(&b, p))
        .collect();
    blend(&b, Blend::Chamfer, &groove, &[0.5], &[], Corners::Filled).unwrap();
    b
}

/// The groove's two top front edges chamfered 0.5 together (SolidCraft #12316): the kernel
/// refuses each End at the groove (its side edge is a 0.017 sliver where the groove's chamfers
/// meet), and both are carried on past it as one prism. Together they build what chamfering
/// them one after the other builds; main refused them, naming 0.0119.
#[test]
fn collinear_chamfers_either_side_of_a_groove_run_out_together() {
    all_fixes();
    let both = chamfered_groove();
    let edges = [
        edge_at(&both, [-20.0, 0.0, 40.0]),
        edge_at(&both, [20.0, 0.0, 40.0]),
    ];
    blend(&both, Blend::Chamfer, &edges, &[0.5], &[], Corners::Filled).unwrap();
    assert!(both.check(CheckLevel::All).unwrap().is_valid());
    let in_turn = chamfered_groove();
    for p in [[-20.0, 0.0, 40.0], [20.0, 0.0, 40.0]] {
        let e = edge_at(&in_turn, p);
        blend(&in_turn, Blend::Chamfer, &[e], &[0.5], &[], Corners::Filled).unwrap();
    }
    assert!(
        rel(volume(&both), volume(&in_turn)) < 1e-9,
        "{} vs {}",
        volume(&both),
        volume(&in_turn)
    );
}

/// The run-out plan of the groove's top front edges: one prism for the two at one size; none
/// for two sizes, or where the front face right of the groove's middle is tilted 30 degrees
/// about their line (the two prisms would cut into each other's band), though each alone has one.
#[test]
fn collinear_edges_share_a_run_out_only_as_one_prism() {
    use solidcore::blend::run_out::{plan, RunOutKind};
    all_fixes();
    let flat = chamfered_groove();
    let tan = det::tan(PI / 6.0);
    let wedge = extrude(
        &[
            Curve::Line {
                start: [0.0, 0.0, 40.0],
                end: [0.0, 41.0 * tan, -1.0],
            },
            Curve::Line {
                start: [0.0, 41.0 * tan, -1.0],
                end: [0.0, -1.0, -1.0],
            },
            Curve::Line {
                start: [0.0, -1.0, -1.0],
                end: [0.0, -1.0, 40.0],
            },
            Curve::Line {
                start: [0.0, -1.0, 40.0],
                end: [0.0, 0.0, 40.0],
            },
        ],
        [1.0, 0.0, 0.0],
        31.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let tilted = solidcore_ops::boolean::boolean(
        chamfered_groove(),
        wedge,
        solidcore_ops::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let planned = |b: &Body, at: &[[f64; 3]], each: &[f64]| {
        let picked: Vec<usize> = at.iter().map(|&p| edge_at(b, p)).collect();
        let (k, mut brep) = kernel_copy(b);
        let edges: Vec<EdgeId> = picked.iter().map(|&i| brep.edge_list()[i]).collect();
        plan(&k, &mut brep, &edges, RunOutKind::Chamfer, each)
            .unwrap()
            .map(|p| p.len())
    };
    let (l, r) = ([-20.0, 0.0, 40.0], [20.0, 0.0, 40.0]);
    assert_eq!(planned(&flat, &[l, r], &[0.5, 0.5]), Some(2));
    assert_eq!(planned(&flat, &[l, r], &[0.5, 0.4]), None);
    assert_eq!(planned(&flat, &[r], &[0.4]), Some(1));
    assert_eq!(planned(&tilted, &[l], &[0.5]), Some(1));
    assert_eq!(planned(&tilted, &[r], &[0.5]), Some(1));
    assert_eq!(planned(&tilted, &[l, r], &[0.5, 0.5]), None);
}

/// The kernel rig's fix set (SolidCraft's preset, `solidcraft_fixes.rs`), as the rig runs its
/// entries.
fn rig_fixes() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
}

/// The ledge of the kernel case `10876-fillet-ledge-convex-and-concave-edges-at-bore-r0-5`:
/// its operand body `b255`.
fn ledge() -> Body {
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/",
        "10876-fillet-ledge-convex-and-concave-edges-at-bore-r0-5.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b255"].clone()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// The ledge's concave edge rounded first (r 0.5, alone: it ends flush on the bore's flat
/// wall x = 12), then its convex edge's remainder with the concave round's end rib on that
/// wall rounded as one chain. At the rib's top, (12, 30, 33.5), the rib runs on tangentially
/// (straight up) into the sharp edge between the wall and the arch's front face y = 30, which
/// is not picked: the concave round runs on smoothly into that face there, so the convex ball
/// rolls onto it and, touching the wall and that face, rounds that edge. The chain cannot end
/// there, and the refusal says so ([`Error::ContinuesInto`]: the rib, and the edge it runs on
/// into), not the step that failed past it.
///
/// Before, `Error::BlendFailed` with status 1001 and the trim's "the faces the rails enclose
/// reach past the rails": the trim of a corner the old Join placed at the rib's foot, the same
/// corner whose face comes to a point, by the first blend's search wherever it found its rail
/// on the smooth edge. With that Join built on the rounds' one ball, the step that fails is the
/// rollover's, a bare step failure (class `Failed`, "Unable to Process Rollover"); neither
/// names the rib's top, where the chain cannot end.
#[test]
fn a_ledge_rounded_concave_first_refuses_its_convex_chain_with_its_reason() {
    rig_fixes();
    let b = ledge();
    let concave = nearest_edge(&b, [15.0, 30.0, 33.0]);
    blend(&b, Blend::Round, &[concave], &[0.5], &[], Corners::Filled).unwrap();
    let h = 0.5 * std::f64::consts::FRAC_1_SQRT_2;
    let chain = [
        nearest_edge(&b, [12.0, 29.5 + h, 33.5 - h]),
        nearest_edge(&b, [12.0, 25.0, 33.0]),
    ];
    assert_ne!(chain[0], chain[1]);
    // the sharp edge up the arch's corner, from the rib's top to the arch's top
    let up_the_corner = nearest_edge(&b, [12.0, 30.0, 39.25]);
    let got = blend(&b, Blend::Round, &chain, &[0.5], &[], Corners::Filled);
    match got {
        Err(Error::ContinuesInto {
            edge,
            continues_into,
        }) => {
            assert_eq!(edge, chain[0]);
            assert_eq!(continues_into, up_the_corner);
        }
        other => panic!("not refused where the chain runs on into the corner's edge: {other:?}"),
    }
}

/// `int_a^b sqrt(r^2 - x^2) dx`, in closed form.
fn disc_strip(a: f64, b: f64, r: f64) -> f64 {
    let f = |x: f64| 0.5 * x * (r * r - x * x).sqrt() + 0.5 * r * r * det::asin(x / r);
    f(b) - f(a)
}

/// The ledge's operand volume, the kernel case's closed form (its `method`):
///
/// ```text
/// 15 (1728 + 162 pi) - 6 (15 * 48 + I(-7.5, 7.5; 18)) - 432 pi - 216 pi + 36 * 27 * 18
///   - 18 * 6 * 18 + 36 * 18 * 12 + 2916 pi - 18 (288 + 144 pi) - 3 * 72 pi - 6 * 2 I(9, 12; 12)
/// ```
///
/// with `I(a, b; R) = int_a^b sqrt(R^2 - x^2) dx`: 43913.957931372.
fn ledge_operand_volume() -> f64 {
    15.0 * (1728.0 + 162.0 * PI)
        - 6.0 * (15.0 * 48.0 + disc_strip(-7.5, 7.5, 18.0))
        - 432.0 * PI
        - 216.0 * PI
        + 36.0 * 27.0 * 18.0
        - 18.0 * 6.0 * 18.0
        + 36.0 * 18.0 * 12.0
        + 2916.0 * PI
        - 18.0 * (288.0 + 144.0 * PI)
        - 3.0 * 72.0 * PI
        - 6.0 * 2.0 * disc_strip(9.0, 12.0, 12.0)
}

/// The ledge corner (#10876) rounded r 0.5 at both edges as the blend corner's Roll-over, its
/// volume's change from the operand's. In the local frame u = x - 12, v = y - 30, w = z - 33
/// (the ledge top w = 0 for v < 0, the arch's front v = 0, the bore's flat wall u = 0 above
/// w = 0 and its round bottom, the circle of radius `RB` = 12 about u = -12, w = 0, below):
/// - the convex round (E1, between the ledge top and the bore's bottom, from y = 21 to 30)
///   takes its section `A1` over its length 9. Its axis A1 is at u = `ua` = sqrt(156) - 12,
///   w = -r (the ball touching the top and outside the bore: `(RB + ua)^2 + r^2 = (RB + r)^2`);
///   its section is the curvilinear triangle bounded by the top from (ua, 0) to the corner,
///   the bore's circle from the corner to its tangent point T with the round, and the round's
///   arc back: by Green's theorem `A1 = 1/2 (RB^2 (phi_t - sin phi_t) + loop_round)`, below;
/// - the concave round (E2, between the top and the arch's front, from x = 12 to 18) adds its
///   section `(1 - pi/4) r^2` over its remainder from u = ua (the convex round's rail on the
///   top) to 6;
/// - the torus about A1 (major radius 2 r, minor r) adds the material past that strip, as on
///   the planar twin ([`roll_over_material`]): `I = int_r^(2r) rho (r - sqrt(r^2 - (2r -
///   rho)^2)) theta_max(rho) d rho`, the meridian section of height `r - sqrt(..)` at distance
///   `rho` from A1 swept over the directions `theta` (from +w towards -u) the cliff keeps. The
///   cliff is the flat wall where its direction meets it above w = 0 (`rho sin theta = ua`,
///   for `rho` past W's distance `rho_w = sqrt(ua^2 + r^2)` from A1) and the bore's circle
///   below (`(RB + ua) sin theta + r cos theta = ((RB + r)^2 - RB^2 + rho^2) / (2 rho)`, for
///   `rho` up to `rho_w`); with `rho = 2r - r cos phi` the integrand is analytic on each side
///   of `phi_w`, and each side is integrated by two Gauss-Legendre rules (20 points on 8
///   panels, 30 on 16) that agree to 1e-14 relative (asserted): the reference is their mean.
fn ledge_rolled_change(r: f64) -> f64 {
    let rb = 12.0;
    let ua = ((rb + r) * (rb + r) - r * r).sqrt() - rb;
    // A1: the loop top (ua, 0) -> corner (0, 0) -> T along the bore's circle -> back along
    // the round's arc, counter-clockwise; 1/2 the integral of u dw - w du
    let d = rb + r;
    let phi_t = det::asin(-r / d); // T's angle about the bore's axis, below w = 0
    let along_bore = rb * rb * (phi_t - det::sin(phi_t));
    // the round's arc about (ua, -r) from T's direction psi_t to the top's tangent point at
    // pi/2: with u = ua + r cos psi, w = -r + r sin psi, u dw - w du = (ua r cos psi + r^2 -
    // r^2 sin psi) d psi, whose integral is ua r sin psi + r^2 psi + r^2 cos psi. T lies on the
    // line from the bore's axis to the round's centre, so its direction from the centre is
    // the opposite of (RB + ua, -r)
    let psi_t = det::atan2(r, -(ua + rb));
    let arc = |psi: f64| ua * r * det::sin(psi) + r * r * psi + r * r * det::cos(psi);
    let along_round = arc(PI / 2.0) - arc(psi_t);
    let a1 = 0.5 * (along_bore + along_round);
    let strip = (1.0 - PI / 4.0) * r * r;
    // the torus's material past the concave strip
    let big_r = 2.0 * r;
    let rho_w = (ua * ua + r * r).sqrt();
    let beta = det::atan2(r, rb + ua);
    let theta_max = |rho: f64| {
        if rho >= rho_w {
            det::asin((ua / rho).min(1.0))
        } else {
            let s = (d * d - rb * rb + rho * rho) / (2.0 * rho * d);
            det::asin(s.min(1.0)) - beta
        }
    };
    let f = |phi: f64| {
        let rho = big_r - r * det::cos(phi);
        rho * r * r * (1.0 - det::sin(phi)) * det::sin(phi) * theta_max(rho)
    };
    let phi_w = det::acos((big_r - rho_w) / r);
    let both = |a: f64, b: f64| {
        let x = gauss(&f, a, b, 20, 8);
        let y = gauss(&f, a, b, 30, 16);
        assert!((x - y).abs() <= 1e-14 * x.abs(), "{x} {y}");
        0.5 * (x + y)
    };
    let material = both(0.0, phi_w) + both(phi_w, PI / 2.0);
    -9.0 * a1 + (6.0 - ua) * strip + material
}

/// The kernel case `10876-fillet-ledge-convex-and-concave-edges-at-bore-r0-5` (#10876): the
/// ledge's convex edge (top and bore bottom) and concave edge (top and arch front) rounded r
/// 0.5 together, at the corner beside the bore's tangent seam. It builds as the blend corner's
/// Roll-over: the concave round's End at the cliff spans the bore's round bottom and its flat
/// wall across their tangent seam, its rib in two pieces through the seam's line. The result
/// is valid at Level 2, one closed manifold solid facing out, and its volume is the operand's
/// closed form plus [`ledge_rolled_change`] within 1e-11 relative (the End cut on the
/// cylinder continued instead of the wall would move it 7.2e-6, 1.6e-10 relative), which the
/// kernel's certified enclosure holds; the cap's two faces meet along the seam's line from W
/// to S, at its closed-form point, where the rib's two pieces meet.
///
/// The enclosures are asked 1e-3 wide, not the 1e-5 of the stair twin: two of the operand's
/// own edges, far from the corner (the radius-18 cylinder's at y = -16.36, z = 6, x from -7.5
/// to 7.5, and the radius-12 bore's at y = 27, z = 25.06, x from -9 to 9), leave gaps between
/// their faces whose strips settle the operand's enclosure at 7.4e-4 before any blend
/// (measured; the blend's two rib pieces add 8e-7). 1e-3 still decides the Roll-over (the
/// torus's material alone adds 0.032); the split at the seam is decided by the volume to
/// 1e-11 and the seam edge, not by the enclosure.
#[test]
fn the_ledge_corner_rolls_over_across_the_bores_tangent_seam() {
    rig_fixes();
    let b = ledge();
    let v0 = ledge_operand_volume();
    assert!(rel(b.volume(1e-12).unwrap(), v0) < 1e-11, "{v0}");
    enclosure_holds(&b, v0, 1e-3);
    let e1 = nearest_edge(&b, [12.0, 25.5, 33.0]);
    let e2 = nearest_edge(&b, [15.0, 30.0, 33.0]);
    blend(
        &b,
        Blend::Round,
        &[e1, e2],
        &[0.5, 0.5],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(b.is_manifold_solid().unwrap());
    b.check_solid().unwrap();
    // the app's record holds it (each pcurve runs over its edge's interval), as built and
    // after a round trip through a .smb file (the case's render reads it back)
    b.to_record().unwrap();
    let back = Body::from_smb(b.to_smb(true).unwrap(), true).unwrap();
    back.to_record().unwrap();
    let want = v0 + ledge_rolled_change(0.5);
    // the volume and the seam, on the body as built and as read back from the .smb file
    for (which, body) in [("built", &b), ("reloaded", &back)] {
        let v = body.volume(1e-12).unwrap();
        assert!(rel(v, want) < 1e-11, "{which}: {v} {want}");
        enclosure_holds(body, want, 1e-3);
        // the cap's two faces meet along the seam's line from W to S, where the rib's two pieces
        // meet: S on that line (x = 12, z = 33) at the torus's height h = sqrt((rho - r)(3r - rho))
        // over its centre plane y = 30 - r, rho = sqrt(ua^2 + r^2) W's distance from A1
        let r: f64 = 0.5;
        let ua = ((12.0 + r) * (12.0 + r) - r * r).sqrt() - 12.0;
        let rho = (ua * ua + r * r).sqrt();
        let h = ((rho - r) * (3.0 * r - rho)).sqrt();
        let (w, s) = ([12.0, 30.0, 33.0], [12.0, 30.0 - r + h, 33.0]);
        let (_, brep) = kernel_copy(body);
        let near = |p: Vec3, q: [f64; 3]| (p - Vec3::new(q[0], q[1], q[2])).length() <= 1e-9;
        let ends = |e: EdgeId| {
            let v0 = edge::start_vertex(&brep, e).unwrap().unwrap();
            let v1 = edge::end_vertex(&brep, e).unwrap().unwrap();
            (
                brep.vertex(v0).unwrap().point,
                brep.vertex(v1).unwrap().point,
            )
        };
        let seam: Vec<EdgeId> = brep
            .edges()
            .ids()
            .filter(|&e| {
                let (p, q) = ends(e);
                (near(p, w) && near(q, s)) || (near(p, s) && near(q, w))
            })
            .collect();
        assert_eq!(seam.len(), 1, "{which}: the cap's seam edge from W to S");
        let faces = edge::faces(&brep, seam[0], None).unwrap();
        assert!(
            faces.len() == 2 && faces[0] != faces[1],
            "{which}: {faces:?}"
        );
        let at_s = brep
            .edges()
            .ids()
            .filter(|&e| {
                let (p, q) = ends(e);
                near(p, s) || near(q, s)
            })
            .count();
        assert_eq!(
            at_s, 3,
            "{which}: S, the seam edge and the rib's two pieces"
        );
    }
}

/// #18671: the ledge's operand asked 2.5e-4 wide, below the 7.4e-4 its strips settle at
/// ([`the_ledge_corner_rolls_over_across_the_bores_tangent_seam`]), ends at its floor: the
/// enclosure's least width (the strips' least widths however they are cut) is past 2.5e-4, so no
/// refinement reaches it, and the enclosure is within 2.5e-4 of that least width, so no refinement
/// narrows it by more than the width asked. It still holds the operand's closed-form volume, and it
/// takes well under a quarter of the cell budget: before, it spent all of [`CELL_BUDGET`] (131,375
/// cells, 129,094 of them strip cells) for 7.43e-4. A looser ask on the other side of the least
/// width is still reached, and its answer bounds how much wider the Floor answer can be.
#[test]
fn the_ledge_operand_asked_below_its_strips_ends_at_its_floor() {
    use solidcore::mass::enclosure::{enclose_volume, EnclosureStop, CELL_BUDGET};
    rig_fixes();
    let b = ledge();
    let v0 = ledge_operand_volume();
    let (k, mut brep) = kernel_copy(&b);
    let e = enclose_volume(&k, &mut brep, 2.5e-4).unwrap();
    assert_eq!(e.stop, EnclosureStop::Floor, "{e:?}");
    assert!(e.least > 2.5e-4, "{e:?}");
    assert!(
        e.least <= e.width() && e.width() - e.least <= 2.5e-4,
        "{e:?}"
    );
    // and no wider than the 1e-3 the ledge's own test asks and reaches
    assert!(e.width() <= 1e-3, "{e:?}");
    assert!(e.lo <= v0 && v0 <= e.hi, "{e:?} {v0}");
    assert!(e.counts.cells < CELL_BUDGET / 4, "{e:?}");

    // #21588 review: asked just below the Floor answer (7.456e-4, against 7.4638e-4 at least
    // 5.09e-4), past that least width, refinement goes on and reaches it (in 23,191 cells), so
    // the looser ask is answered narrower. That is the contract ([`enclose_volume`]): a rule that
    // kept the answers monotone would have to end this reachable ask unreached as well, or refine
    // 2.5e-4 on to the whole budget. The last two asserts hold by construction whatever the cells
    // become: the looser answer, as every answer, is at least the Floor answer's least width wide,
    // so the Floor answer is at most the width it asked wider. The Floor stop above and the reach
    // here depend on the measured numbers (the Floor answer is 2.37e-4 off its least width against
    // the 2.5e-4 asked, and the strips settle at 7.43e-4 given the whole budget).
    let a = e.width() * (1.0 - 1e-3);
    assert!(e.least <= a && a < e.width(), "{e:?}");
    let (k, mut brep) = kernel_copy(&b);
    let loose = enclose_volume(&k, &mut brep, a).unwrap();
    assert_eq!(loose.stop, EnclosureStop::Reached, "{loose:?}");
    assert!(loose.width() <= a, "{loose:?}");
    assert!(loose.lo <= v0 && v0 <= loose.hi, "{loose:?} {v0}");
    assert!(loose.width() >= e.least, "{loose:?} {e:?}");
    assert!(e.width() - loose.width() <= 2.5e-4, "{loose:?} {e:?}");
}

/// The ledge's planar twin (#10876): the slab [0, 10] x [-10, 10] x [-10, 0] with the riser
/// [0, 10] x [0, 10] x [0, 10] on it. Their walls x = 0 are one face, so three edges meet at
/// V = 0: E1 (the top z = 0 and the wall, convex), E2 (the top and the riser's front y = 0,
/// concave) and the wall's edge with the riser's front (convex).
fn stair_twin() -> Body {
    let slab = make_box([0.0, -10.0, -10.0], [10.0, 20.0, 10.0]).unwrap();
    let riser = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    solidcore_ops::boolean::boolean(slab, riser, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// The `n` Gauss-Legendre nodes and weights on [-1, 1]: each node the root of the Legendre
/// polynomial `P_n` from its Chebyshev estimate by Newton's method (the three-term recurrence
/// for `P_n` and its derivative), to machine precision.
fn gauss_legendre(n: usize) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for i in 1..=n {
        let mut x = det::cos(PI * (i as f64 - 0.25) / (n as f64 + 0.5));
        let mut dp = 1.0;
        for _ in 0..100 {
            let (mut p0, mut p1) = (1.0, x);
            for j in 2..=n {
                let p2 = ((2 * j - 1) as f64 * x * p1 - (j - 1) as f64 * p0) / j as f64;
                p0 = p1;
                p1 = p2;
            }
            dp = n as f64 * (x * p1 - p0) / (x * x - 1.0);
            let step = p1 / dp;
            x -= step;
            if step.abs() < 1e-16 {
                break;
            }
        }
        out.push((x, 2.0 / ((1.0 - x * x) * dp * dp)));
    }
    out
}

/// `f` integrated over `[a, b]` by the `n`-point Gauss-Legendre rule on `panels` equal panels.
fn gauss(f: &dyn Fn(f64) -> f64, a: f64, b: f64, n: usize, panels: usize) -> f64 {
    let rule = gauss_legendre(n);
    let h = (b - a) / panels as f64;
    let mut sum = 0.0;
    for k in 0..panels {
        let (lo, hi) = (a + h * k as f64, a + h * (k + 1) as f64);
        for &(x, w) in &rule {
            sum += w * 0.5 * (hi - lo) * f(0.5 * (lo + hi) + 0.5 * (hi - lo) * x);
        }
    }
    sum
}

/// The material the blend corner's Roll-over adds on the stair twin (E1 rounded `r1`, E2
/// `r2`), past E2's fillet strip: about E1's axis A1 (x = r1, z = -r1, along y), the concave
/// ball's region for each direction `theta` from +z towards -x over the quarter turn the round
/// spans, in the meridian (distance `rho` from A1, height along y) the fillet section between
/// the round (`rho = r1`), the riser's front (y = 0) and the ball (centre `rho = R = r1 + r2`,
/// y = -r2): of height `r2 - sqrt(r2^2 - (R - rho)^2)` at `rho`. The cliff x = 0 keeps
/// `rho sin(theta) <= r1`, so `theta` up to `asin(r1 / rho)`:
/// `I = int_r1^R rho (r2 - sqrt(r2^2 - (R - rho)^2)) asin(r1 / rho) d rho`, and with
/// `rho = R - r2 cos(phi)` (analytic in `phi` over `[0, pi/2]`)
/// `I = int_0^(pi/2) rho r2^2 (1 - sin phi) sin phi asin(r1 / rho) d phi`. Integrated by two
/// Gauss-Legendre rules (20 points on 8 panels, 30 points on 16) that agree to 1e-14
/// relative (asserted; measured 9e-16, the rounding of summing their 160 and 480 terms), a
/// thousand times under the volume tests' 1e-11: the reference is their mean.
fn roll_over_material(r1: f64, r2: f64) -> f64 {
    let big_r = r1 + r2;
    let f = |phi: f64| {
        let rho = big_r - r2 * det::cos(phi);
        rho * r2 * r2 * (1.0 - det::sin(phi)) * det::sin(phi) * det::asin((r1 / rho).min(1.0))
    };
    let a = gauss(&f, 0.0, PI / 2.0, 20, 8);
    let b = gauss(&f, 0.0, PI / 2.0, 30, 16);
    assert!((a - b).abs() <= 1e-14 * a.abs(), "{a} {b}");
    0.5 * (a + b)
}

/// The stair twin's volume once E1 is rounded `r1` and E2 `r2` as the blend corner's
/// Roll-over: 3000, less E1's strip `(1 - pi/4) r1^2` over its length 10, plus E2's fillet
/// strip `(1 - pi/4) r2^2` over its remainder from x = r1 to 10, plus the material the trimmed
/// torus adds ([`roll_over_material`]). At r1 = r2 = 1: 3000.047071660769.
fn rolled_volume(r1: f64, r2: f64) -> f64 {
    let strip = 1.0 - PI / 4.0;
    3000.0 - 10.0 * strip * r1 * r1 + (10.0 - r1) * strip * r2 * r2 + roll_over_material(r1, r2)
}

/// The kernel's certified enclosure of `b`'s volume holds `want`, and is narrower than
/// `width` (so that it decides `want` against a nearby value). The enclosure is asked for
/// `width` itself: refinement stops as soon as it is that narrow, and a tighter ask only
/// refines further, past what is asserted (on the ledge, into strips that settle at 7.4e-4
/// and spend the cell budget).
fn enclosure_holds(b: &Body, want: f64, width: f64) {
    let (k, mut brep) = kernel_copy(b);
    let e = solidcore::mass::enclosure::enclose_volume(&k, &mut brep, width).unwrap();
    assert!(e.lo <= want && want <= e.hi, "{} {want} {}", e.lo, e.hi);
    assert!(e.hi - e.lo <= width, "{} {}", e.lo, e.hi);
}

/// The torus face's edges of `brep` are exactly `ends`, each the two points its edge runs
/// between (either way round, each within 1e-9) and the kind of the face beside it.
fn torus_edges_are(brep: &solidcore::Brep, torus: FaceId, ends: &[([f64; 3], [f64; 3], &str)]) {
    let edges = solidcore::topology::face::p4::edges(brep, torus, None, false, None).unwrap();
    assert_eq!(edges.len(), ends.len(), "the torus face's edges");
    let near = |p: Vec3, q: [f64; 3]| (p - Vec3::new(q[0], q[1], q[2])).length() <= 1e-9;
    for &(a, b, kind) in ends {
        let found = edges.iter().any(|&e| {
            let v0 = edge::start_vertex(brep, e).unwrap().unwrap();
            let v1 = edge::end_vertex(brep, e).unwrap().unwrap();
            let (p, q) = (
                brep.vertex(v0).unwrap().point,
                brep.vertex(v1).unwrap().point,
            );
            let faces = edge::faces(brep, e, None).unwrap();
            let other = *faces.iter().find(|&&f| f != torus).unwrap();
            let beside = surface_kind_name(brep.face(other).unwrap().surface.as_ref().unwrap());
            ((near(p, a) && near(q, b)) || (near(p, b) && near(q, a))) && beside == kind
        });
        assert!(found, "no torus edge {a:?} - {b:?} beside a {kind}");
    }
}

/// The twin's convex edge E1 rounded at r = 1 alone (it ends on the riser's front continued,
/// its end cap a spandrel on that plane), then the concave chain it leaves, E2's remainder and
/// E1's end arc on the riser's front, rounded at r = 1 on its own: the blend corner's
/// Roll-over's second pass, asked as a feature of its own.
fn stair_twin_rolled() -> Body {
    rig_fixes();
    let b = stair_twin();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    blend(&b, Blend::Round, &[e1], &[1.0], &[], Corners::Filled).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let chain = [
        nearest_edge(&b, [5.0, 0.0, 0.0]),
        nearest_edge(&b, [1.0 - s, 0.0, -1.0 + s]),
    ];
    assert_ne!(chain[0], chain[1]);
    blend(&b, Blend::Round, &chain, &[1.0], &[], Corners::Filled).unwrap();
    b
}

/// The twin's torus face, with its torus's centre, axis and radii: the one face on a torus
/// (an exact torus, or a surface of revolution of a circular arc, read off its arc; the test
/// below proves the face on that torus through its normals); its other faces planes and
/// cylinders.
fn rolled_torus(brep: &solidcore::Brep) -> (FaceId, (Vec3, Vec3, f64, f64)) {
    let mut tori = Vec::new();
    for &f in brep.face_list() {
        let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
        if let Some(t) =
            solidcore::surface::procedural_blend::exact::revolved_circle_torus(surface).unwrap()
        {
            tori.push((f, t));
            continue;
        }
        match surface.kind() {
            SurfaceKind::Torus(t) => {
                let place = t.base().position();
                tori.push((
                    f,
                    (
                        place.origin(),
                        place.z_axis(),
                        t.major_radius(),
                        t.minor_radius(),
                    ),
                ));
            }
            SurfaceKind::Plane(_) => {}
            SurfaceKind::Cone(c) => assert!(c.is_cylinder(), "a face on a cone"),
            _ => panic!("a face on no exact surface: {}", surface_kind_name(surface)),
        }
    }
    assert_eq!(tori.len(), 1, "one torus face");
    tori[0]
}

/// The exact unit normal out of the rolled twin at `p` on its torus (towards the concave
/// ball's centre, which lies on the circle of radius 2 about E1's axis x = 1, z = -1, in the
/// plane y = -1), with `p`'s distance `rho` from that axis.
fn torus_normal(p: Vec3) -> (Vec3, f64) {
    let (dx, dz) = (p.x - 1.0, p.z + 1.0);
    let rho = (dx * dx + dz * dz).sqrt();
    let centre = Vec3::new(1.0 + 2.0 * dx / rho, -1.0, -1.0 + 2.0 * dz / rho);
    ((centre - p).unitize().unwrap(), rho)
}

#[test]
fn a_stair_rounded_convex_first_rolls_its_concave_chain_over_the_round() {
    let b = stair_twin_rolled();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let v = b.volume(1e-12).unwrap();
    let want = rolled_volume(1.0, 1.0);
    assert!(rel(v, want) < 1e-11, "{v}");
    enclosure_holds(&b, want, 1e-5);
    let (k, mut brep) = kernel_copy(&b);
    let (torus, (o, z, major, minor)) = rolled_torus(&brep);
    assert!(
        (major - 2.0).abs() < 1e-12 && (minor - 1.0).abs() < 1e-12,
        "{major} {minor}"
    );
    assert!(
        (o.x - 1.0).abs() < 1e-12 && (o.z + 1.0).abs() < 1e-12,
        "{o:?}"
    );
    assert!(z.x.abs() < 1e-12 && z.z.abs() < 1e-12, "{z:?}");
    // its four edges: the crease with the wall x = 0, from where the rail leaves the riser's
    // front (rho = 2: z = sqrt 3 - 1) to the tangent point on the round (rho = 1, in the balls'
    // centres' plane y = -1); the rail on the riser's front, the circle rho = 2 at y = 0 from
    // there to E2's fillet (1, 0, 1); the seam with E2's fillet in the plane x = 1; and the
    // seam with E1's round in the balls' centres' plane y = -1
    let lift = 3f64.sqrt() - 1.0;
    torus_edges_are(
        &brep,
        torus,
        &[
            ([0.0, 0.0, lift], [0.0, -1.0, -1.0], "plane"),
            ([0.0, 0.0, lift], [1.0, 0.0, 1.0], "plane"),
            ([1.0, -1.0, 0.0], [1.0, 0.0, 1.0], "cone"),
            ([0.0, -1.0, -1.0], [1.0, -1.0, 0.0], "cone"),
        ],
    );
    for e in solidcore::topology::face::p4::edges(&brep, torus, None, false, None).unwrap() {
        let faces = edge::faces(&brep, e, None).unwrap();
        let other = *faces.iter().find(|&&f| f != torus).unwrap();
        let wall = match brep.face(other).unwrap().surface.as_ref().unwrap().kind() {
            SurfaceKind::Plane(p) => p.is_planar().1.x.abs() > 1.0 - 1e-12,
            _ => false,
        };
        let ivl = brep.edge(e).unwrap().interval;
        for i in 1..8 {
            let s = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 8.0;
            let frame = |f: FaceId, brep: &mut solidcore::Brep| {
                let eu = edge::edgeuse_of_face(brep, e, Some(f)).unwrap().unwrap();
                let fu = solidcore::topology::face::p2::outer_faceuse(brep, f)
                    .unwrap()
                    .unwrap();
                let frame =
                    solidcore::query::api_queries::edgeuse_face_frame(&k, brep, eu, s, fu).unwrap();
                let at = brep
                    .face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .unwrap()
                    .evaluate_point(&k, frame.uv)
                    .unwrap();
                (frame.normal, at)
            };
            // the exact normal where the torus face's normal is taken: its surface's point at
            // the edge use's (u, v)
            let (on_torus, p) = frame(torus, &mut brep);
            let (exact, rho) = torus_normal(p);
            assert!(
                (on_torus.value - exact).length() <= 1e-9 + on_torus.bound,
                "{p:?} {:?} {exact:?} {} wall {wall}",
                on_torus.value,
                on_torus.bound
            );
            if wall {
                let cos_p = 2.0 - rho;
                let cos_a = on_torus.value.x.abs();
                assert!((cos_a - cos_p / (2.0 - cos_p)).abs() <= 1e-9, "{p:?}");
            } else {
                let (beside, q) = frame(other, &mut brep);
                // the face beside meets the torus where the edge lies: the same exact normal,
                // to the edge's own gap between its two faces' points
                let gap = (q - p).length();
                assert!(
                    (beside.value - exact).length() <= 1e-9 + beside.bound + gap,
                    "{p:?}"
                );
            }
        }
    }
}

/// A nearby corner that is not the Roll-over still refuses as before: the riser runs on past
/// the wall over the void (the riser [-5, 10] x [0, 10] x [0, 10] on the slab), so that at V
/// the edge beyond the seam is the riser's front on its underside (no cliff rim) and the slab's
/// wall meets the riser's underside at a concave edge (no tangent seam). The vertex has four
/// edges, a convex and a concave round meeting there, and is refused as before.
#[test]
fn a_stair_whose_riser_overhangs_the_wall_still_refuses_its_corner() {
    rig_fixes();
    let slab = make_box([0.0, -10.0, -10.0], [10.0, 20.0, 10.0]).unwrap();
    let riser = make_box([-5.0, 0.0, 0.0], [15.0, 10.0, 10.0]).unwrap();
    let b = solidcore_ops::boolean::boolean(slab, riser, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    let e2 = nearest_edge(&b, [5.0, 0.0, 0.0]);
    let got = blend(&b, Blend::Round, &[e1, e2], &[1.0], &[], Corners::Filled);
    assert!(
        matches!(&got, Err(Error::Unsupported(r)) if r.contains("vertex of four edges")),
        "{:?}",
        got.err()
    );
}

/// The stair twin with its wall split along z = 0 under the riser (the wall imprinted with the
/// box [-5, 0] x [0, 10] x [0, 10]): four edges meet at V = 0, as at the ledge's corner (#10876):
/// E1 (the top and the slab's wall, convex), E2 (the top and the riser's front, concave), the
/// tangent seam between the two walls, and the riser's wall's edge with its front (the cliff's
/// rim, sharp and convex).
fn stair_twin_of_four_edges() -> Body {
    let tool = make_box([-5.0, 0.0, 0.0], [5.0, 10.0, 10.0]).unwrap();
    let (b, changed) = solidcore_ops::boolean::imprint(stair_twin(), tool).unwrap();
    assert!(changed);
    let (record, _) = b.to_record().unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// The four-edge twin's E1 rounded at 1 and E2 at 0.4 in one call: the corners step refuses
/// V as a convex and a concave round meeting at four edges, notes it as the blend corner's
/// Roll-over, and builds it in two passes (E1 first, then E2's remainder with E1's end arc on
/// the riser's front as one concave chain). At r2 = 0.4 the torus's rail on the riser's front
/// (rho = R = 1.4 about E1's axis) leaves it across the slab's wall below V (at
/// z = sqrt(R^2 - 1) - 1 < 0), so the End lies on one cliff face. The result is valid
/// (level 2), its volume is the closed form's (the certified enclosure holds it), its one
/// torus has radii 1.4 and 0.4 about E1's axis, and its four edges are the crease with the
/// wall, the rail on the riser's front and the seams with the two rounds.
#[test]
fn a_ledge_twin_of_four_edges_rolls_over_in_one_call() {
    rig_fixes();
    let (r1, r2) = (1.0, 0.4);
    let b = stair_twin_of_four_edges();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    let e2 = nearest_edge(&b, [5.0, 0.0, 0.0]);
    blend(&b, Blend::Round, &[e1, e2], &[r1, r2], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let want = rolled_volume(r1, r2);
    let v = b.volume(1e-12).unwrap();
    assert!(rel(v, want) < 1e-11, "{v} {want}");
    enclosure_holds(&b, want, 1e-5);
    let (_, brep) = kernel_copy(&b);
    let (torus, (o, z, major, minor)) = rolled_torus(&brep);
    assert!(
        (major - (r1 + r2)).abs() < 1e-12 && (minor - r2).abs() < 1e-12,
        "{major} {minor}"
    );
    assert!(
        (o.x - r1).abs() < 1e-12 && (o.y + r2).abs() < 1e-12 && (o.z + r1).abs() < 1e-12,
        "{o:?}"
    );
    assert!(z.x.abs() < 1e-12 && z.z.abs() < 1e-12, "{z:?}");
    let exit = ((r1 + r2) * (r1 + r2) - r1 * r1).sqrt() - r1;
    torus_edges_are(
        &brep,
        torus,
        &[
            ([0.0, 0.0, exit], [0.0, -r2, -r1], "plane"),
            ([0.0, 0.0, exit], [r1, 0.0, r2], "plane"),
            ([r1, -r2, 0.0], [r1, 0.0, r2], "cone"),
            ([0.0, -r2, -r1], [r1, -r2, 0.0], "cone"),
        ],
    );
}

/// The four-edge twin with its slab's bottom z = -10 split on its own plane along the diagonal
/// from (10, -10, -10) to (0, 10, -10).
fn stair_twin_of_four_edges_with_a_split_bottom() -> Body {
    use solidcore_ops::split::{split_faces, Tool};
    use solidcore_record::brep::Surface;
    let b = stair_twin_of_four_edges();
    let (record, order) = b.to_record().unwrap();
    let level = |surface: &Surface| match *surface {
        Surface::Plane {
            origin,
            u_axis: u,
            v_axis: v,
        } => (u[2] == 0.0 && v[2] == 0.0).then_some(origin[2]),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => (u_point[2] == origin[2] && v_point[2] == origin[2]).then_some(origin[2]),
        _ => None,
    };
    let bottoms: Vec<usize> = (0..record.faces.len())
        .filter(|&i| level(&record.faces[i].surface) == Some(-10.0))
        .collect();
    assert_eq!(bottoms.len(), 1, "the slab's bottom");
    let n = 5f64.sqrt();
    let diagonal = Tool {
        surface: Surface::Plane {
            origin: [10.0, -10.0, -10.0],
            u_axis: [-1.0 / n, 2.0 / n, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-5.0, 30.0], [-1.0, 1.0]],
    };
    let (split, _) = split_faces(&b, &order, &bottoms, &[diagonal])
        .unwrap()
        .unwrap();
    assert_eq!(split.counts().unwrap()[0], b.counts().unwrap()[0] + 1);
    let (record, _) = split.to_record().unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// [`a_ledge_twin_of_four_edges_rolls_over_in_one_call`] with, in the same call, the three
/// edges at the slab's far bottom corner C = (10, -10, -10) rounded r 1/2, where only a split of
/// the bottom on its own plane meets them. The blend takes that split out first (on a copy) and
/// C stays, a vertex of three picks, so every pick keeps its place and V is still classified
/// as the Roll-over's (#23831's review). Before, any split taken out kept the corners step from
/// noting the Roll-over, and the call was refused at V. C's rounds are clear of V's: the volume
/// is the twin's rolled closed form less C's corner, three edge strips (1 - pi/4) rho^2 over
/// their lengths past the corner's cube of side rho (20, 10 and 10, less rho each) and that
/// cube less the ball's eighth, rho^3 (1 - pi/6).
#[test]
fn a_ledge_twin_rolls_over_where_a_corner_of_three_picks_loses_its_split() {
    rig_fixes();
    let (r1, r2, rho) = (1.0, 0.4, 0.5);
    let b = stair_twin_of_four_edges_with_a_split_bottom();
    let picks = [
        nearest_edge(&b, [0.0, -5.0, 0.0]),
        nearest_edge(&b, [5.0, 0.0, 0.0]),
        nearest_edge(&b, [10.0, 0.0, -10.0]),
        nearest_edge(&b, [5.0, -10.0, -10.0]),
        nearest_edge(&b, [10.0, -10.0, -5.0]),
    ];
    blend(
        &b,
        Blend::Round,
        &picks,
        &[r1, r2, rho, rho, rho],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let corner = rho.powi(3) * (1.0 - PI / 6.0) + (1.0 - PI / 4.0) * rho * rho * (40.0 - 3.0 * rho);
    let want = rolled_volume(r1, r2) - corner;
    let v = b.volume(1e-12).unwrap();
    assert!(rel(v, want) < 1e-11, "{v} {want}");
}

/// The four-edge twin rounded at 1 and 1 in one call: the corner is the Roll-over's, but its
/// two passes do not build (the rail on the riser's front leaves it across the riser's wall,
/// above V, and the End's rib would span both cliff faces), so the call falls back to the
/// first call's refusal, the corner's four-edge reason, and leaves the body as it was.
#[test]
fn a_ledge_twin_whose_roll_over_does_not_build_keeps_its_refusal() {
    rig_fixes();
    let b = stair_twin_of_four_edges();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    let e2 = nearest_edge(&b, [5.0, 0.0, 0.0]);
    let got = blend(&b, Blend::Round, &[e1, e2], &[1.0], &[], Corners::Filled);
    assert!(
        matches!(&got, Err(Error::Unsupported(r)) if r.contains("vertex of four edges")),
        "{:?}",
        got.err()
    );
    assert!(rel(b.volume(1e-12).unwrap(), 3000.0) < 1e-12);
}

/// The four-edge twin's seam runs from its corner V = 0 to B = (0, 10, 0), where the imprint
/// split the wall's back edge x = 0, y = 10 in two. With E1, E2 and both halves of that back
/// edge picked, two picks meet at each end of the seam: at B only the seam meets them (a split
/// of the wall's plane x = 0), so B's splits come out; at V the cliff's rim, an edge of the
/// body, meets them too, so V keeps its splits. The seam is one of V's: it stays, and V stays
/// the corner of four edges the Roll-over reads, not one of three.
#[test]
fn a_seam_from_a_corner_that_keeps_its_splits_stays_where_the_other_end_s_come_out() {
    rig_fixes();
    let b = stair_twin_of_four_edges();
    let (mut k, brep) = kernel_copy(&b);
    let near = |k: &Kernel, brep: &solidcore::Brep, p: [f64; 3]| {
        let q = Vec3::new(p[0], p[1], p[2]);
        let d = |e: EdgeId| edge_closest_point(k, brep, e, q).unwrap().closest.distance;
        brep.edge_list()
            .iter()
            .map(|&e| (e, d(e)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
    };
    let seam = [0.0, 5.0, 0.0];
    assert!(near(&k, &brep, seam).1 <= 1e-9, "the twin has its seam");
    let picks: Vec<EdgeId> = [
        [0.0, -5.0, 0.0],
        [5.0, 0.0, 0.0],
        [0.0, 10.0, -5.0],
        [0.0, 10.0, 5.0],
    ]
    .iter()
    .map(|&p| near(&k, &brep, p).0)
    .collect();
    let distinct: std::collections::HashSet<EdgeId> = picks.iter().copied().collect();
    assert_eq!(distinct.len(), 4, "four picks: {picks:?}");
    let got = blend::without_splits_at_picks(&mut k, &brep, &picks, &[1.0; 4]).unwrap();
    // nothing taken out leaves the body as it is
    let out = got.map_or(brep, |(c, _, _)| c);
    let (_, d) = near(&k, &out, seam);
    assert!(
        d <= 1e-9,
        "the seam was taken out: the nearest edge is {d} away"
    );
}

/// #17617's plate and wall, turned so that the wall's profile lies in z = 0: the plate
/// [29.5, 138.5] x [-4, 0] x [-33, 117] and on its face y = -4 the wall, `profile` swept 5
/// along z.
fn plate_and_wall(profile: &[(f64, f64)]) -> Body {
    let plate = make_box([29.5, -4.0, -33.0], [109.0, 4.0, 150.0]).unwrap();
    let sides: Vec<_> = (0..profile.len())
        .map(|i| segment(profile[i], profile[(i + 1) % profile.len()]))
        .collect();
    let wall = swept(&sides, 5.0);
    solidcore_ops::boolean::boolean(plate, wall, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// A round of 2 on the concave edge E between the plate's face y = -4 and the wall's face
/// z = 5 (#17617). E runs from x = 129.5, where the wall's end is square, to V = (29.5, -4, 5),
/// the plate's end, where the wall's end face W slants out past the plate (the plane through
/// x = 29.5, y = -4 and x = 10, y = -40). At V four edges meet: E, the plate's corner edge
/// x = 29.5, y = -4 (convex) and W's two edges with the wall's face z = 5 (convex) and with the
/// plate's end x = 29.5. The rails end on the two convex edges, at (29.5, -4, 7) and at
/// (29.5 - 2 * 19.5 / 36, -6, 5), so the round ends on W's plane and W grows over the end's
/// cap (it held no cap on the plate's end plane, and the round was refused as no closed
/// solid). The round's cross-section is the square of side 2 less the ball's quarter disc,
/// its length 100 plus how far W slants back over that section. The wall's other edge with the
/// plate (its face z = 0) is the mirror image, its side edges the other way round V.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_round_ending_where_a_slanted_wall_overhangs_its_plate_ends_on_the_wall() {
    rig_fixes();
    // first, on both of the wall's sides, the same wall with its end square, overhanging the
    // plate's end by 19.5: the round ends on the plate's end plane (as before #17617)
    for z in [5.0, 0.0] {
        let b = plate_and_wall(&[(10.0, -4.0), (129.5, -4.0), (129.5, -40.0), (10.0, -40.0)]);
        let e = nearest_edge(&b, [80.0, -4.0, z]);
        blend(&b, Blend::Round, &[e], &[2.0], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "z = {z}");
        assert_eq!(b.counts().unwrap(), [13, 32, 21], "z = {z}");
        let v = b.volume(1e-12).unwrap();
        let want = 65400.0 + 119.5 * 36.0 * 5.0 + 100.0 * (4.0 - PI);
        assert!(rel(v, want) < 1e-11, "z = {z}: {v}");
    }
    let slant = 19.5 / 36.0;
    let before = 65400.0 + 0.5 * (100.0 + 119.5) * 36.0 * 5.0;
    // the wall's face z and the side of it the round lies on
    for (z, out) in [(5.0, 1.0), (0.0, -1.0)] {
        let b = plate_and_wall(&[(29.5, -4.0), (129.5, -4.0), (129.5, -40.0), (10.0, -40.0)]);
        assert_eq!(b.counts().unwrap(), [11, 25, 16]);
        assert!(rel(volume(&b), before) < 1e-12);
        let e = nearest_edge(&b, [80.0, -4.0, z]);
        blend(&b, Blend::Round, &[e], &[2.0], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "z = {z}");
        assert_eq!(b.counts().unwrap(), [12, 28, 18], "z = {z}");
        // the section's area 4 - pi, its first moment about the plate's face 20/3 - 2 pi
        let want = before + 100.0 * (4.0 - PI) + slant * (20.0 / 3.0 - 2.0 * PI);
        let v = b.volume(1e-12).unwrap();
        assert!(rel(v, want) < 1e-11, "z = {z}: {v} {want}");
        let (k, brep) = kernel_copy(&b);
        let near = |a: Vec3, p: [f64; 3]| (a - Vec3::new(p[0], p[1], p[2])).length() < 1e-9;
        let top = z + 2.0 * out;
        let (mut rounds, mut walls) = (0, 0);
        for &f in brep.face_list() {
            let bb = face_bounding_box(&k, &brep, f, true).unwrap();
            match brep.face(f).unwrap().surface.as_ref().unwrap().kind() {
                SurfaceKind::Cone(c) => {
                    assert!(c.is_cylinder(), "z = {z}: the round on a cone");
                    let lo = [29.5 - 2.0 * slant, -6.0, z.min(top)];
                    assert!(near(bb.min(), lo), "z = {z}: {bb:?}");
                    assert!(near(bb.max(), [129.5, -4.0, z.max(top)]), "z = {z}: {bb:?}");
                    rounds += 1;
                }
                SurfaceKind::Plane(_) => {
                    // W, out to the cap's far side
                    let (lo, hi) = ([10.0, -40.0, top.min(0.0)], [29.5, -4.0, top.max(5.0)]);
                    if near(bb.min(), lo) && near(bb.max(), hi) {
                        walls += 1;
                    }
                }
                _ => panic!(
                    "a face on {}",
                    surface_kind_name(brep.face(f).unwrap().surface.as_ref().unwrap())
                ),
            }
        }
        assert_eq!((rounds, walls), (1, 1), "z = {z}");
    }
}

/// The box [-50, 50] x [-25, 25] x [0, 10] with a block on top: its top face's outline
/// extruded 10 up with a 52° draft outward, so the block overhangs the box on all four
/// sides (solidcore#3330).
fn box_under_overhang() -> Body {
    let base = make_box([-50.0, -25.0, 0.0], [100.0, 50.0, 10.0]).unwrap();
    let p = [[-50.0, -25.0], [50.0, -25.0], [50.0, 25.0], [-50.0, 25.0]];
    let profile: Vec<_> = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            Curve::Line {
                start: [a[0], a[1], 10.0],
                end: [b[0], b[1], 10.0],
            }
        })
        .collect();
    let block = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        -52f64.to_radians(),
        DraftCorner::default(),
        true,
    )
    .unwrap();
    solidcore_ops::boolean::boolean(base, block, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// A round of r, or a chamfer of 2, on the concave edge E between the box's side y = -25 and
/// the block's tapered side T above it, alone (solidcore#3330). The air between them is a
/// wedge of 180° - 52°, so a round's rails lie t = r tan 26° from E and its section is the
/// kite of side t less the sector of 52°, of area A = r t - r^2 θ / 2; a chamfer's is the
/// triangle of sides 2 and 2 at 128°. At each of E's ends four edges meet: E, the next
/// concave edge of the loop, the box's upright corner edge and the block's tapered corner
/// edge (both convex). Neither end face holds the other's corner edge, so the cap lies on the
/// first side's face round the vertex, extended, and the other rail ends on it: at x = 50 on
/// the box's end x = 50, at x = -50 on the block's tapered end x = -50 - (z - 10) tan θ.
/// Each section point (y, z) is then material from x = -50 - (z - 10) tan θ to 50, so the
/// blend adds 100 A + M tan θ, M the section's first moment about z = 10. The cap meets the
/// other corner edge only at the vertex. The whole loop, which has no such End, is the
/// control.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_blend_on_one_edge_under_an_overhanging_tapered_block_ends_on_the_faces_beyond() {
    rig_fixes();
    let th = 52f64.to_radians();
    let k = th.tan();
    let d = 10.0 * k;
    // the box and the block, a prismatoid: h / 6 (A0 + 4 Amid + A1)
    let input = 50000.0
        + 10.0 / 6.0 * (5000.0 + 4.0 * (100.0 + d) * (50.0 + d))
        + 10.0 / 6.0 * (100.0 + 2.0 * d) * (50.0 + 2.0 * d);
    let b = box_under_overhang();
    assert_eq!(b.counts().unwrap(), [10, 20, 12]);
    assert!(rel(b.volume(1e-12).unwrap(), input) < 1e-11);
    // the round's section about E, u = -25 - y out from the box, w = z - 10: the triangles
    // E (0, -t) C and E C (t sin θ, t cos θ), C = (r, -t) the ball's centre, less its sector
    let round = |r: f64| {
        let t = r * (th / 2.0).tan();
        let area = r * t - r * r * th / 2.0;
        let moment = -r * t * t / 3.0 + r * t * t * (th.cos() - 1.0) / 6.0 + r * r * th * t / 2.0
            - 2.0 / 3.0 * r.powi(3) * (th / 2.0).sin().powi(2);
        (area, moment)
    };
    let chamfer = {
        let area = 2.0 * th.sin();
        (area, area * (2.0 * th.cos() - 2.0) / 3.0)
    };
    let e = [0.0, -25.0, 10.0];
    let loop4 = [e, [0.0, 25.0, 10.0], [-50.0, 0.0, 10.0], [50.0, 0.0, 10.0]];
    for (name, kind, size, (area, moment)) in [
        ("round 2", Blend::Round, 2.0, round(2.0)),
        ("round 1", Blend::Round, 1.0, round(1.0)),
        ("chamfer 2", Blend::Chamfer, 2.0, chamfer),
    ] {
        let b = box_under_overhang();
        let edge = nearest_edge(&b, e);
        blend(&b, kind, &[edge], &[size], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{name}");
        // E's rails, its two end ribs and the cap's edge on each end along the other rail's
        // face; the corner edges' pieces under the caps are gone, each vertex stays
        assert_eq!(b.counts().unwrap(), [11, 25, 16], "{name}");
        let want = input + 100.0 * area + k * moment;
        let v = b.volume(1e-12).unwrap();
        assert!(rel(v, want) < 1e-11, "{name}: {v} {want}");
        // the rails' distance from E on either face: t, or the chamfer's 2
        let foot = match kind {
            Blend::Round => size * (th / 2.0).tan(),
            _ => size,
        };
        let (out, up) = (foot * th.sin(), foot * th.cos());
        let (kn, brep) = kernel_copy(&b);
        let near = |a: Vec3, p: [f64; 3]| (a - Vec3::new(p[0], p[1], p[2])).length() < 1e-9;
        let (mut blends, mut box_end, mut taper_end) = (0, 0, 0);
        for &f in brep.face_list() {
            let bb = face_bounding_box(&kn, &brep, f, true).unwrap();
            let (lo, hi) = (bb.min(), bb.max());
            match brep.face(f).unwrap().surface.as_ref().unwrap().kind() {
                SurfaceKind::Plane(_) => {
                    // the box's end x = 50 grown over the cap, out to the rail on the block
                    if near(lo, [50.0, -25.0 - out, 0.0]) && near(hi, [50.0, 25.0, 10.0 + up]) {
                        box_end += 1;
                    }
                    // the block's tapered end grown down over the cap to the rail on the box
                    let from = [-50.0 - d, -25.0 - d, 10.0 - foot];
                    if near(lo, from) && near(hi, [-50.0 + foot * k, 25.0 + d, 20.0]) {
                        taper_end += 1;
                    }
                }
                SurfaceKind::Cone(c) if kind == Blend::Round => {
                    assert!(c.is_cylinder(), "{name}: the round on a cone");
                    // from the tapered end's reach past x = -50 to the box's end, from the
                    // rail on the box's side to the rail on the block's
                    assert!(
                        near(lo, [-50.0 - out, -25.0 - out, 10.0 - foot]),
                        "{name}: {bb:?}"
                    );
                    assert!(near(hi, [50.0, -25.0, 10.0 + up]), "{name}: {bb:?}");
                    blends += 1;
                }
                _ => panic!(
                    "{name}: a face on {}",
                    surface_kind_name(brep.face(f).unwrap().surface.as_ref().unwrap())
                ),
            }
        }
        assert_eq!(blends, usize::from(kind == Blend::Round), "{name}");
        assert_eq!((box_end, taper_end), (1, 1), "{name}");
    }
    // the two long edges, each its own round as above; the short edge x = 50, of length 50
    let (area, moment) = round(2.0);
    for (picks, counts, want) in [
        (
            &loop4[..2],
            [12, 30, 20],
            input + 2.0 * (100.0 * area + k * moment),
        ),
        (&loop4[3..], [11, 25, 16], input + 50.0 * area + k * moment),
    ] {
        let b = box_under_overhang();
        let edges: Vec<usize> = picks.iter().map(|&p| nearest_edge(&b, p)).collect();
        blend(&b, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{picks:?}");
        assert_eq!(b.counts().unwrap(), counts, "{picks:?}");
        let v = b.volume(1e-12).unwrap();
        assert!(rel(v, want) < 1e-11, "{picks:?}: {v} {want}");
    }
    // the control: the whole loop, mitred at its four corners (a crease from the upright
    // edge to the tapered corner edge each)
    let b = box_under_overhang();
    let edges: Vec<usize> = loop4.iter().map(|&p| nearest_edge(&b, p)).collect();
    blend(&b, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.counts().unwrap(), [14, 28, 16]);
}

/// A block 30 x 30 x 10 with the pocket [5, 25]^2 x [4, 10], its four vertical edges rounded
/// `RC`: its floor's edges are four lines and four arcs, each concave, each arc between a
/// corner's cylinder and the floor (square to the cylinder's axis), each meeting the next
/// edge G1.
const RC: f64 = 8.0;
fn rounded_pocket() -> Body {
    let block = make_box([0.0, 0.0, 0.0], [30.0, 30.0, 10.0]).unwrap();
    let cut = make_box([5.0, 5.0, 4.0], [20.0, 20.0, 10.0]).unwrap();
    let b = solidcore_ops::boolean::boolean(block, cut, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let verticals: Vec<usize> = [[5.0, 5.0], [25.0, 5.0], [25.0, 25.0], [5.0, 25.0]]
        .iter()
        .map(|p| nearest_edge(&b, [p[0], p[1], 7.0]))
        .collect();
    blend(&b, Blend::Round, &verticals, &[RC], &[], Corners::Filled).unwrap();
    b
}

/// The rounded pocket's floor loop: its four lines, then its four arcs.
fn pocket_floor(b: &Body) -> Vec<usize> {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let mut out = Vec::new();
    for p in [[15.0, 5.0], [25.0, 15.0], [15.0, 25.0], [5.0, 15.0]] {
        out.push(nearest_edge(b, [p[0], p[1], 4.0]));
    }
    for (cx, cy, dx, dy) in [
        (5.0 + RC, 5.0 + RC, -1.0, -1.0),
        (25.0 - RC, 5.0 + RC, 1.0, -1.0),
        (25.0 - RC, 25.0 - RC, 1.0, 1.0),
        (5.0 + RC, 25.0 - RC, -1.0, 1.0),
    ] {
        out.push(nearest_edge(b, [cx + dx * RC * s, cy + dy * RC * s, 4.0]));
    }
    out
}

/// A pocket floor with rounded vertical corners is not the Roll-over's concave chain: at each
/// end of a corner's arc on the floor, the floor's next edge runs on concave (G1 into the next
/// wall's foot), never sharp and convex as the ledge's cliff rim is. So the gate refuses its
/// loop and any part of it, while the stair twin's chain (E2's remainder with E1's end arc on
/// the riser's front) passes it with its one V, the arc's end on the wall at (0, 0, -1).
#[test]
fn only_the_ledges_chain_is_the_roll_overs_second_pass() {
    use solidcore::blend::blend_corner::rollover::{concave_chain_ends, is_concave_chain};
    rig_fixes();
    let b = rounded_pocket();
    let floor = pocket_floor(&b);
    let (k, mut brep) = kernel_copy(&b);
    let ids = |brep: &solidcore::Brep, picks: &[usize]| -> Vec<EdgeId> {
        picks.iter().map(|&i| brep.edge_list()[i]).collect()
    };
    let all = ids(&brep, &floor);
    let part = ids(&brep, &[floor[0], floor[4], floor[5]]);
    for edges in [&all, &part] {
        assert!(!is_concave_chain(&k, &mut brep, edges).unwrap());
        assert!(concave_chain_ends(&k, &mut brep, edges).unwrap().is_empty());
    }
    let b = stair_twin();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    blend(&b, Blend::Round, &[e1], &[1.0], &[], Corners::Filled).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let chain = [
        nearest_edge(&b, [5.0, 0.0, 0.0]),
        nearest_edge(&b, [1.0 - s, 0.0, -1.0 + s]),
    ];
    let (k, mut brep) = kernel_copy(&b);
    let chain = ids(&brep, &chain);
    assert!(is_concave_chain(&k, &mut brep, &chain).unwrap());
    let ends = concave_chain_ends(&k, &mut brep, &chain).unwrap();
    assert_eq!(ends.len(), 1);
    let p = brep.vertex(ends[0]).unwrap().point;
    assert!((p - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-12, "{p:?}");
}

/// The rounded pocket's floor loop rounded at 1 is rounded as before (not as the Roll-over's
/// second pass): valid, and its volume the closed form's. The block less the pocket is
/// 9000 - 2400; each corner's round adds `(1 - pi/4) RC^2` over the wall's height 6; the
/// floor's round adds its section `A = (1 - pi/4) r^2` along the four lines (each
/// `20 - 2 RC` long) and, by Pappus, `A (pi / 2) (RC - c)` round each corner, `c` the section's
/// centroid's distance from the wall, `r (5/6 - pi/4) / (1 - pi/4)` (the square's moment less
/// the quarter disc's about the wall, over the area).
#[test]
fn a_pocket_floor_with_rounded_corners_is_rounded_as_before() {
    rig_fixes();
    let r = 1.0;
    let b = rounded_pocket();
    let floor = pocket_floor(&b);
    blend(&b, Blend::Round, &floor, &[r], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let strip = 1.0 - PI / 4.0;
    let section = strip * r * r;
    let centroid = r * (5.0 / 6.0 - PI / 4.0) / strip;
    let want = 9000.0 - 2400.0
        + 4.0 * strip * RC * RC * 6.0
        + 4.0 * section * (20.0 - 2.0 * RC)
        + 4.0 * section * (PI / 2.0) * (RC - centroid);
    let v = b.volume(1e-12).unwrap();
    assert!(rel(v, want) < 1e-11, "{v} {want}");
}

/// The rounded pocket's floor loop rounded at 7, past the walls' height 6, is refused as
/// before: too large, its rail leaving the wall it rolls on over the pocket's rim (a concave
/// round adding material, never built as the Roll-over's trimmed cliff overflow), with a
/// largest size that builds under the walls' height; the body is left as it was.
#[test]
fn a_pocket_floor_round_past_its_walls_keeps_its_refusal() {
    rig_fixes();
    let b = rounded_pocket();
    let before = b.volume(1e-12).unwrap();
    let floor = pocket_floor(&b);
    let got = blend(&b, Blend::Round, &floor, &[7.0], &[], Corners::Filled);
    match got {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why: Some(solidcore_ops::RoomReason::RailLeavesFace),
            ..
        }) => assert!(size > 5.9 && size < 6.0, "{size}"),
        other => panic!("not the too-large refusal: {other:?}"),
    }
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), before.to_bits());
}

/// A plate of `tiles` 20 x 20 x 10 tiles side by side along x, each with its four top edges
/// rounded 5 before they are joined, and a wall standing on it: the box from (3, 3, 5) to
/// (20 tiles - 3, 17, 15) with its four upright edges rounded 1, joined on.
///
/// The rounds are mitred at a tile's sharp upright edges, so two of them meet in a ridge
/// at each corner (in the plane x = y at the origin's), and between two tiles the rounds
/// leave a valley down to z = 5 at x = 20. The wall's front (y = 3) meets the front rounds
/// (their axis y = 5, z = 5) along z = 5 + sqrt 21. Its foot crosses a ridge on each
/// corner arc of the wall and, with two tiles, where its front runs down into the valley
/// (at x = 17 and x = 23).
fn wall_on_rounded_tiles(tiles: usize) -> Body {
    let mut plate: Option<Body> = None;
    for i in 0..tiles {
        let x = 20.0 * i as f64;
        let tile = make_box([x, 0.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
        let rim: Vec<usize> = [
            [x + 10.0, 0.0],
            [x + 10.0, 20.0],
            [x, 10.0],
            [x + 20.0, 10.0],
        ]
        .iter()
        .map(|p| nearest_edge(&tile, [p[0], p[1], 10.0]))
        .collect();
        blend(&tile, Blend::Round, &rim, &[5.0], &[], Corners::Filled).unwrap();
        plate = Some(match plate {
            None => tile,
            Some(joined) => {
                solidcore_ops::boolean::boolean(joined, tile, solidcore_ops::BooleanOp::Union)
                    .unwrap()
                    .unwrap()
            }
        });
    }
    let far = 20.0 * tiles as f64 - 3.0;
    let wall = make_box([3.0, 3.0, 5.0], [far - 3.0, 14.0, 10.0]).unwrap();
    let uprights: Vec<usize> = [[3.0, 3.0], [far, 3.0], [far, 17.0], [3.0, 17.0]]
        .iter()
        .map(|p| nearest_edge(&wall, [p[0], p[1], 10.0]))
        .collect();
    blend(&wall, Blend::Round, &uprights, &[1.0], &[], Corners::Filled).unwrap();
    solidcore_ops::boolean::boolean(plate.unwrap(), wall, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// The refusal of a round that passes over the face it ends on, as `blend` gives it: its
/// size, which lies under `limit` by the fit margin, a thousand tolerances of the edge
/// `ending` whose round ends there.
fn passes_over_its_end_face<T: std::fmt::Debug>(
    b: &Body,
    got: Result<T, Error>,
    limit: f64,
    ending: usize,
) -> f64 {
    let (_, brep) = kernel_copy(b);
    let margin = 1000.0 * edge::tolerance(&brep, brep.edge_list()[ending]).unwrap();
    match got {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why: Some(solidcore_ops::RoomReason::EndPassesOverEndFace),
            ..
        }) => {
            assert!(margin > 0.0 && margin < 0.1 * limit, "{margin}");
            assert!(
                (size - (limit - margin)).abs() < 1e-6,
                "{size} under {limit} by {margin}"
            );
            size
        }
        other => panic!("not the too-large refusal: {other:?}"),
    }
}

/// The foot of the wall's front, rounded as a tangent chain: the front's line and the two
/// corner arcs' halves it runs on into, each up to the ridge of the plate's corner. The round
/// ends there on the next plate round E (its axis x = 5, z = 5), which falls away under it:
/// E's surface crosses the wall's corner cylinder below the round's contact line, and that
/// line ends on E only where a ball touching the cylinder on that crossing also touches the
/// front round G. The crossing rises from the ridge to the corner arc's end, the tangent
/// line x = 4, y = 3, where it is 5 + sqrt 24 up. The ball touching the wall there, centre
/// (4, 3 - rho, 5 + sqrt 24), touches G where (2 + rho)^2 + 24 = (5 + rho)^2: rho = 1/2.
/// So a round under 1/2 builds, and one over it is refused as too large, naming the radius
/// that fits under 1/2, where it failed with a bare status before. At 1/2 itself the round's
/// end takes its whole corner arc and its edges fail: refused the same way. The body is left
/// as it was, and the size named builds a valid body.
#[test]
fn a_round_passing_over_the_face_it_ends_on_is_refused_naming_the_radius_that_fits() {
    rig_fixes();
    let b = wall_on_rounded_tiles(1);
    let before = b.volume(1e-12).unwrap();
    let foot = 5.0 + 21.0_f64.sqrt();
    // a corner arc's half, an eighth of a turn from the front's line about the corner's axis
    let (s, c) = det::sin_cos(PI / 8.0);
    let on_arc = 5.0 + (25.0 - (1.0 + c) * (1.0 + c)).sqrt();
    let chain = [
        nearest_edge(&b, [10.0, 3.0, foot]),
        nearest_edge(&b, [4.0 - s, 4.0 - c, on_arc]),
        nearest_edge(&b, [16.0 + s, 4.0 - c, on_arc]),
    ];
    let mut fits = 0.0;
    for r in [1.0, 0.5] {
        let got = blend(&b, Blend::Round, &chain, &[r], &[], Corners::Filled);
        fits = passes_over_its_end_face(&b, got, 0.5, chain[1]);
        assert_eq!(b.volume(1e-12).unwrap().to_bits(), before.to_bits());
    }
    blend(&b, Blend::Round, &chain, &[fits], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert!(b.volume(1e-12).unwrap() > before);
}

/// On two tiles the wall's front runs down into the valley between them, and the line of its
/// foot on the second tile ends on that tile's ridge at x = 23, where the wall's front goes
/// on down the tile's valley round E (its axis x = 25, z = 5). Rounded alone, the line's
/// round ends there on E, which crosses the wall's front along z = 5 + sqrt(25 - (x - 25)^2):
/// highest, 10 up, at x = 25. The ball touching the front there, centre (25, 3 - rho, 10),
/// touches the front round where (2 + rho)^2 + 25 = (5 + rho)^2: rho = 2/3, the largest
/// along the crossing (an inner one). So a round over 2/3 is refused naming a radius under
/// 2/3, which builds. Rounded with the corner arc it runs on into at its other end, the limit
/// is that end's 1/2, and at 1/2 itself the arc's round has no extent, so its face fails:
/// refused the same way.
#[test]
fn a_round_ending_on_a_ridge_names_the_largest_ball_along_its_end_faces_crossing() {
    rig_fixes();
    let b = wall_on_rounded_tiles(2);
    let before = b.volume(1e-12).unwrap();
    let foot = 5.0 + 21.0_f64.sqrt();
    let line = nearest_edge(&b, [29.5, 3.0, foot]);
    let got = blend(&b, Blend::Round, &[line], &[1.0], &[], Corners::Filled);
    let fits = passes_over_its_end_face(&b, got, 2.0 / 3.0, line);
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), before.to_bits());
    let (s, c) = det::sin_cos(PI / 8.0);
    let on_arc = 5.0 + (25.0 - (1.0 + c) * (1.0 + c)).sqrt();
    let chain = [line, nearest_edge(&b, [36.0 + s, 4.0 - c, on_arc])];
    let got = blend(&b, Blend::Round, &chain, &[0.5], &[], Corners::Filled);
    passes_over_its_end_face(&b, got, 0.5, chain[1]);
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), before.to_bits());
    blend(&b, Blend::Round, &[line], &[fits], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert!(b.volume(1e-12).unwrap() > before);
}

/// The volume of the tetrahedron `v` with every edge rounded `r` and a ball at every corner:
/// the inner tetrahedron (`v` drawn in about its incentre until its faces are `r` nearer,
/// by `k = (rho - r) / rho`, rho the inradius `3 V / S`) with the ball of radius `r` rolled
/// all over it, by Steiner's formula `V k^3 + S k^2 r + M k r^2 + 4 pi r^3 / 3`, where
/// `M` is half the sum over the edges of each edge's length times the angle between its
/// faces' outward normals.
fn tetrahedron_rounded_all_over(v: &[Vec3; 4], r: f64) -> f64 {
    let centre = (v[0] + v[1] + v[2] + v[3]) * 0.25;
    let volume = (v[1] - v[0]).cross(v[2] - v[0]).dot(v[3] - v[0]).abs() / 6.0;
    let faces = [[0, 1, 2], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    let mut normals = Vec::new();
    let mut area = 0.0;
    for f in faces {
        let n = (v[f[1]] - v[f[0]]).cross(v[f[2]] - v[f[0]]);
        area += 0.5 * n.length();
        let n = n.unitize().unwrap();
        normals.push(if n.dot(v[f[0]] - centre) < 0.0 { -n } else { n });
    }
    let mut mean = 0.0;
    for i in 0..4 {
        for j in i + 1..4 {
            let shared: Vec<usize> = faces[i]
                .iter()
                .copied()
                .filter(|a| faces[j].contains(a))
                .collect();
            let turn = det::acos(normals[i].dot(normals[j]).clamp(-1.0, 1.0));
            mean += 0.5 * (v[shared[0]] - v[shared[1]]).length() * turn;
        }
    }
    let k = (3.0 * volume / area - r) / (3.0 * volume / area);
    volume * det::powi(k, 3)
        + area * k * k * r
        + mean * k * r * r
        + 4.0 * PI * det::powi(r, 3) / 3.0
}

/// A tetrahedron's corner is sharp: its three faces' normals stand far apart, and so do the
/// contacts of the ball that three equal rounds end on there. The Ball's face was one patch
/// of the sphere between those contacts, which holds only up to a regular tetrahedron's
/// corner (normals arccos(-1/3) apart). At a sharper one, and at the regular one itself, the
/// three rounds failed with "Corner Edge Computation Failure"; the triangle is now three
/// patches about the ball's point facing the vertex.
///
/// The tetrahedron on the triangle of circumradius 16.3 with its apex 16.33 above the
/// middle (its base corners' normals 116.5, 116.5 and 101.6 degrees apart, its apex's
/// 101.6 each, which was one patch already), and the regular one on the same base (apex
/// `16.3 sqrt 2` up): the three edges at a base corner build, and every edge rounded at 0.1
/// and at 2 gives the closed form of a solid rounded all over
/// (`tetrahedron_rounded_all_over`). Its faces are the 4 faces, the 6 rounds, and at each
/// corner one patch where the triangle is one (the first one's apex) and three where it is
/// not: 20 and 22.
#[test]
fn every_edge_of_a_tetrahedron_rounds_to_its_closed_form() {
    rig_fixes();
    let base: [[f64; 2]; 3] = [-30.0_f64, 90.0, 210.0].map(|a| {
        let a = a.to_radians();
        [16.3 * det::cos(a), 16.3 * det::sin(a)]
    });
    for (height, faces) in [(16.33, 20), (16.3 * 2.0_f64.sqrt(), 22)] {
        let apex = [0.0, 0.0, height];
        let section: Vec<Curve> = (0..3)
            .map(|i| Curve::Line {
                start: [base[i][0], base[i][1], 0.0],
                end: [base[(i + 1) % 3][0], base[(i + 1) % 3][1], 0.0],
            })
            .collect();
        let tetrahedron = || loft_to_point(&section, apex).unwrap();
        let v = [
            Vec3::new(base[0][0], base[0][1], 0.0),
            Vec3::new(base[1][0], base[1][1], 0.0),
            Vec3::new(base[2][0], base[2][1], 0.0),
            Vec3::new(0.0, 0.0, height),
        ];
        let middle = |i: usize, j: usize| {
            let m = (v[i] + v[j]) * 0.5;
            [m.x, m.y, m.z]
        };
        // the three edges at the base corner 0: two base edges and the edge to the apex
        let b = tetrahedron();
        let corner = [(0, 1), (0, 2), (0, 3)].map(|(i, j)| nearest_edge(&b, middle(i, j)));
        blend(&b, Blend::Round, &corner, &[2.0], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        for r in [0.1, 2.0] {
            let b = tetrahedron();
            let whole = b.volume(1e-12).unwrap();
            let sharp = (v[1] - v[0]).cross(v[2] - v[0]).dot(v[3] - v[0]).abs() / 6.0;
            assert!(rel(whole, sharp) < 1e-12, "{whole} {sharp}");
            let all = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]
                .map(|(i, j)| nearest_edge(&b, middle(i, j)));
            blend(&b, Blend::Round, &all, &[r], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let want = tetrahedron_rounded_all_over(&v, r);
            let got = b.volume(1e-12).unwrap();
            assert!(
                rel(got, want) < 1e-11,
                "height {height}, r {r}: {got} {want}"
            );
            assert_eq!(b.counts().unwrap()[0], faces, "height {height}, r {r}");
        }
    }
}

/// In the Roll-over's second pass only the corner at V (where the concave chain meets the
/// cliff) looks for its rail ends across the cliff's tangent seam: on the stair twin's chain
/// (E1 rounded first), the corner at V = (0, 0, -1) carries the Roll-over's search and the
/// chain's other end, on the side face x = 10, does not (its rail ends are found as in any
/// pass, a rail end just past its side edge's end kept where the solve put it).
#[test]
fn only_the_corner_at_v_looks_across_the_cliffs_seam() {
    use solidcore::blend::blend_corner::rollover::concave_chain_ends;
    use solidcore::blend::fillet_executive::session::FilletSession;
    rig_fixes();
    let b = stair_twin();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    blend(&b, Blend::Round, &[e1], &[1.0], &[], Corners::Filled).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let picks = [
        nearest_edge(&b, [5.0, 0.0, 0.0]),
        nearest_edge(&b, [1.0 - s, 0.0, -1.0 + s]),
    ];
    let (mut k, mut brep) = kernel_copy(&b);
    let chain: Vec<EdgeId> = picks.iter().map(|&i| brep.edge_list()[i]).collect();
    let ends = concave_chain_ends(&k, &mut brep, &chain).unwrap();
    assert_eq!(ends.len(), 1);
    let mut session = FilletSession::new(&mut k, &mut brep).unwrap();
    session
        .prepare_constant_radius_edges(&mut k, &chain, 1.0, 1, 1, 1.0)
        .unwrap();
    session.set_roll_over_pass(ends.clone());
    session.create_corners(&k, None).unwrap();
    let (mut at_v, mut far_end) = (0, 0);
    for id in session.fillet_corners().unwrap() {
        let corner = session.corner(id).unwrap();
        let vertex = corner.filleted_vertex().unwrap();
        assert_eq!(corner.roll_over, vertex == ends[0], "{vertex:?}");
        at_v += usize::from(vertex == ends[0]);
        far_end += usize::from(!corner.roll_over);
    }
    assert_eq!(at_v, 1, "a corner at V");
    assert!(far_end >= 1, "a corner away from V");
}

/// The stair twin's concave chain (E1 rounded at 1 first) rounded at 12, past the riser's
/// height 10: E2's remainder overflows the riser's top rim, away from V, so even as the
/// Roll-over's second pass (tried on the first call's refusal) that concave overflow is
/// refused (only a blend whose edge ends at V overflows as the event's). The call keeps the
/// first call's refusal, too large with its rail leaving the face, at a size under the riser's
/// height, and leaves the body as it was.
#[test]
fn an_oversized_ledge_chain_keeps_its_refusal() {
    rig_fixes();
    let b = stair_twin();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    blend(&b, Blend::Round, &[e1], &[1.0], &[], Corners::Filled).unwrap();
    let before = b.volume(1e-12).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let chain = [
        nearest_edge(&b, [5.0, 0.0, 0.0]),
        nearest_edge(&b, [1.0 - s, 0.0, -1.0 + s]),
    ];
    let got = blend(&b, Blend::Round, &chain, &[12.0], &[], Corners::Filled);
    match got {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why: Some(solidcore_ops::RoomReason::RailLeavesFace),
            ..
        }) => assert!(size > 0.0 && size < 10.0, "{size}"),
        other => panic!("not the too-large refusal: {other:?}"),
    }
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), before.to_bits());
}

/// The stair twin with its riser notched beside the wall (the box [0, 0.95] x [0, 10] x
/// [0.9, 10] taken away): E1 rounded at 1 first, then its concave chain at 1. E2's remainder
/// (x >= 1) keeps its rail on the riser's front (z = 1 under the height 10), but E1's end arc
/// at V rolls its rail (the circle of radius 2 about E1's axis on y = 0) above the notch's
/// floor z = 0.9 for 0.38 < x < 0.95: it leaves the riser's front across the notch's edges,
/// away from the cliff's rim at V. That concave overflow is not the Roll-over's, so the second
/// pass refuses it and the call keeps the first call's refusal (too large, its rail leaving
/// the face), the body as it was.
#[test]
fn a_ledge_chain_whose_arc_overflows_away_from_the_cliff_keeps_its_refusal() {
    rig_fixes();
    let notch = make_box([0.0, 0.0, 0.9], [0.95, 10.0, 9.1]).unwrap();
    let b =
        solidcore_ops::boolean::boolean(stair_twin(), notch, solidcore_ops::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
    blend(&b, Blend::Round, &[e1], &[1.0], &[], Corners::Filled).unwrap();
    let before = b.volume(1e-12).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let chain = [
        nearest_edge(&b, [5.0, 0.0, 0.0]),
        nearest_edge(&b, [1.0 - s, 0.0, -1.0 + s]),
    ];
    let got = blend(&b, Blend::Round, &chain, &[1.0], &[], Corners::Filled);
    match got {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why: Some(solidcore_ops::RoomReason::RailLeavesFace),
            ..
        }) => assert!(size > 0.0 && size < 1.0, "{size}"),
        other => panic!("not the too-large refusal: {other:?}"),
    }
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), before.to_bits());
}

/// The kernel's decision itself, in the Roll-over's second pass: the stair twin's chain
/// overflows the riser's front only across the cliff's rim at V, so its concave overflow is
/// the event's (the session builds); the notched twin's arc, though its edge ends at
/// V, leaves the front across the notch's edges, away from the rim, so its overflow is not the
/// event's. On main the rails-fit step refused it as a `ConcaveOverflow`; now (keep-surface
/// overflow, owner 2026-12-06) the notch's edges are convex rims whose walls are planes, so that
/// step takes the trim by those walls, and the session's next check refuses the run as an
/// overflow beside a concave blend (`OverflowWithConcaveBlend`): still refused, a later reason.
/// The ops blend of the notched twin retries without the trim and is refused as on main
/// (`a_ledge_chain_whose_arc_overflows_away_from_the_cliff_keeps_its_refusal`: `RailLeavesFace`,
/// the body unchanged).
#[test]
fn only_an_overflow_across_the_cliffs_rim_at_v_is_the_roll_overs() {
    use solidcore::blend::blend_corner::rollover::concave_chain_ends;
    use solidcore::blend::fillet_executive::p3::NoRoomReason;
    use solidcore::blend::fillet_executive::session::FilletSession;
    rig_fixes();
    let notched = {
        let notch = make_box([0.0, 0.0, 0.9], [0.95, 10.0, 9.1]).unwrap();
        solidcore_ops::boolean::boolean(stair_twin(), notch, solidcore_ops::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let mut reasons = Vec::new();
    for b in [stair_twin(), notched] {
        let e1 = nearest_edge(&b, [0.0, -5.0, 0.0]);
        blend(&b, Blend::Round, &[e1], &[1.0], &[], Corners::Filled).unwrap();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let picks = [
            nearest_edge(&b, [5.0, 0.0, 0.0]),
            nearest_edge(&b, [1.0 - s, 0.0, -1.0 + s]),
        ];
        let (mut k, mut brep) = kernel_copy(&b);
        let chain: Vec<EdgeId> = picks.iter().map(|&i| brep.edge_list()[i]).collect();
        let ends = concave_chain_ends(&k, &mut brep, &chain).unwrap();
        assert_eq!(ends.len(), 1);
        let mut session = FilletSession::new(&mut k, &mut brep).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &chain, 1.0, 1, 1, 1.0)
            .unwrap();
        session.set_roll_over_pass(ends);
        let done = session.do_fillet(&mut k);
        reasons.push((done.is_ok(), session.error_info().no_room_reason()));
    }
    assert_eq!(reasons[0], (true, None), "{reasons:?}");
    assert_eq!(
        reasons[1],
        (false, Some(NoRoomReason::OverflowWithConcaveBlend)),
        "{reasons:?}"
    );
}

/// A session's failure says what the session noted of the step that failed
/// ([`solidcore_ops::blend::session_failure`]). The session here is asked to fillet with no
/// edge set up: it makes no fillet face, and what it noted says so after the kernel's statement.
#[test]
fn a_session_failure_says_what_its_session_noted() {
    use solidcore::blend::fillet_executive::session::FilletSession;
    let (mut k, mut brep) = kernel_copy(&block());
    let mut s = FilletSession::new(&mut k, &mut brep).unwrap();
    let e = s.do_filleting(&mut k, None).unwrap_err();
    assert_eq!(
        blend::failure(&e).unwrap().to_string(),
        "the blend failed (status 1001): failed: a step of the fillet executive failed (the \
         error info says which)"
    );
    assert_eq!(
        blend::session_failure(&s, &e).unwrap().to_string(),
        "the blend failed (status 1001): failed: a step of the fillet executive failed (the \
         error info says which): Fillet Surface Computation Failure: no fillet faces were made"
    );
}

/// tangency-labs/solidcraft#12175: a ring (radii 17.5 and 7.5, z -10 to 10) joined by a tab
/// 20 wide (x 10 to 60, z -5 to 5), its edges at the ring and its long edges rounded r 2, a part
/// mirror symmetric about z = 0. A round on the ring's outer circle builds alike at the bottom
/// and at the top. It runs the whole closed edge, so its end section is its start one, but the
/// two are solved apart: at the bottom the turn measured between them came out a rounding short
/// of 360 degrees, a sweep SMLib's check refuses (`SmSurfOfRevolution` Test #7), at r 0.14 and 2
/// here (r 0.13 rounds the other way). Each round takes off the ring's corner, by Pappus
/// 2 pi r^2 ((R - r)(1 - pi/4) + r/6), and its face is the torus R - r, r about the ring's axis.
/// A chamfer round the circle, a cone, builds alike at both ends too.
#[test]
fn a_round_along_a_whole_circle_builds_alike_on_both_ends_of_a_mirrored_ring() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;

    all_fixes();
    let (outer, inner, half) = (17.5_f64, 7.5, 10.0_f64);
    let circle = |radius: f64, axis: f64, start: f64| Curve::Arc {
        center: [0.0, 0.0, -10.0],
        axis: [0.0, 0.0, axis],
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end: start + 2.0 * PI,
    };
    let ring = extrude(
        &[circle(outer, 1.0, 0.0), circle(inner, -1.0, -2.0 * PI)],
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let corners = [[10.0, -half], [60.0, -half], [60.0, half], [10.0, half]];
    let outline: Vec<Curve> = (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            Curve::Line {
                start: [a[0], a[1], -5.0],
                end: [b[0], b[1], -5.0],
            }
        })
        .collect();
    let tab = extrude(
        &outline,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let base = boolean(ring, tab, BooleanOp::Union).unwrap().unwrap();
    // the tab's two upright edges and four arcs at the ring, and its four long edges
    let x = (outer * outer - half * half).sqrt();
    let mid = det::asin(half / outer) / 2.0;
    let (ax, ay) = (outer * det::cos(mid), outer * det::sin(mid));
    let mut at = vec![[x, -half, 0.0], [x, half, 0.0]];
    for z in [-5.0, 5.0] {
        at.extend([[ax, -ay, z], [ax, ay, z], [35.0, -half, z], [35.0, half, z]]);
    }
    let edges: Vec<usize> = at.iter().map(|&p| edge_at(&base, p)).collect();
    blend(&base, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
    assert_eq!(base.counts().unwrap(), [23, 53, 32]);
    let before = base.volume(1e-10).unwrap();
    // each face's kind and a revolution's sweep (degrees), and for a whole turn, how far a
    // 9 x 9 grid of its points lies from the torus of a round r on the circle at z (an ops body
    // reads back through its .smb, which keeps a round's form, not its definition: no
    // procedural_blend() to read here)
    let faces = |b: &Body, r: f64, z: f64| {
        let (k, made) = kernel_copy(b);
        let centre_z = z - r * z.signum();
        let mut off = 0.0_f64;
        let mut kinds: Vec<(&'static str, Option<[f64; 2]>)> = Vec::new();
        for &f in made.face_list() {
            let s = made.face(f).unwrap().surface.as_ref().unwrap();
            let sweep = match s.kind() {
                SurfaceKind::SurfOfRevolution(rev) => {
                    let step = rev.step_uv_domain();
                    let u = step.u_interval();
                    if u.max() - u.min() == 360.0 {
                        for i in 0..9 {
                            for j in 0..9 {
                                let uv = step.evaluate(f64::from(i) / 8.0, f64::from(j) / 8.0);
                                let p = s.evaluate_step_point(&k, uv).unwrap();
                                let rho = det::hypot(p.x, p.y) - (outer - r);
                                off = off.max((det::hypot(rho, p.z - centre_z) - r).abs());
                            }
                        }
                    }
                    Some([u.min(), u.max()])
                }
                _ => None,
            };
            kinds.push((surface_kind_name(s), sweep));
        }
        kinds.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (kinds, off)
    };
    let (kinds_before, _) = faces(&base, 2.0, 10.0);
    // the tab's four rounds along the ring's arcs keep their part turns: only a whole closed
    // edge's round turns 360
    let part_turns: Vec<f64> = kinds_before
        .iter()
        .filter_map(|&(_, sweep)| sweep.map(|[lo, hi]| hi - lo))
        .collect();
    assert_eq!(part_turns.len(), 4, "{part_turns:?}");
    assert!(part_turns.iter().all(|&t| t < 90.0), "{part_turns:?}");
    for r in [0.14, 2.0] {
        let corner = 2.0 * PI * r * r * ((outer - r) * (1.0 - PI / 4.0) + r / 6.0);
        for z in [10.0, -10.0] {
            let b = base.copy().unwrap();
            let edge = edge_at(&b, [-outer, 0.0, z]);
            blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("r {r} at z {z}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "r {r} at z {z}: {}", report.text);
            assert_eq!(b.counts().unwrap(), [24, 55, 33], "r {r} at z {z}");
            let v = b.volume(1e-10).unwrap();
            assert!(
                rel(v, before - corner) < 1e-9,
                "r {r} at z {z}: {v}, want {}",
                before - corner
            );
            let (mut added, off) = faces(&b, r, z);
            for k in &kinds_before {
                let i = added.iter().position(|a| a == k).unwrap();
                added.remove(i);
            }
            assert_eq!(
                added,
                vec![("surface-of-revolution", Some([0.0, 360.0]))],
                "r {r} at z {z}"
            );
            assert!(off < 1e-9, "r {r} at z {z}: {off} off the torus");
        }
    }
    // a chamfer d 2 round the circle (a linear section revolved, stored as its cone) takes off
    // the triangle d^2/2 whose centroid turns at R - d/3: pi d^2 (R - d/3)
    let d = 2.0;
    for z in [10.0, -10.0] {
        let b = base.copy().unwrap();
        let edge = edge_at(&b, [-outer, 0.0, z]);
        blend(&b, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("chamfer at z {z}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "chamfer at z {z}: {}", report.text);
        assert_eq!(b.counts().unwrap(), [24, 55, 33], "chamfer at z {z}");
        let v = b.volume(1e-10).unwrap();
        let want = before - PI * d * d * (outer - d / 3.0);
        assert!(rel(v, want) < 1e-9, "chamfer at z {z}: {v}, want {want}");
        let (mut added, _) = faces(&b, d, z);
        for k in &kinds_before {
            let i = added.iter().position(|a| a == k).unwrap();
            added.remove(i);
        }
        assert_eq!(added, vec![("cone", None)], "chamfer at z {z}");
    }
}

/// tangency-labs/solidcraft#30375: a 50 x 36 x 10 block with a 32 x 20 pocket 4 deep whose walls
/// have 1 degree of draft, and an R4 boss centred on the top of the pocket's +x wall, 4.5 high,
/// so half of it stands in the pocket: a part mirror symmetric about y = 0. The pocket's floor
/// loop is rounded r 1 first; then one of the two upright edges where the boss meets the drafted
/// wall, at y = +4 or at y = -4, is rounded alone. Each upright edge ends at the top of the boss's
/// floor round, where its round's rail on the boss dips onto that floor round (the section square
/// to the drafted edge leans by the draft), a piece off its face that the corner there cuts off.
/// The edge at y = +4 runs down to that end and the one at y = -4 runs up from it, so the piece is
/// the last of one rail and the first of the other: the first was taken as a rollover over the
/// edge where the rail comes back onto its face, which failed ("Unable to Process Rollover") and
/// was refused as larger than the faces. Both build now, adding material (a concave corner), and
/// the two are mirror images: equal volumes, within the tolerance the faces are built to.
#[test]
fn a_boss_to_drafted_wall_round_after_the_floor_round_builds_alike_on_both_sides() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;

    rig_fixes();
    let (depth, boss_r, t) = (4.0_f64, 4.0_f64, det::tan(1.0_f64.to_radians()));
    let rect = |hx: f64, hy: f64, z: f64| -> Vec<Curve> {
        let p = [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]];
        (0..4)
            .map(|i| Curve::Line {
                start: [p[i][0], p[i][1], z],
                end: [p[(i + 1) % 4][0], p[(i + 1) % 4][1], z],
            })
            .collect()
    };
    let block = make_box([-25.0, -18.0, 0.0], [50.0, 36.0, 10.0]).unwrap();
    let pocket = extrude(
        &rect(16.0, 10.0, 10.0),
        [0.0, 0.0, -1.0],
        depth,
        1.0_f64.to_radians(),
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let boss = extrude(
        &[Curve::Arc {
            center: [16.0, 0.0, 5.5],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: boss_r,
            start: 0.0,
            end: 2.0 * PI,
        }],
        [0.0, 0.0, 1.0],
        4.5,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let cut = boolean(block, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let base = boolean(cut, boss, BooleanOp::Union).unwrap().unwrap();
    // the floor loop: the pocket's floor is z = 6, its walls drawn in by depth t
    let (fx, fy, floor_z) = (16.0 - depth * t, 10.0 - depth * t, 10.0 - depth);
    let floor: Vec<usize> = [
        [-fx, 0.0, floor_z],
        [0.0, -fy, floor_z],
        [0.0, fy, floor_z],
        [16.0 - boss_r, 0.0, floor_z],
        [fx, -(fy + boss_r) / 2.0, floor_z],
        [fx, (fy + boss_r) / 2.0, floor_z],
    ]
    .iter()
    .map(|&p| edge_at(&base, p))
    .collect();
    let options = BlendOptions {
        turn: Turn::MitreFirst,
        ..BlendOptions::default()
    };
    blend_with(
        &base,
        Blend::Round,
        &floor,
        &[1.0],
        &[],
        Corners::Filled,
        options,
    )
    .unwrap();
    base.check_solid().unwrap();
    let floored = volume(&base);
    // the upright edge where the boss meets the wall, at mid height above the floor round
    let z = (10.0 + floor_z + 1.0) / 2.0;
    let x = 16.0 - (10.0 - z) * t;
    let y = (boss_r * boss_r - (x - 16.0) * (x - 16.0)).sqrt();
    for r in [0.3, 0.6] {
        let added = |side: f64| {
            let b = base.copy().unwrap();
            let e = edge_at(&b, [x, side * y, z]);
            blend_with(&b, Blend::Round, &[e], &[r], &[], Corners::Filled, options)
                .unwrap_or_else(|e| panic!("r {r}, y {}: {e:?}", side * y));
            b.check_solid().unwrap();
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "r {r}, y {}",
                side * y
            );
            volume(&b) - floored
        };
        let (plus, minus) = (added(1.0), added(-1.0));
        assert!(plus > 0.0, "r {r}: {plus}");
        // each round's face lies within the body's largest edge tolerance (under 1e-4 here) of
        // its exact surface, and is no larger than a quarter turn of radius r along the boss's
        // whole height: the mirror images' volumes differ by at most twice that much
        let bound = 2.0 * 1e-4 * (PI / 2.0 * r * 4.5);
        assert!((plus - minus).abs() < bound, "r {r}: {plus} {minus}");
    }
}

/// tangency-labs/solidcore#3441: a block 100 x 60 x 80 whose upright edge at x = y = 0 is
/// chamfered 30, cut by a hole of radius 12 square to the chamfer face (axis (1, 1, 0) through
/// (6, -16, 50)). The hole's rim crosses the chamfer's edge with the side face y = 0 at
/// z = 50 -+ sqrt(144 - 32): the rim's piece on the side face is half an ellipse's arc, cut in
/// two at its far point P = (22 + 12 sqrt 2, 0, 50), and it ends on the chamfer face at both
/// ends. Rounded r 1.5, that piece's round ends on the chamfer face at both ends (an End each),
/// and the body is one valid solid: the two rim pieces become one round face each, joined at
/// their common section; each End cuts off the rim's vertex on the chamfer's edge, leaving the
/// chamfer face an end rib and the round's two rails ending on the chamfer's edge and on the
/// rim's piece on the chamfer face. So the faces go from 8 to 10, the edges lose the two rim
/// pieces and gain 4 rail pieces, the section and 2 end ribs (23 to 28), and the vertices lose
/// the rim's 3 and gain the section's 2 and the ribs' 4 (16 to 19). At P the side face and the
/// hole's wall meet at 45 degrees (normals (0, -1, 0) and (-1, 1, 0) / sqrt 2), square to the
/// plane z = 50 the rim's piece is symmetric about: the round's section there is the ball's
/// circle in that plane, its centre r / sin(22.5 deg) from P along the wedge's bisector, so the
/// round lies r / sin(22.5 deg) - r = 2.42 from P along it.
#[test]
fn a_round_on_a_hole_s_rim_ending_on_a_chamfer_face_at_both_ends_builds() {
    use solidcore::topology::face::p2 as face;
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{BooleanOp, PointClass};

    all_fixes();
    let s = 0.5_f64.sqrt();
    let block = make_box([0.0; 3], [100.0, 60.0, 80.0]).unwrap();
    let upright = edge_at(&block, [0.0, 0.0, 40.0]);
    blend(
        &block,
        Blend::Chamfer,
        &[upright],
        &[30.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let hole = extrude(
        &[Curve::Arc {
            center: [6.0, -16.0, 50.0],
            axis: [s, s, 0.0],
            reference: [-s, s, 0.0],
            radius: 12.0,
            start: 0.6131,
            end: 0.6131 + 2.0 * PI,
        }],
        [s, s, 0.0],
        120.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let b = boolean(block, hole, BooleanOp::Subtract).unwrap().unwrap();
    assert_eq!(b.counts().unwrap(), [8, 23, 16]);
    // the rim on y = 0: x = 22 + 12 sqrt 2 cos t, z = 50 + 12 sin t, here at t = -+30 degrees
    let (half, rise) = (12.0 * 2.0_f64.sqrt() * 0.75_f64.sqrt(), 6.0);
    let rim = [
        [22.0 + half, 0.0, 50.0 - rise],
        [22.0 + half, 0.0, 50.0 + rise],
    ]
    .map(|p| edge_at(&b, p));
    assert_ne!(rim[0], rim[1]);
    let r = 1.5;
    let p = [22.0 + 12.0 * 2.0_f64.sqrt(), 0.0, 50.0];
    let (c, d) = (det::cos(PI / 8.0), det::sin(PI / 8.0));
    let along = |t: f64| [p[0] + t * c, p[1] + t * d, p[2]];
    let reach = r / d - r;
    assert_eq!(
        b.classify_point(along(0.9 * reach)).unwrap(),
        PointClass::Inside
    );
    // the rounds: blend faces whose section is the ball's circle (order 1,
    // docs/generic-blend.md section 2.2), a rolling-ball round whether built exact or by its
    // certified spine; the chamfer's face is a section of order 0
    let rounds = |b: &Body| {
        let brep = b.kernel();
        brep.face_list()
            .iter()
            .filter(|&&f| {
                let s = face::surface(&brep, f).unwrap().unwrap();
                match s.procedural_blend() {
                    Some(round @ (BlendRef::Exact { .. } | BlendRef::Procedural(_))) => {
                        round.order() == 1
                    }
                    _ => false,
                }
            })
            .count()
    };
    assert_eq!(rounds(&b), 0);
    let before = volume(&b);
    blend(&b, Blend::Round, &rim, &[r], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(b.solid_count().unwrap(), 1);
    assert_eq!(b.to_record().unwrap().0.shells.len(), 1);
    assert_eq!(b.counts().unwrap(), [10, 28, 19]);
    assert!(volume(&b) < before);
    // the corner at P taken off up to the round, the material past it kept
    assert_eq!(
        b.classify_point(along(0.9 * reach)).unwrap(),
        PointClass::Outside
    );
    assert_eq!(
        b.classify_point(along(1.1 * reach)).unwrap(),
        PointClass::Inside
    );
    // the two rim pieces' rounds, each reached by its definition (docs/generic-blend.md
    // section 2.3), read on the body itself (a copy through its `.smb` bytes keeps none)
    assert_eq!(rounds(&b), 2);
}

/// #19077, reduced: a quarter turn of a 20 wide, 6 high profile whose outer wall is a cone of
/// slope 1/320, its two end faces through the axis, each end rounded 0.5 against the cone (the
/// round's spine is a hyperbola, its plane parallel to the cone's axis) and shelled 0.4 inward.
/// The reporter's own design (a 120 degree bent slot, the cone a 1 mm band between tangent
/// arcs, 13 edges rounded 0.4) is not in the repository; rebuilt from its numbers, its rounds
/// and shells are refused alike on main and here (see the PR), so this guards the reduced
/// case only: a valid solid whose volume is between 0 and the part's.
#[test]
fn a_revolved_body_with_rounds_on_its_shallow_cone_shells_04_inward() {
    let slope = 1.0 / 320.0;
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let (a, b) = ([40.0, 0.0, 0.0], [60.0, 0.0, 0.0]);
    let (c, d) = ([60.0 + 6.0 * slope, 0.0, 6.0], [40.0, 0.0, 6.0]);
    let part = solidcore_ops::sweep::revolve(
        &[line(a, b), line(b, c), line(c, d), line(d, a)],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        PI / 2.0,
        true,
    )
    .unwrap();
    let middle = 60.0 + 3.0 * slope;
    let ends = [
        edge_at(&part, [middle, 0.0, 3.0]),
        edge_at(&part, [0.0, middle, 3.0]),
    ];
    blend(&part, Blend::Round, &ends, &[0.5], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("the rounds build: {e}"));
    assert!(part.check(CheckLevel::All).unwrap().is_valid());
    let whole = part.volume(1e-8).unwrap();
    let (_, order) = part.to_record().unwrap();
    solidcore_ops::shell(&part, &order, &[], -0.4)
        .unwrap_or_else(|e| panic!("the shell builds: {e}"));
    assert!(part.check(CheckLevel::All).unwrap().is_valid());
    let wall = part.volume(1e-8).unwrap();
    assert!(0.0 < wall && wall < whole, "wall {wall} of {whole}");
}

/// Acid-1 stage 4: both rims of the upper half torus, including the outer rim's
/// detour around an r0.7 notch, are rounded r0.8 after joining the seam's boss.
#[test]
fn both_flat_face_loops_of_a_notched_half_torus_round() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::revolve;
    use solidcore_ops::BooleanOp;

    all_fixes();
    let reopen = |body: Body| {
        let (record, _) = body.to_record().unwrap();
        Body::from_record(&record, true).unwrap().0
    };
    let cylinder = |base, radius, height| {
        let (s, c) = det::sin_cos(0.6131_f64);
        extrude(
            &[Curve::Arc {
                center: base,
                axis: [0.0, 0.0, 1.0],
                reference: [c, s, 0.0],
                radius,
                start: 0.0,
                end: 2.0 * PI,
            }],
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap()
    };
    let ring = revolve(
        &[Curve::Arc {
            center: [30.0, 0.0, 0.0],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 8.0,
            start: 0.0,
            end: 2.0 * PI,
        }],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        2.0 * PI,
        true,
    )
    .unwrap();
    let below = make_box([-100.0; 3], [200.0, 200.0, 100.0]).unwrap();
    let half = reopen(
        boolean(reopen(ring), below, BooleanOp::Subtract)
            .unwrap()
            .unwrap(),
    );
    let boss = cylinder([29.984954243751982, 0.95001, -1.9], 0.95, 1.9);
    let joined = reopen(boolean(half, boss, BooleanOp::Union).unwrap().unwrap());
    let notch = cylinder([0.0, 38.0, -1.0], 0.7, 4.0);
    let body = reopen(
        boolean(joined, notch, BooleanOp::Subtract)
            .unwrap()
            .unwrap(),
    );
    let edges: Vec<_> = [[-38.0, 0.0, 0.0], [0.0, 37.3, 0.0], [-22.0, 0.0, 0.0]]
        .into_iter()
        .map(|point| nearest_edge(&body, point))
        .collect();
    // solid.fillet propagates the picks across tangent joins by default (2 degrees).
    let edges = tangent_chain(&body, None, &edges, &[], 2.0 * PI / 180.0)
        .unwrap()
        .members;
    let run = || blend(&body, Blend::Round, &edges, &[0.8], &[], Corners::Filled);
    #[cfg(feature = "profile")]
    let (result, profiles) = solidcore_ops::session::profiled(run);
    #[cfg(not(feature = "profile"))]
    let result = run();
    let result = result.unwrap();
    #[cfg(feature = "profile")]
    for call in profiles {
        let certificates: u64 = call
            .profile
            .summary
            .iter()
            .filter(|s| s.name == "blend::certificate::gn_certify_span")
            .map(|s| s.count)
            .sum();
        assert_eq!(
            certificates, 0,
            "circular spines need no generic span certificates"
        );
    }
    assert!(result.dropped.iter().all(|dropped| !dropped));
    assert!(body.is_manifold_solid().unwrap());
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(body.solid_count().unwrap(), 1);
    // At z=0.1 the rounded rims are at radii 22.4573 and 37.5427;
    // the notch's radius is 1.1127. The boss and notch roof stay intact.
    for (inside, outside) in [
        ([-37.4, 0.0, 0.1], [-37.8, 0.0, 0.1]),
        ([-22.6, 0.0, 0.1], [-22.3, 0.0, 0.1]),
        ([0.0, 36.8, 0.1], [0.0, 37.2, 0.1]),
        ([0.0, 37.35, 3.1], [0.0, 37.35, 2.9]),
    ] {
        assert_eq!(
            body.classify_point(inside).unwrap(),
            solidcore_ops::measure::PointClass::Inside,
            "{inside:?}"
        );
        assert_eq!(
            body.classify_point(outside).unwrap(),
            solidcore_ops::measure::PointClass::Outside,
            "{outside:?}"
        );
    }
    assert_eq!(
        body.classify_point([29.984954243751982, 0.95001, -0.95])
            .unwrap(),
        solidcore_ops::measure::PointClass::Inside
    );
    // Meridian-area and circle-intersection integration, independently derived in
    // finding `acid1-half-torus-flat-rim-round`.
    let expected = 18892.19338975647;
    let actual = body.volume(1e-10).unwrap();
    assert!(rel(actual, expected) < 1e-8, "{actual} vs {expected}");
}

/// The volume a round of radius `r` (`chamfer: false`) or a chamfer of distance `r` takes off
/// one rim of the upper half of a torus (ring radius `a`, tube radius `b`) cut by the plane
/// through its axis' middle: the outer rim for `side` 1, the inner for -1. The blend is the
/// revolved meridian blend of the tube's circle and the cut line, which meet square.
///
/// The round is fixed by where the circle's and the line's offsets by `r` meet, the centre
/// (x, r) with |x - a| = sqrt((b - r)^2 - r^2): the circle about it.
///
/// The chamfer's distance is measured on each face, as the straight line from the rim to its
/// foot: `r` along the line from the rim, to `(rim - side r, 0)`, and the chord `r` round the
/// tube's circle, a turn of `t = 2 asin(r / 2b)`, to `(a + side b cos t, b sin t)`. The chamfer joins the two feet, a straight line
/// in the meridian.
///
/// By Pappus, the volume is 2 pi times the first moment about the axis of the region between
/// the blend and the corner, integrated over z (the substitution z = h (1 - cos t) / 2 takes
/// the square roots' ends smoothly).
fn half_torus_rim_blend_takes(a: f64, b: f64, r: f64, side: f64, chamfer: bool) -> f64 {
    let x = a + side * (det::powi(b - r, 2) - r * r).sqrt();
    let turn = 2.0 * det::asin(r / (2.0 * b));
    let (start, foot) = if chamfer {
        (
            a + side * b - side * r,
            [a + side * b * det::cos(turn), b * det::sin(turn)],
        )
    } else {
        (x, [a + (x - a) * b / (b - r), r * b / (b - r)])
    };
    let n = 20_000;
    let mut moment = 0.0;
    for i in 0..n {
        let t = (f64::from(i) + 0.5) * PI / f64::from(n);
        let z = foot[1] * (1.0 - det::cos(t)) / 2.0;
        let dz = foot[1] * det::sin(t) / 2.0 * PI / f64::from(n);
        let tube = a + side * (b * b - z * z).sqrt();
        let blend = if chamfer {
            start + (foot[0] - start) * z / foot[1]
        } else {
            x + side * (r * r - det::powi(z - r, 2)).max(0.0).sqrt()
        };
        moment += (tube * tube - blend * blend).abs() / 2.0 * dz;
    }
    2.0 * PI * moment
}

/// #18270: a round or a chamfer of both rims of a half torus's flat face took minutes on a
/// Ø300 / Ø80 ring and did not finish at Ø3000 / Ø800 or on the Ø1000 / Ø1 ring, the time
/// growing with the edges' length in tolerances; the rims are circles, so the blend is exact
/// (#19190). Each ring is the issue's (blend size 0.05 x the tube's diameter) and takes the
/// closed-form volume.
#[test]
fn both_flat_face_rims_of_a_large_half_torus_blend_to_their_closed_forms() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::revolve;
    use solidcore_ops::BooleanOp;

    all_fixes();
    for (a, b) in [(150.0, 40.0), (1500.0, 400.0), (500.0, 0.5)] {
        let r = 0.1 * b;
        for kind in [Blend::Round, Blend::Chamfer] {
            let ring = revolve(
                &[Curve::Arc {
                    center: [a, 0.0, 0.0],
                    axis: [0.0, -1.0, 0.0],
                    reference: [1.0, 0.0, 0.0],
                    radius: b,
                    start: 0.0,
                    end: 2.0 * PI,
                }],
                [0.0; 3],
                [0.0, 0.0, 1.0],
                2.0 * PI,
                true,
            )
            .unwrap();
            let reach = a + b + 1.0;
            let below = make_box(
                [-reach, -reach, -b - 1.0],
                [2.0 * reach, 2.0 * reach, b + 1.0],
            )
            .unwrap();
            let body = boolean(ring, below, BooleanOp::Subtract).unwrap().unwrap();
            let picks: Vec<_> = [[0.0, -(a + b), 0.0], [0.0, -(a - b), 0.0]]
                .into_iter()
                .map(|point| nearest_edge(&body, point))
                .collect();
            let edges = tangent_chain(&body, None, &picks, &[], 2.0 * PI / 180.0)
                .unwrap()
                .members;
            let result = blend(&body, kind, &edges, &[r], &[], Corners::Filled).unwrap();
            assert!(result.dropped.iter().all(|dropped| !dropped));
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{}", report.text);
            assert_eq!(body.solid_count().unwrap(), 1);
            let chamfer = kind == Blend::Chamfer;
            let expected = PI * PI * a * b * b
                - half_torus_rim_blend_takes(a, b, r, 1.0, chamfer)
                - half_torus_rim_blend_takes(a, b, r, -1.0, chamfer);
            let actual = volume(&body);
            assert!(
                rel(actual, expected) < 1e-6,
                "{kind:?} a {a} b {b}: {actual} vs {expected}"
            );
        }
    }
}

/// #19689 (stress corpus S9875): the upper half of a torus (ring radius 1.8, tube radius 0.6)
/// with a R0.07 notch 0.3 deep centred on the outer rim of its flat face, `gap` from the
/// torus's seam (the meridian at angle 0) to the notch's nearest side, both loops of the flat
/// face rounded r 0.084 with their tangent chain. The seam splits the outer rim at (2.4, 0, 0)
/// and leaves a piece of the rim `gap` long between the seam and the notch; below
/// gap* = 2.4 sin(phi) - 0.07 = 0.0567020 (phi from the triangle of sides 2.4, 2.3091169 and
/// 0.154: the axis, the outer round's plane rail and the notch round's) the corner at the notch
/// lies past the seam, on the next piece's rail, and the round failed ("Unable to Trim Rail
/// Curve"). The blend now turns the torus's seam into the widest gap the chain's arcs leave
/// (the notch) first, so every gap builds. The sweep runs across gap*, and the far case puts
/// the notch a quarter turn from the seam.
///
/// The body is the same solid turned about the axis for every gap, so each result is the same
/// volume (up to rounding); and by parts:
/// - the half torus, pi^2 1.8 0.6^2 = 6.3955037;
/// - less the notch, the disc's part inside the tube, under min(0.3, the tube's height), by
///   quadrature: 0.0013302 (6.3941735 unrounded);
/// - less the inner rim's round, the whole turn by Pappus ([`half_torus_rim_blend_takes`]):
///   0.0148199;
/// - less the outer rim's round over the rim's 2 pi - 2 beta, 2 beta = 4 asin(0.07 / 4.8) =
///   0.0583354 the angle the notch's chord takes off it: 0.0286071;
/// - less the notch's round: the plane and the notch's wall meet square, the section
///   r^2 (1 - pi/4) = 1.51433e-3 outside the wall with its centroid
///   0.07 + r (10 - 3 pi) / (12 - 3 pi) = 0.0886671 from the notch's axis, over the notch arc's
///   2 acos(0.07 / 4.8) = 3.1124250 rad inside the rim: 0.0004183.
///
/// V = 6.3503282. At each of the notch's two corners the rounds' sweeps, ended at the vertices'
/// sections, differ from the corner's own volume only within the larger setback s = r of the
/// vertex along each edge (the plane rails cross 0.0568 along the rim and 0.0450 along the
/// notch's arc from it): at most 2 (`a_rim` + `a_notch`) 2 s a corner, `a_rim` the outer round's
/// section (1.93174e-3) and `a_notch` the notch round's.
#[test]
fn a_half_torus_s_flat_rim_notched_beside_its_seam_rounds_at_every_gap() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::revolve;
    use solidcore_ops::BooleanOp;

    all_fixes();
    let (ring, tube, notch_r, depth, r) = (1.8, 0.6, 0.07, 0.3, 0.084);
    let rim = ring + tube;
    let height = |rho: f64| (tube * tube - det::powi(rho - ring, 2)).max(0.0).sqrt();
    // the notch's volume: the disc about (rim, 0) in polar coordinates about its centre
    let notch = {
        let (nt, ns) = (2000, 400);
        let mut v = 0.0;
        for i in 0..nt {
            let t = (f64::from(i) + 0.5) * 2.0 * PI / f64::from(nt);
            for j in 0..ns {
                let s = (f64::from(j) + 0.5) * notch_r / f64::from(ns);
                let (x, y) = (rim + s * det::cos(t), s * det::sin(t));
                let rho = (x * x + y * y).sqrt();
                v += height(rho).min(depth) * s;
            }
        }
        v * (2.0 * PI / f64::from(nt)) * (notch_r / f64::from(ns))
    };
    // the outer round's section area, as `half_torus_rim_blend_takes` integrates its moment
    let rim_area = {
        let x = ring + (det::powi(tube - r, 2) - r * r).sqrt();
        let foot_z = r * tube / (tube - r);
        let n = 20_000;
        let mut area = 0.0;
        for i in 0..n {
            let t = (f64::from(i) + 0.5) * PI / f64::from(n);
            let z = foot_z * (1.0 - det::cos(t)) / 2.0;
            let dz = foot_z * det::sin(t) / 2.0 * PI / f64::from(n);
            let outer = ring + (tube * tube - z * z).sqrt();
            let blend = x + (r * r - det::powi(z - r, 2)).max(0.0).sqrt();
            area += (outer - blend).abs() * dz;
        }
        area
    };
    let chord = 4.0 * det::asin(notch_r / (2.0 * rim));
    let notch_arc = 2.0 * det::acos(notch_r / (2.0 * rim));
    let notch_section = r * r * (1.0 - PI / 4.0);
    let notch_centroid = notch_r + r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let expected = PI * PI * ring * tube * tube
        - notch
        - half_torus_rim_blend_takes(ring, tube, r, -1.0, false)
        - half_torus_rim_blend_takes(ring, tube, r, 1.0, false) * (2.0 * PI - chord) / (2.0 * PI)
        - notch_section * notch_centroid * notch_arc;
    let corners = 2.0 * (2.0 * (rim_area + notch_section) * 2.0 * r);
    assert!((expected - 6.3503282).abs() < 5e-7, "{expected}");
    assert!((corners - 2.3157e-3).abs() < 1e-6, "{corners}");
    let gap_star = 0.056_702;
    let mut volumes = Vec::new();
    for gap in [
        9e-5,
        0.01,
        0.05,
        gap_star - 1e-3,
        gap_star + 1e-3,
        0.065,
        0.1,
        2.33,
    ] {
        let ring_body = revolve(
            &[Curve::Arc {
                center: [ring, 0.0, 0.0],
                axis: [0.0, -1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
                radius: tube,
                start: 0.0,
                end: 2.0 * PI,
            }],
            [0.0; 3],
            [0.0, 0.0, 1.0],
            2.0 * PI,
            true,
        )
        .unwrap();
        let below = make_box([-3.4, -3.4, -1.6], [6.8, 6.8, 1.6]).unwrap();
        let half = boolean(ring_body, below, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        // the notch's centre on the rim, its nearest side `gap` from the seam's plane y = 0
        let phi = det::asin((gap + notch_r) / rim);
        let (c, s) = (det::cos(phi), det::sin(phi));
        let cutter = make_cylinder([rim * c, rim * s, 0.0], notch_r, depth).unwrap();
        let body = boolean(half, cutter, BooleanOp::Subtract).unwrap().unwrap();
        let picks: Vec<_> = [
            [0.0, -(ring - tube), 0.0],
            [0.0, -rim, 0.0],
            [(rim - notch_r) * c, (rim - notch_r) * s, 0.0],
        ]
        .into_iter()
        .map(|point| nearest_edge(&body, point))
        .collect();
        let edges = tangent_chain(&body, None, &picks, &[], 2.0 * PI / 180.0)
            .unwrap()
            .members;
        let result = blend(&body, Blend::Round, &edges, &[r], &[], Corners::Filled);
        let result = result.unwrap_or_else(|e| panic!("gap {gap}: {e:?}"));
        assert!(result.dropped.iter().all(|dropped| !dropped), "gap {gap}");
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "gap {gap}: {}", report.text);
        assert_eq!(body.solid_count().unwrap(), 1, "gap {gap}");
        let actual = volume(&body);
        assert!(
            (actual - expected).abs() <= corners,
            "gap {gap}: {actual} vs {expected} +/- {corners}"
        );
        volumes.push((gap, actual));
    }
    // the same solid turned about the axis
    let (_, first) = volumes[0];
    for &(gap, v) in &volumes {
        assert!(rel(v, first) < 1e-7, "gap {gap}: {v} vs {first}");
    }
}

/// A short seam piece joined (#19691) in the same call as a round that overflows and goes
/// first: `dropped` is one flag per asked edge, in the asked order (review of #25385). The
/// 20 mm cube at the origin with an r4 boss 3 high on its top face about (12, 12), notched by an
/// r0.5 cylinder 2 deep whose nearer side is 0.1 below the boss's seam (the plane y = 12 on its
/// +x side, as `make_cylinder` makes it). Asked in this order: the boss's top rim from the seam
/// to the notch (0.1 long), the rest of the rim and the notch's top arc at r0.3 (the 0.1 piece
/// is shorter than 0.3, so the seam is moved off it and the two rim pieces are joined: five
/// picks for six edges), then the cube's corner at the origin: R21 on its x edge, R5 on its y
/// and z edges.
///
/// - The R21 overflows its faces and goes first: its circle about (y, z) = (21, 21) meets
///   y = 0 and z = 0 only past the cube, so it takes both faces whole
///   (`round_wider_than_its_faces` in SolidCraft's `crates/kernel/src/tests.rs`), and with
///   them the y edge (on z = 0) and the z edge (on y = 0): those two are dropped, nothing else
///   is. The boss
///   lies inside that circle (its farthest point, (y, z) = (8, 23), is 13.2 from the centre),
///   so its rounds are untouched by the corner's.
/// - Volume: the corner's 20 (integral from 1 to sqrt(440) of (sqrt(441 - u^2) - 1) du) =
///   6107.529370, plus what the boss adds with its own rounds, the same boss blended on the
///   plain cube less the cube's 8000 (the two blends are disjoint).
///
/// Taking the overflowing rounds first counted `dropped` by the picks' places, which the join
/// shifts by one: it flagged the R21 edge and the y edge, [F, F, F, T, T, F], on a valid body.
/// The flags are now mapped back to the asked edges: exactly the y and z edges, and the 0.1
/// piece joined into the rest of the rim reports `false`.
#[test]
fn a_seam_piece_joined_beside_an_overflowing_corner_drops_the_asked_edges() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;

    all_fixes();
    let (cx, cy, rad, notch_r, gap, r) = (12.0, 12.0, 4.0, 0.5, 0.1, 0.3);
    let phi = -det::asin((gap + notch_r) / rad);
    let (c, s) = (det::cos(phi), det::sin(phi));
    let notched_boss = |body: Body| {
        let boss = make_cylinder([cx, cy, 20.0], rad, 3.0).unwrap();
        let body = boolean(body, boss, BooleanOp::Union).unwrap().unwrap();
        let notch = make_cylinder([cx + rad * c, cy + rad * s, 21.0], notch_r, 3.0).unwrap();
        let body = boolean(body, notch, BooleanOp::Subtract).unwrap().unwrap();
        let half = -gap / rad / 2.0;
        let points = [
            [cx + rad * det::cos(half), cy + rad * det::sin(half), 23.0],
            [cx - rad, cy, 23.0],
            [cx + (rad - notch_r) * c, cy + (rad - notch_r) * s, 23.0],
        ];
        (body, points)
    };
    let cube = || make_box([0.0; 3], [20.0, 20.0, 20.0]).unwrap();
    // the boss's own rounds, on the plain cube
    let (alone, points) = notched_boss(cube());
    let edges: Vec<usize> = points.iter().map(|&p| nearest_edge(&alone, p)).collect();
    let made = blend(&alone, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, [false; 3]);
    let boss_adds = volume(&alone) - 8000.0;
    let f = |u: f64| 0.5 * (u * (441.0 - u * u).sqrt() + 441.0 * det::asin(u / 21.0));
    let w = 440.0_f64.sqrt();
    let corner = 20.0 * (f(w) - f(1.0) - (w - 1.0));
    assert!((corner - 6_107.529_370).abs() < 1e-6, "{corner}");
    let expected = corner + boss_adds;
    // both in one call
    let (body, points) = notched_boss(cube());
    let mut at = points.to_vec();
    at.extend([[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]]);
    let edges: Vec<usize> = at.iter().map(|&p| nearest_edge(&body, p)).collect();
    let sizes = [r, r, r, 21.0, 5.0, 5.0];
    let made = blend(&body, Blend::Round, &edges, &sizes, &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, [false, false, false, false, true, true]);
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(body.solid_count().unwrap(), 1);
    let v = volume(&body);
    assert!(rel(v, expected) < 1e-9, "{v} vs {expected}");
}

/// A revolved r8 corner, clipped on x = +/-10. Its torus support must survive the
/// round's definition record and reload, including the partial generator's parameters.
#[test]
fn a_round_on_a_revolved_torus_end_edge_survives_reload() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::revolve;
    use solidcore_ops::BooleanOp;

    all_fixes();
    let radial = [-3.0_f64.sqrt() / 2.0, 0.5, 0.0];
    let at = |rho: f64, z: f64| [radial[0] * rho, radial[1] * rho, z];
    let profile = [
        Curve::Line {
            start: at(39.4, 8.8),
            end: at(20.0, 8.8),
        },
        Curve::Line {
            start: at(20.0, 8.8),
            end: at(20.0, 4.0),
        },
        Curve::Line {
            start: at(20.0, 4.0),
            end: at(41.0, 4.0),
        },
        Curve::Arc {
            center: at(33.0, 4.0),
            axis: [radial[1], -radial[0], 0.0],
            reference: radial,
            radius: 8.0,
            start: 0.0,
            end: det::asin(0.6_f64),
        },
    ];
    // Independent torus/plane/canal flux integration with div(x+10,0,0)=1.
    // The ball centres are (-10+r, sqrt((33+(8-r)cos(t))^2-(-10+r)^2),
    // 4+(8-r)sin(t)); the canal is trimmed on z=4 and z=8.8. Integrating
    // its circular sections analytically and the remaining t integral numerically
    // gives these values, stable to 1e-10 mm^3 from 8192 to 32768 panels.
    for (radius, expected) in [(1.0, 2009.800477555554), (0.5, 2010.294917895084)] {
        let ring = revolve(&profile, [0.0; 3], [0.0, 0.0, -1.0], 2.0 * PI / 3.0, true).unwrap();
        let clip = make_box([-10.0, 0.0, -10.0], [20.0, 50.0, 30.0]).unwrap();
        let body = boolean(ring, clip, BooleanOp::Intersect).unwrap().unwrap();
        let rho = 33.0 + (64.0_f64 - 2.5 * 2.5).sqrt();
        // This point is on the exact torus/plane intersection. The boolean's edge
        // is its fitted intersection curve, so select it by distance rather than
        // requiring the point to lie on that approximation to 1e-9 mm.
        let point = [-10.0, (rho * rho - 100.0).sqrt(), 6.5];
        let selected = nearest_edge(&body, point);
        blend(
            &body,
            Blend::Round,
            &[selected],
            &[radius],
            &[],
            Corners::Filled,
        )
        .unwrap();
        // Reopen the saved definition, rather than measuring only the live result.
        let (record, _) = body.to_record().unwrap();
        let (reopened, _) = Body::from_record(&record, true).unwrap();
        assert!(reopened.is_manifold_solid().unwrap());
        let report = reopened.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r{radius}: {}", report.text);
        let actual = volume(&reopened);
        assert!(
            (actual - expected).abs() < 1e-4,
            "r{radius}: {actual} vs {expected}"
        );
    }
}

/// A closed section in the plane x = `x` about (0, 20): 12 cubic Bezier pieces through the
/// points of the circle of radius `r` at every 30 degrees from `phase`. The end tangents
/// are the circle's, a third of the piece's chord long, times `1 + skew` after every third
/// joint from the first and `1 - skew` before it, and the reverse at the joint after: two
/// pieces join with one tangent direction, at speeds `skew` apart.
fn bezier_circle(x: f64, r: f64, phase: f64, skew: f64) -> Vec<Curve> {
    let at = |i: u32| {
        let t = phase + std::f64::consts::TAU * f64::from(i % 12) / 12.0;
        let sign = match i % 3 {
            1 => 1.0,
            2 => -1.0,
            _ => 0.0,
        };
        (
            Vec3::new(x, r * det::sin(t), 20.0 - r * det::cos(t)),
            Vec3::new(0.0, det::cos(t), det::sin(t)),
            skew * sign,
        )
    };
    (0..12)
        .map(|i| {
            let ((p0, t0, k0), (p3, t3, k3)) = (at(i), at(i + 1));
            let third = p0.distance(p3) / 3.0;
            let p1 = p0 + t0 * (third * (1.0 + k0));
            let p2 = p3 - t3 * (third * (1.0 - k3));
            Curve::Nurbs {
                degree: 3,
                points: [p0, p1, p2, p3].map(|p| [p.x, p.y, p.z, 1.0]).to_vec(),
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            }
        })
        .collect()
}

/// A round on the end rim of a ruled loft whose one side face is G1 only to about 1e-10
/// rad at its knot lines (tangency-labs/solidcraft#15858). The loft runs from a circle of
/// radius 15 to one of radius 20 turned 0.01 rad, each 12 Bezier pieces that join with one
/// tangent direction. The first circle's pieces join at equal speeds and the second's at
/// speeds 1e-7 apart, and the two sections' tangents at a joint are 0.01 rad apart, so the
/// ruled face's derivative along the section, `(1 - u) a0 T0 + u a1 T1` before a joint and
/// `(1 - u) b0 T0 + u b1 T1` after it, turns the face's normal there. The round's stations
/// on those lines were solved on the pieces after and before them, a jump apart, and the
/// round did not close on itself (`NotSolid`; with the issue's own sections, where the jump
/// is 4e-10 rad, a station's feet did not converge).
///
/// The round must build. What it removes is the cone's round: the section between the end
/// plane and a wall 85.236 degrees from it (the wall leans atan(5 / 60)),
/// `r^2 (cot(alpha / 2) - (pi - alpha) / 2)` = 1.0393 for r = 2, swept round at its
/// centroid's radius, 19.46: 127.1.
#[test]
fn a_round_runs_over_knot_lines_where_a_loft_face_s_normal_turns() {
    all_fixes();
    let sections = [
        bezier_circle(-30.0, 15.0, 0.0, 0.0),
        bezier_circle(30.0, 20.0, 0.01, 1.0e-7),
    ];
    let b = solidcore_ops::sweep::loft(&sections, 1, true).unwrap();
    let before = volume(&b);
    let rim = edge_at(
        &b,
        [30.0, 20.0 * det::sin(0.01), 20.0 - 20.0 * det::cos(0.01)],
    );
    let made = blend(&b, Blend::Round, &[rim], &[2.0], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false]);
    let removed = before - volume(&b);
    assert!((removed - 127.1).abs() < 1.0, "removed {removed}");
}

/// The ruled loft from the rhombus with half-diagonals (`a0`, `b0`) along x and y at z = 0 to
/// the one with (`a1`, `b1`) at z = `h`, and the round of its crease in the plane y = 0 on
/// the x > 0 side. The side face in x, y >= 0 is the bilinear patch
/// `S(u, v) = (a (1 - u), b u, h v)` with `a = a0 + (a1 - a0) v` and `b = b0 + (b1 - b0) v`;
/// its neighbour across the crease (u = 0) is its mirror image in y = 0. The two are planes
/// when `a1 / a0 = b1 / b0` and twisted otherwise.
#[derive(Clone, Copy)]
struct RhombusLoft {
    a0: f64,
    b0: f64,
    a1: f64,
    b1: f64,
    h: f64,
}

/// A station of [`RhombusLoft`]'s round: the rail's `u`, the ball's centre and its derivative
/// along the height parameter, and the face's unit normal at the contact and its derivative.
struct CreaseStation {
    u: f64,
    centre: [f64; 3],
    centre_dv: [f64; 3],
    normal: [f64; 3],
    normal_dv: [f64; 3],
}

impl RhombusLoft {
    fn body(self) -> Body {
        let section = |a: f64, b: f64, z: f64| -> Vec<Curve> {
            let p = [[a, 0.0, z], [0.0, b, z], [-a, 0.0, z], [0.0, -b, z]];
            (0..4)
                .map(|i| Curve::Line {
                    start: p[i],
                    end: p[(i + 1) % 4],
                })
                .collect()
        };
        let sections = [
            section(self.a0, self.b0, 0.0),
            section(self.a1, self.b1, self.h),
        ];
        solidcore_ops::sweep::loft(&sections, 1, true).unwrap()
    }

    /// The half-diagonals at the height parameter `v`.
    fn half(self, v: f64) -> (f64, f64) {
        (
            self.a0 + (self.a1 - self.a0) * v,
            self.b0 + (self.b1 - self.b0) * v,
        )
    }

    /// The face's outward normal `S_u x S_v` at (u, v), its length, and the unit normal's
    /// derivatives along u and v.
    fn normal(self, u: f64, v: f64) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let (da, db, h) = (self.a1 - self.a0, self.b1 - self.b0, self.h);
        let (a, b) = self.half(v);
        let big = [b * h, a * h, -a * db * u - b * da * (1.0 - u)];
        let length = (big[0] * big[0] + big[1] * big[1] + big[2] * big[2]).sqrt();
        let n = big.map(|c| c / length);
        // the derivative of a unit vector: the part of the derivative square to it
        let unit_d = |d: [f64; 3]| {
            let along = n[0] * d[0] + n[1] * d[1] + n[2] * d[2];
            [0, 1, 2].map(|i| (d[i] - n[i] * along) / length)
        };
        (
            n,
            unit_d([0.0, 0.0, b * da - a * db]),
            unit_d([db * h, da * h, -da * db]),
        )
    }

    /// The round's station at the height parameter `v`. The ball of radius `r` on both faces
    /// has its centre `m = S - r n` in the mirror plane: the rail's u is the root of
    /// `b u - r n_y = 0`, by Newton's method from the flat estimate `r / b`.
    fn station(self, r: f64, v: f64) -> CreaseStation {
        let (da, db, h) = (self.a1 - self.a0, self.b1 - self.b0, self.h);
        let (a, b) = self.half(v);
        let mut u = r / b;
        for _ in 0..60 {
            let (n, n_du, _) = self.normal(u, v);
            let step = (b * u - r * n[1]) / (b - r * n_du[1]);
            u -= step;
            if step.abs() < 1e-15 {
                break;
            }
        }
        let (n, n_du, n_dv) = self.normal(u, v);
        // the rail's u along v, from the root's equation
        let u_dv = -(db * u - r * n_dv[1]) / (b - r * n_du[1]);
        let point = [a * (1.0 - u), b * u, h * v];
        let point_dv = [-a * u_dv + da * (1.0 - u), b * u_dv + db * u, h];
        let normal_dv = [0, 1, 2].map(|i| n_du[i] * u_dv + n_dv[i]);
        CreaseStation {
            u,
            centre: [0, 1, 2].map(|i| point[i] - r * n[i]),
            centre_dv: [0, 1, 2].map(|i| point_dv[i] - r * normal_dv[i]),
            normal: n,
            normal_dv,
        }
    }

    /// The round's surface at the station `v` and the fraction `sigma` of its half angle:
    /// the canal surface `X = m + r d`, `d = cos(phi) e + sin(phi) y`, `phi = sigma phi0`,
    /// where `sin(phi0) = n_y` and `e` is the unit vector of `(n_x, 0, n_z)` (the contacts
    /// are at `phi = +-phi0`; `m'` is square to both contact normals, so to `e` and y).
    /// Returns `X`'s height and `x d_x r J phi0`, the flux of `F = (x, 0, 0)` through the
    /// surface per unit of v and sigma: `X_v x X_phi = r J d` with
    /// `J = |m'| + r cos(phi) (e' . m' / |m'|)`.
    fn canal(self, r: f64, v: f64, sigma: f64) -> (f64, f64) {
        let s = self.station(r, v);
        let (n, dn, m, dm) = (s.normal, s.normal_dv, s.centre, s.centre_dv);
        let c = n[0].hypot(n[2]);
        let phi0 = n[1].asin();
        let e = [n[0] / c, n[2] / c];
        let along = e[0] * dn[0] + e[1] * dn[2];
        let e_dv = [(dn[0] - e[0] * along) / c, (dn[2] - e[1] * along) / c];
        let speed = dm[0].hypot(dm[2]);
        let phi = sigma * phi0;
        let d_x = phi.cos() * e[0];
        let x = m[0] + r * d_x;
        let z = m[2] + r * phi.cos() * e[1];
        let jacobian = speed + r * phi.cos() * (e_dv[0] * dm[0] + e_dv[1] * dm[2]) / speed;
        (z, x * d_x * r * jacobian * phi0)
    }

    /// What the round of radius `r` removes: the region between the two faces' strips from
    /// the crease to the rails, the canal surface and the planes z = 0 and z = h. By the
    /// divergence theorem with `F = (x, 0, 0)` (no flux through the two planes), it is the
    /// flux out through the two strips, `2 h int a b (u_r - u_r^2 / 2) dv` over v in
    /// [0, 1] (`x N_x = a (1 - u) b h` over u up to the rail), less the flux through the
    /// canal surface between the planes: twice the integral of [`Self::canal`]'s second
    /// value over sigma in [0, 1] and v between the roots of `X_z = 0` and `X_z = h` (the
    /// bilinear patch runs on past v in [0, 1], and the canal surface with it). Each
    /// integral by a 40-point Gauss-Legendre rule (80 points give the same 12 digits).
    fn round_removes(self, r: f64) -> f64 {
        let strips = 2.0
            * self.h
            * gauss(
                &|v| {
                    let (a, b) = self.half(v);
                    let u = self.station(r, v).u;
                    a * b * (u - 0.5 * u * u)
                },
                0.0,
                1.0,
                40,
                1,
            );
        // where the canal surface's line at `sigma` crosses the height z, from `v`
        let crossing = |sigma: f64, z: f64, mut v: f64| {
            for _ in 0..80 {
                let slope =
                    (self.canal(r, v + 1e-6, sigma).0 - self.canal(r, v - 1e-6, sigma).0) / 2e-6;
                let step = (self.canal(r, v, sigma).0 - z) / slope;
                v -= step;
                if step.abs() < 1e-15 {
                    break;
                }
            }
            v
        };
        let canal = gauss(
            &|sigma| {
                let (v0, v1) = (crossing(sigma, 0.0, 0.0), crossing(sigma, self.h, 1.0));
                gauss(&|v| self.canal(r, v, sigma).1, v0, v1, 40, 1)
            },
            0.0,
            1.0,
            40,
            1,
        );
        strips - 2.0 * canal
    }
}

/// #30537: a round on the crease between two twisted faces of a ruled loft. The loft runs
/// from the rhombus with half-diagonals (40, 20) at z = 0 to the square with (10, 10) at
/// z = 30, so its side faces are bilinear patches, not planes, and the crease in y = 0 runs
/// from (40, 0, 0) to (10, 0, 30). Continued past the square the two faces of the crease
/// become tangent to each other on the line x = 0, z = 40, where their rulings converge.
/// The round's trace ran on past the edge's end over the faces' continuations (it does, to
/// reach the faces that end the round), came to that line, where the round's two contacts
/// become one point and the offsets' intersection branches, and went on along the other
/// branch: the surface then had a point section between its ends, off one rail by 3.8e-5,
/// which the skin refused. The round failed at every radius (the surface was not made).
/// Upside down (the square at z = 0) the line lies before the edge's start, on the
/// extension back from it.
///
/// Expected: the round builds at 0.1, 0.75 and 3 as one face on a valid body, (7, 15, 10)
/// after (6, 12, 8). What it removes is [`RhombusLoft::round_removes`] (0.126857, 7.196185
/// and 118.542085 of 24 000; the same upside down, by symmetry), within the round's
/// tolerance of 4e-5 over its face, whose section is less than half a circle and which is
/// as long as the crease, sqrt(1800): `4e-5 pi r sqrt(1800)`, 5.3e-4, 4.0e-3 and 1.6e-2. The
/// integration is checked on the loft to the rhombus (10, 5), whose faces are planes with
/// the normals (1, +-2, 1) / sqrt(6), an angle theta = acos(-1 / 3) apart: its round
/// removes the prism `r^2 (tan(theta / 2) - theta / 2) sqrt(1800)`, cut by two parallel
/// planes. The round is tangent to both faces along its rails: sampled at 101 points, each
/// rail lies within 4e-5 of its face (measured along the face's normal from the face's
/// point with the same x and z), the round's surface passes within 4e-5 of it, and the
/// round's normal there is the face's within `2 * 4e-5 / r` (a rail the tolerance off the
/// exact contact along the face turns the canal surface's normal by `4e-5 / r`).
#[test]
fn a_round_on_the_crease_between_two_twisted_loft_faces_ends_its_trace_where_it_closes_up() {
    use solidcore_ops::face_surface::FaceSurface;
    use solidcore_ops::query::Query;
    const TOL: f64 = 4e-5;
    all_fixes();

    let planar = RhombusLoft {
        a0: 40.0,
        b0: 20.0,
        a1: 10.0,
        b1: 5.0,
        h: 30.0,
    };
    let theta = (-1.0_f64 / 3.0).acos();
    let prism = 0.75 * 0.75 * ((0.5 * theta).tan() - 0.5 * theta) * 1800.0_f64.sqrt();
    assert!(
        (planar.round_removes(0.75) - prism).abs() < 1e-9,
        "{} {prism}",
        planar.round_removes(0.75)
    );

    let twisted = RhombusLoft {
        a0: 40.0,
        b0: 20.0,
        a1: 10.0,
        b1: 10.0,
        h: 30.0,
    };
    let upside_down = RhombusLoft {
        a0: 10.0,
        b0: 10.0,
        a1: 40.0,
        b1: 20.0,
        h: 30.0,
    };
    let rows = [
        ("twisted", twisted, 0.1),
        ("twisted", twisted, 0.75),
        ("twisted", twisted, 3.0),
        ("upside down", upside_down, 0.1),
        ("upside down", upside_down, 0.75),
        ("upside down", upside_down, 3.0),
    ];
    for (name, loft, r) in rows {
        let b = loft.body();
        let before = b.volume(1e-10).unwrap();
        assert!(rel(before, 24_000.0) < 1e-12, "{name} r {r}: {before}");
        let (a_mid, _) = loft.half(0.5);
        let crease = edge_at(&b, [a_mid, 0.0, 0.5 * loft.h]);
        let made = blend(&b, Blend::Round, &[crease], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{name} r {r}: {e:?}"));
        assert_eq!(made.dropped, vec![false], "{name} r {r}");
        assert_eq!(made.made.len(), 1, "{name} r {r}: {:?}", made.made);
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{name} r {r}: {}", report.text);
        assert_eq!(b.counts().unwrap(), [7, 15, 10], "{name} r {r}");

        let removed = before - b.volume(1e-10).unwrap();
        let want = loft.round_removes(r);
        let allowed = TOL * PI * r * 1800.0_f64.sqrt();
        assert!(
            (removed - want).abs() < allowed,
            "{name} r {r}: removed {removed:.9}, {want:.9} within {allowed:.1e}"
        );

        let (record, _) = b.to_record().unwrap();
        let query = Query::new(&record);
        let round = FaceSurface::of(&record, made.made[0]).unwrap();
        let middle = round.domain().map(|d| 0.5 * (d[0] + d[1]));
        let mut rails = 0;
        for e in 0..record.edges.len() {
            if !query.edge_faces(e).contains(&made.made[0]) {
                continue;
            }
            let [t0, t1] = query.edge_interval(e).unwrap();
            let height = |t: f64| query.edge_at(e, t).unwrap().0.z;
            if (height(t1) - height(t0)).abs() < 0.5 * loft.h {
                // one of the round's two arcs on the end planes
                continue;
            }
            rails += 1;
            for i in 0..=100 {
                let (p, _) = query
                    .edge_at(e, t0 + (t1 - t0) * f64::from(i) / 100.0)
                    .unwrap();
                // the face's point with the rail point's x and z, and its normal there (the
                // face in y < 0 is the mirror image)
                let v = p.z / loft.h;
                let (a, half_b) = loft.half(v);
                let u = 1.0 - p.x / a;
                let (n, _, _) = loft.normal(u, v);
                let off_face = (p.y.abs() - half_b * u) * n[1];
                assert!(
                    off_face.abs() < TOL,
                    "{name} r {r}: the rail (edge {e}) is {off_face:e} off its face at {p:?}"
                );
                let on_round = round.closest_point([p.x, p.y, p.z], middle).unwrap();
                assert!(
                    on_round.distance < TOL,
                    "{name} r {r}: the round is {:e} off its rail (edge {e}) at {p:?}",
                    on_round.distance
                );
                let face_normal = [n[0], n[1] * p.y.signum(), n[2]];
                let m = round.normal(on_round.uv).unwrap();
                let cross = [
                    m[1] * face_normal[2] - m[2] * face_normal[1],
                    m[2] * face_normal[0] - m[0] * face_normal[2],
                    m[0] * face_normal[1] - m[1] * face_normal[0],
                ];
                let dot = m[0] * face_normal[0] + m[1] * face_normal[1] + m[2] * face_normal[2];
                let kink = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2])
                    .sqrt()
                    .atan2(dot.abs());
                assert!(
                    kink < 2.0 * TOL / r,
                    "{name} r {r}: the round meets its face at {kink:e} rad on edge {e} at {p:?}"
                );
            }
        }
        assert_eq!(rails, 2, "{name} r {r}");
    }
}

/// A slot of width 9, its arc centres 20 apart along y, in the plane z = `z` with its centre
/// line at x = `x`: the arc about y = 10, the side x - 4.5, the arc about y = -10, the side
/// x + 4.5.
fn slot_section(x: f64, z: f64) -> Vec<Curve> {
    let arc = |y: f64, start: f64| Curve::Arc {
        center: [x, y, z],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 4.5,
        start,
        end: start + PI,
    };
    vec![
        arc(10.0, 0.0),
        Curve::Line {
            start: [x - 4.5, 10.0, z],
            end: [x - 4.5, -10.0, z],
        },
        arc(-10.0, PI),
        Curve::Line {
            start: [x + 4.5, -10.0, z],
            end: [x + 4.5, 10.0, z],
        },
    ]
}

/// #12030: a round on the end arc of a leaning slot. The loft runs from a slot of width 9 at
/// z = 0 to the same slot 98.67 along x at z = 40, so each end wall is an oblique cylinder whose
/// rulings rise atan(40 / 98.67) from the top. Square to its rulings the wall is a half ellipse,
/// whose tip radius is 4.5 sin^2 of that slope, 4.5 * 1600 / (1600 + 98.67^2) = 0.635158. The
/// top arc's dihedral runs from 22 to 158 degrees along it, so the ball's contact crosses that
/// tip and no ball wider than it fits. Asked above it, the refusal must name it less the fit
/// margin of 0.01, and that size builds. On main every size asked named another size just
/// below it (2 -> 1.943, 0.8 -> 0.79), from a section the ball check judged off its station.
#[test]
fn a_round_on_a_leaning_slot_s_end_arc_names_the_wall_s_tip_radius() {
    all_fixes();
    let lean = 98.67;
    let tip = 4.5 * 1600.0 / (1600.0 + lean * lean);
    let loft = || {
        solidcore_ops::sweep::loft(&[slot_section(0.0, 0.0), slot_section(lean, 40.0)], 1, true)
            .unwrap()
    };
    let b = loft();
    let before = volume(&b);
    let arc = edge_at(&b, [lean, 14.5, 40.0]);
    for r in [2.0, 1.5, 1.2, 0.8, 0.7] {
        let refused = blend(&b, Blend::Round, &[arc], &[r], &[], Corners::Filled);
        let Err(Error::TooLarge {
            size,
            why: Some(solidcore_ops::RoomReason::BallDoesNotFit),
            ..
        }) = refused
        else {
            panic!("r {r}: {refused:?}");
        };
        assert!((size - (tip - 0.01)).abs() < 1e-3, "r {r}: named {size}");
        assert!(rel(volume(&b), before) < 1e-12, "r {r}");
    }
    let b = loft();
    let made = blend(
        &b,
        Blend::Round,
        &[arc],
        &[tip - 0.01],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(made.dropped, vec![false]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert!(volume(&b) < before);
}

/// The plate of [`shallow_corner_plate`] drafted `draft` degrees in (its walls meet the cap at
/// z = 0, its outline, at 90 - `draft` degrees), with the record indices of the two edges of
/// that cap at the kink.
fn drafted_corner_plate(kink: f64, draft: f64) -> (Body, [usize; 2]) {
    let t = kink.to_radians();
    let (u, n) = ([det::cos(t), det::sin(t)], [det::sin(t), -det::cos(t)]);
    let p = [
        [0.0, 0.0],
        [50.0, 0.0],
        [50.0 + 40.0 * u[0], 40.0 * u[1]],
        [50.0 + 40.0 * u[0] + 30.0 * n[0], 40.0 * u[1] + 30.0 * n[1]],
        [0.0, -30.0],
    ];
    let profile: Vec<Curve> = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            Curve::Line {
                start: [a[0], a[1], 0.0],
                end: [b[0], b[1], 0.0],
            }
        })
        .collect();
    let b = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        2.0,
        draft.to_radians(),
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let edges = [
        edge_at(&b, [25.0, 0.0, 0.0]),
        edge_at(&b, [50.0 + 20.0 * u[0], 20.0 * u[1], 0.0]),
    ];
    (b, edges)
}

/// #16627: chamfers joined at a near-straight corner leave the shared section `2 o tan(a / 2)`
/// off, `o` their offset from the side faces and `a` the angle between those faces (the corner
/// of each chamfer's offset planes lies on its side face's offset at `o`; the shared one where
/// the two offsets cross), not their setbacks. A chamfer of setbacks `d` on one face and `d'`
/// on the other of a wedge of angle `w` stands `(d' - d cos w) / sin w` off the first: on a 120
/// degree wedge setbacks 1 stand sqrt 3 off. The Join is bounded by the largest offset, so
/// chamfers of setbacks 1, 1 x 0.5 and 0.5 x 1 on wedges of 60 and 120 degrees (walls drafted
/// 30 degrees either way) pass the check at 0.97, 1.03 and 1.5 of the kink where that offset
/// reaches the intersection tolerance 2e-5. Bounded by the setbacks, the setbacks 1 on the 120
/// degree wedge would be joined at 1.5 (`a` 1.73e-5 rad), leaving the vertex sqrt 3 * a =
/// 3.0e-5 off: forced to the Join at 2e-3 degrees, the check finds it 5.2359878e-5 off,
/// sqrt 3 * a to eight digits.
#[test]
fn chamfers_join_at_a_near_straight_corner_within_their_offsets() {
    all_fixes();
    for draft in [30.0_f64, -30.0] {
        // the walls meet the cap at w: cos w = -n_cap . n_wall
        let w = (90.0 - draft).to_radians();
        let (cw, sw) = (det::cos(w), det::sin(w));
        let d = draft.to_radians();
        for (top, side) in [(1.0, 1.0), (1.0, 0.5), (0.5, 1.0)] {
            let offsets = [(side - cw * top) / sw, (top - cw * side) / sw];
            let size = offsets[0].max(offsets[1]);
            let a_max = 2.0 * det::atan(2e-5 / (2.0 * size));
            let k_max = det::acos(
                (det::cos(a_max) - det::powi(det::sin(d), 2)) / det::powi(det::cos(d), 2),
            )
            .to_degrees();
            for f in [0.97, 1.03, 1.5] {
                let kink = f * k_max;
                let (b, edges) = drafted_corner_plate(kink, draft);
                let what = format!("chamfer {top} x {side}, draft {draft}, {kink} degrees");
                if top == side {
                    blend(&b, Blend::Chamfer, &edges, &[top], &[], Corners::Filled)
                        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                } else {
                    let along: Vec<usize> = edges
                        .iter()
                        .map(|&e| {
                            let faces = edge_faces_along(&b, e, [0.0, 0.0, -1.0]).unwrap();
                            if faces[0].1 > faces[1].1 {
                                faces[0].0
                            } else {
                                faces[1].0
                            }
                        })
                        .collect();
                    chamfer_sides(&b, &edges, &along, top, ChamferSecond::Distance(side))
                        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                }
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{what}: {report}");
            }
        }
    }
}

/// #13911: the inner top outline of the issue's phone case, as SolidCraft passes it to the
/// chamfer: lines, splines and arcs of radius 1.6 only 0.013 long, 17 edges in one closed loop
/// on the plane z = 9.41 between vertical walls, the case's material outside the loop. At the 8
/// arc-to-spline vertices the walls meet 3.4e-3 degrees off straight. The record is the body
/// SolidCraft's trace gives the blend (`tests/data/issue_13911_inner_top_outline.bodies.json.gz`), and the edges are its picks, in
/// its order (record indices, through the record's order).
const ISSUE_13911_EDGES: [usize; 17] = [
    170, 169, 171, 168, 172, 167, 173, 166, 174, 165, 175, 164, 176, 163, 177, 162, 178,
];

/// The issue's body and its record order.
fn issue_13911_body() -> (Body, Order) {
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/data/issue_13911_inner_top_outline.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b1"].clone()).unwrap();
    Body::from_record(&record, true).unwrap()
}

/// The length of edge `e` of `brep`: `|r'|` integrated by 8-point Gauss-Legendre on 256 spans
/// (exact to rounding for lines and arcs, and far below the tests' tolerances for the cubic
/// splines and the rails). Kept independent of the kernel's own edge length on purpose: it
/// is the test's oracle, a cross-check on the kernel rather than a call into it.
fn edge_length(k: &Kernel, brep: &solidcore::Brep, e: EdgeId) -> f64 {
    const X: [f64; 4] = [
        0.183_434_642_495_649_8,
        0.525_532_409_916_329,
        0.796_666_477_413_626_7,
        0.960_289_856_497_536_3,
    ];
    const W: [f64; 4] = [
        0.362_683_783_378_362,
        0.313_706_645_877_887_3,
        0.222_381_034_453_374_5,
        0.101_228_536_290_376_3,
    ];
    let c = edge::curve(brep, e).unwrap().unwrap().clone();
    let ivl = edge::interval(brep, e).unwrap();
    let (t0, t1) = (ivl.min(), ivl.max());
    let n = 256;
    let h = (t1 - t0) / f64::from(n);
    let mut length = 0.0;
    for j in 0..n {
        let mid = t0 + (f64::from(j) + 0.5) * h;
        for (x, w) in X.iter().zip(W) {
            for t in [mid - x * h / 2.0, mid + x * h / 2.0] {
                let d = c.evaluate(k, t, 1, false, true).unwrap();
                length += w * h / 2.0 * d[1].length();
            }
        }
    }
    length
}

/// The loop's length and the angles its edges meet at in the plane (the kinks), from the
/// input body.
fn issue_13911_loop(b: &Body, edges: &[usize]) -> (f64, Vec<f64>) {
    let (k, brep) = kernel_copy(b);
    let mut length = 0.0;
    // each end: its point and the edge's unit direction leaving it
    let mut ends: Vec<(Vec3, Vec3)> = Vec::new();
    for &i in edges {
        let e = brep.edge_list()[i];
        length += edge_length(&k, &brep, e);
        let c = edge::curve(&brep, e).unwrap().unwrap().clone();
        let ivl = edge::interval(&brep, e).unwrap();
        for (t, sign, left) in [(ivl.min(), 1.0, false), (ivl.max(), -1.0, true)] {
            let d = c.evaluate(&k, t, 1, left, true).unwrap();
            ends.push((d[0], d[1] * (sign / d[1].length())));
        }
    }
    // the kink at each vertex: pi less the angle between the two edges leaving it
    let mut kinks = Vec::new();
    for (i, &(p, t)) in ends.iter().enumerate() {
        for &(q, u) in &ends[i + 1..] {
            if p.distance(q) < 1e-4 {
                kinks.push(det::atan2(t.cross(u).length(), -t.dot(u)));
            }
        }
    }
    (length, kinks)
}

/// The lengths of the blend's two rails round the loop, on the top (z = 9.41) and on the walls
/// (`depth` below it): the result's edges whose middles stand `reach` off the input's loop.
fn issue_13911_rails(
    input: &Body,
    loop_edges: &[usize],
    made: &Body,
    reach: f64,
    depth: f64,
) -> [f64; 2] {
    let (k0, b0) = kernel_copy(input);
    let (k, b) = kernel_copy(made);
    let mut rails = [0.0; 2];
    for &e in b.edge_list() {
        let c = edge::curve(&b, e).unwrap().unwrap().clone();
        let ivl = edge::interval(&b, e).unwrap();
        let mid = c.evaluate(&k, ivl.evaluate(0.5), 0, false, true).unwrap()[0];
        let off = loop_edges
            .iter()
            .map(|&i| {
                edge_closest_point(&k0, &b0, b0.edge_list()[i], mid)
                    .unwrap()
                    .closest
                    .distance
            })
            .fold(f64::INFINITY, f64::min);
        if (off - reach).abs() > 1e-4 {
            continue;
        }
        if (mid.z - 9.41).abs() < 1e-7 {
            rails[0] += edge_length(&k, &b, e);
        } else if (mid.z - (9.41 - depth)).abs() < 1e-7 {
            rails[1] += edge_length(&k, &b, e);
        }
    }
    rails
}

/// #13911: chamfers and rounds of the inner top outline of the issue's phone case build at
/// every size from 0.05 to 1, and each result passes `CheckLevel::All` but for the one failure
/// the input body already has (a cylinder's generator-line scale off by 4.1e-11 against
/// 2e-12, untouched by the blend). From 0.34 they failed with status 1001: the near-straight
/// arc-to-spline corners were mitred (#16627's bound), and two rails crossing 3.4e-3 degrees
/// apart do not meet. There the Join's section lies over the second blend, 1.8e-9 times the
/// size off it (`blend_corner::join_gap`), so the corners join.
///
/// The rails are the loop's offsets, closed forms of a closed planar loop with the material
/// outside it: on the plane the top rail is `L + 2 pi d` long (`L` the loop's length, `2 pi`
/// its total turning, `d` the section's reach along the plane: a chamfer's setback, a round's
/// radius on these upright walls), and on the walls, `d` down, the wall rail is `L` long. The
/// kinks put the top rail off by at most `d` times their angles, and each of the 17 rail pieces
/// may end within twice the B-rep's intersection tolerance of an exact offset's end (that
/// slack is ARGUED, not derived; so is the rails' selection, the result's edges whose middles
/// stand `reach` off the loop at the two heights).
#[test]
fn the_inner_top_outline_of_13911_chamfers_and_rounds_at_every_size() {
    // SolidCraft's fix set: every flag on
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (input, _) = issue_13911_body();
    let before = input.check(CheckLevel::All).unwrap();
    let known = before.to_string();
    assert!(
        !before.is_valid()
            && known.contains("SmCone::Test #5")
            && known.contains("[owner SmCylinder]"),
        "{known}"
    );
    // the loop, picked natively at the issue's points (the record's edges, independently)
    let picks: Vec<usize> = [
        [34.215, 7.4e-12, 9.41],
        [34.215_026_705_948_8, 56.426_536_712_559_21, 9.41],
        [34.215_026_706_015_58, -56.426_536_712_536_844, 9.41],
        [31.057_880_880_291_407, 69.062_880_880_112_03, 9.41],
        [34.218_953_400_137_07, -57.469_543_122_343_22, 9.41],
        [18.421_536_712_748_598, 72.220_026_705_722_15, 9.41],
        [30.278_812_353_690_66, -69.759_579_427_087_83, 9.41],
        [9.86e-11, 72.219_999_999_896_37, 9.41],
        [18.421_536_712_791_8, -72.220_026_705_723_14, 9.41],
        [-18.421_536_712_551_635, 72.220_026_705_730_56, 9.41],
        [1.41e-10, -72.219_999_999_979_59, 9.41],
        [-31.057_880_880_071_046, 69.062_880_880_150_05, 9.41],
        [-18.421_536_712_469_653, -72.220_026_705_895_69, 9.41],
        [-34.215_026_705_628_176, 56.426_536_712_606_68, 9.41],
        [-31.057_880_880_000_702, -69.062_880_880_201_66, 9.41],
        [-34.214_999_999_792_27, -1.66e-11, 9.41],
        [-34.215_026_705_616_495, -56.426_536_712_632_67, 9.41],
    ]
    .iter()
    .map(|&p| nearest_edge(&input, p))
    .collect();
    let (length, kinks) = issue_13911_loop(&input, &picks);
    assert_eq!(kinks.len(), 17, "{kinks:?}");
    let turned: f64 = kinks.iter().map(|a| a.abs()).sum();
    assert!(turned < 1e-3, "{kinks:?}");
    let xsect = {
        let (k, brep) = kernel_copy(&input);
        solidcore::topology::vertex::corner::xsect_tol_3d_of_brep(&k, &brep)
    };
    assert_eq!(xsect, 2e-5);
    for kind in [Blend::Chamfer, Blend::Round] {
        for size in [0.05, 0.33, 0.34, 0.4, 0.6, 1.0] {
            let what = format!("{kind:?} {size}");
            let (b, order) = issue_13911_body();
            blend_ordered(
                &b,
                &order,
                kind,
                &ISSUE_13911_EDGES,
                &[size],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert_eq!(report.to_string(), known, "{what}");
            // on the vertical walls under the plane, the section reaches `size` along each face
            let [top, wall] = issue_13911_rails(&input, &picks, &b, size, size);
            let slack = 2.0 * 17.0 * xsect;
            let want_top = length + 2.0 * PI * size;
            assert!(
                (top - want_top).abs() <= size * turned + slack,
                "{what}: top rail {top}, closed form {want_top}"
            );
            assert!(
                (wall - length).abs() <= slack,
                "{what}: wall rail {wall}, closed form {length}"
            );
        }
    }
}

/// One closed section of [`a_rim_round_across_a_loft_s_creases_is_certified_or_refused`]: the
/// cubic Bezier pieces through 12 points at 30 degree steps from `phase` (radians, from the
/// bottom) round an ellipse in the plane x = `x` (half-axes `a` along y and `b` along z,
/// centre (x, 0, 20)), as a fit-point spline
/// gives them, each piece on [0, 1]: the tangent at a point is the chord-length one, so two
/// pieces meet in one direction at speeds in the ratio of their chords. On a circle the chords
/// are equal and the pieces join smoothly; on an ellipse they are not, and a ruled loft to it
/// creases its side along those joints.
fn fit_point_ellipse(x: f64, a: f64, b: f64, phase: f64) -> Vec<Curve> {
    let p: Vec<[f64; 3]> = (0..12)
        .map(|i| {
            let t = phase + f64::from(i) * PI / 6.0;
            [x, a * det::sin(t), 20.0 - b * det::cos(t)]
        })
        .collect();
    let at = |i: usize| p[i % 12];
    let chord = |i: usize| {
        let (q, r) = (at(i), at(i + 1));
        (det::powi(r[1] - q[1], 2) + det::powi(r[2] - q[2], 2)).sqrt()
    };
    // the tangent at point i over the chord-length parameter
    let tangent = |i: usize| {
        let (q, r) = (at(i + 11), at(i + 1));
        let h = chord(i + 11) + chord(i);
        [(r[1] - q[1]) / h, (r[2] - q[2]) / h]
    };
    (0..12)
        .map(|i| {
            let (q, r, h) = (at(i), at(i + 1), chord(i));
            let (m0, m1) = (tangent(i), tangent(i + 1));
            Curve::Nurbs {
                degree: 3,
                points: vec![
                    [x, q[1], q[2], 1.0],
                    [x, q[1] + h * m0[0] / 3.0, q[2] + h * m0[1] / 3.0, 1.0],
                    [x, r[1] - h * m1[0] / 3.0, r[2] - h * m1[1] / 3.0, 1.0],
                    [x, r[1], r[2], 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            }
        })
        .collect()
}

/// #17015: a ruled loft from a circle (radius 15, x = -30) to an ellipse (half-axes 20 and
/// 18, x = 30), both through 12 fit points, its larger rim rounded r 2. The ellipse's pieces
/// meet at unequal speeds, so the loft's side is several faces meeting in creases a few
/// ten thousandths of a radian deep, and the rounds on two of them stand about the radius
/// times that angle apart where they meet on the rim. Joining them set one round's end row to
/// the other's and kept its old bound: the fillet reported success and the body then failed
/// to read back, its blend face's definition not certifying its net (0.016 off, against a
/// bound of 3.9e-6). A round by its definition is now either proved within the tolerance of
/// its definition after the join, its bound the proved one, or the join is refused and the
/// fillet with it: the body reopens from its record, or the fillet fails.
#[test]
#[allow(deprecated)] // the kernel's bare `SM_ERR` is one of the refusals
fn a_rim_round_across_a_loft_s_creases_is_certified_or_refused() {
    all_fixes();
    let sections = [
        fit_point_ellipse(-30.0, 15.0, 15.0, 0.0),
        fit_point_ellipse(30.0, 20.0, 18.0, 0.0),
    ];
    let b = solidcore_ops::sweep::loft(&sections, 1, true).unwrap();
    assert!(
        b.counts().unwrap()[0] > 3,
        "the loft's side is one face: no crease to round across"
    );
    let rim = edge_at(&b, [30.0, 0.0, 2.0]);
    let chain = tangent_chain(&b, None, &[rim], &[], HALF_DEGREE)
        .unwrap()
        .members;
    assert!(chain.len() > 1, "the rim is one edge: {chain:?}");
    match blend(&b, Blend::Round, &chain, &[2.0], &[], Corners::Filled) {
        Ok(_) => {
            // reopened from its record, as a design is: each blend face certified again
            let (record, _) = b.to_record().unwrap();
            let (reopened, _) = Body::from_record(&record, true)
                .unwrap_or_else(|e| panic!("the rounded loft does not reopen: {e:?}"));
            let report = reopened.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{}", report.text);
        }
        // refused by the kernel: the join's own refusal, or the corner's failure it ends in
        Err(e) => assert!(
            matches!(
                e,
                Error::Unsupported(_)
                    | Error::BlendFailed { .. }
                    | Error::Status(solidcore::error::SM_ERR)
            ),
            "{e:?}"
        ),
    }
}

/// SolidCraft #17263: a 12.2 x 2.2 bar swept along an arc with its orientation kept (the arc from
/// (0, 0, 0) to (30, 0, 0) about (15, 0, 330), dipping to z = 330 - R at its middle, R = hypot(15,
/// 330)), its lower long edge at y = 0 rounded at 0.2. The faces beside the edge are 2.2 and 12.2
/// wide; the round was refused as cutting the part in pieces, naming about 0.07, because the middle
/// of a section's arc, inside the material, was classified as lying outside the part. Past that,
/// the round (a torus about the arc's axis) took its section from the solver's first one, which
/// lies past the edge's end on the lower face's ruled extension, 5.5e-6 off the half-plane through
/// the axis: the revolution failed its own check and the result was refused as no solid. It builds.
/// The bar is 12.2 x 2.2 x 30 (each section x = const is the profile moved). The round takes off
/// its corner section A = (1 - pi/4) r^2, whose centroid lies d = r (10 - 3 pi) / (12 - 3 pi)
/// inside the lower face, swept about the arc's axis through its angle theta (Pappus), and at each
/// end the wedge between the upright end face and the radial plane through the edge's end, A 15 d /
/// 330.
#[test]
fn a_round_on_a_bar_swept_along_a_wide_arc_is_not_refused_as_cutting_the_part() {
    all_fixes();
    let (c, r, w, h) = (330.0_f64, 0.2, 12.2, 2.2);
    let big = det::hypot(15.0_f64, c);
    let theta = 2.0 * det::asin(15.0 / big);
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let profile = [
        line([0.0, 0.0, 0.0], [0.0, 0.0, h]),
        line([0.0, 0.0, h], [0.0, w, h]),
        line([0.0, w, h], [0.0, w, 0.0]),
        line([0.0, w, 0.0], [0.0, 0.0, 0.0]),
    ];
    let path = [Curve::Arc {
        center: [15.0, 0.0, c],
        axis: [0.0, -1.0, 0.0],
        reference: [-15.0 / big, 0.0, -c / big],
        radius: big,
        start: 0.0,
        end: theta,
    }];
    let (b, _, _) =
        solidcore_ops::sweep::sweep_placed(&profile, &path, SweepFrame::Translate, true).unwrap();
    assert!(rel(volume(&b), w * h * 30.0) < 1e-9, "{}", volume(&b));
    let e = edge_at(&b, [15.0, 0.0, c - big]);
    // `blend` rounds `b` in place (its result names the faces it made, not a new body)
    let made = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    assert!(!made.made.is_empty());
    let area = (1.0 - PI / 4.0) * r * r;
    let d = r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let want = w * h * 30.0 - area * (big - d) * theta - 2.0 * area * 15.0 * d / c;
    assert!(
        (volume(&b) - want).abs() < 1e-6,
        "{} (want {want})",
        volume(&b)
    );
}

/// #17016's exact pre-fillet body: the public report's six superellipse fit-point sections,
/// lofted and joined to its radius-6 cylinder by the first 20 script commands. The fixture
/// is the final SCBREP05 cache slice saved by SolidCraft 0.44.1 (e151d5ea6866), preserving
/// the cyclic C2 spline sections and the Boolean's intersection curves without refitting.
#[test]
fn a_cylinder_foot_round_rolls_across_the_reported_six_section_loft() {
    // The shipped preset holds these two fixes back; every other fix is enabled.
    solidcore_ops::session::set_thread_fixes(
        solidcore::kernel::UpstreamFixes::NAMES
            .iter()
            .copied()
            .filter(|name| {
                !matches!(
                    *name,
                    "fillet_refuse_rounds_breaking_through" | "fillet_round_ends_on_outline"
                )
            }),
    )
    .unwrap();
    let saved = solidcore_record::native::decode(include_bytes!(
        "data/issue_17016_six_section_loft_boss.brep"
    ))
    .unwrap();
    let (body, _) = Body::from_record(&saved.solid, true).unwrap();
    assert_eq!(body.counts().unwrap()[0], 16);
    let input = body.check(CheckLevel::All).unwrap();
    assert!(input.is_valid(), "the pre-fillet body is invalid: {input}");
    // The report's pick is near the foot, rather than exactly on its curved edge.
    let foot = nearest_edge(&body, [6.0, 0.0, 33.0]);
    let before = volume(&body);
    let made = blend(&body, Blend::Round, &[foot], &[1.0], &[], Corners::Filled)
        .unwrap_or_else(|error| panic!("the reported cylinder foot does not round: {error:?}"));
    assert!(!made.made.is_empty(), "the round made no blend faces");
    assert!(body.counts().unwrap()[0] > 16);
    // A concave foot round fills the space between the boss and the loft.
    assert!(volume(&body) > before, "the foot round added no material");
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the rounded body is invalid: {report}");
    let (record, _) = body.to_record().unwrap();
    let (reopened, _) = Body::from_record(&record, true)
        .unwrap_or_else(|error| panic!("the rounded body does not reopen: {error:?}"));
    let report = reopened.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the reopened body is invalid: {report}");
}

/// #17016: the round at the foot of a cylinder boss (radius 6 about the z axis, from z = 25)
/// standing through the top of a hull lofted through six elliptic sections, each the 12 fit
/// pieces of [`fit_point_ellipse`] from 15 degrees, so no piece joint lies on the top. The
/// boss meets the hull's top face in one closed edge; the round's rails cross the joints
/// beside it, so the rollover splits the round into pieces, the first starting at the edge's
/// seam and the last ending there. The seam is both ends of the closed edge's parameter, and
/// the last piece's end belongs at the parameter's end: taken at its start, the piece was
/// traced the long way round the edge and its rail trimmed to a negative interval, failing
/// the fillet ("Unable to Process Rollover").
#[test]
fn a_round_split_by_rollover_ends_its_last_piece_at_a_closed_edge_s_seam() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let phase = PI / 12.0;
    let sections = [
        fit_point_ellipse(-50.0, 8.0, 5.0, phase),
        fit_point_ellipse(-30.0, 18.0, 10.0, phase),
        fit_point_ellipse(-10.0, 24.0, 14.0, phase),
        fit_point_ellipse(10.0, 24.5, 14.5, phase),
        fit_point_ellipse(30.0, 20.0, 11.0, phase),
        fit_point_ellipse(50.0, 8.5, 5.5, phase),
    ];
    let hull = solidcore_ops::sweep::loft(&sections, 3, true).unwrap();
    let boss = make_cylinder([0.0, 0.0, 25.0], 6.0, 14.0).unwrap();
    let b = boolean(hull, boss, BooleanOp::Union).unwrap().unwrap();
    // the boss's foot: the edge nearest its side at x = 6 on the hull's top
    let (k, brep) = kernel_copy(&b);
    let foot = Vec3::new(6.0, 0.0, 34.0);
    let distance = |e: EdgeId| edge_closest_point(&k, &brep, e, foot).unwrap().closest;
    let (index, near) = brep
        .edge_list()
        .iter()
        .enumerate()
        .map(|(i, &e)| (i, distance(e)))
        .min_by(|a, c| a.1.distance.total_cmp(&c.1.distance))
        .unwrap();
    assert!(
        (det::hypot(near.point.x, near.point.y) - 6.0).abs() < 1e-6 && near.point.z > 25.0,
        "the edge picked is not the boss's foot: {near:?}"
    );
    drop(k);
    let r = 1.0;
    let before = volume(&b);
    let [faces, _, _] = b.counts().unwrap();
    let made = blend(&b, Blend::Round, &[index], &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("the boss's foot does not round: {e:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    // The round adds its faces, one a piece, and cuts one face in two: the hull's top face
    // between the spline joints on either side of the foot (at |y| < 6.45 there, under the
    // round's reach of 6 + r) is crossed by the round from joint to joint on both sides of
    // the boss, leaving a front and a back face. Every other face it meets is trimmed back.
    // Its edge and vertex counts depend on how many pieces the rollover makes along the
    // joints, which the construction does not fix.
    assert!(!made.made.is_empty());
    assert_eq!(b.counts().unwrap()[0], faces + made.made.len() + 1);
    // The round fills the concave foot. Its section in a plane through the boss's axis is the
    // region between the two walls and the ball's arc: r^2 (cot(a / 2) - (pi - a) / 2) for
    // walls meeting at a (through the air). The boss is upright, and the hull's top under the
    // foot slopes less than atan(0.16) (steepest across the sections, half-axes 24 and 14 at
    // |y| = 6: dz/dy = (14 / 24^2) 6 / sqrt(1 - (6 / 24)^2) = 0.151; along x the half-axes
    // change by 0.5 over 20), so a lies in [88, 100] degrees and the section's area in
    // [0.141, 0.233] r^2. By Pappus the added volume is the integral of that area round the
    // axis at its centroid's radius, between 6 and 6 + r: in [0.141 2 pi 6, 0.233 2 pi 7] r^3
    // = [5.3, 10.3] r^3 for r = 1.
    let added = volume(&b) - before;
    assert!((5.3..=10.3).contains(&added), "{added}");
    // Each face the round made lies within the ball's reach of the foot: no farther out from
    // the boss's side than r cot(44 degrees) < 1.04 r, and above the hull's top under the
    // foot (z = 20 + 14 cos(asin(6 / 24)) = 33.55 at |y| = 6 on the lower of the two
    // sections beside it) less r, with 0.5 for the loft between them, up to the boss's top.
    let (k, brep) = kernel_copy(&b);
    for &f in &made.made {
        let face = brep.face_list()[f];
        let bx = face_bounding_box(&k, &brep, face, true).unwrap();
        for p in [bx.min(), bx.max()] {
            assert!(
                p.x.abs() <= 6.0 + 1.04 * r && p.y.abs() <= 6.0 + 1.04 * r,
                "{bx:?}"
            );
            assert!(p.z >= 33.55 - r - 0.5 && p.z <= 39.0, "{bx:?}");
        }
    }
}

/// A 60 x 90 block 15.8 high with its upright corners rounded R 7, the top outline chamfered 5
/// (45 degrees) all round, then the edge where the chamfer meets the walls rounded R 5, as one
/// tangent chain. Each rail end of the round sits on a seam between a flat wall and a corner's
/// cylinder (or between their chamfers' plane and cone), a quarter turn of a cylinder whose
/// offset continues as itself. The rail-end solve took the cylinder's whole closed turn, wider
/// than the extension it searches on upstream, and left the extension for the circle's far
/// side: the round was refused ("Fillet Corner Error: Corner Edge Computation Failure"). Taken
/// from SolidCraft, where a tub's chamfered outline rounded so on 2026-11-09 and was refused
/// after #13538.
///
/// Closed form: every face is one profile in the (inset `d` from the wall, `z`) plane swept
/// round the outline, whose section at inset `d` is the 60 x 90 rectangle with corners R
/// `7 - d`, area `A(d) = (60 - 2d)(90 - 2d) - (4 - pi)(7 - d)^2`. The profile is the wall
/// `d = 0` up to the round's centre height `zc = T - 5 sqrt 2`, the R 5 arc
/// `d = 5 - 5 cos t`, `z = zc + 5 sin t` for `t` in `[0, pi/4]`, and the chamfer
/// `d = z - (T - 5)` from `d = 5 - 5/sqrt 2` up to the top.
#[test]
fn a_round_along_a_chamfered_rounded_outline_builds() {
    const W: f64 = 60.0;
    const H: f64 = 90.0;
    const R: f64 = 7.0;
    const T: f64 = 15.8;
    all_fixes();
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let arc = |c: [f64; 2], start: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: R,
        start,
        end: start + PI / 2.0,
    };
    let outline = [
        line([R, 0.0], [W - R, 0.0]),
        arc([W - R, R], -PI / 2.0),
        line([W, R], [W, H - R]),
        arc([W - R, H - R], 0.0),
        line([W - R, H], [R, H]),
        arc([R, H - R], PI / 2.0),
        line([0.0, H - R], [0.0, R]),
        arc([R, R], PI),
    ];
    let b = extrude(
        &outline,
        [0.0, 0.0, 1.0],
        T,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let chain = |b: &Body, z: f64| {
        let pick = edge_at(b, [W / 2.0, 0.0, z]);
        let chain = tangent_chain(b, None, &[pick], &[], HALF_DEGREE).unwrap();
        assert!(chain.undecided.is_empty(), "{chain:?}");
        chain.members
    };
    let top = chain(&b, T);
    assert_eq!(top.len(), 8, "{top:?}");
    blend(&b, Blend::Chamfer, &top, &[5.0; 8], &[], Corners::Filled).unwrap();
    let foot = chain(&b, T - 5.0);
    assert_eq!(foot.len(), 8, "{foot:?}");
    blend(&b, Blend::Round, &foot, &[5.0; 8], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("the chamfer's foot does not round: {e:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let (a0, a1, a2) = (
        W * H - (4.0 - PI) * R * R,
        -2.0 * (W + H) + 2.0 * (4.0 - PI) * R,
        PI,
    );
    let antiderivative = |d: f64| a0 * d + a1 * d * d / 2.0 + a2 * d * d * d / 3.0;
    let s = std::f64::consts::SQRT_2;
    let zc = T - 5.0 * s;
    // the arc: int A(5 - 5 cos t) 5 cos t dt over [0, pi/4], from int cos = sqrt 2 / 2,
    // int cos^2 = pi/8 + 1/4 and int cos^3 = 5 sqrt 2 / 12
    let arc = 5.0 * (a0 + 5.0 * a1 + 25.0 * a2) * s / 2.0
        - 25.0 * (a1 + 10.0 * a2) * (PI / 8.0 + 0.25)
        + 125.0 * a2 * 5.0 * s / 12.0;
    let expected = a0 * zc + arc + antiderivative(5.0) - antiderivative(5.0 - 5.0 / s);
    assert!(
        rel(volume(&b), expected) < 1e-9,
        "{} vs the closed form {expected}",
        volume(&b)
    );
}

/// The ring and the wedge of tangency-labs/solidcraft#17715: a ring about x, its outer side a
/// band of the torus of radii 40 and 5 (the generating circle's arc from 175 to 210 degrees in
/// the meridian half-plane, x = 5 cos t, rho = 40 + 5 sin t), and a wedge revolved 16 degrees
/// about x, between the half-planes at 12 and 28 degrees from the ring's seam, the half-plane
/// at angle theta running along (0, sin theta, -cos theta) (the issue's design, sketched on XZ).
/// The wedge's profile is the arc from 180 to 210 degrees, the cone line to (x, rho) =
/// (-1, 34), the cylinder line to (-5, 34) and the plane line x = -5 up to the arc's leftmost
/// point, where it is tangent to the arc.
fn ring_and_wedge() -> Body {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::revolve;
    use solidcore_ops::BooleanOp;

    let meridian = |theta: f64| {
        let e = [0.0, det::sin(theta), -det::cos(theta)];
        let at = move |x: f64, rho: f64| [x, rho * e[1], rho * e[2]];
        let arc = move |from: f64, to: f64| Curve::Arc {
            center: at(0.0, 40.0),
            // x cross e, so that the arc's angle t runs from x towards e
            axis: [0.0, -e[2], e[1]],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: from.to_radians(),
            end: to.to_radians(),
        };
        (at, arc)
    };
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let (at, arc) = meridian(0.0);
    let t = |deg: f64| {
        let r = f64::to_radians(deg);
        (5.0 * det::cos(r), 40.0 + 5.0 * det::sin(r))
    };
    let (x0, r0) = t(175.0);
    let (x1, r1) = t(210.0);
    let ring_profile = [
        arc(175.0, 210.0),
        line(at(x1, r1), at(0.0, 32.0)),
        line(at(0.0, 32.0), at(0.0, 48.0)),
        line(at(0.0, 48.0), at(x0, r0)),
    ];
    let ring = revolve(&ring_profile, [0.0; 3], [1.0, 0.0, 0.0], 2.0 * PI, true).unwrap();
    let (at, arc) = meridian(12.0_f64.to_radians());
    let wedge_profile = [
        arc(180.0, 210.0),
        line(at(x1, r1), at(-1.0, 34.0)),
        line(at(-1.0, 34.0), at(-5.0, 34.0)),
        line(at(-5.0, 34.0), at(-5.0, 40.0)),
    ];
    let wedge = revolve(
        &wedge_profile,
        [0.0; 3],
        [1.0, 0.0, 0.0],
        16.0_f64.to_radians(),
        true,
    )
    .unwrap();
    boolean(ring, wedge, BooleanOp::Union).unwrap().unwrap()
}

/// A round on the short edge where the wedge's end cap meets the ring's torus band, the arc
/// from 180 to 210 degrees of the generating circle in the cap's half-plane at 28 degrees
/// (tangency-labs/solidcraft#17715), builds. The cap lies between that arc and the plane line
/// x = -5, which leaves the arc's 180 degree end along it: the cap closes to a cusp there, and
/// the round's rail on it, the circle of radius 5 + r about the arc's centre, lies past x = -5
/// wherever |t - 180| < acos(5 / (5 + r)), 19.4 degrees for r 0.3. There the material the
/// round adds is trimmed flush with the plane x = -5 continued, and the band's rail ends on
/// the band's tangent seam with that plane, continued past the cap's plane (without it the
/// corner fails with status 1001). At the arc's 210 degree end the round ends on the plane
/// square to the arc: the ring's rim circle there is square to the arc, and leans over the
/// round only by its tangent's rounding (taken for a lean, the cap was tilted, and the faces
/// the rails enclose were left open past them).
///
/// The added volume is the region within r of both the cap's plane and the band, outside the
/// balls about the round's spine (centres 5 + r from the generating circle's centre in the
/// half-plane at 28 + asin(r / rho) degrees), with x >= -5 and on the round's side of the end
/// plane square to the arc at its 210 degree end. Integrated by Monte Carlo (10^7 points,
/// about 0.3 % of error) it is 0.03675 without the sliver between the band and the plane
/// x = -5 past the tangent circle, and 0.03742 with it; the bounds take 2 % more each way.
#[test]
fn a_round_on_a_revolved_end_cap_that_closes_to_a_cusp_builds() {
    all_fixes();
    let b = ring_and_wedge();
    let before = volume(&b);
    let theta = 28.0_f64.to_radians();
    let on_cap = |x: f64, rho: f64| Vec3::new(x, rho * det::sin(theta), -rho * det::cos(theta));
    // the arc's chord's middle picks the arc, whose ends are the generating circle's points at
    // 210 and 180 degrees
    let e = nearest_edge(
        &b,
        [
            -4.665063509461097,
            38.75 * det::sin(theta),
            -38.75 * det::cos(theta),
        ],
    );
    let (k, brep) = kernel_copy(&b);
    let edge_id = brep.edge_list()[e];
    let curve = edge::curve(&brep, edge_id).unwrap().unwrap();
    let ivl = edge::interval(&brep, edge_id).unwrap();
    let ends = [ivl.min(), ivl.max()].map(|t| curve.evaluate_point(&k, t).unwrap());
    for want in [on_cap(-2.5 * 3.0_f64.sqrt(), 37.5), on_cap(-5.0, 40.0)] {
        assert!(ends.iter().any(|p| p.distance(want) < 1e-6), "{ends:?}");
    }
    let made = blend(&b, Blend::Round, &[e], &[0.3], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("the round on the cap's arc does not build: {e:?}"));
    assert!(!made.made.is_empty());
    assert!(b.is_manifold_solid().unwrap());
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let added = volume(&b) - before;
    assert!((0.0360..=0.0381).contains(&added), "{added}");
}

/// A round of radius `r` in the corner `c` of a meridian section (x, rho), between the
/// rays from `c` along the unit directions `d1` and `d2` (the side of the angle less than pi
/// between them): its area and the rho of its centroid. The region is the kite of `c`, the
/// two feet at `r cot(phi / 2)` along the rays and the ball's centre, less the ball's sector
/// between the feet, of angle `pi - phi`.
fn corner_round(c: [f64; 2], d1: [f64; 2], d2: [f64; 2], r: f64) -> (f64, f64) {
    let phi = det::acos(d1[0] * d2[0] + d1[1] * d2[1]);
    let t = r / det::tan(phi / 2.0);
    let bisector = [d1[0] + d2[0], d1[1] + d2[1]];
    let length = det::hypot(bisector[0], bisector[1]);
    let b = [bisector[0] / length, bisector[1] / length];
    let reach = r / det::sin(phi / 2.0);
    let centre = c[1] + b[1] * reach;
    let foot = |d: [f64; 2]| c[1] + d[1] * t;
    // each of the kite's two triangles c, foot, centre has area r t / 2
    let kite = r * t;
    let kite_rho = (2.0 * c[1] + foot(d1) + foot(d2) + 2.0 * centre) / 6.0;
    let half = (PI - phi) / 2.0;
    let sector = r * r * half;
    // a sector's centroid lies 2 r sin(half) / (3 half) from its centre, towards c
    let sector_rho = centre - b[1] * 2.0 * r * det::sin(half) / (3.0 * half);
    let area = kite - sector;
    (area, (kite * kite_rho - sector * sector_rho) / area)
}

/// #19724: a frustum about x (radius 24 at x = 0, 36 at x = 48) with a 12 degree rib on it,
/// whose side leaves the cone at (18, 28.5) 15 degrees off the cone's straight side, the edge
/// there rounded 1 mm: the body SolidCraft wrote after that round
/// (`tests/data/issue_19724_cone_rib_round.bodies.json.gz`), read here with that round as its
/// net. The rib's two sides are cones of one 12 degree arc span each, whose NURBS forms carry
/// the rounding of the conversions that made them: their own numbers prove them, the cones
/// read off their control rows do not (`AnalyticSupport::build`'s parametrisation test).
///
/// Rounding the rib's top edge makes an exact round of the `Circle` class between the two
/// sides, its supports the sides' surfaces. On main its record labelled them cones, and
/// reading it back refused the body ("a support's analytic surface is not its NURBS form's
/// parametrisation"), as SolidCraft's measuring did after the issue's round. A support is
/// now labelled only where reading derives it back from its form, and the body reads back
/// with its round.
///
/// The volume before is the frustum's, the rib's (its triangle turned 12 degrees about x, its
/// base on the cone's side) and the 15 degree round's (the corner between the cone's side and
/// the rib's, filled to the ball, turned 12 degrees), each by Pappus; the top round takes off
/// the rib's 75 degree corner at its top, turned 12 degrees. It ends on the rib's two end
/// planes as the 15 degree round does: one face more, three edges (the top edge split in two,
/// an arc on each end plane) and two vertices.
#[test]
fn a_round_on_a_short_rib_s_cones_reads_back_from_its_record() {
    use solidcore::topology::face::p2 as face;
    use solidcore_record::brep::Surface as RecordSurface;
    rig_fixes();
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/data/issue_19724_cone_rib_round.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut record: Record = serde_json::from_value(records["b1"].clone()).unwrap();
    // the 15 degree round as its net (its definition's supports were written the way this
    // test shows refused)
    let mut nets = 0;
    for f in &mut record.faces {
        if matches!(f.surface, RecordSurface::Blend { .. }) {
            f.surface = f.nurbs.take().unwrap();
            nets += 1;
        }
    }
    assert_eq!(nets, 1);
    let counts = [
        record.faces.len(),
        record.edges.len(),
        record.vertices.len(),
    ];
    assert_eq!(counts, [8, 15, 10]);
    let b = Body::from_record(&record, true).unwrap().0;
    assert_eq!(b.counts().unwrap(), counts);
    // exact rounds on the body itself: a copy through its `.smb` bytes keeps no definitions
    let exact_rounds = |b: &Body| {
        let brep = b.kernel();
        brep.face_list()
            .iter()
            .filter(|&&f| {
                let s = face::surface(&brep, f).unwrap().unwrap();
                matches!(s.procedural_blend(), Some(BlendRef::Exact { .. }))
            })
            .count()
    };
    assert_eq!(exact_rounds(&b), 0);

    let theta = 12.0_f64.to_radians();
    let frustum = PI * 48.0 / 3.0 * (24.0 * 24.0 + 24.0 * 36.0 + 36.0 * 36.0);
    let p: [[f64; 2]; 3] = [
        [18.0, 28.5],
        [26.743_129, 33.353_628],
        [27.370_857, 30.842_714],
    ];
    let cross =
        (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    let rib = cross.abs() / 2.0 * (p[0][1] + p[1][1] + p[2][1]) / 3.0 * theta;
    let unit = |d: [f64; 2]| {
        let l = det::hypot(d[0], d[1]);
        [d[0] / l, d[1] / l]
    };
    let towards = |from: [f64; 2], to: [f64; 2]| unit([to[0] - from[0], to[1] - from[1]]);
    let along_cone = unit([1.0, 0.25]);
    let up_rib = towards(p[0], p[1]);
    let turn = det::acos(along_cone[0] * up_rib[0] + along_cone[1] * up_rib[1]);
    assert!(
        (turn.to_degrees() - 15.0).abs() < 1e-5,
        "{}",
        turn.to_degrees()
    );
    // the 15 degree round fills the corner outside both sides: between the cone's side back
    // towards x = 0 and the rib's side
    let (area, rho) = corner_round(p[0], [-along_cone[0], -along_cone[1]], up_rib, 1.0);
    let want = frustum + rib + area * rho * theta;
    // the volume's accuracy, and the rib's base 2.5e-7 inside the cone at its far end
    let accuracy = 1e-10;
    let tol = 2.0 * accuracy * want + 1e-5;
    let before = b.volume(accuracy).unwrap();
    assert!((before - want).abs() <= tol, "{before} {want}");

    // the rib's top edge, the arc through its top corner
    let top = nearest_edge(&b, [p[1][0], p[1][1], 0.0]);
    let r = 0.5;
    blend(&b, Blend::Round, &[top], &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("the rib's top does not round: {e:?}"));
    assert_eq!(b.counts().unwrap(), [9, 18, 12]);
    assert_eq!(exact_rounds(&b), 1);
    let (area, rho) = corner_round(p[1], towards(p[1], p[0]), towards(p[1], p[2]), r);
    let want = want - area * rho * theta;

    let (written, _) = b.to_record().unwrap();
    let back = Body::from_record(&written, true)
        .unwrap_or_else(|e| panic!("the body does not read back: {e:?}"))
        .0;
    assert_eq!(back.counts().unwrap(), [9, 18, 12]);
    assert!(back.is_manifold_solid().unwrap());
    let report = back.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(exact_rounds(&back), 1);
    let after = back.volume(accuracy).unwrap();
    assert!((after - want).abs() <= tol, "{after} {want}");
}

/// #17616: the issue's sheet-metal part, 3 thick with 2 mm bends: a 90 x 75 base, a three-bend
/// flange on its back edge, and on its right edge a flange split into an 8 mm and a 50 mm
/// segment. The record is the body SolidCraft's trace gives the round
/// (`tests/data/issue_17616_split_flange_tab.bodies.json.gz`).
fn issue_17616_body() -> Body {
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/data/issue_17616_split_flange_tab.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b1"].clone()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// A cylinder face: its radius, its axis (a point and the unit direction), its UV domain and
/// its surface's natural domain (u and v, each from and to).
type Cylinder = (f64, [Vec3; 2], [f64; 4], [f64; 4]);

/// Each cylinder face of `b`.
fn issue_17616_cylinders(b: &Body) -> Vec<Cylinder> {
    use solidcore::topology::face::p2 as face;
    let (k, brep) = kernel_copy(b);
    let mut out = Vec::new();
    for &f in brep.face_list() {
        let s = face::surface(&brep, f).unwrap().unwrap();
        let SurfaceKind::Cone(c) = s.kind() else {
            continue;
        };
        let cone = c.canonical();
        assert!(cone.semi_angle_deg == 0.0, "a face on a cone");
        let d = face::uv_domain(&brep, f).unwrap();
        let n = s.natural_uv_domain_with_nurb(&k).unwrap();
        out.push((
            cone.radius,
            [cone.origin.origin(), cone.origin.z_axis()],
            [d.u_min(), d.u_max(), d.v_min(), d.v_max()],
            [n.u_min(), n.u_max(), n.v_min(), n.v_max()],
        ));
    }
    out
}

/// #17616: an R10 round on the 50 mm tab's top outside edge (x = 90, z = 50, y 35 to 70)
/// overflows the 3 mm top face and keeps its inside edge (x = 87, z = 50; #30466): the ball
/// is tangent to x = 90 and passes through that edge, its centre (80, 50 - xc) in x, z with
/// xc = sqrt(100 - 49) = sqrt 51, so the round takes off, per unit length, the region above
/// that arc, `10 xc - int_0^xc sqrt(100 - u^2) du`, over the 35 of the tab. The top face goes
/// and the round comes in its place, bounded by its rail on x = 90, the kept edge on x = 87
/// and its arcs on the tab's ends: 45 faces, 93 edges, 50 vertices, as before. (On the top
/// continued past the inside edge, centre (80, 40), it took `30 - I(7, 10; 10)` per unit
/// length and swallowed that edge.)
///
/// On main the round's last step (sewn faces on one surface made one face) tested the edge
/// between the two bends of the split flange, which lie on one cylinder, for removal although
/// it is kept, and the test expanded one bend's surface onto both, its parameterisation
/// changing, while the bend kept its UV domain. Its trims dropped off that domain, and the
/// round was not closed (ops) or its trim was fitted on a third of its edge (SolidCraft's
/// export: "a UV trim on [0, 0.33], its edge on [0, 1]"). Every bend now keeps its surface.
#[test]
fn a_round_overflowing_a_split_flange_s_tab_top_leaves_the_bends_on_their_surfaces() {
    rig_fixes();
    let b = issue_17616_body();
    let before = volume(&b);
    // the ten bends, of radius 2 inside and 5 outside, each with its UV domain its surface's
    // whole natural domain
    let bends_on_their_surfaces = |b: &Body| {
        let bends: Vec<_> = issue_17616_cylinders(b)
            .into_iter()
            .filter(|c| c.0 < 6.0)
            .collect();
        assert_eq!(bends.len(), 10);
        for (r, _, d, n) in &bends {
            assert!(
                (r - 2.0).abs() <= 1e-9 || (r - 5.0).abs() <= 1e-9,
                "a bend of radius {r}"
            );
            for (x, y) in d.iter().zip(n) {
                assert!(
                    (x - y).abs() <= 1e-9,
                    "a bend's domain {d:?} is not its surface's {n:?}"
                );
            }
        }
    };
    // each bend's surface by its radius, its axis line (the foot of the perpendicular from the
    // origin and the direction up to sign) and its natural domain's two ranges (in either
    // order: the round's stitch may swap a face's u and v), sorted
    let bend_surfaces = |b: &Body| {
        let mut keys: Vec<[f64; 11]> = issue_17616_cylinders(b)
            .into_iter()
            .filter(|c| c.0 < 6.0)
            .map(|(r, [o, d], _, n)| {
                let foot = o - d * o.dot(d);
                let d = if d.x + d.y + d.z < 0.0 { d * -1.0 } else { d };
                let (mut s, mut t) = ([n[0], n[1]], [n[2], n[3]]);
                if s[0] > t[0] {
                    std::mem::swap(&mut s, &mut t);
                }
                [
                    r, foot.x, foot.y, foot.z, d.x, d.y, d.z, s[0], s[1], t[0], t[1],
                ]
            })
            .collect();
        keys.sort_by(|a, c| {
            a.iter()
                .zip(c)
                .map(|(x, y)| x.total_cmp(y))
                .fold(std::cmp::Ordering::Equal, std::cmp::Ordering::then)
        });
        keys
    };
    bends_on_their_surfaces(&b);
    let surfaces = bend_surfaces(&b);
    assert_eq!(issue_17616_cylinders(&b).len(), 10);
    let e = edge_at(&b, [90.0, 52.5, 50.0]);
    blend(&b, Blend::Round, &[e], &[10.0], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("the tab's top edge does not round: {e:?}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(b.counts().unwrap(), [45, 93, 50]);
    let xc = 51.0_f64.sqrt();
    let quarter = (xc * (100.0 - xc * xc).sqrt() + 100.0 * det::asin(xc / 10.0)) / 2.0;
    let removed = 35.0 * (10.0 * xc - quarter);
    let after = volume(&b);
    assert!(
        rel(before - after, removed) < 1e-6,
        "{before} - {after} vs {removed}"
    );
    // the round: one exact cylinder of radius 10 about the ball centres' line x = 80,
    // z = 50 - sqrt 51
    let rounds: Vec<_> = issue_17616_cylinders(&b)
        .into_iter()
        .filter(|c| c.0 >= 6.0)
        .collect();
    assert_eq!(rounds.len(), 1);
    let (r, [origin, axis], _, _) = rounds[0];
    assert!((r - 10.0).abs() <= 1e-9, "the round's radius {r}");
    assert!(
        axis.cross(Vec3::new(0.0, 1.0, 0.0)).length() <= 1e-12,
        "the round's axis {axis:?}"
    );
    assert!(
        (origin.x - 80.0).abs() <= 1e-9 && (origin.z - (50.0 - xc)).abs() <= 1e-9,
        "{origin:?}"
    );
    // the bends the round does not reach as they were: each on its own surface, unexpanded
    bends_on_their_surfaces(&b);
    for (was, now) in surfaces.iter().zip(&bend_surfaces(&b)) {
        for (x, y) in was.iter().zip(now) {
            assert!(
                (x - y).abs() <= 1e-9,
                "a bend's surface {was:?} is now {now:?}"
            );
        }
    }
}

/// #17616 rolling past (`EdgeOverflow::RollPast`, how fillets saved before #30466 build): the
/// R10 round on the tab's top outside edge runs onto the inside face x = 87 and is trimmed at its
/// crease there, its ball's centre (80, 40) in x, z: it takes off, per unit length, the tab's
/// 3 x 10 corner less the disc strip under the arc, `30 - I(7, 10; 10)`, over the 35 of the tab.
#[test]
fn rolling_past_a_round_overflowing_a_split_flange_s_tab_top_runs_onto_the_inside_face() {
    rig_fixes();
    let b = issue_17616_body();
    let before = volume(&b);
    let e = edge_at(&b, [90.0, 52.5, 50.0]);
    let rolling = BlendOptions {
        edge_overflow: EdgeOverflow::RollPast,
        ..BlendOptions::default()
    };
    blend_with(
        &b,
        Blend::Round,
        &[e],
        &[10.0],
        &[],
        Corners::Filled,
        rolling,
    )
    .unwrap_or_else(|e| panic!("the tab's top edge does not round: {e:?}"));
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.counts().unwrap(), [45, 93, 50]);
    let removed = 35.0 * (30.0 - disc_strip(7.0, 10.0, 10.0));
    let after = volume(&b);
    assert!(
        rel(before - after, removed) < 1e-6,
        "{before} - {after} vs {removed}"
    );
}

/// The volume a round of radius `f` adds where a sphere of radius `r` stands with its centre
/// on a plane (or takes off where a socket of radius `r` is cut so): the ring between the
/// plane, the sphere and the ball of radius `f` touching both, by Pappus. In a half-plane
/// through the axis the ball's centre is at height `f` and distance `rho` from the axis with
/// `r + f` from the sphere's centre; at height z the ring spans from the sphere,
/// `sqrt(r^2 - z^2)`, to the ball, `rho - sqrt(f^2 - (z - f)^2)`, up to the sphere's contact
/// at `zt = f r / (r + f)`.
fn sphere_on_plane_round(r: f64, f: f64) -> f64 {
    let rho = (det::powi(r + f, 2) - f * f).sqrt();
    let zt = f * r / (r + f);
    // the integral of sqrt(f^2 - t^2)
    let circle =
        |t: f64| t / 2.0 * (f * f - t * t).max(0.0).sqrt() + f * f / 2.0 * det::asin(t / f);
    PI * (2.0 * r * f * zt + f * zt * zt - 2.0 * rho * (circle(zt - f) - circle(-f)))
}

/// A turn of `degrees` about axis `axis` (0, 1, 2 for x, y, z), as `Body::transform` takes it.
fn turn_about(axis: usize, degrees: f64) -> [[f64; 4]; 4] {
    let (s, c) = det::sin_cos(degrees.to_radians());
    let (i, j) = [(1, 2), (2, 0), (0, 1)][axis];
    let mut m = [[0.0; 4]; 4];
    for (d, row) in m.iter_mut().enumerate() {
        row[d] = 1.0;
    }
    m[i][i] = c;
    m[j][j] = c;
    m[i][j] = s;
    m[j][i] = -s;
    m
}

/// The relative accuracy the rim-round tests ask of the volume integrator.
const RIM_VOLUME_ACCURACY: f64 = 1e-12;

/// A plate `r` thick with its face on the plane through the origin square to `axis`, lying on
/// the side of it `side` gives, and a sphere of radius `r` centred on the origin, first moved
/// by `moves` (applied in order), then joined (a nub) or cut (a socket) by `op`. The plate is
/// 5 r across, wide enough for the round's ring, so the volume measured stays near the ring's.
fn sphere_on_plate(
    r: f64,
    axis: usize,
    side: f64,
    moves: &[[[f64; 4]; 4]],
    op: solidcore_ops::BooleanOp,
) -> Body {
    let mut lo = [-2.5 * r; 3];
    let mut size = [5.0 * r; 3];
    lo[axis] = if side > 0.0 { 0.0 } else { -r };
    size[axis] = r;
    let plate = make_box(lo, size).unwrap();
    let sphere = solidcore_ops::make_sphere([0.0; 3], r).unwrap();
    for m in moves {
        sphere.transform(m).unwrap();
    }
    solidcore_ops::boolean::boolean(plate, sphere, op)
        .unwrap()
        .unwrap()
}

/// The edges of `b` on the circle of radius `r` about the origin in the plane square to
/// `axis`, found at every degree of the circle, for which `keep` holds of the point there.
fn circle_edges(b: &Body, r: f64, axis: usize, keep: impl Fn([f64; 3]) -> bool) -> Vec<usize> {
    let (k, brep) = kernel_copy(b);
    let all = brep.edge_list();
    let (u, v) = [(1, 2), (0, 2), (0, 1)][axis];
    let mut edges = Vec::new();
    for i in 0..360 {
        let a = (0.5 + f64::from(i)).to_radians();
        let mut p = [0.0; 3];
        p[u] = r * det::cos(a);
        p[v] = r * det::sin(a);
        if !keep(p) {
            continue;
        }
        let q = Vec3::new(p[0], p[1], p[2]);
        if let Some(e) = all.iter().position(|&e| {
            edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
                < 1e-9 * r
        }) {
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
    }
    edges
}

/// Rounds `edges` of `b` by `f` and checks the result: one valid manifold solid whose volume
/// changed by `want`. Both volumes are integrated to `RIM_VOLUME_ACCURACY` of themselves, so
/// the change is known to the sum of those two bounds; the ring's closed form is exact to
/// rounding. Returns the change.
fn round_rim(case: &str, b: &Body, edges: &[usize], f: f64, want: Option<f64>) -> f64 {
    let before = b.volume(RIM_VOLUME_ACCURACY).unwrap();
    blend(
        b,
        Blend::Round,
        edges,
        &vec![f; edges.len()],
        &[],
        Corners::Filled,
    )
    .unwrap_or_else(|e| panic!("{case}: the round does not build: {e:?}"));
    assert!(b.is_manifold_solid().unwrap(), "{case}");
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{case}: {report}");
    let after = b.volume(RIM_VOLUME_ACCURACY).unwrap();
    let change = after - before;
    if let Some(want) = want {
        let bound = RIM_VOLUME_ACCURACY * (before.abs() + after.abs()) + 1e-14 * want.abs();
        assert!(
            (change - want).abs() <= bound,
            "{case}: the volume changed by {change}, not {want} ({:.2e} relative, the \
             integration allows {:.2e})",
            (change - want).abs() / want.abs(),
            bound / want.abs()
        );
    }
    change
}

/// Rounds the whole rim of a sphere of radius `r` cut or joined with its centre on a plate's
/// face (see [`sphere_on_plate`]) by `f`, and checks the volume against the ring's closed form.
fn round_sphere_rim(
    case: &str,
    r: f64,
    f: f64,
    axis: usize,
    side: f64,
    moves: &[[[f64; 4]; 4]],
    op: solidcore_ops::BooleanOp,
) {
    let b = sphere_on_plate(r, axis, side, moves, op);
    let edges = circle_edges(&b, r, axis, |_| true);
    assert!(!edges.is_empty(), "{case}: no edge on the rim");
    let ring = sphere_on_plane_round(r, f);
    let want = if op == solidcore_ops::BooleanOp::Union {
        ring
    } else {
        -ring
    };
    round_rim(case, &b, &edges, f, Some(want));
}

/// The nub and socket cases each rim-round test runs: (`op`, the plate's side).
const NUB_AND_SOCKET: [(solidcore_ops::BooleanOp, f64); 3] = [
    (solidcore_ops::BooleanOp::Union, 1.0),
    (solidcore_ops::BooleanOp::Union, -1.0),
    (solidcore_ops::BooleanOp::Subtract, 1.0),
];

/// tangency-labs/solidcraft#18829 and #18826: a round where a sphere meets a flat face it is
/// centred on, as a nub (joined) or a socket (cut), with the face square to each axis. The
/// sphere's poles lie on its z axis, so on a face square to x or y the rim runs through both
/// poles and is split into its edges there: at each pole two pieces of the round meet as one
/// blend, solved on one section from the ball's feet. The feet were the vertex's parameters
/// stepped by the binormal's first-order image, which at a pole is unbounded, and the round
/// failed ("Fillet Corner Error: Unable to Compute Geometry"). They are now the sphere's points
/// nearest the vertex stepped along the binormal, found in 3D. Turning the sphere about z moves
/// its seam and nothing else. Every round builds a valid solid and adds or takes off the
/// ring's closed form, to the volume integration's accuracy.
#[test]
fn a_round_where_a_sphere_meets_a_face_through_its_poles_builds() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let (r, f) = (0.975, 0.3);
    for (axis, side, turn, op) in [
        (2, -1.0, 0.0, BooleanOp::Union),
        (1, 1.0, 0.0, BooleanOp::Union),
        (1, -1.0, 0.0, BooleanOp::Union),
        (1, 1.0, 30.0, BooleanOp::Union),
        (1, 1.0, 180.0, BooleanOp::Union),
        (0, 1.0, 0.0, BooleanOp::Union),
        (0, -1.0, 0.0, BooleanOp::Union),
        (1, 1.0, 0.0, BooleanOp::Subtract),
        (1, -1.0, 0.0, BooleanOp::Subtract),
        (0, 1.0, 0.0, BooleanOp::Subtract),
    ] {
        let case =
            format!("face square to axis {axis}, plate on {side}, sphere turned {turn}, {op:?}");
        round_sphere_rim(&case, r, f, axis, side, &[turn_about(2, turn)], op);
    }
}

/// What a chamfer `d` of the rim of a sphere of radius `r` centred on a plate's face adds as a
/// nub (or takes off as a socket), each foot the straight distance `d` from the edge, by Pappus
/// about the axis square to the face. In a half-plane through that axis (rho along the face,
/// the edge at E = (r, 0)) the chamfer's line runs from F1 = (r + d, 0) on the face to F2 =
/// (r cos t, r sin t), the chord `d` from E round the sphere, t = 2 asin(d / 2r); the section is the triangle E F1 F2 less the circle's
/// segment between E and F2, which the sphere already holds. Its moment about the axis is the
/// triangle's area times its centroid's rho, (r + r + d + r cos t) / 3, less the segment's,
/// the sector's r^3 sin t / 3 less the triangle O E F2's (r^2 sin t / 2) (r + r cos t) / 3:
/// r^3 sin t (1 - cos t) / 6. A socket mirrors the section across the face.
fn sphere_on_plane_chamfer(r: f64, d: f64) -> f64 {
    let t = 2.0 * det::asin(d / (2.0 * r));
    let (s, c) = det::sin_cos(t);
    let triangle = 0.5 * d * r * s * (2.0 * r + d + r * c) / 3.0;
    let segment = r * r * r * s * (1.0 - c) / 6.0;
    2.0 * PI * (triangle - segment)
}

/// A chamfer of a sphere's rim where the sphere is centred on a plate's face through its
/// poles (square to x or y), as a nub and as a socket: the rim is split at the poles, so every
/// edge of it ends at one, where the sphere's parameters pinch and the edge's binormal on the
/// sphere is found by stepping off the vertex. Its chamfer is still measured on the faces' own
/// curves (the face square to the sphere's turn about the face's normal, an exact section) and builds
/// one valid solid that adds or takes off the closed form ([`sphere_on_plane_chamfer`]) of the
/// whole rim, which no end of an edge at a pole changes.
#[test]
fn a_chamfer_of_a_rim_through_a_spheres_poles_is_measured_along_the_sphere() {
    all_fixes();
    let (r, d) = (10.0, 1.0);
    let ring = sphere_on_plane_chamfer(r, d);
    for axis in [0, 1] {
        for (op, side) in NUB_AND_SOCKET {
            let case = format!("face square to axis {axis}, plate on {side}, {op:?}");
            let b = sphere_on_plate(r, axis, side, &[], op);
            let edges = circle_edges(&b, r, axis, |_| true);
            assert!(edges.len() > 1, "{case}: the rim is not split at the poles");
            let before = b.volume(RIM_VOLUME_ACCURACY).unwrap();
            blend(
                &b,
                Blend::Chamfer,
                &edges,
                &vec![d; edges.len()],
                &[],
                Corners::Filled,
            )
            .unwrap_or_else(|e| panic!("{case}: the chamfer does not build: {e:?}"));
            assert!(b.is_manifold_solid().unwrap(), "{case}");
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            let after = b.volume(RIM_VOLUME_ACCURACY).unwrap();
            let want = if op == solidcore_ops::BooleanOp::Union {
                ring
            } else {
                -ring
            };
            // to 1e-8 of the change: the six cases come within 2e-9 of it, though not all
            // within the integration's 1e-12
            assert!(
                (after - before - want).abs() <= 1e-8 * want.abs(),
                "{case}: the volume changed by {}, not {want}",
                after - before
            );
        }
    }
}

/// A chamfer of an edge whose two faces turn tangent at its ends: two pipes r 10 crossing at
/// right angles (about z and about x, 40 long, joined) meet along the ellipses in the planes
/// z = x and z = -x, which cross at (0, +/-10, 0), where both pipes' normal is +/-y. The
/// concave edge through (7.07, 7.07, 7.07) ends there, its wedge closing to nothing. The two
/// pipes share no turn or slide, so its chamfer is measured on the straight section, as before;
/// its ends are still evaluated, and that must not refuse it. Chamfers 0.5, 1 and 2 each build
/// one valid solid that adds material, and the added volumes stand as 1 : 4 : 16: with
/// constant offsets the two pipes' offset surfaces meet in the ellipse grown by (r + rho) / r,
/// both feet of each of its points lie at the same y, and the section at height y is the right
/// isosceles triangle of legs rho sqrt(r^2 - y^2) / r, so what it adds is exactly
/// (2 / 3) r rho^2 for each half ellipse, with rho in proportion to the size. (rho itself, the
/// offset of the edge's middle wedge, is the kernel's, so the volumes are compared with each
/// other, not with a number.)
#[test]
fn a_chamfer_whose_faces_turn_tangent_at_its_ends_builds() {
    all_fixes();
    let r = 10.0;
    let mut added = Vec::new();
    for d in [0.5, 1.0, 2.0] {
        let z_pipe = make_cylinder([0.0, 0.0, -20.0], r, 40.0).unwrap();
        let x_pipe = make_cylinder([0.0, 0.0, -20.0], r, 40.0).unwrap();
        x_pipe.transform(&turn_about(1, 90.0)).unwrap();
        let b = solidcore_ops::boolean::boolean(z_pipe, x_pipe, solidcore_ops::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let at = r * std::f64::consts::FRAC_1_SQRT_2;
        let edge = {
            let (k, brep) = kernel_copy(&b);
            let q = Vec3::new(at, at, at);
            brep.edge_list()
                .iter()
                .position(|&e| {
                    edge_closest_point(&k, &brep, e, q)
                        .unwrap()
                        .closest
                        .distance
                        < 1e-9 * r
                })
                .unwrap()
        };
        let before = b.volume(RIM_VOLUME_ACCURACY).unwrap();
        blend(&b, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("chamfer {d}: it does not build: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "chamfer {d}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "chamfer {d}: {report}");
        let after = b.volume(RIM_VOLUME_ACCURACY).unwrap();
        assert!(after > before, "chamfer {d}: it adds nothing");
        added.push((d, after - before));
    }
    let (d0, v0) = added[0];
    for &(d, v) in &added[1..] {
        let want = v0 * (d / d0) * (d / d0);
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "chamfer {d} adds {v}, not {want} ({d0} adds {v0})"
        );
    }
}

/// tangency-labs/solidcraft#21941: one edge of a sphere's rim rounded alone, where the sphere
/// is centred on a plate's face square to x or y, as a nub or a socket. The rim is split at the
/// poles and where it crosses the sphere's seam, so each edge is a quarter or a half of it, and
/// its round ends on the edges that run on smoothly from it, unrounded. Where the rim's edge
/// ends on the seam, the cap's edge on the sphere ran the long way round the cap's circle, to
/// the rim's point opposite, so the strip the round takes off the sphere stayed open and the
/// round failed ("the trim leaks"); on the mirrored part, whose edge ends away from the seam,
/// it built. Every edge's round now builds a valid solid and adds or takes off its share of the
/// whole rim's ring, the ring's closed form times the edge's share of the circle (counted at
/// every half degree, none on a split), with the command's turn (`Turn::Auto`). The rim of
/// #21941's part (face square to y, plate on its positive side, a nub) must be split at the
/// seam, so that the test holds an edge ending there.
#[test]
fn one_edge_of_a_rim_through_a_spheres_poles_rounds_alone() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let (r, f) = (0.975, 0.3);
    let ring = sphere_on_plane_round(r, f);
    for (axis, side, op) in [
        (1, 1.0, BooleanOp::Union),
        (1, -1.0, BooleanOp::Union),
        (0, 1.0, BooleanOp::Union),
        (0, -1.0, BooleanOp::Union),
        (1, 1.0, BooleanOp::Subtract),
        (1, -1.0, BooleanOp::Subtract),
        (0, 1.0, BooleanOp::Subtract),
        (0, -1.0, BooleanOp::Subtract),
    ] {
        let b = sphere_on_plate(r, axis, side, &[], op);
        // each rim edge with the number of half-degree samples of the circle on it
        let (k, brep) = kernel_copy(&b);
        let all = brep.edge_list();
        let (u, v) = [(1, 2), (0, 2), (0, 1)][axis];
        let mut shares: Vec<(usize, u32)> = Vec::new();
        for i in 0..360_u32 {
            let a = (0.5 + f64::from(i)).to_radians();
            let mut p = [0.0; 3];
            p[u] = r * det::cos(a);
            p[v] = r * det::sin(a);
            let q = Vec3::new(p[0], p[1], p[2]);
            let on: Vec<usize> = (0..all.len())
                .filter(|&e| {
                    edge_closest_point(&k, &brep, all[e], q)
                        .unwrap()
                        .closest
                        .distance
                        < 1e-9 * r
                })
                .collect();
            assert_eq!(on.len(), 1, "axis {axis}, side {side}, {op:?}: {a} rad");
            match shares.iter_mut().find(|(e, _)| *e == on[0]) {
                Some((_, n)) => *n += 1,
                None => shares.push((on[0], 1)),
            }
        }
        assert!(
            shares.len() >= 2,
            "axis {axis}, side {side}, {op:?}: {shares:?}"
        );
        // #21941's part: the rim is split at the poles and at the seam, (r, 0, 0), so two of
        // its edges end on the seam
        if (axis, side, op) == (1, 1.0, BooleanOp::Union) {
            assert_eq!(
                shares.len(),
                3,
                "the rim is not split at the seam: {shares:?}"
            );
        }
        for (edge, n) in shares {
            let case =
                format!("axis {axis}, plate on {side}, {op:?}, rim edge {edge} ({n} of 360)");
            let b = sphere_on_plate(r, axis, side, &[], op);
            let before = b.volume(RIM_VOLUME_ACCURACY).unwrap();
            blend_with(
                &b,
                Blend::Round,
                &[edge],
                &[f],
                &[],
                Corners::Filled,
                BlendOptions {
                    turn: Turn::Auto,
                    ..BlendOptions::default()
                },
            )
            .unwrap_or_else(|e| panic!("{case}: the round does not build: {e:?}"));
            assert!(b.is_manifold_solid().unwrap(), "{case}");
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            let after = b.volume(RIM_VOLUME_ACCURACY).unwrap();
            let sign = if op == BooleanOp::Union { 1.0 } else { -1.0 };
            let want = sign * ring * f64::from(n) / 360.0;
            let bound = RIM_VOLUME_ACCURACY * (before.abs() + after.abs()) + 1e-14 * want.abs();
            assert!(
                ((after - before) - want).abs() <= bound,
                "{case}: the volume changed by {}, not {want}",
                after - before
            );
        }
    }
}

/// tangency-labs/solidcraft#21940: a round on the whole rim of a sphere centred on a plate's face
/// square to y, the sphere first turned about x, which lies in the face. The turn moves only the
/// sphere's poles and seam: the rim is one closed edge with a vertex where the seam leaves it,
/// and the seam runs into the sphere's face up to a pole `r sin(turn)` from the rim. Between
/// about 1e-5 rad and the turn at which that pole passes the round's contact line on the sphere
/// (`asin(c / r)`, c the contact's distance from the face: 0.2375 rad here), the seam ends inside
/// the band the round takes off, never meeting the rail, and the round failed ("Fillet Corner
/// Error: Unable to Compute Geometry"). For #21940's part (the plate on the face's positive
/// side, the sphere turned the positive way, from 1e-5 to 0.3 rad, about the turn where the pole
/// meets the contact line too) every round now builds a valid solid and adds (nub) or takes off
/// (socket) the ring's closed form. Not covered, failing on main as here with the rim split
/// otherwise (later changes): the other turn sign or plate side, the nub on a sphere first
/// turned a quarter about z, and 1e-4 and 2e-4 rad, where the join itself is refused.
#[test]
fn a_round_on_a_turned_spheres_rim_builds() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let (r, f) = (0.975, 0.3);
    // the plate on the face's positive side (#21940's part); turned the other way, or with
    // the plate on the other side, the rim is split otherwise and still fails (a later change)
    let nub_and_socket = [(BooleanOp::Union, 1.0), (BooleanOp::Subtract, 1.0)];
    for radians in [1e-5_f64, 3e-5, 5e-4, 1e-3, 1e-2, 0.1, 0.2, 0.23, 0.245, 0.3] {
        for (op, side) in nub_and_socket {
            let case = format!("sphere turned {radians} rad about x, {op:?} on {side}");
            let moves = [turn_about(0, radians.to_degrees())];
            round_sphere_rim(&case, r, f, 1, side, &moves, op);
        }
    }
    // the sphere first turned a quarter about z: its seam leaves the rim's vertex across the
    // face, over the sphere's top and back down to the pole, and crosses the contact line, so
    // it stays the Join's side edge (`seams_short_of_rails`' farthest point): the socket builds
    // as before (the nub still fails there, as on main: a later change)
    for radians in [1e-2_f64, 0.1] {
        let case = format!("sphere turned 90 about z then {radians} rad about x, socket");
        let moves = [turn_about(2, 90.0), turn_about(0, radians.to_degrees())];
        round_sphere_rim(&case, r, f, 1, 1.0, &moves, BooleanOp::Subtract);
    }
}

/// #18826's socket: a sphere of radius 1 cut with its centre on a block's face, its rim
/// rounded by 0.1, 0.2 and 0.3, and the same as a nub; then the reported part, with a
/// vertical channel (radius 0.9, its axis 0.35 outside the face) cut across the socket's top,
/// which takes the rim's top from x = -0.829 to 0.829. The channelled round has no closed
/// form; it must build a valid solid that takes less than the whole ring.
#[test]
fn a_round_on_a_rim_through_a_spheres_poles_joins_at_the_poles() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_sphere, BooleanOp};
    all_fixes();
    for (op, side) in NUB_AND_SOCKET {
        for f in [0.1, 0.2, 0.3] {
            round_sphere_rim(
                &format!("{op:?} on {side}, f {f}"),
                1.0,
                f,
                1,
                side,
                &[],
                op,
            );
        }
    }
    let block = make_box([-5.0, 0.0, 0.0], [10.0, 5.0, 10.0]).unwrap();
    let channel = make_cylinder([0.0, -0.35, 5.0], 0.9, 6.0).unwrap();
    let b = boolean(block, channel, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let socket = make_sphere([0.0, 0.0, 5.0], 1.0).unwrap();
    let b = boolean(b, socket, BooleanOp::Subtract).unwrap().unwrap();
    let half_width = (0.81_f64 - 0.35 * 0.35).sqrt();
    let (k, brep) = kernel_copy(&b);
    let mut edges = Vec::new();
    for degrees in [20.0_f64, -45.0, -135.0, 200.0] {
        let t = degrees.to_radians();
        let q = Vec3::new(det::cos(t), 0.0, 5.0 + det::sin(t));
        assert!(det::sin(t) < 0.0 || det::cos(t).abs() > half_width);
        let e = brep
            .edge_list()
            .iter()
            .position(|&e| {
                edge_closest_point(&k, &brep, e, q)
                    .unwrap()
                    .closest
                    .distance
                    < 1e-9
            })
            .unwrap();
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    assert_eq!(edges.len(), 3, "the channelled rim's edges");
    let taken = -round_rim("the channelled socket", &b, &edges, 0.2, None);
    assert!(
        taken > 0.0 && taken < sphere_on_plane_round(1.0, 0.2),
        "the channelled socket's round took {taken}"
    );
}

/// acid-9's tower: the loft with straight rulings from the 40 x 40 square at z = 0 to the
/// same square turned 45 degrees at z = 100 (each corner to the corner 45 degrees further
/// round, so its four sides are twisted ruled faces), bored through by a cylinder of radius
/// 18.47 and kept inside the sphere of radius 55 about (0, 0, 50), which trims its eight
/// corners. The sphere is first turned `turn` degrees about z: its seam, the meridian at
/// azimuth `turn`, crosses the top corner at azimuth 0 when `turn` is 0 and no corner when
/// it is 22.5. That is no geometry: only how the sphere's face is named.
fn twisted_tower(turn: f64) -> Body {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::{loft, Curve as C};
    use solidcore_ops::{make_sphere, BooleanOp};
    let square = |z: f64, from: f64| {
        let corner = |i: usize| {
            let a = (from + 90.0 * i as f64).to_radians();
            [
                20.0 * 2.0_f64.sqrt() * det::cos(a),
                20.0 * 2.0_f64.sqrt() * det::sin(a),
                z,
            ]
        };
        (0..4)
            .map(|i| C::Line {
                start: corner(i),
                end: corner(i + 1),
            })
            .collect::<Vec<_>>()
    };
    let tower = loft(&[square(0.0, 45.0), square(100.0, 90.0)], 1, true).unwrap();
    let bore = make_cylinder([0.0, 0.0, -1.0], 18.47, 102.0).unwrap();
    let tower = boolean(tower, bore, BooleanOp::Subtract).unwrap().unwrap();
    let sphere = make_sphere([0.0, 0.0, 50.0], 55.0).unwrap();
    sphere.transform(&turn_about(2, turn)).unwrap();
    boolean(tower, sphere, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// acid-9's picks: a point on each edge where the sphere meets a twisted face, near both ends
/// of each face's bottom and top edges (the points of `cad-acid-tests`' `solidcraft/acid.py`,
/// found there by bisection along the rulings).
const TOWER_PICKS: [[f64; 3]; 16] = [
    [18.727901831, 20.184356381, 2.388473554],
    [-0.093587256, 27.534229441, 97.611526446],
    [-19.40346417, 19.535816536, 2.388473554],
    [-27.515121653, 1.029868889, 97.611526446],
    [-20.184356381, 18.727901831, 2.388473554],
    [-27.534229441, -0.093587256, 97.611526446],
    [-19.535816536, -19.40346417, 2.388473554],
    [-1.029868889, -27.515121653, 97.611526446],
    [-18.727901831, -20.184356381, 2.388473554],
    [0.093587256, -27.534229441, 97.611526446],
    [19.40346417, -19.535816536, 2.388473554],
    [27.515121653, -1.029868889, 97.611526446],
    [20.184356381, -18.727901831, 2.388473554],
    [27.534229441, 0.093587256, 97.611526446],
    [19.535816536, 19.40346417, 2.388473554],
    [1.029868889, 27.515121653, 97.611526446],
];

/// acid-9 (the twisted tower's R 1 rounds where its sphere meets its ruled faces): the
/// sphere's seam crosses the top corner at azimuth 0, splitting the edge with the face on
/// its one side, so the tangent chain takes 17 edges. The rounds of the two edges at that
/// corner are mitred at the loft's corner ruling, and their rails cross on the sphere just
/// past the seam: the corner solved that point with the name its own solve landed on, a
/// period away from the other edge's edge use, the trace sorted it past that edge's far end
/// and, running along the edge use's parameters, never reached it ("Fillet Surface
/// Computation Failure", the trace touching its domain's boundary again). A rail end now
/// takes the name nearest its edge use's trim curve at the rail's end. Turning the sphere
/// 22.5 degrees moves its seam off every corner (16 edges) and changes no geometry, so both
/// build a valid solid and take the same volume off: each body's faces lie within the
/// body's tolerance (1e-5) of the same exact surfaces, so the volumes differ by at most
/// that tolerance times the rounds' area, under pi r L with L the edges' length, each of
/// the 16 under 30 long (an edge runs on its face from the corner ruling to the cap or
/// base), 0.0151.
#[test]
fn rounds_mitred_beside_a_sphere_seam_take_what_they_take_off_it() {
    all_fixes();
    let r = 1.0;
    let bound = 1e-5 * PI * r * 16.0 * 30.0;
    let mut taken = Vec::new();
    for (turn, count) in [(0.0, 17), (22.5, 16)] {
        let case = format!("the sphere turned {turn} degrees");
        let b = twisted_tower(turn);
        let picks: Vec<usize> = TOWER_PICKS.iter().map(|&p| nearest_edge(&b, p)).collect();
        let chain = tangent_chain(&b, None, &picks, &[], HALF_DEGREE).unwrap();
        assert!(chain.undecided.is_empty(), "{case}: {chain:?}");
        assert_eq!(chain.members.len(), count, "{case}: the rounded edges");
        let before = b.volume(1e-10).unwrap();
        blend(
            &b,
            Blend::Round,
            &chain.members,
            &vec![r; chain.members.len()],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{case}: the rounds do not build: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "{case}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        let after = b.volume(1e-10).unwrap();
        assert!(after < before, "{case}: the rounds took nothing off");
        taken.push(before - after);
    }
    assert!(
        (taken[0] - taken[1]).abs() <= bound,
        "the rounds took {} off with the seam at the corner, {} with it clear",
        taken[0],
        taken[1]
    );
}

/// The poles' rounding noise grows with the square of the radius (|du x dv| at an exact pole
/// is 6e-11 at radius 0.975 and 1.3e-8 at 20), so a test of the parameterisation's singularity
/// against a fixed limit lets the first-order step back in from radius 17 or so up. The foot
/// is found in 3D at every size: the rim of a sphere of radius 0.01 to 100 builds, nub and
/// socket, with the round a fixed share of the radius.
#[test]
fn a_round_on_a_sphere_s_rim_through_its_poles_builds_at_any_size() {
    all_fixes();
    for r in [0.01, 20.0, 40.0, 100.0] {
        for (op, side) in NUB_AND_SOCKET {
            let case = format!("radius {r}, {op:?} on {side}");
            round_sphere_rim(&case, r, 0.3 * r / 0.975, 1, side, &[], op);
        }
    }
}

/// A sphere tilted about x by 1e-9 to 1e-6 radians: its poles leave the rim by that much, and
/// the rim's vertices sit beside them, where the sphere's parameterisation is nearly singular.
/// The first-order step there was up to 5e7 in longitude; the 3D foot is unaffected.
#[test]
fn a_round_on_a_sphere_s_rim_with_its_poles_beside_the_rim_builds() {
    all_fixes();
    for tilt in [1e-9_f64, 1e-8, 1e-7, 1e-6] {
        for seam in [0.0, 90.0] {
            for (op, side) in NUB_AND_SOCKET {
                let case = format!("tilt {tilt:e} rad, seam turned {seam}, {op:?} on {side}");
                let moves = [turn_about(2, seam), turn_about(0, tilt.to_degrees())];
                round_sphere_rim(&case, 0.975, 0.3, 1, side, &moves, op);
            }
        }
    }
}

/// A sphere turned about the face's normal: its poles stay on the rim, at other places. At 5
/// degrees a rim vertex lies 5 degrees from a pole, where the parameterisation is regular
/// (|du x dv| = 1.37) but the first-order step of -0.62 in u carried the foot across the pole
/// onto the wrong meridian. With the seam turned 200 degrees a join lies on the sphere's seam,
/// and the foot found in 3D must keep to the edge use's side of it (u = 1.0086, not 0.0086).
#[test]
fn a_round_on_a_sphere_s_rim_turned_about_the_face_normal_builds() {
    all_fixes();
    for turn in [5.0, 30.0, 137.0] {
        for seam in [0.0, 200.0] {
            for (op, side) in NUB_AND_SOCKET {
                let case = format!("turned {turn} about y, seam turned {seam}, {op:?} on {side}");
                let moves = [turn_about(2, seam), turn_about(1, turn)];
                round_sphere_rim(&case, 0.975, 0.3, 1, side, &moves, op);
            }
        }
    }
}

/// Half a capsule: the cylinder of radius 5 from z = 0 to 10 joined with the spheres of radius
/// 5 about its ends' centres, less everything below y = 0. The cut face's outline is one
/// closed tangent chain: the lines x = 5 and x = -5 along the cylinder and, on each sphere, the
/// half circle in y = 0, which the spheres' poles (on the z axis) split into two quarters.
fn half_capsule() -> Body {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_sphere, BooleanOp};
    let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let b = boolean(c, make_sphere([0.0; 3], 5.0).unwrap(), BooleanOp::Union)
        .unwrap()
        .unwrap();
    let b = boolean(
        b,
        make_sphere([0.0, 0.0, 10.0], 5.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let cut = make_box([-10.0, -10.0, -10.0], [20.0, 10.0, 30.0]).unwrap();
    boolean(b, cut, BooleanOp::Subtract).unwrap().unwrap()
}

/// The section a blend of offsets `plane` (from the cut face y = 0) and `round` (from the
/// curved face) takes off where y = 0 meets a circle of radius 5 about the origin, the body
/// being the disc's half y >= 0: its area and its first moment about x = 0. The point at those
/// offsets is c = (sqrt((5 - round)^2 - plane^2), plane); its feet are (c.x, 0) on the plane
/// and 5 c / |c| on the circle, at angle `th`. A chamfer takes the triangle of the edge (5, 0)
/// and the feet, with the circle's segment between angles 0 and `th`; a round takes that
/// less the ball's segment its two feet cut off (from angle -pi/2 to `th` about c). Every
/// section of the half capsule's outline is this one: along a line in its plane z = const,
/// along an arc in the half plane through its sphere's centre and the y axis, x being the
/// distance from that axis.
fn capsule_section(plane: f64, round: f64, ball: bool) -> (f64, f64) {
    let r = 5.0_f64;
    // a circle's segment between angles a0 and a1: area, and its centroid's x about the centre
    let segment = |radius: f64, a0: f64, a1: f64| {
        let t = a1 - a0;
        let area = 0.5 * radius * radius * (t - det::sin(t));
        let d = 4.0 * radius * det::powi(det::sin(0.5 * t), 3) / (3.0 * (t - det::sin(t)));
        (area, d * det::cos(0.5 * (a0 + a1)))
    };
    let cx = (det::powi(r - round, 2) - plane * plane).sqrt();
    let s = r / (r - round);
    let foot = (cx * s, plane * s);
    let th = det::atan2(foot.1, foot.0);
    let triangle = 0.5 * (r - cx) * foot.1;
    let (sa, sx) = segment(r, 0.0, th);
    let mut area = triangle + sa;
    let mut moment = triangle * (r + cx + foot.0) / 3.0 + sa * sx;
    if ball {
        let (ba, bx) = segment(plane, -0.5 * PI, th);
        area -= ba;
        moment -= ba * (cx + bx);
    }
    (area, moment)
}

/// [`capsule_section`] for a chamfer whose distances are measured on the faces, each the
/// straight line from the edge to its foot: `on_plane` along the cut face from the edge (5, 0),
/// to the foot (`5 - on_plane`, 0), and the chord `on_arc` round the circle of radius 5, a turn
/// `th = 2 asin(on_arc / 10)`, to the foot 5 (cos th, sin th). The chamfer takes the triangle of the edge and the two feet, with the
/// circle's segment between angles 0 and `th`: its area, and its first moment about x = 0.
fn capsule_chamfer_section(on_plane: f64, on_arc: f64) -> (f64, f64) {
    let r = 5.0_f64;
    let th = 2.0 * det::asin(on_arc / (2.0 * r));
    let t = th;
    let sa = 0.5 * r * r * (t - det::sin(t));
    let d = 4.0 * r * det::powi(det::sin(0.5 * t), 3) / (3.0 * (t - det::sin(t)));
    let sx = d * det::cos(0.5 * th);
    let foot = (r * det::cos(th), r * det::sin(th));
    let triangle = 0.5 * on_plane * foot.1;
    (
        triangle + sa,
        triangle * (r + (r - on_plane) + foot.0) / 3.0 + sa * sx,
    )
}

/// The half capsule's volume: half the cylinder and half of each of two hemispheres.
const HALF_CAPSULE: f64 = 0.5 * PI * 25.0 * 10.0 + 2.0 * PI * 125.0 / 3.0;

/// An unequal chamfer of the half capsule's whole outline, the first size along the cut face,
/// was refused (then reported as "the chamfer size", status 1007). The chain is measured at its narrowest
/// wedge, a right angle all round, and lifted to where unequal sizes do not fold, from each
/// edge's widest wedge, which is bounded by its faces' normals enclosed along it. On a quarter
/// arc that ends at a sphere's pole the normal `S_u x S_v` vanishes there, so the piece of the
/// arc that holds the pole bounds no cosine however often it is halved: the bound was a half
/// turn, and a chamfer at a wedge of pi has no definition. A sphere's normal is now enclosed
/// by its definition, `S - c`, and every arc is bounded at a right angle. At that wedge the
/// first size is the setback along the cut face and the second the chord from the edge round
/// the curved faces. The chamfer takes off the section of [`capsule_chamfer_section`] along the two
/// lines (10 each) and, by Pappus, turned through pi about each sphere's centre.
#[test]
fn an_unequal_chamfer_of_a_half_capsule_s_outline_is_measured_at_a_right_angle() {
    use solidcore::blend::chamfer_side::widest_wedge_bound;
    all_fixes();
    let b = half_capsule();
    let line = edge_at(&b, [5.0, 0.0, 5.0]);
    let chain = tangent_chain(&b, None, &[line], &[], 10f64.to_radians())
        .unwrap()
        .members;
    assert_eq!(chain.len(), 6, "two lines and four quarter arcs");
    let (k, mut brep) = kernel_copy(&b);
    let edges = brep.edge_list().to_vec();
    for &e in &chain {
        let w = widest_wedge_bound(&k, &mut brep, edges[e], 1e-9).unwrap();
        assert!(
            w.wedge >= 0.5 * PI && w.wedge - 0.5 * PI < 1e-6,
            "edge {e}: {w:?}"
        );
    }
    for (flat, round) in [(2.0, 1.0), (1.0, 2.0)] {
        let b = half_capsule();
        let chain = tangent_chain(&b, None, &[line], &[], 10f64.to_radians())
            .unwrap()
            .members;
        let along: Vec<usize> = chain
            .iter()
            .map(|&e| {
                let [(f0, l0), (f1, _)] = edge_faces_along(&b, e, [0.0, -1.0, 0.0]).unwrap();
                if l0 > 0.5 {
                    f0
                } else {
                    f1
                }
            })
            .collect();
        chamfer_sides(&b, &chain, &along, flat, ChamferSecond::Distance(round)).unwrap();
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "{flat}/{round}"
        );
        let (area, moment) = capsule_chamfer_section(flat, round);
        let want = HALF_CAPSULE - 20.0 * area - 2.0 * PI * moment;
        assert!(
            rel(volume(&b), want) < 1e-9,
            "{flat}/{round}: {} against {want}",
            volume(&b)
        );
    }
}

/// #17594's slab: the top 1.206 of a hexagonal boss whose six upright corners are rounds of
/// radius 1 (axes on the circle of radius `HEX_RC` about (0, -69.5), top z = 30.706, bottom
/// z = 29.5), cut from the imported part as SolidCraft traced it (`b1`).
fn hex_slab() -> Body {
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/issue_17594_hex_slab.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b1"].clone()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// The radius of the circle the slab's corner axes stand on: 2 x 5.928203230275 / sqrt(3).
const HEX_RC: f64 = 6.845_299_461_620_161;

/// #17594: the slab's top rim (six straight edges and the six corner rounds' arcs, one
/// tangent chain) rounded at the corners' own radius, r 1. Along each arc the ball touches the
/// corner's cylinder all round its equator, so its centre stays on the corner's axis: the
/// piece is a sphere of radius 1 about the axis 1 below the top (the round's arc turned about
/// the axis, a torus with no hole). Each
/// straight round removes `(1 - pi/4) HEX_RC` (its section over the side between the axes),
/// each corner `pi/6 - pi/9 = pi/18` (the 60 degree sector of the unit cylinder 1 high less
/// that of the upper half ball). On main, at the one corner whose round has the top as its
/// first face, the turn was taken from the top's rail point, the ball's pole on the axis, and
/// the section to the next straight round came out a curve up to 0.61 off its meridian and
/// 0.21 off that round's cylinder: the check finds that gap, and the volume is off where the
/// faces miss each other (the slab lost 9.674 for 9.861; the whole part gained 5.85).
#[test]
fn a_hex_rim_rounded_at_its_corner_rounds_radius_closes_on_six_spheres() {
    rig_fixes();
    let b = hex_slab();
    let before = b.volume(1e-11).unwrap();
    let top = 30.706;
    let corners: Vec<[f64; 2]> = (0..6)
        .map(|i| {
            let a = (90.0 - 60.0 * f64::from(i)).to_radians();
            [HEX_RC * det::cos(a), -69.5 + HEX_RC * det::sin(a)]
        })
        .collect();
    // the arc about corner `i`: its middle, one out from the axis, away from the centre
    let arc = |i: usize| {
        let c = corners[i];
        let (dx, dy) = (c[0], c[1] + 69.5);
        nearest_edge(&b, [c[0] + dx / HEX_RC, c[1] + dy / HEX_RC, top])
    };
    // the side from corner `i` to the next: its middle, one out from the axes' midpoint
    let side = |i: usize| {
        let (c, n) = (corners[i], corners[(i + 1) % 6]);
        let m = [0.5 * (c[0] + n[0]), 0.5 * (c[1] + n[1])];
        let (mx, my) = (m[0], m[1] + 69.5);
        let len = det::hypot(mx, my);
        nearest_edge(&b, [m[0] + mx / len, m[1] + my / len, top])
    };
    // in SolidCraft's order: the picked side x = 6.928, then its tangent chain outward both
    // ways (the order the chain's start and its corners are taken in)
    let rim = [
        side(1),
        arc(1),
        arc(2),
        side(0),
        side(2),
        arc(0),
        arc(3),
        side(5),
        side(3),
        arc(5),
        arc(4),
        side(4),
    ];
    let mut distinct = rim.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 12, "the rim's twelve edges");
    blend(&b, Blend::Round, &rim, &[1.0], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // the slab's 14 faces and the twelve rounds; the sides' 12 upright edges, the bottom's
    // 12, the rounds' 12 contacts with the walls, 6 on the top and their 12 sections; the
    // bottom's 12 vertices, the contacts' 12 ends and the six poles on the top
    assert_eq!(b.counts().unwrap(), [26, 54, 30]);
    // the top, the bottom and the six sides; the six corner walls and the six straight
    // rounds, cylinders; the six corner pieces, each the arc turned about its corner's axis
    // (26 in all: no face of another kind)
    let (_, brep) = kernel_copy(&b);
    for &f in brep.face_list() {
        if let SurfaceKind::Cone(c) = brep.face(f).unwrap().surface.as_ref().unwrap().kind() {
            assert!(c.is_cylinder(), "face {f:?} on a cone");
        }
    }
    let count = |name: &str| {
        brep.face_list()
            .iter()
            .filter(|&&f| {
                surface_kind_name(brep.face(f).unwrap().surface.as_ref().unwrap()) == name
            })
            .count()
    };
    assert_eq!(
        [
            count("plane"),
            count("cone"),
            count("surface-of-revolution")
        ],
        [8, 12, 6]
    );
    // each surface of revolution is the ball about its own corner's axis point 1 below the
    // top: a 7 x 7 grid over its face's domain lies on that unit sphere
    let (k, _) = kernel_copy(&b);
    let mut at_corner = Vec::new();
    for &f in brep.face_list() {
        let s = brep.face(f).unwrap().surface.as_ref().unwrap();
        if surface_kind_name(s) != "surface-of-revolution" {
            continue;
        }
        let d = solidcore::topology::face::uv_domain(&brep, f).unwrap();
        let mid = s
            .evaluate_point(
                &k,
                Point2::new(0.5 * (d.u_min() + d.u_max()), 0.5 * (d.v_min() + d.v_max())),
            )
            .unwrap();
        let (i, c) = corners
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let da = det::hypot(a.1[0] - mid.x, a.1[1] - mid.y);
                let db = det::hypot(b.1[0] - mid.x, b.1[1] - mid.y);
                da.total_cmp(&db)
            })
            .unwrap();
        at_corner.push(i);
        let centre = Vec3::new(c[0], c[1], top - 1.0);
        for a in 0..7 {
            for e in 0..7 {
                let u = d.u_min() + (d.u_max() - d.u_min()) * f64::from(a) / 6.0;
                let v = d.v_min() + (d.v_max() - d.v_min()) * f64::from(e) / 6.0;
                let p = s.evaluate_point(&k, Point2::new(u, v)).unwrap();
                let off = (p.distance(centre) - 1.0).abs();
                assert!(
                    off <= 1e-9,
                    "face {f:?} at corner {i}: {off:e} off its ball"
                );
            }
        }
    }
    at_corner.sort_unstable();
    assert_eq!(at_corner, [0, 1, 2, 3, 4, 5], "one sphere at each corner");
    let removed = 6.0 * ((1.0 - PI / 4.0) * HEX_RC + PI / 18.0);
    let after = b.volume(1e-11).unwrap();
    assert!(
        (before - after - removed).abs() <= 1e-9 * removed,
        "removed {}, the closed form {removed}",
        before - after
    );
}

/// #19502: a 1 thick wall (x 0…50, z 9…10) joined on a 1 thick plate (x −1…0, z 0…10), the
/// wall's end flush with the plate's side (y = 0) and its top with the plate's top (z = 10).
/// Both long edges of the wall's end, rounded half its thickness, are a full round: the two
/// rounds' rails meet along z = 9.5 from x = 0 to 50, where the lower round ends on the
/// plate, while the top round runs on over the plate's top to x = −1. Each round takes
/// (1 − π/4) r² of the section along its edge (51 and 50 long), so the volume is
/// 1200 − (1 − π/4) r² · 101 at every r up to 0.5, the full round included.
///
/// With a second plate at the wall's other end (x 50…51) the top round runs 52 long and its
/// rail meets the lower one's in its middle third: 1400 − (1 − π/4) r² · 102. Both in either
/// order of the edges.
#[test]
fn a_full_round_whose_rails_meet_along_part_of_one_of_them() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    // (plates' corners in x, volume before rounding, top edge's length)
    let parts: [(&[f64], f64, f64); 2] = [(&[-1.0], 1200.0, 51.0), (&[-1.0, 50.0], 1400.0, 52.0)];
    for (plates, volume, top) in parts {
        for reversed in [false, true] {
            for r in [0.25, 0.4999, 0.5] {
                let case = format!("plates {plates:?}, reversed {reversed}, r {r}");
                let mut b = make_box([0.0, 0.0, 9.0], [50.0, 20.0, 1.0]).unwrap();
                for &x in plates {
                    let plate = make_box([x, 0.0, 0.0], [1.0, 20.0, 10.0]).unwrap();
                    b = solidcore_ops::boolean::boolean(b, plate, solidcore_ops::BooleanOp::Union)
                        .unwrap()
                        .unwrap();
                }
                let mut edges = [
                    edge_at(&b, [25.0, 0.0, 10.0]),
                    edge_at(&b, [25.0, 0.0, 9.0]),
                ];
                if reversed {
                    edges.reverse();
                }
                blend(&b, Blend::Round, &edges, &[r, r], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{case}: {report}");
                let want = volume - (1.0 - PI / 4.0) * r * r * (top + 50.0);
                let got = b.volume(1e-11).unwrap();
                assert!(
                    (got - want).abs() <= 1e-9 * want,
                    "{case}: {got} vs closed form {want}"
                );
            }
        }
    }
}

/// The twelve edges of the box from the origin to `size`, by their midpoints.
fn box_edges(b: &Body, size: [f64; 3]) -> Vec<usize> {
    let [x, y, z] = size;
    let mut points = Vec::new();
    for (v, w) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        points.push([x / 2.0, v * y, w * z]);
        points.push([v * x, y / 2.0, w * z]);
        points.push([v * x, w * y, z / 2.0]);
    }
    points.into_iter().map(|p| edge_at(b, p)).collect()
}

/// #23551: a plate, all twelve edges rounded at half its thickness, is the rectangle at its
/// mid-plane (less the radius all round) swelled by the radius: each side face a half
/// cylinder, the edges across the thickness keeping no round of their own, each corner an
/// eighth of a ball. By Steiner's formula for a rectangle of area A and perimeter P swelled by r
/// the volume is 2 r A + P pi r^2 / 2 + 4 pi r^3 / 3 and the area 2 A + P pi r + 4 pi r^2: for
/// 40 x 30 x 6 at r 3, 4896 + 558 pi and 1632 + 384 pi. It holds with the thickness along each
/// axis and in any order of the edges. Just under the full round, r 2.99 builds as before.
#[test]
fn a_plate_s_twelve_edges_at_half_its_thickness_are_a_full_round() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    // (size, radius, the thickness's axis)
    let plates: [([f64; 3], f64, usize); 4] = [
        ([40.0, 30.0, 6.0], 3.0, 2),
        ([50.0, 20.0, 4.0], 2.0, 2),
        ([6.0, 40.0, 30.0], 3.0, 0),
        ([40.0, 6.0, 30.0], 3.0, 1),
    ];
    for (size, r, thin) in plates {
        for reversed in [false, true] {
            let case = format!("{size:?} r {r}, reversed {reversed}");
            let b = make_box([0.0; 3], size).unwrap();
            let mut edges = box_edges(&b, size);
            if reversed {
                edges.reverse();
            }
            let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            assert_eq!(b.counts().unwrap(), [18, 32, 16], "{case}");
            assert_eq!(made.made.len(), 16, "{case}: {made:?}");
            assert!(made.dropped.iter().all(|d| !d), "{case}: {made:?}");
            let [a, c] = match thin {
                0 => [size[1], size[2]],
                1 => [size[0], size[2]],
                _ => [size[0], size[1]],
            };
            let (area, perimeter) = ((a - 2.0 * r) * (c - 2.0 * r), 2.0 * (a + c - 4.0 * r));
            let want = 2.0 * r * area + perimeter * PI * r * r / 2.0 + 4.0 * PI * r * r * r / 3.0;
            assert!(
                rel(volume(&b), want) < 1e-9,
                "{case}: volume {} vs {want}",
                volume(&b)
            );
            let want = 2.0 * area + perimeter * PI * r + 4.0 * PI * r * r;
            let got = b.area(1e-8).unwrap();
            assert!(rel(got, want) < 1e-9, "{case}: area {got} vs {want}");
        }
    }
    let size = [40.0, 30.0, 6.0];
    let b = make_box([0.0; 3], size).unwrap();
    let edges = box_edges(&b, size);
    blend(&b, Blend::Round, &edges, &[2.99], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// solidcore#3577: a plate whose upright faces meet at any angle, all its edges rounded at half
/// its thickness, is a full round too. Rounding all edges of a convex solid at one radius r is
/// its opening (shrink by r, then swell by r), whatever its corners' angles, so the solid is the
/// outline shrunk by r at the mid-plane and swelled by r. By Steiner's formula for a convex
/// polygon of area A and perimeter P shrunk by r, with exterior angles `e_i`, the shrunk polygon
/// has area A - P r + r^2 S and perimeter P - 2 r S, where S is the sum of `tan(e_i / 2)`; the
/// solid's volume and area then follow as for the rectangle above. The cases: the issue's plate
/// 100 x 100 x 20 with its upright corners chamfered 32 (135 degree corners), a triangle (60),
/// a regular hexagon (120), an irregular pentagon, a square with one corner chamfered (90 and
/// 135 together) and a parallelogram (about 72 and 108), each in both orders of the edges.
#[test]
fn a_plate_with_corners_that_are_not_square_at_half_its_thickness_is_a_full_round() {
    type Plate = (&'static str, Vec<(f64, f64)>, f64);
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let hexagon: Vec<(f64, f64)> = (0..6)
        .map(|i| {
            let a = f64::from(i) * PI / 3.0;
            (50.0 * a.cos(), 50.0 * a.sin())
        })
        .collect();
    // (name, the outline counter-clockwise, the thickness); the radius is half the thickness
    let plates: Vec<Plate> = vec![
        (
            "chamfered square (the issue)",
            vec![
                (-18.0, -50.0),
                (18.0, -50.0),
                (50.0, -18.0),
                (50.0, 18.0),
                (18.0, 50.0),
                (-18.0, 50.0),
                (-50.0, 18.0),
                (-50.0, -18.0),
            ],
            20.0,
        ),
        (
            "triangle",
            vec![(-60.0, -40.0), (60.0, -40.0), (0.0, 64.0)],
            20.0,
        ),
        ("regular hexagon", hexagon, 20.0),
        (
            "pentagon",
            vec![
                (-50.0, -40.0),
                (45.0, -45.0),
                (60.0, 20.0),
                (0.0, 55.0),
                (-55.0, 10.0),
            ],
            20.0,
        ),
        (
            "square, one corner chamfered",
            vec![
                (-50.0, -50.0),
                (50.0, -50.0),
                (50.0, 18.0),
                (18.0, 50.0),
                (-50.0, 50.0),
            ],
            20.0,
        ),
        (
            "parallelogram",
            vec![(0.0, 0.0), (40.0, 0.0), (50.0, 30.0), (10.0, 30.0)],
            6.0,
        ),
    ];
    for (name, corners, thickness) in &plates {
        let r = thickness / 2.0;
        let n = corners.len();
        let (mut area, mut perimeter, mut turns) = (0.0, 0.0, 0.0);
        for i in 0..n {
            let (p, q, o) = (corners[(i + n - 1) % n], corners[i], corners[(i + 1) % n]);
            area += (q.0 * o.1 - o.0 * q.1) / 2.0;
            perimeter += (o.0 - q.0).hypot(o.1 - q.1);
            let (a, b) = ((q.0 - p.0, q.1 - p.1), (o.0 - q.0, o.1 - q.1));
            turns += ((a.0 * b.1 - a.1 * b.0).atan2(a.0 * b.0 + a.1 * b.1) / 2.0).tan();
        }
        let (shrunk_area, shrunk_perimeter) = (
            area - perimeter * r + r * r * turns,
            perimeter - 2.0 * r * turns,
        );
        let want_volume = 2.0 * r * shrunk_area
            + shrunk_perimeter * PI * r * r / 2.0
            + 4.0 * PI * r * r * r / 3.0;
        let want_area = 2.0 * shrunk_area + shrunk_perimeter * PI * r + 4.0 * PI * r * r;
        for reversed in [false, true] {
            let case = format!("{name} r {r}, reversed {reversed}");
            let profile: Vec<_> = (0..n)
                .map(|i| segment(corners[i], corners[(i + 1) % n]))
                .collect();
            let b = swept(&profile, *thickness);
            let mut edges: Vec<usize> = (0..b.counts().unwrap()[1]).collect();
            if reversed {
                edges.reverse();
            }
            let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            assert!(made.dropped.iter().all(|d| !d), "{case}: {made:?}");
            assert!(
                rel(volume(&b), want_volume) < 1e-9,
                "{case}: volume {} vs {want_volume}",
                volume(&b)
            );
            let got = b.area(1e-8).unwrap();
            assert!(
                rel(got, want_area) < 1e-9,
                "{case}: area {got} vs {want_area}"
            );
        }
    }
}

/// #23551's two turns are for a plate's full round only: whatever else the kernel refuses as
/// taking a face whole stays refused as before (above the full round, faces that become a
/// point, a chamfer, unequal radii, open corners, a setback, a concave corner, uprights that
/// are not square to the top and bottom, swept turns).
#[test]
fn what_is_not_a_plate_s_full_round_stays_refused() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let plate = [40.0, 30.0, 6.0];
    let all = |size: [f64; 3]| {
        let b = make_box([0.0; 3], size).unwrap();
        let edges = box_edges(&b, size);
        (b, edges)
    };
    let mut got: Vec<(&str, Result<solidcore_ops::Blended, Error>)> = Vec::new();
    let (b, e) = all(plate);
    got.push((
        "plate r 3.01",
        blend(&b, Blend::Round, &e, &[3.01], &[], Corners::Filled),
    ));
    let (b, e) = all([6.0, 6.0, 6.0]);
    got.push((
        "cube 6 r 3",
        blend(&b, Blend::Round, &e, &[3.0], &[], Corners::Filled),
    ));
    let (b, e) = all([6.0, 6.0, 40.0]);
    got.push((
        "bar 6 x 6 x 40 r 3",
        blend(&b, Blend::Round, &e, &[3.0], &[], Corners::Filled),
    ));
    let (b, e) = all(plate);
    got.push((
        "plate chamfer 3",
        blend(&b, Blend::Chamfer, &e, &[3.0], &[], Corners::Filled),
    ));
    let (b, e) = all(plate);
    // box_edges lists the uprights third in each group of three
    let sizes: Vec<f64> = (0..12)
        .map(|i| if i % 3 == 2 { 2.0 } else { 3.0 })
        .collect();
    got.push((
        "plate uprights r 2",
        blend(&b, Blend::Round, &e, &sizes, &[], Corners::Filled),
    ));
    let (b, e) = all(plate);
    got.push((
        "plate open corners",
        blend(&b, Blend::Round, &e, &[3.0], &[], Corners::Open),
    ));
    let (b, e) = all(plate);
    let back = [SetBack {
        vertex: 0,
        distance: 4.0,
    }];
    got.push((
        "plate setback",
        blend(&b, Blend::Round, &e, &[3.0], &back, Corners::Filled),
    ));
    let b = make_box([0.0; 3], plate).unwrap();
    let notch = make_box([20.0, 15.0, -1.0], [21.0, 16.0, 8.0]).unwrap();
    let b = solidcore_ops::boolean::boolean(b, notch, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let e: Vec<usize> = (0..b.counts().unwrap()[1]).collect();
    got.push((
        "L plate r 3",
        blend(&b, Blend::Round, &e, &[3.0], &[], Corners::Filled),
    ));
    // uprights not square to the top and bottom: a parallelogram plate swept on a slant has
    // corner balls that are one point too (solidcore#3577 builds the upright one)
    let corners = [(0.0, 0.0), (40.0, 0.0), (50.0, 30.0), (10.0, 30.0)];
    let profile: Vec<_> = (0..4)
        .map(|i| segment(corners[i], corners[(i + 1) % 4]))
        .collect();
    let slant = Vec3::new(0.3, 0.0, 1.0);
    let slant = slant * (1.0 / slant.length());
    let b = swept_along(&profile, slant, 6.0 / slant.z);
    let e: Vec<usize> = (0..b.counts().unwrap()[1]).collect();
    got.push((
        "leaning parallelogram plate r 3",
        blend(&b, Blend::Round, &e, &[3.0], &[], Corners::Filled),
    ));
    let (b, e) = all(plate);
    let options = BlendOptions {
        turn: Turn::Swept,
        ..BlendOptions::default()
    };
    got.push((
        "plate swept turns",
        blend_with(&b, Blend::Round, &e, &[3.0], &[], Corners::Filled, options),
    ));
    // as main refuses each (main 23ccfa4da21); the leaning parallelogram reaches the
    // squareness check
    // and the swept turns the request's own
    let want: [(&str, FitKind, Option<solidcore_ops::RoomReason>); 10] = [
        (
            "plate r 3.01",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        (
            "cube 6 r 3",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        (
            "bar 6 x 6 x 40 r 3",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        (
            "plate chamfer 3",
            FitKind::Distance,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        ("plate uprights r 2", FitKind::Radius, None),
        (
            "plate open corners",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        (
            "plate setback",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        (
            "L plate r 3",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        (
            "leaning parallelogram plate r 3",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
        (
            "plate swept turns",
            FitKind::Radius,
            Some(solidcore_ops::RoomReason::FaceConsumed),
        ),
    ];
    assert_eq!(got.len(), want.len());
    for ((case, r), (named, fit, reason)) in got.iter().zip(want) {
        assert_eq!(*case, named);
        match r {
            Err(Error::TooLarge {
                size,
                kind,
                why,
                builds,
                ..
            }) if reason.is_some() => {
                // a round: 2.999, built at: the size next under the full round's 3 that a
                // search for the largest takes (its steps are 0.001 for these rounds), not the
                // kernel's 2.99 (3 less its margin), which that search then passed (#27832);
                // with the setback neither builds at its corner, so no size is named (0). A
                // chamfer: the kernel's 2.99, built at
                if *case == "plate setback" {
                    assert!(!*builds && *size == 0.0, "{case}: {r:?}");
                } else {
                    let named = if *kind == FitKind::Radius {
                        2.999
                    } else {
                        2.99
                    };
                    assert!(*builds && (size - named).abs() < 1e-9, "{case}: {r:?}");
                }
                assert_eq!((kind, why), (&fit, &reason), "{case}: {r:?}");
            }
            Err(Error::NoRoom) if reason.is_none() => {}
            _ => panic!("{case}: {r:?}"),
        }
    }
}

/// #30470: an L of a 136.2 x 180.2 x 4 plate and a 4 x 180.2 x 40 tab along its x = 0 side,
/// the plate's outer top and bottom edges, its two upright corner edges and the tab's outer
/// bottom edge rounded at half the plate's thickness, builds. The tab's bottom round meets the
/// plate's two bottom rounds at corners whose third edge stays sharp, which kept the plate's full
/// round (#23551) from being read. Each convex 90 degree edge of length l takes
/// (1 - pi/4) r^2 l, l 1101.4 in all; a corner of three rounds gives back (2 - 7 pi/12) r^3 (the
/// box's 16 - 14 pi/3 over its 8 corners), a corner of two rounds and a sharp edge gives back
/// what both rounds take there, r^3 times the integral of (1 - sqrt(1 - w^2))^2 over [0, 1],
/// (5/3 - pi/2) r^3. The plate's top rounds end flat on the tab. So the volume is
/// V0 - (1 - pi/4) 1101.4 r^2 + (4 (2 - 7 pi/12) + 2 (5/3 - pi/2)) r^3, while the upright
/// edges are at least 2 r long: 126066.401 at r 2. Just under, r 1.99 builds as before.
#[test]
fn an_l_plate_s_outer_edges_at_half_its_thickness_beside_a_sharp_corner_are_a_full_round() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let picks = [
        [-4.0, 90.1, 0.0],
        [66.1, 0.0, 0.0],
        [68.1, 0.0, 4.0],
        [136.2, 90.1, 0.0],
        [136.2, 90.1, 4.0],
        [136.2, 0.0, 2.0],
        [66.1, 180.2, 0.0],
        [68.1, 180.2, 4.0],
        [136.2, 180.2, 2.0],
    ];
    let v0 = 136.2 * 180.2 * 4.0 + 4.0 * 180.2 * 40.0;
    let length = 2.0 * (140.2 + 136.2 + 4.0) + 3.0 * 180.2;
    let corners = 4.0 * (2.0 - 7.0 * PI / 12.0) + 2.0 * (5.0 / 3.0 - PI / 2.0);
    for r in [2.0, 1.99] {
        let plate = make_box([0.0; 3], [136.2, 180.2, 4.0]).unwrap();
        let tab = make_box([-4.0, 0.0, 0.0], [4.0, 180.2, 40.0]).unwrap();
        let b = boolean(plate, tab, BooleanOp::Union).unwrap().unwrap();
        let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let want = v0 - (1.0 - PI / 4.0) * length * r * r + corners * r * r * r;
        let got = volume(&b);
        assert!(rel(got, want) < 1e-9, "r {r}: volume {got} vs {want}");
    }
}

/// The half capsule's outline from pole to pole (the line x = 5 and its two quarter arcs) is
/// one chain that ends at the spheres' poles, where it runs on into the arcs left sharp. A
/// chamfer or a round of it failed ("Fillet Surface Computation Failure", status 1001): the
/// end's section was solved from a guess whose step off the edge was the binormal's
/// first-order image in the sphere's parameters, which is 0 at a pole, so the solve started on
/// the pole, where the longitude is undetermined, and found none. The step is now taken in
/// 3D. Each end is the section in the plane through the pole square to the edge, so the blend
/// takes off [`capsule_section`] along the line (10) and, by Pappus, turned through pi/2 about
/// each sphere's centre. An equal chamfer of 1 is 1 along the cut face and the chord 1 round
/// the circle ([`capsule_chamfer_section`]).
#[test]
fn a_chamfer_or_round_of_a_half_capsule_s_outline_from_pole_to_pole_builds() {
    all_fixes();
    let pick = |b: &Body| {
        [
            edge_at(b, [3.0, 0.0, -4.0]),
            edge_at(b, [5.0, 0.0, 5.0]),
            edge_at(b, [3.0, 0.0, 14.0]),
        ]
    };
    for ball in [false, true] {
        let b = half_capsule();
        let edges = pick(&b);
        let kind = if ball { Blend::Round } else { Blend::Chamfer };
        blend(&b, kind, &edges, &[1.0], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{kind:?}");
        let (area, moment) = if ball {
            capsule_section(1.0, 1.0, true)
        } else {
            capsule_chamfer_section(1.0, 1.0)
        };
        let want = HALF_CAPSULE - 10.0 * area - PI * moment;
        assert!(
            rel(volume(&b), want) < 1e-9,
            "{kind:?}: {} against {want}",
            volume(&b)
        );
    }
}

/// A chamfer of the circle where a cylinder meets a sphere at an angle: the body is the
/// sphere of radius 15 about the origin cut by the coaxial cylinder of radius 10 (z axis), so
/// the cylinder wall runs to the circle at radius 10, height h = sqrt(125), and a spherical
/// cap rises from it to the pole (0, 0, 15). The chamfer of 2 is 2 along the cylinder's
/// generator and the chord 2 on the sphere's meridian, each the straight line from the edge to
/// its foot, joined by a straight line.
///
/// In the half plane (rho, z) the edge is E = (10, h). The sphere's meridian leaves it at
/// angle a = asin(10/15) from the axis, so the foot on the sphere is B at angle
/// b = a - 2 asin(d / 30): (15 sin b, 15 cos b); the foot on the cylinder is A = (10, h - d).
/// What is taken off is the triangle A E B and the circular segment between the chord E B and
/// the arc (radius 15, angle t = 2 asin(d / 30): area (R^2 / 2)(t - sin t), centroid at 4 R sin^3(t/2) / (3 (t - sin t))
/// from the centre along the bisector, angle (a + b) / 2). By Pappus, the volume is 2 pi
/// times the first moments about the axis. The body less that is the cylinder wall
/// (pi 100 2h) and two caps (pi H^2 (3 R - H) / 3, H = 15 - h).
///
/// The old definition took the chamfer from offsets: the point c = (10 - d, z) with
/// |c| = 15 - d, so z = sqrt(169 - 64) = 10.247 and the feet (10, z) on the cylinder (0.933
/// down the wall, not 2) and 15 c / |c| on the sphere. Its volume differs from the one measured
/// on the faces by far more than the 1e-9 tolerance (checked below, from the same section).
#[test]
fn a_chamfer_of_a_cylinder_meeting_a_sphere_is_measured_along_both_faces() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_sphere, BooleanOp};
    all_fixes();
    let (r, rho, d) = (15.0_f64, 10.0_f64, 2.0_f64);
    let h = (r * r - rho * rho).sqrt();
    let a = (rho / r).asin();
    // volume taken off by the chamfer whose feet are A = (rho, za) and B at angle `bb`
    let taken = |za: f64, bb: f64| {
        let bx = r * det::sin(bb);
        let tri = 0.5 * (h - za) * (rho - bx);
        let tri_moment = tri * (rho + rho + bx) / 3.0;
        let t = a - bb;
        let seg = 0.5 * r * r * (t - det::sin(t));
        let reach = 4.0 * r * det::powi(det::sin(0.5 * t), 3) / (3.0 * (t - det::sin(t)));
        2.0 * PI * (tri_moment + seg * reach * det::sin(0.5 * (a + bb)))
    };
    let cap = |height: f64| PI * height * height * (3.0 * r - height) / 3.0;
    let whole = PI * rho * rho * 2.0 * h + 2.0 * cap(r - h);
    let along = taken(h - d, a - 2.0 * det::asin(d / (2.0 * r)));
    let c = (rho - d, ((r - d) * (r - d) - (rho - d) * (rho - d)).sqrt());
    let offsets = taken(c.1, det::atan2(c.0, c.1));
    assert!(
        (along - offsets).abs() > 1e-3 * along,
        "the two definitions must differ: {along} against {offsets}"
    );

    let b = boolean(
        make_cylinder([0.0, 0.0, -20.0], rho, 40.0).unwrap(),
        make_sphere([0.0; 3], r).unwrap(),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    assert!(
        rel(volume(&b), whole) < 1e-9,
        "{} against {whole}",
        volume(&b)
    );
    let edge = edge_at(&b, [0.0, rho, h]);
    blend(&b, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let want = whole - along;
    assert!(
        rel(volume(&b), want) < 1e-9,
        "{} against {want} (an offset section would give {})",
        volume(&b),
        whole - offsets
    );
}

/// The closed-form volume of a cylinder of radius 12.5 and height 50 on the origin, joined
/// to a box 50 x 25 x 25 high that runs from the cylinder's axis along x, its side at
/// y = 12.5 in the cylinder's tangent plane and its other side `d` inside the tangent plane
/// at y = -12.5 (outside for a negative `d`), with a round of radius 2 on the edge between
/// the box's top and the cylinder.
///
/// It is the cylinder plus the box, less what they share (half the cylinder's disc under
/// the top, less half the segment the near side cuts off it), plus the round. The round
/// fills, over the top, the spandrel between the cylinder, the top and the ball: at the
/// radius `rho` from the axis, from `R` to `R + r`, its height is `r − sqrt(r² − (R + r −
/// rho)²)`, over the angles the box's top holds there, `asin(R / rho)` towards the tangent
/// side and `asin((R − d) / rho)` towards the other (a right angle where the side is past
/// `rho`). With `rho = R + r − r sin(phi)` the integrand is smooth, and it is summed by
/// Gauss–Legendre's 5-point rule on 400 panels of `phi` (800 panels move it by 1.4e-14).
fn tangent_box_round_volume(d: f64) -> f64 {
    tangent_box_round_volume_of(TangentBox {
        big: 12.5,
        r: 2.0,
        height: 50.0,
        top: 25.0,
        length: 50.0,
        d,
    })
}

/// The shape of [`tangent_box_round_volume`] at any size: a cylinder of radius `big` and
/// height `height` whose span holds the box's (it reaches at least `r` past its top), the box
/// `length` from the axis and `top` high, its sides `d` as there, the round of radius `r`.
#[derive(Clone, Copy)]
struct TangentBox {
    big: f64,
    r: f64,
    height: f64,
    top: f64,
    length: f64,
    d: f64,
}

/// [`tangent_box_round_volume`] of a [`TangentBox`].
fn tangent_box_round_volume_of(shape: TangentBox) -> f64 {
    let TangentBox {
        big,
        r,
        height,
        top,
        length,
        d,
    } = shape;
    let lo = big - d;
    let cylinder = PI * big * big * height;
    let block = length * (2.0 * big - d) * top;
    let segment = if d > 0.0 {
        big * big * det::acos(lo / big) - lo * (big * big - lo * lo).sqrt()
    } else {
        0.0
    };
    let shared = (PI * big * big / 2.0 - segment / 2.0) * top;
    let spandrel = |phi: f64| {
        let rho = big + r - r * det::sin(phi);
        let angles = det::asin(big / rho) + det::asin((lo / rho).min(1.0));
        angles * rho * r * (1.0 - det::cos(phi)) * r * det::cos(phi)
    };
    let nodes = [
        (0.0, 0.568_888_888_888_888_9),
        (0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
        (-0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
        (0.906_179_845_938_664, 0.236_926_885_056_189_08),
        (-0.906_179_845_938_664, 0.236_926_885_056_189_08),
    ];
    let panels = 400_u32;
    let h = PI / 2.0 / f64::from(panels);
    let round: f64 = (0..panels)
        .map(|i| {
            let mid = (f64::from(i) + 0.5) * h;
            nodes
                .iter()
                .map(|&(x, w)| w * spandrel(mid + 0.5 * h * x))
                .sum::<f64>()
        })
        .sum::<f64>()
        * 0.5
        * h;
    cylinder + block - shared + round
}

/// A round ending on a side a hair off its cylinder's tangent plane (#20421). The box of
/// [`tangent_box_round_volume`] joined to its cylinder with one side `d` inside the
/// cylinder's tangent plane, or outside it, up to what the join holds as one seam at the
/// touch (the contact rule: 1e-5, and 1.1e-5 outside); the 2 mm round on the edge between
/// the box's top and the cylinder ends on that side at a tangent end the side stands `d`
/// off. The rib there is the rib of that standoff
/// (`blend::fillet_geom::tangent_end_rib::Standoff`): against the surfaces as they are no
/// curve from the tangent end is certified, and the round was refused as not certified
/// from 1e-10 on (it built before its rib was certified, up to 1e-7, and failed with a bare
/// status from 1e-6). Each row builds one closed, valid solid facing out with the closed-form
/// volume within 1e-9 relative (the round's end moves by at most the standoff, 1e-5 over an
/// end face under 15 mm²: 3e-9 of the volume at most, measured under 6e-11).
#[test]
fn a_round_ends_on_a_side_a_hair_off_its_cylinders_tangent_plane() {
    rig_fixes();
    for d in [
        0.0, 1e-10, 1e-9, 1e-7, 1e-6, 9e-6, 1e-5, -1e-9, -1e-7, -1e-6, -9e-6, -1.1e-5,
    ] {
        let cylinder = make_cylinder([0.0; 3], 12.5, 50.0).unwrap();
        let block = make_box([0.0, -(12.5 - d), 0.0], [50.0, 25.0 - d, 25.0]).unwrap();
        let b = solidcore_ops::boolean::boolean(cylinder, block, solidcore_ops::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let e1 = nearest_edge(&b, [8.838_834_76, 8.838_834_76, 25.0]);
        let e2 = nearest_edge(&b, [8.838_834_76, -8.838_834_76, 25.0]);
        assert_ne!(e1, e2, "{d:e}");
        blend(
            &b,
            Blend::Round,
            &[e1, e2],
            &[2.0, 2.0],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{d:e}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{d:e}: {}", report.text);
        assert!(b.is_manifold_solid().unwrap(), "{d:e}");
        b.check_solid().unwrap();
        let (v, want) = (b.volume(1e-10).unwrap(), tangent_box_round_volume(d));
        assert!(rel(v, want) < 1e-9, "{d:e}: {v} {want}");
    }
}

/// #25641: a round ending on a side exactly in its cylinder's tangent plane builds at any
/// size, not only below about R 20. The side carried on cuts the round off, and its end
/// closes to a point on the cylinder's rail where the side touches the cylinder (the run-out
/// [`tangent_box_round_volume`] integrates: on the tangent side the round fills the angles
/// `asin(R / rho)` the side leaves it). The end's rib, the round against the side carried on,
/// is certified on pieces graded toward the tangent end, where the rib's Jacobian is nearly
/// singular: past about R 20 the first graded piece's halves still did not contract after
/// the six halvings a piece got (`q` 1.14 at the sixth, `blend::fillet_geom::tangent_end_rib`'s
/// certificate), at every station count alike, and the round was refused as not certified
/// (1016 spans halved, 1025 stations). A piece whose box contracts weakly is now halved
/// further, and the rib is certified at 32 spans.
///
/// Rows: #20421's shape scaled 1.64 (R 20.5, the first size reported refused) and the
/// issue's own shape (R 28 about x = 100 from z = -10 to 48, the box from x = 0 to 100,
/// 56 wide and 38 high, r 6 on the half circle where its top meets the cylinder, from
/// (100, 28, 38) through (72, 0, 38) to (100, -28, 38); its ends close at (100, ±28, 44)).
/// Each builds one closed, valid solid with the closed-form volume within 2e-7 relative:
/// every face is within the round's 4e-5 tolerance of the exact shape, over the round (at
/// most `(pi/2) r * pi (R + r)`: 1006.7 mm² for R 28, r 6; 384.9 for R 20.5, r 3.28) and its
/// two end faces (each inside `r * sqrt((R + r)² - R²)`: 115.7 and 39.5 mm²), so the volume
/// is off by under 4.96e-2 of more than 308 857 mm³ (1.6e-7) and 1.86e-2 of more than
/// 219 000 (8.5e-8). (On the issue's design the built volume met the closed form within
/// 1e-16.)
#[test]
fn a_round_ends_on_a_side_in_its_cylinders_tangent_plane_at_any_size() {
    rig_fixes();
    let s = 1.64_f64;
    let rig = TangentBox {
        big: 12.5 * s,
        r: 2.0 * s,
        height: 50.0 * s,
        top: 25.0 * s,
        length: 50.0 * s,
        d: 0.0,
    };
    let issue = TangentBox {
        big: 28.0,
        r: 6.0,
        height: 58.0,
        top: 38.0,
        length: 100.0,
        d: 0.0,
    };
    // (the shape; the cylinder's axis at x and its base at z; where the box starts along x,
    // at the axis for the rig, `length` before it for the issue's; the picks on the top
    // edge, the rig's half circle being two edges across the cylinder's seam)
    let q = rig.big * core::f64::consts::FRAC_1_SQRT_2;
    let rows: [(TangentBox, [f64; 3], Vec<[f64; 3]>); 2] = [
        (
            rig,
            [0.0, 0.0, 0.0],
            vec![[q, q, rig.top], [q, -q, rig.top]],
        ),
        (issue, [100.0, -10.0, 0.0], vec![[72.0, 0.0, 38.0]]),
    ];
    for (shape, [axis, base, x0], picks) in rows {
        let name = shape.big;
        let cylinder = make_cylinder([axis, 0.0, base], shape.big, shape.height).unwrap();
        let block = make_box(
            [x0, -shape.big, 0.0],
            [shape.length, 2.0 * shape.big, shape.top],
        )
        .unwrap();
        let b = solidcore_ops::boolean::boolean(cylinder, block, solidcore_ops::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let edges: Vec<usize> = picks.iter().map(|&p| nearest_edge(&b, p)).collect();
        let radii = vec![shape.r; edges.len()];
        blend(&b, Blend::Round, &edges, &radii, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("R {name}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "R {name}: {}", report.text);
        assert!(b.is_manifold_solid().unwrap(), "R {name}");
        b.check_solid().unwrap();
        let (v, want) = (b.volume(1e-10).unwrap(), tangent_box_round_volume_of(shape));
        assert!(rel(v, want) < 2e-7, "R {name}: {v} {want}");
    }
}

/// #28743: the tangent-end rib of the #28037 rounds is certified down to its tangent end. The
/// kernel cases `28037-fillet-ledge-tangent-ends` (R3) and `...-r2-5` (R2.5): a cylinder R62.5
/// stands on a 5 mm base whose straight sides are tangent to it in plan, and the round on the
/// concave arc where the wall meets the ledge ends on each side plane, where its section is
/// tangent to it. At each end, `x = ∓sqrt(62.5² − 25²)`, the side touches the wall along the
/// line through `(x, −25)`, so the rib runs from the wall's rail there, `z = 5 + r`, to the
/// ledge's rail on the side line, `sqrt((62.5 + r)² − 62.5²)` along it at `z = 5`. The rib of
/// the built round against each side, four ribs in all, with the round's tolerance 4e-5 and
/// contact order 2 (a circle's section tangent to a plane): every span, the first one too,
/// is bounded within the tolerance (`TangentEndRib::bound`), and it is the rib of the
/// surfaces as they are, not of a standoff. Before, the graded pieces stopped at `t*` and
/// `[0, t*]` carried no claim (`bound` `None`).
#[test]
fn the_tangent_end_rib_of_a_round_on_a_ledge_is_certified_to_its_tangent_end() {
    use solidcore::blend::fillet_geom::tangent_end_rib::tangent_end_rib;
    use solidcore::topology::face::p2 as face;
    const TOL: f64 = 4e-5;
    rig_fixes();
    for (case, r) in [
        ("28037-fillet-ledge-tangent-ends", 3.0),
        ("28037-fillet-ledge-tangent-ends-r2-5", 2.5),
    ] {
        let path = format!(
            "{}/../solidcore/tests/kernel_cases/fillets/{case}.bodies.json.gz",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        let records: serde_json::Value = serde_json::from_str(&text).unwrap();
        let record: Record = serde_json::from_value(records["b7"].clone()).unwrap();
        let (b, _) = Body::from_record(&record, true).unwrap();
        let e = nearest_edge(&b, [0.0, -62.5, 5.0]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("R {r}: {e:?}"));
        let (k, made) = kernel_copy(&b);
        // the round: the one face neither a plane nor a cylinder
        let rounds: Vec<_> = made
            .face_list()
            .iter()
            .filter_map(|&f| face::surface(&made, f).unwrap())
            .filter(|s| !matches!(s.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)))
            .collect();
        assert_eq!(rounds.len(), 1, "R {r}");
        let round = rounds[0];
        for sign in [-1.0_f64, 1.0] {
            // the side at this end: the plane standing between |x| = 39.0 and 57.3
            let side = made
                .face_list()
                .iter()
                .find(|&&f| {
                    let bx = face_bounding_box(&k, &made, f, true).unwrap();
                    let plane = face::surface(&made, f)
                        .unwrap()
                        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
                    let beyond = sign * bx.min().x > 30.0 && sign * bx.max().x > 30.0;
                    plane && bx.max().z - bx.min().z > 1.0 && beyond
                })
                .and_then(|&f| face::surface(&made, f).unwrap())
                .unwrap();
            let x = sign * (62.5_f64 * 62.5 - 25.0 * 25.0).sqrt();
            let (ux, uy) = (x / 62.5, -25.0 / 62.5);
            let along = ((62.5 + r) * (62.5 + r) - 62.5 * 62.5).sqrt();
            let tangent_end = Vec3::new(x, -25.0, 5.0 + r);
            let other_end = Vec3::new(x + sign * uy * along, -25.0 - sign * ux * along, 5.0);
            let rib = tangent_end_rib(
                &k,
                round,
                side,
                2,
                tangent_end,
                other_end,
                None,
                false,
                TOL,
                0.5 * TOL,
            )
            .unwrap_or_else(|e| panic!("R {r} at x = {x}: {e:?}"));
            let bound = rib.bound;
            assert!(
                bound.is_some_and(|d| d <= TOL),
                "R {r} at x = {x}: {bound:?}"
            );
            assert_eq!(rib.standoff, None, "R {r} at x = {x}");
        }
    }
}

/// SolidCraft #19967, case 1: the 13 x 24 x 9 block from x = -1 inside the cylinder of radius
/// R = 81.25 about the line x = R, y = 4, which alone bounds it towards x = 0 (no face of the
/// block touches it); the cylinder's edge on the floor (z = 0) chamfered 2, which
/// makes a cone of half-angle 45 degrees, rho = R - 2 + z about that line, then the edge
/// between the end wall y = 24 and that cone chamfered 0.5. The second chamfer's ruled surface
/// is exact but very uneven in speed across its rulings (its rails' weights differ about
/// 58-fold), and the crossing of its end with the floor was not fitted (`sm_SurfacePlaneCurve`
/// ran out of its 20 passes).
///
/// Expected: a valid body and one face made; the chamfered edge runs between two vertices where
/// three faces meet, so the chamfer adds a face, three edges and two vertices: (8, 18, 12) after
/// (7, 15, 10). The volume it takes off is its cross-section, the triangle of legs d = 0.5 at
/// the dihedral angle alpha between the wall and the cone, times the length of the edge, the
/// hyperbola x = R - sqrt((R - 2 + z)^2 - 400) on y = 24 for z in [0, 2]. The cone's
/// outward normal has y-component 20 / rho / sqrt 2 there (0.174 to 0.179), so sin alpha is
/// 0.984 within 1e-3 and the triangle is 0.123; the edge is 2.875 long within 1e-3. The ends
/// cut the prism obliquely: the floor and the cylinder meet the edge at 44 to 46 degrees, and
/// the triangle's centroid lies d sqrt 2 / 3 < 0.24 from the edge, so each end moves the
/// prism's length at the centroid by less than 0.24 / sin 44 degrees = 0.35; the faces' radii
/// (80 and more against d) move the triangle by under 1 %. So the volume taken off lies in
/// 0.123 * (2.875 -/+ 0.7) * (1 -/+ 0.01), within [0.264, 0.445].
#[test]
fn a_chamfer_between_a_wall_and_a_cone_an_earlier_chamfer_made_builds() {
    all_fixes();
    let r = 81.25_f64;
    let b = built(|k| {
        let block = create_box(
            k,
            solidcore::math::Point3::new(-1.0, 0.0, 0.0),
            13.0,
            24.0,
            9.0,
        )?;
        let cyl = create_cylinder(k, solidcore::math::Point3::new(r, 4.0, -1.0), r, 11.0)?;
        boolean_intersection(k, block, cyl)
    });
    // on the floor, the cylinder at y = 12
    let floor_edge = edge_at(&b, [r - (r * r - 64.0).sqrt(), 12.0, 0.0]);
    blend(
        &b,
        Blend::Chamfer,
        &[floor_edge],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(b.counts().unwrap(), [7, 15, 10]);
    let before = b.volume(1e-10).unwrap();
    // on the wall y = 24, the cone at z = 1 (rho = R - 1)
    let wall_edge = edge_at(&b, [r - (det::powi(r - 1.0, 2) - 400.0).sqrt(), 24.0, 1.0]);
    let made = blend(
        &b,
        Blend::Chamfer,
        &[wall_edge],
        &[0.5],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(made.made.len(), 1);
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(b.counts().unwrap(), [8, 18, 12]);
    let off = before - b.volume(1e-10).unwrap();
    assert!((0.264..=0.445).contains(&off), "the chamfer took off {off}");
}

/// #19724, the case #19789 did not cover. Rounding the 15° root together with a rib-end
/// edge splits that round. The rib's cone is one 12° span. Read off its tangent leg, the
/// centre misses the axis by more than the reload allows, the support was stored without
/// its cone label, and the split round's net would not certify: the body could not be
/// measured, and a later fillet of the unrelated rim was refused. The chord and the
/// weight keep the cone label, so the body reads back and the rim fillet builds.
#[test]
fn a_round_meeting_a_short_rib_s_end_reads_back() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::revolve;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let read_back = |body: Body, step: &str| {
        let (record, _) = body.to_record().unwrap();
        Body::from_record(&record, true)
            .unwrap_or_else(|e| panic!("{step} does not read back: {e}"))
            .0
    };
    // The frustum (radius 24 at x = 0, 36 at x = 48) and the 12° rib. Each revolve is
    // read back before the join, as a feature's result is.
    let cone = read_back(
        revolve(
            &[
                line([0.0, 0.0, 0.0], [0.0, 0.0, -24.0]),
                line([0.0, 0.0, -24.0], [48.0, 0.0, -36.0]),
                line([48.0, 0.0, -36.0], [48.0, 0.0, 0.0]),
                line([48.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            ],
            [0.0; 3],
            [1.0, 0.0, 0.0],
            2.0 * PI,
            true,
        )
        .unwrap(),
        "the frustum",
    );
    // The rib profile turned −6° about X, so a 12° revolve is centred on the seam.
    let tri = [
        [18.0, 28.343_874_018, -2.979_061_203],
        [26.743_129, 33.170_913_336, -3.486_403_479],
        [27.370_857, 30.673_754_386, -3.223_941_497],
    ];
    let rib = read_back(
        revolve(
            &[
                line(tri[0], tri[1]),
                line(tri[1], tri[2]),
                line(tri[2], tri[0]),
            ],
            [0.0; 3],
            [1.0, 0.0, 0.0],
            12.0_f64.to_radians(),
            true,
        )
        .unwrap(),
        "the rib",
    );
    let b = read_back(
        boolean(cone, rib, BooleanOp::Union).unwrap().unwrap(),
        "the join",
    );
    // The 15° root, and the two edges where the rib's ends meet the cone (their mids).
    let root = nearest_edge(&b, [18.0, 28.5, 0.0]);
    let end_a = nearest_edge(&b, [22.685_428_5, 29.508_814, -3.101_501]);
    let end_b = nearest_edge(&b, [22.685_428_5, 29.508_814, 3.101_501]);
    assert!(root != end_a && root != end_b && end_a != end_b);
    blend(
        &b,
        Blend::Round,
        &[root, end_a, end_b],
        &[2.0, 2.0, 2.0],
        &[],
        Corners::Filled,
    )
    .unwrap_or_else(|e| panic!("the fillet builds: {e}"));
    let (record, _) = b.to_record().unwrap();
    for face in &record.faces {
        let solidcore_record::brep::Surface::Blend { definition } = &face.surface else {
            continue;
        };
        let solidcore_record::brep::blend::BlendDefinition::ExactRound(round) = definition.as_ref()
        else {
            continue;
        };
        for support in &round.supports {
            let solidcore_record::brep::blend::SupportRecord::Nurbs { kind, .. } = support else {
                continue;
            };
            assert!(
                !matches!(kind, solidcore_record::brep::blend::SupportKindRecord::Free),
                "a round support was stored without its cone label: {kind:?}"
            );
        }
    }
    let b = read_back(b, "the meeting fillet");
    // (0, 0, −24) is also the cone's seam. A quarter turn away is only the sharp rim.
    let rim = edge_at(&b, [0.0, 24.0, 0.0]);
    blend(&b, Blend::Round, &[rim], &[2.0], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("the rim fillet builds: {e}"));
    read_back(b, "the rim fillet");
}

/// The cylinder of radius 9.5 about +z, 30 high, its seam at `seam` radians from +x (SolidCraft's
/// `solid.cylinder` extrudes one arc starting at 0.6131), less the notch 20 x 8 x 6 across its top
/// on the side of `sign` y: the box x -10..10, |y| 5..13, z 26..32.
fn seamed_notched_cylinder(seam: f64, sign: f64) -> Body {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    let cylinder = extrude(
        &[Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 9.5,
            start: seam,
            end: seam + 2.0 * PI,
        }],
        [0.0, 0.0, 1.0],
        30.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let y = if sign > 0.0 { 5.0 } else { -13.0 };
    let notch = make_box([-10.0, y, 26.0], [20.0, 8.0, 6.0]).unwrap();
    boolean(cylinder, notch, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// tangency-labs/solidcraft#21416: the notch's inside edge (y = 5, z = 26) rounded or chamfered
/// 1 builds wherever the cylinder's seam lies. The blend adds material in the notch's corner and
/// ends on the cylinder at both ends; near x > 0 its end curve runs from the wall's rail, at
/// atan(5 / 8.078) = 31.76 degrees, to the floor's, at atan(6 / 7.365) = 39.17 degrees. Where
/// the seam lies between them (SolidCraft's at 35.13 degrees), the end curve crosses it; the
/// intersections traced the curve within the cylinder's domain, which ends at its seam, so none
/// ran from one end to the other, and the blend failed ("failure to calculate intersection of
/// fillet surface with side face"); traced across the seam, the cut of its UV curve beyond the
/// seam lay a period outside the face's domain. The seams tried lie beside each end of the end
/// curve, in its middle, and away from it (near the notch's far end, on the -x side, and a
/// quarter turn off), on the notch at +y and at -y (the mirror image, which built before).
///
/// Expected: a valid, closed solid, whose volume is the closed form: the cylinder, less the
/// notch's circular segment R^2 acos(d/R) - d sqrt(R^2 - d^2) (d = 5) over its 4 mm depth, plus
/// the blend's section at the height and depth (s, t) from the edge times the cylinder's chord
/// there, 2 sqrt(R^2 - (d + s)^2): for the round the section is the square [0, 1]^2 less the
/// ball's quarter disc, so with s = 1 - sin(a) its depth is 1 - cos(a); for the chamfer it is
/// the triangle t < 1 - s. The integrals are smooth and taken by Simpson's rule on 2000 panels,
/// far below the 1e-10 compared (the round's is 8303.852506129, the issue's).
#[test]
fn a_notch_s_round_and_chamfer_end_across_the_cylinder_s_seam() {
    rig_fixes();
    let (big_r, d, r) = (9.5_f64, 5.0_f64, 1.0_f64);
    let simpson = |f: &dyn Fn(f64) -> f64, a: f64, b: f64| {
        let n = 2000;
        let h = (b - a) / f64::from(n);
        let mut s = f(a) + f(b);
        for i in 1..n {
            s += f(a + h * f64::from(i)) * if i % 2 == 1 { 4.0 } else { 2.0 };
        }
        s * h / 3.0
    };
    let chord = |y: f64| 2.0 * (big_r * big_r - y * y).sqrt();
    let notched = PI * big_r * big_r * 30.0
        - 4.0 * (big_r * big_r * det::acos(d / big_r) - d * (big_r * big_r - d * d).sqrt());
    let round = notched
        + simpson(
            &|a: f64| chord(d + r - r * det::sin(a)) * (r - r * det::cos(a)) * r * det::cos(a),
            0.0,
            PI / 2.0,
        );
    let chamfer = notched + simpson(&|y: f64| chord(y) * (d + r - y), d, d + r);
    assert!(rel(round, 8_303.852_506_129) < 1e-12, "{round}");
    let degrees: [f64; 8] = [35.13, 31.9, 32.5, 38.5, 39.0, 120.0, 200.0, 305.0];
    for seam in degrees {
        for sign in [1.0, -1.0] {
            for (kind, want) in [(Blend::Round, round), (Blend::Chamfer, chamfer)] {
                let case = format!("seam {seam} degrees, notch at {sign} y, {kind:?}");
                // the -y notch at the seam's mirror image: the same part mirrored in y = 0
                let at = if sign > 0.0 { seam } else { -seam };
                let b = seamed_notched_cylinder(at.to_radians(), sign);
                let edge = edge_at(&b, [0.0, d * sign, 26.0]);
                blend(&b, kind, &[edge], &[r], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{case}: {}", report.text);
                b.check_solid().unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let v = b.volume(1e-11).unwrap();
                assert!(rel(v, want) < 1e-10, "{case}: {v} {want}");
            }
        }
    }
}

/// SolidCraft #21938 helper: verify that blending `base` at `p` with `asked` is refused as
/// `Error::TooLarge` of `want_kind`, matching `want_exact_peak - FitMargin` when given (never
/// near zero), leaves `base` untouched, and optionally verifies that retrying at the named
/// `fit` builds a valid solid.
#[allow(clippy::too_many_arguments)]
fn assert_open_end_refusal_and_fit(
    label: &str,
    base: &Body,
    p: [f64; 3],
    kind: Blend,
    asked: f64,
    want_kind: FitKind,
    want_exact_peak: Option<f64>,
    verify_retry: bool,
) -> f64 {
    let b = base.copy().unwrap();
    let before = b.volume(1e-9).unwrap();
    let e = solidcore_ops::pick::edges(&b, &[p], 0.05)
        .unwrap()
        .expect("pick");
    let margin = {
        let (_, brep) = kernel_copy(&b);
        1000.0 * edge::tolerance(&brep, brep.edge_list()[e[0]]).unwrap()
    };
    let fit = match blend(&b, kind, &e, &[asked], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size,
            kind: got_kind,
            ..
        }) => {
            assert_eq!(got_kind, want_kind, "{label} {kind:?} {asked}");
            assert!(
                size > 0.5,
                "{label} {kind:?} {asked}: fit {size} is near zero"
            );
            if let Some(peak) = want_exact_peak {
                let expected = peak - margin;
                assert!(
                    (size - expected).abs() < 1e-5,
                    "{label} {kind:?} {asked}: got {size}, expected {expected} (peak {peak}, margin {margin})"
                );
            }
            size
        }
        other => panic!("{label} {kind:?} {asked}: expected TooLarge, got {other:?}"),
    };
    assert_eq!(b.volume(1e-9).unwrap().to_bits(), before.to_bits());
    if verify_retry {
        let retry = base.copy().unwrap();
        let e2 = solidcore_ops::pick::edges(&retry, &[p], 0.05)
            .unwrap()
            .expect("pick retry");
        blend(&retry, kind, &e2, &[fit], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{label} {kind:?} retry at fit {fit}: {err:?}"));
        let report = retry.check(CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "{label} {kind:?} fit {fit}: {}",
            report.text
        );
        retry
            .check_solid()
            .unwrap_or_else(|err| panic!("{label} {kind:?} fit {fit}: {err:?}"));
        assert!(retry.volume(1e-9).unwrap() < before);
    }
    fit
}

/// SolidCraft #21938: r=5 shaft with a flat cut by the plane x = 3 + z tan 8°. Both ends of
/// the open arc lie on the bottom cap, so each side edge's far vertex lies back on the
/// fillet's other face G. Rounds of 4 and 5.05 name the cylinder-rim interior peak
/// `8 cos 8° / (1 + cos 8°) - FitMargin` (~3.970 mm) and chamfers of 1 and 2 name ~0.977 mm
/// instead of ~1e-12 mm or a bare corner edge error; every named size builds a valid solid.
#[test]
fn open_shaft_flat_end_refusals_name_the_interior_peak_that_fits() {
    rig_fixes();
    let c = make_cylinder([0.0; 3], 5.0, 30.0).unwrap();
    let cut = make_box([3.0, -20.0, -20.0], [20.0, 40.0, 80.0]).unwrap();
    cut.transform(
        &solidcore_ops::affine::rotation([3.0, 0.0, 0.0], [0.0, 1.0, 0.0], 8_f64.to_radians())
            .unwrap(),
    )
    .unwrap();
    let base = solidcore_ops::boolean::boolean(c, cut, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let x = 5.0 * det::cos(30_f64.to_radians());
    let p = [x, 2.5, (x - 3.0) / det::tan(8_f64.to_radians())];
    let cos8 = det::cos(8_f64.to_radians());
    let dflat_peak = 8.0 * cos8 / (1.0 + cos8);

    let ok_body = base.copy().unwrap();
    let e = solidcore_ops::pick::edges(&ok_body, &[p], 0.05)
        .unwrap()
        .expect("pick");
    blend(&ok_body, Blend::Round, &e, &[3.0], &[], Corners::Filled).unwrap();
    assert!(ok_body.check(CheckLevel::All).unwrap().is_valid());

    assert_open_end_refusal_and_fit(
        "dflat",
        &base,
        p,
        Blend::Round,
        4.0,
        FitKind::Radius,
        Some(dflat_peak),
        true,
    );
    assert_open_end_refusal_and_fit(
        "dflat",
        &base,
        p,
        Blend::Round,
        5.05,
        FitKind::Radius,
        Some(dflat_peak),
        false,
    );
    let c1 = assert_open_end_refusal_and_fit(
        "dflat",
        &base,
        p,
        Blend::Chamfer,
        1.0,
        FitKind::Distance,
        None,
        true,
    );
    let c2 = assert_open_end_refusal_and_fit(
        "dflat",
        &base,
        p,
        Blend::Chamfer,
        2.0,
        FitKind::Distance,
        None,
        false,
    );
    assert!((c1 - c2).abs() < 1e-6, "chamfer fits {c1} vs {c2}");
}

/// SolidCraft #21938: r=3 boss with a 30° sloped top and a side slot x in [s0, s1]. The side
/// edge across the sloped top connects the two endpoints of the open rim arc (both on the
/// cylinder), so its interior peak is `3 - s0`. Rounds of 2, 2.5 and 3.05 name `3 - s0 -
/// FitMargin` (1.49 and 0.99 mm) and the 2..2.6 chamfer of 1 names ~0.832 mm instead of
/// ~1e-12 mm; every named size builds a valid solid.
#[test]
fn open_sloped_boss_end_refusals_name_the_interior_peak_that_fits() {
    rig_fixes();
    for (s0, s1, peak) in [(1.5, 2.0, 1.5), (2.0, 2.6, 1.0)] {
        let label = format!("boss {s0}..{s1}");
        let c = make_cylinder([0.0; 3], 3.0, 20.0).unwrap();
        let top = make_box([-20.0, -20.0, 8.0], [40.0, 40.0, 32.0]).unwrap();
        top.transform(
            &solidcore_ops::affine::rotation([0.0, 0.0, 8.0], [1.0, 0.0, 0.0], 30_f64.to_radians())
                .unwrap(),
        )
        .unwrap();
        let cut_top = solidcore_ops::boolean::boolean(c, top, solidcore_ops::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let slot = make_box([s0, -10.0, 4.0], [s1 - s0, 20.0, 36.0]).unwrap();
        let base =
            solidcore_ops::boolean::boolean(cut_top, slot, solidcore_ops::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        let p = [-3.0, 0.0, 8.0];

        let ok_body = base.copy().unwrap();
        let e = solidcore_ops::pick::edges(&ok_body, &[p], 0.05)
            .unwrap()
            .expect("pick");
        blend(&ok_body, Blend::Round, &e, &[1.0], &[], Corners::Filled).unwrap();
        assert!(ok_body.check(CheckLevel::All).unwrap().is_valid());

        for (i, r) in [2.0, 2.5, 3.05].into_iter().enumerate() {
            assert_open_end_refusal_and_fit(
                &label,
                &base,
                p,
                Blend::Round,
                r,
                FitKind::Radius,
                Some(peak),
                i == 0,
            );
        }
        if s0 < 1.8 {
            let ch = base.copy().unwrap();
            let e = solidcore_ops::pick::edges(&ch, &[p], 0.05)
                .unwrap()
                .expect("pick");
            blend(&ch, Blend::Chamfer, &e, &[1.0], &[], Corners::Filled).unwrap();
            assert!(ch.check(CheckLevel::All).unwrap().is_valid());
        } else {
            assert_open_end_refusal_and_fit(
                &label,
                &base,
                p,
                Blend::Chamfer,
                1.0,
                FitKind::Distance,
                None,
                true,
            );
        }
    }
}

/// SolidCraft #21938: frustum (r=6 to r=1, height 10) with a 25° sloped top at z = 9 and slot
/// x in [0.5, 1]. Round 1.5 builds; round 2.0 names the interior peak (~1.78 mm) instead of
/// ~9e-13 mm, and retrying at that radius builds a valid solid.
#[test]
fn open_frustum_end_refusal_names_the_interior_peak_that_fits() {
    rig_fixes();
    let zc = 9.0;
    let c = make_cone([0.0; 3], 6.0, 1.0, 10.0).unwrap();
    let top = make_box([-20.0, -20.0, zc], [40.0, 40.0, 40.0 - zc]).unwrap();
    top.transform(
        &solidcore_ops::affine::rotation([0.0, 0.0, zc], [1.0, 0.0, 0.0], 25_f64.to_radians())
            .unwrap(),
    )
    .unwrap();
    let cut_top = solidcore_ops::boolean::boolean(c, top, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let slot = make_box([0.5, -10.0, zc - 3.0], [0.5, 20.0, 43.0 - zc]).unwrap();
    let base = solidcore_ops::boolean::boolean(cut_top, slot, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let p = [-(6.0 - 0.5 * zc), 0.0, zc];

    let ok_body = base.copy().unwrap();
    let e = solidcore_ops::pick::edges(&ok_body, &[p], 0.05)
        .unwrap()
        .expect("pick");
    blend(&ok_body, Blend::Round, &e, &[1.5], &[], Corners::Filled).unwrap();
    assert!(ok_body.check(CheckLevel::All).unwrap().is_valid());

    assert_open_end_refusal_and_fit(
        "cone_top",
        &base,
        p,
        Blend::Round,
        2.0,
        FitKind::Radius,
        None,
        true,
    );
}

/// A law corner where the law's slope jumps only a little is a corner of the union of its
/// balls like any other (#22141): 2 -> 2 -> 1 and 2 -> 1.2 -> 1 at 0, 0.5 and 1 along the 60
/// cube's top edge y = 0, z = 60 from x = 0. The first peaks (the slope falls from 0 to -1/30
/// per mm), the second dips (it rises from -0.8/30 to -0.2/30) though 1.2 is no least radius.
/// Both sides of such a corner touch its ball, so their normals there differ by less than one
/// degree: the split, which looked for the corner with the continuity search (a kink within
/// one degree is G1 there), left the round one face turning inside, its rails kinked by more
/// than SMLib's check takes (1.9 degrees at the peak), and dropped the exact pieces.
///
/// Each round removes its balls' union: the ball at x is centred r(x) in from both faces with
/// radius r(x), and each slice's removed area is the part of the rails' square [0, r(x)]^2
/// that the rays from the edge cross before they enter a ball, integrated over the slices
/// and the rays' angle (clustered at the faces, where a ray grazes the ball touching that
/// face) to convergence: 40.768845 and 24.632230, within 1e-6 (the same integral gives
/// 39.54204 for the 2 -> 4 -> 2 case above, whose value it holds to 3e-5 relative). Each
/// is one sound body of 8 faces at the peak (each side its own) and 9 at the dip (with the
/// corner ball's zone between them), every round face a rolling-ball round of its own side's
/// law, the dip's zone on the corner ball; on the box as made and as read back from its record.
#[test]
fn a_variable_round_with_a_small_corner_in_its_law_is_split_there() {
    all_fixes();
    let from = [0.0, 0.0, 60.0];
    let middle = [30.0, 0.0, 60.0];
    let rails = [[0.0, 2.0, 60.0], [0.0, 0.0, 58.0]];
    let knots = [0.0, 0.0, 0.5, 1.0, 1.0];
    // radii, removed, faces, whether it dips
    let cases: [([f64; 3], f64, usize, bool); 2] = [
        ([2.0, 2.0, 1.0], 40.768845, 8, false),
        ([2.0, 1.2, 1.0], 24.632230, 9, true),
    ];
    let runs = cases
        .into_iter()
        .flat_map(|case| [(case, false), (case, true)]);
    for ((radii, want, faces, dips), read_back) in runs {
        let cube = make_box([0.0; 3], [60.0; 3]).unwrap();
        let b = if read_back {
            Body::from_record(&cube.to_record().unwrap().0, true)
                .unwrap()
                .0
        } else {
            cube
        };
        let e = edge_at(&b, middle);
        let start = vertex_at(&b, from);
        fillet_variable(&b, e, start, 1, &knots, &radii)
            .unwrap_or_else(|e| panic!("{radii:?}, read back {read_back}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "{radii:?}, read back {read_back}:\n{}",
            report.text
        );
        let removed = det::powi(60.0_f64, 3) - volume(&b);
        assert!(
            (removed - want).abs() <= 1e-4 * want,
            "{radii:?}, read back {read_back}: removed {removed}, want {want}"
        );
        assert_eq!(
            b.counts().unwrap()[0],
            faces,
            "{radii:?}, read back {read_back}"
        );
        // each round face rolls its own side's law; the dip's zone is the corner ball's
        let (k, made) = kernel_copy(&b);
        let piece_round = LawPieces::new(from, middle, rails, radii[0]);
        // side 0 the law on [0, 0.5], side 1 on [0.5, 1]
        let side = |i: usize, y: f64| {
            if i == 0 {
                2.0 + 2.0 * y * (radii[1] - 2.0)
            } else {
                radii[1] + 2.0 * (y - 0.5) * (1.0 - radii[1])
            }
        };
        let (mut pieces, mut zones) = (Vec::new(), 0);
        for &f in made.face_list() {
            let s = made.face(f).unwrap().surface.as_ref().unwrap();
            match s.procedural_blend() {
                _ if matches!(s.kind(), SurfaceKind::Plane(_)) => {}
                Some(BlendRef::Procedural(pb)) => {
                    let points = definition_points(&k, pb);
                    pieces.push((0..2).find(|&i| {
                        points
                            .iter()
                            .all(|&p| piece_round.off(p, |y| side(i, y)) < 1e-6)
                    }));
                }
                None if surface_kind_name(s) == "ball-patch" => {
                    let SurfaceKind::BallPatch(bp) = s.kind() else {
                        panic!("{radii:?}: a ball patch named so is one");
                    };
                    let ball =
                        piece_round.from + piece_round.along * 0.5 + piece_round.inward * radii[1];
                    assert!(
                        bp.centre().distance(ball) < 1e-6 && (bp.radius() - radii[1]).abs() < 1e-6,
                        "{radii:?}: a zone on ({:?}, {})",
                        bp.centre(),
                        bp.radius()
                    );
                    zones += 1;
                }
                _ => panic!("{radii:?}: {:?}", surface_kind_name(s)),
            }
        }
        pieces.sort_unstable();
        assert_eq!(
            pieces,
            [Some(0), Some(1)],
            "{radii:?}, read back {read_back}"
        );
        assert_eq!(zones, usize::from(dips), "{radii:?}, read back {read_back}");
    }
}

/// A single round on a 20 mm cube's edge is taken off by `delete_fillet_chain` like a chain:
/// the cube comes back. A plane of the cube is no fillet: `None`, no error.
#[test]
fn delete_fillet_chain_takes_a_single_round_off_a_cube_edge() {
    use solidcore_record::brep::Surface as S;
    all_fixes();
    let cube = make_box([0.0; 3], [20.0; 3]).unwrap();
    blend(&cube, Blend::Round, &[0], &[2.0], &[], Corners::Filled).unwrap();
    let (record, order) = cube.to_record().unwrap();
    let plane = |f: &solidcore_record::brep::Face| {
        matches!(f.surface, S::Plane { .. } | S::PlaneThrough { .. })
    };
    let round: Vec<usize> = (0..record.faces.len())
        .filter(|&i| !plane(&record.faces[i]))
        .collect();
    assert_eq!(round.len(), 1, "{round:?}");
    let removed = blend::delete_fillet_chain(&cube, &order, &round)
        .unwrap()
        .expect("a removable round");
    assert_eq!(
        [removed.record.faces.len(), removed.record.edges.len()],
        [6, 12]
    );
    let (back, _) = Body::from_record(&removed.record, true).unwrap();
    let v = back.volume(1e-9).unwrap();
    assert!((v - 8000.0).abs() < 1e-6 * 8000.0, "{v}");
    let flat = (0..record.faces.len())
        .find(|i| !round.contains(i))
        .unwrap();
    assert!(blend::delete_fillet_chain(&cube, &order, &[flat])
        .unwrap()
        .is_none());
}

/// SolidCraft: Delete Face on a round of a box joined to a cylinder with its sides in the
/// cylinder's tangent planes. The cylinder of radius 12.5 about the z axis runs from z = -5 to
/// 25, the box from x = -50 to the axis, 25 wide and 18 high, and the half circles where its
/// top and its bottom meet the cylinder are rounded 3 (each one face, off the cylinder's seam
/// at +x). Each round ends on a side where the side touches the cylinder, so the new corner,
/// where the side, the box's face and the cylinder meet, is a point where two of those
/// surfaces are tangent: it is where the side's edge on the cylinder (the line they touch
/// along) meets the box's face. The three-surface solve found no corner there, and the round
/// was refused ("the end and tangent surfaces' intersection finds no new corner").
///
/// Rows: the top round and the bottom round, each alone. Each gives one closed, valid solid
/// with the closed-form volume: the box and the cylinder less what they share (half the
/// cylinder's disc over the box's height), plus the round left on (the spandrel of
/// [`tangent_box_round_volume_of`], the same at the top and the bottom).
#[test]
fn delete_fillet_chain_takes_a_round_off_where_its_end_is_tangent_to_the_cylinder() {
    use solidcore_record::brep::Surface as S;
    all_fixes();
    let (big, r, top) = (12.5, 3.0, 18.0);
    let cylinder = make_cylinder([0.0, 0.0, -5.0], big, 30.0).unwrap();
    let block = make_box([-50.0, -big, 0.0], [50.0, 2.0 * big, top]).unwrap();
    let b = solidcore_ops::boolean::boolean(cylinder, block, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let edges = [
        nearest_edge(&b, [-big, 0.0, top]),
        nearest_edge(&b, [-big, 0.0, 0.0]),
    ];
    blend(&b, Blend::Round, &edges, &[r, r], &[], Corners::Filled).unwrap();
    let shape = |r| TangentBox {
        big,
        r,
        height: 30.0,
        top,
        length: 50.0,
        d: 0.0,
    };
    let sharp = PI * big * big * 30.0 + 50.0 * 2.0 * big * top - PI * big * big / 2.0 * top;
    let round = tangent_box_round_volume_of(shape(r)) - tangent_box_round_volume_of(shape(0.0));
    let (record, order) = b.to_record().unwrap();
    let rounds: Vec<usize> = (0..record.faces.len())
        .filter(|&i| {
            !matches!(
                record.faces[i].surface,
                S::Plane { .. } | S::PlaneThrough { .. } | S::Cylinder { .. }
            )
        })
        .collect();
    assert_eq!(rounds.len(), 2, "{rounds:?}");
    for pick in rounds {
        let removed = blend::delete_fillet_chain(&b, &order, &[pick])
            .unwrap_or_else(|e| panic!("face {pick}: {e:?}"))
            .unwrap_or_else(|| panic!("face {pick}: no removable round"));
        let (back, _) = Body::from_record(&removed.record, true).unwrap();
        let report = back.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "face {pick}: {}", report.text);
        assert!(back.is_manifold_solid().unwrap(), "face {pick}");
        let (v, want) = (back.volume(1e-10).unwrap(), sharp + round);
        assert!(rel(v, want) < 1e-9, "face {pick}: {v} {want}");
    }
}

/// SolidCraft: Delete Face on two separate rounds picked together. The cylinder of radius
/// 12.5 about the z axis runs from z = -5 to 25, the box from x = -50 to the axis, 24 wide
/// (its sides at y = ±12, so they cut the cylinder) and 18 high, and the arcs where its top and
/// its bottom meet the cylinder are rounded 3. The two rounds share no edge: each was taken off
/// alone, but picked together they were read as one chain and refused (`NotOneTangentChain`,
/// which SolidCraft showed as "select all the round faces").
///
/// Expected: both go, one closed, valid solid with the sharp body's closed-form volume: the
/// cylinder and the box less what they share, the part of the cylinder's disc between the
/// sides on the box's side of the axis, `a sqrt(R² - a²) + R² asin(a / R)` for the half width
/// `a` = 12, over the box's height.
#[test]
fn delete_fillet_chain_takes_separate_rounds_off_together() {
    use solidcore_record::brep::Surface as S;
    all_fixes();
    let (big, half, r, top) = (12.5_f64, 12.0_f64, 3.0, 18.0);
    let cylinder = make_cylinder([0.0, 0.0, -5.0], big, 30.0).unwrap();
    let block = make_box([-50.0, -half, 0.0], [50.0, 2.0 * half, top]).unwrap();
    let b = solidcore_ops::boolean::boolean(cylinder, block, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let edges = [
        nearest_edge(&b, [-big, 0.0, top]),
        nearest_edge(&b, [-big, 0.0, 0.0]),
    ];
    assert_ne!(edges[0], edges[1]);
    blend(&b, Blend::Round, &edges, &[r, r], &[], Corners::Filled).unwrap();
    let shared = half * (big * big - half * half).sqrt() + big * big * det::asin(half / big);
    let sharp = PI * big * big * 30.0 + 50.0 * 2.0 * half * top - shared * top;
    let (record, order) = b.to_record().unwrap();
    let rounds: Vec<usize> = (0..record.faces.len())
        .filter(|&i| {
            !matches!(
                record.faces[i].surface,
                S::Plane { .. } | S::PlaneThrough { .. } | S::Cylinder { .. }
            )
        })
        .collect();
    assert_eq!(rounds.len(), 2, "{rounds:?}");
    let removed = blend::delete_fillet_chain(&b, &order, &rounds)
        .unwrap()
        .expect("two removable rounds");
    let (back, _) = Body::from_record(&removed.record, true).unwrap();
    let report = back.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(back.is_manifold_solid().unwrap());
    let (v, want) = (back.volume(1e-10).unwrap(), sharp);
    assert!(rel(v, want) < 1e-9, "{v} {want}");
}

/// The record faces of `b` that `keep` takes, with the record and its order.
fn record_faces_where(
    b: &Body,
    keep: impl Fn(&solidcore_record::brep::Surface) -> bool,
) -> (Vec<usize>, Order) {
    let (record, order) = b.to_record().unwrap();
    let faces = (0..record.faces.len())
        .filter(|&i| keep(&record.faces[i].surface))
        .collect();
    (faces, order)
}

/// A chamfer on a 20 mm cube's edge has no tangent edge: its sides are the pair along the
/// faces they meet, and taking it off gives the sharp cube back.
#[test]
fn delete_fillet_chain_takes_a_box_edge_chamfer_off() {
    use solidcore_record::brep::Surface as S;
    all_fixes();
    let cube = make_box([0.0; 3], [20.0; 3]).unwrap();
    let edge = nearest_edge(&cube, [10.0, 20.0, 20.0]);
    blend(&cube, Blend::Chamfer, &[edge], &[2.0], &[], Corners::Filled).unwrap();
    let (slanted, order) = record_faces_where(&cube, |s| match s {
        S::Plane { u_axis, v_axis, .. } => {
            let n = Vec3::new(u_axis[0], u_axis[1], u_axis[2])
                .cross(Vec3::new(v_axis[0], v_axis[1], v_axis[2]));
            [n.x, n.y, n.z].iter().filter(|c| c.abs() > 1e-9).count() > 1
        }
        _ => false,
    });
    assert_eq!(slanted.len(), 1, "{slanted:?}");
    let removed = blend::delete_fillet_chain(&cube, &order, &slanted)
        .unwrap()
        .expect("a removable chamfer");
    assert_eq!(
        [removed.record.faces.len(), removed.record.edges.len()],
        [6, 12]
    );
    let (back, _) = Body::from_record(&removed.record, true).unwrap();
    let v = back.volume(1e-9).unwrap();
    assert!((v - 8000.0).abs() < 1e-6 * 8000.0, "{v}");
}

/// The faces under a chamfered cube edge are no chamfers: each is 18 wide beside a chamfer
/// 2.8 wide, though the chamfer's plane and the face beyond meet past it. They are refused as
/// before chamfers were removed, and the body is left as it was.
#[test]
fn delete_fillet_chain_refuses_the_faces_under_a_box_edge_chamfer() {
    use solidcore_record::brep::Surface as S;
    all_fixes();
    let cube = make_box([0.0; 3], [20.0; 3]).unwrap();
    let edge = nearest_edge(&cube, [10.0, 20.0, 20.0]);
    blend(&cube, Blend::Chamfer, &[edge], &[2.0], &[], Corners::Filled).unwrap();
    for axis in [1, 2] {
        let (under, order) = record_faces_where(&cube, |s| match s {
            S::Plane {
                origin,
                u_axis,
                v_axis,
            } => {
                let n = Vec3::new(u_axis[0], u_axis[1], u_axis[2])
                    .cross(Vec3::new(v_axis[0], v_axis[1], v_axis[2]));
                [n.x, n.y, n.z][axis].abs() > 1.0 - 1e-9 && (origin[axis] - 20.0).abs() < 1e-9
            }
            _ => false,
        });
        assert_eq!(under.len(), 1, "{axis}: {under:?}");
        let before = cube.to_record().unwrap().0;
        let removed = blend::delete_fillet_chain(&cube, &order, &under).unwrap();
        assert!(removed.is_none(), "{axis}");
        assert_eq!(cube.to_record().unwrap().0, before, "{axis}");
    }
}

/// A hole's chamfer is a ring chamfer between the plate's top and the hole's wall: its sharp
/// edge is the circle where the two meet, and taking it off gives the plain hole back.
#[test]
fn delete_fillet_chain_takes_a_hole_chamfer_off() {
    use solidcore_record::brep::Surface as S;
    all_fixes();
    let plate = make_box([0.0; 3], [40.0, 30.0, 5.0]).unwrap();
    let pin = make_cylinder([20.0, 15.0, -1.0], 3.0, 7.0).unwrap();
    let holed = solidcore_ops::boolean::boolean(plate, pin, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let plain_faces = holed.to_record().unwrap().0.faces.len();
    let edge = nearest_edge(&holed, [20.0, 18.0, 5.0]);
    blend(
        &holed,
        Blend::Chamfer,
        &[edge],
        &[1.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let (cone, order) = record_faces_where(&holed, |s| matches!(s, S::Cone { .. }));
    assert_eq!(cone.len(), 1, "{cone:?}");
    let widest =
        |r: &solidcore_record::brep::Brep| r.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
    let before = widest(&holed.to_record().unwrap().0);
    let removed = blend::delete_fillet_chain(&holed, &order, &cone)
        .unwrap()
        .expect("a removable ring chamfer");
    assert_eq!(removed.record.faces.len(), plain_faces);
    let after = widest(&removed.record);
    assert!(after <= before, "{after} {before}");
    let (back, _) = Body::from_record(&removed.record, true).unwrap();
    let v = back.volume(1e-9).unwrap();
    let want = 6000.0 - 45.0 * PI;
    assert!((v - want).abs() < 1e-6 * want, "{v} {want}");
}

/// A rectangle `2w` by `2h` about the origin extruded `height` with every wall leaning in by
/// `taper` degrees: a frustum whose top is `2(w - height tan(taper))` by
/// `2(h - height tan(taper))`.
fn leaning_block(w: f64, h: f64, taper: f64, height: f64) -> Body {
    let p = [[-w, -h], [w, -h], [w, h], [-w, h]];
    let profile: Vec<Curve> = (0..4)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % 4]);
            Curve::Line {
                start: [a[0], a[1], 0.0],
                end: [b[0], b[1], 0.0],
            }
        })
        .collect();
    let draft = taper.to_radians();
    extrude(
        &profile,
        [0.0, 0.0, 1.0],
        height,
        draft,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// What a round of radius `size` (`round`) or an equal-distance chamfer of `size` takes off
/// the top end edge of [`leaning_block`], of length `l`, its walls leaning `taper` radians.
///
/// In the section square to the edge (the edge at the origin O, the top running off along
/// u1 = (-1, 0), the end wall down along u2 = (sin taper, -cos taper)) the faces' normals
/// differ by a = 90 degrees - taper. A round touches both faces t = r tan(a/2) from O, its
/// centre C r / cos(a/2) from O on the bisector; its section is the kite O T1 C T2 less the
/// sector C T1 T2 of angle a, whose centroid lies 2 r sin(a/2) / (3 a/2) from C towards O. A
/// chamfer's section is the triangle O (d u1) (d u2). Each is a section S of area A whose
/// points lie a depth z (A `z_bar` in all) below the top.
///
/// Along the edge the section is cut by the two long walls, which lean out by taper: at
/// depth z they stand l/2 + z tan(taper) either side of the edge's middle. The cut takes
/// the integral over S of (l + 2 z tan(taper)), which is A l + 2 tan(taper) A `z_bar`, in
/// closed form, whatever the ends' slant (the walls are planes, and S lies inside them).
fn leaning_end_cut(round: bool, size: f64, l: f64, taper: f64) -> f64 {
    let a = std::f64::consts::FRAC_PI_2 - taper;
    let (u1, u2) = ([-1.0, 0.0], [det::sin(taper), -det::cos(taper)]);
    // area and first moment of depth of a triangle
    let triangle = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        let area = ((q[0] - p[0]) * (r[1] - p[1]) - (r[0] - p[0]) * (q[1] - p[1])).abs() / 2.0;
        (area, -area * (p[1] + q[1] + r[1]) / 3.0)
    };
    let o = [0.0, 0.0];
    let (area, moment) = if round {
        let t = size * det::tan(a / 2.0);
        let bisector = [u1[0] + u2[0], u1[1] + u2[1]];
        let n = det::hypot(bisector[0], bisector[1]);
        let b = [bisector[0] / n, bisector[1] / n];
        let oc = size / det::cos(a / 2.0);
        let c = [oc * b[0], oc * b[1]];
        let (a1, m1) = triangle(o, [t * u1[0], t * u1[1]], c);
        let (a2, m2) = triangle(o, [t * u2[0], t * u2[1]], c);
        let sector = size * size * a / 2.0;
        let centroid = c[1] - b[1] * 2.0 * size * det::sin(a / 2.0) / (3.0 * a / 2.0);
        (a1 + a2 - sector, m1 + m2 + sector * centroid)
    } else {
        let d = size;
        triangle(o, [d * u1[0], d * u1[1]], [d * u2[0], d * u2[1]])
    };
    area * l + 2.0 * det::tan(taper) * moment
}

/// #22336: a round or a chamfer on the short end edge of a ridge whose walls lean out below
/// it. The round's foot on the end wall lies below the edge, where the long walls stand
/// farther apart, so the round runs past each end of the edge by
/// r tan((90 degrees - taper) / 2) sin(taper) (a chamfer d sin(taper)) before the long walls
/// trim it. The fillet surface and the faces it is traced on were continued past the edge by
/// a multiple of the edge's length (twice it after the rail-end retries), so a blend that
/// reaches farther than twice the edge's length failed with "failure to calculate
/// intersection of fillet surface with side face". Each row of the issue's table, just under
/// and above its old cutoff and at 1.5 times it, and the issue's own r 14 and d 6 (with the
/// r 13.5 and d 5.6 that built before), give the frustum less [`leaning_end_cut`]: seven
/// faces, fifteen edges and ten vertices, valid.
#[test]
fn a_short_ridge_end_rounds_and_chamfers_past_twice_its_length() {
    all_fixes();
    // (half width, half depth, taper in degrees, height, the round's old cutoff)
    let rows = [
        (30.0_f64, 21.0_f64, 45.0_f64, 20.0_f64, 13.6569_f64),
        (30.0, 22.0, 45.0, 20.0, 27.3137),
        (31.0, 17.5, 34.0, 25.0, 8.5735),
        (31.0, 17.5, 33.5, 25.0, 12.852),
        (31.0, 17.5, 34.3, 25.0, 5.9939),
    ];
    let mut cases = vec![
        (rows[0], true, 13.5),
        (rows[0], true, 14.0),
        (rows[0], false, 5.6),
        (rows[0], false, 6.0),
    ];
    for row in rows {
        let (_, h, taper, height, cutoff) = row;
        let l = 2.0 * (h - height * det::tan(taper.to_radians()));
        // a chamfer's old cutoff: d sin(taper) = 2 l
        let chamfer_cutoff = 2.0 * l / det::sin(taper.to_radians());
        for f in [0.95, 1.05, 1.5] {
            cases.push((row, true, f * cutoff));
            cases.push((row, false, f * chamfer_cutoff));
        }
    }
    for ((w, h, taper, height, _), round, size) in cases {
        let lean = taper.to_radians();
        let (top_w, top_h) = (w - height * det::tan(lean), h - height * det::tan(lean));
        // the prismatoid: h/6 (bottom + top + 4 middle)
        let middle = (w + top_w) * (h + top_h);
        let frustum = height / 6.0 * (4.0 * w * h + 4.0 * top_w * top_h + 4.0 * middle);
        let body = leaning_block(w, h, taper, height);
        let edge = edge_at(&body, [top_w, 0.0, height]);
        let kind = if round { Blend::Round } else { Blend::Chamfer };
        let case = format!("{w} x {h}, taper {taper}, {kind:?} {size}");
        blend(&body, kind, &[edge], &[size], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        assert!(body.check(CheckLevel::All).unwrap().is_valid(), "{case}");
        assert_eq!(body.counts().unwrap(), [7, 15, 10], "{case}");
        let expected = frustum - leaning_end_cut(round, size, 2.0 * top_h, lean);
        let v = volume(&body);
        assert!(rel(v, expected) < 1e-9, "{case}: {v} {expected}");
    }
}

/// An ellipse of half-axes `a` along x and `b` along y about the z axis at z = `height`,
/// four rational quadratic quarters (the middle weight cos 45 degrees), extruded `height`
/// down with every wall leaning out by `taper` degrees: the top is the ellipse, the wall
/// the profile's offset outward by z tan(taper) at depth z.
fn drafted_ellipse(a: f64, b: f64, taper: f64, height: f64) -> Body {
    let at = |k: i32| {
        let t = f64::from(k) * PI / 2.0;
        [a * det::cos(t), b * det::sin(t)]
    };
    let profile: Vec<Curve> = (0..4)
        .map(|k| {
            let (p, q) = (at(k), at(k + 1));
            Curve::Nurbs {
                degree: 2,
                points: vec![
                    [p[0], p[1], height, 1.0],
                    [
                        p[0] + q[0],
                        p[1] + q[1],
                        height,
                        std::f64::consts::FRAC_1_SQRT_2,
                    ],
                    [q[0], q[1], height, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            }
        })
        .collect();
    extrude(
        &profile,
        [0.0, 0.0, -1.0],
        height,
        -taper.to_radians(),
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// The perimeter of an ellipse of half-axes `a` and `b`: pi (a + b) times the sum over n of
/// C(1/2, n)^2 h^n, h = ((a - b) / (a + b))^2 (Gauss-Kummer).
fn ellipse_perimeter(a: f64, b: f64) -> f64 {
    let h = det::powi((a - b) / (a + b), 2);
    let (mut c, mut hn, mut sum) = (1.0_f64, 1.0_f64, 1.0_f64);
    for n in 1..200 {
        c *= (0.5 - f64::from(n - 1)) / f64::from(n);
        hn *= h;
        sum += c * c * hn;
    }
    PI * (a + b) * sum
}

/// #21547: a round of radius `r` on the top rim of [`drafted_ellipse`]. The rim is a tangent
/// chain of four edges between the top and four drafted B-spline walls, each wall a fit of
/// the profile's offset that is only G0 across its inner knots, so the round's stations
/// cross a slight tangent kink of the wall. The round was refused by the check (at the
/// issue's sizes): the blend face's definition failed to evaluate at a station next to such
/// a kink, and the gap test measured from that undefined point (a 9.4 mm edge gap); and the
/// rail's uv curve crossed the kink's line beside the station, so the rail on the wall took
/// a knot 1e-7 from it (`Bad Repeated CPts`). The issue's part also intersects a block,
/// which clips the lower wall, not the rim: left out here.
///
/// Closed form. The wall stands at depth z a distance z tan(taper) outside the rim, so a
/// section of the solid at depth z has the area A + L z t + pi z^2 t^2 (A = pi a b, L the
/// rim's length, t = tan(taper)): the body is A h + L t h^2 / 2 + pi t^2 h^3 / 3. In the
/// plane square to the rim (x inward from the rim, y up) the top runs along u1 = (1, 0) and
/// the wall down along u2 = (-sin(taper), -cos(taper)), their normals turning by
/// a = 90 degrees - taper; the round takes the kite O T1 C T2 less the sector C T1 T2, as in
/// [`leaning_end_cut`]. A point of that section a distance x inside the rim sweeps
/// L - 2 pi x round the convex rim, so the round takes S L - 2 pi Mx, S the section's area
/// and Mx its first moment in x. The drafted wall is a fit of its offset within the zone
/// tolerance (1e-5), so the body is checked against its closed form to 1e-6 of itself, and
/// what the round takes (the volumes before less after) to that fit over the band the round
/// takes from the wall: the zone tolerance times L times the round's tangent length there.
#[test]
fn a_round_on_the_top_rim_of_a_drafted_ellipse_matches_its_closed_form() {
    all_fixes();
    // (half-axes, taper in degrees, height, radius): the plan's stand-in, then the issue's
    for (a, b, taper, height, r) in [
        (15.0_f64, 10.0, 25.0_f64, 10.0, 2.0),
        (7.5, 2.5, 40.0, 6.0, 0.2),
    ] {
        let case = format!("ellipse {a} x {b}, taper {taper}, height {height}, round {r}");
        let lean = taper.to_radians();
        let t = det::tan(lean);
        let l = ellipse_perimeter(a, b);
        let drafted = PI * a * b * height
            + l * t * height * height / 2.0
            + PI * t * t * det::powi(height, 3) / 3.0;
        let body = drafted_ellipse(a, b, taper, height);
        let v = volume(&body);
        assert!(rel(v, drafted) < 1e-6, "{case}: drafted {v} {drafted}");
        let rim = edge_at(
            &body,
            [
                a * std::f64::consts::FRAC_1_SQRT_2,
                b * std::f64::consts::FRAC_1_SQRT_2,
                height,
            ],
        );
        let chain = tangent_chain(&body, None, &[rim], &[], HALF_DEGREE)
            .unwrap()
            .members;
        assert_eq!(chain.len(), 4, "{case}: {chain:?}");
        blend(&body, Blend::Round, &chain, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {}", report.text);
        // the section: O at the rim, x inward, y up
        let sector_angle = std::f64::consts::FRAC_PI_2 - lean;
        let (u1, u2) = ([1.0, 0.0], [-det::sin(lean), -det::cos(lean)]);
        let tangent = r * det::tan(sector_angle / 2.0);
        let bisector = [u1[0] + u2[0], u1[1] + u2[1]];
        let n = det::hypot(bisector[0], bisector[1]);
        let bis = [bisector[0] / n, bisector[1] / n];
        let oc = r / det::cos(sector_angle / 2.0);
        let c = [oc * bis[0], oc * bis[1]];
        // area and first moment in x of the triangle O p c
        let triangle = |p: [f64; 2]| {
            let area = (p[0] * c[1] - c[0] * p[1]).abs() / 2.0;
            (area, area * (p[0] + c[0]) / 3.0)
        };
        let (s1, m1) = triangle([tangent * u1[0], tangent * u1[1]]);
        let (s2, m2) = triangle([tangent * u2[0], tangent * u2[1]]);
        let sector = r * r * sector_angle / 2.0;
        let from_c = 2.0 * r * det::sin(sector_angle / 2.0) / (3.0 * sector_angle / 2.0);
        let sector_x = c[0] - bis[0] * from_c;
        let (s, mx) = (s1 + s2 - sector, m1 + m2 - sector * sector_x);
        let taken = v - volume(&body);
        let want = s * l - 2.0 * PI * mx;
        let fit = solidcore::geom::tol::ZONE_TOL_3D * l * tangent;
        assert!(
            (taken - want).abs() <= fit,
            "{case}: the round takes {taken}, {want} in closed form (the wall's fit allows {fit})"
        );
    }
}

/// A chamfer chain running onto a single-branch degenerate tangent cusp between two
/// tangent fillets builds cleanly in both orientations (cusp at start or end of the edge).
#[test]
fn chamfer_chain_ending_at_single_branch_tangent_cusp_builds_both_hands() {
    all_fixes();
    for (y_face, label) in [(0.0_f64, "front"), (20.0_f64, "back")] {
        let body = make_box([0.0; 3], [20.0, 20.0, 20.0]).unwrap();
        let top_right = edge_at(&body, [20.0, 10.0, 20.0]);
        blend(
            &body,
            Blend::Chamfer,
            &[top_right],
            &[6.0],
            &[],
            Corners::Filled,
        )
        .unwrap();

        let vertical = edge_at(&body, [20.0, y_face, 7.0]);
        blend(
            &body,
            Blend::Round,
            &[vertical],
            &[1.5],
            &[],
            Corners::Filled,
        )
        .unwrap();

        let bevel_wall = edge_at(&body, [20.0, 10.0, 14.0]);
        blend(
            &body,
            Blend::Round,
            &[bevel_wall],
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();

        let before = volume(&body);
        let seed = edge_at(&body, [16.25, y_face, 17.75]);
        let chain = tangent_chain(&body, None, &[seed], &[], 2.0_f64.to_radians()).unwrap();
        assert_eq!(chain.members.len(), 3, "{label}: {chain:?}");

        blend(
            &body,
            Blend::Chamfer,
            &chain.members,
            &[0.4],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        body.check_solid().unwrap();
        assert!(body.check(CheckLevel::All).unwrap().is_valid(), "{label}");
        assert!(volume(&body) < before, "{label}");
    }
}

/// The plate of the kernel case `22151-fillet-wing-cusps-tangent-chain-r2` (#22151): the body
/// its blend takes, followed back through the copies and tags to a body the entry gives. A
/// plate outlined by a centre arc R 25, wings R 15 at x = +-45 and tangent lines, extruded 20
/// at -2 degrees, under a boss whose foot circle is the centre arcs' top edge, drafted alike.
fn wing_plate() -> Body {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/22151-fillet-wing-cusps-tangent-chain-r2"
    );
    let entry: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}.json")).unwrap()).unwrap();
    let calls = entry["calls"].as_array().unwrap();
    let given = entry["bodies"].as_object().unwrap();
    let blend_call = calls
        .iter()
        .find(|c| c["op"].as_str().unwrap().starts_with("blend"))
        .unwrap();
    let mut id = blend_call["inputs"][0].as_str().unwrap().to_owned();
    while !given.contains_key(&id) {
        let made = calls
            .iter()
            .find(|c| {
                c["outputs"]
                    .as_array()
                    .is_some_and(|o| o.iter().any(|x| x.as_str() == Some(id.as_str())))
            })
            .unwrap();
        id = made["inputs"][0].as_str().unwrap().to_owned();
    }
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(format!("{dir}.bodies.json.gz")).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let mut records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records[&id].take()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// A wing's four top edges (`side` +1 the right wing, -1 its mirror image) rounded r 2 in one
/// blend: the inner arc at the boss's foot (concave), the outer arc and the two lines (convex).
/// The volume it removes and the body.
fn wing_rounded(side: f64) -> (f64, Body) {
    let b = wing_plate();
    let before = b.volume(1e-10).unwrap();
    let edges: Vec<usize> = [
        [24.301_584_610_165_037, 0.0, 20.0],
        [26.789_241_024_481_07, -18.818_968_619_381_54, 20.0],
        [59.301_584_610_165_02, 0.0, 20.0],
        [26.789_241_024_481_12, 18.818_968_619_381_565, 20.0],
    ]
    .iter()
    .map(|p| nearest_edge(&b, [side * p[0], p[1], p[2]]))
    .collect();
    blend(&b, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
    (before - b.volume(1e-10).unwrap(), b)
}

/// #22151: each line runs tangentially into the arc at the boss's foot, so the wing's top
/// narrows to zero width at two cusps. The rounds meet there as the blend corner's Roll-over
/// (convex first, then the concave round with the lines' rounds' ends on the boss's cone as
/// one chain), not the Mixed corner, whose Coons fill removed 46.650 here and 46.625 on the
/// mirror image, following where the cone's parametric seam lay. A mirror image removes the
/// same volume, to rounding, and no face is a Mixed corner's.
#[test]
fn a_wing_through_its_cusps_rolls_over_alike_on_either_side() {
    rig_fixes();
    let (right, rb) = wing_rounded(1.0);
    let (left, lb) = wing_rounded(-1.0);
    assert!(
        (right - left).abs() <= 1e-9 * right,
        "right {right} left {left}"
    );
    for b in [&rb, &lb] {
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let (_, brep) = kernel_copy(b);
        for &f in brep.face_list() {
            let s = brep.face(f).unwrap().surface.as_ref().unwrap();
            let mixed = matches!(
                s.procedural_blend(),
                Some(BlendRef::Corner { corner, .. })
                    if corner.kind() == solidcore::surface::procedural_blend::corner::CornerKind::Mixed
            );
            assert!(!mixed, "a Mixed corner's face");
        }
    }
}

fn auto_turn_options() -> BlendOptions {
    BlendOptions {
        turn: Turn::Auto,
        ..BlendOptions::default()
    }
}

/// Exact Steiner volume of a `60 x 40 x 20` box rounded by `r = 4` on all 12 edges.
fn rounded_60_40_20_box_volume() -> f64 {
    let (x, y, z, r) = (52.0, 32.0, 12.0, 4.0);
    x * y * z
        + 2.0 * r * (x * y + y * z + z * x)
        + PI * r * r * (x + y + z)
        + (4.0 / 3.0) * PI * r * r * r
}

fn max_edge_tolerance(body: &Body) -> f64 {
    let (_, brep) = kernel_copy(body);
    brep.edges()
        .iter()
        .map(|(_, rec)| rec.tolerance)
        .fold(0.0_f64, f64::max)
}

/// 11 of 12 edge midpoints of a `60 x 40 x 20` box at `[x0, 0, 0]`: leaves the vertical edge at
/// `(x0, 0, 10)` sharp so two vertices have 2 rounded edges (forcing `FilletSession` under
/// `Turn::Auto`) and six vertices have 3 rounded edges (building 6 `BallPatch` corners).
fn eleven_box_edge_midpoints(x0: f64) -> [[f64; 3]; 11] {
    [
        [x0 + 30.0, 0.0, 20.0],
        [x0 + 60.0, 20.0, 20.0],
        [x0 + 30.0, 40.0, 20.0],
        [x0, 20.0, 20.0],
        [x0 + 30.0, 0.0, 0.0],
        [x0 + 60.0, 20.0, 0.0],
        [x0 + 30.0, 40.0, 0.0],
        [x0, 20.0, 0.0],
        [x0 + 60.0, 0.0, 10.0],
        [x0 + 60.0, 40.0, 10.0],
        [x0, 40.0, 10.0],
    ]
}

fn fillet_box_all_12_auto(x0: f64) -> Body {
    let body = make_box([x0, 0.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let edges: Vec<usize> = (0..12).collect();
    blend_with(
        &body,
        Blend::Round,
        &edges,
        &[4.0],
        &[],
        Corners::Filled,
        auto_turn_options(),
    )
    .unwrap();
    body
}

fn fillet_box_11_edges_auto(x0: f64) -> Body {
    let body = make_box([x0, 0.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let pts = eleven_box_edge_midpoints(x0);
    let edges = solidcore_ops::pick::edges(&body, &pts, 1e-3)
        .unwrap()
        .unwrap();
    assert_eq!(edges.len(), 11);
    blend_with(
        &body,
        Blend::Round,
        &edges,
        &[4.0],
        &[],
        Corners::Filled,
        auto_turn_options(),
    )
    .unwrap();
    body
}

fn fillet_box_2_adjacent_auto(x0: f64) -> Body {
    let body = make_box([x0, 0.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let pts = [[x0 + 30.0, 0.0, 20.0], [x0 + 60.0, 20.0, 20.0]];
    let edges = solidcore_ops::pick::edges(&body, &pts, 1e-3)
        .unwrap()
        .unwrap();
    assert_eq!(edges.len(), 2);
    blend_with(
        &body,
        Blend::Round,
        &edges,
        &[4.0],
        &[],
        Corners::Filled,
        auto_turn_options(),
    )
    .unwrap();
    body
}

/// #22467: planar rounds with 1-round open ends / 3-round corners (all 12 edges of a box) under
/// `Turn::Auto` and `Corners::Filled` at `x = 2000` match `x = 0` in validity, counts, Steiner
/// volume, and edge tolerances.
#[test]
fn far_origin_fillet_auto_box_matches_origin_geometry() {
    all_fixes();

    let origin = fillet_box_all_12_auto(0.0);
    let far = fillet_box_all_12_auto(2000.0);

    let r_origin = origin.check(CheckLevel::All).unwrap();
    let r_far = far.check(CheckLevel::All).unwrap();
    assert!(r_origin.is_valid(), "origin fillet: {r_origin}");
    assert!(r_far.is_valid(), "far fillet: {r_far}");
    assert_eq!(far.solid_count().unwrap(), 1);
    assert_eq!(far.counts().unwrap(), origin.counts().unwrap());

    let expected = rounded_60_40_20_box_volume();
    let v_origin = volume(&origin);
    let v_far = volume(&far);
    assert!(
        (v_origin - expected).abs() < 1e-4,
        "origin volume {v_origin} vs expected {expected}",
    );
    assert!(
        (v_far - expected).abs() < 1e-4,
        "far volume {v_far} vs expected {expected}",
    );
    assert!(
        (v_far - v_origin).abs() < 1e-5,
        "far volume {v_far} drifted from origin {v_origin}",
    );

    let tol_origin = max_edge_tolerance(&origin);
    let tol_far = max_edge_tolerance(&far);
    assert!(
        tol_far <= tol_origin * 2.0 + 1e-6,
        "far max edge tolerance {tol_far:e} grew far above origin {tol_origin:e}",
    );
}

/// #22467: blends requiring `FilletSession` + `stitch_and_orient` (11 of 12 box edges with
/// 2-edge `Turn::Auto` corners + 6 `BallPatch` corners, or 2 adjacent edges) centre far-origin
/// rational curve/surface enclosures and close `BallPatch`/iso trims cleanly at `x = 2000` without
/// volume drift or edge-tolerance blowup.
#[test]
fn far_origin_fillet_session_auto_matches_origin_geometry() {
    all_fixes();

    for (label, build) in [
        (
            "11 edges (6 ball corners + 2 auto turns)",
            fillet_box_11_edges_auto as fn(f64) -> Body,
        ),
        (
            "2 adjacent edges (auto swept turn)",
            fillet_box_2_adjacent_auto as fn(f64) -> Body,
        ),
    ] {
        let origin = build(0.0);
        let far = build(2000.0);

        let r_origin = origin.check(CheckLevel::All).unwrap();
        let r_far = far.check(CheckLevel::All).unwrap();
        assert!(r_origin.is_valid(), "{label} origin: {r_origin}");
        assert!(r_far.is_valid(), "{label} far: {r_far}");
        assert_eq!(far.solid_count().unwrap(), 1, "{label}");
        assert_eq!(far.counts().unwrap(), origin.counts().unwrap(), "{label}");

        let v_origin = volume(&origin);
        let v_far = volume(&far);
        assert!(
            (v_far - v_origin).abs() < 1e-4,
            "{label}: far volume {v_far} drifted from origin {v_origin}",
        );

        let tol_origin = max_edge_tolerance(&origin);
        let tol_far = max_edge_tolerance(&far);
        assert!(
            tol_far <= tol_origin * 2.0 + 1e-6,
            "{label}: far max edge tolerance {tol_far:e} grew far above origin {tol_origin:e}",
        );
    }
}

/// #22467: release timing check that far-origin (`x = 2000`) `Turn::Auto` fillets stay within
/// a small constant factor of origin (`x = 0`) runtime.
#[test]
#[ignore = "release timing benchmark: run with `cargo test --release -p solidcore-ops --test ops blend::far_origin_fillet_auto_matches_origin_geometry_and_runtime -- --ignored --nocapture`"]
fn far_origin_fillet_auto_matches_origin_geometry_and_runtime() {
    all_fixes();

    let measure = |iters: usize, f: fn(f64) -> Body, x0: f64| -> f64 {
        let _ = f(x0);
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            let _ = f(x0);
        }
        t0.elapsed().as_secs_f64() * 1e3 / (iters as f64)
    };

    for (label, iters, build) in [
        (
            "12-edge box (Turn::Auto, exact_round)",
            5,
            fillet_box_all_12_auto as fn(f64) -> Body,
        ),
        (
            "11-edge box (Turn::Auto, FilletSession + 6 BallPatch)",
            3,
            fillet_box_11_edges_auto as fn(f64) -> Body,
        ),
        (
            "2-edge box (Turn::Auto, FilletSession swept turn)",
            5,
            fillet_box_2_adjacent_auto as fn(f64) -> Body,
        ),
    ] {
        let origin_ms = measure(iters, build, 0.0);
        let far_ms = measure(iters, build, 2000.0);
        let ratio = far_ms / origin_ms.max(1e-6);
        eprintln!(
            "[#22467 bench] {label}: x=0 {origin_ms:.2} ms, x=2000 {far_ms:.2} ms (ratio {ratio:.2}x)",
        );
        assert!(
            far_ms <= origin_ms * 3.0 + 5.0,
            "{label}: far-origin ({far_ms:.2} ms) was {ratio:.2}x slower than origin ({origin_ms:.2} ms)",
        );
    }
}

/// The 12-lobed disc's lobe `i`: the centre of its tip arc (radius [`LOBE_R`], 48 from the
/// axis) and the arc's start and end angles about it (110 degrees).
fn lobe(i: usize) -> ([f64; 2], f64, f64) {
    let theta_mid = (i as f64 + 0.5) * std::f64::consts::TAU / 12.0;
    let c = [48.0 * theta_mid.cos(), 48.0 * theta_mid.sin()];
    let half = 55.0_f64.to_radians();
    (c, theta_mid - half, theta_mid + half)
}

/// The lobe arcs' radius.
const LOBE_R: f64 = 7.0;

/// The cubic Bezier from valley `i` (40 from the axis) to lobe `i`'s start: its control points
/// sit 43 and `bulge` from the axis, 4 and 7 degrees from the valley. (The spline after the
/// lobe is its mirror image about the lobe's middle.)
fn spline_before_lobe(i: usize, bulge: f64) -> [[f64; 2]; 4] {
    let theta_i = i as f64 * std::f64::consts::TAU / 12.0;
    let pt = |r: f64, a: f64| [r * a.cos(), r * a.sin()];
    let (c, start, _) = lobe(i);
    [
        pt(40.0, theta_i),
        pt(43.0, theta_i + 4.0_f64.to_radians()),
        pt(bulge, theta_i + 7.0_f64.to_radians()),
        [c[0] + LOBE_R * start.cos(), c[1] + LOBE_R * start.sin()],
    ]
}

/// A 12-lobed disc, `height` thick: lobe tip arcs of radius 7 about centres 48 from the axis
/// (110 degrees each), joined by cubic Bezier splines through the valleys 40 from the axis
/// ([`spline_before_lobe`] and its mirror image). At `bulge` 47 the spline dips inside its
/// lobe's circle by more than half a millimetre before the lobe, at 49 by less (0.37 at the
/// nearest), at 51 it arrives from outside.
fn lobed_disc(height: f64, bulge: f64) -> Body {
    let mut profile = Vec::new();
    let bezier = |p: [[f64; 2]; 4]| Curve::Nurbs {
        degree: 3,
        points: p.iter().map(|q| [q[0], q[1], 0.0, 1.0]).collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    for i in 0..12 {
        let (c, start, end) = lobe(i);
        profile.push(bezier(spline_before_lobe(i, bulge)));
        profile.push(Curve::Arc {
            center: [c[0], c[1], 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: LOBE_R,
            start,
            end,
        });
        // the spline after the lobe: the next valley's spline mirrored about the lobe's middle
        let theta_mid = (i as f64 + 0.5) * std::f64::consts::TAU / 12.0;
        let mirror = |p: [f64; 2]| {
            let (cs, sn) = ((2.0 * theta_mid).cos(), (2.0 * theta_mid).sin());
            [cs * p[0] + sn * p[1], sn * p[0] - cs * p[1]]
        };
        let before = spline_before_lobe(i, bulge);
        profile.push(bezier([
            mirror(before[3]),
            mirror(before[2]),
            mirror(before[1]),
            mirror(before[0]),
        ]));
    }
    extrude(
        &profile,
        [0.0, 0.0, 1.0],
        height,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// The volume a round of radius `r` on lobe 0's arc (radius `R` = [`LOBE_R`]) takes off
/// past one of its vertices, by Pappus about the lobe's axis: at each station past the vertex
/// the round takes the section between its rail on the top face (`R - r` from the axis) and
/// the spline's edge (`rho` from the axis), above the torus, whose first moment about the
/// axis is `m(rho) = ∫_{R-r}^{rho} x (r - sqrt(r^2 - (x - R + r)^2)) dx` in closed form;
/// integrated over the spline's angle from the vertex back to where the spline reaches the
/// rail (the End on the end face: the rail crosses the spline's edge there) or, where it
/// never does, to its nearest approach to the axis (the capped End: cut square to the rail
/// there). Returns the volume and whether the spline reaches the rail.
fn run_on_past_vertex(bulge: f64, r: f64) -> (f64, bool) {
    let big_r = LOBE_R;
    let a = big_r - r;
    let moment = |rho: f64| {
        let u = (rho - a).clamp(0.0, r);
        let q = (r * r - u * u).max(0.0).sqrt();
        r * (u * u / 2.0 + a * u) + q.powi(3) / 3.0
            - r.powi(3) / 3.0
            - a * ((u / 2.0) * q + (r * r / 2.0) * (u / r).clamp(-1.0, 1.0).asin())
    };
    let (c, _, _) = lobe(0);
    let p = spline_before_lobe(0, bulge);
    let at = |t: f64| {
        let b = [
            (1.0 - t).powi(3),
            3.0 * t * (1.0 - t).powi(2),
            3.0 * t * t * (1.0 - t),
            t.powi(3),
        ];
        let x = (0..4).map(|k| b[k] * p[k][0]).sum::<f64>() - c[0];
        let y = (0..4).map(|k| b[k] * p[k][1]).sum::<f64>() - c[1];
        (x.hypot(y), y.atan2(x))
    };
    // from the vertex (t = 1) back along the spline, to the rail or to the nearest approach
    let n: i32 = 200_000;
    let mut volume = 0.0;
    let mut prev = at(1.0);
    let mut t_prev = 1.0;
    for i in 1..=n {
        let t = 1.0 - f64::from(i) / f64::from(n);
        let (rho, phi) = at(t);
        if rho < a {
            // the crossing, by interpolation in the step
            let f = (prev.0 - a) / (prev.0 - rho);
            let phi_x = prev.1 + f * (phi - prev.1);
            volume += 0.5 * (moment(prev.0) + moment(a)) * (phi_x - prev.1).abs();
            return (volume, true);
        }
        if rho > prev.0 && i > 1 {
            // past the nearest approach: refine it by the golden section on the step before
            let (mut lo, mut hi) = (t, t_prev + (t_prev - t));
            let gold = 0.5 * (5.0_f64.sqrt() - 1.0);
            for _ in 0..200 {
                let c1 = hi - gold * (hi - lo);
                let c2 = lo + gold * (hi - lo);
                if at(c1).0 < at(c2).0 {
                    hi = c2;
                } else {
                    lo = c1;
                }
            }
            let dip = at(0.5 * (lo + hi));
            volume += 0.5 * (moment(prev.0) + moment(dip.0)) * (dip.1 - prev.1).abs();
            return (volume, false);
        }
        volume += 0.5 * (moment(prev.0) + moment(rho)) * (phi - prev.1).abs();
        prev = (rho, phi);
        t_prev = t;
    }
    (volume, false)
}

/// The volume a round of radius `r` on a lobe arc takes off between its two vertices: the
/// section between the rails less the quarter disc, swept over the arc's 110 degrees (Pappus).
fn capped_round(r: f64) -> f64 {
    let rho = LOBE_R;
    (r * r * (rho - r / 2.0) - (PI * r * r / 4.0) * (rho - r + 4.0 * r / (3.0 * PI)))
        * 110.0_f64.to_radians()
}

/// Rounds lobe 0's top arc edge of the disc at `bulge` with radius `r`: the volume taken off
/// and the faces added, or the refusal.
fn round_lobe(bulge: f64, r: f64) -> Result<(f64, usize), Error> {
    let height = 10.0;
    let theta_mid = 15.0_f64.to_radians();
    let b = lobed_disc(height, bulge);
    let before = volume(&b);
    let faces = b.counts().unwrap()[0];
    let e = edge_at(&b, [55.0 * theta_mid.cos(), 55.0 * theta_mid.sin(), height]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "bulge {bulge} r {r}: {report}");
    Ok((before - volume(&b), b.counts().unwrap()[0] - faces))
}

/// The round of one lobe arc's top edge, r 0.5, where the spline
/// beside it dips inside the lobe's circle by less than the radius (`bulge` 49: by 0.37 at
/// the nearest, 17.7 degrees off the arc at the vertex). The round's rail on the top face,
/// the circle 6.5 from the lobe's centre, then never meets the spline's edge, which turns
/// back at 6.63, and the ball meets the spline wall before its rail meets that wall's edge:
/// the End on the end face found its rail nowhere on its side edge and the fillet was refused
/// ("Corner Edge Computation Failure"). Now the round runs on past the vertex trimmed on the
/// spline wall as far as the wall's edge comes nearest the rail, and is cut square to the
/// rail there with a planar cap: the volume it takes off is the arc's round (Pappus) plus the
/// run-on past each vertex ([`run_on_past_vertex`]), two caps and the round added. Where the
/// spline dips deeper than the radius (`bulge` 47) the rail meets it, the round runs on to
/// the crossing as before, with no cap: the same integral, to the crossing. Where the spline
/// leaves the arc within the kernel's tangency tolerance (`bulge` 50, 8.9 degrees) the vertex
/// is smooth and the End is the smooth End's cap at the vertex, the arc's round alone.
#[test]
fn a_round_whose_rail_never_reaches_the_dipping_side_edge_is_capped_past_the_vertex() {
    all_fixes();
    let r = 0.5;
    for (bulge, caps) in [(47.0, false), (49.0, true)] {
        let (removed, added) =
            round_lobe(bulge, r).unwrap_or_else(|e| panic!("bulge {bulge}: {e:?}"));
        let (run_on, crosses) = run_on_past_vertex(bulge, r);
        assert_eq!(crosses, !caps, "bulge {bulge}");
        assert_eq!(
            added,
            if caps { 3 } else { 1 },
            "bulge {bulge}: the round, and the two caps"
        );
        let want = capped_round(r) + 2.0 * run_on;
        assert!(
            (removed - want).abs() <= 1e-6,
            "bulge {bulge}: removed {removed} against the round and its run-on {want}"
        );
    }
    let (removed, added) = round_lobe(50.0, r).unwrap();
    assert_eq!(added, 3, "the smooth End's two caps");
    assert!(
        (removed - capped_round(r)).abs() <= 1e-7,
        "smooth vertex: removed {removed} against the arc's round {}",
        capped_round(r)
    );
}

/// The volume the round takes off is continuous in the spline's
/// position across the point where its edge stops reaching the rail (r 0.5: `bulge` 48.11
/// reaches it, 48.2 does not), the End on the end face and the capped End being one
/// construction: at every `bulge` the volume is the arc's round plus the run-on integral
/// ([`run_on_past_vertex`]) to the crossing or to the nearest approach, within 1e-6. In the
/// band where the edge misses the rail by less than the cap can be built from (the round
/// dips under the edge by less than the kernel's tolerance at the crest: a gap below about
/// sqrt(2 r 1e-5) = 3e-3, `bulge` 48.12 to 48.14) the End is refused naming the radius
/// whose rail the edge reaches, just below 0.5 ([`Error::TooLarge`] with that size).
#[test]
fn the_volume_is_continuous_where_the_side_edge_stops_reaching_the_rail() {
    all_fixes();
    let r = 0.5;
    let mut refused = Vec::new();
    for bulge in [
        48.0, 48.05, 48.1, 48.11, 48.13, 48.2, 48.3, 48.5, 49.0, 49.5,
    ] {
        match round_lobe(bulge, r) {
            Ok((removed, _)) => {
                let (run_on, _) = run_on_past_vertex(bulge, r);
                let want = capped_round(r) + 2.0 * run_on;
                assert!(
                    (removed - want).abs() <= 1e-6,
                    "bulge {bulge}: removed {removed} against the round and its run-on {want}"
                );
            }
            Err(Error::TooLarge {
                size,
                kind: FitKind::Radius,
                ..
            }) => {
                // the radius whose rail the edge reaches: the round's less the gap
                assert!(
                    size < r && size > r - 0.01,
                    "bulge {bulge}: the fit {size} is not just below the radius"
                );
                refused.push(bulge);
            }
            Err(e) => panic!("bulge {bulge}: {e:?}"),
        }
    }
    assert_eq!(
        refused,
        vec![48.13],
        "the band where the cap would be thinner than the tolerance"
    );
}

/// #23834's part: a base 40 x 30 x 3, a wall 2 thick and 17 tall from x = 18 to 20, and a rib
/// 3.5 x 1.2 standing out from the wall's face to x = 14.5, from z = 3 up to its top at z = 15.
/// The two edges where the rib meets the wall are rounded r 1.25 first (concave: each round
/// adds a fillet beside the rib). Returns the part and the rib's top front edge.
fn rib_on_wall_with_rounded_feet() -> (Body, usize) {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let base = make_box([-20.0, -15.0, 0.0], [40.0, 30.0, 3.0]).unwrap();
    let wall = make_box([18.0, -15.0, 3.0], [2.0, 30.0, 17.0]).unwrap();
    let rib = make_box([14.5, -0.6, 3.0], [3.5, 1.2, 12.0]).unwrap();
    let b = boolean(base, wall, BooleanOp::Union).unwrap().unwrap();
    let b = boolean(b, rib, BooleanOp::Union).unwrap().unwrap();
    let feet = [
        nearest_edge(&b, [18.0, 0.6, 9.0]),
        nearest_edge(&b, [18.0, -0.6, 9.0]),
    ];
    blend(&b, Blend::Round, &feet, &[1.25], &[], Corners::Filled).unwrap();
    let top = nearest_edge(&b, [14.5, 0.0, 15.0]);
    (b, top)
}

/// #23834: the rib's top front edge rounded r after the rib's feet are rounded 1.25. The rib's
/// sides (y = +-0.6) run on tangentially into the feet's fillets at x = 16.75, where each
/// fillet's rim on the rib's top starts to widen the top. Up to r = 2.25 the round's rail on the
/// top (x = 14.5 + r) stays short of that; past it the rail ends on the fillets' rims, and the
/// round takes off the slivers of the fillets above its surface. Before the fix it failed there
/// with status 1001 (`trim_leaks`).
///
/// The removed volume is in closed form. The rib's own part is the round's section,
/// r^2 (1 - pi/4), along the rib's width 1.2. Each fillet's sliver lies over
/// x in [16.75, 14.5 + r]: it is the fillet's width there, w(x) = 1.25 - sqrt(1.25^2 -
/// (x - 16.75)^2), times the round's depth below the top, h(x) = r - sqrt(r^2 - (x - 14.5 -
/// r)^2) (both the fillet and the round are cylinders, the one upright and the other along y).
/// Its integral is taken by Simpson's rule on 20 000 intervals: w and h are smooth there and
/// below 1.25 and r with bounded fourth derivatives, so the rule's error is under 1e-15.
#[test]
fn a_rib_s_top_round_past_its_rounded_feet_takes_off_their_slivers() {
    let simpson = |f: &dyn Fn(f64) -> f64, a: f64, b: f64| {
        let n = 20_000;
        let h = (b - a) / f64::from(n);
        let mut s = f(a) + f(b);
        for i in 1..n {
            s += if i % 2 == 1 { 4.0 } else { 2.0 } * f(a + f64::from(i) * h);
        }
        s * h / 3.0
    };
    for r in [2.2, 2.3, 2.5, 3.0] {
        let (b, top) = rib_on_wall_with_rounded_feet();
        let before = b.volume(1e-10).unwrap();
        blend(&b, Blend::Round, &[top], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: the rib's top does not round: {e:?}"));
        assert_eq!(b.solid_count().unwrap(), 1, "r {r}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let (start, rail) = (16.75, 14.5 + r);
        let slivers = if rail > start {
            2.0 * simpson(
                &|x: f64| {
                    let w = 1.25 - (1.25 * 1.25 - (x - start).powi(2)).max(0.0).sqrt();
                    let h = r - (r * r - (x - rail).powi(2)).max(0.0).sqrt();
                    w * h
                },
                start,
                rail,
            )
        } else {
            0.0
        };
        let removed = 1.2 * r * r * (1.0 - PI / 4.0) + slivers;
        assert!(
            rel(before - b.volume(1e-10).unwrap(), removed) < 1e-9,
            "r {r}: removed {} against {removed}",
            before - b.volume(1e-10).unwrap()
        );
    }
}

/// A box 35.7 x 14.7 x 4.3 at `corner` with the three edges at its corner (`corner` + (35.7,
/// 14.7, 4.3)) rounded `first`, then the bottom edge into that corner rounded `second` with
/// its tangent chain round the vertical round's foot. The rounded body and its volume.
fn round_under_a_corner_round(corner: [f64; 3], first: f64, second: f64) -> (Body, f64) {
    let [x, y, z] = corner;
    let body = make_box(corner, [35.7, 14.7, 4.3]).unwrap();
    let auto = BlendOptions {
        turn: Turn::Auto,
        ..BlendOptions::default()
    };
    let corner_edges: Vec<usize> = [
        [x + 17.85, y + 14.7, z + 4.3],
        [x + 35.7, y + 7.35, z + 4.3],
        [x + 35.7, y + 14.7, z + 2.15],
    ]
    .iter()
    .map(|&p| edge_at(&body, p))
    .collect();
    blend_with(
        &body,
        Blend::Round,
        &corner_edges,
        &[first],
        &[],
        Corners::Filled,
        auto,
    )
    .unwrap();
    let bottom = edge_at(&body, [x + 35.7, y + 3.675, z]);
    let chain = tangent_chain(&body, None, &[bottom], &[], 2.0_f64.to_radians()).unwrap();
    assert_eq!(
        chain.members.len(),
        3,
        "the bottom edge, the round's foot and the next edge"
    );
    blend_with(
        &body,
        Blend::Round,
        &chain.members,
        &[second],
        &[],
        Corners::Filled,
        auto,
    )
    .unwrap();
    let volume = body.volume(1e-10).unwrap();
    (body, volume)
}

/// #18461: a round just under the R 0.7 corner round beside it rolls round that round's foot
/// as a thin surface of revolution (major radius 0.7 - r, 0.035 at most here). Its polar
/// circle starts on that small radius, and its angles were measured from the NURB's end
/// points: 250 mm from the origin they were off by the rounding of a coordinate over that
/// radius, and SMLib's check refused the result (`SmSurfOfRevolution` Test #7, polar curve
/// against sweep interval). At the origin the same rounds were valid. Now the polar circle
/// takes the sweep interval, so the body is valid wherever it sits, with the volume it has at
/// the origin.
#[test]
fn a_round_under_a_corner_round_is_valid_away_from_the_origin() {
    all_fixes();
    for second in [0.665, 0.6895, 0.693, 0.6972] {
        let (far, far_volume) = round_under_a_corner_round([250.3, 120.7, -80.2], 0.7, second);
        let report = far.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {second}: {report}");
        let (near, near_volume) = round_under_a_corner_round([0.0; 3], 0.7, second);
        assert!(
            near.check(CheckLevel::All).unwrap().is_valid(),
            "r {second} at the origin"
        );
        assert!(
            (far_volume - near_volume).abs() <= 1e-9 * near_volume,
            "r {second}: {far_volume} away, {near_volume} at the origin"
        );
    }
}

/// A square pocket 40 x 40 x 5 in a plate 90 x 90 x 8 with a round boss of radius 5 standing
/// on its floor, `gap` from the wall on the side `(dx, dy)` (a unit step along x or y), and
/// the pocket's floor loop and the boss's foot rounded `r`. The boss is a cylinder (its seam at
/// +x), or with `seam` an extruded circle whose seam is turned `seam` radians from the side's
/// direction (the touch's direction at gap 2 r).
fn pocket_with_boss_rounded(
    dx: f64,
    dy: f64,
    gap: f64,
    r: f64,
    seam: Option<f64>,
) -> Result<Body, Error> {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    let plate = make_box([-45.0, -45.0, 0.0], [90.0, 90.0, 8.0]).unwrap();
    let pocket = make_box([-20.0, -20.0, 3.0], [40.0, 40.0, 8.0]).unwrap();
    let pocketed = boolean(plate, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let at = 20.0 - gap - 5.0;
    let (cx, cy) = (dx * at, dy * at);
    let boss = match seam {
        None => make_cylinder([cx, cy, 2.0], 5.0, 6.0).unwrap(),
        Some(e) => {
            let angle = dy.atan2(dx) + e;
            let circle = Curve::Arc {
                center: [cx, cy, 2.0],
                axis: [0.0, 0.0, 1.0],
                reference: [angle.cos(), angle.sin(), 0.0],
                radius: 5.0,
                start: 0.0,
                end: 2.0 * PI,
            };
            extrude(
                &[circle],
                [0.0, 0.0, 1.0],
                6.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap()
        }
    };
    let body = boolean(pocketed, boss, BooleanOp::Union).unwrap().unwrap();
    let edges = [
        edge_at(&body, [20.0, 0.0, 3.0]),
        edge_at(&body, [-20.0, 0.0, 3.0]),
        edge_at(&body, [0.0, 20.0, 3.0]),
        edge_at(&body, [0.0, -20.0, 3.0]),
        edge_at(&body, [cx - 5.0 * dy, cy + 5.0 * dx, 3.0]),
    ];
    blend(&body, Blend::Round, &edges, &[r], &[], Corners::Filled)?;
    Ok(body)
}

/// Issue 23835: the pocket floor's round and the boss foot's round, of one radius r with the boss
/// 2 r from a wall, touch at the one point on the floor between them, which is then a vertex the
/// floor's boundary passes twice. The boss on each of the four sides puts that point at the foot
/// circle's seam vertex, at its parameter middle or between: each side builds, the same body.
///
/// The volume: the plate less the pocket, `90 x 90 x 8 - 40 x 40 x 5`; the boss above the floor,
/// `25 pi 5`; the floor loop's rounds, the section `A = r^2 (1 - pi/4)` along each 40 long wall,
/// mitred at the four sharp upright corners, where the two strips overlap by
/// `r^3 (5/3 - pi/2)` (the integral over the height of the square of the strip's width); the
/// foot's round, `A` turned about the boss's axis (Pappus: its first moment about the boss's wall
/// is `r^3 (5/6 - pi/4)`), `2 pi (5 A + r^3 (5/6 - pi/4))`. The two rounds share only the point
/// where they touch.
///
/// Measured near the touch, gap `2 r + d`: at `d = 1e-5` the rails miss by `d` and meet at their
/// nearest point; at `d = -1e-5` they cross twice, `2 sqrt(2 (r + 5) |d|)` apart, and the rounds
/// overlap in a lens of about `(4/3) sqrt(2 (r + 5) |d|) |d| r`, under 2e-7, far inside the 1e-9
/// relative bound, so the same closed form grades all three. (At `d = -3e-5`, still under the
/// solvers' tolerance of 4e-5, a few placements are refused where the rails are imprinted on the
/// floor: a known limit, not graded here.) The cylinder's seam is at +x: on the +x side it is the
/// touch itself, and at the overlap it lies between the two crossings. With the seam turned a
/// little off the touch, 1e-5 to 1e-3 rad (6e-5 to 6e-3 along the boss's rail), the touch lies
/// next to the seam vertex: within two tolerances of it the touch is the seam vertex, farther it
/// splits the rail. Each body is checked at every level: the two vertices at the touch are one,
/// and the lens leaves no face or edge coinciding with another (Face 32, 33, 34 run at level 2).
#[test]
fn a_boss_round_touching_the_pocket_floor_round_builds_on_every_side() {
    // (r, d, the side, the seam's turn off the touch)
    type Case = (f64, f64, (f64, f64), Option<f64>);
    all_fixes();
    let sides = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
    let mut cases: Vec<Case> = Vec::new();
    for r in [1.0, 0.5] {
        for d in [0.0, 1e-5, -1e-5] {
            for side in sides {
                cases.push((r, d, side, None));
            }
        }
    }
    for e in [1e-5, -1e-5, 1e-4, -1e-4, 1e-3, -1e-3] {
        for side in [(1.0, 0.0), (-1.0, 0.0)] {
            cases.push((1.0, 0.0, side, Some(e)));
        }
    }
    for (r, d, (dx, dy), seam) in cases {
        let a = r * r * (1.0 - PI / 4.0);
        let expected = 90.0 * 90.0 * 8.0 - 40.0 * 40.0 * 5.0 + 125.0 * PI + 160.0 * a
            - 4.0 * det::powi(r, 3) * (5.0 / 3.0 - PI / 2.0)
            + 2.0 * PI * (5.0 * a + det::powi(r, 3) * (5.0 / 6.0 - PI / 4.0));
        let case = format!("r {r}, gap 2 r + {d:e}, side ({dx}, {dy}), seam {seam:?}");
        let body = pocket_with_boss_rounded(dx, dy, 2.0 * r + d, r, seam)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        assert_eq!(body.solid_count().unwrap(), 1, "{case}");
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        let actual = volume(&body);
        assert!(
            rel(actual, expected) < 1e-9,
            "{case}: {actual} != {expected}"
        );
    }
}

#[test]
fn a_full_rounds_rail_touched_at_a_point_by_a_third_round_builds() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    // a quarter turn about z, `q` times
    let turn = |q: usize, p: [f64; 3]| -> [f64; 3] {
        let (mut x, mut y) = (p[0], p[1]);
        for _ in 0..q {
            (x, y) = (-y, x);
        }
        [x, y, p[2]]
    };
    let boxed = |q: usize, lo: [f64; 3], hi: [f64; 3]| {
        let (a, b) = (turn(q, lo), turn(q, hi));
        make_box(
            [a[0].min(b[0]), a[1].min(b[1]), lo[2]],
            [(a[0] - b[0]).abs(), (a[1] - b[1]).abs(), hi[2] - lo[2]],
        )
        .unwrap()
    };
    let (rho, a) = (0.2, 1.0 - PI / 4.0);
    for q in 0..4 {
        for rb in [0.1, 0.0999] {
            let case = format!("turn {q}, boss round {rb}");
            let wall = boxed(q, [9.0, -50.0, -20.0], [10.0, 0.0, 0.0]);
            let plate = boxed(q, [0.0, 0.0, -20.0], [10.0, 1.0, 0.0]);
            let mut b = boolean(wall, plate, BooleanOp::Union).unwrap().unwrap();
            let c = turn(q, [9.2, 0.5, 0.0]);
            let boss = make_cylinder([c[0], c[1], -0.5], rho, 1.5).unwrap();
            b = boolean(b, boss, BooleanOp::Union).unwrap().unwrap();
            let edges = [
                edge_at(&b, turn(q, [10.0, -25.0, 0.0])),
                edge_at(&b, turn(q, [9.0, -25.0, 0.0])),
                edge_at(&b, turn(q, [9.2, 0.7, 0.0])),
            ];
            blend(
                &b,
                Blend::Round,
                &edges,
                &[0.5, 0.5, rb],
                &[],
                Corners::Filled,
            )
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            let want = 1200.0 + PI * rho * rho - a * 0.25 * 101.0
                + 2.0 * PI * (rho * a * rb * rb + det::powi(rb, 3) * (5.0 / 6.0 - PI / 4.0));
            let got = b.volume(1e-11).unwrap();
            assert!(
                (got - want).abs() <= 1e-9 * want,
                "{case}: {got} vs closed form {want}"
            );
        }
    }
}

/// SolidCraft #1370: a circular-arc swept handle whose flat upper end cap protrudes slightly
/// outside a tapered cup cone leaves two mirror-symmetric 3x2 mixed-convexity corners (at +y
/// and -y) where the concave cone/handle edge meets the convex end-cap rim. At each corner
/// the concave fillet meets the extended end-cap plane in a curve whose two ends both lie on
/// the cone (one at +y, one at -y); each corner must take the end nearest its own vertex
/// rather than the first end on the face.
#[test]
fn symmetric_3x2_mixed_corners_on_cone_handle_pick_nearest_extended_end() {
    use solidcore_ops::sweep::{sweep_placed, Curve, SweepFrame};
    all_fixes();

    let cup = make_cone([0.0, 0.0, 0.0], 33.5, 38.497, 88.0).unwrap();

    // Circular profile (r = 6) in the YZ plane at (33.5, 0, 25), swept along an XZ arc
    // through +X to (36.8, 0, 73).
    let cx = 36.881_141_199_226_3_f64;
    let cz = 48.880_984_042_553_195_f64;
    let r_arc = (33.5_f64 - cx).hypot(25.0 - cz);
    let a_start = (25.0_f64 - cz).atan2(33.5 - cx);
    let a_end = (73.0_f64 - cz).atan2(36.8 - cx);

    let profile = [Curve::Arc {
        center: [33.5, 0.0, 25.0],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius: 6.0,
        start: 0.0,
        end: std::f64::consts::TAU,
    }];
    let path = [Curve::Arc {
        center: [cx, 0.0, cz],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: r_arc,
        start: a_start,
        end: a_end,
    }];
    let (handle, _, _) = sweep_placed(&profile, &path, SweepFrame::Follow, true).unwrap();
    let base = solidcore_ops::boolean::boolean(cup, handle, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let base_vol = base.volume(1e-6).unwrap();

    let (k, brep) = kernel_copy(&base);
    let mut edges: Vec<usize> = Vec::new();
    for (i, &e) in brep.edge_list().iter().enumerate() {
        let ed = brep.edge(e).unwrap();
        let mid_t = 0.5 * (ed.interval.min() + ed.interval.max());
        let mid = ed
            .curve
            .as_ref()
            .unwrap()
            .evaluate_point(&k, mid_t)
            .unwrap();
        let faces = edge::faces(&brep, e, None).unwrap();
        if mid.x > 34.0 && mid.z > 60.0 && mid.z < 85.0 && faces.len() == 2 && faces[0] != faces[1]
        {
            let f0 = brep
                .face(faces[0])
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .type_string();
            let f1 = brep
                .face(faces[1])
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .type_string();
            if f0.contains("BSpline") || f1.contains("BSpline") {
                edges.push(i);
            }
        }
    }
    assert_eq!(
        edges.len(),
        4,
        "expected 3 cone/handle edges + 1 cap rim edge"
    );

    let mut prev_vol = base_vol;
    for radius in [1.0, 1.5] {
        let b = base.copy().unwrap();
        let radii = vec![radius; edges.len()];
        let out = blend(&b, Blend::Round, &edges, &radii, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("radius {radius}: {e:?}"));
        assert!(
            out.dropped.iter().all(|&d| !d) && out.holes.is_empty(),
            "radius {radius}: incomplete blend {out:?}"
        );
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "radius {radius}: {report}");

        let vol = b.volume(1e-6).unwrap();
        assert!(
            vol > prev_vol,
            "radius {radius}: expected concave junction fillet to increase volume ({vol} <= {prev_vol})"
        );
        prev_vol = vol;

        // Every -y corner vertex must have a mirror-symmetric +y twin across y = 0.
        let (_, blended_brep) = kernel_copy(&b);
        let pts: Vec<[f64; 3]> = blended_brep
            .vertex_list()
            .iter()
            .map(|&v| blended_brep.vertex(v).unwrap().point)
            .filter(|p| p.x > 34.0 && p.z > 60.0 && p.z < 85.0)
            .map(|p| [p.x, p.y, p.z])
            .collect();
        let neg_y: Vec<[f64; 3]> = pts.iter().copied().filter(|p| p[1] < -1e-4).collect();
        assert_eq!(
            neg_y.len(),
            4,
            "radius {radius}: expected 4 -y corner vertices"
        );
        for p in neg_y {
            let mirror = [p[0], -p[1], p[2]];
            let has_mirror = pts.iter().any(|q| {
                let dx = q[0] - mirror[0];
                let dy = q[1] - mirror[1];
                let dz = q[2] - mirror[2];
                (dx * dx + dy * dy + dz * dz).sqrt() < 1e-4
            });
            assert!(
                has_mirror,
                "radius {radius}: -y corner vertex {p:?} missing +y mirror {mirror:?}"
            );
        }
    }
}

/// Shell (both inward `-1.0` and outward `+1.0`, opening the `z = 0` bottom) of filleted parts
/// crossing `TightCorner` faces (#17346 concave open pocket and convex rounded box): verifies that
/// all four shells build valid solids (`check_solid` + `CheckLevel::All`) and satisfy:
/// - the exact Steiner + Gauss-Bonnet midpoint identities
///   `(V(-1) + V(+1)) / 2 == A_closed + 6 - 2*pi/3` (concave) and
///   `(V(-1) + V(+1)) / 2 == A_closed + 2*pi/3` (convex); and
/// - normal-flip symmetry of the `TightCorner` offset deviation between the 2 concave and 4 convex
///   corners once the exact analytic `(r ± 1, R ± 1)` plane/cylinder offset volume is subtracted.
#[test]
fn tight_corner_filleted_parts_shell_in_both_directions() {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();

    // 1. Concave #17346 open pocket (40 x 20 x 20 minus 20 x 10 x 10 cut, r = 2, R = 5).
    let make_concave_17346 = || {
        let outer = make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]).unwrap();
        let cut = make_box([10.0, 0.0, 10.0], [20.0, 10.0, 10.0]).unwrap();
        let part = boolean(outer, cut, BooleanOp::Subtract).unwrap().unwrap();
        let v_edges = [
            edge_at(&part, [10.0, 10.0, 15.0]),
            edge_at(&part, [30.0, 10.0, 15.0]),
        ];
        blend(&part, Blend::Round, &v_edges, &[2.0], &[], Corners::Filled).unwrap();
        let floor_edges = [
            edge_at(&part, [10.0, 5.0, 10.0]),
            edge_at(&part, [20.0, 10.0, 10.0]),
            edge_at(&part, [30.0, 5.0, 10.0]),
            edge_at(
                &part,
                [
                    10.0 + 2.0 * (1.0 - 0.5_f64.sqrt()),
                    10.0 - 2.0 * (1.0 - 0.5_f64.sqrt()),
                    10.0,
                ],
            ),
            edge_at(
                &part,
                [
                    30.0 - 2.0 * (1.0 - 0.5_f64.sqrt()),
                    10.0 - 2.0 * (1.0 - 0.5_f64.sqrt()),
                    10.0,
                ],
            ),
        ];
        blend(
            &part,
            Blend::Round,
            &floor_edges,
            &[5.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        part
    };

    let v_concave = |lx: f64, ly: f64, lz: f64, px: f64, py: f64, pz: f64, r: f64, big_r: f64| {
        let base = lx * ly * lz - px * py * pz + 2.0 * pz * (1.0 - 0.25 * PI) * r * r;
        let straight = (px + 2.0 * py - 4.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r;
        let corners = 2.0 * (big_r / 3.0) * (big_r * big_r - (1.0 - 0.25 * PI) * r * r);
        base + straight + corners
    };
    let vk0 = v_concave(40.0, 20.0, 20.0, 20.0, 10.0, 10.0, 2.0, 5.0);
    let vk_surrogate = [
        vk0 - v_concave(38.0, 18.0, 19.0, 22.0, 10.0, 10.0, 3.0, 6.0),
        v_concave(42.0, 22.0, 21.0, 18.0, 10.0, 10.0, 1.0, 4.0) - vk0,
    ];

    let mut concave_area = 0.0;
    let mut concave_walls = [0.0; 2];
    for (idx, (label, thickness)) in [
        ("concave inward -1.0", -1.0_f64),
        ("concave outward +1.0", 1.0_f64),
    ]
    .into_iter()
    .enumerate()
    {
        let part = make_concave_17346();
        let whole = part.volume(1e-8).unwrap();
        concave_area = part.area(1e-8).unwrap();
        let (_, order) = part.to_record().unwrap();
        let bottom = part
            .face_at(&order, [20.0, 10.0, 0.0], 1e-6)
            .unwrap()
            .unwrap();
        solidcore_ops::shell(&part, &order, &[bottom], thickness)
            .unwrap_or_else(|e| panic!("{label}: shell failed: {e}"));
        part.check_solid().unwrap();
        let report = part.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        let wall = part.volume(1e-8).unwrap();
        assert!(
            0.0 < wall && wall < whole,
            "{label}: wall {wall} of {whole}"
        );
        assert!(
            rel(wall, vk_surrogate[idx]) < 1e-4,
            "{label}: wall {wall} vs surrogate {}",
            vk_surrogate[idx]
        );
        concave_walls[idx] = wall;
    }
    let concave_closed_area = concave_area - 40.0 * 20.0;
    let concave_steiner = concave_closed_area + 6.0 - (2.0 / 3.0) * PI;
    let concave_avg = 0.5 * (concave_walls[0] + concave_walls[1]);
    assert!(
        rel(concave_avg, concave_steiner) < 1e-6,
        "concave Steiner+GB: avg {concave_avg} vs {concave_steiner}"
    );

    // 2. Convex rounded box (40 x 20 x 20, r = 2 vertical corners, R = 5 top perimeter).
    let make_convex_box = || {
        let part = make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]).unwrap();
        let v_edges = [
            edge_at(&part, [0.0, 0.0, 10.0]),
            edge_at(&part, [40.0, 0.0, 10.0]),
            edge_at(&part, [40.0, 20.0, 10.0]),
            edge_at(&part, [0.0, 20.0, 10.0]),
        ];
        blend(&part, Blend::Round, &v_edges, &[2.0], &[], Corners::Filled).unwrap();
        let d = 2.0 * (1.0 - 0.5_f64.sqrt());
        let top_edges = [
            edge_at(&part, [20.0, 0.0, 20.0]),
            edge_at(&part, [40.0, 10.0, 20.0]),
            edge_at(&part, [20.0, 20.0, 20.0]),
            edge_at(&part, [0.0, 10.0, 20.0]),
            edge_at(&part, [d, d, 20.0]),
            edge_at(&part, [40.0 - d, d, 20.0]),
            edge_at(&part, [40.0 - d, 20.0 - d, 20.0]),
            edge_at(&part, [d, 20.0 - d, 20.0]),
        ];
        blend(
            &part,
            Blend::Round,
            &top_edges,
            &[5.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        part
    };

    let v_convex = |lx: f64, ly: f64, lz: f64, r: f64, big_r: f64| {
        let base = lx * ly * lz - 4.0 * lz * (1.0 - 0.25 * PI) * r * r;
        let straight = (2.0 * (lx + ly) - 8.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r;
        let corners = 4.0 * (big_r / 3.0) * (big_r * big_r - (1.0 - 0.25 * PI) * r * r);
        base - straight - corners
    };
    let vc0 = v_convex(40.0, 20.0, 20.0, 2.0, 5.0);
    let vc_surrogate = [
        vc0 - v_convex(38.0, 18.0, 19.0, 1.0, 4.0),
        v_convex(42.0, 22.0, 21.0, 3.0, 6.0) - vc0,
    ];

    let mut convex_area = 0.0;
    let mut convex_walls = [0.0; 2];
    for (idx, (label, thickness)) in [
        ("convex inward -1.0", -1.0_f64),
        ("convex outward +1.0", 1.0_f64),
    ]
    .into_iter()
    .enumerate()
    {
        let part = make_convex_box();
        let whole = part.volume(1e-8).unwrap();
        convex_area = part.area(1e-8).unwrap();
        let (_, order) = part.to_record().unwrap();
        let bottom = part
            .face_at(&order, [20.0, 10.0, 0.0], 1e-6)
            .unwrap()
            .unwrap();
        solidcore_ops::shell(&part, &order, &[bottom], thickness)
            .unwrap_or_else(|e| panic!("{label}: shell failed: {e}"));
        part.check_solid().unwrap();
        let report = part.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        let wall = part.volume(1e-8).unwrap();
        assert!(
            0.0 < wall && wall < whole,
            "{label}: wall {wall} of {whole}"
        );
        assert!(
            rel(wall, vc_surrogate[idx]) < 1e-4,
            "{label}: wall {wall} vs surrogate {}",
            vc_surrogate[idx]
        );
        convex_walls[idx] = wall;
    }
    let convex_bottom = 40.0 * 20.0 - 4.0 * (1.0 - 0.25 * PI) * 4.0;
    let convex_closed_area = convex_area - convex_bottom;
    let convex_steiner = convex_closed_area + (2.0 / 3.0) * PI;
    let convex_avg = 0.5 * (convex_walls[0] + convex_walls[1]);
    assert!(
        rel(convex_avg, convex_steiner) < 1e-6,
        "convex Steiner+GB: avg {convex_avg} vs {convex_steiner}"
    );

    // Normal-flip cross-symmetry between the 2 concave and 4 convex TightCorner offsets.
    let delta_concave_in = concave_walls[0] - vk_surrogate[0];
    let delta_concave_out = concave_walls[1] - vk_surrogate[1];
    let delta_convex_in = convex_walls[0] - vc_surrogate[0];
    let delta_convex_out = convex_walls[1] - vc_surrogate[1];
    assert!(
        (delta_concave_in - 0.5 * delta_convex_out).abs() < 1e-3,
        "TightCorner outward/inward deviation mismatch: {delta_concave_in} vs {}",
        0.5 * delta_convex_out
    );
    assert!(
        (delta_concave_out - 0.5 * delta_convex_in).abs() < 1e-3,
        "TightCorner inward/outward deviation mismatch: {delta_concave_out} vs {}",
        0.5 * delta_convex_in
    );
}

/// A 70 x 50 x 30 box with its four upright edges rounded curvature-continuous (G2, 11) and
/// shelled inward 1, 2 and 3, open at the top, is the wall each time (solidcore#3589: at 2 the
/// shell gave the inner offset block, 83057, with no error). The two sides of each round's
/// section were extended one after the other for the offset, and the second side's bound grew
/// from the first's, not from the round's own, so the offset's box was 1.4e10 wide and the
/// region test's ray, fired from past it, found no edge to aim at and left the offset solid
/// inside out.
///
/// The wall is closed form in the inward distance d below the rounds' least radius of
/// curvature: the faces but the top, area A, swept inward d, less half of d² per unit of mean
/// curvature on the rounds (each turns a quarter over the height 30: 30 pi in all), less the
/// d by d overlap along the bottom face's rim (its perimeter P, square edges), plus the d³ pi
/// that overlap counts twice where the rim follows the rounds (a quarter turn each):
/// `W = d A - 30 pi d² - P d² + pi d³`.
#[test]
fn a_box_with_curvature_continuous_upright_edges_shells_to_its_wall() {
    all_fixes();
    let make = || {
        let part = make_box([0.0; 3], [70.0, 50.0, 30.0]).unwrap();
        let uprights: Vec<usize> = [
            [70.0, 0.0, 15.0],
            [70.0, 50.0, 15.0],
            [0.0, 50.0, 15.0],
            [0.0, 0.0, 15.0],
        ]
        .iter()
        .map(|&p| edge_at(&part, p))
        .collect();
        blend(
            &part,
            Blend::Curvature,
            &uprights,
            &[11.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        part
    };
    let part = make();
    let (_, order) = part.to_record().unwrap();
    let top = part
        .face_at(&order, [35.0, 25.0, 30.0], 1e-6)
        .unwrap()
        .unwrap();
    let open_area = part.area(1e-12).unwrap() - part.face_area(&order, top, 1e-12).unwrap();
    let rim: f64 = (0..order.edges.len())
        .filter(|&e| part.edge_middle(&order, e).unwrap()[2].abs() < 1e-9)
        .map(|e| part.edge_length(&order, e, 1e-12).unwrap())
        .sum();
    for d in [1.0_f64, 2.0, 3.0] {
        let part = make();
        let (_, order) = part.to_record().unwrap();
        let top = part
            .face_at(&order, [35.0, 25.0, 30.0], 1e-6)
            .unwrap()
            .unwrap();
        solidcore_ops::shell(&part, &order, &[top], -d)
            .unwrap_or_else(|e| panic!("wall {d}: shell failed: {e}"));
        part.check_solid().unwrap();
        let report = part.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "wall {d}: {report}");
        let wall = part.volume(1e-10).unwrap();
        let expected = d * open_area - 30.0 * PI * d * d - rim * d * d + PI * d * d * d;
        assert!(
            rel(wall, expected) < 1e-7,
            "wall {d}: volume {wall}, the closed form {expected}"
        );
    }
}

/// #17346 (`TestFillet01` at `R = 4` and `R = 5`) and convex rounded box (`R = 5`): verifies
/// closed-form volumes to `1e-9` and G1 seam continuity across every edge bordering a
/// `TightCorner` face using `continuity_report`.
#[test]
fn tight_corner_testfillet01_r4_and_seam_continuity_report() {
    use solidcore_ops::continuity::{ContinuityTolerances, G1AllAlong};
    use solidcore_ops::{boolean::boolean, BooleanOp};
    use solidcore_record::brep::Surface;

    all_fixes();

    let check_seams = |label: &str, body: &Body, want_tc_faces: usize, want_vol: f64| {
        body.check_solid().unwrap();
        assert!(body.check(CheckLevel::All).unwrap().is_valid(), "{label}");
        let got_vol = body.volume(1e-10).unwrap();
        assert!(
            rel(got_vol, want_vol) < 1e-9,
            "{label}: got {got_vol:.12} want {want_vol:.12}"
        );
        let (record, order) = body.to_record().unwrap();
        let is_tc: Vec<bool> = record
            .faces
            .iter()
            .map(|f| matches!(f.surface, Surface::RationalSpline { .. }))
            .collect();
        assert_eq!(
            is_tc.iter().filter(|&&b| b).count(),
            want_tc_faces,
            "{label}: TightCorner rational spline count"
        );
        let seams: Vec<usize> = record
            .edges
            .iter()
            .enumerate()
            .filter_map(|(idx, e)| e.uses.iter().any(|u| is_tc[u.face as usize]).then_some(idx))
            .collect();
        assert_eq!(
            seams.len(),
            want_tc_faces * 3,
            "{label}: expected 3 non-degenerate boundary seams per TightCorner face"
        );
        let report = body
            .continuity_report(
                &order,
                &seams,
                9,
                ContinuityTolerances {
                    gap_mm: 1e-4,
                    angle_rad: 1e-6,
                    curvature_per_mm: 0.0,
                    curvature_change_per_mm2: 0.0,
                    curvature_change_rate_per_mm3: 0.0,
                },
            )
            .unwrap();
        assert!(
            report.unmeasured.is_empty(),
            "{label}: unmeasured {:?}",
            report.unmeasured
        );
        assert_eq!(report.seams.len(), seams.len());
        let mut full_station_seams = 0usize;
        for seam in &report.seams {
            assert!(
                matches!(seam.stations.len(), 8 | 9),
                "{label} edge {}: unexpected station count {} (at most the single pole endpoint at P may be skipped)",
                seam.edge,
                seam.stations.len()
            );
            if seam.stations.len() == 9 {
                full_station_seams += 1;
            }
            assert!(
                seam.order_at_stations.is_some_and(|o| o >= 1),
                "{label}: seam not G1: {seam:?}"
            );
            let max_gap = seam
                .stations
                .iter()
                .map(|s| s.gap_mm)
                .fold(0.0_f64, f64::max);
            let max_angle = seam
                .stations
                .iter()
                .map(|s| s.normal_angle_rad)
                .fold(0.0_f64, f64::max);
            assert!(
                matches!(
                    seam.g1_all_along,
                    G1AllAlong::Tangent | G1AllAlong::Undecided
                ),
                "{label} edge {}: unexpected g1_all_along: {seam:?}",
                seam.edge
            );
            assert!(
                max_gap <= 1e-6 && max_angle <= 1e-6,
                "{label} edge {}: gap={max_gap:.3e} angle={max_angle:.3e} g1={:?}",
                seam.edge,
                seam.g1_all_along
            );
        }
        assert!(
            full_station_seams >= want_tc_faces,
            "{label}: expected at least {want_tc_faces} full 9-station seams (v=0 cylinder seams), got {full_station_seams}"
        );
    };

    // 1. TestFillet01 at R = 4.0 and R = 5.0 over r = 2.0 vertical corners.
    for big_r in [4.0_f64, 5.0_f64] {
        let outer = make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]).unwrap();
        let cut = make_box([10.0, 0.0, 10.0], [20.0, 10.0, 10.0]).unwrap();
        let part = boolean(outer, cut, BooleanOp::Subtract).unwrap().unwrap();
        let v_edges = [
            edge_at(&part, [10.0, 10.0, 15.0]),
            edge_at(&part, [30.0, 10.0, 15.0]),
        ];
        blend(&part, Blend::Round, &v_edges, &[2.0], &[], Corners::Filled).unwrap();
        let d = 2.0 * (1.0 - 0.5_f64.sqrt());
        let floor_edges = [
            edge_at(&part, [10.0, 5.0, 10.0]),
            edge_at(&part, [20.0, 10.0, 10.0]),
            edge_at(&part, [30.0, 5.0, 10.0]),
            edge_at(&part, [10.0 + d, 10.0 - d, 10.0]),
            edge_at(&part, [30.0 - d, 10.0 - d, 10.0]),
        ];
        blend(
            &part,
            Blend::Round,
            &floor_edges,
            &[big_r],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let base_r2 = 14_000.0 + 2.0 * 10.0 * (1.0 - 0.25 * PI) * 4.0;
        let straight = (40.0 - 4.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r;
        let corners = 2.0 * (big_r / 3.0) * (big_r * big_r - (1.0 - 0.25 * PI) * 4.0);
        check_seams(
            &format!("TestFillet01 R={big_r}"),
            &part,
            2,
            base_r2 + straight + corners,
        );
    }

    // 2. Convex rounded box (40 x 20 x 20, r = 2 vertical, R = 5 top loop).
    {
        let part = make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]).unwrap();
        let v_edges = [
            edge_at(&part, [0.0, 0.0, 10.0]),
            edge_at(&part, [40.0, 0.0, 10.0]),
            edge_at(&part, [40.0, 20.0, 10.0]),
            edge_at(&part, [0.0, 20.0, 10.0]),
        ];
        blend(&part, Blend::Round, &v_edges, &[2.0], &[], Corners::Filled).unwrap();
        let d = 2.0 * (1.0 - 0.5_f64.sqrt());
        let top_edges = [
            edge_at(&part, [20.0, 0.0, 20.0]),
            edge_at(&part, [40.0, 10.0, 20.0]),
            edge_at(&part, [20.0, 20.0, 20.0]),
            edge_at(&part, [0.0, 10.0, 20.0]),
            edge_at(&part, [d, d, 20.0]),
            edge_at(&part, [40.0 - d, d, 20.0]),
            edge_at(&part, [40.0 - d, 20.0 - d, 20.0]),
            edge_at(&part, [d, 20.0 - d, 20.0]),
        ];
        blend(
            &part,
            Blend::Round,
            &top_edges,
            &[5.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let base_r2 = 16_000.0 - 4.0 * 20.0 * (1.0 - 0.25 * PI) * 4.0;
        let straight = (120.0 - 40.0) * (1.0 - 0.25 * PI) * 25.0;
        let corners = 4.0 * (5.0 / 3.0) * (25.0 - (1.0 - 0.25 * PI) * 4.0);
        check_seams("convex box R=5", &part, 4, base_r2 - straight - corners);
    }
}

/// #24997: a round of a block's top front edge that a boss on the top face stands too near is
/// refused, naming the face it runs off and the point where its rail meets the boss, not only
/// the edge's middle (which, on a closed rim, can be the far side of the part). The block is
/// 40 x 20 x 10, the boss a cylinder R2, 3 tall, about (8, 2.7) on the top, so its base circle
/// comes within 2.7 - 2 = 0.7 of the front face at (8, 0.7, 10). An R1 round's rail on the
/// top runs 1 in from the edge, so it meets the boss: a ball touching the front face and the
/// top at the circle's nearest point has radius 0.7, the largest that fits (open, so less the
/// fit margin), and that point limits it. The round's own middle is (20, 0, 10). At the size
/// named the round builds, removing (1 - pi/4) r^2 along the 40-long edge.
#[test]
fn a_round_running_into_a_boss_names_where_it_meets_the_boss() {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    all_fixes();
    let block = make_box([0.0; 3], [40.0, 20.0, 10.0]).unwrap();
    let boss = make_cylinder([8.0, 2.7, 10.0], 2.0, 3.0).unwrap();
    let body = boolean(block, boss, BooleanOp::Union).unwrap().unwrap();
    let edge = edge_at(&body, [20.0, 0.0, 10.0]);
    let before = 8_000.0 + PI * 4.0 * 3.0;
    let refused = blend(&body, Blend::Round, &[edge], &[1.0], &[], Corners::Filled);
    let Err(Error::TooLarge {
        size,
        kind: FitKind::Radius,
        at: Some(at),
        face: Some(face),
        ..
    }) = refused
    else {
        panic!("{refused:?}");
    };
    assert!(size > 0.68 && size < 0.7, "{size}");
    assert!(
        (at[0] - 20.0).abs() < 1e-6 && at[1].abs() < 1e-6 && (at[2] - 10.0).abs() < 1e-6,
        "{at:?}"
    );
    // the boss circle's point nearest the front face, within the search's resolution
    assert!(
        (face[0] - 8.0).abs() < 1e-3
            && (face[1] - 0.7).abs() < 1e-6
            && (face[2] - 10.0).abs() < 1e-9,
        "{face:?}"
    );
    assert!(rel(volume(&body), before) < 1e-7);
    let made = blend(&body, Blend::Round, &[edge], &[size], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, [false]);
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    assert!(
        rel(
            volume(&body),
            before - 40.0 * (1.0 - PI / 4.0) * size * size
        ) < 1e-7
    );
}

// core#3429: a chamfer on a corner of an open square tube that shares its sheet body with a
// separate circular tube, whose closed rims the chamfer does not touch.

const TUBE_Z: [f64; 3] = [0.0, 0.0, 1.0];

fn tube_line(a: [f64; 2], b: [f64; 2]) -> Curve {
    Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    }
}

fn tube_arc(center: [f64; 2], radius: f64, start: f64, end: f64) -> Curve {
    Curve::Arc {
        center: [center[0], center[1], 0.0],
        axis: TUBE_Z,
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    }
}

/// A tab inside a tube. Round the tab's end into the bore first, then round the
/// right-hand side into the bore up to that first round.
#[test]
fn small_tab_side_round_ends_on_its_earlier_round() {
    use solidcore::blend::fillet_section::station::as_b_spline;
    use solidcore::surface::implicit::{lies_on, Implicit};
    use solidcore::topology::face::p2 as face;
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    use std::f64::consts::TAU;

    all_fixes();
    let bore: f64 = 29.0;
    let half_width: f64 = 2.5;
    let end_round = 3.0;
    let radius = 1.0;
    let tube = extrude(
        &[
            tube_arc([0.0; 2], bore + 2.0, 0.0, TAU),
            Curve::Arc {
                center: [0.0; 3],
                axis: [0.0, 0.0, -1.0],
                reference: [1.0, 0.0, 0.0],
                radius: bore,
                start: -TAU,
                end: 0.0,
            },
        ],
        TUBE_Z,
        35.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let tab_outline = [
        [-half_width, -bore],
        [half_width, -bore],
        [half_width, -24.0],
        [-half_width, -24.0],
    ];
    let tab_profile = (0..4)
        .map(|i| tube_line(tab_outline[i], tab_outline[(i + 1) % 4]))
        .collect::<Vec<_>>();
    let tab = extrude(
        &tab_profile,
        TUBE_Z,
        10.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let body = boolean(tube, tab, BooleanOp::Union).unwrap().unwrap();
    let end = edge_at(&body, [0.0, -bore, 10.0]);
    let options = BlendOptions {
        turn: Turn::MitreFirst,
        ..BlendOptions::default()
    };
    let round = |edge, size| {
        solidcore_ops::session::certifying(false, || {
            blend_with(
                &body,
                Blend::Round,
                &[edge],
                &[size],
                &[],
                Corners::Filled,
                options,
            )
        })
    };
    round(end, end_round).unwrap();
    let before = volume(&body);
    let topology = || {
        let record = body.to_record().unwrap().0;
        [
            record.vertices.len(),
            record.edges.len(),
            record.faces.len(),
            record.shells.len(),
        ]
    };
    assert_eq!(topology(), [14, 21, 9, 1]);
    let end_height = 10.0 + end_round;
    // The quarter-circle section touches the bore at end_height and the top
    // of the tab at 10 mm. Revolving it gives the earlier round's torus.
    let prior_torus = Implicit::Torus {
        centre: Vec3::new(0.0, 0.0, end_height),
        axis: Vec3::Z,
        major: bore - end_round,
        minor: end_round,
    };
    let on_torus = |k: &Kernel, brep: &solidcore::topology::Brep, f| {
        let surface = face::surface(brep, f).unwrap().unwrap();
        let net = as_b_spline(k, surface).unwrap().unwrap();
        lies_on(&net, &prior_torus).unwrap()
    };
    let end_seam = [0.0, -bore, end_height];
    let (k, unfilleted_side) = kernel_copy(&body);
    let seam = unfilleted_side.edge_list()[edge_at(&body, end_seam)];
    assert!(edge::faces(&unfilleted_side, seam, None)
        .unwrap()
        .into_iter()
        .any(|face| on_torus(&k, &unfilleted_side, face)));

    let side = edge_at(
        &body,
        [
            half_width,
            -(bore * bore - half_width * half_width).sqrt(),
            5.0,
        ],
    );
    let made = round(side, radius).unwrap_or_else(|error| panic!("r {radius}: {error:?}"));
    assert_eq!(made.dropped, [false]);
    assert_eq!(body.solid_count().unwrap(), 1);
    // The bottom corner becomes two rail ends. At the top the old seam vertex
    // stays and two rail ends are added. The new rails, end ribs and seam
    // continuation replace the original straight edge and add one face.
    assert_eq!(topology(), [17, 25, 10, 1]);
    let check = body.check(CheckLevel::All).unwrap();
    assert!(check.is_valid(), "r {radius}: {check}");

    // The added section between the bore and the R1 arc has area
    // integral(sqrt(29^2-x^2) - c - sqrt(1-(x-3.5)^2)) over x=2.5..3.625,
    // where c=sqrt(28^2-3.5^2). It spans at least 10 and at most 13 mm up the tab.
    let added = volume(&body) - before;
    let area = 0.277_481_721_81;
    assert!((10.0 * area..=13.0 * area).contains(&added), "{added}");

    let (k, brep) = kernel_copy(&body);
    let cylinder_at = |f, expected| {
        let surface = face::surface(&brep, f).unwrap().unwrap();
        matches!(surface.kind(), SurfaceKind::Cone(cone)
            if cone.is_cylinder() && cone.radius(0.0) == expected)
    };
    let sides: Vec<_> = brep
        .face_list()
        .iter()
        .copied()
        .filter(|&f| cylinder_at(f, radius))
        .collect();
    assert_eq!(sides.len(), 1, "one cylindrical R1 round");

    // The seam at x=0 still bounds the earlier round and the bore.
    let seam = edge_at(&body, end_seam);
    let seam_faces = edge::faces(&brep, brep.edge_list()[seam], None).unwrap();
    assert_eq!(seam_faces.len(), 2);
    assert_eq!(
        seam_faces.iter().filter(|&&f| cylinder_at(f, bore)).count(),
        1
    );
    let end = seam_faces
        .into_iter()
        .find(|&f| !cylinder_at(f, bore))
        .unwrap();
    assert!(
        brep.edge_list().iter().any(|&e| {
            let neighbors = edge::faces(&brep, e, None).unwrap();
            neighbors.contains(&sides[0]) && neighbors.contains(&end)
        }),
        "the side round ends directly on the earlier round"
    );
    assert!(
        on_torus(&k, &brep, end),
        "the whole extended end face lies on the earlier round's torus"
    );
}

/// A 5 mm wide tab sits inside a 29 mm radius bore. The tab's 10.2 mm end
/// round consumes its top face and meets the bore along a curved tangent seam.
/// The R1 round on the tab's side must meet that seam past the old corner.
#[test]
fn tab_side_round_reaches_the_curved_seam_of_an_earlier_round() {
    use solidcore::topology::face::p2 as face;

    // The continuation does not depend on the rail-trace switch.
    solidcore_ops::session::set_thread_fixes(
        solidcore::kernel::UpstreamFixes::NAMES
            .iter()
            .copied()
            .filter(|&name| name != "fillet_trace_reaches_rails"),
    )
    .unwrap();
    // SolidCraft construction from a thin extruded circle and a joined rectangle,
    // saved immediately after rounding their concave end edge by 10.2 mm.
    let body = Body::from_smb(
        include_bytes!("data/tab_with_a_curved_bore_seam.smb").to_vec(),
        false,
    )
    .unwrap();
    let topology = || {
        let record = body.to_record().unwrap().0;
        [
            record.vertices.len(),
            record.edges.len(),
            record.faces.len(),
            record.shells.len(),
        ]
    };
    assert_eq!(topology(), [12, 18, 8, 1]);
    let before = volume(&body);
    let bore: f64 = 29.0;
    let half_width: f64 = 2.5;
    let side = edge_at(
        &body,
        [
            half_width,
            5.0,
            (bore * bore - half_width * half_width).sqrt(),
        ],
    );
    // "Certify geometry" is off for new designs (the app's default).
    let result = solidcore_ops::session::certifying(false, || {
        blend_with(
            &body,
            Blend::Round,
            &[side],
            &[1.0],
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::MitreFirst,
                ..BlendOptions::default()
            },
        )
    })
    .unwrap();
    assert_eq!(result.dropped, [false]);
    assert_eq!(body.solid_count().unwrap(), 1);
    // Each end vertex is replaced by two rail vertices. Two rails and two
    // ribs replace the original side edge and bound one new face.
    assert_eq!(topology(), [14, 21, 9, 1]);
    let check = body.check(CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
    // The added area per full section is the integral of the bore arc less
    // the R1 arc over x in [2.5, 3.625]. The first 10 mm of the tab have the
    // full section, and the rib closes before 10 + 10.2 mm along the bore.
    let area = 0.277_481_721_81;
    let added = volume(&body) - before;
    assert!((10.0 * area..=20.2 * area).contains(&added), "{added}");

    let (_, brep) = kernel_copy(&body);
    let round_faces: Vec<_> = brep
        .face_list()
        .iter()
        .copied()
        .filter(|&f| {
            let surface = face::surface(&brep, f).unwrap().unwrap();
            matches!(surface.kind(), SurfaceKind::Cone(cone)
                if cone.is_cylinder() && cone.radius(0.0) == 1.0)
        })
        .collect();
    let [round_face] = round_faces.as_slice() else {
        panic!("expected one cylindrical R1 round along the side: {round_faces:?}");
    };
    // The R1 rail meets the bore where the round's axis, at 1 mm from the side
    // and 28 mm from the bore's axis, projects onto the bore: past the old seam's
    // end at x = 2.5.
    let rim_contact = (half_width + 1.0) * bore / (bore - 1.0);
    assert!(
        brep.edge_list().iter().any(|&e| {
            let neighbors = edge::faces(&brep, e, None).unwrap();
            neighbors.contains(round_face)
                && neighbors.iter().any(|&f| {
                    matches!(
                        face::surface(&brep, f).unwrap().unwrap().kind(),
                        SurfaceKind::BSpline(_)
                    )
                })
                && {
                    let (a, z) = edge::start_end_vertices(&brep, e).unwrap();
                    let tol = edge::tolerance(&brep, e).unwrap();
                    [a, z].into_iter().flatten().any(|vertex| {
                        let point = brep.vertex(vertex).unwrap().point;
                        (point.x - rim_contact).abs() <= tol
                            && ((point.x * point.x + point.z * point.z).sqrt() - bore).abs() <= tol
                    })
                }
        }),
        "the new round must end on the earlier spline round"
    );
}

fn tube_walls(profile: &[Curve]) -> Body {
    extrude(profile, TUBE_Z, 10.0, 0.0, DraftCorner::default(), false).unwrap()
}

fn tube_sheet(with_circle: bool) -> Body {
    let p = [[0.0, 0.0], [80.0, 0.0], [80.0, 80.0], [0.0, 80.0]];
    let square: Vec<Curve> = (0..4).map(|i| tube_line(p[i], p[(i + 1) % 4])).collect();
    let b = tube_walls(&square);
    if !with_circle {
        return b;
    }
    let tube = tube_walls(&[tube_arc([35.0, 35.0], 15.0, 0.0, std::f64::consts::TAU)]);
    solidcore_ops::stitch::sew(&[&b, &tube], 1e-6).unwrap().body
}

fn tube_faces(b: &Body) -> usize {
    kernel_copy(b).1.face_list().len()
}

fn tube_level2_clean(b: &Body) {
    use solidcore::topology::brep::validation::{check_brep, CheckLevel as Level};
    let (mut k, mut brep): (Kernel, _) = kernel_copy(b);
    let check = check_brep(&mut k, &mut brep, Level::Level2).unwrap();
    assert!(check.lines().is_empty(), "{:?}", check.lines());
}

fn tube_chamfered(b: &Body, before: usize, area: f64, d: f64, how: &str) {
    assert_eq!(tube_faces(b), before + 1, "{how} {d}");
    tube_level2_clean(b);
    let (_, order) = b.to_record().unwrap();
    let bevel = b
        .planar_face_areas(&order)
        .unwrap()
        .into_iter()
        .find(|(n, _)| n[0].abs() > 0.5 && n[1].abs() > 0.5)
        .unwrap_or_else(|| panic!("{how} {d}: no bevel"))
        .1;
    assert!(
        rel(bevel, d * std::f64::consts::SQRT_2 * 10.0) < 1e-6,
        "{how} {d}: {bevel}"
    );
    let want = area - 2.0 * d * 10.0 + d * std::f64::consts::SQRT_2 * 10.0;
    assert!(rel(b.area(1e-8).unwrap(), want) < 1e-6, "{how} {d}");
}

#[test]
fn a_corner_of_a_two_shell_sheet_chamfers_beside_a_closed_rim() {
    let input = tube_sheet(true);
    let before = tube_faces(&input);
    let area = input.area(1e-8).unwrap();
    for d in [2.0, 5.0, 9.0, 20.0] {
        let b = tube_sheet(true);
        let e = edge_at(&b, [0.0, 0.0, 5.0]);
        blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled)
            .unwrap_or_else(|error| panic!("equal {d}: {error}"));
        tube_chamfered(&b, before, area, d, "equal");

        let b = tube_sheet(true);
        let e = edge_at(&b, [0.0, 0.0, 5.0]);
        chamfer_sides_facing(&b, &[e], d, ChamferSecond::Distance(d), [1.0, 0.0, 0.0])
            .unwrap_or_else(|error| panic!("two distances {d}: {error}"));
        tube_chamfered(&b, before, area, d, "two distances");
    }
    let b = tube_sheet(true);
    let e = edge_at(&b, [0.0, 0.0, 5.0]);
    blend(&b, Blend::Round, &[e], &[5.0], &[], Corners::Filled).unwrap();
    assert_eq!(tube_faces(&b), before + 1);
    tube_level2_clean(&b);
    let want = area - 2.0 * 5.0 * 10.0 + std::f64::consts::FRAC_PI_2 * 5.0 * 10.0;
    assert!(rel(b.area(1e-8).unwrap(), want) < 1e-6, "round 5");
}

#[test]
fn an_oversize_chamfer_on_the_two_shell_sheet_refuses_with_a_size() {
    let b = tube_sheet(true);
    let e = edge_at(&b, [0.0, 0.0, 5.0]);
    let error = blend(&b, Blend::Chamfer, &[e], &[85.0], &[], Corners::Filled)
        .unwrap_err()
        .to_string();
    assert!(error.contains("too large"), "{error}");
}

#[test]
fn the_square_tube_alone_still_chamfers() {
    let input = tube_sheet(false);
    let before = tube_faces(&input);
    let area = input.area(1e-8).unwrap();
    for d in [2.0, 5.0, 9.0, 20.0] {
        let b = tube_sheet(false);
        let e = edge_at(&b, [0.0, 0.0, 5.0]);
        blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled).unwrap();
        tube_chamfered(&b, before, area, d, "square");
    }
}

#[test]
fn a_one_shell_sheet_with_an_arc_rim_chamfers() {
    let chain = [
        tube_line([0.0, 80.0], [0.0, 0.0]),
        tube_line([0.0, 0.0], [80.0, 0.0]),
        tube_arc(
            [80.0, 40.0],
            40.0,
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        ),
    ];
    let input = tube_walls(&chain);
    let before = tube_faces(&input);
    let area = input.area(1e-8).unwrap();
    for d in [2.0, 5.0, 9.0, 20.0] {
        let b = tube_walls(&chain);
        let e = edge_at(&b, [0.0, 0.0, 5.0]);
        blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled)
            .unwrap_or_else(|error| panic!("arc rim {d}: {error}"));
        tube_chamfered(&b, before, area, d, "arc rim");
    }
}

/// A circle of radius `r` about `(cx, 0, z)` in the plane z = `z`, starting at `(cx + r, 0, z)`,
/// as a rational quadratic B-spline.
fn circle_at(cx: f64, r: f64, z: f64) -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let p = |x: f64, y: f64, wt: f64| [cx + x * r, y * r, z, wt];
    Curve::Nurbs {
        degree: 2,
        points: vec![
            p(1.0, 0.0, 1.0),
            p(1.0, 1.0, w),
            p(0.0, 1.0, 1.0),
            p(-1.0, 1.0, w),
            p(-1.0, 0.0, 1.0),
            p(-1.0, -1.0, w),
            p(0.0, -1.0, 1.0),
            p(1.0, -1.0, w),
            p(1.0, 0.0, 1.0),
        ],
        knots: vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ],
    }
}

/// #22694, #12047: a round of a loft's rim that fades to nothing where the loft touches the post
/// on it. The loft between the r25 circle about (25, 0) at z = 0 and the r15 circle about (15, 0)
/// at z = 30 is an oblique cone (apex (0, 0, 75)); both circles pass through the origin, so its
/// generator there is the vertical line x = y = 0, which also lies on the r15 cylinder extruded
/// 20 from its top. Along that line the cone and the cylinder share their tangent plane, so the
/// rim, where they meet, is sharp everywhere but at (0, 0, 30), where its angle falls to zero
/// (about linearly along the rim) and an R1 round's width with it. The joined body is Cavalieri's
/// oblique frustum, 10 (625 + 375 + 225) pi = 12250 pi, plus the cylinder, 4500 pi.
///
/// The round fades to nothing at (0, 0, 30): its width there is zero and its ball's system singular.
/// That construction (a zero-width section, the round split there) is not built yet, so the round is
/// refused naming the point where the faces touch. On main it was refused as if the rim were smooth
/// ("the edge is smooth or has no sector to fillet"), which it is not: the faces meet at an angle
/// everywhere but there.
#[test]
fn a_round_of_a_loft_rim_fades_where_the_loft_touches_the_post() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    all_fixes();
    let cone = solidcore_ops::sweep::loft(
        &[
            vec![circle_at(25.0, 25.0, 0.0)],
            vec![circle_at(15.0, 15.0, 30.0)],
        ],
        1,
        true,
    )
    .unwrap();
    let post = extrude(
        &[circle_at(15.0, 15.0, 30.0)],
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let b = boolean(cone, post, BooleanOp::Union).unwrap().unwrap();
    let before = volume(&b);
    assert!((before - 16_750.0 * PI).abs() < 1e-6 * before, "{before}");
    let rim = edge_at(&b, [15.0, 15.0, 30.0]);
    let refused = blend(&b, Blend::Round, &[rim], &[1.0], &[], Corners::Filled).unwrap_err();
    let text = format!("{refused:?}");
    assert!(
        text.contains("Unsupported")
            && text
                .contains("the round fades to nothing at (0, 0, 30), where the edge's faces touch"),
        "{text}"
    );
    // refused, the body is as it was
    assert!((volume(&b) - before).abs() < 1e-9 * before);
}

/// #23833's plate: an 80 x 50 x 8 plate with a 30 x 8 pocket 5 deep along x, and a round
/// boss of radius 6 standing on the pocket's end wall at x = `wall` (+-15), its axis upright
/// through (wall, 0), half inside the pocket, from z = 2 to 8. The boss's cylinder is turned
/// `seam` degrees about its axis first, which moves its seam and changes no geometry
/// (solidcraft-cli starts every cylinder's circle at 0.6131 rad, 35.13 degrees). Returns the
/// plate and the edges of the pocket's floor loop at z = 3: the far end wall's, the two side
/// walls', and the boss's (one edge, or two where the seam crosses the floor inside the
/// pocket).
fn pocket_with_boss(wall: f64, seam: f64) -> (Body, Vec<usize>) {
    pocket_with_bosses(&[(wall, seam, 8.0)])
}

/// [`pocket_with_boss`]'s plate with a boss `(wall, seam, top)` on each of `bosses`' end walls,
/// from z = 2 to `top` (above the plate's top at 8, its side face runs round the whole boss).
/// Returns the plate and the edges of the pocket's floor loop at z = 3: the far end wall's
/// where there is one boss, the two side walls', and each boss's.
fn pocket_with_bosses(bosses: &[(f64, f64, f64)]) -> (Body, Vec<usize>) {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    let plate = make_box([-40.0, -25.0, 0.0], [80.0, 50.0, 8.0]).unwrap();
    let pocket = make_box([-15.0, -4.0, 3.0], [30.0, 8.0, 8.0]).unwrap();
    let mut b = boolean(plate, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for &(wall, seam, top) in bosses {
        let boss = make_cylinder([0.0, 0.0, 2.0], 6.0, top - 2.0).unwrap();
        let mut turn = turn_about(2, seam);
        turn[3][0] = wall;
        boss.transform(&turn).unwrap();
        b = boolean(b, boss, BooleanOp::Union).unwrap().unwrap();
    }
    let mut picks = Vec::new();
    if let [(wall, _, _)] = bosses {
        picks.push(nearest_edge(&b, [-wall, 0.0, 3.0]));
    }
    picks.push(nearest_edge(&b, [0.0, 4.0, 3.0]));
    picks.push(nearest_edge(&b, [0.0, -4.0, 3.0]));
    // each boss's floor edge runs between the pocket's corners on it, at asin(4 / 6) = 41.81
    // degrees either side of the pocket's axis; a point on it at each degree from there
    let corner = det::asin(4.0 / 6.0).to_degrees();
    for &(wall, _, _) in bosses {
        let toward = -wall.signum();
        let mut a = -corner + 0.5;
        while a < corner {
            let (s, c) = det::sin_cos(a.to_radians());
            let e = nearest_edge(&b, [wall + toward * 6.0 * c, 6.0 * s, 3.0]);
            if !picks.contains(&e) {
                picks.push(e);
            }
            a += 1.0;
        }
    }
    (b, picks)
}

/// A bound on the area of [`pocket_with_boss`]'s plate, rounded or chamfered along its floor:
/// the plate's box, 2 (80 50 + 80 8 + 50 8) = 10080; the pocket's walls, 2 (30 5) + 2 (8 5) =
/// 380 (its floor takes the top's place); the boss's side above the plate's bottom, at most
/// 2 pi 6 6 = 226.2. A round or a chamfer takes off more area than it adds (an arc of r pi / 2,
/// or a chord of at most the two sizes' sum, for two strips of the sizes).
const POCKET_WITH_BOSS_AREA: f64 = 10687.0;

/// #23833: the floor of a pocket with a round boss on its end wall, rounded r 1.5. With the
/// boss's seam inside the pocket at 35.13 degrees (where solidcraft-cli puts it), 6.68 degrees
/// short of the pocket's corner on the boss, the seam splits the boss's side face, its floor
/// edge and its top edge in two, and the floor edge's piece between the seam and the corner is
/// 6 (6.68 degrees) = 0.70 mm long, shorter than the round, and the round was refused (too
/// large, its bands overlapping). The seam is only the cylinder's parameterisation, so the round turns it
/// about the boss's axis into the middle of the gap the side face leaves (in the wall), and the
/// two faces and the pieces of each edge are one again: it rounds the body as with the seam in
/// the wall. With the seam in the middle of the boss's exposed arc (0) both pieces are 41.81
/// degrees, 4.38 mm, longer than the round, and stay. Each case, the seam in the wall (180) and
/// the mirror image (the boss on the other end wall, the seam in the wall) builds a valid solid
/// and adds the same volume: each body's faces lie within the body's tolerance (1e-5) of the
/// same exact surfaces, so each volume is within that tolerance times the body's area of the
/// exact one, and each difference of two added volumes, made of four volumes, within four times
/// that. [`POCKET_WITH_BOSS_AREA`] bounds the area.
///
/// The counts: the plate and its pocket have 11 faces; the boss covers the pocket's near end
/// wall (radius 6 against its half-width 4), so its side face takes that wall's place, and a
/// seam inside the pocket splits that face, its floor edge and its top edge in two (12 faces,
/// 27 edges, 18 vertices; 11, 24, 16 with the seam in the wall, or once the round has joined
/// them). Each of the m edges of the loop the round sees becomes a round, bounded by its two
/// rails and by a section edge at each end shared with the next round, and each of the loop's
/// m vertices splits into the floor rails' meeting and the wall rails' meeting: m faces,
/// 3m - m edges and m vertices more. The rounds between two planes are cylinders; the one
/// along the boss is the section's arc turned about the boss's axis, a surface of revolution
/// (the solver's round along a circular edge, `calc_torus_fillet_geom`).
#[test]
fn a_pocket_floor_round_past_a_boss_s_seam_builds_like_its_mirror_image() {
    all_fixes();
    let r = 1.5;
    let bound = 4.0 * 1e-5 * POCKET_WITH_BOSS_AREA;
    let mut added = Vec::new();
    // (the boss's wall, its seam, the floor loop's edges, the rounds)
    for (wall, seam, n, m) in [
        (-15.0, 35.13, 5, 4),
        (-15.0, 0.0, 5, 5),
        (-15.0, 180.0, 4, 4),
        (15.0, 35.13, 4, 4),
    ] {
        let case = format!("the boss on x = {wall}, its seam at {seam} degrees");
        let (b, picks) = pocket_with_boss(wall, seam);
        assert_eq!(picks.len(), n, "{case}: the floor loop's edges");
        let split = n - 4;
        assert_eq!(
            b.counts().unwrap(),
            [11 + split, 24 + 3 * split, 16 + 2 * split],
            "{case}: before"
        );
        let before = b.volume(1e-10).unwrap();
        let made = blend(&b, Blend::Round, &picks, &vec![r; n], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: the floor does not round: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "{case}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        let split = m - 4;
        assert_eq!(
            b.counts().unwrap(),
            [11 + split + m, 24 + 3 * split + 2 * m, 16 + 2 * split + m],
            "{case}: after"
        );
        let (_, brep) = kernel_copy(&b);
        let mut kinds: Vec<&str> = made
            .made
            .iter()
            .map(|&f| {
                surface_kind_name(
                    brep.face(brep.face_list()[f])
                        .unwrap()
                        .surface
                        .as_ref()
                        .unwrap(),
                )
            })
            .collect();
        kinds.sort_unstable();
        let mut want = vec!["cone"; 3];
        want.extend(vec!["surface-of-revolution"; m - 3]);
        want.sort_unstable();
        assert_eq!(kinds, want, "{case}: the rounds' surfaces");
        added.push(b.volume(1e-10).unwrap() - before);
    }
    for (i, a) in added.iter().enumerate() {
        assert!(
            (a - added[0]).abs() <= bound,
            "case {i} added {a}, the first case {}",
            added[0]
        );
    }
}

/// #30374: [`pocket_with_boss`]'s floor rounded r 0.4, 0.5 and 0.55, below the 0.70 mm piece
/// that the boss's seam at 35.13 degrees cuts off its floor edge. The piece is longer than
/// the round, but it lies in the corner the round makes with the side wall's: the ball
/// touching the floor, the boss and the side wall at y = 4 has its centre at 6 + r from the
/// boss's axis and 4 - r from the wall, so it touches the boss at
/// atan2(4 - r, sqrt((6 + r)^2 - (4 - r)^2)) = 34.23, 32.58 and 31.78 degrees from the
/// pocket's axis, short of the seam, and the corner's round runs on past the seam into the
/// piece that the piece's own round does not reach. It was refused (too large, with no place
/// or size; at 0.55 a size of 0.5046 that 0.5 did not build either). Where the floor edges
/// meet at the corner at 48.19 degrees (the boss's tangent there, 41.81 degrees from the
/// pocket's axis, against the wall), the ball against both walls reaches cot(24.09 degrees)
/// = 2.236 r along each, past the piece (0.6996) from r 0.313. The round now joins the boss's
/// two faces as #23833's test does, and each radius rounds the body as its mirror image does,
/// with the same counts and the same added volume within the bound of that test (four times the
/// body's tolerance times [`POCKET_WITH_BOSS_AREA`]).
#[test]
fn a_pocket_floor_round_whose_corner_runs_past_a_boss_s_seam_builds_like_its_mirror_image() {
    all_fixes();
    let bound = 4.0 * 1e-5 * POCKET_WITH_BOSS_AREA;
    for r in [0.4, 0.5, 0.55] {
        let mut added = Vec::new();
        // (the boss's wall, the floor loop's edges)
        for (wall, n) in [(-15.0, 5), (15.0, 4)] {
            let case = format!("r {r}, the boss on x = {wall}, its seam at 35.13 degrees");
            let (b, picks) = pocket_with_boss(wall, 35.13);
            assert_eq!(picks.len(), n, "{case}: the floor loop's edges");
            let before = b.volume(1e-10).unwrap();
            blend(&b, Blend::Round, &picks, &vec![r; n], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{case}: the floor does not round: {e:?}"));
            assert!(b.is_manifold_solid().unwrap(), "{case}");
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            // 4 rounds, as with the seam in the wall (#23833's test)
            assert_eq!(b.counts().unwrap(), [15, 32, 20], "{case}: after");
            added.push(b.volume(1e-10).unwrap() - before);
        }
        assert!(
            (added[0] - added[1]).abs() <= bound,
            "r {r}: the seam side added {}, the mirror image {}",
            added[0],
            added[1]
        );
    }
}

/// #23833's plate with its floor loop chamfered 1 along the walls and 0.5 along the floor
/// (`chamfer_sides`, the first distance along each edge's wall, the face whose outward normal
/// points least up; for the boss's two pieces, the two faces its seam splits). With the seam at
/// 35.13 degrees the piece between it and the pocket's corner, 0.70 mm, is shorter than the
/// chamfer reaches (its larger distance, 1): the two faces are joined, and a piece whose wall
/// the join took out runs along the joined face, so the chamfer is the one with the seam in the
/// wall. Both build a valid solid with the same counts and add the same volume (within the
/// bound of the round's test above).
#[test]
fn a_pocket_floor_chamfer_past_a_boss_s_seam_builds_like_the_seam_in_the_wall() {
    all_fixes();
    let bound = 4.0 * 1e-5 * POCKET_WITH_BOSS_AREA;
    let mut seen = Vec::new();
    for seam in [35.13, 180.0] {
        let case = format!("the boss's seam at {seam} degrees");
        let (b, picks) = pocket_with_boss(-15.0, seam);
        let along: Vec<usize> = picks
            .iter()
            .map(|&e| {
                let faces = edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
                if faces[0].1 < faces[1].1 {
                    faces[0].0
                } else {
                    faces[1].0
                }
            })
            .collect();
        let before = b.volume(1e-10).unwrap();
        chamfer_sides(&b, &picks, &along, 1.0, ChamferSecond::Distance(0.5))
            .unwrap_or_else(|e| panic!("{case}: the floor does not chamfer: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "{case}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        seen.push((b.counts().unwrap(), b.volume(1e-10).unwrap() - before));
    }
    assert_eq!(seen[0].0, seen[1].0, "the counts");
    assert!(
        (seen[0].1 - seen[1].1).abs() <= bound,
        "added {} and {}",
        seen[0].1,
        seen[1].1
    );
}

/// #23833's plate with its floor loop chamfered 1 on both sides by `blend` (an equal chamfer):
/// with the seam at 35.13 degrees the 0.70 mm piece between it and the pocket's corner is
/// shorter than the chamfer reaches, and the seam split is joined and turned off the chain
/// before the chamfer, as for the round and the unequal chamfer (solidcore#3474 gave the equal
/// chamfer the seam pass). Both build a valid solid with the same counts and add the same
/// volume (within the bound of the round's test above).
#[test]
fn a_pocket_floor_equal_chamfer_past_a_boss_s_seam_builds_like_the_seam_in_the_wall() {
    all_fixes();
    let bound = 4.0 * 1e-5 * POCKET_WITH_BOSS_AREA;
    let mut seen = Vec::new();
    for seam in [35.13, 180.0] {
        let case = format!("the boss's seam at {seam} degrees");
        let (b, picks) = pocket_with_boss(-15.0, seam);
        let before = b.volume(1e-10).unwrap();
        blend(&b, Blend::Chamfer, &picks, &[1.0], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: the floor does not chamfer: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "{case}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        seen.push((b.counts().unwrap(), b.volume(1e-10).unwrap() - before));
    }
    assert_eq!(seen[0].0, seen[1].0, "the counts");
    assert!(
        (seen[0].1 - seen[1].1).abs() <= bound,
        "added {} and {}",
        seen[0].1,
        seen[1].1
    );
}

/// #23833's plate chamfered as in the test above, 1 along the walls and 0.5 along the floor,
/// but with one of the boss's two pieces chamfered the other way round, 1 along the floor: the
/// two pieces of the one floor edge ask for different setbacks on each face. Joined, they would
/// be one edge, which takes one face; so they stay apart, as pieces asked at different sizes
/// do, and the 0.70 mm piece, shorter than the chamfer reaches, is refused as the round of
/// 1.5 was before the seam was moved: the body is left as it was.
#[test]
fn a_pocket_floor_chamfer_with_the_seam_s_pieces_turned_apart_keeps_them_apart() {
    all_fixes();
    let (b, picks) = pocket_with_boss(-15.0, 35.13);
    let mut along: Vec<usize> = picks
        .iter()
        .map(|&e| {
            let faces = edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
            if faces[0].1 < faces[1].1 {
                faces[0].0
            } else {
                faces[1].0
            }
        })
        .collect();
    // picks 3 and 4 are the boss's two pieces: the first along the floor instead
    assert_eq!(picks.len(), 5, "the floor loop's edges");
    let faces = edge_faces_along(&b, picks[3], [0.0, 0.0, 1.0]).unwrap();
    along[3] = if faces[0].0 == along[3] {
        faces[1].0
    } else {
        faces[0].0
    };
    let before = (b.counts().unwrap(), b.volume(1e-10).unwrap());
    let made = chamfer_sides(&b, &picks, &along, 1.0, ChamferSecond::Distance(0.5));
    assert!(made.is_err(), "the pieces were joined: {made:?}");
    assert_eq!(
        (b.counts().unwrap(), b.volume(1e-10).unwrap()),
        before,
        "the body"
    );
}

/// A bound on the area of [`pocket_with_bosses`]' plate with a boss of top 8 on one end wall
/// and one of top 10 on the other, rounded along its floor: the plate, its pocket and the first
/// boss, 10686.2 as in [`POCKET_WITH_BOSS_AREA`]; the second boss's side, at most 2 pi 6 8 =
/// 301.6, and its top above the plate, pi 6 6 = 113.1; 11100.9 in all.
const POCKET_WITH_BOSSES_AREA: f64 = 11101.0;

/// #23833's plate with a boss on each end wall of the pocket, one to the plate's top (8) whose
/// seam inside the pocket at 35.13 degrees splits its side face in two, one standing 2 above the
/// plate (to 10) whose side face runs round it, so that its seam at 144.87 degrees (the mirror
/// image of 35.13 about the pocket's middle) is an edge with the face on both sides. Each seam
/// leaves a 0.70 mm piece of the floor edge along its boss, shorter than the round of 1.5.
/// Rounded in one go, the split's two faces are joined and the other face's seam turned off
/// the chain, and the round builds as with both seams in the walls (180 and 0): the same counts,
/// and the same volume added within four times the body's tolerance (1e-5) times its area
/// ([`POCKET_WITH_BOSSES_AREA`]), as in the test with one boss. The second boss alone (the first
/// one's seam in its wall) builds so too.
#[test]
fn a_pocket_floor_round_past_two_bosses_seams_builds_like_the_seams_in_the_walls() {
    all_fixes();
    let r = 1.5;
    let bound = 4.0 * 1e-5 * POCKET_WITH_BOSSES_AREA;
    let mut seen = Vec::new();
    for (first, second) in [(180.0, 0.0), (35.13, 144.87), (180.0, 144.87)] {
        let case = format!("the seams at {first} and {second} degrees");
        let (b, picks) = pocket_with_bosses(&[(-15.0, first, 8.0), (15.0, second, 10.0)]);
        let before = b.volume(1e-10).unwrap();
        let sizes = vec![r; picks.len()];
        blend(&b, Blend::Round, &picks, &sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: the floor does not round: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "{case}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {report}");
        seen.push((case, b.counts().unwrap(), b.volume(1e-10).unwrap() - before));
    }
    let (_, counts, added) = &seen[0];
    for (case, c, a) in &seen[1..] {
        assert_eq!(c, counts, "{case}: the counts");
        assert!(
            (a - added).abs() <= bound,
            "{case}: added {a}, with the seams in the walls {added}"
        );
    }
}

/// A chord round on a closed edge is one smooth ring: across its own seam its surface meets
/// itself in position and in normal (#20446). Its skin was interpolated as an open strip, so the
/// two seam sides took their u tangents from two independent end conditions and met at a kink
/// (6.9e-5 rad here), which a shell's offset of the round opened into a gap of the wall times
/// the kink. A pipe r 20 along x from -120 to 120 with a branch r 8 up the z axis to z = 75,
/// united, the junction chord-rounded 3.
#[test]
fn a_closed_chord_round_is_smooth_across_its_seam() {
    use solidcore_ops::face_surface::FaceSurface;
    use solidcore_ops::{boolean::boolean, BooleanOp};
    use solidcore_record::brep::Surface;
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let length = |a: [f64; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let angle = |a: [f64; 3], b: [f64; 3]| {
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        length(cross).atan2(a[0] * b[0] + a[1] * b[1] + a[2] * b[2])
    };
    all_fixes();
    let pipe = make_cylinder([0.0; 3], 20.0, 240.0).unwrap();
    pipe.transform(&[
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [-120.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let branch = make_cylinder([0.0; 3], 8.0, 75.0).unwrap();
    let body = boolean(pipe, branch, BooleanOp::Union).unwrap().unwrap();
    // the junction passes through (8, 0, 20), on top of the pipe beside the branch
    let junction = edge_at(&body, [8.0, 0.0, 20.0]);
    blend(
        &body,
        Blend::Chord,
        &[junction],
        &[3.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let (record, _) = body.to_record().unwrap();
    let rings: Vec<usize> = record
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            matches!(
                f.surface,
                Surface::Spline { .. } | Surface::RationalSpline { .. }
            )
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(rings.len(), 1, "one skinned chord face");
    let ring = FaceSurface::of(&record, rings[0]).unwrap();
    let [[u0, u1], [v0, v1]] = ring.domain();
    let mut worst_gap: f64 = 0.0;
    let mut worst_kink: f64 = 0.0;
    for i in 1..8 {
        let v = v0 + (v1 - v0) * f64::from(i) / 8.0;
        let start = ring.point([u0, v]).unwrap();
        let end = ring.point([u1, v]).unwrap();
        let kink = angle(ring.normal([u0, v]).unwrap(), ring.normal([u1, v]).unwrap());
        worst_gap = worst_gap.max(length(sub(start, end)));
        worst_kink = worst_kink.max(kink);
    }
    assert!(
        worst_gap <= 1e-9,
        "the ring opens by {worst_gap:e} at its seam"
    );
    assert!(
        worst_kink <= 1e-9,
        "the ring kinks by {worst_kink:e} rad at its seam"
    );
}

/// A concave round of radius `r` at the foot of a tube of radius `tube` whose axis lies
/// `depth` inside a plane face, in the section square to the face through the tube's axis (a
/// plane square to the axis along its straight part, a meridian about the face's normal
/// through a half-sphere cap's centre on a cap: the same section). Coordinates: `s` along the
/// face away from the axis, `h` up from the face. The tube's circle is centred at (0, -depth);
/// the ball, `r` over the face and `tube + r` from that centre, at (`sc`, r) with
/// `sc^2 = (tube + r)^2 - (r + depth)^2`. The round's region at height h runs from the tube,
/// `s = sqrt(tube^2 - (h + depth)^2)`, out to the ball, `s = sc - sqrt(r^2 - (r - h)^2)`, for h
/// from 0 up to the ball's touch on the tube, `(r + depth) tube / (tube + r) - depth`.
#[derive(Clone, Copy)]
struct TubeFoot {
    tube: f64,
    depth: f64,
    r: f64,
}

impl TubeFoot {
    /// The integral of `weight(s, h)` over the section's region: the midpoint rule in
    /// `t = sqrt(h / top)`, which takes the ball's square-root foot at h = 0 out of the
    /// integrand, and in s, `n` steps each.
    fn integral(self, n: u32, weight: impl Fn(f64, f64) -> f64) -> f64 {
        let Self { tube, depth, r } = self;
        let sc = ((tube + r) * (tube + r) - (r + depth) * (r + depth)).sqrt();
        let top = (r + depth) * tube / (tube + r) - depth;
        let mut sum = 0.0;
        for i in 0..n {
            let t = (f64::from(i) + 0.5) / f64::from(n);
            let h = top * t * t;
            let dh = 2.0 * top * t / f64::from(n);
            let lo = (tube * tube - (h + depth) * (h + depth)).sqrt();
            let hi = sc - (r * r - (r - h) * (r - h)).max(0.0).sqrt();
            let ds = (hi - lo) / f64::from(n);
            for j in 0..n {
                let s = lo + (f64::from(j) + 0.5) * ds;
                sum += weight(s, h) * ds * dh;
            }
        }
        sum
    }

    /// Whether the point (s, h) lies in the section's region.
    fn holds(self, s: f64, h: f64) -> bool {
        let Self { tube, depth, r } = self;
        let sc = ((tube + r) * (tube + r) - (r + depth) * (r + depth)).sqrt();
        let top = (r + depth) * tube / (tube + r) - depth;
        if !(0.0..=top).contains(&h) {
            return false;
        }
        let lo = (tube * tube - (h + depth) * (h + depth)).sqrt();
        let hi = sc - (r * r - (r - h) * (r - h)).max(0.0).sqrt();
        (lo..=hi).contains(&s)
    }
}

/// A round of [`capped_tube_across_a_crease`] on one face, about one cap: the face's
/// [`TubeFoot`], the cap's centre `o`, and the frame the meridians turn in: `along`, the face's
/// direction square to the tube's axis away from it (angle 0, where the cap meets the tube's
/// straight part), `out`, the tube's axis out of the cap, and `up`, the face's outward normal.
#[derive(Clone, Copy)]
struct CapRound {
    foot: TubeFoot,
    o: Vec3,
    along: Vec3,
    out: Vec3,
    up: Vec3,
}

impl CapRound {
    /// The point at (s, h) of the meridian at angle `phi` (radians) from `along` towards `out`.
    fn point(self, s: f64, h: f64, phi: f64) -> Vec3 {
        self.o
            + (self.along * det::cos(phi) + self.out * det::sin(phi)) * s
            + self.up * (h + self.foot.depth)
    }

    /// Whether `p` lies in the round run on about the cap from angle 0 to `phi_max`.
    fn holds(self, p: Vec3, phi_max: f64) -> bool {
        let d = p - self.o;
        let h = d.dot(self.up) - self.foot.depth;
        let (a, x) = (d.dot(self.along), d.dot(self.out));
        let phi = det::atan2(x, a);
        (0.0..=phi_max).contains(&phi) && self.foot.holds((a * a + x * x).sqrt(), h)
    }
}

/// The block of [`capped_tube_across_a_crease`] with its R3 tube rounded r 1 at its foot on
/// the front, on the slope, or on both: the issue's case 2, read from what SolidCraft 0.53.0
/// handed the kernel (`data/issue_20980_capped_tube_across_a_crease.smb`). The block's front
/// y = 0 meets its slope z = 25 + y / 2 in a sharp convex crease along x at z = 25; the tube
/// lies along x from 20 to 80 on the axis (y, z) = (0.5, 25), capped by half spheres, so its
/// rim on each face is a line and two circles that meet at the crease at x = 17.042 and
/// 82.958. The far cap is two faces of one sphere, split along its seam meridian from the
/// slope's rim to the pole at (80, 0.5, 28): the boolean leaves that edge, which runs on the
/// seam. It cuts a piece 0.56 long off the slope's rim beside the crease, and the round on the
/// slope failed there ("Fillet Corner Error: Unable to Compute Geometry"), alone or with the
/// front's. The blend now joins the two faces across the seam's edge on their sphere turned so
/// that its seam lies in the gap the rim's arcs leave, and the rim is one edge there.
///
/// The volume each round adds, derived by parts (the axis lies d = 0.5 inside the front and
/// 1 / sqrt(20) inside the slope):
/// - along the tube's 60, the section of [`TubeFoot`] (area A, by quadrature);
/// - about each cap, the same section revolved about the face's normal through the cap's
///   centre (Pappus: s along the section) from the tube's end up to where the round ends.
///   Alone, a round ends on the other face's plane at the crease (an End), so it keeps the
///   part of its revolved section on the far side: the front's below the slope's plane,
///   `cos(phi) >= h / 2s`, the slope's at y >= 0, `cos(phi) >= (h - 0.4 sqrt5) / 2s`.
///
/// Front alone 6.754238, slope alone 8.450961. Rounded together, the two concave rounds turn
/// at the sharp convex crease (a Mitre): each runs on past the crease and the round's material
/// is also the part where both run-ons overlap, in the air beyond the crease, by quadrature
/// over the front's section of the slope's run-on along each meridian (each run on to 110
/// and 115 degrees, past the overlap: 110/115 and 125/130 give the same to 1e-6), 0.0350752 a
/// cap: 15.275350. The tube's straight part and the block's other faces are untouched.
#[test]
fn a_capped_tube_s_foot_rounds_across_a_crease_beside_its_cap_s_seam_edge() {
    rig_fixes();
    let read = || {
        Body::from_smb(
            include_bytes!("data/issue_20980_capped_tube_across_a_crease.smb").to_vec(),
            false,
        )
        .unwrap()
    };
    let s5 = 5.0_f64.sqrt();
    let front = TubeFoot {
        tube: 3.0,
        depth: 0.5,
        r: 1.0,
    };
    let slope = TubeFoot {
        tube: 3.0,
        depth: 1.0 / 20.0_f64.sqrt(),
        r: 1.0,
    };
    let n = 300;
    // the midpoint rule in t is second order: Richardson's step on n and 2n takes its error term
    let quad = |foot: TubeFoot, w: &dyn Fn(f64, f64) -> f64| {
        (4.0 * foot.integral(2 * n, w) - foot.integral(n, w)) / 3.0
    };
    let section = |foot: TubeFoot| quad(foot, &|_, _| 1.0);
    let front_cap = quad(front, &|s, h| s * det::acos((h / (2.0 * s)).min(1.0)));
    let slope_cap = quad(slope, &|s, h| {
        s * det::acos(((h - 0.4 * s5) / (2.0 * s)).clamp(-1.0, 1.0))
    });
    let front_alone = 60.0 * section(front) + 2.0 * front_cap;
    let slope_alone = 60.0 * section(slope) + 2.0 * slope_cap;
    // the far cap's rounds, run on; the near cap's are its mirror image in x = 50
    let o = Vec3::new(80.0, 0.5, 25.0);
    let out = Vec3::new(1.0, 0.0, 0.0);
    let front_round = CapRound {
        foot: front,
        o,
        along: Vec3::new(0.0, 0.0, -1.0),
        out,
        up: Vec3::new(0.0, -1.0, 0.0),
    };
    let slope_round = CapRound {
        foot: slope,
        o,
        along: Vec3::new(0.0, 2.0 / s5, 1.0 / s5),
        out,
        up: Vec3::new(0.0, -1.0 / s5, 2.0 / s5),
    };
    let (front_on, slope_on) = (110.0_f64.to_radians(), 115.0_f64.to_radians());
    // along each meridian of the front's run-on, the angles in the slope's run-on: sampled,
    // each change of side found by bisection; over the section, Richardson's step on n / 2 and n
    let along = |s: f64, h: f64| {
        let inside = |phi: f64| slope_round.holds(front_round.point(s, h, phi), slope_on);
        let steps = 800;
        let at = |i: u32| front_on * f64::from(i) / f64::from(steps);
        let (mut length, mut from) = (0.0, inside(0.0).then_some(0.0));
        let mut was = inside(0.0);
        for i in 1..=steps {
            let now = inside(at(i));
            if now != was {
                let (mut a, mut z) = (at(i - 1), at(i));
                for _ in 0..50 {
                    let m = 0.5 * (a + z);
                    if inside(m) == was {
                        a = m;
                    } else {
                        z = m;
                    }
                }
                let cross = 0.5 * (a + z);
                match from.take() {
                    Some(f) => length += cross - f,
                    None => from = Some(cross),
                }
                was = now;
            }
        }
        if let Some(f) = from {
            length += front_on - f;
        }
        s * length
    };
    let overlap = (4.0 * front.integral(n, along) - front.integral(n / 2, along)) / 3.0;
    for (pick, want) in [
        ("front", front_alone),
        ("slope", slope_alone),
        ("both", front_alone + slope_alone + 2.0 * overlap),
    ] {
        let b = read();
        let before = volume(&b);
        let front_edges = [
            [82.092, 0.0, 22.908],
            [50.0, 0.0, 22.042],
            [17.908, 0.0, 22.908],
        ];
        let slope_edges = [
            [82.974, 0.25, 25.125],
            [17.736, 2.14, 26.07],
            [50.0, 3.076, 26.538],
            [82.072, 2.326, 26.163],
        ];
        let points: Vec<[f64; 3]> = match pick {
            "front" => front_edges.to_vec(),
            "slope" => slope_edges.to_vec(),
            _ => front_edges.iter().chain(&slope_edges).copied().collect(),
        };
        let edges: Vec<usize> = points.iter().map(|&p| nearest_edge(&b, p)).collect();
        blend(&b, Blend::Round, &edges, &[1.0], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{pick}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{pick}: {}", report.text);
        let added = volume(&b) - before;
        assert!(
            (added - want).abs() < 2e-6,
            "{pick}: {added} added, want {want}"
        );
    }
}

/// SolidCraft #24773: a 4 × 3 pocket with r = 0.5 rounded corners cut 1 mm deep into a
/// cylinder of radius 10 along Z has an 8-edge tangent-chain rim whose pocket walls wrap
/// around +Z and −Z while the outer cylinder stays perpendicular to Z. `chamfer_sides_facing`
/// must propagate one coherent side around the tangent chain rather than flipping per edge,
/// so distance+angle chamfers (45°, 30°, 60°, both +Z and −Z) and asymmetric two-distance
/// chamfers build cleanly — including when seeded from a vertical side edge.
#[test]
fn distance_angle_chamfer_on_rounded_pocket_in_cylinder_keeps_coherent_chain_side() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::{extrude, DraftCorner};
    use solidcore_ops::BooleanOp;

    all_fixes();
    let make_part = || {
        let cyl = make_cylinder([0.0, 0.0, -15.0], 10.0, 30.0).unwrap();
        // Rounded 4 x 3 rectangle (u in [-2, 2] along -Z, v in [-1.5, 1.5] along +Y) with r = 0.5
        // corners at x = -11, extruded 2 mm in +X so the pocket floor sits at x = -9 (1 mm deep,
        // opposite the cylinder's +X seam).
        let x = -11.0;
        let pt = |u: f64, v: f64| [x, v, -u];
        let arc = |cu: f64, cv: f64, start_deg: f64, end_deg: f64| Curve::Arc {
            center: pt(cu, cv),
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: 0.5,
            start: start_deg.to_radians(),
            end: end_deg.to_radians(),
        };
        let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
        let profile = [
            arc(1.5, 1.0, 0.0, 90.0),
            line(pt(1.5, 1.5), pt(-1.5, 1.5)),
            arc(-1.5, 1.0, 90.0, 180.0),
            line(pt(-2.0, 1.0), pt(-2.0, -1.0)),
            arc(-1.5, -1.0, 180.0, 270.0),
            line(pt(-1.5, -1.5), pt(1.5, -1.5)),
            arc(1.5, -1.0, 270.0, 360.0),
            line(pt(2.0, -1.0), pt(2.0, 1.0)),
        ];
        let tool = extrude(
            &profile,
            [1.0, 0.0, 0.0],
            2.0,
            0.0,
            DraftCorner::Round,
            true,
        )
        .unwrap();
        boolean(cyl, tool, BooleanOp::Subtract).unwrap().unwrap()
    };

    let base = make_part();
    let v_base = base.volume(1e-8).unwrap();
    // Reference: equal-distance 0.1 + 0.1 chamfer on the same 8-edge rim.
    let eq = make_part();
    let eq_seed = nearest_edge(&eq, [-10.0, 0.0, -2.0]);
    let eq_chain = tangent_chain(&eq, None, &[eq_seed], &[], 2.0 * PI / 180.0)
        .unwrap()
        .members;
    assert_eq!(eq_chain.len(), 8, "expected 8-edge rounded pocket rim");
    chamfer_sides_facing(
        &eq,
        &eq_chain,
        0.1,
        ChamferSecond::Distance(0.1),
        [0.0, 0.0, 1.0],
    )
    .unwrap();
    let v_eq = eq.volume(1e-8).unwrap();
    assert!(
        rel(v_eq, 9_413.363_382_056) < 1e-6,
        "equal-distance reference volume {v_eq}"
    );

    // 45°, 30°, 60° distance-and-angle + asymmetric two-distance, with both +Z and -Z facing,
    // plus seeding on a vertical tie edge (y = +1.5, z = 0).
    let cases: [(&str, [f64; 3], ChamferSecond, [f64; 3]); 8] = [
        (
            "45deg_+z",
            [-10.0, 0.0, -2.0],
            ChamferSecond::Angle(45.0_f64.to_radians()),
            [0.0, 0.0, 1.0],
        ),
        (
            "45deg_-z",
            [-10.0, 0.0, -2.0],
            ChamferSecond::Angle(45.0_f64.to_radians()),
            [0.0, 0.0, -1.0],
        ),
        (
            "30deg_+z",
            [-10.0, 0.0, -2.0],
            ChamferSecond::Angle(30.0_f64.to_radians()),
            [0.0, 0.0, 1.0],
        ),
        (
            "30deg_-z",
            [-10.0, 0.0, -2.0],
            ChamferSecond::Angle(30.0_f64.to_radians()),
            [0.0, 0.0, -1.0],
        ),
        (
            "60deg_+z",
            [-10.0, 0.0, -2.0],
            ChamferSecond::Angle(60.0_f64.to_radians()),
            [0.0, 0.0, 1.0],
        ),
        (
            "60deg_-z",
            [-10.0, 0.0, -2.0],
            ChamferSecond::Angle(60.0_f64.to_radians()),
            [0.0, 0.0, -1.0],
        ),
        (
            "two_dist_0.1_0.15_+z",
            [-10.0, 0.0, -2.0],
            ChamferSecond::Distance(0.15),
            [0.0, 0.0, 1.0],
        ),
        (
            "45deg_vertical_seed",
            [-9.887, 1.5, 0.0],
            ChamferSecond::Angle(45.0_f64.to_radians()),
            [0.0, 0.0, 1.0],
        ),
    ];

    for (label, pick, second, facing) in cases {
        let part = make_part();
        let seed = nearest_edge(&part, pick);
        let chain = tangent_chain(&part, None, &[seed], &[], 2.0 * PI / 180.0)
            .unwrap()
            .members;
        assert_eq!(chain.len(), 8, "{label}: expected 8-edge rim");
        chamfer_sides_facing(&part, &chain, 0.1, second, facing)
            .unwrap_or_else(|e| panic!("{label}: chamfer failed: {e:?}"));
        let rep = part.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{label}: invalid body: {rep}");
        assert!(part.is_manifold_solid().unwrap(), "{label}: not manifold");
        let v = part.volume(1e-8).unwrap();
        assert!(
            v < v_base && v > v_base - 0.5,
            "{label}: unexpected volume {v} vs base {v_base}"
        );
    }
}

/// #24512: a round along an arm's top edge ends on a taller cylinder that the arm's wall runs
/// into, where the cylinder's wall is held as two faces: cut at the level of the arm's top, as
/// a part built in layers holds it.
///
/// The body: a cylinder of radius 30 about the z axis, 7 tall, with an arm 3 tall along +x
/// (to x = 55) whose side walls join the cylinder on concave arcs of radius 8. The arcs pass
/// through the points where arcs tangent to the cylinder would touch it, turned about them by
/// 2e-6 rad, as arcs drawn through three points are; the round's end curve then stays within
/// the blend's tolerance of the tangent end's (it stands off it by theta / (1/8 + 1/30) =
/// 1.3e-5), and the same body with the wall in one face builds. The cylinder's wall is then cut
/// by the plane z = 3, so four edges meet at the touch point: the arm's top edge, the vertical
/// seam between the arm's wall and the lower wall face, the foot of the upper wall face on the
/// arm's top, and the cut between the two wall faces. The seam's face (the lower one) is not
/// the face of the foot (the upper one), and the end was built as a plain end on the upper
/// face by intersecting into the touch point, which failed.
///
/// A round of radius 0.8 on the arm's upper top edge (the arc and the straight wall) ends on
/// the cylinder's wall carried down. With d the distance in from the edge, the round takes
/// off the height h(d) = r - sqrt(2 r d - d^2) over the band 0 <= d <= r of the top face, and
/// nothing under the cylinder: over the arc, about its centre A with rho = 8 + d, the band
/// outside the cylinder ends at d*(phi) = min(r, -A.e - sqrt((A.e)^2 - |A|^2 + 30^2) - 8) along
/// e = (cos phi, sin phi), and the volume is the integral over phi of H(d*) with
/// H(d) the integral of h(x) (8 + x) from 0 to d, in closed form; along the straight wall it is
/// (1 - pi/4) r^2 per unit length (the contact line is clear of the cylinder there: it comes
/// out from under it 21.7 degrees round the arc, which spans 46.8).
#[test]
fn a_round_ends_on_a_taller_wall_held_as_two_faces() {
    use solidcore_ops::split::{split_faces, Tool};
    use solidcore_ops::{boolean::boolean, BooleanOp};
    use solidcore_record::brep::Surface as RecordSurface;

    all_fixes();
    let (r_big, rc, half, len, top, tall, r) =
        (30.0_f64, 8.0_f64, 18.0_f64, 55.0, 3.0, 7.0, 0.8_f64);
    let theta = 2e-6_f64;
    // the arc's centre for an arc tangent to the cylinder, the touch point, and the centre
    // turned about it by theta (away from the cylinder: the arc leaves it at that angle)
    let ax = ((r_big + rc).powi(2) - (half + rc).powi(2)).sqrt();
    let touch = [
        ax * r_big / (r_big + rc),
        (half + rc) * r_big / (r_big + rc),
    ];
    let out = [(ax - touch[0]) / rc, (half + rc - touch[1]) / rc];
    let centre = [
        touch[0] + rc * (out[0] * theta.cos() - out[1] * theta.sin()),
        touch[1] + rc * (out[0] * theta.sin() + out[1] * theta.cos()),
    ];
    let wall_y = centre[1] - rc;
    let at = |c: [f64; 2], p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    // clockwise about `c` from angle `from` down to `to`
    let clockwise = |c: [f64; 2], from: f64, to: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, -1.0],
        reference: [1.0, 0.0, 0.0],
        radius: rc,
        start: -from,
        end: -to,
    };
    let (low_touch, low_centre) = ([touch[0], -touch[1]], [centre[0], -centre[1]]);
    let profile = vec![
        clockwise(low_centre, at(low_centre, low_touch), PI / 2.0),
        line([centre[0], -wall_y], [len, -wall_y]),
        line([len, -wall_y], [len, wall_y]),
        line([len, wall_y], [centre[0], wall_y]),
        clockwise(centre, -PI / 2.0, at(centre, touch)),
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r_big,
            start: at([0.0; 2], touch),
            end: at([0.0; 2], low_touch) + 2.0 * PI,
        },
    ];
    let arm = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        top,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let cylinder = make_cylinder([0.0; 3], r_big, tall).unwrap();
    let whole = boolean(arm, cylinder, BooleanOp::Union).unwrap().unwrap();
    // bottom, arm's top, cylinder's top, its wall, two arcs, two side walls, the arm's end
    assert_eq!(whole.counts().unwrap()[0], 9);
    let (_, order) = whole.to_record().unwrap();
    let wall = whole
        .face_at(&order, [-r_big, 0.0, 1.0], 1e-6)
        .unwrap()
        .unwrap();
    let cut = Tool {
        surface: RecordSurface::Plane {
            origin: [0.0, 0.0, top],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[-100.0, 100.0], [-100.0, 100.0]],
    };
    let (body, _) = split_faces(&whole, &order, &[wall], &[cut])
        .unwrap()
        .unwrap();
    // the wall is two faces
    assert_eq!(body.counts().unwrap()[0], 10);

    // int of (r - sqrt(r^2 - y^2)) (rc + r - y) dy: H(d) = f(r) - f(r - d), with y = r - x
    let f = |y: f64| {
        let q = (r * r - y * y).max(0.0).sqrt();
        let i_sqrt = 0.5 * (y * q + r * r * (y / r).clamp(-1.0, 1.0).asin());
        r * ((rc + r) * y - y * y / 2.0) - ((rc + r) * i_sqrt + q * q * q / 3.0)
    };
    let depth = |phi: f64| {
        let along = centre[0] * phi.cos() + centre[1] * phi.sin();
        let disc = along * along - (centre[0] * centre[0] + centre[1] * centre[1] - r_big * r_big);
        if disc <= 0.0 {
            r
        } else {
            (-along - disc.sqrt() - rc).clamp(0.0, r)
        }
    };
    // Simpson over the arc's angle, from the straight wall to the touch point
    let (from, to, steps) = (-PI / 2.0, at(centre, touch), 4000_u32);
    let mut sum = 0.0;
    for i in 0..=steps {
        let phi = from + (to - from) * f64::from(i) / f64::from(steps);
        let weight = if i == 0 || i == steps {
            1.0
        } else if i % 2 == 1 {
            4.0
        } else {
            2.0
        };
        sum += weight * (f(r) - f(r - depth(phi)));
    }
    let over_arc = (to - from).abs() / f64::from(steps) / 3.0 * sum;
    let along_wall = (1.0 - PI / 4.0) * r * r * (len - centre[0]);

    let before = volume(&body);
    let on_arc = 0.5 * (-PI / 2.0 + at(centre, touch));
    let arc = edge_at(
        &body,
        [
            centre[0] + rc * on_arc.cos(),
            centre[1] + rc * on_arc.sin(),
            top,
        ],
    );
    let chain = tangent_chain(&body, None, &[arc], &[], PI / 360.0).unwrap();
    assert_eq!(chain.members.len(), 2, "{:?}", chain.members);
    let made = blend(
        &body,
        Blend::Round,
        &chain.members,
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(made.dropped, [false, false]);
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // the two rounds; the wall carried down is the lower wall face's
    assert_eq!(body.counts().unwrap()[0], 12);
    let removed = before - volume(&body);
    assert!(
        (removed - (over_arc + along_wall)).abs() < 1e-6,
        "{removed} against {}",
        over_arc + along_wall
    );
}

/// #29160 (point 1 of #24512): a round whose contact line stays under the taller wall past the
/// chain's last edge ends on that wall as the single-edge round does, trimmed along its crease
/// with the wall carried down.
///
/// The body: a cylinder of radius 42 about the z axis, 5 tall, with an arm 2 tall along +x (to
/// x = 60) whose side walls y = +-39 join the cylinder on concave arcs of radius 10, centred at
/// A = (sqrt(303), +-49) (|A| = 52 = 42 + 10). The round of radius 1 on the arm's upper top
/// edge chain (the arc and the straight wall) runs on under the cylinder for 21.97 degrees
/// about A, more than the arc's 19.56: its contact line on the top comes out from under the
/// cylinder at (sqrt(42^2 - 38^2), 38, 2), 0.48 along the straight edge. It was refused as
/// running into the material ("the largest radius that fits is 0.76697"), because only the
/// arc's own blend had the tangent end and the straight edge's blend met the cylinder alone.
///
/// The removed volume, with d the distance in from the edge and h(d) = r - sqrt(2 r d - d^2)
/// the height the round takes off: over the arc, about A with rho = 10 + d, the band outside
/// the cylinder ends at d*(phi) = min(r, -A.e - sqrt((A.e)^2 - |A|^2 + 42^2) - 10) along
/// e = (cos phi, sin phi), and the arc's part is the integral over phi of H(d*), H(d) the
/// integral of h(x) (10 + x) from 0 to d; along the straight edge the band outside the
/// cylinder at x ends at min(r, 39 - sqrt(42^2 - x^2)), and that part is the integral over x of
/// G(that), G(d) the integral of h from 0 to d. The kernel case
/// `24512-round-arm-rim-runs-under-a-taller-cylinder-past-its-arc` derives the same total,
/// 9.515955459281, in closed form.
#[test]
fn a_round_whose_contact_line_stays_under_the_taller_wall_past_the_last_edge_ends_on_it() {
    all_fixes();
    let (r_big, rc, half, len, top, r) = (42.0_f64, 10.0_f64, 39.0_f64, 60.0, 2.0, 1.0_f64);
    let (body, centre, touch) = arm_under_a_taller_cylinder();
    let at = |c: [f64; 2], p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    let ax = centre[0];

    // H(d) = f(r) - f(r - d) with y = r - x; G(d) = g(r) - g(r - d)
    let i_sqrt = |y: f64| {
        let q = (r * r - y * y).max(0.0).sqrt();
        0.5 * (y * q + r * r * (y / r).clamp(-1.0, 1.0).asin())
    };
    let f = |y: f64| {
        let q = (r * r - y * y).max(0.0).sqrt();
        r * ((rc + r) * y - y * y / 2.0) - ((rc + r) * i_sqrt(y) + q * q * q / 3.0)
    };
    let g = |y: f64| r * y - i_sqrt(y);
    let simpson = |from: f64, to: f64, steps: u32, h: &dyn Fn(f64) -> f64| {
        let mut sum = 0.0;
        for i in 0..=steps {
            let t = from + (to - from) * f64::from(i) / f64::from(steps);
            let weight = if i == 0 || i == steps {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            sum += weight * h(t);
        }
        (to - from).abs() / f64::from(steps) / 3.0 * sum
    };
    let depth = |phi: f64| {
        let along = centre[0] * phi.cos() + centre[1] * phi.sin();
        let disc = along * along - (centre[0] * centre[0] + centre[1] * centre[1] - r_big * r_big);
        if disc <= 0.0 {
            r
        } else {
            (-along - disc.sqrt() - rc).clamp(0.0, r)
        }
    };
    let over_arc = simpson(-PI / 2.0, at(centre, touch), 4000, &|phi| {
        f(r) - f(r - depth(phi))
    });
    // along the straight edge: under the cylinder up to x = sqrt(42^2 - 38^2), clear after it
    let out = (r_big * r_big - (half - r).powi(2)).sqrt();
    let under = simpson(ax, out, 4000, &|x| {
        let d = (half - (r_big * r_big - x * x).max(0.0).sqrt()).clamp(0.0, r);
        g(r) - g(r - d)
    });
    let along_wall = under + (1.0 - PI / 4.0) * r * r * (len - out);
    let expected = over_arc + along_wall;
    assert!((expected - 9.515_955_459_281).abs() < 1e-6, "{expected}");

    let before = volume(&body);
    let on_arc = 0.5 * (-PI / 2.0 + at(centre, touch));
    let arc = edge_at(
        &body,
        [
            centre[0] + rc * on_arc.cos(),
            centre[1] + rc * on_arc.sin(),
            top,
        ],
    );
    let chain = tangent_chain(&body, None, &[arc], &[], PI / 360.0).unwrap();
    assert_eq!(chain.members.len(), 2, "{:?}", chain.members);
    let made = blend(
        &body,
        Blend::Round,
        &chain.members,
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(made.dropped, [false, false]);
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // the arc's round in two faces (the piece at the touch point and the rest), the straight
    // edge's, and the cylinder's wall carried down
    assert_eq!(body.counts().unwrap()[0], 12);
    assert_eq!(made.made.len(), 4);
    let removed = before - volume(&body);
    assert!(
        (removed - expected).abs() < 1e-6,
        "{removed} against {expected}"
    );

    // picked one edge short of the touch point (the straight edge alone), the round has
    // nowhere to end at the arc's start, where the top is 0.708 wide under the cylinder: it is
    // carried on along the arc to the touch point, the same round
    let (short, _, _) = arm_under_a_taller_cylinder();
    let straight = edge_at(&short, [0.5 * (ax + len), half, top]);
    let made = blend(
        &short,
        Blend::Round,
        &[straight],
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(made.dropped, [false]);
    let report = short.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(short.counts().unwrap(), body.counts().unwrap());
    let removed = before - volume(&short);
    assert!(
        (removed - expected).abs() < 1e-6,
        "{removed} against {expected}"
    );
}

/// #29160: the same round wherever the part is placed. The body of
/// [`a_round_whose_contact_line_stays_under_the_taller_wall_past_the_last_edge_ends_on_it`],
/// turned about the cylinder's axis and moved, so its walls and vertices differ by rounding
/// from one placement to the next: the round builds at every one, valid, and takes off the
/// closed form's 9.515955459281 to 1e-6.
///
/// The construction takes a small wedge about the touch point out of the body and puts the
/// local model's round back in it. With the wedge's near face through the touch point, the
/// body's edge where that face meets the wall ran through the round's tip, which touches the
/// wall there tangentially: the boolean that put the piece back found crossings of that edge
/// with the round a few tolerances above the tip and, at some placements, could not merge
/// them ("a merged vertex needs tolerance ... which reaches a vertex it does not bound"), so the
/// round was refused as running into the material. The wedge now starts behind the touch
/// point, along the wall, and holds the tip.
#[test]
fn a_round_under_a_taller_wall_builds_wherever_the_part_is_placed() {
    all_fixes();
    let (rc, top, r) = (10.0_f64, 2.0, 1.0_f64);
    let mut refused = Vec::new();
    for i in 0..12_u32 {
        let (body, centre, touch) = if i % 2 == 0 {
            arm_under_a_taller_cylinder()
        } else {
            arm_under_a_wall_turning_at_the_touch_point()
        };
        let before = volume(&body);
        let turn = 0.1 + 0.27 * f64::from(i);
        let shift = [
            3.7 * f64::from(i % 5) - 7.1,
            2.3 * f64::from(i % 7) - 5.3,
            0.9 * f64::from(i % 3),
        ];
        let (c, s) = (turn.cos(), turn.sin());
        body.transform(&[
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [shift[0], shift[1], shift[2], 1.0],
        ])
        .unwrap();
        let placed = |p: [f64; 3]| {
            [
                c * p[0] - s * p[1] + shift[0],
                s * p[0] + c * p[1] + shift[1],
                p[2] + shift[2],
            ]
        };
        let from = (touch[1] - centre[1]).atan2(touch[0] - centre[0]);
        let on_arc = 0.5 * (-PI / 2.0 + from);
        let arc = edge_at(
            &body,
            placed([
                centre[0] + rc * on_arc.cos(),
                centre[1] + rc * on_arc.sin(),
                top,
            ]),
        );
        let chain = tangent_chain(&body, None, &[arc], &[], PI / 360.0).unwrap();
        assert_eq!(chain.members.len(), 2, "placement {i}: {:?}", chain.members);
        match blend(
            &body,
            Blend::Round,
            &chain.members,
            &[r],
            &[],
            Corners::Filled,
        ) {
            Ok(made) => {
                assert_eq!(made.dropped, [false, false], "placement {i}");
                let report = body.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "placement {i}: {}", report.text);
                let removed = before - volume(&body);
                assert!(
                    (removed - 9.515_955_459_281).abs() < 1e-6,
                    "placement {i}: {removed}"
                );
            }
            Err(e) => refused.push((i, e)),
        }
    }
    assert!(refused.is_empty(), "refused at {refused:?}");
}

/// #29160: the plan behind [`a_round_under_a_taller_wall_builds_wherever_the_part_is_placed`].
/// The wedge holds the touch point clear of its faces (a face through it met the round's tip
/// at a grazing angle), and behind the touch point the local model follows the body's own
/// side: the circle of radius 42 where the wall goes on past the touch point, the arc of
/// radius 30 where the wall turns there.
#[test]
fn a_round_under_a_taller_wall_keeps_its_touch_point_inside_the_wedge() {
    use solidcore::blend::wall_carried_down::{plan, Prism, Stroke};

    all_fixes();
    let (rc, top, r) = (10.0_f64, 2.0, 1.0_f64);
    for (body, centre, touch, behind_radius) in [
        {
            let (body, centre, touch) = arm_under_a_taller_cylinder();
            (body, centre, touch, 42.0)
        },
        {
            let (body, centre, touch) = arm_under_a_wall_turning_at_the_touch_point();
            (body, centre, touch, 30.0)
        },
    ] {
        let from = (touch[1] - centre[1]).atan2(touch[0] - centre[0]);
        let on_arc = 0.5 * (-PI / 2.0 + from);
        let arc = edge_at(
            &body,
            [
                centre[0] + rc * on_arc.cos(),
                centre[1] + rc * on_arc.sin(),
                top,
            ],
        );
        let chain = tangent_chain(&body, None, &[arc], &[], PI / 360.0).unwrap();
        let (k, mut brep) = kernel_copy(&body);
        let edges: Vec<EdgeId> = chain.members.iter().map(|&i| brep.edge_list()[i]).collect();
        let made = plan(&k, &mut brep, &edges, r).unwrap().unwrap();
        let at = Vec3::new(touch[0], touch[1], top);
        let ends: Vec<_> = made
            .ends
            .iter()
            .filter(|end| (end.touch - at).length() < 1e-6)
            .collect();
        assert_eq!(ends.len(), 1, "{:?}", made.ends);
        let end = ends[0];
        // the touch point's distance from each side of the wedge's profile, inwards
        let corners: Vec<Vec3> = end
            .wedge
            .profile
            .iter()
            .map(|s| match s {
                Stroke::Line { start, .. } => *start,
                Stroke::Arc { .. } => panic!("the wedge is a quadrilateral: {s:?}"),
            })
            .collect();
        let turn = (0..corners.len())
            .map(|i| {
                let (p, q) = (corners[i], corners[(i + 1) % corners.len()]);
                (q - p).cross(end.touch - p).dot(made.up)
            })
            .sum::<f64>()
            .signum();
        let clear = (0..corners.len())
            .map(|i| {
                let (p, q) = (corners[i], corners[(i + 1) % corners.len()]);
                turn * (q - p).cross(end.touch - p).dot(made.up) / (q - p).length()
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            clear > 0.1 * r,
            "the touch point is {clear} inside the wedge {:?}",
            end.wedge
        );
        // behind the touch point, below the face and above it
        let behind = |model: &Prism| match &model.profile[0] {
            Stroke::Arc { radius, .. } => *radius,
            stroke @ Stroke::Line { .. } => panic!("{stroke:?}"),
        };
        for model in [&end.lower, &end.upper] {
            assert!(
                (behind(model) - behind_radius).abs() < 1e-9,
                "{:?} behind the touch point, not radius {behind_radius}",
                model.profile[0]
            );
        }
    }
}

/// #29160: the same where the wall misses the touch vertex by the body's tolerance, as on the
/// reporter's part (3e-6 at (65.923, 237.059), walls drawn in separate sketches). The body of
/// [`a_round_whose_contact_line_stays_under_the_taller_wall_past_the_last_edge_ends_on_it`]
/// with the cylinder's radius 3e-6 more, then less, than the arm's back arc: the round builds
/// the same, its removed volume the closed form's to within what 3e-6 of wall moves it.
///
/// The local model at the touch point follows the wall on the circle through the vertex; on
/// the cylinder's own radius its walls cross 3e-6 off the vertex instead of touching in it,
/// and its round is refused as a face that narrows to a point.
#[test]
fn a_round_under_a_taller_wall_that_misses_the_touch_vertex_by_microns_builds() {
    all_fixes();
    let (rc, top, r) = (10.0_f64, 2.0, 1.0_f64);
    for proud in [3e-6, -3e-6] {
        let (body, centre, touch) = arm_under_a_cylinder_proud_by(proud);
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "proud {proud}: {}", report.text);
        let before = volume(&body);
        let from = (touch[1] - centre[1]).atan2(touch[0] - centre[0]);
        let on_arc = 0.5 * (-PI / 2.0 + from);
        let arc = edge_at(
            &body,
            [
                centre[0] + rc * on_arc.cos(),
                centre[1] + rc * on_arc.sin(),
                top,
            ],
        );
        let chain = tangent_chain(&body, None, &[arc], &[], PI / 360.0).unwrap();
        assert_eq!(chain.members.len(), 2, "proud {proud}: {:?}", chain.members);
        let made = blend(
            &body,
            Blend::Round,
            &chain.members,
            &[r],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert_eq!(made.dropped, [false, false], "proud {proud}");
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "proud {proud}: {}", report.text);
        assert_eq!(made.made.len(), 4, "proud {proud}");
        let removed = before - volume(&body);
        assert!(
            (removed - 9.515_955_459_281).abs() < 1e-4,
            "proud {proud}: {removed}"
        );
    }
}

/// #29160: a round on the arm of
/// [`a_round_whose_contact_line_stays_under_the_taller_wall_past_the_last_edge_ends_on_it`]
/// small enough that its contact line comes out from under the cylinder within the arc that
/// touches it (radius 0.5: at y = 38.5, x = 16.79, short of the arc's end at x = 17.41) is the
/// executives' own round, with its tangent end on the cylinder, not the construction for a
/// contact line still under the wall past the arc. The removed volume is the closed form of that
/// test at this radius, the band along the straight edge whole.
#[test]
fn a_round_whose_contact_line_comes_out_within_the_touching_edge_is_the_executives_own() {
    all_fixes();
    let (r_big, rc, half, len, top, r) = (42.0_f64, 10.0_f64, 39.0_f64, 60.0, 2.0, 0.5_f64);
    let (body, centre, touch) = arm_under_a_taller_cylinder();
    let at = |c: [f64; 2], p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    let i_sqrt = |y: f64| {
        let q = (r * r - y * y).max(0.0).sqrt();
        0.5 * (y * q + r * r * (y / r).clamp(-1.0, 1.0).asin())
    };
    let f = |y: f64| {
        let q = (r * r - y * y).max(0.0).sqrt();
        r * ((rc + r) * y - y * y / 2.0) - ((rc + r) * i_sqrt(y) + q * q * q / 3.0)
    };
    let simpson = |from: f64, to: f64, steps: u32, h: &dyn Fn(f64) -> f64| {
        let mut sum = 0.0;
        for i in 0..=steps {
            let t = from + (to - from) * f64::from(i) / f64::from(steps);
            let weight = if i == 0 || i == steps {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            sum += weight * h(t);
        }
        (to - from).abs() / f64::from(steps) / 3.0 * sum
    };
    let depth = |phi: f64| {
        let along = centre[0] * phi.cos() + centre[1] * phi.sin();
        let disc = along * along - (centre[0] * centre[0] + centre[1] * centre[1] - r_big * r_big);
        if disc <= 0.0 {
            r
        } else {
            (-along - disc.sqrt() - rc).clamp(0.0, r)
        }
    };
    // the contact line comes out on the arc: the straight edge's band is whole
    let out = (r_big * r_big - (half - r).powi(2)).sqrt();
    assert!(out < centre[0], "{out}");
    let over_arc = simpson(-PI / 2.0, at(centre, touch), 4000, &|phi| {
        f(r) - f(r - depth(phi))
    });
    let expected = over_arc + (1.0 - PI / 4.0) * r * r * (len - centre[0]);

    let before = volume(&body);
    let on_arc = 0.5 * (-PI / 2.0 + at(centre, touch));
    let arc = edge_at(
        &body,
        [
            centre[0] + rc * on_arc.cos(),
            centre[1] + rc * on_arc.sin(),
            top,
        ],
    );
    let chain = tangent_chain(&body, None, &[arc], &[], PI / 360.0).unwrap();
    assert_eq!(chain.members.len(), 2, "{:?}", chain.members);
    let made = blend(
        &body,
        Blend::Round,
        &chain.members,
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(made.dropped, [false, false]);
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let removed = before - volume(&body);
    assert!(
        (removed - expected).abs() < 1e-6,
        "{removed} against {expected}"
    );
    // the executives' result, as on main: 11 faces, 3 of them the round's; the construction
    // for a contact line under the wall past the arc would split the arc's round at its wedge
    assert_eq!(body.counts().unwrap()[0], 11);
    assert_eq!(made.made.len(), 3);
}

/// #29160: a session whose fuel runs out while the round under a taller wall is built is told
/// so, wherever it runs out, the checks of the result included: every limit gives the round or
/// `OutOfFuel`, never a size refusal that would send a caller to a smaller radius instead of to
/// more fuel. The limits double from 1000 units a call until the round builds.
#[test]
fn a_round_under_a_taller_wall_that_runs_out_of_fuel_says_so() {
    use solidcore_ops::fuel::{self, Fuel};

    all_fixes();
    let (rc, top, r) = (10.0_f64, 2.0, 1.0_f64);
    let (mut out, mut limit) = (0, 1000_u64);
    loop {
        let (body, centre, touch) = arm_under_a_taller_cylinder();
        let from = (touch[1] - centre[1]).atan2(touch[0] - centre[0]);
        let on_arc = 0.5 * (-PI / 2.0 + from);
        let arc = edge_at(
            &body,
            [
                centre[0] + rc * on_arc.cos(),
                centre[1] + rc * on_arc.sin(),
                top,
            ],
        );
        let chain = tangent_chain(&body, None, &[arc], &[], PI / 360.0).unwrap();
        let made = fuel::within(Fuel::Limit(limit), || {
            blend(
                &body,
                Blend::Round,
                &chain.members,
                &[r],
                &[],
                Corners::Filled,
            )
        });
        match made {
            Ok(made) => {
                assert_eq!(made.made.len(), 4, "limit {limit}");
                break;
            }
            Err(Error::OutOfFuel { .. }) => out += 1,
            Err(e) => panic!("limit {limit}: {e:?}"),
        }
        assert!(limit < 1 << 40, "no limit builds the round");
        limit *= 2;
    }
    assert!(out > 0);
}

/// #29741: a round along a tangent chain that crosses a corner cylinder where a face cuts the
/// cylinder at a shallow angle builds, in either mirror image and either order of its edges.
///
/// The body: the box x -20..20, y 0..40, z 0..30 with its edge x = -20, z = 30 rounded at
/// radius 5 (axis x = -15, z = 25, along y), cut down to a trough: y >= 10 and z <= 29.95, the
/// trough's edge y = 10, z = 29.95 rounded at radius 2.4 (axis y = 12.4, z = 27.55, along x).
/// The trough's floor z = 29.95 cuts the corner cylinder 0.05 below its tangent line, 8.5
/// degrees from it, at x = -15 - sqrt(25 - 4.95^2) = -15.7053. The chain: the trough's wall
/// on the end face, the wall, its arc and its floor on the cylinder, rounded at 2.2.
///
/// Where the floor's round ends at the vertex on the floor's tangent edge with the arc, the
/// ball's centre lies on both faces' offsets: z = 27.75 and the cylinder of radius 2.8, which
/// cross at x = -15 -+ sqrt(2.8^2 - 2.75^2) = -15 -+ 0.5268. Its rail ends at -15.5268, 0.178
/// along the edge from the vertex; the other crossing touches the cylinder where the floor
/// cut it away. The edge parameters the end was sought from start the radius along the edge,
/// 2.2, past the middle of the two (0.705): where the floor's round was the vertex's second
/// geometry, which seeks its end only there, it ended on the other crossing and its exact
/// surface lay on the far side of the cylinder's axis ("Corner Edge Computation Failure", or
/// with the edges in the other order "larger than the faces beside its edges allow").
///
/// The removed volume is the body's opening by the ball (the round of convex edges is the
/// union of the balls inside the body): a point of the body stays where it is within 2.2 of the
/// ball centres' set, the body eroded by 2.2 (y >= 12.2, z <= 27.75 rounded at 0.2 about the
/// arc's axis; x >= -17.8, z <= 27.8 rounded at 2.8 about the cylinder's). Along the wall's
/// edge on the end face (z <= 25 - 2.2) the band is the prism (1 - pi/4) 2.2^2 per unit; past
/// y = 12.4 + 2.2 the floor's band is the same in every slice. In between, each slice's removed
/// length along x is solved for, and integrated by tanh-sinh quadrature between the slices'
/// breaks (where the band starts or ends, and the faces' tangent lines).
#[test]
fn a_round_across_a_corner_cylinder_cut_at_a_shallow_angle_ends_its_rails_together() {
    all_fixes();
    let r = 2.2_f64;
    // 61 points a panel: 30.8989636; 91 give 30.8989637 and 121 30.8989641 (the band's length
    // has kinks inside the panels, where its nearest centre moves from one piece to another)
    let expected = trough_across_a_rounded_corner_opening(r, 30, 0.1, 400);
    let mut removed = Vec::new();
    for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
        for reversed in [false, true] {
            let body = trough_across_a_rounded_corner(sx, sy);
            let before = volume(&body);
            let y = |y: f64| if sy > 0.0 { y } else { 40.0 - y };
            let on_wall = 15_f64.to_radians();
            let on_arc = 45_f64.to_radians();
            let arc_z = 27.55 + 2.4 * on_arc.sin();
            let mut chain = vec![
                edge_at(&body, [-20.0 * sx, y(10.0), 12.5]),
                edge_at(
                    &body,
                    [
                        sx * (-15.0 - 5.0 * on_wall.cos()),
                        y(10.0),
                        25.0 + 5.0 * on_wall.sin(),
                    ],
                ),
                // the crossing of the two cylinders is a fitted curve: its nearest edge
                nearest_edge(
                    &body,
                    [
                        sx * (-15.0 - (25.0 - (arc_z - 25.0).powi(2)).sqrt()),
                        y(12.4 - 2.4 * on_arc.cos()),
                        arc_z,
                    ],
                ),
                edge_at(
                    &body,
                    [
                        sx * (-15.0 - (25.0_f64 - 4.95 * 4.95).sqrt()),
                        y(25.0),
                        29.95,
                    ],
                ),
            ];
            if reversed {
                chain.reverse();
            }
            let at = format!("mirror ({sx}, {sy}), reversed {reversed}");
            let made = blend(&body, Blend::Round, &chain, &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{at}: {e:?}"));
            assert_eq!(made.dropped, [false; 4], "{at}");
            let check = body.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{at}: {check:?}");
            let took = before - volume(&body);
            assert!(
                (took - expected).abs() < 1e-6,
                "{at}: {took} against {expected}"
            );
            removed.push(took);
        }
    }
    // mirror images and orders of one round: one volume
    let (lo, hi) = removed
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(hi - lo < 1e-7, "{removed:?}");
}

/// The body of [`a_round_across_a_corner_cylinder_cut_at_a_shallow_angle_ends_its_rails_together`],
/// mirrored by `sx` in x and by `sy` in y about y = 20.
fn trough_across_a_rounded_corner(sx: f64, sy: f64) -> Body {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    let y0 = |lo: f64, len: f64| if sy > 0.0 { lo } else { 40.0 - lo - len };
    let x0 = |lo: f64, len: f64| if sx > 0.0 { lo } else { -lo - len };
    let inner = make_box([x0(-20.0, 40.0), 0.0, 0.0], [40.0, 40.0, 30.0]).unwrap();
    let rim = edge_at(&inner, [-20.0 * sx, 20.0, 30.0]);
    blend(&inner, Blend::Round, &[rim], &[5.0], &[], Corners::Filled).unwrap();
    let trough = make_box([-25.0, y0(10.0, 40.0), -5.0], [50.0, 40.0, 34.95]).unwrap();
    let lip = edge_at(&trough, [0.0, if sy > 0.0 { 10.0 } else { 30.0 }, 29.95]);
    blend(&trough, Blend::Round, &[lip], &[2.4], &[], Corners::Filled).unwrap();
    boolean(trough, inner, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// The volume the round of radius `r` takes off the chain of
/// [`trough_across_a_rounded_corner`] (unmirrored), as the body's opening by the ball:
/// a point stays where it lies within `r` of the body eroded by `r`. Tanh-sinh quadrature of
/// `2 n + 1` points at step `h` a panel; each slice's breaks are sought in `steps` steps.
fn trough_across_a_rounded_corner_opening(r: f64, n: i32, h: f64, steps: i32) -> f64 {
    // A quadrant u >= c[0] - rad, v <= c[1] + rad with its corner rounded at `rad` about `c`.
    #[derive(Clone, Copy)]
    struct Corner {
        c: [f64; 2],
        rad: f64,
    }
    impl Corner {
        fn contains(self, u: f64, v: f64) -> bool {
            let e = 1e-12;
            u >= self.c[0] - self.rad - e
                && v <= self.c[1] + self.rad + e
                && !(u < self.c[0]
                    && v > self.c[1]
                    && det::hypot(u - self.c[0], v - self.c[1]) > self.rad + e)
        }
        fn project(self, u: f64, v: f64) -> (f64, f64) {
            if u < self.c[0] && v > self.c[1] {
                let (du, dv) = (u - self.c[0], v - self.c[1]);
                let n = det::hypot(du, dv);
                if n <= self.rad {
                    return (u, v);
                }
                return (self.c[0] + du / n * self.rad, self.c[1] + dv / n * self.rad);
            }
            (u.max(self.c[0] - self.rad), v.min(self.c[1] + self.rad))
        }
        // the boundary's u at height v (v up to the top)
        fn side(self, v: f64) -> f64 {
            if v <= self.c[1] {
                self.c[0] - self.rad
            } else {
                self.c[0]
                    - (self.rad * self.rad - (v - self.c[1]).powi(2))
                        .max(0.0)
                        .sqrt()
            }
        }
    }
    // the body: the trough in (y, z), the box's rounded corner in (x, z)
    let trough = Corner {
        c: [12.4, 27.55],
        rad: 2.4,
    };
    let inner = Corner {
        c: [-15.0, 25.0],
        rad: 5.0,
    };
    // the ball's centres: each eroded by r
    let t = Corner {
        c: trough.c,
        rad: trough.rad - r,
    };
    let i = Corner {
        c: inner.c,
        rad: inner.rad - r,
    };
    let top = t.c[1] + t.rad; // 27.75, below the cylinder's eroded top 27.8
    let dist = |x: f64, y: f64, z: f64| -> f64 {
        if t.contains(y, z) && i.contains(x, z) {
            return 0.0;
        }
        let mut best = f64::MAX;
        let (ty, tz) = t.project(y, z);
        if i.contains(x, tz) {
            best = best.min(det::hypot(y - ty, z - tz));
        }
        let (ix, iz) = i.project(x, z);
        if t.contains(y, iz) {
            best = best.min(det::hypot(x - ix, z - iz));
        }
        if best < f64::MAX {
            return best;
        }
        // else the nearest centre is on the spine, where both eroded sides meet: z up to the
        // top on (i.side(z), t.side(z), z), then along y at the top
        let d2 = |s: f64| (x - i.side(s)).powi(2) + (y - t.side(s)).powi(2) + (z - s).powi(2);
        let (mut lo, mut hi) = (-50.0, top);
        for _ in 0..100 {
            let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if d2(m1) < d2(m2) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        let along = (x - i.side(top)).powi(2) + (y - y.max(t.c[0])).powi(2) + (z - top).powi(2);
        d2(0.5 * (lo + hi)).min(along).sqrt()
    };
    // how far in from the body's side along x the band reaches at (y, z)
    let removed = |y: f64, z: f64| -> f64 {
        if !trough.contains(y, z) {
            return 0.0;
        }
        let from = inner.side(z) + 1e-13;
        if dist(from, y, z) <= r {
            return 0.0;
        }
        let (mut lo, mut hi) = (from, inner.c[0] + 3.0 * r);
        for _ in 0..64 {
            let m = 0.5 * (lo + hi);
            if dist(m, y, z) > r {
                lo = m;
            } else {
                hi = m;
            }
        }
        0.5 * (lo + hi) - from
    };
    // tanh-sinh nodes on [-1, 1]
    let nodes: Vec<(f64, f64)> = (-n..=n)
        .map(|j| {
            let k = f64::from(j) * h;
            let s = 0.5 * PI * k.sinh();
            (s.tanh(), 0.5 * PI * h * k.cosh() / s.cosh().powi(2))
        })
        .collect();
    let integrate = |a: f64, b: f64, f: &dyn Fn(f64) -> f64| -> f64 {
        nodes
            .iter()
            .map(|&(x, w)| w * f(0.5 * (b - a) * x + 0.5 * (a + b)))
            .sum::<f64>()
            * 0.5
            * (b - a)
    };
    let (z0, z1) = (inner.c[1] - r, trough.c[1] + trough.rad);
    // a slice's integral over z, broken where its band starts or ends and at the tangent lines
    let slice = |y: f64| -> f64 {
        let reaches = |z: f64| removed(y, z) > 0.0;
        let mut breaks = vec![z0, z1, inner.c[1], trough.c[1], top, i.c[1] + i.rad];
        let at = |s: i32| z0 + (z1 - z0) * f64::from(s) / f64::from(steps);
        for s in 0..steps {
            let (a, b) = (at(s), at(s + 1));
            if reaches(a) != reaches(b) {
                let (mut lo, mut hi) = (a, b);
                for _ in 0..60 {
                    let m = 0.5 * (lo + hi);
                    if reaches(m) == reaches(a) {
                        lo = m;
                    } else {
                        hi = m;
                    }
                }
                breaks.push(0.5 * (lo + hi));
            }
        }
        breaks.retain(|&b| (z0..=z1).contains(&b));
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        breaks
            .windows(2)
            .map(|w| integrate(w[0], w[1], &|z| removed(y, z)))
            .sum()
    };
    let ys = [10.0, 12.2, 12.2, 12.4, 12.4 + r];
    let middle: f64 = ys
        .windows(2)
        .filter(|w| w[1] > w[0])
        .map(|w| integrate(w[0], w[1], &slice))
        .sum();
    let wall = (1.0 - PI / 4.0) * r * r * z0;
    let floor = slice(12.4 + r + 1.0) * (40.0 - (12.4 + r));
    wall + middle + floor
}

/// #29160: the same where the edge's wall goes on past the touch point and the taller wall
/// leaves it inwards (a boss flush with the wall it stands over), at both ends of the flush
/// stretch in one call.
///
/// The body: a plate 2 tall whose wall y = 0 runs from x = 17 to x = 43 and goes on at both
/// ends on arcs of radius 30 (centres (17, 30) and (43, 30)) to the walls x = -13 and x = 73,
/// closed at y = 50; on it a boss to z = 5, the rectangle x 10..50, y 0..20 with its two
/// corners on y = 0 rounded at radius 10 (centres (20, 10) and (40, 10)). The boss's wall is
/// flush with the plate's from x = 20 to x = 40 and leaves it inwards at (20, 0) and (40, 0);
/// the plate's top between the two walls is 0.05 s^2 wide at s from a touch point, so the
/// contact line of a round of radius 1 comes out from under the boss 4.47 from it, and the
/// straight edge ends 3 from it. It was refused as running into the material.
///
/// The removed volume, with h(d) = r - sqrt(2 r d - d^2) the height the round takes off at d
/// in from the edge: along x = -13 (20 long, clear of the boss) (1 - pi / 4) r^2 a unit
/// length; over the arc, about its centre c at rho = 30 - d, the band outside the boss ends
/// where the ray along e = (cos phi, sin phi) enters the corner's circle about q = (20, 10),
/// at rho = -A + sqrt(A^2 - |c - q|^2 + 100), A = (c - q).e, and that part is the integral
/// over phi of the integral of h(x) (30 - x) from 0 to there; along the straight edge the
/// band ends at 10 - sqrt(100 - (20 - x)^2).
#[test]
fn a_round_under_a_boss_flush_with_its_wall_ends_on_the_boss_at_both_ends() {
    all_fixes();
    let (r, big, rc, top) = (1.0_f64, 30.0_f64, 10.0_f64, 2.0);
    let i_sqrt = |y: f64| {
        let q = (r * r - y * y).max(0.0).sqrt();
        0.5 * (y * q + r * r * (y / r).clamp(-1.0, 1.0).asin())
    };
    // the integral of h(x) (big - x) from 0 to d is f(r) - f(r - d) with y = r - x; that of h
    // is g(r) - g(r - d)
    let f = |y: f64| {
        let q = (r * r - y * y).max(0.0).sqrt();
        r * ((big - r) * y + y * y / 2.0) - (big - r) * i_sqrt(y) + q * q * q / 3.0
    };
    let g = |y: f64| r * y - i_sqrt(y);
    let simpson = |from: f64, to: f64, steps: u32, h: &dyn Fn(f64) -> f64| {
        let mut sum = 0.0;
        for i in 0..=steps {
            let t = from + (to - from) * f64::from(i) / f64::from(steps);
            let weight = if i == 0 || i == steps {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            sum += weight * h(t);
        }
        (to - from).abs() / f64::from(steps) / 3.0 * sum
    };
    let (c, q) = ([17.0_f64, 30.0_f64], [20.0_f64, 10.0_f64]);
    let apart = (c[0] - q[0]).powi(2) + (c[1] - q[1]).powi(2);
    let over_arc = simpson(PI, 1.5 * PI, 20000, &|phi| {
        let along = (c[0] - q[0]) * phi.cos() + (c[1] - q[1]) * phi.sin();
        let disc = along * along - (apart - rc * rc);
        let d = if disc <= 0.0 {
            r
        } else {
            (big - (-along + disc.sqrt())).clamp(0.0, r)
        };
        f(r) - f(r - d)
    });
    let along_wall = simpson(17.0, 20.0, 20000, &|x| {
        let d = (rc - (rc * rc - (20.0 - x).powi(2)).max(0.0).sqrt()).clamp(0.0, r);
        g(r) - g(r - d)
    });
    let one_side = (1.0 - PI / 4.0) * r * r * 20.0 + over_arc + along_wall;

    // one end alone (the other side of the flush stretch stays sharp), then both
    for sides in [&[18.5][..], &[18.5, 41.5][..]] {
        let body = plate_under_a_flush_boss();
        let before = volume(&body);
        let mut picked = Vec::new();
        for &x in sides {
            let on_wall = edge_at(&body, [x, 0.0, top]);
            let chain = tangent_chain(&body, None, &[on_wall], &[], PI / 360.0).unwrap();
            assert_eq!(chain.members.len(), 3, "{:?}", chain.members);
            picked.extend(chain.members);
        }
        let made = blend(&body, Blend::Round, &picked, &[r], &[], Corners::Filled).unwrap();
        assert_eq!(made.dropped, vec![false; picked.len()]);
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);
        // each side: the three edges' rounds, the straight edge's in two faces
        assert_eq!(made.made.len(), 4 * sides.len());
        let removed = before - volume(&body);
        let expected = one_side * f64::from(u8::try_from(sides.len()).unwrap());
        assert!(
            (removed - expected).abs() < 1e-6,
            "{removed} against {expected}"
        );
    }
}

/// The body of [`a_round_under_a_boss_flush_with_its_wall_ends_on_the_boss_at_both_ends`].
fn plate_under_a_flush_boss() -> Body {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let arc = |c: [f64; 2], radius: f64, start: f64, end: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    };
    let up = |profile: &[Curve], height: f64| {
        extrude(
            profile,
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let plate = up(
        &[
            line([17.0, 0.0], [43.0, 0.0]),
            arc([43.0, 30.0], 30.0, -PI / 2.0, 0.0),
            line([73.0, 30.0], [73.0, 50.0]),
            line([73.0, 50.0], [-13.0, 50.0]),
            line([-13.0, 50.0], [-13.0, 30.0]),
            arc([17.0, 30.0], 30.0, PI, 1.5 * PI),
        ],
        2.0,
    );
    let boss = up(
        &[
            line([20.0, 0.0], [40.0, 0.0]),
            arc([40.0, 10.0], 10.0, -PI / 2.0, 0.0),
            line([50.0, 10.0], [50.0, 20.0]),
            line([50.0, 20.0], [10.0, 20.0]),
            line([10.0, 20.0], [10.0, 10.0]),
            arc([20.0, 10.0], 10.0, PI, 1.5 * PI),
        ],
        5.0,
    );
    boolean(plate, boss, BooleanOp::Union).unwrap().unwrap()
}

/// The body of [`a_round_whose_contact_line_stays_under_the_taller_wall_past_the_last_edge_ends_on_it`]
/// and the kernel case `24512-round-arm-rim-runs-under-a-taller-cylinder-past-its-arc`: a
/// cylinder of radius 42 about the z axis, 5 tall, with an arm 2 tall along +x (to x = 60)
/// whose side walls y = +-39 join the cylinder on concave arcs of radius 10. With the upper
/// arc's centre and its touch point on the cylinder.
fn arm_under_a_taller_cylinder() -> (Body, [f64; 2], [f64; 2]) {
    let made = arm_under_a_cylinder_proud_by(0.0);
    // bottom, arm's top, cylinder's top, its wall, two arcs, two side walls, the arm's end
    assert_eq!(made.0.counts().unwrap()[0], 9);
    made
}

/// [`arm_under_a_taller_cylinder`] with the cylinder's radius `proud` more than the arm's back
/// arc: a few microns proud (or shy), the cylinder's wall misses the vertex where the arm's arc
/// touches it by that much, as walls drawn in separate sketches miss theirs.
fn arm_under_a_cylinder_proud_by(proud: f64) -> (Body, [f64; 2], [f64; 2]) {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    let (r_big, rc, half, len, top, tall) = (42.0_f64, 10.0_f64, 39.0_f64, 60.0, 2.0, 5.0);
    let ax = ((r_big + rc).powi(2) - (half + rc).powi(2)).sqrt();
    let centre = [ax, half + rc];
    let touch = [
        centre[0] * r_big / (r_big + rc),
        centre[1] * r_big / (r_big + rc),
    ];
    let at = |c: [f64; 2], p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    // clockwise about `c` from angle `from` down to `to`
    let clockwise = |c: [f64; 2], from: f64, to: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, -1.0],
        reference: [1.0, 0.0, 0.0],
        radius: rc,
        start: -from,
        end: -to,
    };
    let (low_touch, low_centre) = ([touch[0], -touch[1]], [centre[0], -centre[1]]);
    let profile = vec![
        clockwise(low_centre, at(low_centre, low_touch), PI / 2.0),
        line([centre[0], -half], [len, -half]),
        line([len, -half], [len, half]),
        line([len, half], [centre[0], half]),
        clockwise(centre, -PI / 2.0, at(centre, touch)),
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r_big,
            start: at([0.0; 2], touch),
            end: at([0.0; 2], low_touch) + 2.0 * PI,
        },
    ];
    let arm = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        top,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let cylinder = make_cylinder([0.0; 3], r_big + proud, tall).unwrap();
    let body = boolean(arm, cylinder, BooleanOp::Union).unwrap().unwrap();
    (body, centre, touch)
}

/// [`arm_under_a_taller_cylinder`] with the taller wall turning at the touch point: its outline
/// is the circle of radius 42 ahead of the touch point (over the arm) and, behind it, an arc of
/// radius 30 tangent to that circle there, so the touch point is a vertex of the wall's outline
/// and the wall is two faces meeting along an upright edge through it, as where a part's walls
/// are drawn from arcs that meet at the touch point. A line closes the outline 110 degrees on.
/// The arm's outline follows the wall's behind its touch point, so the arm's top still narrows
/// to a point there.
fn arm_under_a_wall_turning_at_the_touch_point() -> (Body, [f64; 2], [f64; 2]) {
    use solidcore_ops::{boolean::boolean, BooleanOp};

    let (r_big, rc, half, len, top, tall, turned) =
        (42.0_f64, 10.0_f64, 39.0_f64, 60.0, 2.0, 5.0, 30.0_f64);
    let ax = ((r_big + rc).powi(2) - (half + rc).powi(2)).sqrt();
    let centre = [ax, half + rc];
    let touch = [
        centre[0] * r_big / (r_big + rc),
        centre[1] * r_big / (r_big + rc),
    ];
    let at = |c: [f64; 2], p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    let from = at([0.0; 2], touch);
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    // counter-clockwise about `c`, radius `radius`, from angle `start` to `end`
    let anticlockwise = |c: [f64; 2], radius: f64, start: f64, end: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    };
    // clockwise about `c` from angle `from` down to `to`
    let clockwise = |c: [f64; 2], from: f64, to: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, -1.0],
        reference: [1.0, 0.0, 0.0],
        radius: rc,
        start: -from,
        end: -to,
    };
    // behind the touch point: the arc of radius 30 on to `behind`, the line to `back` on the
    // circle, 110 degrees on from the touch point
    let inner = [
        touch[0] * (r_big - turned) / r_big,
        touch[1] * (r_big - turned) / r_big,
    ];
    let bend = 80.0_f64.to_radians();
    let behind = [
        inner[0] + turned * (from + bend).cos(),
        inner[1] + turned * (from + bend).sin(),
    ];
    let back_at = from + 110.0_f64.to_radians();
    let back = [r_big * back_at.cos(), r_big * back_at.sin()];
    let wall = extrude(
        &[
            anticlockwise([0.0; 2], r_big, back_at, from + 2.0 * PI),
            anticlockwise(inner, turned, from, from + bend),
            line(behind, back),
        ],
        [0.0, 0.0, 1.0],
        tall,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let (low_touch, low_centre) = ([touch[0], -touch[1]], [centre[0], -centre[1]]);
    let arm = extrude(
        &[
            clockwise(low_centre, at(low_centre, low_touch), PI / 2.0),
            line([centre[0], -half], [len, -half]),
            line([len, -half], [len, half]),
            line([len, half], [centre[0], half]),
            clockwise(centre, -PI / 2.0, at(centre, touch)),
            anticlockwise(inner, turned, from, from + bend),
            line(behind, back),
            anticlockwise([0.0; 2], r_big, back_at, at([0.0; 2], low_touch) + 2.0 * PI),
        ],
        [0.0, 0.0, 1.0],
        top,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let body = boolean(arm, wall, BooleanOp::Union).unwrap().unwrap();
    (body, centre, touch)
}

fn assert_no_crossed_planar_face_loops(body: &Body) {
    let (rec, _) = body.to_record().unwrap();
    let tol = 1e-5;
    let side = |a: (f64, f64), b: (f64, f64), q: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len <= tol {
            0.0
        } else {
            (dx * (q.1 - a.1) - dy * (q.0 - a.0)) / len
        }
    };
    let cross = |s: &((f64, f64), (f64, f64)), t: &((f64, f64), (f64, f64))| {
        let (d1, d2) = (side(s.0, s.1, t.0), side(s.0, s.1, t.1));
        let (d3, d4) = (side(t.0, t.1, s.0), side(t.0, t.1, s.1));
        ((d1 > tol && d2 < -tol) || (d1 < -tol && d2 > tol))
            && ((d3 > tol && d4 < -tol) || (d3 < -tol && d4 > tol))
    };
    for (fi, f) in rec.faces.iter().enumerate() {
        let solidcore_record::brep::Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = &f.surface
        else {
            continue;
        };
        let flat = |pt: [f64; 3]| {
            let d = [pt[0] - origin[0], pt[1] - origin[1], pt[2] - origin[2]];
            (
                d[0] * u_axis[0] + d[1] * u_axis[1] + d[2] * u_axis[2],
                d[0] * v_axis[0] + d[1] * v_axis[1] + d[2] * v_axis[2],
            )
        };
        let mut segs = Vec::new();
        for l in &f.loops {
            if let solidcore_record::brep::Loop::Edges { edges } = l {
                for eu in edges {
                    let e = &rec.edges[eu.edge as usize];
                    let p0 = rec.vertices[e.vertices[0] as usize].point;
                    let p1 = rec.vertices[e.vertices[1] as usize].point;
                    segs.push((flat(p0), flat(p1)));
                }
            }
        }
        for i in 0..segs.len() {
            for j in (i + 1)..segs.len() {
                assert!(
                    !cross(&segs[i], &segs[j]),
                    "planar face {fi} loop self-intersects: {:?} vs {:?}",
                    segs[i],
                    segs[j]
                );
            }
        }
    }
}

fn make_sloped_step_part(mirror_x: bool) -> Body {
    let web = make_box([0.0, 0.0, -100.0], [20.0, 60.0, 100.0]).unwrap();
    let x0 = if mirror_x { 20.0 } else { 0.0 };
    let dir = if mirror_x {
        [-1.0, 0.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let pts = [
        [x0, 0.0, 0.0],
        [x0, -80.0, -60.0],
        [x0, -80.0, -100.0],
        [x0, 0.0, -100.0],
    ];
    let profile: Vec<Curve> = (0..pts.len())
        .map(|i| Curve::Line {
            start: pts[i],
            end: pts[(i + 1) % pts.len()],
        })
        .collect();
    let cheek = extrude(&profile, dir, 16.0, 0.0, DraftCorner::default(), true).unwrap();
    solidcore_ops::boolean::boolean(web, cheek, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

#[test]
fn smooth_end_across_sloped_step_builds_without_crossed_faces() {
    all_fixes();
    for mirror_x in [false, true] {
        let part = make_sloped_step_part(mirror_x);
        let base_vol = volume(&part);
        let x_mid = if mirror_x { 12.0 } else { 8.0 };
        let e1 = edge_at(&part, [x_mid, 0.0, 0.0]);
        for r in [5.0, 15.0] {
            let b = part.copy().unwrap();
            blend(&b, Blend::Round, &[e1], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("mirror_x={mirror_x} r={r}: {e:?}"));
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "mirror_x={mirror_x} r={r}"
            );
            assert_eq!(
                b.counts().unwrap(),
                [11, 26, 17],
                "mirror_x={mirror_x} r={r}"
            );
            assert!(volume(&b) < base_vol, "mirror_x={mirror_x} r={r}");
            assert_no_crossed_planar_face_loops(&b);
        }
    }
}

#[test]
fn adjacent_rounds_at_four_edge_step_corner_refuse_as_corner_unsupported() {
    all_fixes();
    let part = make_sloped_step_part(false);
    let e1 = edge_at(&part, [8.0, 0.0, 0.0]);
    let e2 = edge_at(&part, [18.0, 0.0, 0.0]);
    for r in [3.0, 5.0, 15.0] {
        let b = part.copy().unwrap();
        let err = blend(&b, Blend::Round, &[e1, e2], &[r, r], &[], Corners::Filled).unwrap_err();
        match err {
            Error::CornerUnsupported {
                why: Some(why),
                at: Some(at),
            } => {
                assert!(
                    why.contains("two rounds side by side round a vertex of four edges would meet in a step there"),
                    "r={r}: unexpected reason: {why}"
                );
                assert!(
                    (at[0] - 16.0).abs() < 1e-6 && at[1].abs() < 1e-6 && at[2].abs() < 1e-6,
                    "r={r}: unexpected location: {at:?}"
                );
            }
            other => panic!("r={r}: expected CornerUnsupported, got {other:?}"),
        }
    }
}

/// SolidCraft #24772: a slot cut into a ring using an intersection with a wide planar slab
/// (±2000 or asymmetric [-500, 3500]) tilted at 60° produces exact-class fillets supported by
/// that wide plane. Re-importing the filleted body through its record must keep the plane's
/// exact placement so `adopt_definitions` / `check_exact_net` certifies every face without
/// corner-derivation drift.
#[test]
fn fillet_on_slot_cut_by_wide_planar_sheet_reimports_and_certifies() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::sweep::{extrude, revolve, DraftCorner};
    use solidcore_ops::BooleanOp;

    all_fixes();
    let x_dir = [0.0, 0.0, -1.0];
    let y_dir = [-0.866_025_403_784_438_6, 0.500_000_000_000_000_1, 0.0];
    // normal = x_dir x y_dir
    let normal = [0.500_000_000_000_000_1, 0.866_025_403_784_438_6, 0.0];
    let pt_on = |u: f64, v: f64, w: f64| -> [f64; 3] {
        [
            u * x_dir[0] + v * y_dir[0] + w * normal[0],
            u * x_dir[1] + v * y_dir[1] + w * normal[1],
            u * x_dir[2] + v * y_dir[2] + w * normal[2],
        ]
    };
    // Profile rotated -90° about +Z so a +180° revolve is symmetric about `y_dir`.
    let pt_rot = |u: f64, v: f64| -> [f64; 3] {
        [
            u * x_dir[0] + v * normal[0],
            u * x_dir[1] + v * normal[1],
            u * x_dir[2] + v * normal[2],
        ]
    };
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let poly = |pts: &[[f64; 3]]| -> Vec<Curve> {
        pts.iter()
            .enumerate()
            .map(|(i, &p)| line(p, pts[(i + 1) % pts.len()]))
            .collect()
    };

    for (label, lo, hi) in [
        ("symmetric_2000", -2000.0, 2000.0),
        ("asymmetric_2000", -200.0, 2000.0),
    ] {
        let ring_prof = poly(&[
            pt_on(15.0, 18.0, 0.0),
            pt_on(30.0, 18.0, 0.0),
            pt_on(30.0, 25.0, 0.0),
            pt_on(15.0, 25.0, 0.0),
        ]);
        let ring = revolve(&ring_prof, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();

        let slot_prof = poly(&[
            pt_rot(19.0, 25.0),
            pt_rot(26.0, 25.0),
            pt_rot(26.0, 23.0),
            pt_rot(21.0, 23.0),
        ]);
        let s_turn = revolve(&slot_prof, [0.0; 3], [0.0, 0.0, 1.0], PI, true).unwrap();

        let rect = poly(&[
            pt_on(lo, lo, -3.0),
            pt_on(hi, lo, -3.0),
            pt_on(hi, hi, -3.0),
            pt_on(lo, hi, -3.0),
        ]);
        let slab = extrude(&rect, normal, 6.0, 0.0, DraftCorner::Round, true).unwrap();
        let slot = boolean(s_turn, slab, BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let part = boolean(ring, slot, BooleanOp::Subtract).unwrap().unwrap();

        let picks = [
            [-22.121_301_459_168_087, 9.307_637_737_137_805, -26.0],
            [
                -22.121_301_459_168_087,
                9.307_637_737_137_805,
                -20.000_331_283_678_435,
            ],
            [
                -19.121_301_459_168_087,
                14.503_790_159_844_437,
                -20.000_331_283_678_435,
            ],
            [-19.121_301_459_168_087, 14.503_790_159_844_437, -26.0],
        ];
        let mut edges = Vec::new();
        for p in picks {
            let e = nearest_edge(&part, p);
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
        assert_eq!(edges.len(), 4, "{label}: expected 4 distinct slot edges");
        let radii = vec![0.5; edges.len()];
        blend(&part, Blend::Round, &edges, &radii, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: fillet failed: {e}"));

        let (record, _) = part
            .to_record()
            .unwrap_or_else(|e| panic!("{label}: to_record failed: {e}"));
        let (reloaded, _) = Body::from_record(&record, true)
            .unwrap_or_else(|e| panic!("{label}: re-import failed: {e}"));
        let rep = reloaded.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{label}: reloaded body invalid: {rep}");
        let v = reloaded.volume(1e-8).unwrap();
        assert!(
            rel(v, 14_112.683_576_307) < 1e-9,
            "{label}: volume {v} vs expected 14112.683576307"
        );
    }
}

/// SolidCraft #2797: a 170° revolved frustum (inner cylinder r = 20, outer cone from r = 24 at
/// z = 0 to r = 26 at z = 10) has a straight plane-cone edge at 170°. Asymmetric two-distance
/// chamfers (1.0 × 0.1, 1.0 × 0.2) and steep distance+angle chamfers (1.0 × 10°) produce a
/// rational ruled chamfer surface whose rail weights differ ~23-fold; `surface_plane_curve` must
/// halve its step when the initial linear UV predictor overshoots `v ∈ [0, 1]` instead of
/// failing with `PlaneCurveLeavesDomain`.
#[test]
fn two_distance_and_angle_chamfers_on_revolved_plane_cone_edge() {
    use solidcore_ops::sweep::revolve;

    all_fixes();
    let make_part = || {
        let profile = [
            Curve::Line {
                start: [20.0, 0.0, 0.0],
                end: [24.0, 0.0, 0.0],
            },
            Curve::Line {
                start: [24.0, 0.0, 0.0],
                end: [26.0, 0.0, 10.0],
            },
            Curve::Line {
                start: [26.0, 0.0, 10.0],
                end: [20.0, 0.0, 10.0],
            },
            Curve::Line {
                start: [20.0, 0.0, 10.0],
                end: [20.0, 0.0, 0.0],
            },
        ];
        revolve(
            &profile,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            170.0_f64.to_radians(),
            true,
        )
        .unwrap()
    };

    let base = make_part();
    let v_base = base.volume(1e-8).unwrap();
    // Analytic volume of a 170° frustum with r_in = 20, r_out: 24 -> 26, h = 10:
    //   V = (170/360) * pi * 10 * ((24^2 + 24*26 + 26^2)/3 - 20^2)
    let v_expected = (170.0 / 360.0)
        * PI
        * 10.0
        * ((24.0 * 24.0 + 24.0 * 26.0 + 26.0 * 26.0) / 3.0 - 20.0 * 20.0);
    assert!(
        rel(v_base, v_expected) < 1e-6,
        "base volume {v_base} vs analytic {v_expected}"
    );

    let theta = 170.0_f64.to_radians();
    let edge_mid = [25.0 * theta.cos(), 25.0 * theta.sin(), 5.0];
    let edge_len = (10.0_f64 * 10.0 + 2.0 * 2.0).sqrt();

    // The outer cone's outward normal tilts slightly toward -Z (-2/sqrt(104)), while the
    // meridional end plane's normal lies in the XY plane (z = 0). Thus `facing = +Z` assigns
    // `d1` to the flat end plane and `d2` to the cone; `facing = -Z` assigns `d1` to the cone
    // and `d2` to the flat end plane.
    let cases = [
        // (label, d1, second, facing, d_plane, d_cone)
        (
            "two_dist_1.0_0.1_plane_first",
            1.0,
            ChamferSecond::Distance(0.1),
            [0.0, 0.0, 1.0],
            1.0,
            0.1,
        ),
        (
            "two_dist_1.0_0.2_plane_first",
            1.0,
            ChamferSecond::Distance(0.2),
            [0.0, 0.0, 1.0],
            1.0,
            0.2,
        ),
        (
            "two_dist_0.1_1.0_plane_first",
            0.1,
            ChamferSecond::Distance(1.0),
            [0.0, 0.0, 1.0],
            0.1,
            1.0,
        ),
        (
            "two_dist_1.0_0.5_plane_first",
            1.0,
            ChamferSecond::Distance(0.5),
            [0.0, 0.0, 1.0],
            1.0,
            0.5,
        ),
        (
            "dist_angle_1.0_10deg_plane_first",
            1.0,
            ChamferSecond::Angle(10.0_f64.to_radians()),
            [0.0, 0.0, 1.0],
            1.0,
            10.0_f64.to_radians().tan(),
        ),
        (
            "dist_angle_1.0_30deg_plane_first",
            1.0,
            ChamferSecond::Angle(30.0_f64.to_radians()),
            [0.0, 0.0, 1.0],
            1.0,
            30.0_f64.to_radians().tan(),
        ),
        (
            "two_dist_1.0_0.1_cone_first",
            1.0,
            ChamferSecond::Distance(0.1),
            [0.0, 0.0, -1.0],
            0.1,
            1.0,
        ),
        (
            "dist_angle_1.0_10deg_cone_first",
            1.0,
            ChamferSecond::Angle(10.0_f64.to_radians()),
            [0.0, 0.0, -1.0],
            10.0_f64.to_radians().tan(),
            1.0,
        ),
    ];

    for (label, d1, second, facing, d_plane, d_cone) in cases {
        let part = make_part();
        let edge = nearest_edge(&part, edge_mid);
        chamfer_sides_facing(&part, &[edge], d1, second, facing)
            .unwrap_or_else(|e| panic!("{label}: chamfer failed: {e:?}"));
        let rep = part.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{label}: invalid body: {rep}");
        assert!(part.is_manifold_solid().unwrap(), "{label}: not manifold");
        let (record, _) = part.to_record().unwrap();
        assert_eq!(
            record.faces.len(),
            7,
            "{label}: expected 6 base faces + 1 chamfer face"
        );
        let removed = v_base - part.volume(1e-8).unwrap();
        // The cone meets the meridional end plane at 90° everywhere along the straight generator.
        // Offset-plane setback along the flat end is ~ d_plane + d_cone^2 / (2 R) (R in [24, 26]).
        let nominal = 0.5 * d_cone * (d_plane + d_cone * d_cone / (2.0 * 25.0)) * edge_len;
        assert!(
            removed > 0.85 * nominal && removed < 1.15 * nominal,
            "{label}: removed volume {removed} outside [0.85, 1.15] * {nominal}"
        );
    }
}

/// SolidCraft #25576 (the case #19679 left): a sphere r 2 cut flat at z = 1.2 (its rim a circle
/// r 1.6), a notch r 0.19 from z = -0.4 up through the rim, its axis at 1.6 (cos a, sin a), then
/// R0.22 on the rim (its smooth chain: every edge it is split into) and on the notch's edge on the flat, the notch
/// built as SolidCraft's cylinder is (its circle from 0.6131 rad). Before the notch the body is a solid of
/// revolution about z, so where the notch lies along the rim cannot change the result: turned
/// by t about z, the part is the first one turned by t. At a = 6.805 degrees the notch's side
/// lies beside the sphere's seam meridian and the round failed ("failure to calculate
/// intersection of fillet surface with side face"); 20 and 45 degrees further on it built, both
/// to 29.823861188 (0.53.0 and main 23ccfa4da2). All three build valid, to that volume and to
/// each other's; and the one beside the seam, its sphere's seam left turned, takes a cut after it.
#[test]
#[allow(clippy::disallowed_methods)] // the test's turn of the picks, not ops geometry
fn a_cut_sphere_s_rim_rounded_past_a_notch_beside_its_seam_builds_as_turned_elsewhere() {
    all_fixes();
    // the notch as SolidCraft's `solid.cylinder` makes it: its circle from SEAM_ANGLE
    // (0.6131 rad) about +z, extruded up
    let notch = |axis: [f64; 2]| {
        let circle = Curve::Arc {
            center: [axis[0], axis[1], -0.4],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 0.19,
            start: 0.6131,
            end: 0.6131 + 2.0 * PI,
        };
        extrude(
            &[circle],
            [0.0, 0.0, 1.0],
            1.6,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let mut volumes = Vec::new();
    for turn in [20.0_f64, 45.0, 0.0] {
        // the issue's own coordinates at no turn, the same turned about z otherwise
        let (c, s) = if turn == 0.0 {
            (1.0, 0.0)
        } else {
            let t = turn.to_radians();
            (det::cos(t), det::sin(t))
        };
        let at = |[x, y]: [f64; 2]| [c * x - s * y, s * x + c * y];
        let axis = at([1.588_729_631_161_595, 0.189_573_624_402_610_83]);
        let pick = at([1.400_067_987_461_155_7, 0.167_061_756_504_800_82]);
        let sphere = solidcore_ops::make_sphere([0.0; 3], 2.0).unwrap();
        let cut = solidcore_ops::boolean::boolean(
            sphere,
            make_box([-3.0, -3.0, 1.2], [6.0, 6.0, 2.0]).unwrap(),
            solidcore_ops::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let part =
            solidcore_ops::boolean::boolean(cut, notch(axis), solidcore_ops::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        // the issue's two picks, the rim's and the notch's edge on the flat, each with its smooth
        // chain, as SolidCraft's fillet takes them: the rim is split where the sphere's seam
        // crosses it (into a piece 0.00002 long beside the notch, before the turn)
        let rim = at([0.0, -1.6]);
        let picks = [
            edge_at(&part, [rim[0], rim[1], 1.2]),
            edge_at(&part, [pick[0], pick[1], 1.2]),
        ];
        let edges = tangent_chain(&part, None, &picks, &[], PI / 90.0)
            .unwrap()
            .members;
        blend(&part, Blend::Round, &edges, &[0.22], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("turned {turn}: {e:?}"));
        assert!(
            part.check(CheckLevel::All).unwrap().is_valid(),
            "turned {turn}"
        );
        let v = volume(&part);
        assert!((v - 29.823_861_188).abs() < 1e-6, "turned {turn}: {v}");
        volumes.push(v);
        // beside the seam the sphere's seam is left turned into the notch's gap: the body takes
        // the next operation as any other, here a unit cube cut from its middle (wholly inside
        // it, so it takes off exactly 1)
        if turn == 0.0 {
            let cube = make_box([-0.5, -0.5, -0.5], [1.0, 1.0, 1.0]).unwrap();
            let cut =
                solidcore_ops::boolean::boolean(part, cube, solidcore_ops::BooleanOp::Subtract)
                    .unwrap()
                    .unwrap();
            assert!(cut.check(CheckLevel::All).unwrap().is_valid());
            assert!((volume(&cut) - (v - 1.0)).abs() < 1e-6, "{}", volume(&cut));
        }
    }
    for v in &volumes {
        assert!(rel(*v, volumes[0]) < 1e-9, "{volumes:?}");
    }
}

/// SolidCraft #25576's cones (stress-corpus S2989 and ten more): a frustum r 2 at z = 0 to r 1 at
/// z = 3, a notch r 0.12 from z = 2 up through the top's rim, its axis at (cos a, sin a), then
/// R0.1 on the rim (its smooth chain) and on the notch's edge on the top, the notch built as
/// SolidCraft's cylinder is (its circle from 0.6131 rad). At a = 6.877 degrees the notch reaches
/// 0.00027 across the cone's seam (y = 0): the end of the notch edge's round on the cone runs
/// across the seam, traced in two pieces that the seam's join refused to prove one curve, since
/// the round's surface of revolution had no normal cone ("failure to calculate intersection of
/// fillet surface with side face"); 20 and 45 degrees further on it built. The frustum is a
/// solid of revolution about z, so turned by t the part is the first one turned by t: all three
/// build valid, to each other's volume.
///
/// Hand-worked: the frustum is pi h (R^2 + R r + r^2) / 3 = 7 pi; the notch takes from it the
/// cylinder r 0.12 about the axis at distance 1 for z in [2, 2.64] (the cone's radius 2 - z/3 is
/// 1.12 there), and above that the lens of the notch's disc with the cone's, 0.041661962815
/// over [2, 3] by quadrature: 21.949486612313 before the round. The round takes off about its
/// section r^2 (cot(t/2) - (pi - t)/2) along the rim, t = 90 + atan(1/3) degrees between the
/// top and the side (0.000962363), times the rim's arc left by the notch (2 pi - 2 asin(0.06)),
/// and (1 - pi/4) r^2 along the notch's edge on the top (0.12 * 2 acos(0.06)): 0.0067093, the
/// corners where they meet not counted; the built round takes off 0.0065991.
#[test]
#[allow(clippy::disallowed_methods)] // the test's turn of the picks, not ops geometry
fn a_cones_rim_rounded_past_a_notch_beside_its_seam_builds_as_turned_elsewhere() {
    all_fixes();
    let notch = |axis: [f64; 2]| {
        let circle = Curve::Arc {
            center: [axis[0], axis[1], 2.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 0.12,
            start: 0.6131,
            end: 0.6131 + 2.0 * PI,
        };
        extrude(
            &[circle],
            [0.0, 0.0, 1.0],
            1.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let before = 7.0 * PI - 0.041_661_962_815;
    let mut volumes = Vec::new();
    for turn in [20.0_f64, 45.0, 0.0] {
        // S2989's own coordinates at no turn, the same turned about z otherwise
        let (c, s) = if turn == 0.0 {
            (1.0, 0.0)
        } else {
            let t = turn.to_radians();
            (det::cos(t), det::sin(t))
        };
        let at = |[x, y]: [f64; 2]| [c * x - s * y, s * x + c * y];
        let axis = at([0.992_806_241_411_158_9, 0.119_732_063_437_692_67]);
        let pick = at([0.873_669_492_441_819_9, 0.105_364_215_825_169_55]);
        let part = solidcore_ops::boolean::boolean(
            make_cone([0.0; 3], 2.0, 1.0, 3.0).unwrap(),
            notch(axis),
            solidcore_ops::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        assert!(
            (volume(&part) - before).abs() < 1e-9,
            "turned {turn}: {}",
            volume(&part)
        );
        let rim = at([0.0, -1.0]);
        let picks = [
            edge_at(&part, [rim[0], rim[1], 3.0]),
            edge_at(&part, [pick[0], pick[1], 3.0]),
        ];
        let edges = tangent_chain(&part, None, &picks, &[], PI / 90.0)
            .unwrap()
            .members;
        blend(&part, Blend::Round, &edges, &[0.1], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("turned {turn}: {e:?}"));
        assert!(
            part.check(CheckLevel::All).unwrap().is_valid(),
            "turned {turn}"
        );
        assert!(part.is_manifold_solid().unwrap(), "turned {turn}");
        let v = volume(&part);
        let taken = before - v;
        assert!(
            taken > 0.95 * 0.006_709_3 && taken < 1.05 * 0.006_709_3,
            "turned {turn}: the round takes off {taken}"
        );
        volumes.push(v);
    }
    for v in &volumes {
        assert!(rel(*v, volumes[0]) < 1e-9, "{volumes:?}");
    }
}

/// SolidCraft #27122 (stress-corpus S7545), the cones above past the notch's radius: the same
/// frustum and Ø0.24 notch, the rim and the notch's edge on the top rounded R0.05 to R0.2. With
/// the notch beside the cone's seam, R0.13 to R0.16 failed ("Unable to map new Fillet Edge
/// back to Edge in Target Brep"): the notch edge's round ends on the cone across its seam, and
/// that end curve's trace stopped at the seam 0.0033 (R0.14) from the rim round's rail end,
/// within the trace's end allowance (100 times the tolerance), so it was taken whole and its
/// edge ended short of its vertex, matching no edge of the stitched fillet. At R0.12 the seam
/// lies 0.0043 from the end, past the allowance, and the trace ran on across it.
///
/// The frustum is a solid of revolution about z, so turning the notch and the picks by `t`
/// about z builds the part of the seam turned by `-t`, the same relative layout as the
/// issue's `solid.move` of the cone by 20 degrees (the notch then lies 6.877 - t degrees from
/// the seam). That changes nothing: each radius builds valid with the notch at the issue's
/// place and turned -20 degrees (and -90 at R0.14), to one volume. `CheckLevel::All` holds the
/// gaps between each edge's curve and its vertices to their tolerances, which the short end
/// curve broke.
///
/// At R0.14 the end vertex of that curve lies 0.0722 degrees past the seam (y = -0.0013 at
/// x = 1.0319), 0.0033 along the curve. Turning the notch by 0.03 to 0.0715 degrees towards
/// +y brings the seam about 0.0019, 0.001, 3e-4, 1e-4, 5e-5 and 2e-5 from the end (the gap
/// shrinks with the angle left, 0.0033 (0.0722 - t) / 0.0722), through the band from the
/// allowance down to the tolerance (4e-5), and at 0.075 degrees the end lies before the seam:
/// every one builds valid, to the same volume.
///
/// Checked against the hand-worked values of the test above: the part is 7 pi - 0.041661962815
/// before the round, and the round takes off a little less than the estimate there, whose
/// corners it overcounts (0.98 of it at R0.1): the section r^2 0.0962363 along the rim's arc
/// 2 pi - 2 asin(0.06), and (1 - pi/4) r^2 along the notch's edge 0.24 acos(0.06), together
/// 0.670926 r^2. The issue's table, which SolidCraft measured
/// with the seam turned 20 degrees (0.57.0, main 0625eb1bb3), holds each radius's volume to
/// its 9 decimals; the radii that built beside the seam (0.05, 0.1, 0.12, 0.2) had the same
/// volume there too.
#[test]
#[allow(clippy::disallowed_methods)] // the test's turn of the picks, not ops geometry
fn a_cones_rim_rounded_past_a_notch_beside_its_seam_builds_at_radii_past_the_notch_s() {
    all_fixes();
    let notch = |axis: [f64; 2]| {
        let circle = Curve::Arc {
            center: [axis[0], axis[1], 2.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 0.12,
            start: 0.6131,
            end: 0.6131 + 2.0 * PI,
        };
        extrude(
            &[circle],
            [0.0, 0.0, 1.0],
            1.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let before = 7.0 * PI - 0.041_661_962_815;
    // the issue's table, the seam turned 20 degrees (SolidCraft's volumes, mm^3), and whether
    // the radius is the issue's own R0.14, which is also built with the seam swept past the end
    let table = [
        (0.05, 21.947_837_542, false),
        (0.10, 21.942_887_506, false),
        (0.12, 21.939_982_273, false),
        (0.13, 21.938_331_270, false),
        (0.14, 21.936_547_969, true),
        (0.16, 21.932_584_367, false),
        (0.20, 21.923_068_454, false),
    ];
    for (r, want, issues) in table {
        // the notch's turn about z in degrees: the issue's script (the seam beside the notch),
        // the seam turned 20 degrees, and at R0.14 also turned 90 and swept past the end
        let turns: &[f64] = if issues {
            &[
                0.0, -20.0, -90.0, 0.03, 0.05, 0.065, 0.07, 0.071, 0.0715, 0.075,
            ]
        } else {
            &[0.0, -20.0]
        };
        let mut volumes = Vec::new();
        for &turn in turns {
            let (c, s) = if turn == 0.0 {
                (1.0, 0.0)
            } else {
                let t = turn.to_radians();
                (det::cos(t), det::sin(t))
            };
            let at = |[x, y]: [f64; 2]| [c * x - s * y, s * x + c * y];
            let axis = at([0.992_806_241_411_158_9, 0.119_732_063_437_692_67]);
            let pick = at([0.873_669_492_441_819_9, 0.105_364_215_825_169_55]);
            let part = solidcore_ops::boolean::boolean(
                make_cone([0.0; 3], 2.0, 1.0, 3.0).unwrap(),
                notch(axis),
                solidcore_ops::BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();
            let case = format!("R{r}, notch turned {turn}");
            assert!(
                (volume(&part) - before).abs() < 1e-9,
                "{case}: {} before the round",
                volume(&part)
            );
            let rim = at([0.0, -1.0]);
            let picks = [
                edge_at(&part, [rim[0], rim[1], 3.0]),
                edge_at(&part, [pick[0], pick[1], 3.0]),
            ];
            let edges = tangent_chain(&part, None, &picks, &[], PI / 90.0)
                .unwrap()
                .members;
            blend(&part, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert!(part.check(CheckLevel::All).unwrap().is_valid(), "{case}");
            assert!(part.is_manifold_solid().unwrap(), "{case}");
            let v = volume(&part);
            let estimate = 0.670_926 * r * r;
            let taken = before - v;
            assert!(
                taken > 0.97 * estimate && taken < estimate,
                "{case}: the round takes off {taken}, the estimate {estimate}"
            );
            // the table's 9 decimals
            assert!((v - want).abs() < 1e-8, "{case}: {v}, want {want}");
            volumes.push(v);
        }
        for v in &volumes {
            assert!(rel(*v, volumes[0]) < 1e-9, "R{r}: {volumes:?}");
        }
    }
}

/// A 20 x 20 x 10 block with the corner under V = (0, 0, 10) cut off by the plane
/// x + y + z = 10 through V, so four edges meet at V: the top's edges along x and y and the
/// cut's edges down the faces x = 0 and y = 0. The cut is the tetrahedron (0, 0, 0),
/// (10, 0, 0), (0, 10, 0), V: volume 10^3 / 6.
fn block_cut_through_a_top_corner() -> Body {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    let block = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
    boolean(block, top_corner_cutter(), BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The half space x + y + z < 10 about [`block_cut_through_a_top_corner`]'s block, as a prism.
fn top_corner_cutter() -> Body {
    // the cut's section in the plane x = y, pushed back 30 along (-1, 1, 0) and extruded
    // 60 sqrt 2 along (1, -1, 0): its side through V runs on past V both ways
    let section = [[7.5, 7.5, -5.0], [-2.5, -2.5, 15.0], [-20.0, -20.0, -5.0]]
        .map(|p: [f64; 3]| [p[0] - 30.0, p[1] + 30.0, p[2]]);
    let profile: Vec<Curve> = (0..3)
        .map(|i| Curve::Line {
            start: section[i],
            end: section[(i + 1) % 3],
        })
        .collect();
    extrude(
        &profile,
        [1.0, -1.0, 0.0],
        60.0 * 2.0_f64.sqrt(),
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// What rounds of radius `r` on the two top edges at V of [`block_cut_through_a_top_corner`]
/// take off along a length `l` of each edge, in closed form. With w the depth below the top,
/// the round on the edge along y takes the points with (x, w) in D = {x < r, w < r,
/// (r - x)^2 + (r - w)^2 > r^2}, of area (1 - pi / 4) r^2, the other the same in (y, w), and
/// the body is x + y >= w. For r = 1 (the volumes scale with r^3):
/// - one round alone takes (1 - pi / 4) l less I1, the part of its prism past the cut:
///   I1 = integral over D of max(0, w - x) = half the integral of |w - x| over D (D is
///   symmetric in x and w) = (1 / 3 - (2 / 3)(sqrt 2 - 1)) / 2 = (3 - 2 sqrt 2) / 6, the
///   square's 1 / 3 less the quarter disc's, in polar coordinates;
/// - both take I3 twice: at depth w each round reaches a(w) = 1 - sqrt(2 w - w^2) across,
///   so they share {x < a, y < a, x + y >= w}, of area a^2 - w^2 / 2 while a >= w (to
///   w1 = 1 - 1 / sqrt 2) and (2 a - w)^2 / 2 until 2 a = w (at w2 = 2 / 5, where the
///   mitre meets the cut). With G(c) = integral from c to 1 of sqrt(1 - u^2) =
///   pi / 4 - (c sqrt(1 - c^2) + asin c) / 2 and c = 1 - w:
///   I3 = [w + w^2 - w^3 / 2] to w1 - 2 G(1 / sqrt 2)
///      + [4 w + 2 w^2 - w^3] / 2 from w1 to w2
///      - 2 (G(3 / 5) - G(1 / sqrt 2) + (0.8^3 - 2^(-3/2)) / 3).
fn top_corner_rounds_take(r: f64, l: f64) -> f64 {
    let g = |c: f64| PI / 4.0 - (c * (1.0 - c * c).sqrt() + c.asin()) / 2.0;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let (w1, w2) = (1.0 - half, 0.4_f64);
    let i1 = (3.0 - 2.0 * 2.0_f64.sqrt()) / 6.0;
    let p = |w: f64| 4.0 * w + 2.0 * w * w - w.powi(3);
    let i3 = w1 + w1 * w1 - w1.powi(3) / 2.0 - 2.0 * g(half) + (p(w2) - p(w1)) / 2.0
        - 2.0 * (g(0.6) - g(half) + (0.8_f64.powi(3) - half.powi(3)) / 3.0);
    2.0 * ((1.0 - PI / 4.0) * r * r * l - i1 * r.powi(3)) - i3 * r.powi(3)
}

/// Two rounds next to each other round a vertex of four edges, sharing the top, their other
/// faces separated by the cut's face: mitred from the rails' crossing P = (r, r, 10) to Q on
/// the cut, each round ending on the cut along its rib, to A = (0, r, 10 - r) and
/// B = (r, 0, 10 - r) on the cut's edges. Q is on the plane x = y, on the cylinder
/// (x - r)^2 + (w - r)^2 = r^2 and on the cut x + y = w: w^2 (5 / 4) - 3 r w + r^2 = 0,
/// w = 2 r / 5, so Q = (r / 5, r / 5, 10 - 2 r / 5). The volume is the cut block's
/// 4000 - 1000 / 6 less [`top_corner_rounds_take`] along the edges' 20. The same vertex
/// as a cavity's (the cut block taken out of a 15 x 15 x 13 block, 10 of each edge inside
/// it) has two concave rounds, which add what the convex ones take.
#[test]
fn two_rounds_at_a_vertex_of_four_edges_are_mitred_onto_the_face_between() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    rig_fixes();
    for r in [1.0_f64, 0.5] {
        let body = block_cut_through_a_top_corner();
        let edges = [
            edge_at(&body, [0.0, 10.0, 10.0]),
            edge_at(&body, [10.0, 0.0, 10.0]),
        ];
        blend(&body, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
        let expected = 4000.0 - 1000.0 / 6.0 - top_corner_rounds_take(r, 20.0);
        let actual = volume(&body);
        assert!(
            (actual - expected).abs() < 1e-8,
            "r {r}: {actual} != {expected}"
        );
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        for at in [
            [r, r, 10.0],
            [r / 5.0, r / 5.0, 10.0 - 2.0 * r / 5.0],
            [0.0, r, 10.0 - r],
            [r, 0.0, 10.0 - r],
        ] {
            vertex_at(&body, at);
        }
        // the mitre is the two equal cylinders' conic in their plane of symmetry x = y,
        // exact as at a vertex of three edges: every point of the edge from P to Q is on that
        // plane and on both cylinders to rounding (a traced curve holds them to its fit only)
        let (k, brep) = kernel_copy(&body);
        let (p, q) = (
            Vec3::new(r, r, 10.0),
            Vec3::new(r / 5.0, r / 5.0, 10.0 - 2.0 * r / 5.0),
        );
        let mitres: Vec<_> = brep
            .edge_list()
            .iter()
            .copied()
            .filter(|&e| {
                let c = edge::curve(&brep, e).unwrap().unwrap();
                let ivl = edge::interval(&brep, e).unwrap();
                let ends = [ivl.min(), ivl.max()].map(|t| c.evaluate_point(&k, t).unwrap());
                (ends[0].distance(p) < 1e-9 && ends[1].distance(q) < 1e-9)
                    || (ends[1].distance(p) < 1e-9 && ends[0].distance(q) < 1e-9)
            })
            .collect();
        assert_eq!(mitres.len(), 1, "r {r}");
        let c = edge::curve(&brep, mitres[0]).unwrap().unwrap();
        let ivl = edge::interval(&brep, mitres[0]).unwrap();
        for i in 0..=16 {
            let at = c
                .evaluate_point(&k, ivl.min() + ivl.length() * f64::from(i) / 16.0)
                .unwrap();
            let w = 10.0 - at.z;
            assert!((at.x - at.y).abs() < 1e-13, "r {r}: {at:?}");
            for across in [at.x, at.y] {
                let off = ((across - r).powi(2) + (w - r).powi(2)).sqrt() - r;
                assert!(off.abs() < 1e-13, "r {r}: {at:?} is {off} off a cylinder");
            }
        }

        let block = make_box([-5.0, -5.0, 2.0], [15.0, 15.0, 13.0]).unwrap();
        let cavity = boolean(block, block_cut_through_a_top_corner(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let before = volume(&cavity);
        let edges = [
            edge_at(&cavity, [0.0, 5.0, 10.0]),
            edge_at(&cavity, [5.0, 0.0, 10.0]),
        ];
        blend(&cavity, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
        let expected = before + top_corner_rounds_take(r, 10.0);
        let actual = volume(&cavity);
        assert!(
            (actual - expected).abs() < 1e-8,
            "cavity, r {r}: {actual} != {expected}"
        );
        assert!(cavity.check(CheckLevel::All).unwrap().is_valid());
    }
}

/// The same vertex with a round of 1 along y and of 0.1 along x. The narrow round's rail on
/// its other face y = 0 is the line w = 0.1; the wide round's cylinder crosses that line at
/// x = 1 - sqrt(1 - 0.9^2) = 0.564, where x + y > w: inside the face y = 0, short of the cut.
/// So the crease leaves the narrow round across that rail before it reaches the cut, and the
/// corner is not the mitre that ends on the cut: refused, saying so, the body as it was.
/// (With radii 1 and 1 the same crossing is at x = 0, w = 1: past the cut, where x + y < w.)
#[test]
fn a_crease_that_leaves_a_round_before_the_face_between_is_refused_in_words() {
    rig_fixes();
    let body = block_cut_through_a_top_corner();
    let before = volume(&body);
    let edges = [
        edge_at(&body, [0.0, 10.0, 10.0]),
        edge_at(&body, [10.0, 0.0, 10.0]),
    ];
    match blend(
        &body,
        Blend::Round,
        &edges,
        &[1.0, 0.1],
        &[],
        Corners::Filled,
    ) {
        Err(Error::CornerUnsupported {
            why: Some(why),
            at: Some(at),
        }) if why.contains("the rounds' crease leaves that round before it reaches that face")
            && at == [0.0, 0.0, 10.0] => {}
        other => panic!("refused as {other:?}"),
    }
    assert_eq!(volume(&body), before);
}

/// A plate whose outline bends 4.3 degrees at (30, 15), with a pocket above z = 2.5 whose
/// wall x = 30 starts at that bend: the upright edge there is in two pieces, and four edges
/// meet at (30, 15, 2.5). In plan the sloped outline face leaves the bend along (-20, -1.5),
/// the outline's other face along (20, 0) and the pocket's wall along (0, -1). Below the
/// floor the material between the two outline faces turns acos(-20 / 20.056) = 175.7
/// degrees; above it the material between the sloped face and the wall turns
/// acos(1.5 / 20.056) = 85.7 degrees. Both pieces lie on the one upright line, so on the
/// sloped face their rounds' rails are upright lines too, r cot(175.7 / 2) = 0.04 r and
/// r cot(85.7 / 2) = 1.08 r from it: side by side, never crossing. There is no mitre; the
/// step between the two rounds is not built, and the refusal says so in words.
#[test]
fn rounds_running_on_into_each_other_past_a_pocket_floor_are_refused_in_words() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    rig_fixes();
    let outline = [
        [0.0, 0.0],
        [50.0, 0.0],
        [50.0, 15.0],
        [30.0, 15.0],
        [10.0, 13.5],
        [0.0, 13.5],
    ];
    let profile: Vec<Curve> = (0..6)
        .map(|i| Curve::Line {
            start: [outline[i][0], outline[i][1], 0.0],
            end: [outline[(i + 1) % 6][0], outline[(i + 1) % 6][1], 0.0],
        })
        .collect();
    let plate = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        4.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let pocket = make_box([30.0, 12.2, 2.5], [6.0, 3.0, 2.0]).unwrap();
    let body = boolean(plate, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let before = volume(&body);
    let edges = [
        edge_at(&body, [30.0, 15.0, 1.0]),
        edge_at(&body, [30.0, 15.0, 3.0]),
    ];
    match blend(&body, Blend::Round, &edges, &[0.15], &[], Corners::Filled) {
        Err(Error::CornerUnsupported {
            why: Some(why),
            at: Some(at),
        }) if why.contains(
            "two rounds side by side round a vertex of four edges would meet in a step there",
        ) && at == [30.0, 15.0, 2.5] => {}
        other => panic!("refused as {other:?}"),
    }
    assert_eq!(volume(&body), before);
}

/// The blend of radius `r` on `edges` of `body` is refused as a corner not supported, at `at`,
/// in words that hold `words`, and leaves the body as it was.
fn refused_at_the_corner_in_words(body: &Body, edges: &[usize], r: f64, at: [f64; 3], words: &str) {
    let before = volume(body);
    match blend(body, Blend::Round, edges, &[r], &[], Corners::Filled) {
        Err(Error::CornerUnsupported {
            why: Some(why),
            at: Some(found),
        }) if why.contains(words) && found == at => {}
        other => panic!("refused as {other:?}"),
    }
    assert_eq!(volume(body), before);
}

/// The block's top corner V = (0, 0, 10) with a ramp built against the face y = 0: the
/// block [0, 20] x [-5, 0] x [0, 10] under the plane z = 10 + y - x / 5 through V (its level
/// lines run along (5, 1, 0); it is cut off by a prism along them). At V four edges meet:
/// the top's two edges, the ramp's edge down the face x = 0 (convex, as they are) and the
/// ramp's edge z = 10 - x / 5 along the face y = 0, where the ramp's top meets that upright
/// face from below: concave. The top's corner is a right angle, so the rounds' rails
/// x = r and y = r cross ahead of V; the corner is refused for the concave side edge.
#[test]
fn rounds_at_a_vertex_of_four_edges_with_a_concave_side_edge_are_refused_in_words() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    rig_fixes();
    // the section through V square to (5, 1, 0): its side through V runs along
    // g = (-1, 5, 5.2), in the ramp's plane (0.2 (-1) - 5 + 5.2 = 0), from V - 2.5 g to V + g
    let section = [[2.5, -12.5, -3.0], [-1.0, 5.0, 15.2], [2.5, -12.5, 30.0]]
        .map(|p: [f64; 3]| [p[0] - 40.0, p[1] - 8.0, p[2]]);
    let profile: Vec<Curve> = (0..3)
        .map(|i| Curve::Line {
            start: section[i],
            end: section[(i + 1) % 3],
        })
        .collect();
    let above = extrude(
        &profile,
        [5.0, 1.0, 0.0],
        16.0 * 26.0_f64.sqrt(),
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let ramp = boolean(
        make_box([0.0, -5.0, 0.0], [20.0, 5.0, 10.0]).unwrap(),
        above,
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let block = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
    let body = boolean(block, ramp, BooleanOp::Union).unwrap().unwrap();
    let edges = [
        edge_at(&body, [0.0, 10.0, 10.0]),
        edge_at(&body, [10.0, 0.0, 10.0]),
    ];
    refused_at_the_corner_in_words(
        &body,
        &edges,
        0.5,
        [0.0, 0.0, 10.0],
        "a side edge is not of the rounds' convexity",
    );
}

/// An L-shaped block's inner corner at (10, 10), its upright edge filled by the tetrahedron
/// (10, 10, 0), (20, 10, 0), (10, 20, 0), V = (10, 10, 10): at V the top's two inner edges
/// meet the fill's two edges down the walls. The top turns back at V (270 degrees): the
/// rounds' rails on it are x = 10 - r along y > 10 and y = 10 - r along x > 10, which cross
/// at (10 - r, 10 - r), behind V along both edges, at every r. No crossing ahead to mitre on.
#[test]
fn rounds_whose_rails_cross_only_behind_a_vertex_of_four_edges_are_refused_in_words() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    rig_fixes();
    let ell = boolean(
        make_box([0.0; 3], [30.0, 30.0, 10.0]).unwrap(),
        make_box([10.0, 10.0, -1.0], [25.0, 25.0, 12.0]).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let base = [[10.0, 10.0], [20.0, 10.0], [10.0, 20.0]];
    let section: Vec<Curve> = (0..3)
        .map(|i| Curve::Line {
            start: [base[i][0], base[i][1], 0.0],
            end: [base[(i + 1) % 3][0], base[(i + 1) % 3][1], 0.0],
        })
        .collect();
    let fill = loft_to_point(&section, [10.0, 10.0, 10.0]).unwrap();
    let body = boolean(ell, fill, BooleanOp::Union).unwrap().unwrap();
    let edges = [
        edge_at(&body, [10.0, 20.0, 10.0]),
        edge_at(&body, [20.0, 10.0, 10.0]),
    ];
    refused_at_the_corner_in_words(
        &body,
        &edges,
        0.5,
        [10.0, 10.0, 10.0],
        "do not cross on the face the rounds share beside the vertex, ahead of it",
    );
}

/// [`block_cut_through_a_top_corner`] with the cut only 2 deep (the half space taken off
/// above z = 8 alone), so the cut's edges down the faces x = 0 and y = 0 end 2 below the top.
/// Rounds of 1 reach 1 down those faces, short of that, and build as on the whole cut: the
/// volume is the block's 4000 less the cut's 2^3 / 6 less [`top_corner_rounds_take`]. Rounds
/// of 3 have their rails 3 below the top, past the cut's edges' ends at 2: neither rail
/// crosses its side edge, and the corner is refused saying so.
#[test]
fn a_rail_past_the_end_of_its_side_edge_at_a_vertex_of_four_edges_is_refused_in_words() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    rig_fixes();
    let notched = || {
        let slab = make_box([-60.0, -60.0, 8.0], [120.0, 120.0, 10.0]).unwrap();
        let cut = boolean(top_corner_cutter(), slab, BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let block = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
        boolean(block, cut, BooleanOp::Subtract).unwrap().unwrap()
    };
    let top_edges = |body: &Body| {
        [
            edge_at(body, [0.0, 10.0, 10.0]),
            edge_at(body, [10.0, 0.0, 10.0]),
        ]
    };
    let body = notched();
    blend(
        &body,
        Blend::Round,
        &top_edges(&body),
        &[1.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let expected = 4000.0 - 8.0 / 6.0 - top_corner_rounds_take(1.0, 20.0);
    let actual = volume(&body);
    assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
    assert!(body.check(CheckLevel::All).unwrap().is_valid());

    let body = notched();
    refused_at_the_corner_in_words(
        &body,
        &top_edges(&body),
        3.0,
        [0.0, 0.0, 10.0],
        "has a rail whose end was not found on the edge between its other face and the face",
    );
}

/// A disc of radius 25 and height 10, its top rim chamfered 1 and, with `both`, its bottom rim
/// too, split along its diameter in the plane y = 0: the half with y >= 0. The disc's cylinder
/// and the rim chamfers' cones start their turn at +X, so the split edge at x = 25 lies on
/// their seams. Each straight edge where the split face meets the cylinder ends on the cones,
/// 1 wide.
fn split_disc_rim_chamfered(both: bool) -> Body {
    let r = 25.0;
    let circle = [Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: 0.0,
        end: 2.0 * PI,
    }];
    let b = extrude(
        &circle,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let mut rims = vec![[0.0, r, 10.0]];
    if both {
        rims.push([0.0, r, 0.0]);
    }
    for rim in rims {
        blend(
            &b,
            Blend::Chamfer,
            &[edge_at(&b, rim)],
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
    }
    // the part behind the plane y = 0 (its normal x cross z = -y points out of what is kept)
    let tool = solidcore_ops::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-100.0, 100.0], [-100.0, 100.0]],
    };
    solidcore_ops::split::split_body(&b, &tool)
        .unwrap()
        .unwrap()
        .0
}

/// #26203: a chamfer or round on either straight edge of a rim-chamfered disc split in half,
/// on the edge at x = -25 and on the one at x = 25 that lies on the cylinder's and the cones'
/// seams. Wider than the rim chamfers' cones, the blend runs past the cones' edges at its ends
/// onto the top and bottom faces: its wedge, run on through the cones, is cut off by the
/// cones' surfaces continued and takes off what the body holds of it. A cone end face is cut
/// as a planar one is, rather than refused as larger than its faces allow at the largest size
/// whose rail ends on the cone (0.98). Narrower, the blend ends on the cones, across their
/// seams at x = 25. The round rolls on the plane and the cylinder at the edge: the spine at
/// `d` from both, the rails its feet, the arc about it. The chamfer's feet are the straight
/// distance `d` from the edge on each face, `(25 - d, 0)` on the plane and the chord `d` round
/// the cylinder, a turn of `2 asin(d / 50)`; it cuts the chord between them. What each takes off, slice by slice through the cones, is the closed form below,
/// the same on both edges.
#[test]
fn a_split_disc_edge_blend_runs_past_the_rim_cones_at_its_ends() {
    all_fixes();
    for x in [-25.0, 25.0] {
        for (both, kind, d, removed) in [
            (false, Blend::Chamfer, 0.4, 0.732_605_918_7),
            (true, Blend::Chamfer, 0.4, 0.663_104_063_5),
            (false, Blend::Chamfer, 0.5, 1.149_630_105_2),
            (false, Blend::Chamfer, 2.0, 19.412_855_411_6),
            (true, Blend::Chamfer, 2.0, 18.574_922_451_9),
            (true, Blend::Round, 0.4, 0.288_027_579_4),
            (false, Blend::Round, 0.5, 0.504_564_681_1),
            (false, Blend::Round, 2.0, 9.243_631_012_4),
            (true, Blend::Round, 2.0, 8.690_545_619_9),
        ] {
            let at = format!("{kind:?} {d} on x = {x} (both rims {both})");
            let b = split_disc_rim_chamfered(both);
            let before = volume(&b);
            let e = edge_at(&b, [x, 0.0, 4.5]);
            blend(&b, kind, &[e], &[d], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{at}: {e}"));
            b.check_solid().unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{at}");
            let took = before - volume(&b);
            assert!(
                (took - removed).abs() < 1e-8,
                "{at}: took off {took}, not {removed}"
            );
        }
    }
}

/// Per-edge turn overrides ([`solidcore_ops::blend_with_turns`]):
///
/// 1. On a clean 90° L-block (`30 x 30 x 10` less a `15 x 15 x 10` notch at `x > 15, y > 15`,
///    volume `6750`, perimeter `L0 = 120`, 5 convex and 1 reflex 90° corners), rounding all 6 top
///    edges (`Mitre`, group 0) together with all 6 bottom edges + the convex vertical edge at
///    `(30, 15)` (`Auto`, group 1) at `r = 2` keeps the top reflex corner `(15, 15, 10)` Mitred
///    while sweeping the bottom reflex corner `(15, 15, 0)` as a 90° horn torus; flipping the
///    groups sweeps top and mitres bottom.
///    Closed-form volume: with `A = 1 - pi/4` and `M = 5/6 - pi/4`, a Mitred loop removes
///    `120 r^2 A - 8 r^3 M`, a Swept loop removes `120 r^2 A - (10 - pi/2) r^3 M`, and the
///    vertical edge at `(30, 15)` (meeting both loops in radius-`r` sphere octants) removes an
///    additional `(H - 2 r) r^2 A + 2 (2/3 - pi/6) r^3` (`H = 10`, `r = 2`).
///    Topology: 8 planes + 12 horizontal rounds + 1 vertical round + 2 sphere octants + 1 horn
///    torus = 24 faces, 49 edges, 27 vertices (`27 - 49 + 24 = 2`).
/// 2. Explicit `Turn::Swept` on group 0 refuses the convex top corners even when `options.turn`
///    is `Turn::Mitre`.
/// 3. Descending-group `Auto -> Mitre` fallback: on a `60 x 40 x 25` block with a wide `10 x 10`
///    notch on the bottom `-Y` edge (group 0 `Auto`, sweeps cleanly at `r = 2.8`) and a narrow
///    `4.8 x 2.4` notch on the top `+Y` edge (group 1 `Auto`, side edges `2.4 < 2.8` must fall
///    back to `Mitre`), only group 1 demotes to `Mitre` while group 0's bottom turns stay Swept.
/// 4. Collinear split-edge merge (`without_splits_at_picks`): on a U-block (`45 x 30 x 10` less a
///    `15 x 15 x 10` cutout at `x in [15, 30], y in [15, 30]`) split across `x = 22.5`, merging
///    the left rim half (`Mitre`, group 0) with the right rim half (`Auto`, group 1) preserves
///    endpoint turn ownership: `(15, 15, 10)` stays Mitred while `(30, 15, 10)` sweeps.
#[test]
fn blend_with_turns_preserves_per_corner_turn_by_group() {
    use solidcore_ops::{
        blend_ordered_with_turns, blend_with_turns,
        boolean::boolean,
        split::{split_faces, Tool},
        BooleanOp, EdgeTurn, PointClass,
    };
    all_fixes();

    let make_l_block = || -> Body {
        let pts = [
            [0.0, 0.0, 0.0],
            [30.0, 0.0, 0.0],
            [30.0, 15.0, 0.0],
            [15.0, 15.0, 0.0],
            [15.0, 30.0, 0.0],
            [0.0, 30.0, 0.0],
        ];
        let profile: Vec<Curve> = (0..pts.len())
            .map(|i| Curve::Line {
                start: pts[i],
                end: pts[(i + 1) % pts.len()],
            })
            .collect();
        extrude(
            &profile,
            [0.0, 0.0, 1.0],
            10.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };

    let dist_to_surface = |b: &Body, p: [f64; 3]| -> f64 {
        let (rec, order) = b.to_record().unwrap();
        let faces: Vec<usize> = (0..rec.faces.len()).collect();
        b.closest_to_point(&order, &faces, &[], p)
            .unwrap()
            .unwrap()
            .distance
    };
    let is_inside = |b: &Body, p: [f64; 3]| b.classify_point(p).unwrap() == PointClass::Inside;

    // Reflex corner B at (15, 15): material bisector (-1/sqrt(2), -1/sqrt(2)).
    // At radial distance s = 1 along that bisector (r = 2, u = 1/sqrt(2)):
    // - Swept 90° horn torus sits at z = 8 + sqrt(3) (top) / 2 - sqrt(3) (bottom);
    // - Mitred cylinders meet at z = 8 + sqrt(4 - (2 - u)^2) ≈ 9.5246 (top) / 0.4754 (bottom).
    let r = 2.0_f64;
    let a = 1.0 - PI / 4.0;
    let m = 5.0 / 6.0 - PI / 4.0;
    let expected_l_vol = 6750.0 - 246.0 * r * r * a + (18.0 - PI / 2.0) * det::powi(r, 3) * m
        - 2.0 * (2.0 / 3.0 - PI / 6.0) * det::powi(r, 3);

    let u = std::f64::consts::FRAC_1_SQRT_2;
    let (bx, by) = (15.0 - u, 15.0 - u);
    let dz_swept = 3.0_f64.sqrt();
    let dz_mitre = (4.0 - (2.0 - u).powi(2)).sqrt();
    let top_swept = [bx, by, 8.0 + dz_swept];
    let top_mitre = [bx, by, 8.0 + dz_mitre];
    let top_mid = [bx, by, 8.0 + 0.5 * (dz_swept + dz_mitre)];
    let bot_swept = [bx, by, 2.0 - dz_swept];
    let bot_mitre = [bx, by, 2.0 - dz_mitre];
    let bot_mid = [bx, by, 2.0 - 0.5 * (dz_swept + dz_mitre)];
    // Exact points on the Corner C (30, 15) sphere octants and vertical cylinder:
    let s3 = r / 3.0_f64.sqrt();
    let top_sphere = [28.0 + s3, 13.0 + s3, 8.0 + s3];
    let bot_sphere = [28.0 + s3, 13.0 + s3, 2.0 - s3];
    let vert_cyl = [28.0 + r * u, 13.0 + r * u, 5.0];

    let top_pts = [
        [15.0, 0.0, 10.0],
        [30.0, 7.5, 10.0],
        [22.5, 15.0, 10.0],
        [15.0, 22.5, 10.0],
        [7.5, 30.0, 10.0],
        [0.0, 15.0, 10.0],
    ];
    let bot_pts = [
        [15.0, 0.0, 0.0],
        [30.0, 7.5, 0.0],
        [22.5, 15.0, 0.0],
        [15.0, 22.5, 0.0],
        [7.5, 30.0, 0.0],
        [0.0, 15.0, 0.0],
    ];
    let corner_c = [30.0, 15.0, 5.0];

    // Case 1: top = Mitre (group 0), bottom + Corner C = Auto (group 1).
    let b1 = make_l_block();
    let mut edges: Vec<usize> = top_pts.iter().map(|&p| edge_at(&b1, p)).collect();
    edges.push(edge_at(&b1, corner_c));
    edges.extend(bot_pts.iter().map(|&p| edge_at(&b1, p)));
    let sizes = vec![r; edges.len()];
    let mut turns = vec![
        EdgeTurn {
            turn: Turn::Mitre,
            group: 0,
        };
        top_pts.len()
    ];
    turns.extend(vec![
        EdgeTurn {
            turn: Turn::Auto,
            group: 1,
        };
        1 + bot_pts.len()
    ]);
    blend_with_turns(
        &b1,
        Blend::Round,
        &edges,
        &sizes,
        &turns,
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Auto,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    assert!(b1.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b1.counts().unwrap(), [24, 49, 27]);
    let v1 = b1.volume(1e-10).unwrap();
    assert!(rel(v1, expected_l_vol) < 1e-9, "{v1} vs {expected_l_vol}");
    assert!(!is_inside(&b1, top_mid) && is_inside(&b1, bot_mid));
    assert!(dist_to_surface(&b1, top_mitre) < 1e-6);
    assert!(dist_to_surface(&b1, top_swept) > 0.1);
    assert!(dist_to_surface(&b1, bot_swept) < 1e-6);
    assert!(dist_to_surface(&b1, bot_mitre) > 0.1);
    assert!(dist_to_surface(&b1, top_sphere) < 1e-6);
    assert!(dist_to_surface(&b1, bot_sphere) < 1e-6);
    assert!(dist_to_surface(&b1, vert_cyl) < 1e-6);

    // Case 2: explicit Swept on group 0 refuses the convex top turns with
    // Error::TurnRefused even when options.turn is Mitre, proving per-edge Swept is enforced.
    let b_swept_err = make_l_block();
    let mut edges_err: Vec<usize> = top_pts.iter().map(|&p| edge_at(&b_swept_err, p)).collect();
    edges_err.push(edge_at(&b_swept_err, corner_c));
    edges_err.extend(bot_pts.iter().map(|&p| edge_at(&b_swept_err, p)));
    let mut turns_err = vec![
        EdgeTurn {
            turn: Turn::Swept,
            group: 0,
        };
        top_pts.len()
    ];
    turns_err.extend(vec![
        EdgeTurn {
            turn: Turn::Mitre,
            group: 1,
        };
        1 + bot_pts.len()
    ]);
    assert!(matches!(
        blend_with_turns(
            &b_swept_err,
            Blend::Round,
            &edges_err,
            &sizes,
            &turns_err,
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Mitre,
                ..BlendOptions::default()
            },
        ),
        Err(Error::TurnRefused { room: true, .. })
    ));

    // Case 3: reverse — top = Auto (group 0, sweeps reflex Corner B), bottom + Corner C = Mitre
    // (group 1).
    let b2 = make_l_block();
    let mut edges2: Vec<usize> = top_pts.iter().map(|&p| edge_at(&b2, p)).collect();
    edges2.push(edge_at(&b2, corner_c));
    edges2.extend(bot_pts.iter().map(|&p| edge_at(&b2, p)));
    let mut turns2 = vec![
        EdgeTurn {
            turn: Turn::Auto,
            group: 0,
        };
        top_pts.len()
    ];
    turns2.extend(vec![
        EdgeTurn {
            turn: Turn::Mitre,
            group: 1,
        };
        1 + bot_pts.len()
    ]);
    blend_with_turns(
        &b2,
        Blend::Round,
        &edges2,
        &sizes,
        &turns2,
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Mitre,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    assert!(b2.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b2.counts().unwrap(), [24, 49, 27]);
    let v2 = b2.volume(1e-10).unwrap();
    assert!(rel(v2, expected_l_vol) < 1e-9, "{v2} vs {expected_l_vol}");
    assert!(is_inside(&b2, top_mid) && !is_inside(&b2, bot_mid));
    assert!(dist_to_surface(&b2, top_swept) < 1e-6);
    assert!(dist_to_surface(&b2, top_mitre) > 0.1);
    assert!(dist_to_surface(&b2, bot_mitre) < 1e-6);
    assert!(dist_to_surface(&b2, bot_swept) > 0.1);
    assert!(dist_to_surface(&b2, top_sphere) < 1e-6);
    assert!(dist_to_surface(&b2, bot_sphere) < 1e-6);
    assert!(dist_to_surface(&b2, vert_cyl) < 1e-6);

    // Case 4: descending-group Auto -> Mitre fallback preserves earlier Auto group's swept turns
    // when only the newer Auto group's swept turn runs out of room.
    let block = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
    let bot_notch = make_box([-5.0, -20.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    let top_notch = make_box([-2.4, 17.6, 12.5], [4.8, 4.8, 12.5]).unwrap();
    let b_fb = boolean(block, bot_notch, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let b_fb = boolean(b_fb, top_notch, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let (rec_fb, order_fb) = b_fb.to_record().unwrap();
    let bot_edges: Vec<usize> = (0..rec_fb.edges.len())
        .filter(|&i| {
            let [s, t] = rec_fb.edges[i].vertices;
            rec_fb.vertices[s as usize].point[2].abs() < 1e-9
                && rec_fb.vertices[t as usize].point[2].abs() < 1e-9
        })
        .collect();
    let top_edges: Vec<usize> = (0..rec_fb.edges.len())
        .filter(|&i| {
            let [s, t] = rec_fb.edges[i].vertices;
            (rec_fb.vertices[s as usize].point[2] - 25.0).abs() < 1e-9
                && (rec_fb.vertices[t as usize].point[2] - 25.0).abs() < 1e-9
        })
        .collect();
    assert_eq!(bot_edges.len(), 8);
    assert_eq!(top_edges.len(), 8);
    let mut fb_edges = bot_edges;
    fb_edges.extend(top_edges);
    let mut fb_turns = vec![
        EdgeTurn {
            turn: Turn::Auto,
            group: 0,
        };
        8
    ];
    fb_turns.extend(vec![
        EdgeTurn {
            turn: Turn::Auto,
            group: 1,
        };
        8
    ]);
    let rf = 2.8_f64;
    blend_ordered_with_turns(
        &b_fb,
        &order_fb,
        Blend::Round,
        &fb_edges,
        &vec![rf; fb_edges.len()],
        &fb_turns,
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Auto,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    assert!(b_fb.check(CheckLevel::All).unwrap().is_valid());
    // 14 planar faces + 16 cylindrical rounds + 2 bottom swept horn tori (top fell back to Mitre):
    // 32 faces, 72 edges, 42 vertices (42 - 72 + 32 = 2).
    assert_eq!(b_fb.counts().unwrap(), [32, 72, 42]);
    let want_fb = 58_856.0 - (204.8 + 220.0) * rf * rf * a + (20.0 - PI) * det::powi(rf, 3) * m;
    let v_fb = b_fb.volume(1e-10).unwrap();
    assert!(rel(v_fb, want_fb) < 1e-9, "{v_fb} vs {want_fb}");
    // Bottom reflex corner (5, -10, 0) swept along material bisector (+u, +u) at radial s = 1:
    let (fbx, fby) = (5.0 + u, -10.0 + u);
    let fdz_swept = (rf * rf - (rf - 1.0).powi(2)).sqrt();
    let fdz_mitre = (rf * rf - (rf - u).powi(2)).sqrt();
    assert!(dist_to_surface(&b_fb, [fbx, fby, rf - fdz_swept]) < 1e-6);
    assert!(dist_to_surface(&b_fb, [fbx, fby, rf - fdz_mitre]) > 0.1);
    // Top reflex corner (2.4, 17.6, 25) fell back to Mitre along material bisector (+u, -u):
    let (ftx, fty) = (2.4 + u, 17.6 - u);
    assert!(dist_to_surface(&b_fb, [ftx, fty, 25.0 - rf + fdz_mitre]) < 1e-6);
    assert!(dist_to_surface(&b_fb, [ftx, fty, 25.0 - rf + fdz_swept]) > 0.1);

    // Case 5: collinear split-edge merge (`without_splits_at_picks`) preserves per-endpoint turn
    // ownership when two collinear rim pieces with different turns merge across a split vertex.
    let u_pts = [
        [0.0, 0.0, 0.0],
        [45.0, 0.0, 0.0],
        [45.0, 30.0, 0.0],
        [30.0, 30.0, 0.0],
        [30.0, 15.0, 0.0],
        [15.0, 15.0, 0.0],
        [15.0, 30.0, 0.0],
        [0.0, 30.0, 0.0],
    ];
    let u_profile: Vec<Curve> = (0..u_pts.len())
        .map(|i| Curve::Line {
            start: u_pts[i],
            end: u_pts[(i + 1) % u_pts.len()],
        })
        .collect();
    let u_raw = extrude(
        &u_profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let (_, u_order) = u_raw.to_record().unwrap();
    let top_f = u_raw
        .face_at(&u_order, [22.5, 5.0, 10.0], 1e-4)
        .unwrap()
        .unwrap();
    let wall_f = u_raw
        .face_at(&u_order, [22.5, 15.0, 5.0], 1e-4)
        .unwrap()
        .unwrap();
    let (u_split, _) = split_faces(
        &u_raw,
        &u_order,
        &[top_f, wall_f],
        &[Tool {
            surface: solidcore_record::brep::Surface::Plane {
                origin: [22.5, 0.0, 0.0],
                u_axis: [0.0, 1.0, 0.0],
                v_axis: [0.0, 0.0, 1.0],
            },
            domain: [[-50.0, 50.0], [-50.0, 50.0]],
        }],
    )
    .unwrap()
    .unwrap();
    let u_edges = [
        edge_at(&u_split, [15.0, 22.5, 10.0]),
        edge_at(&u_split, [18.75, 15.0, 10.0]),
        edge_at(&u_split, [26.25, 15.0, 10.0]),
        edge_at(&u_split, [30.0, 22.5, 10.0]),
    ];
    assert_ne!(
        u_edges[1], u_edges[2],
        "middle rim must be split into two picks"
    );
    let u_turns = [
        EdgeTurn {
            turn: Turn::Mitre,
            group: 0,
        },
        EdgeTurn {
            turn: Turn::Mitre,
            group: 0,
        },
        EdgeTurn {
            turn: Turn::Auto,
            group: 1,
        },
        EdgeTurn {
            turn: Turn::Mitre,
            group: 0,
        },
    ];
    blend_with_turns(
        &u_split,
        Blend::Round,
        &u_edges,
        &[r; 4],
        &u_turns,
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Mitre,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    assert!(u_split.check(CheckLevel::All).unwrap().is_valid());
    // Split edges at (22.5, 15, 10) removed cleanly: 10 U-block planes + 3 rounds + 1 right horn
    // torus = 14 faces; 21 blended U-block vertices + 2 kept far split-edge vertices on the
    // unblended bottom/front edges = 23 vertices; 35 edges (23 - 35 + 14 = 2).
    assert_eq!(u_split.counts().unwrap(), [14, 35, 23]);
    let want_u = 11_250.0 - 45.0 * r * r * a - (2.0 + PI / 2.0) * det::powi(r, 3) * m;
    let v_u = u_split.volume(1e-10).unwrap();
    assert!(rel(v_u, want_u) < 1e-9, "{v_u} vs {want_u}");
    // Left reflex corner (15, 15, 10) stays Mitred (material bisector (-u, -u));
    // right reflex corner (30, 15, 10) sweeps (material bisector (+u, -u)).
    assert!(dist_to_surface(&u_split, [15.0 - u, 15.0 - u, 8.0 + dz_mitre]) < 1e-6);
    assert!(dist_to_surface(&u_split, [15.0 - u, 15.0 - u, 8.0 + dz_swept]) > 0.1);
    assert!(dist_to_surface(&u_split, [30.0 + u, 15.0 - u, 8.0 + dz_swept]) < 1e-6);
    assert!(dist_to_surface(&u_split, [30.0 + u, 15.0 - u, 8.0 + dz_mitre]) > 0.1);

    // Argument validation: mismatched edge_turns length and Swept on a chamfer are refused.
    let b3 = make_box([0.0; 3], [10.0; 3]).unwrap();
    let e0 = edge_at(&b3, [5.0, 0.0, 10.0]);
    assert!(matches!(
        blend_with_turns(
            &b3,
            Blend::Round,
            &[e0],
            &[1.0],
            &[
                EdgeTurn {
                    turn: Turn::Mitre,
                    group: 0
                },
                EdgeTurn {
                    turn: Turn::Auto,
                    group: 1
                },
            ],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        ),
        Err(Error::Argument)
    ));
    assert!(matches!(
        blend_with_turns(
            &b3,
            Blend::Chamfer,
            &[e0],
            &[1.0],
            &[EdgeTurn {
                turn: Turn::Swept,
                group: 0
            }],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        ),
        Err(Error::Argument)
    ));
}

/// The conic at a right wedge is a quarter ellipse with the setbacks as its
/// semiaxes. Its complement in their rectangle is the removed section.
#[test]
fn two_distance_fillet_of_a_block_keeps_both_setbacks() {
    all_fixes();
    let original = make_box([0.0; 3], [21.0, 13.0, 9.0]).unwrap();
    let edge = edge_at(&original, [21.0, 6.5, 9.0]);
    for (flip, [top, side]) in [(false, [5.0, 2.0]), (true, [2.0, 5.0]), (false, [3.0, 3.0])] {
        let body = original.copy().unwrap();
        let distances = if flip { [side, top] } else { [top, side] };
        fillet_two_distances(&body, &[edge], distances, flip).unwrap();
        let area = 21.0 * 9.0 - top * side * (1.0 - PI / 4.0);
        let volume = 13.0 * area;
        let got_volume = body.volume(1e-10).unwrap();
        eprintln!("block setbacks {distances:?}, flip {flip}: volume {got_volume:.9} mm³");
        assert!(
            (got_volume - volume).abs() < 1e-4,
            "{got_volume} vs {volume}"
        );
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        edge_at(&body, [21.0 - top, 6.5, 9.0]);
        edge_at(&body, [21.0, 6.5, 9.0 - side]);
        let (_, order) = body.to_record().unwrap();
        let sections: Vec<f64> = body
            .planar_face_areas(&order)
            .unwrap()
            .into_iter()
            .filter_map(|([_, ny, _], a)| (ny.abs() > 0.999).then_some(a))
            .collect();
        assert_eq!(sections.len(), 2);
        for got_area in sections {
            eprintln!("block end section: {got_area:.9} mm²");
            assert!((got_area - area).abs() < 1e-5, "{got_area} vs {area}");
        }
        if top == side {
            let chord = original.copy().unwrap();
            blend(
                &chord,
                Blend::Chord,
                &[edge],
                &[top * std::f64::consts::SQRT_2],
                &[],
                Corners::Filled,
            )
            .unwrap();
            assert!((chord.volume(1e-10).unwrap() - got_volume).abs() < 1e-4);
        }
    }
    assert!(fillet_two_distances(&original, &[edge], [5.0, 10.0], false).is_err());
    assert!((original.volume(1e-10).unwrap() - 21.0 * 13.0 * 9.0).abs() < 1e-9);
}

/// The removed meridian has area ab(1 - π/4) and first moment about the rim
/// a²b(5/6 - π/4), from integrating its height b(1 - sqrt(1 - ((x-a)/a)²)).
#[test]
fn two_distance_fillet_of_a_cylinder_rim_revolves_the_conic() {
    all_fixes();
    let (radius, height, a, b) = (11.0, 17.0, 4.0, 2.0);
    let body = make_cylinder([0.0; 3], radius, height).unwrap();
    let edge = edge_at(&body, [0.0, radius, height]);
    fillet_two_distances(&body, &[edge], [a, b], false).unwrap();
    let area = a * b * (1.0 - PI / 4.0);
    let moment = a * a * b * (5.0 / 6.0 - PI / 4.0);
    let volume = PI * radius * radius * height - 2.0 * PI * (radius * area - moment);
    let got = body.volume(1e-10).unwrap();
    eprintln!("cylinder rim: volume {got:.9} mm³");
    assert!((got - volume).abs() < 1e-4, "{got} vs {volume}");
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    edge_at(&body, [0.0, radius - a, height]);
    edge_at(&body, [0.0, radius, height - b]);
}

/// #15243: the base rim of a cone takes a two-distance fillet, as a cylinder's rim does, for a
/// narrowing cone (an acute wedge of 71.6°) and a widening one (108.4°). Before the change the
/// exact path refused every cone ("the selected edge does not admit an exact conic blend").
///
/// The expected volume comes from the section alone. A cone is straight in the meridian, so the
/// removed region lies in a wedge of angle `w` between the base and the cone's side. With equal
/// setbacks `d` the blend is the circular fillet of radius `d tan(w/2)` (the command's volumes
/// agree to 1e-12); with setbacks `a` and `b` it is that arc's image under the affine map that
/// stretches the two sides by `a` and `b`. The region is integrated by Green's theorem over a
/// finely sampled arc, and Pappus turns its first moment about the axis into the removed volume.
#[test]
fn two_distance_fillet_of_a_cone_rim_revolves_the_conic() {
    all_fixes();
    let (radius, height, a, b) = (10.0, 15.0, 2.0, 1.0);
    for top in [5.0, 15.0] {
        let body = make_cone([0.0; 3], radius, top, height).unwrap();
        let edge = edge_at(&body, [0.0, radius, 0.0]);
        fillet_two_distances(&body, &[edge], [a, b], false).unwrap();
        let side = (top - radius, height);
        let length = side.0.hypot(side.1);
        let (u1, u2) = ((-1.0, 0.0), (side.0 / length, side.1 / length));
        let wedge = (u1.0 * u2.0 + u1.1 * u2.1).acos();
        // The unit-setback arc: tangent to both sides at distance 1, centre inside the wedge.
        let r = (wedge / 2.0).tan();
        let centre = (radius + u1.0, r);
        let start = (radius + u1.0 - centre.0, -centre.1);
        let end = (radius + u2.0 - centre.0, u2.1 - centre.1);
        let (t0, mut t1) = (start.1.atan2(start.0), end.1.atan2(end.0));
        while t1 < t0 {
            t1 += 2.0 * PI;
        }
        if t1 - t0 > PI {
            t1 -= 2.0 * PI;
        }
        let det_basis = u1.0 * u2.1 - u1.1 * u2.0;
        // The first distance runs along the cone's side and the second along the base (the
        // order of the edge's faces); the new edges' positions below confirm it.
        let (on_base, on_side) = (b, a);
        let mut boundary = vec![(radius, 0.0), (radius - on_base, 0.0)];
        let samples = 20_000;
        for i in 0..=samples {
            let t = t0 + (t1 - t0) * f64::from(i) / f64::from(samples);
            let (x, z) = (centre.0 + r * t.cos() - radius, centre.1 + r * t.sin());
            // In the basis of the sides, then stretched by the two setbacks.
            let s1 = (x * u2.1 - z * u2.0) / det_basis;
            let s2 = (u1.0 * z - u1.1 * x) / det_basis;
            boundary.push((
                radius + on_base * s1 * u1.0 + on_side * s2 * u2.0,
                on_base * s1 * u1.1 + on_side * s2 * u2.1,
            ));
        }
        let mut moment = 0.0;
        for (i, p) in boundary.iter().enumerate() {
            let q = boundary[(i + 1) % boundary.len()];
            // ∮ x²/2 dz over the boundary is the first moment ∫ x dA about the axis.
            moment += (p.0 * p.0 + p.0 * q.0 + q.0 * q.0) / 6.0 * (q.1 - p.1);
        }
        let cone = PI * height / 3.0 * (radius * radius + radius * top + top * top);
        let volume = cone - 2.0 * PI * moment.abs();
        let got = body.volume(1e-10).unwrap();
        eprintln!("cone rim, top {top}: volume {got:.9} mm³, expected {volume:.9}");
        assert!((got - volume).abs() < 1e-4, "top {top}: {got} vs {volume}");
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        edge_at(&body, [0.0, radius - on_base, 0.0]);
        edge_at(&body, [0.0, radius + on_side * u2.0, on_side * u2.1]);
    }
}

/// #15243 review: a two-distance (conic) fillet's face carries no stored blend definition yet,
/// on a cylinder's rim (as on `main`) and on a cone's (new here): the kernel's exact rounds
/// (`ExactRound`) hold a circular section or a chamfer's chord, and none holds a conic's weight.
/// This records that omission for its follow-up, #30689, so the face is known to be a bare
/// exact surface rather than an accident: each rim's fillet adds exactly one face that is none
/// of the supports' kinds, and that face has no definition. The blend definition ledger lists
/// the kind (`exact-round`) with #30689, as the blend rule asks of a face without one. A conic
/// class of `ExactRound` would make this test fail, and then it changes to assert the definition
/// and the ledger entry goes.
#[test]
fn two_distance_fillet_faces_are_exact_without_a_stored_definition_yet() {
    all_fixes();
    let rims: [(&str, Body, f64); 3] = [
        (
            "cylinder rim",
            make_cylinder([0.0; 3], 11.0, 17.0).unwrap(),
            11.0,
        ),
        (
            "narrowing cone rim",
            make_cone([0.0; 3], 10.0, 5.0, 15.0).unwrap(),
            10.0,
        ),
        (
            "widening cone rim",
            make_cone([0.0; 3], 10.0, 15.0, 15.0).unwrap(),
            10.0,
        ),
    ];
    for (name, body, radius) in rims {
        let edge = edge_at(&body, [0.0, radius, 0.0]);
        fillet_two_distances(&body, &[edge], [2.0, 1.0], false)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let (_, made) = kernel_copy(&body);
        let blends: Vec<(&'static str, bool)> = made
            .face_list()
            .iter()
            .map(|&f| made.face(f).unwrap().surface.as_ref().unwrap())
            .filter(|s| !matches!(s.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)))
            .map(|s| (surface_kind_name(s), s.procedural_blend().is_some()))
            .collect();
        eprintln!("{name}: blend faces {blends:?}");
        assert_eq!(blends.len(), 1, "{name}: one fillet face, {blends:?}");
        assert!(
            blends.iter().all(|(_, defined)| !defined),
            "{name}: the conic face has no stored definition yet, {blends:?}"
        );
    }
    let ledger = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/data/blend_definition_ledger/exact-round.md"
    );
    let entry = std::fs::read_to_string(ledger).unwrap();
    assert!(
        entry.contains("#30689") && entry.contains("conic"),
        "the ledger names the omission and its follow-up: {entry}"
    );
}

/// Direct sequential filleting of `[vertical edge, convex mitre seam]` at radius `R <= r` on a
/// right-kite prism whose apex `(0, 0)` has interior wedge angle `2 * theta` (`30°`, `45°`,
/// `60°`, `90°`, `120°`, legs of length `L = 40` ending square at `B` and `C`, height `H = 10`,
/// top legs first rounded `r = 2` with `Turn::Mitre`):
///
/// 1. At `R = r = 2`, the sequential blend matches the exact closed-form volume of the
///    simultaneous 3-edge blend (sphere wedge of azimuthal sweep `pi - 2*theta` centered at
///    `O = (r / sin(theta), 0, H - r)`):
///    `V(2*theta, r) = H L^2 tan(theta) - 2 (L - r cot(theta)) (1 - pi/4) r^2`
///    `  - (H - r) r^2 (cot(theta) - (pi/2 - theta)) - r^3 (cot(theta) - (pi - 2*theta)/3)`,
///    exact topology `[10, 21, 13]`, and exact distances to `S` on the sphere patch and vertical
///    cylinder.
/// 2. On the 45° acute corner, every `R` in `{1.0, 1.5, 1.7, 1.8, 1.9, 1.95, 1.98, 1.99, 1.995,
///    2.0}` builds a valid manifold solid (`CheckLevel::All`, `[10, 21, 13]`), with strictly
///    decreasing volume `V(R)` converging smoothly to `V(2.0)` and exact distances to `S` on the
///    vertical cylinder, horizontal join arc at `z = H - r`, and top crest `(r / sin(theta), 0, H)`.
/// 3. Across all wedge angles `30°..120°`, `R in {0.85 r, 0.90 r, 0.975 r, 0.995 r, r}` all build
///    valid manifold solids (`[10, 21, 13]`, exact distances to `S`).
#[test]
fn sequential_fillet_over_acute_convex_mitre_seam() {
    all_fixes();

    let (l, h, r) = (40.0_f64, 10.0_f64, 2.0_f64);
    let make_right_kite = |wedge_deg: f64| -> Body {
        let theta = (0.5 * wedge_deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let pts = [
            [0.0, 0.0, 0.0],
            [l * ct, -l * st, 0.0],
            [l / ct, 0.0, 0.0],
            [l * ct, l * st, 0.0],
        ];
        let profile: Vec<Curve> = (0..pts.len())
            .map(|i| Curve::Line {
                start: pts[i],
                end: pts[(i + 1) % pts.len()],
            })
            .collect();
        extrude(
            &profile,
            [0.0, 0.0, 1.0],
            h,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };

    let dist_to_surface = |b: &Body, p: [f64; 3]| -> f64 {
        let (rec, order) = b.to_record().unwrap();
        let faces: Vec<usize> = (0..rec.faces.len()).collect();
        b.closest_to_point(&order, &faces, &[], p)
            .unwrap()
            .unwrap()
            .distance
    };

    let analytic_equal_r_volume = |wedge_deg: f64| -> f64 {
        let theta = (0.5 * wedge_deg).to_radians();
        let cot = theta.cos() / theta.sin();
        let tan = theta.tan();
        let v0 = h * l * l * tan;
        let straight_top = 2.0 * (l - r * cot) * (1.0 - PI / 4.0) * r * r;
        let straight_vert = (h - r) * r * r * (cot - (PI / 2.0 - theta));
        let corner_prism = r.powi(3) * (cot - (PI - 2.0 * theta) / 3.0);
        v0 - straight_top - straight_vert - corner_prism
    };

    let round_top_legs = |wedge_deg: f64| -> Body {
        let theta = (0.5 * wedge_deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let body = make_right_kite(wedge_deg);
        let top_edges = [
            edge_at(&body, [0.5 * l * ct, -0.5 * l * st, h]),
            edge_at(&body, [0.5 * l * ct, 0.5 * l * st, h]),
        ];
        blend_with(
            &body,
            Blend::Round,
            &top_edges,
            &[r],
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Mitre,
                ..BlendOptions::default()
            },
        )
        .unwrap();
        body
    };

    let sequential_corner = |wedge_deg: f64, big_r: f64| -> Body {
        let theta = (0.5 * wedge_deg).to_radians();
        let body = round_top_legs(wedge_deg);
        let mitre_mid = [0.5 * r / theta.sin(), 0.0, h - r + 0.5 * 3.0_f64.sqrt() * r];
        let chain = [edge_at(&body, [0.0, 0.0, 4.0]), edge_at(&body, mitre_mid)];
        blend_with(
            &body,
            Blend::Round,
            &chain,
            &[big_r],
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Mitre,
                ..BlendOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("wedge={wedge_deg}deg R={big_r} failed: {e:?}"));
        body
    };

    // 1. Full R <= r sweep on the 45° acute corner, spanning all three previously broken bands:
    //    - R = 1.70..1.995: `fillet_geom::p6` opposite-rail closest-point drop snapped to the
    //      shared crest (`GatheredBothSides` / `Status(1005)`);
    //    - R = 1.80..1.98:  `band_cuts::section_points` evaluated raw wrapped UV on the base
    //      surface (`NoRoomReason::CutsThePart`);
    //    - R = 2.00 (R = r): `fillet_exact::ball_zone_state` / `fixed_centre` rejected two
    //      intersecting collapsed-cylinder `QuadricKind::Line` offsets (`OffsetCollapses`).
    let mut prev_vol = f64::INFINITY;
    let mut vol_1995 = 0.0;
    let theta45 = 22.5_f64.to_radians();
    let radii_45 = [1.5, 1.7, 1.8, 1.95, 1.995, 2.0];
    for &big_r in &radii_45 {
        let body = sequential_corner(45.0, big_r);
        let rep = body.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "45deg R={big_r}: invalid: {rep}");
        assert!(
            body.is_manifold_solid().unwrap(),
            "45deg R={big_r}: not manifold"
        );
        assert_eq!(
            body.counts().unwrap(),
            [10, 21, 13],
            "45deg R={big_r}: counts"
        );
        let v = body.volume(1e-10).unwrap();
        assert!(
            v < prev_vol,
            "45deg R={big_r}: volume {v} not strictly < {prev_vol}"
        );
        prev_vol = v;
        if (big_r - 1.995).abs() < 1e-9 {
            vol_1995 = v;
        }
        let x_cyl = big_r / theta45.sin() - big_r;
        assert!(
            dist_to_surface(&body, [x_cyl, 0.0, 0.5 * h]) < 1e-6,
            "45deg R={big_r}: vertical cylinder probe off surface"
        );
        assert!(
            dist_to_surface(&body, [x_cyl, 0.0, h - r]) < 1e-6,
            "45deg R={big_r}: join arc probe off surface"
        );
        assert!(
            dist_to_surface(&body, [r / theta45.sin(), 0.0, h]) < 1e-6,
            "45deg R={big_r}: top crest probe off surface"
        );
        if (big_r - r).abs() < 1e-12 {
            let want = analytic_equal_r_volume(45.0);
            assert!(rel(v, want) < 1e-9, "45deg R=2.0: {v} vs {want}");
            assert!(
                vol_1995 - v < 0.25,
                "45deg R=1.995 ({vol_1995}) did not converge to R=2.0 ({v})"
            );
            let u = std::f64::consts::FRAC_1_SQRT_2;
            let sphere_pt = [r / theta45.sin() - r * u, 0.0, h - r + r * u];
            assert!(
                dist_to_surface(&body, sphere_pt) < 1e-6,
                "45deg R=2.0: sphere patch probe off surface"
            );
        }
    }

    // 2. General wedge-angle sweep: acute (30°, 60°), right (90°), and obtuse equal-radius (120°).
    let angle_cases: &[(f64, &[f64])] = &[
        (30.0, &[1.7, 1.9, 1.99, 2.0]),
        (60.0, &[1.7, 1.9, 2.0]),
        (90.0, &[1.9, 2.0]),
        (120.0, &[2.0]),
    ];
    for &(wedge_deg, radii) in angle_cases {
        let theta = (0.5 * wedge_deg).to_radians();
        let mut prev = f64::INFINITY;
        for &big_r in radii {
            let body = sequential_corner(wedge_deg, big_r);
            let rep = body.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "{wedge_deg}deg R={big_r}: invalid: {rep}");
            assert!(
                body.is_manifold_solid().unwrap(),
                "{wedge_deg}deg R={big_r}: not manifold"
            );
            assert_eq!(
                body.counts().unwrap(),
                [10, 21, 13],
                "{wedge_deg}deg R={big_r}: counts"
            );
            let v = body.volume(1e-10).unwrap();
            assert!(v < prev, "{wedge_deg}deg R={big_r}: {v} not < {prev}");
            prev = v;
            let x_cyl = big_r / theta.sin() - big_r;
            assert!(dist_to_surface(&body, [x_cyl, 0.0, 0.5 * h]) < 1e-6);
            if (big_r - r).abs() < 1e-12 {
                let want = analytic_equal_r_volume(wedge_deg);
                assert!(rel(v, want) < 1e-9, "{wedge_deg}deg R=2.0: {v} vs {want}");
                let u = std::f64::consts::FRAC_1_SQRT_2;
                let sphere_pt = [r / theta.sin() - r * u, 0.0, h - r + r * u];
                assert!(dist_to_surface(&body, sphere_pt) < 1e-6);
            }
        }
    }
}

/// A prism on a closed spline (two cubic halves meeting with vertical tangents) with its top
/// rim rounded at `r`: its two rounds are procedural blends.
fn spline_prism_rim_rounded(r: f64) -> Body {
    let bezier = |p: [[f64; 2]; 4]| Curve::Nurbs {
        degree: 3,
        points: p.iter().map(|q| [q[0], q[1], 0.0, 1.0]).collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let profile = [
        bezier([[-20.0, 0.0], [-20.0, 15.0], [20.0, 18.0], [20.0, 0.0]]),
        bezier([[20.0, 0.0], [20.0, -12.0], [-20.0, -15.0], [-20.0, 0.0]]),
    ];
    let body = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let (record, order) = body.to_record().unwrap();
    let top: Vec<usize> = (0..record.edges.len())
        .filter(|&i| {
            record.edges[i]
                .vertices
                .iter()
                .all(|&v| record.vertices[v as usize].point[2] == 10.0)
        })
        .collect();
    assert_eq!(top.len(), 2, "the top rim is the two halves");
    blend_ordered(
        &body,
        &order,
        Blend::Round,
        &top,
        &[r],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    body
}

/// A check takes the gap samples of a body's rounds' edges side by side before it
/// (`Body::check`), and each is the sample the check would take itself: on a spline prism with
/// its top rim rounded there is one sample to take per edge and round, but for the rails, whose
/// gap is the net's certified bound (no sample); once they are taken on
/// another kernel sharing the memos, none is left to take, and the gap each edge use reads from
/// the memo is, bit for bit, the gap a kernel with its memos off measures afresh. A check that
/// takes them side by side itself says what the kernel's full check (no memo) says of the same
/// body built again.
#[test]
fn a_rounds_gap_samples_taken_beside_the_check_are_the_checks_own() {
    use solidcore::topology::brep::validation::{
        check_brep_full, CheckLevel as Level, ValidityScope,
    };
    use solidcore::topology::edgeuse::p1 as eu1;
    all_fixes();
    // the check itself, its samples taken side by side, against the full check of a copy
    let checked = spline_prism_rim_rounded(1.5);
    let report = checked.check(CheckLevel::All).unwrap();
    // (on a second body built alike: the full check writes its gaps on what it checks)
    let alike = spline_prism_rim_rounded(1.5);
    let full = solidcore_ops::session::with_body("full check", &alike, |k, b| {
        let c = check_brep_full(k, b, Level::Level2, ValidityScope::Body)?;
        Ok(Some((c.lines(), c.is_valid())))
    })
    .unwrap()
    .unwrap();
    assert!(report.is_valid() && full.1, "{}", report.text);
    assert_eq!(report.failures, 0);
    assert!(full.0.is_empty(), "{:?}", full.0);

    let body = spline_prism_rim_rounded(2.0);
    solidcore_ops::session::with_body("gap samples", &body, |session, b| {
        // the blend checked its result (solidcore#3370): the gaps it measured are stored on the
        // edge uses, and its faces are clean in the session's memos. A kernel with memos of its
        // own, the stored gaps dropped, reads the round as a body no check has seen.
        let k = &mut Kernel {
            fixes: session.fixes,
            certify_geometry: session.certify_geometry,
            ..Kernel::default()
        };
        let all: Vec<EdgeuseId> = b.edgeuses().iter().map(|(eu, _)| eu).collect();
        for eu in all {
            b.edgeuse_mut(eu)?.max_edge_face_gap = solidcore::heal::gap::EdgeFaceGap::new();
        }
        let samples = eu1::blend_gap_samples(k, b, 2, false)?;
        // every edge use on a round: its two rails and the edges across it
        let mut uses = Vec::new();
        for &f in b.face_list() {
            let on_round = b
                .face(f)?
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::ProceduralBlend(_)));
            let Some(fu) = solidcore::topology::face::p2::upward_faceuse(b, f)? else {
                continue;
            };
            if on_round {
                for eu in eu1::faceuse_edgeuses(b, fu, false, None)? {
                    if eu1::has_edge_face_gap(b, eu)? && eu1::face(b, eu)? == Some(f) {
                        uses.push(eu);
                    }
                }
            }
        }
        // the rails take their gap from the net's certificate, with no sample
        // (`a_rounds_rails_take_their_gap_from_the_nets_certificate`): the samples are the
        // other edges'
        let mut rails = 0;
        for &eu in &uses {
            if eu1::blend_rail_gap(k, b, eu)?.is_some() {
                rails += 1;
            }
        }
        assert!(rails >= 4, "two rails per round: {rails}");
        assert!(
            samples.len() <= uses.len() - rails,
            "{} of {} less {rails} rails",
            samples.len(),
            uses.len()
        );
        let mut other = Kernel {
            fixes: k.fixes,
            certify_geometry: k.certify_geometry,
            ..Kernel::default()
        };
        other.share_memos(&k.shared_memos());
        for s in &samples {
            s.take(&other)?;
        }
        assert!(
            eu1::blend_gap_samples(k, b, 2, false)?.is_empty(),
            "every sample is held"
        );
        let fresh = Kernel {
            fixes: k.fixes,
            certify_geometry: k.certify_geometry,
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        for eu in uses {
            let held = eu1::calc_max_edge_face_gap(k, b, eu, false)?;
            let afresh = eu1::calc_max_edge_face_gap(&fresh, b, eu, false)?;
            assert_eq!(
                held.gap_3d.to_bits(),
                afresh.gap_3d.to_bits(),
                "{eu:?}: {} against {}",
                held.gap_3d,
                afresh.gap_3d
            );
        }
        Ok(Some(()))
    })
    .unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
}

/// SolidCraft #26813's body: the cone of radius 100 at z 0 and 50 at z 100, cut by the
/// upright flat y = 50, which touches the top rim at (0, 50, 100) only; and the tangent chain
/// of the flat's edge on the cone, which runs on round the rim there.
fn cone_with_a_flat_touching_its_rim() -> (Body, Vec<usize>) {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    let cone = make_cone([0.0; 3], 100.0, 50.0, 100.0).unwrap();
    let beyond = make_box([-150.0, 50.0, -10.0], [300.0, 200.0, 120.0]).unwrap();
    let body = boolean(cone, beyond, BooleanOp::Subtract).unwrap().unwrap();
    // the flat's edge at z 50, where the cone's radius is 75
    let pick = edge_at(&body, [3125.0_f64.sqrt(), 50.0, 50.0]);
    let chain = tangent_chain(&body, None, &[pick], &[], PI / 360.0).unwrap();
    (body, chain.members)
}

/// The volume of [`cone_with_a_flat_touching_its_rim`] with its chain rounded at whole radii
/// 1 to 20, by hand (index r - 1), and of the body before, 1 602 067.7916.
///
/// The body is convex: K = {rho <= 100 - z/2} ∩ {y <= 50} ∩ {z <= 100} ∩ {z >= 0}. Rounding
/// convex edges with one ball is the opening by that ball, the union of the balls of radius r
/// inside (docs/generic-blend.md §3.2); the bottom's edges are not rounded, so it is the
/// opening of K without its bottom, cut at z = 0. The balls' centres fill
/// E = {rho <= a - z/2} ∩ {y <= b} ∩ {z <= c}, a = 100 - r sqrt(5)/2, b = 50 - r, c = 100 - r
/// (each face moved in by r). E has three edges above the bottom: the rim circle of radius
/// rho0 = a - c/2 at z = c, where y <= b; the hyperbola x^2 = (a - z/2)^2 - b^2 on y = b, both
/// branches below z = c; and, between them, the segment |x| <= x0 = sqrt(rho0^2 - b^2) on
/// y = b, z = c, although the flat and the top share no edge of K: its balls roll on those two
/// planes alone. It has two vertices, (±x0, b, c), whose balls touch all three faces.
///
/// A point of K outside the opening is q + d n, q its nearest point of E, on one of those
/// edges or vertices, n a unit normal of E there and r < d <= D(q, n), where the ray leaves K
/// (and z >= 0). So the volume removed is, over the three edges,
/// ∫∫ [d^2/2 - k d^3/3] from r to D dphi ds (s the edge's arc length, phi the angle of n
/// between the two faces' normals, k the edge's curvature vector's part along n; zero on the
/// segment, -cos(angle to the horizontal)/rho0 on the rim), plus over each vertex
/// ∫ (D^3 - r^3)/3 domega on the spherical triangle of the three faces' normals. D is the
/// least positive root of the three faces' equations along the ray, a quadratic at most. The
/// integrals were taken by adaptive quadrature to 1e-4 mm^3. At r = 10: hyperbola 952.8072,
/// rim 1728.6328, segment 694.5434, vertices 41.6478, together 3417.6312.
///
/// Every whole radius to 20 fits: the top keeps a disc of radius rho0 >= 37.6 less its
/// segment beyond y = b, the flat keeps its width (173.2 at the bottom against 2 r), and the
/// ball fits inside the cone, whose least radius of curvature is 50 sqrt(5)/2 = 55.9 at the
/// rim.
const TOUCHING_FLAT_ROUNDED: [f64; 20] = [
    1_602_037.276_0,
    1_601_943.114_4,
    1_601_782.635_0,
    1_601_553.751_2,
    1_601_254.641_1,
    1_600_883.637_8,
    1_600_439.173_0,
    1_599_919.743_3,
    1_599_323.885_6,
    1_598_650.160_3,
    1_597_897.137_0,
    1_597_063.382_1,
    1_596_147.448_9,
    1_595_147.867_6,
    1_594_063.135_9,
    1_592_891.709_7,
    1_591_631.994_5,
    1_590_282.335_3,
    1_588_841.007_0,
    1_587_306.203_6,
];

/// The rounded body at radius `r`: valid, of seven faces more than before (the two rounds
/// along the flat's edge, the rim's torus in its two pieces, the cylinder between the flat
/// and the top and the two balls at its ends), all reported as made, and of the volume
/// derived by hand, to 2e-3 mm^3 (the quadrature's 1e-4 and the volume's own tolerance).
fn touching_flat_rounds_as_derived(r: usize) {
    all_fixes();
    let (body, chain) = cone_with_a_flat_touching_its_rim();
    assert!((volume(&body) - 1_602_067.791_6).abs() < 1e-3);
    let faces = body.counts().unwrap()[0];
    let made = blend(
        &body,
        Blend::Round,
        &chain,
        &[r as f64],
        &[],
        Corners::Filled,
    )
    .unwrap_or_else(|e| panic!("r {r}: {e}"));
    assert!(body.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
    assert_eq!(body.counts().unwrap()[0], faces + 7, "r {r}");
    assert_eq!(made.dropped, vec![false; chain.len()], "r {r}");
    assert_eq!(made.made.len(), 7, "r {r}: {:?}", made.made);
    let (v, expected) = (volume(&body), TOUCHING_FLAT_ROUNDED[r - 1]);
    assert!((v - expected).abs() < 2e-3, "r {r}: {v} against {expected}");
    // and read back from its record, as the next operation takes it
    let (record, _) = body.to_record().unwrap();
    let (read, _) = Body::from_record(&record, true).unwrap_or_else(|e| panic!("r {r}: {e}"));
    let report = read.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "r {r}: {report}");
}

/// SolidCraft #26813: where a flat just touches a cone's top rim, the flat's edge and the
/// rim, one tangent chain, round to the body one rolling ball leaves at every radius: the
/// radii that built another body (1 to 8), were refused as a face narrowing to a point (8, 13,
/// 14, 17, 18, 20 on one build or another) or failed the result's check (9 to 12, 15, 16, 19).
#[test]
fn a_flat_touching_a_cone_s_rim_rounds_with_it_at_small_radii() {
    for r in 1..=7 {
        touching_flat_rounds_as_derived(r);
    }
}

/// As [`a_flat_touching_a_cone_s_rim_rounds_with_it_at_small_radii`], radii 8 to 14.
#[test]
fn a_flat_touching_a_cone_s_rim_rounds_with_it_at_middle_radii() {
    for r in 8..=14 {
        touching_flat_rounds_as_derived(r);
    }
}

/// As [`a_flat_touching_a_cone_s_rim_rounds_with_it_at_small_radii`], radii 15 to 20.
#[test]
fn a_flat_touching_a_cone_s_rim_rounds_with_it_at_large_radii() {
    for r in 15..=20 {
        touching_flat_rounds_as_derived(r);
    }
}

/// The cut ahead of the rounds takes nothing but the wedge between the two faces. The body
/// of [`cone_with_a_flat_touching_its_rim`] with a block beside it (x from 92, clear of the
/// flat and the top by 0.1) and a bar from the block towards the touching point, from
/// x = 95 back to x = 89, of section y 49 to 49.8, z 99 to 99.8: inside the corner the
/// flat's plane and the top's plane make, outside the round of radius 5 between them. At
/// radius 5 the cut runs to x = 91.6 (the flat's outline reaches 86.6, and a radius more), so
/// the bar enters it through its end and through nothing else. The fillet is refused, naming
/// the corner, and the body is left as it was: the bar is not cut away.
#[test]
fn a_flat_touching_a_cone_s_rim_is_refused_where_the_cut_would_take_other_material() {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    all_fixes();
    let (body, _) = cone_with_a_flat_touching_its_rim();
    let block = make_box([92.0, 0.0, 0.0], [48.0, 49.9, 99.9]).unwrap();
    let body = boolean(body, block, BooleanOp::Union).unwrap().unwrap();
    let bar = make_box([89.0, 49.0, 99.0], [6.0, 0.8, 0.8]).unwrap();
    let body = boolean(body, bar, BooleanOp::Union).unwrap().unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let pick = edge_at(&body, [3125.0_f64.sqrt(), 50.0, 50.0]);
    let chain = tangent_chain(&body, None, &[pick], &[], PI / 360.0)
        .unwrap()
        .members;
    let (faces, before) = (body.counts().unwrap()[0], volume(&body));
    let refused = blend(&body, Blend::Round, &chain, &[5.0], &[], Corners::Filled);
    match refused {
        Err(Error::CornerUnsupported { at: Some(at), .. }) => {
            assert!(
                at[0].abs() < 1e-6 && (at[1] - 50.0).abs() < 1e-6 && (at[2] - 100.0).abs() < 1e-6
            );
        }
        other => panic!("expected the corner refused, got {other:?}"),
    }
    assert_eq!(body.counts().unwrap()[0], faces);
    assert!((volume(&body) - before).abs() < 1e-9);
}

/// A round's rail on its own round takes its edge/face gap from the net's certificate
/// (`blend_rail_gap`), with no drop onto the exact definition: the rail is the net's row of its
/// foot on the net's own parameter, so the gap is the net's certified bound plus rounding. It is
/// at least every gap the samples find (each drop onto S is a point of S, so no sample is
/// farther than the bound proves), and the gap the edge use reports is that bound, bit for bit.
#[test]
fn a_rounds_rails_take_their_gap_from_the_nets_certificate() {
    use solidcore::query::api_queries::edge_face_gap_samples;
    use solidcore::topology::edgeuse::p1 as eu1;
    all_fixes();
    let body = spline_prism_rim_rounded(2.0);
    solidcore_ops::session::with_body("rail gaps", &body, |k, b| {
        let mut rails = 0;
        for &f in &b.face_list().to_vec() {
            let bound = match b
                .face(f)?
                .surface
                .as_ref()
                .map(solidcore::surface::surface::Surface::kind)
            {
                Some(SurfaceKind::ProceduralBlend(blend)) => blend.def.bound,
                _ => continue,
            };
            let Some(fu) = solidcore::topology::face::p2::upward_faceuse(b, f)? else {
                continue;
            };
            for eu in eu1::faceuse_edgeuses(b, fu, false, None)? {
                if !eu1::has_edge_face_gap(b, eu)? || eu1::face(b, eu)? != Some(f) {
                    continue;
                }
                let Some(rail) = eu1::blend_rail_gap(k, b, eu)? else {
                    continue;
                };
                rails += 1;
                // the bound, and the Hausdorff distance of the rail from its row at rounding
                // (the part is 40 mm across: a few hundred ulps of 40 are under 1e-11)
                assert!(
                    rail.gap_3d >= bound,
                    "{eu:?}: {} under {bound}",
                    rail.gap_3d
                );
                assert!(
                    rail.gap_3d - bound < 1e-11,
                    "{eu:?}: {} against {bound}",
                    rail.gap_3d
                );
                let e = eu1::edge(b, eu)?.unwrap();
                let sampled = edge_face_gap_samples(k, b, e, f)?
                    .iter()
                    .map(|s| s.distance.value)
                    .fold(0.0_f64, f64::max);
                assert!(
                    sampled <= rail.gap_3d,
                    "{eu:?}: sampled {sampled} past {}",
                    rail.gap_3d
                );
                let gap = eu1::calc_max_edge_face_gap(k, b, eu, false)?;
                assert_eq!(gap.gap_3d.to_bits(), rail.gap_3d.to_bits(), "{eu:?}");
            }
        }
        assert!(rails >= 4, "two rails per round: {rails}");
        Ok(Some(()))
    })
    .unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
}

/// A net built with "Certify geometry" off states a bound measured at the quarters of each of
/// its spans, so a rail takes it only over five or more whole spans (where the gap function
/// samples those same points or fewer): over fewer, or from part of a span, the rail's gap is
/// sampled as before (`rail_distance` gives none). A certified net's proved bound holds over any
/// part of the rail.
#[test]
fn a_rails_stated_bound_is_taken_only_over_five_whole_spans() {
    use solidcore::nurbs::b_spline_surface::SurfParamType;
    use solidcore::topology::edgeuse::p1 as eu1;
    all_fixes();
    let body = spline_prism_rim_rounded(2.0);
    let (record, _) = body.to_record().unwrap();
    let unchecked: Vec<usize> = record
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| matches!(f.surface, solidcore_record::brep::Surface::Blend { .. }))
        .map(|(i, _)| i)
        .collect();
    assert!(
        !unchecked.is_empty(),
        "the rounded rim's record holds no blend face"
    );
    // (the same body twice: read with its nets' bounds stated, and as built, proved)
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (stated, _) =
        solidcore_convert::brep::to_kernel_unchecked(&mut k, &record, true, &unchecked).unwrap();
    let mut checked = 0;
    for &f in stated.face_list() {
        let Some(SurfaceKind::ProceduralBlend(blend)) = stated
            .face(f)
            .unwrap()
            .surface
            .as_ref()
            .map(solidcore::surface::surface::Surface::kind)
        else {
            continue;
        };
        assert!(
            blend.is_uncertified(),
            "read unchecked, the net states its bound"
        );
        let Some(fu) = solidcore::topology::face::p2::upward_faceuse(&stated, f).unwrap() else {
            continue;
        };
        for eu in eu1::faceuse_edgeuses(&stated, fu, false, None).unwrap() {
            if eu1::face(&stated, eu).unwrap() != Some(f) {
                continue;
            }
            // a whole rail: hundreds of spans, its stated bound taken
            let Some(rail) = eu1::blend_rail_gap(&k, &stated, eu).unwrap() else {
                continue;
            };
            let e = eu1::edge(&stated, eu).unwrap().unwrap();
            let Some(solidcore::curve::curve::CurveKind::BSpline(curve)) = stated
                .edge(e)
                .unwrap()
                .curve
                .as_ref()
                .map(solidcore::curve::curve::Curve::kind)
            else {
                panic!("a rail is a B-spline");
            };
            let at = rail.face_uv.y;
            let (breaks, _) = curve.knots(None).unwrap();
            assert!(
                breaks.len() > 8,
                "a spline rim's rail has many spans: {}",
                breaks.len()
            );
            let short = [breaks[0], breaks[4]];
            let part = [0.5 * (breaks[0] + breaks[1]), breaks[7]];
            let whole = [breaks[0], breaks[6]];
            let distance = |iv| {
                blend
                    .rail_distance(curve, iv, SurfParamType::V, at)
                    .unwrap()
            };
            assert!(distance(short).is_none(), "four whole spans: sampled");
            assert!(
                distance(part).is_none(),
                "part of a span at the start: sampled"
            );
            assert!(
                distance(whole).is_some(),
                "six whole spans: the stated bound"
            );
            checked += 1;
        }
    }
    assert!(checked >= 4, "two rails per round: {checked}");
    // the certified nets: their proved bound over any part of the rail
    solidcore_ops::session::with_body("proved rails", &body, |k, b| {
        let mut proved = 0;
        for &f in &b.face_list().to_vec() {
            let Some(SurfaceKind::ProceduralBlend(blend)) = b
                .face(f)?
                .surface
                .as_ref()
                .map(solidcore::surface::surface::Surface::kind)
            else {
                continue;
            };
            if blend.is_uncertified() {
                continue;
            }
            let Some(fu) = solidcore::topology::face::p2::upward_faceuse(b, f)? else {
                continue;
            };
            for eu in eu1::faceuse_edgeuses(b, fu, false, None)? {
                let Some(rail) = eu1::blend_rail_gap(k, b, eu)? else {
                    continue;
                };
                let e = eu1::edge(b, eu)?.unwrap();
                let Some(solidcore::curve::curve::CurveKind::BSpline(curve)) = b
                    .edge(e)?
                    .curve
                    .as_ref()
                    .map(solidcore::curve::curve::Curve::kind)
                else {
                    continue;
                };
                let (breaks, _) = curve.knots(None)?;
                let part = [0.5 * (breaks[0] + breaks[1]), breaks[2]];
                let d = blend.rail_distance(curve, part, SurfParamType::V, rail.face_uv.y)?;
                assert!(d.is_some(), "a proved bound holds over part of the rail");
                proved += 1;
            }
        }
        assert!(proved >= 4, "two rails per round: {proved}");
        Ok(Some(()))
    })
    .unwrap();
}

/// Mixed-convexity valence-3 corners between planes (`2 convex + 1 concave` V-notch and
/// the dual `2 concave + 1 convex` boss on a plate) must produce the exact ring torus of
/// major radius `R + r` and minor radius `r` across all wedge angles and vertical radii
/// `R < R_fold`, `R == R_fold`, and `R > R_fold` (where `R_fold = r sin(theta) / (1 - sin(theta))`),
/// including record round-trip validation and multi-corner `blend_with_turns` selections.
#[test]
fn mixed_valence3_saddle_torus_exact_volume() {
    use solidcore_ops::blend::{blend_with_turns, EdgeTurn};
    use solidcore_ops::Contract;

    let l = 30.0_f64;
    let w = 12.0_f64;
    let back_x = 25.0_f64;
    let h = 10.0_f64;
    let r = 2.0_f64;
    let pi = PI;

    let rel = |got: f64, want: f64| (got - want).abs() / want.abs().max(1.0);
    let dist_to_surface = |b: &Body, p: [f64; 3]| -> f64 {
        let (rec, order) = b.to_record().unwrap();
        let faces: Vec<usize> = (0..rec.faces.len()).collect();
        b.closest_to_point(&order, &faces, &[], p)
            .unwrap()
            .unwrap()
            .distance
    };

    // Square-ended V-notched prism: notch vertex at (0, 0) opening toward -X with interior
    // wedge angle `wedge_deg`, notch walls of length `l` ending square (90 deg) onto side
    // walls of width `w`.
    let make_v_notch = |wedge_deg: f64| -> Body {
        let theta = (0.5 * wedge_deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let p1 = [-l * ct, l * st, 0.0];
        let p2 = [-l * ct, -l * st, 0.0];
        let q1 = [p1[0] + w * st, p1[1] + w * ct, 0.0];
        let q2 = [p2[0] + w * st, p2[1] - w * ct, 0.0];
        let pts = [
            p1,
            [0.0, 0.0, 0.0],
            p2,
            q2,
            [back_x, q2[1], 0.0],
            [back_x, q1[1], 0.0],
            q1,
        ];
        let profile: Vec<Curve> = (0..pts.len())
            .map(|i| Curve::Line {
                start: pts[i],
                end: pts[(i + 1) % pts.len()],
            })
            .collect();
        extrude(
            &profile,
            [0.0, 0.0, 1.0],
            h,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };

    // Exact Pappus volume delta for rounding the vertical edge (radius `big_r`) and the two
    // square-ended horizontal walls of length `l` (radius `r`):
    //   delta_vert   = H * R^2 * (cot(theta) - (pi - 2*theta)/2)
    //   delta_legs   = 2 * (L - R * cot(theta)) * r^2 * (1 - pi/4)
    //   delta_saddle = (pi - 2*theta) * (R * r^2 * (1 - pi/4) + r^3 * (5/6 - pi/4))
    // Concave notch: V0 + delta_vert - delta_legs - delta_saddle.
    // Dual boss:     V0 - delta_vert + delta_legs + delta_saddle.
    let saddle_deltas = |wedge_deg: f64, big_r: f64| -> (f64, f64, f64) {
        let theta = (0.5 * wedge_deg).to_radians();
        let alpha = pi - 2.0 * theta;
        let cot = theta.cos() / theta.sin();
        let dv_vert = h * big_r * big_r * (cot - 0.5 * alpha);
        let dv_legs = 2.0 * (l - big_r * cot) * r * r * (1.0 - 0.25 * pi);
        let dv_saddle =
            alpha * (big_r * r * r * (1.0 - 0.25 * pi) + r * r * r * (5.0 / 6.0 - 0.25 * pi));
        (dv_vert, dv_legs, dv_saddle)
    };

    // 0. Fold-threshold dispatch: at 45 deg with r = 2.0, R_fold = 2 * sin(22.5 deg) /
    //    (1 - sin(22.5 deg)) ~= 1.2398 mm. Below R_fold (R = 1.0) the planner declines so the
    //    single pass runs unchanged; past R_fold (R = 1.5) the planner takes the two passes.
    {
        use solidcore::blend::blend_corner::mixed_saddle::{mixed_saddle_plan, MixedSaddlePlan};

        let deg = 45.0_f64;
        let theta = (0.5 * deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let base_vol = make_v_notch(deg).volume(1e-10).unwrap();
        for &(big_r, expect_two_pass) in &[(1.0_f64, false), (1.5_f64, true)] {
            let b = make_v_notch(deg);
            let edges = [
                edge_at(&b, [-0.5 * l * ct, 0.5 * l * st, h]),
                edge_at(&b, [-0.5 * l * ct, -0.5 * l * st, h]),
                edge_at(&b, [0.0, 0.0, 0.5 * h]),
            ];
            let (k_plan, mut brep_plan) = kernel_copy(&b);
            let picked: Vec<_> = edges.iter().map(|&i| brep_plan.edge_list()[i]).collect();
            let plan = mixed_saddle_plan(&k_plan, &mut brep_plan, &picked, &[r, r, big_r]).unwrap();
            assert_eq!(
                matches!(plan, MixedSaddlePlan::Passes(_)),
                expect_two_pass,
                "45deg R={big_r}: expected two_pass={expect_two_pass}"
            );

            blend_with(
                &b,
                Blend::Round,
                &edges,
                &[r, r, big_r],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .unwrap_or_else(|e| panic!("45deg fold-split R={big_r}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            assert_eq!(
                b.counts().unwrap(),
                [13, 31, 20],
                "45deg fold-split R={big_r}: face/edge/vertex counts"
            );
            let (dv_vert, dv_legs, dv_saddle) = saddle_deltas(deg, big_r);
            let want = base_vol + dv_vert - dv_legs - dv_saddle;
            let got = b.volume(1e-10).unwrap();
            assert!(
                rel(got, want) < 1e-9,
                "45deg fold-split R={big_r}: volume {got:.9} vs exact {want:.9}"
            );
        }
    }

    // 1. Concave V-notch across acute, right, and obtuse angles, including:
    //    - 30 deg / 45 deg for R < R_fold, R > R_fold (R < r, R = r, R > r)
    //    - 60 deg at R = 2.0 (exact R == R_fold singularity)
    //    - 90 deg at R = 5.0 (past right-angle R_fold = 2*(sqrt(2)+1) = 4.8284)
    //    - 120 deg obtuse
    let notch_cases: &[(f64, &[f64])] = &[
        (30.0, &[1.0, 2.0, 3.0]),
        (45.0, &[1.0, 1.5, 2.0, 3.0]),
        (60.0, &[1.0, 2.0, 3.0]),
        (90.0, &[1.0, 2.0, 5.0]),
        (120.0, &[2.0, 3.0]),
    ];
    let inv_sqrt2 = std::f64::consts::FRAC_1_SQRT_2;
    for &(deg, radii) in notch_cases {
        let theta = (0.5 * deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let base_vol = make_v_notch(deg).volume(1e-10).unwrap();
        for &big_r in radii {
            let b = make_v_notch(deg);
            let edges = [
                edge_at(&b, [-0.5 * l * ct, 0.5 * l * st, h]),
                edge_at(&b, [-0.5 * l * ct, -0.5 * l * st, h]),
                edge_at(&b, [0.0, 0.0, 0.5 * h]),
            ];
            let contract = if (deg - 45.0).abs() < 1e-9 && (big_r - 2.0).abs() < 1e-9 {
                Contract::Proved
            } else {
                Contract::Closed
            };
            let blended = blend_with(
                &b,
                Blend::Round,
                &edges,
                &[r, r, big_r],
                &[],
                Corners::Filled,
                BlendOptions {
                    contract,
                    ..BlendOptions::default()
                },
            )
            .unwrap_or_else(|e| panic!("notch {deg}deg R={big_r}: {e:?}"));

            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "notch {deg}deg R={big_r}: CheckLevel::All invalid"
            );
            assert_eq!(
                b.counts().unwrap(),
                [13, 31, 20],
                "notch {deg}deg R={big_r}: topology counts"
            );
            // Every curved blend face (pass-1 concave cylinder + pass-2 top cylinders & saddle
            // torus) must be reported in `Blended::made` even when pass 2 rebuilds pass 1's face.
            let (_, brep) = kernel_copy(&b);
            let non_planar: Vec<usize> = brep
                .face_list()
                .iter()
                .enumerate()
                .filter(|(_, &f)| {
                    !matches!(
                        solidcore::topology::face::p2::surface(&brep, f)
                            .unwrap()
                            .map(solidcore::surface::surface::Surface::kind),
                        Some(SurfaceKind::Plane(_))
                    )
                })
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                non_planar.len(),
                4,
                "notch {deg}deg R={big_r}: 4 curved faces"
            );
            for &idx in &non_planar {
                assert!(
                    blended.made.contains(&idx),
                    "notch {deg}deg R={big_r}: curved blend face {idx} missing from made {:?}",
                    blended.made
                );
            }

            // Round-trip through record to catch non-monotonic B-spline control points.
            let (rec, _) = b.to_record().unwrap();
            let (rt, _) = Body::from_record(&rec, false).unwrap();
            assert!(
                rt.check(CheckLevel::All).unwrap().is_valid(),
                "notch {deg}deg R={big_r}: record round-trip invalid"
            );

            let (dv_vert, dv_legs, dv_saddle) = saddle_deltas(deg, big_r);
            let want = base_vol + dv_vert - dv_legs - dv_saddle;
            let got = b.volume(1e-10).unwrap();
            assert!(
                rel(got, want) < 1e-9,
                "notch {deg}deg R={big_r}: volume {got:.9} vs exact {want:.9}"
            );

            // Probe exact concave vertical cylinder and exact saddle torus crest.
            let c_x = -big_r / st;
            let p_cyl = [c_x + big_r, 0.0, 0.5 * h];
            let p_torus = [
                c_x + big_r + r * (1.0 - inv_sqrt2),
                0.0,
                h - r * (1.0 - inv_sqrt2),
            ];
            assert!(
                dist_to_surface(&b, p_cyl) < 1e-6,
                "notch {deg}deg R={big_r}: cylinder probe miss"
            );
            assert!(
                dist_to_surface(&b, p_torus) < 1e-6,
                "notch {deg}deg R={big_r}: saddle torus probe miss"
            );
        }
    }

    // 2. Dual acute boss standing on a plate (2 concave floor rounds r=2 + 1 convex vertical R):
    //    kite profile has exact 90-degree far corners at P1 and P2 so the Pappus formula is exact.
    let make_boss_on_plate = |wedge_deg: f64| -> Body {
        let theta = (0.5 * wedge_deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let plate = make_box([-20.0, -35.0, -5.0], [80.0, 70.0, 5.0]).unwrap();
        let pts = [
            [0.0, 0.0, 0.0],
            [l * ct, -l * st, 0.0],
            [l / ct, 0.0, 0.0],
            [l * ct, l * st, 0.0],
        ];
        let profile: Vec<Curve> = (0..pts.len())
            .map(|i| Curve::Line {
                start: pts[i],
                end: pts[(i + 1) % pts.len()],
            })
            .collect();
        let boss = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            h,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        solidcore_ops::boolean::boolean(plate, boss, solidcore_ops::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };

    for &(deg, big_r) in &[(45.0_f64, 1.0_f64), (45.0, 2.0), (45.0, 3.0), (60.0, 2.0)] {
        let theta = (0.5 * deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let base_vol = make_boss_on_plate(deg).volume(1e-10).unwrap();
        let b = make_boss_on_plate(deg);
        let edges = [
            edge_at(&b, [0.5 * l * ct, -0.5 * l * st, 0.0]),
            edge_at(&b, [0.5 * l * ct, 0.5 * l * st, 0.0]),
            edge_at(&b, [0.0, 0.0, 0.5 * h]),
        ];
        blend_with(
            &b,
            Blend::Round,
            &edges,
            &[r, r, big_r],
            &[],
            Corners::Filled,
            BlendOptions {
                contract: Contract::Proved,
                ..BlendOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("boss {deg}deg R={big_r}: {e:?}"));

        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "boss {deg}deg R={big_r}: CheckLevel::All invalid"
        );
        let (rec, _) = b.to_record().unwrap();
        let (rt, _) = Body::from_record(&rec, false).unwrap();
        assert!(
            rt.check(CheckLevel::All).unwrap().is_valid(),
            "boss {deg}deg R={big_r}: record round-trip invalid"
        );

        let (dv_vert, dv_legs, dv_saddle) = saddle_deltas(deg, big_r);
        let want = base_vol - dv_vert + dv_legs + dv_saddle;
        let got = b.volume(1e-10).unwrap();
        assert!(
            rel(got, want) < 1e-9,
            "boss {deg}deg R={big_r}: volume {got:.9} vs exact {want:.9}"
        );

        let c_x = big_r / st;
        let p_cyl = [c_x - big_r, 0.0, 0.5 * h];
        let p_torus = [
            c_x - (big_r + r * (1.0 - inv_sqrt2)),
            0.0,
            r * (1.0 - inv_sqrt2),
        ];
        assert!(
            dist_to_surface(&b, p_cyl) < 1e-6,
            "boss {deg}deg R={big_r}: cylinder probe miss"
        );
        assert!(
            dist_to_surface(&b, p_torus) < 1e-6,
            "boss {deg}deg R={big_r}: saddle torus probe miss"
        );
    }

    // 3. Multi-corner `blend_with_turns` selection combining the 45-degree concave V-notch
    //    saddle corner with adjacent 2-edge mitred turns and 3-edge convex corners simultaneously.
    for &big_r in &[1.0_f64, 2.0, 3.0] {
        let deg = 45.0_f64;
        let theta = (0.5 * deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let p1 = [-l * ct, l * st, 0.0];
        let p2 = [-l * ct, -l * st, 0.0];
        let q1 = [p1[0] + w * st, p1[1] + w * ct, 0.0];
        let q2 = [p2[0] + w * st, p2[1] - w * ct, 0.0];
        let b = make_v_notch(deg);
        let edges = [
            edge_at(&b, [0.5 * p1[0], 0.5 * p1[1], h]),
            edge_at(&b, [0.5 * p2[0], 0.5 * p2[1], h]),
            edge_at(&b, [0.5 * (p1[0] + q1[0]), 0.5 * (p1[1] + q1[1]), h]),
            edge_at(&b, [0.5 * (p2[0] + q2[0]), 0.5 * (p2[1] + q2[1]), h]),
            edge_at(&b, [0.0, 0.0, 0.5 * h]),
            edge_at(&b, [p1[0], p1[1], 0.5 * h]),
        ];
        let sizes = [r, r, r, r, big_r, 2.0];
        let turns = [
            EdgeTurn {
                turn: Turn::Mitre,
                group: 1,
            },
            EdgeTurn {
                turn: Turn::Mitre,
                group: 1,
            },
            EdgeTurn {
                turn: Turn::Mitre,
                group: 1,
            },
            EdgeTurn {
                turn: Turn::Mitre,
                group: 1,
            },
            EdgeTurn {
                turn: Turn::Auto,
                group: 2,
            },
            EdgeTurn {
                turn: Turn::Auto,
                group: 3,
            },
        ];
        blend_with_turns(
            &b,
            Blend::Round,
            &edges,
            &sizes,
            &turns,
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Mitre,
                contract: Contract::Proved,
                ..BlendOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("multi-corner R={big_r}: {e:?}"));
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "multi-corner R={big_r}: CheckLevel::All invalid"
        );
        let c_x = -big_r / st;
        let p_torus = [
            c_x + big_r + r * (1.0 - inv_sqrt2),
            0.0,
            h - r * (1.0 - inv_sqrt2),
        ];
        assert!(
            dist_to_surface(&b, p_torus) < 1e-6,
            "multi-corner R={big_r}: saddle torus probe miss"
        );
    }

    // 4. Pass 2 taking the split-cleanup copy path (`without_splits_with_ends` -> `splits_out_at`)
    //    must preserve pass 1's surviving concave cylinder face in `Blended::made` without
    //    dropping it or substituting an unrelated face whose new ID matches pass 1's pre-copy ID.
    {
        use solidcore_ops::split::{split_faces, Tool};

        let deg = 45.0_f64;
        let theta = (0.5 * deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let raw = make_v_notch(deg);
        let (_, order) = raw.to_record().unwrap();
        let top_face = raw
            .face_at(&order, [-5.0 * ct, 5.0 * st + 2.0, h], 1e-4)
            .unwrap()
            .unwrap();
        let wall_face = raw
            .face_at(&order, [-0.5 * l * ct, 0.5 * l * st, 0.5 * h], 1e-4)
            .unwrap()
            .unwrap();
        // Split at s = 22 mm along the upper notch edge (perpendicular to it); the plane crosses
        // the lower notch line at 22*sqrt(2) = 31.11 mm > L = 30 mm, leaving `top_b` untouched.
        let s_split = 22.0_f64;
        let (split_body, _) = split_faces(
            &raw,
            &order,
            &[top_face, wall_face],
            &[Tool {
                surface: solidcore_record::brep::Surface::Plane {
                    origin: [-s_split * ct, s_split * st, 0.0],
                    u_axis: [st, ct, 0.0],
                    v_axis: [0.0, 0.0, 1.0],
                },
                domain: [[-50.0, 50.0], [-50.0, 50.0]],
            }],
        )
        .unwrap()
        .unwrap();

        let top_a_near = edge_at(&split_body, [-0.5 * s_split * ct, 0.5 * s_split * st, h]);
        let top_a_far = edge_at(
            &split_body,
            [-0.5 * (s_split + l) * ct, 0.5 * (s_split + l) * st, h],
        );
        let top_b = edge_at(&split_body, [-0.5 * l * ct, -0.5 * l * st, h]);
        let odd = edge_at(&split_body, [0.0, 0.0, 0.5 * h]);
        assert_ne!(
            top_a_near, top_a_far,
            "upper notch edge must be split into two collinear picks"
        );

        let blended = blend_with(
            &split_body,
            Blend::Round,
            &[top_a_near, top_a_far, top_b, odd],
            &[r, r, r, 2.0],
            &[],
            Corners::Filled,
            BlendOptions {
                contract: Contract::Proved,
                ..BlendOptions::default()
            },
        )
        .unwrap();

        assert!(split_body.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(
            split_body.counts().unwrap()[0],
            13,
            "pass-2 split cleanup should remove both coplanar splits (9 planes + 4 blend faces)"
        );
        let (dv_vert, dv_legs, dv_saddle) = saddle_deltas(deg, 2.0);
        let want = raw.volume(1e-10).unwrap() + dv_vert - dv_legs - dv_saddle;
        let got = split_body.volume(1e-10).unwrap();
        assert!(
            rel(got, want) < 1e-9,
            "split notch volume {got:.9} vs exact {want:.9}"
        );

        let (_, brep) = kernel_copy(&split_body);
        let non_planar: Vec<usize> = brep
            .face_list()
            .iter()
            .enumerate()
            .filter(|(_, &f)| {
                !matches!(
                    solidcore::topology::face::p2::surface(&brep, f)
                        .unwrap()
                        .map(solidcore::surface::surface::Surface::kind),
                    Some(SurfaceKind::Plane(_))
                )
            })
            .map(|(i, _)| i)
            .collect();
        assert_eq!(non_planar.len(), 4, "expected 4 curved blend faces");
        for &idx in &non_planar {
            assert!(
                blended.made.contains(&idx),
                "pass-2 split cleanup dropped blend face {idx} from Blended::made {:?}",
                blended.made
            );
        }
        // Untouched planar faces (back face and notch walls) must never be misreported in `made`
        // due to pre-copy FaceId collisions after `splits_out_at`.
        let native_of_point = |pt: [f64; 3]| -> usize {
            let (k_chk, mut b_chk) = kernel_copy(&split_body);
            b_chk
                .face_list()
                .to_vec()
                .into_iter()
                .enumerate()
                .find(|(_, f)| {
                    solidcore::query::face::p1::point_on_face(
                        &k_chk,
                        &mut b_chk,
                        *f,
                        Vec3::new(pt[0], pt[1], pt[2]),
                        1e-4,
                    )
                    .unwrap()
                    .is_some()
                })
                .unwrap()
                .0
        };
        let untouched = [
            [back_x, 0.0, 0.5 * h],
            [-0.5 * s_split * ct, 0.5 * s_split * st, 0.5 * h],
            [-0.5 * l * ct, -0.5 * l * st, 0.5 * h],
        ];
        for pt in untouched {
            let idx = native_of_point(pt);
            assert!(
                !blended.made.contains(&idx),
                "untouched planar face {idx} at {pt:?} falsely reported in Blended::made {:?}",
                blended.made
            );
        }
    }
}

/// The upper half of a torus (centre circle radius 500, tube Ø1, turned 90° about Z) with a
/// Ø0.12 notch 0.25 deep centred on the outer rim of its flat face, and that rim and the notch's
/// edge on the flat face rounded at 0.05, as SolidCraft builds it (its
/// `issue_871_tests::a_small_round_on_a_large_thin_ring_is_not_refused_as_crossed`). The rim
/// round ends on the notch's wall. Each trim of an edge use runs over its edge's interval
/// (Edgeuse test 25, to 100 times the scaled zero of the interval's ends, as the check reads it),
/// and the whole body passes the level-2 check.
#[test]
fn a_rim_round_ending_on_a_notch_of_a_large_ring_keeps_its_trims_on_its_edges() {
    use solidcore::geom::tol::ScaledZero;
    use solidcore_ops::{boolean::boolean, make_torus, BooleanOp};
    use std::f64::consts::{FRAC_PI_2, TAU};
    all_fixes();
    let major = 500.0;
    let torus = make_torus([0.0; 3], major, 0.5).unwrap();
    let (c, s) = (FRAC_PI_2.cos(), FRAC_PI_2.sin());
    torus
        .transform(&[
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    let m = major + 2.0;
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let corners = [[-m, -m], [m, -m], [m, m], [-m, m]];
    let lower: Vec<Curve> = (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            line([a[0], a[1], -1.5], [b[0], b[1], -1.5])
        })
        .collect();
    let lower = extrude(
        &lower,
        [0.0, 0.0, 1.0],
        1.5,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let half = boolean(torus, lower, BooleanOp::Subtract).unwrap().unwrap();
    let start = 0.6131;
    let notch = extrude(
        &[Curve::Arc {
            center: [major + 0.5, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 0.06,
            start,
            end: start + TAU,
        }],
        [0.0, 0.0, 1.0],
        0.25,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let body = boolean(half, notch, BooleanOp::Subtract).unwrap().unwrap();
    let edges = [
        edge_at(&body, [0.0, -(major + 0.5), 0.0]),
        edge_at(&body, [major + 0.44, 0.0, 0.0]),
    ];
    blend_with(
        &body,
        Blend::Round,
        &edges,
        &[0.05, 0.05],
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Mitre,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    let (_, brep) = kernel_copy(&body);
    let mut worst = (0.0f64, 0.0f64);
    for (_, eu) in brep.edgeuses().iter() {
        let (Some(e), Some(trim)) = (eu.edge, eu.uv_trim_curve.as_ref()) else {
            continue;
        };
        let (on_edge, on_trim) = (brep.edge(e).unwrap().interval, trim.natural_interval());
        let gap = (on_trim.min() - on_edge.min())
            .abs()
            .max((on_trim.max() - on_edge.max()).abs());
        let allowed = 100.0 * on_edge.min().scaled_zero().max(on_edge.max().scaled_zero());
        if gap / allowed > worst.0 / worst.1.max(f64::MIN_POSITIVE) {
            worst = (gap, allowed);
        }
    }
    assert!(
        worst.0 <= worst.1,
        "a trim's interval is {:e} off its edge's, past {:e}",
        worst.0,
        worst.1
    );
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
}

/// T-4956 (<https://tickets.solidcraft.io/t/4956>, the reporter's design, shared as a test
/// case): a housing 174 x 110 with R20 upright corners and its bottom edges rounded R20, so each
/// bottom corner is a ball of R20 about (±67, ±35, 20) meeting the rounds of the long and short
/// sides tangentially, shelled, with a flange at each corner whose top is z = 12. At the corner
/// about (67, -35) the flange's top is rounded into the housing R5: that concave round touches
/// the ball along the circle z = 17.6 (its ball's centre is at z = 17, 25 from the corner's
/// centre, so it touches at 20 + (17 - 20) * 20 / 25), and the flange's side y = -35 is the
/// plane where the ball meets the short side's round. The record is the body SolidCraft's trace
/// gives the round (`tests/data/ticket_4956_housing.bodies.json.gz`).
fn ticket_4956_housing() -> Body {
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/ticket_4956_housing.bodies.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b1"].clone()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// T-4956: an R5 round on that flange's top outline (the reporter's 9 picks, from its side
/// x = 42 round to its side y = -35, each run on up its side over the concave round's end).
/// At y = -35 it ends at the vertex where that plane cuts the circle z = 17.6, where the
/// concave round, the ball and the short side's round meet: the rail on the concave round
/// ends on the circle (a tangent end, the concave round touching the ball there), the rail on
/// the side on the ball's section circle in y = -35. The face across the circle is the ball,
/// and the short side's round lies between it and that section circle, but the ball's sphere
/// holds the section circle too (the two meet tangentially along it): the round ends on the
/// ball, its end edge on the sphere and the piece of the ball it uncovers the ball's own
/// surface.
///
/// It was ended on a plane through the vertex and both rail ends instead, with a free patch
/// between that plane's cut and the vertex, 0.63 mm inside the ball, whose trims needed a
/// 7 mm tolerance: SolidCraft refused the result (a vertex tolerance over 1 mm).
#[test]
fn a_round_ending_where_a_ball_runs_on_smoothly_past_its_side_edge_ends_on_the_ball() {
    rig_fixes();
    let b = ticket_4956_housing();
    let widest = |b: &Body| {
        let (r, _) = b.to_record().unwrap();
        r.vertices
            .iter()
            .map(|v| v.tolerance)
            .chain(r.edges.iter().map(|e| e.tolerance))
            .fold(0.0, f64::max)
    };
    let (before_tolerance, before) = (widest(&b), volume(&b));
    let picks = [
        [102.0, -65.0, 12.0],
        [100.535_533_905_932_74, -36.464_466_094_067_26, 12.0],
        [
            100.535_533_905_932_72,
            -93.535_533_905_932_72,
            11.999_999_999_999_998,
        ],
        [94.409_673_645_990_84, -35.0, 12.0],
        [72.0, -95.0, 12.0],
        [
            88.077_689_905_207_7,
            -34.999_999_999_999_986,
            13.683_375_209_644_6,
        ],
        [43.464_466_094_067_26, -93.535_533_905_932_74, 12.0],
        [42.0, -74.909_673_645_990_86, 12.0],
        [42.0, -56.077_689_905_207_77, 13.683_375_209_644_6],
    ];
    let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
    blend_with(
        &b,
        Blend::Round,
        &edges,
        &[5.0],
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::MitreFirst,
            ..BlendOptions::default()
        },
    )
    .unwrap_or_else(|e| panic!("the flange's top round does not build: {e:?}"));
    assert!(b.is_manifold_solid().unwrap());
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    // every picked edge is convex: the rounds take material off
    assert!(volume(&b) < before, "{} {before}", volume(&b));
    // the ends are exact: nothing needs a tolerance wider than the input's
    let after_tolerance = widest(&b);
    assert!(
        after_tolerance <= before_tolerance,
        "{after_tolerance} {before_tolerance}"
    );
    // the round's end edge: the one edge from the ball's section circle (y = -35) to the
    // circle z = 17.6, with both ends on the ball and its middle past both; all of it on the
    // ball's sphere
    let centre = Vec3::new(67.0, -35.0, 20.0);
    let (k, brep) = kernel_copy(&b);
    let mut ends = 0;
    for &e in brep.edge_list() {
        let c = edge::curve(&brep, e).unwrap().unwrap();
        let ivl = edge::interval(&brep, e).unwrap();
        let points: Vec<Vec3> = (0..=16_u32)
            .map(|i| {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 16.0;
                c.evaluate_point(&k, t).unwrap()
            })
            .collect();
        let off_ball = |p: &Vec3| (p.distance(centre) - 20.0).abs();
        let mid = points[8];
        if off_ball(&points[0]) > 1e-6
            || off_ball(&points[16]) > 1e-6
            || mid.x < 80.0
            || mid.y > -35.0 - 1e-3
            || mid.z > 17.6 - 1e-3
        {
            continue;
        }
        ends += 1;
        for p in &points {
            assert!(
                off_ball(p) < 1e-6,
                "the round's end edge leaves the ball at {p:?}: {}",
                off_ball(p)
            );
        }
    }
    assert_eq!(ends, 1, "the round's end edge on the ball");
}

/// Same-convexity valence-3 corners between planes with an equal-radius pair `r` on a shared
/// planar face and a distinct-radius perpendicular edge `R != r` build in two passes:
///
/// 1. `R > r`: exact analytic ring torus (major radius `R - r`, minor radius `r`) matching
///    the closed-form Pappus volume to `< 1e-9` relative error across acute (`30°`, `45°`,
///    `60°`, `75°`), right (`90°`), and obtuse (`120°`, `150°`) convex wedges — `[10, 22, 14]`,
///    zero B-spline setback splices.
/// 2. `R < r`: exact rational biquadratic `TightCorner` patch across acute (`30°`, `45°`,
///    `60°`, `75°`), right (`90°`), and obtuse (`120°`) convex wedges — including small ratios
///    like `R = 0.5, r = 2.0` on `30°/45°/60°` where `overflow_first` previously split the
///    `TightCorner` bridge from its flanks — `[10, 21, 13]`, strictly monotonic volume.
/// 3. All-concave 90° pocket corners (`R < r` and `R > r`) and a 6-sided notched block mixing
///    convex (`45°`, `90°`) and concave (`45°`) valence-3 corners in one call all build valid
///    manifold solids (`CheckLevel::All`).
#[test]
fn same_convexity_valence3_unequal_radii_exact_corners() {
    use solidcore_ops::boolean::{boolean, BooleanOp};

    all_fixes();
    let (l, h, r) = (40.0_f64, 10.0_f64, 2.0_f64);

    let make_right_kite = |wedge_deg: f64| -> Body {
        let theta = (0.5 * wedge_deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let pts = [
            [0.0, 0.0, 0.0],
            [l * ct, -l * st, 0.0],
            [l / ct, 0.0, 0.0],
            [l * ct, l * st, 0.0],
        ];
        let profile: Vec<Curve> = (0..pts.len())
            .map(|i| Curve::Line {
                start: pts[i],
                end: pts[(i + 1) % pts.len()],
            })
            .collect();
        extrude(
            &profile,
            [0.0, 0.0, 1.0],
            h,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };

    // Exact Pappus volume for a convex wedge (2*theta) with vertical round R >= r and two
    // square-ended top legs of length l rounded at r:
    //   V = H l^2 tan(theta) - H R^2 (cot(theta) - alpha/2)
    //       - 2 (l - R cot(theta)) r^2 (1 - pi/4)
    //       - alpha (R r^2 (1 - pi/4) - r^3 (5/6 - pi/4)),  alpha = pi - 2*theta.
    let exact_convex_torus_vol = |wedge_deg: f64, big_r: f64| -> f64 {
        let theta = (0.5 * wedge_deg).to_radians();
        let alpha = PI - 2.0 * theta;
        let cot = theta.cos() / theta.sin();
        let v0 = h * l * l * theta.tan();
        let dv_vert = h * big_r * big_r * (cot - 0.5 * alpha);
        let dv_legs = 2.0 * (l - big_r * cot) * r * r * (1.0 - 0.25 * PI);
        let dv_torus =
            alpha * (big_r * r * r * (1.0 - 0.25 * PI) - r.powi(3) * (5.0 / 6.0 - 0.25 * PI));
        v0 - dv_vert - dv_legs - dv_torus
    };

    // 1 & 2. Full convex angle sweep (acute, right, obtuse) across R < r, R == r, and R > r.
    for &deg in &[30.0_f64, 45.0, 60.0, 75.0, 90.0, 120.0, 150.0] {
        let theta = (0.5 * deg).to_radians();
        let (ct, st) = (theta.cos(), theta.sin());
        let mut prev_vol = f64::INFINITY;
        for &big_r in &[0.5_f64, 1.0, 2.0, 3.0, 4.0] {
            let b = make_right_kite(deg);
            let edges = [
                edge_at(&b, [0.5 * l * ct, -0.5 * l * st, h]),
                edge_at(&b, [0.5 * l * ct, 0.5 * l * st, h]),
                edge_at(&b, [0.0, 0.0, 0.5 * h]),
            ];
            blend_with(
                &b,
                Blend::Round,
                &edges,
                &[r, r, big_r],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .unwrap_or_else(|e| panic!("convex deg={deg} R={big_r}: {e:?}"));
            let rep = b.check(CheckLevel::All).unwrap();
            assert!(rep.is_valid(), "convex deg={deg} R={big_r}: {rep}");
            assert!(b.is_manifold_solid().unwrap());
            let want_counts = if big_r > r {
                [10, 22, 14]
            } else {
                [10, 21, 13]
            };
            assert_eq!(
                b.counts().unwrap(),
                want_counts,
                "convex deg={deg} R={big_r}: counts"
            );
            let v = b.volume(1e-10).unwrap();
            assert!(
                v < prev_vol,
                "convex deg={deg} R={big_r}: {v} not strictly < {prev_vol}"
            );
            prev_vol = v;
            if big_r > r {
                let want = exact_convex_torus_vol(deg, big_r);
                assert!(
                    rel(v, want) < 1e-9,
                    "convex deg={deg} R={big_r}: vol {v:.9} vs {want:.9}"
                );
                let (_, brep) = kernel_copy(&b);
                let torus_count = brep
                    .face_list()
                    .iter()
                    .filter(|&&f| {
                        matches!(
                            solidcore::topology::face::p2::surface(&brep, f)
                                .unwrap()
                                .map(solidcore::surface::surface::Surface::kind),
                            Some(SurfaceKind::Torus(_) | SurfaceKind::SurfOfRevolution(_))
                        )
                    })
                    .count();
                assert_eq!(torus_count, 1, "convex deg={deg} R={big_r}: exact torus");
            }
            // Record round-trip must stay valid.
            let (rec, _) = b.to_record().unwrap();
            let (rt, _) = Body::from_record(&rec, true).unwrap();
            assert!(rt.check(CheckLevel::All).unwrap().is_valid());
        }
    }

    // 3. All-concave 90° pocket corner (R < r and R > r).
    for &big_r in &[1.0_f64, 3.0] {
        let outer = make_box([0.0, 0.0, 0.0], [50.0, 50.0, 20.0]).unwrap();
        let cavity = make_box([10.0, 10.0, 8.0], [30.0, 30.0, 20.0]).unwrap();
        let b = boolean(outer, cavity, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let edges = [
            edge_at(&b, [25.0, 10.0, 8.0]),
            edge_at(&b, [10.0, 25.0, 8.0]),
            edge_at(&b, [10.0, 10.0, 14.0]),
        ];
        blend_with(
            &b,
            Blend::Round,
            &edges,
            &[r, r, big_r],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap_or_else(|e| panic!("concave 90deg R={big_r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert!(b.is_manifold_solid().unwrap());
        let want_counts = if big_r > r {
            [15, 34, 22]
        } else {
            [15, 33, 21]
        };
        assert_eq!(b.counts().unwrap(), want_counts);
    }

    // 4. Six-sided notched block combining 45° convex (Corner A), 45° concave (Corner B),
    //    90° convex R > r (Corner C), and 90° convex R == r (Corner D) on one top rim.
    let pts = [
        [0.0, 0.0, 0.0],
        [0.0, -40.0, 0.0],
        [15.0, -25.0, 0.0],
        [15.0, -40.0, 0.0],
        [30.0, -40.0, 0.0],
        [30.0, 0.0, 0.0],
    ];
    let profile: Vec<Curve> = (0..pts.len())
        .map(|i| Curve::Line {
            start: pts[i],
            end: pts[(i + 1) % pts.len()],
        })
        .collect();
    for &(r_a, r_b, r_c, want_faces) in &[
        (3.0_f64, 3.0_f64, 3.0_f64, 21usize),
        (1.0, 3.0, 3.0, 21),
        (1.0, 3.0, 1.0, 21),
    ] {
        let b = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            10.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let edges = [
            edge_at(&b, [0.0, -20.0, 10.0]),
            edge_at(&b, [7.5, -32.5, 10.0]),
            edge_at(&b, [15.0, -32.5, 10.0]),
            edge_at(&b, [22.5, -40.0, 10.0]),
            edge_at(&b, [30.0, -20.0, 10.0]),
            edge_at(&b, [15.0, -40.0, 5.0]),
            edge_at(&b, [30.0, -40.0, 5.0]),
            edge_at(&b, [0.0, -40.0, 5.0]),
            edge_at(&b, [15.0, -25.0, 5.0]),
        ];
        let radii = [2.0, 2.0, 2.0, 2.0, 2.0, r_c, 2.0, r_a, r_b];
        blend_with(
            &b,
            Blend::Round,
            &edges,
            &radii,
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Mitre,
                ..BlendOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("notched A={r_a} B={r_b} C={r_c}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert!(b.is_manifold_solid().unwrap());
        assert_eq!(b.counts().unwrap()[0], want_faces);
    }
}

/// The volume a chamfer of distance `d` takes off the edge where a sphere of radius `r`
/// about the origin meets the plane through the x axis at 30 degrees, on the body that
/// profile turns 30 degrees towards the plane at 0 degrees (#7859). Every section square
/// to the edge holds the sphere's centre and the plane's normal `n`, so it is one section
/// turned about `n`: the corner between the plane (along `r_s` from the edge, `z_s = 0`) and the
/// sphere, cut by the chord from the plane's foot `(r - d, 0)` to the sphere's at the
/// straight distance `d` from the edge. A point `(r_s, z_s)` of it turned by `phi` lies
/// within the 30 degrees where `sin phi >= sqrt(3) z_s / r_s`, and at a polar angle from
/// the x axis no more than `end` where `cos phi >= cos(end) |(r_s, z_s)| / r_s`: an
/// interval of `phi` in closed form. The volume is the integral of `r_s` times its length
/// over the section, by Simpson's rule in polar coordinates (its 200 and 800 panel sums
/// agree to 1e-7).
fn chamfer_at_pole_volume(r: f64, d: f64, end: f64) -> f64 {
    let sqrt3 = 3.0_f64.sqrt();
    let turn = |rs: f64, zs: f64| -> f64 {
        if rs <= 0.0 {
            return 0.0;
        }
        let low = (sqrt3 * zs / rs).min(1.0).asin();
        let c = end.cos() * rs.hypot(zs) / rs;
        let high = (PI - low).min(c.clamp(-1.0, 1.0).acos());
        (high - low).max(0.0)
    };
    let simpson = |n: usize, f: &dyn Fn(f64) -> f64, a: f64, b: f64| -> f64 {
        let h = (b - a) / n as f64;
        let sum: f64 = (0..=n)
            .map(|i| {
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * f(a + i as f64 * h)
            })
            .sum();
        sum * h / 3.0
    };
    let a = 2.0 * (d / (2.0 * r)).asin();
    let (ax, ay) = (r - d, 0.0);
    let (bx, by) = (r * a.cos(), r * a.sin());
    let (nx, ny) = (ay - by, bx - ax);
    let c0 = ax * nx + ay * ny;
    let n = 200;
    simpson(
        n,
        &|psi: f64| {
            let chord = c0 / (psi.cos() * nx + psi.sin() * ny);
            simpson(
                n,
                &|rho: f64| {
                    let (rs, zs) = (rho * psi.cos(), rho * psi.sin());
                    rs * turn(rs, zs) * rho
                },
                chord,
                r,
            )
        },
        0.0,
        a,
    )
}

/// #7859: a chamfer on an arc that ends at a pole of a sphere, its face a 30-degree slice.
/// At the pole the section square to the edge holds the meridian a quarter turn round
/// from the edge's, 60 degrees outside the face, beyond its extended parameters; the
/// end section was not found and the chamfer failed (`Fillet Surface Computation
/// Failure`). The track's inner wall: the disc of radius 5 over the x axis from the pole
/// to 136.398 degrees, a lip out to radius 7 from there to the axis, turned 30 degrees.
#[test]
fn chamfer_ends_at_a_pole_of_a_narrow_sphere_slice() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let end = 136.398_f64.to_radians();
    let turn = 30_f64.to_radians();
    let (c, s) = (end.cos(), end.sin());
    let arc = |radius: f64, start: f64, end: f64| Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    };
    let profile = [
        arc(5.0, 0.0, end),
        Curve::Line {
            start: [5.0 * c, 5.0 * s, 0.0],
            end: [7.0 * c, 7.0 * s, 0.0],
        },
        arc(7.0, end, PI),
        Curve::Line {
            start: [-7.0, 0.0, 0.0],
            end: [5.0, 0.0, 0.0],
        },
    ];
    // Pappus: the turn times the first moment of the profile about the x axis
    let whole = turn * (125.0 * (1.0 - c) + 343.0 * (1.0 + c)) / 3.0;
    let mid = end / 2.0;
    let on_arc = [
        5.0 * mid.cos(),
        5.0 * mid.sin() * turn.cos(),
        5.0 * mid.sin() * turn.sin(),
    ];
    for d in [0.5, 1.0] {
        let body =
            solidcore_ops::sweep::revolve(&profile, [0.0; 3], [1.0, 0.0, 0.0], turn, true).unwrap();
        let v0 = body.volume(1e-9).unwrap();
        assert!(
            (v0 - whole).abs() < 1e-9 * whole,
            "d {d}: {v0} against {whole}"
        );
        let e = edge_at(&body, on_arc);
        blend(&body, Blend::Chamfer, &[e], &[d], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("d {d}: {err:?}"));
        assert!(body.check(CheckLevel::All).unwrap().is_valid(), "d {d}");
        let taken = v0 - body.volume(1e-9).unwrap();
        let expected = chamfer_at_pole_volume(5.0, d, end);
        assert!(
            (taken - expected).abs() < 1e-5,
            "d {d}: took {taken}, expected {expected}"
        );
    }
}

/// solidcraft#28695: a 16.5 mm thick slab bounded by two large-radius cylinders (R ≈ 937.5 mm
/// and R ≈ 980.19 mm) at imported STEP tolerance (`zone_tol_3d = 1e-5`, from STEP uncertainty
/// `2e-5`) fillets cleanly along the bottom edge across radii that fit its faces (`9.3..16.0 mm`).
/// Previously `end_sections_fit` checked a trailing tangent stub against `approx_tol` (`4e-5`)
/// instead of the classification's edge intersection tolerance (`approx_tol + edge_tol = 5e-5`),
/// falsely flagging `cliff_overflow` for `r = 9.35..14.0 mm` and failing to sew in
/// `trim_at_creases`.
#[test]
fn round_on_curved_slab_at_step_tolerance_fits_its_end_faces() {
    all_fixes();
    let top_c = [0.0_f64, 40.789_469_000_592_064, -901.389_711_000_043_1];
    let top_r = 937.499_999_999_561_9_f64;
    let bot_c = [0.0_f64, 39.101_035_000_369_33, 968.592_821_000_038];
    let bot_r = 980.186_009_002_999_3_f64;
    let pt_on = |c: [f64; 3], r: f64, theta: f64| {
        [0.0, c[1] + r * det::cos(theta), c[2] - r * det::sin(theta)]
    };
    let top_a0 = det::atan2(
        -34.645_906_294_674_04 + top_c[2],
        -11.589_660_000_148_271 - top_c[1],
    );
    let top_a1 = det::atan2(
        -33.105_473_577_218_29 + top_c[2],
        115.789_469_007_848_33 - top_c[1],
    );
    let bot_a0 = det::atan2(
        8.588_583_007_648_465 + bot_c[2],
        115.789_468_983_561_5 - bot_c[1],
    );
    let bot_a1 = det::atan2(
        10.281_566_082_190_92 + bot_c[2],
        -11.589_659_999_980_2 - bot_c[1],
    );
    let p_tl = pt_on(top_c, top_r, top_a0);
    let p_tr = pt_on(top_c, top_r, top_a1);
    let p_br = pt_on(bot_c, bot_r, bot_a0);
    let p_bl = pt_on(bot_c, bot_r, bot_a1);

    let profile = [
        Curve::Line {
            start: p_bl,
            end: p_tl,
        },
        Curve::Arc {
            center: top_c,
            axis: [-1.0, 0.0, 0.0],
            reference: [0.0, 1.0, 0.0],
            radius: top_r,
            start: top_a0,
            end: top_a1,
        },
        Curve::Line {
            start: p_tr,
            end: p_br,
        },
        Curve::Arc {
            center: bot_c,
            axis: [-1.0, 0.0, 0.0],
            reference: [0.0, 1.0, 0.0],
            radius: bot_r,
            start: bot_a0,
            end: bot_a1,
        },
    ];
    let make_slab = |tol: Option<f64>| {
        let body = extrude(
            &profile,
            [1.0, 0.0, 0.0],
            16.5,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        if let Some(t) = tol {
            let (mut rec, _) = body.to_record().unwrap();
            let mut near_verts = Vec::new();
            let mut far_verts = Vec::new();
            // Match the sub-nanometre STEP x-drift on the two vertical edges of the +X face:
            // Δx = 1.0e-10 mm (near) and 1.4e-10 mm (far) yield tangent stub lengths
            // Δz ≈ sqrt(2 * r * Δx) in (4e-5, 5e-5] for r = 9.4..14.0 mm — strictly above
            // approx_tol (4e-5) yet within the curve classifier's boundary xsect_tol_3d (5e-5).
            for (idx, v) in rec.vertices.iter_mut().enumerate() {
                if (v.point[0] - 16.5).abs() < 1e-4 {
                    if v.point[1] < 0.0 {
                        v.point[0] -= 1.0e-10;
                        near_verts.push(idx as u32);
                    } else if v.point[1] > 100.0 {
                        v.point[0] -= 1.4e-10;
                        far_verts.push(idx as u32);
                    }
                }
                if v.tolerance < t {
                    v.tolerance = t;
                }
            }
            assert_eq!(near_verts.len(), 2);
            assert_eq!(far_verts.len(), 2);
            for e in &mut rec.edges {
                let dx = if near_verts.contains(&e.vertices[0])
                    && near_verts.contains(&e.vertices[1])
                {
                    1.0e-10
                } else if far_verts.contains(&e.vertices[0]) && far_verts.contains(&e.vertices[1]) {
                    1.4e-10
                } else {
                    0.0
                };
                if dx > 0.0 {
                    if let solidcore_record::brep::Curve::Line { start, end } = &mut e.curve {
                        start[0] -= dx;
                        end[0] -= dx;
                    }
                    e.nurbs = None;
                }
                if e.tolerance < t {
                    e.tolerance = t;
                }
            }
            rec.tolerance = t;
            let (rebuilt, _) = Body::from_record(&rec, false).unwrap();
            return rebuilt;
        }
        body
    };
    let mid_bot = pt_on(bot_c, bot_r, 0.5 * (bot_a0 + bot_a1));
    let on_edge = [16.5, mid_bot[1], mid_bot[2]];

    // Native tolerance reference at r = 9.5 mm.
    let native = make_slab(None);
    let e_native = edge_at(&native, on_edge);
    blend(
        &native,
        Blend::Round,
        &[e_native],
        &[9.5],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(native.check(CheckLevel::All).unwrap().is_valid());
    let native_vol_95 = native.volume(1e-9).unwrap();

    // STEP tolerance (uncertainty 2e-5 -> zone_tol_3d = 1e-5) across the previously failing band and beyond.
    let mut prev_vol = f64::INFINITY;
    for r in [9.3, 9.4, 9.5, 10.0, 12.0, 14.0, 16.0] {
        let body = make_slab(Some(2.000_000_022_961_087_4e-5));
        let e = edge_at(&body, on_edge);
        blend(&body, Blend::Round, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("r={r}: {err:?}"));
        let check = body.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "r={r}: invalid {check:?}");
        let v = body.volume(1e-9).unwrap();
        assert!(
            v < prev_vol,
            "r={r}: volume {v} did not decrease from {prev_vol}"
        );
        prev_vol = v;
        if (r - 9.5).abs() < 1e-12 {
            assert!(
                (v - native_vol_95).abs() < 1e-3,
                "r=9.5 vol {v} differs from native {native_vol_95}"
            );
        }
    }
}

#[test]
fn tab_overhanging_rounded_edge_takes_bottom_front_round() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;

    all_fixes();
    let make_rounded_part = || {
        let block = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 10.0]).unwrap();
        let top_edge = edge_at(&block, [40.0, 5.0, 10.0]);
        blend(
            &block,
            Blend::Round,
            &[top_edge],
            &[5.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let tab = make_box([30.0, 10.0, 10.0], [20.0, 10.0, 10.0]).unwrap();
        let joined = boolean(block, tab, BooleanOp::Union).unwrap().unwrap();
        assert!(joined.check(CheckLevel::All).unwrap().is_valid());
        joined
    };

    for r in [0.2, 1.0, 3.0] {
        let joined = make_rounded_part();
        let before = volume(&joined);
        let front_bot = edge_at(&joined, [42.5, 10.0, 10.0]);
        blend(
            &joined,
            Blend::Round,
            &[front_bot],
            &[r],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("r={r}: {e:?}"));
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r={r}: invalid {report:?}");
        let want_removed = 15.0 * r * r * (1.0 - std::f64::consts::FRAC_PI_4);
        let got_removed = before - volume(&joined);
        assert!(
            (got_removed - want_removed).abs() <= 1e-6,
            "r={r}: removed {got_removed} vs exact {want_removed}"
        );
    }

    // Chamfer d = 1.0 on the same overhanging edge.
    {
        let joined = make_rounded_part();
        let before = volume(&joined);
        let front_bot = edge_at(&joined, [42.5, 10.0, 10.0]);
        blend(
            &joined,
            Blend::Chamfer,
            &[front_bot],
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "chamfer: invalid {report:?}");
        let got_removed = before - volume(&joined);
        let want_removed = 15.0 * 0.5;
        assert!(
            (got_removed - want_removed).abs() <= 1e-6,
            "chamfer: removed {got_removed} vs exact {want_removed}"
        );
    }

    // Both overhanging bottom edges of the tab rounded together.
    {
        let joined = make_rounded_part();
        let before = volume(&joined);
        let front_bot = edge_at(&joined, [42.5, 10.0, 10.0]);
        let back_bot = edge_at(&joined, [42.5, 20.0, 10.0]);
        blend(
            &joined,
            Blend::Round,
            &[front_bot, back_bot],
            &[1.0, 1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let report = joined.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "both bottom edges: invalid {report:?}");
        let want_removed = 30.0 * (1.0 - std::f64::consts::FRAC_PI_4);
        let got_removed = before - volume(&joined);
        assert!(
            (got_removed - want_removed).abs() <= 1e-6,
            "both bottom edges: removed {got_removed} vs exact {want_removed}"
        );
    }

    // Square baseline remains unchanged (stops cleanly at x = 40).
    {
        let block = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 10.0]).unwrap();
        let tab = make_box([30.0, 10.0, 10.0], [20.0, 10.0, 10.0]).unwrap();
        let joined = boolean(block, tab, BooleanOp::Union).unwrap().unwrap();
        let before = volume(&joined);
        let front_bot = edge_at(&joined, [45.0, 10.0, 10.0]);
        blend(
            &joined,
            Blend::Round,
            &[front_bot],
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert!(joined.check(CheckLevel::All).unwrap().is_valid());
        let want_removed = 10.0 * (1.0 - std::f64::consts::FRAC_PI_4);
        let got_removed = before - volume(&joined);
        assert!(
            (got_removed - want_removed).abs() <= 1e-6,
            "square: removed {got_removed} vs exact {want_removed}"
        );
    }

    // Bevel 5 mm baseline remains unchanged (slanted cap on the extended bevel plane).
    {
        let block = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 10.0]).unwrap();
        let top_edge = edge_at(&block, [40.0, 5.0, 10.0]);
        blend(
            &block,
            Blend::Chamfer,
            &[top_edge],
            &[5.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let tab = make_box([30.0, 10.0, 10.0], [20.0, 10.0, 10.0]).unwrap();
        let joined = boolean(block, tab, BooleanOp::Union).unwrap().unwrap();
        let before = volume(&joined);
        let front_bot = edge_at(&joined, [42.5, 10.0, 10.0]);
        blend(
            &joined,
            Blend::Round,
            &[front_bot],
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        assert!(joined.check(CheckLevel::All).unwrap().is_valid());
        let want_removed = 15.0 * (1.0 - std::f64::consts::FRAC_PI_4)
            + (0.5 - (std::f64::consts::FRAC_PI_4 - 1.0 / 3.0));
        let got_removed = before - volume(&joined);
        assert!(
            (got_removed - want_removed).abs() <= 1e-6,
            "bevel: removed {got_removed} vs exact {want_removed}"
        );
    }
}

/// #29954: a cylinder standing far from the origin in both X and Y takes unequal-distance
/// chamfers on its rim (both solid and shelled) with the same exact volume as at the origin.
#[test]
fn cylinder_far_from_origin_in_x_and_y_takes_unequal_distance_chamfer() {
    use solidcore_ops::offset::shell;
    use std::f64::consts::PI;

    all_fixes();

    // Solid r=20, h=30 cylinder at (100000, -200000, 0) and (100000, -200000, 50000):
    // top rim chamfered by (d1, d2) with d1 along the top face ([0, 0, 1]). Ring removed
    // has triangular section d1 * d2 / 2 with centroid radius (20 - d1 / 3), so
    // V_removed = PI * d1 * d2 * (20 - d1 / 3).
    for (base, d1, d2) in [
        ([100000.0, -200000.0, 0.0], 3.0, 4.0),
        ([100000.0, -200000.0, 50000.0], 3.0, 4.0),
        ([100000.0, -200000.0, 50000.0], 4.0, 3.0),
        ([100000.0, -200000.0, 50000.0], 8.0, 6.0),
        ([100000.0, -200000.0, 50000.0], 3.0, 3.001),
    ] {
        let b = make_cylinder(base, 20.0, 30.0).unwrap();
        let top_z = base[2] + 30.0;
        let rim = edge_at(&b, [base[0] + 12.0, base[1] + 16.0, top_z]);
        chamfer_sides_facing(&b, &[rim], d1, ChamferSecond::Distance(d2), [0.0, 0.0, 1.0])
            .unwrap_or_else(|e| panic!("base={base:?} d1={d1} d2={d2}: {e:?}"));
        assert!(b.is_manifold_solid().unwrap());
        let report = b.check(CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "base={base:?}: {}", report.text);
        let expected = PI * (20.0 * 20.0 * 30.0 - d1 * d2 * (20.0 - d1 / 3.0));
        let measured = b.volume(1e-8).unwrap();
        assert!(
            (measured - expected).abs() / expected < 1e-9,
            "base={base:?} d1={d1} d2={d2}: measured={measured} expected={expected}"
        );
    }

    // Corpus form: r=20, h=30 cylinder at (100000, -200000, 50000) shelled 2 mm inward with
    // the bottom open, then top rim chamfered 3 mm on top and 4 mm down the side -> 2700 * PI.
    let base = [100000.0, -200000.0, 50000.0];
    let b = make_cylinder(base, 20.0, 30.0).unwrap();
    let (_, order0) = b.to_record().unwrap();
    let bottom = b
        .face_at(&order0, [base[0], base[1], base[2]], 1.0)
        .unwrap()
        .unwrap();
    shell(&b, &order0, &[bottom], -2.0).unwrap();
    let top_z = base[2] + 30.0;
    let rim = edge_at(&b, [base[0] + 12.0, base[1] + 16.0, top_z]);
    chamfer_sides_facing(
        &b,
        &[rim],
        3.0,
        ChamferSecond::Distance(4.0),
        [0.0, 0.0, 1.0],
    )
    .unwrap();
    assert!(b.is_manifold_solid().unwrap());
    let report = b.check(CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "shelled: {}", report.text);
    let expected = 2700.0 * PI;
    let measured = b.volume(1e-8).unwrap();
    assert!(
        (measured - expected).abs() / expected < 1e-8,
        "shelled: measured={measured} expected={expected}"
    );
}

/// Regression for #30044: a hole-rim chamfer on a 0.3 mm bossed plate that uses up the 0.01 mm
/// flat ring beside a 0.03 mm rim round — where the boss seam (0.6131 rad) and hole seam
/// (0.613 rad) sit 1.1e-5 mm apart on the shared r = 0.11 circle — must build a valid closed
/// solid matching the exact analytical volume, along with narrow-ring and scaled variants.
#[test]
fn hole_rim_chamfer_meeting_rim_round_on_small_boss_builds() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;

    rig_fixes();
    let expected_vol = |s: f64, hole_r: f64, d: f64| {
        let r_plate = 0.3 * s;
        let h_plate = 0.08 * s;
        let r_boss = 0.14 * s;
        let h_boss = 0.2 * s;
        let r_base = 0.04 * s;
        let r_top = 0.03 * s;
        let v_plate = PI * r_plate * r_plate * h_plate;
        let v_boss = PI * r_boss * r_boss * h_boss;
        let v_base_fillet =
            PI * r_base * r_base * (2.0 * (r_boss + r_base) * (1.0 - PI / 4.0) - r_base / 3.0);
        let v_top_fillet =
            PI * r_top * r_top * (2.0 * (r_boss - r_top) * (1.0 - PI / 4.0) + r_top / 3.0);
        let v_hole = PI * hole_r * hole_r * (h_plate + h_boss);
        let v_chamfer = PI * (hole_r * d * d + d * d * d / 3.0);
        v_plate + v_boss + v_base_fillet - v_top_fillet - v_hole - v_chamfer
    };

    for (label, s, hole_r, d, hole_seam) in [
        (
            "10x exact ring (0.6131 vs 0.613)",
            10.0,
            1.0,
            0.1,
            0.613_f64,
        ),
        ("1x exact ring (0.6131 vs 0.613)", 1.0, 0.1, 0.01, 0.613_f64),
        (
            "1x 0.00001 ring (0.6131 vs 0.613)",
            1.0,
            0.09999,
            0.01,
            0.613_f64,
        ),
        (
            "1x 0.00002 ring (0.6131 vs 0.613)",
            1.0,
            0.09998,
            0.01,
            0.613_f64,
        ),
        (
            "1x 0.00999 chamfer (0.6131 vs 0.613)",
            1.0,
            0.1,
            0.00999,
            0.613_f64,
        ),
        (
            "1x 0.0099 chamfer (0.6131 vs 0.613)",
            1.0,
            0.1,
            0.0099,
            0.613_f64,
        ),
        ("1x exact ring same seam", 1.0, 0.1, 0.01, 0.6131_f64),
        ("1x exact ring opposite seam", 1.0, 0.1, 0.01, 0.0_f64),
    ] {
        let rt = |b: Body| {
            let (rec, _) = b.to_record().unwrap();
            Body::from_record(&rec, true).unwrap().0
        };
        let cyl_at = |z0: f64, r: f64, h: f64, seam: f64| {
            let circle = [Curve::Arc {
                center: [0.0, 0.0, z0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r,
                start: seam,
                end: seam + 2.0 * PI,
            }];
            rt(extrude(
                &circle,
                [0.0, 0.0, 1.0],
                h,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap())
        };
        let plate = cyl_at(0.0, 0.3 * s, 0.08 * s, 0.6131);
        let boss = cyl_at(0.08 * s, 0.14 * s, 0.2 * s, 0.6131);
        let b = rt(boolean(plate, boss, BooleanOp::Union).unwrap().unwrap());
        let base_e = edge_at(&b, [0.084 * s, 0.112 * s, 0.08 * s]);
        blend(
            &b,
            Blend::Round,
            &[base_e],
            &[0.04 * s],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let b = rt(b);
        let top_e = edge_at(&b, [0.084 * s, 0.112 * s, 0.28 * s]);
        blend(
            &b,
            Blend::Round,
            &[top_e],
            &[0.03 * s],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let b = rt(b);
        let size = 0.6 * s;
        let lo = -(size * 2.0 + 1.0);
        let hi = (size * 0.01).max(0.1);
        let drill = cyl_at(0.28 * s + lo, hole_r, hi - lo, hole_seam);
        let b = rt(boolean(b, drill, BooleanOp::Subtract).unwrap().unwrap());
        let rim = edge_at(&b, [0.6 * hole_r, 0.8 * hole_r, 0.28 * s]);
        blend(&b, Blend::Chamfer, &[rim], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: chamfer failed: {e:?}"));

        let check = b.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{label}: invalid result:\n{check}");
        let want = expected_vol(s, hole_r, d);
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() <= want * 1e-10,
            "{label}: volume mismatch got={got:.15} want={want:.15} diff={:.3e}",
            (got - want).abs()
        );
    }
}

/// #29999: rounding three or all twelve edges of a box far from the origin (or a large
/// block whose far corners lie tens of metres from the origin) must build a valid closed
/// solid matching the exact closed-form volume. At a ball-patch corner pole far from the
/// origin, evaluating the rational homogeneous boundary `(w_i * P, w_i)` introduces
/// `O(eps * |P|)` rounding which previously exceeded `EFF_ZERO * (1 + size_along)` in
/// `Surface::find_singularities` and tripped `Bad Surf Pole Approximation`.
#[test]
fn corner_rounds_far_from_origin_pass_pole_check_and_build() {
    rig_fixes();
    let corner_vol = |a: f64, b: f64, c: f64, r: f64, all_twelve: bool| {
        let strip = (1.0 - PI / 4.0) * r * r;
        let ball = (1.0 - PI / 6.0) * r * r * r;
        if all_twelve {
            a * b * c - strip * 4.0 * (a + b + c - 6.0 * r) - 8.0 * ball
        } else {
            a * b * c - strip * ((a - r) + (b - r) + (c - r)) - ball
        }
    };
    let all_edge_picks = |o: [f64; 3], s: [f64; 3]| -> Vec<[f64; 3]> {
        let [ox, oy, oz] = o;
        let [lx, ly, lz] = s;
        vec![
            [ox + 0.5 * lx, oy, oz],
            [ox + 0.5 * lx, oy, oz + lz],
            [ox + 0.5 * lx, oy + ly, oz],
            [ox + 0.5 * lx, oy + ly, oz + lz],
            [ox, oy + 0.5 * ly, oz],
            [ox, oy + 0.5 * ly, oz + lz],
            [ox + lx, oy + 0.5 * ly, oz],
            [ox + lx, oy + 0.5 * ly, oz + lz],
            [ox, oy, oz + 0.5 * lz],
            [ox, oy + ly, oz + 0.5 * lz],
            [ox + lx, oy, oz + 0.5 * lz],
            [ox + lx, oy + ly, oz + 0.5 * lz],
        ]
    };

    let cases = [
        (
            "20mm cube far 3 edges r=8",
            [100000.0, -200000.0, 50000.0],
            [20.0, 20.0, 20.0],
            8.0,
            false,
        ),
        (
            "20mm cube far all 12 r=8",
            [100000.0, -200000.0, 50000.0],
            [20.0, 20.0, 20.0],
            8.0,
            true,
        ),
        (
            "20mm cube far all 12 r=2",
            [100000.0, -200000.0, 50000.0],
            [20.0, 20.0, 20.0],
            2.0,
            true,
        ),
        (
            "0.2mm cube far all 12 r=0.08",
            [10000.0, -20000.0, 5000.0],
            [0.2, 0.2, 0.2],
            0.08,
            true,
        ),
        (
            "60x40x25m block all 12 r=2",
            [0.0, 0.0, 0.0],
            [60000.0, 40000.0, 25000.0],
            2.0,
            true,
        ),
        (
            "30x20x12.5m block all 12 r=2",
            [0.0, 0.0, 0.0],
            [30000.0, 20000.0, 12500.0],
            2.0,
            true,
        ),
        (
            "15x10x6.25m block all 12 r=2",
            [0.0, 0.0, 0.0],
            [15000.0, 10000.0, 6250.0],
            2.0,
            true,
        ),
    ];

    for (label, origin, size, r, all_twelve) in cases {
        let b = make_box(origin, size).unwrap();
        let (rec, _) = b.to_record().unwrap();
        let (b, _) = Body::from_record(&rec, true).unwrap();
        let picks = if all_twelve {
            all_edge_picks(origin, size)
        } else {
            vec![
                [origin[0] + 0.5 * size[0], origin[1], origin[2]],
                [origin[0], origin[1] + 0.5 * size[1], origin[2]],
                [origin[0], origin[1], origin[2] + 0.5 * size[2]],
            ]
        };
        let edges: Vec<_> = picks.iter().map(|&p| edge_at(&b, p)).collect();
        let radii = vec![r; edges.len()];
        blend(&b, Blend::Round, &edges, &radii, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: blend failed: {e:?}"));
        let check = b.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{label}: check failed: {check}");
        assert!(b.is_manifold_solid().unwrap(), "{label}: not manifold");
        let vol = b.volume(1e-9).unwrap();
        let want = corner_vol(size[0], size[1], size[2], r, all_twelve);
        assert!(
            (vol - want).abs() <= 1e-8 * want.abs(),
            "{label}: volume {vol:.12} != expected {want:.12}"
        );
    }
}

/// SolidCraft #28718: a frustum (radius 9.7 to 9.7 + 2 tan 30°, 2 high, half-angle 30°) cut by
/// a plane 0.3 in from its side turned `e` off the generator, the cut's edge rounded 0.5. Near
/// the generator the offsets' section is an ellipse or hyperbola whose centre runs off to
/// thousands of times the spine's size (`B pn / L`), and its segments, built about that
/// centre, carried rounding the exact check of the spine refused: e = 1e-10, ±1e-7, 1e-5 and
/// 1e-4 failed, where e = 0 (a parabola), 3e-4 and ±1e-3 built. Now every e builds a valid
/// body, and the volume the round removes is smooth in e: within 2e-11 of the quadratic
/// through what main built at e = -1e-3, 0 and 1e-3 (2.919221423e-4, 2.900958351e-4 and
/// 2.882961231e-4), whose curvature term is 1.3e-8 at 1e-3 and whose next would be far below.
#[test]
fn a_round_where_a_plane_all_but_parallel_to_a_cones_generator_cuts_it_builds() {
    use solidcore_ops::affine::rotation;
    use solidcore_ops::{boolean::boolean, BooleanOp};
    all_fixes();
    let (s30, c30) = det::sin_cos(PI / 6.0);
    let t30 = s30 / c30;
    let a = 9.7;
    let p0x = a - 0.3 / c30;
    // what main removed at e = 0, its slope and curvature from e = ±1e-3
    let (r0, slope, curve) = (
        2.900_958_351_119_698e-4,
        -1.813_009_589_568_537e-3,
        1.329_760_834_778_426e-2,
    );
    for e in [
        0.0, 1e-10, 1e-7, -1e-7, 1e-5, 1e-4, -1e-4, 3e-4, 1e-3, -1e-3,
    ] {
        let cone = make_cone([0.0; 3], a, a + 2.0 * t30, 2.0).unwrap();
        let cutter = make_box([p0x, -15.0, -15.0], [30.0, 30.0, 30.0]).unwrap();
        let map = rotation([p0x, 0.0, 0.0], [0.0, 1.0, 0.0], PI / 6.0 + e).unwrap();
        cutter.transform(&map).unwrap();
        let body = boolean(cone, cutter, BooleanOp::Subtract).unwrap().unwrap();
        // the cut's edge at height 1: x = p0x + z tan 30°, on the cone's radius a + z tan 30°
        let (z, r) = (1.0, a + t30);
        let x = p0x + z * t30;
        let edge = nearest_edge(&body, [x, ((r - x) * (r + x)).sqrt(), z]);
        let before = volume(&body);
        blend(&body, Blend::Round, &[edge], &[0.5], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("e {e:e}: {err}"));
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "e {e:e}: {report}");
        let removed = before - volume(&body);
        let expected = r0 + slope * e + curve * e * e;
        assert!(
            (removed - expected).abs() < 2e-11,
            "e {e:e}: removed {removed:e} against {expected:e}"
        );
        let (record, _) = body.to_record().unwrap();
        let (read, _) =
            Body::from_record(&record, true).unwrap_or_else(|err| panic!("e {e:e}: {err}"));
        assert!(read.check(CheckLevel::All).unwrap().is_valid(), "e {e:e}");
    }
}

/// Regression for #30042: rounding the 8-edge top loop of a 60x40x25 block whose 4 vertical
/// corners are already rounded to the same radius must build far from the origin just as at
/// the origin (both solid at `r = 5` and shelled to wall 5 with bottom removed at `r = 4`),
/// matching `V0 - 100*(1 - pi/4)*r^2 - (1 - pi/4)*r^2*(200 - 8*r) - pi*r^3/3`, while a top
/// loop wider than the corner rounds (`r = 5.5` on `r = 5`) is still refused as too large.
#[test]
fn equal_radius_top_loop_crossing_corner_rounds_far_from_origin_builds() {
    rig_fixes();
    let expected_volume = |base_vol: f64, r: f64| {
        base_vol
            - 100.0 * (1.0 - PI / 4.0) * r * r
            - (1.0 - PI / 4.0) * r * r * (200.0 - 8.0 * r)
            - PI * r * r * r / 3.0
    };
    let build_and_check = |label: &str, origin: [f64; 3], hollow: bool, r: f64| {
        let [ox, oy, oz] = origin;
        let b = make_box(origin, [60.0, 40.0, 25.0]).unwrap();
        let (rec, _) = b.to_record().unwrap();
        let (b, order) = Body::from_record(&rec, true).unwrap();
        if hollow {
            let bottom = b
                .face_at(&order, [ox + 30.0, oy + 20.0, oz], 1e-6)
                .unwrap()
                .unwrap();
            solidcore_ops::shell(&b, &order, &[bottom], -5.0)
                .unwrap_or_else(|e| panic!("{label}: shell failed: {e:?}"));
        }

        let uprights: Vec<_> = [
            [ox, oy, oz + 12.5],
            [ox + 60.0, oy, oz + 12.5],
            [ox, oy + 40.0, oz + 12.5],
            [ox + 60.0, oy + 40.0, oz + 12.5],
        ]
        .iter()
        .map(|&p| edge_at(&b, p))
        .collect();
        blend(&b, Blend::Round, &uprights, &[r; 4], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: uprights failed: {e:#?}"));

        let d = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let top_edges: Vec<_> = [
            [ox + 30.0, oy, oz + 25.0],
            [ox + 30.0, oy + 40.0, oz + 25.0],
            [ox, oy + 20.0, oz + 25.0],
            [ox + 60.0, oy + 20.0, oz + 25.0],
            [ox + d, oy + d, oz + 25.0],
            [ox + d, oy + 40.0 - d, oz + 25.0],
            [ox + 60.0 - d, oy + d, oz + 25.0],
            [ox + 60.0 - d, oy + 40.0 - d, oz + 25.0],
        ]
        .iter()
        .map(|&p| edge_at(&b, p))
        .collect();
        blend(&b, Blend::Round, &top_edges, &[r; 8], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: top loop failed: {e:#?}"));

        let check = b.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{label}: check failed: {check}");
        assert!(b.is_manifold_solid().unwrap(), "{label}: not manifold");
        let base_vol = if hollow { 30000.0 } else { 60000.0 };
        let want = expected_volume(base_vol, r);
        let vol = b.volume(1e-9).unwrap();
        assert!(
            (vol - want).abs() <= 1e-8 * want.abs(),
            "{label}: volume {vol:.12} != expected {want:.12}"
        );
    };

    for (label, origin) in [
        ("solid-origin", [0.0, 0.0, 0.0]),
        ("solid-23m", [10000.0, -20000.0, 5000.0]),
        ("solid-115m", [50000.0, -100000.0, 25000.0]),
        ("solid-229m", [100000.0, -200000.0, 50000.0]),
    ] {
        build_and_check(label, origin, false, 5.0);
    }

    for (label, origin) in [
        ("hollow-origin", [0.0, 0.0, 0.0]),
        ("hollow-229m", [100000.0, -200000.0, 50000.0]),
    ] {
        build_and_check(label, origin, true, 4.0);
    }

    // Negative controls at 229m:
    // 1) A round just short of the corner radius (r = 4.99999 on r = 5 corners) leaves an arc
    //    rail shorter than the part's resolution and is still refused as TooLarge.
    // 2) A chamfer wider than the corner radius (d = 5.5 on r = 5 corners) puts the rail past
    //    the arc's axis and is still refused as TooLarge.
    let origin = [100000.0, -200000.0, 50000.0];
    let [ox, oy, oz] = origin;
    for (label, kind, size) in [
        ("below-resolution", Blend::Round, 4.99999),
        ("past-axis", Blend::Chamfer, 5.5),
    ] {
        let b = make_box(origin, [60.0, 40.0, 25.0]).unwrap();
        let (rec, _) = b.to_record().unwrap();
        let (b, _) = Body::from_record(&rec, true).unwrap();
        let uprights: Vec<_> = [
            [ox, oy, oz + 12.5],
            [ox + 60.0, oy, oz + 12.5],
            [ox, oy + 40.0, oz + 12.5],
            [ox + 60.0, oy + 40.0, oz + 12.5],
        ]
        .iter()
        .map(|&p| edge_at(&b, p))
        .collect();
        blend(&b, Blend::Round, &uprights, &[5.0; 4], &[], Corners::Filled).unwrap();
        let d = 5.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let top_edges: Vec<_> = [
            [ox + 30.0, oy, oz + 25.0],
            [ox + 30.0, oy + 40.0, oz + 25.0],
            [ox, oy + 20.0, oz + 25.0],
            [ox + 60.0, oy + 20.0, oz + 25.0],
            [ox + d, oy + d, oz + 25.0],
            [ox + d, oy + 40.0 - d, oz + 25.0],
            [ox + 60.0 - d, oy + d, oz + 25.0],
            [ox + 60.0 - d, oy + 40.0 - d, oz + 25.0],
        ]
        .iter()
        .map(|&p| edge_at(&b, p))
        .collect();
        let err = blend(&b, kind, &top_edges, &[size; 8], &[], Corners::Filled).unwrap_err();
        assert!(
            matches!(err, Error::TooLarge { .. }),
            "{label}: expected TooLarge at 229m, got {err:?}"
        );
    }
}

/// A plate 60 x 40 x 20 (x -30..30, y -20..20, z 0..20) with a channel 10 wide (y -5..5) cut
/// in from above, from x -20 to its end wall x 20: its floor z 3 turns up into the end wall
/// through a quarter-circle cove of radius `cove` (centre x 20 - `cove`, z 3 + `cove`), so on
/// each side wall the floor's edge runs on tangentially into the cove's edge. The channel's
/// profile is drawn on the wall y -5 and swept to y 5.
fn cove_channel(cove: f64) -> Body {
    use solidcore_ops::{boolean::boolean, BooleanOp};
    let plate = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let at = |x: f64, z: f64| [x, -5.0, z];
    let x0 = 20.0 - cove;
    let profile = [
        Curve::Line {
            start: at(20.0, 21.0),
            end: at(-20.0, 21.0),
        },
        Curve::Line {
            start: at(-20.0, 21.0),
            end: at(-20.0, 3.0),
        },
        Curve::Line {
            start: at(-20.0, 3.0),
            end: at(x0, 3.0),
        },
        Curve::Arc {
            center: at(x0, 3.0 + cove),
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: cove,
            start: -PI / 2.0,
            end: 0.0,
        },
        Curve::Line {
            start: at(20.0, 3.0 + cove),
            end: at(20.0, 21.0),
        },
    ];
    let channel = extrude(
        &profile,
        [0.0, 1.0, 0.0],
        10.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    boolean(plate, channel, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// #30373: the channel of [`cove_channel`] (cove 2.5) and its mirror image in y = 0, the same
/// solid, with both upright edges where the end wall meets the side walls rounded r, then one
/// floor edge rounded r alone (the round ends where its edge runs on into the cove). Each of
/// the four floor rounds (either side of either body) is the same round reflected, so they
/// build alike: one closed valid solid each, of one volume. Before the fix the mirror's y -5
/// floor round (the image of the channel's y 5 one) was refused as larger than its faces
/// (`NoRoom`): its side wall's rail, judged first
/// (the rails' order follows the edge's direction), crossed the cove's cylinder continued at
/// two points equally far from the edge's end (x = 17.5 -+ sqrt(r (5 - r)), z = 3 + r), and
/// rounding picked the one past the cove's short edge, though its floor rail's side, the
/// tangent seam into the cove, rules that end out of the end-face judgment.
///
/// The floor round runs the whole floor edge (x -20 to 17.5) square to it, so it adds at least
/// its constant section, (1 - pi / 4) r^2, over 37.5.
#[test]
fn a_floor_round_running_on_into_a_cove_builds_alike_on_both_sides_of_a_mirrored_channel() {
    use solidcore_ops::affine::reflection;
    all_fixes();
    let mirror = reflection([0.0; 3], [0.0, 1.0, 0.0]).unwrap();
    for r in [2.0, 2.25] {
        let mut volumes = Vec::new();
        for mirrored in [false, true] {
            for side in [5.0, -5.0] {
                let body = cove_channel(2.5);
                if mirrored {
                    body.transform(&mirror).unwrap();
                }
                for y in [5.0, -5.0] {
                    let e = edge_at(&body, [20.0, y, 12.75]);
                    blend(&body, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
                }
                let before = volume(&body);
                let floor = edge_at(&body, [-1.25, side, 3.0]);
                let made = blend(&body, Blend::Round, &[floor], &[r], &[], Corners::Filled);
                assert!(
                    made.is_ok(),
                    "r {r}, mirrored {mirrored}, side {side}: {made:?}"
                );
                assert_eq!(
                    body.solid_count().unwrap(),
                    1,
                    "r {r}, mirrored {mirrored}, side {side}"
                );
                assert!(
                    body.check(CheckLevel::All).unwrap().is_valid(),
                    "r {r}, mirrored {mirrored}, side {side}"
                );
                let added = volume(&body) - before;
                let section = (1.0 - PI / 4.0) * r * r;
                assert!(
                    added > section * 37.5,
                    "r {r}, mirrored {mirrored}, side {side}: added {added}"
                );
                volumes.push(volume(&body));
            }
        }
        for v in &volumes {
            assert!(rel(*v, volumes[0]) < 1e-9, "r {r}: {volumes:?}");
        }
    }
}

/// #30822: rounding all 12 outer edges of a thin-walled hollow block with a closed cavity far
/// from the origin (~230 m away) must keep the cavity shell inside the solid region rather than
/// leaving it in the infinite region when `nest_shells` classifies it against the newly closed
/// outer shell.
#[test]
fn rounding_all_outer_edges_of_hollow_block_far_from_origin_keeps_cavity() {
    use std::f64::consts::PI;

    let cases = [
        ("0.6x0.4x0.25", [0.6_f64, 0.4, 0.25], 0.03_f64, 0.05_f64),
        ("0.2x0.16x0.12", [0.2_f64, 0.16, 0.12], 0.02_f64, 0.03_f64),
    ];

    for (size_label, [lx, ly, lz], wall, r) in cases {
        let expected_outer = lx * ly * lz
            - (4.0 - PI) * r * r * ((lx - 2.0 * r) + (ly - 2.0 * r) + (lz - 2.0 * r))
            - (8.0 - 4.0 * PI / 3.0) * r * r * r;
        let expected_cavity = (lx - 2.0 * wall) * (ly - 2.0 * wall) * (lz - 2.0 * wall);
        let expected_vol = expected_outer - expected_cavity;

        for (place_label, origin) in [
            ("origin", [0.0_f64, 0.0, 0.0]),
            ("far-229m", [100_000.0_f64, -200_000.0, 50_000.0]),
        ] {
            let [ox, oy, oz] = origin;
            let b = make_box(origin, [lx, ly, lz]).unwrap();
            let (rec, _) = b.to_record().unwrap();
            let (b, order) = Body::from_record(&rec, true).unwrap();
            solidcore_ops::offset::shell(&b, &order, &[], -wall).unwrap();
            // Round-trip through a record so face order matches SolidCraft's canonical order.
            let (rec, _) = b.to_record().unwrap();
            let (b, _) = Body::from_record(&rec, true).unwrap();

            let outer_edge_pts = [
                [ox + 0.5 * lx, oy, oz],
                [ox + 0.5 * lx, oy, oz + lz],
                [ox + 0.5 * lx, oy + ly, oz],
                [ox + 0.5 * lx, oy + ly, oz + lz],
                [ox, oy + 0.5 * ly, oz],
                [ox, oy + 0.5 * ly, oz + lz],
                [ox + lx, oy + 0.5 * ly, oz],
                [ox + lx, oy + 0.5 * ly, oz + lz],
                [ox, oy, oz + 0.5 * lz],
                [ox, oy + ly, oz + 0.5 * lz],
                [ox + lx, oy, oz + 0.5 * lz],
                [ox + lx, oy + ly, oz + 0.5 * lz],
            ];
            let edges: Vec<usize> = outer_edge_pts.iter().map(|&p| edge_at(&b, p)).collect();
            blend(&b, Blend::Round, &edges, &[r; 12], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{size_label} {place_label}: blend failed: {e:?}"));

            let check = b.check(CheckLevel::All).unwrap();
            assert!(
                check.is_valid(),
                "{size_label} {place_label}: invalid: {}",
                check.text
            );
            let (out_rec, _) = b.to_record().unwrap();
            assert_eq!(
                (out_rec.shells.len(), out_rec.faces.len()),
                (2, 32),
                "{size_label} {place_label}: expected 2 shells and 32 faces, got {:?}",
                out_rec.regions
            );
            assert_eq!(
                out_rec.regions.iter().filter(|reg| reg.void).count(),
                1,
                "{size_label} {place_label}: expected 1 void cavity region, got {:?}",
                out_rec.regions
            );
            let vol = b.volume(1e-9).unwrap();
            assert!(
                (vol - expected_vol).abs() <= 1e-6 * expected_vol,
                "{size_label} {place_label}: volume {vol:.12} != expected {expected_vol:.12}"
            );
        }
    }
}

/// #30526: four upright edges of a 13 x 13.5 shaft (z in -33..-4) fused between two x-axis
/// cylinders (R 7.5 about z = 0 and R 7 about z = -36, both 15 long) end on narrow flat strips
/// (0.406 and 0.425 wide) beside overhanging cylinders. For chamfer distances past those strips,
/// each chamfer ends where it meets the flat strip or the cylinder underside, whichever comes
/// first; it must not run through the overhanging cylinders.
#[test]
fn chamfer_upright_edges_ending_on_narrow_strip_beside_cross_cylinders() {
    use solidcore_ops::boolean::{boolean, BooleanOp};

    let rod = |z: f64, r: f64, l: f64| -> Body {
        let b = make_cylinder([0.0, 0.0, -l / 2.0], r, l).unwrap();
        b.transform(&[
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, z, 1.0],
        ])
        .unwrap();
        b
    };

    let expected_removed = |d: f64| -> f64 {
        let n = 200_000usize;
        let h = |y: f64| {
            (-4.0_f64).min(-(56.25 - y * y).sqrt()) - (-33.0_f64).max(-36.0 + (49.0 - y * y).sqrt())
        };
        let dy = d / n as f64;
        4.0 * (0..n)
            .map(|i| {
                let y = 6.75 - d + (i as f64 + 0.5) * dy;
                (d - (6.75 - y)) * h(y) * dy
            })
            .sum::<f64>()
    };

    for all_on in [false, true] {
        if all_on {
            all_fixes();
        } else {
            solidcore_ops::session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        let shaft = make_box([-6.5, -6.75, -33.0], [13.0, 13.5, 29.0]).unwrap();
        let part = boolean(rod(0.0, 7.5, 15.0), shaft, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let part = boolean(part, rod(-36.0, 7.0, 15.0), BooleanOp::Union)
            .unwrap()
            .unwrap();
        let before = volume(&part);
        let order = part.own_order();
        let samples = part
            .edge_samples(&order, &[0.0, 0.25, 0.5, 0.75, 1.0])
            .unwrap();
        let upright: Vec<usize> = (0..order.edges.len())
            .filter(|&e| {
                let s = &samples[e];
                !s.is_empty()
                    && s.iter()
                        .all(|p| (p[0] - s[0][0]).abs() < 1e-9 && (p[1] - s[0][1]).abs() < 1e-9)
            })
            .collect();
        assert_eq!(upright.len(), 4);

        for d in [0.4, 0.45, 0.5, 0.7, 1.0, 1.1, 1.2] {
            let body = part.copy().unwrap();
            let order = body.own_order();
            blend_ordered(
                &body,
                &order,
                Blend::Chamfer,
                &upright,
                &[d],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .unwrap_or_else(|e| panic!("all_on={all_on} d={d}: unexpected error {e:?}"));
            assert!(
                body.check(CheckLevel::All).unwrap().is_valid(),
                "all_on={all_on} d={d}: invalid body"
            );
            assert_eq!(
                body.counts().unwrap()[0],
                18,
                "all_on={all_on} d={d}: expected 18 faces"
            );
            let removed = before - volume(&body);
            let want = expected_removed(d);
            assert!(
                (removed - want).abs() < 1e-4,
                "all_on={all_on} d={d}: removed {removed:.6} vs closed-form {want:.6}"
            );
        }
    }
}

/// #30528: chamfering a closed rim where a sphere cut crosses from a flat top face (90 deg
/// wedge) onto cylindrical rounds (~31.8 deg narrowest wedge) must keep the requested setback
/// across the whole rim instead of shrinking the flat-top arcs to the narrowest round wedge's
/// offset (~1/4 of the expected volume removed). Checked against the hand-derived Pappus lower
/// bound on the two flat-top arcs alone, against chamfering those flat-top arcs by themselves,
/// and for O(d^2) scaling across distances, both with all opt-in fixes on and with none.
#[test]
fn chamfer_rim_crossing_flat_face_and_rounds_keeps_full_width() {
    let centre = [0.0_f64, 0.0, 15.0];
    let r_sphere = 5.0_f64;

    for all_on in [true, false] {
        if all_on {
            solidcore_ops::session::set_thread_fixes(
                solidcore::kernel::UpstreamFixes::NAMES.iter().copied(),
            )
            .unwrap();
        } else {
            solidcore_ops::session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }

        let block = make_box([-5.0, -10.0, -15.0], [10.0, 20.0, 30.0]).unwrap();
        let order = block.own_order();
        let all: Vec<usize> = (0..order.edges.len()).collect();
        let opts = BlendOptions::default();
        blend_ordered(
            &block,
            &order,
            Blend::Round,
            &all,
            &[1.5],
            &[],
            Corners::Filled,
            opts,
        )
        .unwrap();

        let ball = solidcore_ops::make_sphere(centre, r_sphere).unwrap();
        let part = solidcore_ops::boolean::boolean(
            block,
            ball,
            solidcore_ops::boolean::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let before = part.volume(1e-9).unwrap();

        let order = part.own_order();
        let samples = part.edge_samples(&order, &[0.0, 0.3, 0.7, 1.0]).unwrap();
        let rim: Vec<usize> = samples
            .iter()
            .enumerate()
            .filter(|(_, pts)| {
                !pts.is_empty()
                    && pts.iter().all(|p| {
                        let dx = p[0] - centre[0];
                        let dy = p[1] - centre[1];
                        let dz = p[2] - centre[2];
                        let d = (dx * dx + dy * dy + dz * dz).sqrt();
                        (d - r_sphere).abs() < 1e-4 && p[2] > 13.0
                    })
            })
            .map(|(i, _)| i)
            .collect();
        let top_arcs: Vec<usize> = rim
            .iter()
            .copied()
            .filter(|&e| samples[e].iter().all(|p| (p[2] - 15.0).abs() < 1e-9))
            .collect();
        assert_eq!(rim.len(), 5, "all_on={all_on}");
        assert_eq!(top_arcs.len(), 2, "all_on={all_on}");
        let top_length: f64 = top_arcs
            .iter()
            .map(|&e| part.edge_length(&order, e, 1e-9).unwrap())
            .sum();

        // Chamfering the two flat-top arcs alone at d = 0.2 gives a strict lower bound on
        // chamfering the entire 5-edge rim at d = 0.2.
        let (top_only, top_order) = part.copy_with_order(&order).unwrap();
        blend_ordered(
            &top_only,
            &top_order,
            Blend::Chamfer,
            &top_arcs,
            &[0.2],
            &[],
            Corners::Filled,
            opts,
        )
        .unwrap();
        let top_only_removed = before - top_only.volume(1e-9).unwrap();

        let mut removed_by_d = Vec::new();
        for d in [0.05_f64, 0.1, 0.2, 0.3] {
            let (copy, copy_order) = part.copy_with_order(&order).unwrap();
            blend_ordered(
                &copy,
                &copy_order,
                Blend::Chamfer,
                &rim,
                &[d],
                &[],
                Corners::Filled,
                opts,
            )
            .unwrap_or_else(|e| panic!("all_on={all_on} d={d}: {e:?}"));
            let check = copy.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "all_on={all_on} d={d}: {}", check.text);

            let removed = before - copy.volume(1e-9).unwrap();
            // Pappus lower bound on the two flat-top arcs alone: right triangle of legs d
            // (area d^2/2) less the sphere's inward circular segment (< d^3 / (6 R)), centroid
            // at radius R + d/3. The rest of the rim across the rounds adds positive volume.
            let section_lb = 0.5 * d * d - (d * d * d) / (6.0 * r_sphere);
            let pappus_top_lb = section_lb * (top_length / r_sphere) * (r_sphere + d / 3.0);
            assert!(
                removed > pappus_top_lb,
                "all_on={all_on} d={d}: removed {removed:.6} <= flat-top Pappus bound {pappus_top_lb:.6}"
            );
            if (d - 0.2).abs() < 1e-12 {
                assert!(
                    removed > top_only_removed,
                    "all_on={all_on} d={d}: whole rim removed {removed:.6} <= flat-top arcs alone {top_only_removed:.6}"
                );
            }
            removed_by_d.push((d, removed));
        }

        // Quadratic scaling: doubling d from 0.05 -> 0.1 and 0.1 -> 0.2 scales the removed
        // volume by ~4x (up to O(d) curvature correction).
        let ratio_1 = removed_by_d[1].1 / removed_by_d[0].1;
        let ratio_2 = removed_by_d[2].1 / removed_by_d[1].1;
        assert!(
            (3.7..4.2).contains(&ratio_1) && (3.7..4.2).contains(&ratio_2),
            "all_on={all_on}: unexpected quadratic ratios {ratio_1:.4}, {ratio_2:.4} from {removed_by_d:?}"
        );
    }
}

/// #30530: a mirror-symmetric plate + triangular web rounded on every straight edge at 0.9
/// must produce mirror-symmetric corner patches and slanted rounds regardless of an 8e-15 mm
/// closing gap in the web's sketch profile (both with all opt-in fixes on and with none).
#[test]
fn mirror_symmetric_web_corner_patches_stay_symmetric() {
    use solidcore_ops::blend::{blend_ordered, BlendOptions};
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::datum::edge_line;
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};

    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let mut volumes = Vec::new();
    for all_on in [true, false] {
        if all_on {
            solidcore_ops::session::set_thread_fixes(
                solidcore::kernel::UpstreamFixes::NAMES.iter().copied(),
            )
            .unwrap();
        } else {
            solidcore_ops::session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        for nudged in [false, true] {
            let plate = make_box([-44.0, -15.0, 0.0], [88.0, 30.0, 6.0]).unwrap();
            let (a, b, c) = ([-4.0, -12.0, 6.0], [-4.0, 12.0, 6.0], [-4.0, 12.0, 54.0]);
            let end = if nudged {
                [-4.0, -12.000000000000004, 5.999999999999993]
            } else {
                a
            };
            let profile = [line(c, end), line(a, b), line(b, c)];
            let web = extrude(
                &profile,
                [1.0, 0.0, 0.0],
                8.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap();
            let body = boolean(plate, web, BooleanOp::Union).unwrap().unwrap();
            let (record, order) = body.to_record().unwrap();
            let lines: Vec<usize> = (0..record.edges.len())
                .filter(|&i| edge_line(&record, i).is_ok())
                .collect();
            blend_ordered(
                &body,
                &order,
                Blend::Round,
                &lines,
                &[0.9],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .unwrap();
            let check = body.check(CheckLevel::All).unwrap();
            assert!(
                check.is_valid(),
                "all_on={all_on} nudged={nudged}: {}",
                check.text
            );
            let vol = body.volume(1e-9).unwrap();
            volumes.push((all_on, nudged, vol));
            let (record, order) = body.to_record().unwrap();
            let mut patches = Vec::new();
            let mut rounds = Vec::new();
            for i in 0..record.faces.len() {
                let f = body.face_centroid(&order, i, 1e-9).unwrap();
                let [x, y, z] = f.centroid;
                if x.abs() > 3.0 && x.abs() < 6.0 && y < 0.0 && z > 5.9 && z < 30.0 {
                    if z < 10.0 {
                        patches.push((f.centroid, f.area));
                    } else {
                        rounds.push((f.centroid, f.area));
                    }
                }
            }
            assert_eq!(patches.len(), 2, "expected 2 corner patches");
            assert_eq!(rounds.len(), 2, "expected 2 slanted rounds");
            assert!(
                (patches[0].1 - patches[1].1).abs() < 1e-4,
                "all_on={all_on} nudged={nudged}: asymmetric corner patches {patches:?}"
            );
            assert!(
                (patches[0].0[0] + patches[1].0[0]).abs() < 1e-4
                    && (patches[0].0[1] - patches[1].0[1]).abs() < 1e-4
                    && (patches[0].0[2] - patches[1].0[2]).abs() < 1e-4,
                "all_on={all_on} nudged={nudged}: asymmetric patch centroids {patches:?}"
            );
            assert!(
                (rounds[0].1 - rounds[1].1).abs() < 1e-4,
                "all_on={all_on} nudged={nudged}: asymmetric slanted rounds {rounds:?}"
            );
            assert!(
                (rounds[0].0[0] + rounds[1].0[0]).abs() < 1e-4
                    && (rounds[0].0[1] - rounds[1].0[1]).abs() < 1e-4
                    && (rounds[0].0[2] - rounds[1].0[2]).abs() < 1e-4,
                "all_on={all_on} nudged={nudged}: asymmetric round centroids {rounds:?}"
            );
        }
    }
    let v0 = volumes[0].2;
    for &(all_on, nudged, v) in &volumes {
        assert!(
            (v - v0).abs() < 1e-4,
            "volume mismatch all_on={all_on} nudged={nudged}: {v} vs {v0}"
        );
    }
}

/// #31043: rounding a shallow concave (valley) crease must succeed for every radius
/// above the `RoundTooSmall` limit (`s = r * (sec(a/2) - 1) > 1e-5`), not fail inside
/// `stitch_fillet_faces` when the triangular end-cap altitude falls inside either
/// `remove_laminar_slivers` (`s <= zone_tol3d(tol / 2)`) or `split_edges_with_vertices`
/// (`s <= vertex_tol + edge_tol`).
#[test]
fn issue_31043_shallow_valley_crease_round_across_sliver_and_split_band() {
    use solidcore_ops::blend::{blend_ordered, BlendOptions};
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};

    let make_prism = |pts: &[[f64; 2]], corner: [f64; 2], depth: f64| {
        let n = pts.len();
        let profile: Vec<Curve> = (0..n)
            .map(|i| {
                let (p0, p1) = (pts[i], pts[(i + 1) % n]);
                Curve::Line {
                    start: [p0[0], p0[1], 0.0],
                    end: [p1[0], p1[1], 0.0],
                }
            })
            .collect();
        let body = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            depth,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let order = body.own_order();
        let samples = body.edge_samples(&order, &[0.0, 1.0]).unwrap();
        let edge = samples
            .iter()
            .position(|p| {
                p.len() == 2
                    && p.iter()
                        .all(|q| (q[0] - corner[0]).hypot(q[1] - corner[1]) < 1e-9)
            })
            .unwrap();
        (body, order, edge)
    };

    let check_round =
        |label: &str, pts: &[[f64; 2]], corner: [f64; 2], depth: f64, r: f64, a: f64, sign: f64| {
            let (body, order, edge) = make_prism(pts, corner, depth);
            let before = body.volume(1e-12).unwrap();
            blend_ordered(
                &body,
                &order,
                Blend::Round,
                &[edge],
                &[r],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .unwrap_or_else(|e| panic!("{label} r={r} failed: {e:?}"));
            let chk = body.check(CheckLevel::All).unwrap();
            assert!(chk.is_valid(), "{label} r={r} invalid: {chk}");
            let dv = body.volume(1e-12).unwrap() - before;
            // Exact volume change of a circular fillet of radius r along a crease of
            // turn angle a and height depth: sign * depth * r^2 * (tan(a/2) - a/2).
            let expected = sign * depth * r * r * ((a / 2.0).tan() - a / 2.0);
            assert!(
                (dv - expected).abs() <= expected.abs() * 1e-3 + 1e-9,
                "{label} r={r}: dv={dv:+.6e} vs expected={expected:+.6e}",
            );
        };

    let a_issue = (2.0_f64 / 9.1).atan() - (2.0_f64 / 9.9).atan();
    let valley = [
        [0.0, 10.0],
        [9.1, 8.0],
        [19.0, 6.0],
        [19.0, 0.0],
        [0.0, 0.0],
    ];
    let ridge = [
        [0.0, 10.0],
        [9.9, 8.0],
        [19.0, 6.0],
        [19.0, 0.0],
        [0.0, 0.0],
    ];

    for all_on in [true, false] {
        if all_on {
            solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names())
                .unwrap();
        } else {
            solidcore_ops::session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        let tag = if all_on { "all-fixes" } else { "no-fixes" };

        // Below the geometric sagitta cutoff (s < 1e-5) must still refuse as too small.
        let (body, order, edge) = make_prism(&valley, [9.1, 8.0], 2.6);
        let small = blend_ordered(
            &body,
            &order,
            Blend::Round,
            &[edge],
            &[0.25],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        );
        assert!(
            matches!(small, Err(Error::RoundTooSmall { .. })),
            "{tag} r=0.25: expected RoundTooSmall, got {small:?}",
        );

        // Issue #31043: every radius above the limit through 3.0 builds cleanly.
        for r in [0.28, 0.5, 1.0, 2.0, 2.2, 2.3, 3.0] {
            check_round(
                &format!("{tag} 0.974deg valley"),
                &valley,
                [9.1, 8.0],
                2.6,
                r,
                a_issue,
                1.0,
            );
        }

        // Control: convex ridge of the same 0.974deg turn angle removes the same volume.
        for r in [0.5, 2.0] {
            check_round(
                &format!("{tag} 0.974deg ridge"),
                &ridge,
                [9.9, 8.0],
                2.6,
                r,
                a_issue,
                -1.0,
            );
        }

        // General shallow valleys across the full sliver-deletion and edge-split sagitta band.
        for deg in [0.6_f64, 1.5, 3.0] {
            let ang = deg.to_radians();
            let dip = 10.0 * (ang / 2.0).tan();
            let pts = [
                [0.0, 10.0],
                [10.0, 10.0 - dip],
                [20.0, 10.0],
                [20.0, 0.0],
                [0.0, 0.0],
            ];
            let reach = 1.0 / (ang / 2.0).cos() - 1.0;
            for s in [1.05e-5, 2.0e-5, 3.0e-5, 4.0e-5, 6.0e-5] {
                let r = s / reach;
                check_round(
                    &format!("{tag} {deg}deg s={s:.1e}"),
                    &pts,
                    [10.0, 10.0 - dip],
                    5.0,
                    r,
                    ang,
                    1.0,
                );
            }
        }
    }
    all_fixes();
}

/// Exact volume of `box(lx, ly, lz) - sphere(corner, r)` rounded along an edge of length
/// `edge_len` meeting `corner` with the same radius `r`.
///
/// Outside the fillet spandrel, the remaining part of the octant sphere lies over
/// `{ (y, z) >= 0 : y^2 + z^2 <= r^2, (y - r)^2 + (z - r)^2 <= r^2 }`. In polar coordinates
/// `(rho, theta)` with `s(theta) = cos(theta) + sin(theta)`, the inner radius is
/// `rho_min(theta) = r * (s - sqrt(s^2 - 1))`, and integrating `sqrt(r^2 - rho^2) * rho`
/// from `rho_min` to `r` yields `(r^3 / 3) * (1 - (rho_min / r)^2)^(3/2)`.
fn box_minus_corner_sphere_equal_round_volume(
    lx: f64,
    ly: f64,
    lz: f64,
    edge_len: f64,
    r: f64,
) -> f64 {
    let steps = 64usize;
    let h = std::f64::consts::FRAC_PI_2 / (steps as f64);
    let integrand = |theta: f64| {
        let s = det::cos(theta) + det::sin(theta);
        let rho_over_r = s - (s * s - 1.0).max(0.0).sqrt();
        let u = (1.0 - rho_over_r * rho_over_r).max(0.0);
        u * u.sqrt()
    };
    let mut sum = integrand(0.0) + integrand(std::f64::consts::FRAC_PI_2);
    for i in 1..steps {
        let weight = if i % 2 == 0 { 2.0 } else { 4.0 };
        sum += weight * integrand((i as f64) * h);
    }
    let sphere_outside_fillet = (r * r * r / 3.0) * (h / 3.0) * sum;
    let full_fillet = edge_len * (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    lx * ly * lz - full_fillet - sphere_outside_fillet
}

#[test]
fn issue_31120_equal_radius_fillet_on_corner_sphere_cut() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::session;
    use solidcore_ops::{make_sphere, pick};

    struct ResetFixes;
    impl Drop for ResetFixes {
        fn drop(&mut self) {
            let _ = session::set_thread_fixes([]);
        }
    }
    let _reset = ResetFixes;

    let r_sphere = 2.5_f64;
    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            session::set_thread_fixes([]).unwrap();
        }

        let cases = [
            // North-pole meeting along the X-edge and Y-edge (#31120 repro).
            (
                "north-pole X-edge",
                [0.0, 0.0, 0.0],
                [50.0, 50.0, 22.5],
                [50.0, 0.0, 0.0],
                [25.0, 0.0, 0.0],
                50.0,
                &[2.4_f64, 2.5, 2.6][..],
            ),
            (
                "north-pole Y-edge",
                [0.0, 0.0, 0.0],
                [50.0, 50.0, 22.5],
                [50.0, 0.0, 0.0],
                [50.0, 26.25, 0.0],
                50.0,
                &[2.4_f64, 2.5, 2.6][..],
            ),
            // Equator meeting along the Z-edge.
            (
                "equator Z-edge",
                [0.0, 0.0, 0.0],
                [50.0, 50.0, 22.5],
                [50.0, 0.0, 0.0],
                [50.0, 0.0, 12.5],
                22.5,
                &[2.5_f64][..],
            ),
            // South-pole meeting along the X-edge.
            (
                "south-pole X-edge",
                [0.0, 0.0, -22.5],
                [50.0, 50.0, 22.5],
                [50.0, 0.0, 0.0],
                [25.0, 0.0, 0.0],
                50.0,
                &[2.5_f64][..],
            ),
        ];

        for (label, origin, extents, center, pick_pt, edge_len, radii) in cases {
            let mut prev_vol: Option<f64> = None;
            for &r in radii {
                let bx = make_box(origin, extents).unwrap();
                let sp = make_sphere(center, r_sphere).unwrap();
                let body = boolean(bx, sp, BooleanOp::Subtract)
                    .unwrap()
                    .expect("corner sphere cut");
                let edges = pick::edges(&body, &[pick_pt], 1e-3)
                    .unwrap()
                    .expect("edge pick");
                assert_eq!(edges.len(), 1, "{label} r={r} all_on={all_on}");
                blend(&body, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap_or_else(
                    |e| panic!("{label} r={r} all_on={all_on}: round refused: {e:?}"),
                );
                let check = body.check(CheckLevel::All).unwrap();
                assert!(
                    check.is_valid(),
                    "{label} r={r} all_on={all_on}: invalid rounded body: {}",
                    check.text
                );
                let vol = body.volume(1e-9).unwrap();
                if let Some(prev) = prev_vol {
                    assert!(
                        vol < prev,
                        "{label} r={r} all_on={all_on}: volume should decrease with radius ({vol} vs {prev})"
                    );
                }
                prev_vol = Some(vol);
                if (r - r_sphere).abs() < 1e-12 {
                    let expected = box_minus_corner_sphere_equal_round_volume(
                        extents[0], extents[1], extents[2], edge_len, r,
                    );
                    assert!(
                        (vol - expected).abs() < 1e-2,
                        "{label} r={r} all_on={all_on}: volume {vol:.6} != expected {expected:.6}"
                    );
                }
            }
        }
    }
}

/// #31041: chamfering or rounding the 2-arc bottom loop of a smooth 3-section loft through
/// overlapping two-circle sections must succeed at every size across both concave corners,
/// covering direct mitres, sub-2x-tolerance bevel-gap patches, and wider bevel-gap patches.
#[test]
fn issue_31041_chamfer_loft_bottom_loop_concave_corners() {
    use solidcore_ops::blend::{blend_ordered, BlendOptions};
    use solidcore_ops::sweep::{loft, Curve};

    let outline = |s: f64, z: f64| {
        let x = 112.25 / 8.0; // where the two circles cross, x = 14.03125 s
        let y = (20.5_f64 * 20.5 - x * x).sqrt();
        let (big, small) = (y.atan2(x), y.atan2(x - 4.0));
        let arc = |cx: f64, r: f64, start: f64, end: f64| Curve::Arc {
            center: [cx * s, 0.0, z],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r * s,
            start,
            end,
        };
        vec![
            arc(0.0, 20.5, big, std::f64::consts::TAU - big),
            arc(4.0, 18.0, -small, small),
        ]
    };
    let band = || {
        loft(
            &[outline(0.985, 0.0), outline(1.0, 3.2), outline(0.975, 7.0)],
            3,
            true,
        )
        .expect("smooth two-circle loft must build")
    };

    // Analytic bottom-loop perimeter at z = 0 (s = 0.985):
    // L = 20.5 * s * (2*pi - 2*big) + 18.0 * s * (2*small).
    let s0 = 0.985;
    let x0 = 112.25 / 8.0;
    let y0 = (20.5_f64 * 20.5 - x0 * x0).sqrt();
    let (big, small) = (y0.atan2(x0), y0.atan2(x0 - 4.0));
    let perimeter = 20.5 * s0 * (std::f64::consts::TAU - 2.0 * big) + 18.0 * s0 * (2.0 * small);

    for all_on in [true, false] {
        if all_on {
            all_fixes();
        } else {
            solidcore_ops::session::set_thread_fixes([]).unwrap();
        }
        let base_vol = band().volume(1e-9).unwrap();
        let mut prev_vol: Option<f64> = None;
        for d in [
            0.01, 0.02, 0.03, 0.05, 0.08, 0.09, 0.1, 0.12, 0.15, 0.17, 0.18, 0.2, 0.25, 0.35,
        ] {
            let body = band();
            let order = body.own_order();
            let samples = body.edge_samples(&order, &[0.0, 0.5, 1.0]).unwrap();
            let bottom: Vec<usize> = (0..order.edges.len())
                .filter(|&e| !samples[e].is_empty() && samples[e].iter().all(|p| p[2].abs() < 1e-9))
                .collect();
            assert_eq!(bottom.len(), 2, "expected 2 bottom arc edges");
            let res = blend_ordered(
                &body,
                &order,
                Blend::Chamfer,
                &bottom,
                &[d],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            );
            assert!(
                res.is_ok(),
                "chamfer d={d} all_on={all_on} must succeed: {res:?}"
            );
            let check = body.check(CheckLevel::All).unwrap();
            assert!(
                check.is_valid(),
                "chamfer d={d} all_on={all_on} must produce a valid solid: {}",
                check.text
            );
            let vol = body.volume(1e-9).unwrap();
            let removed = base_vol - vol;
            // Leading-order equal-chamfer removed volume is 0.5 * d^2 * sin(alpha) * L,
            // with wall-to-base dihedral alpha ~ 102 deg (sin(alpha) ~ 0.98).
            let approx_removed = 0.5 * d * d * perimeter;
            assert!(
                removed > 0.85 * approx_removed && removed < 1.15 * approx_removed,
                "chamfer d={d} all_on={all_on}: removed volume {removed:.6} outside [0.85, 1.15] * {approx_removed:.6}"
            );
            if let Some(prev) = prev_vol {
                assert!(
                    vol < prev,
                    "chamfer d={d} all_on={all_on}: volume {vol:.6} should decrease from {prev:.6}"
                );
            }
            prev_vol = Some(vol);
        }

        // Rounding the same bottom loop must also succeed cleanly across all regimes.
        let mut prev_round_vol: Option<f64> = None;
        for r in [0.05, 0.1, 0.2, 0.35] {
            let body = band();
            let order = body.own_order();
            let samples = body.edge_samples(&order, &[0.0, 0.5, 1.0]).unwrap();
            let bottom: Vec<usize> = (0..order.edges.len())
                .filter(|&e| !samples[e].is_empty() && samples[e].iter().all(|p| p[2].abs() < 1e-9))
                .collect();
            assert_eq!(bottom.len(), 2, "expected 2 bottom arc edges");
            let res = blend_ordered(
                &body,
                &order,
                Blend::Round,
                &bottom,
                &[r],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            );
            assert!(
                res.is_ok(),
                "round r={r} all_on={all_on} must succeed: {res:?}"
            );
            let check = body.check(CheckLevel::All).unwrap();
            assert!(
                check.is_valid(),
                "round r={r} all_on={all_on} must produce a valid solid: {}",
                check.text
            );
            let vol = body.volume(1e-9).unwrap();
            let removed = base_vol - vol;
            // Leading-order round removed volume on a dihedral angle alpha = pi/2 + beta
            // (with outward wall flare beta ~ 11 deg at z = 0) is
            // r^2 * (cot(alpha / 2) - (pi - alpha) / 2) * L.
            let alpha = std::f64::consts::FRAC_PI_2 + 0.192_f64.atan();
            let half_alpha = 0.5 * alpha;
            let approx_removed = r * r * (1.0 / half_alpha.tan() - 0.5 * (PI - alpha)) * perimeter;
            assert!(
                removed > 0.80 * approx_removed && removed < 1.20 * approx_removed,
                "round r={r} all_on={all_on}: removed volume {removed:.6} outside [0.80, 1.20] * {approx_removed:.6}"
            );
            if let Some(prev) = prev_round_vol {
                assert!(
                    vol < prev,
                    "round r={r} all_on={all_on}: volume {vol:.6} should decrease from {prev:.6}"
                );
            }
            prev_round_vol = Some(vol);
        }
    }
    all_fixes();
}

/// #31668: chamfering two crossed pipes that touch on one side must stay on the constant-offset
/// solver (not switch to station-wise equal-setback solving just because seams split the single
/// face-pair intersection loop, or because the loop's two ends meet at the tangent-pinch corner),
/// keeping refusal fast across all four pipe pairs and sizes; non-tangent crossed pipes split by
/// cylinder seams must likewise stay seam-invariant on `ConstRadius`.
#[test]
fn issue_31668_chamfer_tangent_crossed_pipes_refuses_fast() {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_geom::p1::FilletSolverId;
    use solidcore::blend::fillet_solver::p1::FilletSolverType;
    use solidcore::surface::procedural_blend::chamfer::ChamferSize;
    use solidcore_ops::blend::{blend_ordered, BlendOptions, EdgeOverflow};
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use solidcore_ops::tangent::edges_smooth_ordered;

    const SEAM_ANGLE: f64 = 0.6131;
    all_fixes();

    let build_crossed_pipes = |r1: f64, r2: f64, dy: f64, split_z: bool| -> Body {
        let cyl_z = if split_z {
            let half1 = Curve::Arc {
                center: [0.0, 0.0, -30.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r1,
                start: SEAM_ANGLE,
                end: SEAM_ANGLE + PI,
            };
            let half2 = Curve::Arc {
                center: [0.0, 0.0, -30.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r1,
                start: SEAM_ANGLE + PI,
                end: SEAM_ANGLE + std::f64::consts::TAU,
            };
            extrude(
                &[half1, half2],
                [0.0, 0.0, 1.0],
                60.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap()
        } else {
            let circle = Curve::Arc {
                center: [0.0, 0.0, -30.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: r1,
                start: SEAM_ANGLE,
                end: SEAM_ANGLE + std::f64::consts::TAU,
            };
            extrude(
                &[circle],
                [0.0, 0.0, 1.0],
                60.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap()
        };
        let cyl_x = {
            let circle = Curve::Arc {
                center: [0.0, dy, 0.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius: r2,
                start: SEAM_ANGLE,
                end: SEAM_ANGLE + std::f64::consts::TAU,
            };
            extrude(
                &[circle],
                [1.0, 0.0, 0.0],
                40.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap()
        };
        boolean(cyl_z, cyl_x, BooleanOp::Union).unwrap().unwrap()
    };

    let intersection_edges = |body: &Body, r1: f64, r2: f64, dy: f64| -> (Order, Vec<usize>) {
        let order = body.own_order();
        let samples = body.edge_samples(&order, &[0.0, 0.5, 1.0]).unwrap();
        let all_idx: Vec<usize> = (0..order.edges.len()).collect();
        let smooth = edges_smooth_ordered(body, &order, &all_idx, 0.01).unwrap();
        let edges: Vec<usize> = (0..order.edges.len())
            .filter(|&e| {
                let s = &samples[e];
                smooth[e] == Some(false)
                    && !s.is_empty()
                    && s.iter().all(|p| {
                        (p[0].hypot(p[1]) - r1).abs() < 1e-2
                            && ((p[1] - dy).hypot(p[2]) - r2).abs() < 1e-2
                    })
            })
            .collect();
        assert!(
            edges.len() >= 2,
            "expected multi-edge intersection loop for r1={r1} r2={r2} dy={dy}, got {edges:?}"
        );
        (order, edges)
    };

    // All four touching pipe pairs from #31668, plus a two-half-cylinder touching pair (distinct
    // face IDs on the Z pipe).
    let cases = [
        ("touching 19 & 18.5", 19.0, 18.5, 0.5, false),
        ("touching 18.5 & 13", 18.5, 13.0, 5.5, false),
        ("touching 16 & 15", 16.0, 15.0, 1.0, false),
        ("touching 11.5 & 10.5", 11.5, 10.5, 1.0, false),
        ("touching 19 & 18.5 split Z", 19.0, 18.5, 0.5, true),
    ];

    for (label, r1, r2, dy, split_z) in cases {
        let body = build_crossed_pipes(r1, r2, dy, split_z);
        let (_, edges) = intersection_edges(&body, r1, r2, dy);
        let (mut k, mut brep) = kernel_copy(&body);
        let chain: Vec<EdgeId> = edges.iter().map(|&i| brep.edge_list()[i]).collect();
        let mut session = FilletSession::new(&mut k, &mut brep).unwrap();
        session
            .prepare_chamfers(&k, &chain, &[ChamferSize::Distances([2.0, 2.0])])
            .unwrap();
        for idx in 0..chain.len() {
            let solver = session.solver(FilletSolverId(idx as u32)).unwrap();
            let kind = solver.solver_type().unwrap();
            assert_eq!(
                kind,
                FilletSolverType::ConstRadius,
                "{label}: edge {idx} switched to {kind:?} instead of staying ConstRadius"
            );
        }
    }

    // End-to-end refusal on the primary #31668 case in far-side pick order across large and
    // small fit-search distances.
    let body = build_crossed_pipes(19.0, 18.5, 0.5, false);
    let (order, mut edges) = intersection_edges(&body, 19.0, 18.5, 0.5);
    let shift = 2.min(edges.len().saturating_sub(1));
    edges.rotate_left(shift);
    for d in [2.0, 0.2, 0.005] {
        let res = blend_ordered(
            &body,
            &order,
            Blend::Chamfer,
            &edges,
            &[d],
            &[],
            Corners::Filled,
            BlendOptions {
                turn: Turn::Mitre,
                edge_overflow: EdgeOverflow::RollPast,
                ..BlendOptions::default()
            },
        );
        assert!(
            res.is_err(),
            "#31668 touching pipes at d={d} unexpectedly succeeded"
        );
    }

    // Plain pipe tee (cylinders R = 10 along Z and R = 6 along X, axes meeting): its smooth
    // closed intersection loop must keep station-wise equal-setback solving (ConstDist) so that
    // a 1 mm chamfer keeps 1 mm setback on both faces at every station round the loop.
    let tee = build_crossed_pipes(10.0, 6.0, 0.0, false);
    let (tee_order, tee_edges) = intersection_edges(&tee, 10.0, 6.0, 0.0);
    {
        let (mut k, mut brep) = kernel_copy(&tee);
        let chain: Vec<EdgeId> = tee_edges.iter().map(|&i| brep.edge_list()[i]).collect();
        let mut session = FilletSession::new(&mut k, &mut brep).unwrap();
        session
            .prepare_chamfers(&k, &chain, &[ChamferSize::Distances([1.0, 1.0])])
            .unwrap();
        for idx in 0..chain.len() {
            let solver = session.solver(FilletSolverId(idx as u32)).unwrap();
            let kind = solver.solver_type().unwrap();
            assert_eq!(
                kind,
                FilletSolverType::ConstDist,
                "plain pipe tee: edge {idx} should keep ConstDist station-wise solver"
            );
        }
    }
    blend_ordered(
        &tee,
        &tee_order,
        Blend::Chamfer,
        &tee_edges,
        &[1.0],
        &[],
        Corners::Filled,
        BlendOptions {
            turn: Turn::Mitre,
            edge_overflow: EdgeOverflow::RollPast,
            ..BlendOptions::default()
        },
    )
    .unwrap();
    assert!(
        tee.check(CheckLevel::All).unwrap().is_valid(),
        "plain pipe tee 1 mm chamfer must be valid"
    );
    // Measure distance from the original intersection loop to each chamfer rail on both
    // cylinders across stations spanning the full wedge variation (90 deg at z = +/-6 to
    // ~53.1 deg at y = +/-6).
    let after_order = tee.own_order();
    let sample_ts: Vec<f64> = (0..=16).map(|i| f64::from(i) / 16.0).collect();
    let after_samples = tee.edge_samples(&after_order, &sample_ts).unwrap();
    let dist_to_tee_edge = |p: [f64; 3]| -> f64 {
        let mut best_t = p[2].atan2(p[1]);
        let eval = |t: f64| -> [f64; 3] {
            let y = 6.0 * t.cos();
            let z = 6.0 * t.sin();
            let x = (100.0 - y * y).sqrt();
            [x, y, z]
        };
        let dist2 = |t: f64| -> f64 {
            let q = eval(t);
            let (dx, dy, dz) = (p[0] - q[0], p[1] - q[1], p[2] - q[2]);
            dx * dx + dy * dy + dz * dz
        };
        // Coarse scan + golden-section refinement on the exact analytic intersection loop.
        let mut best_d2 = dist2(best_t);
        for i in 0..360 {
            let t = f64::from(i) * std::f64::consts::TAU / 360.0;
            let d2 = dist2(t);
            if d2 < best_d2 {
                best_d2 = d2;
                best_t = t;
            }
        }
        let (mut lo, mut hi) = (best_t - 0.05, best_t + 0.05);
        for _ in 0..60 {
            let m1 = lo + (hi - lo) / 3.0;
            let m2 = hi - (hi - lo) / 3.0;
            if dist2(m1) < dist2(m2) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        dist2(0.5 * (lo + hi)).sqrt()
    };
    let mut z_rail_pts = Vec::new();
    let mut x_rail_pts = Vec::new();
    for pts in &after_samples {
        if pts.is_empty() {
            continue;
        }
        // Rail on cylinder Z: x > 0, r_xy = 10, outside cylinder X (r_yz > 6.2), near the tee.
        let on_z = pts.iter().all(|p| {
            p[0] > 0.0
                && (p[0].hypot(p[1]) - 10.0).abs() < 1e-3
                && p[1].hypot(p[2]) > 6.2
                && p[1].hypot(p[2]) < 8.5
        });
        // Rail on cylinder X: x > 0, r_yz = 6, outside cylinder Z (r_xy > 10.2), near the tee.
        let on_x = pts.iter().all(|p| {
            p[0] > 0.0
                && (p[1].hypot(p[2]) - 6.0).abs() < 1e-3
                && p[0].hypot(p[1]) > 10.2
                && p[0].hypot(p[1]) < 12.5
        });
        if on_z {
            z_rail_pts.extend_from_slice(pts);
        } else if on_x {
            x_rail_pts.extend_from_slice(pts);
        }
    }
    assert!(
        z_rail_pts.len() >= 10 && x_rail_pts.len() >= 10,
        "expected rail samples on both cylinders: z={} x={}",
        z_rail_pts.len(),
        x_rail_pts.len()
    );
    // Analytic curvature deviation of a 1 mm tangent-plane equal-setback chamfer at z = 0
    // (the widest wedge w = 126.87 deg, where ConstRadius with r = 1 mm shrinks to ~0.48 mm):
    // solving (1 + s)(1 - s) = (10s - 6)^2 for s = |y_Z| / 10 gives exact edge-to-rail
    // chord distances of ~0.959 mm on cylinder Z and ~1.062 mm on cylinder X (while the
    // tangent-plane setback at the feet is exactly 1.0 mm on both faces).
    let s_eq = (120.0 + 260.0_f64.sqrt()) / 202.0;
    let c_eq = (1.0 - s_eq * s_eq).sqrt();
    let r_eq = (10.0 * s_eq - 6.0) / (1.0 - s_eq);
    let exact_z_at_equator = (10.0 * c_eq - 8.0).hypot(10.0 * s_eq - 6.0);
    let exact_x_at_equator = (10.0 + r_eq) * c_eq - 8.0;
    let mut saw_equator_z = false;
    let mut saw_equator_x = false;
    let mut saw_crown_z = false;
    let mut saw_crown_x = false;
    for (face_name, pts, saw_eq, saw_cr, exact_eq) in [
        (
            "cyl_z",
            &z_rail_pts,
            &mut saw_equator_z,
            &mut saw_crown_z,
            exact_z_at_equator,
        ),
        (
            "cyl_x",
            &x_rail_pts,
            &mut saw_equator_x,
            &mut saw_crown_x,
            exact_x_at_equator,
        ),
    ] {
        for &p in pts {
            let d = dist_to_tee_edge(p);
            assert!(
                (d - 1.0).abs() < 0.07,
                "{face_name} rail at {p:?}: distance to edge = {d:.6} mm (expected ~1.0 mm)"
            );
            if p[2].abs() < 0.5 {
                *saw_eq = true;
                assert!(
                    (d - exact_eq).abs() < 0.01,
                    "{face_name} equator rail at {p:?}: distance = {d:.6} mm, analytic = {exact_eq:.6} mm"
                );
            }
            if p[1].abs() < 1.5 {
                *saw_cr = true;
                assert!(
                    (d - 1.0).abs() < 0.02,
                    "{face_name} crown rail at {p:?}: distance = {d:.6} mm (expected ~1.0 mm)"
                );
            }
        }
    }
    assert!(
        saw_equator_z && saw_equator_x && saw_crown_z && saw_crown_x,
        "rail samples must span both equator (|z|<0.5) and crown (|y|<1.5) stations"
    );
}
