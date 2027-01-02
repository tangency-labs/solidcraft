use crate::services::tess::EvaluateMesh as _;
use cad_geom::det::DetMath;
use std::collections::HashMap;

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_geom::Mesh;

use solidcore_record::brep::Curve;
use solidcore_tess::PlanStats;
use solidcore_tess::TessPlan;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::DisplayPlan as _;

use crate::history::BodyHistory;
use crate::{Body, BoolOp};

/// The mesher's plan of `b` at chord tolerance `tol` and, when given, a facet angle: its public
/// entry with the tolerance as given (a size of 0 leaves the chord as it is).
fn plan(b: &solidcore_record::brep::Brep, tol: f64, angle: Option<f64>) -> crate::Result<(TessPlan, PlanStats)> {
    solidcore_tess::plan(b, &crate::MeshTolerance { chord: tol, angle }, 0.0).map_err(crate::tess_error)
}

/// Every triangle edge, with vertices merged by exact position, is shared by exactly two
/// triangles: the mesh is closed and its faces meet exactly (no cracks, no T-junctions).
fn assert_watertight(m: &Mesh, name: &str) {
    // By value: −0.0 and 0.0 are one position (adding 0.0 makes −0.0 into 0.0).
    let key = |i: u32| m.positions.get(i as usize).map(|p| [(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()]);
    let mut uses: HashMap<([u64; 3], [u64; 3]), i32> = HashMap::new();
    for t in &m.triangles {
        for e in 0..3 {
            let (Some(a), Some(b)) = (key(t[e]), key(t[(e + 1) % 3])) else { panic!("{name}: bad index") };
            if a == b {
                continue;
            }
            // Directed: a closed, consistently oriented mesh uses each edge once each way.
            *uses.entry((a, b)).or_default() += 1;
            *uses.entry((b, a)).or_default() -= 1;
        }
    }
    let open: Vec<_> = uses.iter().filter(|(_, n)| **n != 0).collect();
    assert!(open.is_empty(), "{name}: {} unmatched directed edges, e.g. {:?}", open.len(), open.first());
}

/// The body's schema 4 record, which the planner takes.
fn record(b: &Body) -> solidcore_record::brep::Brep {
    ok(crate::brep_record(b))
}

fn plan_body(b: &Body, tol: f64) -> (Mesh, PlanStats) {
    match plan(&record(b), tol, Some(crate::DISPLAY_ANGLE)) {
        Ok((p, stats)) => (p.evaluate_mesh(), stats),
        Err(e) => panic!("plan: {e}"),
    }
}

fn check(name: &str, b: &Body, tol: f64, volume: f64) -> PlanStats {
    let (m, stats) = plan_body(b, tol);
    assert_watertight(&m, name);
    let got = m.measure().volume;
    // Chord error tol over the surface: the volume is short by at most about area · tol.
    let area = m.measure().area;
    assert!((got - volume).abs() <= area * tol * 1.5 + 1e-9, "{name}: volume {got} vs {volume} (area {area}, tol {tol})");
    // Outward normals: the divergence theorem gives a positive volume only if they are.
    assert!(got > 0.0, "{name}: inside out");
    let faces = b.face_count();
    assert_eq!(stats.planar + stats.structured + stats.delaunay, faces, "{name}: every face planned");
    stats
}

fn ok<T>(r: crate::Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("{e}"),
    }
}

fn cut(a: &Body, b: &Body) -> Body {
    match crate::boolean(a, b, BoolOp::Cut) {
        Ok(Some(r)) => r,
        other => panic!("cut: {other:?}"),
    }
}

const PI: f64 = std::f64::consts::PI;

/// The rounded loft of #42985, joined to a box, rounded and split on its upper rim.
/// The lower piece must occupy [0,40] x [-30,30] x [0,20], also after a cyclic
/// rotation of the axes. The neighbouring split at 19.98 already exported correctly.
#[test]
fn a_rounded_loft_split_at_its_end_exports_at_every_quality() {
    use solidcore_record::Seg2;

    for (turned, height) in [(false, 20.0), (true, 20.0), (false, 19.98)] {
        let case = format!("turned={turned}, split={height}");
        let world = |x, y, z| if turned { Vec3::new(z, x, y) } else { Vec3::new(x, y, z) };
        let section_plane = |z| Plane { origin: world(0.0, 0.0, z), x: world(1.0, 0.0, 0.0), y: world(0.0, 1.0, 0.0) };
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let arc = |x, y, start| Seg2::Arc { center: Vec2::new(x, y), radius: 8.0, start, sweep: PI * 0.5 };
        let lower = Loop2 {
            segs: vec![
                line((8.0, -15.0), (32.0, -15.0)),
                arc(32.0, -7.0, -PI * 0.5),
                line((40.0, -7.0), (40.0, 7.0)),
                arc(32.0, 7.0, 0.0),
                line((32.0, 15.0), (8.0, 15.0)),
                arc(8.0, 7.0, PI * 0.5),
                line((0.0, 7.0), (0.0, -7.0)),
                arc(8.0, -7.0, PI),
            ],
        };
        let upper = Loop2 {
            segs: vec![
                line((8.0, -30.0), (40.0, -30.0)),
                line((40.0, -30.0), (40.0, 30.0)),
                line((40.0, 30.0), (8.0, 30.0)),
                arc(8.0, 22.0, PI * 0.5),
                line((0.0, 22.0), (0.0, -22.0)),
                arc(8.0, -22.0, PI),
            ],
        };
        let sections =
            [(section_plane(0.0), Region2 { outer: lower, holes: vec![] }), (section_plane(20.0), Region2 { outer: upper, holes: vec![] })];
        // Four separate arcs and four lines below, two arcs and four lines above:
        // no adjacent segments belong to one drawn curve, as in the command script.
        let loft = crate::loft_regions_joined(&sections, &[false; 14]).unwrap_or_else(|e| panic!("{case}: loft: {e}"));
        let head = crate::box_solid(world(0.0, -30.0, 20.0), world(40.0, 30.0, 40.0)).unwrap_or_else(|e| panic!("{case}: box: {e}"));
        let joined = crate::boolean(&loft, &head, BoolOp::Union)
            .unwrap_or_else(|e| panic!("{case}: join: {e}"))
            .unwrap_or_else(|| panic!("{case}: empty join"));
        let rounded =
            crate::fillet(&joined, &[world(0.0, -30.0, 30.0), world(0.0, 30.0, 30.0)], 8.0).unwrap_or_else(|e| panic!("{case}: round: {e}"));
        // The plane form of solid.split_body calls half_space for each side. Keep
        // the negative side here, as keep_name_at=[20,0,10] does in the report.
        let (part, _) = crate::half_space(&rounded, &section_plane(height), false).unwrap_or_else(|e| panic!("{case}: split: {e}"));
        let part = part.unwrap_or_else(|| panic!("{case}: empty lower piece"));
        let measured = crate::measure(&part).unwrap_or_else(|e| panic!("{case}: measure: {e}"));
        let min = world(0.0, -30.0, 0.0);
        let max = world(40.0, 30.0, height);
        if height == 20.0 {
            assert!(measured.bbox.min.dist(min) < 1e-5 && measured.bbox.max.dist(max) < 1e-5, "{case}: {:?}", measured.bbox);
        }
        let along = |p: Vec3| if turned { p.x } else { p.z };
        assert!(along(measured.bbox.min).abs() < 1e-5 && (along(measured.bbox.max) - height).abs() < 1e-5, "{case}: {:?}", measured.bbox);
        // MeshQuality's Standard, Fine and Finest use these shares of the box diagonal,
        // floored at 1 micrometre. At the rim the exact diagonal is sqrt(40²+60²+20²).
        let size = (max - min).len();
        for share in [2e-4, 5e-5, 1e-5] {
            let chord = (size * share).max(0.001);
            let (mesh, stats) = part.export_mesh(&crate::MeshSpec::chord(chord)).unwrap_or_else(|e| panic!("{case}, share={share}: export: {e}"));
            assert!(stats.unmeshed.is_empty(), "{case}, share={share}: {:?}", stats.unmeshed);
            assert!(!mesh.triangles.is_empty(), "{case}, share={share}");
            assert_watertight(&mesh, &format!("{case}, share={share}"));
        }
    }
}

/// A flat face is exact for any triangulation of its boundary, so a box is two triangles a
/// face whatever its size (it was a grid capped at a fifth of the body's diagonal: 124
/// triangles for 20 x 10 x 5).
#[test]
fn a_box_is_two_triangles_a_face() {
    for (name, size) in [("20 x 10 x 5", Vec3::new(20.0, 10.0, 5.0)), ("40 x 30 x 20", Vec3::new(40.0, 30.0, 20.0))] {
        let b = ok(crate::box_solid(Vec3::ZERO, size));
        let (m, s) = plan_body(&b, 0.05);
        assert_eq!(s.planar, 6);
        assert_watertight(&m, name);
        assert_eq!(m.triangles.len(), 12, "{name}: {:?}", (0..6).map(|i| m.tri_face.iter().filter(|t| **t == i).count()).collect::<Vec<_>>());
        assert!(max_chord(&b, &m) <= 1e-9, "{name}: flat faces are exact");
    }
}

/// Flat faces beside curved ones stay joined: the straight edge between a plane and a fillet
/// takes the fillet's spacing, and the plane's boundary uses those nodes.
#[test]
fn flat_faces_beside_curved_ones_stay_watertight_and_within_the_chord() {
    let tol = 0.01;
    let bx = ok(crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 5.0)));
    let rounded =
        ok(crate::fillet(&bx, &[Vec3::new(10.0, 0.0, 5.0), Vec3::new(20.0, 5.0, 5.0), Vec3::new(10.0, 10.0, 5.0), Vec3::new(0.0, 5.0, 5.0)], 1.5));
    let pin = ok(crate::cylinder(Vec3::new(10.0, 5.0, -1.0), Vec3::Z, 2.0, 7.0));
    let holed = cut(&bx, &pin);
    for (name, body) in [("filleted box", &rounded), ("box with a hole", &holed)] {
        let m = closed_display_mesh(name, body, tol);
        let chord = max_chord(body, &m);
        assert!(chord <= tol * 1.05, "{name}: chord {chord}");
        // The flat faces carry no interior nodes: far fewer triangles than a grid at the
        // curved neighbours' spacing would give.
        let (flat, curved) = (0..body.face_count()).fold((0, 0), |(f, c), i| {
            let n = m.tri_face.iter().filter(|t| **t as usize == i).count();
            match crate::face_surface(body, i) {
                Some(crate::FaceSurface::Plane { .. }) => (f + n, c),
                _ => (f, c + n),
            }
        });
        assert!(flat < curved, "{name}: {flat} flat vs {curved} curved triangles");
    }
}

