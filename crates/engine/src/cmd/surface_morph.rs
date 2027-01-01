//! `surface.morph`: deform a solid or sheet body (or selected faces of it) by mapping a base
//! reference surface onto a target reference surface.

use serde_json::Value;
use solidcraft_doc::{BodyName, Expr, FacePick, FeatureKind, MorphMapMode, MorphProjection, Position};

use super::CommandSpec;
use super::features::add_feature;
use super::surface::pick_on_body;
use crate::params::{bad, direction3, expr, str_, vec3};
use crate::schema::features::FeatureResult;
use crate::schema::surface_morph::MorphSurfaceParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<MorphSurfaceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("surface.morph", "Morph", crate::checked!("surface.morph", morph_surface))
        .begins_edit()
        .at("SURFACE", "MODIFY")
        .icon("surface_morph")
        .contract(&CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(
            "body: solid or surface body name; faces?: [[x,y,z]] (optional points on specific faces, default: whole body); base: body name carrying the base reference surface; base_face?: [x,y,z]; control: body name carrying the target reference surface; control_face?: [x,y,z]; projection?: normal|direction (default normal); direction?: [dx,dy,dz]; map_mode?: normal_to_normal|translate (default normal_to_normal); scale?: number or expr (default 1); tolerance?: length or expr (default 0.01 mm); flip_u?: bool; flip_v?: bool; swap_uv?: bool; keep_original?: bool",
        ),
];

