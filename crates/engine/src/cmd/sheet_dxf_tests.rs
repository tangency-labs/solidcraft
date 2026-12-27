//! The flat pattern's DXF keeps ellipses and free-form curves as ELLIPSE and SPLINE entities, and
//! a laser-cutting shop can use it as it is: layers by role, bend notes, letters cut or etched,
//! one file per sheet body.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{PI, TAU};

use cad_values::{Seg2, Vec2};
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_io::{DxfEntityWeight, DxfShape, DxfTextRecordKind};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 100 × 60 base flange (the default 2.5 mm rule) with `curves` drawn in a sketch and cut through it.
fn plate_with(curves: &[(&str, Value)]) -> Session {
    plate_in(Session::default(), curves)
}

/// A 100 × 60 base flange in `s` (of its rule), with `curves` drawn in a sketch and cut through it.
fn plate_in(mut s: Session, curves: &[(&str, Value)]) -> Session {
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    if curves.is_empty() {
        return s;
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    for (command, params) in curves {
        run(&mut s, command, params.clone());
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    s
}

/// A session whose active rule is 2 mm sheet with an inner bend radius of 1 mm.
fn sheet_of_2mm() -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Sheet2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true}));
    s
}

/// A 100 × 60 tray of 2 mm sheet with `curves` cut through its base: three 20 mm walls bend up and
/// one bends down.
fn tray_with(curves: &[(&str, Value)]) -> Session {
    let mut s = plate_in(sheet_of_2mm(), curves);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2], [100, 30, 2], [50, 60, 2]], "height": 20}));
    run(&mut s, "sheet.flange", json!({"edges": [[0, 30, 2]], "height": 20, "flip": true}));
    s
}

/// What a tray is marked with: a Ø5 hole, a 20 × 5 slot and the label "AB-12", 10 mm high at (20, 28).
fn marks() -> Vec<(&'static str, Value)> {
    vec![
        ("sketch.circle.center", json!({"center": [15, 15], "diameter": 5})),
        ("sketch.rectangle.two_point", json!({"p0": [70, 40], "p1": [90, 45]})),
        ("sketch.text", json!({"text": "AB-12", "at": [20, 28], "height": 10})),
    ]
}

fn export(s: &mut Session, params: Value) -> String {
    run(s, "sheet.export_dxf", params)["dxf"].as_str().unwrap_or_default().to_string()
}

/// A semantic entity from the actual shared layered reader. Layer handles are
/// resolved by their owning file, never inferred from group-code strings.
#[derive(Clone, Debug, PartialEq)]
struct TestTextSource {
    kind: DxfTextRecordKind,
    first_anchor: Option<Vec2>,
    raw_group1: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Entity(String, DxfShape, String, Option<DxfEntityWeight>, Option<TestTextSource>);

fn entities(dxf: &str) -> Vec<Entity> {
    let file = solidcraft_io::read_dxf_file(dxf).unwrap();
    file.entities()
        .iter()
        .map(|e| {
            Entity(
                // A text's record kind is the file's, not its geometry's.
                match e.source_text().map(|source| source.kind()) {
                    Some(DxfTextRecordKind::MText) => "MTEXT".into(),
                    _ => kind(e.geometry()).into(),
                },
                e.geometry().clone(),
                file.layer(e.layer()).unwrap().name().into(),
                e.weight(),
                e.source_text().map(|source| TestTextSource {
                    kind: source.kind(),
                    first_anchor: source.first_anchor_mm(),
                    raw_group1: source.raw_group1().map(str::to_string),
                }),
            )
        })
        .collect()
}

fn kind(shape: &DxfShape) -> &'static str {
    match shape {
        DxfShape::Point(_) => "POINT",
        DxfShape::Line(..) => "LINE",
        DxfShape::Circle { .. } => "CIRCLE",
        DxfShape::Arc { .. } => "ARC",
        DxfShape::Ellipse { .. } => "ELLIPSE",
        DxfShape::Spline { .. } => "SPLINE",
        DxfShape::Polyline { .. } | DxfShape::BulgedPolyline { .. } => "LWPOLYLINE",
        DxfShape::Text { .. } | DxfShape::AlignedText { .. } => "TEXT",
        other => panic!("unexpected source-only geometry in an exported file: {other:?}"),
    }
}

fn count(es: &[Entity], kind: &str) -> usize {
    es.iter().filter(|e| e.0 == kind).count()
}

fn first_point(e: &Entity) -> Vec2 {
    match &e.1 {
        DxfShape::Point(p) | DxfShape::Line(p, _) => *p,
        DxfShape::Circle { c, .. } | DxfShape::Arc { c, .. } | DxfShape::Ellipse { c, .. } => *c,
        DxfShape::Spline { ctrl, .. } => ctrl[0],
        DxfShape::Text { at, .. } | DxfShape::AlignedText { at, .. } => e.4.as_ref().and_then(|source| source.first_anchor).unwrap_or(*at),
        other => panic!("no first point for {other:?}"),
    }
}

fn second_point(e: &Entity) -> Vec2 {
    match &e.1 {
        DxfShape::Line(_, p) => *p,
        DxfShape::Ellipse { major, .. } => *major,
        DxfShape::Text { at, .. } | DxfShape::AlignedText { at, .. } => *at,
        other => panic!("no second point for {other:?}"),
    }
}

type SplineFields<'a> = (u8, &'a [f64], &'a [Vec2], Option<&'a [f64]>);

fn spline(e: &Entity) -> SplineFields<'_> {
    let DxfShape::Spline { degree, knots, ctrl, weights } = &e.1 else { panic!("{e:?}") };
    (*degree, knots, ctrl, weights.as_deref())
}

fn spline_degree(e: &Entity) -> u8 {
    spline(e).0
}

fn note_layout(e: &Entity) -> (f64, f64) {
    let DxfShape::Text { height, angle_deg, .. } = &e.1 else { panic!("expected centred baseline note: {e:?}") };
    (*height, *angle_deg)
}

/// Raw spelling remains a deliberate serialization check for the original
/// byte fixtures. The shared reader retains it; this helper does not parse it.
fn encoded_text(e: &Entity) -> String {
    e.4.as_ref().and_then(|source| source.raw_group1.as_deref()).unwrap_or_else(|| panic!("no source text in {e:?}")).trim().to_string()
}

/// All loops of the flat pattern (outlines, cut-outs, islands).
fn loops(s: &Session) -> Vec<cad_values::Loop2> {
    let regions = s.model.state().surface_sheets[0].shown().regions;
    regions.iter().flat_map(|r| std::iter::once(r.outer.clone()).chain(r.holes.clone())).collect()
}

/// The cuts a sheet's flat makes along split edges' junctions (`SurfaceSheet::slits`), as the flat
/// shows them: each as a loop out along the cut and back, as the flat model spliced them into its
/// outline.
fn junction_cuts(s: &Session) -> Vec<cad_values::Region2> {
    let slits = s.model.state().surface_sheets.first().map(|sk| sk.shown().slits).unwrap_or_default();
    slits.iter().map(|&[a, b]| cad_values::Region2 { outer: cad_values::Loop2::polygon(&[a, b]), holes: Vec::new() }).collect()
}

/// The profiles of the DXF read into a new sketch: their areas, largest first.
fn reimported_areas(dxf: &str) -> Vec<f64> {
    let mut s = Session::default();
    let id = run(&mut s, "sketch.insert_dxf", json!({"text": dxf, "name": "Back"}))["sketch"].as_u64().unwrap_or(0);
    run(&mut s, "sketch.finish", json!({}));
    let mut areas: Vec<f64> = s.model.state().sketch(id).map(|ss| ss.profiles.iter().map(|p| p.area).collect()).unwrap_or_default();
    areas.sort_by(|a, b| b.total_cmp(a));
    areas
}

#[test]
fn an_elliptic_cut_out_is_one_ellipse() {
    let mut s = plate_with(&[("sketch.ellipse", json!({"center": [40, 30], "major": [55, 30], "minor_radius": 8}))]);
    let dxf = export(&mut s, json!({}));
    let es = entities(&dxf);
    // The four lines of the outline and one ELLIPSE: no other entity.
    assert_eq!((count(&es, "LINE"), count(&es, "ELLIPSE"), es.len()), (4, 1, 5), "{:?}", es.iter().map(|e| &e.0).collect::<Vec<_>>());
    // By hand: centre (40, 30), the major semi-axis 15 along x (to (55, 30) or (25, 30)), the
    // minor one 8, so the ratio is 8/15; the whole turn runs from parameter 0 to 2π.
    let e = es.iter().find(|e| e.0 == "ELLIPSE").unwrap();
    let (c, major) = (first_point(e), second_point(e));
    assert!(c.dist(Vec2::new(40.0, 30.0)) < 1e-9 && (major.x.abs() - 15.0).abs() < 1e-9 && major.y.abs() < 1e-9, "{c:?} {major:?}");
    let DxfShape::Ellipse { ratio, t0, t1, .. } = &e.1 else { panic!("{e:?}") };
    assert!((*ratio - 8.0 / 15.0).abs() < 1e-9 && *t0 == 0.0 && (*t1 - TAU).abs() < 1e-9);
    // Our reader gets the same ellipse back, and the same plate: 6000 mm² less π·15·8.
    let read = solidcraft_io::read_dxf(&dxf).unwrap();
    assert!(read.iter().any(|g| matches!(g, solidcraft_io::Geom2::Ellipse { c, major, minor }
        if c.dist(Vec2::new(40.0, 30.0)) < 1e-9 && (major.dist(*c) - 15.0).abs() < 1e-9 && (minor - 8.0).abs() < 1e-9)));
    let areas = reimported_areas(&dxf);
    assert!(areas.len() == 2 && (areas[0] - (6000.0 - PI * 120.0)).abs() < 1e-6 && (areas[1] - PI * 120.0).abs() < 1e-6, "{areas:?}");
}

#[test]
fn a_spline_cut_out_is_the_splines_it_was() {
    let points = json!([[20, 15], [40, 45], [65, 40], [85, 20]]);
    let mut s = plate_with(&[("sketch.spline.fit_point", json!({"points": points})), ("sketch.line", json!({"points": [[85, 20], [20, 15]]}))]);
    let dxf = export(&mut s, json!({}));
    let es = entities(&dxf);
    // The cut-out's segments of the flat pattern, one entity each: its cubic pieces are SPLINEs
    // of degree 3 over the same four control points, its line a LINE.
    let hole: Vec<Seg2> = loops(&s).get(1).map(|l| l.segs.clone()).unwrap_or_default();
    let cubics: Vec<[Vec2; 4]> =
        hole.iter().filter_map(|g| if let Seg2::Cubic { p0, p1, p2, p3 } = g { Some([*p0, *p1, *p2, *p3]) } else { None }).collect();
    assert!(!cubics.is_empty() && cubics.len() + 1 == hole.len(), "{hole:?}");
    assert_eq!((count(&es, "LINE"), count(&es, "SPLINE"), es.len()), (5, cubics.len(), 5 + cubics.len()));
    for (spline, want) in es.iter().filter(|e| e.0 == "SPLINE").zip(&cubics) {
        let (degree, knots, ctrl, weights) = self::spline(spline);
        assert_eq!((degree, knots.len(), ctrl.len(), weights), (3, 8, 4, None));
        assert_eq!(knots, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert!(want.iter().zip(ctrl).all(|(p, q)| (q.x - p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9), "{ctrl:?} {want:?}");
    }
    // The same plate comes back.
    let areas = reimported_areas(&dxf);
    let plate = s.model.state().surface_sheets[0].shown().regions[0].area();
    assert!((areas[0] - plate).abs() < 1e-6, "{areas:?} {plate}");
}

#[test]
fn a_g4_blend_cut_out_is_one_spline_of_degree_nine_and_closes() {
    // Three sides of a 20 × 20 square, closed on the right by a G4 blend from (40, 20) to (40, 40):
    // one Bézier of degree 9 over ten control points (solidcraft#5269).
    let mut s = plate_with(&[]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    let mut line =
        |a: [i32; 2], b: [i32; 2]| run(&mut s, "sketch.line", json!({"points": [a, b]}))["curves"][0].as_str().unwrap_or_default().to_string();
    let (bottom, top) = (line([20, 20], [40, 20]), line([40, 40], [20, 40]));
    line([20, 40], [20, 20]);
    run(&mut s, "sketch.blend_curve", json!({"a": format!("{bottom}.end"), "b": format!("{top}.start"), "continuity": "g4"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    let hole: Vec<Seg2> = loops(&s).get(1).map(|l| l.segs.clone()).unwrap_or_default();
    let blend: Vec<Vec2> = hole.iter().find_map(|g| if let Seg2::Bezier { n: 9, p } = g { Some(p[..10].to_vec()) } else { None }).unwrap_or_default();
    assert_eq!((blend.len(), hole.len()), (10, 4), "{hole:?}");

    // One SPLINE of degree 9 with all ten control points: its ends are the blend's own.
    let dxf = export(&mut s, json!({}));
    let es = entities(&dxf);
    assert_eq!((count(&es, "LINE"), count(&es, "SPLINE"), es.len()), (7, 1, 8));
    let spline = es.iter().find(|e| e.0 == "SPLINE").unwrap();
    let (degree, knots, ctrl, weights) = self::spline(spline);
    assert_eq!((degree, knots.len(), ctrl.len(), weights), (9, 20, 10, None));
    assert!(ctrl.len() == 10 && ctrl.iter().zip(&blend).all(|(a, b)| a.dist(*b) < 1e-9), "{ctrl:?} {blend:?}");
    let ends = [ctrl[0], ctrl[9]];
    assert!(ends.contains(&Vec2::new(40.0, 20.0)) && ends.contains(&Vec2::new(40.0, 40.0)), "{ends:?}");

    // The cut-out closes, so the same plate and the same cut-out come back.
    let areas = reimported_areas(&dxf);
    let plate = s.model.state().surface_sheets[0].shown().regions[0].area();
    assert!(areas.len() == 2 && (areas[0] - plate).abs() < 1e-6 && (areas[1] - (6000.0 - plate)).abs() < 1e-6, "{areas:?} {plate}");
}

#[test]
fn text_is_splines_and_lines_not_chords() {
    let mut s = plate_with(&[("sketch.text", json!({"text": "AB", "at": [30, 20], "height": 12}))]);
    let dxf = export(&mut s, json!({}));
    let es = entities(&dxf);
    // One entity for each segment of the flat pattern: a straight one a LINE, a glyph's
    // quadratic and cubic curves SPLINEs of degree 2 and 3.
    let segs: Vec<Seg2> = loops(&s).iter().flat_map(|l| l.segs.clone()).collect();
    let n = |f: &dyn Fn(&Seg2) -> bool| segs.iter().filter(|g| f(g)).count();
    let (lines, quadratics, cubics) = (
        n(&|g| matches!(g, Seg2::Line { .. })),
        n(&|g| matches!(g, Seg2::Conic { w, .. } if (*w - 1.0).abs() < 1e-12)),
        n(&|g| matches!(g, Seg2::Cubic { .. })),
    );
    assert_eq!(lines + quadratics + cubics, segs.len(), "only lines and Béziers");
    assert_eq!((count(&es, "LINE"), count(&es, "SPLINE"), es.len()), (lines, quadratics + cubics, segs.len()));
    let degree = |d: u8| es.iter().filter(|e| e.0 == "SPLINE" && spline_degree(e) == d).count();
    assert_eq!((degree(2), degree(3)), (quadratics, cubics));
    // The plate with the letters cut out comes back from the file with its area (the largest region; the islands inside the
    // letters come in no fixed order).
    let areas = reimported_areas(&dxf);
    let plate = s.model.state().surface_sheets[0].shown().regions.iter().map(|r| r.area()).fold(0.0, f64::max);
    assert!((areas[0] - plate).abs() < 1e-3, "{areas:?} {plate}");
}

#[test]
fn arcs_option_writes_only_lines_and_tangent_arcs_within_a_thousandth() {
    let mut s = plate_with(&[("sketch.ellipse", json!({"center": [40, 30], "major": [55, 30], "minor_radius": 8}))]);
    let dxf = export(&mut s, json!({"curves": "arcs"}));
    let es = entities(&dxf);
    assert!(es.iter().all(|e| e.0 == "LINE" || e.0 == "ARC"), "{:?}", es.iter().map(|e| &e.0).collect::<Vec<_>>());
    let arcs: Vec<(Vec2, f64, [Vec2; 2], Vec<Vec2>)> = es
        .iter()
        .filter(|e| e.0 == "ARC")
        .map(|e| {
            let DxfShape::Arc { c, r, a0, a1 } = e.1 else { panic!("{e:?}") };
            let (a0, a1) = (a0.to_radians(), a1.to_radians());
            let sweep = (a1 - a0).rem_euclid(TAU);
            let samples = (0..=20).map(|k| c + Vec2::from_angle(a0 + sweep * f64::from(k) / 20.0) * r).collect::<Vec<Vec2>>();
            (c, r, [c + Vec2::from_angle(a0) * r, c + Vec2::from_angle(a1) * r], samples)
        })
        .collect();
    // Far fewer than the 336 chords of 0.001 mm.
    assert!(arcs.len() >= 8 && arcs.len() < 100, "{} arcs", arcs.len());
    // Distance to the ellipse ((x − 40)/15)² + ((y − 30)/8)² = 1, to first order |f| / |∇f|.
    let off = |p: Vec2| {
        let (x, y) = (p.x - 40.0, p.y - 30.0);
        let f = (x / 15.0).det_powi(2) + (y / 8.0).det_powi(2) - 1.0;
        f.abs() / Vec2::new(2.0 * x / 225.0, 2.0 * y / 64.0).len()
    };
    // (The joint of a biarc's two arcs lies within the tolerance of the curve, not on it.)
    for (_, _, ends, samples) in &arcs {
        let offs: Vec<f64> = samples.iter().map(|p| off(*p)).collect();
        assert!(offs.iter().all(|d| *d <= 1e-3 + 1e-6), "{ends:?}: {offs:?}");
    }
    // Tangent: at each joint the radii of the two arcs lie on one line.
    for (i, (c, r, ends, _)) in arcs.iter().enumerate() {
        for end in ends {
            let others: Vec<_> = arcs.iter().enumerate().filter(|(j, (_, _, e, _))| *j != i && e.iter().any(|q| q.dist(*end) < 1e-6)).collect();
            assert_eq!(others.len(), 1, "joint {end:?}");
            let (_, (c2, r2, _, _)) = others[0];
            assert!((*end - *c).cross(*end - *c2).abs() < 1e-6 * r * r2, "arcs are not tangent at {end:?}");
        }
    }
    // The plate, read back, is the exact one within the perimeter times 0.001 mm.
    let areas = reimported_areas(&dxf);
    assert!((areas[0] - (6000.0 - PI * 120.0)).abs() < 0.1, "{areas:?}");
}

#[test]
fn arcs_option_has_no_splines_for_text_and_the_curves_value_is_checked() {
    let mut s = plate_with(&[("sketch.text", json!({"text": "AB", "at": [30, 20], "height": 12}))]);
    let es = entities(&export(&mut s, json!({"curves": "ARCS"})));
    assert!(es.iter().all(|e| e.0 == "LINE" || e.0 == "ARC") && count(&es, "ARC") > 0);
    let exact = entities(&export(&mut s, json!({"curves": "exact"})));
    assert!(count(&exact, "SPLINE") > 0 && count(&exact, "ARC") == 0);
    assert!(s.execute("sheet.export_dxf", &json!({"curves": "chords"})).is_err());
}

#[test]
fn bend_lines_and_layers_are_still_there() {
    let mut s = plate_with(&[("sketch.ellipse", json!({"center": [40, 30], "major": [55, 30], "minor_radius": 8}))]);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20}));
    let out = run(&mut s, "sheet.export_dxf", json!({}));
    let es = entities(out["dxf"].as_str().unwrap_or_default());
    let on = |layer: &str| es.iter().filter(|e| e.2 == layer).count();
    assert_eq!(on("BEND_UP") + on("BEND_DOWN"), out["bends"].as_u64().unwrap_or(0) as usize);
    // The ellipse is a cut-out, on CUT; the outline is the plate's.
    assert!(on("BEND_UP") + on("BEND_DOWN") > 0 && count(&es, "ELLIPSE") == 1 && on("CUT") == 1);
    assert_eq!(on("OUTLINE") + on("CUT"), es.len() - on("BEND_UP") - on("BEND_DOWN"));
}

/// The layer declared in the owning file.
fn layer_of(e: &Entity) -> String {
    e.2.clone()
}

/// Compare actual geometry, lineweight and retained text metadata, excluding
/// only the owning layer identity and transport handles.
fn on_layer(es: &[Entity], layer: &str) -> Vec<(DxfShape, Option<DxfEntityWeight>, Option<TestTextSource>)> {
    es.iter().filter(|e| e.2 == layer).map(|e| (e.1.clone(), e.3, e.4.clone())).collect()
}

/// The actual owned layer table: name → (colour, linetype).
fn layer_table(dxf: &str) -> std::collections::BTreeMap<String, (i64, String)> {
    let file = solidcraft_io::read_dxf_file(dxf).unwrap();
    file.layers()
        .iter()
        .map(|layer| {
            let line = match layer.linetype() {
                solidcraft_io::DxfLinetype::Continuous => "Continuous",
                solidcraft_io::DxfLinetype::Dashed => "DASHED",
                solidcraft_io::DxfLinetype::Hidden => "HIDDEN",
            };
            (layer.name().to_string(), (i64::from(layer.color()), line.to_string()))
        })
        .collect()
}

fn vec2(v: &Value) -> Vec2 {
    Vec2::new(v[0].as_f64().unwrap_or(f64::NAN), v[1].as_f64().unwrap_or(f64::NAN))
}

#[test]
fn the_flat_pattern_is_on_layers_by_role_and_inner_contours_come_first() {
    let mut s = tray_with(&marks());
    let out = run(&mut s, "sheet.export_dxf", json!({}));
    let dxf = out["dxf"].as_str().unwrap_or_default();
    let es = entities(dxf);
    let on = |layer: &str| es.iter().filter(|e| layer_of(e) == layer).collect::<Vec<_>>();
    // OUTLINE: the tray's outer contour alone, one entity for each of its segments (lines and arcs).
    let regions = s.model.state().surface_sheets[0].shown().regions;
    let plate =
        regions.iter().max_by(|a, b| a.area().total_cmp(&b.area())).map(|r| r.outer.clone()).unwrap_or(cad_values::Loop2 { segs: Vec::new() });
    assert_eq!(
        on("OUTLINE").len(),
        solidcraft_io::path_shapes(solidcraft_io::DxfPath::Closed(&plate), solidcraft_io::DxfPathStyle::Exact).unwrap().len(),
    );
    assert!(on("OUTLINE").iter().all(|e| e.0 == "LINE" || e.0 == "ARC"), "{:?}", on("OUTLINE").iter().map(|e| &e.0).collect::<Vec<_>>());
    // CUT: what is cut out inside it that is no text: the Ø5 hole as one CIRCLE, the slot's four lines.
    let cut = on("CUT");
    assert_eq!((count_of(&cut, "CIRCLE"), count_of(&cut, "LINE"), cut.len()), (1, 4, 5), "{:?}", cut.iter().map(|e| &e.0).collect::<Vec<_>>());
    // TEXT: the letters of "AB-12" and the counters of A and B, all within the label's box (5 letters
    // of at most 10 mm from (20, 28)).
    let letters = on("TEXT");
    assert!(letters.len() > 20, "{} letter entities", letters.len());
    for e in &letters {
        let p = first_point(e);
        assert!(p.x > 19.0 && p.x < 80.0 && p.y > 27.0 && p.y < 39.0, "{} at {p:?}", e.0);
    }
    // The bend lines by direction: three walls up, one down.
    assert_eq!((on("BEND_UP").len(), on("BEND_DOWN").len(), out["bends"].as_u64()), (3, 1, Some(4)));
    // Inner contours are written before the outline, so a program that follows the file cuts inside-out.
    let last_inner = es.iter().rposition(|e| matches!(layer_of(e).as_str(), "CUT" | "TEXT"));
    let first_outline = es.iter().position(|e| layer_of(e) == "OUTLINE");
    let (Some(last_inner), Some(first_outline)) = (last_inner, first_outline) else { panic!("{last_inner:?} {first_outline:?}") };
    assert!(last_inner < first_outline, "an inner contour at {last_inner}, the outline from {first_outline}");
    // The layers, with the colours and linetypes the guide gives; nothing else is declared.
    let want = [
        ("0", 7, "Continuous"),
        ("OUTLINE", 7, "Continuous"),
        ("CUT", 4, "Continuous"),
        ("TEXT", 2, "Continuous"),
        ("BEND_UP", 1, "DASHED"),
        ("BEND_DOWN", 5, "DASHED"),
    ];
    assert_eq!(layer_table(dxf), want.map(|(n, c, l)| (n.to_string(), (c, l.to_string()))).into_iter().collect());
}

/// How many entities of `kind` there are among `list`.
fn count_of(list: &[&Entity], kind: &str) -> usize {
    list.iter().filter(|e| e.0 == kind).count()
}

#[test]
fn letters_can_be_etched_instead_of_cut() {
    let mut s = tray_with(&marks());
    let cut = entities(&export(&mut s, json!({})));
    let etched_dxf = export(&mut s, json!({"text": "etch"}));
    let etched = entities(&etched_dxf);
    // The same contours, on ETCH instead of TEXT: nothing of them is cut.
    assert!(!on_layer(&cut, "TEXT").is_empty());
    assert_eq!(on_layer(&etched, "ETCH"), on_layer(&cut, "TEXT"));
    assert!(on_layer(&etched, "TEXT").is_empty());
    // The hole and the slot are no text: they stay where they were, as do the outline and the bends.
    for layer in ["OUTLINE", "CUT", "BEND_UP", "BEND_DOWN"] {
        assert_eq!(on_layer(&etched, layer), on_layer(&cut, layer), "{layer}");
    }
    let layers = layer_table(&etched_dxf);
    assert_eq!(layers.get("ETCH"), Some(&(6, "Continuous".to_string())));
    assert!(!layers.contains_key("TEXT"));
    // `cut` is the default, and a value that is neither is refused.
    assert_eq!(export(&mut s, json!({"text": "cut"})), export(&mut s, json!({})));
    assert!(s.execute("sheet.export_dxf", &json!({"text": "fill"})).is_err());
}

#[test]
fn engraved_text_is_etched_and_other_pockets_keep_their_depth_layer() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [70, 40], "p1": [90, 45]}));
    run(&mut s, "sketch.text", json!({"text": "AB-12", "at": [20, 28], "height": 10}));
    run(&mut s, "sketch.finish", json!({}));
    // Part way through the sheet: pockets, 1 mm deep from the bottom.
    run(&mut s, "solid.extrude", json!({"sketch": "Marks", "distance": 1, "operation": "cut"}));
    let dxf = export(&mut s, json!({}));
    let es = entities(&dxf);
    // The rectangle is a pocket of the depth its layer names; the letters are a marking, on ETCH.
    let pocket = "POCKET_BOTTOM_Z0.000000_TO_1.000000_MM";
    let on = |layer: &str| es.iter().filter(|e| layer_of(e) == layer).collect::<Vec<_>>();
    assert_eq!((count_of(&on(pocket), "LINE"), on(pocket).len()), (4, 4));
    let letters = on("ETCH");
    assert!(letters.len() > 20, "{} letter entities", letters.len());
    for e in &letters {
        let p = first_point(e);
        assert!(p.x > 19.0 && p.x < 80.0 && p.y > 27.0 && p.y < 39.0, "{} at {p:?}", e.0);
    }
    let layers = layer_table(&dxf);
    assert!(layers.contains_key(pocket) && layers.contains_key("ETCH") && !layers.contains_key("TEXT"), "{layers:?}");
    // `text` is about letters cut through: it changes nothing here.
    assert_eq!(on_layer(&entities(&export(&mut s, json!({"text": "etch"}))), "ETCH"), on_layer(&es, "ETCH"));
}

