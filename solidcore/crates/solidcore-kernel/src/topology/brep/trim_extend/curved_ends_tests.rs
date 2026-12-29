//! Tests of a moved edge that ends square to itself at a rounded corner, or on its neighbour at
//! an inside one, on curved surfaces. Each sheet is drawn on its surface in lengths `[s, h]`: `s`
//! along the picked edge from its middle, `h` along the geodesics square to it, away from it into
//! the sheet. On the surfaces here those geodesics are rulings or meridians, so the edge moved out
//! by `d` is `h = -d` over the same `s`, and the area gained has a closed form.

use super::*;
use crate::geom::axis2_placement::Axis2Placement;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::primitive::api_curves::create_arc;
use crate::surface::cone::Cone;
use crate::surface::sphere::Sphere;
use crate::surface::torus::{Torus, TorusOptions};

const TOL: f64 = 1e-6;
const PI: f64 = core::f64::consts::PI;

/// A surface and the point `[s, h]` on it.
struct On {
    name: &'static str,
    surface: Surface,
    at: Box<dyn Fn(f64, f64) -> Point3>,
    /// The area between `h = -d` and `h = 0` over a length 1 of `h = 0`.
    strip: Box<dyn Fn(f64) -> f64>,
}

impl On {
    /// The curve through `path` (`[s, h]` at 0 to 1) on the surface: the cubic through 33 of its
    /// points with its own derivatives at the ends, within 1e-7 of it for the curves here.
    fn curve(&self, path: impl Fn(f64) -> [f64; 2]) -> Curve {
        self.through(32, path)
    }

    /// [`Self::curve`] through one more than `steps` points, for a longer path.
    fn through(&self, steps: i32, path: impl Fn(f64) -> [f64; 2]) -> Curve {
        let point = |t: f64| {
            let [s, h] = path(t);
            (self.at)(s, h)
        };
        let params: Vec<f64> = (0..=steps)
            .map(|i| f64::from(i) / f64::from(steps))
            .collect();
        let points: Vec<Point3> = params.iter().map(|&t| point(t)).collect();
        let along = |t: f64| (point(t + 1e-5) - point(t - 1e-5)) * 5e4;
        Curve::from(
            BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::ChordLength,
                3,
                3,
                &points,
                &[along(0.0), along(1.0)],
                None,
                false,
                Some(&params),
            )
            .expect("a curve on the surface"),
        )
    }

    fn line(&self, a: [f64; 2], b: [f64; 2]) -> Curve {
        self.curve(move |t| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
    }

    /// The arc of radius `r` about `c` from angle `from` to `to`, in quarter turns.
    fn arc(&self, c: [f64; 2], r: f64, from: f64, to: f64) -> Curve {
        self.curve(move |t| {
            let a = 0.5 * PI * (from + (to - from) * t);
            [c[0] + r * det::cos(a), c[1] + r * det::sin(a)]
        })
    }

    /// The face inside `outline`, whose curves run round it counter-clockwise in `[s, h]`.
    fn face(&self, k: &mut Kernel, outline: Vec<Curve>) -> (Brep, FaceId) {
        let domain = self.surface.natural_uv_domain_with_nurb(k).expect("a box");
        let (o, s, h) = (
            (self.at)(0.0, 1.0),
            (self.at)(1e-3, 1.0),
            (self.at)(0.0, 1.001),
        );
        let normal = normal_at(k, &self.surface, &domain, o).expect("a normal");
        let along = (s - o).cross(h - o).dot(normal) > 0.0;
        let mut curves: Vec<NewCurve> = outline
            .into_iter()
            .map(|curve| NewCurve {
                from: None,
                curve,
                orientation: if along {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
            })
            .collect();
        if !along {
            curves.reverse();
        }
        let g = Grown {
            surface: self.surface.clone(),
            domain,
            counts: vec![curves.len()],
            curves,
            run_on: Vec::new(),
            tol: TOL,
        };
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).expect("a body");
        b.set_tolerance(TOL);
        let built = build_into(k, &mut b, g).expect("a face");
        let check = check_brep_with_keys(k, &mut b, CheckLevel::Level2, &notify_ref);
        assert!(check.expect("checked").is_valid(), "{}", self.name);
        (b, built.face)
    }

    /// The edge of `b` through `[s, h]`.
    fn edge(&self, k: &Kernel, b: &Brep, s: f64, h: f64) -> EdgeId {
        let p = (self.at)(s, h);
        *b.edge_list()
            .iter()
            .find(|&&e| crate::topology::brep::side_extend::on_edge(k, b, e, p, 1e-5))
            .unwrap_or_else(|| panic!("{}: no edge at {s}, {h}", self.name))
    }

    /// `b` has a vertex at each of `points`, within 1e-5.
    fn assert_corners(&self, b: &Brep, points: &[[f64; 2]]) {
        for [s, h] in points {
            let p = (self.at)(*s, *h);
            let near = |v| (b.vertex(v).expect("vertex").point - p).length() < 1e-5;
            assert!(
                b.vertex_list().iter().any(|&v| near(v)),
                "{}: no corner at {s}, {h}",
                self.name
            );
        }
    }
}

