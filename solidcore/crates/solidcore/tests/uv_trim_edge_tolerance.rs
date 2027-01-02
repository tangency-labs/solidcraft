//! #18162: a lazily built UV trim raises its edge's tolerance by the trim's proved distance
//! from the edge curve, not by the drop's reported error, which counts the fit tolerance (the
//! edge's own tolerance) and so nearly doubled the tolerance on every refit.
//!
//! #20940: the step that builds those trims for a whole body, `create_missing_uv_trim_curves`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::feature_executive::{FeatureExecutive, RebuildBrepType};
use solidcore::boolean::api_brep::boolean_difference;
use solidcore::curve::curve::Curve;
use solidcore::curve::line::Line;
use solidcore::geom::attribute::AttributeStore;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent1d::Extent1d;
use solidcore::math::Point3;
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::math::CPoint;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::curve_surface_gap::trim_image_gap_bound;
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::create_missing_uv_trim_curves;
use solidcore::topology::brep::p1 as bp1;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep::p2::edgeuses;
use solidcore::topology::brep::p5::create_wire_edge_from_curve;
use solidcore::topology::brep::p7::read_from_file;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::database_io::FileType;
use solidcore::topology::face::{p1 as fp1, p2 as face};
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::{edge, edgeuse, EdgeuseId};
use solidcore::{Brep, EdgeId, EntityRef, Kernel, Point2, Vec3};

fn fillet1019(k: &mut Kernel) -> Brep {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../upstream/TestFiles/pt_TestFiles/Fillet/fillet1019.smb");
    // (an unreadable fixture fails: the test must never pass without running)
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut b = Brep::new_with_infinite_region().unwrap();
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key = solidcore::topology::loopuse::notify_ref;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &key,
        records: &mut records,
        next_key: 1 << 50,
    };
    read_from_file(k, &mut b, bytes, FileType::Ascii, false, &mut env).unwrap();
    b.use_arena_naming().unwrap();
    b
}

/// The largest proved distance between `e`'s curve and the image of any of its UV trims
/// (`trim_image_gap_bound` at a thousandth of the edge's tolerance), with the number of trims.
fn trims_bound(k: &Kernel, b: &Brep, e: EdgeId) -> (f64, usize) {
    let rec = b.edge(e).unwrap();
    let ivl = rec.interval;
    let curve = rec.curve.as_ref().unwrap();
    let floor = 1e-3 * edge::tolerance(b, e).unwrap();
    let mut worst = 0.0_f64;
    let mut n = 0;
    for &eu in &rec.edgeuses {
        let Some(f) = edgeuse::p1::face(b, eu).unwrap() else {
            continue;
        };
        let (Some(trim), _) = edgeuse::p1::uv_trim_curve(b, eu).unwrap() else {
            continue;
        };
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        let g = trim_image_gap_bound(k, surface, curve, trim, [ivl.min(), ivl.max()], floor)
            .unwrap()
            .expect("the trim's distance is enclosed");
        worst = worst.max(g);
        n += 1;
    }
    (worst, n)
}

/// The end points of base edge 13 after the defeature (arena id 13 on Linux): from the corner
/// of the two cylinders at the base face's edge, (-24.917, -19.856, 5.523), down to the fillet's
/// end, (-20.337, -25.398, 0.023).
const BASE_EDGE_13: [[f64; 3]; 2] = [
    [-24.916821880874167, -19.8561528145681, 5.522751173158113],
    [-20.337332681118223, -25.39800174742429, 0.022840131454544],
];

/// The one edge of `b` whose two end points are `ends` (in either order) to 1e-4 (the ends lie
/// 9 apart, the edge's tolerance is 5e-4): an edge found by its geometry, not its arena id,
/// which another platform's float path may number otherwise.
fn edge_between(b: &Brep, ends: [[f64; 3]; 2]) -> EdgeId {
    let near = |p: Point3, q: [f64; 3]| (p - Point3::new(q[0], q[1], q[2])).length() <= 1e-4;
    let found: Vec<EdgeId> = bp1::edges(b, None)
        .unwrap()
        .into_iter()
        .filter(|&e| {
            let pts: Vec<Point3> = edge::vertices(b, e, None)
                .unwrap()
                .into_iter()
                .flatten()
                .map(|v| b.vertex(v).unwrap().point)
                .collect();
            let [p, q] = pts[..] else {
                return false;
            };
            (near(p, ends[0]) && near(q, ends[1])) || (near(p, ends[1]) && near(q, ends[0]))
        })
        .collect();
    assert_eq!(found.len(), 1, "edges between {ends:?}: {found:?}");
    found[0]
}

