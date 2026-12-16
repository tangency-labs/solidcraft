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
fn contact_wrap_editor_reuses_path_without_placing_the_mesh() {
    let web = block([-4.0,-20.0,8.0],[4.0,20.0,40.0]);
    let base = block([-30.0,-20.0,0.0],[30.0,20.0,8.0]);
    let parts = [("web",&web),("base",&base)];
    let w = [4.0,0.0,20.0];
    let b = [15.0,0.0,8.0];
    let line = vec![face("web",face_at(&web,[1.0,0.0,0.0],w),w),face("base",face_at(&base,UP,b),b)];
    let mut s = saved("fillet",&[("z",3.0)],vec![("line",line)],|s| s.face="flat".into());
    let editor = super::WeldEdit::default();
    let old = editor.next_task();
    let first = old.draft(&s,&parts).expect("first draft");
    let path = editor.path.lock().unwrap().as_ref().unwrap().path.clone();
    assert!(first.is_mesh());
    s.size.insert("z".into(),5.0);
    let next = editor.next_task();
    assert!(!old.current());
    assert!(old.draft(&s,&parts).is_none());
    assert!(old.build(&s,&parts).is_err());
    let resized = next.draft(&s,&parts).expect("resized draft");
    assert!(resized.is_mesh());
    assert!(resized.exact_bounds().unwrap().max.z>first.exact_bounds().unwrap().max.z);
    assert!(std::sync::Arc::ptr_eq(&path,&editor.path.lock().unwrap().as_ref().unwrap().path));
    let exact = next.build(&s,&parts).unwrap();
    assert!(!exact.bodies.is_empty() && exact.bodies.iter().all(|body| !body.is_mesh()));
}

#[test]
fn contact_wrap_rechecks_changed_supports_and_incoming_stock() {
    let owner = block([0.0;3],[2.0;3]);
    let seat = block([-5.0,-5.0,-1.0],[5.0,5.0,0.0]);
    let away = block([10.0;3],[12.0;3]);
    let other = block([20.0;3],[22.0;3]);
    let parts = [("owner",&owner),("seat",&seat),("third",&away)];
    let selected = vec![super::ContactEdge { part:0, edge:0, on:1 }];
    let settings = WeldSettings::default();
    let entry = super::CachedBranch {
        model:super::snapshot(&parts),settings:settings.clone(),selected:selected.clone(),tubes:Vec::new(),
        envelope:vec![([0.0;3].into(),[3.0;3].into())],
        built:super::BuiltWeld { bodies:vec![owner.clone()], notices:vec![] },
    };
    let accepts = |seat:&Body,third:&Body| entry.matches(
        &[("owner",&owner),("seat",seat),("third",third)],&selected,&settings,&[]);
    assert!(accepts(&seat,&other));
    assert!(!accepts(&away,&other));
    assert!(!accepts(&seat,&owner));
    assert!(!entry.matches(&parts,&[],&settings,&[]));
}

#[test]
fn radial_post_saved_face_modes_are_distinct() {
    use crate::weld_fillet::{FilletFace, FilletSize};
    let profile = |mode: &str| {
        let s = saved("fillet", &[("a", 3.0), ("h", 1.0)], vec![], |s| s.face = mode.into());
        super::fillet_display_face(&s.face, FilletSize::Throat(s.size["a"]), s.size["h"])
    };
    assert_eq!(profile("flat"), FilletFace::Flat);
    assert_eq!(profile("convex"), FilletFace::Convex { height: 1.0 });
    assert_eq!(profile("concave"), FilletFace::Concave { depth: 1.0 });
    assert!(matches!(profile("standard"), FilletFace::Convex { height } if (height - 0.3).abs() < 1e-10));
    // An empty string is only an in-memory fallback. Saved settings
    // require one of the four explicit face names.
    let unspecified = super::fillet_display_face("", FilletSize::Throat(3.0), 1.0);
    assert_eq!(unspecified, profile("standard"));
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

/// A fillet of throat 3 with `face` in the corner (90 - `lean`)° of a plate leaning `lean`° towards
/// +x, its foot cut flat on the base (a sloped frame member coped to the tube under it): the weld,
/// and its throat measured from the root along the corner's bisector to the bead's face.
fn leaning_fillet(lean: f64, face_kind: &str) -> (super::BuiltWeld, f64) {
    use solidcraft_kernel::{BoolOp, affine, boolean, transform_matrix};
    let base = block([-30.0, -20.0, -8.0], [30.0, 20.0, 0.0]);
    let turn = affine::rotation([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], lean.to_radians()).unwrap();
    let leaning = transform_matrix(&block([-4.0, -20.0, -20.0], [4.0, 20.0, 60.0]), turn).unwrap();
    let web = boolean(&leaning, &block([-60.0, -30.0, -40.0], [60.0, 30.0, 0.0]), BoolOp::Cut).unwrap().unwrap();
    let (c, h) = (lean.to_radians().cos(), lean.to_radians().sin());
    let (w, b) = ([4.0 * c + (10.0 + 4.0 * h) / c * h, 0.0, 10.0], [15.0, 0.0, 0.0]);
    let line = vec![face("web", face_at(&web, [c, 0.0, -h], w), w), face("base", face_at(&base, UP, b), b)];
    let s = saved("fillet", &[("a", 3.0), ("h", 1.0)], vec![("line", line)], |s| s.face = face_kind.into());
    let weld = build_weld(&s, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
    let root = [4.0 * c + 4.0 * h * h / c, 0.0, 0.0];
    let half = (90.0 - lean).to_radians() / 2.0;
    let dir = [half.cos(), 0.0, half.sin()];
    let from = [root[0] - 0.5 * dir[0], 0.0, -0.5 * dir[2]];
    let hits = weld.bodies.iter().flat_map(|b| b.face_hits_by_ray(from, dir).unwrap());
    let throat = hits.map(|hit| hit.distance - 0.5).fold(f64::NAN, f64::max);
    (weld, throat)
}

#[test]
fn a_fillet_asked_by_its_throat_keeps_it_in_a_60_degree_corner_between_two_parts() {
    let (_, throat) = leaning_fillet(30.0, "flat");
    assert!((throat - 3.0).abs() < 0.02, "throat {throat} in the 60° corner");
}

#[test]
fn a_convex_face_too_high_for_a_30_degree_corner_is_drawn_as_high_as_fits_with_a_notice() {
    // the face is 2 · 3 · tan 15° = 1.61 wide: a 1 mm crest is past half a circle across it
    let (weld, throat) = leaning_fillet(60.0, "convex");
    let height = weld.notices.iter().find_map(|n| match n {
        WeldNotice::FaceHeightReduced { asked, height } if *asked == 1.0 => Some(*height),
        _ => None,
    });
    let height = height.unwrap_or_else(|| panic!("no notice: {:?}", weld.notices));
    assert!(height > 0.0 && height < 0.81, "drawn {height} high");
    assert!((throat - (3.0 + height)).abs() < 0.02, "throat {throat} with a crest {height} high");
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

/// A face pick where a ray from `from` along `way` first meets `body`, the part named `name`.
fn pick_by_ray(name: &str, body: &Body, from: [f64; 3], way: [f64; 3]) -> WeldPick {
    let hits = body.face_hits_by_ray(from, way).unwrap();
    let hit = hits.iter().min_by(|a, b| a.distance.total_cmp(&b.distance)).unwrap();
    face(name, hit.face, hit.point)
}

#[test]
fn a_fillet_round_a_stud_runs_closed_whatever_its_face_ends_or_side() {
    use super::fillet_runs_closed;
    let stud = solidcraft_kernel::cylinder([0.0, 0.0, 0.0].into(), UP.into(), 5.0, 40.0).unwrap();
    let plate = block([-40.0, -40.0, -8.0], [40.0, 40.0, 0.0]);
    let parts = [("stud", &stud), ("plate", &plate)];
    let p = [12.0, 0.0, 0.0];
    let ring = |edit: &dyn Fn(&mut WeldSettings)| {
        let line = vec![pick_by_ray("stud", &stud, [100.0, 0.0, 20.0], [-1.0, 0.0, 0.0]), face("plate", face_at(&plate, UP, p), p)];
        let s = saved("fillet", &[("z", 4.0)], vec![("line", line)], |s| {
            s.face = "flat".into();
            edit(s);
        });
        assert!(fillet_runs_closed(&s, &parts));
        let bodies = built(&s, &parts);
        assert_eq!(bodies.len(), 1, "one ring");
        bodies[0].volume_at(1e-9).unwrap()
    };
    // legs of 4 round a stud of radius 5: a triangle of area 8 turned about the axis
    let flat = ring(&|_| ());
    let expected = TAU * (5.0 + 4.0 / 3.0) * 8.0;
    assert!((flat - expected).abs() < 1e-3 * expected, "{flat} against {expected}");
    // a closed run has no ends and no other side: the same ring whatever is asked for
    let same: [(&str, &dyn Fn(&mut WeldSettings)); 4] = [
        ("tapered ends", &|s| s.ends = "tapered".into()),
        ("the other side", &|s| s.side = "other".into()),
        ("both sides", &|s| s.both_sides = true),
        ("all around", &|s| s.all_around = true),
    ];
    for (what, edit) in same {
        let volume = ring(edit);
        assert!((volume - flat).abs() < 1e-6 * flat, "{what}: {volume} against {flat}");
    }
    // a convex face adds to the ring, a concave one takes from it
    let (convex, concave) = (ring(&|s| s.face = "convex".into()), ring(&|s| s.face = "concave".into()));
    assert!(convex > flat * 1.01 && concave < flat * 0.99 && concave > 0.0, "{convex} convex, {flat} flat, {concave} concave");
    // a web on a plate is no closed run
    let (web, base) = (block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]));
    let (w, b) = ([4.0, 0.0, 20.0], [15.0, 0.0, 8.0]);
    let line = vec![face("web", face_at(&web, [1.0, 0.0, 0.0], w), w), face("base", face_at(&base, UP, b), b)];
    let s = saved("fillet", &[("z", 4.0)], vec![("line", line)], |_| ());
    assert!(!fillet_runs_closed(&s, &[("web", &web), ("base", &base)]));
}

#[test]
fn a_fillet_along_a_rod_lying_on_a_plate_builds_on_either_side_on_both_and_all_around() {
    // a rod of diameter 20 lying along x on the plate's top, touching it along y = 0
    let rod = solidcraft_kernel::cylinder([-30.0, 0.0, 10.0].into(), [1.0, 0.0, 0.0].into(), 10.0, 60.0).unwrap();
    let plate = block([-40.0, -40.0, -8.0], [40.0, 40.0, 0.0]);
    let parts = [("rod", &rod), ("plate", &plate)];
    let p = [0.0, 15.0, 0.0];
    let beads = |edit: &dyn Fn(&mut WeldSettings)| {
        let line = vec![pick_by_ray("rod", &rod, [0.0, 100.0, 5.0], [0.0, -1.0, 0.0]), face("plate", face_at(&plate, UP, p), p)];
        let s = saved("fillet", &[("z", 5.0)], vec![("line", line)], |s| {
            s.face = "flat".into();
            edit(s);
        });
        assert!(!super::fillet_runs_closed(&s, &parts));
        built(&s, &parts)
    };
    // the arrow side: beside the rod where it was picked, as long as the rod, a leg of 5 on the plate
    let arrow = beads(&|_| ());
    assert_eq!(arrow.len(), 1);
    let on = arrow[0].exact_bounds().unwrap();
    assert!(on.min.y > 0.0 && (on.max.y - 5.0).abs() < 1e-6, "{on:?}");
    assert!((on.min.x + 30.0).abs() < 1e-6 && (on.max.x - 30.0).abs() < 1e-6 && on.min.z.abs() < 1e-6, "{on:?}");
    // the other side: the same bead on the rod's far side
    let other = beads(&|s| s.side = "other".into());
    assert_eq!(other.len(), 1);
    let off = other[0].exact_bounds().unwrap();
    assert!(off.max.y < 0.0 && (off.min.y + 5.0).abs() < 1e-6, "{off:?}");
    let (here, there) = (arrow[0].volume_at(1e-9).unwrap(), other[0].volume_at(1e-9).unwrap());
    assert!(here > 0.0 && (here - there).abs() < 1e-6 * here, "{here} on the arrow side, {there} on the other");
    // both sides, and all around: one bead on each side
    assert_eq!(beads(&|s| s.both_sides = true).len(), 2);
    assert_eq!(beads(&|s| s.all_around = true).len(), 2);
}

#[test]
fn a_fillet_all_around_a_web_takes_its_other_side_once() {
    let (web, base) = (block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]));
    let parts = [("web", &web), ("base", &base)];
    let x = [1.0, 0.0, 0.0];
    let (w1, w2, b1, b2) = ([-4.0, 0.0, 20.0], [4.0, 0.0, 20.0], [-15.0, 0.0, 8.0], [15.0, 0.0, 8.0]);
    let top = face_at(&base, UP, b1);
    let count = |both: bool| {
        let mut line = vec![face("web", face_at(&web, x, w2), w2), face("base", top, b2)];
        if both {
            line.extend([face("web", face_at(&web, x, w1), w1), face("base", top, b1)]);
        }
        let s = saved("fillet", &[("z", 4.0)], vec![("line", line)], |s| (s.face, s.all_around) = ("flat".into(), true));
        built(&s, &parts).len()
    };
    // one side picked: the other side comes with it; both picked: nothing is built twice
    assert_eq!((count(false), count(true)), (2, 2));
}

