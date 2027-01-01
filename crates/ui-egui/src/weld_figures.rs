//! Weld sections for the Size sketch, in 176 × 120 drawing coordinates.
//! These are illustrations only; a click on a dimension's letter focuses its form field.
//!
//! One look for every type: parts are grey with a dark outline, the weld is the accent colour,
//! a size is a thin line with a tick across each end and its letter beside it. Only the sizes
//! the panel has a box for are dimensioned, and the one being typed is drawn stronger.

use cad_geom::det::DetMath;
use egui::{Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, TextFormat, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;

use solidcraft_ui_intent::form::weld::Face;
pub(crate) use solidcraft_ui_intent::form::weld::{FigureState, SizeFigure};

/// Outlines of parts and welds.
const OUTLINE: f32 = 1.2;
/// Dimension lines and their ticks.
const DIMENSION: f32 = 0.9;
/// The dimension of the size being typed.
const STRONG: f32 = 2.2;
/// Extension lines and leaders.
const THIN: f32 = 0.6;
/// Half the length of a dimension's end tick.
const TICK: f32 = 3.0;
/// Segments in a drawn curve.
const CURVE: usize = 32;

// The groove section: two plates of one thickness, welded from the top face.
const GROOVE_TOP: f32 = 46.0;
const GROOVE_THICKNESS: f32 = 40.0;
const GROOVE_BOTTOM: f32 = GROOVE_TOP + GROOVE_THICKNESS;
const GROOVE_CENTRE: f32 = 88.0;
/// Rows the groove's fill is cut into (each row is a convex strip, whatever the wall's shape).
const GROOVE_ROWS: usize = 80;
/// How far a concave face dips under the plates' surface.
const DIP: f32 = 6.0;

pub(crate) fn from_panel(p: &crate::weld_panel::WeldPanelState) -> FigureState {
    let s = &p.size;
    let fields = [
        ("a", &s.a),
        ("z", &s.z),
        ("z1", &s.z1),
        ("z2", &s.z2),
        ("h", &s.h),
        ("s", &s.s),
        ("d", &s.d),
        ("w", &s.w),
        ("t", &s.t),
        ("l", &s.l),
        ("e", &s.e),
        ("n", &s.n),
        ("o", &p.overlap),
    ];
    let mut values: std::collections::BTreeMap<&'static str, f64> =
        fields.into_iter().filter_map(|(key, text)| crate::ui_kit::parse_number(text).filter(|v| *v >= 0.0).map(|v| (key, v))).collect();
    // a leg left empty is the equal leg of the size that is kept
    if p.legs_unequal() {
        let equal = if p.size_by_leg { values.get("z").copied() } else { values.get("a").map(|a| a * std::f64::consts::SQRT_2) };
        if let Some(equal) = equal {
            for key in ["z1", "z2"] {
                values.entry(key).or_insert(equal);
            }
        }
    }
    let mut shown: std::collections::BTreeSet<&'static str> = p.size_letters().into_iter().collect();
    // a fillet's penetration depth has its box under Advanced
    if p.weld_type == crate::weld_panel::WeldType::Fillet && p.advanced_open {
        shown.insert("s");
    }
    FigureState {
        face: p.face,
        blend_toes: p.blend_toes,
        // on a sketch a groove's side is the plate prepared, and a groove cut from both faces is
        // welded from both
        side: if p.floating && p.weld_type == crate::weld_panel::WeldType::Butt { 0 } else { p.side },
        // (a weld of its own on the other side is not this one mirrored)
        both_sides: (p.both_sides && p.other.is_none()) || (p.floating && matches!(p.groove_name(), "x" | "k" | "uu" | "jj")),
        partial: p.partial_penetration,
        root: p.root,
        groove: p.groove,
        tack_mode: p.tack_mode,
        rows: p.rows_separate(),
        smooth_edges: p.smooth_edges_built(),
        mitre: p.mitre_joint && matches!(p.weld_type, crate::weld_panel::WeldType::Butt | crate::weld_panel::WeldType::Edge),
        // (not to scale: a tip-ignition collar is a twentieth of the stud high)
        stud_collar: match p.process.as_str() {
            "784" | "785" => [6.0, 4.0],
            "786" => [3.0, 2.0],
            _ => [9.0, 8.0],
        },
        values,
        shown,
        highlight: None,
    }
}

pub(crate) struct FigureResponse {
    pub response: egui::Response,
    pub focus: Option<&'static str>,
}

pub(crate) fn paint_size_figure(ui: &mut egui::Ui, tokens: &Tokens, figure: SizeFigure, state: &FigureState, width: f32) -> FigureResponse {
    // The caller supplies layout points; reject invalid sizes before allocating or painting.
    let width = if width.is_finite() { width.max(0.0) } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, width * 120.0 / 176.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), tr!("ui.weld.size.sketch")));
    if width == 0.0 || !ui.is_rect_visible(rect) {
        return FigureResponse { response, focus: None };
    }
    let drawing = Drawing { painter: ui.painter(), origin: rect.min, scale: width / 176.0, tokens, state, figure, labels: Default::default() };
    match figure {
        SizeFigure::Fillet => drawing.fillet(),
        SizeFigure::Groove | SizeFigure::Edge if state.mitre => drawing.mitre(),
        SizeFigure::Groove => drawing.groove(),
        SizeFigure::Spot => drawing.spot(),
        SizeFigure::Plug => drawing.plug(),
        SizeFigure::Stud => drawing.stud(),
        SizeFigure::Overlay => drawing.overlay(),
        SizeFigure::Edge => drawing.edge(),
        SizeFigure::Seam => drawing.seam(),
        SizeFigure::Tack => drawing.tack(),
    }
    let mut focus = None;
    for (letter, bounds) in drawing.labels.into_inner() {
        let hit = bounds.expand(tokens.space_3).intersect(rect);
        let button = ui.interact(hit, ui.make_persistent_id(("dimension", letter)), Sense::click());
        solidcraft_ui_registry::publish_target(&format!("weld:dimension:{letter}"), hit);
        if button.clicked() {
            focus = Some(letter);
        }
    }
    FigureResponse { response, focus }
}

/// One side of a groove, by how the plate's edge is prepared.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wall {
    /// A square edge of a square butt joint.
    Square,
    /// The square edge of the plate that is not prepared (bevel, J, HY and K joints).
    Straight,
    /// Bevelled down to the root (V and bevel).
    Bevel,
    /// Bevelled down to a broad root face (Y and HY).
    Land,
    /// Rounded out above a root face (U and J).
    Round,
    /// Bevelled from both faces to a root at mid-thickness (X and K).
    Double,
    /// Rounded out from both faces above a root face at mid-thickness (double U and double J).
    DoubleRound,
    /// A round bar or tube as thick as the plates, nearest the middle at mid-thickness (flares).
    Flare,
}

