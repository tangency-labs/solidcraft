//! One open profile swept along two rails (`sweep::loft_rails::sweep_two_rails`): at each
//! station of the rails' common parameter the profile is placed with its ends on the two rails,
//! the chord between them its across direction and size. A line between two parallel line rails
//! sweeps a planar strip exactly; diverging line rails scale the profile in closed form (Scale)
//! or only across (Stretch); a curved pair keeps the profile's ends on the rails within the
//! certified bound; a closed profile is refused.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::curve::curve::Curve;
use solidcore::math::det;
use solidcore::math::Point3;
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::query::api_queries::curve_closest_point;
use solidcore::query::api_queries::surface_closest_point;
use solidcore::sweep::loft_rails::{sweep_two_rails, RailLoftOptions};
use solidcore::sweep::stations::RailFit;
use solidcore::topology::FaceId;
use solidcore::topology::{Brep, EdgeId};
use solidcore::{Kernel, SolidError};

fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn line(a: Point3, b: Point3) -> Curve {
    Curve::from(create_line_segment(a, b).expect("line"))
}

/// The cubic Bezier on `points`.
fn cubic(points: [Point3; 4]) -> Curve {
    Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 4],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .expect("cubic"),
    )
}

/// A bump across x from 0 to 10, rising to z = 1.5 (the cubic on (0, 0, 0), (3, 0, 2),
/// (7, 0, 2), (10, 0, 0)).
const BUMP: [[f64; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [3.0, 0.0, 2.0],
    [7.0, 0.0, 2.0],
    [10.0, 0.0, 0.0],
];

fn bump() -> Curve {
    cubic(BUMP.map(|[x, y, z]| p(x, y, z)))
}

fn opts(tolerance: f64, fit: RailFit) -> RailLoftOptions {
    let mut o = RailLoftOptions::new(tolerance);
    o.fit = fit;
    o
}

/// The edge of `b` between the points `a` and `z` (either way round).
fn edge_between(b: &Brep, a: Point3, z: Point3) -> EdgeId {
    let at = |v, q: Point3| (b.vertex(v).expect("vertex").point - q).length() < 1e-9;
    *b.edge_list()
        .iter()
        .find(|&&e| {
            let [s, t] = b.edge(e).expect("edge").vertices;
            (at(s, a) && at(t, z)) || (at(s, z) && at(t, a))
        })
        .unwrap_or_else(|| panic!("no edge from {a:?} to {z:?}"))
}

/// Every point of `want` lies on edge `e`'s curve, to `tol`.
fn on_edge(k: &Kernel, b: &Brep, e: EdgeId, want: &[Point3], tol: f64) {
    let c = b.edge(e).expect("edge").curve.as_ref().expect("curve");
    for q in want {
        let d = curve_closest_point(k, c, *q)
            .expect("closest")
            .closest
            .distance;
        assert!(d <= tol, "{q:?} is {d} off the edge");
    }
}

/// The bump at the cubic's parameter `u`, its x scaled by `kx`, its z by `kz`, at y = `y`.
fn bump_at(u: f64, kx: f64, kz: f64, y: f64) -> Point3 {
    let b = [
        det::powi(1.0 - u, 3),
        3.0 * u * det::powi(1.0 - u, 2),
        3.0 * u * u * (1.0 - u),
        det::powi(u, 3),
    ];
    let mut q = p(0.0, y, 0.0);
    for (w, c) in b.iter().zip(BUMP) {
        q.x += w * c[0] * kx;
        q.z += w * c[2] * kz;
    }
    q
}

#[test]
fn a_line_between_parallel_line_rails_sweeps_a_planar_strip_exactly() {
    let mut k = Kernel::default();
    let profile = line(p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0));
    let r1 = line(p(0.0, 0.0, 0.0), p(0.0, 20.0, 0.0));
    let r2 = line(p(10.0, 0.0, 0.0), p(10.0, 20.0, 0.0));
    let made = sweep_two_rails(&mut k, &[&profile], [&r1, &r2], &opts(1e-6, RailFit::Scale))
        .expect("swept");
    assert_eq!(made.bounds.len(), 2);
    for b in &made.bounds {
        assert!(*b <= 1e-9, "the strip is exact: {b}");
    }
    let b = &made.skin.brep;
    for &v in b.vertex_list() {
        assert!(b.vertex(v).expect("vertex").point.z.abs() <= 1e-12);
    }
    let far = edge_between(b, p(0.0, 20.0, 0.0), p(10.0, 20.0, 0.0));
    on_edge(&k, b, far, &[p(2.5, 20.0, 0.0), p(7.5, 20.0, 0.0)], 1e-9);
}