/// On a circle about z, the arc of radius `r` at height `z` from `s0` to `s1`, `s` measured along
/// it from the y axis.
fn circle(r: f64, z: f64, s0: f64, s1: f64) -> Curve {
    let deg = |s: f64| 90.0 + (s / r).to_degrees();
    Curve::from(create_arc(Point3::new(0.0, 0.0, z), r, deg(s0), deg(s1)).expect("arc"))
}

fn as_spline(k: &Kernel, s: &Surface) -> Surface {
    let form = crate::blend::fillet_section::station::as_b_spline(k, s);
    Surface::from(form.expect("a net").expect("a net").into_owned())
}

fn frame() -> Axis2Placement {
    Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y)
}

/// The half cylinder of radius 20 about z over y > 0, from z = 0 to 30, or its B-spline form.
/// Unrolled it is a plane: `h` is z less `z0`, and a strip `d` wide has the area `d` a length.
fn cylinder(k: &Kernel, z0: f64, spline: bool) -> On {
    let mut c = Cone::create_canonical(k, &frame(), 20.0, 20.0, 30.0, false, false).expect("cone");
    c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 30.0))
        .expect("half of it");
    let s = Surface::from(c);
    On {
        name: if spline {
            "spline cylinder"
        } else {
            "cylinder"
        },
        surface: if spline { as_spline(k, &s) } else { s },
        at: Box::new(move |s, h| {
            let (sin, cos) = det::sin_cos(0.5 * PI + s / 20.0);
            Point3::new(20.0 * cos, 20.0 * sin, z0 + h)
        }),
        strip: Box::new(|d| d),
    }
}

/// The torus of radii 20 and 10 about z, the outside of it over y > 0, or its B-spline form. The
/// picked edge runs along its outer equator, of radius 30, `h` up its meridians, so a strip has
/// the area `int_0^d` (20 + 10 cos(t / 10)) / 30 dt = (20 d + 100 sin(d / 10)) / 30 a length.
fn torus(k: &Kernel, spline: bool) -> On {
    let part = Extent2d::from_bounds(0.0, -90.0, 180.0, 90.0);
    let options = TorusOptions::default();
    let t = Torus::create_canonical(k, &frame(), 20.0, 10.0, options, Some(&part));
    let s = Surface::from(t.expect("torus"));
    On {
        name: if spline { "spline torus" } else { "torus" },
        surface: if spline { as_spline(k, &s) } else { s },
        at: Box::new(|s, h| {
            let (sin, cos) = det::sin_cos(0.5 * PI + s / 30.0);
            let r = 20.0 + 10.0 * det::cos(h / 10.0);
            Point3::new(r * cos, r * sin, 10.0 * det::sin(h / 10.0))
        }),
        strip: Box::new(|d| (20.0 * d + 100.0 * det::sin(d / 10.0)) / 30.0),
    }
}