#[test]
fn a_fillet_at_a_sheet_s_end_on_a_curved_sheet_is_made_with_the_sheet_s_thickness() {
    // two sheets of 2 bent round the x axis, the upper on the lower; the upper stops at the
    // plane y = 10, where its end face stands on the lower sheet along a straight line
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let tube = |r0: f64, r1: f64| {
        let outline = [l([-20.0, r0], [20.0, r0]), l([20.0, r0], [20.0, r1]), l([20.0, r1], [-20.0, r1]), l([-20.0, r1], [-20.0, r0])];
        profiles::revolve_curves(&outline, [0.0; 3], [1.0, 0.0, 0.0], TAU, true, None).unwrap()
    };
    let lower = tube(100.0, 102.0);
    let upper = solidcraft_kernel::boolean(&tube(102.0, 104.0), &block([-30.0, 10.0, -200.0], [30.0, 200.0, 200.0]), BoolOp::Cut).unwrap().unwrap();
    let parts = [("lower", &lower), ("upper", &upper)];
    let line = vec![
        pick_by_ray("upper", &upper, [0.0, 50.0, 102.7], [0.0, -1.0, 0.0]),
        pick_by_ray("lower", &lower, [0.0, 20.0, 300.0], [0.0, 0.0, -1.0]),
    ];
    // a throat of 3 asks for legs longer than the sheet is thick
    let s = saved("fillet", &[("a", 3.0)], vec![("line", line)], |s| s.face = "flat".into());
    let weld = build_weld(&s, &parts).unwrap();
    assert_eq!(weld.bodies.len(), 1);
    // the contact builder itself on the upper sheet's end edge, which says where it stops
    let edge = upper
        .edge_faces_and_points()
        .iter()
        .position(|(_, pts)| pts.len() >= 2 && pts.iter().all(|p| (p.y - 10.0).abs() < 1e-6 && p.z > 0.0 && ((p.y * p.y + p.z * p.z).sqrt() - 102.0).abs() < 1e-6))
        .expect("the upper sheet's end edge on the lower sheet");
    let direct = crate::weld_contact::contact_fillets(
        &[&upper, &lower],
        &[crate::weld_contact::ContactEdge { part: 0, edge, on: 1 }],
        crate::weld_fillet::FilletSize::Throat(3.0),
        crate::weld_fillet::FilletFace::Flat,
        false,
        solidcraft_kernel::bead::End::Square,
    )
    .map(|m| (m.beads.len(), m.share, m.left_out));
    assert!(weld.notices.iter().any(|n| matches!(n, WeldNotice::SizeReduced { share } if *share < 1.0)), "{:?}; the contact builder: {direct:?}", weld.notices);
    // the bead runs the sheets' whole width, beside the upper sheet's end
    let bead = weld.bodies[0].exact_bounds().unwrap();
    assert!((bead.min.x + 20.0).abs() < 1e-6 && (bead.max.x - 20.0).abs() < 1e-6, "{bead:?}");
    assert!(bead.min.y > 9.9 && bead.max.y < 12.5 && bead.min.z > 101.0 && bead.max.z < 104.0, "{bead:?}");
    assert!(weld.bodies[0].volume_at(1e-9).is_some_and(|v| v > 0.0));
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

/// What plate `body` shows of its groove across from `other`, for a failing test's message: each
/// face (flat or not, its area, its normal at the middle of its edges' points and how far that
/// point is from the other plate), then the groove faces, the faces beside them and the levels
/// read from them.
fn plate_as_read(name: &str, body: &Body, other: &Body) -> String {
    let mut out = format!("  {name}:");
    let adjacency = body.edge_faces_and_points();
    for f in 0..body.face_count() {
        let pts: Vec<[f64; 3]> = adjacency.iter().filter(|(fs, _)| fs.iter().any(|&g| g as usize == f)).flat_map(|(_, p)| p.iter().map(|v| [v.x, v.y, v.z])).collect();
        let k = pts.len().max(1) as f64;
        let m = pts.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]);
        let at = super::on_face(body, f, m, 60.0);
        let far = at.map(|(v, _)| super::distance(other, v));
        let near = at.and_then(|(v, _)| other.nearest_face(v.into()));
        out += &format!(
            "\n    face {f}: {} area {:.1} points {} middle {m:.2?} on face {:.2?} normal {:.2?} from other {far:.2?} nearest {near:.2?}",
            if body.planar_face(f).is_some() { "flat" } else { "curved" },
            body.face_area(f).ok().flatten().unwrap_or(0.0),
            pts.len(),
            at.map(|(v, _)| v),
            at.map(|(_, n)| n),
        );
    }
    match super::read_plate(body, other) {
        None => out += "\n    read: nothing",
        Some(read) => {
            out += &format!("\n    groove faces {:?}", read.gap.iter().map(|(f, pts)| (*f, pts.len())).collect::<Vec<_>>());
            out += &format!("\n    beside {:.2?}", read.beside);
            out += &format!("\n    flat {:.2?}", read.flat);
            if let Some(top) = read.beside.iter().max_by(|x, y| x.2.total_cmp(&y.2)) {
                let [up, root, down] = super::plate_levels(&read, super::Up::Along(top.1));
                out += &format!("\n    up from face {}: opening up {up:?} root {root:?} opening down {down:?}", top.0);
            }
        }
    }
    out
}

