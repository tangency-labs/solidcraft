//! Canvas to Sketch: traces a canvas image into a sketch lying exactly on it.
//!
//! The image is reduced to the requested resolution (512 pixels by default), the drawing is told from the background
//! automatically (Otsu threshold; inverted when the border is dark; when nothing shows on white, the transparent
//! pixels are the background, whatever colour the drawing has), its outlines are found with
//! interpolated marching squares, simplified, and written as lines (straight runs, with sharp
//! corners rebuilt) and cubic Bézier splines (curved runs). Holes stay holes. With `shapes`
//! `simple` an outline is written as the lines, arcs and circles it was drawn with instead
//! ([`cad_geom::outline_shapes`]).
//!
//! A canvas is capped by file size, not by pixel count, so the image's declared width × height
//! is checked before anything is decoded (a small, highly compressible PNG can declare a huge
//! size), and the decoder itself runs under the same limit.

use cad_geom::det::DetMath;
use cad_geom::outline_shapes::{OutlineShape, outline_shapes};
use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_doc::canvas::{Canvas, image_info};
use solidcraft_geom::prelude::*;
use solidcraft_io::Geom2;

use super::CommandSpec;
use crate::params::{bad, str_};
use crate::schema::canvas::{CanvasToSketchParams, CanvasTraced};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const TO_SKETCH_CONTRACT: TypedContract<CanvasToSketchParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("canvas.to_sketch", "Canvas to Sketch", crate::checked!("canvas.to_sketch", to_sketch))
    .begins_edit()
    .icon("canvas")
    .contract(&TO_SKETCH_CONTRACT)
    .output(output_schema_for::<CanvasTraced>)
    .params(concat!(
        "canvas?: id or name (default: the last canvas); name?: the new sketch's name. Traces the canvas image (dark drawing on a light background, ",
        "or the reverse) into a new sketch on the canvas plane, lying exactly on the image: lines, splines and holes. ",
        "at?: [x, y] a point on the canvas plane (mm), or a list of such points; given, only the region joined to each point whose colour is within ",
        "tolerance of the colour there is traced, the regions of all the points together as one sketch; tolerance?: colour difference 0-100 (default 20), with at. ",
        "regions?: [{at: [x, y], tolerance: 0-100}, ...] (1-64 regions) traces regions with independent tolerances; cannot be combined with at or tolerance. ",
        "resolution?: longest working side in pixels, 1-40000000 (default 512); never enlarges the source image; ",
        "shapes?: simple (sharp corners, lines, arcs and circles where the outline follows them, few splines for the rest: a lighter sketch)"
    ))];

const WORK_RES: u32 = 512;
/// The colour tolerance (percent) when `at` is given without one.
const DEFAULT_TOLERANCE: f64 = 20.0;
const MAX_LOOPS: usize = 2000;
/// The smallest outline kept, as a share of the picture.
const MIN_AREA: f64 = 0.0004;
/// The most points `at` takes in one call.
const MAX_REGIONS: usize = 64;
/// The largest image traced, in pixels (decoded as RGBA: 160 MB).
const MAX_PIXELS: u64 = 40_000_000;

fn to_sketch(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.to_sketch";
    if s.active_sketch.is_some() {
        return Err(bad(cmd, "finish the sketch being edited first"));
    }
    let canvas = pick(s, p, cmd)?;
    let bytes = canvas.bytes();
    let (_, [iw, ih]) = image_info(bytes).ok_or_else(|| bad(cmd, "only PNG and JPEG canvases can be traced"))?;
    if u64::from(iw) * u64::from(ih) > MAX_PIXELS {
        return Err(bad(
            cmd,
            format!("the canvas image is {iw} x {ih} pixels; tracing reads at most 40 megapixels, so scale the picture down first"),
        ));
    }
    let region = region_params(p, cmd)?;
    let keep_small_contours = match p.get("keep_small_contours") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        _ => return Err(bad(cmd, "`keep_small_contours` must be a boolean")),
    };
    if keep_small_contours && p.get("regions").is_none_or(Value::is_null) {
        return Err(bad(cmd, "`keep_small_contours` requires `regions`"));
    }
    let simple = match p.get("shapes") {
        None | Some(Value::Null) => false,
        Some(Value::String(shapes)) if shapes == "simple" => true,
        _ => return Err(bad(cmd, "`shapes` must be simple, or left out")),
    };
    let resolution = resolution_params(p, cmd)?;
    let Loaded { w, h, ink, rgba } = load(bytes, canvas.orientation, resolution).ok_or_else(|| bad(cmd, "the canvas image cannot be read"))?;
    // An anchored canvas is traced where its frame shows it: into its sketch's plane, each pixel
    // placed through the frame's corners (stretched, turned and mirrored as shown).
    let anchored = canvas.anchor.as_ref().and_then(|a| {
        let frame = s.doc.canvas_anchor_frame(&canvas, a, &s.model.state()).ok()?;
        let feature = s.doc.feature(a.sketch)?;
        let solidcraft_doc::FeatureKind::Sketch { plane, sketch } = &feature.kind else { return None };
        Some((plane.clone(), sketch.plane_translation.map(|by| (feature.component, by)), frame))
    });
    // Image pixels -> canvas plane: width as the canvas, centred, turned and mirrored like it.
    let sc = match &anchored {
        Some((_, _, [bl, br, _, _])) => (*br - *bl).len() / w as f64,
        None => canvas.width / w as f64,
    };
    let placement = TracePlacement::new(&canvas, anchored.as_ref().map(|(_, _, k)| *k), [w, h]);
    let tf = |q| placement.point(q);
    let whole = region.is_none();
    let (ink, threshold) = match region {
        Some(regions) => {
            // The regions of all the points, together: a pixel is in when any region has it.
            let mut mask = vec![0.0; w * h];
            for (at, tolerance) in regions {
                let [x, y] = placement.pixel(at).ok_or_else(|| bad(cmd, "`at` is outside the canvas image"))?;
                for (m, f) in mask.iter_mut().zip(flood(&rgba, w, h, (x, y), tolerance)) {
                    *m = f64::max(*m, f);
                }
            }
            let count = mask.iter().filter(|v| **v > 0.5).count();
            if count == w * h {
                return Err(bad(cmd, "that region is the whole picture; lower the tolerance or pick a spot inside the shape"));
            }
            (mask, 0.5)
        }
        None => {
            let t = otsu(&ink);
            (ink, t)
        }
    };
    let mut opts = Opts { threshold, keep_raw: simple, ..Opts::default() };
    if keep_small_contours {
        opts.min_area = 0.0;
    }
    let mut loops = trace(&ink, w, h, &opts);
    // A drawing too light to show on white paper still stands out from transparent pixels (#37032).
    if let Some(cover) = (whole && loops.is_empty()).then(|| coverage(&rgba)).flatten() {
        opts.threshold = otsu(&cover);
        loops = trace(&cover, w, h, &opts);
    }
    if loops.is_empty() {
        return Err(bad(
            cmd,
            if p.get("at").is_some_and(|v| !v.is_null()) || p.get("regions").is_some_and(|v| !v.is_null()) {
                "no outline found for that region (it is too small; raise the tolerance or pick a larger shape)"
            } else {
                "no outline found in the image (it needs a drawing that stands out from its background)"
            },
        ));
    }
    let straight = opts.straight_min * w.max(h) as f64;
    let mut geom = Vec::new();
    // Read in the canvas's plane, so a circle of a stretched picture is one only where it shows as one.
    let pixel = f64::max((tf(Vec2::new(1.0, 0.0)) - tf(Vec2::ZERO)).len(), (tf(Vec2::new(0.0, 1.0)) - tf(Vec2::ZERO)).len());
    for l in &loops {
        if simple && let Some(shapes) = outline_shapes(&l.raw.iter().map(|q| tf(*q)).collect::<Vec<_>>(), pixel) {
            geom.extend(shapes.into_iter().map(shape_geom));
            continue;
        }
        let mut cur = l.points.first().copied().unwrap_or_default();
        for seg in segments(l, &opts, straight) {
            match seg {
                Seg::Line(b) => geom.push(Geom2::Line(tf(cur), tf(b))),
                Seg::Cubic(c1, c2, b) => geom.push(Geom2::Spline { pts: vec![tf(cur), tf(c1), tf(c2), tf(b)], control: true, degree: 3 }),
            }
            cur = seg.end();
        }
    }
    let name = str_(p, "name").map(str::to_string).unwrap_or_else(|| s.doc.free_sketch_name(&format!("{} sketch", canvas.name)));
    let (mut plane, offset) = match anchored {
        Some((plane, offset, _)) => (plane, offset),
        None => (canvas.plane.clone(), None),
    };
    // The frame corners are sketch-local. Carry the captured plane and its offset into
    // the trace's component together, so a turned part turns the picture too.
    let translation = match offset {
        Some((owner, by)) if owner != s.active_component => {
            let inverse = solidcraft_doc::mat_inverse(&s.active_component_frame()).ok_or_else(|| bad(cmd, "the target's frame is not invertible"))?;
            let change = solidcraft_doc::mat_mul(&inverse, &s.design_document().component_transform(owner));
            solidcraft_doc::reframe_plane_placements(&mut plane, &change, |_| solidcraft_doc::IDENTITY)?;
            solidcraft_doc::map_plane_ref(&change, &mut plane);
            Some(solidcraft_doc::apply_vector(&change, by))
        }
        Some((_, by)) => Some(by),
        None => None,
    };
    let made = super::sketch::sketch_on_plane_with_translation(s, &json!({ "name": name }), plane, None, translation)?;
    let (id, name) = (made.sketch, made.name);
    let tol = (sc * 0.01).max(1e-6);
    let made = super::sketch::edit_solve(s, &json!({}), cmd, false, |sk, _| {
        let (cs, _) = super::sketch_import::add_geometry(sk, &geom, &|q| q, 1.0, tol)?;
        Ok(cs.len())
    });
    let finish = super::find_command("sketch.finish").ok_or_else(|| bad(cmd, "sketch.finish"))?.run;
    let (curves, info) = match made {
        Ok(v) => v,
        Err(e) => {
            let _ = finish(s, &json!({}));
            return Err(e);
        }
    };
    finish(s, &json!({}))?;
    let holes = loops.iter().filter(|l| l.depth % 2 == 1).count();
    super::sketch_canvas::canvas_reply(
        cmd,
        CanvasTraced { sketch: id, name, canvas: canvas.id, curves, outlines: loops.len() - holes, holes, info, param_warnings: Vec::new() },
    )
}

