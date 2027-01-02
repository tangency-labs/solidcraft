//! WR-669 (`fixes.fillet_exact_round_classes`), the SolidCraft fork's tangency-labs/smlib@0061c41
//! and 1b5f1e7: a constant round whose spine is a plane conic is the exact rational surface
//! of the ball's arcs, where upstream (and the flag before these commits) traces and fits it.
//!
//! - **Conic** (0061c41): a plate's top face z = 0 with an r3 peg tilted 30 degrees, its
//!   elliptic rim rounded r1. The ball's centre runs on the plane z = 1 cut through the r4
//!   cylinder about the peg's axis.
//! - **Conic pair** (1b5f1e7): an r3 pole up z and a 45 degree cone tilted 15 degrees, both
//!   tangent to the r3 ball at the origin (the cone touching it along a circle above the
//!   pole's). The concave conic where the cone leaves the pole is rounded r1; the offsets
//!   touch the r4 ball, so the spine is one of the two plane conics they meet in.
//!
//! Every sampled point of each round lies at the radius from the closed-form spine, its
//! area matches the canal surface's (integrated spectrally) to 1e-9, and the volume it
//! adds matches the divergence theorem over its closed-form boundary (the round's canal
//! surface, the face strips in closed form).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::boolean::api_brep::boolean_union;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector2d::Point2;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3, PI};
use solidcore::nurbs::b_spline_surface::SurfParamType;
use solidcore::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use solidcore::primitive::api_primitives::{create_box, create_cone, create_cylinder};
use solidcore::primitive::api_surface_ops::create_offset_surface;
use solidcore::surface::procedural_blend::convert::{exact_rebuild, exact_to_record};
use solidcore::surface::procedural_blend::exact::ExactClass;
use solidcore::surface::procedural_blend::record::SupportRecord;
use solidcore::surface::procedural_blend::BlendNet;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::face::p2 as face;
use solidcore::topology::{edge, EdgeId};
use solidcore::{Brep, Kernel};

const R: f64 = 3.0;
const FILLET: f64 = 1.0;
/// How far the volume the round adds may be from the divergence theorem's: the faces next
/// to the round are trimmed by its rails through fitted UV curves (the peg's face area is
/// 2e-5 off), which the volume integrates; the traced round's is 1e-3 off. The round's own
/// area is checked to 1e-9.
const VOLUME_TOL: f64 = 2e-4;

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    volume_to(k, b, 1e-12)
}

/// The volume to `accuracy` (the tilted cone's integration fails 1001 at 1e-12).
fn volume_to(k: &Kernel, b: &mut Brep, accuracy: f64) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, accuracy, &attrs).unwrap()
}

fn midpoint(k: &Kernel, b: &Brep, e: EdgeId) -> Point3 {
    let ivl = edge::interval(b, e).unwrap();
    let curve = edge::curve(b, e).unwrap().unwrap();
    curve
        .evaluate(k, 0.5 * (ivl.min() + ivl.max()), 0, true, false)
        .unwrap()[0]
}

fn edges_where(k: &Kernel, b: &Brep, keep: impl Fn(Point3) -> bool) -> Vec<EdgeId> {
    let edges: Vec<EdgeId> = b.edges().ids().collect();
    edges
        .into_iter()
        .filter(|&e| keep(midpoint(k, b, e)))
        .collect()
}

/// Turns `b` about the x axis by `tau`: z goes to (0, -sin tau, cos tau).
fn tilt(k: &mut Kernel, b: &mut Brep, tau: f64) {
    let pl = Axis2Placement::new(
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, det::cos(tau), det::sin(tau)),
    );
    solidcore::topology::brep::p5::transform(k, b, &pl, None, false).unwrap();
}

/// The round faces: those on B-spline surfaces, with whether each is rational.
/// The round faces' total area.
fn round_area(k: &Kernel, b: &mut Brep) -> f64 {
    let ids: Vec<_> = b
        .faces()
        .ids()
        .filter(|&f| {
            matches!(
                face::surface(b, f).unwrap().map(Surface::kind),
                Some(SurfaceKind::BSpline(_))
            )
        })
        .collect();
    ids.into_iter()
        .map(|f| solidcore::mass::integrator::properties::face_area(k, b, f, 1e-12).unwrap())
        .sum()
}

fn round_faces(b: &Brep) -> Vec<(Surface, bool)> {
    b.faces()
        .ids()
        .filter_map(|f| {
            let s = face::surface(b, f).unwrap()?;
            // a traced round is a procedural blend: its net is the traced fit
            if let Some(BlendNet::Approx(bs)) = s.procedural_blend().map(|d| d.net()) {
                Some((Surface::from(bs.clone()), bs.is_rational()))
            } else if let SurfaceKind::BSpline(bs) = s.kind() {
                Some((s.clone(), bs.is_rational()))
            } else {
                None
            }
        })
        .collect()
}

