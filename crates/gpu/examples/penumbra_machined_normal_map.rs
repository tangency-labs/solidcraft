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
    Ok(wavefront::machined_normal_host(rs.iter().map(|(i, n, _, f)| (*i, n.clone(), f.clone())).collect())?)
}
fn stored(s: &mut Session) -> R<Value> {
    Ok(s.execute("render.settings.get", &json!({"name":SETUP}))?["setup"]["surfaces"].clone())
}
fn save(s: &Session, out: &Path, key: &str) -> R<Session> {
    let bytes = solidcraft_io::write_design_container(&s.doc)?;
    fs::write(out.join(format!("{key}.sc")), &bytes)?;
    Ok(Session::new(solidcraft_io::read_design(&bytes)?))
}
use solidcraft_engine::doc::{render_resources::HdrId, render_surface::SurfaceSource};
use solidcraft_render::{
    job::textures::{BaseColorMode, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap},
    texture_input::MapRole,
};
use std::sync::Arc;
const MAP: &str = "Engraved relief";
fn attach(s: &mut Session, input: &Path) -> R<HdrId> {
    let b = row(s, RIGHT)?;
    let hash = HdrId::of(&fs::read(input)?);
    let p = s.execute(
        "render.surface.import",
        &json!({
          "name":MAP,"set":{"width":352,"height":176,"job":{"method":"gpu_path","options":{}}},
          "body_index":b["ordinal"],"body_name":RIGHT,
          "frame":{"origin":[X-20.,-20.,2.],"u":[40.,0.,0.],"v":[0.,40.,0.]},
          "maps":{"normal_opengl":{"path":input,"expected_sha256":hash}},
          "normal_strength":1.,
          "provenance":{"author":"Penumbra test fixture","source":"procedural micro-relief study","license":"CC0-1.0"}
        }),
    )?;
    assert_eq!(p["self_contained"], true);
    Ok(hash)
}
fn normal_binding(s: &mut Session) -> R<(TextureBinding, HdrId)> {
    let r = row(s, RIGHT)?;
    let b = s.doc.render.setups.get(MAP).ok_or("missing embedded setup")?.surfaces.iter().next().ok_or("missing embedded surface")?;
    assert_eq!(serde_json::to_value(&b.target)?, r["stable_target"]);
    let SurfaceSource::Embedded(map) = &b.source else {
        return Err("not embedded".into());
    };
    let hash = map.normal_open_gl.ok_or("no embedded normal")?;
    assert_eq!(map.role_resources().count(), 1);
    let res = s.doc.render.texture_resources.required(&hash)?;
    assert_eq!(HdrId::of(res.bytes()), hash);
    let world = s.world_state()?;
    let xf = &world.body(RIGHT).ok_or("missing occurrence transform")?.source_transform;
    let vec = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let frame = PlanarFrame {
        origin: arr(apply_point(xf, vec(b.local_frame.origin))),
        u: arr(apply_vector(xf, vec(b.local_frame.u))),
        v: arr(apply_vector(xf, vec(b.local_frame.v))),
    };
    let map2 = TextureMap::new_portable(res.bytes().to_vec(), MapRole::NormalOpenGl)?;
    Ok((
        TextureBinding {
            body_index: r["ordinal"].as_u64().ok_or("unknown body")? as usize,
            body_name: RIGHT.into(),
            frame,
            normal_strength: b.normal_strength,
            base_color: None,
            normal: Some(map2),
            roughness: None,
            metallic: None,
            base_color_mode: BaseColorMode::Modulate,
            flip_v: map.flip_v,
        },
        hash,
    ))
}
fn req(r: &ImageRequest, b: TextureBinding) -> R<ImageRequest> {
    let mut rr = r.clone();
    rr.textures = Some(Arc::new(RuntimeTextures::new(vec![b])?));
    Ok(rr)
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 4 {
        return Err("usage: machined NORMAL_FILE NEW_OUT all|quick".into());
    }
    let out = Path::new(&args[2]);
    fs::create_dir(out)?;
    let quick = args[3] == "quick";
    if !quick && args[3] != "all" {
        return Err("unknown evaluation profile".into());
    }
    let mut s = Session::default();
    make(&mut s)?;
    let local = out.join("private-normal-import.png");
    fs::copy(&args[1], &local)?;
    let digest = attach(&mut s, &fs::canonicalize(&local)?)?;
    let keep = stored(&mut s)?;
    let (a, b) = resolve(&mut s)?;
    let r: ImageRequest = serde_json::from_value(json!({"width":352,"height":176,"transparent_background":true,"background":[0,0,0],
       "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":72.,"fov":0.}}))?;
    let p: JobOptions = serde_json::from_value(json!({"samples":if quick{16}else{192},"seed":37,"max_depth":2,"linear_exr":true,"exposure_ev":1.5,
    "lighting":{"environment":[0,0,0],"area_lights":[{"center":[-19,-4,30],"u":[4,0,0],"v":[0,-4,0],"radiance":[3,3,3]},
       {"center":[30,0,30],"u":[5,0,0],"v":[0,-5,0],"radiance":[4,4,4]}]}}))?;
    let h = host(&b)?;
    let (n, d) = normal_binding(&mut s)?;
    assert_eq!(digest, d);
    let mapped = req(&r, n.clone())?;
    render(&h, out, "mixed-map", 1, a.clone(), &mapped, p)?;
    render(&h, out, "brush-only", 2, a.clone(), &r, p)?;
    let mut zero = n.clone();
    zero.normal_strength = 0.;
    render(&h, out, "zero-strength", 3, a.clone(), &req(&r, zero)?, p)?;
    render(&wavefront::host_layout_diagnostics(false)?.0, out, "map-only", 4, a.clone(), &mapped, p)?;
    assert_eq!(n.frame.u, [40., 0., 0.]);
    let mut reopen = save(&s, out, "relief-original")?;
    fs::remove_file(local)?;
    assert_eq!(stored(&mut reopen)?, keep);
    let (aa, bb) = resolve(&mut reopen)?;
    let (nn, dd) = normal_binding(&mut reopen)?;
    assert_eq!(dd, digest);
    assert_eq!(nn.frame, n.frame);
    render(&host(&bb)?, out, "map-reopen", 5, aa, &req(&r, nn)?, p)?;
    s.execute(
        "occurrence.move",
        &json!({"occurrence":"Coupon:1","space":"world","axis":[0,0,1],"angle":"90 deg",
    "origin":[X,0.,0.],"capture":true}),
    )?;
    let (c, f) = resolve(&mut s)?;
    let (nn, dd) = normal_binding(&mut s)?;
    assert_eq!(dd, digest);
    assert!((nn.frame.u[1] - 40.).abs() < 1e-8 && nn.frame.u[0].abs() < 1e-8);
    assert!((nn.frame.v[0] + 40.).abs() < 1e-8 && nn.frame.v[1].abs() < 1e-8);
    assert_eq!(stored(&mut s)?, keep);
    render(&host(&f)?, out, "rotated-map", 6, c.clone(), &req(&r, nn.clone())?, p)?;
    render(&host(&f)?, out, "rotated-brush-only", 7, c, &r, p)?;
    let mut moved = save(&s, out, "relief-rotated")?;
    let (e, f) = resolve(&mut moved)?;
    let (mm, md) = normal_binding(&mut moved)?;
    assert_eq!(md, digest);
    render(&host(&f)?, out, "rotated-reopen", 8, e, &req(&r, mm)?, p)?;
    let mut wrong = n.clone();
    wrong.frame.u = n.frame.v;
    wrong.frame.v = n.frame.u;
    let expect = |binding, part: &str| -> R<()> {
        let err = h.prepare_submission(a.clone(), req(&r, binding)?, p, None, CancelToken::default()).err().ok_or("bad map passed")?;
        if !err.to_string().contains(part) {
            return Err(err.to_string().into());
        }
        Ok(())
    };
    expect(wrong, "positive authored brush axis")?;
    let mut backwards = n.clone();
    backwards.frame.u = [-40., 0., 0.];
    expect(backwards, "positive authored brush axis")?;
    let mut scalar = n.clone();
    scalar.roughness = Some(TextureMap::new_portable(fs::read(&args[1])?, MapRole::Roughness)?);
    expect(scalar, "normal-only map")?;
    let mut circular = n;
    circular.body_index = b[0].0;
    circular.body_name = LEFT.into();
    expect(circular, "normal-only map")?;
    fs::write(
        out.join("proof.json"),
        serde_json::to_vec_pretty(&json!({"native_renders":8,"rejections":4,
    "embedded_sha256":digest,"full":!quick,"world_u_after_edit":nn.frame.u,"world_v_after_edit":nn.frame.v}))?,
    )?;
    Ok(())
}
