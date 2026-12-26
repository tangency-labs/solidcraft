//! A control cage edited on the canvas: its points, lines and squares are drawn over the model,
//! hovered, clicked, boxed and moved with a triad. This is the part every cage editor shares; it
//! knows nothing of what the cage shapes. An editor plugs in through [`CageEditor`]: it gives the
//! cage, keeps the picks, moves the points and names its right-click menu.

use std::collections::BTreeSet;

use egui::{Pos2, Shape, Stroke};
use solidcraft_kernel::form_maths::{self, Projection};
use solidcraft_theme::Tokens;
use solidcraft_values::Vec3;

use crate::{SolveApp, viewport::Proj};

/// How near a cage point a press takes it, on screen.
pub(crate) const POINT_REACH: f32 = 9.0;
/// How near a cage line a press takes it, on screen.
const LINE_REACH: f32 = 6.0;
/// Two hits this close on screen are one place: the nearer to the eye wins ([`Cage::closed`]).
const SAME_PLACE: f32 = 1.0;
/// How much of its ink a part behind the model keeps ([`Cage::behind`]).
const BEHIND: f32 = 0.35;

/// A part of a cage, by its index in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Point(usize),
    Line(usize),
    Square(usize),
}

/// The kinds of part a click may take. A box takes the first of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Kinds {
    pub points: bool,
    pub lines: bool,
    pub squares: bool,
}

impl Kinds {
    pub const ALL: Kinds = Kinds { points: true, lines: true, squares: true };
}

/// A cage in world coordinates. Lines and squares name their points by index; a square with no
/// outline is an empty slot, never drawn or picked.
pub(crate) struct Cage<'a> {
    pub points: &'a [Vec3],
    /// Whether a point is drawn and picked.
    pub shown: &'a dyn Fn(usize) -> bool,
    /// Whether a point is held in place: drawn in the colour of locked sketch geometry.
    pub locked: &'a dyn Fn(usize) -> bool,
    /// Whether a locked point can still be picked, as to unlock it; else it never is, and the
    /// picks round it leave it where it is.
    pub pick_locked: bool,
    /// Whether the model hides a point. A line is behind when both its ends are. What is behind is
    /// drawn fainter, and picked only where nothing in front of it is.
    pub behind: &'a dyn Fn(&Proj, usize) -> bool,
    pub pickable: Kinds,
    /// The cage goes all round the model, so its far side lies behind its near side: of parts at
    /// one place on screen the nearest to the eye is picked. A sheet's is the first in the cage.
    pub closed: bool,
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

    pub fn parts(&self) -> impl Iterator<Item = Part> {
        let (points, lines) = (self.points.iter().copied().map(Part::Point), self.lines.iter().copied().map(Part::Line));
        points.chain(lines).chain(self.squares.iter().copied().map(Part::Square))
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
    /// of the picked squares, but locked ones that can't be picked.
    pub fn moving(&self, cage: &Cage) -> BTreeSet<usize> {
        let mut out = self.points.clone();
        out.extend(self.lines.iter().filter_map(|k| cage.lines.get(*k)).flatten());
        out.extend(self.squares.iter().filter_map(|k| cage.squares.get(*k)).copied().flatten());
        out.retain(|k| cage.pick_locked || !(cage.locked)(*k));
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
    fn triad_id(app: &SolveApp, ui: &egui::Ui) -> egui::Id;
    /// Whether the triad's handles scale instead of moving and turning.
    fn scales(_app: &SolveApp, _ui: &egui::Ui) -> bool {
        false
    }

    /// The triad is being dragged: show the points moved by the drag, and when it is done make the
    /// whole move one undoable change.
    fn moved(app: &mut SolveApp, grab: Grab);

    /// The menu a right-click opens, if the editor has one.
    fn menu() -> Option<crate::context_menu::Target> {
        None
    }
}

/// A frame of the triad's drag.
pub(crate) struct Grab<'a> {
    pub ui: &'a egui::Ui,
    pub proj: &'a Proj,
    pub triad: crate::gizmo::Triad,
    pub drag: crate::gizmo::Drag,
    /// The points the picks move.
    pub points: BTreeSet<usize>,
}

