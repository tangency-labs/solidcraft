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
use solidcraft_engine::doc::{apply_point, apply_vector};
use wavefront::MachinedFinish;
const LEFT: &str = "Lathe disc";
const RIGHT: &str = "Linear steel";
const SETUP: &str = "Opus machined finishes";
const X: f64 = 30.;
const ALONG: f64 = 0.25;
const ACROSS: f64 = 0.55;
type Placement = (usize, String, Value, MachinedFinish);
fn row(s: &mut Session, name: &str) -> R<Value> {
    let inv = s.execute("render.scene", &json!({}))?;
    inv["bodies"]
        .as_array()
        .ok_or("no visible render inventory")?
        .iter()
        .find(|r| r["name"] == name)
        .cloned()
        .ok_or_else(|| format!("no body {name}: {inv}").into())
}
fn make(s: &mut Session) -> R<()> {
    for (comp, name, color, left) in [("Disc", LEFT, "#b9bec2", true), ("Coupon", RIGHT, "#a3afbf", false)] {
        s.execute("component.create", &json!({"name":comp,"grounded":false}))?;
        if left {
            s.execute("solid.cylinder", &json!({"radius":21.,"height":2.,"base":[0.,0.,0.],"body_name":name}))?;
        } else {
            s.execute("solid.box", &json!({"length":40.,"width":40.,"height":2.,"corner":[-20.,-20.,0.],"body_name":name}))?;
        }
        s.execute(
            "appearance.assign",
            &json!({"bodies":[name],"color":color,"opacity":1.0,
      "pbr":{"metallic":1.0,"roughness":ALONG,"dielectric_ior":1.5}}),
        )?;
        s.execute("component.activate", &json!({"component":"root"}))?;
        let x = if left { -X } else { X };
        s.execute("occurrence.move", &json!({"occurrence":format!("{comp}:1"),"space":"world","translate":[x,0.,0.],"capture":true}))?;
        let r = row(s, name)?;
        let b = s.execute(
            "render.library.surface.bind",
            &json!({"name":SETUP,
      "set":{"width":352,"height":176,"job":{"method":"gpu_path","options":{}}},
      "surface":{"id":if left{"SURF-006"}else{"SURF-001"},"body_index":r["ordinal"],"body_name":name,
                 "plane":"xy","scale":1.0,"origin":[x,0.,2.],"rotation_rad":0.0}}),
        )?;
        assert_eq!(b["mapping_space"], "definition_local_mm");
    }
    Ok(())
}
fn resolve(s: &mut Session) -> R<(ProductScene, Vec<Placement>)> {
    let inv = [row(s, LEFT)?, row(s, RIGHT)?];
    let setup = s.doc.render.setups.get(SETUP).ok_or("missing saved setup")?;
    assert_eq!(setup.surfaces.len(), 2);
    let world = s.world_state()?;
    let vec = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let mut out = vec![];
    for (r, name, left) in [(&inv[0], LEFT, true), (&inv[1], RIGHT, false)] {
        let target = r["stable_target"].clone();
        let i = r["ordinal"].as_u64().ok_or("invalid body ordinal")? as usize;
        let matches = setup.surfaces.iter().filter(|b| serde_json::to_value(&b.target).ok().as_ref() == Some(&target)).collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err("saved finish needs exact target resolution".into());
        }
        let b = matches[0];
        let xf = &world.body(name).ok_or("world placement disappeared")?.source_transform;
        let u = apply_vector(xf, vec(b.local_frame.u));
        let v = apply_vector(xf, vec(b.local_frame.v));
        let f = if left {
            let center = arr(apply_point(xf, vec(b.local_frame.origin)));
            assert_eq!(center, [-X, 0., 2.]);
            MachinedFinish::Concentric {
                center,
                outward_normal: [u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x],
                across_roughness: ACROSS,
            }
        } else {
            MachinedFinish::Linear { direction: arr(u), across_roughness: ACROSS }
        };
        out.push((i, name.into(), target, f));
    }
    Ok((product_scene::extract(s)?, out))
}
fn host(rs: &[Placement]) -> R<ImageHost> {
    Ok(wavefront::machined_metal_host(rs.iter().map(|(i, n, _, f)| (*i, n.clone(), f.clone())).collect())?)
}
fn stored(s: &mut Session) -> R<Value> {
    Ok(s.execute("render.settings.get", &json!({"name":SETUP}))?["setup"]["surfaces"].clone())
}
fn save(s: &Session, out: &Path, key: &str) -> R<Session> {
    let bytes = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join(format!("{key}.sc")), &bytes)?;
    Ok(Session::new(solidcraft_io::read_design(&bytes)?))
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err("usage: machined NEW_OUT all|quick".into());
    }
    let out = Path::new(&args[1]);
    fs::create_dir(out)?;
    let quick = args[2] == "quick";
    if !quick && args[2] != "all" {
        return Err("unknown evaluation profile".into());
    }
    let mut s = Session::default();
    make(&mut s)?;
    let keep = stored(&mut s)?;
    let (a, b) = resolve(&mut s)?;
    let r: ImageRequest = serde_json::from_value(json!({"width":352,"height":176,"transparent_background":true,"background":[0,0,0],
       "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":72.,"fov":0.}}))?;
    let p: JobOptions = serde_json::from_value(json!({"samples":if quick{16}else{128},"seed":37,"max_depth":2,"linear_exr":true,"exposure_ev":1.5,
    "lighting":{"environment":[0,0,0],"area_lights":[{"center":[-19,-4,30],"u":[4,0,0],"v":[0,-4,0],"radiance":[3,3,3]},
       {"center":[30,0,30],"u":[4,0,0],"v":[0,-4,0],"radiance":[3,3,3]}]}}))?;
    let h = host(&b)?;
    render(&h, out, "mixed", 1, a.clone(), &r, p)?;
    render(&host(&b[..1])?, out, "left-only", 2, a.clone(), &r, p)?;
    render(&host(&b[1..])?, out, "right-only", 3, a.clone(), &r, p)?;
    render(&wavefront::host()?, out, "neither", 4, a.clone(), &r, p)?;
    let mut reload = save(&s, out, "machined-original")?;
    assert_eq!(stored(&mut reload)?, keep);
    let (aa, bb) = resolve(&mut reload)?;
    render(&host(&bb)?, out, "mixed-reopen", 5, aa, &r, p)?;
    s.execute(
        "occurrence.move",
        &json!({"occurrence":"Coupon:1","space":"world","axis":[0,0,1],"angle":"90 deg",
    "origin":[X,0.,0.],"capture":true}),
    )?;
    assert_eq!(stored(&mut s)?, keep);
    let (c, d) = resolve(&mut s)?;
    assert_eq!(b[0].2, d[0].2);
    assert_eq!(b[1].2, d[1].2);
    if let (MachinedFinish::Linear { direction: u, .. }, MachinedFinish::Linear { direction: v, .. }) = (&b[1].3, &d[1].3) {
        assert!(u[0] > 0.99999 && v[1] > 0.99999 && u[1].abs() < 1e-8 && v[0].abs() < 1e-8);
    } else {
        return Err("wrong finish".into());
    }
    render(&host(&d)?, out, "rotated", 6, c, &r, p)?;
    let mut moved = save(&s, out, "machined-edited")?;
    let (e, f) = resolve(&mut moved)?;
    assert_eq!(stored(&mut moved)?, keep);
    render(&host(&f)?, out, "rotated-reopen", 7, e, &r, p)?;
    let mut bad = a;
    let mesh = std::sync::Arc::make_mut(&mut bad.meshes[b[0].0].mesh);
    let mut cap = None;
    let mut non = None;
    for (i, t) in mesh.triangles.iter().enumerate() {
        if t.iter().all(|j| (mesh.positions[*j as usize].z - 2.).abs() < 1e-7) {
            cap = Some(i);
        } else {
            non = Some(i);
        }
    }
    let j = cap.ok_or("no cap")?;
    let k = non.ok_or("no wall")?;
    mesh.tri_face[k] = mesh.tri_face[j];
    let err = h.prepare_submission(bad, r.clone(), p, None, CancelToken::default()).err().ok_or("corrupt face passed")?;
    assert!(err.to_string().contains("non-cap triangle"), "{err}");
    let bad = vec![(b[0].0, b[0].1.clone(), b[0].3.clone()), (b[0].0, b[1].1.clone(), b[1].3.clone())];
    assert!(wavefront::machined_metal_host(bad).is_err());
    fs::write(
        out.join("proof.json"),
        serde_json::to_vec_pretty(&json!({
     "native_renders":7,"rejections":2,"full":!quick,"saved_surface_frames":keep,
     "stable_targets":[b[0].2,b[1].2]}))?,
    )?;
    Ok(())
}
