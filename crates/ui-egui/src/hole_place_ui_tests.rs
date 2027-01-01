//! Placing a Single hole (#2171, #1047). With Snap to face and edge centres on (Preferences, off by
//! default), a pick near the middle of a face or on a round edge snaps there, and Alt held places
//! it where it was clicked. With Move holes by clicking or dragging on (also off by default), the
//! handle drags a placed hole (also one being edited) and a second pick on its face moves it.
//! With Several holes on one face on, a pick elsewhere on its face adds a hole instead. All off,
//! picks behave as before. Either way the dialog shows the hole's sizes beside a
//! section of it.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::Kind;
use crate::scenario::{Harness, handle_at, rect_of};
use crate::viewport::Hit;

/// A 40 × 30 × 20 block seen from the top, with a 10 mm hole through it at (10, 10), and hole
/// snaps and moves turned on as the Preferences dialog (or `ui.prefs`) turns them on.
fn block() -> Harness {
    let mut h = block_as_installed();
    crate::prefs::set(&mut h.app, &json!({"hole_snaps": true, "hole_moves": true})).unwrap();
    assert!(h.app.preferences.hole_snaps && h.app.preferences.hole_moves);
    h
}

/// The block with the preferences a new installation has.
fn block_as_installed() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.hole", json!({"position": [10, 10, 20], "diameter": 10, "name": "Bore"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    h
}

/// Where a world point is on screen.
fn screen(h: &mut Harness, p: Vec3) -> [f64; 2] {
    h.at(&json!({"world": [p.x, p.y, p.z]})).unwrap()
}

/// `p` on screen, moved by `dx`, `dy` points.
fn off(h: &mut Harness, p: Vec3, dx: f64, dy: f64) -> [f64; 2] {
    let c = screen(h, p);
    [c[0] + dx, c[1] + dy]
}

/// The face places the open dialog holds.
fn places(h: &Harness) -> Vec<Vec3> {
    h.app.dialog.as_ref().unwrap().inputs[0]
        .items
        .iter()
        .map(|x| match x {
            Sel::Face { point, .. } => *point,
            other => panic!("a face place, not {other:?}"),
        })
        .collect()
}

/// The last feature's id and position, when it is a hole.
fn last_hole(h: &Harness) -> (u64, Vec3) {
    let f = h.app.session.doc.features.last().unwrap();
    match &f.kind {
        FeatureKind::Hole { position, .. } => (f.id, position.0),
        other => panic!("the last feature is not a hole: {}", other.type_name()),
    }
}

fn solid_at(h: &Harness, p: Vec3) -> bool {
    h.app.session.model.state().bodies.iter().any(|b| b.body.classify_point(p).unwrap() == solidcraft_engine::kernel::PointClass::Inside)
}

const MIDDLE: Vec3 = Vec3::new(20.0, 15.0, 20.0);
const BORE: Vec3 = Vec3::new(10.0, 10.0, 20.0);

#[test]
fn a_pick_near_the_middle_of_a_face_goes_to_the_middle() {
    let mut h = block();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = off(&mut h, MIDDLE, 5.0, -4.0);
    h.step(&json!({"move": at})).unwrap();
    match &h.app.viewport.hover {
        Some(Hit::Face { point, .. }) => assert!(point.dist(MIDDLE) < 1e-9, "the face lights up at its middle: {point:?}"),
        other => panic!("the face lights up, not {other:?}"),
    }
    h.step(&json!({"click": at})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(MIDDLE) < 1e-9), "{:?}", places(&h));
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (_, position) = last_hole(&h);
    assert!(position.dist(MIDDLE) < 1e-9, "{position:?}");
    assert!(!solid_at(&h, MIDDLE - Vec3::new(0.0, 0.0, 5.0)), "drilled at the middle");
}

#[test]
fn a_pick_away_from_snaps_or_with_alt_held_stays_where_it_was_clicked() {
    let mut h = block();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    // Well away from the middle and from the bore's rim.
    let away = Vec3::new(30.0, 8.0, 20.0);
    let at = screen(&mut h, away);
    h.step(&json!({"click": at})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(away) < 1e-3 && p.dist(MIDDLE) > 1.0), "{:?}", places(&h));
    h.step(&json!({"key": "Escape"})).unwrap();
    // Alt held: no snap, even beside the middle.
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = off(&mut h, MIDDLE, 5.0, -4.0);
    h.step(&json!({"move": at, "alt": true})).unwrap();
    h.step(&json!({"click": at, "alt": true})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(MIDDLE) > 0.1 && (p.z - 20.0).abs() < 1e-9), "{:?}", places(&h));
}

#[test]
fn a_pick_on_a_round_edge_goes_to_its_centre() {
    let mut h = block();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    // On the bore's rim, and a few points outside it on the top face.
    for (dx, label) in [(0.0, "on the rim"), (3.0, "beside the rim")] {
        let rim = off(&mut h, BORE + Vec3::new(5.0, 0.0, 0.0), dx, 0.0);
        let c = screen(&mut h, BORE);
        assert!((rim[0] - c[0]).abs() > 2.0 * f64::from(crate::hole_place::POINT_REACH), "the rim is out of the centre's reach");
        h.step(&json!({"click": rim})).unwrap();
        assert!(matches!(places(&h).as_slice(), [p] if p.dist(BORE) < 1e-6), "{label}: {:?}", places(&h));
        h.step(&json!({"key": "Escape"})).unwrap();
        h.step(&json!({"start": "solid.hole"})).unwrap();
    }
    // A counterbore round the bore: drilled on its axis.
    let rim = screen(&mut h, BORE + Vec3::new(5.0, 0.0, 0.0));
    h.step(&json!({"click": rim})).unwrap();
    if let Some(Kind::Hole { kind, cb_diameter, cb_depth, diameter, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *kind = 1;
        *diameter = "12 mm".into();
        *cb_diameter = "16 mm".into();
        *cb_depth = "3 mm".into();
    }
    // Changing the type adds fields; draw them before sending Enter to the focused editor.
    h.frames(3);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (id, position) = last_hole(&h);
    assert!(position.dist(BORE) < 1e-6, "{position:?}");
    assert!(h.app.session.model.result(id).is_some_and(|r| r.error.is_none()), "the counterbore cuts");
    assert!(!solid_at(&h, BORE + Vec3::new(7.5, 0.0, -1.5)) && solid_at(&h, BORE + Vec3::new(8.5, 0.0, -1.5)), "8 mm round the axis");
    assert!(!solid_at(&h, BORE + Vec3::new(5.5, 0.0, -8.0)) && solid_at(&h, BORE + Vec3::new(6.5, 0.0, -8.0)), "then 6 mm");
}

#[test]
fn the_handle_drags_a_placed_hole_and_snaps() {
    let mut h = block();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let start = Vec3::new(30.0, 8.0, 20.0);
    let at = screen(&mut h, start);
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert!(handle_at("hole:0").is_some(), "the placed hole has a handle");
    // Dragged to beside the middle: it snaps there.
    let to = off(&mut h, MIDDLE, 4.0, 3.0);
    h.step(&json!({"drag": [{"handle": "hole:0"}, to]})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(MIDDLE) < 1e-9), "{:?}", places(&h));
    // Then onto a free spot: it goes where it is let go.
    let free = Vec3::new(32.0, 24.0, 20.0);
    let to = screen(&mut h, free);
    h.step(&json!({"drag": [{"handle": "hole:0"}, to]})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(free) < 0.2), "{:?}", places(&h));
    // A drag is not a pick: still one hole, and nothing was box-selected.
    assert_eq!(places(&h).len(), 1);
    h.step(&json!({"key": "Enter"})).unwrap();
    let (_, position) = last_hole(&h);
    assert!(position.dist(free) < 0.2, "{position:?}");
}

/// What the last frame painted in the handles' white core round `c`: the dot's radius, each
/// line's ends and each filled shape's farthest point, as distances from `c`, and how many
/// circles of any colour are centred there (the dot and its casing, nothing else).
struct Painted {
    dots: Vec<f32>,
    lines: Vec<(f32, f32)>,
    tips: Vec<f32>,
    circles: usize,
}

fn painted(h: &Harness, c: egui::Pos2) -> Painted {
    use egui::epaint::{ColorMode, Shape};
    let core = solidcraft_theme::Tokens::get().icons.highlight;
    let mut p = Painted { dots: Vec::new(), lines: Vec::new(), tips: Vec::new(), circles: 0 };
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |s| match s {
            Shape::Circle(o) if o.center.distance(c) < 0.5 => {
                p.circles += 1;
                if o.fill == core {
                    p.dots.push(o.radius);
                }
            }
            Shape::Path(path) if path.points.iter().all(|q| q.distance(c) < 30.0) => {
                let far = path.points.iter().map(|q| q.distance(c)).fold(0.0, f32::max);
                if path.closed && path.fill == core {
                    p.tips.push(far);
                } else if !path.closed
                    && matches!(path.stroke.color, ColorMode::Solid(col) if col == core)
                    && let [a, b] = path.points.as_slice()
                {
                    p.lines.push((a.distance(c), b.distance(c)));
                }
            }
            _ => {}
        });
    }
    p
}

#[test]
fn a_placed_hole_s_handle_is_the_shared_move_marker() {
    // The move marker Rest, Boss and Snap Fit use (#6818): a white dot with four dashed arms at
    // rest, arrowheads when pointed at, solid shafts while it drags; no ring round the centre.
    let mut h = block();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 8.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    let away = off(&mut h, Vec3::new(30.0, 8.0, 20.0), 60.0, 40.0);
    h.step(&json!({"move": away})).unwrap();
    h.frames(30);
    let c = handle_at("hole:0").expect("the placed hole has a handle");
    let close = |got: &[f32], want: f32| got.len() == 4 && got.iter().all(|d| (d - want).abs() < 0.3);
    let rest = painted(&h, c);
    assert_eq!(rest.dots, vec![3.9], "one white dot");
    assert_eq!(rest.circles, 2, "the dot and its casing, no ring");
    let inner: Vec<f32> = rest.lines.iter().map(|l| l.1).collect();
    assert!(rest.lines.iter().all(|l| (l.0 - 6.0).abs() < 0.3) && close(&inner, 11.5), "four inner dashes: {:?}", rest.lines);
    assert!(close(&rest.tips, 19.3), "four outer dashes: {:?}", rest.tips);
    // Pointed at: the outer dashes grow into arrowheads.
    h.step(&json!({"move": [c.x, c.y]})).unwrap();
    h.frames(30);
    let hot = painted(&h, c);
    assert!(close(&hot.tips, 22.5), "four arrowheads: {:?}", hot.tips);
    assert_eq!(hot.circles, 2, "still no ring");
    // Dragged: the inner dashes run on into the heads.
    h.frame_with(crate::test_support::pointer(c, true));
    for k in 1..=30 {
        h.frame_with(vec![egui::Event::PointerMoved(c + egui::vec2(k as f32, 0.0))]);
    }
    let c = handle_at("hole:0").expect("the dragged hole keeps its handle");
    let drag = painted(&h, c);
    let shafts: Vec<f32> = drag.lines.iter().map(|l| l.1).collect();
    assert!(close(&shafts, 13.8), "four solid shafts: {:?}", drag.lines);
    assert!(close(&drag.tips, 22.5), "{:?}", drag.tips);
    h.frame_with(crate::test_support::pointer(c, false));
}

#[test]
fn a_second_pick_on_the_face_moves_the_hole_and_a_pick_on_it_takes_it_out() {
    let mut h = block();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let first = Vec3::new(30.0, 8.0, 20.0);
    let at = screen(&mut h, first);
    h.step(&json!({"click": at})).unwrap();
    let second = Vec3::new(32.0, 24.0, 20.0);
    let at2 = screen(&mut h, second);
    h.step(&json!({"click": at2})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(second) < 0.2), "moved, not added: {:?}", places(&h));
    // On the hole itself (inside its 5 mm): taken out.
    h.step(&json!({"click": at2})).unwrap();
    assert!(places(&h).is_empty(), "{:?}", places(&h));
}

