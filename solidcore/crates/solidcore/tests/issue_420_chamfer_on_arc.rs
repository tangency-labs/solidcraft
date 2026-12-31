//! tangency-labs/solidcore#420 (WR-421): a chamfer as wide as the corner rounds it runs
//! round. `CalcTorusFilletGeom` only handled a circular section, so a linear one went to
//! the offset trace, which collapses to a point where the neighbouring round's offset
//! reaches its axis. `fixes.fillet_chamfer_cone_on_arc` revolves the linear section into a
//! cone. The case is the fork's capi test: a 40 x 40 x 20 plate with its vertical edges
//! rounded R1, its bottom loop chamfered 1.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::{Point3, PI};
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::topology::{edge, EdgeId};
use solidcore::{Brep, Kernel};

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-6, &attrs).unwrap()
}

/// The midpoint of edge `e`.
fn midpoint(k: &Kernel, b: &Brep, e: EdgeId) -> Point3 {
    let ivl = edge::interval(b, e).unwrap();
    let curve = edge::curve(b, e).unwrap().unwrap();
    curve
        .evaluate(k, 0.5 * (ivl.min() + ivl.max()), 0, true, false)
        .unwrap()[0]
}

/// The edges whose midpoint satisfies `keep`.
fn edges_where(k: &Kernel, b: &Brep, keep: impl Fn(Point3) -> bool) -> Vec<EdgeId> {
    let edges: Vec<EdgeId> = b.edges().ids().collect();
    edges
        .into_iter()
        .filter(|&e| keep(midpoint(k, b, e)))
        .collect()
}

/// The plate's volume after its corners are rounded, after its bottom loop is chamfered,
/// and the chamfer's result.
fn chamfered_plate(fix: bool) -> (f64, f64, solidcore::Result<()>) {
    let mut k = Kernel::default();
    k.fixes.fillet_chamfer_cone_on_arc = fix;
    let mut plate = create_box(&mut k, Point3::new(-20.0, -20.0, 0.0), 40.0, 40.0, 20.0).unwrap();
    let corners = edges_where(&k, &plate, |m| (m.z - 10.0).abs() < 1e-6);
    fillet_edges(&mut k, &mut plate, &corners, 1.0, 1, 1, 1.0).unwrap();
    let rounded = volume(&k, &mut plate);
    let bottom = edges_where(&k, &plate, |m| m.z.abs() < 1e-6);
    let r = fillet_edges(&mut k, &mut plate, &bottom, 1.0, 0, 1, 1.0);
    (rounded, volume(&k, &mut plate), r)
}

#[test]
fn the_chamfer_runs_round_the_corner_rounds_with_the_fix() {
    // each straight side loses a 1 x 1 triangle along 38, each corner the triangle turned
    // a quarter about the axis: (pi / 2) / 3
    let removed = 4.0 * 38.0 * 0.5 + 4.0 * (PI / 2.0) / 3.0;

    let (rounded, after, r) = chamfered_plate(true);
    r.unwrap();
    assert!(
        (after - (rounded - removed)).abs() < 1e-7 * rounded,
        "{rounded} {after}"
    );

    // upstream traces the offset intersection, which collapses to a point, and fails
    let (_, _, r) = chamfered_plate(false);
    assert!(r.is_err(), "upstream should fail: {r:?}");
}

// ---- #2486: a chamfer on a cylinder against a plane by its definition ---------------------

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_executive::{FitKind, NoRoomReason};
use solidcore::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use solidcore::surface::procedural_blend::convert::{rebuild, to_record};
use solidcore::surface::procedural_blend::{BlendRef, ProceduralBlend};
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::SolidError;

/// The section generator and rounds (and chamfers) as their definitions.
fn definition_kernel() -> Kernel {
    Kernel::default()
}

/// A cylinder of radius 5 and height 10 on the origin, its top rim chamfered by `size`:
/// the result, the body and whether support 1 is the top plane.
fn chamfered_rim(size: ChamferSize) -> (Kernel, Brep, bool, solidcore::Result<()>) {
    let mut k = definition_kernel();
    let mut b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 10.0).unwrap();
    let rim = edges_where(&k, &b, |m| (m.z - 10.0).abs() < 1e-9);
    assert_eq!(rim.len(), 1);
    let u0 = edge::blend_edgeuse(&k, &mut b, rim[0]).unwrap().unwrap();
    let f = eu1::face(&b, u0).unwrap().unwrap();
    let plane_first = matches!(
        b.face(f).unwrap().surface.as_ref().unwrap().kind(),
        SurfaceKind::Plane(_)
    );
    let r = {
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_chamfers(&k, &rim, &[size]).unwrap();
        s.do_fillet(&mut k)
    };
    b.refresh_cached_topology();
    (k, b, plane_first, r)
}

