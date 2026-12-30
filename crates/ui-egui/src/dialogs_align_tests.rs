use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::{Kind, Vec3, apply_commands, edge_sel};
use crate::scenario::Harness;
use crate::viewport::Hit;

fn align_click(h: &mut Harness, name: &str) {
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("dialog:{name}")}})).unwrap();
    h.frames(3);
}

#[test]
fn cumulative_snap_keeps_the_axis_and_seat_refuses_a_bad_pair_and_places_once() {
    let mut h = plate_and_peg();
    let before = bounds_of(&h, "Peg");
    let undo = h.app.session.undo.len();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104.0, 20.0, 0.0));
    click_edge(&mut h, Vec3::new(49.0, 20.0, 10.0));
    align_click(&mut h, "action:keep_match");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);
    let commands = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let first = commands(&h).unwrap();
    assert_eq!(first[0].0, "solid.move");
    assert_eq!(first[0].1["matrix"][3], json!(-55.0));
    assert_eq!(first[0].1["matrix"][11], json!(0.0));
    pick_face(&mut h, 1, Vec3::new(100., 20., 0.));
    pick_face(&mut h, 2, Vec3::new(20., 20., 10.));
    align_click(&mut h, "action:keep_match");
    let seated = commands(&h).unwrap();
    assert_eq!(seated[0].1["matrix"][11], json!(10.0));
    let d = h.app.dialog.as_mut().unwrap();
    // A pick on the original pin centre would move it ten units off the bore.
    d.inputs[1].items = vec![Sel::Vertex { body: "Peg".into(), point: Vec3::new(100., 20., 0.) }];
    d.inputs[2].items = vec![Sel::Vertex { body: "Plate".into(), point: Vec3::new(55., 20., 10.) }];
    assert!(commands(&h).unwrap_err().contains("match 1"));
    assert_eq!(crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), seated);
    assert_eq!(h.app.session.undo.len(), undo);
    align_click(&mut h, "action:undo_match");
    assert_eq!(commands(&h).unwrap(), first);
    pick_face(&mut h, 1, Vec3::new(100., 20., 0.));
    pick_face(&mut h, 2, Vec3::new(20., 20., 10.));
    align_click(&mut h, "ok");
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_on_hole_axis(bounds_of(&h, "Peg"), [10., 16.], "retained placement");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(bounds_of(&h, "Peg"), before);
}

#[test]
fn cumulative_snap_clears_the_preview_without_changing_the_design() {
    let mut h = plate_and_peg();
    let before = bounds_of(&h, "Peg");
    let undo = h.app.session.undo.len();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    click_edge(&mut h, Vec3::new(49., 20., 10.));
    align_click(&mut h, "action:keep_match");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    click_edge(&mut h, Vec3::new(49., 20., 10.));
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err().contains("already"));
    align_click(&mut h, "action:clear_matches");
    let d = h.app.dialog.as_ref().unwrap();
    assert!(crate::dialogs::preview_commands(&h.app, d).is_err());
    assert!(d.inputs[1].items.is_empty() && d.inputs[2].items.is_empty());
    crate::dialogs::cancel(&mut h.app);
    assert_eq!(bounds_of(&h, "Peg"), before);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// Two bores 30 mm apart on a copy turned a quarter turn. The seat can face either way
/// without changing either centreline. A datum, in contrast, has an explicit direction.
#[test]
fn two_bores_and_a_seat_in_every_order() {
    use super::cumulative::with_axis_senses;
    use cad_geom::affine::{IDENTITY, apply_point};
    use cad_geom::rigid_match::{Reference::*, fit_from, holds};
    let (x, y, z) = ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
    let bores = [(Line([0.; 3], z), Line([50., 20., 0.], z)), (Line([30., 0., 0.], z), Line([50., 50., 0.], z))];
    for normal in [z, [0., 0., -1.]] {
        let seat = (Plane([0., 0., 5.], z), Plane([50., 20., 22.], normal));
        let refs = [bores[0], bores[1], seat];
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let mut start = IDENTITY;
            let mut pairs = Vec::new();
            let mut axes = Vec::new();
            for index in order {
                if index != 2 {
                    axes.push(pairs.len());
                }
                pairs.push(refs[index]);
                let (p, _) = with_axis_senses(&mut pairs, &axes, &|trial| {
                    let result = fit_from(&start, trial, [x, y], 1e-7, 1e-5)?;
                    assert!(holds(&result.0.matrix, trial, 1e-7, 1e-5));
                    Some(result)
                })
                .unwrap();
                start = p.matrix;
                assert_eq!(p.slides, usize::from(!pairs.contains(&seat)) + 2 * usize::from(axes.is_empty()));
                assert_eq!(p.turns, usize::from(axes.len() < 2));
            }
            for (point, want) in [([0., 0., 5.], [50., 20., 22.]), ([30., 0., 5.], [50., 50., 22.]), ([0., 0., 6.], [50., 20., 22. + normal[2]])] {
                let got = apply_point(&start, point);
                assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-7), "{order:?} {got:?}");
            }
        }
    }
    let fit = |p: &[_]| fit_from(&IDENTITY, p, [x, y], 1e-7, 1e-5);
    let mut wrong_spacing = [bores[0], (bores[1].0, Line([50., 51., 0.], z))];
    assert!(with_axis_senses(&mut wrong_spacing, &[0, 1], &fit).is_none());
    let mut directed = [bores[0], (Plane([0.; 3], z), Plane([0.; 3], z).reversed())];
    assert!(with_axis_senses(&mut directed, &[], &fit).is_none());
}

/// Every ordered triple of point, axis and plane pairs, with the copy tipped far enough
/// that a model edge's canonical direction can change sign. Check every prefix, too.
#[test]
fn matching_a_rotated_copy_keeps_each_prefix() {
    use super::cumulative::with_axis_senses;
    use cad_geom::affine::{self, IDENTITY};
    use cad_geom::rigid_match::{Reference::*, fit_from, holds};
    let (x, y, z) = ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
    let turn = affine::rotation([0.; 3], [2., -3., 1.], 2.4).unwrap();
    let copy = affine::then(&turn, &affine::translation_of([50., 20., 17.])).unwrap();
    let picks = |p, d| [Point(p), Line(p, d), Plane(p, d)];
    for a in picks([2., 7., 6.], z) {
        for b in picks([21., 24., 16.], x) {
            for c in picks([10., -3., 11.], y) {
                let mut start = IDENTITY;
                let mut pairs = Vec::new();
                let mut axes = Vec::new();
                for from in [a, b, c] {
                    let to = match from.moved(&copy) {
                        Line(p, d) => {
                            axes.push(pairs.len());
                            Line(p, affine::canonical_axis_direction(d))
                        }
                        other => other,
                    };
                    pairs.push((from, to));
                    start = with_axis_senses(&mut pairs, &axes, &|trial| {
                        let (pose, _) = fit_from(&start, trial, [x, y], 1e-7, 1e-5)?;
                        assert!(holds(&pose.matrix, trial, 1e-7, 1e-5));
                        Some(pose.matrix)
                    })
                    .unwrap_or_else(|| panic!("no fit for {pairs:?}"));
                }
            }
        }
    }
}

#[test]
fn the_next_pick_reaches_the_other_plate_and_flip_keeps_both_bores() {
    use super::cumulative::skip_body;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":60,"width":40,"height":5,"body_name":"Plate"})).unwrap();
    for x in [15, 45] {
        h.app.run("solid.cylinder", json!({"radius":4,"height":7,"base":[x,20,-1],"operation":"cut"})).unwrap();
    }
    let reply = h.app.run("solid.move", json!({"bodies":["Plate"],"copy":true,"matrix":[0,-1,0,120,1,0,0,0,0,0,1,20]})).unwrap();
    let copy = reply["created_bodies"][0].as_str().unwrap();
    h.app.cam.distance = 280.;
    h.settle();
    h.app.session.selection.clear();
    h.app.start("solid.align");
    align_click(&mut h, "Cumulative snap");
    let undo = h.app.session.undo.len();
    for y in [15., 45.] {
        click_edge(&mut h, Vec3::new(y + 4., 20., 5.));
        assert_eq!(h.app.dialog.as_ref().unwrap().active, 2);
        // Mix a circular rim and a cylindrical wall on the second bore.
        if y == 15. {
            click_edge(&mut h, Vec3::new(104., y, 25.));
        } else {
            pick_body_face(&mut h, 2, copy, Vec3::new(104., y, 22.));
        }
        align_click(&mut h, "action:keep_match");
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.active, 1);
        assert!(skip_body(d, copy));
        assert!(!skip_body(d, "Plate"));
    }
    let triad = super::cumulative::triad(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(triad.rings, [false; 3]);
    let d = h.app.dialog.as_mut().unwrap();
    d.awaiting_pick = true;
    assert!(super::cumulative::triad(&h.app, h.app.dialog.as_ref().unwrap()).is_none());
    pick_body_face(&mut h, 1, "Plate", Vec3::new(30., 10., 5.));
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.active, 2);
    assert!(skip_body(d, "Plate"));
    assert!(!skip_body(d, copy));
    pick_body_face(&mut h, 2, copy, Vec3::new(110., 30., 25.));
    let extent = [Vec3::new(15., 20., 0.), Vec3::new(45., 20., 5.)];
    assert_box(placed(&h, extent), [100., 15., 25.], [100., 45., 30.]);
    align_click(&mut h, "Flip");
    assert_box(placed(&h, extent), [100., 15., 20.], [100., 45., 25.]);
    align_click(&mut h, "action:keep_match");
    align_click(&mut h, "action:flip_kept_3");
    assert_box(placed(&h, extent), [100., 15., 25.], [100., 45., 30.]);
    align_click(&mut h, "ok");
    h.settle();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_box(bounds_of(&h, "Plate"), [0., 0., 0.], [60., 40., 5.]);
}

/// The Undo or Redo key while the dialog is open.
fn undo_key(h: &mut Harness, key: &str) {
    h.step(&json!({"key": key, "cmd": true})).unwrap();
    h.frames(4);
}

