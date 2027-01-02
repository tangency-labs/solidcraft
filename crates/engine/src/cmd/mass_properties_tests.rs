//! `assembly.mass_properties` against closed-form values: a box, a cylinder, two boxes apart
//! (parallel axis), a turned occurrence, a rigid group, and inputs that must not panic.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;

use super::MassBody;
use crate::Session;
use cad_values::Vec3;
use solidcraft_geom::inertia::Tensor3 as Tensor;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn near(actual: f64, expected: f64, rel: f64) {
    assert!((actual - expected).abs() <= rel * expected.abs().max(1e-9), "{actual} != {expected} (rel {rel})");
}

fn tensor(v: &Value) -> Tensor {
    let mut t = [[0.0; 3]; 3];
    for (i, row) in t.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = num(&v[i][j]);
        }
    }
    t
}

fn diag(t: &Tensor, expected: [f64; 3], rel: f64) {
    let scale = expected.iter().fold(0.0f64, |a, b| a.max(b.abs()));
    for i in 0..3 {
        near(t[i][i], expected[i], rel);
        for j in 0..3 {
            if i != j {
                assert!(t[i][j].abs() <= rel * scale, "off-diagonal [{i}][{j}] = {} in {t:?}", t[i][j]);
            }
        }
    }
}

/// A new component (not grounded) holding a box; its occurrence id and the body's name.
fn part(s: &mut Session, name: &str, size: [f64; 3], material: &str) -> (u64, u64, String) {
    run(s, "component.activate", json!({"component": "root"}));
    let c = run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2]}));
    let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    run(s, "material.assign", json!({"bodies": [body], "material": material}));
    (c["component"].as_u64().unwrap_or(0), c["occurrence"].as_u64().unwrap_or(0), body)
}

fn occurrence(r: &Value, id: u64) -> &Value {
    r["occurrences"].as_array().and_then(|a| a.iter().find(|o| o["occurrence"] == id)).unwrap_or_else(|| panic!("no occurrence {id} in {r}"))
}

/// Box `a × b × c` of mass `m` about its centre: `m/12 (b² + c²)` and so on.
fn box_inertia(m: f64, [a, b, c]: [f64; 3]) -> [f64; 3] {
    [m / 12.0 * (b * b + c * c), m / 12.0 * (a * a + c * c), m / 12.0 * (a * a + b * b)]
}

#[test]
fn a_box_has_its_closed_form_mass_centre_and_inertia() {
    let mut s = Session::default();
    let (_, occ, body) = part(&mut s, "Block", [10.0, 20.0, 30.0], "Steel");
    let rho = s.doc.density(&body);
    let m = 6000.0 * rho * 1e-6;
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let o = occurrence(&r, occ);
    assert_eq!(o["bodies"][0]["material"], "Steel");
    assert_eq!(o["bodies"][0]["closed"], true);
    near(num(&o["bodies"][0]["volume_mm3"]), 6000.0, 1e-9);
    let mass = &o["mass"];
    near(num(&mass["mass_kg"]), m, 1e-9);
    for (k, c) in [5.0, 10.0, 15.0].iter().enumerate() {
        near(num(&mass["center_of_mass_mm"][k]), *c, 1e-9);
        near(num(&mass["center_of_mass_local_mm"][k]), *c, 1e-9);
    }
    diag(&tensor(&mass["inertia_world_kg_mm2"]), box_inertia(m, [10.0, 20.0, 30.0]), 1e-9);
    diag(&tensor(&mass["inertia_local_kg_mm2"]), box_inertia(m, [10.0, 20.0, 30.0]), 1e-9);
    // The design itself is a fixed group of its own, without mass.
    assert_eq!(r["groups"][0]["occurrences"], json!([0]));
    assert_eq!(r["groups"][0]["fixed"], true);
    assert!(r["groups"][0]["mass"].is_null());
    let g = &r["groups"][o["group"].as_u64().unwrap_or(0) as usize];
    assert_eq!(g["occurrences"], json!([occ]));
    assert_eq!(g["fixed"], false);
    near(num(&g["mass"]["mass_kg"]), m, 1e-9);
}

#[test]
fn a_cylinder_in_a_component_has_its_closed_form_mass_centre_and_inertia() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Shaft", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40}));
    let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    let rho = s.doc.density(&body);
    let (r_, h) = (10.0f64, 40.0f64);
    let m = PI * r_ * r_ * h * rho * 1e-6;
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let o = &r["occurrences"][1];
    assert_eq!(o["bodies"][0]["material"], s.doc.body_material(&body));
    let mass = &o["mass"];
    near(num(&mass["mass_kg"]), m, 1e-9);
    near(num(&mass["center_of_mass_mm"][2]), 20.0, 1e-9);
    assert!(num(&mass["center_of_mass_mm"][0]).abs() < 1e-9);
    let side = m * (3.0 * r_ * r_ + h * h) / 12.0;
    diag(&tensor(&mass["inertia_world_kg_mm2"]), [side, side, m * r_ * r_ / 2.0], 1e-6);
}

