use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    glass_model::{Dispersion, GlassModel},
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
fn sub(body: &ProductMesh) -> ProductMesh {
    let mut dst = Mesh::default();
    for t in &body.mesh.triangles {
        let [a, b, c] = t.map(|i| body.mesh.positions[i as usize]);
        let m = (a + b + c) * (1. / 3.);
        let n = (b - a).cross(c - a).normalized().unwrap();
        for row in [[a, b, m], [b, c, m], [c, a, m]] {
            let at = dst.positions.len() as u32;
            dst.positions.extend(row);
            dst.normals.extend([n; 3]);
            dst.triangles.push([at, at + 1, at + 2]);
            dst.tri_face.push(0);
        }
    }
    let mut result = body.clone();
    result.mesh = Arc::new(dst);
    result
}
fn scene(body: ProductMesh, other: &[ProductMesh]) -> ProductScene {
    let mut b = vec![body];
    b.extend_from_slice(other);
    let bounds = b.iter().fold(Aabb3::EMPTY, |p, m| p.union(&m.mesh.bounds()));
    ProductScene { meshes: b, bounds }
}
fn capture(h: &ImageHost, out: &Path, key: &str, id: u64, s: ProductScene, r: &ImageRequest, p: JobOptions) -> Result<(), Box<dyn Error>> {
    let prepared = h.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = h.submit_prepared(JobId { session: 1, serial: id, generation: 1 }, 1, prepared)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{key}.png")), frame.png())?;
    fs::write(out.join(format!("{key}.exr")), frame.linear_exr().ok_or("no master")?)?;
    Ok(())
}
fn optical(b: &mut ProductMesh, roughness: f64, disperse: bool) -> Result<(), Box<dyn Error>> {
    b.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
    b.transmission = Some(Transmission::new(Vec3::new(0.0015, 0.0015, 0.0015), None)?.with_model(GlassModel {
        roughness,
        dispersion: disperse.then_some(Dispersion { abbe_number: 22.0 }),
        ..Default::default()
    })?);
    b.faces.clear();
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 3 {
        return Err("usage: probe original-opus output".into());
    }
    let out = Path::new(&a[2]);
    fs::create_dir(out)?;
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":45,"width":32,"height":18,"body_name":"box"}))?;
    for j in 0..7 {
        let name = format!("stripe {j}");
        session.execute(
            "solid.box",
            &json!({"length":2.5,"width":0.8,"height":25.0,"corner":[-7.0+9.0*f64::from(j),44.0,-2.0],"body_name":name,"operation":"new"}),
        )?;
        session.execute("appearance.assign", &json!({"bodies":[name],"color":"#f2dfb6","opacity":1.0}))?;
    }
    let all = product_scene::extract(&session)?;
    let base = all.meshes.iter().find(|m| m.name == "box").ok_or("box")?.clone();
    assert_eq!(base.mesh.triangles.len(), 12);
    let stripes: Vec<_> = all.meshes.iter().filter(|m| m.name != "box").cloned().collect();
    assert_eq!(stripes.len(), 7);
    let req: ImageRequest = serde_json::from_value(json!({"width":384,"height":256,"transparent_background":false,"background":[18,23,36],
      "camera":{"target":[22.5,16.0,9.0],"yaw":-0.60,"pitch":0.22,"distance":106.0,"fov":0.50}}))?;
    let p: JobOptions = serde_json::from_value(json!({"samples":48,"seed":37,"max_depth":12,"linear_exr":true,"exposure_ev":0.23,
      "lighting":{"environment":[0.11,0.17,0.25],"area_lights":[
         {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
         {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]}]}}))?;
    let old = wavefront::host()?;
    let mesh = wavefront::rough_closed_mesh_benchmark_host()?;
    let mut id = 0;
    for (tag, r) in [("polished", 0.0), ("satin", 0.23), ("frosted", 0.48)] {
        let mut analytic = base.clone();
        optical(&mut analytic, r, false)?;
        let split = sub(&analytic);
        assert_eq!(split.mesh.triangles.len(), 36);
        for (profile, host, b) in [("analytic", &old, analytic), ("mesh", &mesh, split)] {
            id += 1;
            capture(host, out, &format!("box-{tag}-{profile}"), id, scene(b, &stripes), &req, p)?;
        }
    }
    let mut deny = sub(&base);
    optical(&mut deny, 0.23, false)?;
    assert!(
        old.prepare_submission(scene(deny.clone(), &stripes), req.clone(), p, None, CancelToken::default())
            .err()
            .unwrap()
            .to_string()
            .contains("polished nondispersive")
    );
    optical(&mut deny, 0.23, true)?;
    assert!(
        mesh.prepare_submission(scene(deny, &stripes), req.clone(), p, None, CancelToken::default())
            .err()
            .unwrap()
            .to_string()
            .contains("polished nondispersive")
    );
    let authored = Session::new(solidcraft_io::read_design(&fs::read(&a[1])?)?);
    let captured = product_scene::extract_where(&authored, |b| b.name == "Glass - smoked rounded toroid")?;
    let original = &captured.meshes[0];
    assert_eq!(original.mesh.triangles.len(), 5120);
    let bounds = original.mesh.bounds();
    let c = (bounds.min + bounds.max) * 0.5;
    let q = bounds.max - bounds.min;
    let w = q.x.max(q.y).max(q.z);
    let mut v = serde_json::to_value(&req)?;
    v["camera"] = json!({"target":[c.x,c.y,c.z],"yaw":-0.64,"pitch":0.76,"distance":2.30*w,"fov":0.59});
    let target: ImageRequest = serde_json::from_value(v)?;
    let opts: JobOptions = serde_json::from_value(json!({"samples":48,"seed":113,"max_depth":12,"linear_exr":true,"exposure_ev":0.32,
      "lighting":{"environment":[0.08,0.13,0.21],"area_lights":[
      {"center":[c.x-w,c.y-w,c.z+w*1.7],"u":[w*0.46,0,0],"v":[0,w*0.45,0],"radiance":[5.8,4.7,4.2]},
      {"center":[c.x+w,c.y+w,c.z+w*1.7],"u":[w*0.45,0,0],"v":[0,w*0.46,0],"radiance":[3.2,4.1,5.7]}]}}))?;
    for (tag, r) in [("polished", 0.0), ("frosted", 0.48)] {
        let mut b = original.clone();
        optical(&mut b, r, false)?;
        id += 1;
        capture(&mesh, out, &format!("opus-toroid-{tag}"), id, scene(b, &[]), &target, opts)?;
    }
    Ok(())
}