/// The faces of `b` that are blends by their definitions, as their procedural blends
/// (none is exact here: a chamfer on a cylinder is certified).
fn definitions(b: &Brep) -> Vec<ProceduralBlend> {
    b.face_list()
        .iter()
        .filter_map(
            |&f| match b.face(f).unwrap().surface.as_ref()?.procedural_blend()? {
                BlendRef::Procedural(pb) => Some(pb.clone()),
                BlendRef::Exact { .. } => panic!("a chamfer on a cylinder is certified"),
                BlendRef::Corner { .. }
                | BlendRef::Draft { .. }
                | BlendRef::SectionBlend { .. }
                | BlendRef::FootBlend { .. } => None,
            },
        )
        .collect()
}

/// Each kind of chamfer of the cylinder's top rim is the chord by its definition, its
/// sizes kept, certified; the body loses the triangle of legs a (along the top) and b
/// (down the side) turned about the axis at its centroid's radius 5 - a/3; the record
/// round trips and re-certifies.
#[test]
fn issue_2486_rim_chamfers_on_a_cylinder_are_chords_by_their_definitions() {
    let kinds = [
        ChamferSize::Distances([1.0, 1.0]),
        ChamferSize::Distances([1.0, 1.5]),
        ChamferSize::DistanceAngle {
            distance: 1.2,
            angle: PI / 3.0,
        },
    ];
    for size in kinds {
        let (k, mut b, plane_first, r) = chamfered_rim(size);
        r.unwrap();
        let defs = definitions(&b);
        assert_eq!(defs.len(), 1, "{size:?}: one chamfer face");
        let pb = &defs[0];
        assert_eq!(pb.order(), 0, "{size:?}");
        assert_eq!(pb.chamfer().unwrap().size, size, "{size:?}");
        assert!(
            pb.bound() > 0.0 && pb.bound() < 1e-5,
            "{size:?}: {}",
            pb.bound()
        );
        let d = ChamferDefinition::new(size, 0.5 * PI).unwrap().setbacks();
        let [a, bb] = if plane_first { d } else { [d[1], d[0]] };
        let want = PI * 25.0 * 10.0 - 2.0 * PI * (5.0 - a / 3.0) * a * bb / 2.0;
        let v = volume(&k, &mut b);
        eprintln!("{size:?}: bound {:e}, volume {v} want {want}", pb.bound());
        assert!((v - want).abs() <= 1e-6 * want, "{size:?}: {v} vs {want}");
        let rec = to_record(&k, pb).unwrap();
        let back = rebuild(&k, &rec).unwrap();
        assert!(back.same_definition(&k, pb).unwrap(), "{size:?}");
        assert_eq!(to_record(&k, &back).unwrap(), rec);
    }
}

/// A chamfer whose offset into the cylinder is wider than the cylinder folds: refused as
/// before, `OffsetFolds`, naming the size that fits.
#[test]
fn issue_2486_a_rim_chamfer_whose_offset_folds_is_refused_naming_its_fit() {
    // 5.5 along the top: the offset into the cylinder (radius 5) is 5.5
    let (_, _, plane_first, _) = chamfered_rim(ChamferSize::Distances([1.0, 1.0]));
    let d = if plane_first { [5.5, 1.0] } else { [1.0, 5.5] };
    let (_, _, _, r) = chamfered_rim(ChamferSize::Distances(d));
    eprintln!("{r:?}");
    let err = r.unwrap_err();
    let SolidError::FilletRefused { reason, fit, .. } = err else {
        panic!("{err:?}");
    };
    assert_eq!(reason, Some(NoRoomReason::OffsetFolds));
    assert!(fit.size > 0.0 && fit.kind == FitKind::Scale, "{fit:?}");
}

// ---- #2546: a chamfer just short of the corner rounds' radius ------------------------------

