//! Edit a T-spline Surface (#446) on the canvas. Its cage is drawn over the sheet in the Forms
//! editor's colours: the cage points, the cage's lines and its squares. Hovering one lights it up;
//! a click picks it, Shift or Ctrl+click adds or takes out, a box picks the points in it, through
//! the viewport's own selection. The triad on the picks moves their points; a right-click opens the
//! cage's menu (Split in Four, Merge Squares, Finish, Cancel). There is no card: Enter finishes,
//! Escape cancels, as the view's corner buttons do. Each change is one command, undoable on its
//! own: `surface.tspline.move_points` when a drag ends, `surface.tspline.split` and `merge` from
//! the menu.
//! Finish keeps them; Cancel puts the feature back as it was when the editor opened (one more
//! undoable edit). The editor closes with its feature.

use std::collections::BTreeSet;

use cad_values::Vec3;
use egui::{Pos2, Shape, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::FeatureKind;
use solidcraft_kernel::form_maths::{self, Projection};
use solidcraft_theme::Tokens;

use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    viewport::{Hit, Proj},
};

/// How near a cage point a press takes it, on screen.
pub(crate) const POINT_REACH: f32 = 9.0;
/// How near a cage line a press takes it, on screen.
const LINE_REACH: f32 = 6.0;
/// Handles at or past this are cage lines (their index less it).
const LINES: usize = 1 << 24;
/// Handles at or past this are squares (their index less it).
const SQUARES: usize = 1 << 25;

/// A pick of the cage: a point, a line or a square, by its index in the net.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Point(usize),
    Line(usize),
    Square(usize),
}

impl Pick {
    fn of(handle: usize) -> Pick {
        if handle >= SQUARES {
            Pick::Square(handle - SQUARES)
        } else if handle >= LINES {
            Pick::Line(handle - LINES)
        } else {
            Pick::Point(handle)
        }
    }
    fn handle(self) -> usize {
        match self {
            Pick::Point(k) => k,
            Pick::Line(k) => LINES + k,
            Pick::Square(k) => SQUARES + k,
        }
    }
}

/// A grid square as the editor uses it: its middle in parameters (what a split takes) and its
/// outline as cage point indices.
#[derive(Clone, Debug)]
struct Square {
    at: [f64; 2],
    outline: Vec<usize>,
}

/// The cage as the view draws it, in world coordinates, for one revision of the design.
#[derive(Clone, Debug, Default)]
pub struct Net {
    revision: Option<u64>,
    points: Vec<Vec3>,
    /// The frame points: hidden, never picked or drawn.
    hidden: Vec<bool>,
    lines: Vec<[usize; 2]>,
    squares: Vec<Square>,
}

#[derive(Clone, Debug)]
pub struct Edit {
    pub feature: u64,
    /// The picked cage points, lines and squares, by index.
    pub points: BTreeSet<usize>,
    pub lines: BTreeSet<usize>,
    pub squares: BTreeSet<usize>,
    /// The saved definition when the editor opened: Cancel puts it back.
    pub original: Value,
    /// The move of the drag in progress, drawn on the picked points until it is let go.
    pub dragging: Option<Vec3>,
    /// Which opening of the editor this is: the triad's id carries it, so a gesture a closed
    /// editor left behind never resumes in a later one.
    pub opening: u64,
    pub net: Net,
}

/// The editor's openings so far.
static OPENINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn edit(d: &Dialog) -> Option<&Edit> {
    match &d.kind {
        Kind::TsplineEdit(e) => Some(e),
        _ => None,
    }
}

fn edit_mut(app: &mut SolveApp) -> Option<&mut Edit> {
    match app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::TsplineEdit(e)) => Some(e),
        _ => None,
    }
}

/// Whether feature `id` is still a T-spline Surface of the design.
pub(crate) fn exists(app: &SolveApp, id: u64) -> bool {
    app.session.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::SurfaceTspline { .. }))
}