#[test]
fn primitives_are_watertight_with_the_right_volume() {
    for tol in [0.05, 0.005] {
        let s = check("box", &ok(crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 6.0, 4.0))), tol, 240.0);
        assert_eq!(s, PlanStats { planar: 6, ..PlanStats::default() });
        let s = check("cylinder", &ok(crate::cylinder(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.0, 1.0), 2.5, 7.0)), tol, PI * 2.5 * 2.5 * 7.0);
        assert_eq!(s.delaunay, 0, "cylinder walls are structured");
        let s = check("torus", &ok(crate::torus(Vec3::ZERO, 6.0, 1.5)), tol, 2.0 * PI * PI * 6.0 * 1.5 * 1.5);
        assert_eq!(s.delaunay, 0, "torus patches are structured");
    }
}

#[test]
fn holes_and_trimmed_faces_are_watertight() {
    let tol = 0.01;
    let bx = ok(crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 4.0)));
    let pin = ok(crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::Z, 2.0, 6.0));
    check("box with a hole", &cut(&bx, &pin), tol, 400.0 - PI * 4.0 * 4.0);
    // A cylinder with a cross hole: trimmed cylinder halves (an iso-line grid cut by the hole)
    // and intersection-curve walls; no face needs Delaunay.
    let cyl = ok(crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::Z, 2.0, 6.0));
    let cross = ok(crate::cylinder(Vec3::new(5.0, -1.0, 2.0), Vec3::Y, 1.0, 12.0));
    let body = cut(&cyl, &cross);
    let (m, stats) = plan_body(&body, tol);
    assert_watertight(&m, "cross hole");
    assert_eq!(stats.delaunay, 0, "{stats:?}");
    // Against the body's mesh at a fifth of the tolerance (no closed form for the two-cylinder
    // intersection).
    let Ok(reference) = body.mesh(&crate::MeshTolerance::chord(tol * 0.2)) else { panic!("finer mesh") };
    let (a, b) = (m.measure().volume, reference.measure().volume);
    assert!((a - b).abs() < 0.01 * b, "cross hole volume {a} vs {b}");
}

/// Through holes in pairs whose circles touch at one point (rig booleans/307): the plate's faces
/// have one loop round each pair, through their common vertex twice. Both passes are one point of
/// the face's (u, v), not two nodes the pcurves put 1e-14 apart, whose constraints crossed
/// ("boundary crosses itself").
#[test]
fn holes_touching_at_a_point_are_watertight() {
    let mut body = ok(crate::box_solid(Vec3::new(-50.0, -50.0, 0.0), Vec3::new(50.0, 50.0, 5.0)));
    for (x, y) in [(25.0, 0.0), (-25.0, 0.0), (0.0, 25.0), (0.0, -25.0), (15.0, 0.0), (-15.0, 0.0), (0.0, 15.0), (0.0, -15.0)] {
        body = cut(&body, &ok(crate::cylinder(Vec3::new(x, y, -1.0), Vec3::Z, 5.0, 7.0)));
    }
    check("holes touching at a point", &body, 0.01, 10000.0 * 5.0 - 8.0 * PI * 25.0 * 5.0);
}

#[test]
fn faces_and_edges_keep_the_body_order() {
    let body = ok(crate::cylinder(Vec3::ZERO, Vec3::Z, 2.0, 5.0));
    let (m, _) = plan_body(&body, 0.01);
    // Body::mesh, which plans the body's own record: the same faces and edges, in its order.
    let Ok(reference) = body.mesh(&crate::MeshTolerance::chord(0.01)) else { panic!("body mesh") };
    assert_eq!(m.edges.len(), reference.edges.len());
    assert_eq!(m.edge_faces, reference.edge_faces);
    // Same faces in the same order: each face's area agrees with the body mesh's.
    let face_area = |m: &Mesh, f: u32| -> f64 {
        m.triangles
            .iter()
            .zip(&m.tri_face)
            .filter(|(_, tf)| **tf == f)
            .map(|(t, _)| {
                let p = |i: u32| m.positions.get(i as usize).copied().unwrap_or_default();
                (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).len() * 0.5
            })
            .sum()
    };
    for f in 0..body.face_count() as u32 {
        let (a, b) = (face_area(&m, f), face_area(&reference, f));
        assert!((a - b).abs() < 0.01 * b.max(1e-9), "face {f}: {a} vs {b}");
    }
    // Each edge polyline ends on the same points as the body mesh's.
    for (a, b) in m.edges.iter().zip(&reference.edges) {
        assert!(a.first().zip(b.first()).is_some_and(|(p, q)| p.dist(*q) < 1e-9));
        assert!(a.last().zip(b.last()).is_some_and(|(p, q)| p.dist(*q) < 1e-9));
    }
}

/// Side-by-side wireframes, the body's mesh at the chord alone (left) and the plan at the
/// display angle (right):
/// `SOLIDCRAFT_TESS_SVG=<dir> cargo test -p solidcraft-kernel render_wireframes -- --ignored`.
#[test]
#[ignore]
fn render_wireframes() {
    let Ok(dir) = std::env::var("SOLIDCRAFT_TESS_SVG") else { return };
    let tol = 0.02;
    let bx = ok(crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 4.0)));
    let pin = ok(crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::Z, 2.0, 6.0));
    let cross = ok(crate::cylinder(Vec3::new(5.0, -1.0, 2.0), Vec3::Y, 1.0, 12.0));
    let filleted =
        ok(crate::fillet(&bx, &[Vec3::new(5.0, 0.0, 4.0), Vec3::new(10.0, 5.0, 4.0), Vec3::new(5.0, 10.0, 4.0), Vec3::new(0.0, 5.0, 4.0)], 1.5));
    let shapes = [
        ("box_hole", cut(&bx, &pin)),
        ("cylinder", pin.clone()),
        ("cross_hole", cut(&pin, &cross)),
        ("torus", ok(crate::torus(Vec3::ZERO, 6.0, 1.5))),
        ("fillet", filleted),
    ];
    for (name, body) in shapes {
        let t0 = std::time::Instant::now();
        let Ok(old) = body.mesh(&crate::MeshTolerance::chord(tol)) else { panic!("body mesh") };
        let t_old = t0.elapsed().as_secs_f64() * 1e3;
        let t0 = std::time::Instant::now();
        let new = match plan(&record(&body), tol, Some(crate::DISPLAY_ANGLE)) {
            Ok((p, st)) => Some((p.evaluate_mesh(), st)),
            Err(e) => {
                println!("{name}: no plan ({e})");
                None
            }
        };
        let t_new = t0.elapsed().as_secs_f64() * 1e3;
        let mut svg = String::from("<svg xmlns='http://www.w3.org/2000/svg' width='1600' height='860' style='background:#fff'>");
        let label = |x: f64, text: String| format!("<text x='{x}' y='40' font-family='sans-serif' font-size='26'>{text}</text>");
        svg += &label(20.0, format!("chord alone: {} tris, {t_old:.1} ms", old.triangles.len()));
        svg += &draw(&old, 0.0);
        if let Some((m, st)) = &new {
            svg += &label(
                820.0,
                format!("plan: {} tris, {t_new:.1} ms  [{} planar, {} grid, {} cdt]", m.triangles.len(), st.planar, st.structured, st.delaunay),
            );
            svg += &draw(m, 800.0);
        }
        svg += "</svg>";
        let _ = std::fs::write(format!("{dir}/{name}.svg"), svg);
    }
}

