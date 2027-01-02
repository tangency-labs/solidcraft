//! `motion.load_case` against hand-worked numbers: peaks and envelopes, the rigid groups, poses and
//! frames, the files, and inputs it must refuse. The first part is the summaries on plain numbers;
//! the second runs the command on small assemblies. The mechanics (cuts, wrenches, bolt groups)
//! are tested with them in `solidcraft_dynamics::loads`.

use std::f64::consts::TAU;

use serde_json::{Value, json};
use solidcraft_doc::IDENTITY;
use solidcraft_doc::joints::{JointOrigin, Snap};
use solidcraft_dynamics::Mat3;
use solidcraft_kernel::api::Vec3;

use super::math;
use super::{Edge, PartFrame, Pose, axis_of, body_now, faces_of, reach, settings_of};
use crate::Session;
use crate::schema::motion_load_case::{Interface, InterfaceFrame, InterfaceKind, LoadCaseResult, WrenchSample};
use crate::schema::motion_simulate::SimulateParams;

const G: f64 = 9806.65;

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn vec_close(a: Vec3, b: Vec3, tol: f64) -> bool {
    close(a.x, b.x, tol) && close(a.y, b.y, tol) && close(a.z, b.z, tol)
}

fn down() -> Vec3 {
    Vec3::new(0.0, 0.0, -G)
}

// ---- Peaks and envelopes ----

fn sample(time: f64, force: [f64; 3], moment: [f64; 3]) -> WrenchSample {
    WrenchSample { time, force, moment }
}

