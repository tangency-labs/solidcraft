//! Real CAD regression: two matte bodies under a rectangular emitter.
use super::{filter_if_useful, write_preview_rgba};
use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CancelToken, ImageRequest, JobOptions};
use std::{error::Error, fs, path::Path};

pub(super) fn run(executable: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let mut cad = Session::default();
    cad.execute("solid.box", &json!({"length":0.16,"width":0.49,"height":0.45,"corner":[0.0,-0.245,-0.225],"body_name":"Matt backdrop"}))?;
    cad.execute("solid.box", &json!({"length":0.16,"width":0.135,"height":0.19,"corner":[-0.21,-0.05,-0.094],"body_name":"Shadow block","operation":"new"}))?;
    cad.execute("appearance.assign", &json!({"bodies":["Matt backdrop"],"color":"#bfc9d5","opacity":1.0}))?;
    cad.execute("appearance.assign", &json!({"bodies":["Shadow block"],"color":"#b9704c","opacity":1.0}))?;
    let request: ImageRequest = serde_json::from_value(json!({"width":208,"height":208,"background":[0,0,0],"transparent_background":true,
        "camera":{"target":[0.0,0.0,0.0],"yaw":std::f64::consts::FRAC_PI_2,"pitch":0.0,"distance":0.72,"fov":0.0}}))?;
    let options = JobOptions { samples:4, max_depth:3, seed:37,
        lighting:Some(serde_json::from_value(json!({"environment":[0.05,0.05,0.05],
            "area_lights":[{"center":[-0.42,-0.20,0.175],"u":[0.0,0.10,0.0],"v":[0.0,0.0,0.11],"radiance":[24.0,22.0,20.0]}]}))?),
        ..Default::default()
    };
    let scene = product_scene::extract(&cad)?;
    let cancel = CancelToken::default();
    let preview = wavefront::capture_matched_matte_preview(&scene, &request, options, &cancel)?;
    assert!(preview.has_resolvable_rgb_variation());
    let filtered = filter_if_useful(&preview, &cancel, executable)?;
    let reference = wavefront::capture_matched_matte_preview(&scene, &request, JobOptions { samples:32,..options }, &cancel)?;
    let changed = filtered.iter().zip(preview.master()).filter(|(p, q)| p[..3] != q[..3]).count();
    let shadow = out.join("shadow");
    fs::create_dir(&shadow)?;
    write_preview_rgba(&shadow.join("matte-raw-4spp.rgba32f"), preview.master())?;
    write_preview_rgba(&shadow.join("matte-oidn-4spp.rgba32f"), &filtered)?;
    write_preview_rgba(&shadow.join("matte-reference-32spp.rgba32f"), reference.master())?;
    fs::write(shadow.join("shadow-study.solidcraft"), solidcraft_io::write_design_container(&cad.doc)?)?;
    fs::write(shadow.join("oidn-preview.json"), serde_json::to_vec_pretty(&json!({
        "width":208,"height":208,"raw_samples":4,"reference_samples":32,"immutable_master":true,
        "coverage_bitwise":filtered.iter().zip(preview.master()).all(|(p,q)| p[3].to_bits() == q[3].to_bits()),
        "changed_rgb_pixels":changed,"fixture":"two matte CAD bodies and area-light soft shadows"
    }))?)?;
    Ok(())
}