#[test]
fn editing_a_hole_drags_it_to_a_new_place() {
    // Moving a hole (#1047): Edit Feature, drag its handle, OK.
    let mut h = block();
    let (id, _) = last_hole(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(BORE) < 1e-6), "{:?}", places(&h));
    let to = off(&mut h, MIDDLE, -3.0, 4.0);
    h.step(&json!({"drag": [{"handle": "hole:0"}, to]})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (again, position) = last_hole(&h);
    assert_eq!(again, id, "the same feature");
    assert!(position.dist(MIDDLE) < 1e-9, "{position:?}");
    let down = Vec3::new(0.0, 0.0, 10.0);
    assert!(solid_at(&h, BORE - down), "the old place is solid again");
    assert!(!solid_at(&h, MIDDLE - down), "the hole is at the middle now");
}

#[test]
fn snaps_and_moves_are_off_by_default_and_picks_behave_as_before() {
    let mut h = block_as_installed();
    assert!(
        !h.app.preferences.hole_snaps && !h.app.preferences.hole_moves && !h.app.preferences.hole_several && !h.app.preferences.hole_group,
        "a new installation places holes as it always did"
    );
    h.step(&json!({"start": "solid.hole"})).unwrap();
    // Beside the middle: no snap.
    let at = off(&mut h, MIDDLE, 5.0, -4.0);
    h.step(&json!({"move": at})).unwrap();
    match &h.app.viewport.hover {
        Some(Hit::Face { point, .. }) => assert!(point.dist(MIDDLE) > 0.1, "{point:?}"),
        other => panic!("the face lights up, not {other:?}"),
    }
    h.step(&json!({"click": at})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(MIDDLE) > 0.1 && (p.z - 20.0).abs() < 1e-9), "{:?}", places(&h));
    h.frames(2);
    assert!(handle_at("hole:0").is_none(), "no drag handle");
    // A second pick on the face takes the hole out, as it always did.
    let elsewhere = screen(&mut h, Vec3::new(32.0, 24.0, 20.0));
    h.step(&json!({"click": elsewhere})).unwrap();
    assert!(places(&h).is_empty(), "{:?}", places(&h));
}

#[test]
fn moving_holes_is_its_own_setting() {
    // Moves on, snaps off: the handle drags a hole to where it is let go, and a second pick on
    // its face moves it; neither snaps.
    let mut h = block_as_installed();
    crate::prefs::set(&mut h.app, &json!({"hole_moves": true})).unwrap();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let start = screen(&mut h, Vec3::new(30.0, 8.0, 20.0));
    h.step(&json!({"click": start})).unwrap();
    h.frames(2);
    let to = off(&mut h, MIDDLE, 5.0, -4.0);
    h.step(&json!({"drag": [{"handle": "hole:0"}, to]})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(MIDDLE) > 0.1 && p.dist(MIDDLE) < 2.0), "dragged, not snapped: {:?}", places(&h));
    let elsewhere = Vec3::new(32.0, 24.0, 20.0);
    let at = screen(&mut h, elsewhere);
    h.step(&json!({"click": at})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(elsewhere) < 0.2), "moved, not taken out: {:?}", places(&h));
    // Snaps on, moves off: a pick snaps, and a second pick on the face takes the hole out.
    h.step(&json!({"key": "Escape"})).unwrap();
    crate::prefs::set(&mut h.app, &json!({"hole_snaps": true, "hole_moves": false})).unwrap();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = off(&mut h, MIDDLE, 5.0, -4.0);
    h.step(&json!({"click": at})).unwrap();
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(MIDDLE) < 1e-9), "{:?}", places(&h));
    h.frames(2);
    assert!(handle_at("hole:0").is_none(), "no drag handle");
    let at = screen(&mut h, elsewhere);
    h.step(&json!({"click": at})).unwrap();
    assert!(places(&h).is_empty(), "{:?}", places(&h));
}

#[test]
fn with_several_holes_on_a_face_a_pick_adds_one_and_a_pick_on_a_hole_takes_it_out() {
    // Several holes on one face (Preferences, off by default): each pick elsewhere on the face
    // adds a hole, even with moves on; a pick on a hole takes that one out; the handles drag them
    // one by one; OK drills them all.
    let mut h = block_as_installed();
    crate::prefs::set(&mut h.app, &json!({"hole_several": true, "hole_moves": true})).unwrap();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let spots = [Vec3::new(30.0, 8.0, 20.0), Vec3::new(32.0, 24.0, 20.0), Vec3::new(20.0, 22.0, 20.0)];
    for p in spots {
        let at = screen(&mut h, p);
        h.step(&json!({"click": at})).unwrap();
    }
    let near = |got: &[Vec3], want: &[Vec3]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.dist(*w) < 0.2);
    assert!(near(&places(&h), &spots), "three holes on the one face: {:?}", places(&h));
    // On the second hole itself (inside its radius): that one goes, the others stay.
    let at = off(&mut h, spots[1], 2.0, 0.0);
    h.step(&json!({"click": at})).unwrap();
    assert!(near(&places(&h), &[spots[0], spots[2]]), "{:?}", places(&h));
    // The second handle drags the second hole only.
    h.frames(2);
    assert!(handle_at("hole:1").is_some() && handle_at("hole:2").is_none(), "a handle per hole");
    let moved = Vec3::new(22.0, 6.0, 20.0);
    let to = screen(&mut h, moved);
    h.step(&json!({"drag": [{"handle": "hole:1"}, to]})).unwrap();
    assert!(near(&places(&h), &[spots[0], moved]), "{:?}", places(&h));
    let before = h.app.session.doc.features.len();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let holes = &h.app.session.doc.features[before..];
    assert_eq!(holes.len(), 2, "one Hole feature per hole");
    let down = Vec3::new(0.0, 0.0, 3.0);
    assert!(!solid_at(&h, spots[0] - down) && !solid_at(&h, moved - down), "both drilled");
    assert!(solid_at(&h, spots[1] - down) && solid_at(&h, spots[2] - down), "not where they were taken out or moved from");
}

#[test]
fn with_several_holes_on_a_face_undo_takes_back_the_last_hole_picked() {
    // Ctrl+Z takes back the last hole picked, as it takes back other picks in a window (#24385),
    // and leaves the design's history alone.
    let mut h = block_as_installed();
    crate::prefs::set(&mut h.app, &json!({"hole_several": true})).unwrap();
    let depth = h.app.session.undo.len();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let spots = [Vec3::new(30.0, 8.0, 20.0), Vec3::new(32.0, 24.0, 20.0)];
    for p in spots {
        let at = screen(&mut h, p);
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
    }
    let near = |got: &[Vec3], want: &[Vec3]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.dist(*w) < 0.2);
    assert!(near(&places(&h), &spots), "two holes on the one face: {:?}", places(&h));
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.frames(4);
    assert!(near(&places(&h), &spots[..1]), "the last hole goes: {:?}", places(&h));
    assert_eq!(h.app.session.undo.len(), depth, "the design is left as it was");
}

#[test]
fn several_holes_on_a_round_face_are_one_per_pick() {
    // A round face split at its seam is picked whole (both halves), but each pick is one hole.
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 40})).unwrap();
    crate::prefs::set(&mut h.app, &json!({"hole_several": true})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    for z in [12.0, 28.0] {
        let at = screen(&mut h, Vec3::new(0.0, -10.0, z));
        h.step(&json!({"click": at})).unwrap();
    }
    if let Some(Kind::Hole { depth, diameter, opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *depth = "5 mm".into();
        *diameter = "4 mm".into();
        opts.all = false;
        opts.angled = false;
    }
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let holes = h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. })).count();
    assert_eq!(holes, 2, "a hole per pick, none for the other half of the face");
    assert!(!solid_at(&h, Vec3::new(0.0, -8.0, 12.0)) && !solid_at(&h, Vec3::new(0.0, -8.0, 28.0)), "both drilled");
    assert!(solid_at(&h, Vec3::new(0.0, -8.0, 20.0)), "solid between them");
}

#[test]
fn the_dialog_shows_the_sizes_beside_a_section_of_the_hole() {
    let mut h = block();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    h.frames(3);
    let section = rect_of("dialog:figure_picture:hole section").expect("the section is drawn");
    let at = |name: &str| handle_at(&format!("dialog:{name}")).unwrap_or_else(|| panic!("no field {name}"));
    // A drilled hole to a depth: depth, diameter and tip angle, top to bottom, right of it.
    let (depth, dia, tip) = (at("Depth"), at("Diameter"), at("Tip Angle"));
    assert!(depth.y < dia.y && dia.y < tip.y, "{depth:?} {dia:?} {tip:?}");
    assert!([depth, dia, tip].iter().all(|p| p.x > section.right() && p.y > section.top() && p.y < section.bottom()));
    // A counterbore: its diameter and depth come first.
    if let Some(Kind::Hole { kind, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *kind = 1;
    }
    h.frames(3);
    let (cb, cbd, depth, dia) = (at("Counterbore Ø"), at("Counterbore depth"), at("Depth"), at("Diameter"));
    assert!(cb.y < cbd.y && cbd.y < depth.y && depth.y < dia.y, "{cb:?} {cbd:?} {depth:?} {dia:?}");
    assert!(rect_of("dialog:widget:Tip Angle").is_some(), "a counterbore retains the selected angled bottom");
    if let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        opts.angled = false;
    }
    h.frames(3);
    assert!(rect_of("dialog:widget:Tip Angle").is_none(), "a flat bottom needs no tip angle");
    // Through all: no depth.
    if let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        opts.all = true;
    }
    h.frames(3);
    assert!(handle_at("dialog:Depth").is_none());
    // The depth field still takes typing (scenarios click it by its name).
    if let Some(Kind::Hole { opts, kind, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        opts.all = false;
        *kind = 0;
    }
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Depth"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "7 mm"})).unwrap();
    h.frames(2);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Hole { depth, .. } if depth == "7 mm"));
}

#[test]
fn tapped_thread_depth_field_keeps_focus_and_typing_separate_from_acceptance() {
    let mut h = Harness::new();
    // Tall enough for the tapped hole's rows and its section, so the partial depth field shows
    // above the dialog's footer (at 1000 px it scrolls under OK, and has no handle).
    h.call("ui.resize", json!({"width": 1600, "height": 1400}));
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    let hole = h.app.run("solid.hole", json!({"position":[20,15,20],"thread":"M6","depth":12})).unwrap()["feature"].as_u64().unwrap();
    let original = h.app.session.doc.to_json();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":hole}})).unwrap();
    h.frames(3);
    // Opening Edit Feature intentionally rolls the marker back; focusing a field must
    // preserve that editing state, and Cancel must restore the original marker too.
    let editing = h.app.session.doc.to_json();
    assert!(handle_at("dialog:Thread depth").is_none(), "full tapping needs no partial-depth field");
    h.step(&json!({"click":{"handle":"dialog:Full thread depth"}})).unwrap();
    h.frames(3);
    assert!(handle_at("dialog:Thread depth").is_some(), "partial depth belongs beside the section");
    h.step(&json!({"click":{"handle":"dialog:Thread depth"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"1 cm / 2"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.to_json(), editing, "selecting and typing a dimension must not apply the model");
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Hole { opts, .. } if !opts.thread_full_depth && opts.thread_depth == "1 cm / 2"));
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), original, "Cancel preserves the accepted design");
}

/// The Preferences split must retain both Hole controls on Tools.
#[test]
fn hole_design_preferences_keep_both_controls_and_cancel_after_page_split() {
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"language":"en", "open":"Tools"}));
    let page = rect_of("prefs:page_body").unwrap();
    for label in ["Snap to centers", "Move by click or drag"] {
        let mut point = None;
        for _ in 0..12 {
            point = h.output.accesskit_update.as_ref().and_then(|tree| {
                tree.nodes.iter().rev().find_map(|(_, node)| {
                    if node.label() != Some(label) {
                        return None;
                    }
                    let b = node.bounds()?;
                    let p = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                    page.contains(p).then_some(p)
                })
            });
            if point.is_some() {
                break;
            }
            h.call("ui.scroll", json!({"x":page.center().x,"y":page.center().y,"delta":-100}));
            h.frames(12);
        }
        let p = point.unwrap_or_else(|| panic!("Hole preference missing from Tools: {label}"));
        h.call("ui.click", json!({"x":p.x,"y":p.y}));
    }
    assert!(h.app.preferences.hole_snaps && h.app.preferences.hole_moves);
    h.call("ui.prefs", json!({"button":"cancel"}));
    assert!(!h.app.preferences.hole_snaps && !h.app.preferences.hole_moves);
}

