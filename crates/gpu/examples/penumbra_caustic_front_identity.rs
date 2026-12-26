//! Synthetic receiver identity regression. No external geometry or flux data.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use serde_json::json;
use solidcraft_geom::{Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

type R<T> = Result<T, Box<dyn Error>>;
const WIDTH: u32 = 13;
const HEIGHT: u32 = 7;

fn scene(reverse: bool) -> ProductScene {
    let lo = [-6.0, -18.0 + 1e-6, 40.0];
    let hi = [122.0, -17.8, 168.0];
    let positions = (0..8)
        .map(|mask| {
            let at = |axis: usize| if mask & (1 << axis) == 0 { lo[axis] } else { hi[axis] };
            Vec3::new(at(0), at(1), at(2))
        })
        .collect();
    let mut triangles =
        vec![[0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3], [0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6]];
    if reverse {
        triangles.reverse();
    }
    let m = Mesh { positions, triangles, ..Default::default() };
    let bounds = m.bounds();
    ProductScene {
        bounds,
        meshes: vec![ProductMesh {
            name: "Opus rotor directional receiver".into(),
            mesh: Arc::new(m),
            color: [255; 3],
            opacity: 1.0,
            surface: None,
            transmission: None,
            faces: Vec::new(),
        }],
    }
}

fn render(host: &ImageHost, out: &Path, label: &str, i: u64, y: f64, reverse: bool, opts: JobOptions) -> R<(u32, Vec<u8>)> {
    let r: ImageRequest = serde_json::from_value(json!({
        "width":WIDTH,"height":HEIGHT,"transparent_background":true,"background":[0,0,0],
        "camera":{"target":[58.0,y,104.0],"yaw":0.0,"pitch":0.0,"distance":32.0,"fov":0.0}
    }))?;
    let prepared = host.prepare_submission(scene(reverse), r, opts, None, CancelToken::default())?;
    let task = host.submit_prepared(JobId { session: 281, serial: i, generation: 1 }, 1, prepared)?;
    let st = task.wait_timeout(Duration::from_secs(30))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{label}: {st:?}");
    let frame = task.frame()?.ok_or("no frame")?;
    let rgba = image::load_from_memory_with_format(frame.png(), image::ImageFormat::Png)?.to_rgba8();
    assert_eq!(rgba.dimensions(), (WIDTH, HEIGHT));
    assert!(rgba.pixels().all(|p| p[3] == 255), "{label}: expected full coverage");
    let lit = rgba.pixels().filter(|p| p.0[..3].iter().any(|v| *v != 0)).count() as u32;
    let exr = frame.linear_exr().ok_or("no EXR")?.to_vec();
    fs::write(out.join(format!("{label}.png")), frame.png())?;
    fs::write(out.join(format!("{label}.exr")), &exr)?;
    println!("{label}: lit {lit}/{}; opaque {}/{}", WIDTH * HEIGHT, WIDTH * HEIGHT, WIDTH * HEIGHT);
    Ok((lit, exr))
}

fn main() -> R<()> {
    let mut args = std::env::args_os().skip(1);
    let output = args.next().ok_or("usage: receiver NEW_DIRECTORY fixed|baseline")?;
    let mode = args.next().ok_or("missing validation mode")?;
    let o = Path::new(&output);
    fs::create_dir(o)?;
    let p: JobOptions = serde_json::from_value(json!({"samples":4,"seed":37,"max_depth":2,"linear_exr":true,"exposure_ev":13.6,
        "lighting":{"environment":[0,0,0]}}))?;
    let target = -1042.0 - 2_f64.powi(-14);
    let zero = wavefront::opus_rotor_flux_receiver_host(vec![0.0; 128 * 128])?;
    let light = wavefront::opus_rotor_flux_receiver_host(vec![0.5 / (128 * 128) as f32; 128 * 128])?;
    let (near, _) = render(&light, o, "near", 1, -18.0, false, p)?;
    let (shift, shifted) = render(&light, o, "shift", 2, target, false, p)?;
    let (rev, reversed) = render(&light, o, "shift-reversed", 3, target, true, p)?;
    let (dark, dark_bytes) = render(&zero, o, "shift-zero", 1, target, false, p)?;
    assert_eq!(near, WIDTH * HEIGHT);
    assert_eq!(dark, 0);
    assert_eq!(shift, rev);
    assert_eq!(shifted, reversed);
    match mode.to_str() {
        Some("fixed") => {
            assert_eq!(shift, WIDTH * HEIGHT);
            assert_ne!(shifted, dark_bytes);
        }
        Some("baseline") => {
            assert_eq!(shift, 0);
            assert_eq!(shifted, dark_bytes);
        }
        _ => return Err("unknown validation mode".into()),
    }
    Ok(())
}