fn series() -> Vec<WrenchSample> {
    vec![
        sample(0.0, [3.0, 4.0, 0.0], [0.0, 0.0, 2.0]),
        sample(1.0, [0.0, 0.0, -10.0], [1.0, 0.0, 0.0]),
        sample(2.0, [6.0, 8.0, 0.0], [0.0, 3.0, 4.0]),
        sample(3.0, [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
    ]
}

#[test]
fn the_peaks_are_the_worst_instants() {
    let peaks = math::peaks(&series()).unwrap();
    // |F|: 5, 10, 10, 1: the first of the two largest wins.
    assert_eq!((peaks.max_force.time, peaks.max_force.score), (1.0, 10.0));
    assert_eq!(peaks.max_force.force, [0.0, 0.0, -10.0]);
    // |M|: 2, 1, 5, 0.
    assert_eq!((peaks.max_moment.time, peaks.max_moment.score), (2.0, 5.0));
    assert_eq!(peaks.max_moment.moment, [0.0, 3.0, 4.0]);
    // |F|/10 + |M|/5: 0.9, 1.2, 2.0, 0.1.
    assert_eq!(peaks.combined.time, 2.0);
    assert!(close(peaks.combined.score, 2.0, 1e-12));
    assert!(math::peaks(&[]).is_none() && math::envelope(&[]).is_none());
    // A run with no moment at all has a zero moment peak, and a combined peak from the force alone.
    let flat = [sample(0.0, [1.0, 0.0, 0.0], [0.0; 3]), sample(1.0, [2.0, 0.0, 0.0], [0.0; 3])];
    let peaks = math::peaks(&flat).unwrap();
    assert_eq!((peaks.max_moment.time, peaks.max_moment.score), (0.0, 0.0));
    assert_eq!((peaks.combined.time, peaks.combined.score), (1.0, 1.0));
}

#[test]
fn the_envelope_is_the_min_and_max_of_each_component() {
    let e = math::envelope(&series()).unwrap();
    let r = |c: crate::schema::motion_load_case::ComponentRange| (c.min, c.max, c.time_of_min, c.time_of_max);
    assert_eq!(r(e.fx), (0.0, 6.0, 1.0, 2.0));
    assert_eq!(r(e.fy), (0.0, 8.0, 1.0, 2.0));
    assert_eq!(r(e.fz), (-10.0, 1.0, 1.0, 3.0));
    assert_eq!(r(e.mx), (0.0, 1.0, 0.0, 1.0));
    assert_eq!(r(e.my), (0.0, 3.0, 0.0, 2.0));
    assert_eq!(r(e.mz), (0.0, 4.0, 1.0, 2.0));
    assert_eq!(math::range([(5.0, 2.0)].into_iter()).map(|c| (c.min, c.max)), Some((2.0, 2.0)));
    assert!(math::range(std::iter::empty()).is_none());
}

// ---- Graph, poses and frames ----

#[test]
fn a_cut_on_a_loop_cannot_split_the_group() {
    // 1 — 2 — 3 in a chain, and a closing edge 3 — 1.
    let chain = vec![Edge { joint: Some(10), a: 1, b: 2 }, Edge { joint: Some(11), a: 2, b: 3 }];
    // Cutting 2 — 3 leaves {1, 2} and {3}.
    assert_eq!(reach(&chain, 2, 1).into_iter().collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(reach(&chain, 3, 1).into_iter().collect::<Vec<_>>(), vec![3]);
    assert!(!reach(&chain, 2, 1).contains(&3));
    let mut looped = chain;
    looped.push(Edge { joint: Some(12), a: 3, b: 1 });
    // Cutting 1 — 2 still joins them through 3.
    assert!(reach(&looped, 1, 0).contains(&2));
    // A nesting tie holds as well, though it is no joint.
    let tied = [Edge { joint: Some(10), a: 1, b: 2 }, Edge { joint: None, a: 2, b: 1 }];
    assert!(reach(&tied, 1, 0).contains(&2));
}

fn quarter_turn() -> Mat3 {
    Mat3::from_cols(Vec3::new(0.0, 1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0))
}

#[test]
fn vectors_follow_the_part_as_it_turns() {
    let part = PartFrame { inverse: IDENTITY, axes: Mat3::IDENTITY };
    let pose = Pose { x: Vec3::ZERO, turn: quarter_turn(), omega: Vec3::ZERO, alpha: Vec3::ZERO, a: Vec3::ZERO };
    // Turned a quarter about z, the part's x is the world's y: a world force along x is along −y of the part.
    let local = part.local(&pose, Vec3::new(1.0, 0.0, 0.0));
    assert!(vec_close(local, Vec3::new(0.0, -1.0, 0.0), 1e-12), "{local:?}");
    let local = part.local(&pose, Vec3::new(0.0, 1.0, 0.0));
    assert!(vec_close(local, Vec3::new(1.0, 0.0, 0.0), 1e-12), "{local:?}");
    // A part placed with its x along the world's z, at the start.
    let tilted = PartFrame { inverse: IDENTITY, axes: Mat3::from_cols(Vec3::Z, Vec3::Y, -Vec3::X) };
    assert!(vec_close(tilted.direction(Vec3::Z), Vec3::X, 1e-12));
    let rest = Pose { turn: Mat3::IDENTITY, ..pose };
    assert!(vec_close(tilted.local(&rest, Vec3::new(1.0, 2.0, 3.0)), Vec3::new(3.0, 2.0, -1.0), 1e-12));
}

#[test]
fn a_body_of_the_group_moves_and_turns_with_it() {
    use crate::cmd::mass_properties::MassBody;
    // 2 kg centred 10 mm from the group's centre, I = diag(1, 2, 3), the group at (5, 0, 0) and turned a quarter about z.
    let placed = super::Placed { index: 0, center: Vec3::ZERO, axes: Mat3::IDENTITY, local_center: Vec3::ZERO };
    let pose = Pose { x: Vec3::new(5.0, 0.0, 0.0), turn: quarter_turn(), omega: Vec3::ZERO, alpha: Vec3::ZERO, a: Vec3::ZERO };
    let b0 = MassBody { mass: 2.0, center: Vec3::new(10.0, 0.0, 0.0), inertia: Some([[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 3.0]]) };
    let now = body_now(&b0, &placed, &pose);
    assert!(vec_close(now.center, Vec3::new(5.0, 10.0, 0.0), 1e-12), "{:?}", now.center);
    // R · diag(1, 2, 3) · Rᵀ swaps the x and y moments.
    assert!(close(now.inertia.0[0][0], 2.0, 1e-12) && close(now.inertia.0[1][1], 1.0, 1e-12) && close(now.inertia.0[2][2], 3.0, 1e-12));
    assert!(close(now.inertia.0[0][1], 0.0, 1e-12));
    // Its centre's acceleration is the group's plus the turning terms.
    let spinning = Pose { omega: Vec3::new(0.0, 0.0, 2.0), a: Vec3::new(1.0, 0.0, 0.0), ..pose };
    let a = spinning.acceleration_at(now.center);
    // r = (0, 10, 0), ω × (ω × r) = −4·r.
    assert!(vec_close(a, Vec3::new(1.0, -40.0, 0.0), 1e-12), "{a:?}");
}

#[test]
fn joint_values_are_acted_on_along_the_axes_the_solver_uses() {
    use solidcraft_dynamics::JointKind as K;
    assert!(matches!(axis_of(K::Revolute, 0), Some(super::Axis::Angle)));
    assert!(matches!(axis_of(K::Cylindrical, 0), Some(super::Axis::Angle)));
    assert!(matches!(axis_of(K::Cylindrical, 1), Some(super::Axis::Along(2))));
    assert!(matches!(axis_of(K::Slider, 0), Some(super::Axis::Along(2))));
    assert!(matches!(axis_of(K::Planar, 0), Some(super::Axis::Along(0))));
    assert!(matches!(axis_of(K::Planar, 1), Some(super::Axis::Along(1))));
    assert!(matches!(axis_of(K::Planar, 2), Some(super::Axis::Angle)));
    assert!(axis_of(K::Rigid, 0).is_none() && axis_of(K::Ball, 0).is_none() && axis_of(K::Revolute, 1).is_none());
}

#[test]
fn the_faces_a_joint_origin_names_are_listed() {
    let face = |name: &str| Some(name.to_string());
    let origin = JointOrigin::new(7, Snap::FaceCenter { pick: Vec3::ZERO, face: face("Face 3"), x: None, mesh_centre: false });
    let faces = faces_of(&origin, "near");
    assert_eq!(faces.len(), 1);
    assert_eq!((faces[0].side.as_str(), faces[0].occurrence, faces[0].face.as_str(), faces[0].role.as_str()), ("near", 7, "Face 3", "face"));
    let hole = JointOrigin::new(8, Snap::CircleCenter { pick: Vec3::ZERO, face: face("Hole 1"), end: face("Face 9"), past_chamfer: false, x: None });
    let faces = faces_of(&hole, "far");
    assert_eq!(faces.iter().map(|f| (f.face.as_str(), f.role.as_str())).collect::<Vec<_>>(), [("Hole 1", "face"), ("Face 9", "end")]);
    let edge = JointOrigin::new(9, Snap::Edge { pick: Vec3::ZERO, edge: face("Edge 2"), face: face("Face 4"), corner: None, axis: None });
    assert_eq!(faces_of(&edge, "near")[0].role, "edge_face");
    // A point names no face, and a face not named gives none.
    assert!(faces_of(&JointOrigin::new(1, Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None }), "near").is_empty());
    assert!(faces_of(&JointOrigin::new(1, Snap::FaceCenter { pick: Vec3::ZERO, face: None, x: None, mesh_centre: false }), "near").is_empty());
}

#[test]
fn the_run_settings_are_the_simulations_and_bad_ones_are_refused() {
    let sim = |v: Value| serde_json::from_value::<SimulateParams>(v).unwrap();
    let (settings, duration, gravity) = settings_of(&sim(json!({"duration": 2.0, "step": 0.002}))).unwrap();
    assert_eq!((duration, settings.duration, settings.output_interval), (2.0, 2.0, 0.02));
    assert!(vec_close(gravity, down(), 1e-9));
    let (_, _, gravity) = settings_of(&sim(json!({"duration": 1.0, "gravity": [0, 0, 0]}))).unwrap();
    assert_eq!(gravity, Vec3::ZERO);
    for bad in [
        json!({"duration": 0}),
        json!({"duration": -1}),
        json!({"duration": 4000}),
        json!({"duration": 1, "step": 0}),
        json!({"duration": 1, "output_interval": -1}),
        json!({"duration": 1, "gravity": [0, 0, 1e12]}),
        json!({"duration": 1, "integrator": {"type": "adaptive", "min_step": 1, "max_step": 0.1}}),
    ] {
        assert!(settings_of(&sim(bad.clone())).is_err(), "{bad}");
    }
}

// ---- The command, on assemblies ----

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn triple(v: &Value) -> [f64; 3] {
    [num(&v[0]), num(&v[1]), num(&v[2])]
}

/// A component with one box, grounded or not.
fn part(s: &mut Session, name: &str, grounded: bool, size: [f64; 3], corner: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": grounded}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
}

fn frame(s: &mut Session) {
    part(s, "Frame", true, [200.0, 20.0, 20.0], [-50.0, 10.0, 0.0]);
}

/// An arm 10 × 10 × 100 mm hanging from a hinge about Y at the origin, with a weight 10 × 10 × 20 mm
/// welded under it: at rest at its lowest point, so it stays there.
fn hanging(s: &mut Session) {
    frame(s);
    part(s, "Arm", false, [10.0, 10.0, 100.0], [-5.0, -5.0, -100.0]);
    part(s, "Weight", false, [10.0, 10.0, 20.0], [-5.0, -5.0, -120.0]);
    run(
        s,
        "joint.create",
        json!({"type": "revolute", "name": "Hinge", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 1, 0]},
               "b": {"occurrence": "Arm", "point": [0, 0, 0], "z": [0, 1, 0]}}),
    );
    run(
        s,
        "joint.create",
        json!({"type": "rigid", "name": "Weld", "flip": true,
               "a": {"occurrence": "Arm", "point": [0, 0, -100], "z": [0, 0, 1]},
               "b": {"occurrence": "Weight", "point": [0, 0, -100], "z": [0, 0, 1]}}),
    );
}