/// Ctrl+Z after Keep match took the design's last step instead of the match. It goes back through
/// the dialog's own steps first, picks included, and only then through the design.
#[test]
fn undo_takes_back_a_kept_match_before_the_design() {
    let mut h = plate_and_peg();
    crate::dialogs::cancel(&mut h.app);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 60, 0], "body_name": "Extra"})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.align");
    h.frames(2);
    let depth = h.app.session.undo.len();
    let state = |h: &Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        let matches = d.align_matches.as_deref().map(|m| format!("{m:?}"));
        (matches, d.inputs[1].items.clone(), d.inputs[2].items.clone(), crate::dialogs::preview_commands(&h.app, d).ok())
    };
    align_click(&mut h, "Cumulative snap");
    let empty = state(&h);
    for rim in [[104., 20., 6.], [49., 20., 10.]] {
        h.step(&json!({"click": {"world": rim}})).unwrap();
        h.frames(3);
    }
    let picked = state(&h);
    assert!(picked.1.len() == 1 && picked.2.len() == 1 && picked.3.is_some(), "both rims are picked: {picked:?}");
    align_click(&mut h, "action:keep_match");
    let kept = state(&h);
    assert!(kept.1.is_empty() && kept.3 == picked.3, "the match is kept: {kept:?}");

    undo_key(&mut h, "Z");
    assert_eq!(state(&h), picked, "Undo takes back Keep match and the pair is as it was");
    undo_key(&mut h, "Y");
    assert_eq!(state(&h), kept, "Redo keeps it again");

    // Flip match, Undo last match and Clear matches are steps of their own.
    for button in ["flip_kept", "undo_match", "clear_matches"] {
        align_click(&mut h, &format!("action:{button}"));
        let after = state(&h);
        assert_ne!(after, kept, "{button}");
        undo_key(&mut h, "Z");
        assert_eq!(state(&h), kept, "{button} goes back");
        undo_key(&mut h, "Y");
        assert_eq!(state(&h), after, "{button} again");
        undo_key(&mut h, "Z");
    }

    // A click on empty space, a key that types and a choice for the next pair leave the kept match
    // within reach.
    h.step(&json!({"click": {"world": [150., -120., 0.]}})).unwrap();
    h.step(&json!({"text": "q"})).unwrap();
    h.frames(3);
    assert_eq!(state(&h), kept);
    pick_face(&mut h, 1, Vec3::new(100., 20., 0.));
    pick_face(&mut h, 2, Vec3::new(20., 20., 10.));
    h.frames(3);
    let seat = state(&h);
    align_click(&mut h, "Flip");
    assert_ne!(state(&h), seat);
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), seat, "the next pair's Flip goes back");
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), picked, "then Keep match");
    assert_eq!(h.app.session.undo.len(), depth, "the design is left as it was");

    // The picks go back one by one, and the design only after the last of them.
    undo_key(&mut h, "Z");
    assert_eq!(state(&h).1.len() + state(&h).2.len(), 1);
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), empty);
    assert_eq!(h.app.session.undo.len(), depth);
    assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 3);
    undo_key(&mut h, "Z");
    assert_eq!(h.app.session.undo.len(), depth - 1, "nothing left in the dialog: the design's Undo, as before");
    assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 2);
}

/// Undo last match and Clear matches leave nothing kept. A click on empty space or a key that types
/// then forgot the steps, and Ctrl+Z could not bring the match back (review of #37748).
#[test]
fn undo_brings_removed_matches_back_after_a_click_on_empty_space() {
    for button in ["undo_match", "clear_matches"] {
        let mut h = plate_and_peg();
        align_click(&mut h, "Cumulative snap");
        click_edge(&mut h, Vec3::new(104., 20., 0.));
        click_edge(&mut h, Vec3::new(49., 20., 10.));
        align_click(&mut h, "action:keep_match");
        let design = h.app.session.undo.len();
        let matches = |h: &Harness| {
            let draft = h.app.dialog.as_ref().unwrap().align_matches.as_deref().unwrap();
            (draft.is_empty(), format!("{draft:?}"))
        };
        let harmless = |h: &mut Harness| {
            h.step(&json!({"click": {"world": [150., -120., 0.]}})).unwrap();
            h.step(&json!({"text": "q"})).unwrap();
            h.frames(3);
        };
        let kept = matches(&h);
        assert!(!kept.0);
        align_click(&mut h, &format!("action:{button}"));
        harmless(&mut h);
        assert!(matches(&h).0, "{button} leaves nothing kept");
        undo_key(&mut h, "Z");
        assert_eq!(matches(&h), kept, "{button} goes back after the click");
        // Keep match goes back too, and Redo reaches it past the same click.
        undo_key(&mut h, "Z");
        assert!(matches(&h).0);
        harmless(&mut h);
        undo_key(&mut h, "Y");
        assert_eq!(matches(&h), kept, "Redo keeps it again after the click");
        assert_eq!(h.app.session.undo.len(), design, "the design is left as it was");
    }
}

/// Hiding a body or showing it again changes no model, so the matches picked on it stay good. A
/// change to the model does make them stale, and OK is refused (review of #37748).
#[test]
fn kept_matches_outlast_hiding_a_body_but_not_a_change_to_the_model() {
    let mut h = plate_and_peg();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    click_edge(&mut h, Vec3::new(49., 20., 10.));
    align_click(&mut h, "action:keep_match");
    let commands = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let kept = commands(&h).unwrap();
    let revision = h.app.session.revision;
    for visible in [false, true] {
        h.app.run("browser.visibility", json!({"items": ["Plate"], "visible": visible})).unwrap();
        h.frames(3);
        assert_eq!(commands(&h).unwrap(), kept, "Plate visible: {visible}");
    }
    assert!(h.app.session.revision > revision, "the view did change");
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 60, 0], "body_name": "Extra"})).unwrap();
    assert!(commands(&h).unwrap_err().contains("model changed"));
}

#[test]
fn cumulative_snap_flips_a_kept_origin_axis_without_losing_concentricity() {
    let mut h = plate_and_peg();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    align_click(&mut h, "action:keep_match");
    let matrix = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["matrix"].clone();
    assert_eq!(matrix(&h)[10], json!(1.0));
    align_click(&mut h, "action:flip_kept");
    assert_eq!(matrix(&h)[10], json!(-1.0));
    align_click(&mut h, "ok");
    h.settle();
    let [min, max] = bounds_of(&h, "Peg");
    assert!((min.x + max.x).abs() < 1e-6 && (min.y + max.y).abs() < 1e-6);
    assert!((min.z + 6.).abs() < 1e-6 && max.z.abs() < 1e-6);
}

