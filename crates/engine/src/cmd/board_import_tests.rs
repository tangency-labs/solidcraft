use cad_geom::det::DetMath;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_io::{DrillArc, DrillHit, DrillSlot, Drills, Geom2};
use solidcraft_kernel::api::record::{Vec2, Vec3};

use super::{Board, Finish, Origin, build_board, trace_steps};
use crate::Session;
use crate::schema::board_import::BoardImportResult;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// The outline of a `w` by `h` board with its lower-left corner at `at`.
fn rectangle(at: Vec2, w: f64, h: f64) -> Vec<Geom2> {
    let (a, b, c, d) = (at, at + v(w, 0.0), at + v(w, h), at + v(0.0, h));
    vec![Geom2::Line(a, b), Geom2::Line(b, c), Geom2::Line(c, d), Geom2::Line(d, a)]
}

fn hits(at: &[(f64, f64)], diameter: f64) -> Vec<DrillHit> {
    at.iter().map(|(x, y)| DrillHit { at: v(*x, *y), diameter, plated: Some(true), via: None }).collect()
}

fn build(s: &mut Session, outline: &[Geom2], drills: &Drills, thickness: f64, origin: Origin) -> BoardImportResult {
    let board = Board {
        outline,
        drills,
        thickness,
        name: "PCB",
        origin,
        outline_file: "pcb-Edge_Cuts.gm1",
        drill_files: &[],
        layers: &[],
        finish: Finish::Hasl,
    };
    build_board(s, &board, Vec::new()).unwrap_or_else(|e| panic!("{e}"))
}

/// The component's properties, by key.
fn property(s: &Session, component: u64, key: &str) -> Option<String> {
    s.doc.components.iter().find(|c| c.id == component).and_then(|c| c.properties.get(key).cloned())
}

/// Whether the sketch, the extrude and the body are all in `component`.
fn all_in(s: &Session, r: &BoardImportResult) -> bool {
    let in_it = |id: u64| s.doc.feature(id).is_some_and(|f| f.component == r.component);
    let st = s.model.state();
    let body = st.bodies.iter().find(|b| b.name == r.body).is_some_and(|b| s.doc.model_body_component(b) == r.component);
    in_it(r.sketch) && in_it(r.feature) && body
}

fn volume(s: &mut Session) -> f64 {
    let m = s.execute("inspect.measure", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-3 * want.abs().max(1.0), "volume {got}, expected {want}");
}

/// The four mounting holes of a 30 by 20 mm board: 3.2 mm, 3.5 mm in from each edge.
const CORNERS: [(f64, f64); 4] = [(3.5, 3.5), (26.5, 3.5), (3.5, 16.5), (26.5, 16.5)];