use solidcore::topology::brep::validation::{check_brep, CheckLevel};

/// The cube of #9522 (x, y -15..15, z 0..30) with its four vertical edges rounded R5, then
/// its bottom loop of four lines and four arcs chamfered `d` with
/// `fillet_chamfer_cone_on_arc`: the kernel, the body and the chamfer's result.
fn chamfered_rounded_cube(d: f64) -> (Kernel, Brep, solidcore::Result<()>) {
    let mut k = Kernel::default();
    k.fixes.fillet_chamfer_cone_on_arc = true;
    let mut cube = create_box(&mut k, Point3::new(-15.0, -15.0, 0.0), 30.0, 30.0, 30.0).unwrap();
    let corners = edges_where(&k, &cube, |m| (m.z - 15.0).abs() < 1e-6);
    assert_eq!(corners.len(), 4);
    fillet_edges(&mut k, &mut cube, &corners, 5.0, 1, 1, 1.0).unwrap();
    let bottom = edges_where(&k, &cube, |m| m.z.abs() < 1e-6);
    assert_eq!(bottom.len(), 8);
    let r = fillet_edges(&mut k, &mut cube, &bottom, d, 0, 1, 1.0);
    (k, cube, r)
}

/// The closed form: the rounded cube less the chamfer, by the coarea formula
/// `int_0^d (d - s) (80 + 2 pi (5 - s)) ds` (the bottom face's inward offset by s has
/// perimeter 80 + 2 pi (5 - s), the chamfer's height there is d - s).
///
/// Past the rounds' radius (#12127) each corner is the cone from the arc on the round, at
/// height d, straight to the sharp corner P of the bottom face's offset by d, G1 to the two
/// flank planes along its seams: the runs' prisms (80 d^2 / 2) less the wedge the seam
/// `U_i -> P` leaves at each of their 8 ends ((d - 5) d^2 / 6 each), plus each cone's
/// (2 d / 3) times its plan area 5 (d - 5) + 25 pi / 4. That is
/// `40 d^2 + (2 / 3) 25 pi d - (4 / 3) d (d - 5) (d - 10)`, which at d = 5 is the coarea
/// formula's (the derivation is solidcore-ops' `tests/blend.rs`
/// `a_chamfer_chain_past_its_corner_rounds_comes_to_a_sharp_inner_corner`).
fn chamfered_rounded_cube_volume(d: f64) -> f64 {
    let taken = if d <= 5.0 {
        40.0 * d * d + PI * d * d * (5.0 - d / 3.0)
    } else {
        40.0 * d * d + 2.0 / 3.0 * 25.0 * PI * d - 4.0 / 3.0 * d * (d - 5.0) * (d - 10.0)
    };
    (900.0 - (4.0 - PI) * 25.0) * 30.0 - taken
}

/// The chamfer built: one valid manifold solid of the closed-form volume, 18 faces (the
/// box's six, four rounds, four plane and four cone chamfers).
fn assert_builds(d: f64) {
    let (mut k, mut b, r) = chamfered_rounded_cube(d);
    r.unwrap_or_else(|e| panic!("d {d}: {e}"));
    assert_eq!(b.face_list().len(), 18, "d {d}");
    let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "d {d}: {:?}", check.lines());
    assert!(
        solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap(),
        "d {d}"
    );
    let want = chamfered_rounded_cube_volume(d);
    let v = volume(&k, &mut b);
    assert!((v - want).abs() < 1e-9 * want, "d {d}: {v} vs {want}");
}

/// #2546 (WR-740): a chamfer just short of the rounds' radius builds. Each arc's chamfer
/// is the cone about its round's axis whose apex is 5 - d below the bottom face, and its
/// ball's centre is 5 - d from that axis: the corners' search for where the rails meet the
/// rounds' seams starts from that centre's closest point on the arc, which upstream's
/// point/curve Newton step did not find within about R / 100 of the arc's centre (a bare
/// status 1001).
#[test]
fn issue_2546_chamfers_just_short_of_the_rounds_build_at_the_closed_form() {
    // 4.9998 and 4.9999 too since the rounds are fitted as finely as their edges are
    // known (the part resolves 4e-5, not 1.6e-4)
    for d in [4.99, 4.999, 4.9995, 4.9998, 4.9999] {
        assert_builds(d);
    }
    // and exactly as wide as the rounds, the cones' apexes on the rounds' axes
    assert_builds(5.0);
}

