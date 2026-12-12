//! Isolated mixed-geometry OPUS IV atlas benchmark. No production host changes.
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    render_preparation::{Kind, finish_retained, prepare},
};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CancelToken, CpuHost, JobId, Phase};
use std::{
    error::Error,
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn capture(s: &mut Session, p: &Value, o: &Path, k: &str) -> Result<(Vec<u8>, Vec<u8>), Box<dyn Error>> {
    let configure = Instant::now();
    let checked = s.execute("render.preflight", p)?;
    let preflight_ms = configure.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(checked["resolved"]["executor"], wavefront::EXECUTOR_ID);
    fs::write(o.join(format!("{k}-preflight.json")), serde_json::to_vec_pretty(&checked)?)?;
    let submit = Instant::now();
    let mut capsule = prepare(s.scratch(), Kind::Start, p.clone(), CancelToken::default())?;
    let submitted = finish_retained(s, &mut capsule)?;
    let prepare_submit_ms = submit.elapsed().as_secs_f64() * 1000.0;
    let id: JobId = serde_json::from_value(submitted["job"].clone())?;
    let h = s.render_job_handle(id)?;
    let status = h.wait_timeout(Duration::from_secs(120))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{k}: {:?}", status.error).into());
    }
    let wait_since_submit_ms = submit.elapsed().as_secs_f64() * 1000.0 - prepare_submit_ms;
    let frame = h.frame()?.ok_or("missing frame")?;
    let png = frame.png().to_vec();
    let exr = frame.linear_exr().ok_or("missing master")?.to_vec();
    fs::write(o.join(format!("{k}.png")), &png)?;
    fs::write(o.join(format!("{k}.exr")), &exr)?;
    fs::write(o.join(format!("{k}.json")), serde_json::to_vec_pretty(&status)?)?;
    fs::write(
        o.join(format!("{k}-timing.json")),
        serde_json::to_vec_pretty(&json!({
            "preflight_ms":preflight_ms,"prepare_submit_ms":prepare_submit_ms,
            "queue_render_encode_tail_ms":wait_since_submit_ms,
            "submit_through_ready_ms":prepare_submit_ms+wait_since_submit_ms,
            "note":"worker may start during submit; GPU-exclusive time is not measured"
        }))?,
    )?;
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

fn synthetic_guard(host: &solidcraft_render::job::ImageHost, count: usize, repeated: bool) -> Result<Value, Box<dyn Error>> {
    let mut s = Session::default();
    s.set_render_job_host(Some(CpuHost::cooperative()))?;
    s.register_render_job_host(host.clone())?;
    let mut bindings = Vec::new();
    for i in 0..count {
        let n = format!("Over-budget part {i}");
        let x = 5.0 * i as f64;
        let material = if repeated { 5 } else { i + 5 };
        s.execute(
            "solid.box",
            &json!({
                "length":4,"width":4,"height":3,"body_name":n,"corner":[x,0,0],"operation":"new"
            }),
        )?;
        s.execute(
            "appearance.assign",
            &json!({
                "bodies":[n],"color":"#b9b9b9","opacity":1.0,
                "pbr":{"metallic":1.0,"roughness":0.45,"dielectric_ior":1.5}
            }),
        )?;
        let mut b = json!({"body_index":i,"body_name":n,"frame":{"origin":[x,0,3],"u":[4,0,0],"v":[0,4,0]},
            "base_color_mode":"replace","flip_v":true,"normal_strength":1});
        for (f, role) in [
            ("base_color_srgb", "base_color"),
            ("normal_opengl", "normal_open_gl"),
            ("roughness_linear", "roughness"),
            ("metallic_linear", "metallic"),
        ] {
            b[f] = json!(format!("builtin://SURF-{material:03}/{role}"));
        }
        bindings.push(b);
    }
    let input = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":4,"max_depth":2,
        "linear_exr":true,"lighting":{"environment":[0.13,0.18,0.21]},
        "settings":{"width":128,"height":80,"camera":{"target":[80,0,2],"yaw":-0.44,"pitch":0.65,"distance":190,"fov":0.75}},
        "raytrace":{"textures":bindings}});
    refusal(&mut s, &input, if repeated { "thirty-two body bindings" } else { "32 MiB/device binding limit" })
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    use solidcraft_engine::doc::{apply_point, apply_vector, render_resources::HdrId};
    use solidcraft_kernel_api::Vec3;
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() < 5 || a.len() > 6 {
        return Err("usage: penumbra_opus_opaque_atlas SUBSET.sc PROVENANCE.json REPO_ROOT NEW_OUT [--inventory|--detail|--timed]".into());
    }
    let bytes = fs::read(&a[1])?;
    assert!(bytes.len() < (1 << 20));
    let info: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    assert_eq!(HdrId::of(&bytes).to_string(), info["subset_sha256"].as_str().ok_or("subset sha")?);
    let mut scene = Session::new(solidcraft_io::read_design(&bytes)?);
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    let out = Path::new(&a[4]);
    fs::create_dir(out)?;
    let inv = scene.execute("render.scene", &json!({}))?;
    assert_eq!(inv["bodies"].as_array().ok_or("native rows")?.len(), 24);
    let world = scene.world_state()?;
    let meshes = solidcraft_engine::product_scene::extract(&scene)?;
    let mut mapped = Vec::new();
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
        let placement = &world.body(name).ok_or("exact world target")?.source_transform;
        let local = &p["local_frame"];
        // Same coordinate and flip convention as the built-in saved binding resolver.
        let frame = json!({"origin":arr(apply_point(placement,point(&local["origin"])?)),
                         "u":arr(apply_vector(placement,point(&local["u"])?)),
                         "v":arr(apply_vector(placement,point(&local["v"])?))});
        let id = p["source"]["id"].as_str().ok_or("catalog id")?;
        assert!(["SURF-001", "SURF-005", "SURF-006", "SURF-008", "SURF-009", "SURF-010", "SURF-011"].contains(&id));
        let mut wire = json!({"body_index":n,"body_name":name,"base_color_mode":"replace","flip_v":true,
                            "frame":frame,"normal_strength":p["normal_strength"]});
        for (field, role, sha) in [
            ("base_color_srgb", "base_color", "base_color_sha256"),
            ("normal_opengl", "normal_open_gl", "normal_sha256"),
            ("roughness_linear", "roughness", "roughness_sha256"),
            ("metallic_linear", "metallic", "metallic_sha256"),
        ] {
            let from_root = Path::new(&a[3]);
            let root = if id == "SURF-001" { from_root.join("crates/render/inputs") } else { from_root.to_owned() };
            let resource = root.join("assets/render/starter/materials/exports").join(id).join(format!("{role}.png"));
            let observed = HdrId::of(&fs::read(resource)?).to_string();
            assert_eq!(observed, p["source"][sha].as_str().ok_or("expected digest")?);
            atlas.insert((role, observed));
            wire[field] = json!(format!("builtin://{id}/{role}"));
        }
        mapped.push(wire);
    }
    assert_eq!(mapped.len(), 24);
    assert_eq!(atlas.len(), 22);
    let count: u64 = inv["bodies"].as_array().unwrap().iter().map(|b| b["triangles"].as_u64().unwrap()).sum();
    assert_eq!(count, 11480);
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
    let detail = a.get(5).is_some_and(|s| s == "--detail");
    let timed = a.get(5).is_some_and(|s| s == "--timed");
    assert!(a.get(5).is_none() || detail || timed);
    let atlas_host = wavefront::large_atlas_benchmark_host()?;
    scene.register_render_job_host(atlas_host.clone())?;
    let mut p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":48,"max_depth":8,"seed":37,
         "linear_exr":true,"metal_energy_compensation":true,
         "settings":{"width":432,"height":272,"camera":{"target":[-121,-33,185],"yaw":-0.27,"pitch":0.37,"distance":1450,"fov":0.59},"background":[13,17,29]},
         "lighting":{"environment":[0.19,0.22,0.30],"area_lights":[
            {"center":[-370,-350,660],"u":[0,255,0],"v":[250,0,0],"radiance":[5.1,4.0,3.2]},
            {"center":[210,80,540],"u":[0,135,0],"v":[160,0,0],"radiance":[3.2,4.4,6.1]},
            {"center":[170,-430,190],"u":[140,0,0],"v":[0,0,110],"radiance":[2.8,3.2,4.2]}]}});
    if detail {
        p["settings"] = json!({"width":384,"height":320,"background":[13,17,29],
            "camera":{"target":[266,-41,76],"yaw":-0.46,"pitch":0.30,"distance":150,"fov":0.60}});
        p["lighting"] = json!({"environment":[0.24,0.27,0.32],"area_lights":[
            {"center":[284,-100,155],"u":[0,35,0],"v":[48,0,0],"radiance":[3.4,2.7,2.0]},
            {"center":[220,-166,89],"u":[44,0,0],"v":[0,0,-38],"radiance":[2.0,2.4,3.0]},
            {"center":[322,0,108],"u":[16,0,0],"v":[0,0,24],"radiance":[2.2,2.8,3.2]}
        ]});
        let control = capture(&mut scene, &p, out, "detail-scalar")?;
        p["raytrace"] = json!({"textures":mapped});
        let authored = capture(&mut scene, &p, out, "detail-authored")?;
        assert_ne!(authored.0, control.0);
        assert_ne!(authored.1, control.1);
        fs::write(out.join("detail-parameters.json"), serde_json::to_vec_pretty(&p)?)?;
        return Ok(());
    }
    if timed {
        p["raytrace"] = json!({"textures":mapped});
        p["lighting"].as_object_mut().ok_or("lighting")?.remove("area_lights");
        fs::write(out.join("parameters.json"), serde_json::to_vec_pretty(&p)?)?;
        for seed in [791, 271828] {
            p["seed"] = json!(seed);
            p["max_depth"] = json!(2);
            capture(&mut scene, &p, out, &format!("seed-{seed}-mapped-depth2"))?;
            p["max_depth"] = json!(3);
            capture(&mut scene, &p, out, &format!("seed-{seed}-mapped-depth3"))?;
            let mut plain = p.clone();
            plain["max_depth"] = json!(2);
            plain.as_object_mut().ok_or("scene")?.remove("raytrace");
            capture(&mut scene, &plain, out, &format!("seed-{seed}-scalar-depth2"))?;
        }
        return Ok(());
    }
    let control = capture(&mut scene, &p, out, "scalar-original")?;
    p["raytrace"] = json!({"textures":mapped});
    let normal_refusal = {
        let mut ordinary = Session::new(solidcraft_io::read_design(&bytes)?);
        ordinary.set_render_job_host(Some(CpuHost::cooperative()))?;
        ordinary.register_render_job_host(wavefront::host()?)?;
        refusal(&mut ordinary, &p, "sixteen body bindings")?
    };
    fs::write(
        out.join("verified-guards.json"),
        serde_json::to_vec_pretty(&json!({
            "same_exact_document_ordinary_host":normal_refusal,
            "33_repeated_material_bindings":synthetic_guard(&atlas_host,33,true)?,
            "35_unique_maps":synthetic_guard(&atlas_host,11,false)?,
            "49_spp":refusal(&mut scene, &{
                let mut over=p.clone();
                over["samples"]=json!(49);
                over
            }, "48 samples")?,
            "over_pixels":refusal(&mut scene, &{
                let mut over=p.clone();
                over["settings"]["width"]=json!(512);
                over["settings"]["height"]=json!(272);
                over
            }, "131072 pixels")?
        }))?,
    )?;
    let authored = capture(&mut scene, &p, out, "subset-authored-maps")?;
    assert_ne!(authored.0, control.0);
    assert_ne!(authored.1, control.1);
    fs::write(
        out.join("verified-carousel.json"),
        serde_json::to_vec_pretty(&json!({
            "true_opus_subset":true,"source_geometry_appearance_and_mesh_targets_match":true,
            "native_camera_and_lighting_are_separate_from_source":true,
            "saved_planar_local_frame_transformed_using_native_body_source_transform":true,
            "original_distinct_verified_map_sha256":atlas,"triangles":11480,"parameters":p
        }))?,
    )?;
    Ok(())
}
