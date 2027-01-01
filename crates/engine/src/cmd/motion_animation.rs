//! Motion animations (`motion.export_animation`): a study played, one joint driven, or an exploded
//! view coming apart (and back together), drawn frame by frame by the headless renderer the host
//! installed ([`crate::capture`]) and written as an animated GIF or a folder of PNG frames. Sampled
//! on a copy, as a trace is: the design is not changed, nor its placements.

use std::collections::BTreeSet;

use cad_values::Vec3;
use serde_json::{Map, Value};
use solidcraft_doc::Mat;
use solidcraft_doc::appearance::{FaceLook, Look};
use solidcraft_doc::config::Column;

use super::{Plan, drive_with_contact, explode_moves, exploded_at, motion_plan, sample_count, unmoved_joints, view_index};
use crate::capture::{self, Renderer, Sequence, SequenceRenderer, SlotMotion};
use crate::params::{bad, str_};
use crate::schema::motion_analysis::StudyStop;
use crate::schema::motion_animation::{
    AnimationBackground, AnimationExported, CAMERA_FIELDS, CameraEasing, DEFAULT_GIF_PIXELS, MAX_FRAMES, MAX_GIF_PIXELS, MAX_PNG_PIXELS, MAX_SIDE,
    OutputFormat, parse_background, parse_camera_keys, parse_output_path,
};
use crate::schema::motion_play::UnmovedJoint;
use crate::view::TrackedOccurrence;
use crate::{Result, Session};
use solidcraft_viewport::Camera;

/// Only the finish layer is sampled here. It never writes into the solver's
/// previous pose or the source design, even in the palette pass.
fn with_finish(s: &Session, study: &solidcraft_doc::motion::MotionStudy, step: f64, preview: bool, cmd: &str) -> Result<Session> {
    let mut copy = s.scratch();
    copy.pending_moves.clone_from(&s.pending_moves);
    copy.pending_poses.clone_from(&s.pending_poses);
    if let Some(t) = &study.finish {
        let state = s.model.state();
        t.apply(copy.doc_mut(), &state, study.steps, step, preview).map_err(|why| bad(cmd, why))?;
    }
    Ok(copy)
}

fn keyed_study<'a>(s: &'a Session, p: &Value, cmd: &str) -> Result<Option<&'a solidcraft_doc::motion::MotionStudy>> {
    if p.get("study").is_none() {
        return Ok(None);
    }
    Ok(s.doc.assembly.studies.get(super::study_index(s, p, cmd)?).filter(|m| m.finish.is_some()))
}

/// What the frames show.
enum Motion {
    /// Camera-only orbit/path driven by `camera_keys`.
    None,
    /// A study played or a joint driven: the values driven, and what they are at each frame.
    Drive(BTreeSet<(u64, usize)>, Plan),
    /// An exploded view's moves coming apart, and back together when true.
    Explode(Vec<(u64, Mat, Vec3)>, bool),
}

fn prepare_motion(s: &Session, p: &Value, cmd: &str, allow_static: bool) -> Result<(usize, Motion)> {
    let pose = match (p.get("view"), p.get("study").or(p.get("joint"))) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give an exploded `view`, a `study` or a `joint`: one of them")),
        (Some(_), None) => {
            let back = match p.get("back") {
                None => false,
                Some(Value::Bool(back)) => *back,
                _ => return Err(bad(cmd, "`back` must be true or false")),
            };
            let v = s.doc.assembly.exploded.get(view_index(s, p, cmd)?).ok_or_else(|| bad(cmd, "view"))?;
            (if back { 81 } else { 41 }, Motion::Explode(explode_moves(s, v), back))
        }
        (None, driven) => {
            if driven.is_none() {
                if !allow_static {
                    return Err(bad(cmd, "give a `study`, a `joint` with `from` and `to`, or an exploded `view`"));
                }
                if p.get("back").is_some() {
                    return Err(bad(cmd, "`back` goes with an exploded `view`"));
                }
                (61, Motion::None)
            } else {
                if p.get("back").is_some() {
                    return Err(bad(cmd, "`back` goes with an exploded `view`"));
                }
                let (default, given, plan) = motion_plan(s, p, cmd)?;
                if keyed_study(s, p, cmd)?.is_some_and(|study| study.keys.is_empty() && !study.has_model_keys()) {
                    (default, Motion::None)
                } else {
                    (default, Motion::Drive(given, plan))
                }
            }
        }
    };
    Ok(pose)
}

type MotionStop = (usize, Option<Map<String, Value>>, Option<Map<String, Value>>);

