//! Motions shared by the viewport's handles: a state factor that eases in and out each way on its
//! own terms, a handle stepping back while another works, a colour that comes and goes, the
//! offset a press keeps for its drag, and an offset that slides instead of jumping. egui's own
//! `animate_bool_with_time` is one time both ways and linear; these are what the placement
//! handles needed on top of it (#4384), kept apart so the next manipulator reuses them.

use egui::{Color32, Context, Id, Pos2, Response, Ui, Vec2};

/// A 0 to 1 factor that eases towards 1 while `on` and back to 0 when not, each way with its own
/// time and easing: a hover that opens slowly and leaves fast, for one.
#[derive(Clone, Copy)]
pub struct Transition {
    /// Seconds to reach 1, and to fall back to 0.
    pub on_s: f32,
    pub off_s: f32,
    /// The easing each way (`egui::emath::easing`).
    pub ease_on: fn(f32) -> f32,
    pub ease_off: fn(f32) -> f32,
}

impl Transition {
    /// The same time both ways, linear.
    pub const fn symmetric(s: f32) -> Self {
        Self { on_s: s, off_s: s, ease_on: egui::emath::easing::linear, ease_off: egui::emath::easing::linear }
    }

    /// The factor this frame. Repaints only while it moves.
    pub fn run(&self, ctx: &Context, id: Id, on: bool) -> Factor {
        let (time, ease) = if on { (self.on_s, self.ease_on) } else { (self.off_s, self.ease_off) };
        Factor { t: ctx.animate_bool_with_time_and_easing(id, on, time, ease), rising: on }
    }
}

/// A [`Transition`]'s value: where it is and which way it goes, so a look can morph on the way
/// up and fade on the way down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Factor {
    pub t: f32,
    pub rising: bool,
}

impl Factor {
    /// On the way down and not yet gone.
    pub fn fading(self) -> bool {
        !self.rising && self.t > 0.0
    }
}

/// How much of itself a thing keeps while it steps back: 1 normally, `keep` while `back`,
/// eased over `s` seconds.
pub fn step_back(ctx: &Context, id: Id, back: bool, keep: f32, s: f32) -> f32 {
    1.0 - (1.0 - keep) * ctx.animate_bool_with_time(id, back, s)
}

/// `colour` eased in over `s` seconds from `from`, and eased out again from the last colour given
/// once there is none: the colour it fades out of is the one it was on.
pub fn tint(ctx: &Context, id: Id, colour: Option<Color32>, from: Color32, s: f32) -> Option<Color32> {
    if let Some(c) = colour {
        ctx.data_mut(|d| d.insert_temp(id.with("colour"), c));
    }
    let t = ctx.animate_bool_with_time(id, colour.is_some(), s);
    ctx.data(|d| d.get_temp::<Color32>(id.with("colour"))).filter(|_| t > 0.01).map(|c| from.lerp_to_gamma(c, t))
}

/// The gap a press keeps for its drag: `at_press` measures it from where the button went down
/// (none when it cannot), and every dragged frame gets it back, so what is dragged follows the
/// pointer from where it was grabbed instead of jumping onto it at the first move. Measured from
/// the press, not the pointer when the drag starts: a handle that also takes clicks only knows it
/// is dragged once the pointer has moved a few points.
pub fn grab<T: Clone + Send + Sync + 'static>(ui: &Ui, id: Id, r: &Response, at_press: impl FnOnce(Pos2) -> Option<T>) -> Option<T> {
    if r.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin()).or_else(|| r.interact_pointer_pos())
    {
        match at_press(p) {
            Some(g) => {
                ui.data_mut(|d| d.insert_temp(id, g));
            }
            None => ui.data_mut(|d| d.remove::<T>(id)),
        }
    }
    if r.dragged() { ui.data(|d| d.get_temp::<T>(id)) } else { None }
}

/// A handle in the view that senses `sense` at `rect`: [`ui.interact`](Ui::interact) through
/// [`primary_only`], so only the primary button drags it. Every handle a drag moves (tool arrows,
/// gizmos, placement markers, spline and value-box grips) is made here.
pub fn handle(ui: &Ui, rect: egui::Rect, id: Id, sense: egui::Sense) -> Response {
    if rect.is_positive() {
        with_reaches(ui.ctx(), |r| r.note(Known { id, usual: Reach::Area(rect), grows: false }, false));
    }
    primary_only(over_views(ui, rect, id, sense))
}

