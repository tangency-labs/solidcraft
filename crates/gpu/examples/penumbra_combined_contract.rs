//! Independent procedural benchmark of the isolated combined host.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use serde_json::{Value, json};
use solidcraft_geom::{Aabb3, Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{
        ImageHost, ImageRequest, JobId, JobOptions, Phase, ThinLens,
        textures::{BaseColorMode, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap},
    },
    texture_input::MapRole,
};
use solidcraft_viewport::Camera;
use std::{
    error::Error,
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn scene(tris: usize) -> ProductScene {
    let n = 33;
    let mut scene = ProductScene { meshes: Vec::new(), bounds: Aabb3::EMPTY };
    let side = ((tris as f64).sqrt().ceil() as usize).max(1);
    let extent = 220.;
    let spacing = extent / side as f64;
    for body in 0..n {
        let start = tris * body / n;
        let end = tris * (body + 1) / n;
        let mut mesh = Mesh::default();
        for j in start..end {
            let x = (j % side) as f64 * spacing - extent / 2.;
            let y = (j / side) as f64 * spacing - extent / 2.;
            let z = 0.17 * (0.01 * (x * x + y * y)).sin();
            let id = mesh.positions.len() as u32;
            mesh.positions.extend([Vec3::new(x, y, z), Vec3::new(x + 0.97 * spacing, y, z), Vec3::new(x, y + 0.97 * spacing, z)]);
            mesh.normals.extend([Vec3::Z; 3]);
            mesh.triangles.push([id, id + 1, id + 2]);
            mesh.tri_face.push(0);
        }
        scene.bounds = scene.bounds.union(&mesh.bounds());
        scene.meshes.push(ProductMesh {
            name: format!("panel-{body:02}"),
            mesh: Arc::new(mesh),
            color: [110 + (body * 3) as u8, 142, 179],
            opacity: 1.,
            surface: None,
            transmission: None,
            faces: Vec::new(),
        });
    }
    scene
}

fn maps(n: usize, assets: &[TextureMap]) -> Arc<RuntimeTextures> {
    Arc::new(
        RuntimeTextures::new(
            (0..n)
                .map(|i| TextureBinding {
                    body_index: i,
                    body_name: format!("panel-{i:02}"),
                    frame: PlanarFrame { origin: [0., 0., 0.], u: [140., 0., 0.], v: [0., 140., 0.] },
                    normal_strength: 1.,
                    base_color: Some(assets[i % assets.len()].clone()),
                    normal: None,
                    roughness: None,
                    metallic: None,
                    base_color_mode: BaseColorMode::Replace,
                    flip_v: false,
                })
                .collect(),
        )
        .expect("test maps must meet upstream capture limit"),
    )
}

fn reject(h: &ImageHost, s: &ProductScene, r: &ImageRequest, o: JobOptions, fragment: &str) -> Value {
    let a = h.admit(s, r, o).expect_err(fragment);
    let b = h.submit_with_options(JobId { session: 2900, serial: 999, generation: 1 }, 1, s.clone(), r.clone(), o).err().expect(fragment);
    assert!(a.to_string().contains(fragment), "Check wanted {fragment}: {a}");
    assert!(b.to_string().contains(fragment), "Start wanted {fragment}: {b}");
    json!({"check":a.to_string(),"start":b.to_string()})
}

fn frame(h: &ImageHost, s: ProductScene, r: &ImageRequest, o: JobOptions, serial: u64) -> Result<(Vec<u8>, Vec<u8>, f64), Box<dyn Error>> {
    let start = Instant::now();
    let j = h.submit_with_options(JobId { session: 2900, serial, generation: 1 }, 1, s, r.clone(), o)?;
    let result = j.wait_timeout(Duration::from_secs(120))?;
    assert_eq!(result.progress.phase, Phase::Completed, "{result:?}");
    let f = j.frame()?.ok_or("missing frame")?;
    Ok((f.png().to_vec(), f.linear_exr().ok_or("missing raw master")?.to_vec(), start.elapsed().as_secs_f64() * 1000.))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut a = std::env::args_os().skip(1);
    let inp = a.next().ok_or("map dir")?;
    let out = a.next().ok_or("new out dir")?;
    assert!(a.next().is_none());
    let inp = Path::new(&inp);
    let out = Path::new(&out);
    fs::create_dir(out)?;
    let assets = (0..7)
        .map(|i| TextureMap::new_portable(fs::read(inp.join(format!("large-{i}.png"))).unwrap(), MapRole::BaseColor))
        .collect::<Result<Vec<_>, _>>()?;
    let small = [TextureMap::new(fs::read(inp.join("small.png"))?, MapRole::BaseColor)?];
    let h = wavefront::combined_geometry_atlas_benchmark_host()?;
    let stdh = wavefront::host()?;
    let combined = h.descriptor()?;
    assert_eq!(combined.limits.max_pixels, 131_072);
    assert_eq!(combined.limits.max_scratch_bytes, 768 << 20);
    assert_eq!(stdh.descriptor()?.limits.max_pixels, 524_288);
    assert_eq!(wavefront::large_atlas_benchmark_host()?.descriptor()?.limits.max_pixels, 131_072);
    assert_eq!(wavefront::large_geometry_benchmark_host()?.descriptor()?.limits.max_pixels, 524_288);
    let mut r = ImageRequest {
        camera: Camera { target: Vec3::ZERO, yaw: 0.23, pitch: 1.04, distance: 335., fov: 0.70, ..Camera::default() },
        width: 128,
        height: 80,
        background: [8, 14, 17],
        transparent_background: true,
        studio_weights: None,
        environment: None,
        textures: Some(maps(32, &small)),
        integrator: Default::default(),
        raytrace: None,
    };
    let o = JobOptions { samples: 8, max_depth: 4, linear_exr: true, ..Default::default() };
    let exact = scene(400_000);
    let accepted = h.admit(&exact, &r, o)?;
    assert_eq!(accepted.triangles, 400_000);
    let mut reasons = json!({});
    reasons["geometry_400001"] = reject(&h, &scene(400_001), &r, o, "geometry is empty or over its admission bound");
    reasons["normal_does_not_inherit_combined"] = reject(&stdh, &exact, &r, o, "geometry is empty or over its admission bound");
    reasons["samples_49"] = reject(&h, &exact, &r, JobOptions { samples: 49, ..o }, "limited to 131072 pixels, 48 samples, and 12 bounces");
    reasons["depth_13"] = reject(&h, &exact, &r, JobOptions { max_depth: 13, ..o }, "limited to 131072 pixels, 48 samples, and 12 bounces");
    reasons["film_131328"] =
        reject(&h, &exact, &ImageRequest { width: 513, height: 256, ..r.clone() }, o, "limited to 131072 pixels, 48 samples, and 12 bounces");
    reasons["thin_lens"] = reject(
        &h,
        &exact,
        &r,
        JobOptions { lens: Some(ThinLens { aperture_radius_mm: 1., focus_distance_mm: 300. }), ..o },
        "requires opaque pinhole work",
    );
    let mut glass = exact.clone();
    glass.meshes[0].transmission = Some(solidcraft_render::transmission::Transmission::new(Vec3::ZERO, Some(1.))?);
    reasons["thin_glass"] = reject(&h, &glass, &r, o, "requires opaque pinhole work");
    drop(glass);
    reasons["bindings_33"] =
        reject(&h, &exact, &ImageRequest { textures: Some(maps(33, &small)), ..r.clone() }, o, "at most thirty-two body bindings");
    let packed = ImageRequest { textures: Some(maps(7, &assets)), ..r.clone() };
    reasons["packed_atlas"] = reject(&h, &exact, &packed, o, "packed planar atlas exceeds its 32 MiB/device binding limit");
    fs::write(
        out.join("admission.json"),
        serde_json::to_vec_pretty(&json!({"accepted":accepted,"reported_descriptor":combined,"refusals":reasons}))?,
    )?;
    let (a, b, ms) = frame(&h, exact, &r, o, 1)?;
    fs::write(out.join("synthetic-exact-400k.png"), a)?;
    fs::write(out.join("synthetic-exact-400k.exr"), b)?;
    r.textures = Some(maps(8, &small));
    let smaller = scene(8192);
    let (p0, e0, _) = frame(&stdh, smaller.clone(), &r, o, 2)?;
    let (p1, e1, _) = frame(&h, smaller, &r, o, 3)?;
    assert_eq!(p0, p1, "small PNG changed");
    assert_eq!(e0, e1, "small EXR changed");
    fs::write(
        out.join("verified.json"),
        serde_json::to_vec_pretty(
            &json!({"synthetic_not_opus":true,"triangles_completed":400000,"bindings_completed":32,"render_ms":ms,"overbound_refusals":reasons,"small_8192_bitwise_equal_png_exr":true}),
        )?,
    )?;
    Ok(())
}
