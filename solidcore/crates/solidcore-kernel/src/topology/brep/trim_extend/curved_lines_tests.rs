//! Tests of neighbours carried on along the parameter lines they run along, on curved surfaces, as
//! one edge. The sheets and their `[s, h]` are those of the module `ends_tests`: every line of one
//! `h` is a circle about z, a parameter line but (away from an equator) no geodesic, and every line
//! of one `s` a ruling or a meridian, both.

use super::ends_tests::{
    area, assert_grown, circle, cone, cylinder_part, every, sphere, stepped, torus, On, PI,
};
use super::*;
use crate::geom::axis2_placement::Axis2Placement;
use crate::surface::cone::Cone;
use crate::surface::torus::{Torus, TorusOptions};
use crate::topology::brep::sheet::sheet_on;
use crate::topology::brep::side_extend::on_edge;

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
        let z = b.vertex(*v).expect("vertex").point.z;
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
        let line = segment(foot + Vec3::Z * 2.0, foot - Vec3::Z * 2.0);
        let line = line.expect("a line").curve;
        let span = line.natural_interval();
        let near = (foot, ivl.max(), span.evaluate(0.5));
        let met = ends::held(&k, &line, &arc, near, 1e-6).expect("read");
        assert_eq!(met.is_some(), meets, "{off}");
        if let Some((p, _, _)) = met {
            // the chord's 5e-4 along the tangent: the arc is (5e-4)^2 / 40 below it
            assert!((p - foot).length() < 1e-6, "{off}: {p:?}");
        }
    }
}

/// A moved edge has no continuation for a parameter line to meet only where its geodesic runs off the
/// surface: any other failure is passed on, also where the line passes just beside the moved edge.
/// None stands for a geodesic's, but for one that passes just beside it, which has its corner there.
#[test]
fn only_a_surface_that_ends_is_no_continuation() {
    let stopped = || SolidError::NotConverged {
        operation: OP,
        iterations: 7,
    };
    let ends = || too_long(ExtendRefusal::LeavesSurface);
    for beside in [false, true] {
        assert!(matches!(continuation(Err(ends()), true, beside), Ok(None)));
    }
    for (found, line) in [
        (stopped(), true),
        (too_long(ExtendRefusal::Folds), true),
        (unsupported("another"), true),
        (ends(), false),
        (stopped(), false),
    ] {
        let passed = |beside| continuation(Err(found.clone()), line, beside).map(|on| on.is_some());
        assert_eq!(passed(false), Err(found.clone()));
        let at_the_near_miss = if line { Err(found.clone()) } else { Ok(false) };
        assert_eq!(passed(true), at_the_near_miss);
    }
    let on = bent_patch();
    let line = on.line([0.0, 0.0], [1.0, 0.0]);
    assert!(matches!(continuation(Ok(line), true, false), Ok(Some(_))));
}

/// The step's edge moved down 2 at an inside corner ends on the wall, cut back to there. A wall that
/// keeps its corner, another face's too, is not cut: refused.
#[test]
fn a_wall_that_keeps_its_corner_is_not_cut_back() {
    let mut k = Kernel::default();
    for on in [cone(&k, 1.0), sphere(&k)] {
        let (b, f) = on.face(&mut k, stepped(&on, 0.0, 0.0, 3.0));
        let (edge, wall) = (on.edge(&k, &b, 5.0, 0.0), on.edge(&k, &b, 0.0, -1.0));
        for kept in [&[][..], &[wall]] {
            let beside = Neighbours {
                kept,
                ..Neighbours::default()
            };
            let how = Continuity::Natural;
            let out = extend_trim_keeping_on_surface(&mut k, &b, f, edge, 2.0, how, beside);
            match out {
                Ok(out) => {
                    assert!(kept.is_empty(), "{}: a wall cut back", on.name);
                    on.assert_corners(&out.brep, &[[0.0, -2.0]]);
                }
                Err(SolidError::Unsupported { reason, .. }) => {
                    assert!(!kept.is_empty(), "{}: {reason}", on.name);
                    assert!(reason.contains("another face"), "{}: {reason}", on.name);
                }
                Err(e) => panic!("{}: {e:?}", on.name),
            }
        }
    }
}

/// The side `s` = 7 of the cone's square moved out 2 beside the circle `h` = 0, whose corner a
/// face of another body has too: that circle stays the edge it was, and its geodesic, straight on
/// the cone unrolled and square to the side, is an edge of its own to the moved side's end,
/// sqrt(r^2 + 2^2) from the apex with `r` = 18 sqrt 5. The circle `h` = 10 still runs on as one.
#[test]
fn a_neighbour_whose_corner_is_shared_keeps_it() {
    let mut k = Kernel::default();
    let on = cone(&k, 1.0);
    let (b, f) = on.face(&mut k, square(&on));
    let (side, rim) = (on.edge(&k, &b, 7.0, 5.0), on.edge(&k, &b, 0.0, 0.0));
    let beside = Neighbours {
        kept: &[rim],
        ..Neighbours::default()
    };
    let how = Continuity::Natural;
    let out = extend_trim_keeping_on_surface(&mut k, &b, f, side, 2.0, how, beside);
    let out = out.unwrap_or_else(|e| panic!("{e:?}"));
    let counts = (out.brep.edge_list().len(), out.added.len());
    assert_eq!(counts, (5, 1));
    let r = 18.0 * 5f64.sqrt();
    let end = [7.0 + r * det::atan2(2.0, r), r - (r * r + 4.0).sqrt()];
    on.assert_corners(&out.brep, &[[7.0, 0.0], end]);
    let top = on.edge(&k, &out.brep, -6.0, 10.0);
    assert_eq!(top, on.edge(&k, &out.brep, 8.0, 10.0));
}

/// A circle near a pole never gets far from a meridian: the circle 27.4 up from the equator of the
/// sphere of radius 20 is about 4 from the pole all round, and a meridian moved out 6 passes the
/// pole at 6. The circle is carried on along its geodesic instead, square to the meridian, to the
/// moved side's own end: the sheet gains the whole strip between the meridian and its parallel.
#[test]
fn a_line_that_never_meets_the_moved_side_is_not_followed() {
    let mut k = Kernel::default();
    let on = sphere(&k);
    let top = 27.4;
    let outline = vec![
        on.line([-7.0, 0.0], [7.0, 0.0]),
        on.line([7.0, 0.0], [7.0, top]),
        on.line([7.0, top], [-7.0, top]),
        on.line([-7.0, top], [-7.0, 0.0]),
    ];
    let (mut b, f) = on.face(&mut k, outline);
    let mut out = grown_by(&mut k, &on, (&b, f), [7.0, 5.0], 6.0, Continuity::Natural);
    let gain = top * (on.strip)(6.0);
    assert_grown(&k, on.name, (&mut b, f), &mut out, gain, [4, 0]);
}

/// Lines that bend towards each other can meet the moved side the wrong way round where the
/// geodesics leaving the same corners do not. On the cone unrolled, `r` = 18 sqrt 5 + h from its
/// apex, a straight side from (7, -6) to (-3, 4) moves out 8.4 between the ruling `s` = 7 and the
/// circle `h` = 4: the circle bends in and passes the ruling before the moved side. Its tangent
/// does not, so the sheet gains the trapezoid between the ruling and that tangent.
#[test]
fn lines_that_cross_before_the_moved_side_are_not_followed() {
    let mut k = Kernel::default();
    let on = cone(&k, -1.0);
    let r = 18.0 * 5f64.sqrt();
    let flat = |[s, h]: [f64; 2]| {
        let (sin, cos) = det::sin_cos(s / r);
        [(r + h) * cos, (r + h) * sin]
    };
    let (from, to) = (flat([7.0, -6.0]), flat([-3.0, 4.0]));
    let run = [to[0] - from[0], to[1] - from[1]];
    let slant = on.curve(move |t| {
        let (x, y) = (from[0] + run[0] * t, from[1] + run[1] * t);
        [r * det::atan2(y, x), det::hypot(x, y) - r]
    });
    let outline = vec![
        on.line([-8.0, -10.0], [7.0, -10.0]),
        on.line([7.0, -10.0], [7.0, -6.0]),
        slant,
        on.line([-3.0, 4.0], [-8.0, 4.0]),
        on.line([-8.0, 4.0], [-8.0, -10.0]),
    ];
    let (mut b, f) = on.face(&mut k, outline);
    let middle = [from[0] + 0.5 * run[0], from[1] + 0.5 * run[1]];
    let at = [
        r * det::atan2(middle[1], middle[0]),
        det::hypot(middle[0], middle[1]) - r,
    ];
    let d = 8.4;
    let mut out = grown_by(&mut k, &on, (&b, f), at, d, Continuity::Natural);
    // along the side and square to it, out: a unit direction of the unrolled plane that leans by
    // `a` along the side for each 1 out runs `a d` along it on the way to the moved side
    let length = det::hypot(run[0], run[1]);
    let u = [run[0] / length, run[1] / length];
    let n = [-u[1], u[0]];
    let lean = |v: [f64; 2]| (v[0] * u[0] + v[1] * u[1]) / (v[0] * n[0] + v[1] * n[1]);
    let (ruling, tangent) = (
        [det::cos(7.0 / r), det::sin(7.0 / r)],
        [det::sin(3.0 / r), det::cos(3.0 / r)],
    );
    let moved = length + d * (lean(tangent) - lean(ruling));
    let gain = 0.5 * d * (length + moved);
    assert!(moved > 0.0 && moved < 1.0, "{moved}");
    assert_grown(&k, on.name, (&mut b, f), &mut out, gain, [5, 0]);
}

