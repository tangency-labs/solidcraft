//! Convert to Sheet Metal (#6748): no face is fixed, every face but the skipped
//! ones converts, each a panel however thin the body, sharp edges are cut open until picked as
//! bends, modeled rolls keep their radius, a ring of bends round a tube is refused, panels whose material
//! would overlap are refused, and the body becomes its folded sheet. Shells and bent sections,
//! sheet metal already, are Recognize's (`recognize`), which reads one side of them.

use cad_geom::det::DetMath;
use solidcraft_derive::json;
use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

use cad_values::{Region2, Seg2, Vec3};
use solidcraft_doc::sheet::{BendReliefShape, ReliefShape};
use solidcraft_doc::{ConvertRule, CornerJoinKind, SheetFaces, SurfaceConversion, convert_surfaces};
use solidcraft_geom::Aabb3;

use super::*;

/// Converts the body `name` to sheet metal.
fn convert(
    s: &Session,
    name: &str,
    rule: ConvertRule,
    bends: &[[f64; 3]],
    skip: &[[f64; 3]],
    outward: bool,
) -> solidcraft_doc::Result<SurfaceConversion> {
    let state = s.model.state();
    let Some(mb) = state.bodies.iter().find(|b| b.name == name) else { panic!("no body {name}") };
    let v = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let skip: Vec<Vec3> = skip.iter().map(v).collect();
    convert_surfaces(mb, &fixed(rule), &bends.iter().map(v).collect::<Vec<_>>(), SheetFaces::AllBut(&skip), &[], outward, &solidcraft_doc::IDENTITY)
}

/// Recognizes the body `name` as sheet metal (#6748): a shell or a bent section, read from its
/// larger side, less the faces at `skip`.
fn recognize(s: &Session, name: &str, rule: ConvertRule, bends: &[[f64; 3]], skip: &[[f64; 3]]) -> solidcraft_doc::Result<SurfaceConversion> {
    let state = s.model.state();
    let Some(mb) = state.bodies.iter().find(|b| b.name == name) else { panic!("no body {name}") };
    let v = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let skip: Vec<Vec3> = skip.iter().map(v).collect();
    let faces = SheetFaces::Sheet { face: None, skip: &skip, keep_radii: false };
    convert_surfaces(mb, &fixed(rule), &bends.iter().map(v).collect::<Vec<_>>(), faces, &[], false, &solidcraft_doc::IDENTITY)
}

/// The rule's values whatever the sheet's thickness.
fn fixed(rule: ConvertRule) -> impl Fn(Option<f64>) -> solidcraft_doc::Result<ConvertRule> {
    move |_| Ok(rule)
}

/// The flat pattern's size, the shorter side last.
fn size(c: &SurfaceConversion) -> (f64, f64) {
    let flat: Vec<Region2> = c.flat().unwrap_or_else(|e| panic!("{e}"));
    let mut b = solidcraft_geom::Aabb2::EMPTY;
    for r in &flat {
        b = b.union(&r.outer.polyline(1e-4).bounds());
    }
    let s = b.size();
    (s.x.max(s.y), s.x.min(s.y))
}

/// The flat pattern's area.
fn area(c: &SurfaceConversion) -> f64 {
    c.flat().unwrap_or_else(|e| panic!("{e}")).iter().map(|r| r.area()).sum()
}

/// A body's volume, integrated on its exact faces (to `solidcraft_smlib::MEASURE_ACCURACY`), so
/// however its faces happen to be split it measures alike.
fn fine_volume(b: &solidcraft_kernel::Body) -> f64 {
    solidcraft_kernel::measure_mass(b).map_or(f64::NAN, |m| m.volume)
}

/// The folded sheet's volume and box.
fn folded(c: &SurfaceConversion) -> (f64, Aabb3) {
    let b = c.solid().unwrap_or_else(|e| panic!("{e}"));
    (fine_volume(&b), b.outline_bounds())
}

const TEST: ConvertRule = ConvertRule {
    thickness: 2.0,
    k_factor: 0.44,
    bend_radius: 2.0,
    gap: 0.5,
    corner_relief: ReliefShape::Notch,
    corner_relief_size: 8.0,
    relief_width: 2.0,
    relief_depth: 1.0,
    bend_relief: BendReliefShape::Rectangular,
};

/// A channel whose bends are modeled with the rule's radius, one thickness inside: recognized
/// (#6748), its round corners are bends of that radius with no pick at all, and the flat is the
/// one `sheet.convert` makes from the web's outside picking those corners as bends: 30 + 80 + 30
/// less two deductions.
#[test]
fn a_channel_converts_with_its_modelled_corners_as_bends() {
    let (t, k, r) = (2.0, 0.4, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    let corners = bent_section(&mut s, &[(0.0, 30.0), (0.0, 0.0), (80.0, 0.0), (80.0, 30.0)], t, r, 60.0);
    let c = recognize(&s, "Section", ConvertRule { thickness: t, k_factor: k, bend_radius: r, ..TEST }, &[], &[]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(c.sheet.panels.len(), 3, "the web and its two legs");
    assert!(c.thickness == t && c.development.zones.len() == 2, "a shell's own thickness, and two bends");
    let across = 140.0 - 2.0 * deduction(std::f64::consts::FRAC_PI_2, r, t, k);
    let got = size(&c);
    assert!(same_size(got, (across, 60.0), 1e-6), "{got:?} vs {across}");
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [65, 0, 10], "bends": [corners[0].0, corners[1].0]}));
    assert!(same_size(flat_size(&mut s), got, 1e-6), "{:?} vs {got:?}", flat_size(&mut s));
    // Folded, its rolls are the bends today's Convert makes of them.
    let (rolled, _) = folded(&c);
    let today = s.model.state().bodies.iter().find(|b| b.name == "Section").map_or(f64::NAN, |b| fine_volume(&b.body));
    assert!((rolled - today).abs() < 1e-9 * today, "{rolled} vs {today}");
}

/// A roll keeps its modeled radius, whatever the rule's: a channel rounded R 12 inside (six
/// thicknesses, past a bend's) flattens to its walls' flat stretches and two quarter turns at
/// their neutral radius, where a bend would take the rule's R 2. A roll's neutral surface lies at
/// mid-thickness (K 0.5, not the rule's 0.4): 12 + 0.5 · 2 = 13. The flat is
/// 2 · (30 − 14) + (80 − 28) + π · 13 = 124.840704 by 60.
#[test]
fn a_roll_keeps_its_modeled_radius() {
    let (t, k, r) = (2.0, 0.4, 12.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, 2.0, 0.5);
    bent_section(&mut s, &[(0.0, 30.0), (0.0, 0.0), (80.0, 0.0), (80.0, 30.0)], t, r, 60.0);
    // A bent section is sheet metal already: Recognize reads it (#6748).
    let c = recognize(&s, "Section", ConvertRule { thickness: t, k_factor: k, bend_radius: 2.0, ..TEST }, &[], &[]).unwrap_or_else(|e| panic!("{e}"));
    let across = 2.0 * (30.0 - (r + t)) + (80.0 - 2.0 * (r + t)) + PI * (r + 0.5 * t);
    let got = size(&c);
    assert!(same_size(got, (across, 60.0), 1e-6), "{got:?} vs {across}");
}

/// A shelled tray recognized (#6748) with no picks is cut open at every sharp edge: five pieces,
/// no bends. Its four floor edges picked as bends fold it to the flat `sheet.convert` makes from
/// the same picks on its outside, its corners cut open. A skipped wall is left out.
#[test]
fn a_shell_is_cut_open_until_its_edges_are_picked_as_bends() {
    let mut s = Session::default();
    rule(&mut s, "Test", TEST.thickness, TEST.k_factor, TEST.bend_radius, TEST.gap);
    tray(&mut s, TEST.thickness);
    let open = recognize(&s, "Tray", TEST, &[], &[]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        (open.sheet.panels.len(), open.development.pieces.len(), open.development.zones.len()),
        (5, 5, 0),
        "the floor and four walls, no rims"
    );
    let c = recognize(&s, "Tray", TEST, &BOTTOM_EDGES, &[]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((c.sheet.panels.len(), c.development.pieces.len(), c.development.zones.len()), (5, 1, 4));
    let skipped = recognize(&s, "Tray", TEST, &BOTTOM_EDGES[1..], &[[50.0, 0.0, 15.0]]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((skipped.sheet.panels.len(), skipped.development.zones.len()), (4, 3));
    match recognize(&s, "Tray", TEST, &BOTTOM_EDGES, &[[50.0, 0.0, 15.0]]) {
        Err(e) => assert!(e.to_string().contains("is not between two faces of the sheet"), "{e}"),
        Ok(_) => panic!("a bend onto a skipped face converts"),
    }
    let got = size(&c);
    run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES}));
    assert!(same_size(flat_size(&mut s), got, 1e-6), "{:?} vs {got:?}", flat_size(&mut s));
}

/// A solid converts whole: every face but the skipped top, the rule's thickness inside it, to
/// the shelled tray's flat. Drawn from the inside instead, a box the tray's cavity converted with
/// its material outside is the same metal, and so the same flat, corners and all: each bend ends
/// at the base's corner, where the bends' tangent lines cross, R + T short of each end of the
/// edge drawn outside and R short of each end of the one drawn inside.
#[test]
fn a_solid_converts_whole_with_its_material_inside_or_outside() {
    // The shelled tray is sheet metal already: recognized (#6748).
    let shelled = {
        let mut s = Session::default();
        tray(&mut s, TEST.thickness);
        recognize(&s, "Tray", TEST, &BOTTOM_EDGES, &[]).unwrap_or_else(|e| panic!("{e}"))
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"}));
    let inside = convert(&s, "Block", TEST, &BOTTOM_EDGES, &[[50.0, 30.0, 30.0]], false).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((inside.sheet.panels.len(), inside.development.zones.len(), inside.thickness), (5, 4, TEST.thickness));
    // The same block with its material outside is another tray, T bigger all round, and its flat
    // is 4 T longer each way.
    let bigger = convert(&s, "Block", TEST, &BOTTOM_EDGES, &[[50.0, 30.0, 30.0]], true).unwrap_or_else(|e| panic!("{e}"));
    let grown = |(a, b): (f64, f64)| (a + 4.0 * TEST.thickness, b + 4.0 * TEST.thickness);
    assert!(same_size(size(&bigger), grown(size(&inside)), 1e-6), "{:?} vs {:?}", size(&bigger), size(&inside));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 96, "width": 56, "height": 28, "corner": [2, 2, 2], "body_name": "Cavity"}));
    let floor = [[50.0, 2.0, 2.0], [98.0, 30.0, 2.0], [50.0, 58.0, 2.0], [2.0, 30.0, 2.0]];
    let outside = convert(&s, "Cavity", TEST, &floor, &[[50.0, 30.0, 30.0]], true).unwrap_or_else(|e| panic!("{e}"));
    let bd = deduction(std::f64::consts::FRAC_PI_2, TEST.bend_radius, TEST.thickness, TEST.k_factor);
    assert!(same_size(size(&inside), (160.0 - 2.0 * bd, 120.0 - 2.0 * bd), 1e-6), "{:?}", size(&inside));
    let short = 2.0 * (TEST.bend_radius + TEST.thickness);
    let want = [60.0 - short, 60.0 - short, 100.0 - short, 100.0 - short];
    for (what, c) in [("shelled", &shelled), ("inside", &inside), ("outside", &outside)] {
        let mut lengths: Vec<f64> = c.development.zones.iter().map(|z| z.near[0].dist(z.near[1])).collect();
        lengths.sort_by(f64::total_cmp);
        assert!(lengths.iter().zip(want).all(|(l, w)| (l - w).abs() < 1e-9), "{what}: {lengths:?} vs {want:?}");
        assert!(same_size(size(c), size(&shelled), 1e-6), "{what}: {:?} vs {:?}", size(c), size(&shelled));
        assert!((area(c) - area(&shelled)).abs() < 1e-6, "{what}: {} vs {}", area(c), area(&shelled));
    }
}

/// A square tube (a shell open at both ends, recognized, #6748) with all four of its corners as
/// bends closes a ring: refused, naming the ring's edges. With three, the fourth corner is cut
/// open, and the flat is the one `sheet.convert` makes from the same picks on a wall's outside.
#[test]
fn a_ring_of_bends_is_refused_and_opens_where_a_corner_is_left_unpicked() {
    let (t, k, r) = (2.0, 0.44, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "body_name": "Tube"}));
    run(&mut s, "solid.shell", json!({"faces": [[50, 30, 40], [50, 30, 0]], "thickness": t}));
    let corners = [[100.0, 0.0, 20.0], [100.0, 60.0, 20.0], [0.0, 60.0, 20.0], [0.0, 0.0, 20.0]];
    match recognize(&s, "Tube", TEST, &corners, &[]) {
        Err(e) => assert!(e.to_string().contains("closes a ring") && e.to_string().contains("leave one of the ring's edges out"), "{e}"),
        Ok(_) => panic!("a ring of four bends converts"),
    }
    let c = recognize(&s, "Tube", TEST, &corners[..3], &[]).unwrap_or_else(|e| panic!("{e}"));
    assert!(c.development.loops.is_empty() && c.development.zones.len() == 3);
    // Folded: four walls 40 tall between three full-height bends, the walls at the open corner
    // cut back from it as a rip cuts them.
    let (sb, cut) = (r + t, t + 0.5 / SQRT_2);
    let walls = (100.0 - cut - sb) + (60.0 - 2.0 * sb) + (100.0 - 2.0 * sb) + (60.0 - sb - cut);
    let want = t * 40.0 * (walls + 3.0 * FRAC_PI_2 * (r + t / 2.0));
    let (v, _) = folded(&c);
    assert!((v - want).abs() < 1e-5 * want, "{v} vs {want}");
    let got = size(&c);
    // Last, since it makes the body a sheet.
    run(&mut s, "sheet.convert", json!({"body": "Tube", "face": [50, 0, 20], "bends": &corners[..3]}));
    assert!(same_size(flat_size(&mut s), got, 1e-6), "{:?} vs {got:?}", flat_size(&mut s));
    // Its bends end where its walls do, so today's Convert folds it to the same metal.
    let today = s.model.state().bodies.iter().find(|b| b.name == "Tube").map_or(f64::NAN, |b| fine_volume(&b.body));
    assert!((v - today).abs() < 1e-9 * today, "{v} vs {today}");
}

/// The tangent strip and half pipe of #42998, with drills normal to the strip.
fn drilled_roll(t: f64, thickness: &str, x: i32, r: i32, levels: &[i32]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": thickness, "bend_radius": "2 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let outside = 20.0 + t;
    for a in [outside, 20.0] {
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, -a], "through": [a, 0], "end": [0, a]}));
    }
    run(&mut s, "sketch.line", json!({"points": [[0, outside], [-30, outside], [-30, 20], [0, 20]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -outside], [0, -20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 60, "body_name": "P"}));
    for &z in levels {
        run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [x, 10, z], "axis": "Y", "operation": "cut"}));
    }
    s
}

