//! Native combined texture and refractive transport test; experimental only.
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CpuHost, JobId, Phase};
use std::{error::Error, fs, path::Path, time::Duration};

fn capture(s: &mut Session, params: &Value, out: &Path, name: &str) -> Result<(), Box<dyn Error>> {
    let checked = s.execute("render.preflight", params)?;
    if checked["resolved"]["executor"] != wavefront::EXECUTOR_ID {
        return Err(format!("expected V2: {checked}").into());
    }
    let started = s.execute("render.start", params)?;
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let status = s.render_job_handle(id)?.wait_timeout(Duration::from_secs(120))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{name}: {:?}", status.error).into());
    }
    s.execute("render.export", &json!({"job":id,"path":out.join(format!("{name}.png")),"format":"png"}))?;
    s.execute("render.export", &json!({"job":id,"path":out.join(format!("{name}.exr")),"format":"exr"}))?;
    fs::write(out.join(format!("{name}.json")), serde_json::to_vec_pretty(&s.execute("render.status", &json!({"job":id}))?)?)?;
    Ok(())
}
fn refuse(s: &mut Session, params: &Value, expected: &str) -> Result<(), Box<dyn Error>> {
    for command in ["render.preflight", "render.start"] {
        match s.execute(command, params) {
            Err(e) if e.to_string().contains(expected) => {}
            other => return Err(format!("{command} expected {expected:?}; got {other:?}").into()),
        }
    }
    Ok(())
}
fn fresh() -> Result<Session, Box<dyn Error>> {
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    Ok(scene)
}
fn witness(maps: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let mut s = fresh()?;
    for (name, x, len) in [("First filter", 0, 16), ("Second filter", 22, 12), ("Painted target", 50, 3)] {
        s.execute("solid.box", &json!({"length":len,"width":40,"height":40,"corner":[x,0,0],"body_name":name,"operation":"new"}))?;
    }
    let tex = json!({"body_index":2,"body_name":"Painted target","base_color_srgb":maps.join("quadrant.png"),"base_color_mode":"replace",
        "frame":{"origin":[50,0,0],"u":[0,40,0],"v":[0,0,40]}});
    let mut p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":48,"max_depth":12,"seed":37,"linear_exr":true,
        "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[-0.15,0,0.9887],"color":[1,1,1],"intensity":5}]},
        "settings":{"width":73,"height":73,"camera":{"target":[20,20,20],"yaw":std::f64::consts::FRAC_PI_2,"pitch":0,"distance":96,"fov":0.22}},
        "raytrace":{"textures":[tex],"dielectrics":[
            {"body_index":0,"body_name":"First filter","boundary":"closed_box","ior":1.0,"absorption_per_mm":[0,0,0],"thickness_mm":0},
            {"body_index":1,"body_name":"Second filter","boundary":"closed_box","ior":1.0,"absorption_per_mm":[0,0,0],"thickness_mm":0}
        ]}
    });
    capture(&mut s, &p, out, "filters-clear")?;
    p["raytrace"]["dielectrics"][0]["absorption_per_mm"] = json!([0.023, 0.008, 0.0]);
    p["raytrace"]["dielectrics"][1]["absorption_per_mm"] = json!([0.005, 0.017, 0.027]);
    capture(&mut s, &p, out, "filters-tinted")?;
    let mut wrong = p.clone();
    wrong["raytrace"]["textures"][0]["body_index"] = json!(0);
    wrong["raytrace"]["textures"][0]["body_name"] = json!("First filter");
    refuse(&mut s, &wrong, "opaque bodies only")?;
    fs::write(out.join("witness-parameters.json"), serde_json::to_vec_pretty(&p)?)?;
    s.execute(
        "solid.box",
        &json!({"length":6,"width":6,"height":6,"corner":[14,17,17],
        "body_name":"Interfering support","operation":"new"}),
    )?;
    refuse(&mut s, &p, "touching or overlapping body bounds")?;
    Ok(())
}

