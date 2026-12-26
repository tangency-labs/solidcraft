//! Keep `all` of Make Symmetric and Make Circular: one half or one sector is modelled, and the
//! command adds the rest.
use crate::Session;
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

const SYMMETRIC: &str = "form.prototype.make_symmetric";
const CIRCULAR: &str = "form.prototype.make_circular";

fn form(s: &Session) -> &crate::forms_prototype::Form {
    s.forms_prototype.as_ref().unwrap()
}
fn undo(s: &Session) -> u64 {
    form(s).inspect()["undo"].as_u64().unwrap()
}
fn find(s: &Session, p: [f64; 3]) -> usize {
    let p = Vec3::new(p[0], p[1], p[2]);
    form(s).cage.points.iter().position(|q| q.dist(p) < 1e-9).unwrap_or_else(|| panic!("no point at {p:?}"))
}
/// A box of 20 mm about the origin with its twelve edges creased, so that its faces are flat and its
/// corners stay where they are; of its faces only those `kept` takes by their middle are left.
fn cut_box(segments: [usize; 3], kept: impl Fn(Vec3) -> bool) -> Session {
    let mut s = Session::default();
    s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[20,20,20],"segments":segments,"levels":1})).unwrap();
    let cage = &form(&s).cage;
    let at = |v: usize| [cage.points[v].x, cage.points[v].y, cage.points[v].z];
    // Both ends in the same two outer planes.
    let on_an_edge = |e: &[usize; 2]| at(e[0]).iter().zip(at(e[1])).filter(|&(&a, b)| a == b && b.abs() == 10.0).count() == 2;
    let edges: Vec<_> = cage.edges().unwrap().into_iter().filter(on_an_edge).collect();
    let cut = |face: &Vec<usize>| !kept(face.iter().fold(Vec3::ZERO, |sum, &v| sum + cage.points[v]) * (1.0 / face.len() as f64));
    let faces: Vec<_> = (0..cage.faces.len()).filter(|&f| cut(&cage.faces[f])).collect();
    s.execute("form.prototype.topology", &json!({"tool":"crease","edges":edges,"distance":10})).unwrap();
    if !faces.is_empty() {
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap();
    }
    s
}
fn half_box() -> Session {
    cut_box([2, 1, 1], |middle| middle.x > 0.0)
}
/// The solid Finish makes of the open Form.
#[cfg(feature = "solidcore")]
fn volume(s: &Session) -> f64 {
    let (body, report) = crate::doc::forms::convert(&form(s).definition(), 0.05).unwrap();
    assert!(report.solid && body.validity().is_empty(), "{:?}", body.validity());
    crate::kernel::measure(&body).unwrap().volume
}
/// The command is refused with `reason`, and the Form, its history and its recovery stay.
fn refused(s: &mut Session, command: &str, given: &Value, reason: &str) {
    let before = (form(s).definition(), undo(s), crate::recovery::capture_bytes(s).unwrap());
    let refusal = s.execute(command, given).unwrap_err().to_string();
    assert!(refusal.contains(reason), "{refusal}");
    assert_eq!((form(s).definition(), undo(s), crate::recovery::capture_bytes(s).unwrap()), before);
}

/// Half a box of 20 x 20 x 20 mm and a quarter of one: whole again they hold 8000 mm³. A corner
/// pulled 2 mm out along X takes its copies along; mirrored, it lifts a bilinear patch over either
/// end, 2 / 4 x 400 = 200 mm³ each.
#[cfg(feature = "solidcore")]
#[test]
fn a_half_and_a_sector_become_whole_solids_that_stay_symmetric() {
    let quarter = cut_box([2, 2, 1], |middle| middle.x > 0.0 && middle.y > 0.0);
    let cases = [
        (half_box(), SYMMETRIC, json!({"axis":0,"keep":"all"}), [8, 12, 5, 10, 4, 4], [10.0, 10.0, 10.0], [-10.0, 10.0, 10.0], [-12.0, 10.0, 10.0]),
        (
            quarter,
            CIRCULAR,
            json!({"axis":2,"sectors":4,"keep":"all"}),
            [8, 18, 4, 16, 2, 6],
            [10.0, 10.0, 10.0],
            [-10.0, 10.0, 10.0],
            [-10.0, 12.0, 10.0],
        ),
    ];
    for (mut s, command, given, counts, corner, copy, moved_copy) in cases {
        let [points, all_points, faces, all_faces, fixed, joined] = counts;
        let frozen = find(&s, corner);
        s.execute("form.prototype.freeze", &json!({"vertices":[frozen]})).unwrap();
        let before = form(&s).definition();
        let steps = undo(&s);
        assert_eq!((before.cage.points.len(), before.cage.faces.len()), (points, faces), "{command}");
        let reply = s.execute(command, &given).unwrap();
        let report = &reply[command.trim_start_matches("form.prototype.")];
        assert_eq!((&report["fixed"], &report["joined"], &report["moved"]), (&json!(fixed), &json!(joined), &json!(0)), "{report}");
        let whole = form(&s).definition();
        assert_eq!((whole.cage.points.len(), whole.cage.faces.len(), undo(&s)), (all_points, all_faces, steps + 1));
        assert!(whole.cage.points.iter().zip(&before.cage.points).all(|(a, b)| a.dist(*b) < 1e-12), "the modelled part stays");
        whole.symmetry.as_ref().unwrap().validate_reflection(&whole.cage).unwrap();
        // The copies of the frozen corner are frozen with it.
        assert_eq!(whole.frozen.len(), if command == SYMMETRIC { 2 } else { 4 });
        assert!((volume(&s) - 8000.0).abs() < 1e-6, "{}", volume(&s));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(form(&s).definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(form(&s).definition(), whole);
        let restored = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
        assert_eq!(form(&restored).definition(), whole);

        // Finished, saved and opened again it is the same Form.
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
        let mut s = Session::new(solidcraft_io::read_design(&saved).unwrap());
        assert!(s.doc.load_warnings.is_empty(), "{:?}", s.doc.load_warnings);
        assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id).unwrap().error);
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(form(&s).definition(), whole);
        s.execute("form.prototype.freeze", &json!({"vertices":[frozen],"freeze":false})).unwrap();
        let other = find(&s, copy);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[frozen],"positions":[[12,10,10]]})).unwrap();
        assert!(form(&s).cage.points[other].dist(Vec3::new(moved_copy[0], moved_copy[1], moved_copy[2])) < 1e-9);
        if command == SYMMETRIC {
            assert!((volume(&s) - 8400.0).abs() < 1e-6, "{}", volume(&s));
        }
        // A side face pulled out 5 mm and then deleted takes its copies along both times. A deleted
        // face leaves an empty one, so that the others keep their numbers.
        let end = |s: &Session, beyond: f64| {
            let logical = &form(s).logical;
            let at = |v: &usize| logical.points[*v];
            logical.faces.iter().position(|face| face.iter().all(|v| at(v).x > beyond)).unwrap()
        };
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let face = end(&s, 9.0);
        s.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[face],"displacement":[5,0,0]})).unwrap();
        let faces = |s: &Session| form(s).logical.faces.iter().filter(|face| !face.is_empty()).count();
        let count = faces(&s);
        let face = end(&s, 14.0);
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[face]})).unwrap();
        assert_eq!(faces(&s), count - if command == SYMMETRIC { 2 } else { 4 });
    }
}