/// The sphere of radius 20, the picked edge on its equator, `h` up its meridians: a strip has the
/// area 20 sin(d / 20) a length.
fn sphere(k: &Kernel) -> On {
    On {
        name: "sphere",
        surface: Surface::from(Sphere::create_canonical(k, &frame(), 20.0).expect("sphere")),
        at: Box::new(|s, h| {
            let (sin, cos) = det::sin_cos(0.5 * PI + s / 20.0);
            let r = 20.0 * det::cos(h / 20.0);
            Point3::new(r * cos, r * sin, 20.0 * det::sin(h / 20.0))
        }),
        strip: Box::new(|d| 20.0 * det::sin(d / 20.0)),
    }
}

/// The cone of radius 20 at z = 0 and 10 at z = 20, the picked edge the circle of radius 18 at
/// z = 4, `up` (1 or -1) the way of `h` along its rulings (down it, the sheet is flipped over in
/// `s` too). The rulings meet at 18 sqrt 5 from that circle, so a strip a length 1 of it across is
/// `d + up d^2 / (36 sqrt 5)`: unrolled it is a ring's.
fn cone(k: &Kernel, up: f64) -> On {
    let c = Cone::create_canonical(k, &frame(), 20.0, 10.0, 20.0, false, false).expect("cone");
    On {
        name: "cone",
        surface: Surface::from(c),
        at: Box::new(move |s, h| {
            let (sin, cos) = det::sin_cos(0.5 * PI + up * s / 18.0);
            let z = 4.0 + up * h * 2.0 / 5f64.sqrt();
            let r = 20.0 - 0.5 * z;
            Point3::new(r * cos, r * sin, z)
        }),
        strip: Box::new(move |d| d + up * d * d / (36.0 * 5f64.sqrt())),
    }
}

fn every(k: &Kernel) -> Vec<On> {
    vec![
        cylinder(k, 0.0, false),
        cylinder(k, 0.0, true),
        cone(k, 1.0),
        sphere(k),
        torus(k, false),
        torus(k, true),
    ]
}

/// The picked edge of [`every`]'s sheets, `h` = 0 from `s` = -7 to 7.
fn picked(on: &On) -> Curve {
    let p = (on.at)(0.0, 0.0);
    circle(p.y, p.z, -7.0, 7.0)
}

/// The sheet over [`picked`] up to `h` = 10, its lower corners rounded at 3 where `round` (the
/// start's and the end's) says and square where not.
fn rounded(on: &On, round: [bool; 2]) -> Vec<Curve> {
    let mut outline = vec![picked(on)];
    let (mut right, mut left) = ([7.0, 0.0], [-7.0, 0.0]);
    if round[1] {
        outline.push(on.arc([7.0, 3.0], 3.0, -1.0, 0.0));
        right = [10.0, 3.0];
    }
    outline.push(on.line(right, [right[0], 10.0]));
    if round[0] {
        left = [-10.0, 3.0];
    }
    outline.push(on.line([right[0], 10.0], [left[0], 10.0]));
    outline.push(on.line([left[0], 10.0], left));
    if round[0] {
        outline.push(on.arc([-7.0, 3.0], 3.0, 2.0, 3.0));
    }
    outline
}

fn area(k: &Kernel, b: &mut Brep, f: FaceId) -> f64 {
    crate::mass::integrator::properties::face_area(k, b, f, 1e-10).expect("area")
}

/// `out` has `gain` more area than `b` (each edge within the tolerance of where it should be, some
/// 50 long: 1e-4), `edges` edges and `added` of them neither old nor moved.
fn assert_grown(
    k: &Kernel,
    what: &str,
    (b, f): (&mut Brep, FaceId),
    out: &mut TrimExtension,
    gain: f64,
    [edges, added]: [usize; 2],
) {
    let got = area(k, &mut out.brep, out.face) - area(k, b, f);
    assert!((got - gain).abs() < 1e-4, "{what}: {got}, not {gain}");
    assert_eq!(
        [out.brep.edge_list().len(), out.added.len()],
        [edges, added],
        "{what}"
    );
}