/// fillet1019, feature face 6 defeatured (`single_face_fillet1019_6`): base edge 13 lies on
/// two cylinders, with lazily built trims on both. Each refit raised it from its own
/// tolerance (1.37e-3 before the fix). Now its tolerance covers the proved distance of its
/// trims `B` and is at most twice it: twice the bound at the raise, which is computed at a
/// coarser floor (a thousandth of the tolerance then) and so is up to a few per cent above `B`.
#[test]
fn a_lazy_trim_raises_its_edge_by_its_proved_distance() {
    let mut k = Kernel::default();
    let mut b = fillet1019(&mut k);
    let face = bp1::faces(&b, None).unwrap()[6];
    {
        let mut ex = FeatureExecutive::new(&mut k, &mut b).unwrap();
        ex.add_feature(
            &mut k,
            &[face],
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        )
        .unwrap()
        .unwrap();
        let kept = ex.do_defeature(&mut k).unwrap();
        assert!(kept.is_empty(), "{kept:?}");
    }
    let e = edge_between(&b, BASE_EDGE_13);
    let tol = edge::tolerance(&b, e).unwrap();
    let (bound, trims) = trims_bound(&k, &b, e);
    assert_eq!(trims, 4, "both edge uses of both faces have trims");
    assert!(
        tol >= bound,
        "tolerance {tol:e} below the proved distance {bound:e}"
    );
    assert!(
        tol <= 2.05 * bound,
        "tolerance {tol:e} past twice the proved distance {bound:e}"
    );
}

/// A 10 cube with an r 2 hole through it along z (planes and a cylinder), then every other
/// UV trim curve removed, then one wire edge added beside it (a straight segment, whose two
/// edge uses have no face use). Returns the body and the wire edge's uses.
fn holed_cube_with_missing_trims_and_a_wire(k: &mut Kernel) -> (Brep, Vec<EdgeuseId>) {
    let cube = create_box(k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let tool = create_cylinder(k, Point3::new(5.0, 5.0, -1.0), 2.0, 12.0).unwrap();
    let mut b = boolean_difference(k, cube, tool).unwrap();
    let holders: Vec<EdgeuseId> = edgeuses(&b, None)
        .unwrap()
        .into_iter()
        .filter(|&eu| {
            edgeuse::p1::uv_trim_curve_pointer(&b, eu)
                .unwrap()
                .is_some()
        })
        .collect();
    for eu in holders.into_iter().step_by(2) {
        edgeuse::p1::set_uv_trim_curve(
            &mut b,
            eu,
            edgeuse::p1::UvTrimCurveArg::Null,
            0.0,
            true,
            None,
        )
        .unwrap();
    }
    let segment = BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 1,
        control_points: &[Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 5.0)],
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[2, 2],
        knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })
    .unwrap();
    let wire = create_wire_edge_from_curve(
        k,
        &mut b,
        Curve::from(segment),
        Extent1d::from_min_max(0.0, 1.0),
    )
    .unwrap();
    let wire_uses = b.edge(wire).unwrap().edgeuses.clone();
    (b, wire_uses)
}

/// The edge uses of `b` on a face, split into those with a UV trim curve (their own or their
/// mate's) and those without.
fn face_uses_by_trim(b: &Brep) -> (Vec<EdgeuseId>, Vec<EdgeuseId>) {
    edgeuses(b, None)
        .unwrap()
        .into_iter()
        .filter(|&eu| edgeuse::p1::faceuse(b, eu).unwrap().is_some())
        .partition(|&eu| edgeuse::p1::uv_trim_curve(b, eu).unwrap().0.is_some())
}

