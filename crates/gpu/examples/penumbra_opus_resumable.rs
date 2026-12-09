//! Native CAD rotor and receiver sharing a calibrated directional flux pass.
use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, time::Duration};
fn decode_map(bytes: &[u8]) -> Result<Vec<f32>, Box<dyn Error>> {
    if bytes.len() != 128 * 128 * 4 {
        return Err("wrong map size".into());
    }
    Ok(bytes.as_chunks::<4>().0.iter().map(|p| f32::from_le_bytes(*p)).collect())
}
fn make_receiver(y: f64) -> Result<ProductScene, Box<dyn Error>> {
    let mut scene = Session::default();
    scene.execute(
        "solid.box",
        &json!({
            "length":128,"width":0.2,"height":128,"corner":[-6.,y,40.],"body_name":"Opus rotor directional receiver"
        }),
    )?;
    scene.execute("appearance.assign", &json!({"bodies":["Opus rotor directional receiver"],"color":"#ffffff","opacity":1}))?;
    Ok(product_scene::extract(&scene)?)
}
fn render(h: &ImageHost, ledger: &mut Ledger, key: &str, i: u64, s: ProductScene, r: &ImageRequest, p: JobOptions) -> Result<(), Box<dyn Error>> {
    let prepared = h.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = h.submit_prepared(JobId { session: 50, serial: i, generation: 1 }, 1, prepared)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    ledger.commit(key, frame.png(), frame.linear_exr().ok_or("no master")?)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    use solidcraft_geom::MeshGeom;
    use solidcraft_kernel_api::Vec3;
    use solidcraft_render::transmission::Transmission;
    use solidcraft_viewport::surface::OpaqueSurface;
    let argv: Vec<_> = std::env::args_os().collect();
    if argv.len() != 5 {
        return Err("usage: sequence DESIGN.sc FLUX_ROOT NEW_OUT all|quick".into());
    }
    let bytes = fs::read(&argv[1])?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("CAD document is too large".into());
    }
    let mut solved = Session::new(solidcraft_io::read_design(&bytes)?);
    let request = |v: f64| -> Result<ImageRequest, serde_json::Error> {
        serde_json::from_value(json!({"width":408,"height":312,"transparent_background":false,
          "background":[16,20,29],"camera":{"target":[58,-35,104],"yaw":0.30+v*0.10,"pitch":0.15-v*0.045,"distance":230.,"fov":0.65}}))
    };
    let p: JobOptions = serde_json::from_value(json!({"samples":384,"seed":37,"max_depth":12,"linear_exr":true,"exposure_ev":13.6,
        "lighting":{"environment":[0,0,0]}}))?;
    let inp = Path::new(&argv[2]);
    let out = Path::new(&argv[3]);
    if argv[4] != "all" {
        return Err("motion ledger requires the five-frame closure".into());
    }
    let engine = ["SOLIDCRAFT_GPU", "WGPU_BACKEND", "WGPU_BACKEND_TYPE", "DRI_PRIME", "VK_DRIVER_FILES", "LP_NUM_THREADS"]
        .map(|name| (name, std::env::var(name).unwrap_or_default()));
    let mut timeline = vec![];
    let mut captures = vec![];
    for (step, yaw) in [(0_u32, 0_i8), (6, 6), (12, 0), (18, -6), (24, 0)] {
        let name = format!("pose-{step:02}-reference");
        let blob = fs::read(inp.join(format!("pose-{step:02}/angle-{yaw:+}-reference-total.f32")))?;
        let flux = decode_map(&blob)?;
        timeline.push(json!({"name":name,"step":step,"light_yaw":yaw,"flux_sha256":content_hash(&blob)}));
        captures.push((name, step, yaw, flux));
    }
    let plan = json!({"schema":1,"kind":"opus-motion-sealed-v1","design_sha256":content_hash(&bytes),
         "binary_sha256":file_hash(&std::env::current_exe()?)?,"backend":engine,
         "timeline":timeline,"frame_size":[408,312],"seed":37,"samples":384});
    let mut ledger = Ledger::open(out, &plan)?;
    let keys = captures.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
    for (name, step, yaw, flux) in captures {
        if ledger.verify(&name)? {
            continue;
        }
        if !ledger.may_start() {
            ledger.report(true)?;
            return Ok(());
        }
        let r = request(f64::from(yaw) / 6.)?;
        solved.execute("motion.play", &json!({"study":"OPUS IV Audit - glass rotor","step":step}))?;
        let mut authored = product_scene::extract_where(&solved, |m| m.name == "Rotor - twelve facet convex glass")?;
        assert_eq!(authored.meshes.len(), 1);
        let mut rotor = authored.meshes.pop().unwrap();
        rotor.color = [255; 3];
        rotor.opacity = 1.;
        rotor.surface = Some(OpaqueSurface::new(Vec3::new(0., 0., 0.), 0., 0.5, 1.52)?);
        rotor.transmission = Some(Transmission::new(Vec3::new(0.0008, 0.0008, 0.0008), None)?);
        rotor.faces.clear();
        let mut scene = make_receiver(-18.)?;
        scene.bounds = scene.bounds.union(&rotor.mesh.bounds());
        scene.meshes.push(rotor);
        let h = wavefront::opus_combined_flux_host(flux, step, yaw)?;
        render(&h, &mut ledger, &name, u64::from(step) * 2 + 1, scene, &r, p)?;
        println!("native pose {step:02}");
    }
    ledger.seal_delivery(&keys)?;
    ledger.report(false)?;
    Ok(())
}

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