/// A hole splitting the tangent line between a plane and a half pipe interrupts one seam.
/// Read either face, from either end of that seam. Both stretches must stay joined (#42998).
#[test]
fn a_drill_across_a_roll_seam_stays_a_hole() {
    for (x, r, levels, inside) in [(0, 3, &[30][..], false), (-2, 3, &[15, 45][..], true), (2, 5, &[45, 15][..], false)] {
        let mut s = drilled_roll(2.0, "2 mm", x, r, levels);
        let before = volume(&mut s);
        let pick = if inside { json!({"body": "P", "face": [-20, 20, 10]}) } else { json!({"body": "P"}) };
        run(&mut s, "sheet.recognize", pick);
        let after = volume(&mut s);
        let f = flat(&mut s);
        assert_eq!(f["outline"].as_array().map(Vec::len), Some(1));
        assert_eq!(f["outline"][0].as_array().map(Vec::len), Some(4), "{before} vs {after}");
        assert!(same_size(flat_size(&mut s), (30.0 + 21.0 * PI, 60.0), 1e-6));
        assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(levels.len()));
        assert!((after - before).abs() < 1e-6, "drilled at {x}: {before} vs {after}");
        let circles = flat_circles(&mut s);
        assert_eq!(circles.len(), levels.len());
        assert!(circles.iter().all(|(radius, _)| (*radius - f64::from(r)).abs() < 1e-6));
        let saved = s.doc.to_json();
        let mut again = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
        run(&mut again, "sheet.unfold", json!({}));
        let area = 60.0 * (30.0 + 21.0 * PI) - levels.len() as f64 * PI * f64::from(r * r);
        assert!((volume(&mut again) - 2.0 * area).abs() < 1e-6);
        run(&mut again, "sheet.refold", json!({}));
        assert!((volume(&mut again) - before).abs() < 1e-6);
    }
}

/// The L from #40049. With a return at the other end of the 29 mm wall, the drill
/// crosses that exact quarter round instead. Joining the rounded bend then carries
/// the whole drilled wall along without changing the drill's place on it.
fn drilled_l(outer: [f64; 2], inner: [f64; 2], with_return: bool) -> Session {
    let mut s = Session::default();
    rule(&mut s, "T", 1.5, 0.44, 12.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [29, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [29, 0], "through": outer, "end": [42.5, 13.5]}));
    run(&mut s, "sketch.line", json!({"points": [[42.5, 13.5], [42.5, 83.5], [41, 83.5], [41, 13.5]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [41, 13.5], "through": inner, "end": [29, 1.5]}));
    run(&mut s, "sketch.line", json!({"points": [[29, 1.5], [0, 1.5]]}));
    if with_return {
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 1.5], "through": [-7.2, 3.9], "end": [-12, 13.5]}));
        run(&mut s, "sketch.line", json!({"points": [[-12, 13.5], [-12, 43.5], [-13.5, 43.5], [-13.5, 13.5]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-13.5, 13.5], "through": [-8.1, 2.7], "end": [0, 0]}));
    } else {
        run(&mut s, "sketch.line", json!({"points": [[0, 1.5], [0, 0]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 100, "body_name": "S"}));
    let x = if with_return { 0 } else { 29 };
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [x, -4, 50], "axis": "Y", "operation": "cut"}));
    s
}

// The #40049 bend drawn to three and four decimal places.
const ROUNDED_L: [([f64; 2], [f64; 2]); 2] = [([38.546, 3.954], [37.485, 5.015]), ([38.5459, 3.9541], [37.4853, 5.0147])];

/// A drill on the off-tangent join itself is still unsupported. Keep the existing
/// rip from the edge to the opening, including on a translated copy (#40049).
#[test]
fn a_drill_on_an_off_tangent_round_keeps_the_rip() {
    for (outer, inner) in ROUNDED_L {
        let volumes = [false, true].map(|moved| {
            let mut s = drilled_l(outer, inner, false);
            if moved {
                run(&mut s, "solid.move", json!({"bodies": ["S"], "translate": [80, -55, 12]}));
            }
            run(&mut s, "sheet.recognize", json!({"body": "S", "rule": "T"}));
            let m = run(&mut s, "inspect.measure", json!({}));
            assert_eq!(m["body_count"], 1);
            assert_eq!(m["bodies"][0]["closed"].as_bool(), Some(true));
            assert_eq!(m["bodies"][0]["kernel"]["shells"], 1);
            let pattern = flat(&mut s);
            assert_eq!(pattern["outline"].as_array().map(Vec::len), Some(1));
            assert_eq!(pattern["cutouts"].as_array().map(Vec::len), Some(0));
            // The opening joins the perimeter halfway down the 100 mm extrusion.
            let rim = pattern["outline"][0].as_array().expect("flat outline");
            let y = |p: &Value| p[1].as_f64().expect("ordinate");
            let bottom = rim.iter().map(y).fold(f64::INFINITY, f64::min);
            assert!(rim.iter().any(|p| (y(p) - bottom - 50.0).abs() <= 3.0));
            m["total"]["volume_mm3"].as_f64().expect("folded volume")
        });
        assert!((volumes[0] - volumes[1]).abs() < 1e-6, "{outer:?}: {volumes:?}");
    }
}

/// #42998: a drill on a tangent seam belongs to the wall as drawn, even
/// when the other bend moves that wall. The 3-4-5 points give exact tangency.
#[test]
fn a_seam_drill_keeps_its_place_when_a_round_moves_the_wall() {
    let exact = ([39.8, 5.4], [38.6, 6.3]);
    let nine = ([38.545_941_546, 3.954_058_454], [37.485_281_374, 5.014_718_626]);
    for ((outer, inner), with_return, moved) in [
        (exact, false, false),
        (exact, false, true),
        (exact, true, false),
        (nine, false, false),
        (ROUNDED_L[0], true, false),
        (ROUNDED_L[1], true, false),
    ] {
        let mut s = drilled_l(outer, inner, with_return);
        if moved {
            run(&mut s, "solid.move", json!({"bodies": ["S"], "translate": [80, -55, 12]}));
        }
        run(&mut s, "sheet.recognize", json!({"body": "S", "rule": "T"}));
        let pattern = flat(&mut s);
        assert_eq!(pattern["outline"].as_array().map(Vec::len), Some(1));
        assert_eq!(pattern["cutouts"].as_array().map(Vec::len), Some(1));
        let circles = flat_circles(&mut s);
        let &[(radius, center)] = circles.as_slice() else { panic!("expected a circle at {outer:?}, return {with_return}, moved {moved}") };
        assert!((radius - 3.0).abs() < 1e-7);
        let ends = pattern["outline"][0].as_array().expect("flat outline");
        let offset = |i: usize| ends.iter().map(|p| (p[i].as_f64().expect("coordinate") - center[i]).abs()).fold(f64::INFINITY, f64::min);
        // To the nearer end, 29 mm of flat or a 30 mm return and a
        // quarter circle on the middle surface at radius 12 + 1.5 / 2.
        let distance = if with_return { 30.0 + FRAC_PI_2 * 12.75 } else { 29.0 };
        assert!((offset(0) - distance).abs() < 1e-7 && (offset(1) - 50.0).abs() < 1e-7, "{outer:?}: {center:?}");
    }
}

#[test]
fn a_roll_seam_drill_follows_its_panel_through_a_fold_and_an_edit() {
    // The fold replaces a strip at K = 0.44 with an annular sector at mid-thickness.
    // This change in volume is independent of the drills and of which side stays.
    for fixed in [-27, -8] {
        let mut s = drilled_roll(2.0, "2 mm", 2, 5, &[45, 15]);
        let before = volume(&mut s);
        let bent = |angle: f64| before + 60.0 * 2.0 * (0.5 - 0.44) * 2.0 * angle.to_radians();
        run(&mut s, "sheet.recognize", json!({"body": "P"}));
        run(&mut s, "sheet.fold", json!({"name": "Folded", "points": [[-15, 22, 0], [-15, 22, 60]], "fixed": [fixed, 22, 12], "angle": "45 deg"}));
        assert!((volume(&mut s) - bent(45.0)).abs() < 1e-6);
        let saved = s.doc.to_json();
        let mut again = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
        run(&mut again, "timeline.edit", json!({"feature": "Folded", "set": {"angle": "60 deg"}}));
        assert!((volume(&mut again) - bent(60.0)).abs() < 1e-6);
        run(&mut again, "sheet.unfold", json!({}));
        assert_eq!(flat_circles(&mut again).len(), 2);
        assert!((volume(&mut again) - 2.0 * (60.0 * (30.0 + 21.0 * PI) - 50.0 * PI)).abs() < 1e-6);
        run(&mut again, "sheet.refold", json!({}));
        assert!((volume(&mut again) - bent(60.0)).abs() < 1e-6);
    }
}

#[test]
fn a_roll_seam_drill_must_clear_the_bend_zone() {
    let mut s = drilled_roll(2.0, "2 mm", -2, 3, &[30]);
    run(&mut s, "sheet.recognize", json!({"body": "P"}));
    let before = volume(&mut s);
    let fold = |x: f64| json!({"points": [[x, 22, 0], [x, 22, 60]], "position": "end", "fixed": [-27, 22, 12], "angle": "45 deg"});
    // Across the circle and just touching it, even though its arc starts clear.
    for x in [-2.0, -5.0] {
        let e = s.execute("sheet.fold", &fold(x)).unwrap_err().to_string();
        assert!(e.contains("drilled hole"), "{e}");
        assert!((volume(&mut s) - before).abs() < 1e-6);
    }
    run(&mut s, "sheet.fold", fold(-5.1));
    assert_eq!(flat_circles(&mut s).len(), 1);
}

#[test]
fn a_roll_seam_drill_accepts_rounded_thickness_but_not_a_change_of_gauge() {
    let mut s = drilled_roll(2.0 / 3.0, "2/3 mm", 0, 3, &[30]);
    let before = volume(&mut s);
    run(&mut s, "sheet.recognize", json!({"body": "P"}));
    assert!((volume(&mut s) - before).abs() < 1e-6);
    assert_eq!(flat_circles(&mut s).len(), 1);
    let mut changed = drilled_roll(2.0, "1.5 mm", 0, 3, &[30]);
    let v = run(&mut changed, "sheet.recognize", json!({"body": "P"}));
    assert!(v["warning"].as_str().is_some_and(|w| w.contains("1.500 mm")));
    assert!(flat_circles(&mut changed).is_empty());
}

#[test]
fn a_roll_seam_drill_cannot_nick_the_hem_behind_the_strip() {
    let mut s = drilled_roll(2.0, "2 mm", 2, 5, &[30]);
    let mut plain = drilled_roll(2.0, "2 mm", 2, 5, &[]);
    let removed = volume(&mut plain) - volume(&mut s);
    let hem = |gap: f64| json!({"edges": [[-30, 22, 30]], "length": 30, "gap": gap});
    run(&mut s, "sheet.recognize", json!({"body": "P"}));
    let before = volume(&mut s);
    let e = s.execute("sheet.hem", &hem(0.1)).unwrap_err().to_string();
    assert!(e.contains("drilled hole"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-6);
    run(&mut plain, "sheet.recognize", json!({"body": "P"}));
    for sheet in [&mut s, &mut plain] {
        run(sheet, "sheet.hem", hem(2.0));
    }
    assert!((volume(&mut plain) - volume(&mut s) - removed).abs() < 1e-6);
}

#[test]
fn a_roll_seam_drill_lasts_only_while_its_rim_survives() {
    // Enlarging in the flat replaces the whole drill. A partial overlap or a
    // separate cut on the strip leaves the drill's curved-side wall intact.
    for (x, r) in [(0, 4), (-3, 2), (-8, 1)] {
        let mut s = drilled_roll(2.0, "2 mm", 0, 3, &[30]);
        let before = volume(&mut s);
        run(&mut s, "sheet.recognize", json!({"body": "P"}));
        run(&mut s, "sheet.unfold", json!({}));
        let flat_before = volume(&mut s);
        run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [x, 10, 30], "axis": "Y", "operation": "cut"}));
        let after = volume(&mut s);
        assert!(after < flat_before);
        run(&mut s, "sheet.refold", json!({}));
        let want = if x == 0 { after } else { before - (flat_before - after) };
        assert!((volume(&mut s) - want).abs() < 1e-6);
    }
}

/// Two half pipes joined by flats really do close a ring of smooth seams. One seam
/// still opens by the rule's gap, half on the plane and half on the outer cylinder.
#[test]
fn a_closed_ring_of_planes_and_rolls_still_opens() {
    let mut s = Session::default();
    rule(&mut s, "R", 2.0, 0.44, 2.0, 2.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for a in [22, 20] {
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, -a], "through": [a, 0], "end": [0, a]}));
    }
    for a in [22, 20] {
        run(&mut s, "sketch.arc.three_point", json!({"start": [-30, a], "through": [-30 - a, 0], "end": [-30, -a]}));
    }
    for y in [22, -22, 20, -20] {
        run(&mut s, "sketch.line", json!({"points": [[0, y], [-30, y]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 60, "body_name": "P"}));
    run(&mut s, "sheet.recognize", json!({"body": "P"}));
    // The roll develops at its neutral radius, 21 mm. The millimetre removed at 22
    // therefore takes 21/22 mm off the flat.
    let width = 60.0 + 42.0 * PI - 1.0 - 21.0 / 22.0;
    assert!(same_size(flat_size(&mut s), (width, 60.0), 1e-6));
}

/// Through the commands, as the app runs them: `sheet.recognize` makes the body
/// its folded sheet, which this channel already is, rolls and all (its corners six thicknesses
/// inside, past a bend's), so it keeps its volume; and `sheet.flat_pattern` shows its flat, its
/// rolls counted with their lines. The flat survives saving and reopening the design. (A bent
/// channel is sheet metal already: Recognize reads it, #6748; Convert makes each face a panel.)
#[test]
fn a_conversion_shows_in_the_flat_pattern() {
    let (t, k, r) = (2.0, 0.4, 12.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, 2.0, 0.5);
    bent_section(&mut s, &[(0.0, 30.0), (0.0, 0.0), (80.0, 0.0), (80.0, 30.0)], t, r, 60.0);
    let section = |s: &Session| s.model.state().bodies.iter().find(|b| b.name == "Section").map_or(f64::NAN, |b| fine_volume(&b.body));
    let modeled = section(&s);
    run(&mut s, "sheet.recognize", json!({"body": "Section"}));
    assert!(s.model.results.iter().all(|x| x.error.is_none()), "{:?}", s.model.results.iter().map(|x| &x.error).collect::<Vec<_>>());
    let sheet = section(&s);
    assert!((sheet - modeled).abs() < 1e-6 * modeled, "the folded sheet is the channel: {sheet} vs {modeled}");
    // Each roll laid out at mid-thickness (K 0.5, not the rule's 0.4), 12 + 0.5 · 2 = 13 from its
    // axis: 2 · (30 − 14) + (80 − 28) + π · 13 = 124.840704 by 60.
    let across = 2.0 * (30.0 - (r + t)) + (80.0 - 2.0 * (r + t)) + PI * (r + 0.5 * t);
    let flat = run(&mut s, "sheet.flat_pattern", json!({"body": "Section"}));
    let size = |f: &Value| (f["flat_size_mm"][0].as_f64().unwrap_or(0.0), f["flat_size_mm"][1].as_f64().unwrap_or(0.0));
    let (w, h) = size(&flat);
    assert!(same_size((w.max(h), w.min(h)), (across, 60.0), 1e-6), "{flat}");
    assert!(flat["rolls"] == json!(2) && flat["bends"] == json!([]), "{flat}");
    assert_eq!(flat["roll_lines"].as_array().map(Vec::len), Some(6), "each roll's start, end and middle: {flat}");
    let saved = s.doc.to_json();
    assert!(saved.contains("\"sheet_recognize\""), "the feature saves as a recognition");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
    assert_eq!(size(&run(&mut reopened, "sheet.flat_pattern", json!({"body": "Section"}))), (w, h));
}

/// Through the commands: a ring of bends in a shelled tube (recognized, #6748) is refused, naming
/// its edge, and with one corner left unpicked the flat lists the other three as bends. Converting,
/// skipped faces are refused beside picked ones (the sheet is then only the picked faces), and a
/// material side is inside or outside.
#[test]
fn a_ring_through_the_commands_is_refused_and_picked_faces_skip_none() {
    let (t, k, r) = (2.0, 0.44, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "body_name": "Tube"}));
    run(&mut s, "solid.shell", json!({"faces": [[50, 30, 40], [50, 30, 0]], "thickness": t}));
    let corners = [[100.0, 0.0, 20.0], [100.0, 60.0, 20.0], [0.0, 60.0, 20.0], [0.0, 0.0, 20.0]];
    match s.execute("sheet.recognize", &json!({"body": "Tube", "bends": corners})) {
        Err(e) => assert!(e.to_string().contains("closes a ring"), "{e}"),
        Ok(v) => panic!("a ring of four bends converts: {v}"),
    }
    for bad in [
        json!({"body": "Tube", "face": [50, 0, 20], "skip": [[50, 0, 20]]}),
        json!({"body": "Tube", "faces": [[50, 0, 20]], "skip": [[50, 60, 20]]}),
        json!({"body": "Tube", "face": [50, 0, 20], "direction": "both"}),
        json!({"body": "Tube", "direction": "both"}),
        json!({"body": "Tube", "direction": 5}),
    ] {
        assert!(s.execute("sheet.convert", &bad).is_err(), "{bad}");
    }
    run(&mut s, "sheet.recognize", json!({"body": "Tube", "bends": &corners[..3]}));
    let flat = run(&mut s, "sheet.flat_pattern", json!({"body": "Tube"}));
    let bends = flat["bends"].as_array().cloned().unwrap_or_default();
    assert!(bends.len() == 3 && bends.iter().all(|b| (b["angle_deg"].as_f64().unwrap_or(0.0) - 90.0).abs() < 1e-9), "{flat}");
}

