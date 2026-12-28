//! The view's mark of where an operation failed (decision 86, #34569).

use std::time::Duration;

use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, FilletOverflow, Operation, Position, point_expr};
use solidcraft_engine::kernel::{FailureLocation, LocatedEntity};
use solidcraft_values::Vec3;

use super::*;
use crate::scenario::Harness;

/// A 104 x 64 x 42 box from (-52, -32, 0), hollowed 2 mm from the inside and open at the bottom,
/// then a round of radius 7 of the outer top edge at y = 32, z = 42, named "Round": all in a part
/// placed `shift` from the design's origin. In the yz section the round's arc, centred at
/// (32 - 7, 42 - 7), uncovers the hollow's top corner (30, 40) (it does past r = 4 + 2√2), so the
/// kernel refuses it, naming where its face breaks into the hollow.
fn refused_round_in_a_part(h: &mut Harness, shift: [f64; 3]) -> u64 {
    let doc = h.app.session.doc_mut();
    let component = doc.add_component(Some("Case"), 0).unwrap();
    let placed = doc.occurrences.iter_mut().find(|o| o.component == component).unwrap();
    placed.transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [shift[0], shift[1], shift[2], 1.0]];
    let solid = |corner: Vec3, [l, w, h]: [f64; 3], operation| FeatureKind::Box {
        corner: point_expr(corner),
        length: l.to_string().into(),
        width: w.to_string().into(),
        height: h.to_string().into(),
        operation,
        centred: false,
        turn: None,
    };
    let round = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![Position(Vec3::new(0.0, 32.0, 42.0))],
        radius: "7".into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        corner_styles: Vec::new(),
        turn: Default::default(),
        tangent_chain: true,
        edge_radii: Vec::new(),
        overflow: FilletOverflow::RollPast,
        curved_end: solidcraft_engine::doc::FilletEnd::NEW,
        keeps_alone: false,
        ends: solidcraft_engine::doc::BlendEnd::NEW,
        end_styles: Vec::new(),
        saved_radii: Vec::new(),
    };
    let mut last = 0;
    for kind in [
        solid(Vec3::new(-52.0, -32.0, 0.0), [104.0, 64.0, 42.0], Operation::NewBody),
        solid(Vec3::new(-50.0, -30.0, -1.0), [100.0, 60.0, 41.0], Operation::Cut),
        round,
    ] {
        last = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(last).unwrap().component = component;
    }
    doc.feature_mut(last).unwrap().name = "Round".into();
    h.app.session.refresh();
    h.app.fit_view();
    h.frames(3);
    last
}

/// The marked point is where the round's face breaks into the hollow: the R7 arc (centred at
/// y = 25, z = 35 in the section) crosses the hollow's top face z = 40 at y = 25 + √(7² − 5²) =
/// 25 + √24, in the part, moved by the part's placement `shift`, within the box's length.
fn assert_marked_where_the_wall_opens(marked: &Marked, shift: [f64; 3]) {
    let [x, y, z] = marked.location.point.expect("a marked point");
    let opens = 25.0 + 24.0_f64.sqrt();
    assert!((y - shift[1] - opens).abs() < 1e-9 && (z - shift[2] - 40.0).abs() < 1e-9 && (x - shift[0]).abs() <= 52.0, "{:?}", marked.location.point);
}

/// A failed feature selected in the History is marked where it failed, in the world: inside a part
/// placed 100 mm along x and 5 down, the mark moves with the part, and the view draws it.
#[test]
fn a_selected_failed_feature_in_a_moved_part_is_marked_where_the_part_is() {
    let mut h = Harness::new();
    let shift = [100.0, 0.0, -5.0];
    let round = refused_round_in_a_part(&mut h, shift);
    assert!(h.app.session.model.result(round).is_some_and(|r| r.error.is_some()), "the round is refused");
    assert!(shown(&h.app).is_none(), "nothing is marked before the feature is picked");
    h.app.session.selection = vec![Sel::Feature { id: round }];
    h.frames(2);
    let marked = shown(&h.app).expect("the failed round is marked");
    assert!(!marked.warning);
    assert_marked_where_the_wall_opens(&marked, shift);
    assert!(crate::scenario::handle_at("failure_marker").is_some(), "the view draws the mark");
}

