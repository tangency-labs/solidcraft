//! Tests for `inspect.fastener_rationalize`: the SKUs of the placed library screws, and the rare
//! ones a longer screw of a common SKU can replace. The expected values are derived by hand from
//! each fixture's geometry.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 120 x 30 x 10 plate with seven Ø6.4 holes through it, one every 15 mm from x = 10: a point on
/// each hole's rim at the top face.
fn plate(s: &mut Session) -> Vec<Value> {
    run(s, "solid.box", json!({"length": 120, "width": 30, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    (0..7)
        .map(|i| {
            let x = 10.0 + 15.0 * f64::from(i);
            run(s, "solid.hole", json!({"position": [x, 15, 10], "diameter": 6.4, "depth": 10}));
            json!([x + 3.2, 15, 10])
        })
        .collect()
}

/// A 40 x 30 x `height` block beside the plate with a Ø6.4 hole `depth` deep from its top face.
fn block(s: &mut Session, height: f64, depth: f64) -> Value {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": height, "corner": [0, 50, 0], "operation": "new", "body_name": "Block"}));
    run(s, "solid.hole", json!({"position": [20, 65, height], "diameter": 6.4, "depth": depth}));
    json!([23.2, 65, height])
}

fn screws(s: &mut Session, length: u32, at: Value) {
    run(s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": length, "at": at}));
}

fn candidates(r: &Value) -> Vec<&Value> {
    r["consolidation_candidates"].as_array().map(|c| c.iter().collect()).unwrap_or_default()
}

#[test]
fn an_empty_design_has_no_skus() {
    let r = run(&mut crate::session(), "inspect.fastener_rationalize", json!({}));
    assert_eq!((r["total_fasteners"].as_u64(), r["unique_skus"].as_u64(), r["potential_sku_reduction"].as_u64()), (Some(0), Some(0), Some(0)), "{r}");
    assert_eq!((r["skus"].as_array().map(Vec::len), candidates(&r).len()), (Some(0), 0), "{r}");
}

/// Six M6x20 and one M6x16 through a plate: the 4 mm the 20 mm screw adds is in free space below
/// it, so the rare SKU folds into the common one.
#[test]
fn a_rare_length_folds_into_the_common_one_through_a_hole() {
    let mut s = crate::session();
    let rims = plate(&mut s);
    screws(&mut s, 20, json!(rims[..6]));
    screws(&mut s, 16, rims[6].clone());
    let r = run(&mut s, "inspect.fastener_rationalize", json!({}));
    assert_eq!((r["total_fasteners"].as_u64(), r["unique_skus"].as_u64()), (Some(7), Some(2)), "{r}");
    let skus = r["skus"].as_array().cloned().unwrap_or_default();
    let counts: Vec<(f64, u64, usize)> = skus
        .iter()
        .map(|k| (k["length"].as_f64().unwrap_or(0.0), k["count"].as_u64().unwrap_or(0), k["occurrences"].as_array().map_or(0, Vec::len)))
        .collect();
    assert_eq!(counts, [(16.0, 1, 1), (20.0, 6, 6)], "{r}");
    assert!(skus.iter().all(|k| k["family"] == "socket_head_cap_screw" && k["size"] == "M6" && k["thread"] == "cosmetic"), "{r}");
    let found = candidates(&r);
    assert_eq!(found.len(), 1, "{r}");
    let c = found[0];
    assert_eq!((c["from_sku"].as_str(), c["to_sku"].as_str()), (Some("socket_head_cap_screw M6x16"), Some("socket_head_cap_screw M6x20")), "{r}");
    assert_eq!(
        (c["delta_length_mm"].as_f64(), c["safe_verified"].as_bool(), c["affected_occurrences"].as_array().map(Vec::len)),
        (Some(4.0), Some(true), Some(1)),
        "{r}"
    );
    assert_eq!(c["affected_occurrences"], skus[0]["occurrences"], "{r}");
    assert_eq!(r["potential_sku_reduction"].as_u64(), Some(1), "{r}");
    // A reach shorter than the 4 mm, and a SKU with more fasteners than the rare limit, propose nothing.
    assert!(candidates(&run(&mut s, "inspect.fastener_rationalize", json!({"max_extension_mm": 3}))).is_empty());
    let none = run(&mut s, "inspect.fastener_rationalize", json!({"max_orphan_count": 0}));
    assert!(candidates(&none).is_empty() && none["potential_sku_reduction"] == 0, "{none}");
    assert!(s.execute("inspect.fastener_rationalize", &json!({"max_orphan_count": -1})).is_err());
    assert!(s.execute("inspect.fastener_rationalize", &json!({"max_extension_mm": 2000})).is_err());
}

/// The rare M6x16 sits in a blind hole 18 mm deep: the 20 mm screw would pass its floor, so no
/// consolidation is proposed. In a hole 25 mm deep it fits and is.
#[test]
fn a_blind_hole_floor_blocks_the_longer_screw() {
    let mut base = crate::session();
    let rims = plate(&mut base);
    screws(&mut base, 20, json!(rims[..6]));
    crate::run_parallel(2, |i| {
        let mut s = base.scratch();
        if i == 0 {
            let rim = block(&mut s, 30.0, 18.0);
            screws(&mut s, 16, rim);
            let r = run(&mut s, "inspect.fastener_rationalize", json!({}));
            assert_eq!(r["unique_skus"].as_u64(), Some(2), "{r}");
            assert!(candidates(&r).is_empty() && r["potential_sku_reduction"] == 0, "{r}");
        } else {
            let rim = block(&mut s, 30.0, 25.0);
            screws(&mut s, 16, rim);
            let r = run(&mut s, "inspect.fastener_rationalize", json!({}));
            let found = candidates(&r);
            assert_eq!((found.len(), found.first().and_then(|c| c["safe_verified"].as_bool())), (1, Some(true)), "{r}");
            assert_eq!(r["potential_sku_reduction"].as_u64(), Some(1), "{r}");
        }
    });
}

/// An imported mesh far beside the plate is a body without holes: the rare M6x16 still folds into the
/// common length through the plate's own hole, as in a design without the mesh.
#[test]
fn an_imported_mesh_in_the_design_does_not_stop_the_fold() {
    let mut s = crate::tests::mesh_convert::imported_box();
    let aside = solidcraft_doc::rigid(cad_values::Vec3::new(500.0, 0.0, 0.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert("Mesh".to_string(), aside);
    s.refresh();
    let rims = plate(&mut s);
    screws(&mut s, 20, json!(rims[..6]));
    screws(&mut s, 16, rims[6].clone());
    let r = run(&mut s, "inspect.fastener_rationalize", json!({}));
    let found = candidates(&r);
    assert_eq!((found.len(), found.first().and_then(|c| c["safe_verified"].as_bool())), (1, Some(true)), "{r}");
}

/// The rare M6x16 sits in a 20 mm block tapped M6 right through (a Ø5 bore, narrower than the
/// screw): the 20 mm screw's extra 4 mm ends exactly at the bore's exit, inside the bore, so no
/// body or radial sample beyond it is asked for and the fold is safe.
#[test]
fn an_extension_inside_a_tapped_through_bore_is_safe() {
    let mut s = crate::session();
    let rims = plate(&mut s);
    screws(&mut s, 20, json!(rims[..6]));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 50, 0], "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [20, 65, 20], "thread": "M6"}));
    screws(&mut s, 16, json!([22.5, 65, 20]));
    let r = run(&mut s, "inspect.fastener_rationalize", json!({}));
    let found = candidates(&r);
    assert_eq!((found.len(), found.first().and_then(|c| c["safe_verified"].as_bool())), (1, Some(true)), "{r}");
}
