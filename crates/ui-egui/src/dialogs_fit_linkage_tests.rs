//! Fit Linkage to Points (#44942) on the issue's linkage: ground and coupler 60, upright arms of
//! 17 that are to be 20 for the coupler's middle to pass (30, 20), (20, 10 √3) and (30 − 10 √3, 10).

use serde_json::json;
use solidcraft_engine::geom::prelude::*;

use super::*;
use crate::context_menu::{self, Target};
use crate::scenario::Harness;

fn arms(h: &mut Harness) {
    h.app.home.open = false;
    for (name, x, y) in [("Ground", 0.0, 0.0), ("Crank", 0.0, 17.0), ("Coupler", 30.0, 17.0), ("Rocker", 60.0, 17.0)] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": name, "grounded": name == "Ground"})).unwrap();
        h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [x - 1.0, y - 1.0, -5.0]})).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    for (name, a, b, x, y) in [
        ("Crank", "Ground", "Crank", 0.0, 0.0),
        ("Crank pin", "Crank", "Coupler", 0.0, 17.0),
        ("Rocker pin", "Coupler", "Rocker", 60.0, 17.0),
        ("Rocker", "Ground", "Rocker", 60.0, 0.0),
    ] {
        let at = |o: &str| json!({"occurrence": o, "point": [x, y, 0], "z": [0, 0, 1]});
        h.app.run("joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": name})).unwrap();
    }
    h.frames(3);
}

fn form(h: &mut Harness) -> &mut FitForm {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Assembly(Asm::FitLinkage(f))) => f,
        other => panic!("not Fit Linkage to Points: {other:?}"),
    }
}

/// The top face of the coupler's box, whose middle is the coupler's.
fn marker(h: &Harness) -> Sel {
    crate::dialogs::face_sel(&h.app.session, Vec3::new(30.0, 17.0, -3.0)).expect("the top of the coupler's box")
}

/// Opened from the joint's menu, with the marker picked, the arms held equal from `lo` to `hi` and
/// the issue's targets typed.
fn opened(h: &mut Harness, lo: &str, hi: &str) {
    let id = h.app.session.doc.assembly.joints[0].id;
    let items = context_menu::items(&h.app, &Target::Joint { id });
    let item = items.iter().find(|i| i.id == "ui.fitLinkage").expect("in the joint's menu").clone();
    context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    h.frames(2);
    let face = marker(h);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![face];
    h.frames(2);
    let f = form(h);
    assert_eq!(f.vary.len(), 8, "four lengths and two pivots of two coordinates: {:?}", f.vary);
    f.equal = true;
    for v in &mut f.vary {
        if v.what == What::Dimension(LinkageDimension::Crank) {
            (v.on, v.min, v.max) = (true, lo.into(), hi.into());
        }
    }
    let row = |x: &str, y: &str, a: &str| TargetRow { at: [x.into(), y.into(), String::new()], angle: a.into() };
    f.targets = vec![row("30 mm", "20 mm", "0 deg"), row("20 mm", "17.320508 mm", "30 deg"), row("12.679492 mm", "10 mm", "60 deg")];
    h.frames(2);
}

