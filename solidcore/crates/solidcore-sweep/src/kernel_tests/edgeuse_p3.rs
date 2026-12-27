//! The tests of `topology::edgeuse::p3` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::curve::curve::CurveKind;
use crate::geom::content::Content;
use crate::geom::content::Digest;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::p1::BSplineCurveForm;
use crate::nurbs::b_spline_curve::p1::CanonicalData;
use crate::nurbs::b_spline_curve::p1::KnotType;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p3::fit_tolerance;
use crate::topology::edgeuse::p3::raised_trim_bound;
use crate::topology::edgeuse::p3::structured_trim_deviation_bound;
use crate::topology::edgeuse::p3::trim_deviation_bound;
use solidcore_kernel::sort::CollectBTree as _;

/// #20373: a settle round's bound of a stitched round profile's circle trim is the
/// structured bound, taken at once ([`structured_trim_deviation_bound`]), not the
/// bisection's: the bound [`raised_trim_bound`] gives without `within` is that structured
/// bound bit for bit, which the bisection's full bound at the same fit is not.
#[test]
fn a_settle_round_takes_a_circle_trims_structured_bound_at_once() {
    use crate::curve::arc::ArcDefinition;
    use crate::curve::ellipse::Ellipse;
    use crate::curve::path::{PathTolerances, Segment};
    use crate::sweep::segments::sweep_along_segments;
    let mut k = Kernel::default();
    let d = ArcDefinition {
        centre: Point3::ZERO,
        axis: Vec3::X,
        reference: Vec3::Y,
        radius: 12.5,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    let profile = vec![Curve::from(Ellipse::arc(&k, &d).unwrap())];
    let path = [Segment::Line {
        start: Point3::ZERO,
        end: Point3::new(50.0, 0.0, 0.0),
    }];
    let tol = PathTolerances {
        gap: 1e-9,
        turn: 1e-12,
        length: 1e-12,
        closed: 1e-6,
    };
    let (b, _) = sweep_along_segments(&mut k, &profile, &path, true, &tol).unwrap();
    let mut seen = 0;
    for (e, rec) in b.edges().iter() {
        if !matches!(
            rec.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Ellipse(_))
        ) {
            continue;
        }
        for &x in &rec.edgeuses {
            let Some(trim) = b.edgeuse(x).unwrap().uv_trim_curve.as_ref() else {
                continue;
            };
            if matches!(trim.kind(), CurveKind::Line(_)) {
                continue;
            }
            let t = b.edge(e).unwrap().tolerance;
            let at_once = structured_trim_deviation_bound(&k, &b, x, trim)
                .unwrap()
                .unwrap();
            assert!(at_once <= t, "{at_once:e} within {t:e}");
            let full = trim_deviation_bound(&k, &b, x, trim, t, [0.0, f64::INFINITY], None)
                .unwrap()
                .unwrap();
            assert_ne!(full.to_bits(), at_once.to_bits(), "the bisection's differs");
            let settled = raised_trim_bound(&k, &b, x, trim, t, false)
                .unwrap()
                .unwrap();
            assert_eq!(settled.to_bits(), at_once.to_bits(), "{settled:e} at once");
            seen += 1;
        }
    }
    assert!(seen >= 1, "a circle trim that is not a UV line");
}