impl Wall {
    /// Half the joint's opening on this side at depth `d` (0 at the welded face, 1 at the far one).
    fn half(self, d: f32) -> f32 {
        const GAP: f32 = 3.0;
        match self {
            Wall::Square => 5.0,
            Wall::Straight => GAP,
            Wall::Bevel => GAP + 18.0 * (1.0 - d).max(0.0),
            Wall::Land => GAP + 18.0 * (1.0 - d / 0.65).max(0.0),
            Wall::Round => {
                let u = (d / 0.7).min(1.0);
                GAP + 13.0 * (1.0 - u * u).max(0.0).sqrt() + 4.0 * (1.0 - u)
            }
            Wall::Double => GAP + 16.0 * (1.0 - 2.0 * d).abs(),
            Wall::DoubleRound => {
                // the U above from each face, its root face at mid-thickness
                let u = ((1.0 - (1.0 - 2.0 * d).abs()) / 0.85).min(1.0);
                GAP + 10.0 * (1.0 - u * u).max(0.0).sqrt() + 3.0 * (1.0 - u)
            }
            Wall::Flare => {
                let across = 1.0 - 2.0 * d;
                1.0 + 0.5 * GROOVE_THICKNESS * (1.0 - (1.0 - across * across).max(0.0).sqrt())
            }
        }
    }
}

/// What one run of a groove weld left on its face, for the dimensions.
struct Run {
    /// The middle of the joint's opening, on the plates' surface.
    face: Pos2,
    /// The top of the cap, or the bottom of a concave face's dip.
    crown: Pos2,
    /// Where the cap ends on the left plate.
    toe: f32,
    /// The left edge of the joint's opening.
    edge: f32,
    /// The left end of the run's far end.
    end: f32,
}

struct Drawing<'a> {
    painter: &'a Painter,
    origin: Pos2,
    scale: f32,
    tokens: &'a Tokens,
    state: &'a FigureState,
    figure: SizeFigure,
    labels: std::cell::RefCell<Vec<(&'static str, Rect)>>,
}