/// Open the editor on T-spline Surface `feature`.
pub fn open(app: &mut SolveApp, feature: u64) {
    let Some(f) = app.session.doc.feature(feature) else { return };
    let FeatureKind::SurfaceTspline { definition } = &f.kind else { return };
    let original = serde_json::to_value(definition.as_ref()).unwrap_or(Value::Null);
    let opening = OPENINGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut e = Edit {
        feature,
        points: BTreeSet::new(),
        lines: BTreeSet::new(),
        squares: BTreeSet::new(),
        original,
        dragging: None,
        opening,
        net: Net::default(),
    };
    refresh(app, &mut e);
    app.dialog = Some(Dialog::new(Kind::TsplineEdit(Box::new(e)), Vec::new()));
}

/// Read the cage again when the design changed; a cage of another size drops the picks it held.
fn refresh(app: &SolveApp, e: &mut Edit) {
    let revision = app.session.revision;
    if e.net.revision == Some(revision) {
        return;
    }
    let Ok(n) = solidcraft_engine::cmd::tspline_net(&app.session, e.feature) else {
        e.net = Net { revision: Some(revision), ..Net::default() };
        e.points.clear();
        e.lines.clear();
        e.squares.clear();
        return;
    };
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let mut hidden = vec![false; n.points.len()];
    for k in n.frame {
        if let Some(h) = hidden.get_mut(k) {
            *h = true;
        }
    }
    let net = Net {
        revision: Some(revision),
        points: n.points.into_iter().map(v).collect(),
        hidden,
        lines: n.lines,
        squares: n.squares.into_iter().map(|q| Square { at: q.at, outline: q.outline }).collect(),
    };
    if net.points.len() != e.net.points.len() || net.lines.len() != e.net.lines.len() || net.squares.len() != e.net.squares.len() {
        e.points.clear();
        e.lines.clear();
        e.squares.clear();
    }
    e.net = net;
}

/// The editor is open on a feature that is still there.
pub(crate) fn active(app: &SolveApp) -> bool {
    app.applying.is_none() && app.dialog.as_ref().and_then(edit).is_some_and(|e| exists(app, e.feature))
}

fn screen(proj: &Proj, p: Vec3) -> Option<Pos2> {
    proj.to_screen(p).filter(|s| s.is_finite())
}

