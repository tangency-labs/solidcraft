//! Every weld type built from its saved settings ([`build_weld`]) between separate parts, and
//! built again on the parts turned and moved and read back from their records (T216): the weld
//! moves with its parts (see `weld_motion_tests.rs` for the check). Each weld's settings are
//! saved and read back as a [`WeldRecord`] first, so what builds is what a file holds.

use std::f64::consts::TAU;

use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp};

use super::{WeldBuildRefusal, WeldNotice, build_weld};
use crate::weld::{WeldPick, WeldRecord, WeldSettings, WeldSpans};
use crate::weld_motion_tests::{UP, at, block, dir, face_at, moved_read_back, same_moved, same_moved_within, sheet, sheets, vee_plates};

/// A face pick: the face `index` of part `body`, picked at `p`.
fn face(body: &str, index: usize, p: [f64; 3]) -> WeldPick {
    WeldPick { point: None, edge: None, face: Some(p), body: Some(body.into()), index: Some(index) }
}

/// The settings of a weld of `weld_type` with `size` and `picks`, saved as a record and read back.
fn saved(weld_type: &str, size: &[(&str, f64)], picks: Vec<(&str, Vec<WeldPick>)>, edit: impl FnOnce(&mut WeldSettings)) -> WeldSettings {
    let mut settings = WeldSettings {
        weld_type: weld_type.into(),
        size: size.iter().map(|(k, v)| ((*k).into(), *v)).collect(),
        picks: picks.into_iter().map(|(k, v)| (k.into(), v)).collect(),
        ..WeldSettings::default()
    };
    edit(&mut settings);
    let record = WeldRecord { id: 1, number: 1, label: None, settings, symbol: None };
    let back: WeldRecord = serde_json::from_value(serde_json::to_value(&record).unwrap()).unwrap();
    back.settings
}

/// The bodies of the weld `s` among `parts`.
fn built(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Body> {
    build_weld(s, parts).unwrap_or_else(|e| panic!("{}: {e}", s.weld_type)).bodies
}

/// The parts here, or turned, moved and read back.
fn placed<const N: usize>(parts: [Body; N], there: bool) -> [Body; N] {
    if there { parts.each_ref().map(moved_read_back) } else { parts }
}

#[test]
fn a_fillet_between_two_parts_builds_from_its_record() {
    let build = |there: bool| {
        let [web, base] = placed([block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0])], there);
        let x = dir([1.0, 0.0, 0.0], there);
        let (w1, w2) = (at([-4.0, 0.0, 20.0], there), at([4.0, 0.0, 20.0], there));
        let (b1, b2) = (at([-15.0, 0.0, 8.0], there), at([15.0, 0.0, 8.0], there));
        let top = face_at(&base, dir(UP, there), b1);
        let line = vec![face("web", face_at(&web, x, w1), w1), face("base", top, b1), face("web", face_at(&web, x, w2), w2), face("base", top, b2)];
        let s = saved("fillet", &[("z", 5.0)], vec![("line", line)], |s| s.face = "convex".into());
        built(&s, &[("web", &web), ("base", &base)])
    };
    same_moved(&build(false), &build(true), "fillet");
}

#[test]
fn a_butt_weld_between_two_plates_builds_from_its_record() {
    let build = |there: bool| {
        let [left, right] = placed([block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 120.0])], there);
        let (x, y) = (dir([1.0, 0.0, 0.0], there), dir([0.0, 1.0, 0.0], there));
        let (lw, rw, lo, ro) =
            (at([-0.5, -4.0, 60.0], there), at([0.5, -4.0, 60.0], there), at([-20.0, 0.0, 60.0], there), at([20.0, 0.0, 60.0], there));
        let groove = vec![face("left", face_at(&left, x, lw), lw), face("right", face_at(&right, x, rw), rw)];
        let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| s.face = "flat".into());
        built(&s, &[("left", &left), ("right", &right)])
    };
    same_moved(&build(false), &build(true), "butt");
}