#[test]
fn cumulative_snap_uses_browser_frames_and_flips_only_compatible_matches() {
    use crate::test_support::click;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.cylinder", json!({"radius":8,"height":6,"base":[0,0,-6],"body_name":"Hub"})).unwrap();
    let part = h.app.run("component.create", json!({"name":"Pin","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.cylinder", json!({"radius":4,"height":10,"body_name":"Shaft","operation":"new_body"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("joint.origin", json!({"name":"Index","occurrence":part,"frame":{"origin":[0,0,0],"z":[1,0,0],"x":[0,1,0]}})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":part,"translate":[40,0,20]})).unwrap();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    let row = format!("row:occurrence:{part}");
    let matrix = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["matrix"].clone();
    // The W axis of the component meets the hub axis. The pin can still slide and turn.
    click(&mut h, &row);
    pick_face(&mut h, 2, Vec3::new(0., -8., -3.));
    align_click(&mut h, "Axis:U");
    assert!((matrix(&h)[8].as_f64().unwrap() - 1.).abs() < 1e-7);
    align_click(&mut h, "Axis:W");
    align_click(&mut h, "action:keep_match");
    let axis = matrix(&h);
    assert!((axis[3].as_f64().unwrap() + 40.).abs() < 1e-7);
    // The joint origin's UV plane is longitudinal. It fixes roll but leaves the slide.
    click(&mut h, "row:Index");
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, Sel::Plane { name: "YZ".into(), feature: None });
    align_click(&mut h, "action:keep_match");
    let indexed = matrix(&h);
    align_click(&mut h, "action:flip_kept");
    assert_ne!(matrix(&h)[10], indexed[10]);
    assert_eq!(matrix(&h)[0], indexed[0]);
    align_click(&mut h, "action:flip_kept");
    assert_eq!(matrix(&h), indexed);
    // Seat the pin. The axis now cannot flip without breaking the seat.
    click(&mut h, &row);
    pick_face(&mut h, 2, Vec3::new(6., 0., 0.));
    align_click(&mut h, "Flip");
    align_click(&mut h, "action:keep_match");
    let seated = matrix(&h);
    assert!((seated[11].as_f64().unwrap() + 20.).abs() < 1e-7);
    if crate::scenario::handle_at("dialog:action:flip_kept").is_some() {
        align_click(&mut h, "action:flip_kept");
        assert_eq!(matrix(&h), seated);
    }
    align_click(&mut h, "action:flip_kept_2");
    assert_ne!(matrix(&h)[0], seated[0]);
    assert_eq!(matrix(&h)[11], seated[11]);
    align_click(&mut h, "action:undo_match");
    assert_ne!(matrix(&h)[0], indexed[0]);
    align_click(&mut h, "action:undo_match");
    // Match 1 was flipped and flipped back. Each flip turns the part half way round from where it
    // is, and in floating point the sine of a whole turn is off 0 by 2.4e-16.
    let numbers = |m: serde_json::Value| serde_json::from_value::<Vec<f64>>(m).unwrap();
    let (now, was) = (numbers(matrix(&h)), numbers(axis));
    assert!(now.len() == was.len() && now.iter().zip(&was).all(|(a, b)| (a - b).abs() < 1e-9), "{now:?}, not {was:?}");
}

#[test]
fn cumulative_snap_requires_a_fixed_frame_and_uses_its_placed_origin() {
    use crate::test_support::{click, component_box};
    let (mut h, comp, first) = component_box();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    let copy = h.app.run("occurrence.copy", json!({"component":comp,"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("joint.origin", json!({"name":"Tip","occurrence":first,"frame":{"origin":[3,1,4],"z":[0,0,1],"x":[1,0,0]}})).unwrap();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    click(&mut h, &format!("row:occurrence:{first}"));
    click(&mut h, "row:Tip");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err().contains("fixed target"));
    let body = h.app.session.occurrence_bodies(&[first], true).unwrap()[0].clone();
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 1;
    d.pick(&h.app.session, Sel::Vertex { body, point: Vec3::ZERO });
    d.active = 2;
    click(&mut h, &format!("row:occurrence:{copy}"));
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(command[0].1["path"], json!([first]));
    assert_eq!(command[0].1["matrix"][3], json!(40.));
}

#[test]
fn cumulative_snap_requires_a_stationary_construction_target() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":8,"height":6,"body_name":"Body"})).unwrap();
    let mark = h.app.run("construct.point.vertex", json!({"point":{"point":[9,0,0]},"name":"Mark"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"component":comp,"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    let pair = |h: &mut Harness, x: f64, feature| {
        let st = crate::open_meshing::session_world(&h.app.session);
        let body = st.bodies.iter().find(|b| (b.mesh().bounds().min.x - x).abs() < 1e-7).unwrap().name.clone();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[1].items = vec![Sel::Vertex { body, point: Vec3::new(x, 0., 0.) }];
        d.inputs[2].items = vec![Sel::ConstructionPoint { name: "Mark".into(), feature }];
        apply_commands(&h.app, h.app.dialog.as_ref().unwrap())
    };
    for feature in [Some(mark), None] {
        assert!(pair(&mut h, 0., feature).unwrap_err().contains("fixed target"));
        // The same marker on the first instance stays put when moving the copy.
        let commands = pair(&mut h, 40., feature).unwrap();
        assert_eq!(commands[0].1["path"], json!([copy]));
        assert_eq!(commands[0].1["matrix"][3], json!(-31.0));
    }
}

#[test]
fn cumulative_snap_moves_only_the_picked_occurrences_in_one_undo_step() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":8,"height":6,"body_name":"Body"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy =
        |h: &mut Harness, x| h.app.run("occurrence.copy", json!({"component":comp,"translate":[x,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let (second, third) = (copy(&mut h, 40), copy(&mut h, 80));
    let origins = |h: &Harness| {
        let st = crate::open_meshing::session_world(&h.app.session);
        let mut xs: Vec<_> = st.bodies.iter().map(|b| b.mesh().bounds().min.x).collect();
        xs.sort_by(f64::total_cmp);
        xs
    };
    assert_eq!(origins(&h), [0., 40., 80.]);
    let undo = h.app.session.undo.len();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    pick_face(&mut h, 1, Vec3::new(40., 4., 3.));
    pick_face(&mut h, 2, Vec3::new(10., 4., 3.));
    let first = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].0, "occurrence.move");
    assert_eq!(first[0].1["path"], json!([second]));
    assert_eq!(first[0].1["matrix"][3], json!(-30.0));
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Occurrence { path: vec![second] }, Sel::Occurrence { path: vec![third] }];
    align_click(&mut h, "action:keep_match");
    let d = h.app.dialog.as_ref().unwrap();
    let preview = crate::dialogs::preview_commands(&h.app, d).unwrap();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].1["bodies"].as_array().unwrap().len(), 2);
    assert_eq!(apply_commands(&h.app, d).unwrap().len(), 2);
    align_click(&mut h, "ok");
    h.settle();
    assert_eq!(origins(&h), [0., 10., 50.]);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(origins(&h), [0., 40., 80.]);
}

/// Types `text` into the dialog's field `label` in place of what is there, then leaves it.
fn type_free(h: &mut Harness, label: &str, text: &str) {
    align_click(h, label);
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": text})).unwrap();
    h.frames(2);
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.frames(3);
}

/// The plate and a 10 x 4 x 2 tab with its corner at the origin, as bodies.
fn plate_and_tab() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 4, "height": 2, "body_name": "Tab", "operation": "new_body"})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    h.app.session.selection.clear();
    h.app.start("solid.align");
    h.frames(2);
    h
}

fn pick_body_face(h: &mut Harness, input: usize, body: &str, at: Vec3) {
    let st = crate::open_meshing::session_world(&h.app.session);
    let index = (0..st.body(body).unwrap().body.face_count())
        .find(|i| st.body(body).unwrap().body.point_lies_on_face(*i, at, 1e-6).ok().flatten().is_some())
        .unwrap_or_else(|| panic!("no face of {body} at {at:?}"));
    let d = h.app.dialog.as_mut().unwrap();
    d.active = input;
    d.pick(&h.app.session, Sel::Face { body: body.into(), index, point: at });
}

/// Where the dialog would put a box with these corners now.
fn placed(h: &Harness, [min, max]: [Vec3; 2]) -> [Vec3; 2] {
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let m: Vec<f64> = serde_json::from_value(p["matrix"].clone()).unwrap();
    let at = |p: Vec3| [0, 4, 8].map(|r| m[r] * p.x + m[r + 1] * p.y + m[r + 2] * p.z + m[r + 3]);
    let (a, b) = (at(min), at(max));
    [Vec3::from(std::array::from_fn::<f64, 3, _>(|i| a[i].min(b[i]))), Vec3::from(std::array::from_fn::<f64, 3, _>(|i| a[i].max(b[i])))]
}

fn assert_box([min, max]: [Vec3; 2], a: [f64; 3], b: [f64; 3]) {
    assert!((min - Vec3::from(a)).length() < 1e-6 && (max - Vec3::from(b)).length() < 1e-6, "{min:?} {max:?}, not {a:?} {b:?}");
}

const PEG: [Vec3; 2] = [Vec3::new(96., 16., 0.), Vec3::new(104., 24., 6.)];
const TAB: [Vec3; 2] = [Vec3::new(0., 0., 0.), Vec3::new(10., 4., 2.)];

/// #39481: a kept axis leaves a slide and a turn along it. The part has handles and fields for
/// these two alone, and OK is still one Move and one Undo.
#[test]
fn a_kept_axis_lets_the_part_slide_and_turn_along_it() {
    let mut h = plate_and_peg();
    let steps = h.app.session.undo.len();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104., 20., 6.));
    h.frames(3);
    assert!(crate::dialogs_align::cumulative::triad(&h.app, h.app.dialog.as_ref().unwrap()).is_none(), "nothing is kept yet");
    click_edge(&mut h, Vec3::new(49., 20., 10.));
    align_click(&mut h, "action:keep_match");
    assert_box(placed(&h, PEG), [41., 16., 0.], [49., 24., 6.]);
    let triad = |h: &Harness| crate::dialogs_align::cumulative::triad(&h.app, h.app.dialog.as_ref().unwrap());
    let t = triad(&h).unwrap();
    assert_eq!((t.axes, t.rings), ([false, false, true], [false, false, true]));
    for (field, shown) in [("U", false), ("V", false), ("W", true), ("Turn about U", false), ("Turn about V", false), ("Turn about W", true)] {
        assert_eq!(crate::scenario::handle_at(&format!("dialog:{field}")).is_some(), shown, "{field}");
    }
    type_free(&mut h, "W", "4");
    assert_box(placed(&h, PEG), [41., 16., 4.], [49., 24., 10.]);
    type_free(&mut h, "Turn about W", "90");
    assert_box(placed(&h, PEG), [41., 16., 4.], [49., 24., 10.]);
    // A number that loses the match's accuracy is refused, and OK with it.
    type_free(&mut h, "W", "1e300 * 1e300");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    undo_key(&mut h, "Z");
    // A pick for the next match takes the handles away: they would cover the faces.
    pick_edge(&mut h, 1, Vec3::new(104., 20., 0.));
    h.frames(3);
    assert!(triad(&h).is_none());
    undo_match_picks(&mut h);
    align_click(&mut h, "ok");
    h.settle();
    assert_eq!(h.app.session.undo.len(), steps + 1);
    // The peg's mesh need not have a corner where the cylinder reaches farthest along X and Y, so
    // its box can fall short there by a facet's sag, as much on one side as on the other: its
    // middle is on the axis. The flat ends are exact.
    let [min, max] = bounds_of(&h, "Peg");
    let (cx, cy) = ((min.x + max.x) / 2., (min.y + max.y) / 2.);
    assert!((cx - 45.).abs() < 1e-6 && (cy - 20.).abs() < 1e-6, "{min:?} {max:?}");
    assert!((min.z - 4.).abs() < 1e-6 && (max.z - 10.).abs() < 1e-6, "{min:?} {max:?}");
}

/// An imported part can keep a flat face as a B-spline. Cumulative snap takes it as the plane it is,
/// facing out, as Align without it does (Codex on #39559). Each side of a 10 x 4 x 2 box is written
/// again as the same plane in B-spline form, a bilinear patch through the corners of its domain.
#[test]
fn a_flat_face_kept_as_a_b_spline_is_matched_as_a_plane() {
    use cad_geom::rigid_match::Reference;
    use solidcraft_kernel::api::record::brep::Surface;
    let size = Vec3::new(10., 4., 2.);
    let solid = solidcraft_kernel::box_solid(Vec3::ZERO, size).unwrap();
    let mut record = solid.try_record().unwrap().clone();
    for face in &mut record.faces {
        let (o, u, v) = match &face.surface {
            Surface::Plane { origin, u_axis, v_axis } => (Vec3::from(*origin), Vec3::from(*u_axis), Vec3::from(*v_axis)),
            Surface::PlaneThrough { origin, u_point, v_point } => {
                let o = Vec3::from(*origin);
                (o, Vec3::from(*u_point) - o, Vec3::from(*v_point) - o)
            }
            other => panic!("a side of a box is a plane, not {other:?}"),
        };
        let [[u0, u1], [v0, v1]] = face.domain;
        let at = |a: f64, b: f64| <[f64; 3]>::from(o + u * a + v * b);
        face.surface = Surface::Spline {
            u_knots: vec![u0, u0, u1, u1],
            v_knots: vec![v0, v0, v1, v1],
            points: vec![vec![at(u0, v0), at(u0, v1)], vec![at(u1, v0), at(u1, v1)]],
        };
    }
    let splines = solidcraft_kernel::Body::from_record(record).unwrap();
    let mut out: Vec<[i32; 3]> = Vec::new();
    for face in 0..splines.face_count() {
        let Some(Reference::Plane(point, normal)) = crate::dialogs_align::cumulative::face_reference(&splines, face) else {
            panic!("face {face} is no plane")
        };
        let (point, normal) = (Vec3::from(point), Vec3::from(normal));
        // Along its normal a side of the box from 0 to `size` is at its size there, or at 0.
        let reach = size.dot(normal).max(0.);
        assert!((point.dot(normal) - reach).abs() < 1e-9, "face {face}: {point:?} {normal:?}");
        out.push([normal.x, normal.y, normal.z].map(|n| n.round() as i32));
    }
    out.sort();
    assert_eq!(out, [[-1, 0, 0], [0, -1, 0], [0, 0, -1], [0, 0, 1], [0, 1, 0], [1, 0, 0]]);
}

/// Turned on about U, the angles about all three axes change, and one can come back to where it
/// began while the drag goes on: it is written too, not left as the last frame had it (review of
/// #39559). What was typed stays where it still says the angle.
#[test]
fn a_ring_drag_writes_every_angle_and_keeps_what_was_typed() {
    use crate::gizmo::{Change, Drag, Handle};
    let mut h = plate_and_tab();
    align_click(&mut h, "Cumulative snap");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Tab".into(), point: Vec3::ZERO }];
    d.inputs[2].items = vec![Sel::Vertex { body: "Plate".into(), point: Vec3::new(60., 40., 10.) }];
    align_click(&mut h, "action:keep_match");
    assert_box(placed(&h, TAB), [60., 40., 10.], [70., 44., 12.]);
    // A quarter turn about V takes X down: (x, y, z) from the corner goes to (z, y, -x).
    type_free(&mut h, "Turn about V", "90.0");
    let typed = ([60., 40., 0.], [62., 44., 10.]);
    assert_box(placed(&h, TAB), typed.0, typed.1);
    let ring = |h: &mut Harness, axis: usize, degrees: f64, started: bool, done: bool| {
        let mut d = h.app.dialog.take().unwrap();
        let change = Change::Rotate { axis, angle: degrees.to_radians() };
        crate::dialogs_align::cumulative::drag(&h.app, &mut d, Drag { handle: Handle::Ring(axis), change, started, done }, 1.);
        h.app.dialog = Some(d);
    };
    let state = |h: &Harness| format!("{:?}", h.app.dialog.as_ref().unwrap().align_matches);
    let before = state(&h);
    ring(&mut h, 0, 0., true, true);
    assert_eq!(state(&h), before, "a click on a ring changes nothing");
    // On by 90 deg about U, (x, y, z) goes to (x, -z, y): the angles are 90, 0 and 90 deg.
    ring(&mut h, 0, 0., true, false);
    ring(&mut h, 0, 90., false, false);
    assert_box(placed(&h, TAB), [60., 40., 10.], [62., 50., 14.]);
    // On by 180 deg, it goes to (x, -y, -z): 180, -90 and 0 deg, W where it began.
    ring(&mut h, 0, 180., false, false);
    assert_box(placed(&h, TAB), [60., 36., 10.], [62., 40., 20.]);
    ring(&mut h, 0, 0., false, true);
    assert_eq!(state(&h), before, "dragged back, the fields are as they were typed");
    // A turn about W adds to its own angle: V's text is left alone.
    ring(&mut h, 2, 90., true, true);
    let turned = state(&h);
    let want = before.replacen("\"0 deg\"]", "\"90 deg\"]", 1);
    assert_eq!(turned, want);
}

/// Take the picks for the next match out again.
fn undo_match_picks(h: &mut Harness) {
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items.clear();
    d.inputs[2].items.clear();
    d.active = 1;
    h.frames(3);
}

/// The next match starts where the part is: a slide it does not touch stays.
#[test]
fn a_slide_stays_when_the_next_match_leaves_it_free() {
    let mut h = plate_and_tab();
    align_click(&mut h, "Cumulative snap");
    pick_body_face(&mut h, 1, "Tab", Vec3::new(5., 2., 0.));
    pick_body_face(&mut h, 2, "Plate", Vec3::new(30., 20., 10.));
    align_click(&mut h, "action:keep_match");
    assert_box(placed(&h, TAB), [0., 0., 10.], [10., 4., 12.]);
    type_free(&mut h, "U", "20");
    assert_box(placed(&h, TAB), [20., 0., 10.], [30., 4., 12.]);
    type_free(&mut h, "Turn about W", "90");
    assert_box(placed(&h, TAB), [23., -3., 10.], [27., 7., 12.]);
    undo_key(&mut h, "Z");
    assert_box(placed(&h, TAB), [20., 0., 10.], [30., 4., 12.]);
    // The back faces flush: the same way, so the seating pair is flipped.
    pick_body_face(&mut h, 1, "Tab", Vec3::new(5., 4., 1.));
    pick_body_face(&mut h, 2, "Plate", Vec3::new(30., 40., 5.));
    align_click(&mut h, "Flip");
    assert_box(placed(&h, TAB), [20., 36., 10.], [30., 40., 12.]);
    align_click(&mut h, "action:keep_match");
    let t = crate::dialogs_align::cumulative::triad(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((t.axes, t.rotate), ([true, false, false], false));
    assert!(crate::scenario::handle_at("dialog:U:V").is_none(), "one way to flip is left");
    // Flipped, the tab is on the other side of that face, and its handles are there too.
    align_click(&mut h, "action:flip_kept_2");
    assert_box(placed(&h, TAB), [20., 40., 10.], [30., 44., 12.]);
    let t = crate::dialogs_align::cumulative::triad(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!((t.center - Vec3::new(25., 42., 10.)).length() < 1e-6, "{:?}", t.center);
    undo_key(&mut h, "Z");
    assert_box(placed(&h, TAB), [20., 36., 10.], [30., 40., 12.]);
    align_click(&mut h, "ok");
    h.settle();
    assert_box(bounds_of(&h, "Tab"), [20., 36., 10.], [30., 40., 12.]);
}

/// Flip about U and Flip about V leave a part in different places, each from where it is now.
#[test]
fn a_part_turns_over_about_u_or_v() {
    use crate::test_support::click;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    let part = h.app.run("component.create", json!({"name": "Tab", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 4, "height": 2, "operation": "new_body"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    click(&mut h, &format!("row:occurrence:{part}"));
    pick_face(&mut h, 2, Vec3::new(30., 20., 10.));
    align_click(&mut h, "Flip");
    align_click(&mut h, "action:keep_match");
    let start = ([0., 0., 10.], [10., 4., 12.]);
    assert_box(placed(&h, TAB), start.0, start.1);
    align_click(&mut h, "action:flip_kept");
    assert_box(placed(&h, TAB), [0., -4., 8.], [10., 0., 10.]);
    undo_key(&mut h, "Z");
    assert_box(placed(&h, TAB), start.0, start.1);
    align_click(&mut h, "Flip about:V");
    align_click(&mut h, "action:flip_kept");
    assert_box(placed(&h, TAB), [-10., 0., 8.], [0., 4., 10.]);
    align_click(&mut h, "action:flip_kept");
    assert_box(placed(&h, TAB), start.0, start.1);
    // From where the part is now: slid and turned first.
    type_free(&mut h, "U", "20");
    type_free(&mut h, "Turn about W", "90");
    assert_box(placed(&h, TAB), [16., 0., 10.], [20., 10., 12.]);
    align_click(&mut h, "action:flip_kept");
    assert_box(placed(&h, TAB), [20., 0., 8.], [24., 10., 10.]);
}

/// Flip about is a step of its own: Ctrl+Z took back the step before it as well (review of #39559).
#[test]
fn undo_takes_back_flip_about_and_leaves_the_step_before_it() {
    let mut h = plate_and_tab();
    align_click(&mut h, "Cumulative snap");
    pick_body_face(&mut h, 1, "Tab", Vec3::new(5., 2., 0.));
    pick_body_face(&mut h, 2, "Plate", Vec3::new(30., 20., 10.));
    align_click(&mut h, "action:keep_match");
    type_free(&mut h, "U", "20");
    let state = |h: &Harness| format!("{:?}", h.app.dialog.as_ref().unwrap().align_matches);
    let slid = state(&h);
    align_click(&mut h, "Flip about:V");
    let about_v = state(&h);
    assert_ne!(about_v, slid);
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), slid, "only the axis goes back, the slide stays");
    undo_key(&mut h, "Y");
    assert_eq!(state(&h), about_v);
    // The axis already chosen, clicked again, is no step.
    align_click(&mut h, "Flip about:V");
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), slid);
    undo_key(&mut h, "Z");
    assert_box(placed(&h, TAB), [0., 0., 10.], [10., 4., 12.]);
}

/// Undo goes back through a drag, a typed value, a flip and the match, one by one, and reaches the
/// design only after them. All that is typed into a field in one go is one step.
#[test]
fn undo_takes_back_drags_values_and_flips_between_matches_one_by_one() {
    let mut h = plate_and_tab();
    align_click(&mut h, "Cumulative snap");
    pick_body_face(&mut h, 1, "Tab", Vec3::new(5., 2., 0.));
    pick_body_face(&mut h, 2, "Plate", Vec3::new(30., 20., 10.));
    let design = h.app.session.undo.len();
    align_click(&mut h, "action:keep_match");
    let mut seen = vec![placed(&h, TAB)];
    h.settle();
    let from = h.at(&json!({"handle": "move_x"})).unwrap();
    let to = [from[0] + 60., from[1] + 10.];
    h.step(&json!({"drag": [from, to]})).unwrap();
    h.frames(3);
    let dragged = placed(&h, TAB);
    let by = dragged[0] - seen[0][0];
    assert!(by.x.abs() > 1. && by.y.abs() < 1e-9 && by.z.abs() < 1e-9, "the arrow slides along U alone: {by:?}");
    seen.push(dragged);
    type_free(&mut h, "V", "12.5");
    seen.push(placed(&h, TAB));
    type_free(&mut h, "Turn about W", "30");
    seen.push(placed(&h, TAB));
    align_click(&mut h, "action:flip_kept");
    let last = placed(&h, TAB);
    for want in seen.iter().rev() {
        undo_key(&mut h, "Z");
        let [min, max] = placed(&h, TAB);
        assert_box([min, max], want[0].into(), want[1].into());
    }
    assert_eq!(h.app.session.undo.len(), design);
    for _ in 0..seen.len() {
        undo_key(&mut h, "Y");
    }
    let [min, max] = placed(&h, TAB);
    assert_box([min, max], last[0].into(), last[1].into());
    for _ in 0..seen.len() {
        undo_key(&mut h, "Z");
    }
    undo_key(&mut h, "Z");
    assert_eq!(h.app.session.undo.len(), design, "Keep match goes back in the dialog");
    assert!(h.app.dialog.as_ref().unwrap().align_matches.as_deref().unwrap().is_empty());
}

/// A 60 x 40 x 10 plate with a hole of radius 4 through it at (45, 20), and a peg of the hole's
/// size, 6 tall, standing on XY at (100, 20).
fn plate_and_peg() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 4, "height": 12, "base": [45, 20, -1], "operation": "cut"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 4, "height": 6, "base": [100, 20, 0], "body_name": "Peg"})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h
}

