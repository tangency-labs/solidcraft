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
        return Err("usage: penumbra_metalness_map MAP_DIRECTORY NEW_OUTPUT_DIRECTORY".into());
    }
    let maps = fs::canonicalize(&a[1])?;
    fs::create_dir(&a[2])?;
    let out = fs::canonicalize(&a[2])?;
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    scene.execute("solid.box", &json!({"length":40,"width":40,"height":4,"body_name":"Ceramic tile"}))?;
    let color = "#c6a567";
    let roughness = 0.6;
    let base = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":24,"max_depth":1,
        "seed":37,"linear_exr":true,"metal_energy_compensation":true,
        "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.48,0,0.8772684879],"color":[1,0.9,0.8],"intensity":2.2}]},
        "settings":{"width":73,"height":73,"camera":{"target":[20,20,4],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":60,"fov":0.0}}});
    let binding = |file: &str| {
        let mut b = bind();
        b["metallic_linear"] = json!(maps.join(file));
        b
    };
    let mut spatial = base.clone();
    finish(&mut scene, color, 0.0, roughness)?;
    let matte = capture(&mut scene, &base, &out, "direct-matte")?;
    let mut rejected = base.clone();
    rejected["raytrace"] = json!({"textures":[binding("metal50.png")]});
    rejects(&mut scene, &rejected, "pure-conductor base without face overrides")?;
    finish(&mut scene, color, 1.0, roughness)?;
    let metal = capture(&mut scene, &base, &out, "direct-metal")?;
    spatial["raytrace"] = json!({"textures":[binding("metal0.png")]});
    assert!(capture(&mut scene, &spatial, &out, "direct-zero")? == matte, "zero is not the direct matte endpoint");
    spatial["raytrace"] = json!({"textures":[binding("metal100.png")]});
    assert!(capture(&mut scene, &spatial, &out, "direct-one")? == metal, "white is not the direct conductor endpoint");
    spatial["raytrace"] = json!({"textures":[binding("metal50.png")]});
    capture(&mut scene, &spatial, &out, "direct-gray")?;
    spatial["raytrace"] = json!({"textures":[binding("metal-bands.png")]});
    capture(&mut scene, &spatial, &out, "direct-bands")?;

    let mut environment = base.clone();
    environment["samples"] = json!(96);
    environment["max_depth"] = json!(3);
    environment["settings"]["width"] = json!(57);
    environment["settings"]["height"] = json!(57);
    environment["lighting"] = json!({"environment":[0.23,0.36,0.56]});
    for seed in [37, 791, 65_539] {
        environment["seed"] = json!(seed);
        let mut mapped = environment.clone();
        finish(&mut scene, color, 0.0, roughness)?;
        let d = capture(&mut scene, &environment, &out, &format!("indirect-{seed}-matte"))?;
        finish(&mut scene, color, 1.0, roughness)?;
        let c = capture(&mut scene, &environment, &out, &format!("indirect-{seed}-metal"))?;
        mapped["raytrace"] = json!({"textures":[binding("metal50.png")]});
        capture(&mut scene, &mapped, &out, &format!("indirect-{seed}-gray"))?;
        if seed == 37 {
            mapped["raytrace"] = json!({"textures":[binding("metal0.png")]});
            assert!(capture(&mut scene, &mapped, &out, "indirect-zero")? == d);
            mapped["raytrace"] = json!({"textures":[binding("metal100.png")]});
            assert!(capture(&mut scene, &mapped, &out, "indirect-one")? == c);
        }
    }

    scene.execute(
        "solid.box",
        &json!({"length":118,"width":108,"height":3,"corner":[-39,-34,-3],
        "body_name":"Display surface","operation":"new"}),
    )?;
    scene.execute("appearance.assign", &json!({"bodies":["Display surface"],"color":"#3f5276","opacity":1.0}))?;
    finish(&mut scene, "#568fa8", 1.0, 0.43)?;
    let mut b = bind();
    let mut imports = serde_json::Map::new();
    let temp = out.join("imports");
    fs::create_dir(&temp)?;
    for (role, file) in [
        ("base_color_srgb", "inlay.png"),
        ("normal_opengl", "normal-inlay.png"),
        ("roughness_linear", "roughness-inlay.png"),
        ("metallic_linear", "metal-pattern.png"),
    ] {
        let local = temp.join(file);
        fs::copy(maps.join(file), &local)?;
        let digest = solidcraft_engine::doc::render_resources::HdrId::of(&fs::read(&local)?);
        imports.insert(role.into(), json!({"path":local,"expected_sha256":digest}));
        b[role] = json!(format!("embedded://{digest}"));
    }
    let retained = scene.execute(
        "render.surface.import",
        &json!({
            "name":"Penumbra four-map metalness study","set":{"width":300,"height":210,"job":{"method":"gpu_path","options":{}}},
            "body_index":0,"body_name":"Ceramic tile","frame":b["frame"],"maps":imports,
            "provenance":{"author":"Penumbra fixture","source":"procedural inlay test","license":"CC0-1.0"}
        }),
    )?;
    assert_eq!(retained["self_contained"], true);
    assert_eq!(retained["resources"].as_array().ok_or("missing four retained resources")?.len(), 4);
    let design = solidcraft_io::write_design_container(&scene.doc)?;
    fs::write(out.join("metalness-study.solidcraft"), &design)?;
    for file in ["inlay.png", "normal-inlay.png", "roughness-inlay.png", "metal-pattern.png"] {
        fs::remove_file(temp.join(file))?;
    }
    fs::remove_dir(&temp)?;
    let mut reopened = Session::new(solidcraft_io::read_design(&design)?);
    reopened.set_render_job_host(Some(CpuHost::cooperative()))?;
    reopened.register_render_job_host(wavefront::host()?)?;
    let mut beauty = base.clone();
    beauty["settings"] = json!({"width":300,"height":210,"camera":{
        "target":[20,20,2],"yaw":-0.64,"pitch":0.77,"distance":104,"fov":0.52}});
    beauty["samples"] = json!(96);
    beauty["max_depth"] = json!(8);
    beauty["lighting"] = json!({"environment":[0.22,0.25,0.31],"area_lights":[
       {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
       {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]},
       {"center":[43,-25,37],"u":[-16,0,0],"v":[0,1,7],"radiance":[2,3.2,4.8]}
    ]});
    beauty["raytrace"] = json!({"textures":[b]});
    capture(&mut reopened, &beauty, &out, "material-study")?;
    beauty["raytrace"]["textures"][0].as_object_mut().unwrap().remove("metallic_linear");
    capture(&mut reopened, &beauty, &out, "material-control-all-metal")?;
    fs::write(
        out.join("receipt.json"),
        serde_json::to_vec_pretty(&json!({
            "endpoint_png_exr_exact_direct_and_indirect":true,"matte_metalmap_refused_check_and_start":true,
            "embedded_maps_reopened":4,"indirect_seeds":[37,791,65_539],"base_roughness":roughness,
            "transport":"existing Lambert + GGX conductor, not a dielectric lobe"
        }))?,
    )?;
    Ok(())
}
