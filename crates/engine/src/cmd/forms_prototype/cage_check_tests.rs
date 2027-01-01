//! The cage check (`form.prototype.cage_check`): where a Form's cage is irregular, read-only.
use crate::Session;
use crate::schema::forms_prototype::CageCheckReply;
use serde_json::json;

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
fn check(s: &mut Session) -> CageCheckReply {
    serde_json::from_value(s.execute("form.prototype.cage_check", &json!({})).unwrap()).unwrap()
}
fn create(primitive: &str, segments: [usize; 3]) -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":primitive,"dimensions":[40,40,40],"segments":segments,"levels":1})).unwrap();
    s
}

#[test]
fn a_box_has_eight_star_points_and_the_check_changes_nothing() {
    let mut s = create("box", [2, 2, 2]);
    // Mirror symmetry changes no count: the check covers the whole Form, both sides.
    s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
    let moved = form(&s).cage.points[0] * 1.2;
    s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[moved.x, moved.y, moved.z]]})).unwrap();
    let (before, revision, undo) = (form(&s).definition(), form(&s).revision, form(&s).inspect()["undo"].clone());
    let found = check(&mut s);
    // The eight corners of a box have three edges, every other point four.
    assert_eq!(found.star_points.len(), 8);
    assert!(found.star_points.iter().all(|star| star.valence == 3 && !star.rim && form(&s).selectable_control(star.vertex)));
    assert!(found.n_gons.is_empty() && found.t_points.is_empty() && found.free_edges.is_empty());
    assert_eq!(found.open_rims, 0);
    assert_eq!(form(&s).definition(), before);
    assert_eq!(form(&s).revision, revision);
    assert_eq!(form(&s).inspect()["undo"], undo);
    assert!(form(&s).symmetry.is_some());

    assert!(s.execute("form.prototype.cage_check", &json!({"all":true})).is_err());
    let mut empty = Session::default();
    assert_eq!(empty.execute("form.prototype.cage_check", &json!({})).unwrap_err().to_string(), "create a Form first");
}

#[test]
fn a_plane_has_its_rim_as_free_edges_which_the_selection_takes() {
    let mut s = create("face", [2, 2, 1]);
    let found = check(&mut s);
    // 2 by 2 faces: 8 rim edges in one rim; corners have two edges, rim points three, the middle
    // four.
    assert_eq!(found.free_edges.len(), 8);
    assert_eq!(found.open_rims, 1);
    assert!(found.star_points.is_empty() && found.n_gons.is_empty() && found.t_points.is_empty());
    let shown: Vec<[usize; 2]> = form(&s).surface.boundaries.iter().map(|(edge, _)| *edge).collect();
    assert!(found.free_edges.iter().all(|edge| shown.contains(edge)), "{:?} in {shown:?}", found.free_edges);
    // Deleting a corner face leaves a rim of eight edges round the other three: its two outer
    // edges go, its two inner ones come.
    s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[0]})).unwrap();
    let found = check(&mut s);
    assert_eq!(found.free_edges.len(), 8);
    // The middle point is on the rim now, with four edges: more than the three of a rim point.
    let stars: Vec<_> = found.star_points.iter().map(|star| (star.valence, star.rim)).collect();
    assert_eq!(stars, [(4, true)]);
}

#[test]
fn a_refined_face_of_a_box_has_a_t_point_on_each_side() {
    let mut s = create("box", [1, 1, 1]);
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    let found = check(&mut s);
    // The split face's middle has four edges; each of its four new side points has three logical
    // edges where the cage the subdivision runs on has four: the side of the unsplit neighbour
    // runs straight through it.
    assert_eq!(found.t_points.len(), 4);
    let logical: std::collections::BTreeSet<usize> = form(&s).logical.faces.iter().flatten().copied().collect();
    assert!(found.t_points.iter().all(|t| logical.contains(t) && form(&s).selectable_control(*t)));
    assert_eq!(found.star_points.len(), 8);
    assert!(found.star_points.iter().all(|star| star.valence == 3));
    assert!(found.n_gons.is_empty() && found.free_edges.is_empty());
}

#[test]
fn a_deleted_face_of_a_refined_plane_leaves_a_rim_and_no_t_point() {
    let mut s = create("face", [2, 2, 1]);
    let faces = form(&s).logical.faces.clone();
    let diagonal = faces.iter().position(|face| face.iter().filter(|v| faces[0].contains(v)).count() == 1).unwrap();
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    // The split corner face has a T-point on each of its two inner sides.
    assert_eq!(check(&mut s).t_points.len(), 2);
    // The face diagonal to it goes: its cells stay in the cage the subdivision runs on but are
    // not shown, so the two rim points beside it, which now have two edges, are no T-points.
    s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[diagonal]})).unwrap();
    let found = check(&mut s);
    assert_eq!(found.t_points.len(), 2);
    // The rim: 8 edges, 2 more where the split face's rim sides are split, 2 fewer and 2 more
    // round the deleted face.
    assert_eq!((found.free_edges.len(), found.open_rims), (10, 1));
}

#[test]
fn a_dissolved_edge_of_an_unrefined_box_makes_no_t_point() {
    // Dissolve gives any Form a hierarchy. On a box of 2 by 2 faces a side, the edge from a side's
    // middle to the middle of one of its sides has four edges at both ends; dissolved, each end
    // keeps three logical edges, and the dissolved one makes up the fourth.
    let mut s = create("box", [2, 2, 2]);
    let faces = form(&s).logical.faces.clone();
    let mut edges = std::collections::BTreeMap::<[usize; 2], usize>::new();
    for face in &faces {
        for (i, &a) in face.iter().enumerate() {
            let b = face[(i + 1) % face.len()];
            *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
        }
    }
    let mut valence = std::collections::BTreeMap::<usize, usize>::new();
    for [a, b] in edges.keys() {
        *valence.entry(*a).or_default() += 1;
        *valence.entry(*b).or_default() += 1;
    }
    let edge = *edges.keys().find(|[a, b]| valence[a] == 4 && valence[b] == 4).unwrap();
    s.execute("form.prototype.topology", &json!({"tool":"dissolve","edges":[edge]})).unwrap();
    assert!(form(&s).hierarchy.is_some());
    let found = check(&mut s);
    assert!(found.t_points.is_empty(), "{:?}", found.t_points);
    assert_eq!(found.star_points.len(), 8);
    assert!(found.n_gons.is_empty() && found.free_edges.is_empty());
}