impl Session {
    /// Evaluate a bounded range of native CAD motion poses on a scratch session.
    ///
    /// The motion selector reuses the saved study, one-joint drive, or exploded
    /// view from the existing motion exporter. An empty object keeps the
    /// assembly static. The caller owns an optional camera/light timeline.
    /// No display renderer, export path, or source-document change is needed.
    ///
    /// Joint contact and loop solving are path dependent. Even when visiting
    /// a later range the native evaluator starts from frame zero and visits
    /// every previous solver step without exposing those frames to the caller.
    /// Sequential playback should visit one range instead of calling this once
    /// per frame. The interval is inclusive at the two motion endpoints, just
    /// as in the older animation exporter. A looping caller may omit the last
    /// frame from its output range.
    ///
    /// A callback receives the resolved frame as read-only Session; its actual
    /// world placements can be extracted via `product_scene::extract`. The
    /// return value reports the first joint contact/loop stop, if there was one.
    pub fn visit_animation_poses(
        &self,
        selector: &Value,
        frames: usize,
        output: std::ops::Range<usize>,
        mut cancelled: impl FnMut() -> bool,
        mut visit: impl FnMut(usize, &Session) -> Result<()>,
    ) -> Result<Option<Value>> {
        let cmd = "animation poses";
        const MAX_POSE_FRAMES: usize = 3601;
        if !(2..=MAX_POSE_FRAMES).contains(&frames) || output.start >= output.end || output.end > frames {
            return Err(bad(cmd, "frame range must be nonempty and within a 2…3601-frame pose sequence"));
        }
        let params = selector.as_object().ok_or_else(|| bad(cmd, "motion selector must be an object"))?;
        let keys: &[&str] = if params.contains_key("view") {
            &["view", "back"]
        } else if params.contains_key("study") {
            &["study", "fps"]
        } else if params.contains_key("joint") {
            &["joint", "index", "from", "to"]
        } else {
            &[]
        };
        if params.keys().any(|k| !keys.contains(&k.as_str())) {
            return Err(bad(cmd, "choose one motion: a saved view, a study, or a joint with from and to"));
        }
        let (_, mut motion) = prepare_motion(self, selector, cmd, params.is_empty())?;
        let mut staging = self.scratch();
        staging.clear_pending_moves();
        let mut stop = None;
        let mut unmoved = Vec::new();
        let study = keyed_study(self, selector, cmd)?;
        let fps =
            selector.get("fps").map(|v| v.as_f64().filter(|n| (1.0..=50.).contains(n)).ok_or_else(|| bad(cmd, "Invalid frame rate."))).transpose()?;
        let first = if matches!(motion, Motion::None) { output.start } else { 0 };
        for index in first..output.end {
            if cancelled() {
                return Err(crate::EngineError::Cancelled(cmd.into()));
            }
            advance_frame(&mut staging, &mut motion, index, frames, &mut stop, &mut unmoved)?;
            if index >= output.start {
                if let Some(m) = study {
                    visit(index, &with_finish(&staging, m, m.output_step(index, frames, fps), false, cmd)?)?;
                } else {
                    visit(index, &staging)?;
                }
            }
        }
        Ok(stop.map(|(index, by_loop, by_contact)| {
            serde_json::json!({
                "frame": index, "stopped_by_loop": by_loop, "stopped_by_contact": by_contact,
            })
        }))
    }
}

/// RGBA budget for Pass 1 palette sampling (~64 MB raw pixels).
const PALETTE_BUDGET_PIXELS: u64 = 1 << 24;

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    export_with_sequence(s, p, capture::installed().as_deref(), capture::installed_sequence().as_deref())
}

/// [`export`] drawn by `renderer`.
#[cfg(test)]
pub(super) fn export_with(s: &Session, p: &Value, renderer: Option<&Renderer>) -> Result<Value> {
    export_with_sequence(s, p, renderer, None)
}

/// [`export`] drawn by `seq_renderer` (reusing the uploaded GPU scene across frames) when
/// supported, or falling back to `renderer` per frame.
pub(super) fn export_with_sequence(s: &Session, p: &Value, renderer: Option<&Renderer>, seq_renderer: Option<&SequenceRenderer>) -> Result<Value> {
    export_with_budget(s, p, renderer, seq_renderer, PALETTE_BUDGET_PIXELS)
}

