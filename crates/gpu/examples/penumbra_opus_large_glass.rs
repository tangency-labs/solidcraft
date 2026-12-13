//! Original recovered Opus polished-glass geometry under isolated studio lighting.
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_geom::MeshGeom;
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{
    error::Error,
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 4 {
        return Err("usage: penumbra_opus_optics_probe RECOVERED_FINE DESIGN_SETUP_JSON NEW_OUTPUT_DIR".into());
    }
    let out = Path::new(&a[3]);
    fs::create_dir(out)?;
    let bytes = fs::read(&a[1])?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("unexpected input size".into());
    }
    let mut scene = Session::new(solidcraft_io::read_design(&bytes)?);
    let inv = scene.execute("render.scene", &json!({}))?;
    let original_design = scene.doc.to_json();
    let mesh = product_scene::extract(&scene)?;
    let rows = inv["bodies"].as_array().ok_or("missing native inventory")?;
    if rows.len() != 511 || mesh.meshes.len() != 511 {
        return Err("not the audited OPUS IV capture".into());
    }
    let doc: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    let bindings = doc["setup"]["optics"].as_array().ok_or("missing original optics")?;
    if doc["name"] != "OPUS Master" || bindings.len() != 30 {
        return Err("not the saved OPUS Master settings".into());
    }
    let host = wavefront::large_polished_glass_benchmark_host()?;
    let standard = wavefront::host()?;
    let mut guards = Vec::new();
    let mut reports = Vec::new();
    for entry in bindings {
        let authored_target = &entry["target"];
        let candidates: Vec<_> = rows.iter().filter(|row| row["stable_target"] == *authored_target).collect();
        if candidates.len() != 1 {
            return Err(format!("unresolved optical target {authored_target}").into());
        }
        let row = candidates[0];
        let count = row["triangles"].as_u64().ok_or("triangle count")?;
        let name = row["name"].as_str().ok_or("name")?;
        if !["Glass - smoked rounded toroid", "Glass - clear calibration sphere", "S2 - amber solid ellipsoid"].contains(&name) {
            continue;
        }
        assert!((3968..=5120).contains(&count));
        let ordinal = row["ordinal"].as_u64().ok_or("ordinal")? as usize;
        let mut body = mesh.meshes.get(ordinal).ok_or("body ordinal")?.clone();
        if row["name"] != body.name || count != body.mesh.triangles.len() as u64 {
            return Err("source mesh identity mismatch".into());
        }
        let optics = &entry["optics"];
        let ior = optics["ior"].as_f64().ok_or("ior")?;
        let e: [f64; 3] = serde_json::from_value(optics["absorption_per_mm"].clone())?;
        if optics["boundary"] != "closed_mesh" || optics["shadow_transmission"] != true || optics["subsurface"] != Value::Null {
            return Err("unexpected original optics".into());
        }
        let transmission = Transmission::new(Vec3::new(e[0], e[1], e[2]), None)?;
        let surface = OpaqueSurface::new(Vec3::ZERO, 0.0, 0.5, ior)?;
        body.surface = Some(surface);
        body.transmission = Some(transmission);
        body.faces.clear();
        let bounds = body.mesh.bounds();
        let target = (bounds.min + bounds.max) * 0.5;
        let biggest = (bounds.max - bounds.min).x.max((bounds.max - bounds.min).y).max((bounds.max - bounds.min).z);
        let fov = 0.52;
        let request: ImageRequest = serde_json::from_value(json!({
            "camera":{"target":[target.x,target.y,target.z],"yaw":-0.83,"pitch":0.73,"distance":2.35*biggest,"fov":fov},
            "width":416,"height":296,"background":[18,23,34],"transparent_background":false
        }))?;
        let light_z = target.z + biggest * 1.7;
        let options: JobOptions = serde_json::from_value(json!({
           "samples":48,"max_depth":12,"seed":37,"linear_exr":true,"lighting":{
              "environment":[0.28,0.34,0.47],"area_lights":[
                 {"center":[target.x-biggest,target.y-biggest,light_z],"u":[0,biggest*0.46,0],"v":[biggest*0.45,0,0],"radiance":[7,5.6,4.7]},
                 {"center":[target.x+biggest,target.y+biggest,light_z],"u":[0,biggest*0.45,0],"v":[biggest*0.46,0,0],"radiance":[4.1,5.8,8.0]}
              ]
           }
        }))?;
        let mut original_body = body.clone();
        original_body.transmission = Some(transmission.with_shadow_transmission(true));
        let authored = ProductScene { meshes: vec![original_body], bounds };
        let original_block = host
            .prepare_submission(authored, request.clone(), options, None, CancelToken::default())
            .err()
            .ok_or("authored path unexpectedly accepted shadow proxy")?;
        assert!(original_block.to_string().contains("straight transparent shadows"), "{original_block}");
        let mut stage = Session::default();
        stage.execute(
            "solid.box",
            &json!({"length":4.2*biggest,"width":4.2*biggest,"height":2.0,
            "corner":[target.x-2.1*biggest,target.y-2.1*biggest,bounds.min.z-biggest*0.055-2.0],
            "body_name":"Slate stage","operation":"new"}),
        )?;
        stage.execute("appearance.assign", &json!({"bodies":["Slate stage"],"color":"#546a88","opacity":1}))?;
        let mut staged = product_scene::extract(&stage)?;
        let shell_studio = ProductScene { bounds: bounds.union(&staged.bounds), meshes: vec![body.clone(), staged.meshes.remove(0)] };
        let prep = |s: ProductScene, req: ImageRequest, opt: JobOptions| host.prepare_submission(s, req, opt, None, CancelToken::default());
        let ordinary = standard
            .prepare_submission(shell_studio.clone(), request.clone(), options, None, CancelToken::default())
            .err()
            .ok_or("ordinary host unexpectedly admitted large optical mesh")?
            .to_string();
        assert!(ordinary.contains("certified cuboid"), "{ordinary}");
        if count == 5120 {
            let denied = |label: &str, s: ProductScene, req: ImageRequest, opt: JobOptions, expect: &str| {
                let err = prep(s, req, opt).err().unwrap().to_string();
                assert!(err.contains(expect), "{label}: {err}");
                json!([label, err])
            };
            let mut off = shell_studio.clone();
            off.meshes[0].transmission = None;
            guards.push(denied("no optics", off, request.clone(), options, "exactly one optical"));
            let mut two = shell_studio.clone();
            two.meshes[1].transmission = body.transmission;
            guards.push(denied("two media", two, request.clone(), options, "exactly one optical"));
            let mut over = shell_studio.clone();
            let m = std::sync::Arc::make_mut(&mut over.meshes[0].mesh);
            m.triangles.push(m.triangles[0]);
            guards.push(denied("5121 faces", over, request.clone(), options, "129..5120"));
            let mut opt = options;
            opt.samples = 49;
            guards.push(denied("49 samples", shell_studio.clone(), request.clone(), opt, "48 samples"));
            let mut req = request.clone();
            req.width = 512;
            guards.push(denied("over film", shell_studio.clone(), req, options, "131072 pixels"));
            let mut contact = shell_studio.clone();
            let m = std::sync::Arc::make_mut(&mut contact.meshes[1].mesh);
            for p in &mut m.positions {
                p.z += biggest * 0.055 + 1.0;
            }
            guards.push(denied("touching or overlapping bounds", contact, request.clone(), options, "touching or overlapping"));
        }
        let captured = shell_studio;
        let before = Instant::now();
        let key = format!("optical-{ordinal}");
        let mut report = json!({"name":row["name"],"triangles":count,"original_shadow_proxy":true,
            "fixture_shadow_proxy":false,"isolated_optical_mesh":true,"synthetic_opaque_studio_floor":true,"standard_host_explicitly_refused":ordinary,"saved_setup_explicitly_refused":original_block.to_string(),
            "authoritative_target":authored_target,"camera_target":target,"author_absorption_per_mm":e,"ior":ior});
        match host.prepare_submission(captured, request, options, None, CancelToken::default()) {
            Err(e) => {
                report["preflight_refused"] = json!(e.to_string());
            }
            Ok(p) => {
                report["checked_admission"] = json!(p.admission());
                report["check_wall_ms"] = json!(before.elapsed().as_secs_f64() * 1000.);
                let render_started = Instant::now();
                let id = JobId { session: 1, serial: ordinal as u64 + 1, generation: 1 };
                let h = host.submit_prepared(id, 1, p)?;
                let status = h.wait_timeout(Duration::from_secs(60))?;
                if status.progress.phase == Phase::Completed {
                    let f = h.frame()?.ok_or("missing frame")?;
                    fs::write(out.join(format!("{key}.png")), f.png())?;
                    fs::write(out.join(format!("{key}.exr")), f.linear_exr().ok_or("missing EXR")?)?;
                    fs::write(out.join(format!("{key}.json")), serde_json::to_vec_pretty(&status)?)?;
                    report["rendered"] = json!(key);
                    report["start_through_frame_wall_ms"] = json!(render_started.elapsed().as_secs_f64() * 1000.);
                } else {
                    report["render_failed"] = json!(status.error);
                }
            }
        }
        reports.push(report);
    }
    assert_eq!(scene.doc.to_json(), original_design);
    assert_eq!(reports.len(), 3);
    fs::write(out.join("guards.json"), serde_json::to_vec_pretty(&guards)?)?;
    assert_eq!(reports.iter().filter(|r| r.get("rendered").is_some()).count(), 3, "{reports:?}");
    fs::write(out.join("receipts.json"), serde_json::to_vec_pretty(&reports)?)?;
    println!("{}", serde_json::to_string_pretty(&reports)?);
    Ok(())
}