/// A feature window whose preview fails marks where it fails: the edit of the refused round, in
/// the moved part, marks the same world point, and "Show where it failed" frames it.
#[test]
fn a_failed_preview_is_marked_at_its_world_point() {
    let mut h = Harness::new();
    let shift = [100.0, 0.0, -5.0];
    refused_round_in_a_part(&mut h, shift);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Round"}})).unwrap();
    let began = std::time::Instant::now();
    while h.app.preview.busy || h.app.preview.error.is_none() {
        h.frame();
        assert!(began.elapsed() < Duration::from_secs(300), "no refusal came: {:?}", h.app.preview.error);
        std::thread::sleep(Duration::from_millis(1));
    }
    let marked = shown(&h.app).unwrap_or_else(|| {
        let cmds = h.app.dialog.as_ref().map(|d| crate::dialogs::apply_commands(&h.app, d));
        let direct = cmds.as_ref().and_then(|c| c.as_ref().ok()).map(|c| {
            (
                h.app.session.preview(c).err().map(|e| format!("{e:?}")),
                crate::preview::worker_location(&h.app.session.scratch(), c, crate::preview::colors(&h.app)),
            )
        });
        panic!(
            "the refused preview is not marked: {:?}, at {:?}; commands {cmds:?}; previewed {direct:?}",
            h.app.preview.error, h.app.preview.error_location
        )
    });
    assert!(!marked.warning);
    assert_marked_where_the_wall_opens(&marked, shift);
    h.frames(2);
    assert!(crate::scenario::handle_at("failure_marker").is_some(), "the view draws the mark");
    let before = h.app.cam;
    zoom_to_shown(&mut h.app);
    h.frames(40);
    let [x, y, z] = marked.location.point.unwrap_or_default();
    let target = h.app.cam.target;
    let near = |a: f64, b: f64| (a - b).abs() < 5.0;
    assert!(near(target.x, x) && near(target.y, y) && near(target.z, z), "the view frames the point: {target:?} from {:?}", before.target);
}

/// A located place made of `lines` alone, as an edge or a face names it.
fn line_through(a: [f64; 3], b: [f64; 3]) -> LocatedEntity {
    LocatedEntity { lines: vec![vec![a, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0], b]], ..LocatedEntity::default() }
}

