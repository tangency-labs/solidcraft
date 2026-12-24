//! A control cage edited on the canvas: its points, lines and squares are drawn over the model,
//! hovered, clicked, boxed and moved with a triad. This is the part every cage editor shares; it
//! knows nothing of what the cage shapes. An editor plugs in through [`CageEditor`]: it gives the
//! cage, keeps the picks, moves the points and names its right-click menu.

use std::collections::BTreeSet;

use cad_values::Vec3;
use egui::{Pos2, Shape, Stroke};
use solidcraft_kernel::form_maths::{self, Projection};
use solidcraft_theme::Tokens;

use crate::{SolveApp, viewport::Proj};

/// How near a cage point a press takes it, on screen.
pub(crate) const POINT_REACH: f32 = 9.0;
/// How near a cage line a press takes it, on screen.
const LINE_REACH: f32 = 6.0;

/// A part of a cage, by its index in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Point(usize),
    Line(usize),
    Square(usize),
}

/// A cage in world coordinates. Lines and squares name their points by index.
pub(crate) struct Cage<'a> {
    pub points: &'a [Vec3],
    /// Whether a point is drawn and picked.
    pub shown: &'a dyn Fn(usize) -> bool,
    /// Whether a point is held in place: drawn in the colour of locked sketch geometry, never
    /// picked, and left where it is by the picks round it.
    pub locked: &'a dyn Fn(usize) -> bool,
    pub lines: &'a [[usize; 2]],
    pub squares: &'a [&'a [usize]],
    /// The move of a drag in progress that `points` don't have yet: the points the picks move are
    /// drawn, with the triad, this far off.
    pub preview: Vec3,
}

/// The picked parts of a cage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Picks {
    pub points: BTreeSet<usize>,
    pub lines: BTreeSet<usize>,
    pub squares: BTreeSet<usize>,
}

impl Picks {
    pub fn contains(&self, part: Part) -> bool {
        match part {
            Part::Point(k) => self.points.contains(&k),
            Part::Line(k) => self.lines.contains(&k),
            Part::Square(k) => self.squares.contains(&k),
        }
    }

    /// Pick `parts`: replace the picks, or with `add` keep them too; `toggle` takes out one that
    /// is picked already.
    pub fn pick(&mut self, parts: impl IntoIterator<Item = Part>, add: bool, toggle: bool) {
        if !add {
            *self = Self::default();
        }
        for part in parts {
            let (set, k) = match part {
                Part::Point(k) => (&mut self.points, k),
                Part::Line(k) => (&mut self.lines, k),
                Part::Square(k) => (&mut self.squares, k),
            };
            if toggle && !set.insert(k) {
                set.remove(&k);
            } else {
                set.insert(k);
            }
        }
    }

    /// The points the picks move: the picked points, the ends of the picked lines and the outlines
    /// of the picked squares, but the locked ones.
    pub fn moving(&self, cage: &Cage) -> BTreeSet<usize> {
        let mut out = self.points.clone();
        out.extend(self.lines.iter().filter_map(|k| cage.lines.get(*k)).flatten());
        out.extend(self.squares.iter().filter_map(|k| cage.squares.get(*k)).copied().flatten());
        out.retain(|k| !(cage.locked)(*k));
        out
    }
}

/// An editor with a control cage. Its functions take the app because its state lives there.
pub(crate) trait CageEditor {
    /// The parts are published as the handles `{HANDLES}:point|line|square:{index}`.
    const HANDLES: &'static str;

    /// Run `with` on the cage; `None` when the editor is not open.
    fn cage<R>(app: &SolveApp, with: impl FnOnce(&Cage) -> R) -> Option<R>;

    fn picks(app: &SolveApp) -> Picks;
    fn set_picks(app: &mut SolveApp, picks: Picks);

    /// The part under the pointer.
    fn hovered(app: &SolveApp) -> Option<Part>;

