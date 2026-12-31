//! A round that ends tangent to a wall seen along itself, in a hidden-line drawing: the round on a
//! pipe's branch seen along the pipe. The round's edge on the wall is the outline there, and it
//! lies on the wall's own circle on screen.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)] // test: closed forms use roots and trigonometry

use solidcore::math::det;
use solidcore_ops::blend::{blend_ordered, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::hlr::{
    hidden_lines, prepare, Drawing, Options, Placement, Source, View, Visibility,
};
use solidcore_ops::prism::{extrude_planar_regions, segment_point};
use solidcore_ops::query::Query;
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_ops::{session, BlendOptions, Body, BooleanOp};
use solidcore_record::brep::Brep;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::{PI, TAU};

/// A cylinder of radius `r` about the axis of `plane`, from `from` to `to` along it.
fn cylinder(plane: &Plane, r: f64, from: f64, to: f64) -> Body {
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
    extrude_planar_regions(plane, &[Region2 { outer, holes }], from, to).unwrap()
}

/// `a` and `b` joined, the edges that lie on both walls (`off` is a point's distance from each)
/// rounded to radius `r`.
fn joined(a: Body, b: Body, r: f64, off: impl Fn(Vec3) -> [f64; 2]) -> Brep {
    let body = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    let (record, order) = body.to_record().unwrap();
    let query = Query::new(&record);
    let edges: Vec<usize> = (0..record.edges.len())
        .filter(|&e| {
            let points = query.edge_points(e, 0.01).unwrap();
            points
                .iter()
                .all(|(_, p)| off(*p).iter().all(|d| d.abs() < 1e-3))
        })
        .collect();
    let sizes = vec![r; edges.len()];
    let (corners, options) = (Corners::Filled, BlendOptions::default());
    blend_ordered(
        &body,
        &order,
        Blend::Round,
        &edges,
        &sizes,
        &[],
        corners,
        options,
    )
    .unwrap();
    body.to_record().unwrap().0
}

fn drawn(b: &Brep, d: Vec3, up: Vec3) -> Drawing {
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
    hidden_lines(&defs, &scene, &view, &options, &|| false).unwrap()
}

/// The lengths drawn seen, hidden and undecided, pieces another line covers left out.
fn lengths(drawing: &Drawing) -> [f64; 3] {
    let mut sum = [0.; 3];
    let pieces = drawing.lines.iter().flat_map(|l| &l.pieces);
    for p in pieces.filter(|p| !p.covered) {
        let slot = match p.visibility {
            Visibility::Visible => 0,
            Visibility::Hidden => 1,
            Visibility::Uncertain => 2,
        };
        for s in &p.geometry {
            let n = if matches!(s, Seg2::Line { .. }) {
                1
            } else {
                256
            };
            let at = |i: u32| segment_point(s, f64::from(i) / f64::from(n));
            let chords = (0..n).map(|i| (at(i), at(i + 1)));
            if let Some(sum) = sum.get_mut(slot) {
                *sum += chords
                    .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
                    .sum::<f64>();
            }
        }
    }
    sum
}

/// A pipe of radius `R` along z, a branch of radius `r` along x from its axis to x = `L`, the edge
/// between them rounded to `q`, seen along the pipe. The ball that rolls along the edge has its
/// centre R + q from the pipe's axis and r + q from the branch's, so the drawing is, in closed form:
/// - the pipe's circle, on which the round's edge on the pipe lies;
/// - the branch's end, 2 r, and its two sides from L to c, the centre's x where its y is r + q;
/// - the round's outline there on either side: an arc of radius q from the branch round to the pipe;
/// - the round's edge on the branch, and the edge across the round over the branch's axis, q long.
///
/// Rounding along the round's edge on the pipe drew over a hundred scraps of outline, and the
/// edge crossed the pipe's circle thousands of times, each a cut to classify: half a minute.
#[test]
fn a_rounded_branch_seen_along_the_pipe_is_drawn_once() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    let (pipe, r, q, long) = (18.373, 9.437, 2.187, 41.327);
    let (tall, at) = (57.131, 26.873);
    let across = Plane {
        origin: Vec3::new(0., 0., at),
        ..Plane::YZ
    };
    let run = cylinder(&Plane::XY, pipe, 0., tall);
    let branch = cylinder(&across, r, 0., long);
    let body = joined(run, branch, q, |p| {
        [det::hypot(p.x, p.y) - pipe, det::hypot(p.y, p.z - at) - r]
    });
    let (far, near) = (pipe + q, r + q);
    let centre = |t: f64| (far * far - near * near * det::sin(t) * det::sin(t)).sqrt();
    let c = centre(0.5 * PI);
    let n = 4096;
    let on_branch = |i: u32| {
        let t = PI * (f64::from(i) / f64::from(n) - 0.5);
        [centre(t), r * det::sin(t)]
    };
    let rail: f64 = (0..n)
        .map(|i| (on_branch(i), on_branch(i + 1)))
        .map(|([a, b], [c, d])| det::hypot(c - a, d - b))
        .sum();
    let arcs = 2. * q * det::atan2(c, near);
    let expected = TAU * pipe + 2. * r + 2. * (long - c) + arcs + rail + q;
    for d in [-Vec3::Z, Vec3::Z] {
        let drawing = drawn(&body, d, Vec3::Y);
        let [seen, hidden, unsure] = lengths(&drawing);
        assert!((seen - expected).abs() < 1e-2, "{seen} of {expected} seen");
        assert!(
            hidden + unsure < 1e-6,
            "{hidden} hidden, {unsure} undecided"
        );
        let (lines, cuts) = (drawing.lines.len(), drawing.stats.crossings);
        assert!(lines < 30, "{lines} lines");
        assert!(cuts < 500, "{cuts} crossings");
    }
}