/// The ball along the spine: its centre and the unit directions to its contacts with the
/// first face (`a`) and the cylinder (`b`).
struct Ball {
    c: Point3,
    a: Vec3,
    b: Vec3,
}

/// The unit radial direction from the cylinder's axis at angle `theta`.
fn radial(e1: Vec3, e2: Vec3, theta: f64) -> Vec3 {
    e1 * det::cos(theta) + e2 * det::sin(theta)
}

/// The largest `| |X - spine| - r |` over a 21 x 21 grid of each round face's domain, the
/// distance to the spine minimised over its parameter (a 2048 grid, then golden section).
fn off_spine(k: &Kernel, rounds: &[(Surface, bool)], spine: &dyn Fn(f64) -> Point3) -> f64 {
    let n = 2048;
    let mut worst = 0.0f64;
    for (s, _) in rounds {
        let d = s.natural_uv_domain_with_nurb(k).unwrap();
        for i in 0..=20 {
            for j in 0..=20 {
                let u = d.min().x + (d.max().x - d.min().x) * f64::from(i) / 20.0;
                let v = d.min().y + (d.max().y - d.min().y) * f64::from(j) / 20.0;
                let x = s.evaluate_point(k, Point2::new(u, v)).unwrap();
                let dist = |t: f64| x.distance(spine(t));
                let h = 2.0 * PI / f64::from(n);
                let mut best = 0;
                for m in 1..n {
                    if dist(f64::from(m) * h) < dist(f64::from(best) * h) {
                        best = m;
                    }
                }
                let (mut lo, mut hi) = (f64::from(best) * h - h, f64::from(best) * h + h);
                let g = 0.5 * (5f64.sqrt() - 1.0);
                for _ in 0..80 {
                    let (m1, m2) = (hi - g * (hi - lo), lo + g * (hi - lo));
                    if dist(m1) < dist(m2) {
                        hi = m2;
                    } else {
                        lo = m1;
                    }
                }
                worst = worst.max((dist(0.5 * (lo + hi)) - FILLET).abs());
            }
        }
    }
    worst
}

/// `(1/3) int (X - o).n dA` over the round's canal surface, `n` toward the ball's centre:
/// trapezoid over the closed spine (spectral), composite Simpson over the ball's arc from
/// contact `a` to contact `b`, the spine derivative by a fourth-order difference.
fn round_flux(ball: &dyn Fn(f64) -> Ball, o: Point3) -> (f64, f64) {
    let (nt, np) = (720, 256);
    let point = |t: f64, p: f64| {
        let bl = ball(t);
        let om = det::acos(bl.a.dot(bl.b));
        let e = (bl.a * det::sin((1.0 - p) * om) + bl.b * det::sin(p * om)) * (1.0 / det::sin(om));
        let de =
            (bl.a * (-det::cos((1.0 - p) * om)) + bl.b * det::cos(p * om)) * (om / det::sin(om));
        (bl.c + e * FILLET, e, de * FILLET)
    };
    let h = 1e-3;
    let mut total = 0.0;
    let mut area = 0.0;
    for i in 0..nt {
        let t = 2.0 * PI * f64::from(i) / f64::from(nt);
        let mut inner = 0.0;
        let mut inner_area = 0.0;
        for j in 0..=np {
            let p = f64::from(j) / f64::from(np);
            let (x, e, xp) = point(t, p);
            let xt = (point(t - 2.0 * h, p).0 - point(t + 2.0 * h, p).0
                + (point(t + h, p).0 - point(t - h, p).0) * 8.0)
                * (1.0 / (12.0 * h));
            let da = xt.cross(xp).length();
            let wgt = if j == 0 || j == np {
                1.0
            } else if j % 2 == 1 {
                4.0
            } else {
                2.0
            };
            inner += wgt * (x - o).dot(-e) * da;
            inner_area += wgt * da;
        }
        total += inner / (3.0 * f64::from(np));
        area += inner_area / (3.0 * f64::from(np));
    }
    let dt = 2.0 * PI / f64::from(nt);
    (total * dt / 3.0, area * dt)
}

/// `(1/3) int (x - o).n dA` over the cylinder of radius `R` (axis through the origin,
/// radial frame `e1`, `e2`) between the edge and the rail, `n` into the cylinder: the rail
/// at the spine's height `ws` along the axis, the edge at `we`; trapezoid over the loop.
fn cylinder_flux(
    rr: f64,
    e1: Vec3,
    e2: Vec3,
    o: Point3,
    ws: &dyn Fn(f64) -> f64,
    we: &dyn Fn(f64) -> f64,
) -> f64 {
    let nt = 720;
    let mut total = 0.0;
    for i in 0..nt {
        let t = 2.0 * PI * f64::from(i) / f64::from(nt);
        let u = radial(e1, e2, t);
        total += -(rr - o.dot(u)) * rr * (ws(t) - we(t));
    }
    total * (2.0 * PI / f64::from(nt)) / 3.0
}