/// Clicks the edge at `at` into input `input`, as the viewport hands it to the dialog.
fn pick_edge(h: &mut Harness, input: usize, at: Vec3) {
    let Some(Sel::Edge { body, index, point }) = edge_sel(&h.app.session, at) else { panic!("no edge at {at:?}") };
    let d = h.app.dialog.as_mut().unwrap();
    d.active = input;
    let sel = d.candidate(&h.app.session, &Hit::Edge { body, index, mid: point, point }).expect("the input takes the edge");
    d.pick(&h.app.session, sel);
}

fn set_flip(h: &mut Harness, on: bool) {
    if let Some(Kind::Align { flip, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *flip = on;
    }
}

/// Applies the dialog's command and gives `body`'s bounds after it.
fn apply_and_bound(h: &mut Harness, body: &str) -> (serde_json::Value, [Vec3; 2]) {
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(cmd, "solid.align");
    h.app.run(&cmd, p.clone()).unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.body(body).unwrap().mesh().bounds();
    (p, [b.min, b.max])
}

fn assert_on_hole_axis([min, max]: [Vec3; 2], z: [f64; 2], why: &str) {
    let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
    assert!((cx - 45.0).abs() < 0.05 && (cy - 20.0).abs() < 0.05, "{why}: not on the hole's axis: {min:?} {max:?}");
    assert!((min.z - z[0]).abs() < 1e-6 && (max.z - z[1]).abs() < 1e-6, "{why}: z {z:?}: {min:?} {max:?}");
}

/// A round edge picked for From and To is its circle (a frame with an axis), not its centre
/// point: the peg lands concentric on the hole's rim, and Flip turns it over into the hole.
#[test]
fn round_edges_align_as_circles_and_flip_turns_the_body_over() {
    for (flip, z) in [(false, [10.0, 16.0]), (true, [4.0, 10.0])] {
        let mut h = plate_and_peg();
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Peg".into() }];
        set_flip(&mut h, flip);
        pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
        pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
        let (p, b) = apply_and_bound(&mut h, "Peg");
        assert!(p["from_frame"]["circle"].is_array() && p["to_frame"]["circle"].is_array(), "{p}");
        assert!(p.get("from").is_none() && p.get("to").is_none(), "{p}");
        assert_on_hole_axis(b, z, &format!("flip {flip}"));
    }
}

/// Clicks the edge at `at` into the input the dialog has active.
fn click_edge(h: &mut Harness, at: Vec3) {
    let active = h.app.dialog.as_ref().unwrap().active;
    pick_edge(h, active, at);
}

/// No Bodies step: the dialog opens on From and goes on to To, and with Bodies left empty what the
/// From pick is on moves. Bodies, when given, overrides it.
#[test]
fn the_body_the_from_pick_is_on_moves_without_picking_bodies() {
    let mut h = plate_and_peg();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "opens on From");
    click_edge(&mut h, Vec3::new(104.0, 20.0, 0.0));
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 2, "goes on to To, not back to Bodies");
    click_edge(&mut h, Vec3::new(49.0, 20.0, 10.0));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["bodies"], json!(["Peg"]), "{}", commands[0].1);
    let (_, b) = apply_and_bound(&mut h, "Peg");
    assert_on_hole_axis(b, [10.0, 16.0], "the peg the From edge is on");
    // An override moves what it names, From still on the peg.
    let mut h = plate_and_peg();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [120, 0, 0], "body_name": "Cap"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Peg".into() }, Sel::Body { name: "Cap".into() }];
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["bodies"], json!(["Peg", "Cap"]), "{}", commands[0].1);
    // A To pick on what moves is no frame (the command takes none there): it stays as picked, and
    // as a joint origin it is refused in the dialog's words.
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items.clear();
    pick_edge(&mut h, 2, Vec3::new(104.0, 20.0, 6.0));
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(p.get("to_frame").is_none() && p["to"]["snap"] == json!("edge_mid"), "{p}");
    h.app.dialog.as_mut().unwrap().extra.insert("to_snap".into(), json!("origin"));
    let refused = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(refused.contains("the To pick is on a body that moves"), "{refused}");
}

