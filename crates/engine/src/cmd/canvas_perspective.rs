//! Straighten a photo taken at an angle (#39296): four corners of a rectangle of known size in a
//! canvas's picture lay the whole picture flat, true to size in the rectangle's plane.
//!
//! The command only keeps the corners and the size ([`CanvasPerspective`]). The picture itself is
//! worked out where a canvas's picture is read ([`shown_picture`]), so it is never stored twice,
//! follows later corners, and the photo comes back with `corners: null`.

use cad_values::Vec2;
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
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
        None => {
            take_back(&mut new);
            as_taken(&new)
        }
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
    // Corrected corners start from the photo as it was: laid flat from the straightened picture,
    // each correction would move the place it is taken back to.
    take_back(c);
    let perspective = CanvasPerspective { corners, width, height, width_before: c.width, height_before: c.height };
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
fn take_back(c: &mut Canvas) {
    let Some(perspective) = c.perspective.take() else { return };
    let mut flat = c.clone();
    (c.width, c.height) = (perspective.width_before, perspective.height_before);
    if let Some(straightened) = perspective.straightened(c.photo_pixels()) {
        flat.perspective = Some(perspective);
        keep_in_place(&flat, c, &straightened);
    }
}

/// The reply for `c` showing its photo as it was taken.
fn as_taken(c: &Canvas) -> CanvasPerspectiveStraightened {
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
    Some(laid_flat(&photo.into_rgba8(), &flat, longest))
}

/// `photo` laid flat, at most `longest` pixels on a side.
pub(super) fn laid_flat(photo: &RgbaImage, flat: &Straightened, longest: u32) -> RgbaImage {
    let [w, h] = flat.pixels;
    if w.max(h) <= longest {
        return lay_out(photo, flat, flat.pixels);
    }
    // Both pictures smaller by the same factor, so that no pixels are skipped between them and the
    // large picture, up to 40 megapixels, is never made.
    let share = f64::from(longest) / f64::from(w.max(h));
    let smaller = |v: u32| ((f64::from(v) * share).round() as u32).max(1);
    let photo = made_smaller(photo, smaller(photo.width()), smaller(photo.height()));
    lay_out(&photo, flat, [smaller(w), smaller(h)])
}

/// `photo` made smaller, to `w` x `h` pixels: each the mean of those it stands for, each colour by
/// its opacity too, so that a transparent pixel's colour does not show.
fn made_smaller(photo: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let small = image::imageops::thumbnail(&ByOpacity(photo), w, h);
    RgbaImage::from_fn(w, h, |x, y| {
        let Some(Rgba([r, g, b, a])) = small.get_pixel_checked(x, y) else { return Rgba([0; 4]) };
        let [r, g, b, a] = [r, g, b, a].map(|v| f64::from(*v));
        if a > 0.0 { Rgba([255.0 * r / a, 255.0 * g / a, 255.0 * b / a, a / 255.0].map(|v| v.round() as u8)) } else { Rgba([0; 4]) }
    })
}

/// A picture with each colour multiplied by its opacity, and the opacity by 255.
struct ByOpacity<'a>(&'a RgbaImage);

impl GenericImageView for ByOpacity<'_> {
    type Pixel = Rgba<u32>;

    fn dimensions(&self) -> (u32, u32) {
        self.0.dimensions()
    }

    fn get_pixel(&self, x: u32, y: u32) -> Rgba<u32> {
        let Some(Rgba([r, g, b, a])) = self.0.get_pixel_checked(x, y) else { return Rgba([0; 4]) };
        Rgba([r, g, b, &255].map(|v| u32::from(*v) * u32::from(*a)))
    }
}