/// A line can run into the face's own outline where the geodesic passes it: on the cone unrolled
/// the circle `h` = 0 past (7, 0) would cross the finger 0.15 above it, 4.5 to 5.5 on, and its
/// tangent there is t^2 / (2 r) above the circle, 0.25 and more. So the lower side leaves its line,
/// and the upper one, in nobody's way, stays on the circle `h` = 3. With x along the tangent, the
/// sheet gains what lies between it, at `r` from the apex, and the circle of radius `a` = r + 3:
/// the integral of sqrt(a^2 - x^2) - r over x from 0 to 6.
#[test]
fn a_line_through_the_outline_is_not_followed() {
    let mut k = Kernel::default();
    let on = cone(&k, -1.0);
    let corners = [
        [-7.0, -8.0],
        [12.5, -8.0],
        [12.5, 0.15],
        [11.5, 0.15],
        [11.5, -6.0],
        [-5.0, -6.0],
        [-5.0, 0.0],
        [7.0, 0.0],
        [7.0, 3.0],
        [-7.0, 3.0],
    ];
    let next = corners.iter().cycle().skip(1);
    let outline = corners.iter().zip(next).map(|(a, b)| on.line(*a, *b));
    let outline = outline.collect();
    let (mut b, f) = on.face(&mut k, outline);
    let mut out = grown_by(&mut k, &on, (&b, f), [7.0, 1.5], 6.0, Continuity::Natural);
    let r = 18.0 * 5f64.sqrt();
    let a = r + 3.0;
    let turn = det::asin(6.0 / a);
    let gain = 0.5 * (6.0 * (a * a - 36.0).sqrt() + a * a * turn) - 6.0 * r;
    assert_grown(&k, on.name, (&mut b, f), &mut out, gain, [10, 0]);
    let low = [7.0 + r * det::atan2(6.0, r), (r * r + 36.0).sqrt() - r];
    on.assert_corners(&out.brep, &[low, [7.0 + r * turn, 3.0]]);
}

/// Lines whose corners lie past the surface the face is built on are not followed: a square's side
/// moved out 2 to `s` = 9 on the cylinder, over all of it and over a part that ends at 22
/// degrees from the middle, `s` = 7.68.
#[test]
fn lines_past_the_built_surface_are_not_followed() {
    let mut k = Kernel::default();
    let on = every(&k).swap_remove(0);
    let outline = vec![
        on.line([-7.0, 5.0], [7.0, 5.0]),
        on.line([7.0, 5.0], [7.0, 15.0]),
        on.line([7.0, 15.0], [-7.0, 15.0]),
        on.line([-7.0, 15.0], [-7.0, 5.0]),
    ];
    let (b, f) = on.face(&mut k, outline);
    let whole = on.surface.natural_uv_domain_with_nurb(&k).expect("a box");
    let loops = loops_of(&k, &b, f).expect("its loops");
    let outer = loops.first().expect("an outer loop");
    let side = on.edge(&k, &b, 7.0, 10.0);
    let asked = Asked {
        own: &on.surface,
        whole: &whole,
        base: &on.surface,
        base_box: &whole,
        outer,
        at: outer.iter().position(|u| u.edge == side).expect("on it"),
        distance: 2.0,
        left: winds_left(&k, &b, f, true).expect("its winding"),
        all_carried: false,
        geodesics_only: false,
        moves: Moves::AllAlong,
        tol: 1e-6,
    };
    let ways = ways_of(&k, &asked, |_| Ok(false)).expect("read");
    assert!(ways.iter().all(|way| way.is_line()), "{ways:?}");
    let part = cylinder_part(&k, Extent2d::from_bounds(68.0, 0.0, 112.0, 30.0));
    for (bound, along) in [(&on.surface, true), (&part, false)] {
        let trim = trimmed(&k, &on.surface, Some(bound), &asked, ways).expect("a trim");
        assert_eq!(trim.on_a_line(), along);
    }
}

/// Where the moved edge has no continuation at its end, a line that passes beyond the end makes no
/// corner: the circle at height 10 passes the ruling `s` = 9 drawn up to 9.5. On the cylinder up to
/// 30 the ruling runs on to it; on the one that ends at 9.8 it cannot.
#[test]
fn a_line_past_a_moved_edge_that_cannot_run_on_makes_no_corner() {
    let k = Kernel::default();
    let on = every(&k).swap_remove(0);
    let moved = on.line([9.0, 0.0], [9.0, 9.5]);
    let tip = Tip {
        moved: &moved,
        end: (on.at)(9.0, 9.5),
        t: moved.natural_interval().max(),
        away: Some(Vec3::Z),
    };
    let low = cylinder_part(&k, Extent2d::from_bounds(0.0, 0.0, 180.0, 9.8));
    for (surface, meets) in [(&on.surface, true), (&low, false)] {
        let dom = surface.natural_uv_domain_with_nurb(&k).expect("a box");
        let curve = circle(20.0, 10.0, 7.0, 12.0);
        let from = curve.natural_interval().min();
        let speed = curve.evaluate(&k, from, 1, false, true).expect("read");
        let carry = Carry {
            rate: speed.get(1).expect("a tangent").length(),
            curve,
            from,
            line: true,
        };
        let at = (on.at)(7.0, 10.0);
        let met = corner(
            &k,
            surface,
            &dom,
            KnotLines::Met,
            at,
            &carry,
            tip,
            4.0,
            false,
            1e-6,
        )
        .expect("read");
        assert_eq!(met.is_some(), meets);
        if let Some(met) = met {
            assert!((met.point - (on.at)(9.0, 10.0)).length() < 2e-6);
        }
    }
}

/// The ruling `s` = 9 drawn up to 10 - 5e-4 on the cylinder up to 30: the circle at height 10 passes
/// just beside its end. Where its geodesic there fails (asked to run on square to the surface, along
/// which there is none), a parameter line's corner is refused with that failure, not told as none, so
/// that no other way is tried; a neighbour on its geodesic has its corner at the near miss. With the
/// geodesic up the ruling the line makes its corner on it, 5e-4 on.
#[test]
fn a_failed_continuation_beside_a_near_miss_is_passed_on() {
    let k = Kernel::default();
    let on = every(&k).swap_remove(0);
    let dom = on.surface.natural_uv_domain_with_nurb(&k).expect("a box");
    let moved = on.line([9.0, 0.0], [9.0, 10.0 - 5e-4]);
    let end = (on.at)(9.0, 10.0 - 5e-4);
    let curve = circle(20.0, 10.0, 7.0, 12.0);
    let from = curve.natural_interval().min();
    let speed = curve.evaluate(&k, from, 1, false, true).expect("read");
    let rate = speed.get(1).expect("a tangent").length();
    let square = Vec3::new(end.x, end.y, 0.0).unitize().expect("a radius");
    let at = (on.at)(7.0, 10.0);
    let met = |line: bool, away: Vec3| {
        let carry = Carry {
            curve: curve.clone(),
            from,
            rate,
            line,
        };
        let tip = Tip {
            moved: &moved,
            end,
            t: moved.natural_interval().max(),
            away: Some(away),
        };
        let [met, beside] = meeting(&k, &carry, &moved, at, 1e-6).expect("read");
        assert!(met.is_none() && beside.is_some());
        let lines = KnotLines::Met;
        corner(
            &k,
            &on.surface,
            &dom,
            lines,
            at,
            &carry,
            tip,
            4.0,
            false,
            1e-6,
        )
    };
    let failure = geodesic(
        &k,
        &on.surface,
        &dom,
        KnotLines::Met,
        end,
        square,
        4.0,
        1e-6,
    );
    let failure = failure.map(|_| ()).expect_err("no way along the surface");
    assert_eq!(met(true, square).map(|met| met.is_some()), Err(failure));
    assert!(met(false, square).expect("its near miss").is_some());
    let on_it = met(true, Vec3::Z).expect("read").expect("a corner");
    assert!((on_it.point - (on.at)(9.0, 10.0)).length() < 2e-6);
}