#[test]
fn editing_a_hole_replaces_its_face_instead_of_adding_one() {
    // #10692: a Single hole has one place; a second face pick while editing replaces it.
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Base"})).unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 10], "length": 20, "width": 30, "height": 10, "operation": "new", "body_name": "Top"})).unwrap();
    let hole = h.app.run("solid.hole", json!({"position": [30, 15, 10], "diameter": 6, "name": "Hole1"})).unwrap()["feature"].as_u64().unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": hole}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "one place on opening");
    let on_top = Vec3::new(10.0, 15.0, 20.0);
    let at = screen(&mut h, on_top);
    h.step(&json!({"click": at})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "the pick replaces the place, not '2 selected'");
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(on_top) < 1e-3), "{:?}", places(&h));
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (again, position) = last_hole(&h);
    assert_eq!(again, hole, "the same feature");
    assert!(position.dist(on_top) < 1e-3, "OK uses the new face: {position:?}");

    // Rebuilding the inputs after a placement change must keep the editor's one-place rule.
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": hole}})).unwrap();
    for (current, next) in [("Single", "Multiple"), ("Multiple", "Single")] {
        h.step(&json!({"widget": current, "near": "Placement"})).unwrap();
        h.step(&json!({"widget": next})).unwrap();
    }
    for point in [Vec3::new(30.0, 15.0, 10.0), on_top] {
        h.step(&json!({"call": "ui.dialogInput", "params": {"index": 0}})).unwrap();
        let at = screen(&mut h, point);
        h.step(&json!({"click": at})).unwrap();
    }
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "changing placement must not allow '2 selected' while editing");
    assert!(matches!(places(&h).as_slice(), [p] if p.dist(on_top) < 1e-3), "{:?}", places(&h));
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (again, position) = last_hole(&h);
    assert_eq!(again, hole, "changing placement still edits the same feature");
    assert!(position.dist(on_top) < 1e-3, "OK uses the last picked face after changing placement: {position:?}");
}

/// #17358: a hole of the root that drills only the Block, placed by script at points exactly on
/// the round side of the Lid's Rod (r 5, axis along x at y 20, z 17, 2 mm over the Block). Edit
/// Hole opens with its place on the Rod, and OK leaves the hole there: it doesn't move onto the
/// Block's top and drill the Block.
#[test]
fn editing_a_hole_at_a_point_on_a_round_face_of_a_body_it_does_not_cut_keeps_it_there() {
    for deg in [3.37f64, 7.5, 10.37] {
        let p = Vec3::new(20.0, 20.0 + 5.0 * deg.to_radians().det_sin(), 17.0 + 5.0 * deg.to_radians().det_cos());
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        h.app.run("component.create", json!({"name": "Lid"})).unwrap();
        h.app
            .run("solid.cylinder", json!({"radius": 5, "height": 40, "base": [0, 20, 17], "axis": "X", "operation": "new", "body_name": "Rod"}))
            .unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let hole = json!({"position": [p.x, p.y, p.z], "direction": [0, 0, -1], "diameter": 1, "depth": 1.5, "participants": ["Block"], "name": "H"});
        let hole = h.app.run("solid.hole", hole).unwrap()["feature"].as_u64().unwrap();
        h.settle();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": hole}})).unwrap();
        h.frames(3);
        let seeded = &h.app.dialog.as_ref().unwrap().inputs[0].items;
        assert!(matches!(seeded.as_slice(), [Sel::Face { body, point, .. }] if body == "Rod" && point.dist(p) < 1e-9), "{deg}°: {seeded:?}");
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let (again, position) = last_hole(&h);
        assert_eq!(again, hole, "the same feature");
        assert!(position.dist(p) < 1e-9, "{deg}°: OK keeps the hole on the Rod, not at {position:?}");
        let m = h.app.run("inspect.measure", json!({})).unwrap();
        let block = m["bodies"].as_array().and_then(|bs| bs.iter().find(|b| b["name"] == "Block")).and_then(|b| b["volume_mm3"].as_f64());
        assert!(block.is_some_and(|v| (v - 16_000.0).abs() < 1e-6), "{deg}°: the Block is not drilled: {block:?}");
    }
}