fn morph_surface(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.morph";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    if s.model.state().body(&body).is_none() {
        return Err(bad(cmd, format!("no body `{body}`")));
    }
    let base = str_(p, "base").ok_or_else(|| bad(cmd, "`base` is required"))?.to_string();
    if s.model.state().body(&base).is_none() {
        return Err(bad(cmd, format!("no body `{base}`")));
    }
    let control = str_(p, "control").ok_or_else(|| bad(cmd, "`control` is required"))?.to_string();
    if s.model.state().body(&control).is_none() {
        return Err(bad(cmd, format!("no body `{control}`")));
    }

    let faces: Vec<cad_values::Vec3> = match p.get("faces") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            a.iter().map(|v| vec3(v).ok_or_else(|| bad(cmd, "`faces` entries must be [x, y, z] points"))).collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(cmd, "`faces` must be an array of [x, y, z] points")),
    };
    if faces.len() > 1024 {
        return Err(bad(cmd, "too many face picks"));
    }

    let base_face = match p.get("base_face") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Position(vec3(v).ok_or_else(|| bad(cmd, "`base_face` must be [x, y, z]"))?)),
    };
    let control_face = match p.get("control_face") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Position(vec3(v).ok_or_else(|| bad(cmd, "`control_face` must be [x, y, z]"))?)),
    };

    let projection = match p.get("projection").and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() {
        None | Some("normal") => MorphProjection::Normal,
        Some("direction") => {
            let d = p
                .get("direction")
                .and_then(direction3)
                .ok_or_else(|| bad(cmd, "`direction` [dx, dy, dz] is required when `projection` is \"direction\""))?;
            if !solidcraft_kernel::morph::direction_valid([d.x, d.y, d.z])? {
                return Err(bad(cmd, "`direction` must be a non-zero finite vector"));
            }
            MorphProjection::Direction { dir: d.into() }
        }
        Some(other) => return Err(bad(cmd, format!("unknown `projection` `{other}` (expected `normal` or `direction`)"))),
    };

    let map_mode = match p.get("map_mode").and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() {
        None | Some("normal_to_normal") => MorphMapMode::NormalToNormal,
        Some("translate") => MorphMapMode::Translate,
        Some(other) => return Err(bad(cmd, format!("unknown `map_mode` `{other}` (expected `normal_to_normal` or `translate`)"))),
    };

    let scale = expr(p, "scale").unwrap_or_else(|| Expr::from("1"));
    let tolerance = expr(p, "tolerance").unwrap_or_else(|| Expr::from("0.01 mm"));
    for (key, e) in [("scale", &scale), ("tolerance", &tolerance)] {
        super::features::typed(e).map_err(|why| bad(cmd, format!("{key}: {why}")))?;
    }
    let flip_u = p.get("flip_u").and_then(Value::as_bool).unwrap_or(false);
    let flip_v = p.get("flip_v").and_then(Value::as_bool).unwrap_or(false);
    let swap_uv = p.get("swap_uv").and_then(Value::as_bool).unwrap_or(false);
    let keep_original = p.get("keep_original").and_then(Value::as_bool).unwrap_or(false);

    // Each operand's points are read on that operand as it is modelled.
    let (mut faces, mut base_face, mut control_face) = (faces, base_face, control_face);
    if let Some(m) = pick_on_body(s, &body, cmd)? {
        for f in &mut faces {
            *f = solidcraft_doc::apply_point(&m, *f);
        }
    }
    for (operand, point) in [(&base, &mut base_face), (&control, &mut control_face)] {
        if let Some(m) = pick_on_body(s, operand, cmd)?
            && let Some(at) = point
        {
            at.0 = solidcraft_doc::apply_point(&m, at.0);
        }
    }
    add_feature(
        s,
        p,
        FeatureKind::SurfaceMorph {
            body: BodyName::from(body),
            faces: faces.into_iter().map(FacePick).collect(),
            base: BodyName::from(base),
            base_face,
            control: BodyName::from(control),
            control_face,
            projection,
            map_mode,
            scale,
            tolerance,
            flip_u,
            flip_v,
            swap_uv,
            keep_original,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;

    fn run(s: &mut Session, c: &str, p: Value) -> Value {
        s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
    }

    #[test]
    fn surface_morph_deforms_solid_box_and_supports_undo() {
        let mut s = Session::new(solidcraft_doc::Document::new("test"));
        // Target solid box: 10 x 10 x 2
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 2, "body_name": "Block"}));

        // Flat base sheet on Z = 0
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseSk"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "BaseSk", "body_name": "BaseSrf"}));

        // Raised target sheet on Z = 5
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "TopPl"}));
        run(&mut s, "sketch.create", json!({"plane": "TopPl", "name": "CtrlSk"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "CtrlSk", "body_name": "CtrlSrf"}));

        let vol_before = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume;
        run(
            &mut s,
            "surface.morph",
            json!({"body": "Block", "base": "BaseSrf", "control": "CtrlSrf", "scale": 1.0, "tolerance": 0.05, "name": "Morph1"}),
        );
        let morphed = s.model.state().body("Block").unwrap().body.clone();
        let m = solidcraft_kernel::measure(&morphed).unwrap();
        assert!((m.volume - vol_before).abs() < 1.0, "volume drifted: {} vs {}", m.volume, vol_before);
        assert!(m.bbox.min.z > 4.5 && m.bbox.max.z > 6.5, "expected block raised by +5 mm: {:?}", m.bbox);

        // Editing / redefining the Morph feature in place updates the body (scale 0.5 -> +2.5 mm)
        run(
            &mut s,
            "timeline.redefine",
            json!({
                "feature": "Morph1",
                "command": "surface.morph",
                "params": {"body": "Block", "base": "BaseSrf", "control": "CtrlSrf", "scale": 0.5, "tolerance": 0.05}
            }),
        );
        let edited = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap();
        assert!(edited.bbox.min.z > 2.0 && edited.bbox.min.z < 3.0, "expected block raised by +2.5 mm: {:?}", edited.bbox);

        // Undo redefine, then undo morph restores original position
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        let restored = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap();
        assert!(restored.bbox.min.z.abs() < 0.1);
    }

    #[test]
    fn surface_morph_rejects_bad_params() {
        let mut s = Session::new(solidcraft_doc::Document::new("test"));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 2, "body_name": "Block"}));
        assert!(s.execute("surface.morph", &json!({"body": "Nope", "base": "Block", "control": "Block"})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Nope", "control": "Block"})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Nope"})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Block", "projection": "direction"})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Block", "projection": "bogus"})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Block", "map_mode": "bogus"})).is_err());
        // Malformed picks must be rejected instead of silently dropped to whole-body / face 0.
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Block", "faces": "not-an-array"})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Block", "faces": [[1, 2]]})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Block", "base_face": [1, 2]})).is_err());
        assert!(s.execute("surface.morph", &json!({"body": "Block", "base": "Block", "control": "Block", "control_face": "bad"})).is_err());
        // Zero direction rejected; tiny finite direction accepted by direction parser.
        assert!(
            s.execute(
                "surface.morph",
                &json!({"body": "Block", "base": "Block", "control": "Block", "projection": "direction", "direction": [0, 0, 0]})
            )
            .is_err()
        );
    }

    /// A morph made while a turned component is active projects along the world direction given,
    /// as one made from the root does.
    #[test]
    fn surface_morph_direction_is_the_same_from_a_turned_component() {
        let mut s = Session::new(solidcraft_doc::Document::new("test"));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 2, "body_name": "Block"}));
        for (plane, sketch, sheet) in [("XY", "BaseSk", "BaseSrf"), ("TopPl", "CtrlSk", "CtrlSrf")] {
            if plane == "TopPl" {
                run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "TopPl"}));
            }
            run(&mut s, "sketch.create", json!({"plane": plane, "name": sketch}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [15, 15]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": sketch, "body_name": sheet}));
        }
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false, "activate": true}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 1, 0], "angle": "90 deg", "origin": [0, 0, 0]}));
        run(
            &mut s,
            "surface.morph",
            json!({"body": "Block", "base": "BaseSrf", "control": "CtrlSrf", "projection": "direction", "direction": [0, 0, 1], "tolerance": 0.05}),
        );
        let m = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap();
        assert!((m.bbox.min.z - 5.0).abs() < 0.1 && (m.bbox.max.z - 7.0).abs() < 0.1, "raised by 5 mm: {:?}", m.bbox);
    }

    #[test]
    fn surface_morph_respects_body_offsets_and_keep_original_placement() {
        let mut s = Session::new(solidcraft_doc::Document::new("test"));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 2, "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseSk"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "BaseSk", "body_name": "BaseSrf"}));
        run(&mut s, "surface.patch", json!({"sketch": "BaseSk", "body_name": "CtrlSrf"}));

        // Offset Block, BaseSrf, and CtrlSrf via document body_offsets (world placement).
        let mut block_off = solidcraft_doc::IDENTITY;
        block_off[3][0] = 100.0;
        let mut ctrl_world = block_off;
        ctrl_world[3][2] = 6.0;
        let doc_mut = std::sync::Arc::make_mut(&mut s.doc);
        doc_mut.body_offsets.insert("Block".into(), block_off);
        doc_mut.body_offsets.insert("BaseSrf".into(), block_off);
        doc_mut.body_offsets.insert("CtrlSrf".into(), ctrl_world);
        s.model.evaluate(&s.doc);

        run(
            &mut s,
            "surface.morph",
            json!({"body": "Block", "base": "BaseSrf", "control": "CtrlSrf", "scale": 1.0, "tolerance": 0.05, "keep_original": true, "name": "MorphOffset"}),
        );
        // The newly created copy must sit at X ∈ [100, 110] and Z ∈ [6, 8].
        let st = s.model.state();
        let copy = st.bodies.iter().find(|b| b.name != "Block" && b.name != "BaseSrf" && b.name != "CtrlSrf").unwrap();
        let m = solidcraft_kernel::measure(&copy.body).unwrap();
        assert!(m.bbox.min.x > 99.5 && m.bbox.max.x < 110.5, "Keep Original lost X offset: {:?}", m.bbox);
        assert!(m.bbox.min.z > 5.5 && m.bbox.max.z < 8.5, "Morph ignored CtrlSrf Z offset: {:?}", m.bbox);
    }

    /// `Block`, x and y from 2 to 8 and z from 13 to 15, lies on `Under`, a 10 x 10 x 3 box whose bottom is
    /// at the parameter `Low` = 10, and is morphed (`Lift`) from the top of `Under`, z = 13, onto the top of
    /// `Stand`, a box of the same size with its bottom at `High` = 20: z = 23. With `shift`, `Stand` is in a
    /// part shown that far along x. `slot` cuts the top of `Stand` in two, 1 mm deep from x = 8.5 to 9, and
    /// starts suppressed.
    fn block_lifted_onto_a_stand(shift: f64, slot: bool) -> Session {
        let mut s = Session::new(solidcraft_doc::Document::new("test"));
        for (name, at) in [("Low", "10 mm"), ("High", "20 mm")] {
            run(&mut s, "parameters.add", json!({"name": name, "expression": at}));
        }
        if shift != 0.0 {
            run(&mut s, "component.create", json!({"name": "StandPart", "grounded": false}));
        }
        let reference =
            |z: &str, name: &str| json!({"corner": [0, 0, z], "length": 10, "width": 10, "height": 3, "operation": "new", "body_name": name});
        run(&mut s, "solid.box", reference("High", "Stand"));
        if shift != 0.0 {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "occurrence.move", json!({"occurrence": "StandPart:1", "space": "world", "translate": [shift, 0, 0]}));
        }
        if slot {
            let at = json!([8.5, -1, 22]);
            let cut = json!({"corner": at, "length": 0.5, "width": 12, "height": 2, "operation": "cut", "targets": ["Stand"], "name": "Slot"});
            run(&mut s, "solid.box", cut);
            run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
        }
        run(&mut s, "solid.box", reference("Low", "Under"));
        run(&mut s, "solid.box", json!({"corner": [2, 2, 13], "length": 6, "width": 6, "height": 2, "operation": "new", "body_name": "Block"}));
        let (base, control) = (json!([5, 5, 13]), json!([5.0 + shift, 5, 23]));
        run(
            &mut s,
            "surface.morph",
            json!({"body": "Block", "base": "Under", "base_face": base, "control": "Stand", "control_face": control, "name": "Lift"}),
        );
        s
    }

    /// `s` saved and opened as a design from before the reference faces were named.
    fn without_face_names(s: &Session) -> Session {
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        for feature in saved["features"].as_array_mut().unwrap() {
            feature.as_object_mut().unwrap().remove("face_names");
        }
        Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap())
    }

    /// The box of `Block` as it is shown: x, then z, each from and to.
    fn block_box(s: &Session) -> [f64; 4] {
        let b = s.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
        [b.min.x, b.max.x, b.min.z, b.max.z]
    }

    fn near(got: [f64; 4], want: [f64; 4]) -> bool {
        got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3)
    }

    /// Morph keeps to the picked base and target faces when a parameter moves their bodies (#38548). The
    /// tops are 3 above `Low` and `High`, and the block starts at z = 13, so it is lifted to
    /// 13 + (High + 3) - (Low + 3) = 13 + High - Low. With `High` at 23, or `Low` at 13, the bottom of the
    /// box lies where its top was picked, and was used instead. Saved and opened again, and with `Stand`
    /// in a part shown 7 mm along x, it is the same.
    #[test]
    fn a_morph_follows_its_reference_faces_through_a_parameter_change() {
        let changes = [("High", 23, 26.0), ("High", 17, 20.0), ("High", 20, 23.0), ("Low", 13, 20.0), ("Low", 7, 26.0), ("Low", 10, 23.0)];
        for shift in [0.0, 7.0] {
            let mut made = block_lifted_onto_a_stand(shift, false);
            let lift = made.doc.find_feature("Lift").unwrap();
            assert!(lift.face_names.len() == 2 && lift.face_names.iter().all(|n| !n.is_empty()), "{:?}", lift.face_names);
            let mut opened = Session::new(solidcraft_doc::Document::from_json(&made.doc.to_json()).unwrap());
            for s in [&mut made, &mut opened] {
                let lifted = |z: f64| [2.0 + shift, 8.0 + shift, z, z + 2.0];
                assert!(near(block_box(s), lifted(23.0)), "shifted {shift}: {:?}", block_box(s));
                for (name, at, z) in changes {
                    let r = run(s, "parameters.change", json!({"name": name, "expression": format!("{at} mm")}));
                    assert_eq!(r["errors"], json!([]), "shifted {shift}, {name} = {at}: {r}");
                    assert!(near(block_box(s), lifted(z)), "shifted {shift}, {name} = {at}: {:?}, not from {z}", block_box(s));
                }
            }
        }
    }

    /// A design saved before the reference faces were named has only their points (#38548), and rebuilds as
    /// it did: with `High` at 17, `Stand` is z 17 to 20 and has no face at z = 23. Picked again, the face is
    /// named and followed, to 13 + 17 - 10 = 20.
    #[test]
    fn a_morph_saved_by_its_points_alone_finds_its_faces_there() {
        let mut s = without_face_names(&block_lifted_onto_a_stand(0.0, false));
        assert!(s.doc.find_feature("Lift").unwrap().face_names.is_empty());
        assert!(near(block_box(&s), [2.0, 8.0, 23.0, 25.0]), "{:?}", block_box(&s));
        let r = run(&mut s, "parameters.change", json!({"name": "High", "expression": "17 mm"}));
        assert!(r["errors"].to_string().contains("Morph: no face of Stand at"), "{r}");
        run(&mut s, "parameters.change", json!({"name": "High", "expression": "20 mm"}));
        run(&mut s, "timeline.edit", json!({"feature": "Lift", "set": {"control_face": [5, 5, 23]}}));
        let r = run(&mut s, "parameters.change", json!({"name": "High", "expression": "17 mm"}));
        assert_eq!(r["errors"], json!([]), "{r}");
        assert!(near(block_box(&s), [2.0, 8.0, 20.0, 22.0]), "{:?}", block_box(&s));
    }

    /// An edit that names another target body and sends no point takes the face at the point on that
    /// body, not the name of the old one's face. `Twin`, z 21 to 23, has its top where `Stand` has it.
    /// With `High` at 17 only `Stand` moves, so the block stays at 13 + 23 - 13 = 23; with `Low` at 13
    /// it goes to 13 + 23 - 16 = 20.
    #[test]
    fn a_morph_edited_to_another_target_body_names_the_face_there() {
        let mut s = block_lifted_onto_a_stand(0.0, false);
        run(&mut s, "timeline.delete", json!({"feature": "Lift"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 21], "length": 10, "width": 10, "height": 2, "operation": "new", "body_name": "Twin"}));
        run(
            &mut s,
            "surface.morph",
            json!({"body": "Block", "base": "Under", "base_face": [5, 5, 13], "control": "Stand", "control_face": [5, 5, 23], "name": "Lift"}),
        );
        let old = s.doc.find_feature("Lift").unwrap().face_names.clone();
        let r = run(&mut s, "timeline.edit", json!({"feature": "Lift", "set": {"control": "Twin"}}));
        assert_eq!(r["errors"].as_array().map_or(0, Vec::len), 0, "{r}");
        let new = s.doc.find_feature("Lift").unwrap().face_names.clone();
        assert_eq!(old[0], new[0], "the base face keeps its name");
        assert!(!new[1].is_empty() && new[1] != old[1], "{old:?}, then {new:?}");
        for (name, at, z) in [("High", 17, 23.0), ("Low", 13, 20.0)] {
            let r = run(&mut s, "parameters.change", json!({"name": name, "expression": format!("{at} mm")}));
            assert_eq!(r["errors"], json!([]), "{name} = {at}: {r}");
            assert!(near(block_box(&s), [2.0, 8.0, z, z + 2.0]), "{name} = {at}: {:?}, not from {z}", block_box(&s));
        }
    }

    /// A slot that splits the target face after it was picked leaves the morph on the piece at the picked
    /// point, as it was when only the point was kept (#38548): the feature does not ask for the face again.
    #[test]
    fn a_morph_target_split_by_a_slot_is_still_found() {
        let mut named = block_lifted_onto_a_stand(0.0, true);
        let mut by_point = without_face_names(&named);
        let lift = named.doc.find_feature("Lift").unwrap().id;
        let [with_names, with_points] = [&mut named, &mut by_point].map(|s| {
            run(s, "timeline.suppress", json!({"feature": "Slot", "suppressed": false}));
            (s.model.result(lift).unwrap().error.clone(), block_box(s))
        });
        assert_eq!(with_names.0, with_points.0);
        assert!(!with_names.0.unwrap_or_default().contains("reselect"));
        assert!(near(with_names.1, with_points.1), "{:?}, by its point {:?}", with_names.1, with_points.1);
    }
}
