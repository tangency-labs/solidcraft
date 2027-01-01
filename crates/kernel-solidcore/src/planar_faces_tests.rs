#![allow(clippy::unwrap_used, clippy::panic)]
//! A wall swept along a spiral has a flat top and bottom that are B-spline faces: a join of two
//! such walls, whose tops and bottoms coincide.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::TAU;

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::*;

const WALL: f64 = 12.0;
const HEIGHT: f64 = 60.0;
/// How far the spiral moves out in one turn.
const PITCH: f64 = 22.0;

/// The centreline of the spiral that starts `start` radians round from +X at `radius`, `t` radians along.
fn centre(radius: f64, start: f64, t: f64) -> Vec3 {
    let (r, a) = (radius + PITCH / TAU * t, start + t);
    Vec3::new(r * a.det_cos(), r * a.det_sin(), 0.0)
}

/// A wall `WALL` thick and `HEIGHT` tall along that spiral for `turn` radians, in `stations` steps,
/// the profile square to the path.
fn spiral_wall(radius: f64, start: f64, turn: f64, stations: usize) -> Body {
    let path: Vec<Vec3> = (0..=stations).map(|i| centre(radius, start, turn * i as f64 / stations as f64)).collect();
    let tangent = (path[1] - path[0]).normalized().unwrap();
    // x up the wall, y across it: x cross y runs along the path.
    let plane = Plane { origin: path[0], x: Vec3::Z, y: tangent.cross(Vec3::Z) };
    let profile = Region2 {
        outer: Loop2::polygon(&[
            Vec2::new(0.0, -WALL / 2.0),
            Vec2::new(HEIGHT, -WALL / 2.0),
            Vec2::new(HEIGHT, WALL / 2.0),
            Vec2::new(0.0, WALL / 2.0),
        ]),
        holes: vec![],
    };
    crate::sweep_path(&plane, &profile, &path).unwrap()
}

/// Two such walls whose centrelines are 11 mm apart, so that they overlap by 1 mm; the second
/// starts a little further round, so that no end face lies in the other's.
fn two_walls(turn: f64, stations: usize) -> (Body, Body) {
    std::thread::scope(|scope| {
        let a = scope.spawn(|| spiral_wall(60.0, 0.0, turn, stations));
        let b = spiral_wall(71.0, 0.26, turn, stations);
        (a.join().unwrap(), b)
    })
}

