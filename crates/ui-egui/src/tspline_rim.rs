//! A T-spline Fill's rim markers (#446), the same in the Opening tool (`dialogs_tspline`) and in
//! the cage editor of a fill (`tspline_edit`): each place the grid turns or the rim has a corner is
//! a handle on the rim. A user's mark is filled (a diamond for a corner or turn, a square for a
//! corner made straight); a turn or corner the layout chose is hollow. A turn or mark drags along
//! the rim (a rim corner stays where the rim turns), and a right-click on a marker offers Corner,
//! Straight and Remove. In the Opening tool a plain click on the rim marks it there; in the cage
//! editor, where a click picks and the fill may be shaped, Mark Corner Here in the menu does.
//!
//! "Along the rim" is screen hit-testing on the rim's display polylines (the edges as the view
//! draws them), with the kernel's pixel helpers; the mark's exact place on its edge is the
//! command's, which projects the point onto the edge.

use cad_values::Vec3;
use egui::{Pos2, Shape, Stroke};
use solidcraft_kernel::form_maths;
use solidcraft_theme::Tokens;

use crate::{SolveApp, dialogs::Kind, viewport::Proj};

/// Half the width of a marker, on screen: about ten points across.
pub(crate) const HALF: f32 = 5.0;
/// How near a marker a press or a right-click takes it, on screen.
pub(crate) const REACH: f32 = HALF + 4.0;
/// How near the rim a right-click in the cage editor is on it, on screen (the Opening goes by the
/// view's own edge pick).
pub(crate) const RIM_REACH: f32 = 6.0;

/// What a marker stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Origin {
    /// The user's mark: a corner (where the rim runs on smoothly, a turn of the grid), or a corner
    /// of the rim made straight.
    Mark { corner: bool },
    /// A turn of the grid the layout chose (a split point).
    Turn,
    /// A corner of the rim the layout found; `touching` where the fill only touches there.
    Corner { touching: bool },
}

/// A marker on the rim: where (world, mm) and what it stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Marker {
    pub at: Vec3,
    pub origin: Origin,
}

impl Marker {
    /// Whether a drag moves it: a mark or a turn. A corner of the rim stays where the rim turns;
    /// its menu makes it straight.
    pub(crate) fn movable(self) -> bool {
        !matches!(self.origin, Origin::Corner { .. })
    }
}

/// A marker drag in progress: the marker grabbed and the rim point it is at now (none while the
/// rim is off the screen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RimDrag {
    pub from: Marker,
    pub to: Option<Vec3>,
}

/// What a release asks of the marks: the marker grabbed moves to a point on the rim (a turn the
/// layout chose becomes a mark there).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Moved {
    pub from: Marker,
    pub to: Vec3,
}

fn screen(proj: &Proj, p: Vec3) -> Option<Pos2> {
    proj.to_screen(p).filter(|s| s.is_finite())
}

/// Whether two screen points are within `reach` of each other (the kernel's pixel distance).
fn within(a: Pos2, b: Pos2, reach: f32) -> bool {
    form_maths::pixel_distance([a.x, a.y], [b.x, b.y]) <= reach
}

/// The markers to show: the user's marks first, then the layout's corners and turns, a layout
/// marker where a mark already shows left out (a corner mark makes its own turn, which the layout
/// gives back at the same place).
pub(crate) fn markers(proj: &Proj, marks: &[(Vec3, bool)], corners: &[Vec3], touching: &[Vec3], turns: &[Vec3]) -> Vec<Marker> {
    let mut out: Vec<Marker> = marks.iter().map(|&(at, corner)| Marker { at, origin: Origin::Mark { corner } }).collect();
    let shown: Vec<Pos2> = marks.iter().filter_map(|(at, _)| screen(proj, *at)).collect();
    let free = |at: Vec3| screen(proj, at).is_none_or(|s| !shown.iter().any(|m| within(*m, s, HALF)));
    out.extend(corners.iter().filter(|c| free(**c)).map(|&at| Marker { at, origin: Origin::Corner { touching: touching.contains(&at) } }));
    out.extend(turns.iter().filter(|c| free(**c)).map(|&at| Marker { at, origin: Origin::Turn }));
    out
}

/// The marker under screen point `p` (within [`REACH`]), by its index in `markers`.
pub(crate) fn under(proj: &Proj, markers: &[Marker], p: Pos2) -> Option<usize> {
    let on = markers.iter().enumerate().filter_map(|(k, m)| screen(proj, m.at).map(|s| (k, s)));
    crate::selection::nearest_glyph(on, p, REACH).map(|(k, _)| k)
}

/// Whether a mark other than `besides` shows within [`REACH`] of world point `at`: where a new or
/// moved mark would land on one already there.
pub(crate) fn taken(proj: &Proj, marks: &[(Vec3, bool)], besides: Option<Vec3>, at: Vec3) -> bool {
    let Some(s) = screen(proj, at) else { return false };
    marks.iter().filter(|(m, _)| Some(*m) != besides).filter_map(|(m, _)| screen(proj, *m)).any(|m| within(m, s, REACH))
}