/// The cage point, line or square under `pos`: a point first, then a line, then a square. The
/// screen maths is the shared one: the viewport's glyph pick, the Forms editor's segment hit, the
/// selection's polygon test.
pub(crate) fn hit(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<usize> {
    let e = app.dialog.as_ref().and_then(edit)?;
    if !proj.rect.contains(pos) || crate::shell::covered(app, pos) {
        return None;
    }
    let net = &e.net;
    let at = |k: usize| net.points.get(k).and_then(|p| screen(proj, *p));
    let points =
        (0..net.points.len()).filter(|k| !net.hidden.get(*k).copied().unwrap_or(true)).filter_map(|k| at(k).map(|s| (Pick::Point(k).handle(), s)));
    if let Some((h, _)) = crate::selection::nearest_glyph(points, pos, POINT_REACH) {
        return Some(h);
    }
    let projection = Projection { matrix: proj.vp.0, origin: [proj.rect.left(), proj.rect.top()], size: [proj.rect.width(), proj.rect.height()] };
    let line = net
        .lines
        .iter()
        .enumerate()
        .filter_map(|(k, [a, b])| {
            let (d2, _) = form_maths::segment_hit(projection, [pos.x, pos.y], [*net.points.get(*a)?, *net.points.get(*b)?])?;
            (d2 <= LINE_REACH * LINE_REACH).then_some((k, d2))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((k, _)) = line {
        return Some(Pick::Line(k).handle());
    }
    net.squares
        .iter()
        .position(|q| crate::selection::inside_polygon(pos, &q.outline.iter().filter_map(|k| at(*k)).collect::<Vec<_>>()))
        .map(|k| Pick::Square(k).handle())
}

/// The cage points a box takes: each one whose marker lies in it.
pub(crate) fn boxed(app: &SolveApp, proj: &Proj, takes: impl Fn(Pos2) -> bool) -> Vec<usize> {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return Vec::new() };
    let net = &e.net;
    (0..net.points.len())
        .filter(|k| !net.hidden.get(*k).copied().unwrap_or(true))
        .filter(|k| net.points.get(*k).and_then(|p| screen(proj, *p)).is_some_and(&takes))
        .map(|k| Pick::Point(k).handle())
        .collect()
}

/// Pick the cage handles `handles`: replace the picks, add them, or toggle each one.
pub(crate) fn apply_picks(app: &mut SolveApp, handles: impl Iterator<Item = usize>, add: bool, toggle: bool) {
    let Some(e) = edit_mut(app) else { return };
    let handles: Vec<usize> = handles.collect();
    if !add {
        e.points.clear();
        e.lines.clear();
        e.squares.clear();
    }
    for h in handles {
        let (set, k) = match Pick::of(h) {
            Pick::Point(k) => (&mut e.points, k),
            Pick::Line(k) => (&mut e.lines, k),
            Pick::Square(k) => (&mut e.squares, k),
        };
        if toggle && !set.insert(k) {
            set.remove(&k);
        } else {
            set.insert(k);
        }
    }
}

/// The cage points the picks move: the picked points, the ends of the picked lines and the
/// outlines of the picked squares.
fn moving(e: &Edit) -> BTreeSet<usize> {
    let mut out = e.points.clone();
    out.extend(e.lines.iter().filter_map(|k| e.net.lines.get(*k)).flatten());
    out.extend(e.squares.iter().filter_map(|k| e.net.squares.get(*k)).flat_map(|q| q.outline.iter().copied()));
    out
}

/// The triad on the picks: at the middle of the points they move, arrows only.
pub(crate) fn triad(app: &SolveApp, d: &Dialog) -> Option<crate::gizmo::Triad> {
    let e = edit(d)?;
    if app.applying.is_some() {
        return None;
    }
    let picked: Vec<Vec3> = moving(e).iter().filter_map(|k| e.net.points.get(*k).copied()).collect();
    if picked.is_empty() {
        return None;
    }
    let sum = picked.iter().fold(Vec3::ZERO, |a, p| a + *p);
    Some(crate::gizmo::Triad::world(sum / picked.len() as f64 + e.dragging.unwrap_or(Vec3::ZERO), true, false))
}

/// The triad's id: its opening's own ([`Edit::opening`]).
fn triad_id(d: &Dialog) -> egui::Id {
    egui::Id::unique("sc_tspline_triad").with(edit(d).map_or(0, |e| e.opening))
}

/// The hovered cage handle, if the view's hover is one.
fn hovered(app: &SolveApp) -> Option<Pick> {
    match &app.viewport.hover {
        Some(Hit::TsplineMarker { handle }) => Some(Pick::of(*handle)),
        _ => None,
    }
}

/// Draw the cage and the triad, and move the points when a drag ends.
pub(crate) fn canvas(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let hover = hovered(app);
    let Kind::TsplineEdit(e) = &mut d.kind else { return };
    refresh(app, e);
    let t = Tokens::get();
    let offset = e.dragging.unwrap_or(Vec3::ZERO);
    let moved = moving(e);
    let at = |k: usize| e.net.points.get(k).map(|p| if moved.contains(&k) { *p + offset } else { *p }).and_then(|p| screen(proj, p));
    // The squares lit up: picked, then hovered.
    for (k, q) in e.net.squares.iter().enumerate() {
        let lit = if e.squares.contains(&k) {
            Some(t.sel_face.gamma_multiply(0.45))
        } else if hover == Some(Pick::Square(k)) {
            Some(t.body_selected.gamma_multiply(0.35))
        } else {
            None
        };
        let outline: Vec<Pos2> = q.outline.iter().filter_map(|v| at(*v)).collect();
        if let Some(fill) = lit
            && outline.len() == q.outline.len()
        {
            painter.add(Shape::convex_polygon(outline.clone(), fill, Stroke::NONE));
        }
        if let Some(c) = outline.first().map(|_| outline.iter().fold(egui::Vec2::ZERO, |a, p| a + p.to_vec2()) / outline.len() as f32) {
            crate::scenario::publish_handle(&format!("tspline:square:{k}"), c.to_pos2());
        }
    }
    for (k, [a, b]) in e.net.lines.iter().enumerate() {
        let (Some(a), Some(b)) = (at(*a), at(*b)) else { continue };
        let stroke = if e.lines.contains(&k) {
            Stroke::new(2.5, t.sel_edge)
        } else if hover == Some(Pick::Line(k)) {
            Stroke::new(2.5, t.hover_edge)
        } else {
            // The body's own edge ink: it stands out on the sheet in light and dark themes.
            Stroke::new(1.0, t.body_edge)
        };
        painter.line_segment([a, b], stroke);
        crate::scenario::publish_handle(&format!("tspline:line:{k}"), a + (b - a) * 0.5);
    }
    for k in 0..e.net.points.len() {
        if e.net.hidden.get(k).copied().unwrap_or(true) {
            continue;
        }
        let Some(s) = at(k) else { continue };
        let picked = moved.contains(&k);
        let r = if picked || hover == Some(Pick::Point(k)) { 5.0 } else { 3.5 };
        let fill = if picked { t.sel_vertex } else { t.body_edge };
        painter.circle(s, r, fill, Stroke::new(1.0, t.viewport_top));
        crate::scenario::publish_handle(&format!("tspline:point:{k}"), s);
    }
    let feature = e.feature;
    let mut run: Option<Value> = None;
    if let Some(tr) = triad(app, d)
        && let Some(g) = crate::gizmo::show(ui, painter, proj, triad_id(d), &tr, 0.0)
        && let Kind::TsplineEdit(e) = &mut d.kind
    {
        if let crate::gizmo::Change::Translate(v) = g.change {
            e.dragging = Some(v);
        }
        if g.done {
            let by = e.dragging.take().unwrap_or(Vec3::ZERO);
            if by != Vec3::ZERO {
                let points: Vec<[f64; 3]> = moving(e).iter().filter_map(|k| e.net.points.get(*k)).map(|p| [p.x, p.y, p.z]).collect();
                run = Some(json!({"feature": feature, "points": points, "by": [by.x, by.y, by.z]}));
            }
        }
    }
    if let Some(params) = run
        && let Err(error) = app.run("surface.tspline.move_points", params)
    {
        app.set_status(crate::friendly_error("surface.tspline.move_points", &error), true);
    }
}

/// A right-click over the cage: the hovered point, line or square is picked, unless it already is,
/// and the cage's menu opens. False when the editor is not open.
pub(crate) fn open_menu(app: &mut SolveApp, at: Pos2) -> bool {
    if !active(app) {
        return false;
    }
    if let Some(p) = hovered(app)
        && let Some(e) = app.dialog.as_ref().and_then(edit)
    {
        let picked = match p {
            Pick::Point(k) => e.points.contains(&k),
            Pick::Line(k) => e.lines.contains(&k),
            Pick::Square(k) => e.squares.contains(&k),
        };
        if !picked {
            apply_picks(app, std::iter::once(p.handle()), false, false);
        }
    }
    crate::context_menu::open_for(app, at, crate::context_menu::Target::TsplineCage);
    true
}

/// The cage's menu.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return Vec::new() };
    use crate::context_menu::{act, cmd};
    vec![
        act("ui.tsplineSplit", tr!(app, "ui.tspline.split_four"), "surface_tspline_split").on(!e.squares.is_empty()),
        act("ui.tsplineMerge", tr!(app, "ui.tspline.merge"), "surface_tspline_merge").on(e.squares.len() >= 2),
        crate::ui_kit::Item::sep(),
        act("ui.tsplineFinish", tr!(app, "ui.tspline.finish"), "finish").key("Enter"),
        act("ui.tsplineCancel", tr!(app, "ui.tspline.cancel"), "close").key("Esc"),
        crate::ui_kit::Item::sep(),
        cmd(app, "edit.undo", "Undo").on(!app.session.undo.is_empty()),
        cmd(app, "edit.redo", "Redo").on(!app.session.redo.is_empty()),
    ]
}

/// Split the picked squares in four (the menu's Split in Four).
pub(crate) fn split(app: &mut SolveApp) {
    on_squares(app, "surface.tspline.split", 1);
}

/// Make the picked squares one (the menu's Merge Squares).
pub(crate) fn merge(app: &mut SolveApp) {
    on_squares(app, "surface.tspline.merge", 2);
}

/// Run `id` on the picked squares, when at least `fewest` are picked; a refusal goes to the status line.
fn on_squares(app: &mut SolveApp, id: &str, fewest: usize) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let squares: Vec<[f64; 2]> = e.squares.iter().filter_map(|k| e.net.squares.get(*k).map(|q| q.at)).collect();
    if squares.len() < fewest {
        return;
    }
    let params = json!({"feature": e.feature, "squares": squares});
    if let Err(error) = app.run(id, params) {
        app.set_status(crate::friendly_error(id, &error), true);
    }
}