/// A curve of the outline that stops half a thousandth short of the moved edge, which the
/// intersector takes for meeting it, does not cross it; one that runs through it does.
#[test]
fn a_near_miss_of_the_outline_is_no_crossing() {
    let k = Kernel::default();
    let line = |a: [f64; 2], z: [f64; 2]| {
        let at = |p: [f64; 2]| Point3::new(p[0], p[1], 0.0);
        let curve = crate::primitive::api_curves::create_line_segment(at(a), at(z)).expect("line");
        NewCurve {
            from: None,
            curve: Curve::from(curve),
            orientation: OrientType::Same,
        }
    };
    for (stop, crossed) in [(1.0, false), (5e-4, false), (-1.0, true)] {
        let outer = [
            (line([0.0, 0.0], [10.0, 0.0]), true),
            (line([5.0, 3.0], [5.0, stop]), false),
        ];
        assert_eq!(
            crosses_itself(&k, &outer, true, 1e-6),
            Ok(crossed),
            "{stop}"
        );
    }
}

/// The patch (s, h, 5 (s / 10) (h / 10)^2) over 0 to 10 both ways, u = s and v = h.
fn bent_patch() -> On {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    // the rows s = 0 and s = 10, each three points along h
    let row = |s: f64, top: f64| {
        [(0.0, 0.0), (5.0, 0.0), (10.0, top)]
            .map(|(h, z)| CPoint::new(s, h, z, 1.0))
            .to_vec()
    };
    let net = [row(0.0, 0.0), row(10.0, 5.0)];
    let across = [0.0, 0.0, 10.0, 10.0];
    let along = [0.0, 0.0, 0.0, 10.0, 10.0, 10.0];
    let patch = BSplineSurface::from_data(1, 2, 1, 2, 3, 5, &net, &across, &along);
    On {
        name: "patch",
        surface: Surface::from(patch.expect("a patch")),
        at: Box::new(|s, h| Point3::new(s, h, s * h * h / 200.0)),
        strip: Box::new(|_| f64::NAN),
    }
}

/// The patch's side `h` = 10 moved 2. The side `s` = 10 runs on along (10, h, h^2 / 20). Read from
/// the box's corner (10, 10, 5), its point at `h` = 12 is off by (0, 2, 2.2), and square to that
/// side there runs (10, 0, 5) less a quarter of (0, 10, 10): 0.5 / 10.6 = 0.047 out past `s` = 10,
/// though it is on it. The surface is continued past `h` = 10 alone: the corner is on that
/// parabola, and `s` stays 0 to 10.
#[test]
fn a_line_that_bends_on_past_one_side_does_not_leave_the_side_it_is() {
    let mut k = Kernel::default();
    let on = bent_patch();
    let (b, f) = on.face(
        &mut k,
        vec![
            on.line([0.0, 0.0], [10.0, 0.0]),
            on.line([10.0, 0.0], [10.0, 10.0]),
            on.line([10.0, 10.0], [0.0, 10.0]),
            on.line([0.0, 10.0], [0.0, 0.0]),
        ],
    );
    for how in [
        Continuity::Natural,
        Continuity::Tangent,
        Continuity::Curvature,
    ] {
        assert_side_kept(&mut k, &on, (&b, f), how);
    }
}

/// The side `h` = 10 of the patch moved 2: four edges, `s` still 0 to 10, a new corner on the side
/// `s` = 10's own line: the parabola for a surface continued as itself, and in the plane `s` = 10
/// for any (each row of the net, in its own plane, is continued within it).
fn assert_side_kept(k: &mut Kernel, on: &On, (b, f): (&Brep, FaceId), how: Continuity) {
    let out = grown_by(k, on, (b, f), [5.0, 10.0], 2.0, how);
    assert_eq!(
        (out.brep.edge_list().len(), out.added.len()),
        (4, 0),
        "{how:?}"
    );
    let surface = out.brep.face(out.face).expect("face").surface.as_ref();
    let dom = surface.expect("a surface").natural_uv_domain_with_nurb(k);
    let dom = dom.expect("a box");
    // (the face may be turned over, its u and v swapped)
    let mut spans = [dom.max().x - dom.min().x, dom.max().y - dom.min().y];
    spans.sort_by(f64::total_cmp);
    assert!(spans[0] == 10.0 && spans[1] > 12.0, "{how:?}: {spans:?}");
    let on_side = |v: &crate::topology::VertexId| {
        let p = out.brep.vertex(*v).expect("vertex").point;
        let off = (p - (on.at)(10.0, p.y)).length();
        p.y > 11.0 && (p.x - 10.0).abs() < 1e-5 && (how != Continuity::Natural || off < 1e-5)
    };
    assert!(out.brep.vertex_list().iter().any(on_side), "{how:?}");
}

/// The flat patch from (0, 0) to (10, 0) and (-10, 10): its far corner (0, 10), where the side
/// x + y = 10 meets the side y = 10, is 135 degrees wide.
fn leaning_patch() -> On {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let row = |x: f64| {
        vec![
            CPoint::new(x, 0.0, 0.0, 1.0),
            CPoint::new(x - 10.0, 10.0, 0.0, 1.0),
        ]
    };
    let net = [row(0.0), row(10.0)];
    let knots = [0.0, 0.0, 10.0, 10.0];
    let patch = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &knots, &knots);
    On {
        name: "leaning patch",
        surface: Surface::from(patch.expect("a patch")),
        at: Box::new(|x, y| Point3::new(x, y, 0.0)),
        strip: Box::new(|d| d),
    }
}

/// A side found passed only once another is continued is continued too. The edge from (7.5, 2) to
/// (-0.1, 9.6) moves 2 to x + y = 9.5 + 2 sqrt 2, and the edge beside it, 1 up in 4, runs on
/// 0.4 sqrt 2 up to it: past x + y = 10, then past y = 10 to 10.17. All of that is nearest to a
/// point of the side x + y = 10 below the wide corner, so the first look tells that side alone.
/// The sheet gains the trapezoid between the edge, 7.6 sqrt 2 long, and the moved one,
/// 7.6 sqrt 2 + 0.8. A caller with another extension for the face is refused, as it was.
#[test]
fn a_side_told_only_past_another_is_continued_too() {
    let mut k = Kernel::default();
    let on = leaning_patch();
    let (mut b, f) = on.face(
        &mut k,
        vec![
            on.line([-1.0, 2.0], [7.5, 2.0]),
            on.line([7.5, 2.0], [-0.1, 9.6]),
            on.line([-0.1, 9.6], [-6.1, 8.1]),
            on.line([-6.1, 8.1], [-1.0, 2.0]),
        ],
    );
    let at = [3.7, 5.8];
    let up = 0.4 * 2f64.sqrt();
    let gain = 15.2 * 2f64.sqrt() + 0.8;
    for how in [
        Continuity::Natural,
        Continuity::Tangent,
        Continuity::Curvature,
    ] {
        let mut out = grown_by(&mut k, &on, (&b, f), at, 2.0, how);
        assert_grown(&k, on.name, (&mut b, f), &mut out, gain, [4, 0]);
        on.assert_corners(&out.brep, &[[4.0 * up - 0.1, 9.6 + up]]);
        let e = on.edge(&k, &b, at[0], at[1]);
        let beside = Neighbours {
            all_carried: true,
            ..Neighbours::default()
        };
        match extend_trim_keeping_on_surface(&mut k, &b, f, e, 2.0, how, beside) {
            Err(SolidError::ExtendRefused { refusal, .. }) => {
                assert_eq!(refusal, ExtendRefusal::PastContinuation, "{how:?}");
            }
            other => panic!("{how:?}: {:?}", other.map(|_| ())),
        }
    }
}

/// The surface of `on` continued 6 as itself past every side.
fn continued(k: &Kernel, on: &On) -> Surface {
    grown(k, &on.surface, &BoxSide::ALL, Continuity::Natural, 6.0).expect("continued")
}

/// The side `s` = 10 is left out only where the patch continued past `h` = 10 alone holds the new
/// edges. A line `off` past it is 1.101 `off` from the patch at `h` = 12 (across the side there:
/// (1, 0, 0.72) less its part along (0, 1, 1.2)): held to 0.4 of the tolerance, and with more the
/// side is kept, before the body check's half and long before the tolerance.
#[test]
fn a_side_stays_where_the_surface_without_it_does_not_hold_the_trim() {
    let k = Kernel::default();
    let on = bent_patch();
    let read = [BoxSide::UMax, BoxSide::VMax];
    let probe = continued(&k, &on);
    for (off, left_out) in [
        (0.0, true),
        (3e-7, true),
        (4.2e-7, false),
        (7e-7, false),
        (1e-5, false),
    ] {
        let side = on.line([10.0 + off, 0.0], [10.0 + off, 12.0]);
        let moved = on.line([0.0, 12.0], [10.0 + off, 12.0]);
        let trim = [&side, &moved];
        let needed = sides_needed(&k, &on.surface, &probe, &read, &trim, 2.0, 1e-6);
        let expected: &[BoxSide] = if left_out { &[BoxSide::VMax] } else { &read };
        assert_eq!(needed.expect("read").as_slice(), expected, "{off}");
    }
}