/// The search run from its button, to its end.
fn searched(h: &mut Harness) {
    h.step(&json!({"scroll_to": tr!("fit_linkage.search")})).ok();
    h.step(&json!({"widget": tr!("fit_linkage.search")})).unwrap();
    for _ in 0..3_000 {
        h.frames(1);
        if form(h).job.is_none() && form(h).found.is_some() {
            h.frames(2);
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the search did not end");
}

fn chosen(h: &mut Harness) -> LinkageCandidate {
    let s = &h.app.session;
    let Some(Kind::Assembly(Asm::FitLinkage(f))) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no window") };
    f.candidate(s).cloned().expect("a result")
}

/// Enter, which asks for OK without looking whether it is held back.
fn enter_sets_nothing(h: &mut Harness) {
    let (design, steps) = (h.app.session.doc.clone(), h.app.session.undo.len());
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_some() && h.app.session.doc == design && h.app.session.undo.len() == steps, "{:?}", h.app.status);
}

#[test]
fn fit_linkage_sets_the_arms_in_one_step() {
    let mut h = Harness::new();
    arms(&mut h);
    opened(&mut h, "15 mm", "25 mm");
    let (design, steps) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    searched(&mut h);
    assert_eq!(h.app.session.doc.to_json(), design, "a search changes nothing");
    let c = chosen(&mut h);
    assert!(c.verdict == LinkageVerdict::Fits && (c.set[0].value - 20.0).abs() < 2e-3, "{c:?}");
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert_eq!(h.app.session.undo.len(), steps + 1);
    let now = h.app.run("motion.fit_linkage", json!({"joint": "Crank", "occurrence": "Coupler", "point": [0, 0, 0]})).unwrap();
    assert!((now["linkage"]["lengths"]["rocker"].as_f64().unwrap() - 20.0).abs() < 2e-3, "{now}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), design);
}

/// 18 is the nearest to 20 from 15 to 18, 2 mm off each target: named so, not as a fit.
#[test]
fn fit_linkage_does_not_call_a_miss_a_fit() {
    let mut h = Harness::new();
    arms(&mut h);
    opened(&mut h, "15 mm", "18 mm");
    searched(&mut h);
    let c = chosen(&mut h);
    assert!(c.verdict == LinkageVerdict::Misses && c.worst_error > 2.0 - 1e-6, "{c:?}");
    // Another range: the result is no longer for what is asked, and OK waits.
    let f = form(&mut h);
    f.vary.iter_mut().filter(|v| v.on).for_each(|v| v.max = "25 mm".into());
    h.frames(2);
    assert!(form(&mut h).found.is_none());
    let Some(Kind::Assembly(Asm::FitLinkage(f))) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no window") };
    assert!(!f.ready(&h.app));
}

/// A limit on the way holds OK back and is shown at the pose where it begins.
#[test]
fn fit_linkage_shows_the_pose_where_the_motion_breaks() {
    let mut h = Harness::new();
    arms(&mut h);
    h.app.run("joint.limits", json!({"joint": "Rocker", "min": -5, "max": 45})).unwrap();
    opened(&mut h, "15 mm", "25 mm");
    searched(&mut h);
    let c = chosen(&mut h);
    assert!(c.verdict == LinkageVerdict::Breaks && (form(&mut h).pose - 45.0).abs() < 1e-3, "{c:?}");
    let Some(Kind::Assembly(Asm::FitLinkage(f))) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no window") };
    assert!(!f.ready(&h.app));
    enter_sets_nothing(&mut h);
    let Some(Kind::Assembly(Asm::FitLinkage(f))) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no window") };
    let (_, a) = f.found.as_ref().and_then(|x| x.answer.as_ref().ok()).map(AsRef::as_ref).unwrap();
    let pose = a.pose(Some(0), 45.0).unwrap();
    let half = 200f64.sqrt();
    assert!(pose.marker.dist(Vec3::new(30.0 - half, half, -3.0)) < 2e-3, "{pose:?}");
}

#[test]
fn fit_linkage_takes_over_from_motion_trace_and_takes_picked_points() {
    let mut h = Harness::new();
    arms(&mut h);
    h.app.start("motion.trace");
    h.frames(2);
    let face = marker(&h);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![face.clone()];
    h.frames(2);
    let Some(Kind::Assembly(Asm::Trace(f))) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Motion Trace") };
    f.to_fit = true;
    h.frames(3);
    let id = h.app.session.doc.assembly.joints[0].id;
    assert_eq!(form(&mut h).joint, id);
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[0].items, vec![face.clone()]);
    d.inputs[1].items = vec![face];
    h.frames(2);
    let s = h.app.session.scratch();
    let f = form(&mut h);
    let at = f.targets[0].at.clone().map(|t| read(&s, &t, ValueKind::Length, "").unwrap());
    assert!(f.targets.len() == 1 && (at[0] - 30.0).abs() < 1e-6 && (at[1] - 17.0).abs() < 1e-6, "{at:?}");
    assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty(), "taken into the list");
}

