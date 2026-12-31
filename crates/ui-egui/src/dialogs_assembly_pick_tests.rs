//! `placed_geometry_pick` walks the design's placements once, not once per body.
//! `old_placed_geometry_pick` is the previous implementation, kept as the reference.

use super::*;
use serde_json::json;

/// The previous `placed_geometry_pick`: `placement_of_body` asked of every world body.
fn old_placed_geometry_pick(s: &Session, o: &JointOrigin, pick: Vec3, face: Option<&str>, edge: Option<&str>) -> Option<Sel> {
    let path = origin_placement(s, o)?;
    let (_, at) = s.doc.path_placement(&path)?;
    let p = solidcraft_engine::doc::apply_point(&at, pick);
    let st = crate::open_meshing::session_world(s);
    let own: Vec<&solidcraft_engine::doc::ModelBody> = st.bodies.iter().filter(|b| placement_of_body(s, &b.name).as_ref() == Some(&path)).collect();
    let named = match (face, edge) {
        (Some(name), _) => own.iter().filter_map(|b| named_face(b, name, p)).min_by(|a, b| a.0.total_cmp(&b.0)),
        (None, Some(name)) => own.iter().filter_map(|b| named_edge(b, name, p)).min_by(|a, b| a.0.total_cmp(&b.0)),
        (None, None) => None,
    };
    named.map(|(_, sel)| sel).or_else(|| nearest_pick(&own, p, matches!(o.snap, Snap::Edge { .. })))
}

fn walks() -> usize {
    FRAME_WALKS.with(|c| c.get())
}

/// A root box, then `n` grounded-free components `C0..` of one 20 mm box each, 30 mm apart.
fn many_boxes(n: usize) -> Session {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length":20,"width":20,"height":10,"corner":[-60,0,0]})).unwrap();
    for i in 0..n {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":format!("C{i}")})).unwrap();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":10,"corner":[i as i32 * 30, 0, 0]})).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    s
}

fn origin(s: &Session, name: Option<&str>, snap: Snap) -> JointOrigin {
    let occurrence = name.map_or(0, |n| s.doc.occurrence_of(s.doc.find_component(n).unwrap()).unwrap().id);
    JointOrigin { occurrence, inside: Vec::new(), published: None, snap }
}

fn face_snap(pick: Vec3) -> Snap {
    Snap::FaceCenter { pick, face: None, x: None, mesh_centre: false }
}

fn edge_snap(pick: Vec3) -> Snap {
    Snap::Edge { pick, edge: None, face: None, corner: None, axis: None }
}

#[test]
fn placed_geometry_pick_matches_the_per_body_reference() {
    let s = many_boxes(12);
    let st = crate::open_meshing::session_world(&s);
    let face_name = solidcraft_engine::doc::naming::face_names(&st.bodies[1]).first().cloned().unwrap_or_default();
    let edge_name = solidcraft_engine::doc::naming::edge_names(&st.bodies[1]).first().cloned().unwrap_or_default();
    let mut compared = 0;
    // The root design (occurrence 0), then every component.
    for who in std::iter::once(None).chain((0..12).map(Some)) {
        let name = who.map(|i| format!("C{i}"));
        for pick in [
            Vec3::new(10.0, 10.0, 10.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1e3, -1e3, 5.0),
            Vec3::new(f64::NAN, 0.0, 0.0),
            Vec3::new(f64::INFINITY, 0.0, 0.0),
        ] {
            for (snap, face, edge) in [
                (face_snap(pick), None, None),
                (edge_snap(pick), None, None),
                (face_snap(pick), Some(face_name.as_str()), None),
                (face_snap(pick), Some("no such face"), None),
                (edge_snap(pick), None, Some(edge_name.as_str())),
                (edge_snap(pick), None, Some("no such edge")),
            ] {
                let o = origin(&s, name.as_deref(), snap);
                let new = placed_geometry_pick(&s, &o, pick, face, edge);
                let old = old_placed_geometry_pick(&s, &o, pick, face, edge);
                assert_eq!(format!("{new:?}"), format!("{old:?}"), "{name:?} {pick:?} {face:?} {edge:?}");
                compared += 1;
            }
        }
    }
    assert_eq!(compared, 13 * 5 * 6);
}

