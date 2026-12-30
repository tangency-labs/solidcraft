//! The wall scan ([`crate::wall_scan`]) on members built from boxes and cylinders, root and
//! corner radii as rounded edges, every dimension exact. The face plane's coordinates are the
//! query's: `x`, `y` in the plane, `z = x × y` into the member.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test

use crate::blend::{blend, Blend, Corners};
use crate::boolean::boolean;
use crate::wall_scan::{
    wall_scan, WallQuery, WallRun, WallScan, WallVerdict, LINE_TOLERANCE, TAPER_COS,
};
use crate::{make_box, make_cylinder, session, Body, BooleanOp};

use WallVerdict::{Behind, CornerRadius, Flat, Off, Open, Proud, RootRadius};

fn fixes() {
    session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
}

fn union(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Union).unwrap().unwrap()
}

fn subtract(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
}

/// The edge of `b` through `p`.
fn edge_through(b: &Body, p: [f64; 3]) -> usize {
    let k = solidcore::Kernel::default();
    let brep = b.lock();
    let q = solidcore::Vec3::new(p[0], p[1], p[2]);
    brep.edge_list()
        .iter()
        .position(|&e| {
            solidcore::query::api_queries::edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
                < 1e-6
        })
        .unwrap()
}

/// The edges of `b` through `points`, rounded `r`.
fn round(b: &Body, points: &[[f64; 3]], r: f64) {
    let edges: Vec<usize> = points.iter().map(|&p| edge_through(b, p)).collect();
    blend(b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
}

/// An I-section along y from -150 to 150: flanges `b` wide and `tf` thick from z = 0 and up
/// to z = `h`, a web `tw` thick centred on x = 0, root radii `r`.
fn i_section(b: f64, h: f64, tw: f64, tf: f64, r: f64) -> Body {
    fixes();
    let near = make_box([-b / 2.0, -150.0, 0.0], [b, 300.0, tf]).unwrap();
    let web = make_box([-tw / 2.0, -150.0, tf], [tw, 300.0, h - 2.0 * tf]).unwrap();
    let far = make_box([-b / 2.0, -150.0, h - tf], [b, 300.0, tf]).unwrap();
    let body = union(union(near, web), far);
    let (x, z) = (tw / 2.0, [tf, h - tf]);
    round(
        &body,
        &[
            [x, 0.0, z[0]],
            [-x, 0.0, z[0]],
            [x, 0.0, z[1]],
            [-x, 0.0, z[1]],
        ],
        r,
    );
    body
}

/// The query on `face` with the plane through `origin` along `x` and `y`, the member along
/// world y, looking 500 deep and 5 in front.
fn query(face: usize, origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> WallQuery {
    WallQuery {
        faces: vec![face],
        origin,
        x,
        y,
        section_axis: [0.0, 1.0, 0.0],
        reach: 500.0,
        front: 5.0,
        points: Vec::new(),
        lines: Vec::new(),
    }
}

/// The record face the ray from `from` along `dir` meets first.
fn face_hit(b: &Body, from: [f64; 3], dir: [f64; 3]) -> usize {
    let (_, order) = b.to_record().unwrap();
    b.probe(&order, "wall_scan test", |p| {
        let mut hits = p.ray_hits(from, dir).unwrap();
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits[0].face.unwrap()
    })
    .unwrap()
}

/// The scan of `q` on `b`, and the body's zone tolerance.
fn scan(b: &Body, q: &WallQuery) -> (WallScan, f64) {
    let (_, order) = b.to_record().unwrap();
    b.probe(&order, "wall_scan test", |p| {
        (wall_scan(p, q).unwrap(), p.zone_tolerance())
    })
    .unwrap()
}

/// The flange's outside face of a UC-like section, in the plane z = 0.
fn uc_flange(points: Vec<[f64; 2]>) -> (WallScan, f64) {
    let b = i_section(200.0, 200.0, 8.0, 12.0, 10.0);
    let face = face_hit(&b, [50.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    q.points = points;
    scan(&b, &q)
}

#[test]
fn the_taper_limit_is_a_fourteen_percent_slope() {
    assert!((TAPER_COS - 1.0 / (1.0 + 0.14_f64 * 0.14).sqrt()).abs() < 1e-15);
}

#[test]
fn an_i_section_flange_is_behind_over_the_web_and_flat_beside_it() {
    let (s, _) = uc_flange(vec![[0.0, 0.0], [50.0, 0.0], [120.0, 0.0]]);
    assert_eq!(s.points, vec![Behind, Flat, Off], "{s:?}");
    assert!((s.thickness - 12.0).abs() < 1e-6, "{s:?}");
    assert!(!s.tube && !s.taper, "{s:?}");
}

#[test]
fn a_query_only_over_the_web_still_reads_behind() {
    // the wall comes from the body's back faces, not from the query's other points
    let (s, _) = uc_flange(vec![[0.0, 0.0]]);
    assert_eq!(s.points, vec![Behind], "{s:?}");
    assert!((s.thickness - 12.0).abs() < 1e-6, "{s:?}");
}

#[test]
fn an_i_section_web_has_root_radii_and_flanges() {
    let b = i_section(200.0, 400.0, 8.0, 12.0, 10.0);
    // the web's side at x = 4, the plane's y up the section's height, z = -x into the web
    let face = face_hit(&b, [10.0, 0.0, 200.0], [-1.0, 0.0, 0.0]);
    let mut q = query(face, [4.0, 0.0, 200.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
    q.points = vec![[0.0, 170.0], [0.0, 182.0], [0.0, 195.0]];
    let (s, _) = scan(&b, &q);
    assert_eq!(s.points, vec![Flat, RootRadius, Proud], "{s:?}");
    assert!((s.thickness - 8.0).abs() < 1e-6, "{s:?}");
}

#[test]
fn a_box_section_face_has_corner_radii_and_a_far_wall() {
    fixes();
    let outer = make_box([-100.0, -150.0, 0.0], [200.0, 300.0, 200.0]).unwrap();
    round(
        &outer,
        &[
            [100.0, 0.0, 0.0],
            [-100.0, 0.0, 0.0],
            [100.0, 0.0, 200.0],
            [-100.0, 0.0, 200.0],
        ],
        25.0,
    );
    let inner = make_box([-90.0, -151.0, 10.0], [180.0, 302.0, 180.0]).unwrap();
    let b = subtract(outer, inner);
    let face = face_hit(&b, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    q.points = vec![[0.0, 0.0], [90.0, 0.0]];
    let (s, _) = scan(&b, &q);
    assert_eq!(s.points, vec![Flat, CornerRadius], "{s:?}");
    assert!(s.tube, "{s:?}");
    // a flat ray leaves the tube by the far wall's outside, 200 deep; a radius gives no exit
    assert!(
        (s.exits[0] - 200.0).abs() < 1e-6 && s.exits[1] == 0.0,
        "{s:?}"
    );
    assert!((s.thickness - 10.0).abs() < 1e-6, "{s:?}");
}

#[test]
fn between_an_i_sections_flanges_is_open_not_a_tube() {
    // beside the web the ray passes the near flange, the open space and the far flange
    let (s, _) = uc_flange(vec![[50.0, 0.0]]);
    assert_eq!(s.points, vec![Flat], "{s:?}");
    assert!(!s.tube, "{s:?}");
    assert!((s.thickness - 12.0).abs() < 1e-6, "{s:?}");
    // the hole stops at the near flange: it leaves the member 12 deep
    assert!((s.exits[0] - 12.0).abs() < 1e-6, "{s:?}");
}

/// The two flange toes of an I-section 300 wide and deep at x = 150 (z 0..10 and 290..300),
/// coplanar faces of one body, as one mating face: a point on either toe is flat through the
/// flange's 300, a point between them, over the web 146 behind, is off. On one toe alone the
/// other reads off. Each toe is narrower than a cell of a back-face grid across both (25), and
/// neither holds one of its rays: the grid runs over each face's own box.
#[test]
fn both_flange_toes_as_one_face_are_flat_and_off_between() {
    let b = i_section(300.0, 300.0, 8.0, 10.0, 10.0);
    let low = face_hit(&b, [151.0, 0.0, 5.0], [-1.0, 0.0, 0.0]);
    let high = face_hit(&b, [151.0, 0.0, 295.0], [-1.0, 0.0, 0.0]);
    assert_ne!(low, high);
    // the plane's x up world z from z = 150, z = x × y into the member (−X)
    let mut q = query(high, [150.0, 0.0, 150.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    q.points = vec![[-145.0, 0.0], [145.0, 0.0], [0.0, 0.0]];
    let (one, _) = scan(&b, &q);
    assert_eq!(one.points, vec![Off, Flat, Off], "{one:?}");
    q.faces = vec![high, low];
    let (s, _) = scan(&b, &q);
    assert_eq!(s.points, vec![Flat, Flat, Off], "{s:?}");
    assert!((s.thickness - 300.0).abs() < 1e-6, "{s:?}");
    assert!(
        (s.exits[0] - 300.0).abs() < 1e-6 && (s.exits[1] - 300.0).abs() < 1e-6,
        "{s:?}"
    );
}

#[test]
fn a_stiffener_welded_behind_is_behind() {
    let plate = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 20.0]).unwrap();
    let rib = make_box([-5.0, -100.0, 20.0], [10.0, 200.0, 50.0]).unwrap();
    let b = union(plate, rib);
    let face = face_hit(&b, [40.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    q.points = vec![[0.0, 0.0], [40.0, 0.0]];
    let (s, _) = scan(&b, &q);
    assert_eq!(s.points, vec![Behind, Flat], "{s:?}");
    assert!((s.thickness - 20.0).abs() < 1e-6, "{s:?}");
}

/// A plate 100 x 100 from z = 0 whose back face rises `slope` along x through z = 20.
fn tapered_plate(slope: f64) -> Body {
    let plate = make_box([-50.0, -50.0, 0.0], [100.0, 100.0, 40.0]).unwrap();
    let cutter = make_box([-300.0, -300.0, 0.0], [600.0, 600.0, 600.0]).unwrap();
    let (c, s) = (
        1.0 / (1.0 + slope * slope).sqrt(),
        slope / (1.0 + slope * slope).sqrt(),
    );
    cutter
        .transform(&[
            [c, 0.0, s, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-s, 0.0, c, 0.0],
            [0.0, 0.0, 20.0, 1.0],
        ])
        .unwrap();
    subtract(plate, cutter)
}

#[test]
fn a_tapered_flange_is_flat_with_taper() {
    // 20 thick at the origin; a 20% slope is no back face, so no wall
    for (slope, want, taper, thick) in [(0.08, Flat, true, 20.0), (0.20, Behind, false, 0.0)] {
        let b = tapered_plate(slope);
        let face = face_hit(&b, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
        let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        q.points = vec![[0.0, 0.0]];
        let (s, _) = scan(&b, &q);
        assert_eq!(s.points, vec![want], "{slope}: {s:?}");
        assert_eq!(s.taper, taper, "{slope}: {s:?}");
        assert!((s.thickness - thick).abs() < 1e-6, "{slope}: {s:?}");
    }
}

#[test]
fn a_round_bar_lying_on_the_face_is_proud() {
    // a bar R 10 along y on the plate's face, its axis 8 in front of it: near its side the ray
    // enters the bar's convex face within its radius of the plane, which is no corner radius
    let plate = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 20.0]).unwrap();
    let bar = make_cylinder([0.0; 3], 10.0, 200.0).unwrap();
    bar.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [50.0, -100.0, -8.0, 1.0],
    ])
    .unwrap();
    let b = union(plate, bar);
    let face = face_hit(&b, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    q.front = 20.0;
    q.points = vec![[59.9, 0.0], [50.0, 0.0], [0.0, 0.0]];
    let (s, _) = scan(&b, &q);
    assert_eq!(s.points, vec![Proud, Proud, Flat], "{s:?}");
}

#[test]
fn an_existing_hole_reads_open() {
    let plate = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 20.0]).unwrap();
    let hole = make_cylinder([50.0, 0.0, -1.0], 11.0, 22.0).unwrap();
    let b = subtract(plate, hole);
    let face = face_hit(&b, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    q.points = vec![[50.0, 0.0], [0.0, 0.0], [150.0, 0.0]];
    let (s, _) = scan(&b, &q);
    assert_eq!(s.points, vec![Open, Flat, Off], "{s:?}");
}

#[test]
fn scan_line_runs_change_where_the_verdict_does() {
    let b = i_section(200.0, 200.0, 8.0, 12.0, 10.0);
    let face = face_hit(&b, [50.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    q.lines = vec![([-150.0, 0.0], [150.0, 0.0])];
    let (s, tol) = scan(&b, &q);
    assert_eq!(s.lines.len(), 1);
    let runs = &s.lines[0];
    let verdicts: Vec<WallVerdict> = runs.iter().map(|r| r.verdict).collect();
    assert_eq!(verdicts, vec![Off, Flat, Behind, Flat, Off], "{runs:?}");
    assert_eq!(runs[0].from, 0.0);
    // bisected to the line tolerance: the flange's edges at x = ±100 within it and two zone
    // tolerances; the root radii's tangent edges at x = ±14 within it and the edge's own band,
    // where the kernel names either face (about four, under the ten a run must span)
    for (run, x, within) in [
        (1, -100.0, 2.0),
        (2, -14.0, 10.0),
        (3, 14.0, 10.0),
        (4, 100.0, 2.0),
    ] {
        let at = -150.0 + 300.0 * runs[run].from;
        assert!(
            (at - x).abs() <= LINE_TOLERANCE + within * tol,
            "{x}: {at} (tolerance {tol})"
        );
    }
}

#[test]
fn a_query_the_kernel_refuses_is_none() {
    let b = make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap();
    let (_, order) = b.to_record().unwrap();
    let good = query(0, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let refused = b
        .probe(&order, "wall_scan test", |p| {
            let bad_face = WallQuery {
                faces: vec![0, 99],
                ..good.clone()
            };
            let no_face = WallQuery {
                faces: Vec::new(),
                ..good.clone()
            };
            let many_faces = WallQuery {
                faces: vec![0; 65],
                ..good.clone()
            };
            let nan = WallQuery {
                points: vec![[f64::NAN, 0.0]],
                ..good.clone()
            };
            let deep = WallQuery {
                reach: 2001.0,
                ..good.clone()
            };
            let many = WallQuery {
                lines: vec![([0.0; 2], [1.0, 0.0]); 257],
                ..good.clone()
            };
            [bad_face, no_face, many_faces, nan, deep, many].map(|q| wall_scan(p, &q).is_none())
        })
        .unwrap();
    assert_eq!(refused, [true; 6]);
}

/// A channel along y from -150 to 150, 200 deep and 75 wide: its web 8 thick from x = 0, its
/// flanges 12 thick reaching to x = 75, root radii 8. The web's inside face is at x = 8.
fn channel() -> Body {
    fixes();
    let web = make_box([0.0, -150.0, -100.0], [8.0, 300.0, 200.0]).unwrap();
    let low = make_box([8.0, -150.0, -100.0], [67.0, 300.0, 12.0]).unwrap();
    let high = make_box([8.0, -150.0, 88.0], [67.0, 300.0, 12.0]).unwrap();
    let body = union(union(web, low), high);
    round(&body, &[[8.0, 0.0, -88.0], [8.0, 0.0, 88.0]], 8.0);
    body
}

#[test]
fn a_channel_webs_scan_lines_cost_few_rays() {
    // 10 lines up the web's inside face, 230 long, 2 apart along the channel: off, the flange
    // proud, the root radius, the flat web and back again
    let b = channel();
    let face = face_hit(&b, [20.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
    let mut q = query(face, [8.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    q.front = 170.0;
    q.lines = (0..10)
        .map(|i| {
            let y = -60.0 + 2.0 * f64::from(i);
            ([-115.0, y], [115.0, y])
        })
        .collect();
    let (_, order) = b.to_record().unwrap();
    let (s, rays) = b
        .probe(&order, "wall_scan test", |p| {
            (wall_scan(p, &q).unwrap(), p.rays())
        })
        .unwrap();
    for runs in &s.lines {
        let verdicts: Vec<WallVerdict> = runs.iter().map(|r| r.verdict).collect();
        assert_eq!(
            verdicts,
            vec![Off, Proud, RootRadius, Flat, RootRadius, Proud, Off],
            "{runs:?}"
        );
        // the flanges' tips at ±100 and inner faces at ±88 within 0.01
        for (run, x) in [(1, -100.0), (2, -88.0), (5, 88.0), (6, 100.0)] {
            let at = -115.0 + 230.0 * runs[run].from;
            assert!((at - x).abs() <= LINE_TOLERANCE, "{x}: {at}");
        }
    }
    // about 2 295 before line boundaries were bisected to LINE_TOLERANCE and the off rays
    // kept clear of the face (145 for the back faces, 215 a line); 1 604 after
    assert!(rays < 1_900, "{rays} rays");
}

#[test]
fn a_point_over_a_chamfered_edge_of_the_face_is_off() {
    // a 45° chamfer 5 on the face's edge at x = 100: at x = 97.5 the ray enters the chamfer
    // 2.5 behind the plane, shallower than half the 20 wall, and must not start its off rays
    // inside the material
    let plate = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 20.0]).unwrap();
    let edge = edge_through(&plate, [100.0, 0.0, 0.0]);
    blend(
        &plate,
        Blend::Chamfer,
        &[edge],
        &[5.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let face = face_hit(&plate, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    q.points = vec![[97.5, 0.0], [0.0, 0.0]];
    let (s, _) = scan(&plate, &q);
    assert_eq!(s.points, vec![Off, Flat], "{s:?}");
}

#[test]
fn a_holed_faces_open_and_off_cost_few_rays() {
    // a 200 square plate 20 thick with two Ø22 holes at x = ±50: each hole's centre and 16 rim
    // points 9 out, and 4 lines across both holes and past the plate's edges
    let plate = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 20.0]).unwrap();
    let left = make_cylinder([-50.0, 0.0, -1.0], 11.0, 22.0).unwrap();
    let right = make_cylinder([50.0, 0.0, -1.0], 11.0, 22.0).unwrap();
    let b = subtract(subtract(plate, left), right);
    let face = face_hit(&b, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    for cx in [-50.0, 50.0] {
        q.points.push([cx, 0.0]);
        for i in 0..16 {
            let a = f64::from(i) * std::f64::consts::PI / 8.0;
            q.points.push([cx + 9.0 * a.cos(), 9.0 * a.sin()]);
        }
    }
    q.points.push([150.0, 0.0]);
    q.lines = [-6.0, -2.0, 2.0, 6.0]
        .iter()
        .map(|&y| ([-150.0, y], [150.0, y]))
        .collect();
    let (_, order) = b.to_record().unwrap();
    let (s, rays) = b
        .probe(&order, "wall_scan test", |p| {
            (wall_scan(p, &q).unwrap(), p.rays())
        })
        .unwrap();
    let (last, open) = s.points.split_last().unwrap();
    assert!(open.iter().all(|&v| v == Open), "{s:?}");
    assert_eq!(*last, Off);
    for runs in &s.lines {
        let verdicts: Vec<WallVerdict> = runs.iter().map(|r| r.verdict).collect();
        assert_eq!(
            verdicts,
            vec![Off, Flat, Open, Flat, Open, Flat, Off],
            "{runs:?}"
        );
    }
    // 1 368 when Open and Off were told apart by rays along the plane, 655 by the face's loops
    assert!(rays < 900, "{rays} rays");
}

#[test]
fn each_scan_line_reads_the_same_alone_or_after_others() {
    // A box tube along y (200 × 200, wall 10) with a round pad R 15 along the far wall's inside
    // at x 40, and a window through the +x side wall for y < 0. Over the pad a ray crosses the
    // hollow between the near wall and the pad: open through the window for y < 0, enclosed
    // (a tube, whose far wall is the curved pad there: behind) for y > 0. A line's runs are its
    // own, so the line at y 75 reads the pad behind whether or not the line at y -75 came first.
    fixes();
    let outer = make_box([-100.0, -150.0, 0.0], [200.0, 300.0, 200.0]).unwrap();
    let inner = make_box([-90.0, -151.0, 10.0], [180.0, 302.0, 180.0]).unwrap();
    let pad = make_cylinder([0.0; 3], 15.0, 300.0).unwrap();
    pad.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [40.0, -150.0, 190.0, 1.0],
    ])
    .unwrap();
    let window = make_box([85.0, -151.0, 50.0], [20.0, 151.0, 100.0]).unwrap();
    let b = subtract(union(subtract(outer, inner), pad), window);
    let face = face_hit(&b, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    let mut q = query(face, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let (open, closed) = (
        ([-80.0, -75.0], [80.0, -75.0]),
        ([-80.0, 75.0], [80.0, 75.0]),
    );
    q.lines = vec![closed];
    let (alone, _) = scan(&b, &q);
    let verdicts = |runs: &[WallRun]| runs.iter().map(|r| r.verdict).collect::<Vec<_>>();
    assert_eq!(
        verdicts(&alone.lines[0]),
        vec![Flat, Behind, Flat],
        "{alone:?}"
    );
    q.lines = vec![open, closed];
    let (both, _) = scan(&b, &q);
    assert_eq!(verdicts(&both.lines[0]), vec![Flat], "{both:?}");
    assert_eq!(both.lines[1], alone.lines[0]);
}