/// Whether an occurrence's name is `name`, or `name:N` as occurrences are numbered.
fn named(occurrence: &str, name: &str) -> bool {
    occurrence == name
        || occurrence.strip_prefix(name).and_then(|n| n.strip_prefix(':')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The mass of an occurrence (kg) as `assembly.mass_properties` gives it, by its component's name.
fn mass_of(s: &mut Session, name: &str) -> f64 {
    let r = run(s, "assembly.mass_properties", json!({}));
    let o = r["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"].as_str().is_some_and(|n| named(n, name)))
        .unwrap_or_else(|| panic!("no {name}: {r}"));
    num(&o["mass"]["mass_kg"])
}

fn case(s: &mut Session, occurrence: &str, extra: Value) -> Value {
    let mut p = json!({"occurrence": occurrence, "simulation": {"duration": 0.02, "output_interval": 0.01}});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(s, "motion.load_case", p)
}

fn interface<'a>(r: &'a Value, name: &str) -> &'a Value {
    r["interfaces"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap_or_else(|| panic!("no interface {name}: {r}"))
}

/// Within a relative `tol` of `want`, or an absolute one when `want` is tiny.
fn near(got: f64, want: f64, tol: f64) -> bool {
    (got - want).abs() <= tol * want.abs().max(1e-3)
}

/// An exploded view is display only. A level arm of 100 mm with a 10 mm cube welded on its end, held
/// at the hinge: the torque that holds it and the moment in the weld stay what gravity gives with
/// the cube's centre 105 mm out, also while a view shows the cube 200 mm farther.
#[test]
fn an_exploded_view_shown_changes_no_load() {
    let mut s = Session::default();
    frame(&mut s);
    part(&mut s, "Arm", false, [100.0, 10.0, 10.0], [0.0, -5.0, -5.0]);
    part(&mut s, "Weight", false, [10.0, 10.0, 10.0], [100.0, -5.0, -5.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Hinge", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 1, 0]},
               "b": {"occurrence": "Arm", "point": [0, 0, 0], "z": [0, 1, 0]}}),
    );
    run(&mut s, "joint.as_built", json!({"type": "rigid", "name": "Weld", "a": "Arm", "b": "Weight"}));
    // kg · mm/s² · mm is 1e-6 N·m. The weld's frame is at the weight's origin, over the hinge.
    let weld = mass_of(&mut s, "Weight") * G * 105.0 * 1e-6;
    let held = mass_of(&mut s, "Arm") * G * 50.0 * 1e-6 + weld;
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": "Weight", "translate": [200, 0, 0]}]}));

    let simulation = json!({"duration": 0.01, "output_interval": 0.005,
                            "drives": [{"joint": "Hinge", "profile": {"type": "constant", "value": 0}}]});
    for shown in [false, true] {
        if shown {
            run(&mut s, "explode.show", json!({"view": "Apart"}));
        }
        assert_eq!(s.shown_apart(), shown);
        let r = run(&mut s, "motion.simulate", simulation.clone());
        let effort = num(&r["samples"][0]["drives"][0]["effort"]).abs();
        assert!(near(effort, held, 1e-6), "view shown: {shown}, {effort} N·m against {held}");
        let r = run(&mut s, "motion.load_case", json!({"occurrence": "Arm", "simulation": simulation}));
        let moment = triple(&interface(&r, "Weld")["peaks"]["max_moment"]["moment"])[1].abs();
        assert!(near(moment, weld, 1e-6), "view shown: {shown}, {moment} N·m against {weld}");
    }
}

