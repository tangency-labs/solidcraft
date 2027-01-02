//! Independent sections swept about a translated, tilted axis.

use super::*;

const TOL: Tolerance = Tolerance {
    length: 1e-6,
    angle: 1e-7,
    area: 1e-6,
};
const BASE: Vec3 = Vec3::new(73.0, -21.0, 40.0);
const AXIS: Vec3 = Vec3::new(0.6, 0.0, 0.8);
const X: Vec3 = Vec3::new(0.8, 0.0, -0.6);
const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);

fn at(z: f64) -> Vec3 {
    BASE + AXIS * z
}

fn cylinder(radius: f64, start: f64, end: f64) -> Cylinder {
    Cylinder {
        ends: [at(start), at(end)],
        radius,
        outward: true,
    }
}

fn turned(r: f64) -> (Taper, [f64; 2], [Cylinder; 2], [f64; 3]) {
    // Measured from the small end. Deliberately give the large land first,
    // with its axis and that of the other land pointing opposite ways.
    let slope = (10.0 - r) / 15.0;
    let lo = r / slope;
    let cone = Taper {
        apex: at(10.0 - lo),
        axis: AXIS,
        half: slope.det_atan(),
    };
    let side = PI * (10.0 + r) * 15.0_f64.det_hypot(10.0 - r);
    (
        cone,
        [lo, lo + 15.0],
        [cylinder(10.0, 45.0, 25.0), cylinder(r, 0.0, 10.0)],
        [400.0 * PI, 20.0 * PI * r, side],
    )
}

#[test]
fn the_two_lands_and_the_taper_keep_their_own_lengths_after_an_edit() {
    for (r, volume) in [(6.0, 10492.919), (7.0, 11262.610)] {
        let (cone, span, lands, areas) = turned(r);
        let [a, b, c, d] = taper(cone, span, true, lands, areas, TOL).unwrap();
        assert_eq!([a.x, b.x, c.x, d.x], [r, r, 10.0, 10.0]);
        for (z, want) in [(b.y - a.y, 10.0), (c.y - b.y, 15.0), (d.y - c.y, 20.0)] {
            assert!((z - want).abs() < 1e-10);
        }
        assert!(((c.x - b.x).det_atan2(c.y - b.y) - cone.half).abs() < 1e-12);
        // Two cylinders and a conical frustum, mm³ to the printed 0.001.
        let v = PI
            * (a.x * a.x * (b.y - a.y)
                + d.x * d.x * (d.y - c.y)
                + (c.y - b.y) * (b.x * b.x + b.x * c.x + c.x * c.x) / 3.0);
        assert!((v - volume).abs() < 0.0005);
    }
}

#[test]
fn full_area_alone_cannot_join_a_shifted_or_reversed_land() {
    let (cone, span, lands, areas) = turned(6.0);
    let rejects = |c, l, a| assert!(taper(c, span, true, l, a, TOL).is_none());
    for shift in [X * 0.01, AXIS * 0.01] {
        let mut moved = lands;
        moved[0].ends = moved[0].ends.map(|p| p + shift);
        rejects(cone, moved, areas);
    }
    let mut wrong = lands;
    wrong[1].outward = false;
    rejects(cone, wrong, areas);
    let mut bevel = lands;
    bevel[0].ends[0] = bevel[0].ends[1];
    rejects(cone, bevel, areas);
    rejects(
        Taper {
            axis: AXIS * -1.0,
            ..cone
        },
        lands,
        areas,
    );
    rejects(
        Taper {
            half: cone.half + 0.01,
            ..cone
        },
        lands,
        areas,
    );
    for share in [0.75, 1.25, f64::NAN] {
        for i in 0..3 {
            let mut partial = areas;
            partial[i] *= share;
            rejects(cone, lands, partial);
        }
    }
}

// A groove a half-pitch wide at its pitch diameter. ISO 724's diameter
// differences, with an open root limit following the pitch diameter.
fn metric(p: f64, crest: f64, middle: f64, internal: bool) -> ThreadGroove {
    let sign = if internal { -1.0 } else { 1.0 };
    let root = middle - sign * if internal { 0.649519 } else { 0.433013 } * p;
    ThreadGroove {
        flank_lo: FRAC_PI_6,
        flank_hi: FRAC_PI_6,
        crest_r: crest / 2.0,
        root_r: root / 2.0,
        crest_flat: p / 2.0 - (crest - middle).abs() / 3.0_f64.sqrt(),
        basic_depth: 0.541266 * p,
        internal,
        taper: None,
        gauge_length: None,
        thread_length: None,
        pitch: p,
    }
}

