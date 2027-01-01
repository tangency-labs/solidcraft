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
    // a partial penetration fills the lowest of the slot, up to its depth, and never past the plate
    let partial = slot_groove(&slot, Some(2.0)).unwrap().expect("a clearance to fill");
    close(partial.volume_at(1e-9).unwrap(), (20.6 * 6.6 - 120.0) * 2.0, "the fill 2 deep");
    let b = partial.exact_bounds().unwrap();
    close(b.min.z, -6.0, "its bottom, the plate's");
    close(b.max.z, -4.0, "its top, the slot open over it");
    let deep = slot_groove(&slot, Some(9.0)).unwrap().expect("a clearance to fill");
    close(deep.exact_bounds().unwrap().min.z, -6.0, "no deeper than the plate");
    assert!(matches!(slot_groove(&slot, Some(0.0)), Err(SlotRefusal::Invalid(_))));
}

/// W521: the slot is the room the plate leaves round the tab: a second slot 1 mm beside it is not in the fill, and
/// in a notch that runs out at the plate's side the tab is in no slot.
#[test]
fn a_slot_is_read_beside_another_and_never_from_an_open_notch_w521() {
    let ([plate, tab], _) = flush_tab(0.3);
    let less = |a: [f64; 3], b: [f64; 3]| boolean(&plate, &cuboid(a, b), BoolOp::Cut).unwrap().unwrap();
    let top = |b: &Body, p: [f64; 3]| b.face_hits_by_ray(p, [0.0, 0.0, -1.0]).unwrap()[0].face;
    let t = top(&tab, [0.0, 0.0, 5.0]);
    let two = less([-10.3, 4.3, -7.0], [10.3, 9.0, 1.0]);
    let slot = tab_in_slot(&two, top(&two, [20.0, 0.0, 5.0]), BESIDE, &tab, t).unwrap().expect("a tab in a slot");
    let body = slot_groove(&slot, None).unwrap().expect("a clearance to fill");
    close(body.volume_at(1e-9).unwrap(), (20.6 * 6.6 - 120.0) * 6.0, "the fill");
    let notched = less([-31.0, -3.3, -7.0], [0.0, 3.3, 1.0]);
    assert!(tab_in_slot(&notched, top(&notched, [20.0, 0.0, 5.0]), BESIDE, &tab, t).unwrap().is_none(), "open at the side");
}

