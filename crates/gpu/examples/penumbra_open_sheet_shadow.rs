//! Native acceptance for *light* transmitted by an open sheet.
//! The camera sees the receiver directly. Only the oblique light crosses
//! the sheet. Use `author` to check the design round trip without a GPU,
//! or `native` to render and compare both Penumbra executors. Each command
//! takes an output directory that does not yet exist.
use serde_json::json;
use sha2::{Digest, Sha256};
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{JobId, Phase};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

type R<T> = Result<T, Box<dyn Error>>;
const RECEIVER: &str = "Matte receiver";
const SIZE: (u32, u32) = (160, 120);
const ETA: f64 = 1.5;
const SETUPS: [(&str, bool, f64, bool); 5] = [
    ("false", false, 2.0, false),
    ("true-neutral", true, 2.0, false),
    ("true-tint2", true, 2.0, true),
    ("true-tint4", true, 4.0, true),
    ("unmarked-rough-rejected", false, 2.0, false),
];
fn sigma(tint: bool) -> [f64; 3] {
    use cad_geom::det::DetMath;
    use solidcraft_engine::doc::appearance_pack::{self, GlassBoundary, Recipe};
    if !tint {
        return [0.; 3];
    }
    let preset = appearance_pack::find("starter.glass.thin-clear").expect("Thin Clear Sheet");
    let Recipe::Glass(recipe) = preset.recipe else { panic!("expected optical glass") };
    recipe.validate().expect("valid starter glass");
    let GlassBoundary::Thin { thickness_mm } = recipe.boundary else { panic!("expected sheet") };
    assert_eq!((recipe.dielectric_ior, thickness_mm, recipe.reference_path_mm), (ETA, 2.0, 2.0));
    assert_eq!(recipe.transmission_linear_rgb, [0.95, 0.98, 0.99]);
    recipe.transmission_linear_rgb.map(|x| -x.det_ln() / recipe.reference_path_mm)
}
fn sheet_obj() -> &'static str {
    // One oriented triangle: no internal diagonal/shared edge. Front receiver
    // normal -Y, y=-16, x=[11,15], z=[-4,4]. Camera looks at y=0.
    "o OpticalTriangle\nv 11 -16 -4\nv 15 -16 -4\nv 13 -16 4\nf 1 2 3\n"
}
fn settings(s: &mut Session, name: &str) -> R<()> {
    s.execute(
        "render.settings.set",
        &json!({"name":name,"set":{
        "backend":"builtin","mode":"final","width":SIZE.0,"height":SIZE.1,
        "camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.0,"distance":60.0,"fov":0.3},
        "job":{"method":"gpu_path","transparent_background":false,"options":{
            "samples":32,"seed":137,"max_depth":3,"linear_exr":true,"denoise":false,
            "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.6,-0.8,0.0],
              "color":[1.0,1.0,1.0],"intensity":2.0}]}}}}}),
    )?;
    Ok(())
}
fn geometry(s: &Session, has_lens: bool) -> R<()> {
    let p = solidcraft_engine::product_scene::extract(s)?;
    assert_eq!(p.meshes.len(), if has_lens { 2 } else { 1 });
    let receiver = p.meshes.iter().find(|m| m.name == RECEIVER).ok_or("receiver absent")?;
    assert_eq!(receiver.mesh.triangles.len(), 12);
    assert_eq!(receiver.color, [255; 3]);
    assert!(receiver.surface.is_none() && receiver.faces.is_empty());
    if has_lens {
        let lens = p.meshes.iter().find(|m| m.name != RECEIVER).ok_or("lens absent")?;
        assert_eq!(lens.mesh.triangles.len(), 1);
        let mut points = lens.mesh.triangles[0].map(|i| {
            let p = lens.mesh.positions[i as usize];
            [p.x, p.y, p.z]
        });
        points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(points, [[11.0, -16.0, -4.0], [13.0, -16.0, 4.0], [15.0, -16.0, -4.0]]);
    }
    Ok(())
}
fn author(out: &Path, kind: &str) -> R<Vec<u8>> {
    let mut s = Session::default();
    s.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    let lens = if kind == "bare" {
        None
    } else {
        let path = out.join("open-shadow-triangle.obj");
        fs::write(&path, sheet_obj())?;
        let inserted = s.execute("file.insert_mesh", &json!({"path":path}));
        fs::remove_file(&path)?;
        inserted?;
        let capture = s.execute("render.scene", &json!({}))?;
        let b = &capture["bodies"][0];
        assert_eq!(b["triangles"], 1, "fixture must retain the actual single open sheet");
        let name = b["name"].as_str().ok_or("missing lens name")?.to_owned();
        // Black opaque control prevents an indirect bounce at the blocker;
        // optical setup's opacity proxy is not used as extinction.
        s.execute(
            "appearance.assign",
            &json!({"bodies":[name],"color":"#000000",
          "opacity":if kind=="opaque"{1.0}else{0.35}}),
        )?;
        Some(name)
    };
    s.execute(
        "solid.box",
        &json!({"length":16,"width":1,"height":16,"corner":[-8,0,-8],
      "operation":"new","body_name":RECEIVER}),
    )?;
    s.execute("appearance.assign", &json!({"bodies":[RECEIVER],"color":"#ffffff","opacity":1.0}))?;
    let capture = s.execute("render.scene", &json!({}))?;
    let bodies = capture["bodies"].as_array().ok_or("missing capture")?;
    assert_eq!(bodies.len(), if lens.is_some() { 2 } else { 1 });
    let target = bodies.iter().find(|b| b["name"] == RECEIVER).ok_or("receiver absent")?;
    assert_eq!(target["triangles"], 12);
    assert_eq!(target["bounds"], json!({"min":[-8.0,0.0,-8.0],"max":[8.0,1.0,8.0]}));
    if let Some(name) = &lens {
        let l = bodies.iter().find(|b| b["name"] == *name).ok_or("lens lost after receiver authoring")?;
        assert_eq!(l["triangles"], 1);
        assert_eq!(l["bounds"], json!({"min":[11.0,-16.0,-4.0],"max":[15.0,-16.0,4.0]}));
    }
    let source = (s.doc.features.clone(), s.doc.materials.clone(), s.doc.appearances.clone());
    if kind == "optical" {
        let catalog = s.execute("render.library.targets", &json!({}))?;
        let lens = lens.as_ref().unwrap();
        let target =
            catalog["items"].as_array().ok_or("missing library targets")?.iter().find(|r| r["name"] == *lens).ok_or("missing stable lens")?;
        for (name, marked, thickness, tinted) in SETUPS {
            settings(&mut s, name)?;
            let mut optics = json!({"boundary":"thin_sheet","ior":ETA,"thickness_mm":thickness,
                "absorption_per_mm":sigma(tinted),"shadow_transmission":marked});
            if name == "unmarked-rough-rejected" {
                optics["model"] = json!({"roughness":0.25});
            }
            let bind = s.execute(
                "render.optics.bind",
                &json!({"name":name,"body_index":target["ordinal"],
                "body_name":lens,"expected_revision":s.revision,"optics":optics}),
            )?;
            assert_eq!(bind["geometry_and_engineering_unchanged"], true);
            assert_eq!(bind["setup"]["optics"][0]["target"], target["stable_target"]);
            assert_eq!(bind["setup"]["optics"][0]["optics"]["shadow_transmission"], marked);
        }
        // A rough marked thin sheet is invalid at authoring, before host selection.
        let prior = s.doc.clone();
        let revision = s.revision;
        let err = s
            .execute(
                "render.optics.bind",
                &json!({"name":"true-neutral","body_index":target["ordinal"],
                "body_name":lens,"expected_revision":revision,"replace":true,
                "optics":{"boundary":"thin_sheet","ior":ETA,"thickness_mm":2.0,
                    "absorption_per_mm":[0.0,0.0,0.0],"shadow_transmission":true,
                    "model":{"roughness":0.25}}}),
            )
            .expect_err("rough marked thin sheet must not save");
        assert!(err.to_string().contains("rough thin-sheet Glass requires disabled straight transmitted shadows"), "{err}");
        assert_eq!(s.revision, revision);
        assert!(Arc::ptr_eq(&prior, &s.doc));
    } else {
        settings(&mut s, kind)?;
    }
    assert_eq!(s.doc.features, source.0);
    assert_eq!(s.doc.materials, source.1);
    assert_eq!(s.doc.appearances, source.2);
    geometry(&s, lens.is_some())?;
    let bytes = solidcraft_io::write_design_container(&s.doc)?;
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes)?);
    assert_eq!(reopened.doc.render, s.doc.render);
    assert_eq!(reopened.doc.features, source.0);
    assert_eq!(reopened.doc.materials, source.1);
    assert_eq!(reopened.doc.appearances, source.2);
    assert_eq!(reopened.execute("render.scene", &json!({}))?, capture, "same saved identities, bounds, geometry");
    geometry(&reopened, lens.is_some())?;
    if kind == "optical" {
        for (name, marked, thickness, tinted) in SETUPS {
            let o = reopened.doc.render.setups[name].optics.iter().next().ok_or("missing saved sheet")?.optics;
            assert_eq!((o.ior, o.thickness_mm, o.absorption_per_mm), (ETA, thickness, sigma(tinted)));
            assert_eq!(o.shadow_transmission, marked);
            if name == "unmarked-rough-rejected" {
                assert_eq!(o.model.map(|model| model.roughness), Some(0.25));
            } else {
                assert!(o.model.is_none());
            }
        }
    }
    Ok(bytes)
}
fn native_image(out: &Path, host: &solidcraft_render::job::ImageHost, bytes: &[u8], name: &str, optical: bool) -> R<()> {
    let mut s = Session::new(solidcraft_io::read_design(bytes)?);
    geometry(&s, name != "bare")?;
    s.register_render_job_host(host.clone())?;
    let doc = s.doc.clone();
    let params = json!({"setup":name,"experimental_executor":"wavefront_v2"});
    let checked = s.execute("render.preflight", &params)?;
    assert_eq!(checked["resolved"]["executor"], wavefront::EXECUTOR_ID);
    assert_eq!(checked["resolved"]["width"], SIZE.0);
    assert_eq!(checked["resolved"]["height"], SIZE.1);
    if optical {
        assert_eq!(checked["transparency"], "physical_transmission");
        assert_eq!(checked["refraction"], true);
    }
    assert_eq!(checked["options"]["max_depth"], 3);
    assert_eq!(checked["options"]["samples"], 32);
    let started = s.execute("render.start", &params)?;
    assert_eq!(started["resolved"]["executor"], wavefront::EXECUTOR_ID);
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let job = s.render_job_handle(id)?;
    if !job.wait_work_released_timeout(Duration::from_secs(60)) {
        let _ = job.cancel();
        return Err("native open-sheet shadow work did not retire".into());
    }
    let status = job.status()?;
    assert_eq!(status.progress.phase, Phase::Completed, "{status:?}");
    let frame = job.frame()?.ok_or("missing native frame")?;
    assert_eq!(frame.info.executor.as_str(), wavefront::EXECUTOR_ID);
    assert_eq!(frame.info.job, id);
    let completed = s.execute("render.status", &json!({"job":id}))?;
    assert_eq!(completed["job"], started["job"]);
    let exr = frame.linear_exr().ok_or("missing retained linear EXR")?;
    let master = frame.linear_master_info().ok_or("missing linear master identity")?;
    assert_eq!(master.sha256, format!("{:x}", Sha256::digest(exr)));
    assert_eq!(master.bytes, exr.len() as u64);
    assert_eq!(frame.info.png_sha256, format!("{:x}", Sha256::digest(frame.png())));
    assert_eq!(frame.info.png_bytes, frame.png().len() as u64);
    fs::write(out.join(format!("{name}.png")), frame.png())?;
    fs::write(out.join(format!("{name}.exr")), exr)?;
    assert!(Arc::ptr_eq(&doc, &s.doc));
    fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&json!({
            "setup":name,"preflight":checked,"started":started,"completed":completed,"frame":frame.info,
            "capture":s.execute("render.scene",&json!({}))?,"source_generation":s.revision,
            "linear_master":master,"fixture_sha256":format!("{:x}",Sha256::digest(bytes))
        }))?,
    )?;
    Ok(())
}
fn refusal(host: &solidcraft_render::job::ImageHost, bytes: &[u8]) -> R<()> {
    let mut s = Session::new(solidcraft_io::read_design(bytes)?);
    s.register_render_job_host(host.clone())?;
    let doc = s.doc.clone();
    for cmd in ["render.preflight", "render.start"] {
        let err = s
            .execute(cmd, &json!({"setup":"unmarked-rough-rejected","experimental_executor":"wavefront_v2"}))
            .expect_err("rough sheet cannot silently become smooth or opaque");
        assert!(err.to_string().contains("require smooth nondispersive whole-body optics"), "unexpected refusal: {err}");
        assert!(s.render_queue_state().job.is_none());
    }
    assert!(s.render_retained_results()?.is_empty());
    assert!(Arc::ptr_eq(&doc, &s.doc));
    Ok(())
}
fn native(out: &Path, designs: &[(String, Vec<u8>)]) -> R<()> {
    let host = wavefront::tiled_final_host()?;
    let r = (|| -> R<()> {
        for (kind, bytes) in designs {
            if kind == "optical" {
                for name in ["false", "true-neutral", "true-tint2", "true-tint4"] {
                    native_image(out, &host, bytes, name, true)?;
                }
                refusal(&host, bytes)?;
                // Fresh Session and unchanged source, then verify exact same EXR
                // bytes; never average failed arms into a successful result.
                let first = fs::read(out.join("true-tint2.exr"))?;
                let repeat = out.join("repeat");
                fs::create_dir(&repeat)?;
                native_image(&repeat, &host, bytes, "true-tint2", true)?;
                assert_eq!(fs::read(repeat.join("true-tint2.exr"))?, first);
            } else {
                native_image(out, &host, bytes, kind, false)?;
            }
        }
        Ok(())
    })();
    let stopped = host.close(Duration::from_secs(5));
    r?;
    if !stopped {
        return Err("tiled host did not retire".into());
    }
    drop(host);
    // Compare the same reopened scene with the ordinary Penumbra executor.
    // Never use this as a fallback for a failed tiled job.
    let standard = wavefront::host()?;
    let result = (|| -> R<()> {
        let dir = out.join("standard");
        fs::create_dir(&dir)?;
        let (_, bytes) = designs.iter().find(|(kind, _)| kind == "optical").ok_or("missing marked scene")?;
        for name in ["true-tint2", "false"] {
            native_image(&dir, &standard, bytes, name, true)?;
            for ext in ["exr", "png"] {
                let file = format!("{name}.{ext}");
                if fs::read(out.join(&file))? != fs::read(dir.join(&file))? {
                    return Err(format!("standard and tiled disagree for {file}").into());
                }
            }
        }
        Ok(())
    })();
    let stopped = standard.close(Duration::from_secs(5));
    result?;
    if !stopped {
        return Err("standard host did not retire".into());
    }
    Ok(())
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 || !(args[1] == "author" || args[1] == "native") {
        return Err("usage: author|native NEW_DIR".into());
    }
    fs::create_dir(&args[2])?;
    let out = fs::canonicalize(&args[2])?;
    let mut designs = Vec::new();
    for kind in ["bare", "opaque", "optical"] {
        let bytes = author(&out, kind)?;
        fs::write(out.join(format!("{kind}.sc")), &bytes)?;
        designs.push((kind.to_owned(), bytes));
    }
    if args[1] == "native" {
        native(&out, &designs)?;
    }
    Ok(())
}

#[test]
fn saved_shadow_setups_preserve_geometry_and_optics() -> R<()> {
    solidcraft_engine_app::install();
    let serial = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let out = std::env::temp_dir().join(format!("solidcraft-shadow-{}-{serial}", std::process::id()));
    fs::create_dir(&out)?;
    let result = ["bare", "opaque", "optical"].into_iter().try_for_each(|kind| author(&out, kind).map(|_| ()));
    fs::remove_dir_all(&out)?;
    result
}