/// #44846: the same hole with its part and the Rod's moved together: the place is on the Rod where
/// the model shows it, not on a part made earlier that has the same rod in its own frame and stands
/// elsewhere, and OK leaves the hole there.
#[test]
fn editing_a_hole_on_a_moved_body_it_does_not_cut_keeps_it_there() {
    let p = Vec3::new(20.0, 20.0 + 5.0 * 7.5f64.to_radians().det_sin(), 17.0 + 5.0 * 7.5f64.to_radians().det_cos());
    let by = Vec3::new(0.0, 0.0, 50.0);
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    let rod = |name: &str| json!({"radius": 5, "height": 40, "base": [0, 20, 17], "axis": "X", "operation": "new", "body_name": name});
    for (part, body, to) in [("Decoy", "Other", [200, 0, 0]), ("Lid", "Rod", [0, 0, 50]), ("Base", "Block", [0, 0, 50])] {
        let made = h.app.run("component.create", json!({"name": part, "grounded": false})).unwrap();
        if body == "Block" {
            h.app
                .run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": body}))
                .unwrap();
        } else {
            h.app.run("solid.cylinder", rod(body)).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": made["occurrence"], "translate": to})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "Base"})).unwrap();
    let at = p + by;
    let hole = json!({"position": [at.x, at.y, at.z], "direction": [0, 0, -1], "diameter": 1, "depth": 1.5, "participants": ["Block"], "name": "H"});
    let hole = h.app.run("solid.hole", hole).unwrap()["feature"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.settle();
    let (_, saved) = last_hole(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": hole}})).unwrap();
    h.frames(3);
    let seeded = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert!(matches!(seeded.as_slice(), [Sel::Face { body, point, .. }] if body == "Rod" && point.dist(at) < 1e-6), "{seeded:?}");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (again, position) = last_hole(&h);
    assert_eq!(again, hole, "the same feature");
    assert!(position.dist(saved) < 1e-6, "OK keeps the hole at {saved:?}, not at {position:?}");
}

/// #44846: a hole picked on a Lid it does not cut, with only the Lid moved: its place is in the
/// Lid's frame, not in that of the Block it cuts. The window shows it on the Lid, not on a Shelf
/// that has a face where the Block's frame would put the place, and OK leaves the hole there.
#[test]
fn editing_a_hole_picked_on_a_moved_lid_it_does_not_cut_keeps_it_there() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    let plate = |name: &str, height: f64, z: f64| json!({"length": 40, "width": 30, "height": height, "corner": [0, 0, z], "operation": "new", "body_name": name});
    for (part, body, z, to) in [("Lid", "LidBody", 20.0, [0, 0, -10]), ("Shelf", "ShelfBody", 0.0, [0, 0, 20])] {
        let made = h.app.run("component.create", json!({"name": part, "grounded": false})).unwrap();
        h.app.run("solid.box", plate(body, 5.0, z)).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": made["occurrence"], "translate": to})).unwrap();
    }
    h.app.run("solid.box", plate("Block", 10.0, 0.0)).unwrap();
    let at = Vec3::new(20.0, 15.0, 15.0);
    let hole = json!({"position": [at.x, at.y, at.z], "diameter": 6, "through": true, "participants": ["Block"], "name": "H"});
    let hole = h.app.run("solid.hole", hole).unwrap()["feature"].as_u64().unwrap();
    h.settle();
    let (_, saved) = last_hole(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": hole}})).unwrap();
    h.frames(3);
    let seeded = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert!(matches!(seeded.as_slice(), [Sel::Face { body, point, .. }] if body == "LidBody" && point.dist(at) < 1e-6), "{seeded:?}");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (again, position) = last_hole(&h);
    assert_eq!(again, hole, "the same feature");
    assert!(position.dist(saved) < 1e-6, "OK keeps the hole at {saved:?}, not at {position:?}");
}

/// #44846: every way a Single hole's part, and the part it was picked on, can stand. The hole is
/// drilled at its saved place read in the frame of the Block it cuts, and Edit Hole with another
/// diameter leaves that place, the bodies cut and the other parts as they were.
///
/// - picked on: the Block's face, an opening in it (the hole made in the Block's component, or in the
///   design's root), or the face of a Lid the hole does not cut;
/// - Block and Lid: each where it was modelled, moved, or moved and turned;
/// - the bodies cut named, or left to the hole's component;
/// - made before the parts were placed, or after.
///
/// A Decoy made first has the Block's face in its own frame and stands elsewhere. Not here: a new
/// hole over an opening (#44852), and a new hole picked on a Lid placed unlike the Block, which is
/// drilled off the place picked.
#[test]
fn editing_a_hole_keeps_its_place_however_its_parts_stand() {
    use solidcraft_engine::doc::{IDENTITY, Mat, apply_point};
    use solidcraft_engine::kernel::{PointClass, measure};
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum On {
        Face,
        Opening,
        RootOpening,
        Lid(usize),
    }
    let ways = [None, Some(json!({"translate": [7, 3, 0]})), Some(json!({"translate": [50, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}))];
    let mut rows = Vec::new();
    for block in 0..ways.len() {
        for placed_first in [false, true] {
            rows.extend([true, false].map(|named| (block, On::Face, named, placed_first)));
            rows.extend((0..ways.len()).filter(|lid| !placed_first || *lid == block).map(|lid| (block, On::Lid(lid), true, placed_first)));
        }
        rows.extend([On::Opening, On::RootOpening].map(|on| (block, on, true, false)));
    }
    assert_eq!(rows.len(), 30);
    let check = |row: (usize, On, bool, bool)| {
        let (block, on, named, placed_first) = row;
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        let slab = |name: &str, height: f64, z: f64| json!({"length": 120, "width": 120, "height": height, "corner": [-60, -60, z], "operation": "new", "body_name": name});
        let part = |h: &mut Harness, name: &str, body: serde_json::Value| {
            let made = h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap();
            h.app.run("solid.box", body).unwrap();
            made["occurrence"].clone()
        };
        let place = |h: &mut Harness, occurrence: &serde_json::Value, way: usize| -> Mat {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            let Some(mut to) = ways[way].clone() else { return IDENTITY };
            to["occurrence"] = occurrence.clone();
            serde_json::from_value(h.app.run("occurrence.move", to).unwrap()["transform"].clone()).unwrap()
        };
        let decoy = part(&mut h, "Decoy", slab("DecoyBody", 10.0, 0.0));
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": decoy, "translate": [300, 0, 0]})).unwrap();
        let base = part(&mut h, "Base", slab("Block", 10.0, 0.0));
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let lid = match on {
            On::Lid(way) => Some((part(&mut h, "Lid", slab("LidBody", 5.0, 10.0)), way)),
            _ => None,
        };
        let own = Vec3::new(22.0, 13.0, if lid.is_some() { 15.0 } else { 10.0 });
        let place_all = |h: &mut Harness| (place(h, &base, block), lid.as_ref().map_or(IDENTITY, |(lid, way)| place(h, lid, *way)));
        let before = placed_first.then(|| place_all(&mut h));
        h.app.run("component.activate", json!({"component": if lid.is_some() || on == On::RootOpening { "root" } else { "Base" }})).unwrap();
        let at = before.as_ref().map_or(own, |(block, _)| apply_point(block, own));
        let mut hole = json!({"position": [at.x, at.y, at.z], "diameter": 6, "depth": if lid.is_some() { 10 } else { 4 }, "name": "H"});
        if named {
            hole["participants"] = json!(["Block"]);
        }
        let id = h.app.run("solid.hole", hole).unwrap()["feature"].as_u64().unwrap();
        if matches!(on, On::Opening | On::RootOpening) {
            // An opening made since at the hole's place, by a feature before it.
            h.app.run("component.activate", json!({"component": "Base"})).unwrap();
            h.app.run("solid.hole", json!({"position": [22, 13, 0], "diameter": 3, "depth": 10, "name": "Bore"})).unwrap();
            h.app.run("timeline.reorder", json!({"feature": "Bore", "before": "H"})).unwrap();
        }
        let (block_at, lid_at) = before.unwrap_or_else(|| place_all(&mut h));
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.settle();

        let saved = |h: &Harness| (last_hole(h), h.app.session.doc.feature(id).unwrap().participants.clone());
        let others = |h: &Harness| {
            let st = h.app.session.model.state();
            st.bodies.iter().filter(|b| b.name != "Block").map(|b| (b.name.clone(), measure(&b.body).unwrap().volume)).collect::<Vec<_>>()
        };
        // Whether the Block is cut 3.5 mm beside the hole's axis: by 8 mm, not by 6 mm.
        let wide = |h: &Harness| {
            let st = h.app.session.model.state();
            let block = &st.body("Block").unwrap().body;
            [(3.5, 0.0), (-3.5, 0.0), (0.0, 3.5), (0.0, -3.5)]
                .map(|(x, y)| block.classify_point(Vec3::new(22.0 + x, 13.0 + y, 8.0)).unwrap() != PointClass::Inside)
        };
        let (was, stood) = (saved(&h), others(&h));
        assert!(was.0.1.dist(own) < 1e-6, "{row:?}: saved at {:?}", was.0.1);
        assert_eq!(wide(&h), [false; 4], "{row:?}");

        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        h.frames(3);
        let seeded = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
        let (body, shown) = match on {
            On::Face => ("Block", apply_point(&block_at, own)),
            On::Opening | On::RootOpening => ("", apply_point(&block_at, own)),
            On::Lid(_) => ("LidBody", apply_point(&lid_at, own)),
        };
        assert!(
            matches!(seeded.as_slice(), [Sel::Face { body: on, point, .. }] if on == body && point.dist(shown) < 1e-6),
            "{row:?}: {body:?} at {shown:?}, not {seeded:?}"
        );
        let Kind::Hole { diameter, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the hole dialog") };
        *diameter = "8".into();
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{row:?}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let now = saved(&h);
        assert_eq!(now.0.0, was.0.0, "{row:?}: the same feature");
        assert!(now.0.1.dist(was.0.1) < 1e-6, "{row:?}: OK keeps the hole at {:?}, not at {:?}", was.0.1, now.0.1);
        assert_eq!(now.1, was.1, "{row:?}: the bodies it cuts");
        assert_eq!(wide(&h), [true; 4], "{row:?}: the Block has the wider hole at the same place");
        for ((name, before), (_, after)) in stood.iter().zip(others(&h)) {
            assert!((before - after).abs() < 1e-6, "{row:?}: {name} is left alone");
        }
    };
    // Every row is tried, so one run names all that fail.
    let failed: Vec<String> = rows
        .into_iter()
        .filter_map(|row| {
            let why = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(row))).err()?;
            let text = why.downcast_ref::<String>().cloned().or_else(|| why.downcast_ref::<&str>().map(ToString::to_string));
            Some(format!("{row:?}: {}", text.unwrap_or_default()))
        })
        .collect();
    assert!(failed.is_empty(), "{} of 30 rows:\n{}", failed.len(), failed.join("\n"));
}

/// #44846: a hole the design's root makes through two parts, over an opening in the second one, with
/// only the first one moved: Edit Hole shows and keeps its place in the part with the opening.
#[test]
fn editing_a_hole_through_two_parts_keeps_it_at_its_opening() {
    let mut h = Harness::new();
    let slab = |name: &str, height: f64, z: f64| json!({"length": 120, "width": 120, "height": height, "corner": [-60, -60, z], "operation": "new", "body_name": name});
    let lower = h.app.run("component.create", json!({"name": "Under", "grounded": false})).unwrap()["occurrence"].clone();
    h.app.run("solid.box", slab("Lower", 10.0, -12.0)).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "Base", "grounded": false})).unwrap();
    h.app.run("solid.box", slab("Block", 10.0, 0.0)).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let hole = json!({"position": [22, 13, 10], "diameter": 6, "depth": 15, "participants": ["Lower", "Block"], "name": "H"});
    let id = h.app.run("solid.hole", hole).unwrap()["feature"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": "Base"})).unwrap();
    h.app.run("solid.hole", json!({"position": [22, 13, 0], "diameter": 3, "depth": 10, "name": "Bore"})).unwrap();
    h.app.run("timeline.reorder", json!({"feature": "Bore", "before": "H"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": lower, "translate": [7, 3, 0]})).unwrap();
    h.settle();
    let (at, cut) = (Vec3::new(22.0, 13.0, 10.0), h.app.session.doc.feature(id).unwrap().participants.clone());

    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(3);
    let seeded = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    assert!(matches!(seeded.as_slice(), [Sel::Face { point, .. }] if point.dist(at) < 1e-6), "{seeded:?}");
    let Kind::Hole { diameter, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the hole dialog") };
    *diameter = "8".into();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (again, position) = last_hole(&h);
    assert_eq!(again, id, "the same feature");
    assert!(position.dist(at) < 1e-6, "OK keeps the hole at {at:?}, not at {position:?}");
    assert_eq!(h.app.session.doc.feature(id).unwrap().participants, cut, "the bodies it cuts");
}

/// #44892: Edit Holes on a folder leaves the holes of a moved or turned part where they are, also
/// with another part at the place they had before: picked on the face and started in free space
/// above it, each placed with numbers and with expressions, and To Object.
#[test]
fn edit_holes_on_a_folder_leaves_the_holes_of_a_moved_part_in_place() {
    for place in [
        json!({"translate": [0, 0, -40]}),
        json!({"translate": [9, 0, 0]}),
        json!({"axis": [0, 1, 0], "angle": "90 deg", "translate": [70, 5, 0]}),
        json!({"axis": [0, 0, 1], "angle": "90 deg", "translate": [30, -5, -40]}),
    ] {
        let mut h = Harness::new();
        let block = |name: &str| json!({"corner": [0, 0, 0], "length": 46, "width": 32, "height": 18, "operation": "new", "body_name": name});
        h.app.run("parameters.add", json!({"name": "u", "expression": "30 mm"})).unwrap();
        // The other part stands where the first two moves leave room for it.
        h.app.run("component.create", json!({"name": "Rest", "grounded": false})).unwrap();
        h.app.run("solid.box", block("Rest")).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": "Drilled", "grounded": false})).unwrap();
        h.app.run("solid.box", block("Drill")).unwrap();
        for (name, hole) in [
            ("Picked", json!({"position": [13, 9, 18], "depth": 7})),
            ("Picked to", json!({"position": [13, 23, 18], "to": [46, 16, 8]})),
            ("Written", json!({"position": ["u", "9 mm", "18 mm"], "depth": 7})),
            ("Written to", json!({"position": ["u", "23 mm", "18 mm"], "to": [46, 16, 8]})),
            ("Free", json!({"position": [21.5, 9, 25], "direction": [0, 0, -1], "depth": 12})),
            ("Free written", json!({"position": ["u + 9 mm", "9 mm", "25 mm"], "direction": [0, 0, -1], "depth": 12})),
        ] {
            let mut hole = hole;
            hole["diameter"] = json!(5);
            hole["targets"] = json!(["Drill"]);
            hole["name"] = json!(name);
            h.app.run("solid.hole", hole).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let mut moved = place.clone();
        moved["occurrence"] = json!("Drilled:1");
        h.app.run("occurrence.move", moved).unwrap();
        let holes = ["Picked", "Picked to", "Written", "Written to", "Free", "Free written"];
        h.app.run("timeline.group", json!({"name": "Holes", "features": holes})).unwrap();
        h.settle();
        // Each hole's body, middle, direction and depth as the model shows them, and its diameter.
        let shown = |h: &mut Harness| {
            let reply = h.app.run("inspect.holes", json!({})).unwrap();
            let number = |v: &serde_json::Value| (v.as_f64().unwrap() * 1e6).round() / 1e6 + 0.0;
            let mut holes: Vec<(String, Vec<f64>, f64)> = (reply["holes"].as_array().unwrap().iter())
                .map(|hole| {
                    let at = ["center", "axis"].iter().flat_map(|key| hole[*key].as_array().unwrap()).chain([&hole["depth"]]).map(number).collect();
                    (hole["body"].as_str().unwrap().to_string(), at, number(&hole["diameter"]))
                })
                .collect();
            holes.sort_by(|a, b| a.1.iter().zip(&b.1).map(|(x, y)| x.total_cmp(y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal));
            holes
        };
        let before = shown(&mut h);
        assert!(before.len() == 6 && before.iter().all(|(body, _, wide)| body == "Drill" && *wide == 5.0), "{place}: {before:?}");
        h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Holes"}})).unwrap();
        h.frames(3);
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Hole { diameter, .. }) => *diameter = "8 mm".into(),
            _ => panic!("the Hole dialog is open"),
        }
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{place}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let by_hand: Vec<_> = before.into_iter().map(|(body, at, _)| (body, at, 8.0)).collect();
        assert_eq!(shown(&mut h), by_hand, "{place}");
    }
}

/// #44892: a folder's holes stay where they are with a move that is not captured yet, with their
/// part placed twice so that one placement has a face where the other's hole starts, and with a
/// position captured after them. Written places stay written. The diameter and the type change.
#[test]
fn edit_holes_on_a_folder_keeps_the_saved_places() {
    for case in ["pending move", "second placement", "later capture"] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "u", "expression": "30 mm"})).unwrap();
        h.app.run("component.create", json!({"name": "Drilled", "grounded": false})).unwrap();
        let block = json!({"corner": [0, 0, 0], "length": 46, "width": 32, "height": 18, "operation": "new", "body_name": "Drill"});
        h.app.run("solid.box", block).unwrap();
        let down = json!([0, 0, -1]);
        for (name, hole) in [
            ("Picked", json!({"position": [13, 9, 18], "depth": 7})),
            ("Free", json!({"position": [15, 23, 50], "direction": down, "depth": 40})),
            ("Free written", json!({"position": ["u", "9 mm", "50 mm"], "direction": down, "depth": 40})),
            ("Free to", json!({"position": ["u", "23 mm", "25 mm"], "direction": down, "to": [46, 16, 8]})),
        ] {
            let mut hole = hole;
            hole["diameter"] = json!(5);
            hole["targets"] = json!(["Drill"]);
            hole["name"] = json!(name);
            h.app.run("solid.hole", hole).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        match case {
            "second placement" => {
                // Its top is at z = 50, where the first placement's holes in free space start.
                h.app.run("occurrence.copy", json!({"component": "Drilled", "translate": [5, 0, 32]})).unwrap();
            }
            _ => {
                h.app.run("occurrence.move", json!({"occurrence": "Drilled:1", "translate": [5, 0, -5], "capture": false})).unwrap();
                if case == "later capture" {
                    h.app.run("component.capture_position", json!({})).unwrap();
                }
            }
        }
        let holes = ["Picked", "Free", "Free written", "Free to"];
        h.app.run("timeline.group", json!({"name": "Holes", "features": holes})).unwrap();
        h.settle();
        // What each hole saves of its place.
        let saved = |h: &Harness| -> Vec<serde_json::Value> {
            let holes = h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. }));
            let kinds = holes.map(|f| serde_json::to_value(&f.kind).unwrap());
            kinds.map(|k| json!([k["position"], k["at"], k["direction"], k["position_in_component"], k["to"], k["depth"]])).collect()
        };
        let before = saved(&h);
        assert_eq!(before.len(), 4, "{case}");
        h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Holes"}})).unwrap();
        h.frames(3);
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Hole { diameter, kind, cb_diameter, cb_depth, .. }) => {
                *diameter = "6 mm".into();
                *kind = 1;
                *cb_diameter = "9 mm".into();
                *cb_depth = "2 mm".into();
            }
            _ => panic!("the Hole dialog is open"),
        }
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{case}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        assert_eq!(saved(&h), before, "{case}");
        let wide = h.app.session.doc.features.iter().filter(|f| match &f.kind {
            FeatureKind::Hole { diameter, hole, .. } => {
                diameter.as_str().starts_with('6') && matches!(hole, solidcraft_engine::doc::HoleKind::Counterbore { .. })
            }
            _ => false,
        });
        assert_eq!(wide.count(), 4, "{case}: every hole took the new diameter and type");
        // One Undo takes all four back.
        h.app.run("edit.undo", json!({})).unwrap();
        let narrow = h.app.session.doc.features.iter().filter(|f| matches!(&f.kind, FeatureKind::Hole { diameter, .. } if diameter.as_str() == "5"));
        assert_eq!((narrow.count(), saved(&h)), (4, before), "{case}: undone");
    }
}