#[test]
fn a_bend_note_sits_beside_each_bend_line_when_asked_for() {
    let mut s = tray_with(&[]);
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let bends = flat["bends"].as_array().cloned().unwrap_or_default();
    assert_eq!(bends.len(), 4);
    // Not unless asked for: a program that follows the file would etch them.
    let plain = export(&mut s, json!({}));
    assert!(entities(&plain).iter().all(|e| e.0 != "TEXT") && !layer_table(&plain).contains_key("BEND_NOTES"));
    let dxf = export(&mut s, json!({"bend_notes": true}));
    let notes: Vec<Entity> = entities(&dxf).into_iter().filter(|e| e.0 == "TEXT").collect();
    assert_eq!(notes.len(), 4);
    assert!(notes.iter().all(|e| layer_of(e) == "BEND_NOTES"));
    assert_eq!(layer_table(&dxf).get("BEND_NOTES"), Some(&(8, "Continuous".to_string())));
    for b in &bends {
        // The walls bend by 90° round an inner radius of 1 mm: "B1 UP 90° R1" (`%%d` is the degree sign).
        let up = b["direction"] == "up";
        let text = format!("B{} {} 90%%d R1", b["bend"].as_u64().unwrap_or(0), if up { "UP" } else { "DOWN" });
        let Some(note) = notes.iter().find(|e| encoded_text(e) == text) else {
            panic!("no note `{text}` among {:?}", notes.iter().map(encoded_text).collect::<Vec<_>>())
        };
        // Centred (72 = 1), 3 mm high, parallel to the line: along x it reads left to right, along y upwards.
        let (start, end) = (vec2(&b["start"]), vec2(&b["end"]));
        let angle = if (end - start).x.abs() > (end - start).y.abs() { 0.0 } else { 90.0 };
        assert!(note_layout(note).0 == 3.0 && (note_layout(note).1 - angle).abs() < 1e-9, "{note:?}");
        // On the left of the way it reads, half its height from the middle of the line.
        let off = second_point(note) - (start + end) * 0.5;
        assert!(off.dist(Vec2::from_angle(angle.to_radians()).perp() * 1.5) < 1e-9, "{text}: {off:?}");
    }
    // The height is the caller's.
    let tall = entities(&export(&mut s, json!({"bend_notes": true, "note_height": 5})));
    let note = tall.iter().find(|e| e.0 == "TEXT");
    assert!(note.is_some_and(|e| note_layout(e).0 == 5.0));
}

/// The value of a header variable.
fn header_var(dxf: &str, var: &str) -> String {
    let lines: Vec<&str> = dxf.lines().collect();
    let pairs: Vec<(i32, &str)> = lines.chunks(2).filter_map(|c| Some((c.first()?.trim().parse().ok()?, c.get(1)?.trim()))).collect();
    pairs[pairs.iter().position(|(c, v)| *c == 9 && *v == var).unwrap_or_default() + 1].1.to_string()
}

/// The drawing's units: `mm` (the default) is unchanged, and `inches` writes every coordinate,
/// the extents, the DASHED pattern, the bend-note radii and the pocket layers in inches.
/// The lengths a shape holds, in a stable order, so two drawings of the same part compare by
/// geometry: the reader brings both back to millimetres, and the inch file's 1e-9 inch grid
/// stays within 3e-8 mm of the millimetre one.
fn lengths(s: &DxfShape) -> Vec<f64> {
    let mut out = Vec::new();
    let pt = |p: Vec2, o: &mut Vec<f64>| {
        o.push(p.x);
        o.push(p.y);
    };
    match s {
        DxfShape::Insert { at, scale, column_spacing, row_spacing, .. } => {
            pt(*at, &mut out);
            pt(*scale, &mut out);
            out.extend([*column_spacing, *row_spacing]);
        }
        DxfShape::SourceEllipse { c, major, major_radius, .. } => {
            pt(*c, &mut out);
            pt(*major, &mut out);
            out.push(*major_radius);
        }
        DxfShape::SourceSpline { ctrl, fit, .. } => {
            for p in ctrl {
                pt(*p, &mut out);
            }
            for p in fit {
                pt(*p, &mut out);
            }
        }
        DxfShape::SourcePolyline { vertices, .. } => {
            for v in vertices {
                pt(v.at, &mut out);
            }
        }
        DxfShape::SourceOmitted { .. } => {}
        DxfShape::Point(p) => pt(*p, &mut out),
        DxfShape::Line(a, b) => {
            pt(*a, &mut out);
            pt(*b, &mut out);
        }
        DxfShape::Polyline { points } => {
            for p in points {
                pt(*p, &mut out);
            }
        }
        DxfShape::LwPolyline { verts, .. } => {
            for (p, _) in verts {
                pt(*p, &mut out);
            }
        }
        DxfShape::BulgedPolyline { vertices, .. } => {
            for v in vertices {
                pt(v.at, &mut out);
            }
        }
        DxfShape::Circle { c, r } | DxfShape::Arc { c, r, .. } => {
            pt(*c, &mut out);
            out.push(*r);
        }
        DxfShape::Ellipse { c, major, .. } => {
            pt(*c, &mut out);
            pt(*major, &mut out);
        }
        DxfShape::Spline { ctrl, .. } => {
            for p in ctrl {
                pt(*p, &mut out);
            }
        }
        DxfShape::Text { at, height, .. } | DxfShape::AlignedText { at, height, .. } => {
            pt(*at, &mut out);
            out.push(*height);
        }
    }
    out
}

