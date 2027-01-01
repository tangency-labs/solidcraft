//! A 20 × 6 tab through a slot in a 6 mm plate, its top flush with the plate's, the slot `c` wider
//! all round (T264).

use solidcraft_kernel::{BoolOp, boolean, box_solid};

use super::*;
use crate::weld_edge::EdgeCorner;

fn cuboid(a: [f64; 3], b: [f64; 3]) -> Body {
    box_solid(a.into(), b.into()).unwrap()
}

/// The plate with its slot, the tab, and each one's top face.
fn flush_tab(c: f64) -> ([Body; 2], [usize; 2]) {
    let plate = cuboid([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]);
    let slot = cuboid([-10.0 - c, -3.0 - c, -7.0], [10.0 + c, 3.0 + c, 1.0]);
    let plate = boolean(&plate, &slot, BoolOp::Cut).unwrap().unwrap();
    let tab = cuboid([-10.0, -3.0, -40.0], [10.0, 3.0, 0.0]);
    let top = |b: &Body, p: [f64; 3]| b.face_hits_by_ray(p, [0.0, 0.0, -1.0]).unwrap()[0].face;
    let tops = [top(&plate, [20.0, 0.0, 5.0]), top(&tab, [0.0, 0.0, 5.0])];
    ([plate, tab], tops)
}

/// A point of the plate's top beside the tab.
const BESIDE: [f64; 3] = [15.0, 0.0, 0.0];

fn read(c: f64) -> (TabInSlot, [Body; 2]) {
    let ([plate, tab], [p, t]) = flush_tab(c);
    let slot = tab_in_slot(&plate, p, BESIDE, &tab, t).unwrap().expect("a tab in a slot");
    (slot, [plate, tab])
}

/// SM18: a lid 2 mm thick let in a box (rim 2 mm wide, walls 40 high), 0.2 short each way: read as
/// a tab in a slot, the gap runs 2 mm deep (the lid's), not the wall's 40 mm height.
#[test]
fn a_lid_let_in_a_box_reads_the_gap_as_deep_as_the_lid() {
    let boxed = boolean(&cuboid([0.0, 0.0, 0.0], [120.0, 90.0, 40.0]), &cuboid([2.0, 2.0, 2.0], [118.0, 88.0, 41.0]), BoolOp::Cut).unwrap().unwrap();
    let lid = cuboid([2.2, 2.2, 38.0], [117.8, 87.8, 40.0]);
    let top = |b: &Body, p: [f64; 3]| b.face_hits_by_ray(p, [0.0, 0.0, -1.0]).unwrap()[0].face;
    let (rim, lid_top) = (top(&boxed, [1.0, 45.0, 45.0]), top(&lid, [60.0, 45.0, 45.0]));
    let slot = tab_in_slot(&boxed, rim, [1.0, 45.0, 40.0], &lid, lid_top).unwrap().expect("a tab in a slot");
    close(slot.depth, 2.0, "the gap's depth");
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-6, "{what}: {got} against {want}");
}

#[test]
fn a_flush_tab_is_read_from_the_plate_s_top_and_not_the_other_way_round() {
    let ([plate, tab], [p, t]) = flush_tab(0.3);
    let slot = tab_in_slot(&plate, p, BESIDE, &tab, t).unwrap().expect("a tab in a slot");
    close(slot.depth, 6.0, "the plate's thickness");
    assert!(tab_in_slot(&tab, t, [0.0, 0.0, 0.0], &plate, p).unwrap().is_none(), "the tab's top has no hole");
    // a plate with no slot, the tab standing on it: no tab in a slot
    let whole = cuboid([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]);
    let face = whole.face_hits_by_ray([20.0, 0.0, 5.0], [0.0, 0.0, -1.0]).unwrap()[0].face;
    let on = cuboid([-10.0, -3.0, 0.0], [10.0, 3.0, 5.0]);
    let base = on.face_hits_by_ray([0.0, 0.0, -5.0], [0.0, 0.0, 1.0]).unwrap()[0].face;
    assert!(tab_in_slot(&whole, face, BESIDE, &on, base).unwrap().is_none(), "no slot");
}

