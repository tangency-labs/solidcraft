//! Independent disjoint-volume acceptance through the experimental CAD image host.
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
fn box_at(scene: &mut Session, label: &str, y: f64, depth: f64) -> Result<(), Box<dyn Error>> {
    scene.execute(
        "solid.box",
        &json!({
            "length":depth, "width":45, "height":18, "corner":[y, 0, 0],
            "body_name":label, "operation":"new"
        }),
    )?;
    Ok(())
}
fn bind(label: &str, index: usize, extinction: [f64; 3]) -> Value {
    json!({"body_index":index, "body_name":label, "boundary":"closed_box",
           "ior":1.0, "absorption_per_mm":extinction, "thickness_mm":0})
}
fn params(dielectrics: Vec<Value>) -> Value {
    json!({
        "progressive":true, "experimental_executor":"wavefront_v2", "samples":12,
        "max_depth":12, "seed":37, "linear_exr":true,
        "lighting":{"environment":[1.0,1.0,1.0]},
        "settings":{"width":25,"height":25,"camera":{
            "target":[16.0,22.5,9.0],"yaw":std::f64::consts::FRAC_PI_2,"pitch":0.0,"distance":125.0,"fov":0.17}},
        "raytrace":{"dielectrics":dielectrics}
    })
}
fn scene() -> Result<Session, Box<dyn Error>> {
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    Ok(scene)
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let output = std::env::args_os().nth(1).ok_or("usage: penumbra_multi_optics NEW_OUTPUT_DIR")?;
    fs::create_dir(&output)?;
    let out = fs::canonicalize(output)?;
    let mut s = scene()?;
    let specs = [
        ("Amber slab", 0.0, 32.0, [0.031, 0.004, 0.001]),
        ("Azure slab", 40.0, 20.0, [0.002, 0.023, 0.036]),
        ("Green slab", 70.0, 9.0, [0.011, 0.002, 0.005]),
        ("Magenta slab", 85.0, 11.0, [0.004, 0.008, 0.003]),
    ];
    let mut bindings = Vec::new();
    for (index, (label, y, depth, extinction)) in specs.into_iter().enumerate() {
        box_at(&mut s, label, y, depth)?;
        bindings.push(bind(label, index, extinction));
        if index == 0 {
            capture(&mut s, &params(bindings.clone()), &out, "one")?;
        }
        if index == 1 {
            capture(&mut s, &params(bindings.clone()), &out, "two")?;
        }
    }
    let clear = specs.into_iter().enumerate().map(|(index, (label, ..))| bind(label, index, [0.0; 3])).collect();
    capture(&mut s, &params(clear), &out, "four-clear")?;
    capture(&mut s, &params(bindings.clone()), &out, "four")?;
    let mut light = params(bindings.clone());
    light["lighting"]["area_lights"] = json!([{"center":[90.0,22.5,9.0],"u":[0,1,0],"v":[0,0,1],"radiance":[1,1,1]}]);
    refuse(&mut s, &light, "rectangular light bounds disjoint")?;
    let mut mismatched = params(bindings.clone());
    mismatched["raytrace"]["dielectrics"][3]["ior"] = json!(1.52);
    mismatched["raytrace"]["dielectrics"][3]["model"] = json!({"dispersion":{"abbe_number":24.0}});
    mismatched["samples"] = json!(11);
    refuse(&mut s, &mismatched, "sample count divisible by three")?;
    box_at(&mut s, "Fifth slab", 101.0, 2.0)?;
    bindings.push(bind("Fifth slab", 4, [0.01; 3]));
    refuse(&mut s, &params(bindings), "at most four")?;

    let mut s = scene()?;
    let mut reversed = Vec::new();
    for (index, (label, y, depth, extinction)) in specs.into_iter().rev().enumerate() {
        box_at(&mut s, label, y, depth)?;
        reversed.push(bind(label, index, extinction));
    }
    capture(&mut s, &params(reversed), &out, "four-reversed")?;

    let mut s = scene()?;
    box_at(&mut s, "First touching", 0.0, 32.0)?;
    box_at(&mut s, "Second touching", 32.0, 20.0)?;
    refuse(
        &mut s,
        &params(vec![bind("First touching", 0, [0.01; 3]), bind("Second touching", 1, [0.01; 3])]),
        "touching or overlapping body bounds",
    )?;

    // Separate authored display scene with two IORs, one polished, one frosted.
    let mut s = scene()?;
    for (name, x) in [("Sapphire glass", -27.0), ("Gold glass", 27.0)] {
        s.execute(
            "solid.box",
            &json!({"length":18,"width":44,"height":31,"corner":[-9,x-22.0,0],
            "body_name":name,"operation":"new"}),
        )?;
    }
    s.execute(
        "solid.box",
        &json!({"length":170,"width":140,"height":2,"corner":[-85,-69,-3],
        "body_name":"Slate stage","operation":"new"}),
    )?;
    s.execute("appearance.assign", &json!({"bodies":["Slate stage"],"color":"#3f5276","opacity":1.0}))?;
    let mut a = bind("Sapphire glass", 0, [0.038, 0.008, 0.001]);
    a["ior"] = json!(1.53);
    let mut b = bind("Gold glass", 1, [0.001, 0.014, 0.046]);
    b["ior"] = json!(1.46);
    b["model"] = json!({"roughness":0.22});
    let mut beauty = params(vec![a, b]);
    beauty["samples"] = json!(48);
    beauty["settings"] = json!({"width":256,"height":176,"camera":{
        "target":[0,0,13],"yaw":1.12,"pitch":0.37,"distance":150,"fov":0.56}});
    beauty["lighting"] = json!({"environment":[0.26,0.26,0.28],"area_lights":[
         {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
         {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]}]});
    capture(&mut s, &beauty, &out, "two-finishes")?;
    fs::write(out.join("parameters.json"), serde_json::to_vec_pretty(&beauty)?)?;
    fs::write(out.join("OPUS-Optics-Study.solidcraft"), solidcraft_io::write_design_container(&s.doc)?)?;
    Ok(())
}
