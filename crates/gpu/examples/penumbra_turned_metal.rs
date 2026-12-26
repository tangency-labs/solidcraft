//! Native material qualification from a portable SolidCraft saved surface frame.
use serde_json::json;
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
use solidcraft_engine::doc::{apply_point, apply_vector};
const NAME: &str = "Turned aluminium";
const SETUP: &str = "Lathe tool direction";
const ALONG: f64 = 0.26;
const ACROSS: f64 = 0.51;
struct Cap {
    index: usize,
    name: String,
    center: [f64; 3],
    normal: [f64; 3],
}
fn authored() -> R<Session> {
    let mut s = Session::default();
    s.execute("component.create", &json!({"name":"LatheDisk","grounded":false}))?;
    s.execute("solid.cylinder", &json!({"radius":22,"height":2,"base":[0,0,0],"body_name":NAME}))?;
    s.execute(
        "appearance.assign",
        &json!({"bodies":[NAME],"color":"#b9bec2","opacity":1.0,
      "pbr":{"metallic":1.0,"roughness":ALONG,"dielectric_ior":1.5}}),
    )?;
    s.execute("component.activate", &json!({"component":"root"}))?;
    let inv = s.execute("render.scene", &json!({}))?;
    let rows = inv["bodies"].as_array().ok_or("no visible render inventory")?;
    let row = rows.iter().find(|r| r["name"] == NAME).ok_or("no disk")?;
    let bind = s.execute(
        "render.library.surface.bind",
        &json!({"name":SETUP,
        "set":{"width":256,"height":256,"job":{"method":"gpu_path","options":{}}},
        "surface":{"id":"SURF-006","body_index":row["ordinal"],"body_name":NAME,"plane":"xy",
        "scale":1.0,"origin":[0.,0.,2.],"rotation_rad":0.0}}),
    )?;
    assert_eq!(bind["mapping_space"], "definition_local_mm");
    Ok(s)
}
fn resolve(s: &mut Session) -> R<(ProductScene, Cap)> {
    let inv = s.execute("render.scene", &json!({}))?;
    let setup = s.doc.render.setups.get(SETUP).ok_or("missing saved lathe setup")?;
    let b = setup.surfaces.iter().next().ok_or("no stored surface frame")?;
    let key = serde_json::to_value(&b.target)?;
    let r = inv["bodies"]
        .as_array()
        .ok_or("no render bodies")?
        .iter()
        .find(|row| row["stable_target"] == key)
        .ok_or("stale cap identity needs rebinding")?;
    let name = r["name"].as_str().ok_or("invalid body label")?.to_owned();
    let index = r["ordinal"].as_u64().ok_or("invalid body ordinal")? as usize;
    let world = s.world_state()?;
    let transform = &world.body(&name).ok_or("placed instance vanished")?.source_transform;
    let vec = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let center = arr(apply_point(transform, vec(b.local_frame.origin)));
    let u = apply_vector(transform, vec(b.local_frame.u));
    let v = apply_vector(transform, vec(b.local_frame.v));
    let normal = [u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x];
    Ok((product_scene::extract(s)?, Cap { index, name, center, normal }))
}
fn turned(b: &Cap) -> R<ImageHost> {
    Ok(wavefront::brushed_metal_host(wavefront::BrushedAppearance::turned(b.index, b.name.clone(), b.center, b.normal, ACROSS)?)?)
}
fn look(dx: f64, dy: f64, quick: bool) -> R<(ImageRequest, JobOptions)> {
    let camera = serde_json::from_value(json!({"width":256,"height":256,"transparent_background":true,"background":[0,0,0],
       "camera":{"target":[dx,dy,2.],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":62.5,"fov":0.}}))?;
    let opts = serde_json::from_value(json!({"samples":if quick{16}else{192},"seed":37,"max_depth":3,"linear_exr":true,"exposure_ev":1.5,
    "lighting":{"environment":[0,0,0],"area_lights":[{"center":[dx+13.,dy-4.,28.],"u":[4,0,0],"v":[0,-4,0],"radiance":[4,4,4]}]}}))?;
    Ok((camera, opts))
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err("usage: turned NEW_OUT all|quick".into());
    }
    let out = Path::new(&args[1]);
    fs::create_dir(out)?;
    let quick = args[2] == "quick";
    if !quick && args[2] != "all" {
        return Err("unknown evaluation profile".into());
    }
    let mut s = authored()?;
    let saved = s.execute("render.settings.get", &json!({"name":SETUP}))?["setup"]["surfaces"].clone();
    let (scene, info) = resolve(&mut s)?;
    assert_eq!(info.center, [0., 0., 2.]);
    let (r, p) = look(0., 0., quick)?;
    let h = turned(&info)?;
    render(&h, out, "turned", 1, scene.clone(), &r, p)?;
    let sc = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join("turned-disc.sc"), &sc)?;
    let mut reload = Session::new(solidcraft_io::read_design(&sc)?);
    let (new, bc) = resolve(&mut reload)?;
    assert_eq!(info.center, bc.center);
    assert_eq!(saved, reload.execute("render.settings.get", &json!({"name":SETUP}))?["setup"]["surfaces"]);
    render(&turned(&bc)?, out, "turned-reopen", 2, new, &r, p)?;
    let linear = wavefront::brushed_metal_host(wavefront::BrushedAppearance::new(info.index, info.name.clone(), [1., 0., 0.], ACROSS)?)?;
    render(&linear, out, "linear", 3, scene.clone(), &r, p)?;
    render(&wavefront::host()?, out, "isotropic", 4, scene.clone(), &r, p)?;
    let mut rejects = 0;
    for (center, normal) in [([23., 0., 2.], [0., 0., 1.]), ([0., 0., 1.], [0., 0., 1.]), ([0., 0., 2.], [1., 0., 0.])] {
        let wrong = wavefront::brushed_metal_host(wavefront::BrushedAppearance::turned(info.index, info.name.clone(), center, normal, ACROSS)?)?;
        assert!(
            wrong
                .prepare_submission(scene.clone(), r.clone(), p, None, CancelToken::default())
                .err()
                .unwrap()
                .to_string()
                .contains("authored planar cap")
        );
        rejects += 1;
    }
    let (x, y) = (6., -4.);
    s.execute("occurrence.move", &json!({"occurrence":"LatheDisk:1","space":"world","translate":[x,y,0.],"capture":true}))?;
    assert_eq!(s.execute("render.settings.get", &json!({"name":SETUP}))?["setup"]["surfaces"], saved);
    let (moved, mc) = resolve(&mut s)?;
    let (r2, p2) = look(x, y, quick)?;
    assert_eq!(mc.center, [x, y, 2.]);
    assert_eq!(mc.normal, info.normal);
    render(&turned(&mc)?, out, "translated-with-rig", 5, moved, &r2, p2)?;
    fs::write(out.join("turned-disc-translated.sc"), solidcraft_io::write_design_container(&s.doc)?)?;
    fs::write(
        out.join("proof.json"),
        serde_json::to_vec_pretty(&json!({"axis_normals":[info.normal,mc.normal],
      "centres":[info.center,mc.center],"native_renders":5,"rejections":rejects,"full":!quick}))?,
    )?;
    Ok(())
}
