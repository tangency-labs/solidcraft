//! Canvases (reference images on planes) and decals (images on planar faces).

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::PlaneRef;
use solidcraft_doc::canvas::{Canvas, CanvasAnchor, MAX_CANVAS_BYTES};
use solidcraft_geom::prelude::*;
use solidcraft_render::image_orientation::{header, shown};

use super::CommandSpec;
use crate::params::{bad, bool_, num, str_, vec2};
use crate::schema::canvas::{
    CanvasCalibrateParams, CanvasCalibrated, CanvasDecalParams, CanvasDeleteParams, CanvasDeleted, CanvasEditParams, CanvasEdited, CanvasFrame,
    CanvasFrameSketchParams, CanvasFramed, CanvasInsertParams, CanvasPlaced, CanvasReplaceImageParams, CanvasReplaced, CanvasStraightenParams,
    CanvasStraightened, width_problem,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const INSERT_CONTRACT: TypedContract<CanvasInsertParams> = TypedContract::new();
const DECAL_CONTRACT: TypedContract<CanvasDecalParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<CanvasEditParams> = TypedContract::new();
const REPLACE_IMAGE_CONTRACT: TypedContract<CanvasReplaceImageParams> = TypedContract::new();
const CALIBRATE_CONTRACT: TypedContract<CanvasCalibrateParams> = TypedContract::new();
const STRAIGHTEN_CONTRACT: TypedContract<CanvasStraightenParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<CanvasDeleteParams> = TypedContract::new();
const FRAME_SKETCH_CONTRACT: TypedContract<CanvasFrameSketchParams> = TypedContract::new();

/// A canvas command's reply, built from its schema's type so the two can't drift apart.
pub(super) fn canvas_reply(cmd: &str, r: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("canvas.insert", "Canvas", crate::checked!("canvas.insert", add_canvas)).begins_edit()
        .at("SKETCH", "INSERT")
        .icon("canvas")
        .contract(&INSERT_CONTRACT)
        .output(output_schema_for::<CanvasPlaced>)
        .params("path: a PNG, JPEG or SVG file (an SVG is drawn into a PNG); resolution?: pixels (an SVG's longest side, default 1024, at most 4096); plane?: XY|XZ|YZ|{face: [x,y,z]}|… (default XY); center?: [x,y] on the plane, or at?: [x,y,z]; width?: mm (default 100); angle?: deg; opacity?: 0…1 (default 0.5); flip?; name?; frame?: true ties the image to a construction rectangle around it (in the sketch being edited, which it must lie on, else in a new sketch), as canvas.frame_sketch does; \"auto\" frames it in the sketch being edited only when it lies on its plane"),
    CommandSpec::new("canvas.decal", "Decal", crate::checked!("canvas.decal", add_decal)).begins_edit()
        .at("SKETCH", "INSERT")
        .icon("decal")
        .contract(&DECAL_CONTRACT)
        .output(output_schema_for::<CanvasPlaced>)
        .params("path: a PNG, JPEG or SVG file; resolution?: pixels (an SVG's longest side, default 1024); face: [x,y,z] on a planar face (the image is centred there), or the picked face as sketch.create's plane takes it ({face, body, index, path?}); width?: mm; angle?: deg; opacity?: (default 1); frame?: true ties the image to a construction rectangle around it, as canvas.frame_sketch does; \"auto\" only in the sketch being edited, when the face is on its plane. A decal is part of the model's look: URDF export writes it as a textured visual of its component's link"),
    CommandSpec::new("canvas.edit", "Edit Canvas", crate::checked!("canvas.edit", edit_canvas))
        .at("SKETCH", "INSERT")
        .icon("canvas")
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<CanvasEdited>)
        .params("canvas: id or name; center?, width?, height?: mm | null (null resets to the image's aspect), angle?: deg, opacity?, flip?, visible?, name?, locked? (a locked canvas refuses center, width, height, angle, flip, Calibrate and Delete); anchor?: {sketch: id, bottom_left, bottom_right: point ids, top_left?: point id} | null (the sketch points the image's corners follow; without top_left the height follows the image; an anchored canvas refuses center, width, height, angle, Calibrate and Straighten)"),
    CommandSpec::new("canvas.replace_image", "Replace Canvas Image", crate::checked!("canvas.replace_image", replace_image))
        .doc_only()
        .icon("canvas")
        .contract(&REPLACE_IMAGE_CONTRACT)
        .output(output_schema_for::<CanvasReplaced>)
        .params("canvas: id or name; path?: a PNG, JPEG or SVG file; resolution?: pixels (an SVG's longest side, default 1024, at most 4096); preserve_dimensions?: bool (default true: keep current physical width and height on the plane; false lets height follow the new image's aspect); transient?: bool (default false: true updates only the live runtime render texture without marking the design dirty, pushing an undo step or rebuilding the timeline and Browser tree); reset?: bool (default false: true drops any active transient replacement and returns to the canvas's saved image; cannot be combined with path)"),
    CommandSpec::new("canvas.frame_sketch", "Frame Sketch", crate::checked!("canvas.frame_sketch", frame_sketch))
        .begins_edit()
        .icon("canvas")
        .contract(&FRAME_SKETCH_CONTRACT)
        .output(output_schema_for::<CanvasFramed>)
        .params("canvas: id or name; name?: the new sketch's name. Draws a construction rectangle exactly around the image, in the sketch being edited (the image must lie on its plane) or else in a new sketch on the canvas's plane, and anchors the image's corners to it: dimension and constrain that rectangle to place and size the image → sketch, bottom_left, bottom_right, top_left (point ids)"),
    CommandSpec::new("canvas.calibrate", "Calibrate Canvas", crate::checked!("canvas.calibrate", calibrate))
        .icon("measure")
        .contract(&CALIBRATE_CONTRACT)
        .output(output_schema_for::<CanvasCalibrated>)
        .params("canvas: id or name; a, b: two points on the canvas plane [x,y]; distance: their true distance (mm): scales the image about a"),
    CommandSpec::new("canvas.straighten", "Straighten Canvas", crate::checked!("canvas.straighten", straighten))
        .icon("canvas")
        .contract(&STRAIGHTEN_CONTRACT)
        .output(output_schema_for::<CanvasStraightened>)
        .params("canvas: id or name; a, b: two points on the canvas plane [x,y] along a line of the image; angle?: deg, the direction that line should have (0 horizontal, the default; 90 vertical): turns the image about a, the shorter way"),
    CommandSpec::new("canvas.delete", "Delete Canvas", crate::checked!("canvas.delete", delete_canvas))
        .icon("delete")
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<CanvasDeleted>)
        .params("canvas: id or name"),
];

/// The image file `path` names. An image is never taken as text in the parameters: a caller
/// with the bytes in hand writes them to a file and gives its path.
fn image_bytes(p: &Value, cmd: &str) -> Result<Vec<u8>> {
    if p.get("data").is_some() {
        return Err(bad(cmd, "`data` is not taken: give the image file as `path`"));
    }
    let path = str_(p, "path").filter(|x| !x.trim().is_empty() && x.len() < 4096).ok_or_else(|| bad(cmd, "give the image file as `path`"))?;
    let b = solidcraft_io::vfs::read(path, MAX_CANVAS_BYTES).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData && e.to_string() == "file too large" {
            EngineError::Other(format!("{path}: {}", too_large(solidcraft_io::vfs::len(path).ok())))
        } else {
            EngineError::Other(format!("{path}: {e}"))
        }
    })?;
    if b.len() > MAX_CANVAS_BYTES {
        return Err(bad(cmd, too_large(Some(b.len() as u64))));
    }
    Ok(b)
}

/// The refusal of an image over [`MAX_CANVAS_BYTES`]: its size when known, the limit, and what to
/// do about it (#17922).
fn too_large(size: Option<u64>) -> String {
    let megabytes = |bytes: u64| format!("{:.1} MB", bytes as f64 / f64::from(1u32 << 20));
    let limit = megabytes(MAX_CANVAS_BYTES as u64);
    let seen = size.map_or_else(String::new, |s| format!("{}; ", megabytes(s)));
    format!(
        "the image is too large ({seen}the limit for a canvas or decal image is {limit}). Use a smaller or more compressed image, for example by exporting the photo at a lower quality or resolution"
    )
}

fn make(s: &mut Session, p: &Value, cmd: &str, decal: bool) -> Result<Value> {
    let bytes = image_bytes(p, cmd)?;
    place(s, p, cmd, decal, bytes)
}

/// Places the image `bytes` as `canvas.insert` (or, `decal`, `canvas.decal`) places a file, with
/// the rest of `p`: for the app's own images (a board's printed look), which never pass through
/// text.
pub(crate) fn place(s: &mut Session, p: &Value, cmd: &str, decal: bool, mut bytes: Vec<u8>) -> Result<Value> {
    if bytes.len() > MAX_CANVAS_BYTES {
        return Err(bad(cmd, "the image is too large"));
    }
    if super::canvas_svg::is_svg(&bytes) {
        let side = match p.get("resolution") {
            None | Some(Value::Null) => super::canvas_svg::DEFAULT_SIDE,
            Some(_) => num(p, "resolution")
                .filter(|r| (1.0..=f64::from(super::canvas_svg::MAX_SIDE)).contains(r))
                .map(|r| r.round() as u32)
                .ok_or_else(|| bad(cmd, format!("`resolution` must be a number of pixels from 1 to {}", super::canvas_svg::MAX_SIDE)))?,
        };
        bytes = super::canvas_svg::rasterize(&bytes, side).map_err(|e| bad(cmd, e))?;
    }
    let file = header(&bytes).ok_or_else(|| bad(cmd, "only PNG, JPEG and SVG images can be inserted"))?;
    let mut plane = super::sketch::plane_ref_numbers(s, p, cmd)?;
    let base = match &plane {
        PlaneRef::Offset { base, .. } => base.as_ref(),
        base => base,
    };
    if !decal && matches!(base, PlaneRef::Origin { name } if Plane::named(name) == Some(Plane::XZ)) {
        // The sketch's XZ frame points down and away from Front view. Save the canvas's
        // upright frame at insertion, leaving existing canvases and explicit frames alone.
        // Flip the whole reference so an offset still moves along the original normal.
        plane = PlaneRef::Flipped { base: Box::new(plane), about_y: false };
    }
    let vals = s.doc.evaluation_values();
    let pl = s.doc.resolve_plane_in(&vals, &plane, 0, s.active_component, Some(&s.model.state()))?;
    // A decal (or canvas on a picked face) sits where the face was picked; `plane.face` stays in
    // world coordinates for face capture, whereas `at` is already in the active component's frame.
    let at = p
        .get("at")
        .and_then(crate::params::vec3)
        .or_else(|| {
            let world = p.get("plane").and_then(|v| v.get("face")).and_then(crate::params::vec3)?;
            let frame = s.active_component_frame();
            if solidcraft_doc::is_identity(&frame) {
                Some(world)
            } else {
                solidcraft_doc::mat_inverse(&frame).map(|inv| solidcraft_doc::apply_point(&inv, world))
            }
        })
        .map(|q| pl.to_local(q));
    let center = p.get("center").and_then(vec2).or(at).unwrap_or(Vec2::ZERO);
    // A number of 1e9 or more is no `num`: it is out of range, not left out.
    let width = num(p, "width").or_else(|| p.get("width").and_then(Value::as_f64)).unwrap_or(100.0);
    if !(width > 1e-6 && width < 1e7) {
        return Err(bad(cmd, format!("`width` {}", width_problem(width))));
    }
    let opacity = num(p, "opacity").unwrap_or(if decal { 1.0 } else { 0.5 }).clamp(0.0, 1.0);
    // `"auto"`: framed in the sketch being edited only when the image lies on its plane, as the
    // image tools place it; otherwise a free image.
    let (framed, auto) = match p.get("frame") {
        None | Some(Value::Null) => (false, false),
        Some(Value::String(v)) if v == "auto" => (true, true),
        Some(v) => (v.as_bool().ok_or_else(|| bad(cmd, "`frame` must be true, false or \"auto\""))?, false),
    };
    // It belongs to the active component (its plane is in that frame) and moves with it.
    let component = s.active_component;
    let doc = s.doc_mut();
    let id = doc.new_object_id()?;
    let base = if decal { "Decal" } else { "Canvas" };
    let name = str_(p, "name").map(str::to_string).unwrap_or_else(|| {
        let names: std::collections::BTreeSet<_> = doc.canvases.iter().map(|c| c.name.as_str()).collect();
        let number = (1..=doc.canvases.len().saturating_add(1)).find(|n| !names.contains(format!("{base}{n}").as_str())).unwrap_or(1);
        format!("{base}{number}")
    });
    doc.canvases.push(Canvas {
        id,
        name: name.clone(),
        format: file.format.into(),
        data: bytes.into(),
        pixels: file.stored,
        // A photo stored on its side shows upright, as every viewer shows it (#19112).
        orientation: file.orientation,
        plane,
        center,
        width,
        height: None,
        angle: num(p, "angle").unwrap_or(0.0).to_radians(),
        opacity,
        flip: bool_(p, "flip").unwrap_or(false),
        visible: true,
        locked: false,
        component,
        anchor: None,
    });
    // A frame that cannot be drawn fails the command, and the engine puts the design back as it
    // was: no image is left behind unframed.
    let frame = if framed {
        let i = s.doc.canvases.iter().position(|c| c.id == id).ok_or_else(|| bad(cmd, "canvas"))?;
        let on_open = || -> Result<bool> {
            let c = s.doc.canvases.get(i).ok_or_else(|| bad(cmd, "canvas"))?;
            Ok(match super::sketch_store::active(s) {
                Some(open) => corners_in_sketch(s, c, open, cmd)?.is_some(),
                None => false,
            })
        };
        if !auto || on_open()? { Some(frame_canvas(s, i, None, cmd)?) } else { None }
    } else {
        None
    };
    let pixels = shown(file.stored, file.orientation);
    canvas_reply(cmd, CanvasPlaced { canvas: id, name, pixels, frame, param_warnings: Vec::new() })
}

fn add_canvas(s: &mut Session, p: &Value) -> Result<Value> {
    make(s, p, "canvas.insert", false)
}

fn add_decal(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.decal";
    let face = p.get("face").cloned().ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on a planar face"))?;
    // A picked face as `sketch.create` takes it ({face, body, index, path?}) is used as it is.
    let plane = if face.get("face").is_some() { face } else { json!({"face": face}) };
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        o.insert("plane".into(), plane);
    }
    make(s, &q, cmd, true)
}

/// The index of the canvas `key` (an id or a name) stands for, `None` when there is none.
pub(super) fn index_of(s: &Session, key: &Value, cmd: &str) -> Result<Option<usize>> {
    crate::params::item_index(cmd, "canvas", key, s.doc.canvases.iter().map(|c| (c.id, c.name.as_str())))
}

/// The index of the canvas a command's `canvas` stands for.
fn find(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let (key, text) = match p.get("canvas") {
        Some(v @ Value::Number(n)) => (v, n.to_string()),
        Some(v @ Value::String(x)) => (v, x.clone()),
        _ => return Err(bad(cmd, "`canvas` must be an id or a name")),
    };
    index_of(s, key, cmd)?.ok_or_else(|| bad(cmd, format!("no canvas `{text}`")))
}

/// A locked canvas (#12310) keeps its place and is not deleted: the refusal names it.
fn refuse_locked(s: &Session, i: usize, cmd: &str) -> Result<()> {
    match s.doc.canvases.get(i) {
        Some(c) if c.locked => Err(bad(cmd, locked_reason(c))),
        _ => Ok(()),
    }
}

/// Why a locked canvas is left as it is.
pub(crate) fn locked_reason(c: &Canvas) -> String {
    format!("{} is locked; unlock it first", c.name)
}

/// An anchored canvas's sketch places and sizes it: the refusal of a change that would.
fn refuse_anchored(s: &Session, i: usize, cmd: &str) -> Result<()> {
    match s.doc.canvases.get(i) {
        Some(c) if c.anchor.is_some() => Err(bad(cmd, format!("{} follows points of a sketch: change that sketch, or clear `anchor` first", c.name))),
        _ => Ok(()),
    }
}

/// `anchor` as `canvas.edit` takes it: left out (`None`), `null` to clear it, or the sketch and
/// its point ids.
fn anchor_param(p: &Value, cmd: &str) -> Result<Option<Option<CanvasAnchor>>> {
    let v = match p.get("anchor") {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(v) => v,
    };
    let sketch = v.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`anchor.sketch` must be a sketch's id"))?;
    let id = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty() && x.len() <= 256)
            .map(str::to_string)
            .ok_or_else(|| bad(cmd, format!("`anchor.{k}` must be a point id in that sketch")))
    };
    let top_left = match v.get("top_left") {
        None | Some(Value::Null) => None,
        Some(_) => Some(id("top_left")?),
    };
    Ok(Some(Some(CanvasAnchor { sketch, bottom_left: id("bottom_left")?, bottom_right: id("bottom_right")?, top_left })))
}

