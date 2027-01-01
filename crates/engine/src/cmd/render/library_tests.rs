use super::*;
use cad_geom::det::DetMath;
#[cfg(not(target_arch = "wasm32"))]
use image::ImageEncoder;
use solidcraft_derive::json;
#[cfg(feature = "bundled-render-library")]
use solidcraft_render::job::textures::{BaseColorMode, TextureMap};

#[test]
fn authored_library_search_is_bounded_and_concepts_are_not_runtime_presets() {
    let mut s = Session::default();
    for (kind, count) in [
        ("materials", 600),
        ("lighting", 280),
        ("environments", 280),
        ("surfaces", 48),
        ("selene_appearances", 48),
        ("hdr", 24),
        ("rigs", 24),
        ("scenes", 24),
        ("quality", 10),
    ] {
        let response = s.execute("render.library.list", &json!({"kind":kind,"limit":1})).unwrap();
        assert_eq!(response["total"], count);
        assert_eq!(response["items"].as_array().unwrap().len(), 1);
        assert_eq!(response["next_offset"], 1);
    }
    let response = s.execute("render.library.describe", &json!({"kind":"materials","id":"MAT-001"})).unwrap();
    assert_eq!(response["projection"]["status"], "specification_only");
    assert_eq!(response["resource"]["status"], "concept");
    for params in [
        json!({"limit":129}),
        json!({"limit":0}),
        json!({"offset":4097}),
        json!({"query":"x".repeat(257)}),
        json!({"kind":"not-a-kind"}),
        json!({"extra":true}),
    ] {
        assert!(s.execute("render.library.list", &params).is_err());
    }
    assert_eq!(s.execute("render.library.list", &json!({"kind":"surfaces","query":"SURF-001"})).unwrap()["total"], 1);
}