pub(super) fn export_with_budget(
    s: &Session,
    p: &Value,
    renderer: Option<&Renderer>,
    seq_renderer: Option<&SequenceRenderer>,
    palette_budget_pixels: u64,
) -> Result<Value> {
    let cmd = "motion.export_animation";
    let path = str_(p, "path")
        .filter(|x| !x.trim().is_empty() && x.len() <= 4096 && !x.chars().any(char::is_control))
        .ok_or_else(|| bad(cmd, "`path` must name a .gif or .apng file, or a folder for PNG frames"))?;
    let format = parse_output_path(path).map_err(|e| bad(cmd, e))?;
    let side = |key: &str, default: u32| match p.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && (16.0..=f64::from(MAX_SIDE)).contains(n))
            .map(|n| n.round() as u32)
            .ok_or_else(|| bad(cmd, format!("`{key}` must be 16…{MAX_SIDE} pixels"))),
    };
    let (width, height) = (side("width", 800)?, side("height", 500)?);
    let study = keyed_study(s, p, cmd)?;
    let timeline = study.and_then(|m| m.finish.as_ref());
    let fps = match p.get("fps") {
        None => timeline.map_or(20., |t| t.fps),
        Some(v) => v.as_f64().filter(|n| n.is_finite() && (1.0..=50.0).contains(n)).ok_or_else(|| bad(cmd, "`fps` must be 1…50"))?,
    };
    let flag = |key: &str, default: bool| match p.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    };
    let ladder = animation_ladder(p).map_err(|e| bad(cmd, e))?;
    let guides = crate::view::Guides { grid: flag("grid", true)?, axes: flag("axes", true)?, viewport_height_px: height, ladder };
    let background = p.get("background").map(parse_background).transpose().map_err(|e| bad(cmd, e))?;
    if format == OutputFormat::Gif && background == Some(AnimationBackground::Transparent) {
        return Err(bad(cmd, "transparent background requires a PNG directory or .apng file"));
    }
    let (palette, transparent) = animation_palette(background.as_ref());
    let (default, mut motion) = prepare_motion(s, p, cmd, p.get("camera_keys").is_some())?;
    let home = || match &motion {
        // Framing both ends: every frame lies between the parts assembled and exploded.
        Motion::Explode(moves, _) => {
            let mut t = s.scratch();
            t.clear_pending_moves();
            let assembled = crate::view::bounds(&t)?;
            t.pending_moves = exploded_at(moves, 1.0);
            let mut c = crate::view::home_camera(&t)?;
            c.fit(&solidcraft_render::view_bounds(&assembled.union(&crate::view::bounds(&t)?)));
            Ok(c)
        }
        Motion::None | Motion::Drive(..) => crate::view::home_camera(s),
    };
    let mut cam = camera(s, home, p.get("camera"), cmd)?;
    let camera_keys = p
        .get("camera_keys")
        .map(|v| -> Result<Vec<ResolvedCameraKey>> {
            parse_camera_keys(v)
                .map_err(|e| bad(cmd, e))?
                .into_iter()
                .map(|k| {
                    let resolved = apply_camera_fields(cam, &k.fields, cmd)?;
                    Ok(ResolvedCameraKey { at: k.at, easing: k.easing, cam: resolved })
                })
                .collect()
        })
        .transpose()?;
    // At least 4 frames fit even at the largest size.
    let frame_px = width as usize * height as usize;
    let max = MAX_FRAMES.min(if format == OutputFormat::Gif { MAX_GIF_PIXELS } else { MAX_PNG_PIXELS } / frame_px);
    let default_max = MAX_FRAMES.min(if format == OutputFormat::Gif { DEFAULT_GIF_PIXELS } else { MAX_PNG_PIXELS } / frame_px);
    let default = if let Some(t) = timeline {
        t.check(default.saturating_sub(1) as u32).map_err(|e| bad(cmd, e))?;
        ((default as f64 * fps / t.fps).round() as usize).max(2)
    } else {
        default
    };
    let n = sample_count(p, default.min(default_max), max, cmd)
        .map_err(|_| bad(cmd, format!("`samples` must be 2…{max} for {width} × {height} frames")))?;
    let range = p.get("png_range").map(|v| crate::schema::motion_animation::parse_png_range(v, format, n).map_err(|e| bad(cmd, e))).transpose()?;
    let [first, last] = range.unwrap_or([0, n - 1]);
    let camera_moving = camera_keys.is_some();
    let camera_zooming = camera_keys.as_deref().is_some_and(|keys| {
        let Some(first) = keys.first() else { return false };
        keys.iter().skip(1).any(|k| {
            (k.cam.half_height() - first.cam.half_height()).abs() > 1e-9
                || (k.cam.distance - first.cam.distance).abs() > 1e-9
                || (k.cam.fov - first.cam.fov).abs() > 1e-9
        })
    });
    let can_reuse_seq = !(guides.grid && camera_moving) && !(guides.axes && camera_zooming);
    if renderer.is_none() && (seq_renderer.is_none() || !can_reuse_seq || !s.section.is_empty()) {
        return Err(bad(cmd, "no renderer is installed to draw pictures in this process"));
    }
    // A destination outside an agent's folders is refused before anything is drawn.
    let io = |e: std::io::Error| bad(cmd, format!("{path}: {e}"));
    solidcraft_io::vfs::check(path).map_err(io)?;
    let frame_path = |k: usize| std::path::Path::new(path).join(format!("frame-{k:04}.png")).to_string_lossy().to_string();
    let cuts = s.section_cuts();
    if matches!(motion, Motion::Drive(..)) && s.camera.is_none() && p.get("camera").is_none() && camera_keys.is_none() {
        // The largest excursion need not be at either end or the midpoint. Replay the
        // export samples in order with a separate plan so model keys and contact history
        // cannot change the first rendered frame. Fit once to avoid a moving camera.
        let (_, mut preview) = prepare_motion(s, p, cmd, false)?;
        let mut staging = frame_session(s);
        staging.clear_pending_moves();
        let mut bounds = solidcraft_geom::Aabb3::EMPTY;
        let mut stop = None;
        let mut unmoved = Vec::new();
        for k in 0..n {
            advance_frame(&mut staging, &mut preview, k, n, &mut stop, &mut unmoved)?;
            bounds = bounds.union(&crate::view::bounds(&staging)?);
        }
        if !bounds.is_empty() && !cam.fit_aspect(&solidcraft_render::view_bounds(&bounds), f64::from(width) / f64::from(height)) {
            return Err(bad(cmd, "motion exceeds the camera framing range"));
        }
    }
    let frame_camera = |k| {
        let u = study.map_or_else(|| k as f64 / (n - 1) as f64, |m| m.output_step(k, n, Some(fps)) / f64::from(m.steps.max(1)));
        camera_at(&cam, camera_keys.as_deref(), u)
    };
    let mut ctx = RenderCtx {
        study,
        fps,
        section: &cuts,
        guides,
        palette: &palette,
        transparent,
        renderer,
        seq_renderer,
        can_reuse_seq,
        width,
        height,
        cmd,
        active_seq: None,
        seq_disabled: false,
        seq_model: None,
        // Only a study can reapply a row that was already active before playback.
        track_looks: s.doc.configs.active.is_some()
            && p.get("study").is_some()
            && s.doc.assembly.studies.get(super::study_index(s, p, cmd)?).is_some_and(|study| !study.configs.is_empty()),
    };
    let (mut bytes, mut drawn_by) = (0, "");
    // The frame where the motion stopped short, and what stopped it: a loop, or a contact set.
    let mut stop: Option<MotionStop> = None;
    // The driven joints that can move nothing, found at the first frame.
    let mut unmoved = Vec::new();
    let frame_pixels = u64::from(width) * u64::from(height);
    let total_pixels = frame_pixels.saturating_mul(n as u64);
    let fps = match format {
        OutputFormat::Gif => {
            // GIF counts in hundredths of a second: frame lengths that add up to the rate asked for.
            let delays = crate::render::gif_delays(n, fps);
            let gif_bytes = if total_pixels > palette_budget_pixels {
                let (mask, pixel_stride) = palette_sample_plan(n, frame_pixels, palette_budget_pixels);
                let mut builder = crate::render::GifPaletteBuilder::new();
                if let Some(last_sampled) = mask.iter().rposition(|&s| s) {
                    let mut t1 = frame_session(s);
                    t1.clear_pending_moves();
                    let mut ignored_stop = None;
                    for (k, &sample) in mask.iter().enumerate().take(last_sampled + 1) {
                        advance_frame(&mut t1, &mut motion, k, n, &mut ignored_stop, &mut unmoved)?;
                        if sample {
                            let frame_cam = frame_camera(k);
                            let pic = ctx.render_frame(&t1, &frame_cam, k, n)?;
                            drawn_by = pic.renderer;
                            builder.add_rgba_strided(&pic.rgba, pixel_stride);
                        }
                    }
                }
                let pal = builder.build();
                let mut encoder =
                    crate::render::GifEncoder::new(width as usize, height as usize, pal).ok_or_else(|| bad(cmd, "GIF encoding failed"))?;
                let mut t2 = frame_session(s);
                t2.clear_pending_moves();
                for (k, &delay) in delays.iter().enumerate().take(n) {
                    advance_frame(&mut t2, &mut motion, k, n, &mut stop, &mut unmoved)?;
                    let frame_cam = frame_camera(k);
                    let pic = ctx.render_frame(&t2, &frame_cam, k, n)?;
                    drawn_by = pic.renderer;
                    encoder.push_frame(&pic.rgba, delay).ok_or_else(|| bad(cmd, "GIF encoding failed"))?;
                }
                encoder.finish().ok_or_else(|| bad(cmd, "GIF encoding failed"))?
            } else {
                let mut frames = Vec::with_capacity(n);
                let mut t = frame_session(s);
                t.clear_pending_moves();
                for k in 0..n {
                    advance_frame(&mut t, &mut motion, k, n, &mut stop, &mut unmoved)?;
                    let frame_cam = frame_camera(k);
                    let pic = ctx.render_frame(&t, &frame_cam, k, n)?;
                    drawn_by = pic.renderer;
                    frames.push(pic.rgba);
                }
                crate::render::gif(width as usize, height as usize, &frames, &delays).ok_or_else(|| bad(cmd, "GIF encoding failed"))?
            };
            solidcraft_io::write_atomic(std::path::Path::new(path), &gif_bytes, false).map_err(io)?;
            bytes = gif_bytes.len();
            // The rate it plays at: its frames over the time they last.
            let total: u32 = delays.iter().map(|&d| u32::from(d)).sum();
            Some(if total == 0 { fps } else { n as f64 * 100.0 / f64::from(total) })
        }
        OutputFormat::Apng => {
            let delays = crate::render::gif_delays(n, fps);
            let frame_count = u32::try_from(n).map_err(|_| bad(cmd, "too many frames for APNG"))?;
            let mut encoder = crate::render::ApngEncoder::new(width, height, frame_count).ok_or_else(|| bad(cmd, "APNG encoding failed"))?;
            let mut t = frame_session(s);
            t.clear_pending_moves();
            for (k, &delay) in delays.iter().enumerate().take(n) {
                advance_frame(&mut t, &mut motion, k, n, &mut stop, &mut unmoved)?;
                let frame_cam = frame_camera(k);
                let pic = ctx.render_frame(&t, &frame_cam, k, n)?;
                drawn_by = pic.renderer;
                encoder.push_frame(&pic.rgba, delay, 100).ok_or_else(|| bad(cmd, "APNG encoding failed"))?;
            }
            let apng_bytes = encoder.finish().ok_or_else(|| bad(cmd, "APNG encoding failed"))?;
            solidcraft_io::write_atomic(std::path::Path::new(path), &apng_bytes, false).map_err(io)?;
            bytes = apng_bytes.len();
            let total: u32 = delays.iter().map(|&d| u32::from(d)).sum();
            Some(if total == 0 { fps } else { n as f64 * 100.0 / f64::from(total) })
        }
        OutputFormat::PngDir => {
            let mut t = frame_session(s);
            t.clear_pending_moves();
            let start = if matches!(motion, Motion::Drive(..)) { 0 } else { first };
            for k in start..=last {
                advance_frame(&mut t, &mut motion, k, n, &mut stop, &mut unmoved)?;
                if k < first {
                    continue;
                }
                let frame_cam = frame_camera(k);
                let pic = ctx.render_frame(&t, &frame_cam, k, n)?;
                drawn_by = pic.renderer;
                if k == first {
                    solidcraft_io::vfs::create_dir_all(path).map_err(io)?;
                }
                if k == 0 && range.is_none() {
                    // Remove prior frames only once frame 0 renders so a failed start leaves existing PNGs intact.
                    for stale in (1..=MAX_FRAMES).map(frame_path).filter(|f| solidcraft_io::vfs::exists(f)) {
                        solidcraft_io::vfs::remove(&stale).map_err(|e| bad(cmd, format!("{stale}: {e}")))?;
                    }
                }
                let png = solidcraft_viewport::png(width as usize, height as usize, pic.rgba).ok_or_else(|| bad(cmd, "PNG encoding failed"))?;
                let file = frame_path(k + 1);
                solidcraft_io::vfs::write(&file, &png).map_err(|e| bad(cmd, format!("{file}: {e}")))?;
                bytes += png.len();
            }
            None
        }
    };
    drop(ctx);
    let (stopped_at, stopped_by_loop, stopped_by_contact) = match stop {
        Some((k, by_loop, by_contact)) => (Some(k), by_loop, by_contact),
        None => (None, None, None),
    };
    super::typed_reply(
        cmd,
        AnimationExported {
            path: path.to_string(),
            format: match format {
                OutputFormat::Gif => "gif",
                OutputFormat::Apng => "apng",
                OutputFormat::PngDir => "png",
            },
            frames: last - first + 1,
            width,
            height,
            fps,
            bytes,
            renderer: drawn_by,
            warning: if timeline.is_some() && drawn_by == "cpu" {
                Some("CPU snapshots show color and approximate glow. Face images are unlit. Roughness and light transport are not evaluated.")
            } else if timeline.is_some() {
                Some("Viewport snapshots approximate glow with color. They do not light other parts.")
            } else {
                capture::warning(drawn_by)
            },
            stop: StudyStop { stopped_at, stopped_by_loop },
            stopped_by_contact,
            unmoved,
            param_warnings: Vec::new(),
        },
    )
}