/// The butt weld fills the 0.3 clearance through the 6 mm plate: (20.6 × 6.6 − 20 × 6) × 6.
#[test]
fn the_butt_weld_fills_the_clearance_round_the_tab_through_the_plate() {
    let (slot, _) = read(0.3);
    let body = slot_groove(&slot, None).unwrap().expect("a clearance to fill");
    close(body.volume_at(1e-9).unwrap(), (20.6 * 6.6 - 120.0) * 6.0, "the fill");
    assert_eq!(body.lumps().unwrap().len(), 1);
    let b = body.exact_bounds().unwrap();
    close(b.max.z, 0.0, "its top");
    close(b.min.z, -6.0, "its bottom");
    close(b.max.x, 10.3, "its end");
    // a partial penetration fills down its depth only, and never past the plate
    let partial = slot_groove(&slot, Some(2.0)).unwrap().expect("a clearance to fill");
    close(partial.volume_at(1e-9).unwrap(), (20.6 * 6.6 - 120.0) * 2.0, "the fill 2 deep");
    close(partial.exact_bounds().unwrap().min.z, -2.0, "its bottom");
    let deep = slot_groove(&slot, Some(9.0)).unwrap().expect("a clearance to fill");
    close(deep.exact_bounds().unwrap().min.z, -6.0, "no deeper than the plate");
    assert!(matches!(slot_groove(&slot, Some(0.0)), Err(SlotRefusal::Invalid(_))));
}

/// A part standing on the plate's top over the slot is no tab: its face in the top's plane faces
/// the other way.
#[test]
fn a_part_standing_on_the_plate_over_the_slot_is_no_tab() {
    let ([plate, _], [p, _]) = flush_tab(0.3);
    let cover = cuboid([-12.0, -5.0, 0.0], [12.0, 5.0, 2.0]);
    let bottom = cover.face_hits_by_ray([0.0, 0.0, -5.0], [0.0, 0.0, 1.0]).unwrap()[0].face;
    assert!(tab_in_slot(&plate, p, BESIDE, &cover, bottom).unwrap().is_none());
}

/// A thin tab, 100 × 0.05, in a slot 0.3 wider all round (a probe a thousandth of a side's length
/// off it would cross the tab): the cap still lies over the clearance on both sides (the tab's side read from its outline's winding, not a probe off a side).
#[test]
fn the_cap_round_a_thin_tab_lies_over_its_clearance() {
    let plate = cuboid([-60.0, -10.0, -6.0], [60.0, 10.0, 0.0]);
    let slot = cuboid([-50.3, -0.325, -7.0], [50.3, 0.325, 1.0]);
    let plate = boolean(&plate, &slot, BoolOp::Cut).unwrap().unwrap();
    let tab = cuboid([-50.0, -0.025, -20.0], [50.0, 0.025, 0.0]);
    let top = |b: &Body, at: [f64; 3]| b.face_hits_by_ray(at, [0.0, 0.0, -1.0]).unwrap()[0].face;
    let (p, t) = (top(&plate, [0.0, 5.0, 5.0]), top(&tab, [0.0, 0.0, 5.0]));
    let slot = tab_in_slot(&plate, p, [0.0, 5.0, 0.0], &tab, t).unwrap().expect("a tab in a slot");
    // 0.32 wide: the toes on the tab (0.01 each) stay clear of each other across its 0.05
    let cap = slot_cap(&slot, &plate, Some(0.32), None, EdgeCorner::Wrap).unwrap();
    assert_eq!(cap.lumps().unwrap().len(), 1);
    let b = cap.exact_bounds().unwrap();
    // the gap 0.3, the toe (0.32 − 0.3) / 2 past it on the plate
    close(b.max.y, 0.025 + 0.3 + 0.01, "past the slot's side");
    close(b.min.y, -(0.025 + 0.3 + 0.01), "past the slot's other side");
    close(b.max.x, 50.0 + 0.3 + 0.01, "past the slot's end");
}

