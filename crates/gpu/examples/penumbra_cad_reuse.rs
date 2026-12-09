//! End-to-end opaque layout reuse in a real SolidCraft command session.
//! The last-result revision check is the same one as the Workspace UI, but
//! no GUI or global default is changed or exercised by this example.
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    render_preparation::{Kind, finish_retained, prepare},
};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CancelToken, CpuHost, JobHandle, JobId, Phase};
use std::{
    error::Error,
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn start(s: &mut Session, p: &Value) -> Result<JobHandle, Box<dyn Error>> {
    let mut checked = prepare(s.scratch(), Kind::Check, p.clone(), CancelToken::default())?;
    let a = finish_retained(s, &mut checked)?;
    assert_eq!(a["resolved"]["executor"], wavefront::EXECUTOR_ID);
    let mut prepared = prepare(s.scratch(), Kind::Start, p.clone(), CancelToken::default())?;
    let started = finish_retained(s, &mut prepared)?;
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    Ok(s.render_job_handle(id)?)
}
fn capture(h: &JobHandle, out: &Path, label: &str) -> Result<(Vec<u8>, Vec<u8>), Box<dyn Error>> {
    let status = h.wait_timeout(Duration::from_secs(180))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{label}: {:?}", status.error).into());
    }
    let frame = h.frame()?.ok_or("missing frame")?;
    let png = frame.png().to_vec();
    let exr = frame.linear_exr().ok_or("missing linear master")?.to_vec();
    fs::write(out.join(format!("{label}.png")), &png)?;
    fs::write(out.join(format!("{label}.exr")), &exr)?;
    fs::write(out.join(format!("{label}.json")), serde_json::to_vec_pretty(&status)?)?;
    Ok((png, exr))
}
fn appearance(scene: &mut Session, color: &str) -> Result<(), Box<dyn Error>> {
    scene.execute("appearance.assign", &json!({"bodies":["CAD coupon"],"color":color,"opacity":1.0}))?;
    Ok(())
}
fn params() -> Value {
    json!({
        "progressive":true,"experimental_executor":"wavefront_v2","samples":48,"max_depth":8,"seed":37,"linear_exr":true,
        "lighting":{"environment":[0.12,0.16,0.23],"area_lights":[
            {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
            {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]}
        ]},
        "settings":{"width":256,"height":176,"camera":{
            "target":[14.0,10.0,7.0],"yaw":-0.64,"pitch":0.51,"distance":76.0,"fov":0.51},"background":[15,20,28]}
    })
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let out = std::env::args_os().nth(1).ok_or("usage: penumbra_cad_reuse NEW_DIRECTORY")?;
    fs::create_dir(&out)?;
    let out = fs::canonicalize(out)?;
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    let (host, stats) = wavefront::host_layout_diagnostics(true)?;
    scene.register_render_job_host(host)?;
    scene.execute("solid.box", &json!({"length":28,"width":20,"height":14,"body_name":"CAD coupon"}))?;
    scene.execute(
        "solid.box",
        &json!({"length":110,"width":88,"height":2,"corner":[-40,-34,-3],
        "body_name":"Stand","operation":"new"}),
    )?;
    appearance(&mut scene, "#c18332")?;
    scene.execute("appearance.assign", &json!({"bodies":["Stand"],"color":"#3f5276","opacity":1.0}))?;
    let p = params();
    let initial_meshes = solidcraft_engine::product_scene::extract(&scene)?;
    let stats0 = stats.snapshot()?;
    assert_eq!(stats0.bvh_builds, 0);
    let before = capture(&start(&mut scene, &p)?, &out, "before")?;
    let first = stats.snapshot()?;
    assert_eq!(first.bvh_builds, 1);
    assert_eq!(first.layout_hits, 0);
    assert!(first.retained_bytes > 0 && first.retained_bytes <= (1 << 20));

    appearance(&mut scene, "#3d75ba")?;
    let recolored_meshes = solidcraft_engine::product_scene::extract(&scene)?;
    let reused_cad_meshes =
        initial_meshes.meshes.iter().zip(&recolored_meshes.meshes).filter(|(a, b)| a.name == b.name && Arc::ptr_eq(&a.mesh, &b.mesh)).count();
    let colored = capture(&start(&mut scene, &p)?, &out, "recolored")?;
    let second = stats.snapshot()?;
    assert_eq!(second.bvh_builds, 1, "material-only edit built a new BVH");
    assert_eq!(second.layout_hits, 1);
    assert_eq!(second.triangle_records_packed, first.triangle_records_packed * 2);
    assert_eq!(second.tree_buffers_prepared, first.tree_buffers_prepared + 1);
    assert_ne!(before.0, colored.0, "material change produced identical PNG");
    assert_ne!(before.1, colored.1, "material change produced identical EXR");

    let cold = |doc: &solidcraft_engine::doc::Document| -> Result<(Session, Arc<wavefront::LayoutCache>), Box<dyn Error>> {
        let mut s = Session::new(doc.clone());
        s.set_render_job_host(Some(CpuHost::cooperative()))?;
        let (host, stats) = wavefront::host_layout_diagnostics(false)?;
        s.register_render_job_host(host)?;
        Ok((s, stats))
    };
    let (mut reference, refstats) = cold(&scene.doc)?;
    let expected = capture(&start(&mut reference, &p)?, &out, "recolored-uncached")?;
    assert!(expected == colored, "cached result differs from the uncached result");
    assert_eq!(refstats.snapshot()?.bvh_builds, 1);
    assert_eq!(refstats.snapshot()?.bypasses, 1);
    assert_eq!(refstats.snapshot()?.retained_bytes, 0);
    drop(reference);

    // Check an uncommitted capsule and an already-running job independently.
    let mut stale = prepare(scene.scratch(), Kind::Start, p.clone(), CancelToken::default())?;
    let mut active = p.clone();
    active["samples"] = json!(144);
    let old = start(&mut scene, &active)?;
    let old_revision = scene.revision;
    let cutoff = Instant::now() + Duration::from_secs(90);
    let mut preview_spp = None;
    while Instant::now() < cutoff {
        if let Some(preview) = old.preview()? {
            preview_spp = Some(preview.info.samples_per_pixel);
            assert_eq!(preview.info.frame.scene_generation, old_revision);
            break;
        }
        if old.status()?.progress.phase.terminal() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let edit_phase = old.status()?.progress.phase;
    assert!(!edit_phase.terminal() && preview_spp.is_some(), "did not observe an active source at edit time");
    assert!(old.frame()?.is_none());
    let pre_triangles = scene.execute("render.scene", &json!({}))?;
    scene.execute("solid.chamfer", &json!({"body":"CAD coupon","edges":[[14,0,14]],"distance":3,"tangent_chain":false}))?;
    let new_revision = scene.revision;
    assert_ne!(new_revision, old_revision);
    let post_triangles = scene.execute("render.scene", &json!({}))?;
    assert_ne!(pre_triangles["bodies"][0]["triangles"], post_triangles["bodies"][0]["triangles"]);

    let stale_message = match finish_retained(&mut scene, &mut stale) {
        Err(err) if err.to_string().contains("source changed") => err.to_string(),
        other => return Err(format!("expected stale real chamfer refusal: {other:?}").into()),
    };
    let historical = capture(&old, &out, "historical-before-chamfer")?;
    assert_ne!(historical.0.len(), 0);
    let hframe = old.frame()?.ok_or("missing historical frame")?;
    assert_eq!(hframe.info.scene_generation, old_revision);
    assert_ne!(hframe.info.scene_generation, scene.revision, "historical result was marked current");
    let third = stats.snapshot()?;
    assert_eq!(third.bvh_builds, 1);
    assert_eq!(third.layout_hits, 2);
    let latest = start(&mut scene, &p)?;
    let updated = capture(&latest, &out, "chamfered")?;
    let fresh = latest.frame()?.ok_or("missing current frame")?;
    assert_eq!(fresh.info.scene_generation, scene.revision);
    assert_ne!(updated.0, colored.0, "actual chamfer produced identical PNG");
    let fourth = stats.snapshot()?;
    assert_eq!(fourth.bvh_builds, 2);
    assert_eq!(fourth.layout_hits, 2);
    let (mut control, _) = cold(&scene.doc)?;
    let verified = capture(&start(&mut control, &p)?, &out, "chamfered-uncached")?;
    assert!(verified == updated, "new layout does not match the uncached result");
    drop(control);

    let mut turned = p.clone();
    turned["samples"] = json!(8);
    turned["settings"]["width"] = json!(144);
    turned["settings"]["height"] = json!(96);
    turned["settings"]["camera"]["yaw"] = json!(-0.88);
    capture(&start(&mut scene, &turned)?, &out, "turned")?;
    let fifth = stats.snapshot()?;
    assert_eq!(fifth.bvh_builds, 2);
    assert_eq!(fifth.layout_hits, 3);
    turned["settings"]["camera"]["target"] = json!([14.5, 10.0, 7.0]);
    capture(&start(&mut scene, &turned)?, &out, "panned")?;
    let sixth = stats.snapshot()?;
    assert_eq!(sixth.bvh_builds, 3);
    assert_eq!(sixth.layout_hits, 3);

    fs::write(
        out.join("verified-cad-reuse.json"),
        serde_json::to_vec_pretty(&json!({
            "baseline":first,"appearance_only":second,"in_flight_before_edit":third,"after_chamfer":fourth,
            "appearance_and_chamfer_match_uncached_png_exr":true,
            "mesh_arcs_reused_on_recolor":reused_cad_meshes,"captured_meshes":initial_meshes.meshes.len(),
            "after_fixed_target_rotation":fifth,"after_camera_pan":sixth,
            "old_capture_revision":old_revision,"current_revision":new_revision,"old_capture_is_historical":true,
            "phase_at_edit":edit_phase,"preview_samples_at_edit":preview_spp,"stale_capsule_refusal":stale_message,
            "triangles_before":pre_triangles["bodies"][0]["triangles"],"triangles_after":post_triangles["bodies"][0]["triangles"]
        }))?,
    )?;
    Ok(())
}