/// The catalogs are embedded compressed: each unpacks to its source file, byte for byte, and a cut
/// one is an error.
#[test]
fn the_packed_catalogs_unpack_to_their_source_files() {
    let sources = [
        ("materials", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/catalog/materials.json"))),
        ("lighting", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/catalog/lighting.json"))),
        ("environments", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/catalog/environments.json"))),
        ("surfaces", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/starter/materials/source/recipes.json"))),
        ("surface_manifest", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/starter/materials/manifest.json"))),
        ("selene_appearances", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/selene/materials/appearance-pack.json"))),
        ("selene_shots", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/selene/scenes/shots.json"))),
        ("hdr", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/starter/environments/manifest.json"))),
        ("rigs", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/starter/lighting/exports/rigs.json"))),
        ("scenes", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/catalog/scene-presets.json"))),
        ("quality", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/catalog/quality-presets.json"))),
        ("capabilities", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/render/catalog/capabilities.json"))),
    ];
    assert_eq!(sources.map(|(kind, _)| kind), KINDS);
    for (kind, source) in sources {
        let packed = super::super::library_data::catalog(kind).unwrap();
        assert!(crate::packed_text::unpack(packed).unwrap() == source, "{kind} differs from its source");
        assert!(crate::packed_text::unpack(&packed[..packed.len() / 2]).is_err(), "{kind} cut in half");
    }
}

/// A target search may be a whole body name a rename gives: a hundred CJK characters are 300
/// bytes, under `MAX_BODY_NAME_BYTES`; a longer query is refused.
#[test]
fn a_target_search_takes_a_whole_long_body_name() {
    let mut s = Session::default();
    let long = "中".repeat(100);
    s.execute("solid.box", &json!({"length":20,"width":15,"height":10,"body_name":long})).unwrap();
    let targets = s.execute("render.library.targets", &json!({"query":long})).unwrap();
    assert_eq!(targets["items"][0]["name"], json!(long));
    assert!(s.execute("render.library.targets", &json!({"query":"x".repeat(513)})).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
fn custom_surface_fixture() -> (Session, std::path::PathBuf, Vec<u8>, Value) {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":100,"width":40,"height":10,"body_name":"Board"})).unwrap();
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&[128, 64, 32, 255, 192, 96, 48, 255, 64, 32, 16, 255, 224, 160, 96, 255], 2, 2, image::ExtendedColorType::Rgba8)
        .unwrap();
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("solidcraft-wood-owned-{}-{nonce}.png", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let input = json!({"name":"Wood","set":{"width":64,"height":64,"job":{"method":"gpu_path","options":{}}},
        "body_index":0,"body_name":"Board","frame":{"origin":[0,0,0],"u":[20,0,0],"v":[0,40,0]},
        "maps":{"base_color_srgb":{"path":path,"expected_sha256":HdrId::of(&bytes)}},
        "provenance":{"author":"Original test","source":"synthetic diagnostic","license":"CC0-1.0"}});
    (s, path, bytes, input)
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn imported_wood_maps_reopen_without_source_and_keep_geometry_history_and_resource_users() {
    let (mut s, path, bytes, mut input) = custom_surface_fixture();
    // The exact same source in two explicitly different roles occupies one bank entry.
    input["maps"]["roughness_linear"] = input["maps"]["base_color_srgb"].clone();
    let before = s.doc.to_json();
    let physical = (s.doc.materials.clone(), s.doc.features.clone());
    let undo = s.undo.len();
    let result = s.execute("render.surface.import", &input).unwrap();
    assert_eq!(result["self_contained"], true);
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!((s.doc.materials.clone(), s.doc.features.clone()), physical);
    assert_eq!(s.doc.render.texture_resources.len(), 1);
    let digest = HdrId::of(&bytes);
    assert_eq!(s.doc.render.texture_resources.required(&digest).unwrap().bytes(), bytes);
    let temporary: super::super::textures::Override = serde_json::from_value(json!({
        "body_index":0,"body_name":"Board","frame":{"origin":[0,0,0],"u":[20,0,0],"v":[0,40,0]},"base_color_srgb":path
    }))
    .unwrap();
    let temporary = super::super::textures::capture(&crate::product_scene::extract(&s).unwrap(), &[temporary], "test").unwrap().unwrap();
    assert!(!temporary.bindings()[0].base_color.as_ref().unwrap().gpu_mip_filtering(), "temporary paths retain legacy GPU sampling");
    std::fs::remove_file(&path).unwrap();
    let saved = s.doc.to_json();
    assert!(!saved.contains(path.to_str().unwrap()));
    let mut reopened = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
    reopened.execute("render.scene", &json!({})).unwrap();
    let scene = crate::product_scene::extract(&reopened).unwrap();
    let bindings = &reopened.doc.render.setups["Wood"].surfaces;
    let lowered = super::super::surface_bindings::resolve(&reopened, &scene, bindings, "test").unwrap();
    let captured =
        super::super::textures::capture_with_resources(&scene, &lowered, Some(&reopened.doc.render.texture_resources), "test").unwrap().unwrap();
    let map = captured.bindings()[0].base_color.as_ref().unwrap();
    assert!(map.gpu_mip_filtering(), "reopened imported images retain their new filtering policy");
    assert!(captured.bindings()[0].roughness.as_ref().unwrap().gpu_mip_filtering());
    assert_eq!(map.dimensions(), [2, 2]);
    let pixels = map.decode(&solidcraft_render::job::CancelToken::default()).unwrap();
    let expected = ((128.0_f64 / 255.0 + 0.055) / 1.055).det_powf(2.4);
    assert!((f64::from(pixels[0]) - expected).abs() < 1e-7);
    assert_eq!(captured.bindings()[0].frame.u, [20.0, 0.0, 0.0]);
    assert_eq!(captured.bindings()[0].frame.v, [0.0, 40.0, 0.0]);
    let list = reopened.execute("render.texture.list", &json!({})).unwrap();
    assert_eq!(list["resources"][0]["sha256"], digest.to_string());
    assert_eq!(list["resources"][0]["users"], json!(["Wood"]));
    assert!(reopened.execute("render.texture.remove", &json!({"sha256":digest})).unwrap_err().to_string().contains("Wood"));
    let target = reopened.doc.render.setups["Wood"].surfaces.iter().next().unwrap().target.clone();
    reopened.execute("render.library.surface.unbind", &json!({"name":"Wood","target":target})).unwrap();
    reopened.execute("render.texture.remove", &json!({"sha256":digest})).unwrap();
    assert!(reopened.doc.render.texture_resources.is_empty());
    reopened.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(reopened.doc.render.texture_resources.required(&digest).unwrap().bytes(), bytes);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), saved);
    assert!(Session::default().doc.render.texture_resources.is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn imported_surface_refusals_are_atomic_and_validate_identity_before_source_access() {
    let (mut s, path, _, input) = custom_surface_fixture();
    let before = s.doc.to_json();
    let history = (s.revision, s.undo.len());
    for patch in [
        json!({"body_name":"Wrong", "maps":{"base_color_srgb":{"path":"missing-file.png"}}}),
        json!({"normal_strength":2.0}),
        json!({"frame":{"origin":[0,0,0],"u":[20,0,0],"v":[20,0,0]}}),
        json!({"maps":{}}),
        json!({"maps":{"base_color_srgb":{"path":path,"expected_sha256":"0".repeat(64)}}}),
        json!({"set":{"job":{"method":"raster"}}}),
        json!({"provenance":{"author":"bad\ntext","source":"synthetic","license":"CC0"}}),
    ] {
        let mut request = input.clone();
        for (field, value) in patch.as_object().unwrap() {
            request[field] = value.clone();
        }
        assert!(s.execute("render.surface.import", &request).is_err(), "{request}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!((s.revision, s.undo.len()), history);
    }
    let mut request = input.clone();
    request["maps"]["normal_opengl"] = json!({"path":"missing-later-map.png"});
    assert!(s.execute("render.surface.import", &request).is_err());
    assert_eq!(s.doc.to_json(), before, "a later failed map cannot leak an earlier imported resource");
    std::fs::remove_file(path).unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn cpu_surface_import_and_method_switch_reject_unsupported_encoding_without_losing_the_gpu_binding() {
    let (mut s, path, _, mut input) = custom_surface_fixture();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).write_image(&[128_u8; 12], 2, 2, image::ExtendedColorType::Rgb8).unwrap();
    std::fs::write(&path, &jpeg).unwrap();
    input["maps"]["base_color_srgb"]["expected_sha256"] = json!(HdrId::of(&jpeg));
    input["set"]["job"]["method"] = json!("cpu_raytrace");
    let before = s.doc.to_json();
    let history = (s.revision, s.undo.len());
    assert!(s.execute("render.surface.import", &input).unwrap_err().to_string().contains("noninterlaced 8-bit PNG"));
    assert_eq!(s.doc.to_json(), before);
    assert_eq!((s.revision, s.undo.len()), history);
    input["set"]["job"]["method"] = json!("gpu_path");
    s.execute("render.surface.import", &input).unwrap();
    let saved = s.doc.to_json();
    assert!(
        s.execute("render.settings.set", &json!({"name":"Wood","set":{"job":{"method":"cpu_raytrace","options":{}}}}))
            .unwrap_err()
            .to_string()
            .contains("noninterlaced 8-bit PNG")
    );
    assert_eq!(s.doc.to_json(), saved);
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn built_in_maps_keep_exact_published_bytes_and_explicit_channel_roles() {
    let mut count = 0;
    for surface in catalog("surface_manifest", "test").unwrap() {
        let id = surface["id"].as_str().unwrap();
        for (name, role) in [
            ("base_color", MapRole::BaseColor),
            ("normal_open_gl", MapRole::NormalOpenGl),
            ("roughness", MapRole::Roughness),
            ("metallic", MapRole::Metallic),
        ] {
            let key = format!("{id}/{name}");
            let bytes = texture_bytes(&key, role, 16 * 1024 * 1024, "test").unwrap();
            assert_eq!(HdrId::of(&bytes).to_string(), surface["maps"][name]["sha256"].as_str().unwrap());
            assert_eq!(TextureMap::new(bytes, role).unwrap().dimensions(), [512, 512]);
            count += 1;
        }
    }
    assert_eq!(count, 192);
    for key in ["../SURF-001/base_color", "SURF-001/../base_color", "SURF-001/height", "SURF-999/base_color"] {
        assert!(texture_bytes(key, MapRole::BaseColor, 16 * 1024 * 1024, "test").is_err());
    }
    assert!(texture_bytes("SURF-001/normal_open_gl", MapRole::BaseColor, 16 * 1024 * 1024, "test").is_err());
    assert!(texture_bytes("SURF-001/base_color", MapRole::BaseColor, 1, "test").is_err());
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn builtin_hdr_capture_is_atomic_undoable_deduplicated_and_path_independent() {
    let mut s = Session::default();
    let empty = s.doc.to_json();
    let request = json!({"id":"HDR-001","name":"Library CPU","set":{"width":64,"height":32,"job":{"method":"cpu_raytrace","options":{}}}});
    let reply = s.execute("render.library.environment.apply", &request).unwrap();
    assert_eq!(reply["source_sha256"], reply["resource"]);
    assert_eq!(reply["native_rotation_rad"], std::f64::consts::PI);
    assert_eq!(reply["self_contained"], true);
    let Some(RenderJob::CpuRaytrace { options, .. }) = &s.doc.render.setups["Library CPU"].job else {
        panic!("CPU intent");
    };
    let id = options.hdr.unwrap().resource;
    assert_eq!(s.doc.render.resources.required(&id).unwrap().bytes(), super::super::library_data::asset("HDR-001").unwrap().0);
    let saved = s.doc.to_json();
    let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(reopened.render.resources.required(&id).unwrap().id(), id);
    let before = s.undo.len();
    assert!(s.execute("render.library.environment.apply", &request).is_err(), "replacement must be explicit");
    assert_eq!(s.doc.to_json(), saved);
    assert_eq!(s.undo.len(), before);
    let mut identical = request;
    identical["replace_environment"] = json!(true);
    s.execute("render.library.environment.apply", &identical).unwrap();
    assert_eq!(s.undo.len(), before, "identical resource application is a no-op");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), empty);
}

#[test]
fn authored_hdr_orientation_matches_the_documented_longitude_origin() {
    use std::f64::consts::{PI, TAU};
    for u in [0.0, 0.125, 0.25, 0.5, 0.75, 0.999] {
        for rotation in [0.0, 0.3, -1.2] {
            let world_phi = TAU * (u - 0.5) + rotation;
            let native_u = ((world_phi - hdr_rotation(rotation, "test").unwrap()) / TAU).rem_euclid(1.0);
            let distance = (native_u - u).abs();
            assert!(distance.min(1.0 - distance) < 1e-12);
        }
    }
    assert_eq!(hdr_rotation(0.0, "test").unwrap(), PI);
    for v in [f64::NAN, f64::INFINITY, 1e7] {
        assert!(hdr_rotation(v, "test").is_err());
    }
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn explicit_surface_prepare_has_physical_scale_and_does_not_assign_materials() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Target"})).unwrap();
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let reply = s.execute("render.library.surface.prepare", &json!({"id":"SURF-001","body_index":0,"body_name":"Target","scale":2.0})).unwrap();
    assert_eq!(reply["texture"]["frame"]["u"], json!([200.0, 0.0, 0.0]));
    assert_eq!(reply["texture"]["flip_v"], true);
    assert_eq!(reply["texture"]["base_color_mode"], "replace");
    assert!(reply["texture"].get("height").is_none());
    let input: super::super::textures::Override = serde_json::from_value(reply["texture"].clone()).unwrap();
    let scene = crate::product_scene::extract(&s).unwrap();
    let textures = super::super::textures::capture(&scene, &[input], "test").unwrap().unwrap();
    let binding = &textures.bindings()[0];
    assert!(binding.flip_v && binding.roughness.is_some() && binding.metallic.is_some());
    for map in [&binding.base_color, &binding.normal, &binding.roughness, &binding.metallic].into_iter().flatten() {
        assert!(!map.gpu_mip_filtering(), "built-in preparation retains legacy GPU sampling");
    }
    assert_eq!(binding.base_color_mode, BaseColorMode::Replace);
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
    assert!(s.execute("render.library.surface.prepare", &json!({"id":"SURF-001","body_index":0,"body_name":"Old name"})).is_err());
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn wood_grain_rotation_preserves_non_square_repeats_in_each_plane() {
    use solidcraft_render::job::textures::PlanarFrame;
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":100,"width":100,"height":20,"body_name":"Board"})).unwrap();
    let before = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    for (plane, expected_u, expected_v) in
        [("xy", [0.0, 60.0, 0.0], [-120.0, 0.0, 0.0]), ("yz", [0.0, 0.0, 60.0], [0.0, -120.0, 0.0]), ("zx", [60.0, 0.0, 0.0], [0.0, 0.0, -120.0])]
    {
        let reply = s
            .execute(
                "render.library.surface.prepare",
                &json!({"id":"SURF-027","body_index":0,"body_name":"Board","plane":plane,"scale":0.25,
                    "rotation_rad":std::f64::consts::FRAC_PI_2}),
            )
            .unwrap();
        let frame: PlanarFrame = serde_json::from_value(reply["texture"]["frame"].clone()).unwrap();
        for ((u, expected_u), (v, expected_v)) in frame.u.into_iter().zip(expected_u).zip(frame.v.into_iter().zip(expected_v)) {
            assert!((u - expected_u).abs() < 1e-10);
            assert!((v - expected_v).abs() < 1e-10);
        }
        let reply = s
            .execute(
                "render.library.surface.prepare",
                &json!({"id":"SURF-027","body_index":0,"body_name":"Board","plane":plane,"scale":0.25,
                    "rotation_rad":std::f64::consts::FRAC_PI_4}),
            )
            .unwrap();
        let frame: PlanarFrame = serde_json::from_value(reply["texture"]["frame"].clone()).unwrap();
        let len2 = |v: [f64; 3]| v.into_iter().map(|x| x * x).sum::<f64>();
        assert!((len2(frame.u) - 60.0 * 60.0).abs() < 1e-9);
        assert!((len2(frame.v) - 120.0 * 120.0).abs() < 1e-9);
        assert!(frame.u.into_iter().zip(frame.v).map(|(u, v)| u * v).sum::<f64>().abs() < 1e-9);
    }
    for angle in [json!(1_000_001.0), json!(-1_000_001.0), Value::Null, json!("90 deg"), json!([])] {
        assert!(
            s.execute("render.library.surface.prepare", &json!({"id":"SURF-027","body_index":0,"body_name":"Board","rotation_rad":angle})).is_err()
        );
    }
    assert_eq!(s.doc.to_json(), before);
    assert_eq!((s.undo.len(), s.redo.len()), history);
}

/// A cover 120 x 90 x 4 with a 12 mm hole at (90, 50), placed twice, each copy with its own image in
/// the shot `Cover` and the first one also in the shot `Other`. Its first copy is turned a quarter turn
/// about Z, so a point (x, y, z) of the part is at (-y, x, z) in the design.
#[cfg(not(target_arch = "wasm32"))]
fn turned_cover() -> (Session, [solidcraft_doc::render_surface::RenderBodyTarget; 2], u64) {
    let (_, path, _, mut input) = custom_surface_fixture();
    let mut s = Session::default();
    let component = s.execute("component.create", &json!({"name":"Cover part","grounded":false})).unwrap();
    s.execute("solid.box", &json!({"length":120,"width":90,"height":4,"corner":[0,0,0],"body_name":"Cover"})).unwrap();
    s.execute("solid.cylinder", &json!({"base":[90,50,-1],"radius":6,"height":10,"operation":"cut"})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    s.execute("occurrence.copy", &json!({"component":component["component"],"translate":[300,0,0]})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence":component["occurrence"],"axis":[0,0,1],"angle":std::f64::consts::FRAC_PI_2})).unwrap();
    s.execute("render.scene", &json!({})).unwrap();
    let names: Vec<String> = crate::product_scene::extract(&s).unwrap().meshes.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2);
    for shot in ["Cover", "Other"] {
        for (index, name) in names.iter().enumerate() {
            input["name"] = json!(shot);
            input["body_index"] = json!(index);
            input["body_name"] = json!(name);
            s.execute("render.surface.import", &input).unwrap();
        }
    }
    std::fs::remove_file(path).unwrap();
    let first = names.iter().find(|name| s.world_state().unwrap().body(name).unwrap().source_transform[0][1].abs() > 0.5).unwrap();
    let target = crate::render_body_target(&s, first).unwrap();
    let second = crate::render_body_target(&s, names.iter().find(|name| *name != first).unwrap()).unwrap();
    assert_eq!(crate::render_target_body(&s, &target).as_ref(), Some(first));
    (s, [target, second], component["occurrence"].as_u64().unwrap())
}

/// The frames the shot `Cover` is drawn with, in the design.
#[cfg(not(target_arch = "wasm32"))]
fn drawn_frames(s: &Session) -> Vec<solidcraft_render::job::textures::PlanarFrame> {
    let scene = crate::product_scene::extract(s).unwrap();
    let lowered = super::super::surface_bindings::resolve(s, &scene, &s.doc.render.setups["Cover"].surfaces, "test").unwrap();
    let captured = super::super::textures::capture_with_resources(&scene, &lowered, Some(&s.doc.render.texture_resources), "test").unwrap();
    captured.unwrap().bindings().iter().map(|binding| binding.frame).collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn near(a: [f64; 3], b: [f64; 3]) {
    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9), "{a:?} is not {b:?}");
}

/// The check of #45633, by hand. In the part, the diagonal of 120 x 90 runs along (0.8, 0.6), so a
/// repeat of 10 x 20 has U = (8, 6) and V = (-12, 16), from the hole's centre (90, 50) on the top
/// face. The picks are made on the turned copy, in the design.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_pattern_is_placed_by_a_hole_and_a_diagonal_and_follows_its_part() {
    let (mut s, [target, second], occurrence) = turned_cover();
    let surface = |s: &Session, shot: &str, target: &solidcraft_doc::render_surface::RenderBodyTarget| {
        s.doc.render.setups[shot].surfaces.iter().find(|b| &b.target == target).unwrap().clone()
    };
    let untouched = [surface(&s, "Cover", &second), surface(&s, "Other", &target), surface(&s, "Other", &second)];
    let (model, physical) = (s.doc.features.clone(), s.doc.materials.clone());
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let mut ask = json!({"name":"Cover","target":target,"plane":{"face":[-30,20,4]},"origin":{"edge":[-50,96,4]},
        "direction":{"from":[0,0,4],"to":[-90,120,4]},"repeat_mm":[10,20],"preview":true});
    let preview = s.execute("render.surface.place", &ask).unwrap();
    assert!(preview["preview"] == true && preview.get("setup").is_none());
    assert_eq!((s.doc.to_json(), s.undo.len()), (before.clone(), undo), "a preview changes nothing");
    ask["preview"] = json!(false);
    let reply = s.execute("render.surface.place", &ask).unwrap();
    assert_eq!(reply["frame"], preview["frame"]);
    assert_eq!(s.undo.len(), undo + 1);

    let placed = surface(&s, "Cover", &target).local_frame;
    near(placed.origin, [90.0, 50.0, 4.0]);
    near(placed.u, [8.0, 6.0, 0.0]);
    near(placed.v, [-12.0, 16.0, 0.0]);
    assert!(!placed.mirrored);
    assert_eq!([surface(&s, "Cover", &second), surface(&s, "Other", &target), surface(&s, "Other", &second)], untouched);
    assert_eq!((s.doc.features.clone(), s.doc.materials.clone()), (model, physical));

    // Turned on by another quarter and reopened, (x, y) of the part is at (-x, -y).
    s.execute("occurrence.move", &json!({"occurrence":occurrence,"axis":[0,0,1],"angle":std::f64::consts::FRAC_PI_2})).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
    reopened.execute("render.scene", &json!({})).unwrap();
    assert_eq!(surface(&reopened, "Cover", &target).local_frame, placed);
    let frames = drawn_frames(&reopened);
    let seen = frames.iter().find(|f| f.origin[0] < 0.0).unwrap();
    near(seen.origin, [-90.0, -50.0, 4.0]);
    near(seen.u, [-8.0, -6.0, 0.0]);
    near(seen.v, [12.0, -16.0, 0.0]);

    // Back in one step to what was there.
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), before);
}

/// What is left out stays, a mirrored pattern runs the other way round its U, and one kept in the
/// design does not move with its part. The wall of the hole gives its axis, in the mapping plane.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_pattern_is_turned_mirrored_and_kept_in_the_design_without_touching_the_rest() {
    let (mut s, [target, _], occurrence) = turned_cover();
    let frame = |s: &Session| s.doc.render.setups["Cover"].surfaces.iter().find(|b| b.target == target).unwrap().local_frame;
    let ask = |extra: Value| {
        let mut p = json!({"name":"Cover","target":target});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let start = frame(&s);
    let undo = s.undo.len();
    s.execute("render.surface.place", &ask(json!({}))).unwrap();
    assert_eq!((frame(&s), s.undo.len()), (start, undo), "nothing asked for changes nothing");

    // The import laid it at the design's origin with U = (20, 0) and V = (0, 40).
    let wall = s.execute("render.surface.place", &ask(json!({"origin":{"face":[-50,96,2]}}))).unwrap();
    assert_eq!(wall["frame"]["repeat_mm"], json!([20.0, 40.0]));
    near(frame(&s).origin, [90.0, 50.0, 2.0]);
    near(frame(&s).u, start.u);
    let turned = s.execute("render.surface.place", &ask(json!({"turn_rad":std::f64::consts::FRAC_PI_2,"mirrored":true}))).unwrap();
    let side = |key: &str| serde_json::from_value::<[f64; 3]>(turned["frame"][key].clone()).unwrap();
    near(side("u"), [0.0, 20.0, 0.0]);
    near(side("v"), [40.0, 0.0, 0.0]);
    near(side("normal"), [0.0, 0.0, 1.0]);
    assert!(frame(&s).mirrored);

    s.execute("render.surface.place", &ask(json!({"space":"design"}))).unwrap();
    let kept = frame(&s);
    near(kept.u, [0.0, 20.0, 0.0]);
    let seen = |s: &Session| drawn_frames(s).contains(&kept.planar());
    assert!(seen(&s));
    s.execute("occurrence.move", &json!({"occurrence":occurrence,"axis":[0,0,1],"angle":0.5})).unwrap();
    assert!(seen(&s), "the part moves through a pattern kept in the design");
    // An export has images on the bodies themselves. The part stands 90 degrees and 0.5 rad from
    // where it was made, so U = (0, 20) runs along 20 (cos 0.5, -sin 0.5) in it: -0.5 rad from X.
    let mut warnings = Vec::new();
    let plans = super::super::surface_bindings::export_plans(&s, "Cover", "test", &mut warnings).unwrap();
    assert!(warnings.is_empty() && plans.len() == 2, "{warnings:?}");
    let turned = [20.0 * 0.5_f64.det_cos(), -20.0 * 0.5_f64.det_sin(), 0.0];
    assert!(plans.iter().any(|plan| plan.u.iter().zip(turned).all(|(a, b)| (a - b).abs() < 1e-9)), "{turned:?}");
    s.execute("render.surface.place", &ask(json!({"space":"part"}))).unwrap();
    let back = s.execute("render.surface.place", &ask(json!({"preview":true}))).unwrap();
    near(serde_json::from_value(back["frame"]["u"].clone()).unwrap(), [0.0, 20.0, 0.0]);
}

/// A pick that gives no place or no direction is refused by what is wrong with it, and nothing is saved.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_pick_that_cannot_place_a_pattern_is_refused_with_its_reason() {
    let (mut s, [target, _], _) = turned_cover();
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    for (extra, why) in [
        (json!({"direction":{"edge":[0,0,2]}}), "square to the mapping plane"),
        (json!({"direction":"Z"}), "square to the mapping plane"),
        (json!({"direction":{"edge":[-50,96,4]}}), "direction"),
        (json!({"direction":{"from":[1,2,3],"to":[1,2,3]}}), "the same"),
        (json!({"origin":{"edge":[0,60,4]}}), "straight"),
        (json!({"origin":{"vertex":[-30,20,4]}}), "no vertex"),
        (json!({"plane":{"face":[-50,96,2]}}), "flat face"),
        (json!({"origin":{"face":[-50,96,2]},"plane":"yz"}), "runs along the mapping plane"),
        (json!({"repeat_mm":[0,20]}), "0.001"),
        (json!({"repeat_mm":[0.5,20]}), "more than 128 times"),
    ] {
        let mut ask = json!({"name":"Cover","target":target});
        ask.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let error = s.execute("render.surface.place", &ask).unwrap_err().to_string();
        assert!(error.contains(why), "{extra}: {error}");
    }
    let mut stranger = target.clone();
    stranger.feature += 1000;
    for (name, target, why) in [("Cover", &stranger, "no surface maps"), ("Missing", &target, "no render setup")] {
        let error = s.execute("render.surface.place", &json!({"name":name,"target":target})).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, undo));
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn saved_wood_grain_angle_reopens_and_rotates_with_only_its_occurrence() {
    let mut s = Session::default();
    let component = s.execute("component.create", &json!({"name":"Board part","grounded":false})).unwrap();
    s.execute("solid.box", &json!({"length":100,"width":40,"height":10,"body_name":"Board"})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    s.execute("occurrence.copy", &json!({"component":component["component"],"translate":[150,0,0]})).unwrap();
    let physical = (s.doc.materials.clone(), s.doc.features.clone());
    s.execute(
        "render.library.surface.bind",
        &json!({"name":"Grain","set":{"job":{"method":"gpu_path","options":{}}},
            "surface":{"id":"SURF-027","body_index":0,"body_name":"Board","scale":0.25,
                "rotation_rad":std::f64::consts::FRAC_PI_4}}),
    )
    .unwrap();
    assert_eq!((s.doc.materials.clone(), s.doc.features.clone()), physical);
    let mut reopened = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
    reopened.execute("render.scene", &json!({})).unwrap();
    let bindings = reopened.doc.render.setups["Grain"].surfaces.clone();
    let lower = |session: &Session| {
        let scene = crate::product_scene::extract(session).unwrap();
        let lowered = super::super::surface_bindings::resolve(session, &scene, &bindings, "test").unwrap();
        super::super::textures::capture(&scene, &lowered, "test").unwrap().unwrap().bindings().iter().map(|binding| binding.frame).collect::<Vec<_>>()
    };
    let first = lower(&reopened);
    assert_eq!(first.len(), 1);
    let frame = first[0];
    reopened.execute("occurrence.move", &json!({"occurrence":component["occurrence"],"axis":[0,0,1],"angle":std::f64::consts::FRAC_PI_2})).unwrap();
    let rotated = lower(&reopened);
    assert_eq!(rotated.len(), 1);
    for (actual, old) in [(rotated[0].u, frame.u), (rotated[0].v, frame.v)] {
        assert!((actual[0] + old[1]).abs() < 1e-10);
        assert!((actual[1] - old[0]).abs() < 1e-10);
        assert!((actual[2] - old[2]).abs() < 1e-10);
    }
    assert_eq!(reopened.doc.render.setups["Grain"].surfaces, bindings);
    assert_eq!(reopened.doc.materials, physical.0);
    assert_eq!(reopened.doc.features, physical.1);
    reopened.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(lower(&reopened)[0], frame);
}

#[test]
fn uniform_appearance_requires_acknowledged_projection_and_preserves_physical_data() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Target"})).unwrap();
    let before = s.doc.to_json();
    let before_value: Value = serde_json::from_str(&before).unwrap();
    let undo = s.undo.len();
    assert!(s.execute("render.library.appearance.apply", &json!({"id":"MAT-001","variant":"uniform_opaque","bodies":["Target"]})).is_err());
    assert_eq!(s.doc.to_json(), before);
    let reply = s.execute("render.library.appearance.apply", &json!({"id":"SURF-001","variant":"uniform_opaque","bodies":["Target"]})).unwrap();
    assert_eq!(reply["engineering_properties_unchanged"], true);
    // The middle of SURF-001's linear range, as sRGB codes.
    assert_eq!(reply["appearance"]["color"], json!([196, 202, 207]));
    let after: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(after["user_materials"], before_value["user_materials"]);
    assert_eq!(s.undo.len(), undo + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn studio_adapter_does_not_invent_passive_cards_calibration_or_extra_suns() {
    let mut s = Session::default();
    let request = json!({"id":"RIG-002","variant":"complete","center_mm":[10,20,30],"subject_extent_mm":100.0});
    let reply = s.execute("render.library.studio.prepare", &request).unwrap();
    let lighting: StudioLighting = serde_json::from_value(reply["lighting"].clone()).unwrap();
    assert_eq!(lighting.area_lights.iter().count(), 3);
    assert!(lighting.sun.is_none());
    for id in ["RIG-018", "RIG-019", "RIG-021", "RIG-023", "RIG-024"] {
        let mut p = request.clone();
        p["id"] = json!(id);
        assert!(s.execute("render.library.studio.prepare", &p).is_err());
    }
    let mut with_cards = request.clone();
    with_cards["id"] = json!("RIG-001");
    let complete = s.execute("render.library.studio.prepare", &with_cards).unwrap();
    assert_eq!(complete["stage"].as_array().unwrap().len(), 1);
    assert_eq!(complete["projection"]["passive_cards_omitted"], 0);
    let mut unknown_variant = with_cards.clone();
    unknown_variant["variant"] = json!("silently_drop_cards");
    assert!(s.execute("render.library.studio.prepare", &unknown_variant).is_err());
    with_cards["variant"] = json!("emitters_only");
    assert_eq!(s.execute("render.library.studio.prepare", &with_cards).unwrap()["projection"]["passive_cards_omitted"], 1);
    let mut sun = request;
    sun["id"] = json!("RIG-020");
    let reply = s.execute("render.library.studio.prepare", &sun).unwrap();
    let lighting: StudioLighting = serde_json::from_value(reply["lighting"].clone()).unwrap();
    let actual = lighting.sun.unwrap();
    assert!((actual.angular_radius_rad - 0.00465).abs() < 1e-12);
    assert!(actual.direction[2] > 0.0, "runtime direction points toward the sun, not along incoming photons");
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn saved_authored_maps_roundtrip_and_resolve_without_paths_or_captured_ordinals() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Coupon"})).unwrap();
    let before = s.doc.clone();
    let undo = s.undo.len();
    let input = json!({"name":"Portable","set":{"job":{"method":"gpu_path","options":{}},"width":32,"height":32},
        "surface":{"id":"SURF-001","body_index":0,"body_name":"Coupon"}});
    s.execute("render.library.surface.bind", &input).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.doc.materials, before.materials);
    assert_eq!(s.doc.appearances, before.appearances);
    assert_eq!(s.doc.features, before.features);
    let mut reopened = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
    reopened.execute("render.scene", &json!({})).unwrap();
    let scene = crate::product_scene::extract(&reopened).unwrap();
    let bindings = &reopened.doc.render.setups["Portable"].surfaces;
    let lowered = super::super::surface_bindings::resolve(&reopened, &scene, bindings, "test").unwrap();
    let maps = super::super::textures::capture(&scene, &lowered, "test").unwrap().unwrap();
    assert_eq!(maps.bindings().len(), 1);
    assert_eq!(maps.bindings()[0].body_name, "Coupon");
    assert_eq!(maps.bindings()[0].base_color_mode, BaseColorMode::Replace);
    assert!(maps.bindings()[0].flip_v);
    for map in [&maps.bindings()[0].base_color, &maps.bindings()[0].normal, &maps.bindings()[0].roughness, &maps.bindings()[0].metallic]
        .into_iter()
        .flatten()
    {
        assert!(!map.gpu_mip_filtering(), "existing saved built-in surfaces retain legacy GPU sampling");
    }
    let mut changed = s.doc.render.setups["Portable"].clone();
    let mut binding = changed.surfaces.iter().next().unwrap().clone();
    let solidcraft_doc::render_surface::SurfaceSource::Builtin(source) = &mut binding.source else { panic!("built-in fixture") };
    source.base_color_sha256 = HdrId::of(b"changed");
    changed.surfaces.set(binding, true).unwrap();
    assert!(super::super::surface_bindings::resolve(&s, &crate::product_scene::extract(&s).unwrap(), &changed.surfaces, "test").is_err());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn saved_surface_follows_its_occurrence_without_rebinding_another_instance() {
    let mut s = Session::default();
    let component = s.execute("component.create", &json!({"name":"Mapped part"})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Panel"})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    s.execute("occurrence.copy", &json!({"component":component["component"],"translate":[30,0,0]})).unwrap();
    s.execute(
        "render.library.surface.bind",
        &json!({"name":"P","set":{"job":{"method":"gpu_path","options":{}}},
        "surface":{"id":"SURF-003","body_index":0,"body_name":"Panel"}}),
    )
    .unwrap();
    let bindings = s.doc.render.setups["P"].surfaces.clone();
    let capture = |session: &Session| {
        let scene = crate::product_scene::extract(session).unwrap();
        let lowered = super::super::surface_bindings::resolve(session, &scene, &bindings, "test").unwrap();
        super::super::textures::capture(&scene, &lowered, "test").unwrap().unwrap()
    };
    let original = capture(&s);
    let frame = original.bindings()[0].frame;
    // Upstream grounds the first occurrence. Keep that refusal explicit before
    // exercising a deliberately movable instance and its stable render binding.
    let grounded_document = s.doc.clone();
    let grounded_history = (s.revision, s.undo.len(), s.redo.len());
    let movement = json!({"occurrence":component["occurrence"],"translate":[12,0,0]});
    let error = s.execute("occurrence.move", &movement).unwrap_err().to_string();
    assert!(error.contains("is grounded"), "{error}");
    assert_eq!(s.doc, grounded_document);
    assert_eq!((s.revision, s.undo.len(), s.redo.len()), grounded_history);
    s.execute("occurrence.ground", &json!({"occurrence":component["occurrence"],"grounded":false})).unwrap();
    s.execute("occurrence.move", &movement).unwrap();
    let moved = capture(&s);
    assert_eq!(moved.bindings().len(), 1);
    assert!((moved.bindings()[0].frame.origin[0] - frame.origin[0] - 12.0).abs() < 1e-8);
    assert_eq!(moved.bindings()[0].frame.u, frame.u);
    assert_eq!(moved.bindings()[0].frame.v, frame.v);
    assert_eq!(s.doc.render.setups["P"].surfaces, bindings);
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn saved_surface_rejects_changed_feature_and_hidden_target_and_can_be_removed_offline() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":2,"width":2,"height":2,"body_name":"Panel"})).unwrap();
    s.execute(
        "render.library.surface.bind",
        &json!({"name":"P","set":{"job":{"method":"gpu_path","options":{}}},
        "surface":{"id":"SURF-002","body_index":0,"body_name":"Panel"}}),
    )
    .unwrap();
    let mut setup = s.doc.render.setups["P"].clone();
    let target = setup.surfaces.iter().next().unwrap().target.clone();
    let mut binding = setup.surfaces.iter().next().unwrap().clone();
    binding.target.feature += 100;
    setup.surfaces.remove(&target);
    setup.surfaces.set(binding, false).unwrap();
    let scene = crate::product_scene::extract(&s).unwrap();
    let error = super::super::surface_bindings::resolve(&s, &scene, &setup.surfaces, "test").err().expect("a stale binding is refused").to_string();
    assert!(error.contains("missing or changed") && error.contains("target `Panel`"), "the refusal names the body: {error}");
    s.visibility.hidden_bodies.push("Panel".into());
    let error = super::super::surface_bindings::resolve(&s, &crate::product_scene::extract(&s).unwrap(), &s.doc.render.setups["P"].surfaces, "test")
        .err()
        .expect("a hidden body is refused")
        .to_string();
    assert!(error.contains("hidden or absent") && error.contains("target `Panel`"), "{error}");
    let previous = s.doc.clone();
    let removed = s.execute("render.library.surface.unbind", &json!({"name":"P","target":target})).unwrap();
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(s.doc.render.setups["P"].surfaces.is_empty());
    let history = (s.revision, s.undo.len());
    let again = s.execute("render.library.surface.unbind", &json!({"name":"P","target":target})).unwrap();
    assert_eq!(again["removed"], false, "nothing left to remove: {again}");
    assert_eq!((s.revision, s.undo.len()), history, "removing nothing leaves no undo step");
    let patched = s.execute("render.library.surface.unbind", &json!({"name":"P","target":target,"set":{"width":16}})).unwrap();
    assert_eq!(patched["removed"], false, "nothing to remove, but the patch is still saved: {patched}");
    assert_eq!(s.doc.render.setups["P"].width, 16, "a patch given with an unbind that removes nothing is saved");
    assert_eq!(s.undo.len(), history.1 + 1, "and it is one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, previous);
    let before = s.doc.to_json();
    assert!(s.execute("render.settings.set", &json!({"name":"P","set":{"job":{"method":"raster"}}})).is_err());
    assert_eq!(s.doc.to_json(), before);
    let bindings = s.doc.render.setups["P"].surfaces.clone();
    s.execute("render.settings.set", &json!({"name":"P","set":{"job":{"method":"cpu_raytrace","options":{}}}})).unwrap();
    assert_eq!(s.doc.render.setups["P"].surfaces, bindings, "supported CPU method changes preserve saved bindings, even offline");
    assert!(s.render_job_host().is_none());
}

#[test]
fn saved_passive_ground_keeps_cad_unchanged_and_is_revalidated_after_product_motion() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Subject"})).unwrap();
    let before = s.doc.clone();
    let history = s.undo.len();
    let request = json!({"name":"Stage","set":{"job":{"method":"cpu_raytrace","options":{"budget":"studio"}}}});
    s.execute("render.stage.ground", &request).unwrap();
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(s.doc.features, before.features);
    assert_eq!(s.doc.materials, before.materials);
    let setup = s.doc.render.setups["Stage"].clone();
    assert_eq!(setup.stage.len(), 1);
    let original = crate::product_scene::extract(&s).unwrap();
    assert_eq!(original.meshes.len(), 1);
    let mut staged = original.clone();
    super::super::staging::apply(&mut staged, &setup, "test").unwrap();
    assert_eq!(staged.meshes.len(), 2);
    assert!(Arc::ptr_eq(&staged.meshes[0].mesh, &original.meshes[0].mesh));
    let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(reopened.render.setups["Stage"], setup);
    assert!(s.execute("render.stage.ground", &request).is_err(), "never replace a stage silently");
    s.execute("render.stage.clear", &json!({"name":"Stage"})).unwrap();
    assert!(s.doc.render.setups["Stage"].stage.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.render.setups["Stage"], setup);
    let mut intersects = setup;
    let mut panel = intersects.stage.iter().next().unwrap().clone();
    panel.center_mm[2] = 0.0;
    intersects.stage = solidcraft_render::stage::Stage::new(vec![panel]).unwrap();
    assert!(super::super::staging::apply(&mut original.clone(), &intersects, "test").is_err());
}

#[test]
fn complete_authored_rig_keeps_passive_cards_nonemissive_and_scales_exactly_once() {
    let mut s = Session::default();
    let rig = json!({"id":"RIG-001","variant":"complete","center_mm":[10,20,30],"subject_extent_mm":100});
    let prepared = s.execute("render.library.studio.prepare", &rig).unwrap();
    assert_eq!(prepared["projection"]["passive_cards_omitted"], 0);
    assert_eq!(prepared["projection"]["passive_cards_included"], 1);
    assert_eq!(prepared["stage"][0]["center_mm"], json!([90.0, 10.0, 30.0]));
    let stage: solidcraft_render::stage::Stage = serde_json::from_value(prepared["stage"].clone()).unwrap();
    assert_eq!(stage.iter().next().unwrap().reflectance_linear, [0.75; 3]);
    let input = json!({"name":"Rig","set":{"job":{"method":"gpu_path","options":{}}},"rig":rig,"replace_lighting_and_environment":true});
    s.execute("render.library.studio.apply", &input).unwrap();
    assert_eq!(s.doc.render.setups["Rig"].stage, stage);
    assert!(s.doc.features.is_empty());
    assert!(s.doc.materials.is_empty());
    let mut emitter_only = rig;
    emitter_only["variant"] = json!("emitters_only");
    let projected = s.execute("render.library.studio.prepare", &emitter_only).unwrap();
    assert_eq!(projected["projection"]["passive_cards_omitted"], 1);
    assert_eq!(projected["stage"], json!([]));
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn patch_cannot_hide_existing_resources_from_replacement_consent() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Panel"})).unwrap();
    let base = json!({"job":{"method":"gpu_path","options":{}}});
    s.execute("render.library.surface.bind", &json!({"name":"P","set":base,"surface":{"id":"SURF-001","body_index":0,"body_name":"Panel"}})).unwrap();
    let before = s.doc.to_json();
    assert!(
        s.execute(
            "render.library.surface.bind",
            &json!({"name":"P","set":{"surfaces":[]},"surface":{"id":"SURF-002","body_index":0,"body_name":"Panel"}})
        )
        .is_err()
    );
    assert_eq!(s.doc.to_json(), before);
    s.execute("render.stage.ground", &json!({"name":"P"})).unwrap();
    let before = s.doc.to_json();
    assert!(s.execute("render.stage.ground", &json!({"name":"P","set":{"stage":[]}})).is_err());
    assert!(
        s.execute(
            "render.library.studio.apply",
            &json!({"name":"P","set":{"stage":[]},"replace_lighting_and_environment":true,
        "rig":{"id":"RIG-002","variant":"complete","center_mm":[0,0,0],"subject_extent_mm":1000}})
        )
        .is_err()
    );
    assert_eq!(s.doc.to_json(), before);
}

#[cfg(not(feature = "bundled-render-library"))]
#[test]
fn omitted_optional_pack_keeps_discovery_but_refuses_resource_mutation() {
    let mut session = Session::default();
    let before = session.doc.clone();
    let history = (session.revision, session.undo.len());
    let hdr = session.execute("render.library.list", &json!({"kind":"hdr","availability":"usable"})).unwrap();
    assert_eq!(hdr["total"], 0);
    assert!(
        texture_bytes("SURF-001/base_color", MapRole::BaseColor, 16 * 1024 * 1024, "test")
            .unwrap_err()
            .to_string()
            .contains("bundled-render-library")
    );
    let request = json!({"id":"HDR-001","name":"No pack","set":{"job":{"method":"gpu_path","options":{}}}});
    assert!(session.execute("render.library.environment.apply", &request).unwrap_err().to_string().contains("bundled-render-library"));
    assert!(session.execute("render.library.surface.bind", &json!({})).unwrap_err().to_string().contains("bundled-render-library"));
    assert_eq!(session.doc, before);
    assert_eq!((session.revision, session.undo.len()), history);
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn cpu_saved_surface_binding_is_offline_undoable_portable_and_preserves_geometry_and_unsupported_intent() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Coupon"})).unwrap();
    let before = s.doc.clone();
    let undo = s.undo.len();
    let camera = solidcraft_viewport::Camera::default();
    let set = json!({"camera":camera,"width":8,"height":8,"job":{"method":"cpu_raytrace","options":{"progressive":{"samples_per_pixel":3,"seed":9},"output":{"linear_exr":true}}}});
    let input = json!({"name":"CPU maps","set":set,"surface":{"id":"SURF-001","body_index":0,"body_name":"Coupon"}});
    assert!(s.render_job_host().is_none());
    s.execute("render.library.surface.bind", &input).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.doc.features, before.features);
    assert_eq!(s.doc.materials, before.materials);
    assert_eq!(s.doc.appearances, before.appearances);
    let setup = s.doc.render.setups["CPU maps"].clone();
    assert_eq!(setup.surfaces.len(), 1);
    assert_eq!(setup.camera, camera);
    let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(reopened, *s.doc);
    let snapshot = s.doc.clone();
    let history = (s.revision, s.undo.len(), s.redo.len());
    for options in [
        json!({"reflections":{"bodies":[{"body":"Coupon","mode":"mirror"}],"samples":1,"max_bounces":2}}),
        json!({"budget":"studio","progressive":{"samples_per_pixel":3,"seed":9},"path":{"max_depth":2},"shadows":false}),
    ] {
        let mut hostile = input.clone();
        hostile["name"] = json!("Unsupported");
        hostile["set"]["job"]["options"] = options;
        assert!(s.execute("render.library.surface.bind", &hostile).is_err());
        assert!(Arc::ptr_eq(&s.doc, &snapshot));
        assert_eq!((s.revision, s.undo.len(), s.redo.len()), history);
    }
    let mut stale = setup.clone();
    let mut binding = stale.surfaces.iter().next().unwrap().clone();
    let solidcraft_doc::render_surface::SurfaceSource::Builtin(source) = &mut binding.source else { panic!("built-in fixture") };
    source.normal_sha256 = HdrId::of(b"changed");
    stale.surfaces.set(binding, true).unwrap();
    assert!(super::super::surface_bindings::resolve(&s, &crate::product_scene::extract(&s).unwrap(), &stale.surfaces, "test").is_err());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.render.setups["CPU maps"], setup);
    s.execute("render.library.surface.unbind", &json!({"name":"CPU maps","target":setup.surfaces.iter().next().unwrap().target})).unwrap();
    assert!(s.doc.render.setups["CPU maps"].surfaces.is_empty());
    assert!(s.render_job_host().is_none());
}

#[cfg(feature = "bundled-render-library")]
#[test]
fn cpu_path_maps_bind_beside_saved_glass_and_targeted_aging_without_weakening_target_or_legacy_guards() {
    let mut s = Session::default();
    for (name, corner) in [("Glass", [0, 0, 0]), ("Panel", [20, 0, 0])] {
        s.execute("solid.box", &json!({"body_name":name,"length":10,"width":10,"height":5,"corner":corner,"operation":"new"})).unwrap();
    }
    let targets = s.execute("render.library.targets", &json!({})).unwrap();
    let glass = targets["items"].as_array().unwrap().iter().find(|target| target["name"] == "Glass").unwrap().clone();
    let panel = targets["items"].as_array().unwrap().iter().find(|target| target["name"] == "Panel").unwrap().clone();
    assert_eq!(panel["stable_target"]["definition"], "Panel");
    assert_ne!(glass["stable_target"], panel["stable_target"]);
    s.execute(
        "render.settings.set",
        &json!({"name":"Mixed","set":{"width":8,"height":8,"job":{"method":"cpu_raytrace","options":{
            "progressive":{"samples_per_pixel":4,"seed":9},"path":{"max_depth":4},
            "aging":[{"kind":"dust","target":panel["stable_target"]}]
        }}}}),
    )
    .unwrap();
    s.execute(
        "render.optics.bind",
        &json!({"name":"Mixed","body_index":glass["ordinal"],"body_name":"Glass","expected_revision":s.revision,
        "optics":{"ior":1.5,"boundary":"closed_mesh"}}),
    )
    .unwrap();
    let before = s.doc.clone();
    let history = (s.revision, s.undo.len(), s.redo.len());
    assert!(s.render_job_host().is_none(), "authoring does not require an image producer");
    let input = |target: &Value| json!({"name":"Mixed","surface":{"id":"SURF-001","body_index":target["ordinal"],"body_name":target["name"]}});
    let error = s.execute("render.library.surface.bind", &input(&glass)).unwrap_err().to_string();
    assert!(error.contains("cannot share a target"), "{error}");
    assert!(Arc::ptr_eq(&before, &s.doc));
    assert_eq!((s.revision, s.undo.len(), s.redo.len()), history);
    let mut legacy = input(&panel);
    legacy["set"] = json!({"job":{"method":"cpu_raytrace","options":{"progressive":{"samples_per_pixel":4,"seed":9}}}});
    assert!(s.execute("render.library.surface.bind", &legacy).unwrap_err().to_string().contains("require Indirect lighting"));
    assert!(Arc::ptr_eq(&before, &s.doc));
    assert_eq!((s.revision, s.undo.len(), s.redo.len()), history);
    s.execute("render.library.surface.bind", &input(&panel)).unwrap();
    assert_eq!(s.undo.len(), history.1 + 1);
    let saved = s.doc.clone();
    let setup = &saved.render.setups["Mixed"];
    assert_eq!(setup.surfaces.len(), 1);
    assert_eq!(setup.optics, before.render.setups["Mixed"].optics);
    let solidcraft_doc::render_settings::RenderJob::CpuRaytrace { options, .. } = setup.job.as_ref().unwrap() else { panic!("CPU intent changed") };
    assert!(options.path.is_some());
    assert_eq!(options.aging.iter().next().unwrap().target.as_ref().unwrap(), &setup.surfaces.iter().next().unwrap().target);
    assert_eq!(saved.features, before.features);
    assert_eq!(saved.materials, before.materials);
    assert_eq!(saved.appearances, before.appearances);
    assert_eq!(solidcraft_io::read_design(&solidcraft_io::write_design_container(&saved).unwrap()).unwrap(), *saved);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc, saved);
    assert!(s.render_job_host().is_none());
}

#[test]
fn cpu_authored_rig_domain_is_exact_and_preserves_dormant_sampling_without_implicit_lights() {
    use solidcraft_doc::render_settings::CpuJob;
    let mut s = Session::default();
    let mut accepted = Vec::new();
    let mut over_domain = Vec::new();
    for index in 1..=24 {
        let id = format!("RIG-{index:03}");
        let rig = json!({"id":id,"variant":"complete","center_mm":[0,0,0],"subject_extent_mm":100});
        if s.execute("render.library.studio.prepare", &rig).is_err() {
            continue;
        }
        let mut prepare = rig.clone();
        prepare["name"] = json!("Rig");
        prepare["set"] = json!({"width":8,"height":8,"job":{"method":"cpu_raytrace","options":{"area_samples":64,"seed":731}}});
        let before = s.doc.clone();
        let history = s.undo.len();
        let result = s.execute("render.library.studio.prepare", &prepare);
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!(history, s.undo.len());
        match result {
            Ok(plan) => {
                accepted.push(id.clone());
                let options: CpuJob = serde_json::from_value(plan["setup"]["job"]["options"].clone()).unwrap();
                assert_eq!(options.lights, Some(vec![]));
                assert_eq!(options.punctual_lights, Some(vec![]));
                assert_eq!((options.area_samples, options.seed), (Some(64), Some(731)));
                assert!(options.environment.is_none() && options.sky.is_none() && options.hdr.is_none());
                assert_eq!(plan["requires_indirect"], id == "RIG-020");
            }
            Err(error) => {
                assert!(error.to_string().contains("exceeds CPU area intensity 0..64"), "{id}: {error}");
                over_domain.push(id);
                let err = s
                    .execute(
                        "render.library.studio.apply",
                        &json!({"rig":rig,"name":"Rig","set":prepare["set"],"replace_lighting_and_environment":true}),
                    )
                    .unwrap_err();
                assert!(err.to_string().contains("exceeds CPU area intensity 0..64"));
                assert!(Arc::ptr_eq(&before, &s.doc));
                assert_eq!(history, s.undo.len());
            }
        }
    }
    assert_eq!(accepted, vec!["RIG-007", "RIG-020", "RIG-022"]);
    assert_eq!(over_domain.len(), 16);
    let mut options = CpuJob { area_samples: Some(64), seed: Some(731), ..Default::default() };
    let before = options.clone();
    let light = AreaLight { center: [0., 0., 10.], u: [1., 0., 0.], v: [0., -1., 0.], radiance: [1., 0.5, 0.25] };
    let lighting = StudioLighting { area_lights: AreaLights::new(&[light]).unwrap(), ..Default::default() };
    assert!(cpu_studio_lighting(&mut options, &lighting, "test").unwrap_err().to_string().contains("lossless CPU colour/intensity projection"));
    assert_eq!(options, before, "no lossy colour decomposition");
}

#[test]
fn cpu_sun_rig_adoption_is_explicit_complete_atomic_and_one_undo() {
    let mut s = Session::default();
    s.execute("render.settings.set",&json!({"name":"Rig","set":{"width":8,"height":8,"job":{"method":"cpu_raytrace","options":{"primary_samples":4,"shadows":false,"area_samples":64,"seed":731}}}})).unwrap();
    let rig = json!({"id":"RIG-020","variant":"complete","center_mm":[0,0,0],"subject_extent_mm":100});
    let mut prepare = rig.clone();
    prepare["name"] = json!("Rig");
    let before = s.doc.clone();
    let undo = s.undo.len();
    let plan = s.execute("render.library.studio.prepare", &prepare).unwrap();
    assert_eq!(plan["requires_indirect"], true);
    assert!(Arc::ptr_eq(&before, &s.doc));
    let mut apply = json!({"name":"Rig","rig":rig,"replace_lighting_and_environment":true,"expected_revision":s.revision});
    assert!(s.execute("render.library.studio.apply", &apply).unwrap_err().to_string().contains("Enable indirect lighting"));
    assert_eq!(s.doc, before);
    assert_eq!(s.undo.len(), undo);
    apply["enable_indirect"] = json!(true);
    s.execute("render.library.studio.apply", &apply).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    let Some(RenderJob::CpuRaytrace { options, .. }) = &s.doc.render.setups["Rig"].job else { panic!() };
    assert_eq!(options.path.unwrap().max_depth, 8);
    assert_eq!(options.progressive.unwrap().samples_per_pixel, 16);
    assert_eq!((options.primary_samples, options.shadows, options.area_samples, options.seed), (1, true, Some(64), Some(731)));
    assert!(options.sun.is_some());
    assert_eq!(options.area_lights, Some(vec![]));
    let saved = s.doc.to_json();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), saved);
    let before = s.doc.clone();
    assert!(s.execute("render.library.studio.apply", &apply).is_err());
    assert!(Arc::ptr_eq(&before, &s.doc));
    let mut large = Session::default();
    let fixed = json!({"width":2048,"height":2048,"job":{"method":"cpu_raytrace","options":{}}});
    // This is an admitted fixed Compact image. Only explicit adoption of the
    // complete progressive16 Sun request crosses Compact's1,048,576-pixel bound.
    // Upstream's shared setup refusal names the admitting Studio profile rather
    // than repeating the current Compact name, so assert the actual size proof.
    use solidcraft_render::job::{CpuBudget, CpuProgressiveOptions};
    let adopted = Some(CpuProgressiveOptions { samples_per_pixel: 16, seed: 0 });
    assert!(CpuBudget::Compact.validate_image(2048, 2048, None).is_ok());
    assert_eq!(CpuBudget::Compact.limits().max_progressive_pixels, 1_048_576);
    assert!(CpuBudget::Compact.validate_image(2048, 2048, adopted).is_err());
    assert!(CpuBudget::Studio.validate_image(2048, 2048, adopted).is_ok());
    let authored = super::super::patched_settings(&large, "Rig", &fixed, "render.library.studio.prepare").unwrap();
    assert_eq!((authored.width, authored.height), (2048, 2048));
    let Some(RenderJob::CpuRaytrace { options, .. }) = &authored.job else { panic!("typed fixed CPU setup") };
    assert_eq!(options.budget, CpuBudget::Compact);
    assert!(options.progressive.is_none() && options.path.is_none());
    let mut oversized = prepare;
    oversized["set"] = fixed.clone();
    let before = large.doc.clone();
    let state = (large.revision, large.evaluations, large.is_dirty(), large.undo.len(), large.redo.len(), large.camera);
    let check_size_error = |error: String| {
        assert!(error.contains("render output 2048 × 2048 exceeds the image limits"), "{error}");
        assert!(error.contains("1048576 pixels in all"), "{error}");
        assert!(error.contains("largest image at this aspect is 1024 × 1024"), "{error}");
        assert!(error.contains("choose the Studio CPU resource profile, or a smaller size"), "{error}");
        eprintln!("complete CPU Sun adoption refused without mutation: {error}");
    };
    check_size_error(large.execute("render.library.studio.prepare", &oversized).unwrap_err().to_string());
    assert!(Arc::ptr_eq(&before, &large.doc));
    assert_eq!((large.revision, large.evaluations, large.is_dirty(), large.undo.len(), large.redo.len(), large.camera), state);
    let mut oversized = apply;
    oversized.as_object_mut().unwrap().remove("expected_revision");
    oversized["set"] = fixed;
    check_size_error(large.execute("render.library.studio.apply", &oversized).unwrap_err().to_string());
    assert!(Arc::ptr_eq(&before, &large.doc));
    assert_eq!((large.revision, large.evaluations, large.is_dirty(), large.undo.len(), large.redo.len(), large.camera), state);
    assert!(large.undo.is_empty());
}

#[test]
fn cpu_sun_rig_keeps_existing_path_adaptive_seed_and_profile_and_rejects_unknown_context() {
    let mut s = Session::default();
    let options = json!({"budget":"studio","progressive":{"samples_per_pixel":64,"seed":947},"adaptive":{"pilot_samples":32,"min_samples":32},"path":{"max_depth":5},"area_samples":4,"seed":731});
    s.execute("render.settings.set", &json!({"name":"Rig","set":{"width":96,"height":64,"job":{"method":"cpu_raytrace","options":options}}}))
        .unwrap();
    let rig = json!({"id":"RIG-020","variant":"complete","center_mm":[0,0,0],"subject_extent_mm":100});
    let mut prepare = rig.clone();
    prepare["name"] = json!("Rig");
    let plan = s.execute("render.library.studio.prepare", &prepare).unwrap();
    assert_eq!(plan["requires_indirect"], false);
    let old = s.doc.render.setups["Rig"].clone();
    s.execute("render.library.studio.apply", &json!({"name":"Rig","rig":rig,"replace_lighting_and_environment":true})).unwrap();
    let Some(RenderJob::CpuRaytrace { options: before, .. }) = old.job else { panic!() };
    let Some(RenderJob::CpuRaytrace { options: after, .. }) = &s.doc.render.setups["Rig"].job else { panic!() };
    assert_eq!(
        (after.budget, after.progressive, after.adaptive, after.path, after.area_samples, after.seed),
        (before.budget, before.progressive, before.adaptive, before.path, before.area_samples, before.seed)
    );
    let doc = s.doc.clone();
    let undo = s.undo.len();
    prepare["extra"] = json!(true);
    assert!(s.execute("render.library.studio.prepare", &prepare).is_err());
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn removing_a_surface_binding_or_a_stage_from_a_setup_that_does_not_exist_is_refused_and_creates_nothing() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":4,"body_name":"Panel"})).unwrap();
    s.execute("render.settings.set", &json!({"name":"Real","set":{"job":{"method":"gpu_path","options":{}}}})).unwrap();
    let target = json!({"definition":"Panel","feature":1,"component":0,"occurrence_path":[]});
    let before = s.doc.clone();
    let history = (s.revision, s.undo.len(), s.redo.len());
    for (command, params) in [
        ("render.library.surface.unbind", json!({"name":"Typo","target":target})),
        ("render.library.surface.unbind", json!({"name":"Typo","target":target,"set":{}})),
        ("render.stage.clear", json!({"name":"Typo"})),
        ("render.stage.clear", json!({"name":"Typo","set":{}})),
    ] {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("there is no render setup named `Typo`"), "{command}: {error}");
        assert_eq!(*s.doc, *before, "{command} left the design changed");
        assert!(!s.doc.render.setups.contains_key("Typo"), "{command} created a setup");
        assert_eq!((s.revision, s.undo.len(), s.redo.len()), history, "{command} left an undo step");
    }
    // A setup that exists still unbinds and clears, with or without a binding to remove.
    s.execute("render.library.surface.unbind", &json!({"name":"Real","target":target})).unwrap();
    s.execute("render.stage.clear", &json!({"name":"Real"})).unwrap();
}