/// [`ui.interact`](Ui::interact) for what a view shows on its model under an id that is the same in
/// every view. Side by side, the views are drawn into one layer, the focused one last: there `id`
/// moves up over that view's picture, not left where another view put it, under the picture.
pub fn over_views(ui: &Ui, rect: egui::Rect, id: Id, sense: egui::Sense) -> Response {
    ui.interact_opt(rect, id, sense, egui::InteractOptions { move_to_top: true })
}

/// Where a press takes a handle of the usual size.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Reach {
    Area(egui::Rect),
    /// An arrow: `stem` points either side of its line, and `tip` points each way from its tip.
    Arrow {
        from: Pos2,
        to: Pos2,
        stem: f32,
        tip: f32,
    },
}

impl Reach {
    pub(crate) fn contains(self, p: Pos2) -> bool {
        match self {
            Self::Area(r) => r.contains(p),
            Self::Arrow { from, to, stem, tip } => {
                crate::canvas::to_segment(p, from, to) <= stem || egui::Rect::from_center_size(to, Vec2::splat(2.0 * tip)).contains(p)
            }
        }
    }

    /// How far `p` is from the arrow's line, or from the middle of the area.
    fn away(self, p: Pos2) -> f32 {
        match self {
            Self::Area(r) => crate::canvas::to_segment(p, r.center(), r.center()),
            Self::Arrow { from, to, .. } => crate::canvas::to_segment(p, from, to),
        }
    }

    /// The reach `scale` times as wide.
    fn grown(self, scale: f32) -> Self {
        match self {
            Self::Area(r) => Self::Area(egui::Rect::from_center_size(r.center(), r.size() * scale)),
            Self::Arrow { from, to, stem, tip } => Self::Arrow { from, to, stem: stem * scale, tip: tip * scale },
        }
    }

    /// The rectangle round the reach.
    fn bounds(self) -> egui::Rect {
        match self {
            Self::Area(r) => r,
            Self::Arrow { from, to, stem, tip } => {
                egui::Rect::from_two_pos(from, to).expand(stem).union(egui::Rect::from_center_size(to, Vec2::splat(2.0 * tip)))
            }
        }
    }
}

/// A handle of a pass: its usual reach, and whether it grows with the arrows' size.
#[derive(Clone, Copy)]
struct Known {
    id: Id,
    usual: Reach,
    grows: bool,
}

/// The handles of a window's last pass and of the one being drawn.
#[derive(Clone, Default)]
struct Reaches {
    pass: u64,
    last: Vec<Known>,
    now: Vec<Known>,
}

impl Reaches {
    fn note(&mut self, handle: Known, replace: bool) {
        match self.now.iter_mut().find(|k| k.id == handle.id) {
            Some(known) if replace => *known = handle,
            Some(_) => {}
            None => self.now.push(handle),
        }
    }
}

fn with_reaches<R>(ctx: &Context, f: impl FnOnce(&mut Reaches) -> R) -> R {
    let pass = ctx.cumulative_pass_nr();
    let key = Id::unique("sc_handle_reaches").with(ctx.viewport_id());
    ctx.data_mut(|d| {
        let r = d.get_temp_mut_or_default::<Reaches>(key);
        if r.pass != pass {
            let shown = std::mem::take(&mut r.now);
            r.last = if r.pass.wrapping_add(1) == pass { shown } else { Vec::new() };
            r.pass = pass;
        }
        f(r)
    })
}

/// Whether the press under way is on a handle made with [`handle`], moved yet or not. An arrow seen
/// end on, no longer on screen than its tip, can't be pulled and doesn't count.
pub(crate) fn handle_pressed(ctx: &Context) -> bool {
    let Some(pressed) = ctx.dragged_id() else { return false };
    let end_on = |known: &Known| matches!(known.usual, Reach::Arrow { from, to, tip, .. } if from.distance(to) <= tip);
    with_reaches(ctx, |r| r.last.iter().chain(&r.now).any(|known| known.id == pressed && !end_on(known)))
}

