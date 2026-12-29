//! What is kept for welds, read for one weld being filled in: nothing for one who has entered nothing.

use super::*;
use serde_json::json;

/// A settings folder that is gone again after the test.
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(s: &Session, p: &Value) -> WeldPapers {
    s.weld_papers_plan(p).unwrap().read()
}

fn numbers(papers: &WeldPapers) -> Vec<&str> {
    papers.procedures.iter().map(ProcedureOffer::number).collect()
}

#[test]
fn a_weld_not_yet_placed_is_offered_what_covers_it() {
    let folder = Folder(std::env::temp_dir().join(format!("solidcraft-weld-papers-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    let mut s = Session::default();
    s.plugin_state.user.user_settings_dir = Some(folder.0.clone());
    // a base and a web, both 8 mm thick
    let mut p = crate::tests::tee_weld(&mut s, 0, json!({"process": "135"}));
    assert!(!s.keeps_weld_library() && read(&s, &p).is_empty() && !folder.0.exists());
    let has = |s: &Session| {
        let kinds = s.weld_library_kinds();
        (kinds.procedures, kinds.fillers, kinds.certificates)
    };
    assert_eq!(has(&s), (false, false, false));

    let covers = |number: &str, min: f64, max: f64| {
        let thickness = json!({"min": min, "max": max});
        json!({"number": number, "cover": {"processes": ["135"], "thickness_mm": thickness}})
    };
    s.execute("weld.library.set", &json!({"procedure": covers("THIN", 1.0, 5.0)})).unwrap();
    s.execute("weld.library.set", &json!({"procedure": covers("BOTH", 3.0, 12.0)})).unwrap();
    s.execute("weld.procedure.set", &json!({"procedure": covers("BOTH", 3.0, 10.0)})).unwrap();
    s.execute("weld.procedure.set", &json!({"procedure": covers("HERE", 3.0, 12.0)})).unwrap();
    for (welder, until) in [("W-08", "2000-01-31"), ("W-07", "9999-12-31")] {
        let certificate = json!({"welder_id": welder, "certificate_no": "1", "name": "Example Welder", "valid_until": until});
        s.execute("weld.library.certificate.set", &json!({"certificate": certificate})).unwrap();
    }
    let undo = s.undo.len();
    let papers = read(&s, &p);
    assert!(s.keeps_weld_library());
    // the menu sees what was entered since it looked first, and what is there when the file has not changed
    assert_eq!([has(&s), has(&s)], [(true, false, true); 2]);
    // 8 mm is not in 1 to 5
    assert_eq!((numbers(&papers), papers.left_out), (vec!["BOTH", "HERE"], 1));
    let both = papers.procedure("BOTH").unwrap();
    assert_eq!(both.own.procedure.cover.thickness_mm.unwrap().max, Some(10.0), "the design's own, not the library's of that number");
    let certificates: Vec<_> = papers.certificates.iter().map(|c| (c.welder_id.as_str(), c.expired.as_deref())).collect();
    assert_eq!(certificates, [("W-07", None), ("W-08", Some("2000-01-31"))]);
    // and no text made of either holds the welder
    let library = Library::load(&folder.0.join("weld-library.json")).ok();
    assert!(library.as_ref().is_some_and(|library| library.certificates.len() == 2));
    let text = format!("{papers:#?} {library:#?}");
    assert!(!["W-07", "W-08", "Example Welder", "2000-01-31"].iter().any(|own| text.contains(own)), "{text}");

    // a weld in another process is offered them all the same: the one picked gives it its own
    p["process"] = json!("141");
    assert_eq!((numbers(&read(&s, &p)), read(&s, &p).left_out), (vec!["BOTH", "HERE"], 1));

    // the one the weld names stays, with where it differs
    p["wps"] = json!("THIN");
    let papers = read(&s, &p);
    assert_eq!((worst(&papers.procedure("THIN").unwrap().points), papers.differs), (Fit::Outside, vec!["process"]));
    assert_eq!(s.undo.len(), undo, "nothing is changed");

    std::fs::write(folder.0.join("weld-library.json"), "{").unwrap();
    let papers = read(&s, &p);
    // the design's own cover 8 mm (3 to 10, 3 to 12), and give the weld 135
    assert_eq!(numbers(&papers), ["BOTH", "HERE"]);
    let why = papers.unread.unwrap();
    assert!(why.contains("weld-library.json") && !why.contains("solidcraft-weld-papers"), "told, without the folder: {why}");
}

/// An HEB 200 without its root radii, 1000 long along y: flanges 200 x 15, web 9. A plate of 8 stands on its
/// top flange beside the web, so a procedure to 8 mm does not cover the weld, and one to 15 mm does.
#[test]
fn a_beam_is_as_thick_as_where_the_weld_joins_it() {
    let mut s = Session::default();
    let mut solid = |size: [f64; 3], corner: [f64; 3], extra: Value| {
        let mut p = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        s.execute("solid.box", &p).unwrap();
    };
    solid([200.0, 1000.0, 200.0], [-100.0, 0.0, 0.0], json!({"operation": "new", "body_name": "Beam"}));
    for x in [4.5, -110.0] {
        solid([105.5, 1020.0, 170.0], [x, -10.0, 15.0], json!({"operation": "cut", "targets": ["Beam"]}));
    }
    solid([8.0, 40.0, 60.0], [56.0, 480.0, 200.0], json!({"operation": "new", "body_name": "Plate"}));
    for (number, max) in [("TO-8", 8.0), ("TO-15", 15.0)] {
        s.execute("weld.procedure.set", &json!({"procedure": {"number": number, "cover": {"thickness_mm": {"max": max}}}})).unwrap();
    }
    // the plate's side at x = 64 and the flange's top beside it
    let state = s.model.state();
    let pick = |name: &str, from: [f64; 3], dir: [f64; 3], at: [f64; 3]| {
        let hits = state.body(name).unwrap().body.face_hits_by_ray(from, dir).unwrap();
        let hit = hits.into_iter().find(|hit| (0..3).all(|k| (hit.point[k] - at[k]).abs() < 1e-6)).unwrap();
        json!({"face": at, "body": name, "index": hit.face})
    };
    let side = pick("Plate", [90.0, 500.0, 230.0], [-1.0, 0.0, 0.0], [64.0, 500.0, 230.0]);
    let top = pick("Beam", [70.0, 500.0, 300.0], [0.0, 0.0, -1.0], [70.0, 500.0, 200.0]);
    let picks = json!({"line": [side, top]});
    let papers = read(&s, &json!({"weld_type": "fillet", "picks": picks}));
    assert_eq!((numbers(&papers), papers.left_out), (vec!["TO-15"], 1));
    let thickness = papers.procedures[0].points.iter().find(|point| point.on == "thickness_mm").unwrap();
    assert_eq!((thickness.fit, &thickness.found), (Fit::Fits, &vec!["Beam: 15 mm".to_owned(), "Plate: 8 mm".to_owned()]));
}

/// AlexanderMech, 24 Dec: a design's own procedure counts, and the user's of that number is only told; one the
/// design took from the user's library is marked once it changes there (W38 Q2).
#[test]
fn a_procedure_is_told_apart_by_where_the_design_s_copy_came_from() {
    let folder = |name: &str| Folder(std::env::temp_dir().join(format!("solidcraft-weld-origin-{name}-{}", std::process::id())));
    let (mine, theirs) = (folder("mine"), folder("theirs"));
    let _ = (std::fs::remove_dir_all(&mine.0), std::fs::remove_dir_all(&theirs.0));
    let session = |of: &Folder| {
        let mut s = Session::default();
        s.plugin_state.user.user_settings_dir = Some(of.0.clone());
        s
    };
    let wps = |process: &str| json!({"procedure": {"number": "WPS-017", "cover": {"processes": [process]}}});
    // a weld in 135 made to WPS-017, saved in a design of its own, and what it is told of its procedure
    let weld = |s: &mut Session| {
        let p = crate::tests::tee_weld(s, 0, json!({"process": "135", "wps": "WPS-017"}));
        s.execute("weld.create", &p).unwrap();
        p
    };
    let told = |s: &Session, p: &Value| {
        let papers = read(s, p);
        let offer = papers.procedure("WPS-017").unwrap();
        assert_eq!(papers.procedures.len(), 1);
        (offer.uncopied, offer.another, papers.differs)
    };

    // the user's own, unchanged; then changed later
    let mut s = session(&mine);
    let p = weld(&mut s);
    s.execute("weld.library.set", &wps("135")).unwrap();
    s.execute("weld.library.apply", &json!({"number": "WPS-017"})).unwrap();
    let origin = s.doc.weld_procedures[0].origin.clone();
    assert!(origin.as_deref().is_some_and(solidcraft_doc::weld_procedure::origin_valid));
    assert_eq!(told(&s, &p), (false, false, vec![]));
    s.execute("weld.library.set", &wps("141")).unwrap();
    assert_eq!(told(&s, &p), (true, false, vec!["process"]));

    // a design with no mark, and one from another shop's library with that library's mark
    let mut unmarked = session(&mine);
    let p = weld(&mut unmarked);
    unmarked.execute("weld.procedure.set", &wps("135")).unwrap();
    assert_eq!(told(&unmarked, &p), (false, true, vec![]));
    let mut foreign = session(&theirs);
    let mut p = weld(&mut foreign);
    foreign.execute("weld.library.set", &wps("135")).unwrap();
    foreign.execute("weld.library.apply", &json!({"number": "WPS-017"})).unwrap();
    foreign.plugin_state.user.user_settings_dir = Some(mine.0.clone());
    assert!(foreign.doc.weld_procedures[0].origin.is_some() && foreign.doc.weld_procedures[0].origin != origin);
    assert_eq!(told(&foreign, &p), (false, true, vec![]));

    // then given the user's own: from there on that one counts, and is marked when it changes
    foreign.execute("weld.library.apply", &json!({"number": "WPS-017"})).unwrap();
    assert_eq!(foreign.doc.weld_procedures[0].origin, origin);
    p["process"] = json!("141");
    assert_eq!(told(&foreign, &p), (false, false, vec![]));
    foreign.execute("weld.library.set", &wps("138")).unwrap();
    assert_eq!(told(&foreign, &p), (true, false, vec!["process"]));

    // a colleague who takes in the shared file has the same procedure, not another one
    let file = foreign.execute("weld.library.export", &json!({})).unwrap()["text"].clone();
    let mut colleague = session(&theirs);
    colleague.execute("weld.library.delete", &json!({"procedure": "WPS-017"})).unwrap();
    colleague.execute("weld.library.import", &json!({"text": file})).unwrap();
    s.plugin_state.user.user_settings_dir = Some(theirs.0.clone());
    p["process"] = json!("135");
    assert_eq!(told(&s, &p), (true, false, vec!["process"]));

    // a copy changed in the design by hand is the design's own
    s.execute("weld.procedure.set", &wps("111")).unwrap();
    assert_eq!(s.doc.weld_procedures[0].origin, None);
    assert!(s.execute("weld.procedure.set", &json!({"procedure": {"number": "WPS-1"}, "origin": "Example Shop"})).is_err(), "never a name");
}