/// An edge-only place is marked at its edge's middle point.
#[test]
fn an_edge_only_place_is_marked_on_its_edge() {
    let h = Harness::new();
    let proj = crate::viewport::projection(&h.app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    let edge = FailureLocation { edge: Some(line_through([0.0; 3], [10.0, 0.0, 0.0])), ..FailureLocation::default() };
    assert_eq!(anchor(&edge, &proj), proj.to_screen(Vec3::new(5.0, 0.0, 0.0)));
}

/// A face-only place is marked on its outline.
#[test]
fn a_face_only_place_is_marked_on_its_outline() {
    let h = Harness::new();
    let proj = crate::viewport::projection(&h.app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    let face = FailureLocation { face: Some(line_through([0.0, 0.0, 30.0], [0.0, 20.0, 30.0])), ..FailureLocation::default() };
    assert_eq!(anchor(&face, &proj), proj.to_screen(Vec3::new(0.0, 10.0, 30.0)));
}

/// Hovers the timeline row of the feature `name`, for two frames: the marker is worked out, and
/// the faces it asks to tint are ringed from the frame after.
fn hover_row(h: &mut Harness, name: &str) {
    h.frames(2);
    let p = crate::scenario::handle_at(&format!("timeline:{name}")).unwrap_or_else(|| panic!("no timeline row {name}"));
    h.step(&json!({"move": [p.x, p.y]})).unwrap();
    h.frames(2);
}

/// Moves the pointer off the timeline, onto empty space, for two frames.
fn hover_off(h: &mut Harness) {
    h.step(&json!({"move": [5, 5]})).unwrap();
    h.frames(2);
}

/// The faces the view rings in the warning colour.
fn warning_rings(h: &Harness) -> Vec<(String, usize)> {
    h.app.viewport.refused_ring.iter().filter(|(_, _, ink, _)| *ink == crate::refused_part::Ink::Warning).map(|(b, f, ..)| (b.clone(), *f)).collect()
}

/// APP-7, point-located: a 20 mm cube, its vertical edge at x = y = 0 rounded R2 (so the round
/// meets the faces x = 0 and y = 0 tangentially along the edges at (0, 2, z) and (2, 0, z)),
/// then an R1 round "Round" picking both those tangent edges at mid-height and the sharp edge at
/// (20, 0, 10). The two tangent picks are skipped, each said with its pick point and the edge it
/// takes. Hovering Round's timeline row marks both points and both edges together, as a warning
/// (the warning colour), with no face to tint; leaving the row clears the mark.
#[test]
fn hovering_a_row_whose_warning_names_points_and_edges_marks_them_all_until_the_hover_ends() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 2})).unwrap();
    let reply = h.app.run("solid.fillet", json!({"edges": [[0, 2, 10], [2, 0, 10], [20, 0, 10]], "radius": 1, "name": "Round"})).unwrap();
    let round = reply["feature"].as_u64().unwrap();
    let r = h.app.session.model.result(round).unwrap();
    assert!(r.error.is_none() && r.warning.as_deref().is_some_and(|w| w.contains("skipped")), "{:?} / {:?}", r.error, r.warning);
    assert!(shown(&h.app).is_none(), "nothing is marked before the row is hovered");

    hover_row(&mut h, "Round");
    assert_eq!(h.app.viewport.hover_feature, Some(round));
    let marked = shown(&h.app).expect("the warning is marked");
    assert!(marked.warning, "a warning's mark");
    assert_eq!(ink_of(&marked), crate::refused_part::Ink::Warning, "drawn in the warning mark's yellow");
    let points: Vec<[f64; 3]> = marked.location.places().filter_map(|p| p.point).collect();
    assert_eq!(points, vec![[0.0, 2.0, 10.0], [2.0, 0.0, 10.0]], "both skipped picks, where they were picked");
    assert!(marked.location.places().all(|p| p.face.is_none()), "{:?}", marked.location);
    // Each skipped edge is named with its line, drawn thick: the vertical lines where the R2
    // round meets the faces x = 0 (at y = 2) and y = 0 (at x = 2), from z = 0 to 20.
    for (place, [x, y]) in marked.location.places().zip([[0.0, 2.0], [2.0, 0.0]]) {
        let edge = place.edge.as_ref().unwrap_or_else(|| panic!("the skipped edge is named: {place:?}"));
        let points: Vec<[f64; 3]> = edge.lines.iter().flatten().copied().collect();
        assert!(points.len() >= 2, "{edge:?}");
        assert!(points.iter().all(|p| (p[0] - x).abs() < 1e-6 && (p[1] - y).abs() < 1e-6 && (-1e-6..=20.0 + 1e-6).contains(&p[2])), "{points:?}");
        let zs = points.iter().map(|p| p[2]);
        let (lo, hi) = zs.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), z| (lo.min(z), hi.max(z)));
        assert!(lo.abs() < 1e-6 && (hi - 20.0).abs() < 1e-6, "the whole edge: {lo}..{hi}");
    }
    assert!(marked.faces.is_empty() && warning_rings(&h).is_empty(), "no face to tint");
    assert!(crate::scenario::handle_at("failure_marker").is_some(), "the view draws the mark");

    hover_off(&mut h);
    assert_eq!(h.app.viewport.hover_feature, None);
    assert!(shown(&h.app).is_none(), "the mark goes with the hover");
}

