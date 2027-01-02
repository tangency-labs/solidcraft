//! Layout and draw model snapshot labels after the viewport has drawn the picture.

use std::cmp::Reverse;
use std::collections::HashMap;

use cad_values::{Seg2, Vec2};
use serde::Serialize;
use solidcraft_geom::Seg2Geom;
use solidcraft_sketch::{TextStyle, paper_text_in};
use solidcraft_viewport::MeshVisibility;
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// The same body and optional placement reported by `view.pick`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BodyRef {
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence_name: Option<String>,
}

impl BodyRef {
    fn name(&self) -> &str {
        self.occurrence_name.as_deref().unwrap_or(&self.body).trim()
    }
}

/// The label printed on the image and the visible pixel its leader points to.
#[derive(Debug, Serialize)]
pub struct LabelledBody {
    pub label: String,
    #[serde(flatten)]
    pub body: BodyRef,
    pub pixel: [u32; 2],
}

/// All bodies shown in the design, grouped by what can be annotated in this view.
#[derive(Debug, Default, Serialize)]
pub struct BodyLabels {
    pub labelled: Vec<LabelledBody>,
    pub unlabelled: Vec<BodyRef>,
    pub hidden: Vec<BodyRef>,
}

const MIN_PIXELS: usize = 12;
const PADDING_X: i32 = 6;
const PADDING_Y: i32 = 4;
const MAX_NAME_WIDTH: i32 = 156;
const CELL: i32 = 24;

#[derive(Clone, Copy)]
struct BoxPixels {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl BoxPixels {
    fn right(self) -> i32 {
        self.x + self.w
    }

    fn bottom(self) -> i32 {
        self.y + self.h
    }

    fn overlaps(self, other: Self) -> bool {
        self.x < other.right() && self.right() > other.x && self.y < other.bottom() && self.bottom() > other.y
    }

    fn around([x, y]: [i32; 2], margin: i32) -> Self {
        Self { x: x - margin, y: y - margin, w: 2 * margin + 1, h: 2 * margin + 1 }
    }

    fn cells(self) -> impl Iterator<Item = (i32, i32)> {
        let xs = self.x.div_euclid(CELL)..=(self.right() - 1).div_euclid(CELL);
        let ys = self.y.div_euclid(CELL)..=(self.bottom() - 1).div_euclid(CELL);
        ys.flat_map(move |y| xs.clone().map(move |x| (x, y)))
    }
}

/// Label boxes and their leader dots occupy nearby cells, even in a crowded assembly.
#[derive(Default)]
struct Occupied(HashMap<(i32, i32), Vec<Footprint>>);

#[derive(Clone, Copy)]
struct Footprint {
    area: BoxPixels,
    anchor: Option<[i32; 2]>,
}

impl Occupied {
    fn intersecting(&self, area: BoxPixels) -> impl Iterator<Item = &Footprint> {
        area.cells().filter_map(move |cell| self.0.get(&cell)).flatten().filter(move |other| area.overlaps(other.area))
    }