/// #29448: a face that can't be a panel is refused by its name as well as a point on its edge
/// (which the face beside it shares), and that name passed back as `skip` leaves it out.
#[test]
fn a_refused_face_is_named_so_skip_can_leave_it_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 10, "body_name": "Body1"}));
    run(&mut s, "solid.sphere", json!({"center": [20, 20, 10], "diameter": 20, "operation": "join"}));
    let refused = s.execute("sheet.convert", &json!({"body": "Body1"})).unwrap_err().to_string();
    assert!(refused.contains("is not developable. Skip it (`"), "{refused}");
    let name = refused.split("Skip it (`").nth(1).and_then(|r| r.split('`').next()).unwrap_or_default().to_string();
    assert!(refused.contains(&format!("the face `{name}` at (")), "{refused}");
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}));
    assert!(faces.to_string().contains(&format!("\"{name}\"")), "{name} is no face of model.faces: {faces}");
    if let Err(again) = s.execute("sheet.convert", &json!({"body": "Body1", "skip": [name]})) {
        assert!(!again.to_string().contains(&format!("`{name}`")), "skipping `{name}`: {again}");
    }
}

/// The faces a refusal tells the user to skip are named as well (#29448's sibling refusals): the
/// point given for each is on its edge, which the face beside it shares, so given back as `skip`
/// it may leave out that face instead. The block 20 x 20 x 1:
/// - whole, under a rule 0.45 thick (gap 0.1), its four sides are left no material (each mitred in
///   0.45 + 0.1/√2 = 0.520711 from both long edges, 1.041421 > 1): their points are the block's
///   vertical corner edges, each two sides', and skipping those points skipped one side twice and
///   left another. Skipped by the names given, the top and the bottom are two panels, 0.45 + 0.45
///   = 0.9 < 1 apart: no overlap.
/// - its four sides skipped, under a rule 0.6 thick, the top and the bottom overlap (z 0.4 … 0.6);
///   the bottom's point (0, 10, 0) is on its edge with the skipped −x side. Skipping either name
///   given leaves one panel.
#[test]
fn the_faces_a_refusal_says_to_skip_are_named_so_skip_leaves_them_out() {
    let names_in = |e: &str, after: &str| -> Vec<String> {
        e.split(after)
            .nth(1)
            .and_then(|r| r.split(')').next())
            .map_or_else(Vec::new, |r| r.split(", ").map(|n| n.trim_matches('`').to_string()).collect())
    };
    let mut s = Session::default();
    thin_block(&mut s);
    rule(&mut s, "Thin", 0.45, TEST.k_factor, 0.45, 0.1);
    let refused = s.execute("sheet.convert", &json!({"body": "Block"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.matches("the panel from the face at").count() == 4 && refused.contains("leave it no material"), "{refused}");
    let sides = names_in(&refused, "skip those faces (");
    let distinct: std::collections::BTreeSet<&String> = sides.iter().collect();
    assert!(sides.len() == 4 && distinct.len() == 4, "four sides, each named: {refused}");
    run(&mut s, "sheet.convert", json!({"body": "Block", "skip": sides}));
    let st = s.model.state();
    assert_eq!(st.surface_sheets.first().map(|k| k.sheet.panels.len()), Some(2), "the top and the bottom");

    let mut s = Session::default();
    thin_block(&mut s);
    rule(&mut s, "Thick", 0.6, TEST.k_factor, 0.6, 0.6);
    let sides = json!([[10.0, 0.0, 0.5], [20.0, 10.0, 0.5], [10.0, 20.0, 0.5], [0.0, 10.0, 0.5]]);
    let refused = s.execute("sheet.convert", &json!({"body": "Block", "skip": sides})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("overlap at (10.000, 10.000, 0.500)"), "{refused}");
    let panels = names_in(&refused, "Skip one of the faces (");
    assert_eq!(panels.len(), 2, "both panels named: {refused}");
    for name in panels {
        let mut t = Session::default();
        thin_block(&mut t);
        rule(&mut t, "Thick", 0.6, TEST.k_factor, 0.6, 0.6);
        let mut skip = sides.as_array().cloned().unwrap_or_default();
        skip.push(json!(name));
        run(&mut t, "sheet.convert", json!({"body": "Block", "skip": skip}));
        assert_eq!(t.model.state().surface_sheets.first().map(|k| k.sheet.panels.len()), Some(1), "skipping `{name}`");
    }
}

/// A block 20 x 20 x 1 on XY, its corner at the origin.
fn thin_block(s: &mut Session) {
    run(s, "solid.box", json!({"length": 20, "width": 20, "height": 1, "body_name": "Block"}));
}

/// Convert takes every face as it is, however thin the body (#6748): a block 20 x 20 x 1 under a
/// rule 0.1 thick, gap 0.1, is six panels parted by twelve rips, never one sheet (no ratio of its
/// sizes says what the user meant; Recognize reads a body as sheet metal). Each panel is its face
/// with the rule's 0.1 inside it, cut back square from each of its four edges by the mitre,
/// T + g/√2 = 0.1 + 0.1/√2 = 0.170711 (a square corner turning toward the material): the top and
/// the bottom (20 − 2·0.170711)² = 19.658579² = 386.459714 mm² each, the four sides 19.658579 ×
/// (1 − 2·0.170711) = 19.658579 × 0.658579 = 12.946720 mm² each. The flat is the six pieces laid
/// apart, 2·386.459714 + 4·12.946720 = 824.706309 mm²; folded, each panel is its flat 0.1 thick,
/// 0.1 × 824.706309 = 82.470631 mm³.
#[test]
fn a_thin_block_converts_to_six_panels_parted_by_rips() {
    let (t, gap) = (0.1, 0.1);
    let mut s = Session::default();
    rule(&mut s, "Foil", t, TEST.k_factor, t, gap);
    thin_block(&mut s);
    let c = convert(&s, "Block", ConvertRule { thickness: t, bend_radius: t, gap, ..TEST }, &[], &[], false).unwrap_or_else(|e| panic!("{e}"));
    let ripped = c.sheet.joints.iter().filter(|j| matches!(j.kind, solidcraft_feature_sheet_metal::JointKind::Rip(_))).count();
    assert_eq!((c.sheet.panels.len(), ripped, c.development.zones.len(), c.development.pieces.len()), (6, 12, 0, 6));
    assert!(c.thickness == t && c.own_thickness.is_none(), "the rule's thickness, none read off the body");
    let cut = t + gap / SQRT_2;
    let flat = 2.0 * (20.0 - 2.0 * cut).det_powi(2) + 4.0 * (20.0 - 2.0 * cut) * (1.0 - 2.0 * cut);
    assert!((flat - 824.706309).abs() < 1e-6, "{flat}");
    assert!((area(&c) - flat).abs() < 1e-9 * flat, "{} vs {flat}", area(&c));
    let (v, _) = folded(&c);
    assert!((v - t * flat).abs() < 1e-8 * t * flat, "{v} vs {}", t * flat);
    // Through the command, as the app runs it: the same six panels and twelve rips.
    run(&mut s, "sheet.convert", json!({"body": "Block"}));
    assert_eq!(rips(&s), 12);
    let v = body_volume(&s, "Block");
    assert!((v - t * flat).abs() < 1e-8 * t * flat, "{v} vs {}", t * flat);
}

/// Panels whose material would overlap are refused, naming them, from the folded panels
/// themselves (#6748), never from a ratio of the body's sizes. The block 20 x 20 x 1 with its four
/// sides skipped is its top and its bottom, 1 apart, each with the rule's thickness inside it:
/// - 0.4 thick, the top's material is z 0.6 … 1 and the bottom's 0 … 0.4, 0.2 apart: two panels,
///   2 × 20 × 20 × 0.4 = 320 mm³;
/// - 0.6 thick, they share z 0.4 … 0.6 over the whole 20 x 20 (20 × 20 × 0.2 = 80 mm³, about
///   (10, 10, 0.5)): refused, naming both panels and where they meet, and the design keeps no sheet;
/// - 0.6 thick with the material outside the faces, the top's is z 1 … 1.6 and the bottom's
///   −0.6 … 0: two panels, 2 × 20 × 20 × 0.6 = 480 mm³.
#[test]
fn panels_whose_material_would_overlap_are_refused_naming_them() {
    let sides = [[10.0, 0.0, 0.5], [20.0, 10.0, 0.5], [10.0, 20.0, 0.5], [0.0, 10.0, 0.5]];
    let mut s = Session::default();
    thin_block(&mut s);
    let of = |t: f64| ConvertRule { thickness: t, bend_radius: t, gap: t, ..TEST };
    let apart = convert(&s, "Block", of(0.4), &[], &sides, false).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((apart.sheet.panels.len(), apart.sheet.joints.len()), (2, 0));
    let (v, _) = folded(&apart);
    assert!((v - 320.0).abs() < 1e-8 * 320.0, "{v}");
    let e = convert(&s, "Block", of(0.6), &[], &sides, false).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.matches("the panel from the face at").count() == 2 && e.contains("overlap at (10.000, 10.000, 0.500)"), "{e}");
    let outside = convert(&s, "Block", of(0.6), &[], &sides, true).unwrap_or_else(|e| panic!("{e}"));
    let (v, _) = folded(&outside);
    assert!((v - 480.0).abs() < 1e-8 * 480.0, "{v}");
    // Through the command: refused, and the block stays as it was.
    rule(&mut s, "Thick", 0.6, TEST.k_factor, 0.6, 0.6);
    let e = s.execute("sheet.convert", &json!({"body": "Block", "skip": sides})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("overlap at (10.000, 10.000, 0.500)"), "{e}");
    assert!(s.model.state().surface_sheets.is_empty());
}

/// The whole block 20 x 20 x 1, all six faces, under a rule 0.6 thick (gap 0.1) is refused by
/// the names of its four sides, before any solid is made of them: each rip mitres a panel in
/// 0.6 + 0.1/√2 = 0.670711 from its edge, and a side, 1 tall, loses that from both its long
/// edges, 2 × 0.670711 = 1.341421 > 1: its outline turns inside out, no material. (The top and
/// the bottom keep 20 − 1.341421 = 18.658579 square each; their material would also meet.)
#[test]
fn a_whole_thin_block_under_a_thick_rule_is_refused_naming_its_sides() {
    let mut s = Session::default();
    thin_block(&mut s);
    let rule = ConvertRule { thickness: 0.6, bend_radius: 0.6, gap: 0.1, ..TEST };
    let e = convert(&s, "Block", rule, &[], &[], false).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.matches("the panel from the face at").count() == 4 && e.contains("leave it no material"), "{e}");
}

/// A plate is sheet metal already (#22938): Convert of the whole plate 199 x 85 x 2 under the
/// default rule, 2.5 thick, is refused by its four sides, each 2 tall and mitred in 2.5 from both
/// its long edges, as any thin block under a thicker rule is. The refusal says the body is sheet
/// metal 2 thick already, as Recognize reads it, and points to Recognize; nothing is made.
#[test]
fn a_plate_converted_whole_is_refused_pointing_to_recognize() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 199, "width": 85, "height": 2, "body_name": "Plate"}));
    let e = s.execute("sheet.convert", &json!({"body": "Plate"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.matches("the panel from the face at").count() == 4 && e.contains("leave it no material"), "{e}");
    assert!(e.contains("The body is sheet metal 2.000 mm thick already: Recognize it instead"), "{e}");
    assert!(s.model.state().surface_sheets.is_empty());
}

/// The shapes of corner relief a rule can ask for.
const SHAPES: [(&str, ReliefShape); 4] =
    [("notch", ReliefShape::Notch), ("round", ReliefShape::Round), ("rectangular", ReliefShape::Rectangular), ("tear", ReliefShape::Tear)];

/// Today's Convert of a box `size` big at `corner`, shelled 2 thick with its top open, its floor
/// edges bent under the test rule with a corner relief of `shape` 8 across: the folded sheet's
/// volume.
fn todays_tray(shape: &str, corner: [f64; 3], size: [f64; 3]) -> f64 {
    let mut s = Session::default();
    relief_rule(&mut s, shape);
    let ([x, y, z], [l, w, h]) = (corner, size);
    run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h, "corner": corner, "body_name": "Tray"}));
    run(&mut s, "solid.shell", json!({"faces": [[x + l / 2.0, y + w / 2.0, z + h]], "thickness": 2.0}));
    let floor = [[x + l / 2.0, y, z], [x + l, y + w / 2.0, z], [x + l / 2.0, y + w, z], [x, y + w / 2.0, z]];
    let out = run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [x + l / 2.0, y + w / 2.0, z], "bends": floor}));
    assert!(out["warning"].is_null(), "{shape}: {out}");
    s.model.state().bodies.iter().find(|b| b.name == "Tray").map_or(f64::NAN, |b| fine_volume(&b.body))
}

/// The flat of the tray a box l x w x h drawn outside makes under the test rule with notched
/// corners: its floor between the bends' tangent lines, R + T in from the sharps; its bends BA
/// wide, meeting at the floor's corners; its walls cut back g/√2 + T from each corner.
fn notched_tray_flat(l: f64, w: f64, h: f64) -> f64 {
    let (t, r, k, gap) = (TEST.thickness, TEST.bend_radius, TEST.k_factor, TEST.gap);
    let (s, ba, cut) = (r + t, FRAC_PI_2 * (r + k * t), t + gap / SQRT_2);
    (l - 2.0 * s) * (w - 2.0 * s) + ba * 2.0 * ((l - 2.0 * s) + (w - 2.0 * s)) + (h - s) * 2.0 * ((l - 2.0 * cut) + (w - 2.0 * cut))
}

/// The centers of the flat's round reliefs of radius `r`: its arcs of that radius, one center
/// for each.
fn relief_centers(c: &SurfaceConversion, r: f64) -> Vec<cad_values::Vec2> {
    let mut centers: Vec<cad_values::Vec2> = Vec::new();
    for region in c.flat().unwrap_or_else(|e| panic!("{e}")) {
        for seg in std::iter::once(&region.outer).chain(&region.holes).flat_map(|l| &l.segs) {
            if let cad_values::Seg2::Arc { center, radius, .. } = *seg
                && (radius - r).abs() < 1e-6
                && !centers.iter().any(|q| q.dist(center) < 1e-6)
            {
                centers.push(center);
            }
        }
    }
    centers
}