#[test]
fn a_butt_weld_round_two_tubes_builds_from_its_record() {
    let build = |there: bool| {
        let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
        let tube = |x0: f64, x1: f64| {
            let outline = [l([x0, 40.0], [x1, 40.0]), l([x1, 40.0], [x1, 48.0]), l([x1, 48.0], [x0, 48.0]), l([x0, 48.0], [x0, 40.0])];
            profiles::revolve_curves(&outline, [0.0; 3], [1.0, 0.0, 0.0], TAU, true, None).unwrap()
        };
        let [left, right] = placed([tube(-30.0, -1.0), tube(1.0, 30.0)], there);
        let x = dir([1.0, 0.0, 0.0], there);
        let (lw, rw) = (at([-1.0, 44.0, 0.0], there), at([1.0, 44.0, 0.0], there));
        let down = dir([0.0, 0.0, -1.0], there);
        let lo = left.face_hits_by_ray(at([-15.0, 0.0, 100.0], there), down).unwrap()[0];
        let ro = right.face_hits_by_ray(at([15.0, 0.0, 100.0], there), down).unwrap()[0];
        let groove = vec![face("left", face_at(&left, x, lw), lw), face("right", face_at(&right, x, rw), rw)];
        let area = vec![face("left", lo.face, lo.point), face("right", ro.face, ro.point)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| s.face = "flat".into());
        built(&s, &[("left", &left), ("right", &right)])
    };
    same_moved_within(&build(false), &build(true), "butt round tubes", 1e-6, 1e-6);
}

#[test]
fn a_groove_s_passes_build_from_its_record() {
    let build = |there: bool| {
        let (left, right) = vee_plates(there);
        let y = dir([0.0, 1.0, 0.0], there);
        let lf = left.face_hits_by_ray(at([0.0, -4.0, 60.0], there), dir([-1.0, 0.0, 0.0], there)).unwrap()[0];
        let rf = right.face_hits_by_ray(at([0.0, -4.0, 60.0], there), dir([1.0, 0.0, 0.0], there)).unwrap()[0];
        let (lo, ro) = (at([-30.0, 0.0, 60.0], there), at([30.0, 0.0, 60.0], there));
        let groove = vec![face("left", lf.face, lf.point), face("right", rf.face, rf.point)];
        let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| {
            (s.face, s.passes_shown, s.passes) = ("flat".into(), true, vec![1, 2]);
        });
        built(&s, &[("left", &left), ("right", &right)])
    };
    let here = build(false);
    assert_eq!(here.len(), 3, "a root pass and two over it");
    same_moved(&here, &build(true), "passes");
}

#[test]
fn a_groove_with_passes_shown_and_no_layout_saved_shows_one_pass() {
    let (left, right) = vee_plates(false);
    let lf = left.face_hits_by_ray([0.0, -4.0, 60.0], [-1.0, 0.0, 0.0]).unwrap()[0];
    let rf = right.face_hits_by_ray([0.0, -4.0, 60.0], [1.0, 0.0, 0.0]).unwrap()[0];
    let (lo, ro) = ([-30.0, 0.0, 60.0], [30.0, 0.0, 60.0]);
    let y = [0.0, 1.0, 0.0];
    let groove = vec![face("left", lf.face, lf.point), face("right", rf.face, rf.point)];
    let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
    let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| {
        (s.face, s.passes_shown, s.passes) = ("flat".into(), true, Vec::new());
    });
    let built = build_weld(&s, &[("left", &left), ("right", &right)]).unwrap();
    assert_eq!(built.bodies.len(), 1, "one pass: the bead itself");
    assert!(!built.notices.contains(&WeldNotice::PassesNotShown));
}

#[test]
fn a_butt_weld_with_no_groove_builds_its_seam_marks_from_its_record() {
    let build = |there: bool| {
        // square ends touching: no groove, a flat mark on each side
        let [left, right] = placed([block([-40.0, -8.0, 0.0], [0.0, 0.0, 120.0]), block([0.0, -8.0, 0.0], [40.0, 0.0, 120.0])], there);
        let (x, y) = (dir([1.0, 0.0, 0.0], there), dir([0.0, 1.0, 0.0], there));
        let (w, lo, ro) = (at([0.0, -4.0, 60.0], there), at([-20.0, 0.0, 60.0], there), at([20.0, 0.0, 60.0], there));
        let groove = vec![face("left", face_at(&left, x, w), w), face("right", face_at(&right, x, w), w)];
        let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| s.face = "flat".into());
        built(&s, &[("left", &left), ("right", &right)])
    };
    let here = build(false);
    assert_eq!(here.len(), 2, "the arrow side's mark and the other side's");
    same_moved(&here, &build(true), "no groove");
}

