//! `surface.match`: rebuild a surface body's face so that one of its boundaries takes the place of
//! a picked edge chain of another body, repeating that body's shape along the seam up to a
//! requested continuity, or leaving the mirror plane those edges lie in at a right angle, while the
//! boundary opposite it keeps its place. The body keeps its name:
//! a match is a modify, like Trim, Extend and Fair.

use serde_json::Value;
use solidcraft_doc::{BodyName, FacePick, FeatureKind, Position};
use solidcraft_kernel::{Construction, Continuity};

use super::CommandSpec;
use super::features::add_feature;
use super::surface::pick_on_body;
use crate::params::{bad, listed_points, str_};
use crate::schema::features::FeatureResult;
use crate::schema::surface_match::{MatchSides, MatchSurfaceParams};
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
            "body: surface name (the body whose face is rebuilt); faces?: [[x,y,z]] (points on that face, default: the body's first); target: body name (the body the seam must meet; with order mirror by default `body` itself); edges: [[x,y,z]] (points on one edge chain of the target: the rebuilt boundary takes its place); order?: g1|g2|g3|mirror (default g2: position and tangent plane, the curvature too, or how that curvature changes along the seam; mirror: the edge chain lies in a mirror plane, which the rebuilt face leaves at a right angle, so that its mirror image carries on from it smoothly, whatever the target does there); plane?: XY|XZ|YZ, a construction plane, a planar face or {origin, normal} (with order mirror: the mirror plane; left out, it is found from the edges, which must then not be straight); sides?: [{target, edges, order?}] (in place of target, edges and order: one to four sides of the face, each with its own, order here g0|g1|g2|g3, matched together so that all of them hold, at the corners they share too, which sides matched one after another do not; each entry is for the side nearest its edges. Targets whose edges end apart, or whose tangent planes differ, at a shared corner are refused with the size of the difference; where they only curve differently there, the face is built as close as it goes and the warning gives what each side still misses. The corner between two sides not listed stays, and a side not listed follows a corner it shares with a listed one, keeping its tangent plane where the side opposite it is listed; the face must be cut along its surface's own sides; holes stay. One entry is the same match as its target, edges and order without sides, so with order g1|g2|g3). The far boundary stays where it was, the face's holes, and notches cut into the two sides rebuilt between the ends, are cut again where they were (one that no longer fits is refused), so is a corner cut or notch at the far boundary (one that cannot be kept is left out, as before, and named in the reply's warning), the body's other faces stay as they are, joined to the rebuilt face wherever it still runs along the edge they shared (the reply's warning says where one no longer is, or where the rebuilt face crosses one; the rebuilt face faces as the target's surface does, and where that is against the sheet the faces joined to it are turned over with it, which the warning says: an Offset or a Thicken made on one of them goes to its other side; where the match closes the sheet, all its faces face outwards instead, the rebuilt one too, and a target turned over by surface.reverse_normal is not followed: where the rebuilt face so faces the other way than the target, the warning says it; a match saved before they were kept leaves the rebuilt face alone, also when it is edited, until an edit gives keep_other_faces: true), and the body keeps its name; keep_other_faces?: bool (default true; timeline.redefine without it keeps what the match has; false leaves the rebuilt face alone in the body, and of several faces on one surface rebuilds the first, not the picked one; with the others kept, a face whose curved far side one of them shares can have more control points, so giving true to a saved match can change the net an Edit Face was made on: that Edit Face then keeps its shape on the new net and its warning says so, or it is refused and asks to be edited again)",
        ),
];

/// `surface.match`: one face of `body` is rebuilt so that its boundary nearest the picked chain of
/// `target` lies on that chain and repeats the target's own shape there up to `order`.
fn match_surface(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.match";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    if s.model.state().body(&body).is_none() {
        return Err(bad(cmd, format!("no body `{body}`")));
    }
    if p.get("sides").is_some_and(|v| !v.is_null()) {
        return match_sides(s, p, body);
    }
    let mut mirror = super::surface_mirror::mirror_side(s, p, "order", "the match", cmd)?;
    // An edge in a mirror plane needs no neighbour: it is by default the body's own.
    let target = match (str_(p, "target"), &mirror) {
        (Some(target), _) => target.to_string(),
        (None, Some(_)) if p.get("target").is_none() => body.clone(),
        _ => return Err(bad(cmd, "`target` is required")),
    };
    if s.model.state().body(&target).is_none() {
        return Err(bad(cmd, format!("no body `{target}`")));
    }
    let mut faces = picked_faces(p, cmd)?;
    let Some(mut edges) = listed_points(p, "edges").filter(|edges| (1..=10_000).contains(&edges.len())) else {
        return Err(bad(cmd, "`edges` must list 1 to 10000 points on the target's edge chain"));
    };
    let order = match p.get("order") {
        _ if mirror.is_some() => Continuity::G1,
        None => Continuity::G2,
        Some(v) => crate::params::continuity(cmd, Some(v), "`order`", Construction::Match)?,
    };
    // Each operand's picks are stored in that operand's own frame; `eval_surface` moves the target
    // and its edge picks into `body`'s frame where `target` is shown from `body` (#36313). The
    // mirror plane is kept on `body`, with the faces.
    if let Some(m) = pick_on_body(s, &body, cmd)? {
        for point in &mut faces {
            *point = solidcraft_doc::apply_point(&m, *point);
        }
        if let Some(plane) = mirror.as_mut().and_then(|side| side.plane.as_mut()) {
            super::surface_mirror::onto_body(s, plane, &m, cmd)?;
        }
    }
    if let Some(m) = pick_on_body(s, &target, cmd)? {
        for point in &mut edges {
            *point = solidcraft_doc::apply_point(&m, *point);
        }
    }
    let kind = FeatureKind::SurfaceMatch {
        body: BodyName::from(body),
        faces: faces.into_iter().map(FacePick).collect(),
        target: BodyName::from(target),
        edges: edges.into_iter().map(Position).collect(),
        order,
        mirror,
        turned_side: true,
        keep_other_faces: keep_other_faces(p, cmd)?,
        edge_middle: true,
        also: Vec::new(),
    };
    super::surface_mirror::keep_positions(s, &kind)?;
    add_feature(s, p, kind)
}

/// The points that pick the face to rebuild, as given.
fn picked_faces(p: &Value, cmd: &str) -> Result<Vec<solidcraft_kernel::api::record::Vec3>> {
    let faces = listed_points(p, "faces").ok_or_else(|| bad(cmd, "`faces` must list points [x, y, z] on the face to rebuild"))?;
    if faces.len() > 64 {
        return Err(bad(cmd, "too many points on the face to rebuild"));
    }
    Ok(faces)
}

/// `surface.match` with `sides`: each side of the face moved to its own target, all together
/// (#46636). One entry is the match its `target`, `edges` and `order` make without `sides`.
fn match_sides(s: &mut Session, p: &Value, body: String) -> Result<Value> {
    let cmd = "surface.match";
    if let Some(key) = ["target", "edges", "order", "plane"].into_iter().find(|key| p.get(*key).is_some()) {
        return Err(bad(cmd, format!("give either `sides` or `{key}`: with `sides` each entry has its own `target`, `edges` and `order`")));
    }
    let sides: MatchSides = serde_json::from_value(p.get("sides").cloned().unwrap_or_default()).map_err(|e| {
        let (why, said) = (e.to_string(), crate::schema::check::said(&e.to_string()));
        // Without the mark of a message of its own it is serde's, which says nothing of `sides`.
        bad(cmd, if said == why { "`sides` must list 1 to 4 sides, each {target, edges, order}".to_string() } else { said })
    })?;
    if let (Some([Value::Object(one)]), Value::Object(all)) = (p.get("sides").and_then(Value::as_array).map(Vec::as_slice), p) {
        let mut alone = all.clone();
        alone.remove("sides");
        alone.extend(one.iter().filter(|(_, v)| !v.is_null()).map(|(key, v)| (key.clone(), v.clone())));
        return match_surface(s, &Value::Object(alone));
    }
    if !keep_other_faces(p, cmd)? {
        return Err(bad(cmd, "with several `sides` the body's other faces always stay: leave out `keep_other_faces`"));
    }
    let mut faces = picked_faces(p, cmd)?;
    // As one side's picks, each operand's are stored in that operand's own frame (#36313).
    if let Some(m) = pick_on_body(s, &body, cmd)? {
        for point in &mut faces {
            *point = solidcraft_doc::apply_point(&m, *point);
        }
    }
    let mut kept = Vec::new();
    for (i, side) in sides.0.into_iter().enumerate() {
        if s.model.state().body(&side.target).is_none() {
            return Err(bad(cmd, format!("side {} of `sides`: no body `{}`", i + 1, side.target)));
        }
        let mut edges = side.edges.0;
        if let Some(m) = pick_on_body(s, &side.target, cmd)? {
            for point in &mut edges {
                *point = solidcraft_doc::apply_point(&m, *point);
            }
        }
        kept.push(solidcraft_doc::MatchSide {
            target: BodyName::from(side.target),
            edges: edges.into_iter().map(Position).collect(),
            order: side.order.map_or(Continuity::G2, |order| order.0),
        });
    }
    let mut kept = kept.into_iter();
    let first = kept.next().ok_or_else(|| bad(cmd, "`sides` must list 1 to 4 sides, each {target, edges, order}"))?;
    let also: Vec<_> = kept.collect();
    let kind = FeatureKind::SurfaceMatch {
        body: BodyName::from(body),
        faces: faces.into_iter().map(FacePick).collect(),
        target: first.target,
        edges: first.edges,
        order: first.order,
        mirror: None,
        turned_side: true,
        keep_other_faces: true,
        edge_middle: true,
        also,
    };
    add_feature(s, p, kind)
}

