//! Native multi-panel direct light proposal qualification.
use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, time::Duration};

fn capture(h: &ImageHost, out: &Path, key: &str, i: u64, s: ProductScene, r: &ImageRequest, p: JobOptions) -> Result<(), Box<dyn Error>> {
    let t = std::time::Instant::now();
    let prepared = h.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = h.submit_prepared(JobId { session: 63, serial: i, generation: 1 }, 1, prepared)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{key}.png")), frame.png())?;
    fs::write(out.join(format!("{key}.exr")), frame.linear_exr().ok_or("no linear master")?)?;
    fs::write(out.join(format!("{key}.ms")), format!("{:.3}", t.elapsed().as_secs_f64() * 1000.))?;
    Ok(())
}
fn panels(mode: &str) -> Vec<serde_json::Value> {
    if mode == "single" {
        return vec![json!({"center":[0.,-23.,27.],"u":[4.,0.,0.],"v":[0.,-4.,0.],"radiance":[140.,110.,90.]})];
    }
    let mut list = Vec::new();
    for i in 0..4 {
        let x = f64::from(i % 2) * 37. - 18.5;
        let y = f64::from(i / 2) * 29. - 25.;
        let power = if mode == "balance" {
            12.
        } else if i == 1 {
            180.
        } else if i == 3 {
            45.
        } else {
            1.8
        };
        list.push(json!({"center":[x,y,25.+f64::from(i%3)*3.],"u":[2.8,0.,0.],"v":[0.,-2.8,0.],
            "radiance":[power,(0.68+0.07*f64::from(i%4))*power,(0.92-0.09*f64::from(i%4))*power]}));
    }
    list
}
fn settings(spec: &[serde_json::Value], n: u32, seed: u32) -> Result<JobOptions, serde_json::Error> {
    serde_json::from_value(json!({"samples":n,"seed":seed,"max_depth":1,"linear_exr":true,"exposure_ev":0.0,
      "lighting":{"environment":[0,0,0],"area_lights":spec}}))
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let argv: Vec<_> = std::env::args_os().collect();
    if argv.len() != 3 {
        return Err("usage: importance NEW_OUTPUT all|quick".into());
    }
    let out = Path::new(&argv[1]);
    fs::create_dir(out)?;
    let hw = argv[2] == "all";
    if !hw && argv[2] != "quick" {
        return Err("unknown evaluation profile".into());
    }
    let mut design = Session::default();
    design.execute("solid.box", &json!({"length":128,"width":128,"height":3,"corner":[-64.,-64.,-3.],"body_name":"Neutral receiver"}))?;
    design.execute("appearance.assign", &json!({"bodies":["Neutral receiver"],"color":"#b9b9b9","opacity":1}))?;
    let scene = product_scene::extract(&design)?;
    let r: ImageRequest = serde_json::from_value(json!({"width":108,"height":80,"transparent_background":true,"background":[0,0,0],
       "camera":{"target":[0,0,0],"yaw":0.,"pitch":std::f64::consts::FRAC_PI_2,"distance":76,"fov":0.}}))?;
    let main = wavefront::host()?;
    let skill = wavefront::importance_lights_benchmark_host()?;
    let mut i = 0;
    for (name, h) in [("uniform", &main), ("weighted", &skill)] {
        i += 1;
        capture(h, out, &format!("single-{name}"), i, scene.clone(), &r, settings(&panels("single"), 16, 37)?)?;
    }
    let seeds: Vec<u32> = if hw { vec![37, 211, 587, 821] } else { vec![37, 211] };
    for mode in if hw { vec!["skew", "balance"] } else { vec!["skew"] } {
        let lights = panels(mode);
        for &seed in &seeds {
            for (name, h) in [("uniform", &main), ("weighted", &skill)] {
                i += 1;
                capture(h, out, &format!("{mode}-{name}-{seed}"), i, scene.clone(), &r, settings(&lights, 24, seed)?)?;
            }
        }
        // Independent direct-only reference: render every panel in isolation,
        // and add its linear signal. No reuse of the light-selection estimator.
        if hw {
            for (j, panel) in lights.iter().enumerate() {
                i += 1;
                capture(
                    &main,
                    out,
                    &format!("{mode}-panel-{j:02}"),
                    i,
                    scene.clone(),
                    &r,
                    settings(std::slice::from_ref(panel), 256, 1021 + j as u32 * 7)?,
                )?;
            }
        }
    }
    Ok(())
}
