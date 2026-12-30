use solidcraft_engine::geom::Vec3Geom as _;

use super::*;
use crate::scenario::{self, Harness};

/// A 40 x 30 x 20 mm block with a pad 0.01 mm thick on its front: the pad's four sides are 0.01 mm
/// wide and the four edges that cross them 0.01 mm long, eight notes under the limit of 0.05 mm.
fn padded(h: &mut Harness, name: &str, x: f64) {
    h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 40, "width": 30, "height": 20, "operation": "new", "body_name": name})).unwrap();
    let pad = json!({"corner": [x + 10.0, -0.01, 10], "length": 5, "width": 0.01, "height": 5, "operation": "join", "targets": [name]});
    h.app.run("solid.box", pad).unwrap();
}

fn plain(h: &mut Harness, name: &str, x: f64) {
    h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": name})).unwrap();
}

/// The window opened over the design, with `bodies` picked first.
fn open(h: &mut Harness, bodies: &[&str]) {
    h.app.home.open = false;
    h.app.session.selection = bodies.iter().map(|b| Sel::Body { name: (*b).into() }).collect();
    h.app.start(COMMAND);
    h.frames(3);
}

fn state(h: &Harness) -> &CheckBody {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::CheckBody(c)) => c,
        other => panic!("the window is open: {other:?}"),
    }
}

fn report(h: &Harness) -> &Report {
    state(h).report.as_ref().expect("a check was asked for")
}

fn press(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
}

/// A click that waits for nothing, as [`press`] does for a check that runs; what it copied, which
/// goes out a frame after the click.
fn tap(h: &mut Harness, handle: &str) -> Vec<String> {
    let pos = scenario::rect_of(handle).unwrap_or_else(|| panic!("{handle} is drawn")).center();
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut copied = Vec::new();
    for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], Vec::new(), Vec::new()] {
        h.frame_with(events);
        copied.extend(h.output.commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text.clone()) } else { None }));
    }
    copied
}

const CHECK: &str = "dialog:action:check_body_check";
const COPY: &str = "dialog:action:check_body_copy";

/// Frames until the check has ended.
fn ended(h: &mut Harness) {
    let began = std::time::Instant::now();
    while report(h).run.is_some() {
        assert!(began.elapsed().as_secs() < 120, "the check never ended");
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    h.frames(2);
}

fn says(h: &Harness, text: &str) -> bool {
    h.widget(text).is_some()
}

/// A click on a row marks its face or edge and brings it into view, and changes neither the
/// window's pick nor the design. The answer counts the notes, and the limit is what counts as tiny.
#[test]
fn a_click_on_a_row_shows_what_it_names() {
    let mut h = Harness::new();
    padded(&mut h, "Block", 0.0);
    open(&mut h, &["Block"]);
    let design = h.app.session.doc.to_json();
    assert!(state(&h).report.is_none(), "nothing runs on the page before it is asked for");
    press(&mut h, CHECK);
    ended(&mut h);
    assert_eq!(report(&h).answer(), Answer::Usable(8), "{:?}", report(&h));
    assert!(says(&h, "Usable, 8 notes"));
    assert!(says(&h, "11 faces, 24 edges"), "what was checked is counted");
    assert!(scenario::rect_of(CHECK).is_none(), "there is nothing to check again until something changes");

    let tiny = &report(&h).groups[Group::Tiny as usize];
    assert_eq!(tiny.len(), 8);
    // 0.01 mm less a rounding error is still 0.010.
    let mut brief: Vec<String> = tiny.iter().map(|r| shown_row(&h.app, r, false).value).collect();
    brief.sort();
    brief.dedup();
    assert_eq!(brief, ["0.010 mm long", "0.010 × 5.00 mm"]);
    let narrow = tiny.iter().position(|r| r.found.as_ref().is_some_and(|f| f.kind == FindingKind::NarrowFace)).unwrap();
    let short = tiny.iter().position(|r| r.found.as_ref().is_some_and(|f| f.kind == FindingKind::ShortEdge)).unwrap();
    for row in [narrow, short] {
        let far = h.app.cam.distance;
        press(&mut h, &format!("dialog:row:tiny:{row}"));
        h.settle();
        assert_eq!(report(&h).row, Some((Group::Tiny as usize, row)));
        let [x, y, z] = report(&h).row().unwrap().found.as_ref().unwrap().at.unwrap();
        let target = h.app.cam.target;
        assert!(target.distance(Vec3::new(x, y, z)) < 3.0, "the view is centred on the row's place: {target:?}, not ({x}, {y}, {z})");
        assert!(h.app.cam.distance <= far, "the view goes in");
    }
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Body { name: "Block".into() }], "a row is no pick");
    assert_eq!(h.app.session.doc.to_json(), design, "the design is only read");

    // The same body with a smaller limit has nothing to list.
    if let Some(Kind::CheckBody(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        c.tiny = "0.005 mm".into();
    }
    h.frames(2);
    assert!(state(&h).report.is_none(), "an answer for another limit goes");
    press(&mut h, CHECK);
    ended(&mut h);
    assert_eq!(report(&h).answer(), Answer::Sound);
    assert!(says(&h, "Sound") && !says(&h, "Copy as table"), "a sound body has no list");
}