/// The 60 × 40 × 25 box turned by R (columns (0.6, 0.8, 0), (−0.224, 0.168, 0.96) and
/// (0.768, −0.576, 0.28): orthonormal, determinant +1) has R diag(Ixx, Iyy, Izz) Rᵀ about its
/// centre, the negated products of inertia off the diagonal. At 1.29 g/cm³ (m = 0.0774 kg) its
/// moments are 14.35125, 27.25125 and 33.54 kg·mm², and worked by hand
/// xx = 14.35125·0.36 + 27.25125·0.050176 + 33.54·0.589824 = 26.31650568, and so on. The B-rep box
/// moved there by `solid.move` (its tensor integrated on the exact faces) and a mesh body of the
/// same box turned the same way (its tensor summed over its triangles) both give every entry,
/// so the two sources keep one sign convention (#27197).
#[test]
fn a_turned_box_has_every_entry_of_its_tensor_from_either_source() {
    // At m = 0.0774 kg, row by row.
    let hand = [[26.31650568, -8.97394176, 1.3523328], [-8.97394176, 21.08170632, -1.0142496], [1.3523328, -1.0142496, 27.744288]];
    let rows = [[0.6, -0.224, 0.768], [0.8, 0.168, -0.576], [0.0, 0.96, 0.28]];
    let at = |k: f64| hand.map(|row| row.map(|x| x * k / 0.0774));

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 25, "center": [0, 0, 0], "operation": "new", "body_name": "A"}));
    // R, then a move to (100000, -200000, 50000), as #27196's script places it.
    let matrix = json!([[0.6, -0.224, 0.768, 100000.0], [0.8, 0.168, -0.576, -200000.0], [0.0, 0.96, 0.28, 50000.0]]);
    run(&mut s, "solid.move", json!({"bodies": ["A"], "matrix": matrix}));
    let m = 60000.0 * s.doc.density("A") * 1e-6;
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let mass = &r["groups"][0]["mass"];
    near(num(&mass["mass_kg"]), m, 1e-9);
    tensors_near(&tensor(&mass["inertia_world_kg_mm2"]), &at(m), 1e-9);

    // The same box as triangles, turned by R about its centre at (100, -50, 30).
    let (a, b, c) = (30.0f64, 20.0f64, 12.5f64);
    let centre = Vec3::new(100.0, -50.0, 30.0);
    let p = |x: f64, y: f64, z: f64| {
        let v = [x * a, y * b, z * c];
        centre
            + Vec3::new(
                rows[0].iter().zip(v).map(|(r, v)| r * v).sum(),
                rows[1].iter().zip(v).map(|(r, v)| r * v).sum(),
                rows[2].iter().zip(v).map(|(r, v)| r * v).sum(),
            )
    };
    let positions = [
        p(-1.0, -1.0, -1.0),
        p(1.0, -1.0, -1.0),
        p(1.0, 1.0, -1.0),
        p(-1.0, 1.0, -1.0),
        p(-1.0, -1.0, 1.0),
        p(1.0, -1.0, 1.0),
        p(1.0, 1.0, 1.0),
        p(-1.0, 1.0, 1.0),
    ];
    let triangles: [[u32; 3]; 12] =
        [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    let mesh = solidcraft_kernel::mesh_body(&positions, &triangles).expect("a closed box mesh");
    let unit = solidcraft_io::inertia_properties(&mesh).expect("measured").expect("a closed mesh has a tensor");
    near(unit.volume, 60000.0, 1e-9);
    // At unit density the tensor is in mm⁵: the hand values per kilogram times the volume.
    tensors_near(&unit.inertia, &at(unit.volume), 1e-9);
}

/// A ball, a cylinder, a cone and a torus at the origin have their closed-form moments about the
/// centre of mass to 1e-6, as their volume is: the inertia is integrated on the exact surfaces
/// with the volume, not summed over a mesh inside them. From the mesh they came out 0.01% to
/// 0.05% low (#27197): the ball's Ixx 0.2160542 kg·mm² where it has 0.2161416, the torus's Izz
/// 46.325268 where it has 46.347789. The cylinder again with its base at (100000, -200000,
/// 50000) keeps the same moments: from the mesh they were -4021, -1183 and -4732 (#27196).
#[test]
fn round_bodies_have_moments_of_inertia_as_exact_as_their_volume() {
    // (what, command, its parameters, volume, centre of mass, [Ixx, Iyy, Izz] per unit mass)
    let (r, h) = (10.0f64, 30.0f64);
    let (rc, hc) = (15.0f64, 20.0f64);
    let (big, small) = (30.0f64, 8.0f64);
    let cases: [(&str, &str, Value, f64, [f64; 3], [f64; 3]); 5] = [
        ("ball", "solid.sphere", json!({"radius": r}), 4.0 / 3.0 * PI * r.det_powi(3), [0.0; 3], [0.4 * r * r; 3]),
        (
            "cylinder",
            "solid.cylinder",
            json!({"radius": r, "height": h, "base": [0, 0, 0], "axis": [0, 0, 1]}),
            PI * r * r * h,
            [0.0, 0.0, h / 2.0],
            [(3.0 * r * r + h * h) / 12.0, (3.0 * r * r + h * h) / 12.0, r * r / 2.0],
        ),
        (
            "cylinder far away",
            "solid.cylinder",
            json!({"radius": r, "height": h, "base": [100000, -200000, 50000], "axis": [0, 0, 1]}),
            PI * r * r * h,
            [100000.0, -200000.0, 50000.0 + h / 2.0],
            [(3.0 * r * r + h * h) / 12.0, (3.0 * r * r + h * h) / 12.0, r * r / 2.0],
        ),
        (
            "cone",
            "solid.cone",
            json!({"radius": rc, "top_radius": 0, "height": hc}),
            PI * rc * rc * hc / 3.0,
            [0.0, 0.0, hc / 4.0],
            [3.0 * rc * rc / 20.0 + 3.0 * hc * hc / 80.0, 3.0 * rc * rc / 20.0 + 3.0 * hc * hc / 80.0, 0.3 * rc * rc],
        ),
        (
            "torus",
            "solid.torus",
            json!({"major": big, "minor": small}),
            2.0 * PI * PI * big * small * small,
            [0.0; 3],
            [big * big / 2.0 + 5.0 * small * small / 8.0, big * big / 2.0 + 5.0 * small * small / 8.0, big * big + 0.75 * small * small],
        ),
    ];
    for (what, cmd, params, volume, centre, per_mass) in cases {
        let mut s = Session::default();
        run(&mut s, cmd, params);
        let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
        let m = volume * s.doc.density(&body) * 1e-6;
        let r = run(&mut s, "assembly.mass_properties", json!({}));
        let mass = &r["groups"][0]["mass"];
        near(num(&mass["mass_kg"]), m, 1e-9);
        for (k, c) in centre.iter().enumerate() {
            assert!((num(&mass["center_of_mass_mm"][k]) - c).abs() < 1e-6, "{what}: centre {k} in {mass}");
        }
        diag(&tensor(&mass["inertia_world_kg_mm2"]), per_mass.map(|i| m * i), 1e-6);
    }
}

