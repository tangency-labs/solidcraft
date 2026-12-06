//! Reopen an authored shot and report normal Tiled Final admission twice.
//! The reduced request changes only raster dimensions and never starts a job.
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{JobId, Phase};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

fn status(s: &mut Session, input: Value) -> Value {
    match s.execute("render.preflight", &input) {
        Ok(v) => {
            json!({"admitted":true,"executor":v["resolved"]["executor"],"render_launched":false})
        }
        Err(e) => json!({"admitted":false,"refusal":e.to_string(),"render_launched":false}),
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let strict = args.len() == 3 && args[2] == "--strict";
    if !(args.len() == 2 || strict || args.len() == 6 && args[2] == "--pilot") {
        return Err("usage: penumbra_preserved_contact_gate DESIGN SHOT [--strict | --pilot NEW_OUTPUT SCALE SPP]".into());
    }
    let path = Path::new(&args[0]);
    let shot = args[1].to_str().ok_or("invalid shot name")?;
    let before = fs::read(path)?;
    let mut scene = Session::new(solidcraft_io::read_design(&before)?);
    let doc = Arc::clone(&scene.doc);
    scene.register_render_job_host(if strict { wavefront::tiled_final_strict_host()? } else { wavefront::tiled_final_host()? })?;
    let inventory = scene.execute("render.scene", &json!({}))?;
    let rows = inventory["bodies"]
        .as_array()
        .ok_or("missing authored bodies")?;
    let response = scene.execute("render.settings.get", &json!({"name":shot}))?;
    let setup = response["setup"]
        .as_object()
        .ok_or("missing authored setup")?
        .clone();
    let mut pilot = setup.clone();
    let width = setup["width"]
        .as_u64()
        .filter(|x| *x > 0)
        .ok_or("invalid saved width")?;
    let height = setup["height"]
        .as_u64()
        .filter(|x| *x > 0)
        .ok_or("invalid saved height")?;
    // Use a common exact factor, preserving the saved aspect ratio.
    let scale = [8, 4, 2, 1]
        .into_iter()
        .find(|f| width % f == 0 && height % f == 0)
        .unwrap();
    pilot.insert("width".into(), json!(width / scale));
    pilot.insert("height".into(), json!(height / scale));
    assert!(
        pilot
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "width" | "height"))
            .all(|(k, v)| setup.get(k) == Some(v))
    );
    let rig = &setup["job"]["options"]["lighting"];
    let lights = (
        rig["area_lights"].as_array().map(Vec::len),
        rig["punctual_lights"].as_array().map(Vec::len),
    );
    let shadow_intents = setup["optics"]
        .as_array()
        .ok_or("missing optics")?
        .iter()
        .filter(|v| v["optics"]["shadow_transmission"] == true)
        .count();
    let named = status(
        &mut scene,
        json!({"setup":shot,"experimental_executor":"penumbra"}),
    );
    let pilot_check = status(
        &mut scene,
        json!({"settings":pilot,"experimental_executor":"penumbra"}),
    );
    let rendered = if args.len() == 6 {
        let scale = args[4].to_str().ok_or("invalid pilot scale")?.parse::<u64>()?;
        let spp = args[5].to_str().ok_or("invalid pilot sample count")?.parse::<u32>()?;
        if !(4..=32).contains(&scale) || width % scale != 0 || height % scale != 0
            || !(1..=64).contains(&spp) {
            return Err("pilot requires exact scale 4–32 and samples 1–64".into());
        }
        let out = Path::new(&args[3]);
        fs::create_dir(out)?;
        let mut settings = json!(setup);
        settings["width"] = json!(width / scale);
        settings["height"] = json!(height / scale);
        settings["job"]["options"]["samples"] = json!(spp);
        settings["job"]["options"]["linear_exr"] = json!(true);
        let params = json!({"settings":settings,"experimental_executor":"penumbra"});
        scene.execute("render.preflight", &params)?;
        let job: JobId = serde_json::from_value(scene.execute("render.start", &params)?["job"].clone())?;
        let handle = scene.render_job_handle(job)?;
        let final_status = match handle.wait_timeout(Duration::from_secs(360)) {
            Ok(status) => status,
            Err(error) => {
                let _ = handle.cancel();
                return Err(error.into());
            }
        };
        if final_status.progress.phase != Phase::Completed {
            return Err(format!("pilot failed: {:?}", final_status.error).into());
        }
        for format in ["png", "exr"] {
            scene.execute("render.export", &json!({"job":job,"format":format,
                "path":out.join(format!("Opus V - resilient pilot.{format}"))}))?;
        }
        json!({"width":width/scale,"height":height/scale,"spp":spp})
    } else {
        Value::Null
    };
    assert!(Arc::ptr_eq(&doc, &scene.doc));
    assert_eq!(before, fs::read(path)?);
    println!(
        "{}",
        json!({"bodies":rows.len(),"triangles":rows.iter().filter_map(|s|s["triangles"].as_u64()).sum::<u64>(),
                         "area_and_punctual_lights":lights,"shadow_intents":shadow_intents,
                         "dimensions":[width,height],"pilot_dimensions":[width/scale,height/scale],
                         "native_document_untouched":true,"authored":named,"pilot":pilot_check,"rendered":rendered,"strict":strict})
    );
    Ok(())
}