/// In Components mode the component the From pick is on moves when none is picked.
#[test]
fn the_component_the_from_pick_is_on_moves_without_picking_components() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Extrusion"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 60, "body_name": "Beam"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.start("solid.align");
    h.frames(2);
    let from = crate::dialogs::face_sel(&h.app.session, Vec3::new(45.0, 5.0, 0.0)).unwrap();
    let to = crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 5.0, 30.0)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = Kind::Align { flip: false, components: true, axes: [true; 3], angle: String::new() };
    d.inputs[0].label = "Components";
    d.inputs[1].items = vec![from];
    d.inputs[2].items = vec![to];
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!((cmd.as_str(), &p["paths"]), ("occurrence.align", &json!([[second]])), "{p}");
}

/// A body's vertex aligns onto another component's origin, where that component stands (#32392).
#[test]
fn a_vertex_aligns_onto_another_components_origin() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "A"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "translate": [30, 20, 10], "move_grounded": true})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Block"})).unwrap();
    let placed = h.app.session.doc.occurrences.iter().map(|o| o.id).next().unwrap();
    let low = crate::open_meshing::session_world(&h.app.session).body("Block").unwrap().mesh().bounds().min;
    h.app.start("solid.align");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Block".into(), point: low }];
    d.inputs[2].items = vec![Sel::ConstructionPoint { name: solidcraft_engine::origins::key(&[placed], "O"), feature: None }];
    let (_, [min, _]) = apply_and_bound(&mut h, "Block");
    assert!((min - Vec3::new(30.0, 20.0, 10.0)).length() < 1e-6, "{min:?}");
}

/// Clicks the face at `at` into input `input`.
fn pick_face(h: &mut Harness, input: usize, at: Vec3) {
    let Some(Sel::Face { body, index, point }) = crate::dialogs::face_sel(&h.app.session, at) else { panic!("no face at {at:?}") };
    let d = h.app.dialog.as_mut().unwrap();
    d.active = input;
    let sel = d.candidate(&h.app.session, &Hit::Face { body, index, point }).expect("the input takes the face");
    d.pick(&h.app.session, sel);
}

/// No snap to choose first: Auto takes what is under the cursor. A flat From face is a face frame
/// and a flat To face its plane (the faces meet, the part keeping where it is across them), a round
/// face its circle, a straight edge its middle and a vertex itself; the Snap rows still choose
/// otherwise.
#[test]
fn auto_takes_the_kind_of_pick_from_what_is_under_the_cursor() {
    for (flip, z) in [(false, [4.0, 10.0]), (true, [-2.0, 4.0])] {
        let mut h = plate_and_peg();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 4, "corner": [0, 50, 0], "body_name": "Pad"})).unwrap();
        set_flip(&mut h, flip);
        pick_face(&mut h, 1, Vec3::new(101.0, 21.0, 0.0));
        pick_face(&mut h, 2, Vec3::new(5.0, 55.0, 4.0));
        let (p, [min, max]) = apply_and_bound(&mut h, "Peg");
        assert!(p["from_frame"]["face"].is_array() && p["to_face"].is_array() && p.get("to_frame").is_none(), "{p}");
        // The peg onto the pad's top plane, where it was across it, (100, 20).
        let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
        assert!((cx - 100.0).abs() < 0.05 && (cy - 20.0).abs() < 0.05, "flip {flip}: {min:?} {max:?}");
        assert!((min.z - z[0]).abs() < 1e-6 && (max.z - z[1]).abs() < 1e-6, "flip {flip}: {min:?} {max:?}");
    }
    let mut h = plate_and_peg();
    pick_face(&mut h, 1, Vec3::new(104.0, 20.0, 3.0));
    pick_edge(&mut h, 2, Vec3::new(30.0, 0.0, 10.0));
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(p["from_frame"]["circle"].is_array(), "a round face is its circle: {p}");
    assert_eq!(p["to"]["snap"], json!("edge_mid"), "a straight edge is its middle: {p}");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[2].items = vec![Sel::Vertex { body: "Plate".into(), point: Vec3::new(0.0, 0.0, 10.0) }];
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["to"], json!([0.0, 0.0, 10.0]), "a vertex is itself: {p}");
    // As Picked keeps a flat face as the picked point and its normal.
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("from_snap".into(), json!("picked"));
    d.extra.insert("to_snap".into(), json!("picked"));
    pick_face(&mut h, 1, Vec3::new(101.0, 21.0, 0.0));
    pick_face(&mut h, 2, Vec3::new(10.0, 10.0, 10.0));
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(p["from_face"].is_array() && p["to_face"].is_array(), "{p}");
}

/// Whether the dialog's Flip is drawn disabled.
fn flip_disabled(h: &Harness) -> bool {
    let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
    let flip = tree.nodes.iter().find(|(_, n)| n.label() == Some("Flip"));
    flip.expect("a Flip option").1.is_disabled()
}

fn flip_why(h: &Harness) -> Option<&'static str> {
    crate::dialogs_align::flip_blocked(&h.app, h.app.dialog.as_ref().unwrap())
}

/// Flip never silently does nothing, and is never off where the command would take it: as the
/// command decides, it is off, saying why, only where neither side faces a way (two points). One
/// side that does (a face, a face or circle centre, a circle, a plane) is enough.
#[test]
fn flip_is_disabled_with_the_reason_only_where_neither_side_faces_a_way() {
    let mut h = plate_and_peg();
    h.frames(2);
    assert!(!flip_disabled(&h), "nothing picked yet: nothing to say");
    let peg_rim = Sel::Vertex { body: "Peg".into(), point: Vec3::new(104.0, 20.0, 0.0) };
    let plate_corner = Sel::Vertex { body: "Plate".into(), point: Vec3::new(0.0, 0.0, 10.0) };
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![peg_rim.clone()];
    d.inputs[2].items = vec![plate_corner.clone()];
    let why = flip_why(&h);
    assert!(why.is_some_and(|id| solidcraft_ui_text::tr_by_id(id).contains("two points")), "two vertices face no way: {why:?}");
    h.frames(2);
    assert!(flip_disabled(&h), "drawn disabled");
    pick_edge(&mut h, 2, Vec3::new(30.0, 0.0, 10.0));
    assert!(flip_why(&h).is_some(), "an edge's middle faces no way either");
    // One side facing a way is enough, whichever side it is.
    for to in [Vec3::new(5.0, 5.0, 10.0), Vec3::new(49.0, 20.0, 10.0)] {
        if to.x > 40.0 {
            pick_edge(&mut h, 2, to);
        } else {
            pick_face(&mut h, 2, to);
        }
        assert_eq!(flip_why(&h), None, "To at {to:?}");
        h.frames(2);
        assert!(!flip_disabled(&h), "To at {to:?}");
    }
    pick_face(&mut h, 1, Vec3::new(101.0, 21.0, 0.0));
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![plate_corner];
    assert_eq!(flip_why(&h), None, "a face From against a vertex To");
    // A face's or a circle's centre faces a way as the command takes it.
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![peg_rim];
    for (snap, at) in [("center", Vec3::new(5.0, 5.0, 10.0)), ("circle", Vec3::new(49.0, 20.0, 10.0))] {
        h.app.dialog.as_mut().unwrap().extra.insert("to_snap".into(), json!(snap));
        if snap == "center" {
            pick_face(&mut h, 2, at);
        } else {
            pick_edge(&mut h, 2, at);
        }
        assert_eq!(flip_why(&h), None, "a {snap} To");
    }
}

