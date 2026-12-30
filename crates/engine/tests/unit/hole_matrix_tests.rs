//! The hole matrix: every way of placing a hole (on a face, at sketch points; top, bottom and side
//! faces, faces pointing -Z, offset planes, the XY/XZ/YZ planes, curved faces, near edges, several
//! points, mirrored and patterned bodies, neighbouring bodies, thin plates), every hole type
//! (simple, drilled, counterbore, countersink, tapped, clearance) and extent (blind, through all,
//! to a face or point), editing a hole and undoing it, and designs saved by 0.9.0.
//!
//! Each case asserts what a machinist would check: the drill goes into the material (the axis
//! probe was solid before and is empty after), the bore sits on its axis (material just outside
//! its radius), a blind hole stops where it should, the removed volume against its analytic
//! value, the change in face count, and that every body is still one closed, valid solid.
//!
//! Ratchet: cases that fail today are listed in `tests/hole_matrix/known_failures.txt`. A listed
//! case that passes fails the test (take it off the list), and so does an unlisted one that fails.
//! `HOLE_MATRIX_BLESS=1 cargo test -p solidcraft-engine hole_matrix` rewrites the list.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

const KNOWN_FAILURES: &str = include_str!("../../../../tests/hole_matrix/known_failures.txt");

fn run(s: &mut Session, id: &str, p: Value) -> Result<Value, String> {
    s.execute(id, &p).map_err(|e| format!("{id} {p}: {e}"))
}

fn measure(s: &mut Session) -> Result<(f64, i64), String> {
    let m = run(s, "inspect.measure", json!({}))?;
    let v = m["total"]["volume_mm3"].as_f64().ok_or("no volume")?;
    let f = m["total"]["faces"].as_i64().ok_or("no face count")?;
    Ok((v, f))
}

fn solid_at(s: &Session, p: Vec3) -> bool {
    s.model.state().bodies.iter().any(|b| b.body.classify_point(p).unwrap() == solidcraft_kernel::PointClass::Inside)
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// One drilled spot: where the axis meets the surface, which way it drills (into the material),
/// how far a probe along the axis may go and still be inside the bore, and how deep a blind hole
/// ends (a probe just past it is solid again).
#[derive(Clone, Copy)]
struct Spot {
    entry: [f64; 3],
    dir: [f64; 3],
    probe: f64,
    bottom: Option<f64>,
}

fn spot(entry: [f64; 3], dir: [f64; 3], probe: f64, bottom: Option<f64>) -> Spot {
    Spot { entry, dir, probe, bottom }
}

struct Case {
    name: &'static str,
    /// The part before the hole, as commands.
    setup: Vec<(&'static str, Value)>,
    /// The hole command (or a design file to open instead: see `open`).
    hole: Value,
    /// A design saved by an earlier release to open instead of running `setup` and `hole`; the
    /// volume before the hole is then `start`.
    open: Option<&'static str>,
    start: Option<f64>,
    removed: f64,
    /// The change in the (merged) face count, where it is fixed.
    faces: Option<i64>,
    radius: f64,
    spots: Vec<Spot>,
    /// Commands after the hole (an edit, an undo), and the removed volume after them.
    after: Vec<(&'static str, Value)>,
    removed_after: Option<f64>,
}

impl Case {
    fn new(name: &'static str, setup: Vec<(&'static str, Value)>, hole: Value, removed: f64, radius: f64, spots: Vec<Spot>) -> Case {
        Case { name, setup, hole, open: None, start: None, removed, faces: None, radius, spots, after: Vec::new(), removed_after: None }
    }
    fn faces(mut self, n: i64) -> Case {
        self.faces = Some(n);
        self
    }
    fn then(mut self, cmds: Vec<(&'static str, Value)>, removed: f64) -> Case {
        self.after = cmds;
        self.removed_after = Some(removed);
        self
    }
}

// ---- parts ---------------------------------------------------------------------------------

fn rect_extrude(plane: Value, p0: [f64; 2], p1: [f64; 2], extent: Value, body: &str) -> Vec<(&'static str, Value)> {
    let mut e = json!({"sketch": format!("S{body}"), "body_name": body, "operation": "new"});
    if let (Some(m), Some(x)) = (e.as_object_mut(), extent.as_object()) {
        m.extend(x.clone());
    }
    vec![
        ("sketch.create", json!({"plane": plane, "name": format!("S{body}")})),
        ("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1})),
        ("sketch.finish", json!({})),
        ("solid.extrude", e),
    ]
}

/// A 40 x 30 x 20 block sketched on XY and extruded up (z 0..20): 24000 mm³.
fn block() -> Vec<(&'static str, Value)> {
    rect_extrude(json!("XY"), [0.0, 0.0], [40.0, 30.0], json!({"distance": 20}), "B")
}

fn lifted(z: f64) -> Value {
    json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]})
}

fn points(plane: Value, at: &[[f64; 2]]) -> Vec<(&'static str, Value)> {
    let mut v = vec![("sketch.create", json!({"plane": plane, "name": "P"}))];
    for (i, p) in at.iter().enumerate() {
        v.push(("sketch.point", json!({"point": p, "id": format!("q{i}")})));
    }
    v.push(("sketch.finish", json!({})));
    v
}

fn with(mut a: Vec<(&'static str, Value)>, b: Vec<(&'static str, Value)>) -> Vec<(&'static str, Value)> {
    a.extend(b);
    a
}

fn hole(extra: Value) -> Value {
    let mut p = json!({"diameter": 6, "name": "H"});
    if let (Some(m), Some(x)) = (p.as_object_mut(), extra.as_object()) {
        m.extend(x.clone());
    }
    p
}

fn edit(set: Value) -> (&'static str, Value) {
    ("timeline.edit", json!({"feature": "H", "set": set}))
}

// ---- analytic volumes ----------------------------------------------------------------------

fn cyl(r: f64, h: f64) -> f64 {
    PI * r * r * h
}

/// The drill point of a 118° drill on a hole of radius r.
fn tip(r: f64) -> f64 {
    let h = r / (59.0f64.to_radians()).det_tan();
    PI * r * r * h / 3.0
}

/// A countersink of top radius `rc`, 90° included, over a hole of radius r: the cone frustum.
fn csink(rc: f64, r: f64) -> (f64, f64) {
    let h = rc - r;
    (PI * h / 3.0 * (rc * rc + rc * r + r * r), h)
}

/// The part of a disc of radius r whose centre is `a` inside a straight edge.
fn disc_inside(r: f64, a: f64) -> f64 {
    PI * r * r - (r * r * (a / r).det_acos() - a * (r * r - a * a).sqrt())
}

/// A radial hole of radius r, `depth` deep, drilled into a cylinder of radius `rr` from its
/// surface: the material between the surface and the bottom, over the bore's disc.
fn radial(rr: f64, r: f64, depth: f64) -> f64 {
    let n = 2000;
    let mut sum = 0.0;
    let h = 2.0 * r / n as f64;
    for i in 0..n {
        let y = -r + (i as f64 + 0.5) * h;
        let w = 2.0 * (r * r - y * y).max(0.0).sqrt();
        sum += w * ((rr * rr - y * y).sqrt() - (rr - depth)) * h;
    }
    sum
}

/// The bridge layers of a counterbore of radius `rc` over a hole of radius r: one 0.2 mm layer of
/// the slot (out to the counterbore wall) and one of the square, both 0.02 mm wider than the
/// hole, each less the bore's disc.
fn bridges(rc: f64, r: f64) -> f64 {
    let q = r + 0.01;
    let slot = 2.0 * (q * (rc * rc - q * q).sqrt() + rc * rc * (q / rc).det_asin());
    0.2 * (slot - PI * r * r) + 0.2 * (4.0 * q * q - PI * r * r)
}

// ---- the cases -------------------------------------------------------------------------------

const DOWN: [f64; 3] = [0.0, 0.0, -1.0];
const UP: [f64; 3] = [0.0, 0.0, 1.0];

fn cases() -> Vec<Case> {
    let r = 3.0;
    let blind = cyl(r, 10.0);
    let thru = cyl(r, 20.0);
    let mut c = vec![
        // Placement on the faces of a block on XY.
        Case::new(
            "face/top/simple/blind",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/top/simple/through",
            block(),
            hole(json!({"position": [20, 15, 20]})),
            thru,
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 20.0, None)],
        )
        .faces(1),
        Case::new(
            "face/bottom/simple/blind",
            block(),
            hole(json!({"position": [20, 15, 0], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/side+x/simple/blind",
            block(),
            hole(json!({"position": [40, 15, 10], "depth": 10})),
            blind,
            r,
            vec![spot([40.0, 15.0, 10.0], [-1.0, 0.0, 0.0], 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/side-x/simple/blind",
            block(),
            hole(json!({"position": [0, 15, 10], "depth": 10})),
            blind,
            r,
            vec![spot([0.0, 15.0, 10.0], [1.0, 0.0, 0.0], 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/side+y/simple/blind",
            block(),
            hole(json!({"position": [20, 30, 10], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 30.0, 10.0], [0.0, -1.0, 0.0], 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/side-y/simple/through",
            block(),
            hole(json!({"position": [20, 0, 10]})),
            cyl(r, 30.0),
            r,
            vec![spot([20.0, 0.0, 10.0], [0.0, 1.0, 0.0], 30.0, None)],
        )
        .faces(1),
        // A block extruded down from XY (z -20..0): its top lies on XY, its bottom faces -Z.
        Case::new(
            "face/below-xy/top/blind",
            rect_extrude(json!("XY"), [0.0, 0.0], [40.0, 30.0], json!({"distance": 20, "direction": "negative"}), "B"),
            hole(json!({"position": [20, 15, 0], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 0.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/below-xy/bottom-z/blind",
            rect_extrude(json!("XY"), [0.0, 0.0], [40.0, 30.0], json!({"distance": 20, "direction": "negative"}), "B"),
            hole(json!({"position": [20, 15, -20], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, -20.0], UP, 10.0, Some(10.0))],
        )
        .faces(2),
        // A thin plate on XY (150 x 100 x 1.5): both faces lie within the old plane-matching band.
        Case::new(
            "face/thin-plate/bottom/blind",
            rect_extrude(json!("XY"), [0.0, 0.0], [150.0, 100.0], json!({"distance": 1.5}), "B"),
            hole(json!({"position": [50, 50, 0], "depth": 1})),
            cyl(r, 1.0),
            r,
            vec![spot([50.0, 50.0, 0.0], UP, 1.0, Some(1.0))],
        )
        .faces(2),
        Case::new(
            "face/thin-plate/top/blind",
            rect_extrude(json!("XY"), [0.0, 0.0], [150.0, 100.0], json!({"distance": 1.5}), "B"),
            hole(json!({"position": [50, 50, 1.5], "depth": 1})),
            cyl(r, 1.0),
            r,
            vec![spot([50.0, 50.0, 1.5], DOWN, 1.0, Some(1.0))],
        )
        .faces(2),
        // Another body elsewhere with a face in the same plane, facing the other way.
        Case::new(
            "face/neighbour-coplanar/top/blind",
            with(block(), rect_extrude(lifted(20.0), [60.0, 0.0], [80.0, 30.0], json!({"distance": 20}), "N")),
            hole(json!({"position": [20, 15, 20], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/neighbour-coplanar/bottom/blind",
            with(block(), rect_extrude(lifted(-20.0), [60.0, 0.0], [80.0, 30.0], json!({"distance": 20}), "N")),
            hole(json!({"position": [20, 15, 0], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 10.0, Some(10.0))],
        )
        .faces(2),
        // On an offset plane (z 10..30).
        Case::new(
            "face/offset-plane/bottom/blind",
            rect_extrude(lifted(10.0), [0.0, 0.0], [40.0, 30.0], json!({"distance": 20}), "B"),
            hole(json!({"position": [20, 15, 10], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 10.0], UP, 10.0, Some(10.0))],
        )
        .faces(2),
        // Bodies made by mirror and pattern.
        Case::new(
            "face/mirrored-body/bottom-z/blind",
            with(block(), vec![("solid.mirror", json!({"bodies": ["B"], "plane": "XY"}))]),
            hole(json!({"position": [20, 15, -20], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, -20.0], UP, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/mirrored-body/side/blind",
            with(block(), vec![("solid.mirror", json!({"bodies": ["B"], "plane": "XY"}))]),
            hole(json!({"position": [0, 15, -10], "depth": 10})),
            blind,
            r,
            vec![spot([0.0, 15.0, -10.0], [1.0, 0.0, 0.0], 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/patterned-body/bottom/blind",
            with(block(), vec![("solid.pattern.rectangular", json!({"bodies": ["B"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50}))]),
            hole(json!({"position": [20, 15, 50], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 50.0], UP, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "face/patterned-body/top/blind",
            with(block(), vec![("solid.pattern.rectangular", json!({"bodies": ["B"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50}))]),
            hole(json!({"position": [20, 15, 70], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 70.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(2),
        // Near an edge: the bore breaks out of the side (a 10 mm hole 3 mm in from x = 0).
        Case::new(
            "face/near-edge/through",
            block(),
            json!({"position": [3, 15, 20], "diameter": 10, "name": "H"}),
            disc_inside(5.0, 3.0) * 20.0,
            5.0,
            vec![spot([3.0, 15.0, 20.0], DOWN, 20.0, None)],
        ),
        // On a curved face: radial, into the material (a 20 mm round bar, 40 long, on XY).
        Case::new(
            "face/curved/radial/blind",
            vec![("solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar"}))],
            json!({"position": [10, 0, 20], "diameter": 4, "depth": 5, "name": "H"}),
            radial(10.0, 2.0, 5.0),
            2.0,
            vec![spot([10.0, 0.0, 20.0], [-1.0, 0.0, 0.0], 5.0, Some(5.0))],
        ),
        Case::new(
            "face/curved/radial-direction-given/blind",
            vec![("solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar"}))],
            json!({"position": [10, 0, 20], "direction": [-1, 0, 0], "diameter": 4, "depth": 5, "name": "H"}),
            radial(10.0, 2.0, 5.0),
            2.0,
            vec![spot([10.0, 0.0, 20.0], [-1.0, 0.0, 0.0], 5.0, Some(5.0))],
        ),
        // Hole types.
        Case::new(
            "type/drilled/blind",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10, "type": "drilled"})),
            blind + tip(r),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0 + r / 59f64.to_radians().det_tan()))],
        )
        .faces(2),
        Case::new(
            "type/counterbore/blind",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10, "type": "counterbore", "cb_diameter": 12, "cb_depth": 3})),
            cyl(6.0, 3.0) + cyl(r, 7.0),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(4),
        Case::new(
            "type/counterbore/through",
            block(),
            hole(json!({"position": [20, 15, 20], "type": "counterbore", "cb_diameter": 12, "cb_depth": 3})),
            cyl(6.0, 3.0) + cyl(r, 17.0),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 20.0, None)],
        )
        .faces(3),
        Case::new(
            "type/counterbore-bridged/blind",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10, "type": "counterbore", "cb_diameter": 12, "cb_depth": 3, "bridge": "0.2 mm"})),
            cyl(6.0, 3.0) + cyl(r, 7.0) + bridges(6.0, r),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(12),
        Case::new(
            "type/counterbore-bridged/blind-drill-point",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10, "type": "counterbore", "cb_diameter": 12, "cb_depth": 3, "tip_angle": "118 deg", "bridge": "0.2 mm"})),
            cyl(6.0, 3.0) + cyl(r, 7.0) + tip(r) + bridges(6.0, r),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0 + r / 59f64.to_radians().det_tan()))],
        )
        .faces(12),
        Case::new(
            "type/counterbore-bridged/through",
            block(),
            hole(json!({"position": [20, 15, 20], "type": "counterbore", "cb_diameter": 12, "cb_depth": 3, "bridge": "0.2 mm"})),
            cyl(6.0, 3.0) + cyl(r, 17.0) + bridges(6.0, r),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 20.0, None)],
        )
        .faces(11),
        Case::new(
            "type/countersink/blind",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10, "type": "countersink", "cs_diameter": 12})),
            csink(6.0, r).0 + cyl(r, 10.0 - csink(6.0, r).1),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(3),
        Case::new(
            "type/countersink/through-bottom",
            block(),
            hole(json!({"position": [20, 15, 0], "type": "countersink", "cs_diameter": 12})),
            csink(6.0, r).0 + cyl(r, 20.0 - csink(6.0, r).1),
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 20.0, None)],
        )
        .faces(2),
        Case::new(
            "type/countersink-head-clearance/blind",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10, "type": "countersink", "cs_diameter": 12, "head_clearance": "1.5 mm"})),
            cyl(6.0, 1.5) + csink(6.0, r).0 + cyl(r, 10.0 - 1.5 - csink(6.0, r).1),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(4),
        Case::new(
            "type/countersink-head-clearance/through-bottom",
            block(),
            hole(json!({"position": [20, 15, 0], "type": "countersink", "cs_diameter": 12, "head_clearance": "1.5 mm"})),
            cyl(6.0, 1.5) + csink(6.0, r).0 + cyl(r, 20.0 - 1.5 - csink(6.0, r).1),
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 20.0, None)],
        )
        .faces(3),
        Case::new(
            "type/tapped-m6/blind",
            block(),
            json!({"position": [20, 15, 20], "thread": "M6", "depth": 10, "name": "H"}),
            cyl(2.5, 10.0),
            2.5,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "type/clearance-m6/through",
            block(),
            json!({"position": [20, 15, 20], "clearance": "M6", "name": "H"}),
            cyl(3.3, 20.0),
            3.3,
            vec![spot([20.0, 15.0, 20.0], DOWN, 20.0, None)],
        )
        .faces(1),
        // A counterbore for the screw's head: ISO 4762 M4 (dk 7, k 4) plus the 0.5 mm gap.
        Case::new(
            "type/counterbore-head-m4/through",
            block(),
            json!({"position": [20, 15, 20], "clearance": "M4", "head": "ISO 4762", "name": "H"}),
            cyl(4.0, 4.5) + cyl(2.25, 15.5),
            2.25,
            vec![spot([20.0, 15.0, 20.0], DOWN, 20.0, None)],
        )
        .faces(3),
        // Extents: to an object.
        Case::new(
            "extent/to-face/bottom",
            block(),
            hole(json!({"position": [20, 15, 20], "to": [35, 25, 0]})),
            thru,
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 20.0, None)],
        )
        .faces(1),
        Case::new(
            "extent/to-point",
            block(),
            hole(json!({"position": [20, 15, 20], "to": [5, 5, 8]})),
            cyl(r, 12.0),
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 12.0, Some(12.0))],
        )
        .faces(2),
        // At sketch points.
        Case::new(
            "points/top-face/blind/three",
            with(block(), points(lifted(20.0), &[[8.0, 8.0], [20.0, 15.0], [32.0, 22.0]])),
            hole(json!({"sketch": "P", "points": ["q0", "q1", "q2"], "depth": 10})),
            3.0 * blind,
            r,
            vec![
                spot([8.0, 8.0, 20.0], DOWN, 10.0, Some(10.0)),
                spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0)),
                spot([32.0, 22.0, 20.0], DOWN, 10.0, Some(10.0)),
            ],
        )
        .faces(6),
        Case::new(
            "points/xy-under-part/blind",
            with(block(), points(json!("XY"), &[[10.0, 10.0], [30.0, 20.0]])),
            hole(json!({"sketch": "P", "points": ["q0", "q1"], "depth": 10})),
            2.0 * blind,
            r,
            vec![spot([10.0, 10.0, 0.0], UP, 10.0, Some(10.0)), spot([30.0, 20.0, 0.0], UP, 10.0, Some(10.0))],
        )
        .faces(4),
        Case::new(
            "points/xy-under-part/through",
            with(block(), points(json!("XY"), &[[10.0, 10.0]])),
            hole(json!({"sketch": "P", "points": ["q0"]})),
            thru,
            r,
            vec![spot([10.0, 10.0, 0.0], UP, 20.0, None)],
        )
        .faces(1),
        Case::new(
            "points/below-part-air-gap/blind",
            with(block(), points(lifted(-5.0), &[[10.0, 10.0]])),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 15})),
            cyl(r, 15.0),
            r,
            vec![spot([10.0, 10.0, 0.0], UP, 15.0, Some(15.0))],
        )
        .faces(2),
        // Inside the part the holes go down from the top; Flip drills up from the bottom.
        Case::new(
            "points/mid-plane/blind",
            with(block(), points(lifted(10.0), &[[10.0, 10.0]])),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 5})),
            cyl(r, 5.0),
            r,
            vec![spot([10.0, 10.0, 20.0], DOWN, 5.0, Some(5.0))],
        )
        .faces(2),
        Case::new(
            "points/mid-plane/flip",
            with(block(), points(lifted(10.0), &[[10.0, 10.0]])),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 5, "flip": true})),
            cyl(r, 5.0),
            r,
            vec![spot([10.0, 10.0, 0.0], UP, 5.0, Some(5.0))],
        )
        .faces(2)
        // Saved and opened again, it still drills up.
        .then(Vec::new(), cyl(r, 5.0)),
        Case::new(
            "points/xy-over-part-below-xy/blind",
            with(
                rect_extrude(json!("XY"), [0.0, 0.0], [40.0, 30.0], json!({"distance": 20, "direction": "negative"}), "B"),
                points(json!("XY"), &[[10.0, 10.0]]),
            ),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 10})),
            blind,
            r,
            vec![spot([10.0, 10.0, 0.0], DOWN, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "points/offset-plane/blind",
            with(rect_extrude(lifted(10.0), [0.0, 0.0], [40.0, 30.0], json!({"distance": 20}), "B"), points(lifted(10.0), &[[10.0, 10.0]])),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 10})),
            blind,
            r,
            vec![spot([10.0, 10.0, 10.0], UP, 10.0, Some(10.0))],
        )
        .faces(2),
        Case::new(
            "points/xz-plane/blind",
            with(rect_extrude(json!("XZ"), [0.0, 0.0], [40.0, 20.0], json!({"distance": 30}), "B"), points(json!("XZ"), &[[10.0, 10.0]])),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 10})),
            blind,
            r,
            Vec::new(),
        )
        .faces(2),
        Case::new(
            "points/yz-plane/blind",
            with(rect_extrude(json!("YZ"), [0.0, 0.0], [30.0, 20.0], json!({"distance": 40}), "B"), points(json!("YZ"), &[[10.0, 10.0]])),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 10})),
            blind,
            r,
            Vec::new(),
        )
        .faces(2),
        Case::new(
            "points/counterbore-from-bottom",
            with(block(), points(json!("XY"), &[[20.0, 15.0]])),
            hole(json!({"sketch": "P", "points": ["q0"], "depth": 10, "type": "counterbore", "cb_diameter": 12, "cb_depth": 3})),
            cyl(6.0, 3.0) + cyl(r, 7.0),
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 10.0, Some(10.0))],
        )
        .faces(4),
        // Editing a hole, then rebuilding; undoing it.
        Case::new(
            "edit/diameter",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .then(vec![edit(json!({"diameter": "8"}))], cyl(4.0, 10.0)),
        Case::new(
            "edit/depth",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .then(vec![edit(json!({"depth": "15"}))], cyl(r, 15.0)),
        Case::new(
            "edit/to-through-all",
            block(),
            hole(json!({"position": [20, 15, 20], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))],
        )
        .then(vec![edit(json!({"depth": null}))], thru),
        Case::new(
            "edit/type-counterbore",
            block(),
            hole(json!({"position": [20, 15, 0], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 10.0, Some(10.0))],
        )
        .then(vec![edit(json!({"hole": {"type": "counterbore", "cb_diameter": "12", "cb_depth": "3"}}))], cyl(6.0, 3.0) + cyl(r, 7.0)),
        Case::new(
            "edit/part-grows",
            block(),
            hole(json!({"position": [20, 15, 0], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 10.0, Some(10.0))],
        )
        .then(vec![("timeline.edit", json!({"feature": "Extrude1", "set": {"extent": {"distance": "30"}}}))], blind),
        Case::new(
            "undo",
            block(),
            hole(json!({"position": [20, 15, 0], "depth": 10})),
            blind,
            r,
            vec![spot([20.0, 15.0, 0.0], UP, 10.0, Some(10.0))],
        )
        .then(vec![("edit.undo", json!({}))], 0.0),
    ];
    // Designs saved by 0.9.0 (format 17), opened as they are.
    let old = |name, file, start, removed, sp: Spot| Case {
        name,
        setup: Vec::new(),
        hole: Value::Null,
        open: Some(file),
        start: Some(start),
        removed,
        faces: None,
        radius: r,
        spots: vec![sp],
        after: Vec::new(),
        removed_after: None,
    };
    c.push(old("old-0.9/top/blind", "top_blind", 24_000.0, blind, spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))));
    c.push(old("old-0.9/points-top/blind", "points_top_blind", 24_000.0, 2.0 * blind, spot([10.0, 10.0, 20.0], DOWN, 10.0, Some(10.0))));
    c.push(old("old-0.9/mirrored/bottom", "mirror_bottom_blind", 48_000.0, blind, spot([20.0, 15.0, -20.0], UP, 10.0, Some(10.0))));
    c.push(old("old-0.9/neighbour-coplanar/top", "neighbour_top_blind", 36_000.0, blind, spot([20.0, 15.0, 20.0], DOWN, 10.0, Some(10.0))));
    c.push(old("old-0.9/thin-plate/bottom", "thin_plate_bottom_blind", 22_500.0, cyl(r, 1.0), spot([50.0, 50.0, 0.0], UP, 1.0, Some(1.0))));
    c
}

