//! The eight checks of the sheet metal plan (#34174, "3D first"), which deliver #6748: the masters are
//! surfaces in space, and the solid and the flat are each built from them. They were written before the
//! engine that passes them, and `tests/KNOWN_FAILING_TESTS` lists each one until its step is done. An engine
//! that makes the solid from the flat can't pass check 8; the others are parts it gets wrong or refuses.
//!
//! Every number here is worked out by hand in the comment beside it. None is read from a build. They change
//! only in a change that does nothing else.

use std::f64::consts::{FRAC_PI_2, PI};

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_kernel::Body;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A session on a rule 2 mm thick with a 1 mm gap and a bend radius of 3 mm.
fn sheet_session(k: f64) -> Session {
    let mut s = crate::session();
    let rule = json!({"name": "T2", "thickness": "2", "gap": "1", "bend_radius": "3", "k_factor": k, "relief_width": "3", "relief_depth": "2",
        "corner_relief": "6", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    s
}

/// A base flange on XY, its outline the closed chain through `points`.
fn base(s: &mut Session, points: &[[f64; 2]]) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.line", json!({"sketch": "Base", "points": points, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
}

/// The separate solids of the design, whichever bodies hold them.
fn parts(s: &Session) -> Vec<Body> {
    let state = s.model.state();
    let lumps = state.bodies.iter().flat_map(|b| b.body.lumps().unwrap_or_else(|e| panic!("{}: {e}", b.name)));
    lumps.filter(|b| b.material_region_count() > 0).collect()
}

fn volume(b: &Body) -> f64 {
    let v = solidcraft_kernel::measure_mass(b).unwrap_or_else(|e| panic!("{e}")).volume;
    assert!(v.is_finite(), "a volume that can be compared");
    v
}

/// The closest distance between the metal of two parts.
fn apart(a: &Body, b: &Body) -> f64 {
    let mesh = |b: &Body| b.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap_or_else(|e| panic!("{e}"));
    let (ma, mb) = (mesh(a), mesh(b));
    let shape = solidcraft_kernel::DistanceShape::new;
    let d = solidcraft_kernel::body_distance(&shape(a, &ma, 0.01), &shape(b, &mb, 0.01), f64::INFINITY).unwrap_or_else(|e| panic!("{e}"));
    let d = d.unwrap_or_else(|| panic!("no distance between two parts"));
    assert!(d.exact, "measured on the faces, not on their meshes");
    d.distance
}

/// Which panel of `surface` the metal `b` lies along, to 1e-3 mm. No point of `b` is farther than its thickness
/// `t` from that panel; one face of `b` is on the panel all over, and one is `t` off it all over.
fn panel_under(b: &Body, surface: &Body, t: f64) -> usize {
    let mesh = b.mesh(&solidcraft_kernel::MeshTolerance::chord(0.1)).unwrap_or_else(|e| panic!("{e}"));
    let corners: std::collections::BTreeSet<(u32, u32)> =
        mesh.triangles.iter().zip(&mesh.tri_face).flat_map(|(t, face)| t.iter().map(|corner| (*face, *corner))).collect();
    let along = |panel: usize| {
        let points: Vec<(usize, [f64; 3])> = corners.iter().map(|(_, corner)| (panel, mesh.positions[*corner as usize].into())).collect();
        let off = surface.closest_on_faces(&points).unwrap_or_else(|e| panic!("{e}"));
        // The least and the most each face of the metal is off the panel.
        let mut faces = std::collections::BTreeMap::new();
        for ((face, _), off) in corners.iter().zip(off) {
            let off = off.unwrap_or_else(|| panic!("no distance from a panel")).distance;
            let (least, most) = faces.entry(*face).or_insert((off, off));
            (*least, *most) = (off.min(*least), off.max(*most));
        }
        let all = |at: f64| faces.values().filter(|(least, most)| (least - at).abs() <= 1e-3 && (most - at).abs() <= 1e-3).count();
        faces.values().all(|(_, most)| *most <= t + 1e-3) && all(0.0) == 1 && all(t) == 1
    };
    let panels: Vec<usize> = (0..surface.face_count()).filter(|panel| along(*panel)).collect();
    assert_eq!(panels.len(), 1, "the metal lies along one panel, its thickness deep: {panels:?}");
    panels[0]
}

/// Every point of face `panel` of `surface` more than 5 mm from its other face has metal of `b` on it: only the
/// rip between the two takes any of the panel away.
fn covered(b: &Body, surface: &Body, panel: usize) {
    let mesh = surface.mesh(&solidcraft_kernel::MeshTolerance::chord(0.1)).unwrap_or_else(|e| panic!("{e}"));
    let corners: std::collections::BTreeSet<u32> =
        mesh.triangles.iter().zip(&mesh.tri_face).filter(|(_, face)| **face as usize == panel).flat_map(|(t, _)| t.iter().copied()).collect();
    let points: Vec<[f64; 3]> = corners.iter().map(|c| mesh.positions[*c as usize].into()).collect();
    let off = |body: &Body, faces: &[usize]| -> Vec<f64> {
        let pairs: Vec<(usize, [f64; 3])> = points.iter().flat_map(|p| faces.iter().map(|f| (*f, *p))).collect();
        let off = body.closest_on_faces(&pairs).unwrap_or_else(|e| panic!("{e}"));
        let off: Vec<f64> = off.into_iter().map(|c| c.map_or(f64::INFINITY, |c| c.distance)).collect();
        off.chunks(faces.len()).map(|each| each.iter().copied().fold(f64::INFINITY, f64::min)).collect()
    };
    let rip = off(surface, &[1 - panel]);
    let metal = off(b, &(0..b.face_count()).collect::<Vec<_>>());
    let away: Vec<f64> = rip.iter().zip(&metal).filter(|(rip, _)| **rip > 5.0).map(|(_, metal)| *metal).collect();
    assert!(away.len() > 100, "points of the panel away from the rip: {}", away.len());
    let bare = away.iter().filter(|off| **off > 1e-3).count();
    assert_eq!(bare, 0, "of {} points of the panel, this many have no metal on them", away.len());
}

/// What the design's features warn of now, one text.
fn warnings(s: &Session) -> String {
    s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>().join("\n")
}

fn near(got: f64, want: f64, by: f64, what: &str) {
    assert!((got - want).abs() <= by, "{what}: {got}, not {want}");
}

/// Check 1. Two balls of radius 60, 70 apart, joined: two spherical faces that meet along a circle. As sheet
/// metal, 2 mm inward, they are two panels curved both ways, and the circle is ripped.
///
/// Each panel's edge is cut square to it, so along the ball's own radius. The metal of the two is closest at
/// the outer rims, mirrored in the plane x = 35 between the centers: a rim half the 1 mm gap from it is at
/// x = 34.5, where the radius makes an angle with the x axis whose cosine is 34.5/60 = 0.575. What is left of
/// the shell from 58 to 60 is a sector of volume 2π/3 (60³ - 58³)(1 + 0.575) = 68,902.67 mm³.
#[test]
fn check_1_two_panels_curved_both_ways_build_and_part_along_their_curved_edge() {
    let mut s = sheet_session(0.44);
    run(&mut s, "solid.sphere", json!({"radius": "60", "center": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.sphere", json!({"radius": "60", "center": [70, 0, 0], "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    run(&mut s, "sheet.convert", json!({"body": "A"}));
    let p = parts(&s);
    assert_eq!(p.len(), 2, "two panels with a rip between them");
    let sector = 2.0 * PI / 3.0 * (60f64.det_powi(3) - 58f64.det_powi(3)) * (1.0 + 34.5 / 60.0);
    for b in &p {
        near(volume(b), sector, sector * 1e-6, "a panel's volume");
    }
    near(apart(&p[0], &p[1]), 1.0, 1e-4, "the gap, metal to metal");
    assert!(warnings(&s).contains("flat"), "a panel curved both ways has no exact flat, and says so: {}", warnings(&s));
}

/// Check 1 again, on panels no formula describes, so a route for spheres can't pass it: two lofts, each
/// through three 3D splines, that share the first one. They are bulged along their length and across it, so a
/// route for ruled surfaces can't pass it either. The surfaces stay beside the sheet (`keep_body`), and the
/// metal is measured from them.
#[test]
fn check_1_two_free_form_panels_build_and_part_along_their_curved_edge() {
    let mut s = sheet_session(0.44);
    // Seven points of a bulged rib, its ends 80 sin 60° = 69.3 below and above the plane z = 0.
    let rib = |y: f64, bulge: f64, x: f64| -> Vec<[f64; 3]> {
        (0..7)
            .map(|i| {
                let a = (-60.0 + 20.0 * f64::from(i)).to_radians();
                [x + bulge * a.det_cos(), y * (a * 0.6).det_cos(), 80.0 * a.det_sin()]
            })
            .collect()
    };
    let ribs = [
        ("C0", rib(0.0, 40.0, 0.0)),
        // Straight between C0 and C1 or C2 the middle would be at 32.5 and -17.5: these stand 4.5 and 5.5 out of that.
        ("M1", rib(30.0, 37.0, -12.0)),
        ("C1", rib(60.0, 25.0, -35.0)),
        ("M2", rib(-30.0, 37.0, -12.0)),
        ("C2", rib(-60.0, 25.0, -35.0)),
    ];
    for (name, points) in ribs {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        run(&mut s, "sketch.spline3d", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let section = |n: &str| json!({"sketch": n, "curves": ["w1"]});
    run(&mut s, "surface.loft", json!({"sections": [section("C0"), section("M1"), section("C1")], "body_name": "A"}));
    run(&mut s, "surface.loft", json!({"sections": [section("C0"), section("M2"), section("C2")], "body_name": "B"}));
    run(&mut s, "surface.stitch", json!({"bodies": ["A", "B"], "allow_open": true}));
    let surfaces = s.model.state().bodies.clone();
    assert_eq!(surfaces.len(), 1, "one surface body of two faces");
    let surface = surfaces[0].body.clone();
    run(&mut s, "sheet.convert", json!({"body": surfaces[0].name, "keep_body": true}));
    let made = parts(&s);
    assert_eq!(made.len(), 2, "two panels with a rip between them");
    near(apart(&made[0], &made[1]), 1.0, 1e-3, "the gap, metal to metal");
    // The metal runs from the surface to 2 mm off it: a panel's volume is its area's 2 mm, but for the
    // curvature (the tightest radii are over 40 mm along the ribs and about 45 mm across them, so under
    // 1/40 + 1/45 of it) and the strip the rip takes.
    let area: f64 = surface.faces(1e-3).unwrap_or_else(|e| panic!("{e}")).iter().map(|f| f.area).sum();
    let metal: f64 = made.iter().map(volume).sum();
    near(metal, 2.0 * area, 2.0 * area * 0.06, "the metal of both panels");
    let under = [0, 1].map(|i| panel_under(&made[i], &surface, 2.0));
    assert_ne!(under[0], under[1], "each panel is made from a surface of its own");
    for (b, panel) in made.iter().zip(under) {
        covered(b, &surface, panel);
    }
    assert!(warnings(&s).contains("flat"), "{}", warnings(&s));
}

/// Check 2. A closed tube, 30 mm outside radius, 2 mm thick, 100 mm long: π (30² - 28²) 100 = 36,442.47 mm³,
/// in one piece, with a warning that it has no flat. Slit 1 mm wide by the user, it unfolds.
///
/// The slit is cut square to the sheet, so it takes each fiber (a radius from 28 to 30) that meets the tool.
/// The tool reaches 0.5 mm either side of the x axis, so those are the fibers within asin(0.5/28) of it. The
/// slit tube is one part of (30² - 28²)/2 (2π - 2 asin(0.5/28)) 100 = 36,235.32 mm³. The tube is rolled, not
/// bent, so its neutral fiber is in the middle, at 29 mm (DIN 6935: K 0.5, not the rule's 0.44 for bends), and
/// the flat is 29 (2π - 2 asin(0.5/28)) = 181.177 mm wide.
#[test]
fn check_2_a_closed_tube_is_whole_with_a_warning_and_unfolds_once_slit() {
    let mut s = sheet_session(0.44);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "O"}));
    run(&mut s, "sketch.circle.center", json!({"sketch": "O", "center": [0, 0], "radius": "30"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "O", "distance": "100", "body_name": "T"}));
    run(&mut s, "sheet.convert", json!({"body": "T"}));
    let p = parts(&s);
    assert_eq!(p.len(), 1);
    near(volume(&p[0]), PI * (900.0 - 784.0) * 100.0, 1e-3, "the closed tube's volume");
    assert!(warnings(&s).contains("flat"), "a closed tube says it has no flat: {:?}", warnings(&s));
    let slit = json!({"corner": [20, -0.5, -10], "length": "20", "width": "1", "height": "120", "operation": "cut"});
    run(&mut s, "solid.box", slit);
    let turn = 2.0 * PI - 2.0 * (0.5f64 / 28.0).det_asin();
    let p = parts(&s);
    assert_eq!(p.len(), 1, "slit, it is still one part");
    near(volume(&p[0]), (900.0 - 784.0) / 2.0 * turn * 100.0, 1e-3, "the slit tube's volume");
    assert_eq!(warnings(&s), "", "slit, it unfolds");
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let size = [0, 1].map(|i| flat["flat_size_mm"][i].as_f64().unwrap_or(f64::NAN));
    near(size[0].max(size[1]), 29.0 * turn, 1e-3, "the flat's width");
    near(size[0].min(size[1]), 100.0, 1e-6, "the flat's length");
}

/// The design's volume and area. With its corners they say whether a hole's edge moved between two of them.
fn size(s: &Session) -> [f64; 2] {
    let all: Vec<_> = parts(s).iter().map(|b| solidcraft_kernel::measure_mass(b).unwrap_or_else(|e| panic!("{e}"))).collect();
    [all.iter().map(|m| m.volume).sum(), all.iter().map(|m| m.area).sum()]
}

/// The corners of the design's parts, in one order.
fn corners(s: &Session) -> Vec<[f64; 3]> {
    let mut all: Vec<[f64; 3]> =
        parts(s).iter().flat_map(|b| b.try_record().unwrap_or_else(|e| panic!("{e}")).vertices.iter().map(|v| v.point).collect::<Vec<_>>()).collect();
    all.sort_by(|a, b| a.iter().zip(b).map(|(p, q)| p.total_cmp(q)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal));
    all
}

/// Check 3. The K-factor says where the flat's length is measured. It is no size of the 3D part, so a tray
/// with corner reliefs, and a wall with a hole through its bend, stay where they are from K 0.25 to 0.5.
#[test]
fn check_3_the_k_factor_moves_no_panel_bend_cut_or_corner() {
    let rect = [[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]];
    let tray = |k: f64| {
        let mut s = sheet_session(k);
        base(&mut s, &rect);
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 0], [100, 30, 0], [50, 60, 0], [0, 30, 0]], "height": "30"}));
        (corners(&s), size(&s))
    };
    let drilled = |k: f64| {
        let mut s = sheet_session(k);
        base(&mut s, &rect);
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 0]], "height": "30"}));
        // Square to the bend, through its middle: the bend's axis is at y = 5, z = -3.
        let hole = json!({"base": [50, -20, 22], "axis": [0, 1, -1], "diameter": "4", "height": "60", "operation": "cut"});
        run(&mut s, "solid.cylinder", hole);
        (corners(&s), size(&s))
    };
    let built = [("the tray", tray(0.25), tray(0.5)), ("the drilled wall", drilled(0.25), drilled(0.5))];
    for (what, (a, size), (b, size_after)) in built {
        for (is, was) in size_after.iter().zip(size) {
            near(*is, was, was * 1e-9, &format!("{what}: its volume and area"));
        }
        assert_eq!(a.len(), b.len(), "{what}");
        for (p, q) in a.iter().zip(&b) {
            let moved = p.iter().zip(q).map(|(x, y)| (x - y).det_powi(2)).sum::<f64>().sqrt();
            assert!(moved < 1e-9, "{what}: {p:?} moved {moved} mm to {q:?}");
        }
    }
}