struct ResolvedCameraKey {
    at: f64,
    easing: CameraEasing,
    cam: Camera,
}

fn apply_camera_fields(base: Camera, fields: &Map<String, Value>, cmd: &str) -> Result<Camera> {
    let mut v = serde_json::to_value(base).map_err(|e| bad(cmd, e.to_string()))?;
    for (k, x) in fields {
        if !CAMERA_FIELDS.contains(&k.as_str()) {
            return Err(bad(cmd, format!("unknown camera field `{k}` (it takes {})", CAMERA_FIELDS.join(", "))));
        }
        if let Some(o) = v.as_object_mut() {
            o.insert(k.clone(), x.clone());
        }
    }
    let mut cam: Camera = serde_json::from_value(v).map_err(|e| bad(cmd, format!("bad camera: {e}")))?;
    if !cam.is_valid() || cam.distance > 1e15 || cam.pitch.abs() > std::f64::consts::FRAC_PI_2 || !(0.0..3.0).contains(&cam.fov) {
        return Err(bad(
            cmd,
            "the camera must be finite, with a distance up to 1e15 mm, a pitch within ±π/2 and a fov of 0 (orthographic) to 3 radians",
        ));
    }
    // Straight up or down keeps a heading, as ui.camera does.
    let lim = std::f64::consts::FRAC_PI_2 - 1e-6;
    cam.pitch = cam.pitch.clamp(-lim, lim);
    Ok(cam)
}