/// Whether the dialog's Flip is drawn ticked.
fn flip_shown_on(h: &Harness) -> bool {
    let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
    let flip = tree.nodes.iter().find(|(_, n)| n.label() == Some("Flip")).expect("a Flip option");
    flip.1.toggled() == Some(egui::accesskit::Toggled::True)
}

/// A remembered Flip never blocks two points: there it is shown off and sent off, so the command
/// applies; the remembered value comes back once a side faces a way again.
#[test]
fn a_remembered_flip_is_sent_off_where_neither_side_faces_a_way_and_comes_back() {
    let mut h = plate_and_peg();
    h.app.preferences.remember_dialog_values = true;
    set_flip(&mut h, true);
    let applied = h.app.dialog.take().unwrap();
    crate::dialogs::remember(&mut h.app, &applied);
    h.app.start("solid.align");
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Align { flip: true, .. }), "Flip is remembered");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Peg".into(), point: Vec3::new(104.0, 20.0, 0.0) }];
    d.inputs[2].items = vec![Sel::Vertex { body: "Plate".into(), point: Vec3::new(0.0, 0.0, 10.0) }];
    h.frames(2);
    assert!(flip_disabled(&h) && !flip_shown_on(&h), "two points: Flip shown off and disabled");
    let (p, [min, _]) = apply_and_bound(&mut h, "Peg");
    assert_eq!(p["flip"], json!(false), "{p}");
    assert!((min.x + 8.0).abs() < 0.05 && (min.z - 10.0).abs() < 1e-6, "the rim point moved onto the corner: {min:?}");
    pick_face(&mut h, 2, Vec3::new(5.0, 5.0, 10.0));
    h.frames(2);
    assert!(!flip_disabled(&h) && flip_shown_on(&h), "a face To: the remembered Flip is back");
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["flip"], json!(true), "{p}");
}

/// Components mode says it moves the component, and Auto takes a flat face as picked there (a
/// component takes no frame).
#[test]
fn components_mode_says_component_and_auto_takes_a_flat_face_as_picked() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Extrusion"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 60, "body_name": "Beam"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let bodies = crate::dialogs::Dialog::for_command(&h.app, "solid.align").unwrap();
    assert!(solidcraft_ui_text::tr_by_id(bodies.inputs[0].tip.unwrap()).contains("the body"));
    h.app.session.selection = vec![Sel::Occurrence { path: vec![second] }];
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.align").unwrap();
    let tip = solidcraft_ui_text::tr_by_id(d.inputs[0].tip.unwrap());
    assert!(tip.contains("the component") && !tip.contains("body"), "{tip}");
    d.inputs[1].items = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(45.0, 5.0, 0.0)).unwrap()];
    d.inputs[2].items = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 5.0, 30.0)).unwrap()];
    // The dialog's extra values ride along as parameters; the rest is the command proper.
    let command = |d: &crate::dialogs::Dialog| {
        let mut p = apply_commands(&h.app, d).unwrap().remove(0).1;
        if let Some(m) = p.as_object_mut() {
            m.retain(|k, _| !k.ends_with("_snap"));
        }
        p
    };
    let picked = command(&d);
    d.extra.insert("from_snap".into(), json!("auto"));
    d.extra.insert("to_snap".into(), json!("auto"));
    assert_eq!(command(&d), picked);
}

/// Gabe's test assembly's Base Plate (160 x 100 x 10, a bore r 10 at (80, 50)) and Cover (50 x 50
/// x 5, a hole r 10 at its centre, turned 25 degrees about Z and moved to (180, -90, 80)), each in
/// its own component; the plate's body then turned by `tilt` degrees about X.
fn plate_and_cover(tilt: f64) -> Harness {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Base Plate"})).unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 10, "body_name": "Base Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [80, 50, -1], "radius": 10, "height": 12, "operation": "cut", "targets": ["Base Plate"]})).unwrap();
    if tilt != 0.0 {
        h.app
            .run("solid.move", json!({"bodies": ["Base Plate"], "axis": [1, 0, 0], "angle": format!("{tilt} deg"), "translate": [0, 0, 0]}))
            .unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "Cover"})).unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 50, "width": 50, "height": 5, "body_name": "Cover"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [25, 25, -1], "radius": 10, "height": 7, "operation": "cut", "targets": ["Cover"]})).unwrap();
    h.app.run("solid.move", json!({"bodies": ["Cover"], "axis": [0, 0, 1], "angle": "25 deg", "translate": [180, -90, 80]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.cam.distance = 600.0;
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h
}

/// The circular edges of radius `r` of `body` in the world: centre and unit axis.
fn circles(h: &Harness, body: &str, r: f64) -> Vec<(Vec3, Vec3)> {
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.body(body).unwrap();
    (0..b.body.edge_count())
        .filter_map(|i| solidcraft_engine::kernel::edge_circle(&b.body, i))
        .filter(|c| (c.radius - r).abs() < 1e-6)
        .map(|c| (c.center, c.axis.vec()))
        .collect()
}

/// A point on the rim of the circle `(centre, axis)` of radius `r`.
fn rim((centre, axis): (Vec3, Vec3), r: f64) -> Vec3 {
    centre + axis.any_perp().normalized().unwrap() * r
}

/// The upper of the two circles of radius `r` on `body`.
fn top_circle(h: &Harness, body: &str, r: f64) -> (Vec3, Vec3) {
    circles(h, body, r).into_iter().max_by(|a, b| a.0.z.total_cmp(&b.0.z)).unwrap()
}

/// Gabe's case: From the Cover's hole edge, To the Base Plate's bore edge, on two components, snaps
/// Auto. No frame can be taken on the plate's component, so the bore's edge is its exact circle
/// (centre and axis), never a point on its rim: the hole lands concentric and coaxial with the bore,
/// its picked rim on the bore's, flat or with the plate tilted, flipped or not.
#[test]
fn a_hole_edge_onto_a_bore_edge_on_another_component_lands_concentric_and_coaxial() {
    for (tilt, flip) in [(0.0, false), (0.0, true), (30.0, false), (30.0, true)] {
        let mut h = plate_and_cover(tilt);
        set_flip(&mut h, flip);
        let hole = top_circle(&h, "Cover", 10.0);
        let bore = top_circle(&h, "Base Plate", 10.0);
        pick_edge(&mut h, 1, rim(hole, 10.0));
        pick_edge(&mut h, 2, rim(bore, 10.0));
        let (p, _) = apply_and_bound(&mut h, "Cover");
        assert_eq!(p["bodies"], json!(["Cover"]), "{p}");
        assert_eq!(p["to"]["snap"], json!("circle_center"), "{p}");
        let why = format!("tilt {tilt} flip {flip}: {p}");
        let (centre, axis) = bore;
        let moved = circles(&h, "Cover", 10.0);
        assert_eq!(moved.len(), 2, "{why}");
        for (c, a) in &moved {
            let off = (*c - centre) - axis * (*c - centre).dot(axis);
            assert!(off.len() < 1e-6, "{why}: the hole's centre {c:?} is {} off the bore's axis", off.len());
            assert!((a.dot(axis).abs() - 1.0).abs() < 1e-9, "{why}: the hole's axis {a:?} is not the bore's {axis:?}");
        }
        assert!(moved.iter().any(|(c, _)| c.dist(centre) < 1e-6), "{why}: no rim of the hole on the bore's rim: {moved:?}");
    }
}

/// Geometry selected before Align opens is its From and then its To, never a body to move: the
/// dialog opens on what is still to pick, and the From and To picks are drawn in their own colours.
#[test]
fn preselected_geometry_is_from_then_to_in_their_colours() {
    let mut h = plate_and_peg();
    h.app.dialog = None;
    let from = edge_sel(&h.app.session, Vec3::new(104.0, 20.0, 0.0)).unwrap();
    h.app.session.selection = vec![from.clone()];
    h.app.start("solid.align");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs[0].items.is_empty(), "no body to move: {:?}", d.inputs[0].items);
    assert_eq!((d.inputs[1].items.clone(), d.active), (vec![from.clone()], 2), "From taken, To next");
    click_edge(&mut h, Vec3::new(49.0, 20.0, 10.0));
    let t = solidcraft_theme::Tokens::get();
    let picks = crate::dialogs_align::coloured_picks(&h.app);
    assert_eq!(picks.len(), 2);
    assert_eq!((&picks[0].0, picks[0].1), (&from, t.bend_down));
    assert_eq!(picks[1].1, t.bend_up);
    assert_ne!(t.bend_down, t.bend_up);
    let (_, b) = apply_and_bound(&mut h, "Peg");
    assert_on_hole_axis(b, [10.0, 16.0], "the preselected From edge's peg");
}

/// Unticked axes limit a move between two points: a round To taken as its circle's centre faces a
/// way, so the dialog says so in its own words, as for a face or a frame.
#[test]
fn axes_with_a_round_target_on_another_component_say_what_axes_are_for() {
    let mut h = plate_and_cover(0.0);
    let bore = top_circle(&h, "Base Plate", 10.0);
    let corner = circles(&h, "Cover", 10.0)[0].0;
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Cover".into(), point: corner }];
    if let Kind::Align { axes, .. } = &mut d.kind {
        *axes = [true, true, false];
    }
    pick_edge(&mut h, 2, rim(bore, 10.0));
    let error = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(error.contains("X, Y and Z limit a move between points"), "{error}");
}

/// More geometry preselected than From and To take is left out, never made a body to move.
#[test]
fn a_third_preselected_pick_moves_nothing_else() {
    let mut h = plate_and_peg();
    h.app.dialog = None;
    let picks: Vec<Sel> = [Vec3::new(104.0, 20.0, 0.0), Vec3::new(49.0, 20.0, 10.0), Vec3::new(30.0, 0.0, 10.0)]
        .iter()
        .filter_map(|&p| edge_sel(&h.app.session, p))
        .collect();
    h.app.session.selection = picks.clone();
    h.app.start("solid.align");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs[0].items.is_empty(), "{:?}", d.inputs[0].items);
    assert_eq!((&d.inputs[1].items[..], &d.inputs[2].items[..]), (&picks[..1], &picks[1..2]));
}