/// A cone standing on a pipe that lies along x, the edge between them rounded to `q`, seen square
/// to both axes. The round closes on itself in the plane of the axes, so one of its two outlines is
/// the round's own seam, which is not drawn as an edge. In that plane the ball touches the pipe's
/// top line and the cone's side, so either outline is an arc of radius q through the angle between
/// their normals: a quarter turn less the cone's half angle.
#[test]
fn a_round_s_outline_on_its_own_seam_is_drawn() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    let (pipe, half_long, q) = (17.593, 38.611, 2.573);
    let (foot, top, tall) = (12.713, 8.397, 43.171);
    let along = Plane {
        origin: Vec3::new(-half_long, 0., 0.),
        ..Plane::YZ
    };
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], 0., a[1]],
        end: [b[0], 0., b[1]],
    };
    let side = [[0., 0.], [foot, 0.], [top, tall], [0., tall]];
    let profile = [
        line(side[0], side[1]),
        line(side[1], side[2]),
        line(side[2], side[3]),
        line(side[3], side[0]),
    ];
    let cone = revolve(&profile, [0.; 3], [0., 0., 1.], TAU, true).unwrap();
    let body = joined(cylinder(&along, pipe, 0., 2. * half_long), cone, q, |p| {
        let radius = foot + (top - foot) * p.z / tall;
        [det::hypot(p.y, p.z) - pipe, det::hypot(p.x, p.y) - radius]
    });
    let options = Options {
        freeform: true,
        ..Options::default()
    };
    let round = prepare(&body, &options).unwrap().report.freeform_faces;
    let expected = 2. * q * (0.5 * PI - det::atan2(foot - top, tall));
    for d in [Vec3::Y, -Vec3::Y] {
        let mut drawing = drawn(&body, d, Vec3::Z);
        drawing
            .lines
            .retain(|l| matches!(l.source, Source::Silhouette { face } if round.contains(&face)));
        let [seen, hidden, unsure] = lengths(&drawing);
        assert!((seen - expected).abs() < 1e-3, "{seen} of {expected} seen");
        assert!(
            hidden + unsure < 1e-6,
            "{hidden} hidden, {unsure} undecided"
        );
    }
}

/// A block whose top is z = h (x / l)^3, in two spline walls that meet at x = 0. Seen along x both
/// level out there and rise on: their normals are square to the view on that edge and face the
/// viewer on either side of it, so it is no outline, and with tangent edges left out nothing is
/// drawn there.
#[test]
fn two_walls_that_level_out_where_they_meet_have_no_outline_there() {
    use solidcore_ops::sweep::{extrude, DraftCorner};
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    let (l, h, deep, wide) = (23.17, 7.39, 19.61, 31.43);
    let rise = |points: [[f64; 2]; 4]| Curve::Nurbs {
        degree: 3,
        points: points.iter().map(|[x, z]| [*x, 0., *z, 1.]).collect(),
        knots: vec![0., 0., 0., 0., 1., 1., 1., 1.],
    };
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], 0., a[1]],
        end: [b[0], 0., b[1]],
    };
    let third = l / 3.;
    let profile = [
        rise([[-l, -h], [-2. * third, 0.], [-third, 0.], [0., 0.]]),
        rise([[0., 0.], [third, 0.], [2. * third, 0.], [l, h]]),
        line([l, h], [l, -deep]),
        line([l, -deep], [-l, -deep]),
        line([-l, -deep], [-l, -h]),
    ];
    let along = [0., 1., 0.];
    let block = extrude(&profile, along, wide, 0., DraftCorner::default(), true).unwrap();
    let record = block.to_record().unwrap().0;
    let options = Options {
        freeform: true,
        threads: 1,
        tangent_edges: false,
        ..Options::default()
    };
    let scene = [Placement {
        body: 0,
        rotation: [Vec3::X, Vec3::Y, Vec3::Z],
        translation: Vec3::ZERO,
    }];
    let defs = [prepare(&record, &options).unwrap()];
    for d in [Vec3::X, Vec3::new(-1., 0., 0.)] {
        let view = View::new(d, Vec3::Z).unwrap();
        let drawing = hidden_lines(&defs, &scene, &view, &options, &|| false).unwrap();
        let outlines = drawing.lines.iter().map(|l| l.source);
        let outlines = outlines.filter(|s| matches!(s, Source::Silhouette { .. }));
        assert_eq!(outlines.count(), 0, "along {d:?}");
    }
}