/// An edge that leaves the surface only between the 33 even points read along it: the side `s` = 0,
/// a straight line, with a control point whose basis lives between two of them put 1e-5 out. The
/// knots are read too, and it is not held.
#[test]
fn an_edge_that_leaves_between_two_points_read_is_not_held() {
    let k = Kernel::default();
    let on = bent_patch();
    let (from, to) = (Point3::ZERO, Point3::new(0.0, 10.0, 0.0));
    let mut edge = BSplineCurve::create_line_segment(3, from, to).expect("a line");
    edge.degree_elevate(3).expect("a cubic");
    let ivl = edge.natural_interval();
    // between the points at 10 / 32 and 11 / 32: the basis on these five knots is the fifth
    edge.insert_knots(&[0.315, 0.321, 0.327, 0.333, 0.339].map(|t| ivl.evaluate(t)))
        .expect("knots");
    let probe = continued(&k, &on);
    let held = |c: &BSplineCurve| holds(&k, &on.surface, &probe, &[&Curve::from(c.clone())], 1e-6);
    assert_eq!(held(&edge), Ok(true));
    let (points, _) = edge.control_polygon().expect("its points");
    let beside = points.get(4).expect("the fifth");
    put(&mut edge, &[], 4, *beside - Vec3::X * 1e-5).expect("moved");
    for i in 0..=SAMPLES {
        let t = ivl.evaluate(f64::from(i) / f64::from(SAMPLES));
        assert!(edge.evaluate_point(t).expect("a point").x.abs() < 1e-12);
    }
    assert_eq!(held(&edge), Ok(false));
}

/// What is read is each edge as the face has it: two pieces on the side, made one edge that runs
/// 1e-5 out past it, are read as that edge and not as the pieces; an old edge is not read.
#[test]
fn an_edge_joined_from_two_is_read_as_joined() {
    let k = Kernel::default();
    let on = bent_patch();
    let made = |s: f64, h: [f64; 2]| NewCurve {
        from: None,
        curve: on.line([s, h[0]], [s, h[1]]),
        orientation: OrientType::Same,
    };
    let trim = Trim {
        run_on: Vec::new(),
        outer: vec![
            (made(20.0, [0.0, 10.0]), false),
            (made(10.0, [0.0, 5.0]), false),
            (made(10.0, [5.0, 10.0]), true),
            (made(4.0, [0.0, 10.0]), true),
        ],
        carried: true,
        one: vec![(1, 2, made(10.0 + 1e-5, [0.0, 10.0]))],
        ways: [Way::Geodesic, Way::Geodesic],
    };
    let probe = continued(&k, &on);
    let pieces: Vec<&Curve> = trim.fresh().collect();
    assert_eq!(holds(&k, &on.surface, &probe, &pieces, 1e-6), Ok(true));
    assert_eq!(trim.built().len(), 2);
    let held = holds(&k, &on.surface, &probe, &trim.built(), 1e-6);
    assert_eq!(held, Ok(false));
}

/// The moved edge's own pieces past its ends, told by their place in the new face: one joined to it
/// is part of it, one beside a neighbour joined to its own stands an edge earlier.
#[test]
fn a_piece_joined_to_the_moved_edge_is_no_edge_of_its_own() {
    let on = bent_patch();
    let made = |s: f64| NewCurve {
        from: None,
        curve: on.line([s, 0.0], [s, 10.0]),
        orientation: OrientType::Same,
    };
    // an old side; a neighbour and its piece; a piece of the moved edge, the moved edge
    for (one, edges, run_on) in [
        (vec![], 5, vec![3]),
        (vec![(1, 2, made(1.0))], 4, vec![2]),
        (vec![(3, 2, made(3.0))], 4, vec![]),
        (vec![(1, 2, made(1.0)), (3, 2, made(3.0))], 3, vec![]),
    ] {
        let trim = Trim {
            outer: (0..5).map(|i| (made(f64::from(i)), i > 1)).collect(),
            run_on: vec![3],
            carried: true,
            one,
            ways: [Way::Geodesic, Way::Geodesic],
        };
        let (made, told) = trim.into_edges();
        assert_eq!((made.len(), told), (edges, run_on));
    }
}

/// An edge as far off the face as its body allows, 0.9 of the tolerance above the middle of the
/// patch, asks for no side: no continuation comes nearer to it. The same edge that far out past
/// `s` = 10, on the patch continued there, does.
#[test]
fn an_edge_off_the_surface_everywhere_asks_for_no_side() {
    let k = Kernel::default();
    let on = bent_patch();
    let probe = continued(&k, &on);
    // along h = 0, where the patch is the plane z = 0 to first order
    let edge = |s: [f64; 2], z: f64| {
        let ends = s.map(|s| Point3::new(s, 0.0, z));
        Curve::from(BSplineCurve::create_line_segment(3, ends[0], ends[1]).expect("a line"))
    };
    for (edge, held) in [
        (edge([2.0, 8.0], 9e-7), true),
        (edge([2.0, 10.0 + 9e-7], 0.0), false),
    ] {
        assert_eq!(holds(&k, &on.surface, &probe, &[&edge], 1e-6), Ok(held));
    }
}

/// The sheet (s, h, s + h^3 / 1000) over 0 to 10 both ways, its side `h` = 10 moved 2, its right
/// side a straight cut in `[s, h]` that ends at `h` = 10. The sheet is a cylinder along (1, 0, 1):
/// unrolled, a geodesic is straight, so where the cut runs on, 2 s + z grows evenly with the length
/// `b` of the profile square to the rulings, and the moved edge is where `b` has grown by 2. The side
/// `s` = 10 is a curve there, bending out past the cut, so the new corner is read as out past it.
///
/// - The cut to (9.9182, 10), leaning out by 0.07 a unit, still leans out at the new corner, its
///   farthest point. Continued as itself the sheet puts it at s = 9.99816, inside the side, which is
///   left out; mirrored (Tangent), as the sheet bends less before `h` = 10 than after, at
///   s = 10.00185, past it. The side is continued past then, where the rows are all mirrored
///   alike and nothing creases.
/// - The cut to (9.99, 10), leaning out by 0.0333, comes back before the corner: that is inside, at
///   s = 9.99816, but the edge to it runs out to s = 10.00888 at `h` = 11.12. The side is continued
///   past.
///
/// (All by quadrature of the profile's length.)
#[test]
fn a_side_the_trim_runs_past_as_asked_is_continued_past() {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let mut k = Kernel::default();
    let third = 10.0 / 3.0;
    let row = |s: f64| {
        [(0.0, 0.0), (third, 0.0), (2.0 * third, 0.0), (10.0, 1.0)]
            .map(|(h, z)| CPoint::new(s, h, s + z, 1.0))
            .to_vec()
    };
    let across = [0.0, 0.0, 10.0, 10.0];
    let along = [0.0, 0.0, 0.0, 0.0, 10.0, 10.0, 10.0, 10.0];
    let net = [row(0.0), row(10.0)];
    let sheet = BSplineSurface::from_data(1, 3, 1, 3, 3, 7, &net, &across, &along);
    let on = On {
        name: "cut sheet",
        surface: Surface::from(sheet.expect("a sheet")),
        at: Box::new(|s, h| Point3::new(s, h, s + h * h * h / 1000.0)),
        strip: Box::new(|_| f64::NAN),
    };
    for (cut, how, corner, continued) in [
        ([9.2182, 9.9182], Continuity::Natural, 9.99816, false),
        ([9.2182, 9.9182], Continuity::Tangent, 10.00185, true),
        ([9.657, 9.99], Continuity::Natural, 9.99816, true),
    ] {
        let [from, to] = cut;
        let (b, f) = on.face(
            &mut k,
            vec![
                on.line([0.0, 0.0], [from, 0.0]),
                on.line([from, 0.0], [to, 10.0]),
                on.line([to, 10.0], [0.0, 10.0]),
                on.line([0.0, 10.0], [0.0, 0.0]),
            ],
        );
        let out = grown_by(&mut k, &on, (&b, f), [5.0, 10.0], 2.0, how);
        // (x is s: each row of the sheet stays in its plane)
        let reached = out.brep.vertex_list().iter();
        let reached = reached.map(|v| out.brep.vertex(*v).expect("vertex").point.x);
        let reached = reached.fold(0.0, f64::max);
        assert!((reached - corner).abs() < 1e-4, "{to} {how:?}: {reached}");
        let surface = out.brep.face(out.face).expect("face").surface.as_ref();
        let surface = surface.expect("a surface");
        let dom = surface.natural_uv_domain_with_nurb(&k).expect("a box");
        let far = [dom.min(), dom.max()].map(|uv| {
            let p = surface.evaluate_point(&k, uv).expect("a corner");
            p.x
        });
        let past = far[0].max(far[1]) > 10.5;
        assert_eq!(past, continued, "{to} {how:?}");
    }
}