#[test]
fn a_hanging_mass_has_a_cut_equal_to_its_weight() {
    let mut s = Session::default();
    hanging(&mut s);
    let weight = mass_of(&mut s, "Weight") * 9.80665;
    let r = case(&mut s, "Weight", json!({}));
    assert!(r["name"].as_str().is_some_and(|n| named(n, "Weight")), "{r}");
    assert!(near(num(&r["mass_kg"]), weight / 9.80665, 1e-9), "{r}");
    assert_eq!(r["interfaces"].as_array().map(Vec::len), Some(1), "{r}");
    let weld = interface(&r, "Weld");
    assert_eq!(weld["kind"], "rigid_cut");
    assert_eq!(weld["joint_kind"], "rigid");
    // The arm holds the weight up: N along +z of the part, no moment about the joint, at every instant.
    let peaks = &weld["peaks"];
    assert!(near(num(&peaks["max_force"]["score"]), weight, 1e-4), "{weld}");
    assert!(near(num(&peaks["max_force"]["force"][2]), weight, 1e-4), "{weld}");
    assert!(num(&peaks["max_force"]["force"][0]).abs() < 1e-6 * weight && num(&peaks["max_force"]["force"][1]).abs() < 1e-6 * weight, "{weld}");
    assert!(num(&peaks["max_moment"]["score"]) < 1e-6, "{weld}");
    // The envelope is that one value.
    let fz = &weld["envelope"]["fz"];
    assert!(near(num(&fz["min"]), weight, 1e-4) && near(num(&fz["max"]), weight, 1e-4), "{weld}");
    // Where it is: the joint's point on the part, with its axis.
    let origin = triple(&weld["frame"]["origin"]);
    assert!(origin[0].abs() < 1e-6 && origin[1].abs() < 1e-6 && close(origin[2], -100.0, 1e-6), "{origin:?}");
    assert!(close(num(&weld["frame"]["z"][2]).abs(), 1.0, 1e-9), "{weld}");
    assert_eq!(
        weld["other_occurrence"],
        run(&mut s, "assembly.mass_properties", json!({}))["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"].as_str().is_some_and(|n| named(n, "Arm")))
            .unwrap()["occurrence"]
    );
    // Weight and inertial loads: weight m·g down, nothing else.
    let inertial = &r["inertial"];
    assert!(near(num(&inertial["weight_n"]), weight, 1e-9), "{inertial}");
    assert!(num(&inertial["max_acceleration"]) < 1e-3 && num(&inertial["max_angular_velocity"]) < 1e-6, "{inertial}");
    // Everything adds up.
    assert_eq!(r["balance"]["complete"], true, "{r}");
    assert!(num(&r["balance"]["max_force_residual"]) < 1e-4 * weight, "{r}");
    assert!(num(&r["balance"]["max_moment_residual"]) < 1e-6, "{r}");
    // Without samples asked, only the summary.
    assert!(weld.get("samples").is_none() && inertial.get("samples").is_none(), "{r}");
    assert_eq!(r["instants"], 3);
}

