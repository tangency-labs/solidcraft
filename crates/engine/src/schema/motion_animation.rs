//! Contract and reply type for Export Motion Animation (`motion.export_animation`, #13310): a
//! study played, one joint driven or an exploded view coming apart, drawn frame by frame and
//! written as an animated GIF or a folder of PNG frames. The design is not changed.
//!
//! The handler (`cmd/motion_animation.rs`) reads its parameters from the raw JSON one after the
//! other, so the contract reads the whole call in the same order and with the same messages:
//! `path`, `width` and `height`, `fps`, `grid` and `axes`, `grid_base_mm` and `grid_factor`, what moves (an exploded `view` with
//! `back`, a `study`, or a `joint` with `from` and `to`), the `camera`, and `samples`, whose
//! upper end follows from the frame size and the format. A key given as `null` is given, as the
//! handler reads it. Keys the handler doesn't read in a case aren't read here either: `back` only
//! goes with a `view`, and `index`, `from` and `to` with a `joint`.
//!
//! The camera's fields are tried on the default camera: a field the handler refuses is wrong
//! whatever camera it completes, so the message is the handler's. What only the session can tell
//! stays the handler's to check: whether the view, the study and the joint exist, whether the
//! joint moves, `index` (its message names the joint's value count), what `from` and `to`
//! evaluate to, whether a renderer is installed and where the file may be written. A call with
//! several problems may get a different one first in strict than with the check off.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::check::whole;
use super::motion_analysis::StudyStop;
use super::motion_play::UnmovedJoint;
use super::types::not_blank_pattern;
use solidcraft_viewport::{Camera, ViewFrame};

/// The most frames of one animation. The handler (`cmd/motion_animation.rs`) uses these limits
/// too, so the schema, the strict check and the handler cannot disagree.
pub(crate) const MAX_FRAMES: usize = 1000;
/// The largest frame side, in pixels.
pub(crate) const MAX_SIDE: u32 = 4096;
/// The previous default pixel ceiling for an animated GIF when `samples` is omitted, preserving
/// historical implicit frame counts.
pub(crate) const DEFAULT_GIF_PIXELS: usize = 64 * 1024 * 1024;
/// The most pixels of a GIF's frames together (large exports stream in two passes within a fixed
/// colour-sampling budget so RAM stays bounded): about 500 frames of 1920 × 1080.
pub(crate) const MAX_GIF_PIXELS: usize = 1 << 30;
/// The most pixels of a PNG folder's frames together (each frame is written as it is drawn):
/// about 500 frames of 1920 × 1080.
pub(crate) const MAX_PNG_PIXELS: usize = 1 << 30;
/// The camera fields `camera` may set: those of `ui.camera`'s reply.
const CAMERA_FIELDS: [&str; 8] = ["target", "yaw", "pitch", "roll", "distance", "fov", "up", "frame"];
/// The handler's message for a camera that isn't finite or is out of range.
const BAD_CAMERA: &str = "the camera must be finite, with a distance up to 1e15 mm, a pitch within ±π/2 and a fov of 0 (orthographic) to 3 radians";

/// Easing applied across one keyframe interval `[k0, k1]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraEasing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Step,
}

impl CameraEasing {
    pub(crate) fn apply(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            CameraEasing::Linear => t,
            CameraEasing::EaseIn => t * t,
            CameraEasing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            CameraEasing::EaseInOut => t * t * (3.0 - 2.0 * t),
            CameraEasing::Step => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

/// Validated camera keyframe parsed from `camera_keys`.
#[derive(Clone, Debug)]
pub struct CameraKeySpec {
    pub at: f64,
    pub easing: CameraEasing,
    pub fields: Map<String, Value>,
}

/// What an animation shows on the model, if anything (animations can also drive `camera_keys` alone).
#[derive(Debug)]
pub enum AnimatedMotion {
    /// No model motion: camera-only animation driven by `camera_keys`.
    CameraOnly,
    /// An exploded view, by id or name, coming apart (and back together with `back`).
    View { view: Value, back: bool },
    /// A motion study, by id or name, played from start to end.
    Study(Value),
    /// A joint, by id or name, driven from `from` to `to`: its value `index` (as given; the
    /// handler checks it against the joint's value count).
    Joint { joint: Value, index: Option<Value>, from: Value, to: Value },
}

/// Output container selected from `path`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Gif,
    Apng,
    PngDir,
}

/// Backdrop appearance for exported animation frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnimationBackground {
    Light,
    Dark,
    Transparent,
    Solid([u8; 3]),
    Gradient { top: [u8; 3], bottom: [u8; 3], middle: Option<[u8; 3]> },
}

