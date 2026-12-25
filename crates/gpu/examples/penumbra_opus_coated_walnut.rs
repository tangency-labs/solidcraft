//! Exact original OPUS IV coated walnut occurrences in the experimental Wavefront host.
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    render_preparation::{Kind, finish_retained, prepare},
};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CancelToken, CpuHost, JobId, Phase};
use std::{error::Error, fs, path::Path, time::Duration};

fn capture(s: &mut Session, p: &Value, o: &Path, k: &str) -> Result<(Vec<u8>, Vec<u8>), Box<dyn Error>> {
    let checked = s.execute("render.preflight", p)?;
    assert_eq!(checked["resolved"]["executor"], wavefront::EXECUTOR_ID);
    fs::write(o.join(format!("{k}-preflight.json")), serde_json::to_vec_pretty(&checked)?)?;
    let mut capsule = prepare(s.scratch(), Kind::Start, p.clone(), CancelToken::default())?;
    let submitted = finish_retained(s, &mut capsule)?;
    let id: JobId = serde_json::from_value(submitted["job"].clone())?;
    let h = s.render_job_handle(id)?;
    let status = h.wait_timeout(Duration::from_secs(120))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{k}: {:?}", status.error).into());
    }
    let frame = h.frame()?.ok_or("missing frame")?;
    let png = frame.png().to_vec();
    let exr = frame.linear_exr().ok_or("missing master")?.to_vec();
    fs::write(o.join(format!("{k}.png")), &png)?;
    fs::write(o.join(format!("{k}.exr")), &exr)?;
    fs::write(o.join(format!("{k}.json")), serde_json::to_vec_pretty(&status)?)?;
    Ok((png, exr))
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    use solidcraft_engine::doc::{apply_point, apply_vector, render_resources::HdrId};
    use solidcraft_kernel_api::Vec3;
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() < 5 || a.len() > 6 {
        return Err("usage: penumbra_opus_coated_walnut SUBSET.sc PROVENANCE.json REPO_ROOT NEW_OUT [--inventory]".into());
    }
    let (bodies, triangle_count, map_count) = (4, 1044, 4);
    let bytes = fs::read(&a[1])?;
    assert!(bytes.len() < (1 << 20));
    let info: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    assert_eq!(HdrId::of(&bytes).to_string(), info["subset_sha256"].as_str().ok_or("subset sha")?);
    let mut scene = Session::new(solidcraft_io::read_design(&bytes)?);
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    let out = Path::new(&a[4]);
    fs::create_dir(out)?;
    let inv = scene.execute("render.scene", &json!({}))?;
    assert_eq!(inv["bodies"].as_array().ok_or("native rows")?.len(), bodies);
    let world = scene.world_state()?;
    let meshes = solidcraft_engine::product_scene::extract(&scene)?;
    let mut mapped = Vec::new();
    let mut dielectric_indices = Vec::new();
    let mut atlas = std::collections::BTreeSet::new();
    let point = |v: &Value| -> Result<Vec3, Box<dyn Error>> {
        let q: [f64; 3] = serde_json::from_value(v.clone())?;
        Ok(Vec3::new(q[0], q[1], q[2]))
    };
    let arr = |v: Vec3| [v.x, v.y, v.z];
    for (i, p) in info["bindings"].as_array().ok_or("bindings")?.iter().enumerate() {
        let witness = &info["native_scene"][i];
        let name = witness["name"].as_str().ok_or("original name")?;
        let n = inv["bodies"]
            .as_array()
            .ok_or("rows")?
            .iter()
            .position(|b| b["stable_target"] == p["target"] && b["name"] == name)
            .ok_or("exact native target")?;
        for key in ["name", "bounds", "triangles", "opacity", "face_appearances", "color"] {
            assert_eq!(inv["bodies"][n][key], witness[key], "{name}:{key}");
        }
        let m = meshes.meshes.get(n).ok_or("body ordinal")?;
        assert_eq!(m.name, name);
        let source = &info["original_appearance"][name]["pbr"];
        let surface = m.surface.ok_or("original scalar PBR")?;
        assert_eq!(surface.metallic(), source["metallic"].as_f64().ok_or("metallic")?);
        assert_eq!(surface.roughness(), source["roughness"].as_f64().ok_or("roughness")?);
        assert_eq!(surface.dielectric_ior(), source["dielectric_ior"].as_f64().ok_or("IOR")?);
        assert_eq!(m.faces.len(), 0);
        assert_eq!(surface.metallic(), 0.0);
        dielectric_indices.push(i);
        let placement = &world.body(name).ok_or("exact world target")?.source_transform;
        let local = &p["local_frame"];
        // Same coordinate and flip convention as the built-in saved binding resolver.
        let frame = json!({"origin":arr(apply_point(placement,point(&local["origin"])?)),
                         "u":arr(apply_vector(placement,point(&local["u"])?)),
                         "v":arr(apply_vector(placement,point(&local["v"])?))});
        let id = p["source"]["id"].as_str().ok_or("catalog id")?;
        assert_eq!(id, "SURF-028");
        let mut wire = json!({"body_index":n,"body_name":name,"base_color_mode":"replace","flip_v":true,
                            "frame":frame,"normal_strength":p["normal_strength"]});
        for (field, role, sha) in [
            ("base_color_srgb", "base_color", "base_color_sha256"),
            ("normal_opengl", "normal_open_gl", "normal_sha256"),
            ("roughness_linear", "roughness", "roughness_sha256"),
            ("metallic_linear", "metallic", "metallic_sha256"),
        ] {
            let from_root = Path::new(&a[3]);
            let root = if id == "SURF-027" && role == "base_color" {
                from_root.join("crates/doc/inputs")
            } else if id == "SURF-001" {
                from_root.join("crates/render/inputs")
            } else {
                from_root.to_owned()
            };
            let resource = root.join("assets/render/starter/materials/exports").join(id).join(format!("{role}.png"));
            let observed = HdrId::of(&fs::read(resource)?).to_string();
            assert_eq!(observed, p["source"][sha].as_str().ok_or("expected digest")?);
            atlas.insert((role, observed));
            wire[field] = json!(format!("builtin://{id}/{role}"));
        }
        mapped.push(wire);
    }
    assert_eq!(mapped.len(), bodies);
    assert_eq!(dielectric_indices.len(), 4);
    assert_eq!(atlas.len(), map_count);
    let count: u64 = inv["bodies"].as_array().unwrap().iter().map(|b| b["triangles"].as_u64().unwrap()).sum();
    assert_eq!(count, triangle_count);
    fs::write(
        out.join("inventory.json"),
        serde_json::to_vec_pretty(&json!({
            "true_opus_source_positions_and_targets_match":true, "triangles":count,
            "distinct_role_map_digests":atlas, "original_targets":info["native_scene"],
        }))?,
    )?;
    if a.get(5).is_some_and(|s| s == "--inventory") {
        return Ok(());
    }
    assert!(a.get(5).is_none());
    scene.register_render_job_host(wavefront::host()?)?;
    let original_doc = scene.doc.to_json();
    let saved_coats = info["coats"].as_array().ok_or("source coats")?;
    assert_eq!(saved_coats.len(), 4);
    for (i, c) in saved_coats.iter().enumerate() {
        assert_eq!(c["target"], info["bindings"][i]["target"]);
        assert_eq!(c["coat"]["ior"], 1.5);
        assert_eq!(c["coat"]["roughness"], 0.12);
        assert!([0.70, 0.75].contains(&c["coat"]["weight"].as_f64().ok_or("coat weight")?));
    }
    let mut p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":96,"max_depth":8,"seed":37,
         "linear_exr":true,"metal_energy_compensation":true,
         "settings":{"width":368,"height":248,"camera":{"target":[-336,-5,18],"yaw":-0.31,"pitch":0.55,"distance":335,"fov":0.72},"background":[15,19,32]},
         "lighting":{"environment":[0.18,0.22,0.30],"area_lights":[
            {"center":[-442,158,152],"u":[0,32,0],"v":[57,0,0],"radiance":[5.8,4.2,3.2]},
            {"center":[-296,-102,137],"u":[0,52,0],"v":[33,0,0],"radiance":[2.0,2.7,3.7]},
            {"center":[-276,145,86],"u":[0,26,0],"v":[49,0,0],"radiance":[1.9,2.7,4.0]}]}});
    p["raytrace"] = json!({"textures":mapped});
    let control = capture(&mut scene, &p, out, "uncoated-walnut")?;
    p["settings"]["coats"] = json!(saved_coats);
    let coat = capture(&mut scene, &p, out, "coat-original-walnut")?;
    assert_ne!(coat.0, control.0);
    assert_ne!(coat.1, control.1);
    fs::write(out.join("coat-parameters.json"), serde_json::to_vec_pretty(&p)?)?;
    let mut noop = p.clone();
    for q in noop["settings"]["coats"].as_array_mut().ok_or("no-op coats")? {
        q["coat"]["weight"] = json!(0);
    }
    assert!(capture(&mut scene, &noop, out, "coat-zero")? == control);
    let mut matched = p.clone();
    for q in matched["settings"]["coats"].as_array_mut().ok_or("matched coats")? {
        q["coat"]["ior"] = json!(1);
    }
    assert!(capture(&mut scene, &matched, out, "coat-ior-matched")? == control);
    let mut wide = p.clone();
    wide["settings"]["camera"] = json!({"target":[-179,-32,23],"yaw":-0.22,"pitch":0.51,"distance":1140,"fov":0.64});
    wide["settings"]["width"] = json!(432);
    wide["settings"]["height"] = json!(272);
    wide["samples"] = json!(64);
    capture(&mut scene, &wide, out, "original-four-coated-walnut")?;
    assert_eq!(scene.doc.to_json(), original_doc);
    fs::write(
        out.join("verified-coated-walnut.json"),
        serde_json::to_vec_pretty(&json!({
            "true_opus_subset":true,"exact_source_positions_targets_and_coats":true,
            "triangles":triangle_count,"body_count":bodies,"coat_source_bindings":saved_coats,
            "distinct_role_maps":atlas,"zero_weight_and_matched_ior_equal_png_and_exr":true,
            "native_new_camera_and_lighting":true
        }))?,
    )?;
    Ok(())
}