/// The blend's approximation tolerance on this part (its solvers' `approx_tol_3d`): two
/// of them are the resolution within which a rail's two end vertices are one. Four times the
/// B-rep's 1e-5, as the rounds' edges lie on their faces (1.6e-4, four times their stored
/// tolerance, before a round was fitted as finely as its edge is known).
const APPROX_TOL: f64 = 4.0e-5;

/// #2546 (WR-739): closer to the rounds' radius, the bottom face's corner arcs (the cone
/// chamfers' rails there, radius 5 - d over a quarter turn, their ends sqrt(2) (5 - d)
/// apart) come within the part's resolution 2 tol: the chamfer is refused before the
/// corners, naming the largest size whose arcs the part resolves, 5 - 2 tol / sqrt(2), and
/// that exactly 5 builds. Below that limit it builds; at d 4.9998 it built a body of no
/// volume, and above it failed with a bare 1001.
#[test]
fn issue_2546_chamfers_within_the_resolution_of_the_rounds_are_refused_naming_the_limit() {
    let limit = 5.0 - 2.0 * APPROX_TOL / std::f64::consts::SQRT_2;
    for d in [4.99995, 4.99999, 4.999999, limit + 1e-7] {
        let (_, _, r) = chamfered_rounded_cube(d);
        let err = r.unwrap_err();
        let text = err.to_string();
        let SolidError::FilletRefused { reason, fit, .. } = err else {
            panic!("d {d}: {err:?}");
        };
        assert_eq!(reason, Some(NoRoomReason::RailBelowResolution), "d {d}");
        assert_eq!(fit.kind, FitKind::Radius, "d {d}");
        assert!(
            (fit.size - limit).abs() < 1e-12,
            "d {d}: {} vs {limit}",
            fit.size
        );
        assert!(text.contains(&format!("{}", fit.size)), "d {d}: {text}");
    }
    // the session's note names both sizes
    let mut k = Kernel::default();
    k.fixes.fillet_chamfer_cone_on_arc = true;
    let mut cube = create_box(&mut k, Point3::new(-15.0, -15.0, 0.0), 30.0, 30.0, 30.0).unwrap();
    let corners = edges_where(&k, &cube, |m| (m.z - 15.0).abs() < 1e-6);
    fillet_edges(&mut k, &mut cube, &corners, 5.0, 1, 1, 1.0).unwrap();
    let bottom = edges_where(&k, &cube, |m| m.z.abs() < 1e-6);
    let comment = {
        let mut s = FilletSession::new(&mut k, &mut cube).unwrap();
        s.prepare_constant_radius_edges(&mut k, &bottom, 4.99999, 0, 1, 1.0)
            .unwrap();
        assert!(s.do_fillet(&mut k).is_err());
        s.error_info().comment.clone()
    };
    assert!(
        comment.contains(
            "The part resolves the rail below 4.999943, and at exactly 5 it closes to a point"
        ),
        "{comment}"
    );
    // just below the limit it builds
    assert_builds(limit - 1e-7);
}

/// #2546 (WR-739), #12127: past the rounds' radius the arc's own chamfer, its section turned
/// about the round's axis, would have its rail on the bottom face on the far side of the
/// axis: no chamfer of the corner, and refused as such (`BallDoesNotFit`, naming 5). The
/// chain's chamfer is not that: its rail on the bottom face is the walls' offset by d, which
/// comes to a sharp corner, and each corner is the cone from the arc at height d to that
/// corner, the chord surface of the rounds' tight corner (#17346). Past the fit margin, at
/// 5.1 and at 7, it builds one valid solid of the closed-form volume, 18 faces. Within the
/// fit margin past 5 it is refused as before.
#[test]
fn issue_2546_chamfers_past_the_rounds_radius_build_with_sharp_inner_corners() {
    for d in [5.1, 7.0] {
        assert_builds(d);
    }
    // within the fit margin past 5 (a thousand of the arc's edge tolerance, 4e-5 on the rounded
    // cube: 0.04; the flanks' piece past their end sections, as long as d - 5 here, is not
    // resolved) it is the arc's own chamfer, refused as before, naming 5
    for d in [5.0001, 5.0002, 5.01] {
        let (_, _, r) = chamfered_rounded_cube(d);
        let err = r.unwrap_err();
        let SolidError::FilletRefused { reason, fit, .. } = err else {
            panic!("d {d}: {err:?}");
        };
        assert_eq!(reason, Some(NoRoomReason::BallDoesNotFit), "d {d}");
        assert_eq!(fit.kind, FitKind::Radius, "d {d}");
        assert!((fit.size - 5.0).abs() < 1e-12, "d {d}: {}", fit.size);
    }
}