#[test]
fn a_fillet_takes_the_size_it_is_given_by() {
    let volume = |by_leg: bool| {
        let [web, base] = [block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0])];
        let (w, b) = ([4.0, 0.0, 20.0], [15.0, 0.0, 8.0]);
        let line = vec![face("web", face_at(&web, [1.0, 0.0, 0.0], w), w), face("base", face_at(&base, UP, b), b)];
        // both sizes saved, as the weld tool keeps them: a 5 throat or a 5 leg
        let s = saved("fillet", &[("a", 5.0), ("z", 5.0)], vec![("line", line)], |s| (s.face, s.size_by_leg) = ("flat".into(), by_leg));
        built(&s, &[("web", &web), ("base", &base)])[0].volume_at(1e-9).unwrap()
    };
    let (by_leg, by_throat) = (volume(true), volume(false));
    // a 5 throat has legs of 5√2: twice the section of 5 legs
    assert!((by_throat / by_leg - 2.0).abs() < 1e-4, "{by_throat} by throat, {by_leg} by leg");
}

/// A spot-like weld (`weld_type`, `process`) picked at `points` on the upper sheet's top, with
/// the lower sheet named by a pick of its underside.
fn on_sheets(weld_type: &str, process: Option<&str>, size: &[(&str, f64)], kind: &str, points: &[[f64; 3]], there: bool) -> Vec<Body> {
    let [lower, upper] = placed(sheets(false), there);
    let top = face_at(&upper, dir(UP, there), at(points[0], there));
    let picks = points.iter().map(|&p| face("upper", top, at(p, there))).collect();
    let under = at([0.0, 0.0, 0.0], there);
    let area = vec![face("lower", face_at(&lower, dir(UP, there), under), under)];
    let s = saved(weld_type, size, vec![(kind, picks), ("area", area)], |s| s.process = process.map(Into::into));
    built(&s, &[("lower", &lower), ("upper", &upper)])
}

#[test]
fn a_resistance_spot_weld_builds_from_its_record() {
    let build = |there| on_sheets("spot", None, &[("d", 5.0)], "point", &[[2.0, 3.0, 2.5], [-8.0, -6.0, 2.5]], there);
    same_moved(&build(false), &build(true), "spot");
}

#[test]
fn a_projection_weld_builds_from_its_record() {
    let build = |there| on_sheets("spot", Some("23"), &[("d", 4.0)], "point", &[[-10.0, 0.0, 2.5], [10.0, 0.0, 2.5]], there);
    same_moved(&build(false), &build(true), "projection");
}

#[test]
fn a_fusion_spot_builds_from_its_record() {
    let build = |there| on_sheets("spot", Some("521"), &[("d", 3.0)], "point", &[[2.0, 3.0, 2.5]], there);
    same_moved(&build(false), &build(true), "fusion spot");
}

const SEAM: [[f64; 3]; 3] = [[-10.0, 0.0, 2.5], [0.0, 0.0, 2.5], [5.0, 5.0, 2.5]];

#[test]
fn a_resistance_seam_builds_from_its_record() {
    let build = |there| on_sheets("seam", None, &[("w", 5.0)], "line", &SEAM, there);
    same_moved(&build(false), &build(true), "seam");
}

#[test]
fn a_fusion_seam_builds_from_its_record() {
    let build = |there| on_sheets("seam", Some("52"), &[("w", 3.0)], "line", &SEAM, there);
    same_moved(&build(false), &build(true), "fusion seam");
}

#[test]
fn a_stake_weld_builds_from_its_record() {
    let build = |there: bool| {
        let [skin, web] = placed([sheet(0.0, 1.0), block([-0.6, -15.0, -10.0], [0.6, 15.0, 0.0])], there);
        let (start, end) = (at([0.0, -10.0, 1.0], there), at([0.0, 10.0, 1.0], there));
        let top = face_at(&skin, dir(UP, there), start);
        let bottom = at([0.0, 0.0, -10.0], there);
        let area = vec![face("web", face_at(&web, dir(UP, there), bottom), bottom)];
        let s = saved("seam", &[("w", 2.4)], vec![("line", vec![face("skin", top, start), face("skin", top, end)]), ("area", area)], |s| {
            s.process = Some("52".into());
        });
        built(&s, &[("skin", &skin), ("web", &web)])
    };
    same_moved(&build(false), &build(true), "stake");
}