fn m10(p: f64) -> ThreadGroove {
    metric(p, 10.0, 10.0 - 0.649519 * p, false)
}

fn stock(g: ThreadGroove) -> Cylinder {
    Cylinder {
        outward: !g.internal,
        ..cylinder(g.crest_r, 0.0, 30.0)
    }
}

// Direct rational circular arcs, including the control points outside
// the cylinder. Rise is linear at knots, with the half lift at each pole.
fn cut(g: ThreadGroove, lead: f64, phase: f64, span: [f64; 2]) -> Vec<Column> {
    // At 128 spans per turn even the three-start lead of 4.5 mm stays
    // within 1e-6 mm between knots. The old 16-span net does not.
    cut_with_spans(g, lead, phase, span, 128)
}

fn cut_with_spans(
    g: ThreadGroove,
    lead: f64,
    phase: f64,
    [lo, hi]: [f64; 2],
    spans: u32,
) -> Vec<Column> {
    let sign = if g.internal { -1.0 } else { 1.0 };
    let lip = g.crest_r + sign * 0.05 * g.pitch;
    let turn = TAU * (hi - lo) / lead;
    let n = (f64::from(spans) * (hi - lo) / lead.abs()).ceil() as u32;
    (0..=2 * n)
        .map(|i| {
            let t = f64::from(i) / f64::from(2 * n);
            let (sin, cos) = (phase + turn * t).det_sin_cos();
            let weight = if i % 2 == 0 {
                1.0
            } else {
                (turn / f64::from(2 * n)).det_cos()
            };
            let pair = |r: f64| {
                let half =
                    (g.pitch - g.crest_flat) / 2.0 + sign * (r - g.crest_r) * g.flank_lo.det_tan();
                let radial = (X * cos + Y * sin) * (r / weight);
                [
                    at(lo + (hi - lo) * t - half) + radial,
                    at(lo + (hi - lo) * t + half) + radial,
                ]
            };
            Column {
                roots: pair(g.root_r),
                lips: pair(lip),
                weight,
            }
        })
        .collect()
}

#[test]
fn matching_poles_can_miss_the_helix_between_knots() {
    let g = m10(1.5);
    let read = |spans| {
        let net = cut_with_spans(g, 1.5, 0.0, [-1.5, 19.5], spans);
        // Evaluate a root rail at u = 1/4. The Bernstein coefficients
        // are 9, 6, 1 divided by 16, before rational weighting.
        let [a, b, c] = [net[0], net[1], net[2]];
        let point = (a.roots[0] * 9.0 + b.roots[0] * (6.0 * b.weight) + c.roots[0])
            / (10.0 + 6.0 * b.weight);
        let delta = point - a.roots[0];
        let theta = delta.dot(Y).det_atan2(g.root_r + delta.dot(X));
        let error = (delta.dot(AXIS) - 1.5 * theta / TAU).abs();
        (error, thread(stock(g), &[&net], TOL).is_some())
    };
    let [coarse, old, fine] = [4, 16, 80].map(read);
    assert!((coarse.0 - 0.0078098858384).abs() < 1e-12);
    assert!(old.0 > TOL.length && fine.0 < TOL.length);
    assert_eq!([coarse.1, old.1, fine.1], [false, false, true]);
}

#[test]
fn pole_error_spends_the_same_budget_as_lift() {
    let g = m10(1.5);
    let mut net = cut_with_spans(g, 1.5, 0.0, [-1.5, 19.5], 80);
    assert!(thread(stock(g), &[&net], TOL).is_some());
    // At u = 1/4 the unperturbed lift lags by 0.904e-6 mm.
    for c in &mut net[2..=4] {
        let shift = |p| p - AXIS * (0.25 * TOL.length);
        c.roots = c.roots.map(shift);
        c.lips = c.lips.map(shift);
    }
    assert!(thread(stock(g), &[&net], TOL).is_none());
}