/// #44892: a thread given to a folder's holes makes each of them again, each at the place it has:
/// with a move that is not captured, with the part turned, and where a second placement has a face at
/// a hole's start.
#[test]
fn a_thread_for_a_folder_of_holes_keeps_the_saved_places() {
    for case in ["pending move", "turned", "second placement"] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "u", "expression": "30 mm"})).unwrap();
        h.app.run("component.create", json!({"name": "Drilled", "grounded": false})).unwrap();
        let block = json!({"corner": [0, 0, 0], "length": 46, "width": 32, "height": 18, "operation": "new", "body_name": "Drill"});
        h.app.run("solid.box", block).unwrap();
        for (name, hole) in [
            ("Picked", json!({"position": [13, 9, 18], "depth": 12})),
            ("Free", json!({"position": [15, 23, 50], "direction": [0, 0, -1], "depth": 44})),
            ("Written", json!({"position": ["u", "9 mm", "18 mm"], "depth": 12})),
            ("Written to", json!({"position": ["u", "23 mm", "18 mm"], "to": [46, 16, 4]})),
        ] {
            let mut hole = hole;
            hole["diameter"] = json!(5);
            hole["targets"] = json!(["Drill"]);
            hole["name"] = json!(name);
            h.app.run("solid.hole", hole).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let moved = match case {
            "second placement" => h.app.run("occurrence.copy", json!({"component": "Drilled", "translate": [5, 0, 32]})),
            "turned" => {
                h.app.run("occurrence.move", json!({"occurrence": "Drilled:1", "axis": [0, 0, 1], "angle": "90 deg", "translate": [30, -5, -40]}))
            }
            _ => h.app.run("occurrence.move", json!({"occurrence": "Drilled:1", "translate": [5, 0, -5], "capture": false})),
        };
        moved.unwrap();
        h.app.run("timeline.group", json!({"name": "Holes", "features": ["Picked", "Free", "Written", "Written to"]})).unwrap();
        h.settle();
        let saved = |h: &Harness| -> Vec<serde_json::Value> {
            let holes = h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. }));
            let kinds = holes.map(|f| serde_json::to_value(&f.kind).unwrap());
            kinds.map(|k| json!([k["position"], k["at"], k["direction"], k["position_in_component"], k["to"]])).collect()
        };
        let before = saved(&h);
        h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Holes"}})).unwrap();
        h.frames(3);
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Hole { opts, .. }) => {
                opts.tapped = true;
                opts.thread = "M6x1".into();
            }
            _ => panic!("the Hole dialog is open"),
        }
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{case}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        assert_eq!(saved(&h), before, "{case}");
        let tapped = h.app.session.doc.features.iter().filter(|f| matches!(&f.kind, FeatureKind::Hole { thread: Some(_), .. }));
        assert_eq!(tapped.count(), 4, "{case}: all have the thread");
    }
}

/// #44892: a hole of the folder picked on a moved Lid it does not cut keeps its place on the Lid,
/// not one where the Block it cuts would put it.
#[test]
fn edit_holes_on_a_folder_leaves_a_hole_picked_on_a_moved_lid_in_place() {
    let mut h = Harness::new();
    let plate = |name: &str, height: f64, z: f64| json!({"length": 44, "width": 34, "height": height, "corner": [0, 0, z], "operation": "new", "body_name": name});
    let lid = h.app.run("component.create", json!({"name": "Lid", "grounded": false})).unwrap();
    h.app.run("solid.box", plate("LidBody", 5.0, 20.0)).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": lid["occurrence"], "translate": [3, 2, -10]})).unwrap();
    h.app.run("solid.box", plate("Block", 10.0, 0.0)).unwrap();
    for (name, at) in [("First", [12, 11, 15]), ("Second", [31, 19, 15])] {
        let hole = json!({"position": at, "diameter": 6, "through": true, "participants": ["Block"], "name": name});
        h.app.run("solid.hole", hole).unwrap();
    }
    h.app.run("timeline.group", json!({"name": "Holes", "features": ["First", "Second"]})).unwrap();
    h.settle();
    let kept = |h: &Harness| -> Vec<(Vec3, Vec<String>)> {
        let holes = h.app.session.doc.features.iter().filter_map(|f| match &f.kind {
            FeatureKind::Hole { position, .. } => Some((position.0, f.participants.clone())),
            _ => None,
        });
        holes.collect()
    };
    let before = kept(&h);
    assert_eq!(before.len(), 2);
    h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Holes"}})).unwrap();
    h.frames(3);
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { diameter, .. }) => *diameter = "8 mm".into(),
        _ => panic!("the Hole dialog is open"),
    }
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let after = kept(&h);
    assert_eq!(after.len(), 2);
    for ((was, cut), (is, cuts)) in before.iter().zip(&after) {
        assert!(is.dist(*was) < 1e-6, "OK keeps the hole at {was:?}, not at {is:?}");
        assert_eq!(cuts, cut, "the bodies it cuts");
    }
    let wide = h.app.run("inspect.holes", json!({})).unwrap();
    let wide: Vec<f64> = wide["holes"].as_array().unwrap().iter().map(|hole| hole["diameter"].as_f64().unwrap()).collect();
    assert!(wide.len() == 2 && wide.iter().all(|d| (d - 8.0).abs() < 1e-6), "{wide:?}");
}

/// Edit Holes on `folder` with `change` made in the dialog, then OK.
fn edit_folder(h: &mut Harness, folder: &str, change: impl FnOnce(&mut Kind)) {
    h.step(&json!({"call": "ui.editFolder", "params": {"folder": folder}})).unwrap();
    h.frames(3);
    change(&mut h.app.dialog.as_mut().expect("the Hole dialog is open").kind);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
}

/// An M6 thread for the holes of the open dialog, which makes each of them again.
fn tap_m6(kind: &mut Kind) {
    let Kind::Hole { opts, .. } = kind else { panic!("the Hole dialog") };
    opts.tapped = true;
    opts.thread = "M6x1".into();
}

/// What the holes save of their places, with the faces they follow, and whether they are tapped.
fn saved_places(h: &Harness) -> (Vec<serde_json::Value>, Vec<bool>) {
    let holes = h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. }));
    let saved = holes.map(|f| {
        let k = serde_json::to_value(&f.kind).unwrap();
        let place = json!([k["position"], k["at"], k["direction"], k["position_in_component"], k["to"], f.face_names]);
        (place, matches!(f.kind, FeatureKind::Hole { thread: Some(_), .. }))
    });
    saved.unzip()
}

/// #44892: a folder's holes made again keep the face they follow: with the face of an earlier body at
/// the same place, with the History rolled back to before them, and after their face has moved.
#[test]
fn a_thread_for_a_folder_of_holes_keeps_the_faces_they_follow() {
    for case in ["another body's face there", "rolled back", "moved face"] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "up", "expression": "0 mm"})).unwrap();
        // Its top is the bottom of Drill, where the holes start.
        let under = json!({"corner": [0, 0, -10], "length": 46, "width": 32, "height": 10, "operation": "new", "body_name": "Under"});
        h.app.run("solid.box", under).unwrap();
        let drill = json!({"corner": [0, 0, 0], "length": 46, "width": 32, "height": "18 mm + up", "operation": "new", "body_name": "Drill"});
        h.app.run("solid.box", drill).unwrap();
        let (start, direction) = if case == "moved face" { (18, [0, 0, -1]) } else { (0, [0, 0, 1]) };
        for (name, x) in [("First", 13), ("Second", 31)] {
            let hole = json!({"position": [x, 9, start], "direction": direction, "diameter": 5, "depth": 12, "targets": ["Drill"], "name": name});
            h.app.run("solid.hole", hole).unwrap();
        }
        h.app.run("timeline.group", json!({"name": "Holes", "features": ["First", "Second"]})).unwrap();
        match case {
            "moved face" => drop(h.app.run("parameters.change", json!({"name": "up", "expression": "4 mm"})).unwrap()),
            "rolled back" => drop(h.app.run("timeline.roll_to", json!({"position": 2})).unwrap()),
            _ => {}
        }
        h.settle();
        let (before, _) = saved_places(&h);
        assert!(before.len() == 2 && before.iter().all(|place| place[5][0].as_str().is_some_and(|name| !name.is_empty())), "{case}: {before:?}");
        edit_folder(&mut h, "Holes", tap_m6);
        h.app.run("timeline.roll_to_end", json!({})).unwrap();
        assert_eq!(saved_places(&h), (before, vec![true, true]), "{case}");
        let failed: Vec<_> = h.app.session.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(failed.is_empty(), "{case}: {failed:?}");
        // Drilled from the face as it is now, in Drill alone.
        let (into, out) = if case == "moved face" { (-1.0, 22.0) } else { (1.0, 0.0) };
        for x in [13.0, 31.0] {
            assert!(!solid_at(&h, Vec3::new(x, 9.0, out + 11.0 * into)) && solid_at(&h, Vec3::new(x, 9.0, out + 15.0 * into)), "{case}: at {x}");
            assert!(solid_at(&h, Vec3::new(x, 9.0, -5.0)), "{case}: Under stays whole at {x}");
        }
    }
}

/// #44892: an angled bottom ticked for a folder goes to its simple holes too.
#[test]
fn an_angled_bottom_for_a_folder_goes_to_its_simple_holes() {
    use solidcraft_engine::doc::HoleKind;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 46, "width": 32, "height": 18})).unwrap();
    let sunk = json!({"position": [13, 9, 18], "diameter": 5, "depth": 9, "type": "counterbore", "cb_diameter": 9, "cb_depth": 2, "name": "Sunk"});
    h.app.run("solid.hole", sunk).unwrap();
    h.app.run("solid.hole", json!({"position": [31, 9, 18], "diameter": 5, "depth": 9, "name": "Plain"})).unwrap();
    h.app.run("timeline.group", json!({"name": "Holes", "features": ["Sunk", "Plain"]})).unwrap();
    edit_folder(&mut h, "Holes", |kind| {
        let Kind::Hole { opts, .. } = kind else { panic!("the Hole dialog") };
        opts.angled = true;
    });
    let kind = |name: &str| match &h.app.session.doc.find_feature(name).unwrap().kind {
        FeatureKind::Hole { hole, .. } => hole.clone(),
        other => panic!("{name}: {}", other.type_name()),
    };
    assert!(matches!(kind("Sunk"), HoleKind::Counterbore { tip_angle: Some(_), .. }), "{:?}", kind("Sunk"));
    assert!(matches!(kind("Plain"), HoleKind::Drilled { .. }), "{:?}", kind("Plain"));
}

/// #44892: one Undo takes back an edit of more holes than Undo keeps steps.
#[test]
fn one_undo_takes_back_a_folder_of_more_holes_than_undo_steps() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 46, "width": 32, "height": 18})).unwrap();
    // Suppressed, so none of them is built each time.
    let holes: Vec<_> = (0..201)
        .map(|_| {
            let made = h.app.run("solid.hole", json!({"position": [13, 9, 18], "diameter": 5, "depth": 9})).unwrap();
            h.app.run("timeline.suppress", json!({"feature": made["feature"], "suppressed": true})).unwrap();
            made["feature"].clone()
        })
        .collect();
    h.app.run("timeline.group", json!({"name": "Holes", "features": holes})).unwrap();
    let wide = |h: &Harness| hole_fields(h).iter().filter(|(diameter, ..)| diameter == "8 mm").count();
    edit_folder(&mut h, "Holes", |kind| {
        let Kind::Hole { diameter, .. } = kind else { panic!("the Hole dialog") };
        *diameter = "8 mm".into();
    });
    assert_eq!(wide(&h), 201);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(wide(&h), 0, "one Undo");
}

/// #44892: with Allow acceptance of failed features on, a diameter that one hole of the folder can't
/// have is kept, with that hole failing, as an edit of the hole alone keeps it (#34504).
#[test]
fn a_folder_keeps_a_failing_hole_only_with_allow_acceptance_of_failed_features() {
    for keep in [false, true] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 46, "width": 32, "height": 18})).unwrap();
        h.app.run("solid.hole", json!({"position": [31, 9, 18], "diameter": 5, "depth": 9, "name": "Plain"})).unwrap();
        let sunk =
            json!({"position": [13, 9, 18], "diameter": 5, "depth": 9, "type": "counterbore", "cb_diameter": 7, "cb_depth": 2, "name": "Sunk"});
        h.app.run("solid.hole", sunk).unwrap();
        h.app.run("timeline.group", json!({"name": "Holes", "features": ["Plain", "Sunk"]})).unwrap();
        h.app.preferences.accept_failed_features = keep;
        h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Holes"}})).unwrap();
        h.frames(3);
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Hole { diameter, .. }) => *diameter = "8 mm".into(),
            _ => panic!("the Hole dialog is open"),
        }
        // Off, OK may be disabled: the click then does nothing.
        let _ = h.step(&json!({"click": {"handle": "dialog:ok"}}));
        h.settle();
        assert_eq!(h.app.dialog.is_none(), keep, "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let wide = hole_fields(&h).iter().filter(|(diameter, ..)| diameter == "8 mm").count();
        assert_eq!(wide, if keep { 2 } else { 0 }, "kept: {keep}");
        let sunk = h.app.session.doc.find_feature("Sunk").unwrap().id;
        assert_eq!(h.app.session.model.result(sunk).is_some_and(|r| r.error.is_some()), keep, "Sunk fails: {keep}");
    }
}