/// Between two rounded corners the edge moves out square to itself on every kind of surface, its
/// rounds kept: two sides more, and the strip `d` wide under it. The cylinder's edge is its
/// surface's own border, so the surface is continued under it.
#[test]
fn a_side_between_rounded_corners_ends_square() {
    let mut k = Kernel::default();
    for on in every(&k) {
        let (mut b, f) = on.face(&mut k, rounded(&on, [true, true]));
        let e = on.edge(&k, &b, 0.0, 0.0);
        for (d, how) in [
            (0.05, Continuity::Natural),
            (2.0, Continuity::Natural),
            (2.0, Continuity::Tangent),
            (2.0, Continuity::Curvature),
        ] {
            let what = format!("{} {d} {how:?}", on.name);
            let mut out = extend_trim_on_surface(&mut k, &b, f, e, d, how)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let gain = 14.0 * (on.strip)(d);
            assert_grown(&k, &what, (&mut b, f), &mut out, gain, [8, 2]);
            on.assert_corners(
                &out.brep,
                &[
                    [-7.0, 0.0],
                    [7.0, 0.0],
                    [-7.0, -d],
                    [7.0, -d],
                    [10.0, 3.0],
                    [-10.0, 3.0],
                ],
            );
            on.edge(&k, &out.brep, 0.0, -d);
        }
    }
}

/// With one corner square its side is carried on to the moved edge as before, the other end is
/// square: the same strip. The square corner's side is a ruling, lengthened, on the cylinder and
/// the cone; on the others it is kept and its carried piece added.
#[test]
fn each_end_of_a_side_goes_by_its_own_corner() {
    let mut k = Kernel::default();
    for on in every(&k) {
        for round in [[true, false], [false, true]] {
            let (mut b, f) = on.face(&mut k, rounded(&on, round));
            let e = on.edge(&k, &b, 0.0, 0.0);
            let what = format!("{} {round:?}", on.name);
            let mut out = extend_trim_on_surface(&mut k, &b, f, e, 2.0, Continuity::Natural)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let ruled = on.name.contains("cylinder") || on.name == "cone";
            let counts = if ruled { [6, 1] } else { [7, 2] };
            let gain = 14.0 * (on.strip)(2.0);
            assert_grown(&k, &what, (&mut b, f), &mut out, gain, counts);
            on.assert_corners(&out.brep, &[[-7.0, -2.0], [7.0, -2.0]]);
        }
    }
}

/// On the unrolled cylinder an edge that is an arc of radius 20 over 0.6 rad, curving into the
/// sheet or out of it, tangent to its rounds: moved out 2 its strip is a ring's,
/// 0.3 (20^2 - 18^2) or 0.3 (22^2 - 20^2). Its ends move square to it, to
/// 18 or 22 from the arc's centre.
#[test]
fn a_curved_side_between_rounded_corners_ends_square() {
    let mut k = Kernel::default();
    let on = cylinder(&k, 10.0, false);
    let half = 0.3 / (0.5 * PI); // in quarter turns
    let (sin, cos) = det::sin_cos(0.3);
    for (sag, moved) in [(1.0, 18.0), (-1.0, 22.0)] {
        // the arc's centre, below the sheet when it curves in, and the rounds' about its ends
        let c = [0.0, -20.0 * sag * cos];
        let edge = on.arc(c, 20.0, sag * (1.0 + half), sag * (1.0 - half));
        let r = 20.0 + sag * 3.0;
        let q = [r * sin, c[1] + sag * r * cos];
        let from = -1.0 - sag * half;
        let outline = vec![
            edge,
            on.arc(q, 3.0, from, 0.0),
            on.line([q[0] + 3.0, q[1]], [q[0] + 3.0, 12.0]),
            on.line([q[0] + 3.0, 12.0], [-q[0] - 3.0, 12.0]),
            on.line([-q[0] - 3.0, 12.0], [-q[0] - 3.0, q[1]]),
            on.arc([-q[0], q[1]], 3.0, 2.0, 2.0 + (0.0 - from)),
        ];
        let (mut b, f) = on.face(&mut k, outline);
        let e = on.edge(&k, &b, 0.0, c[1] + sag * 20.0);
        let mut out = extend_trim_on_surface(&mut k, &b, f, e, 2.0, Continuity::Natural)
            .unwrap_or_else(|e| panic!("{sag}: {e:?}"));
        let gain = 0.3 * (400.0 - moved * moved) * sag;
        let what = format!("sag {sag}");
        assert_grown(&k, &what, (&mut b, f), &mut out, gain, [8, 2]);
        let end = [moved * sin, c[1] + sag * moved * cos];
        on.assert_corners(&out.brep, &[end, [-end[0], end[1]]]);
        on.edge(&k, &out.brep, 0.0, c[1] + sag * moved);
    }
}

