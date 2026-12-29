//! `surface.match`: rebuild a surface body's face so that one of its boundaries takes the place of
//! a picked edge chain of another body, repeating that body's shape along the seam up to a
//! requested continuity, while the boundary opposite it keeps its place. The target may also be a
//! sketch's curves, planar or 3D, which the boundary then runs along (#34058). The body keeps its
//! name: a match is a modify, like Trim, Extend and Fair.

use serde_json::Value;
use solidcraft_doc::{BodyName, Dir, FacePick, FeatureKind, MatchCurve, Position, SketchId};
use solidcraft_kernel::{Construction, Continuity};

use super::CommandSpec;
use super::features::{add_feature, sketch_id};
use super::surface::pick_on_body;
use crate::params::{bad, str_, vec3};
use crate::schema::features::FeatureResult;
use crate::schema::surface_match::{MatchCurveTarget, MatchSurfaceParams, MatchTarget};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<MatchSurfaceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("surface.match", "Match Surface", crate::checked!("surface.match", match_surface))
        .begins_edit()
        .at("SURFACE", "MODIFY")
        .icon("continuity")
        .contract(&CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(
            "body: surface name (the body whose face is rebuilt); faces?: [[x,y,z]] (points on that face, default: the body's first); target: body name (the body the seam must meet) | {sketch: id|name, curves: [curve ids], direction?: [x,y,z], surface?: body name, surface_face?: [x,y,z]} (planar or 3D sketch curves meeting end to end without corners: the rebuilt boundary runs along them, the face leaving them as it left the boundary it moves, or tangent to the direction, as if to the curves extruded along it, or to the surface body the curves lie on: to its face at surface_face, by default the one the rebuilt face runs on from best); edges: [[x,y,z]] (with a body as the target only: points on one edge chain of it, whose place the rebuilt boundary takes); order?: g1|g2|g3 (default g2: position and tangent plane, the curvature too, or how that curvature changes along the seam; a curve as the target sets it: g0, position, or g1 with a direction or a surface). The far boundary stays where it was, the face's holes, and notches cut into the two sides rebuilt between the ends, are cut again where they were (one that no longer fits is refused), so is a corner cut or notch at the far boundary (one that cannot be kept is left out, as before, and named in the reply's warning), and the body keeps its name",
        ),
];

/// `surface.match`: one face of `body` is rebuilt so that its boundary nearest the picked chain of
/// `target` lies on that chain and repeats the target's own shape there up to `order`, or runs
/// along the target's curves.
fn match_surface(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.match";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    if s.model.state().body(&body).is_none() {
        return Err(bad(cmd, format!("no body `{body}`")));
    }
    let target = MatchTarget::read(p.get("target").unwrap_or(&Value::Null)).map_err(|why| bad(cmd, why))?;
    if let MatchTarget::Body(target) = &target
        && s.model.state().body(target).is_none()
    {
        return Err(bad(cmd, format!("no body `{target}`")));
    }
    let mut faces: Vec<solidcraft_kernel::api::record::Vec3> =
        p.get("faces").and_then(Value::as_array).map(|a| a.iter().filter_map(vec3).collect()).unwrap_or_default();
    if faces.len() > 64 {
        return Err(bad(cmd, "too many points on the face to rebuild"));
    }
    let target = match target {
        MatchTarget::Body(target) => target,
        MatchTarget::Curve(curve) => return match_to_curve(s, p, body, faces, curve),
    };
    let mut edges: Vec<solidcraft_kernel::api::record::Vec3> =
        p.get("edges").and_then(Value::as_array).map(|a| a.iter().filter_map(vec3).collect()).unwrap_or_default();
    if edges.is_empty() || edges.len() > 10_000 {
        return Err(bad(cmd, "`edges` must list 1 to 10000 points on the target's edge chain"));
    }
    let order = match p.get("order") {
        None => Continuity::G2,
        Some(v) => crate::params::continuity(cmd, Some(v), "`order`", Construction::Match)?,
    };
    // The target is met as it is modelled in the body's frame, so the picks are taken there only
    // where the two are shown as one.
    let at_body = pick_on_body(s, &body, cmd)?;
    if let Some(m) = at_body
        && pick_on_body(s, &target, cmd)? == at_body
    {
        for point in faces.iter_mut().chain(&mut edges) {
            *point = solidcraft_doc::apply_point(&m, *point);
        }
    }
    add_feature(
        s,
        p,
        FeatureKind::SurfaceMatch {
            body: BodyName::from(body),
            faces: faces.into_iter().map(FacePick).collect(),
            target: Some(BodyName::from(target)),
            edges: edges.into_iter().map(Position).collect(),
            order,
            curve: None,
            turned_side: true,
        },
    )
}