#[test]
fn all_six_orders_of_three_starts_agree_at_both_tolerances() {
    let g = m10(1.5);
    let spacing = TAU / 3.0;
    let check = |phase: f64, angle_error: f64, offset: f64, valid: bool| {
        let [a, b, c] = [(0.0, 0.0), (spacing, 1.0), (2.0 * spacing, -1.0)].map(|(angle, sign)| {
            let dz = sign * offset * TOL.length;
            cut(
                g,
                4.5,
                phase + angle + sign * angle_error * TOL.angle,
                [-1.5 + dz, 19.5 + dz],
            )
        });
        let (a, b, c) = (&a[..], &b[..], &c[..]);
        let results = [
            [a, b, c],
            [a, c, b],
            [b, a, c],
            [b, c, a],
            [c, a, b],
            [c, b, a],
        ]
        .map(|order| thread(stock(g), &order, TOL));
        assert_eq!(results.map(|t| t.is_some()), [valid; 6]);
        assert!(results.iter().all(|t| *t == results[0]));
    };
    check(0.0, 0.75, 0.0, false);
    check(0.0, 0.0, 0.75, false);
    check(0.0, 0.4, 0.1, true);
    // On either side of the angular seam opposite the reference Y.
    for sign in [-1.0, 1.0] {
        check(-PI / 2.0 + sign * TOL.angle * 0.1, 0.4, 0.0, true);
    }
}

// Average the squared radius over one axial pitch. The linear flank
// from r to R contributes (r² + rR + R²)/3, independently of hand.
fn rod_volume(t: Thread) -> f64 {
    let (r, b) = (t.diameter / 2.0, t.minor / 2.0);
    let flanks = 2.0 * (r - b) / 3.0_f64.sqrt();
    let bottom = t.pitch - t.crest_flat - flanks;
    let mean =
        (t.crest_flat * r * r + bottom * b * b + flanks * (r * r + r * b + b * b) / 3.0) / t.pitch;
    PI * ((30.0 - t.length()) * r * r + t.length() * mean)
}

#[test]
fn coarse_fine_and_their_reflections_have_the_right_lead_and_stop() {
    for (p, volume) in [(1.5, 2088.229), (1.0, 2173.332)] {
        let g = m10(p);
        for hand in [-1.0, 1.0] {
            let mut net = cut(g, hand * p, 0.31, [-p, 20.0]);
            for _ in 0..2 {
                let t = thread(stock(g), &[&net], TOL).unwrap();
                assert_eq!(t.left_hand, hand < 0.0);
                assert_eq!(t.starts, 1);
                assert!(!t.internal && (t.pitch - p).abs() < 1e-10);
                assert!(t.span[0] == 0.0 && (t.length() - 20.0).abs() < 1e-10);
                assert!((t.diameter - 10.0).abs() < 1e-10);
                assert!(t.fits(&g, TOL));
                assert!(!t.fits(&m10(2.5 - p), TOL));
                assert!((rod_volume(t) - volume).abs() < 0.0005);
                net.reverse();
            }
        }
    }
}

#[test]
fn matching_volume_cannot_hide_a_reversed_hand_or_a_moved_stop() {
    let g = m10(1.5);
    let read = |lead, phase| {
        let net = cut(g, lead, phase, [-1.5, 20.0]);
        thread(stock(g), &[&net], TOL).unwrap()
    };
    let right = read(1.5, 0.0);
    for wrong in [read(-1.5, 0.0), read(1.5, 0.25)] {
        assert!((rod_volume(right) - rod_volume(wrong)).abs() < 1e-8);
        assert!(!right.same_cut(wrong, TOL));
    }
    assert!(right.same_cut(read(1.5, TAU), TOL));
}

#[test]
fn the_class_changes_the_cut_and_a_nearby_size_is_not_a_match() {
    // ISO 965-2, M10 6g. Midpoints of 9.732..9.968 and 8.862..8.994.
    let g = metric(1.5, 9.85, 8.928, false);
    let net = cut(g, 1.5, 0.0, [-1.5, 20.0]);
    let t = thread(stock(g), &[&net], TOL).unwrap();
    assert!(t.fits(&g, TOL));
    assert!(!t.fits(&m10(1.5), TOL));
    assert!(!t.fits(
        &ThreadGroove {
            crest_r: g.crest_r + 0.001,
            ..g
        },
        TOL
    ));
    assert!(!t.fits(
        &ThreadGroove {
            root_r: g.root_r - 0.001,
            ..g
        },
        TOL
    ));
    assert!(!t.fits(
        &ThreadGroove {
            crest_flat: g.crest_flat + 0.001,
            ..g
        },
        TOL
    ));
    assert!((rod_volume(t) - 2034.907).abs() < 0.0005);
}