#[test]
fn two_boxes_apart_combine_by_the_parallel_axis_theorem() {
    let mut s = Session::default();
    let (_, occ, body) = part(&mut s, "Pair", [10.0, 10.0, 10.0], "Aluminum");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    let second = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    assert_ne!(second, body);
    let (r1, r2) = (s.doc.density(&body), s.doc.density(&second));
    let (m1, m2) = (1000.0 * r1 * 1e-6, 1000.0 * r2 * 1e-6);
    let m = m1 + m2;
    // Centres at x = 5 and x = 35.
    let cx = (5.0 * m1 + 35.0 * m2) / m;
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let mass = &occurrence(&r, occ)["mass"];
    near(num(&mass["mass_kg"]), m, 1e-9);
    near(num(&mass["center_of_mass_mm"][0]), cx, 1e-9);
    let own = |mi: f64| mi / 12.0 * 200.0;
    let shift = m1 * (cx - 5.0).det_powi(2) + m2 * (35.0 - cx).det_powi(2);
    diag(&tensor(&mass["inertia_world_kg_mm2"]), [own(m1) + own(m2), own(m1) + own(m2) + shift, own(m1) + own(m2) + shift], 1e-9);
}

#[test]
fn a_turned_occurrence_turns_its_world_tensor_but_not_its_own() {
    let mut s = Session::default();
    let (_, occ, body) = part(&mut s, "Block", [10.0, 20.0, 30.0], "Steel");
    let m = 6000.0 * s.doc.density(&body) * 1e-6;
    // A quarter turn about z, kept pending (pending moves count, as Properties shows them).
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "translate": [100, 0, 0], "capture": false}));
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let o = occurrence(&r, occ);
    let frame = &o["frame"];
    near(num(&frame["x"][1]), 1.0, 1e-9);
    near(num(&frame["y"][0]), -1.0, 1e-9);
    let mass = &o["mass"];
    let local = box_inertia(m, [10.0, 20.0, 30.0]);
    diag(&tensor(&mass["inertia_world_kg_mm2"]), [local[1], local[0], local[2]], 1e-9);
    diag(&tensor(&mass["inertia_local_kg_mm2"]), local, 1e-9);
    for (k, c) in [5.0, 10.0, 15.0].iter().enumerate() {
        near(num(&mass["center_of_mass_local_mm"][k]), *c, 1e-9);
    }
    // World centre: (5, 10, 15) turned about z then moved.
    let world: Vec<f64> = (0..3).map(|k| num(&mass["center_of_mass_mm"][k])).collect();
    let expected = [num(&frame["origin"][0]) - 10.0, num(&frame["origin"][1]) + 5.0, num(&frame["origin"][2]) + 15.0];
    for (a, e) in world.iter().zip(expected) {
        near(*a, e, 1e-9);
    }
}

#[test]
fn a_rigid_group_is_one_body_and_other_joints_keep_bodies_apart() {
    let mut s = Session::default();
    let (_, a, body_a) = part(&mut s, "Base", [10.0, 10.0, 10.0], "Steel");
    let (_, b, body_b) = part(&mut s, "Cap", [10.0, 10.0, 10.0], "Steel");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 40]}));
    let (_, c, _) = part(&mut s, "Loose", [10.0, 10.0, 10.0], "Steel");
    run(&mut s, "occurrence.move", json!({"occurrence": c, "translate": [100, 0, 0]}));
    run(&mut s, "joint.rigid_group", json!({"occurrences": [a, b]}));
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let (ga, gb, gc) = (occurrence(&r, a)["group"].clone(), occurrence(&r, b)["group"].clone(), occurrence(&r, c)["group"].clone());
    assert_eq!(ga, gb);
    assert_ne!(ga, gc);
    let g = &r["groups"][ga.as_u64().unwrap_or(0) as usize];
    let mut held: Vec<u64> = vec![a, b];
    held.sort_unstable();
    assert_eq!(g["occurrences"], json!(held));
    assert_eq!(g["frame_occurrence"], json!(held[0]));
    let m1 = 1000.0 * s.doc.density(&body_a) * 1e-6;
    let m2 = 1000.0 * s.doc.density(&body_b) * 1e-6;
    let m = m1 + m2;
    let mass = &g["mass"];
    near(num(&mass["mass_kg"]), m, 1e-9);
    // Centres at z = 5 and z = 45: the common one halfway, each 20 mm off it.
    near(num(&mass["center_of_mass_mm"][2]), 25.0, 1e-9);
    let own = m1 / 12.0 * 200.0 + m2 / 12.0 * 200.0;
    let shift = m1 * 400.0 + m2 * 400.0;
    diag(&tensor(&mass["inertia_world_kg_mm2"]), [own + shift, own + shift, own], 1e-9);
}

#[test]
fn a_nested_occurrence_no_joint_places_moves_with_its_parent() {
    let mut s = Session::default();
    let outer = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let (o, i) = (outer["occurrence"].as_u64().unwrap_or(0), inner["occurrence"].as_u64().unwrap_or(0));
    assert_eq!(occurrence(&r, o)["group"], occurrence(&r, i)["group"]);
    assert!(occurrence(&r, o)["mass"].is_null(), "the outer component has no bodies of its own");
    assert_eq!(occurrence(&r, i)["path"], json!([o, i]));
}

