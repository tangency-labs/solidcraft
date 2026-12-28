//! `inspect.clearance` on a body whose display mesh leaves a face out: the pair is answered from
//! the exact B-rep faces of both bodies, so the face left out is checked like any other and the
//! pair is not left unchecked.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Aabb3;
use solidcraft_values::Vec3;

use super::PlacedSource;
use crate::Session;

thread_local! {
    /// The faces [`leave_out`] drops from the meshes of the named bodies, as a mesher that cannot
    /// mesh them leaves them out.
    static LEFT_OUT: RefCell<Vec<(String, usize)>> = const { RefCell::new(Vec::new()) };
    /// The bodies whose exact box fails, with the outline [`outlined`] gives them instead.
    static OUTLINED: RefCell<Vec<(String, Aabb3)>> = const { RefCell::new(Vec::new()) };
    /// Whether [`lose_worker`] fails the first of a review's workers.
    static LOST: Cell<bool> = const { Cell::new(false) };
}

/// What a review's workers measured of the bodies, the first one failed when [`LOST`] says so.
pub(in crate::cmd) fn lose_worker<T>(mut measured: Vec<solidcraft_kernel::Result<T>>) -> Vec<solidcraft_kernel::Result<T>> {
    if LOST.get()
        && let Some(first) = measured.first_mut()
    {
        *first = Err(solidcraft_kernel::KernelError::Internal("mesh worker failed".into()));
    }
    measured
}

/// The boxes `clearance` prunes by and whether each is exact, with the outlines [`OUTLINED`] names.
pub(super) fn outlined(mut boxes: Vec<Aabb3>, mut exact: Vec<bool>, solid: &[&solidcraft_doc::ModelBody]) -> (Vec<Aabb3>, Vec<bool>) {
    OUTLINED.with_borrow(|outlined| {
        for (b, slot) in solid.iter().zip(boxes.iter_mut().zip(&mut exact)) {
            if let Some((_, outline)) = outlined.iter().find(|(name, _)| *name == b.name) {
                (*slot.0, *slot.1) = (*outline, false);
            }
        }
    });
    (boxes, exact)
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

/// A 100 x 20 x 20 bar `A` from the origin and a 20 x 10 x `height` plate `B` from `corner`, with
/// A's face through `at` left out of its mesh.
fn bar_and_plate(corner: [f64; 3], height: f64, at: Vec3) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": height, "corner": corner, "operation": "new", "body_name": "B"}));
    let face = {
        let st = s.model.state();
        st.body("A").and_then(|b| b.body.face_at_point(at).ok().flatten()).expect("a face of A there")
    };
    LEFT_OUT.with_borrow_mut(|left| *left = vec![("A".to_string(), face)]);
    s
}

/// The bar's far end face (x = 100).
const END: Vec3 = Vec3::new(100.0, 10.0, 10.0);
/// The bar's side face at y = 20, the one the plates face.
const SIDE: Vec3 = Vec3::new(50.0, 20.0, 10.0);

fn clearance(s: &mut Session, nearest: usize) -> Value {
    run(s, "inspect.clearance", json!({"bodies": ["A"], "against": ["B"], "clearance": 5, "min_volume": 0.001, "nearest": nearest}))
}

/// The one near pair's distance, measured on the exact faces (no `exact: false`).
fn near_distance(r: &Value) -> f64 {
    let near = r["near"].as_array().cloned().unwrap_or_default();
    assert_eq!(near.len(), 1, "{r}");
    let row = near.first().cloned().unwrap_or_default();
    assert!(row["exact"].is_null(), "measured on the exact faces: {r}");
    row["distance_mm"].as_f64().unwrap_or(f64::NAN)
}

/// The bar's far end face does not mesh: the pair is still measured, and the plate is 3 mm off.
#[test]
fn a_face_left_out_of_the_mesh_far_from_the_other_body_keeps_the_pair_measured() {
    let mut s = bar_and_plate([0.0, 23.0, 0.0], 20.0, END);
    let r = clearance(&mut s, 0);
    assert_eq!(r["unchecked_count"], json!(0), "{r}");
    let d = near_distance(&r);
    assert!((d - 3.0).abs() < 1e-6, "3 mm expected: {r}");
    assert!(r["overlaps"].as_array().is_some_and(Vec::is_empty), "{r}");
}

/// A plate 3 mm off the middle of the bar's side face, which does not mesh: the faces that did
/// mesh come no nearer than its top and bottom edges, sqrt(3² + 5²) = 5.83 mm, beyond the 5 mm
/// clearance, so only the side face measured on the B-rep finds the plate, 3 mm off.
#[test]
fn a_face_left_out_of_the_mesh_facing_the_other_body_is_measured_on_the_b_rep() {
    let mut s = bar_and_plate([40.0, 23.0, 5.0], 10.0, SIDE);
    let r = clearance(&mut s, 0);
    assert_eq!(r["unchecked_count"], json!(0), "{r}");
    let d = near_distance(&r);
    assert!((d - 3.0).abs() < 1e-6, "3 mm expected: {r}");
    assert!(r["overlaps"].as_array().is_some_and(Vec::is_empty), "{r}");
}