/// APP-7, face-located: a 4 x 60 x 10 block shelled 2 mm open at its top (PF6010). Its two long
/// walls meet across the 4 mm width, so the block stays solid and the top stays closed: the
/// shell's typed note names the top, and the note keeps the top's place (its face, on the block
/// the shell took). The block shown is the shell's own, a body of its own made from the block,
/// whose top is the face named as the block's top: hovering the row tints that face, found on
/// the body shown by its name, in the warning colour, and outlines it; leaving the row clears
/// both.
#[test]
fn hovering_a_row_whose_warning_names_a_face_tints_it_on_the_body_shown() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 4, "width": 60, "height": 10})).unwrap();
    let reply = h.app.run("solid.shell", json!({"faces": [[2, 30, 10]], "thickness": 2, "name": "Hollow"})).unwrap();
    let hollow = reply["feature"].as_u64().unwrap();
    let r = h.app.session.model.result(hollow).unwrap();
    assert!(r.error.is_none() && r.warning.is_some(), "{:?} / {:?}", r.error, r.warning);
    let st = h.app.session.model.state();
    let body = st.bodies.first().expect("the block").name.clone();
    let top = st.body(&body).unwrap().body.face_within(Vec3::new(2.0, 30.0, 10.0), 1e-6).unwrap().expect("the top");

    hover_row(&mut h, "Hollow");
    let marked = shown(&h.app).expect("the warning is marked");
    assert!(marked.warning);
    let face = marked.location.face.as_ref().expect("the top is named");
    assert!(!face.lines.is_empty(), "its outline is drawn");
    // Every point of the outline is on the top, z = 10, within the block.
    assert!(
        face.lines.iter().flatten().all(|[x, y, z]| (z - 10.0).abs() < 1e-6 && (-1e-6..=4.0 + 1e-6).contains(x) && (-1e-6..=60.0 + 1e-6).contains(y))
    );
    assert_eq!(*marked.faces, vec![(body.clone(), top)], "the top of the body shown is tinted");
    assert_eq!(warning_rings(&h), vec![(body, top)], "ringed in the warning mark's yellow");
    assert_eq!(ink_of(&marked), crate::refused_part::Ink::Warning);

    hover_off(&mut h);
    assert!(shown(&h.app).is_none());
    assert!(h.app.viewport.refused_ring.is_empty(), "the ring goes with the hover");
}

/// APP-7: a feature with a warning that names no place (here the box's own result given a
/// warning and no location, as a warning said in words alone is kept) has its warning mark,
/// and hovering its row marks nothing in the view.
#[test]
fn a_warning_with_no_place_marks_nothing() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    let id = h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"})).unwrap()["feature"].as_u64().unwrap();
    let k = h.app.session.model.results.iter().position(|r| r.id == id).unwrap();
    let r = &mut h.app.session.model.results[k];
    r.warning = Some("a warning said in words alone".into());
    r.location = None;
    assert_eq!(crate::timeline::feature_status(&h.app, id), Some(crate::ui_kit::Status::Warning), "the row has its warning mark");
    hover_row(&mut h, "Block");
    assert_eq!(h.app.viewport.hover_feature, Some(id));
    assert!(shown(&h.app).is_none(), "nothing is marked");
    assert!(h.app.viewport.refused_ring.is_empty());
    assert!(crate::scenario::handle_at("failure_marker").is_none());
}

/// APP-7: a warning's mark, lines and face ring are drawn in the warning mark's yellow
/// (`Tokens::warning_mark`), not the amber of warning text (`Tokens::warning`); an error's stay
/// in the error colour. Every theme and colour vision mode.
#[test]
fn a_warning_is_inked_in_the_warning_mark_and_an_error_in_the_error_colour() {
    use crate::refused_part::Ink;
    use solidcraft_theme::{ColorVision, Tokens};
    for dark in [false, true] {
        for mode in ColorVision::ALL {
            let t = Tokens::themed(dark, mode);
            assert_eq!(Ink::Warning.colour(&t), t.warning_mark, "{dark} {mode:?}");
            assert_ne!(Ink::Warning.colour(&t), t.warning, "{dark} {mode:?}");
            assert_eq!(Ink::Error.colour(&t), t.error, "{dark} {mode:?}");
        }
    }
    let warning = Marked { location: Rc::new(FailureLocation::default()), warning: true, faces: Rc::new(Vec::new()) };
    assert_eq!(ink_of(&warning), Ink::Warning);
    assert_eq!(ink_of(&Marked { warning: false, ..warning }), Ink::Error);
}