/// Whether the body's other faces stay, as they do unless `keep_other_faces` is false. An edit that
/// doesn't name it keeps what the match has (`timeline.redefine`).
fn keep_other_faces(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("keep_other_faces") {
        None | Some(Value::Null) => Ok(true),
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`keep_other_faces` must be true or false")),
    }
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
        area_and_edges_of(s, "A")
    }

    #[cfg(feature = "solidcore")]
    /// [`area_and_edges`] of body `name`.
    fn area_and_edges_of(s: &mut Session, name: &str) -> (f64, u64) {
        let m = run(s, "inspect.measure", json!({}));
        let a = m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == name)).cloned().expect("the body");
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

    #[cfg(feature = "solidcore")]
    /// A plane sheet over the rectangle `p0`–`p1` of `plane`.
    fn flat(s: &mut Session, plane: &str, name: &str, p0: [f64; 2], p1: [f64; 2]) {
        run(s, "sketch.create", json!({"plane": plane, "name": format!("{name} sketch")}));
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": format!("{name} sketch"), "body_name": name}));
    }

    #[cfg(feature = "solidcore")]
    /// #36287's design: sheet `A` of the 10 × 10 floor in XY and an upright 10 × 10 face at x =
    /// `at`, stitched (200 mm²), and the coplanar sheet `Tg` over x 15..30 whose edge x = 15 a
    /// match picks.
    fn floor_and_upright(s: &mut Session, at: f64) {
        flat(s, "XY", "A", [0.0, 0.0], [10.0, 10.0]);
        run(s, "construct.plane.offset", json!({"base": "YZ", "offset": at, "name": "Up"}));
        flat(s, "Up", "B", [0.0, 0.0], [10.0, 10.0]);
        run(s, "surface.stitch", json!({"bodies": ["A", "B"], "allow_open": true}));
        flat(s, "XY", "Tg", [15.0, 0.0], [30.0, 10.0]);
    }

    #[cfg(feature = "solidcore")]
    /// The names of `A`'s faces, sorted, each with its area to 1e-3 mm².
    fn named_faces(s: &Session) -> Vec<(String, String)> {
        let st = s.world_state().unwrap();
        let a = st.body("A").unwrap();
        let names = solidcraft_doc::naming::face_names(a);
        let faces = a.body.faces(a.body.size() * 1e-2).unwrap();
        let mut out: Vec<(String, String)> = names.iter().zip(&faces).map(|(n, f)| (n.clone(), format!("{:.3}", f.area))).collect();
        out.sort();
        out
    }

    #[cfg(feature = "solidcore")]
    /// #36287, the issue's own design: the floor's edge x = 10 matched to x = 15. The rebuilt
    /// floor is the plane over x 0..15 (150 mm²) and the upright face (100 mm²) stays, joined at
    /// x = 0: 250 mm², 4 + 4 − 1 = 7 kernel edges, no warning. Both faces keep their names, so what
    /// is picked on either later still finds it, and a cold reopen gives the same. 0.69.0 gave
    /// 150 mm², one face.
    #[test]
    fn surface_match_keeps_the_sheets_other_faces() {
        let mut s = Session::default();
        floor_and_upright(&mut s, 0.0);
        assert!((area_and_edges(&mut s).0 - 200.0).abs() < 1e-6);
        let before = named_faces(&s);
        let r = run(&mut s, "surface.match", json!({"body": "A", "faces": [[5, 5, 0]], "target": "Tg", "edges": [[15, 5, 0]], "order": "g1"}));
        assert!(r["warning"].is_null(), "{r}");
        let (area, edges) = area_and_edges(&mut s);
        assert!((area - 250.0).abs() < 1e-6, "area {area}");
        assert_eq!(edges, 7);
        let after = named_faces(&s);
        println!("#36287: {before:?} -> {after:?}");
        assert_eq!(before.iter().map(|f| &f.0).collect::<Vec<_>>(), after.iter().map(|f| &f.0).collect::<Vec<_>>(), "both faces keep their names");
        let mut areas: Vec<&str> = after.iter().map(|f| f.1.as_str()).collect();
        areas.sort_unstable();
        assert_eq!(areas, ["100.000", "150.000"]);
        // A later feature picks the kept face: offset 2 mm, a 100 mm² sheet of its own.
        run(&mut s, "surface.offset", json!({"body": "A", "faces": [[0, 5, 5]], "distance": 2, "body_name": "Off"}));
        assert!((area_and_edges_of(&mut s, "Off").0 - 100.0).abs() < 1e-6);
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((area_and_edges(&mut cold).0 - 250.0).abs() < 1e-6, "a reopened design matches the same");
        assert_eq!(named_faces(&cold), after);
    }

    #[cfg(feature = "solidcore")]
    /// #36287: the upright on the matched edge x = 10. The rebuilt floor leaves it, so the upright
    /// stays in `A` on its own (150 + 100 mm²), and the reply says so and nothing else. Its corners
    /// (10, 0) and (10, 10) lie on the floor's two long sides, which the sewing splits there: 4 + 2
    /// edges and the upright's 4. 0.69.0 gave 150 mm² and no warning.
    #[test]
    fn surface_match_says_a_face_on_the_matched_edge_came_apart() {
        let mut s = Session::default();
        floor_and_upright(&mut s, 10.0);
        let r = run(&mut s, "surface.match", json!({"body": "A", "faces": [[5, 5, 0]], "target": "Tg", "edges": [[15, 5, 0]], "order": "g1"}));
        let said = r["warning"].as_str().unwrap_or_default();
        assert!(said.contains("no longer joined to a face next to it all along the edge they shared: that face stays in the body"), "{r}");
        assert!(!said.contains("crosses"), "{r}");
        let (area, edges) = area_and_edges(&mut s);
        assert!((area - 250.0).abs() < 1e-6, "area {area}");
        assert_eq!(edges, 10);
    }

    #[cfg(feature = "solidcore")]
    /// #36287 in a component moved 100 mm along X, matched from the root with picks where the
    /// sheet is shown: both faces are kept, 250 mm², shown over x 100..115 and up to z = 10.
    #[test]
    fn surface_match_keeps_the_sheets_other_faces_in_a_moved_component() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        floor_and_upright(&mut s, 0.0);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
        let r = run(&mut s, "surface.match", json!({"body": "A", "faces": [[105, 5, 0]], "target": "Tg", "edges": [[115, 5, 0]], "order": "g1"}));
        assert!(r["warning"].is_null(), "{r}");
        let (area, edges) = area_and_edges(&mut s);
        assert!((area - 250.0).abs() < 1e-6, "area {area}");
        assert_eq!(edges, 7);
        let b = s.world_state().unwrap().body("A").unwrap().body.outline_bounds();
        assert!((b.min.x - 100.0).abs() < 1e-3 && (b.max.x - 115.0).abs() < 1e-3 && (b.max.z - 10.0).abs() < 1e-3, "{b:?}");
        // The part moved again after the match, by 50 mm along Y: the picks stay on the sheet, so a
        // cold rebuild matches the same face to the same edge, shown over y 50..60.
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [0, 50, 0]}));
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let (area, edges) = area_and_edges(&mut cold);
        assert!((area - 250.0).abs() < 1e-6, "area {area} after the part moved again");
        assert_eq!(edges, 7);
        let b = cold.world_state().unwrap().body("A").unwrap().body.outline_bounds();
        assert!((b.min.y - 50.0).abs() < 1e-3 && (b.max.y - 60.0).abs() < 1e-3 && (b.max.x - 115.0).abs() < 1e-3, "{b:?}");
    }

    #[cfg(feature = "solidcore")]
    /// The fixture `file`, opened, and checked again as the app does in the background: nothing came
    /// out differently.
    fn opened(file: &str) -> Session {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("differently"), "{file}: {said}");
        s
    }

    #[cfg(feature = "solidcore")]
    /// The design of `s` built from nothing, as a file without saved bodies is.
    fn from_nothing(s: &Session) -> Session {
        Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
    }

    #[cfg(feature = "solidcore")]
    /// What the match `name` saves in `keep_other_faces`, and its warning.
    fn keeps(s: &Session, name: &str) -> (Option<bool>, String) {
        let f = s.doc.find_feature(name).unwrap();
        let saved = serde_json::to_value(&f.kind).unwrap().get("keep_other_faces").and_then(Value::as_bool);
        (saved, s.model.result(f.id).and_then(|r| r.warning.clone()).unwrap_or_default())
    }

    #[cfg(feature = "solidcore")]
    /// The parameters the match `name` is stored with, those of `surface.match`.
    fn stored(s: &Session, name: &str) -> Value {
        let mut params = serde_json::to_value(&s.doc.find_feature(name).unwrap().kind).unwrap();
        params.as_object_mut().unwrap().remove("type");
        // No parameters: an edit keeps the side the match has (#42459), and the face it goes on from (#46635).
        for own in ["turned_side", "edge_middle"] {
            params.as_object_mut().unwrap().remove(own);
        }
        params
    }

    #[cfg(feature = "solidcore")]
    /// The match `name` sent again with the picks it has and continuity `order`, as OK in its window
    /// does, which knows nothing of `keep_other_faces`: the match has what it had there.
    fn press_ok(s: &mut Session, name: &str, order: &str) {
        let was = keeps(s, name).0;
        let mut params = stored(s, name);
        params.as_object_mut().unwrap().remove("keep_other_faces");
        params["order"] = json!(order);
        run(s, "timeline.redefine", json!({"feature": name, "command": "surface.match", "params": params}));
        assert_eq!(keeps(s, name).0, was, "{name}");
    }

    #[cfg(feature = "solidcore")]
    /// The match `name` sent again as it is stored, asked to keep the other faces.
    fn keep_others(s: &mut Session, name: &str) {
        let mut params = stored(s, name);
        params["keep_other_faces"] = json!(true);
        run(s, "timeline.redefine", json!({"feature": name, "command": "surface.match", "params": params}));
        assert_eq!(keeps(s, name).0, Some(true), "{name}");
    }

    #[cfg(feature = "solidcore")]
    /// What a match saved without the other faces says to get them back.
    const TO_KEEP: &str = "To keep them, make the match again, or edit it with `keep_other_faces: true` in a script. An Edit Face made on the rebuilt face may then have to be made again.";

    #[cfg(feature = "solidcore")]
    /// #36287's design saved by 0.69.0 (its release CLI, the issue's repro), whose match kept
    /// 150 mm² in one face. It keeps that: opened, checked again, built from nothing, pasted, and
    /// with its continuity changed, by `timeline.edit` or by OK in its window. Its warning names the
    /// lost face and the way to keep it, which works: `keep_other_faces: true` in `timeline.edit` or
    /// `timeline.redefine` gives the sheet with both faces, 250 mm² and 7 kernel edges. An edit after
    /// that keeps both. Undo goes back to the one face, 4 edges.
    #[test]
    fn a_match_on_two_faces_saved_by_0_69_0_keeps_its_one_face_until_asked() {
        let mut s = opened("match-sheet-of-two-faces-0.69.0.sc");
        let is = |s: &mut Session, body: &str, name: &str, both: bool, when: &str| {
            let (area, edges) = area_and_edges_of(s, body);
            let want = if both { (250.0, 7) } else { (150.0, 4) };
            assert!((area - want.0).abs() < 1e-6 && edges == want.1, "{when}: {area} mm², {edges} edges");
            assert_eq!(keeps(s, name).0, both.then_some(true), "{when}");
        };
        is(&mut s, "A", "Match1", false, "opened");
        let mut cold = from_nothing(&s);
        is(&mut cold, "A", "Match1", false, "built from nothing");
        let said = keeps(&cold, "Match1").1;
        assert!(said.contains("`A` loses its other faces (1)") && said.ends_with(TO_KEEP), "{said}");

        let all: Vec<String> = cold.doc.features.iter().map(|f| f.name.to_string()).collect();
        run(&mut cold, "timeline.copy", json!({"features": all}));
        run(&mut cold, "timeline.paste", json!({"translate": [0, 200, 0]}));
        is(&mut cold, "A (2)", "Match1 (2)", false, "a copy");

        run(&mut s, "timeline.edit", json!({"feature": "Match1", "set": {"order": "g2"}}));
        is(&mut s, "A", "Match1", false, "its continuity changed");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "timeline.edit", json!({"feature": "Match1", "set": {"keep_other_faces": true}}));
        is(&mut s, "A", "Match1", true, "asked to keep them");
        run(&mut s, "edit.undo", json!({}));
        is(&mut s, "A", "Match1", false, "that undone");

        press_ok(&mut s, "Match1", "g2");
        is(&mut s, "A", "Match1", false, "OK pressed");
        is(&mut from_nothing(&s), "A", "Match1", false, "OK pressed, built from nothing");
        run(&mut s, "edit.undo", json!({}));
        is(&mut s, "A", "Match1", false, "OK undone");

        keep_others(&mut s, "Match1");
        is(&mut s, "A", "Match1", true, "sent again to keep them");
        assert_eq!(keeps(&s, "Match1").1, "", "nothing is lost");
        is(&mut from_nothing(&s), "A", "Match1", true, "saved so");
        press_ok(&mut s, "Match1", "g2");
        is(&mut s, "A", "Match1", true, "OK pressed on it then");
        for _ in 0..2 {
            run(&mut s, "edit.undo", json!({}));
        }
        is(&mut s, "A", "Match1", false, "both undone");
    }

    #[cfg(feature = "solidcore")]
    /// `keep_other_faces` as a parameter, on the sheet of [`floor_and_upright`] matched to x = 15: a new
    /// match keeps both faces (250 mm²) without it, and with `true` or null; with `false` it leaves the
    /// rebuilt one (150 mm²) and says so, and anything else is refused. The parameters a match is
    /// stored with, sent back whole with the parameters checked, give the same match.
    #[test]
    fn keep_other_faces_can_be_given() {
        let call = |keep: Option<Value>| {
            let mut p = json!({"body": "A", "faces": [[5, 5, 0]], "target": "Tg", "edges": [[15, 5, 0]], "order": "g1", "name": "M"});
            if let Some(keep) = keep {
                p["keep_other_faces"] = keep;
            }
            p
        };
        for (keep, area) in [(None, 250.0), (Some(json!(true)), 250.0), (Some(Value::Null), 250.0), (Some(json!(false)), 150.0)] {
            let when = format!("{keep:?}");
            let mut s = Session::default();
            floor_and_upright(&mut s, 0.0);
            run(&mut s, "surface.match", call(keep));
            let is = |s: &mut Session, when: &str| {
                let (got, said) = (area_and_edges_of(s, "A").0, keeps(s, "M").1);
                assert!((got - area).abs() < 1e-6, "{when}: {got} mm² for {area}");
                assert_eq!(said.contains("loses its other faces (1)"), area < 200.0, "{when}: {said}");
            };
            is(&mut s, &when);
            let params = stored(&s, "M");
            s.param_check = crate::schema::ParamCheck::Strict;
            run(&mut s, "timeline.redefine", json!({"feature": "M", "command": "surface.match", "params": params}));
            s.param_check = crate::schema::ParamCheck::Off;
            is(&mut s, &format!("{when}, sent back"));
            assert_eq!(stored(&s, "M"), params, "{when}");
        }
        let mut s = Session::default();
        floor_and_upright(&mut s, 0.0);
        let refused = s.execute("surface.match", &call(Some(json!("yes")))).unwrap_err().to_string();
        assert!(refused.contains("`keep_other_faces` must be true or false"), "{refused}");
    }

    #[cfg(feature = "solidcore")]
    /// `match-then-changed-0.74.0.sc`, saved by the 0.74.0 release CLI: four matches on sheets of two
    /// faces whose design doesn't fit the whole sheet, each 5 mm longer.
    /// - `A`: a 10 × 10 floor, an upright on its side y = 0. Edit Face then moves a point of that side,
    ///   which the upright would share, by 1 mm along −y. The point is the third of the side's cubic
    ///   (x: 15, 14⅙, ⅚, 0), so the face gains ∫ 3v²(1 − v)·|x′(v)| dv = 0.125 + 4 + 0.25 = 4.375 mm²,
    ///   154.375.
    /// - `D`: the upright on the kept edge x = 0. The Thicken after it takes the one face, 2 mm:
    ///   300 mm³.
    /// - `C`: a wall of radius 10 round 270° about (100, 0), on a floor along its curved kept side.
    ///   Edit Face moves a point of one end by 1 mm along x, so the end reaches 4/9 (the cubic
    ///   Bernstein peak) past x = 110.
    /// - `G`: two coplanar faces, x 0..10, where the pick is, and −12..0, which came first: 0.74.0
    ///   rebuilt that one, x −12..15, 270 mm².
    ///
    /// All of it is so when opened, built from nothing, and after an edit is undone. With the
    /// continuity of each match made G2 in its window, every feature still builds, and gives what
    /// 0.74.0 gives for the same edit (its CLI): the raised points on another rebuilt surface,
    /// `A` 154.910714 mm² and `C` 707.614735, `D` and `G` their one face as before. Asked to keep the
    /// other faces, `G` has the picked face rebuilt (150 mm²) beside the other (120), and `D` both
    /// faces (250 mm²), so the Thicken takes the corner of both, 300 + 200 mm³ less or more the
    /// 2 × 2 × 10 mm at the bend, by the side it goes to.
    #[test]
    fn what_was_made_on_a_match_saved_by_0_74_0_stays_as_it_was() {
        let file = "match-then-changed-0.74.0.sc";
        let of = |s: &mut Session, name: &str| {
            let m = run(s, "inspect.measure", json!({}));
            m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == name)).cloned().unwrap_or_else(|| panic!("{name}: {m}"))
        };
        let holds = |s: &mut Session, when: &str, a: f64, c: f64| {
            assert_eq!(failing(s), Vec::<String>::new(), "{when}");
            for (name, field, want, by) in [
                ("A", "area_mm2", a, 1e-6),
                ("C", "area_mm2", c, 1e-4),
                ("D", "area_mm2", 150.0, 1e-6),
                ("G", "area_mm2", 270.0, 1e-6),
                ("Thick", "volume_mm3", 300.0, 1e-6),
            ] {
                let got = of(s, name)[field].as_f64().unwrap();
                assert!((got - want).abs() < by, "{when}: {name} {got} for {want}");
            }
            let end = of(s, "C")["bbox"]["max"][0].as_f64().unwrap();
            assert!((end - 110.0 - 4.0 / 9.0).abs() < 1e-6, "{when}: C reaches x = {end}");
            for name in ["A", "D", "C", "G"] {
                assert_eq!(of(s, name)["kernel"]["faces"], json!(1), "{when}: {name}");
            }
        };
        let (a, c) = (154.375, 707.653_860);
        let as_saved = |s: &mut Session, when: &str| holds(s, when, a, c);
        let mut s = opened(file);
        as_saved(&mut s, "opened");
        let mut cold = from_nothing(&s);
        as_saved(&mut cold, "built from nothing");
        for name in ["A", "D", "C", "G"] {
            let (saved, said) = keeps(&cold, &format!("Match {name}"));
            assert!(saved.is_none() && said.contains(&format!("`{name}` loses its other faces (1)")) && said.ends_with(TO_KEEP), "{name}: {said}");
        }

        for (name, a, c) in [("A", 154.910_714_286, c), ("C", a, 707.614_735), ("D", a, c), ("G", a, c)] {
            press_ok(&mut s, &format!("Match {name}"), "g2");
            holds(&mut s, &format!("{name} made G2"), a, c);
            holds(&mut from_nothing(&s), &format!("{name} made G2, built from nothing"), a, c);
            run(&mut s, "edit.undo", json!({}));
            as_saved(&mut s, &format!("{name} made G2, undone"));
        }

        keep_others(&mut s, "Match G");
        let g = of(&mut s, "G");
        assert_eq!(g["kernel"]["faces"], json!(2), "{g}");
        assert!((g["area_mm2"].as_f64().unwrap() - 270.0).abs() < 1e-6, "{g}");
        let mut areas: Vec<f64> = {
            let st = s.world_state().unwrap();
            let body = &st.body("G").unwrap().body;
            body.faces(body.size() * 1e-2).unwrap().iter().map(|f| f.area).collect()
        };
        areas.sort_by(f64::total_cmp);
        assert!((areas[0] - 120.0).abs() < 1e-3 && (areas[1] - 150.0).abs() < 1e-3, "{areas:?}");
        run(&mut s, "edit.undo", json!({}));
        as_saved(&mut s, "the edit of G undone");

        keep_others(&mut s, "Match D");
        assert!((of(&mut s, "D")["area_mm2"].as_f64().unwrap() - 250.0).abs() < 1e-6);
        let thick = of(&mut s, "Thick")["volume_mm3"].as_f64().unwrap();
        assert!((thick - 460.0).abs() < 1e-3 || (thick - 540.0).abs() < 1e-3, "both faces are thickened: {thick} mm³");
        run(&mut s, "edit.undo", json!({}));
        as_saved(&mut s, "the edit of D undone");

        // `C`'s kept side is curved and shared, so it may be built closer, on more control points:
        // its Edit Face then says so, in its warning or its refusal, and only then.
        let net = |s: &mut Session| {
            let on = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
            run(s, "model.control_net", json!({"body": "C", "face": [100.0 - on, on, 7]}))["count"].clone()
        };
        // The rebuilt wall has the name 0.74.0 gave it, by which Edit Face finds it, also among the
        // kept faces; the floor has its own.
        let names = |s: &mut Session| -> Vec<String> {
            let faces = run(s, "model.faces", json!({"body": "C"}));
            let mut names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
            names.sort();
            names
        };
        let named = |s: &Session, name: &str| s.doc.find_feature(name).unwrap().id;
        let wall = format!("F{}:face:0", named(&s, "Match C"));
        assert_eq!(names(&mut s), std::slice::from_ref(&wall));
        let was = net(&mut s);
        keep_others(&mut s, "Match C");
        assert_eq!(names(&mut s), ["F20:face:0".to_string(), wall], "the floor is patch F20's face");
        let now = net(&mut s);
        let edit = s.model.result(s.doc.find_feature("Edit C").unwrap().id).cloned().unwrap();
        let said = edit.error.or(edit.warning).unwrap_or_default();
        println!("C's net {was} -> {now}, Edit C: {said:?}");
        assert!(was.is_array() || was.is_object(), "{was}");
        assert_eq!(said.contains("its control net changed from"), was != now, "{was} -> {now}: {said}");
        // The edit's shape is kept: the wall has the area it had (its kept side, built closer, moves by
        // less than 1e-3 mm), and its end reaches as far; the floor under it is ¾ of a disc of radius
        // 10 and a right triangle of 10 × 10, 75π + 50 mm².
        assert_eq!(failing(&s), Vec::<String>::new(), "C keeps its floor");
        let m = of(&mut s, "C");
        assert_eq!(m["kernel"]["faces"], json!(2), "{m}");
        let area = m["area_mm2"].as_f64().unwrap();
        assert!((area - c - 75.0 * std::f64::consts::PI - 50.0).abs() < 0.02, "C has {area} mm²");
        for (end, want) in [("min", [90.0, -10.0, 0.0]), ("max", [110.0 + 4.0 / 9.0, 10.0, 15.0])] {
            for (k, want) in want.into_iter().enumerate() {
                let at = m["bbox"][end][k].as_f64().unwrap();
                assert!((at - want).abs() < 1e-3, "C's box {end} {k}: {at} for {want}");
            }
        }
        run(&mut s, "edit.undo", json!({}));
        as_saved(&mut s, "the edit of C undone");
    }

    #[cfg(feature = "solidcore")]
    /// Features saved on a matched face of a sheet, by the 0.74.0 release CLI, whose match gave that
    /// face alone. In each design three 10 × 10 floors with an upright 10 × 10 face stitched on
    /// (`A` on the side y = 0, `D` and `E` on x = 0, 40 mm apart along y) have their edge x = 10
    /// matched to x = 15, the target facing up in one design and down in the other. Then the matched
    /// face of `A` and `D` is offset by 2 mm (`Off A`, `Off D`) and one inner point of its net raised
    /// by 1 mm (Edit Face), and that of `E` is split at x = 7. 0.74.0 used the face of `A` against its
    /// surface for the target facing up, that of `D` for the one facing down: such a face comes back
    /// from the sewing of an edited match with its net the other way round, on which Edit Face would
    /// refuse the saved edit, or raise another point.
    ///
    /// The raised face is (x(v), y, N(y)·B(v)), its area ∫∫|Sᵤ × Sᵥ| = 151.507105 mm² (N the cubic
    /// B-spline of the point over its knots 1/32 apart, B = 3v²(1 − v), x from the four points 15,
    /// 14⅙, ⅚, 0; Gauss quadrature); an offset plane keeps its 150 mm², 2 mm to the side the target
    /// faces. Opened and built from nothing, all is as saved. With each match asked to keep the
    /// other faces, each sheet has its upright too, 100 mm² more, and every feature is where it was; Undo
    /// goes back to the faces alone.
    #[test]
    fn features_on_a_matched_face_saved_by_0_74_0_stay_on_it() {
        let raised = 151.507_105;
        for (file, side) in [("match-then-features-target-up-0.74.0.sc", 2.0), ("match-then-features-target-down-0.74.0.sc", -2.0)] {
            let mut s = opened(file);
            let holds = |s: &mut Session, when: &str, upright: f64| {
                assert_eq!(failing(s), Vec::<String>::new(), "{file} {when}");
                let m = run(s, "inspect.measure", json!({}));
                let of =
                    |name: &str| m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == name)).unwrap_or_else(|| panic!("{name}: {m}"));
                let areas = [("A", raised + upright), ("D", raised + upright), ("E", 150.0 + upright), ("Off A", 150.0), ("Off D", 150.0)];
                for (name, want) in areas {
                    let area = of(name)["area_mm2"].as_f64().expect("an area");
                    println!("{file} {when}: {name} {area} mm²");
                    assert!((area - want).abs() < 1e-4, "{file} {when}: {name} has {area} mm² for {want}");
                }
                for name in ["Off A", "Off D"] {
                    for end in ["min", "max"] {
                        let z = of(name)["bbox"][end][2].as_f64().expect("a height");
                        assert!((z - side).abs() < 1e-6, "{file} {when}: {name} lies at z = {z}");
                    }
                }
                for (name, y, at) in [("A", 5.0, 8.125), ("D", 45.0, 41.875)] {
                    let r = run(s, "model.control_net", json!({"body": name, "face": [7, y, 0]}));
                    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
                    let up: Vec<[f64; 3]> = rows.into_iter().flatten().filter(|p| p[2].abs() > 1e-6).collect();
                    let [p] = up.as_slice() else { panic!("{file} {when}: {name}'s raised points: {up:?}") };
                    let off = p.iter().zip([5.0 / 6.0, at, 1.0]).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
                    assert!(off < 1e-9, "{file} {when}: {name}'s raised point is {p:?}");
                }
            };
            holds(&mut s, "as opened", 0.0);
            holds(&mut from_nothing(&s), "built from nothing", 0.0);
            for name in ["Match A", "Match D", "Match E"] {
                keep_others(&mut s, name);
            }
            holds(&mut s, "edited", 100.0);
            // Each sheet faced up as it was stitched, so the target facing down turns its upright over
            // with the rebuilt face, and the match says so: the upright of `E`, which faced +x (the
            // 0.74.0 CLI offsets it that way before the match), is offset the other way then.
            for name in ["Match A", "Match D", "Match E"] {
                let said = keeps(&s, name).1;
                assert_eq!(said.contains("were turned over with it"), side < 0.0, "{file} {name}: {said}");
            }
            run(&mut s, "surface.offset", json!({"faces": [[0, 85, 5]], "distance": 1, "body_name": "Off up"}));
            let m = run(&mut s, "inspect.measure", json!({}));
            let up = m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == "Off up")).unwrap_or_else(|| panic!("{m}"));
            for end in ["min", "max"] {
                let x = up["bbox"][end][0].as_f64().expect("a place");
                assert!((x - 0.5 * side).abs() < 1e-6, "{file}: the upright's offset lies at x = {x}");
            }
            run(&mut s, "edit.undo", json!({}));
            holds(&mut from_nothing(&s), "edited and built from nothing", 100.0);
            for _ in 0..3 {
                run(&mut s, "edit.undo", json!({}));
            }
            holds(&mut s, "the edits undone", 0.0);
        }
    }

    #[cfg(feature = "solidcore")]
    /// The sheet of [`sheet_and_slope`] with its Ø6 hole filled by a disc, the two stitched in the
    /// order `bodies`, and the coplanar sheet `Next` whose edge x = 25 a match picks. The body has
    /// the first one's name and, as the stitch numbers them, the last one's face first: its area
    /// is `first`.
    fn filled_hole(s: &mut Session, bodies: [&str; 2], first: f64) {
        sheet_and_slope(s, true);
        run(s, "surface.patch", json!({"sketch": "H", "body_name": "Disc"}));
        run(s, "surface.stitch", json!({"bodies": bodies, "allow_open": true}));
        flat(s, "XY", "Next", [25.0, 0.0], [35.0, 20.0]);
        assert_eq!(area_and_edges_of(s, bodies[0]).1, 5, "the disc is sewn into the hole");
        let st = s.world_state().unwrap();
        let sheet = &st.body(bodies[0]).unwrap().body;
        let area = sheet.faces(sheet.size() * 1e-2).unwrap()[0].area;
        assert!((area - first).abs() < 1.0, "the first face: {area} mm²");
    }

    #[cfg(feature = "solidcore")]
    /// With no pick, a match rebuilds the body's first face: here the plate (400 − 9π mm²), whose
    /// centroid (10, 10) lies in its hole, on the disc that fills it. The plate is rebuilt to x =
    /// 25 and the disc stays in its hole: 25 × 20 = 500 mm² in two faces, 4 + 1 kernel edges, and
    /// nothing to warn of.
    #[test]
    fn surface_match_without_a_pick_rebuilds_the_first_face_round_a_filled_hole() {
        let mut s = Session::default();
        filled_hole(&mut s, ["Disc", "A"], 400.0 - 9.0 * std::f64::consts::PI);
        let r = run(&mut s, "surface.match", json!({"body": "Disc", "target": "Next", "edges": [[25, 10, 0]], "order": "g1"}));
        assert!(r["warning"].is_null(), "{r}");
        let (area, edges) = area_and_edges_of(&mut s, "Disc");
        assert!((area - 500.0).abs() < 1e-3, "area {area}");
        assert_eq!(edges, 5);
    }

    #[cfg(feature = "solidcore")]
    /// The same sheet stitched the other way round: the disc (9π mm²) is the first face, so it is
    /// the one a match with no pick rebuilds, as 0.69.0 did, from its far side x = 7 to x = 25: over
    /// the plate, which stays. The reply says the two cross.
    #[test]
    fn surface_match_says_a_rebuilt_disc_lies_over_the_plate_round_it() {
        let mut s = Session::default();
        filled_hole(&mut s, ["A", "Disc"], 9.0 * std::f64::consts::PI);
        let r = run(&mut s, "surface.match", json!({"body": "A", "target": "Next", "edges": [[25, 10, 0]], "order": "g1"}));
        assert!(r["warning"].as_str().is_some_and(|w| w.contains("the rebuilt face crosses or ends on another face of the body")), "{r}");
    }

    #[cfg(feature = "solidcore")]
    /// A match that closes the sheet leaves a surface body, no solid (Stitch makes one). A 10 mm box
    /// of sheets whose lid stops at x = 8: its edge matched onto the plane sheet that starts at the
    /// box's rim x = 10 makes the lid whole, sewn to the rim all round. Six faces of 100 mm², and a
    /// cube's 12 edges, two of them in two pieces where the short lid's corners split the rim.
    ///
    /// All faces of the closed sheet face outwards, whichever way the target faces: up, down (its
    /// sketch plane facing down), or down by Reverse Normal. An Offset of the lid by 2 mm so lies at
    /// z = 12, and the warning says that the lid faces the other way than the target in the last two.
    /// The lid alone (`keep_other_faces: false`) faces as the target does, turned over by Reverse
    /// Normal too (#42459): down on the last two, where its Offset lies at z = 10 − 2 = 8.
    #[test]
    fn surface_match_that_closes_the_sheet_leaves_a_surface_body() {
        for (target, down, alone) in [("up", false, 12.0), ("down", true, 8.0), ("reversed", true, 8.0)] {
            closes_the_sheet(target, down, alone);
        }
    }

    #[cfg(feature = "solidcore")]
    /// [`surface_match_that_closes_the_sheet_leaves_a_surface_body`] for one target, facing `down` or
    /// not; an Offset of the lid alone lies at z = `alone`.
    fn closes_the_sheet(target: &str, down: bool, alone: f64) {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rim"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Rim", "distance": 10, "body_name": "A"}));
        flat(&mut s, "XY", "Floor", [0.0, 0.0], [10.0, 10.0]);
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Above"}));
        flat(&mut s, "Above", "Lid", [0.0, 0.0], [8.0, 10.0]);
        run(&mut s, "surface.stitch", json!({"bodies": ["A", "Floor", "Lid"], "allow_open": true}));
        if target == "down" {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 10], "x_dir": [-1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Tg sketch"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": "Tg sketch", "body_name": "Tg"}));
        } else {
            flat(&mut s, "Above", "Tg", [10.0, 0.0], [20.0, 10.0]);
        }
        if target == "reversed" {
            run(&mut s, "surface.reverse_normal", json!({"body": "Tg"}));
        }
        let (area, edges) = area_and_edges(&mut s);
        assert!((area - 580.0).abs() < 1e-6, "area {area}");
        assert_eq!(edges, 15, "a cube's 12, two split at x = 8, and the lid's free one");
        let to_rim = json!({"body": "A", "faces": [[4, 5, 10]], "target": "Tg", "edges": [[10, 5, 10]], "order": "g1"});
        // Where the Offset of the lid by 2 mm lies.
        let offset = |s: &mut Session| {
            run(s, "surface.offset", json!({"faces": [[5, 5, 10]], "distance": 2, "body_name": "Off"}));
            let m = run(s, "inspect.measure", json!({}));
            let off = m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == "Off")).unwrap_or_else(|| panic!("{m}"));
            let at = ["min", "max"].map(|end| off["bbox"][end][2].as_f64().expect("a height"));
            assert!((at[1] - at[0]).abs() < 1e-6, "flat: {at:?}");
            run(s, "edit.undo", json!({}));
            at[0]
        };
        let mut lone = to_rim.clone();
        lone["keep_other_faces"] = json!(false);
        run(&mut s, "surface.match", lone);
        let z = offset(&mut s);
        assert!((z - alone).abs() < 1e-6, "target {target}: the lid alone, offset to z = {z}");
        run(&mut s, "edit.undo", json!({}));

        let r = run(&mut s, "surface.match", to_rim);
        assert_eq!(r["warning"].as_str().is_some_and(|w| w.contains("faces the other way than the target")), down, "target {target}: {r}");
        assert!(down || r["warning"].is_null(), "{r}");
        let z = offset(&mut s);
        assert!((z - 12.0).abs() < 1e-6, "target {target}: the lid of the closed sheet, offset to z = {z}");
        let (area, edges) = area_and_edges(&mut s);
        assert!((area - 600.0).abs() < 1e-6, "area {area}");
        assert_eq!(edges, 14);
        let st = s.world_state().unwrap();
        let a = st.body("A").unwrap();
        assert!(!a.body.is_surface(), "its shell closes");
        assert!(a.is_closed_sheet() && !a.is_closed(), "yet it is a surface body");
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

    /// The control points of `body`'s first face.
    #[cfg(feature = "solidcore")]
    fn net(s: &mut Session, body: &str) -> Value {
        run(s, "model.control_net", json!({"body": body, "face": {"index": 0}}))["control_points"].clone()
    }

    /// How many rows of those, one way or the other, lie at z = 0: of a sheet matched to an edge there,
    /// the seam's alone where it goes on from a wall under it, and one more for each order where it goes
    /// on from a flat face at z = 0.
    #[cfg(feature = "solidcore")]
    fn flat_rows(s: &mut Session, body: &str) -> usize {
        let points: Vec<Vec<[f64; 3]>> = serde_json::from_value(net(s, body)).unwrap();
        let z: Vec<Vec<f64>> = points.iter().map(|row| row.iter().map(|p| p[2]).collect()).collect();
        let rows = z.iter().filter(|row| row.iter().all(|z| z.abs() < 1e-6)).count();
        let columns = (0..z[0].len()).filter(|k| z.iter().all(|row| row[*k].abs() < 1e-6)).count();
        rows.max(columns)
    }

    /// `match-uneven-edges-flat-0.80.0.sc`, saved by the 0.80.0 release CLI: two G1 matches to edges
    /// whose halves differ in length, between a solid's curved wall and its flat top at z = 0 (#46635).
    /// `P` is a flat sheet that leans over an open edge, `B` a tube over a closed rim. 0.80.0 went on
    /// from the top, so two rows of control points lie at z = 0, the seam's and the next (three once
    /// the match is G2, by its CLI). Both stay so when opened, built from nothing, edited, and when the
    /// edit is undone; the areas are its CLI's too. The same match made again goes on from the wall: the
    /// seam's row alone is at z = 0.
    #[cfg(feature = "solidcore")]
    #[test]
    fn matches_to_uneven_edges_saved_by_0_80_0_keep_the_face_they_went_on_from() {
        let holds = |s: &mut Session, when: &str, want: [(&str, usize, f64); 2]| {
            assert_eq!(failing(s), Vec::<String>::new(), "{when}");
            for (body, rows, area) in want {
                let (got, _) = area_and_edges_of(s, body);
                assert_eq!(flat_rows(s, body), rows, "{when}: {body}");
                assert!((got - area).abs() < 1e-3, "{when}: {body} {got} mm² for {area}");
            }
        };
        let saved = [("P", 2, 997.925_827), ("B", 2, 3_301.556_450)];
        let mut s = opened("match-uneven-edges-flat-0.80.0.sc");
        holds(&mut s, "opened", saved);
        holds(&mut from_nothing(&s), "built from nothing", saved);
        for name in ["Match P", "Match B"] {
            press_ok(&mut s, name, "g2");
        }
        let edited = [("P", 3, 1_009.257_381), ("B", 3, 2_962.788_640)];
        holds(&mut s, "made G2", edited);
        holds(&mut from_nothing(&s), "made G2, built from nothing", edited);
        for _ in 0..2 {
            run(&mut s, "edit.undo", json!({}));
        }
        holds(&mut s, "undone", saved);
        for (name, body) in [("Match P", "P"), ("Match B", "B")] {
            let mut params = stored(&s, name);
            params["name"] = json!(name);
            run(&mut s, "timeline.delete", json!({"feature": name}));
            run(&mut s, "surface.match", params);
            assert_eq!(flat_rows(&mut s, body), 1, "{name}, made again");
        }
    }

    /// The flat sheet `P` upright at y = -3 over the solids `T` and `U`, alike and in one place: 20 deep
    /// under z = 0, between an uneven curved wall through (9.6, 4.8) and its mirror image in y = -3. `P` is
    /// matched G1 to the first edge of `T`, as `Matched`.
    ///
    /// From that edge's middle, near (13.6, 4.9), to the middle of the side `P` keeps, (15, -3, 31), the
    /// direction is (1.4, -7.9, 31): the flat top holds 8 / 32 = 0.25 of it and the wall nearly all, so the
    /// wall alone counts. On the chords, in the top, 0.80.0 found the top alone (its CLI: two rows at z = 0,
    /// three for G2, from either edge).
    #[cfg(feature = "solidcore")]
    fn sheet_over_two_uneven_walls() -> Session {
        let mut s = Session::default();
        for (sketch, body) in [("S", "T"), ("R", "U")] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
            run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [30, 0]], "degree": 2}));
            run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, -6]]}));
            run(&mut s, "sketch.spline.control_point", json!({"points": [[30, -6], [10, -16], [0, -6]], "degree": 2}));
            run(&mut s, "sketch.line", json!({"points": [[0, -6], [0, 0]]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": -20, "body_name": body}));
        }
        let points = json!([[[0, -3, 1], [30, -3, 1]], [[0, -3, 31], [30, -3, 31]]]);
        run(&mut s, "surface.from_net", json!({"net": {"control_points": points, "degree": {"u": 1, "v": 1}}, "body_name": "P"}));
        run(&mut s, "surface.match", json!({"body": "P", "target": "T", "edges": [[9.6, 4.8, 0]], "order": "g1", "name": "Matched"}));
        s
    }

    /// The design of `s` with its match `Matched` of `order` and as 0.80.0 saved it, built from nothing.
    #[cfg(feature = "solidcore")]
    fn as_saved_before(s: &Session, with: Continuity) -> Session {
        let mut old = (*s.doc).clone();
        let id = old.find_feature("Matched").unwrap().id;
        let FeatureKind::SurfaceMatch { edge_middle, order, .. } = &mut old.feature_mut(id).unwrap().kind else { panic!("not a match") };
        (*edge_middle, *order) = (false, with);
        from_nothing(&Session::new(old))
    }

    /// A match saved before keeps its result to the bit while it stays on the edges it had, also where
    /// they are picked at another point. Given another edge, or another target, it has no face to keep:
    /// it goes on from the wall, as a new match does. Both ways of editing do the same.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_saved_match_goes_on_from_the_wall_once_it_is_given_another_edge() {
        let new = sheet_over_two_uneven_walls();
        let mut g1 = as_saved_before(&new, Continuity::G1);
        let mut g2 = as_saved_before(&new, Continuity::G2);
        let (was, wanted) = (net(&mut g1, "P"), net(&mut g2, "P"));
        assert_eq!((flat_rows(&mut g1, "P"), flat_rows(&mut g2, "P")), (2, 3), "saved");
        for redefine in [true, false] {
            let edited = |change: Value| {
                let mut s = as_saved_before(&new, Continuity::G1);
                if redefine {
                    let mut params = stored(&s, "Matched");
                    params.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
                    run(&mut s, "timeline.redefine", json!({"feature": "Matched", "command": "surface.match", "params": params}));
                } else {
                    run(&mut s, "timeline.edit", json!({"feature": "Matched", "set": change}));
                }
                assert_eq!(failing(&s), Vec::<String>::new(), "{change}");
                s
            };
            assert_eq!(net(&mut edited(json!({"order": "g2"})), "P"), wanted, "another order, {redefine}");
            // (14.025, 4.95) is the edge at s = 0.55: x = 20 s + 10 s², y = 20 s (1 - s).
            for same in [[9.6, 4.8, 0.0], [14.025, 4.95, 0.0]] {
                assert_eq!(net(&mut edited(json!({"edges": [same]})), "P"), was, "the same edge at {same:?}, {redefine}");
            }
            for other in [json!({"edges": [[9.6, -10.8, 0]]}), json!({"edges": [[9.6, -10.8, 0]], "order": "g2"}), json!({"target": "U"})] {
                let mut s = edited(other.clone());
                assert_eq!(flat_rows(&mut s, "P"), 1, "{other}, {redefine}");
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(net(&mut s, "P"), was, "{other}, undone, {redefine}");
            }
        }
    }

    /// The same edge picked at another point while the history marker stands before the match keeps the
    /// result 0.80.0 saved: with the marker at the start, or after the target's step but before the sheet's.
    /// So it does while the target's step is suppressed, when nothing can tell which edge a point is on.
    /// Both ways of editing do the same; `timeline.redefine` needs the target. Rows and areas are those of
    /// [`matches_to_uneven_edges_saved_by_0_80_0_keep_the_face_they_went_on_from`]. (14.025, 4.95) is on the
    /// edge of `T` at s = 0.55 (x = 20 s + 10 s², y = 20 s (1 - s)), and (96, -13) is a fit point of `R`'s rim.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_match_saved_by_0_80_0_keeps_its_face_when_edited_behind_the_history_marker() {
        let to = |s: &mut Session, position: Value| {
            run(s, "timeline.rollback", json!({"position": position}));
        };
        let edit = |s: &mut Session, name: &str, at: [f64; 3], redefine: bool| {
            if redefine {
                let mut params = stored(s, name);
                params["edges"] = json!([at]);
                run(s, "timeline.redefine", json!({"feature": name, "command": "surface.match", "params": params}));
            } else {
                run(s, "timeline.edit", json!({"feature": name, "set": {"edges": [at]}}));
            }
        };
        let holds = |s: &mut Session, body: &str, area: f64, when: &str| {
            assert_eq!(failing(s), Vec::<String>::new(), "{when}");
            assert_eq!(flat_rows(s, body), 2, "{when}");
            let (got, _) = area_and_edges_of(s, body);
            assert!((got - area).abs() < 1e-3, "{when}: {got} mm² for {area}");
        };
        // The steps: S, Extrude1 (T), NetSurface1 (P), Match P, Rs, Extrude2 (R), Bs, SurfaceExtrude1 (B), Match B.
        for (name, body, maker, after_target, at, area) in
            [("Match P", "P", "Extrude1", 2, [14.025, 4.95, 0.0], 997.925_827), ("Match B", "B", "Extrude2", 6, [96.0, -13.0, 0.0], 3_301.556_450)]
        {
            for (position, redefine) in [(0, false), (0, true), (after_target, false), (after_target, true)] {
                let mut s = opened("match-uneven-edges-flat-0.80.0.sc");
                to(&mut s, json!(position));
                edit(&mut s, name, at, redefine);
                to(&mut s, json!("end"));
                holds(&mut s, body, area, &format!("{name}, marker at {position}, redefine {redefine}"));
            }
            let mut s = opened("match-uneven-edges-flat-0.80.0.sc");
            to(&mut s, json!(0));
            run(&mut s, "timeline.suppress", json!({"feature": maker, "suppressed": true}));
            edit(&mut s, name, at, false);
            run(&mut s, "timeline.suppress", json!({"feature": maker, "suppressed": false}));
            to(&mut s, json!("end"));
            holds(&mut s, body, area, &format!("{name}, its target suppressed"));
        }
    }

    /// Another edge given while the history marker stands before the target is still told from the one
    /// the match had: it goes on from the wall.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_saved_match_given_another_edge_behind_the_history_marker_goes_on_from_the_wall() {
        let new = sheet_over_two_uneven_walls();
        for redefine in [true, false] {
            let mut s = as_saved_before(&new, Continuity::G1);
            assert_eq!(flat_rows(&mut s, "P"), 2, "saved");
            run(&mut s, "timeline.rollback", json!({"position": 0}));
            let other = json!([[9.6, -10.8, 0]]);
            if redefine {
                let mut params = stored(&s, "Matched");
                params["edges"] = other;
                run(&mut s, "timeline.redefine", json!({"feature": "Matched", "command": "surface.match", "params": params}));
            } else {
                run(&mut s, "timeline.edit", json!({"feature": "Matched", "set": {"edges": other}}));
            }
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
            assert_eq!(failing(&s), Vec::<String>::new(), "{redefine}");
            assert_eq!(flat_rows(&mut s, "P"), 1, "{redefine}");
        }
    }

    /// `timeline.edit` with `edge_middle` gives a match saved before the result of a new one, to the bit,
    /// and keeps what was made on it: here a Reverse Normal.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_saved_match_takes_the_edges_middle_when_asked() {
        let mut new = sheet_over_two_uneven_walls();
        run(&mut new, "surface.reverse_normal", json!({"body": "P", "name": "Later"}));
        let wanted = net(&mut new, "P");
        let mut s = as_saved_before(&new, Continuity::G1);
        let was = net(&mut s, "P");
        assert_eq!((flat_rows(&mut new, "P"), flat_rows(&mut s, "P")), (1, 2), "a new match and a saved one");
        run(&mut s, "timeline.edit", json!({"feature": "Matched", "set": {"edge_middle": true}}));
        assert_eq!(failing(&s), Vec::<String>::new());
        assert!(s.doc.find_feature("Later").is_some());
        assert_eq!(net(&mut s, "P"), wanted);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(net(&mut s, "P"), was, "undone");
    }

    /// A closed rim of a wall and a flat top, and a sheet that flares from just above it to three times
    /// its size, 30 higher: near the seam it runs about halfway between the two, which cannot both hold it.
    /// 0.80.0 went on from the top (two rows at z = 0, by its CLI), and so does a new match, with a warning
    /// from every start of the sheet's curve. From the fourth point (3) the top is found alone by the
    /// second direction, across the rim to the middle of the side the sheet keeps; from the first (0) only
    /// on the chords.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_match_from_one_of_two_faces_at_a_closed_rim_says_so_wherever_the_sheet_starts() {
        const RIM: [[f64; 2]; 7] = [[20.0, 0.0], [12.0, 14.0], [-3.0, 12.0], [-14.0, 6.0], [-16.0, -5.0], [-4.0, -13.0], [10.0, -9.0]];
        let curve = |s: &mut Session, name: &str, start: usize, scale: f64, z: f64| {
            let points: Vec<[f64; 2]> = (0..7).map(|k| RIM[(start + k) % 7].map(|x| x * scale)).collect();
            run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
            run(s, "sketch.spline.fit_point", json!({"points": points, "periodic": true}));
            run(s, "sketch.finish", json!({}));
        };
        for start in [0, 3] {
            let mut s = Session::default();
            curve(&mut s, "Rim", 0, 1.0, 0.0);
            run(&mut s, "solid.extrude", json!({"sketch": "Rim", "distance": -20, "body_name": "T"}));
            curve(&mut s, "Low", start, 1.02, 1.0);
            curve(&mut s, "High", start, 3.0, 31.0);
            run(&mut s, "surface.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "body_name": "P"}));
            run(
                &mut s,
                "surface.match",
                json!({"body": "P", "faces": [[40.2, 0, 16]], "target": "T", "edges": [[-16, -5, 0]], "order": "g1", "name": "Matched"}),
            );
            assert_eq!(flat_rows(&mut s, "P"), 2, "start {start}");
            let warning = keeps(&s, "Matched").1;
            assert!(warning.contains("two faces of the target meet at the picked edges and cannot both hold this match"), "start {start}: {warning}");
        }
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
    /// `Cap` (#40202): the flat sheet, 30 long along y, from (10√2, y, 10√2) to (`x`, y, 20).
    fn flat_cap(x: f64) -> Session {
        let mut s = Session::default();
        sketch_flat_cap(&mut s, x);
        s
    }

    #[cfg(feature = "solidcore")]
    fn sketch_flat_cap(s: &mut Session, x: f64) {
        let d = 10.0 * 2.0f64.sqrt();
        // sketch x is z, sketch y is x, so the sketch's normal is +y
        let plane = json!({"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]});
        run(s, "sketch.create", json!({"plane": plane, "name": "Section"}));
        let line = run(s, "sketch.line", json!({"points": [[d, d], [20.0, x]]}))["created"]["curves"][0].clone();
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": "Section", "curves": [line], "distance": 30, "body_name": "Cap"}));
    }

    #[cfg(feature = "solidcore")]
    /// `Cap` and its mirror image in the plane x = 0 stitched, and `inspect.continuity` of their one
    /// shared edge at `at`: the worst angle (degrees) and curvature jump (1/mm) of 65 samples.
    fn mirrored_seam(s: &mut Session, at: [f64; 3]) -> (f64, f64) {
        let image = run(s, "solid.mirror", json!({"bodies": ["Cap"], "plane": "YZ"}))["created_bodies"][0].clone();
        run(s, "surface.stitch", json!({"bodies": ["Cap", image], "allow_open": true}));
        let v = run(s, "inspect.continuity", json!({"body": "Cap", "edges": [at], "samples": 65}));
        let edges = v["bodies"][0]["edges"].as_array().cloned().unwrap_or_default();
        assert_eq!(edges.len(), 1, "one shared edge at {at:?}: {v}");
        let of = |k: &str| edges[0][k]["value"].as_f64().unwrap_or(f64::NAN);
        (of("normal_angle_deg"), of("curvature_jump_per_mm"))
    }

    #[cfg(feature = "solidcore")]
    /// #40202: `order: mirror` leaves the mirror plane its edge lies in at a right angle. The flat
    /// cap rises 20 − 10√2 over 10√2, atan(√2 − 1) = 22.5°, so it meets its image at 45°; matched,
    /// the two meet at 0° with one curvature. The edge is the cap's own (no target), or that of a
    /// flat sheet in the plane itself, which no other order can go on from, and to which the cap
    /// ending at x = 1 is moved.
    #[test]
    fn a_match_leaves_its_mirror_plane_square() {
        let mut s = flat_cap(0.0);
        let (angle, _) = mirrored_seam(&mut s, [0.0, 15.0, 20.0]);
        assert!((angle - 45.0).abs() < 0.01, "flat halves: {angle}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        let r = run(&mut s, "surface.match", json!({"body": "Cap", "edges": [[0, 15, 20]], "order": "mirror", "plane": "YZ"}));
        assert!(r["warning"].is_null(), "{r}");
        let (angle, jump) = mirrored_seam(&mut s, [0.0, 15.0, 20.0]);
        assert!(angle < 0.01 && jump < 0.01, "its own edge: {angle}°, {jump} /mm");
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let v = run(&mut cold, "inspect.continuity", json!({"body": "Cap", "edges": [[0, 15, 20]], "samples": 65}));
        assert_eq!(v["bodies"][0]["edges"][0]["normal_angle_deg"]["value"].as_f64(), Some(angle), "reopened: {v}");

        let mut s = flat_cap(1.0);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Middle"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 10], "p1": [30, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "Middle", "body_name": "Wall"}));
        let plane = json!({"origin": [0, 0, 0], "normal": [-1, 0, 0]});
        run(&mut s, "surface.match", json!({"body": "Cap", "target": "Wall", "edges": [[0, 15, 20]], "order": "mirror", "plane": plane}));
        let (angle, jump) = mirrored_seam(&mut s, [0.0, 15.0, 20.0]);
        assert!(angle < 0.01 && jump < 0.01, "the wall's edge: {angle}°, {jump} /mm");
    }

    #[cfg(feature = "solidcore")]
    /// A closed rim in the mirror plane, which the plane is found from: the cone from radius 10 at
    /// x = 0 to radius 5 at x = 20 meets its image at 2·atan(5/20) = 28.0725°, and once matched at 0°.
    #[test]
    fn a_match_finds_the_mirror_plane_of_a_closed_rim() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
        let line = run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 5]]}))["created"]["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.revolve", json!({"sketch": "Section", "curves": [line], "axis": "X", "angle": "360 deg", "body_name": "Cap"}));
        let (angle, _) = mirrored_seam(&mut s, [0.0, 0.0, 10.0]);
        assert!((angle - 2.0 * 0.25f64.det_atan2(1.0).to_degrees()).abs() < 0.01, "cone halves: {angle}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "surface.match", json!({"body": "Cap", "faces": [[10, 0, 7.5]], "edges": [[0, 0, 10]], "order": "mirror"}));
        let (angle, jump) = mirrored_seam(&mut s, [0.0, 0.0, 10.0]);
        assert!(angle < 0.01 && jump < 0.01, "{angle}°, {jump} /mm");
    }

    #[cfg(feature = "solidcore")]
    /// What a mirrored match refuses, at every level the parameters are checked at: a straight edge
    /// with no plane, an edge off the plane (with the distance), a plane beside another order, and a
    /// match with no target in another order.
    #[test]
    fn a_match_off_its_mirror_plane_is_refused() {
        let mut s = flat_cap(0.0);
        let with = |more: Value| {
            let mut p = json!({"body": "Cap", "edges": [[0, 15, 20]]});
            for (k, v) in more.as_object().unwrap() {
                p[k] = v.clone();
            }
            p
        };
        for (more, says) in [
            (json!({"order": "mirror"}), "pick the mirror plane"),
            (json!({"order": "Mirror", "plane": {"origin": [-0.5, 0, 0], "normal": [1, 0, 0]}}), "0.500 mm off it"),
            (json!({"order": "mirror", "plane": "nowhere"}), "nowhere"),
            (json!({"order": "g1", "target": "Cap", "plane": "YZ"}), "`plane` goes with `order` mirror"),
            (json!({"order": "g1"}), "`target` is required"),
            (json!({"order": "mirror", "plane": "YZ", "target": 5}), "`target` is required"),
        ] {
            let before = s.doc.to_json();
            let e = s.execute("surface.match", &with(more.clone())).unwrap_err().to_string();
            assert!(e.contains(says), "{more}: {e}");
            assert_eq!(s.doc.to_json(), before, "{more}: a refused match changes nothing");
        }
    }

    #[cfg(feature = "solidcore")]
    /// #40202: with the design active, a match of a sheet in a moved component takes its mirror
    /// plane where it is picked, as it takes the edge: given by coordinates, by formulas, by the
    /// name of a construction plane of the design or as a face of one of its bodies. The rebuilt
    /// face is the one the same sheet gets unmoved, and stays it when the part moves again.
    #[test]
    fn a_match_takes_its_mirror_plane_onto_a_moved_body() {
        let area = |s: &mut Session| run(s, "model.faces", json!({"body": "Cap"}))["faces"][0]["area"].as_f64().unwrap();
        let mut home = flat_cap(0.0);
        run(&mut home, "surface.match", json!({"body": "Cap", "edges": [[0, 15, 20]], "order": "mirror", "plane": "YZ"}));
        let want = area(&mut home);
        for plane in [
            json!({"origin": [50, 0, 0], "normal": [1, 0, 0]}),
            json!({"origin": ["shift", 0, 0], "normal": [1, 0, 0]}),
            json!("Middle"),
            json!({"face": [50, 15, 105]}),
        ] {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "shift", "expression": "50 mm"}));
            run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 50, "name": "Middle"}));
            run(&mut s, "solid.box", json!({"corner": [45, 0, 100], "length": 5, "width": 30, "height": 10, "body_name": "Stop"}));
            run(&mut s, "component.create", json!({"name": "Part", "activate": true, "grounded": false}));
            sketch_flat_cap(&mut s, 0.0);
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 7], "space": "world"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "surface.match", json!({"body": "Cap", "edges": [[50, 15, 27]], "order": "mirror", "plane": plane}));
            assert!((area(&mut s) - want).abs() < 1e-9 * want, "{plane}");
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [3, 0, 0], "space": "world"}));
            assert!((area(&mut s) - want).abs() < 1e-9 * want, "{plane}: moved again");
        }
    }

    #[cfg(feature = "solidcore")]
    /// #40202: a planar face is the mirror plane under the strict parameter check too, as the command
    /// takes it, in `timeline.redefine` as well, and the published schema lists it. The face is the
    /// side at x = 0 of a box beside the cap, so the match is the one in YZ.
    #[test]
    fn a_match_takes_a_face_as_its_mirror_plane_under_the_strict_check() {
        let area = |s: &mut Session| run(s, "model.faces", json!({"body": "Cap"}))["faces"][0]["area"].as_f64().unwrap();
        let given = |plane: Value| json!({"body": "Cap", "edges": [[0, 15, 20]], "order": "mirror", "plane": plane});
        let mut home = flat_cap(0.0);
        run(&mut home, "surface.match", given(json!("YZ")));
        let want = area(&mut home);

        let mut s = flat_cap(0.0);
        run(&mut s, "solid.box", json!({"corner": [-5, 0, 100], "length": 5, "width": 30, "height": 10, "body_name": "Stop"}));
        s.param_check = crate::schema::ParamCheck::Strict;
        let face = || given(json!({"face": [0, 15, 105]}));
        run(&mut s, "surface.match", face());
        assert!((area(&mut s) - want).abs() < 1e-9 * want, "{} for {want}", area(&mut s));
        let id = s.doc.features.last().unwrap().id;
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.match", "params": given(json!("YZ"))}));
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.match", "params": face()}));
        assert!((area(&mut s) - want).abs() < 1e-9 * want, "redefined: {} for {want}", area(&mut s));
        assert!(matches!(s.doc.feature(id).unwrap().kind.mirror_planes()[..], [solidcraft_doc::PlaneRef::Face { .. }]));
        assert!(s.execute("surface.match", &given(json!({"face": "no point"}))).is_err());

        let schema = COMMANDS[0].contract.unwrap().input_schema().to_value();
        assert!(schema["properties"]["plane"].to_string().contains("/PlaneOrFace"), "{}", schema["properties"]["plane"]);
    }

    #[cfg(feature = "solidcore")]
    /// #40202, #36313: the mirror plane lies on the sheet, also where the target is in a component
    /// moved another way.
    #[test]
    fn a_mirrored_match_keeps_its_plane_on_the_sheet() {
        let area = |s: &mut Session| run(s, "model.faces", json!({"body": "Cap"}))["faces"][0]["area"].as_f64().unwrap();
        // `Wall` in the plane x = `off`, its top edge at z = 20 − `down`.
        let wall = |s: &mut Session, off: f64, down: f64| {
            run(s, "sketch.create", json!({"plane": {"origin": [off, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Middle"}));
            run(s, "sketch.rectangle.two_point", json!({"p0": [0, 10.0 - down], "p1": [30, 20.0 - down]}));
            run(s, "sketch.finish", json!({}));
            run(s, "surface.patch", json!({"sketch": "Middle", "body_name": "Wall"}));
        };
        let mut home = flat_cap(1.0);
        wall(&mut home, 0.0, 0.0);
        let plane = json!({"origin": [0, 0, 0], "normal": [-1, 0, 0]});
        run(&mut home, "surface.match", json!({"body": "Cap", "target": "Wall", "edges": [[0, 15, 20]], "order": "mirror", "plane": plane}));
        let want = area(&mut home);

        // The cap's part is moved by (50, 0, 7), the wall's by (20, 0, 12): the edge is at (50, y, 27).
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "activate": true, "grounded": false}));
        sketch_flat_cap(&mut s, 1.0);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Other", "activate": true, "grounded": false}));
        wall(&mut s, 30.0, 5.0);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 7], "space": "world"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [20, 0, 12], "space": "world"}));
        let plane = json!({"origin": [50, 0, 0], "normal": [-1, 0, 0]});
        run(&mut s, "surface.match", json!({"body": "Cap", "target": "Wall", "edges": [[50, 15, 27]], "order": "mirror", "plane": plane}));
        assert!((area(&mut s) - want).abs() < 1e-9 * want, "two parts: {} for {want}", area(&mut s));
    }

    #[cfg(feature = "solidcore")]
    /// #36313: Surface Match reads its target where it is shown from the sheet's frame and takes
    /// each operand's picks in that operand's own frame, regardless of which component is active.
    #[test]
    fn surface_match_reads_target_in_a_moved_component_where_it_is_shown() {
        let setup = |active_part: bool| {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ST"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": "ST", "body_name": "T"}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [25, 0, 0]}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SS"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": "SS", "body_name": "S"}));
            if active_part {
                run(&mut s, "component.activate", json!({"component": "Part"}));
            }
            s
        };
        let area_of_s = |s: &mut Session| {
            let m = run(s, "inspect.measure", json!({}));
            m["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == "S")).and_then(|b| b["area_mm2"].as_f64()).expect("body S")
        };

        // Root active: picking the target where it was modelled (x = 10) is refused; picking
        // where it is shown (x = 25) grows S from 400 mm² to 500 mm² (25 x 20), survives reopen,
        // and follows the target when its component moves again.
        let mut s = setup(false);
        assert!(
            s.execute("surface.match", &json!({"body": "S", "target": "T", "faces": [[10, 10, 0]], "edges": [[10, 10, 0]], "order": "g1"})).is_err()
        );
        run(&mut s, "surface.match", json!({"body": "S", "target": "T", "faces": [[10, 10, 0]], "edges": [[25, 10, 0]], "order": "g1"}));
        let area = area_of_s(&mut s);
        assert!((area - 500.0).abs() < 1e-3, "root active: expected 500 mm², got {area}");
        let b = s.world_state().unwrap().body("S").unwrap().body.outline_bounds();
        assert!((b.min.x - 0.0).abs() < 1e-3 && (b.max.x - 25.0).abs() < 1e-3, "{b:?}");

        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((area_of_s(&mut cold) - 500.0).abs() < 1e-3, "cold reopen keeps 500 mm²");

        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [5, 0, 0]}));
        let moved_area = area_of_s(&mut s);
        assert!((moved_area - 600.0).abs() < 1e-3, "moving target further updates match: {moved_area}");

        // Target's own component active (the silent no-op case): S still reaches T at x = 25.
        let mut s = setup(true);
        let match_id = run(
            &mut s,
            "surface.match",
            json!({"body": "S", "target": "T", "faces": [[10, 10, 0]], "edges": [[25, 10, 0]], "order": "g1"}),
        )["feature"]
            .as_u64()
            .unwrap();
        let area = area_of_s(&mut s);
        assert!((area - 500.0).abs() < 1e-3, "Part active: expected 500 mm², got {area}");
        let b = s.world_state().unwrap().body("S").unwrap().body.outline_bounds();
        assert!((b.min.x - 0.0).abs() < 1e-3 && (b.max.x - 25.0).abs() < 1e-3, "{b:?}");

        // Edit Feature (timeline.redefine) and Move to Component keep the picks on their own bodies.
        run(
            &mut s,
            "timeline.redefine",
            json!({"feature": match_id, "command": "surface.match", "params": {"body": "S", "target": "T", "faces": [[10, 10, 0]], "edges": [[25, 10, 0]], "order": "g1"}}),
        );
        assert!((area_of_s(&mut s) - 500.0).abs() < 1e-3, "redefine keeps 500 mm²");
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.move_features", json!({"features": [match_id], "component": "root"}));
        assert!((area_of_s(&mut s) - 500.0).abs() < 1e-3, "moving match feature to root keeps 500 mm²");

        // Sheet and target in two separately moved and rotated components, with the root active:
        // PartA turned +90 deg about Z and shifted +100 X so (0..20, 0..20) shows at (80..100, 0..20);
        // PartB shifted to (105..115, 0..20) so its edge at x = 105 meets PartA's x = 100 edge across a 5 mm gap.
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "PartA", "grounded": false}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SA"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "SA", "body_name": "S"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "PartB", "grounded": false}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SB"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "SB", "body_name": "T"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "PartA:1", "matrix": [[0, -1, 0, 100], [1, 0, 0, 0], [0, 0, 1, 0]]}));
        run(&mut s, "occurrence.move", json!({"occurrence": "PartB:1", "space": "world", "translate": [105, 0, 0]}));
        run(&mut s, "surface.match", json!({"body": "S", "target": "T", "faces": [[90, 10, 0]], "edges": [[105, 10, 0]], "order": "g1"}));
        let area = area_of_s(&mut s);
        assert!((area - 500.0).abs() < 1e-3, "two moved parts: expected 500 mm², got {area}");
        let b = s.world_state().unwrap().body("S").unwrap().body.outline_bounds();
        assert!((b.min.x - 80.0).abs() < 1e-3 && (b.max.x - 105.0).abs() < 1e-3, "{b:?}");
    }

    #[cfg(feature = "solidcore")]
    /// A flat rectangle as a surface body.
    fn flat_sheet(s: &mut Session, name: &str, p0: [f64; 2], p1: [f64; 2]) {
        let sketch = format!("{name} sketch");
        run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": sketch, "body_name": name}));
    }

    #[cfg(feature = "solidcore")]
    fn sheet_area(s: &mut Session) -> f64 {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "P").unwrap()["area_mm2"].as_f64().unwrap()
    }

    #[cfg(feature = "solidcore")]
    /// Several sides at once (#46636). A 20 x 20 face, x and y from 5 to 25, in a 30 x 30 gap between
    /// four flat sheets: all four sides moved to the gap's edges give 30 · 30 = 900 mm². The left (g2)
    /// and the front side (g0) alone give the corners (0, 0), (30, 0), (25, 25) and (0, 30), the one
    /// between the two sides not listed staying: between straight lines (30 · 25 + 25 · 30) / 2 = 750 mm².
    /// The two sides not listed are not straight: as the far side of a match of one, each keeps its two
    /// outermost rows, and its own points follow the corner that moved, by (-5, 5) or (5, -5), in shares w
    /// that fall from 1 to 0 with the least bending, the last two 0.
    /// - The back side crosses the left one's three rows and the right one's two, five points: 1, a, b, 0,
    ///   0. The sum of squares of 1 - 2a + b, a - 2b and b is least for 5a - 4b = 2 and 4a - 6b = 1:
    ///   a = 4/7, b = 3/14.
    /// - The right side crosses the front one's row and the back one's two: 1, 0, 0.
    ///
    /// A point t along the back side is (5 + 20t - 5W, 25 + 5W), W the curve of the shares. The area under
    /// it over y = 25, of 5W (20 - 5W') dt, is 100 times the integral of W, and 12.5. That integral is the
    /// shares' mean: 5/14 and 1/3, where a straight side has 1/2. So the sides take away 100 (1/2 - 5/14) =
    /// 100/7 and 100 (1/2 - 1/3) = 50/3, and 750 - 650/21 = 719.0476 mm² are left.
    #[test]
    fn a_match_moves_every_side_it_lists() {
        let mut s = Session::default();
        flat_sheet(&mut s, "P", [5.0, 5.0], [25.0, 25.0]);
        flat_sheet(&mut s, "L", [-20.0, 0.0], [0.0, 30.0]);
        flat_sheet(&mut s, "R", [30.0, 0.0], [50.0, 30.0]);
        flat_sheet(&mut s, "F", [0.0, -20.0], [30.0, 0.0]);
        flat_sheet(&mut s, "B", [0.0, 30.0], [30.0, 50.0]);
        let side = |target: &str, at: [f64; 3], order: &str| json!({"target": target, "edges": [at], "order": order});
        let (left, right) = (side("L", [0.0, 15.0, 0.0], "g2"), side("R", [30.0, 15.0, 0.0], "G1"));
        let (front, back) = (side("F", [15.0, 0.0, 0.0], "g0"), side("B", [15.0, 30.0, 0.0], "g3"));

        let made = run(&mut s, "surface.match", json!({"body": "P", "sides": [left, front, right, back]}));
        assert!(made["warning"].is_null(), "{made}");
        let id = made["feature"].as_u64().unwrap();
        assert!((sheet_area(&mut s) - 900.0).abs() < 1e-3, "{}", sheet_area(&mut s));

        let saved = s.doc.to_json();
        assert!(saved.contains("\"also\""));
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!((sheet_area(&mut opened) - 900.0).abs() < 1e-3);

        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.match", "params": {"body": "P", "sides": [front, left]}}));
        assert!((sheet_area(&mut s) - (750.0 - 650.0 / 21.0)).abs() < 1e-3, "{}", sheet_area(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert!((sheet_area(&mut s) - 900.0).abs() < 1e-3);
        run(&mut s, "edit.undo", json!({}));
        assert!((sheet_area(&mut s) - 400.0).abs() < 1e-3);

        // One entry is the match it is without `sides`, saved as that and refused as that.
        for keep in [json!(null), json!(false)] {
            let saved = |s: &mut Session, mut p: Value| {
                p["body"] = json!("P");
                p["keep_other_faces"] = keep.clone();
                let made = run(s, "surface.match", p);
                let kind = s.doc.feature(made["feature"].as_u64().unwrap()).unwrap().kind.clone();
                run(s, "edit.undo", json!({}));
                serde_json::to_value(kind).unwrap()
            };
            let one = saved(&mut s, json!({"sides": [left]}));
            assert_eq!(one, saved(&mut s, left.clone()));
            assert!(one.get("also").is_none(), "{one}");
        }
        let position = |s: &mut Session, p: Value| s.execute("surface.match", &p).unwrap_err().to_string();
        let mut alone = front.clone();
        alone["body"] = json!("P");
        assert_eq!(position(&mut s, json!({"body": "P", "sides": [front]})), position(&mut s, alone));

        let refused = |s: &mut Session, p: Value, why: &str| {
            let said = s.execute("surface.match", &p).unwrap_err().to_string();
            assert!(said.contains(why), "{p}: {said}");
        };
        refused(&mut s, json!({"body": "P", "sides": [left, right], "target": "L"}), "give either `sides` or `target`");
        for sides in [json!([]), json!(5), json!([left, right, front, back, left])] {
            refused(&mut s, json!({"body": "P", "sides": sides}), "`sides` must list 1 to 4 sides");
        }
        refused(
            &mut s,
            json!({"body": "P", "sides": [left, side("F", [15.0, 0.0, 0.0], "g5")]}),
            "side 2 of `sides`: `order` must be g0, g1, g2 or g3",
        );
        refused(
            &mut s,
            json!({"body": "P", "sides": [left, {"target": "F", "edge": [[15, 0, 0]]}]}),
            "side 2 of `sides` takes `target`, `edges` and `order`, not `edge`",
        );
        refused(&mut s, json!({"body": "P", "sides": [left, side("F", [15.0, 0.0, 0.0], "mirror")]}), "mirror is not supported yet");
        refused(&mut s, json!({"body": "P", "sides": [left, side("Nope", [15.0, 0.0, 0.0], "g1")]}), "no body `Nope`");
        refused(&mut s, json!({"body": "P", "sides": [left, right], "keep_other_faces": false}), "always stay");
    }

    #[cfg(feature = "solidcore")]
    /// A match of one side saved by 0.80.0 has the marks of one (`edge_middle` and `turned_side` off). Given
    /// a second side it is new in both, and back with the first alone it goes on reading the edge itself.
    #[test]
    fn a_saved_match_given_another_side_is_a_new_one() {
        let mut s = Session::default();
        flat_sheet(&mut s, "P", [5.0, 5.0], [25.0, 25.0]);
        flat_sheet(&mut s, "L", [-20.0, 0.0], [0.0, 30.0]);
        flat_sheet(&mut s, "F", [0.0, -20.0], [30.0, 0.0]);
        let side = |target: &str, at: [f64; 3]| json!({"target": target, "edges": [at], "order": "g1"});
        let (left, front) = (side("L", [0.0, 15.0, 0.0]), side("F", [15.0, 0.0, 0.0]));
        let made = run(&mut s, "surface.match", json!({"body": "P", "sides": [left]}));
        let id = made["feature"].as_u64().unwrap();
        let mut old = (*s.doc).clone();
        let FeatureKind::SurfaceMatch { turned_side, edge_middle, .. } = &mut old.feature_mut(id).unwrap().kind else { panic!("not a match") };
        (*turned_side, *edge_middle) = (false, false);
        let mut s = Session::new(old);
        for (sides, want) in [(json!([left]), [false, false]), (json!([left, front]), [true, true]), (json!([left]), [true, true])] {
            run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.match", "params": {"body": "P", "sides": sides}}));
            let FeatureKind::SurfaceMatch { turned_side, edge_middle, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not a match") };
            assert_eq!([*turned_side, *edge_middle], want, "{sides}");
        }
    }

    #[cfg(feature = "solidcore")]
    /// A target in a component that was moved is met where it is shown, each in its own place: the
    /// left sheet, modelled with its edge at x = 0, is shown 2 mm further left, so the face runs from
    /// x = -2 to x = 30 and covers 32 · 20 = 640 mm².
    #[test]
    fn each_side_meets_its_target_where_it_is_shown() {
        let mut s = Session::default();
        flat_sheet(&mut s, "P", [5.0, 5.0], [25.0, 25.0]);
        flat_sheet(&mut s, "R", [30.0, 5.0], [50.0, 25.0]);
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        flat_sheet(&mut s, "L", [-20.0, 5.0], [0.0, 25.0]);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [-2, 0, 0]}));
        let sides = json!([{"target": "L", "edges": [[-2, 15, 0]], "order": "g1"}, {"target": "R", "edges": [[30, 15, 0]], "order": "g1"}]);
        run(&mut s, "surface.match", json!({"body": "P", "sides": sides}));
        assert!((sheet_area(&mut s) - 640.0).abs() < 1e-3, "{}", sheet_area(&mut s));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [-1, 0, 0]}));
        assert!((sheet_area(&mut s) - 660.0).abs() < 1e-3, "{}", sheet_area(&mut s));
    }
}
