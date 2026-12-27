//! The History strip: a row of step
//! chips with the history marker between them. The app describes each step as plain data
//! ([`Step`]) in the order the bar shows them, draws chips of its own between them through
//! [`Strip::chip`] and [`Strip::inline`] (its [`Contents`]), and runs the [`Action`]s the bar
//! returns. The bar keeps only which chip, or the marker, is being dragged, and reads nothing of
//! the app. Its marker and chips publish their places to the widget registry under the
//! names the app gives ([`Handles`]).
//!
//! Slots count the steps the bar shows: slot `k` is the gap before the `k`-th of them, slot
//! `steps` the end. The marker sits in one; a drop lands in one, on one side of the marker.

use crate::{BackingTooltipExt as _, HistoryChip, HistoryStyle};
use egui::{Painter, Pos2, Rect, Sense, UiBuilder, pos2, vec2};
use solidcraft_theme::{TabAccent, Tokens};

/// Where a chip starts below the bar's top, and its side.
const CHIP_TOP: f32 = 6.0;
const CHIP_SIZE: f32 = 28.0;

/// Where the bar publishes its parts in the widget registry.
#[derive(Clone, Copy, Debug)]
pub struct Handles<'a> {
    pub marker: &'a str,
    /// Each step's chip, as this followed by the step's label.
    pub step: &'a str,
}

/// The bar as the app describes it this frame.
#[derive(Clone, Copy, Debug)]
pub struct Bar<'a> {
    /// The marker's hover text.
    pub marker_tip: &'a str,
    pub accent: TabAccent,
    /// A dragged chip's colour and its drop bar's.
    pub drag_accent: TabAccent,
    /// The marker's slot.
    pub marker: usize,
    /// How many steps the bar shows.
    pub steps: usize,
    /// The floating card, which also dots the last step before the marker.
    pub floating: bool,
    /// Steps can be dragged to a new place ([`Action::Reorder`]). Off for a history whose steps
    /// have no order to change: a step then senses clicks only, with no drag and no drop.
    pub reorder: bool,
    pub handles: Handles<'a>,
}

/// One step's chip.
pub struct Step<'a> {
    pub id: u64,
    /// Its slot: its place among the steps the bar shows.
    pub slot: usize,
    pub label: &'a str,
    /// A kit icon name.
    pub icon: &'a str,
    /// The icon's accent, an icon palette name (`None`: the artwork's own colours).
    pub icon_accent: Option<&'a str>,
    pub state: StepState,
    pub error: bool,
    pub warning: bool,
    /// Draw the icon in this one colour instead of its artwork.
    pub ink: Option<egui::Color32>,
    /// The hover text, written only while it shows: its name and type, its error and warning,
    /// then the rest (#8834).
    pub tip: &'a dyn Fn() -> crate::StatusTip,
    /// Its handle's name ([`Handles::step`] followed by the label) when the app keeps it ready,
    /// so a long bar publishes its steps without building their names every frame; `None` builds it.
    pub handle: Option<&'a std::sync::Arc<str>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepState {
    pub selected: bool,
    /// Open for editing in its window: drawn stronger than a selected step.
    pub editing: bool,
    /// The last one open for editing, closed now: a finer accent edge.
    pub recent: bool,
    /// Lit as though hovered (it made what is under the pointer elsewhere).
    pub highlighted: bool,
    /// After the marker: drawn faded.
    pub rolled_back: bool,
    pub suppressed: bool,
    /// The last step before the marker (dotted on the floating card).
    pub last_done: bool,
}

/// What the user chose on the bar this frame, in the order it happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// The marker moved to a slot: each new slot it is dragged over, so the model follows the
    /// pointer as the 2D timeline's does (#24323), and where it is dropped unless that slot was
    /// the last one sent. `before` distinguishes either side of its current slot.
    Seek { slot: usize, before: bool },
    /// A click on a step, with the modifiers held.
    Select { step: u64, modifiers: egui::Modifiers },
    /// A double click on a step.
    Edit(u64),
    /// A step's menu, opened at `at`; the app shows its own items in its own menu. A host
    /// without a menu system can draw its items with `crate::Menu` at `at`.
    Menu { step: u64, at: Pos2 },
    /// A step dropped in `slot`; `before` as for [`Action::Seek`].
    Reorder { step: u64, slot: usize, before: bool },
    /// A chip of the app's own ([`Strip::movable`]) dropped in `slot`; `before` as for
    /// [`Action::Seek`].
    MoveChip { chip: egui::Id, slot: usize, before: bool },
    /// A step or a chip dropped on the app's chip `into`, which takes it.
    PutInto { item: Item, into: egui::Id },
}