/// The picture `flat` describes, `w` x `h` pixels, from `photo`, which may be smaller than the one
/// it was worked out for. Each pixel looks up its place in the photo and blends the four pixels
/// nearest to it; outside the photo the picture is transparent.
fn lay_out(photo: &RgbaImage, flat: &Straightened, [w, h]: [u32; 2]) -> RgbaImage {
    let copy = photo.dimensions().into();
    RgbaImage::from_fn(w, h, |x, y| flat.sample([x, y], [w, h], copy).map_or(Rgba([0; 4]), |p| blend(photo, p.x, p.y)))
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

#[cfg(test)]
mod tests {
    use cad_values::Vec2;
    use image::{Rgba, RgbaImage};
    use serde_json::{Value, json};
    use solidcraft_doc::canvas::Canvas;
    use solidcraft_geom::prelude::*;

    use crate::Session;
    use crate::tests::image_file;

    /// The corners of a 40 x 24 mm plate in a photo of 600 x 400 pixels taken at an angle, and
    /// the map that lays it flat (the numbers of #39296).
    const PLATE: [(f64, f64); 4] = [(100.0, 340.0), (520.0, 310.0), (450.0, 110.0), (140.0, 90.0)];
    const MATRIX: [f64; 9] = [0.111608926, 0.017857428, -17.232418206, -0.007307857, -0.102309997, 35.516184719, -0.000686837, 0.001663407, 1.0];
    const COMMAND: &str = "canvas.straighten_perspective";

    const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
    const WHITE: Rgba<u8> = Rgba([255; 4]);

    /// A photo of the plate, one colour on another.
    fn photo(plate: Rgba<u8>, table: Rgba<u8>) -> RgbaImage {
        larger_photo(1, plate, table)
    }

    /// The same photo with `n` times as many pixels each way.
    fn larger_photo(n: u32, plate: Rgba<u8>, table: Rgba<u8>) -> RgbaImage {
        let corners = PLATE.map(|(x, y)| Vec2::new(x, y) * f64::from(n));
        RgbaImage::from_fn(600 * n, 400 * n, |x, y| {
            let p = Vec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let mut inside = true;
            for (i, a) in corners.iter().enumerate() {
                inside &= (corners[(i + 1) % 4] - *a).cross(p - *a) < 0.0;
            }
            if inside { plate } else { table }
        })
    }

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A design with `file` as a canvas 60 mm wide.
    fn design(file: &[u8]) -> Session {
        let mut s = Session::default();
        s.execute("canvas.insert", &json!({"path": image_file(file), "width": 60})).unwrap();
        s
    }

    fn straighten(s: &mut Session) -> Value {
        s.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": PLATE, "width": "40 mm", "height": "24 mm"})).unwrap()
    }

    fn picture(c: &Canvas) -> RgbaImage {
        super::shown_picture(c, image::Limits::default()).unwrap().into_rgba8()
    }

    /// The smallest and largest x and y of the sketch `r` traced.
    fn traced(s: &Session, r: &Value) -> [f64; 4] {
        let solved = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        // The first point is the sketch's origin.
        let points = solved.sketch.points.iter().skip(1).map(|p| p.pos);
        points.fold([f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY], |[a, b, c, d], p| {
            [a.min(p.x), b.max(p.x), c.min(p.y), d.max(p.y)]
        })
    }

    #[test]
    fn four_corners_of_a_known_rectangle_give_the_map_to_its_plane() {
        let mut s = design(&png(&photo(BLACK, WHITE)));
        let r = straighten(&mut s);
        assert_eq!((r["canvas"].as_u64(), &r["warnings"]), (s.doc.canvases[0].id.to_string().parse().ok(), &json!([])), "{r}");
        assert_eq!((r["width_mm"].as_f64(), r["height_mm"].as_f64()), (Some(40.0), Some(24.0)), "{r}");
        let m: Vec<f64> = r["matrix"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
        for (got, want) in m.iter().zip(MATRIX) {
            assert!((got - want).abs() < 1e-9, "{got} {want}");
        }
        // Half a pixel in x and y, each to the worse side, by small steps at (450, 110).
        assert!((r["pick_precision_mm"].as_f64().unwrap() - 0.138).abs() < 5e-4, "{r}");
        let to_plane = |(x, y): (f64, f64)| {
            let row = |k: usize| m[k] * x + m[k + 1] * y + m[k + 2];
            Vec2::new(row(0) / row(6), row(3) / row(6))
        };
        for (p, q) in PLATE.into_iter().zip([(0.0, 0.0), (40.0, 0.0), (40.0, 24.0), (0.0, 24.0)]) {
            assert!(to_plane(p).dist(Vec2::new(q.0, q.1)) < 1e-9, "{p:?}");
        }
        for (p, q) in [((247.3150267, 194.2181541), (12.0, 12.0)), ((320.9854015, 194.7810219), (20.0, 12.0))] {
            assert!(to_plane(p).dist(Vec2::new(q.0, q.1)) < 1e-6, "{p:?}");
        }
    }

    /// The plate is traced at its true size, and its middle, pixel (320.985, 194.781) of the photo
    /// at 0.1 mm a pixel round (0, 0), stays where the canvas showed it. So does a plate lighter
    /// than its table, without an outline round the photo itself.
    #[test]
    fn the_straightened_plate_is_traced_at_its_true_size() {
        let (x, y) = (2.09854, 0.52190);
        let want = [x - 20.0, x + 20.0, y - 12.0, y + 12.0];
        for (plate, table) in [(BLACK, WHITE), (WHITE, BLACK), (BLACK, Rgba([190, 185, 180, 255])), (Rgba([230; 4]), Rgba([70, 70, 70, 255]))] {
            let mut s = design(&png(&photo(plate, table)));
            straighten(&mut s);
            let r = s.execute("canvas.to_sketch", &json!({})).unwrap();
            assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{plate:?} on {table:?}: {r}");
            let got = traced(&s, &r);
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.3), "{plate:?} on {table:?}: {got:?}, not {want:?}");
            // At the picture's full size, too, 1628 pixels wide, and picked by a point on it.
            let r = s.execute("canvas.to_sketch", &json!({"resolution": 2000})).unwrap();
            assert_eq!((r["outlines"].as_u64(), r["holes"].as_u64()), (Some(1), Some(0)), "{plate:?} on {table:?}: {r}");
            let got = traced(&s, &r);
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.3), "{plate:?} on {table:?}: {got:?}, not {want:?}");
            let r = s.execute("canvas.to_sketch", &json!({"at": [x, y]})).unwrap();
            let got = traced(&s, &r);
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.3), "{plate:?} on {table:?}: {got:?}, not {want:?}");
        }
        // A photo whose straightened picture is much larger than what is traced: 4882 pixels wide.
        let mut s = design(&png(&larger_photo(3, BLACK, WHITE)));
        let corners = PLATE.map(|(x, y)| [3.0 * x, 3.0 * y]);
        let r = s.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": corners, "width": 40, "height": 24})).unwrap();
        assert_eq!(r["pixels"][0], 4882, "{r}");
        let r = s.execute("canvas.to_sketch", &json!({})).unwrap();
        let got = traced(&s, &r);
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.3), "{got:?}, not {want:?}");
        // A photo with nothing on it still has no outline, its own edge least of all.
        let mut s = design(&png(&photo(WHITE, WHITE)));
        straighten(&mut s);
        assert!(s.execute("canvas.to_sketch", &json!({})).unwrap_err().to_string().contains("no outline found"));
    }

    /// A picture taken from straight above keeps every pixel as it is; only its scale changes.
    #[test]
    fn a_straight_picture_only_changes_its_scale() {
        let img = RgbaImage::from_fn(400, 300, |x, y| Rgba([(x * 7 + y) as u8, (x ^ y) as u8, (x * y) as u8, (155 + (x + y) % 101) as u8]));
        let mut s = design(&png(&img));
        s.execute("canvas.edit", &json!({"canvas": "Canvas1", "center": [3, 5], "angle": 30, "flip": true})).unwrap();
        let before = s.doc.canvases[0].clone();
        let corners = [[50, 170], [250, 170], [250, 50], [50, 50]];
        s.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": corners, "width": 40, "height": 24})).unwrap();
        let c = &s.doc.canvases[0];
        assert_eq!(c.shown_pixels(), [400, 300]);
        assert!(picture(c) == img, "every pixel is the photo's");
        assert!((c.width - 80.0).abs() < 1e-9 && (c.height() - 60.0).abs() < 1e-9);
        assert_eq!((c.angle, c.flip), (before.angle, before.flip));
        // 5 pixels a mm, not 400 / 60: scaled about the rectangle's middle, pixel (150, 110).
        let middle = |c: &Canvas| {
            let [bl, br, _, tl] = c.corners();
            bl + (br - bl) * (150.0 / 400.0) + (tl - bl) * (190.0 / 300.0)
        };
        assert!(middle(c).dist(middle(&before)) < 1e-9);
    }

    /// Outside the photo the picture is clear, and a clear pixel's colour does not show at its
    /// neighbours.
    #[test]
    fn there_is_no_picture_outside_the_photo() {
        let mut s = design(&png(&photo(BLACK, WHITE)));
        let r = straighten(&mut s);
        let c = &s.doc.canvases[0];
        let img = picture(c);
        assert_eq!(json!([img.width(), img.height()]), r["pixels"]);
        let flat = c.straightened().unwrap();
        for (x, y, px) in img.enumerate_pixels().step_by(97) {
            let p = flat.photo_point(Vec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5)).unwrap();
            let inside = (0.0..=600.0).contains(&p.x) && (0.0..=400.0).contains(&p.y);
            assert_eq!(px.0[3], if inside { 255 } else { 0 }, "{x}, {y}");
        }
        assert!(img.pixels().any(|p| p.0[3] == 0));
        let half = RgbaImage::from_fn(2, 1, |x, _| if x == 0 { Rgba([200, 100, 0, 255]) } else { Rgba([0, 0, 255, 0]) });
        assert_eq!(super::blend(&half, 0.5, 0.0), Rgba([200, 100, 0, 128]));
        // For the view, both pictures get smaller together.
        let view = super::straightened_view(c, 200).unwrap();
        assert_eq!(view.width().max(view.height()), 200);
        let [w, h] = flat.pixels.map(f64::from);
        let at = |x: f64, y: f64| {
            let p = flat.picture_point(Vec2::new(x, y)).unwrap();
            view.get_pixel((p.x / w * f64::from(view.width())) as u32, (p.y / h * f64::from(view.height())) as u32).0
        };
        assert_eq!((at(320.0, 195.0), at(60.0, 370.0)), (BLACK.0, WHITE.0));
    }

    /// Made smaller, a clear pixel's colour does not show either. Every other column is clear and
    /// green; at half the size each pixel stands for two of either kind: the colour of the solid
    /// ones, half as solid (127.5 of 255). At a third, columns 0 to 2 hold two solid ones and 3 to
    /// 5 one: 170 and 85.
    #[test]
    fn a_clear_pixels_colour_does_not_show_in_a_smaller_picture() {
        let (solid, clear) = (Rgba([200, 100, 0, 255]), Rgba([0, 255, 0, 0]));
        let img = RgbaImage::from_fn(12, 12, |x, _| if x % 2 == 0 { solid } else { clear });
        let mut s = design(&png(&img));
        s.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": [[0, 12], [12, 12], [12, 0], [0, 0]], "width": 12, "height": 12})).unwrap();
        let c = &s.doc.canvases[0];
        assert_eq!(c.shown_pixels(), [12, 12]);
        for (longest, opacity) in [(6, [128, 128]), (4, [170, 85])] {
            let view = super::straightened_view(c, longest).unwrap();
            assert_eq!(view.dimensions(), (longest, longest));
            for (x, y, px) in view.enumerate_pixels() {
                assert_eq!(px.0, [200, 100, 0, opacity[x as usize % 2]], "{x}, {y} of {longest}");
            }
        }
    }

    /// One undo step; the numbers are saved with the design; new corners start from the photo, and
    /// null brings it back at its old size and place.
    #[test]
    fn straightening_is_saved_undone_and_taken_back() {
        let mut s = design(&png(&photo(BLACK, WHITE)));
        s.execute("canvas.edit", &json!({"canvas": "Canvas1", "center": [7, -4], "angle": 20, "height": 45})).unwrap();
        let before = s.doc.canvases[0].clone();
        assert!(serde_json::to_value(&before).unwrap().get("perspective").is_none(), "a canvas without it saves nothing new");
        straighten(&mut s);
        let after = s.doc.canvases[0].clone();
        assert!(after.data == before.data && after.pixels == before.pixels, "the photo itself stays");
        let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
        assert!(reopened.doc.canvases[0] == after);
        assert!(picture(&reopened.doc.canvases[0]) == picture(&after));

        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.canvases[0] == before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(s.doc.canvases[0] == after);

        // Corrected corners, and a design parameter for the size, which is read once.
        s.execute("parameters.add", &json!({"name": "w", "expression": "50 mm"})).unwrap();
        let corners = [[140, 300], [519, 311], [450, 110], [190, 95]];
        let r = s.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": corners, "width": "w", "height": "w / 2 - 1 mm"})).unwrap();
        assert_eq!((r["width_mm"].as_f64(), r["height_mm"].as_f64()), (Some(50.0), Some(24.0)), "{r}");
        // As if they had been the first ones.
        let mut at_once = design(&png(&photo(BLACK, WHITE)));
        at_once.doc_mut().canvases[0] = before.clone();
        at_once.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": corners, "width": 50, "height": 24})).unwrap();
        let (got, want) = (&s.doc.canvases[0], &at_once.doc.canvases[0]);
        assert!(got.center.dist(want.center) < 1e-9, "{:?}, not {:?}", got.center, want.center);
        assert!(Canvas { center: want.center, ..got.clone() } == *want);
        for s in [&mut s, &mut reopened] {
            let r = s.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": null})).unwrap();
            assert_eq!(r, json!({"canvas": before.id, "pixels": [600, 400], "warnings": []}));
            let back = &s.doc.canvases[0];
            assert!(back.center.dist(before.center) < 1e-9, "{:?}", back.center);
            assert!(Canvas { center: before.center, ..back.clone() } == before);
        }
        // Nothing to take back changes nothing.
        s.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": null})).unwrap();
        assert_eq!(s.doc.canvases[0].width, before.width);
    }

    #[test]
    fn corners_that_show_no_rectangle_are_refused() {
        let mut s = design(&png(&photo(BLACK, WHITE)));
        let before = s.doc.canvases[0].clone();
        let [a, b, c, d] = PLATE;
        let given = |corners: Value| json!({"canvas": "Canvas1", "corners": corners, "width": 40, "height": 24});
        for (p, why) in [
            (given(json!([a, c, b, d])), "The four corners must form a shape without a dent."),
            (given(json!([a, b, [150, 330], d])), "The four corners must form a shape without a dent."),
            (given(json!([[100, 100], [200, 100], [300, 100], [200, 300]])), "The four corners must form a shape without a dent."),
            (given(json!([a, b, c, [106, 332.1]])), "Two corners are too close together."),
            (given(json!([a, a, a, a])), "Two corners are too close together."),
            (given(json!([a, [601, 310], c, d])), "the four corners must lie in the picture, which is 600 x 400 pixels"),
            (given(json!([a, b, c])), "`corners` must be four points"),
            (given(json!([a, b, c, d, a])), "`corners` must be four points"),
            (given(json!([a, b, c, [1]])), "`corners` must be four points"),
            (given(json!("all")), "`corners` must be four points"),
            (json!({"canvas": "Canvas1", "width": 40, "height": 24}), "give `corners`"),
            (json!({"canvas": "Canvas1", "corners": PLATE, "width": 40}), "height"),
            (json!({"canvas": "Canvas1", "corners": PLATE, "width": 0, "height": 24}), "`width` must be positive"),
            (json!({"canvas": "Canvas1", "corners": PLATE, "width": 40, "height": "24 deg"}), "height"),
            (json!({"canvas": "Canvas1", "corners": PLATE, "width": 1e8, "height": 24}), "`width` must be between"),
            (json!({"canvas": "Canvas1", "corners": PLATE, "width": 9.9e6, "height": 24}), "outside the supported range"),
            (json!({"canvas": "Other", "corners": PLATE, "width": 40, "height": 24}), "Other"),
        ] {
            let e = s.execute(COMMAND, &p).unwrap_err().to_string();
            assert!(e.contains(why), "{p}: {e}");
            assert!(s.doc.canvases[0] == before, "{p}");
        }
        // Ten pixels apart is far enough.
        s.execute(COMMAND, &given(json!([[100, 100], [110, 100], [110, 90], [100, 90]]))).unwrap();
        s.execute("canvas.edit", &json!({"canvas": "Canvas1", "locked": true})).unwrap();
        for p in [given(json!(PLATE)), given(Value::Null)] {
            assert!(s.execute(COMMAND, &p).unwrap_err().to_string().contains("locked"));
        }
        s.execute("canvas.edit", &json!({"canvas": "Canvas1", "locked": false})).unwrap();
        s.execute("canvas.frame_sketch", &json!({"canvas": "Canvas1"})).unwrap();
        for p in [given(json!(PLATE)), given(Value::Null)] {
            assert!(s.execute(COMMAND, &p).unwrap_err().to_string().contains("follows points of a sketch"));
        }
    }

    /// A photo over 40 megapixels is refused from its header; a picture that would get larger is
    /// made coarser, and says so.
    #[test]
    fn no_picture_has_more_than_40_megapixels() {
        let header = |w: u32, h: u32| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
            b
        };
        let square = |n: u32| json!({"canvas": "Canvas1", "corners": [[0, n], [n, n], [n, 0], [0, 0]], "width": 10, "height": 10});
        let e = design(&header(8000, 5001)).execute(COMMAND, &square(1000)).unwrap_err().to_string();
        assert!(e.contains("8000 x 5001 pixels") && e.contains("at most 40 megapixels"), "{e}");
        let r = design(&header(8000, 5000)).execute(COMMAND, &square(1000)).unwrap();
        assert_eq!((&r["pixels"], &r["warnings"]), (&json!([8000, 5000]), &json!([])));
        let tall = json!({"canvas": "Canvas1", "corners": [[0, 300], [3000, 300], [3000, 0], [0, 0]], "width": 10, "height": 10});
        let r = design(&header(6000, 6000)).execute(COMMAND, &tall).unwrap();
        assert!(r["warnings"][0].as_str().unwrap().contains("33 % of the photo's resolution"), "{r}");
        // Looking along the ground, what is far away is left out.
        let low = json!({"canvas": "Canvas1", "corners": [[100, 200], [200, 200], [175, 150], [125, 150]], "width": 10, "height": 10});
        let r = design(&header(300, 200)).execute(COMMAND, &low).unwrap();
        assert!(r["warnings"][0].as_str().unwrap().contains("4 times as far away"), "{r}");
    }

    /// A photo stored on its side (EXIF orientation 6) is straightened as it shows: the corners
    /// are pixels of the upright picture.
    #[test]
    fn a_turned_photo_is_straightened_as_it_shows() {
        let upright = photo(BLACK, WHITE);
        let stored = image::imageops::rotate270(&upright);
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, stored.width(), stored.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        // A big-endian TIFF block whose IFD0 has one entry: Orientation (0x0112) = 6.
        let exif = [b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06".as_slice(), &[0; 6]].concat();
        writer.write_chunk(png::chunk::ChunkType(*b"eXIf"), &exif).unwrap();
        writer.write_image_data(stored.as_raw()).unwrap();
        writer.finish().unwrap();
        let (mut turned, mut plain) = (design(&file), design(&png(&upright)));
        assert_eq!((turned.doc.canvases[0].pixels, turned.doc.canvases[0].orientation), ([400, 600], 6));
        assert_eq!(straighten(&mut turned)["matrix"], straighten(&mut plain)["matrix"]);
        assert!(picture(&turned.doc.canvases[0]) == picture(&plain.doc.canvases[0]));
    }

    /// A design whose saved numbers are damaged opens and shows the photo as it was taken.
    #[test]
    fn damaged_saved_numbers_show_the_photo_as_taken() {
        let mut s = design(&png(&photo(BLACK, WHITE)));
        straighten(&mut s);
        let good = s.doc.canvases[0].clone();
        for damage in [
            |c: &mut Canvas| c.perspective.as_mut().unwrap().corners[2] = Vec2::new(150.0, 330.0),
            |c: &mut Canvas| c.perspective.as_mut().unwrap().width = 0.0,
            |c: &mut Canvas| c.perspective.as_mut().unwrap().height = -solidcraft_doc::format::MAX_REAL,
            |c: &mut Canvas| c.perspective.as_mut().unwrap().corners = [Vec2::new(solidcraft_doc::format::MAX_REAL, -1.0); 4],
        ] {
            let c = &mut s.doc_mut().canvases[0];
            *c = good.clone();
            damage(c);
            let reopened = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
            let mut t = Session::new(reopened);
            assert_eq!(t.doc.canvases[0].shown_pixels(), [600, 400]);
            assert_eq!(picture(&t.doc.canvases[0]).dimensions(), (600, 400));
            t.execute("canvas.to_sketch", &json!({})).unwrap();
            t.execute(COMMAND, &json!({"canvas": "Canvas1", "corners": null})).unwrap();
            assert_eq!((t.doc.canvases[0].width, t.doc.canvases[0].perspective.is_none()), (60.0, true));
        }
    }

    /// An export writes a straightened decal as it shows, as a PNG of its own.
    #[test]
    fn an_export_writes_the_straightened_picture() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 100, "width": 100, "height": 5})).unwrap();
        let file = image_file(&png(&photo(BLACK, WHITE)));
        s.execute("canvas.decal", &json!({"path": file, "face": [50, 50, 5], "width": 60, "name": "Canvas1"})).unwrap();
        straighten(&mut s);
        let mut warnings = Vec::new();
        let written = crate::cmd::file::exported_image(&s.doc.canvases[0], &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(image::load_from_memory(&written).unwrap().into_rgba8() == picture(&s.doc.canvases[0]));
    }
}