#[test]
fn the_drawing_writes_its_coordinates_in_the_units_it_is_asked_for() {
    let mut s = tray_with(&[]);
    let mm = export(&mut s, json!({}));
    assert_eq!(export(&mut s, json!({"units": "mm"})), mm);
    assert_eq!((header_var(&mm, "$INSUNITS"), header_var(&mm, "$MEASUREMENT")), ("4".to_string(), "1".to_string()));
    let inches = export(&mut s, json!({"units": "inches"}));
    assert_eq!((header_var(&inches, "$INSUNITS"), header_var(&inches, "$MEASUREMENT")), ("1".to_string(), "0".to_string()));
    assert!(s.execute("sheet.export_dxf", &json!({"units": "feet"})).is_err());
    // The same entities in the same order: the inch file's lengths, read back in millimetres,
    // are the millimetre file's to the grid.
    let (mm_es, in_es) = (entities(&mm), entities(&inches));
    assert_eq!(mm_es.len(), in_es.len());
    for (m, i) in mm_es.iter().zip(&in_es) {
        assert_eq!(m.0, i.0, "the files must hold the same entities in the same order");
        assert_eq!(m.2, i.2, "{}", m.0);
        let (want, got) = (lengths(&m.1), lengths(&i.1));
        assert_eq!(want.len(), got.len(), "{}", m.0);
        assert!(want.iter().zip(&got).all(|(a, b)| (a - b).abs() < 3e-8), "{}: {want:?} vs {got:?}", m.0);
    }
    // The file's DASHED pattern is half and quarter inches.
    let types: Vec<(i32, &str)> =
        inches.lines().collect::<Vec<_>>().chunks(2).filter_map(|c| Some((c.first()?.trim().parse().ok()?, c.get(1)?.trim()))).collect();
    let at = types.iter().position(|(c, v)| *c == 2 && *v == "DASHED").unwrap();
    let pattern: Vec<f64> = types[at..].iter().take_while(|(c, _)| *c != 0).filter(|(c, _)| *c == 49).map(|(_, v)| v.parse().unwrap()).collect();
    assert_eq!(pattern, vec![0.5, -0.25]);
    // The bend notes read their radii in inches too: 1 mm is 0.0394 of them.
    let mut notes = |params: Value| -> Vec<String> {
        entities(&export(&mut s, params))
            .iter()
            .filter(|e| e.0 == "TEXT")
            .map(|e| {
                let DxfShape::Text { text, .. } = &e.1 else { panic!("{e:?}") };
                text.clone()
            })
            .collect()
    };
    let plain_notes = notes(json!({"bend_notes": true}));
    let inch_notes = notes(json!({"bend_notes": true, "units": "inches"}));
    assert_eq!(inch_notes.len(), plain_notes.len());
    for (plain, inch) in plain_notes.iter().zip(&inch_notes) {
        let text = plain.replacen("R1", "R0.0394", 1);
        assert_eq!(inch.as_str(), text.as_str(), "{plain} -> {inch}");
    }
    // A pocket layer names its depth in the drawing's units.
    let mut s = plate_with(&[]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [70, 40], "p1": [90, 45]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Marks", "distance": 1, "operation": "cut"}));
    let dxf = export(&mut s, json!({"units": "inches"}));
    assert!(dxf.contains("POCKET_BOTTOM_Z0.000000_TO_0.039370_IN"), "1 mm deep, in inches");
}

#[test]
fn a_bend_note_gives_the_included_angle_when_the_rule_reads_it_so() {
    // The included angle is 180° less the bend angle: 122° for a 58° bend, 90° for a 90° one.
    for (deg, included) in [(58.0, 122.0), (90.0, 90.0)] {
        let mut plain = Vec::new();
        for display in ["bend", "included"] {
            let mut s = sheet_of_2mm();
            run(&mut s, "sheet.manage_rules", json!({"name": "Sheet2", "angle_display": display}));
            let mut s = plate_in(s, &[]);
            run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": format!("{deg} deg")}));
            let dxf = export(&mut s, json!({"bend_notes": true}));
            let notes: Vec<String> = entities(&dxf).iter().filter(|e| e.0 == "TEXT").map(encoded_text).collect();
            let shown = if display == "included" { included } else { deg };
            assert_eq!(notes, [format!("B1 UP {shown}%%d R1")], "{deg}° under {display}");
            plain.push(export(&mut s, json!({})));
        }
        // Without notes the setting changes nothing in the file.
        assert_eq!(plain.first(), plain.get(1), "{deg}°");
    }
}

/// `markings: false` leaves the letter contours and the bend notes out; the outline, the cut-outs
/// and the bends stay, and a letter's pocket is no longer etched.
#[test]
fn the_markings_option_leaves_the_letters_and_the_notes_out() {
    let mut s = tray_with(&marks());
    let plain = entities(&export(&mut s, json!({})));
    assert!(plain.iter().any(|e| layer_of(e) == "TEXT"), "the default export has the letters");
    // The letters and their counters are gone, as are the notes when asked for together.
    let bare = export(&mut s, json!({"markings": false}));
    let es = entities(&bare);
    assert!(
        !es.iter().any(|e| layer_of(e) == "TEXT" || layer_of(e) == "ETCH"),
        "{:?}",
        es.iter().filter(|e| layer_of(e) == "TEXT" || layer_of(e) == "ETCH").map(|e| (e.0.clone(), layer_of(e))).collect::<Vec<_>>()
    );
    assert!(es.iter().any(|e| layer_of(e) == "OUTLINE") && es.iter().any(|e| layer_of(e) == "BEND_UP"));
    assert!(entities(&export(&mut s, json!({"markings": false, "bend_notes": true}))).iter().all(|e| e.0 != "TEXT"));
    // The hole and the slot are no letters: they stay on CUT.
    let cut = es.iter().filter(|e| layer_of(e) == "CUT").collect::<Vec<_>>();
    assert_eq!((count_of(&cut, "CIRCLE"), count_of(&cut, "LINE")), (1, 4), "{cut:?}");
    assert_eq!(export(&mut s, json!({"markings": true})), export(&mut s, json!({})));
    assert!(s.execute("sheet.export_dxf", &json!({"markings": "no"})).is_err());
    // A pocket that is letters (a shallow text cut) is a marking and goes with them.
    let mut p = Session::default();
    run(&mut p, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut p, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut p, "sketch.finish", json!({}));
    run(&mut p, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut p, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut p, "sketch.text", json!({"text": "AB", "at": [40, 28], "height": 8}));
    run(&mut p, "sketch.finish", json!({}));
    run(&mut p, "solid.extrude", json!({"sketch": "Marks", "distance": 1, "operation": "cut"}));
    assert!(export(&mut p, json!({})).contains("ETCH"));
    assert!(!export(&mut p, json!({"markings": false})).contains("ETCH"));
}

/// A body whose base flange names its rule keeps that rule's notes whichever rule is active when
/// the DXF is written, and a bend down reads its included angle the same way.
#[test]
fn a_bend_note_follows_the_bodys_own_rule_and_bends_down_too() {
    let mut s = sheet_of_2mm();
    run(&mut s, "sheet.manage_rules", json!({"name": "Sheet2", "angle_display": "included"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "rule": "Sheet2"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": "58 deg", "flip": true}));
    let notes = |s: &mut Session| -> Vec<String> {
        entities(&export(s, json!({"bend_notes": true}))).iter().filter(|e| e.0 == "TEXT").map(encoded_text).collect()
    };
    assert_eq!(notes(&mut s), ["B1 DOWN 122%%d R1"]);
    run(&mut s, "sheet.manage_rules", json!({"name": "Other", "thickness": "2 mm", "angle_display": "bend", "active": true}));
    assert_eq!(notes(&mut s), ["B1 DOWN 122%%d R1"], "another active rule does not change this body's notes");
}

/// Two sheet bodies: a lid and, 200 mm away, a side wall with one bend.
fn lid_and_wall() -> Session {
    let mut s = Session::default();
    for (sketch, p0, p1, body) in [("Lid", [0, 0], [100, 60], "Lid"), ("Wall", [200, 0], [250, 40], "Side Wall")] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": sketch, "body_name": body}));
    }
    run(&mut s, "sheet.flange", json!({"edges": [[225, 0, 2.5]], "height": 15, "body": "Side Wall"}));
    s
}

#[test]
fn each_sheet_body_can_have_a_file_of_its_own() {
    let mut s = lid_and_wall();
    let r = run(&mut s, "sheet.export_dxf", json!({"per_body": true}));
    let files = r["files"].as_array().cloned().unwrap_or_default();
    assert_eq!(files.iter().map(|f| f["body"].as_str().unwrap_or_default()).collect::<Vec<_>>(), ["Lid", "Side Wall"]);
    assert_eq!(files.iter().map(|f| f["bends"].as_u64()).collect::<Vec<_>>(), [Some(0), Some(1)]);
    // Each is the file `body` asks for: the lid's has no bend line, the wall's has its one.
    for f in &files {
        let single = export(&mut s, json!({"body": f["body"]}));
        assert_eq!(f["dxf"].as_str(), Some(single.as_str()), "{}", f["body"]);
    }
    let bend_lines = |f: &Value| entities(f["dxf"].as_str().unwrap_or_default()).iter().filter(|e| layer_of(e) == "BEND_UP").count();
    assert_eq!((bend_lines(&files[0]), bend_lines(&files[1])), (0, 1));
    // With a path, each body is written to a file named after it, beside the path, and no text comes back.
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-dxf-per-body-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    let path = dir.join("panel.dxf").to_string_lossy().to_string();
    let r = run(&mut s, "sheet.export_dxf", json!({"per_body": true, "path": path}));
    let written = r["files"].as_array().cloned().unwrap_or_default();
    let names: Vec<_> = written
        .iter()
        .map(|f| std::path::Path::new(f["path"].as_str().unwrap_or_default()).file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();
    assert_eq!(names, [Some("panel-Lid.dxf".to_string()), Some("panel-Side Wall.dxf".to_string())]);
    for (f, written) in files.iter().zip(&written) {
        assert!(written.get("dxf").is_none());
        let on_disk = std::fs::read_to_string(written["path"].as_str().unwrap_or_default()).unwrap_or_default();
        assert_eq!(f["dxf"].as_str(), Some(on_disk.as_str()));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_export_options_are_refused_not_ignored() {
    let mut s = tray_with(&[]);
    for p in [
        json!({"text": "fill"}),
        json!({"text": 1}),
        json!({"bend_notes": "yes"}),
        json!({"bend_notes": 1}),
        json!({"note_height": 0}),
        json!({"note_height": -3}),
        json!({"note_height": 1e9}),
        json!({"note_height": "tall"}),
        json!({"per_body": "yes"}),
        json!({"per_body": true, "body": "Body1"}),
    ] {
        assert!(s.execute("sheet.export_dxf", &p).is_err(), "{p}");
    }
    // Nothing was left half done.
    assert!(s.execute("sheet.export_dxf", &json!({})).is_ok());
}

#[test]
fn the_file_of_a_body_is_named_after_it_and_no_two_share_a_name() {
    // (Windows writes the separator it adds as `\`.)
    let names = |path: &str, bodies: &[&str]| -> Vec<String> {
        super::body_paths(path, &bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.replace('\\', "/"))
            .collect()
    };
    assert_eq!(names("out/panel.dxf", &["Lid", "Side Wall"]), ["out/panel-Lid.dxf", "out/panel-Side Wall.dxf"]);
    // The extension is the path's, and .dxf when it has none.
    assert_eq!(names("out/panel", &["Lid"]), ["out/panel-Lid.dxf"]);
    assert_eq!(names("panel.DXF", &["Lid"]), ["panel-Lid.DXF"]);
    // What a file name cannot hold becomes `_`; a name that is nothing but that stays a name.
    assert_eq!(names("p.dxf", &["a/b:c", "  ", "wall."]), ["p-a_b_c.dxf", "p-body.dxf", "p-wall.dxf"]);
    // Two bodies that would share a file (in any case) get a number.
    assert_eq!(names("p.dxf", &["Lid", "lid", "LID", "Lid_2"]), ["p-Lid.dxf", "p-lid_2.dxf", "p-LID_3.dxf", "p-Lid_2_2.dxf"]);
}

/// Two bodies whose names are one name on a disk that ignores case and Unicode form (macOS,
/// Windows) must not be given one file: the second export would replace the first. A body name
/// longer than a file name may be is cut, not left to fail the write after earlier bodies' files
/// were made.
#[test]
fn per_body_file_names_are_distinct_on_a_disk_that_folds_unicode_and_fit_a_file_name() {
    let names = |bodies: &[&str]| -> Vec<String> {
        super::body_paths("p.dxf", &bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|p| std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
            .collect()
    };
    // `É` as one character, then as `E` with a combining accent: one file name on macOS.
    let files = names(&["\u{c9}tag\u{e8}re", "E\u{301}tage\u{300}re", "\u{e9}TAG\u{c8}RE"]);
    let keys: std::collections::HashSet<String> = files.iter().map(|f| solidcraft_io::vfs::name_key(f)).collect();
    assert_eq!(keys.len(), 3, "{files:?}");
    assert_eq!(files[0], "p-\u{c9}tag\u{e8}re.dxf", "the first keeps its name");
    // A 300-byte body name gives a file name a disk accepts, and two such names stay apart.
    let long = "b".repeat(300);
    let files = names(&[&long, &long.to_uppercase()]);
    assert!(files.iter().all(|f| f.len() <= 255), "{:?}", files.iter().map(String::len).collect::<Vec<_>>());
    assert_ne!(files[0].to_lowercase(), files[1].to_lowercase());
    let wide = "\u{5757}".repeat(100);
    assert!(names(&[&wide])[0].len() <= 255);
    // A name whose whole file name fits is kept, however long the body's part is.
    let fits = "b".repeat(249);
    assert_eq!(names(&[&fits]), [format!("p-{fits}.dxf")]);
    // The path's own name and the number count too: a 200-byte stem leaves 50 bytes.
    let of = |stem: usize, bodies: &[&str]| {
        super::body_paths(&format!("{}.dxf", "s".repeat(stem)), &bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>())
    };
    let body = "b".repeat(101);
    let files = of(200, &["A", &body, &body]).unwrap_or_default();
    assert_eq!(files.iter().map(String::len).collect::<Vec<_>>(), [206, 255, 255], "{files:?}");
    assert_ne!(files[1], files[2]);
    // A path name with no room left for a body's name is refused.
    assert!(of(249, &["A"]).is_some());
    assert!(of(250, &["A"]).is_none());
    assert!(of(249, &["A", "a"]).is_none(), "no room for `_2`");
}

/// The refusal comes before the first file is written.
#[test]
fn a_path_too_long_for_the_bodies_names_writes_no_file() {
    let mut s = lid_and_wall();
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-dxf-long-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    // 250 bytes of stem and `-.dxf` leave no byte for a body's name.
    let path = dir.join(format!("{}.dxf", "s".repeat(250))).to_string_lossy().to_string();
    let refused = s.execute("sheet.export_dxf", &json!({"per_body": true, "path": path})).map(|_| ()).map_err(|e| e.to_string());
    assert!(refused.as_ref().is_err_and(|e| e.contains("too long")), "{refused:?}");
    assert_eq!(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(99), 0);
    // With room for part of each name, every file is written, not the first one only.
    let path = dir.join(format!("{}.dxf", "s".repeat(245))).to_string_lossy().to_string();
    let r = s.execute("sheet.export_dxf", &json!({"per_body": true, "path": path})).map_err(|e| e.to_string());
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A per-body export that stops part way says which files it had written by then, so nobody
/// takes the first body's new file for the whole set (the OBJ, URDF, MJCF and SDF exports say it too).
#[test]
fn a_per_body_export_that_fails_part_way_names_the_files_already_written() {
    let mut s = lid_and_wall();
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-dxf-partial-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    // A folder where the second body's file goes: that write fails after the first has landed.
    std::fs::create_dir_all(dir.join("panel-Side Wall.dxf")).unwrap_or_default();
    let path = dir.join("panel.dxf").to_string_lossy().to_string();
    let refused = s.execute("sheet.export_dxf", &json!({"per_body": true, "path": path})).map(|_| ()).map_err(|e| e.to_string());
    let first = dir.join("panel-Lid.dxf").to_string_lossy().to_string();
    assert!(std::path::Path::new(&first).is_file(), "the first file was written");
    let message = refused.err().unwrap_or_default();
    assert!(message.contains("Side Wall"), "names the file that failed: {message}");
    assert!(message.contains(&format!("written before it: {first}")), "names the file already written: {message}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #4314: a cutter that cuts every line gets a file without the bend lines, or with everything
/// on layer 0. The default keeps the role layers and the dashed bend lines.
#[test]
fn bend_lines_can_be_left_out_and_everything_put_on_layer_0() {
    let mut s = tray_with(&marks());
    let layer = layer_of;
    let default = entities(&export(&mut s, json!({})));
    let bends = |es: &[Entity]| es.iter().filter(|e| matches!(layer(e).as_str(), "BEND_UP" | "BEND_DOWN")).count();
    assert_eq!(bends(&default), 4, "the tray's four bends");
    let without = entities(&export(&mut s, json!({"bend_lines": false})));
    assert_eq!(bends(&without), 0);
    assert_eq!(without.len(), default.len() - 4, "only the bend lines go");
    let single = entities(&export(&mut s, json!({"layers": "single"})));
    assert_eq!(single.len(), default.len());
    assert!(single.iter().all(|e| layer(e) == "0"), "{:?}", single.iter().map(layer).collect::<Vec<_>>());
    for bad in [json!({"bend_lines": "no"}), json!({"layers": "one"})] {
        assert!(s.execute("sheet.export_dxf", &bad).is_err(), "{bad}");
    }
}

/// A shop's DXF profile (`docs/formats/dxf-profiles.md`): the outline and the cut-outs on one
/// layer, both bend directions on another with short dashes, the notes renamed, cut letters left
/// out.
fn shop_profile() -> Value {
    json!({
        "format": "solidcraft-dxf-profile",
        "version": 1,
        "name": "Example laser",
        "roles": {
            "outline": {"layer": "CUT", "color": 7},
            "cut": {"layer": "CUT", "color": 7},
            "cut_text": {"on": false},
            "etch": {"layer": "MARK", "color": 2},
            "bend_up": {"layer": "FOLD", "color": 3, "linetype": "hidden"},
            "bend_down": {"layer": "FOLD", "color": 3, "linetype": "hidden"},
            "bend_notes": {"layer": "NOTES", "color": 9},
            "pockets": {"layer": "MILL", "color": 6}
        }
    })
}

/// The layers of a DXF as `layer_table` reads them.
fn layers_are(dxf: &str, want: &[(&str, i64, &str)]) {
    assert_eq!(layer_table(dxf), want.iter().map(|(n, c, l)| (n.to_string(), (*c, l.to_string()))).collect());
}

/// Without a profile the export writes what it always wrote; the neutral profile is those layers
/// written out, and gives the same bytes. A shop's profile changes the layers and nothing else:
/// the same entities in the same order, less the roles it turns off.
#[test]
fn a_dxf_profile_gives_each_role_its_layer_colour_and_linetype() {
    let mut s = tray_with(&marks());
    let standard_dxf = export(&mut s, json!({"bend_notes": true}));
    layers_are(
        &standard_dxf,
        &[
            ("0", 7, "Continuous"),
            ("OUTLINE", 7, "Continuous"),
            ("CUT", 4, "Continuous"),
            ("TEXT", 2, "Continuous"),
            ("BEND_UP", 1, "DASHED"),
            ("BEND_DOWN", 5, "DASHED"),
            ("BEND_NOTES", 8, "Continuous"),
        ],
    );
    let neutral = solidcraft_io::DxfExportProfile::neutral().to_json();
    assert_eq!(export(&mut s, json!({"bend_notes": true, "profile": neutral})), standard_dxf);
    assert_eq!(export(&mut s, json!({"bend_notes": true, "profile": {"format": "solidcraft-dxf-profile"}})), standard_dxf);
    for options in [json!({}), json!({"curves": "arcs", "text": "etch", "bend_lines": false})] {
        let mut with = options.clone();
        with["profile"] = neutral.clone();
        assert_eq!(export(&mut s, with), export(&mut s, options.clone()), "{options}");
    }

    let dxf = export(&mut s, json!({"bend_notes": true, "profile": shop_profile()}));
    layers_are(&dxf, &[("0", 7, "Continuous"), ("CUT", 7, "Continuous"), ("FOLD", 3, "HIDDEN"), ("NOTES", 9, "Continuous")]);
    let (standard, es) = (entities(&standard_dxf), entities(&dxf));
    let kept: Vec<&Entity> = standard.iter().filter(|e| layer_of(e) != "TEXT").collect();
    assert!(kept.len() < standard.len(), "the tray has cut letters");
    assert_eq!(es.len(), kept.len());
    for (written, was) in es.iter().zip(&kept) {
        assert_eq!((&written.0, &written.1, written.3, &written.4), (&was.0, &was.1, was.3, &was.4));
        let layer = match layer_of(was).as_str() {
            "OUTLINE" | "CUT" => "CUT",
            "BEND_UP" | "BEND_DOWN" => "FOLD",
            "BEND_NOTES" => "NOTES",
            other => panic!("{other}"),
        };
        assert_eq!(layer_of(written), layer);
    }
    // The export's own options still hold: a role is written when both they and the profile
    // allow it. No notes unless asked for, no bend lines when they are turned off, and `text`
    // chooses the letters' role, which this profile writes on MARK.
    let plain = export(&mut s, json!({"profile": shop_profile()}));
    layers_are(&plain, &[("0", 7, "Continuous"), ("CUT", 7, "Continuous"), ("FOLD", 3, "HIDDEN")]);
    let no_bends = export(&mut s, json!({"bend_lines": false, "profile": shop_profile()}));
    assert!(entities(&no_bends).iter().all(|e| layer_of(e) == "CUT"));
    let etched = entities(&export(&mut s, json!({"text": "etch", "profile": shop_profile()})));
    assert_eq!(on_layer(&etched, "MARK"), on_layer(&standard, "TEXT"));

    // A profile file is the same profile. Every sheet body's file is written with it.
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-dxf-profile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    let file = dir.join("example-laser.json").to_string_lossy().to_string();
    std::fs::write(&file, shop_profile().to_string()).unwrap_or_default();
    assert_eq!(export(&mut s, json!({"bend_notes": true, "profile": file})), dxf);
    let mut bodies = lid_and_wall();
    let r = run(&mut bodies, "sheet.export_dxf", json!({"per_body": true, "profile": file}));
    let files = r["files"].as_array().cloned().unwrap_or_default();
    assert_eq!(files.len(), 2);
    for f in &files {
        let layers = layer_table(f["dxf"].as_str().unwrap_or_default());
        assert!(layers.contains_key("CUT") && !layers.contains_key("OUTLINE"), "{}: {layers:?}", f["body"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dxf_profile_keeps_a_pockets_depth_in_its_layer_name() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [70, 40], "p1": [90, 45]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Marks", "distance": 1, "operation": "cut"}));
    assert!(layer_table(&export(&mut s, json!({}))).contains_key("POCKET_BOTTOM_Z0.000000_TO_1.000000_MM"));
    // The profile's name stands where POCKET stood; the side and the depth are the pocket's.
    let dxf = export(&mut s, json!({"profile": shop_profile()}));
    layers_are(
        &dxf,
        &[("0", 7, "Continuous"), ("CUT", 7, "Continuous"), ("FOLD", 3, "HIDDEN"), ("MILL_BOTTOM_Z0.000000_TO_1.000000_MM", 6, "Continuous")],
    );
    assert_eq!(on_layer(&entities(&dxf), "MILL_BOTTOM_Z0.000000_TO_1.000000_MM").len(), 4);
}

#[test]
fn a_dxf_profile_that_cannot_be_used_is_refused_and_writes_nothing() {
    let mut s = tray_with(&[]);
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-dxf-profile-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    let out = dir.join("flat.dxf").to_string_lossy().to_string();
    let missing = dir.join("no-such-profile.json").to_string_lossy().to_string();
    let not_a_profile = dir.join("rules.json").to_string_lossy().to_string();
    std::fs::write(&not_a_profile, r#"{"format": "solidcraft-sheet-rules", "rules": []}"#).unwrap_or_default();
    let profile = |roles: Value| json!({"format": "solidcraft-dxf-profile", "roles": roles});
    for (given, why) in [
        (profile(json!({"bend_sideways": {"layer": "FOLD"}})), "role `bend_sideways` is not known; the roles are outline, cut,"),
        (profile(json!({"cut": {"color": 300}})), "role `cut`: `color` must be an AutoCAD colour index, a whole number from 1 to 255, not 300"),
        (profile(json!({"cut": {"color": "red"}})), "role `cut`: `color` must be"),
        (profile(json!({"bend_up": {"linetype": "center"}})), "role `bend_up`: `linetype` must be continuous, dashed or hidden"),
        (profile(json!({"outline": {"layer": "CUT"}})), "roles `outline` and `cut` share layer \"CUT\" but give it different colours or linetypes"),
        (json!({"format": "solidcraft-dxf-profile", "version": 2}), "the profile is version 2"),
        (json!({"roles": {}}), "format"),
        (json!(7), "`profile` must be a DXF profile file's path or a profile object"),
        (json!(""), "`profile` must be a DXF profile file's path or a profile object"),
        (json!(missing), "no-such-profile.json"),
        (json!(not_a_profile), "`format` must be \"solidcraft-dxf-profile\""),
    ] {
        let error = s.execute("sheet.export_dxf", &json!({"profile": given, "path": out})).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(why), "{given}: {error}");
        assert!(!std::path::Path::new(&out).exists(), "{given}");
    }
    // Everything on layer 0 and a layer for each role are two answers to one question.
    let neutral = solidcraft_io::DxfExportProfile::neutral().to_json();
    let error = s.execute("sheet.export_dxf", &json!({"layers": "single", "profile": neutral})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`layers: single`"), "{error}");
    assert!(s.execute("sheet.export_dxf", &json!({"layers": "roles", "profile": neutral})).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The DXF of a sheet folded across a curved outer outline has the curve as drawn, not arcs fitted
/// to it, and no seams where the fold cut it: the blank, with its bend line where the bend is.
#[test]
fn a_curved_outline_folded_across_stays_its_curve_in_the_dxf() {
    let blanks: [(&str, &str, Value, &str); 3] = [
        ("circle", "sketch.circle.center", json!({"center": [0, 0], "radius": 50}), "CIRCLE"),
        ("ellipse", "sketch.ellipse", json!({"center": [0, 0], "major": [80, 0], "minor_radius": 40}), "ELLIPSE"),
        (
            "spline",
            "sketch.spline.fit_point",
            json!({"points": [[70, -5], [40, 40], [0, 40], [-50, 35], [-85, 0], [-40, -50], [0, -35], [35, -25]], "periodic": true}),
            "SPLINE",
        ),
    ];
    for (name, id, p, kind) in blanks {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        run(&mut s, id, p);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
        let flat_loops = loops(&s);
        let area: f64 = flat_loops.iter().map(|l| l.signed_area().abs()).sum();
        run(&mut s, "sheet.fold", json!({"points": [[10, -200, 2.5], [10, 200, 2.5]]}));
        let dxf = export(&mut s, json!({}));
        let es = entities(&dxf);
        assert!(count(&es, kind) >= 1, "{name}: no {kind}: {:?}", es.iter().map(|e| e.0.as_str()).collect::<Vec<_>>());
        if kind != "CIRCLE" {
            assert_eq!(count(&es, "ARC"), 0, "{name}: curves came back as fitted arcs");
        }
        // The only straight line is the bend line, across the sheet on the zone's centre line.
        let lines: Vec<&Entity> = es.iter().filter(|e| e.0 == "LINE").collect();
        assert_eq!(lines.len(), 1, "{name}: seams left in the outline");
        let (a, b) = (first_point(lines[0]), second_point(lines[0]));
        assert!((a.x - 10.0).abs() < 1e-6 && (b.x - 10.0).abs() < 1e-6, "{name}: bend line {a:?} to {b:?}");
        // The blank is the blank: as much of it as was drawn, exactly.
        let after: f64 = loops(&s).iter().map(|l| l.signed_area().abs()).sum();
        assert!((after - area).abs() < 1e-6 * area, "{name}: {after} vs {area}");
    }
}

/// A fold across the straight part of a curved outline keeps the curve as drawn as well: an arc
/// stays one arc, not the 0.001 mm chords a fold used to leave.
#[test]
fn a_curve_away_from_a_fold_stays_its_curve_in_the_dxf() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 50], [-60, 50], [-60, -50], [0, -50]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -50], "through": [50, 0], "end": [0, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
    run(&mut s, "sheet.fold", json!({"points": [[-20, -200, 2.5], [-20, 200, 2.5]]}));
    let es = entities(&export(&mut s, json!({})));
    assert_eq!(count(&es, "ARC"), 1, "{:?}", es.iter().map(|e| e.0.as_str()).collect::<Vec<_>>());
    assert!(count(&es, "LINE") < 12, "the arc went to chords: {} lines", count(&es, "LINE"));
}

/// Two stretches of one edge that bend to opposite sides are parted in the blank: the flat pattern
/// carries a zero-width cut at their junction, from the bend line out to the far edge, and the DXF
/// writes both of its lines on the outline. A blank still joined there cannot fold, one stretch up
/// and the next down (FR-7 #5932). Same-side stretches stay one piece.
#[test]
fn segments_on_opposite_sides_cut_the_blank_at_the_junction() {
    // A 100 x 60 sheet of the 2 mm rule (R 1, K 0.5): setback 3 mm, allowance pi, leg 17 mm.
    let flange = |flip: [bool; 2], heights: [&str; 2]| {
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":heights[0],"flip":flip[0]},
            {"from":0.5,"to":1,"angle":"90 deg","height":heights[1],"flip":flip[1]}]}],
            "height":"20 mm","angle":"90 deg"})
    };
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(&mut s, "sheet.flange", flange([false, true], ["20 mm", "20 mm"]));
    let (from, to) = (Vec2::new(50.0, 3.0), Vec2::new(50.0, 3.0 - (PI + 17.0)));
    let cut = |lp: &cad_values::Loop2, a: Vec2, b: Vec2| {
        lp.segs.iter().any(|s| matches!(s, Seg2::Line { a: p, b: q } if p.dist(a) < 1e-6 && q.dist(b) < 1e-6))
    };
    let outline_of = |s: &mut Session| -> Vec<(Vec2, Vec2)> {
        let es = entities(&export(s, json!({})));
        es.iter().filter(|e| e.0 == "LINE" && layer_of(e) == "OUTLINE").map(|e| (first_point(e), second_point(e))).collect()
    };
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let both_ways = |lines: &[(Vec2, Vec2)], a: Vec2, b: Vec2| {
        lines.iter().any(|&(p, q)| near(p, a) && near(q, b)) && lines.iter().any(|&(p, q)| near(p, b) && near(q, a))
    };
    let no_errors = |s: &Session| {
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "unfold: {errors:?}");
    };
    // The flat pattern: the outline runs out along the junction and back.
    let regions = junction_cuts(&s);
    assert!(
        regions.iter().any(|r| cut(&r.outer, from, to) && cut(&r.outer, to, from)),
        "the blank is cut at the junction: {:?}",
        regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()
    );
    // The DXF writes the same two lines, on the outline layer.
    let outline = outline_of(&mut s);
    assert!(both_ways(&outline, from, to), "the DXF has no junction cut: {outline:?}");
    // Unfolding builds the flat solid from the same regions: the slit must not stop it.
    run(&mut s, "sheet.unfold", json!({}));
    no_errors(&s);
    // Stretches of different heights: the far edge steps at the junction, so the cut's outer end is
    // that step's corner, an existing vertex of the blank. The cut still runs from the bend line to
    // the shorter stretch's far edge, and the DXF writes it.
    let mut differ = plate_in(sheet_of_2mm(), &[]);
    run(&mut differ, "sheet.flange", flange([false, true], ["20 mm", "15 mm"]));
    let step = Vec2::new(50.0, 3.0 - (PI + 12.0));
    let regions = junction_cuts(&differ);
    assert!(
        regions.iter().any(|r| cut(&r.outer, from, step) && cut(&r.outer, step, from)),
        "the blank is not cut at the differing-height junction: {:?}",
        regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()
    );
    let outline = outline_of(&mut differ);
    assert!(both_ways(&outline, from, step), "the DXF has no differing-height junction cut: {outline:?}");
    run(&mut differ, "sheet.unfold", json!({}));
    no_errors(&differ);
    // Same-side stretches of different heights: two bends, one piece, no cut at the junction.
    let mut same = plate_in(sheet_of_2mm(), &[]);
    run(&mut same, "sheet.flange", flange([false, false], ["20 mm", "15 mm"]));
    let regions = junction_cuts(&same);
    assert!(!regions.iter().any(|r| cut(&r.outer, from, to) && cut(&r.outer, to, from)), "a same-side junction stays joined");
}

/// A notch through a junction's far edge takes both ends the junction cut was computed from off the
/// blank: the far edge at x = 50 is gone, and the bend-line end lies inside the material. The cut is
/// clipped to the material that remains, from the bend line out to the notch's edge, and written in
/// the flat loop and the DXF. Dropped, the blank stayed joined where the folded part separates
/// (FR-7 #5932).
#[test]
fn a_notch_through_a_junctions_far_edge_still_parts_the_blank() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false},
            {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    // The notch: x 49…51, y -18…-10, in the flat frame. The flange's far edge is at y -17.14, so
    // the notch takes it and the material between it and y -10 away at the junction.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Notch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[49,-18],"p1":[51,-10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Notch","through_all":true,"operation":"cut","direction":"symmetric"}));
    // The bend line, and where the material left ends outward of it: the notch's edge.
    let bend = Vec2::new(50.0, 3.0);
    let left = Vec2::new(50.0, -10.0);
    let cut = |lp: &cad_values::Loop2, a: Vec2, b: Vec2| {
        lp.segs.iter().any(|s| matches!(s, Seg2::Line { a: p, b: q } if p.dist(a) < 1e-6 && q.dist(b) < 1e-6))
    };
    let regions = junction_cuts(&s);
    assert!(
        regions.iter().any(|r| cut(&r.outer, bend, left) && cut(&r.outer, left, bend)),
        "the blank is not cut from the bend line to the notch's edge: {:?}",
        regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()
    );
    let outline: Vec<(Vec2, Vec2)> = entities(&export(&mut s, json!({})))
        .iter()
        .filter(|e| e.0 == "LINE" && layer_of(e) == "OUTLINE")
        .map(|e| (first_point(e), second_point(e)))
        .collect();
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let both_ways = |lines: &[(Vec2, Vec2)], a: Vec2, b: Vec2| {
        lines.iter().any(|&(p, q)| near(p, a) && near(q, b)) && lines.iter().any(|&(p, q)| near(p, b) && near(q, a))
    };
    assert!(both_ways(&outline, bend, left), "the DXF has no clipped junction cut: {outline:?}");
    // The cut leaves the part one piece, and refolding then unfolding builds it.
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, "sheet.unfold", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
}

/// A round cut over an opposite-side junction takes the far edge away across the junction: the
/// material left ends on the circle, so the junction cut runs from the bend line to the arc,
/// exactly where the circle crosses the junction line, in the flat loop and the DXF. The crossing
/// is found on the arc itself, not on a 0.001 mm chord of it: dropped, the blank stayed joined
/// where the folded part separates (FR-7 #5932).
#[test]
fn a_round_notch_over_a_junctions_far_edge_ends_the_cut_on_the_arc() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false},
            {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    // The flange's far edge is y = 3 − π − 17. A Ø10 round cut centred on the junction there takes
    // that edge away across the junction and leaves the circle as the material's edge; the
    // junction line meets it at the circle's top, (50, far + 5).
    run(&mut s, "sheet.unfold", json!({}));
    let far = 3.0 - PI - 17.0;
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Notch"}));
    run(&mut s, "sketch.circle.center", json!({"center":[50, far], "radius":5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Notch","through_all":true,"operation":"cut","direction":"symmetric"}));
    let bend = Vec2::new(50.0, 3.0);
    let on_arc = Vec2::new(50.0, far + 5.0);
    let cut = |lp: &cad_values::Loop2, a: Vec2, b: Vec2| {
        lp.segs.iter().any(|s| matches!(s, Seg2::Line { a: p, b: q } if p.dist(a) < 1e-6 && q.dist(b) < 1e-6))
    };
    let regions = junction_cuts(&s);
    assert!(
        regions.iter().any(|r| cut(&r.outer, bend, on_arc) && cut(&r.outer, on_arc, bend)),
        "the blank is not cut from the bend line to the arc: {:?}",
        regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()
    );
    // That end is on the circle to rounding error, not the 0.001 mm inside a chord of it.
    let (centre, radius) = (Vec2::new(50.0, far), 5.0);
    let slit_end = regions.iter().flat_map(|r| r.outer.segs.iter()).find_map(|seg| match *seg {
        Seg2::Line { a, b } if a.dist(bend) < 1e-6 => Some(b),
        _ => None,
    });
    let end = slit_end
        .unwrap_or_else(|| panic!("no junction cut from the bend line: {:?}", regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()));
    let off = ((end - centre).len() - radius).abs();
    assert!(off < 1e-9, "the cut ends {end:?}, off the arc by {off} mm");
    // The DXF writes both lines on the outline, and splits the arc there: an arc ends at the cut.
    let es = entities(&export(&mut s, json!({})));
    let outline: Vec<(Vec2, Vec2)> =
        es.iter().filter(|e| e.0 == "LINE" && layer_of(e) == "OUTLINE").map(|e| (first_point(e), second_point(e))).collect();
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let both_ways = |lines: &[(Vec2, Vec2)], a: Vec2, b: Vec2| {
        lines.iter().any(|&(p, q)| near(p, a) && near(q, b)) && lines.iter().any(|&(p, q)| near(p, b) && near(q, a))
    };
    assert!(both_ways(&outline, bend, end), "the DXF has no junction cut to the arc: {outline:?}");
    let arcs: Vec<(Vec2, f64, [Vec2; 2])> = es
        .iter()
        .filter(|e| e.0 == "ARC" && layer_of(e) == "OUTLINE")
        .map(|e| {
            let DxfShape::Arc { c, r, a0, a1 } = e.1 else { panic!("{e:?}") };
            let (a0, a1) = (a0.to_radians(), a1.to_radians());
            (c, r, [c + Vec2::from_angle(a0) * r, c + Vec2::from_angle(a1) * r])
        })
        .collect();
    assert!(
        arcs.iter().any(|&(c, r, ends)| c.dist(centre) < 1e-6 && (r - radius).abs() < 1e-6 && ends.iter().any(|p| p.dist(end) < 1e-6)),
        "the DXF's arc is not split at the cut: {arcs:?}"
    );
    // The cut leaves the part one piece, and refolding then unfolding builds it.
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, "sheet.unfold", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
}

/// A re-entrant notch pattern leaves the junction line crossing material more than once: every
/// surviving bridge is parted, in the flat loop and the DXF, not only the stretch nearest the bend
/// line. With the two notches below, material is left at x = 50 from the bend line to y = -8 and
/// again from y = -10 to y = -15; cutting only the first left the second bridge joined, so the
/// folded part did not separate (FR-7 #5932).
#[test]
fn every_surviving_bridge_of_a_junction_is_cut() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false},
            {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    run(&mut s, "sheet.unfold", json!({}));
    // Notch 1: x 49…101, y -10…-8: a slot from x = 49 out through the right edge, between the bend
    // line and the far edge. Notch 2: x 49…51, y -18…-15, across the far edge at the junction. The
    // material left at x = 50 is y 3…-8 and y -10…-15: two bridges, each one to part.
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Notch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[49,-10],"p1":[101,-8]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[49,-18],"p1":[51,-15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Notch","through_all":true,"operation":"cut","direction":"symmetric"}));
    let bridges = [(Vec2::new(50.0, 3.0), Vec2::new(50.0, -8.0)), (Vec2::new(50.0, -10.0), Vec2::new(50.0, -15.0))];
    let cut = |lp: &cad_values::Loop2, a: Vec2, b: Vec2| {
        lp.segs.iter().any(|s| matches!(s, Seg2::Line { a: p, b: q } if p.dist(a) < 1e-6 && q.dist(b) < 1e-6))
    };
    let regions = junction_cuts(&s);
    for (a, b) in bridges {
        assert!(
            regions.iter().any(|r| cut(&r.outer, a, b) && cut(&r.outer, b, a)),
            "the blank is not cut across the bridge {a:?}–{b:?}: {:?}",
            regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()
        );
    }
    let outline: Vec<(Vec2, Vec2)> = entities(&export(&mut s, json!({})))
        .iter()
        .filter(|e| e.0 == "LINE" && layer_of(e) == "OUTLINE")
        .map(|e| (first_point(e), second_point(e)))
        .collect();
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let both_ways = |lines: &[(Vec2, Vec2)], a: Vec2, b: Vec2| {
        lines.iter().any(|&(p, q)| near(p, a) && near(q, b)) && lines.iter().any(|&(p, q)| near(p, b) && near(q, a))
    };
    for (a, b) in bridges {
        assert!(both_ways(&outline, a, b), "the DXF has no cut across the bridge {a:?}–{b:?}: {outline:?}");
    }
    // The cuts leave the part one piece, and refolding then unfolding builds it.
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, "sheet.unfold", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
}

/// A junction cut is the junction's own: on a C-shaped blank the junction line runs on past its tip
/// through the foot, and only the stretch from the bend line to the far edge belongs to this
/// junction. Cutting past the tip slit the foot, which the DXF carried as a cut in material the
/// bend never reaches (FR-7 #5932).
#[test]
fn a_junction_cut_stops_at_its_own_tip_on_a_c_shaped_blank() {
    let mut s = sheet_of_2mm();
    // A C-shaped blank: the bar y 0…100, the left arm x 0…30 down to y −40, the foot y −40…−30
    // across to x 200 and the opening x 30…200, y −30…0. The flange's edge is the bar's bottom edge
    // in the opening, x 30…200, so the junction at 20/170 of it is at x = 50.
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.line", json!({"points":[[0,100],[200,100],[200,0],[30,0],[30,-30],[200,-30],[200,-40],[0,-40]],"closed":true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[100,0,2],"segments":[
            {"from":0,"to":20.0/170.0,"angle":"90 deg","height":"20 mm","flip":false},
            {"from":20.0/170.0,"to":1,"angle":"90 deg","height":"20 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    run(&mut s, "sheet.unfold", json!({}));
    // The far-edge notch of the fixture, across the junction's far edge (y −17.14): the material
    // left at x = 50 ends at y −10, while the foot at y −30…−40 lies past the junction's tip.
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Notch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[49,-18],"p1":[51,-10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Notch","through_all":true,"operation":"cut","direction":"symmetric"}));
    let bend = Vec2::new(50.0, 3.0);
    let left = Vec2::new(50.0, -10.0);
    let cut = |lp: &cad_values::Loop2, a: Vec2, b: Vec2| {
        lp.segs.iter().any(|s| matches!(s, Seg2::Line { a: p, b: q } if p.dist(a) < 1e-6 && q.dist(b) < 1e-6))
    };
    let regions = junction_cuts(&s);
    assert!(
        regions.iter().any(|r| cut(&r.outer, bend, left) && cut(&r.outer, left, bend)),
        "the blank is not cut from the bend line to the notch's edge: {:?}",
        regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()
    );
    // Nothing slits the foot: no cut crosses y −30…−40 at x = 50.
    let foot_cut = |lp: &cad_values::Loop2| {
        lp.segs.iter().any(|s| match *s {
            Seg2::Line { a, b } => (a.x - 50.0).abs() < 1e-6 && (b.x - 50.0).abs() < 1e-6 && a.y > -30.5 && a.y < -29.5 && b.y > -40.5 && b.y < -39.5,
            _ => false,
        })
    };
    assert!(
        !regions.iter().any(|r| foot_cut(&r.outer)),
        "the junction cut the foot past its own tip: {:?}",
        regions.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>()
    );
    // The DXF carries the junction's own cut and no cut across the foot.
    let outline: Vec<(Vec2, Vec2)> = entities(&export(&mut s, json!({})))
        .iter()
        .filter(|e| e.0 == "LINE" && layer_of(e) == "OUTLINE")
        .map(|e| (first_point(e), second_point(e)))
        .collect();
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let both_ways = |lines: &[(Vec2, Vec2)], a: Vec2, b: Vec2| {
        lines.iter().any(|&(p, q)| near(p, a) && near(q, b)) && lines.iter().any(|&(p, q)| near(p, b) && near(q, a))
    };
    assert!(both_ways(&outline, bend, left), "the DXF has no clipped junction cut: {outline:?}");
    assert!(
        !outline.iter().any(|&(a, b)| (a.x - 50.0).abs() < 1e-6
            && (b.x - 50.0).abs() < 1e-6
            && a.y < -29.5
            && a.y > -40.5
            && b.y < -29.5
            && b.y > -40.5),
        "the DXF cuts the foot past the junction's tip: {outline:?}"
    );
    // The cut leaves the part one piece, and refolding then unfolding builds it.
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, "sheet.unfold", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
}

/// Stretches of one edge that bend to opposite sides at different angles have different setbacks,
/// so their bend lines are offset: the folded part separates over the strip between them, and the
/// blank has to be cut over that whole strip too. The cut starts at the inner (deeper) bend line,
/// not the farther-out one, which left the strip joined and the blank unable to fold (FR-7 #5932).
/// Its outer end is the nearer far edge: past that only the longer stretch's material remains.
#[test]
fn opposite_side_stretches_of_different_angles_cut_from_the_inner_bend_line() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false},
            {"from":0.5,"to":1,"angle":"45 deg","height":"20 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    // The 2 mm rule (R 1, K 0.5): the 90° stretch's setback is (R + T)·tan(45°) = 3 mm, so its bend
    // line is y = 3 and its far edge y = 3 − (π + 17); the 45° stretch's setback is
    // (R + T)·tan(22.5°) = 1.242640687 mm, so its bend line is y = 1.242640687 and its far edge
    // y = −19.085514953. The bend lines are 1.757359313 mm apart, and the 90° stretch's far edge is
    // the nearer one. The cut has to run from the inner bend line, y = 3, over that strip to the
    // nearer far edge; starting at the farther-out bend line, y = 1.242640687, left the strip
    // y 1.242640687…3 joined.
    let inner = Vec2::new(50.0, 3.0);
    let farther_out = Vec2::new(50.0, 3.0 * (PI / 8.0).det_tan());
    let nearer_far = Vec2::new(50.0, 3.0 - (PI + 17.0));
    let offset = inner.y - farther_out.y;
    assert!(offset > 1.0, "the test's bend lines are only {offset} mm apart, too close to show the strip: {farther_out:?}");
    let cut = |lp: &cad_values::Loop2, a: Vec2, b: Vec2| {
        lp.segs.iter().any(|s| matches!(s, Seg2::Line { a: p, b: q } if p.dist(a) < 1e-6 && q.dist(b) < 1e-6))
    };
    let regions = junction_cuts(&s);
    assert!(
        regions.iter().any(|r| cut(&r.outer, inner, nearer_far) && cut(&r.outer, nearer_far, inner)),
        "the flat loop has no cut from the inner bend line {inner:?} to the nearer far edge {nearer_far:?}          ({offset} mm apart from the farther-out bend line {farther_out:?}): {:?}",
        regions
            .iter()
            .flat_map(|r| r.outer.segs.iter())
            .filter_map(|seg| match *seg {
                Seg2::Line { a, b } if (a.x - 50.0).abs() < 1e-6 && (b.x - 50.0).abs() < 1e-6 => Some((a.y, b.y)),
                _ => None,
            })
            .collect::<Vec<_>>()
    );
    // The DXF writes the same two lines, on the outline layer.
    let outline: Vec<(Vec2, Vec2)> = entities(&export(&mut s, json!({})))
        .iter()
        .filter(|e| e.0 == "LINE" && layer_of(e) == "OUTLINE")
        .map(|e| (first_point(e), second_point(e)))
        .collect();
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    let both_ways = |lines: &[(Vec2, Vec2)], a: Vec2, b: Vec2| {
        lines.iter().any(|&(p, q)| near(p, a) && near(q, b)) && lines.iter().any(|&(p, q)| near(p, b) && near(q, a))
    };
    assert!(both_ways(&outline, inner, nearer_far), "the DXF has no cut from the inner bend line to the nearer far edge: {outline:?}");
    // The cut leaves the part one piece, and refolding then unfolding builds it.
    run(&mut s, "sheet.unfold", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, "sheet.unfold", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
}

// Outputs first recorded from upstream main at c0fb2cbce93b1e040bcbc73a917e5b5c262889e4, then
// re-recorded on #9245 (the flat derived from the part's surfaces), on x86_64 Windows with main's
// #16617 and #16825 merged in. The exact-curve outputs are byte for byte those of #9245 before the
// merge, so the shared converter and the owned layer file keep its output. Fixtures and semantic
// assertions are unchanged. Re-recorded again for main's DXF number rule (#5321): lengths on a
// 1e-9 grid, other values at twelve decimals; 45 files changed, the JSON, text and Unicode cases
// did not. The 14 arc-fitted outputs followed the platform's math library (Windows' here, a second
// table held Ubuntu glibc 2.39's) until det's transcendental functions gave the same bits on every
// platform (#13866, #28481): they are re-recorded from that run, one set for every platform, and
// the per-platform table is gone. The other 40 are unchanged.
// These byte pins are fixed expectations, never regenerated by the test.
#[cfg(not(target_arch = "wasm32"))]
mod byte_regressions {
    use super::*;
    use sha2::{Digest, Sha256};

    type ExpectedOutput = (&'static str, usize, &'static str);

    const EXPECTED_OUTPUTS: [ExpectedOutput; 54] = [
        ("circle-cutout-shapes.json", 48, "c634654c54b427c376b74eb30facd6c6d4cfa41ad4ae5dd51d3b31afc76ed458"),
        ("circle-two-halves-exact.dxf", 5964, "40a43a719bac03a9cbbbdc2db260ee17b182364704285b7a397e4428e3bd59df"),
        ("circle-two-halves-arcs.dxf", 5964, "40a43a719bac03a9cbbbdc2db260ee17b182364704285b7a397e4428e3bd59df"),
        ("round-ended-slot-exact.dxf", 6339, "5401b80f7510c84bc693d7652a13c422d75495d3411c79afafe34fb911b0d794"),
        ("round-ended-slot-arcs.dxf", 6339, "5401b80f7510c84bc693d7652a13c422d75495d3411c79afafe34fb911b0d794"),
        ("ellipse-exact.dxf", 6052, "067f2525d46c82b8780ea2adcaa5aaea81ea8b818c71bc59e1653e943161715d"),
        ("ellipse-arcs.dxf", 16674, "1c3509927d2e27a62bc46aafed34223b30a6a0dbf988e53675124f8d1419bfc0"),
        ("cubic-spline-exact.dxf", 6929, "23cb6844af9f0e3f3291ed81b73ef723f81655bfdbaf414ea1046156f583bd9e"),
        ("cubic-spline-arcs.dxf", 13550, "a354c3995dca3ae22b6592b7b3b73cd5585464d64de5c802ccdb301cadceb296"),
        ("cubic-spline-certified-arcs.dxf", 13550, "a354c3995dca3ae22b6592b7b3b73cd5585464d64de5c802ccdb301cadceb296"),
        ("degree-nine-exact.dxf", 6803, "70a55a086e2a7d4feb198174155cbd889cb6aad693a1a0b4af7cd2fba28c5f7a"),
        ("degree-nine-arcs.dxf", 14320, "24a0f26a8b9470b610a03fa2b4e4b39f33a0adfc497fbc98c1b16852a41b492c"),
        ("text-outlines-exact.dxf", 13638, "41723dc58a73570726bdbcb260f45f9937d47cc6b1ab6023421755b8d298952a"),
        ("text-outlines-arcs.dxf", 25311, "d07fca0255ac5edfba8231e334324e088359d2c791a456c3867db913d636781b"),
        ("tray-default.dxf", 25299, "20ffc66c741bd7a20a6109ffeaa316e64c0752e4aa1d66fee42897d9173acf67"),
        ("tray-exact-cut-bends-true-roles.dxf", 26208, "21e69f838d19ff08f96a9cb79ccc351a8b2ed52a81c7062bc6b4bdcf5d5a0250"),
        ("tray-exact-cut-bends-true-single.dxf", 25027, "88baef3b702457b8829da93cea52a09dcebcf286faf48dcc19498579beb2ca9b"),
        ("tray-exact-cut-bends-false-roles.dxf", 25690, "62fd581d1627cc5e299d0cdacde5e249b87aefc5f3d0b54e513af41003f45807"),
        ("tray-exact-cut-bends-false-single.dxf", 24535, "8ea0502d6366eee9513c4f9ff700069e911b1c2bc90cdccde0c1c3101a058275"),
        ("tray-exact-etch-bends-true-roles.dxf", 26208, "4c96679f61e1b803bcd1c2a6b807474dfe623bac3337a11b36aee1e7e92ef393"),
        ("tray-exact-etch-bends-true-single.dxf", 25027, "88baef3b702457b8829da93cea52a09dcebcf286faf48dcc19498579beb2ca9b"),
        ("tray-exact-etch-bends-false-roles.dxf", 25690, "c213b81f8cc746e4bc7deb50c7aba4e631de03d9ea2b8d5541ad4d2963f6e192"),
        ("tray-exact-etch-bends-false-single.dxf", 24535, "8ea0502d6366eee9513c4f9ff700069e911b1c2bc90cdccde0c1c3101a058275"),
        ("tray-arcs-cut-bends-true-roles.dxf", 42626, "bb84bba36c9ec7317c8a0cc40ca69a35206cb35768090c3f08ac974aab997aec"),
        ("tray-arcs-cut-bends-true-single.dxf", 41076, "e75c7d46d3acdf457e8ed5348b06b3c1559df5654438ce21b4747a31502e494b"),
        ("tray-arcs-cut-bends-false-roles.dxf", 42104, "232a2491cca6e383e0d847628a345dc450047851c4ab14e89e100356b33f2a11"),
        ("tray-arcs-cut-bends-false-single.dxf", 40580, "b3e390aaa3203d3dea9ef0d460b8e4e191d17eca65af9de3f1a65af3ba68bc71"),
        ("tray-arcs-etch-bends-true-roles.dxf", 42626, "516d488b761ce35f36cb1b471fb0a62c3d591d4bd3b20356a791aeeaafa39b80"),
        ("tray-arcs-etch-bends-true-single.dxf", 41076, "e75c7d46d3acdf457e8ed5348b06b3c1559df5654438ce21b4747a31502e494b"),
        ("tray-arcs-etch-bends-false-roles.dxf", 42104, "803655f658cb93ea37c5cd6e9d947a13b3dc86147a95676bc7f2ffc08139fe01"),
        ("tray-arcs-etch-bends-false-single.dxf", 40580, "b3e390aaa3203d3dea9ef0d460b8e4e191d17eca65af9de3f1a65af3ba68bc71"),
        ("rule-bend-down-exact-bends-true-roles.dxf", 6391, "ee6762b7787eda81ac0b7abd6eaf3e431fd01b94df59d37aa71a9f115e0189ed"),
        ("rule-bend-down-exact-bends-false-single.dxf", 5594, "214a4e1b608e0cc9ec3d086205f62abe8b6e0ef40bbf63ea364b6cfafe69c86c"),
        ("rule-bend-down-arcs-bends-true-roles.dxf", 6391, "ee6762b7787eda81ac0b7abd6eaf3e431fd01b94df59d37aa71a9f115e0189ed"),
        ("rule-bend-down-arcs-bends-false-single.dxf", 5594, "214a4e1b608e0cc9ec3d086205f62abe8b6e0ef40bbf63ea364b6cfafe69c86c"),
        ("rule-included-down-exact-bends-true-roles.dxf", 6392, "39633cd4bc64acd74b780555a34bc82f69e18a488e6f235af83b18997afc80a8"),
        ("rule-included-down-exact-bends-false-single.dxf", 5595, "a140e086be2f71ab5f444ac1d6391ca07dc7b95bb2daadd95cb82d9690047410"),
        ("rule-included-down-arcs-bends-true-roles.dxf", 6392, "39633cd4bc64acd74b780555a34bc82f69e18a488e6f235af83b18997afc80a8"),
        ("rule-included-down-arcs-bends-false-single.dxf", 5595, "a140e086be2f71ab5f444ac1d6391ca07dc7b95bb2daadd95cb82d9690047410"),
        ("pocket-and-engraved-text-exact.dxf", 22682, "38fc4126615bd9d16e36879e02a817403e7ad0224e271d8cb3fb6d75c05366d0"),
        ("pocket-and-engraved-text-arcs.dxf", 39081, "7f8384155fbae2d2f68727bb4047b859cc2ca07c3fdc948ff2161c332063b3cf"),
        ("perforation-exact.dxf", 9347, "2c5e585c5c7f61078304c1c1f7ba28395b28192b4c0131e90402967e9878ca7e"),
        ("perforation-arcs.dxf", 9347, "2c5e585c5c7f61078304c1c1f7ba28395b28192b4c0131e90402967e9878ca7e"),
        ("per-body-0-exact.dxf", 5867, "2cf53293bc9c3a146de20cc97ed04e2b3100bdca27dc08828727ff9e8bda0a67"),
        ("per-body-1-exact.dxf", 6079, "f6e471d43ef61f1659b8c939f2291d8dc4fd91536ec0a99c1b52ec19f1449764"),
        ("per-body-0-arcs.dxf", 5867, "2cf53293bc9c3a146de20cc97ed04e2b3100bdca27dc08828727ff9e8bda0a67"),
        ("per-body-1-arcs.dxf", 6079, "f6e471d43ef61f1659b8c939f2291d8dc4fd91536ec0a99c1b52ec19f1449764"),
        ("writer-bmp-controls.dxf", 5259, "8237d6edba93809ec56483e99368a166b944ad463a449e8fc268218d97b7a4af"),
        ("writer-bmp-cap.dxf", 6954, "637acb429ecc45551e53b3bce16ffee95030f16e94347f6428541ff1b8a2c2ef"),
        ("unicode-early.txt", 159, "90c374179d2388832a9bbcafbbabd4c3887edde4989eedd9cfcbd48b4199b4f1"),
        ("unicode-first-supplementary.txt", 159, "e14a0d3eb9fabbc361d3804fb00830c013771ad79ba52f24bd12d7ea8a8a02a0"),
        ("unicode-last-scalar.txt", 166, "f931160242245ee3cdf4f9b551bb20c2a4883d52114208a6b66d83dffca4a484"),
        ("unicode-after-cap.txt", 161, "6b415a0446cf33531d23a6768790ea562441eb23b70092e77dea4ee99951c617"),
        ("unicode-far-after-cap.txt", 163, "87709acb08a4e729b4480182419ad843ab2c7887fc73dd23bc86a3e86f35beaa"),
    ];

    struct BytePins {
        expected: &'static [ExpectedOutput; 54],
        next: usize,
        // Every changed case, so one run on a new platform reports its whole set.
        changed: Vec<String>,
    }

    impl BytePins {
        fn new(expected: &'static [ExpectedOutput; 54]) -> Self {
            Self { expected, next: 0, changed: Vec::new() }
        }

        fn put(&mut self, name: &str, bytes: &[u8]) {
            assert!(!bytes.is_empty(), "empty original-output case: {name}");
            let &(expected_name, expected_len, expected_sha256) =
                self.expected.get(self.next).unwrap_or_else(|| panic!("unexpected extra original-output case: {name}"));
            assert_eq!(name, expected_name, "original-output case {} changed order or name", self.next + 1);
            let actual_sha256 = format!("{:x}", Sha256::digest(bytes));
            if !(bytes.len() == expected_len && actual_sha256 == expected_sha256) {
                self.changed.push(format!("(\"{name}\", {}, \"{actual_sha256}\"),", bytes.len()));
            }
            self.next += 1;
        }

        fn dxf(&mut self, name: &str, text: &str) {
            assert!(text.contains("AC1015") && text.ends_with("  0\nEOF\n"), "incomplete DXF: {name}");
            self.put(&format!("{name}.dxf"), text.as_bytes());
        }

        fn finish(self) {
            assert_eq!(self.next, self.expected.len(), "every original-output case must be checked");
            assert!(
                self.changed.is_empty(),
                "original bytes changed for {} cases; their (name, length, SHA-256):\n{}",
                self.changed.len(),
                self.changed.join("\n")
            );
        }
    }

    fn modes(capture: &mut BytePins, name: &str, s: &mut Session) {
        for curves in ["exact", "arcs"] {
            let dxf = export(s, json!({"curves": curves}));
            let es = entities(&dxf);
            assert!(!es.is_empty());
            if curves == "arcs" {
                assert!(es.iter().all(|e| matches!(e.0.as_str(), "LINE" | "ARC" | "CIRCLE")));
            }
            capture.dxf(&format!("{name}-{curves}"), &dxf);
        }
    }

    fn g4_plate() -> Session {
        let mut s = plate_with(&[]);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        let mut line = |a: [i32; 2], b: [i32; 2]| run(&mut s, "sketch.line", json!({"points": [a, b]}))["curves"][0].as_str().unwrap().to_string();
        let bottom = line([20, 20], [40, 20]);
        let top = line([40, 40], [20, 40]);
        line([20, 40], [20, 20]);
        run(&mut s, "sketch.blend_curve", json!({"a": format!("{bottom}.end"), "b": format!("{top}.start"), "continuity": "g4"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"}));
        let es = entities(&export(&mut s, json!({})));
        assert_eq!(es.iter().filter(|e| e.0 == "SPLINE" && spline_degree(e) == 9).count(), 1);
        s
    }

    fn rule_plate(display: &str) -> Session {
        let mut s = sheet_of_2mm();
        run(&mut s, "sheet.manage_rules", json!({"name": "Sheet2", "angle_display": display}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "rule": "Sheet2"}));
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": "58 deg", "flip": true}));
        s
    }

    #[test]
    #[ignore = "bench for #25225: arc-fitted DXF export and the flat pattern, sampled against proved fits"]
    fn bench_arc_fit_sampled_against_proved() {
        let median = |mut ms: Vec<f64>| {
            ms.sort_by(f64::total_cmp);
            ms[ms.len() / 2]
        };
        let mut spline = plate_with(&[
            ("sketch.spline.fit_point", json!({"points": [[20, 15], [40, 45], [65, 40], [85, 20]]})),
            ("sketch.line", json!({"points": [[85, 20], [20, 15]]})),
        ]);
        let mut text = plate_with(&[("sketch.text", json!({"text": "AB", "at": [30, 20], "height": 12}))]);
        let mut nine = g4_plate();
        for (what, s) in [("cubic spline", &mut spline), ("degree nine", &mut nine), ("text AB", &mut text)] {
            for (op, flat) in [("DXF export (arcs)", false), ("flat pattern summary", true)] {
                let mut line = format!("BENCH {what}, {op}:");
                // The design's own "Certify geometry", as the application follows it; the two
                // alternate in every round so the machine's load falls on both alike.
                let mut once = |on: bool| {
                    run(s, "document.certify_geometry", json!({"on": on}));
                    let t = std::time::Instant::now();
                    solidcraft_kernel::rigor::following_designs(|| {
                        if flat {
                            run(s, "sheet.flat_pattern", json!({"summary": true}));
                        } else {
                            export(s, json!({"curves": "arcs"}));
                        }
                    });
                    t.elapsed().as_secs_f64() * 1e3
                };
                once(false);
                once(true);
                let (mut off, mut on) = (Vec::new(), Vec::new());
                for _ in 0..31 {
                    off.push(once(false));
                    on.push(once(true));
                }
                let (off, on) = (median(off), median(on));
                line.push_str(&format!(" sampled {off:.3} ms proved {on:.3} ms ({:+.1} %)", (on / off - 1.0) * 100.0));
                println!("{line}");
            }
        }
    }

    #[test]
    fn flat_export_preserves_original_bytes() {
        let mut capture = BytePins::new(&EXPECTED_OUTPUTS);

        let mut circle = plate_with(&[("sketch.circle.center", json!({"center": [25, 25], "radius": 4}))]);
        let circular = loops(&circle).into_iter().find(|lp| lp.segs.iter().all(|s| matches!(s, Seg2::Arc { .. }))).unwrap();
        assert_eq!(circular.segs.len(), 2, "the baseline must exercise a circular hole made of two semicircles");
        assert!(circular.segs.iter().all(|s| matches!(s, Seg2::Arc { sweep, .. } if (sweep.abs() - PI).abs() < 1e-9)));
        assert_eq!(count(&entities(&export(&mut circle, json!({}))), "CIRCLE"), 1);
        let flat = run(&mut circle, "sheet.flat_pattern", json!({}));
        assert!(flat["cutout_shapes"].as_array().unwrap().iter().any(|v| v.get("circle").is_some()));
        capture.put("circle-cutout-shapes.json", &serde_json::to_vec(&flat["cutout_shapes"]).unwrap());
        modes(&mut capture, "circle-two-halves", &mut circle);

        let mut slot = plate_with(&[("sketch.slot.center_to_center", json!({"p0": [20, 20], "p1": [40, 20], "width": 6}))]);
        let es = entities(&export(&mut slot, json!({})));
        assert_eq!((count(&es, "LINE"), count(&es, "ARC"), es.len()), (6, 2, 8));
        modes(&mut capture, "round-ended-slot", &mut slot);

        let mut ellipse = plate_with(&[("sketch.ellipse", json!({"center": [40, 30], "major": [55, 30], "minor_radius": 8}))]);
        assert_eq!(count(&entities(&export(&mut ellipse, json!({}))), "ELLIPSE"), 1);
        modes(&mut capture, "ellipse", &mut ellipse);

        let mut spline = plate_with(&[
            ("sketch.spline.fit_point", json!({"points": [[20, 15], [40, 45], [65, 40], [85, 20]]})),
            ("sketch.line", json!({"points": [[85, 20], [20, 15]]})),
        ]);
        assert!(count(&entities(&export(&mut spline, json!({}))), "SPLINE") > 0);
        // As the application exports it with "Certify geometry" off (a new design): the sampled
        // fit, main's bytes. Certified (the test thread's rigor), the proved fit: the same pieces,
        // so the same bytes.
        solidcraft_kernel::rigor::following_designs(|| modes(&mut capture, "cubic-spline", &mut spline));
        capture.dxf("cubic-spline-certified-arcs", &export(&mut spline, json!({"curves": "arcs"})));
        modes(&mut capture, "degree-nine", &mut g4_plate());

        let mut text = plate_with(&[("sketch.text", json!({"text": "AB", "at": [30, 20], "height": 12}))]);
        assert!(count(&entities(&export(&mut text, json!({}))), "SPLINE") > 0);
        modes(&mut capture, "text-outlines", &mut text);

        let mut tray = tray_with(&marks());
        let default = export(&mut tray, json!({}));
        assert_eq!(default, export(&mut tray, json!({"curves": "exact", "text": "cut", "bend_lines": true, "layers": "roles"})));
        capture.dxf("tray-default", &default);
        for curves in ["exact", "arcs"] {
            for text in ["cut", "etch"] {
                for bend_lines in [true, false] {
                    for layers in ["roles", "single"] {
                        let dxf = export(
                            &mut tray,
                            json!({"curves": curves, "text": text, "bend_lines": bend_lines, "layers": layers, "bend_notes": true}),
                        );
                        let es = entities(&dxf);
                        assert_eq!(count(&es, "TEXT"), 4, "notes remain independent of bend lines");
                        if layers == "single" {
                            assert!(es.iter().all(|e| layer_of(e) == "0"));
                        } else {
                            let bends = es.iter().filter(|e| matches!(layer_of(e).as_str(), "BEND_UP" | "BEND_DOWN")).count();
                            assert_eq!(bends, if bend_lines { 4 } else { 0 });
                            assert!(es.iter().any(|e| layer_of(e) == if text == "cut" { "TEXT" } else { "ETCH" }));
                            let inner = es.iter().rposition(|e| matches!(layer_of(e).as_str(), "CUT" | "TEXT" | "ETCH")).unwrap();
                            let outline = es.iter().position(|e| layer_of(e) == "OUTLINE").unwrap();
                            assert!(inner < outline);
                        }
                        capture.dxf(&format!("tray-{curves}-{text}-bends-{bend_lines}-{layers}"), &dxf);
                    }
                }
            }
        }

        for display in ["bend", "included"] {
            let mut s = rule_plate(display);
            let before = export(&mut s, json!({"bend_notes": true}));
            run(
                &mut s,
                "sheet.manage_rules",
                json!({"name": "Other", "thickness": "2 mm", "angle_display": if display == "bend" { "included" } else { "bend" }, "active": true}),
            );
            assert_eq!(export(&mut s, json!({"bend_notes": true})), before, "the named body's rule wins over the active rule");
            for curves in ["exact", "arcs"] {
                for (bend_lines, layers) in [(true, "roles"), (false, "single")] {
                    let dxf = export(&mut s, json!({"curves": curves, "bend_notes": true, "bend_lines": bend_lines, "layers": layers}));
                    let notes: Vec<_> = entities(&dxf).iter().filter(|e| e.0 == "TEXT").map(encoded_text).collect();
                    assert_eq!(notes, [if display == "included" { "B1 DOWN 122%%d R1" } else { "B1 DOWN 58%%d R1" }]);
                    capture.dxf(&format!("rule-{display}-down-{curves}-bends-{bend_lines}-{layers}"), &dxf);
                }
            }
        }

        let mut pocket = plate_with(&[]);
        run(&mut pocket, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
        run(&mut pocket, "sketch.rectangle.two_point", json!({"p0": [70, 40], "p1": [90, 45]}));
        run(&mut pocket, "sketch.text", json!({"text": "AB-12", "at": [20, 28], "height": 10}));
        run(&mut pocket, "sketch.finish", json!({}));
        run(&mut pocket, "solid.extrude", json!({"sketch": "Marks", "distance": 1, "operation": "cut"}));
        let es = entities(&export(&mut pocket, json!({})));
        assert_eq!(on_layer(&es, "POCKET_BOTTOM_Z0.000000_TO_1.000000_MM").len(), 4);
        assert!(!on_layer(&es, "ETCH").is_empty());
        modes(&mut capture, "pocket-and-engraved-text", &mut pocket);

        let mut perforated = plate_with(&[]);
        run(&mut perforated, "sheet.perforate", json!({"diameter": 2, "pitch": 12, "margin": 6, "pattern": "square"}));
        let es = entities(&export(&mut perforated, json!({})));
        assert!(es.iter().any(|e| layer_of(e) == "PERFORATION" && e.0 == "CIRCLE"));
        modes(&mut capture, "perforation", &mut perforated);

        let mut bodies = lid_and_wall();
        for curves in ["exact", "arcs"] {
            let out = run(&mut bodies, "sheet.export_dxf", json!({"per_body": true, "curves": curves}));
            let files = out["files"].as_array().unwrap();
            assert_eq!(files.iter().map(|f| f["body"].as_str().unwrap()).collect::<Vec<_>>(), ["Lid", "Side Wall"]);
            for (i, file) in files.iter().enumerate() {
                let text = file["dxf"].as_str().unwrap();
                assert_eq!(text, export(&mut bodies, json!({"body": file["body"], "curves": curves})));
                capture.dxf(&format!("per-body-{i}-{curves}"), text);
            }
        }

        // The writer is the reachable API for arbitrary TEXT. Sheet text is outlines and
        // bend notes are generated ASCII; no synthetic public command is added to inject text.
        use solidcraft_io::test_support::{DxfEntity, DxfLayer, legacy_dxf_baseline};
        use solidcraft_io::{DxfShape, IoError};
        let note = |text: String| DxfEntity {
            layer: "NOTES".into(),
            shape: DxfShape::Text { at: Vec2::new(30.0, 12.0), height: 3.0, angle_deg: 90.0, text },
        };
        let layers = [DxfLayer::new("NOTES", 8)];
        for (name, text) in
            [("writer-bmp-controls", "ASCII %%d %%p %%c ° 中 \u{ffff}\n\t\u{7f}".to_string()), ("writer-bmp-cap", "\u{ffff}".repeat(251))]
        {
            let dxf = legacy_dxf_baseline(&layers, &[note(text)]).unwrap();
            let es = entities(&dxf);
            if name == "writer-bmp-cap" {
                // 251 characters on one line are TEXT, all of them: nothing is cut.
                assert_eq!(encoded_text(es.iter().find(|e| e.0 == "TEXT").unwrap()), "\\U+FFFF".repeat(251));
            } else {
                // A line break makes it MTEXT: each typed `%` as `\U+0025`, the break as `\P`, the
                // tab and DEL as spaces. This parser trims those two trailing spaces; the full byte
                // pin below still includes them.
                let value = encoded_text(es.iter().find(|e| e.0 == "MTEXT").unwrap());
                assert_eq!(value, "ASCII \\U+0025\\U+0025d \\U+0025\\U+0025p \\U+0025\\U+0025c \\U+00B0 \\U+4E2D \\U+FFFF\\P");
                assert!(dxf.contains("\\U+FFFF\\P  \n"));
            }
            capture.dxf(name, &dxf);
        }
        for (name, text, code, position) in [
            ("unicode-early", "中\u{2000b}".to_string(), "U+2000B", 2),
            ("unicode-first-supplementary", "\u{10000}".to_string(), "U+10000", 1),
            ("unicode-last-scalar", "\u{10ffff}".to_string(), "U+10FFFF", 1),
            ("unicode-after-cap", format!("{}\u{2000b}", "中".repeat(250)), "U+2000B", 251),
            ("unicode-far-after-cap", format!("{}\u{2000b}", "中".repeat(10_000)), "U+2000B", 10_001),
        ] {
            let entities = [DxfEntity { layer: "OUTLINE".into(), shape: DxfShape::Line(Vec2::ZERO, Vec2::X) }, note(text)];
            let error = legacy_dxf_baseline(&layers, &entities).unwrap_err();
            assert!(matches!(error, IoError::Invalid(_)));
            let message = error.to_string();
            assert!(message.contains("DXF TEXT entity 2 on layer \"NOTES\""));
            assert!(message.contains(code) && message.contains(&format!("at position {position}")));
            assert!(message.len() < 300);
            capture.put(&format!("{name}.txt"), message.as_bytes());
        }
        capture.finish();
    }
}

/// Independent caller-level values for the explicitly reviewed legacy contract.
/// The generic recognizer and its tests are not relaxed by these flat-pattern rules.
mod caller_circle_compatibility {
    use super::*;
    use cad_values::Loop2;
    use solidcraft_io::{DxfPathStyle, DxfShape};

    fn halves(center: Vec2, radius: f64, second_center: Vec2, second_radius: f64) -> Loop2 {
        Loop2 {
            segs: vec![
                Seg2::Arc { center, radius, start: 0.0, sweep: PI },
                Seg2::Arc { center: second_center, radius: second_radius, start: PI, sweep: PI },
            ],
        }
    }
    fn styles() -> [DxfPathStyle; 2] {
        [DxfPathStyle::Exact, DxfPathStyle::Arcs { tolerance_mm: 0.001 }]
    }
    fn expect_circle(lp: &Loop2, center: Vec2, radius: f64) {
        assert_eq!(super::super::loop_circle(lp), Some((center, radius)));
        let json = serde_json::to_value(super::super::loop_shape(lp)).unwrap();
        assert_eq!(json["circle"]["center"], json!([center.x, center.y]));
        assert_eq!(json["circle"]["radius"].as_f64(), Some(radius));
        for style in styles() {
            let shapes = super::super::flat_loop_shapes(lp, style).unwrap();
            assert_eq!(shapes.len(), 1);
            assert!(matches!(shapes[0], DxfShape::Circle { c, r } if c == center && r == radius), "{style:?}: {shapes:?}");
        }
    }
    fn expect_arcs(lp: &Loop2) {
        assert!(super::super::loop_circle(lp).is_none());
        assert!(solidcraft_kernel::affine::loop_circle(lp).is_none(), "generic recognition must remain strict");
        let json = serde_json::to_value(super::super::loop_shape(lp)).unwrap();
        assert!(json.get("circle").is_none());
        let segments = json["segments"].as_array().unwrap();
        assert_eq!(segments.len(), lp.segs.len());
        assert!(segments.iter().all(|s| s.get("arc").is_some()));
        for style in styles() {
            let shapes = super::super::flat_loop_shapes(lp, style).unwrap();
            assert_eq!(shapes.len(), lp.segs.len());
            assert!(shapes.iter().all(|s| matches!(s, DxfShape::Arc { .. })), "{style:?}: {shapes:?}");
        }
    }
    #[test]
    fn summary_outline_uses_lines_and_arcs_for_a_free_form_contour() {
        let lp = Loop2 {
            segs: vec![
                Seg2::Conic { a: Vec2::new(15.0, 0.0), apex: Vec2::new(15.0, 8.0), b: Vec2::new(0.0, 8.0), w: std::f64::consts::FRAC_1_SQRT_2 },
                Seg2::Line { a: Vec2::new(0.0, 8.0), b: Vec2::new(0.0, 0.0) },
                Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(15.0, 0.0) },
            ],
        };
        let summary = serde_json::to_value(super::super::summary_outline_shape(&lp).unwrap()).unwrap();
        let segments = summary["segments"].as_array().unwrap();
        assert!(segments.iter().all(|s| s.get("line").is_some() || s.get("arc").is_some()), "{summary}");
        assert!(segments.iter().any(|s| s.get("arc").is_some()), "{summary}");
        let full = serde_json::to_value(super::super::loop_shape(&lp)).unwrap();
        assert!(full["segments"][0].get("polyline").is_some());
    }

    #[test]
    fn trimmed_cap_support_witness_is_one_flat_circle_but_not_a_generic_circle() {
        // Captured source supports from the existing original regression, not new expected output.
        let center = Vec2::new(25.0, 25.0);
        let radius = 1.9999999999999987;
        let second = Vec2::new(24.999999999999996, 25.0);
        let other_radius = 2.0000000000000004;
        assert!(center.dist(second) > 0.0 && center.dist(second) < 1e-9);
        assert!(other_radius > radius && other_radius - radius < 1e-9);
        let lp = halves(center, radius, second, other_radius);
        assert!(solidcraft_kernel::affine::loop_circle(&lp).is_none(), "unequal stored supports remain unequal in generic geom");
        expect_circle(&lp, center, radius);
    }
    #[test]
    fn center_distance_at_and_just_past_bound_keeps_both_arcs() {
        let center = Vec2::new(0.0, 0.0);
        let inside = 0.5e-9;
        expect_circle(&halves(center, 1.0, Vec2::new(inside, 0.0), 1.0), center, 1.0);
        for offset in [1e-9, f64::from_bits(1e-9_f64.to_bits() + 1)] {
            let second = Vec2::new(offset, 0.0);
            assert!(second.dist(center) >= 1e-9);
            expect_arcs(&halves(center, 1.0, second, 1.0));
        }
    }
    #[test]
    fn radius_difference_just_past_bound_keeps_both_arcs() {
        let center = Vec2::new(0.0, 0.0);
        let radius = 1.0;
        let inside = radius + 0.5e-9;
        let outside = f64::from_bits((radius + 1e-9_f64).to_bits() + 1);
        assert!(inside - radius < 1e-9);
        assert!(outside - radius > 1e-9);
        expect_circle(&halves(center, radius, center, inside), center, radius);
        expect_arcs(&halves(center, radius, center, outside));
    }
    #[test]
    fn angular_sum_just_past_one_turn_bound_keeps_both_arcs() {
        let center = Vec2::new(0.0, 0.0);
        let mut inside = halves(center, 1.0, center, 1.0);
        inside.segs[1] = Seg2::Arc { center, radius: 1.0, start: PI, sweep: PI + 0.5e-9 };
        expect_circle(&inside, center, 1.0);
        let total = f64::from_bits((TAU + 1e-9).to_bits() + 1);
        let second = total - PI;
        assert!(((PI + second).abs() - TAU).abs() > 1e-9);
        let outside = Loop2 {
            segs: vec![Seg2::Arc { center, radius: 1.0, start: 0.0, sweep: PI }, Seg2::Arc { center, radius: 1.0, start: PI, sweep: second }],
        };
        expect_arcs(&outside);
    }
    #[test]
    fn double_turn_is_four_arcs_in_both_flat_export_styles() {
        let center = Vec2::new(0.0, 0.0);
        let lp = Loop2 { segs: (0..4).map(|i| Seg2::Arc { center, radius: 1.0, start: f64::from(i) * PI, sweep: PI }).collect() };
        expect_arcs(&lp);
    }
    #[test]
    fn mixed_signs_with_net_one_turn_are_still_four_arcs() {
        let center = Vec2::new(0.0, 0.0);
        let lp = Loop2 {
            segs: [PI, PI, PI, -PI]
                .into_iter()
                .enumerate()
                .map(|(i, sweep)| Seg2::Arc { center, radius: 1.0, start: i as f64 * PI, sweep })
                .collect(),
        };
        assert_eq!([PI, PI, PI, -PI].iter().sum::<f64>(), TAU);
        expect_arcs(&lp);
    }
    #[test]
    fn caller_merge_never_bypasses_shared_converter_admission() {
        let center = Vec2::new(0.0, 0.0);
        let invalid_start = Loop2 { segs: vec![Seg2::Arc { center, radius: 1.0, start: f64::NAN, sweep: TAU }] };
        assert!(super::super::loop_circle(&invalid_start).is_some(), "historical helper ignores start; admission must not");
        for style in styles() {
            assert!(super::super::flat_loop_shapes(&invalid_start, style).is_err());
        }
        let valid = halves(center, 1.0, center, 1.0);
        assert!(super::super::flat_loop_shapes(&valid, DxfPathStyle::Arcs { tolerance_mm: f64::NAN }).is_err());
        // The existing shared path cap stays200000 even if a caller could merge to one entity.
        let over_budget = Loop2 { segs: vec![Seg2::Arc { center, radius: 1.0, start: 0.0, sweep: TAU / 200001.0 }; 200001] };
        assert!(super::super::loop_circle(&over_budget).is_some());
        for style in styles() {
            assert!(super::super::flat_loop_shapes(&over_budget, style).is_err());
        }
    }
}

// The sheet caller can certify one complete circle even when an individual arc
// collapses at writer precision. Generic path recognition retains its stricter
// support-identity and per-piece representation checks.
#[test]
fn legacy_caller_circle_keeps_an_admitted_sub_writer_precision_arc() {
    use cad_values::Loop2;
    use solidcraft_io::{DxfPath, DxfPathStyle, DxfShape, path_shapes};

    let center = Vec2::ZERO;
    let lp = Loop2 {
        segs: vec![
            Seg2::Arc { center, radius: 8.0, start: 0.0, sweep: 1e-16 },
            Seg2::Arc { center: Vec2::new(4e-15, 0.0), radius: 8.0, start: 1e-16, sweep: PI },
            Seg2::Arc { center, radius: 8.0, start: PI, sweep: PI },
        ],
    };
    assert_eq!(super::loop_circle(&lp), Some((center, 8.0)));
    assert!(solidcraft_kernel::affine::loop_circle(&lp).is_none(), "the generic recognizer must retain exact centre identity");
    let error = path_shapes(DxfPath::Closed(&lp), DxfPathStyle::Exact).unwrap_err();
    assert!(error.to_string().contains("arc endpoints collapse"));

    // Start with a real command-produced sheet and replace only the outline of its flat region
    // (the flat is derived from the part's surfaces; this changes the derived data the exporter
    // is handed, it is never written back). This tests the surface_dxf export route, not a
    // claim about ordinary sketch-command or saved-design reachability.
    let session = plate_with(&[]);
    let mut sheet = session.model.state().surface_sheets[0].clone();
    assert_eq!(sheet.regions.len(), 1);
    sheet.regions[0].outer = lp.clone();
    let flat = sheet.shown().regions;
    assert_eq!(flat.len(), 1);
    assert_eq!(flat[0].outer.segs.len(), lp.segs.len(), "the shown flat keeps every witness piece");
    assert_eq!(super::loop_circle(&flat[0].outer), Some((center, 8.0)));

    // Cam's written caller contract promises the same CIRCLE here. These are
    // expected old-caller oracles, not an observed RED/GREEN result.
    for style in [DxfPathStyle::Exact, DxfPathStyle::Arcs { tolerance_mm: 0.001 }] {
        let shapes = super::flat_loop_shapes(&flat[0].outer, style).expect("admitted legacy whole circle remains exportable");
        assert!(matches!(shapes.as_slice(), [DxfShape::Circle { c, r }] if *c == center && *r == 8.0));
    }
    let dxf = super::surface_dxf(&session, &sheet, &super::DxfOptions::default(), None)
        .expect("the real default flat-pattern exporter retains its whole-circle result");
    let es = entities(&dxf);
    assert_eq!((count(&es, "CIRCLE"), count(&es, "ARC"), count(&es, "LINE")), (1, 0, 0));
}

/// #17752: with `hardware_notes`, each press-in hardware hole is named in the DXF by a note beside
/// it on layer HARDWARE (`M3 nut`, a stud's length after it), 3 mm high, level with the hole and
/// just clear of its rim; layers on a single layer leave the notes out, and a sheet with no
/// hardware has no such layer. Without the option there are no notes and no layer.
#[test]
fn a_press_in_hardware_hole_is_noted_beside_it_on_its_own_layer() {
    let mut s = plate_with(&[]);
    assert!(!layer_table(&export(&mut s, json!({"hardware_notes": true}))).contains_key("HARDWARE"), "no hardware, no layer");
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 30, 2.5]}));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 30, 2.5]}));
    run(&mut s, "solid.hole", json!({"position": [50, 10, 2.5], "diameter": 3}));
    let unasked = export(&mut s, json!({}));
    assert!(!layer_table(&unasked).contains_key("HARDWARE") && entities(&unasked).iter().all(|e| e.0 != "TEXT"), "notes are asked for");
    let dxf = export(&mut s, json!({"hardware_notes": true}));
    let all = entities(&dxf);
    let notes: Vec<&Entity> = all.iter().filter(|e| e.0 == "TEXT").collect();
    assert!(notes.iter().all(|e| layer_of(e) == "HARDWARE"), "{notes:?}");
    let mut texts: Vec<String> = notes.iter().map(|e| encoded_text(e)).collect();
    texts.sort();
    assert_eq!(texts, ["M3 nut", "M4 stud 10 mm"], "the plain hole has no note");
    assert_eq!(layer_table(&dxf).get("HARDWARE"), Some(&(8, "Continuous".to_string())));
    let circles: Vec<(Vec2, f64)> = all.iter().filter_map(|e| if let DxfShape::Circle { c, r } = &e.1 { Some((*c, *r)) } else { None }).collect();
    assert_eq!(circles.len(), 3);
    for note in &notes {
        assert_eq!(note_layout(note), (3.0, 0.0));
        let at = second_point(note);
        let beside = circles.iter().any(|(c, r)| at.dist(*c + Vec2::new(r + 1.5, -1.5)) < 1e-9);
        assert!(beside, "{} is beside no hole: {at:?} {circles:?}", encoded_text(note));
    }
    // The note's height is the caller's, as a bend note's is.
    let tall = entities(&export(&mut s, json!({"hardware_notes": true, "note_height": 5})));
    assert!(tall.iter().filter(|e| e.0 == "TEXT").all(|e| note_layout(e).0 == 5.0));
    // On a single layer a note would sit with the cut contours: none.
    let single = export(&mut s, json!({"hardware_notes": true, "layers": "single"}));
    assert!(entities(&single).iter().all(|e| e.0 != "TEXT") && !layer_table(&single).contains_key("HARDWARE"));
}

/// The file for a shop (#17752): a sheet with press-in hardware, exported with the default options,
/// gives what the same sheet gives with plain holes of the hardware's size and nothing else: the
/// same layers and entities, the mounting holes as circles, no HARDWARE layer and no note texts.
/// Showing its purchased parts keeps the sheet's STEP the same too.
#[test]
fn a_sheet_with_press_in_hardware_exports_only_the_sheet_and_its_holes() {
    let mut with = plate_with(&[]);
    run(&mut with, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 30, 2.5], "show_part": true}));
    run(&mut with, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 30, 2.5], "show_part": true}));
    // One sheet and one body per mounting hole: 1 + 2 = 3, with no extra shop contours.
    assert_eq!(with.model.state().bodies.len(), 3);
    let mut hidden = plate_with(&[]);
    run(&mut hidden, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 30, 2.5]}));
    run(&mut hidden, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 30, 2.5]}));
    assert_eq!(hidden.model.state().bodies.len(), 1);
    let listed = run(&mut with, "sheet.flat_pattern", json!({}))["hardware"].as_array().cloned().unwrap_or_default();
    let diameters: Vec<f64> = listed.iter().filter_map(|h| h["hole_diameter"].as_f64()).collect();
    assert_eq!(diameters.len(), 2, "{listed:?}");
    let mut without = plate_with(&[]);
    for (d, at) in diameters.iter().zip([[30.0, 30.0, 2.5], [70.0, 30.0, 2.5]]) {
        run(&mut without, "solid.hole", json!({"position": at, "diameter": d}));
    }
    let (dxf, plain) = (export(&mut with, json!({})), export(&mut without, json!({})));
    assert_eq!(layer_table(&dxf), layer_table(&plain));
    assert!(!layer_table(&dxf).contains_key("HARDWARE"));
    let (a, b) = (entities(&dxf), entities(&plain));
    let shapes = |es: &[Entity]| es.iter().map(|e| (e.0.clone(), e.1.clone(), e.2.clone())).collect::<Vec<_>>();
    assert_eq!(shapes(&a), shapes(&b));
    assert_eq!(shapes(&a), shapes(&entities(&export(&mut hidden, json!({})))));
    assert_eq!(count(&a, "CIRCLE"), 2, "the mounting holes are plain circles");
    assert!(a.iter().all(|e| e.0 != "TEXT"), "no note texts");
    assert!(!dxf.contains("nut") && !dxf.contains("stud") && !dxf.contains("HARDWARE"));
    // STEP: the two generated parts are omitted. Its data section (the header holds the time)
    // is the same with bodies shown, hidden, or with plain mounting holes.
    let step = |s: &mut Session, name: &str, command: &str, mut options: Value, omitted: usize| {
        // The same file name in a folder of its own: the STEP product is named after the file.
        let dir = std::env::temp_dir().join(format!("solidcraft-pih-{}-{name}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("sheet.step");
        options["path"] = json!(path.to_string_lossy());
        let reply = run(s, command, options);
        assert_eq!(reply["hardware_bodies_omitted"], json!(omitted), "{reply}");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        text.split_once("DATA;").map(|(_, data)| data.to_string()).unwrap_or(text)
    };
    let (with_step, plain_step) =
        (step(&mut with, "with", "file.export_step", json!({}), 2), step(&mut without, "plain", "file.export_step", json!({}), 0));
    assert!(!with_step.is_empty());
    assert_eq!(with_step, plain_step);
    assert_eq!(with_step, step(&mut hidden, "hidden", "file.export_step", json!({}), 0));
    // The generic export and each built-in STEP presentation use the same exclusion rule.
    for (command, options) in [
        ("file.export", json!({})),
        ("file.export_step", json!({"structure": "products"})),
        ("file.export_step", json!({"persistent_face_names": true})),
        ("file.export_step", json!({"pmi": true})),
        ("file.export_step", json!({"bodies": [with.model.state().surface_sheets[0].body.clone()]})),
    ] {
        assert_eq!(step(&mut with, "on", command, options.clone(), 2), step(&mut hidden, "off", command, options, 0), "{command}");
    }
}

/// With no body selection a two-placement assembly exports two holed sheets and omits two
/// nuts. Each sheet's volume is 100*60*2.5 - pi*(4.25/2)^2*2.5; its one nut adds nothing.
#[test]
fn a_sheet_assembly_and_exports_on_save_leave_out_press_in_parts() {
    let assembly = |show_part| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Bracket"}));
        let mut s = plate_in(s, &[]);
        run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [31, 27, 2.5], "show_part": show_part}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Bracket", "translate": [0, 90, 0]}));
        s
    };
    let mut shown = assembly(true);
    let mut hidden = assembly(false);
    let folder = tempfile::tempdir().unwrap();
    let data = |s: &mut Session, command: &str, label: &str, omitted: usize| {
        let path = folder.path().join(label).join("sheet.step");
        let reply = run(s, command, json!({"path": path}));
        assert_eq!(reply["hardware_bodies_omitted"], json!(omitted), "{reply}");
        let mut read = Session::default();
        run(&mut read, "file.insert_step", json!({"path": path, "up": "z", "link": false}));
        let world = read.world_state().unwrap();
        assert_eq!(world.bodies.len(), 2, "only the two sheet placements");
        let expected = 100.0 * 60.0 * 2.5 - PI * 2.125 * 2.125 * 2.5;
        for body in &world.bodies {
            let volume = solidcraft_kernel::measure_mass(&body.body).unwrap().volume;
            assert!((volume - expected).abs() < 1e-6, "{volume} vs {expected}");
        }
        let text = std::fs::read_to_string(path).unwrap();
        text.split_once("DATA;").unwrap().1.to_owned()
    };
    for command in ["file.export_step", "file.export"] {
        assert_eq!(data(&mut shown, command, "on", 2), data(&mut hidden, command, "off", 0));
    }
    let save = |s: &mut Session, label: &str, omitted: u64| {
        let into = folder.path().join(label);
        std::fs::create_dir_all(&into).unwrap();
        let path = into.join("sheet.sc");
        let reply = run(s, "file.save_as", json!({"path": path, "also_export": ["step"], "cache": false}));
        let exported = &reply["also_exported"][0];
        assert!(exported.get("error").is_none(), "{reply}");
        assert_eq!(exported["hardware_bodies_omitted"].as_u64().unwrap_or(0), omitted, "{reply}");
        let text = std::fs::read_to_string(path.with_extension("step")).unwrap();
        text.split_once("DATA;").unwrap().1.to_owned()
    };
    assert_eq!(save(&mut shown, "save-on", 2), save(&mut hidden, "save-off", 0));
}