/// Check 3, perforation. The pattern is anchored to one panel, so its holes there stay where they are. It runs
/// on through the bend as it does on the blank, so past the bend it moves by the change in the bend's length:
/// for 90°, π/2 x 2 mm x (0.5 - 0.25) = 0.785 mm.
#[test]
fn check_3_perforation_stays_on_its_panel_and_moves_past_a_bend_by_the_bends_length() {
    let holes = |k: f64| -> [Vec<[f64; 3]>; 2] {
        let mut s = sheet_session(k);
        base(&mut s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]]);
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 0]], "height": "40"}));
        run(&mut s, "sheet.perforate", json!({"diameter": "4", "pitch": "12", "margin": "3", "cut": "model"}));
        let mut on: [Vec<[f64; 3]>; 2] = Default::default();
        for b in parts(&s) {
            for e in 0..b.edge_count() {
                let Some(c) = solidcraft_kernel::edge_circle(&b, e) else { continue };
                // Whole circles of the holes: on the plate's top face (z = 2), and on the wall's outside (y = 0).
                if (c.radius - 2.0).abs() < 1e-6 && (c.center.z - 2.0).abs() < 1e-6 {
                    on[0].push(c.center.into());
                } else if (c.radius - 2.0).abs() < 1e-6 && c.center.y.abs() < 1e-6 {
                    on[1].push(c.center.into());
                }
            }
        }
        on
    };
    let ([plate, wall], [plate_after, wall_after]) = (holes(0.25), holes(0.5));
    let counts = [&plate, &wall, &plate_after, &wall_after].map(Vec::len);
    assert!(counts.iter().all(|n| *n > 10), "both panels are perforated: {counts:?}");
    // The holes of `p` that are not among those of `q`.
    let missing = |p: &[[f64; 3]], q: &[[f64; 3]]| -> Vec<[f64; 3]> {
        let same = |h: &[f64; 3], g: &[f64; 3]| (0..3).all(|i| (h[i] - g[i]).abs() <= 1e-9);
        p.iter().filter(|h| !q.iter().any(|g| same(h, g))).copied().collect()
    };
    let apart = |p: &[[f64; 3]], q: &[[f64; 3]]| [missing(p, q), missing(q, p)].concat();
    let stay = [apart(&plate, &plate_after), apart(&wall, &wall_after)].map(|moved| moved.is_empty());
    assert!(stay[0] != stay[1], "one panel holds the pattern, and only its holes stay: the plate's {}, the wall's {}", stay[0], stay[1]);
    // The other's move toward the bend: the plate's to a lower y, the wall's, which hangs down from it, to a higher z.
    let (axis, by, before, after) = if stay[0] { (2, 1.0, wall, wall_after) } else { (1, -1.0, plate, plate_after) };
    let mut moved = before;
    moved.iter_mut().for_each(|h| h[axis] += by * FRAC_PI_2 * 2.0 * 0.25);
    // A row may pass into the bend at one end or come in at the other, so the two are compared where both have holes.
    let reach = |h: &[[f64; 3]]| h.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), h| (low.min(h[axis]), high.max(h[axis])));
    let ((low, high), (low_after, high_after)) = (reach(&moved), reach(&after));
    let (low, high) = (low.max(low_after) - 1e-9, high.min(high_after) + 1e-9);
    let both = |h: &[[f64; 3]]| -> Vec<[f64; 3]> { h.iter().filter(|h| (low..=high).contains(&h[axis])).copied().collect() };
    let (moved, after) = (both(&moved), both(&after));
    assert!(moved.len() > 10, "rows at both: {}", moved.len());
    assert_eq!(apart(&moved, &after), Vec::<[f64; 3]>::new(), "the holes past the bend move by the change in its length");
}