fn beauty(maps: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let mut s = fresh()?;
    s.execute(
        "solid.box",
        &json!({"length":56,"width":46,"height":4,"corner":[0,0,0],
        "body_name":"Inlaid nickel plate","operation":"new"}),
    )?;
    s.execute(
        "appearance.assign",
        &json!({"bodies":["Inlaid nickel plate"],"color":"#3f7d8f","opacity":1.0,
        "pbr":{"metallic":1.0,"roughness":0.31,"dielectric_ior":1.5}}),
    )?;
    s.execute("sketch.create", &json!({"plane":"XY","offset":7.0,"name":"Concave glass profile"}))?;
    s.execute("sketch.line", &json!({"points":[[5,5],[45,5],[45,20],[26,20],[26,34],[5,34]],"closed":true}))?;
    s.execute("sketch.finish", &json!({}))?;
    s.execute("solid.extrude", &json!({"distance":12,"body_name":"Concave display glass"}))?;
    s.execute(
        "solid.box",
        &json!({"length":170,"width":142,"height":2,"corner":[-54,-44,-3],
        "body_name":"Presentation stage","operation":"new"}),
    )?;
    s.execute("appearance.assign", &json!({"bodies":["Presentation stage"],"color":"#34456b","opacity":1.0}))?;
    let geom = s.execute("render.scene", &json!({}))?;
    let bodies = geom["bodies"].as_array().ok_or("missing native bodies")?;
    assert_eq!(bodies[0]["name"], "Inlaid nickel plate");
    assert_eq!(bodies[1]["name"], "Concave display glass");
    assert_eq!(bodies[1]["triangles"], 20);
    assert_eq!(bodies[1]["bounds"]["min"][2], 7.0);
    fs::write(out.join("beauty-geometry.json"), serde_json::to_vec_pretty(&geom)?)?;
    let geometry_capture = solidcraft_engine::product_scene::extract(&s)?;
    let positions: Vec<_> = geometry_capture
        .meshes
        .iter()
        .map(|b| {
            json!({"name":b.name,"v":b.mesh.positions.iter().map(|v|[v.x,v.y,v.z]).collect::<Vec<_>>(),
               "triangles":b.mesh.triangles})
        })
        .collect();
    fs::write(out.join("beauty-mesh-capture.json"), serde_json::to_vec_pretty(&positions)?)?;

    let mut tex = json!({"body_index":0,"body_name":"Inlaid nickel plate","base_color_mode":"replace",
        "frame":{"origin":[0,0,4],"u":[56,0,0],"v":[0,46,0]}});
    let mut source = serde_json::Map::new();
    for (role, file) in [("base_color_srgb", "inlay.png"), ("normal_opengl", "normal-inlay.png"), ("roughness_linear", "roughness-inlay.png")] {
        let path = maps.join(file);
        let id = solidcraft_engine::doc::render_resources::HdrId::of(&fs::read(&path)?);
        source.insert(role.into(), json!({"path":path,"expected_sha256":id}));
        tex[role] = json!(format!("embedded://{id}"));
    }
    let imported = s.execute(
        "render.surface.import",
        &json!({
            "name":"OPUS optics and metal study","set":{"width":320,"height":224,"job":{"method":"gpu_path","options":{}}},
            "body_index":0,"body_name":"Inlaid nickel plate","frame":tex["frame"],"maps":source,
            "provenance":{"author":"Penumbra fixture","source":"procedural inlay test","license":"CC0-1.0"}
        }),
    )?;
    assert_eq!(imported["self_contained"], true);
    assert_eq!(imported["resources"].as_array().ok_or("saved maps")?.len(), 3);
    let design = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join("OPUS-material-and-glass-study.solidcraft"), &design)?;
    let mut s = Session::new(solidcraft_io::read_design(&design)?);
    s.set_render_job_host(Some(CpuHost::cooperative()))?;
    s.register_render_job_host(wavefront::host()?)?;
    let p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":96,"max_depth":14,"seed":37,"linear_exr":true,
        "lighting":{"environment":[0.22,0.25,0.33],"area_lights":[
         {"center":[-36,-35,68],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
         {"center":[60,54,64],"u":[0,13,0],"v":[16,0,0],"radiance":[3.5,4.5,6.0]},
         {"center":[62,-23,41],"u":[-16,0,0],"v":[0,1,7],"radiance":[2,3.8,6]}
        ]},"settings":{"width":320,"height":224,"exposure_ev":0.35,"camera":{
          "target":[28,23,7],"yaw":-0.80,"pitch":0.78,"distance":141.0,"fov":0.57}},
        "raytrace":{"textures":[tex],"dielectrics":[
            {"body_index":1,"body_name":"Concave display glass","boundary":"closed_mesh","ior":1.52,
             "absorption_per_mm":[0.012,0.0025,0.0007],"thickness_mm":0}
        ]}
    });
    fs::write(out.join("beauty-parameters.json"), serde_json::to_vec_pretty(&p)?)?;
    capture(&mut s, &p, out, "inlay-through-glass")?;
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err("usage: penumbra_mixed_optics SOURCE_MAP_DIRECTORY NEW_OUTPUT_DIRECTORY".into());
    }
    let maps = fs::canonicalize(&args[1])?;
    fs::create_dir(&args[2])?;
    let out = fs::canonicalize(&args[2])?;
    witness(&maps, &out)?;
    beauty(&maps, &out)
}