/// A step's edge, `h` = 0 from `s` = `corner` to 10, beside a wall that runs down from its start to
/// (`foot`, -`depth`) and on to the left along `h` = -`depth`, the sheet over both.
fn stepped(on: &On, corner: f64, foot: f64, depth: f64) -> Vec<Curve> {
    let p = (on.at)(0.0, 0.0);
    vec![
        on.line([-10.0, -depth], [foot, -depth]),
        on.line([foot, -depth], [corner, 0.0]),
        circle(p.y, p.z, corner, 10.0),
        on.line([10.0, 0.0], [10.0, 8.0]),
        on.line([10.0, 8.0], [-10.0, 8.0]),
        on.line([-10.0, 8.0], [-10.0, -depth]),
    ]
}

/// At an inside corner the step's edge moved down 2 ends on the wall, cut back to there: straight
/// below the corner, 1 past the moved edge's own end where the wall leans away (it runs on to it by
/// one more edge, told as part of it) or 1 inside it where the wall leans under: 20, 21 and 19 more, the wall leaning
/// 1 in 2. A wall only 0.0005 past the end there, nearer than the intersector tells apart, is met
/// the same way: 20.0005 more. 6 down the straight wall is gone, 60 more; 7 down is past it.
#[test]
fn a_side_at_an_inside_corner_ends_on_its_neighbour() {
    let mut k = Kernel::default();
    for spline in [false, true] {
        let on = cylinder(&k, 10.0, spline);
        for (foot, gain, counts) in [
            (0.0, 20.0, [6, 0]),
            (-3.0, 21.0, [7, 1]),
            (3.0, 19.0, [6, 0]),
            (-0.0015, 20.0005, [7, 1]),
        ] {
            let (mut b, f) = on.face(&mut k, stepped(&on, 0.0, foot, 6.0));
            let e = on.edge(&k, &b, 5.0, 0.0);
            let what = format!("{} {foot}", on.name);
            let mut out = extend_trim_on_surface(&mut k, &b, f, e, 2.0, Continuity::Natural)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_grown(&k, &what, (&mut b, f), &mut out, gain, counts);
            assert_eq!(out.run_on, out.added, "{what}");
            on.assert_corners(&out.brep, &[[foot / 3.0, -2.0], [foot, -6.0], [10.0, -2.0]]);
        }
        let (mut b, f) = on.face(&mut k, stepped(&on, 0.0, 0.0, 6.0));
        let e = on.edge(&k, &b, 5.0, 0.0);
        let mut out = extend_trim_on_surface(&mut k, &b, f, e, 6.0, Continuity::Natural)
            .unwrap_or_else(|e| panic!("{}: {e:?}", on.name));
        assert_grown(&k, on.name, (&mut b, f), &mut out, 60.0, [5, 0]);
        assert!(matches!(
            extend_trim_on_surface(&mut k, &b, f, e, 7.0, Continuity::Natural),
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::CrossesOutline,
                ..
            })
        ));
    }
}