/// Check 4. A flat wall 60 wide and an arc over it, `rise` high, both 100 long, ripped along both edges they
/// share. The rule's gap is 1 mm, so the metal of the two is 1 mm apart where it is closest, whatever the arc's
/// radius, the angle it meets the flat at, and the side the metal is on.
#[test]
fn check_4_a_rip_against_a_curved_wall_leaves_the_gap_metal_to_metal() {
    let mut wrong = Vec::new();
    // Radii of 50, 32.5, 30 and 31.25 mm, at 37, 67, 90 and 106 degrees; then the first with its metal outside.
    for (rise, direction) in [(10.0, "inside"), (20.0, "inside"), (30.0, "inside"), (40.0, "inside"), (10.0, "outside")] {
        let mut s = sheet_session(0.44);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": [30, 0], "through": [0, rise], "end": [-30, 0]}));
        run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[-30, 0], [30, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": "100", "body_name": "B"}));
        run(&mut s, "sheet.convert", json!({"body": "B", "skip": [[0, 1, 0], [0, 1, 100]], "direction": direction}));
        let p = parts(&s);
        assert_eq!(p.len(), 2, "rise {rise}, {direction}: a flat panel and a curved one");
        // Each of the two rips by itself: the half of both panels on its side of the middle.
        for (side, x) in [("left", [-100.0, 0.0]), ("right", [0.0, 100.0])] {
            let half = solidcraft_kernel::box_solid(Vec3::new(x[0], -100.0, -10.0), Vec3::new(x[1], 100.0, 110.0)).unwrap();
            let on = |b: &Body| solidcraft_kernel::boolean(b, &half, solidcraft_kernel::BoolOp::Intersect).unwrap().unwrap();
            let gap = apart(&on(&p[0]), &on(&p[1]));
            if (gap - 1.0).abs() > 1e-4 {
                wrong.push(format!("rise {rise}, metal {direction}, {side}: {gap:.4} mm"));
            }
        }
    }
    assert!(wrong.is_empty(), "a rip of 1 mm leaves {wrong:?}");
}

/// Check 5. On a plate 40 mm wide, two walls bent in by 135° from its long edges. At 15 mm they stand clear of
/// each other and build. At 60 mm they run through each other, and one sheet can't be in one place twice: the
/// flange is refused, both walls are named, and the design is as it was.
#[test]
fn check_5_walls_that_run_through_each_other_are_refused_naming_both() {
    let walls = |s: &mut Session, height: &str| {
        s.execute("sheet.flange", &json!({"type": "edge", "edges": [[50, 0, 0], [50, 40, 0]], "height": height, "angle": "135 deg", "name": "Walls"}))
    };
    let plate = [[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [0.0, 40.0]];
    let mut s = sheet_session(0.44);
    base(&mut s, &plate);
    walls(&mut s, "15").unwrap_or_else(|e| panic!("walls that clear each other build: {e}"));
    let names: Vec<String> = s.model.state().surface_sheets.iter().flat_map(|x| x.sheet.panels.iter().skip(1).map(|p| p.name.clone())).collect();
    assert_eq!(names.len(), 2, "{names:?}");

    let mut s = sheet_session(0.44);
    base(&mut s, &plate);
    let before = s.doc.to_json();
    let said = walls(&mut s, "60").err().map(|e| e.to_string());
    let said = said.unwrap_or_else(|| panic!("walls that cross were built, {} mm³", parts(&s).iter().map(volume).sum::<f64>()));
    assert!(said.contains("run through each other"), "{said}");
    assert!(names.iter().all(|n| said.contains(n.as_str())), "names both of {names:?}: {said}");
    assert_eq!(s.doc.to_json(), before, "a refused feature changes nothing");
}

/// Check 6. A slot 20 mm wide with a wall 16 mm high bent down from each of its long edges. Folded, the walls
/// are 20 mm apart. Flat, each reaches 16 - 2 x 5 + π/2 (3 + 0.88) = 12.09 mm into the slot, so the two run over
/// each other: it builds, with a note. With one wall cut off below its bend, the other's 12.09 mm fits, and the
/// note goes.
#[test]
fn check_6_a_flat_that_runs_over_itself_is_a_note_that_goes_once_it_does_not() {
    let mut s = sheet_session(0.44);
    base(&mut s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [20.0, 40.0], [20.0, 60.0], [100.0, 60.0], [100.0, 100.0], [0.0, 100.0]]);
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[60, 40, 0], [60, 60, 0]], "height": "16"}));
    assert_eq!(parts(&s).len(), 1);
    assert!(warnings(&s).contains("overlap"), "the flat runs over itself, and says so: {:?}", warnings(&s));
    // 1 mm across the wall at y = 40, just under its bend (the bend ends 5 mm below the plate's top).
    let slit = json!({"corner": [10, 35, -5], "length": "100", "width": "8", "height": "1", "operation": "cut"});
    run(&mut s, "solid.box", slit);
    assert_eq!(parts(&s).len(), 2, "the wall is a part of its own");
    assert!(!warnings(&s).contains("overlap"), "{}", warnings(&s));
}