#[test]
fn a_plug_weld_builds_from_its_record() {
    let build = |there: bool| {
        let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], 0.0, a[1]], end: [b[0], 0.0, b[1]] };
        let outline = [l([0.0, -1.0], [6.0, -1.0]), l([6.0, -1.0], [6.0, 9.0]), l([6.0, 9.0], [0.0, 9.0]), l([0.0, 9.0], [0.0, -1.0])];
        let hole = profiles::revolve_curves(&outline, [0.0; 3], UP, TAU, true, None).unwrap();
        let top = solidcraft_kernel::boolean(&block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]), &hole, BoolOp::Cut).unwrap().unwrap();
        let [top, below] = placed([top, block([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0])], there);
        let wall = top.face_hits_by_ray(at([0.0, 0.0, 4.0], there), dir([1.0, 0.0, 0.0], there)).unwrap()[0];
        let under = at([20.0, 20.0, -5.0], there);
        let area = vec![face("below", face_at(&below, dir(UP, there), under), under)];
        let s = saved("plug", &[("h", 1.0)], vec![("hole", vec![face("top", wall.face, wall.point)]), ("area", area)], |s| {
            s.face = "convex".into();
        });
        built(&s, &[("top", &top), ("below", &below)])
    };
    same_moved(&build(false), &build(true), "plug");
}

#[test]
fn tacks_build_from_their_record() {
    let build = |there: bool| {
        let [plate, stem] = placed([block([-50.0, -30.0, -8.0], [50.0, 30.0, 0.0]), block([-50.0, -4.0, 0.0], [50.0, 4.0, 40.0])], there);
        let (p, q) = (at([0.0, -20.0, 0.0], there), at([0.0, -4.0, 20.0], there));
        let line = vec![face("plate", face_at(&plate, dir(UP, there), p), p), face("stem", face_at(&stem, dir([0.0, 1.0, 0.0], there), q), q)];
        let s = saved("tack", &[("l", 10.0), ("n", 3.0)], vec![("line", line)], |s| s.tack_mode = "count".into());
        built(&s, &[("plate", &plate), ("stem", &stem)])
    };
    let here = build(false);
    assert_eq!(here.len(), 3, "three tacks");
    same_moved(&here, &build(true), "tack");
}

#[test]
fn a_fillet_from_the_edge_where_two_parts_meet_builds_from_its_record() {
    // the web's foot edge, clicked on the web only: the base it stands on is found
    let (web, base, far) =
        (block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]), block([100.0, 0.0, 0.0], [110.0, 10.0, 10.0]));
    let edge = WeldPick { point: None, edge: Some([4.0, 0.0, 8.0]), face: None, body: Some("web".into()), index: Some(0) };
    let s = saved("fillet", &[("a", 3.0)], vec![("line", vec![edge])], |_| ());
    assert!(!built(&s, &[("web", &web), ("base", &base), ("far", &far)]).is_empty());
}