/// The same step, 3 deep, on the other surfaces, its wall a ruling or a meridian: moved 2 the strip
/// is 10 long. On the cone, whose strip widens downwards, from a corner at `s` = 1 with the wall
/// leaning away 0.1 a length: 9 long and, with R = 18 sqrt 5 the circle's distance from the apex,
/// `int_0^2` 0.1 t (R + t) / R dt = 0.2 + 0.8 / (3 R) more beside it (the moved edge runs on 0.2
/// straight on the unrolled cone, 0.2^3 / (6 R) from that).
#[test]
fn a_side_at_an_inside_corner_ends_on_its_neighbour_on_every_surface() {
    let mut k = Kernel::default();
    for on in [cone(&k, 1.0), sphere(&k), torus(&k, false), torus(&k, true)] {
        let (mut b, f) = on.face(&mut k, stepped(&on, 0.0, 0.0, 3.0));
        let e = on.edge(&k, &b, 5.0, 0.0);
        let mut out = extend_trim_on_surface(&mut k, &b, f, e, 2.0, Continuity::Natural)
            .unwrap_or_else(|e| panic!("{}: {e:?}", on.name));
        let counts = if on.name == "cone" { [6, 0] } else { [7, 1] };
        let gain = 10.0 * (on.strip)(2.0);
        assert_grown(&k, on.name, (&mut b, f), &mut out, gain, counts);
        // (what is added carries the side at s = 10 on, not the moved edge)
        assert!(out.run_on.is_empty(), "{}", on.name);
        on.assert_corners(&out.brep, &[[0.0, -2.0], [0.0, -3.0], [10.0, -2.0]]);
    }
    let on = cone(&k, 1.0);
    let (mut b, f) = on.face(&mut k, stepped(&on, 1.0, 0.7, 3.0));
    let e = on.edge(&k, &b, 5.0, 0.0);
    let mut out = extend_trim_on_surface(&mut k, &b, f, e, 2.0, Continuity::Natural)
        .unwrap_or_else(|e| panic!("a leaning wall: {e:?}"));
    let gain = 9.0 * (on.strip)(2.0) + 0.2 + 0.8 / (54.0 * 5f64.sqrt());
    assert_grown(&k, "a leaning wall", (&mut b, f), &mut out, gain, [7, 1]);
}