#[test]
fn the_arm_carries_the_hinge_and_the_weld() {
    let mut s = Session::default();
    hanging(&mut s);
    let (arm, weight) = (mass_of(&mut s, "Arm") * 9.80665, mass_of(&mut s, "Weight") * 9.80665);
    let r = case(&mut s, "Arm", json!({"include_samples": true}));
    let names: Vec<&str> = r["interfaces"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Hinge", "Weld"], "{r}");
    // The hinge holds both up.
    let hinge = interface(&r, "Hinge");
    assert_eq!(hinge["kind"], "moving_joint");
    assert_eq!(hinge["joint_kind"], "revolute");
    assert!(near(num(&hinge["peaks"]["max_force"]["score"]), arm + weight, 1e-4), "{hinge}");
    assert!(near(num(&hinge["peaks"]["max_force"]["force"][2]), arm + weight, 1e-4), "{hinge}");
    // The weld pulls the arm down by the weight: the opposite of what it holds up.
    let weld = interface(&r, "Weld");
    assert!(near(num(&weld["peaks"]["max_force"]["force"][2]), -weight, 1e-4), "{weld}");
    // Every instant is there.
    assert_eq!(hinge["samples"].as_array().map(Vec::len), Some(3));
    assert_eq!(r["inertial"]["samples"].as_array().map(Vec::len), Some(3));
    // Hinge + weld + the arm's weight add to zero.
    assert_eq!(r["balance"]["complete"], true, "{r}");
    assert!(num(&r["balance"]["max_force_residual"]) < 1e-4 * (arm + weight), "{r}");
    assert!(num(&r["balance"]["max_moment_residual"]) < 1e-6, "{r}");
    // Cutting nothing leaves the weld out, and says what the balance lacks.
    let r = case(&mut s, "Arm", json!({"rigid_joints": []}));
    assert_eq!(r["interfaces"].as_array().map(Vec::len), Some(1));
    assert_eq!(r["balance"]["complete"], false);
    assert!(near(num(&r["balance"]["max_force_residual"]), weight, 1e-3), "{r}");
    // Naming the weld by id is the same as by name.
    let id = run(&mut s, "joint.list", json!({}))["joints"].as_array().unwrap().iter().find(|j| j["name"] == "Weld").unwrap()["id"].clone();
    let by_id = case(&mut s, "Arm", json!({"rigid_joints": [id]}));
    assert_eq!(by_id["interfaces"].as_array().map(Vec::len), Some(2));
    assert_eq!(by_id["balance"]["complete"], true);
}

#[test]
fn an_arm_turning_uniformly_has_a_centripetal_cut() {
    let mut s = Session::default();
    frame(&mut s);
    part(&mut s, "Arm", false, [100.0, 10.0, 10.0], [0.0, -5.0, -5.0]);
    part(&mut s, "Tip", false, [20.0, 10.0, 10.0], [100.0, -5.0, -5.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Spin", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 0, 1]},
               "b": {"occurrence": "Arm", "point": [0, 0, 0], "z": [0, 0, 1]}}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Tip weld", "flip": true,
               "a": {"occurrence": "Arm", "point": [100, 0, 0], "z": [0, 0, 1]},
               "b": {"occurrence": "Tip", "point": [100, 0, 0], "z": [0, 0, 1]}}),
    );
    let tip = mass_of(&mut s, "Tip");
    // One turn a second about z, no gravity: ω = 2π, the tip's centre is 110 mm from the axis.
    let sim = json!({"duration": 0.1, "output_interval": 0.05, "gravity": [0, 0, 0],
        "drives": [{"joint": "Spin", "profile": {"type": "linear", "rate": 360}}]});
    let r = run(&mut s, "motion.load_case", json!({"occurrence": "Tip", "simulation": sim}));
    let expected = tip * TAU * TAU * 0.110;
    let weld = interface(&r, "Tip weld");
    // In the tip's own axes (x along the arm) the force is the same all along: towards the axis.
    let env = &weld["envelope"];
    for (key, want) in [("fx", -expected), ("fy", 0.0), ("fz", 0.0)] {
        for end in ["min", "max"] {
            assert!(near(num(&env[key][end]), want, 1e-3) || (want == 0.0 && num(&env[key][end]).abs() < 1e-3 * expected), "{key} {end}: {weld}");
        }
    }
    // Through the tip's centre, so no moment.
    assert!(num(&weld["peaks"]["max_moment"]["score"]) < 1e-6, "{weld}");
    assert!(near(num(&r["inertial"]["max_angular_velocity"]), TAU, 1e-6), "{r}");
    assert!(near(num(&r["inertial"]["max_acceleration"]), TAU * TAU * 110.0, 1e-3), "{r}");
    assert_eq!(r["balance"]["complete"], true, "{r}");
    assert!(num(&r["balance"]["max_force_residual"]) < 1e-3 * expected, "{r}");
}

#[test]
fn an_applied_load_is_an_interface_and_the_loads_balance() {
    let mut s = Session::default();
    hanging(&mut s);
    let weight = mass_of(&mut s, "Weight") * 9.80665;
    // 1 N down through the group's centre of mass, which is on the hinge's vertical line: still at rest.
    let sim = json!({"duration": 0.02, "output_interval": 0.01, "forces": [{"type": "load", "occurrence": "Weight", "force": [0, 0, -1]}]});
    let r = run(&mut s, "motion.load_case", json!({"occurrence": "Weight", "simulation": sim}));
    let names: Vec<&str> = r["interfaces"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Weld", "load 0"], "{r}");
    let load = interface(&r, "load 0");
    assert_eq!(load["kind"], "applied_load");
    assert!(load.get("joint").is_none());
    assert!(near(num(&load["peaks"]["max_force"]["force"][2]), -1.0, 1e-9), "{load}");
    assert!(near(num(&interface(&r, "Weld")["peaks"]["max_force"]["force"][2]), weight + 1.0, 1e-4), "{r}");
    assert_eq!(r["balance"]["complete"], true, "{r}");
    assert!(num(&r["balance"]["max_force_residual"]) < 1e-4 * weight, "{r}");
}

#[test]
fn a_bolt_group_at_the_weld_shares_the_weight() {
    let mut s = Session::default();
    hanging(&mut s);
    let weight = mass_of(&mut s, "Weight") * 9.80665;
    let ring = [[30, 30, -100], [-30, 30, -100], [-30, -30, -100], [30, -30, -100]];
    let r = case(&mut s, "Weight", json!({"bolts": [{"name": "flange", "interface": "Weld", "positions": ring}]}));
    let group = &r["bolt_groups"][0];
    assert_eq!((group["name"].as_str(), group["interface"].as_str()), (Some("flange"), Some("Weld")));
    assert_eq!(group["bolts"].as_array().map(Vec::len), Some(4));
    let c = triple(&group["centroid"]);
    assert!(c[0].abs() < 1e-6 && c[1].abs() < 1e-6 && close(c[2], -100.0, 1e-6), "{c:?}");
    for bolt in group["bolts"].as_array().unwrap() {
        // The pull is a quarter of the weight on each bolt, and the weight is on the group's centre: no bending, no shear.
        assert!(near(num(&bolt["max_axial"]).abs(), weight / 4.0, 1e-4), "{bolt}");
        assert!(num(&bolt["max_axial"]) - num(&bolt["min_axial"]) < 1e-6 * weight, "{bolt}");
        assert!(num(&bolt["max_shear"]) < 1e-6 * weight, "{bolt}");
        assert!(bolt.get("samples").is_none());
    }
    assert_eq!(group["bending_carried"], true);
    // A bolt group is only on an interface of the result, and needs bolts.
    for bolts in [
        json!([{"interface": "Nope", "positions": [[0, 0, 0]]}]),
        json!([{"interface": "Weld"}]),
        json!([{"interface": "Weld", "positions": []}]),
        json!([{"interface": "Weld", "positions": [[0, 0, -100]], "seat_tolerance": -1}]),
    ] {
        let p = json!({"occurrence": "Weight", "simulation": {"duration": 0.02}, "bolts": bolts});
        assert!(s.execute("motion.load_case", &p).is_err(), "{p}");
    }
    // A bolt off the plane is used all the same, with a warning.
    let r = case(&mut s, "Weight", json!({"bolts": [{"interface": "Weld", "positions": [[10, 0, -90]]}]}));
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("interface plane")), "{r}");
    assert_eq!(r["bolt_groups"][0]["name"], "bolts 0");
}

