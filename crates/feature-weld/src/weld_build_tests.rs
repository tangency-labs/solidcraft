//! Every weld type built from its saved settings ([`build_weld`]) between separate parts, and
//! built again on the parts turned and moved and read back from their records (T216): the weld
//! moves with its parts (see `weld_motion_tests.rs` for the check). Each weld's settings are
//! saved and read back as a [`WeldRecord`] first, so what builds is what a file holds.

use cad_geom::det::DetMath;
use std::f64::consts::TAU;

use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp};

use super::{WeldBuildRefusal, WeldNotice, build_weld};
use crate::weld::{WeldPick, WeldRecord, WeldSettings, WeldSpans};
use crate::weld_motion_tests::{UP, at, block, dir, face_at, moved_read_back, same_moved, same_moved_within, sheet, sheets, vee_plates};
use crate::weld_spot::SpotNotice;

/// A face pick: the face `index` of part `body`, picked at `p`.
fn face(body: &str, index: usize, p: [f64; 3]) -> WeldPick {
    WeldPick { point: None, edge: None, face: Some(p), body: Some(body.into()), index: Some(index), name: None, from_edges: None, source: None }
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
    let record = WeldRecord { id: 1, number: 1, label: None, settings, symbol: None, symbol_place: None };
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

/// Whether weld `s`, built from its record among `parts`, gets the all-around mark: in its settings
/// and in its symbol, made from its settings, alike.
fn marked(s: WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let symbol = s.symbol().ok();
    let mut record = WeldRecord { id: 1, number: 1, label: None, settings: s, symbol, symbol_place: None };
    super::build_record(&mut record, parts).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(record.symbol.as_ref().map(|w| w.all_round), Some(record.settings.all_around), "the symbol and the settings agree");
    record.settings.all_around
}

/// T326: a fillet that runs closed round its joint gets the all-around mark when it is built from
/// its record: round a rod standing on a plate, and round a pocket's floor along its four edges. One
/// along a web's straight foot does not, nor the one round the rod with the mark kept off.
#[test]
fn a_weld_that_runs_closed_round_its_joint_gets_the_all_around_mark() {
    let legs = |s: &mut WeldSettings| {
        s.face = "flat".into();
        s.size_by_leg = true;
    };
    let rod = solidcraft_kernel::cylinder([0.0, 0.0, 8.0].into(), UP.into(), 10.0, 30.0).unwrap();
    let plate = block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]);
    let side = rod.face_hits_by_ray([30.0, 0.0, 20.0], [-1.0, 0.0, 0.0]).unwrap()[0];
    let top = [20.0, 0.0, 8.0];
    let line = vec![face("rod", side.face, side.point), face("plate", face_at(&plate, UP, top), top)];
    let round_rod = saved("fillet", &[("z", 4.0)], vec![("line", line)], legs);
    assert!(marked(round_rod.clone(), &[("rod", &rod), ("plate", &plate)]), "round a rod");
    let kept_off = WeldSettings { all_around_kept_off: true, ..round_rod };
    assert!(!marked(kept_off, &[("rod", &rod), ("plate", &plate)]), "round a rod, kept off");

    let pocket =
        solidcraft_kernel::boolean(&block([-30.0, -30.0, 0.0], [30.0, 30.0, 20.0]), &block([-15.0, -15.0, 8.0], [15.0, 15.0, 21.0]), BoolOp::Cut)
            .unwrap()
            .unwrap();
    let floor = face_at(&pocket, UP, [0.0, 0.0, 8.0]);
    let walls = [
        ([0.0, -15.0, 14.0], [0.0, 1.0, 0.0], [0.0, -10.0, 8.0]),
        ([15.0, 0.0, 14.0], [1.0, 0.0, 0.0], [10.0, 0.0, 8.0]),
        ([0.0, 15.0, 14.0], [0.0, 1.0, 0.0], [0.0, 10.0, 8.0]),
        ([-15.0, 0.0, 14.0], [1.0, 0.0, 0.0], [-10.0, 0.0, 8.0]),
    ];
    let line: Vec<WeldPick> = walls.iter().flat_map(|&(w, n, f)| [face("box", face_at(&pocket, n, w), w), face("box", floor, f)]).collect();
    let round_floor = saved("fillet", &[("z", 4.0)], vec![("line", line)], legs);
    assert!(marked(round_floor, &[("box", &pocket)]), "round a pocket's floor");

    let web = block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]);
    let base = block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]);
    let (w, b) = ([-4.0, 0.0, 20.0], [-15.0, 0.0, 8.0]);
    let line = vec![face("web", face_at(&web, [1.0, 0.0, 0.0], w), w), face("base", face_at(&base, UP, b), b)];
    let along_foot = saved("fillet", &[("z", 4.0)], vec![("line", line)], legs);
    assert!(!marked(along_foot, &[("web", &web), ("base", &base)]), "along a web's straight foot");
}

/// T350 (Q277): a butt weld with groove `flare_bevel` and a face pick on a round bar lying on a
/// plate and one on the plate builds the flush flare-bevel on the side the bar was picked (Q275):
/// r² (1 − π/4) along the bar's 60, here and on the parts moved and read back.
#[test]
fn a_flare_bevel_groove_weld_builds_from_its_record() {
    let build = |there: bool| {
        let rod = solidcraft_kernel::cylinder([0.0, -30.0, 13.0].into(), [0.0, 1.0, 0.0].into(), 5.0, 60.0).unwrap();
        let [rod, plate] = placed([rod, block([-30.0, -40.0, 0.0], [30.0, 40.0, 8.0])], there);
        let side = rod.face_hits_by_ray(at([30.0, 0.0, 13.0], there), dir([-1.0, 0.0, 0.0], there)).unwrap()[0];
        let top = at([20.0, 0.0, 8.0], there);
        let groove = vec![face("plate", face_at(&plate, dir(UP, there), top), top), face("rod", side.face, side.point)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove)], |s| {
            s.groove = "flare_bevel".into();
            s.face = "flat".into();
        });
        let weld = build_weld(&s, &[("rod", &rod), ("plate", &plate)]).unwrap_or_else(|e| panic!("{e}"));
        assert!(weld.notices.is_empty(), "{:?}", weld.notices);
        weld.bodies
    };
    let here = build(false);
    let want = 25.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 60.0;
    let got = here[0].volume_at(1e-9).unwrap();
    assert!((got - want).abs() <= 1e-6 * want, "{got} against {want}");
    assert!(here[0].exact_bounds().unwrap().min.x > -1e-6, "the side picked, +x");
    same_moved(&here, &build(true), "flare-bevel");
}

/// CodeRabbit on #27469: a flare groove does not drop what it cannot build. With an added fillet,
/// or with a backing strip (its root and its pick), it is refused; without them it builds.
#[test]
fn a_flare_groove_weld_with_an_added_fillet_or_a_backing_strip_is_refused() {
    let rod = solidcraft_kernel::cylinder([0.0, -30.0, 13.0].into(), [0.0, 1.0, 0.0].into(), 5.0, 60.0).unwrap();
    let plate = block([-30.0, -40.0, 0.0], [30.0, 40.0, 8.0]);
    let side = rod.face_hits_by_ray([30.0, 0.0, 13.0], [-1.0, 0.0, 0.0]).unwrap()[0];
    let top = [20.0, 0.0, 8.0];
    let bottom = [0.0, 0.0, 0.0];
    let weld = |edit: &dyn Fn(&mut WeldSettings)| {
        let groove = vec![face("plate", face_at(&plate, UP, top), top), face("rod", side.face, side.point)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove)], |s| {
            s.groove = "flare_bevel".into();
            s.face = "flat".into();
            edit(s);
        });
        build_weld(&s, &[("rod", &rod), ("plate", &plate)])
    };
    assert!(weld(&|_| {}).is_ok(), "no fillet, no backing");
    assert!(weld(&|s| s.add_fillet = false).is_ok(), "the fillet left off");
    let fillet = weld(&|s| s.add_fillet = true).err();
    assert!(matches!(fillet, Some(WeldBuildRefusal::NotBuiltYet(_))), "{fillet:?}");
    let backing = weld(&|s| {
        s.root = "backing_permanent".into();
        s.picks.insert("backing".into(), vec![face("plate", face_at(&plate, [0.0, 0.0, -1.0], bottom), bottom)]);
    })
    .err();
    assert!(matches!(backing, Some(WeldBuildRefusal::NotBuiltYet(_))), "{backing:?}");
}

/// T350 (Q277, Q276): a butt weld with groove `flare_v` and a face pick on each of two round bars
/// 1 mm apart builds the flare-V on the side picked, filled to where they come nearest and closed
/// flat across the gap: 11 × 5 between their axes and their tops less two quarter discs, along
/// 60. Within the gap band it builds silent; with the user's gap band at 0.5 mm it says so.
#[test]
fn a_flare_v_groove_weld_builds_from_its_record() {
    let build = |there: bool, band: Option<f64>| {
        let rod = |x: f64| solidcraft_kernel::cylinder([x, -30.0, 13.0].into(), [0.0, 1.0, 0.0].into(), 5.0, 60.0).unwrap();
        let [a, b] = placed([rod(-5.5), rod(5.5)], there);
        let hit = |r: &Body, x: f64| r.face_hits_by_ray(at([x, 0.0, 40.0], there), dir([0.0, 0.0, -1.0], there)).unwrap()[0];
        let (ha, hb) = (hit(&a, -5.5), hit(&b, 5.5));
        let groove = vec![face("a", ha.face, ha.point), face("b", hb.face, hb.point)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove)], |s| {
            s.groove = "flare_v".into();
            s.face = "flat".into();
            if let Some(g) = band {
                s.tolerances.insert("gap".into(), g);
            }
        });
        let weld = build_weld(&s, &[("a", &a), ("b", &b)]).unwrap_or_else(|e| panic!("{e}"));
        (weld.bodies, weld.notices)
    };
    let (here, notices) = build(false, None);
    assert!(notices.is_empty(), "{notices:?}");
    let want = (55.0 - 2.0 * 25.0 * std::f64::consts::FRAC_PI_4) * 60.0;
    let got = here[0].volume_at(1e-9).unwrap();
    assert!((got - want).abs() <= 1e-6 * want, "{got} against {want}");
    let b = here[0].exact_bounds().unwrap();
    assert!((b.min.z - 13.0).abs() < 1e-6 && (b.max.z - 18.0).abs() < 1e-6, "the side picked, above: {b:?}");
    same_moved(&here, &build(true, None).0, "flare-V");
    let (_, notices) = build(false, Some(0.5));
    assert!(matches!(notices.as_slice(), [WeldNotice::Groove(n)] if n.text.contains("1.00 mm apart") && !n.warning), "{notices:?}");
}

