//! `SurfaceSheet::corner_join_sources` looks each flange panel's bend and each bend's source rim
//! up once (#28141). The scan as it was, which looked both up again for every rip, is kept here
//! as the reference: the corners must come out the same, in the same order, on built sheets and
//! on sheets bent out of shape.

use cad_values::{Vec2, Vec3};
use solidcraft_feature_sheet_metal::{JointKind, Surface};
use solidcraft_sketch::Sketch;

use super::corner_probe;
use crate::sheet_surface_convert::SheetPart;
use crate::{Document, FeatureKind, FlangeEdge, Model, ModelBody, PlaneRef, ProfileSel, SheetEdgeName, SketchId, SurfaceSheet};

/// Picks on the top rims of the 150 x 100 mm sheet: the front, right and back rims.
const TRAY: [Vec3; 3] = [Vec3::new(75.0, 0.0, 2.5), Vec3::new(150.0, 50.0, 2.5), Vec3::new(75.0, 100.0, 2.5)];
/// The tray's three rims and the left one: four flanges, four closed corners.
const BOX: [Vec3; 4] = [Vec3::new(75.0, 0.0, 2.5), Vec3::new(150.0, 50.0, 2.5), Vec3::new(75.0, 100.0, 2.5), Vec3::new(0.0, 50.0, 2.5)];

/// `corner_join_sources` as it was before #28141.
fn corner_join_sources_before(sheet: &SurfaceSheet, body: &ModelBody) -> Vec<[SheetEdgeName; 2]> {
    if sheet.unfolded || sheet.altered_by.is_some() {
        return Vec::new();
    }
    let mut corners = std::collections::BTreeMap::new();
    for joint in &sheet.sheet.joints {
        let JointKind::Rip(rip) = &joint.kind else { continue };
        if joint.a.panel == joint.b.panel
            || ![joint.a.panel, joint.b.panel]
                .into_iter()
                .all(|index| sheet.sheet.panels.get(index).is_some_and(|panel| panel.surface == Surface::Plane))
            || rip.turns.is_empty()
            || !rip.turns.iter().all(|turn| turn.is_finite() && turn.abs() > 1e-9 && turn.abs() < std::f64::consts::PI - 1e-9)
        {
            continue;
        }
        let bend = |panel: usize| {
            let name = &sheet.sheet.panels.get(panel)?.name;
            sheet.bend_joint_for_part(&SheetPart::Cap { panel: name.clone(), surface: true })
        };
        let (Some(first), Some(second)) = (bend(joint.a.panel), bend(joint.b.panel)) else { continue };
        let key = if first < second { [first, second] } else { [second, first] };
        let (Ok(first_source), Ok(second_source)) = (sheet.bend_source_edge(first, body), sheet.bend_source_edge(second, body)) else { continue };
        match corners.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Some([first_source, second_source]));
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    corners.into_values().flatten().collect()
}

