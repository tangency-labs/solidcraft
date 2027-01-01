//! The eight checks of the sheet metal plan (#34174, "3D first"), which deliver #6748: the masters are
//! surfaces in space, and the solid and the flat are each built from them. They were written before the
//! engine that passes them, and `tests/KNOWN_FAILING_TESTS` lists each one that fails until its step is done.
//! An engine that makes the solid from the flat can't pass check 8; the others are parts it gets wrong or
//! refuses.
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

/// What a part that can't be laid flat says, and no other note does.
const NO_FLAT_PATTERN: &str = "has no flat pattern";

/// What the design's features warn of now, one text.
fn warnings(s: &Session) -> String {
    s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>().join("\n")
}

fn near(got: f64, want: f64, by: f64, what: &str) {
    assert!((got - want).abs() <= by, "{what}: {got}, not {want}");
}

/// Check 1's two joined balls, as sheet metal.
fn joined_balls() -> Session {
    let mut s = sheet_session(0.44);
    run(&mut s, "solid.sphere", json!({"radius": "60", "center": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.sphere", json!({"radius": "60", "center": [70, 0, 0], "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    run(&mut s, "sheet.convert", json!({"body": "A"}));
    s
}

/// What is left of each of them (see check 1).
fn sector() -> f64 {
    2.0 * PI / 3.0 * (60f64.det_powi(3) - 58f64.det_powi(3)) * (1.0 + 34.5 / 60.0)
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
    let s = joined_balls();
    let p = parts(&s);
    assert_eq!(p.len(), 2, "two panels with a rip between them");
    for b in &p {
        near(volume(b), sector(), sector() * 1e-6, "a panel's volume");
    }
    near(apart(&p[0], &p[1]), 1.0, 1e-4, "the gap, metal to metal");
    assert!(warnings(&s).contains(NO_FLAT_PATTERN), "a panel curved both ways has no exact flat, and says so: {}", warnings(&s));
}

/// Check 1's two lofted panels, as sheet metal, and the surfaces they are made from.
fn lofted_panels() -> (Session, Body) {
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
    (s, surface)
}

/// Check 1 again, on panels no formula describes, so a route for spheres can't pass it: two lofts, each
/// through three 3D splines, that share the first one. They are bulged along their length and across it, so a
/// route for ruled surfaces can't pass it either. The surfaces stay beside the sheet (`keep_body`), and the
/// metal is measured from them.
#[test]
fn check_1_two_free_form_panels_build_and_part_along_their_curved_edge() {
    let (s, surface) = lofted_panels();
    let made = parts(&s);
    assert_eq!(made.len(), 2, "two panels with a rip between them");
    near(apart(&made[0], &made[1]), 1.0, 1e-3, "the gap, metal to metal");
    // The two meet at an angle that changes along the edge, so a cut back that is the same all along it leaves
    // the gap at one place only. Here it is measured low, in the middle and high.
    for z in [[-60.0, -40.0], [-10.0, 10.0], [40.0, 60.0]] {
        let slice = solidcraft_kernel::box_solid(Vec3::new(-200.0, -200.0, z[0]), Vec3::new(200.0, 200.0, z[1])).unwrap();
        let on = |b: &Body| solidcraft_kernel::boolean(b, &slice, solidcraft_kernel::BoolOp::Intersect).unwrap().unwrap();
        near(apart(&on(&made[0]), &on(&made[1])), 1.0, 1e-3, &format!("the gap from z = {} to {}", z[0], z[1]));
    }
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
    assert!(warnings(&s).contains(NO_FLAT_PATTERN), "{}", warnings(&s));
}

/// Check 2's closed tube, as sheet metal.
fn closed_tube() -> Session {
    let mut s = sheet_session(0.44);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "O"}));
    run(&mut s, "sketch.circle.center", json!({"sketch": "O", "center": [0, 0], "radius": "30"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "O", "distance": "100", "body_name": "T"}));
    run(&mut s, "sheet.convert", json!({"body": "T"}));
    s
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
    let mut s = closed_tube();
    let p = parts(&s);
    assert_eq!(p.len(), 1);
    near(volume(&p[0]), PI * (900.0 - 784.0) * 100.0, 1e-3, "the closed tube's volume");
    assert!(warnings(&s).contains(NO_FLAT_PATTERN), "a closed tube says it has no flat: {:?}", warnings(&s));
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

/// Check 3. The K-factor says where the flat's length is measured. It is no size of the 3D part, so a tray,
/// and a wall with a hole through its bend, stay where they are from K 0.25 to 0.5. Nothing is cut out of the
/// tray's corners: a relief's size is measured on the blank, so a relief may move.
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
    let built = crate::run_parallel(4, |i| match i {
        0 => tray(0.25),
        1 => tray(0.5),
        2 => drilled(0.25),
        _ => drilled(0.5),
    });
    let mut built = built.into_iter();
    let built = [("the tray", built.next().unwrap(), built.next().unwrap()), ("the drilled wall", built.next().unwrap(), built.next().unwrap())];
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

/// Check 3, perforation. With no panel named, a pattern is anchored to the plate here, which is both the sheet's
/// first panel and its largest, so the plate's holes stay where they are. It runs on through the bend as it does on the blank, so on the wall, past the bend,
/// each hole moves toward the bend by the change in the bend's length: for 90°, π/2 x 2 mm x (0.5 - 0.25) =
/// 0.785 mm.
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
    let mut results = crate::run_parallel(2, |i| holes(if i == 0 { 0.25 } else { 0.5 })).into_iter();
    let ([plate, wall], [plate_after, wall_after]) = (results.next().unwrap(), results.next().unwrap());
    let counts = [&plate, &wall, &plate_after, &wall_after].map(Vec::len);
    assert!(counts.iter().all(|n| *n > 10), "both panels are perforated: {counts:?}");
    // The holes of `p` that are not among those of `q`.
    let missing = |p: &[[f64; 3]], q: &[[f64; 3]]| -> Vec<[f64; 3]> {
        let same = |h: &[f64; 3], g: &[f64; 3]| (0..3).all(|i| (h[i] - g[i]).abs() <= 1e-9);
        p.iter().filter(|h| !q.iter().any(|g| same(h, g))).copied().collect()
    };
    let apart = |p: &[[f64; 3]], q: &[[f64; 3]]| [missing(p, q), missing(q, p)].concat();
    assert_eq!(apart(&plate, &plate_after), Vec::<[f64; 3]>::new(), "the plate holds the pattern, so its holes stay");
    // The wall hangs down from the plate, so toward the bend is up.
    let mut moved = wall;
    moved.iter_mut().for_each(|h| h[2] += FRAC_PI_2 * 2.0 * 0.25);
    // A row may pass into the bend at one end or come in at the other, so the two are compared where both have holes.
    let reach = |h: &[[f64; 3]]| h.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), h| (low.min(h[2]), high.max(h[2])));
    let ((low, high), (low_after, high_after)) = (reach(&moved), reach(&wall_after));
    let (low, high) = (low.max(low_after) - 1e-9, high.min(high_after) + 1e-9);
    let both = |h: &[[f64; 3]]| -> Vec<[f64; 3]> { h.iter().filter(|h| (low..=high).contains(&h[2])).copied().collect() };
    let (moved, after) = (both(&moved), both(&wall_after));
    assert!(moved.len() > 10, "rows at both: {}", moved.len());
    assert_eq!(apart(&moved, &after), Vec::<[f64; 3]>::new(), "the holes past the bend move by the change in its length");
}