#[test]
fn the_weld_type_is_told_from_the_faces_clicked_on_two_parts() {
    use super::joint_weld_type;
    let x = [1.0, 0.0, 0.0];
    // a T: the web's side and the base's top, an inside corner: a fillet
    let (web, base) = (block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]));
    let (side, top) = (face_at(&web, x, [4.0, 0.0, 20.0]), face_at(&base, UP, [15.0, 0.0, 8.0]));
    assert_eq!(joint_weld_type([&web, &base], &[(0, side, false), (1, top, false)]), Some("fillet"));
    // two plates side by side, a gap between: a butt weld from their top faces
    let (left, right) = (block([-40.0, -20.0, -8.0], [-1.0, 20.0, 0.0]), block([1.0, -20.0, -8.0], [40.0, 20.0, 0.0]));
    let (l, r) = (face_at(&left, UP, [-20.0, 0.0, 0.0]), face_at(&right, UP, [20.0, 0.0, 0.0]));
    assert_eq!(joint_weld_type([&left, &right], &[(0, l, false), (1, r, false)]), Some("butt"));
    // the same with a gap too wide for a joint to be found: still a butt weld, not lapped sheets
    let wide = block([7.0, -20.0, -8.0], [46.0, 20.0, 0.0]);
    let w = face_at(&wide, UP, [20.0, 0.0, 0.0]);
    assert_eq!(joint_weld_type([&left, &wide], &[(0, l, false), (1, w, false)]), Some("butt"));
    // one face of the T's web, by itself: the base beside it is found, a fillet
    let parts = [("web", &web), ("base", &base), ("left", &left)];
    assert_eq!(super::weld_type_for(&parts, &[("web", side, false, [4.0, 0.0, 12.0])]), Some("fillet"));
    // two sheets standing face to face, their ends flush: an edge weld
    let (a, b) = (block([0.0, 0.0, -15.0], [3.0, 30.0, 0.0]), block([3.0, 0.0, -15.0], [6.0, 30.0, 0.0]));
    let (ta, tb) = (face_at(&a, UP, [1.5, 15.0, 0.0]), face_at(&b, UP, [4.5, 15.0, 0.0]));
    assert_eq!(joint_weld_type([&a, &b], &[(0, ta, false), (1, tb, false)]), Some("edge"));
    // lapped sheets, the upper's top and the lower's underside clicked: a spot weld
    let [lower, upper] = sheets(false);
    let (lt, ut) = (face_at(&lower, UP, [0.0, 0.0, 0.0]), face_at(&upper, UP, [2.0, 3.0, 2.5]));
    assert_eq!(joint_weld_type([&lower, &upper], &[(0, lt, false), (1, ut, false)]), Some("spot"));
    // one face alone names no joint
    assert_eq!(joint_weld_type([&web, &base], &[(1, top, false)]), None);
}

#[test]
fn an_edge_weld_builds_from_its_record() {
    let build = |there: bool| {
        let [a, b] = placed([block([0.0, 0.0, -15.0], [3.0, 30.0, 0.0]), block([3.0, 0.0, -15.0], [6.0, 30.0, 0.0])], there);
        let (p, q) = (at([1.5, 15.0, 0.0], there), at([4.5, 15.0, 0.0], there));
        let area = vec![face("a", face_at(&a, dir(UP, there), p), p), face("b", face_at(&b, dir(UP, there), q), q)];
        let s = saved("edge", &[("w", 6.0)], vec![("area", area)], |_| ());
        built(&s, &[("a", &a), ("b", &b)])
    };
    same_moved(&build(false), &build(true), "edge");
}

#[test]
fn surfacing_builds_from_its_record_beside_another_part() {
    let build = |there: bool| {
        let [plate, other] = placed([block([-20.0, -20.0, -8.0], [20.0, 20.0, 0.0]), block([30.0, -5.0, -8.0], [40.0, 5.0, 0.0])], there);
        let p = at([0.0, 0.0, 0.0], there);
        let s = saved("surfacing", &[("t", 2.0)], vec![("area", vec![face("plate", face_at(&plate, dir(UP, there), p), p)])], |_| ());
        built(&s, &[("plate", &plate), ("other", &other)])
    };
    // the layer's rounded edges are fitted: the same surface turned to 1e-5 mm, not to the last digits
    same_moved_within(&build(false), &build(true), "surfacing", 1e-6, 1e-4);
}

#[test]
fn a_stud_weld_builds_from_its_record() {
    let build = |there: bool| {
        let stud = solidcraft_kernel::cylinder([0.0, 0.0, 0.0].into(), [0.0, 0.0, 1.0].into(), 5.0, 14.0).unwrap();
        let [plate, stud] = placed([block([-15.0, -15.0, -4.0], [15.0, 15.0, 0.0]), stud], there);
        let side = stud.face_hits_by_ray(at([20.0, 0.0, 7.0], there), dir([-1.0, 0.0, 0.0], there)).unwrap()[0];
        let p = at([10.0, 10.0, 0.0], there);
        let picks = vec![("ring", vec![face("stud", side.face, side.point)]), ("point", vec![face("plate", face_at(&plate, dir(UP, there), p), p)])];
        let s = saved("stud", &[("d", 10.0)], picks, |_| ());
        built(&s, &[("plate", &plate), ("stud", &stud)])
    };
    same_moved(&build(false), &build(true), "stud");
}