/// #44892: a hole placed by text with a thousands separator (`1 050 mm`, from 0.70.0) keeps it when
/// its folder gets a thread.
#[test]
fn a_thread_for_a_folder_keeps_a_place_saved_with_a_thousands_separator() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures/thousands-separator-0.70.0.sc");
    let mut h = Harness::new();
    h.app.run("doc.open", json!({"path": path})).unwrap();
    h.app.run("timeline.group", json!({"name": "Holes", "features": ["Hole"]})).unwrap();
    h.settle();
    let (before, _) = saved_places(&h);
    assert!(before.len() == 1 && before[0][1].to_string().contains("1 050 mm"), "{before:?}");
    edit_folder(&mut h, "Holes", tap_m6);
    assert_eq!(saved_places(&h), (before, vec![true]));
}

/// Single holes on two faces with the depth typed as `ScrewDepth = 5`: OK runs one command per
/// hole, the first defines `ScrewDepth` and both holes use it, instead of the second hole being
/// refused because the parameter already exists.
#[test]
fn single_holes_on_two_faces_share_a_parameter_typed_in_the_dialog() {
    let mut h = block_as_installed();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
    let before = h.app.session.doc.features.len();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    for p in [Vec3::new(30.0, 20.0, 20.0), Vec3::new(25.0, 0.0, 10.0)] {
        let at = screen(&mut h, p);
        h.step(&json!({"click": at})).unwrap();
    }
    assert_eq!(places(&h).len(), 2, "a place on the top and one on the front: {:?}", places(&h));
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { depth, .. }) => *depth = "ScrewDepth = 5".into(),
        _ => panic!("the Hole dialog is open"),
    }
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let param = h.app.session.doc.param("ScrewDepth").expect("the first hole defines ScrewDepth");
    assert_eq!(param.unit, "mm");
    let depths: Vec<String> = h.app.session.doc.features[before..]
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::Hole { depth, .. } => depth.as_ref().map(|d| d.as_str().to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(depths, ["ScrewDepth", "ScrewDepth"]);
    assert!(!solid_at(&h, Vec3::new(30.0, 20.0, 17.0)) && !solid_at(&h, Vec3::new(25.0, 3.0, 10.0)), "both holes are drilled");
    assert!(solid_at(&h, Vec3::new(30.0, 20.0, 8.0)), "5 mm deep (and its drill point), not through");
}

/// Each hole's (diameter, depth, position) in History order.
fn hole_fields(h: &Harness) -> Vec<(String, Option<String>, Vec3)> {
    h.app
        .session
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::Hole { diameter, depth, position, .. } => Some((diameter.to_string(), depth.as_ref().map(|d| d.to_string()), position.0)),
            _ => None,
        })
        .collect()
}

#[test]
fn edit_holes_on_a_folder_changes_what_was_edited_in_every_hole_and_keeps_the_rest() {
    let mut h = block_as_installed();
    // Bore is through; the others are 4 and 6 mm deep.
    h.app.run("solid.hole", json!({"position": [30, 8, 20], "diameter": 6, "depth": 4, "name": "A"})).unwrap();
    h.app.run("solid.hole", json!({"position": [30, 22, 20], "diameter": 6, "depth": 6, "name": "B"})).unwrap();
    let reply = h.app.run("timeline.group", json!({"name": "Holes", "features": ["Bore", "A", "B"]})).unwrap();
    let folder = solidcraft_engine::doc::ids::ObjectId::from_json(&reply["group"]).unwrap();
    let before = hole_fields(&h);
    h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Holes"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("the Hole dialog opened");
    assert!(d.editing.is_none() && d.inputs.is_empty(), "nothing to pick: each hole keeps its place");
    assert_eq!(crate::hole_folder::summary(&h.app, d), Some((3, "Holes".to_string())));
    // One edit per hole.
    let cmds = crate::dialogs::apply_commands(&h.app, d).unwrap();
    assert_eq!(cmds.iter().map(|(cmd, _)| cmd.as_str()).collect::<Vec<_>>(), ["timeline.edit"; 3]);
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { diameter, .. }) => *diameter = "4 mm".into(),
        _ => panic!("the Hole dialog is open"),
    }
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let after = hole_fields(&h);
    assert_eq!(after.len(), 3);
    for ((_, depth, position), (diameter, depth_now, position_now)) in before.iter().zip(&after) {
        assert_eq!(diameter, "4 mm", "every hole takes the new diameter");
        assert_eq!(depth, depth_now, "and keeps its own depth");
        assert!(position.dist(*position_now) < 1e-9, "and its place");
    }
    assert!(!solid_at(&h, Vec3::new(31.5, 8.0, 18.0)) && solid_at(&h, Vec3::new(33.5, 8.0, 18.0)), "A is 4 mm wide now");
    assert_eq!(h.app.session.doc.timeline_groups[0].id, folder, "still in their folder");
    // A folder with anything but holes has no Edit Holes.
    h.app.run("timeline.group", json!({"name": "Mixed", "features": [h.app.session.doc.features[0].id], "groups": [folder]})).unwrap();
    let mixed = h.app.session.doc.timeline_groups.iter().find(|g| g.name == "Mixed").unwrap().id;
    assert!(crate::hole_folder::holes(&h.app, mixed).is_none());
    assert!(h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Mixed"}})).is_err());
}

/// #17948: a folder of clearance holes opens as one, and a new bolt size sizes each hole and its
/// counterbore for that bolt: ISO 273 normal fit M5 5.5 mm, ISO 4762 M5 (dk 8.5, k 5) with the
/// 0.5 mm gap Ø9.5 × 5.5. A folder that also holds a hole made from its numbers opens from the
/// first hole's numbers, as before, so that hole never takes a bolt size it would keep only as a
/// record.
#[test]
fn edit_holes_on_a_folder_of_clearance_holes_sizes_each_for_a_new_bolt() {
    use solidcraft_engine::doc::HoleKind;
    let mut h = block_as_installed();
    for (name, x, y) in [("C1", 25, 8), ("C2", 25, 22), ("C3", 35, 15)] {
        h.app.run("solid.hole", json!({"position": [x, y, 20], "clearance": "M3", "head": "ISO 4762", "name": name})).unwrap();
    }
    h.app
        .run("solid.hole", json!({"position": [10, 24, 20], "diameter": 3.4, "type": "counterbore", "cb_diameter": 7, "cb_depth": 3, "name": "P"}))
        .unwrap();
    h.app.run("timeline.group", json!({"name": "Bolts", "features": ["C1", "C2"]})).unwrap();
    h.app.run("timeline.group", json!({"name": "Mixed", "features": ["C3", "P"]})).unwrap();
    let opened = |h: &mut Harness, folder: &str| {
        h.step(&json!({"call": "ui.editFolder", "params": {"folder": folder}})).unwrap();
        h.frames(3);
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Hole { opts, .. }) => (opts.clearance, opts.head),
            _ => panic!("the Hole dialog is open"),
        }
    };
    assert_eq!(opened(&mut h, "Mixed"), (false, 0), "P is made from its numbers");
    crate::dialogs::cancel(&mut h.app);
    assert_eq!(opened(&mut h, "Bolts"), (true, 1), "both are M3 socket head clearance holes");
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { opts, .. }) => opts.clearance_size = "M5".into(),
        _ => panic!("the Hole dialog is open"),
    }
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let doc = &h.app.session.doc;
    let sizes = |name: &str| {
        let f = doc.features.iter().find(|f| f.name == name).unwrap();
        let mm = |e: &solidcraft_engine::doc::Expr| doc.eval(e, solidcraft_engine::doc::expr::Kind::Length).unwrap();
        match &f.kind {
            FeatureKind::Hole { diameter, hole: HoleKind::Counterbore { cb_diameter, cb_depth, .. }, clearance, .. } => {
                (clearance.as_ref().map(|c| c.size.clone()), [mm(diameter), mm(cb_diameter), mm(cb_depth)])
            }
            other => panic!("{name}: not a counterbore: {other:?}"),
        }
    };
    for name in ["C1", "C2"] {
        assert_eq!(sizes(name), (Some("M5".to_string()), [5.5, 9.5, 5.5]), "{name}");
    }
    assert_eq!(sizes("C3"), (Some("M3".to_string()), [3.4, 6.5, 3.5]), "not in the folder");
}

/// Edit Holes on a folder that mixes a clearance hole sized for a screw head with a hole made
/// from its numbers opens on the numbers. A Hole Type changed there takes the head off the
/// clearance hole, whose recess the folder's numbers now size, so neither hole is refused: a
/// socket head's counterbore becomes a countersink, and a countersunk head's countersink becomes
/// a counterbore. Each keeps its bolt size and its own clearance diameter.
#[test]
fn a_mixed_folder_changes_the_hole_type_of_a_clearance_hole_sized_for_a_head() {
    use solidcraft_engine::doc::HoleKind;
    let mut h = block_as_installed();
    h.app.run("solid.hole", json!({"position": [25, 8, 20], "clearance": "M3", "head": "ISO 4762", "name": "Cap"})).unwrap();
    h.app
        .run("solid.hole", json!({"position": [10, 24, 20], "diameter": 4, "type": "counterbore", "cb_diameter": 8, "cb_depth": 3, "name": "Bored"}))
        .unwrap();
    h.app.run("solid.hole", json!({"position": [35, 8, 20], "clearance": "M5", "head": "ISO 10642", "name": "Flat"})).unwrap();
    h.app.run("solid.hole", json!({"position": [10, 8, 20], "diameter": 4, "type": "countersink", "cs_diameter": 9, "name": "Sunk"})).unwrap();
    h.app.run("timeline.group", json!({"name": "To countersink", "features": ["Cap", "Bored"]})).unwrap();
    h.app.run("timeline.group", json!({"name": "To counterbore", "features": ["Flat", "Sunk"]})).unwrap();
    let edit = |h: &mut Harness, folder: &str, to: usize, recess: [&str; 2]| {
        h.step(&json!({"call": "ui.editFolder", "params": {"folder": folder}})).unwrap();
        h.frames(3);
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Hole { kind, opts, cb_diameter, cb_depth, cs_diameter, cs_angle, .. }) => {
                assert!(!opts.clearance, "{folder}: a hole in it is made from its numbers");
                *kind = to;
                let [d, second] = recess.map(String::from);
                if to == 1 {
                    (*cb_diameter, *cb_depth) = (d, second);
                } else {
                    (*cs_diameter, *cs_angle) = (d, second);
                }
            }
            _ => panic!("the Hole dialog is open"),
        }
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{folder}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    };
    edit(&mut h, "To countersink", 2, ["10", "90"]);
    edit(&mut h, "To counterbore", 1, ["11", "4"]);
    let doc = &h.app.session.doc;
    let mm = |e: &solidcraft_engine::doc::Expr| doc.eval(e, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    let hole = |name: &str| {
        let f = doc.features.iter().find(|f| f.name == name).unwrap();
        match &f.kind {
            FeatureKind::Hole { diameter, hole, clearance, .. } => {
                let recess = match hole {
                    HoleKind::Countersink { cs_diameter, .. } => ("countersink", mm(cs_diameter), 0.0),
                    HoleKind::Counterbore { cb_diameter, cb_depth, .. } => ("counterbore", mm(cb_diameter), mm(cb_depth)),
                    other => panic!("{name}: {other:?}"),
                };
                (clearance.as_ref().map(|c| (c.size.clone(), c.head.clone())), mm(diameter), recess)
            }
            other => panic!("{name}: not a hole: {other:?}"),
        }
    };
    assert_eq!(hole("Cap"), (Some(("M3".into(), None)), 3.4, ("countersink", 10.0, 0.0)));
    assert_eq!(hole("Bored"), (None, 4.0, ("countersink", 10.0, 0.0)));
    assert_eq!(hole("Flat"), (Some(("M5".into(), None)), 5.5, ("counterbore", 11.0, 4.0)));
    assert_eq!(hole("Sunk"), (None, 4.0, ("counterbore", 11.0, 4.0)));
}