/// Isometric, painter-sorted, flat-shaded triangles with their edges, in an 800×800 panel.
fn draw(m: &Mesh, x0: f64) -> String {
    let (c30, s30) = (30f64.to_radians().det_cos(), 30f64.to_radians().det_sin());
    let proj = |p: Vec3| -> (f64, f64, f64) {
        // Turn 45° about Z, tilt 30° about X; depth along the view.
        let (x, y) = ((p.x - p.y) * std::f64::consts::FRAC_1_SQRT_2, (p.x + p.y) * std::f64::consts::FRAC_1_SQRT_2);
        (x, p.z * c30 - y * s30, y * c30 + p.z * s30)
    };
    let pts: Vec<(f64, f64, f64)> = m.positions.iter().map(|p| proj(*p)).collect();
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in &pts {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    let k = 700.0 / (hi.0 - lo.0).max(hi.1 - lo.1).max(1e-9);
    let sx = |p: (f64, f64, f64)| (x0 + 50.0 + (p.0 - lo.0) * k, 800.0 - (p.1 - lo.1) * k);
    let mut tris: Vec<(f64, [u32; 3], u32)> =
        m.triangles.iter().zip(&m.tri_face).map(|(t, f)| (t.iter().map(|&i| pts[i as usize].2).sum::<f64>(), *t, *f)).collect();
    tris.sort_by(|a, b| b.0.total_cmp(&a.0));
    let light = Vec3::new(0.3, -0.5, 0.8).normalized().unwrap_or(Vec3::new(0.0, 0.0, 1.0));
    let mut out = String::new();
    let tint = [(1.0, 1.0, 1.15), (1.15, 1.0, 1.0), (1.0, 1.15, 1.0), (1.1, 1.1, 0.9), (0.9, 1.1, 1.1), (1.1, 0.9, 1.1)];
    for (_, t, f) in tris {
        let (tr, tg, tb) = tint[f as usize % tint.len()];
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        let n = (b - a).cross(c - a).normalized().unwrap_or(Vec3::new(0.0, 0.0, 1.0));
        let shade = (90.0 + 150.0 * n.dot(light).max(0.0)) as u8;
        let q: Vec<(f64, f64)> = t.iter().map(|&i| sx(pts[i as usize])).collect();
        // Back faces away (screen y points down, so outward triangles wind clockwise here).
        if (q[1].0 - q[0].0) * (q[2].1 - q[0].1) - (q[2].0 - q[0].0) * (q[1].1 - q[0].1) > 0.0 {
            continue;
        }
        let pp: Vec<String> = q.iter().map(|(x, y)| format!("{x:.1},{y:.1}")).collect();
        out += &format!(
            "<polygon points='{}' fill='rgb({},{},{})' stroke='#1d3557' stroke-width='0.5'/>",
            pp.join(" "),
            (f64::from(shade) * tr).min(255.0) as u8,
            (f64::from(shade) * tg).min(255.0) as u8,
            (f64::from(shade) * tb).min(255.0) as u8,
        );
    }
    out
}

/// Blind drilled holes (a box cut by a revolved drill with a 118° point, as the hole feature
/// builds it): the point's apex is a pole of the cone faces, two copies of one boundary node.
/// The plan is closed and has no triangle on both copies (no zero-area triangles), also where
/// such a triangle carried a boundary side of the cone.
#[test]
fn a_drill_point_apex_leaves_no_zero_area_triangles() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    // (box size, hole position, radius, depth)
    let cases =
        [(Vec3::new(40.0, 30.0, 15.0), Vec3::new(20.0, 15.0, 15.0), 3.4, 8.0), (Vec3::new(60.0, 40.0, 15.0), Vec3::new(50.0, 20.0, 15.0), 3.0, 10.0)];
    for (size, at, r, depth) in cases {
        let bx = ok(crate::box_solid(Vec3::ZERO, size));
        let tip = r / (118f64 / 2.0).to_radians().det_tan();
        let Some(rp) = Plane::new(at, Vec3::X, Vec3::Z) else { panic!("plane") };
        let pts = [Vec2::new(0.0, 0.6), Vec2::new(r, 0.6), Vec2::new(r, -depth), Vec2::new(0.0, -depth - tip)];
        let region = Region2 { outer: Loop2::polygon(&pts), holes: vec![] };
        let Some(drill) = ok(crate::revolve(&rp, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU)).pop() else { panic!("drill") };
        let body = cut(&bx, &drill);
        let name = format!("hole r {r} depth {depth}");
        let (m, _) = plan_body(&body, 0.02);
        assert_watertight(&m, &name);
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            assert!((b - a).cross(c - a).len() > 1e-12, "{name}: zero-area triangle {a:?} {b:?} {c:?}");
        }
    }
}

#[test]
fn a_placed_body_meshes_like_the_original() {
    let b = ok(crate::box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)));
    let placed = ok(crate::transform(&b, Vec3::new(15.0, -2.0, 8.0), Vec3::ZERO, Vec3::X, 0.7));
    let (m, _) = plan_body(&b, 0.005);
    let (p, _) = plan_body(&placed, 0.005);
    assert_eq!(m.tri_face, p.tri_face);
}

/// Distance of `p` from the analytic surface `fs`.
fn off_surface(fs: &crate::FaceSurface, p: Vec3) -> f64 {
    use crate::FaceSurface as F;
    match *fs {
        F::Plane { normal, point } => (p - point).dot(normal.vec()).abs(),
        F::Cylinder { origin, axis, radius } => {
            let v = p - origin;
            ((v - axis.vec() * v.dot(axis.vec())).len() - radius).abs()
        }
        F::Cone { apex, axis, half_angle } => {
            let v = p - apex;
            let h = v.dot(axis.vec());
            ((v - axis.vec() * h).len() * half_angle.det_cos() - h * half_angle.det_sin()).abs()
        }
        F::Sphere { center, radius } => ((p - center).len() - radius).abs(),
        F::Torus { center, axis, major, minor } => {
            let v = p - center;
            let h = v.dot(axis.vec());
            (((v - axis.vec() * h).len() - major.abs()).det_hypot(h) - minor).abs()
        }
    }
}

/// The farthest a triangle's centroid lies from its face's analytic surface, over the faces
/// that have one.
fn max_chord(b: &Body, m: &Mesh) -> f64 {
    let surfs: Vec<Option<crate::FaceSurface>> = (0..b.face_count()).map(|f| crate::face_surface(b, f)).collect();
    m.triangles
        .iter()
        .zip(&m.tri_face)
        .filter_map(|(t, f)| {
            let fs = surfs.get(*f as usize).copied().flatten()?;
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            Some(off_surface(&fs, (a + b + c) * (1.0 / 3.0)))
        })
        .fold(0.0, f64::max)
}

/// The display plan of `b` at `tol` (and the display angle), evaluated: closed, with no
/// zero-area or needle triangle.
fn closed_display_mesh(name: &str, b: &Body, tol: f64) -> Mesh {
    let plan = ok(b.mesh_plan(&crate::MeshTolerance { chord: tol, angle: Some(crate::DISPLAY_ANGLE) }));
    let m = ok(b.mesh_of(&plan));
    assert_watertight(&m, &format!("{name} at {tol}"));
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        let longest = (b - a).len().max((c - b).len()).max((a - c).len());
        assert!((b - a).cross(c - a).len() > 1e-6 * longest * longest, "{name} at {tol}: degenerate triangle {a:?} {b:?} {c:?}");
    }
    m
}

/// A sphere from SMLib cut through its centre: the half sphere is bounded by its rim and its
/// seam from the pole up to the rim, used both ways. The seam's two uses share their nodes, so
/// the mesh has no crack along it and nothing degenerate at the pole.
#[test]
fn a_half_sphere_from_smlib_is_closed_along_its_seam() {
    use solidcraft_smlib::{BooleanOp, Brep as S};
    let Ok(ball) = S::make_sphere([0.0; 3], 12.0) else { panic!("sphere") };
    let Ok(lid) = S::make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]) else { panic!("box") };
    let Ok(Some(half)) = ball.boolean(&lid, BooleanOp::Subtract) else { panic!("cut") };
    let body = ok(crate::native::body_from_smlib(&half));
    for tol in [0.1, 0.01] {
        let m = closed_display_mesh("half sphere", &body, tol);
        let chord = max_chord(&body, &m);
        assert!(chord <= tol * 1.05, "half sphere at {tol}: chord {chord}");
    }
}

/// Every triangle of a display plan lies within the chord tolerance of its face, whatever
/// layout the face got: on a doubly curved grid the sags along both directions add up at a
/// cell's middle, and a trimmed sphere face round a pocket is not a grid at all.
#[test]
fn display_plans_stay_within_the_chord_tolerance() {
    let ball = ok(crate::sphere(Vec3::ZERO, 12.0));
    let pocket = cut(&ok(crate::sphere(Vec3::ZERO, 10.0)), &ok(crate::box_solid(Vec3::new(-2.0, -2.0, 5.0), Vec3::new(2.0, 2.0, 11.0))));
    let ring = ok(crate::torus(Vec3::ZERO, 22.0, 4.0));
    for (name, body) in [("sphere", &ball), ("pocket in a sphere", &pocket), ("torus", &ring)] {
        for tol in [0.1, 0.01] {
            let m = closed_display_mesh(name, body, tol);
            let chord = max_chord(body, &m);
            assert!(chord <= tol * 1.05, "{name} at {tol}: chord {chord}");
        }
    }
}

/// SMLib's torus is one face bounded by its two seams: a grid over the whole parameter box.
#[test]
fn an_smlib_torus_stays_within_the_chord_tolerance() {
    let Ok(ring) = solidcraft_smlib::Brep::make_torus([0.0; 3], 22.0, 4.0) else { panic!("torus") };
    let body = ok(crate::native::body_from_smlib(&ring));
    for tol in [0.1, 0.01] {
        let m = closed_display_mesh("SMLib torus", &body, tol);
        let chord = max_chord(&body, &m);
        assert!(chord <= tol * 1.05, "SMLib torus at {tol}: chord {chord}");
    }
}

// Modelled threads from SMLib: a screw-swept groove cut from a bore or a shaft. The groove's
// walls are splines winding once per pitch for the thread's whole length, and they split the
// bore or shaft into one face per turn.

/// A groove of trapezoid `section` (radius, axial offset) in the plane through the z axis along
/// y, carried `turns` turns of `pitch` about z from `base`, as an SMLib solid.
fn smlib_groove(section: [(f64, f64); 4], base: f64, pitch: f64, turns: f64) -> solidcraft_smlib::Brep {
    use solidcore_record::{Loop2, Vec2};
    smlib_screw(Loop2::polygon(&section.map(|(r, z)| Vec2::new(r, z))), base, pitch, turns)
}

/// The `section` (radius, axial offset) in the plane through the z axis along y, carried
/// `turns` turns of `pitch` about z from `base`, as an SMLib solid.
fn smlib_screw(section: solidcore_record::Loop2, base: f64, pitch: f64, turns: f64) -> solidcraft_smlib::Brep {
    use solidcore_record::{Plane, Region2};
    let origin = Vec3::new(0.0, 0.0, base);
    let plane = Plane { origin, x: Vec3::Y, y: Vec3::Z };
    let region = Region2 { outer: section, holes: Vec::new() };
    let Some(numbered) = crate::numbered::number_regions(std::slice::from_ref(&region)).pop() else { panic!("profile") };
    let profile = numbered.outer.oriented(false);
    let groove = ok(crate::smlib_sweeps::screw(&plane, &crate::smlib_sweeps::pieces([&profile]), origin, Vec3::Z, pitch, turns));
    ok(crate::native::smlib_body(&groove))
}

fn smlib_cut(a: &solidcraft_smlib::Brep, b: &solidcraft_smlib::Brep) -> solidcraft_smlib::Brep {
    match a.boolean(b, solidcraft_smlib::BooleanOp::Subtract) {
        Ok(Some(r)) => r,
        other => panic!("cut: {other:?}"),
    }
}

