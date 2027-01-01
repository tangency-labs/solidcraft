use super::*;
use crate::schema::render_lights::{Geometry, Light};
use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_doc::render_settings::RenderJob;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

fn save(s: &mut Session, patch: Value) {
    s.execute("render.settings.set", &json!({"name":"Studio", "set":patch})).unwrap();
}

#[test]
fn complete_shot_patch_accepts_all_known_fields_and_refuses_unknowns_without_mutation() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    save(&mut s, json!({"width":8,"height":8}));
    let before = s.doc.clone();
    let model = s.model.state();
    let camera = s.camera;
    let evaluations = s.evaluations;
    let undo = s.undo.len();
    let mut complete = json!(RenderSetup::default());
    complete["width"] = json!(16);
    complete["height"] = json!(12);
    complete["camera"] = json!(solidcraft_viewport::Camera { distance: 80.0, fov: 0.6, ..Default::default() });
    complete["job"] = json!({"method":"cpu_raytrace","options":{"path":{"max_depth":4},
        "progressive":{"samples_per_pixel":4,"seed":17},"lens":{"aperture_radius_mm":0.02,"focus_distance_mm":80.0},
        "output":{"linear_exr":true}}});
    for field in ["surfaces", "optics", "coats", "stage"] {
        complete[field] = json!([]);
    }
    assert_eq!(complete.as_object().unwrap().len(), 15);
    let expected: RenderSetup = serde_json::from_value(complete.clone()).unwrap();
    expected.validate().unwrap();
    let input = json!({"name":"Studio","set":complete});
    let original = input.clone();
    s.execute("render.settings.set", &input).unwrap();
    assert_eq!(s.doc.render.setups["Studio"], expected);
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.evaluations, evaluations);
    assert_eq!(s.camera, camera);
    assert!(Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!(s.doc.features, before.features);
    assert_eq!(s.doc.materials, before.materials);
    assert_eq!(input, original);
    let saved = s.doc.clone();
    s.execute("render.settings.set", &input).unwrap();
    assert!(Arc::ptr_eq(&saved, &s.doc));
    assert_eq!(s.undo.len(), undo + 1);
    for set in [json!({"unknown":true}), {
        let mut over_schema = complete;
        over_schema["unknown"] = json!(true);
        over_schema
    }] {
        let history = (s.revision, s.undo.len(), s.redo.len(), s.evaluations);
        assert!(s.execute("render.settings.set", &json!({"name":"Studio","set":set})).is_err());
        assert!(Arc::ptr_eq(&saved, &s.doc));
        assert!(Arc::ptr_eq(&model, &s.model.state()));
        assert_eq!(history, (s.revision, s.undo.len(), s.redo.len(), s.evaluations));
        assert_eq!(s.camera, camera);
    }
    assert_eq!(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap(), *s.doc);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc, saved);
    assert_eq!(s.camera, camera);
}

#[test]
fn environment_editor_rotation_wraps_and_each_edit_is_one_undo() {
    let mut s = Session::default();
    save(&mut s, json!({"job":{"method":"gpu_path","options":{"environment":{"kind":"sky"}}}}));
    for (degrees, expected) in [(215.0, -145.0), (540.0, -180.0), (-541.0, 179.0), (1e6, -80.0), (-1e6, 80.0)] {
        let before = s.doc.clone();
        let undo = s.undo.len();
        let result = s.execute("render.environment.set", &json!({"name":"Studio","rotation_deg":degrees})).unwrap();
        let angle = result["setup"]["job"]["options"]["environment"]["rotation_rad"].as_f64().unwrap().to_degrees();
        assert!((-180.0..180.0).contains(&angle));
        assert!((angle - expected).abs() < 1e-9);
        assert_eq!(s.undo.len(), undo + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc, before);
        s.execute("edit.redo", &json!({})).unwrap();
    }
    let undo = s.undo.len();
    s.execute("render.environment.set", &json!({"name":"Studio","intensity":2.5})).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    s.execute("render.environment.set", &json!({"name":"Studio","intensity":2.5})).unwrap();
    assert_eq!(s.undo.len(), undo + 1, "unchanged values do not add history");
}

#[test]
fn environment_editor_hostile_inputs_refuse_atomically() {
    let mut s = Session::default();
    save(&mut s, json!({"job":{"method":"gpu_path","options":{"environment":{"kind":"sky"}}}}));
    let before = s.doc.clone();
    let history = (s.revision, s.undo.len(), s.redo.len());
    for extra in [
        json!({"rotation_deg":1e6+1.0}),
        json!({"rotation_deg":-1e6-1.0}),
        json!({"rotation_deg":1e300}),
        json!({"rotation_deg":"NaN"}),
        json!({"rotation_deg":null}),
        json!({"intensity":-0.01}),
        json!({"intensity":100.01}),
        json!({"intensity":1e300}),
        json!({"intensity":"Infinity"}),
        json!({"rotation_deg":30,"intensity":101}),
        json!({"unexpected":true}),
        json!({}),
    ] {
        let mut request = json!({"name":"Studio"});
        request.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert!(s.execute("render.environment.set", &request).is_err(), "{request}");
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!(history, (s.revision, s.undo.len(), s.redo.len()));
    }
}

#[test]
fn environment_editor_preserves_source_and_refuses_absent_or_incompatible_environment() {
    let mut s = Session::default();
    save(&mut s, json!({"job":{"method":"cpu_raytrace","options":{"environment":{"color":[0.2,0.3,0.4],"intensity":1}}}}));
    let before = s.doc.clone();
    for request in [json!({"rotation_deg":30}), json!({"intensity":64.01})] {
        let mut params = json!({"name":"Studio"});
        params.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
        assert!(s.execute("render.environment.set", &params).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc));
    }
    let reply = s.execute("render.environment.set", &json!({"name":"Studio","intensity":64})).unwrap();
    assert_eq!(reply["setup"]["job"]["options"]["environment"]["color"], json!([0.2, 0.3, 0.4]));
    for job in [json!({"method":"raster"}), json!({"method":"gpu_path"}), json!({"method":"cpu_raytrace"})] {
        let before = s.doc.clone();
        assert!(s.execute("render.environment.set", &json!({"name":"Studio","set":{"job":job},"intensity":2})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc));
    }
}

#[test]
fn environment_editor_on_a_setup_that_does_not_exist_says_so() {
    let mut s = Session::default();
    save(&mut s, json!({"job":{"method":"raster"}}));
    let before = s.doc.clone();
    let history = (s.revision, s.undo.len(), s.redo.len());
    for params in [json!({"name":"Typo","intensity":2}), json!({"name":"Typo","set":{},"rotation_deg":30})] {
        let error = s.execute("render.environment.set", &params).unwrap_err().to_string();
        assert!(error.contains("there is no render setup named `Typo`"), "{params}: {error}");
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!(history, (s.revision, s.undo.len(), s.redo.len()));
    }
    // A saved setup whose job is the wrong kind keeps its own message.
    let error = s.execute("render.environment.set", &json!({"name":"Studio","intensity":2})).unwrap_err().to_string();
    assert!(error.contains("requires a typed raytrace setup"), "{error}");
}

#[test]
fn environment_editor_command_has_schemas_and_strict_validation() {
    let command = crate::find_command("render.environment.set").unwrap();
    assert!(command.contract.is_some());
    assert!(command.output.is_some());
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Default::default() };
    save(&mut s, json!({"job":{"method":"gpu_path","options":{"environment":{"kind":"sky"}}}}));
    let reply = s.execute("render.environment.set", &json!({"name":"Studio","intensity":2})).unwrap();
    assert_eq!(reply["setup"]["job"]["options"]["environment"]["intensity"], 2.0);
    assert!(s.execute("render.environment.set", &json!({"name":"Studio","intensity":2,"unknown":true})).is_err());
}

#[test]
fn shot_frame_edits_are_bounded_atomic_and_one_undo_per_edit() {
    let mut s = Session::default();
    save(&mut s, json!({"width":800,"height":600}));
    for patch in [
        json!({"width":1920,"height":1080}),
        json!({"width":1080,"height":1920}),
        json!({"exposure_ev":-32}),
        json!({"exposure_ev":32}),
        json!({"camera":{"target":[0,0,0],"yaw":0,"pitch":0,"distance":1e9,"fov":0}}),
    ] {
        let before = s.doc.clone();
        let undo = s.undo.len();
        let evaluations = s.evaluations;
        save(&mut s, patch.clone());
        assert_eq!(s.undo.len(), undo + 1);
        assert_eq!(s.evaluations, evaluations);
        save(&mut s, patch);
        assert_eq!(s.undo.len(), undo + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc, before);
    }
    let before = s.doc.clone();
    let undo = s.undo.len();
    for patch in [
        json!({"width":0}),
        json!({"height":0}),
        json!({"width":u32::MAX}),
        json!({"width":4096,"height":4096}),
        json!({"width":1e300}),
        json!({"exposure_ev":32.1}),
        json!({"exposure_ev":-32.1}),
        json!({"exposure_ev":null}),
        json!({"camera":{"target":[0,0,0],"yaw":0,"pitch":0,"distance":0,"fov":0}}),
    ] {
        assert!(s.execute("render.settings.set", &json!({"name":"Studio","set":patch})).is_err());
        assert!(Arc::ptr_eq(&s.doc, &before));
        assert_eq!(s.undo.len(), undo);
    }
}