/// Single holes on the block's top and front faces, made with OK; the new Hole features' ids.
fn holes_on_two_faces(h: &mut Harness) -> Vec<u64> {
    let before = h.app.session.doc.features.len();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    for p in [Vec3::new(30.0, 20.0, 20.0), Vec3::new(25.0, 0.0, 10.0)] {
        let at = screen(h, p);
        h.step(&json!({"click": at})).unwrap();
    }
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    h.app.session.doc.features[before..].iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. })).map(|f| f.id).collect()
}

#[test]
fn holes_made_together_share_a_closed_folder_when_preferences_say_so() {
    let mut h = block_as_installed();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
    // Off (the default): each hole is its own entry in History, as before.
    assert_eq!(holes_on_two_faces(&mut h).len(), 2);
    assert!(h.app.session.doc.timeline_groups.is_empty(), "no folder");
    // On: the two holes go into one folder, closed at first.
    crate::prefs::set(&mut h.app, &json!({"hole_group": true})).unwrap();
    let made = holes_on_two_faces(&mut h);
    assert_eq!(made.len(), 2);
    let [folder] = h.app.session.doc.timeline_groups.as_slice() else { panic!("one folder: {:?}", h.app.session.doc.timeline_groups) };
    assert_eq!((folder.name.as_str(), &folder.features, folder.parent), ("Holes", &made, None));
    assert!(!crate::timeline_folders::is_open(&h.app, folder.id, true), "closed at first, in both Histories");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.timeline_groups.is_empty(), "first Undo removes the folder");
    assert_eq!(h.app.session.doc.features.iter().filter(|f| made.contains(&f.id)).count(), 2, "holes remain");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.features.iter().filter(|f| made.contains(&f.id)).count(), 0, "second Undo removes both holes");
    h.app.run("edit.redo", json!({})).unwrap();
    h.app.run("edit.redo", json!({})).unwrap();
    // One hole alone, or a hole edited, stays out of any new folder.
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(5.0, 25.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": made[0]}})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.timeline_groups.len(), 1, "still the one folder");
    assert_eq!(h.app.session.doc.timeline_groups[0].features, made, "holding the same holes");
}

/// The open Hole dialog's (diameter, depth, counterbore diameter, style, through all).
fn hole_form(h: &Harness) -> (String, String, String, usize, bool) {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Hole { diameter, depth, cb_diameter, kind, opts, .. }) => (diameter.clone(), depth.clone(), cb_diameter.clone(), *kind, opts.all),
        other => panic!("the Hole dialog is open, not {other:?}"),
    }
}

/// A 7 mm counterbored hole 6 mm deep on the block's top, made with OK.
fn counterbore_on_top(h: &mut Harness) {
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(h, Vec3::new(30.0, 20.0, 20.0));
    h.step(&json!({"click": at})).unwrap();
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { diameter, depth, kind, cb_diameter, .. }) => {
            *diameter = "7 mm".into();
            *depth = "6 mm".into();
            *kind = 1;
            *cb_diameter = "11 mm".into();
        }
        _ => panic!("the Hole dialog is open"),
    }
    // The counterbore rows move OK down: draw them before clicking it.
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
}

/// Remember the last hole's settings (the new Hole dialog's Options, off by default): a new Hole
/// opens with the type and sizes of the last new hole made, picks empty, and after a restart too.
/// An edit opens with its own hole's settings and has no such option, and with the option off a
/// new Hole opens with the usual defaults again.
#[test]
fn a_new_hole_opens_with_the_last_hole_s_settings_when_its_option_is_on() {
    let mut h = block_as_installed();
    // Tall enough for the new Hole dialog's rows down to its Options, so the option shows above
    // the dialog's footer (at 1000 px it scrolls under OK since the Allowance row, #36051).
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let defaults = hole_form(&h);
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    // Off (the default): nothing is kept, and the next Hole opens with the defaults.
    counterbore_on_top(&mut h);
    assert_eq!(h.app.preferences.hole_last, crate::hole_presets::LastHole::default(), "nothing kept while it is off");
    h.step(&json!({"start": "solid.hole"})).unwrap();
    assert_eq!(hole_form(&h), defaults);
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    // On, from the dialog's Options: the next new Hole starts from the last one's settings, with
    // nothing picked yet.
    h.step(&json!({"start": "solid.hole"})).unwrap();
    h.frames(2);
    // Scrolled to first: the Options can lie below what the dialog shows.
    h.step(&json!({"widget": "Remember the last hole's settings"})).unwrap();
    assert!(h.app.preferences.hole_remember, "the option is on");
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    assert!(h.app.preferences.hole_remember, "and stays on after Cancel");
    h.app.run("edit.undo", json!({})).unwrap();
    counterbore_on_top(&mut h);
    let remembered = ("7 mm".to_string(), "6 mm".to_string(), "11 mm".to_string(), 1, false);
    h.step(&json!({"start": "solid.hole"})).unwrap();
    assert_eq!(hole_form(&h), remembered);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs.iter().all(|input| input.items.is_empty()), "the picks are not kept: {:?}", d.inputs);
    assert_eq!(d.active, 0, "the face is picked first");
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    // An edit opens with the edited hole's own settings.
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Bore"}})).unwrap();
    h.frames(3);
    let (diameter, _, _, kind, all) = hole_form(&h);
    assert_eq!((diameter.as_str(), kind, all), ("10", 0, true), "Bore is a 10 mm simple hole through all");
    assert!(h.widget("Remember the last hole's settings").is_none(), "an edit has no such option");
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.settle();
    // Saved and read back, as after a restart.
    let saved = serde_json::to_value(&h.app.preferences).unwrap();
    assert_eq!(saved["hole_last"]["style"], "counterbore", "{}", saved["hole_last"]);
    let mut restarted = block_as_installed();
    restarted.app.preferences = crate::prefs::lenient(&saved);
    restarted.step(&json!({"start": "solid.hole"})).unwrap();
    assert_eq!(hole_form(&restarted), remembered);
    restarted.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    // A saved row this version can't read is dropped, and the other preferences stay.
    let mut corrupt = saved.clone();
    corrupt["hole_last"] = json!({"style": "oval"});
    let read = crate::prefs::lenient(&corrupt);
    assert_eq!(read.hole_last, crate::hole_presets::LastHole::default());
    assert!(read.hole_remember && read.length_decimals == h.app.preferences.length_decimals);
    // Off again: the defaults, though the last settings are kept for when it is turned on.
    crate::prefs::set(&mut h.app, &json!({"hole_remember": false})).unwrap();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    assert_eq!(hole_form(&h), defaults);
    assert_ne!(h.app.preferences.hole_last, crate::hole_presets::LastHole::default());
}

/// Edit Holes on a folder changes holes already made, so the last hole's settings stay as they
/// were.
#[test]
fn edit_holes_on_a_folder_leaves_the_last_hole_s_settings() {
    let mut h = block_as_installed();
    // A beside Bore, so the two make one run of History for the folder.
    h.app.run("solid.hole", json!({"position": [30, 8, 20], "diameter": 6, "depth": 4, "name": "A"})).unwrap();
    h.app.run("timeline.group", json!({"name": "Holes", "features": ["Bore", "A"]})).unwrap();
    crate::prefs::set(&mut h.app, &json!({"hole_remember": true})).unwrap();
    counterbore_on_top(&mut h);
    let last = h.app.preferences.hole_last.clone();
    assert_ne!(last, crate::hole_presets::LastHole::default(), "the counterbore's settings are kept");
    h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Holes"}})).unwrap();
    h.frames(3);
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { diameter, .. }) => *diameter = "4 mm".into(),
        _ => panic!("the Hole dialog is open"),
    }
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert_eq!(hole_fields(&h).iter().filter(|(diameter, ..)| diameter == "4 mm").count(), 2, "both holes in the folder were edited");
    assert_eq!(h.app.preferences.hole_last, last);
}

/// The block's Hole dialog with a place picked at the middle of the top and the extent To
/// Object, and the reference under `hit` clicked as the view clicks it: the dialog's candidate,
/// then its pick. The To Object pick it holds, and the `to` OK sends.
fn hole_to(h: &mut Harness, hit: Hit) -> (Option<Sel>, serde_json::Value) {
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(h, MIDDLE);
    h.step(&json!({"click": at})).unwrap();
    let mut d = h.app.dialog.take().unwrap();
    crate::dialogs::set_to_object(&mut d.inputs, &mut d.active, true);
    if let Some(sel) = d.candidate(&h.app.session, &hit) {
        d.pick(&h.app.session, sel);
    }
    let picked = d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()).cloned();
    let to = crate::dialogs::apply_commands(&h.app, &d).map(|c| c[0].1["to"].clone()).unwrap_or_default();
    h.app.dialog = Some(d);
    h.frames(2);
    (picked, to)
}

/// To Object takes a construction plane (#8527): the hole ends on it and follows it when a
/// parameter moves it, and Edit Feature shows the plane again.
#[test]
fn a_hole_to_a_construction_plane_follows_it() {
    let mut h = block_as_installed();
    h.app.run("parameters.add", json!({"name": "H", "expression": "8 mm"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Floor"})).unwrap();
    let floor = h.app.session.doc.find_feature("Floor").unwrap().id;
    let plane = Sel::Plane { name: "Floor".into(), feature: Some(floor) };
    let (picked, to) = hole_to(&mut h, Hit::Plane { name: "Floor".into(), point: Vec3::new(MIDDLE.x, MIDDLE.y, 8.0), feature: Some(floor) });
    assert_eq!(picked.as_ref(), Some(&plane));
    assert_eq!(to, json!({"plane": floor.to_string()}));
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(!solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 9.0)) && solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 5.0)), "the hole ends at z 8");
    h.app.run("parameters.change", json!({"name": "H", "expression": "4 mm"})).unwrap();
    h.settle();
    assert!(
        !solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 5.0)) && solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 1.0)),
        "the hole follows the plane to z 4"
    );
    let (id, _) = last_hole(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()), Some(&plane));
}

/// To Object takes a construction point (#8527): the hole ends at its depth.
#[test]
fn a_hole_to_a_construction_point_ends_at_its_depth() {
    let mut h = block_as_installed();
    h.app.run("construct.point.vertex", json!({"point": {"point": [5, 5, 6]}, "name": "Tip"})).unwrap();
    let tip = h.app.session.doc.find_feature("Tip").unwrap().id;
    let (picked, to) = hole_to(&mut h, Hit::ConstructionPoint { name: "Tip".into(), feature: Some(tip) });
    assert_eq!(picked, Some(Sel::ConstructionPoint { name: "Tip".into(), feature: Some(tip) }));
    assert_eq!(to, json!({"construct_point": tip.to_string()}));
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(!solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 7.0)) && solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 3.0)), "the hole ends at z 6");
}

/// To Object takes a part's origin plane, as the view names it (`o:<ids>/origin/XY`) (#8527): the
/// hole ends where the part puts the plane, and Edit Feature shows the plane again.
#[test]
fn a_hole_to_a_parts_origin_plane_ends_on_it_and_shows_it_again() {
    let mut h = block_as_installed();
    let created = h.app.run("component.create", json!({"name": "Gauge", "grounded": false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 8]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.settle();
    let key = solidcraft_engine::origins::key(&[occurrence], "XY");
    let plane = Sel::Plane { name: key.clone(), feature: None };
    let (picked, to) = hole_to(&mut h, Hit::Plane { name: key.clone(), point: Vec3::new(MIDDLE.x, MIDDLE.y, 8.0), feature: None });
    assert_eq!(picked.as_ref(), Some(&plane));
    assert_eq!(to, json!({"plane": key}));
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(!solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 9.0)) && solid_at(&h, Vec3::new(MIDDLE.x, MIDDLE.y, 5.0)), "the hole ends at z 8");
    let (id, _) = last_hole(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()), Some(&plane));
}

/// `face_sel_on` measures the triangles only of bodies whose box lies within reach of the point,
/// and picks what measuring them all picks (a hole at a point finds its face this way, for every
/// hole of a folder, at each frame).
mod face_scan_boxes {
    use std::time::Instant;

    use solidcraft_engine::Session;
    use solidcraft_engine::doc::ModelBody;
    use solidcraft_engine::kernel::{self, FaceSurface};