#[test]
fn a_weld_that_cannot_build_from_its_record_says_why() {
    let [lower, upper] = sheets(false);
    let parts = [("lower", &lower), ("upper", &upper)];
    let top = face_at(&upper, UP, [0.0, 0.0, 2.5]);
    // a pick naming a part not given
    let s = saved("spot", &[("d", 5.0)], vec![("point", vec![face("gone", top, [0.0, 0.0, 2.5])])], |_| ());
    assert!(matches!(build_weld(&s, &parts), Err(WeldBuildRefusal::PartMissing(name)) if name == "gone"));
    // a fillet's spans are not read from the record yet
    let s = saved("fillet", &[("a", 3.0)], vec![("line", vec![face("upper", top, [0.0, 0.0, 2.5])])], |s| {
        s.spans = Some(WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 30.0 });
    });
    assert!(matches!(build_weld(&s, &parts), Err(WeldBuildRefusal::NotBuiltYet(_))));
    // a spot wider than the sheets hold: the spot's own refusal
    let s = saved(
        "spot",
        &[("d", 500.0)],
        vec![("point", vec![face("upper", top, [0.0, 0.0, 2.5])]), ("area", vec![face("lower", 0, [0.0, 0.0, 0.0])])],
        |_| (),
    );
    assert!(matches!(build_weld(&s, &parts), Err(WeldBuildRefusal::Spot(_))));
}

#[test]
fn passes_asked_on_a_weld_that_shows_none_are_a_notice() {
    let [lower, upper] = sheets(false);
    let s = saved("surfacing", &[("t", 2.0)], vec![("area", vec![face("upper", face_at(&upper, UP, [0.0, 0.0, 2.5]), [0.0, 0.0, 2.5])])], |s| {
        (s.passes_shown, s.passes) = (true, vec![1]);
    });
    let built = build_weld(&s, &[("lower", &lower), ("upper", &upper)]).unwrap();
    assert!(!built.bodies.is_empty());
    assert!(built.notices.contains(&WeldNotice::PassesNotShown));
}

#[test]
fn a_butt_weld_from_the_plates_top_faces_alone_builds_from_its_record() {
    let build = |there: bool| {
        let [left, right] = placed([block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 120.0])], there);
        let y = dir([0.0, 1.0, 0.0], there);
        let (lo, ro) = (at([-20.0, 0.0, 60.0], there), at([20.0, 0.0, 60.0], there));
        // picked right plate first: any order
        let groove = vec![face("right", face_at(&right, y, ro), ro), face("left", face_at(&left, y, lo), lo)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove)], |s| s.face = "flat".into());
        built(&s, &[("left", &left), ("right", &right)])
    };
    same_moved(&build(false), &build(true), "butt from top faces");
}

#[test]
fn a_spot_from_one_click_on_the_top_sheet_builds_from_its_record() {
    let build = |there: bool| {
        let [lower, upper] = placed(sheets(false), there);
        let p = at([2.0, 3.0, 2.5], there);
        let s = saved("spot", &[("d", 5.0)], vec![("point", vec![face("upper", face_at(&upper, dir(UP, there), p), p)])], |_| ());
        built(&s, &[("lower", &lower), ("upper", &upper)])
    };
    same_moved(&build(false), &build(true), "spot from one click");
}

#[test]
fn a_plug_weld_from_its_hole_s_wall_alone_builds_from_its_record() {
    let build = |there: bool| {
        let hole = block([-10.0, -3.0, -1.0], [10.0, 3.0, 9.0]);
        let top = solidcraft_kernel::boolean(&block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]), &hole, BoolOp::Cut).unwrap().unwrap();
        let [top, below] = placed([top, block([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0])], there);
        let wall = top.face_hits_by_ray(at([0.0, 0.0, 4.0], there), dir([0.0, 1.0, 0.0], there)).unwrap()[0];
        let s = saved("plug", &[("h", 1.0)], vec![("hole", vec![face("top", wall.face, wall.point)])], |s| s.face = "flat".into());
        built(&s, &[("top", &top), ("below", &below)])
    };
    same_moved(&build(false), &build(true), "plug from its wall");
}
