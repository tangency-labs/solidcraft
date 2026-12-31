//! The wall of a through hole seen from the side: its two outlines are behind the part's outside,
//! and hidden from end to end.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]
use solidcore::math::det;
use solidcore_ops::hlr::{hidden_lines, prepare, Options, Placement, Source, View, Visibility};
use solidcore_ops::prism::{extrude_planar_regions, segment_point};
use solidcore_ops::{boolean, session, Body, BooleanOp};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

/// A cylinder of radius `r` standing `h` high on `plane` round its point `x` along its first axis.
fn cylinder(plane: Plane, x: f64, r: f64, h: f64) -> Body {
    let half = std::f64::consts::PI;
    let outer = Loop2 {
        segs: (0..2)
            .map(|i| Seg2::Arc {
                center: Vec2::new(x, 0.),
                radius: r,
                start: half * f64::from(i),
                sweep: half,
            })
            .collect(),
    };
    let holes = vec![];
    extrude_planar_regions(&plane, &[Region2 { outer, holes }], 0., h).unwrap()
}

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

/// How much of the drawing of `part` along `d` is an outline running along `run`, a direction on
/// the sheet: hidden, and drawn as seen.
fn outlines(part: &Body, d: Vec3, run: [f64; 2]) -> [f64; 2] {
    let o = Options::default();
    let prepared = [prepare(&part.to_record().unwrap().0, &o).unwrap()];
    let scene = [Placement {
        body: 0,
        rotation: [Vec3::X, Vec3::Y, Vec3::Z],
        translation: Vec3::ZERO,
    }];
    let view = View::new(d, Vec3::Z).unwrap();
    let drawing = hidden_lines(&prepared, &scene, &view, &o, &|| false).unwrap();
    let mut out = [0.; 2];
    for l in &drawing.lines {
        if !matches!(l.source, Source::Silhouette { .. }) {
            continue;
        }
        for p in &l.pieces {
            for g in &p.geometry {
                let (a, b) = (segment_point(g, 0.), segment_point(g, 1.));
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                if (dx * run[1] - dy * run[0]).abs() > 1e-6 {
                    continue;
                }
                let [hidden, seen] = &mut out;
                match p.visibility {
                    Visibility::Hidden => *hidden += det::hypot(dx, dy),
                    Visibility::Visible => *seen += det::hypot(dx, dy),
                    Visibility::Uncertain => {}
                }
            }
        }
    }
    out
}

/// An upright flush with the back of its base, made one face with it there, and a hole through the
/// upright above the middle of the base. The hole's outlines are as high as its rim's lowest and
/// highest points, and the way through the hole closes there: from any side but straight along the
/// hole both are hidden. From behind they were drawn as seen, at every angle.
#[test]
fn the_outlines_of_a_hole_in_an_upright_are_hidden_from_behind() {
    all_fixes();
    let (long, deep, base) = (83.375, 61.1875, 10.4375);
    let (from, to, front, high) = (21.1875, 62.1875, 41.5625, 62.8125);
    let slab = |x: [f64; 2], y: [f64; 2], z: [f64; 2]| {
        let corners = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
        let outer = Loop2::polygon(&corners.map(|[x, y]| Vec2::new(x, y)));
        let holes = vec![];
        extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes }], z[0], z[1]).unwrap()
    };
    let bracket = boolean::boolean(
        slab([0., long], [0., deep], [0., base]),
        slab([from, to], [front, deep], [base, high]),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    // Its axis runs back along y.
    let across = Plane {
        origin: Vec3::new(0.5 * long, deep + 1.8317, 36.6875),
        x: Vec3::X,
        y: Vec3::Z,
    };
    let drill = cylinder(across, 0., 12.3125, deep - front + 3.6634);
    let part = boolean::boolean(bracket, drill, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for a in [103_f64, 131., 157., 197., 229., 251., 23., 319.] {
        let turn = a * std::f64::consts::PI / 180.;
        let (sin, cos) = (det::sin(turn), det::cos(turn));
        let [hidden, seen] = outlines(&part, Vec3::new(sin, cos, 0.), [1., 0.]);
        assert!(seen < 1e-9, "from {a}: {seen} mm drawn as seen");
        let want = 2. * (deep - front) * sin.abs();
        assert!(
            (hidden - want).abs() < 1e-3,
            "from {a}: {hidden}, not {want}"
        );
    }
}

/// The front of a stepped shaft is two half cylinders that meet on the line facing the viewer. The
/// hole goes through the middle of each, so its outlines are as far along the shaft as its rim's
/// leftmost and rightmost points. At eleven of forty places tried along the shaft one half of one
/// outline was drawn as seen.
#[test]
fn the_outlines_of_a_cross_hole_are_hidden_behind_the_shaft() {
    let (small, neck, big, length, hole) = (13.727, 37.913, 17.341, 57.193, 4.813);
    let along = |x: f64| Plane {
        origin: Vec3::new(x, 0., 0.),
        ..Plane::YZ
    };
    let below = Plane {
        origin: Vec3::new(0., 0., -28.367),
        ..Plane::XY
    };
    all_fixes();
    for at in [58.483, 62.785, 69.238, 74.257] {
        let shaft = boolean::boolean(
            cylinder(along(0.), 0., small, neck),
            cylinder(along(neck), 0., big, length),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        let drill = cylinder(below, at, hole, 56.911);
        let part = boolean::boolean(shaft, drill, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        for d in [Vec3::new(0., 1., 0.), Vec3::new(0., -1., 0.)] {
            // Each reaches from the shaft's underside to its top. Beside the line where the two
            // halves meet a few 1e-5 mm are undecided.
            let [hidden, seen] = outlines(&part, d, [0., 1.]);
            assert!(seen < 1e-9, "hole at {at}: {seen} mm drawn as seen");
            assert!((hidden - 4. * big).abs() < 1e-3, "hole at {at}: {hidden}");
        }
    }
}
