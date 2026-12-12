//! Exact original OPUS IV coated brass and ABS occurrences in the experimental Wavefront host.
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
    use solidcraft_engine::doc::render_resources::HdrId;
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 4 {
        return Err("usage: penumbra_opus_coated_pair SUBSET.sc PROVENANCE.json NEW_OUT".into());
    }
    let bytes = fs::read(&a[1])?;
    let info: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    assert_eq!(HdrId::of(&bytes).to_string(), info["subset_sha256"].as_str().ok_or("subset sha")?);
    let mut scene = Session::new(solidcraft_io::read_design(&bytes)?);
    let original_doc = scene.doc.to_json();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    let out = Path::new(&a[3]);
    fs::create_dir(out)?;
    let inv = scene.execute("render.scene", &json!({}))?;
    assert_eq!(inv["bodies"].as_array().ok_or("native bodies")?.len(), 2);
    let meshes = solidcraft_engine::product_scene::extract(&scene)?;
    let mut brass_n = None;
    let coats = info["coats"].as_array().ok_or("coats")?;
    let cases = info["native_scene"].as_array().ok_or("native intent")?;
    assert_eq!(coats.len(), 2);
    for (i, c) in coats.iter().enumerate() {
        let w = &cases[i];
        assert_eq!(w["stable_target"], c["target"]);
        let name = w["name"].as_str().ok_or("name")?;
        let n = inv["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .position(|b| b["stable_target"] == c["target"] && b["name"] == name)
            .ok_or("exact native target")?;
        for key in ["name", "bounds", "triangles", "opacity", "face_appearances", "color"] {
            assert_eq!(inv["bodies"][n][key], w[key], "{name}:{key}");
        }
        let m = meshes.meshes.get(n).ok_or("mesh occurrence")?;
        assert_eq!(m.name, name);
        assert!(m.faces.is_empty());
        let s = m.surface.ok_or("source PBR")?;
        let wanted = &info["original_appearance"][name]["pbr"];
        assert_eq!(s.metallic(), wanted["metallic"].as_f64().ok_or("metallic")?);
        assert_eq!(s.roughness(), wanted["roughness"].as_f64().ok_or("roughness")?);
        assert_eq!(s.dielectric_ior(), wanted["dielectric_ior"].as_f64().ok_or("IOR")?);
        assert_eq!(c["coat"]["ior"], 1.5);
        if name == "Gimbal - outer brass" {
            assert_eq!(s.metallic(), 1.0);
            assert_eq!(c["coat"]["weight"], 0.35);
            assert_eq!(c["coat"]["roughness"], 0.09);
            brass_n = Some(n);
        } else {
            assert_eq!(name, "R2 - thorax ivory swept breastplates");
            assert_eq!(s.metallic(), 0.0);
            assert_eq!(c["coat"]["weight"], 0.70);
            assert_eq!(c["coat"]["roughness"], 0.12);
        }
    }
    let n = brass_n.ok_or("original brass")?;
    let mut brass = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":96,"max_depth":8,"seed":37,
         "linear_exr":true,"metal_energy_compensation":true,
         "settings":{"width":368,"height":262,"camera":{"target":[0,20,365],"yaw":-0.42,"pitch":0.55,"distance":420,"fov":0.60},"background":[15,19,32]},
         "lighting":{"environment":[0.21,0.25,0.33],"area_lights":[
            {"center":[-90,155,550],"u":[0,65,0],"v":[91,0,0],"radiance":[5.9,4.7,3.8]},
            {"center":[107,-151,497],"u":[0,50,0],"v":[52,0,0],"radiance":[2.4,3.3,4.6]},
            {"center":[87,-76,396],"u":[57,0,0],"v":[0,0,-38],"radiance":[2.0,2.4,3.3]}]}});
    let naked = capture(&mut scene, &brass, out, "brass-uncoated")?;
    brass["settings"]["coats"] = json!(coats);
    let coated = capture(&mut scene, &brass, out, "brass-coat-original")?;
    assert_ne!(naked.0, coated.0);
    assert_ne!(naked.1, coated.1);
    let mut none = brass.clone();
    for q in none["settings"]["coats"].as_array_mut().ok_or("zero controls")? {
        q["coat"]["weight"] = json!(0);
    }
    assert!(capture(&mut scene, &none, out, "brass-zero-weights")? == naked);
    let mut ivory = brass.clone();
    ivory["settings"]["camera"] = json!({"target":[61,-230,111],"yaw":0.55,"pitch":0.39,"distance":111,"fov":0.59});
    ivory["lighting"] = json!({"environment":[0.24,0.27,0.33],"area_lights":[
          {"center":[55,-195,161],"u":[0,20,0],"v":[23,0,0],"radiance":[5.2,4.7,4.0]},
          {"center":[17,-257,146],"u":[0,16,0],"v":[18,0,0],"radiance":[2.9,3.5,4.8]},
          {"center":[89,-268,120],"u":[18,0,0],"v":[0,0,-15],"radiance":[2.7,3.1,4.0]}]});
    let coat = capture(&mut scene, &ivory, out, "abs-coat-original")?;
    ivory["settings"].as_object_mut().unwrap().remove("coats");
    let plain = capture(&mut scene, &ivory, out, "abs-uncoated")?;
    assert_ne!(coat.0, plain.0);
    assert_ne!(coat.1, plain.1);
    let mut bad = brass.clone();
    bad["raytrace"] = json!({"textures":[{"body_index":n,"body_name":"Gimbal - outer brass",
        "frame":{"origin":[0,0,365],"u":[60,0,0],"v":[0,60,0]},
        "metallic_linear":"builtin://SURF-009/metallic"}]});
    let mut refusal = Vec::new();
    for command in ["render.preflight", "render.start"] {
        match scene.execute(command, &bad) {
            Err(e) if e.to_string().contains("coated conductor requires scalar metallic 1") => refusal.push(e.to_string()),
            other => return Err(format!("missing mapped coated conductor refusal: {other:?}").into()),
        }
    }
    assert_eq!(scene.doc.to_json(), original_doc);
    fs::write(
        out.join("verified-coated-pair.json"),
        serde_json::to_vec_pretty(&json!({
            "true_opus_source_positions_targets_and_coats":true,"body_count":2,"triangle_count":2240,
            "saved_coats":coats,"brass_weight_zero_byte_exact":true,"mixed_metallic_map_refused_check_start":refusal
        }))?,
    )?;
    Ok(())
}