/// #12127: where the fit margin ends. The chamfer bridge's bound `setback > 0` is open (at 0
/// the corner is the arc's own cone), so it is honoured less the fit margin, a thousand of the
/// corner arcs' edge tolerance, as every open bound of the blend is. At a right turn the
/// setback is `d - 5`: 5 plus 0.95 of the margin is refused naming 5 (the largest size up to
/// it that builds), 5 plus 1.05 of it builds at the closed form.
#[test]
fn issue_12127_the_chamfer_bridge_starts_at_the_fit_margin_past_the_rounds() {
    let mut k = Kernel::default();
    let mut cube = create_box(&mut k, Point3::new(-15.0, -15.0, 0.0), 30.0, 30.0, 30.0).unwrap();
    let corners = edges_where(&k, &cube, |m| (m.z - 15.0).abs() < 1e-6);
    fillet_edges(&mut k, &mut cube, &corners, 5.0, 1, 1, 1.0).unwrap();
    // the bottom corner arcs: their midpoints are off both straight lines' spans
    let arcs = edges_where(&k, &cube, |m| {
        m.z.abs() < 1e-6 && m.x.abs() > 10.0 && m.y.abs() > 10.0
    });
    assert_eq!(arcs.len(), 4);
    let margin = arcs
        .iter()
        .map(|&e| 1000.0 * edge::tolerance(&cube, e).unwrap())
        .fold(0.0_f64, f64::max);
    assert!(margin > 0.0 && margin < 0.1, "{margin}");
    let (_, _, r) = chamfered_rounded_cube(5.0 + 0.95 * margin);
    let SolidError::FilletRefused { reason, fit, .. } = r.unwrap_err() else {
        panic!("not a refusal");
    };
    assert_eq!(reason, Some(NoRoomReason::BallDoesNotFit));
    assert!((fit.size - 5.0).abs() < 1e-12, "{}", fit.size);
    assert_builds(5.0 + 1.05 * margin);
}