#[test]
fn render_lights_visibility_commands_validate_and_echo_without_document_or_history_changes() {
    let mut s = Session::default();
    save(&mut s, json!({"width":800}));
    save(&mut s, json!({"width":900}));
    s.execute("edit.undo", &json!({})).unwrap();
    s.mark_saved();
    let document = s.doc.clone();
    let before = (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty());
    for (command, input) in [
        ("render.lights.solo", json!({"id":"directional:0","solo":true})),
        ("render.lights.solo", json!({"solo":false})),
        ("render.lights.mute", json!({"id":"area:3","mute":true})),
        ("render.lights.mute", json!({"id":"spot:7","mute":false})),
    ] {
        let reply = s.execute(command, &input).unwrap();
        for (key, value) in input.as_object().unwrap() {
            assert_eq!(reply.get(key), Some(value));
        }
        let spec = crate::find_command(command).unwrap();
        assert!(!spec.undoable && !spec.reads_model);
        let description = s.execute("engine.describe", &json!({"command":command})).unwrap();
        assert!(description["input"].is_object() && description["output"].is_object());
    }
    for (command, input) in [
        ("render.lights.solo", json!({"solo":true})),
        ("render.lights.solo", json!({"id":"point:8","solo":true})),
        ("render.lights.solo", json!({"id":"point:00","solo":true})),
        ("render.lights.solo", json!({"id":"directional:18446744073709551615","solo":true})),
        ("render.lights.solo", json!(["area:0", true])),
        ("render.lights.solo", json!({"id":"area:0","solo":"true"})),
        ("render.lights.mute", json!({"id":"area:4","mute":true})),
        ("render.lights.mute", json!({"id":"unknown:0","mute":true})),
        ("render.lights.mute", json!({"id":"area:0","mute":true,"save":true})),
        ("render.lights.mute", json!({"mute":true})),
    ] {
        assert!(s.execute(command, &input).is_err(), "{command}: {input}");
    }
    assert!(Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty()));
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.render.setups["Studio"].width, 900);
}

fn light_fixture(s: &mut Session, method: &str) {
    let options = if method == "gpu_path" { json!({"lighting":{}}) } else { json!({"lights":[],"punctual_lights":[],"area_lights":[]}) };
    save(s, json!({"job":{"method":method,"options":options}}));
}

#[test]
fn render_lights_small_area_pose_and_resize_preserve_aspect_and_emitting_side() {
    use crate::schema::render_lights::Geometry;
    use solidcraft_kernel::api::record::Vec3;
    let mut s = Session::default();
    save(
        &mut s,
        json!({"job":{"method":"cpu_raytrace","options":{"lights":[],"area_lights":[{
            "center_mm":[0,0,10],"edge_u_mm":[0.000002,0,0],"edge_v_mm":[0,-0.000004,0],"color":[1,1,1],"intensity":1
        }]}}}),
    );
    s.execute("render.lights.set", &json!({"name":"Studio","id":"area:0","set":{"azimuth_deg":90,"elevation_deg":45}})).unwrap();
    let before = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    let Geometry::Area { edge_u_mm: [ux, uy, uz], edge_v_mm: [vx, vy, vz], .. } = before[0].geometry else { panic!("area") };
    let u = Vec3::new(ux, uy, uz);
    let v = Vec3::new(vx, vy, vz);
    assert!((u.len() - 0.000002).abs() < 1e-12);
    assert!((v.len() / u.len() - 2.0).abs() < 1e-12);
    s.execute("render.lights.set", &json!({"name":"Studio","id":"area:0","set":{"size_mm":20}})).unwrap();
    let after = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    let Geometry::Area { edge_u_mm: [ux, uy, uz], edge_v_mm: [vx, vy, vz], .. } = after[0].geometry else { panic!("area") };
    let resized_u = Vec3::new(ux, uy, uz);
    let resized_v = Vec3::new(vx, vy, vz);
    assert!((resized_u.len() - 20.0).abs() < 1e-10);
    assert!((resized_v.len() - 40.0).abs() < 1e-10);
    assert!(
        solidcraft_viewport::surface::unit_direction(u.cross(v))
            .unwrap()
            .dot(solidcraft_viewport::surface::unit_direction(resized_u.cross(resized_v)).unwrap())
            > 0.999999
    );
}

#[test]
fn render_lights_edit_commands_publish_one_undo_and_preserve_other_settings() {
    let mut s = Session::default();
    light_fixture(&mut s, "cpu_raytrace");
    for (command, params) in [
        ("render.lights.add", json!({"name":"Studio","set":{"kind":"point"}})),
        (
            "render.lights.set",
            json!({"name":"Studio","id":"point:0","set":{"intensity_ev":2,"temperature_k":3200,"azimuth_deg":35,"elevation_deg":45,"distance_mm":100}}),
        ),
        ("render.lights.duplicate", json!({"name":"Studio","id":"point:0"})),
        ("render.lights.set", json!({"name":"Studio","id":"point:1","set":{"kind":"spot","aim_at":[0,0,0]}})),
        ("render.lights.remove", json!({"name":"Studio","id":"point:0"})),
    ] {
        let before = s.doc.clone();
        let undo = s.undo.len();
        let reply = s.execute(command, &params).unwrap();
        assert_eq!(s.undo.len(), undo + 1, "{command}");
        assert_eq!(reply["setup"]["width"], 1024);
        let changed = s.doc.clone();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc, before, "{command}");
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc, changed, "{command}");
    }
    let list = s.execute("render.lights.list", &json!({"setup":"Studio"})).unwrap();
    assert_eq!(list["lights"].as_array().unwrap().len(), 1);
    assert_eq!(list["lights"][0]["kind"], "spot");
    assert_eq!(list["lights"][0]["intensity"], 4.0);
    assert_eq!(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap(), *s.doc);
}

#[test]
fn render_lights_edit_refusals_are_atomic_for_hostile_numbers_ids_stale_reviews_and_caps() {
    let mut s = Session::default();
    light_fixture(&mut s, "cpu_raytrace");
    s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"point"}})).unwrap();
    for input in [
        json!({"name":"Studio","id":"point:0","set":{"intensity_ev":1e300}}),
        json!({"name":"Studio","id":"point:0","set":{"intensity_ev":7}}),
        json!({"name":"Studio","id":"point:0","set":{"temperature_k":999}}),
        json!({"name":"Studio","id":"point:0","set":{"softness":0.5}}),
        json!({"name":"Studio","id":"point:0","set":{"aim_at":[1e300,0,0]}}),
        json!({"name":"Studio","id":"point:0","set":{"distance_mm":-1}}),
        json!({"name":"Studio","id":"point:0","set":{"kind":"invalid"}}),
        json!({"name":"Studio","id":"area:0","set":{"intensity_ev":1}}),
        json!({"name":"Studio","id":"point:0","set":{"intensity_ev":1},"expected_revision":0}),
        json!({"name":"Studio","id":"point:0","set":{"save":true}}),
    ] {
        let document = s.doc.clone();
        let before = (s.undo.len(), s.redo.len(), s.revision, s.evaluations);
        assert!(s.execute("render.lights.set", &input).is_err(), "{input}");
        assert!(Arc::ptr_eq(&document, &s.doc));
        assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations));
    }
    for (kind, cap) in [("directional", 8), ("point", 8), ("area", 4)] {
        light_fixture(&mut s, "cpu_raytrace");
        for _ in 0..cap {
            s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":kind}})).unwrap();
        }
        let document = s.doc.clone();
        let before = (s.undo.len(), s.revision);
        assert!(s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":kind}})).is_err());
        assert!(s.execute("render.lights.duplicate", &json!({"name":"Studio","id":format!("{kind}:0")})).is_err());
        assert!(Arc::ptr_eq(&document, &s.doc));
        assert_eq!(before, (s.undo.len(), s.revision));
    }
    light_fixture(&mut s, "gpu_path");
    s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"directional","softness":0.5}})).unwrap();
    let document = s.doc.clone();
    for command in ["render.lights.add", "render.lights.duplicate"] {
        let params = if command.ends_with("add") {
            json!({"name":"Studio","set":{"kind":"directional","softness":0.5}})
        } else {
            json!({"name":"Studio","id":"directional:0"})
        };
        assert!(s.execute(command, &params).is_err());
        assert!(Arc::ptr_eq(&document, &s.doc));
    }
    for _ in 0..4 {
        s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"area"}})).unwrap();
    }
    assert!(s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"area"}})).is_err());
}

#[test]
fn render_lights_filter_copies_preserve_saved_settings_and_environment() {
    use crate::schema::render_lights::Visibility;
    let mut s = Session::default();
    light_fixture(&mut s, "gpu_path");
    s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"area"}})).unwrap();
    s.execute("render.lights.duplicate", &json!({"name":"Studio","id":"area:0"})).unwrap();
    let original = s.doc.render.setups["Studio"].clone();
    let mut copy = original.clone();
    let mut visibility = Visibility { solo: Some("area:1".into()), ..Default::default() };
    assert_eq!(crate::render_lights::filter(&mut copy, &visibility).unwrap(), None);
    let lights = crate::render_lights::inspect(&copy).unwrap();
    assert_eq!(lights[0].intensity, 0.0);
    assert!(lights[1].intensity > 0.0);
    visibility.muted.insert("area:1".into());
    crate::render_lights::filter(&mut copy, &visibility).unwrap();
    assert!(crate::render_lights::inspect(&copy).unwrap().iter().all(|light| light.intensity == 0.0));
    assert_eq!(s.doc.render.setups["Studio"], original);
    let mut raster = RenderSetup::default();
    let unchanged = raster.clone();
    visibility.solo = Some("directional:1".into());
    visibility.muted.clear();
    assert_eq!(crate::render_lights::filter(&mut raster, &visibility).unwrap(), Some([0.0, 1.0, 0.0]));
    assert_eq!(raster, unchanged);
}