/// T348: the fillet round an M10 stud standing on a plate, throat 3, builds from its record with
/// the parts laid out at (650, -550) as it does at the origin: flat, the volume Pappus gives;
/// convex (the Weld panel's default), the bead at the origin moved. Away from the origin it was
/// refused: "the blend could not be certified within its tolerance in the work allowed".
#[test]
fn a_fillet_round_a_stud_away_from_the_origin_builds_from_its_record() {
    let build = |[cx, cy]: [f64; 2], contour: &str| -> f64 {
        let plate = block([cx - 50.0, cy - 50.0, 0.0], [cx + 50.0, cy + 50.0, 10.0]);
        let stud = solidcraft_kernel::cylinder([cx, cy, 10.0].into(), [0.0, 0.0, 1.0].into(), 5.0, 40.0).unwrap();
        let (side, top) = ([cx + 5.0, cy, 30.0], [cx - 20.0, cy - 30.0, 10.0]);
        let on_side = stud.face_at_point(side.into()).unwrap().unwrap();
        let line = vec![face("stud", on_side, side), face("plate", face_at(&plate, UP, top), top)];
        let s = saved("fillet", &[("a", 3.0)], vec![("line", line)], |s| s.face = contour.into());
        let beads = built(&s, &[("stud", &stud), ("plate", &plate)]);
        assert_eq!(beads.len(), 1, "one bead at ({cx}, {cy})");
        beads.iter().map(|b| b.volume_at(1e-9).unwrap()).sum()
    };
    // flat: the legs' triangle swept round the stud's axis (Pappus), legs a √2; the section faces
    // are fitted to the weld's fit tolerance (2e-5 of it here, measured), so held to 1e-4
    let l = 3.0 * std::f64::consts::SQRT_2;
    let want = l * l / 2.0 * TAU * (5.0 + l / 3.0);
    for at in [[0.0, 0.0], [650.0, -550.0]] {
        let got = build(at, "flat");
        assert!((got - want).abs() <= 1e-4 * want, "flat at {at:?}: {got}, Pappus {want}");
    }
    // convex (the panel's default): the bead at the origin, moved
    let (here, there) = (build([0.0, 0.0], "convex"), build([650.0, -550.0], "convex"));
    assert!((there - here).abs() <= 1e-4 * here, "convex: at the origin {here}, at (650, -550) {there}");
}

/// #24180 W19 item 2: a fillet built over a hole under its toe names the part the hole is in, by
/// the name the weld knows it by: a hole through the base under the leg (x from -9 to -5, y from
/// -5 to 5), legs 5, the parts named "Web" and "Base".
#[test]
fn a_fillet_over_a_hole_under_its_toe_names_the_part() {
    let web = block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]);
    let base = solidcraft_kernel::boolean(&block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]), &block([-9.0, -5.0, -1.0], [-5.0, 5.0, 9.0]), BoolOp::Cut)
        .unwrap()
        .unwrap();
    let (w, b) = ([-4.0, -15.0, 20.0], [-15.0, -15.0, 8.0]);
    let line = vec![face("Web", face_at(&web, [1.0, 0.0, 0.0], w), w), face("Base", face_at(&base, UP, b), b)];
    let s = saved("fillet", &[("z", 5.0)], vec![("line", line)], |s| {
        s.face = "flat".into();
        s.size_by_leg = true;
    });
    let got = build_weld(&s, &[("Web", &web), ("Base", &base)]).unwrap();
    let told: Vec<_> = got.notices.iter().filter_map(WeldNotice::told).collect();
    let [hole] = told.as_slice() else { panic!("{:?}", got.notices) };
    assert_eq!(hole.code, "hole_under_toe");
    assert_eq!(hole.words, [("part", "Base".to_owned())]);
    assert_eq!(hole.values, [("joint", 1.0)]);
}

/// #24180 W21: a concave fillet given by its legs that takes the throat below their own is told
/// for the panel, with the throat built, the size and the band's source: legs 4.5 at 90°, concave
/// 0.5, build the throat 4.5 / sqrt 2 - 0.5 = 2.68 under 3.18; the weld's own Concavity band
/// (Q135) silences it.
#[test]
fn a_concave_fillet_short_of_its_throat_is_told_for_the_panel() {
    let web = block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]);
    let base = block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]);
    let (w, b) = ([-4.0, -15.0, 20.0], [-15.0, -15.0, 8.0]);
    let line = vec![face("Web", face_at(&web, [1.0, 0.0, 0.0], w), w), face("Base", face_at(&base, UP, b), b)];
    let s = saved("fillet", &[("z", 4.5), ("h", 0.5)], vec![("line", line)], |s| {
        s.face = "concave".into();
        s.size_by_leg = true;
    });
    let got = build_weld(&s, &[("Web", &web), ("Base", &base)]).unwrap();
    let told: Vec<_> = got.notices.iter().filter_map(WeldNotice::told).collect();
    let [short] = told.as_slice() else { panic!("{:?}", got.notices) };
    assert_eq!(short.code, "concavity_past_standard");
    let value = |name: &str| short.values.iter().find(|(n, _)| *n == name).map(|&(_, v)| v);
    assert_eq!(value("joint"), Some(1.0));
    assert!(value("throat").is_some_and(|t| (t - (4.5 / 2.0_f64.sqrt() - 0.5)).abs() < 1e-6), "{short:?}");
    assert!(value("size").is_some_and(|z| (z - 4.5 / 2.0_f64.sqrt()).abs() < 1e-6), "{short:?}");
    assert!(short.words.iter().any(|(n, w)| *n == "source" && w.contains("ISO 5817")), "{short:?}");
    // the weld's own Concavity band (Q135) of 0.6 takes in the 0.5 the dip costs: not told
    let mut own = s.clone();
    own.tolerances.insert("concavity".into(), 0.6);
    let got = build_weld(&own, &[("Web", &web), ("Base", &base)]).unwrap();
    assert!(!got.notices.iter().filter_map(WeldNotice::told).any(|t| t.code == "concavity_past_standard"), "{:?}", got.notices);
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

