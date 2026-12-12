// Helpers of cmd/urdf_tests.rs, in a file of their own because two test builds use them: the
// library's (urdf_tests.rs includes this file) and the integration binary's, where
// tests/unit/cmd/sdf_tests.rs builds its assembly with them (tests/unit/cmd/mod.rs includes it as
// `cmd::file::urdf_tests`). Paths are written out in full, so the file needs no `use` lines.

pub(super) fn run(s: &mut crate::Session, id: &str, p: serde_json::Value) -> serde_json::Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

pub(super) fn occ(s: &crate::Session, component: &str) -> u64 {
    let c = s.doc.find_component(component).unwrap_or(0);
    s.doc.occurrence_of(c).map(|o| o.id).unwrap_or(0)
}

pub(super) fn ground(s: &mut crate::Session, component: &str, grounded: bool) {
    let o = occ(s, component);
    run(s, "occurrence.ground", solidcraft_derive::json!({"occurrence": o, "grounded": grounded}));
}

/// A hinge leaf: a 40 x 30 x 3 plate and an r4 knuckle along X at y = 33, z = 4.
pub(super) fn leaf(s: &mut crate::Session, name: &str) {
    run(s, "component.activate", solidcraft_derive::json!({"component": "root"}));
    run(s, "component.create", solidcraft_derive::json!({"name": name}));
    run(s, "solid.box", solidcraft_derive::json!({"length": 40, "width": 30, "height": 3, "corner": [0, 0, 0]}));
    run(s, "solid.cylinder", solidcraft_derive::json!({"base": [0, 33, 4], "axis": [1, 0, 0], "radius": 4, "height": 40, "operation": "new"}));
}

/// LeafA (grounded) and LeafB on a revolute joint "Hinge" without limits.
pub(super) fn hinge() -> crate::Session {
    let mut s = crate::Session::default();
    leaf(&mut s, "LeafA");
    leaf(&mut s, "LeafB");
    ground(&mut s, "LeafA", true);
    run(
        &mut s,
        "joint.create",
        solidcraft_derive::json!({"type": "revolute", "a": {"occurrence": "LeafA", "circle": [1, 37, 4]}, "b": {"occurrence": "LeafB", "circle": [1, 37, 4]}, "flip": true, "name": "Hinge"}),
    );
    s
}

/// 10 mm cubes in components A (grounded, at the origin) and B (at x = 20).
pub(super) fn two_cubes() -> crate::Session {
    let mut s = crate::Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", solidcraft_derive::json!({"component": "root"}));
        run(&mut s, "component.create", solidcraft_derive::json!({"name": name}));
        run(&mut s, "solid.box", solidcraft_derive::json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    ground(&mut s, "A", true);
    s
}

/// B's bottom face on A's top face.
pub(super) fn joint(s: &mut crate::Session, kind: &str, name: &str, limits: serde_json::Value) {
    run(
        s,
        "joint.create",
        solidcraft_derive::json!({"type": kind, "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "limits": limits, "name": name}),
    );
}

fn package(s: &crate::Session) -> solidcraft_io::urdf::UrdfPackage {
    match solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &solidcraft_io::urdf::UrdfOptions::default()) {
        Ok(p) => p,
        Err(e) => panic!("urdf: {e}"),
    }
}

fn close(a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9)
}

/// Every placement's link, composed at the design's current joint values, sits where SolidCraft
/// places it.
pub(super) fn assert_fk(m: &solidcraft_io::urdf::UrdfModel, s: &crate::Session, what: &str) {
    let vals = solidcraft_doc::joints::joint_values(&s.doc.assembly);
    let frames = m.link_frames(|j| j.source.and_then(|(id, k)| vals.get(&id)?.get(k).copied()).unwrap_or(0.0));
    let placements = s.doc.placements();
    let mut seen = 0;
    for (l, f) in m.links.iter().zip(&frames) {
        if l.path.is_empty() {
            continue;
        }
        let Some((_, _, want)) = placements.iter().find(|p| p.1 == l.path) else { panic!("{what}: {} has no placement", l.name) };
        let got = solidcraft_doc::mat_mul(f, &l.mesh_origin);
        assert!(close(&got, want), "{what}: {} at {got:?}, SolidCraft has {want:?}", l.name);
        seen += 1;
    }
    assert_eq!(seen, placements.len() - 1, "{what}: a link per placement");
}