/// A body becomes one sheet however it was drawn: the shelled tray (recognized, #6748), the block
/// drawn from outside and its cavity drawn from inside with the material out (converted) fold to
/// one solid, whatever the rule's corner relief, and the block with its material outside to the
/// tray a box T bigger all round makes. Notched, that is the solid today's Convert makes from the
/// tray's outside, and the flanged tray's flat.
#[test]
fn a_body_folds_into_one_sheet_however_it_is_drawn() {
    let top = [[50.0, 30.0, 30.0]];
    let cavity_floor = [[50.0, 2.0, 2.0], [98.0, 30.0, 2.0], [50.0, 58.0, 2.0], [2.0, 30.0, 2.0]];
    let mut shelled = Session::default();
    tray(&mut shelled, TEST.thickness);
    let mut block = Session::default();
    run(&mut block, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"}));
    let mut cavity = Session::default();
    run(&mut cavity, "solid.box", json!({"length": 96, "width": 56, "height": 28, "corner": [2, 2, 2], "body_name": "Cavity"}));
    for (name, shape) in SHAPES {
        let rule = ConvertRule { corner_relief: shape, ..TEST };
        let drawn = [
            ("shelled", recognize(&shelled, "Tray", rule, &BOTTOM_EDGES, &[])),
            ("inside", convert(&block, "Block", rule, &BOTTOM_EDGES, &top, false)),
            ("outside", convert(&cavity, "Cavity", rule, &cavity_floor, &top, true)),
        ];
        let mut one: Option<(f64, f64)> = None;
        for (what, c) in drawn {
            let c = c.unwrap_or_else(|e| panic!("{name} {what}: {e}"));
            assert!(c.notes.is_empty(), "{name} {what}: {:?}", c.notes);
            let (v, a) = (folded(&c).0, area(&c));
            let (v0, a0) = *one.get_or_insert((v, a));
            // A torn end folds to chains within 1e-7 mm of its curve, each drawing's a little
            // differently.
            let within = if shape == ReliefShape::Tear { 1e-8 } else { 1e-9 };
            assert!((v - v0).abs() < within * v0 && (a - a0).abs() < 1e-6 * a0, "{name} {what}: {v} {a} vs {v0} {a0}");
        }
        let bigger = convert(&block, "Block", rule, &BOTTOM_EDGES, &top, true).unwrap_or_else(|e| panic!("{name} bigger: {e}"));
        if shape == ReliefShape::Notch {
            for (what, c, volume, flat) in [
                (
                    "shelled",
                    recognize(&shelled, "Tray", rule, &BOTTOM_EDGES, &[]),
                    todays_tray(name, [0.0; 3], [100.0, 60.0, 30.0]),
                    notched_tray_flat(100.0, 60.0, 30.0),
                ),
                ("bigger", Ok(bigger), todays_tray(name, [-2.0; 3], [104.0, 64.0, 32.0]), notched_tray_flat(104.0, 64.0, 32.0)),
            ] {
                let c = c.unwrap_or_else(|e| panic!("{what}: {e}"));
                let (v, _) = folded(&c);
                assert!((v - volume).abs() < 1e-9 * volume, "{what}: folded {v} vs today's {volume}");
                assert!((area(&c) - flat).abs() < 1e-6 * flat, "{what}: flat {} vs {flat}", area(&c));
            }
        }
    }
}

/// A corner relief belongs to the corner, not to any sheet round it: in a shelled tray
/// (recognized, #6748) whose walls are larger than its floor, as in a shallow one, each of the
/// four corners gets a round relief centered where its two bends' center lines cross, BA / 2 out
/// from the floor's tangent lines both ways, so their centers stand 92 + BA by 52 + BA apart.
#[test]
fn a_corner_relief_belongs_to_the_corner_whichever_sheet_is_largest() {
    let ba = FRAC_PI_2 * (TEST.bend_radius + TEST.k_factor * TEST.thickness);
    let rule = ConvertRule { corner_relief: ReliefShape::Round, ..TEST };
    for height in [30.0, 120.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": height, "body_name": "Tray"}));
        run(&mut s, "solid.shell", json!({"faces": [[50, 30, height]], "thickness": TEST.thickness}));
        let c = recognize(&s, "Tray", rule, &BOTTOM_EDGES, &[]).unwrap_or_else(|e| panic!("{height}: {e}"));
        assert!(c.notes.is_empty() && c.sheet.corners.len() == 4, "{height}: {:?} {:?}", c.notes, c.sheet.corners);
        let centers = relief_centers(&c, rule.corner_relief_size / 2.0);
        assert_eq!(centers.len(), 4, "{height}: {centers:?}");
        let mut b = solidcraft_geom::Aabb2::EMPTY;
        for p in &centers {
            b = b.union(&solidcraft_geom::Aabb2 { min: *p, max: *p });
        }
        let got = (b.size().x.max(b.size().y), b.size().x.min(b.size().y));
        assert!(same_size(got, (92.0 + ba, 52.0 + ba), 1e-6), "{height}: {got:?}");
        folded(&c);
    }
}

/// A plate with a wall along its whole edge y = 0 and one on its edge x = 100 from y = 0 to 30
/// only, 2 thick throughout and recognized (#6748): the shorter wall bends only where it stands,
/// and where it ends beside more of the plate the plate gets the rule's bend relief. Notched where
/// the walls meet, the bends are 96 and 26 long, the flat is a flanged sheet's, and the folded
/// sheet holds the metal that flat folds to.
#[test]
fn a_shorter_wall_bends_where_it_stands_beside_its_bend_relief() {
    let (t, r, k) = (2.0, 2.0, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let mut s = Session::default();
    relief_rule(&mut s, "notch");
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 2, "height": 30, "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 30, "height": 30, "corner": [98, 0, 0], "operation": "join", "targets": ["Part"]}));
    let bends = [[50.0, 0.0, 0.0], [100.0, 15.0, 0.0]];
    let c = recognize(&s, "Part", TEST, &bends, &[]).unwrap_or_else(|e| panic!("{e}"));
    assert!(c.notes.is_empty(), "{:?}", c.notes);
    let mut lengths: Vec<f64> = c.development.zones.iter().map(|z| z.near[0].dist(z.near[1])).collect();
    lengths.sort_by(f64::total_cmp);
    assert!(lengths.len() == 2 && (lengths[0] - 26.0).abs() < 1e-9 && (lengths[1] - 96.0).abs() < 1e-9, "{lengths:?}");
    // The plate less the setbacks and the bend relief (2 by 5), the walls 26 high from the
    // corner's closed end, and the bends.
    let cut = t + 0.5 / SQRT_2;
    let flat = 100.0 * 56.0 - 4.0 * 26.0 - 10.0 + 26.0 * ((100.0 - cut) + (30.0 - cut)) + ba * 122.0;
    assert!((area(&c) - flat).abs() < 1e-6 * flat, "{} vs {flat}", area(&c));
    // A sheet's metal is its thickness times its middle surface's area. The flat is drawn at the
    // neutral surface, so each bend's middle runs t (1/2 - k) wider than its zone per radian.
    let (v, _) = folded(&c);
    let want = t * (flat + FRAC_PI_2 * t * (0.5 - k) * 122.0);
    assert!((v - want).abs() < 1e-8 * want, "{v} vs {want}");
}

/// An icosahedron, edge 50, as a solid body.
fn icosahedron() -> (solidcraft_doc::ModelBody, Vec<Vec3>, Vec<[usize; 3]>) {
    use solidcraft_kernel::{EdgeSpec, FaceSpec, SurfSpec};
    let g = (1.0 + 5f64.sqrt()) / 2.0;
    let mut v = Vec::new();
    for a in [-1.0, 1.0] {
        for b in [-g, g] {
            v.extend([Vec3::new(0.0, a, b), Vec3::new(a, b, 0.0), Vec3::new(b, 0.0, a)]);
        }
    }
    let v: Vec<Vec3> = v.into_iter().map(|p| p * 25.0).collect();
    let close = |a: Vec3, b: Vec3| (a.dist(b) - 50.0).abs() < 1e-6;
    let mut faces = Vec::new();
    for i in 0..12 {
        for j in i + 1..12 {
            for k in j + 1..12 {
                if close(v[i], v[j]) && close(v[j], v[k]) && close(v[i], v[k]) {
                    let n = (v[j] - v[i]).cross(v[k] - v[i]);
                    faces.push(if n.dot(v[i] + v[j] + v[k]) > 0.0 { [i, j, k] } else { [i, k, j] });
                }
            }
        }
    }
    assert_eq!(faces.len(), 20);
    let specs: Vec<FaceSpec> = faces
        .iter()
        .map(|f| FaceSpec {
            loops: vec![(0..3).map(|e| EdgeSpec::Line { a: v[f[e]], b: v[f[(e + 1) % 3]] }).collect()],
            surface: SurfSpec::Plane,
            probe: None,
        })
        .collect();
    let body = solidcraft_kernel::sew(&specs).unwrap_or_else(|e| panic!("{e}"));
    (solidcraft_doc::ModelBody::new("Ico".into(), body, 0), v, faces)
}

/// An icosahedron converted whole, its faces bent along a spanning tree of them and every other
/// edge cut open. A triangle's sides slant across its bends' tangent lines, and its bends still
/// run their whole edges, to the corners: wherever two of them meet on a face a round relief is
/// cut, and the sheet folds.
#[test]
fn an_icosahedron_bends_whole_edges_to_its_corners() {
    let (mb, v, faces) = icosahedron();
    let mut seen = vec![false; faces.len()];
    seen[0] = true;
    let mut queue = std::collections::VecDeque::from([0usize]);
    let (mut picks, mut tree) = (Vec::new(), Vec::new());
    while let Some(f) = queue.pop_front() {
        for (g, other) in faces.iter().enumerate() {
            let shared: Vec<usize> = faces[f].iter().copied().filter(|p| other.contains(p)).collect();
            if !seen[g] && shared.len() == 2 {
                seen[g] = true;
                queue.push_back(g);
                picks.push((v[shared[0]] + v[shared[1]]) * 0.5);
                tree.push((shared[0], shared[1]));
            }
        }
    }
    // Two bends meet on a face at each of its corners whose two sides there are both bends of the
    // tree: every one of those corners is the two bends', each relieved, whichever bend comes
    // first (a bend's end can be in two of them, one on each of its faces). By hand, round each
    // of the 12 vertices (numbered as `v`), its five edges in turn, B a bend of this tree:
    // - 0, 1, 2, 6, 7 and 8: B B B . B, four bends in one run round the gap, 3 faces between two
    //   of them each: 18;
    // - 3, 4, 5 and 11: three bends, two of them side by side (. B B . B and the like): 1 each, 4;
    // - 10: B . . B ., two bends apart: 0; 9: no bend: 0.
    // That is 22 corners, from the 38 ends of the 19 bends; the 12 middle ends of the six runs of
    // four are in two corners each. (Paired off one end at a time in the bends' order, as before,
    // only 10 were.)
    let bend = |a: usize, b: usize| tree.iter().any(|&(x, y)| (x, y) == (a, b) || (x, y) == (b, a));
    let corners: usize = faces.iter().map(|f| (0..3).filter(|&i| bend(f[i], f[(i + 1) % 3]) && bend(f[i], f[(i + 2) % 3])).count()).sum();
    assert_eq!(corners, 22);
    let c = convert_surfaces(
        &mb,
        &fixed(ConvertRule { corner_relief: ReliefShape::Round, ..TEST }),
        &picks,
        SheetFaces::AllBut(&[]),
        &[],
        false,
        &solidcraft_doc::IDENTITY,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(c.notes.is_empty(), "{:?}", c.notes);
    assert_eq!((c.sheet.panels.len(), c.development.zones.len(), c.sheet.corners.len()), (20, 19, corners));
    let (v, _) = folded(&c);
    assert!(v.is_finite() && v > 0.0, "{v}");
}

/// A tombstone as a solid: a plate `r` either side of x = 0 from `y0` up to y = 23, topped by a
/// half round of radius `r` about (0, 23), standing from `z0` to `z1`.
fn tombstone_body(name: &str, r: f64, y0: f64, z0: f64, z1: f64) -> solidcraft_doc::ModelBody {
    use solidcraft_kernel::{EdgeSpec, FaceSpec, SurfSpec};
    let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    // The outline counter-clockwise from above: the bottom, the right side, the half round, the
    // left side.
    let outline = |z: f64| {
        vec![
            EdgeSpec::Line { a: at(-r, y0, z), b: at(r, y0, z) },
            EdgeSpec::Line { a: at(r, y0, z), b: at(r, 23.0, z) },
            EdgeSpec::Arc { a: at(r, 23.0, z), b: at(-r, 23.0, z), mid: at(0.0, 23.0 + r, z) },
            EdgeSpec::Line { a: at(-r, 23.0, z), b: at(-r, y0, z) },
        ]
    };
    let (bottom, top) = (outline(z0), outline(z1));
    let mut faces = vec![
        FaceSpec { loops: vec![top.clone()], surface: SurfSpec::Plane, probe: None },
        FaceSpec { loops: vec![bottom.iter().rev().map(EdgeSpec::reversed).collect()], surface: SurfSpec::Plane, probe: None },
    ];
    for (low, high) in bottom.iter().zip(&top) {
        let ((a, b), (c, d)) = (ends(low), ends(high));
        let surface = match low {
            EdgeSpec::Arc { a, b, mid } => SurfSpec::Extruded { a: *a, b: *b, mid: *mid, dir: Vec3::new(0.0, 0.0, z1 - z0) },
            _ => SurfSpec::Plane,
        };
        let probe = matches!(low, EdgeSpec::Arc { .. }).then(|| (at(0.0, 23.0 + r, (z0 + z1) / 2.0), Vec3::Y));
        faces.push(FaceSpec {
            loops: vec![vec![low.clone(), EdgeSpec::Line { a: b, b: d }, high.reversed(), EdgeSpec::Line { a: c, b: a }]],
            surface,
            probe,
        });
    }
    let body = solidcraft_kernel::sew(&faces).unwrap_or_else(|e| panic!("{e}"));
    solidcraft_doc::ModelBody::new(name.into(), body, 0)
}

fn ends(e: &solidcraft_kernel::EdgeSpec) -> (Vec3, Vec3) {
    match e {
        solidcraft_kernel::EdgeSpec::Line { a, b } | solidcraft_kernel::EdgeSpec::Arc { a, b, .. } => (*a, *b),
        solidcraft_kernel::EdgeSpec::Chain { ctrl, .. } => (ctrl.first().copied().unwrap_or_default(), ctrl.last().copied().unwrap_or_default()),
        solidcraft_kernel::EdgeSpec::Rational(s) => (s.start(), s.end()),
    }
}

/// A tombstone 55 wide, 46 to the top of its sides and topped by a half round, 36 deep, converted
/// whole with 2.5 mm steel inside, bent along two edges of its base. Its rips run every way: along
/// the half round's rims, where the plates meet the roll, as well as straight. Each panel is cut
/// back along each rip as the rip runs, so the base and the lid keep their half rounds, cut back as
/// arcs: the flat is the base with the walls round it, and the lid. The same metal drawn from inside, its cavity
/// converted with the material outside, unfolds and folds alike.
#[test]
fn a_tombstone_rips_along_its_round_as_along_its_sides() {
    let rule = ConvertRule {
        thickness: 2.5,
        k_factor: 0.44,
        bend_radius: 2.5,
        gap: 2.5,
        corner_relief: ReliefShape::Notch,
        corner_relief_size: 10.0,
        relief_width: 0.1,
        relief_depth: 1.25,
        bend_relief: BendReliefShape::Rectangular,
    };
    let outside = tombstone_body("Outside", 27.5, -23.0, 0.0, 36.0);
    let inside = tombstone_body("Inside", 25.0, -20.5, 2.5, 33.5);
    let drawn = [
        (
            "outside",
            convert_surfaces(
                &outside,
                &fixed(rule),
                &[Vec3::new(0.0, -23.0, 0.0), Vec3::new(27.5, 0.0, 0.0)],
                SheetFaces::AllBut(&[]),
                &[],
                false,
                &solidcraft_doc::IDENTITY,
            ),
        ),
        (
            "inside",
            convert_surfaces(
                &inside,
                &fixed(rule),
                &[Vec3::new(0.0, -20.5, 2.5), Vec3::new(25.0, 0.0, 2.5)],
                SheetFaces::AllBut(&[]),
                &[],
                true,
                &solidcraft_doc::IDENTITY,
            ),
        ),
    ];
    let mut one: Option<(f64, f64)> = None;
    for (what, c) in drawn {
        let c = c.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(c.notes.is_empty(), "{what}: {:?}", c.notes);
        let regions = c.flat().unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(regions.len(), 2, "{what}: the base with its walls, and the lid");
        let free = regions.iter().flat_map(|r| r.outer.segs.iter().chain(r.holes.iter().flat_map(|h| &h.segs))).filter(|s| !s.is_line_or_arc());
        assert_eq!(free.count(), 0, "{what}: the half rounds' rims cut back as the arcs they are");
        // No edge in pieces: on no panel does the outline run straight on from an edge into more
        // of the same edge, as where a rim's cut once carried on along a side's. (Two edges that
        // only line up, as the walls' tops either side of a seam, are two.)
        for flat in c.development.panels.iter().flatten() {
            for (lp, from) in std::iter::once(&flat.region.outer).chain(&flat.region.holes).zip(&flat.origins) {
                let n = lp.segs.len();
                for (k, (p, o)) in lp.segs.iter().zip(from).enumerate() {
                    let (Some(q), Some(next)) = (lp.segs.get((k + 1) % n), from.get((k + 1) % n)) else { continue };
                    if let (Seg2::Line { a, b }, Seg2::Line { b: c, .. }) = (p, q)
                        && o == next
                    {
                        let bent = (*b - *a).normalized().zip((*c - *b).normalized()).is_none_or(|(u, v)| u.cross(v).abs() > 1e-9 || u.dot(v) < 0.0);
                        assert!(bent, "{what}: {o:?} in pieces at {b:?}");
                    }
                }
            }
        }
        let (v, a) = (folded(&c).0, area(&c));
        let (v0, a0) = *one.get_or_insert((v, a));
        assert!((v - v0).abs() < 1e-8 * v0 && (a - a0).abs() < 1e-9 * a0, "{what}: {v} {a} vs {v0} {a0}");
    }
}

/// A rolled surface needs no flat face, and nothing about it is primary. A half pipe of radius
/// 20, 30 long, drawn as a surface, rolls out to its neutral width; a whole pipe, smooth all
/// round, is ripped open at one seam (where its walk closes) and rolls out less the rip's gap,
/// cut on the roll. The material lies inside the surface, 18 to 20 from the axis, and a roll's
/// neutral surface lies at mid-thickness (K 0.5, not the rule's 0.44): 20 − 0.5 · 2 = 19. The half
/// pipe's flat is π · 19 = 59.690260 by 30, 1790.707813 in area; the whole pipe's, its gap 0.5 on
/// the surface of radius 20 and so 0.5 · 19/20 = 0.475 on the neutral one, 2π · 19 − 0.475 =
/// 118.905521 by 30, 3567.165625.
#[test]
fn a_pipe_rolls_out_from_its_surface_alone() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Round", "distance": "30 mm", "name": "Pipe", "body_name": "Pipe"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [100, 0], "start": [120, 0], "sweep": 180}));
    let curve = arc["created"]["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": [curve], "distance": "30 mm", "name": "Half", "body_name": "Half"}));
    let neutral = 20.0 - 0.5 * TEST.thickness;
    for (name, width) in [("Half", PI * neutral), ("Pipe", 2.0 * PI * neutral - TEST.gap * neutral / 20.0)] {
        let c = convert(&s, name, TEST, &[], &[], false).unwrap_or_else(|e| panic!("{name}: {e}"));
        let flat = c.flat().unwrap_or_else(|e| panic!("{name}: {e}"));
        let [one] = flat.as_slice() else { panic!("{name}: one piece: {flat:?}") };
        assert!((one.area() - width * 30.0).abs() < 1e-6 * width * 30.0, "{name}: {} vs {}", one.area(), width * 30.0);
        let (v, _) = folded(&c);
        let outer = 30.0 * width / neutral * 20.0;
        assert!(v > 0.9 * outer * TEST.thickness && v < outer * TEST.thickness, "{name}: folded {v}");
    }
}