/// Gabe's round-2 case: From the Cover's side face, To the Base Plate's long front face (y = 0),
/// picked well off its centre, on two components. Face to face turns the cover so the faces meet
/// and moves it only along the plate face's normal: the cover's side keeps where it was across the
/// face (its x and height), never slid to the pick or to the face's centre.
#[test]
fn face_to_face_turns_and_moves_only_along_the_target_normal() {
    let (s, c) = (25f64.to_radians().det_sin(), 25f64.to_radians().det_cos());
    let side = Vec3::new(180.0 - 25.0 * s, -90.0 + 25.0 * c, 82.5);
    for flip in [false, true] {
        let mut h = plate_and_cover(0.0);
        set_flip(&mut h, flip);
        pick_face(&mut h, 1, side);
        pick_face(&mut h, 2, Vec3::new(40.0, 0.0, 5.0));
        let (p, [min, max]) = apply_and_bound(&mut h, "Cover");
        let why = format!("flip {flip}: {min:?} {max:?} {p}");
        assert!(((min.x + max.x) / 2.0 - side.x).abs() < 1e-6, "{why}");
        assert!((min.z - 80.0).abs() < 1e-6 && (max.z - 85.0).abs() < 1e-6, "{why}");
        let y = if flip { [0.0, 50.0] } else { [-50.0, 0.0] };
        assert!((min.y - y[0]).abs() < 1e-6 && (max.y - y[1]).abs() < 1e-6, "{why}");
    }
}

/// `body`'s bounds in the model.
fn bounds_of(h: &Harness, body: &str) -> [Vec3; 2] {
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.body(body).unwrap().mesh().bounds();
    [b.min, b.max]
}

/// Once both picks are set the preview shows the real part where it lands: the part stands in for
/// itself (no ghost of where it was) and its picks are no longer lit. Cancel leaves the design
/// exactly as it was; OK makes one step that one undo takes back.
#[test]
fn the_part_moves_live_cancel_restores_it_and_ok_is_one_undo() {
    let mut h = plate_and_peg();
    let (was, revision, undo) = (bounds_of(&h, "Peg"), h.app.session.revision, h.app.session.undo.len());
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    let built =
        crate::preview::compute(&h.app.session, &apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), crate::preview::colors(&h.app))
            .unwrap();
    assert_eq!(built.replaced, vec!["Peg".to_string()], "the preview stands in for the peg");
    assert!(built.scene.ghost.is_empty() && built.scene.glass.is_empty() && !built.scene.tris.is_empty(), "no ghost, no copy");
    crate::dialogs::cancel(&mut h.app);
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!((bounds_of(&h, "Peg"), h.app.session.revision, h.app.session.undo.len()), (was, revision, undo), "Cancel changes nothing");
    h.app.start("solid.align");
    h.frames(2);
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_on_hole_axis(bounds_of(&h, "Peg"), [10.0, 16.0], "OK");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(bounds_of(&h, "Peg"), was, "one undo puts the peg back");
}

/// A round face onto a flat face: the round face's circle turns its axis against the face's normal
/// and its centre comes onto the face's plane along the normal, keeping where it is across it.
#[test]
fn a_round_face_onto_a_flat_face_keeps_its_place_across_it() {
    let mut h = plate_and_peg();
    pick_face(&mut h, 1, Vec3::new(104.0, 20.0, 1.0));
    pick_face(&mut h, 2, Vec3::new(10.0, 10.0, 10.0));
    let (p, [min, max]) = apply_and_bound(&mut h, "Peg");
    assert!(p["from_frame"]["circle"].is_array() && p["to_face"].is_array(), "{p}");
    let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
    assert!((cx - 100.0).abs() < 1e-6 && (cy - 20.0).abs() < 1e-6, "{min:?} {max:?}");
    assert!((min.z - 10.0).abs() < 1e-6 && (max.z - 16.0).abs() < 1e-6, "{min:?} {max:?}");
}

/// A vertex onto a flat face of another body: the part moves straight along the face's normal until
/// the vertex is on it, without turning.
#[test]
fn a_vertex_onto_a_flat_face_moves_along_its_normal() {
    let mut h = plate_and_peg();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, -40, 20], "body_name": "Cube"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Cube".into(), point: Vec3::new(110.0, -30.0, 20.0) }];
    pick_face(&mut h, 2, Vec3::new(10.0, 10.0, 10.0));
    let (p, [min, max]) = apply_and_bound(&mut h, "Cube");
    assert!(p["to_face"].is_array(), "{p}");
    assert_eq!([min, max], [Vec3::new(100.0, -40.0, 10.0), Vec3::new(110.0, -30.0, 20.0)], "{p}");
}

/// Align's eased move ends exactly where the feature puts the part: at 1 the eased move is the
/// feature's own, at 0 the start, and the preview, once eased, shows the part at the feature's
/// computed placement (no layer left moving it), the shown move equal to it bit for bit.
#[test]
fn the_eased_move_ends_exactly_at_the_computed_placement() {
    use solidcraft_engine::doc::{IDENTITY, rigid};
    let to = rigid(Vec3::new(30.0, -5.0, 12.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.6, 0.8), 1.3);
    let centre = Vec3::new(5.0, 5.0, 5.0);
    assert_eq!(crate::dialogs_align::eased_pose(&IDENTITY, &to, centre, 1.0), to);
    assert!(crate::dialogs_align::near_pose(&crate::dialogs_align::eased_pose(&IDENTITY, &to, centre, 0.0), &IDENTITY));
    let half = crate::dialogs_align::eased_pose(&IDENTITY, &to, centre, 0.5);
    assert!(!crate::dialogs_align::near_pose(&half, &IDENTITY) && !crate::dialogs_align::near_pose(&half, &to), "part of the way");
    let mut h = plate_and_peg();
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let p = h.app.session.preview(&commands).unwrap();
    let want = crate::dialogs_align::world_motion(&h.app.session, &p, &commands).expect("an Align's motion");
    let mut eased = false;
    for _ in 0..200 {
        h.frames(1);
        let (easing, pose) = h.app.preview.align_ease();
        eased |= easing;
        if !easing && pose.is_some() && !h.app.preview.busy {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (easing, pose) = h.app.preview.align_ease();
    assert!(eased && !easing, "the move eased, then ended");
    assert_eq!(pose, Some(want), "shown exactly at the computed placement");
    assert!(h.app.preview.layer_shown().is_none() && h.app.preview.replaced == vec!["Peg".to_string()]);
    // The ground shadow lies under the peg there, not where it stood (#40987).
    let casts = h.app.preview.shadow_casts().expect("the preview says where its bodies are");
    assert!(casts.len() == 1 && casts[0].center().dist(Vec3::new(45.0, 20.0, 13.0)) < 1e-6, "{casts:?}");
    let moved = solidcraft_engine::doc::apply_point(&want, Vec3::new(100.0, 20.0, 0.0));
    assert!(moved.dist(Vec3::new(45.0, 20.0, 10.0)) < 1e-9, "the peg's base onto the hole's rim: {moved:?}");
}

/// A click on a face's centre, where its snap point wakes, picks the face for Align's From and
/// To: the thin side face of Gabe's cover, clicked at its centre, turns to meet the plate's front
/// face clicked at its centre, rather than sliding along it as a point would.
#[test]
fn a_face_clicked_at_its_snapped_centre_is_the_face() {
    let (s, c) = (25f64.to_radians().det_sin(), 25f64.to_radians().det_cos());
    let side = Vec3::new(180.0 - 25.0 * s, -90.0 + 25.0 * c, 82.5);
    let mut h = plate_and_cover(0.0);
    let click = |h: &mut Harness, at: Vec3, yaw: f64| {
        h.call("ui.camera", json!({"yaw": yaw, "pitch": 0.1, "target": [at.x, at.y, at.z], "distance": 150}));
        h.frames(2);
        h.step(&json!({ "move": { "world": [at.x, at.y, at.z] } })).unwrap();
        h.frames(2);
        let woken = h.app.viewport.woken.points.iter().any(|p| p.kind == solidcraft_engine::snap::SnapKind::FaceCentre && p.at.dist(at) < 1e-6);
        assert!(woken, "the face's centre is awake: {:?}", h.app.viewport.woken);
        h.step(&json!({ "click": { "world": [at.x, at.y, at.z] } })).unwrap();
        h.frames(2);
    };
    click(&mut h, side, 1.13);
    click(&mut h, Vec3::new(80.0, 0.0, 5.0), 0.0);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Face { body, .. }] if body == "Cover"), "{:?}", d.inputs[1].items);
    assert!(matches!(d.inputs[2].items.as_slice(), [Sel::Face { body, .. }] if body == "Base Plate"), "{:?}", d.inputs[2].items);
    let (p, [min, max]) = apply_and_bound(&mut h, "Cover");
    let why = format!("{min:?} {max:?} {p}");
    assert!((min.z - 80.0).abs() < 1e-6 && (max.z - 85.0).abs() < 1e-6, "{why}");
    assert!((min.y + 50.0).abs() < 1e-6 && max.y.abs() < 1e-6, "turned square to the front face: {why}");
}

/// An edge's middle snapped while the pointer is on one of the edge's faces picks that face; a
/// hole's centre stays the point it is.
#[test]
fn an_edge_middle_over_its_face_is_the_face_and_a_hole_centre_stays_a_point() {
    let mut h = plate_and_cover(0.0);
    let look = |h: &mut Harness, at: Vec3, yaw: f64, pitch: f64| {
        h.call("ui.camera", json!({"yaw": yaw, "pitch": pitch, "target": [at.x, at.y, at.z], "distance": 150}));
        h.frames(2);
    };
    let woken = |h: &Harness, kind, at: Vec3| h.app.viewport.woken.points.iter().any(|p| p.kind == kind && p.at.dist(at) < 1e-6);
    // The plate's front top edge, middle (80, 0, 10); the click just below it, on the front face.
    look(&mut h, Vec3::new(80.0, 0.0, 10.0), 0.0, 0.1);
    h.step(&json!({ "move": { "world": [80, 0, 10] } })).unwrap();
    h.frames(2);
    assert!(woken(&h, solidcraft_engine::snap::SnapKind::Middle, Vec3::new(80.0, 0.0, 10.0)), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [80, 0, 9.8] } })).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(
        matches!(d.inputs[1].items.as_slice(), [Sel::Face { body, point, .. }] if body == "Base Plate" && point.y.abs() < 1e-6),
        "{:?}",
        d.inputs[1].items
    );
    // The bore's centre on the plate's top, (80, 50, 10), woken by its rim.
    look(&mut h, Vec3::new(80.0, 50.0, 10.0), 0.0, 1.2);
    h.step(&json!({ "move": { "world": [88, 50, 10] } })).unwrap();
    h.step(&json!({ "move": { "world": [80, 59.9, 10] } })).unwrap();
    h.frames(2);
    assert!(woken(&h, solidcraft_engine::snap::SnapKind::Centre, Vec3::new(80.0, 50.0, 10.0)), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [80, 50, 10] } })).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(
        matches!(d.inputs[2].items.as_slice(), [Sel::Vertex { point, .. }] if point.dist(Vec3::new(80.0, 50.0, 10.0)) < 1e-6),
        "{:?}",
        d.inputs[2].items
    );
}