#[test]
fn bodies_placed_at_matches_placement_of_body_for_every_path() {
    let s = many_boxes(8);
    let st = crate::open_meshing::session_world(&s);
    let mut paths: Vec<Vec<u64>> = vec![Vec::new(), vec![u64::MAX]];
    paths.extend(s.doc.occurrences.iter().map(|o| vec![o.id]));
    for path in &paths {
        let old: Vec<&str> = st.bodies.iter().filter(|b| placement_of_body(&s, &b.name).as_ref() == Some(path)).map(|b| b.name.as_str()).collect();
        let new: Vec<&str> = bodies_placed_at(&s, &st, path).into_iter().map(|b| b.name.as_str()).collect();
        assert_eq!(new, old, "{path:?}");
    }
}

/// A root box; a sub-assembly `Asm` with a box of its own and a part `Part` in it; the part
/// copied inside `Asm`, then `Asm` copied on top of itself and 60 mm along Y. The copies share
/// the part's own occurrence, so the world names tell the instances apart.
fn copied_assembly() -> Session {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length":20,"width":20,"height":10,"corner":[-60,0,0]})).unwrap();
    let asm = s.execute("component.create", &json!({"name":"Asm","activate":true})).unwrap()["occurrence"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[0,30,0]})).unwrap();
    let part = s.execute("component.create", &json!({"name":"Part","parent":"Asm","activate":true})).unwrap()["occurrence"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    s.execute("occurrence.copy", &json!({"occurrence":part,"translate":[30,0,0]})).unwrap();
    s.execute("occurrence.copy", &json!({"occurrence":asm})).unwrap();
    s.execute("occurrence.copy", &json!({"occurrence":asm,"translate":[0,60,0]})).unwrap();
    s
}

#[test]
fn copies_of_a_sub_assembly_pick_as_before() {
    let s = copied_assembly();
    let ids: Vec<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    assert!(ids.len() >= 5, "{ids:?}");
    // Every occurrence on its own, then every occurrence inside every other (most are not a
    // placement: both then find none).
    let mut origins: Vec<(u64, Vec<u64>)> = vec![(0, Vec::new())];
    origins.extend(ids.iter().map(|&o| (o, Vec::new())));
    origins.extend(ids.iter().flat_map(|&o| ids.iter().map(move |&i| (o, vec![i]))));
    let mut found = 0;
    for (occurrence, inside) in &origins {
        for pick in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(5.0, 35.0, 10.0), Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(1e300, 0.0, 0.0)] {
            for snap in [face_snap(pick), edge_snap(pick)] {
                let o = JointOrigin { occurrence: *occurrence, inside: inside.clone(), published: None, snap };
                let new = placed_geometry_pick(&s, &o, pick, None, None);
                let old = old_placed_geometry_pick(&s, &o, pick, None, None);
                assert_eq!(format!("{new:?}"), format!("{old:?}"), "{occurrence} {inside:?} {pick:?}");
                found += usize::from(!inside.is_empty() && old.is_some());
            }
        }
    }
    assert!(found > 0, "a part picked inside a copy of the sub-assembly");

    // Every placement a body is at, nested copies included.
    let st = crate::open_meshing::session_world(&s);
    let mut paths: Vec<Vec<u64>> = vec![Vec::new()];
    for (_, _, _, path, _) in s.doc.body_frames_with_source(&s.model.state()) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    assert!(paths.iter().any(|p| p.len() == 2), "{paths:?}");
    for path in &paths {
        let old: Vec<&str> = st.bodies.iter().filter(|b| placement_of_body(&s, &b.name).as_ref() == Some(path)).map(|b| b.name.as_str()).collect();
        let new: Vec<&str> = bodies_placed_at(&s, &st, path).into_iter().map(|b| b.name.as_str()).collect();
        assert_eq!(new, old, "{path:?}");
    }
}

/// [`placement_of_body`] asked of the world `st` rather than the session's: the same code, so
/// a world with bodies that share a name, or a name no placement has, can be tried.
fn old_placement(s: &Session, st: &solidcraft_engine::doc::ModelState, body: &str) -> Option<Vec<u64>> {
    let b = st.body(body)?;
    if s.doc.model_body_component(b) == 0 {
        return Some(Vec::new());
    }
    let model = s.model.state();
    let (_, _, _, path, _) = s.doc.body_frames_with_source(&model).into_iter().find(|(world, ..)| world == body)?;
    (!path.is_empty()).then_some(path)
}