#[test]
fn hostile_and_degenerate_inputs_never_panic() {
    // An empty design: the design itself, without mass.
    let mut s = Session::default();
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(1));
    assert!(r["occurrences"][0]["mass"].is_null());
    // A pending placement that is not finite is refused, not propagated.
    let (_, occ, _) = part(&mut s, "Block", [10.0, 10.0, 10.0], "Steel");
    let mut bad = solidcraft_doc::IDENTITY;
    bad[3][0] = f64::NAN;
    s.pending_moves.insert(occ, bad);
    assert!(s.execute("assembly.mass_properties", &json!({})).is_err());
    let mut huge = solidcraft_doc::IDENTITY;
    huge[0][0] = 1e200;
    huge[1][1] = 1e200;
    huge[2][2] = 1e200;
    s.pending_moves.insert(occ, huge);
    assert!(s.execute("assembly.mass_properties", &json!({})).is_err());
    // A flattening placement: no volume, so no mass, and no panic.
    let mut flat = solidcraft_doc::IDENTITY;
    flat[2][2] = 0.0;
    s.pending_moves.insert(occ, flat);
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    assert!(occurrence(&r, occ)["mass"].is_null(), "{r}");
    // A rigid joint to an occurrence that is gone is ignored.
    s.pending_moves.clear();
    let mut doc = (*s.doc).clone();
    if let Some(j) = doc.assembly.joints.first_mut() {
        j.b.occurrence = 999_999;
    }
    s.doc = std::sync::Arc::new(doc);
    run(&mut s, "assembly.mass_properties", json!({}));

    // The combination itself.
    assert_eq!(MassBody::combine(&[]), None);
    let neg = MassBody { mass: -1.0, ..MassBody::default() };
    assert_eq!(MassBody::combine(&[neg]), None);
    let nan = MassBody { mass: 1.0, center: Vec3::new(f64::NAN, 0.0, 0.0), ..MassBody::default() };
    assert_eq!(MassBody::combine(&[nan]), None);
    let inf = MassBody { mass: f64::INFINITY, ..MassBody::default() };
    assert_eq!(MassBody::combine(&[inf]), None);
    // A part whose tensor is unknown leaves the total's unknown, not wrong.
    let known = MassBody { mass: 1.0, center: Vec3::ZERO, inertia: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]) };
    let unknown = MassBody { mass: 1.0, center: Vec3::new(2.0, 0.0, 0.0), inertia: None };
    let both = MassBody::combine(&[known, unknown]).unwrap_or_else(|| panic!("positive mass"));
    assert_eq!(both.inertia, None);
    near(both.center.x, 1.0, 1e-12);
}

#[test]
fn combining_two_point_like_bodies_adds_the_parallel_axis_terms() {
    let unit: Tensor = [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 3.0]];
    let a = MassBody { mass: 1.0, center: Vec3::new(0.0, 0.0, 0.0), inertia: Some(unit) };
    let b = MassBody { mass: 3.0, center: Vec3::new(4.0, 4.0, 0.0), inertia: Some(unit) };
    let t = MassBody::combine(&[a, b]).and_then(|t| t.inertia).unwrap_or_else(|| panic!("combines"));
    // Centre (3, 3, 0); a is (−3, −3) from it, b (1, 1): Σ m d² terms and −Σ m dx dy.
    let (sxx, sxy) = (1.0 * 9.0 + 3.0 * 1.0, 1.0 * 9.0 + 3.0 * 1.0);
    near(t[0][0], 2.0 + sxx, 1e-12);
    near(t[1][1], 4.0 + sxx, 1e-12);
    near(t[2][2], 6.0 + 2.0 * sxx, 1e-12);
    near(t[0][1], -sxy, 1e-12);
    near(t[1][0], -sxy, 1e-12);
}

#[test]
fn repeated_occurrences_report_world_body_names_matching_measure() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Bolt"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let (comp, occ1) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bolt (2)"}));
    run(&mut s, "material.assign", json!({"bodies": ["Bolt (2)"], "material": "Aluminum"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let occ2 = run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [0, 40, 0]}))["occurrence"].as_u64().unwrap();

    let mass = run(&mut s, "assembly.mass_properties", json!({}));
    let o1 = occurrence(&mass, occ1);
    let o2 = occurrence(&mass, occ2);
    assert_eq!(o1["bodies"][0]["name"], "Bolt (2)");
    assert_eq!(o2["bodies"][0]["name"], "Bolt (2) (Part:2)");
    assert_eq!(o1["bodies"][0]["material"], "Aluminum");
    assert_eq!(o2["bodies"][0]["material"], "Aluminum");
    near(num(&o1["bodies"][0]["volume_mm3"]), 1000.0, 1e-9);
    near(num(&o2["bodies"][0]["volume_mm3"]), 1000.0, 1e-9);

    let measured = run(&mut s, "inspect.measure", json!({"names_only": true}));
    let names: Vec<&str> = measured["bodies"].as_array().unwrap().iter().filter_map(|b| b["name"].as_str()).collect();
    assert!(names.contains(&"Bolt (2)"), "{names:?}");
    assert!(names.contains(&"Bolt (2) (Part:2)"), "{names:?}");
}

/// A body its feature failed to build is measured as not built, with the feature's error, under
/// its own name and under its name in the component's second placement (#30248).
#[test]
fn measuring_a_body_its_feature_failed_to_build_names_the_failure_in_every_placement() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let comp = part["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": "w", "width": 10, "height": 10, "name": "Box", "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [0, 40, 0]}));
    let measured = run(&mut s, "inspect.measure", json!({"names_only": true}));
    let names: Vec<&str> = measured["bodies"].as_array().unwrap().iter().filter_map(|b| b["name"].as_str()).collect();
    assert!(names.contains(&"Box") && names.contains(&"Box (Part:2)"), "{names:?}");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "0 mm"}));
    let feature = s.doc.features.iter().find(|f| f.name == "Box").map(|f| f.id).unwrap();
    assert!(s.model.result(feature).is_some_and(|r| r.error.is_some()), "the box of no length fails");
    for name in ["Box", "Box (Part:2)"] {
        let e = s.execute("inspect.measure", &json!({"bodies": [name]})).unwrap_err().to_string();
        assert!(e.contains(&format!("body `{name}` is not built: feature `Box` failed")), "{name}: {e}");
    }
    let e = s.execute("inspect.measure", &json!({"bodies": ["Box (Part:3)"]})).unwrap_err().to_string();
    assert!(e.contains("unknown body name"), "{e}");
}

/// So is a body a feature keeps the name of apart from those it makes: one a join left apart, and the
/// material a cut kept; and the second body of a cut.
#[test]
fn measuring_a_body_a_failed_join_or_cut_left_names_the_failure() {
    let block = json!({"length": 8, "width": 10, "height": 10, "corner": [20, 10, 0], "operation": "join", "targets": ["Bar"], "name": "Second"});
    let slot = json!({"length": 1, "width": 30, "height": 30, "corner": [6, -10, -10], "operation": "cut", "targets": ["Bar"], "name": "Second"});
    let mut kept = slot.clone();
    kept["keep_removed"] = json!(true);
    for (what, second, body) in [("join", block, "Bar (1)"), ("cut", slot, "Bar (1)"), ("kept material", kept, "Body1")] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "name": "Bar", "body_name": "Bar"}));
        run(&mut s, "solid.box", second);
        run(&mut s, "body.rename", json!({"body": body, "name": "Lug"}));
        run(&mut s, "inspect.measure", json!({"bodies": ["Lug"]}));
        run(&mut s, "timeline.suppress", json!({"feature": "Bar", "suppressed": true}));
        let e = s.execute("inspect.measure", &json!({"bodies": ["Lug"]})).unwrap_err().to_string();
        assert!(e.contains("body `Lug` is not built: feature `Second` failed"), "{what}: {e}");
    }
}