/// A shape of an outline as sketch geometry.
fn shape_geom(shape: OutlineShape) -> Geom2 {
    match shape {
        OutlineShape::Circle(c, r) => Geom2::Circle(c, r),
        OutlineShape::Line(a, b) => Geom2::Line(a, b),
        OutlineShape::Arc { center: c, from: a, to: b, ccw: true } => Geom2::Arc { c, a, b },
        OutlineShape::Arc { center: c, from: b, to: a, ccw: false } => Geom2::Arc { c, a, b },
        OutlineShape::Cubic(pts) => Geom2::Spline { pts: pts.to_vec(), control: true, degree: 3 },
    }
}

fn pick(s: &Session, p: &Value, cmd: &str) -> Result<Canvas> {
    let all = &s.doc.canvases;
    let found = match p.get("canvas") {
        None | Some(Value::Null) => all.last(),
        Some(key @ (Value::Number(_) | Value::String(_))) => super::sketch_canvas::index_of(s, key, cmd)?.and_then(|i| all.get(i)),
        _ => return Err(bad(cmd, "`canvas` must be an id or a name")),
    };
    found.cloned().ok_or_else(|| {
        bad(cmd, if all.is_empty() { "the design has no canvas (Insert > Canvas first)".to_string() } else { "no such canvas".to_string() })
    })
}

/// A canvas's picture `bytes` decoded under `limits` and turned by its `orientation`, as the canvas
/// shows it (#19112); an error when it can't be read under them or isn't a PNG or JPEG, the only
/// pictures a canvas holds. Tracing and the exports read a canvas's picture through this: tracing
/// at most `MAX_PIXELS`, whatever the header said, and the exports what the view reads.
pub(crate) fn shown_picture(bytes: &[u8], orientation: u8, limits: image::Limits) -> image::ImageResult<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    if !matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)) {
        return Err(image::ImageError::Unsupported(image::error::ImageFormatHint::Unknown.into()));
    }
    reader.limits(limits);
    let mut img = reader.decode()?;
    solidcraft_render::image_orientation::turn(&mut img, orientation);
    Ok(img)
}

fn resolution_params(p: &Value, cmd: &str) -> Result<u32> {
    match p.get("resolution") {
        None | Some(Value::Null) => Ok(WORK_RES),
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=MAX_PIXELS).contains(n))
            .map(|n| n as u32)
            .ok_or_else(|| bad(cmd, "`resolution` must be a whole number from 1 to 40000000")),
    }
}

/// The picture at working size: its size, the ink (below) and each pixel's colour as laid on black
/// paper, with its opacity (0-255 each).
struct Loaded {
    w: usize,
    h: usize,
    ink: Vec<f64>,
    rgba: Vec<[f64; 4]>,
}

/// Independent `regions`, or legacy `at` points sharing `tolerance`: `None` without a pick.
/// Refused when the forms are mixed or a region cannot be read.
fn region_params(p: &Value, cmd: &str) -> Result<Option<Vec<(Vec2, f64)>>> {
    if let Some(regions) = p.get("regions").filter(|v| !v.is_null()) {
        if ["at", "tolerance"].iter().any(|key| p.get(key).is_some_and(|v| !v.is_null())) {
            return Err(bad(cmd, "`regions` cannot be combined with `at` or `tolerance`"));
        }
        let list = regions
            .as_array()
            .filter(|list| !list.is_empty() && list.len() <= MAX_REGIONS)
            .ok_or_else(|| bad(cmd, format!("`regions` takes 1 to {MAX_REGIONS} regions")))?;
        return list
            .iter()
            .map(|region| {
                let at =
                    region.get("at").and_then(crate::params::vec2).ok_or_else(|| bad(cmd, "each region needs an `at` point [x, y] of numbers"))?;
                let tolerance = region
                    .get("tolerance")
                    .and_then(Value::as_f64)
                    .filter(|t| (0.0..=100.0).contains(t))
                    .ok_or_else(|| bad(cmd, "each region needs a `tolerance` number from 0 to 100"))?;
                Ok((at, tolerance))
            })
            .collect::<Result<Vec<_>>>()
            .map(Some);
    }
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => DEFAULT_TOLERANCE,
        Some(v) => v.as_f64().filter(|t| (0.0..=100.0).contains(t)).ok_or_else(|| bad(cmd, "`tolerance` must be a number from 0 to 100"))?,
    };
    let not_points = || bad(cmd, "`at` must be a point [x, y] of numbers, or a list of such points");
    let points = match p.get("at") {
        None | Some(Value::Null) => return Ok(None),
        // A point is [x, y] of numbers (or {x, y}); a list is [[x, y], ...].
        Some(v) => match crate::params::vec2(v) {
            Some(one) => vec![one],
            None => {
                let list = v.as_array().ok_or_else(not_points)?;
                if list.is_empty() || list.len() > MAX_REGIONS {
                    return Err(bad(cmd, format!("`at` takes 1 to {MAX_REGIONS} points")));
                }
                list.iter().map(|q| crate::params::vec2(q).ok_or_else(not_points)).collect::<Result<Vec<_>>>()?
            }
        },
    };
    Ok(Some(points.into_iter().map(|at| (at, tolerance)).collect()))
}

/// An image decoded once at the same working resolution used by `canvas.to_sketch`.
/// Clones share the reduced pixels; preview updates only run the connected-region flood.
#[derive(Clone, Debug)]
pub struct PreparedTrace {
    resolution: u32,
    w: usize,
    h: usize,
    rgba: std::sync::Arc<[[f64; 4]]>,
}

impl PreparedTrace {
    pub const DEFAULT_RESOLUTION: u32 = WORK_RES;
    /// Request every source pixel, still subject to the 40 megapixel decode limit.
    pub const SOURCE_RESOLUTION: u32 = MAX_PIXELS as u32;

    /// Read a PNG or JPEG at the default working resolution, turned by the canvas's `orientation` as
    /// `canvas.to_sketch` reads it, so a preview's pixels are the traced ones.
    pub fn new(bytes: &[u8], orientation: u8) -> Option<Self> {
        Self::with_resolution(bytes, orientation, WORK_RES)
    }

    /// Read once at the requested longest side, without enlarging a smaller source.
    pub fn with_resolution(bytes: &[u8], orientation: u8, resolution: u32) -> Option<Self> {
        let (_, [w, h]) = image_info(bytes)?;
        if !(1..=Self::SOURCE_RESOLUTION).contains(&resolution) || u64::from(w) * u64::from(h) > MAX_PIXELS {
            return None;
        }
        let Loaded { w, h, rgba, .. } = load(bytes, orientation, resolution)?;
        Some(Self { resolution, w, h, rgba: rgba.into() })
    }

    /// The requested limit, used to distinguish cached previews at different resolutions.
    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    /// Width and height of the reduced image.
    pub fn dimensions(&self) -> [usize; 2] {
        [self.w, self.h]
    }

    /// A row-major mask (1 inside, 0 outside), using the command's colour and connectivity rules.
    /// Invalid seeds or tolerances return an empty mask.
    pub fn mask(&self, [x, y]: [usize; 2], tolerance: f64) -> Vec<f64> {
        if x >= self.w || y >= self.h || !(0.0..=100.0).contains(&tolerance) {
            return Vec::new();
        }
        flood(&self.rgba, self.w, self.h, (x, y), tolerance)
    }
}

/// The shared mapping between reduced image pixels and points on a canvas plane.
#[derive(Clone, Debug)]
pub struct TracePlacement {
    frame: Option<[Vec2; 4]>,
    center: Vec2,
    flip: bool,
    sin: f64,
    cos: f64,
    scale: f64,
    width: f64,
    height: f64,
}

impl TracePlacement {
    /// Anchored images use their displayed frame; an image stretched to an explicit height
    /// (`Canvas::height`) uses its own corners, which carry the stretch; other images use the
    /// canvas transform at their pixels' aspect.
    pub fn new(canvas: &Canvas, frame: Option<[Vec2; 4]>, [w, h]: [usize; 2]) -> Self {
        let (sin, cos) = canvas.angle.det_sin_cos();
        let width = w as f64;
        let frame = frame.or_else(|| canvas.height.map(|_| canvas.corners()));
        Self { frame, center: canvas.center, flip: canvas.flip, sin, cos, scale: canvas.width / width, width, height: h as f64 }
    }