fn old_design(name: &str) -> Option<&'static str> {
    Some(match name {
        "top_blind" => include_str!("../../../../tests/hole_matrix/old-0.9/top_blind.json"),
        "points_top_blind" => include_str!("../../../../tests/hole_matrix/old-0.9/points_top_blind.json"),
        "mirror_bottom_blind" => include_str!("../../../../tests/hole_matrix/old-0.9/mirror_bottom_blind.json"),
        "neighbour_top_blind" => include_str!("../../../../tests/hole_matrix/old-0.9/neighbour_top_blind.json"),
        "thin_plate_bottom_blind" => include_str!("../../../../tests/hole_matrix/old-0.9/thin_plate_bottom_blind.json"),
        _ => return None,
    })
}

/// The volume tolerance: half a percent of the removed volume, at least 0.3 mm³, and at least
/// 1e-4 of the part (curved faces are measured on their mesh, before and after).
fn close(a: f64, b: f64, part: f64) -> bool {
    (a - b).abs() <= (b.abs() * 0.005).max(0.3).max(part.abs() * 1e-4)
}

fn check(case: &Case) -> Result<(), String> {
    let (mut s, start, faces0) = match case.open {
        Some(file) => {
            let text = old_design(file).ok_or("no such design")?;
            let doc = solidcraft_doc::Document::from_json(text).map_err(|e| format!("open: {e}"))?;
            let s = crate::session_new(doc);
            (s, case.start.unwrap_or_default(), None)
        }
        None => {
            let mut s = crate::session();
            for (id, p) in &case.setup {
                run(&mut s, id, p.clone())?;
            }
            let (v, f) = measure(&mut s)?;
            (s, v, Some(f))
        }
    };
    // Before the hole: every probe along an axis is in the material (the drill goes into it).
    let probes: Vec<(Vec3, Vec3, Spot)> = case
        .spots
        .iter()
        .map(|sp| {
            let (e, d) = (v3(sp.entry), v3(sp.dir));
            (e, d, *sp)
        })
        .collect();
    if case.open.is_none() {
        for (e, d, sp) in &probes {
            let mid = *e + *d * (sp.probe * 0.5);
            if !solid_at(&s, mid) {
                return Err(format!("case setup: no material at {mid:?} before the hole"));
            }
        }
        run(&mut s, "solid.hole", case.hole.clone())?;
    }
    if let Some(id) = s
        .doc
        .find_feature("H")
        .map(|f| f.id)
        .or_else(|| s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. })).map(|f| f.id))
        && let Some(r) = s.model.result(id)
        && let Some(e) = &r.error
    {
        return Err(format!("the hole failed: {e}"));
    }
    let (v, f) = measure(&mut s)?;
    let removed = start - v;
    if !close(removed, case.removed, start) {
        return Err(format!("removed {removed:.2} mm³, expected {:.2}", case.removed));
    }
    if let (Some(n), Some(f0)) = (case.faces, faces0)
        && f - f0 != n
    {
        return Err(format!("faces {f0} -> {f} (+{}), expected +{n}", f - f0));
    }
    for b in &s.model.state().bodies {
        let bad = b.body.validity();
        if !bad.is_empty() || b.body.shell_count() != 1 {
            return Err(format!("body {} is not one closed valid solid: {bad:?}, {} shells", b.name, b.body.shell_count()));
        }
    }
    for (e, d, sp) in &probes {
        let mid = *e + *d * (sp.probe * 0.5);
        if solid_at(&s, mid) {
            return Err(format!("the bore is not at {mid:?} (drilled the wrong way or off its axis)"));
        }
        let side = d.any_perp() * (case.radius + 0.4);
        if !solid_at(&s, mid + side) && !solid_at(&s, mid - side) {
            return Err(format!("no material just outside the bore's radius at {mid:?}: the hole is too wide or off its axis"));
        }
        if let Some(b) = sp.bottom {
            let past = *e + *d * (b + 0.4);
            if !solid_at(&s, past) {
                return Err(format!("the blind hole goes past {b} mm (no material at {past:?})"));
            }
        }
    }
    for (id, p) in &case.after {
        run(&mut s, id, p.clone())?;
    }
    if let Some(after) = case.removed_after {
        let (v, _) = measure(&mut s)?;
        let start = if case.name == "edit/part-grows" { 36_000.0 } else { start };
        if !close(start - v, after, start) {
            return Err(format!("after {:?}: removed {:.2} mm³, expected {after:.2}", case.after.iter().map(|x| x.0).collect::<Vec<_>>(), start - v));
        }
        // Saved and opened again, it rebuilds the same.
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).map_err(|e| format!("reopen: {e}"))?;
        let mut again = crate::session_new(doc);
        let (v2, _) = measure(&mut again)?;
        if !close(start - v2, after, start) {
            return Err(format!("reopened: removed {:.2} mm³, expected {after:.2}", start - v2));
        }
    }
    Ok(())
}