/// Validate `path` and pick its [`OutputFormat`].
pub(crate) fn parse_output_path(path: &str) -> Result<OutputFormat, String> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        return Err("`path` is a .gif or .apng file, or a folder for the PNG frames (frame-0001.png, …), not one .png".into());
    }
    let fmt = if lower.ends_with(".gif") {
        OutputFormat::Gif
    } else if lower.ends_with(".apng") {
        OutputFormat::Apng
    } else {
        OutputFormat::PngDir
    };
    if fmt == OutputFormat::PngDir && cfg!(target_arch = "wasm32") {
        return Err("a folder of PNG frames is not available in the browser: give a .gif or .apng path".into());
    }
    Ok(fmt)
}

fn parse_rgb(v: &Value, what: &str) -> Result<[u8; 3], String> {
    let items = v.as_array().filter(|a| a.len() == 3).ok_or_else(|| format!("{what} must be `[r, g, b]` with 0…255 integers"))?;
    let ch = |i: usize| {
        items
            .get(i)
            .and_then(|x| {
                x.as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .or_else(|| x.as_f64().filter(|&f| f.is_finite() && (0.0..=255.0).contains(&f) && f.fract() == 0.0).map(|f| f as u8))
            })
            .ok_or_else(|| format!("{what} channels must be 0…255 integers"))
    };
    Ok([ch(0)?, ch(1)?, ch(2)?])
}

/// Validate `background` (`"light"`, `"dark"`, `"transparent"`, `[r, g, b]`, or `{top, bottom, middle?}`).
pub(crate) fn parse_background(v: &Value) -> Result<AnimationBackground, String> {
    match v {
        Value::String(s) => match s.as_str() {
            "light" => Ok(AnimationBackground::Light),
            "dark" => Ok(AnimationBackground::Dark),
            "transparent" => Ok(AnimationBackground::Transparent),
            _ => Err("`background` string must be `light`, `dark`, or `transparent`".into()),
        },
        Value::Array(_) => Ok(AnimationBackground::Solid(parse_rgb(v, "`background`")?)),
        Value::Object(o) => {
            for k in o.keys() {
                if k != "top" && k != "bottom" && k != "middle" {
                    return Err(format!("unknown background field `{k}` (it takes top, bottom, middle)"));
                }
            }
            let top = o
                .get("top")
                .ok_or_else(|| "`background.top` is required for a gradient".to_string())
                .and_then(|x| parse_rgb(x, "`background.top`"))?;
            let bottom = o
                .get("bottom")
                .ok_or_else(|| "`background.bottom` is required for a gradient".to_string())
                .and_then(|x| parse_rgb(x, "`background.bottom`"))?;
            let middle = o.get("middle").map(|x| parse_rgb(x, "`background.middle`")).transpose()?;
            Ok(AnimationBackground::Gradient { top, bottom, middle })
        }
        _ => Err("`background` must be `light`, `dark`, `transparent`, `[r, g, b]`, or `{top, bottom, middle?}`".into()),
    }
}

/// Draw a motion as an animation, frame by frame with the headless renderer: a motion study
/// played, one joint driven from `from` to `to`, an exploded view coming apart (and back
/// together with `back`), or a camera orbit/path via `camera_keys`. Written as an animated GIF,
/// an APNG, or a folder of PNG frames. The design is not changed, nor its placements.
#[derive(Debug)]
pub struct ExportAnimationParams {
    /// The `.gif` file, `.apng` file, or the folder for the PNG frames.
    pub path: String,
    /// The frame size, in pixels.
    pub width: u32,
    pub height: u32,
    /// An animated GIF/APNG's frames per second.
    pub fps: f64,
    /// Whether the ground grid and the origin's axes are drawn.
    pub grid: bool,
    pub axes: bool,
    /// Frame backdrop (`"light"`, `"dark"`, `"transparent"`, `[r, g, b]`, or gradient).
    pub background: Option<AnimationBackground>,
    /// What moves.
    pub motion: AnimatedMotion,
    /// The camera fields given, if any.
    pub camera: Option<Map<String, Value>>,
    /// Keyframed camera track across normalized time `0..=1`, if given.
    pub camera_keys: Option<Vec<CameraKeySpec>>,
    /// The frames asked for, if any.
    pub samples: Option<usize>,
}