    /// The reduced pixel containing a plane point, or `None` outside the image.
    pub fn pixel(&self, q: Vec2) -> Option<[usize; 2]> {
        let (x, y) = if let Some([bl, br, _, tl]) = self.frame {
            let (e1, e2, d) = (br - bl, tl - bl, q - bl);
            let det = e1.x * e2.y - e1.y * e2.x;
            if det.abs() < 1e-12 {
                return None;
            }
            let (u, v) = ((d.x * e2.y - d.y * e2.x) / det, (e1.x * d.y - e1.y * d.x) / det);
            (u * self.width, (1.0 - v) * self.height)
        } else {
            if self.scale <= 0.0 {
                return None;
            }
            let d = q - self.center;
            let (mut u, v) = (d.x * self.cos + d.y * self.sin, -d.x * self.sin + d.y * self.cos);
            if self.flip {
                u = -u;
            }
            ((u + self.width * self.scale / 2.0) / self.scale, (self.height * self.scale / 2.0 - v) / self.scale)
        };
        let (x, y) = (x.floor(), y.floor());
        (x >= 0.0 && y >= 0.0 && x < self.width && y < self.height).then_some([x as usize, y as usize])
    }

    /// A reduced image pixel coordinate (including fractional outline points) on the plane.
    pub fn point(&self, q: Vec2) -> Vec2 {
        if let Some([bl, br, _, tl]) = self.frame {
            let xyz = |p: Vec2| [p.x, p.y, 0.0];
            let [x, y, _] =
                solidcraft_kernel::affine::parallelogram_point(xyz(bl), xyz(br - bl), xyz(tl - bl), q.x / self.width, 1.0 - q.y / self.height);
            return Vec2::new(x, y);
        }
        let mut u = q.x * self.scale - self.width * self.scale / 2.0;
        let v = self.height * self.scale / 2.0 - q.y * self.scale;
        if self.flip {
            u = -u;
        }
        Vec2::new(self.center.x + u * self.cos - v * self.sin, self.center.y + u * self.sin + v * self.cos)
    }
}

/// 1.0 for the pixels joined (4-way) to `seed` whose colour is within `tolerance` percent of the
/// seed's, 0.0 elsewhere. Iterative, one visit per pixel. Colours are compared on white paper and
/// on black, and the larger difference counts: a transparent pixel is like no visible colour.
fn flood(rgba: &[[f64; 4]], w: usize, h: usize, seed: (usize, usize), tolerance: f64) -> Vec<f64> {
    let mut mask = vec![0.0; w * h];
    let Some(&[r0, g0, b0, a0]) = rgba.get(seed.1 * w + seed.0) else { return mask };
    // The largest colour distance is white to black: sqrt(3) * 255.
    let limit = tolerance / 100.0 * 3f64.sqrt() * 255.0;
    let near = |i: usize| {
        rgba.get(i).is_some_and(|&[r, g, b, a]| {
            // `paper` is how much more white paper shows through this pixel than through the seed.
            let close = |paper: f64| ((r - r0 + paper).det_powi(2) + (g - g0 + paper).det_powi(2) + (b - b0 + paper).det_powi(2)).sqrt() <= limit;
            close(a0 - a) && close(0.0)
        })
    };
    let mut stack = vec![(seed.0, seed.1)];
    if let Some(m) = mask.get_mut(seed.1 * w + seed.0) {
        *m = 1.0;
    }
    while let Some((x, y)) = stack.pop() {
        let around = [
            x.checked_sub(1).map(|a| (a, y)),
            (x + 1 < w).then_some((x + 1, y)),
            y.checked_sub(1).map(|b| (x, b)),
            (y + 1 < h).then_some((x, y + 1)),
        ];
        for (nx, ny) in around.into_iter().flatten() {
            let i = ny * w + nx;
            if mask.get(i).is_some_and(|m| *m == 0.0) && near(i) {
                if let Some(m) = mask.get_mut(i) {
                    *m = 1.0;
                }
                stack.push((nx, ny));
            }
        }
    }
    mask
}

/// Ink (0 background … 1 drawing) and each pixel's colour at the requested resolution, row-major,
/// as the canvas shows it ([`shown_picture`], at most `MAX_PIXELS`).
fn load(bytes: &[u8], orientation: u8, resolution: u32) -> Option<Loaded> {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_PIXELS * 4 + (1 << 20));
    let img = shown_picture(bytes, orientation, limits).ok()?.to_rgba8();
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 {
        return None;
    }
    let k = (resolution as f64 / iw.max(ih) as f64).min(1.0);
    let (w, h) = (((iw as f64 * k).round() as u32).max(1), ((ih as f64 * k).round() as u32).max(1));
    let img = if k < 1.0 { image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle) } else { img };
    let rgba: Vec<[f64; 4]> = img
        .pixels()
        .map(|px| {
            let [r, g, b, a] = px.0.map(f64::from);
            [r * a / 255.0, g * a / 255.0, b * a / 255.0, a]
        })
        .collect();
    let mut ink: Vec<f64> = img
        .pixels()
        .map(|px| {
            let [r, g, b, a] = px.0;
            let a = a as f64 / 255.0;
            // Transparent counts as white paper.
            let lum = (0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64) / 255.0 * a + (1.0 - a);
            1.0 - lum
        })
        .collect();
    let (w, h) = (w as usize, h as usize);
    // A dark border means a light drawing on a dark background.
    let mut border = Vec::new();
    for x in 0..w {
        border.extend([ink.get(x), ink.get((h - 1) * w + x)]);
    }
    for y in 0..h {
        border.extend([ink.get(y * w), ink.get(y * w + w - 1)]);
    }
    let border: Vec<f64> = border.into_iter().flatten().copied().collect();
    if !border.is_empty() && border.iter().sum::<f64>() / border.len() as f64 > 0.5 {
        ink.iter_mut().for_each(|v| *v = 1.0 - *v);
    }
    Some(Loaded { w, h, ink, rgba })
}

/// How opaque each pixel is (0 … 1), when enough of the picture is transparent to be its background.
fn coverage(rgba: &[[f64; 4]]) -> Option<Vec<f64>> {
    let cover: Vec<f64> = rgba.iter().map(|px| px[3] / 255.0).collect();
    let clear = cover.iter().filter(|a| **a < 0.5).count();
    (clear > 0 && clear as f64 >= MIN_AREA * cover.len() as f64).then_some(cover)
}

/// The threshold that best splits drawing from background (Otsu), taken halfway between both.
fn otsu(ink: &[f64]) -> f64 {
    let mut hist = [0u64; 256];
    for v in ink {
        if let Some(c) = hist.get_mut(((v * 255.0) as usize).min(255)) {
            *c += 1;
        }
    }
    let total: u64 = hist.iter().sum();
    let sum_all: f64 = hist.iter().enumerate().map(|(i, c)| i as f64 * *c as f64).sum();
    let (mut w0, mut s0, mut best, mut best_t) = (0u64, 0.0, -1.0, 0.5);
    for (t, c) in hist.iter().enumerate() {
        w0 += c;
        if w0 == 0 {
            continue;
        }
        let w1 = total - w0;
        if w1 == 0 {
            break;
        }
        s0 += t as f64 * *c as f64;
        let (m0, m1) = (s0 / w0 as f64, (sum_all - s0) / w1 as f64);
        let var = w0 as f64 * w1 as f64 * (m0 - m1).det_powi(2);
        if var > best {
            best = var;
            best_t = (m0 + m1) / 2.0 / 255.0;
        }
    }
    best_t.clamp(0.15, 0.85)
}

struct Opts {
    threshold: f64,
    blur: usize,
    tolerance: f64,
    min_area: f64,
    corner_angle: f64,
    straight_min: f64,
    /// Whether the outlines keep the points they were found at.
    keep_raw: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { threshold: 0.5, blur: 1, tolerance: 1.0, min_area: MIN_AREA, corner_angle: 50.0, straight_min: 0.04, keep_raw: false }
    }
}

struct Loop {
    points: Vec<Vec2>,
    /// The points it was found at, before any was dropped or moved (empty unless asked for).
    raw: Vec<Vec2>,
    /// How far the original outline strays from each simplified span (px), and the line
    /// through the span's inner samples, used to keep straight spans straight.
    dev: Vec<f64>,
    area: f64,
    depth: usize,
    bbox: [f64; 4],
}

fn blur(g: &[f64], w: usize, h: usize, r: usize) -> Vec<f64> {
    if r == 0 {
        return g.to_vec();
    }
    let pass = |src: &[f64], n: usize, stride: usize, count: usize, step: usize| -> Vec<f64> {
        let mut out = vec![0.0; src.len()];
        let k = (2 * r + 1) as f64;
        for line in 0..count {
            let at = |i: isize| -> f64 {
                let i = i.clamp(0, n as isize - 1) as usize;
                src.get(line * step + i * stride).copied().unwrap_or(0.0)
            };
            let mut sum: f64 = (-(r as isize)..=r as isize).map(&at).sum();
            for i in 0..n {
                if let Some(o) = out.get_mut(line * step + i * stride) {
                    *o = sum / k;
                }
                sum += at(i as isize + r as isize + 1) - at(i as isize - r as isize);
            }
        }
        out
    };
    let rows = pass(g, w, 1, h, w);
    pass(&rows, h, w, w, 1)
}

