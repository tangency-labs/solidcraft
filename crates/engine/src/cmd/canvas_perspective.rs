//! Straighten a photo taken at an angle (#39296): four corners of a rectangle of known size in a
//! canvas's picture lay the whole picture flat, true to size in the rectangle's plane.
//!
//! The command only keeps the corners and the size ([`CanvasPerspective`]). The picture itself is
//! worked out where a canvas's picture is read ([`shown_picture`]), so it is never stored twice,
//! follows later corners, and the photo comes back with `corners: null`.

use cad_values::Vec2;
use image::{DynamicImage, Rgba, RgbaImage};
use serde_json::Value;
use solidcraft_doc::canvas::{Canvas, CanvasPerspective, FARTHEST, MAX_STRAIGHTENED_PIXELS, Straightened};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use super::canvas_sketch::{TracePlacement, turned_picture};
use super::sketch_canvas::{canvas_reply, find, refuse_anchored, refuse_locked};
use crate::params::bad;
use crate::schema::canvas::{CanvasPerspectiveStraightened, CanvasStraightenPerspectiveParams, picture_corners, width_problem};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<CanvasStraightenPerspectiveParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "canvas.straighten_perspective",
    "Straighten Canvas Perspective",
    crate::checked!("canvas.straighten_perspective", straighten_perspective),
)
.icon("canvas")
.contract(&CONTRACT)
.output(output_schema_for::<CanvasPerspectiveStraightened>)
.params(concat!(
    "canvas: id or name; corners: [[x, y], [x, y], [x, y], [x, y]] the corners of a rectangle in a photo taken at an angle, in pixels of the picture as ",
    "shown (from its top-left corner, y down), one after another round the rectangle, the first two along its width | null (takes the straightening back); ",
    "width, height: the rectangle's true size (a length in the design's unit or an expression, read once), with corners. Lays the photo flat in the rectangle's plane, true to size, its width ",
    "along the canvas's bottom edge; the rectangle stays where it is on the canvas. The photo stays in the design. Only right for things lying in the ",
    "rectangle's plane: parts that stand above it come out in the wrong place. Lens distortion is not corrected: take the photo from further away → ",
    "matrix (nine numbers by rows, the last 1: from pixels to mm, x along the width and y up from the first corner), pick_precision_mm (how far a corner ",
    "moves when the click is half a pixel off in both x and y)"
))];

/// Corners nearer to each other than this, in pixels, are refused.
const LEAST_APART: f64 = 10.0;

fn straighten_perspective(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "canvas.straighten_perspective";
    let i = find(s, p, cmd)?;
    refuse_locked(s, i, cmd)?;
    refuse_anchored(s, i, cmd)?;
    let corners = match p.get("corners") {
        None => return Err(bad(cmd, "give `corners`: four points [x, y] of the picture, or null to take the straightening back")),
        Some(Value::Null) => None,
        Some(v) => Some(picture_corners(v).map_err(|why| bad(cmd, format!("`corners` {why}")))?),
    };
    let old = s.doc.canvases.get(i).ok_or_else(|| bad(cmd, "canvas"))?;
    let mut new = old.clone();
    let reply = match corners {
        None => take_back(&mut new),
        Some(corners) => {
            let [width, height] = [side(s, p, "width", cmd)?, side(s, p, "height", cmd)?];
            lay_flat(&mut new, corners, width, height).map_err(|why| bad(cmd, why))?
        }
    };
    if !(new.width > 1e-6 && new.width < 1e7 && new.height() < 1e7 && new.center.x.is_finite() && new.center.y.is_finite()) {
        return Err(bad(cmd, "the straightened canvas size is outside the supported range"));
    }
    let c = s.doc_mut().canvases.get_mut(i).ok_or_else(|| bad(cmd, "canvas"))?;
    *c = new;
    canvas_reply(cmd, reply)
}

