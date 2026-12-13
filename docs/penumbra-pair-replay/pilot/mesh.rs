//! Native optical ownership test for genuinely overlapping closed boxes.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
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
    let v = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)].map(|(x, y, z)| {
        let [a, b, c] = std::array::from_fn(|i| if [x, y, z][i] == 0 { lo[i] } else { hi[i] });
        Vec3::new(a, b, c)
    });
    let mut m = Mesh::default();
    for f in [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]] {
        let p = f.map(|i| v[i]);
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalized().unwrap();
        let t=(p[0]+p[1]+p[2])*(1.0/3.0);
        for x in [[p[0],p[1],t],[p[1],p[2],t],[p[2],p[0],t]] {
            let at=m.positions.len() as u32;m.positions.extend(x);
            m.normals.extend([n;3]);m.triangles.push([at,at+1,at+2]);m.tri_face.push(0);
        }
    }
    ProductMesh { name: "Synthetic aligned box".into(), mesh: Arc::new(m), color, opacity: 1., surface: None, transmission: None, faces: vec![] }
}
fn scene(stop: Option<ProductMesh>, reverse: bool, ior: f64) -> R<ProductScene> {
    let mut g = cuboid([-4., -3., -4.], [4., 4., 4.], [0; 3]);
    g.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    g.transmission = Some(Transmission::new(Vec3::new(0.25, 0.5, 1.0), None)?);
    let mut meshes = vec![g];
    meshes.extend(stop);
    if reverse {
        meshes.reverse();
    }
    let bounds = meshes.iter().fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { meshes, bounds })
}
fn capture(h: &ImageHost, out: &Path, n: u64, name: &str, s: ProductScene, r: &ImageRequest, o: JobOptions) -> R<Vec<u8>> {
    eprintln!("scene {name}"); let start=std::time::Instant::now();
    let prep = h.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    eprintln!("prep_us {}",start.elapsed().as_micros());
    let task = h.submit_prepared(JobId { session: 2609, serial: n, generation: 1 }, 1, prep)?;
    let st = task.wait_timeout(Duration::from_secs(75))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{name}: {st:?}");
    eprintln!("render_us {}",start.elapsed().as_micros());
    let res = task.frame()?.ok_or("missing frame")?;
    let exr = res.linear_exr().ok_or("missing linear master")?;
    fs::write(out.join(format!("{name}.exr")), exr)?;
    fs::write(out.join(format!("{name}.png")), res.png())?;
    Ok(exr.to_vec())
}
fn view(target: [f64; 3], yaw: f64, distance: f64, fov: f64, width: u32, height: u32) -> R<ImageRequest> {
    Ok(serde_json::from_value(json!({"width":width,"height":height,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":target,"yaw":yaw,"pitch":0.0,"distance":distance,"fov":fov}}))?)
}

fn main() -> R<()> {
    let arg = std::env::args_os().nth(1).ok_or("usage: penumbra_crossing_contact NEW_OUTPUT_DIR")?;
    let out = Path::new(&arg);
    fs::create_dir(out)?;
    let front = view([0.; 3], 0., 5., 0.001, 128, 96)?;
    let rear = view([0.; 3], std::f64::consts::PI, 8., 0.001, 128, 96)?;
    let oblique = view([1.5, 0., 0.], 0.5_f64.atan(), 5. * 1.25_f64.sqrt(), 0.001, 128, 96)?;
    let overview = view([0.; 3], 0., 14., 0.8, 192, 128)?;
    let o: JobOptions = serde_json::from_value(json!({"samples":32,"seed":21027,"max_depth":8,"linear_exr":true,
       "lighting":{"environment":[1.,1.,1.]}}))?;
    let shape = cuboid([-2., 0., -2.], [2., 6., 2.], [0; 3]);
    let h = wavefront::tiled_final_host()?;
    for (n,(label,r)) in [("front",&front),("rear",&rear),("edge",&oblique),("wide",&overview)].into_iter().enumerate(){
        capture(&h,out,n as u64+1,label,scene(Some(shape.clone()),false,1.)?,r,o)?;
    }
    let y=capture(&h,out,6,"reverse",scene(Some(shape.clone()),true,1.)?,&front,o)?;
    eprintln!("reverse_equal {}",y==fs::read(out.join("front.exr"))?);
    capture(&h,out,7,"refract",scene(Some(shape.clone()),false,1.48)?,&front,o)?;
    for (j,dx) in [-0.0002_f64,0.0,0.0002].into_iter().enumerate(){
        let cam=view([2.+dx,0.,0.],0.,8.,0.001,128,96)?;
        capture(&h,out,10+j as u64,&format!("pan{j}"),scene(Some(shape.clone()),false,1.48)?,&cam,o)?;
    }
    Ok(())
}
