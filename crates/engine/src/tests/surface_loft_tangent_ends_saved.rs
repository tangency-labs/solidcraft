use super::*;

/// The middle of body `name`'s box.
fn middle(s: &mut Session, name: &str) -> Vec3 {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    let end = |end: &str, i: usize| m["bodies"][0]["bbox"][end][i].as_f64().unwrap();
    let at = |i: usize| (end("min", i) + end("max", i)) / 2.0;
    Vec3::new(at(0), at(1), at(2))
}

fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The loft's second end passes through its section only: its wall is then named after its section
/// curve, so `T`, saved on `F3:face:0`, finds it again. What the plane says, if anything.
fn second_end_to_position(s: &mut Session) -> Option<String> {
    run(s, "timeline.edit", json!({"feature": 3, "set": {"continuity": ["g1", "g0"]}}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{failed:?}");
    s.model.results.iter().find(|r| r.id == 4).and_then(|r| r.warning.clone())
}

/// #22855: SolidCraft 0.50.0 saved these designs: circles A (radius 3.6, 5, 5) and B (15.44, 9, 9),
/// lofted as a surface with both ends tangent, a plane `T` tangent to the wall at a point of A, and
/// a peg 1 high on `T`. B is 36.67 above A, 20 below it, and 20 above and 7 beside it. The wall
/// faced from A to B crossed with A's direction: into the loft upwards (the peg's middle 3.1 from
/// the axis in the first), out of it downwards. Today's wall faces out of all three. The blend through
/// sampled points leaned a little in the third, so its peg moves by 0.08 onto today's upright wall; on
/// the other side it would be 1 away.
#[test]
fn what_stands_on_a_tangent_plane_saved_by_0_50_0_stays_on_its_side_of_the_loft_wall() {
    for (file, from, to) in [
        ("surface-loft-tangent-ends-0.50.0.sc", 3.6, Vec3::new(3.1, 0.0, 0.0)),
        ("surface-loft-tangent-ends-down-0.50.0.sc", 5.0, Vec3::new(5.5, 0.0, 0.0)),
        ("surface-loft-tangent-ends-beside-0.50.0.sc", 5.0, Vec3::new(-1.86727, 4.09491, -0.07432)),
    ] {
        let mut s = opened(file);
        let saved = middle(&mut s, "Peg");
        assert!(saved.dist(to) < 0.02, "{file}: saved at {saved:?}, {from} is the wall");
        let said = second_end_to_position(&mut s);
        let now = middle(&mut s, "Peg");
        assert!(now.dist(saved) < 0.1, "{file}: the peg moved from {saved:?} to {now:?}");
        assert_eq!(said, None, "{file}: its side is known");
    }
}

/// #22855: the same for a plane tangent at a point. SolidCraft 0.72.1 opened the first design above,
/// whose wall it kept as 0.50.0 had it, and saved it with such a plane and a second peg, `Far`, on it.
#[test]
fn what_stands_on_a_plane_through_a_point_of_the_saved_loft_wall_stays_on_its_side() {
    let mut s = opened("surface-loft-tangent-ends-point-plane-0.72.1.sc");
    let saved = [middle(&mut s, "Peg"), middle(&mut s, "Far")];
    assert!(saved.iter().all(|p| p.dist(Vec3::new(3.1, 0.0, 0.0)) < 0.02), "saved inside: {saved:?}");
    second_end_to_position(&mut s);
    let now = [middle(&mut s, "Peg"), middle(&mut s, "Far")];
    assert!(now.iter().zip(&saved).all(|(now, saved)| now.dist(*saved) < 0.02), "moved from {saved:?} to {now:?}");
}

/// Where the side the wall faced can't be worked out, the plane says so: a loft saved before
/// `faced` may have had walls of the older plain loft.
#[test]
fn a_tangent_plane_says_when_the_side_its_saved_wall_faced_is_not_known() {
    let mut s = opened("surface-loft-tangent-ends-0.50.0.sc");
    let mut found = false;
    for f in &mut s.doc_mut().features {
        if let solidcraft_doc::FeatureKind::SurfaceLoft { faced, .. } = &mut f.kind {
            (*faced, found) = (false, true);
        }
    }
    assert!(found);
    let said = second_end_to_position(&mut s).expect("the plane says so");
    assert!(said.contains("the plane may face the other way"), "{said}");
}

/// A Reverse Normal turned the saved wall as it turns today's. Between the loft and the plane it takes
/// what stands on the plane out of the loft; after the plane it changes nothing. Either way the plane
/// keeps that side when the loft's end is changed, and needs no word.
#[test]
fn a_tangent_plane_keeps_its_side_on_a_loft_wall_turned_by_reverse_normal() {
    for (before_the_plane, to) in [(true, 4.1), (false, 3.1)] {
        let mut s = opened("surface-loft-tangent-ends-0.50.0.sc");
        run(&mut s, "surface.reverse_normal", json!({"body": "Sheet", "name": "Turned"}));
        if before_the_plane {
            run(&mut s, "timeline.reorder", json!({"feature": "Turned", "before": "T"}));
        }
        let to = Vec3::new(to, 0.0, 0.0);
        let saved = middle(&mut s, "Peg");
        assert!(saved.dist(to) < 0.02, "before the plane {before_the_plane}: saved at {saved:?}");
        let said = second_end_to_position(&mut s);
        let now = middle(&mut s, "Peg");
        assert!(now.dist(to) < 0.02, "before the plane {before_the_plane}: now at {now:?}");
        assert_eq!(said, None, "before the plane {before_the_plane}");
    }
}

/// Radius 5 to 30 over a height of 10: with only its second end tangent, the wall starts off behind
/// the first circle's plane, so it is faced the other way than the way to the second circle tells.
/// The plane then says that it doesn't know the side.
#[test]
fn a_tangent_plane_says_when_a_flat_wide_loft_does_not_tell_its_side() {
    for (radius, height, known) in [(30, 10, false), (30, 60, true)] {
        let mut s = Session::default();
        for (name, z, r) in [("A", 0, 5), ("B", height, radius)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let sections = ["A", "B"].map(|sketch| json!({"sketch": sketch, "profiles": [0]}));
        run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Sheet", "continuity": ["g0", "g1"]}));
        let face = json!({"type": "face", "at": [radius, 0, height], "name": "F3:face:0"});
        run(&mut s, "construct.plane.tangent", json!({"face": face, "name": "T"}));
        let said = s.model.results.iter().find(|r| r.name == "T").and_then(|r| r.warning.clone()).unwrap_or_default();
        assert_eq!(said.contains("the plane may face the other way"), !known, "{radius} over {height}: {said}");
    }
}