#[test]
fn diverging_line_rails_scale_the_profile_in_closed_form() {
    // the chord grows from 10 to 20: at the far end the bump is twice as wide, and with Scale
    // twice as high, with Stretch as high as it was
    let r1 = line(p(0.0, 0.0, 0.0), p(0.0, 20.0, 0.0));
    let r2 = line(p(10.0, 0.0, 0.0), p(20.0, 20.0, 0.0));
    for (fit, kz) in [(RailFit::Scale, 2.0), (RailFit::Stretch, 1.0)] {
        let mut k = Kernel::default();
        let profile = bump();
        let made = sweep_two_rails(&mut k, &[&profile], [&r1, &r2], &opts(1e-6, fit))
            .unwrap_or_else(|e| panic!("{fit:?}: {e}"));
        for b in &made.bounds {
            assert!(*b <= 1e-6, "{fit:?}: {b}");
        }
        let b = &made.skin.brep;
        let far = edge_between(b, p(0.0, 20.0, 0.0), p(20.0, 20.0, 0.0));
        let want: Vec<Point3> = (0..=10)
            .map(|i| bump_at(f64::from(i) / 10.0, 2.0, kz, 20.0))
            .collect();
        on_edge(&k, b, far, &want, 1e-9);
    }
}

#[test]
fn a_curved_pair_keeps_the_profile_on_the_rails_within_the_bound() {
    let mut k = Kernel::default();
    let profile = bump();
    let r1 = cubic([
        p(0.0, 0.0, 0.0),
        p(0.0, 7.0, 1.0),
        p(-1.0, 14.0, -1.0),
        p(0.0, 20.0, 0.0),
    ]);
    let r2 = cubic([
        p(10.0, 0.0, 0.0),
        p(12.0, 7.0, 0.0),
        p(13.0, 14.0, 1.0),
        p(12.0, 20.0, 0.0),
    ]);
    let tol = 1e-3;
    let made = sweep_two_rails(&mut k, &[&profile], [&r1, &r2], &opts(tol, RailFit::Scale))
        .expect("swept");
    assert_eq!(made.bounds.len(), 2);
    for b in &made.bounds {
        assert!(*b <= tol, "{b}");
    }
    assert!(made.wires >= 3);
    // the far ends of the rails are corners of the skin
    let b = &made.skin.brep;
    edge_between(b, p(0.0, 20.0, 0.0), p(12.0, 20.0, 0.0));
}

/// How far `q` is from edge `e`'s curve.
fn off(k: &Kernel, b: &Brep, e: EdgeId, q: Point3) -> f64 {
    let c = b.edge(e).expect("edge").curve.as_ref().expect("curve");
    curve_closest_point(k, c, q)
        .expect("closest")
        .closest
        .distance
}

/// The cubic on `points` drawn the other way.
fn backwards(points: [Point3; 4]) -> Curve {
    let [a, b, c, d] = points;
    cubic([d, c, b, a])
}