impl Drawing<'_> {
    /// A fillet on the other side lies in the standing part's other corner.
    fn flip_x(&self) -> bool {
        self.state.side == 1 && self.figure == SizeFigure::Fillet
    }

    /// A groove weld on the other side is welded from the plates' other face.
    fn flip_y(&self) -> bool {
        self.state.side == 1 && self.figure == SizeFigure::Groove
    }

    fn point(&self, p: Pos2) -> Pos2 {
        let x = if self.flip_x() { 176.0 - p.x } else { p.x };
        let y = if self.flip_y() { 120.0 - p.y } else { p.y };
        self.origin + vec2(x, y) * self.scale
    }

    fn stroke(&self, width: f32, color: Color32) -> Stroke {
        let pixels_per_point = self.painter.ctx().pixels_per_point();
        Stroke::new((width * self.scale * pixels_per_point).round().max(1.0) / pixels_per_point, color)
    }

    fn line(&self, a: Pos2, b: Pos2, width: f32, color: Color32) {
        self.painter.line_segment([self.point(a), self.point(b)], self.stroke(width, color));
    }

    fn polyline(&self, points: &[Pos2], width: f32, color: Color32) {
        let points: Vec<Pos2> = points.iter().map(|p| self.point(*p)).collect();
        self.painter.add(Shape::line(points, self.stroke(width, color)));
    }

    /// A convex shape, filled.
    fn fill(&self, polygon: &[Pos2], color: Color32) {
        self.painter.add(Shape::convex_polygon(polygon.iter().map(|p| self.point(*p)).collect(), color, Stroke::NONE));
    }

    fn outline(&self, polygon: &[Pos2]) {
        let stroke = self.stroke(OUTLINE, self.tokens.icon);
        // Separate edges and disks give round joins at every corner.
        for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)).take(polygon.len()) {
            self.painter.line_segment([self.point(*a), self.point(*b)], stroke);
            self.painter.circle_filled(self.point(*a), stroke.width * 0.5, stroke.color);
        }
    }

    /// The area between two lines of as many points each. Every piece of it is a convex quad, so
    /// a curved or notched area never goes through the convex-polygon filler.
    fn strip(&self, a: &[Pos2], b: &[Pos2], color: Color32) {
        let count = a.len().min(b.len());
        if count < 2 {
            return;
        }
        let mut mesh = egui::Mesh::default();
        for (p, q) in a.iter().zip(b) {
            mesh.colored_vertex(self.point(*p), color);
            mesh.colored_vertex(self.point(*q), color);
        }
        for i in 0..count - 1 {
            let k = (2 * i) as u32;
            mesh.add_triangle(k, k + 2, k + 1);
            mesh.add_triangle(k + 1, k + 2, k + 3);
        }
        self.painter.add(mesh);
    }

    /// A part in section: a grey rectangle with its outline.
    fn part(&self, min: Pos2, max: Pos2) {
        let corners = [min, pos2(max.x, min.y), max, pos2(min.x, max.y)];
        self.fill(&corners, self.tokens.figure_face_left);
        self.outline(&corners);
    }

    /// A weld between its root and its face, as a fan from the root: right for a convex and a
    /// concave face alike.
    fn bead(&self, root: Pos2, face: &[Pos2]) {
        let color = self.tokens.accent;
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(self.point(root), color);
        for p in face {
            mesh.colored_vertex(self.point(*p), color);
        }
        for i in 1..face.len() {
            mesh.add_triangle(0, i as u32, i as u32 + 1);
        }
        self.painter.add(mesh);
        let mut outline = vec![root];
        outline.extend_from_slice(face);
        outline.push(root);
        self.polyline(&outline, OUTLINE, self.tokens.icon);
    }

    /// Whether the panel has a box for this size now.
    fn shows(&self, letter: &str) -> bool {
        self.state.shown.contains(letter)
    }

    /// A size typed as a number above zero.
    fn value(&self, letter: &str) -> Option<f64> {
        self.state.values.get(letter).copied().filter(|v| *v > 0.0)
    }

    /// The size's line from `a` to `b` with a tick across each end. `over_weld`: it lies on the bead.
    fn dimension(&self, letter: &'static str, a: Pos2, b: Pos2, over_weld: bool) {
        let strong = self.state.highlight == Some(letter);
        let color = if over_weld {
            self.tokens.on_accent
        } else if strong {
            self.tokens.text
        } else {
            self.tokens.text_dim
        };
        let width = if strong { STRONG } else { DIMENSION };
        let direction = unit(b - a);
        let across = vec2(-direction.y, direction.x) * TICK;
        self.line(a, b, width, color);
        self.line(a - across, a + across, width, color);
        self.line(b - across, b + across, width, color);
    }

    /// An extension line or a leader: thinner and paler than a dimension line.
    fn leader(&self, a: Pos2, b: Pos2) {
        self.line(a, b, THIN, self.tokens.text_dim.gamma_multiply(0.7));
    }

    /// The size's letter, centred on `at.y`. `anchor`: 0 starts the letter at `at.x`, 0.5 centres
    /// it there, 1 ends it there.
    fn label(&self, letter: &'static str, at: Pos2, anchor: f32) {
        let anchor = if self.flip_x() { 1.0 - anchor } else { anchor };
        let font_id = self.letter_font();
        let mut job = egui::text::LayoutJob::default();
        job.append(
            solidcraft_ui_text::tr_by_id(&format!("ui.weld.dim.{letter}")),
            0.0,
            TextFormat { font_id, color: self.tokens.text, italics: true, ..Default::default() },
        );
        let galley = self.painter.layout_job(job);
        let centre = self.point(at);
        let origin = pos2(centre.x - galley.size().x * anchor, centre.y - galley.size().y / 2.0);
        let bounds = Rect::from_min_size(origin, galley.size());
        if self.state.highlight == Some(letter) {
            self.painter.rect_filled(
                bounds.expand2(vec2(self.tokens.space_3, self.tokens.space_2 / 2.0)),
                self.tokens.radius_sm,
                self.tokens.selected_bg,
            );
        }
        self.labels.borrow_mut().push((letter, bounds));
        self.painter.galley(origin, galley, self.tokens.text);
    }

    /// The face height `h` between the parts' surface and the cap's top (or the bottom of a
    /// concave face's dip), with its letter out beyond the face.
    fn face_height(&self, face: Pos2, crown: Pos2) {
        let raised = crown.y < face.y;
        self.dimension("h", face, crown, raised);
        let outer = if raised { crown } else { face };
        self.leader(outer, pos2(face.x, face.y - 19.0));
        self.label("h", pos2(face.x, face.y - 27.0), 0.5);
    }

    /// The two legs as drawn (on the standing part, on the lower part): equal, or in the
    /// proportion of the two legs typed.
    fn legs(&self) -> (f32, f32) {
        const LEG: f32 = 30.0;
        if self.shows("z1")
            && let (Some(first), Some(second)) = (self.value("z1"), self.value("z2"))
        {
            let longest = first.max(second);
            let leg = |z: f64| (LEG + 4.0) * ((z / longest) as f32).clamp(0.4, 1.0);
            return (leg(first), leg(second));
        }
        (LEG, LEG)
    }

    fn fillet(&self) {
        // the lower part's top face, and the standing part's face the bead lies against
        const FLOOR: f32 = 76.0;
        const WALL: f32 = 78.0;
        self.part(pos2(10.0, FLOOR), pos2(166.0, FLOOR + 16.0));
        self.part(pos2(WALL - 18.0, 10.0), pos2(WALL, FLOOR));
        let (vertical, horizontal) = self.legs();
        let root = pos2(WALL, FLOOR);
        let top = pos2(WALL, FLOOR - vertical);
        let toe = pos2(WALL + horizontal, FLOOR);
        let middle = top.lerp(toe, 0.5);
        let normal = unit(vec2(vertical, -horizontal));
        let rise = match self.state.face {
            Face::Convex => 7.0,
            Face::Concave => -7.0,
            Face::Standard | Face::Flat => 0.0,
        };
        let crown = middle + normal * rise;
        // a penetration depth reaches past the corner, into the joint
        let deep = self.shows("s");
        let start = if deep { root - normal * 6.0 } else { root };
        let face = arc(top, toe, rise);
        self.bead(start, &face);
        if self.state.both_sides {
            let mirror = |p: Pos2| pos2(2.0 * (WALL - 9.0) - p.x, p.y);
            let other: Vec<Pos2> = face.iter().map(|p| mirror(*p)).collect();
            self.bead(mirror(start), &other);
        }
        if self.shows("a") {
            // the throat ends on the straight face, or on a concave face itself
            let end = if rise < 0.0 { crown } else { middle };
            self.dimension("a", root, end, true);
            let clear = pos2(end.x, end.y - (rise * 1.3).max(0.0));
            self.leader(clear, pos2(end.x, 31.0));
            self.label("a", pos2(end.x, 23.0), 0.5);
        }
        if self.shows("h") && rise != 0.0 {
            self.dimension("h", middle, crown, rise > 0.0);
            let outer = if rise > 0.0 { crown } else { middle };
            if self.shows("a") {
                // the throat's letter is above: this one goes beside the face
                self.leader(outer, pos2(WALL + 32.0, outer.y));
                self.label("h", pos2(WALL + 34.0, outer.y), 0.0);
            } else {
                self.leader(outer, pos2(outer.x, 31.0));
                self.label("h", pos2(outer.x, 23.0), 0.5);
            }
        }
        let under = FLOOR + 26.0;
        for letter in ["z", "z2"] {
            if self.shows(letter) {
                self.leader(root, pos2(WALL, under + 3.0));
                self.leader(toe, pos2(toe.x, under + 3.0));
                self.dimension(letter, pos2(WALL, under), pos2(toe.x, under), false);
                self.label(letter, pos2(toe.x + 5.0, under), 0.0);
            }
        }
        if self.shows("z1") {
            let beside = WALL + 46.0;
            self.leader(top, pos2(beside + 3.0, top.y));
            self.leader(toe, pos2(beside + 3.0, FLOOR));
            self.dimension("z1", pos2(beside, top.y), pos2(beside, FLOOR), false);
            self.label("z1", pos2(beside + 5.0, (top.y + FLOOR) / 2.0), 0.0);
        }
        if deep {
            self.dimension("s", root, start, true);
            self.leader(start, pos2(start.x, FLOOR + 22.0));
            self.label("s", pos2(start.x - 2.0, FLOOR + 30.0), 1.0);
        }
    }

    fn groove(&self) {
        let t = self.tokens;
        let (left, right) = match self.state.groove {
            0 => (Wall::Square, Wall::Square),
            2 => (Wall::Straight, Wall::Bevel),
            3 => (Wall::Round, Wall::Round),
            4 => (Wall::Straight, Wall::Round),
            5 => (Wall::Land, Wall::Land),
            6 => (Wall::Straight, Wall::Land),
            7 => (Wall::Double, Wall::Double),
            8 => (Wall::Straight, Wall::Double),
            9 => (Wall::DoubleRound, Wall::DoubleRound),
            10 => (Wall::Straight, Wall::DoubleRound),
            11 => (Wall::Straight, Wall::Flare),
            12 => (Wall::Flare, Wall::Flare),
            _ => (Wall::Bevel, Wall::Bevel),
        };
        // the two plates, each from its outer end to its prepared edge
        let depths: Vec<f32> = (0..=GROOVE_ROWS).map(|i| i as f32 / GROOVE_ROWS as f32).collect();
        let level = |d: f32| GROOVE_TOP + GROOVE_THICKNESS * d;
        let left_wall: Vec<Pos2> = depths.iter().map(|d| pos2(GROOVE_CENTRE - left.half(*d), level(*d))).collect();
        let right_wall: Vec<Pos2> = depths.iter().map(|d| pos2(GROOVE_CENTRE + right.half(*d), level(*d))).collect();
        let end = |x: f32| -> Vec<Pos2> { depths.iter().map(|d| pos2(x, level(*d))).collect() };
        self.strip(&end(20.0), &left_wall, t.figure_face_left);
        self.strip(&right_wall, &end(156.0), t.figure_face_left);
        for (wall, x) in [(&left_wall, 20.0), (&right_wall, 156.0)] {
            let mut outline = vec![pos2(x, GROOVE_TOP)];
            outline.extend_from_slice(wall);
            outline.extend([pos2(x, GROOVE_BOTTOM), pos2(x, GROOVE_TOP)]);
            self.polyline(&outline, OUTLINE, t.icon);
        }
        // X and K joints have their root at mid-thickness: one run from each face fills them
        // (a flare groove's two rounds leave a channel on each face in the same way)
        let double = [left, right].iter().any(|w| matches!(w, Wall::Double | Wall::DoubleRound | Wall::Flare));
        let both = self.state.both_sides;
        let partial = self.state.partial;
        let depth = match (partial, double || both) {
            (false, _) if double => 0.5,
            (false, _) => 1.0,
            (true, true) => 0.3,
            (true, false) => 0.6,
        };
        let near = self.groove_run(left, right, false, depth);
        if both && (double || partial) {
            self.groove_run(left, right, true, depth);
        } else if !double && !partial {
            // the root of a joint welded through from one face
            let (from, to) = (GROOVE_CENTRE - left.half(1.0), GROOVE_CENTRE + right.half(1.0));
            match self.state.root {
                2 => self.root_bead(from, to, 7.0, 5.0),
                // both sides of a joint prepared from one face: a backing run on the far face
                _ if both => self.root_bead(from, to, 7.0, 5.0),
                1 => self.root_bead(from, to, 2.0, 3.0),
                _ => {}
            }
        }
        if self.shows("h") && near.crown != near.face {
            self.face_height(near.face, near.crown);
        }
        if self.shows("o") && self.state.blend_toes {
            let above = GROOVE_TOP - 14.0;
            self.leader(pos2(near.toe, GROOVE_TOP), pos2(near.toe, above - 3.0));
            self.leader(pos2(near.edge, GROOVE_TOP - 3.0), pos2(near.edge, above - 3.0));
            self.dimension("o", pos2(near.toe, above), pos2(near.edge, above), false);
            self.label("o", pos2(near.toe - 4.0, above), 1.0);
        }
        if self.shows("s") && partial {
            let beside = 12.0;
            let reached = level(depth);
            self.leader(pos2(20.0, GROOVE_TOP), pos2(beside - 3.0, GROOVE_TOP));
            self.leader(pos2(near.end, reached), pos2(beside - 3.0, reached));
            self.dimension("s", pos2(beside, GROOVE_TOP), pos2(beside, reached), false);
            self.label("s", pos2(beside, GROOVE_TOP - 9.0), 0.5);
        }
        // a floating groove's plates are not drawn: their thickness, and its width and gap below
        if self.shows("t") {
            let beside = 164.0;
            self.leader(pos2(156.0, GROOVE_TOP), pos2(beside + 3.0, GROOVE_TOP));
            self.leader(pos2(156.0, GROOVE_BOTTOM), pos2(beside + 3.0, GROOVE_BOTTOM));
            self.dimension("t", pos2(beside, GROOVE_TOP), pos2(beside, GROOVE_BOTTOM), false);
            self.label("t", pos2(beside, GROOVE_TOP - 9.0), 0.5);
            let across = |name: &str, d: f32, y: f32| {
                let (from, to) = (GROOVE_CENTRE - left.half(d), GROOVE_CENTRE + right.half(d));
                self.leader(pos2(from, level(d)), pos2(from, y + 3.0));
                self.leader(pos2(to, level(d)), pos2(to, y + 3.0));
                self.dimension("", pos2(from, y), pos2(to, y), false);
                self.letter(name, pos2(to + 5.0, y));
            };
            across("W", 0.0, GROOVE_BOTTOM + 22.0);
            across("b", if double { 0.5 } else { 1.0 }, GROOVE_BOTTOM + 11.0);
        }
    }

    /// A touching mitre (B18) seen along its seam where the two parts meet square: the corner,
    /// the mitre down its middle, and the bead over the corner: the flush mark on both skins
    /// (Standard, Flat), an arc through the toes `w` apart with its crest `h` out (Convex), run
    /// out `o` past each toe (Blended toes).
    fn mitre(&self) {
        let t = self.tokens;
        const CORNER: Pos2 = pos2(88.0, 40.0);
        const THICK: f32 = 14.0;
        const LONG: f32 = 60.0;
        const TOE: f32 = 14.0;
        const CREST: f32 = 8.0;
        const RUN: f32 = 10.0;
        // the outer skin `a` across the mitre (right: the first part), down its 45° face
        let skin = |a: f32| pos2(CORNER.x + a, CORNER.y + a.abs());
        let inner = pos2(CORNER.x, CORNER.y + THICK * std::f32::consts::SQRT_2);
        for side in [1.0_f32, -1.0] {
            let end = skin(side * LONG / std::f32::consts::SQRT_2);
            let back = end + vec2(-side, 1.0) * (THICK / std::f32::consts::SQRT_2);
            let plate = [CORNER, end, back, inner];
            self.fill(&plate, t.figure_face_left);
            self.outline(&plate);
        }
        let crest = pos2(CORNER.x, CORNER.y - CREST);
        let face: Vec<Pos2> = if self.state.blend_toes {
            // from each skin's far point along it, level at the crest
            let curve = |side: f32| -> Vec<Pos2> {
                let p0 = skin(side * (TOE + RUN));
                let p1 = p0 + vec2(-side, -1.0) * ((TOE + RUN) / 2.5 / std::f32::consts::SQRT_2);
                let p2 = crest + vec2(side, 0.0) * ((TOE + RUN) / 2.5);
                (0..=CURVE)
                    .map(|i| {
                        let s = i as f32 / CURVE as f32;
                        let u = 1.0 - s;
                        (p0.to_vec2() * (u * u * u)
                            + p1.to_vec2() * (3.0 * u * u * s)
                            + p2.to_vec2() * (3.0 * u * s * s)
                            + crest.to_vec2() * (s * s * s))
                            .to_pos2()
                    })
                    .collect()
            };
            let mut face = curve(-1.0);
            face.extend(curve(1.0).into_iter().rev().skip(1));
            face
        } else if self.state.face == Face::Convex {
            arc(skin(-TOE), skin(TOE), skin(TOE).y - crest.y)
        } else {
            // the flush mark on both skins
            let off = 3.0;
            vec![
                skin(-TOE / 2.0),
                skin(-TOE / 2.0) + vec2(-1.0, -1.0) * (off / std::f32::consts::SQRT_2),
                pos2(CORNER.x, CORNER.y - off * std::f32::consts::SQRT_2),
                skin(TOE / 2.0) + vec2(1.0, -1.0) * (off / std::f32::consts::SQRT_2),
                skin(TOE / 2.0),
            ]
        };
        self.bead(CORNER, &face);
        // the mitre, down the corner's middle
        self.line(CORNER, inner, THIN, t.icon);
        if self.shows("h") {
            // up the middle of the bead, its letter out to the left
            self.dimension("h", CORNER, crest, true);
            self.leader(crest, pos2(CORNER.x - 26.0, crest.y));
            self.label("h", pos2(CORNER.x - 29.0, crest.y), 1.0);
        }
        if self.shows("w") {
            let above = 14.0;
            // (an edge weld's flush mark, half as wide in the sketch)
            let toe = if self.state.blend_toes || self.state.face == Face::Convex { TOE } else { TOE / 2.0 };
            for a in [-toe, toe] {
                self.leader(skin(a), pos2(skin(a).x, above + 3.0));
            }
            self.dimension("w", pos2(CORNER.x - toe, above), pos2(CORNER.x + toe, above), false);
            self.label("w", pos2(CORNER.x + toe + 4.0, above), 0.0);
        }
        if self.shows("o") && self.state.blend_toes {
            let above = 30.0;
            let (toe, far) = (skin(TOE), skin(TOE + RUN));
            self.leader(toe, pos2(toe.x, above + 3.0));
            self.leader(far, pos2(far.x, above + 3.0));
            self.dimension("o", pos2(toe.x, above), pos2(far.x, above), false);
            self.label("o", pos2(far.x + 4.0, above), 0.0);
        }
        if self.shows("s") {
            // from the crest down the mitre, its letter out to the right, past the plate's end
            let root = CORNER.y + CREST;
            for y in [crest.y, root] {
                self.leader(pos2(CORNER.x, y), pos2(147.0, y));
            }
            self.dimension("s", pos2(144.0, crest.y), pos2(144.0, root), false);
            self.label("s", pos2(150.0, CORNER.y), 0.0);
        }
    }

    /// The dimension letters' font: the body size, growing with the figure up to a fifth larger.
    fn letter_font(&self) -> FontId {
        let zoom = self.scale.clamp(1.0, 1.2);
        FontId::monospace(self.tokens.font_body * zoom)
    }

    /// A dimension's letter with no box of its own in the list under the sketch, so no click of it
    /// asks for one. Starts at `at.x`, centred on `at.y`.
    fn letter(&self, letter: &str, at: Pos2) {
        let font_id = self.letter_font();
        let mut job = egui::text::LayoutJob::default();
        job.append(letter, 0.0, TextFormat { font_id, color: self.tokens.text, italics: true, ..Default::default() });
        let galley = self.painter.layout_job(job);
        let origin = self.point(at) - vec2(0.0, galley.size().y / 2.0);
        self.painter.galley(origin, galley, self.tokens.text);
    }

    /// One run of a groove weld, from a face of the plates (`far`: the face away from the arrow
    /// side) down to `depth` (a part of the thickness), with its cap or its dip on that face.
    fn groove_run(&self, left: Wall, right: Wall, far: bool, depth: f32) -> Run {
        let t = self.tokens;
        let blend = self.state.blend_toes;
        let concave = self.state.face == Face::Concave && !blend;
        // `d` is measured from this run's own face; the walls are given from the near face
        let level = |d: f32| if far { GROOVE_BOTTOM - GROOVE_THICKNESS * d } else { GROOVE_TOP + GROOVE_THICKNESS * d };
        let from = |d: f32| GROOVE_CENTRE - left.half(if far { 1.0 - d } else { d });
        let to = |d: f32| GROOVE_CENTRE + right.half(if far { 1.0 - d } else { d });
        // the way out of the plates from this face, in y
        let out: f32 = if far { 1.0 } else { -1.0 };
        let (edge, other_edge) = (from(0.0), to(0.0));
        let middle = (edge + other_edge) / 2.0;
        let half = (other_edge - edge) / 2.0;
        let steps = ((GROOVE_ROWS as f32 * depth).ceil() as usize).max(1);
        let mut walls = [Vec::new(), Vec::new()];
        let mut inner = [Vec::new(), Vec::new()];
        for i in 0..=steps {
            let d = depth * i as f32 / steps as f32;
            let (l, r, y) = (from(d), to(d), level(d));
            // a concave face leaves air in the middle of the first rows
            let below = GROOVE_THICKNESS * d;
            let air = if concave && below < DIP { half * (1.0 - below / DIP).max(0.0).sqrt() } else { 0.0 };
            walls[0].push(pos2(l, y));
            inner[0].push(pos2((middle - air).max(l).min(r), y));
            inner[1].push(pos2((middle + air).max(l).min(r), y));
            walls[1].push(pos2(r, y));
        }
        self.strip(&walls[0], &inner[0], t.accent);
        self.strip(&inner[1], &walls[1], t.accent);
        self.polyline(&walls[0], OUTLINE, t.icon);
        self.polyline(&walls[1], OUTLINE, t.icon);
        let reached = level(depth);
        self.line(pos2(from(depth), reached), pos2(to(depth), reached), OUTLINE, t.icon);
        let face = pos2(middle, level(0.0));
        let across = |i: usize| -1.0 + 2.0 * i as f32 / CURVE as f32;
        let mut toe = edge;
        let crown = if concave {
            let dip: Vec<Pos2> = (0..=CURVE).map(|i| pos2(middle + half * across(i), face.y - out * DIP * (1.0 - across(i) * across(i)))).collect();
            self.polyline(&dip, OUTLINE, t.icon);
            pos2(middle, face.y - out * DIP)
        } else {
            let rise = if blend || self.state.face == Face::Convex {
                8.0
            } else if self.state.face == Face::Standard {
                2.5
            } else {
                0.0
            };
            if rise > 0.0 {
                // the cap's toes lie on the plates; blended toes run out smoothly over them
                let reach = half.max(9.0) + if blend { 12.0 } else { 1.5 };
                let cap: Vec<Pos2> = (0..=CURVE)
                    .map(|i| {
                        let u = across(i);
                        let shape = if blend { 0.5 * (1.0 + (std::f32::consts::PI * u).det_cos()) } else { 1.0 - u * u };
                        pos2(middle + reach * u, face.y + out * rise * shape)
                    })
                    .collect();
                let base: Vec<Pos2> = cap.iter().map(|p| pos2(p.x, face.y)).collect();
                self.strip(&cap, &base, t.accent);
                self.polyline(&cap, OUTLINE, t.icon);
                toe = middle - reach;
            } else {
                self.line(pos2(edge, face.y), pos2(other_edge, face.y), OUTLINE, t.icon);
            }
            pos2(middle, face.y + out * rise)
        };
        Run { face, crown, toe, edge, end: from(depth) }
    }

    /// A bead under the root, on the plates' far face.
    fn root_bead(&self, from: f32, to: f32, reach: f32, rise: f32) {
        let middle = (from + to) / 2.0;
        let half = (to - from) / 2.0 + reach;
        let bead: Vec<Pos2> = (0..=CURVE)
            .map(|i| {
                let u = -1.0 + 2.0 * i as f32 / CURVE as f32;
                pos2(middle + half * u, GROOVE_BOTTOM + rise * (1.0 - u * u))
            })
            .collect();
        let base: Vec<Pos2> = bead.iter().map(|p| pos2(p.x, GROOVE_BOTTOM)).collect();
        self.strip(&base, &bead, self.tokens.accent);
        self.polyline(&bead, OUTLINE, self.tokens.icon);
    }

    /// Two sheets lapped over each other, the upper one's top face at `y`.
    fn lap(&self, y: f32) {
        self.part(pos2(14.0, y), pos2(118.0, y + 12.0));
        self.part(pos2(58.0, y + 12.0), pos2(162.0, y + 24.0));
    }

    /// The lens of weld metal between two lapped sheets.
    fn nugget(&self, centre: Pos2, half_width: f32, half_height: f32) {
        let lens: Vec<Pos2> = (0..48)
            .map(|i| {
                let angle = std::f32::consts::TAU * i as f32 / 48.0;
                pos2(centre.x + half_width * angle.det_cos(), centre.y + half_height * angle.det_sin())
            })
            .collect();
        self.fill(&lens, self.tokens.accent);
        self.outline(&lens);
    }

    fn spot(&self) {
        self.lap(50.0);
        self.nugget(pos2(88.0, 62.0), 17.0, 8.0);
        if self.shows("d") {
            self.leader(pos2(71.0, 50.0), pos2(71.0, 33.0));
            self.leader(pos2(105.0, 50.0), pos2(105.0, 33.0));
            self.dimension("d", pos2(71.0, 36.0), pos2(105.0, 36.0), false);
            self.label("d", pos2(110.0, 36.0), 0.0);
        }
    }

    fn plug(&self) {
        // the upper part's top face, and the lower part's face the weld sits on
        const SURFACE: f32 = 44.0;
        const SEAT: f32 = 64.0;
        let t = self.tokens;
        self.part(pos2(14.0, SURFACE), pos2(62.0, SEAT));
        self.part(pos2(114.0, SURFACE), pos2(162.0, SEAT));
        self.part(pos2(14.0, SEAT), pos2(162.0, SEAT + 24.0));
        let rise = match self.state.face {
            Face::Convex => 7.0,
            Face::Concave => -DIP,
            Face::Standard => 2.5,
            Face::Flat => 0.0,
        };
        let face: Vec<Pos2> = (0..=CURVE)
            .map(|i| {
                let u = -1.0 + 2.0 * i as f32 / CURVE as f32;
                pos2(88.0 + 26.0 * u, SURFACE - rise * (1.0 - u * u))
            })
            .collect();
        let seat: Vec<Pos2> = face.iter().map(|p| pos2(p.x, SEAT)).collect();
        self.strip(&face, &seat, t.accent);
        let mut outline = vec![pos2(62.0, SEAT)];
        outline.extend_from_slice(&face);
        outline.extend([pos2(114.0, SEAT), pos2(62.0, SEAT)]);
        self.polyline(&outline, OUTLINE, t.icon);
        if self.shows("h") && matches!(self.state.face, Face::Convex | Face::Concave) {
            self.face_height(pos2(88.0, SURFACE), pos2(88.0, SURFACE - rise));
        }
    }

    fn stud(&self) {
        let t = self.tokens;
        self.part(pos2(14.0, 84.0), pos2(162.0, 100.0));
        self.part(pos2(78.0, 20.0), pos2(98.0, 84.0));
        // the weld shows as a collar round the stud's foot
        let [out, up] = self.state.stud_collar;
        for (x, way) in [(98.0, 1.0), (78.0, -1.0)] {
            let collar = [pos2(x, 84.0), pos2(x, 84.0 - up), pos2(x + out * way, 84.0)];
            self.fill(&collar, t.accent);
            self.outline(&collar);
        }
        if self.shows("d") {
            self.leader(pos2(78.0, 20.0), pos2(78.0, 9.0));
            self.leader(pos2(98.0, 20.0), pos2(98.0, 9.0));
            self.dimension("d", pos2(78.0, 12.0), pos2(98.0, 12.0), false);
            self.label("d", pos2(103.0, 12.0), 0.0);
        }
    }

    fn overlay(&self) {
        // the part's face, the layer's thickness and one row's width as drawn
        const SURFACE: f32 = 76.0;
        const LAYER: f32 = 14.0;
        const ROW: f32 = 40.0;
        let t = self.tokens;
        self.part(pos2(14.0, SURFACE), pos2(150.0, SURFACE + 24.0));
        let top = SURFACE - LAYER;
        let mut pitch = ROW;
        let mut crest = 150.0;
        if self.state.rows {
            // rows side by side, each lapping over the one before (half a row when not given)
            let lapped = match (self.state.values.get("o"), self.value("w")) {
                (Some(overlap), Some(width)) => ((overlap / width) as f32).clamp(0.0, 0.8),
                _ => 0.5,
            };
            pitch = ROW * (1.0 - lapped);
            let centres: Vec<f32> = (0..16).map(|i| 14.0 + ROW / 2.0 + pitch * i as f32).take_while(|c| c + ROW / 2.0 <= 150.5).collect();
            crest = centres.last().copied().unwrap_or(150.0);
            let surface: Vec<Pos2> = (0..=136)
                .map(|i| {
                    let x = 14.0 + i as f32;
                    let height = centres
                        .iter()
                        .map(|c| {
                            let u = (x - c) / (ROW / 2.0);
                            LAYER * (1.0 - u * u).max(0.0).sqrt()
                        })
                        .fold(0.0, f32::max);
                    pos2(x, SURFACE - height)
                })
                .collect();
            let base: Vec<Pos2> = surface.iter().map(|p| pos2(p.x, SURFACE)).collect();
            self.strip(&surface, &base, t.accent);
            self.polyline(&surface, OUTLINE, t.icon);
            self.line(pos2(14.0, SURFACE), pos2(150.0, SURFACE), OUTLINE, t.icon);
        } else {
            // the left edge from the face up; the right one is it mirrored
            let left: Vec<Pos2> = match self.state.smooth_edges {
                0 => vec![pos2(14.0, SURFACE), pos2(14.0, top)],
                1 => vec![pos2(14.0, SURFACE), pos2(14.0 + LAYER, top)],
                _ => (0..=8)
                    .map(|i| {
                        let u = i as f32 / 8.0;
                        pos2(14.0 + LAYER * u, SURFACE - LAYER * (1.0 - (1.0 - u) * (1.0 - u)).sqrt())
                    })
                    .collect(),
            };
            crest = left.last().map_or(crest, |p| 164.0 - p.x);
            let layer: Vec<Pos2> = left.iter().copied().chain(left.iter().rev().map(|p| pos2(164.0 - p.x, p.y))).collect();
            self.fill(&layer, t.accent);
            self.outline(&layer);
        }
        if self.shows("t") {
            self.leader(pos2(crest, top), pos2(163.0, top));
            self.leader(pos2(150.0, SURFACE), pos2(163.0, SURFACE));
            self.dimension("t", pos2(160.0, top), pos2(160.0, SURFACE), false);
            self.label("t", pos2(165.0, (top + SURFACE) / 2.0), 0.0);
        }
        if self.shows("n") {
            // the number of layers: a count, so a letter at the layer rather than a dimension
            let middle = (top + SURFACE) / 2.0;
            self.leader(pos2(20.0, middle), pos2(12.0, middle));
            self.label("n", pos2(10.0, middle), 1.0);
        }
        if self.state.rows {
            let row_end = 14.0 + ROW;
            if self.shows("w") {
                self.leader(pos2(14.0, SURFACE - 1.0), pos2(14.0, 35.0));
                self.leader(pos2(row_end, top - 2.0), pos2(row_end, 35.0));
                self.dimension("w", pos2(14.0, 38.0), pos2(row_end, 38.0), false);
                self.label("w", pos2(row_end + 5.0, 38.0), 0.0);
            }
            if self.shows("o") {
                // where the second row starts over the first
                let lap = 14.0 + pitch;
                self.leader(pos2(lap, top - 2.0), pos2(lap, 49.0));
                self.leader(pos2(row_end, top - 2.0), pos2(row_end, 49.0));
                self.dimension("o", pos2(lap, 52.0), pos2(row_end, 52.0), false);
                self.label("o", pos2(row_end + 5.0, 52.0), 0.0);
            }
        }
    }

    fn edge(&self) {
        // the flush ends of the two plates
        const ENDS: f32 = 46.0;
        let t = self.tokens;
        self.part(pos2(52.0, ENDS), pos2(84.0, 110.0));
        self.part(pos2(88.0, ENDS), pos2(120.0, 110.0));
        let rise = match self.state.face {
            Face::Convex => 7.0,
            Face::Standard => 2.5,
            Face::Flat | Face::Concave => 0.0,
        };
        // the weld melts into both ends; its face is flush with them or stands over them
        let across = |i: usize| -1.0 + 2.0 * i as f32 / CURVE as f32;
        let pool: Vec<Pos2> = (0..=CURVE).map(|i| pos2(86.0 + 26.0 * across(i), ENDS + 9.0 * (1.0 - across(i) * across(i)))).collect();
        let face: Vec<Pos2> = (0..=CURVE).map(|i| pos2(86.0 + 26.0 * across(i), ENDS - rise * (1.0 - across(i) * across(i)))).collect();
        self.strip(&face, &pool, t.accent);
        self.polyline(&pool, OUTLINE, t.icon);
        self.polyline(&face, OUTLINE, t.icon);
        if self.shows("w") {
            // the weld's width across the two plate ends
            self.leader(pos2(60.0, ENDS - 2.0), pos2(60.0, 21.0));
            self.leader(pos2(112.0, ENDS - 2.0), pos2(112.0, 21.0));
            self.dimension("w", pos2(60.0, 24.0), pos2(112.0, 24.0), false);
            self.label("w", pos2(117.0, 24.0), 0.0);
        }
        if self.shows("h") && rise != 0.0 {
            // beside the face: the width's letter is above it
            let crown = pos2(86.0, ENDS - rise);
            self.dimension("h", pos2(86.0, ENDS), crown, true);
            self.leader(crown, pos2(126.0, crown.y));
            self.label("h", pos2(128.0, crown.y), 0.0);
        }
        if self.shows("s") {
            // from the face to the bottom of the melt (ISO 2553:2019 Table 6 No. 7), its letter out to the left
            let (top, root) = (ENDS - rise, ENDS + 9.0);
            for y in [top, root] {
                self.leader(pos2(86.0, y), pos2(43.0, y));
            }
            self.dimension("s", pos2(46.0, top), pos2(46.0, root), false);
            self.label("s", pos2(40.0, (top + root) / 2.0), 1.0);
        }
    }

    fn seam(&self) {
        // a stake weld (only it has a depth s): across a skin into the web standing under it
        if self.shows("s") {
            self.stake();
            return;
        }
        let t = self.tokens;
        // from above: the seam runs along the lap
        self.part(pos2(14.0, 10.0), pos2(162.0, 34.0));
        let band = [pos2(30.0, 18.0), pos2(146.0, 18.0), pos2(146.0, 26.0), pos2(30.0, 26.0)];
        self.fill(&band, t.accent);
        self.outline(&band);
        // across the seam
        self.lap(66.0);
        self.nugget(pos2(88.0, 78.0), 15.0, 7.0);
        if self.shows("w") {
            self.leader(pos2(73.0, 66.0), pos2(73.0, 49.0));
            self.leader(pos2(103.0, 66.0), pos2(103.0, 49.0));
            self.dimension("w", pos2(73.0, 52.0), pos2(103.0, 52.0), false);
            self.label("w", pos2(108.0, 52.0), 0.0);
        }
    }

    /// A stake weld across: the skin, the web standing under it, and the fusion zone from the
    /// skin's top through it, `s` into the web.
    fn stake(&self) {
        let t = self.tokens;
        self.part(pos2(14.0, 40.0), pos2(162.0, 52.0));
        self.part(pos2(78.0, 52.0), pos2(98.0, 90.0));
        let zone = [pos2(74.0, 40.0), pos2(102.0, 40.0), pos2(92.0, 72.0), pos2(84.0, 72.0)];
        self.fill(&zone, t.accent);
        self.outline(&zone);
        if self.shows("w") {
            self.leader(pos2(74.0, 38.0), pos2(74.0, 24.0));
            self.leader(pos2(102.0, 38.0), pos2(102.0, 24.0));
            self.dimension("w", pos2(74.0, 27.0), pos2(102.0, 27.0), false);
            self.label("w", pos2(107.0, 27.0), 0.0);
        }
        self.leader(pos2(100.0, 52.0), pos2(124.0, 52.0));
        self.leader(pos2(94.0, 72.0), pos2(124.0, 72.0));
        self.dimension("s", pos2(120.0, 52.0), pos2(120.0, 72.0), false);
        self.label("s", pos2(125.0, 62.0), 0.0);
    }

    fn tack(&self) {
        // from above: the joint line between the two parts, and one tack's length as drawn
        const JOINT: f32 = 59.0;
        const LENGTH: f32 = 18.0;
        let t = self.tokens;
        self.part(pos2(14.0, 40.0), pos2(162.0, JOINT - 1.0));
        self.part(pos2(14.0, JOINT + 1.0), pos2(162.0, 78.0));
        let starts: Vec<f32> = match self.state.tack_mode {
            1 => {
                let count = self.state.values.get("n").map_or(3, |n| (n.round() as usize).clamp(1, 6));
                if count == 1 { vec![88.0 - LENGTH / 2.0] } else { (0..count).map(|i| 22.0 + 118.0 * i as f32 / (count - 1) as f32).collect() }
            }
            _ => vec![22.0, 74.0, 126.0],
        };
        for x in &starts {
            let bar = [pos2(*x, JOINT - 5.0), pos2(x + LENGTH, JOINT - 5.0), pos2(x + LENGTH, JOINT + 5.0), pos2(*x, JOINT + 5.0)];
            self.fill(&bar, t.accent);
            self.outline(&bar);
            // tacks at picked points: the point is marked
            if self.state.tack_mode == 2 {
                self.painter.circle_filled(self.point(pos2(x + LENGTH / 2.0, JOINT)), 1.6 * self.scale, t.on_accent);
            }
        }
        let first = starts.first().copied().unwrap_or(22.0);
        let last = starts.last().copied().unwrap_or(first);
        if self.shows("l") {
            self.leader(pos2(first, JOINT - 5.0), pos2(first, 25.0));
            self.leader(pos2(first + LENGTH, JOINT - 5.0), pos2(first + LENGTH, 25.0));
            self.dimension("l", pos2(first, 28.0), pos2(first + LENGTH, 28.0), false);
            self.label("l", pos2(first + LENGTH + 5.0, 28.0), 0.0);
        }
        // the spacing runs from one tack's start to the next one's
        if self.shows("e")
            && let Some(second) = starts.get(1).copied()
        {
            self.leader(pos2(first, JOINT + 5.0), pos2(first, 93.0));
            self.leader(pos2(second, JOINT + 5.0), pos2(second, 93.0));
            self.dimension("e", pos2(first, 90.0), pos2(second, 90.0), false);
            self.label("e", pos2(second + 5.0, 90.0), 0.0);
        }
        if self.shows("n") {
            self.leader(pos2(first, JOINT + 5.0), pos2(first, 93.0));
            self.leader(pos2(last + LENGTH, JOINT + 5.0), pos2(last + LENGTH, 93.0));
            self.dimension("n", pos2(first, 90.0), pos2(last + LENGTH, 90.0), false);
            self.label("n", pos2(last + LENGTH + 5.0, 90.0), 0.0);
        }
    }
}

/// The direction of `v` on the illustration's own screen-space canvas; a zero or non-finite
/// vector points along x. Nothing here is model geometry: it only places ticks and bulges.
fn unit(v: Vec2) -> Vec2 {
    let length = v.length();
    if length.is_finite() && length > 1e-6 { v / length } else { vec2(1.0, 0.0) }
}

/// A face from `a` to `b` whose middle stands `rise` out to the left of that way (a fillet's
/// face from its upper toe to its lower one bulges away from the corner). Zero: a straight face.
fn arc(a: Pos2, b: Pos2, rise: f32) -> Vec<Pos2> {
    let normal = unit(vec2(b.y - a.y, a.x - b.x));
    let control = a.lerp(b, 0.5) + normal * (2.0 * rise);
    (0..=CURVE)
        .map(|i| {
            let t = i as f32 / CURVE as f32;
            let u = 1.0 - t;
            (a.to_vec2() * (u * u) + control.to_vec2() * (2.0 * u * t) + b.to_vec2() * (t * t)).to_pos2()
        })
        .collect()
}

#[cfg(test)]
#[path = "weld_figures_tests.rs"]
mod tests;