/// A body named twice in `bodies` is measured once, as `inspect.center_of_mass` and
/// `inspect.clearance` take it; it is not refused as an unknown name. A name no body has is
/// refused and named.
#[test]
fn measuring_a_body_named_twice_measures_it_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new", "body_name": "B"}));
    let once = run(&mut s, "inspect.measure", json!({"bodies": ["A"]}));
    let twice = run(&mut s, "inspect.measure", json!({"bodies": ["A", "A"]}));
    assert_eq!(twice, once);
    assert_eq!(twice["bodies"].as_array().map(Vec::len), Some(1), "{twice}");
    assert_eq!(num(&twice["total"]["volume_mm3"]), 6000.0, "{twice}");
    let mixed = run(&mut s, "inspect.measure", json!({"bodies": ["B", "A", "B"], "count_only": true}));
    assert_eq!(mixed["body_count"], 2, "{mixed}");
    let e = s.execute("inspect.measure", &json!({"bodies": ["A", "A", "Nope"]})).unwrap_err().to_string();
    assert!(e.contains("unknown body name `Nope`"), "{e}");
    // Picked as items, a body that is not there is named too, not called an item that can't be measured.
    let e =
        s.execute("inspect.measure", &json!({"items": [{"type": "body", "name": "A"}, {"type": "body", "name": "Nope"}]})).unwrap_err().to_string();
    assert!(e.contains("no body named 'Nope'"), "{e}");
}

#[test]
fn mass_frames_follow_the_joint_multiplication_order_with_pending_moves_and_poses() {
    let mut s = Session::default();
    let doc = s.doc_mut();
    let top = doc.add_component(None, 0).unwrap();
    let middle = doc.add_component(None, top).unwrap();
    doc.add_component(None, middle).unwrap();
    let [outer, parent, inner] = std::array::from_fn(|i| doc.occurrences[i].id);
    doc.occurrences[0].transform[3][0] = 0.1;
    doc.occurrences[2].transform[3][0] = 0.3;
    let mut moved = solidcraft_doc::IDENTITY;
    moved[3][0] = 0.2;
    s.pending_moves.insert(parent, moved);
    let origin = |s: &Session| {
        let result = s.mass_properties().unwrap();
        let row = result.occurrences.iter().find(|row| row.occurrence == inner).unwrap();
        assert_eq!(row.path, [outer, parent, inner]);
        row.frame.origin[0]
    };
    // Even translations give different low bits when composed in the opposite order.
    assert_eq!(origin(&s).to_bits(), (0.1_f64 + (0.2 + 0.3)).to_bits());
    let mut pose = solidcraft_doc::IDENTITY;
    pose[3][0] = 0.3;
    s.doc_mut().assembly.poses.push(solidcraft_doc::joints::PlacedPose { occurrence: outer, through: Vec::new(), inner, transform: pose });
    assert_eq!(origin(&s).to_bits(), ((0.1_f64 + 0.2) + 0.3).to_bits());
}

#[test]
fn mass_frames_keep_the_full_path_when_the_posed_chain_stops_at_its_depth_limit() {
    use solidcraft_doc::{Document, IDENTITY, MAX_PLACEMENT_DEPTH, ModelState, joints};

    let mut doc = Document::default();
    let mut parent = 0;
    for _ in 0..MAX_PLACEMENT_DEPTH + 2 {
        parent = doc.add_component(None, parent).unwrap();
        doc.occurrences.last_mut().unwrap().transform[3][0] = 1.0;
    }
    // The parent component identifies the correct occurrence even if an id was repeated.
    let outer = doc.occurrences[1].id;
    doc.occurrences[2].id = outer;
    doc.occurrences[2].transform[3][1] = 7.0;
    let inner = doc.occurrences.last().unwrap().id;
    let mut pose = IDENTITY;
    pose[3][2] = 11.0;
    doc.assembly.poses.push(joints::PlacedPose { occurrence: outer, through: Vec::new(), inner, transform: pose });
    let result = super::assembly(&doc, &ModelState::default(), false).unwrap();
    let row = result.occurrences.iter().find(|row| row.occurrence == inner).unwrap();
    assert_eq!(row.path, doc.occurrences.iter().map(|o| o.id).collect::<Vec<_>>());
    assert_eq!(row.frame.origin, [MAX_PLACEMENT_DEPTH as f64, 7.0, 11.0]);
    assert_eq!(row.frame, super::frame_of(&joints::occurrence_world(&doc, inner)));
}