/// Check 7. The masters, read back: every panel a face in space, every edge two panels share once, with what it
/// is. A plate 100 x 60, a wall 30 mm high from one long edge, and, by a later feature, a lip 20 mm wide from
/// that wall's far edge.
///
/// The masters lie on the side the plate's sketch is not on, z = 2, the outside of both bends, and run to the
/// virtual sharps: 100 x 60 at z = 2, 100 x 30 at y = 0 down to z = -28, and 100 x 20 at z = -28.
#[test]
fn check_7_the_masters_are_faces_and_edges_in_space() {
    let mut s = sheet_session(0.44);
    base(&mut s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]]);
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 0]], "height": "30"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 2, -28]], "height": "20"}));
    let m = run(&mut s, "sheet.masters", json!({}));
    let number = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut areas: Vec<f64> = list(&m["panels"]).iter().map(|p| number(&p["area_mm2"])).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 3, "{m}");
    for (got, want) in areas.iter().zip([2000.0, 3000.0, 6000.0]) {
        near(*got, want, 1e-6, "a panel's area on the masters");
    }
    let shared: Vec<Value> = list(&m["edges"]).into_iter().filter(|e| list(&e["panels"]).len() == 2).collect();
    assert_eq!(shared.len(), 2, "each shared edge once: {m}");
    for (z, edge) in [2.0, -28.0].iter().zip({
        let mut by_height = shared.clone();
        by_height.sort_by(|a, b| number(&b["start"][2]).total_cmp(&number(&a["start"][2])));
        by_height
    }) {
        assert_eq!(edge["kind"], "bend", "{edge}");
        near(number(&edge["angle_deg"]), 90.0, 1e-9, "the bend's angle");
        near(number(&edge["radius_mm"]), 3.0, 1e-12, "the bend's radius");
        let mut x: Vec<f64> = ["start", "end"].iter().map(|k| number(&edge[*k][0])).collect();
        x.sort_by(f64::total_cmp);
        near(x[0], 0.0, 1e-9, "where the edge starts");
        near(x[1], 100.0, 1e-9, "where the edge ends");
        for k in ["start", "end"] {
            near(number(&edge[k][1]), 0.0, 1e-9, "the edge's y");
            near(number(&edge[k][2]), *z, 1e-9, "the edge's z");
        }
    }
}