#[test]
fn render_lights_list_unifies_cpu_families_and_keeps_source_slot_ids() {
    let mut s = Session::default();
    let directional = json!({"direction":[0,0,2],"color":[1,0.5,0.25],"intensity":3});
    let point = json!({"position_mm":[2,3,4],"color":[0.2,0.4,1],"intensity":2,"reference_distance_mm":10,"minimum_distance_mm":0.01});
    let mut spot = point.clone();
    spot["cone"] = json!({"emitted_axis":[0,0,-1],"inner_half_angle_radians":0.2,"outer_half_angle_radians":0.5});
    let area = json!({"center_mm":[0,0,10],"edge_u_mm":[4,0,0],"edge_v_mm":[0,-6,0],"color":[1,1,1],"intensity":4});
    save(
        &mut s,
        json!({"job":{"method":"cpu_raytrace","options":{
        "lights":[directional],"punctual_lights":[point,spot],"area_lights":[area]}}}),
    );
    let result = s.execute("render.lights.list", &json!({"setup":"Studio"})).unwrap();
    let lights = result["lights"].as_array().unwrap();
    assert_eq!(lights.len(), 4);
    for (light, (id, kind, name)) in lights.iter().zip([
        ("directional:0", "directional", "Key"),
        ("point:0", "point", "Fill"),
        ("spot:1", "spot", "Rim"),
        ("area:0", "area", "Light 4"),
    ]) {
        assert_eq!(light["id"], id);
        assert_eq!(light["kind"], kind);
        assert_eq!(light["name"], name);
        assert_eq!(light["implicit"], false);
    }
    assert_eq!(lights[0]["direction"], json!([0.0, 0.0, 2.0]));
    assert_eq!(lights[0]["colour"], json!([1.0, 0.5, 0.25]));
    assert_eq!(lights[1]["minimum_distance_mm"], 0.01);
    assert_eq!(lights[2]["outer_half_angle_radians"], 0.5);
    assert_eq!(lights[3]["edge_v_mm"], json!([0.0, -6.0, 0.0]));
    assert_eq!(lights[3]["name_key"], "render.light_default_number");
    assert_eq!(lights[3]["number"], 4);
    let mut setup = serde_json::to_value(&s.doc.render.setups["Studio"]).unwrap();
    setup["job"]["options"]["lights"][0]["intensity"] = json!(6);
    let document = s.doc.clone();
    let edited = s.execute("render.lights.list", &json!({"settings":setup})).unwrap();
    assert_eq!(edited["lights"][0]["id"], lights[0]["id"]);
    assert_eq!(edited["lights"][0]["intensity"], 6.0);
    assert!(Arc::ptr_eq(&document, &s.doc));
}

#[test]
fn render_lights_list_factors_gpu_radiance_and_converts_half_edges() {
    let mut s = Session::default();
    let result = s
        .execute(
            "render.lights.list",
            &json!({"settings":{"job":{"method":"gpu_path","options":{"lighting":{
                "sun":{"direction":[0,0,1],"angular_radius_rad":0.02,"radiance":[1000,500,250]},
                "area_lights":[{"center":[2,3,4],"u":[5,0,0],"v":[0,-6,0],"radiance":[8,4,2]},
                               {"center":[0,0,10],"u":[1,0,0],"v":[0,1,0],"radiance":[0,0,0]}]
            }}}}}),
        )
        .unwrap();
    let lights = result["lights"].as_array().unwrap();
    assert_eq!(lights.len(), 3);
    assert_eq!(lights[0]["id"], "directional:0");
    assert_eq!(lights[0]["angular_radius_rad"], 0.02);
    assert_eq!(lights[0]["intensity"], 1000.0);
    assert_eq!(lights[0]["colour"], json!([1.0, 0.5, 0.25]));
    assert_eq!(lights[1]["id"], "area:0");
    assert_eq!(lights[1]["position_mm"], json!([2.0, 3.0, 4.0]));
    assert_eq!(lights[1]["edge_u_mm"], json!([10.0, 0.0, 0.0]));
    assert_eq!(lights[1]["edge_v_mm"], json!([0.0, -12.0, 0.0]));
    for (light, expected) in lights.iter().zip([[1000.0, 500.0, 250.0], [8.0, 4.0, 2.0], [0.0; 3]]) {
        let intensity = light["intensity"].as_f64().unwrap();
        for (colour, radiance) in light["colour"].as_array().unwrap().iter().zip(expected) {
            assert_eq!(colour.as_f64().unwrap() * intensity, radiance);
        }
    }
}

#[test]
fn render_lights_list_distinguishes_implicit_presets_empty_rigs_and_environments() {
    let mut s = Session::default();
    for (settings, count, implicit) in [
        (json!({}), 3, true),
        (json!({"job":{"method":"raster"}}), 3, true),
        (json!({"job":{"method":"cpu_raytrace"}}), 3, true),
        (json!({"job":{"method":"cpu_raytrace","options":{"preset":"warm_cool"}}}), 3, true),
        (json!({"job":{"method":"cpu_raytrace","options":{"preset":"key_rim"}}}), 2, true),
        (json!({"job":{"method":"cpu_raytrace","options":{"lights":[]}}}), 0, false),
        (json!({"job":{"method":"gpu_path"}}), 3, true),
        (json!({"job":{"method":"gpu_path","options":{"lighting":{}}}}), 0, false),
        (json!({"job":{"method":"gpu_path","options":{"environment":{"kind":"sky"}}}}), 0, false),
    ] {
        let reply = s.execute("render.lights.list", &json!({"settings":settings})).unwrap();
        let lights = reply["lights"].as_array().unwrap();
        assert_eq!(lights.len(), count, "{settings}");
        assert!(lights.iter().all(|light| light["implicit"] == implicit));
    }
    let warm = s.execute("render.lights.list", &json!({"settings":{"job":{"method":"cpu_raytrace","options":{"preset":"warm_cool"}}}})).unwrap();
    assert_eq!(warm["lights"][0]["colour"], json!([1.0, 0.72, 0.48]));
}

#[test]
fn render_lights_list_accepts_all_twenty_cpu_slots_and_refuses_over_caps() {
    let mut s = Session::default();
    let directional = json!({"direction":[0,0,1],"color":[1,1,1],"intensity":1});
    let point = json!({"position_mm":[0,0,10],"color":[1,1,1],"intensity":1,"reference_distance_mm":10,"minimum_distance_mm":0.01});
    let area = json!({"center_mm":[0,0,10],"edge_u_mm":[4,0,0],"edge_v_mm":[0,6,0],"color":[1,1,1],"intensity":1});
    let mut settings = json!({"job":{"method":"cpu_raytrace","options":{
        "lights":vec![directional.clone();8],"punctual_lights":vec![point.clone();8],"area_lights":vec![area.clone();4]}}});
    let reply = s.execute("render.lights.list", &json!({"settings":settings})).unwrap();
    let lights = reply["lights"].as_array().unwrap();
    assert_eq!(lights.len(), 20);
    assert_eq!(lights.last().unwrap()["id"], "area:3");
    let ids: std::collections::BTreeSet<_> = lights.iter().map(|l| l["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), 20);
    for (field, value) in [("lights", directional), ("punctual_lights", point), ("area_lights", area)] {
        settings["job"]["options"][field].as_array_mut().unwrap().push(value);
        assert!(s.execute("render.lights.list", &json!({"settings":settings})).is_err());
        settings["job"]["options"][field].as_array_mut().unwrap().pop();
    }
    let area = json!({"center":[0,0,10],"u":[1,0,0],"v":[0,1,0],"radiance":[1,1,1]});
    for count in [4, 5] {
        let result = s.execute(
            "render.lights.list",
            &json!({"settings":{"job":{"method":"gpu_path","options":{
            "lighting":{"area_lights":vec![area.clone();count]}}}}}),
        );
        if count == 4 {
            assert_eq!(result.unwrap()["lights"].as_array().unwrap().len(), 4);
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn render_lights_list_hostile_calls_and_reads_preserve_document_history_and_dirty_state() {
    let mut s = Session::default();
    save(&mut s, json!({"width":800}));
    save(&mut s, json!({"width":900}));
    s.execute("edit.undo", &json!({})).unwrap();
    s.mark_saved();
    let document = s.doc.clone();
    let before = (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty());
    for params in [
        json!([]),
        json!([null, null]),
        json!(3),
        json!({"unknown":true}),
        json!({"setup":null}),
        json!({"settings":null}),
        json!({"setup":[]}),
        json!({"setup":"missing"}),
        json!({"setup":"Studio","settings":{}}),
        json!({"settings":[]}),
        json!({"settings":{"job":{"method":"cpu_raytrace","options":{"lights":[{
            "direction":[0,0,0],"color":[1,1,1],"intensity":1}]}}}}),
        json!({"settings":{"job":{"method":"gpu_path","options":{"lighting":{"sun":{
            "direction":[0,0,1],"angular_radius_rad":0.02,"radiance":[1e300,0,0]}}}}}}),
    ] {
        assert!(s.execute("render.lights.list", &params).is_err(), "{params}");
        assert!(Arc::ptr_eq(&document, &s.doc));
        assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty()));
    }
    // Session::execute normalizes a top-level null to the empty parameter object.
    for params in [Value::Null, json!({}), json!({"setup":"Studio"}), json!({"settings":{"job":{"method":"cpu_raytrace"}}})] {
        s.execute("render.lights.list", &params).unwrap();
        assert!(Arc::ptr_eq(&document, &s.doc));
        assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty()));
    }
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.render.setups["Studio"].width, 900);
}

#[test]
fn render_lights_list_publishes_and_checks_both_schemas() {
    let mut s = Session::default();
    let reply = s.execute("engine.describe", &json!({"command":"render.lights.list"})).unwrap();
    assert_eq!(reply["input"]["properties"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["settings", "setup"]);
    assert!(reply["input"]["properties"].get("setup").is_some());
    assert!(reply["input"]["properties"].get("settings").is_some());
    assert!(reply["output"]["properties"].get("lights").is_some());
    for mode in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Warn, crate::schema::ParamCheck::Strict] {
        s.param_check = mode;
        assert!(s.execute("render.lights.list", &json!({"typo":true})).is_err());
        let reply = s.execute("render.lights.list", &json!({})).unwrap();
        assert_eq!(reply["lights"].as_array().unwrap().len(), 3);
    }
}