#[test]
fn hole_matrix() {
    let known: Vec<&str> = KNOWN_FAILURES.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    let mut failing = Vec::new();
    let mut report = Vec::new();
    for case in cases() {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(&case))).unwrap_or_else(|_| Err("panicked".into()));
        if let Err(e) = &r {
            failing.push(case.name);
            report.push(format!("{}: {e}", case.name));
        }
    }
    if std::env::var_os("HOLE_MATRIX_BLESS").is_some() {
        let mut text = String::from("# Hole matrix cases that fail today (crates/engine/src/hole_matrix_tests.rs). A fix takes its case off.\n");
        for f in &failing {
            text.push_str(f);
            text.push('\n');
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/hole_matrix/known_failures.txt");
        std::fs::write(path, text).ok();
        eprintln!("{}", report.join("\n"));
        return;
    }
    let names: Vec<&str> = cases().iter().map(|c| c.name).collect();
    let stale: Vec<&&str> = known.iter().filter(|k| !names.contains(k)).collect();
    let fixed: Vec<&&str> = known.iter().filter(|k| names.contains(k) && !failing.contains(k)).collect();
    let broken: Vec<String> = report.iter().filter(|r| !known.iter().any(|k| r.starts_with(&format!("{k}: ")))).cloned().collect();
    assert!(
        broken.is_empty() && fixed.is_empty() && stale.is_empty(),
        "hole matrix:\nnewly failing:\n{}\npassing now (take them off tests/hole_matrix/known_failures.txt): {fixed:?}\nlisted but unknown: {stale:?}\n(all failures: {})",
        broken.join("\n"),
        report.join(" | ")
    );
}

/// #5041: a countersink cuts nothing outside its diameter above the face, so a wall standing
/// just past its rim keeps its face.
#[test]
fn a_countersink_next_to_a_wall_leaves_the_wall_whole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 8, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 30, "corner": [0, 30, 8], "operation": "join", "name": "Wall"})).unwrap();
    let (before, _) = measure(&mut s).unwrap();
    // A Ø13.7 countersink whose rim ends 0.15 mm short of the wall.
    let p = json!({"position": [20, 23, 8], "direction": [0, 0, -1], "diameter": 6.4, "depth": 8, "type": "countersink", "cs_diameter": 13.7, "cs_angle": 90});
    run(&mut s, "solid.hole", p).unwrap();
    assert!(solid_at(&s, Vec3::new(20.0, 30.05, 8.3)), "the wall above the plate is notched");
    assert!(solid_at(&s, Vec3::new(20.0, 30.05, 8.02)));
    assert!(!solid_at(&s, Vec3::new(20.0, 29.0, 7.9)), "the countersink reaches its rim");
    // Exactly the countersink and the clearance hole are taken: the frustum from Ø13.7 to the
    // hole, and the rest of the hole down through the plate.
    let r = 3.2;
    let (cs, h) = csink(13.7 / 2.0, r);
    let (after, _) = measure(&mut s).unwrap();
    assert!(close(before - after, cs + cyl(r, 8.0 - h), cs), "{} taken, want {}", before - after, cs + cyl(r, 8.0 - h));
}

#[test]
fn recessed_drill_point_geometry_roundtrip_preview_and_undo() {
    for kind in ["counterbore", "countersink"] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        let mut p = json!({"position":[20,15,20],"direction":[0,0,-1],"diameter":6,"depth":8,"type":kind,"cb_diameter":12,"cb_depth":3,"cs_diameter":12,"cs_angle":"90 deg"});
        let hole = run(&mut s, "solid.hole", p.clone()).unwrap()["feature"].as_u64().unwrap();
        let probe = Vec3::new(20.0, 15.0, 11.5);
        assert!(solid_at(&s, probe), "legacy absent tip is flat");
        let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        legacy["format"] = json!("solidcraft/30");
        legacy.as_object_mut().unwrap().remove("format_pending");
        let old = crate::session_new(solidcraft_doc::Document::from_json(&legacy.to_string()).unwrap());
        assert!(solid_at(&old, probe), "format-30 recessed holes keep their flat bottom");
        p["tip_angle"] = json!("118 deg");
        run(&mut s, "timeline.redefine", json!({"feature":hole,"command":"solid.hole","params":p})).unwrap();
        assert!(!solid_at(&s, probe), "{kind}: drill point must remove the axis below the shoulder");
        assert!(solid_at(&s, Vec3::new(23.1, 15.0, 11.5)), "point must not widen the cylindrical bore");
        let saved = s.doc.to_json();
        let loaded = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!(!solid_at(&loaded, probe), "chosen bottom must survive reopen");
        p.as_object_mut().unwrap().remove("tip_angle");
        let redefine = json!({"feature":hole,"command":"solid.hole","params":p});
        let preview = s.preview(&[("timeline.redefine".into(), redefine.clone())]).unwrap();
        assert!(preview.after.bodies.iter().any(|b| b.body.classify_point(probe).unwrap() == solidcraft_kernel::PointClass::Inside));
        assert_eq!(s.doc.to_json(), saved, "preview cannot accept the bottom change");
        run(&mut s, "timeline.redefine", redefine).unwrap();
        assert!(solid_at(&s, probe));
        run(&mut s, "edit.undo", json!({})).unwrap();
        assert!(!solid_at(&s, probe));
        run(&mut s, "edit.redo", json!({})).unwrap();
        assert!(solid_at(&s, probe));
    }
}

#[test]
fn recessed_drill_point_through_and_exact_shoulder_keep_the_existing_exit() {
    for kind in ["counterbore", "countersink"] {
        for exact in [false, true] {
            let mut s = crate::session();
            run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
            let mut p = json!({"position":[20,15,20],"direction":[0,0,-1],"diameter":6,"type":kind,"cb_diameter":12,"cb_depth":3,"cs_diameter":12,"cs_angle":"90 deg"});
            if exact {
                p["depth"] = json!(20);
            }
            let hole = run(&mut s, "solid.hole", p.clone()).unwrap()["feature"].as_u64().unwrap();
            let flat = measure(&mut s).unwrap().0;
            p["tip_angle"] = json!("118 deg");
            run(&mut s, "timeline.redefine", json!({"feature":hole,"command":"solid.hole","params":p})).unwrap();
            assert!((measure(&mut s).unwrap().0 - flat).abs() < 1e-6, "point beyond the exit must not change the part");
            assert!(!solid_at(&s, Vec3::new(20.0, 15.0, 0.01)));
        }
    }
}

/// A hole on the side of a cone, given no direction, drills along the cone's normal there, not
/// the nearest mesh facet's, which leaned it up to 2.6° sideways (#10698).
#[test]
fn a_hole_on_a_cones_side_drills_along_its_normal() {
    let mut s = crate::session();
    run(&mut s, "solid.cone", json!({"radius": 15, "height": 20, "body_name": "Cone"})).unwrap();
    // The side is r = 15 (1 - z / 20): at (7.5, 0, 10) the outward normal is (0.8, 0, 0.6).
    run(&mut s, "solid.hole", json!({"position": [7.5, 0, 10], "diameter": 4, "depth": 4, "name": "H"})).unwrap();
    let f = s.doc.find_feature("H").unwrap();
    let solidcraft_doc::FeatureKind::Hole { direction, .. } = &f.kind else { panic!("not a hole") };
    let d = solidcraft_doc::literal_dir(direction).unwrap();
    assert!((d.x + 0.8).abs() < 1e-6 && d.y.abs() < 1e-6 && (d.z + 0.6).abs() < 1e-6, "{d:?}");
}

#[test]
fn bridged_counterbore_layers_along_x_save_and_refuse_bad_values() {
    let block = || {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        s
    };
    let mut s = block();
    let mut p = json!({"position":[20,15,20],"diameter":6,"type":"counterbore","cb_diameter":12,"cb_depth":3,"bridge":"0.2 mm"});
    run(&mut s, "solid.hole", p.clone()).unwrap();
    // Layer 1 (z 16.8 to 17): the slot runs along X out to the counterbore wall, beside it is solid.
    assert!(!solid_at(&s, Vec3::new(25.5, 15.0, 16.9)), "the slot reaches the counterbore wall along X");
    assert!(solid_at(&s, Vec3::new(20.0, 19.5, 16.9)), "beside the slot the layer bridges the counterbore");
    // Layer 2 (z 16.6 to 16.8): the square's corners are open, the slot's ends are bridged.
    assert!(!solid_at(&s, Vec3::new(22.9, 17.9, 16.7)), "the square's corner is open");
    assert!(solid_at(&s, Vec3::new(25.5, 15.0, 16.7)), "past the square the second layer is solid");
    // Below both layers the bore is round again.
    assert!(solid_at(&s, Vec3::new(22.9, 17.9, 16.5)), "the bore is round below the layers");
    let saved = s.doc.to_json();
    assert!(saved.contains("\"bridge\""), "the design saves the layer");
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(!solid_at(&reopened, Vec3::new(22.9, 17.9, 16.7)), "the layers survive reopening");
    // A thicker layer moves the square down with it.
    let mut thick = block();
    p["bridge"] = json!("0.5 mm");
    run(&mut thick, "solid.hole", p.clone()).unwrap();
    assert!(!solid_at(&thick, Vec3::new(22.9, 17.9, 16.2)), "a 0.5 mm square spans z 16 to 16.5");
    assert!(solid_at(&thick, Vec3::new(22.9, 17.9, 15.9)));
    // Left out, nothing is saved and the counterbore is plain.
    let mut plain = block();
    p.as_object_mut().unwrap().remove("bridge");
    run(&mut plain, "solid.hole", p.clone()).unwrap();
    // The key, quoted: `format_pending` names `bridged-counterbore` in every design.
    assert!(!plain.doc.to_json().contains("\"bridge\""));
    assert!(solid_at(&plain, Vec3::new(22.9, 17.9, 16.7)));
    // Refused: a layer that is not a positive length, layers that don't fit in the hole, and a
    // bridge on a hole that has no counterbore.
    let refusal = |p: &Value| {
        let mut s = block();
        let refused = s.execute("solid.hole", p).err().map(|e| e.to_string()).unwrap_or_default();
        let failed = s.doc.features.last().and_then(|f| s.model.result(f.id)).and_then(|r| r.error.clone()).unwrap_or_default();
        format!("{refused}{failed}")
    };
    for bad in [json!("0 mm"), json!("-0.2 mm"), json!("30 deg")] {
        p["bridge"] = bad.clone();
        assert!(!refusal(&p).is_empty(), "bridge {bad} is refused");
    }
    p["bridge"] = json!("0.2 mm");
    p["depth"] = json!(3.3);
    assert!(refusal(&p).contains("must fit in the hole"), "too shallow: {}", refusal(&p));
    p.as_object_mut().unwrap().remove("depth");
    // Through all, the layers must end inside the 20 mm block, short of its far face.
    p["cb_depth"] = json!(19.7);
    assert!(refusal(&p).contains("must fit in the hole"), "past the exit face: {}", refusal(&p));
    p["cb_depth"] = json!(19.5);
    assert_eq!(refusal(&p), "", "0.1 mm short of the exit face fits");
    p["cb_depth"] = json!(3);
    // A counterbore too narrow for the slot's clearance (a plain one that wide is fine).
    p["cb_diameter"] = json!(6.02);
    assert!(refusal(&p).contains("wider than the hole"), "too narrow: {}", refusal(&p));
    p["cb_diameter"] = json!(12);
    // Given but not a length expression: refused, never a plain counterbore. Null leaves it out.
    for bad in [json!(true), json!([]), json!("")] {
        p["bridge"] = bad.clone();
        assert!(refusal(&p).contains("`bridge`"), "bridge {bad}: {}", refusal(&p));
    }
    p["bridge"] = Value::Null;
    assert_eq!(refusal(&p), "", "a null bridge is left out");
    p["bridge"] = json!("0.2 mm");
    p["type"] = json!("countersink");
    p["cs_diameter"] = json!(12);
    assert!(refusal(&p).contains("counterbore"), "countersink: {}", refusal(&p));
}