/// W570: the butt weld round a flush tab, through the plate's 6 and 2 deep, by hand the slot's area less the tab's: a
/// tab 20 x 6 c clear, (20 + 2c)(6 + 2c) - 120; turned 5 degrees in 24 x 12, 168; a pin r 10 in r 10.5, 10.25 pi, and in a
/// square of 22, 484 - 100 pi; a post 14 x 14 in r 12, 144 pi - 196; an L of legs 30 x 8 round one of 28 x 6, 416 - 300,
/// and round a tab 20 x 6 in one of its legs, 416 - 120. The same turned, moved and read back.
#[test]
fn every_flush_tab_s_slot_is_filled_through_and_partly_w570() {
    use crate::weld_motion_tests::{Cases, UP, at as moved_point, dir, face_at, moved_read_back};
    let bar = |x: f64, y: f64, at: [f64; 2], z: [f64; 2]| cuboid([at[0] - x / 2.0, at[1] - y / 2.0, z[0]], [at[0] + x / 2.0, at[1] + y / 2.0, z[1]]);
    let rod = |r: f64, z: [f64; 2]| solidcraft_kernel::cylinder([0.0, 0.0, z[0]].into(), UP.into(), r, z[1] - z[0]).unwrap();
    // an L, its outer corner at (a, a), its legs up to b, c - a wide
    let ell = |[a, b, c]: [f64; 3], z: [f64; 2]| {
        let points = [[a, a], [b, a], [b, c], [c, c], [c, b], [a, b]];
        let at = |i: usize| [points[i % 6][0], points[i % 6][1], z[0]];
        let sides: Vec<_> = (0..6).map(|i| profiles::ProfileCurve::Line { start: at(i), end: at(i + 1) }).collect();
        profiles::extrude_curves(&sides, UP, z[1] - z[0], true).unwrap()
    };
    let (through, up, o) = ([-7.0, 1.0], [-40.0, 0.0], [0.0; 2]);
    let turned = |b: &Body, degrees: f64| solidcraft_kernel::transform(b, Vec3::ZERO, Vec3::ZERO, UP.into(), degrees.to_radians()).unwrap();
    let rows: Vec<(&str, Body, Body, [f64; 2], f64)> = vec![
        ("0.05 clear", bar(20.1, 6.1, o, through), bar(20.0, 6.0, o, up), o, 2.61),
        ("0.1 clear", bar(20.2, 6.2, o, through), bar(20.0, 6.0, o, up), o, 5.24),
        ("0.3 clear", bar(20.6, 6.6, o, through), bar(20.0, 6.0, o, up), o, 15.96),
        ("1 clear", bar(22.0, 8.0, o, through), bar(20.0, 6.0, o, up), o, 56.0),
        ("5 clear", bar(30.0, 16.0, o, through), bar(20.0, 6.0, o, up), o, 360.0),
        ("against one side", bar(20.6, 6.6, o, through), bar(20.0, 6.0, [0.0, 0.3], up), o, 15.96),
        ("in a corner", bar(20.6, 6.6, o, through), bar(20.0, 6.0, [0.3, 0.3], up), o, 15.96),
        ("turned 5 degrees", bar(24.0, 12.0, o, through), turned(&bar(20.0, 6.0, o, up), 5.0), o, 168.0),
        ("no deeper than the plate", bar(20.6, 6.6, o, through), bar(20.0, 6.0, o, [-6.0, 0.0]), o, 15.96),
        ("a pin", rod(10.5, through), rod(10.0, up), o, PI * 10.25),
        ("a pin in a square", bar(22.0, 22.0, o, through), rod(10.0, up), o, 484.0 - PI * 100.0),
        ("a post in a round hole", rod(12.0, through), bar(14.0, 14.0, o, up), o, PI * 144.0 - 196.0),
        ("an L in an L", ell([-15.0, 15.0, -7.0], through), ell([-14.0, 14.0, -8.0], up), [-11.0, -11.0], 116.0),
        ("a tab in one leg of an L", ell([-15.0, 15.0, -7.0], through), bar(20.0, 6.0, [4.0, -11.0], up), [4.0, -11.0], 296.0),
    ];
    let mut cases = Cases::default();
    for (what, slot, tab, on, area) in &rows {
        for there in [false, true] {
            cases.case(&format!("{what}, moved {there}"), || {
                let plate = boolean(&cuboid([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]), slot, BoolOp::Cut).unwrap().unwrap();
                let [plate, tab] = if there { [moved_read_back(&plate), moved_read_back(tab)] } else { [plate, tab.clone()] };
                let (n, p, q) = (dir(UP, there), moved_point([25.0, 25.0, 0.0], there), moved_point([on[0], on[1], 0.0], there));
                let slot = tab_in_slot(&plate, face_at(&plate, n, p), p, &tab, face_at(&tab, n, q)).unwrap().expect("a tab in a slot");
                close(slot.depth, 6.0, "how deep it is filled");
                for (depth, deep) in [(None, 6.0), (Some(2.0), 2.0)] {
                    let fill = slot_groove(&slot, depth).unwrap().expect("a clearance to fill");
                    let (got, want) = (fill.volume_at(1e-9).unwrap(), area * deep);
                    assert!((got - want).abs() < 1e-6 * want, "{deep} deep: {got} against {want}");
                    assert_eq!(fill.lumps().unwrap().len(), 1, "{deep} deep: one piece");
                }
            });
        }
    }
    cases.done();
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

/// W789: the cap beside a stretch of the rim alone, 1 high on 6.3: a segment of a circle r (3.15^2 + 1) / 2 = 5.46125,
/// half its angle asin(3.15 / 5.46125) = 0.6148, 4.2835 mm2, its middle 0.15 off the tab. Along a side from x -5 to 5:
/// 42.83 mm3. From x 0 round the corner to y 0: 10 + 3 along the tab and 2 x 0.15 at the corner's mitre, 13.3 x 4.2835.
/// The two ends the other way about are the same stretch, and what is left of the ring is the rest of it.
#[test]
fn the_cap_beside_a_stretch_of_the_slot_s_rim_is_that_part_of_the_ring_w789() {
    let (slot, [plate, _]) = read(0.3);
    let face = Some(EdgeFace::Convex { height: 1.0 });
    let (r, half) = (5.46125_f64, (3.15_f64 / 5.46125).det_asin());
    let section = r * r * (half - half.det_sin() * half.det_cos());
    let beside = |stretch: [[f64; 3]; 3]| {
        let cap = slot_cap_beside(&slot, &plate, None, face, EdgeCorner::Material.into(), stretch).unwrap();
        assert_eq!(cap.lumps().unwrap().len(), 1, "{stretch:?}: one piece");
        cap.volume_at(1e-9).unwrap()
    };
    let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-4 * want, "{what}: {got} against {want}");
    near(beside([[-5.0, 3.3, 0.0], [0.0, 3.3, 0.0], [5.0, 3.3, 0.0]]), 10.0 * section, "along a side");
    let (a, corner, b) = ([0.0, 3.3, 0.0], [10.3, 3.3, 0.0], [10.3, 0.0, 0.0]);
    near(beside([a, corner, b]), 13.3 * section, "round a corner");
    near(beside([b, corner, a]), 13.3 * section, "the other way about");
    let ring = slot_cap(&slot, &plate, None, face, EdgeCorner::Material).unwrap().volume_at(1e-9).unwrap();
    near(beside([a, [-10.3, 0.0, 0.0], b]) + 13.3 * section, ring, "the rest of the ring");
}

