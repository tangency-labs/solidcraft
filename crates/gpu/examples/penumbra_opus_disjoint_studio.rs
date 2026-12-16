//! Differential numeric probe of native large original Opus retained boundaries.
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_geom::MeshGeom;
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, time::Duration};
fn capture(
    host: &ImageHost,
    serial: u64,
    scene: ProductScene,
    request: &ImageRequest,
    o: JobOptions,
    out: &Path,
    key: &str,
) -> Result<(), Box<dyn Error>> {
    let check = host.prepare_submission(scene, request.clone(), o, None, CancelToken::default())?;
    let result = host.submit_prepared(JobId { session: 1, serial, generation: 1 }, 1, check)?;
    let st = result.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} failed {:?}", st.error).into());
    }
    let frame = result.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{key}.png")), frame.png())?;
    fs::write(out.join(format!("{key}.exr")), frame.linear_exr().ok_or("no linear EXR")?)?;
    Ok(())
}
fn bounds_for(ms: &[ProductMesh]) -> solidcraft_geom::Aabb3 {
    ms.iter().fold(solidcraft_geom::Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()))
}
fn solid_scene(ms: Vec<ProductMesh>) -> ProductScene {
    ProductScene { bounds: bounds_for(&ms), meshes: ms }
}
fn translate(body: &mut ProductMesh, to: Vec3) {
    let b = body.mesh.bounds();
    let shift = to - (b.min + b.max) * 0.5;
    let m = std::sync::Arc::make_mut(&mut body.mesh);
    for p in &mut m.positions {
        *p += shift;
    }
}
fn material(body: &mut ProductMesh, ior: f64, a: [f64; 3], proxy: bool) -> Result<(), Box<dyn Error>> {
    body.faces.clear();
    body.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    body.transmission = Some(Transmission::new(Vec3::new(a[0], a[1], a[2]), None)?.with_shadow_transmission(proxy));
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 4 {
        return Err("usage: probe recovered-design master-setup output".into());
    }
    let out = Path::new(&a[3]);
    fs::create_dir(out)?;
    let mut s = Session::new(solidcraft_io::read_design(&fs::read(&a[1])?)?);
    let original = s.doc.to_json();
    let inv = s.execute("render.scene", &json!({}))?;
    let mesh = product_scene::extract(&s)?;
    let rows = inv["bodies"].as_array().ok_or("inventory")?;
    let settings: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    assert_eq!(rows.len(), 511);
    let mut bodies = Vec::new();
    let mut source = Vec::new();
    for (n, x, expected) in [("Glass - smoked rounded toroid", -24., 5120), ("Glass - blue rear jewel", 26., 100)] {
        let mut matches = rows.iter().enumerate().filter(|(_, r)| r["name"] == n);
        let (i, row) = matches.next().ok_or("body lookup")?;
        assert!(matches.next().is_none());
        let target = &row["stable_target"];
        let mut optics = settings["setup"]["optics"].as_array().ok_or("setup")?.iter().filter(|q| q["target"] == *target);
        let old = optics.next().ok_or("original optical assignment")?;
        assert!(optics.next().is_none());
        let mut body = mesh.meshes[i].clone();
        assert_eq!(body.mesh.triangles.len(), expected);
        let ior = old["optics"]["ior"].as_f64().ok_or("author ior")?;
        let e: [f64; 3] = serde_json::from_value(old["optics"]["absorption_per_mm"].clone())?;
        assert_eq!(old["optics"]["shadow_transmission"], true);
        let bb = body.mesh.bounds();
        let y = if x < 0. { 4. } else { -12. };
        let z = (bb.max.z - bb.min.z) * 0.5 + 0.006;
        translate(&mut body, Vec3::new(x, y, z));
        material(&mut body, ior, e, false)?;
        source
            .push(json!({"target":target,"original_proxy":true,"staged_proxy":false,"author_ior":ior,"author_extinction":e,"staged_center":[x,y,z]}));
        bodies.push(body);
    }
    let mut stage = Session::default();
    stage.execute("solid.box", &json!({"length":340.0,"width":340.0,"height":3.0,"corner":[-170,-170,-3],"body_name":"Slate","operation":"new"}))?;
    stage.execute("appearance.assign", &json!({"bodies":["Slate"],"color":"#596a82","opacity":1}))?;
    let mut staged = product_scene::extract(&stage)?;
    bodies.push(staged.meshes.remove(0));
    let req: ImageRequest = serde_json::from_value(json!({"width":480,"height":272,"transparent_background":false,
          "background":[13,17,25],"camera":{"target":[0,0,18],"yaw":-0.64,"pitch":0.60,"distance":161.0,"fov":0.47}}))?;
    let options: JobOptions = serde_json::from_value(json!({"samples":48,"max_depth":12,"seed":37,"linear_exr":true,"exposure_ev":0.5,
    "lighting":{"environment":[0.28,0.35,0.48],"area_lights":[
      {"center":[-65,-55,79],"u":[0,21,0],"v":[26,0,0],"radiance":[8,6.1,4.7]},
      {"center":[65,15,66],"u":[0,28,0],"v":[14,0,0],"radiance":[4.1,5.6,8.0]},
      {"center":[-3,60,54],"u":[0,7,0],"v":[28,0,0],"radiance":[3.6,5.3,7.0]}
    ]}}))?;
    let new_host = wavefront::disjoint_polished_glass_benchmark_host()?;
    capture(&new_host, 1, solid_scene(bodies), &req, options, out, "opus-toroid-and-jewel")?;
    assert_eq!(s.doc.to_json(), original);
    fs::write(
        out.join("study.json"),
        serde_json::to_vec_pretty(&json!({"source":source,"settings_source":"synthetic studio; original mesh and IOR/Beer; proxy off"}))?,
    )?;
    Ok(())
}