// FR-13: the relief a segment asks for at the junction after it (`segments[].relief`). The sheet's
// surfaces are the definition: the relief is a cut of the sheet across the junction (a notch) or
// the junction's own slit (a tear), and the flat pattern, the bend table, the folded body and the
// DXF are all derived from it. Every test below is a closed form: the 2 mm rule of `sheet_of_2mm`
// (R 1, K 0.5, relief 2 wide and 1 deep) on the 100 x 60 plate bends 90 degrees with a setback of
// R + T = 3 mm and an allowance of pi, so a 20 mm flange has a leg of 17 mm and the flat has its
// bend lines at y = 3 and its far edge at y = 3 - (pi + 17), seen as the flat pattern is read.

/// The lines of the flat's outlines, as the flat pattern draws them.
fn flat_lines(s: &Session) -> Vec<(Vec2, Vec2)> {
    s.model.state().surface_sheets[0]
        .shown()
        .regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
        .flat_map(|l| l.segs.iter())
        .filter_map(|s| match *s {
            Seg2::Line { a, b } => Some((a, b)),
            _ => None,
        })
        .collect()
}

/// Whether `lines` hold the segment `a`-`b`, drawn either way round the material.
fn drawn(lines: &[(Vec2, Vec2)], a: Vec2, b: Vec2) -> bool {
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
    lines.iter().any(|&(p, q)| (near(p, a) && near(q, b)) || (near(p, b) && near(q, a)))
}