/// The ISO basic profile's groove for pitch `p` and major diameter `d`: internal, from 0.1 p
/// inside the hole wall of radius `wall` out to the major radius; external, from the root out
/// past the shaft's surface (radius `wall`).
fn iso_groove(p: f64, d: f64, wall: f64, internal: bool) -> [(f64, f64); 4] {
    let h = p * 3f64.sqrt() / 2.0;
    let slope = (PI / 6.0).det_tan();
    let (r0, w0, r1, w1) = if internal {
        let r_in = wall.min(d / 2.0 - 5.0 * h / 8.0) - 0.1 * p;
        (r_in, (p / 8.0 + 2.0 * (d / 2.0 - r_in) * slope) / 2.0, d / 2.0, p / 16.0)
    } else {
        let (r_root, r_out) = (d / 2.0 - 5.0 * h / 8.0, wall.max(d / 2.0) + 0.05 * p);
        (r_root, p / 8.0, r_out, (p / 4.0 + 2.0 * (r_out - r_root) * slope) / 2.0)
    };
    [(r0, -w0), (r1, -w1), (r1, w1), (r0, w0)]
}

/// Each face's triangles, in 3D, cover as much area as its surface over the triangles' own
/// parameters, within 5% (a coarse tolerance on a small curved face, a few percent) and the
/// sails along its boundary: nothing zigzags across the face, which multiplies its area. The
/// surface's area by the midpoint rule on sixteen pieces of each parameter triangle. A face's
/// boundary sides are its edges' chords, each up to the chord tolerance `tol` off its edge, and
/// between a chord of length L and its edge lies a sail of surface of at most 2/3 L tol (a
/// parabolic segment) that flat triangles bridge rather than follow: a face no wider than its
/// chords sag (the thread's crest band where it runs out through the block's end, 0.06 mm sag
/// at 0.1) takes up to that much more or less area however it is triangulated inside.
fn assert_faces_lie_flat(name: &str, plan: &TessPlan, tol: f64) {
    for fp in &plan.faces {
        let Some(s) = fp.surface.and_then(|i| plan.surfaces.get(i as usize)) else { continue };
        let at = |i: u32| {
            fp.fixed.get(i as usize).copied().unwrap_or_else(|| {
                let q = fp.uv[i as usize];
                s.eval(q[0], q[1]).0
            })
        };
        let (mut flat, mut surface) = (0.0, 0.0);
        for t in &fp.triangles {
            let [a, b, c] = t.map(|i| fp.uv[i as usize]);
            let area = 0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs();
            flat += 0.5 * (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0])).len();
            const N: usize = 4;
            for i in 0..N {
                for j in 0..N - i {
                    // The upright piece, and the inverted one beside it where there is one.
                    let pieces: &[(f64, f64)] =
                        if i + j + 1 < N { &[(1.0 / 3.0, 1.0 / 3.0), (2.0 / 3.0, 2.0 / 3.0)] } else { &[(1.0 / 3.0, 1.0 / 3.0)] };
                    for &(di, dj) in pieces {
                        let (x, y) = ((i as f64 + di) / N as f64, (j as f64 + dj) / N as f64);
                        let q = [a[0] + (b[0] - a[0]) * x + (c[0] - a[0]) * y, a[1] + (b[1] - a[1]) * x + (c[1] - a[1]) * y];
                        if let Some((_, su, sv)) = s.derivs(q[0], q[1]) {
                            surface += su.cross(sv).len() * area / (N * N) as f64;
                        }
                    }
                }
            }
        }
        // The boundary: the sides of exactly one triangle.
        let mut sides: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &fp.triangles {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *sides.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        let boundary: f64 = sides.iter().filter(|(_, n)| **n == 1).map(|((a, b), _)| at(*a).dist(at(*b))).sum();
        let sails = 2.0 / 3.0 * boundary * tol;
        assert!(
            (flat - surface).abs() <= 0.05 * surface + sails,
            "{name}: face {} has {flat} mm² of triangles over {surface} mm² of surface (its boundary's sails {sails})",
            fp.face
        );
    }
}