/// Every groove shape the panel offers ([`crate::weld::GROOVES`]), each between two 10 mm plates
/// 2 apart cut as the weld playground's models cut them (a U and a J by a round bar and a block
/// taken out of plain plates), clicked on the plates' top faces alone: the groove reads as that
/// shape and the weld is one bead. An X and a K welded from both sides are one bead too, their
/// whole section filled. Every shape that fails is named, not only the first.
#[test]
fn every_groove_shape_is_read_and_built_as_one_bead() {
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    // a plate 60 long along z with its top at y = 0, from the corners of its section: the right
    // plate's, mirrored for the left one (`side` -1)
    let plate = |side: f64, corners: &[[f64; 2]]| -> Body {
        let n = corners.len();
        let outline: Vec<Curve> = (0..n)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % n]);
                l([side * a[0], a[1]], [side * b[0], b[1]])
            })
            .collect();
        profiles::extrude_curves(&outline, [0.0, 0.0, 1.0], 60.0, true).unwrap()
    };
    // a plain plate, as the models' boxes
    let plain = |side: f64| if side < 0.0 { block([-41.0, -10.0, 0.0], [-1.0, 0.0, 60.0]) } else { block([1.0, -10.0, 0.0], [41.0, 0.0, 60.0]) };
    let cut = |from: Body, tool: &Body| solidcraft_kernel::boolean(&from, tool, BoolOp::Cut).unwrap().unwrap();
    // the round bar of a U or a J: radius 4, its middle 4 under the plates' tops, at `x`
    let bar = |x: f64| solidcraft_kernel::cylinder([x, -4.0, -1.0].into(), [0.0, 0.0, 1.0].into(), 4.0, 62.0).unwrap();
    let vee: &[[f64; 2]] = &[[41.0, -10.0], [1.0, -10.0], [1.0, -8.0], [5.62, 0.0], [41.0, 0.0]];
    let bevel: &[[f64; 2]] = &[[41.0, -10.0], [1.0, -10.0], [1.0, -8.0], [9.0, 0.0], [41.0, 0.0]];
    let wye: &[[f64; 2]] = &[[41.0, -10.0], [1.0, -10.0], [1.0, -5.0], [3.89, 0.0], [41.0, 0.0]];
    let ex: &[[f64; 2]] = &[[41.0, -10.0], [3.31, -10.0], [1.0, -6.0], [1.0, -4.0], [3.31, 0.0], [41.0, 0.0]];
    let kay: &[[f64; 2]] = &[[41.0, -10.0], [5.0, -10.0], [1.0, -6.0], [1.0, -4.0], [5.0, 0.0], [41.0, 0.0]];
    let plates = |shape: &str| -> (Body, Body) {
        match shape {
            "square" => (plain(-1.0), plain(1.0)),
            "v" => (plate(-1.0, vee), plate(1.0, vee)),
            "bevel" => (plain(-1.0), plate(1.0, bevel)),
            "y" => (plate(-1.0, wye), plate(1.0, wye)),
            "hy" => (plain(-1.0), plate(1.0, wye)),
            "x" => (plate(-1.0, ex), plate(1.0, ex)),
            "k" => (plain(-1.0), plate(1.0, kay)),
            // the bar in the middle of the gap through both plates, then the walls above it
            "u" => {
                let (round, walls) = (bar(0.0), block([-4.0, -4.0, -1.0], [4.0, 1.0, 61.0]));
                (cut(cut(plain(-1.0), &round), &walls), cut(cut(plain(1.0), &round), &walls))
            }
            // the bar on the right plate's end, then the wall above it: the left plate stays plain
            "j" => {
                let (round, wall) = (bar(1.0), block([1.0, -4.0, -1.0], [5.0, 1.0, 61.0]));
                (plain(-1.0), cut(cut(plain(1.0), &round), &wall))
            }
            other => panic!("no plates for the groove {other}"),
        }
    };
    let y = [0.0, 1.0, 0.0];
    let (lo, ro) = ([-30.0, 0.0, 30.0], [30.0, 0.0, 30.0]);
    let mut wrong: Vec<String> = Vec::new();
    // `volume`: the bead's, where the whole section is known (flush faces, 60 long)
    let mut check = |shape: &str, both: bool, volume: Option<f64>| {
        let name = if both { format!("{shape} from both sides") } else { shape.to_owned() };
        let (left, right) = plates(shape);
        let parts = [("left", &left), ("right", &right)];
        let groove = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove)], |s| (s.face, s.both_sides) = ("flat".into(), both));
        let read = super::groove_shape_of(&s, &parts);
        if read != Some(shape) {
            wrong.push(format!("{name}: read as {read:?}\n{}\n{}", plate_as_read("left", &left, &right), plate_as_read("right", &right, &left)));
        }
        match build_weld(&s, &parts) {
            Err(e) => wrong.push(format!("{name}: refused: {e}")),
            Ok(built) => match built.bodies.as_slice() {
                [bead] => {
                    let got = bead.volume_at(1e-9).unwrap_or(0.0);
                    if bead.shell_count() != 1 || got <= 0.0 {
                        wrong.push(format!("{name}: {} lumps, volume {got}", bead.shell_count()));
                    }
                    if let Some(whole) = volume
                        && (got - whole).abs() > 1e-3 * whole
                    {
                        wrong.push(format!("{name}: volume {got}, the whole section {whole}"));
                    }
                }
                beads => wrong.push(format!("{name}: {} beads", beads.len())),
            },
        }
    };
    for shape in crate::weld::GROOVES.iter().copied() {
        check(shape, false, None);
    }
    // the hourglass between the four bevels and the noses, and the K's between a square end and
    // two bevels: 38.48 and 36 mm2
    check("x", true, Some(38.48 * 60.0));
    check("k", true, Some(36.0 * 60.0));
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