/// #20158: repeated `fit_tolerance` calls on an edge with uncached edge/face gaps (including
/// a swept B-spline face carrying a `KeptDefinition`) calculate `calc_max_edge_face_gap`
/// once per distinct face via `Kernel::caches.fit_gap_memo`, leave every edgeuse's
/// `max_edge_face_gap` and the B-rep's write stamps untouched, respect `Caches::clear` and
/// `memoize_curve_caches = false`, and return the exact same fit bit for bit.
#[test]
fn fit_tolerance_memoizes_uncached_gaps_including_defined_spline_faces() {
    use crate::curve::line::Line;
    use crate::curve::path::{PathTolerances, Segment};
    use crate::nurbs::math::CPoint;
    use crate::surface::procedural_sweep::ProceduralSweep;
    use crate::surface::surface::SurfaceKind;
    use crate::sweep::segments::sweep_along_segments;
    use crate::topology::edgeuse::p1 as eu1;

    let mut k = Kernel::default();
    // Closed profile with a curved cubic B-spline edge so the sweep produces a BSpline
    // wall face carrying a `KeptDefinition::Sweep` (where `Surface::content` is `None`
    // while `Surface::eval_content` still digests the evaluation net).
    let spline = Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 3.0, 1.5),
                Point3::new(0.0, 7.0, 1.5),
                Point3::new(0.0, 10.0, 0.0),
            ],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 4],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap(),
    );
    let profile = vec![
        spline,
        Curve::from(Line::from_points(
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, -5.0),
            3,
        )),
        Curve::from(Line::from_points(
            Point3::new(0.0, 10.0, -5.0),
            Point3::new(0.0, 0.0, -5.0),
            3,
        )),
        Curve::from(Line::from_points(
            Point3::new(0.0, 0.0, -5.0),
            Point3::new(0.0, 0.0, 0.0),
            3,
        )),
    ];
    let path = [Segment::Line {
        start: Point3::ZERO,
        end: Point3::new(20.0, 0.0, 0.0),
    }];
    let tol = PathTolerances {
        gap: 1e-9,
        turn: 1e-12,
        length: 1e-12,
        closed: 1e-6,
    };
    let (mut b, _) = sweep_along_segments(&mut k, &profile, &path, true, &tol).unwrap();

    // Find the curved extruded spline wall face (verifying `SurfOfExtrusion` itself gets
    // an `eval_content` digest), then replace its surface with its NURBS net carrying a
    // `KeptDefinition::Sweep` so `Surface::content` returns `None` while
    // `Surface::eval_content` still digests the evaluation net.
    let bs_face = b
        .face_list()
        .iter()
        .copied()
        .find(|&f| {
            matches!(
                b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                Some(SurfaceKind::SurfOfExtrusion(_) | SurfaceKind::BSpline(_))
            )
        })
        .expect("swept spline solid should have a curved wall face");
    {
        let orig = b.face(bs_face).unwrap().surface.as_ref().unwrap();
        assert!(
            orig.eval_content(&mut Digest::new()).is_some(),
            "SurfOfExtrusion / BSpline wall should have an eval_content digest"
        );
        let owner = orig.owner();
        let owner_tol = orig.owner_zone_tol_3d();
        let nurb = match orig.kind() {
            SurfaceKind::SurfOfExtrusion(_) => {
                orig.extrusion_base_with_nurb(&k).unwrap().into_owned()
            }
            SurfaceKind::BSpline(s) => s.clone_exact(),
            _ => unreachable!(),
        };
        let line_crv = |a: [f64; 3], c: [f64; 3]| {
            let pw = [
                CPoint::new(a[0], a[1], a[2], 1.0),
                CPoint::new(c[0], c[1], c[2], 1.0),
            ];
            BSplineCurve::from_data(3, 1, 3, 1, &pw, &[0.0, 0.0, 1.0, 1.0]).unwrap()
        };
        let (sweep_def, _) = ProceduralSweep::create_path_exact(
            &line_crv([0.0, 0.0, 0.0], [0.0, 10.0, 0.0]),
            &line_crv([0.0, 0.0, 0.0], [20.0, 0.0, 0.0]),
            Vec3::Y,
        )
        .unwrap();
        let mut defined = Surface::from(nurb);
        defined.set_owner(owner);
        defined.set_owner_zone_tol_3d(owner_tol);
        defined.set_sweep_definition(sweep_def);
        assert!(defined.procedural_definition().is_some());
        assert!(defined.content(&mut Digest::new()).is_none());
        assert!(defined.eval_content(&mut Digest::new()).is_some());
        b.face_mut(bs_face).unwrap().surface = Some(defined);
    }

    let e = b
        .edge_list()
        .iter()
        .copied()
        .find(|&e| {
            crate::topology::edge::faces(&b, e, None)
                .unwrap()
                .contains(&bs_face)
        })
        .expect("BSpline wall face should have a bounding edge");
    let eus = b.edge(e).unwrap().edgeuses.clone();
    let distinct_faces: std::collections::BTreeSet<_> = eus
        .iter()
        .filter_map(|&eu| eu1::face(&b, eu).unwrap())
        .collect_btree_set();
    let expected_faces = u64::try_from(distinct_faces.len()).unwrap();
    assert!(expected_faces >= 2, "edge should bound two faces");

    // Raise edge tolerance above baseline and clear edgeuse gap caches so `fit_tolerance`
    // must measure the uncached edge/face gaps.
    b.edge_mut(e).unwrap().tolerance = 1e-3;
    for &eu in &eus {
        b.edgeuse_mut(eu).unwrap().max_edge_face_gap.reset();
    }
    let stamps_before = b.write_stamps();

    k.caches.clear();
    k.work_counters.reset();
    let first = fit_tolerance(&k, &mut b, e).unwrap();
    assert_eq!(k.work_counters.fit_gap_calcs(), expected_faces);
    assert_eq!(
        k.caches
            .fit_gap_memo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        distinct_faces.len()
    );
    for _ in 0..4 {
        let again = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(again.to_bits(), first.to_bits());
    }
    assert_eq!(
        k.work_counters.fit_gap_calcs(),
        expected_faces,
        "repeated calls must hit the content-keyed memo"
    );
    for &eu in &eus {
        assert!(
            !eu1::is_max_edge_face_gap_init(&b, eu).unwrap(),
            "edgeuse gap cache must stay untouched"
        );
    }
    assert_eq!(
        b.write_stamps(),
        stamps_before,
        "fit_tolerance must not mutate the B-rep"
    );

    // Clearing kernel caches forces recomputation with the exact same answer.
    k.caches.clear();
    let after_clear = fit_tolerance(&k, &mut b, e).unwrap();
    assert_eq!(after_clear.to_bits(), first.to_bits());
    assert_eq!(k.work_counters.fit_gap_calcs(), 2 * expected_faces);

    // Disabling `memoize_curve_caches` bypasses the memo and produces identical bits.
    let k_off = Kernel {
        memoize_curve_caches: false,
        ..Default::default()
    };
    for _ in 0..5 {
        let uncached = fit_tolerance(&k_off, &mut b, e).unwrap();
        assert_eq!(uncached.to_bits(), first.to_bits());
    }
    assert_eq!(k_off.work_counters.fit_gap_calcs(), 5 * expected_faces);
    assert_eq!(
        k_off
            .caches
            .fit_gap_memo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        0
    );
}