#[test]
fn render_lights_list_does_not_settle_a_stale_model() {
    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[25,20]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance":5})),
        ("sketch.edit", json!({"sketch":"Sketch1"})),
        ("sketch.drag", json!({"entity":"l1.start","from":[5,5],"to":[4,5],"live":true})),
    ] {
        s.execute(command, &params).unwrap();
    }
    assert!(s.model.is_stale());
    let document = s.doc.clone();
    let model = s.model.state();
    let before = (s.undo.len(), s.redo.len(), s.revision, s.evaluations);
    s.execute("render.lights.list", &json!({"settings":{"job":{"method":"cpu_raytrace"}}})).unwrap();
    assert!(s.model.is_stale());
    assert!(Arc::ptr_eq(&document, &s.doc));
    assert!(Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn embedded_hdr_capture_is_offline_atomic_deduplicated_and_undoable_after_source_removal() {
    use solidcraft_doc::render_resources::HdrId;
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("solidcraft-saved-hdr-{}-{nonce}.hdr", std::process::id()));
    let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y 2 +X 4\n".to_vec();
    for _ in 0..8 {
        bytes.extend_from_slice(&[128, 64, 32, 129]);
    }
    std::fs::write(&path, &bytes).unwrap();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    s.mark_saved();
    s.evaluations = 0;
    let original = s.doc.clone();
    let model = s.model.state();
    let before = (s.revision, s.undo.len(), s.redo.len());
    let info = s.execute("render.hdr.inspect", &json!({"path":path})).unwrap();
    assert_eq!(info["sha256"], json!(HdrId::of(&bytes)));
    assert!(info.get("data").is_none());
    assert!(Arc::ptr_eq(&original, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len()));
    let params = json!({"name":"HDR","path":path,"expected_sha256":info["sha256"],"rotation_rad":0.75,"intensity":2.0,
        "set":{"width":16,"height":12,"exposure_ev":1.5,"job":{"method":"gpu_path","options":{
            "samples":37,"max_depth":9,"seed":u32::MAX,"denoise":true,"tone_map":"aces_fitted",
            "lighting":{"environment":[0.2,0.4,0.7],"area_lights":[]}}}}});
    let saved = s.execute("render.settings.capture_hdr", &params).unwrap();
    let id: HdrId = serde_json::from_value(saved["resource"]["sha256"].clone()).unwrap();
    assert!(s.render_job_host().is_none());
    assert_eq!(s.undo.len(), before.1 + 1);
    assert_eq!(s.doc.render.resources.len(), 1);
    assert_eq!(saved["setup"]["job"]["options"]["hdr"]["resource"], info["sha256"]);
    assert_eq!(saved["setup"]["job"]["options"]["lighting"]["environment"], json!([0.2, 0.4, 0.7]));
    let captured = s.doc.clone();
    let state = (s.revision, s.undo.len(), s.redo.len());
    assert_eq!(saved, s.execute("render.settings.capture_hdr", &params).unwrap());
    assert!(Arc::ptr_eq(&captured, &s.doc));
    assert_eq!(state, (s.revision, s.undo.len(), s.redo.len()));
    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() = 130;
    std::fs::write(&path, changed).unwrap();
    assert!(s.execute("render.settings.capture_hdr", &params).unwrap_err().to_string().contains("changed since selection"));
    assert!(Arc::ptr_eq(&captured, &s.doc));
    assert_eq!(state, (s.revision, s.undo.len(), s.redo.len()));
    std::fs::remove_file(&path).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, original);
    assert_eq!(s.redo.len(), 1);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc, captured);
    assert!(std::ptr::eq(
        captured.render.resources.required(&id).unwrap().bytes().as_ptr(),
        s.doc.render.resources.required(&id).unwrap().bytes().as_ptr()
    ));
    s.execute("render.settings.set", &json!({"name":"HDR","set":{"width":20}})).unwrap();
    assert_eq!(s.doc.render.setups["HDR"].job, captured.render.setups["HDR"].job);
    assert!(std::ptr::eq(
        captured.render.resources.required(&id).unwrap().bytes().as_ptr(),
        s.doc.render.resources.required(&id).unwrap().bytes().as_ptr()
    ));
    assert!(!s.doc.to_json().contains(path.to_str().unwrap()));
    let container = solidcraft_io::write_design_container(&s.doc).unwrap();
    assert_eq!(solidcraft_io::read_design(&container).unwrap(), *s.doc);
    assert!(Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!(s.evaluations, 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn embedded_hdr_capture_rejects_parameters_scope_and_cpu_primaries_without_mutation() {
    let mut s = Session::default();
    let before = s.doc.clone();
    let state = (s.revision, s.undo.len(), s.redo.len());
    for (patch, extra, expected) in [
        (json!({"job":{"method":"raster"}}), json!({}), "typed cpu_raytrace or gpu_path"),
        (json!({"job":{"method":"cpu_raytrace","options":{"primary_samples":3}}}), json!({}), "primary"),
        (json!({"job":{"method":"cpu_raytrace"}}), json!({"intensity":65}), "intensity"),
        (json!({"job":{"method":"cpu_raytrace"}}), json!({"samples":3}), "samples"),
        (json!({"job":{"method":"cpu_raytrace"}}), json!({"assume_linear_srgb":true}), "GPU-only"),
        (json!({"job":{"method":"cpu_raytrace"}}), json!({"assume_linear_srgb":false}), "GPU-only"),
        (json!({"job":{"method":"cpu_raytrace"}}), json!({"assume_linear_srgb":null}), "GPU-only"),
        (json!({"job":{"method":"gpu_path"}}), json!({"samples":16}), "CPU-only"),
        (json!({"job":{"method":"gpu_path"}}), json!({"samples":null}), "CPU-only"),
        (json!({"job":{"method":"gpu_path"}}), json!({"intensity":101}), "intensity"),
        (json!({"job":{"method":"gpu_path","options":{"environment":{"kind":"sky"}}}}), json!({}), "unset"),
    ] {
        let mut params = json!({"name":"HDR","path":"must-not-be-opened.hdr","set":patch});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let error = s.execute("render.settings.capture_hdr", &params).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!(state, (s.revision, s.undo.len(), s.redo.len()));
    }
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-hdr-scope-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let allowed = dir.join("allowed");
    std::fs::create_dir(&allowed).unwrap();
    let path = dir.join("source.hdr");
    let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 2 +X 4\n".to_vec();
    for _ in 0..8 {
        bytes.extend_from_slice(&[128, 64, 32, 129]);
    }
    std::fs::write(&path, &bytes).unwrap();
    let mut capture = json!({"name":"HDR","path":path,"set":{"job":{"method":"cpu_raytrace"}}});
    solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([allowed])), || {
        for (command, params) in [("render.hdr.inspect", json!({"path":path})), ("render.settings.capture_hdr", capture.clone())] {
            assert!(s.execute(command, &params).unwrap_err().to_string().contains("outside the folders this agent may use"));
        }
    });
    assert!(s.execute("render.settings.capture_hdr", &capture).unwrap_err().to_string().contains("primaries"));
    capture["set"]["job"]["method"] = json!("gpu_path");
    assert!(s.execute("render.settings.capture_hdr", &capture).unwrap_err().to_string().contains("primaries"));
    assert!(Arc::ptr_eq(&before, &s.doc));
    assert_eq!(state, (s.revision, s.undo.len(), s.redo.len()));
    let info = s.execute("render.hdr.inspect", &json!({"path":path})).unwrap();
    capture["expected_sha256"] = info["sha256"].clone();
    capture["assume_linear_srgb"] = json!(true);
    let reply = s.execute("render.settings.capture_hdr", &capture).unwrap();
    assert_eq!(reply["setup"]["job"]["options"]["hdr"]["assume_linear_srgb"], true);
    let saved = s.doc.clone();
    std::fs::write(&path, b"not an HDR source").unwrap();
    assert!(s.execute("render.hdr.inspect", &json!({"path":path})).is_err());
    assert!(Arc::ptr_eq(&saved, &s.doc));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn portable_job_save_is_host_independent_atomic_and_undoable_without_geometry_changes() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    s.mark_saved();
    assert!(s.render_job_host().is_none());
    let original = s.doc.clone();
    let model = s.model.state();
    let world = s.world_state().unwrap();
    let undo = s.undo.len();
    s.evaluations = 0;
    let setup: RenderSetup = serde_json::from_value(json!({
        "width":640,"height":480,"exposure_ev":2.5,"backend":"future-backend",
        "job":{"method":"gpu_path","options":{"samples":256,"max_depth":12,"seed":73,"tone_map":"aces_fitted","denoise":true,
            "lighting":{"environment":[0.2,0.4,0.8],"area_lights":[]},
            "environment":{"kind":"sky","rotation_rad":0.5,"intensity":2}}}
    }))
    .unwrap();
    // A complete setup has eleven fields, including the optional job.
    let full = serde_json::to_value(&setup).unwrap();
    assert_eq!(full.as_object().unwrap().len(), 11);
    save(&mut s, full.clone());
    assert!(s.is_dirty());
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.doc.render.setups["Studio"], setup);
    assert!(s.doc.differs_only_in_render(&original));
    let saved = s.doc.clone();
    let revision = s.revision;
    save(&mut s, full);
    assert!(Arc::ptr_eq(&saved, &s.doc));
    assert_eq!(s.revision, revision);
    assert_eq!(s.execute("render.settings.get", &json!({"name":"Studio"})).unwrap()["setup"], json!(setup));
    let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(*s.doc, reopened);
    save(&mut s, json!({"width":800}));
    assert_eq!(s.doc.render.setups["Studio"].job, setup.job);
    s.execute("edit.undo", &json!({})).unwrap();
    let revision = s.revision;
    save(&mut s, json!({"job":setup.job}));
    assert_eq!(s.revision, revision);
    assert_eq!(s.redo.len(), 1, "an identical job preserves redo");
    s.execute("edit.redo", &json!({})).unwrap();
    save(&mut s, json!({"job":null}));
    assert!(s.doc.render.setups["Studio"].job.is_none());
    assert_eq!(s.doc.render.setups["Studio"].exposure_ev, 2.5);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.render.setups["Studio"].job, setup.job);
    save(&mut s, json!({"job":{"method":"cpu_raytrace"}}));
    assert_eq!(
        s.doc.render.setups["Studio"].job,
        Some(solidcraft_doc::render_settings::RenderJob::CpuRaytrace { transparent_background: false, options: Box::default() })
    );
    assert_eq!(s.doc.render.setups["Studio"].exposure_ev, 2.5);
    assert!(Arc::ptr_eq(&model, &s.model.state()));
    assert!(Arc::ptr_eq(&world, &s.world_state().unwrap()));
    assert_eq!(s.evaluations, 0);
}

