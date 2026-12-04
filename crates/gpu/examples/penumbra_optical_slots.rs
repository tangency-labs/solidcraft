//! Native qualification of more than four disjoint optical bodies; not authored Opus.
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
const WIDTH: u32 = 280;
const HEIGHT: u32 = 218;

fn tri(m: &mut Mesh, t: [Vec3; 3]) {
    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalized().unwrap();
    let at = m.positions.len() as u32;
    m.positions.extend(t);
    m.normals.extend([n; 3]);
    m.triangles.push([at, at + 1, at + 2]);
    m.tri_face.push(0);
}
fn center(i: usize) -> Vec3 {
    Vec3::new((i % 6) as f64 * 14. - 35., (i / 6) as f64 * 14. - 28., 0.)
}
fn body(i: usize, mesh: bool, modified: bool, overlap: bool) -> R<ProductMesh> {
    let pos = if overlap && i == 1 {
        center(0)
    } else {
        center(i)
    };
    let points = [
        [-4., -4., -2.],
        [4., -4., -2.],
        [4., 4., -2.],
        [-4., 4., -2.],
        [-4., -4., 2.],
        [4., -4., 2.],
        [4., 4., 2.],
        [-4., 4., 2.],
    ]
    .map(|[a, b, c]| pos + Vec3::new(a, b, c));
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
        let [a, b, c] = f.map(|j| points[j]);
        if mesh {
            let (ab, bc, ca) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
            for t in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                tri(&mut m, t);
            }
        } else {
            tri(&mut m, [a, b, c]);
        }
    }
    let absorption = if modified && i == 29 {
        Vec3::new(0.65, 0.02, 0.02)
    } else {
        match i % 3 {
            0 => Vec3::new(0.025, 0.13, 0.18),
            1 => Vec3::new(0.16, 0.035, 0.09),
            _ => Vec3::new(0.09, 0.08, 0.024),
        }
    };
    Ok(ProductMesh {
        name: format!("Glass witness {i:02}"),
        mesh: Arc::new(m),
        color: [180; 3],
        opacity: 1.,
        surface: Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?),
        transmission: Some(Transmission::new(absorption, None)?),
        faces: vec![],
    })
}
fn scene(n: usize, mesh: bool, modified: bool, reverse: bool, overlap: bool) -> R<ProductScene> {
    let mut m = Mesh::default();
    let [a, b, c, d] = [
        [-60., -52., -13.],
        [60., -52., -13.],
        [60., 65., -13.],
        [-60., 65., -13.],
    ]
    .map(|[a, b, c]| Vec3::new(a, b, c));
    tri(&mut m, [a, b, c]);
    tri(&mut m, [a, c, d]);
    let mut meshes = (0..n)
        .map(|i| body(i, mesh, modified, overlap))
        .collect::<R<Vec<_>>>()?;
    if reverse {
        meshes.reverse();
    }
    meshes.push(ProductMesh {
        name: "Matte receiver".into(),
        mesh: Arc::new(m),
        color: [212, 210, 204],
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    });
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { meshes, bounds })
}
fn diagonal_scene(offset: f64, optical_subject: bool, reverse: bool) -> R<ProductScene> {
    let source = [
        Vec3::ZERO,
        Vec3::new(8., 0., 0.),
        Vec3::new(0., 8., 0.),
        Vec3::new(0., 0., 8.),
    ];
    let mut scene = scene(0, true, false, false, false)?;
    for (i, (offset, scale)) in [(0., 1.), (offset, 0.1)].into_iter().enumerate() {
        let v = source.map(|p| p * scale + Vec3::new(offset, offset, offset));
        let mut m = Mesh::default();
        for f in [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]] {
            let [a, b, c] = f.map(|j| v[j]);
            let (ab, bc, ca) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
            for t in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                tri(&mut m, t);
            }
        }
        let mut shape = body(i, true, false, false)?;
        shape.mesh = Arc::new(m);
        if i == 1 && !optical_subject {
            shape.transmission = None;
            shape.surface = None;
        }
        scene.meshes.push(shape);
    }
    if reverse {
        scene.meshes.reverse();
    }
    scene.bounds = scene
        .meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(scene)
}
fn render(
    host: &ImageHost,
    out: &Path,
    n: u64,
    name: &str,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<Vec<u8>> {
    let prep = host.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    let task = host.submit_prepared(
        JobId {
            session: 2609,
            serial: n,
            generation: 1,
        },
        1,
        prep,
    )?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{name}: {st:?}");
    let res = task.frame()?.ok_or("missing frame")?;
    let exr = res.linear_exr().ok_or("missing linear master")?;
    fs::write(out.join(format!("{name}.exr")), exr)?;
    fs::write(out.join(format!("{name}.png")), res.png())?;
    Ok(exr.to_vec())
}
fn reject(
    host: &ImageHost,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
    needle: &str,
) -> R<()> {
    let e = host
        .prepare_submission(s, r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("unexpected admission")?;
    assert!(e.to_string().contains(needle), "{e:?}");
    Ok(())
}
fn main() -> R<()> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_optical_slots NEW_OUTPUT_DIR")?;
    let out = Path::new(&arg);
    fs::create_dir(out)?;
    let r: ImageRequest = serde_json::from_value(json!({"width":WIDTH,"height":HEIGHT,
        "background":[20,25,32],"transparent_background":false,
        "camera":{"target":[0,0,0],"yaw":-0.19,"pitch":1.47,"distance":158,"fov":0.65}}))?;
    let o: JobOptions = serde_json::from_value(
        json!({"samples":24,"seed":37,"max_depth":10,"linear_exr":true,
        "lighting":{"environment":[0.85,0.88,0.92]}}),
    )?;
    let host = wavefront::many_polished_optics_benchmark_host()?;
    reject(
        &wavefront::host()?,
        scene(30, true, false, false, false)?,
        &r,
        o,
        "at most four",
    )?;
    reject(
        &host,
        scene(33, true, false, false, false)?,
        &r,
        o,
        "at most 32",
    )?;
    reject(
        &host,
        scene(30, true, false, false, true)?,
        &r,
        o,
        "touching or overlapping",
    )?;
    reject(
        &wavefront::host()?,
        diagonal_scene(3.0, false, false)?,
        &r,
        o,
        "touching or overlapping",
    )?;
    reject(
        &host,
        diagonal_scene(2.4, false, false)?,
        &r,
        o,
        "touching or overlapping",
    )?;
    reject(
        &host,
        diagonal_scene(8.0 / 3.0 + 0.0001, false, false)?,
        &r,
        o,
        "cannot certify sufficient optical clearance",
    )?;
    for optical in [false, true] {
        reject(
            &host,
            diagonal_scene(1.0, optical, false)?,
            &r,
            o,
            "exterior-only components",
        )?;
    }
    let cut = render(
        &host,
        out,
        6,
        "diagonal-opaque",
        diagonal_scene(3.0, false, false)?,
        &r,
        o,
    )?;
    let cut_rev = render(
        &host,
        out,
        7,
        "diagonal-opaque-reordered",
        diagonal_scene(3.0, false, true)?,
        &r,
        o,
    )?;
    assert_eq!(
        cut, cut_rev,
        "opaque diagonal witness changed with capture order"
    );
    let pair = render(
        &host,
        out,
        8,
        "diagonal-glass",
        diagonal_scene(3.0, true, false)?,
        &r,
        o,
    )?;
    let pair_rev = render(
        &host,
        out,
        9,
        "diagonal-glass-reordered",
        diagonal_scene(3.0, true, true)?,
        &r,
        o,
    )?;
    assert_eq!(
        pair, pair_rev,
        "optical diagonal witness changed with capture order"
    );
    assert_ne!(
        cut, pair,
        "opaque and optical witness must be visibly distinct"
    );
    let a = render(
        &host,
        out,
        1,
        "mesh-30",
        scene(30, true, false, false, false)?,
        &r,
        o,
    )?;
    let b = render(
        &host,
        out,
        2,
        "mesh-30-reordered",
        scene(30, true, false, true, false)?,
        &r,
        o,
    )?;
    assert!(a == b, "slot order changed the linear master");
    let late = render(
        &host,
        out,
        3,
        "mesh-30-late-absorption",
        scene(30, true, true, false, false)?,
        &r,
        o,
    )?;
    assert!(
        a != late,
        "changing the last slot did not affect the master"
    );
    let c = render(
        &host,
        out,
        4,
        "analytic-32",
        scene(32, false, false, false, false)?,
        &r,
        o,
    )?;
    let d = render(
        &host,
        out,
        5,
        "analytic-32-reordered",
        scene(32, false, false, true, false)?,
        &r,
        o,
    )?;
    assert!(c == d, "upper analytic IDs changed with slot order");
    let sun: JobOptions = serde_json::from_value(
        json!({"samples":24,"seed":37,"max_depth":10,"linear_exr":true,
        "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.03,0.01,1.0],
          "color":[1.0,1.0,1.0],"intensity":2.4}]}}),
    )?;
    let off = scene(32, true, false, false, false)?;
    let mut marked = off.clone();
    marked.meshes[31].transmission = marked.meshes[31]
        .transmission
        .map(|x| x.with_shadow_transmission(true));
    let mut reversed = marked.clone();
    reversed.meshes[..32].reverse();
    let mut all = off.clone();
    for b in &mut all.meshes[..32] {
        b.transmission = b.transmission.map(|x| x.with_shadow_transmission(true));
    }
    let s0 = render(&host, out, 6, "shadow-32-off", off, &r, sun)?;
    let s1 = render(&host, out, 7, "shadow-32-bit31", marked.clone(), &r, sun)?;
    let reversed = render(
        &host,
        out,
        8,
        "shadow-32-bit31-reordered",
        reversed,
        &r,
        sun,
    )?;
    let all = render(&host, out, 9, "shadow-32-all", all, &r, sun)?;
    assert!(
        s0 != s1 && s1 == reversed && s1 != all,
        "upper compatibility shadow flag failed"
    );
    let mut finite = serde_json::to_value(sun)?;
    finite["lighting"] = json!({"environment":[0,0,0],"area_lights":[{"center":[0,0,90],
           "u":[15,0,0],"v":[0,15,0],"radiance":[3.0,3.0,3.0]}]});
    reject(
        &host,
        marked,
        &r,
        serde_json::from_value(finite)?,
        "directional only",
    )?;
    let (right, up, back) = r.camera.basis();
    let ray = center(29) - r.camera.eye();
    let v = (r.camera.fov * 0.5).tan();
    let h = v * WIDTH as f64 / HEIGHT as f64;
    let dist = -ray.dot(back);
    let pixel = [
        (0.5 + 0.5 * ray.dot(right) / (h * dist)) * WIDTH as f64,
        (0.5 - 0.5 * ray.dot(up) / (v * dist)) * HEIGHT as f64,
    ];
    let ray_shadow = center(31) - r.camera.eye();
    let ds = -ray_shadow.dot(back);
    let shadow_pixel = [
        (0.5 + 0.5 * ray_shadow.dot(right) / (h * ds)) * WIDTH as f64,
        (0.5 - 0.5 * ray_shadow.dot(up) / (v * ds)) * HEIGHT as f64,
    ];
    fs::write(
        out.join("fixture.json"),
        serde_json::to_vec_pretty(
            &json!({"late_slot":29,"late_center":pixel,"last_shadow_center":shadow_pixel,"last_shadow_slot":31,"area_compatibility_refused":true,
      "meshes":30,"analytics":32,"samples":o.samples,"four_slot_host_unchanged":true,"overlap_refused":true}),
        )?,
    )?;
    Ok(())
}