/// The point of the rim nearest screen point `p`, and how far it is on screen: the rim is its
/// edges' display polylines (`rim`, world), each piece as the view shows it. The point is on the
/// polyline; the mark command puts it on the exact edge.
pub(crate) fn nearest_on_rim(proj: &Proj, rim: &[Vec<Vec3>], p: Pos2) -> Option<(Vec3, f32)> {
    let flat = |s: Pos2| Vec3::new(f64::from(s.x), f64::from(s.y), 0.0);
    let mut best: Option<(Vec3, f32)> = None;
    for line in rim {
        let shown: Vec<(Vec3, Pos2)> = line.iter().filter_map(|w| Some((*w, screen(proj, *w)?))).collect();
        for pair in shown.windows(2) {
            let [(a, sa), (b, sb)] = pair else { continue };
            let off = form_maths::pixel_segment_distance([p.x, p.y], [sa.x, sa.y], [sb.x, sb.y]);
            if !off.is_finite() || best.is_some_and(|(_, d)| d <= off) {
                continue;
            }
            // How far along the piece the nearest point lies on screen, carried to the piece in
            // the world (a piece too short to have a direction is its start).
            let along = form_maths::segment_proximity(flat(p), flat(*sa), flat(*sb)).map_or(0.0, |(t, _)| t);
            best = Some((form_maths::translate(*a, *b - *a, along), off));
        }
    }
    best
}

/// Draw `markers` on top of the rim: `lit` hovered or grabbed, `drag`'s marker where the drag has
/// it. Each is published for scenarios as `<prefix>mark:<n>`, `<prefix>corner:<n>` or
/// `<prefix>turn:<n>`, numbered within its kind.
pub(crate) fn draw(painter: &egui::Painter, proj: &Proj, markers: &[Marker], lit: Option<usize>, drag: Option<&RimDrag>, prefix: &str) {
    let t = Tokens::get();
    let mut counts = [0usize; 3];
    for (k, m) in markers.iter().enumerate() {
        let dragged = drag.filter(|g| g.from == *m);
        let Some(at) = screen(proj, dragged.and_then(|g| g.to).unwrap_or(m.at)) else { continue };
        let hot = lit == Some(k) || dragged.is_some();
        let r = if hot { HALF + 1.5 } else { HALF };
        let (kind, square, filled, edge) = match m.origin {
            Origin::Mark { corner } => (0, !corner, true, t.on_accent),
            Origin::Corner { touching } => (1, true, false, if touching { t.warning } else { t.accent }),
            Origin::Turn => (2, false, false, t.accent),
        };
        let outline = if square {
            vec![at + egui::vec2(-r, -r), at + egui::vec2(r, -r), at + egui::vec2(r, r), at + egui::vec2(-r, r)]
        } else {
            vec![at + egui::vec2(0.0, -r - 1.0), at + egui::vec2(r + 1.0, 0.0), at + egui::vec2(0.0, r + 1.0), at + egui::vec2(-r - 1.0, 0.0)]
        };
        let stroke = if hot { Stroke::new(2.0, t.hover_edge) } else { Stroke::new(if filled { 1.5 } else { 2.0 }, edge) };
        let fill = if filled { t.accent } else { t.on_accent };
        painter.add(Shape::convex_polygon(outline, fill, stroke));
        let n = counts.get(kind).copied().unwrap_or(0);
        if let Some(c) = counts.get_mut(kind) {
            *c += 1;
        }
        let word = ["mark", "corner", "turn"].get(kind).copied().unwrap_or("mark");
        crate::scenario::publish_handle(&format!("{prefix}{word}:{n}"), at);
    }
}

/// Where a click would mark the rim: a small hollow marker at the rim point under the pointer.
pub(crate) fn draw_ghost(painter: &egui::Painter, proj: &Proj, at: Vec3) {
    let Some(at) = screen(proj, at) else { return };
    let t = Tokens::get();
    let r = HALF - 1.0;
    let diamond = vec![at + egui::vec2(0.0, -r), at + egui::vec2(r, 0.0), at + egui::vec2(0.0, r), at + egui::vec2(-r, 0.0)];
    painter.add(Shape::convex_polygon(diamond, t.on_accent.gamma_multiply(0.6), Stroke::new(1.5, t.accent.gamma_multiply(0.8))));
}

