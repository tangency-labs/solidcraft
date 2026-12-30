//! Measured patches, their original rows and the lifetime of a saved scan mesh.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::{Session, doc, io, kernel};

fn tiles() -> String {
    (2..=6).chain(18..=22).flat_map(|x| (2..=6).map(move |y| format!("{x} {y} 10\n"))).collect()
}

fn scan(points: &str) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tiles.xyz");
    std::fs::write(&path, points).unwrap();
    let mut s = crate::session();
    s.execute("pointcloud.insert", &json!({"path":path, "name":"Tiles"})).unwrap();
    (dir, s)
}

fn request() -> Value {
    json!({"cloud":"Tiles", "direction":[0,0,1], "max_edge":1.5, "body_name":"Measured"})
}

#[test]
fn preview_and_save_keep_two_open_tiles_and_their_source() {
    let (dir, mut s) = scan(&tiles());
    let mut p = request();
    p["preview"] = json!(true);
    let initial = s.doc.clone();
    let r = s.execute("scan.mesh", &p).unwrap();
    assert_eq!(initial, s.doc);
    assert_eq!(r["patches"], 2);
    assert_eq!(r["triangles"], 64);
    assert_eq!(r["discarded"], 8);
    assert_eq!(r["unused"], 0);
    for patch in r["patch_details"].as_array().unwrap() {
        assert_eq!(patch["area_mm2"], 16.0);
        assert_eq!(patch["triangles"], 32);
        assert_eq!(patch["boundaries"][0].as_array().unwrap().len(), 16);
    }
    p["max_edge"] = json!(1.4);
    let empty = s.execute("scan.mesh", &p).unwrap();
    assert_eq!(empty["unused"], 50);
    assert_eq!(empty["discarded"], 72);
    p["preview"] = json!(false);
    assert!(s.execute("scan.mesh", &p).is_err());
    assert_eq!(initial, s.doc);
    p["max_edge"] = json!(1.5);
    p["expected_digest"] = r["source"]["digest"].clone();
    let applied = s.execute("scan.mesh", &p).unwrap();
    assert_eq!(applied["body"], "Measured");
    assert!(s.model.is_current(&s.doc));
    assert_eq!(s.doc.point_clouds, initial.point_clouds);
    let query = json!({"feature":applied["feature"]});
    let source = s.execute("scan.mesh_source", &query).unwrap();
    assert_eq!(source["stale"], false);
    assert_eq!(source["source"], r["source"]);
    let id = applied["feature"].as_u64().unwrap();
    let saved = s.doc.clone();
    let doc::FeatureKind::MeshImport { meshes, .. } = &saved.feature(id).unwrap().kind else { panic!("no embedded mesh") };
    let mesh = &meshes[0];
    assert_eq!(mesh.triangles.len(), 64 * 3);
    for (i, xyz) in mesh.positions.chunks_exact(3).enumerate() {
        let row = source["vertex_rows"][i].as_u64().unwrap() as usize;
        let point = saved.point_clouds[0].world_point(row).unwrap();
        assert_eq!(xyz, [point.x, point.y, point.z]);
    }
    for t in mesh.triangles.chunks_exact(3) {
        let left = |i: u32| mesh.positions[3 * i as usize] <= 6.0;
        assert!(t.iter().all(|&i| left(i) == left(t[0])));
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.model.state().bodies.is_empty());
    assert_eq!(s.doc.point_clouds, initial.point_clouds);
    s.execute("edit.redo", &json!({})).unwrap();
    std::fs::write(dir.path().join("tiles.xyz"), tiles().replace("2 2 10\n", "2 2 12\n")).unwrap();
    s.execute("pointcloud.reload", &json!({"cloud":"Tiles"})).unwrap();
    assert_eq!(s.execute("scan.mesh_source", &query).unwrap()["stale"], true);
    assert!(s.execute("scan.mesh", &p).is_err());
    drop(dir);
    let bytes = io::write_design_container(&s.doc).unwrap();
    let mut reopened = crate::session_new(io::read_design(&bytes).unwrap());
    assert_eq!(reopened.doc.feature(id).unwrap().kind, saved.feature(id).unwrap().kind);
    assert_eq!(reopened.execute("scan.mesh_source", &query).unwrap()["stale"], true);
    reopened.execute("pointcloud.delete", &json!({"cloud":"Tiles"})).unwrap();
    assert_eq!(reopened.execute("scan.mesh_source", &query).unwrap()["missing"], true);
    assert!(reopened.model.state().body("Measured").unwrap().body.is_mesh());
}

#[test]
fn region_reports_original_rows_and_refuses_ambiguous_heights() {
    let (_dir, mut s) = scan("10 10 0\n0 0 0\n1 0 0\n0 1 0\n0 0 0\n0 0 2\n");
    let mut p = request();
    p["rows"] = json!([4, 3, 2, 1]);
    let r = s.execute("scan.mesh", &p).unwrap();
    assert_eq!(r["duplicate_rows"], json!([4]));
    assert_eq!(r["unused_rows"], json!([4]));
    assert_eq!(r["triangles"], 1);
    let before = s.doc.clone();
    p["rows"] = json!([1, 2, 3, 5]);
    let error = s.execute("scan.mesh", &p).unwrap_err().to_string();
    assert!(error.contains("rows 1 and 5") || error.contains("rows 5 and 1"), "{error}");
    for rows in [json!([1, 2, 2]), json!([1, 2, 6]), json!([])] {
        p["rows"] = rows;
        assert!(s.execute("scan.mesh", &p).is_err());
    }
    assert_eq!(before, s.doc);
}

#[test]
fn cancelling_after_triangulation_keeps_no_partial_mesh() {
    use std::sync::atomic::{AtomicBool, Ordering};
    #[derive(Default)]
    struct Cancel(AtomicBool);
    impl kernel::watch::Watch for Cancel {
        fn cancelled(&self) -> bool {
            self.0.load(Ordering::Relaxed)
        }
        fn progress(&self, stage: &'static str, done: usize, total: usize) {
            if stage == "Meshing height samples" && done == total {
                self.0.store(true, Ordering::Relaxed);
            }
        }
    }
    let (_dir, mut s) = scan(&tiles());
    let initial = s.doc.clone();
    let stop = Arc::new(Cancel::default());
    let result = kernel::watch::watching(stop.clone(), || s.execute("scan.mesh", &request()));
    assert!(stop.0.load(Ordering::Relaxed));
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    assert_eq!(initial, s.doc);
}