/// The plate sits 4 mm off the bar along y and z: each box comes within the 5 mm clearance of the
/// other along every axis, but the bodies are 5.66 mm apart (edge to edge). With the bar's side
/// face left out of its mesh, the pair is clear, not unchecked.
#[test]
fn a_face_left_out_of_the_mesh_beyond_the_clearance_leaves_the_pair_clear() {
    let mut s = bar_and_plate([0.0, 24.0, 24.0], 20.0, SIDE);
    let r = clearance(&mut s, 0);
    assert_eq!(r["unchecked_count"], json!(0), "{r}");
    assert!(r["near"].as_array().is_some_and(Vec::is_empty), "5.66 mm is beyond the 5 mm clearance: {r}");
    assert!(r["overlaps"].as_array().is_some_and(Vec::is_empty), "{r}");
}

/// The plate is sunk 2 mm into the bar's side face, which does not mesh: the overlap is still
/// found, of 20 x 2 x 20 mm³.
#[test]
fn a_face_left_out_of_the_mesh_where_the_other_body_sinks_in_keeps_the_overlap() {
    let mut s = bar_and_plate([0.0, 18.0, 0.0], 20.0, SIDE);
    let r = clearance(&mut s, 0);
    assert_eq!(r["unchecked_count"], json!(0), "{r}");
    let overlaps = r["overlaps"].as_array().cloned().unwrap_or_default();
    assert_eq!(overlaps.len(), 1, "{r}");
    let v = overlaps.first().and_then(|o| o["volume_mm3"].as_f64()).unwrap_or(f64::NAN);
    assert!((v - 800.0).abs() < 1e-3, "800 mm³ expected: {r}");
}

/// A plate 6 mm off the middle of the bar's side face, which does not mesh, beyond the 5 mm
/// clearance: the bar's nearest neighbour is the plate at 6 mm, measured on the B-rep, not the
/// sqrt(6² + 5²) = 7.81 mm the faces that did mesh give.
#[test]
fn a_face_left_out_of_the_mesh_keeps_the_nearest_distance_exact() {
    let mut s = bar_and_plate([40.0, 26.0, 5.0], 10.0, SIDE);
    let r = clearance(&mut s, 1);
    assert_eq!(r["unchecked_count"], json!(0), "{r}");
    assert!(r["near"].as_array().is_some_and(Vec::is_empty), "{r}");
    let row = &r["nearest"]["A"][0];
    assert_eq!(row["body"], json!("B"), "{r}");
    let d = row["distance_mm"].as_f64().unwrap_or(f64::NAN);
    assert!((d - 6.0).abs() < 1e-6, "6 mm expected: {r}");
}

/// A box from a body's outline can be smaller than the body. The bar's own says nothing of its far
/// half, where a cube clashes with it: the check cannot tell, so the saved clash is not fixed.
#[test]
fn a_box_that_may_be_too_small_never_makes_a_clash_fixed() {
    let mut s = bar_and_plate([80.0, 18.0, 0.0], 20.0, SIDE);
    run(&mut s, "assembly.clash_review.save_check", json!({}));
    let review = |s: &mut Session| run(s, "inspect.clearance", json!({"review": true}))["review"].clone();
    assert_eq!(review(&mut s)["counts"]["open"], json!(1));
    let half = Aabb3 { min: Vec3::ZERO, max: Vec3::new(50.0, 20.0, 20.0) };
    OUTLINED.with_borrow_mut(|outlined| *outlined = vec![("A".to_string(), half)]);
    let r = review(&mut s);
    OUTLINED.with_borrow_mut(Vec::clear);
    assert_eq!((&r["counts"]["fixed"], &r["counts"]["not_checked"]), (&json!(0), &json!(1)), "{r}");
    assert!(r["not_checked"][0]["why"].as_str().is_some_and(|w| w.contains("box")), "{r}");
}

/// A body that could not be measured is no answer about its pairs: the review and Save check fail
/// with the reason and the saved findings stay, instead of a clash that quietly left the list.
#[test]
fn a_review_whose_worker_fails_says_so() {
    let mut s = bar_and_plate([80.0, 18.0, 0.0], 20.0, SIDE);
    run(&mut s, "assembly.clash_review.save_check", json!({}));
    let kept = s.doc.assembly.clash_review.clone();
    LOST.set(true);
    let (review, save) =
        (s.execute("inspect.clearance", &json!({"review": true})), s.execute("assembly.clash_review.save_check", &json!({"min_volume": 1})));
    LOST.set(false);
    for reply in [review, save] {
        let e = reply.expect_err("a body was not measured").to_string();
        assert!(e.contains("mesh worker failed"), "{e}");
    }
    assert_eq!(s.doc.assembly.clash_review, kept);
    assert_eq!(run(&mut s, "inspect.clearance", json!({"review": true}))["review"]["counts"]["open"], json!(1));
}