fn camera_at(base: &Camera, keys: Option<&[ResolvedCameraKey]>, u: f64) -> Camera {
    let Some(keys) = keys else { return *base };
    let Some(first) = keys.first() else { return *base };
    let Some(last) = keys.last() else { return *base };
    if u <= first.at {
        return first.cam;
    }
    if u >= last.at {
        return last.cam;
    }
    if let Some(exact) = keys.iter().find(|key| key.at == u) {
        return exact.cam;
    }
    let Some([k0, k1]) = keys.windows(2).find(|w| w[0].at < u && u < w[1].at) else {
        return last.cam;
    };
    let span = k1.at - k0.at;
    let e = k0.easing.apply((u - k0.at) / span);
    let lerp = |a: f64, b: f64| a + (b - a) * e;
    let lim = std::f64::consts::FRAC_PI_2 - 1e-6;
    Camera {
        target: k0.cam.target + (k1.cam.target - k0.cam.target) * e,
        // Never wrap yaw mod 2π so 360°+ turntable orbits interpolate continuously.
        yaw: lerp(k0.cam.yaw, k1.cam.yaw),
        pitch: lerp(k0.cam.pitch, k1.cam.pitch).clamp(-lim, lim),
        roll: lerp(k0.cam.roll, k1.cam.roll),
        distance: lerp(k0.cam.distance, k1.cam.distance),
        fov: lerp(k0.cam.fov, k1.cam.fov),
        up: k0.cam.up,
        frame: k0.cam.frame,
    }
}