/// #29974: the default cap height of 1 mm is the weld's, not the designer's, and a T joint's
/// bead stands no higher: the issue's a2 fillet on a 100 × 100 × 10 base with a 100 × 10 × 50
/// web standing on it builds, the cap taken down to the largest height the joint allows and a
/// notice naming it. A cap height given as `h` is the designer's: `h` under what fits builds
/// unchanged, and no note takes one down.
#[test]
fn a_fillet_default_cap_takes_down_to_what_the_joint_lets_the_bead_stand() {
    let base = block([-50.0, -50.0, 0.0], [50.0, 50.0, 10.0]);
    let web = block([-50.0, 45.0, 10.0], [50.0, 55.0, 60.0]);
    let (t, b) = ([50.0, 45.0, 30.0], [50.0, 30.0, 10.0]);
    let line = vec![face("web", face_at(&web, [0.0, -1.0, 0.0], t), t), face("base", face_at(&base, UP, b), b)];
    let cap = |s: &WeldSettings| {
        let got = build_weld(s, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
        got.notices
            .iter()
            .filter_map(|n| match n {
                WeldNotice::CapHeight { wanted, got } => Some((*wanted, *got)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let no_h = saved("fillet", &[("a", 2.0)], vec![("line", line.clone())], |_| {});
    let notes = cap(&no_h);
    assert_eq!(notes.len(), 1, "the default cap notes its taking down: {notes:?}");
    assert_eq!(notes[0], (1.0, notes[0].1), "the default is the 1 mm of the panel");
    assert!(notes[0].1 > 0.0 && notes[0].1 < 1.0, "the cap stands at or under the joint's fit: {:?}", notes[0].1);
    let given = saved("fillet", &[("a", 2.0), ("h", 0.5)], vec![("line", line.clone())], |_| {});
    assert!(cap(&given).is_empty(), "a cap height given as h builds as given: {:?}", cap(&given));
    let flat = saved("fillet", &[("a", 2.0)], vec![("line", line)], |s| s.face = "flat".into());
    assert_eq!(built(&flat, &[("web", &web), ("base", &base)]).len(), 1, "a flat cap always builds");
    assert!(cap(&flat).is_empty(), "a flat cap takes no note");
}

/// T264: a 20 × 6 tab through a slot 0.3 wider all round, 3 mm out on top, its four sides and the
/// plate's top picked: one fillet across the clearance round the tab, its corners wrapped (the
/// legs-2.5 triangle along 52 mm and turned a quarter round each corner, 178.862 mm³).
#[test]
fn a_fillet_round_a_tab_through_a_slot_builds_one_ring_from_its_record() {
    let plate =
        solidcraft_kernel::boolean(&block([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]), &block([-10.3, -3.3, -7.0], [10.3, 3.3, 1.0]), BoolOp::Cut)
            .unwrap()
            .unwrap();
    let tab = block([-10.0, -3.0, -40.0], [10.0, 3.0, 3.0]);
    let sides = [
        ([10.0, 0.0, 1.5], [1.0, 0.0, 0.0], [15.0, 0.0, 0.0]),
        ([-10.0, 0.0, 1.5], [-1.0, 0.0, 0.0], [-15.0, 0.0, 0.0]),
        ([0.0, 3.0, 1.5], [0.0, 1.0, 0.0], [0.0, 8.0, 0.0]),
        ([0.0, -3.0, 1.5], [0.0, -1.0, 0.0], [0.0, -8.0, 0.0]),
    ];
    let line: Vec<WeldPick> =
        sides.iter().flat_map(|&(t, n, p)| [face("tab", face_at(&tab, n, t), t), face("plate", face_at(&plate, UP, p), p)]).collect();
    let s = saved("fillet", &[("z", 2.5)], vec![("line", line)], |s| {
        s.face = "flat".into();
        s.size_by_leg = true;
    });
    let bodies = built(&s, &[("tab", &tab), ("plate", &plate)]);
    assert_eq!(bodies.len(), 1);
    let v = bodies[0].volume_at(1e-9).unwrap();
    assert!((v - 178.862_461_737_446_84).abs() < 1e-4, "{v}");
    assert_eq!(bodies[0].lumps().unwrap().len(), 1);
}

/// T264: a pair of face picks across the clearance names its corner only when they are the
/// corner's two faces: one side of the tab and the plate's top builds, a second pair both on the
/// plate's top is refused rather than taken for whichever corner has that face.
#[test]
fn a_fillet_across_a_gap_refuses_a_pair_of_picks_on_one_face() {
    let plate =
        solidcraft_kernel::boolean(&block([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]), &block([-10.3, -3.3, -7.0], [10.3, 3.3, 1.0]), BoolOp::Cut)
            .unwrap()
            .unwrap();
    let tab = block([-10.0, -3.0, -40.0], [10.0, 3.0, 3.0]);
    let side = [10.0, 0.0, 1.5];
    let (p, q) = ([15.0, 0.0, 0.0], [0.0, 8.0, 0.0]);
    let good = [face("tab", face_at(&tab, [1.0, 0.0, 0.0], side), side), face("plate", face_at(&plate, UP, p), p)];
    let one_face = [face("plate", face_at(&plate, UP, p), p), face("plate", face_at(&plate, UP, q), q)];
    let parts = [("tab", &tab), ("plate", &plate)];
    let fillet = |line: Vec<WeldPick>| {
        saved("fillet", &[("z", 2.5)], vec![("line", line)], |s| {
            s.face = "flat".into();
            s.size_by_leg = true;
        })
    };
    assert!(build_weld(&fillet(good.to_vec()), &parts).is_ok());
    assert!(build_weld(&fillet(good.iter().chain(&one_face).cloned().collect()), &parts).is_err());
}

#[test]
fn an_edge_weld_round_a_flush_tab_takes_its_face_from_its_record() {
    // a 20 × 6 tab flush in a slot 0.3 wider all round; its top and the plate's picked
    let plate =
        solidcraft_kernel::boolean(&block([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]), &block([-10.3, -3.3, -7.0], [10.3, 3.3, 1.0]), BoolOp::Cut)
            .unwrap()
            .unwrap();
    let tab = block([-10.0, -3.0, -40.0], [10.0, 3.0, 0.0]);
    let (t, p) = ([0.0, 0.0, 0.0], [15.0, 0.0, 0.0]);
    let area = vec![face("tab", face_at(&tab, UP, t), t), face("plate", face_at(&plate, UP, p), p)];
    let cap = |sizes: &[(&str, f64)]| {
        let s = saved("edge", sizes, vec![("area", area.clone())], |s| s.face = "convex".into());
        let bodies = built(&s, &[("tab", &tab), ("plate", &plate)]);
        assert_eq!(bodies.len(), 1);
        bodies[0].volume_at(1e-9).unwrap()
    };
    // `c` read: sides 1 high rising 1 more stand over the cap rising 2 from nothing at its toes
    let (crowned, convex) = (cap(&[("w", 6.3), ("h", 2.0), ("c", 1.0)]), cap(&[("w", 6.3), ("h", 2.0)]));
    assert!(crowned > convex + 1.0, "{crowned} against {convex}");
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

/// T208: a butt weld between a plate 120 long and one 100 long builds from its record up to the
/// shorter plate's end (the 1 × 8 gap along 100, 800 mm³) with a note naming 100 of 120 mm, and
/// moves with its parts.
#[test]
fn a_butt_weld_past_a_plate_s_end_stops_there_with_a_note() {
    let build = |there: bool| {
        let [left, right] = placed([block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 100.0])], there);
        let (x, y) = (dir([1.0, 0.0, 0.0], there), dir([0.0, 1.0, 0.0], there));
        let (lw, rw, lo, ro) =
            (at([-0.5, -4.0, 60.0], there), at([0.5, -4.0, 60.0], there), at([-20.0, 0.0, 60.0], there), at([20.0, 0.0, 60.0], there));
        let groove = vec![face("left", face_at(&left, x, lw), lw), face("right", face_at(&right, x, rw), rw)];
        let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
        let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| s.face = "flat".into());
        build_weld(&s, &[("left", &left), ("right", &right)]).unwrap_or_else(|e| panic!("{e}"))
    };
    let here = build(false);
    let v = here.bodies[0].volume_at(1e-9).unwrap();
    assert!((v - 800.0).abs() <= 1e-6 * 800.0, "{v}");
    let notices = &here.notices;
    assert!(
        matches!(notices.as_slice(), [WeldNotice::Groove(n)] if n.text.contains("100.00 mm of the joint's 120.00 mm") && !n.warning),
        "{notices:?}"
    );
    same_moved(&here.bodies, &build(true).bodies, "butt past a plate's end");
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
    assert_eq!(built.bodies.len(), 1, "one pass");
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

/// T355: a fillet's size taken up to an edge, a face or a vertex is measured once from the face the
/// weld rises against: z the leg, a its throat, z1 and z2 the leg on each face. What does not run
/// along the joint, or lies off its faces, is refused in words.
#[test]
fn a_fillet_s_size_is_taken_up_to_an_edge_a_face_or_a_vertex() {
    use super::size_up_to;
    // a web standing on a plate that ends at x = 12; the weld right of the web, the web's face first
    let [web, base] = [block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [12.0, 20.0, 8.0])];
    let parts = [("web", &web), ("base", &base)];
    let (w, b) = ([4.0, 0.0, 20.0], [8.0, 0.0, 8.0]);
    let line = vec![face("web", face_at(&web, [1.0, 0.0, 0.0], w), w), face("base", face_at(&base, UP, b), b)];
    let s = saved("fillet", &[("z", 1.0)], vec![("line", line)], |s| (s.face, s.size_by_leg) = ("flat".into(), true));
    // the edge of `body` through `p` whose points all keep coordinate `fixed` and z
    let edge = |name: &str, body: &Body, p: [f64; 3], fixed: usize| {
        let index = body
            .edge_faces_and_points()
            .iter()
            .position(|(_, pts)| pts.len() > 1 && pts.iter().all(|q| (q.z - p[2]).abs() < 1e-9 && ([q.x, q.y][fixed] - p[fixed]).abs() < 1e-9))
            .unwrap();
        WeldPick { point: None, edge: Some(p), face: None, body: Some(name.into()), index: Some(index), name: None, from_edges: None, source: None }
    };
    let vertex =
        |p: [f64; 3]| WeldPick { point: Some(p), edge: None, face: None, body: None, index: None, name: None, from_edges: None, source: None };
    let near = |r: Result<f64, WeldBuildRefusal>, want: f64| matches!(r, Ok(v) if (v - want).abs() < 1e-9);
    let plate_edge = edge("base", &base, [12.0, 0.0, 8.0], 0);
    let plate_end = [12.0, 0.0, 4.0];
    let plate_end = face("base", face_at(&base, [1.0, 0.0, 0.0], plate_end), plate_end);
    // the plate's top right edge, its end face and its corner lie 8 from the web's face
    for target in [&plate_edge, &plate_end, &vertex([12.0, 20.0, 8.0])] {
        assert!(near(size_up_to(&s, &parts, "z", target), 8.0), "{target:?}");
        assert!(near(size_up_to(&s, &parts, "z2", target), 8.0), "{target:?}");
    }
    assert!(near(size_up_to(&s, &parts, "a", &plate_edge), 8.0 / 2f64.sqrt()));
    // up the web to its top edge: 32 above the plate, the first leg
    let web_top = edge("web", &web, [4.0, 0.0, 40.0], 0);
    assert!(near(size_up_to(&s, &parts, "z1", &web_top), 32.0));
    let refused = |key: &str, target: &WeldPick, words: &str| {
        let r = size_up_to(&s, &parts, key, target);
        assert!(matches!(&r, Err(WeldBuildRefusal::Picks(why)) if why.contains(words)), "{key} {target:?}: {r:?}");
    };
    refused("z1", &plate_edge, "other leg's face");
    // the plate's back top edge runs across the joint; a point in the air lies on neither face
    refused("z", &edge("base", &base, [0.0, 20.0, 8.0], 1), "does not run along");
    refused("z", &vertex([50.0, 0.0, 50.0]), "not on one of the joint's faces");
    refused("h", &plate_edge, "z, a, z1 or z2");
    let spot = WeldSettings { weld_type: "spot".into(), ..s.clone() };
    assert!(matches!(size_up_to(&spot, &parts, "z", &plate_edge), Err(WeldBuildRefusal::NotBuiltYet(_))));

    // a face reaches the plate (an end block standing on it, its face 6 from the web's) or does
    // not (the same block 92 above it): only the one that reaches gives a leg
    // a block wider than the plate touches it only along the middle of its edge: still on it
    for (y, z0, leg) in [(20.0, 8.0, Some(6.0)), (30.0, 8.0, Some(6.0)), (20.0, 100.0, None)] {
        let end = block([10.0, -y, z0], [14.0, y, z0 + 10.0]);
        let parts = [("web", &web), ("base", &base), ("end", &end)];
        let p = [10.0, 0.0, z0 + 5.0];
        let target = face("end", face_at(&end, [1.0, 0.0, 0.0], p), p);
        let r = size_up_to(&s, &parts, "z", &target);
        match leg {
            Some(leg) => assert!(near(r, leg), "on the plate"),
            None => assert!(matches!(&r, Err(WeldBuildRefusal::Picks(why)) if why.contains("does not reach")), "{r:?}"),
        }
    }

    // a part and an index alone are an edge, in `line` and as the target: on one tee, its right
    // inside edge the joint, the plate's top right edge 8 from the web
    let tee = solidcraft_kernel::boolean(&web, &base, BoolOp::Union).unwrap().unwrap();
    let bare = |p: [f64; 3]| WeldPick { edge: None, ..edge("tee", &tee, p, 0) };
    let s = saved("fillet", &[("z", 1.0)], vec![("line", vec![bare([4.0, 0.0, 8.0])])], |s| s.face = "flat".into());
    assert!(near(size_up_to(&s, &[("tee", &tee)], "z", &bare([12.0, 0.0, 8.0])), 8.0));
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

/// W24 wiring: a resistance spot, a projection weld and a resistance seam picked on the upper sheet's
/// top, with the lower sheet named by its underside, on sheets 0.5 apart (the upper from 2 to 3)
/// build from their records instead of being refused, and tell the gap: the lower sheet, the one
/// after the picked sheet along the weld's line, lies 0.5 from it (#24180: beyond the zone
/// tolerance the weld builds with a notice).
#[test]
fn resistance_welds_on_sheets_apart_build_and_tell_the_gap() {
    let (lower, upper) = (sheet(0.0, 1.5), sheet(2.0, 1.0));
    let parts = [("lower", &lower), ("upper", &upper)];
    let top = face_at(&upper, UP, [0.0, 0.0, 3.0]);
    let area = vec![face("lower", face_at(&lower, UP, [0.0; 3]), [0.0; 3])];
    for (weld_type, process, size, kind, points) in [
        ("spot", None, ("d", 5.0), "point", vec![[2.0, 3.0, 3.0], [-8.0, -6.0, 3.0]]),
        ("spot", Some("23"), ("d", 4.0), "point", vec![[-10.0, 0.0, 3.0], [10.0, 0.0, 3.0]]),
        ("seam", None, ("w", 5.0), "line", vec![[-10.0, 0.0, 3.0], [0.0, 0.0, 3.0], [5.0, 5.0, 3.0]]),
    ] {
        let picks = points.iter().map(|&p| face("upper", top, p)).collect();
        let s = saved(weld_type, &[size], vec![(kind, picks), ("area", area.clone())], |s| s.process = process.map(Into::into));
        let got = build_weld(&s, &parts).unwrap_or_else(|e| panic!("{weld_type} {process:?}: {e}"));
        assert!(!got.bodies.is_empty());
        let gaps: Vec<f64> = got
            .notices
            .iter()
            .filter_map(|n| match n {
                WeldNotice::FitUp { part, notice: SpotNotice::Gap { gap, .. }, .. } if part == "lower" => Some(*gap),
                // the seam's path turns a corner, told as before
                WeldNotice::Seam(_) => None,
                n => panic!("{weld_type} {process:?}: {n:?}"),
            })
            .collect();
        // one per spot or projection, one for the seam
        let want = if weld_type == "seam" { 1 } else { points.len() };
        assert_eq!(gaps.len(), want, "{weld_type} {process:?}: {:?}", got.notices);
        assert!(gaps.iter().all(|g| (g - 0.5).abs() < 1e-9), "{gaps:?}");
    }
}

/// W24 wiring review: a spot and a projection weld from one click on the upper sheet's top, no sheet
/// below named, over a bracket 3.5 below the flush pair (found by the spot's line too): the bracket
/// lies apart from the stack, so it is not one of it. Each builds on the two sheets as without
/// the bracket, a ball look included (a ball takes two sheets), and tells nothing.
#[test]
fn a_part_found_apart_under_a_one_click_spot_is_not_of_its_stack() {
    let [lower, upper] = sheets(false);
    let bracket = block([-20.0, -20.0, -6.0], [20.0, 20.0, -5.0]);
    let top = face_at(&upper, UP, [0.0, 0.0, 2.5]);
    for (process, look, size) in [(None, "marks_ball", 5.0), (None, "marks", 5.0), (Some("23"), "marks", 4.0)] {
        let points = [[2.0, 3.0, 2.5], [-8.0, -6.0, 2.5]];
        let picks = points.iter().map(|&p| face("upper", top, p)).collect();
        let s = saved("spot", &[("d", size)], vec![("point", picks)], |s| {
            s.process = process.map(Into::into);
            s.spot_look = look.into();
        });
        let with =
            build_weld(&s, &[("lower", &lower), ("upper", &upper), ("bracket", &bracket)]).unwrap_or_else(|e| panic!("{process:?} {look}: {e}"));
        assert!(with.notices.is_empty(), "{process:?} {look}: {:?}", with.notices);
        let without = built(&s, &[("lower", &lower), ("upper", &upper)]);
        assert_eq!(with.bodies.len(), without.len(), "{process:?} {look}");
        for (a, b) in with.bodies.iter().zip(&without) {
            let (va, vb) = (a.volume_at(1e-9).unwrap(), b.volume_at(1e-9).unwrap());
            assert!((va - vb).abs() <= 1e-6 * vb, "{process:?} {look}: {va} against {vb}");
        }
    }
}

/// W24 wiring review: a spot under an upper sheet tilted 5° about y through the spot (touching
/// it there), picked on the lower sheet's underside, is built exactly on the faces (the curved
/// site's bodies, the pin cut by the tilted face) and tells both of the upper sheet's faces
/// tilted by 5°.
#[test]
fn a_spot_under_a_tilted_sheet_touching_it_is_exact_and_tells_the_tilt() {
    let lower = sheet(0.0, 1.5);
    let tilted = solidcraft_kernel::transform_matrix(
        &sheet(1.5, 1.0),
        solidcraft_kernel::affine::rotation([0.0, 0.0, 1.5], [0.0, 1.0, 0.0], 5f64.to_radians()).unwrap(),
    )
    .unwrap();
    let under = face_at(&lower, [0.0, 0.0, -1.0], [0.0; 3]);
    let s =
        saved("spot", &[("d", 5.0)], vec![("point", vec![face("lower", under, [0.0; 3])]), ("area", vec![face("upper", 0, [0.0, 0.0, 1.5])])], |s| {
            s.spot_look = "marks_pin".into()
        });
    let got = build_weld(&s, &[("lower", &lower), ("upper", &tilted)]).unwrap();
    assert_eq!(got.notices.len(), 2, "{:?}", got.notices);
    for n in &got.notices {
        let WeldNotice::FitUp { part, notice: SpotNotice::Tilted { angle, .. }, .. } = n else {
            panic!("{n:?}");
        };
        assert!(part == "upper" && (angle - 5f64.to_radians()).abs() < 1e-9, "{n:?}");
    }
    let site = crate::weld_spot::spot_site_curved(&[&lower, &tilted], 0, under, [0.0; 3], 5.0).unwrap();
    let style = crate::weld_spot::SpotLook::MarksThinPin.style().within(5.0, site.room);
    let want = crate::weld_spot::spot_weld_on(&[&lower, &tilted], &site, 5.0, style).unwrap();
    assert_eq!(got.bodies.len(), want.len());
    for (a, b) in got.bodies.iter().zip(&want) {
        let (va, vb) = (a.volume_at(1e-9).unwrap(), b.body.volume_at(1e-9).unwrap());
        assert!((va - vb).abs() <= 1e-6 * vb, "{va} against {vb}");
    }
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

/// T353: a resistance seam's nugget is saved with it: `marks_ball` adds the nugget to the six
/// marks, `ball` draws it alone, and its depth follows `nugget_depth` (a deeper nugget is larger).
#[test]
fn a_resistance_seam_s_nugget_builds_from_its_record() {
    let [lower, upper] = sheets(false);
    let parts = [("lower", &lower), ("upper", &upper)];
    let top = face_at(&upper, UP, SEAM[0]);
    let build = |look: &str, depth: Option<f64>| {
        let picks = SEAM.iter().map(|&p| face("upper", top, p)).collect();
        let area = vec![face("lower", face_at(&lower, UP, [0.0; 3]), [0.0; 3])];
        let s = saved("seam", &[("w", 5.0)], vec![("line", picks), ("area", area)], |s| {
            s.spot_look = look.into();
            s.nugget_depth = depth;
        });
        built(&s, &parts)
    };
    assert_eq!(build("marks", None).len(), 6);
    assert_eq!(build("marks_ball", None).len(), 7);
    let (half, deeper) = (build("ball", None), build("ball", Some(0.8)));
    let ([half], [deeper]) = (&half[..], &deeper[..]) else { panic!("the nugget alone is one body") };
    let volume = |b: &Body| b.volume_at(1e-9).unwrap();
    assert!(volume(deeper) > volume(half), "{} <= {}", volume(deeper), volume(half));
}

/// T343: a resistance seam picked along the outside of two lapped cylinder shells builds from its
/// record on the curved faces: three mark zones on each outer face.
#[test]
fn a_resistance_seam_on_curved_sheets_builds_from_its_record() {
    let shell = |ri: f64, ro: f64| {
        let l = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
        let p = [
            l([ri, 0.0, -15.0], [ro, 0.0, -15.0]),
            l([ro, 0.0, -15.0], [ro, 0.0, 15.0]),
            l([ro, 0.0, 15.0], [ri, 0.0, 15.0]),
            l([ri, 0.0, 15.0], [ri, 0.0, -15.0]),
        ];
        profiles::revolve_curves(&p, [0.0; 3], UP, 1.0, true, None).unwrap()
    };
    let (lower, upper) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let on = |r: f64, z: f64| [r * 0.5f64.det_cos(), r * 0.5f64.det_sin(), z];
    let hit = |b: &Body, p: [f64; 3]| {
        let out = on(1.0, 0.0);
        b.face_hits_by_ray([p[0] + 5.0 * out[0], p[1] + 5.0 * out[1], p[2]], out.map(|v| -v)).unwrap()[0].face
    };
    let top = hit(&upper, on(52.5, 0.0));
    let picks = [on(52.5, -10.0), on(52.5, 10.0)].iter().map(|&p| face("upper", top, p)).collect();
    let area = vec![face("lower", hit(&lower, on(51.5, 0.0)), on(51.5, 0.0))];
    let s = saved("seam", &[("w", 5.0)], vec![("line", picks), ("area", area)], |_| {});
    assert_eq!(built(&s, &[("lower", &lower), ("upper", &upper)]).len(), 6);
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

/// T344: an edge weld's saved face size, ends and side reach the build: a convex cap `h` high, a
/// concave face on both sides (the joint's own ends at z 0 and the plates' far ends at z -15), and
/// a rounded end, which keeps the cap within the path.
#[test]
fn an_edge_weld_takes_its_face_size_ends_and_sides_from_its_record() {
    let [a, b] = [block([0.0, 0.0, -15.0], [3.0, 30.0, 0.0]), block([3.0, 0.0, -15.0], [6.0, 30.0, 0.0])];
    let (p, q) = ([1.5, 15.0, 0.0], [4.5, 15.0, 0.0]);
    let area = || vec![face("a", face_at(&a, UP, p), p), face("b", face_at(&b, UP, q), q)];
    let parts = [("a", &a), ("b", &b)];
    let volume = |b: &Body| b.volume_at(1e-9).unwrap();
    // a circular segment 6 wide and h high, 30 long
    let segment = |h: f64| {
        let r = (9.0 + h * h) / (2.0 * h);
        let th = 2.0 * (3.0 / r).det_asin();
        r * r / 2.0 * (th - th.det_sin()) * 30.0
    };
    let convex = built(&saved("edge", &[("w", 6.0), ("h", 1.0)], vec![("area", area())], |s| s.face = "convex".into()), &parts);
    assert_eq!(convex.len(), 1);
    assert!((volume(&convex[0]) - segment(1.0)).abs() < 1e-6 * segment(1.0), "convex h 1: {}", volume(&convex[0]));
    let both = built(
        &saved("edge", &[("w", 6.0), ("h", 0.5)], vec![("area", area())], |s| {
            s.face = "concave".into();
            s.both_sides = true;
        }),
        &parts,
    );
    assert_eq!(both.len(), 2, "one weld on each side");
    // concave `h` 0.5 with no `c`: a 0.5 dip below toes 0.7 high, the 0.2 mark in the middle (as
    // before `c`)
    let want = (6.0 * 0.7 - segment(0.5) / 30.0) * 30.0;
    for (body, (lo, hi)) in both.iter().zip([(0.0, 0.7), (-15.7, -15.0)]) {
        let bb = body.exact_bounds().unwrap();
        assert!((bb.min.z - lo).abs() < 1e-6 && (bb.max.z - hi).abs() < 1e-6, "{bb:?}");
        assert!((volume(body) - want).abs() < 1e-6 * want, "concave: {} against {want}", volume(body));
    }
    // `h` the face's highest point, `c` its bulge: sides 1 high, rising 1 more
    let crowned = built(&saved("edge", &[("w", 6.0), ("h", 2.0), ("c", 1.0)], vec![("area", area())], |s| s.face = "convex".into()), &parts);
    let want = 6.0 * 30.0 + segment(1.0);
    assert!((volume(&crowned[0]) - want).abs() < 1e-6 * want, "convex h 2 c 1: {}", volume(&crowned[0]));
    let other = built(&saved("edge", &[("w", 6.0)], vec![("area", area())], |s| s.side = "other".into()), &parts);
    assert!(other.len() == 1 && other[0].exact_bounds().unwrap().max.z < -15.0 + 1e-6, "the other side only");
    let rounded = built(&saved("edge", &[("w", 6.0)], vec![("area", area())], |s| s.ends = "rounded".into()), &parts);
    let bb = rounded[0].exact_bounds().unwrap();
    assert!(bb.min.y > -1e-6 && bb.max.y < 30.0 + 1e-6 && volume(&rounded[0]) < segment(1.5), "rounded ends within the path: {bb:?}");
    // a width narrower than the stack: the cap on the joint; wider: the stack
    let narrow = built(&saved("edge", &[("w", 2.0)], vec![("area", area())], |_| ()), &parts);
    let bb = narrow[0].exact_bounds().unwrap();
    assert!((bb.min.x - 2.0).abs() < 1e-6 && (bb.max.x - 4.0).abs() < 1e-6, "w 2 on the joint: {bb:?}");
    let wide = built(&saved("edge", &[("w", 10.0)], vec![("area", area())], |_| ()), &parts);
    let bb = wide[0].exact_bounds().unwrap();
    assert!(bb.min.x.abs() < 1e-6 && (bb.max.x - 6.0).abs() < 1e-6, "w 10 spans the stack: {bb:?}");
}

/// #28084: an edge weld with no `w` (the panel's empty width, and older designs once their hidden
/// 6 mm is dropped) spans the whole stack, here 10 wide, with no notice.
#[test]
fn an_edge_weld_with_no_width_spans_the_whole_stack() {
    let [a, b] = [block([0.0, 0.0, -15.0], [5.0, 30.0, 0.0]), block([5.0, 0.0, -15.0], [10.0, 30.0, 0.0])];
    let (p, q) = ([2.5, 15.0, 0.0], [7.5, 15.0, 0.0]);
    let area = vec![face("a", face_at(&a, UP, p), p), face("b", face_at(&b, UP, q), q)];
    let s = saved("edge", &[], vec![("area", area)], |_| ());
    let built = build_weld(&s, &[("a", &a), ("b", &b)]).unwrap();
    assert!(built.notices.is_empty(), "{:?}", built.notices);
    let [cap] = &built.bodies[..] else { panic!("one cap: {}", built.bodies.len()) };
    let bb = cap.exact_bounds().unwrap();
    assert!(bb.min.x.abs() < 1e-6 && (bb.max.x - 10.0).abs() < 1e-6, "the whole 10 mm stack: {bb:?}");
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
    // a spot wider than the sheets hold: the spot's own refusal
    let s = saved(
        "spot",
        &[("d", 500.0)],
        vec![("point", vec![face("upper", top, [0.0, 0.0, 2.5])]), ("area", vec![face("lower", 0, [0.0, 0.0, 0.0])])],
        |_| (),
    );
    assert!(matches!(build_weld(&s, &parts), Err(WeldBuildRefusal::Spot(_))));
}

/// The settings of a fillet with legs of 5 along the web's side at x = -4 standing on the base,
/// with `spans`: picked as two faces of `web` and `base` (two names for one part when they are
/// one), its joint the web's foot, 40 long along y.
fn intermittent(web: &Body, base: &Body, names: [&str; 2], spans: WeldSpans, there: bool) -> WeldSettings {
    let (w, b) = (at([-4.0, 0.0, 20.0], there), at([-15.0, 0.0, 8.0], there));
    let line = vec![face(names[0], face_at(web, dir([1.0, 0.0, 0.0], there), w), w), face(names[1], face_at(base, dir(UP, there), b), b)];
    saved("fillet", &[("z", 5.0)], vec![("line", line)], |s| {
        (s.face, s.size_by_leg, s.spans) = ("flat".into(), true, Some(spans));
    })
}

/// The web and base of [`intermittent`], here or turned, moved and read back.
fn web_on_base(there: bool) -> [Body; 2] {
    placed([block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0])], there)
}

/// T345: an intermittent fillet between two parts builds from its record, its lengths from the
/// joint's start: 2 lengths of 10 at a pitch of 25 along the 40 foot are 20 of its triangle of
/// 12.5 (legs 5); turned, moved and read back, the weld moves with the parts.
#[test]
fn an_intermittent_fillet_between_two_parts_builds_from_its_record() {
    let build = |there: bool| {
        let [web, base] = web_on_base(there);
        let s = intermittent(&web, &base, ["web", "base"], WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 }, there);
        let built = build_weld(&s, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
        assert!(built.notices.is_empty(), "{:?}", built.notices);
        built.bodies
    };
    let here = build(false);
    let volume: f64 = here.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
    assert!((volume - 12.5 * 20.0).abs() < 1e-6, "{volume}");
    same_moved(&here, &build(true), "intermittent fillet");
}

/// T345: an intermittent fillet on one part (the web and base joined) builds from its record as
/// between two; lengths past the joint's end are cut there, with a notice: 3 lengths of 10 at a
/// pitch of 20 along 40 build two (the third would start at the end).
#[test]
fn an_intermittent_fillet_on_one_part_builds_and_its_lengths_stop_at_the_joint_s_end() {
    let [web, base] = web_on_base(false);
    let part = solidcraft_kernel::boolean(&web, &base, BoolOp::Union).unwrap().unwrap();
    let s = intermittent(&part, &part, ["part", "part"], WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 }, false);
    let built = build_weld(&s, &[("part", &part)]).unwrap_or_else(|e| panic!("{e}"));
    let volume: f64 = built.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
    assert!((volume - 12.5 * 20.0).abs() < 1e-6, "one part: {volume}");
    assert!(built.notices.is_empty(), "{:?}", built.notices);

    let s = intermittent(&web, &base, ["web", "base"], WeldSpans { count: 3, length_mm: 10.0, pitch_mm: 20.0 }, false);
    let built = build_weld(&s, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
    let volume: f64 = built.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
    assert!((volume - 12.5 * 20.0).abs() < 1e-6, "past the end: {volume}");
    assert!(
        matches!(
            built.notices.as_slice(),
            [WeldNotice::Fillet(crate::weld_fillet::FilletNotice::RowPastJoint { built: 2, saved: 3, length, .. })] if (length - 40.0).abs() < 1e-6
        ),
        "{:?}",
        built.notices
    );
}

/// T345: the first time an intermittent fillet builds from its record it saves where its lengths
/// start, a `start` pick: a face at one end of the joint (the web's foot, at y = -20 or 20) that
/// does not reach the other. Built again, the record keeps it; on the parts turned, moved and read
/// back, with that start moved along, the record keeps it too and the weld is the one here moved.
#[test]
fn an_intermittent_fillet_saves_where_its_lengths_start_and_keeps_it_when_the_parts_move() {
    let spans = WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 };
    let record = |settings: WeldSettings| WeldRecord { id: 1, number: 1, label: None, settings, symbol: None, symbol_place: None };
    let [web, base] = web_on_base(false);
    let mut here = record(intermittent(&web, &base, ["web", "base"], spans.clone(), false));
    let first = super::build_record(&mut here, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
    let start = here.settings.picks.get("start").cloned().unwrap_or_else(|| panic!("no start saved: {:?}", here.settings.picks));
    let [pick] = start.as_slice() else { panic!("one start: {start:?}") };
    let p = pick.face.unwrap_or_else(|| panic!("a face pick: {pick:?}"));
    assert!((p[0] + 4.0).abs() < 1e-6 && (p[1].abs() - 20.0).abs() < 1e-6 && (p[2] - 8.0).abs() < 1e-6, "at an end of the foot: {p:?}");
    super::build_record(&mut here, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(here.settings.picks.get("start"), Some(&start), "built again");

    let [web2, base2] = web_on_base(true);
    let (name, end) = (pick.body.clone().unwrap_or_default(), at(p, true));
    let part = if name == "web" { &web2 } else { &base2 };
    let moved = face(&name, face_at(part, dir([0.0, p[1].signum(), 0.0], true), end), end);
    let mut there = record(intermittent(&web2, &base2, ["web", "base"], spans, true));
    there.settings.picks.insert("start".into(), vec![moved.clone()]);
    let built = super::build_record(&mut there, &[("web", &web2), ("base", &base2)]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(there.settings.picks.get("start"), Some(&vec![moved]), "moved");
    same_moved(&first.bodies, &built.bodies, "intermittent fillet from its saved start");
}

/// T345: a start saved at the other end of the joint lays the lengths from there: 2 lengths of 10
/// at a pitch of 25 along the web's 40 foot (y from -20 to 20) cover y -20 to 15 from the end at
/// y = -20, and -15 to 20 from the end at y = 20.
#[test]
fn an_intermittent_fillet_s_lengths_start_at_the_end_its_saved_start_touches() {
    let [web, base] = web_on_base(false);
    let reach = |end: f64| -> [f64; 2] {
        let p = [0.0, end, 20.0];
        let mut s = intermittent(&web, &base, ["web", "base"], WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 }, false);
        s.picks.insert("start".into(), vec![face("web", face_at(&web, [0.0, end.signum(), 0.0], p), p)]);
        let built = build_weld(&s, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
        built
            .bodies
            .iter()
            .map(|b| b.exact_bounds().unwrap())
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], b| [lo.min(b.min.y), hi.max(b.max.y)])
    };
    for (end, want) in [(-20.0, [-20.0, 15.0]), (20.0, [-15.0, 20.0])] {
        let got = reach(end);
        assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "from y = {end}: {got:?}, not {want:?}");
    }
}

/// T345, #24180 W22: intermittent lengths on a fillet along two edges (both sides of the web) are
/// refused unless the weld is on both sides, naming the fix. On both sides each joint gets its own
/// row of 2 lengths of 10 at a pitch of 25 along the 40 foot, from the same end: chain, the
/// lengths opposite each other (20 of each triangle of 12.5); staggered, the second side's half a
/// pitch on, its second length cut at the joint's end (12.5 of it), with that side's notice.
#[test]
fn an_intermittent_fillet_on_both_sides_of_a_web_builds_chain_or_staggered() {
    let [web, base] = web_on_base(false);
    let (w1, w2, b1, b2) = ([-4.0, 0.0, 20.0], [4.0, 0.0, 20.0], [-15.0, 0.0, 8.0], [15.0, 0.0, 8.0]);
    let x = [1.0, 0.0, 0.0];
    let top = face_at(&base, UP, b1);
    let line = vec![face("web", face_at(&web, x, w1), w1), face("base", top, b1), face("web", face_at(&web, x, w2), w2), face("base", top, b2)];
    let settings = |both: bool, staggered: bool| {
        saved("fillet", &[("z", 5.0)], vec![("line", line.clone())], |s| {
            (s.face, s.spans) = ("flat".into(), Some(WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 }));
            (s.both_sides, s.staggered) = (both, staggered);
        })
    };
    let got = build_weld(&settings(false, false), &[("web", &web), ("base", &base)]).map(|_| ());
    assert!(matches!(got, Err(WeldBuildRefusal::Fillet(crate::weld_fillet::FilletRefusal::RowOnSeveralEdges { edges: 2 }))), "{got:?}");
    // each side's volume and the y its lengths reach from and to
    let sides = |staggered: bool| {
        let built =
            build_weld(&settings(true, staggered), &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("staggered {staggered}: {e}"));
        let reach: Vec<[f64; 3]> = built
            .bodies
            .iter()
            .map(|b| {
                let bounds = b.exact_bounds().unwrap();
                [b.volume_at(1e-9).unwrap(), bounds.min.y, bounds.max.y]
            })
            .collect();
        (reach, built.notices)
    };
    let (chain, notices) = sides(false);
    assert!(notices.is_empty(), "{notices:?}");
    let [one, two] = chain.as_slice() else { panic!("a body on each side: {chain:?}") };
    for side in [one, two] {
        assert!((side[0] - 12.5 * 20.0).abs() < 1e-6, "chain: {chain:?}");
    }
    assert!((one[1] - two[1]).abs() < 1e-6 && (one[2] - two[2]).abs() < 1e-6, "chain lengths opposite each other: {chain:?}");
    assert!((one[2] - one[1] - 35.0).abs() < 1e-6, "chain from one end: {chain:?}");

    let (staggered, notices) = sides(true);
    let [one, two] = staggered.as_slice() else { panic!("a body on each side: {staggered:?}") };
    assert!((one[0] - 12.5 * 20.0).abs() < 1e-6 && (two[0] - 12.5 * 12.5).abs() < 1e-6, "staggered: {staggered:?}");
    // the second side runs from half a pitch past the first's start to the joint's far end
    assert!((two[2] - two[1] - 27.5).abs() < 1e-6, "staggered half a pitch on: {staggered:?}");
    assert!(
        matches!(notices.as_slice(), [WeldNotice::Fillet(crate::weld_fillet::FilletNotice::RowPastJoint { joint: 2, built: 2, saved: 2, .. })]),
        "{notices:?}"
    );
    // a pitch of 100 on the 40 foot: the staggered side's half pitch, 50, is past the joint's end;
    // refused, never welded whole
    let far = saved("fillet", &[("z", 5.0)], vec![("line", line.clone())], |s| {
        (s.face, s.spans) = ("flat".into(), Some(WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 100.0 }));
        (s.both_sides, s.staggered) = (true, true);
    });
    let got = build_weld(&far, &[("web", &web), ("base", &base)]).map(|b| b.bodies.len());
    assert!(got.as_ref().is_err_and(|e| e.to_string().contains("past the joint's end")), "{got:?}");
}

/// The settings of a fillet with legs of 5 between the left face of `web` (x = -4) and the top of
/// `base` (z = 8), picked at y = `y`, with `spans`.
fn web_and_base_at(web: &Body, base: &Body, y: f64, spans: WeldSpans) -> WeldSettings {
    let (w, b) = ([-4.0, y, 20.0], [-15.0, y, 8.0]);
    let line = vec![face("web", face_at(web, [1.0, 0.0, 0.0], w), w), face("base", face_at(base, UP, b), b)];
    saved("fillet", &[("z", 5.0)], vec![("line", line)], |s| {
        (s.face, s.size_by_leg, s.spans) = ("flat".into(), true, Some(spans));
    })
}

/// T345 (#27563 review): a web longer than the base under it (y from -100 to 40 on a base from 0
/// to 40) lays its lengths along the joint the parts meet along, 40 long, not along the web's
/// whole foot: 2 lengths of 10 at a pitch of 25 are 20 of its triangle of 12.5 (legs 5).
#[test]
fn an_intermittent_fillet_on_a_web_longer_than_its_base_lies_along_the_joint() {
    let (web, base) = (block([-4.0, -100.0, 8.0], [4.0, 40.0, 40.0]), block([-30.0, 0.0, 0.0], [30.0, 40.0, 8.0]));
    let s = web_and_base_at(&web, &base, 20.0, WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 });
    let built = build_weld(&s, &[("web", &web), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
    let volume: f64 = built.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
    assert!((volume - 12.5 * 20.0).abs() < 1e-6, "{volume}");
    let reach = built
        .bodies
        .iter()
        .map(|b| b.exact_bounds().unwrap())
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], b| [lo.min(b.min.y), hi.max(b.max.y)]);
    assert!(reach[0] >= -1e-6 && reach[1] <= 40.0 + 1e-6, "on the base: {reach:?}");
}