#[test]
fn nested_repeated_subassembly_reports_canonical_paths_warnings_and_mass() {
    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
    let (sub_comp, occ_sub1) = (sub["component"].as_u64().unwrap(), sub["occurrence"].as_u64().unwrap());
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
    let occ_inner = inner["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ_inner, "translate": [0, 20, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ_sub1, "translate": [10, 0, 0]}));
    let occ_sub2 = run(&mut s, "occurrence.copy", json!({"component": sub_comp, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();

    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
    assert!(warnings.iter().any(|w| w.contains("`Sub` is placed 2 times")), "{warnings:?}");
    let o_sub1 = occurrence(&r, occ_sub1);
    let o_sub2 = occurrence(&r, occ_sub2);
    let o_inner = occurrence(&r, occ_inner);
    assert_eq!(o_inner["path"], json!([occ_sub1, occ_inner]));
    assert_eq!(o_sub2["path"], json!([occ_sub2]));
    assert_eq!(o_sub1["group"], o_inner["group"]);
    assert_ne!(o_sub1["group"], o_sub2["group"]);
    near(num(&o_inner["mass"]["center_of_mass_mm"][0]), 15.0, 1e-9);
    near(num(&o_inner["mass"]["center_of_mass_mm"][1]), 25.0, 1e-9);
    near(num(&o_inner["mass"]["center_of_mass_mm"][2]), 5.0, 1e-9);
    let g = &r["groups"][o_sub1["group"].as_u64().unwrap() as usize];
    near(num(&g["mass"]["mass_kg"]), 1000.0 * s.doc.density(&body) * 1e-6, 1e-9);
}

/// Build a closed B-rep body whose portable record decodes cleanly (`is_closed() == true`) but
/// fails `solidcraft_kernel::measure_mass`, mirroring an invalid imported solid.
fn unmeasurable_closed_body() -> solidcraft_kernel::Body {
    let body = crate::cmd::view_pick::tests::body_without_solidcore_form();
    assert!(!body.is_surface(), "body must still report as topologically closed");
    assert!(solidcraft_kernel::measure_mass(&body).is_err(), "measure_mass must reject this body");
    body
}

#[test]
fn unmeasurable_body_is_skipped_with_warning_without_aborting_assembly() {
    use std::sync::Arc;

    let mut s = Session::default();
    let (_, occ_partner, partner_body) = part(&mut s, "Partner", [10.0, 10.0, 10.0], "Aluminum");
    let (_, occ_valid, valid_body) = part(&mut s, "Valid", [10.0, 20.0, 30.0], "Steel");

    // Inject an unmeasurable closed body alongside the valid Steel box in `Valid`.
    let broken = unmeasurable_closed_body();
    let last = s.model.results.last_mut().expect("valid box feature result");
    let mut next = (*last.state).clone();
    let broken_mb = solidcraft_doc::ModelBody::new("BrokenBox".into(), broken, last.id);
    assert!(broken_mb.is_closed(), "injected test body must report as closed");
    next.bodies.push(broken_mb);
    last.state = Arc::new(next);

    let r = run(&mut s, "assembly.mass_properties", json!({}));

    let o_valid = occurrence(&r, occ_valid);
    assert_eq!(o_valid["open_bodies_skipped"], 1, "{o_valid}");
    let valid_bodies = o_valid["bodies"].as_array().unwrap();
    assert_eq!(valid_bodies.len(), 2, "{o_valid}");
    let broken_entry = valid_bodies.iter().find(|b| b["name"] == "BrokenBox").expect("BrokenBox entry");
    assert_eq!(broken_entry["closed"], false);
    assert!(broken_entry["volume_mm3"].is_null());
    assert!(broken_entry["mass_kg"].is_null());

    // Valid body's mass, centre of mass and inertia are unaffected by its unmeasurable sibling.
    let m_valid = 6000.0 * s.doc.density(&valid_body) * 1e-6;
    near(num(&o_valid["mass"]["mass_kg"]), m_valid, 1e-9);
    for (k, c) in [5.0, 10.0, 15.0].iter().enumerate() {
        near(num(&o_valid["mass"]["center_of_mass_mm"][k]), *c, 1e-9);
    }
    diag(&tensor(&o_valid["mass"]["inertia_world_kg_mm2"]), box_inertia(m_valid, [10.0, 20.0, 30.0]), 1e-9);

    // Other occurrences remain completely accurate.
    let o_partner = occurrence(&r, occ_partner);
    let m_partner = 1000.0 * s.doc.density(&partner_body) * 1e-6;
    near(num(&o_partner["mass"]["mass_kg"]), m_partner, 1e-9);
    diag(&tensor(&o_partner["mass"]["inertia_world_kg_mm2"]), box_inertia(m_partner, [10.0, 10.0, 10.0]), 1e-9);

    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(
        warnings.iter().any(|w| w.contains("`BrokenBox`") && w.contains("could not be measured")),
        "expected a warning naming BrokenBox and failure reason, got: {warnings:?}"
    );
}

/// Every entry of `actual` within `rel` of `expected`'s largest entry.
fn tensors_near(actual: &Tensor, expected: &Tensor, rel: f64) {
    let scale = expected.iter().flatten().fold(0.0f64, |a, b| a.max(b.abs()));
    for i in 0..3 {
        for j in 0..3 {
            assert!((actual[i][j] - expected[i][j]).abs() <= rel * scale, "[{i}][{j}]: {actual:?} != {expected:?}");
        }
    }
}

/// `inertia` of `mass` about its centre, taken about the point `d` from it: I + m (|d|² E − d dᵀ).
fn about_point(inertia: &Tensor, mass: f64, d: [f64; 3]) -> Tensor {
    let d2 = d.iter().map(|x| x * x).sum::<f64>();
    let mut out = *inertia;
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] += mass * (if i == j { d2 } else { 0.0 } - d[i] * d[j]);
        }
    }
    out
}

/// A closed mesh body (a cube of 5e-5 mm) so small that its mesh encloses less than the 1e-12 mm³
/// an inertia is worked out from: it measures as a closed solid of tiny mass, but
/// `solidcraft_io::mass_properties` finds no usable closed mesh for it (inertia unknown).
fn tiny_mesh_body(corner: Vec3) -> solidcraft_kernel::Body {
    let e = 5e-5;
    let p = |x: f64, y: f64, z: f64| corner + Vec3::new(x * e, y * e, z * e);
    let positions = [
        p(0.0, 0.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(1.0, 1.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(0.0, 0.0, 1.0),
        p(1.0, 0.0, 1.0),
        p(1.0, 1.0, 1.0),
        p(0.0, 1.0, 1.0),
    ];
    let triangles: [[u32; 3]; 12] =
        [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    solidcraft_kernel::mesh_body(&positions, &triangles).expect("a closed cube mesh")
}

/// Adds `body` to the model as one of the bodies of the last feature's component.
fn inject(s: &mut Session, name: &str, body: solidcraft_kernel::Body) {
    let last = s.model.results.last_mut().expect("last feature result");
    let mut next = (*last.state).clone();
    let injected = solidcraft_doc::ModelBody::new(name.into(), body, last.id);
    assert!(injected.is_closed(), "injected test body must report as closed");
    next.bodies.push(injected);
    last.state = std::sync::Arc::new(next);
}

#[test]
fn a_body_of_unknown_inertia_keeps_inertia_null_and_reports_the_partial_tensor_of_the_others() {
    use crate::schema::mass_properties::AssemblyMassResult;
    use crate::schema::output_schema_for;
    use crate::schema::tests::conforms;

    let mut s = Session::default();
    let (_, occ_partner, partner_body) = part(&mut s, "Partner", [10.0, 10.0, 10.0], "Aluminum");
    let (_, occ_valid, valid_body) = part(&mut s, "Valid", [10.0, 20.0, 30.0], "Steel");
    inject(&mut s, "TinyShell", tiny_mesh_body(Vec3::ZERO));

    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let schema = output_schema_for::<AssemblyMassResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &r), "{r} doesn't match {}", schema.as_value());

    // The occurrence: `inertia` stays null, as before; the tiny body is closed and counts in the mass.
    let o = occurrence(&r, occ_valid);
    assert_eq!(o["open_bodies_skipped"], 0, "{o}");
    assert_eq!(o["inertia_omitted_bodies"], json!(["TinyShell"]), "{o}");
    let mass = &o["mass"];
    assert!(mass["inertia_world_kg_mm2"].is_null(), "{mass}");
    assert!(mass["inertia_local_kg_mm2"].is_null(), "{mass}");
    let m_valid = 6000.0 * s.doc.density(&valid_body) * 1e-6;
    near(num(&mass["mass_kg"]), m_valid, 1e-9);
    // The partial tensor is the box's own, about the occurrence's centre of mass (the tiny body
    // weighs nothing next to it): the closed form of a 10 x 20 x 30 box.
    let box_tensor = box_inertia(m_valid, [10.0, 20.0, 30.0]);
    diag(&tensor(&mass["partial_inertia_world_kg_mm2"]), box_tensor, 1e-9);
    diag(&tensor(&mass["partial_inertia_local_kg_mm2"]), box_tensor, 1e-9);

    // Its rigid group (this occurrence alone) says the same, and names the body.
    let g = &r["groups"][o["group"].as_u64().unwrap_or(0) as usize];
    assert_eq!(g["occurrences"], json!([occ_valid]));
    assert_eq!(g["inertia_omitted_bodies"], json!(["TinyShell"]), "{g}");
    assert!(g["mass"]["inertia_world_kg_mm2"].is_null());
    diag(&tensor(&g["mass"]["partial_inertia_world_kg_mm2"]), box_tensor, 1e-9);

    // The per-body warning names the body.
    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.starts_with("body `TinyShell`") && w.contains("inertia")), "{warnings:?}");

    // Another occurrence is untouched: complete tensor, nothing partial, nothing omitted.
    let partner = occurrence(&r, occ_partner);
    assert!(partner.get("inertia_omitted_bodies").is_none(), "{partner}");
    assert!(partner["mass"].get("partial_inertia_world_kg_mm2").is_none(), "{partner}");
    assert!(partner["mass"].get("partial_inertia_local_kg_mm2").is_none(), "{partner}");
    let m_partner = 1000.0 * s.doc.density(&partner_body) * 1e-6;
    diag(&tensor(&partner["mass"]["inertia_world_kg_mm2"]), box_inertia(m_partner, [10.0, 10.0, 10.0]), 1e-9);
}

