//! Tests of neighbours carried on along the parameter lines they run along, on curved surfaces, as
//! one edge. The sheets and their `[s, h]` are those of the module `ends_tests`: every line of one
//! `h` is a circle about z, a parameter line but (away from an equator) no geodesic, and every line
//! of one `s` a ruling or a meridian, both.

use super::ends_tests::{area, assert_grown, circle, cone, every, sphere, torus, On, PI};
use super::*;

/// The sheet over `s` -7 to 7 and `h` 0 to 10.
fn square(on: &On) -> Vec<Curve> {
    vec![
        on.line([-7.0, 0.0], [7.0, 0.0]),
        on.line([7.0, 0.0], [7.0, 10.0]),
        on.line([7.0, 10.0], [-7.0, 10.0]),
        on.line([-7.0, 10.0], [-7.0, 0.0]),
    ]
}

/// How far `s` runs from the side `s` = 7 to the same side moved `d`, at `h`, and the width there
/// of a length 1 of `s`. The points `d` from a ruling of the cylinder are the ruling `d` on. On the
/// cone unrolled they are the straight line `d` beside it, at the angle asin(d / r) from it seen
/// from the apex, `r` = R - h away with R = 18 sqrt 5. On the sphere of radius 20 they are the
/// circle `d` from a meridian, whose longitude past it, `a`, has cos(h / 20) sin a = sin(d / 20).
/// `None` for the torus, whose meridians' parallels have no such form.
fn beside(on: &On, d: f64, h: f64) -> Option<(f64, f64)> {
    let r = 18.0 * 5f64.sqrt();
    match on.name {
        "cylinder" | "spline cylinder" => Some((d, 1.0)),
        "cone" => Some((r * det::asin(d / (r - h)), (r - h) / r)),
        "sphere" => {
            let c = det::cos(h / 20.0);
            Some((20.0 * det::asin(det::sin(d / 20.0) / c), c))
        }
        _ => None,
    }
}

/// The area between the side `s` = 7 and the same side moved `d`, from `h` = `lo` to 10:
/// the integral of the length between them, by Simpson's rule (its error far below 1e-9).
fn side_strip(on: &On, d: f64, lo: f64) -> Option<f64> {
    let n = 64;
    let step = (10.0 - lo) / f64::from(n);
    let mut sum = 0.0;
    for i in 0..=n {
        let (s, width) = beside(on, d, lo + step * f64::from(i))?;
        let weight = match i {
            0 => 1.0,
            i if i == n => 1.0,
            i if i % 2 == 1 => 4.0,
            _ => 2.0,
        };
        sum += weight * s * width;
    }
    Some(sum * step / 3.0)
}

fn grown_by(
    k: &mut Kernel,
    on: &On,
    (b, f): (&Brep, FaceId),
    at: [f64; 2],
    d: f64,
    how: Continuity,
) -> TrimExtension {
    let e = on.edge(k, b, at[0], at[1]);
    extend_trim_on_surface(k, b, f, e, d, how)
        .unwrap_or_else(|e| panic!("{} {at:?} {d} {how:?}: {e:?}", on.name))
}

/// Four edges, none of them new, and every corner on one of the circles `h` = `lo` and `hi`.
fn assert_square(on: &On, out: &TrimExtension, lo: f64, hi: f64) {
    let (b, name) = (&out.brep, on.name);
    assert_eq!((b.edge_list().len(), out.added.len()), (4, 0), "{name}");
    let (lo, hi) = ((on.at)(0.0, lo).z, (on.at)(0.0, hi).z);
    for v in b.vertex_list() {
        let z = b.vertex(v).expect("vertex").point.z;
        let off = (z - lo).abs().min((z - hi).abs());
        assert!(off < 2e-6, "{name}: a corner at z = {z}");
    }
}