/// An edge's end within twice the tolerance of its corner but not a tenth is brought there,
/// the rest of the edge as it was; one nearer is near enough, one farther is no corner of it.
#[test]
fn an_edge_ends_at_the_corner_it_meets() {
    let k = Kernel::default();
    let on = every(&k).swap_remove(0);
    let edge = on.line([0.0, 0.0], [10.0, 0.0]);
    let ivl = edge.natural_interval();
    let end = |c: &Curve, at_max: bool| {
        let t = if at_max { ivl.max() } else { ivl.min() };
        c.evaluate_point(&k, t).expect("an end")
    };
    for (off, moved) in [(6.5e-7, true), (5e-8, false), (1.5e-6, true), (3e-6, false)] {
        for at_max in [false, true] {
            let to = end(&edge, at_max) + Vec3::Z * off;
            let out = brought(&k, edge.clone(), at_max, to, 1e-6).expect("read");
            assert_eq!((end(&out, at_max) - to).length() < 1e-12, moved, "{off}");
            assert_eq!(end(&out, !at_max), end(&edge, !at_max));
        }
    }
}

/// A straight piece carried on by a cubic whose first control point, 1 from the joint, is `off`
/// beside its line. A knot half way along the first span halves both, so 1.5 tolerances take two
/// halvings to come within half of one, and 5 are still 0.625 after three: a corner. A cubic a
/// hundredth as long would be bent too tightly there, and stays apart.
#[test]
fn a_joint_that_turns_by_a_hair_is_smoothed_nearer_to_it() {
    let tol = 1e-6;
    let line = |from: f64, to: f64| {
        BSplineCurve::create_line_segment(3, Point3::new(from, 0.0, 0.0), Point3::new(to, 0.0, 0.0))
            .expect("a line")
    };
    let base = line(-3.0, 0.0);
    for (length, off, joins) in [
        (3.0, 0.4, true),
        (3.0, 1.5, true),
        (3.0, 5.0, false),
        (0.03, 0.4, true),
        (0.03, 1.5, false),
    ] {
        let mut add = line(0.0, length);
        add.degree_elevate(3).expect("a cubic");
        let to = Point3::new(length / 3.0, off * tol, 0.0);
        put(&mut add, &[], 1, to).expect("moved");
        let out = continuing(&base, add.clone(), true, tol).expect("read");
        assert_eq!(out.is_some(), joins, "{length} {off}");
        let Some(out) = out else { continue };
        let (was, now) = (add.natural_interval(), out.natural_interval());
        for i in 0..=32 {
            let t = f64::from(i) / 32.0;
            let p = add.evaluate_point(was.evaluate(t)).expect("a point");
            let q = out.evaluate_point(now.evaluate(t)).expect("a point");
            assert!((p - q).length() <= 0.5 * tol, "{length} {off} {t}");
        }
        let run = out.evaluate(now.min(), 1, false, true).expect("a tangent");
        let run = run.get(1).expect("a tangent");
        assert!(run.y.abs() < 1e-12 && run.x > 0.0, "{run:?}");
    }
}

/// The part of the torus of radii 20 and 10 about z over a quarter turn round z and over the tube
/// from `from` to `to` degrees, 0 its outer equator.
fn tube(k: &Kernel, from: f64, to: f64) -> Surface {
    let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
    let part = Extent2d::from_bounds(0.0, from, 90.0, to);
    let options = TorusOptions::default();
    let t = Torus::create_canonical(k, &frame, 20.0, 10.0, options, Some(&part));
    Surface::from(t.expect("a torus"))
}

/// The point of [`tube`]'s torus at `tube` degrees round its tube and `turn` degrees round z.
fn on_tube(tube: f64, turn: f64) -> Point3 {
    let (sin, cos) = det::sin_cos(tube.to_radians());
    let (y, x) = det::sin_cos(turn.to_radians());
    let r = 20.0 + 10.0 * cos;
    Point3::new(r * x, r * y, 10.0 * sin)
}

/// A torus over the tube from -108.75 to 118.75 degrees leaves 132.5 open. To grow a trim by `d` it
/// is continued by 3 `d` past every side: for `d` = 2 that is 6 along the tube, 34.3775 degrees, and
/// for 3.8 it is 65.3172. For 8, 12 and 25 it would pass half of the open turn, and stops at 0.4999
/// of it, 66.23675 degrees, short of the other side's. One side is continued as far as two are, and
/// the other then stays where it is.
#[test]
fn a_torus_runs_on_round_its_tube_short_of_its_other_side() {
    let k = Kernel::default();
    let own = tube(&k, -108.75, 118.75);
    let ends = |s: &Surface| {
        let whole = s.natural_uv_domain_with_nurb(&k).expect("a box");
        [0.0, 1.0].map(|v| {
            s.evaluate_point(&k, whole.evaluate(0.5, v))
                .expect("a point")
        })
    };
    let off = |p: Point3, tube: f64| {
        let r = (p.x * p.x + p.y * p.y).sqrt();
        let q = on_tube(tube, 0.0);
        ((r - q.x) * (r - q.x) + (p.z - q.z) * (p.z - q.z)).sqrt()
    };
    for (d, by) in [
        (2.0, 34.377_467_707_849_4),
        (3.8, 65.317_188_644_913_8),
        (8.0, 66.23675),
        (12.0, 66.23675),
        (25.0, 66.23675),
    ] {
        let on = |sides: &[BoxSide]| {
            grown(&k, &own, sides, Continuity::Natural, GROWTH * d).expect("continued")
        };
        let [low, high] = ends(&on(&BoxSide::ALL));
        assert!(off(low, -108.75 - by) < 1e-6, "{d}: {low:?}");
        assert!(off(high, 118.75 + by) < 1e-6, "{d}: {high:?}");
        let [low, high] = ends(&on(&[BoxSide::VMax]));
        assert!(off(low, -108.75) < 1e-6, "{d}: {low:?}");
        assert!(off(high, 118.75 + by) < 1e-6, "{d}: {high:?}");
    }
}

/// A sheet on the torus of [`tube`] that has 40 degrees round z of its upper border, or its lower
/// one, and runs 60 degrees round the tube from there: that side moved `d` along the tube, up to
/// just short of half of the 132.5 degrees left open (11.563). The meridians beside it run on along
/// themselves, so the gain is the band of the torus under the side, 40 degrees wide:
/// `(2 pi / 9) 10 (20 a + 10 (sin(t + a) - sin t))` for `a = d / 10` from the border at `t` up (for
/// the lower border `t` and `a` are mirrored). Moved past half of the open turn the side is nearer
/// the torus's other border, and is refused.
#[test]
fn a_circle_moves_round_the_tube_up_to_half_of_what_is_open() {
    let mut k = Kernel::default();
    for (border, into) in [(118.75_f64, -1.0), (-108.75, 1.0)] {
        let on = On {
            name: "torus tube",
            surface: tube(&k, -108.75, 118.75),
            at: Box::new(move |s, h| on_tube(border + into * h, 45.0 + s)),
            strip: Box::new(|d| d),
        };
        let outline = vec![
            on.line([-20.0, 0.0], [20.0, 0.0]),
            on.line([20.0, 0.0], [20.0, 60.0]),
            on.line([20.0, 60.0], [-20.0, 60.0]),
            on.line([-20.0, 60.0], [-20.0, 0.0]),
        ];
        let (mut b, f) = on.face(&mut k, outline);
        let e = on.edge(&k, &b, 0.0, 0.0);
        let t = border.abs().to_radians();
        for d in [3.0, 8.0, 11.0, 11.5] {
            let what = format!("{border}, {d}");
            let mut out = extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let a = d / 10.0;
            let gain = 2.0 * PI / 9.0 * 10.0 * (20.0 * a + 10.0 * (det::sin(t + a) - det::sin(t)));
            assert_grown(&k, &what, (&mut b, f), &mut out, gain, [4, 0]);
            let h = -a.to_degrees();
            on.assert_corners(&out.brep, &[[-20.0, h], [20.0, h]]);
        }
        let past = extend_trim_on_surface(&mut k, &b, f, e, 12.0, Continuity::Natural);
        assert!(past.is_err(), "{border}: built past half");
    }
}