/// The flat's area, in the flat pattern's regions.
fn flat_area(s: &Session) -> f64 {
    s.model.state().surface_sheets[0].shown().regions.iter().map(|r| r.area()).sum()
}

/// The lines the DXF writes on the outline layer.
fn outline_lines(s: &mut Session) -> Vec<(Vec2, Vec2)> {
    entities(&export(s, json!({}))).iter().filter(|e| e.0 == "LINE" && layer_of(e) == "OUTLINE").map(|e| (first_point(e), second_point(e))).collect()
}

/// The slits of the flat, each as a segment (the junction cuts with no width).
fn slits(s: &Session) -> Vec<(Vec2, Vec2)> {
    s.model.state().surface_sheets[0].shown().slits.iter().map(|&[a, b]| (a, b)).collect()
}

/// Two 20 mm stretches of one edge of the plate that bend to opposite sides, the first asking for
/// `relief` at the junction at x = 50.
fn relieved_pair(relief: Value) -> Session {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false,"relief":relief},
            {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    s
}

/// A segment's relief notches the junction after it, in the flat pattern and in the DXF: the notch
/// is centred on the junction, the relief width across, from the relief depth before the inner bend
/// line out to the nearer far edge. The zero-width junction cut is gone: the notch parts the two
/// stretches and a cutter can follow it.
///
/// Closed forms. The notch is x 49 to 51 and y 4 to `far` = 3 - (pi + 17): it takes 1 mm of the
/// plate, the bend's pi and the 17 mm leg, 2 x (pi + 18) in all. The flat is the plate less its
/// setback strip plus two 20 mm flanges of 100 mm, 6000 - 300 + 100 (pi + 17), less the notch:
/// 7364 + 98 pi = 7671.8760800518 mm2. Each bend loses half the width at that end: 50 - 1 = 49 mm.
/// The folded part weighs the flat's area times the 2 mm thickness, 15343.7521601036 mm3.
#[test]
fn a_segment_junction_relief_notches_the_flat_pattern_and_the_dxf() {
    let mut s = relieved_pair(json!({"shape":"rectangular"}));
    let far = 3.0 - (PI + 17.0);
    let (ld, rd) = (Vec2::new(49.0, 4.0), Vec2::new(51.0, 4.0));
    let (lf, rf) = (Vec2::new(49.0, far), Vec2::new(51.0, far));
    let lines = flat_lines(&s);
    // The notch's three lines: its far end is the far edge, so it has none there.
    for (a, b) in [(ld, rd), (lf, ld), (rf, rd)] {
        assert!(drawn(&lines, a, b), "the flat pattern has no notch line {a:?} to {b:?}: {lines:?}");
    }
    // The zero-width junction cut at x = 50 is gone: the notch parts the material instead.
    assert!(slits(&s).is_empty(), "the blank still carries the junction slit: {:?}", slits(&s));
    assert!(!drawn(&lines, Vec2::new(50.0, 3.0), Vec2::new(50.0, far)), "a line runs down the notch's middle");
    let area = flat_area(&s);
    assert!((area - (7364.0 + 98.0 * PI)).abs() < 1e-6, "flat area {area}");
    // Both bends end at the notch's sides: they lose half its width at that end.
    let bends = s.model.state().surface_sheets[0].bend_infos();
    assert_eq!(bends.len(), 2, "{bends:?}");
    for b in &bends {
        assert!((b.length - 49.0).abs() < 1e-6, "bend length {} of {bends:?}", b.length);
        assert!((b.allowance - PI).abs() < 1e-9 && (b.angle_deg - 90.0).abs() < 1e-9 && (b.radius - 1.0).abs() < 1e-9, "{b:?}");
    }
    // The DXF writes the same three lines on OUTLINE, and no junction cut.
    let outline = outline_lines(&mut s);
    for (a, b) in [(ld, rd), (lf, ld), (rf, rd)] {
        assert!(drawn(&outline, a, b), "the DXF has no notch line {a:?} to {b:?}: {outline:?}");
    }
    assert!(!drawn(&outline, Vec2::new(50.0, 3.0), Vec2::new(50.0, far)), "the DXF still has the junction cut: {outline:?}");
    // The folded part loses the same material: its volume is the flat area times the thickness.
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    assert!((volume - 2.0 * (7364.0 + 98.0 * PI)).abs() < 1e-6, "volume {volume}");
    // `straight` is the same rectangle.
    let straight = relieved_pair(json!({"shape":"straight"}));
    assert!((flat_area(&straight) - area).abs() < 1e-9, "straight and rectangular cut the same footprint");
}