/// #1995: an M8x1 thread through a 7 mm hole in a 20 mm block, both ends open. Truck meshed the
/// groove's winding walls with triangles reaching past both ends of the block; the body's mesh
/// now comes from the display plan, inside the block and with the analytic volume.
#[test]
fn a_modelled_thread_in_a_bore_meshes_inside_its_block() {
    use solidcraft_smlib::Brep as S;
    let (Ok(block), Ok(bore)) = (S::make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0]), S::make_cylinder([0.0, 0.0, -1.0], 3.5, 12.0)) else {
        panic!("stock")
    };
    let threaded = smlib_cut(&smlib_cut(&block, &bore), &smlib_groove(iso_groove(1.0, 8.0, 3.5, true), -1.0, 1.0, 12.0));
    let body = ok(crate::native::body_from_smlib(&threaded));
    let m = ok(body.mesh(&crate::MeshTolerance::chord(0.01)));
    let (lo, hi) = m
        .positions
        .iter()
        .fold((Vec3::new(f64::MAX, f64::MAX, f64::MAX), Vec3::new(f64::MIN, f64::MIN, f64::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    assert!(lo.z > -1e-6 && hi.z < 10.0 + 1e-6 && lo.x > -10.0 - 1e-6 && hi.x < 10.0 + 1e-6, "mesh outside the block: {lo:?} {hi:?}");
    // Block less the bore less ten turns of the groove where it is in the material (as the
    // kernel case works it out from the ISO profile).
    let volume = m.measure().volume;
    assert!((volume - 3567.1757).abs() < 0.002 * 3567.1757, "volume {volume}");
    for tol in [0.1, 0.01] {
        let m = closed_display_mesh("thread in a bore", &body, tol);
        let chord = max_chord(&body, &m);
        assert!(chord <= tol * 1.05, "thread in a bore at {tol}: chord {chord}");
        assert_faces_lie_flat(
            "thread in a bore",
            &TessPlan::from_data(&ok(body.mesh_plan(&crate::MeshTolerance { chord: tol, angle: Some(crate::DISPLAY_ANGLE) }))),
            tol,
        );
    }
}

/// An M10 thread over the lower half of a 30 mm shaft. The groove's root band leaves the shaft's
/// end face obliquely: a strip a quarter pitch wide winding ten turns, narrower everywhere than
/// a triangle's side, with no four corners to blend. The butterfly of a round face made it a
/// grid of ~200 000 points whose triangles zigzagged along the strip (six times the band's area,
/// and off the surface by more than the tolerance); it is its boundary nodes alone now.
#[test]
fn a_thread_root_band_running_out_through_an_end_face_lies_on_its_surface() {
    let Ok(shaft) = solidcraft_smlib::Brep::make_cylinder([0.0; 3], 5.0, 30.0) else { panic!("shaft") };
    let threaded = smlib_cut(&shaft, &smlib_groove(iso_groove(1.5, 10.0, 5.0, false), -1.5, 1.5, 11.0));
    let body = ok(crate::native::body_from_smlib(&threaded));
    let m = ok(body.mesh(&crate::MeshTolerance::chord(0.01)));
    let (lo, hi) = m
        .positions
        .iter()
        .fold((Vec3::new(f64::MAX, f64::MAX, f64::MAX), Vec3::new(f64::MIN, f64::MIN, f64::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    assert!(lo.z > -1e-6 && hi.z < 30.0 + 1e-6 && hi.x < 5.0 + 1e-6, "mesh outside the shaft: {lo:?} {hi:?}");
    for tol in [0.1, 0.01] {
        let m = closed_display_mesh("thread run out", &body, tol);
        let chord = max_chord(&body, &m);
        assert!(chord <= tol * 1.05, "thread run out at {tol}: chord {chord}");
        assert!(m.triangles.len() < 60_000, "thread run out at {tol}: {} triangles", m.triangles.len());
        assert_faces_lie_flat(
            "thread run out",
            &TessPlan::from_data(&ok(body.mesh_plan(&crate::MeshTolerance { chord: tol, angle: Some(crate::DISPLAY_ANGLE) }))),
            tol,
        );
    }
}

/// #33086: a ball screw's groove flank (`ball_screw_flank`, tests/step-regressions), as the
/// viewport draws it: one helicoidal band 0.45 mm wide (radius 7.55 to 8 mm) winding 120 turns
/// of 5 mm, at the display tolerance of its size (a 0.6 mm chord, 20 degrees). The band has more
/// boundary nodes than a face may have at 20 degrees, so its two helices were sampled again at a
/// coarser angle, their chords sagged up to the 0.6 mm chord, past the band's other side, and its
/// triangles turned over onto each other (stacked, shaded the wrong way, flickering): 1023 of
/// its 2052 triangles faced against the surface. Every triangle must face the way the surface
/// does on average at its corners (the sum of its corners' normals): near the band's run-out,
/// where its surface has a pole, the normal turns by more than a right angle within one triangle,
/// so one corner's normal alone does not tell a turned triangle. The band's inner helix leads the outer by 11.25 degrees, so the nodes of
/// its two sides fall at different angles, as on a real screw's lands.
#[test]
fn a_long_narrow_thread_band_s_display_triangles_all_face_the_surface_s_way() {
    let imp = ok(crate::step_import(include_str!("../../../tests/step-regressions/ball_screw_flank.step")));
    let body = &imp.bodies[0].body;
    let m = ok(body.mesh(&crate::display_tolerance(body.size())));
    // A flank that lost its triangles would have none turned: it must be drawn at all.
    assert!(!m.triangles.is_empty(), "the flank has no display triangles");
    let turned = m
        .triangles
        .iter()
        .filter(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            let n = t.iter().fold(Vec3::new(0.0, 0.0, 0.0), |s, &i| s + m.normals[i as usize]);
            (b - a).cross(c - a).dot(n) < 0.0
        })
        .count();
    assert_eq!(turned, 0, "{turned} of {} triangles face against the surface", m.triangles.len());
}

/// #793: a coil (a 1 mm wire at 20 mm, six turns of pitch 4) cut in two across its axis. Its
/// halves go to the display plan for their mesh; at the measuring tolerance a half's wall wants
/// more cells than a grid may have, and its cut grid gave up for an under-refined Delaunay (the
/// halves measured 1.5% short of the whole). The cut grid now thins its lines to fit.
#[test]
fn the_halves_of_a_split_smlib_coil_measure_as_the_whole() {
    use solidcore_record::{Loop2, Vec2};
    use solidcraft_smlib::{BooleanOp, Brep as S};
    let coil = smlib_screw(Loop2::circle(Vec2::new(20.0, 0.0), 1.0), 0.0, 4.0, 6.0);
    let Ok(top) = S::make_box([-30.0, -30.0, 12.5], [60.0, 60.0, 30.0]) else { panic!("box") };
    let (Ok(Some(upper)), Ok(Some(lower))) = (coil.boolean(&top, BooleanOp::Intersect), coil.boolean(&top, BooleanOp::Subtract)) else {
        panic!("split")
    };
    let volume = |b: &S| ok(crate::measure(&ok(crate::native::body_from_smlib(b)))).volume;
    // π r² · 2πR · turns; SMLib's wall is a spline within a ten-thousandth of the pitch.
    let (whole, analytic) = (volume(&coil), PI * 2.0 * PI * 20.0 * 6.0);
    assert!((whole - analytic).abs() < 3e-3 * analytic, "coil {whole} vs {analytic}");
    // The halves are held to the closed form itself: the whole coil's one wall is meshed
    // within 3e-3 of it, which made the whole a looser yardstick than the truth.
    let halves = volume(&upper) + volume(&lower);
    assert!((halves - analytic).abs() < 1e-3 * analytic, "halves {halves} vs {analytic} (the whole measures {whole})");
}

/// Whatever the chord tolerance, no edge segment spans more than a quarter turn of its curve:
/// a 1 mm hole through a 990 mm plate, at a 2 mm chord and no facet angle, keeps a polygon with
/// area. Each half arc of the hole was one chord, two chords on one line: a hole of no area.
#[test]
fn a_hole_far_below_the_tolerance_keeps_its_area() {
    let plate = ok(crate::box_solid(Vec3::ZERO, Vec3::new(990.0, 990.0, 10.0)));
    let (axis, r) = (Vec3::new(495.0, 495.0, 0.0), 0.5);
    let body = cut(&plate, &ok(crate::cylinder(axis - Vec3::Z, Vec3::Z, r, 12.0)));
    let rec = record(&body);
    let (p, _) = ok(plan(&rec, 2.0, None));
    let mut rims = 0;
    for (ei, e) in rec.edges.iter().enumerate() {
        if matches!(e.curve, Curve::Line { .. }) {
            continue;
        }
        let pts = &p.edges[ei];
        // On the hole's rim: every chord at most a quarter turn's, r·√2.
        let off = |q: &Vec3| (Vec3::new(q.x, q.y, 0.0).dist(axis) - r).abs();
        assert!(pts.iter().all(|q| off(q) < 1e-6), "edge {ei} is not on the hole");
        for w in pts.windows(2) {
            assert!(w[0].dist(w[1]) <= r * 2f64.sqrt() * (1.0 + 1e-6), "edge {ei}: a chord of {} spans more than a quarter turn", w[0].dist(w[1]));
        }
        rims += 1;
    }
    assert!(rims >= 2, "{rims} rim edges");
    let m = p.evaluate_mesh();
    assert_watertight(&m, "plate with a small hole");
    // The hole's wall: π · 1 · 10 less its chords' shortfall (a square: 2√2 · 0.5 · 10 at least).
    let wall = m.measure().area - 2.0 * (990.0 * 990.0 + 2.0 * 990.0 * 10.0) + 2.0 * PI * r * r;
    assert!(wall > 4.0 * 2f64.sqrt() * r * 10.0 * 0.99, "the hole's wall measures {wall}");
}

/// A face whose loop is a thin lune meshes: a half disc of radius 2.5 less a circle through the
/// same ends 0.03 mm inside it at the middle, its inner side split at 11.25°. Each edge is
/// sampled to the 0.1 mm chord on its own: the outer arc's chords (every 22.5°) sag 0.048 mm,
/// more than the curves are apart, so the one from 0° to 22.5° passes inside the inner side's
/// node at 11.25° and crosses its chords; no triangulation follows a boundary that crosses
/// itself (the sliver caps of a joined ring of cylinder segments). The crossing chords are
/// halved on their edges until none cross.
#[test]
fn a_thin_lune_whose_chords_cross_meshes() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    let (r, gap, h, tol) = (2.5, 0.03, 5.0, 0.1);
    // The inner circle: centre (−d, 0) and radius r + d·…, through (0, ±r), its middle at r − gap.
    let d = (r * r - (r - gap) * (r - gap)) / (2.0 * (r - gap));
    let (centre, r2) = (Vec2::new(-d, 0.0), r - gap + d);
    let top = r.det_atan2(d);
    let split = 11.25f64.to_radians();
    let segs = vec![
        Seg2::Arc { center: Vec2::ZERO, radius: r, start: -0.5 * PI, sweep: PI },
        Seg2::Arc { center: centre, radius: r2, start: top, sweep: split - top },
        Seg2::Arc { center: centre, radius: r2, start: split, sweep: -top - split },
    ];
    let lune = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let Some(body) = ok(crate::extrude(&Plane::XY, &[lune], 0.0, h)).pop() else { panic!("one body") };
    let rec = record(&body);
    let (p, stats) = match plan(&rec, tol, None) {
        Ok(r) => r,
        Err(e) => panic!("lune: {e}"),
    };
    assert_eq!(stats.planar + stats.structured + stats.delaunay, body.face_count(), "every face planned");
    let m = p.evaluate_mesh();
    assert_watertight(&m, "lune");
    assert!(m.measure().volume > 0.0, "inside out");
}

#[test]
fn a_face_bounded_by_two_short_arcs_keeps_an_area_to_mesh() {
    // A lens on z = 0 between two radius-1000 circles crossing at (±10, 0), in a record whose
    // other face, a 2 m square, sets the segment length: each arc sags 0.05 mm off its chord,
    // inside a 0.5 mm tolerance, so each samples as one segment and the two chords lie on one
    // line, a boundary of no area. Its loop's segments are split until it encloses one.
    use crate::sew::{PartEdge, PartFace, PartUse, Parts, assemble};
    use solidcore_record::brep::{Curve, Frame, Surface};
    use std::f64::consts::{PI, TAU};
    let (r, half) = (1000.0f64, 10.0f64);
    let c = (r * r - half * half).sqrt();
    let circle = |cy: f64| Curve::Circle { frame: Frame { origin: [0.0, cy, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: r };
    let top = c.det_atan2(half);
    let line = |a: [f64; 3], z: [f64; 3]| Curve::Line { start: a, end: z };
    let sq = [[3000.0, 0.0, 0.0], [5000.0, 0.0, 0.0], [5000.0, 2000.0, 0.0], [3000.0, 2000.0, 0.0]];
    let plane = Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
    let mut edges = vec![
        PartEdge { nurbs: None, curve: circle(-c), interval: [top, PI - top], vertices: [0, 1] },
        PartEdge { nurbs: None, curve: circle(c), interval: [PI + top, TAU - top], vertices: [1, 0] },
    ];
    for k in 0..4 {
        edges.push(PartEdge {
            nurbs: None,
            curve: line(sq[k], sq[(k + 1) % 4]),
            interval: [0.0, 1.0],
            vertices: [2 + k as u32, 2 + ((k + 1) % 4) as u32],
        });
    }
    let uses = |es: &[u32]| es.iter().map(|&edge| PartUse { edge, forward: true, given: None }).collect::<Vec<_>>();
    let mut vertices = vec![[half, 0.0, 0.0], [-half, 0.0, 0.0]];
    vertices.extend(sq);
    let parts = Parts {
        vertices,
        edges,
        faces: vec![
            PartFace { surface: plane.clone(), forward: true, loops: vec![uses(&[0, 1])] },
            PartFace { surface: plane, forward: true, loops: vec![uses(&[2, 3, 4, 5])] },
        ],
        tolerance: 1e-6,
    };
    let made = ok(assemble(parts, false));
    let (plan, _) = ok(plan(&made.brep, 0.5, None));
    let lens = made.faces.first().and_then(|&f| plan.faces.get(f)).expect("the lens's plan");
    // One round of halving puts a node at each arc's middle, (0, ±(r − c)) (the plane's (u, v)
    // is its (x, y)): the triangles fill the rhombus with diagonals 2·half and 2(r − c).
    let area: f64 = lens
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| lens.uv[i as usize]);
            0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
        })
        .sum();
    let rhombus = 2.0 * half * (r - c);
    assert!((area - rhombus).abs() < 1e-9 * rhombus, "{area} vs {rhombus}");
}

/// Half of a square pyramid's sides as one spline face: degree 1, closed round the square
/// (u in [0, 4], a corner at each whole u) and from the base (v = 0) up to a top side collapsed
/// to a square 1e-7 mm across, not to a point, as the patch's side in Poppy Humanoid's connector
/// a quarter of a sphere cap's corner sits on. Its loop runs down the side at u = 0, along the
/// base to u = 2 and up again, then across the top back to the corner it started at, half a
/// period along. Taken for no pole, that step is taken as the nearest copy, and the loop winds
/// once round the surface with no partner to cut it along.
fn pyramid_past_a_near_pole(pole_tolerance: f64) -> solidcore_record::brep::Brep {
    use solidcore_record::brep::{self as b, Curve, Curve2, Surface};
    let top = 1e-7;
    let corner = |u: usize, r: f64, z: f64| {
        let [x, y] = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]][u % 4];
        [r * x, r * y, z]
    };
    let points: Vec<Vec<[f64; 3]>> = (0..5).map(|u| vec![corner(u, 1.0, 0.0), corner(u, top, 1.0)]).collect();
    let surface = Surface::Spline { u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], v_knots: vec![0.0, 0.0, 1.0, 1.0], points };
    let edge =
        |curve: Curve, interval: [f64; 2], vertices: [u32; 2]| b::Edge { nurbs: None, curve, interval, vertices, tolerance: 1e-6, uses: Vec::new() };
    let edges = vec![
        edge(Curve::Line { start: corner(0, 1.0, 0.0), end: corner(0, top, 1.0) }, [0.0, 1.0], [1, 0]),
        edge(Curve::Polyline { points: vec![corner(0, 1.0, 0.0), corner(1, 1.0, 0.0), corner(2, 1.0, 0.0)] }, [0.0, 2.0], [1, 2]),
        edge(Curve::Line { start: corner(2, 1.0, 0.0), end: corner(2, top, 1.0) }, [0.0, 1.0], [2, 0]),
    ];
    let line = |t: [f64; 2], a: [f64; 2], z: [f64; 2]| Curve2::Spline { knots: vec![t[0], t[0], t[1], t[1]], points: vec![a, z] };
    let uses = vec![
        b::OrientedEdge { edge: 0, forward: false, pcurve: line([0.0, 1.0], [0.0, 0.0], [0.0, 1.0]).into() },
        b::OrientedEdge { edge: 1, forward: true, pcurve: line([0.0, 2.0], [0.0, 0.0], [2.0, 0.0]).into() },
        b::OrientedEdge { edge: 2, forward: true, pcurve: line([0.0, 1.0], [2.0, 0.0], [2.0, 1.0]).into() },
    ];
    let face = b::Face { nurbs: None, surface, domain: [[0.0, 2.0], [0.0, 1.0]], loops: vec![b::Loop::Edges { edges: uses }] };
    let vertex = |point: [f64; 3], tolerance: f64| b::Vertex { point, tolerance };
    let loose = b::Brep {
        version: b::VERSION,
        tolerance: 1e-7,
        regions: vec![b::Region { shells: vec![0], void: false }],
        shells: vec![b::Shell::Faces { faces: vec![b::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
        faces: vec![face],
        edges,
        vertices: vec![vertex([0.0, 0.0, 1.0], pole_tolerance), vertex(corner(0, 1.0, 0.0), 1e-7), vertex(corner(2, 1.0, 0.0), 1e-7)],
    };
    ok(loose.canonical().map_err(|e| crate::KernelError::Invalid(format!("{e:?}")))).brep
}

/// The corner of [`pyramid_past_a_near_pole`] within its vertex's tolerance of the collapsed top
/// side is a pole, and the face plans strictly over both its sides; with a tolerance short of
/// the top's size it is no pole, and the loop winds.
#[test]
fn a_loop_corner_within_its_tolerance_of_a_pole_is_a_pole() {
    let (made, stats) = ok(plan(&pyramid_past_a_near_pole(1e-6), 0.01, None));
    assert!(stats.lenient.is_empty() && stats.unmeshed.is_empty(), "{stats:?}");
    // Two of the pyramid's sides, each a triangle of area √3 / 2.
    let area = made.evaluate_mesh().measure().area;
    assert!((area - 3f64.sqrt()).abs() < 0.01 * 3f64.sqrt(), "area {area}");
    let Err(e) = plan(&pyramid_past_a_near_pole(1e-8), 0.01, None) else { panic!("no pole without the tolerance") };
    assert!(e.to_string().contains("winds around the surface"), "{e}");
}

#[test]
fn guided_display_refuses_unqualified_chart_routes_without_changing_the_ordinary_plan_or_record() {
    let body = ok(crate::box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0))).keeping_meshes();
    let tolerance = crate::MeshTolerance::chord(0.01);
    let before = ok(body.mesh_plan(&tolerance));
    let record = serde_json::to_value(body.record()).unwrap();
    let guides = [crate::DisplayGuide {
        face: 0,
        points: vec![crate::DisplayGuidePoint::Surface([0.25, 0.25]), crate::DisplayGuidePoint::Surface([0.75, 0.75])],
    }];
    let error = match body.mesh_with_guides(&tolerance, &guides) {
        Ok(_) => panic!("analytic planes are outside this certified spline-quilt route"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("requires spline charts"), "{error}");
    assert_eq!(ok(body.mesh_plan(&tolerance)), before);
    assert_eq!(serde_json::to_value(body.record()).unwrap(), record);

    // A genuine existing spline fixture whose trim winds around a periodic
    // parameter direction must not be accepted from its UV bounding box.
    let spline = pyramid_past_a_near_pole(1e-6);
    let before = serde_json::to_value(&spline).unwrap();
    let error = match solidcore_tess::mesh_with_guides(&spline, &crate::MeshTolerance::chord(0.01), 1.0, &guides) {
        Ok(_) => panic!("periodic/partial trims need their own certified route"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("requires bounded nonperiodic charts"), "{error}");
    assert_eq!(serde_json::to_value(&spline).unwrap(), before);
}

/// A whole sphere as one face (its seam the only edge) in a body many times its size: at the
/// body's chord the seam gets two segments, pole to equator to pole, and every node off the poles
/// follows a pole. The loop used to start at a pole and close across the other, which unwrapped
/// to a whole turn: "boundary winds around the surface", and the sphere was left out (a sealed
/// void r 2 in a 60 mm block). It meshes closed.
#[test]
fn a_small_sphere_void_in_a_large_block_meshes() {
    let block = ok(crate::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 60.0)));
    let ball = ok(crate::sphere(Vec3::new(0.0, 0.0, 30.0), 2.0));
    let hollow = cut(&block, &ball);
    let tol = hollow.size() * 0.01;
    let (m, stats) = match plan(&record(&hollow), tol, None) {
        Ok((p, stats)) => (p.evaluate_mesh(), stats),
        Err(e) => panic!("plan: {e}"),
    };
    assert!(stats.unmeshed.is_empty(), "{:?}", stats.unmeshed.iter().map(|u| &u.reason).collect::<Vec<_>>());
    assert_watertight(&m, "block with a sphere void");
    assert_eq!(hollow.unmeshed_faces(), 0);
}