/// The part under `pos`: a point first, then a line, then a square, then a point or line behind
/// the model.
pub(crate) fn hit<E: CageEditor>(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Part> {
    if !proj.rect.contains(pos) || crate::shell::covered(app, pos) {
        return None;
    }
    E::cage(app, |cage| cage.hit(proj, pos))?
}

/// Whether a point or a line in front of the model is under `pos`.
pub(crate) fn in_front<E: CageEditor>(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    E::cage(app, |cage| cage.wire(proj, pos, false)).flatten().is_some()
}

/// What a box takes, on both sides of the model: the points whose marker it takes; where points
/// can't be picked the lines, or the squares, that it takes.
pub(crate) fn boxed<E: CageEditor>(app: &SolveApp, proj: &Proj, region: &crate::selection::BoxSel) -> Vec<Part> {
    E::cage(app, |cage| cage.boxed(proj, region)).unwrap_or_default()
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

/// How the points `of` are drawn, for an editor's marks round them; `None` for one off the view.
pub(crate) fn dots<E: CageEditor>(app: &SolveApp, proj: &Proj, of: impl Iterator<Item = usize>) -> Vec<Option<Dot>> {
    let (picks, hover) = (E::picks(app), E::hovered(app));
    E::cage(app, |cage| {
        let moving = picks.moving(cage);
        of.map(|k| cage.dot(proj, k, hover, &moving, &|k| (cage.behind)(proj, k))).collect()
    })
    .unwrap_or_default()
}

/// Show the triad on the picks and hand its drag to the editor. True while it is dragged.
pub(crate) fn drag<E: CageEditor>(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) -> bool {
    let Some(triad) = triad::<E>(app) else { return false };
    let (id, scale) = (E::triad_id(app, ui), E::scales(app, ui));
    let Some(drag) = crate::gizmo::show_mode(ui, painter, proj, id, &triad, 0.0, scale) else { return false };
    let picks = E::picks(app);
    let points = E::cage(app, |cage| picks.moving(cage)).unwrap_or_default();
    E::moved(app, Grab { ui, proj, triad, drag, points });
    true
}

/// A right-click over the cage: the hovered part is picked, unless it already is, and the
/// editor's menu opens.
pub(crate) fn open_menu<E: CageEditor>(app: &mut SolveApp, at: Pos2) {
    if let Some(part) = E::hovered(app)
        && !E::picks(app).contains(part)
    {
        pick::<E>(app, [part], false, false);
    }
    if let Some(menu) = E::menu() {
        crate::context_menu::open_for(app, at, menu);
    }
}

/// A cage point as drawn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Dot {
    pub at: Pos2,
    pub radius: f32,
    pub fill: egui::Color32,
    outline: Stroke,
}

/// The ink of a part neither picked nor hovered: fainter behind the model.
fn ink(faint: bool) -> egui::Color32 {
    let ink = Tokens::get().body_edge;
    if faint { ink.gamma_multiply(BEHIND) } else { ink }
}

fn screen(proj: &Proj, p: Vec3) -> Option<Pos2> {
    proj.to_screen(p).filter(|s| s.is_finite())
}

impl Cage<'_> {
    fn at(&self, proj: &Proj, k: usize) -> Option<Pos2> {
        self.points.get(k).and_then(|p| screen(proj, *p))
    }

    fn outline(&self, proj: &Proj, square: &[usize]) -> Vec<Pos2> {
        square.iter().filter_map(|k| self.at(proj, *k)).collect()
    }

    fn middle(&self, square: &[usize]) -> Vec3 {
        let points: Vec<Vec3> = square.iter().filter_map(|k| self.points.get(*k).copied()).collect();
        points.iter().fold(Vec3::ZERO, |a, p| a + *p) / points.len().max(1) as f64
    }

    /// The points a click or a box may take.
    fn free(&self) -> impl Iterator<Item = usize> {
        (0..self.points.len()).filter(|k| (self.shown)(*k) && (self.pick_locked || !(self.locked)(*k)))
    }

    /// Where a point is drawn: with the move of a drag in progress, when the picks move it.
    fn drawn(&self, proj: &Proj, k: usize, moving: &BTreeSet<usize>) -> Option<Pos2> {
        let offset = if moving.contains(&k) { self.preview } else { Vec3::ZERO };
        self.points.get(k).and_then(|p| screen(proj, *p + offset))
    }

    /// A locked point keeps its colour as a ring while it is picked.
    fn dot(&self, proj: &Proj, k: usize, hover: Option<Part>, moving: &BTreeSet<usize>, behind: &dyn Fn(usize) -> bool) -> Option<Dot> {
        let t = Tokens::get();
        let (picked, locked) = (moving.contains(&k), (self.locked)(k));
        let lit = picked || hover == Some(Part::Point(k));
        let faint = !lit && !locked && behind(k);
        let fill = if picked {
            t.sel_vertex
        } else if locked {
            t.sketch_locked
        } else {
            ink(faint)
        };
        let outline = if picked && locked {
            Stroke::new(2.0, t.sketch_locked)
        } else if faint {
            Stroke::NONE
        } else {
            Stroke::new(1.0, t.viewport_top)
        };
        Some(Dot { at: self.drawn(proj, k, moving)?, radius: if lit { 5.0 } else { 3.5 }, fill, outline })
    }

    /// Whether both ends of a line are behind the model.
    fn line_behind(&self, proj: &Proj, line: &[usize; 2]) -> bool {
        line.iter().all(|k| (self.behind)(proj, *k))
    }

    fn hit(&self, proj: &Proj, pos: Pos2) -> Option<Part> {
        self.wire(proj, pos, false).or_else(|| self.square(proj, pos).map(Part::Square)).or_else(|| self.wire(proj, pos, true))
    }

    /// The point, else the line, under `pos`: of those behind the model or of those that are not.
    /// The screen maths is the shared one: the viewport's glyph pick, the Forms editor's segment hit.
    fn wire(&self, proj: &Proj, pos: Pos2, behind: bool) -> Option<Part> {
        let (from, back) = (proj.cam.eye(), proj.cam.back());
        // A parallel view shows what is behind the eye too: there the depth along the view counts.
        let depth = |p: Vec3| if proj.cam.fov > 0.0 { form_maths::distance2(p, from) } else { form_maths::component_along(from - p, back) };
        let projection = Projection { matrix: proj.vp.0, origin: [proj.rect.left(), proj.rect.top()], size: [proj.rect.width(), proj.rect.height()] };
        let pixel = [pos.x, pos.y];
        let point = || {
            let shown = self.free().filter(|_| self.pickable.points);
            if !self.closed {
                let points = shown.filter(|k| (self.behind)(proj, *k) == behind).filter_map(|k| self.at(proj, k).map(|s| (k, s)));
                return crate::selection::nearest_glyph(points, pos, POINT_REACH).map(|(k, _)| Part::Point(k));
            }
            let near = shown.filter_map(|k| {
                let p = *self.points.get(k)?;
                let (d2, _) = form_maths::segment_hit(projection, pixel, [p, p])?;
                (d2 <= POINT_REACH * POINT_REACH && (self.behind)(proj, k) == behind).then(|| (k, d2.max(0.0).sqrt(), depth(p)))
            });
            front(near.collect()).map(Part::Point)
        };
        let line = || {
            let near = self.lines.iter().enumerate().filter(|_| self.pickable.lines).filter_map(|(k, line)| {
                let [a, b] = *line;
                let (d2, at) = form_maths::segment_hit(projection, pixel, [*self.points.get(a)?, *self.points.get(b)?])?;
                (d2 <= LINE_REACH * LINE_REACH && self.line_behind(proj, line) == behind).then(|| (k, d2.max(0.0).sqrt(), depth(at)))
            });
            let found = if self.closed { front(near.collect()) } else { near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(k, ..)| k) };
            found.map(Part::Line)
        };
        point().or_else(line)
    }

    /// The square under `pos`. Of a closed cage's, the first one the pointer's ray meets: its middle
    /// can be farther than that of a square behind it. Each is taken as the triangles round its middle.
    fn square(&self, proj: &Proj, pos: Pos2) -> Option<usize> {
        if !self.pickable.squares {
            return None;
        }
        if !self.closed {
            return self.squares.iter().position(|q| crate::selection::inside_polygon(pos, &self.outline(proj, q)));
        }
        let (origin, direction) = proj.ray(pos);
        let ray = solidcraft_engine::geom::RayFrame::new(origin, direction)?;
        let (mut owners, mut triangles) = (Vec::new(), Vec::new());
        for (k, square) in self.squares.iter().enumerate() {
            let middle = self.middle(square);
            for (a, b) in square.iter().zip(square.iter().cycle().skip(1)) {
                owners.push(k);
                triangles.push(self.points.get(*a).zip(self.points.get(*b)).map(|(a, b)| [middle, *a, *b]));
            }
        }
        ray.nearest(triangles.into_iter()).and_then(|(_, k)| owners.get(k).copied())
    }

    fn boxed(&self, proj: &Proj, region: &crate::selection::BoxSel) -> Vec<Part> {
        // One partly outside the view's depth is left out.
        let whole = |ids: &[usize], close: bool| {
            let mut line = self.outline(proj, ids);
            if line.is_empty() || line.len() != ids.len() {
                return false;
            }
            if close && let Some(first) = line.first().copied() {
                line.push(first);
            }
            region.takes(&line)
        };
        if self.pickable.points {
            let marker = egui::Vec2::splat(2.0 * POINT_REACH);
            self.free()
                .filter(|k| self.at(proj, *k).is_some_and(|at| region.takes_rect(egui::Rect::from_center_size(at, marker))))
                .map(Part::Point)
                .collect()
        } else if self.pickable.lines {
            self.lines.iter().enumerate().filter(|(_, line)| whole(*line, false)).map(|(k, _)| Part::Line(k)).collect()
        } else {
            self.squares.iter().enumerate().filter(|(_, q)| whole(q, true)).map(|(k, _)| Part::Square(k)).collect()
        }
    }

    /// Draw the squares that are lit up, the lines, then the points. A picked part is in the
    /// selection's colours, and so is every point the picks move; the hovered one is in the
    /// hover's.
    fn draw(&self, painter: &egui::Painter, proj: &Proj, handles: &str, hover: Option<Part>, picks: &Picks) {
        let t = Tokens::get();
        let moving = picks.moving(self);
        // Asked for once a point: the lines ask again for their ends.
        let hidden: Vec<bool> = (0..self.points.len()).map(|k| (self.behind)(proj, k)).collect();
        let behind = |k: usize| hidden.get(k).copied().unwrap_or(false);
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
        for (k, line) in self.lines.iter().enumerate() {
            let (Some(a), Some(b)) = (at(line[0]), at(line[1])) else { continue };
            let stroke = if picks.lines.contains(&k) {
                Stroke::new(2.5, t.sel_edge)
            } else if hover == Some(Part::Line(k)) {
                Stroke::new(2.5, t.hover_edge)
            } else {
                // The body's own edge ink: it stands out on the sheet in light and dark themes.
                Stroke::new(1.0, ink(line.iter().all(|k| behind(*k))))
            };
            painter.line_segment([a, b], stroke);
            crate::scenario::publish_handle(&format!("{handles}:line:{k}"), a + (b - a) * 0.5);
        }
        for k in (0..self.points.len()).filter(|k| (self.shown)(*k)) {
            let Some(dot) = self.dot(proj, k, hover, &moving, &behind) else { continue };
            painter.circle(dot.at, dot.radius, dot.fill, dot.outline);
            crate::scenario::publish_handle(&format!("{handles}:point:{k}"), dot.at);
        }
    }
}

