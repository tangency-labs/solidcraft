//! Isolated render of a reconstructed native Opus motion study.
use serde_json::{Value, json};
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
fn add(mesh: &mut Mesh, tri: [Vec3; 3]) {
    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalized().unwrap();
    let i = mesh.positions.len() as u32;
    mesh.positions.extend(tri);
    mesh.normals.extend([n; 3]);
    mesh.triangles.push([i, i + 1, i + 2]);
    mesh.tri_face.push(0);
}
fn floor(col: [u8; 3], x: f64, y: f64, z: f64, e: f64) -> ProductMesh {
    let mut m = Mesh::default();
    let [a, b, c, d] = [[x - e, y - e, z], [x + e, y - e, z], [x + e, y + e, z], [x - e, y + e, z]].map(|p| Vec3::new(p[0], p[1], p[2]));
    add(&mut m, [a, b, c]);
    add(&mut m, [a, c, d]);
    ProductMesh { name: "receiver".into(), mesh: Arc::new(m), color: col, opacity: 1.0, transmission: None, surface: None, faces: Vec::new() }
}
fn scene(meshes: Vec<ProductMesh>) -> ProductScene {
    let bounds = meshes.iter().fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    ProductScene { bounds, meshes }
}
fn capture(host: &ImageHost, ser: u64, s: ProductScene, r: &ImageRequest, p: JobOptions, out: &Path, tag: &str) -> Result<(), Box<dyn Error>> {
    let check = host.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = host.submit_prepared(JobId { session: 1, serial: ser, generation: 1 }, 1, check)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{} {:?}", tag, st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{tag}.exr")), frame.linear_exr().ok_or("no raw film")?)?;
    fs::write(out.join(format!("{tag}.png")), frame.png())?;
    Ok(())
}
const NAME: &str = "Rotor - twelve facet convex glass";
const OCC: &str = "18 K2 Faceted Rotor:1";
const STUDY: &str = "OPUS IV Audit - glass rotor";
fn board(color: [u8; 3], x0: f64, x1: f64, z0: f64, z1: f64, y: f64) -> ProductMesh {
    let (a, b, c, d) = (Vec3::new(x0, y, z0), Vec3::new(x1, y, z0), Vec3::new(x1, y, z1), Vec3::new(x0, y, z1));
    let mut m = Mesh::default();
    add(&mut m, [a, b, c]);
    add(&mut m, [a, c, d]);
    ProductMesh { name: "optical studio witness".into(), mesh: Arc::new(m), color, opacity: 1., transmission: None, surface: None, faces: Vec::new() }
}
fn pose(x: &Value) -> Result<&Value, Box<dyn Error>> {
    Ok(x["positions"].as_array().ok_or("missing motion poses")?.iter().find(|r| r["occurrence"] == OCC).ok_or("rotor occurrence missing")?)
}
fn pose_error(a: &Value, b: &Value) -> Result<f64, Box<dyn Error>> {
    assert_eq!(a["occurrence"], b["occurrence"]);
    let mut mx = 0.0_f64;
    for k in ["origin", "x", "y", "z"] {
        let q: [f64; 3] = serde_json::from_value(a["pose"][k].clone())?;
        let r: [f64; 3] = serde_json::from_value(b["pose"][k].clone())?;
        for (u, v) in q.into_iter().zip(r) {
            mx = mx.max((u - v).abs());
        }
    }
    Ok(mx)
}
fn main() -> Result<(), Box<dyn Error>> {
    use solidcraft_engine::{Session, doc::render_resources::HdrId, product_scene};
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 5 {
        return Err("usage: motion MOTION.sc MASTER.json POSES.json NEW_OUT".into());
    }
    let path = Path::new(&args[1]);
    let bytes = fs::read(path)?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("motion document too large".into());
    }
    let sha = HdrId::of(&bytes).to_string();
    let mut s = Session::new(solidcraft_io::read_design(&bytes)?);
    let hold = s.execute("render.scene", &json!({}))?;
    assert_eq!(hold["bodies"].as_array().ok_or("bodies")?.len(), 511);
    let start = hold["bodies"].as_array().unwrap().iter().find(|r| r["name"] == NAME).ok_or("rotor body")?;
    let target = &start["stable_target"];
    assert_eq!(*target, json!({"component":81,"definition":NAME,"feature":57,"occurrence_path":[82]}));
    let original: Value = serde_json::from_slice(&fs::read(&args[2])?)?;
    let props = &original["setup"]["optics"].as_array().unwrap().iter().find(|r| r["target"] == *target).ok_or("original rotor optics")?["optics"];
    assert_eq!(props["shadow_transmission"], true);
    let ior = props["ior"].as_f64().ok_or("ior")?;
    let a: [f64; 3] = serde_json::from_value(props["absorption_per_mm"].clone())?;
    let placement: Value = serde_json::from_slice(&fs::read(&args[3])?)?;
    let rows = placement["samples"].as_array().ok_or("motion export")?;
    assert_eq!(rows.len(), 13);
    let out = Path::new(&args[4]);
    fs::create_dir(out)?;
    let host = wavefront::host()?;
    let mut runs = Vec::new();
    for (i, q) in rows.iter().enumerate() {
        let step = i * 2;
        assert_eq!(q["step"].as_f64(), Some(step as f64));
        let reply = s.execute("motion.play", &json!({"study":STUDY,"step":step}))?;
        let err = pose_error(pose(&reply)?, pose(q)?)?;
        assert!(err < 1e-10);
        let got = product_scene::extract_where(&s, |b| b.name == NAME)?;
        assert_eq!(got.meshes.len(), 1);
        let mut rotor = got.meshes[0].clone();
        assert_eq!(rotor.mesh.triangles.len(), 120);
        let mesh = &rotor.mesh;
        let pos: Vec<_> = mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
        fs::write(
            out.join(format!("mesh-{step:02}.json")),
            serde_json::to_vec(&json!({"positions_mm":pos,"triangles":mesh.triangles,"target":target,"step":step}))?,
        )?;
        let bounds = rotor.mesh.bounds();
        let target = (bounds.min + bounds.max) * 0.5;
        let size = bounds.max - bounds.min;
        let biggest = size.x.max(size.y).max(size.z);
        let light_z = target.z + biggest * 1.7;
        rotor.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
        rotor.transmission = Some(Transmission::new(Vec3::new(a[0], a[1], a[2]), None)?);
        rotor.faces.clear();
        let r: ImageRequest = serde_json::from_value(json!({
            "camera":{"target":[target.x,target.y,target.z],"yaw":-0.64,"pitch":0.44,"distance":2.9*biggest,"fov":0.52},
            "width":240,"height":168,"background":[18,23,34],"transparent_background":false
        }))?;
        let p: JobOptions = serde_json::from_value(json!({
           "samples":48,"max_depth":12,"seed":37,"linear_exr":true,"lighting":{
              "environment":[0.12,0.18,0.22],"area_lights":[
                 {"center":[target.x-biggest,target.y-biggest,light_z],"u":[biggest*0.46,0,0],"v":[0,biggest*0.45,0],"radiance":[5,4.2,3.8]},
                 {"center":[target.x+biggest,target.y+biggest,light_z],"u":[biggest*0.45,0,0],"v":[0,biggest*0.46,0],"radiance":[3.2,4.2,5.7]}
              ]
           }
        }))?;

        fs::write(out.join(format!("request-{step:02}.json")), serde_json::to_vec(&json!({"request":r,"options":p,"ior":ior,"extinction":a}))?)?;
        let sc = scene(vec![rotor]);
        for seed in [37u32, 113, 211] {
            let tag = format!("pose-{step:02}-seed-{seed}");
            let mut cfg = p;
            cfg.seed = seed;
            let tick = std::time::Instant::now();
            let result = capture(&host, i as u64 * 256 + seed as u64 + 1, sc.clone(), &r, cfg, out, &tag);
            let error = result.err().map(|e| e.to_string());
            println!("{tag} {error:?}");
            runs.push(json!({"step":step,"seed":seed,"variant":tag,"error":error,"wall_ms":tick.elapsed().as_secs_f64()*1000.}));
        }
    }
    assert_eq!(fs::read(path)?, bytes);
    fs::write(out.join("sweep.json"), serde_json::to_vec_pretty(&json!({"design":sha,"results":runs}))?)?;
    Ok(())
}