#[test]
fn a_rail_drawn_towards_the_profile_sweeps_as_the_same_rail_drawn_away_from_it() {
    // #35708: a rail is a curve between two points, and which of them is its start is how it
    // was drawn. A rail ending on the profile is the same rail, so the sweep is the same sweep.
    let mut k = Kernel::default();
    // the exact strip, its second rail drawn from the far end back to the profile
    let profile = line(p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0));
    let r1 = line(p(0.0, 0.0, 0.0), p(0.0, 20.0, 0.0));
    let r2 = line(p(10.0, 20.0, 0.0), p(10.0, 0.0, 0.0));
    let made = sweep_two_rails(&mut k, &[&profile], [&r1, &r2], &opts(1e-6, RailFit::Scale))
        .expect("swept with the second rail drawn backwards");
    assert_eq!(made.bounds.len(), 2);
    for b in &made.bounds {
        assert!(*b <= 1e-9, "the strip is exact: {b}");
    }
    let b = &made.skin.brep;
    let far = edge_between(b, p(0.0, 20.0, 0.0), p(10.0, 20.0, 0.0));
    on_edge(&k, b, far, &[p(2.5, 20.0, 0.0), p(7.5, 20.0, 0.0)], 1e-9);

    // the curved pair: a cubic drawn backwards has the mirrored parameter, so the stations are
    // the same stations and the sweep takes as many wires, whichever rails are drawn backwards
    let profile = bump();
    let c1 = [
        p(0.0, 0.0, 0.0),
        p(0.0, 7.0, 1.0),
        p(-1.0, 14.0, -1.0),
        p(0.0, 20.0, 0.0),
    ];
    let c2 = [
        p(10.0, 0.0, 0.0),
        p(12.0, 7.0, 0.0),
        p(13.0, 14.0, 1.0),
        p(12.0, 20.0, 0.0),
    ];
    let tol = 1e-3;
    let o = opts(tol, RailFit::Scale);
    let forwards =
        sweep_two_rails(&mut k, &[&profile], [&cubic(c1), &cubic(c2)], &o).expect("swept forwards");
    let probes = [p(3.0, 20.0, 1.0), p(6.0, 20.0, 1.8), p(9.0, 21.0, 2.0)];
    let far_forwards = edge_between(&forwards.skin.brep, p(0.0, 20.0, 0.0), p(12.0, 20.0, 0.0));
    let from_forwards = probes.map(|q| off(&k, &forwards.skin.brep, far_forwards, q));
    for (name, rails) in [
        ("the first", [backwards(c1), cubic(c2)]),
        ("the second", [cubic(c1), backwards(c2)]),
        ("both", [backwards(c1), backwards(c2)]),
        // and given in the other order
        ("both, swapped", [backwards(c2), backwards(c1)]),
    ] {
        let [ra, rb] = &rails;
        let made = sweep_two_rails(&mut k, &[&profile], [ra, rb], &o)
            .unwrap_or_else(|e| panic!("{name} drawn backwards: {e:?}"));
        assert_eq!(made.bounds.len(), 2, "{name}");
        for b in &made.bounds {
            assert!(*b <= tol, "{name}: {b}");
        }
        assert_eq!(made.wires, forwards.wires, "{name}");
        let b = &made.skin.brep;
        let far = edge_between(b, p(0.0, 20.0, 0.0), p(12.0, 20.0, 0.0));
        // the far section is the forward sweep's: as far from each probe
        for (probe, want) in probes.iter().zip(&from_forwards) {
            let d = off(&k, b, far, *probe);
            assert!(
                (d - want).abs() <= 1e-9,
                "{name}: {d} from {probe:?}, forwards {want}"
            );
        }
    }
}

/// The rail straight from `a` to `b` and straight on to `c`, drawn from `a`: two cubic spans,
/// the corner `b` at the middle of its range.
fn cornered([a, b, c]: [Point3; 3]) -> Curve {
    let third = |s: Point3, e: Point3, n: f64| s + (e - s) * (n / 3.0);
    Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &[
                a,
                third(a, b, 1.0),
                third(a, b, 2.0),
                b,
                third(b, c, 1.0),
                third(b, c, 2.0),
                c,
            ],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 3, 4],
            knots: &[0.0, 0.5, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .expect("cornered"),
    )
}