/// A refused hole names the value at fault, not a check it passed (#9625): an unknown fit is not
/// an unknown bolt size, a countersink angle out of range is not a countersink too narrow, and a
/// diameter too large is not a missing one.
#[test]
fn a_refused_hole_names_the_value_at_fault() {
    let refused = |extra: Value| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5]})).unwrap();
        let mut p = json!({"position": [0, 0, 10]});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let before = measure(&mut s).unwrap();
        let e = s.execute("solid.hole", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} was accepted"));
        assert_eq!(measure(&mut s).unwrap(), before, "{p} changed the part");
        e
    };
    let e = refused(json!({"clearance": "M6", "fit": "tight"}));
    assert!(e.contains("`fit` must be close, normal or loose, not `tight`") && !e.contains("M1.6"), "{e}");
    let e = refused(json!({"clearance": "M100"}));
    assert!(e.contains("no clearance hole for `M100`") && e.contains("M1.6 to M64"), "{e}");
    // A counterbore for a screw's head: the standard, the size in it, the screw size, the type
    // and the gap are each named when they are at fault.
    let e = refused(json!({"clearance": "M4", "head": "DIN 912"}));
    assert!(e.contains("no head standard `DIN 912`") && e.contains("ISO 4762") && e.contains("ISO 7380-1") && e.contains("ISO 10642"), "{e}");
    let e = refused(json!({"clearance": "M14", "head": "ISO 7380-1"}));
    assert!(e.contains("no ISO 7380-1 head for `M14`") && e.contains("M2 to M16"), "{e}");
    let e = refused(json!({"diameter": 4.5, "head": "ISO 4762"}));
    assert!(e.contains("`head` needs `clearance`"), "{e}");
    let e = refused(json!({"clearance": "M4", "head": "ISO 4762", "type": "countersink", "cs_diameter": 9}));
    assert!(e.contains("`head` needs `type: counterbore`"), "{e}");
    // A countersunk head sits in a countersink, and its table starts at M3 (#17728).
    let e = refused(json!({"clearance": "M6", "head": "ISO 10642", "type": "counterbore", "cb_diameter": 14, "cb_depth": 4}));
    assert!(e.contains("`head` needs `type: countersink`"), "{e}");
    let e = refused(json!({"clearance": "M1.6", "head": "ISO 10642"}));
    assert!(e.contains("no ISO 10642 head for `M1.6`") && e.contains("M2 to M20"), "{e}");
    let e = refused(json!({"clearance": "M4", "head": "ISO 4762", "head_gap": -1}));
    assert!(e.contains("`head_gap` must be 0 to 7 mm") && e.contains("not -1"), "{e}");
    let e = refused(json!({"clearance": "M4", "head": "ISO 4762", "head_gap": "width"}));
    assert!(e.contains("head_gap:"), "{e}");
    let e = refused(json!({"clearance": "M4", "head": "ISO 4762", "cb_depth": true}));
    assert!(e.contains("`cb_depth` must be a number or an expression"), "{e}");
    let e = refused(json!({"clearance": "M4", "head": 4762}));
    assert!(e.contains("`head` must be a text"), "{e}");
    for angle in [json!(0), json!(200), json!(-90), json!(0.1)] {
        let e = refused(json!({"diameter": 3, "type": "countersink", "cs_diameter": 6, "cs_angle": angle}));
        assert!(e.contains("the countersink angle must be more than 0.115° and less than 180°") && !e.contains("wider"), "{angle}: {e}");
    }
    // 0.1° is refused by the floor the message names, and gives the angle as typed.
    let e = refused(json!({"diameter": 3, "type": "countersink", "cs_diameter": 6, "cs_angle": 0.1}));
    assert!(e.contains("not 0.1°"), "{e}");
    // An angle that is no usable number is refused, not replaced by the 90° default.
    let e = refused(json!({"diameter": 3, "type": "countersink", "cs_diameter": 6, "cs_angle": 1e9}));
    assert!(e.contains("`cs_angle` must be a number between -1e9 and 1e9"), "{e}");
    // A blank angle field still means the 90° default, as an omitted one does.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5]})).unwrap();
    let blank = json!({"position": [0, 0, 10], "diameter": 3, "type": "countersink", "cs_diameter": 6, "cs_angle": " "});
    s.execute("solid.hole", &blank).unwrap_or_else(|e| panic!("a blank cs_angle was refused: {e}"));
    let e = refused(json!({"diameter": 6, "type": "countersink", "cs_diameter": 3}));
    assert!(e.contains("the countersink must be at least as wide as the hole") && !e.contains("angle"), "{e}");
    // A counterbore is refused for the limit it passes, with the values: its width, its depth being
    // none, and its depth reaching the end of the hole, were one message ("must be wider than the
    // hole and shallower than it"). A hole too small to make is refused with the floor, not as
    // "must be positive" when it is.
    let cbore = |cb_diameter: f64, cb_depth: f64, depth: Option<f64>| {
        let mut p = json!({"diameter": 6, "type": "counterbore", "cb_diameter": cb_diameter, "cb_depth": cb_depth});
        if let Some(depth) = depth {
            p["depth"] = json!(depth);
        }
        refused(p)
    };
    let e = cbore(4.0, 3.0, Some(5.0));
    assert!(e.contains("must be wider than the hole: its 4 mm diameter is not wider than the hole's 6 mm") && !e.contains("shallower"), "{e}");
    let e = cbore(11.0, 0.0, Some(5.0));
    assert!(e.contains("the counterbore depth must be more than 0 mm, not 0 mm") && !e.contains("wider"), "{e}");
    let e = cbore(11.0, 7.0, Some(5.0));
    assert!(e.contains("must be shallower than the hole's 5 mm depth: its 7 mm depth") && !e.contains("wider"), "{e}");
    for (d, shown) in [(json!(0), "0"), (json!(-3), "-3"), (json!(1e-9), "0.000000001")] {
        let e = refused(json!({"diameter": d}));
        assert!(e.contains("the hole diameter must be more than 0.000002 mm") && e.contains(&format!("not {shown} mm")), "{d}: {e}");
    }
    for d in [json!(1e9), json!(-2e12)] {
        let e = refused(json!({"diameter": d}));
        assert!(e.contains("`diameter` must be a number between -1e9 and 1e9") && !e.contains("needs"), "{d}: {e}");
    }
    let e = refused(json!({}));
    assert!(e.contains("needs `diameter`, `thread` (a tapped hole) or `clearance` (a bolt size)"), "{e}");
    // A size given as something unusable is named, not said to be missing. Null and blank text are
    // left out, and still say what is needed.
    for d in [json!(true), json!([6]), json!({"a": 1})] {
        let e = refused(json!({"diameter": d}));
        assert!(e.contains("`diameter` must be a number or an expression") && !e.contains("needs"), "{d}: {e}");
    }
    for key in ["thread", "clearance"] {
        for v in [json!(6), json!(true), json!(["M6"])] {
            let e = refused(json!({ key: v }));
            assert!(e.contains(&format!("`{key}` must be text, such as \"M6\"")) && !e.contains("needs"), "{key} {v}: {e}");
        }
    }
    for p in [json!({"diameter": null}), json!({"diameter": " ", "thread": null})] {
        let e = refused(p.clone());
        assert!(e.contains("needs `diameter`, `thread` (a tapped hole) or `clearance` (a bolt size)"), "{p}: {e}");
    }
    // A blank clearance sizes nothing, so the size is missing; beside a thread it is still refused.
    let e = refused(json!({"clearance": " "}));
    assert!(e.contains("needs `diameter`, `thread` (a tapped hole) or `clearance` (a bolt size)") && !e.contains("no clearance hole"), "{e}");
    let e = refused(json!({"clearance": " ", "thread": "M6"}));
    assert!(e.contains("no clearance hole"), "{e}");
    // A thread that is not text is named before the guards that say `thread` is missing, unless a
    // diameter or clearance sizes the hole (then it is left alone, as before).
    for extra in [json!({"modeled": true}), json!({"hand": "left"}), json!({"thread_class": "6H"}), json!({"clearance": " "})] {
        let mut p = json!({"thread": 6});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        let e = refused(p.clone());
        assert!(e.contains("`thread` must be text, such as \"M6\"") && !e.contains("needs"), "{p}: {e}");
    }
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5]})).unwrap();
    let sized = json!({"position": [0, 0, 10], "diameter": 3, "thread": 6});
    s.execute("solid.hole", &sized).unwrap_or_else(|e| panic!("a hole sized by diameter was refused for its stray thread: {e}"));
}

// ---- the run-on above the entry face (#10695) ----------------------------------------------

fn body_volume(s: &mut Session, name: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": [name]})).ok().and_then(|m| m["bodies"][0]["volume_mm3"].as_f64()).unwrap_or(f64::NAN)
}

/// #10695: a counterbored hole down into a 500 mm plate leaves a bracket floating 3 mm above
/// the plate whole. The tool's run-on above the entry face (1 % of the plate's size, 7 mm here)
/// used to pocket the bracket from below.
#[test]
fn a_hole_leaves_a_body_floating_above_its_face_whole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 500, "width": 500, "height": 10, "center": [0, 0, 5], "body_name": "Plate"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "center": [0, 0, 15.5], "operation": "new", "body_name": "Bracket"}))
        .unwrap();
    let hole =
        json!({"position": [0, 0, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 5, "type": "counterbore", "cb_diameter": 11, "cb_depth": 2});
    run(&mut s, "solid.hole", hole).unwrap();
    let bracket = body_volume(&mut s, "Bracket");
    assert!((bracket - 8000.0).abs() < 1e-3, "bracket {bracket}, want 8000");
    assert!(solid_at(&s, Vec3::new(0.0, 0.0, 13.2)), "the bracket's underside over the hole is cut");
    let plate = body_volume(&mut s, "Plate");
    let want = 2_500_000.0 - cyl(5.5, 2.0) - cyl(3.0, 3.0);
    assert!(close(plate, want, 2_500_000.0), "plate {plate}, want {want}");
}

/// #10695: a hole down into a plate from the face a separate block stands on leaves the block
/// whole and drills the plate.
#[test]
fn a_hole_from_under_a_stacked_body_leaves_it_whole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 200, "width": 200, "height": 10, "center": [0, 0, 5], "body_name": "Plate"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "center": [0, 0, 15], "operation": "new", "body_name": "Block"}))
        .unwrap();
    run(&mut s, "solid.hole", json!({"position": [0, 0, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 5})).unwrap();
    let block = body_volume(&mut s, "Block");
    assert!((block - 4000.0).abs() < 1e-3, "block {block}, want 4000");
    assert!(solid_at(&s, Vec3::new(0.0, 0.0, 10.5)), "the block's foot over the hole is cut");
    assert!(!solid_at(&s, Vec3::new(0.0, 0.0, 7.5)), "the plate is not drilled");
    let plate = body_volume(&mut s, "Plate");
    let want = 400_000.0 - cyl(3.0, 5.0);
    assert!(close(plate, want, 400_000.0), "plate {plate}, want {want}");
}

/// #10695: a hole on the lower step of an L-shaped block, its circle reaching 1 mm under the
/// upper step's wall, leaves the wall whole: only the hole below the step's face is taken.
#[test]
fn a_hole_beside_a_wall_of_its_own_body_leaves_the_wall_whole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "center": [10, 0, 15], "operation": "join", "targets": ["Block"]}))
        .unwrap();
    run(&mut s, "solid.hole", json!({"position": [-2, 0, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 5})).unwrap();
    assert!(solid_at(&s, Vec3::new(0.5, 0.0, 10.3)), "the wall's foot over the hole is notched");
    assert!(!solid_at(&s, Vec3::new(0.5, 0.0, 9.7)), "the hole under the wall's foot is not drilled");
    let (got, _) = measure(&mut s).unwrap();
    let want = 24_000.0 - cyl(3.0, 5.0);
    assert!(close(got, want, 24_000.0), "volume {got}, want {want}");
}

/// #10695: a counterbore wider than the bore it is drilled from the floor of stops at that floor:
/// the bore's wall above it stays as it was.
#[test]
fn a_counterbore_on_a_bore_floor_stops_at_the_floor() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "center": [0, 0, 10], "body_name": "Block"})).unwrap();
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 5, "depth": 10})).unwrap();
    let hole =
        json!({"position": [0, 0, 10], "direction": [0, 0, -1], "diameter": 4, "depth": 5, "type": "counterbore", "cb_diameter": 8, "cb_depth": 2});
    run(&mut s, "solid.hole", hole).unwrap();
    assert!(solid_at(&s, Vec3::new(3.0, 0.0, 10.3)), "the bore's wall above the floor is cut");
    assert!(!solid_at(&s, Vec3::new(3.0, 0.0, 9.7)), "the counterbore is not cut");
    let (got, _) = measure(&mut s).unwrap();
    let want = 32_000.0 - cyl(2.5, 10.0) - cyl(4.0, 2.0) - cyl(2.0, 3.0);
    assert!(close(got, want, 32_000.0), "volume {got}, want {want}");
}

/// #10695: a countersink wider than the bore it is drilled from the floor of has its rim on that
/// floor: the bore's wall above it is not stepped out.
#[test]
fn a_countersink_on_a_bore_floor_keeps_its_rim_on_the_floor() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    run(&mut s, "solid.hole", json!({"position": [5, 5, 10], "diameter": 5, "depth": 5})).unwrap();
    run(&mut s, "solid.hole", json!({"position": [5, 5, 5], "diameter": 2, "depth": 3, "type": "countersink", "cs_diameter": 6, "cs_angle": 90}))
        .unwrap();
    assert!(solid_at(&s, Vec3::new(7.9, 5.0, 5.05)), "the bore's wall above the floor is cut");
    assert!(!solid_at(&s, Vec3::new(7.4, 5.0, 4.95)), "the countersink's rim is not on the floor");
}

/// #10695: on a round bar the counterbore's floor is measured from its rim's lowest point, so
/// the hole's entry point lies just inside the bar: the bar's rise over it is the face being
/// drilled, cut as before, not material standing over the face.
#[test]
fn a_counterbore_on_a_round_bar_drills_its_whole_rim() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 100, "height": 40, "name": "Bar"})).unwrap();
    let hole = json!({"position": [100, 0, 20], "diameter": 3, "depth": 4, "type": "counterbore", "cb_diameter": 5, "cb_depth": 1});
    run(&mut s, "solid.hole", hole).unwrap();
    // On the axis, under the bar's surface (x 100) and over the rim's lowest point (x 99.969).
    assert!(!solid_at(&s, Vec3::new(99.985, 0.0, 20.0)), "the bar's cap over the counterbore is left");
    assert!(!solid_at(&s, Vec3::new(99.95, 0.0, 20.0)), "the counterbore is not cut");
    // Beside the counterbore (radius 2.5), under the surface (x 99.964 at y 2.7).
    assert!(solid_at(&s, Vec3::new(99.95, 2.7, 20.0)), "the bar beside the counterbore is cut");
}