/// A 30 by 20 mm board with four 3.2 mm holes is one body of the board's volume less the holes',
/// in a new component named after the board that holds the sketch `Outline`, the extrude and the
/// body `Board`, with properties naming the files; building it adds no undo step of its own (the
/// command that runs it is the one step) and leaves the active component as it was.
#[test]
fn a_board_with_four_holes_has_the_volume_of_the_board_less_the_holes() {
    let mut s = Session::default();
    let undo = s.undo.len();
    let drills = Drills { hits: hits(&CORNERS, 3.2), ..Drills::default() };
    let r = build(&mut s, &rectangle(Vec2::ZERO, 30.0, 20.0), &drills, 1.6, Origin::File);
    assert_eq!((r.holes, r.slots, r.skipped, r.bodies.len()), (4, 0, 0, 1), "{r:?}");
    assert_eq!((r.body.as_str(), r.component_name.as_str()), ("Board", "PCB"));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    near(volume(&mut s), 30.0 * 20.0 * 1.6 - 4.0 * PI * 1.6 * 1.6 * 1.6);
    assert_eq!(s.doc.feature(r.sketch).map(|f| f.name.as_str()), Some("Outline"));
    assert!(all_in(&s, &r), "{r:?}");
    assert_eq!(property(&s, r.component, "pcb.outline").as_deref(), Some("pcb-Edge_Cuts.gm1"));
    assert_eq!(property(&s, r.component, "pcb.thickness").as_deref(), Some("1.6"));
    assert_eq!(property(&s, r.component, "pcb.drills"), None, "no drill files were given");
    assert!(s.active_sketch.is_none() && s.active_component == 0);
    assert_eq!(s.undo.len(), undo, "the inner steps push no undo steps");
    assert_eq!(s.model.state().bodies.iter().filter(|b| b.name == "Board").count(), 1);
    // It looks like a made board: laminate for the body, a look set on some of its faces (the
    // solder mask on top and bottom, copper in the plated holes).
    let chain = s.execute("appearance.chain", &json!({"target": {"body": "Board"}})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(chain["active"], json!("material"), "{chain}");
    let faces = &s.doc.appearances.faces;
    assert_eq!(faces.iter().filter(|f| f.body == "Board").count(), 2 + 4, "top, bottom and four plated walls: {faces:?}");
    // On the evaluated board, the faces seen at those points are the ones coloured.
    s.refresh();
    let st = s.model.state();
    let board = st.bodies.iter().find(|b| b.name == "Board").unwrap_or_else(|| panic!("no Board"));
    let colours = s.doc.face_colors(board);
    for (z, want) in [(1.6, [0x1d, 0x6b, 0x40]), (0.0, [0x1d, 0x6b, 0x40])] {
        let face = solidcraft_doc::appearance::face_index_at(board, Vec3::new(15.0, 10.0, z)).unwrap_or_else(|| panic!("no face at z {z}"));
        let look = colours.iter().find(|(i, _)| *i == face).map(|(_, l)| l.color);
        assert_eq!(look, Some(want), "the mask at z {z}: {colours:?}");
    }
}

const RECTANGLE_GERBER: &str = "\
G04 A 30 by 20 mm board outline at (100, 50), hand-written*
%FSLAX46Y46*%
%MOMM*%
%ADD10C,0.100000*%
D10*
X100000000Y50000000D02*
X130000000Y50000000D01*
X130000000Y70000000D01*
X100000000Y70000000D01*
X100000000Y50000000D01*
M02*
";

const CORNER_DRILLS: &str = "M48\nMETRIC\nT1C3.200\n%\nG90\nG05\nT1\nX103.5Y53.5\nX126.5Y53.5\nX103.5Y66.5\nX126.5Y66.5\nM30\n";

/// The command end to end, from the files: the board is built, one undo step removes the
/// component and everything in it, and redo brings it back. A file that can't be read leaves no
/// component behind.
#[test]
fn inserting_a_board_from_its_files_is_one_undo_step() {
    let dir = std::env::temp_dir().join(format!("solidcraft-board-import-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let outline = dir.join("pcb-Edge_Cuts.gm1");
    let drills = dir.join("pcb-PTH.drl");
    std::fs::write(&outline, RECTANGLE_GERBER).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&drills, CORNER_DRILLS).unwrap_or_else(|e| panic!("{e}"));
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [0, -20, 0]})).unwrap_or_else(|e| panic!("{e}"));
    let (features, components, undo) = (s.doc.features.len(), s.doc.components.len(), s.undo.len());
    let p = json!({"outline": outline.to_string_lossy(), "drills": [drills.to_string_lossy()], "origin": "corner", "thickness": 1.2});
    let r = s.execute("file.insert_gerber", &p).unwrap_or_else(|e| panic!("{e}"));
    let typed = BoardImportResult {
        component: r["component"].as_u64().unwrap_or(0),
        component_name: r["component_name"].as_str().unwrap_or("").into(),
        sketch: r["sketch"].as_u64().unwrap_or(0),
        feature: r["feature"].as_u64().unwrap_or(0),
        body: r["body"].as_str().unwrap_or("").into(),
        bodies: Vec::new(),
        holes: 0,
        vias: 0,
        slots: 0,
        skipped: 0,
        thickness: 0.0,
        offset: [0.0, 0.0],
        layer_sketches: Vec::new(),
        prints: Vec::new(),
        warnings: Vec::new(),
        param_warnings: Vec::new(),
    };
    assert_eq!(
        (r["holes"].as_u64(), r["component_name"].as_str(), r["offset"].clone()),
        (Some(4), Some("pcb-Edge_Cuts"), json!([-100.0, -50.0])),
        "{r}"
    );
    assert!(all_in(&s, &typed), "{r}");
    assert_eq!(property(&s, typed.component, "pcb.drills").as_deref(), Some("pcb-PTH.drl"));
    assert_eq!(property(&s, typed.component, "pcb.thickness").as_deref(), Some("1.2"));
    near(volume(&mut s), 125.0 + (600.0 - 4.0 * PI * 1.6 * 1.6) * 1.2);
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((s.doc.features.len(), s.doc.components.len()), (features, components), "undo removes the whole board");
    near(volume(&mut s), 125.0);
    s.execute("edit.redo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    assert!(all_in(&s, &typed));
    // A drill file that isn't there: refused, and nothing is left of the board.
    s.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let missing = json!({"outline": outline.to_string_lossy(), "drills": [dir.join("gone.drl").to_string_lossy()]});
    let e = s.execute("file.insert_gerber", &missing).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("gone.drl"), "{e}");
    assert_eq!((s.doc.features.len(), s.doc.components.len(), s.active_component), (features, components, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A board's folder is one set: picking any file in it finds the outline, the drills and the
/// layers by their names, and the job file gives the thickness and finish. `file.gerber_files`
/// says beforehand what will be used. A file named in `outline` is looked up in the set.
#[test]
fn a_boards_folder_is_inserted_as_one_set() {
    let dir = std::env::temp_dir().join(format!("solidcraft-board-set-{}", std::process::id())).join("Treasure");
    let _ = std::fs::create_dir_all(&dir);
    let head = "%FSLAX46Y46*%%MOMM*%";
    let copper = format!("{head}%ADD10R,2X2*%D10*X110000000Y60000000D03*M02*");
    let job = r#"{"GeneralSpecs": {"BoardThickness": 1.0, "Finish": "ENIG"}}"#;
    for (name, text) in [
        ("Gerber_BoardOutlineLayer.GKO", RECTANGLE_GERBER),
        ("Drill_PTH_Through.DRL", CORNER_DRILLS),
        ("Gerber_TopLayer.GTL", copper.as_str()),
        ("board-job.gbrjob", job),
        ("readme.txt", "not a layer"),
    ] {
        std::fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("{e}"));
    }
    let picked = dir.join("Gerber_TopLayer.GTL").to_string_lossy().into_owned();
    let mut s = Session::default();
    let files = s.execute("file.gerber_files", &json!({"path": picked})).unwrap_or_else(|e| panic!("{e}"));
    let roles: Vec<(String, String)> = files["files"]
        .as_array()
        .map(|a| a.iter().map(|f| (f["name"].as_str().unwrap_or("").into(), f["role"].as_str().unwrap_or("").into())).collect())
        .unwrap_or_default();
    assert_eq!(
        roles,
        [
            ("Drill_PTH_Through.DRL".to_string(), "drill".to_string()),
            ("Gerber_BoardOutlineLayer.GKO".into(), "outline".into()),
            ("Gerber_TopLayer.GTL".into(), "top_copper".into()),
        ],
        "{files}"
    );
    assert_eq!(
        (files["thickness"].as_f64(), files["finish"].as_str(), files["name"].as_str()),
        (Some(1.0), Some("enig"), Some("Treasure")),
        "{files}"
    );
    let r = s.execute("file.insert_gerber", &json!({"set": picked})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((r["holes"].as_u64(), r["thickness"].as_f64(), r["component_name"].as_str()), (Some(4), Some(1.0), Some("Treasure")), "{r}");
    assert_eq!(r["layer_sketches"].as_array().map(Vec::len), Some(1), "{r}");
    let component = r["component"].as_u64().unwrap_or(0);
    assert_eq!(property(&s, component, "pcb.outline").as_deref(), Some("Gerber_BoardOutlineLayer.GKO"));
    assert_eq!(property(&s, component, "pcb.top_copper").as_deref(), Some("Gerber_TopLayer.GTL"));
    // A name not in the set is refused, naming it.
    let e = s.execute("file.insert_gerber", &json!({"set": picked, "outline": "gone.gko"})).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("gone.gko"), "{e}");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap_or(&dir));
}