/// T345 (#27563 review): a web standing over an opening in its base (y from 65 to 85 under a foot
/// from 0 to 100) meets it along two stretches; intermittent lengths there are refused for now,
/// not laid out on both by the first stretch's length.
#[test]
fn an_intermittent_fillet_over_an_opening_in_its_base_is_refused_for_now() {
    let web = block([-4.0, 0.0, 8.0], [4.0, 100.0, 40.0]);
    let base = solidcraft_kernel::boolean(&block([-30.0, 0.0, 0.0], [30.0, 100.0, 8.0]), &block([-10.0, 65.0, -1.0], [10.0, 85.0, 9.0]), BoolOp::Cut)
        .unwrap()
        .unwrap();
    let s = web_and_base_at(&web, &base, 30.0, WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 });
    let got = build_weld(&s, &[("web", &web), ("base", &base)]).map(|_| ());
    assert!(matches!(got, Err(WeldBuildRefusal::Fillet(crate::weld_fillet::FilletRefusal::RowOnSeveralJoints { joints: 2 }))), "{got:?}");
}

/// T345: a weld type that builds no intermittent lengths yet builds whole from a record that saves
/// them, with a notice: a butt weld (built apart) and surfacing (built by the shared path).
#[test]
fn intermittent_lengths_on_a_weld_that_builds_none_are_a_notice() {
    let spans = Some(WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 30.0 });
    let [lower, upper] = sheets(false);
    let s = saved("surfacing", &[("t", 2.0)], vec![("area", vec![face("upper", face_at(&upper, UP, [0.0, 0.0, 2.5]), [0.0, 0.0, 2.5])])], |s| {
        s.spans = spans.clone();
    });
    let built = build_weld(&s, &[("lower", &lower), ("upper", &upper)]).unwrap();
    assert!(!built.bodies.is_empty());
    assert_eq!(built.notices, vec![WeldNotice::SpansNotShown], "surfacing");

    let [left, right] = [block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 120.0])];
    let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let (lw, rw, lo, ro) = ([-0.5, -4.0, 60.0], [0.5, -4.0, 60.0], [-20.0, 0.0, 60.0], [20.0, 0.0, 60.0]);
    let groove = vec![face("left", face_at(&left, x, lw), lw), face("right", face_at(&right, x, rw), rw)];
    let area = vec![face("left", face_at(&left, y, lo), lo), face("right", face_at(&right, y, ro), ro)];
    let s = saved("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| (s.face, s.spans) = ("flat".into(), spans.clone()));
    let built = build_weld(&s, &[("left", &left), ("right", &right)]).unwrap();
    assert!(!built.bodies.is_empty());
    assert!(built.notices.contains(&WeldNotice::SpansNotShown), "butt: {:?}", built.notices);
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

#[test]
fn a_plug_weld_from_its_wall_alone_takes_the_part_down_its_hole_not_the_part_nearest_its_rim() {
    let hole = block([-10.0, -3.0, -1.0], [10.0, 3.0, 9.0]);
    let top = solidcraft_kernel::boolean(&block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]), &hole, BoolOp::Cut).unwrap().unwrap();
    // the part below 1.5 mm under the hole; a part on the top face 0.5 mm beside the hole's rim
    let below = block([-30.0, -30.0, -6.5], [30.0, 30.0, -1.5]);
    let beside = block([10.5, -10.0, 8.0], [20.0, 10.0, 12.0]);
    let wall = top.face_hits_by_ray([0.0, 0.0, 4.0], [0.0, 1.0, 0.0]).unwrap()[0];
    let s = saved("plug", &[("h", 1.0)], vec![("hole", vec![face("top", wall.face, wall.point)])], |s| s.face = "flat".into());
    let built = build_weld(&s, &[("top", &top), ("beside", &beside), ("below", &below)]).unwrap();
    assert_eq!(built.bodies.len(), 1);
    assert!(matches!(built.notices[..], [WeldNotice::PlugGap { gap }] if (gap - 1.5).abs() < 1e-6), "{:?}", built.notices);
}