    /// The triad on the picks, whose moving points have their middle at `middle`; `None` while
    /// they can't be moved.
    fn triad(app: &SolveApp, middle: Vec3) -> Option<crate::gizmo::Triad>;
    fn triad_id(app: &SolveApp) -> egui::Id;

    /// The triad is being dragged: show `points` moved by `drag`, and when it is done make the
    /// whole move one undoable change.
    fn moved(app: &mut SolveApp, points: &BTreeSet<usize>, drag: crate::gizmo::Drag);

    /// The menu a right-click opens.
    fn menu() -> crate::context_menu::Target;
}

/// The part under `pos`: a point first, then a line, then a square.
pub(crate) fn hit<E: CageEditor>(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Part> {
    if !proj.rect.contains(pos) || crate::shell::covered(app, pos) {
        return None;
    }
    E::cage(app, |cage| cage.hit(proj, pos))?
}

/// The points a box takes: each one whose marker lies in it.
pub(crate) fn boxed<E: CageEditor>(app: &SolveApp, proj: &Proj, takes: impl Fn(Pos2) -> bool) -> Vec<Part> {
    E::cage(app, |cage| cage.boxed(proj, takes)).unwrap_or_default()
}

/// Pick `parts` as a click or a box does: replace the picks, add to them, or toggle each part.
pub(crate) fn pick<E: CageEditor>(app: &mut SolveApp, parts: impl IntoIterator<Item = Part>, add: bool, toggle: bool) {
    let mut picks = E::picks(app);
    picks.pick(parts, add, toggle);
    E::set_picks(app, picks);
}

/// The triad on the picks, at the middle of the points they move.
pub(crate) fn triad<E: CageEditor>(app: &SolveApp) -> Option<crate::gizmo::Triad> {
    let picks = E::picks(app);
    let middle = E::cage(app, |cage| {
        let points: Vec<Vec3> = picks.moving(cage).iter().filter_map(|k| cage.points.get(*k).copied()).collect();
        (!points.is_empty()).then(|| points.iter().fold(Vec3::ZERO, |a, p| a + *p) / points.len() as f64 + cage.preview)
    })??;
    E::triad(app, middle)
}

/// Draw the cage with its hover and picks. An editor draws its own marks after this, then the
/// triad ([`drag`]).
pub(crate) fn draw<E: CageEditor>(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let (picks, hover) = (E::picks(app), E::hovered(app));
    E::cage(app, |cage| cage.draw(painter, proj, E::HANDLES, hover, &picks));
}

/// Show the triad on the picks and hand its drag to the editor.
pub(crate) fn drag<E: CageEditor>(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    if let Some(triad) = triad::<E>(app)
        && let Some(drag) = crate::gizmo::show(ui, painter, proj, E::triad_id(app), &triad, 0.0)
    {
        let picks = E::picks(app);
        let points = E::cage(app, |cage| picks.moving(cage)).unwrap_or_default();
        E::moved(app, &points, drag);
    }
}

/// How the points `of` are drawn, for an editor's marks round them; `None` for one off the view.
pub(crate) fn dots<E: CageEditor>(app: &SolveApp, proj: &Proj, of: impl Iterator<Item = usize>) -> Vec<Option<Dot>> {
    let (picks, hover) = (E::picks(app), E::hovered(app));
    E::cage(app, |cage| {
        let moving = picks.moving(cage);
        of.map(|k| cage.dot(proj, k, hover, &moving)).collect()
    })
    .unwrap_or_default()
}

/// A right-click over the cage: the hovered part is picked, unless it already is, and the
/// editor's menu opens.
pub(crate) fn open_menu<E: CageEditor>(app: &mut SolveApp, at: Pos2) {
    if let Some(part) = E::hovered(app)
        && !E::picks(app).contains(part)
    {
        pick::<E>(app, [part], false, false);
    }
    crate::context_menu::open_for(app, at, E::menu());
}

/// A cage point as drawn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Dot {
    pub at: Pos2,
    pub radius: f32,
    pub fill: egui::Color32,
}