/// The rectangle's true `width` or `height`, in mm.
fn side(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<f64> {
    let (mm, _) = super::sketch::length_expr(s, p, key, cmd)?;
    if mm > 1e-6 && mm < 1e7 { Ok(mm) } else { Err(bad(cmd, format!("`{key}` {}", width_problem(mm)))) }
}

/// `c` with its photo laid flat by `corners` of a rectangle `width` x `height` mm, or why not.
fn lay_flat(c: &mut Canvas, corners: [Vec2; 4], width: f64, height: f64) -> std::result::Result<CanvasPerspectiveStraightened, String> {
    let [w, h] = c.photo_pixels();
    if u64::from(w) * u64::from(h) > MAX_STRAIGHTENED_PIXELS {
        return Err(format!("the canvas image is {w} x {h} pixels; straightening reads at most 40 megapixels, so scale the picture down first"));
    }
    if !corners.iter().all(|p| (0.0..=f64::from(w)).contains(&p.x) && (0.0..=f64::from(h)).contains(&p.y)) {
        return Err(format!("the four corners must lie in the picture, which is {w} x {h} pixels"));
    }
    let mut rest = corners.as_slice();
    while let Some((p, others)) = rest.split_first() {
        if others.iter().any(|q| p.dist(*q) < LEAST_APART) {
            return Err("Two corners are too close together.".into());
        }
        rest = others;
    }
    let (width_before, height_before) = c.perspective.as_ref().map_or((c.width, c.height), |p| (p.width_before, p.height_before));
    let perspective = CanvasPerspective { corners, width, height, width_before, height_before };
    let flat = perspective.straightened([w, h]).ok_or("The four corners must form a shape without a dent.")?;
    let before = c.clone();
    (c.width, c.height, c.perspective) = (flat.width(), None, Some(perspective));
    keep_in_place(&before, c, &flat);

    let mut warnings = Vec::new();
    if flat.cut {
        warnings.push(format!("the ground more than {FARTHEST} times as far away as the far side of the rectangle is left out"));
    }
    if flat.kept_resolution < 1.0 {
        let percent = (flat.kept_resolution * 100.0).floor();
        warnings.push(format!("the straightened picture would be larger than 40 megapixels: it has {percent} % of the photo's resolution"));
    }
    let half = Vec2::new(0.5, 0.5);
    let [[a, b, c1], [d, e, f], [g, h1, i]] = flat.to_plane.matrix();
    Ok(CanvasPerspectiveStraightened {
        canvas: c.id,
        pixels: flat.pixels,
        width_mm: Some(width),
        height_mm: Some(height),
        matrix: Some([a, b, c1, d, e, f, g, h1, i]),
        pick_precision_mm: corners.iter().filter_map(|p| flat.to_plane.error_at(*p, half)).reduce(f64::max),
        warnings,
        param_warnings: Vec::new(),
    })
}

/// `c` as its photo was taken, at the size it had before it was straightened. One that is not
/// straightened stays as it is.
fn take_back(c: &mut Canvas) -> CanvasPerspectiveStraightened {
    if let Some(perspective) = c.perspective.take() {
        let mut flat = c.clone();
        (c.width, c.height) = (perspective.width_before, perspective.height_before);
        if let Some(straightened) = perspective.straightened(c.photo_pixels()) {
            flat.perspective = Some(perspective);
            keep_in_place(&flat, c, &straightened);
        }
    }
    CanvasPerspectiveStraightened {
        canvas: c.id,
        pixels: c.shown_pixels(),
        width_mm: None,
        height_mm: None,
        matrix: None,
        pick_precision_mm: None,
        warnings: Vec::new(),
        param_warnings: Vec::new(),
    }
}

/// Moves `new` so that the middle of `flat`'s rectangle lies where `before` shows it.
fn keep_in_place(before: &Canvas, new: &mut Canvas, flat: &Straightened) {
    let Some(middle) = flat.middle() else { return };
    let on_plane = |c: &Canvas| {
        let shown = c.straightened().map_or(Some(middle), |now| now.picture_point(middle))?;
        Some(TracePlacement::new(c, None, c.shown_pixels().map(|v| v as usize)).point(shown))
    };
    // Where the canvas does not show that part of the photo, it keeps its own middle.
    if let (Some(was), Some(is)) = (on_plane(before), on_plane(new)) {
        new.center += was - is;
    }
}

/// `canvas`'s picture as it shows, read under `limits`: turned by its orientation and, when it was
/// taken at an angle, laid flat. Tracing and the exports read a canvas's picture through this.
pub(crate) fn shown_picture(canvas: &Canvas, limits: image::Limits) -> image::ImageResult<DynamicImage> {
    let photo = turned_picture(canvas.bytes(), canvas.orientation, limits)?;
    Ok(match canvas.straightened() {
        Some(flat) => DynamicImage::ImageRgba8(lay_out(&photo.into_rgba8(), &flat, flat.pixels)),
        None => photo,
    })
}

/// The straightened picture of `canvas` for the view, at most `longest` pixels on a side; `None`
/// when it is not straightened or its photo can't be read. It takes a while for a large photo:
/// call it off the window's thread.
#[must_use]
pub fn straightened_view(canvas: &Canvas, longest: u32) -> Option<RgbaImage> {
    let flat = canvas.straightened()?;
    let photo = turned_picture(canvas.bytes(), canvas.orientation, image::Limits::default()).ok()?;
    let [w, h] = flat.pixels;
    if w.max(h) <= longest {
        return Some(lay_out(&photo.into_rgba8(), &flat, flat.pixels));
    }
    // Both pictures smaller by the same factor, so that no pixels are skipped between them.
    let smaller = |v: u32| ((u64::from(v) * u64::from(longest) / u64::from(w.max(h))) as u32).max(1);
    let photo = photo.thumbnail_exact(smaller(photo.width()), smaller(photo.height()));
    Some(lay_out(&photo.into_rgba8(), &flat, [smaller(w), smaller(h)]))
}

/// The picture `flat` describes, `w` x `h` pixels, from `photo`, which may be smaller than the one
/// it was worked out for. Each pixel looks up its place in the photo and blends the four pixels
/// nearest to it; outside the photo the picture is transparent.
pub(super) fn lay_out(photo: &RgbaImage, flat: &Straightened, [w, h]: [u32; 2]) -> RgbaImage {
    let (pw, ph) = photo.dimensions();
    let [full_w, full_h] = flat.photo.map(f64::from);
    let to_full = Vec2::new(f64::from(flat.pixels[0]) / f64::from(w), f64::from(flat.pixels[1]) / f64::from(h));
    let to_photo = Vec2::new(f64::from(pw) / full_w, f64::from(ph) / full_h);
    RgbaImage::from_fn(w, h, |x, y| {
        let at = Vec2::new((f64::from(x) + 0.5) * to_full.x, (f64::from(y) + 0.5) * to_full.y);
        flat.photo_point(at)
            .filter(|p| (0.0..=full_w).contains(&p.x) && (0.0..=full_h).contains(&p.y))
            .map_or(Rgba([0; 4]), |p| blend(photo, p.x * to_photo.x - 0.5, p.y * to_photo.y - 0.5))
    })
}

/// The colour of `photo` at `(x, y)`, where whole numbers are its pixels' centres: the four pixels
/// around it by how near they are, each colour by its opacity too, so that a transparent pixel's
/// colour does not show.
fn blend(photo: &RgbaImage, x: f64, y: f64) -> Rgba<u8> {
    let last = (photo.width().saturating_sub(1), photo.height().saturating_sub(1));
    let (left, top) = (x.floor(), y.floor());
    let (right, below) = (x - left, y - top);
    let mut sum = [0.0; 4];
    for (dy, share_y) in [(0.0, 1.0 - below), (1.0, below)] {
        for (dx, share_x) in [(0.0, 1.0 - right), (1.0, right)] {
            // The photo goes on past its edge as it is there.
            let (px, py) = (((left + dx).max(0.0) as u32).min(last.0), ((top + dy).max(0.0) as u32).min(last.1));
            let Some(Rgba([r, g, b, a])) = photo.get_pixel_checked(px, py) else { continue };
            let opaque = share_x * share_y * f64::from(*a);
            for (s, v) in sum.iter_mut().zip([r, g, b]) {
                *s += opaque * f64::from(*v);
            }
            let [.., alpha] = &mut sum;
            *alpha += opaque;
        }
    }
    let [r, g, b, a] = sum;
    if a > 0.0 { Rgba([r / a, g / a, b / a, a].map(|v| v.round() as u8)) } else { Rgba([0; 4]) }
}