/// Two stretches of different angles (a 90 degree 20 mm and a 45 degree 15 mm) that both bend up:
/// with no relief nothing is cut at their junction, and each bend is clamped by the other's
/// material. A relief clears both bend lines: its deep end is the deeper bend line less the depth,
/// its outer end the nearer far edge, and the 90 degree stretch keeps a tongue below the 45 degree
/// stretch's far edge.
///
/// Closed forms: the 45 degree stretch's setback is (R + T) tan(22.5 deg) = 3 tan(pi/8) =
/// 1.2426406871192852, its allowance is pi/4 x 2 = pi/2 (a quarter of the neutral circle's half
/// turn, radius R + K T = 2) and its leg is 15 less the setback, so its far edge lies at
/// setback - (pi/2 + leg) = -14.085514952556325. The 90 degree bend line (y = 3) is the deeper one.
#[test]
fn a_two_setback_junction_relief_clears_both_bend_lines() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"straight"}},
            {"from":0.5,"to":1,"angle":"45 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    let setback = 3.0 * (PI / 8.0).det_tan();
    let step = setback - (PI / 2.0 + (15.0 - setback));
    assert!((step - -14.085514952556325).abs() < 1e-9, "the far edge of the 45 degree stretch is at {step}");
    let (ld, rd) = (Vec2::new(49.0, 4.0), Vec2::new(51.0, 4.0));
    let (lf, rf) = (Vec2::new(49.0, step), Vec2::new(51.0, step));
    let lines = flat_lines(&s);
    for (a, b) in [(ld, rd), (lf, ld), (rf, rd)] {
        assert!(drawn(&lines, a, b), "no notch line {a:?} to {b:?}: {lines:?}");
    }
    // The notch opens at the 45 degree stretch's far edge, the nearer one: no line across the whole
    // of it, only across the 90 degree stretch's half.
    assert!(!drawn(&lines, lf, rf), "the notch's end at the far edge is drawn across both stretches: {lines:?}");
    let (tongue_tip, tongue_side) = (Vec2::new(50.0, 3.0 - (PI + 17.0)), Vec2::new(50.0, step));
    assert!(drawn(&lines, tongue_tip, tongue_side), "the tongue below the 45 degree far edge is missing: {lines:?}");
    assert!(drawn(&lines, Vec2::new(50.0, step), Vec2::new(49.0, step)), "the tongue's side is missing: {lines:?}");
}