/// T353: a resistance seam on two lapped sheets, built from its record with no process picked,
/// is marked on both outer faces: the upper sheet's top and the lower sheet's underside.
#[test]
fn a_resistance_seam_is_marked_on_both_outer_faces() {
    use solidcraft_kernel::PointClass;
    let bodies = on_sheets("seam", None, &[("w", 5.0)], "line", &SEAM, false);
    // the marks are 0.006 w = 0.03 thick; probe half that off each outer face, under the path
    for (p, what) in [([-5.0, 0.0, 2.5 + 0.015], "on the top"), ([-5.0, 0.0, -0.015], "under the lower sheet")] {
        let hit = bodies.iter().any(|b| b.classify_point(p.into()).unwrap() == PointClass::Inside);
        assert!(hit, "no seam mark {what} at {p:?}");
    }
}

/// W83: the builder's words — [`WeldNotice`]'s Display is the one source of what a weld's builder
/// had to say: `weld.status` reports them, the Weld panel's notices section shows them. Every
/// family's wording is pinned here: sizes in mm to two decimals, angles in degrees, a seam's corner
/// turned from radians.
#[test]
fn notices_say_what_they_build_with_in_the_builders_words() {
    let said = |n: &WeldNotice| n.to_string();
    // a fillet outside its standard's band: the real faces, the band, the source
    let want = "the faces of joint 2 meet at 120.0°, outside the 60 to 100° ISO 5817 gives for a fillet weld: the bead builds on the real faces all the same";
    assert_eq!(
        said(&WeldNotice::Fillet(crate::weld_fillet::FilletNotice::AngleOutsideStandard {
            joint: 2,
            degrees: 120.0,
            band: [60.0, 100.0],
            source: "ISO 5817",
            zone: None
        })),
        want
    );
    // round a tube on a tube: the zone the angle lies in, and where the bead stops
    use crate::weld_fillet::{FilletNotice, TubeZone};
    assert_eq!(
        said(&WeldNotice::Fillet(FilletNotice::AngleOutsideStandard {
            joint: 2,
            degrees: 130.0,
            band: [60.0, 120.0],
            source: "ISO 5817",
            zone: Some(TubeZone::Toe)
        })),
        "the faces of joint 2 meet at 130.0° (the tube joint's toe), outside the 60 to 120° ISO 5817 gives for a fillet weld: the bead builds on the real faces all the same"
    );
    assert_eq!(
        said(&WeldNotice::Fillet(FilletNotice::BranchPastPrequalified { joint: 3, beta: 0.9, limit: 0.8, source: "AWS D1.1" })),
        "joint 3 is a branch tube on a main tube with a diameter ratio of 0.90, past the 0.80 AWS D1.1 prequalifies a fillet weld for: the weld builds all the same"
    );
    assert_eq!(
        said(&WeldNotice::Fillet(FilletNotice::StopsPastFilletAngle { joint: 1, degrees: 135.0, zone: TubeZone::Toe, source: "AWS D1.1" })),
        "the bead on joint 1 stops where the tubes' faces open past 135.0° (the tube joint's toe): beyond it a groove weld is needed (AWS D1.1)"
    );
    assert_eq!(
        said(&WeldNotice::Fillet(FilletNotice::StopsWhereLegLeavesFace { joint: 1, degrees: 40.0, zone: TubeZone::Heel })),
        "the bead on joint 1 stops where a leg runs off its face, the faces meeting at 40.0° (the tube joint's heel)"
    );
    // a fillet past the standard's face width: the one arc's, and each half's (W23)
    assert_eq!(
        said(&WeldNotice::Fillet(crate::weld_fillet::FilletNotice::ConvexityPastStandard {
            joint: 1,
            height: 2.5,
            limit: 2.12,
            source: "ISO 5817",
            half: None
        })),
        "joint 1: the convex face's height 2.50 mm passes ISO 5817's limit of 2.12 mm for this weld's face width"
    );
    assert_eq!(
        said(&WeldNotice::Fillet(crate::weld_fillet::FilletNotice::ConvexityPastStandard {
            joint: 1,
            height: 2.5,
            limit: 2.12,
            source: "ISO 5817",
            half: Some(1)
        })),
        "joint 1: the first half's convex face's height 2.50 mm passes ISO 5817's limit of 2.12 mm for this weld's face width"
    );
    // a fillet across a gap: thiserror's words, through as they are
    assert_eq!(
        said(&WeldNotice::FilletApart(crate::weld_fillet_apart::FilletNotice::Gap {
            smallest: 1.0,
            largest: 3.5,
            band: 2.0,
            standard: "ISO 5817",
            asked: 4.0,
            legs: 5.2
        })),
        "the parts stand up to 3.50 mm apart, past the 2.00 mm ISO 5817 allows: the legs grow from 4.00 to 5.20 mm"
    );
    // a groove's note: its text as it is
    assert_eq!(
        said(&WeldNotice::Groove(crate::weld_groove::WeldNote { text: "the root is filled through".into(), warning: false })),
        "the root is filled through"
    );
    // a seam's sharp corner: radians said in degrees
    assert_eq!(
        said(&WeldNotice::Seam(crate::weld_seam::SeamNotice::Corner { joint: 1, angle: 0.5 })),
        "the path turns a sharp corner at joint 1 by 28.6°: a seam wheel cannot follow it, the band is rounded there"
    );
    // an edge weld's corner says how its cap was built there: mitred by default, rounded when the
    // weld wraps its corners
    use crate::weld_edge::{EdgeCorner, EdgeNotice};
    use crate::weld_seam::SeamNotice;
    assert_eq!(
        said(&WeldNotice::Edge(EdgeNotice::Path(SeamNotice::Corner { joint: 1, angle: 0.5 }, EdgeCorner::Material))),
        "the path turns a corner at joint 1 by 28.6°: the cap is mitred there, covering the plates' corner"
    );
    assert_eq!(
        said(&WeldNotice::Edge(EdgeNotice::Path(SeamNotice::Corner { joint: 1, angle: 0.5 }, EdgeCorner::Wrap))),
        "the path turns a corner at joint 1 by 28.6°: the cap rounds the corner on its outer side, leaving the plates' corner bare"
    );
    // a stake's gap: the zone bridges it
    assert_eq!(
        said(&WeldNotice::Stake(crate::weld_stake::StakeNotice::Gap { gap: 0.3 })),
        "the web stands 0.30 mm under the top sheet at the start: the zone bridges it"
    );
    // an edge weld's step: with and without the standard it passes
    assert_eq!(
        said(&WeldNotice::Edge(crate::weld_edge::EdgeNotice::Step { by: 1.2, outside: Some("ISO 5817") })),
        "the plates' ends lie 1.20 mm apart: the cap stands on the lowest and fills the step, past ISO 5817's limit"
    );
    assert_eq!(
        said(&WeldNotice::Edge(crate::weld_edge::EdgeNotice::Step { by: 1.2, outside: None })),
        "the plates' ends lie 1.20 mm apart: the cap stands on the lowest and fills the step"
    );
    // a stud's foot above the face: the collar bridges the gap
    assert_eq!(
        said(&WeldNotice::Stud(crate::weld_stud::StudNotice::Gap { by: 0.4 })),
        "the stud's foot stands 0.40 mm above the face: the collar bridges the gap"
    );
    // a surfacing region snapped onto the faces
    assert_eq!(
        said(&WeldNotice::Surfacing(crate::weld_surfacing::SurfacingNotice::RegionSnapped { within: 0.8 })),
        "the region came within 0.80 mm of the picked faces' edges all round: the whole faces were laid"
    );
    // a tack cut at the joint's end
    assert_eq!(
        said(&WeldNotice::Tack(crate::weld_tack::TackNotice::Cut { tack: 3, length: 6.5 })),
        "tack 3 ran past an end of the joint and was cut there to 6.50 mm"
    );
    // the gap under a plug's hole: not filled
    assert_eq!(said(&WeldNotice::PlugGap { gap: 1.5 }), "the part below the plug weld lies 1.50 mm under the hole: the gap is not filled");
    // passes and spans asked for but not shown
    assert_eq!(said(&WeldNotice::PassesNotShown), "the weld's passes are drawn on straight grooves only for now");
    assert_eq!(said(&WeldNotice::SpansNotShown), "the weld saves intermittent lengths, which only a fillet builds for now: it is built whole");
    // a sheet as found: the part by its name, the projection by its number, an unnamed sheet by its place
    assert_eq!(
        said(&WeldNotice::FitUp { part: "lower".into(), projection: None, notice: crate::weld_spot::SpotNotice::Gap { sheet: 1, gap: 0.5 } }),
        "lower: stands 0.50 mm off the sheet before it"
    );
    assert_eq!(
        said(&WeldNotice::FitUp {
            part: String::new(),
            projection: Some(2),
            notice: crate::weld_spot::SpotNotice::Tilted { sheet: 1, face: 0, angle: 5f64.to_radians() }
        }),
        "sheet 1 (projection 2): has a face tilted 5.0° off square to the line"
    );
    assert_eq!(
        said(&WeldNotice::FitUp {
            part: "upper".into(),
            projection: None,
            notice: crate::weld_spot::SpotNotice::Overlap { sheet: 1, overlap: 0.25 }
        }),
        "upper: is pressed 0.25 mm into the sheet before it"
    );
}