/// A chamfer whose setbacks hold at every station is a record kind no construction builds
/// yet: its record is defined (a chamfer of offsets reads and writes as before the kind), and
/// reading one is refused on every path, never built as offsets (`Unsupported` where the
/// record is read alone; a body's face reports its own failure kind).
#[test]
fn a_chamfer_of_setbacks_is_a_record_kind_refused_when_read() {
    use solidcore::surface::procedural_blend::convert::{definition_surface, from_record};
    use solidcore::surface::procedural_blend::record::{
        ChamferKindRecord, ChamferRecord, ChamferSizeRecord, FaceDefinition, RadiusRecord,
        SupportRecord,
    };
    use solidcore::surface::procedural_blend::{chamfer_record_of_db, chamfer_record_to_db};
    use solidcore::surface::surface::Surface;

    // a chamfer of offsets is written as before the kind, and old text reads as offsets
    let offsets = ChamferRecord {
        size: ChamferSizeRecord::Distances([1.0, 2.0]),
        wedge: 1.5,
        kind: ChamferKindRecord::Offsets,
    };
    let old = r#"{"size":{"Distances":[1.0,2.0]},"wedge":1.5}"#;
    assert_eq!(serde_json::to_string(&offsets).unwrap(), old);
    assert_eq!(serde_json::from_str::<ChamferRecord>(old).unwrap(), offsets);
    // a chamfer of setbacks names its kind, with a wedge of 0
    let setbacks = ChamferRecord {
        size: ChamferSizeRecord::Chord(1.5),
        wedge: 0.0,
        kind: ChamferKindRecord::Setbacks,
    };
    let text = serde_json::to_string(&setbacks).unwrap();
    assert_eq!(
        text,
        r#"{"size":{"Chord":1.5},"wedge":0.0,"kind":"Setbacks"}"#
    );
    assert_eq!(
        serde_json::from_str::<ChamferRecord>(&text).unwrap(),
        setbacks
    );
    assert_eq!(
        serde_json::to_string(&RadiusRecord::Edge).unwrap(),
        r#""Edge""#
    );

    // the database: codes 0 to 3 as before, 4 and 6 setbacks, 5 reserved
    for (record, code) in [
        (offsets, 0),
        (
            ChamferRecord {
                size: ChamferSizeRecord::DistanceAngle {
                    distance: 1.0,
                    angle: 0.5,
                },
                ..offsets
            },
            1,
        ),
        (
            ChamferRecord {
                size: ChamferSizeRecord::Chord(1.5),
                ..offsets
            },
            2,
        ),
        (
            ChamferRecord {
                size: ChamferSizeRecord::Distances([1.0, 2.0]),
                ..setbacks
            },
            4,
        ),
        (setbacks, 6),
    ] {
        let (c, numbers) = chamfer_record_to_db(&record);
        assert_eq!(c, code, "{record:?}");
        assert_eq!(chamfer_record_of_db(c, numbers).unwrap(), record);
    }
    // code 3, an equal setback in the local wedge, is a record of equal offsets (its radius
    // names the local wedge)
    assert_eq!(
        chamfer_record_of_db(3, [1.0, 0.0, 1.5]).unwrap(),
        ChamferRecord {
            size: ChamferSizeRecord::Distances([1.0, 1.0]),
            ..offsets
        }
    );
    assert!(chamfer_record_of_db(5, [1.0, 0.5, 0.0]).is_err());
    assert!(
        chamfer_record_of_db(4, [1.0, 2.0, 1.5]).is_err(),
        "a setbacks wedge"
    );
    assert!(
        chamfer_record_of_db(6, [1.5, 1.0, 0.0]).is_err(),
        "a chord's second size"
    );
    // code 7, two setbacks in the local wedge (T-7073), is a record of those offsets, as 3's;
    // the next code is unknown
    assert_eq!(
        chamfer_record_of_db(7, [1.0, 2.0, 1.5]).unwrap(),
        ChamferRecord {
            size: ChamferSizeRecord::Distances([1.0, 2.0]),
            ..offsets
        }
    );
    assert!(chamfer_record_of_db(8, [1.0, 2.0, 0.0]).is_err());
    assert!(
        chamfer_record_of_db(4, [1.0, 0.0, 0.0]).is_err(),
        "a setback of 0"
    );
    assert!(
        chamfer_record_of_db(6, [-1.5, 0.0, 0.0]).is_err(),
        "a negative chord"
    );

    // a built chamfer's record, turned into one of setbacks
    let (k, b, _, r) = chamfered_rim(ChamferSize::Distances([1.0, 1.5]));
    r.unwrap();
    let pb = &definitions(&b)[0];
    let good = to_record(&k, pb).unwrap();
    let written = serde_json::to_string(&good.definition.chamfer).unwrap();
    assert!(
        written.starts_with(r#"{"size":{"Distances":"#) && !written.contains("kind"),
        "{written}"
    );
    let mut bad = good.clone();
    bad.definition.radius = RadiusRecord::Edge;
    if let Some(c) = bad.definition.chamfer.as_mut() {
        c.kind = ChamferKindRecord::Setbacks;
        c.wedge = 0.0;
    }
    bad.validate().unwrap();
    let unsupported = |r: solidcore::Result<()>| matches!(r, Err(SolidError::Unsupported { .. }));
    assert!(
        unsupported(from_record(&k, &bad).map(|_| ())),
        "from_record"
    );
    assert!(unsupported(rebuild(&k, &bad).map(|_| ())), "rebuild");
    // nested: a round on it
    let mut outer = good.clone();
    outer.definition.supports[0] = SupportRecord::Blend(Box::new(bad.clone()));
    assert!(unsupported(from_record(&k, &outer).map(|_| ())), "nested");
    // a body record's face definition on its net
    let face = FaceDefinition::Procedural(Box::new(bad.definition.clone()));
    let net = Surface::from(pb.clone());
    assert!(
        unsupported(definition_surface(&k, &face, &net).map(|_| ())),
        "a face's definition"
    );
    // structurally: the kind and the radius go together, a wedge of 0, no distance and angle
    let mut half = bad.clone();
    half.definition.radius = good.definition.radius.clone();
    assert!(half.validate().is_err(), "setbacks with a ball");
    let mut half = good.clone();
    half.definition.radius = RadiusRecord::Edge;
    assert!(half.validate().is_err(), "the edge with offsets");
    let mut wedged = bad.clone();
    if let Some(c) = wedged.definition.chamfer.as_mut() {
        c.wedge = 1.5;
    }
    assert!(wedged.validate().is_err(), "a setbacks wedge");
    let mut angled = bad;
    if let Some(c) = angled.definition.chamfer.as_mut() {
        c.size = ChamferSizeRecord::DistanceAngle {
            distance: 1.0,
            angle: 0.5,
        };
    }
    assert!(
        angled.validate().is_err(),
        "setbacks by a distance and an angle"
    );
}

// ---- a chamfer on an arc into an earlier chamfer that ends where the arc does -------------

use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
use solidcore::kernel::UpstreamFixes;
use solidcore::query::api_queries::edge_closest_point;

/// The nearest edge of `b` to `q`, within 0.1.
fn edge_near(k: &Kernel, b: &Brep, q: Point3) -> EdgeId {
    b.edges()
        .ids()
        .filter_map(|e| {
            edge_closest_point(k, b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 0.1)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("an edge near the point")
        .0
}

/// A D 12 high: the box x 0..3, y 0..10 joined to the half disc r 5 about (3, 5), so each
/// straight side runs 3 and then tangent into the arc at x = 3. Its flat end's top edge is
/// chamfered 3, so the chamfer's top edges on y = 0 and y = 10 end exactly where the
/// straight sides meet the arc. There the arc's top edge, chamfered 0.75 next, ends at a
/// vertex of four edges: the arc, the tangent seam down the side, the first chamfer's top
/// edge and its edge on the side wall. The blend corner took the top face (its own rail's
/// face) as the end face there, found the rail's end off the part, and the chamfer failed
/// ("failure to calculate intersection of fillet surface with side face"). The arc's
/// chamfer now runs on past x = 3, straight along x in its own plane, until it meets the
/// first chamfer's face: it meets that face along one edge, with no step at x = 3. The
/// closed form: the D, `360 + 150 pi`, less the first chamfer, `3 * 3 / 2 * 10`, less the
/// second, its triangle of legs 0.75 revolved half way round about its centroid at radius
/// 4.75 (Pappus), `0.75^2 / 2 * 4.75 * pi`, less at each end the tetrahedron its run on
/// takes from the corner, (3, 0.75, 12), (3, 0, 11.25), (2.25, 0, 11.25) and the corner
/// (3, 0, 12): `0.75^3 / 6`.
#[test]
fn a_chamfer_on_an_arc_runs_into_a_chamfer_ending_at_its_tangent_point() {
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 3.0, 10.0, 12.0).unwrap();
    let disc = create_cylinder(&mut k, Point3::new(3.0, 5.0, 0.0), 5.0, 12.0).unwrap();
    let back = create_box(&mut k, Point3::new(-3.0, -1.0, -1.0), 6.0, 12.0, 14.0).unwrap();
    let half = boolean_difference(&mut k, disc, back).unwrap();
    let mut b = boolean_union(&mut k, block, half).unwrap();
    let flat_end = edge_near(&k, &b, Point3::new(0.0, 5.0, 12.0));
    fillet_edges(&mut k, &mut b, &[flat_end], 3.0, 0, 1, 0.0).unwrap();
    // the arc's top edge, in as many pieces as the half disc's seam leaves it
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let mut arc = vec![
        edge_near(&k, &b, Point3::new(3.0 + h, 5.0 - h, 12.0)),
        edge_near(&k, &b, Point3::new(3.0 + h, 5.0 + h, 12.0)),
    ];
    arc.dedup();
    fillet_edges(&mut k, &mut b, &arc, 0.75, 0, 1, 0.0).unwrap();
    let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
    assert!(check.lines().is_empty(), "check_brep: {:?}", check.lines());
    let run_on = 0.75 * 0.75 * 0.75 / 6.0;
    let want = 360.0 + 150.0 * PI - 45.0 - 0.75 * 0.75 / 2.0 * 4.75 * PI - 2.0 * run_on;
    let got = volume(&k, &mut b);
    assert!((got - want).abs() < 1e-4, "volume {got}, want {want}");
}