/// A folder with more drill files than one insert reads (16) still inserts, and the reply names
/// the drill files left out, so their missing holes are not a surprise.
#[test]
fn drill_files_past_the_most_one_insert_reads_are_named() {
    let dir = std::env::temp_dir().join(format!("solidcraft-board-drills-{}", std::process::id())).join("Many");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("Gerber_BoardOutlineLayer.GKO"), RECTANGLE_GERBER).unwrap_or_else(|e| panic!("{e}"));
    for i in 0..18 {
        std::fs::write(dir.join(format!("Drill_{i:02}.DRL")), CORNER_DRILLS).unwrap_or_else(|e| panic!("{e}"));
    }
    let picked = dir.join("Gerber_BoardOutlineLayer.GKO").to_string_lossy().into_owned();
    let mut s = Session::default();
    let r = s.execute("file.insert_gerber", &json!({"set": picked})).unwrap_or_else(|e| panic!("{e}"));
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("18 drill files") && warnings.contains("Drill_16.DRL") && warnings.contains("Drill_17.DRL"), "{warnings}");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap_or(&dir));
}

/// `thickness` is how far the board is extruded.
#[test]
fn the_thickness_is_the_boards() {
    for t in [0.8, 3.0] {
        let mut s = Session::default();
        let r = build(&mut s, &rectangle(Vec2::ZERO, 30.0, 20.0), &Drills::default(), t, Origin::File);
        assert_eq!(r.thickness, t);
        near(volume(&mut s), 600.0 * t);
    }
}

/// A routed slot is cut as its outline: two sides and a half circle round each end.
#[test]
fn a_slot_is_cut_through_the_board() {
    let mut s = Session::default();
    let drills = Drills { slots: vec![DrillSlot { a: v(10.0, 10.0), b: v(20.0, 12.0), diameter: 2.0, plated: None }], ..Drills::default() };
    let r = build(&mut s, &rectangle(Vec2::ZERO, 30.0, 20.0), &drills, 1.6, Origin::File);
    assert_eq!((r.holes, r.slots, r.skipped), (0, 1, 0), "{r:?}");
    let length = (10.0f64 * 10.0 + 2.0 * 2.0).sqrt();
    near(volume(&mut s), (600.0 - (length * 2.0 + PI)) * 1.6);
}

/// A slot routed along an arc is cut as its exact outline: two concentric arcs and a half circle
/// round each end. One that would cross the board's edge is skipped with a warning.
#[test]
fn a_curved_slot_is_cut_through_the_board() {
    let mut s = Session::default();
    let arc = |radius: f64| DrillArc { c: v(15.0, 10.0), a: v(15.0 + radius, 10.0), b: v(15.0 - radius, 10.0), diameter: 2.0, plated: None };
    let drills = Drills { arcs: vec![arc(5.0), arc(9.5)], ..Drills::default() };
    let r = build(&mut s, &rectangle(Vec2::ZERO, 30.0, 20.0), &drills, 1.6, Origin::File);
    assert_eq!((r.holes, r.slots, r.skipped), (0, 1, 1), "{r:?}");
    assert!(r.warnings.join("\n").contains("curved slot from (24.5, 10) to (5.5, 10)"), "{:?}", r.warnings);
    // Half an annulus from radius 4 to 6, and a whole 2 mm disc from the two end caps.
    near(volume(&mut s), (600.0 - (PI / 2.0 * (36.0 - 16.0) + PI)) * 1.6);
}

/// `origin: corner` moves the board's lower-left corner to the origin; `file` keeps the files'
/// coordinates. The holes move with the board.
#[test]
fn the_board_is_placed_at_the_origin_or_where_the_files_put_it() {
    for (origin, offset, lo) in [(Origin::Corner, [-100.0, -50.0], (0.0, 0.0)), (Origin::File, [0.0, 0.0], (100.0, 50.0))] {
        let mut s = Session::default();
        let drills = Drills { hits: hits(&[(105.0, 55.0)], 2.0), ..Drills::default() };
        let r = build(&mut s, &rectangle(v(100.0, 50.0), 30.0, 20.0), &drills, 1.6, origin);
        assert_eq!((r.offset, r.holes), (offset, 1), "{origin:?}");
        let st = s.model.state();
        let sk = &st.sketch(r.sketch).unwrap_or_else(|| panic!("no sketch")).sketch;
        // The sketch's own origin point is at (0, 0) either way, so look for the board's corners.
        let has = |x: f64, y: f64| sk.points.iter().any(|p| (p.pos.x - x).abs() < 1e-9 && (p.pos.y - y).abs() < 1e-9);
        assert!(has(lo.0, lo.1) && has(lo.0 + 30.0, lo.1 + 20.0), "{origin:?}: the board's corners");
        assert!(has(105.0 + offset[0], 55.0 + offset[1]), "{origin:?}: the hole moved with the board");
    }
}