/// A slot wall that steps out to 1.3 mm from the tab past the middle of its side: the gap is the
/// widest along the side, so a cap 1 mm wide is refused and the default one is 1.3 + 6 wide.
#[test]
fn the_cap_bridges_the_widest_gap_along_a_side() {
    let ([plate, tab], [p, t]) = flush_tab(0.3);
    let step = cuboid([2.0, 3.0, -7.0], [10.3, 4.3, 1.0]);
    let plate = boolean(&plate, &step, BoolOp::Cut).unwrap().unwrap();
    let slot = tab_in_slot(&plate, p, BESIDE, &tab, t).unwrap().expect("a tab in a slot");
    match slot_cap(&slot, &plate, Some(1.0), None, EdgeCorner::Wrap) {
        Err(SlotRefusal::CapTooNarrow { gap, .. }) => close(gap, 1.3, "the widest gap"),
        other => panic!("{other:?}"),
    }
    let cap = slot_cap(&slot, &plate, None, None, EdgeCorner::Wrap).unwrap();
    close(cap.exact_bounds().unwrap().max.z, 7.3 / 4.0, "the default cap's height");
}

/// With no clearance there is no groove; the mark round the tab is flat, as thick as the edge
/// weld's flush mark.
#[test]
fn with_no_clearance_the_butt_weld_is_a_flat_mark_round_the_tab() {
    let (slot, [plate, _]) = read(0.0);
    assert!(slot_groove(&slot, None).unwrap().is_none());
    let mark = slot_cap(&slot, &plate, None, Some(EdgeFace::Flush), EdgeCorner::Wrap).unwrap();
    let b = mark.exact_bounds().unwrap();
    close(b.max.z, crate::weld_edge::FLUSH_MARK, "the mark's top");
    assert_eq!(mark.lumps().unwrap().len(), 1);
}

/// Asked sharp, the flat mark round the tab comes to a point at each of its four corners, the
/// plate's square corners covered: at each the outer half, 3 wide, runs on to the mitre where the
/// wrap turned it, (1 − π/4) × 3² × the mark's thickness more.
#[test]
fn a_cap_round_the_tab_asked_sharp_meets_at_mitres() {
    let (slot, [plate, _]) = read(0.0);
    let wrap = slot_cap(&slot, &plate, None, Some(EdgeFace::Flush), EdgeCorner::Wrap).unwrap();
    let sharp = slot_cap(&slot, &plate, None, Some(EdgeFace::Flush), EdgeCorner::Material).unwrap();
    assert_eq!(sharp.lumps().unwrap().len(), 1);
    let volume = |b: &Body| b.volume_at(1e-9).unwrap();
    let more = 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 9.0 * crate::weld_edge::FLUSH_MARK;
    close(volume(&sharp) - volume(&wrap), more, "sharp against wrap");
    let covers = |b: &Body| !b.face_hits_by_ray([12.9, 5.9, 5.0], [0.0, 0.0, -1.0]).unwrap().is_empty();
    assert!(covers(&sharp) && !covers(&wrap), "the plate's corner beside the tab's");
}

