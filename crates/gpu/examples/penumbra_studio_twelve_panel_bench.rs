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

fn panels() -> Vec<solidcraft_render::job::AreaLight> {
    (0..12)
        .map(|i| {
            let p = if i == 3 {
                190.
            } else if i == 10 {
                25.
            } else {
                1.8
            };
            solidcraft_render::job::AreaLight {
                center: [f64::from(i % 4) * 19. - 28.5, f64::from(i / 4) * 21. - 30., 32. + f64::from(i % 3) * 3.],
                u: [2.8, 0., 0.],
                v: [0., -2.8, 0.],
                radiance: [p, p * 0.81, p * 0.69],
            }
        })
        .collect()
}
fn options(n: u32, seed: u32) -> Result<JobOptions, serde_json::Error> {
    serde_json::from_value(json!({"samples":n,"seed":seed,"max_depth":1,"linear_exr":true,
       "lighting":{"environment":[0,0,0]}}))
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err("usage: native-panels NEW_OUTPUT all|quick".into());
    }
    let out = Path::new(&args[1]);
    fs::create_dir(out)?;
    let hw = args[2] == "all";
    if !hw && args[2] != "quick" {
        return Err("unknown evaluation profile".into());
    }
    let l = panels();
    assert!(wavefront::studio_panels_benchmark_host(vec![l[0]; 17], true).is_err());
    let mut invalid = l[0];
    invalid.radiance = [-1., 0., 0.];
    assert!(wavefront::studio_panels_benchmark_host(vec![invalid], true).is_err());
    assert!(serde_json::from_value::<JobOptions>(json!({"lighting":{"area_lights":l}})).is_err());
    let r: ImageRequest = serde_json::from_value(json!({"width":108,"height":80,"transparent_background":true,"background":[0,0,0],
       "camera":{"target":[0,0,0],"yaw":0.,"pitch":std::f64::consts::FRAC_PI_2,"distance":76,"fov":0.}}))?;
    let mut design = Session::default();
    design.execute("solid.box", &json!({"length":128,"width":128,"height":3,"corner":[-64.,-64.,-3.],"body_name":"Receiver"}))?;
    let base = product_scene::extract(&design)?;
    let u = wavefront::studio_panels_benchmark_host(l.clone(), false)?;
    let w = wavefront::studio_panels_benchmark_host(l.clone(), true)?;
    let mut nonempty = options(3, 37)?;
    nonempty.lighting = serde_json::from_value(json!({"environment":[0.05,0,0]}))?;
    assert!(w.prepare_submission(base.clone(), r.clone(), nonempty, None, CancelToken::default()).is_err());
    let mut j = 0;
    for (name, h) in [("uniform", &u), ("weighted", &w)] {
        for seed in if hw { vec![37, 211, 587, 821] } else { vec![37, 211] } {
            j += 1;
            capture(h, out, &format!("twelve-{name}-{seed}"), j, base.clone(), &r, options(24, seed)?)?;
        }
    }
    drop(u);
    drop(w);
    if hw {
        for (i, panel) in l.into_iter().enumerate() {
            let h = wavefront::studio_panels_benchmark_host(vec![panel], false)?;
            j += 1;
            capture(&h, out, &format!("twelve-panel-{i:02}"), j, base.clone(), &r, options(256, 1021 + i as u32 * 7)?)?;
        }
    }
    Ok(())
}