/// A disc with a boss standing on it tangent inside its rim: the disc's top is a ring whose inner
/// circle touches the outer one, one loop through the touching vertex. There both circles leave
/// along one tangent, and with the outer chord twice the inner (as their samplings fall) the inner
/// circle's first node lies on the outer's last chord: no triangulation keeps both. That chord is
/// halved, and the ring meshes strictly, to its area (300 pi), not the inner disc's.
#[test]
fn a_ring_touching_itself_at_a_vertex_meshes_strictly() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let prism = |c: Vec2, r: f64, z0: f64, z1: f64| {
        ok(crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(c, r), holes: vec![] }], z0, z1)).pop().unwrap()
    };
    let stepped =
        ok(crate::boolean(&prism(Vec2::ZERO, 20.0, 0.0, 5.0), &prism(Vec2::new(10.0, 0.0), 10.0, 5.0, 15.0), crate::BoolOp::Union)).unwrap();
    let (plan, stats) = ok(plan(&record(&stepped), 1e-4, None));
    assert!(stats.lenient.is_empty(), "{:?}", stats.lenient.iter().map(|r| &r.reason).collect::<Vec<_>>());
    let mesh = plan.evaluate_mesh();
    let area: f64 = mesh
        .triangles
        .iter()
        .filter_map(|t| mesh.tri(t))
        .filter(|corners| corners.iter().all(|p| (p.z - 5.0).abs() < 1e-6))
        .map(|[a, b, c]| (b - a).cross(c - a).len() * 0.5)
        .sum();
    assert!((area - 300.0 * PI).abs() < 0.05, "ring area {area}");
}

/// `rod_doubled_edge` (tests/step-regressions): one of its edges runs twice round its loop, and
/// sampling it reaches the most nodes an edge may have. The face it bounds is left out of the
/// plan and named with the edge; the other four faces are meshed, at the display and the export
/// tolerance alike, where before the whole body was refused.
#[test]
fn a_face_whose_edge_cannot_be_sampled_is_left_out_and_the_rest_meshed() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/rod_doubled_edge.step")).unwrap();
    let import = ok(crate::step_import(&text));
    let body = &import.bodies[0].body;
    let rec = record(body);
    for t in [crate::MeshTolerance::display_of(body.size()), crate::MeshTolerance::export_of(body.size())] {
        let (plan, stats) = match solidcore_tess::plan(&rec, &t, body.size()) {
            Ok(p) => p,
            Err(e) => panic!("{t:?}: {e}"),
        };
        let has = plan.faces_with_triangles(rec.faces.len());
        assert_eq!(has.iter().filter(|h| **h).count(), rec.faces.len() - 1, "{t:?}: {has:?}");
        let [left_out] = stats.unmeshed.as_slice() else { panic!("{t:?}: {:?}", stats.unmeshed) };
        assert!(!has[left_out.face], "{t:?}");
        assert!(left_out.reason.contains("nodes"), "{t:?}: {}", left_out.reason);
    }
}

