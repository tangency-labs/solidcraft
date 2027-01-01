//! A spline face that runs along the direction of sight, seen in a hidden-line drawing: it is one
//! curve on screen, drawn by its edges, or once where no edge is there to draw it.
#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::disallowed_methods
)] // test: the lengths drawn are measured, and compared with closed forms

use solidcore::math::det;
use solidcore_ops::hlr::{hidden_lines, prepare, Options, Placement, View, Visibility};
use solidcore_ops::session;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_record::brep::Brep;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

/// The lengths drawn seen, hidden and undecided of `b` along `d`, freeform faces included,
/// pieces another line covers left out.
fn drawn_along(b: &Brep, d: Vec3, up: Vec3) -> [f64; 3] {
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
    let view = View::new(d, up).unwrap();
    let defs = [prepare(b, &options).unwrap()];
    let drawing = hidden_lines(&defs, &scene, &view, &options, &|| false).unwrap();
    let mut sum = [0.; 3];
    for p in drawing.lines.iter().flat_map(|l| &l.pieces) {
        let length: f64 = p
            .geometry
            .iter()
            .map(|s| {
                let n = if matches!(s, Seg2::Line { .. }) {
                    1
                } else {
                    512
                };
                let at =
                    |i: u32| solidcore_ops::prism::segment_point(s, f64::from(i) / f64::from(n));
                (0..n)
                    .map(|i| (at(i), at(i + 1)))
                    .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
                    .sum::<f64>()
            })
            .sum();
        if !p.covered {
            sum[match p.visibility {
                Visibility::Visible => 0,
                Visibility::Hidden => 1,
                Visibility::Uncertain => 2,
            }] += length;
        }
    }
    sum
}

/// A prism standing on XY, `wall` the first side of its base and lines from (`long`, 0) round
/// (`long`, `wide`) and (0, `wide`) back to the origin.
fn walled_prism(wall: Seg2, long: f64, wide: f64, tall: f64) -> Brep {
    let at = Vec2::new;
    let (a, b, c) = (at(long, 0.), at(long, wide), at(0., wide));
    let outer = Loop2 {
        segs: vec![
            wall,
            Seg2::Line { a, b },
            Seg2::Line { a: b, b: c },
            Seg2::Line {
                a: c,
                b: Vec2::ZERO,
            },
        ],
    };
    let base = Region2 {
        outer,
        holes: vec![],
    };
    let body = solidcore_ops::prism::extrude_planar_regions(&Plane::XY, &[base], 0., tall).unwrap();
    body.to_record().unwrap().0
}

/// A spline wall seen along its extrusion is one curve on screen, its edges': its normal is
/// square to the view all over, and what rounding leaves of that draws no outline inside it.
/// Seen across, a wall that bulges by 1.2e-2 mm still draws the line it is highest along.
#[test]
fn a_spline_wall_seen_along_its_extrusion_draws_its_edges_alone() {
    all_fixes();
    let (long, wide, tall) = (51.0199, 28.0403, 15.3963);
    let mut p = [Vec2::ZERO; 10];
    for (i, q) in (0_u32..).zip(&mut p) {
        let y = match i {
            0 | 9 => 0.,
            i if i % 2 == 1 => 4.7207,
            _ => -4.7207,
        };
        *q = Vec2::new(long * f64::from(i) / 9., y);
    }
    let wall = Seg2::Bezier { n: 9, p };
    let at = |i: u32| solidcore_ops::prism::segment_point(&wall, f64::from(i) / 4096.);
    let length: f64 = (0..4096)
        .map(|i| det::hypot(at(i + 1).x - at(i).x, at(i + 1).y - at(i).y))
        .sum();
    let body = walled_prism(wall, long, wide, tall);
    let outline = length + long + 2. * wide;
    for d in [-Vec3::Z, Vec3::Z] {
        let [seen, hidden, unsure] = drawn_along(&body, d, Vec3::Y);
        assert!((seen - outline).abs() < 1e-3, "{seen} of {outline} seen");
        assert!(
            hidden + unsure < 1e-6,
            "{hidden} hidden, {unsure} undecided"
        );
    }
    let bulged = Seg2::Cubic {
        p0: Vec2::ZERO,
        p1: Vec2::new(long / 3., -0.0154),
        p2: Vec2::new(long * 2. / 3., -0.0154),
        p3: Vec2::new(long, 0.),
    };
    let body = walled_prism(bulged, long, wide, tall);
    let [seen, hidden, unsure] = drawn_along(&body, Vec3::X, Vec3::Z);
    let expected = 2. * (wide + 0.75 * 0.0154 + tall) + tall;
    assert!((seen - expected).abs() < 1e-3, "{seen} of {expected} seen");
    assert!(
        hidden + unsure < 1e-6,
        "{hidden} hidden, {unsure} undecided"
    );
}

