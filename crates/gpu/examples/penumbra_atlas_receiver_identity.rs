//! Native fixture for accepted front faces whose packed plane rounds away
//! from the canonical atlas plane. No authored project or external map.
use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CancelToken, JobId, Phase};
use std::{error::Error, time::Duration};

fn main() -> Result<(), Box<dyn Error>> {
    let (width, height) = (24, 24);
    let req: solidcraft_render::job::ImageRequest = serde_json::from_value(json!({
        "width":width,"height":height,"background":[0,0,0],"transparent_background":true,
        "camera":{"target":[58.0,-1042.0000605,104.0],"yaw":0.0,"pitch":0.0,"distance":32.0,"fov":0.3}
    }))?;
    let options = serde_json::from_value(json!({
        "samples":1,"max_depth":2,"seed":45,"linear_exr":true,"lighting":{"environment":[0,0,0]}
    }))?;
    let target_y = -1042.0000605_f64;
    let canonical_y = -18.0_f64;
    let moved_y = canonical_y + 1e-6;
    assert!(((moved_y - target_y) as f32 - (canonical_y - target_y) as f32).abs() > 0.00005);
    let mut positive = Vec::new();
    for (i, y) in [canonical_y, moved_y].into_iter().enumerate() {
        let mut session = Session::default();
        session.execute(
            "solid.box",
            &json!({
                "length":128,"width":0.2,"height":128,"corner":[-6.,y,40.],
                "body_name":"Opus rotor directional receiver"
            }),
        )?;
        session.execute(
            "appearance.assign",
            &json!({"bodies":["Opus rotor directional receiver"],"color":"#ffffff","opacity":1}),
        )?;
        let scene = product_scene::extract(&session)?;
        for (lit, flux) in [(false, 0_f32), (true, 1.0 / 16384.0)] {
            let host = wavefront::opus_rotor_flux_receiver_host(vec![flux; 16384])?;
            let work = host.submit_prepared(
                JobId {
                    session: 712,
                    serial: 1 + 2 * i as u64 + u64::from(lit),
                    generation: 1,
                },
                1,
                host.prepare_submission(
                    scene.clone(),
                    req.clone(),
                    options,
                    None,
                    CancelToken::default(),
                )?,
            )?;
            let status = work.wait_timeout(Duration::from_secs(60))?;
            assert_eq!(
                status.progress.phase,
                Phase::Completed,
                "{:?}",
                status.error
            );
            let frame = work.frame()?.ok_or("missing receiver frame")?;
            let exr = frame.linear_exr().ok_or("missing receiver EXR")?;
            let stride = 8 + width * 16;
            let mut covered = 0;
            let mut lit_pixels = 0;
            let mut residual = 0.0_f32;
            for row in exr[exr.len() - height * stride..].chunks_exact(stride) {
                let read = |j| f32::from_le_bytes(row[8 + 4 * j..12 + 4 * j].try_into().unwrap());
                for x in 0..width {
                    let alpha = read(x);
                    assert!(alpha == 0.0 || alpha == 1.0);
                    covered += usize::from(alpha == 1.0);
                    for c in 1..4 {
                        let v = read(c * width + x);
                        let expected = alpha * flux / std::f32::consts::PI;
                        residual = residual.max((v - expected).abs());
                        if c == 3 && v > 0.0 {
                            lit_pixels += 1;
                        }
                    }
                }
            }
            println!(
                "atlas displacement {i}, lit {lit}: {covered} covered, {lit_pixels} lit, residual {residual}"
            );
            assert!(
                covered > 0 && residual < 5e-10 && lit_pixels == if lit { covered } else { 0 },
                "fixture irradiance was lost or assigned to the wrong surface"
            );
            if lit {
                positive.push(exr.to_vec());
            }
        }
    }
    assert_eq!(positive[0], positive[1]);
    Ok(())
}