/// A side that is a ruling or a meridian moved out 2, either one, on every surface: the circles
/// beside it run on along themselves, each still one edge, to the corners [`beside`] puts there,
/// and the sheet gains [`side_strip`]. Along their geodesics they would leave the circles.
#[test]
fn a_neighbour_on_a_parameter_line_runs_on_along_it() {
    let mut k = Kernel::default();
    for on in every(&k) {
        let (mut b, f) = on.face(&mut k, square(&on));
        for (way, how) in [
            (1.0, Continuity::Natural),
            (-1.0, Continuity::Tangent),
            (1.0, Continuity::Curvature),
        ] {
            let mut out = grown_by(&mut k, &on, (&b, f), [7.0 * way, 5.0], 2.0, how);
            assert_square(&on, &out, 0.0, 10.0);
            // the whole circle's arc is one edge, out past the old corner
            let rim = on.edge(&k, &out.brep, 6.0 * way, 0.0);
            assert_eq!(rim, on.edge(&k, &out.brep, 8.0 * way, 0.0), "{}", on.name);
            if let Some(gain) = side_strip(&on, 2.0, 0.0) {
                assert_grown(&k, on.name, (&mut b, f), &mut out, gain, [4, 0]);
                for h in [0.0, 10.0] {
                    let (s, _) = beside(&on, 2.0, h).expect("closed form");
                    on.assert_corners(&out.brep, &[[way * (7.0 + s), h]]);
                }
            }
        }
    }
}

/// Two neighbouring sides moved 2 one after the other, in both orders: the second pick moves all
/// of its side, the first extension's share too. The lower side is 14 of the strip a length wide,
/// and [`side_strip`] from `h` = -2 is the rest: in one order as it is, in the other where the
/// moved ruling runs on straight as the ruling's own parallel does (the cylinder and the cone).
#[test]
fn two_neighbouring_sides_extend_in_either_order() {
    let mut k = Kernel::default();
    let (low, side) = ([0.0, 0.0], [7.0, 5.0]);
    for on in every(&k) {
        let (mut b, f) = on.face(&mut k, square(&on));
        let ruled = on.name.contains("cylinder") || on.name == "cone";
        for picks in [[low, side], [side, low]] {
            let how = Continuity::Natural;
            let one = grown_by(&mut k, &on, (&b, f), picks[0], 2.0, how);
            let mut two = grown_by(&mut k, &on, (&one.brep, one.face), picks[1], 2.0, how);
            assert_square(&on, &two, -2.0, 10.0);
            let low_side = on.edge(&k, &two.brep, -6.0, -2.0);
            let name = on.name;
            assert_eq!(low_side, on.edge(&k, &two.brep, 8.0, -2.0), "{name}");
            let strip = side_strip(&on, 2.0, -2.0).filter(|_| ruled || picks[0] == low);
            if let Some(strip) = strip {
                let gain = 14.0 * (on.strip)(2.0) + strip;
                assert_grown(&k, name, (&mut b, f), &mut two, gain, [4, 0]);
            }
        }
    }
}

/// All four sides, each moved 1.5 after the last, on every surface: four edges after each, and
/// every one of them the whole side for the next pick. On the cylinder the sheet is 17 by 13.
#[test]
fn four_sides_extend_one_after_the_other() {
    let mut k = Kernel::default();
    for on in every(&k) {
        let (b, f) = on.face(&mut k, square(&on));
        let mut now = (b, f);
        for at in [[7.0, 5.0], [0.0, 10.0], [-7.0, 5.0], [0.0, 0.0]] {
            let out = grown_by(&mut k, &on, (&now.0, now.1), at, 1.5, Continuity::Natural);
            let counts = (out.brep.edge_list().len(), out.added.len());
            assert_eq!(counts, (4, 0), "{} {at:?}", on.name);
            now = (out.brep, out.face);
        }
        if on.name.contains("cylinder") {
            let a = area(&k, &mut now.0, now.1);
            assert!((a - 17.0 * 13.0).abs() < 1e-4, "{}: {a}", on.name);
        }
    }
}