/// The camera the frames are drawn from: the session's (`view.apply`), or `home` framing the
/// model, with the fields `given` sets (`ui.camera`'s reply sets them all).
fn camera(s: &Session, home: impl FnOnce() -> Result<Camera>, given: Option<&Value>, cmd: &str) -> Result<Camera> {
    let base = match s.camera {
        Some(c) => c,
        None => home()?,
    };
    let Some(given) = given else { return Ok(base) };
    let fields = given.as_object().ok_or_else(|| bad(cmd, "`camera` must be an object, such as ui.camera's reply"))?;
    apply_camera_fields(base, fields, cmd)
}

fn compute_slot_motions(s: &Session, tracked: &[TrackedOccurrence]) -> Vec<SlotMotion> {
    let mut out = Vec::new();
    for tr in tracked {
        // Match the shown placement used to upload the base scene, including each flexible
        // occurrence's own pose and any pending move, rather than its shared definition.
        let Ok(placement) = s.occurrence_placement(&tr.path) else { continue };
        let delta = solidcraft_doc::mat_mul(&placement.world, &tr.inv_base);
        if !solidcraft_doc::is_identity(&delta) {
            let rows: [[f32; 4]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| delta[c][r] as f32));
            out.push((tr.slot, rows));
        }
    }
    out
}

struct ModelStateKey {
    config: Option<String>,
    params: Vec<(String, String)>,
    bodies: Vec<(String, Option<Look>)>,
    components: Vec<(u64, Option<Look>)>,
    faces: Option<Vec<FaceLook>>,
}

fn model_state_key(t: &Session, track_looks: bool) -> ModelStateKey {
    let mut key = ModelStateKey {
        config: t.doc.configs.active.clone(),
        params: t.doc.params.iter().map(|p| (p.name.clone(), p.expr.clone())).collect(),
        bodies: Vec::new(),
        components: Vec::new(),
        faces: None,
    };
    if !track_looks {
        return key;
    }
    // Reapplying the active row can restore a look edited after activation. Rigid
    // motion slots cannot update colours already uploaded with the scene.
    let looks = &t.doc.appearances;
    for column in &t.doc.configs.columns {
        match column {
            Column::Appearance(body) => key.bodies.push((body.clone(), looks.bodies.get(body).cloned())),
            Column::ComponentAppearance(id) => key.components.push((*id, looks.components.get(id).cloned())),
            // Applying a face column removes and appends overrides in draw order.
            Column::FaceAppearance(_) if key.faces.is_none() => key.faces = Some(looks.faces.clone()),
            _ => {}
        }
    }
    key
}

/// `grid_base_mm` and `grid_factor`, or the default millimetre ladder when they are left out.
fn animation_ladder(p: &Value) -> std::result::Result<crate::view::GridLadder, String> {
    let base = match p.get("grid_base_mm") {
        None => 1.0,
        Some(v) => v.as_f64().filter(|n| n.is_finite() && *n > 0.0).ok_or("`grid_base_mm` must be a positive finite number")?,
    };
    let factor = match p.get("grid_factor") {
        None => 10,
        Some(v) => v.as_u64().filter(|n| (2..=10_000).contains(n)).map(|n| n as u32).ok_or("`grid_factor` must be 2…10000")?,
    };
    Ok(crate::view::GridLadder::sanitized(base, factor))
}