/// A Ø0.29 × 1 blind hole drilled down beside the edge of a 2 mm extrusion of a spline outline,
/// its side 0.00004 mm to 0 inside the outline's point at X = 2. 0.43.0 refused the 0.00002 wall
/// with "it would remove all of `Base`" and the 0.00001 wall with SMLib's check (#18293). Each
/// builds one closed valid solid, the hole stops at its depth, and the material taken is the
/// bore within the outline: a hair short of the whole bore, because the outline leans across the
/// hole's outer side, and a hair less with each step out.
/// The probes stand off the plane y = 0: at the 0.00002 wall the point classification reads the
/// bore's axis there as material, though the hole is cut (a classification bug of its own).
#[test]
fn a_hole_a_hair_inside_a_spline_extrusions_edge_is_cut() {
    let outline = || {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"})).unwrap();
        let points = json!([[2, 0], [1.51, 1.14], [0, 1.35], [-1.51, 1.14], [-2, 0], [-1.31, -0.986], [0, -1.65], [1.31, -0.986]]);
        run(&mut s, "sketch.spline.fit_point", json!({"points": points, "periodic": true})).unwrap();
        run(&mut s, "sketch.finish", json!({})).unwrap();
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 2, "operation": "new", "body_name": "Base"})).unwrap();
        s
    };
    let r = 0.145;
    let bore = cyl(r, 1.0);
    let mut last = f64::INFINITY;
    for wall in [4e-5, 3e-5, 2e-5, 1e-5, 0.0] {
        let x = 2.0 - wall - r;
        let mut s = outline();
        let (start, _) = measure(&mut s).unwrap();
        run(&mut s, "solid.hole", json!({"position": [x, 0, 2], "diameter": 0.29, "depth": 1, "targets": ["Base"]}))
            .unwrap_or_else(|e| panic!("wall {wall}: {e}"));
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1, "wall {wall}: one body");
        for b in bodies {
            let bad = b.body.validity();
            assert!(bad.is_empty() && b.body.shell_count() == 1, "wall {wall}: {bad:?}, {} shells", b.body.shell_count());
        }
        assert!(!solid_at(&s, Vec3::new(x, 0.05, 1.5)), "wall {wall}: the bore is drilled");
        assert!(solid_at(&s, Vec3::new(x, 0.05, 0.5)), "wall {wall}: the blind hole stops at 1 mm");
        let (after, _) = measure(&mut s).unwrap();
        let removed = start - after;
        assert!(removed <= bore && removed > bore - 1e-4, "wall {wall}: removed {removed}, the bore is {bore}");
        assert!(removed < last, "wall {wall}: moved out, the hole takes less ({removed} after {last})");
        last = removed;
    }
}

/// #17908: a Through All hole with a countersink on both sides takes the bore and two cones, the
/// far one cut back into the plate from the face the hole comes out of.
#[test]
fn a_through_hole_takes_a_countersink_on_the_far_side() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
    let (before, _) = measure(&mut s).unwrap();
    let p = json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.4, "type": "countersink", "cs_diameter": 13, "cs_angle": 90, "far": "same"});
    run(&mut s, "solid.hole", p).unwrap();
    let r = 3.2;
    let (cs, h) = csink(6.5, r);
    let (after, _) = measure(&mut s).unwrap();
    let want = 2.0 * cs + cyl(r, 10.0 - 2.0 * h);
    assert!(close(before - after, want, cs), "{} taken, want {want}", before - after);
    // Both rims are open, the plate's middle beside the bore is not.
    assert!(!solid_at(&s, Vec3::new(20.0 + 6.0, 20.0, 9.8)), "the near countersink");
    assert!(!solid_at(&s, Vec3::new(20.0 + 6.0, 20.0, 0.2)), "the far countersink");
    assert!(solid_at(&s, Vec3::new(20.0 + 3.5, 20.0, 5.0)), "the plate beside the bore");
    // It is saved: the hole keeps its far seat.
    let f = s.doc.features.last().unwrap();
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Hole { far: Some(solidcraft_doc::HoleSeat::Countersink { .. }), .. }), "{:?}", f.kind);
}

/// #17908: a plain hole drilled To Object on the face it comes out of takes a far counterbore
/// there, as Through All does.
#[test]
fn a_hole_to_its_exit_face_takes_a_far_counterbore() {
    for to in [None, Some(json!([20, 20, 0]))] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
        let (before, _) = measure(&mut s).unwrap();
        let mut p = json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "far": {"type": "counterbore", "cb_diameter": 11, "cb_depth": 3}});
        if let Some(to) = &to {
            p["to"] = to.clone();
        }
        run(&mut s, "solid.hole", p).unwrap();
        let (after, _) = measure(&mut s).unwrap();
        let want = cyl(5.5, 3.0) + cyl(3.0, 7.0);
        assert!(close(before - after, want, want), "to {to:?}: {} taken, want {want}", before - after);
        assert!(!solid_at(&s, Vec3::new(25.0, 20.0, 2.9)), "to {to:?}: the far counterbore");
        assert!(solid_at(&s, Vec3::new(25.0, 20.0, 3.1)), "to {to:?}: the counterbore's floor");
    }
}

/// A hole that ends where its axis meets a slanted exit face (To Object on that face, or a depth of
/// the material there) goes right through it: the whole bore is taken out, with no wedge left across
/// the exit, and a body standing beyond the face is not cut.
#[test]
fn a_hole_to_a_slanted_exit_face_leaves_no_wedge_across_it() {
    // The exit face is y = 15 + slope * (x - 20); the hole drills +Y at x = 20.
    for slope in [0.25, 1.0] {
        for extent in [json!({"to": [20, 15, 15]}), json!({"depth": 15}), json!({"depth": 15, "tip_angle": "118 deg"})] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wedge"})).unwrap();
            let outline = json!([[10, 0], [30, 0], [30, 15.0 + 10.0 * slope], [10, 15.0 - 10.0 * slope]]);
            run(&mut s, "sketch.line", json!({"points": outline, "closed": true})).unwrap();
            run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 30, "operation": "new"})).unwrap();
            // A block the axis reaches 1 mm past the whole bore's exit.
            let near = 15.0 + 3.0 * slope + 1.0;
            run(&mut s, "solid.box", json!({"length": 10, "width": 5, "height": 10, "corner": [15, near, 10], "operation": "new"})).unwrap();
            let (before, _) = measure(&mut s).unwrap();
            let mut p = json!({"position": [20, 0, 15], "diameter": 6});
            for (key, value) in extent.as_object().unwrap() {
                p[key.as_str()] = value.clone();
            }
            run(&mut s, "solid.hole", p).unwrap();
            let (after, _) = measure(&mut s).unwrap();
            // A cylinder cut off by a slanted plane holds its axis's length times its section.
            let want = cyl(3.0, 15.0);
            assert!((before - after - want).abs() < 1e-3, "slope {slope}, {extent}: {} taken, want {want}", before - after);
            assert!(!solid_at(&s, Vec3::new(22.5, 15.0 + 2.0 * slope, 15.0)), "slope {slope}, {extent}: a wedge across the exit");
        }
    }
}

/// A flange just past a slanted exit face, nearer than the face rises across the bore, is not the
/// hole's to cut: the longer run past the face is not taken there.
#[test]
fn a_hole_to_a_slanted_exit_face_keeps_a_flange_just_past_it() {
    for (extent, flange) in [(json!({"to": [20, 15, 15]}), "join"), (json!({"depth": 15}), "join"), (json!({"depth": 15}), "new")] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wedge"})).unwrap();
        // The exit face is y = x - 5; the hole drills +Y at x = 20.
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [30, 0], [30, 25], [10, 5]], "closed": true})).unwrap();
        run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 30, "operation": "new"})).unwrap();
        // A flange 1 mm past the exit at the axis: joined to the part beside the bore, or a body of its own.
        if flange == "join" {
            run(&mut s, "solid.box", json!({"length": 3, "width": 9, "height": 3, "corner": [14, 8, 5], "operation": "join"})).unwrap();
        }
        run(&mut s, "solid.box", json!({"length": 12, "width": 1, "height": 20, "corner": [14, 16, 5], "operation": flange})).unwrap();
        let mut p = json!({"position": [20, 0, 15], "diameter": 6});
        for (key, value) in extent.as_object().unwrap() {
            p[key.as_str()] = value.clone();
        }
        run(&mut s, "solid.hole", p).unwrap();
        assert!(solid_at(&s, Vec3::new(18.0, 16.5, 15.0)), "{extent}, {flange}: the flange past the exit is drilled");
    }
}

/// #17908: a far seat goes where the hole comes out for the last time along its axis: through two
/// plates with a gap between them, on the lower plate's underside, not the upper plate's.
#[test]
fn a_far_seat_goes_on_the_last_face_the_hole_comes_out_of() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "Lower"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 15], "operation": "new", "body_name": "Upper"}))
        .unwrap();
    let p = json!({"position": [20, 20, 20], "direction": [0, 0, -1], "diameter": 6, "far": {"type": "countersink", "cs_diameter": 12}});
    run(&mut s, "solid.hole", p).unwrap();
    assert!(!solid_at(&s, Vec3::new(25.5, 20.0, 0.2)), "the lower plate's underside is countersunk");
    assert!(solid_at(&s, Vec3::new(25.5, 20.0, 15.2)), "the upper plate's underside is left whole");
    assert!(!solid_at(&s, Vec3::new(20.0, 20.0, 17.0)), "the upper plate is drilled");
}

/// #17908: each copy of a patterned hole seats on its own far face: a copy through the thicker
/// half of a stepped plate is counterbored at that half's underside, not at the depth of the
/// first hole's.
#[test]
fn patterned_far_seats_follow_each_copys_own_exit() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [0, 0, 0], "name": "Thin"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [30, 0, -10], "operation": "join", "name": "Step"})).unwrap();
    let p = json!({"position": [10, 10, 10], "direction": [0, 0, -1], "diameter": 6, "far": {"type": "counterbore", "cb_diameter": 11, "cb_depth": 3}, "name": "H"});
    run(&mut s, "solid.hole", p).unwrap();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "name": "Row"})).unwrap();
    assert!(!solid_at(&s, Vec3::new(14.5, 10.0, 1.5)), "the first hole's far counterbore");
    assert!(!solid_at(&s, Vec3::new(44.5, 10.0, -8.5)), "the copy's far counterbore, at its own exit");
    assert!(solid_at(&s, Vec3::new(44.5, 10.0, 1.5)), "the copy has no counterbore at the first hole's depth");
}

/// #17908: a far seat on a hole that never comes out is refused, and so are far seats the command
/// can't read.
#[test]
fn a_far_seat_is_refused_where_the_hole_does_not_come_out() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
    let blind = json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 5, "far": {"type": "counterbore", "cb_diameter": 11, "cb_depth": 2}});
    let e = run(&mut s, "solid.hole", blind).unwrap_err();
    assert!(e.contains("far-side seat"), "{e}");
    for far in [json!("same"), json!({"type": "spotface"}), json!(true), json!({"type": "counterbore", "cb_diameter": 11})] {
        let p = json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "far": far});
        assert!(run(&mut s, "solid.hole", p).is_err(), "far {far} is taken");
    }
    // Too narrow or too deep for the hole.
    for far in [json!({"type": "counterbore", "cb_diameter": 5, "cb_depth": 2}), json!({"type": "counterbore", "cb_diameter": 11, "cb_depth": 12})] {
        let p = json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "far": far});
        assert!(run(&mut s, "solid.hole", p).is_err(), "far {far} is taken");
    }
}

/// #17908: an entry seat and a far seat that meet in the plate would cut the bore away and leave
/// a hole as wide as the seats: refused, naming both depths and the hole's length. Seats that leave
/// some bore between them still build.
#[test]
fn seats_at_both_ends_that_meet_are_refused() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
    let hole = |kind: Value, far: Value| {
        let mut p = json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.4, "far": far});
        if let (Some(p), Some(kind)) = (p.as_object_mut(), kind.as_object()) {
            p.extend(kind.clone());
        }
        p
    };
    let cbore = |depth: f64| json!({"type": "counterbore", "cb_diameter": 11, "cb_depth": depth});
    // A 90° countersink 20 mm across on a 6.4 mm hole is 6.8 mm deep; one 13 mm across, 3.3 mm.
    let csink = |d: f64| json!({"type": "countersink", "cs_diameter": d});
    for (near, far, depths) in [
        (cbore(6.0), json!("same"), "6 mm deep at its entry and 6 mm"),
        // Seats that only touch leave no bore either.
        (cbore(5.0), json!("same"), "5 mm deep at its entry and 5 mm"),
        (csink(20.0), json!("same"), "6.8 mm deep at its entry and 6.8 mm"),
        (cbore(7.0), csink(13.0), "7 mm deep at its entry and 3.3 mm"),
        (json!({}), cbore(4.0), ""),
    ] {
        let p = hole(near.clone(), far.clone());
        match run(&mut s, "solid.hole", p) {
            Ok(_) if depths.is_empty() => {}
            Ok(_) => panic!("{near} with far {far} built: its seats meet in the 10 mm plate"),
            Err(e) => assert!(
                !depths.is_empty() && e.contains("two seats meet") && e.contains(depths) && e.contains("10 mm long"),
                "{near}, far {far}: {e}"
            ),
        }
    }
    // Seats that leave bore between them build: 4 + 3.3 mm of the 10.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
    run(&mut s, "solid.hole", hole(cbore(4.0), csink(13.0))).unwrap();
    assert!(solid_at(&s, Vec3::new(20.0 + 3.5, 20.0, 5.0)), "the plate beside the bore");
}

/// #17908: a far seat comes out of the bodies the hole cuts. A hole aimed at the upper of two
/// plates seats on the upper plate's underside; the lower plate, further along its axis but not
/// cut, gives it no far face and stays whole.
#[test]
fn a_far_seat_comes_out_of_the_bodies_the_hole_cuts() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "body_name": "Lower"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 15], "operation": "new", "body_name": "Upper"}))
        .unwrap();
    let lower = body_volume(&mut s, "Lower");
    let p = json!({"position": [20, 20, 20], "direction": [0, 0, -1], "diameter": 6, "targets": ["Upper"], "far": {"type": "countersink", "cs_diameter": 12}});
    run(&mut s, "solid.hole", p).unwrap();
    assert!(!solid_at(&s, Vec3::new(25.5, 20.0, 15.2)), "the upper plate's underside is countersunk");
    assert!((body_volume(&mut s, "Lower") - lower).abs() < 1e-6, "the lower plate is left whole");
}

/// #17908: a patterned hole with a far seat whose copy misses the part is a miss, as it is
/// without a seat: the pattern builds, and the copy that does reach the plate has its seat.
#[test]
fn a_pattern_copy_with_a_far_seat_that_misses_the_part_is_only_a_miss() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "name": "Plate"})).unwrap();
    let p = json!({"position": [5, 10, 10], "direction": [0, 0, -1], "diameter": 3, "far": {"type": "counterbore", "cb_diameter": 6, "cb_depth": 2}, "name": "H"});
    run(&mut s, "solid.hole", p).unwrap();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "Row"})).unwrap();
    assert!(!solid_at(&s, Vec3::new(17.5, 10.0, 1.0)), "the copy on the plate has its far counterbore");
    assert!(solid_at(&s, Vec3::new(17.5, 10.0, 2.5)), "the far counterbore's floor");
}