/// A side cut slantwise runs along no parameter line: beside the picked one it is still carried on
/// along its geodesic, now as one edge. Drawn from (2, 10) to (7, 0) it runs on to about (8, -2)
/// (straight on in the surface, not in `[s, h]`: within 0.5).
#[test]
fn a_side_on_no_parameter_line_runs_on_as_one_edge() {
    let mut k = Kernel::default();
    for on in [cone(&k, 1.0), sphere(&k), torus(&k, false), torus(&k, true)] {
        // the right side leans out towards the picked one, 1 in 2
        let outline = vec![
            on.line([-7.0, 0.0], [7.0, 0.0]),
            on.line([7.0, 0.0], [2.0, 10.0]),
            on.line([2.0, 10.0], [-7.0, 10.0]),
            on.line([-7.0, 10.0], [-7.0, 0.0]),
        ];
        let (b, f) = on.face(&mut k, outline);
        let out = grown_by(&mut k, &on, (&b, f), [0.0, 0.0], 2.0, Continuity::Natural);
        let counts = (out.brep.edge_list().len(), out.added.len());
        assert_eq!(counts, (4, 0), "{}", on.name);
        // one edge from the top through the old corner on
        let side = on.edge(&k, &out.brep, 4.5, 5.0);
        assert_eq!(side, on.edge(&k, &out.brep, 7.0, 0.0), "{}", on.name);
        let curve = out.brep.edge(side).expect("edge").curve.as_ref();
        let curve = curve.expect("curve");
        let ivl = curve.natural_interval();
        let past = (on.at)(8.0, -2.0);
        let near = [ivl.min(), ivl.max()]
            .map(|t| (curve.evaluate_point(&k, t).expect("an end") - past).length());
        assert!(near[0].min(near[1]) < 0.5, "{}: {near:?}", on.name);
    }
}

/// A side along a parameter line is told from one that is only near it: the lower circle drawn
/// 1e-4 lower at its middle than at its ends (100 times the tolerance) is no parameter line, one
/// drawn 1e-7 lower is.
#[test]
fn a_parameter_line_is_met_within_the_tolerance() {
    let mut k = Kernel::default();
    let on = cone(&k, 1.0);
    let (b, _) = on.face(&mut k, square(&on));
    let edge = *b.edge_list().first().expect("an edge");
    let whole = on.surface.natural_uv_domain_with_nurb(&k).expect("a box");
    for (sag, along) in [(1e-7, true), (1e-4, false)] {
        let curve = on.curve(|t| [-7.0 + 14.0 * t, -sag * det::sin(PI * t)]);
        let u = Use {
            edge,
            interval: curve.natural_interval(),
            curve,
            same: true,
        };
        let c = ends::Corner {
            at: u.end(&k).expect("its end"),
            out: Vec3::ZERO,
            carried: Vec3::ZERO,
            neighbour: &u,
            before: true,
            met: false,
        };
        let held = lies_along(&k, &on.surface, &whole, &c, 1e-6).expect("read");
        assert_eq!(held.is_some(), along, "{sag}");
    }
}

/// Two curves the intersector takes for meeting, up to a thousandth apart: a line that passes
/// 5e-4 beyond an arc's end doesn't meet it, one that crosses it 5e-4 inside its end does, there.
#[test]
fn a_near_miss_is_no_meeting() {
    let k = Kernel::default();
    let arc = circle(20.0, 4.0, -7.0, 7.0);
    let ivl = arc.natural_interval();
    let end = arc.evaluate_point(&k, ivl.max()).expect("its end");
    let tangent = arc.evaluate(&k, ivl.max(), 1, true, true).expect("read");
    let way = tangent.get(1).expect("a tangent").unitize().expect("unit");
    for (off, meets) in [(5e-4, false), (-5e-4, true)] {
        let foot = end + way * off;
        let line = super::super::segment(foot + Vec3::Z * 2.0, foot - Vec3::Z * 2.0);
        let line = line.expect("a line").curve;
        let span = line.natural_interval();
        let near = (foot, ivl.max(), span.evaluate(0.5));
        let met = held(&k, &line, &arc, near, 1e-6).expect("read");
        assert_eq!(met.is_some(), meets, "{off}");
        if let Some((p, _, _)) = met {
            // the chord's 5e-4 along the tangent: the arc is (5e-4)^2 / 40 below it
            assert!((p - foot).length() < 1e-6, "{off}: {p:?}");
        }
    }
}