/// What a drag on the bar carries: a step, or a chip of the app's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Step(u64),
    Chip(egui::Id),
}

/// What the app draws in the strip.
pub trait Contents {
    /// Lays out the strip's entries in order: steps, the app's own chips and trays.
    fn entries(&mut self, strip: &mut Strip<'_, '_>);

    /// Draws what follows the steps and the marker at the end, from `end`; returns where it ends.
    fn trailing(&mut self, _ui: &mut egui::Ui, _painter: &Painter, end: f32, _bar: Rect) -> f32 {
        end
    }
}

/// The strip drawn: what was chosen, and the step under the pointer.
#[derive(Debug, Default)]
pub struct StripOut {
    pub actions: Vec<Action>,
    pub hovered: Option<u64>,
}

/// An open chip of the app's own: its first slot is both before its tray and after the chip,
/// inside it, so it is a drop's place at either. (The slot's marker position, before the tray,
/// is in `Strip::xs`.)
#[derive(Clone, Copy, Debug, PartialEq)]
struct Head {
    slot: usize,
    /// The chip's left and right edges.
    chip: (f32, f32),
    /// Where the drop bar goes inside it: the centre of the gap after the chip, before what it
    /// holds (a nested open chip's tray, or a step).
    inside: f32,
}

/// An open chip's tray end: its last slot is both inside the tray, right of what it holds, and
/// after the tray, so it is a drop's place at either (#24332).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tail {
    slot: usize,
    /// Where the drop bar goes inside it: the gap after the tray's last chip.
    inside: f32,
    /// The tray's right edge: a drop at its last slot left of it is inside.
    right: f32,
}

#[derive(Clone, Debug, PartialEq)]
enum Drag {
    Marker,
    Item(Item),
}

/// A chip of the app's own that can be dragged, and whether it takes what is dropped on it.
#[derive(Clone, Copy, Debug)]
struct Movable {
    chip: egui::Id,
    rect: Rect,
    takes: bool,
}

/// How much of a chip's left end still means the place before it, on a chip that takes drops.
const BEFORE_CHIP: f32 = 6.0;

/// The chip a drag of `drag` at screen x lands on: the dragged one itself (nothing moves), or one
/// that takes it.
fn chip_at(movable: &[Movable], drag: &Drag, x: f32) -> Option<Movable> {
    let Drag::Item(item) = drag else { return None };
    movable
        .iter()
        .find(|m| {
            let own = *item == Item::Chip(m.chip);
            let left = if own { m.rect.left() } else { m.rect.left() + BEFORE_CHIP };
            (own || m.takes) && (left..=m.rect.right()).contains(&x)
        })
        .copied()
}