#[test]
fn a_rigid_groups_partial_tensor_is_about_the_centre_of_all_its_closed_bodies() {
    let mut s = Session::default();
    // The assembly holds a 10 mm cube; the nested Inner (no joint places it, so it moves with its
    // parent: one rigid group) holds a 10 x 20 x 30 box at x = 100 and a body of unknown inertia.
    let outer = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let cube = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    run(&mut s, "material.assign", json!({"bodies": [cube], "material": "Steel"}));
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [100, 0, 0]}));
    let block = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    run(&mut s, "material.assign", json!({"bodies": [block], "material": "Steel"}));
    inject(&mut s, "TinyShell", tiny_mesh_body(Vec3::new(100.0, 0.0, 0.0)));
    let (occ_outer, occ_inner) = (outer["occurrence"].as_u64().unwrap_or(0), inner["occurrence"].as_u64().unwrap_or(0));

    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let (o_outer, o_inner) = (occurrence(&r, occ_outer), occurrence(&r, occ_inner));
    assert_eq!(o_outer["group"], o_inner["group"]);
    assert!(o_outer.get("inertia_omitted_bodies").is_none(), "{o_outer}");
    assert!(!o_outer["mass"]["inertia_world_kg_mm2"].is_null());
    assert_eq!(o_inner["inertia_omitted_bodies"], json!(["TinyShell"]), "{o_inner}");
    assert!(o_inner["mass"]["inertia_world_kg_mm2"].is_null());

    let g = &r["groups"][o_outer["group"].as_u64().unwrap_or(0) as usize];
    assert_eq!(g["inertia_omitted_bodies"], json!(["TinyShell"]), "{g}");
    assert!(g["mass"]["inertia_world_kg_mm2"].is_null(), "the group's own inertia stays unknown: {g}");
    let (m1, m2) = (1000.0 * s.doc.density(&cube) * 1e-6, 6000.0 * s.doc.density(&block) * 1e-6);
    let (c1, c2) = ([5.0, 5.0, 5.0], [105.0, 10.0, 15.0]);
    let m = m1 + m2;
    let centre: Vec<f64> = (0..3).map(|k| (m1 * c1[k] + m2 * c2[k]) / m).collect();
    for (k, c) in centre.iter().enumerate() {
        near(num(&g["mass"]["center_of_mass_mm"][k]), *c, 1e-9);
    }
    let own = |mass: f64, size: [f64; 3]| -> Tensor {
        let d = box_inertia(mass, size);
        [[d[0], 0.0, 0.0], [0.0, d[1], 0.0], [0.0, 0.0, d[2]]]
    };
    let to = |c: [f64; 3]| [c[0] - centre[0], c[1] - centre[1], c[2] - centre[2]];
    let a = about_point(&own(m1, [10.0, 10.0, 10.0]), m1, to(c1));
    let b = about_point(&own(m2, [10.0, 20.0, 30.0]), m2, to(c2));
    let expected: Tensor = std::array::from_fn(|i| std::array::from_fn(|j| a[i][j] + b[i][j]));
    tensors_near(&tensor(&g["mass"]["partial_inertia_world_kg_mm2"]), &expected, 1e-9);
    tensors_near(&tensor(&g["mass"]["partial_inertia_local_kg_mm2"]), &expected, 1e-9);
}