#[test]
fn countersink_head_clearance_geometry_validation_edit_undo_and_roundtrip() {
    let make_block = || {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s
    };
    let r = 3.0;
    let rc = 6.0;
    let (cs_vol, cs_len) = csink(rc, r);
    let blind_want = |hc: f64| cyl(rc, hc) + cs_vol + cyl(r, 10.0 - hc - cs_len);
    let thru_want = |hc: f64| cyl(rc, hc) + cs_vol + cyl(r, 20.0 - hc - cs_len);

    // Blind countersink with head clearance: cylindrical access pocket above the cone.
    let mut s = make_block();
    let (v0, _) = measure(&mut s).unwrap();
    let mut p = json!({
        "position": [20, 15, 20],
        "diameter": 6,
        "depth": 10,
        "type": "countersink",
        "cs_diameter": 12,
        "cs_angle": "90 deg",
        "head_clearance": "2 mm",
        "name": "H"
    });
    run(&mut s, "solid.hole", p.clone()).unwrap();
    let (v1, _) = measure(&mut s).unwrap();
    assert!(close(v0 - v1, blind_want(2.0), v0), "blind removed {}, want {}", v0 - v1, blind_want(2.0));
    assert!(!solid_at(&s, Vec3::new(25.5, 15.0, 19.0)), "inside cylindrical head clearance pocket");
    assert!(solid_at(&s, Vec3::new(26.5, 15.0, 19.0)), "outside cylindrical head clearance pocket");
    assert!(!solid_at(&s, Vec3::new(24.5, 15.0, 17.0)), "inside countersink cone below pocket");
    assert!(solid_at(&s, Vec3::new(25.5, 15.0, 17.0)), "outside countersink cone");
    assert!(!solid_at(&s, Vec3::new(22.0, 15.0, 12.0)), "inside bore");
    assert!(solid_at(&s, Vec3::new(20.0, 15.0, 9.5)), "below blind bottom");

    // Round-trip serialization preserves head_clearance and rebuilt geometry.
    let saved = s.doc.to_json();
    assert!(saved.contains("\"head_clearance\""), "design saves head_clearance");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    let (v_reopened, _) = measure(&mut reopened).unwrap();
    assert!(close(v0 - v_reopened, blind_want(2.0), v0), "reopened volume mismatch");
    assert!(!solid_at(&reopened, Vec3::new(25.5, 15.0, 19.0)), "reopened keeps head clearance pocket");

    // Through-all countersink with head clearance.
    let mut thru = make_block();
    let mut p_thru = p.clone();
    p_thru.as_object_mut().unwrap().remove("depth");
    run(&mut thru, "solid.hole", p_thru).unwrap();
    let (v_thru, _) = measure(&mut thru).unwrap();
    assert!(close(v0 - v_thru, thru_want(2.0), v0), "through removed {}, want {}", v0 - v_thru, thru_want(2.0));
    assert!(!solid_at(&thru, Vec3::new(25.5, 15.0, 19.0)), "through keeps pocket");
    assert!(!solid_at(&thru, Vec3::new(22.0, 15.0, 0.5)), "through exits bottom");
    assert!(solid_at(&thru, Vec3::new(23.5, 15.0, 0.5)), "material beside exit");

    // Zero and null head_clearance match a plain countersink; null omits the key in JSON.
    let mut zero = make_block();
    p["head_clearance"] = json!("0 mm");
    run(&mut zero, "solid.hole", p.clone()).unwrap();
    let (v_zero, _) = measure(&mut zero).unwrap();
    assert!(close(v0 - v_zero, blind_want(0.0), v0), "zero head clearance matches plain countersink");

    let mut null_hc = make_block();
    p["head_clearance"] = Value::Null;
    run(&mut null_hc, "solid.hole", p.clone()).unwrap();
    let (v_null, _) = measure(&mut null_hc).unwrap();
    assert!(close(v0 - v_null, blind_want(0.0), v0), "null head clearance matches plain countersink");
    assert!(!null_hc.doc.to_json().contains("\"head_clearance\""), "null omits head_clearance");

    // Refusals: hc >= depth, negative, malformed, and non-countersink types.
    let refusal = |params: &Value| {
        let mut s = make_block();
        let err = s.execute("solid.hole", params).err().map(|e| e.to_string()).unwrap_or_default();
        let failed = s.doc.features.last().and_then(|f| s.model.result(f.id)).and_then(|r| r.error.clone()).unwrap_or_default();
        format!("{err}{failed}")
    };
    for too_deep in [json!("10 mm"), json!("12 mm")] {
        p["head_clearance"] = too_deep.clone();
        let msg = refusal(&p);
        assert!(msg.contains("shallower than the hole"), "hc {too_deep}: {msg}");
    }
    p["head_clearance"] = json!("-1 mm");
    assert!(!refusal(&p).is_empty(), "negative head_clearance refused");
    for bad in [json!("30 deg"), json!(true), json!([]), json!("")] {
        p["head_clearance"] = bad.clone();
        assert!(!refusal(&p).is_empty(), "bad head_clearance {bad} refused");
    }
    p["head_clearance"] = json!("1 mm");
    for other_type in ["simple", "drilled", "counterbore"] {
        let mut q = json!({"position": [20, 15, 20], "diameter": 6, "depth": 10, "type": other_type, "head_clearance": "1 mm"});
        if other_type == "counterbore" {
            q["cb_diameter"] = json!(12);
            q["cb_depth"] = json!(3);
        }
        let msg = refusal(&q);
        assert!(msg.contains("head_clearance needs type: countersink"), "{other_type}: {msg}");
    }

    // Parameter edit + undo/redo, and feature edit + undo/redo.
    let mut ep = make_block();
    run(&mut ep, "parameters.add", json!({"name": "hc", "expression": "1.5 mm"})).unwrap();
    p["head_clearance"] = json!("hc");
    run(&mut ep, "solid.hole", p).unwrap();
    assert!(close(v0 - measure(&mut ep).unwrap().0, blind_want(1.5), v0), "param initial 1.5 mm");
    run(&mut ep, "parameters.change", json!({"name": "hc", "expression": "3.5 mm"})).unwrap();
    assert!(close(v0 - measure(&mut ep).unwrap().0, blind_want(3.5), v0), "param edited 3.5 mm");
    run(&mut ep, "edit.undo", json!({})).unwrap();
    assert!(close(v0 - measure(&mut ep).unwrap().0, blind_want(1.5), v0), "undo restores 1.5 mm");
    run(&mut ep, "edit.redo", json!({})).unwrap();
    assert!(close(v0 - measure(&mut ep).unwrap().0, blind_want(3.5), v0), "redo restores 3.5 mm");

    run(
        &mut ep,
        "timeline.edit",
        json!({"feature": "H", "set": {"hole": {"type": "countersink", "cs_diameter": "12", "cs_angle": "90 deg", "head_clearance": "2.5 mm"}}}),
    )
    .unwrap();
    assert!(close(v0 - measure(&mut ep).unwrap().0, blind_want(2.5), v0), "timeline.edit updates head_clearance");
    run(&mut ep, "edit.undo", json!({})).unwrap();
    assert!(close(v0 - measure(&mut ep).unwrap().0, blind_want(3.5), v0), "undo restores param expression");
    run(&mut ep, "edit.redo", json!({})).unwrap();
    assert!(close(v0 - measure(&mut ep).unwrap().0, blind_want(2.5), v0), "redo restores timeline.edit");
}

/// The part of a cone between radius `a` and radius `b`, `h` apart.
fn frustum(a: f64, b: f64, h: f64) -> f64 {
    PI * h / 3.0 * (a * a + a * b + b * b)
}

/// How many flat, round and conical faces the only body has, and its cones' half angles in degrees.
fn face_kinds(s: &Session) -> (usize, usize, Vec<f64>) {
    let (mut flat, mut round, mut cones) = (0, 0, Vec::new());
    let body = &s.model.state().bodies[0].body;
    for i in 0..body.face_count() {
        match solidcraft_kernel::face_surface(body, i) {
            Some(solidcraft_kernel::FaceSurface::Plane { .. }) => flat += 1,
            Some(solidcraft_kernel::FaceSurface::Cylinder { .. }) => round += 1,
            Some(solidcraft_kernel::FaceSurface::Cone { half_angle, .. }) => cones.push(half_angle.abs().to_degrees()),
            other => panic!("face {i} is {other:?}"),
        }
    }
    (flat, round, cones)
}

/// #37694's block, 20 x 20 x 12 from the origin, with `hole` drilled down its middle.
fn seat_block(hole: Value) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 12, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let mut p = json!({"position": [10, 10, 12], "direction": [0, 0, -1], "diameter": 4, "name": "H"});
    if let (Some(p), Some(more)) = (p.as_object_mut(), hole.as_object()) {
        p.extend(more.clone());
    }
    run(&mut s, "solid.hole", p).unwrap();
    s
}

fn seat(angle: Value) -> Value {
    json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 4, "cb_angle": angle})
}

/// #37694: a ⌀8 seat 4 deep whose wall leans out 2° opens to 8 + 2 · 4 · tan 2° = 8.279366 mm
/// (tan 2° = 0.0349207695), over a ⌀4 bore that stays a cylinder. Left of the 4800 mm³ block are
/// 4800 − π·2²·8 − π·4/3 · (4² + 4·4.139683 + 4.139683²) = 4491.30 mm³, and its faces are the
/// block's six and the shoulder, all flat, the bore's cylinder and one cone of 2°.
#[test]
fn a_counterbores_wall_leans_out_from_its_flat_seat() {
    let t = 0.034_920_769_491_747_73;
    let mouth = 4.0 + 4.0 * t;
    let left = 4800.0 - cyl(2.0, 8.0) - frustum(4.0, mouth, 4.0);
    assert!((2.0 * mouth - 8.279_366).abs() < 1e-6 && (left - 4491.304).abs() < 1e-3, "{mouth} {left}");
    let mut s = seat_block(seat(json!("2 deg")));
    let (v, _) = measure(&mut s).unwrap();
    assert!((v - left).abs() < 1e-6 * left, "{v} mm³ left, want {left}");
    let (flat, round, cones) = face_kinds(&s);
    assert_eq!((flat, round, cones.len()), (7, 1, 1), "{cones:?}");
    assert!((cones[0] - 2.0).abs() < 1e-9, "{cones:?}");
    // The seat is 8 across at its floor, 4 below the face, and the rim 8.279 at the face.
    for (x, z, solid) in [
        (3.99, 8.001, false),
        (4.01, 8.001, true),
        (3.0, 7.999, true),
        (1.99, 7.999, false),
        (2.01, 4.0, true),
        (4.13, 11.99, false),
        (4.15, 11.99, true),
    ] {
        assert_eq!(solid_at(&s, Vec3::new(10.0 + x, 10.0, z)), solid, "{x} off the axis at z = {z}");
    }
    // Saved with the angle, and the same part when opened again.
    let saved = s.doc.to_json();
    assert!(saved.contains("\"cb_angle\""), "the design saves the angle");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(measure(&mut reopened).unwrap(), measure(&mut s).unwrap());
    // The angle is the hole's own: an edit clears it and undo brings it back, and its faces keep
    // the names a straight counterbore's have.
    let names = |s: &mut Session| {
        let faces = run(s, "model.faces", json!({"body": "Block"})).unwrap();
        faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect::<std::collections::BTreeSet<_>>()
    };
    let leaning = names(&mut s);
    assert!(["bore:side:0", "cbore:side:0", "cbore:base"].iter().all(|part| leaning.iter().any(|name| name.contains(part))), "{leaning:?}");
    let (id, set) = edit(json!({"hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "4", "cb_angle": null}}));
    run(&mut s, id, set).unwrap();
    let straight = 4800.0 - cyl(2.0, 8.0) - cyl(4.0, 4.0);
    let (v, _) = measure(&mut s).unwrap();
    assert!((v - straight).abs() < 1e-6 * straight, "{v} mm³ left, want {straight}");
    assert_eq!(names(&mut s), leaning);
    run(&mut s, "edit.undo", json!({})).unwrap();
    assert!((measure(&mut s).unwrap().0 - left).abs() < 1e-6 * left);
}

/// #37694: without an angle, with `null` and at 0° a counterbore is the one it always was, face for
/// face and in the same volume to the last bit. Only a design that has an angle saves the key.
#[test]
fn a_counterbore_at_0_degrees_is_the_straight_one() {
    let mut plain = seat_block(json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 4}));
    let want = measure(&mut plain).unwrap();
    assert_eq!(face_kinds(&plain), (7, 2, vec![]));
    assert!(!plain.doc.to_json().contains("\"cb_angle\""));
    for angle in [Value::Null, json!(0), json!("0 deg")] {
        let mut s = seat_block(seat(angle.clone()));
        assert_eq!(measure(&mut s).unwrap(), want, "{angle}");
        assert_eq!(face_kinds(&s), (7, 2, vec![]), "{angle}");
    }
    let mut null = seat_block(seat(Value::Null));
    assert!(!null.doc.to_json().contains("\"cb_angle\""), "null leaves it out");
    // A design saved before the angle has no key: opened, it is the same part.
    let mut old = crate::session_new(solidcraft_doc::Document::from_json(&plain.doc.to_json()).unwrap());
    assert_eq!(measure(&mut old).unwrap(), want);
    assert_eq!(measure(&mut null).unwrap(), want);
}

/// #37694: a wall that leans in, one with no mouth, and an angle on a hole without a counterbore
/// are refused with the reason, at the entry and at the far side alike, and drill nothing. A
/// parameter that turns the angle out of range later fails the feature with the same reason.
#[test]
fn a_counterbores_wall_angle_out_of_range_is_refused_with_the_reason() {
    let refused = |hole: Value| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 12, "corner": [0, 0, 0]})).unwrap();
        let mut p = json!({"position": [10, 10, 12], "diameter": 4});
        p.as_object_mut().unwrap().extend(hole.as_object().unwrap().clone());
        let e = s.execute("solid.hole", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} was accepted"));
        assert_eq!(measure(&mut s).unwrap().0, 4800.0, "{p} changed the part");
        e
    };
    for (angle, shown) in [(json!("-1 deg"), "not -1°"), (json!(90), "not 90°"), (json!("89.5 deg"), "not 89.5°"), (json!("120 deg"), "not 120°")]
    {
        for hole in [seat(angle.clone()), json!({"far": {"type": "counterbore", "cb_diameter": 8, "cb_depth": 4, "cb_angle": angle}})] {
            let e = refused(hole.clone());
            assert!(e.contains("cb_angle") && e.contains("from 0° to 89° from the hole's axis") && e.contains(shown), "{hole}: {e}");
        }
    }
    assert!(refused(seat(json!("3 mm"))).contains("cb_angle"));
    assert!(refused(seat(json!(true))).contains("cb_angle"));
    for ty in ["simple", "drilled", "countersink"] {
        let e = refused(json!({"type": ty, "cs_diameter": 8, "cb_angle": "2 deg"}));
        assert!(e.contains("`cb_angle` needs `type: counterbore`"), "{ty}: {e}");
    }
    // The widest that is taken: 8 + 2 · 0.05 · tan 89° = 13.729 mm across at the face.
    let mut wide = seat_block(json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 0.05, "cb_angle": "89 deg"}));
    let left = 4800.0 - cyl(2.0, 11.95) - frustum(4.0, 4.0 + 0.05 * 57.289_961_630_759_42, 0.05);
    assert!((measure(&mut wide).unwrap().0 - left).abs() < 1e-6 * left);

    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 12, "corner": [0, 0, 0]})).unwrap();
    run(&mut s, "parameters.add", json!({"name": "draft", "expression": "2 deg"})).unwrap();
    let mut p = seat(json!("draft"));
    p.as_object_mut().unwrap().extend(json!({"position": [10, 10, 12], "diameter": 4, "name": "H"}).as_object().unwrap().clone());
    run(&mut s, "solid.hole", p).unwrap();
    let t5 = 0.087_488_663_525_924;
    run(&mut s, "parameters.change", json!({"name": "draft", "expression": "5 deg"})).unwrap();
    let left = 4800.0 - cyl(2.0, 8.0) - frustum(4.0, 4.0 + 4.0 * t5, 4.0);
    assert!((measure(&mut s).unwrap().0 - left).abs() < 1e-6 * left, "the wall follows its parameter");
    let _ = s.execute("parameters.change", &json!({"name": "draft", "expression": "90 deg"}));
    let hole = s.doc.find_feature("H").unwrap().id;
    let error = s.model.result(hole).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("from 0° to 89°") && error.contains("not 90°"), "{error}");
}