/// A V groove with a root face between two tubes end to end, clicked on the two bevels alone:
/// the groove is read round the tubes' axis (a V, not a square butt), and the bead fills it from
/// the tubes' outside down to the bore.
#[test]
fn a_groove_between_two_tubes_is_read_round_their_axis() {
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    // the bevel's run along the axis: 30 degrees across the 6 mm over the root face
    let o = 6.0 * 30.0_f64.to_radians().tan();
    let tube = |corners: &[[f64; 2]]| -> Body {
        let n = corners.len();
        let outline: Vec<Curve> = (0..n).map(|i| l(corners[i], corners[(i + 1) % n])).collect();
        profiles::revolve_curves(&outline, [0.0; 3], [1.0, 0.0, 0.0], TAU, true, None).unwrap()
    };
    let left = tube(&[[-30.0, 40.0], [-1.0, 40.0], [-1.0, 42.0], [-1.0 - o, 48.0], [-30.0, 48.0]]);
    let right = tube(&[[1.0, 40.0], [30.0, 40.0], [30.0, 48.0], [1.0 + o, 48.0], [1.0, 42.0]]);
    let down = [0.0, 0.0, -1.0];
    let lb = left.face_hits_by_ray([-2.5, 0.0, 100.0], down).unwrap()[0];
    let rb = right.face_hits_by_ray([2.5, 0.0, 100.0], down).unwrap()[0];
    let groove = vec![face("left", lb.face, lb.point), face("right", rb.face, rb.point)];
    let s = saved("butt", &[("h", 1.0)], vec![("groove", groove)], |s| s.face = "flat".into());
    let parts = [("left", &left), ("right", &right)];
    assert_eq!(super::groove_shape_of(&s, &parts), Some("v"));
    let beads = built(&s, &parts);
    assert_eq!(beads.len(), 1);
    // Pappus: the gap between the root faces (radius 40 to 42) and the V over it (42 to 48)
    let whole = TAU * (164.0 + 540.0 + 276.0 * o);
    let volume = beads[0].volume_at(1e-9).unwrap();
    assert!((volume - whole).abs() < 1e-3 * whole, "volume {volume}, the whole groove {whole}");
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

/// An edge pick: the edge `index` of part `body`, picked at `p`.
fn edge_pick(body: &str, index: usize, p: [f64; 3]) -> WeldPick {
    WeldPick { point: None, edge: Some(p), face: None, body: Some(body.into()), index: Some(index) }
}

/// A plate (60 x 60, z 0..8) with a round hole of radius 6 through it at each x of `holes` (on
/// y 0), and the plate under it (z -5..0).
fn holed(holes: &[f64]) -> [Body; 2] {
    let mut top = block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]);
    for &x in holes {
        let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [x + a[0], 0.0, a[1]], end: [x + b[0], 0.0, b[1]] };
        let outline = [l([0.0, -1.0], [6.0, -1.0]), l([6.0, -1.0], [6.0, 9.0]), l([6.0, 9.0], [0.0, 9.0]), l([0.0, 9.0], [0.0, -1.0])];
        let hole = profiles::revolve_curves(&outline, [x, 0.0, 0.0], UP, TAU, true, None).unwrap();
        top = solidcraft_kernel::boolean(&top, &hole, BoolOp::Cut).unwrap().unwrap();
    }
    [top, block([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0])]
}

/// The flush plug weld from `picks` (all in the hole's group) on those two plates.
fn plugged(parts: &[Body; 2], picks: Vec<WeldPick>) -> Result<Vec<Body>, WeldBuildRefusal> {
    let s = saved("plug", &[("h", 1.0)], vec![("hole", picks)], |s| s.face = "flat".into());
    build_weld(&s, &[("top", &parts[0]), ("below", &parts[1])]).map(|b| b.bodies)
}

/// The one body of `weld`: its volume and the middle of its bounds along x.
fn volume_and_x(weld: &[Body]) -> (f64, f64) {
    assert_eq!(weld.len(), 1, "one body");
    let bb = weld[0].exact_bounds().unwrap();
    (weld[0].volume_at(1e-9).unwrap(), (bb.min.x + bb.max.x) / 2.0)
}

#[test]
fn a_plug_weld_builds_from_its_hole_s_rim_or_the_plate_s_face_alone() {
    let parts = holed(&[0.0]);
    let top = &parts[0];
    let wall = top.face_hits_by_ray([0.0, 0.0, 4.0], [1.0, 0.0, 0.0]).unwrap()[0];
    let (volume, _) = volume_and_x(&plugged(&parts, vec![face("top", wall.face, wall.point)]).unwrap());
    let over = [20.0, 20.0, 8.0];
    let up = face_at(top, UP, over);
    // the rim: an edge between the hole's wall and the plate's top face
    let (rim, (_, points)) = top
        .edge_faces_and_points()
        .into_iter()
        .enumerate()
        .find(|(_, (faces, _))| [wall.face, up].iter().all(|&g| faces.iter().any(|&f| f as usize == g)))
        .expect("the hole's rim");
    let on_rim = [points[0].x, points[0].y, points[0].z];
    for (what, pick) in [("the rim", edge_pick("top", rim, on_rim)), ("the plate's face", face("top", up, over))] {
        let (v, x) = volume_and_x(&plugged(&parts, vec![pick]).unwrap_or_else(|e| panic!("{what}: {e}")));
        assert!((v - volume).abs() <= 1e-9 * volume && x.abs() < 1e-6, "{what}: volume {v} against {volume}, at x {x}");
    }
}

#[test]
fn a_plug_weld_builds_from_the_faces_of_the_two_plates_in_any_order() {
    let parts = holed(&[0.0]);
    let [top, below] = &parts;
    let wall = top.face_hits_by_ray([0.0, 0.0, 4.0], [1.0, 0.0, 0.0]).unwrap()[0];
    let (volume, _) = volume_and_x(&plugged(&parts, vec![face("top", wall.face, wall.point)]).unwrap());
    // the plate with the hole, and the plate under it clicked on its face seen through the hole
    let (over, through) = ([20.0, 20.0, 8.0], [1.0, 2.0, 0.0]);
    let on_top = face("top", face_at(top, UP, over), over);
    let on_below = face("below", face_at(below, UP, through), through);
    for picks in [vec![on_top.clone(), on_below.clone()], vec![on_below, on_top]] {
        let (v, x) = volume_and_x(&plugged(&parts, picks).unwrap());
        assert!((v - volume).abs() <= 1e-9 * volume && x.abs() < 1e-6, "volume {v} against {volume}, at x {x}");
    }
}

#[test]
fn a_plate_with_several_holes_takes_the_hole_nearest_the_click() {
    let parts = holed(&[-15.0, 15.0]);
    let [top, below] = &parts;
    let up = face_at(top, UP, [0.0, 20.0, 8.0]);
    let filled = |picks: Vec<WeldPick>| volume_and_x(&plugged(&parts, picks).unwrap()).1;
    // a click on the plate's face: the hole nearest it
    for (x, hole) in [(-10.0, -15.0), (12.0, 15.0)] {
        let got = filled(vec![face("top", up, [x, 20.0, 8.0])]);
        assert!((got - hole).abs() < 1e-6, "clicked at x {x}: the hole at {got}");
    }
    // the plate under it clicked through a hole: that hole, wherever the plate's face was clicked
    let through = [15.0, 1.0, 0.0];
    let got = filled(vec![face("top", up, [-10.0, 20.0, 8.0]), face("below", face_at(below, UP, through), through)]);
    assert!((got - 15.0).abs() < 1e-6, "seen through the hole at 15: the hole at {got}");
    // a wall names its own hole
    let wall = top.face_hits_by_ray([15.0, 0.0, 4.0], [1.0, 0.0, 0.0]).unwrap()[0];
    let got = filled(vec![face("top", wall.face, wall.point)]);
    assert!((got - 15.0).abs() < 1e-6, "the wall of the hole at 15: the hole at {got}");
    // the plate's face with no point picked on it does not say which hole
    let bare = WeldPick { point: None, edge: None, face: None, body: Some("top".into()), index: Some(up) };
    let got = plugged(&parts, vec![bare]);
    assert!(matches!(got, Err(WeldBuildRefusal::Picks(_))), "{got:?}");
}

#[test]
fn an_edge_weld_s_runs_that_meet_are_one_weld_round_the_corner() {
    let (a, b) = (block([0.0, 0.0, -15.0], [3.0, 30.0, 0.0]), block([3.0, 0.0, -15.0], [6.0, 30.0, 0.0]));
    let parts = [("a", &a), ("b", &b)];
    // faces of plate a at the plates' flush ends: its top, a side, its bottom, the other side
    let across = [0.0, 1.0, 0.0];
    let ends = [(UP, [1.5, 15.0, 0.0]), (across, [1.5, 30.0, -7.5]), (UP, [1.5, 15.0, -15.0]), (across, [1.5, 0.0, -7.5])];
    let weld = |count: usize| {
        let line: Vec<WeldPick> = ends[..count].iter().map(|&(n, p)| face("a", face_at(&a, n, p), p)).collect();
        build_weld(&saved("edge", &[("w", 6.0)], vec![("line", line)], |_| ()), &parts).unwrap()
    };
    let volume = |bodies: &[Body]| bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum::<f64>();
    let top = weld(1);
    assert!(!top.notices.contains(&WeldNotice::AllAround));
    // the top and a side: one weld, the top's run, the side's (half as long) and the turn
    let two = weld(2);
    assert_eq!(two.bodies.len(), 1, "two runs that meet");
    assert!(!two.notices.contains(&WeldNotice::AllAround), "{:?}", two.notices);
    assert!(volume(&two.bodies) > 1.5 * volume(&top.bodies), "the two runs and the turn between them");
    // all four: one weld all around
    let round = weld(4);
    assert_eq!(round.bodies.len(), 1, "four runs round the plates");
    assert!(round.notices.contains(&WeldNotice::AllAround), "{:?}", round.notices);
    assert!(volume(&round.bodies) > 3.0 * volume(&top.bodies), "four runs and four turns");
}