fn trace(ink: &[f64], w: usize, h: usize, o: &Opts) -> Vec<Loop> {
    let g = blur(ink, w, h, o.blur);
    // A one-pixel empty frame closes every outline.
    let (pw, ph) = (w + 2, h + 2);
    let mut v = vec![0.0; pw * ph];
    for y in 0..h {
        for x in 0..w {
            if let (Some(d), Some(s)) = (v.get_mut((y + 1) * pw + x + 1), g.get(y * w + x)) {
                *d = *s;
            }
        }
    }
    let raw = contours(&v, pw, ph, o.threshold);
    let min_area = (o.min_area * (w * h) as f64).max(1.0);
    let mut loops = Vec::new();
    for pts in raw {
        let pts: Vec<Vec2> = pts.into_iter().map(|q| Vec2::new(q.x - 0.5, q.y - 0.5)).collect();
        if area(&pts).abs() < min_area {
            continue;
        }
        let (simp, dev, lines) = simplify_closed(&pts, o.tolerance.max(0.05), o.blur as f64 + 2.0);
        let simp = sharpen(&simp, &dev, &lines, flat(o), o.blur as f64 + 3.0);
        let a = area(&simp);
        if simp.len() < 3 || a.abs() < 1.0 {
            continue;
        }
        let xs = simp.iter().map(|q| q.x);
        let ys = simp.iter().map(|q| q.y);
        let bbox =
            [xs.clone().fold(f64::MAX, f64::min), ys.clone().fold(f64::MAX, f64::min), xs.fold(f64::MIN, f64::max), ys.fold(f64::MIN, f64::max)];
        loops.push(Loop { points: simp, raw: if o.keep_raw { pts } else { Vec::new() }, dev, area: a, depth: 0, bbox });
        if loops.len() >= MAX_LOOPS {
            break;
        }
    }
    // Nesting depth: how many larger outlines contain it (even: filled, odd: a hole).
    let depths: Vec<usize> = loops
        .iter()
        .enumerate()
        .map(|(i, li)| {
            let q = li.points.first().copied().unwrap_or_default();
            loops
                .iter()
                .enumerate()
                .filter(|(j, lj)| {
                    *j != i
                        && lj.area.abs() > li.area.abs()
                        && q.x >= lj.bbox[0]
                        && q.x <= lj.bbox[2]
                        && q.y >= lj.bbox[1]
                        && q.y <= lj.bbox[3]
                        && inside(q, &lj.points)
                })
                .count()
        })
        .collect();
    for (l, d) in loops.iter_mut().zip(depths) {
        l.depth = d;
    }
    loops
}

/// Interpolated marching squares: closed outlines at `t`, in grid coordinates.
fn contours(v: &[f64], w: usize, h: usize, t: f64) -> Vec<Vec<Vec2>> {
    use std::collections::HashMap;
    let at = |x: usize, y: usize| v.get(y * w + x).copied().unwrap_or(0.0);
    let frac = |a: f64, b: f64| if (b - a).abs() < 1e-12 { 0.5 } else { (t - a) / (b - a) };
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut pos: HashMap<usize, Vec2> = HashMap::new();
    for y in 0..h.saturating_sub(1) {
        for x in 0..w.saturating_sub(1) {
            let (a, b, c, d) = (at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1));
            let idx = (usize::from(a > t) << 3) | (usize::from(b > t) << 2) | (usize::from(c > t) << 1) | usize::from(d > t);
            let centre = (a + b + c + d) / 4.0 > t;
            // Edges: 0 top, 1 right, 2 bottom, 3 left.
            let segs: &[(u8, u8)] = match idx {
                1 | 14 => &[(3, 2)],
                2 | 13 => &[(2, 1)],
                3 | 12 => &[(3, 1)],
                4 | 11 => &[(0, 1)],
                6 | 9 => &[(0, 2)],
                7 | 8 => &[(0, 3)],
                5 if centre => &[(0, 3), (2, 1)],
                5 => &[(0, 1), (3, 2)],
                10 if centre => &[(0, 1), (3, 2)],
                10 => &[(0, 3), (2, 1)],
                _ => &[],
            };
            for &(e1, e2) in segs {
                let mut keys = [0usize; 2];
                for (slot, e) in keys.iter_mut().zip([e1, e2]) {
                    let (k, p) = match e {
                        0 => ((y * w + x) * 2, Vec2::new(x as f64 + frac(a, b), y as f64)),
                        2 => (((y + 1) * w + x) * 2, Vec2::new(x as f64 + frac(d, c), (y + 1) as f64)),
                        3 => ((y * w + x) * 2 + 1, Vec2::new(x as f64, y as f64 + frac(a, d))),
                        _ => ((y * w + x + 1) * 2 + 1, Vec2::new((x + 1) as f64, y as f64 + frac(b, c))),
                    };
                    pos.entry(k).or_insert(p);
                    *slot = k;
                }
                adj.entry(keys[0]).or_default().push(keys[1]);
                adj.entry(keys[1]).or_default().push(keys[0]);
            }
        }
    }
    let mut keys: Vec<usize> = adj.keys().copied().collect();
    keys.sort_unstable();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for start in keys {
        if !seen.insert(start) {
            continue;
        }
        let mut lp = vec![start];
        let (mut prev, mut cur) = (usize::MAX, start);
        for _ in 0..adj.len() + 1 {
            let Some(n) = adj.get(&cur) else { break };
            let next = match (n.first(), n.get(1)) {
                (Some(&a), Some(&b)) => {
                    if a != prev {
                        a
                    } else {
                        b
                    }
                }
                (Some(&a), None) => a,
                _ => break,
            };
            if next == start || !seen.insert(next) {
                break;
            }
            lp.push(next);
            (prev, cur) = (cur, next);
        }
        if lp.len() >= 3 {
            out.push(lp.iter().filter_map(|k| pos.get(k).copied()).collect());
        }
    }
    out
}

fn area(p: &[Vec2]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

fn inside(q: Vec2, p: &[Vec2]) -> bool {
    let n = p.len();
    let mut c = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (p[i], p[j % n]);
        if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
        j = i;
    }
    c
}

fn seg_dist(q: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let l2 = d.x * d.x + d.y * d.y;
    if l2 == 0.0 {
        return q.dist(a);
    }
    let u = (((q.x - a.x) * d.x + (q.y - a.y) * d.y) / l2).clamp(0.0, 1.0);
    q.dist(a + d * u)
}

/// Douglas–Peucker on an open chain: the indices kept.
fn dp_open(p: &[Vec2], eps: f64) -> Vec<usize> {
    let n = p.len();
    if n < 3 {
        return (0..n).collect();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0, n - 1)];
    while let Some((i, j)) = stack.pop() {
        let (mut best, mut bi) = (-1.0, 0);
        for k in i + 1..j {
            let d = seg_dist(p[k], p[i], p[j]);
            if d > best {
                best = d;
                bi = k;
            }
        }
        if best > eps && bi > 0 {
            keep[bi] = true;
            stack.push((i, bi));
            stack.push((bi, j));
        }
    }
    keep.iter().enumerate().filter(|(_, k)| **k).map(|(i, _)| i).collect()
}

type Line2 = Option<(Vec2, Vec2)>;

/// Simplified closed outline, with each span's straightness (the original samples away from
/// its ends against the line through the first and last of them) and that line.
fn simplify_closed(p: &[Vec2], eps: f64, margin: f64) -> (Vec<Vec2>, Vec<f64>, Vec<Line2>) {
    let n = p.len();
    if n < 5 {
        return (p.to_vec(), vec![f64::INFINITY; n], vec![None; n]);
    }
    let p0 = p[0];
    let far = (0..n).max_by(|a, b| p[*a].dist(p0).total_cmp(&p[*b].dist(p0))).unwrap_or(0);
    let a = dp_open(&p[..=far], eps);
    let mut tail = p[far..].to_vec();
    tail.push(p0);
    let b: Vec<usize> = dp_open(&tail, eps).into_iter().map(|i| far + i).collect();
    let mut idx: Vec<usize> = a[..a.len().saturating_sub(1)].iter().chain(&b[..b.len().saturating_sub(1)]).copied().collect();
    idx.dedup_by(|x, y| p[*x % n].dist(p[*y % n]) < 1e-6);
    if idx.len() > 1 && p[idx[0] % n].dist(p[idx[idx.len() - 1] % n]) < 1e-6 {
        idx.pop();
    }
    let m = idx.len();
    let mut dev = Vec::with_capacity(m);
    let mut lines = Vec::with_capacity(m);
    for k in 0..m {
        let (i, j) = (idx[k] % n, idx[(k + 1) % m] % n);
        let (a, b) = (p[i], p[j]);
        let span: Vec<usize> = if j > i { (i + 1..j).collect() } else { (i + 1..n).chain(0..j).collect() };
        let inner: Vec<Vec2> = span.iter().map(|q| p[*q]).filter(|q| q.dist(a).min(q.dist(b)) > margin).collect();
        match (inner.first(), inner.last()) {
            (Some(&s), Some(&e)) if inner.len() >= 2 && s.dist(e) > 1.0 => {
                let d = e - s;
                let len = (d.x * d.x + d.y * d.y).sqrt();
                dev.push(inner.iter().map(|r| ((r.x - s.x) * d.y - (r.y - s.y) * d.x).abs() / len).fold(0.0, f64::max));
                lines.push(Some((s, e)));
            }
            _ => {
                dev.push(f64::INFINITY);
                lines.push(None);
            }
        }
    }
    (idx.iter().map(|i| p[*i % n]).collect(), dev, lines)
}

fn intersect((p1, p2): (Vec2, Vec2), (p3, p4): (Vec2, Vec2)) -> Option<Vec2> {
    let d = (p1.x - p2.x) * (p3.y - p4.y) - (p1.y - p2.y) * (p3.x - p4.x);
    if d.abs() < 1e-9 {
        return None;
    }
    let a = p1.x * p2.y - p1.y * p2.x;
    let b = p3.x * p4.y - p3.y * p4.x;
    Some(Vec2::new((a * (p3.x - p4.x) - (p1.x - p2.x) * b) / d, (a * (p3.y - p4.y) - (p1.y - p2.y) * b) / d))
}