#[test]
fn public_exact_face_and_edge_adapters_preserve_boundaries_and_parameters() {
    for body in [crate::box_solid(Vec3::ZERO, Vec3::new(4.0, 6.0, 8.0)).unwrap(), crate::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 5.0).unwrap()] {
        for index in 0..body.face_count() {
            let face = crate::face_geometry(&body, index).unwrap();
            let adjacency = crate::face_boundaries(&body, index).unwrap();
            assert_eq!(adjacency.len(), face.loops.len());
            for (edges, wire) in adjacency.iter().zip(&face.loops) {
                assert_eq!(edges.len(), wire.len());
                for (edge, curve) in edges.iter().zip(wire) {
                    assert!(edge.neighbor.is_none_or(|neighbor| neighbor != index && neighbor < body.face_count()));
                    if body.face_count() == 6 {
                        assert!(edge.neighbor.is_some());
                    }
                    let exact = crate::edge_geometry(&body, &[edge.edge]).unwrap().remove(0);
                    let point = curve.at(0.0).unwrap().0;
                    assert!(point.dist(exact.at(0.0).unwrap().0).min(point.dist(exact.at(1.0).unwrap().0)) < 1e-8);
                }
            }
            assert!(face.outer < face.loops.len());
            for wire in &face.loops {
                for (edge, next) in wire.iter().zip(wire.iter().cycle().skip(1)) {
                    assert!(edge.at(1.0).unwrap().0.dist(next.at(0.0).unwrap().0) < 1e-9);
                    for fraction in [0.0, 0.21, 0.67, 1.0] {
                        let (point, tangent) = edge.at(fraction).unwrap();
                        assert!(tangent.is_finite());
                        let uv = face.parameters(point, None, 1e-7).unwrap();
                        assert!(face.surface.eval(uv[0], uv[1]).0.dist(point) < 1e-7);
                    }
                }
            }
            let at = face.loops[face.outer][0].at(0.37).unwrap().0;
            let uv = face.parameters(at, None, 1e-7).unwrap();
            let (_, normal) = face.surface.eval(uv[0], uv[1]);
            assert!(face.parameters(at + normal, Some(uv), 1e-7).is_err());
            assert!(face.parameters(Vec3::ZERO, None, f64::NAN).is_err());
        }
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        let ids: Vec<_> = (0..mesh.edges.len()).collect();
        let curves = crate::edge_geometry(&body, &ids).unwrap();
        for ((curve, polyline), source) in curves.iter().zip(&mesh.edges).zip(&body.record().edges) {
            let exact = solidcore_ops::eval_curve::ExactCurve::read(source.parameters()).unwrap();
            for fraction in [0.0, 0.21, 0.67, 1.0] {
                let [a, b] = source.interval;
                let parameter = a * (1.0 - fraction) + b * fraction;
                let (point, derivative) = exact.derivs(parameter).unwrap();
                let actual = curve.at(fraction).unwrap();
                assert!(actual.0.dist(point) < 1e-10);
                assert!(actual.1.dist(derivative * (b - a)) < 1e-10);
            }
            assert!(curve.at(0.0).unwrap().0.dist(*polyline.first().unwrap()) < 1e-7);
            assert!(curve.at(1.0).unwrap().0.dist(*polyline.last().unwrap()) < 1e-7);
            assert!(curve.at(f64::NAN).is_none());
        }
        assert!(crate::face_geometry(&body, usize::MAX).is_err());
        assert!(crate::face_boundaries(&body, usize::MAX).is_err());
        assert!(crate::edge_geometry(&body, &[usize::MAX]).is_err());
    }
}
#[test]
fn exact_face_adapter_resolves_a_reordered_curved_exterior() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, 3.0), holes: vec![Loop2::circle(Vec2::ZERO, 1.0)] };
    let body = crate::patch_region(&Plane::XY, &region).unwrap();
    assert_eq!(crate::face_geometry(&body, 0).unwrap().outer, 0);
    let mut record = body.record().clone();
    record.faces[0].loops.swap(0, 1);
    let reordered = crate::Body::from_record(record.canonical().unwrap().brep).unwrap();
    let face = crate::face_geometry(&reordered, 0).unwrap();
    assert_eq!(face.outer, 1);
    assert_eq!(face.loops.len(), 2);
    let spans = crate::face_parameter_span(&reordered, 0).unwrap();
    for span in spans {
        assert!((span[0] + 3.0).abs() < 1e-8 && (span[1] - 3.0).abs() < 1e-8);
    }
    let adjacency = crate::face_boundaries(&reordered, 0).unwrap();
    assert_eq!(adjacency[face.outer].len(), face.loops[face.outer].len());
}

#[test]
fn oblique_parameter_trims_stay_on_the_exact_surface_and_split_sewing_keeps_rim_history() {
    use solidcraft_geom::bspline::NurbsSurface;
    let points: Vec<_> = (0..3)
        .flat_map(|j| {
            (0..3).map(move |i| Vec3::new(i as f64 / 2.0, j as f64 / 2.0, (if i == 2 { 1.0 } else { 0.0 }) + (if j == 2 { 1.0 } else { 0.0 })))
        })
        .collect();
    let surface = NurbsSurface::new([2, 2], std::array::from_fn(|_| vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]), &points, &[1.0; 9]).unwrap();
    let diamond = vec![[0.5, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 0.5]];
    let trimmed = crate::nurbs_region_sheet(&surface, &[diamond]).unwrap();
    assert!(trimmed.is_surface());
    for edge in crate::face_geometry(&trimmed, 0).unwrap().loops.into_iter().flatten() {
        for t in [0.0, 0.13, 0.57, 0.91, 1.0] {
            let p = edge.at(t).unwrap().0;
            assert!((p.z - p.x * p.x - p.y * p.y).abs() < 1e-10);
        }
    }
    assert!(!trimmed.mesh(&crate::MeshTolerance::chord(0.005)).unwrap().triangles.is_empty());
    let base = crate::box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0)).unwrap();
    let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
    let open = crate::remove_faces(&base, &[top]).unwrap();
    let surface = NurbsSurface::new(
        [1, 1],
        std::array::from_fn(|_| vec![0.0, 0.0, 1.0, 1.0]),
        &[Vec3::new(0.0, 0.0, 2.0), Vec3::new(2.0, 0.0, 2.0), Vec3::new(0.0, 2.0, 2.0), Vec3::new(2.0, 2.0, 2.0)],
        &[1.0; 4],
    )
    .unwrap();
    let sheets: Vec<_> = (0..2)
        .flat_map(|j| (0..2).map(move |i| (i, j)))
        .map(|(i, j)| {
            let (u, v) = (i as f64 / 2.0, j as f64 / 2.0);
            crate::nurbs_region_sheet(&surface, &[vec![[u, v], [u + 0.5, v], [u + 0.5, v + 0.5], [u, v + 0.5]]]).unwrap()
        })
        .collect();
    let skin = crate::stitch(&sheets.iter().collect::<Vec<_>>(), 1e-6).unwrap();
    let result = crate::stitch_split(&[&open, &skin], 1e-6).unwrap();
    assert!(!result.is_surface() && result.validity().is_empty());
    assert_eq!(result.face_count(), 9);
    assert!((crate::measure(&result).unwrap().volume - 8.0).abs() < 1e-8);
    result.history().unwrap().check(&result, &[&open, &skin]).unwrap();
    assert!(crate::stitch_split(&[], 1e-6).is_err());
    assert!(crate::stitch_split(&[&skin], f64::NAN).is_err());
}
#[test]
fn matched_face_replacement_qualifies_half_spaces_and_keeps_history() {
    use solidcore_record::{Loop2, Plane, Vec2};
    use solidcraft_geom::bspline::{HPoint, NurbsSurface};
    let base = crate::box_solid(Vec3::new(-1.0, -1.0, -2.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
    let top = (0..base.face_count()).find(|&i| base.planar_face(i).unwrap().normal().z > 0.99).unwrap();
    for cut in [false, true] {
        let ctrl = (0..4)
            .flat_map(|j| {
                (0..4).map(move |i| {
                    let z = if (1..3).contains(&i) && (1..3).contains(&j) { if cut { -1.0 } else { 1.0 } } else { 0.0 };
                    HPoint::weighted(Vec3::new(-1.0 + 2.0 * i as f64 / 3.0, -1.0 + 2.0 * j as f64 / 3.0, z), 1.0)
                })
            })
            .collect();
        let surface = NurbsSurface::from_homogeneous([3, 3], std::array::from_fn(|_| vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]), ctrl).unwrap();
        let skin = crate::nurbs_sheet(&surface).unwrap();
        let result = crate::replace_matched_face(&base, top, &skin, cut, 1e-6).unwrap().unwrap_or_else(|| panic!("qualified cut={cut}"));
        assert!(!result.is_surface() && result.validity().is_empty());
        // Mass properties are tessellated (about 3e-4 relative), rather than
        // the exact integral of this bicubic height field.
        let volume = crate::measure(&result).unwrap().volume;
        assert!((volume - if cut { 7.0 } else { 9.0 }).abs() < 0.003, "cut={cut}, volume={volume}");
        result.history().unwrap().check(&result, &[&base, &skin]).unwrap();
        assert!(crate::replace_matched_face(&base, top, &skin, !cut, 1e-6).unwrap().is_none());
        assert!(crate::replace_matched_face(&base, top, &skin, cut, f64::NAN).unwrap().is_none());
    }
    let tool = crate::box_solid(Vec3::new(-1.0, -1.0, -3.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
    let cap = (0..tool.face_count()).find(|&i| tool.planar_face(i).unwrap().normal().z > 0.99).unwrap();
    let skin = crate::remove_faces(&tool, &[cap]).unwrap();
    assert!(crate::replace_matched_face(&base, top, &skin, true, 1e-6).unwrap().is_none());
    let tool = crate::box_solid(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
    let cap = (0..tool.face_count()).find(|&i| tool.planar_face(i).unwrap().normal().z > 0.99).unwrap();
    let skin = crate::remove_faces(&tool, &[cap]).unwrap();
    let result = crate::replace_matched_face(&base, top, &skin, true, 1e-6).unwrap().expect("coincident walls trimmed");
    assert!(!result.is_surface() && result.validity().is_empty());
    assert_eq!(result.face_count(), 6);
    assert!((crate::measure(&result).unwrap().volume - 4.0).abs() < 1e-8);
    result.history().unwrap().check(&result, &[&base, &skin]).unwrap();

    let square = |r: f64| Loop2::polygon(&[Vec2::new(-r, -r), Vec2::new(r, -r), Vec2::new(r, r), Vec2::new(-r, r)]);
    let frustum = crate::loft(&[(Plane::XY.offset(-2.0), square(0.5)), (Plane::XY, square(1.0))]).unwrap();
    let cap = (0..frustum.face_count()).find(|&i| frustum.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
    let skin = crate::remove_faces(&frustum, &[cap]).unwrap();
    let result = crate::replace_matched_face(&base, top, &skin, true, 1e-6).unwrap().expect("coincident bottom trimmed");
    assert!(!result.is_surface() && result.validity().is_empty());
    let bottom = (0..result.face_count()).find(|&i| result.planar_face(i).is_some_and(|p| p.normal().z < -0.99)).unwrap();
    assert_eq!(crate::face_geometry(&result, bottom).unwrap().loops.len(), 2);
    assert!((crate::measure(&result).unwrap().volume - 10.0 / 3.0).abs() < 1e-8);
    let history = result.history().unwrap();
    history.check(&result, &[&base, &skin]).unwrap();
    let old_bottom = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z < -0.99)).unwrap();
    assert!(history.faces[bottom].origins.contains(&crate::history::FaceOrigin::Face { operand: 0, face: old_bottom }));
    assert!(history.faces.iter().all(|face| !face.origins.is_empty()), "every face comes from the exact input surfaces");
    assert!(
        history.edges.iter().any(|edge| edge.origins.iter().any(|origin| matches!(origin, crate::history::EdgeOrigin::Edge { operand: 1, .. }))),
        "the trimmed inner rim keeps the original skin curves' lineage"
    );
    // With no interior skin left, the fast path must decline without
    // manufacturing a sheet or disturbing the support. The normal Boolean
    // path decides the complete-removal result.
    let all_on_walls = crate::remove_faces(&base, &[top]).unwrap();
    assert!(crate::replace_matched_face(&base, top, &all_on_walls, true, 1e-6).unwrap().is_none());
    assert!((crate::measure(&base).unwrap().volume - 8.0).abs() < 1e-10);
}
#[test]
fn matched_face_join_accepts_separated_curved_and_concave_supports() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let outline = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)].map(|(x, y)| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&outline), holes: vec![] };
    let prism = |a, b| crate::extrude(&Plane::XY, std::slice::from_ref(&region), a, b).unwrap().pop().unwrap();
    let cylinder = |z, height| crate::cylinder(Vec3::new(0., 0., z), Vec3::Z, 1., height).unwrap();
    let cap =
        |body: &crate::Body, normal| (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().dot(normal) > 0.99)).unwrap();
    for (base, upper, intruding, expected) in
        [(prism(-2., 0.), prism(0., 1.), prism(-1., 0.), 9.), (cylinder(-2., 2.), cylinder(0., 1.), cylinder(-1., 1.), 3. * std::f64::consts::PI)]
    {
        let top = cap(&base, Vec3::Z);
        let skin = crate::remove_faces(&upper, &[cap(&upper, -Vec3::Z)]).unwrap();
        let joined = crate::replace_matched_face(&base, top, &skin, false, 1e-6).unwrap().expect("separated skin joins at the rim");
        assert!(!joined.is_surface() && joined.validity().is_empty());
        let volume = crate::measure(&joined).unwrap().volume;
        assert!((volume - expected).abs() < 0.005, "expected {expected}, got {volume}");
        joined.history().unwrap().check(&joined, &[&base, &skin]).unwrap();

        let skin = crate::remove_faces(&intruding, &[cap(&intruding, Vec3::Z)]).unwrap();
        assert!(crate::replace_matched_face(&base, top, &skin, false, 1e-6).unwrap().is_none());
    }
}