/// The distance from `q` to the nearest side face's surface of `b`.
fn off_faces(k: &Kernel, b: &Brep, faces: &[FaceId], q: Point3) -> f64 {
    faces
        .iter()
        .filter_map(|&f| {
            let s = b.face(f).expect("face").surface.as_ref()?;
            surface_closest_point(k, s, q)
                .ok()
                .map(|c| c.closest.distance)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_rail_with_a_corner_on_a_station_sweeps_the_same_drawn_either_way() {
    // #35708: at a corner a rail has two tangents. Each rail runs 10 along y, then rises 0.2
    // over the next 10; drawn towards the profile it is the same rail, so the same sweep.
    let mut k = Kernel::default();
    let profile = bump();
    let c1 = [p(0.0, 0.0, 0.0), p(0.0, 10.0, 0.0), p(0.0, 20.0, 0.2)];
    let c2 = [p(10.0, 0.0, 0.0), p(10.0, 10.0, 0.0), p(10.0, 20.0, 0.2)];
    let towards = |[a, b, c]: [Point3; 3]| cornered([c, b, a]);
    let tol = 1e-3;
    let o = opts(tol, RailFit::Scale);
    let forwards = sweep_two_rails(&mut k, &[&profile], [&cornered(c1), &cornered(c2)], &o)
        .expect("swept forwards");
    // points by the section on the corner
    let probes = [p(5.0, 10.0, 1.5), p(3.0, 9.5, 1.0), p(7.0, 10.5, 1.6)];
    let from_forwards =
        probes.map(|q| off_faces(&k, &forwards.skin.brep, &forwards.skin.side_faces, q));
    for (name, rails) in [
        ("the first", [towards(c1), cornered(c2)]),
        ("the second", [cornered(c1), towards(c2)]),
        ("both", [towards(c1), towards(c2)]),
    ] {
        let [ra, rb] = &rails;
        let made = sweep_two_rails(&mut k, &[&profile], [ra, rb], &o)
            .unwrap_or_else(|e| panic!("{name} drawn towards the profile: {e:?}"));
        for b in &made.bounds {
            assert!(*b <= tol, "{name}: {b}");
        }
        assert_eq!(made.wires, forwards.wires, "{name}");
        for (probe, want) in probes.iter().zip(&from_forwards) {
            let d = off_faces(&k, &made.skin.brep, &made.skin.side_faces, *probe);
            assert!(
                (d - want).abs() <= 1e-9,
                "{name}: {d} from {probe:?}, forwards {want}"
            );
        }
    }
}

#[test]
fn a_closed_profile_is_refused() {
    let mut k = Kernel::default();
    let square = [
        line(p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0)),
        line(p(10.0, 0.0, 0.0), p(10.0, 0.0, 10.0)),
        line(p(10.0, 0.0, 10.0), p(0.0, 0.0, 10.0)),
        line(p(0.0, 0.0, 10.0), p(0.0, 0.0, 0.0)),
    ];
    let refs: Vec<&Curve> = square.iter().collect();
    let r1 = line(p(0.0, 0.0, 0.0), p(0.0, 20.0, 0.0));
    let r2 = line(p(10.0, 0.0, 0.0), p(10.0, 20.0, 0.0));
    assert!(matches!(
        sweep_two_rails(&mut k, &refs, [&r1, &r2], &opts(1e-6, RailFit::Scale)),
        Err(SolidError::Unsupported { .. })
    ));
    // and a profile asked to close
    let profile = line(p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0));
    let mut closed = opts(1e-6, RailFit::Scale);
    closed.closed = true;
    assert!(matches!(
        sweep_two_rails(&mut k, &[&profile], [&r1, &r2], &closed),
        Err(SolidError::Unsupported { .. })
    ));
}