#[test]
fn a_load_case_is_written_as_json_and_as_csv() {
    let mut s = Session::default();
    hanging(&mut s);
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-load-case-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ring = json!([{"interface": "Weld", "positions": [[30, 30, -100], [-30, -30, -100]]}]);
    // JSON: the result with every instant, though the reply has none.
    let json_path = dir.join("case.json");
    let r = case(&mut s, "Weight", json!({"output_path": json_path.to_string_lossy(), "bolts": ring}));
    assert_eq!(r["output_path"], json!(json_path.to_string_lossy()));
    assert!(r["interfaces"][0].get("samples").is_none());
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    let instants = written["instants"].as_u64().unwrap() as usize;
    assert_eq!(written["interfaces"][0]["samples"].as_array().map(Vec::len), Some(instants));
    assert_eq!(written["inertial"]["samples"].as_array().map(Vec::len), Some(instants));
    assert_eq!(written["bolt_groups"][0]["bolts"][0]["samples"].as_array().map(Vec::len), Some(instants));
    assert_eq!(written["interfaces"][0]["peaks"], r["interfaces"][0]["peaks"]);
    let first = &written["interfaces"][0]["samples"][0];
    assert_eq!(first["time"], 0.0);
    assert!(first["force"].as_array().map(Vec::len) == Some(3) && first["moment"].as_array().map(Vec::len) == Some(3));
    // The file reads back as the result type.
    let back: LoadCaseResult = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(back.interfaces.len(), 1);
    assert_eq!(back.interfaces[0].kind, InterfaceKind::RigidCut);
    // CSV: a header, then a row for each instant of the interface, the weight, the inertial loads and each bolt.
    let csv_path = dir.join("case.csv");
    let r = case(&mut s, "Weight", json!({"output_path": csv_path.to_string_lossy(), "bolts": ring}));
    assert_eq!(r["output_path"], json!(csv_path.to_string_lossy()));
    let text = std::fs::read_to_string(&csv_path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "time_s,source,name,fx_n,fy_n,fz_n,mx_nm,my_nm,mz_nm");
    assert_eq!(lines.len(), 1 + instants * (1 + 2 + 2));
    assert!(lines.iter().all(|l| l.split(',').count() == 9), "{text}");
    let weld: Vec<&&str> = lines.iter().filter(|l| l.contains(",rigid_cut,Weld,")).collect();
    assert_eq!(weld.len(), instants);
    assert!(weld[0].starts_with("0,rigid_cut,Weld,"), "{}", weld[0]);
    let fz: f64 = weld[0].split(',').nth(5).unwrap().parse().unwrap();
    assert!(near(fz, num(&written["interfaces"][0]["peaks"]["max_force"]["force"][2]), 1e-9), "{}", weld[0]);
    assert_eq!(lines.iter().filter(|l| l.contains(",weight,weight,")).count(), instants);
    assert_eq!(lines.iter().filter(|l| l.contains(",inertial,inertial,")).count(), instants);
    assert_eq!(lines.iter().filter(|l| l.contains(",bolt,bolts 0 #1,")).count(), instants);
    // An explicit format wins over the extension.
    let odd = dir.join("odd.csv");
    case(&mut s, "Weight", json!({"output_path": odd.to_string_lossy(), "format": "json"}));
    assert!(serde_json::from_str::<Value>(&std::fs::read_to_string(&odd).unwrap()).is_ok());
    // For an agent the file lands only inside its folders.
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.clone()])), || {
        let outside = dir.join("outside.json");
        let p = json!({"occurrence": "Weight", "simulation": {"duration": 0.01}, "output_path": outside.to_string_lossy()});
        let e = s.execute("motion.load_case", &p).unwrap_err();
        assert!(e.to_string().contains("outside the folders this agent may use"), "{e}");
        assert!(!outside.exists());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_csv_quotes_what_needs_it() {
    let mut result = LoadCaseResult {
        occurrence: 1,
        name: "P".into(),
        group: 0,
        mass_kg: 1.0,
        center_of_mass: [0.0; 3],
        inertia_kg_mm2: [[0.0; 3]; 3],
        gravity: [0.0, 0.0, -G],
        instants: 1,
        interfaces: Vec::new(),
        inertial: crate::schema::motion_load_case::InertialLoads {
            weight_n: 0.0,
            max_acceleration: 0.0,
            time_of_max_acceleration: 0.0,
            max_angular_velocity: 0.0,
            time_of_max_angular_velocity: 0.0,
            max_angular_acceleration: 0.0,
            time_of_max_angular_acceleration: 0.0,
            max_inertial_force: 0.0,
            time_of_max_inertial_force: 0.0,
            samples: Vec::new(),
        },
        bolt_groups: Vec::new(),
        balance: crate::schema::motion_load_case::Balance { complete: true, max_force_residual: 0.0, max_moment_residual: 0.0 },
        steps: 0,
        max_constraint_error: 0.0,
        warnings: Vec::new(),
        param_warnings: Vec::new(),
        output_path: None,
    };
    let samples = vec![sample(0.5, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0])];
    let faces = Vec::new();
    let peaks = math::peaks(&samples).unwrap();
    let envelope = math::envelope(&samples).unwrap();
    let frame = InterfaceFrame { origin: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
    result.interfaces.push(Interface {
        name: "Flange, \"upper\"".into(),
        kind: InterfaceKind::MovingJoint,
        joint: Some(3),
        joint_kind: None,
        other_occurrence: None,
        frame,
        faces,
        peaks,
        envelope,
        samples,
    });
    let text = super::export::csv(&result);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, [super::export::HEADER, "0.5,moving_joint,\"Flange, \"\"upper\"\"\",1,2,3,4,5,6"]);
}