fn model_state_matches(t: &Session, key: &ModelStateKey) -> bool {
    let looks = &t.doc.appearances;
    t.doc.configs.active == key.config
        && t.doc.params.len() == key.params.len()
        && t.doc.params.iter().zip(&key.params).all(|(p, (n, e))| p.name == *n && p.expr == *e)
        && key.bodies.iter().all(|(body, look)| looks.bodies.get(body) == look.as_ref())
        && key.components.iter().all(|(id, look)| looks.components.get(id) == look.as_ref())
        && key.faces.as_ref().is_none_or(|faces| *faces == looks.faces)
}

struct RenderCtx<'a> {
    section: &'a [crate::SectionPlane],
    guides: crate::view::Guides,
    palette: &'a crate::view::Palette,
    transparent: bool,
    renderer: Option<&'a Renderer>,
    seq_renderer: Option<&'a SequenceRenderer>,
    can_reuse_seq: bool,
    width: u32,
    height: u32,
    cmd: &'a str,
    active_seq: Option<(Box<dyn Sequence>, Vec<TrackedOccurrence>)>,
    seq_disabled: bool,
    seq_model: Option<ModelStateKey>,
    track_looks: bool,
    study: Option<&'a solidcraft_doc::motion::MotionStudy>,
    fps: f64,
}

impl RenderCtx<'_> {
    fn capture_scene(&self, scene: &mut solidcraft_viewport::Scene, cam: &Camera) -> Result<capture::Picture> {
        // Frames of a video are not supersampled, as capture sequences are not: hundreds of them.
        scene.supersample = Some(1);
        if self.transparent {
            capture::rgba_transparent_with(self.renderer, scene, cam, self.width, self.height).map_err(|e| bad(self.cmd, e))
        } else {
            capture::rgba_with(self.renderer, scene, cam, self.width, self.height).map_err(|e| bad(self.cmd, e))
        }
    }

    fn render_frame(&mut self, t: &Session, cam: &Camera, k: usize, n: usize) -> Result<capture::Picture> {
        if let Some(study) = self.study {
            let frame = with_finish(t, study, study.output_step(k, n, Some(self.fps)), true, self.cmd)?;
            // A pose slot cannot replace already uploaded materials or images.
            let mut scene =
                crate::view::scene_with_palette_and_guides(&frame, cam, self.section, crate::view::world_curve_parts, self.palette, self.guides)?;
            if study.finish.as_ref().is_some_and(|timeline| timeline.tracks.iter().any(|track| track.input.decal())) {
                scene.transparent = self.transparent;
                return crate::render_decals::animation_picture(&frame, scene, cam, self.width, self.height, self.cmd);
            }
            return self.capture_scene(&mut scene, cam);
        }
        if self.active_seq.is_some() && !self.seq_model.as_ref().is_some_and(|k| model_state_matches(t, k)) {
            self.active_seq = None;
            self.seq_model = None;
        }
        if self.can_reuse_seq
            && self.active_seq.is_none()
            && !self.seq_disabled
            && let Some(sr) = self.seq_renderer
        {
            let (mut base_scene, tracked) = crate::view::scene_with_motion_slots(t, cam, self.section, self.palette, self.guides)?;
            base_scene.transparent = self.transparent;
            if let Some(tracked) = tracked {
                match sr(&base_scene, self.width, self.height) {
                    Ok(Some(mut seq)) => match capture::render_sequence_frame(&mut *seq, cam, &[], self.width, self.height) {
                        Ok(mut pic) => {
                            if self.transparent {
                                unpremultiply_rgba(&mut pic.rgba);
                            }
                            self.active_seq = Some((seq, tracked));
                            self.seq_model = Some(model_state_key(t, self.track_looks));
                            return Ok(pic);
                        }
                        Err(_) if self.renderer.is_some() => {
                            self.seq_disabled = true;
                        }
                        Err(e) => return Err(bad(self.cmd, e)),
                    },
                    Ok(None) => {
                        self.seq_disabled = true;
                    }
                    Err(_) if self.renderer.is_some() => {
                        self.seq_disabled = true;
                    }
                    Err(e) => return Err(bad(self.cmd, e)),
                }
            } else {
                self.seq_disabled = true;
            }
            return self.capture_scene(&mut base_scene, cam);
        }
        if let Some((seq, tracked)) = self.active_seq.as_mut() {
            let motions = compute_slot_motions(t, tracked);
            match capture::render_sequence_frame(&mut **seq, cam, &motions, self.width, self.height) {
                Ok(mut pic) => {
                    if self.transparent {
                        unpremultiply_rgba(&mut pic.rgba);
                    }
                    return Ok(pic);
                }
                Err(_) if self.renderer.is_some() => {
                    self.active_seq = None;
                    self.seq_model = None;
                    self.seq_disabled = true;
                }
                Err(e) => return Err(bad(self.cmd, e)),
            }
        }
        let mut scene = crate::view::scene_with_palette_and_guides(t, cam, self.section, crate::view::world_curve_parts, self.palette, self.guides)?;
        self.capture_scene(&mut scene, cam)
    }
}