#[test]
fn bodies_sharing_a_name_follow_the_first_of_them() {
    let s = copied_assembly();
    let mut st = (*crate::open_meshing::session_world(&s)).clone();
    let root = st.bodies.iter().find(|b| s.doc.model_body_component(b) == 0).unwrap().clone();
    let part = st.bodies.iter().find(|b| s.doc.model_body_component(b) != 0).unwrap().clone();
    // A part body under a root body's name, a root body under a part body's name, a part body
    // again, and a part body no placement names.
    for (from, name) in [(&part, &root.name), (&root, &part.name), (&part, &part.name), (&part, &"Ghost".to_string())] {
        let mut b = from.clone();
        b.name.clone_from(name);
        st.bodies.push(b);
    }
    let mut paths: Vec<Vec<u64>> = vec![Vec::new(), vec![u64::MAX]];
    for (_, _, _, path, _) in s.doc.body_frames_with_source(&s.model.state()) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let part_path = old_placement(&s, &st, &part.name).unwrap();
    assert!(!part_path.is_empty());
    for path in &paths {
        let old: Vec<&str> = st.bodies.iter().filter(|b| old_placement(&s, &st, &b.name).as_ref() == Some(path)).map(|b| b.name.as_str()).collect();
        let new: Vec<&str> = bodies_placed_at(&s, &st, path).into_iter().map(|b| b.name.as_str()).collect();
        assert_eq!(new, old, "{path:?}");
        // The first body of a name decides for every body of that name, whatever its own owner.
        let count = |name: &str| new.iter().filter(|&&n| n == name).count();
        if path.is_empty() {
            assert_eq!(count(root.name.as_str()), 2, "{new:?}");
        }
        if *path == part_path {
            assert_eq!(count(part.name.as_str()), 3, "{new:?}");
        }
        assert_eq!(count("Ghost"), 0);
    }
}

#[test]
fn the_placements_are_walked_once_not_once_per_body() {
    let n = 40;
    let s = many_boxes(n);
    let o = origin(&s, Some("C7"), face_snap(Vec3::new(10.0, 10.0, 10.0)));
    let pick = Vec3::new(10.0, 10.0, 10.0);
    FRAME_WALKS.with(|c| c.set(0));
    let old = old_placed_geometry_pick(&s, &o, pick, None, None);
    let before = walks();
    FRAME_WALKS.with(|c| c.set(0));
    let new = placed_geometry_pick(&s, &o, pick, None, None);
    let after = walks();
    assert_eq!(format!("{old:?}"), format!("{new:?}"));
    assert!(old.is_some());
    assert_eq!(after, 1, "one walk");
    assert!(before >= n, "the reference walks once per component body: {before}");
    assert!(before >= 30 * after, "{before} walks before, {after} after");
}

/// Prints the counts of the table in the ticket: `cargo test -p solidcraft-ui-egui --lib
/// placed_geometry_pick_bench -- --ignored --nocapture`.
#[test]
#[ignore = "a measure, not a check"]
fn placed_geometry_pick_bench() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for n in [100usize, 400] {
        let s = many_boxes(n);
        let o = origin(&s, Some("C1"), face_snap(Vec3::new(10.0, 10.0, 10.0)));
        let pick = Vec3::new(40.0, 10.0, 10.0);
        FRAME_WALKS.with(|c| c.set(0));
        let old = old_placed_geometry_pick(&s, &o, pick, None, None);
        let before = walks();
        FRAME_WALKS.with(|c| c.set(0));
        let new = placed_geometry_pick(&s, &o, pick, None, None);
        let after = walks();
        assert_eq!(format!("{old:?}"), format!("{new:?}"));
        // Each walk visits every placed body.
        println!("| pick, {n} bodies: placement walks | {before} | {after} | {}x |", before / after.max(1));
        println!("| pick, {n} bodies: bodies visited | {} | {} | {}x |", before * (n + 1), after * (n + 1), before / after.max(1));
    }
}