/// W23: the web standing on the base of [`web_on_base`], a convex fillet (legs `z`, height 1 by
/// default) along both sides of its foot, saved with `edit` applied: its volume and count of faces,
/// or why it is refused.
fn fillet_on_web(z: f64, edit: impl FnOnce(&mut WeldSettings)) -> Result<(f64, usize), String> {
    let [web, base] = web_on_base(false);
    let (w1, w2, b1, b2) = ([-4.0, 0.0, 20.0], [4.0, 0.0, 20.0], [-15.0, 0.0, 8.0], [15.0, 0.0, 8.0]);
    let top = face_at(&base, UP, b1);
    let side = |w: [f64; 3]| face("web", face_at(&web, [1.0, 0.0, 0.0], w), w);
    let line = vec![side(w1), face("base", top, b1), side(w2), face("base", top, b2)];
    let s = saved("fillet", &[("z", z)], vec![("line", line)], |s| {
        (s.face, s.size_by_leg) = ("convex".into(), true);
        edit(s);
    });
    let built = build_weld(&s, &[("web", &web), ("base", &base)]).map_err(|e| e.to_string())?;
    Ok((built.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum(), built.bodies.iter().map(Body::face_count).sum()))
}

/// W23: the halves of [`a_saved_weld_with_halves_builds`]: the first convex at 1 mm, the second
/// concave 0.5 deep.
fn concave_second(s: &mut WeldSettings) {
    (s.different_halves, s.face2) = (true, Some("concave".into()));
    s.size.insert("h".into(), 1.0);
    s.size.insert("h2".into(), 0.5);
}

