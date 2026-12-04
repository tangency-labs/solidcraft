//! Synthetic precision witness for an opaque triangle that loses area only
//! under the original Float32 edge rebase. No Opus geometry is embedded.
use solidcraft_geom::{Aabb3, Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use solidcraft_viewport::Camera;
use std::{error::Error, sync::Arc, time::Duration};

fn mesh(name: &str, vertices: Vec<Vec3>, t: Vec<[u32; 3]>, color: [u8; 3]) -> ProductMesh {
    let m = Mesh {
        normals: vec![Vec3::Z; vertices.len()],
        tri_face: vec![0; t.len()],
        positions: vertices,
        triangles: t,
        ..Default::default()
    };
    ProductMesh {
        name: name.into(),
        mesh: Arc::new(m),
        color,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: Vec::new(),
    }
}
fn scene(cyclic: bool, collapsed: bool) -> ProductScene {
    let length = 1.4285714626312256;
    let a = 1.4285718202590942;
    let b = 1.4285719394683838;
    let meshes = vec![
        mesh(
            "Visible reference plane",
            vec![
                Vec3::new(-3., -3., 0.),
                Vec3::new(3., -3., 0.),
                Vec3::new(3., 3., 0.),
                Vec3::new(-3., 3., 0.),
            ],
            vec![[0, 1, 2], [0, 2, 3]],
            [217, 188, 144],
        ),
        mesh(
            "Nearly collinear opaque triangle",
            vec![
                Vec3::new(0., 0., 1.),
                Vec3::new(length, length, 1.),
                if collapsed {
                    Vec3::new(length, length + 1e-12, 1.)
                } else {
                    Vec3::new(a, b, 1.)
                },
            ],
            vec![if cyclic { [1, 2, 0] } else { [0, 1, 2] }],
            [187, 22, 179],
        ),
    ];
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |a, b| a.union(&b.mesh.bounds()));
    ProductScene { meshes, bounds }
}
fn render(
    host: &ImageHost,
    serial: u64,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> Result<(Vec<u8>, Vec<u8>), Box<dyn Error>> {
    let p = host.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    assert_eq!(p.admission().triangles, 3);
    let j = host.submit_prepared(
        JobId {
            session: 2609,
            serial,
            generation: 1,
        },
        1,
        p,
    )?;
    let st = j.wait_timeout(Duration::from_secs(30))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
    let f = j.frame()?.ok_or("missing frame")?;
    Ok((
        f.png().to_vec(),
        f.linear_exr().ok_or("missing master")?.to_vec(),
    ))
}
fn reject(
    host: &ImageHost,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> Result<(), Box<dyn Error>> {
    let e = host
        .prepare_submission(s, r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("unexpected admission")?;
    assert!(e.to_string().contains("degenerate triangle"), "{e:?}");
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    let standard = wavefront::host()?;
    let tiled = wavefront::tiled_final_host()?;
    let r = ImageRequest {
        width: 287,
        height: 151,
        transparent_background: true,
        background: [0; 3],
        camera: Camera {
            target: Vec3::ZERO,
            yaw: 0.,
            pitch: std::f64::consts::FRAC_PI_2,
            distance: 12.,
            fov: 0.,
            ..Default::default()
        },
        studio_weights: None,
        environment: None,
        textures: None,
        raytrace: None,
        integrator: Default::default(),
    };
    let o = JobOptions {
        samples: 4,
        max_depth: 2,
        seed: 37,
        linear_exr: true,
        ..Default::default()
    };
    reject(&standard, scene(false, false), &r, o)?;
    reject(&tiled, scene(false, true), &r, o)?;
    let analytic = render(&standard, 1, scene(true, false), &r, o)?;
    let admitted = render(&tiled, 1, scene(false, false), &r, o)?;
    assert!(
        analytic == admitted,
        "recovering identical corners changed the native files"
    );
    println!(
        "opaque cyclic recovery retained all three triangles and both native hashes; collapsed vertices refused"
    );
    Ok(())
}