fn edit_canvas(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.edit";
    let i = find(s, p, cmd)?;
    let width = num(p, "width").or_else(|| p.get("width").and_then(Value::as_f64));
    if let Some(w) = width.filter(|w| !(*w > 1e-6 && *w < 1e7)) {
        return Err(bad(cmd, format!("`width` {}", width_problem(w))));
    }
    let height = match p.get("height") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(_) => {
            let h = num(p, "height");
            if h.is_some_and(|h| !(h > 1e-6 && h < 1e7)) {
                return Err(bad(cmd, "`height` must be positive"));
            }
            h.map(Some)
        }
    };
    let anchor = anchor_param(p, cmd)?;
    // Unlocking in the same call lets the other changes through.
    let moves = ["center", "width", "angle", "flip"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) || height.is_some();
    if (moves || anchor.is_some()) && bool_(p, "locked") != Some(false) {
        refuse_locked(s, i, cmd)?;
    }
    // Clearing the anchor in the same call lets its own placement through.
    let places = ["center", "width", "angle"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) || height.is_some();
    if places && anchor != Some(None) {
        if anchor.is_some() {
            return Err(bad(cmd, "give either `anchor` or `center`, `width` and `angle`: the anchor's sketch places the image"));
        }
        refuse_anchored(s, i, cmd)?;
    }
    if let Some(Some(a)) = &anchor {
        let c = s.doc.canvases.get(i).ok_or_else(|| bad(cmd, "canvas"))?;
        let state = s.model.state();
        s.doc.canvas_anchor_corners(c, a, &state).map_err(|e| bad(cmd, e.to_string()))?;
    }
    let canvas_id = {
        let c = s.doc_mut().canvases.get_mut(i).ok_or_else(|| bad(cmd, "canvas"))?;
        if let Some(l) = bool_(p, "locked") {
            c.locked = l;
        }
        if let Some(a) = anchor {
            // An anchored image takes its shape from its sketch's points: a stretch set before
            // goes, so it neither shapes the image where the frame does not (an inserted part's
            // image) nor comes back when the anchor is cleared.
            if a.is_some() {
                c.height = None;
            }
            c.anchor = a;
        }
        if let Some(v) = p.get("center").and_then(vec2) {
            c.center = v;
        }
        if let Some(w) = width {
            c.width = w;
        }
        if let Some(h) = height {
            c.height = h;
        }
        if let Some(a) = num(p, "angle") {
            c.angle = a.to_radians();
        }
        if let Some(o) = num(p, "opacity") {
            c.opacity = o.clamp(0.0, 1.0);
        }
        if let Some(f) = bool_(p, "flip") {
            c.flip = f;
        }
        if let Some(v) = bool_(p, "visible") {
            c.visible = v;
        }
        if let Some(n) = str_(p, "name").filter(|n| !n.trim().is_empty()) {
            c.name = n.to_string();
        }
        c.id
    };
    if let Some(ov) = s.canvas_overrides.get_mut(&canvas_id) {
        if s.doc.canvases.get(i).is_some_and(|c| c.anchor.is_some()) {
            ov.height = None;
        } else if let Some(h) = height {
            ov.height = h;
        }
    }
    canvas_reply(cmd, CanvasEdited { canvas: canvas_id, param_warnings: Vec::new() })
}

fn replace_image(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.replace_image";
    let i = find(s, p, cmd)?;
    let preserve_dimensions = match p.get("preserve_dimensions") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`preserve_dimensions` must be true or false"))?,
    };
    let transient = match p.get("transient") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`transient` must be true or false"))?,
    };
    let reset = match p.get("reset") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`reset` must be true or false"))?,
    };
    let resolution = match p.get("resolution") {
        None | Some(Value::Null) => super::canvas_svg::DEFAULT_SIDE,
        Some(v) => {
            if !v.is_number() {
                return Err(bad(cmd, "`resolution` must be a number"));
            }
            num(p, "resolution")
                .filter(|r| (1.0..=f64::from(super::canvas_svg::MAX_SIDE)).contains(r))
                .map(|r| r.round() as u32)
                .ok_or_else(|| bad(cmd, format!("`resolution` must be a number of pixels from 1 to {}", super::canvas_svg::MAX_SIDE)))?
        }
    };
    refuse_locked(s, i, cmd)?;
    if reset {
        if p.get("path").is_some_and(|v| !v.is_null()) || p.get("data").is_some() {
            return Err(bad(cmd, "give either `path` or `reset: true`, not both"));
        }
        let (id, name, saved_shown, prev_shown) = {
            let c = s.doc.canvases.get(i).ok_or_else(|| bad(cmd, "canvas"))?;
            let saved = c.shown_pixels();
            let prev = s.canvas_override(c.id).map_or(saved, crate::TransientCanvasImage::shown_pixels);
            (c.id, c.name.clone(), saved, prev)
        };
        let reused_gpu_texture = prev_shown == saved_shown && saved_shown[0] > 0 && saved_shown[1] > 0;
        s.canvas_overrides.remove(&id);
        return canvas_reply(
            cmd,
            CanvasReplaced { canvas: id, name, width_px: saved_shown[0], height_px: saved_shown[1], reused_gpu_texture, param_warnings: Vec::new() },
        );
    }
    let mut bytes = image_bytes(p, cmd)?;
    if super::canvas_svg::is_svg(&bytes) {
        bytes = super::canvas_svg::rasterize(&bytes, resolution).map_err(|e| bad(cmd, e))?;
        if bytes.len() > MAX_CANVAS_BYTES {
            return Err(bad(cmd, too_large(Some(bytes.len() as u64))));
        }
    }
    let file = header(&bytes).ok_or_else(|| bad(cmd, "only PNG, JPEG and SVG images can be inserted"))?;
    let new_shown = shown(file.stored, file.orientation);
    let (id, name, width, prev_shown, old_height, anchored, two_point_anchored) = {
        let c = s.doc.canvases.get(i).ok_or_else(|| bad(cmd, "canvas"))?;
        let displayed = s.displayed_canvas(c);
        (
            c.id,
            c.name.clone(),
            c.width,
            displayed.shown_pixels(),
            displayed.height(),
            c.anchor.is_some(),
            c.anchor.as_ref().is_some_and(|a| a.top_left.is_none()),
        )
    };
    if two_point_anchored && preserve_dimensions {
        let same_aspect = prev_shown[0] > 0
            && prev_shown[1] > 0
            && new_shown[0] > 0
            && new_shown[1] > 0
            && u64::from(prev_shown[0]) * u64::from(new_shown[1]) == u64::from(prev_shown[1]) * u64::from(new_shown[0]);
        if !same_aspect {
            return Err(bad(
                cmd,
                format!(
                    "{name} follows two sketch points, so its height comes from the image's aspect ratio ({}:{}) and cannot keep its previous height with a {}:{} image; pass `preserve_dimensions: false` to let its height follow the new image, or anchor `top_left` too",
                    prev_shown[0], prev_shown[1], new_shown[0], new_shown[1],
                ),
            ));
        }
    }
    let natural_height = if new_shown[0] == 0 { width } else { width * f64::from(new_shown[1]) / f64::from(new_shown[0]) };
    let next_height = if anchored || !preserve_dimensions {
        None
    } else if (natural_height - old_height).abs() > 1e-9 {
        Some(old_height)
    } else {
        None
    };
    let reused_gpu_texture = prev_shown == new_shown && new_shown[0] > 0 && new_shown[1] > 0;
    if transient {
        s.canvas_overrides.insert(
            id,
            crate::TransientCanvasImage {
                format: file.format.into(),
                data: bytes.into(),
                pixels: file.stored,
                orientation: file.orientation,
                height: next_height,
            },
        );
    } else {
        let c = s.doc_mut().canvases.get_mut(i).ok_or_else(|| bad(cmd, "canvas"))?;
        c.format = file.format.into();
        c.data = bytes.into();
        c.pixels = file.stored;
        c.orientation = file.orientation;
        c.height = next_height;
        s.canvas_overrides.remove(&id);
    }
    canvas_reply(
        cmd,
        CanvasReplaced { canvas: id, name, width_px: new_shown[0], height_px: new_shown[1], reused_gpu_texture, param_warnings: Vec::new() },
    )
}

fn calibrate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.calibrate";
    let i = find(s, p, cmd)?;
    let (a, b) = (p.get("a").and_then(vec2), p.get("b").and_then(vec2));
    let (Some(a), Some(b)) = (a, b) else { return Err(bad(cmd, "`a` and `b` must be points [x,y]")) };
    if !a.x.is_finite() || !a.y.is_finite() || !b.x.is_finite() || !b.y.is_finite() {
        return Err(bad(cmd, "`a` and `b` must contain finite coordinates"));
    }
    let d = num(p, "distance").filter(|d| d.is_finite() && *d > 1e-9).ok_or_else(|| bad(cmd, "`distance` must be positive"))?;
    let now = a.dist(b);
    if !now.is_finite() || now < 1e-9 {
        return Err(bad(cmd, "the points must differ"));
    }
    let k = d / now;
    refuse_locked(s, i, cmd)?;
    refuse_anchored(s, i, cmd)?;
    let old = s.doc.canvases.get(i).ok_or_else(|| bad(cmd, "canvas"))?;
    let canvas_id = old.id;
    let width = old.width * k;
    let height = old.height.map(|h| h * k);
    let override_height = s.canvas_override(canvas_id).and_then(|ov| ov.height).map(|h| h * k);
    let center = a + (old.center - a) * k;
    if !(width > 1e-6 && width < 1e7 && width.is_finite() && center.x.is_finite() && center.y.is_finite())
        || height.is_some_and(|h| !(h > 1e-6 && h < 1e7 && h.is_finite()))
        || override_height.is_some_and(|h| !(h > 1e-6 && h < 1e7 && h.is_finite()))
    {
        return Err(bad(cmd, "the calibrated canvas size is outside the supported range"));
    }
    let width_out = {
        let c = s.doc_mut().canvases.get_mut(i).ok_or_else(|| bad(cmd, "canvas"))?;
        c.width = width;
        c.height = height;
        c.center = center;
        c.width
    };
    if let Some(ov) = s.canvas_overrides.get_mut(&canvas_id) {
        ov.height = override_height;
    }
    canvas_reply(cmd, CanvasCalibrated { canvas: canvas_id, width: width_out, param_warnings: Vec::new() })
}

/// The turn, in radians, that brings a line in direction `now` to direction `target` (both in
/// radians), the shorter way: a line has no arrow, so the turn is in (-90°, 90°].
pub fn straighten_turn(now: f64, target: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI};
    let d = (target - now).rem_euclid(PI);
    if d > FRAC_PI_2 { d - PI } else { d }
}

/// An angle in radians brought into (-180°, 180°].
fn wrap_angle(a: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    let w = a.rem_euclid(TAU);
    if w > PI { w - TAU } else { w }
}

fn straighten(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.straighten";
    let i = find(s, p, cmd)?;
    refuse_locked(s, i, cmd)?;
    refuse_anchored(s, i, cmd)?;
    let (a, b) = (p.get("a").and_then(vec2), p.get("b").and_then(vec2));
    let (Some(a), Some(b)) = (a, b) else { return Err(bad(cmd, "`a` and `b` must be points [x,y]")) };
    let target = match p.get("angle") {
        None | Some(Value::Null) => 0.0,
        Some(v) => v.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, "`angle` must be a number of degrees"))?,
    };
    if a.dist(b) < 1e-9 {
        return Err(bad(cmd, "the points must differ"));
    }
    let line = b - a;
    let turn = straighten_turn(line.y.det_atan2(line.x), target.to_radians());
    let c = s.doc_mut().canvases.get_mut(i).ok_or_else(|| bad(cmd, "canvas"))?;
    // The whole image turns about `a`: its angle and its centre.
    let (sn, cs) = turn.det_sin_cos();
    let r = c.center - a;
    c.center = a + Vec2::new(r.x * cs - r.y * sn, r.x * sn + r.y * cs);
    c.angle = wrap_angle(c.angle + turn);
    canvas_reply(cmd, CanvasStraightened { canvas: c.id, angle: c.angle.to_degrees(), turned: turn.to_degrees(), param_warnings: Vec::new() })
}

fn delete_canvas(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.delete";
    let i = find(s, p, cmd)?;
    refuse_locked(s, i, cmd)?;
    let c = s.doc_mut().canvases.remove(i);
    s.canvas_overrides.remove(&c.id);
    canvas_reply(cmd, CanvasDeleted { deleted: c.id, param_warnings: Vec::new() })
}

fn frame_sketch(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.frame_sketch";
    let i = find(s, p, cmd)?;
    let f = frame_canvas(s, i, str_(p, "name"), cmd)?;
    let canvas = s.doc.canvases.get(i).map(|c| c.id).ok_or_else(|| bad(cmd, "canvas"))?;
    canvas_reply(
        cmd,
        CanvasFramed {
            canvas,
            sketch: f.sketch,
            name: f.name,
            bottom_left: f.bottom_left,
            bottom_right: f.bottom_right,
            top_left: f.top_left,
            param_warnings: Vec::new(),
        },
    )
}

/// A construction rectangle exactly around canvas `i`'s image, and the canvas anchored to its
/// bottom-left, bottom-right and top-left corners: the sketch's dimensions and constraints then
/// place, turn and size the image. The rectangle goes into the sketch being edited, so it can be
/// tied to that sketch's own geometry; with none, into a new sketch on the canvas's plane, named
/// `name` (default `<canvas> frame`).
fn frame_canvas(s: &mut Session, i: usize, name: Option<&str>, cmd: &str) -> Result<CanvasFrame> {
    refuse_locked(s, i, cmd)?;
    let c = s.doc.canvases.get(i).cloned().ok_or_else(|| bad(cmd, "canvas"))?;
    if c.anchor.is_some() {
        return Err(bad(cmd, format!("{} already follows a sketch; clear its `anchor` with canvas.edit first", c.name)));
    }
    // The sketch is in the active component, as the canvas's plane is.
    if c.component != s.active_component {
        return Err(bad(cmd, format!("{} belongs to another component: activate that component first", c.name)));
    }
    let finish = super::find_command("sketch.finish").ok_or_else(|| bad(cmd, "sketch.finish"))?.run;
    let rectangle = super::find_command("sketch.rectangle.three_point").ok_or_else(|| bad(cmd, "sketch.rectangle.three_point"))?.run;
    let (sketch, name, [bl, br, tl], made) = match super::sketch_store::active(s) {
        Some(open) => {
            let corners = frame_in_sketch(s, &c, open, cmd)?;
            let name = s.doc.feature(open).map(|f| f.name.clone()).unwrap_or_default();
            // Placed inside a closed outline of four lines in the sketch (a rectangle drawn there,
            // or a face's edges projected into it): the image fills that outline, its corners tied
            // to the outline's corners, rather than getting a rectangle of its own.
            if let Some((bottom_left, bottom_right, top_left)) = fill_outline(s, open, corners) {
                let anchor = CanvasAnchor {
                    sketch: open,
                    bottom_left: bottom_left.clone(),
                    bottom_right: bottom_right.clone(),
                    top_left: Some(top_left.clone()),
                };
                s.doc_mut().canvases.get_mut(i).ok_or_else(|| bad(cmd, "canvas"))?.anchor = Some(anchor);
                return Ok(CanvasFrame { sketch: open, name, bottom_left, bottom_right, top_left });
            }
            (open, name, corners, false)
        }
        None => {
            // The frame unmirrored: a mirrored image's bottom-left corner is the frame's bottom-right.
            let k = c.corners();
            let corners = if c.flip { [k[1], k[0], k[2]] } else { [k[0], k[1], k[3]] };
            let name =
                name.filter(|n| !n.trim().is_empty()).map(str::to_string).unwrap_or_else(|| s.doc.free_sketch_name(&format!("{} frame", c.name)));
            let made = super::sketch::create_sketch_with_plane(s, &json!({ "name": name }), c.plane.clone(), None)?;
            let sketch = made.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "could not start a sketch on the canvas"))?;
            (sketch, name, corners, true)
        }
    };
    // Its own points: a corner landing on a point of the sketch is tied to it only when asked.
    let drawn = rectangle(s, &json!({"p0": [bl.x, bl.y], "p1": [br.x, br.y], "p2": [tl.x, tl.y], "construction": true, "connect": false}));
    let drawn = match drawn {
        Ok(v) => v,
        Err(e) => {
            if made {
                let _ = finish(s, &json!({}));
            }
            return Err(e);
        }
    };
    if made {
        finish(s, &json!({}))?;
    }
    // Its sides run bottom-left to bottom-right, …, top-left to bottom-left.
    let side = |k: usize| drawn.get("curves").and_then(|c| c.get(k)).and_then(Value::as_str).map(str::to_string);
    let corners = (|| {
        let sk = super::sketch_store::read(&s.doc, sketch).ok()?;
        let line = |id: &str| match sk.curves.iter().find(|c| c.id == id).map(|c| &c.kind) {
            Some(solidcraft_sketch::CurveKind::Line { a, b }) => Some((*a, *b)),
            _ => None,
        };
        let ((b0, b1), (t0, _)) = (line(&side(0)?)?, line(&side(3)?)?);
        let id = |i: usize| sk.points.get(i).map(|p| p.id.clone());
        Some((id(b0)?, id(b1)?, id(t0)?))
    })();
    let (bottom_left, bottom_right, top_left) = corners.ok_or_else(|| bad(cmd, "could not read the corners of the frame drawn"))?;
    let anchor = CanvasAnchor { sketch, bottom_left: bottom_left.clone(), bottom_right: bottom_right.clone(), top_left: Some(top_left.clone()) };
    let canvas = s.doc_mut().canvases.get_mut(i).ok_or_else(|| bad(cmd, "canvas"))?;
    canvas.anchor = Some(anchor);
    Ok(CanvasFrame { sketch, name, bottom_left, bottom_right, top_left })
}