/// W23: a saved fillet whose second half is concave (0.5 deep) builds, less than the same weld
/// convex as one arc (legs 8: a half-chord of 5.66 takes the first half's 1 mm). At legs 5 the
/// first half's 1 mm is past what its half-chord of 3.54 takes: refused, naming the half.
#[test]
fn a_saved_weld_with_halves_builds() {
    let (one_arc, _) = fillet_on_web(8.0, |_| {}).unwrap();
    let (halves, _) = fillet_on_web(8.0, concave_second).unwrap();
    assert!(halves > 0.0 && halves < one_arc, "halves {halves}, one arc {one_arc}");
    let why = fillet_on_web(5.0, concave_second).unwrap_err();
    assert!(why.contains("first half's sagitta"), "{why}");
}

/// W23: with `different_halves` off, a saved second face and height are not read: the weld builds
/// exactly as without them.
#[test]
fn halves_off_ignores_face2_and_h2() {
    let plain = fillet_on_web(5.0, |_| {}).unwrap();
    let kept = fillet_on_web(5.0, |s| {
        s.face2 = Some("concave".into());
        s.size.insert("h2".into(), 0.5);
    })
    .unwrap();
    assert!((plain.0 - kept.0).abs() < 1e-12 && plain.1 == kept.1, "{plain:?} against {kept:?}");
}