/// A hole outside the board, or across its edge, is skipped with a warning naming it; the board
/// is built with the rest. Overlapping holes are cut as one.
#[test]
fn holes_off_the_board_are_skipped_with_a_warning_and_overlapping_ones_are_fine() {
    let mut s = Session::default();
    let mut drills = Drills { hits: hits(&[(40.0, 10.0), (0.5, 10.0), (10.0, 10.0), (12.0, 10.0)], 4.0), ..Drills::default() };
    drills.slots.push(DrillSlot { a: v(25.0, 25.0), b: v(25.0, 30.0), diameter: 1.0, plated: None });
    let r = build(&mut s, &rectangle(Vec2::ZERO, 30.0, 20.0), &drills, 1.6, Origin::File);
    assert_eq!((r.holes, r.slots, r.skipped), (2, 0, 3), "{r:?}");
    let all = r.warnings.join("\n");
    assert!(all.contains("4 mm hole at (40, 10)") && all.contains("(0.5, 10)") && all.contains("slot from (25, 25) to (25, 30)"), "{all}");
    // Two 4 mm holes 2 mm apart: their union is two discs less the lens they share.
    let (r2, d) = (2.0f64, 2.0f64);
    let lens = 2.0 * r2 * r2 * (d / (2.0 * r2)).det_acos() - (d / 2.0) * (4.0 * r2 * r2 - d * d).sqrt();
    near(volume(&mut s), (600.0 - (2.0 * PI * r2 * r2 - lens)) * 1.6);
}

/// A board with rounded corners (arcs) and a cut-out (a loop inside the outline): the cut-out is
/// a hole, a hole in it or in a corner's cut-away is skipped.
#[test]
fn arcs_and_cut_outs_shape_the_board() {
    let r = 2.0;
    let (w, h) = (30.0, 20.0);
    let mut outline = vec![
        Geom2::Line(v(r, 0.0), v(w - r, 0.0)),
        Geom2::Arc { c: v(w - r, r), a: v(w - r, 0.0), b: v(w, r) },
        Geom2::Line(v(w, r), v(w, h - r)),
        Geom2::Arc { c: v(w - r, h - r), a: v(w, h - r), b: v(w - r, h) },
        Geom2::Line(v(w - r, h), v(r, h)),
        Geom2::Arc { c: v(r, h - r), a: v(r, h), b: v(0.0, h - r) },
        Geom2::Line(v(0.0, h - r), v(0.0, r)),
        Geom2::Arc { c: v(r, r), a: v(0.0, r), b: v(r, 0.0) },
    ];
    outline.extend(rectangle(v(10.0, 5.0), 10.0, 10.0));
    let drills = Drills { hits: hits(&[(0.3, 0.3), (15.0, 10.0), (5.0, 10.0)], 0.6), ..Drills::default() };
    let mut s = Session::default();
    let b = build(&mut s, &outline, &drills, 1.6, Origin::File);
    assert_eq!((b.holes, b.skipped), (1, 2), "{b:?}");
    let area = w * h - 4.0 * (r * r - PI * r * r / 4.0) - 100.0 - PI * 0.3 * 0.3;
    near(volume(&mut s), area * 1.6);
}

/// #22607: an outline drawn twice, once with each of two tools, as Eagle writes it: a rounded
/// board whose corners are arcs, with a round cut-out. Each arc and circle drawn twice is one edge,
/// as a line drawn twice is, also where one tool draws a corner in short steps; the board builds.
#[test]
fn an_outline_drawn_twice_with_arcs_at_its_corners_builds_once() {
    let (w, h, r) = (34.0, 16.0, 1.0);
    let corners = [(v(w - r, r), -PI / 2.0), (v(w - r, h - r), 0.0), (v(r, h - r), PI / 2.0), (v(r, r), PI)];
    let at = |c: Vec2, angle: f64| c + v(angle.det_cos(), angle.det_sin()) * r;
    let mut once = Vec::new();
    let mut stepped = Vec::new();
    for (k, (c, from)) in corners.into_iter().enumerate() {
        let (a, b) = (at(c, from), at(c, from + PI / 2.0));
        once.push(Geom2::Arc { c, a, b });
        stepped.extend((0..20).map(|n| Geom2::Line(at(c, from + PI / 40.0 * n as f64), at(c, from + PI / 40.0 * (n + 1) as f64))));
        let (next, next_from) = corners[(k + 1) % 4];
        let side = Geom2::Line(b, at(next, next_from));
        once.push(side.clone());
        stepped.push(side);
    }
    let hole = Geom2::Circle(v(10.0, 8.0), 1.5);
    let area = w * h - (4.0 - PI) * r * r - PI * 1.5 * 1.5;
    for (name, second) in [("the same arcs", &once), ("corners in steps", &stepped)] {
        let mut outline = once.clone();
        outline.push(hole.clone());
        outline.extend(second.iter().cloned());
        outline.push(hole.clone());
        let mut s = Session::default();
        let b = build(&mut s, &outline, &Drills::default(), 1.6, Origin::File);
        assert!(b.warnings.iter().any(|w| w.contains("drawn twice were used once")), "{name}: {:?}", b.warnings);
        near(volume(&mut s), area * 1.6);
    }
    // Two half circles between the same two points are a whole circle, not one arc drawn twice.
    let mut halves = rectangle(Vec2::ZERO, 30.0, 20.0);
    halves.push(Geom2::Arc { c: v(15.0, 10.0), a: v(17.0, 10.0), b: v(13.0, 10.0) });
    halves.push(Geom2::Arc { c: v(15.0, 10.0), a: v(13.0, 10.0), b: v(17.0, 10.0) });
    let mut s = Session::default();
    let _ = build(&mut s, &halves, &Drills::default(), 1.6, Origin::File);
    near(volume(&mut s), (600.0 - PI * 4.0) * 1.6);
}