/// Check 4's wall with an arc over it, as sheet metal.
fn arc_over_a_wall(rise: f64, direction: &str) -> Session {
    let mut s = sheet_session(0.44);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": [30, 0], "through": [0, rise], "end": [-30, 0]}));
    run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[-30, 0], [30, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": "100", "body_name": "B"}));
    run(&mut s, "sheet.convert", json!({"body": "B", "skip": [[0, 1, 0], [0, 1, 100]], "direction": direction}));
    s
}

/// Check 4. A flat wall 60 wide and an arc over it, `rise` high, both 100 long, ripped along both edges they
/// share. The rule's gap is 1 mm, so the metal of the two is 1 mm apart where it is closest, whatever the arc's
/// radius, the angle it meets the flat at, and the side the metal is on.
#[test]
fn check_4_a_rip_against_a_curved_wall_leaves_the_gap_metal_to_metal() {
    // Radii of 50, 32.5, 30 and 31.25 mm, at 37, 67, 90 and 106 degrees; then the first with its metal outside.
    let cases = [(10.0, "inside"), (20.0, "inside"), (30.0, "inside"), (40.0, "inside"), (10.0, "outside")];
    let wrong: Vec<String> = crate::run_parallel(cases.len(), |i| {
        let (rise, direction) = cases[i];
        let p = parts(&arc_over_a_wall(rise, direction));
        assert_eq!(p.len(), 2, "rise {rise}, {direction}: a flat panel and a curved one");
        // Each of the two rips by itself: the half of both panels on its side of the middle.
        let mut local = Vec::new();
        for (side, x) in [("left", [-100.0, 0.0]), ("right", [0.0, 100.0])] {
            let half = solidcraft_kernel::box_solid(Vec3::new(x[0], -100.0, -10.0), Vec3::new(x[1], 100.0, 110.0)).unwrap();
            let on = |b: &Body| solidcraft_kernel::boolean(b, &half, solidcraft_kernel::BoolOp::Intersect).unwrap().unwrap();
            let gap = apart(&on(&p[0]), &on(&p[1]));
            if (gap - 1.0).abs() > 1e-4 {
                local.push(format!("rise {rise}, metal {direction}, {side}: {gap:.4} mm"));
            }
        }
        local
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(wrong.is_empty(), "a rip of 1 mm leaves {wrong:?}");
}

/// Check 5. On a plate 40 mm wide, two walls bent in by 135° from its long edges. At 15 mm they stand clear of
/// each other and build. At 60 mm they run through each other, and one sheet can't be in one place twice: the
/// flange is refused, both walls are named, and the design is as it was.
///
/// With one of each, the long wall passes under the short one. The boxes around the two with their bends overlap
/// (the short one is at y from 28.0 to 32.9 and reaches 10.6 mm down, the long one at y from 7.1 to 43.8 and
/// 42.4 mm down), and their metal is 11.28 mm apart, so it builds.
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
    for (edge, height) in [([50, 0, 0], "60"), ([50, 40, 0], "15")] {
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [edge], "height": height, "angle": "135 deg"}));
    }
    assert_eq!(parts(&s).len(), 1, "one wall under the other builds");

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
/// note goes. The same two walls down from a window that is closed all around build with the note too.
///
/// Main refuses the window, and says so in two places that change with the step that brings the note:
/// `tongues_on_opposite_edges_share_their_hole_and_two_at_a_corner_are_refused` (`sheet_tests.rs`) and the sheet
/// metal skill's reference.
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

    let mut s = sheet_session(0.44);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    for points in [[[0, 0], [100, 0], [100, 100], [0, 100]], [[20, 40], [80, 40], [80, 60], [20, 60]]] {
        run(&mut s, "sketch.line", json!({"sketch": "Base", "points": points, "closed": true}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 40, 0], [50, 60, 0]], "height": "16"}));
    assert_eq!(parts(&s).len(), 1, "both walls stand in the window");
    assert!(warnings(&s).contains("overlap"), "the window's walls run over each other flat, and it says so: {:?}", warnings(&s));
}