/// W23 (#29353): a half with no height saved is 0.5 mm: halves with neither `h` nor `h2` build as
/// with both 0.5. At legs 4.2 (the panel's default throat 3 at 90 degrees) two convex halves
/// build at that default, where 1 mm each is past what a half-chord of 2.97 takes.
#[test]
fn halves_with_no_height_saved_are_half_a_millimetre() {
    let convex_halves = |s: &mut WeldSettings| (s.different_halves, s.face2) = (true, Some("convex".into()));
    let defaults = fillet_on_web(8.0, convex_halves).unwrap();
    let explicit = fillet_on_web(8.0, |s| {
        convex_halves(s);
        s.size.extend([("h".into(), 0.5), ("h2".into(), 0.5)]);
    })
    .unwrap();
    assert!((defaults.0 - explicit.0).abs() < 1e-12 && defaults.1 == explicit.1, "{defaults:?} against {explicit:?}");
    fillet_on_web(4.2, convex_halves).unwrap();
    let why = fillet_on_web(4.2, |s| {
        convex_halves(s);
        s.size.extend([("h".into(), 1.0), ("h2".into(), 1.0)]);
    })
    .unwrap_err();
    assert!(why.contains("half's sagitta"), "{why}");
}

/// W23: an older record with only `different_halves` on (no second face or height saved) builds
/// the one arc, exactly as with it off.
#[test]
fn different_halves_alone_builds_as_one_arc() {
    let one_arc = fillet_on_web(8.0, |_| {}).unwrap();
    let alone = fillet_on_web(8.0, |s| s.different_halves = true).unwrap();
    assert!((one_arc.0 - alone.0).abs() < 1e-12 && one_arc.1 == alone.1, "{one_arc:?} against {alone:?}");
}

/// W23: a face set on each half is not built across a gap between two parts yet: the tab through
/// its slot of [`a_fillet_round_a_tab_through_a_slot_builds_one_ring_from_its_record`] says so.
#[test]
fn halves_across_a_gap_are_not_built_yet() {
    let plate =
        solidcraft_kernel::boolean(&block([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]), &block([-10.3, -3.3, -7.0], [10.3, 3.3, 1.0]), BoolOp::Cut)
            .unwrap()
            .unwrap();
    let tab = block([-10.0, -3.0, -40.0], [10.0, 3.0, 3.0]);
    let (side, p) = ([10.0, 0.0, 1.5], [15.0, 0.0, 0.0]);
    let line = vec![face("tab", face_at(&tab, [1.0, 0.0, 0.0], side), side), face("plate", face_at(&plate, UP, p), p)];
    let s = saved("fillet", &[("z", 2.5)], vec![("line", line)], |s| {
        (s.face, s.size_by_leg, s.different_halves, s.face2) = ("flat".into(), true, true, Some("convex".into()));
    });
    let parts = [("tab", &tab), ("plate", &plate)];
    let got = build_weld(&s, &parts);
    assert!(matches!(got, Err(WeldBuildRefusal::NotBuiltYet("a face set on each half, across a gap between two parts"))), "{:?}", got.err());
}
// The spot fit-up notice test (CodeRabbit on #29090) lays beads, so it lives in doc's weld_follow_tests.