/// Where a weld's time goes when it is previewed or placed (weld playground, T249): one weld of
/// each type on a small fixed model, built twice through [`build_weld`] (what the preview and
/// `weld.create` call), then the groove read (butt welds) and the display mesh. Printed per
/// weld: the wall times, the spans of the app's profiler and the scopes of the kernel's own.
/// Run with `--features weld-timing -- --ignored --nocapture weld_timing_probe`.
#[cfg(feature = "weld-timing")]
#[test]
#[ignore = "a timing probe: run by hand"]
fn weld_timing_probe() {
    use std::collections::BTreeMap;
    use std::time::Instant;
    type Case = (&'static str, WeldSettings, Vec<(&'static str, Body)>);
    let ms = |ns: u64| ns as f64 / 1e6;
    let ray = |b: &Body, from: [f64; 3], to: [f64; 3]| {
        let hit = b.face_hits_by_ray(from, to).unwrap()[0];
        (hit.face, hit.point)
    };
    let ring = |r0: f64, r1: f64, z0: f64, z1: f64, axis: [f64; 3]| {
        // a tube about `axis` through the origin: its section in the plane of x and the axis
        // (wound as the other tests of this file wind theirs about each axis)
        let c = if axis == UP {
            [[r0, 0.0, z0], [r1, 0.0, z0], [r1, 0.0, z1], [r0, 0.0, z1]]
        } else {
            [[z0, r0, 0.0], [z1, r0, 0.0], [z1, r1, 0.0], [z0, r1, 0.0]]
        };
        let l = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
        let outline = [l(c[0], c[1]), l(c[1], c[2]), l(c[2], c[3]), l(c[3], c[0])];
        profiles::revolve_curves(&outline, [0.0; 3], axis, TAU, true, None).unwrap()
    };
    let x = [1.0, 0.0, 0.0];
    let y = [0.0, 1.0, 0.0];
    let mut cases: Vec<Case> = Vec::new();
    // a model made here for the probe alone: one that cannot be made is left out, not the end of the run
    let risky = |name: &'static str, make: &dyn Fn() -> (WeldSettings, Vec<(&'static str, Body)>)| -> Option<Case> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)) {
            Ok((s, parts)) => Some((name, s, parts)),
            Err(_) => {
                println!("WT CASE {name}");
                println!("WT   the model for this weld could not be made");
                None
            }
        }
    };
    // fillets
    for (name, half) in [("fillet T, two parts, 40 mm, z5, both sides picked", 20.0), ("fillet T, two parts, 400 mm, z5, both sides picked", 200.0)] {
        let (web, base) = (block([-4.0, -half, 8.0], [4.0, half, 40.0]), block([-30.0, -half, 0.0], [30.0, half, 8.0]));
        let (w1, w2, b1, b2) = ([-4.0, 0.0, 20.0], [4.0, 0.0, 20.0], [-15.0, 0.0, 8.0], [15.0, 0.0, 8.0]);
        let top = face_at(&base, UP, b1);
        let line = vec![face("web", face_at(&web, x, w1), w1), face("base", top, b1), face("web", face_at(&web, x, w2), w2), face("base", top, b2)];
        let s = saved("fillet", &[("z", 5.0)], vec![("line", line)], |s| (s.face, s.size_by_leg) = ("convex".into(), true));
        cases.push((name, s, vec![("web", web), ("base", base)]));
    }
    {
        let (web, base) = (block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]));
        let (w, b) = ([4.0, 0.0, 20.0], [15.0, 0.0, 8.0]);
        let line = vec![face("web", face_at(&web, x, w), w), face("base", face_at(&base, UP, b), b)];
        let s = saved("fillet", &[("a", 3.0), ("z", 4.0)], vec![("line", line)], |s| s.face = "flat".into());
        cases.push(("fillet T, two parts, 40 mm, a3 flat, one side", s, vec![("web", web), ("base", base)]));
    }
    {
        let (web, base) = (block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]));
        let edge = WeldPick { point: None, edge: Some([4.0, 0.0, 8.0]), face: None, body: Some("web".into()), index: Some(0) };
        let s = saved("fillet", &[("a", 3.0)], vec![("line", vec![edge])], |_| ());
        cases.push(("fillet T, two parts, one click on the web's foot edge, a3", s, vec![("web", web), ("base", base)]));
    }
    cases.extend(risky("fillet in one part's inside corner, 40 mm, a3", &|| {
        let one = solidcraft_kernel::union_all(&[&block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), &block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0])]).unwrap();
        let edge = WeldPick { point: None, edge: Some([4.0, 0.0, 8.0]), face: None, body: Some("part".into()), index: Some(0) };
        let s = saved("fillet", &[("a", 3.0)], vec![("line", vec![edge])], |_| ());
        (s, vec![("part", one)])
    }));
    cases.extend(risky("fillet round a tube (d40) standing on a plate, a3", &|| {
        let (tube, plate) = (ring(16.0, 20.0, 0.0, 40.0, UP), block([-40.0, -40.0, -8.0], [40.0, 40.0, 0.0]));
        let (wall, at_wall) = ray(&tube, [100.0, 0.0, 20.0], [-1.0, 0.0, 0.0]);
        let p = [26.0, 0.0, 0.0];
        let line = vec![face("tube", wall, at_wall), face("plate", face_at(&plate, UP, p), p)];
        let s = saved("fillet", &[("a", 3.0), ("z", 4.0)], vec![("line", line)], |s| s.face = "flat".into());
        (s, vec![("tube", tube), ("plate", plate)])
    }));
    cases.extend(risky("fillet round a bar (d20) standing on a plate, a3", &|| {
        let (bar, plate) =
            (solidcraft_kernel::cylinder([0.0, 0.0, 0.0].into(), UP.into(), 10.0, 40.0).unwrap(), block([-40.0, -40.0, -8.0], [40.0, 40.0, 0.0]));
        let (wall, at_wall) = ray(&bar, [100.0, 0.0, 20.0], [-1.0, 0.0, 0.0]);
        let p = [16.0, 0.0, 0.0];
        let line = vec![face("bar", wall, at_wall), face("plate", face_at(&plate, UP, p), p)];
        let s = saved("fillet", &[("a", 3.0), ("z", 4.0)], vec![("line", line)], |s| s.face = "flat".into());
        (s, vec![("bar", bar), ("plate", plate)])
    }));
    cases.extend(risky("fillet round a sleeve's end on a tube (d48), a2", &|| {
        // a sleeve over a tube: the fillet round the sleeve's end, on the tube's curved face
        let (tube, sleeve) = (ring(20.0, 24.0, -40.0, 40.0, x), ring(24.0, 28.0, -15.0, 15.0, x));
        let end = [15.0, 26.0, 0.0];
        let (wall, at_wall) = ray(&tube, [20.0, 100.0, 0.0], [0.0, -1.0, 0.0]);
        let line = vec![face("sleeve", face_at(&sleeve, x, end), end), face("tube", wall, at_wall)];
        let s = saved("fillet", &[("a", 2.0), ("z", 3.0)], vec![("line", line)], |s| s.face = "flat".into());
        (s, vec![("tube", tube), ("sleeve", sleeve)])
    }));
    // butt welds
    {
        let (left, right) = (block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 120.0]));
        let (lw, rw, lo, ro) = ([-0.5, -4.0, 60.0], [0.5, -4.0, 60.0], [-20.0, 0.0, 60.0], [20.0, 0.0, 60.0]);
        let groove = vec![face("left", face_at(&left, x, lw), lw), face("right", face_at(&right, x, rw), rw)];
        let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| s.face = "flat".into());
        cases.push(("butt, square, 1 mm gap, 8 mm plates, 120 mm", s, vec![("left", left), ("right", right)]));
    }
    {
        let (left, right) = (block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 120.0]));
        let (lo, ro) = ([-20.0, 0.0, 60.0], [20.0, 0.0, 60.0]);
        let groove = vec![face("right", face_at(&right, y, ro), ro), face("left", face_at(&left, y, lo), lo)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove)], |s| s.face = "flat".into());
        cases.push(("butt, square, from the plates' top faces alone", s, vec![("left", left), ("right", right)]));
    }
    for (name, passes) in [("butt, V groove, 8 mm plates, 120 mm", false), ("butt, V groove, three passes shown", true)] {
        let (left, right) = vee_plates(false);
        let (lf, lp) = ray(&left, [0.0, -4.0, 60.0], [-1.0, 0.0, 0.0]);
        let (rf, rp) = ray(&right, [0.0, -4.0, 60.0], [1.0, 0.0, 0.0]);
        let (lo, ro) = ([-30.0, 0.0, 60.0], [30.0, 0.0, 60.0]);
        let groove = vec![face("left", lf, lp), face("right", rf, rp)];
        let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| {
            s.face = "flat".into();
            if passes {
                (s.passes_shown, s.passes) = (true, vec![1, 2]);
            }
        });
        cases.push((name, s, vec![("left", left), ("right", right)]));
    }
    {
        let (left, right) = (ring(40.0, 48.0, -30.0, -1.0, x), ring(40.0, 48.0, 1.0, 30.0, x));
        let (lw, rw) = ([-1.0, 44.0, 0.0], [1.0, 44.0, 0.0]);
        let (lo, lp) = ray(&left, [-15.0, 0.0, 100.0], [0.0, 0.0, -1.0]);
        let (ro, rp) = ray(&right, [15.0, 0.0, 100.0], [0.0, 0.0, -1.0]);
        let groove = vec![face("left", face_at(&left, x, lw), lw), face("right", face_at(&right, x, rw), rw)];
        let area = vec![face("left", lo, lp), face("right", ro, rp)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| s.face = "flat".into());
        cases.push(("butt round two tubes (d96, 8 mm wall), 2 mm gap", s, vec![("left", left), ("right", right)]));
    }
    // spots and seams on two lapped sheets
    let on_sheets = |weld_type: &str, process: Option<&str>, size: &[(&str, f64)], kind: &str, points: &[[f64; 3]]| {
        let [lower, upper] = sheets(false);
        let top = face_at(&upper, UP, points[0]);
        let picks = points.iter().map(|&p| face("upper", top, p)).collect();
        let under = [0.0, 0.0, 0.0];
        let area = vec![face("lower", face_at(&lower, UP, under), under)];
        let s = saved(weld_type, size, vec![(kind, picks), ("area", area)], |s| s.process = process.map(Into::into));
        (s, vec![("lower", lower), ("upper", upper)])
    };
    let seam_at = [[-10.0, 0.0, 2.5], [0.0, 0.0, 2.5], [5.0, 5.0, 2.5]];
    for (name, weld_type, process, size, kind, points) in [
        ("spot, resistance, d5, two spots", "spot", None, ("d", 5.0), "point", &[[2.0, 3.0, 2.5], [-8.0, -6.0, 2.5]][..]),
        ("spot, projection (23), d4, two", "spot", Some("23"), ("d", 4.0), "point", &[[-10.0, 0.0, 2.5], [10.0, 0.0, 2.5]][..]),
        ("spot, laser (521), d3, one", "spot", Some("521"), ("d", 3.0), "point", &[[2.0, 3.0, 2.5]][..]),
        ("seam, resistance, w5, three corners", "seam", None, ("w", 5.0), "line", &seam_at[..]),
        ("seam, laser (52), w3, three corners", "seam", Some("52"), ("w", 3.0), "line", &seam_at[..]),
    ] {
        let (s, parts) = on_sheets(weld_type, process, &[size], kind, points);
        cases.push((name, s, parts));
    }
    {
        let (skin, web) = (sheet(0.0, 1.0), block([-0.6, -15.0, -10.0], [0.6, 15.0, 0.0]));
        let (start, end, bottom) = ([0.0, -10.0, 1.0], [0.0, 10.0, 1.0], [0.0, 0.0, -10.0]);
        let top = face_at(&skin, UP, start);
        let area = vec![face("web", face_at(&web, UP, bottom), bottom)];
        let s = saved("seam", &[("w", 2.4)], vec![("line", vec![face("skin", top, start), face("skin", top, end)]), ("area", area)], |s| {
            s.process = Some("52".into());
        });
        cases.push(("stake weld, skin on a web, w2.4", s, vec![("skin", skin), ("web", web)]));
    }
    // plug, tack, edge, surfacing, stud
    {
        let hole = ring(0.0, 6.0, -1.0, 9.0, UP);
        let top = solidcraft_kernel::boolean(&block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]), &hole, BoolOp::Cut).unwrap().unwrap();
        let below = block([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]);
        let (wall, at_wall) = ray(&top, [0.0, 0.0, 4.0], x);
        let s = saved("plug", &[("h", 1.0)], vec![("hole", vec![face("top", wall, at_wall)])], |s| s.face = "convex".into());
        cases.push(("plug, round hole d12 in an 8 mm plate", s, vec![("top", top), ("below", below)]));
    }
    {
        let (plate, stem) = (block([-50.0, -30.0, -8.0], [50.0, 30.0, 0.0]), block([-50.0, -4.0, 0.0], [50.0, 4.0, 40.0]));
        let (p, q) = ([0.0, -20.0, 0.0], [0.0, -4.0, 20.0]);
        let line = vec![face("plate", face_at(&plate, UP, p), p), face("stem", face_at(&stem, y, q), q)];
        let s = saved("tack", &[("l", 10.0), ("n", 3.0)], vec![("line", line)], |s| s.tack_mode = "count".into());
        cases.push(("tack, three of 10 mm along 100 mm", s, vec![("plate", plate), ("stem", stem)]));
    }
    {
        let (a, b) = (block([0.0, 0.0, -15.0], [3.0, 30.0, 0.0]), block([3.0, 0.0, -15.0], [6.0, 30.0, 0.0]));
        let (p, q) = ([1.5, 15.0, 0.0], [4.5, 15.0, 0.0]);
        let area = vec![face("a", face_at(&a, UP, p), p), face("b", face_at(&b, UP, q), q)];
        let s = saved("edge", &[("w", 6.0)], vec![("area", area)], |_| ());
        cases.push(("edge weld, two 3 mm sheets, 30 mm", s, vec![("a", a), ("b", b)]));
    }
    {
        let plate = block([-20.0, -20.0, -8.0], [20.0, 20.0, 0.0]);
        let p = [0.0, 0.0, 0.0];
        let s = saved("surfacing", &[("t", 2.0)], vec![("area", vec![face("plate", face_at(&plate, UP, p), p)])], |_| ());
        cases.push(("surfacing, 40 x 40, t2", s, vec![("plate", plate)]));
    }
    {
        let (plate, stud) =
            (block([-15.0, -15.0, -4.0], [15.0, 15.0, 0.0]), solidcraft_kernel::cylinder([0.0, 0.0, 0.0].into(), UP.into(), 5.0, 14.0).unwrap());
        let (side, at_side) = ray(&stud, [20.0, 0.0, 7.0], [-1.0, 0.0, 0.0]);
        let p = [10.0, 10.0, 0.0];
        let picks = vec![("ring", vec![face("stud", side, at_side)]), ("point", vec![face("plate", face_at(&plate, UP, p), p)])];
        let s = saved("stud", &[("d", 10.0)], picks, |_| ());
        cases.push(("stud d10 on a plate", s, vec![("plate", plate), ("stud", stud)]));
    }

    // what the kernel's own profiler holds, by scope name: (calls, total ns, self ns)
    type Scopes = BTreeMap<String, (u64, u64, u64)>;
    let pooled = |into: &mut Scopes| {
        let mut bytes = Vec::new();
        solidcraft_kernel::write_kernel_profiles(&mut bytes).unwrap();
        for line in String::from_utf8_lossy(&bytes).lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            if v["type"] == "summary" {
                let row = into.entry(v["name"].as_str().unwrap_or("?").to_owned()).or_default();
                row.0 += v["count"].as_u64().unwrap_or(0);
                row.1 += v["total_ns"].as_u64().unwrap_or(0);
                row.2 += v["self_ns"].as_u64().unwrap_or(0);
            }
        }
    };
    let mut table = Vec::new();
    for (name, s, parts) in &cases {
        let parts: Vec<(&str, &Body)> = parts.iter().map(|(n, b)| (*n, b)).collect();
        println!("WT CASE {name}");
        let mut walls = [0.0; 2];
        let mut bodies = Vec::new();
        let mut outcomes: Vec<String> = Vec::new();
        for run in 0..2 {
            pooled(&mut Scopes::new());
            solidcraft_profile::reset();
            solidcraft_profile::set_enabled(true);
            let ((built, wall), calls) = solidcraft_kernel::profiled(|| {
                let start = Instant::now();
                let built = build_weld(s, &parts);
                (built, start.elapsed())
            });
            solidcraft_profile::set_enabled(false);
            let report = solidcraft_profile::report();
            let mut scopes = Scopes::new();
            pooled(&mut scopes);
            for call in &calls {
                for e in &call.profile.summary {
                    let row = scopes.entry(e.name.to_owned()).or_default();
                    row.0 += e.count;
                    row.1 += e.total_ns.unwrap_or(0);
                    row.2 += e.self_ns.unwrap_or(0);
                }
            }
            walls[run] = wall.as_secs_f64() * 1e3;
            let outcome = match &built {
                Ok(b) => format!("{} bodies", b.bodies.len()),
                Err(e) => format!("REFUSED: {e}"),
            };
            println!("WT   build #{} {:10.1} ms   {outcome}", run + 1, walls[run]);
            outcomes.push(outcome);
            for r in report.sorted().iter().take(14) {
                println!(
                    "WT     span   {:10.1} ms self {:10.1} ms total {:7} x  {}/{}",
                    r.self_time.as_secs_f64() * 1e3,
                    r.total.as_secs_f64() * 1e3,
                    r.count,
                    r.category,
                    r.name
                );
            }
            let mut rows: Vec<_> = scopes.into_iter().collect();
            rows.sort_by(|a, b| b.1.2.cmp(&a.1.2));
            for (scope, (count, total, own)) in rows.iter().take(16) {
                println!("WT     kernel {:10.1} ms self {:10.1} ms total {count:7} x  {scope}", ms(*own), ms(*total));
            }
            if let Ok(b) = built {
                bodies = b.bodies;
            }
        }
        let start = Instant::now();
        let shape = (s.weld_type == "butt").then(|| super::groove_shape_of(s, &parts));
        let shape_ms = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        let meshed = bodies.iter().filter(|b| b.mesh(&solidcraft_kernel::MeshTolerance::chord(0.02)).is_ok()).count();
        let mesh_ms = start.elapsed().as_secs_f64() * 1e3;
        println!("WT   groove read {shape_ms:8.1} ms {shape:?}   mesh {mesh_ms:8.1} ms ({meshed} bodies at 0.02 mm)");
        table.push(format!("WT | {name} | {:.1} | {:.1} | {shape_ms:.1} | {mesh_ms:.1} | {} |", walls[0], walls[1], outcomes.join(" / ")));
    }
    println!("WT TABLE | weld | first build ms | second build ms | groove read ms | mesh ms | result |");
    for row in table {
        println!("{row}");
    }
}

