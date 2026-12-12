//! Native qualification of real point/spot intent, including the authored Opus rig.
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
fn render(host: &ImageHost, out: &Path, key: &str, i: u64, s: &ProductScene, v: &ImageRequest, l: Value, sp: u32) -> R<()> {
    let opts: JobOptions = serde_json::from_value(json!({"samples":sp,"seed":37,"max_depth":2,"linear_exr":true,"exposure_ev":0.0,"lighting":l}))?;
    let ready = host.prepare_submission(s.clone(), v.clone(), opts, None, CancelToken::default())?;
    let job = host.submit_prepared(JobId { session: 50, serial: i, generation: 1 }, 1, ready)?;
    let done = job.wait_timeout(Duration::from_secs(60))?;
    if done.progress.phase != Phase::Completed {
        return Err(format!("{key}: {:?}", done.error).into());
    }
    let f = job.frame()?.ok_or("missing frame")?;
    fs::write(out.join(format!("{key}.exr")), f.linear_exr().ok_or("missing EXR")?)?;
    fs::write(out.join(format!("{key}.png")), f.png())?;
    Ok(())
}
fn fixture(c: [f64; 3], len: f64) -> R<(ProductScene, ImageRequest)> {
    let mut s = Session::default();
    let [x, y, z] = c;
    s.execute("solid.box", &json!({"length":len,"width":len,"height":2.,"corner":[x-len/2.,y-len/2.,z-2.],"body_name":"Lambert radiometer"}))?;
    s.execute(
        "appearance.assign",
        &json!({"bodies":["Lambert radiometer"],"color":"#ffffff","opacity":1.0,
    "pbr":{"metallic":0.0,"roughness":0.5,"dielectric_ior":1.0}}),
    )?;
    let r = serde_json::from_value(json!({"width":96,"height":96,"background":[0,0,0],"transparent_background":true,
       "camera":{"target":c,"yaw":0.,"pitch":std::f64::consts::FRAC_PI_2,"distance":len/0.8*0.9,"fov":0.}}))?;
    Ok((product_scene::extract(&s)?, r))
}
fn full_preflight(input: &Path, shot: &str, out: &Path, tiled: bool) -> R<()> {
    let before = fs::read(input)?;
    let mut session = Session::new(solidcraft_io::read_design(&before)?);
    let doc = session.doc.clone();
    session.register_render_job_host(if tiled { wavefront::tiled_final_host()? } else { wavefront::host()? })?;
    let scene = session.execute("render.scene", &json!({}))?;
    let inventory = scene["bodies"].as_array().ok_or("missing original inventory")?;
    assert_eq!(inventory.len(), 511);
    assert_eq!(inventory.iter().map(|r| r["triangles"].as_u64().unwrap_or(0)).sum::<u64>(), 729874);
    let setup = session.execute("render.settings.get", &json!({"name":shot}))?;
    let before_features = [("surfaces", 104), ("coats", 6), ("optics", 30)];
    for (k, v) in before_features {
        assert_eq!(setup["setup"][k].as_array().ok_or("missing authored binding")?.len(), v);
    }
    let result = match session.execute("render.preflight", &json!({"setup":shot,"experimental_executor":"wavefront_v2"})) {
        Ok(checked) => json!({"admitted":true,"reported_executor":checked["resolved"]["executor"],"render_launched":false}),
        Err(e) => json!({"admitted":false,"actual_first_refusal":e.to_string(),"render_launched":false}),
    };
    assert!(std::sync::Arc::ptr_eq(&doc, &session.doc));
    assert_eq!(before, fs::read(input)?);
    let mut result = result;
    result["untouched_input"] = true.into();
    result["authored_scene_bodies"] = 511.into();
    result["authored_scene_triangles"] = 729874.into();
    result["authored_setup"] = shot.into();
    let mut f = std::fs::OpenOptions::new().create_new(true).write(true).open(out)?;
    std::io::Write::write_all(&mut f, &serde_json::to_vec_pretty(&result)?)?;
    Ok(())
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let a = std::env::args_os().collect::<Vec<_>>();
    if a.len() == 5 && (a[1] == "--full-preflight" || a[1] == "--full-preflight-tiled") {
        return full_preflight(Path::new(&a[2]), a[3].to_str().ok_or("invalid shot name")?, Path::new(&a[4]), a[1] == "--full-preflight-tiled");
    }
    if a.len() != 4 {
        return Err("usage: penumbra_opus_punctual_lighting OPUS_SETUP.json NEW_OUT all|quick".into());
    }
    let settings: Value = serde_json::from_slice(&fs::read(&a[1])?)?;
    let rig = settings["setup"]["job"]["options"]["lighting"].clone();
    let areas = rig["area_lights"].as_array().ok_or("missing original area rig")?;
    let points = rig["punctual_lights"].as_array().ok_or("missing original point/spot rig")?;
    assert_eq!(areas.len(), 4);
    assert_eq!(points.len(), 7);
    let out = Path::new(&a[2]);
    fs::create_dir(out)?;
    let n = if a[3] == "quick" { 64 } else { 384 };
    let host = wavefront::host()?;
    let (plane, r) = fixture([0., 0., 0.], 36.)?;
    let point = |z, min, cone| {
        json!({"position_mm":[0.,0.,z],"color":[1.,0.5,0.25],"intensity":1.0,
       "reference_distance_mm":20.,"minimum_distance_mm":min,"cone":cone})
    };
    let directs = |v: Value| json!({"environment":[0,0,0],"punctual_lights":[v]});
    let none = Value::Null;
    render(&host, out, "point-20", 1, &plane, &r, directs(point(20., 1., none.clone())), 8)?;
    render(&host, out, "point-40", 2, &plane, &r, directs(point(40., 1., none.clone())), 8)?;
    let spot = json!({"emitted_axis":[0.,0.,-1.],"inner_half_angle_radians":0.18,"outer_half_angle_radians":0.5});
    render(&host, out, "spot", 3, &plane, &r, directs(point(20., 1., spot)), 8)?;
    render(&host, out, "near-cutoff", 4, &plane, &r, directs(point(10., 20., none)), 8)?;
    let mut bad = rig.clone();
    bad["directional_lights"] = json!([{"direction":[0.0,0.6,0.8],"color":[1.,1.,1.],"intensity":1.0}]);
    let cfg: JobOptions = serde_json::from_value(json!({"samples":8,"lighting":bad}))?;
    let e = host
        .prepare_submission(plane.clone(), r.clone(), cfg, None, CancelToken::default())
        .err()
        .ok_or("mixed hard directional silently ignored")?;
    assert!(e.to_string().contains("one separate hard directional light"));
    let (target, camera) = fixture([0., 0., 90.], 180.)?;
    let mut both = rig.clone();
    both["environment"] = json!([0, 0, 0]);
    let mut only_a = both.clone();
    only_a["punctual_lights"] = json!([]);
    let mut only_p = both.clone();
    only_p["area_lights"] = json!([]);
    render(&host, out, "opus-rig-combined", 5, &target, &camera, both, n)?;
    render(&host, out, "opus-rig-only-area", 6, &target, &camera, only_a, n)?;
    render(&host, out, "opus-rig-only-punctual", 7, &target, &camera, only_p, n)?;
    fs::write(
        out.join("proof.json"),
        serde_json::to_vec_pretty(&json!({"exact_original_lights":11,"receiver_fixture_only":true,
    "samples_for_combined":n,"unmixed_directional_refused":true}))?,
    )?;
    Ok(())
}