/// Cancelled between two bodies, the window keeps what the first one's check found and lists the
/// others as not checked; it never says Sound.
#[test]
fn a_cancelled_check_is_not_fully_checked() {
    // Without a worker the window checks one per frame: more than the clicks take.
    const BODIES: usize = 16;
    let mut h = Harness::new();
    let names: Vec<String> = (0..BODIES).map(|i| format!("Post {i}")).collect();
    for (i, name) in names.iter().enumerate() {
        plain(&mut h, name, 20.0 * i as f64);
    }
    open(&mut h, &[]);
    tap(&mut h, CHECK);
    while report(&h).answered == 0 {
        h.frame();
    }
    tap(&mut h, CHECK);
    ended(&mut h);
    let r = report(&h);
    assert_eq!(r.answer(), Answer::NotFullyChecked);
    let missing: Vec<&str> = r.not_checked().iter().map(|r| r.body.as_str()).collect();
    assert!(
        !missing.is_empty() && missing.len() < BODIES && names.iter().map(String::as_str).skip(BODIES - missing.len()).eq(missing.iter().copied()),
        "{missing:?}"
    );
    assert_eq!(r.whole[0] + missing.len(), BODIES);
    assert!(says(&h, "Not fully checked: the check was canceled") && !says(&h, "Sound") && says(&h, "Check again"));

    // On a thread, cancelled at once: whatever the worker got done, nothing it left out is sound.
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    tap(&mut h, CHECK);
    if let Some(run) = &report(&h).run {
        run.progress.cancel();
    }
    ended(&mut h);
    let r = report(&h);
    assert_eq!(r.answered, BODIES);
    assert_eq!(r.answer() == Answer::Sound, r.whole[0] == BODIES, "{r:?}");
}

/// With nothing picked the whole design is checked, a picked body alone when there is one, and
/// picking another drops the answer. Bodies picked before the window opens are checked at once.
#[test]
fn without_a_pick_the_whole_design_is_checked() {
    let mut h = Harness::new();
    open(&mut h, &[]);
    assert!(says(&h, "There are no bodies to check"));
    press(&mut h, CHECK);
    assert!(state(&h).report.is_none(), "an empty design has nothing to check");
    h.app.dialog = None;

    plain(&mut h, "Plain", 100.0);
    padded(&mut h, "Block", 0.0);
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    open(&mut h, &[]);
    assert!(state(&h).report.is_none(), "the whole design waits for the button");
    press(&mut h, CHECK);
    ended(&mut h);
    assert_eq!((report(&h).names.len(), report(&h).answer()), (2, Answer::Usable(8)));
    assert!(says(&h, "2 bodies, 17 faces, 36 edges"));
    let labels: Vec<String> = report(&h).groups[Group::Tiny as usize].iter().map(|r| shown_row(&h.app, r, true).label).collect();
    assert!(labels.iter().all(|l| l.ends_with(", Block")), "with several bodies a row names its own: {labels:?}");

    h.app.dialog = None;
    open(&mut h, &["Plain"]);
    assert_eq!(report(&h).names, ["Plain"], "the body picked first is checked at once");
    ended(&mut h);
    assert_eq!(report(&h).answer(), Answer::Sound);
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Body { name: "Block".into() });
    h.frame();
    assert!(state(&h).report.is_none(), "the answer was for one body");
    assert!(!says(&h, "Sound"));
}