/// The same on a torus over only 10 degrees of its tube, one arc, which is carried on by 157.5
/// degrees at most (27.489 for `d`), where three times `d` would end past the point its parameters
/// run to infinity at. The sheet is 8 degrees deep; the gain is the band again, from the border at 5
/// degrees up.
#[test]
fn a_circle_moves_round_the_tube_from_a_short_stretch_of_it() {
    let mut k = Kernel::default();
    let on = On {
        name: "torus tube",
        surface: tube(&k, -5.0, 5.0),
        at: Box::new(|s, h| on_tube(5.0 - h, 45.0 + s)),
        strip: Box::new(|d| d),
    };
    let outline = vec![
        on.line([-20.0, 0.0], [20.0, 0.0]),
        on.line([20.0, 0.0], [20.0, 8.0]),
        on.line([20.0, 8.0], [-20.0, 8.0]),
        on.line([-20.0, 8.0], [-20.0, 0.0]),
    ];
    let (mut b, f) = on.face(&mut k, outline);
    let e = on.edge(&k, &b, 0.0, 0.0);
    let t = 5f64.to_radians();
    for d in [12.0, 16.0] {
        let mut out = extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural)
            .unwrap_or_else(|e| panic!("{d}: {e:?}"));
        let a = d / 10.0;
        let gain = 2.0 * PI / 9.0 * 10.0 * (20.0 * a + 10.0 * (det::sin(t + a) - det::sin(t)));
        assert_grown(&k, &format!("{d}"), (&mut b, f), &mut out, gain, [4, 0]);
        let h = -a.to_degrees();
        on.assert_corners(&out.brep, &[[-20.0, h], [20.0, h]]);
    }
}

/// The meridian side of a sheet more than half round a torus's tube, or a quarter round it, moved out
/// so far that the surface continued by three times that would meet itself round the tube, or run
/// farther than its one arc can be carried on: both circles beside it still run on along themselves. The gains are integrated apart from the kernel: with `K` the
/// torus's curvature, the meridian's strip from the geodesics square to it (their spread `J` has
/// J'' = -K J), cut off at the two circles, and the corner between each circle and the moved side,
/// which runs on along its own geodesic, from the band `(20 + 10 cos t) 10 dt` under it. With one
/// of the circles left for its geodesic the sheet is smaller by 5 (`d` = 8 on the longer tube), and
/// by about 32 at 14, where the circle is the smaller one and its corner the farther round the axis.
#[test]
fn both_circles_run_on_beside_a_side_most_of_the_way_round_a_tube() {
    let mut k = Kernel::default();
    for (from, to, d, gain) in [
        (-108.75, 84.375, 8.34, 284.780_513),
        (-108.75, 84.375, 8.5, 290.402_636),
        (-108.75, 118.75, 8.0, 322.452_878),
        (-108.75, 118.75, 12.0, 494.713_866),
        (-40.0, 50.0, 8.0, 126.005_972),
        (-40.0, 50.0, 12.0, 189.739_336),
        (-5.0, 5.0, 12.0, 20.945_577),
        (-5.0, 5.0, 20.0, 34.914_642),
        (-0.5, 0.5, 12.0, 2.094_397),
        // the corners 64.80 and 72.62, then 79.76 and 88.20 degrees round the axis: past a quarter
        // of the 270 the sheet leaves open (67.5)
        (-120.0, 130.0, 14.0, 650.215_378),
        (-125.0, 135.0, 15.0, 736.479_514),
    ] {
        let what = format!("{from} to {to}, {d}");
        let own = tube(&k, from, to);
        let (mut b, f) = sheet_on(&mut k, own, 1e-5).expect("a sheet");
        let p = on_tube(0.0, 0.0);
        let e = *b
            .edge_list()
            .iter()
            .find(|&&e| on_edge(&k, &b, e, p, 1e-5))
            .expect("the side at y = 0");
        let mut out = extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let got = area(&k, &mut out.brep, out.face) - area(&k, &mut b, f);
        assert!((got - gain).abs() < 1e-3, "{what}: {got}, not {gain}");
        assert_eq!(out.brep.edge_list().len(), 4, "{what}");
        // every corner is on one of the two circles
        let [low, high] = [from, to].map(|tube| on_tube(tube, 0.0));
        for v in out.brep.vertex_list() {
            let p = out.brep.vertex(*v).expect("vertex").point;
            let r = (p.x * p.x + p.y * p.y).sqrt();
            let off = |q: Point3| ((r - q.x) * (r - q.x) + (p.z - q.z) * (p.z - q.z)).sqrt();
            assert!(off(low).min(off(high)) < 2e-5, "{what}: a corner at {p:?}");
        }
    }
}

/// A quarter of the cone of radius 25 at z = 0 and 15 at z = 40, its surface's whole box, either
/// straight side moved out `d` for a caller that has another extension to fall back on
/// ([`Neighbours::all_carried`]), who reads the geodesics as Offset Curve does. From 6 on, 3 `d` on
/// the small rim is past a quarter of the 270 degrees left open. Unrolled, the cone is a ring about
/// its apex between the radii p = 15 sqrt 17 and q = 25 sqrt 17, and the moved side the straight line
/// `d` beside the old one, at the angle asin(d / r) from it: the sheet gains F(q) - F(p) with
/// F(r) = r^2 / 2 asin(d / r) + d / 2 sqrt(r^2 - d^2), and stays one face of four edges between its
/// two circles.
#[test]
fn a_whole_cone_s_straight_side_moves_the_distance_all_along() {
    let mut k = Kernel::default();
    let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(&k, &frame, 25.0, 15.0, 40.0, false, false).expect("a cone");
    c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 90.0, 40.0))
        .expect("a quarter");
    let (mut b, f) = sheet_on(&mut k, Surface::from(c), 1e-5).expect("a sheet");
    let was = area(&k, &mut b, f);
    let slant = 17f64.sqrt();
    // (the sheet itself: a quarter of the ring, pi / 4 (25 + 15) 10 sqrt 17)
    assert!((was - 100.0 * PI * slant).abs() < 1e-6, "{was}");
    let beside = Neighbours {
        all_carried: true,
        ..Neighbours::default()
    };
    for p in [Point3::new(20.0, 0.0, 20.0), Point3::new(0.0, 20.0, 20.0)] {
        let e = *b
            .edge_list()
            .iter()
            .find(|&&e| on_edge(&k, &b, e, p, 1e-5))
            .expect("a straight side");
        for d in [2.0, 5.0, 6.0, 7.0, 8.0, 10.0, 12.0, 14.0] {
            let mut out =
                extend_trim_keeping_on_surface(&mut k, &b, f, e, d, Continuity::Natural, beside)
                    .unwrap_or_else(|e| panic!("{p:?} {d}: {e:?}"));
            let to = |r: f64| 0.5 * (r * r * det::asin(d / r) + d * (r * r - d * d).sqrt());
            let gain = to(25.0 * slant) - to(15.0 * slant);
            let got = area(&k, &mut out.brep, out.face) - was;
            assert!((got - gain).abs() < 1e-4, "{p:?} {d}: {got}, not {gain}");
            assert_eq!(out.brep.edge_list().len(), 4, "{p:?} {d}");
            for v in out.brep.vertex_list() {
                let z = out.brep.vertex(*v).expect("vertex").point.z;
                assert!(z.abs().min((z - 40.0).abs()) < 2e-6, "{p:?} {d}: z {z}");
            }
        }
    }
}

/// The flat patch x = u (1 + v / 10), y = v over 0 to 10 both ways: the lines that cross its side
/// y = 10 fan out from x = 0, straight up, to x = 10 + y.
fn fanned_patch() -> On {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let row = |u: f64| {
        vec![
            CPoint::new(u, 0.0, 0.0, 1.0),
            CPoint::new(2.0 * u, 10.0, 0.0, 1.0),
        ]
    };
    let net = [row(0.0), row(10.0)];
    let knots = [0.0, 0.0, 10.0, 10.0];
    let patch = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &knots, &knots);
    On {
        name: "fanned patch",
        surface: Surface::from(patch.expect("a patch")),
        at: Box::new(|x, y| Point3::new(x, y, 0.0)),
        strip: Box::new(|d| d),
    }
}

/// The part of [`fanned_patch`] up to y = `top`.
fn fanned(on: &On, top: f64) -> Vec<Curve> {
    vec![
        on.line([0.0, 0.0], [10.0, 0.0]),
        on.line([10.0, 0.0], [10.0 + top, top]),
        on.line([10.0 + top, top], [0.0, top]),
        on.line([0.0, top], [0.0, 0.0]),
    ]
}