/// Finish: the changes stay, the editor closes.
pub(crate) fn finish(app: &mut SolveApp) {
    if app.dialog.as_ref().and_then(edit).is_some() {
        app.dialog = None;
    }
}

/// Cancel: the feature goes back to what it was when the editor opened, and the editor closes. If
/// putting it back is refused (a file operation in progress, say), the editor stays open with its
/// opening state, so Cancel can be tried again.
pub(crate) fn cancel(app: &mut SolveApp) {
    let Some(d) = app.dialog.take() else { return };
    let restored = match &d.kind {
        Kind::TsplineEdit(e) => cancelled(app, e),
        _ => false,
    };
    if !restored {
        app.dialog = Some(d);
    }
}

/// Put the feature back as it was when the editor opened, if it changed since. False when that was
/// refused (the reason goes to the status line).
pub(crate) fn cancelled(app: &mut SolveApp, e: &Edit) -> bool {
    let now = app.session.doc.feature(e.feature).and_then(|f| match &f.kind {
        FeatureKind::SurfaceTspline { definition } => serde_json::to_value(definition.as_ref()).ok(),
        _ => None,
    });
    if now.is_none_or(|now| now == e.original) {
        return true;
    }
    match app.run("timeline.edit", json!({"feature": e.feature, "set": {"definition": e.original}})) {
        Ok(_) => true,
        Err(error) => {
            app.set_status(crate::friendly_error("timeline.edit", &error), true);
            false
        }
    }
}

