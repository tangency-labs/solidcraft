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
const NAME: &str = "Brushed stainless coupon";
const SETUP: &str = "Brushed machining direction";
const ALONG: f64 = 0.22;
const ACROSS: f64 = 0.58;
type R<T> = Result<T, Box<dyn Error>>;
fn rebind(s: &mut Session, rotation: f64, replace: bool) -> R<Value> {
    let inv = s.execute("render.scene", &json!({}))?;
    let rows = inv["bodies"].as_array().ok_or("no visible render inventory")?;
    let row = rows.iter().find(|r| r["name"] == NAME).ok_or("missing body")?;
    Ok(s.execute(
        "render.library.surface.bind",
        &json!({"name":SETUP,"replace":replace,
        "set":{"width":224,"height":224,"job":{"method":"gpu_path","options":{}}},
        "surface":{"id":"SURF-001","body_index":row["ordinal"],"body_name":NAME,"plane":"xy",
        "scale":1.0,"origin":[0,0,2],"rotation_rad":rotation}}),
    )?)
}
fn resolve(s: &mut Session) -> R<([f64; 3], ProductScene)> {
    let inv = s.execute("render.scene", &json!({}))?;
    let setups = &s.doc.render.setups;
    let item = setups.get(SETUP).ok_or("missing saved setup")?.surfaces.iter().next().ok_or("missing saved surface")?;
    let key = serde_json::to_value(&item.target)?;
    let invrow = inv["bodies"]
        .as_array()
        .ok_or("no render identity")?
        .iter()
        .find(|row| row["stable_target"] == key && row["name"] == NAME)
        .ok_or("saved brush target needs explicit rebinding")?;
    let meshes = product_scene::extract(s)?;
    assert_eq!(invrow["ordinal"], 0);
    assert_eq!(meshes.meshes.len(), 1);
    let world = s.world_state()?;
    let x = world.body(NAME).ok_or("world body vanished")?;
    let v = item.local_frame.u;
    let actual = solidcraft_engine::doc::apply_vector(&x.source_transform, Vec3::new(v[0], v[1], v[2]));
    let length = (actual.x * actual.x + actual.y * actual.y + actual.z * actual.z).sqrt();
    Ok(([actual.x / length, actual.y / length, actual.z / length], meshes))
}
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
fn host(axis: [f64; 3], cross: f64) -> R<ImageHost> {
    Ok(wavefront::brushed_metal_host(wavefront::BrushedAppearance::new(0, NAME.into(), axis, cross)?)?)
}
fn reopen(s: &Session, out: &Path, key: &str) -> R<Session> {
    let bytes = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join(format!("{key}.sc")), &bytes)?;
    Ok(Session::new(solidcraft_io::read_design(&bytes)?))
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err("usage: brushed NEW_OUT all|quick".into());
    }
    let out = Path::new(&args[1]);
    fs::create_dir(out)?;
    let quick = args[2] == "quick";
    if !quick && args[2] != "all" {
        return Err("unknown evaluation profile".into());
    }
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":44,"width":44,"height":2,"corner":[-22,-22,0],"body_name":NAME}))?;
    s.execute(
        "appearance.assign",
        &json!({"bodies":[NAME],"color":"#b8bdc2","opacity":1.0,
      "pbr":{"metallic":1.0,"roughness":ALONG,"dielectric_ior":1.5}}),
    )?;
    let eng = s.doc.materials.clone();
    let bind = rebind(&mut s, 0., false)?;
    assert_eq!(bind["mapping_space"], "definition_local_mm");
    let r: ImageRequest = serde_json::from_value(json!({"width":224,"height":224,"transparent_background":true,"background":[0,0,0],
       "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":55.,"fov":0.}}))?;
    let p: JobOptions = serde_json::from_value(json!({"samples":if quick{16}else{128},"seed":37,"max_depth":4,"linear_exr":true,"exposure_ev":1.5,
       "lighting":{"environment":[0,0,0],"area_lights":[{"center":[0,0,30],"u":[4,0,0],"v":[0,-4,0],"radiance":[3,3,3]}]}}))?;
    let before = s.doc.to_json();
    let (a, orig) = resolve(&mut s)?;
    assert!(a[0] > 0.99999 && a[1].abs() < 1e-8);
    assert_eq!(s.doc.to_json(), before);
    render(&host(a, ACROSS)?, out, "x-original", 1, orig.clone(), &r, p)?;
    let mut saved = reopen(&s, out, "cepillado-eje-x")?;
    let got = saved.execute("render.settings.get", &json!({"name":SETUP}))?;
    assert_eq!(got["setup"]["surfaces"], bind["setup"]["surfaces"]);
    let (ar, rs) = resolve(&mut saved)?;
    assert_eq!(ar, a);
    render(&host(ar, ACROSS)?, out, "x-reopen", 2, rs, &r, p)?;
    let saved_geometry = saved.doc.features.clone();
    assert!(rebind(&mut saved, std::f64::consts::FRAC_PI_2, false).is_err());
    let bound = rebind(&mut saved, std::f64::consts::FRAC_PI_2, true)?;
    assert_eq!(saved.doc.features, saved_geometry);
    assert_eq!(saved.doc.materials, eng);
    assert_ne!(bound["setup"]["surfaces"], bind["setup"]["surfaces"]);
    let (b, rot) = resolve(&mut saved)?;
    assert!(b[1] > 0.99999 && b[0].abs() < 1e-8);
    assert_eq!(orig.meshes[0].mesh.positions, rot.meshes[0].mesh.positions);
    render(&host(b, ACROSS)?, out, "y-edited", 3, rot.clone(), &r, p)?;
    let mut saved_y = reopen(&saved, out, "cepillado-eje-y")?;
    let (br, rot_reopen) = resolve(&mut saved_y)?;
    assert_eq!(br, b);
    render(&host(br, ACROSS)?, out, "y-reopen", 4, rot_reopen, &r, p)?;
    render(&host(b, ALONG)?, out, "isotropic-authored", 5, orig.clone(), &r, p)?;
    render(&wavefront::host()?, out, "isotropic-base", 6, orig.clone(), &r, p)?;
    let reject = |h: &ImageHost, s: ProductScene, opts: JobOptions| h.prepare_submission(s, r.clone(), opts, None, CancelToken::default()).is_err();
    assert!(wavefront::BrushedAppearance::new(0, NAME.into(), [0.; 3], ACROSS).is_err());
    assert!(wavefront::BrushedAppearance::new(0, NAME.into(), [1., 0., 0.], f64::NAN).is_err());
    let h = host(a, ACROSS)?;
    let mut rigid = orig.clone();
    rigid.meshes[0].name = "different body".into();
    assert!(reject(&h, rigid, p));
    let mut nonmetal = orig.clone();
    nonmetal.meshes[0].surface = None;
    assert!(reject(&h, nonmetal, p));
    let mut comp = p;
    comp.metal_energy_compensation = true;
    assert!(reject(&h, orig, comp));
    fs::write(
        out.join("proof.json"),
        serde_json::to_vec_pretty(&json!({"axis_x":a,"axis_y":b,
       "roughness_along":ALONG,"roughness_across":ACROSS,"native_renders":6,"rejections":6,"full":!quick}))?,
    )?;
    Ok(())
}