/// Edge `[s, h]` of `(b, f)` moved `d` at its middle.
fn at_middle(k: &mut Kernel, on: &On, (b, f): (&Brep, FaceId), at: [f64; 2], d: f64) -> AtMiddle {
    let e = on.edge(k, b, at[0], at[1]);
    let beside = Neighbours::default();
    extend_trim_at_middle_on_surface(k, b, f, e, d, Continuity::Natural, beside)
        .unwrap_or_else(|e| panic!("{} {at:?} {d}: {e:?}", on.name))
}

/// A side of the box moved 3 at its middle, after the side beside it moved 2 all along and so left
/// the face trimmed. The side x = 10 + y is then x = 10 + y + 2 sqrt 2, and the side y = 10 runs to
/// u = 10 + sqrt 2, its middle at m = 5 + 1 / sqrt 2. The line there runs sqrt(1 + (m / 10)^2) for 1
/// of y, so the side goes to y = 10 + 3 / that, all of it: the sheet between 0 and
/// x = 10 + y + 2 sqrt 2 up to there. A side of no box, y = 8 of the sheet cut there, goes by the same
/// step of y everywhere too, from its middle at u = 5.
#[test]
fn a_side_met_at_its_middle_moves_with_the_surface_beside_one_moved_all_along() {
    let mut k = Kernel::default();
    let on = fanned_patch();
    let step = |m: f64| 3.0 / (1.0 + m * m / 100.0).sqrt();
    let area_to = |y: f64, wider: f64| y * (10.0 + wider) + 0.5 * y * y;
    let out = 2.0 * 2f64.sqrt();

    let (b, f) = on.face(&mut k, fanned(&on, 10.0));
    let side = grown_by(&mut k, &on, (&b, f), [15.0, 5.0], 2.0, Continuity::Natural);
    let top = 10.0 + step(5.0 + 0.5f64.sqrt());
    let AtMiddle { mut trim, uniform } =
        at_middle(&mut k, &on, (&side.brep, side.face), [5.0, 10.0], 3.0);
    assert!(!uniform);
    assert_eq!((trim.brep.edge_list().len(), trim.added.len()), (4, 0));
    on.assert_corners(&trim.brep, &[[0.0, top], [10.0 + top + out, top]]);
    let a = area(&k, &mut trim.brep, trim.face);
    assert!((a - area_to(top, out)).abs() < 1e-5, "{a}");

    let (b, f) = on.face(&mut k, fanned(&on, 8.0));
    let top = 8.0 + step(5.0);
    let AtMiddle { mut trim, uniform } = at_middle(&mut k, &on, (&b, f), [5.0, 8.0], 3.0);
    assert!(!uniform);
    assert_eq!((trim.brep.edge_list().len(), trim.added.len()), (4, 0));
    on.assert_corners(&trim.brep, &[[0.0, top], [10.0 + top, top]]);
    let a = area(&k, &mut trim.brep, trim.face);
    assert!((a - area_to(top, 0.0)).abs() < 1e-5, "{a}");
}

/// [`fanned_patch`] with its lines across y spaced unevenly, x = X (1 + v / 10) with
/// X = 0.9 u + u^2 / 100: the side y = 10, from x = 0 to 20, has its middle x = 10 on the line X = 5
/// (u = 5.25), not on the one halfway in the parameter (u = 5, X = 4.75). Moved 3 at its middle it
/// goes to y = 10 + 3 / sqrt(1 + (5 / 10)^2), 12.683; measured at the other line it would go to 12.710.
/// (Carried on past x = 0 the patch turns back only at X = -20.25, farther than it is looked at.)
#[test]
fn a_side_is_moved_at_its_middle_where_the_parameter_s_is_elsewhere() {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let mut k = Kernel::default();
    let row = |x: f64| {
        vec![
            CPoint::new(x, 0.0, 0.0, 1.0),
            CPoint::new(2.0 * x, 10.0, 0.0, 1.0),
        ]
    };
    let net = [row(0.0), row(4.5), row(10.0)];
    let (u, v) = ([0.0, 0.0, 0.0, 10.0, 10.0, 10.0], [0.0, 0.0, 10.0, 10.0]);
    let patch = BSplineSurface::from_data(2, 1, 2, 1, 5, 3, &net, &u, &v);
    let on = On {
        name: "unevenly fanned patch",
        surface: Surface::from(patch.expect("a patch")),
        ..fanned_patch()
    };
    let (b, f) = on.face(&mut k, fanned(&on, 10.0));
    let AtMiddle { mut trim, uniform } = at_middle(&mut k, &on, (&b, f), [10.0, 10.0], 3.0);
    assert!(!uniform);
    let top = 10.0 + 3.0 / 1.25f64.sqrt();
    on.assert_corners(&trim.brep, &[[0.0, top], [10.0 + top, top]]);
    let a = area(&k, &mut trim.brep, trim.face);
    assert!((a - top * (10.0 + 0.5 * top)).abs() < 1e-5, "{a}");
}

/// The quarter of the cone of radius 25 at z = 0 and 15 at z = 40, cut off at z = 20, its straight side
/// moved 9 at the middle: that is at z = 10, where the radius is 22.5, so the side turns 0.4 of a radian
/// round the axis, not the 9 / 20 that takes 9 at the middle of the whole cone's side.
#[test]
fn a_cut_cone_s_straight_side_is_moved_at_its_own_middle() {
    let mut k = Kernel::default();
    let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(&k, &frame, 25.0, 15.0, 40.0, false, false).expect("a cone");
    c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 90.0, 40.0))
        .expect("a quarter");
    let on = On {
        name: "cone",
        surface: Surface::from(c),
        at: Box::new(|turn, z| {
            let (sin, cos) = det::sin_cos(turn);
            let r = 25.0 - 0.25 * z;
            Point3::new(r * cos, r * sin, z)
        }),
        strip: Box::new(|d| d),
    };
    let quarter = 0.5 * PI;
    let outline = vec![
        on.line([0.0, 0.0], [quarter, 0.0]),
        on.line([quarter, 0.0], [quarter, 20.0]),
        on.line([quarter, 20.0], [0.0, 20.0]),
        on.line([0.0, 20.0], [0.0, 0.0]),
    ];
    let (b, f) = on.face(&mut k, outline);
    let out = at_middle(&mut k, &on, (&b, f), [0.0, 10.0], 9.0);
    assert!(!out.uniform);
    on.assert_corners(&out.trim.brep, &[[-0.4, 0.0], [-0.4, 20.0]]);
}

/// The half cylinder of radius 20 about z cut at a slant, z = 20 - y / 2: its top goes up the
/// rulings, by the distance along each, also past the 40 its offset folds at. The strip added is
/// 20 pi by that distance, and the corners stay on the straight sides, which are the box's own.
#[test]
fn a_slanted_top_goes_up_the_rulings() {
    let mut k = Kernel::default();
    let half = 10.0 * PI;
    let on = On {
        name: "cylinder",
        surface: cylinder_part(&k, Extent2d::from_bounds(0.0, 0.0, 180.0, 30.0)),
        at: Box::new(|s, h| {
            let (sin, cos) = det::sin_cos(0.5 * PI + s / 20.0);
            Point3::new(20.0 * cos, 20.0 * sin, h)
        }),
        strip: Box::new(|d| d),
    };
    let top = |s: f64| 20.0 - 10.0 * det::cos(s / 20.0);
    let outline = vec![
        on.through(128, |t| [half * (2.0 * t - 1.0), 0.0]),
        on.line([half, 0.0], [half, 20.0]),
        on.through(128, |t| {
            let s = half * (1.0 - 2.0 * t);
            [s, top(s)]
        }),
        on.line([-half, 20.0], [-half, 0.0]),
    ];
    let (mut b, f) = on.face(&mut k, outline);
    let was = area(&k, &mut b, f);
    for d in [5.0, 30.0, 50.0] {
        let AtMiddle { mut trim, uniform } = at_middle(&mut k, &on, (&b, f), [0.0, 10.0], d);
        assert!(!uniform, "{d}");
        assert_eq!(
            (trim.brep.edge_list().len(), trim.added.len()),
            (4, 0),
            "{d}"
        );
        on.assert_corners(&trim.brep, &[[-half, 20.0 + d], [half, 20.0 + d]]);
        let gain = area(&k, &mut trim.brep, trim.face) - was;
        assert!((gain - 2.0 * half * d).abs() < 1e-4, "{d}: {gain}");
    }
}