#[test]
fn invalid_saved_jobs_never_partially_replace_a_setup() {
    let mut s = Session::default();
    save(&mut s, json!({"job":{"method":"cpu_raytrace","options":{"primary_samples":4}},"exposure_ev":2}));
    for patch in [
        json!({"width":800,"job":{"method":"cpu_raytrace","options":{"primary_samples":3}}}),
        json!({"job":{"method":"gpu_path","options":{"samples":65537}}}),
        json!({"job":{"method":"cpu_raytrace","options":{"emissions":[]}}}),
        json!({"job":{"method":"gpu_path","options":{"environment":{"kind":"hdr","path":"not-opened.hdr"}}}}),
        json!({"job":{"method":"raster"}}),
        json!({"job":{"method":"gpu_path"},"environment_intensity":2}),
        json!({"job":{"options":{"samples":4}}}),
    ] {
        let doc = s.doc.clone();
        let state = (s.revision, s.undo.len(), s.redo.len(), s.evaluations);
        assert!(s.execute("render.settings.set", &json!({"name":"Studio","set":patch})).is_err());
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(state, (s.revision, s.undo.len(), s.redo.len(), s.evaluations));
    }
}

#[test]
fn settings_history_preserves_geometry_cache_and_dirty_state() {
    let mut s = Session::default();
    let component = s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence":component["occurrence"],"translate":[30,0,0]})).unwrap();
    s.mark_saved();
    let model = s.model.state();
    let world = s.world_state().unwrap();
    assert!(!Arc::ptr_eq(&model, &world), "exercise the prepared occurrence cache");
    let mesh = model.bodies[0].mesh();
    let undo = s.undo.len();
    s.evaluations = 0;
    save(&mut s, json!({"exposure_ev":2,"backend":"future-backend"}));
    assert!(s.is_dirty());
    assert_eq!(s.undo.len(), undo + 1);
    let doc = s.doc.clone();
    let revision = s.revision;
    save(&mut s, json!({"exposure_ev":2}));
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!(s.revision, revision);
    assert_eq!(s.undo.len(), undo + 1);
    let restored = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(restored.render, s.doc.render);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!s.is_dirty());
    s.execute("render.settings.get", &json!({})).unwrap();
    assert_eq!(s.redo.len(), 1);
    s.execute("edit.redo", &json!({})).unwrap();
    let checkpoint = s.checkpoint();
    save(&mut s, json!({"width":800}));
    s.execute("edit.undo", &json!({})).unwrap();
    let revision = s.revision;
    save(&mut s, json!({"exposure_ev":2}));
    assert_eq!(s.redo.len(), 1, "a no-op edit preserves redo");
    assert_eq!(s.revision, revision);
    s.execute("edit.redo", &json!({})).unwrap();
    s.restore_checkpoint(checkpoint).unwrap();
    assert_eq!(s.doc.render.setups["Studio"].width, 1024);
    assert!(Arc::ptr_eq(&model, &s.model.state()));
    assert!(Arc::ptr_eq(&mesh, &s.model.state().bodies[0].mesh()));
    assert!(Arc::ptr_eq(&world, &s.world_state().unwrap()));
    assert_eq!(s.evaluations, 0);
    // A geometry change and its history still require normal evaluation.
    s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    assert!(s.evaluations > 0);
    s.evaluations = 0;
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.evaluations > 0);
    s.evaluations = 0;
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(s.evaluations > 0);
    let checkpoint = s.checkpoint();
    let expected = s.doc.clone();
    s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
    s.evaluations = 0;
    s.execute("edit.restore_checkpoint", &json!({"checkpoint":checkpoint})).unwrap();
    assert_eq!(*s.doc, *expected);
    assert!(s.evaluations > 0);
}

#[test]
fn invalid_settings_and_limit_are_atomic() {
    let mut s = Session::default();
    let mut camera_with_typo = serde_json::to_value(solidcraft_viewport::Camera::default()).unwrap();
    camera_with_typo["fov_degrees"] = json!(45);
    for patch in [
        json!({"width":0}),
        json!({"width":4097}),
        json!({"height":null}),
        json!({"unknown":true}),
        json!({"camera":{"distance":0}}),
        json!({"camera":camera_with_typo}),
        json!({"exposure_ev":33}),
        json!({"environment_intensity":101}),
    ] {
        let doc = s.doc.clone();
        let state = (s.revision, s.undo.len(), s.redo.len(), s.evaluations);
        assert!(s.execute("render.settings.set", &json!({"name":"Studio","set":patch})).is_err());
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(state, (s.revision, s.undo.len(), s.redo.len(), s.evaluations));
    }
    for i in 0..32 {
        s.execute("render.settings.set", &json!({"name":i.to_string(),"set":{}})).unwrap();
    }
    let doc = s.doc.clone();
    assert!(s.execute("render.settings.set", &json!({"name":"overflow","set":{}})).is_err());
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert!(s.execute("render.settings.get", &json!({"name":"missing"})).is_err());
    assert_eq!(s.evaluations, 0);
}

#[test]
fn settings_history_and_checkpoint_preserve_a_stale_live_drag() {
    let mut s = Session::default();
    for (id, p) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[25,20]})),
        ("sketch.dimension", json!({"entities":["l1"],"value":20})),
        ("sketch.dimension", json!({"entities":["l2"],"value":15})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance":5})),
        ("sketch.edit", json!({"sketch":"Sketch1"})),
        ("sketch.drag", json!({"entity":"l1.start","from":[5,5],"to":[4,5],"live":true})),
    ] {
        s.execute(id, &p).unwrap();
    }
    assert!(s.model.is_stale());
    let model = s.model.state();
    s.evaluations = 0;
    let checkpoint = s.execute("edit.checkpoint", &json!({})).unwrap()["checkpoint"].clone();
    save(&mut s, json!({"exposure_ev":1}));
    s.execute("render.settings.get", &json!({"name":"Studio"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.redo", &json!({})).unwrap();
    s.execute("edit.restore_checkpoint", &json!({"checkpoint":checkpoint})).unwrap();
    assert!(s.doc.render.is_empty());
    assert!(s.model.is_stale());
    assert!(Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!(s.evaluations, 0);
    s.execute("sketch.finish", &json!({})).unwrap();
    assert!(!s.model.is_stale());
    assert!(s.evaluations > 0);
}

/// An area light given a position and an aim point in one edit faces the aim point from that
/// position, whatever the setup's camera target, as a spot light does (#30318).
#[test]
fn render_lights_area_given_position_and_aim_in_one_edit_faces_the_aim() {
    use crate::schema::render_lights::Geometry;
    use solidcraft_kernel::api::record::Vec3;
    let facing = |s: &Session, i: usize| {
        let lights = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
        let Geometry::Area { position_mm: [px, py, pz], edge_u_mm: [ux, uy, uz], edge_v_mm: [vx, vy, vz] } = lights[i].geometry else {
            panic!("area")
        };
        let normal = solidcraft_viewport::surface::unit_direction(Vec3::new(ux, uy, uz).cross(Vec3::new(vx, vy, vz))).unwrap();
        let to_aim = solidcraft_viewport::surface::unit_direction(Vec3::new(-px, -py, -pz)).unwrap();
        (normal.dot(to_aim), [px, py, pz], (ux.det_hypot(uy).det_hypot(uz), vx.det_hypot(vy).det_hypot(vz)))
    };
    for method in ["cpu_raytrace", "gpu_path"] {
        for target in [[0.0, 0.0, 20.0], [300.0, 0.0, 20.0]] {
            let mut s = Session::default();
            light_fixture(&mut s, method);
            save(&mut s, json!({"camera":{"target":target,"yaw":0.5,"pitch":0.4,"distance":400,"fov":0.5}}));
            let light = json!({"kind":"area","position_mm":[-1000,-1000,1000],"aim_at":[0,0,0],"width_mm":600,"height_mm":400});
            s.execute("render.lights.add", &json!({"name":"Studio","set":light})).unwrap();
            let (dot, at, (w, h)) = facing(&s, 0);
            assert!(dot > 1.0 - 1e-9, "{method}, target {target:?}: added light faces {dot} of its aim");
            assert_eq!(at, [-1000.0, -1000.0, 1000.0], "{method}");
            assert!((w - 600.0).abs() < 1e-9 && (h - 400.0).abs() < 1e-9, "{method}: {w} x {h}");
            // Moved and aimed again in one `render.lights.set`, it faces the new aim from its new place.
            let set = json!({"position_mm":[500,-800,600],"aim_at":[0,0,0]});
            s.execute("render.lights.set", &json!({"name":"Studio","id":"area:0","set":set})).unwrap();
            let (dot, at, _) = facing(&s, 0);
            assert!(dot > 1.0 - 1e-9, "{method}, target {target:?}: moved light faces {dot} of its aim");
            assert_eq!(at, [500.0, -800.0, 600.0], "{method}");
        }
    }
}

#[test]
fn render_lights_shape_falloff_and_world_vectors_lower_to_existing_fields_with_undo() {
    use crate::schema::render_lights::Geometry;
    let mut s = Session::default();
    for method in ["cpu_raytrace", "gpu_path"] {
        light_fixture(&mut s, method);
        s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"area"}})).unwrap();
        let before = s.doc.clone();
        s.execute(
            "render.lights.set",
            &json!({"name":"Studio","id":"area:0","set":{
                "position_mm":[2,3,40],"width_mm":60,"height_mm":40,"radiance":[8,4,2]
            }}),
        )
        .unwrap();
        let lights = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
        assert_eq!(lights[0].colour.map(|c| c * lights[0].intensity), [8.0, 4.0, 2.0]);
        let Geometry::Area { position_mm, edge_u_mm: [ux, uy, uz], edge_v_mm: [vx, vy, vz] } = lights[0].geometry else { panic!("area") };
        assert_eq!(position_mm, [2.0, 3.0, 40.0]);
        assert!((ux.det_hypot(uy).det_hypot(uz) - 60.0).abs() < 1e-9);
        assert!((vx.det_hypot(vy).det_hypot(vz) - 40.0).abs() < 1e-9);
        let changed = s.doc.clone();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc, before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc, changed);
        // GPU stores half-edges, CPU full sides. Both inspect as the same full vectors.
        s.execute("render.lights.set", &json!({"name":"Studio","id":"area:0","set":{"edge_u_mm":[0,60,0],"edge_v_mm":[40,0,0]}})).unwrap();
        let roundtrip = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
        assert_eq!(roundtrip, *s.doc);
        s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"directional"}})).unwrap();
        s.execute("render.lights.set", &json!({"name":"Studio","id":"directional:0","set":{"direction":[-0.4,-0.6,0.7]}})).unwrap();
        let lights = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
        let Geometry::Directional { direction, .. } = lights[0].geometry else { panic!("directional") };
        assert_eq!(direction, [-0.4, -0.6, 0.7]);
    }
    light_fixture(&mut s, "cpu_raytrace");
    s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"point"}})).unwrap();
    s.execute(
        "render.lights.set",
        &json!({"name":"Studio","id":"point:0","set":{
            "position_mm":[5,10,20],"reference_distance_mm":1000,"minimum_distance_mm":10
        }}),
    )
    .unwrap();
    let lights = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    assert!(matches!(
        lights[0].geometry,
        Geometry::Point { position_mm: [5.0, 10.0, 20.0], reference_distance_mm: 1000.0, minimum_distance_mm: 10.0 }
    ));
}