/// #20940: `create_missing_uv_trim_curves` on a body where some edge uses on faces have a UV
/// trim curve and some have none, with a wire edge beside them. Afterwards every edge use
/// on a face has one, the ones that had one hold the same curve, the wire edge's uses are as
/// they were, and a second call leaves the whole body as it was.
#[test]
fn every_edge_use_on_a_face_gets_its_missing_uv_trim_curve() {
    let mut k = Kernel::default();
    let (mut b, wire_uses) = holed_cube_with_missing_trims_and_a_wire(&mut k);
    assert_eq!(wire_uses.len(), 2, "a wire edge has two uses");
    for &eu in &wire_uses {
        assert!(edgeuse::p1::faceuse(&b, eu).unwrap().is_none());
    }
    let (with, without) = face_uses_by_trim(&b);
    assert!(!with.is_empty(), "some edge uses keep their trims");
    assert!(!without.is_empty(), "some edge uses have no trim");
    let trim_of = |b: &Brep, eu: EdgeuseId| {
        format!(
            "{:?}",
            edgeuse::p1::uv_trim_curve(b, eu).unwrap().0.unwrap()
        )
    };
    let kept_before: Vec<String> = with.iter().map(|&eu| trim_of(&b, eu)).collect();
    let wire_before: Vec<String> = wire_uses
        .iter()
        .map(|&eu| format!("{:?}", b.edgeuse(eu).unwrap()))
        .collect();

    create_missing_uv_trim_curves(&k, &mut b).unwrap();

    let (with_after, without_after) = face_uses_by_trim(&b);
    assert_eq!(without_after, Vec::<EdgeuseId>::new());
    assert_eq!(with_after.len(), with.len() + without.len());
    let kept_after: Vec<String> = with.iter().map(|&eu| trim_of(&b, eu)).collect();
    assert_eq!(
        kept_after, kept_before,
        "a trim that was there is not rebuilt"
    );
    let wire_after: Vec<String> = wire_uses
        .iter()
        .map(|&eu| format!("{:?}", b.edgeuse(eu).unwrap()))
        .collect();
    assert_eq!(
        wire_after, wire_before,
        "a wire edge's uses are not touched"
    );
    for &eu in &wire_uses {
        assert!(edgeuse::p1::uv_trim_curve_pointer(&b, eu)
            .unwrap()
            .is_none());
    }

    let once = format!("{b:?}");
    create_missing_uv_trim_curves(&k, &mut b).unwrap();
    assert!(format!("{b:?}") == once, "a second call changed the body");
}

/// A 10 cube whose top is a flat bicubic B-spline patch, its control points at 0, 1, 7 and 10
/// tenths of the way across each side, so an edge's trim on it is a curve, fitted, not a UV line.
fn patch_topped_cube(k: &mut Kernel) -> Brep {
    let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let top = bp1::faces(&b, None)
        .unwrap()
        .into_iter()
        .find(|&f| {
            let s = face::surface(&b, f).unwrap().unwrap();
            let d = s.natural_uv_domain_with_nurb(k).unwrap();
            let p = s.evaluate_point(k, d.mid()).unwrap();
            (p.z - 10.0).abs() <= 1e-9
        })
        .unwrap();
    let plane = face::surface(&b, top).unwrap().unwrap().copy(k).unwrap();
    let d = plane.natural_uv_domain_with_nurb(k).unwrap();
    let corner = |a: f64, c: f64| {
        let u = d.u_interval().min() + a * (d.u_interval().max() - d.u_interval().min());
        let v = d.v_interval().min() + c * (d.v_interval().max() - d.v_interval().min());
        plane.evaluate_point(k, Point2::new(u, v)).unwrap()
    };
    let at = [0.0, 0.1, 0.7, 1.0];
    let rows: Vec<Vec<CPoint>> = at
        .iter()
        .map(|&a| {
            at.iter()
                .map(|&c| {
                    let p = corner(a, c);
                    CPoint::new(p.x, p.y, p.z, 1.0)
                })
                .collect()
        })
        .collect();
    let cubic = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let nurb = solidcore::nurbs::srf_basic::Surface::new(rows, 3, 3, cubic.clone(), cubic).unwrap();
    let owner = b.owner_identity(EntityRef::Face(top));
    let patch = Surface::from(BSplineSurface::from_nurb(nurb, true));
    fp1::set_surface(k, &mut b, top, owner, patch, true).unwrap();
    b
}

