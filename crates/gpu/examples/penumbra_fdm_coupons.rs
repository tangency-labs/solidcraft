//! Experimental Penumbra validation of saved FDM material coupons, not a shipping selector.
use serde_json::json;
use solidcraft_engine::{
    Session,
    doc::{apply_point, apply_vector, render_surface::SurfaceSource},
    product_scene,
};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{
        CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase,
        textures::{BaseColorMode, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap},
    },
    texture_input::MapRole,
};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
const BODY: &str = "Printed PLA coupon";
fn run(host: &ImageHost, out: &Path, key: &str, num: u64, r: ImageRequest, o: JobOptions, s: &Session) -> R<()> {
    let task = host.prepare_submission(product_scene::extract(s)?, r, o, None, CancelToken::default())?;
    let job = host.submit_prepared(JobId { session: 50, serial: num, generation: 1 }, 1, task)?;
    let st = job.wait_timeout(Duration::from_secs(30))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let f = job.frame()?.ok_or("missing native frame")?;
    fs::write(out.join(format!("{key}.exr")), f.linear_exr().ok_or("missing linear master")?)?;
    fs::write(out.join(format!("{key}.png")), f.png())?;
    Ok(())
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let mut a = std::env::args_os().skip(1);
    let input = a.next().ok_or("missing .sc input folder")?;
    let input = Path::new(&input);
    let out = a.next().ok_or("missing new output folder")?;
    let out = Path::new(&out);
    let quick = a.next().ok_or("missing quality profile")?;
    if quick != "all" && quick != "quick" {
        return Err("unknown quality profile".into());
    }
    fs::create_dir(out)?;
    let h = wavefront::host()?;
    let o: JobOptions = serde_json::from_value(json!({"samples":if quick=="quick"{12}else{64},"seed":37,"max_depth":2,"linear_exr":true,
    "exposure_ev":0.0,"lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.58,0.58,0.57],"color":[1.,1.,1.],"intensity":3.0}]}}))?;
    let r: ImageRequest = serde_json::from_value(json!({"width":256,"height":256,"transparent_background":true,"background":[0,0,0],
   "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":8.0,"fov":0.0}}))?;
    for (i, key) in ["pla_x", "pla_y", "pla_double"].into_iter().enumerate() {
        let bits = fs::read(input.join(format!("{key}.sc")))?;
        let mut s = Session::new(solidcraft_io::read_design(&bits)?);
        let inv = s.execute("render.scene", &json!({}))?;
        let b = s.doc.render.setups.get(key).ok_or("missing material setup")?.surfaces.iter().next().ok_or("missing surface assignment")?;
        let stable = serde_json::to_value(&b.target)?;
        let body = inv["bodies"]
            .as_array()
            .ok_or("missing render body list")?
            .iter()
            .find(|r| r["name"] == BODY && r["stable_target"] == stable)
            .ok_or("material target is no longer exact")?;
        let index = body["ordinal"].as_u64().ok_or("missing ordinal")? as usize;
        let world = s.world_state()?;
        let xf = &world.body(BODY).ok_or("missing placed CAD body")?.source_transform;
        let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
        let arr = |x: Vec3| [x.x, x.y, x.z];
        let SurfaceSource::Embedded(map) = &b.source else { return Err("non-embedded FDM map".into()) };
        let hash = map.normal_open_gl.ok_or("missing normal map")?;
        assert_eq!(map.role_resources().count(), 1);
        let res = s.doc.render.texture_resources.required(&hash)?;
        let frame = PlanarFrame {
            origin: arr(apply_point(xf, v(b.local_frame.origin))),
            u: arr(apply_vector(xf, v(b.local_frame.u))),
            v: arr(apply_vector(xf, v(b.local_frame.v))),
        };
        let mut request = r.clone();
        request.textures = Some(Arc::new(RuntimeTextures::new(vec![TextureBinding {
            body_index: index,
            body_name: BODY.into(),
            frame,
            normal_strength: b.normal_strength,
            base_color: None,
            normal: Some(TextureMap::new_portable(res.bytes().to_vec(), MapRole::NormalOpenGl)?),
            roughness: None,
            metallic: None,
            base_color_mode: BaseColorMode::Modulate,
            flip_v: map.flip_v,
        }])?));
        run(&h, out, key, 2 * i as u64 + 1, request, o, &s)?;
        run(&h, out, &format!("{key}-without-map"), 2 * i as u64 + 2, r.clone(), o, &s)?;
    }
    Ok(())
}