/// A whole box beside the plane x = 20 gets a second one at x = 40: two solids of 8000 mm³.
#[cfg(feature = "solidcore")]
#[test]
fn a_part_that_does_not_touch_the_plane_gets_a_second_part() {
    let mut s = cut_box([1; 3], |_| true);
    let plane = json!({"origin":[20,0,0],"normal":[1,0,0]});
    s.execute(SYMMETRIC, &json!({"plane":plane,"keep":"all"})).unwrap();
    assert_eq!(form(&s).cage.points.len(), 16);
    let far = find(&s, [50.0, 10.0, 10.0]);
    let near = find(&s, [-10.0, 10.0, 10.0]);
    assert_eq!(form(&s).symmetry.as_ref().unwrap().partners[near], far);
    assert!((volume(&s) - 16000.0).abs() < 1e-6);
    s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    let volume: f64 = s.model.state().bodies.iter().map(|body| crate::kernel::measure(&body.body).unwrap().volume).sum();
    assert!((volume - 16000.0).abs() < 1e-6, "{volume}");
}

#[test]
fn a_half_that_cannot_be_completed_is_refused_by_reason_and_stays() {
    let all = json!({"axis":0,"keep":"all"});
    // A whole box lies on both sides.
    refused(&mut cut_box([2, 1, 1], |_| true), SYMMETRIC, &all, "both sides of the mirror plane, so its mirror image would run through it");
    // A closed box stands on the plane x = 10 with the four points of a face.
    let on_a_face = json!({"plane":{"origin":[10,0,0],"normal":[1,0,0]},"keep":"all"});
    refused(&mut cut_box([1; 3], |_| true), SYMMETRIC, &on_a_face, "would meet the Form at points ");
    // A frozen rim point 0.005 mm off the plane would go onto it.
    let mut s = half_box();
    let rim = find(&s, [0.0, 10.0, 10.0]);
    s.execute("form.prototype.set_vertices", &json!({"vertices":[rim],"positions":[[0.005,10,10]]})).unwrap();
    s.execute("form.prototype.freeze", &json!({"vertices":[rim]})).unwrap();
    refused(&mut s, SYMMETRIC, &all, "would move frozen points");
    s.execute("form.prototype.freeze", &json!({"vertices":[rim],"freeze":false})).unwrap();
    // The tolerance given is the one used: with 0.001 mm that point stays off, and two of the four
    // rim edges stay open. The preview says so too.
    let exact = json!({"axis":0,"keep":"all","tolerance":0.001});
    let reply = s.execute(SYMMETRIC, &exact).unwrap();
    let report = &reply["make_symmetric"];
    assert_eq!((&report["fixed"], &report["joined"], &report["rim"]), (&json!(3), &json!(2), &json!(4)));
    s.execute("form.prototype.undo", &json!({})).unwrap();
    s.execute("form.prototype.tool.begin", &json!({})).unwrap();
    let preview = s.execute("form.prototype.tool.preview", &json!({"make_symmetric":exact})).unwrap();
    assert_eq!(&preview["make_symmetric"], report);
    s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
    s.execute(SYMMETRIC, &all).unwrap();
    assert_eq!(form(&s).cage.points[rim], Vec3::new(0.0, 10.0, 10.0));
    // Whole already. A point names a sector to keep, and here all is kept.
    refused(&mut s, SYMMETRIC, &all, "both sides");
    refused(&mut half_box(), CIRCULAR, &json!({"axis":2,"sectors":2,"keep":"all","sector_point":0}), "keep `sector` goes with `sector_point`");
    // Refined, it says to do it before.
    let mut s = half_box();
    s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
    refused(&mut s, SYMMETRIC, &all, "use it before refining");
}
