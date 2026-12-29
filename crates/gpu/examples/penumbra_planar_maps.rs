//! Native CAD map qualification without modifying a shipping renderer.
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
fn rejects(s: &mut Session, p: &Value, part: &str) -> Result<(), Box<dyn Error>> {
    for command in ["render.preflight", "render.start"] {
        match s.execute(command, p) {
            Err(e) if e.to_string().contains(part) => (),
            o => return Err(format!("expected {part} refusal for {command}, got {o:?}").into()),
        }
    }
    Ok(())
}
fn bind() -> Value {
    json!({"body_index":0,"body_name":"Ceramic tile","base_color_mode":"replace",
           "frame":{"origin":[0,0,4],"u":[40,0,0],"v":[0,40,0]}})
}
fn finish(scene: &mut Session, color: &str, metallic: f64, roughness: f64) -> Result<(), Box<dyn Error>> {
    scene.execute(
        "appearance.assign",
        &json!({"bodies":["Ceramic tile"],"color":color,"opacity":1.0,
        "pbr":{"metallic":metallic,"roughness":roughness,"dielectric_ior":if metallic == 0.0 { 1.0 } else { 1.5 }}}),
    )?;
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 3 {
        return Err("usage: penumbra_planar_maps MAP_DIRECTORY NEW_OUTPUT_DIRECTORY".into());
    }
    let maps = fs::canonicalize(&a[1])?;
    fs::create_dir(&a[2])?;
    let out = fs::canonicalize(&a[2])?;
    let mut s = Session::default();
    s.set_render_job_host(Some(CpuHost::cooperative()))?;
    let (host, stats) = wavefront::host_layout_diagnostics(true)?;
    s.register_render_job_host(host)?;
    s.execute("solid.box", &json!({"length":40,"width":40,"height":4,"body_name":"Ceramic tile"}))?;
    finish(&mut s, "#ffffff", 0.0, 0.5)?;
    let mut p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":24,"max_depth":3,"seed":37,"linear_exr":true,
         "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.8,0,0.6],"color":[1,1,1],"intensity":3.0}]},
         "settings":{"width":73,"height":73,"camera":{"target":[20,20,4],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":60,"fov":0.0}}});
    let white = capture(&mut s, &p, &out, "white")?;
    let mut b = bind();
    b["base_color_srgb"] = json!(maps.join("quadrant.png"));
    p["raytrace"] = json!({"textures":[b]});
    let mapped = capture(&mut s, &p, &out, "base-map")?;
    p["raytrace"]["textures"][0]["flip_v"] = json!(true);
    capture(&mut s, &p, &out, "base-map-flip")?;
    p["raytrace"]["textures"][0] = bind();
    p["raytrace"]["textures"][0]["normal_opengl"] = json!(maps.join("normal-constant.png"));
    capture(&mut s, &p, &out, "normal-tilt")?;
    p["raytrace"]["textures"][0]["normal_strength"] = json!(0.0);
    let zero = capture(&mut s, &p, &out, "normal-zero")?;
    assert!(white == zero, "zero normal strength changed data");
    let mut bad = p.clone();
    bad["raytrace"]["textures"][0]["metallic_linear"] = json!(maps.join("roughness-constant.png"));
    rejects(&mut s, &bad, "pure-conductor base without face overrides")?;
    let mut bad = p.clone();
    bad["raytrace"]["textures"][0]["roughness_linear"] = json!(maps.join("roughness-constant.png"));
    rejects(&mut s, &bad, "pure conductor without face overrides")?;
    let mut bad = p.clone();
    bad["raytrace"]["textures"][0]["body_name"] = json!("not the captured body");
    rejects(&mut s, &bad, "ordinal and name")?;
    let measured = stats.snapshot()?;
    assert_eq!(measured.bvh_builds, 1);
    assert_eq!(measured.layout_hits, 4);
    assert_ne!(white.0, mapped.0);
    let mut raw = p.clone();
    raw.as_object_mut().unwrap().remove("raytrace");
    raw["lighting"] = json!({"environment":[0.12,0.12,0.12],"area_lights":[
         {"center":[20,5,45],"u":[10,0,0],"v":[0,10,0],"radiance":[3.8,3.8,3.8]}
    ]});
    finish(&mut s, "#c6a567", 1.0, 89.0 / 255.0)?;
    capture(&mut s, &raw, &out, "metal-scalar")?;
    finish(&mut s, "#c6a567", 1.0, 0.76)?;
    let mut map = bind();
    map["roughness_linear"] = json!(maps.join("roughness-constant.png"));
    raw["raytrace"] = json!({"textures":[map]});
    capture(&mut s, &raw, &out, "metal-rough-map")?;
    // A native beauty keeps the actual mapped result, not a reskinned render.
    s.execute(
        "solid.box",
        &json!({"length":144,"width":132,"height":2,"corner":[-52,-46,-3],
       "body_name":"Display surface","operation":"new"}),
    )?;
    s.execute("appearance.assign", &json!({"bodies":["Display surface"],"color":"#3f5276","opacity":1.0}))?;
    finish(&mut s, "#4f78a2", 1.0, 0.33)?;
    let mut vis = bind();
    let mut imports = serde_json::Map::new();
    let temporary = out.join("private-imports");
    fs::create_dir(&temporary)?;
    for (role, file) in [("base_color_srgb", "inlay.png"), ("normal_opengl", "normal-inlay.png"), ("roughness_linear", "roughness-inlay.png")] {
        let local = temporary.join(file);
        fs::copy(maps.join(file), &local)?;
        let digest = solidcraft_engine::doc::render_resources::HdrId::of(&fs::read(&local)?);
        imports.insert(role.into(), json!({"path":local,"expected_sha256":digest}));
        vis[role] = json!(format!("embedded://{digest}"));
    }
    let stored = s.execute(
        "render.surface.import",
        &json!({
            "name":"Penumbra planar material study","set":{"width":256,"height":176,"job":{"method":"gpu_path","options":{}}},
            "body_index":0,"body_name":"Ceramic tile","frame":vis["frame"],
            "maps":imports,"provenance":{"author":"Penumbra test fixture","source":"procedural inlay test","license":"CC0-1.0"}
        }),
    )?;
    assert_eq!(stored["self_contained"], true);
    assert_eq!(stored["resources"].as_array().ok_or("missing embedded resource receipts")?.len(), 3);
    let design = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join("material-study.solidcraft"), &design)?;
    for file in ["inlay.png", "normal-inlay.png", "roughness-inlay.png"] {
        fs::remove_file(temporary.join(file))?;
    }
    fs::remove_dir(&temporary)?;
    let mut reopened = Session::new(solidcraft_io::read_design(&design)?);
    reopened.set_render_job_host(Some(CpuHost::cooperative()))?;
    reopened.register_render_job_host(wavefront::host()?)?;
    let mut beauty = raw.clone();
    beauty["raytrace"] = json!({"textures":[vis]});
    beauty["samples"] = json!(96);
    beauty["max_depth"] = json!(10);
    beauty["settings"] = json!({"width":256,"height":176,"camera":{
        "target":[20,20,2],"yaw":-0.64,"pitch":0.77,"distance":108,"fov":0.52}});
    beauty["lighting"] = json!({"environment":[0.22,0.25,0.31],"area_lights":[
        {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
        {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]},
        {"center":[43,-25,37],"u":[-16,0,0],"v":[0,1,7],"radiance":[2,3.2,4.8]}]});
    capture(&mut reopened, &beauty, &out, "material-study")?;
    fs::write(out.join("parameters.json"), serde_json::to_vec_pretty(&beauty)?)?;

    fs::write(
        out.join("planar-map-receipt.json"),
        serde_json::to_vec_pretty(&json!({
            "base_normal_cache_receipts":measured,"zero_normal_strength_exact":true,
            "unsupported_matte_metallic_roughness_and_wrong_identity_rejected":true,
            "distinct_embedded_maps_after_reopen":3,
        }))?,
    )?;
    Ok(())
}