/// The plate (top face z = 0) and the r3 peg through the origin tilted 30 degrees from z,
/// from 10 below the plate's face to 15 above it along its axis, the rim rounded r1.
fn plate_and_peg(exact: bool) -> (Kernel, Brep, f64, Vec<(Surface, bool)>) {
    let mut k = Kernel::default();
    k.fixes.fillet_exact_round_classes = exact;
    let plate = create_box(&mut k, Point3::new(-20.0, -20.0, -20.0), 40.0, 40.0, 20.0).unwrap();
    let mut peg = create_cylinder(&mut k, Point3::new(0.0, 0.0, -10.0), R, 25.0).unwrap();
    tilt(&mut k, &mut peg, 30f64.to_radians());
    let mut b = boolean_union(&mut k, plate, peg).unwrap();
    let before = volume(&k, &mut b);
    let rim = edges_where(&k, &b, |m| {
        m.z.abs() < 1e-6 && m.x.abs() < 10.0 && m.y.abs() < 10.0
    });
    assert_eq!(rim.len(), 2, "the rim's two halves");
    fillet_edges(&mut k, &mut b, &rim, FILLET, 1, 1, 1.0).unwrap();
    let rounds = round_faces(&b);
    (k, b, before, rounds)
}

/// The peg's axis frame tilted by `tau`, its spine (the plane z = r through the r4 cylinder
/// about the axis) and the volume the round adds by the divergence theorem about the
/// origin: the plate's strip lies in z = 0 and contributes nothing, the cylinder's
/// `-(R / 3) R 2 pi r / cos(tau)`.
fn plate_and_peg_round(tau: f64) -> (impl Fn(f64) -> Point3, f64, f64) {
    peg_round(R, tau)
}

/// [`plate_and_peg_round`] for a peg of radius `rr`.
fn peg_round(rr: f64, tau: f64) -> (impl Fn(f64) -> Point3, f64, f64) {
    let (e1, e2, a) = (
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, det::cos(tau), det::sin(tau)),
        Vec3::new(0.0, -det::sin(tau), det::cos(tau)),
    );
    // on the cylinder of radius rho about the peg's axis at angle t, the height along the
    // axis where the plane z = h is
    let w = move |rho: f64, h: f64, t: f64| (h - rho * radial(e1, e2, t).z) / a.z;
    let spine = move |t: f64| radial(e1, e2, t) * (rr + FILLET) + a * w(rr + FILLET, FILLET, t);
    let ball = |t: f64| Ball {
        c: spine(t),
        a: Vec3::new(0.0, 0.0, -1.0),
        b: -radial(e1, e2, t),
    };
    let o = Point3::new(0.0, 0.0, 0.0);
    let strip = cylinder_flux(rr, e1, e2, o, &|t| w(rr + FILLET, FILLET, t), &|t| {
        w(rr, 0.0, t)
    });
    assert!((strip + rr * rr * 2.0 * PI * FILLET / (3.0 * det::cos(tau))).abs() < 1e-12);
    let (flux, area) = round_flux(&ball, o);
    (spine, flux + strip, area)
}

#[test]
fn the_quadrature_is_pappus_for_an_upright_peg() {
    // the cusp r^2 (1 - pi/4) with its centroid r (10 - 3 pi) / (12 - 3 pi) out from the peg
    let (_, added, _) = plate_and_peg_round(0.0);
    let xbar = FILLET * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let pappus = 2.0 * PI * (R + xbar) * FILLET * FILLET * (1.0 - PI / 4.0);
    assert!(
        (added - pappus).abs() < 1e-10 * pappus,
        "{added} != {pappus}"
    );
}

#[test]
fn an_oblique_plane_and_cylinder_round_is_the_exact_rational_ball_sweep() {
    // the plate and the peg's part above it (cut through its axis point: 15 of its length)
    let union = 40.0 * 40.0 * 20.0 + PI * R * R * 15.0;
    let (spine, added, area) = plate_and_peg_round(30f64.to_radians());

    let (k, mut b, before, rounds) = plate_and_peg(true);
    assert!((before - union).abs() < 1e-9 * union, "{before} != {union}");
    assert_eq!(rounds.len(), 2);
    assert!(
        rounds.iter().all(|(_, rational)| *rational),
        "the rounds are rational"
    );
    let off = off_spine(&k, &rounds, &spine);
    assert!(off < 1e-12, "the round is off the ball by {off:e}");
    let got = round_area(&k, &mut b);
    assert!(
        (got - area).abs() < 1e-9 * area,
        "round area {got} != {area}"
    );
    let after = volume(&k, &mut b);
    assert!(
        (after - before - added).abs() < VOLUME_TOL,
        "{before} + {added} != {after} (off {:e})",
        after - before - added
    );
}