/// The plan area of the union of the walls (each given as `(radius, start)`), by sampling every
/// 0.4 mm: a point is in a wall if it is within half its thickness of the wall's centreline and
/// not beyond either end (flat ends).
fn union_plan_area(walls: &[(f64, f64)], turn: f64) -> f64 {
    let half_w = WALL / 2.0;
    let half_w2 = half_w * half_w;
    struct PreparedWall {
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
        segs: Vec<(f64, f64, f64, f64, f64)>,
    }
    let prepared: Vec<PreparedWall> = walls
        .iter()
        .map(|&(r, s)| {
            let pts: Vec<Vec3> = (0..=400).map(|i| centre(r, s, turn * i as f64 / 400.0)).collect();
            let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
            for p in &pts {
                min_x = min_x.min(p.x);
                max_x = max_x.max(p.x);
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
            let segs = pts
                .windows(2)
                .map(|w| {
                    let dx = w[1].x - w[0].x;
                    let dy = w[1].y - w[0].y;
                    (w[0].x, w[0].y, dx, dy, 1.0 / (dx * dx + dy * dy))
                })
                .collect();
            PreparedWall { min_x: min_x - half_w, max_x: max_x + half_w, min_y: min_y - half_w, max_y: max_y + half_w, segs }
        })
        .collect();
    let inside = |wall: &PreparedWall, px: f64, py: f64| -> bool {
        if px < wall.min_x || px > wall.max_x || py < wall.min_y || py > wall.max_y {
            return false;
        }
        let mut best_dist2 = f64::INFINITY;
        let mut best_raw_s = 0.0;
        let mut best_j = 0usize;
        for (j, &(ax, ay, dx, dy, inv_len2)) in wall.segs.iter().enumerate() {
            let rx = px - ax;
            let ry = py - ay;
            let raw_s = (rx * dx + ry * dy) * inv_len2;
            let s = raw_s.clamp(0.0, 1.0);
            let ex = rx - dx * s;
            let ey = ry - dy * s;
            let dist2 = ex * ex + ey * ey;
            if dist2 < best_dist2 {
                best_dist2 = dist2;
                best_raw_s = raw_s;
                best_j = j;
            }
        }
        let beyond = (best_j == 0 && best_raw_s < 0.0) || (best_j + 1 == wall.segs.len() && best_raw_s > 1.0);
        best_dist2 <= half_w2 && !beyond
    };
    let h = 0.4;
    let n = (2.0 * 100.0 / h) as usize;
    let workers = std::thread::available_parallelism().map_or(2, |w| w.get()).min(8).min(n).max(1);
    let chunk = n.div_ceil(workers);
    let cells: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|w| {
                let start = w * chunk;
                let end = (start + chunk).min(n);
                let prepared = &prepared;
                scope.spawn(move || {
                    let mut local = 0usize;
                    for i in start..end {
                        let px = -100.0 + (i as f64 + 0.5) * h;
                        for j in 0..n {
                            let py = -100.0 + (j as f64 + 0.5) * h;
                            if prepared.iter().any(|wall| inside(wall, px, py)) {
                                local += 1;
                            }
                        }
                    }
                    local
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    });
    cells as f64 * h * h
}

/// The faces of `b` that are neither planes nor cylinders (the face types `measure` reports).
fn free_form_faces(b: &Body) -> usize {
    crate::measure(b).unwrap().merged.face_types.get("other").copied().unwrap_or(0)
}

fn join_checked(a: &Body, b: &Body, walls: &[(f64, f64)], turn: f64) {
    let (joined, want) = std::thread::scope(|scope| {
        let want = scope.spawn(|| HEIGHT * union_plan_area(walls, turn));
        let joined = boolean(a, b, BoolOp::Union).unwrap().unwrap();
        (joined, want.join().unwrap())
    });
    assert_eq!(joined.shell_count(), 1);
    assert!(joined.validity().is_empty(), "{:?}", joined.validity());
    // Decided in 2D: the walls come back as arcs, not as splines.
    assert_eq!(free_form_faces(&joined), 0);
    let got = joined.mesh(&crate::MeshTolerance::chord(1e-2)).unwrap().measure().volume;
    assert!((got - want).abs() < 5e-3 * want, "{got} vs {want}");
}

/// Two walls whose tops and bottoms coincide: the join is one solid with the walls as arcs.
#[test]
fn a_join_of_swept_walls_is_decided_in_2d() {
    let turn = 0.6;
    let (a, b) = two_walls(turn, 16);
    join_checked(&a, &b, &[(60.0, 0.0), (71.0, 0.26)], turn);
}

/// Two interleaved spirals, 0.75 turn, as in the snail: the second is the first turned half a turn.
#[test]
fn interleaved_spiral_walls_join() {
    let turn = 0.75 * TAU;
    let half = std::f64::consts::PI;
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| spiral_wall(60.0, 0.0, turn, 36));
        let b = spiral_wall(60.0, half, turn, 36);
        (a.join().unwrap(), b)
    });
    join_checked(&a, &b, &[(60.0, 0.0), (60.0, half)], turn);
}

/// An extrusion of a spline outline has plane caps already: a cut of it by a cylinder keeps the
/// exact spline wall, whatever the 2D route does for swept walls.
#[test]
fn a_cut_of_an_extruded_spline_keeps_its_spline_wall() {
    let p = Vec2::new;
    let line = |a: Vec2, b: Vec2| solidcore_record::Seg2::Line { a, b };
    let outline = Loop2 {
        segs: vec![
            line(p(0.0, 0.0), p(40.0, 0.0)),
            line(p(40.0, 0.0), p(40.0, 20.0)),
            solidcore_record::Seg2::Cubic { p0: p(40.0, 20.0), p1: p(30.0, 35.0), p2: p(10.0, 5.0), p3: p(0.0, 20.0) },
            line(p(0.0, 20.0), p(0.0, 0.0)),
        ],
    };
    let plate = crate::extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 10.0).unwrap().remove(0);
    assert_eq!(free_form_faces(&plate), 1);
    let hole = crate::cylinder(Vec3::new(20.0, 10.0, -1.0), Vec3::Z, 3.0, 12.0).unwrap();
    let cut = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
    assert_eq!(free_form_faces(&cut), 1);
    assert!(cut.face_count() < 12, "{}", cut.face_count());
}
