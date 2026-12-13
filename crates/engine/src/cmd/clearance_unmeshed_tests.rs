//! `inspect.clearance` on a body whose display mesh leaves a face out: the pair is measured on
//! the meshed faces unless the faces left out may come within the clearance of the other body,
//! and a pair left unchecked names those faces and where they are.

use std::cell::RefCell;
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;

use super::{MESH_INCOMPLETE, PlacedSource};
use crate::Session;

thread_local! {
    /// The faces [`leave_out`] drops from the meshes of the named bodies, as a mesher that cannot
    /// mesh them leaves them out.
    static LEFT_OUT: RefCell<Vec<(String, usize)>> = const { RefCell::new(Vec::new()) };
}

/// The meshes `clearance` measures, with the faces [`LEFT_OUT`] names taken out.
pub(super) fn leave_out(meshes: Vec<Option<PlacedSource>>, solid: &[&solidcraft_doc::ModelBody]) -> Vec<Option<PlacedSource>> {
    LEFT_OUT.with_borrow(|left| {
        meshes
            .into_iter()
            .enumerate()
            .map(|(i, slot)| {
                let name = solid.get(i).map(|b| b.name.as_str());
                let faces: Vec<u32> = left.iter().filter(|(b, _)| Some(b.as_str()) == name).map(|&(_, f)| f as u32).collect();
                match slot {
                    Some((m, mat)) if !faces.is_empty() => {
                        let mut kept = (*m).clone();
                        let _ = kept.remap_faces(|f| Ok::<_, ()>((!faces.contains(&f)).then_some(f)));
                        Some((Arc::new(kept), mat))
                    }
                    other => other,
                }
            })
            .collect()
    })
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 100 x 20 x 20 bar `A` from the origin and a 20 x 10 x 20 plate `B` 3 mm off its y = 20 face,
/// over x 0 to 20; with A's face through `at` left out of its mesh.
fn bar_and_plate(at: Vec3) -> (Session, usize) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 20, "corner": [0, 23, 0], "operation": "new", "body_name": "B"}));
    let face = {
        let st = s.model.state();
        st.body("A").and_then(|b| b.body.face_at_point(at).ok().flatten()).expect("a face of A there")
    };
    LEFT_OUT.with_borrow_mut(|left| *left = vec![("A".to_string(), face)]);
    (s, face)
}

fn clearance(s: &mut Session) -> Value {
    run(s, "inspect.clearance", json!({"bodies": ["A"], "against": ["B"], "clearance": 5, "min_volume": 0.001}))
}

/// The bar's far end face (x = 100) does not mesh: it lies 80 mm from the plate, so the pair is
/// still measured, on the faces that did mesh, and the plate is 3 mm off.
#[test]
fn a_face_left_out_of_the_mesh_far_from_the_other_body_keeps_the_pair_measured() {
    let (mut s, _) = bar_and_plate(Vec3::new(100.0, 10.0, 10.0));
    let r = clearance(&mut s);
    assert_eq!(r["unchecked_count"], json!(0), "{r}");
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 1, "{r}");
    let d = near.first().and_then(|n| n["distance_mm"].as_f64()).unwrap_or(f64::NAN);
    assert!((d - 3.0).abs() < 1e-6, "3 mm expected: {r}");
    assert!(r["overlaps"].as_array().is_some_and(Vec::is_empty), "{r}");
}

/// The bar's face facing the plate does not mesh: the meshes cannot tell how near the plate is,
/// so the pair is unchecked with no distance, and the reason names the face and where it is.
#[test]
fn a_face_left_out_of_the_mesh_near_the_other_body_is_named_in_the_unchecked_pair() {
    let (mut s, face) = bar_and_plate(Vec3::new(50.0, 20.0, 10.0));
    let r = clearance(&mut s);
    assert_eq!(r["unchecked_count"], json!(1), "{r}");
    assert!(r["near"].as_array().is_some_and(Vec::is_empty), "no distance from the meshes alone: {r}");
    let row = &r["unchecked"][0];
    assert!(row["distance_mm"].is_null(), "{r}");
    let reason = row["reason"].as_str().unwrap_or("");
    assert!(reason.starts_with(MESH_INCOMPLETE), "{reason}");
    assert!(reason.contains(&format!("face {face} of `A` (1 of its 6 faces) not meshed, within [")), "{reason}");
}

/// A face left out far from the plate does not hide an overlap: a plate sunk 2 mm into the bar's
/// meshed face is still an overlap of 20 x 2 x 20 mm³.
#[test]
fn a_face_left_out_of_the_mesh_far_from_an_overlap_keeps_the_overlap() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 20, "corner": [0, 18, 0], "operation": "new", "body_name": "B"}));
    let face = {
        let st = s.model.state();
        st.body("A").and_then(|b| b.body.face_at_point(Vec3::new(100.0, 10.0, 10.0)).ok().flatten()).expect("a face of A there")
    };
    LEFT_OUT.with_borrow_mut(|left| *left = vec![("A".to_string(), face)]);
    let r = clearance(&mut s);
    assert_eq!(r["unchecked_count"], json!(0), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    let v = overlaps.first().and_then(|o| o["volume_mm3"].as_f64()).unwrap_or(f64::NAN);
    assert!((v - 800.0).abs() < 1e-3, "800 mm³ expected: {r}");
}