impl ExportAnimationParams {
    /// The keys the handler reads, in its order and in the cases it reads them.
    fn read(o: &Map<String, Value>) -> Result<ExportAnimationParams, String> {
        let path = o
            .get("path")
            .and_then(Value::as_str)
            .filter(|x| !x.trim().is_empty() && x.len() <= 4096 && !x.chars().any(char::is_control))
            .ok_or("`path` must name a .gif or .apng file, or a folder for PNG frames")?;
        let format = parse_output_path(path)?;
        let (width, height) = (side(o, "width", 800)?, side(o, "height", 500)?);
        let fps = match o.get("fps") {
            None => 20.0,
            Some(v) => v.as_f64().filter(|n| n.is_finite() && (1.0..=50.0).contains(n)).ok_or("`fps` must be 1…50")?,
        };
        let (grid, axes) = (flag(o, "grid", true)?, flag(o, "axes", true)?);
        ladder_fields(o)?;
        let background = o.get("background").map(parse_background).transpose()?;
        if format == OutputFormat::Gif && background == Some(AnimationBackground::Transparent) {
            return Err("transparent background requires a PNG directory or .apng file".into());
        }
        let motion = motion(o)?;
        let (camera, frame) = match o.get("camera") {
            Some(given) => {
                let fields = given.as_object().ok_or("`camera` must be an object, such as ui.camera's reply")?;
                let cam = apply_camera_fields(Camera::default(), fields)?;
                (Some(fields.clone()), fields.contains_key("frame").then_some(cam.frame))
            }
            None => (None, None),
        };
        let camera_keys = o.get("camera_keys").map(|keys| parse_camera_keys(keys, frame)).transpose()?;
        let max = MAX_FRAMES.min(if format == OutputFormat::Gif { MAX_GIF_PIXELS } else { MAX_PNG_PIXELS } / (width as usize * height as usize));
        let samples = match o.get("samples") {
            None => None,
            Some(v) => Some(
                v.as_f64()
                    .filter(|n| n.is_finite() && *n >= 2.0 && *n <= max as f64)
                    .map(|n| n.round() as usize)
                    .ok_or_else(|| format!("`samples` must be 2…{max} for {width} × {height} frames"))?,
            ),
        };
        Ok(ExportAnimationParams { path: path.to_string(), width, height, fps, grid, axes, background, motion, camera, camera_keys, samples })
    }
}

/// `width` or `height`: 16 to 4096 pixels, rounded, or `default` left out.
fn side(o: &Map<String, Value>, key: &str, default: u32) -> Result<u32, String> {
    match o.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && (16.0..=f64::from(MAX_SIDE)).contains(n))
            .map(|n| n.round() as u32)
            .ok_or_else(|| format!("`{key}` must be 16…{MAX_SIDE} pixels")),
    }
}

/// `grid_base_mm` and `grid_factor`, left out for the default millimetre ladder.
fn ladder_fields(o: &Map<String, Value>) -> Result<(), String> {
    if let Some(v) = o.get("grid_base_mm") {
        v.as_f64().filter(|n| n.is_finite() && *n > 0.0).ok_or("`grid_base_mm` must be a positive finite number")?;
    }
    if let Some(v) = o.get("grid_factor") {
        v.as_u64().filter(|n| (2..=10_000).contains(n)).ok_or("`grid_factor` must be 2…10000")?;
    }
    Ok(())
}

/// True or false, or `default` left out.
fn flag(o: &Map<String, Value>, key: &str, default: bool) -> Result<bool, String> {
    match o.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("`{key}` must be true or false")),
    }
}