#[cfg(test)]
thread_local! {
    /// How many times steps out of view read the focus and the open popups.
    static QUIET_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The strip being laid out, left to right.
pub struct Strip<'u, 'b> {
    ui: &'u mut egui::Ui,
    painter: Painter,
    bar: Bar<'b>,
    /// The whole bar's rect: chips sit at its top.
    rect: Rect,
    x: f32,
    /// Each slot's marker centre (a folded chip repeats its first slot for the steps it holds).
    xs: Vec<f32>,
    /// Drops on a folded chip land before the run it holds.
    folded: Vec<(Rect, usize)>,
    /// The last slot's marker position; open groups share their first step's slot.
    slot_space: Option<(usize, Rect)>,
    marker_rect: Option<Rect>,
    /// Each open chip holding steps: their first slot, its chip, and the place after it.
    heads: Vec<Head>,
    /// Each open chip's tray end, innermost first where several end together.
    tails: Vec<Tail>,
    /// Each open tray: where it starts, its place under the chips, its depth, and the slot after
    /// the steps it holds (none when it holds none).
    trays: Vec<(f32, egui::layers::ShapeIdx, usize, Option<usize>)>,
    /// The app's chips that can be dragged.
    movable: Vec<Movable>,
    drag: Option<Drag>,
    hovered: Option<u64>,
    edit: Option<u64>,
    actions: Vec<Action>,
    /// The focused widget and whether a popup is open, as last read for steps out of view: a run
    /// of them reads both once, not twice per step. Forgotten by whatever adds or interacts with a
    /// widget (a step in view, the app's chips, its `ui`), which can move the focus or open one.
    quiet: Option<(Option<egui::Id>, bool)>,
}

/// Draws the steps in `rect`, scrolled sideways (`scroll` keeps its own scroll offset), the bar's
/// rect being `bar_rect`; the drop of a dragged chip is returned when it is released, a dragged
/// marker's slot each time it changes and on release.
pub fn strip(
    ui: &mut egui::Ui,
    bar: &Bar,
    bar_rect: Rect,
    rect: Rect,
    scroll: impl std::hash::Hash + std::fmt::Debug,
    contents: &mut dyn Contents,
) -> StripOut {
    let mut out = StripOut::default();
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        // A plain mouse wheel scrolls the strip sideways too (#3356).
        ui.style_mut().always_scroll_the_only_direction = true;
        // egui senses a floating bar over its whole `bar_width`, also while it is drawn thin. It
        // gets everything under the chips: the six points left in a 40-point bar, the 2D
        // timeline's scrollbar height, and one point of the host's two-point inset.
        let t = Tokens::get();
        let reach = t.space_2 / 2.0;
        let mut clip = ui.clip_rect();
        // The host clips inside its rounded corners, a little short of that point.
        clip.max.y = clip.max.y.max(rect.bottom() + reach).min(clip.max.y + t.space_4);
        ui.set_clip_rect(clip);
        let scroll_style = &mut ui.spacing_mut().scroll;
        scroll_style.bar_width = t.space_6 + reach;
        scroll_style.bar_outer_margin = -reach;
        scroll_style.dormant_handle_opacity = scroll_style.dormant_handle_opacity.max(0.35);
        let area = egui::ScrollArea::horizontal().id_salt(scroll).auto_shrink([false, false]);
        area.show(ui, |ui| out = lay_out(ui, *bar, bar_rect, contents));
    });
    out
}