/// The cap: as wide as the clearance and the plate's thickness (6.3 mm) unless asked, a quarter of
/// that high, half of what is past the gap on the tab and half on the plate; its corners wrapped,
/// one piece.
#[test]
fn the_edge_weld_caps_the_clearance_round_the_tab_in_one_piece() {
    std::thread::scope(|sc| {
        let h1 = sc.spawn(|| {
            let (slot, [plate, _]) = read(0.3);
            let cap = slot_cap(&slot, &plate, None, None, EdgeCorner::Wrap).unwrap();
            assert_eq!(cap.lumps().unwrap().len(), 1);
            let b = cap.exact_bounds().unwrap();
            close(b.min.z, 0.0, "it stands on the top");
            close(b.max.z, 6.3 / 4.0, "its height");
            close(b.max.x, 10.3 + 3.0, "past the slot's end");
            close(b.max.y, 3.3 + 3.0, "past the slot's side");
        });
        let h2 = sc.spawn(|| {
            let (slot, [plate, _]) = read(0.3);
            let narrow = slot_cap(&slot, &plate, Some(2.0), None, EdgeCorner::Wrap).unwrap();
            close(narrow.exact_bounds().unwrap().max.x, 10.3 + 0.85, "a cap 2 wide");
        });
        let (slot, [plate, _]) = read(0.3);
        assert!(matches!(slot_cap(&slot, &plate, Some(0.3), None, EdgeCorner::Wrap), Err(SlotRefusal::CapTooNarrow { .. })));
        h1.join().unwrap();
        h2.join().unwrap();
    });
}

/// Welding all the joints found round the flush tab: its four seams get one butt weld, or one edge
/// weld, on the first; the other three are left as the same slot. That one weld fills the whole
/// clearance.
#[test]
fn welding_all_found_joints_round_a_flush_tab_gives_its_slot_one_weld() {
    use crate::weld::WeldSettings;
    use crate::weld_build::build_weld;
    use crate::weld_joints::{DEFAULT_REACH_MM, JointKind, NotApplied, find_joints_among, welds_on_joints};
    let ([plate, tab], _) = flush_tab(0.3);
    let parts = [&plate, &tab];
    let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
    let flush: Vec<usize> = (0..joints.len()).filter(|&i| joints[i].joint.kind == JointKind::Flush).collect();
    assert_eq!(flush.len(), 4, "{joints:?}");
    for (weld_type, w) in [("butt", None), ("edge", Some(3.0))] {
        // (a flat face: the fill alone, with no cap)
        let template = WeldSettings {
            weld_type: weld_type.into(),
            size: w.map(|w| ("w".to_owned(), w)).into_iter().collect(),
            face: "flat".into(),
            ..WeldSettings::default()
        };
        let made = welds_on_joints(&template, &joints, &parts, &["plate", "tab"]);
        assert_eq!(made.welds.len(), 1, "{weld_type}: {:?}", made.not_applied);
        assert_eq!(made.welds[0].0, flush[0], "{weld_type}: on the first seam");
        let same: Vec<usize> = made.not_applied.iter().filter(|(_, why)| *why == NotApplied::SameSlot).map(|(i, _)| *i).collect();
        assert_eq!(same, flush[1..].to_vec(), "{weld_type}");
        if weld_type == "butt" {
            let bodies = build_weld(&made.welds[0].1, &[("plate", &plate), ("tab", &tab)]).unwrap().bodies;
            close(bodies[0].volume_at(1e-9).unwrap(), (20.6 * 6.6 - 120.0) * 6.0, "the one butt weld");
        }
    }
}