/// An id (a number) or a name, or `message`.
fn id_or_name(v: &Value, message: &str) -> Result<Value, String> {
    match v {
        Value::Number(_) | Value::String(_) => Ok(v.clone()),
        _ => Err(message.into()),
    }
}

/// What moves, as the handler picks it: an exploded `view` alone, else `study` or `joint`
/// (through `motion_plan` in `cmd/motion.rs`).
fn motion(o: &Map<String, Value>) -> Result<AnimatedMotion, String> {
    let picked = "give a `study`, a `joint` with `from` and `to`, or an exploded `view`";
    match (o.get("view"), o.get("study").or(o.get("joint"))) {
        (Some(_), Some(_)) => Err("give an exploded `view`, a `study` or a `joint`: one of them".into()),
        (Some(view), None) => {
            let back = flag(o, "back", false)?;
            Ok(AnimatedMotion::View { view: id_or_name(view, "`view` must be an id or a name")?, back })
        }
        (None, None) => {
            if o.get("camera_keys").is_none() {
                return Err(picked.into());
            }
            if o.contains_key("back") {
                return Err("`back` goes with an exploded `view`".into());
            }
            Ok(AnimatedMotion::CameraOnly)
        }
        (None, Some(_)) => {
            if o.contains_key("back") {
                return Err("`back` goes with an exploded `view`".into());
            }
            match (o.get("study"), o.get("joint")) {
                (Some(_), Some(_)) => Err("give `study` or `joint`, not both".into()),
                (Some(study), None) => Ok(AnimatedMotion::Study(id_or_name(study, "`study` must be an id or a name")?)),
                (None, Some(joint)) => {
                    let joint = id_or_name(joint, "`joint` must be an id or a name")?;
                    // The handler looks the joint up and reads `index` between the two.
                    let end = |key: &str| match o.get(key) {
                        Some(v) => joint_value(v),
                        None => Err(format!("give `from` and `to`: the joint's values the motion runs between (no `{key}`)")),
                    };
                    let (from, to) = (end("from")?, end("to")?);
                    Ok(AnimatedMotion::Joint { joint, index: o.get("index").cloned(), from, to })
                }
                (None, None) => Err(picked.into()),
            }
        }
    }
}

/// `from` or `to`, as `joints::value` reads it: a number between -1e9 and 1e9, or text (an
/// expression, which the handler evaluates), with its message for anything else.
fn joint_value(v: &Value) -> Result<Value, String> {
    match v {
        Value::Number(n) if n.as_f64().is_some_and(|x| x.is_finite() && x.abs() < 1e9) => Ok(v.clone()),
        Value::String(_) => Ok(v.clone()),
        _ => Err(format!("a joint value {}", crate::params::expr_problem(Some(v)))),
    }
}

/// Read partial cameras the same way in the contract and at export. Omitted fields inherit
/// the base camera, while an explicit null frame restores the up axis.
pub(crate) fn apply_camera_fields(base: Camera, fields: &Map<String, Value>) -> Result<Camera, String> {
    let mut v = serde_json::to_value(base).map_err(|e| e.to_string())?;
    for (k, x) in fields {
        if !CAMERA_FIELDS.contains(&k.as_str()) {
            return Err(format!("unknown camera field `{k}` (it takes {})", CAMERA_FIELDS.join(", ")));
        }
        if let Some(o) = v.as_object_mut() {
            o.insert(k.clone(), x.clone());
        }
    }
    // Camera deserialization tolerates damaged saved frames. Command input must reject them.
    solidcraft_viewport::stated_frame(&v)?;
    let mut cam: Camera = serde_json::from_value(v).map_err(|e| format!("bad camera: {e}"))?;
    if !cam.is_valid() || cam.distance > 1e15 || cam.pitch.abs() > std::f64::consts::FRAC_PI_2 || !(0.0..3.0).contains(&cam.fov) {
        return Err(BAD_CAMERA.into());
    }
    // Straight up or down keeps a heading, as ui.camera does.
    let lim = std::f64::consts::FRAC_PI_2 - 1e-6;
    cam.pitch = cam.pitch.clamp(-lim, lim);
    Ok(cam)
}

