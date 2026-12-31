//! A knife edge chamfered by its sizes (`FilletSession::prepare_chamfers`): the kernel rig's
//! `fillets/851-chamfer-knife-edge-tip-*` (#2793). The faces fold back on each other along the
//! edge, so there is no wedge for a chamfer's definition. Each distance is the straight line
//! from the edge to its foot on its face, in the plane square to the edge, as on any other
//! edge: the chamfer is the line between the feet, built as the linear section on the offsets
//! that stand off both faces there. An angle or a chord has no wedge to be read at and stays
//! refused, and a distance with no foot on its face is refused as a chamfer that runs off it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use std::f64::consts::PI;

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_executive::session::{FilletBody, FilletObject};
use solidcore::blend::fillet_executive::NoRoomReason;
use solidcore::curve::curve::Curve;
use solidcore::error::blend::BlendFailure;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_curves::{create_arc, create_line_segment};
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use solidcore::topology::edge;
use solidcore::topology::EdgeId;
use solidcore::{Brep, EntityRef, Kernel};

const R: f64 = 21.0;
const TIP: f64 = 62.0 + 1.0 / 6.0;
const H: f64 = 10.0;

fn kernel() -> Kernel {
    let mut k = Kernel::default();
    k.fixes.fillet_knife_edge_rounds = true;
    k
}

fn line(a: (f64, f64), b: (f64, f64)) -> Curve {
    Curve::from(create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap())
}

/// The part: a plate whose corner a circle of radius 21 about (TIP, -21) cuts, so its wall runs
/// out tangent into the back face y = 0 at the tip; extruded 10.
fn part(k: &mut Kernel) -> Brep {
    let curves = [
        line((0.0, 0.0), (TIP, 0.0)),
        Curve::from(create_arc(Vec3::new(TIP, -R, 0.0), R, 90.0, 180.0).unwrap()),
        line((TIP - R, -R), (0.0, -R)),
        line((0.0, -R), (0.0, 0.0)),
    ];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_taper_extrude(k, &refs, H, 0.0, 3, false).unwrap()
}

fn knife_edge(k: &Kernel, b: &Brep) -> EdgeId {
    let at_tip = |p: Point3| (p.x - TIP).abs() < 1e-6 && p.y.abs() < 1e-6;
    b.edge_list()
        .iter()
        .copied()
        .find(|&e| {
            let curve = edge::curve(b, e).unwrap().unwrap();
            let ivl = edge::interval(b, e).unwrap();
            let p = curve.evaluate_point(k, ivl.min()).unwrap();
            let q = curve.evaluate_point(k, ivl.max()).unwrap();
            at_tip(p) && at_tip(q) && (p.z - q.z).abs() > H / 2.0
        })
        .expect("the knife edge")
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-11, &attrs).unwrap()
}

/// What the chamfer of `on_back` along the back face and `on_wall` round the wall takes off,
/// each the straight line from the tip to its foot on its face in the plane square to the
/// edge, as on any other edge: the back face's foot is `on_back` from the tip; the wall's is the
/// chord `on_wall` of its circle, `phi = 2 asin(on_wall / 2R)` round from the tip, so
/// `on_wall^2 / 2R` below the back face. The chamfer takes the triangle tip, back foot, wall
/// foot (`on_back on_wall^2 / 4R`) less the wall's circular segment `R^2 (phi - sin phi) / 2`
/// between the tip and its foot, over the height.
fn removed(on_back: f64, on_wall: f64) -> f64 {
    let phi = 2.0 * det::asin(on_wall / (2.0 * R));
    let triangle = on_back * on_wall * on_wall / (4.0 * R);
    (triangle - 0.5 * R * R * (phi - det::sin(phi))) * H
}

fn before() -> f64 {
    (TIP - R) * R * H + R * R * (1.0 - PI / 4.0) * H
}

/// The knife edge chamfered by `size` with the kernel the rig runs: the part's volume.
fn chamfered(size: ChamferSize) -> f64 {
    let mut k = kernel();
    let mut b = part(&mut k);
    let e = knife_edge(&k, &b);
    {
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_chamfers(&k, &[e], &[size])
            .unwrap_or_else(|err| panic!("{size:?}: {err:?}"));
        s.do_fillet(&mut k)
            .unwrap_or_else(|err| panic!("{size:?}: {err:?}"));
    }
    stitch_and_orient(&mut k, &mut b, &StitchAndOrientOptions::default()).unwrap();
    assert!(is_manifold_solid(&b).unwrap(), "{size:?}: not a solid");
    volume(&k, &mut b)
}