#[test]
fn the_partial_tensor_is_about_the_full_centre_so_the_omitted_terms_complete_it() {
    let unit: Tensor = [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 3.0]];
    let known = MassBody { mass: 2.0, center: Vec3::ZERO, inertia: Some(unit) };
    let unknown = MassBody { mass: 2.0, center: Vec3::new(100.0, 0.0, 0.0), inertia: None };
    let all = MassBody::combine(&[known, unknown]).unwrap_or_else(|| panic!("positive mass"));
    assert_eq!(all.inertia, None);
    near(all.center.x, 50.0, 1e-12);
    // Taken about the full centre, 50 mm from the known part: m d² more on yy and zz.
    let partial = super::known_inertia_about(&[known, unknown], all.center).unwrap_or_else(|| panic!("a known part"));
    tensors_near(&partial, &[[1.0, 0.0, 0.0], [0.0, 2.0 + 2.0 * 2500.0, 0.0], [0.0, 0.0, 3.0 + 2.0 * 2500.0]], 1e-12);
    // About the known part's own centre it is its own tensor (that point is not the one used).
    let own = super::known_inertia_about(&[known, unknown], known.center).unwrap_or_else(|| panic!("a known part"));
    tensors_near(&own, &unit, 1e-12);
    // The full tensor, had the other part's been known, is the partial plus that part's terms about the same point.
    let known_later = MassBody { inertia: Some(unit), ..unknown };
    let full = MassBody::combine(&[known, known_later]).and_then(|t| t.inertia).unwrap_or_else(|| panic!("combines"));
    let rest = super::known_inertia_about(&[known_later], all.center).unwrap_or_else(|| panic!("a known part"));
    let summed: Tensor = std::array::from_fn(|i| std::array::from_fn(|j| partial[i][j] + rest[i][j]));
    tensors_near(&summed, &full, 1e-12);
    // Nothing known, nothing partial.
    assert_eq!(super::known_inertia_about(&[unknown], Vec3::ZERO), None);
    assert_eq!(super::known_inertia_about(&[], Vec3::ZERO), None);
}

#[test]
fn replies_are_unchanged_when_every_body_has_an_inertia() {
    let mut s = Session::default();
    let (_, occ, _) = part(&mut s, "Block", [10.0, 20.0, 30.0], "Steel");
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let keys = |v: &Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(keys(&r), ["groups", "occurrences"]);
    let o = occurrence(&r, occ);
    assert_eq!(keys(o), ["bodies", "component", "fixed", "frame", "group", "mass", "name", "occurrence", "open_bodies_skipped", "path"]);
    assert_eq!(keys(&o["mass"]), ["center_of_mass_local_mm", "center_of_mass_mm", "inertia_local_kg_mm2", "inertia_world_kg_mm2", "mass_kg"]);
    let g = &r["groups"][o["group"].as_u64().unwrap_or(0) as usize];
    assert_eq!(keys(g), ["fixed", "frame", "frame_occurrence", "group", "mass", "occurrences"]);
}

fn steel_block_with_given_mass(s: &mut Session, name: &str, corner_x: f64, mass_kg: f64) {
    run(
        s,
        "solid.box",
        json!({"length": 40, "width": 20, "height": 10, "corner": [corner_x, 0, 0], "operation": "new", "body_name": name}),
    );
    run(s, "material.assign", json!({"bodies": [name], "material": "Steel"}));
    run(s, "body.mass", json!({"body": name, "mass": mass_kg}));
}

fn design_mass_kg(r: &Value) -> f64 {
    occurrence(r, 0)["mass"]["mass_kg"].as_f64().unwrap_or(0.0)
}

/// Rule 2 (#44914): a pattern with `join` still weighs one given mass; commands and mass report say so.
#[test]
fn a_pattern_join_keeps_one_given_mass_and_warns() {
    let mut s = Session::default();
    steel_block_with_given_mass(&mut s, "B", 0.0, 2.0);
    let reply = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["B"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "join": true}),
    );
    assert!(
        reply["warning"].as_str().is_some_and(|w| w.contains("given mass")),
        "pattern join reply: {}",
        reply["warning"]
    );
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let warns = r["warnings"].to_string();
    assert!(warns.contains("B") && warns.contains("2"), "{warns}");
    near(design_mass_kg(&r), 2.0, 1e-9);
}

/// Joining a 2 kg body into plain steel drops that override and warns; the total is from material only.
#[test]
fn a_combine_join_drops_the_tool_given_mass_and_warns() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.box",
        json!({"length": 40, "width": 20, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "E2"}),
    );
    run(s, "material.assign", json!({"bodies": ["E2"], "material": "Steel"}));
    steel_block_with_given_mass(&mut s, "E", 0.0, 2.0);
    let reply = run(&mut s, "solid.combine", json!({"target": "E2", "tools": ["E"], "operation": "join"}));
    assert!(
        reply["warning"].as_str().is_some_and(|w| w.contains("dropped")),
        "combine reply: {}",
        reply["warning"]
    );
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    assert!(r["warnings"].to_string().contains("E"));
    near(design_mass_kg(&r), 0.0628 * 2.0, 0.02);
}

/// A split piece weighs by material; the named body keeps its given mass (#44914).
#[test]
fn a_split_keeps_given_mass_on_the_named_body_and_warns_for_pieces() {
    let mut s = Session::default();
    steel_block_with_given_mass(&mut s, "F", 0.0, 2.0);
    let reply = run(
        &mut s,
        "solid.split_body",
        json!({"body": "F", "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}),
    );
    assert!(
        reply["warning"].as_str().is_some_and(|w| w.contains("given mass")),
        "split reply: {}",
        reply["warning"]
    );
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    near(design_mass_kg(&r), 2.0 + 0.0314, 0.02);
}