/// Check 7's plate with a wall and a lip on it.
fn plate_wall_and_lip() -> Session {
    let mut s = sheet_session(0.44);
    base(&mut s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]]);
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 0]], "height": "30"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 2, -28]], "height": "20"}));
    s
}

/// Check 7. The masters, read back: every panel a face in space with its area and its corners, every edge two
/// panels share once, with what it is. A plate 100 x 60, a wall 30 mm high from one long edge, and, by a later feature, a lip 20 mm wide from
/// that wall's far edge.
///
/// The masters lie on the side the plate's sketch is not on, z = 2, the outside of both bends, and run to the
/// virtual sharps: 100 x 60 at z = 2, 100 x 30 at y = 0 down to z = -28, and 100 x 20 at z = -28.
#[test]
fn check_7_the_masters_are_faces_and_edges_in_space() {
    masters_are_where_they_belong(&mut plate_wall_and_lip());
}

/// What check 7 asks of its plate, wall and lip. Check 8 asks it with the flat off.
fn masters_are_where_they_belong(s: &mut Session) {
    let m = run(s, "sheet.masters", json!({}));
    let number = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut panels = list(&m["panels"]);
    panels.sort_by(|a, b| number(&a["area_mm2"]).total_cmp(&number(&b["area_mm2"])));
    assert_eq!(panels.len(), 3, "{m}");
    // The lip, the wall and the plate: the area of each, and the y and z of its two long edges.
    let by_hand = [(2000.0, [[0.0, -28.0], [20.0, -28.0]]), (3000.0, [[0.0, 2.0], [0.0, -28.0]]), (6000.0, [[0.0, 2.0], [60.0, 2.0]])];
    for (panel, (area, edges)) in panels.iter().zip(by_hand) {
        near(number(&panel["area_mm2"]), area, 1e-6, "a panel's area on the masters");
        let corners = list(&panel["corners"]);
        assert_eq!(corners.len(), 4, "{panel}");
        for corner in edges.iter().flat_map(|[y, z]| [[0.0, *y, *z], [100.0, *y, *z]]) {
            let at = |c: &Value| (0..3).all(|i| (number(&c[i]) - corner[i]).abs() <= 1e-9);
            assert!(corners.iter().any(at), "a corner at {corner:?}: {panel}");
        }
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

/// Which of its two times a process of check 8 builds the parts, [`FLAT_ON`] or [`FLAT_OFF`], and the file it
/// writes their shapes to.
const PASS: &str = "SOLIDCRAFT_TEST_FLAT";
const SHAPES: &str = "SOLIDCRAFT_TEST_SHAPES";
const FLAT_ON: &str = "on";
const FLAT_OFF: &str = "off";
/// The commands that turn the part into its flat or back.
const LAYS_FLAT: [&str; 2] = ["sheet.unfold", "sheet.refold"];
/// The commands that read the flat, and leave the part as it is.
const READS_THE_FLAT: [&str; 3] = ["sheet.flat_pattern", "sheet.export_dxf", "sheet.export_bend_table"];

/// A part check 8 builds.
struct Part {
    name: String,
    build: Box<dyn Fn() -> Session + Sync>,
    measure: fn(&Session) -> f64,
    /// The measure by hand, and how close the part comes to it.
    want: f64,
    by: f64,
    /// Whether it can be laid flat at all.
    lies_flat: bool,
}

/// The volume of all the design's parts.
fn metal(s: &Session) -> f64 {
    parts(s).iter().map(volume).sum()
}

/// The sheet parts of the kernel rig (`tests/kernel-cases/sheet-metal`) that have one volume worked out by hand
/// and aren't laid flat on the way, without the steps that only read the flat; and the parts of checks 1, 2, 4 and
/// 7, which bring panels curved both ways, a closed one, a rip against a curved wall and a chain of flanges.
///
/// A few of the rig's have corner reliefs. A relief's size is measured on the blank, along the lengths of the two
/// bends it lies between, which takes no sheet laid out. The perforated ones are plates with no bend: their holes
/// lie on the plate itself, which takes none either.
///
/// The plate, wall and lip of check 7: each bend takes 3 + 2 = 5 mm of the panels beside it, so they are 55, 20
/// and 15 long, and a bend is a quarter of a ring from 3 to 5: (55 + 20 + 15) 200 + 2 π/4 (5² - 3²) 100 =
/// 20,513.27 mm³.
///
/// And a part from each of four more ways to make or change a panel. Corner Join and Bead aren't here: no part of
/// theirs has a volume worked out by hand yet.
/// - A tab 20 x 10 on the plate's edge: (6000 + 200) 2 = 12,400 mm³.
/// - A contour of 40 and 30 along the middle of the sheet, 50 wide. The bend takes 4 mm of each along the middle:
///   (36 + 26) 2 x 50 + π/4 (5² - 3²) 50 = 6,828.32 mm³.
/// - An L of 40 and 30 along its outside, a solid read as sheet metal: (35 + 25) 2 x 50 + π/4 (5² - 3²) 50 =
///   6,628.32 mm³.
/// - A jog across the plate. It bends the metal that is there, so each bend takes its length along the blank,
///   π/2 (3 + 0.44 x 2) = 6.0947 mm, out of the 100: (100 - 2 x 6.0947) 2 x 60 + 2 π/4 (5² - 3²) 60 =
///   12,045.24 mm³. That length comes from the K-factor, and no sheet has to be laid out for it.
fn parts_that_need_no_flat() -> Vec<Part> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/kernel-cases/sheet-metal");
    let read = |p: std::path::PathBuf| -> Option<Value> { serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok() };
    let mut cases: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| Some(e.ok()?.path())).filter(|p| p.is_dir()).collect();
    cases.sort();
    let mut all: Vec<Part> = Vec::new();
    for case in cases {
        let (Some(recipe), Some(expected)) = (read(case.join("recipe.json")), read(case.join("expected.json"))) else { continue };
        let mut steps = recipe["commands"].as_array().cloned().unwrap_or_default();
        let Some(want) = expected["volume_mm3"].as_f64() else { continue };
        if steps.iter().any(|c| c["command"].as_str().is_none_or(|c| LAYS_FLAT.contains(&c))) {
            continue;
        }
        steps.retain(|c| c["command"].as_str().is_none_or(|c| !READS_THE_FLAT.contains(&c)));
        let build = move || {
            let mut s = crate::session();
            steps.iter().for_each(|c| _ = run(&mut s, c["command"].as_str().unwrap_or_default(), c["params"].clone()));
            s
        };
        let name = case.file_name().unwrap_or_default().to_string_lossy().into_owned();
        all.push(Part { name, build: Box::new(build), measure: metal, want, by: want * 1e-6, lies_flat: true });
    }
    assert!(all.len() >= 44, "the rig has {} such parts", all.len());
    let tube = PI * (900.0 - 784.0) * 100.0;
    let lip = (55.0 + 20.0 + 15.0) * 200.0 + 2.0 * PI / 4.0 * (25.0 - 9.0) * 100.0;
    let gap = |s: &Session| {
        let p = parts(s);
        assert_eq!(p.len(), 2, "two panels with a rip between them");
        apart(&p[0], &p[1])
    };
    let mut more = |name: &str, build: fn() -> Session, measure, want, by, lies_flat| {
        all.push(Part { name: name.into(), build: Box::new(build), measure, want, by, lies_flat });
    };
    more("two joined balls", joined_balls, metal, 2.0 * sector(), 2.0 * sector() * 1e-6, false);
    more("two lofted panels, their gap", || lofted_panels().0, gap, 1.0, 1e-3, false);
    more("a closed tube", closed_tube, metal, tube, 1e-3, false);
    more("an arc over a wall, their gap", || arc_over_a_wall(10.0, "inside"), gap, 1.0, 1e-4, true);
    more("a plate, a wall and a lip", plate_wall_and_lip, metal, lip, 1e-3, true);
    let quarter = FRAC_PI_2 / 2.0 * (25.0 - 9.0);
    more("a plate with a tab", plate_with_a_tab, metal, 12_400.0, 1e-3, true);
    more("a contour", contour, metal, (36.0 + 26.0) * 100.0 + quarter * 50.0, 1e-3, true);
    more("a solid read as sheet metal", solid_l, metal, (35.0 + 25.0) * 100.0 + quarter * 50.0, 1e-3, true);
    let along_the_blank = FRAC_PI_2 * (3.0 + 0.44 * 2.0);
    more("a jog", jog, metal, (100.0 - 2.0 * along_the_blank) * 120.0 + 2.0 * quarter * 60.0, 1e-3, true);
    all
}