/// `camera_keys`: 2..=1000 keyframes with strictly increasing `at` in `0..=1`, optional `easing`,
/// and any subset of [`CAMERA_FIELDS`]. `yaw` is not wrapped so multi-turn orbits work smoothly.
/// Only the contract can lack a base frame (outer None). An explicit null is a known frame
/// choice, just like a custom front. The handler always supplies the resolved base.
pub(crate) fn parse_camera_keys(given: &Value, mut frame: Option<Option<ViewFrame>>) -> Result<Vec<CameraKeySpec>, String> {
    let items = given
        .as_array()
        .filter(|a| (2..=MAX_FRAMES).contains(&a.len()))
        .ok_or_else(|| format!("`camera_keys` must be an array of 2…{MAX_FRAMES} keyframes"))?;
    let mut out = Vec::with_capacity(items.len());
    let mut prev_at: Option<f64> = None;
    for (i, item) in items.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| format!("`camera_keys[{i}]` must be an object"))?;
        let at = obj
            .get("at")
            .and_then(Value::as_f64)
            .filter(|t| t.is_finite() && (0.0..=1.0).contains(t) && prev_at.is_none_or(|p| *t > p))
            .ok_or_else(|| format!("`camera_keys[{i}].at` must be a finite number in 0…1 strictly greater than the previous keyframe"))?;
        prev_at = Some(at);
        let easing = match obj.get("easing") {
            None => CameraEasing::Linear,
            Some(v) => serde_json::from_value::<CameraEasing>(v.clone())
                .map_err(|_| format!("`camera_keys[{i}].easing` must be `linear`, `ease_in`, `ease_out`, `ease_in_out`, or `step`"))?,
        };
        let mut fields = Map::new();
        for (k, v) in obj {
            if k == "at" || k == "easing" {
                continue;
            }
            if !CAMERA_FIELDS.contains(&k.as_str()) {
                return Err(format!("unknown camera_keys[{i}] field `{k}` (it takes at, easing, {})", CAMERA_FIELDS.join(", ")));
            }
            fields.insert(k.clone(), v.clone());
        }
        let key = apply_camera_fields(Camera::default(), &fields)?;
        // Angles interpolate in one frame. Without a design frame, up can still change at a key.
        if fields.contains_key("frame") && *frame.get_or_insert(key.frame) != key.frame {
            return Err(format!("`camera_keys[{i}].frame` must match the base camera's frame"));
        }
        out.push(CameraKeySpec { at, easing, fields });
    }
    Ok(out)
}