/// Round to round (Gabe, round 3): with both picks ends (a rim, or a flat end face for its rim)
/// the picked ends meet; with a side face on either, coaxial only, and the part keeps its place
/// along the axis. Each case both ways round (the peg onto the hole, then the plate onto the
/// peg), with Flip off and on.
#[test]
fn round_to_round_meets_at_the_ends_only_when_both_picks_are_ends() {
    // The peg's top rim is at z 6; the through hole's top rim at (45, 20, 10); a blind hole's floor
    // at (15, 20, 4).
    let peg_side = Vec3::new(104.0, 20.0, 4.0);
    let peg_rim = Vec3::new(104.0, 20.0, 6.0);
    let peg_end = Vec3::new(101.0, 21.0, 6.0);
    let hole_side = Vec3::new(49.0, 20.0, 7.0);
    let hole_rim = Vec3::new(49.0, 20.0, 10.0);
    let floor = Vec3::new(16.0, 21.0, 4.0);
    // (from, to, whether each is an edge, moved body, (x, y) the moved circle lands on, the
    // moved circle's start, and the z it must end at).
    #[allow(clippy::type_complexity)]
    let cases: [(&str, Vec3, bool, Vec3, bool, &str, Vec3, f64); 10] = [
        ("pin side -> hole side", peg_side, false, hole_side, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin side -> hole rim", peg_side, false, hole_rim, true, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin rim -> hole side", peg_rim, true, hole_side, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin end -> hole side", peg_end, false, hole_side, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin rim -> hole rim", peg_rim, true, hole_rim, true, "Peg", Vec3::new(100.0, 20.0, 6.0), 10.0),
        ("pin end -> hole end", peg_end, false, floor, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 4.0),
        ("hole side -> pin side", hole_side, false, peg_side, false, "Plate", Vec3::new(45.0, 20.0, 10.0), 10.0),
        ("hole rim -> pin side", hole_rim, true, peg_side, false, "Plate", Vec3::new(45.0, 20.0, 10.0), 10.0),
        ("hole rim -> pin rim", hole_rim, true, peg_rim, true, "Plate", Vec3::new(45.0, 20.0, 10.0), 6.0),
        ("hole end -> pin end", floor, false, peg_end, false, "Plate", Vec3::new(15.0, 20.0, 4.0), 6.0),
    ];
    for (name, from, from_edge, to, to_edge, moved, start, z) in cases {
        for flip in [false, true] {
            let mut h = plate_and_peg();
            h.app.run("solid.cylinder", json!({"radius": 4, "height": 7, "base": [15, 20, 4], "operation": "cut", "targets": ["Plate"]})).unwrap();
            h.settle();
            set_flip(&mut h, flip);
            for (input, at, edge) in [(1, from, from_edge), (2, to, to_edge)] {
                if edge { pick_edge(&mut h, input, at) } else { pick_face(&mut h, input, at) }
            }
            let before = circles(&h, moved, 4.0);
            let i = before.iter().position(|c| c.0.dist(start) < 1e-6).unwrap_or_else(|| panic!("{name}: no circle at {start:?}: {before:?}"));
            let [lo, hi] = bounds_of(&h, moved);
            let (p, [min, max]) = apply_and_bound(&mut h, moved);
            let (x, y) = if moved == "Peg" { (if to == floor { 15.0 } else { 45.0 }, 20.0) } else { (100.0, 20.0) };
            let (centre, axis) = circles(&h, moved, 4.0)[i];
            let why = format!("{name}, flip {flip}: {centre:?} {axis:?} {p}");
            assert!((centre.x - x).abs() < 1e-6 && (centre.y - y).abs() < 1e-6, "on the target's axis: {why}");
            assert!(axis.x.abs() < 1e-9 && axis.y.abs() < 1e-9, "coaxial: {why}");
            assert!((centre.z - z).abs() < 1e-6, "along the axis: {why}");
            // Coaxial only, the part turns the least way (here not at all) and keeps its height;
            // Flip turns it over about the kept rim.
            if name.contains("side") {
                assert_eq!(p["coaxial"], json!(true), "{why}");
                let (lo_z, hi_z) = if flip { (2.0 * z - hi.z, 2.0 * z - lo.z) } else { (lo.z, hi.z) };
                assert!((min.z - lo_z).abs() < 1e-6 && (max.z - hi_z).abs() < 1e-6, "{min:?} {max:?}: {why}");
            } else {
                assert!(p.get("coaxial").is_none(), "{why}");
            }
        }
    }
}

/// Whether a control with this label is drawn in the open dialog.
fn labelled(h: &Harness, label: &str) -> bool {
    h.output.accesskit_update.as_ref().expect("an accessibility tree").nodes.iter().any(|(_, n)| n.label() == Some(label))
}

/// Options and Advanced start folded, and a section the user opened is open the next time Align
/// is: its state is kept by the section, not by the dialog that showed it.
#[test]
fn the_options_and_advanced_sections_start_folded_and_stay_as_left() {
    let mut h = plate_and_peg();
    assert!(!labelled(&h, "X") && !labelled(&h, "From Snap"), "fresh: Options and Advanced are folded");
    h.step(&json!({"click": {"handle": "dialog:section:Options"}})).unwrap();
    h.frames(2);
    assert!(labelled(&h, "X") && !labelled(&h, "From Snap"), "Options opened, Advanced still folded");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);
    h.app.start("solid.align");
    h.frames(2);
    assert!(labelled(&h, "X") && !labelled(&h, "From Snap"), "reopened: Options still open");
    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:section:Options"}})).unwrap();
    h.frames(2);
    crate::dialogs::cancel(&mut h.app);
    h.app.start("solid.align");
    h.frames(2);
    assert!(!labelled(&h, "X") && labelled(&h, "From Snap"), "reopened: Advanced open, Options folded again");
    assert!(!labelled(&plate_and_peg(), "X"), "fresh preferences: both folded");
}

#[test]
fn align_frame_match_seats_a_keyed_tab_using_each_parts_long_edge() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"})).unwrap();
    h.app.run("solid.box", json!({"length":6,"width":12,"height":2,"corner":[17,-4,0],"body_name":"Pad"})).unwrap();
    h.app.cam.distance = 45.;
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Tab".into() }];
    pick_face(&mut h, 1, Vec3::new(4., 1., 2.));
    pick_face(&mut h, 2, Vec3::new(19., 3., 2.));
    let toggle = |h: &mut Harness| {
        h.step(&json!({"click":{"handle":"dialog:align:match"}})).unwrap();
        h.frames(2);
    };
    toggle(&mut h);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs.len(), 5);
    toggle(&mut h);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs.len(), 3);
    let ordinary = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    assert!(ordinary.get("match_axes").is_none());
    toggle(&mut h);
    pick_edge(&mut h, 3, Vec3::new(4., 0., 2.));
    pick_edge(&mut h, 4, Vec3::new(23., 3., 2.));
    h.frames(2);
    let (p, [lo, hi]) = apply_and_bound(&mut h, "Tab");
    assert_eq!(p["match_axes"], json!([true, true, true, true, true, true]));
    for key in ["from_frame", "to_frame"] {
        assert_eq!(p[key]["x"]["reference"]["type"], "edge", "{p}");
    }
    assert!(lo.dist(Vec3::new(18., -3., 2.)) < 1e-6 && hi.dist(Vec3::new(22., 7., 4.)) < 1e-6, "{lo:?} {hi:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    let before = crate::open_meshing::session_world(&h.app.session).body("Tab").unwrap().mesh().bounds();
    assert!(before.min.dist(Vec3::ZERO) < 1e-6);
}

#[test]
fn align_frame_match_uses_a_named_frame_and_holds_the_preview_on_conflict() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"})).unwrap();
    h.app.run("joint.origin", json!({"name":"Seat","occurrence":0,"frame":{"origin":[30,10,5],"x":[0,1,0],"z":[0,0,1]}})).unwrap();
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:align:match"}})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Tab".into() }];
    d.active = 1;
    assert!(super::frames::picking(d));
    d.pick(&h.app.session, Sel::Vertex { body: String::new(), point: Vec3::ZERO });
    d.pick(&h.app.session, Sel::JointOrigin { name: "Seat".into() });
    set_flip(&mut h, true);
    h.settle();
    let initial = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(initial[0].1["to_frame"], "Seat");
    // Settling doesn't wait for the preview's worker, which a busy machine starts late (#39931).
    let began = std::time::Instant::now();
    while (h.app.preview.busy || !h.app.preview.active) && h.app.preview.error.is_none() && began.elapsed().as_secs() < 120 {
        h.frames(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.preview.active, "{:?}", h.app.preview.error);
    h.app.dialog.as_mut().unwrap().extra.insert("match_axes".into(), json!([false, false, false, false, false, false]));
    h.frames(3);
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    assert!(h.app.preview.active);
    h.app.dialog.as_mut().unwrap().extra.insert("match_axes".into(), json!([true, true, true, true, true, true]));
    h.settle();
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), initial);
}

#[test]
fn align_frame_match_rejects_the_browser_target_when_the_source_face_moves_it() {
    let mut h = Harness::new();
    let c = h.app.run("component.create", json!({"name":"Beam"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":60,"body_name":"Beam"})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    let first = h.app.session.doc.occurrences[0].id;
    let second = h.app.run("occurrence.copy", json!({"component":c["component"],"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.start("solid.align");
    h.frames(2);
    let from = crate::dialogs::face_sel(&h.app.session, Vec3::new(45., 5., 0.)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = Kind::Align { flip: false, components: true, axes: [true; 3], angle: String::new() };
    d.extra.insert("match_axes".into(), json!([true, true, true, true, true, true]));
    d.inputs[1].items = vec![from];
    let origin = |id| Sel::ConstructionPoint { name: solidcraft_engine::origins::key(&[id], "O"), feature: None };
    for target in [Sel::Occurrence { path: vec![second] }, origin(second)] {
        h.app.dialog.as_mut().unwrap().inputs[2].items = vec![target];
        assert!(crate::dialogs::align_components(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    }
    for target in [Sel::Occurrence { path: vec![first] }, origin(first)] {
        h.app.dialog.as_mut().unwrap().inputs[2].items = vec![target];
        assert_eq!(crate::dialogs::align_components(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), vec![vec![second]]);
    }
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![origin(second)];
    assert_eq!(crate::dialogs::align_components(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), vec![vec![second]]);
}