/// The torus of [`tube`] over -40 to 50 degrees of its tube, the meridian at 90 degrees round z
/// moved out all along, then one or both of the circles beside it, which lie on the box's sides, at
/// the middle: round the tube that is all along them too.
///
/// Moved 12, the meridian's own geodesic comes to both circles moved 12. Moved 25 it leans 31.912
/// degrees from the meridian at the upper corner and 24.490 at the lower, and its geodesic turns
/// back 127.08 (148.58) degrees round the tube, before the circle moved 25, at 193.24 (183.24): it
/// keeps that angle instead. The areas were worked out apart from the kernel: the offset's points and
/// the geodesics by Runge-Kutta steps, and the area under them by Gauss's rule, which give this
/// sheet's areas with all sides picked together too.
#[test]
fn a_neighbour_whose_geodesic_turns_back_keeps_its_angle() {
    let mut k = Kernel::default();
    let on = On {
        name: "torus",
        surface: tube(&k, -40.0, 50.0),
        at: Box::new(|turn, h| on_tube(h, turn)),
        strip: Box::new(|d| d),
    };
    let outline = vec![
        on.line([0.0, -40.0], [90.0, -40.0]),
        on.line([90.0, -40.0], [90.0, 50.0]),
        on.line([90.0, 50.0], [0.0, 50.0]),
        on.line([0.0, 50.0], [0.0, -40.0]),
    ];
    let (b, f) = on.face(&mut k, outline);
    let (low, high) = ([45.0, -40.0], [45.0, 50.0]);
    for (d, circles, want) in [
        (12.0, vec![high], 1440.4179),
        (12.0, vec![low], 1467.2819),
        (12.0, vec![low, high], 2003.1814),
        (12.0, vec![high, low], 2003.1814),
        (25.0, vec![high], 2283.9237),
        (25.0, vec![low], 2294.3623),
    ] {
        let side = grown_by(&mut k, &on, (&b, f), [90.0, 5.0], d, Continuity::Natural);
        let mut now = (side.brep, side.face);
        for at in &circles {
            let AtMiddle { trim, uniform } = at_middle(&mut k, &on, (&now.0, now.1), *at, d);
            assert!(uniform, "{d} {at:?}");
            let counts = (trim.brep.edge_list().len(), trim.added.len());
            assert_eq!(counts, (4, 0), "{d} {at:?}");
            now = (trim.brep, trim.face);
        }
        let a = area(&k, &mut now.0, now.1);
        assert!((a - want).abs() < 1e-5 * want, "{d} {circles:?}: {a}");
    }
}

/// A sheet 100 by 120 waved both ways, the loft through four splines the app makes: u runs along y,
/// v along x.
fn waved() -> Surface {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let net: [[[f64; 3]; 10]; 4] = [
        [
            [0.0, 0.0, 0.0],
            [9.948403367462282, 0.0, 0.0],
            [19.912434216757603, 0.0, 0.0],
            [29.89075001104237, 0.0, 0.0],
            [40.13602590699121, 0.0, 0.0],
            [50.50526278753621, 0.0, 0.0],
            [61.027225585381224, 0.0, 0.0],
            [74.16687965530343, 0.0, 0.0],
            [87.16694525879646, 0.0, 0.0],
            [100.0, 0.0, 0.0],
        ],
        [
            [0.0, 41.0807187839825, 0.0],
            [10.39517544828598, 41.0807187839825, 20.988554253901402],
            [20.806680191783336, 41.0807187839825, 42.01007844661504],
            [30.166975098216458, 41.0807187839825, 35.967704089128475],
            [39.774407056760396, 41.0807187839825, 29.68005846991371],
            [48.36493632261309, 41.0807187839825, -5.580435753710152],
            [58.410766905524305, 41.0807187839825, -18.0862869289925],
            [71.00682969439198, 41.08071878398248, -32.82505088398529],
            [85.59713512389186, 41.0807187839825, -10.877142525730413],
            [100.0, 41.0807187839825, 10.78880270924782],
        ],
        [
            [0.0, 80.45033876389675, 0.0],
            [9.786908332533043, 80.45033876389675, -22.38503279961785],
            [19.58919046189751, 80.45033876389675, -44.80522920091999],
            [29.797659565954085, 80.45033876389675, -38.348836628968925],
            [40.28044956526589, 80.45033876389675, -31.630542340205103],
            [51.30188237265593, 80.45033876389675, 6.012657914756896],
            [62.01679445644882, 80.45033876389675, 19.32253207445243],
            [75.37837989252799, 80.45033876389675, 35.01322457865003],
            [87.76877920900584, 80.45033876389675, 11.605153023426217],
            [100.00000000000003, 80.45033876389675, -11.502196802061036],
        ],
        [
            [0.0, 120.0, 0.0],
            [10.20010112322941, 120.0, 5.800430167581745],
            [20.41622510853132, 120.0, 11.609971959785003],
            [30.043941292847343, 120.0, 9.992636928478763],
            [39.92738483156654, 120.0, 8.30917515960149],
            [49.291021610374, 120.00000000000001, -1.2864129142785607],
            [59.53756688141913, 120.00000000000001, -4.849784971755665],
            [72.36153858617234, 120.00000000000001, -9.064182600877873],
            [86.27011048012602, 120.0, -2.9930938910647393],
            [100.0, 120.0, 3.0],
        ],
    ];
    let net = net.map(|r| r.map(|[x, y, z]| CPoint::new(x, y, z, 1.0)).to_vec());
    let us = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let vs = [
        0.0,
        0.0,
        0.0,
        0.0,
        0.2984521010238685,
        0.2989209254788597,
        0.2993494738285431,
        0.6058103779023335,
        0.6099980318952098,
        0.6150083577638935,
        1.0,
        1.0,
        1.0,
        1.0,
    ];
    let patch = BSplineSurface::from_data(3, 9, 3, 3, 7, 13, &net, &us, &vs).expect("a patch");
    Surface::from(patch)
}

/// One side of [`waved`] moved all along and then the one beside it at its middle, both
/// Curvature: the surface is not creased along the first one's join, so the sheet is valid, of one
/// face and four edges. (With the join as the first extension wrote it, its rows mirrored one by
/// one turned there by 2 to 13 degrees, and each of these was refused.)
///
/// The areas are worked out apart from the kernel, on the mirrored rows themselves with the join
/// written plainly: the sheet out to the first side's offset (its points geodesics by Runge-Kutta
/// steps), and the strip one step of u wide, as long at the edge's middle as asked, down to the
/// geodesic the first side runs on along. Moved 16, that geodesic comes to the new side after 17.03,
/// where the surface's speed across it has fallen from 184 to 34, and it is singular 0.2 farther: the
/// neighbour is followed to the side and no farther.
#[test]
fn the_side_beside_one_moved_curvature_is_not_creased_along_its_join() {
    let (west, east) = ([0.0, 60.0, 0.0], [100.0, 60.0, 0.0]);
    let (near, far) = ([30.0, 0.0, 0.0], [30.0, 120.0, 10.0]);
    for (d, first, then, one_area, two_area) in [
        (5.0, west, far, 13369.151067, 14050.7206),
        (5.0, west, near, 13369.151067, 13952.3562),
        (5.0, east, far, 13377.714137, 14059.9492),
        (12.0, east, far, 14253.536841, 15913.9560),
        (16.0, east, far, 14769.499680, 16964.0568),
    ] {
        let what = format!("{d} {first:?} {then:?}");
        let mut k = Kernel::default();
        let nearest = |k: &Kernel, b: &Brep, [x, y, z]: [f64; 3]| -> EdgeId {
            let to = |e: &EdgeId| {
                crate::query::api_queries::edge_closest_point(k, b, *e, Point3::new(x, y, z))
                    .expect("a closest point")
                    .closest
                    .distance
            };
            *b.edge_list()
                .iter()
                .min_by(|a, b| to(a).total_cmp(&to(b)))
                .expect("an edge")
        };
        let how = Continuity::Curvature;
        let (b, f) = sheet_on(&mut k, waved(), 1e-6).expect("a sheet");
        let e = nearest(&k, &b, first);
        let all = Neighbours {
            all_carried: true,
            ..Neighbours::default()
        };
        let mut one = extend_trim_keeping_on_surface(&mut k, &b, f, e, d, how, all)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let a = area(&k, &mut one.brep, one.face);
        assert!((a - one_area).abs() < 1e-5 * one_area, "{what}: {a}");
        let e = nearest(&k, &one.brep, then);
        let beside = Neighbours::default();
        let two = extend_trim_at_middle_on_surface(&mut k, &one.brep, one.face, e, d, how, beside)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(!two.uniform, "{what}");
        let mut two = two.trim;
        assert_eq!(two.brep.edge_list().len(), 4, "{what}");
        let a = area(&k, &mut two.brep, two.face);
        assert!((a - two_area).abs() < 1e-4 * two_area, "{what}: {a}");
    }
}