/// A `tear` relief is the junction's own cut, deepened into the parent panel: the slit starts the
/// relief depth before the inner bend line instead of on it, and it still parts the two stretches.
/// It takes nothing out: the flat is 5700 + 100 (pi + 17) = 7400 + 100 pi mm2, as without it.
#[test]
fn a_tear_junction_relief_deepens_the_junction_cut() {
    let s = relieved_pair(json!({"shape":"tear"}));
    let far = 3.0 - (PI + 17.0);
    assert!(drawn(&slits(&s), Vec2::new(50.0, 4.0), Vec2::new(50.0, far)), "the tear does not run from 1 mm into the plate: {:?}", slits(&s));
    assert_eq!(slits(&s).len(), 1);
    let area = flat_area(&s);
    assert!((area - (7400.0 + 100.0 * PI)).abs() < 1e-6, "flat area {area}");
    // The DXF writes it, out along the cut and back, on the outline.
    let mut s = s;
    let outline = outline_lines(&mut s);
    assert!(drawn(&outline, Vec2::new(50.0, 4.0), Vec2::new(50.0, far)), "the DXF has no tear: {outline:?}");
    // Unfolding builds the part with the slit in it.
    run(&mut s, "sheet.unfold", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
}

/// An `obround` relief ends in a half round of half its width, centred on the inner bend line at
/// the rule's defaults (width 2, depth 1): the flat pattern and the DXF carry one arc there, of
/// radius 1 about (50, 3), on the outline.
#[test]
fn an_obround_junction_relief_ends_in_an_arc() {
    let mut s = relieved_pair(json!({"shape":"obround","depth":"1 mm"}));
    let arcs: Vec<(Vec2, f64)> = s.model.state().surface_sheets[0]
        .shown()
        .regions
        .iter()
        .flat_map(|r| r.outer.segs.iter())
        .filter_map(|s| match *s {
            Seg2::Arc { center, radius, .. } => Some((center, radius)),
            _ => None,
        })
        .collect();
    assert_eq!(arcs.len(), 1, "{arcs:?}");
    assert!(arcs[0].0.dist(Vec2::new(50.0, 3.0)) < 1e-6 && (arcs[0].1 - 1.0).abs() < 1e-6, "arc {arcs:?}");
    // The notch's area is 2 x (pi + 17) + (pi / 2) of the half round... : the straight part from the
    // arc's centre (y = 3) to the far edge is 2 x (pi + 17), and the half round pi r^2 / 2 = pi / 2.
    let area = flat_area(&s);
    assert!((area - (7714.159265358979 - 2.0 * (PI + 17.0) - PI / 2.0)).abs() < 1e-6, "flat area {area}");
    // The DXF: one arc on OUTLINE, about the same point.
    let es = entities(&export(&mut s, json!({})));
    let arcs: Vec<(Vec2, f64)> = es
        .iter()
        .filter(|e| e.0 == "ARC" && layer_of(e) == "OUTLINE")
        .map(|e| match &e.1 {
            DxfShape::Arc { c, r, .. } => (*c, *r),
            other => panic!("expected arc: {other:?}"),
        })
        .collect();
    assert_eq!(arcs.len(), 1, "{arcs:?}");
    assert!(arcs[0].0.dist(Vec2::new(50.0, 3.0)) < 1e-6 && (arcs[0].1 - 1.0).abs() < 1e-6, "{arcs:?}");
}

/// A saved design's segment relief survives a save and a reload, and a design saved without one
/// rebuilds exactly as it did before the field existed: its JSON carries no `relief` key, reads
/// back byte for byte and builds the same flat.
#[test]
fn a_segment_relief_survives_a_save_and_a_design_without_one_rebuilds_identical() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    let plain = s.doc.to_json();
    assert!(!plain.contains("\"relief\""), "a design without a relief writes one: {plain}");
    let reloaded = solidcraft_doc::Document::from_json(&plain).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(reloaded.to_json(), plain, "a design without a relief does not round-trip byte for byte");
    let mut reopened = Session::new(reloaded);
    let loops_of = |s: &mut Session| -> Vec<Vec<(u64, u64)>> {
        s.model.state().surface_sheets[0]
            .shown()
            .regions
            .iter()
            .map(|r| r.outer.ccw().polyline(1e-3).iter().map(|p| (p.x.to_bits(), p.y.to_bits())).collect())
            .collect()
    };
    assert_eq!(loops_of(&mut reopened), loops_of(&mut s), "the reopened plain design builds a different flat pattern");
    // With one: the key is saved, and the design reads back and builds the same part. The notch is
    // 3 wide and 0.5 deep, so it takes 3 x (0.5 + pi + 12) from the 15 mm stretch's nearer far edge.
    let mut with = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut with,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"straight","width":"3 mm","depth":"0.5 mm"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    let saved = with.doc.to_json();
    assert!(saved.contains("\"relief\""), "the relief is not saved: {saved}");
    let built = flat_area(&with);
    // 5700 + 50 (pi + 17) + 50 (pi + 12) - 3 (0.5 + pi + 12)
    let want = 5700.0 + 50.0 * (PI + 17.0) + 50.0 * (PI + 12.0) - 3.0 * (0.5 + PI + 12.0);
    assert!((built - want).abs() < 1e-6, "flat area {built}, closed form {want}");
    let mut again = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
    assert!((flat_area(&again) - built).abs() < 1e-9, "reopened {} vs {built}", flat_area(&again));
    assert_eq!(again.doc.to_json(), saved, "the saved relief reads back as it was");
    let _ = &mut again;
}