#[test]
fn a_fillet_along_a_post_s_foot_coped_onto_a_pipe_follows_the_pipe() {
    // a pipe of 10 along x; a post 8 by 12 standing on it, its foot cut to the pipe's round
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let outline = [l([-30.0, 5.0], [30.0, 5.0]), l([30.0, 5.0], [30.0, 10.0]), l([30.0, 10.0], [-30.0, 10.0]), l([-30.0, 10.0], [-30.0, 5.0])];
    let pipe = profiles::revolve_curves(&outline, [0.0; 3], [1.0, 0.0, 0.0], TAU, true, None).unwrap();
    let post = solidcraft_kernel::boolean(&block([-4.0, -6.0, 8.0], [4.0, 6.0, 30.0]), &pipe, BoolOp::Cut).unwrap().unwrap();
    // the edge of the post's +x side along the pipe: it bends with the pipe's round
    let (edge, mid) = post
        .edge_faces_and_points()
        .iter()
        .enumerate()
        .map(|(e, (_, pts))| (e, pts.iter().map(|v| [v.x, v.y, v.z]).collect::<Vec<[f64; 3]>>()))
        .find(|(_, pts)| pts.len() > 2 && pts.iter().all(|p| (p[0] - 4.0).abs() < 1e-6 && p[2] < 10.5))
        .map(|(e, pts)| (e, pts[pts.len() / 2]))
        .expect("the post's foot edge on its +x side");
    let pick = WeldPick { point: None, edge: Some(mid), face: None, body: Some("post".into()), index: Some(edge) };
    let s = saved("fillet", &[("a", 3.0)], vec![("line", vec![pick])], |s| s.face = "flat".into());
    // the contact builder itself, which says where it stops
    let edges = [crate::weld_contact::ContactEdge { part: 0, edge, on: 1 }];
    let direct = crate::weld_contact::contact_fillets(&[&post, &pipe], &edges, crate::weld_fillet::FilletSize::Throat(3.0), crate::weld_fillet::FilletFace::Flat, false, solidcraft_kernel::bead::End::Square);
    assert!(direct.is_ok(), "{:?}", direct.as_ref().err());
    let started = std::time::Instant::now();
    let weld = build_weld(&s, &[("post", &post), ("pipe", &pipe)]).unwrap();
    let took = started.elapsed();
    assert!(!weld.bodies.is_empty());
    for bead in &weld.bodies {
        // beside the post's side, along its foot, on the pipe's round (legs of 3·√2)
        let b = bead.exact_bounds().unwrap();
        assert!(b.min.x > 3.9 && b.max.x < 8.5 && b.min.y > -6.1 && b.max.y < 6.1 && b.min.z > 7.5 && b.max.z < 14.5, "{b:?}");
        assert!(bead.volume_at(1e-6).is_some_and(|v| v > 0.0));
    }
    // laid as one loft: no blend, no boolean
    assert!(took.as_secs_f64() < 5.0, "{took:?}");
}