/// A corner between two straight spans moves to where their lines meet (blur rounds it).
fn sharpen(p: &[Vec2], dev: &[f64], lines: &[Line2], flat: f64, reach: f64) -> Vec<Vec2> {
    let n = p.len();
    let mut out = p.to_vec();
    for i in 0..n {
        let a = (i + n - 1) % n;
        if let (Some(&da), Some(&di), Some(Some(la)), Some(Some(li))) = (dev.get(a), dev.get(i), lines.get(a), lines.get(i))
            && da <= flat
            && di <= flat
            && let Some(q) = intersect(*la, *li)
            && q.dist(p[i]) <= reach
        {
            out[i] = q;
        }
    }
    out
}

fn flat(o: &Opts) -> f64 {
    (o.tolerance * 0.35).max(0.3)
}

#[derive(Clone, Copy)]
enum Seg {
    Line(Vec2),
    Cubic(Vec2, Vec2, Vec2),
}

impl Seg {
    fn end(&self) -> Vec2 {
        match *self {
            Seg::Line(b) | Seg::Cubic(_, _, b) => b,
        }
    }
}

/// The outline as lines (long straight spans) and cubic Béziers through the other vertices,
/// G1 where they meet a line or each other, kinked at sharp corners.
fn segments(l: &Loop, o: &Opts, straight: f64) -> Vec<Seg> {
    let p = &l.points;
    let n = p.len();
    let len: Vec<f64> = (0..n).map(|i| p[(i + 1) % n].dist(p[i])).collect();
    let fl = flat(o);
    let line: Vec<bool> = (0..n).map(|i| len[i] >= straight && l.dev.get(i).is_none_or(|d| *d <= fl)).collect();
    let sharp: Vec<bool> = (0..n)
        .map(|i| {
            let (u, v) = (p[i] - p[(i + n - 1) % n], p[(i + 1) % n] - p[i]);
            (u.x * v.y - u.y * v.x).det_atan2(u.x * v.x + u.y * v.y).abs().to_degrees() > o.corner_angle
        })
        .collect();
    let unit = |v: Vec2| {
        let l = (v.x * v.x + v.y * v.y).sqrt();
        if l > 0.0 { v * (1.0 / l) } else { Vec2::ZERO }
    };
    // The direction at vertex i for the curve on span `seg` (i or i - 1).
    let tangent = |i: usize, seg: usize| -> Vec2 {
        if sharp[i] {
            return p[(seg + 1) % n] - p[seg];
        }
        let other = if seg == i { (i + n - 1) % n } else { i };
        if line[other] {
            return p[(other + 1) % n] - p[other];
        }
        p[(i + 1) % n] - p[(i + n - 1) % n]
    };
    (0..n)
        .map(|i| {
            let j = (i + 1) % n;
            if line[i] {
                return Seg::Line(p[j]);
            }
            // Handles a third of the span long: no overshoot or loops between unequal spans.
            let k = len[i] / 3.0;
            Seg::Cubic(p[i] + unit(tangent(i, i)) * k, p[j] - unit(tangent(j, i)) * k, p[j])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use serde_json::json;
    use solidcraft_doc::FeatureKind;
    use solidcraft_geom::prelude::*;
    use solidcraft_sketch::CurveKind;

    use crate::Session;
    use crate::tests::image_file;

    /// A white 200x100 picture with a black ring (outer r 40, inner r 15) and a black square.
    fn drawing() -> image::RgbaImage {
        let mut img = image::RgbaImage::from_pixel(200, 100, image::Rgba([255, 255, 255, 255]));
        for (x, y, px) in img.enumerate_pixels_mut() {
            let d = ((x as f64 - 50.0).det_powi(2) + (y as f64 - 50.0).det_powi(2)).sqrt();
            if (15.0..40.0).contains(&d) || ((120..180).contains(&x) && (20..80).contains(&y)) {
                *px = image::Rgba([0, 0, 0, 255]);
            }
        }
        img
    }

    /// [`drawing`] as a PNG file.
    fn picture() -> String {
        let mut out = std::io::Cursor::new(Vec::new());
        drawing().write_to(&mut out, image::ImageFormat::Png).unwrap();
        image_file(&out.into_inner())
    }

    /// The reply names the sketch as the design holds it: a name is trimmed, and a blank one is
    /// numbered like any new sketch.
    #[test]
    fn the_reply_names_the_sketch_as_the_design_holds_it() {
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": picture(), "plane": "XY", "width": 100, "center": [10, 5], "name": "Pic"})).unwrap();
        let padded = s.execute("canvas.to_sketch", &json!({"name": "  Trace  "})).unwrap();
        assert_eq!(padded["name"], json!("Trace"), "{padded}");
        let blank = s.execute("canvas.to_sketch", &json!({"name": "   "})).unwrap();
        let held = blank["sketch"].as_u64().and_then(|id| s.doc.feature(id)).map(|f| f.name.clone());
        assert_eq!(blank["name"].as_str(), held.as_deref(), "{blank}");
        assert_ne!(blank["name"], json!("   "), "{blank}");
    }

    #[test]
    fn canvas_becomes_a_sketch_on_it() {
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": picture(), "plane": "XY", "width": 100, "center": [10, 5], "name": "Pic"})).unwrap();
        let r = s.execute("canvas.to_sketch", &json!({})).unwrap();
        assert_eq!(r["outlines"], 2, "{r}");
        assert_eq!(r["holes"], 1, "{r}");
        assert!(s.active_sketch.is_none());
        let id = r["sketch"].as_u64().unwrap();
        let ss = s.model.state().sketch(id).unwrap().clone();
        // Ring (40, 15 px at 0.5 mm/px) and the 60x60 px square (30x30 mm, from x 60 to 90).
        let mut areas: Vec<f64> = ss.profiles.iter().map(|p| p.area).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        let ring = std::f64::consts::PI * (20.0f64.det_powi(2) - 7.5f64.det_powi(2));
        assert!(areas.iter().any(|a| (a - ring).abs() < ring * 0.03), "{areas:?}");
        assert!(areas.iter().any(|a| (a - 900.0).abs() < 900.0 * 0.03), "{areas:?}");
        // One undo step removes it again.
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.find_feature("Pic sketch").is_none());
        assert!(s.execute("canvas.to_sketch", &json!({"canvas": "nope"})).is_err());
    }

    /// A session with a 100 mm wide canvas of a `size` x `size` picture whose pixels `colour` gives.
    fn painted(size: u32, colour: impl Fn(u32, u32) -> [u8; 4]) -> Session {
        let img = image::RgbaImage::from_fn(size, size, |x, y| image::Rgba(colour(x, y)));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": image_file(&out.into_inner()), "plane": "XY", "width": 100})).unwrap();
        s
    }

    const CLEAR: [u8; 4] = [0; 4];
    const WHITE: [u8; 4] = [255; 4];
    const BLACK: [u8; 4] = [0, 0, 0, 255];

    /// The curves of the sketch a reply names, by kind: lines, arcs, circles, others.
    fn kinds(s: &Session, r: &serde_json::Value) -> [usize; 4] {
        let FeatureKind::Sketch { sketch, .. } = &s.doc.feature(r["sketch"].as_u64().unwrap()).unwrap().kind else { panic!("{r}") };
        let mut n = [0; 4];
        for c in &sketch.curves {
            n[match c.kind {
                CurveKind::Line { .. } => 0,
                CurveKind::Arc { .. } => 1,
                CurveKind::Circle { .. } => 2,
                _ => 3,
            }] += 1;
        }
        n
    }

    /// #18423: a 40 x 24 mm plate with a 6 mm hole, as a 600 x 400 picture 60 mm wide, is four lines
    /// and a circle, where it was splines at every corner and round the hole.
    #[test]
    fn simple_shapes_trace_a_plate_as_lines_and_a_circle() {
        let plate = |x: u32, y: u32| {
            let hole = (f64::from(x) + 0.5 - 220.0).det_powi(2) + (f64::from(y) + 0.5 - 200.0).det_powi(2) < 900.0;
            if (100..500).contains(&x) && (80..320).contains(&y) && !hole { BLACK } else { WHITE }
        };
        let img = image::RgbaImage::from_fn(600, 400, |x, y| image::Rgba(plate(x, y)));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        let path = image_file(&out.into_inner());
        for resolution in [512, 600] {
            let mut s = Session::default();
            s.execute("canvas.insert", &json!({"path": path, "plane": "XY", "width": 60})).unwrap();
            let r = s.execute("canvas.to_sketch", &json!({"shapes": "simple", "resolution": resolution})).unwrap();
            assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(1)), "{r}");
            assert_eq!(kinds(&s, &r), [4, 0, 1, 0], "{resolution}");
            let mut a: Vec<f64> = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().profiles.iter().map(|p| p.area).collect();
            a.sort_by(f64::total_cmp);
            let hole = std::f64::consts::PI * 9.0;
            // The sides within 0.05 mm of 40 and 24, the diameter within 0.05 mm of 6.
            assert!(a.len() == 2 && (a[0] - hole).abs() < 0.5 && (a[1] - (960.0 - hole)).abs() < 3.0, "{resolution}: {a:?}");
            // Without the choice the sketch is what it was.
            let plain = s.execute("canvas.to_sketch", &json!({})).unwrap();
            assert!(kinds(&s, &plain)[3] > 10, "{:?}", kinds(&s, &plain));
        }
    }

    /// A disc that a leaf bites into: its edge, most of a circle between two thin spikes, is one arc.
    #[test]
    fn simple_shapes_keep_most_of_a_circle_as_one_arc() {
        let bitten = |x: u32, y: u32| {
            let (x, y) = (f64::from(x) + 0.5 - 200.0, f64::from(y) + 0.5 - 200.0);
            let t = (x + 48.0) / 97.0;
            let half = 97.0 * (std::f64::consts::PI * t).det_sin();
            let leaf = (0.0..1.0).contains(&t) && y - 137.0 > -0.32 * half * (1.3 - t) && y - 137.0 < 0.22 * half;
            if x.det_powi(2) + y.det_powi(2) < 154.0 * 154.0 && !leaf { BLACK } else { WHITE }
        };
        let mut s = painted(400, bitten);
        let r = s.execute("canvas.to_sketch", &json!({"shapes": "simple"})).unwrap();
        let FeatureKind::Sketch { sketch, .. } = &s.doc.feature(r["sketch"].as_u64().unwrap()).unwrap().kind else { panic!("{r}") };
        // 154 pixels of a quarter of a millimetre.
        let rim = sketch
            .curves
            .iter()
            .filter(|c| match c.kind {
                CurveKind::Arc { c, a, .. } => sketch.point(c).zip(sketch.point(a)).is_some_and(|(c, a)| ((c - a).len() - 38.5).abs() < 0.1),
                _ => false,
            })
            .count();
        assert_eq!(rim, 1, "{:?}", kinds(&s, &r));
    }

    /// A round part of a canvas stretched to twice its height shows as an ellipse, and is traced as
    /// one; a rounded bar keeps its sides and gets arcs for its ends.
    #[test]
    fn simple_shapes_follow_what_the_canvas_shows() {
        let bar = |x: u32, y: u32| {
            let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let end = (x - 200.0).abs() - 80.0;
            if (y - 200.0).det_powi(2) + end.max(0.0).det_powi(2) < 1600.0 { BLACK } else { WHITE }
        };
        let mut s = painted(400, bar);
        let r = s.execute("canvas.to_sketch", &json!({"shapes": "simple"})).unwrap();
        assert_eq!(kinds(&s, &r), [2, 2, 0, 0]);
        // 160 x 80 pixels between half circles of 40, a quarter of a millimetre each.
        let area = 40.0 * 20.0 + std::f64::consts::PI * 100.0;
        assert!(areas(&s, &r).iter().any(|a| (a - area).abs() < area * 0.01), "{:?}", areas(&s, &r));
        let disc = |x: u32, y: u32| if (f64::from(x) - 199.5).det_powi(2) + (f64::from(y) - 199.5).det_powi(2) < 10000.0 { BLACK } else { WHITE };
        let mut s = painted(400, disc);
        let canvas = s.doc.canvases[0].id;
        let r = s.execute("canvas.to_sketch", &json!({"shapes": "simple"})).unwrap();
        assert_eq!(kinds(&s, &r), [0, 0, 1, 0]);
        s.execute("canvas.edit", &json!({"canvas": canvas, "height": 200})).unwrap();
        let r = s.execute("canvas.to_sketch", &json!({"shapes": "simple"})).unwrap();
        let [lines, arcs, circles, splines] = kinds(&s, &r);
        assert!((lines, arcs, circles) == (0, 0, 0) && splines <= 12, "{:?}", kinds(&s, &r));
        for shapes in [json!("round"), json!(1), json!(true)] {
            assert!(s.execute("canvas.to_sketch", &json!({"shapes": shapes})).is_err(), "{shapes}");
        }
    }

    /// Transparent pixels are the background whatever colour the drawing has (#37032): a square on
    /// them, half as wide as the 100 mm canvas, is one 50 x 50 mm outline, traced whole or picked.
    /// The 1200 pixel pictures are reduced to the working size first.
    #[test]
    fn a_drawing_of_any_colour_on_transparency_is_traced() {
        for size in [200, 1200] {
            for colour in [WHITE, [255, 255, 0, 255], [128, 128, 128, 255], BLACK] {
                let middle = size / 4..size / 4 * 3;
                let mut s = painted(size, |x, y| if middle.contains(&x) && middle.contains(&y) { colour } else { CLEAR });
                for params in [json!({}), json!({"at": [0.0, 0.0]})] {
                    let r = s.execute("canvas.to_sketch", &params).unwrap_or_else(|e| panic!("{size} {colour:?} {params}: {e}"));
                    assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{size} {colour:?} {params}: {r}");
                    let a = areas(&s, &r);
                    assert!(a.len() == 1 && (a[0] - 2500.0).abs() < 2500.0 * 0.03, "{size} {colour:?} {params}: {a:?}");
                }
            }
        }
    }

    /// A black outline round a white fill, on transparency, keeps tracing as the outline: the dark
    /// drawing decides, and the white inside it stays a hole.
    #[test]
    fn a_dark_outline_with_a_white_fill_on_transparency_keeps_its_hole() {
        let within = |x: u32, y: u32, edge: u32| (edge..200 - edge).contains(&x) && (edge..200 - edge).contains(&y);
        let mut s = painted(200, |x, y| match (within(x, y, 60), within(x, y, 50)) {
            (true, _) => WHITE,
            (_, true) => BLACK,
            _ => CLEAR,
        });
        let r = s.execute("canvas.to_sketch", &json!({})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(1)), "{r}");
    }

    /// Dark specks too small to be an outline do not hide a white square on transparency.
    #[test]
    fn dark_specks_do_not_hide_a_white_drawing_on_transparency() {
        let mut s = painted(200, |x, y| match ((50..150).contains(&x) && (50..150).contains(&y), x % 20 == 5 && y % 20 == 5) {
            (true, true) => BLACK,
            (true, false) => WHITE,
            _ => CLEAR,
        });
        let r = s.execute("canvas.to_sketch", &json!({})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
        let a = areas(&s, &r);
        assert!(a.len() == 1 && (a[0] - 2500.0).abs() < 2500.0 * 0.03, "{a:?}");
    }

    /// A white drawing that fills most of the picture's border is traced, not the transparent strip
    /// beside it: 150 of 200 columns are 75 x 100 mm.
    #[test]
    fn a_white_drawing_on_the_border_is_traced_not_the_transparency() {
        let mut s = painted(200, |x, _| if x < 150 { WHITE } else { CLEAR });
        let r = s.execute("canvas.to_sketch", &json!({})).unwrap();
        let a = areas(&s, &r);
        assert!(a.len() == 1 && (a[0] - 7500.0).abs() < 7500.0 * 0.03, "{a:?}");
    }

    /// A pick tells any colour from the transparent pixels round it: a small black square, a faint
    /// black one, and a white one beside a black one.
    #[test]
    fn a_pick_on_transparency_finds_dark_faint_and_white_shapes() {
        let square = |x: u32, y: u32, half: u32| (100 - half..100 + half).contains(&x) && (100 - half..100 + half).contains(&y);
        let mut s = painted(200, |x, y| if square(x, y, 4) { BLACK } else { CLEAR });
        let small = json!({"regions": [{"at": [0.0, 0.0], "tolerance": 0}], "keep_small_contours": true});
        let r = s.execute("canvas.to_sketch", &small).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
        let mut s = painted(200, |x, y| if square(x, y, 50) { [0, 0, 0, 20] } else { CLEAR });
        let r = s.execute("canvas.to_sketch", &json!({"at": [0.0, 0.0], "tolerance": 0})).unwrap();
        let a = areas(&s, &r);
        assert!(a.len() == 1 && (a[0] - 2500.0).abs() < 2500.0 * 0.03, "{a:?}");
        // White from x 20 to 80 and black from x 120 to 180, both y 70 to 130: 30 x 30 mm each.
        let mut s = painted(200, |x, y| match ((70..130).contains(&y), x) {
            (true, 20..80) => WHITE,
            (true, 120..180) => BLACK,
            _ => CLEAR,
        });
        for x in [-25.0, 25.0] {
            let r = s.execute("canvas.to_sketch", &json!({"at": [x, 0.0]})).unwrap();
            let a = areas(&s, &r);
            assert!(a.len() == 1 && (a[0] - 900.0).abs() < 900.0 * 0.03, "{x}: {a:?}");
        }
    }

    /// A blank picture still has no outline, transparent or white.
    #[test]
    fn a_blank_picture_has_no_outline() {
        for colour in [CLEAR, WHITE, [255, 255, 255, 100]] {
            let e = painted(200, |_, _| colour).execute("canvas.to_sketch", &json!({})).unwrap_err().to_string();
            assert!(e.contains("no outline found in the image"), "{colour:?}: {e}");
        }
    }

    /// A white 200x100 PNG with a red disc (centre 50, 50; radius 30) holding a darker red disc
    /// (radius 12), and a blue square (x 120 to 180, y 20 to 80).
    fn shapes() -> String {
        let mut img = image::RgbaImage::from_pixel(200, 100, image::Rgba([255, 255, 255, 255]));
        for (x, y, px) in img.enumerate_pixels_mut() {
            let d = ((x as f64 - 50.0).det_powi(2) + (y as f64 - 50.0).det_powi(2)).sqrt();
            if d < 12.0 {
                *px = image::Rgba([200, 0, 0, 255]);
            } else if d < 30.0 {
                *px = image::Rgba([255, 0, 0, 255]);
            } else if (120..180).contains(&x) && (20..80).contains(&y) {
                *px = image::Rgba([0, 0, 255, 255]);
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        image_file(&out.into_inner())
    }

    /// Where image pixel (x, y) of `shapes()` lies on the plane, for the canvas placed below
    /// (100 mm wide, centred at [10, 5]: half a millimetre a pixel).
    fn at(x: f64, y: f64) -> serde_json::Value {
        json!([10.0 + x * 0.5 - 50.0, 5.0 + 25.0 - y * 0.5])
    }

    fn placed() -> Session {
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": shapes(), "plane": "XY", "width": 100, "center": [10, 5], "name": "Pic"})).unwrap();
        s
    }

    fn areas(s: &Session, r: &serde_json::Value) -> Vec<f64> {
        let ss = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        let mut a: Vec<f64> = ss.profiles.iter().map(|p| p.area).collect();
        a.sort_by(|a, b| a.total_cmp(b));
        a
    }

    #[test]
    fn a_picked_colour_region_is_traced_alone() {
        let mut s = placed();
        // The red disc, both reds (tolerance 20): one loop, the blue square left out.
        let r = s.execute("canvas.to_sketch", &json!({"at": at(75.0, 50.0), "tolerance": 20})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
        let disc = std::f64::consts::PI * 15.0f64.det_powi(2);
        let a = areas(&s, &r);
        assert_eq!(a.len(), 1, "{a:?}");
        assert!((a[0] - disc).abs() < disc * 0.05, "{a:?} vs {disc}");
        // The default tolerance reads the same.
        let r = s.execute("canvas.to_sketch", &json!({"at": at(75.0, 50.0)})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
        // The blue square alone.
        let r = s.execute("canvas.to_sketch", &json!({"at": at(150.0, 50.0)})).unwrap();
        let a = areas(&s, &r);
        assert!(a.len() == 1 && (a[0] - 900.0).abs() < 900.0 * 0.05, "{a:?}");
    }

    #[test]
    fn several_picked_regions_are_traced_into_one_sketch() {
        let mut s = placed();
        // The disc and the square, two separate regions: both outlines, in one sketch.
        let r = s.execute("canvas.to_sketch", &json!({"at": [at(75.0, 50.0), at(150.0, 50.0)]})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(2), Some(0)), "{r}");
        let (disc, square) = (std::f64::consts::PI * 15.0f64.det_powi(2), 900.0);
        let a = areas(&s, &r);
        assert_eq!(a.len(), 2, "{a:?}");
        assert!((a[0] - disc).abs() < disc * 0.05 && (a[1] - square).abs() < square * 0.05, "{a:?}");
        // The same point twice, or a point in each shade of the disc, is still one region.
        let r = s.execute("canvas.to_sketch", &json!({"at": [at(75.0, 50.0), at(75.0, 50.0), at(50.0, 50.0)], "tolerance": 0})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
    }

    #[test]
    fn regions_keep_independent_tolerances_and_share_one_sketch() {
        let mut s = placed();
        let before = s.doc.features.len();
        let r = s
            .execute(
                "canvas.to_sketch",
                &json!({"regions": [
                    {"at": at(75.0, 50.0), "tolerance": 0},
                    {"at": at(150.0, 50.0), "tolerance": 20}
                ]}),
            )
            .unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(2), Some(1)), "{r}");
        assert_eq!(s.doc.features.len(), before + 1);
        let r = s
            .execute(
                "canvas.to_sketch",
                &json!({"regions": [
                    {"at": at(75.0, 50.0), "tolerance": 20},
                    {"at": at(150.0, 50.0), "tolerance": 0}
                ]}),
            )
            .unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(2), Some(0)), "{r}");
        let legacy = s.execute("canvas.to_sketch", &json!({"at": [at(75.0, 50.0), at(150.0, 50.0)], "tolerance": 20})).unwrap();
        assert_eq!(areas(&s, &r), areas(&s, &legacy));
    }

    /// The new input form keeps the old tracing policy and does not rewrite saved sketches.
    #[test]
    fn equal_region_tolerances_keep_legacy_geometry_and_saved_sketches() {
        let mut s = placed();
        let legacy = s.execute("canvas.to_sketch", &json!({"at": [at(75.0, 50.0), at(150.0, 50.0)], "tolerance": 20})).unwrap();
        let old_id = legacy["sketch"].as_u64().unwrap();
        let old_kind = serde_json::to_value(&s.doc.feature(old_id).unwrap().kind).unwrap();
        let old_areas = areas(&s, &legacy);
        let independent = s
            .execute(
                "canvas.to_sketch",
                &json!({"regions": [
                    {"at": at(75.0, 50.0), "tolerance": 20},
                    {"at": at(150.0, 50.0), "tolerance": 20}
                ]}),
            )
            .unwrap();
        for field in ["curves", "outlines", "holes"] {
            assert_eq!(legacy[field], independent[field], "{field}");
        }
        assert_eq!(old_areas, areas(&s, &independent));
        assert_eq!(old_kind, serde_json::to_value(&s.doc.feature(old_id).unwrap().kind).unwrap());
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(old_kind, serde_json::to_value(&reopened.doc.feature(old_id).unwrap().kind).unwrap());
        assert_eq!(old_areas, areas(&reopened, &legacy));
        assert_eq!(areas(&s, &independent), areas(&reopened, &independent));
    }

    #[test]
    fn small_contour_retention_is_opt_in_for_explicit_regions() {
        let mut img = image::RgbaImage::from_pixel(512, 256, image::Rgba([255, 255, 255, 255]));
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            if ((50..150).contains(&x) && (50..150).contains(&y) && !((90..95).contains(&x) && (90..95).contains(&y)))
                || ((300..305).contains(&x) && (50..55).contains(&y))
            {
                *pixel = image::Rgba([0, 0, 0, 255]);
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let path = crate::tests::image_file(png.get_ref());
        let regions = json!([{"at":[-176,48],"tolerance":0},{"at":[46,76],"tolerance":0}]);
        let run = |params| {
            let mut session = crate::Session::default();
            session.execute("canvas.insert", &json!({"path":path,"width":512})).unwrap();
            session.execute("canvas.to_sketch", &params).unwrap()
        };
        let legacy = run(json!({"at":[[-176,48],[46,76]],"tolerance":0}));
        let omitted = run(json!({"regions":regions}));
        let disabled = run(json!({"regions":regions,"keep_small_contours":false}));
        let enabled = run(json!({"regions":regions,"keep_small_contours":true}));
        assert_eq!((legacy["outlines"].as_u64(), legacy["holes"].as_u64()), (Some(1), Some(0)));
        assert_eq!(omitted, legacy);
        assert_eq!(disabled, omitted);
        assert_eq!((enabled["outlines"].as_u64(), enabled["holes"].as_u64()), (Some(2), Some(1)));
    }

    #[test]
    fn touching_picked_regions_make_one_outline() {
        let mut s = placed();
        // At tolerance 0 the bright ring and the darker centre are two regions that touch:
        // together one solid disc, with no hole between them.
        let r = s.execute("canvas.to_sketch", &json!({"at": [at(75.0, 50.0), at(50.0, 50.0)], "tolerance": 0})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
        let disc = std::f64::consts::PI * 15.0f64.det_powi(2);
        let a = areas(&s, &r);
        assert!(a.len() == 1 && (a[0] - disc).abs() < disc * 0.05, "{a:?}");
    }

    #[test]
    fn one_point_in_a_list_or_alone_reads_the_same() {
        let mut s = placed();
        let alone = s.execute("canvas.to_sketch", &json!({"at": at(150.0, 50.0)})).unwrap();
        let listed = s.execute("canvas.to_sketch", &json!({"at": [at(150.0, 50.0)]})).unwrap();
        let object = s.execute("canvas.to_sketch", &json!({"at": {"x": at(150.0, 50.0)[0], "y": at(150.0, 50.0)[1]}})).unwrap();
        assert_eq!(areas(&s, &alone), areas(&s, &listed));
        assert_eq!(areas(&s, &alone), areas(&s, &object));
    }

    #[test]
    fn tolerance_decides_whether_a_darker_shade_joins() {
        let mut s = placed();
        // Tolerance 0: only the bright ring, with the darker centre a hole.
        let r = s.execute("canvas.to_sketch", &json!({"at": at(75.0, 50.0), "tolerance": 0})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(1)), "{r}");
        // Tolerance 20: both shades, a solid disc.
        let r = s.execute("canvas.to_sketch", &json!({"at": at(75.0, 50.0), "tolerance": 20})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
    }

    #[test]
    fn picking_the_background_keeps_the_shapes_as_holes() {
        let mut s = placed();
        let r = s.execute("canvas.to_sketch", &json!({"at": at(5.0, 5.0), "tolerance": 5})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(2)), "{r}");
    }

    #[test]
    fn a_pick_that_selects_nothing_useful_is_refused() {
        let mut s = placed();
        let e = s.execute("canvas.to_sketch", &json!({"at": [1000, 1000]})).unwrap_err().to_string();
        assert!(e.contains("outside the canvas image"), "{e}");
        // One bad point among good ones refuses the call.
        let e = s.execute("canvas.to_sketch", &json!({"at": [at(75.0, 50.0), [1000, 1000]]})).unwrap_err().to_string();
        assert!(e.contains("outside the canvas image"), "{e}");
        let e = s.execute("canvas.to_sketch", &json!({"at": at(75.0, 50.0), "tolerance": 100})).unwrap_err().to_string();
        assert!(e.contains("whole picture"), "{e}");
        assert!(s.doc.find_feature("Pic sketch").is_none(), "nothing is added");
    }

    #[test]
    fn without_a_pick_the_whole_picture_is_traced_as_before() {
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": picture(), "plane": "XY", "width": 100, "center": [10, 5], "name": "Pic"})).unwrap();
        let plain = s.execute("canvas.to_sketch", &json!({})).unwrap();
        let null = s.execute("canvas.to_sketch", &json!({"at": null, "tolerance": null})).unwrap();
        for r in [&plain, &null] {
            assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(2), Some(1)), "{r}");
        }
        assert_eq!(areas(&s, &plain), areas(&s, &null));
    }

    #[test]
    fn prepared_preview_uses_the_trace_pixels_and_colour_rule() {
        let s = placed();
        let canvas = &s.doc.canvases[0];
        let preview = super::PreparedTrace::new(canvas.bytes(), canvas.orientation).unwrap();
        assert_eq!(preview.dimensions(), [200, 100]);
        let ring = preview.mask([75, 50], 0.0);
        let disc = preview.mask([75, 50], 20.0);
        assert_eq!((ring[50 * 200 + 50], disc[50 * 200 + 50]), (0.0, 1.0));
        assert_eq!((ring[50 * 200 + 150], disc[50 * 200 + 150]), (0.0, 0.0));
        assert!(preview.mask([usize::MAX, usize::MAX], 20.0).is_empty());
        assert!(preview.mask([50, 50], f64::NAN).is_empty());
        assert!(preview.mask([50, 50], 101.0).is_empty());
        let mut canvas = canvas.clone();
        canvas.flip = true;
        canvas.angle = 0.7;
        let frame = [super::Vec2::new(5.0, 7.0), super::Vec2::new(-5.0, 10.0), super::Vec2::new(-3.0, 30.0), super::Vec2::new(7.0, 27.0)];
        for frame in [None, Some(frame)] {
            let placement = super::TracePlacement::new(&canvas, frame, preview.dimensions());
            for pixel in [[0, 0], [199, 99], [75, 50]] {
                let q = super::Vec2::new(pixel[0] as f64 + 0.5, pixel[1] as f64 + 0.5);
                assert_eq!(placement.pixel(placement.point(q)), Some(pixel));
            }
            assert!(placement.pixel(super::Vec2::new(f64::NAN, 0.0)).is_none());
        }
    }

    #[test]
    fn prepared_preview_keeps_the_512_pixel_limit() {
        let img = image::RgbaImage::from_pixel(1024, 256, image::Rgba([20, 40, 60, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        assert_eq!(super::PreparedTrace::new(out.get_ref(), 1).unwrap().dimensions(), [512, 128]);
    }

    #[test]
    fn requested_resolution_preserves_source_pixels_without_upscaling() {
        let img = image::RgbaImage::from_pixel(1280, 640, image::Rgba([20, 40, 60, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        for (resolution, dimensions) in
            [(512, [512, 256]), (1024, [1024, 512]), (2048, [1280, 640]), (super::PreparedTrace::SOURCE_RESOLUTION, [1280, 640])]
        {
            let prepared = super::PreparedTrace::with_resolution(out.get_ref(), 1, resolution).unwrap();
            assert_eq!(prepared.dimensions(), dimensions);
            assert_eq!(prepared.resolution(), resolution);
        }
        assert!(super::PreparedTrace::with_resolution(out.get_ref(), 1, 0).is_none());
        assert!(super::PreparedTrace::with_resolution(out.get_ref(), 1, u32::MAX).is_none());
        for value in [json!(0), json!(-1), json!(1.5), json!(40000001), json!("1024")] {
            assert!(super::resolution_params(&json!({"resolution": value}), "canvas.to_sketch").is_err());
        }
        assert_eq!(super::resolution_params(&json!({}), "canvas.to_sketch").unwrap(), 512);
        assert_eq!(super::resolution_params(&json!({"resolution": null}), "canvas.to_sketch").unwrap(), 512);
    }

    #[test]
    fn hostile_region_params_never_panic() {
        let mut s = placed();
        let bad = [
            json!({"at": "here"}),
            json!({"at": [1]}),
            json!({"at": {"x": 1}}),
            json!({"at": []}),
            json!({"at": [[1, 2], "x"]}),
            json!({"at": [[1, 2], [3]]}),
            json!({"at": [[[1, 2]]]}),
            json!({"at": vec![[1, 2]; 65]}),
            json!({"at": at(75.0, 50.0), "tolerance": -1}),
            json!({"at": at(75.0, 50.0), "tolerance": 101}),
            json!({"at": at(75.0, 50.0), "tolerance": "high"}),
            json!({"tolerance": [1]}),
        ];
        for p in bad {
            assert!(s.execute("canvas.to_sketch", &p).is_err(), "{p}");
        }
        for p in [
            json!({"at": [1e308, -1e308]}),
            json!({"at": [-1e-320, 1e-320]}),
            json!({"at": [0, 0], "tolerance": 0}),
            json!({"at": [-40, 30], "tolerance": 1e-300}),
        ] {
            let _ = s.execute("canvas.to_sketch", &p);
        }
        assert!(s.active_sketch.is_none());
    }

    #[test]
    fn independent_regions_keep_legacy_defaults_and_refuse_mixed_forms() {
        let cmd = "canvas.to_sketch";
        let legacy = super::region_params(&json!({"at": [[1, 2], [3, 4]]}), cmd).unwrap().unwrap();
        let independent =
            super::region_params(&json!({"regions": [{"at": [1, 2], "tolerance": 20}, {"at": [3, 4], "tolerance": 20}]}), cmd).unwrap().unwrap();
        assert_eq!(legacy, independent);
        assert!(super::region_params(&json!({"regions": null}), cmd).unwrap().is_none());
        for p in [
            json!({"regions": []}),
            json!({"regions": vec![json!({"at": [1, 2], "tolerance": 20}); 65]}),
            json!({"regions": [{"at": [1, 2]}]}),
            json!({"regions": [{"at": [1], "tolerance": 20}]}),
            json!({"regions": [{"at": [1, 2], "tolerance": -1}]}),
            json!({"regions": [{"at": [1, 2], "tolerance": 101}]}),
            json!({"regions": [{"at": [1, 2], "tolerance": "high"}]}),
            json!({"regions": [{"at": [1, 2], "tolerance": 20}], "at": [1, 2]}),
            json!({"regions": [{"at": [1, 2], "tolerance": 20}], "tolerance": 20}),
        ] {
            assert!(super::region_params(&p, cmd).is_err(), "{p}");
        }
        assert_eq!(super::WORK_RES, 512);
    }

    /// A PNG header declaring a 100 000 x 100 000 image (no pixel data) is refused from its
    /// declared size, before any decoding.
    #[test]
    fn huge_declared_images_are_refused_before_decoding() {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(100_000u32.to_be_bytes());
        b.extend(100_000u32.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": image_file(&b), "width": 100})).unwrap();
        let e = s.execute("canvas.to_sketch", &json!({})).unwrap_err().to_string();
        assert!(e.contains("40 megapixels"), "{e}");
        assert!(s.doc.features.is_empty(), "nothing is added");
    }

    /// A picture stored on its side with an EXIF orientation is traced as its canvas shows it,
    /// upright (#19112): [`drawing`] stored 200 x 100 with orientation 6 shows 100 x 200, the ring
    /// above the square, so the outlines run taller than wide. The region preview reads the same
    /// upright pixels.
    /// [`drawing`] 100 mm wide at (10, 5), stretched to 100 mm high (its pixels' aspect gives
    /// 50): its square, pixels x 120..180 and y 20..80, shows at x 20..50 and y -25..35. A pick
    /// on it traces it there, where the stretched image is drawn, not at the pixels' aspect (y
    /// -10..20).
    #[test]
    fn a_stretched_picture_is_traced_where_it_is_drawn() {
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": picture(), "plane": "XY", "width": 100, "center": [10, 5], "name": "Pic"})).unwrap();
        s.execute("canvas.edit", &json!({"canvas": "Pic", "height": 100})).unwrap();
        let [bl, _, tr, _] = s.doc.canvases[0].corners();
        assert!((bl.y + 45.0).abs() < 1e-9 && (tr.y - 55.0).abs() < 1e-9, "{bl:?} {tr:?}");
        let r = s.execute("canvas.to_sketch", &json!({"at": [30.0, 5.0], "tolerance": 20})).unwrap();
        assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{r}");
        let ss = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        // the first point is the sketch origin
        let xs: Vec<f64> = ss.sketch.points.iter().skip(1).map(|p| p.pos.x).collect();
        let ys: Vec<f64> = ss.sketch.points.iter().skip(1).map(|p| p.pos.y).collect();
        let lo = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = |v: &[f64]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        // within a pixel: 0.5 mm across, 1 mm up
        let near = |got: f64, want: f64, pixel: f64| (got - want).abs() <= pixel;
        assert!(near(lo(&xs), 20.0, 0.5) && near(hi(&xs), 50.0, 0.5), "x {} .. {}", lo(&xs), hi(&xs));
        assert!(near(lo(&ys), -25.0, 1.0) && near(hi(&ys), 35.0, 1.0), "y {} .. {}", lo(&ys), hi(&ys));
    }

    #[test]
    fn a_turned_picture_is_traced_as_its_canvas_shows_it() {
        let img = drawing();
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, img.width(), img.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        // A big-endian TIFF block whose IFD0 has one entry: Orientation (0x0112) = 6.
        let exif = [b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06".as_slice(), &[0; 6]].concat();
        writer.write_chunk(png::chunk::ChunkType(*b"eXIf"), &exif).unwrap();
        writer.write_image_data(img.as_raw()).unwrap();
        writer.finish().unwrap();
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": image_file(&out), "plane": "XY", "width": 50})).unwrap();
        let canvas = &s.doc.canvases[0];
        assert_eq!(super::PreparedTrace::new(canvas.bytes(), canvas.orientation).unwrap().dimensions(), [100, 200]);
        let r = s.execute("canvas.to_sketch", &json!({})).unwrap();
        assert_eq!((&r["outlines"], &r["holes"]), (&json!(2), &json!(1)), "{r}");
        let ss = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        let extent =
            |values: Vec<f64>| values.iter().copied().fold(f64::NEG_INFINITY, f64::max) - values.iter().copied().fold(f64::INFINITY, f64::min);
        let points = &ss.sketch.points;
        let wide = extent(points.iter().map(|p| p.pos.x).collect());
        let high = extent(points.iter().map(|p| p.pos.y).collect());
        // 80 by 170 pixels of drawing at 0.5 mm a pixel.
        assert!(high > 1.5 * wide, "upright: {wide} mm wide, {high} mm high");
    }
}