/// A junction relief on stretches that sit on a flange's edge cuts the panel the junction's bends
/// stand on, the parent flange's panel, not the plate: the deep-end strip comes out of the flange
/// in the flat pattern and the folded body alike.
///
/// Closed forms: the flange runs from its bend line at y = 3 through the bend's pi and its 17 mm
/// leg to y = 3 - (pi + 17); the stretches' bends stand 3 mm in from that far edge, their bend
/// line at y = -(pi + 11), so the notch's deep end (1 mm) is at y = -(pi + 10). The 15 mm stretch
/// is the nearer: its far edge is its bend's pi and 12 mm leg past that line. The notch is 2 mm
/// wide and 1 + pi + 12 long, 2 (13 + pi) of area.
#[test]
fn a_junction_relief_on_a_flange_owned_edge_cuts_the_parent_panel() {
    let build = |relief: Option<Value>| {
        let mut s = plate_in(sheet_of_2mm(), &[]);
        run(&mut s, "sheet.flange", json!({"type":"edge","edges":[{"point":[50,0,2]}],"height":"20 mm","angle":"90 deg"}));
        let mut notched = json!({"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"});
        if let Some(r) = relief {
            notched["relief"] = r;
        }
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[50.0, 2.0, 20.0],"segments":[
                notched,
                {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg"}),
        );
        s
    };
    let plain = build(None);
    let mut with = build(Some(json!({"shape":"straight"})));
    let tangent = 3.0 - (PI + 17.0) + 3.0;
    let (deep, far) = (tangent + 1.0, tangent - (PI + 12.0));
    let removed = 2.0 * (1.0 + PI + 12.0);
    let (before, after) = (flat_area(&plain), flat_area(&with));
    assert!((before - after - removed).abs() < 1e-6, "the notch takes {} mm2 of the flat, not {removed}", before - after);
    let lines = flat_lines(&with);
    for (a, b) in
        [(Vec2::new(49.0, deep), Vec2::new(51.0, deep)), (Vec2::new(49.0, far), Vec2::new(49.0, deep)), (Vec2::new(51.0, far), Vec2::new(51.0, deep))]
    {
        assert!(drawn(&lines, a, b), "the flat pattern has no notch line {a:?} to {b:?}: deep end at y {deep}, far edge at y {far}: {lines:?}");
    }
    let outline = outline_lines(&mut with);
    for (a, b) in [(Vec2::new(49.0, deep), Vec2::new(51.0, deep)), (Vec2::new(49.0, far), Vec2::new(49.0, deep))] {
        assert!(drawn(&outline, a, b), "the DXF has no notch line {a:?} to {b:?}: {outline:?}");
    }
    // The folded body weighs the flat: its volume is the flat area times 2 mm.
    let volume = run(&mut with, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    assert!((volume - after * 2.0).abs() < 1e-6, "volume {volume} vs flat area {after} x 2 mm");
}

/// A `tear` on a junction of two stretches that bend the same way parts the blank there: the slit
/// runs from the relief depth before the inner bend line out to the nearer far edge, from y = 4 to
/// y = 3 - (pi + 12) for 20 mm and 15 mm stretches. Without a tear same-side stretches stay joined,
/// and the tear cuts nothing: the flat is 5700 + 50 (pi + 17) + 50 (pi + 12) as without it.
#[test]
fn a_tear_on_a_same_side_junction_cuts_the_slit() {
    let build = |tear: bool| {
        let mut s = plate_in(sheet_of_2mm(), &[]);
        let mut first = json!({"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false});
        if tear {
            first["relief"] = json!({"shape":"tear"});
        }
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
                first,
                {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm","flip":false}]}],
                "height":"20 mm","angle":"90 deg"}),
        );
        s
    };
    let (plain, mut with) = (build(false), build(true));
    assert!(slits(&plain).is_empty(), "a same-side junction stays joined: {:?}", slits(&plain));
    let (from, to) = (Vec2::new(50.0, 4.0), Vec2::new(50.0, 3.0 - (PI + 12.0)));
    assert_eq!(slits(&with).len(), 1, "{:?}", slits(&with));
    assert!(drawn(&slits(&with), from, to), "a same-side tear is not cut from {from:?} to {to:?}: {:?}", slits(&with));
    let want = 5700.0 + 50.0 * (PI + 17.0) + 50.0 * (PI + 12.0);
    assert!((flat_area(&with) - want).abs() < 1e-6 && (flat_area(&plain) - want).abs() < 1e-6, "{} / {}", flat_area(&with), flat_area(&plain));
    run(&mut with, "sheet.unfold", json!({}));
    let errors: Vec<String> = with.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "unfold: {errors:?}");
}

/// Undo of a flange that carries a junction relief takes the relief and its geometry with it: the
/// flat pattern is the plate again (6000 mm2), with no notch and no junction.
#[test]
fn undoing_a_flange_takes_its_junction_relief_with_it() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    let plain = flat_area(&s);
    assert!((plain - 6000.0).abs() < 1e-9, "{plain}");
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50,0,2],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"rectangular"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"20 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    let notch = |s: &Session| drawn(&flat_lines(s), Vec2::new(49.0, 4.0), Vec2::new(51.0, 4.0));
    assert!((flat_area(&s) - (7364.0 + 98.0 * PI)).abs() < 1e-6, "the relief is not cut: {}", flat_area(&s));
    assert!(notch(&s), "the notch's deep end is missing");
    run(&mut s, "edit.undo", json!({}));
    let sheet = &s.model.state().surface_sheets[0];
    assert!(sheet.sheet.cuts.is_empty() && sheet.junctions.is_empty(), "undo leaves the relief behind: {} cuts", sheet.sheet.cuts.len());
    assert!(!notch(&s), "the notch is still in the flat pattern");
    assert!((flat_area(&s) - plain).abs() < 1e-9, "the flat pattern is {} after the undo, the plate was {plain}", flat_area(&s));
}

/// A relief deeper than the material inboard of the junction refuses, naming the segment: past the
/// parent panel's inner end the notch would run into the parent's own bend zone, which is no panel,
/// so the deep end could not be cut where it was asked. The flange's leg is 17 mm and the stretches'
/// bend line sits 3 mm inside its far edge, so 14 mm of it lies inboard of the junction.
#[test]
fn a_junction_relief_deeper_than_the_parent_panel_refuses_naming_the_segment() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(&mut s, "sheet.flange", json!({"type":"edge","edges":[{"point":[50,0,2]}],"height":"20 mm","angle":"90 deg"}));
    let before = s.doc.to_json();
    let error = s
        .execute(
            "sheet.flange",
            &json!({"type":"edge","edges":[{"point":[50.0, 2.0, 20.0],"segments":[
                {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"straight","depth":"15 mm"}},
                {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg"}),
        )
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("edges[0].segments[0].relief: a depth of 15.000 mm is deeper than the material inboard of the junction (14.000 mm)"),
        "{error}"
    );
    assert_eq!(s.doc.to_json(), before, "the refused feature changed the design");
}

/// What `sheet.flange` refuses with when `tear` is asked on `edge` of the plate, after `earlier`
/// features have been made. The refusal names the segment and says the blank would part.
fn refused_tear(s: &mut Session, params: Value) {
    let before = s.doc.to_json();
    let error = s.execute("sheet.flange", &params).unwrap_err().to_string();
    assert!(error.contains("edges[0].segments[0].relief"), "{error}");
    assert!(error.contains("it would part the blank"), "{error}");
    assert_eq!(s.doc.to_json(), before, "the refused feature changed the design");
}

/// A tear whose depth reaches the blank's own edge inboard of the junction runs from boundary to
/// boundary, so the blank would come apart: it refuses, naming the segment. The plate is 60 mm
/// deep and the bend line 3 mm in, so 57 mm of plate lies inboard and a 57 mm tear ends on that
/// edge exactly.
#[test]
fn a_tear_reaching_the_edge_inboard_of_the_junction_refuses_naming_the_segment() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    refused_tear(
        &mut s,
        json!({"type":"edge","edges":[{"point":[50.0, 0.0, 2.0],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"tear","depth":"57 mm"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
}

/// A tear that reaches a bend zone inboard of the junction is cut: the material runs on through
/// that bend, so the blank is not parted. A flange on the far edge of the 60 mm plate trims it to
/// 54 mm inboard of the junction, so a 54 mm tear reaches that bend line exactly (y = 57) and the
/// slit runs from there out to the nearer far edge, y = 3 - (pi + 12).
#[test]
fn a_tear_reaching_a_bend_zone_inboard_of_the_junction_is_cut() {
    let build = |tear: bool| {
        let mut s = plate_in(sheet_of_2mm(), &[]);
        run(&mut s, "sheet.flange", json!({"type":"edge","edges":[{"point":[50,60,2]}],"height":"20 mm","angle":"90 deg"}));
        let mut first = json!({"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"});
        first["relief"] = if tear { json!({"shape":"tear","depth":"54 mm"}) } else { json!({"shape":"notch"}) };
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[50.0, 0.0, 2.0],"segments":[
                first,
                {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg"}),
        );
        s
    };
    let (with, plain) = (build(true), build(false));
    assert_eq!(with.model.state().surface_sheets[0].shown().regions.len(), 1, "the tear parted the blank at a bend zone");
    let (from, to) = (Vec2::new(50.0, 57.0), Vec2::new(50.0, 3.0 - (PI + 12.0)));
    assert!(drawn(&slits(&with), from, to), "no slit from {from:?} to {to:?}: {:?}", slits(&with));
    assert!((flat_area(&with) - flat_area(&plain)).abs() < 1e-9, "the tear changed the flat area");
}

/// A tear on a stretch that hangs off a flange reaches that flange panel's inner end, where the
/// material runs on through the parent's own bend zone, so the tear is cut and the blank stays one
/// piece. The panel holds 14 mm inboard of the junction (its 17 mm leg less the 3 mm setback) and
/// the tear is exactly that deep: the slit runs from y = 3 - pi (the leg's inner end) out to the
/// nearer far edge, y = -(pi + 11) - (pi + 12).
#[test]
fn a_tear_reaching_a_flange_panels_edge_is_cut() {
    let build = |tear: bool| {
        let mut s = plate_in(sheet_of_2mm(), &[]);
        run(&mut s, "sheet.flange", json!({"type":"edge","edges":[{"point":[50,0,2]}],"height":"20 mm","angle":"90 deg"}));
        let mut first = json!({"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"});
        first["relief"] = if tear { json!({"shape":"tear","depth":"14 mm"}) } else { json!({"shape":"notch"}) };
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[{"point":[50.0, 2.0, 20.0],"segments":[
                first,
                {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
                "height":"20 mm","angle":"90 deg"}),
        );
        s
    };
    let (with, plain) = (build(true), build(false));
    assert_eq!(with.model.state().surface_sheets[0].shown().regions.len(), 1, "the tear parted the blank at the parent panel's edge");
    assert!((flat_area(&with) - flat_area(&plain)).abs() < 1e-9, "the tear changed the flat area");
    let (from, to) = (Vec2::new(50.0, 3.0 - PI), Vec2::new(50.0, -(PI + 11.0) - (PI + 12.0)));
    assert!(drawn(&slits(&with), from, to), "no slit from {from:?} to {to:?}: {:?}", slits(&with));
}

/// A hole whose boundary passes through the point a tear reaches does not make the tear safe: the
/// deep end still lies on the blank's outer edge, where the slit already ends, so the blank parts
/// and the tear refuses. The circle is centred on the plate's far edge, so it passes through
/// (50, 60), where a 57 mm tear ends.
#[test]
fn a_tear_reaching_a_hole_that_touches_the_edge_refuses_naming_the_segment() {
    let mut s = plate_in(sheet_of_2mm(), &[("sketch.circle.center", json!({"center":[45,60],"radius":5}))]);
    refused_tear(
        &mut s,
        json!({"type":"edge","edges":[{"point":[50.0, 0.0, 2.0],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"tear","depth":"57 mm"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
}

/// Two tears from opposing edges, neither deep enough to part anything alone, whose slits overlap
/// in the middle (27 to 33 of the plate's 60) together cut the blank in two: the second refuses.
#[test]
fn two_tears_from_opposing_edges_that_overlap_refuse_the_second() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50.0, 0.0, 2.0],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"tear","width":"2 mm","depth":"30 mm"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    refused_tear(
        &mut s,
        json!({"type":"edge","edges":[{"point":[50.0, 60.0, 2.0],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":true,"relief":{"shape":"tear","width":"2 mm","depth":"30 mm"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm","flip":true}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
}

/// A 54 mm tear whose slit tip stops at y = 57, then an unrelieved opposite-side junction on the
/// far edge whose own cut starts at y = 57: together they run the whole width and part the blank,
/// so the second feature refuses though it asked for no relief.
#[test]
fn a_tear_meeting_an_unrelieved_junction_from_the_other_side_refuses() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50.0, 0.0, 2.0],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"tear","width":"2 mm","depth":"54 mm"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    let before = s.doc.to_json();
    let error = s
        .execute(
            "sheet.flange",
            &json!({"type":"edge","edges":[{"point":[50.0, 60.0, 2.0],"segments":[
                {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false},
                {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm","flip":true}]}],
                "height":"20 mm","angle":"90 deg"}),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("part the blank"), "{error}");
    assert_eq!(s.doc.to_json(), before, "the refused feature changed the design");
}

#[test]
fn a_notch_cannot_hide_a_tear_parting_the_blank() {
    let mut s = plate_in(sheet_of_2mm(), &[]);
    run(
        &mut s,
        "sheet.flange",
        json!({"type":"edge","edges":[{"point":[50.0, 0.0, 2.0],"segments":[
            {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","relief":{"shape":"tear","width":"2 mm","depth":"54 mm"}},
            {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm"}]}],
            "height":"20 mm","angle":"90 deg"}),
    );
    let before = s.doc.to_json();
    let error = s
        .execute(
            "sheet.flange",
            &json!({"type":"edge","edges":[{"point":[50.0, 60.0, 2.0],"segments":[
                {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false,"relief":{"shape":"notch"}},
                {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm","flip":true}]}],
                "height":"20 mm","angle":"90 deg"}),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("part the blank"), "{error}");
    assert_eq!(s.doc.to_json(), before, "the refused feature changed the design");
}

/// A mirrored copy of a relieved sheet carries the relief: the copy's flat is the source's mirrored
/// in the plane, so the notch is the same size and its tear (here) the same slit, turned over.
#[test]
fn a_mirrored_sheet_copy_keeps_its_junction_relief() {
    let mut s = relieved_pair(json!({"shape":"tear"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": "YZ"}));
    let sheets = s.model.state().surface_sheets.len();
    assert_eq!(sheets, 2, "the copy is a sheet metal body");
    let source = slits(&s);
    let copy: Vec<(Vec2, Vec2)> = s.model.state().surface_sheets[1].shown().slits.iter().map(|&[a, b]| (a, b)).collect();
    assert_eq!(source.len(), 1);
    assert_eq!(copy.len(), 1, "the copy lost the tear: {copy:?}");
    let len = |(a, b): (Vec2, Vec2)| a.dist(b);
    assert!((len(source[0]) - len(copy[0])).abs() < 1e-9, "{source:?} vs {copy:?}");
    assert!((len(copy[0]) - (1.0 + PI + 17.0)).abs() < 1e-9, "the tear is 1 mm deeper than the bend line: {copy:?}");
}

/// A split edge with a relief at its junction still closes its outer corner against another
/// edge's flange in the same feature: the relief is a cut at the junction, it does not reshape the
/// stretch's panel, so the corner at (100, 0) is the corner the same design has with no relief.
///
/// Closed forms. Both stretches of y = 0 bend up, 20 mm and 15 mm high (so they are two bends), and
/// the notch is x 49 to 51 from 1 mm past the bend line (y = 4) out to the nearer far edge, the
/// 15 mm stretch's at y = 3 - (pi + 12): 2 x (pi + 13) less flat. Every outline
/// line at x > 60, the closed corner included, is the same with and without the relief.
#[test]
fn a_relieved_split_edge_still_closes_its_outer_corner() {
    let design = |relief: Value| {
        let mut s = plate_in(sheet_of_2mm(), &[]);
        run(
            &mut s,
            "sheet.flange",
            json!({"type":"edge","edges":[
                {"point":[50,0,2],"segments":[
                    {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm","flip":false,"relief":relief},
                    {"from":0.5,"to":1,"angle":"90 deg","height":"15 mm","flip":false}]},
                {"point":[100,30,2]}],
                "height":"20 mm","angle":"90 deg"}),
        );
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        s
    };
    let plain = design(Value::Null);
    let relieved = design(json!({"shape":"rectangular"}));
    let took = flat_area(&plain) - flat_area(&relieved);
    assert!((took - 2.0 * (PI + 13.0)).abs() < 1e-6, "the relief took {took}");
    let east = |s: &Session| {
        let mut l: Vec<(Vec2, Vec2)> = flat_lines(s).into_iter().filter(|(a, b)| a.x > 60.0 && b.x > 60.0).collect();
        l.sort_by(|p, q| (p.0.x, p.0.y, p.1.x, p.1.y).partial_cmp(&(q.0.x, q.0.y, q.1.x, q.1.y)).unwrap_or(std::cmp::Ordering::Equal));
        l
    };
    let (a, b) = (east(&plain), east(&relieved));
    assert!(!a.is_empty());
    assert_eq!(a.len(), b.len(), "{a:?} vs {b:?}");
    for (p, q) in a.iter().zip(&b) {
        assert!(p.0.dist(q.0) < 1e-9 && p.1.dist(q.1) < 1e-9, "the corner moved: {p:?} vs {q:?}");
    }
}