#[test]
fn all_around_a_hollow_post_coped_onto_a_pipe_welds_its_outside_as_one_run() {
    // a pipe of 10 along x; a hollow post 8 by 12, wall 1.5, its foot cut to the pipe's round
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let outline = [l([-30.0, 5.0], [30.0, 5.0]), l([30.0, 5.0], [30.0, 10.0]), l([30.0, 10.0], [-30.0, 10.0]), l([-30.0, 10.0], [-30.0, 5.0])];
    let pipe = profiles::revolve_curves(&outline, [0.0; 3], [1.0, 0.0, 0.0], TAU, true, None).unwrap();
    let hollow = solidcraft_kernel::boolean(&block([-4.0, -6.0, 5.0], [4.0, 6.0, 30.0]), &block([-2.5, -4.5, 4.0], [2.5, 4.5, 31.0]), BoolOp::Cut).unwrap().unwrap();
    let post = solidcraft_kernel::boolean(&hollow, &pipe, BoolOp::Cut).unwrap().unwrap();
    // the foot edges on the pipe: outside (x = ±4, y = ±6) and round the bore
    let on_pipe: Vec<(usize, [f64; 3])> = post
        .edge_faces_and_points()
        .iter()
        .enumerate()
        .filter_map(|(e, (_, pts))| {
            let pts: Vec<[f64; 3]> = pts.iter().map(|v| [v.x, v.y, v.z]).collect();
            let mid = *pts.get(pts.len() / 2)?;
            pts.iter().all(|p| ((p[1] * p[1] + p[2] * p[2]).sqrt() - 10.0).abs() < 1e-6).then_some((e, mid))
        })
        .collect();
    let (edge, mid) = *on_pipe.iter().find(|(_, m)| (m[0] - 4.0).abs() < 1e-6).expect("the post's foot edge on its +x side");
    let edges: Vec<crate::weld_contact::ContactEdge> = on_pipe.iter().map(|&(edge, _)| crate::weld_contact::ContactEdge { part: 0, edge, on: 1 }).collect();
    // the contact builder fed the bore's edges too keeps the outside loop, laid whole
    let made = crate::weld_contact::contact_fillets(&[&post, &pipe], &edges, crate::weld_fillet::FilletSize::Throat(3.0), crate::weld_fillet::FilletFace::Flat, true, solidcraft_kernel::bead::End::Square).unwrap();
    assert!(made.left_out.is_empty(), "{:?}", made.left_out);
    // one run all round: each bead starts on the section the one before ends on (a corner's
    // mitre, or where a side with more sections than one loft takes is lofted in two: sections
    // are put in where the bead would dip into the pipe), round to the first
    let n = made.laid.len();
    assert!(n >= 4 && n == made.beads.len(), "{n} lofts for {} beads", made.beads.len());
    for k in 0..n {
        let (end, start) = (made.laid[k].last().expect("sections")[0], made.laid[(k + 1) % n][0][0]);
        assert!((0..3).all(|q| (end[q] - start[q]).abs() < 1e-9), "bead {k} ends at {end:?}, the next starts at {start:?}");
    }
    // the weld picked on one outside edge, all around
    let pick = WeldPick { point: None, edge: Some(mid), face: None, body: Some("post".into()), index: Some(edge) };
    let s = saved("fillet", &[("a", 3.0)], vec![("line", vec![pick])], |s| {
        s.face = "flat".into();
        s.all_around = true;
    });
    let weld = build_weld(&s, &[("post", &post), ("pipe", &pipe)]).unwrap();
    // The complete exterior loop is one deposit. Its native face splits do not create bodies.
    assert_eq!(weld.bodies.len(), 1);
    assert_eq!(weld.bodies[0].lumps().unwrap().len(), 1);
    solidcraft_kernel::check_kept(&weld.bodies[0]).unwrap();
    // nothing in the bore: the bore's middle, just over the pipe, is far from every bead
    for bead in &weld.bodies {
        let (d, _) = bead.nearest_face([0.0, 0.0, 10.3].into()).unwrap();
        assert!(d > 2.0, "a bead {d:.2} from the bore's middle");
        assert!(bead.volume_at(1e-6).is_some_and(|v| v > 0.0));
    }
}