fn screen(proj: &Proj, p: Vec3) -> Option<Pos2> {
    proj.to_screen(p).filter(|s| s.is_finite())
}

impl Cage<'_> {
    fn at(&self, proj: &Proj, k: usize) -> Option<Pos2> {
        self.points.get(k).and_then(|p| screen(proj, *p))
    }

    /// The points a click or a box may take.
    fn free(&self) -> impl Iterator<Item = usize> {
        (0..self.points.len()).filter(|k| (self.shown)(*k) && !(self.locked)(*k))
    }

    /// Where a point is drawn: with the move of a drag in progress, when the picks move it.
    fn drawn(&self, proj: &Proj, k: usize, moving: &BTreeSet<usize>) -> Option<Pos2> {
        let offset = if moving.contains(&k) { self.preview } else { Vec3::ZERO };
        self.points.get(k).and_then(|p| screen(proj, *p + offset))
    }

    fn dot(&self, proj: &Proj, k: usize, hover: Option<Part>, moving: &BTreeSet<usize>) -> Option<Dot> {
        let t = Tokens::get();
        let picked = moving.contains(&k);
        let fill = if picked {
            t.sel_vertex
        } else if (self.locked)(k) {
            t.sketch_locked
        } else {
            t.body_edge
        };
        let radius = if picked || hover == Some(Part::Point(k)) { 5.0 } else { 3.5 };
        Some(Dot { at: self.drawn(proj, k, moving)?, radius, fill })
    }

    /// The screen maths is the shared one: the viewport's glyph pick, the Forms editor's segment
    /// hit, the selection's polygon test.
    fn hit(&self, proj: &Proj, pos: Pos2) -> Option<Part> {
        let points = self.free().filter_map(|k| self.at(proj, k).map(|s| (k, s)));
        if let Some((k, _)) = crate::selection::nearest_glyph(points, pos, POINT_REACH) {
            return Some(Part::Point(k));
        }
        let projection = Projection { matrix: proj.vp.0, origin: [proj.rect.left(), proj.rect.top()], size: [proj.rect.width(), proj.rect.height()] };
        let line = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(k, [a, b])| {
                let (d2, _) = form_maths::segment_hit(projection, [pos.x, pos.y], [*self.points.get(*a)?, *self.points.get(*b)?])?;
                (d2 <= LINE_REACH * LINE_REACH).then_some((k, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((k, _)) = line {
            return Some(Part::Line(k));
        }
        self.squares
            .iter()
            .position(|q| {
                let outline: Vec<Pos2> = q.iter().filter_map(|k| self.at(proj, *k)).collect();
                crate::selection::inside_polygon(pos, &outline)
            })
            .map(Part::Square)
    }

    fn boxed(&self, proj: &Proj, takes: impl Fn(Pos2) -> bool) -> Vec<Part> {
        self.free().filter(|k| self.at(proj, *k).is_some_and(&takes)).map(Part::Point).collect()
    }

    /// Draw the squares that are lit up, the lines, then the points. A picked part is in the
    /// selection's colours, and so is every point the picks move; the hovered one is in the
    /// hover's.
    fn draw(&self, painter: &egui::Painter, proj: &Proj, handles: &str, hover: Option<Part>, picks: &Picks) {
        let t = Tokens::get();
        let moving = picks.moving(self);
        let at = |k: usize| self.drawn(proj, k, &moving);
        for (k, q) in self.squares.iter().enumerate() {
            let lit = if picks.squares.contains(&k) {
                Some(t.sel_face.gamma_multiply(0.45))
            } else if hover == Some(Part::Square(k)) {
                Some(t.body_selected.gamma_multiply(0.35))
            } else {
                None
            };
            let outline: Vec<Pos2> = q.iter().filter_map(|v| at(*v)).collect();
            if outline.is_empty() {
                continue;
            }
            let middle = outline.iter().fold(egui::Vec2::ZERO, |a, p| a + p.to_vec2()) / outline.len() as f32;
            if let Some(fill) = lit
                && outline.len() == q.len()
            {
                painter.add(Shape::convex_polygon(outline, fill, Stroke::NONE));
            }
            crate::scenario::publish_handle(&format!("{handles}:square:{k}"), middle.to_pos2());
        }
        for (k, [a, b]) in self.lines.iter().enumerate() {
            let (Some(a), Some(b)) = (at(*a), at(*b)) else { continue };
            let stroke = if picks.lines.contains(&k) {
                Stroke::new(2.5, t.sel_edge)
            } else if hover == Some(Part::Line(k)) {
                Stroke::new(2.5, t.hover_edge)
            } else {
                // The body's own edge ink: it stands out on the sheet in light and dark themes.
                Stroke::new(1.0, t.body_edge)
            };
            painter.line_segment([a, b], stroke);
            crate::scenario::publish_handle(&format!("{handles}:line:{k}"), a + (b - a) * 0.5);
        }
        for k in (0..self.points.len()).filter(|k| (self.shown)(*k)) {
            let Some(dot) = self.dot(proj, k, hover, &moving) else { continue };
            painter.circle(dot.at, dot.radius, dot.fill, Stroke::new(1.0, t.viewport_top));
            crate::scenario::publish_handle(&format!("{handles}:point:{k}"), dot.at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held in place: a corner of the square, on neither line.
    const LOCKED: usize = 3;

    /// A square of two triangles' worth of points: 0 and 1 below, 2 and 3 above.
    fn with_square<R>(with: impl FnOnce(&Cage) -> R) -> R {
        let points = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 0.0)];
        let outline = [0, 1, 2, 3];
        with(&Cage {
            points: &points,
            shown: &|_| true,
            locked: &|k| k == LOCKED,
            lines: &[[0, 1], [1, 2]],
            squares: &[&outline],
            preview: Vec3::ZERO,
        })
    }

    #[test]
    fn picks_replace_add_and_toggle() {
        let mut picks = Picks::default();
        picks.pick([Part::Point(1), Part::Line(1)], false, false);
        picks.pick([Part::Point(2)], true, false);
        assert!(picks.contains(Part::Point(1)) && picks.contains(Part::Point(2)) && picks.contains(Part::Line(1)));
        // Adding a picked part again keeps it; toggling takes it out and puts it back.
        picks.pick([Part::Point(2)], true, false);
        assert!(picks.contains(Part::Point(2)));
        picks.pick([Part::Point(2)], true, true);
        assert!(!picks.contains(Part::Point(2)));
        picks.pick([Part::Point(2)], true, true);
        assert!(picks.contains(Part::Point(2)));
        picks.pick([Part::Square(0)], false, false);
        assert_eq!(picks, Picks { squares: BTreeSet::from([0]), ..Picks::default() });
        picks.pick([], false, false);
        assert_eq!(picks, Picks::default());
    }

    #[test]
    fn picks_move_their_points_line_ends_and_square_outlines_once() {
        with_square(|cage| {
            let moving = |parts: &[Part]| {
                let mut picks = Picks::default();
                picks.pick(parts.iter().copied(), false, false);
                picks.moving(cage).into_iter().collect::<Vec<_>>()
            };
            assert_eq!(moving(&[Part::Point(2), Part::Line(0)]), [0, 1, 2]);
            // The square's locked corner stays where it is.
            assert_eq!(moving(&[Part::Point(2), Part::Square(0), Part::Line(1)]), [0, 1, 2]);
            assert_eq!(cage.free().collect::<Vec<_>>(), [0, 1, 2]);
            // A pick the cage no longer has moves nothing.
            assert!(moving(&[Part::Line(9), Part::Square(9)]).is_empty());
        });
    }
}
