//! Positive synthetic authored ThinSheet acceptance, never a renderer fallback.
//! A zero-geometry-thickness lens retains its separate optical thickness.
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{JobId, Phase};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

type R<T> = Result<T, Box<dyn Error>>;
const LENS: &str = "Synthetic lens";
const REFLECTOR: &str = "Metal reflector";
const CLEAR: &str = "Clear";
const TINT: &str = "Tint 2mm";
const THICK: &str = "Tint 4mm";
const ROUGH: &str = "Unsupported rough sheet";
const ABSORPTION: [f64; 3] = [0.6, 0.02, 0.15];
const SIZE: (u32, u32) = (160, 120);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Geometry {
    Open,
    Closed,
    Opaque,
    Bare,
}
impl Geometry {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Opaque => "opaque",
            Self::Bare => "bare",
        }
    }
    fn clear_has_optics(self) -> bool {
        matches!(self, Self::Open | Self::Closed)
    }
}

fn sheet_obj() -> String {
    // Shared indexed grid, one oriented open component, 8 triangles at y=0.
    let mut source = String::from("o SyntheticLens\n");
    for z in [-8, 0, 8] {
        for x in [-10, 0, 10] {
            source.push_str(&format!("v {x} 0 {z}\n"));
        }
    }
    for z in 0..2 {
        for x in 0..2 {
            let a = z * 3 + x + 1;
            source.push_str(&format!("f {a} {} {}\nf {a} {} {}\n", a + 1, a + 4, a + 4, a + 3));
        }
    }
    source
}

fn author(out: &Path, geometry: Geometry, red: bool) -> R<Vec<u8>> {
    let mut s = Session::default();
    s.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    let lens_name = match geometry {
        Geometry::Open | Geometry::Opaque => {
            let path = out.join("open-lens.obj");
            fs::write(&path, sheet_obj())?;
            let inserted = s.execute("file.insert_mesh", &json!({"path":path}));
            fs::remove_file(&path)?;
            inserted?;
            let scene = s.execute("render.scene", &json!({}))?;
            let body = &scene["bodies"][0];
            assert_eq!(body["triangles"], 8, "the lens must remain an open sheet");
            Some(body["name"].as_str().ok_or("missing lens name")?.to_owned())
        }
        Geometry::Closed => {
            s.execute("solid.box", &json!({"length":20,"width":2,"height":16,"corner":[-10,-1,-8],"body_name":LENS}))?;
            Some(LENS.to_owned())
        }
        Geometry::Bare => None,
    };
    s.execute("solid.box", &json!({"length":20,"width":1,"height":16,"corner":[-10,5,-8],"operation":"new","body_name":REFLECTOR}))?;
    // Two otherwise identical reflectors; a color change visible inside the
    // central lens footprint proves transport from behind the sheet.
    let color = if red { [220, 36, 36] } else { [36, 36, 220] };
    s.execute(
        "appearance.assign",
        &json!({"bodies":[REFLECTOR],"color":color,"opacity":1.0,
        "pbr":{"metallic":1.0,"roughness":0.14,"dielectric_ior":1.5}}),
    )?;
    if let Some(name) = &lens_name {
        // Edit-canvas opacity is intentionally not an optical quantity.
        let opacity = if geometry == Geometry::Opaque { 1.0 } else { 0.35 };
        s.execute("appearance.assign", &json!({"bodies":[name],"color":"#d8e9f2","opacity":opacity}))?;
    }
    let inventory = s.execute("render.library.targets", &json!({}))?;
    let target = lens_name.as_ref().map(|name| inventory["items"].as_array().unwrap().iter().find(|r| r["name"] == *name).unwrap().clone());
    let features = s.doc.features.clone();
    let materials = s.doc.materials.clone();
    let appearances = s.doc.appearances.clone();
    let setups: &[(&str, [f64; 3], f64)] = if geometry == Geometry::Open {
        &[(CLEAR, [0.; 3], 2.), (TINT, ABSORPTION, 2.), (THICK, ABSORPTION, 4.), (ROUGH, [0.; 3], 2.)]
    } else {
        &[(CLEAR, [0.; 3], 0.)]
    };
    for (name, absorption, thickness) in setups {
        s.execute(
            "render.settings.set",
            &json!({"name":name,"set":{"backend":"builtin","mode":"final",
            "width":SIZE.0,"height":SIZE.1,
            "camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.0,"distance":60.0,"fov":0.5},
            "job":{"method":"gpu_path","transparent_background":false,"options":{
                "samples":96,"seed":137,"max_depth":12,"linear_exr":true,
                "lighting":{"environment":[0.25,0.25,0.25],"area_lights":[
                    {"center":[-6,-15,20],"u":[6,0,0],"v":[0,8,0],"radiance":[3.0,3.0,3.0]}
                ]}}}}}),
        )?;
        if geometry.clear_has_optics() {
            let target = target.as_ref().unwrap();
            let mut optics = json!({"boundary":if geometry==Geometry::Open {"thin_sheet"} else {"closed_box"},
                "ior":1.52,"thickness_mm":thickness,"absorption_per_mm":absorption,"shadow_transmission":false});
            if *name == ROUGH {
                optics["model"] = json!({"roughness":0.25});
            }
            let bound = s.execute(
                "render.optics.bind",
                &json!({"name":name,"body_index":target["ordinal"],
                "body_name":lens_name,"expected_revision":s.revision,"optics":optics}),
            )?;
            assert_eq!(bound["geometry_and_engineering_unchanged"], true);
            assert_eq!(bound["setup"]["optics"][0]["target"], target["stable_target"]);
        }
        assert_eq!(s.doc.features, features);
        assert_eq!(s.doc.materials, materials);
        assert_eq!(s.doc.appearances, appearances);
    }
    if geometry == Geometry::Open {
        // Malformed authoring is rejected without replacing the good setup.
        let doc = s.doc.clone();
        let rev = s.revision;
        let target = target.as_ref().unwrap();
        assert!(
            s.execute(
                "render.optics.bind",
                &json!({"name":CLEAR,"body_index":target["ordinal"],
            "body_name":lens_name,"expected_revision":rev,"optics":{"boundary":"thin_sheet","ior":1.52,
                "thickness_mm":-1.0,"absorption_per_mm":[0.,0.,0.],"shadow_transmission":false}})
            )
            .is_err()
        );
        assert_eq!(s.revision, rev);
        assert!(Arc::ptr_eq(&doc, &s.doc));
    }

    let bytes = solidcraft_io::write_design_container(&s.doc)?;
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes)?);
    assert_eq!(reopened.doc.render, s.doc.render);
    assert_eq!(reopened.doc.features, features);
    assert_eq!(reopened.doc.materials, materials);
    assert_eq!(reopened.doc.appearances, appearances);
    let r = reopened.execute("render.library.targets", &json!({}))?;
    if let Some(target) = target {
        let row = r["items"].as_array().ok_or("missing targets")?.iter().find(|x| x["name"] == target["name"]).ok_or("missing lens")?;
        assert_eq!(row["stable_target"], target["stable_target"]);
    }
    for (name, absorption, thickness) in setups {
        let opts = &reopened.doc.render.setups[*name].optics;
        if geometry.clear_has_optics() {
            let o = opts.iter().next().ok_or("missing optics")?.optics;
            assert_eq!((o.ior, o.thickness_mm, o.absorption_per_mm), (1.52, *thickness, *absorption));
        } else {
            assert!(opts.iter().next().is_none());
        }
    }
    Ok(bytes)
}