    fn keep(&mut self, area: BoxPixels, anchor: Option<[i32; 2]>) {
        for cell in area.cells() {
            self.0.entry(cell).or_default().push(Footprint { area, anchor });
        }
    }
}

/// A glyph path in screen coordinates, with its ink bounds used for sizing the label.
struct Lettering {
    path: Path,
    w: i32,
    h: i32,
}

impl Lettering {
    fn new(name: &str) -> Option<Self> {
        // Use sketch's built-in font and the same outlines as drawing exports. No local
        // font lookup: an unreadable name gets a number consistently on every machine.
        let (runs, fonts) = paper_text_in(&[], name, None, "", Vec2::ZERO, 12.0, 0.0, &TextStyle::default()).ok()??;
        let mut path = PathBuilder::new();
        for run in &runs {
            let font = fonts.iter().find(|font| font.id == run.font)?;
            if run.glyphs.iter().any(|glyph| glyph.id == 0 || !font.glyphs.contains_key(&glyph.id)) {
                return None;
            }
            for outline in run.outlines(font) {
                let Some(first) = outline.segs.first() else { continue };
                let start = first.start();
                path.move_to(start.x as f32, -start.y as f32);
                for segment in outline.segs {
                    match segment {
                        Seg2::Line { b, .. } => path.line_to(b.x as f32, -b.y as f32),
                        Seg2::Cubic { p1, p2, p3, .. } => {
                            path.cubic_to(p1.x as f32, -p1.y as f32, p2.x as f32, -p2.y as f32, p3.x as f32, -p3.y as f32);
                        }
                        // TrueType contours are quadratic Béziers, stored as unit-weight
                        // conics by the text layout.
                        Seg2::Conic { apex, b, w: 1.0, .. } => path.quad_to(apex.x as f32, -apex.y as f32, b.x as f32, -b.y as f32),
                        _ => return None,
                    }
                }
                path.close();
            }
        }
        let path = path.finish()?;
        let w = path.bounds().width().ceil() as i32 + 2 * PADDING_X;
        let h = path.bounds().height().ceil() as i32 + 2 * PADDING_Y;
        Some(Self { path, w, h })
    }
}

/// The first free place near `anchor` for `text`: clear of what is in `occupied`, and of every other body's point in
/// `others`.
fn place(anchor: [i32; 2], text: &Lettering, size: [i32; 2], occupied: &Occupied, others: &Occupied) -> Option<BoxPixels> {
    let [width, height] = size;
    let (w, h) = (text.w, text.h);
    // Layers visible through each other may choose the same pixel. Give their leaders the
    // same endpoint while still leaving space around every nearby label and separate dot.
    if w + 4 > width || h + 4 > height || occupied.intersecting(BoxPixels::around(anchor, 3)).any(|other| other.anchor != Some(anchor)) {
        return None;
    }
    let dot = BoxPixels::around(anchor, 6);
    let [x, y] = anchor;
    let directions = [[1, -1], [-1, -1], [1, 1], [-1, 1], [1, 0], [-1, 0], [0, -1], [0, 1]];
    for gap in [9, 18, 30, 44] {
        let offset = |d: i32, side: i32| match d {
            -1 => -gap - side,
            1 => gap,
            _ => -side / 2,
        };
        for [dx, dy] in directions {
            let x = (x + offset(dx, w)).clamp(2, width - 2 - w);
            let y = (y + offset(dy, h)).clamp(2, height - 2 - h);
            let box_px = BoxPixels { x, y, w, h };
            let padded = BoxPixels { x: x - 2, y: y - 2, w: w + 4, h: h + 4 };
            let covers = others.intersecting(padded).any(|other| other.anchor != Some(anchor));
            if !box_px.overlaps(dot) && !covers && occupied.intersecting(padded).next().is_none() {
                return Some(box_px);
            }
        }
    }
    None
}

pub(super) fn overlay(rgba: &mut [u8], width: u32, height: u32, bodies: Vec<BodyRef>, visibility: &[MeshVisibility]) -> Result<BodyLabels, String> {
    let bytes = (u64::from(width) * u64::from(height)).checked_mul(4);
    if bodies.len() != visibility.len() || bytes != Some(rgba.len() as u64) {
        return Err("the label data does not match the picture".into());
    }
    // Draw larger visible regions first. Equal regions stay in design order.
    let mut order: Vec<usize> = (0..bodies.len()).filter(|&i| visibility[i].pixels >= MIN_PIXELS).collect();
    order.sort_by_key(|&i| Reverse(visibility[i].pixels));
    let mut names = HashMap::new();
    for &i in &order {
        *names.entry(bodies[i].name()).or_insert(0usize) += 1;
    }
    let point = |i: usize| visibility[i].anchor.filter(|&[x, y]| x < width && y < height);
    // Where the bodies' leaders end: a label drawn over one leaves that body without a label (#44560).
    let mut points = Occupied::default();
    for anchor in order.iter().filter_map(|&i| point(i)).map(|pixel| pixel.map(|p| p as i32)) {
        points.keep(BoxPixels::around(anchor, 3), Some(anchor));
    }
    let anywhere = Occupied::default();
    let (mut occupied, mut number) = (Occupied::default(), 1usize);
    let mut drawn = vec![None; bodies.len()];
    for i in order {
        let Some(pixel) = point(i) else { continue };
        let anchor = pixel.map(|p| p as i32);
        let size = [width as i32, height as i32];
        let name = bodies[i].name();
        let plan = |label: &str, others: &Occupied| {
            let text = Lettering::new(label)?;
            if text.w > MAX_NAME_WIDTH {
                return None;
            }
            let box_px = place(anchor, &text, size, &occupied, others)?;
            Some((text, box_px))
        };
        let name_fits = name.len() <= 96
            && !name.is_empty()
            && !name.chars().any(char::is_control)
            && !name.chars().all(|c| c.is_ascii_digit())
            && names.get(name) == Some(&1);
        let fallback = number.to_string();
        // Clear of every other body's point first, by name or else by number. Where the points lie too close together
        // for that, over them.
        let placement = [&points, &anywhere].into_iter().find_map(|others| {
            let named = name_fits.then(|| plan(name, others)).flatten().map(|(text, area)| (name, text, area));
            named.or_else(|| plan(&fallback, others).map(|(text, area)| (fallback.as_str(), text, area)))
        });
        let Some((label, text, area)) = placement else { continue };
        number += usize::from(label == fallback);
        draw(rgba, width, height, anchor, area, &text)?;
        occupied.keep(area, None);
        occupied.keep(BoxPixels::around(anchor, 3), Some(anchor));
        drawn[i] = Some((label.to_owned(), pixel));
    }

    let mut labels = BodyLabels::default();
    for ((body, visible), label) in bodies.into_iter().zip(visibility).zip(drawn) {
        if let Some((label, pixel)) = label {
            labels.labelled.push(LabelledBody { label, body, pixel });
        } else if visible.pixels == 0 {
            labels.hidden.push(body);
        } else {
            labels.unlabelled.push(body);
        }
    }
    Ok(labels)
}

fn draw(rgba: &mut [u8], width: u32, height: u32, [x, y]: [i32; 2], area: BoxPixels, text: &Lettering) -> Result<(), String> {
    // Rasterize only the rectangle around this callout, even for a large snapshot.
    let left = (area.x.min(x) - 4).max(0);
    let top = (area.y.min(y) - 4).max(0);
    let right = (area.right().max(x) + 5).min(width as i32);
    let bottom = (area.bottom().max(y) + 5).min(height as i32);
    let mut ink = Pixmap::new((right - left) as u32, (bottom - top) as u32).ok_or("could not allocate a snapshot label")?;

    let [ax, ay] = [(x - left) as f32 + 0.5, (y - top) as f32 + 0.5];
    let rect = Rect::from_xywh((area.x - left) as f32, (area.y - top) as f32, area.w as f32, area.h as f32).ok_or("invalid snapshot label bounds")?;
    let [bx, by] = [ax.clamp(rect.left(), rect.right()), ay.clamp(rect.top(), rect.bottom())];
    let mut stroke = PathBuilder::new();
    stroke.move_to(ax, ay);
    stroke.line_to(bx, by);
    let line = stroke.finish().ok_or("invalid snapshot label leader")?;
    let (mut dark, mut light) = (Paint::default(), Paint::default());
    dark.set_color_rgba8(25, 35, 49, 255);
    light.set_color_rgba8(255, 255, 255, 255);
    let identity = Transform::identity();
    ink.stroke_path(&line, &light, &Stroke { width: 3.0, ..Stroke::default() }, identity, None);
    ink.stroke_path(&line, &dark, &Stroke { width: 1.25, ..Stroke::default() }, identity, None);
    if let Some(dot) = PathBuilder::from_circle(ax, ay, 3.0) {
        ink.fill_path(&dot, &light, FillRule::Winding, identity, None);
    }
    if let Some(dot) = PathBuilder::from_circle(ax, ay, 1.8) {
        ink.fill_path(&dot, &dark, FillRule::Winding, identity, None);
    }
    ink.fill_rect(rect, &light, identity, None);
    if let Some(inner) = Rect::from_xywh(rect.left() + 1.0, rect.top() + 1.0, rect.width() - 2.0, rect.height() - 2.0) {
        ink.fill_rect(inner, &dark, identity, None);
    }
    let offset = Transform::from_translate(
        rect.left() + PADDING_X as f32 - text.path.bounds().left(),
        rect.top() + PADDING_Y as f32 - text.path.bounds().top(),
    );
    ink.fill_path(&text.path, &light, FillRule::Winding, offset, None);

    let stride = width as usize * 4;
    let row_bytes = ink.width() as usize * 4;
    for (row, from) in ink.data().chunks_exact(row_bytes).enumerate() {
        let start = (top as usize + row) * stride + left as usize * 4;
        for (src, dst) in from.as_chunks::<4>().0.iter().zip(rgba[start..start + row_bytes].as_chunks_mut::<4>().0) {
            blend(src, dst);
        }
    }
    Ok(())
}

/// tiny-skia supplies premultiplied RGBA. Captures have straight alpha, including the
/// pixels recovered by transparent snapshots. Blend in premultiplied form before division.
fn blend(src: &[u8; 4], dst: &mut [u8; 4]) {
    let a = u32::from(src[3]);
    if a == 0 {
        return;
    }
    let under = u32::from(dst[3]) * (255 - a);
    let alpha = a * 255 + under;
    for k in 0..3 {
        dst[k] = ((u32::from(src[k]) * 255 * 255 + u32::from(dst[k]) * under + alpha / 2) / alpha) as u8;
    }
    dst[3] = ((alpha + 127) / 255) as u8;
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn body(name: &str) -> BodyRef {
        BodyRef { body: name.to_owned(), occurrence: None, occurrence_name: None }
    }

    #[test]
    fn labels_retain_anchors_and_separate_small_and_hidden_bodies() {
        let bodies = vec![body("Motor"), body(&"A".repeat(97)), body("Tiny"), body("Covered")];
        let visibility = [
            MeshVisibility { pixels: 748, anchor: Some([96, 58]) },
            MeshVisibility { pixels: 337, anchor: Some([110, 63]) },
            MeshVisibility { pixels: 3, anchor: Some([130, 12]) },
            MeshVisibility { pixels: 0, anchor: None },
        ];
        let mut rgba = vec![0; 200 * 120 * 4];
        let labels = overlay(&mut rgba, 200, 120, bodies, &visibility).unwrap();
        assert_eq!(labels.labelled.iter().map(|b| (b.label.as_str(), b.pixel)).collect::<Vec<_>>(), [("Motor", [96, 58]), ("1", [110, 63])]);
        assert_eq!(labels.unlabelled, [body("Tiny")]);
        assert_eq!(labels.hidden, [body("Covered")]);
        assert_eq!(rgba[(58 * 200 + 96) * 4 + 3], 255);
        assert_eq!(rgba[3], 0);
    }

    #[test]
    fn duplicate_placement_names_keep_distinct_numbers_and_exact_references() {
        let placed = |body: &str, id| BodyRef { body: body.to_owned(), occurrence: Some(vec![id]), occurrence_name: Some("Bracket".into()) };
        let bodies = vec![placed("Body1", 7), placed("Body2", 10)];
        let visibility = [MeshVisibility { pixels: 30, anchor: Some([47, 60]) }, MeshVisibility { pixels: 23, anchor: Some([126, 67]) }];
        let mut rgba = vec![255; 200 * 120 * 4];
        let labels = overlay(&mut rgba, 200, 120, bodies.clone(), &visibility).unwrap();
        assert_eq!(labels.labelled.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert_eq!(labels.labelled.iter().map(|b| &b.body).collect::<Vec<_>>(), bodies.iter().collect::<Vec<_>>());
    }

    #[test]
    fn layers_visible_at_the_same_pixel_can_share_the_leader_endpoint() {
        let anchor = Some([96, 58]);
        let visibility = [MeshVisibility { pixels: 30, anchor }, MeshVisibility { pixels: 23, anchor }];
        let mut rgba = vec![255; 200 * 120 * 4];
        let labels = overlay(&mut rgba, 200, 120, vec![body("Shell"), body("Motor")], &visibility).unwrap();
        assert_eq!(labels.labelled.iter().map(|b| (b.label.as_str(), b.pixel)).collect::<Vec<_>>(), [("Shell", [96, 58]), ("Motor", [96, 58])]);
        assert!(labels.unlabelled.is_empty());
    }

    /// #44560: three cubes side by side at 320 x 200, the points as the snapshot has them. The second label took the place
    /// up and to the left, over the third cube's point, and that cube had none.
    #[test]
    fn a_label_keeps_clear_of_the_bodies_still_to_be_labelled() {
        let points = [[200, 104], [160, 88], [120, 73]];
        let visibility =
            [1900, 1700, 1600].into_iter().zip(points).map(|(pixels, at)| MeshVisibility { pixels, anchor: Some(at) }).collect::<Vec<_>>();
        let mut rgba = vec![255; 320 * 200 * 4];
        let labels = overlay(&mut rgba, 320, 200, vec![body("B2:1"), body("B1:1"), body("B0:1")], &visibility).unwrap();
        assert_eq!(
            labels.labelled.iter().map(|b| (b.label.as_str(), b.pixel)).collect::<Vec<_>>(),
            [("B2:1", points[0]), ("B1:1", points[1]), ("B0:1", points[2])]
        );
        assert!(labels.unlabelled.is_empty());
    }

    /// Nine bodies close together: a long name with no place clear of the others is numbered, so all nine keep a label.
    #[test]
    fn a_name_without_a_clear_place_is_numbered() {
        let visibility: Vec<_> = (0..9u32).map(|k| MeshVisibility { pixels: 50, anchor: Some([20 + 50 * (k % 3), 20 + 30 * (k / 3)]) }).collect();
        let bodies: Vec<_> = (0..9).map(|k| body(&format!("Long bracket {k}"))).collect();
        let mut rgba = vec![255; 200 * 120 * 4];
        let labels = overlay(&mut rgba, 200, 120, bodies, &visibility).unwrap();
        assert!(labels.unlabelled.is_empty(), "{labels:?}");
        let mut names: Vec<_> = labels.labelled.iter().map(|b| b.label.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 9, "{names:?}");
        assert!(names.contains(&"1"), "{names:?}");
    }

    #[test]
    fn a_label_that_does_not_fit_stays_unlabelled() {
        let mut rgba = vec![255; 16 * 16 * 4];
        let labels = overlay(&mut rgba, 16, 16, vec![body("Screw")], &[MeshVisibility { pixels: 20, anchor: Some([7, 7]) }]).unwrap();
        assert!(labels.labelled.is_empty());
        assert_eq!(labels.unlabelled, [body("Screw")]);
        assert!(rgba.iter().all(|&channel| channel == 255));
    }

    #[test]
    fn a_name_with_a_missing_glyph_is_numbered_without_changing_the_reference() {
        let named = body("Motor\u{10ffff}");
        let mut rgba = vec![255; 200 * 120 * 4];
        let labels = overlay(&mut rgba, 200, 120, vec![named.clone()], &[MeshVisibility { pixels: 20, anchor: Some([100, 60]) }]).unwrap();
        assert_eq!(labels.labelled[0].label, "1");
        assert_eq!(labels.labelled[0].body, named);
    }

    #[test]
    fn a_translucent_mark_keeps_straight_rgba() {
        let mut pixel = [0, 0, 0, 0];
        blend(&[64, 32, 0, 128], &mut pixel);
        assert_eq!(pixel, [128, 64, 0, 128]);
        blend(&[0, 0, 0, 255], &mut pixel);
        assert_eq!(pixel, [0, 0, 0, 255]);
    }
}