/// A surface body converts as it is (#6748): an open U drawn as one surface, 8 wide with walls 40
/// and 30 high and 100 long, its two floor edges bent under a rule 2 thick, R 1, K 0.5. Its walls
/// face each other 8 apart, as a shell's or a plate's two sides would; a surface body is neither,
/// so its faces stay the sheet's surface, the rule's thickness on the side `direction` says.
/// With the faces the sheet's outside, the flat is the outside lengths less a deduction of
/// 2(R + T)·tan 45° − (π/2)(R + T/2) = 6 − π per bend: 78 − 12 + 2π; with them its inside, less
/// 2R − π per bend: 78 − 4 + 2π. With K 0.5 the folded volume is T × 100 × the flat's length.
/// Which side is the faces' outside follows the surface's normals, so the two directions give the
/// two sheets between them.
#[test]
fn a_surface_body_converts_with_the_rules_thickness_on_either_side() {
    let (t, r) = (2.0, 1.0);
    let lengths = [66.0 + 2.0 * PI, 74.0 + 2.0 * PI];
    let mut got = Vec::new();
    for direction in ["inside", "outside"] {
        let mut s = Session::default();
        rule(&mut s, "Test", t, 0.5, r, 0.5);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        let made = run(&mut s, "sketch.line", json!({"points": [[0, 40], [0, 0], [8, 0], [8, 30]]}));
        let curves = made["created"]["curves"].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Profile", "curves": curves, "distance": "100 mm", "body_name": "Channel"}));
        assert!(s.model.state().body("Channel").is_some_and(|b| b.is_surface()), "a surface body");
        run(&mut s, "sheet.convert", json!({"body": "Channel", "bends": [[0, 0, 50], [8, 0, 50]], "direction": direction}));
        let (a, b) = flat_size(&mut s);
        let length = if (b - 100.0).abs() < 1e-6 { a } else { b };
        got.push((length, body_volume(&s, "Channel")));
    }
    got.sort_by(|x, y| x.0.total_cmp(&y.0));
    for ((length, v), want) in got.iter().zip(lengths) {
        assert!((length - want).abs() < 1e-6, "{got:?} vs {lengths:?}");
        assert!((v - t * 100.0 * want).abs() < 1e-6 * t * 100.0 * want, "{got:?} vs {lengths:?}");
    }
}

/// The folded body's exact volume.
fn body_volume(s: &Session, name: &str) -> f64 {
    s.model.state().bodies.iter().find(|b| b.name == name).map_or(f64::NAN, |b| fine_volume(&b.body))
}