fn plate_with_a_tab() -> Session {
    let mut s = sheet_session(0.44);
    base(&mut s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tab"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 60], "p1": [60, 70]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.tab", json!({"sketch": "Tab"}));
    s
}

fn contour() -> Session {
    let mut s = sheet_session(0.44);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    let along = json!({"type": "contour", "sketch": "Profile", "curves": ["l1", "l2"], "distance": 50, "orientation": "center"});
    run(&mut s, "sheet.flange", along);
    s
}

fn solid_l() -> Session {
    let mut s = sheet_session(0.44);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 50, "height": 2, "body_name": "L"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 2, "width": 50, "height": 30, "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[2, 25, 2]], "radius": 3, "body": "L"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 25, 0]], "radius": 5, "body": "L"}));
    run(&mut s, "sheet.recognize", json!({"body": "L", "rule": "T2"}));
    s
}

fn jog() -> Session {
    let mut s = sheet_session(0.44);
    base(&mut s, &[[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]]);
    run(&mut s, "sheet.jog", json!({"points": [[60, 0, 2], [60, 60, 2]], "offset": 20, "fixed": [10, 30, 2]}));
    s
}

/// Check 8. Every part of [`parts_that_need_no_flat`], built twice, each time in a process of its own, so nothing
/// the first one kept can answer for the second.
///
/// First as a user builds it: nothing folds a flat, and the measure is the one by hand. Then with the flat failing
/// at every call: the same measure, and the volume, area and corners of the first time to the last bit. An engine
/// that folds, and turns to the surfaces only when that fails, builds each part by two routes, and two routes
/// don't agree that closely. Asked for its flat then, each part says that the flat is off (or, where it can't be
/// laid flat, that it has none), so the switch still reaches what lays a sheet out, and the part is a sheet. The
/// masters are read with the flat off too.
#[test]
fn check_8_every_part_builds_with_the_flat_failing() {
    const NAME: &str = "sheet_3d_first::check_8_every_part_builds_with_the_flat_failing";
    if let Some(pass) = std::env::var_os(PASS) {
        let wrong = build_every_part(pass == FLAT_ON);
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let started = [FLAT_ON, FLAT_OFF].map(|pass| {
        let shapes = dir.path().join(pass);
        let mut test = std::process::Command::new(&exe);
        test.args(["--exact", NAME, "--nocapture"]).env(PASS, pass).env(SHAPES, &shapes);
        let test = test.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        (pass, shapes, test)
    });
    let mut wrong = Vec::new();
    let [with, without] = started.map(|(pass, shapes, test)| {
        let out = test.wait_with_output().unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(said.contains("1 passed") || said.contains("1 failed"), "the test ran in its own process: {said}");
        if !out.status.success() {
            wrong.push(format!("with the flat {pass}: {said}"));
        }
        std::fs::read_to_string(shapes).unwrap()
    });
    let all = parts_that_need_no_flat().len();
    assert_eq!((with.lines().count(), without.lines().count()), (all, all), "each process built every part");
    // Where a part didn't build, the process has said so.
    for (with, without) in with.lines().zip(without.lines()).filter(|(a, b)| a != b && !a.ends_with(NOT_BUILT) && !b.ends_with(NOT_BUILT)) {
        wrong.push(format!("it comes out different with the flat off: {with}\nnot {without}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What stands for the shape of a part that didn't build.
const NOT_BUILT: &str = "not built";

/// Builds every part of check 8, with the flat on or failing at every call, and says what is wrong. Writes each
/// part's volume, area and corners, every digit of them, to the file [`SHAPES`] names, a line for each part.
fn build_every_part(flat_on: bool) -> Vec<String> {
    use std::fmt::Write as _;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let said = |e: Box<dyn std::any::Any + Send>| {
        e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_string())).unwrap_or_default()
    };
    if !flat_on {
        solidcraft_feature_sheet_metal::the_flat_fails_from_now_on();
    }
    let all_parts = parts_that_need_no_flat();
    let count = all_parts.len();
    let total_tasks = count + usize::from(!flat_on);
    // Two subprocesses (FLAT_ON and FLAT_OFF) run concurrently, so each takes half the cores.
    let workers = (std::thread::available_parallelism().map_or(2, usize::from) / 2).clamp(1, 4).min(total_tasks);
    let folds_before = solidcraft_feature_sheet_metal::folds_so_far();
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<(Vec<String>, String)>>> = (0..count).map(|_| Mutex::new(None)).collect();
    let masters_err: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, Ordering::Relaxed);
                            if idx >= total_tasks {
                                break;
                            }
                            if idx == count {
                                if let Err(e) = std::panic::catch_unwind(|| masters_are_where_they_belong(&mut plate_wall_and_lip())) {
                                    *masters_err.lock().unwrap() = Some(format!("the masters of a plate, a wall and a lip: {}", said(e)));
                                }
                                continue;
                            }
                            let part = &all_parts[idx];
                            let name = &part.name;
                            let mut local_wrong = Vec::new();
                            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                let s = (part.build)();
                                near((part.measure)(&s), part.want, part.by, "its measure by hand");
                                let shape = format!("{:?} {:?}", size(&s), corners(&s));
                                (s, shape)
                            }));
                            let shape = match made {
                                Err(e) => {
                                    local_wrong.push(format!("{name}: {}", said(e)));
                                    NOT_BUILT.to_string()
                                }
                                Ok((_, shape)) if flat_on => shape,
                                Ok((mut s, shape)) => {
                                    match s.execute("sheet.flat_pattern", &json!({})).map_err(|e| e.to_string()) {
                                        Err(e) if e.contains("switched the flat off") || (!part.lies_flat && e.contains(NO_FLAT_PATTERN)) => {}
                                        Err(e) => local_wrong.push(format!("{name}: asked for its flat, it says {e}")),
                                        Ok(_) => local_wrong.push(format!("{name}: it still has a flat, so the switch doesn't reach it")),
                                    }
                                    shape
                                }
                            };
                            *slots[idx].lock().unwrap() = Some((local_wrong, shape));
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let mut wrong = Vec::new();
    let mut shapes = String::new();
    for (part, slot) in all_parts.iter().zip(slots) {
        let (local_wrong, shape) = slot.into_inner().unwrap().unwrap();
        wrong.extend(local_wrong);
        writeln!(shapes, "{}: {shape}", part.name).unwrap();
    }
    if flat_on {
        let total_folds = solidcraft_feature_sheet_metal::folds_so_far() - folds_before;
        if total_folds > 0 {
            wrong.push(format!("sheet solids were folded from the flat ({total_folds} times across {count} parts)"));
        }
    }
    std::fs::write(std::env::var_os(SHAPES).unwrap(), shapes).unwrap();
    if let Some(err) = masters_err.into_inner().unwrap() {
        wrong.push(err);
    }
    wrong
}