/// Without the fix the round is traced: a procedural blend whose net is a skin through its
/// stations' sections (the ball's exact circles, so rational too), off the ball between them
/// where the exact sweep is on it to 1e-12.
#[test]
fn upstream_traces_the_oblique_plane_and_cylinder_round() {
    let (spine, _, _) = plate_and_peg_round(30f64.to_radians());
    let (k, _, _, rounds) = plate_and_peg(false);
    assert_eq!(rounds.len(), 2);
    let off = off_spine(&k, &rounds, &spine);
    eprintln!("the traced fit is off the ball by {off:e}");
    assert!(off > 1e-9, "the traced fit is off the ball by only {off:e}");
}

/// The r3 pole up z from -12 to 8 and the 45 degree cone tilted 15 degrees, its apex
/// 3 / sin 45 from the origin, from 1 below the apex to 20 below it; the concave conic
/// where the cone leaves the pole rounded r1.
fn pole_and_cone(exact: bool) -> (Kernel, Brep, f64, Vec<(Surface, bool)>) {
    pole_and_cone_off(exact, 0.0)
}

/// [`pole_and_cone`] with the pole `off` wider than the ball the cone touches.
fn pole_and_cone_off(exact: bool, off: f64) -> (Kernel, Brep, f64, Vec<(Surface, bool)>) {
    let mut k = Kernel::default();
    k.fixes.fillet_exact_round_classes = exact;
    let alpha = 45f64.to_radians();
    let d = R / det::sin(alpha);
    let pole = create_cylinder(&mut k, Point3::new(0.0, 0.0, -12.0), R + off, 20.0).unwrap();
    let mut skirt = create_cone(
        &mut k,
        Point3::new(0.0, 0.0, d - 20.0),
        20.0 * det::tan(alpha),
        det::tan(alpha),
        19.0,
    )
    .unwrap();
    tilt(&mut k, &mut skirt, 15f64.to_radians());
    let mut b = boolean_union(&mut k, pole, skirt).unwrap();
    let before = volume_to(&k, &mut b, 1e-10);
    // the conic's two edges (the pole's seam above it excluded); their curves are fitted
    let rim = edges_where(&k, &b, |m| {
        ((m.x * m.x + m.y * m.y).sqrt() - R).abs() < 1e-3 && m.z > -10.0 && m.z < 4.0
    });
    assert_eq!(rim.len(), 2, "the conic's two halves");
    fillet_edges(&mut k, &mut b, &rim, FILLET, 1, 1, 1.0)
        .unwrap_or_else(|e| panic!("{off:e}: {e:?}"));
    let rounds = round_faces(&b);
    (k, b, before, rounds)
}