/// #37694 with what else a counterbored hole takes: a blind depth, a bridge under the seat, a depth
/// counted from a position above the face, a seat deeper than the part, one at the far side (`same`
/// copies the angle) and a pattern's copies.
#[test]
fn a_leaning_counterbore_goes_with_the_holes_other_options() {
    let t = 0.176_326_980_708_464_98; // tan 10°
    let taken = |hole: Value| 4800.0 - measure(&mut seat_block(hole)).unwrap().0;
    let same = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-6 * 4800.0, "{what}: {got} mm³ taken, want {want}");
    let mut p = seat(json!("10 deg"));
    let recess = frustum(4.0, 4.0 + 4.0 * t, 4.0);
    // Blind, 9 deep: 5 of bore under the seat.
    p["depth"] = json!(9);
    same(taken(p.clone()), recess + cyl(2.0, 5.0), "blind");
    // Two bridge layers of 0.2 under the seat, cut as a straight counterbore's: out to the seat's
    // own ⌀8, not to the mouth's.
    p["bridge"] = json!("0.2 mm");
    same(taken(p.clone()), recess + cyl(2.0, 5.0) + bridges(4.0, 2.0), "bridged");
    p.as_object_mut().unwrap().remove("bridge");
    // Measured from 1 above the face, both depths reach 1 less into the part. The seat keeps its
    // ⌀8 where it ends, so the rim on the face is 8 + 2 · 3 · tan 10° across.
    p["position"] = json!([10, 10, 13]);
    p["measure_from"] = json!("position");
    same(taken(p.clone()), frustum(4.0, 4.0 + 3.0 * t, 3.0) + cyl(2.0, 5.0), "measured from the position");
    // A seat 14 deep in the 12 mm part, through all, comes out of it: 8 + 2 · 2 · tan 10° across at
    // the bottom face, 8 + 2 · 14 · tan 10° at the top.
    let deep = json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 14, "cb_angle": "10 deg"});
    same(taken(deep), frustum(4.0 + 2.0 * t, 4.0 + 14.0 * t, 12.0), "past the exit");
    // At both ends, the angle copied.
    let mut both = seat(json!("10 deg"));
    both["far"] = json!("same");
    same(taken(both.clone()), 2.0 * recess + cyl(2.0, 4.0), "both ends");
    let mut s = seat_block(both);
    assert!(!solid_at(&s, Vec3::new(14.6, 10.0, 0.1)) && solid_at(&s, Vec3::new(14.1, 10.0, 3.9)), "the far seat opens downwards");
    assert!(
        matches!(&s.doc.find_feature("H").unwrap().kind, solidcraft_doc::FeatureKind::Hole { far: Some(solidcraft_doc::HoleSeat::Counterbore { cb_angle: Some(a), .. }), .. } if a.as_str().contains("10"))
    );
    // Only at the far side, under a plain hole.
    let far = json!({"far": {"type": "counterbore", "cb_diameter": 8, "cb_depth": 4, "cb_angle": "10 deg"}});
    same(taken(far), recess + cyl(2.0, 8.0), "the far side alone");
    // A pattern's copy in a second block, beside the first and joined to it.
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 12, "corner": [20, 0, 0], "operation": "join", "name": "More"})).unwrap();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "Row"})).unwrap();
    let (v, _) = measure(&mut s).unwrap();
    same(9600.0 - v, 2.0 * (2.0 * recess + cyl(2.0, 4.0)), "a pattern of two");
}

/// #37694: the wide mouth is cut into the hole's own face only. What stands beside the rim on
/// another level keeps its material, as beside a countersink (#5041).
#[test]
fn a_leaning_counterbore_beside_a_wall_leaves_the_wall_whole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 12, "corner": [0, 0, 0], "name": "Block"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 20, "height": 20, "corner": [16, 0, 12], "operation": "join", "name": "Wall"})).unwrap();
    let (before, _) = measure(&mut s).unwrap();
    // The mouth is 8 + 2 · 4 · tan 45° = 16 across: from x = 2 to 18, under the wall from 16 on.
    run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "direction": [0, 0, -1], "diameter": 4, "type": "counterbore", "cb_diameter": 8, "cb_depth": 4, "cb_angle": "45 deg"})).unwrap();
    let (after, _) = measure(&mut s).unwrap();
    let want = frustum(4.0, 8.0, 4.0) + cyl(2.0, 8.0);
    assert!((before - after - want).abs() < 1e-6 * before, "{} mm³ taken, want {want}", before - after);
    assert!(solid_at(&s, Vec3::new(16.5, 10.0, 12.5)), "the wall over the rim");
}

/// #37693's recess, ⌀8, with 2 mm of material left behind the hole unless `more` says otherwise.
fn recess(more: Value) -> Value {
    let mut far = json!({"type": "recess", "diameter": 8, "wall": 2});
    far.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    far
}

/// A 20 x 20 block from the origin, `thick` high, with its top at z = 0 going down, so a depth is a
/// height with its sign turned.
fn hung_block(thick: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": thick, "corner": [-10, -10, -thick], "body_name": "Block"})).unwrap();
    s
}

/// Drills #37693's hole, ⌀4 and 6 deep, down the z axis from the origin, with `more` of its options.
fn blind(s: &mut Session, more: Value) -> Result<Value, String> {
    let mut p = json!({"position": [0, 0, 0], "direction": [0, 0, -1], "diameter": 4, "depth": 6, "far": recess(json!({})), "name": "H"});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    run(s, "solid.hole", p)
}

/// #37693's own block and sizes. 12 mm thick, a ⌀4 hole 6 deep and 2 mm of material leave a ⌀8 recess
/// 12 − 6 − 2 = 4 deep: 4800 − 24π − 64π = 4523.540 mm³. The thickness raised to 14 makes it 6 deep
/// and leaves the 2 mm: 5600 − 24π − 96π = 5223.009 mm³. The part is the one a second blind hole
/// from below makes, and it is saved and opened again as it is.
#[test]
fn a_rear_recess_keeps_its_wall_behind_a_blind_hole() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "thick", "expression": "12 mm"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": "thick", "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let p = json!({"position": [10, 10, "thick"], "direction": [0, 0, -1], "diameter": 4, "depth": 6, "far": recess(json!({})), "name": "H"});
    run(&mut s, "solid.hole", p).unwrap();
    for (thick, deep, volume) in [(12.0, 4.0, 4523.540), (14.0, 6.0, 5223.009), (12.0, 4.0, 4523.540)] {
        run(&mut s, "parameters.change", json!({"name": "thick", "expression": format!("{thick} mm")})).unwrap();
        let left = 400.0 * thick - cyl(2.0, 6.0) - cyl(4.0, deep);
        assert!((left - volume).abs() < 1e-3, "{left}");
        let (v, _) = measure(&mut s).unwrap();
        assert!((v - left).abs() < 1e-6 * left, "{thick} mm thick: {v} mm³ left, want {left}");
        // The block's six faces, the two floors and the two walls.
        assert_eq!(face_kinds(&s), (8, 2, vec![]), "{thick} mm thick");
        for (x, z, solid) in [
            (1.99, thick - 5.999, false),
            (0.0, thick - 6.001, true),
            (0.0, deep + 0.001, true),
            (3.99, deep - 0.001, false),
            (4.01, deep - 0.001, true),
            (2.01, thick - 3.0, true),
        ] {
            assert_eq!(solid_at(&s, Vec3::new(10.0 + x, 10.0, z)), solid, "{thick} mm thick: {x} off the axis at z = {z}");
        }
    }
    let saved = s.doc.to_json();
    assert!(saved.contains("\"recess\""), "the design saves the recess");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(measure(&mut reopened).unwrap(), measure(&mut s).unwrap());

    let mut two = seat_block(json!({"depth": 6}));
    run(&mut two, "solid.hole", json!({"position": [10, 10, 0], "direction": [0, 0, 1], "diameter": 8, "depth": 4})).unwrap();
    let (v, faces) = measure(&mut two).unwrap();
    let own = measure(&mut s).unwrap();
    assert!((v - own.0).abs() < 1e-9 * v && faces == own.1, "two holes {v}, {faces}; one with a recess {own:?}");

    // An edit takes the recess away, or changes one of its sizes, and undo brings it back.
    let of = |s: &mut Session, far: Value| {
        let (id, set) = edit(json!({"far": far}));
        run(s, id, set).unwrap();
        4800.0 - measure(s).unwrap().0
    };
    assert!((of(&mut s, Value::Null) - cyl(2.0, 6.0)).abs() < 1e-6 * 4800.0);
    run(&mut s, "edit.undo", json!({})).unwrap();
    assert_eq!(measure(&mut s).unwrap(), own);
    let taken = of(&mut s, json!({"type": "recess", "diameter": "3 mm", "wall": "2.5 mm"}));
    assert!((taken - cyl(2.0, 6.0) - cyl(1.5, 3.5)).abs() < 1e-6 * 4800.0, "a recess narrower than its hole: {taken}");
}

/// #37693: a design saved without a recess holds nothing of it, and opens as it was.
#[test]
fn a_blind_hole_without_a_recess_is_the_one_it_always_was() {
    let mut plain = seat_block(json!({"depth": 6}));
    let want = measure(&mut plain).unwrap();
    let saved = plain.doc.to_json();
    assert!(!saved.contains("\"recess\"") && !saved.contains("\"far\""), "{saved}");
    let mut null = seat_block(json!({"depth": 6, "far": null}));
    assert_eq!(measure(&mut null).unwrap(), want);
    let mut old = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(measure(&mut old).unwrap(), want);
}

/// #37693: the material counts from the hole's deepest point. A 118° drill point on a ⌀4 hole reaches
/// 2 / tan 59° = 1.201721 past its shoulder, so 6 deep in the 12 mm block, with 2 mm left behind the
/// tip, the recess is 2.798279 deep: the tip is 2 from it, and every other place is farther. The hole's
/// own options change nothing about that: a counterbore, a countersink or a modelled thread at its
/// entry, its depth counted from a position above the face, and To Object.
#[test]
fn a_rear_recess_counts_its_wall_from_the_drill_points_tip() {
    let point = 2.0 / 59f64.to_radians().det_tan();
    assert!((point - 1.201_721).abs() < 1e-6);
    let deep = 12.0 - 6.0 - point - 2.0;
    let mut s = hung_block(12.0);
    let taken = |s: &mut Session| 4800.0 - measure(s).unwrap().0;
    let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-6 * 4800.0, "{what}: {got} mm³ taken, want {want}");
    blind(&mut s, json!({"type": "drilled", "tip_angle": "118 deg"})).unwrap();
    near(taken(&mut s), cyl(2.0, 6.0) + tip(2.0) + cyl(4.0, deep), "drilled");
    assert!(!solid_at(&s, Vec3::new(0.0, 0.0, -6.0 - point + 0.001)) && solid_at(&s, Vec3::new(0.0, 0.0, -6.0 - point - 0.001)));
    assert!(solid_at(&s, Vec3::new(3.9, 0.0, -12.0 + deep + 0.001)) && !solid_at(&s, Vec3::new(3.9, 0.0, -12.0 + deep - 0.001)));

    let flat = cyl(2.0, 6.0) + cyl(4.0, 4.0);
    for (more, want, what) in [
        (json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 2}), cyl(2.0, 4.0) + cyl(4.0, 6.0), "counterbore"),
        (
            json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 2, "tip_angle": "118 deg"}),
            cyl(2.0, 4.0) + tip(2.0) + cyl(4.0, 2.0 + deep),
            "counterbore and drill point",
        ),
        (json!({"type": "countersink", "cs_diameter": 6}), csink(3.0, 2.0).0 + cyl(2.0, 5.0) + cyl(4.0, 4.0), "countersink"),
        (json!({"position": [0, 0, 1], "measure_from": "position", "depth": 7}), flat, "measured from above the face"),
        (json!({"depth": null, "to": [0, 0, -6]}), flat, "to a point"),
    ] {
        let mut s = hung_block(12.0);
        blind(&mut s, more).unwrap();
        near(taken(&mut s), want, what);
    }
    // A modelled thread cuts its own wall wider than the drill; its bottom is where the drill's is.
    let mut s = hung_block(12.0);
    let tapped = json!({"diameter": null, "thread": "M5", "modeled": true, "thread_depth": 4});
    blind(&mut s, tapped).unwrap();
    assert!(!solid_at(&s, Vec3::new(3.9, 0.0, -8.001)) && solid_at(&s, Vec3::new(3.9, 0.0, -7.999)), "the recess's floor");
    assert!(!solid_at(&s, Vec3::new(1.9, 0.0, -5.999)) && solid_at(&s, Vec3::new(1.9, 0.0, -6.001)), "the hole's");
}