    use super::*;
    use crate::dialogs::{FACE_BODIES_SCANNED, FACE_SCAN_ALL, face_sel_on};

    /// The scan as it was: every triangle of every body, nearest first, the tolerance of the body found.
    fn reference(s: &Session, only: Option<&str>, p: Vec3) -> Option<Sel> {
        if !p.is_finite() {
            return None;
        }
        let st = s.world_state().unwrap_or_default();
        let mut best: Option<(f64, &ModelBody, usize)> = None;
        for b in st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n)) {
            let m = b.mesh();
            for (t, f) in m.triangles.iter().zip(&m.tri_face) {
                let Some([a, bb, c]) = m.tri(t) else { continue };
                let d = cad_geom::simplify::closest_on_triangle(p, a, bb, c).dist(p);
                if best.as_ref().is_none_or(|(bd, _, _)| d < *bd) {
                    best = Some((d, b, *f as usize));
                }
            }
        }
        let (d, body, index) = best?;
        let tolerance = match kernel::face_surface(&body.body, index) {
            Some(FaceSurface::Plane { .. }) | None => 1e-3,
            Some(_) => body.display_tol(),
        } + 1e-6 * p.len();
        (d <= tolerance).then(|| Sel::Face { body: body.name.clone(), index, point: p })
    }

    /// The block (40 x 30 x 20) with `n` small spheres beside it.
    fn crowd(n: usize) -> Harness {
        let mut h = block_as_installed();
        for i in 0..n {
            let center = [(i % 20) as f64 * 10.0, 60.0 + (i / 20) as f64 * 10.0, 0.0];
            h.app.run("solid.sphere", json!({"radius": 4, "center": center, "operation": "new", "body_name": format!("S{i}")})).unwrap();
        }
        h
    }

    fn scanned(run: impl FnOnce()) -> usize {
        let before = FACE_BODIES_SCANNED.with(std::cell::Cell::get);
        run();
        FACE_BODIES_SCANNED.with(std::cell::Cell::get) - before
    }

    #[test]
    fn the_same_face_is_picked_as_measuring_every_body() {
        let mut h = crowd(30);
        // A box standing on the block: the two share a face.
        h.app
            .run("solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 20], "operation": "new", "body_name": "Twin"}))
            .unwrap();
        let s = &h.app.session;
        let block = s.world_state().unwrap().bodies[0].name.clone();
        // Planar tolerance at (30, 20, 20), and the point that far above the top face, a hair in and out.
        let tol = 1e-3 + 1e-6 * Vec3::new(30.0, 20.0, 20.0).len();
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let points = [
            at(30.0, 20.0, 20.0),              // on the face shared by Block and Twin
            at(30.0, 5.0, 0.0),                // on the block's bottom
            at(0.0, 60.0, 4.0),                // on a sphere
            at(0.0, 60.0, 0.0),                // inside a sphere
            at(20.0, 15.0, 40.0),              // in the air
            at(30.0, 20.0, 20.0 + tol - 1e-7), // just in the tolerance
            at(30.0, 20.0, 20.0 + tol + 1e-7), // just out of it
            at(30.0, 20.0, 5.0),               // inside the block
            at(1e7, 0.0, 0.0),
            at(0.0, -1e7, 1e7),
            at(f64::NAN, 0.0, 0.0),
            at(0.0, f64::INFINITY, 0.0),
            at(f64::NEG_INFINITY, f64::NAN, 0.0),
        ];
        for p in points {
            for only in [None, Some(block.as_str()), Some("Twin"), Some("S3"), Some("none")] {
                let mut fast = None;
                let n = scanned(|| fast = face_sel_on(s, only, p));
                assert_eq!(fast, reference(s, only, p), "{p:?} on {only:?}");
                assert!(n < 3, "{n} bodies measured at {p:?} on {only:?}");
            }
        }
        assert!(matches!(face_sel_on(s, None, points[0]), Some(Sel::Face { ref body, .. }) if *body == block), "the first body of a shared face");
        assert!(face_sel_on(s, None, points[5]).is_some() && face_sel_on(s, None, points[6]).is_none(), "the tolerance still decides");
    }

    #[test]
    fn a_moved_component_is_found_in_its_own_frame() {
        let mut h = block_as_installed();
        let lid = h.app.run("component.create", json!({"name": "Lid", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app
            .run("solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [0, 40, 0], "operation": "new", "body_name": "LidPlate"}))
            .unwrap();
        // Offset Surface leaves the face it was made from, and its dialog finds it by its point.
        h.app
            .run("surface.offset", json!({"faces": [[5, 50, 5]], "body": "LidPlate", "distance": 8, "body_name": "Skin", "name": "Raised"}))
            .unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": lid, "translate": [100, 0, 0]})).unwrap();
        let id = h.app.session.doc.find_feature("Raised").expect("the offset").id;
        let faces = |h: &Harness| crate::dialogs::for_feature(&h.app, id, None).expect("the offset's dialog").inputs[0].items.clone();
        let (mut fast, mut all) = (Vec::new(), Vec::new());
        let n_fast = scanned(|| fast = faces(&h));
        FACE_SCAN_ALL.with(|a| a.set(true));
        let n_all = scanned(|| all = faces(&h));
        FACE_SCAN_ALL.with(|a| a.set(false));
        assert_eq!(fast, all);
        // The saved point, (5, 50, 5) in the component, is met where the move shows it.
        let [Sel::Face { body, point, .. }] = fast.as_slice() else { panic!("one face: {fast:?}") };
        assert_eq!(body, "LidPlate");
        assert!((*point - Vec3::new(105.0, 50.0, 5.0)).len() < 1e-9, "{point:?}");
        assert!(0 < n_fast && n_fast < n_all, "{n_fast} bodies measured, {n_all} without the boxes");
    }

    /// ms per call of a ten-hole folder's commands (the dialog open on it), over `crowd`'s bodies and
    /// then over one body, measuring every body (as before) and the boxes' reach, alternately.
    /// `cargo test -p solidcraft-ui-egui --lib face_scan_boxes::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "bench: prints ms per call"]
    fn bench_ten_holes_over_many_bodies_and_over_one() {
        for (label, spheres) in [("30 bodies", 30), ("300 bodies", 300), ("one body", 0)] {
            let mut h = crowd(spheres);
            let mut names = Vec::new();
            for i in 0..10 {
                let name = format!("H{i}");
                h.app.run("solid.hole", json!({"position": [2 + 4 * i, 25, 20], "diameter": 2, "depth": 3, "name": name})).unwrap();
                names.push(name);
            }
            if spheres == 0 {
                // One body to measure, two rows of round bumps joined on its top, clear of the holes:
                // no box can skip it.
                for i in 0..20 {
                    let center = [2 + 4 * (i % 10), if i < 10 { 28 } else { 20 }, 20];
                    h.app.run("solid.sphere", json!({"radius": 1.5, "center": center, "operation": "join"})).unwrap();
                }
                assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1, "one body");
            }
            h.app.run("timeline.group", json!({"name": "Ten", "features": names})).unwrap();
            h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Ten"}})).unwrap();
            h.frames(3);
            let run = |h: &Harness| crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().expect("the folder dialog")).unwrap();
            let (mut old, mut new) = (0.0, 0.0);
            let (first, second) = (run(&h), {
                FACE_SCAN_ALL.with(|a| a.set(true));
                let all = run(&h);
                FACE_SCAN_ALL.with(|a| a.set(false));
                all
            });
            assert_eq!(first, second, "the same commands");
            for _ in 0..5 {
                for all in [true, false] {
                    FACE_SCAN_ALL.with(|a| a.set(all));
                    let start = Instant::now();
                    for _ in 0..4 {
                        assert_eq!(run(&h).len(), 10);
                    }
                    *(if all { &mut old } else { &mut new }) += start.elapsed().as_secs_f64() * 1000.0 / 20.0;
                }
            }
            FACE_SCAN_ALL.with(|a| a.set(false));
            println!("{label}, 10 holes: {old:.2} ms per call measuring every body, {new:.2} ms with the boxes");
        }
    }
}

/// #36051: Edit Holes on a folder whose first hole follows a bolt parameter (`screw`, M4 now): a
/// screw head chosen there is no new bolt size. Each hole keeps its own bolt, and each one that
/// follows the parameter takes the size it comes to written out, as one hole's window sends it with
/// a head, so the M6 hole stays M6 and no hole's head is refused.
#[test]
fn a_folder_takes_a_head_and_each_hole_keeps_its_bolt() {
    let mut h = block_as_installed();
    h.app.run("parameters.add", json!({"name": "screw", "expression": "M4", "unit": "text"})).unwrap();
    for (name, x, y, bolt) in [("F1", 22, 8, "screw"), ("F2", 32, 22, "M6"), ("F3", 8, 24, "screw")] {
        h.app.run("solid.hole", json!({"position": [x, y, 20], "clearance": bolt, "name": name})).unwrap();
    }
    h.app.run("timeline.group", json!({"name": "Bolts", "features": ["F1", "F2", "F3"]})).unwrap();
    h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Bolts"}})).unwrap();
    h.frames(3);
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { kind, opts, .. }) => {
            assert_eq!((opts.clearance, opts.clearance_size.as_str()), (true, "M4"), "opened from F1, which follows `screw`");
            *kind = 1;
            opts.head = crate::dialogs_hole::SCREW_HEADS.iter().position(|h| h.1 == Some("ISO 4762")).unwrap();
        }
        _ => panic!("the Hole dialog is open"),
    }
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let bolt = |h: &Harness, name: &str| match &h.app.session.doc.find_feature(name).unwrap().kind {
        FeatureKind::Hole { clearance: Some(c), .. } => (c.size.clone(), c.head.clone()),
        other => panic!("{name}: {other:?}"),
    };
    let head = Some("ISO 4762".to_string());
    assert_eq!(
        [bolt(&h, "F1"), bolt(&h, "F2"), bolt(&h, "F3")],
        [("M4".to_string(), head.clone()), ("M6".to_string(), head.clone()), ("M4".to_string(), head)]
    );
}

/// #36051: Edit Holes on a folder of tapped holes, one with a modelled thread, takes a new
/// allowance on the others; the modelled thread, which takes none, is left without, and OK goes
/// through.
#[test]
fn a_folder_with_a_modelled_thread_takes_an_allowance_on_the_others() {
    let mut h = block_as_installed();
    h.app.run("solid.hole", json!({"position": [25, 8, 20], "thread": "M3", "name": "Cosmetic"})).unwrap();
    h.app.run("solid.hole", json!({"position": [32, 22, 20], "thread": "M3", "modeled": true, "name": "Modelled"})).unwrap();
    h.app.run("timeline.group", json!({"name": "Tapped", "features": ["Cosmetic", "Modelled"]})).unwrap();
    h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Tapped"}})).unwrap();
    h.frames(3);
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Hole { opts, .. }) => opts.allowance = "0.2 mm".into(),
        _ => panic!("the Hole dialog is open"),
    }
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let allowance = |h: &Harness, name: &str| match &h.app.session.doc.find_feature(name).unwrap().kind {
        FeatureKind::Hole { allowance, .. } => allowance.as_ref().map(ToString::to_string),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!((allowance(&h, "Cosmetic").as_deref(), allowance(&h, "Modelled")), (Some("0.2 mm"), None));
}

/// #36051: Edit Holes on a mixed folder whose first hole follows a bolt parameter opens on the
/// numbers, and forgets the parameter with the bolt: nothing sends it back.
#[test]
fn a_mixed_folder_forgets_the_bolt_parameter_of_its_first_hole() {
    let mut h = block_as_installed();
    h.app.run("parameters.add", json!({"name": "screw", "expression": "M4", "unit": "text"})).unwrap();
    h.app.run("solid.hole", json!({"position": [22, 8, 20], "clearance": "screw", "name": "F1"})).unwrap();
    h.app.run("solid.hole", json!({"position": [32, 22, 20], "diameter": 3, "name": "P"})).unwrap();
    h.app.run("timeline.group", json!({"name": "Mixed", "features": ["F1", "P"]})).unwrap();
    h.step(&json!({"call": "ui.editFolder", "params": {"folder": "Mixed"}})).unwrap();
    h.frames(3);
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Hole { opts, .. }) => assert_eq!((opts.clearance, opts.clearance_follows.as_ref()), (false, None)),
        _ => panic!("the Hole dialog is open"),
    }
}
