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
    welded(s)
}

/// [`fixture`]'s weld and drawing on `s`, whose Base and Web stand as the fixture has them in the
/// design as it places them.
fn welded(mut s: Session) -> (Session, u64, String, String) {
    let state = s.world_state().unwrap();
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

/// The web stood on the base again by a section through it: the half the section keeps with the web
/// shows the joint, and the other half, where only the base plate's edge is left where the joint
/// was on paper, refuses the symbol.
#[test]
fn a_joint_a_section_cuts_away_is_refused() {
    let (mut s, weld, _, _) = fixture();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [120, 60]}));
    // Along the design's Y at x 10, past the web's +X face (x 4): left keeps the web, right only the
    // base plate's last 2 mm.
    let mut section = |arrows: &str, at: [f64; 2]| {
        let line = json!({"kind": "full", "points": [[10, -30], [10, 30]], "arrows": arrows});
        run(&mut s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": at}}))["view"].as_str().unwrap().to_string()
    };
    let (keeps, cuts) = (section("left", [300.0, 60.0]), section("right", [300.0, 250.0]));
    let symbol = add(&mut s, &keeps, weld, [40.0, 30.0]);
    assert_eq!(run(&mut s, INSPECT, json!({"symbol": symbol}))["status"], "ok");
    let why = refused(&mut s, ADD, json!({"view": cuts, "weld": weld, "at": [40.0, 30.0]}));
    assert!(why.contains("cut away"), "{why}");
}

/// A broken view holds no weld symbol, as it holds no balloon or note: a break moves the view's lines
/// but not what is placed on it.
#[test]
fn a_broken_view_refuses_a_weld_symbol() {
    let (mut s, weld, _, _) = fixture();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [120, 60]}));
    let view = top["view"].as_str().unwrap().to_string();
    let breaks = json!({"view": view, "angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": [{"start": -25, "end": -15, "gap_mm": 2}]});
    run(&mut s, "drawing.view.break", breaks.clone());
    let why = refused(&mut s, ADD, json!({"view": view, "weld": weld, "at": [40.0, 30.0]}));
    assert!(why.contains("broken view"), "{why}");
    run(&mut s, "drawing.view.break", json!({"view": view, "angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": []}));
    add(&mut s, &view, weld, [40.0, 30.0]);
    let why = refused(&mut s, "drawing.view.break", breaks);
    assert!(why.contains("broken view"), "{why}");
}

/// The web built 100 mm up as a part of its own, its occurrence moved 100 mm down onto the base:
/// the weld's picks name its body as the design places it, and a view finds the joint there.
#[test]
fn a_joint_on_a_moved_part_is_found_where_the_part_stands() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"}));
    run(&mut s, "solid.box", json!({"length":8,"width":40,"height":32,"corner":[-4,-20,108],"operation":"new","body_name":"Web"}));
    run(&mut s, "component.create", json!({"name": "Upright", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Web"], "component": "Upright"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Upright:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Upright:1", "translate": [0, 0, -100]}));
    let (mut s, weld, front, _) = welded(s);
    let symbol = add(&mut s, &front, weld, [40.0, 30.0]);
    let read = run(&mut s, INSPECT, json!({"symbol": symbol}));
    assert_eq!(read["status"], "ok", "{read}");
    let point: Vec<f64> = read["point"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((point[0] - 4.0).abs() < 1e-6 && (point[2] - 8.0).abs() < 1e-6, "{read}");
}

/// A cutting line that runs through the joint keeps it: the arrow lands on the cut, and the symbol is
/// drawn, whichever side the arrows look to.
#[test]
fn a_joint_on_a_section_s_cut_is_kept() {
    let (mut s, weld, _, _) = fixture();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [120, 60]}));
    // Along the design's X at y 0, through the joint's middle (it runs along Y at x 4, y -20 to 20).
    for (arrows, at) in [("left", [300.0, 60.0]), ("right", [300.0, 250.0])] {
        let line = json!({"kind": "full", "points": [[-40, 0], [20, 0]], "arrows": arrows});
        let section = run(&mut s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": at}}));
        let symbol = add(&mut s, section["view"].as_str().unwrap(), weld, [40.0, 30.0]);
        let read = run(&mut s, INSPECT, json!({"symbol": symbol}));
        assert_eq!(read["status"], "ok", "{arrows}: {read}");
    }
}

/// A symbol turns with its view, as a balloon does, and a copied view takes a copy of it, with an id
/// of its own, on the same weld at the same place.
#[test]
fn a_symbol_turns_and_is_copied_with_its_view() {
    let (mut s, weld, front, _) = fixture();
    let symbol = ids::decode(&add(&mut s, &front, weld, [40.0, 30.0])).unwrap();
    let at = |s: &Session, id: u64| s.drawing("test").unwrap().weld_symbols.by_id(id).unwrap().at;
    for (rotation, want) in [(90, [-30.0, 40.0]), (0, [40.0, 30.0])] {
        run(&mut s, "drawing.view.edit", json!({"view": front, "set": {"rotation": rotation}}));
        let [x, y] = at(&s, symbol);
        assert!((x - want[0]).abs() < 1e-9 && (y - want[1]).abs() < 1e-9, "{rotation}: {:?}", [x, y]);
    }
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": front, "sheet": sheet, "position_mm": [120, 250]}))["view"]
        .as_str()
        .unwrap()
        .to_string();
    let copy = ids::decode(&copy).unwrap();
    let copied: Vec<WeldSymbol> = s.drawing("test").unwrap().weld_symbols.iter().filter(|w| w.view == copy).map(|w| (**w).clone()).collect();
    let [copied] = &copied[..] else { panic!("{copied:?}") };
    assert_ne!(copied.id, symbol);
    assert_eq!((copied.weld, copied.at, copied.along), (weld, [40.0, 30.0], None));
    assert_eq!(run(&mut s, INSPECT, json!({"symbol": ids::encode(copied.id)}))["status"], "ok");
}

/// A sheet's symbols are listed under their view by `drawing.inspect`, selected by `select.all`, and
/// named when a sheet that holds one is deleted without its contents.
#[test]
fn a_sheet_lists_selects_and_names_its_symbols() {
    let (mut s, weld, front, _) = fixture();
    let symbol = add(&mut s, &front, weld, [40.0, 30.0]);
    let read = run(&mut s, "drawing.inspect", json!({}));
    let views = read["sheets"][0]["views"].as_array().unwrap();
    let listed = views.iter().find(|view| view["id"] == front.as_str()).unwrap();
    assert_eq!(listed["weld_symbols"], json!([symbol]), "{read}");
    assert!(views.iter().filter(|view| view["id"] != front.as_str()).all(|view| view["weld_symbols"] == json!([])), "{read}");
    // Two views and the symbol.
    assert_eq!(run(&mut s, "select.all", json!({}))["selected"], 3);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    run(&mut s, "drawing.sheet.add", json!({}));
    let why = refused(&mut s, "drawing.sheet.delete", json!({"sheet": sheet}));
    assert!(why.contains(&format!("1 weld symbol (`{symbol}`)")), "{why}");
}
