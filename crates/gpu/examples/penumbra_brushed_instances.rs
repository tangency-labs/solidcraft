//! Native material qualification from a portable SolidCraft saved surface frame.
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
fn render(h: &ImageHost, out: &Path, key: &str, i: u64, s: ProductScene, r: &ImageRequest, p: JobOptions) -> R<()> {
    let prepared = h.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = h.submit_prepared(JobId { session: 50, serial: i, generation: 1 }, 1, prepared)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{key}.png")), frame.png())?;
    fs::write(out.join(format!("{key}.exr")), frame.linear_exr().ok_or("no master")?)?;
    Ok(())
}
use solidcraft_engine::doc::apply_vector;
const COUPON: &str = "Square steel coupon";
const SETUP: &str = "Assembly finish directions";
const HALF: f64 = 20.;
const X: f64 = 30.;
const ALONG: f64 = 0.22;
const ACROSS: f64 = 0.58;
#[derive(Clone, Debug)]
struct Placed {
    idx: usize,
    name: String,
    centre: f64,
    target: Value,
    axis: [f64; 3],
    frame: [f64; 3],
}
fn describe(s: &mut Session) -> R<(ProductScene, Vec<Placed>)> {
    let inv = s.execute("render.scene", &json!({}))?;
    let scene = product_scene::extract(s)?;
    let rows = inv["bodies"].as_array().ok_or("no visible render inventory")?;
    assert_eq!(rows.len(), 2, "{:?}", rows);
    let mut result = vec![];
    for (i, b) in scene.meshes.iter().enumerate() {
        let x = b.mesh.positions.iter().map(|p| p.x);
        let centre = (x.clone().fold(f64::INFINITY, f64::min) + x.fold(f64::NEG_INFINITY, f64::max)) / 2.;
        let r = rows.iter().find(|r| r["ordinal"] == i && r["name"] == b.name).ok_or("missing exact body row")?;
        result.push(Placed { idx: i, name: b.name.clone(), centre, target: r["stable_target"].clone(), axis: [0.; 3], frame: [0.; 3] });
    }
    result.sort_by(|a, b| a.centre.total_cmp(&b.centre));
    Ok((scene, result))
}
fn resolve(s: &mut Session) -> R<(ProductScene, Vec<Placed>)> {
    let (scene, mut rows) = describe(s)?;
    let setup = s.doc.render.setups.get(SETUP).ok_or("missing saved setup")?;
    assert_eq!(setup.surfaces.len(), rows.len());
    let world = s.world_state()?;
    for row in &mut rows {
        let mut matched = None;
        for b in setup.surfaces.iter() {
            if serde_json::to_value(&b.target)? == row.target {
                if matched.is_some() {
                    return Err("duplicate saved target".into());
                }
                matched = Some(b);
            }
        }
        let b = matched.ok_or("saved brush target needs explicit rebinding")?;
        let x = world.body(&row.name).ok_or("world body vanished")?;
        let u = b.local_frame.u;
        row.frame = u;
        let v = apply_vector(&x.source_transform, Vec3::new(u[0], u[1], u[2]));
        let m = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
        row.axis = [v.x / m, v.y / m, v.z / m];
    }
    Ok((scene, rows))
}
fn make(s: &mut Session) -> R<u64> {
    s.execute("component.create", &json!({"name":"Steel","grounded":false}))?;
    s.execute("solid.box", &json!({"length":2.*HALF,"width":2.*HALF,"height":2.,"corner":[-HALF,-HALF,0.],"body_name":COUPON}))?;
    s.execute(
        "appearance.assign",
        &json!({"bodies":[COUPON],"color":"#b8bdc2","opacity":1.0,
       "pbr":{"metallic":1.0,"roughness":ALONG,"dielectric_ior":1.5}}),
    )?;
    s.execute("component.activate", &json!({"component":"root"}))?;
    s.execute("occurrence.move", &json!({"occurrence":"Steel:1","space":"world","translate":[-X,0.,0.],"capture":true}))?;
    let copied = s.execute("occurrence.copy", &json!({"component":"Steel","in_place":true,"translate":[2.*X,0.,0.]}))?;
    Ok(copied["occurrence"].as_u64().ok_or("missing independent occurrence identity")?)
}
fn bind(s: &mut Session, rows: &[Placed]) -> R<()> {
    for row in rows {
        let b = s.execute(
            "render.library.surface.bind",
            &json!({"name":SETUP,
        "set":{"width":352,"height":176,"job":{"method":"gpu_path","options":{}}},
        "surface":{"id":"SURF-001","body_index":row.idx,"body_name":row.name,"plane":"xy",
        "scale":1.0,"origin":[row.centre,0.,2.],"rotation_rad":0.0}}),
        )?;
        assert_eq!(b["mapping_space"], "definition_local_mm");
    }
    Ok(())
}
fn host(rows: &[Placed]) -> R<ImageHost> {
    let req = rows.iter().map(|r| wavefront::BrushedAppearance::new(r.idx, r.name.clone(), r.axis, ACROSS)).collect::<Result<Vec<_>, _>>()?;
    Ok(wavefront::brushed_metal_batch_host(req)?)
}
fn save(s: &Session, out: &Path, tag: &str) -> R<Session> {
    let bits = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join(format!("{tag}.sc")), &bits)?;
    Ok(Session::new(solidcraft_io::read_design(&bits)?))
}
fn saved_view(s: &mut Session) -> R<Value> {
    Ok(s.execute("render.settings.get", &json!({"name":SETUP}))?["setup"]["surfaces"].clone())
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err("usage: assembly_brush NEW_OUT all|quick".into());
    }
    let out = Path::new(&args[1]);
    fs::create_dir(out)?;
    let quick = args[2] == "quick";
    if !quick && args[2] != "all" {
        return Err("unknown evaluation profile".into());
    }
    let mut s = Session::default();
    let rhs = make(&mut s)?;
    let (_, before) = describe(&mut s)?;
    assert!(before.len() == 2 && before[0].centre < 0. && before[1].centre > 0.);
    println!("before placements {:?}", before);
    assert_eq!(before[0].target["definition"], before[1].target["definition"]);
    assert_ne!(before[0].target, before[1].target);
    assert_ne!(before[0].name, before[1].name);
    bind(&mut s, &before)?;
    let keeps = saved_view(&mut s)?;
    let (sa, a) = resolve(&mut s)?;
    for m in &a {
        assert!(m.axis[0] > 0.99999 && m.axis[1].abs() < 1e-8);
    }
    let r: ImageRequest = serde_json::from_value(json!({"width":352,"height":176,"transparent_background":true,"background":[0,0,0],
       "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":72.,"fov":0.}}))?;
    let p: JobOptions = serde_json::from_value(json!({"samples":if quick{16}else{128},"seed":37,"max_depth":2,"linear_exr":true,"exposure_ev":1.5,
    "lighting":{"environment":[0,0,0],"area_lights":[{"center":[-30,0,30],"u":[4,0,0],"v":[0,-4,0],"radiance":[3,3,3]},
       {"center":[30,0,30],"u":[4,0,0],"v":[0,-4,0],"radiance":[3,3,3]}]}}))?;
    render(&host(&a)?, out, "before", 1, sa.clone(), &r, p)?;
    let mut pre = save(&s, out, "assembly-original")?;
    assert_eq!(saved_view(&mut pre)?, keeps);
    let (pr, ar) = resolve(&mut pre)?;
    assert_eq!(a[1].axis, ar[1].axis);
    render(&host(&ar)?, out, "before-reopen", 2, pr, &r, p)?;
    let place = s.execute(
        "occurrence.move",
        &json!({"occurrence":rhs,"space":"world","axis":[0,0,1],"angle":"90 deg",
    "origin":[X,0.,0.],"capture":true}),
    )?;
    assert_eq!(saved_view(&mut s)?, keeps);
    let (rot, b) = resolve(&mut s)?;
    println!("rotated placements {:?}", b);
    assert_eq!(a[0].target, b[0].target);
    assert_eq!(a[1].target, b[1].target);
    assert_eq!(a[0].frame, b[0].frame);
    assert_eq!(a[1].frame, b[1].frame);
    assert_eq!(a[0].axis, b[0].axis);
    assert!(b[1].axis[1] > 0.99999 && b[1].axis[0].abs() < 1e-8 && (b[1].centre - X).abs() < 1e-7);
    assert_eq!(sa.meshes[a[0].idx].mesh.positions, rot.meshes[b[0].idx].mesh.positions);
    render(&host(&b)?, out, "turned-right", 3, rot.clone(), &r, p)?;
    let mut saved = save(&s, out, "assembly-rotated")?;
    assert_eq!(saved_view(&mut saved)?, keeps);
    let (ss, c) = resolve(&mut saved)?;
    assert_eq!(c[0].axis, b[0].axis);
    assert_eq!(c[1].axis, b[1].axis);
    render(&host(&c)?, out, "turned-reopen", 4, ss, &r, p)?;
    // Defensively reject a preview whose application supplied a stale capture.
    let wrong = wavefront::brushed_metal_host(wavefront::BrushedAppearance::new(b[0].idx, b[1].name.clone(), b[0].axis, ACROSS)?)?;
    assert!(wrong.prepare_submission(rot.clone(), r.clone(), p, None, CancelToken::default()).is_err());
    let one = || wavefront::BrushedAppearance::new(b[0].idx, b[0].name.clone(), b[0].axis, ACROSS);
    assert!(wavefront::brushed_metal_batch_host(vec![one()?, one()?]).is_err());
    assert!(wavefront::brushed_metal_batch_host(vec![]).is_err());
    fs::write(
        out.join("proof.json"),
        serde_json::to_vec_pretty(&json!({"placement":place,
     "shared_definition":before[0].target["definition"],"independent_targets":[a[0].target,a[1].target],
     "before_axes":[a[0].axis,a[1].axis],"after_axes":[b[0].axis,b[1].axis],"unchanged_local_frame":true,
     "native_renders":4,"rejections":3,"full":!quick}))?,
    )?;
    Ok(())
}