/// From a weld's settings, as the weld tool saves them: the two tops picked beside one seam (as
/// welding a found flush joint picks them). The butt weld fills the clearance all round; the edge
/// weld 3 wide caps it all round, a quarter of its width high.
#[test]
fn a_butt_or_an_edge_weld_on_a_flush_tab_runs_round_its_slot_from_its_settings() {
    use crate::weld::{WeldPick, WeldSettings};
    use crate::weld_build::build_weld;
    let ([plate, tab], [p, t]) = flush_tab(0.3);
    let pick = |body: &str, index: usize, at: [f64; 3]| WeldPick {
        point: None,
        edge: None,
        face: Some(at),
        body: Some(body.into()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    };
    let tops = vec![pick("plate", p, BESIDE), pick("tab", t, [9.0, 0.0, 0.0])];
    let settings = |weld_type: &str, group: &str, size: &[(&str, f64)]| WeldSettings {
        weld_type: weld_type.into(),
        size: size.iter().map(|(k, v)| ((*k).into(), *v)).collect(),
        picks: [(group.to_owned(), tops.clone())].into_iter().collect(),
        ..WeldSettings::default()
    };
    let parts = [("plate", &plate), ("tab", &tab)];
    let flat = |s: WeldSettings| WeldSettings { face: "flat".into(), ..s };
    let butt = build_weld(&flat(settings("butt", "groove", &[])), &parts).unwrap().bodies;
    assert_eq!(butt.len(), 1);
    close(butt[0].volume_at(1e-9).unwrap(), (20.6 * 6.6 - 120.0) * 6.0, "the butt weld");
    // a partial penetration 2 deep; passes shown are noted as not shown; an added fillet is refused
    let partial = WeldSettings { penetration: "partial".into(), passes_shown: true, ..flat(settings("butt", "groove", &[("s", 2.0)])) };
    let built = build_weld(&partial, &parts).unwrap();
    close(built.bodies[0].volume_at(1e-9).unwrap(), (20.6 * 6.6 - 120.0) * 2.0, "the butt weld 2 deep");
    assert_eq!(built.notices, vec![crate::weld_build::WeldNotice::PassesNotShown]);
    let fillet = WeldSettings { add_fillet: true, ..settings("butt", "groove", &[]) };
    assert!(matches!(build_weld(&fillet, &parts), Err(crate::weld_build::WeldBuildRefusal::NotBuiltYet(_))));
    let edge = build_weld(&settings("edge", "line", &[("w", 3.0)]), &parts).unwrap().bodies;
    assert_eq!(edge.len(), 1);
    assert_eq!(edge[0].lumps().unwrap().len(), 1);
    close(edge[0].exact_bounds().unwrap().max.z, 0.75, "the cap's height");
}

/// pg2 (12 Dec): one edge of the gap picked, the tab's top edge or the slot's, names the butt weld
/// (ISO 9692-1:2004 Table 1 ref. 1.2), which fills the 0.3 clearance down through the 6 mm plate
/// with a cap on top, one body; a flat face is the fill alone. The edge weld picked so caps the
/// slot all round (6.3 wide), not the whole plate.
#[test]
fn the_gap_s_edge_picked_fills_the_slot_with_a_cap() {
    use crate::weld::{WeldPick, WeldSettings};
    use crate::weld_build::{build_weld, weld_type_for};
    let fill = (20.6 * 6.6 - 120.0) * 6.0;
    let ([plate, tab], _) = flush_tab(0.3);
    let parts = [("plate", &plate), ("tab", &tab)];
    let picks: Vec<(&str, WeldPick)> = [("tab", &tab, [10.0, 0.0, 0.0]), ("plate", &plate, [10.3, 0.0, 0.0])]
        .into_iter()
        .map(|(name, body, q)| {
            let (index, _) = body.nearest_edge(q.into(), 1e-6).unwrap().expect("the gap's edge");
            assert_eq!(weld_type_for(&parts, &[(name, index, true, q)]), Some("butt"), "{name}");
            let pick = WeldPick {
                point: None,
                edge: Some(q),
                face: None,
                body: Some(name.into()),
                index: Some(index),
                name: None,
                from_edges: None,
                source: None,
            };
            (name, pick)
        })
        .collect();
    std::thread::scope(|sc| {
        let mut handles = Vec::new();
        for (name, pick) in &picks {
            let settings = |weld_type: &str, group: &str, face: &str| WeldSettings {
                weld_type: weld_type.into(),
                face: face.into(),
                picks: [(group.to_owned(), vec![pick.clone()])].into_iter().collect(),
                ..WeldSettings::default()
            };
            let s_std = settings("butt", "groove", "standard");
            let s_flat = settings("butt", "groove", "flat");
            let s_edge = settings("edge", "line", "convex");
            handles.push(sc.spawn(move || {
                let ([plate, tab], _) = flush_tab(0.3);
                let parts = [("plate", &plate), ("tab", &tab)];
                let capped = build_weld(&s_std, &parts).unwrap().bodies;
                let [weld] = &capped[..] else { panic!("{name}: one body, {}", capped.len()) };
                assert_eq!(weld.lumps().unwrap().len(), 1, "{name}");
                assert!(weld.volume_at(1e-9).unwrap() > fill + 1.0, "{name}: the fill and its cap");
                let b = weld.exact_bounds().unwrap();
                close(b.min.z, -6.0, "down through the plate");
                close(b.max.z, 6.3 / 4.0, "the cap on top");
            }));
            handles.push(sc.spawn(move || {
                let ([plate, tab], _) = flush_tab(0.3);
                let parts = [("plate", &plate), ("tab", &tab)];
                let flush = build_weld(&s_flat, &parts).unwrap().bodies;
                close(flush[0].volume_at(1e-9).unwrap(), fill, "a flat face: the fill alone");
                let edge = build_weld(&s_edge, &parts).unwrap().bodies;
                close(edge[0].exact_bounds().unwrap().max.x, 10.3 + 3.0, "the edge weld caps the slot, not the plate");
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// TS04: a tab filling its slot (no clearance), the slot's top edge picked for a butt weld: the
/// slot is still found (the edge is the tab's too, so the way off it is taken from the tab's
/// middle) and the weld is the flat mark round the tab, never the channel fill's words.
#[test]
fn the_slot_s_edge_picked_with_no_clearance_gives_the_flat_mark() {
    use crate::weld::{WeldPick, WeldSettings};
    use crate::weld_build::build_weld;
    let ([plate, tab], _) = flush_tab(0.0);
    let parts = [("plate", &plate), ("tab", &tab)];
    let q = [10.0, 0.0, 0.0];
    let (index, _) = plate.nearest_edge(q.into(), 1e-6).unwrap().expect("the slot's edge");
    let pick = WeldPick {
        point: None,
        edge: Some(q),
        face: None,
        body: Some("plate".into()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    };
    let s = WeldSettings {
        weld_type: "butt".into(),
        face: "flat".into(),
        picks: [("groove".to_owned(), vec![pick])].into_iter().collect(),
        ..WeldSettings::default()
    };
    let built = build_weld(&s, &parts).unwrap_or_else(|e| panic!("refused: {e}")).bodies;
    let [mark] = &built[..] else { panic!("one body, {}", built.len()) };
    close(mark.exact_bounds().unwrap().max.z, crate::weld_edge::FLUSH_MARK, "the mark's top");
}

/// "Weld Bead Geometry" p15 (not a standard): a 0.8 clearance stays 0.8 wide, never merged under a
/// tolerance: the fill is the whole ring (21.6 × 7.6 − 20 × 6) × 6 down to the tab, and the cap
/// reads the gap as 0.8 (a cap no wider is refused naming it).
#[test]
fn a_0_8_clearance_is_filled_at_its_real_width() {
    let (slot, [plate, _]) = read(0.8);
    let fill = slot_groove(&slot, None).unwrap().expect("a clearance to fill");
    close(fill.volume_at(1e-9).unwrap(), (21.6 * 7.6 - 120.0) * 6.0, "the fill");
    match slot_cap(&slot, &plate, Some(0.8), None, EdgeCorner::Material) {
        Err(SlotRefusal::CapTooNarrow { gap, .. }) => close(gap, 0.8, "the gap read"),
        Err(e) => panic!("a cap 0.8 wide over a 0.8 gap: {e}"),
        Ok(_) => panic!("a cap 0.8 wide over a 0.8 gap was built"),
    }
    let capped = slot_groove_capped(&slot, &plate, None, None, EdgeCorner::Material).unwrap();
    assert_eq!(capped.lumps().unwrap().len(), 1);
    close(capped.exact_bounds().unwrap().max.z, 6.8 / 4.0, "the cap over the toe chord, 6.8 wide");
}