/// How much larger than `usual` the handle `id` is to be taken now, when its handles are drawn at
/// `scale` (#38924): `scale`, but 1 where the larger reach would take a press from the handle that
/// is under the pointer. That is one whose usual reach holds the pointer, or one nearer to it whose
/// own larger reach holds it. With no pointer in the view yet (a finger's first touch), it is 1 beside any other handle.
pub(crate) fn reach_scale(ctx: &Context, id: Id, usual: Reach, scale: f32) -> f32 {
    let others: Vec<Known> = with_reaches(ctx, |r| {
        r.note(Known { id, usual, grows: true }, true);
        if scale > 1.0 { r.last.iter().filter(|k| k.id != id).copied().collect() } else { Vec::new() }
    });
    if ctx.is_being_dragged(id) {
        return scale;
    }
    let taken = match ctx.input(|i| i.pointer.hover_pos()) {
        Some(p) if usual.contains(p) => false,
        Some(p) => others.iter().any(|o| o.usual.contains(p) || (o.grows && o.usual.grown(scale).contains(p) && o.usual.away(p) < usual.away(p))),
        None => {
            let own = usual.grown(scale).bounds();
            others.iter().any(|o| if o.grows { o.usual.grown(scale) } else { o.usual }.bounds().intersects(own))
        }
    };
    if taken { 1.0 } else { scale }
}

/// `r` with any drag by a button other than the primary one taken out: such a drag never starts,
/// moves or ends it. The primary button is the left mouse button, a pen's tip and a finger; the
/// right and middle buttons, a pen's barrel button, macOS's two-finger or Control click (which
/// arrive as the right button) never move a handle. Their clicks and drags go on as they would
/// off it: the right click to the view's context menu, the right and middle drags to the camera.
///
/// egui gives a drag to the widget under the press whichever button made it, so the button is
/// read where the drag starts and kept until it ends: pressing the left button during a right
/// drag does not take the handle over halfway, and a left drag that ends without a release (the
/// window lost focus) still ends.
pub fn primary_only(mut r: Response) -> Response {
    let other = other_button_key(r.id);
    if r.drag_started() {
        // The press is this frame for a widget that only drags; a click-and-drag one starts once
        // the pointer has moved, with the button still down.
        let primary = r.ctx.input(|i| {
            let p = &i.pointer;
            p.button_pressed(egui::PointerButton::Primary) || (!p.any_pressed() && p.button_down(egui::PointerButton::Primary))
        });
        r.ctx.data_mut(|d| {
            if primary {
                d.remove::<bool>(other);
            } else {
                d.insert_temp(other, true);
            }
        });
    }
    let by_other = r.ctx.data(|d| d.get_temp::<bool>(other)).unwrap_or(false);
    // egui's own drag, not this response's flags: a response passed through here twice has its
    // flags taken out already, and must keep the mark for the frames to come.
    if !r.ctx.is_being_dragged(r.id) {
        r.ctx.data_mut(|d| d.remove::<bool>(other));
    }
    if by_other {
        r.flags.remove(egui::response::Flags::DRAG_STARTED | egui::response::Flags::DRAGGED | egui::response::Flags::DRAG_STOPPED);
    }
    r
}

/// Whether the primary button is dragging the handle `id` (one made by [`handle`]): egui's
/// `is_being_dragged` without the drags [`primary_only`] takes out.
pub fn primary_dragging(ctx: &Context, id: Id) -> bool {
    ctx.is_being_dragged(id) && !ctx.data(|d| d.get_temp::<bool>(other_button_key(id))).unwrap_or(false)
}

/// Where [`primary_only`] marks a handle a button other than the primary one is dragging.
fn other_button_key(id: Id) -> Id {
    id.with("sc_drag_by_other_button")
}

/// An offset that slides to `target` over `s` seconds instead of jumping there; the first call
/// lands at once.
pub fn slide(ctx: &Context, id: Id, target: Vec2, s: f32) -> Vec2 {
    Vec2::new(ctx.animate_value_with_time(id.with("x"), target.x, s), ctx.animate_value_with_time(id.with("y"), target.y, s))
}
