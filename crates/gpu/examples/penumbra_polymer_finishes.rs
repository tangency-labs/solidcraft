//! Native material-lobe calibration on editable SolidCraft coupons.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
const SETUP: &str = "Polymer finish reference";
const KEYS: [&str; 7] = ["matte", "satin", "rubber", "smooth_reference", "paint_base", "paint_clear", "diffuse"];
const LABELS: [&str; 7] =
    ["Molded matte", "Molded satin", "Matte rubber", "Smooth rubber control", "Paint base", "Paint with clearcoat", "Black Lambert control"];
const RGH: [f64; 7] = [0.55, 0.28, 0.64, 0.29, 0.53, 0.53, 0.5];
const IOR: [f64; 7] = [1.46, 1.46, 1.49, 1.49, 1.50, 1.50, 1.0];
const COAT: [f64; 3] = [0.55, 0.19, 1.48];
fn authored(color: bool) -> R<Session> {
    let mut s = Session::default();
    for (i, name) in LABELS.into_iter().enumerate() {
        let x = 12. * (i as f64 - 3.);
        s.execute(
            "solid.box",
            &json!({"length":8,"width":8,"height":2,"corner":[x-4.,-4.,0.],
       "operation":"new","body_name":name}),
        )?;
        let pigment = if !color || i == 6 {
            "#000000"
        } else if i >= 4 {
            "#a13e43"
        } else if i >= 2 {
            "#333e47"
        } else {
            "#3b7796"
        };
        s.execute(
            "appearance.assign",
            &json!({"bodies":[name],"color":pigment,"opacity":1.0,
       "pbr":{"metallic":0.0,"roughness":RGH[i],"dielectric_ior":IOR[i]}}),
        )?;
    }
    let inv = s.execute("render.scene", &json!({}))?;
    let row = inv["bodies"].as_array().ok_or("no render inventory")?.iter().find(|r| r["name"] == LABELS[5]).ok_or("no coated target")?;
    let revision = s.revision;
    s.execute(
        "render.coat.bind",
        &json!({"name":SETUP,"body_index":row["ordinal"],"body_name":LABELS[5],
    "coat":{"weight":COAT[0],"roughness":COAT[1],"ior":COAT[2]},"expected_revision":revision,
    "set":{"width":336,"height":48,"job":{"method":"gpu_path","options":{}}}}),
    )?;
    Ok(s)
}
fn lower(s: &mut Session) -> R<(ProductScene, Value)> {
    let inv = s.execute("render.scene", &json!({}))?;
    let mut scene = product_scene::extract(s)?;
    let setup = s.doc.render.setups.get(SETUP).ok_or("missing native clearcoat setup")?;
    if setup.coats.len() != 1 {
        return Err("expected one exact saved coat".into());
    }
    let b = setup.coats.iter().next().ok_or("missing layer")?;
    if b.coat.flakes.is_some() {
        return Err("flake materials are not part of this fixture".into());
    }
    let k = serde_json::to_value(&b.target)?;
    let r = inv["bodies"]
        .as_array()
        .ok_or("missing body inventory")?
        .iter()
        .find(|x| x["stable_target"] == k && x["name"] == LABELS[5])
        .ok_or("coat target changed")?;
    let index = r["ordinal"].as_u64().ok_or("no target ordinal")? as usize;
    let m = &mut scene.meshes[index];
    if m.name != LABELS[5] || m.opacity != 1. || !m.faces.is_empty() || m.transmission.is_some() {
        return Err("expected exact single opaque body".into());
    }
    m.surface = Some(m.surface.ok_or("no paint base")?.with_clear_coat(b.coat.to_runtime()?));
    Ok((scene, k))
}
fn render(h: &ImageHost, out: &Path, key: &str, i: u64, s: &ProductScene, r: &ImageRequest, p: JobOptions) -> R<()> {
    let task = h.prepare_submission(s.clone(), r.clone(), p, None, CancelToken::default())?;
    let job = h.submit_prepared(JobId { session: 50, serial: i, generation: 1 }, 1, task)?;
    let st = job.wait_timeout(Duration::from_secs(30))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let f = job.frame()?.ok_or("missing raw frame")?;
    fs::write(out.join(format!("{key}.exr")), f.linear_exr().ok_or("missing linear master")?)?;
    fs::write(out.join(format!("{key}.png")), f.png())?;
    Ok(())
}
fn open_authored(out: &Path, key: &str, paint: bool) -> R<(ProductScene, ProductScene, Value)> {
    let mut s = authored(paint)?;
    let (before, b) = lower(&mut s)?;
    let data = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join(format!("{key}.sc")), &data)?;
    let mut saved = Session::new(solidcraft_io::read_design(&data)?);
    let (after, a) = lower(&mut saved)?;
    assert_eq!(b, a);
    Ok((before, after, a))
}
fn direction(h: f64) -> R<JobOptions> {
    let a = (2. * h).to_radians();
    Ok(serde_json::from_value(json!({"samples":2,"seed":37,"max_depth":1,"linear_exr":true,
       "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[a.sin(),0.,a.cos()],"color":[1.,1.,1.],"intensity":1.}]}}))?)
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let a = std::env::args_os().collect::<Vec<_>>();
    if a.len() != 2 {
        return Err("usage: penumbra_polymer_finishes NEW_OUT".into());
    }
    let out = Path::new(&a[1]);
    fs::create_dir(out)?;
    let (_black, saved, target) = open_authored(out, "angular-calibration", false)?;
    let h = wavefront::host()?;
    let r: ImageRequest = serde_json::from_value(json!({"width":336,"height":48,"transparent_background":true,"background":[0,0,0],
   "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":15.0,"fov":0.0}}))?;
    for i in 0..129u64 {
        let hdeg = i as f64 / 2. - 32.;
        render(&h, out, &format!("angle-{i:03}"), i + 1, &saved, &r, direction(hdeg)?)?;
    }
    let (before, saved2, _) = open_authored(out, "pigment-fixed", true)?;
    let beauty: JobOptions = serde_json::from_value(json!({"samples":48,"seed":37,"max_depth":2,"linear_exr":true,
   "lighting":{"environment":[0.08,0.08,0.08],"area_lights":[{"center":[-27.,0.,18.],"u":[4.,0.,0.],"v":[0.,-4.,0.],"radiance":[3.,3.,3.]},
   {"center":[-5.,0.,18.],"u":[4.,0.,0.],"v":[0.,-4.,0.],"radiance":[3.,3.,3.]},
   {"center":[22.,0.,18.],"u":[3.,0.,0.],"v":[0.,-4.,0.],"radiance":[3.,3.,3.]}]}}))?;
    let r2: ImageRequest = serde_json::from_value(json!({"width":672,"height":96,"transparent_background":true,"background":[0,0,0],
   "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":15.0,"fov":0.0}}))?;
    render(&h, out, "pigment-finished", 200, &before, &r2, beauty)?;
    render(&h, out, "pigment-reopened", 201, &saved2, &r2, beauty)?;
    for ext in ["png", "exr"] {
        assert_eq!(fs::read(out.join(format!("pigment-finished.{ext}")))?, fs::read(out.join(format!("pigment-reopened.{ext}")))?);
    }
    fs::write(
        out.join("proof.json"),
        serde_json::to_vec_pretty(&json!({"keys":KEYS,"roughness":RGH,
       "ior":IOR,"clear_coat":{"weight":COAT[0],"roughness":COAT[1],"ior":COAT[2],"target":target},
       "step_degrees":0.5,"samples_per_angular_image":2,"native_angular_jobs":129,"native_visual_jobs":2,
       "identical_save_reopen":true}))?,
    )?;
    Ok(())
}