/// Equal distances `d` are `d` along each face from the tip, not the contacts of the ball of
/// radius `d` (which put the back face's foot `sqrt(84 d)` from the tip: 13 for 2): at 2 the
/// chamfer takes 0.6347 (the rig's `fillets/851-chamfer-knife-edge-tip-2-*`), at 5 9.8994.
#[test]
fn equal_distances_are_along_each_face_from_the_tip() {
    assert!((before() - removed(2.0, 2.0) - 9_590.759_395_004_457).abs() < 1e-6);
    assert!((before() - removed(5.0, 5.0) - 9_581.494_715_888_106).abs() < 1e-6);
    for d in [0.5, 2.0, 5.0, 20.0] {
        let v = chamfered(ChamferSize::Distances([d, d]));
        let want = before() - removed(d, d);
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "d {d}: volume {v}, expected {want}"
        );
    }
}

/// An angle or a chord has no wedge to be read at on a knife edge: refused. So are distances
/// apart enough that the point standing off both feet lies on the far side of a face (at the
/// tip the faces' normals are one line, so it runs far off as the feet part: 2 along the back
/// face and 3 round the wall put it 7.1 off the back face and -7.0 off the wall): the linear
/// section on positive offsets cannot hold them, and no other size is built in their place.
#[test]
fn other_sizes_stay_refused() {
    for size in [
        ChamferSize::Distances([2.0, 3.0]),
        ChamferSize::Distances([3.0, 2.0]),
        ChamferSize::DistanceAngle {
            distance: 2.0,
            angle: 0.5,
        },
        ChamferSize::Chord(2.0),
    ] {
        let mut k = kernel();
        let mut b = part(&mut k);
        let e = knife_edge(&k, &b);
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        assert!(
            s.prepare_chamfers(&k, &[e], &[size]).is_err(),
            "{size:?} was accepted on a knife edge"
        );
    }
}

/// Equal distances at or below the body's resolution are refused as too small, naming the
/// edge, as any other chamfer's setbacks are (#21004).
#[test]
fn a_distance_below_resolution_is_refused_on_a_knife_edge() {
    let mut k = kernel();
    let mut b = part(&mut k);
    let e = knife_edge(&k, &b);
    let tolerance = b.tolerance();
    let d = tolerance;
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    let err = s
        .prepare_chamfers(&k, &[e], &[ChamferSize::Distances([d, d])])
        .unwrap_err();
    let Some(&BlendFailure::SizeBelowResolution { size, tolerance: t }) = err.blend_failure()
    else {
        panic!("{err:?}");
    };
    assert_eq!(size, d);
    assert_eq!(t, tolerance);
    assert_eq!(err.entity(), Some(EntityRef::Edge(e)), "{err:?}");
}

/// The wall is a quarter of the circle, so its far end, `(TIP - R, -R)`, is `R sqrt 2 = 29.70`
/// from the tip in a straight line: no distance round it reaches farther, and a longer one, or
/// one past the circle's diameter (42), has no foot on the wall. Refused as a chamfer that
/// would run off that face (no room), naming the edge and the wall; no other size is built in
/// its place. One a little shorter builds. (200 is past both faces: refused naming the first.)
#[test]
fn a_distance_past_the_walls_end_is_refused_naming_the_wall() {
    let reach = R * 2f64.sqrt();
    for d in [reach + 0.01, 42.5] {
        let mut k = kernel();
        let mut b = part(&mut k);
        let e = knife_edge(&k, &b);
        let wall = edge::faces(&b, e, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                !matches!(
                    solidcore::topology::face::p2::surface(&b, f)
                        .unwrap()
                        .unwrap()
                        .kind(),
                    solidcore::surface::surface::SurfaceKind::Plane(_)
                )
            })
            .expect("the wall");
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        let err = s
            .prepare_chamfers(&k, &[e], &[ChamferSize::Distances([d, d])])
            .expect_err("refused");
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::NoRoom(NoRoomReason::RailLeavesFace)),
            "d {d}: {err:?}"
        );
        assert_eq!(err.entity(), Some(EntityRef::Edge(e)), "{err:?}");
        assert!(
            matches!(
                s.error_info().side_face,
                Some(FilletObject::Topology(FilletBody::Target, EntityRef::Face(f))) if f == wall
            ),
            "d {d}: {:?}",
            s.error_info().side_face
        );
    }
    let mut k = kernel();
    let mut b = part(&mut k);
    let e = knife_edge(&k, &b);
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    let err = s
        .prepare_chamfers(&k, &[e], &[ChamferSize::Distances([200.0, 200.0])])
        .expect_err("refused");
    assert_eq!(
        err.blend_failure(),
        Some(&BlendFailure::NoRoom(NoRoomReason::RailLeavesFace)),
        "200: {err:?}"
    );
    let d = reach - 0.01;
    let v = chamfered(ChamferSize::Distances([d, d]));
    let want = before() - removed(d, d);
    assert!(
        (v - want).abs() <= 1e-9 * want,
        "d {d}: volume {v}, expected {want}"
    );
}
