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
    solidcraft_engine_app::install();
    use solidcraft_engine::{Session, doc::render_resources::HdrId, product_scene};
    let args: Vec<_> = std::env::args_os().collect();
    let regression = args.get(5).is_some_and(|s| s == "--regression");
    if !(args.len() == 5 || args.len() == 6 && regression) {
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
    let r: ImageRequest = serde_json::from_value(json!({"width":480,"height":272,
      "background":[13,17,29],"transparent_background":false,
      "camera":{"target":[58,-86,95],"yaw":-0.21,"pitch":0.19,"distance":230,"fov":0.58}}))?;
    let p: JobOptions = serde_json::from_value(json!({"samples":32,"max_depth":8,"seed":37,"linear_exr":true,"exposure_ev":0.35,
      "lighting":{"environment":[0.16,0.22,0.34],"area_lights":[
         {"center":[-36,-153,218],"u":[0,39,0],"v":[56,0,0],"radiance":[5.8,4.4,3.8]},
         {"center":[166,-110,199],"u":[0,34,0],"v":[46,0,0],"radiance":[3.5,4.6,6.2]},
         {"center":[114,-186,94],"u":[-38,0,0],"v":[0,0,35],"radiance":[2.4,3.0,4.4]}]}}))?;
    s.execute("motion.play", &json!({"study":STUDY,"step":12}))?;
    let mid = product_scene::extract_where(&s, |b| b.name == NAME)?;
    let mesh = &mid.meshes.first().ok_or("midpoint capture")?.mesh;
    let pos: Vec<_> = mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    fs::write(
        out.join("rotor-midpoint-native-mesh.json"),
        serde_json::to_vec(&json!({
            "positions_mm":pos,"triangles":mesh.triangles,"target":target,"step":12
        }))?,
    )?;
    s.execute("motion.play", &json!({"study":STUDY,"step":0}))?;
    if regression {
        let mut rotor = mid.meshes[0].clone();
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
        fs::write(out.join("regression-request.json"), serde_json::to_vec_pretty(&json!({"request":r,"options":p,"ior":ior,"extinction":a}))?)?;
        return capture(&wavefront::host()?, 1, scene(vec![rotor]), &r, p, out, "midpoint-exact");
    }
    let host = wavefront::host()?;
    let mut stats = Vec::new();
    let mut failed = Vec::new();
    for (i, q) in rows.iter().enumerate() {
        let step = i * 2;
        assert_eq!(q["step"].as_f64(), Some(step as f64));
        assert!(q["stopped_by_contact"].is_null() && q["stopped_by_loop"].is_null());
        let reply = s.execute("motion.play", &json!({"study":STUDY,"step":step}))?;
        let error = pose_error(pose(&reply)?, pose(q)?)?;
        assert!(error < 1e-10, "pose differs from exported motion: {error}");
        let mut got = product_scene::extract_where(&s, |b| b.name == NAME)?;
        assert_eq!(got.meshes.len(), 1);
        let mut rotor = got.meshes.pop().unwrap();
        assert_eq!(rotor.mesh.triangles.len(), 120);
        let body_bounds = rotor.mesh.bounds();
        let geometry: Vec<_> = rotor.mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).flat_map(|v| v.to_le_bytes()).collect();
        rotor.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
        rotor.transmission = Some(Transmission::new(Vec3::new(a[0], a[1], a[2]), None)?);
        rotor.faces.clear();
        // Keep the receiver separate from the entire swept part. Stripes are
        // synthetic calibration geometry, not an implied authored component.
        let mut studio = vec![rotor, floor([69, 79, 106], 58., -86., 24., 124.)];
        studio.push(board([57, 65, 86], -70., 192., 25., 180., -8.));
        for (x, color) in [(-15., [131, 169, 216]), (35., [224, 155, 94]), (85., [131, 169, 216]), (135., [224, 155, 94])] {
            studio.push(board(color, x, x + 7., 28., 175., -9.));
        }
        let base = scene(studio);
        if i == 0 {
            let mut denied = base.clone();
            denied.meshes[0].transmission = denied.meshes[0].transmission.map(|x| x.with_shadow_transmission(true));
            let e =
                host.prepare_submission(denied, r.clone(), p, None, CancelToken::default()).err().ok_or("area lights unexpectedly accept proxy")?;
            assert!(e.to_string().contains("straight transparent shadows"));
        }
        let key = format!("frame-{i:02}");
        if let Err(e) = capture(&host, i as u64 + 1, base, &r, p, out, &key) {
            failed.push(json!({"step":step,"error":e.to_string()}));
        }
        stats.push(json!({"step":step,"pose":pose(&reply)?,"pose_error":error,"geometry_sha256":HdrId::of(&geometry).to_string(),
           "bounds_min":[body_bounds.min.x,body_bounds.min.y,body_bounds.min.z],
           "bounds_max":[body_bounds.max.x,body_bounds.max.y,body_bounds.max.z],"triangles":120}));
    }
    assert_eq!(stats[0]["geometry_sha256"], stats[12]["geometry_sha256"]);
    assert_ne!(stats[0]["geometry_sha256"], stats[6]["geometry_sha256"]);
    assert_eq!(fs::read(path)?, bytes);
    fs::write(
        out.join("motion-receipt.json"),
        serde_json::to_vec_pretty(&json!({
        "motion_design_sha256":sha,"stable_target":target,"original_optics":props,"straight_shadow_proxy_off_on_test_stage":true,
        "synthetic_backdrop_and_stage":true,"fixed_camera_and_lighting":true,"spp":32,"not_original_historical_study":true,"failures":failed,"frames":stats}))?,
    )?;
    if !failed.is_empty() {
        return Err(format!("one or more certified poses failed: {failed:?}").into());
    }
    Ok(())
}
