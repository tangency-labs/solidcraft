//! Native HDRI exposure/rotation probe using an existing SolidCraft HDR source.
use solidcraft_geom::{Aabb3, Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{ImageRequest, JobId, JobOptions, Phase},
    lighting::environment::{EnvironmentSource, SkyGradient},
};
use solidcraft_viewport::{Camera, surface::OpaqueSurface};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

fn ball(name: &str, x: f64, metal: bool) -> Result<ProductMesh, Box<dyn Error>> {
    let slices = 40u32;
    let rings = 20u32;
    let center = Vec3::new(x, 0., 20.);
    let mut m = Mesh::default();
    for j in 0..=rings {
        let th = std::f64::consts::PI * f64::from(j) / f64::from(rings);
        for i in 0..slices {
            let ph = std::f64::consts::TAU * f64::from(i) / f64::from(slices);
            let d = Vec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos());
            m.normals.push(d);
            m.positions.push(center + d * 20.);
        }
    }
    for j in 0..rings {
        for i in 0..slices {
            let a = j * slices + i;
            let b = j * slices + (i + 1) % slices;
            let c = a + slices;
            let d = b + slices;
            if j > 0 {
                m.triangles.push([a, c, b]);
                m.tri_face.push(0);
            }
            if j + 1 < rings {
                m.triangles.push([b, c, d]);
                m.tri_face.push(0);
            }
        }
    }
    Ok(ProductMesh {
        name: name.into(),
        mesh: Arc::new(m),
        color: [255; 3],
        opacity: 1.,
        surface: if metal {
            Some(OpaqueSurface::new(
                Vec3::new(0.82, 0.84, 0.86),
                1.,
                0.105,
                1.5,
            )?)
        } else {
            None
        },
        transmission: None,
        faces: vec![],
    })
}
fn main() -> Result<(), Box<dyn Error>> {
    let mut a = std::env::args_os().skip(1);
    let hdri = fs::read(
        a.next()
            .ok_or("usage: penumbra_hdri HDR NEW_DIR [beauty]")?,
    )?;
    let out = a.next().ok_or("missing output directory")?;
    let beauty = a.next().is_some();
    let out = Path::new(&out);
    fs::create_dir(out)?;
    let meshes = vec![
        ball("White matte", -27., false)?,
        ball("Polished steel", 27., true)?,
    ];
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    let scene = ProductScene { meshes, bounds };
    let (width, height) = if beauty { (720, 432) } else { (126, 76) };
    let r = ImageRequest {
        width,
        height,
        transparent_background: true,
        background: [18, 23, 31],
        studio_weights: None,
        environment: None,
        textures: None,
        integrator: Default::default(),
        raytrace: None,
        camera: Camera {
            target: Vec3::new(0., 0., 20.),
            yaw: 0.0,
            pitch: 1.04,
            distance: 146.,
            fov: 0.68,
            ..Default::default()
        },
    };
    let o = JobOptions {
        samples: if beauty { 192 } else { 72 },
        max_depth: 3,
        linear_exr: true,
        ..Default::default()
    };
    let host = wavefront::host()?;
    let mut i = 0;
    let mut capture =
        |k: &str, env: EnvironmentSource, transparent: bool| -> Result<Vec<u8>, Box<dyn Error>> {
            let r = ImageRequest {
                environment: Some(Arc::new(env)),
                transparent_background: transparent,
                ..r.clone()
            };
            i += 1;
            let j = host.submit_with_options(
                JobId {
                    session: 2609,
                    serial: i,
                    generation: 1,
                },
                1,
                scene.clone(),
                r,
                o,
            )?;
            let status = j.wait_timeout(Duration::from_secs(60))?;
            assert_eq!(status.progress.phase, Phase::Completed, "{k}: {status:?}");
            let result = j.frame()?.ok_or("missing image")?;
            let linear = result.linear_exr().ok_or("missing raw master")?.to_vec();
            fs::write(out.join(format!("{k}.exr")), &linear)?;
            fs::write(out.join(format!("{k}.png")), result.png())?;
            Ok(linear)
        };
    let env = |r, i| EnvironmentSource::hdr(hdri.clone(), r, i, false);
    let base = capture("original", env(0., 1.)?, true)?;
    assert_ne!(
        base,
        capture("rotated-90", env(std::f64::consts::FRAC_PI_2, 1.)?, true)?
    );
    let opaque = capture("solid-backdrop", env(0., 1.)?, false)?;
    assert_eq!(
        base, opaque,
        "background composition altered the lighting/master"
    );
    capture("double-exposure", env(0., 2.)?, true)?;
    if !beauty {
        let sky = SkyGradient {
            zenith: [0.35; 3],
            horizon: [0.35; 3],
            ground: [0.35; 3],
            ..Default::default()
        };
        capture("constant-sky", EnvironmentSource::sky(sky, 0., 1.)?, true)?;
    }
    Ok(())
}