/// A block `deep` along y and `tall` whose wall at the far x leaves the upright x = `wide` by `lean`
/// (a cubic of 6 even spans on these control points), its middle two spans upright. Its profile runs
/// up that wall, or down it when `turned`.
fn banded_block(wide: f64, deep: f64, tall: f64, lean: [f64; 9], turned: bool) -> Brep {
    let xs = lean.map(|x| wide + x);
    let ts = [0., 0., 0., 0., 1., 2., 3., 4., 5., 6., 6., 6., 6.].map(|t| t / 6.);
    let mut points: Vec<[f64; 4]> = xs
        .iter()
        .zip(ts.windows(4))
        .map(|(x, w)| [*x, 0., tall * (w[1] + w[2] + w[3]) / 3., 1.])
        .collect();
    let mut corners = [[xs[8], 0., tall], [0., 0., tall], [0.; 3], [xs[0], 0., 0.]];
    if turned {
        points.reverse();
        corners.reverse();
    }
    let wall = Curve::Nurbs {
        degree: 3,
        points,
        knots: ts.to_vec(),
    };
    let sides = corners.windows(2).map(|w| Curve::Line {
        start: w[0],
        end: w[1],
    });
    let profile: Vec<Curve> = std::iter::once(wall).chain(sides).collect();
    let body = extrude(
        &profile,
        [0., 1., 0.],
        deep,
        0.,
        DraftCorner::default(),
        true,
    );
    body.unwrap().to_record().unwrap().0
}

/// A wall that runs along the view over a band only draws that band as one line where it is the
/// outline: leaning in above and below it, from above and from below. No edge is there to draw it.
/// Where the wall leans the same way above and below, the band is no outline and draws nothing.
#[test]
fn a_wall_along_the_view_over_a_band_draws_the_band_where_it_is_the_outline() {
    all_fixes();
    let (wide, deep, tall) = (24.1368, 39.3517, 14.0361);
    let (near, far) = (2.3991, 4.4645);
    let bulged = [-far, -near, 0., 0., 0., 0., 0., -near, -far];
    let leaning = [far, near, 0., 0., 0., 0., 0., -near, -far];
    // Seen: the outline's rectangle, and from above the top's edge inside it. Hidden: the edge of
    // the far end where it lies inside the outline and under no other line.
    let cases = [
        (bulged, -Vec3::Z, 2. * wide + 3. * deep, 0.),
        (bulged, Vec3::Z, 2. * wide + 3. * deep, 0.),
        (leaning, -Vec3::Z, 2. * (wide + far) + 3. * deep, 0.),
        (leaning, Vec3::Z, 2. * (wide + far) + 2. * deep, deep),
    ];
    for (lean, d, seen, hidden) in cases {
        for turned in [false, true] {
            let body = banded_block(wide, deep, tall, lean, turned);
            let drawn = drawn_along(&body, d, Vec3::Y);
            for (drawn, expected) in drawn.into_iter().zip([seen, hidden, 0.]) {
                let off = (drawn - expected).abs();
                assert!(
                    off < 1e-3,
                    "{lean:?} {turned} along {d:?}: {drawn} for {expected}"
                );
            }
        }
    }
}