#[test]
fn render_lights_new_numeric_fields_refuse_hostile_and_inapplicable_patches_atomically() {
    use crate::schema::render_lights::LightPatch;
    let mut s = Session::default();
    light_fixture(&mut s, "cpu_raytrace");
    for kind in ["area", "point", "directional"] {
        s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":kind}})).unwrap();
    }
    for (id, set) in [
        ("area:0", json!({"width_mm":1e300})),
        ("area:0", json!({"height_mm":-1})),
        ("area:0", json!({"radiance":[1e300,0,0]})),
        ("area:0", json!({"edge_u_mm":[0,0,0]})),
        ("area:0", json!({"edge_v_mm":[1,0,0],"edge_u_mm":[1,0,0]})),
        ("area:0", json!({"position_mm":[1e300,0,0]})),
        ("area:0", json!({"minimum_distance_mm":1})),
        ("point:0", json!({"width_mm":1})),
        ("point:0", json!({"reference_distance_mm":1e300})),
        ("point:0", json!({"reference_distance_mm":1,"minimum_distance_mm":2})),
        ("point:0", json!({"minimum_distance_mm":0})),
        ("directional:0", json!({"direction":[0,0,0]})),
        ("directional:0", json!({"direction":[1e300,0,0]})),
    ] {
        let before = s.doc.clone();
        let history = (s.undo.len(), s.revision);
        assert!(s.execute("render.lights.set", &json!({"name":"Studio","id":id,"set":set})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!((s.undo.len(), s.revision), history);
    }
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for edit in [
            LightPatch { width_mm: Some(invalid), ..Default::default() },
            LightPatch { height_mm: Some(invalid), ..Default::default() },
            LightPatch { radiance: Some([invalid, 1.0, 1.0]), ..Default::default() },
            LightPatch { direction: Some([invalid, 0.0, 1.0]), ..Default::default() },
            LightPatch { position_mm: Some([invalid, 0.0, 1.0]), ..Default::default() },
            LightPatch { reference_distance_mm: Some(invalid), ..Default::default() },
            LightPatch { minimum_distance_mm: Some(invalid), ..Default::default() },
        ] {
            let mut light = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap().remove(0);
            assert!(crate::render_lights::patch(&mut light, &edit, [0.0; 3], 100.0).is_err());
        }
    }
}

#[test]
fn render_lights_removing_last_area_clears_area_only_sampling_settings() {
    let mut s = Session::default();
    light_fixture(&mut s, "cpu_raytrace");
    s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"area"}})).unwrap();
    let mut setup = s.doc.render.setups["Studio"].clone();
    if let Some(RenderJob::CpuRaytrace { options, .. }) = &mut setup.job {
        options.area_samples = Some(64);
        options.seed = Some(123);
    }
    s.execute("render.lights.remove", &json!({"name":"Studio","id":"area:0","settings":setup})).unwrap();
    let Some(RenderJob::CpuRaytrace { options, .. }) = &s.doc.render.setups["Studio"].job else { panic!("CPU") };
    assert!(options.area_samples.is_none() && options.seed.is_none());
    assert!(options.area_lights.as_ref().unwrap().is_empty());
}

#[test]
fn gpu_hard_directional_commands_materialize_defaults_and_keep_sun_distinct() {
    use crate::schema::render_lights::{Geometry, Visibility};
    let mut s = Session::default();
    save(&mut s, json!({"job":{"method":"gpu_path","options":{}}}));
    let implicit = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    assert_eq!(implicit.len(), 3);
    let before = s.doc.clone();
    let duplicate = s.execute("render.lights.duplicate", &json!({"name":"Studio","id":"directional:1"})).unwrap();
    assert_eq!(duplicate["id"], "directional:3");
    let actual = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    assert_eq!(actual.len(), 4);
    for (a, b) in actual.iter().take(3).zip(&implicit) {
        assert_eq!((a.intensity, a.colour), (b.intensity, b.colour));
        let (Geometry::Directional { direction: a, angular_radius_rad: None }, Geometry::Directional { direction: b, angular_radius_rad: None }) =
            (a.geometry, b.geometry)
        else {
            panic!("hard directions")
        };
        assert_eq!(a, b);
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);
    s.execute("edit.redo", &json!({})).unwrap();
    let sun = s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"directional","softness":0.25}})).unwrap();
    assert_eq!(sun["id"], "directional:0", "finite Sun is canonical first source");
    let original = s.doc.render.setups["Studio"].clone();
    let mut render_copy = original.clone();
    let visibility = Visibility { solo: Some("directional:3".into()), ..Default::default() };
    assert_eq!(crate::render_lights::filter(&mut render_copy, &visibility).unwrap(), None);
    let filtered = crate::render_lights::inspect(&render_copy).unwrap();
    for (i, light) in filtered.iter().enumerate() {
        assert_eq!(light.intensity > 0.0, i == 3);
    }
    assert_eq!(s.doc.render.setups["Studio"], original);
    for _ in 5..8 {
        s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"directional"}})).unwrap();
    }
    let before = s.doc.clone();
    for (cmd, input) in [
        ("render.lights.add", json!({"name":"Studio","set":{"kind":"directional"}})),
        ("render.lights.duplicate", json!({"name":"Studio","id":"directional:1"})),
        ("render.lights.duplicate", json!({"name":"Studio","id":"directional:0"})),
    ] {
        assert!(s.execute(cmd, &input).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc));
    }
    // Punctual sources have their own unchanged8-slot envelope. Filling the
    // directional envelope does not make the new point-light family unavailable.
    let point = s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"point"}})).unwrap();
    assert_eq!(point["id"], "point:0");
    let with_point = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    let original_rows = crate::render_lights::inspect(&before.render.setups["Studio"]).unwrap();
    assert_eq!(with_point.len(), 9);
    assert_eq!(&with_point[..8], original_rows.as_slice());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before, "one Undo restores the complete original8-directional setup");
    s.execute("render.lights.remove", &json!({"name":"Studio","id":"directional:7"})).unwrap();
    assert_eq!(crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap().len(), 7);
    assert_eq!(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap(), *s.doc);
}

#[test]
fn gpu_light_id_remap_uses_original_identity_even_when_values_are_identical() {
    use crate::schema::render_lights::LightIdRemap;
    let mut s = Session::default();
    let hard = json!({"direction":[0,0,1],"color":[0.25,0.5,1],"intensity":2});
    save(&mut s, json!({"job":{"method":"gpu_path","options":{"lighting":{"directional_lights":[hard.clone(),hard]}}}}));
    let duplicated = s.execute("render.lights.duplicate", &json!({"name":"Studio","id":"directional:0"})).unwrap();
    let map: Vec<LightIdRemap> = serde_json::from_value(duplicated["id_remap"].clone()).unwrap();
    assert_eq!(map.len(), 2);
    assert_eq!(duplicated["id"], "directional:2");
    assert_eq!(
        map.iter().map(|m| (m.before.id.as_str(), m.after_id.as_str())).collect::<Vec<_>>(),
        [("directional:0", "directional:0"), ("directional:1", "directional:1")]
    );
    let added = s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"directional","softness":0.25}})).unwrap();
    let map: Vec<LightIdRemap> = serde_json::from_value(added["id_remap"].clone()).unwrap();
    assert_eq!(map.len(), 3);
    assert_eq!(added["id"], "directional:0");
    for (index, entry) in map.iter().enumerate() {
        assert_eq!(entry.before.id, format!("directional:{index}"));
        assert_eq!(entry.after_id, format!("directional:{}", index + 1));
    }
    let removed = s.execute("render.lights.remove", &json!({"name":"Studio","id":"directional:0"})).unwrap();
    let map: Vec<LightIdRemap> = serde_json::from_value(removed["id_remap"].clone()).unwrap();
    assert_eq!(map.len(), 3);
    for (index, entry) in map.iter().enumerate() {
        assert_eq!(entry.before.id, format!("directional:{}", index + 1));
        assert_eq!(entry.after_id, format!("directional:{index}"));
    }
    assert!(removed["id"].is_null());
}

#[test]
fn gpu_light_edits_preserve_untouched_original_sun_and_area_radiance_bits() {
    let mut s = Session::default();
    let rgb = [0.7_f64, 1.0, 9.1];
    save(
        &mut s,
        json!({"job":{"method":"gpu_path","options":{"lighting":{
            "sun":{"direction":[1,2,3],"angular_radius_rad":0.02,"radiance":rgb},
            "area_lights":[{"center":[0,0,10],"u":[1,0,0],"v":[0,-1,0],"radiance":rgb}],
            "directional_lights":[{"direction":[0,0,1],"color":[1,1,1],"intensity":1}]
        }}}}),
    );
    let lighting = |s: &Session| {
        let Some(RenderJob::GpuPath { options, .. }) = &s.doc.render.setups["Studio"].job else { panic!("gpu") };
        options.lighting.unwrap()
    };
    let original = lighting(&s);
    let bits = |a: [f64; 3]| a.map(f64::to_bits);
    for (command, params) in [
        ("render.lights.add", json!({"name":"Studio","set":{"kind":"directional"}})),
        ("render.lights.set", json!({"name":"Studio","id":"directional:1","set":{"direction":[2,3,4]}})),
        ("render.lights.remove", json!({"name":"Studio","id":"directional:2"})),
    ] {
        s.execute(command, &params).unwrap();
        let actual = lighting(&s);
        assert_eq!(bits(actual.sun.unwrap().radiance), bits(original.sun.unwrap().radiance));
        assert_eq!(bits(actual.area_lights.iter().next().unwrap().radiance), bits(rgb));
    }
    s.execute("render.lights.remove", &json!({"name":"Studio","id":"directional:0"})).unwrap();
    assert!(lighting(&s).sun.is_none());
    assert_eq!(bits(lighting(&s).area_lights.iter().next().unwrap().radiance), bits(rgb));
    s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"directional","softness":0.5}})).unwrap();
    assert_eq!(bits(lighting(&s).area_lights.iter().next().unwrap().radiance), bits(rgb));
}