/// W518: a tab whose top is a triangle of 40, 40 and 40 root 2, its corners 45, 90 and 45 degrees, flush in a 1.5 mm
/// sheet, the gap g all round. The flat mark goes 0.75 on each side of the gap; the slot's sharp corners lie
/// g / sin 22.5 from the tab's. At g 0.4 that is 1.045 and a wrap reaches 1.15: both stay wrapped. At 0.5 it is
/// 1.307 and a wrap reaches 1.25: both are mitred, but the one clicked as wrapped is left. Mitred the mark covers
/// 136.568542 (g + 1.5) + 5.828427 ((g + 0.75)2 - 0.752) mm2, and each wrap 1.236117 (g + 0.75)2 less, 0.2 thick.
#[test]
fn a_sharp_slot_corner_the_wrap_does_not_reach_is_mitred_w518() {
    let prism = |points: [[f64; 2]; 3], z: [f64; 2]| {
        let outer = Loop2::polygon(&points.map(|[x, y]| Vec2::new(x, y)));
        extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], z[0], z[1]).unwrap()
    };
    let tip = ([0.0; 3], EdgeCorner::Wrap);
    for (g, clicked, wrapped, want) in [(0.4, None, 2, 52.128062), (0.5, None, 0, 55.793102), (0.5, Some(tip), 1, 55.406816)] {
        let out = (1.0 + 2.0_f64.sqrt()) * g;
        let slot = prism([[-out, -g], [40.0 + g, -g], [40.0 + g, 40.0 + out]], [-2.0, 1.0]);
        let plate = boolean(&cuboid([-30.0, -30.0, -1.5], [70.0, 70.0, 0.0]), &slot, BoolOp::Cut).unwrap().unwrap();
        let tab = prism([[0.0, 0.0], [40.0, 0.0], [40.0, 40.0]], [-10.0, 0.0]);
        let top = |b: &Body, p: [f64; 3]| b.face_hits_by_ray(p, [0.0, 0.0, -1.0]).unwrap()[0].face;
        let (p, t) = (top(&plate, [20.0, -10.0, 5.0]), top(&tab, [30.0, 10.0, 5.0]));
        let slot = tab_in_slot(&plate, p, [20.0, -10.0, 0.0], &tab, t).unwrap().expect("a tab in a slot");
        let corners = EdgeCorners { wrap_sharp: true, at: clicked.into_iter().collect(), ..EdgeCorners::default() };
        let cap = slot_cap_told(&slot, &plate, None, Some(EdgeFace::Flush), corners).unwrap();
        let turned = |how: EdgeCorner| cap.notices.iter().filter(|n| matches!(n, EdgeNotice::Corner { corner, .. } if *corner == how)).count();
        assert_eq!((turned(EdgeCorner::Wrap), turned(EdgeCorner::Material)), (wrapped, 3 - wrapped), "gap {g}: {:?}", cap.notices);
        let v = cap.body.volume_at(1e-9).unwrap();
        assert!((v - want).abs() < 1e-5, "gap {g}: {v} against {want}");
    }
}

/// The area of a convex cap's section `w` wide and `h` high, a circular segment.
fn segment(w: f64, h: f64) -> f64 {
    let r = (w * w / 4.0 + h * h) / (2.0 * h);
    r * r * (w / 2.0 / r).det_asin() - w / 2.0 * (r - h)
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-4 * want, "{what}: {got} against {want}");
}

/// A disc or, with an inner radius, a tube standing on z from `z[0]` to `z[1]`.
fn round(inner: f64, outer: f64, z: [f64; 2]) -> Body {
    let bar = |r: f64, z: [f64; 2]| solidcraft_kernel::cylinder([0.0, 0.0, z[0]].into(), [0.0, 0.0, 1.0].into(), r, z[1] - z[0]).unwrap();
    let whole = bar(outer, z);
    if inner == 0.0 { whole } else { boolean(&whole, &bar(inner, [z[0] - 1.0, z[1] + 1.0]), BoolOp::Cut).unwrap().unwrap() }
}

/// The edge weld on the edge of `tab` at `q`, `w` wide where given: its one body and its notices.
fn edge_on(tab: &Body, plate: &Body, q: [f64; 3], w: Option<f64>, face: &str) -> (Body, Vec<crate::weld_build::WeldNotice>) {
    use crate::weld::{WeldPick, WeldSettings};
    let (index, _) = tab.nearest_edge(q.into(), 1e-6).unwrap().expect("the gap's edge");
    let pick =
        WeldPick { point: None, edge: Some(q), face: None, body: Some("tab".into()), index: Some(index), name: None, from_edges: None, source: None };
    let s = WeldSettings {
        weld_type: "edge".into(),
        face: face.into(),
        size: w.map(|w| ("w".to_owned(), w)).into_iter().collect(),
        picks: [("line".to_owned(), vec![pick])].into_iter().collect(),
        ..WeldSettings::default()
    };
    let mut built = crate::weld_build::build_weld(&s, &[("tab", tab), ("plate", plate)]).unwrap_or_else(|e| panic!("refused: {e}"));
    assert_eq!(built.bodies.len(), 1);
    let cap = built.bodies.remove(0);
    assert_eq!(cap.lumps().unwrap().len(), 1);
    (cap, built.notices)
}