// Central 32x24 interior is covered on all cameras by the 20x16 mm lens
// and 20x16 mm reflector. Do not compare alpha/metadata/background or edges.
fn roi(png: &[u8]) -> R<[f64; 3]> {
    let rgb = image::load_from_memory(png)?.to_rgb8();
    assert_eq!(rgb.dimensions(), SIZE);
    let mut sum = [0.; 3];
    for y in 48..72 {
        for x in 64..96 {
            for (dst, src) in sum.iter_mut().zip(rgb.get_pixel(x, y).0) {
                *dst += f64::from(src);
            }
        }
    }
    Ok(sum.map(|v| v / (32. * 24. * 255.)))
}

fn native_image(out: &Path, host: &solidcraft_render::job::ImageHost, bytes: &[u8], geometry: Geometry, red: bool, name: &str) -> R<[f64; 3]> {
    let mut s = Session::new(solidcraft_io::read_design(bytes)?);
    s.register_render_job_host(host.clone())?;
    let doc = s.doc.clone();
    let params = json!({"setup":name,"experimental_executor":"wavefront_v2"});
    let checked = s.execute("render.preflight", &params)?;
    assert_eq!(checked["resolved"]["executor"], wavefront::EXECUTOR_ID);
    if geometry.clear_has_optics() {
        assert_eq!(checked["transparency"], "physical_transmission");
        assert_eq!(checked["refraction"], true);
    }
    let started = s.execute("render.start", &params)?;
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let job = s.render_job_handle(id)?;
    if !job.wait_work_released_timeout(Duration::from_secs(60)) {
        return Err("native open lens work did not retire".into());
    }
    let status = job.status()?;
    assert_eq!(status.progress.phase, Phase::Completed, "{status:?}");
    let frame = job.frame()?.ok_or("no frame")?;
    assert_eq!(frame.info.executor.as_str(), wavefront::EXECUTOR_ID);
    let stem = format!("{}-{}-{name}", geometry.label(), if red { "red" } else { "blue" });
    fs::write(out.join(format!("{stem}.png")), frame.png())?;
    fs::write(out.join(format!("{stem}.exr")), frame.linear_exr().ok_or("no linear master")?)?;
    assert!(Arc::ptr_eq(&doc, &s.doc));
    roi(frame.png())
}