/// A 150 x 100 mm flat sheet on XY (2.5 mm thick) with one edge flange feature on the rims at
/// `picks`: the folded sheet and its body.
fn flanged(picks: &[Vec3]) -> (SurfaceSheet, ModelBody) {
    let mut doc = Document::new("corners");
    let mut sk = Sketch::new();
    let p = [Vec2::new(0.0, 0.0), Vec2::new(150.0, 0.0), Vec2::new(150.0, 100.0), Vec2::new(0.0, 100.0)].map(|q| sk.add_point(q, None).unwrap());
    for k in 0..4 {
        sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
    }
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.add_feature(FeatureKind::SheetBase { sketch: SketchId(sketch), profiles: ProfileSel::All, rule: None, flip: false }, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let names = crate::sheet::sheet_edge_names(&model.state(), picks);
    assert!(names.len() == picks.len() && names.iter().all(|name| name.contains('|')), "the model's names for the rims: {names:?}");
    let flange = FeatureKind::SheetFlange {
        edges: picks.iter().map(|pick| FlangeEdge::at(*pick)).collect(),
        height: "20 mm".into(),
        angle: "90 deg".into(),
        radius: None,
        position: "inside".into(),
        flip: false,
        body: None,
        corner_relief_shape: None,
        corner_relief: None,
        height_from: None,
        bend_relief_shape: None,
        corners: Vec::new(),
        offset: None,
        start_setback: None,
        end_setback: None,
        start_extension: None,
        end_extension: None,
    };
    let id = doc.add_feature(flange, None).unwrap();
    doc.feature_mut(id).unwrap().edge_names = names;
    model.evaluate(&doc);
    assert_eq!(model.result(id).unwrap().error, None, "the flanges build");
    let state = model.state();
    let sheet = state.surface_sheets.iter().find(|sheet| (0..sheet.sheet.joints.len()).any(|joint| sheet.bend_feature(joint) == Some(id))).unwrap();
    let body = state.body(&sheet.body).unwrap().clone();
    (sheet.clone(), body)
}

/// The corners `scan` finds and the (source-edge calls, edge bend lookups) it made.
fn counted(scan: impl FnOnce() -> Vec<[SheetEdgeName; 2]>) -> (Vec<[SheetEdgeName; 2]>, (usize, usize)) {
    corner_probe::take();
    let corners = scan();
    (corners, corner_probe::take())
}

/// Both scans on `sheet`: the same corners, in the same order, and no more lookups than before.
/// The (before, after) counts.
fn assert_same(sheet: &SurfaceSheet, body: &ModelBody, case: &str) -> ((usize, usize), (usize, usize)) {
    let (old, before) = counted(|| corner_join_sources_before(sheet, body));
    let (new, after) = counted(|| sheet.corner_join_sources(body));
    assert_eq!(new, old, "{case}");
    assert!(after.0 <= before.0 && after.1 <= before.1, "{case}: {before:?} -> {after:?}");
    (before, after)
}

fn rips(sheet: &SurfaceSheet) -> Vec<usize> {
    sheet.sheet.joints.iter().enumerate().filter(|(_, joint)| matches!(joint.kind, JointKind::Rip(_))).map(|(index, _)| index).collect()
}

fn set_turns(sheet: &mut SurfaceSheet, joint: usize, turns: Vec<f64>) {
    if let Some(JointKind::Rip(rip)) = sheet.sheet.joints.get_mut(joint).map(|joint| &mut joint.kind) {
        rip.turns = turns;
    }
}

/// Turns at and beside the limits a corner's turn must lie within, and numbers that are none.
const ODD_TURNS: [f64; 12] = [
    0.0,
    1e-9,
    -1e-9,
    2e-9,
    std::f64::consts::FRAC_PI_2,
    -std::f64::consts::FRAC_PI_2,
    std::f64::consts::PI - 1e-9,
    std::f64::consts::PI,
    1e300,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
];

#[test]
fn a_box_finds_its_four_corners_looking_each_flange_up_once() {
    let (sheet, body) = flanged(&BOX);
    let (old, before) = counted(|| corner_join_sources_before(&sheet, &body));
    let (new, after) = counted(|| sheet.corner_join_sources(&body));
    assert_eq!(new, old);
    assert_eq!(new.len(), 4, "a box has four closed corners: {new:?}");
    // Each flange meets two corners: the scan as it was looked each one's rim up twice.
    assert_eq!((before.0, after.0), (8, 4));
    assert!(after.1 > 0 && before.1 == 2 * after.1, "edge bend lookups {before:?} -> {after:?}");
}

#[test]
fn a_tray_matches_the_scan_as_it_was() {
    let (sheet, body) = flanged(&TRAY);
    let (before, after) = assert_same(&sheet, &body, "tray");
    assert_eq!(sheet.corner_join_sources(&body).len(), 2, "a three-sided tray has two closed corners");
    // The middle flange meets both corners.
    assert_eq!((before.0, after.0), (4, 3));
}

#[test]
fn odd_sheets_match_the_scan_as_it_was() {
    let (sheet, body) = flanged(&BOX);
    let corner_rips = rips(&sheet);
    assert_eq!(corner_rips.len(), 4);
    let first_rip = corner_rips[0];

    let mut unfolded = sheet.clone();
    unfolded.unfolded = true;
    assert_same(&unfolded, &body, "unfolded");
    assert!(unfolded.corner_join_sources(&body).is_empty());

    let mut altered = sheet.clone();
    altered.altered_by = Some("a later cut".into());
    assert_same(&altered, &body, "altered");

    let mut mismatched = sheet.clone();
    mismatched.parts.push(None);
    assert_same(&mismatched, &body, "parts not the body's faces");
    assert!(mismatched.corner_join_sources(&body).is_empty());

    // Every corner twice: each is ambiguous, none is offered.
    let mut doubled = sheet.clone();
    for &rip in &corner_rips {
        doubled.sheet.joints.push(sheet.sheet.joints[rip].clone());
    }
    assert_same(&doubled, &body, "doubled corners");
    assert!(doubled.corner_join_sources(&body).is_empty());

    for (index, turn) in ODD_TURNS.into_iter().enumerate() {
        let mut odd = sheet.clone();
        set_turns(&mut odd, first_rip, vec![turn, std::f64::consts::FRAC_PI_2]);
        assert_same(&odd, &body, &format!("turn {index}: {turn}"));
    }
    let mut no_turns = sheet.clone();
    set_turns(&mut no_turns, first_rip, Vec::new());
    assert_same(&no_turns, &body, "no turns");

    let mut same_panel = sheet.clone();
    same_panel.sheet.joints[first_rip].b.panel = same_panel.sheet.joints[first_rip].a.panel;
    assert_same(&same_panel, &body, "a rip from a panel to itself");

    for panel in [sheet.sheet.panels.len(), usize::MAX] {
        let mut missing = sheet.clone();
        missing.sheet.joints[first_rip].a.panel = panel;
        assert_same(&missing, &body, &format!("a rip to missing panel {panel}"));
    }

    let mut rolled = sheet.clone();
    let panel = rolled.sheet.joints[first_rip].b.panel;
    rolled.sheet.panels[panel].surface = Surface::Cylinder { radius: 5.0, material_inward: false };
    assert_same(&rolled, &body, "a rolled panel");

    // Two panels of one name: neither has a bend.
    let mut renamed = sheet.clone();
    let [a, b] = [renamed.sheet.joints[first_rip].a.panel, renamed.sheet.joints[first_rip].b.panel];
    renamed.sheet.panels[a].name = renamed.sheet.panels[b].name.clone();
    assert_same(&renamed, &body, "two panels of one name");

    // Two bends ending on one flange: it has no one bend.
    let mut two_bends = sheet.clone();
    let bend = two_bends.sheet.joints.iter().position(|joint| matches!(joint.kind, JointKind::Bend(_))).unwrap();
    two_bends.sheet.joints.push(two_bends.sheet.joints[bend].clone());
    assert_same(&two_bends, &body, "two bends on one flange");

    let mut reversed = sheet.clone();
    reversed.sheet.joints.reverse();
    assert_same(&reversed, &body, "joints reversed");

    let mut swapped = sheet.clone();
    for &rip in &corner_rips {
        let joint = &mut swapped.sheet.joints[rip];
        std::mem::swap(&mut joint.a, &mut joint.b);
    }
    assert_same(&swapped, &body, "rips from their other side");
}

/// SplitMix64: a fixed-seed generator, so a failing case can be found again.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next_u64() % u64::try_from(n.max(1)).unwrap()).unwrap()
    }
}

