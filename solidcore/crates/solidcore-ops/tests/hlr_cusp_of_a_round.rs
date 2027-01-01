//! The outline of a round between two pipes, where it turns back on itself on screen.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)] // test: closed forms use roots and trigonometry

use solidcore_ops::blend::{blend_ordered, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::hlr::{hidden_lines, prepare, Options, Placement, Source, View, Visibility};
use solidcore_ops::prism::{extrude_planar_regions, segment_point};
use solidcore_ops::query::Query;
use solidcore_ops::{session, BlendOptions, Body, BooleanOp};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::PI;

fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// The unit vector across `a` and `b`.
fn across(a: Vec3, b: Vec3) -> Vec3 {
    let c = Vec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    );
    c * (1. / dot(c, c).sqrt())
}

fn cylinder(plane: &Plane, r: f64, h: f64) -> Body {
    let half = |start| Seg2::Arc {
        center: Vec2::ZERO,
        radius: r,
        start,
        sweep: PI,
    };
    let outer = Loop2 {
        segs: vec![half(0.), half(PI)],
    };
    let holes = vec![];
    extrude_planar_regions(plane, &[Region2 { outer, holes }], 0., h).unwrap()
}

/// A branch of radius `r` along x on a pipe of radius `R` along z, the edge between them rounded to
/// `q`, seen from a corner. The round is the envelope of balls of radius `q` that touch both pipes:
/// their centres run at R + q from the one axis and r + q from the other. A ball's outline point is
/// `q` from its centre across both the centres' direction and the view, and the outline turns back
/// on screen where that point's own way across the view passes through zero. The branch going
/// deeper from there is behind the round itself.
#[test]
fn a_rounds_outline_is_hidden_from_its_cusp_on() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    let (pipe, branch, q, high) = (18.373, 9.437, 2.187, 26.873);
    let side = Plane {
        origin: Vec3::new(0., 0., high),
        ..Plane::YZ
    };
    let body = boolean(
        cylinder(&Plane::XY, pipe, 57.131),
        cylinder(&side, branch, 41.327),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let (record, order) = body.to_record().unwrap();
    let query = Query::new(&record);
    let between: Vec<usize> = (0..record.edges.len())
        .filter(|&e| {
            query.edge_points(e, 0.01).unwrap().iter().all(|(_, p)| {
                (p.x.hypot(p.y) - pipe).abs() < 1e-3
                    && (p.y.hypot(p.z - high) - branch).abs() < 1e-3
            })
        })
        .collect();
    let sizes = vec![q; between.len()];
    let (corners, blend) = (Corners::Filled, BlendOptions::default());
    blend_ordered(
        &body,
        &order,
        Blend::Round,
        &between,
        &sizes,
        &[],
        corners,
        blend,
    )
    .unwrap();
    let record = body.to_record().unwrap().0;

    // The outline point of the ball at angle t round the branch, by the closed form above.
    let view = View::new(Vec3::new(-1., 1., -1.), Vec3::Z).unwrap();
    let (far, near) = (pipe + q, branch + q);
    let outline = |t: f64| {
        let (y, z) = (near * t.cos(), near * t.sin());
        let x = (far * far - y * y).sqrt();
        let way = Vec3::new(y * z / x, -z, y);
        Vec3::new(x, y, high + z) + across(way, view.d) * q
    };
    // How fast it goes on screen, along the centres' own way across the view.
    let onward = |t: f64| {
        let h = 1e-5;
        let (y, z) = (near * t.cos(), near * t.sin());
        let way = Vec3::new(y * z / (far * far - y * y).sqrt(), -z, y);
        let way = way - view.d * dot(way, view.d);
        dot(outline(t + h) - outline(t - h), way)
    };
    let (mut lo, mut hi) = (0.3, 0.8);
    assert!(onward(lo) * onward(hi) < 0.);
    for _ in 0..52 {
        let mid = 0.5 * (lo + hi);
        if onward(mid) * onward(lo) > 0. {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let cusp = view.screen(outline(lo));
    let deeper = if dot(outline(lo + 0.15) - outline(lo - 0.15), view.d) > 0. {
        0.15
    } else {
        -0.15
    };
    let past = view.screen(outline(lo + deeper));
    let before = view.screen(outline(lo - deeper));

    let options = Options {
        freeform: true,
        threads: 1,
        ..Options::default()
    };
    let scene = [Placement {
        body: 0,
        rotation: [Vec3::X, Vec3::Y, Vec3::Z],
        translation: Vec3::ZERO,
    }];
    let defs = [prepare(&record, &options).unwrap()];
    let drawing = hidden_lines(&defs, &scene, &view, &options, &|| false).unwrap();
    let off = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let runs_through = |points: &[[f64; 2]], q: [f64; 2]| {
        points.windows(2).any(|w| {
            let (a, along) = (w[0], [w[1][0] - w[0][0], w[1][1] - w[0][1]]);
            let len = along[0] * along[0] + along[1] * along[1];
            let s = ((q[0] - a[0]) * along[0] + (q[1] - a[1]) * along[1]) / len.max(1e-300);
            let s = s.clamp(0., 1.);
            off([a[0] + along[0] * s, a[1] + along[1] * s], q) < 0.01
        })
    };
    let mut found = [0, 0];
    for l in &drawing.lines {
        if !matches!(l.source, Source::Silhouette { .. }) {
            continue;
        }
        for p in &l.pieces {
            // A traced outline is drawn as chords.
            let at = |s: &Seg2, t: f64| {
                let p = segment_point(s, t);
                [p.x, p.y]
            };
            let mut points: Vec<[f64; 2]> = p.geometry.iter().map(|s| at(s, 0.)).collect();
            points.extend(p.geometry.last().map(|s| at(s, 1.)));
            for (k, q, seen) in [(0, before, true), (1, past, false)] {
                if runs_through(&points, q) {
                    let state = p.visibility;
                    let expected = if seen {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    };
                    assert_eq!(state, expected, "at {q:?}");
                    let ends = [points[0], points[points.len() - 1]];
                    let miss = off(ends[0], cusp).min(off(ends[1], cusp));
                    assert!(miss < 1e-4, "a piece ends {miss} mm from the cusp {cusp:?}");
                    found[k] += 1;
                }
            }
        }
    }
    assert_eq!(found, [1, 1]);
}