/// A plate 100 x 60 x `t` thickened from its top under the test rule.
fn thickened_plate(t: f64) -> Session {
    let mut s = Session::default();
    rule(&mut s, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": t, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, t]}));
    s
}

/// An edge flange on a sheet made from surfaces is a new panel bent from a free edge (#6748): on
/// a plate 100 x 60 x 2 thickened from its top, a flange 20 high from its outer sharp at 90° on
/// the front edge rises away from the material, up, its outside flush with the plate's front face.
/// Flat: 60 + 20 less one deduction, 100 wide, one bend 100 long; folded, t (flat + θ t (1/2 − k)
/// L) by the neutral surface's length through the bend.
#[test]
fn an_edge_flange_bends_from_a_free_edge_of_a_thickened_plate() {
    let (t, k, r) = (TEST.thickness, TEST.k_factor, TEST.bend_radius);
    let mut s = thickened_plate(t);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, t]], "height": 20}));
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 1 && rows[0].0 == 90 && (rows[0].2 - 100.0).abs() < 1e-6, "{rows:?}");
    let across = 60.0 + 20.0 - deduction(FRAC_PI_2, r, t, k);
    assert!(same_size(flat_size(&mut s), (100.0, across), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    let (lo, hi) = bbox(&mut s);
    // The outer sharp is the plate's bottom front edge: the flange's top is 20 above it.
    let want = ([0.0, 0.0, 0.0], [100.0, 60.0, 20.0]);
    assert!(lo.iter().zip(want.0).chain(hi.iter().zip(want.1)).all(|(a, b)| (a - b).abs() < 1e-6), "{lo:?} {hi:?}");
    let expect = t * (100.0 * across + FRAC_PI_2 * t * (0.5 - k) * 100.0);
    let v = body_volume(&s, "Plate");
    assert!((v - expect).abs() < 1e-6 * expect, "{v} vs {expect}");
    // Unfolded it is the flat, one sheet thick; refolded, the flange again.
    run(&mut s, "sheet.unfold", json!({}));
    assert!((body_volume(&s, "Plate") - t * 100.0 * across).abs() < 1e-6 * expect, "{}", body_volume(&s, "Plate"));
    run(&mut s, "sheet.refold", json!({}));
    assert!((body_volume(&s, "Plate") - v).abs() < 1e-9 * v);
    // The bend line is no free edge.
    assert!(s.execute("sheet.flange", &json!({"edges": [[50, 0, t]], "height": 20})).is_err());
}

/// An edge flange is the metal a contour flange makes from the same L (#6748): the flange above,
/// and an L drawn along the part's outside (60 along the floor, 20 up the front, its corner the
/// outer sharp) bent at the rule's radius and run 100 along X, give one flat, one bend, one box
/// and one volume. (Which way the bend reads, up or down, depends on the face each sheet's
/// surface is: the plate's top, the L's outside.)
#[test]
fn an_edge_flange_is_the_contour_flange_of_its_l() {
    let t = TEST.thickness;
    let mut flanged = thickened_plate(t);
    run(&mut flanged, "sheet.flange", json!({"edges": [[50, 0, t]], "height": 20}));
    let mut drawn = Session::default();
    rule(&mut drawn, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
    run(&mut drawn, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "L"}));
    run(&mut drawn, "sketch.line", json!({"points": [[60, 0], [0, 0], [0, 20]], "ids": ["floor", "front"]}));
    run(&mut drawn, "sketch.finish", json!({}));
    run(&mut drawn, "sheet.flange", json!({"sketch": "L", "curves": ["floor", "front"], "distance": 100}));
    let (got, want) = (flat_size(&mut flanged), flat_size(&mut drawn));
    assert!(same_size(got, want, 1e-6), "{got:?} vs {want:?}");
    let (got, want) = (bend_rows(&mut flanged), bend_rows(&mut drawn));
    assert!(got.len() == 1 && want.len() == 1 && got[0].0 == want[0].0 && (got[0].2 - want[0].2).abs() < 1e-6, "{got:?} vs {want:?}");
    let (got, want) = (bbox(&mut flanged), bbox(&mut drawn));
    assert!(got.0.iter().zip(want.0).chain(got.1.iter().zip(want.1)).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?} vs {want:?}");
    let volume = |s: &Session| s.model.state().bodies.first().map_or(f64::NAN, |b| fine_volume(&b.body));
    let (got, want) = (volume(&flanged), volume(&drawn));
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// A hem on a sheet made from surfaces (#6748): picked on the plate's top, it turns half a turn
/// at the front edge back under the plate, its leg the gap 0.5 below it (so the bend's inside
/// radius is 0.25), 10 to its outer face: its leg is 10 − (0.25 + t). Flat: 60 + π (0.25 + K T)
/// + leg.
#[test]
fn a_hem_turns_back_under_a_thickened_plate() {
    let (t, k, gap) = (TEST.thickness, TEST.k_factor, 0.5);
    let mut s = thickened_plate(t);
    run(&mut s, "sheet.hem", json!({"edges": [[50, 0, t]], "length": 10, "gap": gap}));
    // The gap is the space under the leg: the bend's inside radius is half of it.
    let r = gap / 2.0;
    let leg = 10.0 - (r + t);
    let across = 60.0 + PI * (r + k * t) + leg;
    assert!(same_size(flat_size(&mut s), (100.0, across), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 1 && rows[0].0 == 180 && (rows[0].2 - 100.0).abs() < 1e-6, "{rows:?}");
    let (lo, hi) = bbox(&mut s);
    // The bend's axis lies r + t below the top: its outside reaches r + t in front, and the leg
    // lies gap under the plate, its underside gap + t below it.
    let want = ([0.0, -(r + t), -(gap + t)], [100.0, 60.0, t]);
    assert!(lo.iter().zip(want.0).chain(hi.iter().zip(want.1)).all(|(a, b)| (a - b).abs() < 1e-6), "{lo:?} {hi:?}");
    let expect = t * (100.0 * across + PI * t * (0.5 - k) * 100.0);
    let v = body_volume(&s, "Plate");
    assert!((v - expect).abs() < 1e-6 * expect, "{v} vs {expect}");
}

/// Flanges meeting at a corner of the panel they stand on close it (#6748): their surfaces meet
/// along the line where their planes cross, a rip parts them there, and their bends end with the
/// corner's relief. Flanges 20 high on the front and right edges of a plate 100 x 60 thickened
/// from its top are the same metal as a box 100 x 60 x 20 converted from its floor, front and
/// right side with the two floor edges bent: they give the same flat, the same bends and the
/// same folded body, whether the flanges come in one feature or two, and with a round corner
/// relief the flanges ask for as with the rule's.
#[test]
fn flanges_meeting_at_a_corner_close_it_as_converting_the_same_metal_does() {
    let t = TEST.thickness;
    let round = json!({"corner_relief_shape": "round", "corner_relief": 6});
    for (what, flanges, relief) in [
        ("one feature", vec![json!({"edges": [[50, 0, t], [100, 30, t]], "height": 20})], None),
        ("two features", vec![json!({"edges": [[50, 0, t]], "height": 20}), json!({"edges": [[100, 30, t]], "height": 20})], None),
        (
            "a round relief",
            vec![json!({"edges": [[50, 0, t], [100, 30, t]], "height": 20, "corner_relief_shape": "round", "corner_relief": 6})],
            Some(&round),
        ),
    ] {
        let mut flanged = thickened_plate(t);
        for f in flanges {
            run(&mut flanged, "sheet.flange", f);
        }
        let mut boxed = Session::default();
        rule(&mut boxed, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
        if relief.is_some() {
            run(&mut boxed, "sheet.manage_rules", json!({"name": "Test", "corner_relief_shape": "round", "corner_relief": "6 mm"}));
        }
        run(&mut boxed, "solid.box", json!({"length": 100, "width": 60, "height": 20, "body_name": "Plate"}));
        run(
            &mut boxed,
            "sheet.convert",
            json!({"body": "Plate", "skip": [[50, 30, 20], [50, 60, 10], [0, 30, 10]], "bends": [[50, 0, 0], [100, 30, 0]]}),
        );
        let (got, want) = (flat_size(&mut flanged), flat_size(&mut boxed));
        assert!(same_size(got, want, 1e-6), "{what}: {got:?} vs {want:?}");
        let rows = |s: &mut Session| {
            let mut r = bend_rows(s);
            r.sort_by(|x, y| x.2.total_cmp(&y.2));
            r
        };
        let (got, want) = (rows(&mut flanged), rows(&mut boxed));
        assert!(got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| a.0 == b.0 && (a.2 - b.2).abs() < 1e-6), "{what}: {got:?} vs {want:?}");
        let (got, want) = (bbox(&mut flanged), bbox(&mut boxed));
        assert!(got.0.iter().zip(want.0).chain(got.1.iter().zip(want.1)).all(|(a, b)| (a - b).abs() < 1e-6), "{what}: {got:?} vs {want:?}");
        let (got, want) = (body_volume(&flanged, "Plate"), body_volume(&boxed, "Plate"));
        assert!((got - want).abs() < 1e-6 * want, "{what}: {got} vs {want}");
        assert_eq!(rips(&flanged), 1, "{what}");
    }
}

/// How many rips the sheet made from surfaces has.
fn rips(s: &Session) -> usize {
    let st = s.model.state();
    st.surface_sheets
        .first()
        .map_or(0, |k| k.sheet.joints.iter().filter(|j| matches!(j.kind, solidcraft_feature_sheet_metal::JointKind::Rip(_))).count())
}

/// Four flanges round a plate make a tray (#6748), each corner closed: the same as a box 100 x
/// 60 x 20 converted with its top left off and its floor edges bent.
#[test]
fn four_flanges_round_a_plate_make_the_tray_converting_a_box_makes() {
    let t = TEST.thickness;
    let mut flanged = thickened_plate(t);
    run(&mut flanged, "sheet.flange", json!({"edges": [[50, 0, t], [100, 30, t], [50, 60, t], [0, 30, t]], "height": 20}));
    let mut boxed = Session::default();
    rule(&mut boxed, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
    run(&mut boxed, "solid.box", json!({"length": 100, "width": 60, "height": 20, "body_name": "Plate"}));
    run(&mut boxed, "sheet.convert", json!({"body": "Plate", "skip": [[50, 30, 20]], "bends": BOTTOM_EDGES}));
    let (got, want) = (flat_size(&mut flanged), flat_size(&mut boxed));
    assert!(same_size(got, want, 1e-6), "{got:?} vs {want:?}");
    let (got, want) = (body_volume(&flanged, "Plate"), body_volume(&boxed, "Plate"));
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
    let (got, want) = (flat(&mut flanged)["cutouts"].clone(), flat(&mut boxed)["cutouts"].clone());
    assert_eq!(got, want);
    assert_eq!(rips(&flanged), 4);
}

/// The flat, bends, place and volume of two sheets agree, and the first has `rips` rips.
fn same_sheet(what: &str, flanged: &mut Session, boxed: &mut Session, rips_here: usize) {
    let (got, want) = (flat_size(flanged), flat_size(boxed));
    assert!(same_size(got, want, 1e-6), "{what}: {got:?} vs {want:?}");
    let rows = |s: &mut Session| {
        let mut r = bend_rows(s);
        r.sort_by(|x, y| x.2.total_cmp(&y.2));
        r
    };
    let (got, want) = (rows(flanged), rows(boxed));
    assert!(got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| a.0 == b.0 && (a.2 - b.2).abs() < 1e-6), "{what}: {got:?} vs {want:?}");
    let (got, want) = (bbox(flanged), bbox(boxed));
    assert!(got.0.iter().zip(want.0).chain(got.1.iter().zip(want.1)).all(|(a, b)| (a - b).abs() < 1e-6), "{what}: {got:?} vs {want:?}");
    let (got, want) = (body_volume(flanged, "Plate"), body_volume(boxed, "Plate"));
    assert!((got - want).abs() < 1e-6 * want, "{what}: {got} vs {want}");
    assert_eq!(rips(flanged), rips_here, "{what}");
}

/// A flange meets a bend Thicken made as it meets another flange's (#6748): an L thickened from
/// its outside (a floor 100 x 60 and a wall 20 high along its back), flanged 20 up its right edge
/// toward the material, closes the corner with the wall, as converting a box 100 x 60 x 20 from
/// its floor, back and right side does.
#[test]
fn a_flange_meets_a_bend_thicken_made_at_a_corner() {
    let t = TEST.thickness;
    let mut flanged = Session::default();
    rule(&mut flanged, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
    run(&mut flanged, "solid.box", json!({"length": 100, "width": 60, "height": t, "body_name": "Plate"}));
    run(&mut flanged, "solid.box", json!({"corner": [0, 60.0 - t, 0], "length": 100, "width": t, "height": 20, "operation": "join"}));
    run(&mut flanged, "sheet.convert", json!({"body": "Plate", "face": [50, 30, 0], "bends": [[50, 60, 0]]}));
    run(&mut flanged, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 20, "flip": true}));
    let mut boxed = Session::default();
    rule(&mut boxed, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
    run(&mut boxed, "solid.box", json!({"length": 100, "width": 60, "height": 20, "body_name": "Plate"}));
    run(
        &mut boxed,
        "sheet.convert",
        json!({"body": "Plate", "skip": [[50, 30, 20], [50, 0, 10], [0, 30, 10]], "bends": [[50, 60, 0], [100, 30, 0]]}),
    );
    same_sheet("an L and a flange", &mut flanged, &mut boxed, 1);
}

/// Flanges at 45° close their corners along the slanted lines where their planes cross (#6748):
/// four flanges 40 √2 along their outer faces round a plate 100 x 60 are the same metal as a box
/// extruded 40 from a 100 x 60 rectangle with a 45° outward taper, converted with its top left
/// off and its floor edges bent.
#[test]
fn flanges_at_45_degrees_close_their_corners_as_a_tapered_box_converts() {
    let t = TEST.thickness;
    let mut flanged = thickened_plate(t);
    let edges = json!([[50, 0, t], [100, 30, t], [50, 60, t], [0, 30, t]]);
    run(&mut flanged, "sheet.flange", json!({"edges": edges, "height": 40.0 * SQRT_2, "angle": "45 deg"}));
    let mut boxed = Session::default();
    rule(&mut boxed, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
    run(&mut boxed, "sketch.create", json!({"plane": "XY", "name": "Floor"}));
    run(&mut boxed, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut boxed, "sketch.finish", json!({}));
    run(&mut boxed, "solid.extrude", json!({"sketch": "Floor", "distance": 40, "taper": "45 deg", "body_name": "Plate"}));
    run(&mut boxed, "sheet.convert", json!({"body": "Plate", "skip": [[50, 30, 40]], "bends": BOTTOM_EDGES}));
    same_sheet("45° flanges", &mut flanged, &mut boxed, 4);
}

/// A flange trims the side of a wall it meets to the line where the two cross (#6748), whatever
/// the wall's side was: a box tapered 45° outward, 40 high on a 100 x 60 floor, converted from
/// its floor and front wall (whose sides lean out with the taper), flanged 40 straight up its
/// right edge, cuts the front wall back to the flange's plane. The same metal is that box cut
/// square at its right and back, converted from its floor, front and right side.
#[test]
fn a_flange_trims_the_leaning_side_of_a_converted_wall_it_meets() {
    let t = TEST.thickness;
    let tapered = |s: &mut Session| {
        rule(s, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
        run(s, "sketch.create", json!({"plane": "XY", "name": "Floor"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Floor", "distance": 40, "taper": "45 deg", "body_name": "Plate"}));
    };
    let mut flanged = Session::default();
    tapered(&mut flanged);
    run(
        &mut flanged,
        "sheet.convert",
        json!({"body": "Plate", "skip": [[50, 30, 40], [50, 70, 10], [-10, 30, 10], [110, 30, 10]], "bends": [[50, 0, 0]]}),
    );
    run(&mut flanged, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 40, "flip": true}));
    let mut boxed = Session::default();
    tapered(&mut boxed);
    run(&mut boxed, "solid.box", json!({"corner": [100, -100, -10], "length": 200, "width": 300, "height": 100, "operation": "cut"}));
    run(&mut boxed, "solid.box", json!({"corner": [-100, 60, -10], "length": 300, "width": 200, "height": 100, "operation": "cut"}));
    run(
        &mut boxed,
        "sheet.convert",
        json!({"body": "Plate", "skip": [[30, 30, 40], [30, 60, 10], [-10, 30, 10]], "bends": [[50, 0, 0], [100, 30, 0]]}),
    );
    same_sheet("a leaning wall and a flange", &mut flanged, &mut boxed, 1);
}

/// The two source edges the Corner Join dialog finds from a pick on each of two walls: the
/// corner's bend joints at the picks, named by their sources.
fn picked_corner(s: &Session, picks: [Vec3; 2]) -> solidcraft_doc::Result<[solidcraft_doc::SheetEdgeName; 2]> {
    let state = s.model.state();
    let (Some(sheet), Some(body)) = (state.surface_sheets.first(), state.body("Plate")) else { panic!("no sheet Plate") };
    let [first, second] = sheet.corner_joints_at(&body.body, picks, 1e-6)?;
    Ok([sheet.bend_source_edge(first, body)?, sheet.bend_source_edge(second, body)?])
}

/// A rip is a square cut in the flat pattern, not a bevel through the blank's thickness: no wall
/// of the joined corner faces along the diagonal, and each panel is cut back the same distance,
/// t + gap / sqrt(2) at a right angle (gap / sqrt(2) on the other side of the turn), which leaves
/// the two panels' nearest metal exactly the gap apart. A corner with no kind given, or an
/// explicit null, is a rip.
#[test]
fn a_corner_is_a_rip_with_square_ends_unless_told_otherwise() {
    let t = TEST.thickness;
    let gap = 0.1;
    let joined = |kind: Option<serde_json::Value>| {
        let mut s = thickened_plate(t);
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, t], [100, 30, t]], "height": 20}));
        let [covering, covered] = picked_corner(&s, [Vec3::new(50.0, 0.0, 12.0), Vec3::new(100.0, 30.0, 12.0)]).unwrap();
        let mut params = json!({"covering": covering, "covered": covered, "gap": gap});
        if let Some(kind) = kind {
            params["kind"] = kind;
        }
        run(&mut s, "sheet.corner_join", params);
        s
    };
    let volume = body_volume(&joined(Some(json!("butt"))), "Plate");
    for kind in [None, Some(serde_json::Value::Null), Some(json!("butt"))] {
        let s = joined(kind.clone());
        let state = s.model.state();
        let (sheet, body) = (state.surface_sheets.first().unwrap(), state.body("Plate").unwrap());
        let diagonal = |n: Vec3| (n.x.abs() - 1.0 / SQRT_2).abs() < 1e-6 && (n.y.abs() - 1.0 / SQRT_2).abs() < 1e-6 && n.z.abs() < 1e-6;
        let beveled = (0..body.body.face_count()).filter_map(|face| body.body.planar_face(face)).filter(|plane| diagonal(plane.normal())).count();
        assert_eq!(beveled, 0, "{kind:?}: the panels' ends stay square to their faces");
        let rips = sheet
            .sheet
            .joints
            .iter()
            .filter_map(|joint| match &joint.kind {
                solidcraft_feature_sheet_metal::JointKind::Rip(rip) => Some(rip),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [rip] = rips.as_slice() else { panic!("{kind:?}: one rip: {rips:?}") };
        assert_eq!(rip.lap, solidcraft_feature_sheet_metal::Lap::Miter { gap }, "{kind:?}");
        let turn = *rip.turns.first().unwrap();
        assert!((turn.abs() - FRAC_PI_2).abs() < 1e-9, "{kind:?}: a right-angle corner, not {turn}");
        let cuts = rip.lap.cuts(turn, t);
        let want = if turn > 0.0 { t + gap / SQRT_2 } else { gap / SQRT_2 };
        assert!((cuts.0 - want).abs() < 1e-9 && (cuts.1 - want).abs() < 1e-9, "{kind:?}: flat cut {cuts:?}, not {want}");
        assert!((body_volume(&s, "Plate") - volume).abs() < 1e-9, "{kind:?}: the same metal as an explicit butt");
    }
}

/// Corner Join joins a corner of a box made sheet metal by Convert as it joins the same corner
/// made by two edge flanges (#25526). The box 100 x 60 x 20 converted from its floor, front and
/// right side is the same metal as the plate flanged up its front and right edges (see
/// `flanges_meeting_at_a_corner_close_it_as_converting_the_same_metal_does`), whether the floor is
/// picked as the sheet's face or the other faces are skipped (the sheet then hangs from a wall, so
/// that wall bends to the floor rather than from it). So picking the outsides of the front and
/// right walls, as the dialog does, in either order (the first pick covers), and joining them
/// each way gives the same sheet; an overlap changes the metal. Joining the corner again butt
/// puts back what the first join cut, as on the flanged plate.
#[test]
fn a_converted_corner_joins_as_the_same_flanged_corner_does() {
    let t = TEST.thickness;
    let (front, right) = (Vec3::new(50.0, 0.0, 12.0), Vec3::new(100.0, 30.0, 12.0));
    let join = |s: &mut Session, what: &str, picks: [Vec3; 2], kind: &Value| {
        let [covering, covered] = picked_corner(s, picks).unwrap_or_else(|e| panic!("{what}: {e}"));
        let mut params = json!({"covering": covering.to_string(), "covered": covered.to_string(), "kind": kind["kind"]});
        if let Some(overlap) = kind.get("overlap") {
            params["overlap"] = overlap.clone();
        }
        run(s, "sheet.corner_join", params);
    };
    let butt = json!({"kind": "butt"});
    for picks in [[front, right], [right, front]] {
        for kind in [butt.clone(), json!({"kind": "partial_overlap", "overlap": t / 2.0}), json!({"kind": "full_overlap"})] {
            let mut flanged = thickened_plate(t);
            run(&mut flanged, "sheet.flange", json!({"edges": [[50, 0, t], [100, 30, t]], "height": 20}));
            let open = body_volume(&flanged, "Plate");
            join(&mut flanged, "flanged", picks, &kind);
            let overlaps = kind != butt;
            assert_eq!((body_volume(&flanged, "Plate") - open).abs() > 1e-6, overlaps, "{kind}");
            let mut flanged_again = thickened_plate(t);
            run(&mut flanged_again, "sheet.flange", json!({"edges": [[50, 0, t], [100, 30, t]], "height": 20}));
            join(&mut flanged_again, "flanged", picks, &kind);
            join(&mut flanged_again, "flanged", picks, &butt);
            for (how, faces) in [
                ("its floor picked", json!({"face": [50, 30, 0]})),
                ("its other faces skipped", json!({"skip": [[50, 30, 20], [50, 60, 10], [0, 30, 10]]})),
            ] {
                let what = format!("{kind}, front wall first {}, on a box converted with {how}", picks[0] == front);
                let mut boxed = Session::default();
                rule(&mut boxed, "Test", t, TEST.k_factor, TEST.bend_radius, TEST.gap);
                run(&mut boxed, "solid.box", json!({"length": 100, "width": 60, "height": 20, "body_name": "Plate"}));
                let mut convert = json!({"body": "Plate", "bends": [[50, 0, 0], [100, 30, 0]]});
                for (key, value) in faces.as_object().into_iter().flatten() {
                    convert[key] = value.clone();
                }
                run(&mut boxed, "sheet.convert", convert);
                join(&mut boxed, &what, picks, &kind);
                same_sheet(&what, &mut flanged, &mut boxed, 1);
                join(&mut boxed, &what, picks, &butt);
                same_sheet(&format!("{what}, joined again butt"), &mut flanged_again, &mut boxed, 1);
            }
        }
    }
}

/// A plate stood on its edge by a turn of 90 degrees has an up of about 6e-17 on one face and
/// -6e-17 on the other. Recognize chose the start face by which was more up, so the same plate,
/// turned by -90 or by 270 degrees, was read from its upper face or from its lower: its reference
/// surface at y = 2 or at y = 0. Equal to rounding, they are alike: the face most along y is the start.
#[test]
fn a_plate_turned_up_on_its_edge_has_the_same_reference_surface_however_it_was_turned() {
    let surface = |angle: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"}));
        run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [1, 0, 0], "angle": angle}));
        let c = recognize(&s, "Plate", TEST, &[], &[]).unwrap_or_else(|e| panic!("{angle}: {e}"));
        let place = c.places.first().copied().unwrap_or_else(|| panic!("{angle}: no panel"));
        (place.shift.y, place.z.y)
    };
    let (up, down) = (surface("-90 deg"), surface("270 deg"));
    assert!((up.0 - down.0).abs() < 1e-9 && (up.1 - down.1).abs() < 1e-9, "-90 deg: {up:?}, 270 deg: {down:?}");
}