fn is_dark_rgb(rgb: [u8; 3]) -> bool {
    0.2126 * f64::from(rgb[0]) + 0.7152 * f64::from(rgb[1]) + 0.0722 * f64::from(rgb[2]) < 128.0
}

fn animation_palette(bg: Option<&AnimationBackground>) -> (crate::view::Palette, bool) {
    use crate::view::Palette;
    use solidcraft_viewport::Rgb;
    let to_rgb = |[r, g, b]: [u8; 3]| Rgb(r, g, b);
    match bg {
        None | Some(AnimationBackground::Light) => (Palette::DEFAULT, false),
        Some(AnimationBackground::Dark) => (Palette::DARK, false),
        Some(AnimationBackground::Transparent) => (Palette::DEFAULT, true),
        Some(AnimationBackground::Solid(c)) => {
            let mut p = if is_dark_rgb(*c) { Palette::DARK } else { Palette::DEFAULT };
            p.background = (to_rgb(*c), to_rgb(*c));
            p.background_middle = None;
            (p, false)
        }
        Some(AnimationBackground::Gradient { top, bottom, middle }) => {
            let avg = std::array::from_fn(|i| ((u16::from(top[i]) + u16::from(bottom[i])) / 2) as u8);
            let mut p = if is_dark_rgb(avg) { Palette::DARK } else { Palette::DEFAULT };
            p.background = (to_rgb(*top), to_rgb(*bottom));
            p.background_middle = middle.map(to_rgb);
            (p, false)
        }
    }
}

fn unpremultiply_rgba(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// The session a frame is drawn from: a scratch copy of `s` that hatches the section's cuts (given
/// to the scene from `s`) as `s` does, since a scratch copy leaves the section out.
fn frame_session(s: &Session) -> Session {
    let mut t = s.scratch();
    t.section_hatch = s.section_hatch;
    t
}

fn advance_frame(
    t: &mut Session,
    motion: &mut Motion,
    k: usize,
    n: usize,
    stop: &mut Option<MotionStop>,
    unmoved: &mut Vec<UnmovedJoint>,
) -> Result<()> {
    // Moves only shown (an exploded view, the pose an open Motion Study dialog shows) start cleared
    // before k = 0 so joints solve from assembled placements.
    match motion {
        Motion::None => {}
        Motion::Drive(given, plan) => {
            let want = plan(t, k, n)?;
            let (r, sol) = drive_with_contact(t, &want, given)?;
            // As `motion.play` names them: their frames stand still, and the reply says why.
            // A study's configurations can unsuppress one later: it is listed only while every
            // frame so far has it standing still.
            if k == 0 {
                *unmoved = unmoved_joints(t, &sol, given);
            } else if !unmoved.is_empty() {
                let now = unmoved_joints(t, &sol, given);
                unmoved.retain(|u| now.iter().any(|n| n.joint == u.joint));
            }
            // A Cable body is laid by where its anchors stand, which moving its mesh does not do
            // (#35588): each frame builds the model again, as the motion checks do.
            if t.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CableBody { .. }) && !f.suppressed) {
                t.evaluate_in_place();
            }
            if stop.is_none() && (r["stopped_by_loop"].is_object() || r["stopped_by_contact"].is_object()) {
                *stop = Some((k, r["stopped_by_loop"].as_object().cloned(), r["stopped_by_contact"].as_object().cloned()));
            }
        }
        // Shown as explode.show shows it, the way out at a steady pace (and back).
        Motion::Explode(moves, back) => {
            let u = k as f64 / (n - 1) as f64;
            t.pending_moves = exploded_at(moves, if *back { 1.0 - (2.0 * u - 1.0).abs() } else { u });
        }
    }
    Ok(())
}

/// Returns `(frame_mask, pixel_stride)` for Pass 1 palette training within `budget_pixels`.
/// When `budget_pixels` cannot hold two full frames, samples up to 8 evenly spaced frames with
/// `pixel_stride` > 1 so later poses still contribute colours without blowing the pixel budget.
fn palette_sample_plan(n: usize, frame_pixels: u64, budget_pixels: u64) -> (Vec<bool>, usize) {
    let mut mask = vec![false; n];
    if n == 0 {
        return (mask, 1);
    }
    let full_frames = (budget_pixels / frame_pixels.max(1)) as usize;
    if full_frames >= n {
        mask.fill(true);
        return (mask, 1);
    }
    let (count, stride) = if full_frames >= 2 || n < 2 {
        (full_frames.clamp(1, n), 1)
    } else {
        let c = n.min(8);
        let s = (c as u64 * frame_pixels).div_ceil(budget_pixels.max(1)).max(1) as usize;
        (c, s)
    };
    if count == 1 {
        if let Some(first) = mask.first_mut() {
            *first = true;
        }
        return (mask, stride);
    }
    for i in 0..count {
        if let Some(slot) = mask.get_mut(i * (n - 1) / (count - 1)) {
            *slot = true;
        }
    }
    (mask, stride)
}