/// An outline that doesn't close is refused, naming the gap; one with nothing on it too. The
/// design is not touched.
#[test]
fn an_open_outline_is_refused_naming_the_gap() {
    let mut s = Session::default();
    let mut outline = rectangle(Vec2::ZERO, 30.0, 20.0);
    outline[3] = Geom2::Line(v(0.0, 20.0), v(0.0, 0.5));
    let board = Board {
        outline: &outline,
        drills: &Drills::default(),
        thickness: 1.6,
        name: "PCB",
        origin: Origin::File,
        outline_file: "pcb.gm1",
        drill_files: &[],
        layers: &[],
        finish: Finish::Hasl,
    };
    let e = build_board(&mut s, &board, Vec::new()).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("not closed") && e.contains("gap of 0.5 mm") && e.contains("(0, 0.5)") && e.contains("(0, 0)"), "{e}");
    let empty = Board { outline: &[Geom2::Point(Vec2::ZERO)], ..board };
    let e = build_board(&mut s, &empty, Vec::new()).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("draws nothing"), "{e}");
    assert!(s.doc.features.is_empty() && s.doc.components.is_empty(), "nothing was added");
    // A 0.01 mm slip, as old files have, is closed with a line and a warning.
    let mut slipped = rectangle(Vec2::ZERO, 30.0, 20.0);
    slipped[3] = Geom2::Line(v(0.0, 20.0), v(0.0, 0.01));
    let r = build_board(&mut s, &Board { outline: &slipped, ..board }, Vec::new()).unwrap_or_else(|e| panic!("{e}"));
    assert!(r.warnings.iter().any(|w| w.contains("closed a gap of 0.01 mm")), "{:?}", r.warnings);
}

/// A drill file that doesn't give its number format, written with one more decimal place than
/// the usual guess, is read so its holes land on the board, saying so.
#[test]
fn a_drill_file_without_its_number_format_is_read_to_fit_the_board() {
    let mut s = Session::default();
    let drill = "M48
METRIC
T1C1.0
%
T1
X1100000Y600000
M30
";
    let r = s.execute("file.insert_gerber", &json!({"outline_text": RECTANGLE_GERBER, "drills_text": drill})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["holes"], 1, "{r}");
    assert!(r["warnings"].to_string().contains("read with 4, not the usual 3"), "{r}");
}

/// Bad parameters are refused before any file is read, saying what is wrong.
#[test]
fn bad_parameters_are_refused() {
    let mut s = Session::default();
    let square = "%MOMM*%\nD10*\nX0Y0D02*\nX10000000Y0D01*\nM02*\n";
    let cases: [(Value, &str); 14] = [
        (json!({}), "give `outline`"),
        (json!({"outline": "a.gm1", "outline_text": square}), "not both"),
        (json!({"outline_text": square, "thickness": 0}), "`thickness`"),
        (json!({"outline_text": square, "thickness": -1}), "`thickness`"),
        (json!({"outline_text": square, "thickness": 25}), "`thickness`"),
        (json!({"outline_text": square, "thickness": "thick"}), "`thickness`"),
        (json!({"outline_text": square, "origin": "middle"}), "`origin`"),
        (json!({"outline_text": 5}), "`outline_text`"),
        (json!({"outline_text": square, "drills": [3]}), "`drills`"),
        (json!({"outline_text": square, "drills_text": vec![square; 17]}), "at most 16"),
        (json!({"outline_text": square, "layers": ["a.gtl"]}), "`layers` must be an object"),
        (json!({"outline_text": square, "layers": {"inner_copper": "a.g2"}}), "no layer `inner_copper`"),
        (json!({"outline_text": square, "layers": {"top_copper": "a.gtl"}, "layers_text": {"top_copper": square}}), "given twice"),
        (json!({"outline_text": square, "finish": "osp"}), "`finish`"),
    ];
    for (p, want) in cases {
        let e = s.execute("file.insert_gerber", &p).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(want), "{p}: {e}");
    }
    let e = s.execute("file.insert_gerber", &json!({"outline": "/nonexistent/board-Edge_Cuts.gm1"})).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("board-Edge_Cuts.gm1"), "{e}");
    assert!(s.doc.features.is_empty() && s.undo.is_empty(), "a refused insert changes nothing");
}