#[test]
fn gpu_point_spot_commands_keep_cones_ranges_undo_visibility_identity_and_portable_reload() {
    use crate::schema::render_lights::{Geometry, Visibility};
    let mut s = Session::default();
    save(&mut s, json!({"job":{"method":"gpu_path","options":{}}}));
    let implicit = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    let add=s.execute("render.lights.add",&json!({"name":"Studio","set":{"kind":"spot","position_mm":[4,5,6],"emitted_axis":[-4,-5,-6],"inner_half_angle_radians":0.2,"outer_half_angle_radians":0.7,"reference_distance_mm":7.25,"minimum_distance_mm":0.002}})).unwrap();
    assert_eq!(add["id"], "spot:0");
    let authored = s.doc.clone();
    let all = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    for (a, b) in all.iter().take(3).zip(&implicit) {
        assert_eq!((a.geometry, a.intensity, a.colour), (b.geometry, b.intensity, b.colour));
        assert!(!a.implicit);
    }
    let Geometry::Spot { position_mm, emitted_axis, inner_half_angle_radians, outer_half_angle_radians, reference_distance_mm, minimum_distance_mm } =
        all[3].geometry
    else {
        panic!("spot")
    };
    assert_eq!((position_mm, emitted_axis), ([4.0, 5.0, 6.0], [-4.0, -5.0, -6.0]));
    assert_eq!((inner_half_angle_radians, outer_half_angle_radians, reference_distance_mm, minimum_distance_mm), (0.2, 0.7, 7.25, 0.002));
    let undo = s.undo.len();
    let point = s.execute("render.lights.set", &json!({"name":"Studio","id":"spot:0","set":{"kind":"point"}})).unwrap();
    assert_eq!(point["id"], "point:0");
    assert_eq!(s.undo.len(), undo + 1);
    let rows = crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap();
    assert_eq!(rows[3].geometry, Geometry::Point { position_mm, reference_distance_mm, minimum_distance_mm });
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, authored);
    let dup = s.execute("render.lights.duplicate", &json!({"name":"Studio","id":"spot:0"})).unwrap();
    assert_eq!(dup["id"], "spot:1");
    assert!(dup["id_remap"].as_array().unwrap().iter().any(|m| m["before"]["id"] == "spot:0" && m["after_id"] == "spot:0"));
    let before = s.doc.clone();
    let mut filtered = s.doc.render.setups["Studio"].clone();
    crate::render_lights::filter(&mut filtered, &Visibility { solo: Some("spot:1".into()), ..Default::default() }).unwrap();
    let rows = crate::render_lights::inspect(&filtered).unwrap();
    assert!(rows.iter().all(|l| (l.intensity > 0.0) == (l.id == "spot:1")));
    assert_eq!(s.doc, before);
    for _ in 2..8 {
        s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"point"}})).unwrap();
    }
    let before = s.doc.clone();
    let undo = s.undo.len();
    for command in ["render.lights.add", "render.lights.duplicate"] {
        let params = if command.ends_with("add") { json!({"name":"Studio","set":{"kind":"spot"}}) } else { json!({"name":"Studio","id":"spot:0"}) };
        assert!(s.execute(command, &params).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!(s.undo.len(), undo);
    }
    let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(reopened, *s.doc);
    assert_eq!(
        crate::render_lights::inspect(&reopened.render.setups["Studio"]).unwrap(),
        crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap()
    );
}
#[test]
fn gpu_spot_cone_hostile_edits_refuse_atomically_without_widening_or_ignoring_intent() {
    let mut s = Session::default();
    light_fixture(&mut s, "gpu_path");
    s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":"spot"}})).unwrap();
    for set in [
        json!({"inner_half_angle_radians":0.5,"outer_half_angle_radians":0.5}),
        json!({"inner_half_angle_radians":0.2,"outer_half_angle_radians":0.2000000001}),
        json!({"emitted_axis":[0,0,0]}),
        json!({"outer_half_angle_radians":2}),
        json!({"emitted_axis":[0,0,-1],"aim_at":[1,2,3]}),
    ] {
        let doc = s.doc.clone();
        let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations);
        assert!(s.execute("render.lights.set", &json!({"name":"Studio","id":"spot:0","set":set})).is_err());
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations));
    }
    s.execute("render.lights.set", &json!({"name":"Studio","id":"spot:0","set":{"kind":"point"}})).unwrap();
    assert!(s.execute("render.lights.set", &json!({"name":"Studio","id":"point:0","set":{"inner_half_angle_radians":0.1}})).is_err());
}

/// A polished block 200 x 200 x 20 with its corner at the origin and two area lights over it.
fn product_with_two_lights() -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":200,"width":200,"height":20,"body_name":"Block"})).unwrap();
    s.execute("appearance.assign", &json!({"bodies":["Block"],"color":"#404448","pbr":{"metallic":0.0,"roughness":0.05,"dielectric_ior":1.5}}))
        .unwrap();
    save(
        &mut s,
        json!({"job":{"method":"cpu_raytrace","options":{"lights":[],"area_lights":[
            {"center_mm":[100,100,400],"edge_u_mm":[80,0,0],"edge_v_mm":[0,-30,0],"color":[1,1,1],"intensity":3},
            {"center_mm":[-50,20,300],"edge_u_mm":[10,0,0],"edge_v_mm":[0,-10,0],"color":[1,0.5,0.25],"intensity":1}
        ]}}}),
    );
    s
}

fn studio_lights(s: &Session) -> Vec<Light> {
    crate::render_lights::inspect(&s.doc.render.setups["Studio"]).unwrap()
}

fn vec3(value: &Value) -> Vec3 {
    let [x, y, z]: [f64; 3] = serde_json::from_value(value.clone()).unwrap();
    Vec3::new(x, y, z)
}

fn near(a: Vec3, b: Vec3) {
    assert!(a.dist(b) < 1e-6, "{a:?} is not {b:?}");
}

fn side(light: &Light) -> cad_geom::mirrored_source::Panel {
    crate::render_lights::place::panel(light).unwrap()
}

#[test]
fn a_light_placed_by_reflection_stands_where_a_flat_face_mirrors_the_viewer() {
    let mut s = product_with_two_lights();
    let (before, lights, camera, undo) = (s.doc.clone(), studio_lights(&s), s.camera, s.undo.len());
    let model = s.model.state();
    let hit = Vec3::new(100.0, 100.0, 20.0);
    let eye = hit + Vec3::new(0.6, 0.0, 0.8) * 300.0;
    let ray = json!({"origin_mm":[eye.x,eye.y,eye.z],"direction":[-0.6,0,-0.8]});
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","ray":ray,"distance_mm":100})).unwrap();
    let placement = &reply["placement"];
    assert_eq!((&placement["body"], &placement["estimate"]), (&json!("Block"), &json!([])));
    assert!(placement.get("blocked_by").is_none());
    near(vec3(&placement["point_mm"]), hit);
    near(vec3(&placement["normal"]), Vec3::Z);
    near(vec3(&placement["source_direction"]), Vec3::new(-0.6, 0.0, 0.8));
    near(vec3(&placement["position_mm"]), hit + Vec3::new(-60.0, 0.0, 80.0));
    assert!((placement["elevation_deg"].as_f64().unwrap() - 0.8_f64.det_asin().to_degrees()).abs() < 1e-9);
    assert_eq!(placement["intensity"], 3.0);
    let after = studio_lights(&s);
    let placed = side(&after[0]);
    near(placed.centre, hit + Vec3::new(-60.0, 0.0, 80.0));
    near(placed.axis().unwrap(), Vec3::new(0.6, 0.0, -0.8));
    assert!((placed.sides[0].len() - 80.0).abs() < 1e-9 && (placed.sides[1].len() - 30.0).abs() < 1e-9);
    assert_eq!((after[0].intensity, after[0].colour), (lights[0].intensity, lights[0].colour));
    // The other light, the model and the cameras are as they were; it is one undo step.
    assert_eq!(after[1], lights[1]);
    assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!(s.camera, camera);
    assert_eq!(s.doc.render.setups["Studio"].camera, before.render.setups["Studio"].camera);
    assert_eq!(s.undo.len(), undo + 1);
    let saved = s.doc.clone();
    assert_eq!(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap(), *saved);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);

    // Without a distance it stays as far from the point as it was: 380 mm.
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","ray":ray})).unwrap();
    assert!((reply["placement"]["distance_mm"].as_f64().unwrap() - 380.0).abs() < 1e-6);
    // Size and roll are its own numbers.
    let reply = s
        .execute(
            "render.lights.place",
            &json!({"name":"Studio","id":"area:0","ray":ray,"distance_mm":100,"roll_deg":35,"width_mm":12,"height_mm":150}),
        )
        .unwrap();
    for (field, value) in [("roll_deg", 35.0), ("width_mm", 12.0), ("height_mm", 150.0), ("distance_mm", 100.0)] {
        assert!((reply["placement"][field].as_f64().unwrap() - value).abs() < 1e-9, "{field}");
    }
    // A plain distance edit moves the strip on the same line and keeps its roll and size.
    s.execute("render.lights.set", &json!({"name":"Studio","id":"area:0","set":{"aim_at":[100,100,20],"distance_mm":50}})).unwrap();
    let nearer = side(&studio_lights(&s)[0]);
    near(nearer.centre, hit + Vec3::new(-30.0, 0.0, 40.0));
    assert!((nearer.roll().unwrap().to_degrees() - 35.0).abs() < 1e-6);
    assert!((nearer.sides[0].len() - 12.0).abs() < 1e-9 && (nearer.sides[1].len() - 150.0).abs() < 1e-9);
}