/// One random change to `sheet`'s joints, panels or parts.
fn mutate(sheet: &mut SurfaceSheet, rng: &mut Rng) {
    let joints = sheet.sheet.joints.len();
    let panels = sheet.sheet.panels.len();
    match rng.below(9) {
        0 if joints > 0 => {
            let joint = sheet.sheet.joints[rng.below(joints)].clone();
            sheet.sheet.joints.push(joint);
        }
        1 if joints > 0 => {
            sheet.sheet.joints.remove(rng.below(joints));
        }
        2 if joints > 0 => sheet.sheet.joints.swap(rng.below(joints), rng.below(joints)),
        3 => {
            let corner_rips = rips(sheet);
            if !corner_rips.is_empty() {
                let rip = corner_rips[rng.below(corner_rips.len())];
                let turns = (0..rng.below(3)).map(|_| ODD_TURNS[rng.below(ODD_TURNS.len())]).collect();
                set_turns(sheet, rip, turns);
            }
        }
        4 if joints > 0 => {
            let panel = rng.below(panels + 2);
            let joint = &mut sheet.sheet.joints[rng.below(joints)];
            if rng.below(2) == 0 {
                joint.a.panel = panel;
            } else {
                joint.b.panel = panel;
            }
        }
        5 if panels > 0 => {
            let name = sheet.sheet.panels[rng.below(panels)].name.clone();
            sheet.sheet.panels[rng.below(panels)].name = name;
        }
        6 if panels > 0 => {
            let panel = &mut sheet.sheet.panels[rng.below(panels)];
            panel.surface = if panel.surface == Surface::Plane { Surface::Cylinder { radius: 5.0, material_inward: true } } else { Surface::Plane };
        }
        7 if joints > 0 => {
            let joint = &mut sheet.sheet.joints[rng.below(joints)];
            std::mem::swap(&mut joint.a, &mut joint.b);
        }
        8 if rng.below(8) == 0 => sheet.parts.push(None),
        _ => {}
    }
}

#[test]
fn random_sheets_match_the_scan_as_it_was() {
    let mut rng = Rng(0x2814_1281_4128_1412);
    for (scenario, picks) in [("tray", &TRAY[..]), ("box", &BOX[..])] {
        let (sheet, body) = flanged(picks);
        for case in 0..150 {
            let mut odd = sheet.clone();
            for _ in 0..=rng.below(4) {
                mutate(&mut odd, &mut rng);
            }
            assert_same(&odd, &body, &format!("{scenario} case {case}"));
        }
    }
}

/// The lookups `corner_join_sources` makes on a tray and a box, before and after #28141. Run with
/// `cargo test -p solidcraft-doc --lib sheet_surface_features::corner_tests -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_corner_join_source_lookups() {
    let speedup = |before: usize, after: usize| before as f64 / after.max(1) as f64;
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (scenario, picks) in [("tray, 3 flanges", &TRAY[..]), ("box, 4 flanges", &BOX[..])] {
        let (sheet, body) = flanged(picks);
        let (old, before) = counted(|| corner_join_sources_before(&sheet, &body));
        let (new, after) = counted(|| sheet.corner_join_sources(&body));
        assert_eq!(new, old, "{scenario}");
        println!("| {scenario}: bend_source_edge calls | {} | {} | {:.2}x |", before.0, after.0, speedup(before.0, after.0));
        println!("| {scenario}: edge bend lookups | {} | {} | {:.2}x |", before.1, after.1, speedup(before.1, after.1));
    }
}