/// A name a spreadsheet would run as a formula is written with a `'` in front; the other names
/// are as they were. Only names come through `field`: the numeric columns are written as numbers.
#[test]
fn the_csv_defuses_names_that_a_spreadsheet_would_read_as_formulas() {
    let field = super::export::field;
    assert_eq!(field("=SUM(A1:A2)"), "'=SUM(A1:A2)");
    assert_eq!(field("+1"), "'+1");
    assert_eq!(field("-2+3"), "'-2+3");
    assert_eq!(field("@cmd"), "'@cmd");
    assert_eq!(field("\tx"), "'\tx");
    // A carriage return also needs the quotes.
    assert_eq!(field("\rx"), "\"'\rx\"");
    // Defused and quoted: the prefix goes first, then the quotes.
    assert_eq!(field("=a,\"b\""), "\"'=a,\"\"b\"\"\"");
    // Nothing else changes: not at the start, not a name.
    assert_eq!(field("Flange"), "Flange");
    assert_eq!(field("a=b"), "a=b");
    assert_eq!(field("Flange #1"), "Flange #1");
}

/// A key is a joint's id first and only then a name: id 3 is not hidden by a joint named "3",
/// a name borne by two joints names neither, and a name borne once names its joint.
#[test]
fn a_joint_key_is_an_id_first_then_an_unambiguous_name() {
    let joints = [(Some(3_u64), "Hinge"), (Some(4), "3"), (Some(5), "Hinge"), (None, "Cap")];
    let pick = |key: &str| super::by_id_or_name(&joints, key, |j| j.0.map(|id| id.to_string()), |j| j.1);
    // Id 3 is the first joint, though the second one is named "3".
    assert_eq!(pick("3"), Ok(Some(0)));
    assert_eq!(pick("5"), Ok(Some(2)));
    // "Hinge" is two joints: refused with the count, whichever comes first.
    assert_eq!(pick("Hinge"), Err(2));
    // One name, no id: found; an unknown key finds nothing.
    assert_eq!(pick("Cap"), Ok(Some(3)));
    assert_eq!(pick("9"), Ok(None));
}

#[test]
fn bad_calls_are_refused() {
    let mut s = Session::default();
    hanging(&mut s);
    let sim = json!({"duration": 0.02});
    for p in [
        json!({"occurrence": "Nope", "simulation": sim}),
        // The ground does not move.
        json!({"occurrence": "Frame", "simulation": sim}),
        json!({"occurrence": 0, "simulation": sim}),
        json!({"simulation": sim}),
        json!({"occurrence": "Arm"}),
        json!({"occurrence": "Arm", "simulation": {"duration": 0}}),
        json!({"occurrence": "Arm", "simulation": {"duration": 1, "output_path": "x.json"}}),
        json!({"occurrence": "Arm", "simulation": {"duration": 1, "summary_only": true}}),
        json!({"occurrence": "Arm", "simulation": {"duration": 1, "include_reactions": true}}),
        json!({"occurrence": "Arm", "simulation": {"duration": 1, "forces": [{"type": "load", "occurrence": "Nope"}]}}),
        // Rigid joints: unknown, or not rigid.
        json!({"occurrence": "Arm", "simulation": sim, "rigid_joints": ["Nope"]}),
        json!({"occurrence": "Arm", "simulation": sim, "rigid_joints": ["Hinge"]}),
        json!({"occurrence": "Arm", "simulation": sim, "output_path": ""}),
        json!({"occurrence": "Arm", "simulation": sim, "format": "csv"}),
        json!({"occurrence": "Arm", "simulation": sim, "format": "xml", "output_path": "a.xml"}),
        json!({"occurrence": "Arm", "simulation": sim, "include_samples": 3}),
        json!({"occurrence": "Arm", "simulation": sim, "unknown": 1}),
        json!([]),
    ] {
        assert!(s.execute("motion.load_case", &p).is_err(), "{p} should be refused");
    }
    // Nothing of the design moved or changed.
    let before = (s.doc.clone(), s.model.state(), s.pending_moves.clone(), s.undo.len());
    let _ = case(&mut s, "Arm", json!({}));
    assert!(std::sync::Arc::ptr_eq(&before.0, &s.doc), "the load case replaced the document");
    assert!(std::sync::Arc::ptr_eq(&before.1, &s.model.state()), "the load case replaced the model");
    assert_eq!(s.pending_moves, before.2);
    assert_eq!(s.undo.len(), before.3);
}