#[test]
fn a_light_placed_by_reflection_follows_a_ball_and_a_rounded_edge() {
    let mut s = product_with_two_lights();
    s.execute("solid.sphere", &json!({"radius":25,"center":[500,0,0],"operation":"new","body_name":"Ball"})).unwrap();
    // Seen from +Z, a ball that leans by 30 degrees mirrors what stands 60 degrees over.
    let lean = 30.0_f64.to_radians();
    let out = Vec3::new(lean.det_sin(), 0.0, lean.det_cos());
    let ray = json!({"origin_mm":[500.0 + 25.0 * out.x, 0, 300],"direction":[0,0,-1]});
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","ray":ray,"distance_mm":80})).unwrap();
    near(vec3(&reply["placement"]["normal"]), out);
    let way = Vec3::new((2.0 * lean).det_sin(), 0.0, (2.0 * lean).det_cos());
    near(vec3(&reply["placement"]["position_mm"]), Vec3::new(500.0, 0.0, 0.0) + out * 25.0 + way * 80.0);
    assert_eq!(reply["placement"]["estimate"], json!(["curved", "rough"]), "the ball has no finish");

    // The edge along Y at x = 200, rounded by 10: its axis is at (190, 10), and halfway round the
    // normal leans by 45 degrees, so a view from above is mirrored along +X.
    s.execute("solid.fillet", &json!({"edges":[[200,100,20]],"radius":10})).unwrap();
    let x = 190.0 + 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let ray = json!({"origin_mm":[x,100,300],"direction":[0,0,-1]});
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","ray":ray,"distance_mm":100})).unwrap();
    near(vec3(&reply["placement"]["source_direction"]), Vec3::X);
    near(vec3(&reply["placement"]["position_mm"]), Vec3::new(x + 100.0, 100.0, 10.0 + 10.0 * std::f64::consts::FRAC_1_SQRT_2));
    assert_eq!(reply["placement"]["estimate"], json!(["curved"]));
}

#[test]
fn a_light_is_turned_down_the_normal_to_a_new_target_and_about_a_pinned_one() {
    let mut s = product_with_two_lights();
    let ray = json!({"origin_mm":[10,100,300],"direction":[0.3,0,-1]});
    let hit = Vec3::new(10.0 + 0.3 * 280.0, 100.0, 20.0);
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","operation":"normal","ray":ray,"distance_mm":60})).unwrap();
    near(vec3(&reply["placement"]["position_mm"]), hit + Vec3::Z * 60.0);
    near(side(&studio_lights(&s)[0]).axis().unwrap(), -Vec3::Z);

    // A new target: the light stays where it stands and turns.
    let from = side(&studio_lights(&s)[0]).centre;
    let ray = json!({"origin_mm":[150,30,300],"direction":[0,0,-1]});
    s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","operation":"aim","ray":ray})).unwrap();
    let aimed = side(&studio_lights(&s)[0]);
    assert_eq!(aimed.centre, from);
    near(aimed.axis().unwrap(), (Vec3::new(150.0, 30.0, 20.0) - from).normalized().unwrap());

    // About a target: as far from it as before, and facing it.
    let target = Vec3::new(100.0, 100.0, 20.0);
    let orbit = json!({"name":"Studio","id":"area:0","operation":"orbit","target_mm":[100,100,20],"axis":[0,1,0],"angle_deg":40});
    let reply = s.execute("render.lights.place", &orbit).unwrap();
    let turned = side(&studio_lights(&s)[0]);
    assert!((turned.centre.dist(target) - from.dist(target)).abs() < 1e-9);
    let (sin, cos) = 40.0_f64.to_radians().det_sin_cos();
    let d = from - target;
    near(turned.centre, target + Vec3::new(d.x * cos + d.z * sin, d.y, d.z * cos - d.x * sin));
    near(turned.axis().unwrap(), (target - turned.centre).normalized().unwrap());
    assert!(reply["placement"].get("body").is_none() && reply["placement"].get("normal").is_none());

    // The other kinds: a spot turns its cone, a point light only moves, the sun only turns.
    for kind in ["spot", "point", "directional"] {
        s.execute("render.lights.add", &json!({"name":"Studio","set":{"kind":kind,"aim_at":null}})).unwrap();
    }
    let id = |s: &Session, kind: &str| studio_lights(s).iter().find(|l| l.geometry.kind() == kind).unwrap().id.clone();
    let ray = json!({"origin_mm":[100,100,120],"direction":[-0.6,0,-0.8]});
    for kind in ["spot", "point", "directional"] {
        let mut request = json!({"name":"Studio","id":id(&s, kind),"ray":ray});
        if kind != "directional" {
            request["distance_mm"] = json!(50);
        }
        let reply = s.execute("render.lights.place", &request).unwrap();
        near(vec3(&reply["placement"]["source_direction"]), Vec3::new(-0.6, 0.0, 0.8));
        let light = studio_lights(&s).into_iter().find(|l| l.geometry.kind() == kind).unwrap();
        match light.geometry {
            Geometry::Spot { emitted_axis, .. } => near(emitted_axis.into(), Vec3::new(0.6, 0.0, -0.8)),
            Geometry::Point { position_mm, .. } => near(position_mm.into(), vec3(&reply["placement"]["position_mm"])),
            Geometry::Directional { direction, .. } => near(direction.into(), Vec3::new(-0.6, 0.0, 0.8)),
            Geometry::Area { .. } => panic!("area"),
        }
    }
}

#[test]
fn a_light_placement_tells_a_blocked_a_grazing_and_a_missed_place_apart() {
    let mut s = product_with_two_lights();
    s.execute("solid.box", &json!({"length":5,"width":200,"height":80,"operation":"new","body_name":"Wall"})).unwrap();
    // The view from +X is mirrored towards -X, where the wall on the block's edge stands.
    let over = |x: f64| json!({"origin_mm":[x + 300.0,100,320],"direction":[-1,0,-1]});
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","ray":over(40.0),"distance_mm":100})).unwrap();
    assert_eq!(reply["placement"]["blocked_by"], "Wall");
    near(vec3(&reply["placement"]["point_mm"]), Vec3::new(40.0, 100.0, 20.0));
    // In front of the wall, or with the wall hidden, nothing is in the way.
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","ray":over(40.0),"distance_mm":45})).unwrap();
    assert!(reply["placement"].get("blocked_by").is_none());
    s.visibility.hidden_bodies.push("Wall".into());
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","ray":over(40.0),"distance_mm":100})).unwrap();
    assert!(reply["placement"].get("blocked_by").is_none());

    let (doc, undo) = (s.doc.clone(), s.undo.len());
    for (request, says) in [
        (json!({"ray":{"origin_mm":[900,900,300],"direction":[0,0,-1]}}), "meets no shown body"),
        (json!({"ray":{"origin_mm":[-500,100,40],"direction":[1,0,-0.03]}}), "runs along the surface"),
        (json!({}), "picture or ray"),
        (json!({"picture":[0.5,0.5],"ray":over(40.0)}), "picture or ray"),
        (json!({"picture":[0.5,1.5]}), "from 0 to 1"),
        (json!({"ray":over(40.0),"distance_mm":0}), "bounds"),
        (json!({"ray":over(40.0),"distance_mm":1e300}), "bounds"),
        (json!({"ray":over(40.0),"roll_deg":1e9}), "bounds"),
        (json!({"ray":{"origin_mm":[1e300,0,0],"direction":[0,0,-1]}}), "bounds"),
        (json!({"ray":{"origin_mm":[40,100,300],"direction":[0,0,0]}}), "meets no shown body"),
        (json!({"ray":over(40.0),"operation":"aim","distance_mm":5}), "takes no distance_mm"),
        (json!({"ray":over(40.0),"angle_deg":5}), "are orbit's"),
        (json!({"operation":"orbit","angle_deg":5}), "orbit needs"),
        (json!({"operation":"orbit","target_mm":[0,0,0],"axis":[0,0,0],"angle_deg":5}), "turned about"),
        (json!({"operation":"orbit","target_mm":[0,0,0],"axis":[0,0,1],"angle_deg":5,"ray":over(40.0)}), "orbit takes"),
        (json!({"id":"area:3","ray":over(40.0)}), "no longer exists"),
        (json!({"expected_revision":0,"ray":over(40.0)}), "changed"),
    ] {
        let mut whole = json!({"name":"Studio","id":"area:0"});
        for (key, value) in request.as_object().unwrap() {
            whole[key] = value.clone();
        }
        let refused = s.execute("render.lights.place", &whole).unwrap_err().to_string();
        assert!(refused.contains(says), "{request}: {refused}");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "{request}");
        assert_eq!(s.undo.len(), undo, "{request}");
    }
}

#[test]
fn a_light_is_placed_through_the_setups_own_picture() {
    let mut s = product_with_two_lights();
    for fov in [0.0, 0.6] {
        let camera = solidcraft_viewport::Camera { target: Vec3::new(100.0, 100.0, 20.0), distance: 300.0, fov, ..Default::default() };
        save(&mut s, json!({"camera":camera,"width":320,"height":240}));
        let (_, _, back) = camera.basis();
        let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","picture":[0.5,0.5],"distance_mm":70})).unwrap();
        near(vec3(&reply["placement"]["point_mm"]), camera.target);
        near(vec3(&reply["placement"]["source_direction"]), Vec3::new(-back.x, -back.y, back.z));
        // Off the middle the picture's own sight line counts.
        let (origin, way) = camera.ray(0.6 * 320.0, 0.45 * 240.0, 320.0, 240.0);
        let hit = origin + way * ((20.0 - origin.z) / way.z);
        let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","picture":[0.6,0.45],"distance_mm":70})).unwrap();
        near(vec3(&reply["placement"]["point_mm"]), hit);
        near(vec3(&reply["placement"]["source_direction"]), Vec3::new(way.x, way.y, -way.z));
    }
    // A parallel view shows what is behind its eye too: this one's eye is inside the block.
    let camera = solidcraft_viewport::Camera { target: Vec3::new(100.0, 100.0, 10.0), distance: 1.0, fov: 0.0, ..Default::default() };
    save(&mut s, json!({"camera":camera}));
    let back = camera.basis().2;
    let reply = s.execute("render.lights.place", &json!({"name":"Studio","id":"area:0","picture":[0.5,0.5],"distance_mm":70})).unwrap();
    near(vec3(&reply["placement"]["point_mm"]), camera.target + back * (10.0 / back.z));
}