/// [`match_surface`] with a sketch's curves as the target: the face of `body` at `faces` is rebuilt
/// so that its boundary nearest them runs along them, in position (g0), or tangent to the target's
/// direction or surface (g1).
fn match_to_curve(
    s: &mut Session,
    p: &Value,
    body: String,
    mut faces: Vec<solidcraft_kernel::api::record::Vec3>,
    target: MatchCurveTarget,
) -> Result<Value> {
    let cmd = "surface.match";
    if p.get("edges").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`edges` are a target body's: a curve as the target has none"));
    }
    let order = if target.direction.is_some() || target.surface.is_some() { Continuity::G1 } else { Continuity::G0 };
    if let Some(given) = p.get("order")
        && given.as_str().and_then(Continuity::parse) != Some(order)
    {
        return Err(bad(
            cmd,
            match order {
                Continuity::G0 => "`order`: a curve alone is met in position (g0); give `target.direction` or `target.surface` for g1",
                _ => "`order`: a curve with a direction or a surface is met tangent to it (g1)",
            },
        ));
    }
    let sketch = sketch_id(s, Some(&target.sketch), cmd, "target.sketch")?;
    let state = s.model.state();
    let solved = state.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch has not been solved"))?;
    if let Some(id) = target.curves.iter().find(|id| solved.sketch.curve_index(id).is_none() && solved.sketch.wire_index(id).is_none()) {
        return Err(bad(cmd, format!("no sketch curve `{id}`")));
    }
    if let Some(surface) = &target.surface {
        match state.body(surface) {
            None => return Err(bad(cmd, format!("no body `{surface}`"))),
            Some(_) if *surface == body => return Err(bad(cmd, "`target.surface` must be another body")),
            Some(_) => {}
        }
    }
    let mut surface_face = target.surface_face;
    if let (Some(surface), Some(point)) = (&target.surface, &mut surface_face)
        && let Some(m) = pick_on_body(s, surface, cmd)?
    {
        *point = solidcraft_doc::apply_point(&m, *point);
    }
    // The body is rebuilt where it is shown, and its picks are kept on it as it is modelled.
    if let Some(m) = pick_on_body(s, &body, cmd)? {
        for point in &mut faces {
            *point = solidcraft_doc::apply_point(&m, *point);
        }
    }
    let curve = MatchCurve {
        sketch: SketchId(sketch),
        curves: target.curves,
        direction: target.direction.map(Dir),
        surface: target.surface.map(BodyName::from),
        surface_face: surface_face.map(FacePick),
    };
    add_feature(
        s,
        p,
        FeatureKind::SurfaceMatch {
            body: BodyName::from(body),
            faces: faces.into_iter().map(FacePick).collect(),
            target: None,
            edges: Vec::new(),
            order,
            curve: Some(curve),
            turned_side: true,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use cad_geom::det::DetMath;
    use serde_json::json;
    use solidcraft_kernel::api::record::Vec3;

    fn run(s: &mut Session, c: &str, p: Value) -> Value {
        s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
    }

    /// The picked chain: two points of the cylinder's own vertical wall seam, clear of the corners
    /// at either end. The seam is where `solid.extrude` starts the circle, so it is read off the
    /// body rather than assumed.
    fn picks(s: &Session) -> Vec<Vec3> {
        let boss = s.world_state().unwrap().body("Boss").unwrap().body.clone();
        let e = boss
            .edges(boss.size() * 1e-2)
            .unwrap()
            .into_iter()
            .find(|e| e.length > 25.0 && (e.mid.x.det_hypot(e.mid.y) - 10.0).abs() < 0.05 && e.mid.z > 5.0 && e.mid.z < 25.0)
            .expect("the cylinder has a straight vertical wall seam");
        let (a, b) = (e.points.first().copied(), e.points.last().copied());
        let (a, b) = (a.unwrap_or(e.mid), b.unwrap_or(e.mid));
        vec![a + (b - a) * 0.25, a + (b - a) * 0.75]
    }

    /// A cylinder of radius 10, 30 high, and a cylindrical skirt of radius 11 from the cylinder's
    /// own wall seam round 60 degrees: the skirt's near boundary is 1 mm off the seam line.
    fn boss_and_skirt(s: &mut Session) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Round", "distance": 30, "body_name": "Boss"}));
        let seam = picks(s)[0];
        let a = seam.y.det_atan2(seam.x);
        let at = |t: f64| json!([11.0 * t.det_cos(), 11.0 * t.det_sin()]);
        run(s, "sketch.create", json!({"plane": "XY", "name": "Skirt sketch"}));
        let arc = run(s, "sketch.arc.three_point", json!({"start": at(a), "end": at(a + 60f64.to_radians()), "through": at(a + 30f64.to_radians())}))
            ["created"]["curves"][0]
            .as_str()
            .unwrap()
            .to_string();
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": "Skirt sketch", "curves": [arc], "distance": 30, "body_name": "Skirt"}));
    }

    #[cfg(feature = "solidcore")]
    /// The seam of a matched skirt, measured back off the two bodies: how far the rebuilt boundary
    /// is from the picked seam line, the angle between the two surfaces' normals across it, and
    /// the continuity it holds.
    fn seam(s: &Session) -> (f64, f64, Continuity) {
        let st = s.world_state().unwrap();
        let made = st.body("Skirt").unwrap().body.clone();
        let target = st.body("Boss").unwrap().body.clone();
        solidcraft_kernel::seam_continuity(&made, &target, &picks(s)).unwrap()
    }

    #[cfg(feature = "solidcore")]
    /// `surface.match`: a skirt meets a cylinder's wall seam at g2; the body keeps its name, undo
    /// and redo move it back and forth, a cold reopen gives the same seam, and what cannot be
    /// matched is refused.
    #[test]
    fn surface_match_rebuilds_a_skirt_onto_a_cylinder() {
        let mut s = Session::default();
        boss_and_skirt(&mut s);
        // Before the match the skirt's boundary is the 1 mm-wider line it was extruded at.
        let (gap, _, _) = seam(&s);
        assert!((gap - 1.0).abs() < 0.05, "the skirt starts a millimetre off the seam: {gap}");
        let chain = picks(&s);
        run(&mut s, "surface.match", json!({"body": "Skirt", "target": "Boss", "edges": chain, "order": "g2"}));
        let st = s.world_state().unwrap();
        assert!(st.body("Skirt").is_some(), "the matched body keeps its name");
        assert!(st.body("Boss").is_some(), "the body it was matched to stays too");
        assert!(st.body("Skirt").unwrap().body.is_surface(), "a match stays a surface");
        let (gap, deg, order) = seam(&s);
        println!("engine: gap {gap:e} mm, normal {deg:e} deg, order {order:?}");
        assert!(gap < 1e-6, "the seam is on the picked line: {gap:e} mm");
        assert!(deg < 0.05, "the seam holds the wall's tangent plane: {deg} deg");
        assert!(order.conditions() >= Continuity::G1.conditions(), "{order:?}");
        // Undo puts the boundary back, redo matches it again, and a cold reopen agrees.
        run(&mut s, "edit.undo", json!({}));
        assert!(seam(&s).0 > 0.5, "undo restores the original skirt");
        run(&mut s, "edit.redo", json!({}));
        assert!(seam(&s).1 < 0.05, "redo matches it again");
        let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(seam(&cold).1 < 0.05, "a reopened design matches the same");
        // Refusals: an unknown body, no target, no picks on the target, a word that is no order,
        // and a body that is not a surface.
        assert!(s.execute("surface.match", &json!({"body": "Nope", "target": "Boss", "edges": picks(&s)})).is_err());
        assert!(s.execute("surface.match", &json!({"body": "Skirt", "edges": picks(&s)})).is_err());
        assert!(s.execute("surface.match", &json!({"body": "Skirt", "target": "Boss", "edges": []})).is_err());
        assert!(s.execute("surface.match", &json!({"body": "Skirt", "target": "Nope", "edges": picks(&s)})).is_err());
        assert!(s.execute("surface.match", &json!({"body": "Skirt", "target": "Boss", "edges": picks(&s), "order": "g5"})).is_err());
        assert!(s.execute("surface.match", &json!({"body": "Skirt", "target": "Boss", "edges": [[100, 0, 0]]})).is_err());
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": 4, "body_name": "Block"}));
        assert!(s.execute("surface.match", &json!({"body": "Block", "target": "Boss", "edges": picks(&s)})).is_err(), "a solid is not a surface");
    }

    #[cfg(feature = "solidcore")]
    /// Sheet `A` of #34058: a 20 × 20 patch in XY, with a Ø6 hole at (10, 10) when `hole`, and
    /// the sheet `Tg` that leaves the edge x = 25 downwards at 45°; and the hole's sketch `H`.
    fn sheet_and_slope(s: &mut Session, hole: bool) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "S", "body_name": "A"}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "H"}));
        run(s, "sketch.circle.center", json!({"center": [10, 10], "diameter": 6}));
        run(s, "sketch.finish", json!({}));
        if hole {
            run(s, "surface.trim", json!({"body": "A", "curves": {"sketch": "H"}, "keep": [2, 2, 0]}));
        }
        run(s, "sketch.create", json!({"plane": "XZ", "name": "T"}));
        run(s, "sketch.line", json!({"points": [[25, 0], [35, -10]]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": "T", "curves": ["l1"], "distance": 20, "body_name": "Tg"}));
    }

    #[cfg(feature = "solidcore")]
    /// Body `A`'s area (mm²) and kernel edge count, as `inspect.measure` reports them.
    fn area_and_edges(s: &mut Session) -> (f64, u64) {
        let m = run(s, "inspect.measure", json!({}));
        let a = m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == "A")).cloned().expect("body A");
        (a["area_mm2"].as_f64().expect("an area"), a["kernel"]["edges"].as_u64().expect("an edge count"))
    }

    #[cfg(feature = "solidcore")]
    /// #34058: matching the edge of a sheet with a hole keeps the hole. The issue's design: the
    /// sheet's edge x = 20 matched G1 to the sloping sheet's edge x = 25. The match carries the
    /// hole by dropping its edge square onto the rebuilt surface; that edge is the Ø6 sketch
    /// circle itself (the sheet is the plane z = 0 it was cut on), and the hole does not change
    /// the rebuilt surface, so the result is what matching the sheet without the hole and then
    /// trimming it along the same circle dropped square onto its face gives (`direction:
    /// face_normal`). The hole's edge is within the first trim's tolerance t of the circle, and
    /// each of the two cut lines within the drop's tolerance t of what it is dropped from, t a
    /// millionth of the ~32 mm size (3.2e-5 mm): the two cut lines, 2π·3 long, are within 3t of
    /// each other, so the areas agree within 6π·3·3.2e-5 < 2e-3 mm². The
    /// face keeps 5 kernel edges (four sides and the hole) and the reply has no warning.
    #[test]
    fn surface_match_keeps_a_hole_where_it_was() {
        let mut s = Session::default();
        sheet_and_slope(&mut s, true);
        assert_eq!(area_and_edges(&mut s).1, 5, "the sheet has its hole");
        let r = run(&mut s, "surface.match", json!({"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g1"}));
        assert!(r["warning"].is_null(), "{r}");
        let (area, edges) = area_and_edges(&mut s);
        let mut oracle = Session::default();
        sheet_and_slope(&mut oracle, false);
        run(&mut oracle, "surface.match", json!({"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g1"}));
        let (plain, plain_edges) = area_and_edges(&mut oracle);
        run(&mut oracle, "surface.trim", json!({"body": "A", "curves": {"sketch": "H", "direction": "face_normal"}, "keep": [2, 2, 0]}));
        let (want, _) = area_and_edges(&mut oracle);
        println!("#34058: matched with the hole {area} mm², matched then cut {want} mm², without the hole {plain} mm²");
        assert_eq!(plain_edges, 4);
        assert_eq!(edges, 5, "the four sides and the hole");
        assert!((area - want).abs() < 2e-3, "area {area} vs {want}");
        // The hole keeps its size: the rebuilt surface sags under half a millimetre over the
        // 25 mm span (the issue's bbox), a slope well under 0.1 where the hole is, so the cut-out
        // area is the flat Ø6 disc's to under 1% (1/cos of the slope, under 1.005).
        let cut = plain - area;
        assert!((cut - 9.0 * std::f64::consts::PI).abs() < 0.01 * 9.0 * std::f64::consts::PI, "the hole cut {cut} mm²");
    }

    #[cfg(feature = "solidcore")]
    /// #34302, the issue's own design: a 20 × 20 sheet `A` with a 4 × 4 notch trimmed into its
    /// edge y = 0 at x 8..12 (384 mm², 8 kernel edges), its edge x = 20 matched G1 to the edge
    /// x = 25 of the coplanar sheet `Tg`. The rebuilt surface between the two coplanar edges is the
    /// plane over x ∈ [0, 25] (500 mm² without the notch), and its edge y = 0 is the sheet's own,
    /// so the notch drops onto it where it was: 500 − 16 = 484 mm², the notch's three cut lines
    /// (12 mm) each within the drop's tolerance t (a millionth of the ~40 mm size, 4e-5 mm) of the
    /// true ones, so within 12·4e-5 < 1e-3 mm²; 8 kernel edges again (four sides, y = 0 in two
    /// pieces, the notch's three), and no warning. On main the notch was lost: 500 mm², 4 edges.
    #[test]
    fn surface_match_keeps_a_notch_in_a_side_it_rebuilds() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "A"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "N"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [8, -1], "p1": [12, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "A", "curves": {"sketch": "N"}, "keep": [2, 10, 0]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25, 0], "p1": [35, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "T", "body_name": "Tg"}));
        let (before, before_edges) = area_and_edges(&mut s);
        assert!((before - 384.0).abs() < 1e-6, "the notched sheet: {before} mm²");
        assert_eq!(before_edges, 8);
        let r = run(&mut s, "surface.match", json!({"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g1"}));
        assert!(r["warning"].is_null(), "{r}");
        let (area, edges) = area_and_edges(&mut s);
        println!("#34302: matched {area} mm², {edges} kernel edges");
        assert!((area - 484.0).abs() < 1e-3, "area {area}");
        assert_eq!(edges, 8, "four sides, y = 0 in two pieces, and the notch's three");
    }
    #[cfg(feature = "solidcore")]
    /// The issue's sheet with the 4 × 4 trimmed out of its corner (0, 0) instead of the middle of
    /// its edge y = 0 (rectangle (−1, −1)–(4, 4)): 384 mm², 6 kernel edges; and the coplanar sheet
    /// `Tg` whose edge x = 25 a match picks, from y = 0 to 20, or from −5 to 25 when `wide`.
    fn corner_bite(s: &mut Session, wide: bool) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "S", "body_name": "A"}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "N"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [-1, -1], "p1": [4, 4]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.trim", json!({"body": "A", "curves": {"sketch": "N"}, "keep": [10, 10, 0]}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "T"}));
        let (y0, y1) = if wide { (-5, 25) } else { (0, 20) };
        run(s, "sketch.rectangle.two_point", json!({"p0": [25, y0], "p1": [35, y1]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "T", "body_name": "Tg"}));
    }

    #[cfg(feature = "solidcore")]
    /// #34302: a corner cut at the side a match keeps is kept. The sheet of [`corner_bite`] leaves
    /// its kept side x = 0 at (0, 4), between that side's corners. The match reads that side whole
    /// (x = 0 from y = 0 to 20), so the rebuilt surface between the two coplanar edges is the plane
    /// over x ∈ [0, 25], y ∈ [0, 20] (500 mm²), and the bite drops onto it where it was:
    /// 500 − 16 = 484 mm², its two cut lines (8 mm) each within the drop's tolerance (a millionth
    /// of the ~40 mm size, 4e-5 mm), so within 8·4e-5 < 1e-3 mm²; 6 kernel edges (four sides, x = 0
    /// and y = 0 each cut short, the bite's two), and no warning. 0.69.0 rebuilt the side y = 0
    /// from (0, 4) to (25, 0) instead: 25·20 − ½·25·4 = 450 mm², 4 edges.
    #[test]
    fn surface_match_keeps_a_corner_cut_at_the_kept_side() {
        let mut s = Session::default();
        corner_bite(&mut s, false);
        let (before, before_edges) = area_and_edges(&mut s);
        assert!((before - 384.0).abs() < 1e-6, "the bitten sheet: {before} mm²");
        assert_eq!(before_edges, 6);
        let r = run(&mut s, "surface.match", json!({"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g1"}));
        assert!(r["warning"].is_null(), "{r}");
        let (area, edges) = area_and_edges(&mut s);
        println!("#34302 corner: matched {area} mm², {edges} kernel edges");
        assert!((area - 484.0).abs() < 1e-3, "area {area}");
        assert_eq!(edges, 6, "four sides, two cut short, and the bite's two");
    }

    #[cfg(feature = "solidcore")]
    /// #34302: a corner cut at the kept side that cannot be kept is named in the reply's warning,
    /// and the match is built as 0.69.0 built it. The sheet of [`corner_bite`] matched to the
    /// wider target edge x = 25 from y = −5 to 25: the rebuilt side from the kept corner (0, 0)
    /// to (25, −5) passes below the bite's end (4, 0), so the bite has no place. 0.69.0 read the
    /// kept side as its edge, x = 0 from y = 4 to 20, and built the plane between it and the
    /// target's edge: the trapezoid 25·(16 + 30)/2 = 575 mm², 4 kernel edges, without the bite and
    /// without a word. Now the same, with the warning naming the corner cut and why.
    #[test]
    fn surface_match_warns_of_a_corner_cut_it_cannot_keep() {
        let mut s = Session::default();
        corner_bite(&mut s, true);
        let r = run(&mut s, "surface.match", json!({"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g1"}));
        let warning = r["warning"].as_str().unwrap_or_else(|| panic!("a warning: {r}"));
        assert!(warning.contains("the corner cut at the kept side could not be kept"), "{warning}");
        assert!(warning.contains("the rebuilt side no longer runs through its ends"), "{warning}");
        let (area, edges) = area_and_edges(&mut s);
        println!("#34302 lost corner: matched {area} mm², {edges} kernel edges, {warning}");
        assert!((area - 575.0).abs() < 1e-3, "area {area}");
        assert_eq!(edges, 4);
    }

    #[cfg(feature = "solidcore")]
    /// `match-kept-corner-bite-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the
    /// design of [`surface_match_keeps_a_corner_cut_at_the_kept_side`], matched. 0.69.0 lost the
    /// bite and saved sheet `A` at 25·20 − ½·25·4 = 450 mm² (its side y = 0 rebuilt from (0, 4) to
    /// (25, 0)). Opened now, the rebuild says the match came out differently and keeps the saved
    /// body; Undo shows it rebuilt with the bite, 500 − 16 = 484 mm² (within 1e-3, as there).
    #[test]
    fn a_corner_cut_match_saved_by_0_69_0_says_it_came_out_differently() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/match-kept-corner-bite-0.69.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        let (saved, _) = area_and_edges(&mut opened);
        assert!((saved - 450.0).abs() < 1e-6, "shown as 0.69.0 saved it at first: {saved}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
        let (kept, _) = area_and_edges(&mut opened);
        assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept} vs {saved}");
        run(&mut opened, "edit.undo", json!({}));
        let (rebuilt, edges) = area_and_edges(&mut opened);
        println!("#34302 fixture: saved {saved} mm², rebuilt {rebuilt} mm², {edges} edges");
        assert!((rebuilt - 484.0).abs() < 1e-3, "rebuilt with the bite: {rebuilt}");
        assert_eq!(edges, 6);
    }

    /// What `s`'s failing features say.
    #[cfg(feature = "solidcore")]
    fn failing(s: &Session) -> Vec<String> {
        s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect()
    }

    /// The `[i, j]` of the point nearest (25/18, 10, 0) in the control net of `body`'s one face:
    /// the matched sheet's point second from the kept side x = 0, halfway along it. The net can
    /// come back with u and v the other way round, so the index is read off its points.
    #[cfg(feature = "solidcore")]
    fn second_from_kept(s: &mut Session, body: &str) -> [usize; 2] {
        let r = run(s, "model.control_net", json!({"body": body, "face": {"index": 0}}));
        let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
        let away = |p: [f64; 3]| (p[0] - 25.0 / 18.0).abs() + (p[1] - 10.0).abs() + p[2].abs();
        let points = rows.iter().enumerate().flat_map(|(i, row)| row.iter().enumerate().map(move |(j, p)| ([i, j], *p)));
        points.min_by(|a, b| away(a.1).total_cmp(&away(b.1))).expect("a net").0
    }

    /// #42459: a match saved before `turned_side` keeps its side when it is edited.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_match_saved_without_the_turned_side_keeps_its_side_when_edited() {
        let mut s = Session::default();
        for (name, x, body) in [("S", [0, 20], "A"), ("T", [25, 35], "Tg")] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x[0], 0], "p1": [x[1], 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": name, "body_name": body}));
        }
        run(&mut s, "surface.reverse_normal", json!({"body": "Tg"}));
        run(&mut s, "surface.match", json!({"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g1", "name": "Matched"}));
        let id = s.doc.features.iter().find(|f| f.name == "Matched").unwrap().id;
        let side = |s: &Session| match &s.doc.feature(id).unwrap().kind {
            FeatureKind::SurfaceMatch { turned_side, .. } => *turned_side,
            other => panic!("{other:?}"),
        };
        assert!(side(&s));
        let mut old = (*s.doc).clone();
        if let FeatureKind::SurfaceMatch { turned_side, .. } = &mut old.feature_mut(id).unwrap().kind {
            *turned_side = false;
        }
        let mut s = Session::new(old);
        run(
            &mut s,
            "timeline.redefine",
            json!({"feature": "Matched", "command": "surface.match", "params": {"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g2"}}),
        );
        assert!(!side(&s));
    }

    /// The message's way on for a sheet of one trimmed face.
    #[cfg(feature = "solidcore")]
    const WAY_ON: &str = "use Untrim on it with Restore outer boundary, edit the new body that makes, then cut that body again (trimmed)";

    /// `match-kept-corner-bite-edited-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI:
    /// the design of [`surface_match_keeps_a_corner_cut_at_the_kept_side`], matched, then one
    /// inner point of the matched face moved up 0.7 mm by Edit Face. 0.72.0 lost the bite, so the
    /// face was whole. It opens as saved: 450 mm² and what the raised point adds, 450.773 mm², 4
    /// edges. Rebuilt now, the match keeps the bite, so the face is trimmed (and turned over), and
    /// Edit Face says that and the way on, not to edit the face again, which is refused.
    ///
    /// The way on is then taken after Undo, which shows the match with its bite (484 mm²):
    /// - Untrim gives the whole 25 × 20 plane, 500 mm².
    /// - The same move there raises the face by 0.7·(4/9)·(2/3) = 5.6/27 mm at most: the point's
    ///   weight is the cubic Bernstein peak 4/9 across and the uniform cubic B-spline peak 2/3
    ///   along.
    /// - The point's four spans along are 1/32 each, so it moves only y from 8.75 to 11.25, clear
    ///   of the bite (y < 4): the bite cut again takes 16 mm² off, within 1e-3 (two 4 mm lines,
    ///   each within the cut's tolerance), and leaves the 6 edges the match has.
    #[cfg(feature = "solidcore")]
    #[test]
    fn an_edit_on_a_matched_face_saved_by_0_72_0_names_a_way_on_that_works() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/match-kept-corner-bite-edited-0.72.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let (saved, edges) = area_and_edges(&mut s);
        assert!((saved - 450.773_278_586).abs() < 1e-6, "shown as 0.72.0 saved it at first: {saved}");
        assert_eq!(edges, 4);
        let said = s.settle_recheck(true).join(" ");
        println!("#34302 edited fixture: {said}");
        assert!(said.contains("it is now trimmed") && said.contains(WAY_ON), "{said}");
        assert!(!said.contains("it was reversed") && !said.contains("edit the face again"), "{said}");
        let (kept, _) = area_and_edges(&mut s);
        assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept} vs {saved}");

        run(&mut s, "edit.undo", json!({}));
        let (matched, edges) = area_and_edges(&mut s);
        assert!((matched - 484.0).abs() < 1e-3, "rebuilt with the bite: {matched}");
        assert_eq!(edges, 6);
        assert!(failing(&s).iter().any(|e| e.contains(WAY_ON)), "{:?}", failing(&s));
        // Editing the trimmed face again is refused, as the message has it.
        let again = json!({"body": "A", "face": [15, 10, 0], "moves": [{"at": second_from_kept(&mut s, "A"), "by": [0, 0, 0.7]}]});
        let refused = s.execute("surface.edit_face", &again).expect_err("a trimmed face").to_string();
        assert!(refused.contains("(trimmed)"), "{refused}");

        // The way on: Untrim, edit, cut.
        run(&mut s, "surface.untrim", json!({"face": {"body": "A", "point": [15, 10, 0]}, "outer": true, "body_name": "Whole"}));
        let at = second_from_kept(&mut s, "Whole");
        let whole = |s: &mut Session| {
            let m = run(s, "inspect.measure", json!({}));
            let b = m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == "Whole")).cloned().expect("body Whole");
            let num = |v: &Value| v.as_f64().unwrap_or_else(|| panic!("{b}"));
            (num(&b["area_mm2"]), num(&b["bbox"]["max"][2]), b["kernel"]["edges"].as_u64().expect("an edge count"))
        };
        let (flat, _, edges) = whole(&mut s);
        assert!((flat - 500.0).abs() < 1e-3, "untrimmed: {flat}");
        assert_eq!(edges, 4);
        run(&mut s, "surface.edit_face", json!({"body": "Whole", "face": [15, 10, 0], "moves": [{"at": at, "by": [0, 0, 0.7]}]}));
        let (edited, top, _) = whole(&mut s);
        assert!((top - 5.6 / 27.0).abs() < 1e-6, "the point's rise on the surface: {top}");
        run(&mut s, "surface.trim", json!({"body": "Whole", "curves": {"sketch": "N"}, "keep": [15, 10, 0]}));
        let (cut, top, edges) = whole(&mut s);
        println!("#34302 way on: whole {flat} mm², edited {edited} mm², cut {cut} mm², {edges} edges, {top} mm high");
        assert!((edited - 16.0 - cut).abs() < 1e-3, "the bite cut again: {edited} then {cut}");
        assert!((top - 5.6 / 27.0).abs() < 1e-6, "the edit is still there: {top}");
        assert_eq!(edges, 6);
    }

    /// What an Edit Face says of a face changed before it fits the change. The uncut sheet of
    /// [`corner_bite`], matched to the flat edge x = 25 (stitched to its neighbour when `sewn`),
    /// one inner point of it moved up by Edit Face, then a feature put in the timeline before the
    /// edit:
    /// - Reverse Normal alone: reversed, and the face takes an edit made again.
    /// - Trim of the corner, which turns the sheet's one face over as well: trimmed, with the way
    ///   on, where 0.72.0 said reversed and to edit it again, which is refused.
    /// - Trim of the corner of the stitched body: trimmed, without that way, since a face copied
    ///   out of the body and cut again would not be the body edited.
    #[cfg(feature = "solidcore")]
    #[test]
    fn an_edit_face_says_what_an_earlier_feature_did_to_its_face() {
        let broken_by = |sewn: bool, feature: &str, params: Value| {
            let mut s = Session::default();
            for (name, x, body) in [("S", [0, 20], "A"), ("T", [25, 35], "Tg")] {
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x[0], 0], "p1": [x[1], 20]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "surface.patch", json!({"sketch": name, "body_name": body}));
            }
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "N"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1, -1], "p1": [4, 4]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.match", json!({"body": "A", "target": "Tg", "edges": [[25, 10, 0]], "order": "g1", "name": "Before"}));
            let at = second_from_kept(&mut s, "A");
            let mut moves = json!([{"at": at, "by": [0, 0, 0.7]}]);
            let mut before = "Before";
            if sewn {
                run(&mut s, "surface.stitch", json!({"bodies": ["A", "Tg"], "name": "Sewn"}));
                before = "Sewn";
                let r = run(&mut s, "model.control_net", json!({"body": "A", "face": [15, 10, 0]}));
                // The stitched face's net can be the other way round.
                if r["count"]["u"].as_u64().is_some_and(|n| at[0] as u64 >= n) {
                    moves = json!([{"at": [at[1], at[0]], "by": [0, 0, 0.7]}]);
                }
            }
            run(&mut s, "surface.edit_face", json!({"body": "A", "face": [15, 10, 0], "moves": moves}));
            assert_eq!(failing(&s), Vec::<String>::new());
            run(&mut s, feature, params);
            run(&mut s, "timeline.reorder", json!({"feature": "Earlier", "after": before, "allow_errors": true}));
            let said = failing(&s);
            println!("sewn {sewn}, {feature}: {said:?}");
            assert_eq!(said.len(), 1, "{said:?}");
            (s, said.concat())
        };
        let reverse = json!({"body": "A", "name": "Earlier"});
        let trim = json!({"body": "A", "curves": {"sketch": "N"}, "keep": [15, 10, 0], "name": "Earlier"});

        let (mut s, said) = broken_by(false, "surface.reverse_normal", reverse);
        assert!(said.contains("it was reversed") && said.ends_with("edit the face again") && !said.contains("Untrim"), "{said}");
        let at = second_from_kept(&mut s, "A");
        run(&mut s, "surface.edit_face", json!({"body": "A", "face": [15, 10, 0], "moves": [{"at": at, "by": [0, 0, 0.7]}]}));

        let (_, said) = broken_by(false, "surface.trim", trim.clone());
        assert!(said.contains("it is now trimmed") && said.ends_with(WAY_ON) && !said.contains("reversed"), "{said}");

        let (_, said) = broken_by(true, "surface.trim", trim);
        assert!(said.contains("it is now trimmed") && said.ends_with("(trimmed)"), "{said}");
        assert!(!said.contains("Untrim") && !said.contains("reversed"), "{said}");
    }

    #[cfg(feature = "solidcore")]
    /// The issue's 20 × 20 sheet `A` and a sketch `T` with the straight line from (25, 0) to
    /// (25, 20) in its plane.
    fn sheet_and_line(s: &mut Session) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "S", "body_name": "A"}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "T"}));
        run(s, "sketch.line", json!({"points": [[25, 0], [25, 20]]}));
        run(s, "sketch.finish", json!({}));
    }

    #[cfg(feature = "solidcore")]
    /// #34058: the target is a sketch's curve. The sheet runs flat out to the line, 25 × 20 mm²,
    /// in position and tangent to a direction in its plane; undo gives back the 20 × 20 sheet, and
    /// a reopened design builds the same.
    #[test]
    fn surface_match_takes_a_sketch_curve_as_its_target() {
        for (target, order) in
            [(json!({"sketch": "T", "curves": ["l1"]}), "g0"), (json!({"sketch": "T", "curves": "l1", "direction": [1, 0, 0]}), "g1")]
        {
            let mut s = Session::default();
            sheet_and_line(&mut s);
            let r = run(&mut s, "surface.match", json!({"body": "A", "target": target}));
            assert!(r["warning"].is_null(), "{r}");
            let (area, edges) = area_and_edges(&mut s);
            assert!((area - 500.0).abs() < 1e-4 && edges == 4, "{target}: {area} mm², {edges} edges");
            let kind = |s: &Session| s.doc.features.last().map(|f| serde_json::to_value(&f.kind).unwrap()).unwrap();
            assert_eq!(kind(&s)["order"], json!(order));
            assert!(kind(&s).get("target").is_none() && kind(&s).get("edges").is_none(), "{}", kind(&s));
            let saved = kind(&s);
            let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert_eq!(kind(&again), saved);
            assert!((area_and_edges(&mut again).0 - 500.0).abs() < 1e-4, "reopened");
            run(&mut s, "edit.undo", json!({}));
            assert!((area_and_edges(&mut s).0 - 400.0).abs() < 1e-6, "undone");
        }
    }

    #[cfg(feature = "solidcore")]
    /// A sheet turned over by Reverse Normal stays turned over when it is matched to a curve: the
    /// sheet lies at z = 0 facing up, so 1 mm of Thicken fills z from 0 to 1, and from -1 to 0
    /// once it is turned.
    #[test]
    fn a_turned_over_sheet_matched_to_a_curve_stays_turned_over() {
        for target in [json!({"sketch": "T", "curves": ["l1"]}), json!({"sketch": "T", "curves": ["l1"], "direction": [1, 0, 0]})] {
            for (turned, low, high) in [(false, 0.0, 1.0), (true, -1.0, 0.0)] {
                let mut s = Session::default();
                sheet_and_line(&mut s);
                if turned {
                    run(&mut s, "surface.reverse_normal", json!({"body": "A"}));
                }
                run(&mut s, "surface.match", json!({"body": "A", "target": target}));
                run(&mut s, "surface.thicken", json!({"bodies": ["A"], "thickness": 1, "body_name": "Slab"}));
                let measured = run(&mut s, "inspect.measure", json!({}));
                let slab = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Slab").unwrap();
                let z = |end: &str| slab["bbox"][end][2].as_f64().unwrap();
                assert!((z("min") - low).abs() < 1e-3 && (z("max") - high).abs() < 1e-3, "{target}, turned {turned}: {}", slab["bbox"]);
            }
        }
    }

    #[cfg(feature = "solidcore")]
    /// The matched face follows its curve: the line moved out to x = 30 gives 30 × 20 mm². A
    /// curve of a 3D sketch is a target too: straight from (25, 0, 0) to (25, 20, 0), 25 × 20.
    #[test]
    fn a_match_follows_its_curve_and_takes_a_3d_sketchs() {
        let mut s = Session::default();
        sheet_and_line(&mut s);
        run(&mut s, "surface.match", json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"]}}));
        run(&mut s, "sketch.edit", json!({"sketch": "T"}));
        run(&mut s, "sketch.move", json!({"entities": ["l1"], "translate": [5, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        let (area, _) = area_and_edges(&mut s);
        assert!((area - 600.0).abs() < 1e-4, "{area} mm²");

        let mut s = Session::default();
        sheet_and_line(&mut s);
        run(&mut s, "sketch.create3d", json!({"name": "W"}));
        let made = run(&mut s, "sketch.line3d", json!({"points": [[25, 0, 0], [25, 20, 0]]}));
        let id = made["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.match", json!({"body": "A", "target": {"sketch": "W", "curves": [id]}}));
        let (area, _) = area_and_edges(&mut s);
        assert!((area - 500.0).abs() < 1e-4, "{area} mm²");
    }

    #[cfg(feature = "solidcore")]
    /// A part that has been moved is matched where it is shown: the sheet's component stands 5 mm
    /// further along x, and the line at x = 25, drawn in the root, is 20 mm from its kept side.
    #[test]
    fn a_match_to_a_curve_is_made_where_the_body_is_shown() {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].clone();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [15, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "A"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [5, 0, 0]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
        run(&mut s, "sketch.line", json!({"points": [[25, 0], [25, 20]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.match", json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"]}}));
        let m = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
        assert!((m["area_mm2"].as_f64().unwrap() - 400.0).abs() < 1e-4, "{m}");
        let (low, high) = (m["bbox"]["min"][0].as_f64().unwrap(), m["bbox"]["max"][0].as_f64().unwrap());
        assert!((low - 5.0).abs() < 1e-3 && (high - 25.0).abs() < 1e-3, "x from {low} to {high}");
    }

    #[cfg(feature = "solidcore")]
    /// The line drawn on a block's top edge, the block as the surface: the level sheet meets it
    /// tangent to the top, flat, 25 × 20 mm². The face picked in its place is the one used, saved
    /// on the block as modelled and read where the block is shown, 5 mm further along y: the wall
    /// is square to the sheet, so it has no direction to leave the line in.
    #[test]
    fn a_match_takes_the_picked_face_of_its_target_surface() {
        let mut s = Session::default();
        sheet_and_line(&mut s);
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].clone();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25, -10], "p1": [45, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": -10, "body_name": "Block"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [0, 5, 0]}));
        let target = |face: Value| json!({"sketch": "T", "curves": ["l1"], "surface": "Block", "surface_face": face});
        for face in [json!([35, 22, 0]), Value::Null] {
            run(&mut s, "surface.match", json!({"body": "A", "target": target(face.clone())}));
            let saved = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap()["curve"]["surface_face"].clone();
            assert_eq!(saved, if face.is_null() { Value::Null } else { json!([35.0, 17.0, 0.0]) });
            let sheet = |s: &mut Session| {
                let m = run(s, "inspect.measure", json!({}));
                m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!("A")).unwrap()["area_mm2"].as_f64().unwrap()
            };
            assert!((sheet(&mut s) - 500.0).abs() < 1e-4, "{face}: {} mm²", sheet(&mut s));
            run(&mut s, "edit.undo", json!({}));
        }
        let error = s.execute("surface.match", &json!({"body": "A", "target": target(json!([25, 10, -5]))})).unwrap_err().to_string();
        assert!(error.contains("square to the tangent plane"), "{error}");
    }

    #[cfg(feature = "solidcore")]
    /// A design file whose match to curves holds edges of a body too, which no command makes, says
    /// so instead of leaving them unread.
    #[test]
    fn a_saved_match_to_a_curve_with_edges_is_refused() {
        let mut s = Session::default();
        sheet_and_line(&mut s);
        run(&mut s, "surface.match", json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"]}}));
        let mut doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let solidcraft_doc::FeatureKind::SurfaceMatch { edges, .. } = &mut doc.features.last_mut().unwrap().kind else { panic!("a match") };
        edges.push(Position(solidcraft_kernel::api::record::Vec3::new(20.0, 10.0, 0.0)));
        let mut again = Session::new(doc);
        assert!((area_and_edges(&mut again).0 - 400.0).abs() < 1e-6, "not matched");
        let id = again.doc.features.last().unwrap().id;
        let said = again.model.result(id).unwrap().error.clone().unwrap_or_default();
        assert!(said.contains("takes no edges of a body"), "{said}");
    }

    #[cfg(feature = "solidcore")]
    /// What a curve target does not take is refused with its reason, and changes nothing.
    #[test]
    fn a_match_to_a_curve_refuses_what_does_not_fit_it() {
        let mut s = Session::default();
        sheet_and_line(&mut s);
        let before = s.doc.features.len();
        let line = json!({"sketch": "T", "curves": ["l1"]});
        for (p, why) in [
            (json!({"body": "A", "target": line, "edges": [[25, 10, 0]]}), "a curve as the target has none"),
            (json!({"body": "A", "target": line, "order": "g2"}), "met in position (g0)"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"], "direction": [1, 0, 0]}, "order": "g0"}), "tangent to it (g1)"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"], "direction": [0, 0, 0]}}), "non-zero"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"], "surface": "A"}}), "another body"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"], "surface": "Nope"}}), "no body `Nope`"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"], "surface": "A", "direction": [1, 0, 0]}}), "not both"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"], "surface_face": [25, 0, 0]}}), "needs `target.surface`"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l9"]}}), "no sketch curve `l9`"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": []}}), "must list 1 to"),
            (json!({"body": "A", "target": {"sketch": "Nope", "curves": ["l1"]}}), "no sketch `Nope`"),
            (json!({"body": "A", "target": {"curves": ["l1"]}}), "sketch id or name"),
            (json!({"body": "A", "target": {"sketch": "T", "curves": ["l1"], "along": 1}}), "no `along`"),
        ] {
            let error = s.execute("surface.match", &p).expect_err(&p.to_string()).to_string();
            assert!(error.contains(why), "{p}: {error}");
            assert_eq!(s.doc.features.len(), before, "{p}");
        }
    }
}