/// The nearest on screen of `near` (index, distance on screen, depth in the view); of those within
/// [`SAME_PLACE`] of it, the one in front.
fn front(near: Vec<(usize, f32, f64)>) -> Option<usize> {
    let best = near.iter().map(|(_, d, _)| *d).min_by(f32::total_cmp)?;
    near.into_iter().filter(|(_, d, _)| *d <= best + SAME_PLACE).min_by(|a, b| a.2.total_cmp(&b.2)).map(|(k, ..)| k)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held in place: a corner of the square, on neither line.
    const LOCKED: usize = 3;

    /// A square of two triangles' worth of points: 0 and 1 below, 2 and 3 above.
    fn with_square<R>(pick_locked: bool, with: impl FnOnce(&Cage) -> R) -> R {
        let points = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 0.0)];
        let outline = [0, 1, 2, 3];
        with(&Cage {
            points: &points,
            shown: &|_| true,
            locked: &|k| k == LOCKED,
            pick_locked,
            behind: &|_, _| false,
            pickable: Kinds::ALL,
            closed: false,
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
    fn of_parts_at_one_place_the_nearest_to_the_eye_is_in_front() {
        assert_eq!(front(vec![(0, 0.2, 900.0), (1, 0.9, 100.0), (2, 1.5, 1.0)]), Some(1));
        assert_eq!(front(vec![(0, 3.0, 1.0), (1, 0.5, 900.0)]), Some(1));
        assert_eq!(front(Vec::new()), None);
    }

    #[test]
    fn a_parallel_view_picks_the_point_in_front_also_where_both_are_behind_the_eye() {
        let cam = solidcraft_viewport::Camera { fov: 0.0, distance: 10.0, ..Default::default() };
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let proj = Proj { cam, vp: cam.view_proj(4.0 / 3.0, 100.0), rect, bounds: None };
        let points = [cam.target - cam.back() * 5.0, cam.target + cam.back() * 30.0];
        with_square(false, |square| {
            let cage = Cage { points: &points, closed: true, lines: &[], squares: &[], ..*square };
            assert_eq!(cage.hit(&proj, rect.center()), Some(Part::Point(1)));
        });
    }

    #[test]
    fn picks_move_their_points_line_ends_and_square_outlines_once() {
        for pick_locked in [false, true] {
            with_square(pick_locked, |cage| {
                let moving = |parts: &[Part]| {
                    let mut picks = Picks::default();
                    picks.pick(parts.iter().copied(), false, false);
                    picks.moving(cage).into_iter().collect::<Vec<_>>()
                };
                assert_eq!(moving(&[Part::Point(2), Part::Line(0)]), [0, 1, 2]);
                // The square's locked corner stays where it is, unless it can be picked.
                let all: &[usize] = if pick_locked { &[0, 1, 2, 3] } else { &[0, 1, 2] };
                assert_eq!(moving(&[Part::Point(2), Part::Square(0), Part::Line(1)]), all);
                assert_eq!(cage.free().collect::<Vec<_>>(), all);
                // A pick the cage no longer has moves nothing.
                assert!(moving(&[Part::Line(9), Part::Square(9)]).is_empty());
            });
        }
    }
}