impl<'de> Deserialize<'de> for ExportAnimationParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let o = Map::<String, Value>::deserialize(d)?;
        ExportAnimationParams::read(&o).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for ExportAnimationParams {
    fn schema_name() -> Cow<'static, str> {
        "ExportAnimationParams".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        // `index`, `from` and `to` are read only with a `joint`: their shapes are in the `anyOf` below,
        // and the properties only describe them.
        let end_description = |end: &str| {
            format!(
                "With `joint`: the value the motion {end} at, a number (degrees for an angle, mm for a distance, between -1e9 and 1e9) \
                 or an expression such as \"width / 2\" or \"30 deg\". Not read without a joint."
            )
        };
        let index = "With `joint`: which of its values to drive, below its value count. Default: 0. Not read without a joint.";
        let side_schema = |what: &str, default: u32| {
            json_schema!({
                "description": format!("The frames' {what} in pixels, 16…{MAX_SIDE} (rounded). Default: {default}."),
                "type": "number",
                "minimum": 16,
                "maximum": MAX_SIDE,
                "default": default
            })
        };
        let camera_field_props = json_schema!({
            "target": {
                "description": "The point looked at, [x, y, z] in mm.",
                "type": "array",
                "items": {"type": "number"},
                "minItems": 3,
                "maxItems": 3
            },
            "yaw": {"description": "Turn about the up axis. Zero looks from the front of the camera frame.", "type": "number"},
            "pitch": {
                "description": "Elevation of the eye above the ground plane.",
                "type": "number",
                "minimum": -std::f64::consts::FRAC_PI_2,
                "maximum": std::f64::consts::FRAC_PI_2
            },
            "roll": {"description": "Turn about the viewing direction.", "type": "number"},
            "distance": {
                "description": "From the target to the eye, in mm.",
                "type": "number",
                "exclusiveMinimum": 0,
                "maximum": 1e15
            },
            "fov": {
                "description": "Vertical field of view; 0 is orthographic.",
                "type": "number",
                "minimum": 0,
                "exclusiveMaximum": 3
            },
            "up": {"description": "The world's up axis when there is no design frame.", "enum": ["z", "y"]},
            "frame": {
                "description": "The frame for the angles: front and top are perpendicular principal world axes. Null uses the up axis. Omit to inherit.",
                "type": ["object", "null"],
                "properties": {
                    "front": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                    "top": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}
                },
                "required": ["front", "top"]
            }
        });
        let mut camera_key_props = camera_field_props.as_value().as_object().cloned().unwrap_or_default();
        camera_key_props.insert(
            "at".into(),
            serde_json::json!({
                "description": "Normalized position in the clip, 0…1, strictly increasing across keyframes.",
                "type": "number",
                "minimum": 0,
                "maximum": 1
            }),
        );
        camera_key_props.insert(
            "easing".into(),
            serde_json::json!({
                "description": "Easing curve across the segment starting at this keyframe. Default: `linear`.",
                "enum": ["linear", "ease_in", "ease_out", "ease_in_out", "step"],
                "default": "linear"
            }),
        );
        let rgb_schema = json_schema!({
            "type": "array",
            "items": {"type": "integer", "minimum": 0, "maximum": 255},
            "minItems": 3,
            "maxItems": 3
        });
        json_schema!({
            "description": "Draw a motion as an animation, frame by frame with the headless renderer: a motion study played (`study`), \
                one joint driven from `from` to `to` (`joint`), an exploded view coming apart (`view`, and back together with \
                `back`), or a camera path (`camera_keys`). Written as an animated GIF, an APNG, or a folder of PNG frames. The \
                design is not changed, nor its placements.",
            "type": "object",
            "properties": {
                "path": {
                    "description": "A .gif or .apng file, or a folder for the PNG frames (frame-0001.png, frame-0002.png, …), made where \
                        missing; frames of an earlier export there are removed first. Not one .png file. At most 4096 bytes (the \
                        schema counts characters), with no control characters.",
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 4096,
                    "pattern": not_blank_pattern()
                },
                "width": side_schema("width", 800),
                "height": side_schema("height", 500),
                "fps": {
                    "description": "A GIF or APNG's frames per second, 1…50. Both count in hundredths of a second, so the reply's `fps` \
                        is the rate it plays at. Default: 20.",
                    "type": "number",
                    "minimum": 1,
                    "maximum": 50,
                    "default": 20
                },
                "grid": {"description": "Draw the ground grid. Default: true.", "type": "boolean", "default": true},
                "axes": {"description": "Draw the origin's axes. Default: true.", "type": "boolean", "default": true},
                "grid_base_mm": {
                    "description": "The grid ladder's spacing at level 0, in millimetres. Default: 1. A positive finite number.",
                    "type": "number",
                    "exclusiveMinimum": 0,
                    "default": 1
                },
                "grid_factor": {
                    "description": "How many minor spaces make the next coarser grid line, 2…10000. Default: 10.",
                    "type": "integer",
                    "minimum": 2,
                    "maximum": 10000,
                    "default": 10
                },
                "background": {
                    "description": "Frame backdrop: `\"light\"` (default), `\"dark\"`, `\"transparent\"` (PNG folder or `.apng` only), \
                        `[r, g, b]` solid colour (0…255), or `{top, bottom, middle?}` gradient.",
                    "anyOf": [
                        {"enum": ["light", "dark", "transparent"]},
                        rgb_schema,
                        {
                            "type": "object",
                            "properties": {
                                "top": rgb_schema,
                                "bottom": rgb_schema,
                                "middle": rgb_schema
                            },
                            "required": ["top", "bottom"],
                            "additionalProperties": false
                        }
                    ]
                },
                "view": {
                    "description": "An exploded view, by id (a number) or name: the parts coming apart from where they are \
                        assembled. Instead of `study` or `joint`.",
                    "type": ["number", "string"]
                },
                "back": {
                    "description": "With `view`: true comes back together too, exploded at the middle frame of an odd count. \
                        Default: false.",
                    "type": "boolean",
                    "default": false
                },
                "study": {
                    "description": "A motion study, by id (a number) or name, played from start to end. A number is looked up as \
                        an id first, text as a name first. Instead of `view` or `joint`.",
                    "type": ["number", "string"]
                },
                "joint": {
                    "description": "A joint, by id (a number) or name, driven from `from` to `to`; a rigid joint doesn't move. \
                        Instead of `view` or `study`.",
                    "type": ["number", "string"]
                },
                "index": {"description": index},
                "from": {"description": end_description("starts")},
                "to": {"description": end_description("ends")},
                "camera": {
                    "description": "The base camera the frames are drawn from: fields of ui.camera's reply. Fields left out keep the \
                        default view: view.apply's camera, or the home view framing the model (for an exploded view, both \
                        assembled and exploded). Angles in radians.",
                    "type": "object",
                    "properties": camera_field_props,
                    "additionalProperties": false
                },
                "camera_keys": {
                    "description": format!(
                        "Keyframed camera track across the clip (2…{MAX_FRAMES} keyframes with strictly increasing `at` in 0…1). \
                         Can animate alone or alongside `study`, `joint`, or `view`. `yaw` is interpolated without wrapping mod 2π \
                         so full turntable orbits work cleanly. Omitted camera fields fall back to the resolved base camera. Every key must use its frame."
                    ),
                    "type": "array",
                    "minItems": 2,
                    "maxItems": MAX_FRAMES,
                    "items": {
                        "type": "object",
                        "properties": Value::Object(camera_key_props),
                        "required": ["at"],
                        "additionalProperties": false
                    }
                },
                "samples": {
                    "description": format!(
                        "How many frames, 2…{MAX_FRAMES}, with at most 2^30 pixels in all for explicit GIF `samples` and PNG frames \
                         (omitted `samples` on a GIF keeps the 2^26-pixel default cap: 4 at 4096 × 4096). Default: the study's steps + 1, \
                         100 for a joint, 41 for an exploded view (81 with `back`), or 61 for camera-only."
                    ),
                    "type": "number",
                    "minimum": 2,
                    "maximum": MAX_FRAMES
                }
            },
            "required": ["path"],
            "oneOf": [
                {"required": ["view"]},
                {"required": ["study"]},
                {"required": ["joint"]},
                {
                    "allOf": [
                        {"required": ["camera_keys"]},
                        {"not": {"required": ["view"]}},
                        {"not": {"required": ["study"]}},
                        {"not": {"required": ["joint"]}}
                    ]
                }
            ],
            "anyOf": [
                {"not": {"required": ["joint"]}},
                {
                    "properties": {
                        "index": {"type": "integer", "minimum": 0, "default": 0},
                        "from": {"type": ["number", "string"]},
                        "to": {"type": ["number", "string"]}
                    }
                }
            ],
            "dependentRequired": {"back": ["view"], "joint": ["from", "to"]},
            "additionalProperties": false
        })
    }
}

/// What `motion.export_animation` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AnimationExported {
    /// The file or the folder written, as given.
    pub path: String,
    /// `gif` for an animated GIF, `apng` for an animated PNG, `png` for a folder of PNG frames.
    pub format: &'static str,
    /// How many frames were drawn.
    pub frames: usize,
    /// The frame size, in pixels.
    pub width: u32,
    pub height: u32,
    /// A GIF or APNG's frames per second: the rate it plays at, in hundredths of a second. Absent
    /// for a folder of PNG frames.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    /// The bytes written: the GIF or APNG's, or all the PNG frames'.
    pub bytes: usize,
    /// What drew the frames: `cpu` for the CPU rasterizer.
    pub renderer: &'static str,
    /// What frames drawn by the CPU rasterizer lack, and that an exploded view moves no part
    /// that is shown. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(flatten)]
    pub stop: StudyStop,
    /// Where two parts in a contact set touched and stopped the motion, or `null`.
    pub stopped_by_contact: Option<Map<String, Value>>,
    /// The driven joints that can move nothing, each with why, as `motion.play` names them: the
    /// frames show them standing still.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmoved: Vec<UnmovedJoint>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "motion_animation_tests.rs"]
mod tests;