/// A square tube's outside as a solid bar: 40 by 40 with corner radii of 6, along x from `x0` to
/// `x1`, its top flat at z 20 and 28 wide.
fn rounded_bar(x0: f64, x1: f64) -> Body {
    use std::f64::consts::FRAC_PI_2;
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [x0, a[0], a[1]], end: [x0, b[0], b[1]] };
    // a corner's quarter, counter-clockwise about +x from +y
    let arc = |c: [f64; 2], quarter: f64| Curve::Arc { center: [x0, c[0], c[1]], axis: [1.0, 0.0, 0.0], reference: [0.0, 1.0, 0.0], radius: 6.0, start: quarter * FRAC_PI_2, end: (quarter + 1.0) * FRAC_PI_2 };
    let outline = [
        l([20.0, -14.0], [20.0, 14.0]),
        arc([14.0, 14.0], 0.0),
        l([14.0, 20.0], [-14.0, 20.0]),
        arc([-14.0, 14.0], 1.0),
        l([-20.0, 14.0], [-20.0, -14.0]),
        arc([-14.0, -14.0], 2.0),
        l([-14.0, -20.0], [14.0, -20.0]),
        arc([14.0, -14.0], 3.0),
    ];
    profiles::extrude_curves(&outline, [1.0, 0.0, 0.0], x1 - x0, true).unwrap()
}

/// A round post of 38 up the z axis, its foot cut to each of `tubes` in turn ([`rounded_bar`]):
/// wider than their flat of 28, so its rim runs over the flat and on down both corner radii, to
/// z 17.3 where it is widest.
fn post_coped_onto(tubes: &[&Body]) -> Body {
    let circle = [Curve::Arc { center: [0.0, 0.0, 10.0], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 19.0, start: 0.0, end: TAU }];
    let mut post = profiles::extrude_curves(&circle, [0.0, 0.0, 1.0], 40.0, true).unwrap();
    for tube in tubes {
        post = solidcraft_kernel::boolean(&post, tube, BoolOp::Cut).expect("the post cut to a tube").expect("a post left");
    }
    post
}

/// How far `p` lies from the nearest of `bodies`.
fn off(bodies: &[&Body], p: [f64; 3]) -> f64 {
    bodies
        .iter()
        .filter_map(|body| {
            let faces: Vec<usize> = (0..body.face_count()).collect();
            body.closest_to_point(&faces, &[], p).ok().flatten().map(|c| c.distance)
        })
        .fold(f64::INFINITY, f64::min)
}

/// The fillet all around `post` (part 0) where it rests on `tubes` (parts 1 on): every edge of
/// the post that lies on them (its ends and its middle each on one of them: an edge may run on
/// from one tube onto the next), as resting on the tube under its middle, by the contact
/// builder, throat 3 and flat.
fn welded_all_around(post: &Body, tubes: &[&Body]) -> crate::weld_contact::ContactBeads {
    use crate::weld_contact::{ContactEdge, contact_fillets};
    let under = |x: f64, y: f64, z: f64| (0..tubes.len()).find(|&k| off(&tubes[k..=k], [x, y, z]) < 1e-3);
    let edges: Vec<ContactEdge> = post
        .edge_faces_and_points()
        .iter()
        .enumerate()
        .filter_map(|(edge, (_, pts))| {
            let (first, middle, last) = (pts.first()?, pts.get(pts.len() / 2)?, pts.last()?);
            under(first.x, first.y, first.z)?;
            under(last.x, last.y, last.z)?;
            under(middle.x, middle.y, middle.z).map(|k| ContactEdge { part: 0, edge, on: k + 1 })
        })
        .collect();
    let parts: Vec<&Body> = std::iter::once(post).chain(tubes.iter().copied()).collect();
    contact_fillets(&parts, &edges, crate::weld_fillet::FilletSize::Throat(3.0), crate::weld_fillet::FilletFace::Flat, true, solidcraft_kernel::bead::End::Square).unwrap()
}

/// `made` is one run all round `post`, wrapped on round the tubes' corner radii, every toe on
/// its part.
fn assert_wraps_all_round(made: &crate::weld_contact::ContactBeads, post: &Body, tubes: &[&Body]) {
    assert!(made.left_out.is_empty(), "{:?}", made.left_out);
    // one run: each bead starts on the section the one before ends on, round to the first
    let n = made.laid.len();
    assert!(n >= 2 && n == made.beads.len(), "{n} lofts for {} beads", made.beads.len());
    for k in 0..n {
        let (end, start) = (made.laid[k].last().expect("sections")[0], made.laid[(k + 1) % n][0][0]);
        assert!((0..3).all(|q| (end[q] - start[q]).abs() < 1e-9), "bead {k} ends at {end:?}, the next starts at {start:?}");
    }
    // on round both corner radii: roots down to where the rim is widest, 2.7 below the flat
    for side in [-1.0, 1.0] {
        let lowest = made.laid.iter().flatten().filter(|s| s[0][1] * side > 0.0).map(|s| s[0][2]).fold(f64::INFINITY, f64::min);
        assert!(lowest < 17.6, "the root on side {side} goes no lower than {lowest:.2}");
    }
    // no bead hangs off its parts: each section's toes lie on the tube and on the post (a toe
    // cut back along its leg lies on the leg's chord, 0.04 off a radius of 6)
    for s in made.laid.iter().flatten() {
        assert!(off(tubes, s[1]) < 0.1 && off(&[post], s[2]) < 0.1, "a toe off its part at root {:.2?}: {:.3} off the tube, {:.3} off the post", s[0], off(tubes, s[1]), off(&[post], s[2]));
    }
    for bead in &made.beads {
        assert!(bead.volume_at(1e-6).is_some_and(|v| v > 0.0));
    }
}

#[test]
fn all_around_a_round_post_on_a_square_tube_the_bead_wraps_on_round_the_corner_radii() {
    // the corner opens from 90° on the flat to 146° where the rim is widest: one bead all the way
    let tube = rounded_bar(-30.0, 30.0);
    let post = post_coped_onto(&[&tube]);
    let made = welded_all_around(&post, &[&tube]);
    assert_wraps_all_round(&made, &post, &[&tube]);
}

#[test]
fn all_around_a_round_post_a_millimetre_from_a_tube_s_end_the_bead_narrows_there_and_runs_on() {
    // the tube ends at x 20, a millimetre past the post's rim: legs of 4.24 do not fit on it
    // there, so the bead narrows to what the tube carries, its toe on the tube's end edge, and
    // goes all round with no gap
    let tube = rounded_bar(-30.0, 20.0);
    let post = post_coped_onto(&[&tube]);
    let made = welded_all_around(&post, &[&tube]);
    assert_wraps_all_round(&made, &post, &[&tube]);
    assert!(made.share > 0.1 && made.share < 0.5, "{}", made.share);
    // At the rail end only the horizontal leg is clipped. The post toe
    // must not follow it down to one millimetre.
    let near = made.laid.iter().flatten().max_by(|a, b| a[0][0].total_cmp(&b[0][0])).unwrap();
    assert!((near[1][0] - 20.0).abs() < 0.05, "rail toe {near:?}");
    assert!((near[2][2] - near[0][2] - 3.0 * std::f64::consts::SQRT_2).abs() < 0.05, "post toe {near:?}");
    // The section on the far side keeps its legs of 3·√2
    let far = made.laid.iter().flatten().filter(|s| s[0][0] < -18.0).map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1])).fold(0.0, f64::max);
    assert!((far - 3.0 * std::f64::consts::SQRT_2).abs() < 0.05, "{far}");
}

#[test]
fn all_around_a_round_post_on_two_tubes_end_to_end_the_bead_carries_on_from_one_onto_the_other() {
    // the seam between the tubes runs under the post, across its rim where it is widest: the rim's
    // edges end there or run on across it, and any edge under the post along the seam is inside
    // the contact
    let (west, east) = (rounded_bar(-30.0, 0.0), rounded_bar(0.0, 30.0));
    let post = post_coped_onto(&[&west, &east]);
    let made = welded_all_around(&post, &[&west, &east]);
    assert_wraps_all_round(&made, &post, &[&west, &east]);
    // beads on both tubes
    for side in [-1.0, 1.0] {
        assert!(made.laid.iter().flatten().any(|s| s[0][0] * side > 5.0), "no bead on the tube on side {side}");
    }
}
