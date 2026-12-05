use std::collections::HashSet;
use std::f64::consts::{PI, SQRT_2};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, p: Value) -> Value {
    s.execute("solid.lattice", &p).unwrap_or_else(|e| panic!("solid.lattice: {e}"))
}

/// One cubic cell of edge `a` cut from the lattice, struts of radius `r < a / 2`: twelve quarter
/// cylinders along its edges, less what three of them share at each of the 8 corners. Two overlap
/// there in an eighth of a Steinmetz bicylinder, `(16/3) r³ / 8`, and three in an eighth of a
/// tricylinder, `8 (2 - sqrt 2) r³ / 8`, so inclusion and exclusion take `sqrt 2 r³` twice at
/// each corner.
fn cubic_cell_volume(a: f64, r: f64) -> f64 {
    3.0 * PI * r * r * a - 8.0 * SQRT_2 * r * r * r
}

fn one_cell() -> Value {
    json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [4, 4, 4], "tolerance": 0.25})
}

#[test]
fn a_cubic_cell_makes_one_mesh_body_whose_proved_volume_holds_the_closed_form() {
    let mut s = Session::default();
    let r = run(&mut s, one_cell());
    assert_eq!(r["created_bodies"], json!(["Lattice"]), "{r}");
    let (lo, hi) = (r["volume_min"].as_f64().unwrap(), r["volume_max"].as_f64().unwrap());
    let exact = cubic_cell_volume(4.0, 0.5);
    assert!(lo <= exact && exact <= hi, "{exact} outside [{lo}, {hi}]");
    assert!(r["deviation"].as_f64().unwrap() <= 0.25, "{r}");
    assert_eq!(r["pieces"], json!(1));
    let st = s.model.state();
    let body = st.body("Lattice").unwrap();
    assert!(body.body.is_mesh() && body.body.is_closed_mesh());
    let (_, triangles) = body.body.triangle_mesh().unwrap();
    assert_eq!(triangles.len() as u64, r["triangles"].as_u64().unwrap());
}

/// A gyroid at level 0 fills half of a whole period cube: `p -> (a, a, a) - p` maps the cube to
/// itself and `g` to `-g`, so it swaps the two sides of `g = 0`.
#[test]
fn a_gyroid_period_holds_half_the_cube() {
    let mut s = Session::default();
    let r = run(&mut s, json!({"fill": "gyroid", "size": 4, "min": [0, 0, 0], "max": [4, 4, 4], "tolerance": 0.25}));
    let (lo, hi) = (r["volume_min"].as_f64().unwrap(), r["volume_max"].as_f64().unwrap());
    assert!(lo <= 32.0 && 32.0 <= hi, "32 outside [{lo}, {hi}]");
}

/// The STL holds the body's own vertices, unrounded: each was a float exactly, so the proved
/// deviation holds for the file.
#[test]
fn the_stl_holds_the_meshes_own_vertices() {
    let dir = std::env::temp_dir().join(format!("solidcraft-lattice-stl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("lattice.stl").to_string_lossy().to_string();
    let mut s = Session::default();
    let r = run(&mut s, one_cell());
    s.execute("file.export", &json!({"path": path})).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
    assert_eq!(count as u64, r["triangles"].as_u64().unwrap());
    let st = s.model.state();
    let (positions, _) = st.body("Lattice").unwrap().body.triangle_mesh().unwrap();
    let known: HashSet<[u32; 3]> = positions.iter().map(|p| [(p.x as f32).to_bits(), (p.y as f32).to_bits(), (p.z as f32).to_bits()]).collect();
    assert!(positions.iter().all(|p| [p.x, p.y, p.z].iter().all(|c| f64::from(*c as f32) == *c)), "a vertex is not a float");
    for t in 0..count {
        for v in 0..3 {
            let at = 84 + 50 * t + 12 + 12 * v;
            let xyz: [u32; 3] = std::array::from_fn(|i| f32::from_le_bytes(bytes[at + 4 * i..at + 4 * i + 4].try_into().unwrap()).to_bits());
            assert!(known.contains(&xyz), "triangle {t} vertex {v} is not a mesh vertex");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_lattice_opens_as_the_same_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-lattice-saved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("lattice.sc").to_string_lossy().to_string();
    let mut s = Session::default();
    let r = run(
        &mut s,
        json!({"fill": "octet", "size": 4, "radius": 0.4, "grade": {"from": [0, 0, 0], "to": [0, 0, 4], "end": 0.6}, "min": [0, 0, 0], "max": [4, 4, 4], "tolerance": 0.5, "name": "Core"}),
    );
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
    s.execute("file.revert_saved", &json!({})).unwrap();
    let st = s.model.state();
    let names: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Lattice"]);
    let (_, triangles) = st.body("Lattice").unwrap().body.triangle_mesh().unwrap();
    assert_eq!(triangles.len() as u64, r["triangles"].as_u64().unwrap());
    assert!(s.doc.features.iter().any(|f| f.name == "Core"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refused_lattice_names_its_cause_and_leaves_the_design() {
    let mut s = Session::default();
    for (p, cause) in [
        (json!({"fill": "gyroid", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [4, 4, 4]}), "`radius` is for struts"),
        (json!({"fill": "octet", "size": 4, "level": 0.2, "min": [0, 0, 0], "max": [4, 4, 4]}), "`level` is for a gyroid"),
        (json!({"fill": "octet", "size": 4, "min": [0, 0, 0], "max": [4, 4, 4]}), "need a `radius`"),
        (json!({"fill": "octet", "size": 4, "radius": 2.5, "min": [0, 0, 0], "max": [4, 4, 4]}), "less than half the cell size"),
        (json!({"fill": "gyroid", "size": 4, "level": 2, "min": [0, 0, 0], "max": [4, 4, 4]}), "level must stay between"),
        (json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [4, -4, 4]}), "upper corner"),
        (json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [40, 40, 40], "tolerance": 0.001}), "grid cells"),
    ] {
        let e = s.execute("solid.lattice", &p).unwrap_err().to_string();
        assert!(e.contains(cause), "{p}: {e}");
        assert!(s.doc.features.is_empty(), "{p} changed the design");
    }
}