/// The smallest closed outline of four lines in sketch `sketch` that holds the centre of an image
/// whose frame has corners `bl`, `br`, `tl` (sketch coordinates), as the ids of the outline's
/// points to tie the image's bottom-left, bottom-right and top-left corners to: the outline's
/// corner nearest the image's bottom-left, its neighbour along the image's bottom edge, and its
/// other neighbour. Line ends at one place count as one corner, so a face's projected edges with
/// points of their own close an outline too. `None` when no convex outline of four lines holds the
/// centre.
fn fill_outline(s: &Session, sketch: u64, [bl, br, tl]: [Vec2; 3]) -> Option<(String, String, String)> {
    const MOST_LINES: usize = 2000;
    let state = s.model.state();
    let solved = state.sketch(sketch)?;
    let sk = &solved.sketch;
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let centre = Vec2::new((br.x + tl.x) / 2.0, (br.y + tl.y) / 2.0);
    let tolerance = 1e-6 * dist(bl, br).max(dist(bl, tl)).max(1.0);
    let lines = sk.curves.iter().take(MOST_LINES).filter_map(|curve| {
        let solidcraft_sketch::CurveKind::Line { a, b } = curve.kind else { return None };
        Some([(sk.point(a)?, a), (sk.point(b)?, b)])
    });
    let (corners, edges) = weld(lines, tolerance);
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); corners.len()];
    for &(a, b) in &edges {
        next.get_mut(a)?.push(b);
        next.get_mut(b)?.push(a);
    }
    let place = |k: usize| corners.get(k).map(|(at, _)| *at);
    // Every cycle c0-c1-c2-c3 of four lines that is convex and holds the centre; the smallest wins.
    let mut best: Option<([usize; 4], f64)> = None;
    for (c0, around) in next.iter().enumerate() {
        for (j, &c1) in around.iter().enumerate() {
            for &c3 in around.iter().skip(j + 1) {
                for &c2 in next.get(c1)?.iter().filter(|&&c2| c2 != c0 && c2 != c3) {
                    if !next.get(c3)?.contains(&c2) || c2 == c1 {
                        continue;
                    }
                    let q = [place(c0)?, place(c1)?, place(c2)?, place(c3)?];
                    let turns: [f64; 4] = std::array::from_fn(|k| cross(q[k], q[(k + 1) % 4], q[(k + 2) % 4]));
                    let holds: [f64; 4] = std::array::from_fn(|k| cross(q[k], q[(k + 1) % 4], centre));
                    let one_way = |v: [f64; 4]| v.iter().all(|t| *t > 0.0) || v.iter().all(|t| *t < 0.0);
                    if !(one_way(turns) && one_way(holds)) {
                        continue;
                    }
                    let area = (cross(q[0], q[1], q[2]) + cross(q[0], q[2], q[3])).abs() / 2.0;
                    if best.is_none_or(|(_, smallest)| area < smallest) {
                        best = Some(([c0, c1, c2, c3], area));
                    }
                }
            }
        }
    }
    let (quad, _) = best?;
    let q = quad.map(|k| place(k).unwrap_or(centre));
    let k = (0..4).min_by(|&a, &b| dist(q[a], bl).total_cmp(&dist(q[b], bl)))?;
    let (before, after) = ((k + 3) % 4, (k + 1) % 4);
    let along = |n: usize| (q[n].x - q[k].x) * (br.x - bl.x) + (q[n].y - q[k].y) * (br.y - bl.y);
    let (right, up) = if along(after) >= along(before) { (after, before) } else { (before, after) };
    let id = |n: usize| quad.get(n).and_then(|&c| corners.get(c)).and_then(|&(_, point)| sk.points.get(point)).map(|p| p.id.clone());
    Some((id(k)?, id(right)?, id(up)?))
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    ((a.x - b.x).det_powi(2) + (a.y - b.y).det_powi(2)).sqrt()
}

#[cfg(test)]
thread_local!(static NEAR_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// The corners (a place and the first point there) and the distinct lines between them, for line
/// ends `[(place, point); 2]`; an end within `tolerance` of a corner already found joins the first
/// such corner.
///
/// A grid of cells twice the tolerance only narrows the corners tried: [`dist`] decides, and the
/// smallest index it accepts is the first a scan finds, as long as no corner within the tolerance
/// is left out. None is:
/// - A corner without a cell (a coordinate not finite or `|x / cell| >= 1e15`, or a tolerance not
///   finite or under `1e-100`) goes into `loose`, which every end with a cell tries too, and an
///   end without a cell tries every corner.
/// - For an end and a corner that both have cells, `dist <= tolerance` bounds each coordinate's
///   difference by `tolerance * (1 + 4ε)`, half a cell and a hair: a larger difference is over
///   `1e-100`, so its square does not underflow, and `dist` rounds monotonically. Each `x / cell`
///   is under `2^50` (its floor is under `1e15`), so it is off by at most `1/16`: the two
///   quotients differ by less than `1/2 + 1/8 + 2ε < 1`, their floors by at most one, and the 3 by
///   3 cells around the end hold the corner.
fn weld(lines: impl Iterator<Item = [(Vec2, usize); 2]>, tolerance: f64) -> (Vec<(Vec2, usize)>, Vec<(usize, usize)>) {
    let cell = 2.0 * tolerance;
    let key = |p: Vec2| {
        let (x, y) = ((p.x / cell).floor(), (p.y / cell).floor());
        (cell.is_finite() && tolerance >= 1e-100 && x.abs() < 1e15 && y.abs() < 1e15).then_some((x as i64, y as i64))
    };
    let (mut corners, mut edges): (Vec<(Vec2, usize)>, Vec<(usize, usize)>) = (Vec::new(), Vec::new());
    let (mut grid, mut seen) = (std::collections::HashMap::<(i64, i64), Vec<usize>>::new(), std::collections::HashSet::new());
    let mut loose: Vec<usize> = Vec::new();
    for line in lines {
        let mut ends = [0usize; 2];
        for (slot, (at, point)) in ends.iter_mut().zip(line) {
            let near = |k: usize| {
                #[cfg(test)]
                NEAR_TESTS.with(|n| n.set(n.get() + 1));
                corners.get(k).is_some_and(|(q, _)| dist(*q, at) <= tolerance)
            };
            let found = match key(at) {
                Some((x, y)) => {
                    let cells = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, y + j)));
                    cells.filter_map(|c| grid.get(&c)).flatten().chain(&loose).copied().filter(|&k| near(k)).min()
                }
                None => (0..corners.len()).find(|&k| near(k)),
            };
            *slot = found.unwrap_or_else(|| {
                corners.push((at, point));
                match key(at) {
                    Some(c) => grid.entry(c).or_default().push(corners.len() - 1),
                    None => loose.push(corners.len() - 1),
                }
                corners.len() - 1
            });
        }
        let [a, b] = ends;
        if a != b && seen.insert((a.min(b), a.max(b))) {
            edges.push((a.min(b), a.max(b)));
        }
    }
    (corners, edges)
}

/// The bottom-left, bottom-right and top-left corners of canvas `c`'s frame (unmirrored) in the
/// coordinates of sketch `sketch`, or why the image does not lie on that sketch's plane.
fn frame_in_sketch(s: &Session, c: &Canvas, sketch: u64, cmd: &str) -> Result<[Vec2; 3]> {
    corners_in_sketch(s, c, sketch, cmd)?.ok_or_else(|| {
        let name = s.doc.feature(sketch).map(|f| f.name.clone()).unwrap_or_default();
        bad(
            cmd,
            format!("{} does not lie on the plane of sketch `{name}`: put it on that plane, or finish the sketch to frame it in a new one", c.name),
        )
    })
}

/// [`frame_in_sketch`]'s corners, or `None` when the image does not lie on the sketch's plane.
fn corners_in_sketch(s: &Session, c: &Canvas, sketch: u64, cmd: &str) -> Result<Option<[Vec2; 3]>> {
    use solidcraft_kernel::affine;
    let (vals, _) = s.doc.param_values();
    let state = s.model.state();
    let ss = state.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch being edited has not been solved; finish or repair it first"))?;
    // In the world, where the component's occurrence puts the canvas…
    let world = s.doc.canvas_corners(&vals, c, &state).map_err(|e| bad(cmd, e.to_string()))?;
    // …and back into the sketch's component's frame, which its plane is in.
    let m = s.doc.component_transform(s.doc.feature(sketch).map_or(c.component, |f| f.component));
    let back = if solidcraft_doc::is_identity(&m) {
        None
    } else {
        Some(affine::inverse(&m).map_err(|_| bad(cmd, "the sketch's component has no inverse placement"))?)
    };
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let (n, o) = (arr(ss.plane.normal()), arr(ss.plane.origin));
    let tolerance = 1e-6 * (1.0 + c.width.max(c.height()));
    let mut k = [Vec2::ZERO; 4];
    for (slot, w) in k.iter_mut().zip(world) {
        let [x, y, z] = back.as_ref().map_or(arr(w), |b| affine::apply_point(b, arr(w)));
        if !(affine::distance_along(o, n, [x, y, z]).abs() <= tolerance) {
            return Ok(None);
        }
        *slot = ss.plane.to_local(Vec3::new(x, y, z));
    }
    // A mirrored image's bottom-left corner is the frame's bottom-right.
    Ok(Some(if c.flip { [k[1], k[0], k[2]] } else { [k[0], k[1], k[3]] }))
}

