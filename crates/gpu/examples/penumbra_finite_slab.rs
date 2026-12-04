//! Native certified slab single-pass finite emitter reference.
use serde_json::json;
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
fn cuboid(lo: [f64; 3], hi: [f64; 3], color: [u8; 3]) -> ProductMesh {
    let v = [
        (0, 0, 0),
        (1, 0, 0),
        (1, 1, 0),
        (0, 1, 0),
        (0, 0, 1),
        (1, 0, 1),
        (1, 1, 1),
        (0, 1, 1),
    ]
    .map(|(x, y, z)| {
        let [a, b, c] = std::array::from_fn(|i| if [x, y, z][i] == 0 { lo[i] } else { hi[i] });
        Vec3::new(a, b, c)
    });
    let mut m = Mesh::default();
    for f in [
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
    ] {
        let p = f.map(|i| v[i]);
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalized().unwrap();
        let at = m.positions.len() as u32;
        m.positions.extend(p);
        m.normals.extend([n; 3]);
        m.triangles.push([at, at + 1, at + 2]);
        m.tri_face.push(0);
    }
    ProductMesh {
        name: "Synthetic aligned box".into(),
        mesh: Arc::new(m),
        color,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    }
}
fn scene(eta: f64, shift: f64) -> R<ProductScene> {
    let mut glass = cuboid([-30. + shift, -30., 20.], [30. + shift, 30., 32.], [0; 3]);
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, eta)?);
    glass.transmission = Some(
        Transmission::new(Vec3::new(0.025, 0.025, 0.025), None)?.with_shadow_transmission(true),
    );
    let points = [
        Vec3::new(-8., -6., 0.),
        Vec3::new(8., -6., 0.),
        Vec3::new(8., 6., 0.),
        Vec3::new(-8., 6., 0.),
    ];
    let mut q = Mesh::default();
    q.positions.extend(points);
    q.normals.extend([Vec3::new(0., 0., 1.); 4]);
    q.triangles.extend([[0, 1, 2], [0, 2, 3]]);
    q.tri_face.extend([0, 0]);
    let card = ProductMesh {
        name: "Matte receiver".into(),
        mesh: Arc::new(q),
        color: [255; 3],
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    };
    let meshes = vec![card, glass];
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { meshes, bounds })
}
fn capture(
    h: &ImageHost,
    out: &Path,
    n: u64,
    name: &str,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<Vec<u8>> {
    let prep = h.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    let task = h.submit_prepared(
        JobId {
            session: 2609,
            serial: n,
            generation: 1,
        },
        1,
        prep,
    )?;
    let st = task.wait_timeout(Duration::from_secs(75))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{name}: {st:?}");
    let res = task.frame()?.ok_or("missing frame")?;
    let exr = res.linear_exr().ok_or("missing linear master")?;
    fs::write(out.join(format!("{name}.exr")), exr)?;
    fs::write(out.join(format!("{name}.png")), res.png())?;
    Ok(exr.to_vec())
}
fn reject(h: &ImageHost, s: ProductScene, r: &ImageRequest, o: JobOptions, needle: &str) -> R<()> {
    let e = h
        .prepare_submission(s, r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("unexpected admission")?;
    assert!(e.message.contains(needle), "{e:?}");
    Ok(())
}
fn main() -> R<()> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_finite_slab NEW_OUTPUT_DIR")?;
    let out = Path::new(&arg);
    fs::create_dir(out)?;
    let narrow: ImageRequest = serde_json::from_value(
        json!({"width":160,"height":112,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":[0,0,0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":14.0,"fov":0.004}}),
    )?;
    let wide: ImageRequest = serde_json::from_value(
        json!({"width":384,"height":256,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":[0,0,0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":14.0,"fov":1.1}}),
    )?;
    let opt = |k| -> R<JobOptions> {
        let mut light = json!({"position_mm":[18.,0.,70.],"color":[1.,0.8,0.6],"intensity":50.,
            "reference_distance_mm":3.,"minimum_distance_mm":0.1});
        if k == 1 || k == 2 {
            light["cone"] = json!({"emitted_axis":if k==1 {[0.,0.,-1.]} else {[1.,0.,0.]},
                "inner_half_angle_radians":0.12,"outer_half_angle_radians":0.43});
        }
        let lighting = if k == 3 {
            json!({"environment":[0,0,0],"area_lights":[{
            "center":[0.,0.,70.],"u":[16.,0.,0.],"v":[0.,-10.,0.],"radiance":[3.,2.4,1.8]}]})
        } else {
            json!({"environment":[0,0,0],"punctual_lights":[light]})
        };
        Ok(serde_json::from_value(
            json!({"samples":48,"seed":37,"max_depth":4,"linear_exr":true,"lighting":lighting}),
        )?)
    };
    let h = wavefront::finite_slab_transmission_benchmark_host()?;
    reject(
        &h,
        scene(1.5, 30.)?,
        &narrow,
        opt(0)?,
        "parallel matte receiver",
    )?;
    let old = wavefront::host()?;
    reject(
        &old,
        scene(1.5, 0.)?,
        &narrow,
        opt(0)?,
        "unqualified straight transparent shadows",
    )?;
    for (i, label) in ["point", "spot", "off-cone", "rectangle"]
        .into_iter()
        .enumerate()
    {
        capture(
            &h,
            out,
            i as u64 + 1,
            label,
            scene(1.5, 0.)?,
            &narrow,
            opt(i)?,
        )?;
        if i != 2 {
            capture(
                &h,
                out,
                i as u64 + 5,
                &format!("{label}-wide"),
                scene(1.5, 0.)?,
                &wide,
                opt(i)?,
            )?;
        }
    }
    capture(
        &h,
        out,
        10,
        "matched-index-point",
        scene(1.0, 0.)?,
        &narrow,
        opt(0)?,
    )?;
    let mixed: JobOptions = serde_json::from_value(
        json!({"samples":48,"seed":37,"max_depth":4,"linear_exr":true,
        "lighting":{"environment":[0,0,0],"punctual_lights":[
            {"position_mm":[18.,0.,70.],"color":[1.,0.8,0.6],"intensity":50.,"reference_distance_mm":3.,"minimum_distance_mm":0.1},
            {"position_mm":[18.,0.,70.],"color":[1.,0.8,0.6],"intensity":50.,"reference_distance_mm":3.,"minimum_distance_mm":0.1,
             "cone":{"emitted_axis":[0.,0.,-1.],"inner_half_angle_radians":0.12,"outer_half_angle_radians":0.43}}
        ],"area_lights":[{"center":[0.,0.,70.],"u":[16.,0.,0.],"v":[0.,-10.,0.],"radiance":[3.,2.4,1.8]}]}}),
    )?;
    capture(&h, out, 11, "mixed", scene(1.5, 0.)?, &narrow, mixed)?;
    capture(&h, out, 12, "mixed-wide", scene(1.5, 0.)?, &wide, mixed)?;
    Ok(())
}
