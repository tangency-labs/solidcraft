//! Native check of the Tiled Final automatic numeric frame. Synthetic CAD
//! mesh, submitted through the normal ImageHost and encoded as PNG/EXR.
use serde_json::json;
use solidcraft_geom::{Aabb3, Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, sync::Arc, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn scene() -> ProductScene {
    let v = |x, y| Vec3::new(x, y, 0.0);
    let mesh = Mesh {
        positions: vec![
            v(0., 0.),
            v(1., 0.),
            v(0., 1e-6),
            v(-50., 350.),
            v(50., 350.),
            v(0., 460.),
        ],
        triangles: vec![[0, 1, 2], [3, 4, 5]],
        ..Mesh::default()
    };
    let bounds: Aabb3 = mesh.bounds();
    ProductScene {
        meshes: vec![ProductMesh {
            name: "Synthetic CAD mesh".into(),
            mesh: Arc::new(mesh),
            color: [210, 80, 30],
            opacity: 1.0,
            surface: None,
            transmission: None,
            faces: vec![],
        }],
        bounds,
    }
}

fn capture(
    host: &ImageHost,
    request: &ImageRequest,
    options: JobOptions,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let prepared = host.prepare_submission(
        scene(),
        request.clone(),
        options,
        None,
        CancelToken::default(),
    )?;
    let task = host.submit_prepared(
        JobId {
            session: 501,
            serial: 1,
            generation: 1,
        },
        1,
        prepared,
    )?;
    let status = task.wait_timeout(Duration::from_secs(60))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("native capture failed: {:?}", status.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    Ok((
        frame.png().to_vec(),
        frame.linear_exr().ok_or("no EXR")?.to_vec(),
    ))
}

fn visible_pixels(exr: &[u8], width: usize, height: usize) -> usize {
    // The native linear master uses uncompressed A/B/G/R scanlines.
    let stride = 8 + width * 16;
    exr[exr.len() - height * stride..]
        .chunks_exact(stride)
        .enumerate()
        .map(|(y, row)| {
            let word = |i| u32::from_le_bytes(row[i..i + 4].try_into().unwrap());
            assert_eq!((word(0) as usize, word(4) as usize), (y, width * 16));
            (0..width)
                .filter(|x| {
                    let v = f32::from_bits(word(8 + x * 4));
                    assert!((0.0..=1.0).contains(&v));
                    v > 0.0
                })
                .count()
        })
        .sum()
}

fn main() -> Result<()> {
    let target = Vec3::new(0.0, 400.0, 0.0);
    let request: ImageRequest = serde_json::from_value(json!({
        "width": 64, "height": 48, "transparent_background":true,"background":[0,0,0],
        "camera":{"target":[target.x,target.y,target.z],"yaw":0.0,
                  "pitch":std::f64::consts::FRAC_PI_2,"distance":160.0,"fov":0.0}
    }))?;
    let options = serde_json::from_value(json!({
        "samples":4,"seed":37,"max_depth":2,"linear_exr":true,
        "lighting":{"environment":[0.1,0.1,0.1],"area_lights":[
            {"center":[0,400,40],"u":[5,0,0],"v":[0,-5,0],"radiance":[5,5,5]}
        ]}
    }))?;
    let fixed_bad = wavefront::tiled_final_host_with_fixed_origin(target)?;
    let rejected = fixed_bad.prepare_submission(
        scene(),
        request.clone(),
        options,
        None,
        CancelToken::default(),
    );
    assert!(
        matches!(rejected, Err(ref e) if e.to_string().contains("cannot preserve opaque triangle area"))
    );
    drop(fixed_bad);
    let automatic = capture(&wavefront::tiled_final_host()?, &request, options)?;
    let explicit = capture(
        &wavefront::tiled_final_host_with_fixed_origin(Vec3::ZERO)?,
        &request,
        options,
    )?;
    assert_eq!(
        automatic, explicit,
        "camera or lighting was bound to the wrong GPU frame"
    );
    let covered = visible_pixels(&automatic.1, 64, 48);
    assert!(
        (1..64 * 48).contains(&covered),
        "scene and background must both be visible"
    );
    println!(
        "fixed bad frame refused; automatic and fixed-zero frames are identical (PNG {}, EXR {}, pixels with coverage {covered})",
        automatic.0.len(),
        automatic.1.len()
    );
    Ok(())
}
