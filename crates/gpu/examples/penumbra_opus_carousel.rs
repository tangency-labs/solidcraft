//! Two exact recovered OPUS IV bodies using their original published material maps.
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
fn over_cap(out: &Path) -> Result<(), Box<dyn Error>> {
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    let ids = ["SURF-005", "SURF-006", "SURF-007", "SURF-008", "SURF-009", "SURF-010"];
    let mut bindings = Vec::new();
    for (i, id) in ids.into_iter().enumerate() {
        let name = format!("Budget sample {i}");
        let x = (i * 22) as f64;
        scene.execute(
            "solid.box",
            &json!({"length":20,"width":20,"height":3,
            "body_name":name,"corner":[x,0,0],"operation":"new"}),
        )?;
        scene.execute(
            "appearance.assign",
            &json!({"bodies":[name],"color":"#b9b9b9","opacity":1.0,
            "pbr":{"metallic":1.0,"roughness":0.45,"dielectric_ior":1.5}}),
        )?;
        let mut b = json!({"body_index":i,"body_name":name,"frame":{"origin":[x,0,3],"u":[20,0,0],"v":[0,20,0]},
            "base_color_mode":"replace","flip_v":true,"normal_strength":1.0});
        for (f, role) in [
            ("base_color_srgb", "base_color"),
            ("normal_opengl", "normal_open_gl"),
            ("roughness_linear", "roughness"),
            ("metallic_linear", "metallic"),
        ] {
            b[f] = json!(format!("builtin://{id}/{role}"));
        }
        bindings.push(b);
    }
    let input = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":4,"max_depth":2,
        "linear_exr":true,"lighting":{"environment":[0.13,0.18,0.21]},
        "settings":{"width":128,"height":80,"camera":{"target":[65,10,3],"yaw":-0.44,"pitch":0.65,"distance":190,"fov":0.75}},
        "raytrace":{"textures":bindings}});
    let mut refused = Vec::new();
    for command in ["render.preflight", "render.start"] {
        match scene.execute(command, &input) {
            Err(e) if e.to_string().contains("after compact legacy packing") => refused.push(e.to_string()),
            other => return Err(format!("{command} failed the hard atlas limit witness: {other:?}").into()),
        }
    }
    assert_eq!(refused[0], refused[1]);
    fs::write(
        out,
        serde_json::to_vec_pretty(&json!({"over_cap_rejected_check_and_start":true,
        "candidate_body_count":6,"reasons":refused}))?,
    )?;
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    use solidcraft_engine::doc::{apply_point, apply_vector, render_resources::HdrId};
    use solidcraft_kernel_api::Vec3;
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() == 3 && a[1] == "--over-cap" {
        return over_cap(Path::new(&a[2]));
    }
    if a.len() != 5 {
        return Err("usage: penumbra_opus_carousel SUBSET.sc PROVENANCE.json STARTER_EXPORTS NEW_OUT".into());
    }
    let bytes = fs::read(&a[1])?;
    assert!(bytes.len() < (1 << 20));
    let info: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    assert_eq!(HdrId::of(&bytes).to_string(), info["subset_sha256"].as_str().ok_or("subset sha")?);
    let doc = solidcraft_io::read_design(&bytes)?;
    let mut scene = Session::new(doc);
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    let out = Path::new(&a[4]);
    fs::create_dir(out)?;
    let inv = scene.execute("render.scene", &json!({}))?;
    assert_eq!(inv["bodies"].as_array().ok_or("native rows")?.len(), 2);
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
        assert!(m.surface.is_some_and(|s| s.metallic() == 1.0));
        assert_eq!(m.faces.len(), 0);
        let placement = &world.body(name).ok_or("exact world target")?.source_transform;
        let local = &p["local_frame"];
        // Same coordinate and flip convention as the built-in saved binding resolver.
        let frame = json!({"origin":arr(apply_point(placement,point(&local["origin"])?)),
                         "u":arr(apply_vector(placement,point(&local["u"])?)),
                         "v":arr(apply_vector(placement,point(&local["v"])?))});
        let id = p["source"]["id"].as_str().ok_or("catalog id")?;
        assert!(["SURF-009", "SURF-010"].contains(&id));
        let mut wire = json!({"body_index":n,"body_name":name,"base_color_mode":"replace","flip_v":true,
                            "frame":frame,"normal_strength":p["normal_strength"]});
        for (field, role, sha) in [
            ("base_color_srgb", "base_color", "base_color_sha256"),
            ("normal_opengl", "normal_open_gl", "normal_sha256"),
            ("roughness_linear", "roughness", "roughness_sha256"),
            ("metallic_linear", "metallic", "metallic_sha256"),
        ] {
            let resource = Path::new(&a[3]).join(id).join(format!("{role}.png"));
            let observed = HdrId::of(&fs::read(resource)?).to_string();
            assert_eq!(observed, p["source"][sha].as_str().ok_or("expected digest")?);
            atlas.insert(observed);
            wire[field] = json!(format!("builtin://{id}/{role}"));
        }
        mapped.push(wire);
    }
    assert_eq!(mapped.len(), 2);
    assert_eq!(atlas.len(), 7);
    let mut p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":96,"max_depth":8,"seed":37,
         "linear_exr":true,"metal_energy_compensation":true,
         "settings":{"width":368,"height":280,"camera":{"target":[-340,25,210],"yaw":-0.31,"pitch":0.26,"distance":520,"fov":0.53},"background":[13,17,29]},
         "lighting":{"environment":[0.19,0.22,0.30],"area_lights":[
            {"center":[-450,-135,350],"u":[0,74,0],"v":[91,0,0],"radiance":[5.1,4.0,3.2]},
            {"center":[-220,16,334],"u":[0,62,0],"v":[50,0,0],"radiance":[3.2,4.4,6.1]},
            {"center":[-287,-110,146],"u":[59,0,0],"v":[0,0,47],"radiance":[2.8,3.2,4.2]}]}});
    let control = capture(&mut scene, &p, out, "scalar-original")?;
    p["raytrace"] = json!({"textures":mapped});
    let authored = capture(&mut scene, &p, out, "carousel-authored-maps")?;
    assert_ne!(authored.0, control.0);
    assert_ne!(authored.1, control.1);
    fs::write(
        out.join("verified-carousel.json"),
        serde_json::to_vec_pretty(&json!({
            "true_opus_subset":true,"source_geometry_appearance_and_mesh_targets_match":true,
            "saved_planar_local_frame_transformed_using_native_body_source_transform":true,
            "original_distinct_verified_map_sha256":atlas,"triangles":4128,"parameters":p
        }))?,
    )?;
    Ok(())
}
