use super::*;
use crate::surface::surface::p2::base_global_surface_intersect;
use crate::surface::surface::Surface;
use crate::surface::torus::TorusOptions;

const TOL: f64 = 1e-5;

/// A frame off the coordinate axes: the torus's centre and its sweep's 0 and 90 degree
/// directions.
fn frame() -> [Vec3; 3] {
    let x = Vec3::new(2.0, -1.0, 2.0) / 3.0;
    let y = Vec3::new(2.0, 2.0, -1.0) / 3.0;
    [Vec3::new(3.0, -7.0, 11.0), x, y]
}

/// How a pair is made: the torus's sweep and tube angles, the cylinder's from the radial
/// direction towards the torus's axis and its heights from the rim, and which way each is
/// stored.
#[derive(Clone, Copy, Debug)]
struct Pair {
    sweep: [f64; 2],
    tube: [f64; 2],
    turn: [f64; 2],
    heights: [f64; 2],
    /// The rim's sweep angle on the torus.
    at: f64,
    /// The cylinder's axis runs against the sweep.
    against: bool,
    swap: [bool; 2],
    inside_out: [bool; 2],
    /// Added to the cylinder's radius, to its axis's distance from the torus's, and (radians)
    /// to its axis's angle.
    off: [f64; 3],
}

const RING: f64 = 6.0;
const TUBE: f64 = 2.0;

impl Pair {
    /// The outer half of a ring against the half tube that carries on from its end.
    const HALVES: Self = Self {
        sweep: [0.0, 180.0],
        tube: [-90.0, 90.0],
        turn: [-90.0, 90.0],
        heights: [0.0, 5.0],
        at: 180.0,
        against: false,
        swap: [false; 2],
        inside_out: [false; 2],
        off: [0.0; 3],
    };

    fn make(&self, k: &Kernel) -> (Torus, Cone) {
        let [o, x, y] = frame();
        let mut t = Torus::new(
            k,
            o,
            x,
            y,
            Extent2d::from_bounds(self.sweep[0], self.tube[0], self.sweep[1], self.tube[1]),
            RING,
            TUBE,
            TorusOptions {
                swap_uv: self.swap[0],
                inside_out: self.inside_out[0],
                circle_nurb: None,
            },
        )
        .unwrap();
        t.make_nurb(k).unwrap();
        let (sin, cos) = (
            det::sin(self.at.to_radians()),
            det::cos(self.at.to_radians()),
        );
        let (radial, along, up) = (x * cos + y * sin, y * cos - x * sin, x.cross(y));
        let axis = if self.against { along * -1.0 } else { along };
        let axis = axis * det::cos(self.off[2]) + radial * det::sin(self.off[2]);
        // the cylinder's own angles start at 0, at the end of `turn` they run on from:
        // radial × up is against the sweep
        let from = self.turn[usize::from(!self.against)].to_radians();
        let zero = radial * det::cos(from) + up * det::sin(from);
        let zero = zero - axis * zero.dot(axis);
        let zero = zero / zero.length();
        let mut c = Cone::new_cylinder_bounded(
            o + radial * (RING + self.off[1]) + axis * self.heights[0],
            zero,
            axis.cross(zero),
            TUBE + self.off[0],
            0.0,
            self.turn[1] - self.turn[0],
            self.heights[1] - self.heights[0],
            self.swap[1],
            self.inside_out[1],
            false,
        );
        c.make_nurb(k).unwrap();
        (t, c)
    }

    /// The intersection as every caller asks for it, the ring first or the tube.
    fn meet(&self, k: &Kernel, tube_first: bool) -> SurfaceIntersection {
        let (t, c) = self.surfaces(k);
        let (a, b) = if tube_first { (&c, &t) } else { (&t, &c) };
        a.0.global_surface_intersect(k, &a.1, &b.0, &b.1, [true; 2], Some(TOL), None)
            .unwrap()
    }

    fn surfaces(&self, k: &Kernel) -> ((Surface, Extent2d), (Surface, Extent2d)) {
        let (t, c) = self.make(k);
        let with_domain = |s: Surface| {
            let d = s.natural_uv_domain_with_nurb(k).unwrap();
            (s, d)
        };
        (with_domain(Surface::from(t)), with_domain(Surface::from(c)))
    }

    /// What the general intersector gives.
    fn marched(&self, k: &Kernel) -> SurfaceIntersection {
        let ((t, dt), (c, dc)) = self.surfaces(k);
        base_global_surface_intersect(k, &t, &dt, &c, &dc, [true; 2], Some(TOL), None).unwrap()
    }
}

fn points(k: &Kernel, c: &Curve) -> Vec<Point3> {
    let ivl = c.natural_interval();
    (0..=64)
        .map(|i| {
            c.evaluate_point(k, ivl.min() + ivl.length() * f64::from(i) / 64.0)
                .unwrap()
        })
        .collect()
}