/// Set for a process whose flat fails (check 8).
const NO_FLAT: &str = "SOLIDCRAFT_TEST_NO_FLAT";
/// The commands that ask for the flat itself.
const ASKS_FOR_THE_FLAT: [&str; 5] = ["sheet.unfold", "sheet.refold", "sheet.flat_pattern", "sheet.export_dxf", "sheet.export_bend_table"];

/// Check 8. Every sheet part of the kernel rig (`tests/kernel-cases/sheet-metal`) that has a volume worked out by
/// hand and never asks for the flat, built with the flat failing at every call: the same volumes. A solid that
/// needs the flat can't pass this. It runs in a process of its own, so no other test loses its flat.
#[test]
fn check_8_every_part_builds_with_the_flat_failing() {
    const NAME: &str = "sheet_3d_first::check_8_every_part_builds_with_the_flat_failing";
    if std::env::var_os(NO_FLAT).is_none() {
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe).args(["--exact", NAME, "--nocapture"]).env(NO_FLAT, "1").output().unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(said.contains("1 passed") || said.contains("1 failed"), "the test ran in its own process: {said}");
        assert!(out.status.success(), "{said}");
        return;
    }
    solidcraft_feature_sheet_metal::the_flat_fails_from_now_on();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/kernel-cases/sheet-metal");
    let read = |p: std::path::PathBuf| -> Option<Value> { serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok() };
    let (mut built, mut wrong) = (0, Vec::new());
    let mut cases: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| Some(e.ok()?.path())).filter(|p| p.is_dir()).collect();
    cases.sort();
    for case in cases {
        let (Some(recipe), Some(expected)) = (read(case.join("recipe.json")), read(case.join("expected.json"))) else { continue };
        let steps = recipe["commands"].as_array().cloned().unwrap_or_default();
        let Some(want) = expected["volume_mm3"].as_f64() else { continue };
        if steps.iter().any(|c| c["command"].as_str().is_none_or(|c| ASKS_FOR_THE_FLAT.contains(&c))) {
            continue;
        }
        let mut s = crate::session();
        let failed = steps.iter().find_map(|c| s.execute(c["command"].as_str().unwrap_or_default(), &c["params"]).err());
        let got: f64 = parts(&s).iter().map(volume).sum();
        let name = case.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match failed {
            Some(e) => wrong.push(format!("{name}: {e}")),
            None if (got - want).abs() > want * 1e-6 => wrong.push(format!("{name}: {got} mm³, not {want}")),
            None => built += 1,
        }
    }
    assert!(built + wrong.len() >= 35, "the rig has {} such parts", built + wrong.len());
    assert!(wrong.is_empty(), "{built} parts built with no flat, {} did not:\n{}", wrong.len(), wrong.join("\n"));
}