/// `sheet-recognize-turned-plate-0.62.0.sc` was saved by SolidCraft 0.62.0: a 100 x 60 x 2 `Plate`
/// turned 270 degrees about x, recognized with the default 2.5 mm rule and flanged 20 mm on a long
/// edge. 0.62.0 read it from its face at y = 0, so its sheet is y = 0 to 2.5. Now it is read as the
/// same plate turned -90 degrees: y = -0.5 to 2. Opened, the design says the plate came out
/// differently and keeps it as saved; Undo shows the rebuilt one.
#[test]
fn a_flanged_turned_plate_saved_by_0_62_0_says_it_came_out_differently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("turned-plate.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-recognize-turned-plate-0.62.0.sc")).unwrap();
    let mut s = Session::default();
    let opened = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(opened.to_string().contains("came out differently"), "{opened}");
    // In the sheet 0.62.0 made (y = 0 to 2.5), past the one rebuilt now (y = -0.5 to 2).
    let at = |s: &mut Session, y: f64| {
        let got = run(s, "inspect.classify_points", json!({"body": "Plate", "points": [[50, y, -30]]}));
        got["results"][0]["class"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!((at(&mut s, 2.25), at(&mut s, -0.25)), ("inside".into(), "outside".into()), "kept as it was saved");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((at(&mut s, 2.25), at(&mut s, -0.25)), ("outside".into(), "inside".into()), "rebuilt");
}

/// The ramp's and the wing's unit normals at the two corners #35576 reports: the rip between the
/// ramp and the side leaves the bend 9.455° and 4.824° off a straight line.
const CASE_A: [[f64; 3]; 2] = [[0.0, -0.450471889, 0.892790612], [-0.337136976, -0.134775436, 0.931758682]];
const CASE_B: [[f64; 3]; 2] = [[0.0, -0.450410, 0.892822], [-0.349165, -0.063337, 0.934918]];
/// The side's unit normal at both.
const SIDE_NORMAL: [f64; 3] = [-0.342020, 0.0, 0.939693];

/// A flat surface body `name` with the corners `at`, on the plane of normal `n`.
fn patch(s: &mut Session, name: &str, at: &[Vec3], n: Vec3) {
    let origin = at[0];
    let unit = |v: Vec3| v.normalized().unwrap_or_else(|| panic!("{name}: no direction"));
    let x = unit(at[1] - origin);
    let y = unit(n.cross(x));
    let mut points: Vec<[f64; 2]> = at.iter().map(|p| [(*p - origin).dot(x), (*p - origin).dot(y)]).collect();
    let turned: f64 = points.iter().zip(points.iter().cycle().skip(1)).map(|(p, q)| p[0] * q[1] - p[1] * q[0]).sum();
    if turned < 0.0 {
        points.reverse();
    }
    let sketch = format!("{name}Plan");
    let list = |v: Vec3| [v.x, v.y, v.z];
    run(s, "sketch.create", json!({"name": sketch.clone(), "plane": {"origin": list(origin), "x_dir": list(x), "y_dir": list(y)}}));
    run(s, "sketch.line", json!({"sketch": sketch.clone(), "points": points, "closed": true, "connect": true, "infer": false}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.patch", json!({"sketch": sketch, "body_name": name}));
}

/// The surfaces of #35576's corner stitched as the body `Base`, and the points of the bends to
/// pick: a floor, a ramp and a wing that meet the side at the origin, the ramp and the wing bent
/// on the edge they share and each ripped from the side, the floor bent to the ramp and to the
/// side. Without the side, the control.
fn mitred_corner(normals: [[f64; 3]; 2], with_side: bool) -> (Session, Vec<[f64; 3]>) {
    let (s, bends, _) = mitred_corner_with_wing(normals, with_side, None);
    (s, bends)
}

/// [`mitred_corner`], the wing's ripped edge `ripped` long instead of 80, and the middle of the
/// wing's free edge, from there to the far end of its bend.
fn mitred_corner_with_wing([a, b]: [[f64; 3]; 2], with_side: bool, ripped: Option<f64>) -> (Session, Vec<[f64; 3]>, [f64; 3]) {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let unit = |p: Vec3| p.normalized().unwrap_or_else(|| panic!("no direction"));
    let (a, b, c) = (unit(v(a)), unit(v(b)), unit(v(SIDE_NORMAL)));
    let mut s = Session::default();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "TestRule", "thickness": 4, "bend_radius": 5, "k_factor": 0.44, "gap": 1, "bend_relief_shape": "rectangular",
               "relief_width": 4, "relief_depth": 2, "corner_relief_shape": "notch", "corner_relief": 16}),
    );
    let floor = -16.0;
    let origin = Vec3::new(0.0, 0.0, 0.0);
    let p = Vec3::new(-floor * c.z / c.x, -floor * a.z / a.y, floor);
    let forward = |d: Vec3| if d.x < 0.0 { -d } else { d };
    let d = forward(unit(b.cross(a)) * 120.0);
    let q = forward(unit(c.cross(b)) * 80.0);
    let x = p + Vec3::new(-90.0, 0.0, 0.0);
    let y = Vec3::new(x.x, d.y, d.z);
    let z = p + Vec3::new(0.0, -85.0, 0.0);
    let w = x + Vec3::new(0.0, -85.0, 0.0);
    patch(&mut s, "Base", &[w, z, p, x], Vec3::new(0.0, 0.0, 1.0));
    patch(&mut s, "Ramp", &[p, origin, d, y, x], a);
    let tip = ripped.map_or(q, |length| q * (length / q.len()));
    patch(&mut s, "Wing", &[origin, tip, d], b);
    let middle = |m: Vec3, n: Vec3| {
        let h = (m + n) * 0.5;
        [h.x, h.y, h.z]
    };
    let mut bodies = vec!["Base", "Ramp", "Wing"];
    let mut bends = vec![middle(p, x), middle(origin, d)];
    if with_side {
        let mut side = vec![p, z, Vec3::new(q.x, z.y, q.z), q];
        // The side keeps its outline, split where the shorter wing's edge leaves it.
        if ripped.is_some() {
            side.push(tip);
        }
        side.push(origin);
        patch(&mut s, "Side", &side, c);
        bodies.push("Side");
        bends.push(middle(p, z));
    }
    run(&mut s, "surface.stitch", json!({"bodies": bodies, "allow_open": true}));
    (s, bends, middle(tip, d))
}

/// #35576's corner converted.
fn converted_corner(normals: [[f64; 3]; 2], with_side: bool) -> Session {
    let (mut s, bends) = mitred_corner(normals, with_side);
    run(&mut s, "sheet.convert", json!({"body": "Base", "bends": bends, "rule": "TestRule"}));
    assert!(s.model.results.iter().all(|x| x.error.is_none()), "{:?}", s.model.results.iter().map(|x| &x.error).collect::<Vec<_>>());
    s
}

/// The length of the flat's bend of `angle` degrees.
fn bend_length(s: &mut Session, angle: f64) -> f64 {
    let flat = run(s, "sheet.flat_pattern", json!({"body": "Base"}));
    let bends = flat["bends"].as_array().cloned().unwrap_or_default();
    let found = bends.iter().find(|b| (b["angle_deg"].as_f64().unwrap_or(0.0) - angle).abs() < 0.01);
    found.and_then(|b| b["length"].as_f64()).unwrap_or_else(|| panic!("no bend of {angle}°: {flat}"))
}

/// `s`'s design reopened as one saved before conversions kept their bends by their panels.
fn reopened_as_saved_before(s: &Session) -> (Session, Value) {
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}"));
    for feature in saved["features"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        feature.remove("panel_clearance");
    }
    let doc = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap_or_else(|e| panic!("{e}"));
    (Session::new(doc), saved)
}

/// #35576: a rip that leaves a bend's end almost straight away from it cut the bend back to clear
/// the rip's whole plane, 15 and 34 mm, though the panel past the rip ends at the corner. The bend
/// now stops only where the panel needs it to.
#[test]
fn a_bend_beside_a_rip_running_away_is_cut_back_only_as_far_as_the_panel_needs() {
    for (normals, angle) in [(CASE_A, 26.801), (CASE_B, 30.317)] {
        let alone = bend_length(&mut converted_corner(normals, false), angle);
        let mut s = converted_corner(normals, true);
        let length = bend_length(&mut s, angle);
        assert!(length > 113.0, "{angle}°: {length}");
        assert!(length > alone - 3.5 && length < alone - 1.0, "{angle}°: {length} with the side, {alone} without");
        let measured = run(&mut s, "inspect.measure", json!({}));
        let bodies = measured["bodies"].as_array().cloned().unwrap_or_default();
        assert!(bodies.iter().any(|b| b["name"] == "Base" && b["closed"] == true), "{measured}");
        // Saved and reopened, it keeps the bend it was made with.
        let saved = s.doc.to_json();
        assert!(saved.contains("panel_clearance"), "{angle}°: the new conversion is marked");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
        assert!((bend_length(&mut reopened, angle) - length).abs() < 1e-9, "{angle}°: reopened");
    }
}

/// The bend of #35576's corner keeps the rule's 1 mm gap off the side, over its whole cross
/// section from its end on: measured from the conversion's own panels and zone ends.
#[test]
fn a_bend_cut_back_by_the_panel_past_a_rip_keeps_the_gap_off_it() {
    use solidcraft_feature_sheet_metal::JointKind;
    for normals in [CASE_A, CASE_B] {
        let (s, bends) = mitred_corner(normals, true);
        let rule = ConvertRule { thickness: 4.0, bend_radius: 5.0, gap: 1.0, corner_relief_size: 16.0, relief_width: 4.0, relief_depth: 2.0, ..TEST };
        let c = convert(&s, "Base", rule, &bends, &[], false).unwrap_or_else(|e| panic!("{e}"));
        let t = c.sheet.thickness;
        let side_normal = Vec3::new(SIDE_NORMAL[0], SIDE_NORMAL[1], SIDE_NORMAL[2]);
        let mut seen = 0;
        for joint in &c.sheet.joints {
            let JointKind::Bend(bend) = &joint.kind else { continue };
            let (a, b) = (joint.a.panel, joint.b.panel);
            let edge = |u: f64| c.places[a].point((joint.a.origin + joint.a.dir * u).extend(0.0));
            let at_origin = edge(0.0).len() < 1e-6;
            if !at_origin && edge(bend.length).len() >= 1e-6 {
                continue;
            }
            seen += 1;
            let side = (0..c.sheet.panels.len())
                .find(|p| *p != a && *p != b && c.places[*p].z.dot(side_normal).abs() > 0.99999)
                .unwrap_or_else(|| panic!("no side panel"));
            let outline: Vec<cad_values::Vec2> = c.sheet.panels[side].region.outer.segs.iter().map(|g| g.start()).collect();
            let to_side = c.places[side].inverse();
            let off_side = |x: Vec3| {
                let q = to_side.point(x);
                let flat = Vec3::new(q.x, q.y, 0.0);
                let across = if c.sheet.panels[side].region.outer.contains(cad_values::Vec2::new(q.x, q.y)) {
                    0.0
                } else {
                    let sides = outline.iter().zip(outline.iter().cycle().skip(1));
                    sides.map(|(p, r)| flat.dist_to_segment(p.extend(0.0), r.extend(0.0))).fold(f64::INFINITY, f64::min)
                };
                across.det_hypot((-q.z).max(q.z - t).max(0.0))
            };
            let (na, nb) = (-c.places[a].z, -c.places[b].z);
            let cos = na.dot(nb);
            let turn = cos.det_acos();
            let (depth, sign) = if bend.toward_material { (-(bend.radius + t), 1.0) } else { (bend.radius, -1.0) };
            let (from, to) = (na * sign, nb * sign);
            let end = if at_origin { bend.ends.near.0.min(bend.ends.far.0) } else { bend.ends.near.1.max(bend.ends.far.1) };
            let inward = if at_origin { 1.0 } else { -1.0 };
            let mut nearest = f64::INFINITY;
            for step in 0..=80 {
                let axis = edge(end + inward * 0.5 * f64::from(step)) + (na + nb) * (depth / (1.0 + cos));
                for k in 0..=32 {
                    let f = f64::from(k) / 32.0;
                    let way = (from * ((1.0 - f) * turn).det_sin() + to * (f * turn).det_sin()) * (1.0 / turn.det_sin());
                    for radius in [bend.radius, bend.radius + t] {
                        nearest = nearest.min(off_side(axis + way * radius));
                    }
                }
            }
            assert!(nearest >= 1.0 - 1e-6, "the bend's end at {end} is {nearest} mm off the side");
        }
        assert_eq!(seen, 1, "one bend ends at the corner");
    }
}

/// `sheet-convert-mitred-corner-0.69.1.json` is #35576's case B as SolidCraft 0.69.1 saved it (the
/// `document.json` of its `.sc`), before conversions kept their bends by their panels. It rebuilds
/// with the bend that release made, cut back 34.237 mm.
#[test]
fn a_mitred_corner_saved_by_0_69_1_rebuilds_with_its_34_mm_setback() {
    let saved = include_str!("../tests/fixtures/sheet-convert-mitred-corner-0.69.1.json");
    assert!(!saved.contains("panel_clearance"));
    let mut s = Session::new(solidcraft_doc::Document::from_json(saved).unwrap_or_else(|e| panic!("{e}")));
    let was = bend_length(&mut s, 30.317);
    assert!(s.model.results.iter().all(|x| x.error.is_none()), "{:?}", s.model.results.iter().map(|x| &x.error).collect::<Vec<_>>());
    assert!((was - 84.2975).abs() < 1e-3, "{was}");
    let alone = bend_length(&mut converted_corner(CASE_B, false), 30.317);
    assert!((alone - was - 34.236838).abs() < 1e-3, "{was} against {alone}");
}