#[cfg(test)]
#[path = "sketch_canvas_outline_tests.rs"]
mod outline_tests;

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use serde_json::json;
    use solidcraft_doc::ids::ObjectId;
    use solidcraft_geom::PlaneGeom as _;

    use crate::Session;
    use crate::tests::image_file;

    fn png(w: u32, h: u32) -> String {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        image_file(&b)
    }

    #[test]
    fn an_image_width_outside_the_limits_is_named_as_out_of_range_not_as_not_positive() {
        let mut s = Session::default();
        for width in [0.0, -5.0, 1e-7, 1e7, 1e12] {
            let e = s.execute("canvas.insert", &json!({"path": png(40, 20), "width": width})).unwrap_err().to_string();
            if width <= 0.0 {
                assert!(e.contains("`width` must be positive"), "insert {width}: {e}");
            } else {
                assert!(e.contains("`width` must be between 1e-6 and 1e7"), "insert {width}: {e}");
            }
        }
        assert!(s.doc.canvases.is_empty(), "nothing was placed");
        let canvas = s.execute("canvas.insert", &json!({"path": png(40, 20), "width": 40})).unwrap()["canvas"].as_u64().unwrap();
        for width in [0.0, -5.0, 1e-7, 1e7, 1e12] {
            let e = s.execute("canvas.edit", &json!({"canvas": canvas, "width": width})).unwrap_err().to_string();
            if width <= 0.0 {
                assert!(e.contains("`width` must be positive"), "edit {width}: {e}");
            } else {
                assert!(e.contains("`width` must be between 1e-6 and 1e7"), "edit {width}: {e}");
            }
        }
    }

    #[test]
    fn origin_plane_canvases_read_upright_from_their_named_views() {
        for (name, right, up, normal) in [
            ("XY", Vec3::X, Vec3::Y, Vec3::Z),
            ("YZ", Vec3::Y, Vec3::Z, Vec3::X),
            ("XZ", Vec3::X, Vec3::Z, -Vec3::Y),
            ("front", Vec3::X, Vec3::Z, -Vec3::Y),
        ] {
            let mut s = Session::default();
            s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": name, "width": 40, "center": [3, 5]})).unwrap();
            let check = |s: &Session| {
                let canvas = &s.doc.canvases[0];
                let (vals, _) = s.doc.param_values();
                let plane = s.doc.canvas_plane(&vals, canvas, &s.model.state()).unwrap();
                let [bl, br, tr, tl] = canvas.world_corners(&plane);
                assert_eq!(br - bl, right * 40.0, "{name}: text reads left to right");
                assert_eq!(tl - bl, up * 20.0, "{name}: the picture's top points up");
                assert_eq!((bl + tr) * 0.5, right * 3.0 + up * 5.0, "{name}: centre follows the image axes");
                assert_eq!(plane.normal(), normal, "{name}: the image faces its named view");
            };
            check(&s);
            check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
        }
    }

    #[test]
    fn front_canvases_keep_their_offset_pick_and_horizontal_flip_when_framed() {
        for frame in [false, true] {
            for flip in [false, true] {
                let mut s = Session::default();
                s.execute(
                    "canvas.insert",
                    &json!({
                        "path": png(40, 20), "plane": "XZ", "offset": 7, "at": [3, 7, 5],
                        "width": 40, "flip": flip, "frame": frame
                    }),
                )
                .unwrap();
                let check = |s: &Session| {
                    let (vals, _) = s.doc.param_values();
                    let canvas = &s.doc.canvases[0];
                    assert_eq!(canvas.anchor.is_some(), frame);
                    let [bl, br, tr, tl] = s.doc.canvas_corners(&vals, canvas, &s.model.state()).unwrap();
                    assert_eq!((bl + tr) * 0.5, Vec3::new(3.0, 7.0, 5.0), "the picked centre and offset stay put");
                    assert_eq!(br - bl, Vec3::X * if flip { -40.0 } else { 40.0 });
                    assert_eq!(tl - bl, Vec3::Z * 20.0, "horizontal mirroring never turns the image upside down");
                };
                check(&s);
                let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
                check(&Session::new(reopened));
                s.execute("edit.undo", &json!({})).unwrap();
                assert!(s.doc.canvases.is_empty());
                assert!(s.doc.features.is_empty(), "the frame is part of the same undo step");
            }
        }
    }

    #[test]
    fn saved_and_explicit_canvas_planes_keep_their_orientation() {
        use solidcraft_doc::PlaneRef;

        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XZ", "width": 40})).unwrap();
        // A canvas saved before the fix stores the original XZ plane, with its top along -Z.
        s.doc_mut().canvases[0].plane = PlaneRef::Origin { name: "XZ".into() };
        let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
        let mut s = Session::new(reopened);
        s.execute(
            "canvas.insert",
            &json!({
                "path": png(40, 20), "width": 40,
                "plane": {"x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}
            }),
        )
        .unwrap();
        s.execute("construct.plane.offset", &json!({"base": "XZ", "offset": 2, "name": "Reference"})).unwrap();
        s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "Reference", "width": 40})).unwrap();
        let (vals, _) = s.doc.param_values();
        for canvas in &s.doc.canvases {
            let plane = s.doc.canvas_plane(&vals, canvas, &s.model.state()).unwrap();
            let [bl, _, _, tl] = canvas.world_corners(&plane);
            assert_eq!(tl - bl, -Vec3::Z * 20.0, "saved, explicit and construction frames are not reoriented");
        }
    }

    /// #17922: an image file over the cap says its size, the limit and what to do, for a decal and
    /// a canvas alike.
    #[test]
    fn an_image_over_the_cap_says_its_size_and_the_limit() {
        let dir = std::env::temp_dir().join(format!("sc-17922-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("photo.jpg");
        std::fs::write(&big, vec![0u8; 17 << 20]).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let path = big.to_string_lossy();
        for (command, params) in
            [("canvas.decal", json!({"path": path, "face": [20, 15, 20]})), ("canvas.insert", json!({"path": path, "plane": "XY"}))]
        {
            let err = s.execute(command, &params).unwrap_err().to_string();
            assert!(err.contains("17.0 MB") && err.contains("16.0 MB"), "{command}: {err}");
            assert!(err.contains("smaller") && !err.contains("file too large"), "{command}: {err}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn canvases_on_faces_follow_geometry_edits_and_reopen() {
        let mut s = Session::default();
        for (command, params) in [
            ("parameters.add", json!({"name": "height", "expression": "10 mm"})),
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": "height", "name": "Block"})),
            ("canvas.insert", json!({"path": png(40, 20), "plane": {"face": [20, 15, 10]}, "name": "Face", "width": 20})),
            ("canvas.decal", json!({"path": png(40, 20), "face": [20, 15, 10], "name": "Decal", "width": 20})),
            ("canvas.insert", json!({"path": png(40, 20), "plane": {"face": [20, 15, 10]}, "offset": 2, "name": "Offset", "width": 20})),
            ("canvas.insert", json!({"path": png(40, 20), "plane": {"face": [20, 15, 10], "fixed": true}, "name": "Fixed", "width": 20})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        let check = |s: &Session, height: f64| {
            let (vals, _) = s.doc.param_values();
            let state = s.model.state();
            for canvas in &s.doc.canvases {
                let expected = match canvas.name.as_str() {
                    "Offset" => height + 2.0,
                    "Fixed" => 10.0,
                    _ => height,
                };
                let plane = s.doc.canvas_plane(&vals, canvas, &state).unwrap();
                for corner in canvas.world_corners(&plane) {
                    assert!((corner.z - expected).abs() < 1e-9, "{}: expected z={expected}, got {corner:?}", canvas.name);
                }
            }
        };
        check(&s, 10.0);
        s.execute("parameters.change", &json!({"name": "height", "expression": "14 mm"})).unwrap();
        check(&s, 14.0);
        s.execute("edit.undo", &json!({})).unwrap();
        check(&s, 10.0);
        s.execute("edit.redo", &json!({})).unwrap();
        check(&s, 14.0);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), 14.0);
        s.execute("timeline.suppress", &json!({"feature": "Block", "suppressed": true})).unwrap();
        let (vals, _) = s.doc.param_values();
        let state = s.model.state();
        for canvas in &s.doc.canvases {
            let plane = s.doc.canvas_plane(&vals, canvas, &state);
            assert_eq!(plane.is_ok(), canvas.name == "Fixed", "{}: {plane:?}", canvas.name);
        }
        s.execute("timeline.suppress", &json!({"feature": "Block", "suppressed": false})).unwrap();
        check(&s, 14.0);
    }

    /// #28794: a canvas or decal on a face of a box, or on a cylinder's cap, stays there when the
    /// body changes beside it. Pulling a neighbouring face out, or joining a block flush with the
    /// cap, merges the face with the new one beside it, and a draft or an offset of a neighbour
    /// rebuilds the body: the face is then no longer marked as the primitive's own, and is found
    /// by its name, where the image was put.
    #[test]
    fn canvases_on_a_primitive_face_stay_when_the_body_changes_beside_it() {
        let corners = |s: &Session, after: &str| -> Vec<[Vec3; 4]> {
            let (vals, _) = s.doc.param_values();
            let state = s.model.state();
            let of = |canvas: &solidcraft_doc::canvas::Canvas| {
                let plane = s.doc.canvas_plane(&vals, canvas, &state).unwrap_or_else(|e| panic!("after {after}: {}: {e}", canvas.name));
                canvas.world_corners(&plane)
            };
            s.doc.canvases.iter().map(of).collect()
        };
        let block = ("solid.box", json!({"length": 40, "width": 30, "height": 10}));
        let rod = ("solid.cylinder", json!({"radius": 10, "height": 10}));
        for (made, at, edit, params, faces) in [
            (&block, [20, 15, 10], "solid.press_pull", json!({"face": [20, 0, 5], "distance": 5}), 6),
            (&block, [20, 15, 10], "solid.draft", json!({"faces": [[20, 0, 5]], "neutral": "XY", "angle": 5}), 6),
            (&block, [20, 15, 10], "solid.offset_face", json!({"faces": [[20, 0, 5]], "distance": 5}), 6),
            (&rod, [0, 0, 10], "solid.box", json!({"length": 15, "width": 10, "height": 10, "corner": [5, -5, 0], "operation": "join"}), 7),
        ] {
            let mut s = Session::default();
            for (command, with) in [
                (made.0, made.1.clone()),
                ("canvas.insert", json!({"path": png(40, 20), "plane": {"face": at}, "name": "Face", "width": 8})),
                ("canvas.decal", json!({"path": png(40, 20), "face": at, "name": "Decal", "width": 8})),
            ] {
                s.execute(command, &with).unwrap_or_else(|e| panic!("{command}: {e}"));
            }
            let before = corners(&s, made.0);
            assert_eq!(before.len(), 2);
            s.execute(edit, &params).unwrap_or_else(|e| panic!("{edit}: {e}"));
            // One body, its face under the images one face still.
            assert_eq!(s.model.state().bodies.iter().map(|b| b.body.face_count()).collect::<Vec<_>>(), [faces], "{edit}");
            let check = |s: &Session| {
                for (was, now) in before.iter().zip(corners(s, edit)) {
                    for (a, b) in was.iter().zip(now) {
                        let moved = [a.x - b.x, a.y - b.y, a.z - b.z];
                        assert!(moved.iter().all(|d| d.abs() < 1e-9), "{edit}: the image moved from {a:?} to {b:?}");
                    }
                }
            };
            check(&s);
            check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
        }
    }

    /// An image found again by its face's name (#28794) fares as one on a face that still has its
    /// mark when its body is made a component: the attachment's owner changed, and both are lost.
    #[test]
    fn an_image_found_by_its_face_name_fares_as_a_marked_one_when_its_body_is_made_a_component() {
        let after = |edit: Option<(&str, serde_json::Value)>| {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10})).unwrap();
            s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": {"face": [20, 15, 10]}, "name": "Face", "width": 8})).unwrap();
            if let Some((command, params)) = edit {
                s.execute(command, &params).unwrap();
            }
            let plane = |s: &Session| {
                let (vals, _) = s.doc.param_values();
                s.doc.canvas_plane(&vals, &s.doc.canvases[0], &s.model.state()).map(|_| ()).map_err(|e| e.to_string())
            };
            assert_eq!(plane(&s), Ok(()));
            s.execute("component.from_bodies", &json!({"bodies": ["Body1"]})).unwrap();
            plane(&s)
        };
        let marked = after(None);
        let by_name = after(Some(("solid.offset_face", json!({"faces": [[20, 0, 5]], "distance": 5}))));
        assert_eq!(by_name.is_ok(), marked.is_ok(), "marked: {marked:?}, found by name: {by_name:?}");
    }

    #[test]
    fn deleting_a_component_takes_its_images_and_decals() {
        let mut s = Session::new(solidcraft_doc::Document::default());
        s.execute("canvas.insert", &json!({"path": png(40, 20), "name": "Plan"})).unwrap();
        s.execute("solid.box", &json!({"width": 40, "length": 30, "height": 10})).unwrap();
        s.execute("component.from_bodies", &json!({"bodies": ["Body1"]})).unwrap();
        let part = s.doc.components.last().unwrap().id;
        s.execute("component.activate", &json!({"component": part})).unwrap();
        s.execute("canvas.decal", &json!({"path": png(40, 20), "face": [20, 15, 10], "name": "Label", "width": 20})).unwrap();
        s.execute("canvas.insert", &json!({"path": png(40, 20), "name": "Locked"})).unwrap();
        s.execute("canvas.edit", &json!({"canvas": "Locked", "locked": true})).unwrap();
        s.execute("component.create", &json!({"name": "Inner"})).unwrap();
        s.execute("canvas.insert", &json!({"path": png(40, 20), "name": "Nested"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let names = |s: &Session| s.doc.canvases.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["Plan", "Label", "Locked", "Nested"]);

        s.execute("component.delete", &json!({"component": part})).unwrap();
        assert_eq!(names(&s), ["Plan"]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(names(&s), ["Plan", "Label", "Locked", "Nested"]);

        // Selected together with their component, in the Browser or by a box.
        let id = |s: &Session, name: &str| s.doc.canvases.iter().find(|c| c.name == name).unwrap().id;
        for picked in [json!([id(&s, "Label"), "Locked"]), json!([id(&s, "Label"), id(&s, "Plan")])] {
            let with_plan = picked[1] != "Locked";
            s.execute("selection.delete", &json!({"components": [part], "canvases": picked})).unwrap();
            assert_eq!(names(&s), if with_plan { vec![] } else { vec!["Plan".to_string()] });
            assert!(s.doc.components.iter().all(|c| c.id != part));
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(names(&s), ["Plan", "Label", "Locked", "Nested"]);
        }
    }

    /// Renaming a body keeps the canvases and decals on its faces, through undo, redo and
    /// reopening; they go on following the face under the new name.
    #[test]
    fn face_canvases_follow_a_body_rename() {
        let mut s = Session::default();
        for (command, params) in [
            ("parameters.add", json!({"name": "height", "expression": "10 mm"})),
            ("solid.box", json!({"length": 40, "width": 30, "height": "height", "body_name": "Plate"})),
            ("canvas.decal", json!({"path": png(40, 20), "face": [20, 15, 10], "name": "Decal", "width": 20})),
            ("canvas.insert", json!({"path": png(40, 20), "plane": {"face": [20, 15, 10]}, "offset": 2, "name": "Offset", "width": 20})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        let check = |s: &Session, body: &str, height: f64| {
            let (vals, _) = s.doc.param_values();
            let state = s.model.state();
            assert_eq!(s.doc.canvases.len(), 2);
            for canvas in &s.doc.canvases {
                let plane = s.doc.canvas_plane(&vals, canvas, &state).unwrap_or_else(|e| panic!("{}: {e}", canvas.name));
                let expected = if canvas.name == "Offset" { height + 2.0 } else { height };
                assert!((plane.origin.z - expected).abs() < 1e-9, "{}: {:?}", canvas.name, plane.origin);
                let anchor = solidcraft_doc::face_anchor::plane_face_anchor(&canvas.plane).unwrap();
                assert_eq!(anchor.target.body, body, "{}", canvas.name);
            }
        };
        check(&s, "Plate", 10.0);
        s.execute("body.rename", &json!({"body": "Plate", "name": "Board"})).unwrap();
        check(&s, "Board", 10.0);
        s.execute("edit.undo", &json!({})).unwrap();
        check(&s, "Plate", 10.0);
        s.execute("edit.redo", &json!({})).unwrap();
        check(&s, "Board", 10.0);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), "Board", 10.0);
        s.execute("parameters.change", &json!({"name": "height", "expression": "14 mm"})).unwrap();
        check(&s, "Board", 14.0);
    }

    /// A body cut in two keeps a canvas on each piece when the body is renamed: the piece split off
    /// keeps its name, and its canvas stays on it.
    #[test]
    fn a_canvas_on_a_split_off_piece_stays_on_it_through_a_body_rename() {
        let mut s = Session::default();
        for (command, params) in [
            ("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"})),
            ("canvas.decal", json!({"path": png(40, 20), "face": [0, 15, 5], "name": "Left", "width": 8})),
            ("canvas.decal", json!({"path": png(40, 20), "face": [40, 15, 5], "name": "Right", "width": 8})),
            ("solid.box", json!({"length": 10, "width": 40, "height": 20, "corner": [15, -5, -5], "body_name": "Tool"})),
            ("solid.combine", json!({"target": "Plate", "tools": ["Tool"], "operation": "cut"})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        assert_eq!(s.model.state().bodies.len(), 2, "the slot goes right through");
        let check = |s: &Session| {
            let (vals, _) = s.doc.param_values();
            let state = s.model.state();
            for (canvas, x) in s.doc.canvases.iter().zip([0.0, 40.0]) {
                let plane = s.doc.canvas_plane(&vals, canvas, &state).unwrap_or_else(|e| panic!("{}: {e}", canvas.name));
                assert!((plane.origin.x - x).abs() < 1e-9, "{}: {:?}", canvas.name, plane.origin);
            }
        };
        check(&s);
        s.execute("body.rename", &json!({"body": "Plate", "name": "Board"})).unwrap();
        check(&s);
        let on = |body: &str| {
            s.doc.canvases.iter().filter(|c| solidcraft_doc::face_anchor::plane_face_anchor(&c.plane).unwrap().target.body == body).count()
        };
        assert_eq!((on("Board"), on("Plate")), (1, 1), "only the canvas on the renamed body itself changes");
        s.execute("edit.undo", &json!({})).unwrap();
        check(&s);
        s.execute("edit.redo", &json!({})).unwrap();
        check(&s);
    }

    /// A canvas on a face that a join left on a piece of its own stays on it when the body the face was on
    /// is renamed, and when the piece is: the piece keeps its name through the first.
    #[test]
    fn a_canvas_on_a_piece_a_join_splits_off_stays_on_it_through_a_rename_of_the_body() {
        let mut s = Session::default();
        for (command, params) in [
            ("parameters.add", json!({"name": "d", "expression": "60 mm"})),
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 10})),
            ("construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"})),
            ("sketch.create", json!({"plane": "Mid"})),
            ("sketch.circle.center", json!({"center": [70, 0], "radius": "d/2"})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 30, "direction": "symmetric", "operation": "join"})),
            ("canvas.decal", json!({"path": png(40, 20), "face": [70, 0, 20], "width": 8})),
            // The cylinder touches the slab along a line alone: a body of its own.
            ("parameters.change", json!({"name": "d", "expression": "40 mm"})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        let check = |s: &Session, body: &str| {
            let state = s.model.state();
            let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
            assert_eq!(names, [body, "Body1 (1)"]);
            let (vals, _) = s.doc.param_values();
            let plane = s.doc.canvas_plane(&vals, &s.doc.canvases[0], &state).unwrap_or_else(|e| panic!("{body}: {e}"));
            assert!((plane.origin.z - 20.0).abs() < 1e-9, "{body}: {:?}", plane.origin);
        };
        check(&s, "Body1");
        s.execute("body.rename", &json!({"body": "Body1", "name": "Board"})).unwrap();
        check(&s, "Board");
        s.execute("edit.undo", &json!({})).unwrap();
        check(&s, "Body1");
        s.execute("body.rename", &json!({"body": "Body1 (1)", "name": "Post"})).unwrap();
        let (vals, _) = s.doc.param_values();
        let plane = s.doc.canvas_plane(&vals, &s.doc.canvases[0], &s.model.state()).unwrap();
        assert!((plane.origin.z - 20.0).abs() < 1e-9, "{:?}", plane.origin);
    }

    #[test]
    fn canvases_on_model_planes_follow_rebuilds_and_reopen() {
        use cad_values::Vec3;
        use solidcraft_geom::PlaneGeom as _;

        let mut s = Session::default();
        for (command, params) in [
            ("parameters.add", json!({"name": "station", "expression": "0.25", "unit": ""})),
            ("sketch.create", json!({"plane": "XY", "name": "Path"})),
            ("sketch.line", json!({"points": [[0, 0], [20, 0], [20, 10]], "ids": ["a", "b"]})),
            ("sketch.finish", json!({})),
            (
                "construct.plane.three_points",
                json!({"a": {"point": [0, 0, 5]}, "b": {"point": [1, 0, 5]}, "c": {"point": [0, 1, 5]}, "name": "Numeric"}),
            ),
            (
                "construct.plane.three_points",
                json!({"a": {"sketch": "Path", "point": "a.start"}, "b": {"sketch": "Path", "point": "a.end"},
                    "c": {"sketch": "Path", "point": "b.end"}, "name": "Points"}),
            ),
            ("construct.plane.along_path", json!({"path": {"sketch": "Path", "curve": "a"}, "t": "station", "name": "Along"})),
            ("construct.plane.offset", json!({"base": "Along", "offset": 2, "name": "AlongOffset"})),
            ("construct.plane.at_angle", json!({"base": "Numeric", "axis": "X", "angle": 90, "name": "Angled"})),
            ("construct.plane.offset", json!({"base": "Angled", "offset": 2, "name": "Derived"})),
        ] {
            s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        for plane in ["XY", "Numeric", "Points", "Along", "AlongOffset", "Angled", "Derived"] {
            s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": plane, "name": plane, "width": 40})).unwrap();
        }
        let check = |s: &Session, station: f64| {
            let (vals, _) = s.doc.param_values();
            let state = s.model.state();
            for (name, origin, normal, expected_corners) in [
                ("XY", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [[-20.0, -10.0, 0.0], [20.0, -10.0, 0.0], [20.0, 10.0, 0.0], [-20.0, 10.0, 0.0]]),
                ("Numeric", [0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [[-20.0, -10.0, 5.0], [20.0, -10.0, 5.0], [20.0, 10.0, 5.0], [-20.0, 10.0, 5.0]]),
                ("Points", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [[-20.0, -10.0, 0.0], [20.0, -10.0, 0.0], [20.0, 10.0, 0.0], [-20.0, 10.0, 0.0]]),
                (
                    "Along",
                    [station, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [[station, -20.0, -10.0], [station, 20.0, -10.0], [station, 20.0, 10.0], [station, -20.0, 10.0]],
                ),
                (
                    "AlongOffset",
                    [station + 2.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [[station + 2.0, -20.0, -10.0], [station + 2.0, 20.0, -10.0], [station + 2.0, 20.0, 10.0], [station + 2.0, -20.0, 10.0]],
                ),
                ("Angled", [0.0, -5.0, 0.0], [0.0, -1.0, 0.0], [[-20.0, -5.0, -10.0], [20.0, -5.0, -10.0], [20.0, -5.0, 10.0], [-20.0, -5.0, 10.0]]),
                ("Derived", [0.0, -7.0, 0.0], [0.0, -1.0, 0.0], [[-20.0, -7.0, -10.0], [20.0, -7.0, -10.0], [20.0, -7.0, 10.0], [-20.0, -7.0, 10.0]]),
            ] {
                let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap();
                let plane = s.doc.canvas_plane(&vals, c, &state).unwrap_or_else(|e| panic!("{name}: {e}"));
                let assert_components = |actual: Vec3, expected: [f64; 3], context: &str| {
                    for ((axis, actual), expected) in ["x", "y", "z"].into_iter().zip([actual.x, actual.y, actual.z]).zip(expected) {
                        assert!((actual - expected).abs() < 1e-9, "{name} {context}.{axis}: expected {expected}, got {actual}");
                    }
                };
                assert_components(plane.origin, origin, "origin");
                assert_components(plane.normal(), normal, "normal");
                for (index, (actual, expected)) in c.world_corners(&plane).into_iter().zip(expected_corners).enumerate() {
                    assert_components(actual, expected, &format!("corner {index}"));
                }
            }
        };
        check(&s, 5.0);
        s.execute("parameters.change", &json!({"name": "station", "expression": "0.75"})).unwrap();
        check(&s, 15.0);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), 15.0);
    }

    #[test]
    fn deleted_canvas_ids_are_not_reused_after_reopening() {
        let mut s = Session::default();
        let params = json!({"path": png(10, 10)});
        let first = s.execute("canvas.insert", &params).unwrap()["canvas"].as_u64().unwrap();
        s.execute("canvas.delete", &json!({"canvas": first})).unwrap();
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        *s.doc_mut() = doc;
        let second = s.execute("canvas.insert", &params).unwrap()["canvas"].as_u64().unwrap();
        assert!(second > first, "deleted canvas {first} was reused as {second}");
        assert!(s.execute("canvas.edit", &json!({"canvas": first, "width": 500})).is_err());
    }

    /// A name two canvases share is refused with their ids by every command that takes a canvas,
    /// and nothing changes; their ids and a name of one canvas alone still work (#9738).
    #[test]
    fn a_name_two_canvases_share_is_refused_and_an_id_is_never_read_as_a_name() {
        let mut s = Session::default();
        let path = png(10, 10);
        let mut insert = |name: &str| s.execute("canvas.insert", &json!({"path": path, "name": name})).unwrap()["canvas"].as_u64().unwrap();
        let (first, second, alone) = (insert("Plan"), insert("Plan"), insert("Alone"));
        let before = s.doc.clone();
        let ids = format!("matching IDs: {first}, {second};");
        for (command, params) in [
            ("canvas.edit", json!({"canvas": "Plan", "width": 50})),
            ("canvas.frame_sketch", json!({"canvas": "Plan"})),
            ("canvas.calibrate", json!({"canvas": "Plan", "a": [0, 0], "b": [10, 0], "distance": 20})),
            ("canvas.straighten", json!({"canvas": "Plan", "a": [0, 0], "b": [10, 5]})),
            ("canvas.to_sketch", json!({"canvas": "Plan"})),
            ("canvas.delete", json!({"canvas": "Plan"})),
            ("selection.delete", json!({"canvases": ["Plan"]})),
            ("selection.delete", json!({"canvases": ["Alone", "Plan"]})),
        ] {
            let e = s.execute(command, &params).unwrap_err().to_string();
            assert!(e.contains("ambiguous canvas `Plan`") && e.contains(&ids), "{command} {params}: {e}");
            assert_eq!(s.doc, before, "{command} {params}");
        }
        // The first canvas, named like the second one's id, is not taken for it.
        s.execute("canvas.edit", &json!({"canvas": first, "name": second.to_string()})).unwrap();
        let left = |s: &Session| s.doc.canvases.iter().filter_map(|c| c.id.number()).collect::<Vec<_>>();
        for (command, params) in [("canvas.delete", json!({"canvas": second})), ("selection.delete", json!({"canvases": [second]}))] {
            s.execute(command, &params).unwrap();
            assert_eq!(left(&s), [first, alone], "{command}");
            s.execute("edit.undo", &json!({})).unwrap();
        }
        // The same id as a text is a name first.
        s.execute("canvas.delete", &json!({"canvas": second.to_string()})).unwrap();
        assert_eq!(left(&s), [second, alone]);
        s.execute("selection.delete", &json!({"canvases": ["Alone", second.to_string()]})).unwrap();
        assert!(s.doc.canvases.is_empty());
    }

    /// A canvas given twice in one `selection.delete` goes once, with the answer and the one undo
    /// step of giving it once: a canvas named like its id stays (#9738).
    #[test]
    fn a_canvas_given_twice_to_delete_takes_no_canvas_named_like_its_id() {
        let mut s = Session::default();
        let path = png(10, 10);
        let mut insert = |name: &str| s.execute("canvas.insert", &json!({"path": path, "name": name})).unwrap()["canvas"].as_u64().unwrap();
        let first = insert("Plan");
        let (namesake, alone) = (insert(&first.to_string()), insert("Alone"));
        let left = |s: &Session| s.doc.canvases.iter().filter_map(|c| c.id.number()).collect::<Vec<_>>();
        let once = s.execute("selection.delete", &json!({"canvases": [first]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        for canvases in [json!([first, first]), json!(["Plan", first]), json!([first, "Plan"])] {
            let depth = s.undo.len();
            let r = s.execute("selection.delete", &json!({"canvases": canvases})).unwrap();
            assert_eq!(left(&s), [namesake, alone], "{canvases}");
            assert_eq!(r, once, "{canvases}: the answer");
            assert_eq!(s.undo.len(), depth + 1, "{canvases}: one undo step");
            s.execute("edit.undo", &json!({})).unwrap();
        }
    }

    /// A locked canvas (#12310) refuses a move, a resize, a turn, a flip, Calibrate and Delete,
    /// keeps taking opacity, visibility and a new name, is saved locked, and moves again once
    /// unlocked. Delete of a selection with it deletes the rest and says why it stayed.
    #[test]
    fn a_locked_canvas_keeps_its_place_and_is_not_deleted() {
        let mut s = Session::default();
        let id = s.execute("canvas.insert", &json!({"path": png(10, 10), "width": 50})).unwrap()["canvas"].as_u64().unwrap();
        let other = s.execute("canvas.insert", &json!({"path": png(10, 10)})).unwrap()["canvas"].as_u64().unwrap();
        s.execute("canvas.edit", &json!({"canvas": id, "locked": true})).unwrap();
        let locked = s.doc.canvases[0].clone();
        assert!(locked.locked);
        for p in [
            json!({"canvas": id, "center": [5, 5]}),
            json!({"canvas": id, "width": 80}),
            json!({"canvas": id, "angle": 30}),
            json!({"canvas": id, "flip": true}),
            json!({"canvas": id, "locked": true, "width": 80}),
        ] {
            let e = s.execute("canvas.edit", &p).unwrap_err().to_string();
            assert!(e.contains("Canvas1 is locked"), "{p}: {e}");
        }
        assert!(s.execute("canvas.calibrate", &json!({"canvas": id, "a": [0, 0], "b": [10, 0], "distance": 20})).is_err());
        assert!(s.execute("canvas.straighten", &json!({"canvas": id, "a": [0, 0], "b": [10, 0], "angle": 45})).is_err());
        assert!(s.execute("canvas.delete", &json!({"canvas": id})).is_err());
        assert_eq!(s.doc.canvases[0], locked, "nothing changed");
        s.execute("canvas.edit", &json!({"canvas": id, "opacity": 0.9, "visible": false, "name": "Blueprint"})).unwrap();
        assert!(s.doc.canvases[0].locked && !s.doc.canvases[0].visible && s.doc.canvases[0].name == "Blueprint");
        // Saved locked; a design without the field opens unlocked.
        let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert!(back.canvases[0].locked && !back.canvases[1].locked);
        assert!(serde_json::to_value(&s.doc.canvases[1]).unwrap().get("locked").is_none(), "an unlocked canvas saves as before");
        // Delete of both deletes the unlocked one and names the locked one.
        let r = s.execute("selection.delete", &json!({"canvases": [id, other]})).unwrap();
        assert_eq!(r["skipped"], json!(["Blueprint is locked; unlock it first"]));
        assert_eq!(s.doc.canvases.iter().map(|c| c.id).collect::<Vec<_>>(), [ObjectId::numbered(id)]);
        assert!(s.execute("selection.delete", &json!({"canvases": [id]})).is_err());
        // Unlocking in the same call lets the move through.
        s.execute("canvas.edit", &json!({"canvas": id, "locked": false, "width": 80})).unwrap();
        assert!(!s.doc.canvases[0].locked && (s.doc.canvases[0].width - 80.0).abs() < 1e-12);
        s.execute("canvas.delete", &json!({"canvas": id})).unwrap();
        assert!(s.doc.canvases.is_empty());
    }

    #[test]
    fn canvas_insert_edit_calibrate_save() {
        let mut s = Session::default();
        let r = s.execute("canvas.insert", &json!({"path": png(400, 200), "plane": "XZ", "width": 80})).unwrap();
        let id = r["canvas"].as_u64().unwrap();
        let c = s.doc.canvases[0].clone();
        assert_eq!(c.pixels, [400, 200]);
        assert!((c.height() - 40.0).abs() < 1e-12);
        // Two points 20 apart on the image are really 50 apart.
        let calibrated = s.execute("canvas.calibrate", &json!({"canvas": id, "a": [0, 0], "b": [20, 0], "distance": 50})).unwrap();
        assert!((s.doc.canvases[0].width - 200.0).abs() < 1e-9);
        assert!((calibrated["width"].as_f64().unwrap() / c.width - 2.5).abs() < 1e-12);
        // Point A is the calibration anchor: its position on the canvas does not move.
        assert!((s.doc.canvases[0].center.x - c.center.x * 2.5).abs() < 1e-9);
        assert!((s.doc.canvases[0].center.y - c.center.y * 2.5).abs() < 1e-9);
        s.execute("canvas.edit", &json!({"canvas": "Canvas1", "opacity": 0.8, "angle": 90})).unwrap();
        // Undo-able and saved with the design.
        let back = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
        assert_eq!(back.canvases, s.doc.canvases);
        s.execute("canvas.delete", &json!({"canvas": id})).unwrap();
        assert!(s.doc.canvases.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.canvases.len(), 1);
        // An image is a file: base64 text in `data` is not taken.
        let refused = s.execute("canvas.insert", &json!({"data": "bm9wZQ=="})).unwrap_err().to_string();
        assert!(refused.contains("data"), "{refused}");
        assert!(s.execute("canvas.insert", &json!({"path": "bm9wZQ=="})).is_err());
        // A decal on the top face of a box.
        s.execute("solid.box", &json!({"length": 30, "width": 30, "height": 10})).unwrap();
        let r = s.execute("canvas.decal", &json!({"path": png(10, 10), "face": [15, 15, 10], "width": 20})).unwrap();
        assert!(r["canvas"].is_u64());
    }

    #[test]
    fn calibrate_maths_and_validation() {
        let mut s = Session::default();
        let r = s.execute("canvas.insert", &json!({"path": png(200, 100), "plane": "XY", "width": 100})).unwrap();
        let id = r["canvas"].as_u64().unwrap();
        let orig_c = s.doc.canvases[0].clone();

        // 1. Valid calibration with non-origin anchor Point A:
        // A is at (10, 20), B is at (40, 60). Distance measured = 50.
        // True desired distance = 100. Scale k = 2.0.
        let cal = s
            .execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id,
                    "a": [10.0, 20.0],
                    "b": [40.0, 60.0],
                    "distance": 100.0
                }),
            )
            .unwrap();
        assert_eq!(cal["width"].as_f64().unwrap(), 200.0);
        assert_eq!(s.doc.canvases[0].width, 200.0);

        // Point A position on image must stay fixed: center' = A + (center - A) * k
        let expected_center_x = 10.0 + (orig_c.center.x - 10.0) * 2.0;
        let expected_center_y = 20.0 + (orig_c.center.y - 20.0) * 2.0;
        assert!((s.doc.canvases[0].center.x - expected_center_x).abs() < 1e-9);
        assert!((s.doc.canvases[0].center.y - expected_center_y).abs() < 1e-9);

        // 2. Reject identical points (zero distance):
        assert!(
            s.execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id, "a": [5.0, 5.0], "b": [5.0, 5.0], "distance": 50.0
                })
            )
            .is_err()
        );

        // 3. Reject non-positive distance:
        assert!(
            s.execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id, "a": [0.0, 0.0], "b": [10.0, 0.0], "distance": 0.0
                })
            )
            .is_err()
        );
        assert!(
            s.execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id, "a": [0.0, 0.0], "b": [10.0, 0.0], "distance": -10.0
                })
            )
            .is_err()
        );

        // 4. Reject NaN / infinite coordinates:
        assert!(
            s.execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id, "a": [f64::NAN, 0.0], "b": [10.0, 0.0], "distance": 50.0
                })
            )
            .is_err()
        );
        assert!(
            s.execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id, "a": [0.0, 0.0], "b": [10.0, f64::INFINITY], "distance": 50.0
                })
            )
            .is_err()
        );
        assert!(
            s.execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id, "a": [0.0, 0.0], "b": [10.0, 0.0], "distance": f64::INFINITY
                })
            )
            .is_err()
        );

        // 5. Reject extreme out-of-range sizes:
        assert!(
            s.execute(
                "canvas.calibrate",
                &json!({
                    "canvas": id, "a": [0.0, 0.0], "b": [10.0, 0.0], "distance": 1e8
                })
            )
            .is_err()
        );
    }

    #[test]
    fn calibrate_stretched_canvas_preserves_aspect_along_diagonal() {
        let mut s = Session::default();
        let id = s
            .execute("canvas.insert", &json!({"path": png(200, 100), "plane": "XY", "center": [15.0, -10.0], "width": 100.0, "angle": 25.0}))
            .unwrap()["canvas"]
            .as_u64()
            .unwrap();
        s.execute("canvas.edit", &json!({"canvas": id, "height": 80.0})).unwrap();

        let before = s.doc.canvases[0].clone();
        assert_eq!(before.height, Some(80.0));
        let ratio_before = before.height() / before.width;
        let on_image = |c: &solidcraft_doc::canvas::Canvas, u: f64, v: f64| {
            let [bl, br, _, tl] = c.corners();
            bl + (br - bl) * u + (tl - bl) * v
        };
        let a_before = on_image(&before, 0.2, 0.25);
        let b_before = on_image(&before, 0.8, 0.75);
        let target = 150.0;

        s.execute(
            "canvas.calibrate",
            &json!({
                "canvas": id,
                "a": [a_before.x, a_before.y],
                "b": [b_before.x, b_before.y],
                "distance": target
            }),
        )
        .unwrap();

        let after = &s.doc.canvases[0];
        assert!(after.height.is_some(), "explicit height remains set and scaled");
        let a_after = on_image(after, 0.2, 0.25);
        let b_after = on_image(after, 0.8, 0.75);
        assert!((a_after.dist(b_after) - target).abs() < 1e-9, "diagonal distance must match entered distance: {}", a_after.dist(b_after));
        assert!(a_after.dist(a_before) < 1e-9, "point A must stay fixed on the plane");
        assert!((after.height() / after.width - ratio_before).abs() < 1e-9, "height/width ratio must stay unchanged");

        // Reject calibration when scaled height exceeds supported range even if width stays within it.
        s.execute("canvas.edit", &json!({"canvas": id, "width": 10.0, "height": 1e6})).unwrap();
        assert!(s.execute("canvas.calibrate", &json!({"canvas": id, "a": [0.0, 0.0], "b": [10.0, 0.0], "distance": 200.0})).is_err());
    }

    #[test]
    fn edit_canvas_height_null_resets_aspect_and_respects_lock_and_anchor() {
        let mut s = Session::default();
        let id = s.execute("canvas.insert", &json!({"path": png(200, 100), "plane": "XY", "width": 100.0})).unwrap()["canvas"].as_u64().unwrap();
        assert_eq!(s.doc.canvases[0].height, None);
        assert!((s.doc.canvases[0].height() - 50.0).abs() < 1e-9);

        // Stretch height explicitly.
        s.execute("canvas.edit", &json!({"canvas": id, "height": 90.0})).unwrap();
        assert_eq!(s.doc.canvases[0].height, Some(90.0));
        assert!((s.doc.canvases[0].height() - 90.0).abs() < 1e-9);

        // Locked canvas refuses resetting height to null.
        s.execute("canvas.edit", &json!({"canvas": id, "locked": true})).unwrap();
        assert!(s.execute("canvas.edit", &json!({"canvas": id, "height": null})).is_err());
        assert_eq!(s.doc.canvases[0].height, Some(90.0));

        // Unlocking lets height: null clear explicit height back to natural image aspect.
        s.execute("canvas.edit", &json!({"canvas": id, "locked": false, "height": null})).unwrap();
        assert_eq!(s.doc.canvases[0].height, None);
        assert!((s.doc.canvases[0].height() - 50.0).abs() < 1e-9);

        // Anchored canvas also refuses height: null.
        s.execute("canvas.edit", &json!({"canvas": id, "height": 90.0})).unwrap();
        s.execute("canvas.frame_sketch", &json!({"canvas": id})).unwrap();
        assert!(s.execute("canvas.edit", &json!({"canvas": id, "height": null})).is_err());
    }

    /// #18422: a decal on a curved face says the face is curved, not that it no longer exists;
    /// a point that is on no face says where it is (it was picked off every face, not lost).
    #[test]
    fn a_decal_on_a_curved_face_says_the_face_is_curved() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 10, "height": 10})).unwrap();
        let curved = s.execute("canvas.decal", &json!({"path": png(10, 10), "face": [10, 0, 5], "width": 5})).unwrap_err().to_string();
        assert!(curved.contains("curved or is not an exact plane"), "{curved}");
        assert!(!curved.contains("no longer exists"), "{curved}");
        let nowhere = s.execute("canvas.decal", &json!({"path": png(10, 10), "face": [100, 100, 100], "width": 5})).unwrap_err().to_string();
        assert!(nowhere.contains("no face of a body is at [100, 100, 100]"), "{nowhere}");
        assert!(!nowhere.contains("no longer exists"), "{nowhere}");
        // The flat end of the same cylinder still takes a decal.
        assert!(s.execute("canvas.decal", &json!({"path": png(10, 10), "face": [0, 0, 10], "width": 5})).is_ok());
    }

    /// #32416: a decal on a mesh body explains that the body is a mesh with no exact planar faces
    /// and points to Convert Mesh (`mesh.convert`), rather than reporting a stale face.
    #[test]
    fn a_decal_on_a_mesh_body_says_to_convert_it_first() {
        let dir = std::env::temp_dir().join(format!("solidcraft-decal-mesh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stl = dir.join("box.stl");
        let mut src = Session::default();
        src.execute("solid.box", &json!({"length": 100, "width": 60, "height": 10, "name": "Base", "body_name": "Base"})).unwrap();
        src.execute("file.export_stl", &json!({"path": stl.to_string_lossy()})).unwrap();

        let mut s = Session::default();
        s.execute("file.insert_mesh", &json!({"path": stl.to_string_lossy()})).unwrap();
        let body = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone();
        let img = png(10, 10);

        for pick in [
            json!({"body": body, "face": [50, 30, 10], "index": 0}),
            json!({"body": body, "face": [50, 30, 10], "index": 0, "fixed": true}),
            json!([50, 30, 10]),
        ] {
            let err = s.execute("canvas.decal", &json!({"path": img, "face": pick, "width": 10})).unwrap_err().to_string();
            assert!(err.contains("mesh body") && err.contains("mesh.convert"), "{pick}: {err}");
            assert!(!err.contains("no longer exists"), "{pick}: {err}");
        }
        // A point off every body still reports no face at that point.
        let nowhere = s.execute("canvas.decal", &json!({"path": img, "face": [200, 200, 200], "width": 10})).unwrap_err().to_string();
        assert!(nowhere.contains("no face of a body is at [200, 200, 200]"), "{nowhere}");

        // Converting the mesh to a solid lets the decal attach cleanly.
        s.execute("mesh.convert", &json!({"body": body})).unwrap();
        assert!(s.execute("canvas.decal", &json!({"path": img, "face": [50, 30, 10], "width": 10})).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Where a point of the plane is on the image, as fractions (s, t) of its bottom and left
    /// edges, and back: straightening must keep every image point's place relative to the others.
    fn on_image(c: &solidcraft_doc::canvas::Canvas, p: Vec2) -> (f64, f64) {
        let [bl, br, _, tl] = c.corners();
        let (u, v, w) = (br - bl, tl - bl, p - bl);
        (w.dot(u) / u.dot(u), w.dot(v) / v.dot(v))
    }

    fn at_image(c: &solidcraft_doc::canvas::Canvas, (s, t): (f64, f64)) -> Vec2 {
        let [bl, br, _, tl] = c.corners();
        bl + (br - bl) * s + (tl - bl) * t
    }

    use cad_values::Vec2;
    use solidcraft_geom::Vec2Geom as _;

    /// A line drawn on the image ends up at the asked direction, turned about its first point,
    /// the shorter way, with the image's size kept (#11989).
    #[test]
    fn canvas_straighten_turns_a_drawn_line_to_the_asked_direction() {
        let tilt = 5f64.to_radians();
        let cases = [
            // (flip, a, direction of a->b in radians, target in degrees or None, expected turn in degrees)
            (false, [3.0, -4.0], tilt, None, -5.0),
            // Drawn right to left: the same line, so the same small turn, not 175 degrees.
            (false, [3.0, -4.0], std::f64::consts::PI + tilt, None, -5.0),
            (false, [-10.0, 6.0], 80f64.to_radians(), Some(90.0), 10.0),
            (false, [-10.0, 6.0], -80f64.to_radians(), Some(90.0), -10.0),
            (false, [0.0, 0.0], tilt, Some(30.0), 25.0),
            (false, [0.0, 0.0], tilt, Some(-150.0), 25.0),
            (true, [7.0, 2.0], -tilt, Some(0.0), 5.0),
        ];
        for (flip, a, dir, target, turned) in cases {
            let mut s = Session::default();
            s.execute("canvas.insert", &json!({"path": png(400, 200), "width": 80, "center": [10, 5], "angle": 12, "flip": flip})).unwrap();
            let before = s.doc.canvases[0].clone();
            let a = Vec2::new(a[0], a[1]);
            let b = a + Vec2::new(dir.det_cos(), dir.det_sin()) * 25.0;
            let (ia, ib) = (on_image(&before, a), on_image(&before, b));
            let mut p = json!({"canvas": "Canvas1", "a": [a.x, a.y], "b": [b.x, b.y]});
            if let Some(t) = target {
                p["angle"] = json!(t);
            }
            let r = s.execute("canvas.straighten", &p).unwrap();
            let after = s.doc.canvases[0].clone();
            let case = format!("flip {flip}, a {a:?}, dir {}, target {target:?}: {r}", dir.to_degrees());
            assert!((r["turned"].as_f64().unwrap() - turned).abs() < 1e-9, "{case}");
            assert!((r["angle"].as_f64().unwrap() - (12.0 + turned)).abs() < 1e-9, "{case}");
            assert!((after.angle.to_degrees() - (12.0 + turned)).abs() < 1e-9, "{case}");
            assert_eq!((after.width, after.flip), (before.width, before.flip), "{case}");
            // The image point under `a` stays there; the one under `b` is now in the asked direction.
            let (na, nb) = (at_image(&after, ia), at_image(&after, ib));
            assert!(na.dist(a) < 1e-9, "{case}: a moved to {na:?}");
            let line = nb - na;
            assert!((na.dist(nb) - 25.0).abs() < 1e-9, "{case}");
            let want = target.unwrap_or(0.0_f64).to_radians();
            // Parallel to the asked direction (either way along it).
            assert!((line.x * want.det_sin() - line.y * want.det_cos()).abs() < 1e-9, "{case}: {line:?}");
        }
    }

    #[test]
    fn canvas_straighten_refuses_bad_input_and_is_one_undo_step() {
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": png(400, 200), "width": 80})).unwrap();
        let before = s.doc.canvases.clone();
        for p in [
            json!({"canvas": "Canvas1", "a": [1, 1], "b": [1, 1]}),
            json!({"canvas": "Canvas1", "a": [0, 0], "b": [1, 1], "angle": "level"}),
            json!({"canvas": "Canvas1", "a": [0, 0], "b": [1, 1], "angle": 1e300}),
            json!({"canvas": "Canvas1", "a": [0, 0]}),
            json!({"canvas": "Canvas9", "a": [0, 0], "b": [1, 1]}),
            json!({"a": [0, 0], "b": [1, 1]}),
        ] {
            assert!(s.execute("canvas.straighten", &p).is_err(), "{p}");
            assert_eq!(s.doc.canvases, before, "{p}");
        }
        s.execute("canvas.straighten", &json!({"canvas": "Canvas1", "a": [0, 0], "b": [10, 1], "angle": null})).unwrap();
        assert_ne!(s.doc.canvases, before);
        // The angle stays in (-180, 180] however often it turns.
        for _ in 0..40 {
            s.execute("canvas.straighten", &json!({"canvas": "Canvas1", "a": [0, 0], "b": [1, 0], "angle": 89})).unwrap();
            assert!(s.doc.canvases[0].angle.abs() <= std::f64::consts::PI + 1e-12);
        }
        for _ in 0..41 {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.doc.canvases, before);
    }

    #[test]
    fn straighten_turn_is_the_shorter_way() {
        use super::straighten_turn;
        let deg = |a: f64, b: f64| straighten_turn(a.to_radians(), b.to_radians()).to_degrees();
        for (now, target, want) in [
            (0.0, 0.0, 0.0),
            (5.0, 0.0, -5.0),
            (185.0, 0.0, -5.0),
            (-175.0, 0.0, -5.0),
            (0.0, 90.0, 90.0),
            (0.0, -90.0, 90.0),
            (10.0, 100.0, 90.0),
            (1.0, 92.0, 91.0 - 180.0),
        ] {
            assert!((deg(now, target) - want).abs() < 1e-9, "{now} -> {target}: {}", deg(now, target));
        }
    }

    /// A canvas's world corners as the viewport and URDF export take them.
    fn world_corners(s: &Session, id: u64) -> [cad_values::Vec3; 4] {
        let (vals, _) = s.doc.param_values();
        let c = s.doc.canvases.iter().find(|c| c.id == ObjectId::numbered(id)).unwrap();
        s.doc.canvas_corners(&vals, c, &s.model.state()).unwrap()
    }

    /// An anchored canvas's corners are its sketch's points, so a parameter that moves a point
    /// moves and stretches the image; without the top-left point its height follows the image.
    /// While anchored, its own placement is refused; clearing the anchor gives it back.
    #[test]
    fn an_anchored_canvas_follows_its_sketch_points_and_their_parameters() {
        use cad_values::{Vec2, Vec3};
        use solidcraft_geom::prelude::*;
        let mut s = Session::default();
        s.execute("parameters.add", &json!({"name": "w", "expression": "40 mm"})).unwrap();
        let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        let rect = s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": ["w", 20]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let corner = |k: &str| rect["corners"][k].as_str().unwrap().to_string();
        let id =
            s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 10, "name": "Pic"})).unwrap()["canvas"].as_u64().unwrap();
        let anchor =
            json!({"sketch": sketch, "bottom_left": corner("bottom_left"), "bottom_right": corner("bottom_right"), "top_left": corner("top_left")});
        s.execute("canvas.edit", &json!({"canvas": id, "anchor": anchor})).unwrap();
        let near = |a: Vec3, b: [f64; 3]| (a - Vec3::new(b[0], b[1], b[2])).len() < 1e-6;
        let k = world_corners(&s, id);
        assert!(
            near(k[0], [0.0, 0.0, 0.0]) && near(k[1], [40.0, 0.0, 0.0]) && near(k[2], [40.0, 20.0, 0.0]) && near(k[3], [0.0, 20.0, 0.0]),
            "{k:?}"
        );
        s.execute("parameters.change", &json!({"name": "w", "expression": "60 mm"})).unwrap();
        let k = world_corners(&s, id);
        assert!(near(k[1], [60.0, 0.0, 0.0]) && near(k[2], [60.0, 20.0, 0.0]), "the image stretches with the sketch: {k:?}");
        for (cmd, p) in [
            ("canvas.edit", json!({"canvas": id, "center": [1, 1]})),
            ("canvas.calibrate", json!({"canvas": id, "a": [0, 0], "b": [1, 0], "distance": 2})),
            ("canvas.straighten", json!({"canvas": id, "a": [0, 0], "b": [1, 1]})),
        ] {
            let e = s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains("follows points of a sketch"), "{cmd}: {e}");
        }
        for bad in [
            json!({"sketch": 999_999, "bottom_left": "a", "bottom_right": "b"}),
            json!({"sketch": sketch, "bottom_left": corner("bottom_left"), "bottom_right": "nope"}),
            json!({"sketch": sketch, "bottom_left": corner("bottom_left"), "bottom_right": corner("bottom_left")}),
            json!({"sketch": "x"}),
            json!(7),
        ] {
            assert!(s.execute("canvas.edit", &json!({"canvas": id, "anchor": bad})).is_err(), "{bad}");
        }
        // The image is 2:1, so 30 mm high for 60 mm wide.
        s.execute(
            "canvas.edit",
            &json!({"canvas": id, "anchor": {"sketch": sketch, "bottom_left": corner("bottom_left"), "bottom_right": corner("bottom_right")}}),
        )
        .unwrap();
        assert!(near(world_corners(&s, id)[3], [0.0, 30.0, 0.0]), "{:?}", world_corners(&s, id));
        s.execute("canvas.edit", &json!({"canvas": id, "anchor": null, "center": [1, 1]})).unwrap();
        let c = s.doc.canvases.iter().find(|c| c.id == ObjectId::numbered(id)).unwrap();
        assert!(c.anchor.is_none() && c.center == Vec2::new(1.0, 1.0));
    }

    /// Frame Sketch draws a construction rectangle exactly around the image and anchors the image
    /// to it, so the image stays where it was, turned and mirrored or not.
    #[test]
    fn frame_sketch_anchors_an_image_where_it_lies() {
        use solidcraft_geom::prelude::*;
        for flip in [false, true] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
            let r = s.execute("canvas.decal", &json!({"path": png(40, 20), "face": [20, 15, 10], "width": 20, "angle": 30, "flip": flip})).unwrap();
            let id = r["canvas"].as_u64().unwrap();
            let before = world_corners(&s, id);
            let framed = s.execute("canvas.frame_sketch", &json!({"canvas": id})).unwrap();
            let c = s.doc.canvases.iter().find(|c| c.id == ObjectId::numbered(id)).unwrap();
            let anchor = c.anchor.clone().unwrap();
            assert_eq!(Some(anchor.sketch), framed["sketch"].as_u64());
            assert_eq!(anchor.top_left.as_deref(), framed["top_left"].as_str());
            let after = world_corners(&s, id);
            assert!(before.iter().zip(&after).all(|(a, b)| (*a - *b).len() < 1e-6), "flip {flip}: {before:?} vs {after:?}");
            let sketch = s.doc.sketch(anchor.sketch).unwrap();
            assert_eq!(sketch.curves.iter().filter(|c| c.construction).count(), 4, "four construction sides");
            assert!(s.execute("canvas.frame_sketch", &json!({"canvas": id})).is_err(), "already anchored");
        }
    }

    /// Before a sketch goes, `timeline.dependents` and the dry run of `selection.delete` name the
    /// canvases that take their size and place from it (#24348). Other features name none, nor does
    /// a delete that takes the canvas too.
    #[test]
    fn deleting_a_sketch_says_which_canvases_follow_it() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "name": "Base"})).unwrap();
        let r = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 20})).unwrap();
        let id = r["canvas"].as_u64().unwrap();
        let sketch = s.execute("canvas.frame_sketch", &json!({"canvas": id})).unwrap()["sketch"].as_u64().unwrap();
        if s.active_sketch.is_some() {
            s.execute("sketch.finish", &json!({})).unwrap();
        }
        let name = s.doc.canvases[0].name.clone();
        let deps = s.execute("timeline.dependents", &json!({"feature": sketch})).unwrap();
        assert_eq!((&deps["lost_canvases"], &deps["would_fail"]), (&json!([name]), &json!([])), "{deps}");
        assert!(s.execute("timeline.dependents", &json!({"feature": "Base"})).unwrap().get("lost_canvases").is_none());
        let items = json!([{"type": "feature", "id": sketch}]);
        let dry = s.execute("selection.delete", &json!({"items": items, "dry_run": true})).unwrap();
        assert_eq!(dry["lost_canvases"], json!([name]), "{dry}");
        let both = s.execute("selection.delete", &json!({"items": items, "canvases": [id], "dry_run": true})).unwrap();
        assert!(both.get("lost_canvases").is_none(), "{both}");
        let done = s.execute("selection.delete", &json!({"items": items})).unwrap();
        assert_eq!(done["lost_canvases"], json!([name]), "{done}");
        assert!(s.doc.feature(sketch).is_none() && s.doc.canvases.len() == 1, "the canvas stays");
    }

    /// An image put into the sketch being edited with `frame` gets its rectangle in that sketch,
    /// so a constraint to the sketch's own geometry and a dimension place and size it, while the
    /// sketch stays open; image and rectangle are one undo step. Frame Sketch does the same for an
    /// image already there. Off the sketch's plane, framing is refused and nothing is left behind.
    #[test]
    fn an_image_framed_in_the_open_sketch_follows_its_constraints_and_dimensions() {
        use cad_values::Vec3;
        use solidcraft_geom::prelude::*;
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.line", &json!({"points": [[-50, -50], [-40, -45]]})).unwrap();
        let curves = s.doc.sketch(sketch).unwrap().curves.len();
        let r = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "center": [30, 20], "width": 20, "frame": true})).unwrap();
        let id = r["canvas"].as_u64().unwrap();
        assert_eq!(r["frame"]["sketch"].as_u64(), Some(sketch), "{r}");
        assert_eq!(s.active_sketch, Some(sketch), "the sketch stays open");
        assert_eq!(s.doc.sketch(sketch).unwrap().curves.len(), curves + 4, "four construction sides in the open sketch");
        let near = |a: Vec3, b: [f64; 3]| (a - Vec3::new(b[0], b[1], b[2])).len() < 1e-6;
        let k = world_corners(&s, id);
        assert!(near(k[0], [20.0, 15.0, 0.0]) && near(k[2], [40.0, 25.0, 0.0]), "the image stays where it was put: {k:?}");
        let (bl, br) = (r["frame"]["bottom_left"].as_str().unwrap(), r["frame"]["bottom_right"].as_str().unwrap());
        s.execute("sketch.constraint.coincident", &json!({"a": bl, "b": "origin"})).unwrap();
        let k = world_corners(&s, id);
        assert!(near(k[0], [0.0, 0.0, 0.0]), "its corner is on the sketch's origin: {k:?}");
        let sk = s.doc.sketch(sketch).unwrap();
        let point = |id: &str| sk.points.iter().position(|p| p.id == id).unwrap();
        let ends = (point(bl), point(br));
        let bottom = sk
            .curves
            .iter()
            .find(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Line { a, b } if (a, b) == ends || (b, a) == ends))
            .map(|c| c.id.clone())
            .unwrap();
        s.execute("sketch.dimension", &json!({"entities": [bottom], "value": 30})).unwrap();
        let k = world_corners(&s, id);
        assert!(near(k[0], [0.0, 0.0, 0.0]) && ((k[1] - k[0]).len() - 30.0).abs() < 1e-6, "the dimension stretches it: {k:?}");
        assert_eq!(s.active_sketch, Some(sketch));
        // One undo step for each command since the image: the dimension, the coincidence, then
        // the image and its rectangle together.
        for _ in 0..3 {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert!(s.doc.canvases.is_empty());
        assert_eq!(s.doc.sketch(sketch).unwrap().curves.len(), curves);
        // An image already on the open sketch's plane: Frame Sketch draws into that sketch.
        let id = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 20})).unwrap()["canvas"].as_u64().unwrap();
        assert!(s.active_sketch.is_none(), "standalone insertion finishes the previous sketch");
        s.execute("sketch.edit", &json!({"sketch": sketch})).unwrap();
        let framed = s.execute("canvas.frame_sketch", &json!({"canvas": id})).unwrap();
        assert_eq!(framed["sketch"].as_u64(), Some(sketch), "{framed}");
        assert_eq!(s.doc.sketch(sketch).unwrap().curves.len(), curves + 4);
        // Off its plane: refused, with no image left behind.
        let size = |s: &Session| {
            let sk = s.doc.sketch(sketch).unwrap();
            (s.doc.canvases.len(), sk.points.len(), sk.curves.len(), sk.constraints.len())
        };
        let before = size(&s);
        let e = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XZ", "width": 20, "frame": true})).unwrap_err().to_string();
        assert!(e.contains("does not lie on the plane"), "{e}");
        assert_eq!(size(&s), before);
        assert!(s.execute("canvas.insert", &json!({"path": png(40, 20), "frame": "yes"})).is_err());
        // "auto", as the image tools send it: off the open sketch's plane the image is placed free,
        // on it the image is framed there.
        let free = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XZ", "width": 20, "frame": "auto"})).unwrap();
        assert!(free.get("frame").is_none(), "{free}");
        let framed =
            s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "center": [80, 20], "width": 20, "frame": "auto"})).unwrap();
        assert_eq!(framed["frame"]["sketch"].as_u64(), Some(sketch), "{framed}");
    }

    /// An image framed inside a closed outline of the open sketch (here a 50 mm square) fills that
    /// outline: its corners are the square's, whatever size it was placed at, and no rectangle of
    /// its own is drawn.
    #[test]
    fn an_image_framed_inside_an_outline_fills_it() {
        use cad_values::Vec3;
        use solidcraft_geom::prelude::*;
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [50, 50]})).unwrap();
        let curves = s.doc.sketch(sketch).unwrap().curves.len();
        let r = s.execute("canvas.insert", &json!({"path": png(40, 40), "plane": "XY", "center": [20, 30], "width": 100, "frame": true})).unwrap();
        let id = r["canvas"].as_u64().unwrap();
        assert_eq!(r["frame"]["sketch"].as_u64(), Some(sketch), "{r}");
        assert_eq!(s.doc.sketch(sketch).unwrap().curves.len(), curves, "no rectangle of its own");
        let near = |a: Vec3, b: [f64; 3]| (a - Vec3::new(b[0], b[1], b[2])).len() < 1e-6;
        let k = world_corners(&s, id);
        assert!(
            near(k[0], [0.0, 0.0, 0.0]) && near(k[1], [50.0, 0.0, 0.0]) && near(k[2], [50.0, 50.0, 0.0]) && near(k[3], [0.0, 50.0, 0.0]),
            "the image fills the square: {k:?}"
        );
    }

    #[test]
    fn framed_canvas_commands_continue_the_model_sketch_and_refusals_keep_its_history() {
        for command in ["canvas.insert", "canvas.decal"] {
            for frame in [json!(true), json!("auto")] {
                let mut s = Session::default();
                s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
                let sketch = s.execute("sketch.create", &json!({"plane": {"face": [20, 15, 10]}})).unwrap()["sketch"].as_u64().unwrap();
                s.execute("sketch.line", &json!({"points": [[-40, -30], [-30, -20]]})).unwrap();
                assert!(s.prepare_edit_start(command, &json!({})).unwrap().is_none(), "the image form keeps its sketch receiver");
                let svg =
                    image_file(br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="red"/></svg>"#);
                let mut params = json!({"path": svg, "width": 10, "resolution": 32, "frame": frame});
                if command == "canvas.decal" {
                    params["face"] = json!([20, 15, 10]);
                } else {
                    params["plane"] = json!({"face": [20, 15, 10]});
                }
                assert!(s.prepare_edit_start(command, &params).unwrap().is_none());
                let reply = s.execute(command, &params).unwrap();
                assert_eq!(reply["frame"]["sketch"].as_u64(), Some(sketch), "{command}: {reply}");
                assert_eq!(s.active_sketch, Some(sketch));
                assert!(reply.get("finished_sketch").is_none());
                assert!(s.take_sketch_finish_event().is_none());
                let before = s.doc.to_json();
                let history = (s.undo.len(), s.redo.len());
                params["width"] = json!(0);
                assert!(s.execute(command, &params).is_err());
                assert_eq!(s.doc.to_json(), before);
                assert_eq!((s.undo.len(), s.redo.len()), history);
                assert_eq!(s.active_sketch, Some(sketch));
                assert!(s.take_sketch_finish_event().is_none());
            }
        }
    }

    #[test]
    fn standalone_canvas_commands_finish_the_current_model_sketch() {
        for command in ["canvas.insert", "canvas.decal"] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
            let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
            s.execute("sketch.line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
            let mut params = json!({"path": png(40, 20), "width": 10});
            if command == "canvas.decal" {
                params["face"] = json!([20, 15, 10]);
            }
            let reply = s.execute(command, &params).unwrap();
            assert!(s.active_sketch.is_none());
            assert!(reply.get("finished_sketch").is_some());
            assert_eq!(s.take_sketch_finish_event().unwrap().sketch, sketch);
        }
    }

    #[test]
    fn canvas_framing_finishes_a_sheet_sketch_before_creating_model_geometry() {
        for command in ["canvas.insert", "canvas.decal", "canvas.frame_sketch"] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
            let canvas = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 10})).unwrap()["canvas"].clone();
            let drawing = s.execute("drawing.create", &json!({"name": "Paper"})).unwrap();
            s.execute("drawing.sketch.create", &json!({"owner": drawing["sheets"][0]["id"], "name": "Sheet edit"})).unwrap();
            s.execute("sketch.line", &json!({"points": [[10, 10], [20, 10]]})).unwrap();
            // Focus the Model receiver while the Sheet editor remains open in its view.
            s.model_focus = true;
            let params = match command {
                "canvas.frame_sketch" => json!({"canvas": canvas}),
                "canvas.decal" => json!({"path": png(40, 20), "face": [20, 15, 10], "width": 10, "frame": true}),
                _ => json!({"path": png(40, 20), "plane": "XY", "width": 10, "frame": true}),
            };
            let reply = s.execute(command, &params).unwrap();
            assert_eq!(reply["finished_sketch"], "Sheet edit");
            assert!(s.active_sheet_sketch.is_none());
            assert!(s.active_sketch.is_none(), "the new Model frame is committed, with no overlapping edit");
            assert!(matches!(s.take_sketch_finish_event().unwrap().domain, crate::SketchDomain::Sheet { .. }));
            assert!(s.take_sketch_finish_event().is_none());
        }
    }

    /// An SVG decal is kept as the PNG it draws, at the resolution asked for.
    #[test]
    fn an_svg_decal_is_kept_as_the_png_it_draws() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let svg = image_file(br#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10"><rect width="30" height="10" fill="red"/></svg>"#);
        let r = s.execute("canvas.decal", &json!({"path": svg, "face": [20, 15, 10], "width": 30, "resolution": 300})).unwrap();
        assert_eq!(r["pixels"], json!([300, 100]));
        let c = s.doc.canvases.last().unwrap();
        assert_eq!(c.format, "png");
        assert!(c.bytes().starts_with(b"\x89PNG\r\n\x1a\n"));
        for resolution in [json!(0), json!(5000), json!("big")] {
            assert!(s.execute("canvas.decal", &json!({"path": svg, "face": [20, 15, 10], "resolution": resolution})).is_err(), "{resolution}");
        }
    }

    /// A photo stored on its side with an EXIF orientation shows upright on a canvas and on a decal
    /// (#19112): it replies the size it shows at and is shaped by it, as every viewer shows it, and
    /// it is saved with the turn it shows by. A half turn keeps its shape; a photo with no turn saves
    /// no field.
    #[test]
    fn a_turned_photo_canvas_or_decal_shows_upright_at_its_shape() {
        use crate::drawing_pictures::tests::photo;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 200, "width": 120, "height": 10})).unwrap();
        for (command, place) in [("canvas.insert", json!({"plane": "XY"})), ("canvas.decal", json!({"face": [50, 60, 10]}))] {
            // The photo is 32 x 16 as stored: 60 mm wide, it is 30 mm high as stored and 120 turned.
            for (turn, as_png, pixels, height) in
                [(6, false, [16, 32], 120.0), (8, true, [16, 32], 120.0), (3, false, [32, 16], 30.0), (1, true, [32, 16], 30.0)]
            {
                let mut p = place.clone();
                p["path"] = json!(image_file(&photo(turn, as_png)));
                p["width"] = json!(60);
                let r = s.execute(command, &p).unwrap();
                assert_eq!(r["pixels"], json!(pixels), "{command}, orientation {turn}: {r}");
                let c = s.doc.canvases.last().unwrap();
                assert!((c.height() - height).abs() < 1e-9, "{command}, orientation {turn}: {} mm high", c.height());
                let saved = serde_json::to_value(c).unwrap();
                assert_eq!(saved.get("orientation"), (turn != 1).then(|| json!(turn)).as_ref(), "{command}, orientation {turn}: {saved}");
            }
        }
    }

    /// A design saved before #19112 has no orientation on its canvases: a photo stored on its side
    /// shows as stored, at the shape it was saved with, and is saved again without one, so the
    /// design opens looking exactly as it did. A value outside 1 to 8 shows it as stored too.
    #[test]
    fn an_older_designs_turned_photo_canvas_opens_unchanged() {
        let mut s = Session::default();
        let file = image_file(&crate::drawing_pictures::tests::photo(6, false));
        s.execute("canvas.insert", &json!({"path": file, "plane": "XY", "width": 60})).unwrap();
        let bytes = s.doc.canvases[0].data.clone();
        for (older, why) in [(None, "saved before"), (Some(json!(9)), "out of range"), (Some(json!(0)), "out of range")] {
            let mut design: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
            let canvas = design["canvases"][0].as_object_mut().unwrap();
            canvas.remove("orientation");
            if let Some(value) = &older {
                canvas.insert("orientation".into(), value.clone());
            }
            let mut opened = solidcraft_doc::Document::from_json(&design.to_string()).unwrap();
            opened.canvases[0].data = bytes.clone();
            let c = &opened.canvases[0];
            assert_eq!(c.pixels, [32, 16], "{why}");
            assert!((c.height() - 30.0).abs() < 1e-9, "{why}: as stored, {} mm high", c.height());
            if older.is_none() {
                let saved = serde_json::to_value(c).unwrap();
                assert!(saved.get("orientation").is_none(), "saved again as it was: {saved}");
            }
        }
    }

    #[test]
    fn canvas_replace_image_updates_in_place_and_honors_lock_dimensions_and_undo() {
        use solidcraft_geom::prelude::*;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let frame_a = png(40, 20);
        let frame_b = png(40, 20);
        let frame_tall = png(20, 40);
        let placed = s
            .execute("canvas.decal", &json!({"path": frame_a, "face": [30, 20, 10], "width": 24, "angle": 15, "opacity": 0.85, "name": "CameraFeed"}))
            .unwrap();
        let id = placed["canvas"].as_u64().unwrap();
        let corners_before = world_corners(&s, id);
        let undo_before = s.undo.len();

        // Locked canvas refuses replacement without mutating the document or runtime overrides.
        s.execute("canvas.edit", &json!({"canvas": id, "locked": true})).unwrap();
        let locked_err = s.execute("canvas.replace_image", &json!({"canvas": "CameraFeed", "path": frame_b})).unwrap_err().to_string();
        assert!(locked_err.contains("locked"), "{locked_err}");
        assert!(s.canvas_overrides.is_empty());
        s.execute("canvas.edit", &json!({"canvas": id, "locked": false})).unwrap();

        // Same-dimension persistent replacement preserves id, name, placement, and reports texture reuse.
        let r = s.execute("canvas.replace_image", &json!({"canvas": "CameraFeed", "path": frame_b})).unwrap();
        assert_eq!(r, json!({"canvas": id, "name": "CameraFeed", "width_px": 40, "height_px": 20, "reused_gpu_texture": true}));
        assert_eq!(s.doc.canvases.len(), 1);
        assert_eq!(s.doc.canvases[0].id, ObjectId::numbered(id));
        assert_eq!(s.doc.canvases[0].name, "CameraFeed");
        assert!((s.doc.canvases[0].opacity - 0.85).abs() < 1e-12);
        assert!((s.doc.canvases[0].angle - 15.0_f64.to_radians()).abs() < 1e-12);
        assert_eq!(world_corners(&s, id), corners_before);
        assert_eq!(s.undo.len(), undo_before + 3);

        // Aspect-ratio change with default `preserve_dimensions: true` keeps exact physical corners.
        let r_preserved = s.execute("canvas.replace_image", &json!({"canvas": id, "path": frame_tall})).unwrap();
        assert_eq!(r_preserved["width_px"], json!(20));
        assert_eq!(r_preserved["height_px"], json!(40));
        assert_eq!(r_preserved["reused_gpu_texture"], json!(false));
        assert!(
            world_corners(&s, id).iter().zip(&corners_before).all(|(a, b)| (*a - *b).len() < 1e-9),
            "preserve_dimensions=true must keep world corners"
        );

        // `preserve_dimensions: false` adapts height to the new aspect ratio (24 mm wide, 20x40 -> 48 mm high).
        let r_adapted = s.execute("canvas.replace_image", &json!({"canvas": id, "path": frame_tall, "preserve_dimensions": false})).unwrap();
        assert_eq!(r_adapted["reused_gpu_texture"], json!(true));
        assert!((s.doc.canvases[0].height() - 48.0).abs() < 1e-9, "got {}", s.doc.canvases[0].height());

        // Undo restores the previous image cleanly.
        s.execute("edit.undo", &json!({})).unwrap();
        assert!((s.doc.canvases[0].height() - 12.0).abs() < 1e-9);
    }

    #[test]
    fn canvas_replace_image_transient_keeps_document_clean_and_skips_undo_for_50_frames() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let placed = s.execute("canvas.decal", &json!({"path": png(32, 24), "face": [30, 20, 10], "width": 32, "name": "LiveFeed"})).unwrap();
        let id = placed["canvas"].as_u64().unwrap();
        let saved_doc_json = s.doc.to_json();
        let saved_bytes = s.doc.canvases[0].data.clone();
        s.mark_saved();
        assert!(!s.is_dirty());
        let undo_before = s.undo.len();
        let rev_before = s.revision;

        // 50 consecutive transient swaps with identical dimensions.
        let frame_paths: [String; 2] = [png(32, 24), png(32, 24)];
        for step in 0..50usize {
            let reply = s.execute("canvas.replace_image", &json!({"canvas": "LiveFeed", "path": &frame_paths[step % 2], "transient": true})).unwrap();
            assert_eq!(reply["canvas"], json!(id));
            assert_eq!(reply["width_px"], json!(32));
            assert_eq!(reply["height_px"], json!(24));
            assert_eq!(reply["reused_gpu_texture"], json!(true));
        }
        assert!(!s.is_dirty(), "50 transient replacements must never dirty the design");
        assert_eq!(s.undo.len(), undo_before, "50 transient replacements must not grow undo history");
        assert_eq!(s.revision, rev_before, "transient replacements must not bump design revision or rebuild model/timeline");
        assert_eq!(s.doc.to_json(), saved_doc_json, "saved document remains byte-identical");
        assert_eq!(s.doc.canvases[0].data.as_bytes(), saved_bytes.as_bytes());
        assert!(s.canvas_override(ObjectId::numbered(id)).is_some());

        // Dimension change reports reused_gpu_texture=false, then same new dimension reports true.
        let resized = s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(64, 48), "transient": true})).unwrap();
        assert_eq!(resized["reused_gpu_texture"], json!(false));
        let same_resized = s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(64, 48), "transient": true})).unwrap();
        assert_eq!(same_resized["reused_gpu_texture"], json!(true));
        assert!(!s.is_dirty());
        assert_eq!(s.undo.len(), undo_before);

        // A persistent replacement clears the runtime override.
        let persistent = s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(64, 48), "transient": false})).unwrap();
        assert_eq!(persistent["reused_gpu_texture"], json!(true));
        assert!(s.canvas_override(ObjectId::numbered(id)).is_none());
        assert!(s.is_dirty());
        assert_eq!(s.undo.len(), undo_before + 1);
    }

    #[test]
    fn canvas_replace_image_two_point_anchor_refuses_shape_change_when_preserving_dimensions() {
        use solidcraft_geom::prelude::*;
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let rect = s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 20]})).unwrap();
        let sketch = s.active_sketch.unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sk = s.model.state().sketch(sketch).unwrap().sketch.clone();
        let pt_at =
            |x: f64, y: f64| sk.points.iter().find(|p| (p.pos.x - x).abs() < 1e-6 && (p.pos.y - y).abs() < 1e-6).map(|p| p.id.clone()).unwrap();
        let (bl, br, tl) = (pt_at(0.0, 0.0), pt_at(40.0, 0.0), pt_at(0.0, 20.0));
        assert!(rect.get("curves").is_some());

        let placed = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 40, "name": "Anchored"})).unwrap();
        let id = placed["canvas"].as_u64().unwrap();
        s.execute("canvas.edit", &json!({"canvas": id, "anchor": {"sketch": sketch, "bottom_left": bl, "bottom_right": br}})).unwrap();
        let corners_before = world_corners(&s, id);
        let height_before = (corners_before[3] - corners_before[0]).len();
        assert!((height_before - 20.0).abs() < 1e-6);

        // Same aspect ratio (80x40 vs 40x20) succeeds for both transient and lasting replacements and keeps height & height==None.
        for transient in [true, false] {
            let reply = s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(80, 40), "transient": transient})).unwrap();
            assert_eq!(reply["width_px"], json!(80));
            assert_eq!(reply["height_px"], json!(40));
            assert!(s.doc.canvases[0].height.is_none(), "anchored canvas must never store explicit height");
            let (vals, _) = s.doc.param_values();
            let shown = s.displayed_canvas(&s.doc.canvases[0]);
            let corners = s.doc.canvas_corners(&vals, &shown, &s.model.state()).unwrap();
            assert!(corners.iter().zip(&corners_before).all(|(a, b)| (*a - *b).len() < 1e-6));
        }

        // Different aspect ratio (20x40) with default `preserve_dimensions: true` is refused for both lasting and transient.
        for transient in [true, false] {
            let err = s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(20, 40), "transient": transient})).unwrap_err().to_string();
            assert!(err.contains("preserve_dimensions: false"), "transient={transient}: {err}");
        }

        // `preserve_dimensions: false` adapts a two-point anchored canvas cleanly for both transient and lasting replacements.
        let r_t =
            s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(20, 40), "preserve_dimensions": false, "transient": true})).unwrap();
        assert_eq!(r_t["height_px"], json!(40));
        let (vals, _) = s.doc.param_values();
        let shown_t = s.displayed_canvas(&s.doc.canvases[0]);
        let corners_t = s.doc.canvas_corners(&vals, &shown_t, &s.model.state()).unwrap();
        assert!(((corners_t[3] - corners_t[0]).len() - 80.0).abs() < 1e-6, "transient two-point height must adapt to 80 mm");
        // Lasting `preserve_dimensions: false` also adapts cleanly and keeps `c.height == None`.
        s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(20, 40), "preserve_dimensions": false})).unwrap();
        assert!(s.doc.canvases[0].height.is_none());
        let corners_l = world_corners(&s, id);
        assert!(((corners_l[3] - corners_l[0]).len() - 80.0).abs() < 1e-6);

        // A three-point anchor fixes width and height via `top_left`, so any aspect works with `preserve_dimensions: true` and keeps `c.height == None`.
        s.execute("canvas.edit", &json!({"canvas": id, "anchor": {"sketch": sketch, "bottom_left": bl, "bottom_right": br, "top_left": tl}}))
            .unwrap();
        let three_pt_before = world_corners(&s, id);
        s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(40, 20)})).unwrap();
        assert!(s.doc.canvases[0].height.is_none());
        assert!(world_corners(&s, id).iter().zip(&three_pt_before).all(|(a, b)| (*a - *b).len() < 1e-6));
    }

    #[test]
    fn canvas_replace_image_rolls_back_overrides_on_cancel_and_checkpoint_restore() {
        let mut s = Session::default();
        let placed = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 40, "name": "Feed"})).unwrap();
        let id = ObjectId::numbered(placed["canvas"].as_u64().unwrap());

        // Cancelling a transient replacement rolls back `canvas_overrides` cleanly.
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let cancelled = solidcraft_doc::progress::watch(progress, || {
            s.execute("canvas.replace_image", &json!({"canvas": "Feed", "path": png(64, 32), "transient": true}))
        });
        assert!(matches!(cancelled, Err(crate::EngineError::Cancelled(_))), "{cancelled:?}");
        assert!(s.canvas_override(id).is_none(), "cancelled transient replacement must not stay in canvas_overrides");

        // Establish a real override, then cancel both an overwrite and a reset: the prior override survives.
        s.execute("canvas.replace_image", &json!({"canvas": "Feed", "path": png(64, 32), "transient": true})).unwrap();
        let expected = s.canvas_override(id).cloned().unwrap();
        for p in [json!({"canvas": "Feed", "path": png(80, 40), "transient": true}), json!({"canvas": "Feed", "reset": true})] {
            let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
            progress.cancel();
            let err = solidcraft_doc::progress::watch(progress, || s.execute("canvas.replace_image", &p));
            assert!(matches!(err, Err(crate::EngineError::Cancelled(_))), "{p}: {err:?}");
            assert_eq!(s.canvas_override(id), Some(&expected), "cancelled call {p} must restore previous override");
        }

        // Checkpoint restore (used by `engine.batch` rollback and document switches) restores `canvas_overrides`.
        let cp = s.checkpoint();
        s.execute("canvas.replace_image", &json!({"canvas": "Feed", "path": png(96, 48), "transient": true})).unwrap();
        assert_eq!(s.canvas_override(id).unwrap().pixels, [96, 48]);
        s.restore_checkpoint(cp).unwrap();
        assert_eq!(s.canvas_override(id), Some(&expected));
    }

    #[test]
    fn canvas_replace_image_carries_changes_across_compute_commands_and_accept_commands() {
        let mut s = Session::default();
        let a = ObjectId::numbered(
            s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 40, "name": "A"})).unwrap()["canvas"].as_u64().unwrap(),
        );
        let b = ObjectId::numbered(
            s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 40, "name": "B"})).unwrap()["canvas"].as_u64().unwrap(),
        );
        s.execute("canvas.replace_image", &json!({"canvas": "B", "path": png(32, 16), "transient": true})).unwrap();
        s.mark_saved();
        let undo_before = s.undo.len();

        // 1. Plugin transient replacement on A via `compute_commands` + `accept_commands` shows on A,
        //    leaves B's concurrent live update untouched, and keeps doc clean / undo unchanged.
        let prepared = s
            .scratch()
            .compute_commands(&[("canvas.replace_image".into(), json!({"canvas": "A", "path": png(64, 32), "transient": true}))], None)
            .unwrap();
        s.execute("canvas.replace_image", &json!({"canvas": "B", "path": png(48, 24), "transient": true})).unwrap();
        s.accept_commands(prepared).unwrap();
        assert_eq!(s.canvas_override(a).map(|ov| ov.pixels), Some([64, 32]));
        assert_eq!(s.canvas_override(b).map(|ov| ov.pixels), Some([48, 24]), "untouched live override on B must stay");
        assert!(!s.is_dirty());
        assert_eq!(s.undo.len(), undo_before);

        // 2. Plugin lasting replacement on A clears A's earlier transient override while keeping B's override intact.
        let prepared = s
            .scratch()
            .compute_commands(&[("canvas.replace_image".into(), json!({"canvas": "A", "path": png(80, 40), "transient": false}))], None)
            .unwrap();
        s.accept_commands(prepared).unwrap();
        assert!(s.canvas_override(a).is_none(), "lasting replacement from plugin must clear earlier transient override");
        assert_eq!(s.doc.canvases[0].pixels, [80, 40]);
        assert_eq!(s.canvas_override(b).map(|ov| ov.pixels), Some([48, 24]), "B's override must remain untouched");

        // 3. Plugin `reset: true` on B clears B's transient override cleanly.
        let prepared = s.scratch().compute_commands(&[("canvas.replace_image".into(), json!({"canvas": "B", "reset": true}))], None).unwrap();
        s.accept_commands(prepared).unwrap();
        assert!(s.canvas_override(b).is_none(), "reset from plugin must clear B's transient override");
    }

    #[test]
    fn canvas_replace_image_does_not_evaluate_a_stale_model() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let sketch = s.active_sketch.unwrap();
        let line = s.execute("sketch.line", &json!({"points": [[0, 0], [40, 0]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 40, "name": "Live"})).unwrap();

        s.execute("sketch.edit", &json!({"sketch": sketch})).unwrap();
        s.execute("sketch.drag", &json!({"entity": format!("{line}.end"), "from": [40, 0], "to": [45, 3], "live": true})).unwrap();
        assert!(s.model.is_stale(), "live sketch drag must leave downstream features stale");
        let evals_before = s.evaluations;
        let rev_before = s.revision;

        s.execute("canvas.replace_image", &json!({"canvas": "Live", "path": png(40, 20), "transient": true})).unwrap();
        assert!(s.model.is_stale(), "transient replacement must not evaluate a stale model");
        assert_eq!(s.evaluations, evals_before);
        assert_eq!(s.revision, rev_before);

        s.execute("canvas.replace_image", &json!({"canvas": "Live", "reset": true})).unwrap();
        assert!(s.model.is_stale(), "reset must not evaluate a stale model");
        assert_eq!(s.evaluations, evals_before);
        assert_eq!(s.revision, rev_before);

        // Lasting replacement with different bytes, identical bytes, and identical bytes after a
        // transient override must all stay render-only and never evaluate the stale model.
        let same_path = png(80, 40);
        s.execute("canvas.replace_image", &json!({"canvas": "Live", "path": &same_path, "transient": false})).unwrap();
        assert!(s.model.is_stale(), "lasting replacement with new bytes must not evaluate a stale model");
        assert_eq!(s.evaluations, evals_before);

        s.execute("canvas.replace_image", &json!({"canvas": "Live", "path": &same_path, "transient": false})).unwrap();
        assert!(s.model.is_stale(), "lasting replacement with identical bytes must not evaluate a stale model");
        assert_eq!(s.evaluations, evals_before);

        s.execute("canvas.replace_image", &json!({"canvas": "Live", "path": png(64, 32), "transient": true})).unwrap();
        s.execute("canvas.replace_image", &json!({"canvas": "Live", "path": &same_path, "transient": false})).unwrap();
        assert!(s.model.is_stale(), "lasting identical-bytes replacement dropping a transient override must not evaluate a stale model");
        assert_eq!(s.evaluations, evals_before);
    }

    #[test]
    fn canvas_replace_image_consecutive_transients_preserve_on_screen_height_and_reset_restores_saved() {
        let mut s = Session::default();
        // Saved canvas: 40 mm wide x 20 mm high (40x20 pixels).
        let placed = s.execute("canvas.insert", &json!({"path": png(40, 20), "plane": "XY", "width": 40, "name": "Stream"})).unwrap();
        let id = ObjectId::numbered(placed["canvas"].as_u64().unwrap());
        s.mark_saved();
        let undo_before = s.undo.len();
        let rev_before = s.revision;

        // Transient #1 (`preserve_dimensions: false`): 20x40 -> on-screen height becomes 80 mm.
        s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(20, 40), "preserve_dimensions": false, "transient": true})).unwrap();
        assert!((s.displayed_canvas(&s.doc.canvases[0]).height() - 80.0).abs() < 1e-9);

        // Transient #2 (default `preserve_dimensions: true`): 40x40 -> keeps on-screen height 80 mm, NOT saved 20 mm!
        s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(40, 40), "transient": true})).unwrap();
        assert!(
            (s.displayed_canvas(&s.doc.canvases[0]).height() - 80.0).abs() < 1e-9,
            "second transient with preserve_dimensions=true must keep on-screen height (got {})",
            s.displayed_canvas(&s.doc.canvases[0]).height()
        );

        // `reset: true` drops the transient override and returns cleanly to the saved 40x20 picture (height 20 mm).
        let reset = s.execute("canvas.replace_image", &json!({"canvas": id, "reset": true})).unwrap();
        assert_eq!(reset, json!({"canvas": id, "name": "Stream", "width_px": 40, "height_px": 20, "reused_gpu_texture": false}));
        assert!(s.canvas_override(id).is_none());
        assert!((s.displayed_canvas(&s.doc.canvases[0]).height() - 20.0).abs() < 1e-9);
        assert!(!s.is_dirty());
        assert_eq!(s.undo.len(), undo_before);
        assert_eq!(s.revision, rev_before);

        // Combining `reset: true` with `path` is refused cleanly.
        let both_err = s.execute("canvas.replace_image", &json!({"canvas": id, "path": png(40, 20), "reset": true})).unwrap_err().to_string();
        assert!(both_err.contains("not both"), "{both_err}");
    }
}