/// B40-7, B6-8: a tube in a tube and a disc in a tube, their ends level: a cap round the joint, each
/// 2 mm wall melted whole: 4 wide and 1 high, by Pappus 2π × 20 × its section (351.3 mm3).
#[test]
fn an_edge_weld_round_a_tube_or_a_disc_let_in_a_tube_is_a_ring_w403() {
    use crate::weld_build::WeldNotice;
    use crate::weld_edge::EdgeNotice;
    use std::f64::consts::TAU;
    let outer = round(20.0, 22.0, [0.0, 30.0]);
    let q = [20.0, 0.0, 30.0];
    for (what, tab) in [("tube", round(18.0, 20.0, [0.0, 30.0])), ("disc", round(0.0, 20.0, [28.0, 30.0]))] {
        let (cap, _) = edge_on(&tab, &outer, q, None, "convex");
        near(cap.volume_at(1e-9).unwrap(), TAU * 20.0 * segment(4.0, 1.0), what);
        let b = cap.exact_bounds().unwrap();
        close(b.min.z, 30.0, "it stands on the ends");
        close(b.max.x, 22.0, "to the outer tube's skin");
        let (mark, _) = edge_on(&tab, &outer, q, None, "flat");
        near(mark.volume_at(1e-9).unwrap(), TAU * 20.0 * 4.0 * crate::weld_edge::FLUSH_MARK, what);
    }
    // 10 wide: the two walls are 4, told, never over the bore or past the outside
    let (cap, notices) = edge_on(&round(18.0, 20.0, [0.0, 30.0]), &outer, q, Some(10.0), "convex");
    near(cap.volume_at(1e-9).unwrap(), TAU * 20.0 * segment(4.0, 1.0), "as wide as the walls");
    let told = |n: &WeldNotice| matches!(n, WeldNotice::Edge(EdgeNotice::Wider { asked, spans }) if *asked == 10.0 && (spans - 4.0).abs() < 1e-6);
    assert!(notices.iter().any(told), "{notices:?}");
    // 0.1 clearance (B6-8, case 17a), 3 wide: centred on the gap, at radius 20.05
    let (cap, _) = edge_on(&round(0.0, 20.0, [28.0, 30.0]), &round(20.1, 24.0, [0.0, 30.0]), q, Some(3.0), "convex");
    near(cap.volume_at(1e-9).unwrap(), TAU * 20.05 * segment(3.0, 0.75), "over the clearance");
}