/// Copper, mask and silkscreen layers become hidden sketches in the board's component, and the top
/// gets its printed look as an image on the top face.
#[test]
fn layers_become_hidden_sketches_and_a_printed_look() {
    let mut s = Session::default();
    let head = "%FSLAX46Y46*%%MOMM*%";
    // A 2 mm square pad at (110, 60) and a 0.5 mm trace from it.
    let copper = format!("{head}%ADD10R,2X2*%%ADD11C,0.5*%D10*X110000000Y60000000D03*D11*X110000000Y60000000D02*X120000000Y60000000D01*M02*");
    let mask = format!("{head}%ADD10R,2.2X2.2*%D10*X110000000Y60000000D03*M02*");
    let silk = format!("{head}%ADD10C,0.2*%D10*X105000000Y55000000D02*X125000000Y55000000D01*M02*");
    let p = json!({"outline_text": RECTANGLE_GERBER, "layers_text": {"top_copper": copper, "top_mask": mask, "top_silk": silk}, "finish": "enig"});
    let r = s.execute("file.insert_gerber", &p).unwrap_or_else(|e| panic!("{e}"));
    let ids: Vec<u64> = r["layer_sketches"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    assert_eq!(ids.len(), 3, "{r}");
    assert!(ids.iter().all(|id| s.visibility.hidden_sketches.contains(id)), "the layer sketches are hidden");
    assert_eq!(r["prints"], json!(["Top print"]), "{r}");
    let canvas = s.doc.canvases.iter().find(|c| c.name == "Top print").unwrap_or_else(|| panic!("no Top print"));
    // The image covers the 30 by 20 mm board at 20 pixels a mm.
    assert_eq!((canvas.pixels, canvas.width), ([600, 400], 30.0), "{canvas:?}");
    let component = s.doc.components.iter().find(|c| c.id == r["component"].as_u64().unwrap_or(0)).unwrap_or_else(|| panic!("no component"));
    assert_eq!(component.properties.get("pcb.top_mask").map(String::as_str), Some("top mask text"));
    assert_eq!(canvas.component, component.id);
}

/// A dense copper layer is split over sketches by the points its shapes add, not by how many
/// shapes it has: 3,500 separate traces (6 points each, more than one sketch holds) are all kept.
#[test]
fn a_dense_layer_is_split_over_sketches_by_its_points() {
    let mut s = Session::default();
    let mut copper = String::from("%FSLAX46Y46*%%MOMM*%%ADD11C,0.1*%D11*");
    for i in 0..70 {
        for j in 0..50 {
            let (x, y) = (101_000_000 + i * 400_000, 50_500_000 + j * 380_000);
            copper.push_str(&format!("X{x}Y{y}D02*X{}Y{y}D01*", x + 150_000));
        }
    }
    copper.push_str("M02*");
    let r = s
        .execute("file.insert_gerber", &json!({"outline_text": RECTANGLE_GERBER, "layers_text": {"top_copper": copper}}))
        .unwrap_or_else(|e| panic!("{e}"));
    let warnings = r["warnings"].to_string();
    assert!(!warnings.contains("could not be kept") && !warnings.contains("left out"), "{warnings}");
    let ids: Vec<u64> = r["layer_sketches"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    assert!(ids.len() >= 2, "{r}");
    let state = s.model.state();
    let curves: usize = ids.iter().filter_map(|id| state.sketch(*id)).map(|k| k.sketch.curves.len()).sum();
    assert_eq!(curves, 3500 * 4, "every trace is kept, two lines and two arcs each");
}

/// Vias are kept in a hidden sketch and drawn, not cut: a hole the drill file marks as a via,
/// whatever its size, and an unmarked plated one of 0.5 mm or less. A marked component hole and
/// an unplated one are cut however small.
#[test]
fn vias_are_kept_in_a_sketch_not_cut() {
    let mut s = Session::default();
    let hole = |x: f64, diameter: f64, plated: Option<bool>, via: Option<bool>| DrillHit { at: v(x, 5.0), diameter, plated, via };
    let drills = Drills {
        hits: vec![
            hole(5.0, 0.4, Some(true), None),
            hole(10.0, 1.0, Some(true), Some(true)),
            hole(15.0, 0.4, Some(true), Some(false)),
            hole(20.0, 0.4, Some(false), None),
        ],
        ..Drills::default()
    };
    let r = build(&mut s, &rectangle(Vec2::ZERO, 30.0, 20.0), &drills, 1.6, Origin::File);
    assert_eq!((r.holes, r.vias), (2, 2), "{r:?}");
    assert_eq!(r.layer_sketches.len(), 1, "{r:?}");
    assert!(r.layer_sketches.iter().all(|id| s.visibility.hidden_sketches.contains(id)), "the vias' sketch is hidden");
    near(volume(&mut s), (600.0 - 2.0 * PI * 0.2 * 0.2) * 1.6);
}

/// An outline whose rounded corners are drawn as hundreds of tiny lines, as some writers do, is
/// read as the four lines and four arcs it traces, and builds the same board.
#[test]
fn an_outline_drawn_in_tiny_steps_is_read_as_its_arcs() {
    let (w, h, r) = (30.0, 20.0, 2.0);
    let corner = |c: Vec2, from: f64| -> Vec<Vec2> {
        (0..=200).map(|k| c + v((from + PI / 2.0 * k as f64 / 200.0).det_cos(), (from + PI / 2.0 * k as f64 / 200.0).det_sin()) * r).collect()
    };
    let mut pts = Vec::new();
    for (c, from) in [(v(w - r, r), -PI / 2.0), (v(w - r, h - r), 0.0), (v(r, h - r), PI / 2.0), (v(r, r), PI)] {
        pts.extend(corner(c, from));
    }
    let first = pts[0];
    pts.push(first);
    let outline: Vec<Geom2> = pts.windows(2).map(|s| Geom2::Line(s[0], s[1])).collect();
    let mut warnings = Vec::new();
    let traced = trace_steps(&outline, &mut warnings);
    let arcs = traced.iter().filter(|g| matches!(g, Geom2::Arc { .. })).count();
    assert_eq!((traced.len(), arcs), (8, 4), "{traced:?}");
    assert!(warnings.iter().any(|w| w.contains("800 short lines") && w.contains("the 4 arcs and lines")), "{warnings:?}");
    let mut s = Session::default();
    let _ = build(&mut s, &outline, &Drills::default(), 1.6, Origin::File);
    near(volume(&mut s), (w * h - (4.0 - PI) * r * r) * 1.6);
}

/// A board file for the tests: a 20 by 10 mm board, 2 mm thick, with one 9 mm track on it.
fn kicad_board(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-pcb-insert-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("amp.kicad_pcb");
    let board = r#"(kicad_pcb (general (thickness 2))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1)))"#;
    std::fs::write(&path, board).unwrap();
    path
}

/// Insert PCB takes a KiCad board: it goes into the design being worked in, as a component of its
/// own linked to the board file, as opening the board as a design of its own makes it (#26309).
#[test]
fn a_kicad_board_is_inserted_and_linked_to_its_file() {
    let path = kicad_board("insert");
    let shown = path.to_string_lossy().into_owned();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let components = s.doc.components.len();
    let r = s.execute("file.insert_gerber", &json!({"set": shown})).unwrap_or_else(|e| panic!("{e}"));
    // The board is a component of its own, with the substrate as its own solid feature.
    assert_eq!(r["component_name"], json!("amp"), "{r}");
    assert_eq!(r["board_path"], json!(shown), "{r}");
    assert_eq!(r["board_solid"], json!(true), "{r}");
    // The board is the substrate (named after the board) with its copper on top.
    let bodies: Vec<&str> = r["bodies"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(bodies.contains(&"amp") && bodies.contains(&"Copper F.Cu"), "{r}");
    let component = r["component"].as_u64().expect("a component");
    let link = s.doc.links.get(&component).unwrap_or_else(|| panic!("no link for {component}"));
    assert_eq!(link.importer.as_ref().map(|i| i.format.as_str()), Some("kicad"), "{link:?}");
    assert!(link.path.ends_with("amp.kicad_pcb"), "{link:?}");
    // It is in the design that was open, beside the box, and the board's own 2 mm thickness is what
    // was read.
    assert_eq!(s.doc.components.len(), components + 1);
    near(volume(&mut s), 1000.0 + 20.0 * 10.0 * 2.0);
    // One undo takes the board out again, link and all.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.components.len(), components);
    assert!(s.doc.links.is_empty(), "{:?}", s.doc.links);
    let _ = std::fs::remove_dir_all(path.parent().unwrap_or(&path));
}

#[test]
fn relocate_checks_the_board_folder_and_keeps_the_import_options() {
    let board = kicad_board("relocate");
    let project = board.parent().unwrap();
    let designs = project.join("designs");
    std::fs::create_dir_all(&designs).unwrap();
    let assembly = designs.join("host.sc");
    let mut s = Session::default();
    let inserted = s.execute("file.insert_gerber", &json!({"set": board})).unwrap();
    let component = inserted["component"].as_u64().unwrap();
    s.execute("file.save", &json!({"path": assembly})).unwrap();
    let before = s.doc.links[&component].clone();
    let outside = project.join("other.kicad_pcb");
    std::fs::copy(&board, &outside).unwrap();
    assert!(s.scratch_for_links().check_link_relocation(component, &before.path, &outside.to_string_lossy()).is_err());
    let moved = designs.join("amp.kicad_pcb");
    std::fs::rename(&board, &moved).unwrap();
    let result = s.execute("component.relocate", &json!({"links": [{"component": component, "previous_path": before.path, "path": moved}]})).unwrap();
    assert_eq!(result["count"], 1);
    assert_eq!(s.doc.links[&component].importer, before.importer);
    assert_eq!(s.execute("component.update_links", &json!({})).unwrap()["unchanged"], json!(["amp"]));
    near(volume(&mut s), 20. * 10. * 2.);
    let _ = std::fs::remove_dir_all(project);
}

#[test]
fn a_linked_board_outside_the_design_folder_explains_how_to_update_a_copy() {
    let board = kicad_board("update-copy");
    let project = board.parent().unwrap();
    let designs = project.join("designs");
    std::fs::create_dir(&designs).unwrap();
    let original = designs.join("assembly.sc");
    let copy = project.join("copy.sc");
    {
        let mut s = Session::default();
        s.execute("file.insert_gerber", &json!({"set": board})).unwrap();
        s.execute("file.save_as", &json!({"path": original, "cache": false})).unwrap();
    }

    // Reopening the design no longer carries the permission from choosing the board.
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": original})).unwrap();
    let listed = s.execute("component.links", &json!({})).unwrap();
    assert_eq!(listed["links"][0]["state"], "not_allowed", "{listed}");
    let refused = s.execute("component.update_links", &json!({})).unwrap_err().to_string();
    assert!(refused.contains("Save As") && refused.contains("project folder"), "{refused}");

    s.execute("file.save_as", &json!({"path": copy, "cache": false})).unwrap();
    let result = s.execute("component.update_links", &json!({})).unwrap();
    assert_eq!(result["unchanged"], json!(["amp"]), "{result}");
    let _ = std::fs::remove_dir_all(project);
}

/// A board's thickness reads the same with the parameter check on and off, and the check names the
/// bound a board has rather than a set of files' (#26309): more than 0 and at most 1000 mm, a set
/// taking at most 20 in the same words.
#[test]
fn a_board_thickness_past_a_metre_reads_the_same_with_the_check_on_and_off() {
    use crate::schema::ParamCheck;
    let error = |level: ParamCheck| {
        let mut s = Session { param_check: level, ..Session::default() };
        s.execute("file.insert_gerber", &json!({"set": "amp.kicad_pcb", "thickness": 1001})).err().map(|e| e.to_string())
    };
    let off = error(ParamCheck::Off).expect("1001 mm is refused");
    assert!(off.contains("at most 1000") && off.contains("at most 20"), "{off}");
    assert_eq!(error(ParamCheck::Strict).as_deref(), Some(off.as_str()));
    // A board the thickness a set of files may not take is not refused by the check: the handler
    // reads the board and finds no such file.
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let too_thick_for_a_set = s.execute("file.insert_gerber", &json!({"set": "amp.kicad_pcb", "thickness": 25})).err().map(|e| e.to_string());
    assert!(too_thick_for_a_set.as_deref().is_some_and(|e| !e.contains("thickness")), "{too_thick_for_a_set:?}");
}

/// The board's own options are `doc.open`'s, and a board takes none of the fabrication keys: those
/// name files the board already holds.
#[test]
fn a_kicad_board_takes_its_own_options_only() {
    let path = kicad_board("options");
    let shown = path.to_string_lossy().into_owned();
    let mut s = Session::default();
    let r = s.execute("file.insert_gerber", &json!({"set": shown, "thickness": 1.0, "copper": "none"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["component_name"], json!("amp"), "{r}");
    near(volume(&mut s), 20.0 * 10.0 * 1.0);
    for (key, value) in [("outline", json!("amp-Edge_Cuts.gm1")), ("drills", json!("amp.drl")), ("finish", json!("enig"))] {
        let mut params = json!({"set": shown});
        params[key] = value;
        let refused = s.execute("file.insert_gerber", &params).unwrap_err().to_string();
        assert!(refused.contains(key) && refused.contains("KiCad"), "{key}: {refused}");
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap_or(&path));
}

/// A board whose drill files are Gerber X2 (`Plated` and `NonPlated`, and one classified only by
/// `.gbrjob`) imports with its holes and slots; when Excellon and Gerber X2 repeat the same hole,
/// reversed slot, or curved slot, each is made once.
#[test]
fn gerber_x2_drill_files_import_holes_and_deduplicate_with_excellon() {
    let outline = "\
%TF.FileFunction,Profile,NP*%
%FSLAX46Y46*%
%MOMM*%
%ADD10C,0.1*%
D10*
X0Y0D02*
X20000000Y0D01*
X20000000Y10000000D01*
X0Y10000000D01*
X0Y0D01*
M02*
";
    let pth_x2 = "\
%TF.FileFunction,Plated,1,2,PTH,Drill*%
%FSLAX46Y46*%
%MOMM*%
%ADD10C,1.0*%
D10*
X5000000Y5000000D03*
G01*
X14000000Y3000000D02*
X10000000Y3000000D01*
M02*
";
    let npth_x2 = "\
%TF.FileFunction,NonPlated,1,2,NPTH,Drill*%
%FSLAX46Y46*%
%MOMM*%
%ADD10C,0.4*%
D10*
X3000000Y8000000D03*
M02*
";
    let plain_x2 = "\
%FSLAX46Y46*%
%MOMM*%
%ADD10C,1.2*%
D10*
X17000000Y7000000D03*
M02*
";
    let job = r#"{"FilesAttributes": [{"Path": "board-job-drill.gbr", "FileFunction": "Plated,1,2,PTH,Drill"}]}"#;
    let dir = std::env::temp_dir().join(format!("solidcraft-board-x2-{}", std::process::id())).join("X2");
    let _ = std::fs::create_dir_all(&dir);
    for (name, text) in [
        ("board-Edge_Cuts.gbr", outline),
        ("board-PTH-drl.gbr", pth_x2),
        ("board-NPTH-drl.gbr", npth_x2),
        ("board-job-drill.gbr", plain_x2),
        ("board.gbrjob", job),
    ] {
        std::fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("{e}"));
    }
    let mut s = Session::default();
    let r = s.execute("file.insert_gerber", &json!({"set": dir.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
    // 1.0 mm plated hole, 0.4 mm non-plated hole (cut, not a via), 1.2 mm .gbrjob drill hole, and one 4x1 mm slot.
    assert_eq!((r["holes"].as_u64(), r["vias"].as_u64(), r["slots"].as_u64(), r["skipped"].as_u64()), (Some(3), Some(0), Some(1), Some(0)), "{r}");
    let want = 1.6 * (200.0 - PI * 0.5 * 0.5 - PI * 0.2 * 0.2 - PI * 0.6 * 0.6 - (4.0 * 1.0 + PI * 0.5 * 0.5));
    near(volume(&mut s), want);

    // Add an Excellon file with the same 1.0 mm hole and the same slot written in the opposite direction.
    let excellon = "M48\nMETRIC\nT1C1.000\n%\nG90\nG05\nT1\nX5.0Y5.0\nX10.0Y3.0G85X14.0Y3.0\nM30\n";
    std::fs::write(dir.join("board-PTH.drl"), excellon).unwrap_or_else(|e| panic!("{e}"));
    let mut s2 = Session::default();
    let r2 = s2.execute("file.insert_gerber", &json!({"set": dir.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((r2["holes"].as_u64(), r2["slots"].as_u64(), r2["skipped"].as_u64()), (Some(3), Some(1), Some(2)), "{r2}");
    assert!(r2["warnings"].to_string().contains("2 holes or slots drilled twice"), "{r2}");
    near(volume(&mut s2), want);

    // Arc slots are deduplicated too.
    let mut s3 = Session::default();
    let arc = DrillArc { c: v(10.0, 5.0), a: v(13.0, 5.0), b: v(10.0, 8.0), diameter: 1.0, plated: Some(true) };
    let drills = Drills { arcs: vec![arc.clone(), arc], ..Drills::default() };
    let r3 = build(&mut s3, &rectangle(Vec2::ZERO, 20.0, 10.0), &drills, 1.6, Origin::File);
    assert_eq!((r3.slots, r3.skipped), (1, 1), "{r3:?}");
    assert!(r3.warnings.iter().any(|w| w.contains("1 holes or slots drilled twice")), "{:?}", r3.warnings);

    // Explicit `NonPlated` metadata on a duplicate 0.4 mm hit wins over an earlier unknown hit
    // (order-independent), cutting a hole instead of keeping it as a via.
    let mut s4 = Session::default();
    let unknown_hit = DrillHit { at: v(5.0, 5.0), diameter: 0.4, plated: None, via: None };
    let nonplated_hit = DrillHit { at: v(5.0, 5.0), diameter: 0.4, plated: Some(false), via: None };
    let r4 = build(
        &mut s4,
        &rectangle(Vec2::ZERO, 20.0, 10.0),
        &Drills { hits: vec![unknown_hit, nonplated_hit], ..Drills::default() },
        1.6,
        Origin::File,
    );
    assert_eq!((r4.holes, r4.vias, r4.skipped), (1, 0, 1), "{r4:?}");

    // Job-file `NonPlated` plating propagates to a 0.4 mm drill file with no in-file attribute.
    let npth_dir = std::env::temp_dir().join(format!("solidcraft-board-x2-npth-{}", std::process::id())).join("JobNp");
    let _ = std::fs::create_dir_all(&npth_dir);
    let small_plain = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.4*%\nD10*\nX5000000Y5000000D03*\nM02*\n";
    let npth_job = r#"{"FilesAttributes": [{"Path": "plain-npth.gbr", "FileFunction": "NonPlated,1,2,NPTH,Drill"}]}"#;
    for (name, text) in [("board-Edge_Cuts.gbr", outline), ("plain-npth.gbr", small_plain), ("board.gbrjob", npth_job)] {
        std::fs::write(npth_dir.join(name), text).unwrap_or_else(|e| panic!("{e}"));
    }
    let mut s5 = Session::default();
    let r5 = s5.execute("file.insert_gerber", &json!({"set": npth_dir.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((r5["holes"].as_u64(), r5["vias"].as_u64()), (Some(1), Some(0)), "{r5}");
    let _ = std::fs::remove_dir_all(npth_dir.parent().unwrap_or(&npth_dir));

    let _ = std::fs::remove_dir_all(dir.parent().unwrap_or(&dir));
}

/// A board is not a set of fabrication files, so the command that lists a set's files says which
/// command does read it, in any case.
#[test]
fn a_kicad_board_is_no_set_of_fabrication_files() {
    let mut s = Session::default();
    for path in ["boards/AMP.KICAD_PCB", "boards/amp.kicad_pro"] {
        let refused = s.execute("file.gerber_files", &json!({"path": path})).unwrap_err().to_string();
        assert!(refused.contains("file.insert_gerber"), "{path}: {refused}");
    }
}