/// The drag of a marker: a press on a movable marker (`hovered`, an index into `markers`) grabs it
/// through a handle at the pointer, as the weight rings' are, so the view neither picks nor turns;
/// while held, it follows the pointer along `rim` ([`nearest_on_rim`]); let go, it asks for the move.
/// Escape drops it (the marker snaps back). Gives the drag as it is now, the move a release asks
/// for, and whether Escape was taken.
pub(crate) fn drag(
    ui: &egui::Ui,
    proj: &Proj,
    id: egui::Id,
    markers: &[Marker],
    rim: &[Vec<Vec3>],
    now: Option<RimDrag>,
    hovered: Option<usize>,
) -> (Option<RimDrag>, Option<Moved>, bool) {
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else { return (now, None, false) };
    let grabbed = now.map(|g| g.from).or_else(|| hovered.and_then(|k| markers.get(k).copied()).filter(|m| m.movable()));
    let Some(from) = grabbed else { return (None, None, false) };
    ui.ctx().set_cursor_icon(if now.is_some() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    let r = crate::motion::handle(ui, egui::Rect::from_center_size(p, egui::vec2(24.0, 24.0)), id, egui::Sense::drag());
    let Some(mut g) = now else {
        return (r.drag_started().then_some(RimDrag { from, to: None }), None, false);
    };
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return (None, None, true);
    }
    if !(r.dragged() || r.drag_stopped()) {
        // The drag ended without a release this canvas saw.
        return (None, None, false);
    }
    if let Some((at, _)) = nearest_on_rim(proj, rim, p) {
        g.to = Some(at);
    }
    if !r.drag_stopped() {
        return (Some(g), None, false);
    }
    // Let go where it was grabbed (within a point): nothing moves.
    let moved = g.to.filter(|to| match (screen(proj, *to), screen(proj, g.from.at)) {
        (Some(a), Some(b)) => !within(a, b, 1.0),
        _ => false,
    });
    (None, moved.map(|to| Moved { from: g.from, to }), false)
}

/// The tip a hovered marker shows: how to move it and what its right-click offers (a rim corner
/// only the menu), and for a corner where the fill only touches, that too.
pub(crate) fn tip_words(app: &SolveApp, m: Marker) -> String {
    match m.origin {
        Origin::Corner { touching: true } => format!("{}\n{}", tr!(app, "ui.tspline.fill_touch_corner"), tr!(app, "ui.tspline.rim_corner_tip")),
        Origin::Corner { touching: false } => tr!(app, "ui.tspline.rim_corner_tip").to_string(),
        Origin::Mark { .. } | Origin::Turn => tr!(app, "ui.tspline.rim_marker_tip").to_string(),
    }
}

/// Show `tip` at the pointer, published as `handle` (its rect, and a handle at its middle).
pub(crate) fn show_tip(ui: &egui::Ui, painter: &egui::Painter, id: egui::Id, handle: &str, tip: String) {
    let shown = egui::Tooltip::always_open(ui.ctx().clone(), painter.layer_id(), id, egui::PopupAnchor::Pointer);
    if let Some(shown) = crate::ui_kit::Container::show_tooltip(id, shown, |ui| ui.label(tip)) {
        crate::scenario::publish_rect(handle, shown.response.rect);
        crate::scenario::publish_handle(handle, shown.response.rect.center());
    }
}

/// The marker the open menu is for: the Opening's or the cage editor's.
fn menu_marker(app: &SolveApp) -> Option<Marker> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Tspline(k)) => k.menu,
        Some(Kind::TsplineEdit(e)) => e.menu_mark,
        _ => None,
    }
}

/// Whether the marker menu still belongs to an open Opening or fill editor.
pub(crate) fn menu_valid(app: &SolveApp) -> bool {
    menu_marker(app).is_some()
}

/// A marker's menu: Corner and Straight, the one it is checked, and Remove for a mark. A turn the
/// layout chose is neither until marked: Corner pins it as a mark; Straight is for a corner.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    let Some(m) = menu_marker(app) else { return Vec::new() };
    let (corner, straight) = match m.origin {
        Origin::Mark { corner } => (corner, !corner),
        Origin::Corner { .. } => (true, false),
        Origin::Turn => (false, false),
    };
    let radio = |row: crate::ui_kit::Item, on: bool| {
        let mut row = row.checked(on);
        row.radio = true;
        row
    };
    vec![
        radio(crate::context_menu::act("ui.tsplineRimCorner", tr!(app, "ui.tspline.rim_mark_corner"), ""), corner),
        radio(crate::context_menu::act("ui.tsplineRimStraight", tr!(app, "ui.tspline.rim_mark_straight"), ""), straight)
            .on(!matches!(m.origin, Origin::Turn)),
        crate::context_menu::act("ui.tsplineRimRemove", tr!(app, "ui.tspline.rim_mark_remove"), "close").on(matches!(m.origin, Origin::Mark { .. })),
    ]
}

/// A row of the marker menu: what it makes of the marker's place (`corner`, `straight` or `none`),
/// done by the Opening's form or the fill's mark command.
pub(crate) fn menu_act(app: &mut SolveApp, id: &str) {
    let word = match id {
        "ui.tsplineRimCorner" => "corner",
        "ui.tsplineRimStraight" => "straight",
        _ => "none",
    };
    let Some(m) = menu_marker(app) else { return };
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Tspline(_)) => crate::dialogs_tspline::set_mark(app, m, word),
        Some(Kind::TsplineEdit(_)) => crate::tspline_edit::set_mark(app, m, word),
        _ => {}
    }
}