/// A step whose top bulges, on the unrolled cylinder the arc (22, 10)-(2, 10) of radius 50 / 3 about
/// (12, -10 / 3), beside a wall that climbs from (2, 10) along (-0.96, 0.28) to (-22, 17). Moved out 5
/// the arc has the radius 65 / 3 and ends at (-1, 14), from where it runs on straight, along
/// (-0.8, -0.6), to the wall at (-4, 11.75): the edge that carries it on is told as part of it, at
/// either end of the edge (the sheet mirrored). At s = 22 it meets the side there, carried up, at
/// `y = -10 / 3 + sqrt((65 / 3)^2 - 10^2)`. The gain is the arc's sector between its old end at the
/// wall, `pi - a` from the s axis with `a = atan(4 / 3)`, and that side's, `acos(6 / 13)`, and the
/// triangle (12, -10 / 3), (22, 10), (22, y) under it, less the old arc's sector, and the triangle
/// beside the wall, 5 by 3.75 / 2.
#[test]
fn what_carries_a_curved_side_on_to_its_neighbour_is_told_as_part_of_it() {
    type Path = Box<dyn Fn(f64) -> [f64; 2]>;
    let mut k = Kernel::default();
    let a = det::atan2(4.0, 3.0);
    let (old, new) = (50.0 / 3.0, 65.0 / 3.0);
    let y = (new * new - 100.0_f64).sqrt() - 10.0 / 3.0;
    let gain = 0.5 * new * new * (PI - a - det::acos(6.0 / 13.0))
        - 0.5 * old * old * (PI - 2.0 * a)
        + 5.0 * (y - 10.0)
        + 9.375;
    let line = |p: [f64; 2], q: [f64; 2]| -> Path {
        Box::new(move |t| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
    };
    let outline: [Path; 5] = [
        line([-22.0, 0.0], [22.0, 0.0]),
        line([22.0, 0.0], [22.0, 10.0]),
        Box::new(move |t| {
            let (sin, cos) = det::sin_cos(a + (PI - 2.0 * a) * t);
            [12.0 + old * cos, old * sin - 10.0 / 3.0]
        }),
        line([2.0, 10.0], [-22.0, 17.0]),
        line([-22.0, 17.0], [-22.0, 0.0]),
    ];
    for spline in [false, true] {
        let on = cylinder(&k, 2.0, spline);
        for mirrored in [false, true] {
            let side = if mirrored { -1.0 } else { 1.0 };
            let curves = if mirrored {
                let back = outline.iter().rev().map(|path| {
                    on.through(64, |t| {
                        let [s, h] = path(1.0 - t);
                        [-s, h]
                    })
                });
                back.collect()
            } else {
                outline.iter().map(|path| on.through(64, path)).collect()
            };
            let (mut b, f) = on.face(&mut k, curves);
            let e = on.edge(&k, &b, side * 12.0, 40.0 / 3.0);
            let what = format!("{} mirrored {mirrored}", on.name);
            let mut out = extend_trim_on_surface(&mut k, &b, f, e, 5.0, Continuity::Natural)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_grown(&k, &what, (&mut b, f), &mut out, gain, [6, 1]);
            on.assert_corners(
                &out.brep,
                &[[-side, 14.0], [side * -4.0, 11.75], [side * 22.0, y]],
            );
            assert_eq!(out.run_on, [on.edge(&k, &out.brep, side * -2.5, 12.875)]);
            assert_eq!(out.run_on, out.added, "{what}");
        }
    }
}

/// The step's inside corner filled at radius 4 about (4, -4): the edge from (4, 0) runs into the
/// fill, which curves down and out. Moved down 1 it runs on to the fill at s = 4 - sqrt(4^2 - 3^2),
/// gaining 6 beside the fill and, over it,
/// `int_3^4` sqrt(16 - y^2) dy = 4 pi - 1.5 sqrt 7 - 8 asin(3/4).
#[test]
fn a_side_ends_on_a_neighbour_that_curves_outward() {
    let mut k = Kernel::default();
    let on = cylinder(&k, 10.0, false);
    let outline = vec![
        circle(20.0, 4.0, -10.0, 0.0),
        on.line([0.0, -6.0], [0.0, -4.0]),
        on.arc([4.0, -4.0], 4.0, 2.0, 1.0),
        circle(20.0, 10.0, 4.0, 10.0),
        on.line([10.0, 0.0], [10.0, 8.0]),
        on.line([10.0, 8.0], [-10.0, 8.0]),
        on.line([-10.0, 8.0], [-10.0, -6.0]),
    ];
    let (mut b, f) = on.face(&mut k, outline);
    let e = on.edge(&k, &b, 7.0, 0.0);
    let mut out = extend_trim_on_surface(&mut k, &b, f, e, 1.0, Continuity::Natural)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let root = 7f64.sqrt();
    let gain = 6.0 + 4.0 * PI - 1.5 * root - 8.0 * det::asin(0.75);
    assert_grown(&k, "a filled step", (&mut b, f), &mut out, gain, [8, 1]);
    on.assert_corners(&out.brep, &[[4.0 - root, -1.0], [10.0, -1.0]]);
}

/// The cone's edge drawn in two at its middle, moved up towards the apex: it curves outward there
/// and its other half runs on with the same bend, which is no corner. Each half moves out 2 with a
/// square end at the middle, half the strip of 14 each, and the second takes the first's end away:
/// the outline of the whole edge moved, its four other corners square, its sides rulings.
#[test]
fn an_edge_drawn_in_two_extends_half_by_half() {
    let mut k = Kernel::default();
    let on = cone(&k, -1.0);
    let half = |s0: f64, s1: f64| {
        // `s` runs the other way round the cone here
        let mut c = circle(18.0, 4.0, -s1, -s0);
        let whole = c.natural_interval();
        c.reverse_parameterization(&k, &whole).expect("reversed");
        c
    };
    let outline = vec![
        half(-7.0, 0.0),
        half(0.0, 7.0),
        on.line([7.0, 0.0], [7.0, 4.0]),
        on.line([7.0, 4.0], [-7.0, 4.0]),
        on.line([-7.0, 4.0], [-7.0, 0.0]),
    ];
    let (mut b, f) = on.face(&mut k, outline);
    let e = on.edge(&k, &b, 3.5, 0.0);
    let gain = 7.0 * (on.strip)(2.0);
    let mut one = extend_trim_on_surface(&mut k, &b, f, e, 2.0, Continuity::Natural)
        .unwrap_or_else(|e| panic!("one half: {e:?}"));
    assert_grown(&k, "one half", (&mut b, f), &mut one, gain, [6, 1]);
    let e = on.edge(&k, &one.brep, -3.5, 0.0);
    let mut two = extend_trim_on_surface(&mut k, &one.brep, one.face, e, 2.0, Continuity::Natural)
        .unwrap_or_else(|e| panic!("both: {e:?}"));
    assert_grown(&k, "both", (&mut b, f), &mut two, 2.0 * gain, [5, 0]);
    on.assert_corners(&two.brep, &[[-7.0, -2.0], [0.0, -2.0], [7.0, -2.0]]);
}

/// What is asked only where both neighbours carried on meet the moved edge refuses a rounded
/// corner as it always did; so does either for a side that leans out too flat to be found,
/// 1 in 5 (it meets the edge moved 1 after 5.1, past [`REACH`]).
#[test]
fn a_neighbour_never_met_is_refused_as_before() {
    let mut k = Kernel::default();
    let on = cylinder(&k, 10.0, false);
    let never = |r: Result<TrimExtension>| match r {
        Err(SolidError::Unsupported { reason, .. }) => assert!(reason.contains("never meets")),
        other => panic!("{:?}", other.map(|_| ())),
    };
    let (b, f) = on.face(&mut k, rounded(&on, [true, true]));
    let e = on.edge(&k, &b, 0.0, 0.0);
    let how = Continuity::Natural;
    never(extend_trim_carried_on_surface(&mut k, &b, f, e, 1.0, how));
    // (the edge between them moves away from the sheet, whose sides close in on it)
    let flat = vec![
        picked(&on),
        on.line([7.0, 0.0], [-3.0, 2.0]),
        on.line([-3.0, 2.0], [-7.0, 2.0]),
        on.line([-7.0, 2.0], [-7.0, 0.0]),
    ];
    let (b, f) = on.face(&mut k, flat);
    let e = on.edge(&k, &b, 0.0, 0.0);
    never(extend_trim_on_surface(&mut k, &b, f, e, 1.0, how));
}

/// The cone's circle of radius 18 with a piece 2 long running straight on from one of its ends, as
/// an extension of the side beside it leaves: unrolled, where the circle has the radius
/// R = 18 sqrt 5, the tangent there, whose point `t` along is `sqrt(R^2 + t^2)` from the apex at
/// the angle `atan(t / R)`. That piece is no rounded corner but the rest of the side. Ending the
/// moved circle square there would leave it behind as a step, so it is refused, as it was, whether
/// the circle curves into the sheet or out of it, and at either end.
#[test]
fn a_side_that_runs_straight_on_is_refused_not_stepped() {
    let mut k = Kernel::default();
    let r = 18.0 * 5f64.sqrt();
    for up in [1.0, -1.0] {
        let on = cone(&k, up);
        for left in [false, true] {
            let end = if left { -1.0 } else { 1.0 };
            // from the circle's end on
            let past = move |t: f64| {
                let h = up * (r - det::hypot(r, t));
                [end * (7.0 + r * det::atan(t / r)), h]
            };
            let tip = past(2.0);
            let mut edge = circle(18.0, 4.0, -7.0, 7.0);
            if up < 0.0 {
                // `s` runs the other way round the cone here
                let whole = edge.natural_interval();
                edge.reverse_parameterization(&k, &whole).expect("reversed");
            }
            let mut outline = vec![edge];
            if left {
                outline.push(on.line([7.0, 0.0], [7.0, 4.0]));
                outline.push(on.line([7.0, 4.0], [tip[0], 4.0]));
                outline.push(on.line([tip[0], 4.0], tip));
                outline.push(on.curve(move |t| past(2.0 * (1.0 - t))));
            } else {
                outline.push(on.curve(move |t| past(2.0 * t)));
                outline.push(on.line(tip, [tip[0], 4.0]));
                outline.push(on.line([tip[0], 4.0], [-7.0, 4.0]));
                outline.push(on.line([-7.0, 4.0], [-7.0, 0.0]));
            }
            let (b, f) = on.face(&mut k, outline);
            let e = on.edge(&k, &b, 0.0, 0.0);
            match extend_trim_on_surface(&mut k, &b, f, e, 2.0, Continuity::Natural) {
                Err(SolidError::Unsupported { reason, .. }) => {
                    assert!(reason.contains("never meets"), "{up} {left}: {reason}");
                }
                other => panic!("{up} {left}: {:?}", other.map(|_| ())),
            }
        }
    }
}