/// #18783: the oblique clevis from the report, about 6 m from the origin. STEP joins the
/// cylinder patches into whole faces; their oblique trim chords must be parted on the curves
/// before either the display or the strict export triangulation can use them.
#[test]
fn an_oblique_clevis_meshes_after_a_step_round_trip() {
    let x = Vec3::new(0.657964, 0.376525, 0.65216);
    let y = Vec3::new(-0.753049, 0.328982, 0.569814);
    let block = |origin, lo: Vec2, hi: Vec2, depth| {
        let plane = Plane::new(origin, x, y).expect("the report's sketch plane");
        let region = Region2 { outer: Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]), holes: vec![] };
        ok(crate::extrude(&plane, &[region], 0.0, depth)).pop().expect("one prism")
    };
    let body = block(Vec3::new(120.0, -5973.590675, 323.515737), Vec2::new(-22.0, -22.0), Vec2::new(82.0, 22.0), 42.0);
    let slot = block(Vec3::new(120.0, -5984.415993, 329.765737), Vec2::new(-23.0, -23.0), Vec2::new(32.0, 23.0), 17.0);
    let body = cut(&body, &slot);
    let cross_hole = ok(crate::cylinder(Vec3::new(120.0, -5972.72465, 323.015737), Vec3::new(0.0, -0.866025, 0.5), 8.5, 44.0));
    let body = cut(&body, &cross_hole);
    let bore = ok(crate::cylinder(Vec3::new(174.611031, -5960.525667, 388.144994), -x, 8.0, 22.0));
    let body = cut(&body, &bore);
    let step = ok(crate::step_export(&[&body], "SolidCraft"));
    let imported = ok(crate::step_import(&step)).bodies.into_iter().next().expect("the clevis").body;
    for (name, body) in [("constructed clevis", &body), ("STEP clevis", &imported)] {
        let tolerance = crate::MeshTolerance::export_of(body.size());
        let display = ok(body.mesh(&tolerance));
        assert!(!display.triangles.is_empty(), "{name}");
        assert_watertight(&display, name);
        let (export, stats) = ok(body.export_mesh(&crate::MeshSpec::chord(tolerance.chord)));
        assert!(!export.triangles.is_empty(), "{name}");
        assert!(stats.lenient.is_empty(), "{name}: {:?}", stats.lenient);
        assert_watertight(&export, name);
    }
}

/// #14915: a sphere of radius 20 sunk 0.1 mm into a 60 x 60 x 10 plate meets the plate's top at
/// about 5.7° round a circle of radius about 2 mm. The export mesh (solidcore-tess's `mesh`, which
/// aims for 25° angles, and these faces have no boundary corner sharper than 90°) used to put
/// needles under 1° into the top face along that circle and folded facets at a chord of 0.098 mm.
/// At each reported chord every triangle keeps an angle near the aim, faces its own side, and the
/// mesh is closed with the body's volume (60·60·10 + 4/3·π·20³ − the 0.1 mm cap, π·0.1²·(60 − 0.1)/3).
#[test]
fn a_sphere_meeting_a_plate_at_a_shallow_angle_exports_without_needles_or_folds() {
    let plate = ok(crate::box_solid(Vec3::new(-30.0, -30.0, -10.0), Vec3::new(30.0, 30.0, 0.0)));
    let center = Vec3::new(0.0, 0.0, 19.9);
    let ball = ok(crate::sphere(center, 20.0));
    let Some(part) = ok(crate::boolean(&plate, &ball, BoolOp::Union)) else { panic!("join") };
    let volume = 36_000.0 + 4.0 / 3.0 * PI * 8000.0 - PI * 0.01 * 59.9 / 3.0;
    assert!((ok(crate::measure(&part)).volume - volume).abs() < 0.01);
    for chord in [0.085, 0.098, 0.110] {
        let name = format!("chord {chord}");
        let (m, stats) = ok(part.export_mesh(&crate::MeshSpec::chord(chord)));
        assert!(stats.lenient.is_empty(), "{name}: {:?}", stats.lenient);
        assert_watertight(&m, &name);
        let measured = m.measure();
        assert!((measured.volume - volume).abs() <= measured.area * chord, "{name}: volume {} vs {volume}", measured.volume);
        let mut smallest = 180f64;
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            let corner = |p: Vec3, q: Vec3, r: Vec3| ((q - p).dot(r - p) / ((q - p).len() * (r - p).len())).clamp(-1.0, 1.0).det_acos().to_degrees();
            smallest = smallest.min(corner(a, b, c)).min(corner(b, c, a)).min(corner(c, a, b));
            let n = (b - a).cross(c - a);
            let mid = (a + b + c) * (1.0 / 3.0);
            // The side each triangle must face: up on the plate's top, down on its bottom, out
            // of the sphere above the plate and out of the box on its sides.
            let out = if [a, b, c].iter().all(|p| p.z.abs() < 1e-6) {
                Vec3::Z
            } else if [a, b, c].iter().all(|p| (p.z + 10.0).abs() < 1e-6) {
                -Vec3::Z
            } else if mid.z > 0.05 {
                mid - center
            } else {
                Vec3::new(mid.x, mid.y, 0.0)
            };
            assert!(n.dot(out) > 0.0, "{name}: folded facet {a:?} {b:?} {c:?}");
        }
        assert!(smallest > 20.0, "{name}: a needle of {smallest:.3}°");
    }
}

/// Two pipes of one diameter in a T, the cross pipe's seam through a corner of the hole the
/// other pipe makes in it, an end rounded (T-7752): the hole's loop and the seam's other side
/// pass that corner twice, once from each of the hole's edges, their pcurves a hair apart there.
/// Both passes are one point of the face's (u, v), not two whose constraints cross (the face was
/// filled leniently, with holes, and refused on export).
#[test]
fn hole_touching_a_seam_twice_is_watertight() {
    let pipe = |from: Vec3, to: Vec3, x: Vec3, y: Vec3| {
        let plane = Plane { origin: from, x, y };
        let region = Region2 { outer: Loop2::circle(Vec2::ZERO, 12.5), holes: Vec::new() };
        ok(crate::sweep(&plane, &region, &[crate::PathSeg::Line { a: from, b: to }]))
    };
    // The cross pipe's seam (its circle's start) at +Y, through the T's corner at (0, 12.5, 0).
    let cross = pipe(Vec3::new(-50.0, 0.0, 0.0), Vec3::new(50.0, 0.0, 0.0), Vec3::Y, Vec3::Z);
    let stem = pipe(Vec3::ZERO, Vec3::new(0.0, 0.0, 50.0), Vec3::X, Vec3::Y);
    let tee = match crate::boolean(&cross, &stem, BoolOp::Union) {
        Ok(Some(b)) => b,
        other => panic!("union: {other:?}"),
    };
    // The cross pipe's end at x = -50 rounded, alone and with one of the T's edges.
    for (name, edges) in
        [("end", vec![Vec3::new(-50.0, 0.0, 12.5)]), ("end and T edge", vec![Vec3::new(-50.0, 0.0, 12.5), Vec3::new(-12.5, 0.0, 12.5)])]
    {
        let body = ok(crate::fillet(&tee, &edges, 5.0));
        let size = body.size();
        let (m, _) = plan_body(&body, size * 1e-3);
        assert_watertight(&m, name);
        let exported = body.export_mesh(&crate::MeshSpec::chord(size * 2e-4));
        let Ok((e, _)) = exported else { panic!("{name}: export: {exported:?}") };
        assert_watertight(&e, name);
        // Short of the body's volume by at most about its area times the chord.
        let (volume, chord) = (ok(crate::measure(&body)).volume, size * 2e-4);
        let (got, area) = (e.measure().volume, e.measure().area);
        assert!((got - volume).abs() <= area * chord * 1.5, "{name}: {got} vs {volume}");
    }
}