/// The pole and the tilted cone's round: its spine (the conic where the offsets of the
/// cylinder of radius R about z and of the cone tangent to the same ball meet) and the volume
/// it adds and its area by the divergence theorem about the cone's apex.
fn pole_and_cone_round() -> (impl Fn(f64) -> Point3, f64, f64) {
    let (alpha, tau) = (45f64.to_radians(), 15f64.to_radians());
    let (e1, e2, a) = (
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    // toward the cone's apex from the ball's centre
    let uc = Vec3::new(0.0, -det::sin(tau), det::cos(tau));
    let apex = uc * (R / det::sin(alpha));
    // A cylinder of radius rho about z and the cone tangent to the same ball of radius rho
    // about the origin meet where (x.a) cos(alpha) = +-(x.uc - rho sin(alpha)); the cone
    // leaves the pole on x.(a cos(alpha) + uc) = rho sin(alpha): on the cylinder at angle
    // t, the height
    let w = move |rho: f64, t: f64| {
        rho * (det::sin(alpha) - radial(e1, e2, t).dot(uc)) / (det::cos(alpha) + det::cos(tau))
    };
    let rho = R + FILLET;
    let spine = move |t: f64| radial(e1, e2, t) * rho + a * w(rho, t);
    let ball = |t: f64| {
        let c = spine(t);
        let across = (c - uc * c.dot(uc)).unitize().unwrap();
        Ball {
            c,
            a: -(across * det::cos(alpha) + uc * det::sin(alpha)),
            b: -radial(e1, e2, t),
        }
    };
    // about the apex the cone's strip contributes nothing
    let (flux, area) = round_flux(&ball, apex);
    let added = flux + cylinder_flux(R, e1, e2, apex, &|t| w(rho, t), &|t| w(R, t));

    (spine, added, area)
}

#[test]
fn two_quadrics_touching_one_ball_round_exactly_on_their_conic() {
    let (spine, added, area) = pole_and_cone_round();
    let (k, mut b, before, rounds) = pole_and_cone(true);
    assert_eq!(rounds.len(), 2);
    assert!(
        rounds.iter().all(|(_, rational)| *rational),
        "the rounds are rational"
    );
    let off = off_spine(&k, &rounds, &spine);
    assert!(off < 1e-12, "the round is off the ball by {off:e}");
    let got = round_area(&k, &mut b);
    assert!(
        (got - area).abs() < 1e-9 * area,
        "round area {got} != {area}"
    );
    let after = volume_to(&k, &mut b, 1e-10);
    assert!(
        (after - before - added).abs() < VOLUME_TOL,
        "{before} + {added} != {after} (off {:e})",
        after - before - added
    );
}

/// tangency-labs/solidcraft#44203: two supports that touch a common ball only within the
/// body's tolerance, as cones read back from a revolved surface do, are a conic pair whose
/// spine is one offset's own conic: that far from the other offset, not on it to rounding.
/// The round was refused for that ("the spine is off the faces' offsets"). It builds, within
/// the mismatch of the pair's round, and is its definition. The pole is 1e-13 to 1e-9 wider
/// than the ball; all are far below the tolerance the class is read within.
#[test]
fn quadrics_touching_one_ball_within_the_tolerance_round_on_their_conic() {
    let (spine, _, _) = pole_and_cone_round();
    for hair in [1e-13, -1e-12, 1e-11, 1e-9, -1e-9] {
        let (k, b, _, rounds) = pole_and_cone_off(true, hair);
        assert_eq!(rounds.len(), 2, "{hair:e}");
        let off = off_spine(&k, &rounds, &spine);
        assert!(
            off < 10.0 * hair.abs() + 1e-12,
            "{hair:e}: the round is off the ball by {off:e}"
        );
        let checked = exact_round_checks(&k, &b);
        assert_eq!(checked.len(), 2, "{hair:e}");
        assert!(
            checked.iter().all(|(c, _)| *c == ExactClass::ConicPair),
            "{hair:e}: {checked:?}"
        );
    }
}

/// Without the fix the round is traced, its net off the ball between its stations (as for
/// the peg).
#[test]
fn upstream_traces_the_round_between_two_quadrics_touching_one_ball() {
    let (spine, _, _) = pole_and_cone_round();
    let (k, _, _, rounds) = pole_and_cone(false);
    assert_eq!(rounds.len(), 2);
    let off = off_spine(&k, &rounds, &spine);
    eprintln!("the traced fit is off the ball by {off:e}");
    assert!(off > 1e-9, "the traced fit is off the ball by only {off:e}");
}

// ---- #2485: an exact round is a blend by its definition, its net the exact surface ----

/// The exact rounds of `b`: each one re-certified at a bound of 0, its class, the bits of
/// its points over a 9 x 9 grid, and its record through JSON and back (re-certified, the
/// same record again, evaluating as the round).
fn exact_round_checks(k: &Kernel, b: &Brep) -> Vec<(ExactClass, Vec<[u64; 3]>)> {
    let mut out = Vec::new();
    for f in b.faces().ids() {
        let Some(s) = face::surface(b, f).unwrap() else {
            continue;
        };
        let Some(blend) = s.procedural_blend() else {
            continue;
        };
        let Some(round) = blend.exact() else {
            continue;
        };
        assert!(matches!(blend.net(), BlendNet::Exact(_)));
        assert_eq!(blend.bound(), 0.0);
        assert_eq!(blend.recertify(k).unwrap(), 0.0);
        let rec = exact_to_record(k, s).unwrap();
        let json = serde_json::to_string(&rec).unwrap();
        let back = exact_rebuild(k, &serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(exact_to_record(k, &back).unwrap(), rec);
        let bits = surface_bits(k, s);
        assert_eq!(
            bits,
            surface_bits(k, &back),
            "the rebuilt net evaluates as the round"
        );
        out.push((round.class(), bits));
    }
    out
}

/// The points of `s` over a 9 x 9 grid of its natural domain, as bits.
fn surface_bits(k: &Kernel, s: &Surface) -> Vec<[u64; 3]> {
    let d = s.natural_uv_domain_with_nurb(k).unwrap();
    let mut pts = Vec::new();
    for i in 0..=8 {
        for j in 0..=8 {
            let u = d.min().x + (d.max().x - d.min().x) * f64::from(i) / 8.0;
            let v = d.min().y + (d.max().y - d.min().y) * f64::from(j) / 8.0;
            let p = s.evaluate_point(k, Point2::new(u, v)).unwrap();
            pts.push([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
        }
    }
    pts
}

#[test]
fn the_conic_rounds_are_their_definitions() {
    let (spine, added, _) = plate_and_peg_round(30f64.to_radians());
    let (k, mut b, before, rounds) = plate_and_peg(true);
    let checked = exact_round_checks(&k, &b);
    assert_eq!(checked.len(), 2);
    assert!(
        checked.iter().all(|(c, _)| *c == ExactClass::Conic),
        "{checked:?}"
    );
    assert!(off_spine(&k, &rounds, &spine) < 1e-12);
    let after = volume(&k, &mut b);
    assert!((after - before - added).abs() < VOLUME_TOL);
    // the round reversed, swapped and reparametrised is still its definition, through its
    // record too; a moved support is refused
    for f in b.faces().ids() {
        let s = face::surface(&b, f).unwrap().unwrap();
        if s.procedural_blend().and_then(|p| p.exact()).is_none() {
            continue;
        }
        let mut e = s.copy(&k).unwrap();
        e.reverse(&k, SurfParamType::U).unwrap();
        e.swap_uv(&k).unwrap();
        e.reparameterize(&k, &Extent2d::from_bounds(-1.0, 2.0, 3.0, 7.0))
            .unwrap();
        e.reverse(&k, SurfParamType::V).unwrap();
        assert_eq!(e.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
        let rec = exact_to_record(&k, &e).unwrap();
        exact_rebuild(&k, &rec).unwrap();
        let mut off = rec.clone();
        if let SupportRecord::Nurbs { form, .. } = &mut off.supports[0] {
            for p in &mut form.points {
                for x in p.iter_mut() {
                    *x += 1e-3;
                }
            }
        }
        assert!(exact_rebuild(&k, &off).is_err());
    }
}

#[test]
fn the_conic_pair_rounds_are_their_definitions() {
    let (k, b, _, _) = pole_and_cone(true);
    let checked = exact_round_checks(&k, &b);
    assert_eq!(checked.len(), 2);
    assert!(
        checked.iter().all(|(c, _)| *c == ExactClass::ConicPair),
        "{checked:?}"
    );
}

/// The breakpoints of a knot vector.
fn breakpoints(knots: &[f64]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for &x in knots {
        if out.last().is_none_or(|l| *l < x) {
            out.push(x);
        }
    }
    out
}

/// The breakpoints of a B-spline surface in u and in v.
fn spans(s: &Surface) -> [Vec<f64>; 2] {
    let SurfaceKind::BSpline(bs) = s.kind() else {
        panic!("a {:?} is no B-spline", s.kind());
    };
    let nurb = bs.gw_nurb().unwrap();
    [breakpoints(nurb.u_knots()), breakpoints(nurb.v_knots())]
}

/// `round`, an exact round of radius `FILLET`, offset by `d` is the round of the moved radius
/// by its definition: a rational B-spline over the round's own spans, where an offset
/// surface's net is fitted with as many spans as its tolerance asks for; of the round's
/// class, its radius `FILLET + d` or `FILLET - d` (the round's normal points away from the
/// ball's centre or at it; to 1e-12, the rounding the round's own radius is recorded with),
/// re-certified at a bound of 0, and the same through its record;
/// and at every parameter the round's point moved `d` along the round's unit normal
/// `S_u x S_v`, to the rounding of evaluating both at the part's size (coordinates up to 25:
/// 1e-12 is 180 ulps of them). Returns the moved radius.
fn assert_offsets_as_its_round(k: &Kernel, round: &Surface, class: ExactClass, d: f64) -> f64 {
    let off = create_offset_surface(k, round, d).unwrap();
    assert!(
        matches!(off.kind(), SurfaceKind::BSpline(bs) if bs.is_rational()),
        "d {d}: the offset is a {:?}",
        off.kind()
    );
    assert_eq!(spans(&off), spans(round), "d {d}: the round's own spans");
    let blend = off.procedural_blend().unwrap();
    assert!(matches!(blend.net(), BlendNet::Exact(_)));
    assert_eq!(blend.bound(), 0.0);
    assert_eq!(blend.recertify(k).unwrap(), 0.0, "d {d}");
    let exact = blend.exact().unwrap();
    assert_eq!(exact.class(), class, "d {d}");
    let moved = exact.radius();
    assert!(
        ((moved - FILLET).abs() - d.abs()).abs() <= 1e-12,
        "d {d}: the moved radius {moved}"
    );
    let rec = exact_to_record(k, &off).unwrap();
    let json = serde_json::to_string(&rec).unwrap();
    let back = exact_rebuild(k, &serde_json::from_str(&json).unwrap()).unwrap();
    assert_eq!(exact_to_record(k, &back).unwrap(), rec, "d {d}");
    assert_eq!(surface_bits(k, &off), surface_bits(k, &back), "d {d}");
    let worst = off_the_moved_points(k, round, &off, d);
    assert!(
        worst < 1e-12,
        "d {d}: the offset is {worst:e} off the round's points moved along its normal"
    );
    moved
}

/// The farthest `off` is, over a 21 x 21 grid of the parameters of `round`, from the round's
/// point moved `d` along the round's unit normal `S_u x S_v`.
fn off_the_moved_points(k: &Kernel, round: &Surface, off: &Surface, d: f64) -> f64 {
    let dom = round.natural_uv_domain_with_nurb(k).unwrap();
    let mut worst = 0.0_f64;
    for i in 0..=20 {
        for j in 0..=20 {
            let uv = dom.evaluate(f64::from(i) / 20.0, f64::from(j) / 20.0);
            let e = round
                .evaluate(k, uv, 1, 1, EvaluateFlags::default())
                .unwrap();
            let n = e[1][0].cross(e[0][1]).unitize().unwrap();
            let want = e[0][0] + n * d;
            worst = worst.max(off.evaluate_point(k, uv).unwrap().distance(want));
        }
    }
    worst
}

/// The least distance from `x` to the closed curve `spine` over `[0, 2 pi]` (a 2048 grid,
/// then golden section), as [`off_spine`] measures it.
fn spine_distance(spine: &dyn Fn(f64) -> Point3, x: Point3) -> f64 {
    let n = 2048;
    let dist = |t: f64| x.distance(spine(t));
    let h = 2.0 * PI / f64::from(n);
    let mut best = 0;
    for m in 1..n {
        if dist(f64::from(m) * h) < dist(f64::from(best) * h) {
            best = m;
        }
    }
    let (mut lo, mut hi) = (f64::from(best) * h - h, f64::from(best) * h + h);
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..80 {
        let (m1, m2) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if dist(m1) < dist(m2) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    dist(0.5 * (lo + hi))
}

/// tangency-labs/solidcraft#25065: the offset of a round on a conic spine is the round of the
/// moved radius about the same centre line, a net of the round's own spans. It was the
/// offset surface of the round's net, with no NURBS form, which a shell then fitted with a
/// net of hundreds of spans. The peg's r1 rim rounds (a plane and a cylinder at a slant)
/// offset by 0.25 either way, by half the radius inward and by twice the radius outward
/// (the ball's centre is on the side the smaller radius names): each offset is its round
/// ([`assert_offsets_as_its_round`]), and every point of it lies at the moved radius from
/// the closed-form spine, the ellipse the round's own centre runs on. Offset outward by the
/// peg's radius and half again, the peg's cylinder is gone: the offset stays the offset
/// surface of the net, without a definition, and is not refused.
#[test]
fn the_offset_of_a_conic_round_is_the_round_of_the_moved_radius() {
    let (spine, _, _) = plate_and_peg_round(30f64.to_radians());
    let (k, b, _, _) = plate_and_peg(true);
    let mut seen = 0;
    for f in b.faces().ids() {
        let s = face::surface(&b, f).unwrap().unwrap();
        if s.procedural_blend().and_then(|p| p.exact()).is_none() {
            continue;
        }
        seen += 1;
        // which way the round's normal runs: the offset by +0.25 has the radius 1.25 or 0.75
        let tau = assert_offsets_as_its_round(&k, s, ExactClass::Conic, 0.25) - FILLET;
        let tau = tau.signum();
        for d in [-0.25, -0.5 * tau, 2.0 * tau] {
            let moved = assert_offsets_as_its_round(&k, s, ExactClass::Conic, d);
            assert!(
                (moved - (FILLET + tau * d)).abs() <= 1e-12,
                "d {d}: the moved radius {moved}"
            );
            let off = create_offset_surface(&k, s, d).unwrap();
            let dom = off.natural_uv_domain_with_nurb(&k).unwrap();
            for i in 0..=6 {
                for j in 0..=6 {
                    let uv = dom.evaluate(f64::from(i) / 6.0, f64::from(j) / 6.0);
                    let x = off.evaluate_point(&k, uv).unwrap();
                    let from_spine = spine_distance(&spine, x);
                    assert!(
                        (from_spine - moved).abs() < 1e-12,
                        "d {d}: {from_spine} from the spine, not {moved}"
                    );
                }
            }
        }
        // grown by more than the peg's radius, the round's ball touches the peg's cylinder
        // shrunk by as much, onto its axis and past it: no round of the moved radius is
        // defined there, and the offset is the offset surface of the round's net, with no
        // definition, the round's points moved along its normal all the same
        let d = (R + 0.5) * tau;
        let off = create_offset_surface(&k, s, d).unwrap();
        assert!(matches!(off.kind(), SurfaceKind::OffsetSurface(_)));
        assert!(off.procedural_blend().and_then(|p| p.exact()).is_none());
        let worst = off_the_moved_points(&k, s, &off, d);
        assert!(worst < 1e-12, "past the peg: {worst:e}");
    }
    assert_eq!(seen, 2, "the rim's two rounds");
}

/// tangency-labs/solidcraft#19077: offset inward by its radius or more, a conic round
/// collapses onto its spine (no surface), and `offset_collapses`, asked before the offset is
/// made, says so. The round's kind is its B-spline net, whose offset alone never collapses: a
/// shell as thick as the rounds' radius found the collapse only when it built the offset, and
/// was refused as the kernel's fault. Offsets that keep a radius still do not collapse.
#[test]
fn offset_collapses_knows_a_conic_round_offset_past_its_radius() {
    let (k, b, _, _) = plate_and_peg(true);
    let tol = 1e-4;
    let mut seen = 0;
    for f in b.faces().ids() {
        let s = face::surface(&b, f).unwrap().unwrap();
        if s.procedural_blend().and_then(|p| p.exact()).is_none() {
            continue;
        }
        seen += 1;
        // which way the round's normal runs: the offset by +0.25 has the radius 1.25 or 0.75
        let tau = (assert_offsets_as_its_round(&k, s, ExactClass::Conic, 0.25) - FILLET).signum();
        for (d, collapses) in [
            (-tau * FILLET, true),
            (-2.0 * tau * FILLET, true),
            (-0.5 * tau, false),
            (0.5 * tau, false),
        ] {
            let made = s.create_offset_surface(&k, d, tol).unwrap();
            assert_eq!(made.is_none(), collapses, "d {d}: the offset made");
            assert_eq!(
                s.offset_collapses(&k, d, tol).unwrap(),
                collapses,
                "d {d}: offset_collapses"
            );
        }
    }
    assert_eq!(seen, 2, "the rim's two rounds");
}

/// tangency-labs/solidcraft#25065: the same for the conic-pair class, the round where the
/// tilted cone leaves the pole: its offset by 0.25 either way is its round of the moved
/// radius ([`assert_offsets_as_its_round`]).
#[test]
fn the_offset_of_a_conic_pair_round_is_the_round_of_the_moved_radius() {
    let (k, b, _, _) = pole_and_cone(true);
    let mut seen = 0;
    for f in b.faces().ids() {
        let s = face::surface(&b, f).unwrap().unwrap();
        if s.procedural_blend().and_then(|p| p.exact()).is_none() {
            continue;
        }
        seen += 1;
        let out = assert_offsets_as_its_round(&k, s, ExactClass::ConicPair, 0.25);
        let back = assert_offsets_as_its_round(&k, s, ExactClass::ConicPair, -0.25);
        assert!(
            (out + back - 2.0 * FILLET).abs() <= 1e-12,
            "one radius grows, the other shrinks: {out} and {back}"
        );
    }
    assert_eq!(seen, 2, "the conic's two rounds");
}

/// tangency-labs/solidcraft#14000, #15037: a boss r5 standing 10 out of a 40 x 40 x 10 block
/// (sunk 5 into it), its axis turned a few degrees off square, its root rounded r1. The
/// supports are a plane and a cylinder not square to it: a conic round on an ellipse
/// spine that is proved on both offsets once the plane's section is computed without
/// cancellation. At every tilt the round keeps its exact definition (bound 0, re-certified,
/// through its record) and adds the divergence theorem's volume.
#[test]
fn a_round_on_a_boss_tilted_a_few_degrees_is_its_definition() {
    let boss = 5.0;
    for deg in [0.25_f64, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0] {
        let tau = deg.to_radians();
        let mut k = Kernel::default();
        k.fixes.fillet_exact_round_classes = true;
        let block = create_box(&mut k, Point3::new(-20.0, -20.0, -10.0), 40.0, 40.0, 10.0).unwrap();
        let mut peg = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), boss, 15.0).unwrap();
        tilt(&mut k, &mut peg, tau);
        let mut b = boolean_union(&mut k, block, peg).unwrap();
        let before = volume(&k, &mut b);
        let root = edges_where(&k, &b, |m| {
            m.z.abs() < 1e-6 && m.x.abs() < 10.0 && m.y.abs() < 10.0
        });
        assert!(!root.is_empty(), "{deg} degrees: the root");
        fillet_edges(&mut k, &mut b, &root, FILLET, 1, 1, 1.0)
            .unwrap_or_else(|e| panic!("{deg} degrees: {e:?}"));
        let checked = exact_round_checks(&k, &b);
        assert_eq!(checked.len(), root.len(), "{deg} degrees: {checked:?}");
        assert!(
            checked.iter().all(|(c, _)| *c == ExactClass::Conic),
            "{deg} degrees: {checked:?}"
        );
        let (_, added, _) = peg_round(boss, tau);
        let after = volume(&k, &mut b);
        assert!(
            (after - before - added).abs() < 1e-3,
            "{deg} degrees: {before} + {added} != {after}"
        );
    }
}
