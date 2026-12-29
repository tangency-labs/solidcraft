//! The drawing engine behind the Preferences figures: a figure is a short list of operations in its
//! own coordinates (`preferences_figure_data.rs`, compiled from the SVGs in
//! `docs/design/preferences/figures/`), painted with egui shapes in the colours of the current
//! `Tokens`. Nothing is rasterised and no image is loaded; every figure costs a few dozen shapes.
//! Any rectangle, including an empty, infinite or enormous one, is safe to paint into.
use egui::{Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;

/// Colour roles of the figures. Each reads one `Tokens` field (`docs/design/preferences/tokens.md`).
#[derive(Clone, Copy, Debug)]
pub(super) enum Ink {
    Ground,
    Line,
    Top,
    Left,
    Right,
    Card,
    Accent,
    Reference,
    AxisX,
    AxisY,
    AxisZ,
    Ok,
    Warn,
    Dim,
    Text,
    Border,
    ControlBorder,
    Control,
    /// Legacy SVG role for conflicting sketch geometry and the conflict-state glyph.
    Note,
    NoteFill,
    /// Legacy SVG ink: lettering uses accent foreground; strokes use model highlights.
    White,
    /// Legacy SVG ink: hatch strokes use figure lines; filled silhouettes use model shadows.
    Black,
    Highlight,
    Shadow,
    /// Colour vision sample colours: Z axis blue, projected, X axis, bend up and bend down.
    Cv0,
    Cv1,
    Cv2,
    Cv3,
    Cv4,
    /// A colour of a theme thumbnail, from its `ThemeSample`.
    Slot(u8),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct P {
    pub ink: Ink,
    pub a: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct L {
    pub ink: Ink,
    pub a: f32,
    pub w: f32,
    /// Dash and gap, `[0.0, 0.0]` for a solid line.
    pub dash: [f32; 2],
    pub round: bool,
}

/// A vertical gradient over the figure's `y` range.
#[derive(Clone, Copy, Debug)]
pub(super) struct G {
    pub top: Ink,
    pub bottom: Ink,
    pub y: [f32; 2],
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Op {
    Rect {
        r: [f32; 4],
        radius: f32,
        fill: Option<P>,
        line: Option<L>,
    },
    Circle {
        c: [f32; 3],
        fill: Option<P>,
        line: Option<L>,
    },
    Poly {
        pts: &'static [[f32; 2]],
        closed: bool,
        fill: Option<P>,
        grad: Option<G>,
        line: Option<L>,
    },
    /// A straight line whose opacity runs from `a[0]` at the first point to `a[1]` at the second.
    Gradient {
        pts: [[f32; 2]; 2],
        w: f32,
        ink: Ink,
        a: [f32; 2],
    },
    /// A soft black ellipse: opaque `a` at the centre, clear at the edge.
    Glow {
        c: [f32; 4],
        a: f32,
    },
    Text {
        at: [f32; 2],
        size: f32,
        anchor: u8,
        ink: Ink,
        a: f32,
        s: &'static str,
        bold: bool,
    },
    Clip(&'static [[f32; 2]]),
    Unclip,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Figure {
    pub size: [f32; 2],
    pub ops: &'static [Op],
}

/// The twelve colours a theme thumbnail is drawn with: ground, bar and side panel, muted marks,
/// accent, the window face's top and bottom, grid, box top, box outline, box left, box right
/// and the thumbnail's border. A colour may carry alpha (a glass theme's panels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeSample {
    pub slots: [Color32; 12],
}

impl ThemeSample {
    /// A thumbnail of the theme whose tokens these are.
    pub fn from_tokens(t: &Tokens) -> ThemeSample {
        let mix = |a: Color32, b: Color32, f: f32| a.lerp_to_gamma(b, f);
        ThemeSample {
            slots: [
                t.dialog_footer,
                t.control_fill,
                t.form_dim.gamma_multiply(0.7),
                t.form_primary,
                t.viewport_top,
                t.viewport_bottom,
                t.form_dim.gamma_multiply(0.1),
                t.body,
                t.form_dim,
                mix(t.body, t.body_edge, 0.25),
                mix(t.body, t.body_edge, 0.5),
                t.dialog_border,
            ],
        }
    }

    /// The same colours with every alpha scaled (a glass theme's fills).
    pub fn glass(mut self, alpha: f32) -> ThemeSample {
        for slot in &mut self.slots[1..2] {
            *slot = slot.gamma_multiply(alpha);
        }
        self
    }
}

/// Largest side, in points, a figure is painted at; anything larger is skipped, not drawn wrong.
const MAX_SIDE: f32 = 16_384.0;
const MAX_POINTS: usize = 512;

struct Ctx<'a> {
    t: &'a Tokens,
    sample: Option<&'a ThemeSample>,
    /// Scoped Figure, ColourVision and Navigator palettes interpret the canonical SVG colour roles.
    palette: Palette,
    origin: Pos2,
    scale: f32,
}

#[derive(Clone, Copy)]
enum Palette {
    Figure,
    Mouse,
    ColourVision(usize),
    Navigator,
}

impl Ctx<'_> {
    fn ink(&self, ink: Ink, a: f32) -> Color32 {
        let t = self.t;
        let colour_vision = match self.palette {
            Palette::ColourVision(index) => Some(index),
            _ => None,
        };
        let semantic = if matches!(self.palette, Palette::Navigator) {
            match ink {
                Ink::Ground | Ink::Top => Some(t.navigator_face),
                Ink::Left => Some(t.navigator_face.lerp_to_gamma(t.navigator_border, 0.12)),
                Ink::Right => Some(t.navigator_face.lerp_to_gamma(t.navigator_border, 0.24)),
                Ink::Line => Some(t.figure_line),
                Ink::Text => Some(t.navigator_text),
                Ink::Accent => Some(t.navigator_hover),
                Ink::AxisX => Some(t.axis_x),
                Ink::AxisY => Some(t.axis_y),
                Ink::AxisZ => Some(t.axis_z),
                _ => None,
            }
        } else {
            match (colour_vision, ink) {
                (Some(0), Ink::Cv0) => Some(t.sketch_locked),
                (Some(1), Ink::Cv1) => Some(t.sketch_projected),
                (Some(2), Ink::Cv2 | Ink::AxisX) => Some(t.axis_x),
                (Some(2), Ink::Cv0 | Ink::AxisY) => Some(t.axis_y),
                (Some(2), Ink::AxisZ) => Some(t.axis_z),
                (Some(3), Ink::Cv1) => Some(t.bend_up),
                (Some(3), Ink::Cv3) => Some(t.bend_down),
                (Some(4), Ink::Cv3) => Some(solidcraft_theme::srgb(t.analysis.draft[0])),
                (Some(4), Ink::Cv1) => Some(solidcraft_theme::srgb(t.analysis.draft[1])),
                (Some(4), Ink::Cv4) => Some(solidcraft_theme::srgb(t.analysis.draft[2])),
                (Some(4), Ink::Black) => Some(solidcraft_theme::srgb(t.analysis.draft[2].map(|c| c * 0.6))),
                (Some(5), Ink::Cv2) => Some(t.error),
                (Some(5), Ink::NoteFill) => Some(t.timeline_item_error),
                _ => None,
            }
        };
        let c = semantic.unwrap_or_else(|| match ink {
            Ink::Ground => t.figure_ground,
            Ink::Line => t.figure_line,
            Ink::Top => t.figure_face_top,
            Ink::Left => t.figure_face_left,
            Ink::Right => t.figure_face_right,
            Ink::Card => t.figure_card,
            Ink::Accent => t.figure_accent,
            Ink::Reference => t.figure_reference,
            Ink::AxisX => t.figure_axis_x,
            Ink::AxisY => t.figure_axis_y,
            Ink::AxisZ => t.figure_axis_z,
            Ink::Ok => t.figure_ok,
            Ink::Warn => t.figure_warn,
            Ink::Dim => t.form_dim,
            Ink::Text => t.form_ink,
            Ink::Border => t.dialog_border,
            Ink::ControlBorder => t.control_border,
            Ink::Control => t.control_fill,
            Ink::Note => t.figure_conflict,
            Ink::NoteFill => t.pref_note_fill,
            Ink::White => t.figure_white,
            Ink::Black => t.figure_black,
            Ink::Highlight => t.figure_highlight,
            Ink::Shadow => t.figure_shadow,
            Ink::Cv0 => t.axis_z,
            Ink::Cv1 => t.sketch_projected,
            Ink::Cv2 => t.axis_x,
            Ink::Cv3 => t.bend_up,
            Ink::Cv4 => t.bend_down,
            Ink::Slot(n) => self.sample.and_then(|s| s.slots.get(n as usize).copied()).unwrap_or(Color32::TRANSPARENT),
        });
        if a >= 1.0 { c } else { c.gamma_multiply(a.clamp(0.0, 1.0)) }
    }

    fn text_ink(&self, ink: Ink, a: f32, text: &str) -> Color32 {
        if matches!(self.palette, Palette::Navigator) {
            let t = self.t;
            let axis = match text.trim_start_matches('-') {
                "X" => Some(t.axis_x),
                "Y" => Some(t.axis_y),
                "Z" => Some(t.axis_z),
                _ => None,
            };
            if let Some(axis) = axis {
                let ground = if matches!(ink, Ink::White) { axis } else { t.navigator_face };
                let intended = if matches!(ink, Ink::White) { t.on_accent } else { axis };
                if solidcraft_theme::contrast_ratio(intended, ground) >= 4.5 {
                    return intended;
                }
                // Lettering has its own foreground role. Preserve the actual axis colour on
                // discs and strokes, choosing a legible token only for the tiny glyph.
                return [intended, t.navigator_text, t.on_accent, t.tab_on_fill_dark]
                    .into_iter()
                    .max_by(|a, b| solidcraft_theme::contrast_ratio(*a, ground).total_cmp(&solidcraft_theme::contrast_ratio(*b, ground)))
                    .unwrap_or(intended);
            }
        }
        self.ink(ink, a)
    }

    fn at(&self, p: [f32; 2]) -> Pos2 {
        self.origin + vec2(p[0] * self.scale, p[1] * self.scale)
    }

    fn stroke(&self, line: &L) -> Stroke {
        let ink = match line.ink {
            Ink::White => Ink::Highlight,
            ink => ink,
        };
        Stroke::new((line.w * self.scale).clamp(0.0, 64.0), self.ink(ink, line.a))
    }
}

/// Paints `figure` into `rect`, scaled to fit and centred, with `Tokens::get()` colours.
pub(super) fn paint(p: &Painter, rect: Rect, figure: &Figure, sample: Option<&ThemeSample>, clip: Option<&[[f32; 2]]>) {
    paint_with_tokens(p, rect, figure, sample, clip, &Tokens::get(), Palette::Figure);
}

/// Clip every miniature-window operation, including its top bar, to its rounded outline.
/// Rectangular scissoring alone leaves the bar's square corners outside the rounded ground.
pub(super) fn paint_rounded(p: &Painter, rect: Rect, figure: &Figure, sample: &ThemeSample, radius: f32) {
    let size = rect.size();
    if !rect.is_finite() || !size.is_finite() || size.min_elem() < 1.0 || size.max_elem() > MAX_SIDE || !radius.is_finite() {
        return;
    }
    let [fw, fh] = figure.size;
    if !(fw > 0.0 && fh > 0.0) {
        return;
    }
    let scale = (size.x / fw).min(size.y / fh);
    let outline: Vec<_> =
        rounded(Rect::from_min_size(Pos2::ZERO, vec2(fw, fh)), radius.max(0.0) / scale).into_iter().map(|point| [point.x, point.y]).collect();
    paint(p, rect, figure, Some(sample), Some(&outline));
}

/// Colour-vision figure `index` (0 to 5: fixed and projected sketch lines, the axes, bends,
/// draft and a failed feature) in the semantic palette of `t`, the mode being previewed, without
/// global state. Any other index paints nothing.
pub fn paint_colour_vision(p: &Painter, rect: Rect, index: usize, t: &Tokens) {
    use super::preferences_figure_data as figures;
    let figure = match index {
        0 => &figures::COLOUR_VISION_FIXED,
        1 => &figures::COLOUR_VISION_PROJECTED,
        2 => &figures::COLOUR_VISION_AXES,
        3 => &figures::COLOUR_VISION_BENDS,
        4 => &figures::COLOUR_VISION_DRAFT,
        5 => &figures::COLOUR_VISION_FAILED,
        _ => return,
    };
    paint_with_tokens(p, rect, figure, None, None, t, Palette::ColourVision(index));
}

/// One signed world axis of the navigator figure, as the caller's camera sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavigatorAxis {
    /// The tip's name: `"x"`, `"-x"`, `"y"`, `"-y"`, `"z"` or `"-z"`.
    pub name: &'static str,
    /// The axis's world direction.
    pub direction: [f64; 3],
    /// The direction on screen per unit length: its parts along the camera's right and down.
    pub screen: Vec2,
    /// The direction along the camera's back (toward the viewer): the tips are drawn back to front.
    pub depth: f64,
}

/// Canonical navigator geometry with the real navigator palette; no global theme mutation.
/// `axes` are the six signed axes as the caller's camera poses them.
pub fn paint_navigation_axes(p: &Painter, rect: Rect, axes: &[NavigatorAxis]) {
    let Some((p, scale)) = navigation_canvas(p, rect) else { return };
    let t = Tokens::get();
    let c = rect.center();
    p.circle(c, 46.0 * scale, t.overlay.gamma_multiply(0.35), Stroke::new(scale, t.border.gamma_multiply(0.75)));
    let mut tips: Vec<_> =
        axes.iter().map(|axis| (axis, c + crate::view_compass::tip_offset([f64::from(axis.screen.x), f64::from(axis.screen.y)]) * scale)).collect();
    tips.sort_by(|a, b| a.0.depth.total_cmp(&b.0.depth));
    for (index, (axis, at)) in tips.iter().enumerate() {
        if index == 3 {
            p.circle(c, 3.6 * scale, t.text.gamma_multiply(0.9), Stroke::new(1.4 * scale, t.panel));
        }
        crate::icons::glyphs::axis_tip_scaled(&p, c, axis.name, axis.direction, *at, axis.depth, false, t, scale);
    }
}

/// The View Cube card shows three named faces, using the navigator's theme colours.
pub fn paint_navigation_cube(p: &Painter, rect: Rect) {
    let Some((p, scale)) = navigation_canvas(p, rect) else { return };
    let t = Tokens::get();
    let ctx = Ctx { t: &t, sample: None, palette: Palette::Navigator, origin: rect.center(), scale };
    let line = Stroke::new(1.2 * scale, t.navigator_border);
    let at = |x, y| ctx.at([x, y]);
    let left = at(-42.0, -24.0);
    let right = at(42.0, -24.0);
    let centre = at(0.0, -4.0);
    let down = vec2(0.0, 48.0 * scale);
    for (points, ink, id) in [
        ([left, at(0.0, -44.0), right, centre], Ink::Top, "view_cube.top"),
        ([left, centre, centre + down, left + down], Ink::Left, "view_cube.front"),
        ([centre, right, right + down, centre + down], Ink::Right, "view_cube.right"),
    ] {
        p.add(Shape::convex_polygon(points.to_vec(), ctx.ink(ink, 1.0), line));
        let label = solidcraft_ui_text::tr_by_id(id);
        let mut font = FontId::proportional((11.0 * scale).clamp(1.0, 64.0));
        let width = p.layout_no_wrap(label.to_owned(), font.clone(), t.navigator_text).size().x;
        font.size *= (36.0 * scale / width.max(1.0)).min(1.0);
        p.text(points[0].lerp(points[2], 0.5), Align2::CENTER_CENTER, label, font, t.navigator_text);
    }
}

/// An original flanged body in the navigator palette: the user's chosen body stands in its place.
pub fn paint_navigation_custom(p: &Painter, rect: Rect) {
    let Some((p, scale)) = navigation_canvas(p, rect) else { return };
    let t = Tokens::get();
    let ctx = Ctx { t: &t, sample: None, palette: Palette::Navigator, origin: rect.min, scale };
    let c = rect.center();
    let line = Stroke::new(1.4 * scale, ctx.ink(Ink::Line, 1.0));
    // Draw the lower flange, stem and upper flange from back to front. Curved faces
    // distinguish a body chosen from the design from a built-in navigator.
    for (radius, top, bottom) in [(33.0, 15.0, 25.0), (14.0, -16.0, 15.0), (24.0, -25.0, -15.0)] {
        let radius = radius * scale;
        let top = c + vec2(0.0, top * scale);
        let bottom = c + vec2(0.0, bottom * scale);
        let ellipse = vec2(radius, radius * 0.4);
        p.add(Shape::ellipse_filled(bottom, ellipse, ctx.ink(Ink::Right, 1.0)));
        p.add(Shape::ellipse_stroke(bottom, ellipse, line));
        let side = Rect::from_min_max(top - vec2(radius, 0.0), bottom + vec2(radius, 0.0));
        p.rect_filled(side, CornerRadius::ZERO, ctx.ink(Ink::Right, 1.0));
        p.rect_filled(Rect::from_min_max(side.min, bottom), CornerRadius::ZERO, ctx.ink(Ink::Left, 1.0));
        for x in [-radius, radius] {
            p.line_segment([top + vec2(x, 0.0), bottom + vec2(x, 0.0)], line);
        }
        p.add(Shape::ellipse_filled(top, ellipse, ctx.ink(Ink::Top, 1.0)));
        p.add(Shape::ellipse_stroke(top, ellipse, line));
    }
    let bore = c - vec2(0.0, 25.0 * scale);
    let bore_radii = vec2(6.0 * scale, 2.4 * scale);
    p.add(Shape::ellipse_filled(bore, bore_radii, ctx.ink(Ink::Right, 1.0)));
    p.add(Shape::ellipse_stroke(bore, bore_radii, line));
}

/// Preserve the mouse's figure palette, with slightly stronger lettering.
pub(super) fn paint_mouse(p: &Painter, rect: Rect) {
    paint_with_tokens(p, rect, &super::preferences_figure_data::MOUSE_MAPPING, None, None, &Tokens::get(), Palette::Mouse);
}

/// Match the navigator cards' drawing scale and safely bound their painter.
fn navigation_canvas(p: &Painter, rect: Rect) -> Option<(Painter, f32)> {
    let size = rect.size();
    if !rect.min.is_finite() || !size.is_finite() || size.min_elem() < 1.0 || size.max_elem() > MAX_SIDE {
        return None;
    }
    Some((p.with_clip_rect(rect.intersect(p.clip_rect())), (size.x / 172.5).min(size.y / 92.0)))
}

fn paint_with_tokens(
    p: &Painter,
    rect: Rect,
    figure: &Figure,
    sample: Option<&ThemeSample>,
    clip: Option<&[[f32; 2]]>,
    t: &Tokens,
    palette: Palette,
) {
    let size = rect.size();
    if !rect.min.is_finite() || !size.is_finite() || size.x < 1.0 || size.y < 1.0 || size.x > MAX_SIDE || size.y > MAX_SIDE {
        return;
    }
    let [fw, fh] = figure.size;
    if !(fw > 0.0 && fh > 0.0) {
        return;
    }
    let scale = (size.x / fw).min(size.y / fh);
    let fitted = Rect::from_center_size(rect.center(), vec2(fw * scale, fh * scale));
    let ctx = Ctx { t, sample, palette, origin: fitted.min, scale };
    let p = p.with_clip_rect(fitted.intersect(p.clip_rect()));
    let outer: Option<Vec<Pos2>> = clip.map(|c| c.iter().map(|&q| ctx.at(q)).collect());
    // Nested clips are inside one another in every figure, so the innermost one is the clip.
    let mut stack: Vec<Vec<Pos2>> = Vec::new();
    for op in figure.ops {
        match op {
            Op::Clip(points) if outer.is_none() => stack.push(points.iter().map(|&q| ctx.at(q)).collect()),
            Op::Unclip if outer.is_none() => {
                stack.pop();
            }
            Op::Clip(_) | Op::Unclip => {}
            Op::Rect { r, radius: 0.0, fill, line } if *r == [0.0, 0.0, fw, fh] => {
                // Shared card figures use concentric inner and outer corners.
                let radius = (f32::from(t.radius_lg) - t.space_4).max(0.0) / scale;
                draw(&p, &ctx, &Op::Rect { r: *r, radius, fill: *fill, line: *line }, outer.as_deref().or(stack.last().map(Vec::as_slice)));
            }
            _ => draw(&p, &ctx, op, outer.as_deref().or(stack.last().map(Vec::as_slice))),
        }
    }
}

fn draw(p: &Painter, ctx: &Ctx, op: &Op, clip: Option<&[Pos2]>) {
    match op {
        Op::Rect { r, radius, fill, line } => {
            let rect = Rect::from_min_size(ctx.at([r[0], r[1]]), vec2(r[2] * ctx.scale, r[3] * ctx.scale));
            if clip.is_some() || line.is_some_and(|l| l.dash[0] > 0.0 && l.dash[1] > 0.0) {
                let pts = rounded(rect, radius * ctx.scale);
                poly(p, ctx, &pts, true, fill, None, line, clip);
                return;
            }
            let corner = CornerRadius::same((radius * ctx.scale).clamp(0.0, 255.0).round() as u8);
            if let Some(f) = fill {
                p.rect_filled(rect, corner, ctx.ink(f.ink, f.a));
            }
            if let Some(l) = line {
                p.rect_stroke(rect, corner, ctx.stroke(l), StrokeKind::Middle);
            }
        }
        Op::Circle { c, fill, line } => {
            let centre = ctx.at([c[0], c[1]]);
            let radius = c[2] * ctx.scale;
            let dashed = line.as_ref().is_some_and(|l| l.dash[0] > 0.0 && l.dash[1] > 0.0);
            if clip.is_some() || dashed {
                let steps = if dashed { 72 } else { 24 };
                let pts: Vec<Pos2> = (0..steps)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / steps as f32;
                        centre + vec2(a.cos(), a.sin()) * radius
                    })
                    .collect();
                poly(p, ctx, &pts, true, fill, None, line, clip);
                return;
            }
            if let Some(f) = fill {
                p.circle_filled(centre, radius, ctx.ink(f.ink, f.a));
            }
            if let Some(l) = line {
                p.circle_stroke(centre, radius, ctx.stroke(l));
            }
        }
        Op::Poly { pts, closed, fill, grad, line } => {
            let points: Vec<Pos2> = pts.iter().map(|&q| ctx.at(q)).collect();
            poly(p, ctx, &points, *closed, fill, grad.as_ref(), line, clip);
        }
        Op::Gradient { pts, w, ink, a } => {
            let (from, to) = (ctx.at(pts[0]), ctx.at(pts[1]));
            let along = to - from;
            if clip.is_some() || !along.length().is_finite() || along.length() < 1e-3 {
                return;
            }
            let normal = vec2(-along.y, along.x).normalized() * ((w * ctx.scale).clamp(0.0, 64.0) * 0.5);
            let (start, end) = (ctx.ink(*ink, a[0]), ctx.ink(*ink, a[1]));
            let mut mesh = Mesh::default();
            mesh.colored_vertex(from + normal, start);
            mesh.colored_vertex(from - normal, start);
            mesh.colored_vertex(to - normal, end);
            mesh.colored_vertex(to + normal, end);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(Shape::mesh(mesh));
        }
        Op::Glow { c, a } => {
            let centre = ctx.at([c[0], c[1]]);
            let radius = vec2(c[2] * ctx.scale, c[3] * ctx.scale);
            glow(p, centre, radius, ctx.ink(Ink::Shadow, *a));
        }
        Op::Text { at, size, anchor, ink, a, s, .. } => {
            if clip.is_some() {
                return;
            }
            let align = match anchor {
                1 => Align2::CENTER_CENTER,
                2 => Align2::RIGHT_CENTER,
                _ => Align2::LEFT_CENTER,
            };
            // The board's captions are 6.5 to 7.5 units: too small to read at card size, so they
            // are drawn a third larger (never under 8 points). The SVG's `y` is the baseline, which
            // sits about 0.36 em below the middle of a line of digits and capitals.
            // Longer captions sit in tight pills and on box faces, so they are drawn slightly smaller than the board (egui's monospace face is wider than the board's).
            let grow = match s.chars().count() {
                0..=4 => 1.2,
                5..=6 => 0.9,
                _ => 0.76,
            };
            let size = (size * ctx.scale * grow).clamp(7.0, 256.0);
            let at = ctx.at(*at) - vec2(0.0, size * 0.36);
            let ink = ctx.text_ink(*ink, *a, s);
            let font = FontId::monospace(size);
            if matches!(ctx.palette, Palette::Mouse) {
                // A light optical emboldening preserves the original mono letterforms.
                let weight = 0.1 * ctx.scale;
                p.text(at - vec2(weight, 0.0), align, s, font.clone(), ink);
                p.text(at + vec2(weight, 0.0), align, s, font, ink);
            } else {
                p.text(at, align, s, font, ink);
            }
        }
        Op::Clip(_) | Op::Unclip => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn poly(p: &Painter, ctx: &Ctx, pts: &[Pos2], closed: bool, fill: &Option<P>, grad: Option<&G>, line: &Option<L>, clip: Option<&[Pos2]>) {
    if pts.len() < 2 || pts.len() > MAX_POINTS || pts.iter().any(|q| !q.is_finite()) {
        return;
    }
    let clipped;
    let (shape, fillable) = match clip {
        Some(c) if pts.len() >= 3 && closed => {
            clipped = clip_polygon(pts, c);
            (&clipped[..], clipped.len() >= 3)
        }
        _ => (pts, pts.len() >= 3 && closed),
    };
    if fillable {
        if let Some(g) = grad {
            let (top, bottom) = (ctx.ink(g.top, 1.0), ctx.ink(g.bottom, 1.0));
            let (y0, y1) = (ctx.at([0.0, g.y[0]]).y, ctx.at([0.0, g.y[1]]).y);
            let span = (y1 - y0).max(1e-3);
            fill_polygon(p, shape, |q| top.lerp_to_gamma(bottom, ((q.y - y0) / span).clamp(0.0, 1.0)));
        } else if let Some(f) = fill {
            let ink = match f.ink {
                Ink::Black => Ink::Shadow,
                ink => ink,
            };
            let c = ctx.ink(ink, f.a);
            fill_polygon(p, shape, |_| c);
        }
    }
    if let Some(l) = line {
        let stroke = ctx.stroke(l);
        if stroke.width <= 0.0 || stroke.color == Color32::TRANSPARENT {
            return;
        }
        let mut path = pts.to_vec();
        if closed {
            path.push(pts[0]);
        }
        let runs = match clip {
            Some(c) => clip_path(&path, c),
            None => vec![path],
        };
        for run in runs {
            if l.dash[0] > 0.0 && l.dash[1] > 0.0 {
                let dash = (l.dash[0] * ctx.scale).max(0.5);
                let gap = (l.dash[1] * ctx.scale).max(0.5);
                p.extend(super::dash::dashed_line(&run, p.clip_rect(), stroke, dash, gap));
            } else {
                p.add(Shape::line(run, stroke));
            }
        }
    }
}

fn rounded(rect: Rect, radius: f32) -> Vec<Pos2> {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5).max(0.0);
    if r < 0.01 {
        return vec![rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    }
    let mut out = Vec::with_capacity(28);
    for (centre, start) in [
        (rect.right_top() + vec2(-r, r), -90.0_f32),
        (rect.right_bottom() + vec2(-r, -r), 0.0),
        (rect.left_bottom() + vec2(r, -r), 90.0),
        (rect.left_top() + vec2(r, r), 180.0),
    ] {
        for k in 0..=6 {
            let a = (start + 90.0 * k as f32 / 6.0).to_radians();
            out.push(centre + vec2(a.cos(), a.sin()) * r);
        }
    }
    out
}

fn cross(o: Pos2, a: Pos2, b: Pos2) -> f32 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

fn is_convex(pts: &[Pos2]) -> bool {
    let n = pts.len();
    let mut sign = 0.0_f32;
    for i in 0..n {
        let c = cross(pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        if c.abs() < 1e-4 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// Fills a simple polygon with `colour_at` per vertex: as a convex polygon when it is one, else by
/// ear clipping (at most `MAX_POINTS` vertices).
fn fill_polygon(p: &Painter, pts: &[Pos2], colour_at: impl Fn(Pos2) -> Color32) {
    let n = pts.len();
    if !(3..=MAX_POINTS).contains(&n) {
        return;
    }
    let mut mesh = Mesh::default();
    for &q in pts {
        mesh.colored_vertex(q, colour_at(q));
    }
    if is_convex(pts) {
        for i in 1..n as u32 - 1 {
            mesh.add_triangle(0, i, i + 1);
        }
    } else {
        let area: f32 = (0..n).map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y).sum();
        let mut idx: Vec<usize> = if area >= 0.0 { (0..n).collect() } else { (0..n).rev().collect() };
        let mut guard = 0;
        while idx.len() > 3 && guard < n * n {
            guard += 1;
            let m = idx.len();
            let mut cut = None;
            for k in 0..m {
                let (a, b, c) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
                if cross(pts[a], pts[b], pts[c]) <= 0.0 {
                    continue;
                }
                let inside = idx.iter().any(|&o| {
                    o != a
                        && o != b
                        && o != c
                        && cross(pts[a], pts[b], pts[o]) >= 0.0
                        && cross(pts[b], pts[c], pts[o]) >= 0.0
                        && cross(pts[c], pts[a], pts[o]) >= 0.0
                });
                if !inside {
                    cut = Some(k);
                    break;
                }
            }
            let Some(k) = cut else { break };
            let (a, b, c) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            mesh.add_triangle(a as u32, b as u32, c as u32);
            idx.remove(k);
        }
        if idx.len() == 3 {
            mesh.add_triangle(idx[0] as u32, idx[1] as u32, idx[2] as u32);
        }
    }
    p.add(Shape::mesh(mesh));
}

fn glow(p: &Painter, centre: Pos2, radius: egui::Vec2, ink: Color32) {
    const SEGMENTS: u32 = 32;
    if !(radius.x > 0.0 && radius.y > 0.0) {
        return;
    }
    let mut mesh = Mesh::default();
    mesh.colored_vertex(centre, ink);
    for i in 0..=SEGMENTS {
        let a = std::f32::consts::TAU * i as f32 / SEGMENTS as f32;
        mesh.colored_vertex(centre + vec2(a.cos() * radius.x, a.sin() * radius.y), Color32::TRANSPARENT);
    }
    for i in 1..=SEGMENTS {
        mesh.add_triangle(0, i, i + 1);
    }
    p.add(Shape::mesh(mesh));
}

/// Sutherland-Hodgman clip of a polygon against a convex clip polygon of either winding.
fn clip_polygon(subject: &[Pos2], clip: &[Pos2]) -> Vec<Pos2> {
    let n = clip.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f32 = (0..n).map(|i| clip[i].x * clip[(i + 1) % n].y - clip[(i + 1) % n].x * clip[i].y).sum();
    let side = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut out = subject.to_vec();
    for i in 0..n {
        let (a, b) = (clip[i], clip[(i + 1) % n]);
        let inside = |q: Pos2| side * cross(a, b, q) >= 0.0;
        let input = std::mem::take(&mut out);
        if input.is_empty() {
            break;
        }
        for j in 0..input.len() {
            let (cur, prev) = (input[j], input[(j + input.len() - 1) % input.len()]);
            if inside(cur) {
                if !inside(prev) {
                    out.push(intersect(prev, cur, a, b));
                }
                out.push(cur);
            } else if inside(prev) {
                out.push(intersect(prev, cur, a, b));
            }
        }
    }
    out
}

fn intersect(p1: Pos2, p2: Pos2, a: Pos2, b: Pos2) -> Pos2 {
    let (d1, d2) = (p2 - p1, b - a);
    let den = d1.x * d2.y - d1.y * d2.x;
    if den.abs() < 1e-9 {
        return p1;
    }
    let t = ((a.x - p1.x) * d2.y - (a.y - p1.y) * d2.x) / den;
    pos2(p1.x + d1.x * t, p1.y + d1.y * t)
}

/// The parts of a polyline inside a convex clip polygon (Cyrus-Beck per segment).
fn clip_path(path: &[Pos2], clip: &[Pos2]) -> Vec<Vec<Pos2>> {
    let n = clip.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f32 = (0..n).map(|i| clip[i].x * clip[(i + 1) % n].y - clip[(i + 1) % n].x * clip[i].y).sum();
    let side = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut runs: Vec<Vec<Pos2>> = Vec::new();
    for w in path.windows(2) {
        let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
        let d = w[1] - w[0];
        let mut visible = true;
        for i in 0..n {
            let (a, b) = (clip[i], clip[(i + 1) % n]);
            let num = side * cross(a, b, w[0]);
            // The signed distance of the point at t from this edge is num + t * den.
            let den = side * cross(a, b, w[1]) - num;
            if den.abs() < 1e-9 {
                if num < 0.0 {
                    visible = false;
                    break;
                }
            } else {
                let t = -num / den;
                if den > 0.0 {
                    t0 = t0.max(t);
                } else {
                    t1 = t1.min(t);
                }
            }
        }
        if visible && t0 < t1 {
            let (a, b) = (w[0] + d * t0, w[0] + d * t1);
            match runs.last_mut() {
                Some(run) if run.last().is_some_and(|l| l.distance(a) < 1e-3) => run.push(b),
                _ => runs.push(vec![a, b]),
            }
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigator_palette_preserves_axis_hues_and_uses_legible_lettering() {
        for t in [Tokens::light(), Tokens::dark()] {
            let ctx = Ctx { t: &t, sample: None, palette: Palette::Navigator, origin: Pos2::ZERO, scale: 1.0 };
            assert_eq!(ctx.ink(Ink::Ground, 1.0), t.navigator_face);
            assert_eq!(ctx.ink(Ink::Line, 1.0), t.figure_line);
            assert_eq!(ctx.ink(Ink::Text, 1.0), t.navigator_text);
            for (ink, axis, label) in [(Ink::AxisX, t.axis_x, "X"), (Ink::AxisY, t.axis_y, "Y"), (Ink::AxisZ, t.axis_z, "Z")] {
                assert_eq!(ctx.ink(ink, 1.0), axis, "the navigator's real axis palette");
                assert!(solidcraft_theme::contrast_ratio(ctx.text_ink(Ink::White, 1.0, label), axis) >= 4.5);
                assert!(solidcraft_theme::contrast_ratio(ctx.text_ink(ink, 1.0, label), t.navigator_face) >= 4.5);
            }
            let ordinary = Ctx { palette: Palette::Figure, ..ctx };
            assert_eq!(ordinary.ink(Ink::AxisX, 1.0), t.figure_axis_x, "other illustrations keep their palette");
        }
    }

    #[test]
    fn rounded_rectangle_preserves_its_authored_dashes() {
        let ctx = crate::test_support::context();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let t = Tokens::light();
            let drawing = Ctx { t: &t, sample: None, palette: Palette::Figure, origin: pos2(10.0, 10.0), scale: 1.0 };
            draw(
                ui.painter(),
                &drawing,
                &Op::Rect {
                    r: [0.0, 0.0, 104.0, 54.0],
                    radius: 5.0,
                    fill: None,
                    line: Some(L { ink: Ink::Line, a: 1.0, w: 1.0, dash: [3.0, 3.0], round: false }),
                },
                None,
            );
        });
        output.textures_delta.clear();
        // A dashed outline is separate path segments, never a solid rectangle stroke.
        assert!(output.shapes.len() > 4);
        assert!(output.shapes.iter().all(|shape| !matches!(shape.shape, Shape::Rect(_))));
    }

    fn square() -> Vec<Pos2> {
        vec![pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 10.0), pos2(0.0, 10.0)]
    }

    #[test]
    fn clipping_a_square_to_a_triangle_keeps_the_overlap() {
        let tri = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(0.0, 10.0)];
        let out = clip_polygon(&square(), &tri);
        let n = out.len();
        let area: f32 = (0..n).map(|i| out[i].x * out[(i + 1) % n].y - out[(i + 1) % n].x * out[i].y).sum::<f32>().abs() / 2.0;
        assert!((area - 50.0).abs() < 1e-3, "{area}");
    }

    #[test]
    fn a_path_is_cut_at_the_clip_edge() {
        let tri = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(0.0, 10.0)];
        let runs = clip_path(&[pos2(-5.0, 2.0), pos2(15.0, 2.0)], &tri);
        assert_eq!(runs.len(), 1);
        assert!((runs[0][0].x - 0.0).abs() < 1e-3 && (runs[0][1].x - 8.0).abs() < 1e-3, "{:?}", runs);
    }

    #[test]
    fn concave_polygons_are_detected() {
        assert!(is_convex(&square()));
        assert!(!is_convex(&[pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(5.0, 2.0), pos2(10.0, 10.0), pos2(0.0, 10.0)]));
    }
}