/// A conversion saved before this rebuilds with the bend it had, also through either edit of the
/// feature.
#[test]
fn a_conversion_saved_before_keeps_its_bend_ends() {
    for (normals, angle, cut) in [(CASE_A, 26.801, 14.924436), (CASE_B, 30.317, 34.236838)] {
        let alone = bend_length(&mut converted_corner(normals, false), angle);
        let s = converted_corner(normals, true);
        let (mut old, saved) = reopened_as_saved_before(&s);
        let was = bend_length(&mut old, angle);
        assert!((alone - was - cut).abs() < 1e-3, "{angle}°: {was} against {alone}");
        let feature = saved["features"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["type"] == "sheet_surface_convert")
            .unwrap_or_else(|| panic!("no conversion saved"));
        let params = json!({"body": "Base", "bends": feature["bends"].clone(), "rule": "TestRule"});
        run(&mut old, "timeline.redefine", json!({"feature": feature["id"].clone(), "command": "sheet.convert", "params": params}));
        assert!((bend_length(&mut old, angle) - was).abs() < 1e-9, "{angle}°: redefined");
        run(&mut old, "timeline.edit", json!({"feature": feature["id"].clone(), "set": {"bends": feature["bends"].clone()}}));
        assert!((bend_length(&mut old, angle) - was).abs() < 1e-9, "{angle}°: edited");
        // No edit sets the mark: the design stays as it was saved.
        run(&mut old, "timeline.edit", json!({"feature": feature["id"].clone(), "set": {"panel_clearance": true}}));
        assert!((bend_length(&mut old, angle) - was).abs() < 1e-9, "{angle}°: the mark set by an edit");
        assert!(!old.doc.to_json().contains("panel_clearance"), "{angle}°: still saved as it was");
    }
}

/// Where no rip runs away from a bend's end (a tray's square corners, a box's bend between square
/// rips) a conversion lays out as it did.
#[test]
fn square_corners_convert_as_they_did() {
    fn numbers(v: &Value, out: &mut Vec<f64>) {
        match v {
            Value::Number(n) => out.extend(n.as_f64()),
            Value::Array(a) => a.iter().for_each(|x| numbers(x, out)),
            Value::Object(o) => o.values().for_each(|x| numbers(x, out)),
            _ => {}
        }
    }
    let floor = [[50.0, 0.0, 0.0], [100.0, 30.0, 0.0], [50.0, 60.0, 0.0], [0.0, 30.0, 0.0]];
    for (tray, bends) in [(true, &floor[..]), (false, &floor[..1])] {
        let mut s = Session::default();
        relief_rule(&mut s, "notch");
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Base"}));
        let mut convert = json!({"body": "Base", "bends": bends});
        if tray {
            run(&mut s, "solid.shell", json!({"faces": [[50, 30, 30]], "thickness": 2.0}));
            convert["face"] = json!([50, 30, 0]);
        }
        run(&mut s, "sheet.convert", convert);
        let (mut old, _) = reopened_as_saved_before(&s);
        let [mut now, mut was] = [Vec::new(), Vec::new()];
        for (session, out) in [(&mut s, &mut now), (&mut old, &mut was)] {
            let flat = run(session, "sheet.flat_pattern", json!({"body": "Base"}));
            numbers(&flat["outline"], out);
            numbers(&flat["bends"], out);
        }
        assert!(!now.is_empty() && now.len() == was.len(), "tray {tray}: {} against {}", now.len(), was.len());
        assert!(now.iter().zip(&was).all(|(x, y)| (x - y).abs() < 1e-9), "tray {tray}");
    }
}

/// Fails the test if any feature of `s` did.
fn assert_built(s: &Session) {
    assert!(s.model.results.iter().all(|x| x.error.is_none()), "{:?}", s.model.results.iter().map(|x| &x.error).collect::<Vec<_>>());
}

/// A hem, a fold or a lapped corner join made away from #35576's corner leaves its bend as the
/// conversion made it, though the whole sheet's bends are ended again after each.
#[test]
fn a_joint_added_elsewhere_keeps_the_bend_the_conversion_made() {
    // The middles of the floor's two free edges, which meet at its far corner.
    let left = [-133.959675, -74.215886, -16.0];
    let front = [-88.959675, -116.715886, -16.0];
    for added in ["hem", "fold"] {
        let mut s = converted_corner(CASE_B, true);
        let length = bend_length(&mut s, 30.317);
        assert!(length > 113.0, "{length}");
        if added == "hem" {
            run(&mut s, "sheet.hem", json!({"edges": [left], "length": 12, "body": "Base"}));
        } else {
            let line = [[-133.959675, -96.7, -16.0], [-113.959675, -116.715886, -16.0]];
            run(&mut s, "sheet.fold", json!({"points": line, "fixed": [-60.0, -60.0, -16.0], "body": "Base"}));
        }
        assert_built(&s);
        let after = bend_length(&mut s, 30.317);
        assert!((after - length).abs() < 1e-9, "{added}: {after} from {length}");
    }
    // A corner join takes edge names, which a sheet converted from patches has none of: the two
    // flanges' corner is joined on the sheet itself.
    let mut s = converted_corner(CASE_B, true);
    run(&mut s, "sheet.flange", json!({"edges": [left, front], "height": 20, "body": "Base"}));
    assert_built(&s);
    let length = bend_length(&mut s, 30.317);
    assert!(length > 113.0, "{length}");
    // A full overlap runs one flange past the edge between them.
    for kind in [CornerJoinKind::Butt, CornerJoinKind::FullOverlap] {
        let after = joined_bend_length(&s, kind);
        assert!((after - length).abs() < 1e-9, "{kind:?}: {after} from {length}");
    }
}

/// The length of the 30.317 degree bend of `s`'s sheet once the corner of its two quarter turn
/// flanges is joined as `kind`.
fn joined_bend_length(s: &Session, kind: CornerJoinKind) -> f64 {
    use solidcraft_feature_sheet_metal::JointKind;
    let mut sheet = s.model.state().surface_sheets.first().cloned().unwrap_or_else(|| panic!("no sheet"));
    let flanges: Vec<usize> = sheet
        .sheet
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| matches!(&j.kind, JointKind::Bend(b) if (b.angle - FRAC_PI_2).abs() < 1e-6))
        .map(|(i, _)| i)
        .collect();
    let &[first, second] = flanges.as_slice() else { panic!("two flanges: {flanges:?}") };
    sheet.set_corner_join([first, second], first, kind, None, None).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
    sheet.build().unwrap_or_else(|e| panic!("{kind:?}: {e}"));
    let bend = sheet.bend_infos().into_iter().find(|b| (b.angle_deg - 30.317).abs() < 0.01);
    bend.map_or_else(|| panic!("{kind:?}: no bend of 30.317°"), |b| b.length)
}

/// Takes the tip off #35576's side, 6 mm along each of its two rips, through its thickness.
fn cut_the_sides_tip(s: &mut Session) {
    let plane = json!({"origin": [-0.17101, 0.0, 0.469846], "x_dir": [-0.777792, -0.561159, -0.283093], "y_dir": [-0.527317, 0.827708, -0.191927]});
    run(s, "sketch.create", json!({"name": "Tip", "plane": plane}));
    let points = [[0.0, 0.0], [6.0, 0.0], [-4.483745, -3.986983]];
    run(s, "sketch.line", json!({"sketch": "Tip", "points": points, "closed": true, "connect": true, "infer": false}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Tip", "distance": 5, "operation": "cut"}));
}

/// A later cut that takes material from the side, past the rip from #35576's bend, leaves the bend
/// as it was, live, reopened and through undo, though there is then room for a longer one.
#[test]
fn a_cut_past_the_rip_leaves_the_bend_as_it_was() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    for validation in [solidcraft_kernel::Validation::EachFeature, solidcraft_kernel::Validation::EachStep] {
        let mut s = converted_corner(CASE_B, true);
        s.set_validation(validation);
        let (length, whole) = (bend_length(&mut s, 30.317), volume(&mut s));
        cut_the_sides_tip(&mut s);
        assert_built(&s);
        let less = volume(&mut s);
        assert!(less < whole - 1.0 && less > whole - 100.0, "{validation:?}: {less} from {whole}");
        let after = bend_length(&mut s, 30.317);
        assert!((after - length).abs() < 1e-9, "{validation:?}: {after} from {length}");
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}"));
        let mut reopened = Session::new(doc);
        assert_built(&reopened);
        assert!((bend_length(&mut reopened, 30.317) - length).abs() < 1e-9, "{validation:?}: reopened");
        run(&mut s, "edit.undo", json!({}));
        assert!((bend_length(&mut s, 30.317) - length).abs() < 1e-9, "{validation:?}: undone");
        run(&mut s, "edit.redo", json!({}));
        assert_built(&s);
        assert!((bend_length(&mut s, 30.317) - length).abs() < 1e-9, "{validation:?}: redone");
    }
}

/// A hem beside the corner, on a wing whose ripped edge is 12 mm long, stands where the longer
/// bend would run: the bend ends by the rip's plane again, as far off the hem as it was.
#[test]
fn a_bend_keeps_its_gap_off_a_hem_beside_its_corner() {
    let (mut s, bends, edge) = mitred_corner_with_wing(CASE_B, true, Some(12.0));
    run(&mut s, "sheet.convert", json!({"body": "Base", "bends": bends, "rule": "TestRule"}));
    assert_built(&s);
    let open = bend_length(&mut s, 30.317);
    let (mut old, _) = reopened_as_saved_before(&s);
    let held = bend_length(&mut old, 30.317);
    assert!(open > held + 20.0, "{open} against {held}");
    run(&mut s, "sheet.hem", json!({"edges": [edge], "length": 8, "gap": 1, "body": "Base"}));
    assert_built(&s);
    let hemmed = bend_length(&mut s, 30.317);
    assert!((hemmed - held).abs() < 1e-9, "{hemmed} with the hem, {held} by the rip's plane");
}

/// #35292: `sheet.recognize` without an explicit face must pick the drilled face pair on a
/// square bar (`160 x 20 x 20` with through-holes along Z or Y) and on a perforated plate
/// whose cutouts pull its net area below its un-drilled side face, keeping all through-holes
/// in the flat pattern rather than silently dropping them.
#[test]
fn a_drilled_square_bar_recognizes_the_drilled_face_and_keeps_its_holes() {
    use std::f64::consts::PI;

    let check_square_bar = |rot: Option<([i32; 3], &str)>, name: &str| {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "T20", "thickness": "20 mm", "k_factor": 0.504, "bend_radius": "31.25 mm", "active": true}));
        run(&mut s, "solid.box", json!({"length": 160, "width": 20, "height": 20}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 10], "radius": 3.3}));
        run(&mut s, "sketch.circle.center", json!({"center": [140, 10], "radius": 3.3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Holes", "distance": "20 mm", "operation": "cut"}));
        if let Some((axis, angle)) = rot {
            run(&mut s, "solid.move", json!({"bodies": ["Body1"], "axis": axis, "angle": angle}));
        }
        let want_area = 160.0 * 20.0 - 2.0 * PI * 3.3 * 3.3;
        assert!((body_volume(&s, "Body1") - want_area * 20.0).abs() < 1.0, "{name}: holes must be cut before recognize");
        run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "T20"}));
        let fp = run(&mut s, "sheet.flat_pattern", json!({"body": "Body1"}));
        let blank = fp["blank_size_mm"].as_array().unwrap();
        let bw = blank[0].as_f64().unwrap();
        let bh = blank[1].as_f64().unwrap();
        let (lo, hi) = (bw.min(bh), bw.max(bh));
        assert!((hi - 160.0).abs() < 1e-3 && (lo - 20.0).abs() < 1e-3, "{name}: blank={blank:?}");
        let cutouts = fp["cutouts"].as_array().map_or(0, Vec::len);
        assert_eq!(cutouts, 2, "{name}: expected 2 circular cutouts, got {fp}");
        let got_area = area(&recognize(&s, "Body1", ConvertRule { thickness: 20.0, k_factor: 0.504, bend_radius: 31.25, ..TEST }, &[], &[]).unwrap());
        assert!((got_area - want_area).abs() < 0.1, "{name}: area={got_area} vs want={want_area}");
    };
    check_square_bar(None, "square bar holes along Z");
    check_square_bar(Some(([1, 0, 0], "90 deg")), "square bar holes along Y");
    check_square_bar(Some(([0, 1, 0], "90 deg")), "square bar holes along X");

    // Perforated plate 160 x 22 x 20 whose 6 x R=4.5 holes cut its net area (3138.3 mm^2)
    // below its un-drilled 160 x 20 side face (3200 mm^2), while its outer outline area
    // (3520 mm^2) is strictly larger.
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "T20", "thickness": "20 mm", "k_factor": 0.504, "bend_radius": "31.25 mm", "active": true}));
    run(&mut s, "solid.box", json!({"length": 160, "width": 22, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Perf"}));
    for x in [20.0, 44.0, 68.0, 92.0, 116.0, 140.0] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 11.0], "radius": 4.5}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Perf", "distance": "20 mm", "operation": "cut"}));
    run(&mut s, "sheet.recognize", json!({"body": "Body1", "rule": "T20"}));
    let fp = run(&mut s, "sheet.flat_pattern", json!({"body": "Body1"}));
    let cutouts = fp["cutouts"].as_array().map_or(0, Vec::len);
    assert_eq!(cutouts, 6, "perforated plate: expected 6 cutouts, got {fp}");
}

/// `sheet-recognize-drilled-bar-before-35292.sc` is the drilled 160 x 20 x 20 square bar above,
/// saved with its model by a build of `main` from just before #35292: `sheet.recognize` ranked
/// start faces by net area, picked an un-drilled side face, and dropped both through-holes
/// (64000 mm³, 0 cutouts). Now it ranks by outer outline area and hole count, picks the drilled
/// face, and keeps both holes (`64000 - 2 * pi * 3.3^2 * 20 ≈ 62631.5 mm³`, 2 cutouts). A window
/// shows the saved model at once and rebuilds it beside the window; even with every feature's
/// kernel result numbers set to this build's, the `"recognize-start-face-outer-area-35292"` salt
/// rebuilds `SheetRecognize` once, keeps the saved bar and says it came out differently, and Undo
/// shows the rebuilt bar with both holes back.
#[test]
fn a_drilled_square_bar_saved_before_outer_area_ranking_says_it_came_out_differently() {
    use std::f64::consts::PI;
    use std::io::{Read as _, Write as _};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drilled-bar.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-recognize-drilled-bar-before-35292.sc")).unwrap();
    // The same file with each feature's result tag at this build's numbers, so only the
    // `"recognize-start-face-outer-area-35292"` salt triggers the rebuild.
    let retagged = dir.path().join("retagged.sc");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&retagged).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut cache: Value = serde_json::from_slice(&data).unwrap();
            for feature in cache["model"]["features"].as_array_mut().unwrap() {
                for (family, number) in feature["results"].as_object_mut().unwrap() {
                    let family = solidcraft_kernel::result_versions::Family::named(family).unwrap();
                    *number = json!(solidcraft_kernel::result_versions::version(family));
                }
            }
            data = serde_json::to_vec(&cache).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();

    let saved_vol = 160.0 * 20.0 * 20.0;
    let rebuilt_vol = saved_vol - 2.0 * PI * 3.3 * 3.3 * 20.0;
    let cutouts_of = |s: &mut Session| run(s, "sheet.flat_pattern", json!({"body": "Body1"}))["cutouts"].as_array().map_or(0, Vec::len);
    for file in [path, retagged] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        assert_eq!(s.model.recomputed, 0, "{file:?} shown as saved at once");
        assert!((body_volume(&s, "Body1") - saved_vol).abs() < 0.1, "{file:?} shown as saved: {}", body_volume(&s, "Body1"));
        assert_eq!(cutouts_of(&mut s), 0, "{file:?} saved bar has 0 cutouts");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Body1 came out differently") && said.contains("Undo shows the rebuilt one"), "{file:?}: {said:?}");
        assert!((body_volume(&s, "Body1") - saved_vol).abs() < 0.1, "{file:?} kept as saved: {}", body_volume(&s, "Body1"));
        run(&mut s, "edit.undo", json!({}));
        assert!((body_volume(&s, "Body1") - rebuilt_vol).abs() < 0.1, "{file:?} rebuilt bar volume: {}", body_volume(&s, "Body1"));
        assert_eq!(cutouts_of(&mut s), 2, "{file:?} rebuilt bar recovers both through-holes");
    }
}