/// A 3 mm pin flush in a plate is melted whole: 1.5 of its own radius and 2 of the plate, a dome of
/// radius 3.5 and, a quarter of the cap's 4 mm width, 1 high: π h (3 R² + h²) / 6.
#[test]
fn an_edge_weld_round_a_thin_pin_flush_in_a_plate_covers_it_w403() {
    let plate = boolean(&cuboid([-20.0, -20.0, -6.0], [20.0, 20.0, 0.0]), &round(0.0, 1.5, [-7.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
    let (cap, _) = edge_on(&round(0.0, 1.5, [-20.0, 0.0]), &plate, [1.5, 0.0, 0.0], None, "convex");
    near(cap.volume_at(1e-9).unwrap(), std::f64::consts::PI * (3.0 * 3.5 * 3.5 + 1.0) / 6.0, "the dome");
}

/// A prism on the outline `lo` to `hi` with its corners rounded by `r`, from z `z[0]` to `z[1]`.
fn rounded(lo: [f64; 2], hi: [f64; 2], r: f64, z: [f64; 2]) -> Body {
    use std::f64::consts::FRAC_PI_2;
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let arc = |x: f64, y: f64, k: f64| Seg2::Arc { center: at(x, y), radius: r, start: k * FRAC_PI_2, sweep: FRAC_PI_2 };
    let ([x0, y0], [x1, y1]) = (lo, hi);
    let mut segs = vec![
        Seg2::Line { a: at(x0 + r, y0), b: at(x1 - r, y0) },
        arc(x1 - r, y0 + r, 3.0),
        Seg2::Line { a: at(x1, y0 + r), b: at(x1, y1 - r) },
        arc(x1 - r, y1 - r, 0.0),
        Seg2::Line { a: at(x1 - r, y1), b: at(x0 + r, y1) },
        arc(x0 + r, y1 - r, 1.0),
        Seg2::Line { a: at(x0, y1 - r), b: at(x0, y0 + r) },
        arc(x0 + r, y0 + r, 2.0),
    ];
    // (round ends: no straight side there)
    segs.retain(|s| !matches!(s, Seg2::Line { a, b } if (a.x - b.x).abs() + (a.y - b.y).abs() < 1e-9));
    let plane = Plane { origin: [0.0; 3].into(), x: [1.0, 0.0, 0.0].into(), y: [0.0, 1.0, 0.0].into() };
    extrude_planar_regions(&plane, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], z[0], z[1]).unwrap()
}

/// B7-12: a lid with rounded corners let in a box flush with its rim, 0.2 clear all round: the cap
/// turns with the corners. 0.2 + the 2 mm rim wide, a quarter of that high, centred on the gap, 0.1
/// off the lid: sides of 104 and 74 and four quarter turns at radius 5.9. Corners of radius 0.5,
/// tighter than the 1 mm toe, turn as sharp ones: mitred, the outline 0.1 off the lid's square one.
#[test]
fn an_edge_weld_round_a_rounded_lid_let_in_a_box_turns_with_its_corners_w403() {
    for (r, run) in [(5.8, 2.0 * (104.0 + 74.0) + std::f64::consts::TAU * 5.9), (0.5, 2.0 * (115.8 + 85.8))] {
        let pocket = rounded([2.0, 2.0], [118.0, 88.0], r + 0.2, [2.0, 41.0]);
        let boxed = boolean(&cuboid([0.0, 0.0, 0.0], [120.0, 90.0, 40.0]), &pocket, BoolOp::Cut).unwrap().unwrap();
        let lid = rounded([2.2, 2.2], [117.8, 87.8], r, [38.0, 40.0]);
        let (cap, _) = edge_on(&lid, &boxed, [60.0, 2.2, 40.0], None, "convex");
        near(cap.volume_at(1e-9).unwrap(), run * segment(2.2, 0.55), &format!("corners of radius {r}"));
        let b = cap.exact_bounds().unwrap();
        // (the box round a bead with round corners is a hair wider than the bead: 1.4e-6)
        near(b.min.x, 1.0, "half the rim");
        near(b.max.y, 89.0, "half the rim");
    }
}

/// A tab with round ends, 2 mm thick, flush in a slot 0.2 clear in a 6 mm plate: the toes stay 0.2 (the
/// flush mark's thickness) off the round ends' middles, 0.8 in: 1.8 wide, sides of 20 and two half
/// turns at radius 1.1. Asked 6 wide it is the same, told.
#[test]
fn an_edge_weld_round_a_tab_with_round_ends_stays_one_ring_w403() {
    use crate::weld_build::WeldNotice;
    use crate::weld_edge::EdgeNotice;
    let slot = rounded([-11.2, -1.2], [11.2, 1.2], 1.2, [-7.0, 1.0]);
    let plate = boolean(&cuboid([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]), &slot, BoolOp::Cut).unwrap().unwrap();
    let tab = rounded([-11.0, -1.0], [11.0, 1.0], 1.0, [-20.0, 0.0]);
    for w in [None, Some(6.0)] {
        let (cap, notices) = edge_on(&tab, &plate, [0.0, 1.0, 0.0], w, "convex");
        near(cap.volume_at(1e-9).unwrap(), (40.0 + std::f64::consts::TAU * 1.1) * segment(1.8, 0.45), "round the tab");
        close(cap.exact_bounds().unwrap().max.x, 12.0, "past the slot's end");
        let told = notices.iter().any(|n| matches!(n, WeldNotice::Edge(EdgeNotice::Wider { spans, .. }) if (spans - 1.8).abs() < 1e-6));
        assert_eq!(told, w.is_some(), "{notices:?}");
    }
}

/// A tube with a 1 mm wall let in flush in one with 2: the cap melts the thin wall whole and stops at its
/// bore, 3 wide and 0.75 high, its middle at radius 20.5.
#[test]
fn an_edge_weld_round_a_thin_tube_let_in_a_tube_stops_at_its_bore_w419() {
    let (tube, sleeve) = (round(19.0, 20.0, [0.0, 40.0]), round(20.0, 22.0, [0.0, 40.0]));
    let (cap, _) = edge_on(&tube, &sleeve, [20.0, 0.0, 40.0], None, "convex");
    near(cap.volume_at(1e-9).unwrap(), TAU * 20.5 * segment(3.0, 0.75), "the ring");
    assert_eq!(cap.classify_point([18.5, 0.0, 40.1].into()).unwrap(), solidcraft_kernel::PointClass::Outside, "over the bore");
}

/// W472: a box section 40 x 40 x 3 flush in a 10 mm plate, sharp or with corners 6 and 3 round: the cap melts
/// its wall whole and no more, 3 on it and 3 on the plate, 1.5 high, its middle on the section's outline
/// (160 mitred, 4 x 28 + 12 π round). It was 10 wide, 2 mm of it over the bore. Asked 10 wide it is the same, told.
#[test]
fn an_edge_weld_round_a_box_section_let_in_a_plate_stops_at_its_bore_w472() {
    use crate::weld_build::WeldNotice;
    use crate::weld_edge::EdgeNotice;
    let prism = |h: f64, r: f64, z: [f64; 2]| if r > 0.0 { rounded([-h, -h], [h, h], r, z) } else { cuboid([-h, -h, z[0]], [h, h, z[1]]) };
    for (r, inside, run) in [(0.0, 0.0, 160.0), (6.0, 3.0, 112.0 + TAU * 6.0)] {
        let plate = boolean(&cuboid([-60.0, -60.0, -10.0], [60.0, 60.0, 0.0]), &prism(20.0, r, [-11.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
        let tube = boolean(&prism(20.0, r, [-30.0, 0.0]), &prism(17.0, inside, [-31.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
        for w in [None, Some(10.0)] {
            let (cap, notices) = edge_on(&tube, &plate, [20.0, 0.0, 0.0], w, "convex");
            near(cap.volume_at(1e-9).unwrap(), run * segment(6.0, 1.5), &format!("corners {r}, {w:?} wide"));
            close(cap.exact_bounds().unwrap().max.x, 23.0, "3 on the plate");
            assert_eq!(cap.classify_point([16.5, 0.0, 0.05].into()).unwrap(), solidcraft_kernel::PointClass::Outside, "over the bore");
            let told =
                |n: &WeldNotice| matches!(n, WeldNotice::Edge(EdgeNotice::Wider { asked, spans }) if *asked == 10.0 && (spans - 6.0).abs() < 1e-6);
            assert_eq!(notices.iter().any(told), w.is_some(), "{notices:?}");
        }
    }
}

/// B40-U5: a disc and a tube flush in a tube mean an edge weld by either rim, clicked where the hunter did (a
/// rounding off the disc: the rim named a fillet) or on an axis, or by both ends; it builds, 351.3 mm3 as in
/// W403's test. A pin flush in a plate stays the butt weld of any tab in its slot.
#[test]
fn a_disc_flush_in_a_tube_is_told_as_an_edge_weld_w472() {
    use crate::weld_build::weld_type_for;
    let outer = round(20.0, 22.0, [0.0, 30.0]);
    // (the edge on the click's own circle, r 20 at z 30 or the pin's, nearest it. Not `nearest_edge` to 1e-6: it draws no edge
    // with more than 4096 points, so the last chord of the outer rim, r 22, was 44 long and ran through this click)
    let index = |body: &Body, q: [f64; 3]| {
        let edges = body.edge_faces_and_points();
        let on_joint = |p: &Vec3| ((p.x * p.x + p.y * p.y).sqrt() - (q[0] * q[0] + q[1] * q[1]).sqrt()).abs() < 1e-6 && (p.z - q[2]).abs() < 1e-6;
        let off = |e: usize| edges[e].1.iter().map(|&p| len(sub(p.into(), q))).fold(f64::INFINITY, f64::min);
        let rims = (0..edges.len()).filter(|&e| !edges[e].1.is_empty() && edges[e].1.iter().all(on_joint));
        rims.min_by(|&a, &b| off(a).total_cmp(&off(b))).expect("the rim")
    };
    let top = |body: &Body, p: [f64; 3]| body.face_hits_by_ray(add(p, [0.0, 0.0, 5.0]), [0.0, 0.0, -1.0]).unwrap()[0].face;
    for (what, tab) in [("disc", round(0.0, 20.0, [28.0, 30.0])), ("tube", round(18.0, 20.0, [0.0, 30.0]))] {
        let parts = [("tab", &tab), ("plate", &outer)];
        // where the read by the plate's rim stops, for a failure: the point beside the slot, the slot's rim, and how far
        // off it the edge's points lie; first the nearest points of the two tops, and how far apart they are
        let read = |q: [f64; 3]| {
            let (p, t) = (top(&outer, [21.0, 0.0, 30.0]), top(&tab, [19.0, 0.0, 30.0]));
            let foot = outer.closest_to_point(&[p], &[], q).unwrap().unwrap().to;
            let near = tab.closest_to_point(&[t], &[], foot).unwrap().unwrap().to;
            let beside = beside_slot(&outer, p, &tab, t, q);
            let slot = beside.as_ref().ok().copied().flatten().map(|at| tab_in_slot(&outer, p, at, &tab, t));
            let (faces, points) = outer.edge_faces_and_points().swap_remove(index(&outer, q));
            let off: Option<Vec<Option<f64>>> =
                slot.as_ref().and_then(|s| s.as_ref().ok()?.as_ref()).map(|s| points.iter().map(|&p| s.rim_distance(p.into())).collect());
            let rim = slot.as_ref().map(|s| s.as_ref().map(|s| s.as_ref().map(|s| (&s.plane, &s.hole.outer.segs, s.depth))));
            format!(
                "foot {foot:?}, near {near:?}, {:e} apart; beside {beside:?}; tops {p} {t}; the edge's faces {faces:?}, points {points:?}, off the rim {off:?}; slot {rim:?}",
                len(sub(foot, near))
            )
        };
        for q in [[-16.357363863159556, -11.508112245203439, 29.999999999999996], [20.0, 0.0, 30.0]] {
            for (name, body) in parts {
                assert_eq!(weld_type_for(&parts, &[(name, index(body, q), true, q)]), Some("edge"), "{what}, {name}'s rim at {q:?}: {}", read(q));
            }
            let (cap, _) = edge_on(&tab, &outer, q, None, "convex");
            near(cap.volume_at(1e-9).unwrap(), TAU * 20.0 * segment(4.0, 1.0), what);
        }
        let (p, q) = ([19.0, 0.0, 30.0], [21.0, 0.0, 30.0]);
        assert_eq!(weld_type_for(&parts, &[("tab", top(&tab, p), false, p), ("plate", top(&outer, q), false, q)]), Some("edge"), "{what}, both ends");
    }
    let pin = round(0.0, 1.5, [-20.0, 0.0]);
    let plate = boolean(&cuboid([-20.0, -20.0, -6.0], [20.0, 20.0, 0.0]), &round(0.0, 1.5, [-7.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
    let q = [1.5, 0.0, 0.0];
    assert_eq!(weld_type_for(&[("pin", &pin), ("plate", &plate)], &[("pin", index(&pin, q), true, q)]), Some("butt"), "a pin in a plate");
}

/// B7-10, B7-11: a lid 2 thick let in a folded box flush with its rims, 0.2 clear, the box's 2 mm walls apart
/// at the corners. The butt weld by one edge of the lid or of a wall, or by the lid's top and a rim, fills the
/// gap round the lid by its 2 mm, corners included: 116 x 86 less 115.6 x 85.6 (80.64 mm2) by 2. The edge
/// weld by the two tops, by the lid's four edges, or by one with All around, is one cap, 0.2 + 2 wide, its
/// middle 0.1 off the lid: 2 x (115.8 + 85.8) long. By one edge alone it stays on that side. All the joints
/// found welded at once get one weld: the lid's top with each of the four rims, and at each corner the lid's
/// two sides, each level with the end of a wall, 4 + 4 x 2 = 12.
#[test]
fn a_lid_let_in_a_folded_box_is_welded_all_round_w419() {
    use crate::weld::{WeldPick, WeldSettings};
    use crate::weld_build::build_weld;
    use crate::weld_joints::{DEFAULT_REACH_MM, JointKind, find_joints_among, welds_on_joints};
    let mut boxed = cuboid([0.0, 0.0, 0.0], [120.0, 90.0, 2.0]);
    for (lo, hi) in [([0.0, 2.2], [2.0, 87.8]), ([118.0, 2.2], [120.0, 87.8]), ([2.2, 0.0], [117.8, 2.0]), ([2.2, 88.0], [117.8, 90.0])] {
        boxed = boolean(&boxed, &cuboid([lo[0], lo[1], 1.0], [hi[0], hi[1], 40.0]), BoolOp::Union).unwrap().unwrap();
    }
    let lid = cuboid([2.2, 2.2, 38.0], [117.8, 87.8, 40.0]);
    let parts = [("lid", &lid), ("box", &boxed)];
    let blank = |name: &str, index: usize| WeldPick {
        point: None,
        edge: None,
        face: None,
        body: Some(name.into()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    };
    let edge = |name: &str, body: &Body, q: [f64; 3]| {
        let (index, _) = body.nearest_edge(q.into(), 1e-6).unwrap().expect("an edge there");
        WeldPick { edge: Some(q), ..blank(name, index) }
    };
    let top = |name: &str, body: &Body, q: [f64; 3]| {
        let hit = body.face_hits_by_ray([q[0], q[1], q[2] + 5.0], [0.0, 0.0, -1.0]).unwrap()[0].face;
        WeldPick { face: Some(q), ..blank(name, hit) }
    };
    let make = |kind: &str, group: &str, picks: Vec<WeldPick>, face: &str, all_around: bool| {
        let s = WeldSettings {
            weld_type: kind.into(),
            groove: if kind == "butt" { "square".into() } else { String::new() },
            face: face.into(),
            all_around,
            picks: [(group.to_owned(), picks)].into_iter().collect(),
            ..WeldSettings::default()
        };
        build_weld(&s, &parts).unwrap_or_else(|e| panic!("{kind}: {e}")).bodies
    };
    let near_edge = edge("lid", &lid, [60.0, 2.2, 40.0]);
    let tops = vec![top("lid", &lid, [60.0, 45.0, 40.0]), top("box", &boxed, [60.0, 1.0, 40.0])];
    for picks in [vec![near_edge.clone()], vec![edge("box", &boxed, [60.0, 2.0, 40.0])], tops.clone()] {
        let fill = make("butt", "groove", picks, "flat", false);
        assert_eq!(fill.len(), 1);
        near(fill[0].volume_at(1e-9).unwrap(), 161.28, "the butt weld");
    }
    let four = [[60.0, 2.2, 40.0], [117.8, 45.0, 40.0], [60.0, 87.8, 40.0], [2.2, 45.0, 40.0]].map(|q| edge("lid", &lid, q)).to_vec();
    for (picks, around) in [(tops, false), (four, false), (vec![near_edge.clone()], true)] {
        let cap = make("edge", "line", picks, "convex", around);
        assert_eq!(cap.len(), 1);
        near(cap[0].volume_at(1e-9).unwrap(), 2.0 * (115.8 + 85.8) * segment(2.2, 0.55), "the cap round the lid");
    }
    // (a thickness `s` is in the symbol alone there, and told: W639)
    let around = |size: &[(&str, f64)]| WeldSettings {
        weld_type: "edge".into(),
        all_around: true,
        size: size.iter().map(|&(key, v)| (key.to_owned(), v)).collect(),
        picks: [("line".to_owned(), vec![near_edge.clone()])].into_iter().collect(),
        ..WeldSettings::default()
    };
    let told = |s: &WeldSettings| build_weld(s, &parts).unwrap().notices.iter().any(|n| format!("{n:?}").contains("not drawn round a part"));
    assert!(told(&around(&[("s", 2.0)])) && !told(&around(&[])));
    let one = make("edge", "line", vec![near_edge], "convex", false);
    assert!(one.len() == 1 && one[0].exact_bounds().unwrap().max.y < 10.0, "one side alone");
    let bodies = [&lid, &boxed];
    let joints = find_joints_among(&bodies, DEFAULT_REACH_MM).unwrap();
    let flush = joints.into_iter().filter(|j| j.joint.kind == JointKind::Flush).collect::<Vec<_>>();
    for kind in ["butt", "edge"] {
        let template = WeldSettings { weld_type: kind.into(), face: "flat".into(), ..WeldSettings::default() };
        let made = welds_on_joints(&template, &flush, &bodies, &["lid", "box"]);
        assert_eq!((flush.len(), made.welds.len()), (12, 1), "{kind}: {:?}", made.not_applied);
        assert_eq!(made.not_applied.len(), 11, "{kind}: the others are the same slot's");
    }
}

/// W521: the outer edge of a box's rim means the lid let in it, however thick the wall: walls 6 thick and 38 high round a
/// lid 0.2 clear, filled (108 x 78 - 107.6 x 77.6) x 2 = 148.48 mm3.
#[test]
fn the_outer_edge_of_a_thick_box_wall_means_its_lid_w521() {
    use crate::weld::{WeldPick, WeldSettings};
    let mut boxed = cuboid([0.0, 0.0, 0.0], [120.0, 90.0, 2.0]);
    for (lo, hi) in [([0.0, 6.2], [6.0, 83.8]), ([114.0, 6.2], [120.0, 83.8]), ([6.2, 0.0], [113.8, 6.0]), ([6.2, 84.0], [113.8, 90.0])] {
        boxed = boolean(&boxed, &cuboid([lo[0], lo[1], 1.0], [hi[0], hi[1], 40.0]), BoolOp::Union).unwrap().unwrap();
    }
    let lid = cuboid([6.2, 6.2, 38.0], [113.8, 83.8, 40.0]);
    for q in [[0.0, 45.0, 40.0], [6.0, 45.0, 40.0], [60.0, 90.0, 40.0]] {
        let pick = WeldPick {
            point: None,
            edge: Some(q),
            face: None,
            body: Some("box".into()),
            index: Some(boxed.nearest_edge(q.into(), 1e-6).unwrap().unwrap().0),
            name: None,
            from_edges: None,
            source: None,
        };
        let s = WeldSettings {
            weld_type: "butt".into(),
            groove: "square".into(),
            face: "flat".into(),
            picks: [("groove".to_owned(), vec![pick])].into_iter().collect(),
            ..WeldSettings::default()
        };
        let made = crate::weld_build::build_weld(&s, &[("lid", &lid), ("box", &boxed)]).unwrap_or_else(|e| panic!("{q:?}: {e}")).bodies;
        assert_eq!(made.len(), 1, "{q:?}");
        near(made[0].volume_at(1e-9).unwrap(), 148.48, "the gap round the lid");
    }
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
    // (and that no concave face is laid here, for the panel: W451)
    let told: Vec<_> = built.notices.iter().filter(|n| n.text().is_some()).collect();
    assert_eq!(told, [&crate::weld_build::WeldNotice::PassesNotShown]);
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
