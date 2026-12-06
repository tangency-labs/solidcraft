//! One native Penumbra image at a time, encoded as an atomic MP4 export.
//! The live design and CAD timeline are never mutated by this worker.
use crate::SolveApp;
use serde_json::{Value, json};
use solidcraft_engine::doc::render_settings::{GpuJob, RenderJob, RenderSetup};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};
use std::time::Duration;

pub(crate) const FPS: u32 = 24;
const POLL: Duration = Duration::from_millis(40);
type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
pub(crate) struct Options {
    pub(crate) size: (u32, u32),
    pub(crate) quality: &'static str,
    pub(crate) environment: Option<&'static str>,
    pub(crate) shot: Option<String>,
}

struct StopGuard(Child);
impl Drop for StopGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Workspace(PathBuf);
impl Workspace {
    fn new(parent: &Path) -> Result<Self> {
        use std::sync::atomic::AtomicU64;
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let path = parent.join(format!(".solidcraft-video-{}-{}", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Could not reserve a private video staging directory.".into())
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        // Only our two known outputs, never recursively delete an external path.
        let _ = std::fs::remove_file(self.0.join("movie.mp4"));
        let _ = std::fs::remove_file(self.0.join("encoder.log"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

pub(crate) struct Task {
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    total: usize,
    rx: mpsc::Receiver<Result<String>>,
}
impl Task {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub(crate) fn progress(&self) -> (usize, usize) {
        (self.done.load(Ordering::Acquire), self.total)
    }
    pub(crate) fn poll(&self) -> Option<Result<String>> {
        match self.rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Penumbra video worker stopped.".into())),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn validate(path: &Path, size: (u32, u32), frames: usize) -> Result<()> {
    let (w, h) = size;
    if !(2..=3600).contains(&frames) {
        return Err("Penumbra video requires 2–3600 frames per export.".into());
    }
    if w < 16 || h < 16 || w % 2 != 0 || h % 2 != 0 {
        return Err("MP4 requires even width and height, at least 16 pixels each.".into());
    }
    if !path.is_absolute() || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp4")) {
        return Err("Choose an absolute .mp4 destination.".into());
    }
    if path.exists() {
        return Err("The video destination already exists. Choose a new name.".into());
    }
    Ok(())
}

pub(crate) fn open_picker(app: &mut SolveApp, selection: Value, label: &str, frames: usize, options: Options) {
    if !crate::render_workspace::animation_video_available(app) {
        app.set_status(tr!(app, "render.gpu_unavailable").to_string(), true);
        return;
    }
    if app.animation_workspace_state.video.is_some() {
        return;
    }
    let camera = app.cam;
    let document = Arc::downgrade(&app.session.doc);
    let design = app.session.uid;
    let revision = app.session.revision;
    app.pick_save(&format!("{}.mp4", label.trim()), &["mp4"], move |app, path| {
        let Some(mut path) = path else { return };
        if !path.to_ascii_lowercase().ends_with(".mp4") {
            path.push_str(".mp4");
        }
        if app.session.uid != design || app.session.revision != revision || !document.ptr_eq(&Arc::downgrade(&app.session.doc)) {
            app.set_status("The animation source changed. Reopen Export from the intended design.", true);
            return;
        }
        if app.animation_workspace_state.video.is_some() || !crate::render_workspace::animation_video_available(app) {
            return;
        }
        let job = start(app, selection, path, frames, options, camera);
        match job {
            Ok(job) => app.animation_workspace_state.video = Some(job),
            Err(e) => app.set_status(e, true),
        }
    });
}

fn start(app: &SolveApp, selection: Value, path: String, frames: usize, options: Options, camera: solidcraft_viewport::Camera) -> Result<Task> {
    validate(Path::new(&path), options.size, frames)?;
    solidcraft_engine::io::vfs::check(&path).map_err(|e| e.to_string())?;
    let mut source = app.session.scratch();
    let shared = crate::render_workspace::animation_video_ready_host(app);
    let scope = solidcraft_engine::io::vfs::current_scope();
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicUsize::new(0));
    let (stop, progress) = (cancel.clone(), done.clone());
    let (tx, rx) = mpsc::channel();
    solidcraft_engine::kernel::kernel_thread("penumbra-video")
        .spawn(move || {
            let outcome = solidcraft_engine::io::vfs::scoped(scope, || {
                check(&stop)?;
                let host = shared.map_or_else(crate::render_workspace::animation_video_new_host, Ok)?;
                source.register_render_job_host(host).map_err(|e| e.to_string())?;
                encode(&mut source, &selection, Path::new(&path), frames, &options, camera, &stop, &progress)?;
                Ok(path)
            });
            let _ = tx.send(outcome);
        })
        .map_err(|e| e.to_string())?;
    Ok(Task { cancel, done, total: frames, rx })
}

fn check(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Acquire) { Err("Penumbra video export cancelled.".into()) } else { Ok(()) }
}

fn command(s: &mut solidcraft_engine::Session, name: &str, params: &Value) -> Result<Value> {
    s.execute(name, params).map_err(|e| e.to_string())
}

fn plan(s: &mut solidcraft_engine::Session, options: &Options, camera: solidcraft_viewport::Camera) -> Result<Value> {
    let mut setup = match &options.shot {
        Some(name) => s.doc.render.setups.get(name).cloned().ok_or("The selected render shot no longer exists.")?,
        None => RenderSetup { camera, ..Default::default() },
    };
    (setup.width, setup.height) = options.size;
    let q = command(s, "render.quality.prepare", &json!({"id":options.quality, "variant":"fixed_samples_png", "acknowledge_omissions":true}))?;
    let q = &q["gpu_options"];
    let integer = |key: &str| q[key].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| format!("Quality profile has no {key}."));
    let mut job = match setup.job.take() {
        Some(RenderJob::GpuPath { options, .. }) => options,
        None => Box::<GpuJob>::default(),
        _ => return Err("Select a GPU render shot for Penumbra video; CAD/CPU options cannot be silently converted.".into()),
    };
    job.samples = integer("samples")?;
    job.max_depth = integer("max_depth")?;
    job.seed = integer("seed")?;
    job.adaptive = None;
    // Do not run a still-image filter independently on video frames: it can flicker.
    job.denoise = false;
    job.denoise_diagnostics = false;
    job.linear_exr = false;
    setup.job = Some(RenderJob::GpuPath { options: job, transparent_background: false });
    if let Some(environment) = options.environment {
        let name = (0..=s.doc.render.setups.len())
            .map(|i| format!("Animation export {i}"))
            .find(|name| !s.doc.render.setups.contains_key(name))
            .ok_or("No private render setup name.")?;
        let revision = s.revision;
        let reply = command(
            s,
            "render.preset.apply",
            &json!({
                "id":environment,"name":name,"set":setup,"expected_revision":revision,
                "replace_lighting_and_environment":true,"replace_stage":true
            }),
        )?;
        setup = serde_json::from_value(reply["setup"].clone()).map_err(|e| e.to_string())?;
    }
    Ok(json!({"settings":setup,"experimental_executor":"wavefront_v2"}))
}

fn png(pose: &solidcraft_engine::Session, request: &Value, stop: &AtomicBool) -> Result<Arc<solidcraft_engine::render::job::RenderFrame>> {
    use solidcraft_engine::render::job::Phase;
    check(stop)?;
    let mut owner = pose.scratch();
    let reply = command(&mut owner, "render.start", request)?;
    let id = serde_json::from_value(reply["job"].clone()).map_err(|e| e.to_string())?;
    let job = owner.render_job_handle(id).map_err(|e| e.to_string())?;
    let mut cancelling = false;
    loop {
        if stop.load(Ordering::Acquire) && !cancelling {
            let _ = job.cancel();
            cancelling = true;
        }
        let status = job.status().map_err(|e| e.to_string())?;
        if status.progress.phase.terminal() && job.work_released() {
            check(stop)?;
            if status.progress.phase != Phase::Completed {
                return Err(status.error.map_or_else(|| "Penumbra did not complete the frame.".into(), |e| e.to_string()));
            }
            return job.frame().map_err(|e| e.to_string())?.ok_or("Penumbra did not return a frame.".into());
        }
        std::thread::sleep(POLL);
    }
}

fn encode(
    source: &mut solidcraft_engine::Session,
    motion: &Value,
    path: &Path,
    frames: usize,
    options: &Options,
    camera: solidcraft_viewport::Camera,
    stop: &AtomicBool,
    done: &AtomicUsize,
) -> Result<()> {
    validate(path, options.size, frames)?;
    let request = plan(source, options, camera)?;
    let workspace = Workspace::new(path.parent().ok_or("Missing video destination directory.")?)?;
    let output = workspace.0.join("movie.mp4");
    let log_path = workspace.0.join("encoder.log");
    let log = std::fs::File::create_new(&log_path).map_err(|e| e.to_string())?;
    let ffmpeg = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n", "-f", "image2pipe", "-framerate"])
        .arg(FPS.to_string())
        .args([
            "-c:v",
            "png",
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-preset",
            "fast",
            "-crf",
            "17",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ])
        .arg(&output)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .map_err(|e| format!("Could not start FFmpeg (required for MP4): {e}"))?;
    let mut child = StopGuard(ffmpeg);
    let mut input = child.0.stdin.take().ok_or("FFmpeg input unavailable.")?;
    // The editor timeline has an inclusive endpoint; the video's exact duration uses [0, frames).
    let rendered = source.visit_animation_poses(
        motion,
        frames + 1,
        0..frames,
        || stop.load(Ordering::Acquire),
        |i, pose| {
            let frame = png(pose, &request, stop).map_err(|e| solidcraft_engine::EngineError::Other(format!("Frame {}: {e}", i + 1)))?;
            input.write_all(frame.png()).map_err(|e| solidcraft_engine::EngineError::Other(format!("Frame {}: FFmpeg input: {e}", i + 1)))?;
            done.store(i + 1, Ordering::Release);
            Ok(())
        },
    );
    drop(input);
    check(stop)?;
    if let Err(e) = rendered {
        return Err(e.to_string());
    }
    let result = loop {
        check(stop)?;
        match child.0.try_wait().map_err(|e| e.to_string())? {
            Some(result) => break result,
            None => std::thread::sleep(POLL),
        }
    };
    if !result.success() {
        use std::io::Read;
        let mut detail = String::new();
        if let Ok(file) = std::fs::File::open(&log_path) {
            let _ = file.take(4096).read_to_string(&mut detail);
        }
        return Err(format!("FFmpeg did not encode the video: {}", detail.trim()));
    }
    if std::fs::metadata(&output).map_err(|e| e.to_string())?.len() == 0 || done.load(Ordering::Acquire) != frames {
        return Err("The video is incomplete.".into());
    }
    check(stop)?;
    // Hard link on the same filesystem: publish atomically, never overwrite a file
    // created since the picker opened. Drop then removes only the staging link.
    std::fs::hard_link(&output, path).map_err(|e| format!("Could not publish the video: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_odd_sizes_and_unbounded_ranges() {
        let path = std::env::temp_dir().join("nonexistent-solidcraft-movie-validation.mp4");
        assert!(validate(&path, (1921, 1080), 1440).is_err());
        assert!(validate(&path, (1920, 1080), 3601).is_err());
        assert!(validate(&path, (1920, 1080), 1440).is_ok());
    }
    /// Opt in locally: requires FFmpeg/FFprobe and a working Penumbra adapter.
    #[test]
    #[ignore = "native Penumbra and FFmpeg integration"]
    fn native_penumbra_mp4_contains_motion() {
        let mut s = solidcraft_engine::Session::default();
        for (name, x) in [("A", 0), ("B", 20)] {
            command(&mut s, "component.activate", &json!({"component":"root"})).unwrap();
            command(&mut s, "component.create", &json!({"name":name})).unwrap();
            command(&mut s, "solid.box", &json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
        }
        command(&mut s, "component.activate", &json!({"component":"root"})).unwrap();
        command(&mut s, "occurrence.ground", &json!({"occurrence":"A","grounded":true})).unwrap();
        command(&mut s, "joint.create", &json!({"type":"slider","a":{"face":[10,5,5]},"b":{"face":[20,5,5]},"name":"Rail"})).unwrap();
        command(&mut s, "motion.study", &json!({"name":"Slide","steps":6,"keys":[{"joint":"Rail","points":[[0,10],[6,22]]}]})).unwrap();
        s.register_render_job_host(crate::render_workspace::animation_video_new_host().unwrap()).unwrap();
        let camera: solidcraft_viewport::Camera =
            serde_json::from_value(json!({"target":[20,5,5],"yaw":0.35,"pitch":0.32,"distance":95.0,"fov":0.55})).unwrap();
        let temp = Workspace::new(&std::env::temp_dir()).unwrap();
        let path = temp.0.join("movie.mp4");
        let done = AtomicUsize::new(0);
        let document = s.doc.clone();
        let mut sc = s.scratch();
        encode(
            &mut sc,
            &json!({"study":"Slide"}),
            &path,
            6,
            &Options { size: (160, 90), quality: "Q-001", environment: None, shot: None },
            camera,
            &AtomicBool::new(false),
            &done,
        )
        .unwrap();
        assert_eq!(done.load(Ordering::Acquire), 6);
        assert!(Arc::ptr_eq(&document, &s.doc));
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,nb_frames,r_frame_rate,codec_name", "-of", "json"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(probe.status.success());
        let meta: Value = serde_json::from_slice(&probe.stdout).unwrap();
        assert_eq!(meta["streams"][0], json!({"codec_name":"h264","width":160,"height":90,"r_frame_rate":"24/1","nb_frames":"6"}));
        let raw =
            Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&path).args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]).output().unwrap();
        assert!(raw.status.success());
        let pixels = 160 * 90;
        assert_eq!(raw.stdout.len(), 6 * pixels);
        assert!(raw.stdout[..pixels].iter().zip(&raw.stdout[5 * pixels..]).filter(|(a, b)| a.abs_diff(**b) > 16).count() > 70);
    }
}
