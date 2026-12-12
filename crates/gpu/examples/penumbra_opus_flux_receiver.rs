//! Native Penumbra receiver render of independently traced directional flux.
use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, time::Duration};
fn map(p: &Path) -> Result<Vec<f32>, Box<dyn Error>> {
    let bytes = fs::read(p)?;
    if bytes.len() != 128 * 128 * 4 {
        return Err("wrong map size".into());
    }
    Ok(bytes.as_chunks::<4>().0.iter().map(|p| f32::from_le_bytes(*p)).collect())
}
fn make_receiver(y: f64) -> Result<ProductScene, Box<dyn Error>> {
    let mut scene = Session::default();
    scene.execute(
        "solid.box",
        &json!({
            "length":128,"width":0.2,"height":128,"corner":[-6.,y,40.],"body_name":"Opus rotor directional receiver"
        }),
    )?;
    scene.execute("appearance.assign", &json!({"bodies":["Opus rotor directional receiver"],"color":"#ffffff","opacity":1}))?;
    Ok(product_scene::extract(&scene)?)
}
fn render(h: &ImageHost, out: &Path, key: &str, i: u64, s: ProductScene, r: &ImageRequest, p: JobOptions) -> Result<(), Box<dyn Error>> {
    let prepared = h.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = h.submit_prepared(JobId { session: 50, serial: i, generation: 1 }, 1, prepared)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{key}.png")), frame.png())?;
    fs::write(out.join(format!("{key}.exr")), frame.linear_exr().ok_or("no master")?)?;
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let argv: Vec<_> = std::env::args_os().collect();
    if argv.len() != 3 {
        return Err("usage: receiver FLUX_DIRECTORY NEW_OUTPUT_DIRECTORY".into());
    }
    let (inp, out) = (Path::new(&argv[1]), Path::new(&argv[2]));
    fs::create_dir(out)?;
    let real = make_receiver(-18.)?;
    let r: ImageRequest = serde_json::from_value(json!({"width":128,"height":128,"transparent_background":true,
       "background":[0,0,0],"camera":{"target":[58,-18,104],"yaw":0.,"pitch":0.,"distance":160.,"fov":0.}}))?;
    let p: JobOptions = serde_json::from_value(json!({"samples":12,"seed":37,"max_depth":2,"linear_exr":true,"exposure_ev":13.6,
       "lighting":{"environment":[0,0,0]}}))?;
    let read = |s: &str| map(&inp.join(format!("-18-{s}.f32")));
    let d = read("glass-direct")?;
    let t = read("glass-total")?;
    let c = read("glass-refracted")?;
    let reflected: Vec<_> = (0..t.len())
        .map(|i| {
            let v = f64::from(t[i]) - f64::from(c[i]) - f64::from(d[i]);
            assert!(v >= -4e-11);
            v.max(0.) as f32
        })
        .collect();
    let z = vec![0.; 128 * 128];
    let h = wavefront::opus_rotor_flux_receiver_host(z.clone())?;
    let deny = |scene: ProductScene, req: &ImageRequest, opts: JobOptions, expected: &str| {
        let error =
            h.prepare_submission(scene, req.clone(), opts, None, CancelToken::default()).err().expect("expected explicit refusal").to_string();
        assert!(error.contains(expected), "{error}");
        error
    };
    let mut neg = Vec::new();
    let mut back = r.clone();
    back.camera.yaw = std::f64::consts::PI;
    neg.push(deny(real.clone(), &back, p, "front-side camera"));
    neg.push(deny(make_receiver(-17.)?, &r, p, "receiver moved"));
    let mut light = p;
    light.lighting = None;
    neg.push(deny(real.clone(), &r, light, "owns all lighting"));
    light.lighting = serde_json::from_value(json!({"environment":[0,0.01,0]}))?;
    neg.push(deny(real.clone(), &r, light, "owns all lighting"));
    light.lighting =
        serde_json::from_value(json!({"environment":[0,0,0],"directional_lights":[{"direction":[0,1,0],"color":[1,1,1],"intensity":1}]}))?;
    neg.push(deny(real.clone(), &r, light, "owns all lighting"));
    assert!(wavefront::opus_rotor_flux_receiver_host(vec![0.1; 128 * 128]).is_err());
    let mut invalid = z.clone();
    invalid[17] = f32::NAN;
    assert!(wavefront::opus_rotor_flux_receiver_host(invalid).is_err());
    fs::write(out.join("negative-checks.json"), serde_json::to_vec_pretty(&neg)?)?;
    for (i, (key, flux)) in [
        ("zero", z),
        ("neutral", read("neutral-total")?),
        ("total", t),
        ("direct", d),
        ("refracted", c),
        ("reflected", reflected),
        ("replay", read("glass-total")?),
    ]
    .into_iter()
    .enumerate()
    {
        let h = wavefront::opus_rotor_flux_receiver_host(flux)?;
        render(&h, out, key, i as u64 + 1, real.clone(), &r, p)?;
    }
    Ok(())
}