#[test]
fn a_driven_swinging_group_still_adds_up() {
    // A harmonic drive gives the group an angular velocity and acceleration at once; its loads must
    // still add up to its motion (no warning) and the tip's balance must close.
    let mut s = Session::default();
    frame(&mut s);
    part(&mut s, "Arm", false, [100.0, 10.0, 10.0], [0.0, -5.0, -5.0]);
    part(&mut s, "Tip", false, [20.0, 10.0, 10.0], [100.0, -5.0, -5.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Spin", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 0, 1]},
               "b": {"occurrence": "Arm", "point": [0, 0, 0], "z": [0, 0, 1]}}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Tip weld", "flip": true,
               "a": {"occurrence": "Arm", "point": [100, 0, 0], "z": [0, 0, 1]},
               "b": {"occurrence": "Tip", "point": [100, 0, 0], "z": [0, 0, 1]}}),
    );
    let sim = json!({"duration": 0.2, "output_interval": 0.05, "gravity": [0, 0, 0],
        "drives": [{"joint": "Spin", "profile": {"type": "harmonic", "amplitude": 90, "frequency": 1}}]});
    let r = run(&mut s, "motion.load_case", json!({"occurrence": "Tip", "simulation": sim}));
    assert!(num(&r["inertial"]["max_angular_acceleration"]) > 1.0, "{r}");
    assert_eq!(r["balance"]["complete"], true, "{r}");
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    assert!(!warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("do not add up"))), "{warnings:?}");
}

#[test]
fn a_joint_named_twice_is_cut_once() {
    let mut s = Session::default();
    hanging(&mut s);
    let r = case(&mut s, "Weight", json!({"rigid_joints": ["Weld", "Weld"]}));
    assert_eq!(r["interfaces"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["balance"]["complete"], true, "{r}");
}

/// The group's frame is the arm's, turned a quarter about x at the start: the solver's inertia is
/// in those axes, so the check of the group's loads must turn it with the body.
#[test]
fn a_group_placed_turned_still_adds_up() {
    let mut s = Session::default();
    frame(&mut s);
    // 100 × 20 × 10 in its own axes; turned a quarter about x it is 100 × 10 × 20 in the world.
    part(&mut s, "Arm", false, [100.0, 20.0, 10.0], [0.0, -10.0, -5.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": "Arm", "axis": [1, 0, 0], "angle": "90 deg"}));
    part(&mut s, "Tip", false, [20.0, 10.0, 10.0], [100.0, -5.0, -5.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Spin", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 0, 1]},
               "b": {"occurrence": "Arm", "point": [0, 0, 0], "z": [0, 0, 1]}}),
    );
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Tip weld", "flip": true,
               "a": {"occurrence": "Arm", "point": [100, 0, 0], "z": [0, 0, 1]},
               "b": {"occurrence": "Tip", "point": [100, 0, 0], "z": [0, 0, 1]}}),
    );
    let sim = json!({"duration": 0.2, "output_interval": 0.05, "gravity": [0, 0, 0],
        "drives": [{"joint": "Spin", "profile": {"type": "harmonic", "amplitude": 90, "frequency": 1}}]});
    let r = run(&mut s, "motion.load_case", json!({"occurrence": "Tip", "simulation": sim}));
    assert!(num(&r["inertial"]["max_angular_acceleration"]) > 1.0, "{r}");
    assert_eq!(r["balance"]["complete"], true, "{r}");
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    assert!(!warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("do not add up"))), "{warnings:?}");
}

/// A named rigid joint must touch the part; the weight touches both welds, so both are cut.
#[test]
fn a_rigid_joint_that_does_not_touch_the_part_is_refused() {
    let mut s = Session::default();
    hanging(&mut s);
    part(&mut s, "Cap", false, [10.0, 10.0, 5.0], [-5.0, -5.0, -125.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Cap weld", "flip": true,
               "a": {"occurrence": "Weight", "point": [0, 0, -120], "z": [0, 0, 1]},
               "b": {"occurrence": "Cap", "point": [0, 0, -120], "z": [0, 0, 1]}}),
    );
    let p = json!({"occurrence": "Arm", "simulation": {"duration": 0.02}, "rigid_joints": ["Cap weld"]});
    let e = s.execute("motion.load_case", &p).unwrap_err();
    assert!(e.to_string().contains("does not touch"), "{e}");
    let r = case(&mut s, "Weight", json!({"rigid_joints": ["Weld", "Cap weld"]}));
    assert_eq!(r["interfaces"].as_array().map(Vec::len), Some(2), "{r}");
}

/// A pin nested in the weight with no joint is tied to it by nesting only: that interface is not
/// reported, so the balance is not complete.
#[test]
fn a_part_held_by_nesting_is_not_complete() {
    let mut s = Session::default();
    hanging(&mut s);
    run(&mut s, "component.create", json!({"name": "Pin", "parent": "Weight", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [-2, -2, -124]}));
    let r = case(&mut s, "Weight", json!({}));
    assert_eq!(r["balance"]["complete"], false, "{r}");
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("nesting"))), "{r}");
}

/// A hinge held at the stop of its limits (#9719) carries what the stop holds, which the
/// interfaces leave out: the run says so, and the balance is not complete (#24243).
#[test]
fn a_joint_at_the_stop_of_its_limits_leaves_the_balance_incomplete() {
    let mut s = Session::default();
    hanging(&mut s);
    assert_eq!(case(&mut s, "Arm", json!({}))["balance"]["complete"], true);
    let listed = run(&mut s, "joint.list", json!({"quiet": true}));
    let hinge = listed["joints"].as_array().unwrap().iter().find(|j| j["name"] == "Hinge").unwrap().clone();
    let value = num(&hinge["values"][0]["value"]);
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": value, "max": value}));
    let r = case(&mut s, "Arm", json!({}));
    assert_eq!(r["balance"]["complete"], false, "{r}");
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("stops of their limits"))), "{r}");
}