type AnyResult<T> = Result<T, Box<dyn Error>>;
const LIMIT: usize = 5;
fn file_hash(path: &Path) -> AnyResult<String> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("Opus motion artifact must be a regular file, not a link".into());
    }
    let mut file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err("Opus motion artifact must be a regular file".into());
    }
    let mut buf = [0u8; 32768];
    let mut h = Sha256::new();
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
fn content_hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn sync_dir(p: &Path) -> AnyResult<()> {
    fs::File::open(p)?.sync_all()?;
    Ok(())
}
fn atomic(path: &Path, bytes: &[u8]) -> AnyResult<()> {
    let dir = path.parent().ok_or("no output directory")?;
    let leaf = path.file_name().and_then(|v| v.to_str()).ok_or("invalid output identity")?;
    let tmp = dir.join(format!(".{leaf}.{}.pending", std::process::id()));
    let mut f = fs::OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, path)?;
    sync_dir(dir)
}
#[derive(Debug)]
struct Ledger<'a> {
    out: &'a Path,
    plan_sha: String,
    _lock: fs::File,
    new_limit: usize,
    rendered: usize,
    reused: usize,
}
impl<'a> Ledger<'a> {
    fn open(out: &'a Path, plan: &Value) -> AnyResult<Self> {
        match fs::create_dir(out) {
            Ok(()) => {
                if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
                    sync_dir(parent)?;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        if !fs::symlink_metadata(out)?.is_dir() {
            return Err("Opus motion output must be a local directory, not a symlink".into());
        }
        let lock = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(out.join(".batch.lock"))?;
        lock.try_lock().map_err(|e| format!("Opus motion batch already has a writer: {e}"))?;
        let plan_path = out.join("capture-plan.json");
        let bytes = serde_json::to_vec_pretty(plan)?;
        match fs::read(&plan_path) {
            Ok(old) if old == bytes => (),
            Ok(_) => return Err("resume refused: immutable Opus motion plan does not match".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if fs::read_dir(out)?.filter_map(|x| x.ok()).any(|x| x.file_name() != ".batch.lock") {
                    return Err("untracked artifacts without an immutable Opus motion plan".into());
                }
                atomic(&plan_path, &bytes)?;
            }
            Err(e) => return Err(e.into()),
        }
        let new_limit = match std::env::var("PENUMBRA_RESUME_NEW_LIMIT") {
            Ok(value) => value.parse::<usize>()?,
            Err(std::env::VarError::NotPresent) => usize::MAX,
            Err(e) => return Err(e.into()),
        };
        Ok(Self { out, plan_sha: content_hash(&bytes), _lock: lock, new_limit, rendered: 0, reused: 0 })
    }
    fn marker(&self, key: &str) -> std::path::PathBuf {
        self.out.join(format!("{key}.commit.json"))
    }
    fn verify(&mut self, key: &str) -> AnyResult<bool> {
        let m = self.marker(key);
        if let Ok(meta) = fs::symlink_metadata(&m)
            && !meta.is_file()
        {
            return Err(format!("invalid commit marker for {key}").into());
        }
        let bytes = match fs::read(m) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        let receipt: Value = serde_json::from_slice(&bytes)?;
        if receipt["key"] != key || receipt["plan_sha"] != self.plan_sha {
            return Err(format!("resume refused: receipt for {key} has a different identity").into());
        }
        for ext in ["exr", "png"] {
            let path = self.out.join(format!("{key}.{ext}"));
            let hash = file_hash(&path).map_err(|_| format!("resume refused: committed {key}.{ext} is missing"))?;
            if receipt[ext] != hash {
                return Err(format!("resume refused: committed {key}.{ext} SHA mismatch").into());
            }
        }
        self.reused += 1;
        Ok(true)
    }
    fn may_start(&self) -> bool {
        self.rendered < self.new_limit && !self.out.join("cancel.request").exists()
    }
    fn commit(&mut self, key: &str, png: &[u8], exr: &[u8]) -> AnyResult<()> {
        if !png.starts_with(b"\x89PNG\r\n\x1a\n") || !exr.starts_with(&[0x76, 0x2f, 0x31, 0x01]) {
            return Err("renderer returned unexpected frame media".into());
        }
        let r = json!({"key":key,"plan_sha":self.plan_sha,"png":content_hash(png),"exr":content_hash(exr)});
        // The marker is the only commit point. An interruption after either
        // individual asset and before marker leaves that logical pass pending.
        atomic(&self.out.join(format!("{key}.exr")), exr)?;
        atomic(&self.out.join(format!("{key}.png")), png)?;
        atomic(&self.marker(key), &serde_json::to_vec_pretty(&r)?)?;
        self.rendered += 1;
        Ok(())
    }
    fn seal_delivery(&mut self, keys: &[String]) -> AnyResult<()> {
        if keys.len() != LIMIT || self.rendered + self.reused != LIMIT {
            return Err("cannot seal an incomplete Opus motion batch".into());
        }
        let mut rows = vec![];
        for (i, key) in keys.iter().enumerate() {
            let r: Value = serde_json::from_slice(&fs::read(self.marker(key))?)?;
            if r["key"] != *key || r["plan_sha"] != self.plan_sha {
                return Err("delivery receipt identity differs".into());
            }
            let x = file_hash(&self.out.join(format!("{key}.exr")))?;
            let p = file_hash(&self.out.join(format!("{key}.png")))?;
            if r["exr"] != x || r["png"] != p {
                return Err("delivery receipt content differs".into());
            }
            let mut item = json!({"id":key,"linear_sha256":x,"preview_sha256":p});
            if i == LIMIT - 1 {
                item["repeat_of"] = json!(0);
            }
            rows.push(item);
        }
        if rows[0]["linear_sha256"] != rows[LIMIT - 1]["linear_sha256"] || rows[0]["preview_sha256"] != rows[LIMIT - 1]["preview_sha256"] {
            return Err("Opus endpoint is not a byte-identical loop".into());
        }
        let bytes = serde_json::to_vec_pretty(&json!({"version":1,"size":[408,312],"frames":rows,
          "source_capture_plan_sha256":self.plan_sha}))?;
        let plan = self.out.join("delivery-plan.json");
        let seal = self.out.join("delivery-plan.sha256");
        for (path, bits) in [(plan, bytes.clone()), (seal, format!("{}\n", content_hash(&bytes)).into_bytes())] {
            match fs::read(&path) {
                Ok(old) if old == bits => (),
                Ok(_) => return Err("sealed export cannot be replaced".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => atomic(&path, &bits)?,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
    fn report(&self, paused: bool) -> AnyResult<()> {
        let done = self.rendered + self.reused;
        if !paused && done != LIMIT {
            return Err("batch did not cover all planned renders".into());
        }
        let status = json!({"phase":if paused{"paused"}else{"completed"},"checked_this_run":done,
     "rendered_this_run":self.rendered,"reused_this_run":self.reused,"total":LIMIT});
        atomic(&self.out.join("batch-progress.json"), &serde_json::to_vec_pretty(&status)?)?;
        println!("{}", status);
        Ok(())
    }
}