fn invalid_rough(host: &solidcraft_render::job::ImageHost, bytes: &[u8]) -> R<()> {
    let mut s = Session::new(solidcraft_io::read_design(bytes)?);
    s.register_render_job_host(host.clone())?;
    let doc = s.doc.clone();
    for command in ["render.preflight", "render.start"] {
        let error = s
            .execute(command, &json!({"setup":ROUGH,"experimental_executor":"wavefront_v2"}))
            .expect_err("rough sheet not admitted by smooth-only transport");
        // Preserve the actual error, not a made-up pass. This is separate
        // from the positive clear/tinted frames below.
        assert!(error.to_string().contains("require smooth nondispersive whole-body optics"), "{command}: {error}");
        solidcraft_geom::note!("{command}: {error}");
        assert!(s.render_queue_state().job.is_none());
    }
    assert!(s.render_retained_results()?.is_empty());
    assert!(Arc::ptr_eq(&doc, &s.doc));
    Ok(())
}

fn native(out: &Path, designs: &[(Geometry, bool, Vec<u8>)]) -> R<()> {
    let host = wavefront::tiled_final_host()?;
    let result = (|| -> R<()> {
        let pair = |geometry: Geometry, name: &str| -> R<([f64; 3], [f64; 3])> {
            let fetch = |is_red| -> R<[f64; 3]> {
                let (_, _, bytes) = designs.iter().find(|(g, r, _)| *g == geometry && *r == is_red).unwrap();
                native_image(out, &host, bytes, geometry, is_red, name)
            };
            Ok((fetch(true)?, fetch(false)?))
        };
        let bare = pair(Geometry::Bare, CLEAR)?;
        let opaque = pair(Geometry::Opaque, CLEAR)?;
        let closed = pair(Geometry::Closed, CLEAR)?;
        let clear = pair(Geometry::Open, CLEAR)?;
        let tinted = pair(Geometry::Open, TINT)?;
        let thick = pair(Geometry::Open, THICK)?;
        let contrast = |(red, blue): ([f64; 3], [f64; 3])| red[0] - blue[0];
        let b = contrast(bare);
        let o = contrast(opaque);
        let c = contrast(clear);
        // Fixed thresholds chosen a priori for a strong chromatic marker.
        // The signed contrast is normalized display RGB, NOT linear slab energy.
        assert!(b > 0.08 && o.abs() < 0.035, "control contrast bare={b} opaque={o}");
        assert!(c > 0.04 && c > 0.20 * b && c > o + 0.035, "reflector not visible through open lens: {c}");
        assert!(contrast(closed) > 0.04, "separate real closed-volume control");
        let (t, k) = (contrast(tinted), contrast(thick));
        assert!(c > t + 0.02 && t > k + 0.01, "authored tint/thickness must change transmitted red marker: {c},{t},{k}");
        let receipts: Value = json!({"bare":bare,"opaque":opaque,"closed":closed,"clear":clear,"tinted_2mm":tinted,"tinted_4mm":thick,
            "metric":"central ROI mean display RGB 0..1","contrasts":[b,o,contrast(closed),c,t,k]});
        fs::write(out.join("roi.json"), serde_json::to_vec_pretty(&receipts)?)?;
        let (_, _, sheet) = designs.iter().find(|(g, r, _)| *g == Geometry::Open && *r).unwrap();
        invalid_rough(&host, sheet)?;
        Ok(())
    })();
    let stopped = host.close(Duration::from_secs(5));
    if result.is_ok() && !stopped {
        return Err("open lens host did not retire".into());
    }
    result
}

fn main() -> R<()> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 || !(args[1] == "author" || args[1] == "native") {
        return Err("usage: penumbra_open_lens author|native NEW_DIR".into());
    }
    fs::create_dir(&args[2])?;
    let out = fs::canonicalize(&args[2])?;
    let mut designs = Vec::new();
    for geometry in [Geometry::Open, Geometry::Closed, Geometry::Opaque, Geometry::Bare] {
        for red in [true, false] {
            let bytes = author(&out, geometry, red)?;
            fs::write(out.join(format!("{}-{}.sc", geometry.label(), if red { "red" } else { "blue" })), &bytes)?;
            designs.push((geometry, red, bytes));
        }
    }
    if args[1] == "native" {
        native(&out, &designs)?;
    }
    Ok(())
}

#[test]
fn open_lens_authoring_roundtrips_with_no_renderer() -> R<()> {
    solidcraft_engine_app::install();
    let serial = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let out = std::env::temp_dir().join(format!("solidcraft-open-lens-{}-{serial}", std::process::id()));
    fs::create_dir(&out)?;
    let result = author(&out, Geometry::Open, true).map(|_| ());
    fs::remove_dir_all(&out)?;
    result
}
