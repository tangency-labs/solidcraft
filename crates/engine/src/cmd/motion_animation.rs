//! Motion animations (`motion.export_animation`): a study played, one joint driven, or an exploded
//! view coming apart (and back together), drawn frame by frame by the headless renderer the host
//! installed ([`crate::capture`]) and written as an animated GIF or a folder of PNG frames. Sampled
//! on a copy, as a trace is: the design is not changed, nor its placements.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value};
use solidcore_record::Vec3;
use solidcraft_doc::Mat;

use super::{Plan, drive_with_contact, explode_moves, exploded_at, motion_plan, sample_count, view_index};
use crate::capture::{self, Renderer, Sequence, SequenceRenderer, SlotMotion};
use crate::params::{bad, str_};
use crate::schema::motion_analysis::StudyStop;
use crate::schema::motion_animation::{AnimationExported, CAMERA_FIELDS, MAX_FRAMES, MAX_GIF_PIXELS, MAX_PNG_PIXELS, MAX_SIDE};
use crate::view::TrackedOccurrence;
use crate::{Result, Session};
use solidcraft_viewport::Camera;

/// What the frames show.
enum Motion {
    /// A study played or a joint driven: the values driven, and what they are at each frame.
    Drive(BTreeSet<(u64, usize)>, Plan),
    /// An exploded view's moves coming apart, and back together when true.
    Explode(Vec<(u64, Mat, Vec3)>, bool),
}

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
    let cmd = "motion.export_animation";
    let path = str_(p, "path")
        .filter(|x| !x.trim().is_empty() && x.len() <= 4096 && !x.chars().any(char::is_control))
        .ok_or_else(|| bad(cmd, "`path` must name a .gif file, or a folder for PNG frames"))?;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        return Err(bad(cmd, "`path` is a .gif file or a folder for the PNG frames (frame-0001.png, …), not one .png"));
    }
    let gif = lower.ends_with(".gif");
    // In the browser written files stay in memory until the host takes them, and the host is not
    // told of removed ones: a folder of frames would pile up there.
    if !gif && cfg!(target_arch = "wasm32") {
        return Err(bad(cmd, "a folder of PNG frames is not available in the browser: give a .gif path"));
    }
    let side = |key: &str, default: u32| match p.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && (16.0..=f64::from(MAX_SIDE)).contains(n))
            .map(|n| n.round() as u32)
            .ok_or_else(|| bad(cmd, format!("`{key}` must be 16…{MAX_SIDE} pixels"))),
    };
    let (width, height) = (side("width", 800)?, side("height", 500)?);
    let fps = match p.get("fps") {
        None => 20.0,
        Some(v) => v.as_f64().filter(|n| n.is_finite() && (1.0..=50.0).contains(n)).ok_or_else(|| bad(cmd, "`fps` must be 1…50"))?,
    };
    let flag = |key: &str, default: bool| match p.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    };
    let guides = crate::view::Guides { grid: flag("grid", true)?, axes: flag("axes", true)? };
    let (default, motion) = match (p.get("view"), p.get("study").or(p.get("joint"))) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give an exploded `view`, a `study` or a `joint`: one of them")),
        (Some(_), None) => {
            let back = flag("back", false)?;
            let v = s.doc.assembly.exploded.get(view_index(s, p, cmd)?).ok_or_else(|| bad(cmd, "view"))?;
            (if back { 81 } else { 41 }, Motion::Explode(explode_moves(s, v), back))
        }
        (None, driven) => {
            if driven.is_none() {
                return Err(bad(cmd, "give a `study`, a `joint` with `from` and `to`, or an exploded `view`"));
            }
            if p.get("back").is_some() {
                return Err(bad(cmd, "`back` goes with an exploded `view`"));
            }
            let (default, given, plan) = motion_plan(s, p, cmd)?;
            (default, Motion::Drive(given, plan))
        }
    };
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
        Motion::Drive(..) => crate::view::home_camera(s),
    };
    let cam = camera(s, home, p.get("camera"), cmd)?;
    // At least 4 frames fit even at the largest size.
    let max = MAX_FRAMES.min(if gif { MAX_GIF_PIXELS } else { MAX_PNG_PIXELS } / (width as usize * height as usize));
    let n = sample_count(p, default.min(max), max, cmd).map_err(|_| bad(cmd, format!("`samples` must be 2…{max} for {width} × {height} frames")))?;
    if renderer.is_none() && (seq_renderer.is_none() || !s.section.is_empty()) {
        return Err(bad(cmd, "no renderer is installed to draw pictures in this process"));
    }
    // A destination outside an agent's folders is refused before anything is drawn.
    let io = |e: std::io::Error| bad(cmd, format!("{path}: {e}"));
    solidcraft_io::vfs::check(path).map_err(io)?;
    let frame_path = |k: usize| std::path::Path::new(path).join(format!("frame-{k:04}.png")).to_string_lossy().to_string();
    let mut t = s.scratch();
    // From where the parts are placed: moves only shown (an exploded view, the pose an open
    // Motion Study dialog shows) are not where the joints are solved, nor the assembled placement.
    t.clear_pending_moves();
    let (mut frames, mut bytes, mut drawn_by) = (Vec::new(), 0, "");
    // The frame where the motion stopped short, and what stopped it: a loop, or a contact set.
    let mut stop: Option<(usize, Option<Map<String, Value>>, Option<Map<String, Value>>)> = None;
    let mut active_seq: Option<(Box<dyn Sequence>, Vec<TrackedOccurrence>)> = None;
    for k in 0..n {
        match &motion {
            Motion::Drive(given, plan) => {
                let want = plan(&t, k, n);
                let (r, _) = drive_with_contact(&mut t, &want, given)?;
                if stop.is_none() && (r["stopped_by_loop"].is_object() || r["stopped_by_contact"].is_object()) {
                    stop = Some((k, r["stopped_by_loop"].as_object().cloned(), r["stopped_by_contact"].as_object().cloned()));
                }
            }
            // Shown as explode.show shows it, the way out at a steady pace (and back).
            Motion::Explode(moves, back) => {
                let u = k as f64 / (n - 1) as f64;
                t.pending_moves = exploded_at(moves, if *back { 1.0 - (2.0 * u - 1.0).abs() } else { u });
            }
        }
        let picture = if k == 0
            && let Some(sr) = seq_renderer
        {
            let (base_scene, tracked) = crate::view::scene_with_motion_slots(&t, &cam, &s.section, &crate::view::Palette::DEFAULT, guides)?;
            let seq_pic = if let Some(tracked) = tracked {
                match sr(&base_scene, width, height) {
                    Ok(Some(mut seq)) => match capture::render_sequence_frame(&mut *seq, &cam, &[], width, height) {
                        Ok(pic) => {
                            active_seq = Some((seq, tracked));
                            Some(pic)
                        }
                        Err(_) if renderer.is_some() => None,
                        Err(e) => return Err(bad(cmd, e)),
                    },
                    Ok(None) => None,
                    Err(_) if renderer.is_some() => None,
                    Err(e) => return Err(bad(cmd, e)),
                }
            } else {
                None
            };
            match seq_pic {
                Some(pic) => pic,
                None => capture::rgba_with(renderer, &base_scene, &cam, width, height).map_err(|e| bad(cmd, e))?,
            }
        } else if let Some((seq, tracked)) = active_seq.as_mut() {
            let motions = compute_slot_motions(&t, tracked);
            match capture::render_sequence_frame(&mut **seq, &cam, &motions, width, height) {
                Ok(pic) => pic,
                Err(_) if renderer.is_some() => {
                    active_seq = None;
                    let scene = crate::view::scene_with_guides(&t, &cam, &s.section, guides)?;
                    capture::rgba_with(renderer, &scene, &cam, width, height).map_err(|e| bad(cmd, e))?
                }
                Err(e) => return Err(bad(cmd, e)),
            }
        } else {
            let scene = crate::view::scene_with_guides(&t, &cam, &s.section, guides)?;
            capture::rgba_with(renderer, &scene, &cam, width, height).map_err(|e| bad(cmd, e))?
        };
        drawn_by = picture.renderer;
        if gif {
            frames.push(picture.rgba);
        } else {
            if k == 0 {
                solidcraft_io::vfs::create_dir_all(path).map_err(io)?;
                // Remove prior frames only once frame 0 renders so a failed start leaves existing PNGs intact.
                for stale in (1..=MAX_FRAMES).map(frame_path).filter(|f| solidcraft_io::vfs::exists(f)) {
                    solidcraft_io::vfs::remove(&stale).map_err(|e| bad(cmd, format!("{stale}: {e}")))?;
                }
            }
            let png = solidcraft_viewport::png(width as usize, height as usize, picture.rgba).ok_or_else(|| bad(cmd, "PNG encoding failed"))?;
            let file = frame_path(k + 1);
            solidcraft_io::vfs::write(&file, &png).map_err(|e| bad(cmd, format!("{file}: {e}")))?;
            bytes += png.len();
        }
    }
    drop(active_seq);
    let fps = if gif {
        // GIF counts in hundredths of a second: frame lengths that add up to the rate asked for.
        let delays = crate::render::gif_delays(frames.len(), fps);
        let gif = crate::render::gif(width as usize, height as usize, &frames, &delays).ok_or_else(|| bad(cmd, "GIF encoding failed"))?;
        solidcraft_io::write_atomic(std::path::Path::new(path), &gif, false).map_err(io)?;
        bytes = gif.len();
        // The rate it plays at: its frames over the time they last.
        let total: u32 = delays.iter().map(|&d| u32::from(d)).sum();
        Some(if total == 0 { fps } else { frames.len() as f64 * 100.0 / f64::from(total) })
    } else {
        None
    };
    let (stopped_at, stopped_by_loop, stopped_by_contact) = match stop {
        Some((k, by_loop, by_contact)) => (Some(k), by_loop, by_contact),
        None => (None, None, None),
    };
    super::typed_reply(
        cmd,
        AnimationExported {
            path: path.to_string(),
            format: if gif { "gif" } else { "png" },
            frames: n,
            width,
            height,
            fps,
            bytes,
            renderer: drawn_by,
            warning: capture::warning(drawn_by),
            stop: StudyStop { stopped_at, stopped_by_loop },
            stopped_by_contact,
            param_warnings: Vec::new(),
        },
    )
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

fn compute_slot_motions(s: &Session, tracked: &[TrackedOccurrence]) -> Vec<SlotMotion> {
    let transforms: HashMap<u64, Mat> =
        s.doc.occurrences.iter().map(|o| (o.id, s.pending_moves.get(&o.id).copied().unwrap_or(o.transform))).collect();
    let mut out = Vec::new();
    for tr in tracked {
        let mut world_now = solidcraft_doc::IDENTITY;
        let mut valid = true;
        for id in &tr.path {
            let Some(m) = transforms.get(id) else {
                valid = false;
                break;
            };
            world_now = solidcraft_doc::mat_mul(&world_now, m);
        }
        if !valid {
            continue;
        }
        let delta = solidcraft_doc::mat_mul(&world_now, &tr.inv_base);
        if !solidcraft_doc::is_identity(&delta) {
            let rows: [[f32; 4]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| delta[c][r] as f32));
            out.push((tr.slot, rows));
        }
    }
    out
}