/// Each frame, before any card: the editor shows none. Enter or the view's check finishes, Escape
/// or the view's cross cancels; it closes at once when its feature is gone. True when it handled
/// the dialog (it is back in `app.dialog` if still open): `None`; another dialog comes back.
pub(crate) fn frame(app: &mut SolveApp, ctx: &egui::Context, mut d: Dialog, escape: bool, corner: Option<crate::ui_kit::Action>) -> Option<Dialog> {
    if edit(&d).is_none() {
        return Some(d);
    }
    // OK however it came: a rebound OK key sets the dialog's confirm flag.
    let confirm = std::mem::take(&mut d.confirm);
    let Some(e) = edit(&d) else { return Some(d) };
    if !exists(app, e.feature) {
        return None;
    }
    let typing = ctx.memory(|m| m.focused().is_some());
    let enter = !typing && ctx.input(|i| i.key_pressed(egui::Key::Enter));
    if escape || corner == Some(crate::ui_kit::Action::Cancel) {
        app.esc_handled |= escape;
        if !cancelled(app, e) {
            app.dialog = Some(d);
        }
        return None;
    }
    if confirm || enter || corner == Some(crate::ui_kit::Action::Ok) {
        return None;
    }
    app.viewport.corner_ok = true;
    app.dialog = Some(d);
    None
}
