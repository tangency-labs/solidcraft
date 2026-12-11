//! Experimental one-setup material library for editable opaque SolidCraft CAD bodies.
use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    doc::{apply_point, apply_vector, render_resources::HdrId, render_surface::SurfaceSource},
    product_scene,
};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductScene,
    job::{
        CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase,
        textures::{BaseColorMode, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap},
    },
    texture_input::MapRole,
};
use std::{error::Error, fs, io::Write, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
const SETUP: &str = "Penumbra Material Library";
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Kind {
    PlasticMatte,
    PrintedPla,
    MatteRubber,
    CoatedPaint,
    WoodSatin,
}
impl Kind {
    fn base(self) -> (f64, f64, &'static str) {
        match self {
            Self::PlasticMatte => (0.55, 1.46, "#3b7796"),
            Self::PrintedPla => (0.50, 1.46, "#4d8eb4"),
            Self::MatteRubber => (0.64, 1.49, "#333e47"),
            Self::CoatedPaint => (0.53, 1.50, "#a13e43"),
            Self::WoodSatin => (0.46, 1.47, "#a77b51"),
        }
    }
    fn asset(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::PrintedPla => Some(("fdm_normal", "normal_opengl")),
            Self::WoodSatin => Some(("wood_color", "base_color_srgb")),
            _ => None,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assign {
    name: String,
    stable_target: Value,
    kind: Kind,
    frame: Option<PlanarFrame>,
    pigment: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    name: String,
    assignments: Vec<Assign>,
}
fn inventory(s: &mut Session) -> R<Vec<Value>> {
    Ok(s.execute("render.scene", &json!({}))?["bodies"].as_array().ok_or("no render bodies")?.clone())
}
fn select<'a>(rows: &'a [Value], name: &str, target: &Value) -> R<&'a Value> {
    let mut exact = rows.iter().filter(|r| r["name"] == name && r["stable_target"] == *target);
    let row = exact.next().ok_or("body identity changed; review its stable target")?;
    if exact.next().is_some() || rows.iter().filter(|r| r["name"] == name).count() != 1 {
        return Err("ambiguous body name".into());
    }
    Ok(row)
}
fn config() -> Value {
    json!({"width":576,"height":384,"job":{"method":"gpu_path","options":{}}})
}
fn apply(s: &mut Session, plan: &Plan, assets: &Path) -> R<()> {
    if s.doc.render.setups.contains_key(&plan.name) || plan.name.is_empty() || plan.assignments.is_empty() || plan.assignments.len() > 16 {
        return Err("finish library requires a new named setup and 1..16 distinct assignments".into());
    }
    let metadata: Value = serde_json::from_slice(&fs::read(assets.join("assets.json"))?)?;
    let rows = inventory(s)?;
    let original = product_scene::extract(s)?;
    let mut seen = std::collections::BTreeSet::new();
    for a in &plan.assignments {
        let row = select(&rows, &a.name, &a.stable_target)?;
        let idx = row["ordinal"].as_u64().ok_or("no ordinal")?;
        if !seen.insert(idx) || row["face_appearances"] != 0 || row["opacity"] != 1.0 {
            return Err("duplicate, transparent, or per-face override target refused".into());
        }
        let mesh = original.meshes.get(idx as usize).ok_or("no captured body for stable target")?;
        if mesh.name != a.name || mesh.transmission.is_some() || !mesh.faces.is_empty() {
            return Err("opaque preset must not replace an optical or per-face material".into());
        }
        if matches!(a.kind, Kind::WoodSatin) && a.pigment.is_some() {
            return Err("wood pigment is provided by its base-color map; an override would be ignored".into());
        }
        let (roughness, ior, pigment) = a.kind.base();
        if let Some(frame) = a.frame {
            frame.validate()?;
        }
        if a.kind.asset().is_some() != a.frame.is_some() {
            return Err("only a textured preset needs an explicit world frame".into());
        }
        if matches!(a.kind, Kind::PrintedPla) {
            let pitch = metadata["fdm_pitch_mm"].as_f64().ok_or("missing FDM pitch")?;
            let periods = metadata["fdm_periods"].as_u64().ok_or("missing FDM repeat count")? as f64;
            let u = a.frame.ok_or("missing FDM frame")?.u;
            let span = u.iter().map(|x| x * x).sum::<f64>().sqrt();
            if !pitch.is_finite() || !(0.06..=0.80).contains(&pitch) || periods != 4.0 || (span - pitch * periods).abs() > 1e-8 {
                return Err("FDM frame span must equal four physical layer periods".into());
            }
        }
        s.execute(
            "appearance.assign",
            &json!({"bodies":[a.name],"color":a.pigment.as_deref().unwrap_or(pigment),
       "opacity":1.0,"pbr":{"metallic":0.0,"roughness":roughness,"dielectric_ior":ior}}),
        )?;
        if let Some((id, role)) = a.kind.asset() {
            let image = assets.join(format!("{id}.png"));
            let sha = metadata[id]["sha256"].as_str().ok_or("missing asset digest")?;
            if HdrId::of(&fs::read(&image)?).to_string() != sha {
                return Err("finish asset digest mismatch".into());
            }
            let mut maps = serde_json::Map::new();
            maps.insert(role.into(), json!({"path":image.canonicalize()?,"expected_sha256":sha}));
            let result = s.execute(
                "render.surface.import",
                &json!({"name":plan.name,"set":config(),"body_index":idx,
          "body_name":a.name,"frame":a.frame,"maps":maps,
          "provenance":{"author":"Penumbra","source":"Procedural fixture library","license":"CC0-1.0"}}),
            )?;
            if result["self_contained"] != true {
                return Err("finish map was not embedded".into());
            }
        }
        if matches!(a.kind, Kind::CoatedPaint) {
            let rev = s.revision;
            s.execute(
                "render.coat.bind",
                &json!({"name":plan.name,"set":config(),"body_index":idx,"body_name":a.name,
        "expected_revision":rev,"coat":{"weight":0.55,"roughness":0.19,"ior":1.48}}),
            )?;
        }
    }
    if !s.doc.render.setups.contains_key(&plan.name) {
        s.execute("render.settings.set", &json!({"name":plan.name,"set":config()}))?;
    }
    let final_rows = inventory(s)?;
    for a in &plan.assignments {
        let x = select(&rows, &a.name, &a.stable_target)?;
        let y = select(&final_rows, &a.name, &a.stable_target)?;
        if x["bounds"] != y["bounds"] || x["triangles"] != y["triangles"] {
            return Err("finish application changed geometry".into());
        }
    }
    let final_scene = product_scene::extract(s)?;
    if final_scene.meshes.len() != original.meshes.len() || final_rows.len() != rows.len() {
        return Err("finish application changed visible body count".into());
    }
    for r in final_rows.iter().filter(|r| !seen.contains(&r["ordinal"].as_u64().unwrap_or(u64::MAX))) {
        let n = r["ordinal"].as_u64().ok_or("missing unaffected ordinal")? as usize;
        let before = original.meshes.get(n).ok_or("missing prior unaffected body")?;
        let after = final_scene.meshes.get(n).ok_or("missing current unaffected body")?;
        if !rows.contains(r) || before.surface != after.surface || before.transmission.is_some() != after.transmission.is_some() {
            return Err("finish application changed another body".into());
        }
    }
    Ok(())
}
fn lower(s: &mut Session, name: &str) -> R<(ProductScene, Option<Arc<RuntimeTextures>>)> {
    let rows = inventory(s)?;
    let mut scene = product_scene::extract(s)?;
    let setup = s.doc.render.setups.get(name).ok_or("saved material setup not found")?;
    let resolve = |target: Value| -> R<(usize, String)> {
        let mut found = rows.iter().filter(|r| r["stable_target"] == target);
        let r = found.next().ok_or("material target is stale")?;
        if found.next().is_some() {
            return Err("duplicate stable target".into());
        }
        Ok((r["ordinal"].as_u64().ok_or("missing render ordinal")? as usize, r["name"].as_str().ok_or("missing render label")?.into()))
    };
    for b in setup.coats.iter() {
        if b.coat.flakes.is_some() {
            return Err("flake materials are not implemented in this fixture".into());
        }
        let (i, label) = resolve(serde_json::to_value(&b.target)?)?;
        let mesh = scene.meshes.get_mut(i).filter(|m| m.name == label).ok_or("coat target mismatch")?;
        if !mesh.faces.is_empty() || mesh.transmission.is_some() {
            return Err("ambiguous coat target".into());
        }
        mesh.surface = Some(mesh.surface.ok_or("missing opaque paint")?.with_clear_coat(b.coat.to_runtime()?));
    }
    let world = s.world_state()?;
    let vec = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let arr = |x: Vec3| [x.x, x.y, x.z];
    let mut binds = vec![];
    for b in setup.surfaces.iter() {
        let (index, label) = resolve(serde_json::to_value(&b.target)?)?;
        let xf = &world.body(&label).ok_or("texture body is stale")?.source_transform;
        let SurfaceSource::Embedded(map) = &b.source else { return Err("fixture requires portable embedded maps".into()) };
        let read = |id: Option<HdrId>, r: MapRole| -> R<Option<TextureMap>> {
            let Some(id) = id else { return Ok(None) };
            let res = s.doc.render.texture_resources.required(&id)?;
            if HdrId::of(res.bytes()) != id {
                return Err("embedded map digest mismatch".into());
            }
            Ok(Some(TextureMap::new_portable(res.bytes().to_vec(), r)?))
        };
        if map.roughness.is_some() || map.metallic.is_some() {
            return Err("unsupported map role in this bounded library".into());
        }
        let f = b.local_frame;
        binds.push(TextureBinding {
            body_index: index,
            body_name: label,
            frame: PlanarFrame {
                origin: arr(apply_point(xf, vec(f.origin))),
                u: arr(apply_vector(xf, vec(f.u))),
                v: arr(apply_vector(xf, vec(f.v))),
            },
            normal_strength: b.normal_strength,
            base_color: read(map.base_color, MapRole::BaseColor)?,
            normal: read(map.normal_open_gl, MapRole::NormalOpenGl)?,
            roughness: None,
            metallic: None,
            base_color_mode: BaseColorMode::Replace,
            flip_v: map.flip_v,
        });
    }
    let resources = if binds.is_empty() { None } else { Some(Arc::new(RuntimeTextures::new(binds)?)) };
    Ok((scene, resources))
}
fn save_new(path: &Path, data: &[u8]) -> R<()> {
    let path = path.to_owned();
    let tmp = path.with_extension(format!("penumbra-{}.pending", std::process::id()));
    let mut f = fs::OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let res = (|| -> R<()> {
        f.write_all(data)?;
        f.sync_all()?;
        fs::hard_link(&tmp, &path)?;
        Ok(())
    })();
    fs::remove_file(tmp)?;
    res
}
fn render(host: &ImageHost, out: &Path, key: &str, i: u64, s: &mut Session, target: [f64; 3], w: u32, h: u32, dist: f64, quick: bool) -> R<()> {
    let (scene, mut maps) = lower(s, SETUP)?;
    if key.ends_with("control") {
        maps = None;
    }
    let mut r: ImageRequest = serde_json::from_value(json!({"width":w,"height":h,"transparent_background":true,"background":[0,0,0],
   "camera":{"target":target,"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":dist,"fov":0.0}}))?;
    r.textures = maps;
    let o: JobOptions = serde_json::from_value(json!({"samples":if quick{8}else{72},"seed":37,"max_depth":2,"linear_exr":true,"exposure_ev":1.0,
 "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.58,0.58,0.57],"color":[1.,1.,1.],"intensity":3.0}]}}))?;
    let p = host.prepare_submission(scene, r, o, None, CancelToken::default())?;
    let j = host.submit_prepared(JobId { session: 50, serial: i, generation: 1 }, 1, p)?;
    let status = j.wait_timeout(Duration::from_secs(30))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", status.error).into());
    }
    let f = j.frame()?.ok_or("no master")?;
    fs::write(out.join(format!("{key}.png")), f.png())?;
    fs::write(out.join(format!("{key}.exr")), f.linear_exr().ok_or("no raw master")?)?;
    Ok(())
}
fn demo(assets: &Path, out: &Path, quick: bool) -> R<()> {
    fs::create_dir(out)?;
    let mut s = Session::default();
    let cases = [
        ("Molded plastic", "plastic_matte", -26., 13., None),
        ("Printed PLA", "printed_pla", 0., 13., Some(json!({"origin":[0.,13.,2.],"u":[0.8,0.,0.],"v":[0.,2.,0.]}))),
        ("Matte rubber", "matte_rubber", 26., 13., None),
        ("Paint with clearcoat", "coated_paint", -26., -13., None),
        ("Wood parallel A", "wood_satin", 0., -13., Some(json!({"origin":[0.,-13.,2.],"u":[20.,0.,0.],"v":[0.,20.,0.]}))),
        ("Wood parallel B", "wood_satin", 26., -13., Some(json!({"origin":[26.,-13.,2.],"u":[0.,20.,0.],"v":[-20.,0.,0.]}))),
    ];
    for (label, _, x, y, _) in &cases {
        s.execute("solid.box", &json!({"length":20,"width":20,"height":2,"corner":[x-10.,y-10.,0.],"operation":"new","body_name":label}))?;
    }
    s.execute(
        "solid.box",
        &json!({"length":4,"width":4,"height":3,"corner":[64.,0.,0.],
       "operation":"new","body_name":"Unassigned reference"}),
    )?;
    s.execute(
        "appearance.assign",
        &json!({"bodies":["Unassigned reference"],"color":"#b9bec2","opacity":1.0,
       "pbr":{"metallic":1.0,"roughness":0.29,"dielectric_ior":1.5}}),
    )?;
    let rows = inventory(&mut s)?;
    let data=cases.iter().map(|(label,k,_,_,f)|json!({"name":label,"kind":k,"stable_target":rows.iter().find(|r|r["name"]==*label).unwrap()["stable_target"],"frame":f})).collect::<Vec<_>>();
    let base = solidcraft_io::write_design_container(&s.doc)?;
    save_new(&out.join("unassigned-coupons.sc"), &base)?;
    fs::write(out.join("material-plan.json"), serde_json::to_vec_pretty(&json!({"name":SETUP,"assignments":data}))?)?;
    let make = |values: Vec<Value>| -> R<Plan> { Ok(serde_json::from_value(json!({"name":SETUP,"assignments":values}))?) };
    let mut malformed = data.clone();
    malformed[0]["stable_target"] = json!({"feature":999});
    let mut bad = Session::new(solidcraft_io::read_design(&base)?);
    assert!(apply(&mut bad, &make(malformed)?, assets).err().unwrap().to_string().contains("identity changed"));
    let mut duplicate = data.clone();
    duplicate.push(data[0].clone());
    let mut bad = Session::new(solidcraft_io::read_design(&base)?);
    assert!(apply(&mut bad, &make(duplicate)?, assets).is_err());
    let mut tint = data.clone();
    tint[4]["pigment"] = json!("#ffffff");
    let mut bad = Session::new(solidcraft_io::read_design(&base)?);
    assert!(apply(&mut bad, &make(tint)?, assets).err().unwrap().to_string().contains("would be ignored"));
    apply(&mut s, &make(data)?, assets)?;
    let document = solidcraft_io::write_design_container(&s.doc)?;
    save_new(&out.join("material-library.sc"), &document)?;
    let mut fresh = Session::new(solidcraft_io::read_design(&document)?);
    let host = wavefront::host()?;
    for (idx, key, session, xyz, w, h, dist) in
        [(1, "all-finishes", &mut s, [0., 0., 2.], 576, 384, 69.), (2, "reopened", &mut fresh, [0., 0., 2.], 576, 384, 69.)]
    {
        render(&host, out, key, idx, session, xyz, w, h, dist, quick)?;
    }
    render(&host, out, "wood-x", 3, &mut fresh, [0., -13., 2.], 192, 192, 11., quick)?;
    render(&host, out, "wood-y", 4, &mut fresh, [26., -13., 2.], 192, 192, 11., quick)?;
    render(&host, out, "pla", 5, &mut fresh, [0., 13., 2.], 192, 192, 8., quick)?;
    render(&host, out, "pla-control", 6, &mut fresh, [0., 13., 2.], 192, 192, 8., quick)?;
    Ok(())
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let a = std::env::args_os().collect::<Vec<_>>();
    match a.get(1).and_then(|x| x.to_str()) {
        Some("demo") if a.len() == 5 => {
            if a[4] != "all" && a[4] != "quick" {
                return Err("unknown quality profile".into());
            }
            demo(Path::new(&a[2]), Path::new(&a[3]), a[4] == "quick")
        }
        Some("apply") if a.len() == 6 => {
            let mut s = Session::new(solidcraft_io::read_design(&fs::read(&a[2])?)?);
            let plan: Plan = serde_json::from_slice(&fs::read(&a[3])?)?;
            apply(&mut s, &plan, Path::new(&a[4]))?;
            let b = solidcraft_io::write_design_container(&s.doc)?;
            let mut after = Session::new(solidcraft_io::read_design(&b)?);
            let _ = lower(&mut after, &plan.name)?;
            save_new(Path::new(&a[5]), &b)
        }
        _ => Err("usage: demo ASSET_ROOT NEW_OUT all|quick | apply INPUT.sc PLAN.json ASSET_ROOT NEW_OUTPUT.sc".into()),
    }
}