/// What was found goes with the point or the joint it was found for, before OK or Enter.
#[test]
fn fit_linkage_forgets_a_result_with_its_point_or_joint() {
    let mut h = Harness::new();
    arms(&mut h);
    let pin = h.app.session.doc.assembly.joints[1].id;
    for cleared in [true, false] {
        opened(&mut h, "15 mm", "25 mm");
        searched(&mut h);
        assert_eq!(chosen(&mut h).verdict, LinkageVerdict::Fits);
        // In the frame of the change itself.
        if cleared {
            h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
        } else {
            form(&mut h).joint = pin;
        }
        let d = h.app.dialog.as_ref().unwrap();
        let Kind::Assembly(Asm::FitLinkage(f)) = &d.kind else { panic!("no window") };
        assert!(f.command(&h.app.session, &d.inputs).is_err());
        h.frames(2);
        assert!(form(&mut h).found.is_none(), "cleared: {cleared}");
        let Some(Kind::Assembly(Asm::FitLinkage(f))) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no window") };
        assert!(!f.ready(&h.app));
        enter_sets_nothing(&mut h);
        h.app.dialog = None;
        h.frames(1);
    }
}

/// The nearest there is, with nothing that confirmed its motion: said so, and OK held back.
#[test]
fn fit_linkage_holds_back_a_miss_nothing_confirmed() {
    let mut h = Harness::new();
    arms(&mut h);
    opened(&mut h, "15 mm", "18 mm");
    searched(&mut h);
    let ready = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::FitLinkage(f))) => f.ready(&h.app),
        other => panic!("not Fit Linkage to Points: {other:?}"),
    };
    assert!(ready(&h));
    let found = form(&mut h).found.as_mut().unwrap();
    let mut fit = found.answer.as_ref().unwrap().0.clone();
    fit.candidates[0].replay = None;
    let s = h.app.session.scratch();
    let (_, drawn) = linkage_fit::fit(&s, &form(&mut h).found.as_ref().unwrap().asked).unwrap();
    form(&mut h).found.as_mut().unwrap().answer = Ok(Arc::new((fit, drawn)));
    h.frames(2);
    assert!(!ready(&h));
    let said = format!("dialog:status:{}", tr!("fit_linkage.unconfirmed"));
    assert!(crate::scenario::rect_of(&said).is_some());
    enter_sets_nothing(&mut h);
}

/// Without a thread, as in the browser, the search goes on in the frames: the window answers in
/// between, and Stop ends it.
#[test]
fn fit_linkage_searches_in_the_frames_without_a_thread() {
    let mut h = Harness::new();
    arms(&mut h);
    h.app.apply_off_thread = None;
    opened(&mut h, "15 mm", "25 mm");
    let asked = {
        let d = h.app.dialog.as_ref().unwrap();
        let Kind::Assembly(Asm::FitLinkage(f)) = &d.kind else { panic!("no window") };
        f.asked(&h.app.session, &d.inputs).unwrap()
    };
    let job = Rc::new(search(&h.app, asked));
    assert!(job.reply.lock().unwrap().is_none() && job.poll() == Duration::ZERO, "starting it searches nothing");
    let first = job.steps.borrow_mut().as_mut().unwrap().go_on(&|| false).is_none();
    assert!(first && job.reply.lock().unwrap().is_none(), "one step is not the search");
    form(&mut h).job = Some(job);
    for _ in 0..3_000 {
        h.frames(1);
        if form(&mut h).job.is_none() {
            break;
        }
    }
    h.frames(1);
    assert_eq!(chosen(&mut h).verdict, LinkageVerdict::Fits);
}
