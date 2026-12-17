use super::*;
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::paper::{ObjectKind, Scene};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    match s.execute(command, &params) {
        Ok(reply) => panic!("{command} should refuse: {reply}"),
        Err(e) => e.to_string(),
    }
}

/// A web standing on a base plate, a 3 mm (throat) fillet weld along the web's +X foot (its joint runs along
/// Y at x 4, z 8), and a drawing with a front view (the joint end-on, seen) and a bottom view (the
/// joint behind the plate, hidden), both at 1:1: the weld's id and the views'.
fn fixture() -> (Session, u64, String, String) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"}));
    run(&mut s, "solid.box", json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"}));
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, 0.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([8.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let weld = run(
        &mut s,
        "weld.create",
        json!({"weld_type":"fillet","size":{"a":3},"process":"135","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}}),
    )["id"]
        .as_u64()
        .unwrap();
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let mut source = ids::IdSource::seeded(24180);
    let (sheet, design) = (d.sheets[0].id, d.sources[0].id);
    let mut view = |named: NamedView, at: [f64; 2]| {
        let id = d.allocate_id(&mut source).unwrap();
        d.add_views([Arc::new(View {
            id,
            sheet,
            kind: ViewKind::Base { source: design, view: ViewDirection::Named(named) },
            place: ViewPlace::At(at),
            settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
            reference_shown_percent: 0.0,
            centre_marks: None,
            breaks: None,
            label: None,
            rotation: 0.0,
            name: String::new(),
        })]);
        id
    };
    let (front, bottom) = (view(NamedView::Front, [120.0, 150.0]), view(NamedView::Bottom, [300.0, 150.0]));
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, weld, ids::encode(front), ids::encode(bottom))
}

fn add(s: &mut Session, view: &str, weld: u64, at: [f64; 2]) -> String {
    run(s, ADD, json!({"view": view, "weld": weld, "at": at}))["symbol"].as_str().unwrap().to_string()
}

#[test]
fn a_symbol_on_a_view_that_shows_its_joint_is_drawn_to_the_drawing_s_standard_with_its_leader() {
    let (mut s, weld, front, _) = fixture();
    let symbol = add(&mut s, &front, weld, [40.0, 30.0]);
    let read = run(&mut s, INSPECT, json!({"symbol": symbol}));
    assert_eq!(read["status"], "ok", "{read}");
    assert_eq!(read["weld"], weld);
    assert_eq!(read["name"], "W1");
    assert_eq!(read["drawn_to"], "iso2553_2019_a");
    assert!(read["arrow"].is_array(), "{read}");
    assert!(read["warnings"].is_null(), "{read}");
    // The arrow lands on the joint's middle, end-on in the front view.
    let point: Vec<f64> = read["point"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((point[0] - 4.0).abs() < 1e-6 && point[1].abs() < 1e-6 && (point[2] - 8.0).abs() < 1e-6, "{read}");
    // Only where it sits is saved.
    let saved = s.drawing("test").unwrap().weld_symbols.by_id(ids::decode(&symbol).unwrap()).unwrap().clone();
    assert_eq!((saved.weld, saved.at, saved.along), (weld, [40.0, 30.0], None));
}

#[test]
fn a_joint_the_view_hides_is_refused_with_why() {
    let (mut s, weld, _, bottom) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let why = refused(&mut s, ADD, json!({"view": bottom, "weld": weld, "at": [40, 30]}));
    assert!(why.contains("hidden") || why.contains("nothing"), "{why}");
    // At either end of the joint the plate's edge crosses it, and still doesn't show it.
    for along in [0.0, 1.0] {
        let why = refused(&mut s, ADD, json!({"view": bottom, "weld": weld, "at": [40, 30], "along": along}));
        assert!(why.contains("hidden"), "{along}: {why}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "nothing saved");
    assert!(refused(&mut s, ADD, json!({"view": bottom, "weld": weld + 100, "at": [40, 30]})).contains("gone"));
}

#[test]
fn a_symbol_moves_deletes_and_undoes_one_step_at_a_time() {
    let (mut s, weld, front, _) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let symbol = add(&mut s, &front, weld, [40.0, 30.0]);
    let moved = run(&mut s, EDIT, json!({"symbol": symbol, "set": {"at": [50, 30], "along": 0.25}}));
    assert_eq!(moved["changed"], json!(["at", "along"]));
    assert_eq!(run(&mut s, EDIT, json!({"symbol": symbol, "set": {"at": [50, 30]}}))["changed"], json!([]));
    assert!(refused(&mut s, EDIT, json!({"symbol": symbol, "set": {"along": 2}})).contains("0 to 1"));
    run(&mut s, DELETE, json!({"symbol": symbol}));
    assert!(refused(&mut s, INSPECT, json!({"symbol": symbol})).contains("no weld symbol"));
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// The sheet page draws a symbol as a build does, and keeps it as the sheet is drawn again and once
/// the symbol moves.
#[test]
fn the_sheet_page_draws_a_symbol_as_a_build_does_and_keeps_it() {
    let (mut s, weld, front, _) = fixture();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let settled = |s: &mut Session| {
        let mut answer = crate::drawing_scene::extract(s, sheet).unwrap();
        while crate::drawing_scene::step(s) || answer.waiting_for_fonts {
            answer = crate::drawing_scene::extract(s, sheet).unwrap();
        }
        crate::drawing_scene::extract(s, sheet).unwrap()
    };
    let built = |s: &Session| crate::drawing_scene::build(s, &s.drawing("test").unwrap().clone(), sheet).unwrap().scene;
    let shown = |scene: &Scene| scene.groups.iter().any(|group| group.kind == ObjectKind::WeldSymbol);
    let symbol = add(&mut s, &front, weld, [40.0, 30.0]);
    let first = settled(&mut s);
    assert!(shown(&first.scene) && first.stale_weld_symbols.is_empty());
    assert_eq!(*first.scene, built(&s));
    let again = settled(&mut s);
    assert!(shown(&again.scene));
    assert_eq!(again.generation, first.generation, "nothing read again");
    run(&mut s, EDIT, json!({"symbol": symbol, "set": {"at": [50, 30]}}));
    let moved = settled(&mut s);
    assert!(shown(&moved.scene));
    assert_ne!(moved.generation, first.generation);
    assert_eq!(*moved.scene, built(&s));
}

#[test]
fn a_symbol_whose_weld_goes_keeps_its_place_and_says_why() {
    let (mut s, weld, front, _) = fixture();
    let symbol = add(&mut s, &front, weld, [40.0, 30.0]);
    run(&mut s, "weld.delete", json!({"id": weld}));
    let read = run(&mut s, INSPECT, json!({"symbol": symbol}));
    assert_eq!(read["status"], "no_weld", "{read}");
    assert!(read["why"].as_str().unwrap().contains("gone"), "{read}");
    assert!(read["arrow"].is_null());
}

#[test]
fn the_asme_profile_draws_aws_and_warns_of_a_weld_saved_to_iso() {
    let (mut s, weld, front, _) = fixture();
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    let symbol = add(&mut s, &front, weld, [40.0, 30.0]);
    let read = run(&mut s, INSPECT, json!({"symbol": symbol}));
    assert_eq!(read["drawn_to"], "aws_a2_4_2020", "{read}");
    let warnings = read["warnings"].to_string();
    assert!(warnings.contains("iso2553_2019_a") && warnings.contains("aws_a2_4_2020"), "{read}");
}
