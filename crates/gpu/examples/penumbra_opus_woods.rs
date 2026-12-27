//! Exact original OPUS IV uncoated wood finishes in the ordinary experimental Wavefront host.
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
fn refusal(s: &mut Session, input: &Value, guard: &str) -> Result<Value, Box<dyn Error>> {
    let mut matched = Vec::new();
    for command in ["render.preflight", "render.start"] {
        match s.execute(command, input) {
            Err(e) if e.to_string().contains(guard) => matched.push(e.to_string()),
            other => return Err(format!("{command} failed the {guard} witness: {other:?}").into()),
        }
    }
    assert_eq!(matched[0], matched[1]);
    Ok(json!(matched))
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    use solidcraft_engine::doc::{apply_point, apply_vector, render_resources::HdrId};
    use solidcraft_kernel_api::Vec3;
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() < 5 || a.len() > 6 {
        return Err("usage: penumbra_opus_woods SUBSET.sc PROVENANCE.json REPO_ROOT NEW_OUT [--inventory|--mixed]".into());
    }
    let mixed = a.get(5).is_some_and(|s| s == "--mixed");
    let (bodies, triangle_count, map_count) = if mixed { (26, 18008, 29) } else { (4, 9216, 13) };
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
        if surface.metallic() == 0.0 {
            dielectric_indices.push(i);
        } else {
            assert!(mixed && surface.metallic() == 1.0);
        }
        let placement = &world.body(name).ok_or("exact world target")?.source_transform;
        let local = &p["local_frame"];
        // Same coordinate and flip convention as the built-in saved binding resolver.
        let frame = json!({"origin":arr(apply_point(placement,point(&local["origin"])?)),
                         "u":arr(apply_vector(placement,point(&local["u"])?)),
                         "v":arr(apply_vector(placement,point(&local["v"])?))});
        let id = p["source"]["id"].as_str().ok_or("catalog id")?;
        assert!(
            ["SURF-027", "SURF-028", "SURF-029", "SURF-030"].contains(&id)
                || mixed && ["SURF-001", "SURF-008", "SURF-009", "SURF-010", "SURF-011"].contains(&id)
        );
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
    assert!(a.get(5).is_none() || mixed);
    scene.register_render_job_host(if mixed { wavefront::large_atlas_benchmark_host()? } else { wavefront::host()? })?;
    let mut p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":96,"max_depth":8,"seed":37,
         "linear_exr":true,"metal_energy_compensation":true,
         "settings":{"width":368,"height":318,"camera":{"target":[-135,4,91],"yaw":-0.64,"pitch":0.32,"distance":245,"fov":0.55},"background":[19,23,34]},
         "lighting":{"environment":[0.27,0.31,0.39],"area_lights":[
            {"center":[-160,-88,187],"u":[0,45,0],"v":[46,0,0],"radiance":[4.6,3.8,3.0]},
            {"center":[-29,23,149],"u":[0,25,0],"v":[31,0,0],"radiance":[2.1,3.0,4.1]},
            {"center":[-145,-91,80],"u":[37,0,0],"v":[0,0,-34],"radiance":[2.2,2.4,2.4]}]}});
    if mixed {
        p["samples"] = json!(48);
        p["settings"] = json!({"width":432,"height":272,"camera":{"target":[-121,-33,185],"yaw":-0.27,"pitch":0.37,"distance":1450,"fov":0.59},"background":[13,17,29]});
        p["lighting"] = json!({"environment":[0.19,0.22,0.30],"area_lights":[
            {"center":[-370,-350,660],"u":[0,255,0],"v":[250,0,0],"radiance":[5.1,4.0,3.2]},
            {"center":[210,80,540],"u":[0,135,0],"v":[160,0,0],"radiance":[3.2,4.4,6.1]},
            {"center":[170,-430,190],"u":[140,0,0],"v":[0,0,110],"radiance":[2.8,3.2,4.2]}]});
    }
    let control = capture(&mut scene, &p, out, "scalar-dielectrics")?;
    p["raytrace"] = json!({"textures":mapped});
    let mapped = capture(&mut scene, &p, out, "original-wood-maps")?;
    assert_ne!(mapped.0, control.0);
    assert_ne!(mapped.1, control.1);
    fs::write(out.join("original-wood-parameters.json"), serde_json::to_vec_pretty(&p)?)?;
    let mut omitted = p.clone();
    for &i in &dielectric_indices {
        omitted["raytrace"]["textures"][i].as_object_mut().ok_or("binding")?.remove("metallic_linear");
    }
    assert!(capture(&mut scene, &omitted, out, "metallic-zero-omitted")? == mapped);
    let mut nonzero = p.clone();
    nonzero["raytrace"]["textures"][dielectric_indices[0]]["metallic_linear"] = json!("builtin://SURF-009/metallic");
    let refused = refusal(&mut scene, &nonzero, "have to encode zero in every RGB texel")?;
    fs::write(
        out.join("verified-woods.json"),
        serde_json::to_vec_pretty(&json!({
            "true_opus_subset":true,"exact_scene_positions_and_four_original_targets":true,"triangles":triangle_count,"body_count":bodies,"mixed_benchmark_host":mixed,
            "distinct_role_maps":atlas,"zero_omitted_matches_png_and_exr_exact":true,
            "nonzero_rejected_check_and_start":refused,"native_new_camera_and_lighting":true
        }))?,
    )?;
    Ok(())
}