/// A 10 cube whose top is a flat bicubic B-spline patch, its control points at 0, 1, 7 and 10
/// tenths of the way across each side (so an edge's trim on it is a curve, fitted, not a UV
/// line), the edge along x at y = 0, z = 10 moved 3e-3 up, off the patch (and still in the
/// side y = 0), and its tolerance raised to the gap: both its trims rebuilt four times, as a
/// boolean refits the trims of an edge it splits. Fitted at the edge's own tolerance, the
/// patch's trim lay up to that tolerance from the edge, and `SetUVTrimCurve` raised the edge
/// to twice its distance, so each rebuild raised it again: an imported part's edge along a
/// 5.6e-3 wide rounding went from 2.1e-3 to 1.14e-2 in one union, and the rounding's long
/// edges then lay within tolerance of each other; this edge went from 7.6e-3 to 2.8e-2. In a
/// boolean (`Kernel::with_loose_trim_refit`, as here) a trim that would raise an edge that
/// loose is now fitted again, tighter (tangency-labs/solidcore#3399, until now only in a
/// cover test): the edge covers its gap, and later rebuilds raise it no further.
#[test]
fn rebuilding_a_trim_does_not_raise_its_edge_again() {
    let mut k = Kernel::default();
    let mut b = patch_topped_cube(&mut k);
    let e = edge_between(&b, [[0.0, 0.0, 10.0], [10.0, 0.0, 10.0]]);
    let gap = 3e-3;
    let up = Axis2Placement::new(
        Point3::new(0.0, 0.0, gap),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    b.edge_mut(e)
        .unwrap()
        .curve
        .as_mut()
        .unwrap()
        .transform(&k, &up, None)
        .unwrap();
    edge::set_tolerance(&mut b, e, gap, true, true).unwrap();
    let all: Vec<EdgeuseId> = edgeuses(&b, None).unwrap();
    for &eu in &all {
        edgeuse::p1::set_uv_trim_curve(
            &mut b,
            eu,
            edgeuse::p1::UvTrimCurveArg::Null,
            0.0,
            true,
            None,
        )
        .unwrap();
    }
    for &eu in &all {
        let built = k
            .with_loose_trim_refit(|k| {
                edgeuse::p3::get_or_create_uv_trim_curve(k, &mut b, eu, false, false, true)
            })
            .unwrap();
        built.status.unwrap();
    }
    let uses = b.edge(e).unwrap().edgeuses.clone();
    let mut rounds = vec![edge::tolerance(&b, e).unwrap()];
    for _ in 0..3 {
        for &eu in &uses {
            edgeuse::p1::set_uv_trim_curve(
                &mut b,
                eu,
                edgeuse::p1::UvTrimCurveArg::Null,
                0.0,
                true,
                None,
            )
            .unwrap();
        }
        for &eu in &uses {
            let built = k
                .with_loose_trim_refit(|k| {
                    edgeuse::p3::get_or_create_uv_trim_curve(k, &mut b, eu, false, false, true)
                })
                .unwrap();
            built.status.unwrap();
        }
        rounds.push(edge::tolerance(&b, e).unwrap());
    }
    assert!(rounds.iter().all(|&t| t >= gap), "{rounds:?}");
    // (each rebuild doubled it before: 7.6e-3, 1.5e-2, 2.8e-2; now about 6.0e-3 throughout,
    // a rebuild moving it by its fit's rounding only)
    let first = rounds[0];
    assert!(first <= 2.05 * gap, "{rounds:?}");
    assert!(
        rounds.iter().all(|&t| t <= first * (1.0 + 1e-5)),
        "each rebuild raised the edge again: {rounds:?}"
    );
}

/// The patch-topped cube with its edge along x at y = 0, z = 10 moved 0.05 back along x, so it
/// starts past the patch's side, and its tolerance 0.08, covering the move, its trims built as a
/// boolean builds them (`Kernel::with_loose_trim_refit`). Fitted at the edge's tolerance the
/// patch's trim takes the whole edge; fitted again tighter (the edge is loose),
/// its drop does not take the edge's start and trims the edge, and with it the trim already
/// on the side y = 0. That refit is refused and the edge put back whole: so is the side's
/// trim, which shares the edge's interval. Built in both orders, so whichever is the patch's,
/// the other trim is there when it is refitted.
#[test]
fn a_refused_refit_leaves_the_edges_other_trim_whole() {
    for reversed in [false, true] {
        let mut k = Kernel::default();
        let mut b = patch_topped_cube(&mut k);
        let e = edge_between(&b, [[0.0, 0.0, 10.0], [10.0, 0.0, 10.0]]);
        let back = Axis2Placement::new(
            Point3::new(-0.05, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        b.edge_mut(e)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .transform(&k, &back, None)
            .unwrap();
        edge::set_tolerance(&mut b, e, 0.08, true, true).unwrap();
        let mut uses = b.edge(e).unwrap().edgeuses.clone();
        if reversed {
            uses.reverse();
        }
        for &eu in &uses {
            edgeuse::p1::set_uv_trim_curve(
                &mut b,
                eu,
                edgeuse::p1::UvTrimCurveArg::Null,
                0.0,
                true,
                None,
            )
            .unwrap();
        }
        let whole = edge::interval(&b, e).unwrap();
        let mut owners = Vec::new();
        for &eu in &uses {
            let built = k
                .with_loose_trim_refit(|k| {
                    edgeuse::p3::get_or_create_uv_trim_curve(k, &mut b, eu, false, false, true)
                })
                .unwrap();
            built.status.unwrap();
            let trim = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref();
            owners.push(trim.and_then(Curve::owner));
        }
        assert_eq!(edge::interval(&b, e).unwrap(), whole, "reversed {reversed}");
        // a trim that was put back is still its use's, one on each side of the edge
        assert!(owners.iter().flatten().count() >= 2, "{owners:?}");
        for (&eu, owner) in uses.iter().zip(&owners) {
            let trim = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref();
            assert_eq!(trim.and_then(Curve::owner), *owner, "reversed {reversed}");
        }
        // which the body check asks for too (`SmEdgeuse` test 6)
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        let foreign: Vec<_> = check
            .lines()
            .into_iter()
            .filter(|l| l.contains("Test #6 "))
            .collect();
        assert!(foreign.is_empty(), "reversed {reversed}: {foreign:?}");
        for &eu in &uses {
            let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                continue;
            };
            let ivl = trim.natural_interval();
            assert!(
                (ivl.min() - whole.min()).abs() <= 1e-9 && (ivl.max() - whole.max()).abs() <= 1e-9,
                "reversed {reversed}: a trim on {:?} for the edge's {:?}",
                (ivl.min(), ivl.max()),
                (whole.min(), whole.max())
            );
        }
    }
}

/// #39019: a 10 cube as a file gives it whose four top corners lie 5e-4 above the top's plane
/// (the edges unbounded lines, no flat face with a trim). Each top edge's largest distance from
/// that plane is 5e-4, so building its trim raises it to twice that, 1e-3, and the other edges
/// stay at the body's tolerance. The distance is read from the edge's ends: no bisection runs.
/// (Each such edge took one before, 8 to 20 ms.)
#[test]
fn trims_of_edges_off_a_flat_face_are_bounded_without_a_bisection() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let off = 5e-4;
    for e in bp1::edges(&b, None).unwrap() {
        let rec = b.edge_mut(e).unwrap();
        let (lo, hi) = (rec.interval.min(), rec.interval.max());
        let curve = rec.curve.as_ref().unwrap();
        let [p, q] = [lo, hi].map(|t| curve.evaluate_point(&k, t).unwrap());
        let v = (q - p) / (hi - lo);
        rec.curve = Some(Curve::from(Line::infinite(p - v * lo, v, 3, false)));
    }
    let on_top = |b: &Brep, e: EdgeId| {
        edge::vertices(b, e, None)
            .unwrap()
            .into_iter()
            .flatten()
            .all(|v| b.vertex(v).unwrap().point.z > 9.0)
    };
    let top = bp1::faces(&b, None)
        .unwrap()
        .into_iter()
        .find(|&f| {
            let s = face::surface(&b, f).unwrap().unwrap();
            let d = s.natural_uv_domain_with_nurb(&k).unwrap();
            (s.evaluate_point(&k, d.mid()).unwrap().z - 10.0).abs() <= 1e-9
        })
        .unwrap();
    let down = Axis2Placement::new(
        Point3::new(0.0, 0.0, -off),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    let mut plane = b.face(top).unwrap().surface.clone().unwrap();
    plane.transform(&k, &down, None).unwrap();
    b.face_mut(top).unwrap().surface = Some(plane);
    let own = b.tolerance();
    for eu in edgeuses(&b, None).unwrap() {
        edgeuse::p1::delete_uv_trim_curve(&mut b, eu).unwrap();
    }
    k.work_counters.reset();

    create_missing_uv_trim_curves(&k, &mut b).unwrap();

    let (_, without) = face_uses_by_trim(&b);
    assert_eq!(without, Vec::<EdgeuseId>::new());
    let mut lifted = 0;
    for e in bp1::edges(&b, None).unwrap() {
        let tol = edge::tolerance(&b, e).unwrap();
        if on_top(&b, e) {
            lifted += 1;
            assert!((tol - 2.0 * off).abs() <= 1e-12, "{tol:e}");
        } else {
            assert!(tol <= own, "{tol:e}");
        }
    }
    assert_eq!(lifted, 4);
    assert_eq!(k.work_counters.trim_bisection_pieces(), 0);
    assert_eq!(k.work_counters.fitted_trim_bisections(), 0);
}
