//! An STL export with a chord coarse next to the gap between two edges of one face ends, here
//! by naming the face it cannot mesh (#29441): the tessellator read every node of an edge for
//! every node of a face, over and over, and the export did not finish.

use super::*;
use solidcraft_derive::json;

#[test]
fn a_coarse_chord_export_ends() {
    let mut s = Session::default();
    let script = include_str!("../../../../examples/regressions/loft_join_carved_top_on_slab.json");
    s.run_script(&serde_json::from_str(script).unwrap()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("top.stl");
    let out = s.execute("file.export_stl", &json!({"path": path.to_str().unwrap(), "chord": 7.0}));
    if let Err(e) = out {
        assert!(e.to_string().contains("face 0"), "{e}");
    }
}
