//! Small native regression for C/d/F band ownership across tile boundaries.
use serde_json::json;
use solidcraft_geom::{Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront::{FilmPlan, render_linear_scanlines};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    glass_model::{Dispersion, GlassModel},
    job::{CancelToken, ImageRequest, JobOptions},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, sync::Arc};

fn scene() -> Result<ProductScene, Box<dyn Error>> {
    let points = [
        [-9., -9., -2.],
        [9., -9., -2.],
        [9., 9., -2.],
        [-9., 9., -2.],
        [-9., -9., 2.],
        [9., -9., 2.],
        [9., 9., 2.],
        [-9., 9., 2.],
    ]
    .map(|[a, b, c]| Vec3::new(a, b, c));
    let faces = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let mut mesh = Mesh::default();
    for [a, b, c] in faces.map(|f| f.map(|j| points[j])) {
        let n = (b - a).cross(c - a).normalized().unwrap();
        let k = mesh.positions.len() as u32;
        mesh.positions.extend([a, b, c]);
        mesh.normals.extend([n; 3]);
        mesh.triangles.push([k, k + 1, k + 2]);
        mesh.tri_face.push(0);
    }
    let body = ProductMesh {
        name: "Analytic dispersive plate".into(),
        color: [180; 3],
        opacity: 1.,
        surface: Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?),
        transmission: Some(
            Transmission::new(Vec3::new(0.13, 0.07, 0.02), None)?.with_model(GlassModel {
                dispersion: Some(Dispersion { abbe_number: 14. }),
                ..Default::default()
            })?,
        ),
        mesh: Arc::new(mesh),
        faces: Vec::new(),
    };
    Ok(ProductScene {
        bounds: body.mesh.bounds(),
        meshes: vec![body],
    })
}
fn render(
    s: &ProductScene,
    r: &ImageRequest,
    o: JobOptions,
    tile: [u32; 2],
) -> Result<Vec<[u32; 4]>, Box<dyn Error>> {
    let plan = FilmPlan::with_tile(r.width, r.height, o.supersampling, tile)?;
    let mut out = Vec::new();
    render_linear_scanlines(s, r, o, plan, &CancelToken::default(), |row, pixels| {
        assert_eq!(out.len(), (row * r.width) as usize);
        out.extend(pixels.iter().map(|p| p.map(f32::to_bits)));
        Ok(())
    })?;
    assert_eq!(out.len(), (r.width * r.height) as usize);
    Ok(out)
}
fn main() -> Result<(), Box<dyn Error>> {
    let scene = scene()?;
    let request: ImageRequest = serde_json::from_value(json!({
        "width":73,"height":59,"transparent_background":false,"background":[0,0,0],
        "camera":{"target":[0,0,0],"yaw":0.45,"pitch":0.91,"distance":48.,"fov":0.75}
    }))?;
    let base: JobOptions = serde_json::from_value(json!({
        "samples":6,"max_depth":8,"seed":97,"linear_exr":true,
        "lighting":{"environment":[1,0.6,0.3]}
    }))?;
    let mut control = scene.clone();
    control.meshes[0].transmission = Some(Transmission::new(Vec3::new(0.13, 0.07, 0.02), None)?);
    for scale in [1, 2] {
        let o = JobOptions {
            supersampling: scale,
            ..base
        };
        let single = render(&scene, &request, o, [request.width, request.height])?;
        let tiles = render(&scene, &request, o, [19, 17])?;
        let gray = render(&control, &request, o, [request.width, request.height])?;
        let changed = single.iter().zip(&tiles).filter(|(l, r)| l != r).count();
        let differs_from_gray = single.iter().zip(&gray).filter(|(l, r)| l != r).count();
        assert!(
            differs_from_gray > 0,
            "dispersion negative control has no visible signal"
        );
        assert_eq!(
            changed, 0,
            "{scale}x offset/tail tiles disagree on {changed} pixels"
        );
        println!(
            "{scale}x: {} identical raw pixels across layouts, {} differ from nondispersive control",
            single.len(),
            differs_from_gray
        );
    }
    Ok(())
}