/// #37693: a hole that breaks through, one that leaves no room for the recess, and sizes that are none
/// are refused with the reason and the numbers, and the design stays as it was. A thickness that
/// shrinks later fails the hole with the same reason. A blind hole's far counterbore, which is still
/// refused, says that there is a recess.
#[test]
fn a_rear_recess_that_cannot_be_is_refused_with_its_sizes() {
    let refused = |more: Value| {
        let mut s = hung_block(12.0);
        let before = (measure(&mut s).unwrap(), s.doc.to_json());
        let e = blind(&mut s, more.clone()).err().unwrap_or_else(|| panic!("{more} was accepted"));
        assert_eq!((measure(&mut s).unwrap(), s.doc.to_json()), before, "{more} changed the design");
        e
    };
    let drilled = |depth: f64| json!({"depth": depth, "type": "drilled", "tip_angle": "118 deg"});
    let far = |more: Value| json!({"far": recess(more)});
    for (more, says) in [
        (json!({"depth": 12}), vec!["breaks through", "12 mm deep", "the part ends 12 mm"]),
        (json!({"depth": 15}), vec!["breaks through", "15 mm deep", "the part ends 12 mm"]),
        // Its shoulder is in the material, the tip of its drill point is not.
        (drilled(11.0), vec!["breaks through", "12.201721 mm deep at the tip of its drill point", "the part ends 12 mm"]),
        (json!({"depth": 11}), vec!["no room", "11 mm deep", "2 mm of material", "reaches 13 mm", "ends 12 mm"]),
        (json!({"depth": 10}), vec!["no room", "10 mm deep", "reaches 12 mm", "ends 12 mm"]),
        (drilled(9.0), vec!["no room", "10.201721 mm deep at the tip of its drill point", "ends 12 mm"]),
        (json!({"depth": null}), vec!["needs a blind hole", "Through All"]),
        (far(json!({"wall": 0})), vec!["material left", "more than 0 mm", "not 0 mm"]),
        (far(json!({"wall": -1})), vec!["material left", "not -1 mm"]),
        (far(json!({"diameter": 0})), vec!["recess diameter", "not 0 mm"]),
        (far(json!({"wall": null})), vec!["wall"]),
        (far(json!({"wall": "2 deg"})), vec!["far.wall"]),
        (json!({"far": {"type": "counterbore", "cb_diameter": 8, "cb_depth": 4}}), vec!["far-side seat", "far-side recess"]),
    ] {
        let e = refused(more.clone());
        assert!(says.iter().all(|s| e.contains(s)), "{more}: {e}");
    }
    // The least room there is: 0.001 mm.
    blind(&mut hung_block(12.0), json!({"depth": 9.999})).unwrap();

    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "thick", "expression": "12 mm"})).unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": "thick", "corner": [0, 0, 0]})).unwrap();
    let p = json!({"position": [10, 10, "thick"], "direction": [0, 0, -1], "diameter": 4, "depth": 6, "far": recess(json!({})), "name": "H"});
    run(&mut s, "solid.hole", p).unwrap();
    let hole = s.doc.find_feature("H").unwrap().id;
    for (thick, says) in [("7.5 mm", "no room"), ("5 mm", "breaks through")] {
        let _ = s.execute("parameters.change", &json!({"name": "thick", "expression": thick}));
        let error = s.model.result(hole).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains(says) && error.contains(thick), "{thick}: {error}");
    }
}

/// #37693: an opposite face that isn't square to the hole. The recess goes on the axis from where that
/// face is there, and the hole is refused once the face comes nearer to its bottom than the material
/// left. Under a slope s the face lies 12 − s·x below the top at x off the axis, so it is
/// (6 − 2 s) / √(1 + s²) from the rim of the ⌀4 bottom, 6 deep: 2 mm at s = 4/3.
#[test]
fn a_rear_recess_keeps_its_wall_under_a_slanted_or_round_opposite_face() {
    let slanted = |slope: f64| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Outline"})).unwrap();
        let outline = json!([[-5, 0], [5, 0], [5, 5.0 * slope - 12.0], [-5, -5.0 * slope - 12.0]]);
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true})).unwrap();
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 20, "direction": "symmetric", "operation": "new"})).unwrap();
        s
    };
    for slope in [0.1, 1.0, 1.32] {
        let mut s = slanted(slope);
        let (before, _) = measure(&mut s).unwrap();
        blind(&mut s, json!({})).unwrap_or_else(|e| panic!("slope {slope}: {e}"));
        for (x, z, solid) in [(-3.9, -8.001, false), (-3.9, -7.999, true), (0.0, -8.001, false), (0.0, -7.999, true), (0.0, -6.001, true)] {
            assert_eq!(solid_at(&s, Vec3::new(x, 0.0, z)), solid, "slope {slope}: {x} off the axis at z = {z}");
        }
        if slope < 1.0 {
            // The part of a cylinder below a slanted plane holds its axis's length times its section.
            let (after, _) = measure(&mut s).unwrap();
            let want = cyl(2.0, 6.0) + cyl(4.0, 4.0);
            assert!((before - after - want).abs() < 1e-3, "slope {slope}: {} taken, want {want}", before - after);
        }
    }
    let mut s = slanted(1.35);
    let before = measure(&mut s).unwrap();
    let e = blind(&mut s, json!({})).unwrap_err();
    assert!(e.contains("less than 2 mm of material") && e.contains("6 mm deep") && e.contains("slants"), "{e}");
    assert_eq!(measure(&mut s).unwrap(), before);
    // Under a drill point the slope starts at its tip's level: the rim is farther from the face then.
    let mut s = slanted(1.35);
    blind(&mut s, json!({"depth": 5, "type": "drilled", "tip_angle": "118 deg"})).unwrap();

    // A round bar, ⌀24, its axis along y: 24 mm through. The recess is 24 − 6 − 2 = 16 deep on the
    // axis and takes all of the round side below it.
    let bar = |r: f64| {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": r, "height": 40, "base": [0, -20, -r], "axis": [0, 1, 0]})).unwrap();
        s
    };
    let mut s = bar(12.0);
    blind(&mut s, json!({})).unwrap();
    for (x, z, solid) in [(3.95, -8.001, false), (3.95, -7.999, true), (3.95, -23.3, false), (0.0, -6.001, true)] {
        assert_eq!(solid_at(&s, Vec3::new(x, 0.0, z)), solid, "bar: {x} off the axis at z = {z}");
    }
    // A bar ⌀9 with 1.5 mm to leave: the rim of the bottom, 6 deep, is 4.5 − √(2² + 1.5²) = 2 mm from
    // its side. With 2.4 mm to leave, it is nearer than that, though 0.6 mm is left for the recess.
    blind(&mut bar(4.5), json!({"far": recess(json!({"wall": 1.5}))})).unwrap();
    let e = blind(&mut bar(4.5), json!({"far": recess(json!({"wall": 2.4}))})).unwrap_err();
    assert!(e.contains("less than 2.4 mm of material") && e.contains("curves"), "{e}");
}

/// #37693: what else lies near the hole's bottom. A cut from below that comes nearer than the material
/// left is refused, one farther away is not. The part's own side, and a slot all the way through beside
/// the hole, are no opposite face. A cavity's near side is one: in a tube the recess is cut into the
/// inside of the wall drilled, and the other wall stays whole.
#[test]
fn a_rear_recess_looks_at_all_the_material_behind_its_hole() {
    // A pocket from below, its nearest corner at (x, z): from the rim (2, −6) it is hypot(x − 2, z + 6) away.
    let pocket = |x: f64, top: f64| {
        let mut s = hung_block(12.0);
        run(&mut s, "solid.box", json!({"length": 3, "width": 6, "height": 12.0 + top, "corner": [x, -3, -12], "operation": "cut"})).unwrap();
        s
    };
    let e = blind(&mut pocket(3.0, -7.0), json!({})).unwrap_err();
    assert!(e.contains("less than 2 mm of material") && e.contains("another cut"), "{e}");
    // 2.69 mm away, though nearer to the axis than the bottom's radius and the material together.
    blind(&mut pocket(3.9, -7.9), json!({})).unwrap();
    // A pocket under half of the hole that goes up past its bottom: it opens into it.
    let e = blind(&mut pocket(1.0, -3.0), json!({})).unwrap_err();
    assert!(e.contains("less than 2 mm of material"), "{e}");

    // 0.5 mm from the part's side, 1 mm from a slot, and beside a spline side.
    for x in [7.5, -7.5] {
        let mut s = hung_block(12.0);
        blind(&mut s, json!({"position": [x, 0, 0], "far": recess(json!({"diameter": 3}))})).unwrap_or_else(|e| panic!("beside a side: {e}"));
    }
    let mut slotted = hung_block(12.0);
    run(&mut slotted, "solid.box", json!({"length": 1, "width": 6, "height": 12, "corner": [3, -3, -12], "operation": "cut"})).unwrap();
    blind(&mut slotted, json!({"far": recess(json!({"diameter": 3}))})).unwrap();

    // A ⌀2 cross hole 7.5 below the face, right behind the hole's bottom.
    let mut s = hung_block(12.0);
    run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 30, "base": [0, -15, -8.5], "axis": [0, 1, 0], "operation": "cut"})).unwrap();
    let e = blind(&mut s, json!({})).unwrap_err();
    assert!(e.contains("no room") && e.contains("ends 7.5 mm"), "{e}");

    // A tube with 12 mm walls about a space 10 high.
    let mut s = hung_block(34.0);
    run(&mut s, "solid.box", json!({"length": 16, "width": 20, "height": 10, "corner": [-8, -10, -22], "operation": "cut"})).unwrap();
    let (before, _) = measure(&mut s).unwrap();
    blind(&mut s, json!({})).unwrap();
    let (after, _) = measure(&mut s).unwrap();
    let want = cyl(2.0, 6.0) + cyl(4.0, 4.0);
    assert!((before - after - want).abs() < 1e-6 * before, "{} mm³ taken, want {want}", before - after);
    assert!(!solid_at(&s, Vec3::new(3.9, 0.0, -11.0)) && solid_at(&s, Vec3::new(0.0, 0.0, -22.001)), "the drilled wall's inside only");
}

/// #37693: each hole of a sketch and each copy of a pattern or a mirror has the recess its own place
/// has room for, with the same material behind it. A copy with no room for one fails the pattern with
/// the reason, and one that misses the part is only a miss.
#[test]
fn a_rear_recess_follows_the_thickness_at_every_copy() {
    // 12 mm thick up to x = 20 and 14 from there, stepped at the bottom; 7 mm from x = 40 to 80.
    let stepped = || {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 12, "corner": [-20, -20, -12], "body_name": "Plate"})).unwrap();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 2, "corner": [20, -20, -14], "operation": "join"})).unwrap();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 7, "corner": [40, -20, -7], "operation": "join"})).unwrap();
        run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 7, "corner": [40, -20, -14], "operation": "cut"})).unwrap();
        s
    };
    let both = 2.0 * cyl(2.0, 6.0) + cyl(4.0, 4.0) + cyl(4.0, 6.0);
    let floors = |s: &Session, what: &str| {
        for (x, z) in [(0.0, -8.0), (30.0, -8.0)] {
            assert!(!solid_at(s, Vec3::new(x + 3.9, 0.0, z - 0.001)) && solid_at(s, Vec3::new(x + 3.9, 0.0, z + 0.001)), "{what}: the floor at {x}");
        }
        assert!(!solid_at(s, Vec3::new(33.9, 0.0, -13.9)), "{what}: the thick half's recess is open below");
    };
    let row = |count: usize| json!({"features": ["H"], "dir1": [1, 0, 0], "count1": count, "spacing1": 30, "name": "Row"});
    let mut s = stepped();
    let (before, _) = measure(&mut s).unwrap();
    blind(&mut s, json!({})).unwrap();
    run(&mut s, "solid.pattern.rectangular", row(2)).unwrap();
    assert!((before - measure(&mut s).unwrap().0 - both).abs() < 1e-6 * before, "a pattern of two");
    floors(&s, "pattern");

    let mut s = stepped();
    blind(&mut s, json!({})).unwrap();
    let mirror = json!({"features": ["H"], "plane": {"origin": [15, 0, 0], "normal": [1, 0, 0]}});
    run(&mut s, "solid.mirror", mirror).unwrap();
    assert!((before - measure(&mut s).unwrap().0 - both).abs() < 1e-6 * before, "a mirror");
    floors(&s, "mirror");

    let mut s = stepped();
    for (id, p) in points(lifted(0.0), &[[0.0, 0.0], [30.0, 0.0]]) {
        run(&mut s, id, p).unwrap();
    }
    let p = json!({"sketch": "P", "points": ["q0", "q1"], "diameter": 4, "depth": 6, "far": recess(json!({})), "name": "H"});
    run(&mut s, "solid.hole", p).unwrap();
    assert!((before - measure(&mut s).unwrap().0 - both).abs() < 1e-6 * before, "two points of a sketch");
    floors(&s, "sketch");

    // A third copy where the plate is 7 mm thick.
    let mut s = stepped();
    blind(&mut s, json!({})).unwrap();
    let e = run(&mut s, "solid.pattern.rectangular", row(3)).unwrap_err();
    assert!(e.contains("no room") && e.contains("ends 7 mm"), "{e}");
    // On the very edge of the step there is no one thickness to go by. Beside it there is: 1 mm on the
    // thin side the 2 mm are left below the hole and below the recess's floor alike.
    let mut s = stepped();
    let e = blind(&mut s, json!({"position": [20, 0, 0]})).unwrap_err();
    assert!(e.contains("runs along a face or an edge"), "{e}");
    // So too in a side of the part, or beside it where only the bore's rim cuts: a hole without its
    // recess is not made in silence.
    for y in [-20.0, -21.5] {
        let before = measure(&mut s).unwrap();
        let e = blind(&mut s, json!({"position": [0, y, 0]})).unwrap_err();
        assert!(e.contains("or beside it"), "{y}: {e}");
        assert_eq!(measure(&mut s).unwrap(), before);
    }
    blind(&mut s, json!({"position": [19, 0, 0]})).unwrap();
    for (x, z, solid) in
        [(19.0, -7.98, true), (19.0, -8.02, false), (15.1, -7.98, true), (15.1, -8.02, false), (22.9, -7.98, true), (22.9, -8.02, false)]
    {
        assert_eq!(solid_at(&s, Vec3::new(x, 0.0, z)), solid, "beside the step: x = {x}, z = {z}");
    }
    // What the thick side has past the face on the axis is not the recess's to cut, as a far
    // counterbore leaves it.
    assert!(solid_at(&s, Vec3::new(22.0, 0.0, -13.0)) && !solid_at(&s, Vec3::new(22.0, 0.0, -11.9)));
    // A third copy past the end of the part.
    let mut s = hung_block(12.0);
    blind(&mut s, json!({"position": [-5, 0, 0], "far": recess(json!({"diameter": 3}))})).unwrap();
    let p = json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10});
    run(&mut s, "solid.pattern.rectangular", p).unwrap();
    let want = 2.0 * (cyl(2.0, 6.0) + cyl(1.5, 4.0));
    assert!((4800.0 - measure(&mut s).unwrap().0 - want).abs() < 1e-6 * 4800.0, "two on the block, one past it");
}