fn lay_out(ui: &mut egui::Ui, bar: Bar, rect: Rect, contents: &mut dyn Contents) -> StripOut {
    let t = Tokens::get();
    let drag_id = ui.scope_id().with("tl_drag");
    let drag: Option<Drag> = ui.data(|d| d.get_temp(drag_id));
    // The slot this marker drag last sent, so a slow rebuild (the marker not there yet) is not
    // asked for again every frame, nor again on release.
    let sought_id = ui.scope_id().with("tl_sought");
    let mut sought: Option<usize> = drag.as_ref().and_then(|_| ui.data(|d| d.get_temp(sought_id)));
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let x = ui.max_rect().left();
    let origin = x;
    let painter = ui.painter().clone();
    let mut strip = Strip {
        ui,
        painter,
        bar,
        rect,
        // A single leading gutter keeps the first marker visible without widening each step.
        x: x + if bar.steps > 0 { t.space_16 } else { 0.0 },
        xs: Vec::with_capacity(bar.steps),
        folded: Vec::new(),
        slot_space: None,
        marker_rect: None,
        heads: Vec::new(),
        tails: Vec::new(),
        trays: Vec::new(),
        movable: Vec::new(),
        drag,
        hovered: None,
        edit: None,
        actions: Vec::new(),
        quiet: None,
    };
    contents.entries(&mut strip);
    // Keep room at the end even when the marker is elsewhere, so scrolling stays put.
    let end_marker = strip.slot_here(bar.steps);
    strip.x += t.space_16;
    if bar.marker >= bar.steps && strip.marker_rect.is_none() {
        strip.marker_rect = Some(end_marker);
    }
    let Strip { ui, painter: p, x: end, xs, folded, heads, tails, movable, marker_rect, mut drag, hovered, edit, mut actions, .. } = strip;
    let marker = bar.marker;
    let drop_end = end_marker.center().x;
    // Between chips, only the four-point gap grabs the marker. The painted circle may
    // overlap their corners, but clicking or dragging a chip still belongs to that chip.
    // The end gutters have room for the original wider target.
    let grab = marker_rect.map(|mr| {
        if mr.left() == origin || mr == end_marker {
            mr.expand2(vec2(3.0, 0.0))
        } else {
            Rect::from_center_size(mr.center(), vec2(t.space_4, mr.height()))
        }
    });
    if let (Some(mr), Some(grab)) = (marker_rect, grab) {
        solidcraft_ui_registry::publish_rect(bar.handles.marker, mr);
        let resp = ui.interact(grab, ui.scope_id().with("tl_marker"), Sense::drag());
        if resp.drag_started() {
            drag = Some(Drag::Marker);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        crate::history_marker(&p, mr, false, bar.accent);
        resp.backing_on_hover_text(bar.marker_tip);
    }
    let content_end = contents.trailing(ui, &p, end, rect).max(end);
    // The scroll range follows the drawn content (the chips don't take layout space themselves).
    ui.allocate_exact_size(vec2((content_end - origin).max(0.0), rect.height()), Sense::hover());
    // Drag feedback, and the drop. The marker moves left and right, so it keeps its arrows;
    // dragged steps show the closed hand.
    if let Some(active) = &drag {
        ui.ctx().set_cursor_icon(if matches!(active, Drag::Marker) { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::Grabbing });
    }
    // A drag held near an end of the strip scrolls it that way, faster the nearer the end
    // (#28536).
    if drag.is_some()
        && let Some(pp) = pointer
        && rect.y_range().contains(pp.y)
    {
        crate::held_drag_scroll(ui, pp, false);
    }
    // At the marker's slot, which side of the marker the pointer is on: before it, a dropped
    // step stays in the model; after it, the step is rolled back.
    let before_marker = |slot: usize, x: f32| slot < marker || (slot == marker && marker_rect.is_none_or(|mr| x < mr.center().x));
    // On a chip that takes the dragged one, the chip is outlined instead of a place beside it.
    let onto = drag.as_ref().zip(pointer).and_then(|(dg, pp)| chip_at(&movable, dg, pp.x));
    if let Some(chip) = onto.filter(|m| m.takes && drag != Some(Drag::Item(Item::Chip(m.chip)))) {
        p.rect_stroke(chip.rect, t.control_radius, egui::Stroke::new(t.space_2, bar.drag_accent.color), egui::StrokeKind::Inside);
    }
    // The marker dropped where it already is needs no bar: the marker shows the spot.
    if let (Some(dg), Some(pp)) = (drag.as_ref(), pointer)
        && onto.is_none()
        && let (local, stop) = slot_at(&xs, &folded, &heads, &tails, drop_end, pp.x)
        && !(matches!(dg, Drag::Marker) && local == marker)
    {
        let sx = bar_x(local, stop, pp.x, marker_rect.filter(|_| local == marker), &heads, &tails);
        // Kept inside the strip so the slot before the first step stays visible.
        let sx = sx.max(origin + t.space_2);
        crate::history_drop_bar(
            &p,
            Rect::from_min_max(pos2(sx, rect.top() + 3.0), pos2(sx, rect.bottom() - 3.0)),
            false,
            if matches!(dg, Drag::Marker) { bar.accent.color } else { bar.drag_accent.color },
        );
        // The model follows the dragged marker, one roll per slot it crosses (#24323).
        if matches!(dg, Drag::Marker) && sought != Some(local) && !ui.input(|i| i.pointer.any_released()) {
            actions.push(Action::Seek { slot: local, before: before_marker(local, pp.x) });
            sought = Some(local);
        }
    }
    let released = ui.input(|i| i.pointer.any_released());
    // (Taking the drag ends it even when the pointer has left the window.)
    if released
        && let Some(dg) = drag.take()
        && let Some(pp) = pointer
    {
        let (slot, _) = slot_at(&xs, &folded, &heads, &tails, drop_end, pp.x);
        let before = before_marker(slot, pp.x);
        match dg {
            Drag::Marker if sought == Some(slot) => {}
            Drag::Marker => actions.push(Action::Seek { slot, before }),
            Drag::Item(item) => match (onto, item) {
                (Some(on), item) if on.takes && item != Item::Chip(on.chip) => actions.push(Action::PutInto { item, into: on.chip }),
                // Let go on itself, a chip stays where it is.
                (Some(_), _) => {}
                (None, Item::Step(step)) => actions.push(Action::Reorder { step, slot, before }),
                (None, Item::Chip(chip)) => actions.push(Action::MoveChip { chip, slot, before }),
            },
        }
    }
    ui.data_mut(|d| match drag {
        Some(dg) => {
            d.insert_temp(drag_id, dg);
            match sought {
                Some(slot) => {
                    d.insert_temp(sought_id, slot);
                }
                None => d.remove::<usize>(sought_id),
            }
        }
        None => {
            d.remove::<Drag>(drag_id);
            d.remove::<usize>(sought_id);
        }
    });
    actions.extend(edit.map(Action::Edit));
    StripOut { actions, hovered }
}

/// The marker's rect at `x` in the bar `rect`.
fn marker_at(rect: Rect, x: f32) -> Rect {
    let t = Tokens::get();
    Rect::from_min_size(pos2(x, rect.top() + 5.0), vec2(t.space_12, rect.height() - 10.0))
}

/// Where the drop bar for `slot`, whose place is `stop`, goes with the pointer at `x`: centred in
/// the gap between two chips, or beside `marker`, the marker's rect when it is at that slot. On or
/// past an open chip whose first slot it is, the drop is inside the chip's tray, after the marker
/// before it, so the bar shows it there; so is one in a tray whose last slot it is (#24332).
fn bar_x(slot: usize, stop: f32, x: f32, marker: Option<Rect>, heads: &[Head], tails: &[Tail]) -> f32 {
    let inside = heads.iter().any(|h| h.slot == slot && h.chip.0 <= x) || tails.iter().any(|t| t.slot == slot && x <= t.right);
    match marker {
        Some(mr) if !inside => {
            if x < mr.center().x {
                mr.left() - 2.0
            } else {
                mr.right() + 2.0
            }
        }
        _ => stop,
    }
}

/// Slot index (0..=n) nearest to screen x, using the positions where the marker is drawn, and
/// where its drop bar goes. A drop on a folded chip lands before it. An open chip's first slot is
/// both before its tray (where its marker is drawn) and after the chip; on the chip itself it is
/// after it, inside it (an app may take that as a drop into what the chip holds, #18471). Its tray's
/// last slot is both after the tray and inside it, right of what it holds: left of the tray's
/// right edge, the drop is inside the innermost tray there (an app may take that as a drop at the
/// end of what the chip holds, #24332).
fn slot_at(xs: &[f32], folded: &[(Rect, usize)], heads: &[Head], tails: &[Tail], end: f32, x: f32) -> (usize, f32) {
    if let Some((_, slot)) = folded.iter().find(|(rect, _)| (rect.left()..=rect.right()).contains(&x)) {
        return (*slot, xs.get(*slot).copied().unwrap_or(end));
    }
    if let Some(head) = heads.iter().find(|h| h.chip.0 <= x && x <= h.chip.1) {
        return (head.slot, head.inside);
    }
    // In a tray's right edge, past its last chip: inside the innermost tray there.
    if let Some(tail) = tails.iter().filter(|t| t.inside <= x && x <= t.right).min_by(|a, b| a.right.total_cmp(&b.right)) {
        return (tail.slot, tail.inside);
    }
    // A tray's own stop for its last slot counts only left of its right edge; right of it, the
    // slot is after the tray.
    let inner = tails.iter().filter(|t| x <= t.right).map(|t| (t.slot, t.inside));
    let stops = xs.iter().copied().chain(std::iter::once(end)).enumerate().chain(heads.iter().map(|h| (h.slot, h.inside))).chain(inner);
    let mut best = (0usize, end, f32::INFINITY);
    for (i, sx) in stops {
        let d = (sx - x).abs();
        if d < best.2 {
            best = (i, sx, d);
        }
    }
    (best.0, best.1)
}

impl Strip<'_, '_> {
    /// The strip's ui, for what the app draws itself.
    pub fn ui(&mut self) -> &mut egui::Ui {
        self.quiet = None;
        self.ui
    }

    pub fn painter(&self) -> &Painter {
        &self.painter
    }

    /// The whole bar's rect.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Places the marker over the existing gap, without moving the following chip. A group
    /// and its first step share a position, keeping the marker before the group.
    fn slot_here(&mut self, slot: usize) -> Rect {
        if let Some((previous, rect)) = self.slot_space
            && previous == slot
        {
            return rect;
        }
        let t = Tokens::get();
        let x = if slot >= self.bar.steps {
            self.x
        } else if self.x == self.ui.max_rect().left() + t.space_16 {
            self.x - t.space_16
        } else {
            // The 12-point paint rect is centred in the four-point gap before the chip.
            self.x - t.space_2 - t.space_12 / 2.0
        };
        let rect = marker_at(self.rect, x);
        self.slot_space = Some((slot, rect));
        rect
    }

    /// Draws a step's chip and returns its rect. A chip scrolled out of the strip is neither
    /// drawn nor interactive; its slot still places the marker and drops. One being dragged or
    /// focused, or under an open menu, stays alive until that ends.
    pub fn step(&mut self, step: &Step) -> Rect {
        let space = self.slot_here(step.slot);
        if step.slot == self.bar.marker && self.marker_rect.is_none() {
            self.marker_rect = Some(space);
        }
        self.xs.push(space.center().x);
        let br = Rect::from_min_size(pos2(self.x, self.rect.top() + CHIP_TOP), vec2(CHIP_SIZE, CHIP_SIZE));
        self.x += 32.0;
        match step.handle {
            Some(name) => solidcraft_ui_registry::publish_shared_handle(name, br.center()),
            None => solidcraft_ui_registry::publish_handle(&format!("{}{}", self.bar.handles.step, step.label), br.center()),
        }
        let dragged = self.drag == Some(Drag::Item(Item::Step(step.id)));
        // Out of view and not dragged, the chip is left out unless it has the focus or a popup is
        // open; its id is worked out only to compare with a focused one.
        if !self.ui.clip_rect().intersects(br) && !dragged {
            let ui = &*self.ui;
            let (focused, popup) = *self.quiet.get_or_insert_with(|| {
                #[cfg(test)]
                QUIET_READS.with(|reads| reads.set(reads.get() + 1));
                // Shared command menus own their rows independently of the source chip.
                (ui.memory(|m| m.focused()), egui::Popup::is_any_open(ui.ctx()))
            });
            if !popup && focused.is_none_or(|focused| focused != ui.scope_id().with(("feat", step.id))) {
                return br;
            }
        }
        self.quiet = None;
        let ui = &mut *self.ui;
        let chip_id = ui.scope_id().with(("feat", step.id));
        let sense = if self.bar.reorder { Sense::click_and_drag() } else { Sense::click() };
        let resp = ui.interact(br, chip_id, sense);
        if resp.hovered() {
            self.hovered = Some(step.id);
        }
        HistoryChip {
            icon: step.icon,
            name: step.label,
            icon_accent: step.icon_accent,
            selected: step.state.selected,
            editing: step.state.editing,
            recent: step.state.recent,
            hovered: resp.hovered() || step.state.highlighted,
            dim: step.state.rolled_back,
            suppressed: step.state.suppressed,
            error: step.error,
            warning: step.warning,
            reference: false,
            ink: step.ink,
            accent: if dragged { self.bar.drag_accent } else { self.bar.accent },
        }
        .paint(&self.painter, br, HistoryStyle::Bottom);
        if self.bar.floating && step.state.last_done {
            let t = Tokens::get();
            self.painter.circle_filled(pos2(br.center().x, br.bottom() + t.space_3), t.space_2, self.bar.accent.color);
        }
        if self.bar.reorder && resp.drag_started() {
            self.drag = Some(Drag::Item(Item::Step(step.id)));
        }
        let resp = resp.backing_on_hover_ui(|ui| (step.tip)().show(ui));
        if resp.clicked() {
            self.actions.push(Action::Select { step: step.id, modifiers: ui.input(|i| i.modifiers) });
        }
        if resp.double_clicked() {
            self.edit = Some(step.id);
        }
        if resp.secondary_clicked() {
            self.actions.push(Action::Menu { step: step.id, at: resp.interact_pointer_pos().unwrap_or(br.center()) });
        }
        br
    }

    /// A chip of the app's own for the steps in slots `start..end` (a folded run or folder), drawn
    /// by `draw` with its top left at the given point, returning its width. The marker goes before
    /// it at its first slot, and after it inside a folded one; a drop on a folded chip lands
    /// before it. An `open` one starts a tray `depth` deep, ended by [`Strip::end_tray`]; a drop
    /// left of it lands before the tray, and one on it or after it at its first slot, inside.
    /// Returns its rect.
    pub fn chip(&mut self, start: usize, end: usize, open: bool, depth: usize, draw: impl FnOnce(&mut egui::Ui, &Painter, Pos2) -> f32) -> Rect {
        self.quiet = None;
        let marker = self.bar.marker;
        if start < end {
            let space = self.slot_here(start);
            if start == marker && self.marker_rect.is_none() {
                self.marker_rect = Some(space);
            }
            if !open {
                self.xs.extend(std::iter::repeat_n(space.center().x, end.saturating_sub(start)));
            }
        }
        if open {
            self.trays.push((self.x, self.painter.add(egui::Shape::Noop), depth, (start < end).then_some(end)));
            self.x += crate::HISTORY_TRAY_PAD;
        }
        let at = pos2(self.x, self.rect.top() + 6.0);
        let width = draw(self.ui, &self.painter, at);
        if open && start < end {
            // The centre of the gap after the chip, where its first step's marker would be.
            self.heads.push(Head { slot: start, chip: (at.x, at.x + width), inside: at.x + width + 2.0 });
        }
        self.x += width + 4.0;
        if !open && start < end {
            let after = self.slot_here(end);
            if start < marker && marker < end && self.marker_rect.is_none() {
                self.marker_rect = Some(after);
            }
        } else if start == end {
            // An empty chip separates the folded group's end from the next real step.
            self.slot_space = None;
        }
        let rect = Rect::from_min_size(at, vec2(width, 28.0));
        if !open && start < end {
            self.folded.push((rect, start));
        }
        rect
    }

    /// The chip of the app's own being dragged.
    pub fn dragged_chip(&self) -> Option<egui::Id> {
        match self.drag {
            Some(Drag::Item(Item::Chip(chip))) => Some(chip),
            _ => None,
        }
    }

    /// Lets the app's chip just drawn at `rect` be dragged as steps are: `grabbed` when a drag of
    /// it starts now. With `takes`, a step or chip dropped on it goes into it
    /// ([`Action::PutInto`]) unless dropped on its left end, which stays the place before it.
    pub fn movable(&mut self, chip: egui::Id, rect: Rect, grabbed: bool, takes: bool) {
        if self.bar.reorder {
            self.movable.push(Movable { chip, rect, takes });
            if grabbed {
                self.drag = Some(Drag::Item(Item::Chip(chip)));
            }
        }
    }

    /// Ends the innermost open tray here, returning its right edge: a drop at its last slot left
    /// of that is inside it (#24332).
    pub fn end_tray(&mut self) -> Option<f32> {
        let (left, tray, depth, end) = self.trays.pop()?;
        // The gap after the tray's last chip, where its last step's marker would be.
        let inside = self.x - 2.0;
        let right = self.x - 4.0 + crate::HISTORY_TRAY_PAD;
        self.painter.set(tray, crate::history_tray(left, right, self.rect.top() + 6.0, depth, self.bar.accent));
        self.x = right + 4.0;
        if let Some(slot) = end {
            self.tails.push(Tail { slot, inside, right });
        }
        Some(right)
    }

    /// Something of the app's own that takes no slot, drawn by `draw` from x in the bar's rect,
    /// returning where it ends.
    pub fn inline(&mut self, draw: impl FnOnce(&mut egui::Ui, &Painter, f32, Rect) -> f32) {
        self.quiet = None;
        let end = draw(self.ui, &self.painter, self.x, self.rect);
        if end != self.x {
            self.slot_space = None;
        }
        self.x = end;
    }
}

#[cfg(test)]
#[path = "history_bar_tests.rs"]
mod tests;