fn length(k: &Kernel, c: &Curve) -> f64 {
    points(k, c).windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn describe(k: &Kernel, out: &SurfaceIntersection) -> Vec<String> {
    out.curves_3d
        .iter()
        .zip(&out.curve_types)
        .map(|(c, t)| format!("{t:?} {:.3}", length(k, c)))
        .collect()
}

/// The pairs and the stretches of the rim they share, as tube angles: read off the two tube
/// ranges by hand.
fn pairs() -> Vec<(&'static str, Pair, Vec<[f64; 2]>)> {
    let h = Pair::HALVES;
    let (inner, whole) = ([90.0, 270.0], [0.0, 360.0]);
    let past = [-3.0, 5.0];
    vec![
        ("halves end to end", h, vec![[-90.0, 90.0]]),
        (
            "halves end to end, axes opposed",
            Pair {
                against: true,
                at: 0.0,
                ..h
            },
            vec![[-90.0, 90.0]],
        ),
        (
            "inner halves",
            Pair {
                tube: inner,
                turn: inner,
                ..h
            },
            vec![inner],
        ),
        (
            "outer half of a tube on a half ring",
            Pair { tube: whole, ..h },
            vec![[0.0, 90.0], [270.0, 360.0]],
        ),
        (
            "outer half of a tube on a ring",
            Pair {
                tube: whole,
                sweep: whole,
                at: 75.0,
                heights: past,
                ..h
            },
            vec![[0.0, 90.0], [270.0, 360.0]],
        ),
        (
            "a tube on the inner half of a ring",
            Pair {
                tube: inner,
                turn: whole,
                heights: past,
                at: 100.0,
                ..h
            },
            vec![inner],
        ),
        (
            "part of each",
            Pair {
                tube: [0.0, 90.0],
                turn: [30.0, 210.0],
                ..h
            },
            vec![[30.0, 90.0]],
        ),
        (
            "a tube going on from a bend",
            Pair {
                tube: whole,
                turn: whole,
                ..h
            },
            vec![whole],
        ),
        (
            "a tube going on from a bend, seams apart",
            Pair {
                tube: whole,
                turn: [100.0, 460.0],
                ..h
            },
            vec![[0.0, 100.0], [100.0, 360.0]],
        ),
    ]
}

/// Each way of storing a pair.
const STORED: [([bool; 2], [bool; 2]); 3] = [
    ([false; 2], [false; 2]),
    ([true, false], [false, true]),
    ([false, true], [true, false]),
];

/// The rim comes as circle arcs over the stretches both domains hold, `Tangent`, in either
/// order of the surfaces, however they are stored, and is what the general intersector marches
/// along where it finds the contact. Where the two only meet end to end it finds it for some
/// ways of storing them and not for others.
#[test]
fn a_ring_and_its_tube_meet_in_the_arcs_both_hold() {
    let k = Kernel::default();
    let [o, x, y] = frame();
    let up = x.cross(y);
    let mut failures = Vec::new();
    let mut agreed = 0;
    for (name, pair, want) in pairs() {
        let at = pair.at.to_radians();
        let radial = x * det::cos(at) + y * det::sin(at);
        let centre = o + radial * RING;
        for (swap, inside_out) in STORED {
            let pair = Pair {
                swap,
                inside_out,
                ..pair
            };
            let name = format!("{name}, {swap:?} {inside_out:?}");
            for (order, out) in [
                ("ring", pair.meet(&k, false)),
                ("tube", pair.meet(&k, true)),
            ] {
                if out.curves_3d.len() != want.len()
                    || out.curve_types != vec![TsectCurveType::Tangent; want.len()]
                {
                    failures.push(format!("{name}, {order} first: {:?}", describe(&k, &out)));
                    continue;
                }
                let mut ends = Vec::new();
                for c in &out.curves_3d {
                    let p = points(&k, c);
                    // on the circle to rounding: some dozens of operations on coordinates
                    // below 20
                    let off = p
                        .iter()
                        .map(|p| {
                            let d = *p - centre;
                            (det::hypot(d.dot(radial), d.dot(up)) - TUBE)
                                .abs()
                                .max(d.dot(radial.cross(up)).abs())
                        })
                        .fold(0.0f64, f64::max);
                    if off > gamma(64) * 20.0 {
                        failures.push(format!("{name}, {order} first: {off:e} off the circle"));
                    }
                    let angle = |p: Point3| {
                        det::atan2((p - centre).dot(up), (p - centre).dot(radial)).to_degrees()
                    };
                    let mut turned = 0.0;
                    for w in p.windows(2) {
                        turned += (angle(w[1]) - angle(w[0]) + 540.0).rem_euclid(360.0) - 180.0;
                    }
                    ends.push([angle(p[0]), turned]);
                }
                let mut want: Vec<[f64; 2]> = want.iter().map(|w| [w[0], w[1] - w[0]]).collect();
                for e in ends {
                    let Some(i) = want.iter().position(|w| {
                        let start = (e[0] - w[0]).rem_euclid(360.0);
                        start.min(360.0 - start) < 1e-9 && (e[1] - w[1]).abs() < 1e-9
                    }) else {
                        failures.push(format!("{name}, {order} first: an arc {e:?}"));
                        continue;
                    };
                    want.remove(i);
                }
            }
            let marched = pair.marched(&k);
            if marched.curve_types.contains(&TsectCurveType::Tangent) {
                agreed += 1;
                let exact = pair.meet(&k, false);
                let total = |o: &SurfaceIntersection| -> f64 {
                    o.curves_3d.iter().map(|c| length(&k, c)).sum()
                };
                if marched.curve_types != exact.curve_types
                    || (total(&marched) - total(&exact)).abs() > 1e-3
                {
                    failures.push(format!("{name}: marched {:?}", describe(&k, &marched)));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(agreed >= 15, "marched the contact in {agreed} pairs only");
}

/// The deviation bounds how far the arcs are from both surfaces, also with the cylinder's axis
/// 1e-13 off the torus's centre circle, which still counts as rounding at these coordinates:
/// 64 units of 1.1e-16 of some 35 mm are 2.5e-13.
#[test]
fn the_deviation_holds_for_an_axis_a_rounding_off() {
    let k = Kernel::default();
    let up = frame()[1].cross(frame()[2]);
    for off in [0.0, 1e-13, -1e-13] {
        let pair = Pair {
            off: [0.0, off, 0.0],
            ..Pair::HALVES
        };
        let (t, c) = pair.make(&k);
        let out = pair.meet(&k, false);
        assert_eq!(out.curve_types, vec![TsectCurveType::Tangent], "{off:e}");
        let (ring, tube) = (t.base().position, c.rev().position);
        for p in points(&k, &out.curves_3d[0]) {
            let d = p - ring.origin();
            let h = d.dot(up);
            let from_ring = det::hypot((d - up * h).length() - RING, h) - TUBE;
            let e = p - tube.origin();
            let from_tube = (e - tube.z_axis() * e.dot(tube.z_axis())).length() - TUBE;
            assert!(
                from_ring.abs().max(from_tube.abs()) <= out.deviations[0],
                "{off:e}: {from_ring:e} {from_tube:e} against {:e}",
                out.deviations[0]
            );
        }
        assert!(out.deviations[0] < 1e-11, "{:e}", out.deviations[0]);
    }
}

/// Where the rim is not all, or not plainly there, the general intersector answers: an arch
/// `z² = −4 R x` in both domains, a rim off one of them, two halves that meet at two points
/// only, an end a hair past the rim, an arc a hair short of a circle, and a radius, an axis or an
/// angle a hair off.
#[test]
fn a_pair_that_is_not_plainly_a_rim_is_marched() {
    let k = Kernel::default();
    let h = Pair::HALVES;
    let whole = [0.0, 360.0];
    let tubes = Pair {
        tube: whole,
        turn: whole,
        ..h
    };
    let cases = [
        (
            "an arch back over the bend",
            Pair {
                heights: [-5.0, 0.0],
                ..tubes
            },
        ),
        (
            "an arch both ways",
            Pair {
                sweep: whole,
                at: 75.0,
                heights: [-3.0, 5.0],
                ..tubes
            },
        ),
        (
            "the inner half on the outer half",
            Pair {
                turn: [90.0, 270.0],
                ..h
            },
        ),
        (
            "a tube from a hair before the rim",
            Pair {
                heights: [-1e-6, 5.0],
                turn: [-90.0, 90.0],
                sweep: whole,
                at: 75.0,
                ..h
            },
        ),
        (
            "a tube from less than a nanometre before the rim",
            Pair {
                heights: [-1e-10, 5.0],
                sweep: whole,
                at: 75.0,
                ..h
            },
        ),
        (
            "a ring to a hair past the rim",
            Pair {
                sweep: [0.0, 180.0 + 1e-3],
                heights: [-3.0, 5.0],
                ..h
            },
        ),
        (
            "a tube open by less than a circle closes",
            Pair {
                turn: [0.0, 359.995],
                ..tubes
            },
        ),
        (
            "past the tube's end",
            Pair {
                heights: [0.5, 5.0],
                ..h
            },
        ),
        (
            "past the ring's end",
            Pair {
                sweep: [0.0, 170.0],
                ..h
            },
        ),
        (
            "a radius off",
            Pair {
                off: [1e-8, 0.0, 0.0],
                ..h
            },
        ),
        (
            "an axis off",
            Pair {
                off: [0.0, 1e-8, 0.0],
                ..h
            },
        ),
        (
            "an angle off",
            Pair {
                off: [0.0, 0.0, 1e-8],
                ..h
            },
        ),
    ];
    for (name, pair) in cases {
        for (swap, inside_out) in STORED {
            let pair = Pair {
                swap,
                inside_out,
                ..pair
            };
            let (t, c) = pair.make(&k);
            let (dt, dc) = (
                t.base().base.natural_uv_domain(),
                c.rev().base.natural_uv_domain(),
            );
            let contact = rim_contact(&k, &t, &dt, &c, &dc, TOL).unwrap();
            assert!(contact.is_none(), "{name}, {swap:?} {inside_out:?}");
            assert_eq!(
                describe(&k, &pair.meet(&k, false)),
                describe(&k, &pair.marched(&k)),
                "{name}, {swap:?} {inside_out:?}"
            );
        }
    }
}