#[test]
fn two_starts_in_a_bore_from_the_far_end_need_both_phases() {
    // M10 6H bore, ISO 965-2 midpoints.
    let g = metric(1.5, 8.526, 9.116, true);
    let net = |phase| cut(g, -3.0, phase, [10.0, 31.5]);
    let a = net(0.13);
    let b = net(0.13 + PI);
    let t = thread(stock(g), &[&b, &a], TOL).unwrap();
    assert!(t.same_cut(thread(stock(g), &[&a, &b], TOL).unwrap(), TOL));
    assert!(t.internal && t.left_hand && t.fits(&g, TOL));
    assert_eq!(t.starts, 2);
    assert!((t.pitch - 1.5).abs() < 1e-10 && (t.length() - 20.0).abs() < 1e-10);
    assert!((t.span[0] - 30.0).abs() < 1e-10 && (t.minor - 8.526).abs() < 1e-10);
    assert!(thread(stock(g), &[&a], TOL).is_none());
    for bad in [
        net(0.13),
        net(0.13 + PI + 0.01),
        cut(g, 3.0, 0.13 + PI, [10.0, 31.5]),
    ] {
        assert!(thread(stock(g), &[&a, &bad], TOL).is_none());
    }
}

#[test]
fn a_coil_a_worm_and_an_unattached_sweep_are_not_threads() {
    let g = m10(1.5);
    let rejects = |net: Vec<Column>| assert!(thread(stock(g), &[&net], TOL).is_none());
    let mut coil = cut(g, 1.5, 0.0, [-1.5, 20.0]);
    for column in &mut coil {
        // A ribbon wound on one cylinder has no cut into the stock.
        column.roots = column.lips;
    }
    rejects(coil);
    // The worm's 40 degree included angle, with the same lead and diameters.
    let worm = ThreadGroove {
        flank_lo: PI / 9.0,
        flank_hi: PI / 9.0,
        ..g
    };
    rejects(cut(worm, 1.5, 0.0, [-1.5, 20.0]));
    for span in [[2.0, 20.0], [-1.5, 31.5], [-25.0, -3.0], [-1.5, 0.4]] {
        rejects(cut(g, 1.5, 0.0, span));
    }
    let net = cut(g, 1.5, 0.0, [-1.5, 20.0]);
    assert!(
        thread(
            Cylinder {
                outward: false,
                ..stock(g)
            },
            &[&net],
            TOL
        )
        .is_none()
    );
    assert!(thread(cylinder(6.0, 0.0, 30.0), &[&net], TOL).is_none());
}

#[test]
fn both_flanks_and_every_middle_pole_must_follow_one_screw_motion() {
    let g = m10(1.5);
    let net = cut(g, 1.5, 0.0, [-1.5, 20.0]);
    let rejects = |n: &[Column]| assert!(thread(stock(g), &[n], TOL).is_none());
    rejects(&[]);
    rejects(&net[1..]);
    for i in [0, 1, 118, net.len() - 1] {
        let mut bad = net.clone();
        bad[i].lips[1] += X * 0.01;
        rejects(&bad);
        bad[i] = net[i];
        bad[i].weight *= 0.99;
        rejects(&bad);
        bad[i] = net[i];
        bad[i].roots[0].z = f64::NAN;
        rejects(&bad);
    }
    let mut drift = net.clone();
    for c in &mut drift[20..50] {
        c.roots = c.roots.map(|p| p + AXIS * 0.01);
        c.lips = c.lips.map(|p| p + AXIS * 0.01);
    }
    rejects(&drift);
    for length in [0.0, -0.01, f64::NAN, f64::INFINITY] {
        assert!(thread(stock(g), &[&net], Tolerance { length, ..TOL }).is_none());
    }
}