/// The row picks the shared side of three triangles, even though the displayed
/// facets have separate corners and no model edge polylines.
#[test]
fn mesh_rows_frame_the_original_triangle_edge() {
    use solidcraft_engine::doc::{FeatureKind, MeshData};
    let mut h = Harness::new();
    let mut doc = (*h.app.session.doc).clone();
    let scan = MeshData {
        name: "Scan".into(),
        positions: vec![10., 0., 0., 30., 0., 0., 10., 10., 0., 10., -10., 0., 10., 0., 10.].into(),
        triangles: vec![0, 1, 2, 1, 0, 3, 0, 1, 4].into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature(FeatureKind::MeshImport { file: "scan.stl".into(), meshes: vec![scan] }, Some("Imported mesh")).unwrap();
    h.app.session = Session::new(doc);
    open(&mut h, &["Scan"]);
    let design = h.app.session.doc.to_json();
    press(&mut h, CHECK);
    ended(&mut h);
    let r = report(&h);
    assert_eq!(r.answer(), Answer::NotFullyChecked);
    assert_eq!(r.groups[Group::Open as usize].len(), 6);
    assert_eq!(r.groups[Group::Crowded as usize].len(), 1);
    assert!(says(&h, "Open 6 · Crowded 1"));
    let crowded = &r.groups[Group::Crowded as usize][0];
    assert_eq!(shown_row(&h.app, crowded, false).label, "Edge 0–1");
    assert!(table(r).contains("Scan\tcrowded_edge\tnote\t0–1\t"));
    for (group, end, middle) in
        [("open", Vec3::new(10., 10., 0.), Vec3::new(10., 5., 0.)), ("crowded", Vec3::new(30., 0., 0.), Vec3::new(20., 0., 0.))]
    {
        let before = h.app.cam;
        press(&mut h, &format!("dialog:row:{group}:0"));
        h.settle();
        let found = report(&h).row().unwrap().found.as_ref().unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        let (faces, lines) = drawn(world.body("Scan").unwrap(), found);
        assert!(faces.is_empty());
        assert_eq!(lines, [vec![Vec3::new(10., 0., 0.), end]]);
        assert_eq!(Vec3::from(found.at.unwrap()), middle);
        // Both sides get 10 mm of context. Fit allows for panels that cover part of the view.
        let room = Vec3::new(10., 10., 10.);
        let bounds = [middle - room, middle + room].into_iter().collect();
        let expected = h.app.fitted_bounds(before, &bounds);
        assert!(h.app.cam.target.distance(expected.target) < 1e-6);
        assert!((h.app.cam.distance - expected.distance).abs() < 1e-6);
    }
    assert_eq!(h.app.session.doc.to_json(), design);
}

/// A closed mesh is only checked for edge use, so the window cannot say Sound.
#[test]
fn a_mesh_body_is_never_called_sound() {
    use solidcraft_engine::doc::{FeatureKind, MeshData};
    let mut h = Harness::new();
    plain(&mut h, "Block", 0.0);
    let mesh = crate::open_meshing::session_world(&h.app.session).body("Block").unwrap().mesh().clone();
    let scan = MeshData {
        name: "Scan".into(),
        positions: mesh.positions.iter().flat_map(|p| [p.x + 20.0, p.y, p.z]).collect(),
        triangles: mesh.triangles.iter().flatten().copied().collect(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = (*h.app.session.doc).clone();
    doc.add_feature(FeatureKind::MeshImport { file: "scan.stl".into(), meshes: vec![scan] }, Some("Scan")).unwrap();
    h.app.session = Session::new(doc);
    open(&mut h, &[]);
    press(&mut h, CHECK);
    ended(&mut h);
    let r = report(&h);
    assert_eq!(r.answer(), Answer::NotFullyChecked);
    assert_eq!((r.not_checked().len(), r.not_checked()[0].body.as_str()), (1, "Scan"));
    assert!(says(&h, "Not fully checked: only edge use was checked on meshes") && !says(&h, "Sound"));
    press(&mut h, "dialog:row:not_checked:0");
    assert_eq!(report(&h).row, Some((Group::NotChecked as usize, 0)));
}

/// The design changed while its check ran: the worker is stopped, its answer never shows, and the
/// window says why there is none.
#[test]
fn a_changed_design_drops_the_check_that_runs() {
    let mut h = Harness::new();
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    padded(&mut h, "Block", 0.0);
    open(&mut h, &[]);
    press(&mut h, CHECK);
    let (shared, progress) = {
        let run = Arc::new(Run { shared: Arc::default(), progress: Arc::default(), page: Mutex::new(None) });
        let kept = (run.shared.clone(), run.progress.clone());
        // A check that is still at its first body, however fast this machine is.
        if let Some(Kind::CheckBody(CheckBody { report: Some(r), .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (r.run, r.answered, r.groups) = (Some(run), 0, Default::default());
        }
        kept
    };
    h.frame();
    assert!(!progress.is_cancelled());
    h.app.session.execute("solid.box", &json!({"corner": [60, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
    h.frames(2);
    assert!(progress.is_cancelled(), "the worker is told to stop");
    assert!(state(&h).report.is_none());
    assert!(says(&h, "The design changed. Check again."));
    drop(shared);
    press(&mut h, CHECK);
    ended(&mut h);
    assert_eq!((report(&h).names.len(), report(&h).answer()), (2, Answer::Usable(8)));
    assert!(!says(&h, "The design changed. Check again."));

    // An answer that stands goes the same way when the design changes.
    h.app.session.execute("solid.box", &json!({"corner": [80, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
    h.frames(2);
    assert!(state(&h).report.is_none() && says(&h, "The design changed. Check again."));
}

/// An import's own check may heal its bodies after they were checked here. The design is the same
/// then, and the answer goes all the same: its faces and edges are those of the body before. A
/// model evaluated again to the same bodies keeps it.
#[test]
fn a_body_healed_after_its_check_drops_the_answer() {
    let mut h = Harness::new();
    plain(&mut h, "Block", 0.0);
    let healed = h.app.session.model.state().body("Block").unwrap().body.clone();
    padded(&mut h, "Block 2", 50.0);
    open(&mut h, &[]);
    press(&mut h, CHECK);
    ended(&mut h);
    assert_eq!(report(&h).answer(), Answer::Usable(8));
    let design = Arc::downgrade(&h.app.session.doc);
    let evaluated = |h: &mut Harness, change: &dyn Fn(&mut ModelState)| {
        let last = h.app.session.model.results.last_mut().unwrap();
        let mut state = (*last.state).clone();
        change(&mut state);
        last.state = Arc::new(state);
        h.frames(2);
    };
    evaluated(&mut h, &|_| {});
    assert_eq!(report(&h).answer(), Answer::Usable(8), "the same bodies");
    evaluated(&mut h, &|state| state.bodies.last_mut().unwrap().body = healed.clone());
    assert!(design.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &h.app.session.doc)), "the design is the same");
    assert!(state(&h).report.is_none() && says(&h, "The design changed. Check again."));
}

/// The whole design has its hidden bodies checked too. One shows as long as a row of it is picked,
/// and is hidden again after: its own eye stays as it is.
#[test]
fn a_hidden_body_shows_while_its_row_is_picked() {
    let mut h = Harness::new();
    padded(&mut h, "Block", 0.0);
    padded(&mut h, "Hidden", 100.0);
    h.app.session.visibility.hidden_bodies.push("Hidden".into());
    open(&mut h, &[]);
    press(&mut h, CHECK);
    ended(&mut h);
    assert_eq!(report(&h).answer(), Answer::Usable(16));
    let pick = |h: &mut Harness, body: &str| {
        let rows = &report(h).groups[Group::Tiny as usize];
        // The first row or the last one: the list is scrolled all the way to it.
        let row = if rows[0].body == body { 0 } else { rows.len() - 1 };
        let over = scenario::rect_of("dialog:list:check_body").unwrap().center();
        h.call("ui.scroll", json!({"x": over.x, "y": over.y, "delta": if row == 0 { 3000 } else { -3000 }}));
        h.frames(60);
        press(h, &format!("dialog:row:tiny:{row}"));
        h.settle();
        assert_eq!(report(h).row().unwrap().body, body);
    };
    assert!(!h.app.body_drawn("Hidden"));
    pick(&mut h, "Hidden");
    assert!(h.app.body_drawn("Hidden") && !h.app.session.body_visible("Hidden"));
    pick(&mut h, "Block");
    assert!(!h.app.body_drawn("Hidden") && h.app.body_drawn("Block"));
    pick(&mut h, "Hidden");
    assert!(h.app.body_drawn("Hidden"));
    h.app.dialog = None;
    h.frames(2);
    assert!(!h.app.body_drawn("Hidden"), "closed, the view is as before");
}

/// Closing the window stops the worker.
#[test]
fn closing_the_window_stops_the_check() {
    let mut h = Harness::new();
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    plain(&mut h, "Block", 0.0);
    open(&mut h, &["Block"]);
    let progress = report(&h).run.as_ref().map(|r| r.progress.clone());
    press(&mut h, "dialog:cancel");
    assert!(h.app.dialog.is_none());
    assert!(progress.is_none_or(|p| p.is_cancelled()));
}

/// Errors come first, whatever body they are on, and count alone in the answer; what could not be
/// checked is said beside them. The list ends at 200 rows and says how many there are, and the
/// table has them all.
#[test]
fn errors_come_first_and_a_long_list_is_cut() {
    let mut h = Harness::new();
    plain(&mut h, "Block", 0.0);
    open(&mut h, &["Block"]);
    press(&mut h, CHECK);
    ended(&mut h);
    let note = |i: usize| json!({"kind": "short_edge", "severity": "note", "edge": i, "length_mm": 0.00042, "at": [1.0, -2.5, 3.0], "why": "shorter than 0.05 mm"});
    let many: Vec<Value> = (0..200).map(note).collect();
    let error = json!({"kind": "open_edge", "severity": "error", "edge": 3, "length_mm": 10.0, "at": [0.0, 0.0, 5.0], "why": "it has a face on one side only"});
    let first = json!({"bodies": [{"body": "Block", "closed": true, "errors": 0, "notes": 250, "findings": many, "findings_total": 250}]});
    let second = json!({"bodies": [{"body": "=Other", "closed": false, "errors": 1, "notes": 0, "findings": [error]}], "not_checked": [{"body": "=Other", "why": CANCELLED}]});
    let mut taken = report(&h).clone();
    taken.names = vec!["Block".into(), "=Other".into()];
    (taken.answered, taken.whole) = (0, [0; 3]);
    for (body, reply) in [("Block", first), ("=Other", second)] {
        taken.take(&h.app, Reply { body: body.into(), counts: Some([6, 12]), reply: Ok(reply) });
    }
    assert_eq!((taken.answer(), taken.whole), (Answer::Errors(1), [1, 6, 12]));
    if let Some(Kind::CheckBody(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        c.report = Some(taken);
    }
    h.frames(3);
    assert!(says(&h, "1 error") && says(&h, "Not fully checked: the check was canceled"));
    assert!(says(&h, "The first 200 of 252"));
    let (errors, tiny) = (scenario::rect_of("dialog:row:errors:0").unwrap(), scenario::rect_of("dialog:row:tiny:0").unwrap());
    assert!(errors.top() < tiny.top());
    // 0.42 µm is not shown as nothing.
    let shown = shown_row(&h.app, &report(&h).groups[Group::Tiny as usize][0], true);
    assert_eq!((shown.label.as_str(), shown.value.as_str()), ("Edge 0, Block", "0.00042 mm long"));
    let shown = shown_row(&h.app, &report(&h).groups[Group::Errors as usize][0], true);
    assert_eq!((shown.value.as_str(), shown.help.as_str()), ("Open edge", "Has a face on one side only"));

    // The next answer's list starts at its top, wherever this one was scrolled to.
    let first = || (scenario::rect_of("dialog:row:errors:0").unwrap(), scenario::rect_of("dialog:list:check_body").unwrap());
    let over = first().0.center();
    h.call("ui.scroll", json!({"x": over.x, "y": over.y, "delta": -300}));
    h.frames(60);
    let (row, list) = first();
    assert!(row.bottom() < list.top(), "{row:?} is scrolled out of {list:?}");
    if let Some(Kind::CheckBody(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        c.report.as_mut().unwrap().started += 1.0;
    }
    h.frames(3);
    let (row, list) = first();
    assert!(list.contains_rect(row), "{row:?} is in {list:?}");

    // The first click scrolls to the button.
    press(&mut h, COPY);
    let mut copied = tap(&mut h, COPY);
    assert_eq!(copied.len(), 1, "one click copies once");
    let table = copied.remove(0);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(lines.len(), 1 + 1 + 200 + 1);
    assert!(lines.iter().all(|l| l.split('\t').count() == 12));
    assert_eq!(lines[1], "'=Other\topen_edge\terror\t3\t\t10\t\t\t0\t0\t5\tit has a face on one side only");
    assert_eq!(lines[2], "Block\tshort_edge\tnote\t0\t\t0.00042\t\t\t1\t-2.5\t3\tshorter than 0.05 mm");
    assert_eq!(lines[202], "'=Other\tnot_checked\t\t\t\t\t\t\t\t\t\tthe check was cancelled");
}

/// Repair Part is offered beside a part the kernel's check fails, which is what it heals, and for
/// that part alone: not for a cube whose file left a face out, nor for notes. Nothing is repaired
/// until it is pressed.
#[test]
fn repair_part_is_offered_for_what_it_heals() {
    const REPAIR: &str = "dialog:action:check_body_repair";
    let mut h = Harness::new();
    padded(&mut h, "Padded", -100.0);
    let (block, cube) = (h.dir.join("block.step"), h.dir.join("cube.step"));
    std::fs::copy(solidcraft_engine::kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH, &block).unwrap();
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"corner": [60, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Cube"})).unwrap();
    s.execute("file.export_step", &json!({"path": cube})).unwrap();
    // The file's closed shell without its first face.
    let text = std::fs::read_to_string(&cube).unwrap();
    let (before, shell) = text.split_once("CLOSED_SHELL").unwrap();
    let (name, faces) = shell.split_once("(#").unwrap();
    let faces = faces.split_once(',').unwrap().1;
    std::fs::write(&cube, format!("{before}CLOSED_SHELL{name}({faces}")).unwrap();
    for path in [&cube, &block] {
        h.app.run("file.insert_step", json!({"path": path})).unwrap();
    }
    while h.app.session.model.checking_imports() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    h.app.session.settle_import_checks();
    let features = h.app.session.doc.features.len();

    open(&mut h, &["Padded", "Cube"]);
    press(&mut h, CHECK);
    ended(&mut h);
    assert_eq!(report(&h).answer(), Answer::Errors(4));
    assert!(scenario::rect_of(REPAIR).is_none(), "open edges and notes are not what it heals");

    h.app.dialog = None;
    open(&mut h, &[]);
    press(&mut h, CHECK);
    ended(&mut h);
    assert!(matches!(report(&h).answer(), Answer::Errors(n) if n > 4), "{:?}", report(&h));
    assert_eq!(report(&h).repairable, ["Bloco"]);
    assert!(scenario::rect_of(REPAIR).is_some());
    assert_eq!(h.app.session.doc.features.len(), features, "nothing is repaired on its own");
}

/// A limit counts from the frame it is typed in: neither the answer for the last one nor its list is
/// drawn beside it, and a check that runs for the last one is stopped. The pad is 0.01 mm thick, so
/// it is tiny below 0.05 mm and not below 0.005 mm.
#[test]
fn a_typed_limit_drops_the_answer_in_the_same_frame() {
    // All that is in the field replaced, in one frame.
    let typed = |h: &mut Harness, text: &str| {
        tap(h, "dialog:widget:Tiny is below");
        let all = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        h.frame_with(vec![all, egui::Event::Text(text.into())]);
        assert_eq!(state(h).tiny, text);
    };
    let mut h = Harness::new();
    padded(&mut h, "Block", 0.0);
    open(&mut h, &["Block"]);
    typed(&mut h, "0.005 mm");
    press(&mut h, CHECK);
    ended(&mut h);
    assert!(says(&h, "Sound"));

    typed(&mut h, "0.05 mm");
    assert!(!says(&h, "Sound") && scenario::rect_of(CHECK).is_some(), "sound was about 0.005 mm");
    press(&mut h, CHECK);
    ended(&mut h);
    assert!(says(&h, "Usable, 8 notes") && scenario::rect_of("dialog:row:tiny:0").is_some());

    typed(&mut h, "0.005 mm");
    assert!(!says(&h, "Usable, 8 notes") && scenario::rect_of("dialog:row:tiny:0").is_none(), "the notes were about 0.05 mm");
    press(&mut h, CHECK);
    ended(&mut h);
    let run = Arc::new(Run { shared: Arc::default(), progress: Arc::default(), page: Mutex::new(None) });
    let progress = run.progress.clone();
    // A check that is still at its first body, however fast this machine is.
    if let Some(Kind::CheckBody(CheckBody { report: Some(r), .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (r.run, r.answered) = (Some(run), 0);
    }
    h.frame();
    assert!(says(&h, "Cancel") && !progress.is_cancelled());
    typed(&mut h, "0.05 mm");
    assert!(progress.is_cancelled() && state(&h).report.is_none(), "the worker is told to stop");
}

/// A limit the command would refuse is said in the window, and nothing is checked with it.
#[test]
fn a_limit_out_of_range_checks_nothing() {
    let mut h = Harness::new();
    plain(&mut h, "Block", 0.0);
    open(&mut h, &["Block"]);
    for text in ["0", "-1 mm", "", "NaN", "2 km", "1e400"] {
        if let Some(Kind::CheckBody(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            c.tiny = text.into();
        }
        h.frames(2);
        assert!(says(&h, "Enter a length above 0 and at most 1 km"), "{text:?}");
        press(&mut h, CHECK);
        assert!(state(&h).report.is_none(), "{text:?}");
    }
}
