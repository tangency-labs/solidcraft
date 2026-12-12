//! A card the user resizes by its edges, as the Parameters and Configurations cards are: the free
//! side edge sets its width, the bottom edge its body height, the corner both, and a double-click
//! on an edge returns that size to automatic. The chosen sizes are kept in egui's persisted memory,
//! so the card opens at them next time.

/// One resizable card: where its chosen width and body height are kept, and the prefix of the
/// names its edges publish (`<handle>:resize:side`, `:bottom`, `:corner`).
pub(crate) struct CardSize {
    pub width: &'static str,
    pub height: &'static str,
    pub handle: &'static str,
}

impl CardSize {
    /// The outer width the user dragged the card to; `None` while it is automatic.
    pub fn width(&self, ctx: &egui::Context) -> Option<f32> {
        ctx.data_mut(|m| m.get_persisted(egui::Id::unique(self.width))).filter(|w: &f32| w.is_finite())
    }

    /// The body height the user dragged the card to; `None` while it is automatic.
    pub fn height(&self, ctx: &egui::Context) -> Option<f32> {
        ctx.data_mut(|m| m.get_persisted(egui::Id::unique(self.height))).filter(|h: &f32| h.is_finite())
    }

    /// The card's resize edges, read inside its window after the body is drawn.
    pub fn edges(&self, ui: &mut egui::Ui, side: crate::frame::Side, scrollbar: Option<egui::Rect>) -> Resize {
        edges(ui, self.handle, side, scrollbar)
    }

    /// Keep what the edges asked for: `width` is the width the card's panel was given on this
    /// frame and `body` its body height as shown; both stay within `viewport`.
    ///
    /// A drag sets the sizes the card had when the drag started plus the pointer's whole movement
    /// since the press, so the edge stays under the pointer at any speed. Adding each frame's
    /// movement to the card as drawn lost the card's frame margin (it is drawn that much narrower
    /// than the width its panel is given) and egui's drag threshold, so a slow drag outwards made
    /// the card narrower (#23917).
    pub fn apply(&self, ctx: &egui::Context, resize: Resize, width: f32, body: Option<f32>, viewport: egui::Rect) {
        let (width_id, height_id) = (egui::Id::unique(self.width), egui::Id::unique(self.height));
        let start_id = egui::Id::unique(self.handle).with("card_resize_start");
        match resize {
            // The sizes a drag started from are kept only while it lasts.
            Resize::None => ctx.data_mut(|m| m.remove::<(f32, Option<f32>)>(start_id)),
            Resize::Reset(axes) => ctx.data_mut(|m| {
                if axes.width {
                    m.remove::<f32>(width_id);
                }
                if axes.height {
                    m.remove::<f32>(height_id);
                }
            }),
            Resize::Drag { axes, started, moved: delta } => {
                let t = solidcraft_theme::Tokens::get();
                if started {
                    ctx.data_mut(|m| m.insert_temp(start_id, (width, body)));
                }
                let (width, body) = ctx.data(|m| m.get_temp::<(f32, Option<f32>)>(start_id)).unwrap_or((width, body));
                if axes.width {
                    let w = (width + delta.x).clamp(crate::frame::DIALOG_MIN_W, viewport.width().max(crate::frame::DIALOG_MIN_W));
                    if w.is_finite() {
                        ctx.data_mut(|m| m.insert_persisted(width_id, w));
                    }
                }
                if axes.height
                    && let Some(body) = body
                {
                    let h = (body + delta.y).clamp(t.control_height * 2.0, viewport.height().max(t.control_height * 2.0));
                    if h.is_finite() {
                        ctx.data_mut(|m| m.insert_persisted(height_id, h));
                    }
                }
            }
        }
    }
}

/// Which of the card's two sizes a resize edge changes: the side edge its width, the bottom edge
/// its body height, the corner both. The other axis keeps its automatic size.
#[derive(Clone, Copy)]
pub(crate) struct Axes {
    width: bool,
    height: bool,
}

/// What the card's resize edges asked for this frame.
pub(crate) enum Resize {
    None,
    /// A drag on these axes has moved the pointer this far since the press: x widens the card,
    /// y lengthens its body. `started` is set on the drag's first frame.
    Drag {
        axes: Axes,
        started: bool,
        moved: egui::Vec2,
    },
    /// A double-click on an edge returns these axes to their automatic size.
    Reset(Axes),
}

/// Drag areas on the card's free side edge (the one away from its dock side), its bottom edge
/// and the corner between them. The header stays the title drag area. When the free edge is the
/// right one and the body scrolls, `scrollbar` is the body viewport whose right edge carries the
/// scrollbar: the side grip skips that span so scrollbar drags still scroll (#13422 review).
fn edges(ui: &mut egui::Ui, handle: &str, side: crate::frame::Side, scrollbar: Option<egui::Rect>) -> Resize {
    let t = solidcraft_theme::Tokens::get();
    let card = ui.min_rect();
    let grip = t.space_6;
    if !card.is_finite() || card.width() < grip * 4.0 || card.height() < t.form_header_height + grip * 2.0 {
        return Resize::None;
    }
    // A card docked right is held by its right edge, so it grows from its left edge.
    let free_left = side == crate::frame::Side::Right;
    let x_edge = if free_left { card.left()..=card.left() + grip } else { card.right() - grip..=card.right() };
    let corner_x = if free_left { card.left()..=card.left() + grip * 2.0 } else { card.right() - grip * 2.0..=card.right() };
    // The scrollbar sits on the body's right edge, so only a right-hand grip can cover it.
    let side_top = match scrollbar {
        Some(body) if !free_left && body.is_finite() => body.bottom().max(card.top() + t.form_header_height),
        _ => card.top() + t.form_header_height,
    };
    let mut edges = vec![(
        "bottom",
        egui::Rect::from_x_y_ranges(card.left() + grip * 2.0..=card.right() - grip * 2.0, card.bottom() - grip..=card.bottom()),
        egui::CursorIcon::ResizeVertical,
        Axes { width: false, height: true },
    )];
    if side_top < card.bottom() - grip * 2.0 {
        edges.push((
            "side",
            egui::Rect::from_x_y_ranges(x_edge, side_top..=card.bottom() - grip * 2.0),
            egui::CursorIcon::ResizeHorizontal,
            Axes { width: true, height: false },
        ));
    }
    edges.push((
        "corner",
        egui::Rect::from_x_y_ranges(corner_x, card.bottom() - grip * 2.0..=card.bottom()),
        if free_left { egui::CursorIcon::ResizeNeSw } else { egui::CursorIcon::ResizeNwSe },
        Axes { width: true, height: true },
    ));
    let mut out = Resize::None;
    for (name, rect, cursor, axes) in edges {
        let response = ui.interact(rect, ui.make_persistent_id((handle, "card_resize", name)), egui::Sense::click_and_drag()).on_hover_cursor(cursor);
        crate::scenario::publish_target(&format!("{handle}:resize:{name}"), rect);
        if response.dragged() {
            ui.ctx().set_cursor_icon(cursor);
        }
        if response.double_clicked() {
            out = Resize::Reset(axes);
        } else if response.dragged()
            && let (Some(at), Some(origin)) = (response.interact_pointer_pos(), ui.input(|i| i.pointer.press_origin()))
        {
            let delta = at - origin;
            let delta =
                egui::vec2(if axes.width { if free_left { -delta.x } else { delta.x } } else { 0.0 }, if axes.height { delta.y } else { 0.0 });
            if delta.is_finite() {
                out = Resize::Drag { axes, started: response.drag_started(), moved: delta };
            }
        }
    }
    out
}

/// A drag on a free window's outer edge ([`CardSize::border`]): the sides it moves (`x`: -1 the
/// left edge, 1 the right, 0 neither; `y` the same for the top and bottom) and how far the pointer
/// has moved since the press.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Border {
    None,
    Drag {
        x: i8,
        y: i8,
        started: bool,
        moved: egui::Vec2,
    },
    /// A double-click on the window's header returns it to its automatic size.
    Reset {
        x: bool,
        y: bool,
    },
}

impl CardSize {
    /// A free window's eight resize zones (#26058 review): along its outer edge `window`, the
    /// frame drawn round it, each edge and the corners where two meet, so it resizes in every
    /// direction. Read inside the window, after its body; they publish `<handle>:resize:<n|s|w|
    /// e|nw|ne|sw|se>`. `header` is the part of the title band that moves the window (without
    /// its buttons): it shows the grab hand, and a double-click there returns the window to its
    /// automatic size (`<handle>:resize:header`). It takes only clicks, so a drag on it still
    /// moves the window.
    pub fn border(&self, ui: &mut egui::Ui, window: egui::Rect, header: egui::Rect) -> Border {
        border(ui, self.handle, window, header)
    }

    /// Keep what the border asked for, as [`CardSize::apply`] keeps an edge's drag: `width` is the
    /// window's width as given on this frame, `body` the height of what grows with it, and `top_left`
    /// where the window is. Returns where the window's top-left corner goes when a left or top
    /// edge is dragged (that edge follows the pointer and the opposite one stays).
    pub fn apply_border(
        &self,
        ctx: &egui::Context,
        border: Border,
        width: f32,
        body: f32,
        top_left: egui::Pos2,
        viewport: egui::Rect,
    ) -> Option<egui::Pos2> {
        let start_id = egui::Id::unique(self.handle).with("card_border_start");
        match border {
            Border::None => {
                ctx.data_mut(|m| m.remove::<(f32, f32, egui::Pos2)>(start_id));
                self.apply(ctx, Resize::None, width, Some(body), viewport);
                None
            }
            Border::Reset { x, y } => {
                self.apply(ctx, Resize::Reset(Axes { width: x, height: y }), width, Some(body), viewport);
                None
            }
            Border::Drag { x, y, started, moved } => {
                if started {
                    ctx.data_mut(|m| m.insert_temp(start_id, (width, body, top_left)));
                }
                let (w0, h0, at) = ctx.data(|m| m.get_temp::<(f32, f32, egui::Pos2)>(start_id)).unwrap_or((width, body, top_left));
                let grow = egui::vec2(f32::from(x) * moved.x, f32::from(y) * moved.y);
                self.apply(ctx, Resize::Drag { axes: Axes { width: x != 0, height: y != 0 }, started, moved: grow }, width, Some(body), viewport);
                // The size kept may be less than asked (the limits): the moving edge goes as far
                // as the size went.
                let (w1, h1) = (self.width(ctx).unwrap_or(w0), self.height(ctx).unwrap_or(h0));
                (x < 0 || y < 0).then(|| egui::pos2(if x < 0 { at.x - (w1 - w0) } else { at.x }, if y < 0 { at.y - (h1 - h0) } else { at.y }))
            }
        }
    }
}

fn border(ui: &mut egui::Ui, handle: &str, window: egui::Rect, header: egui::Rect) -> Border {
    let t = solidcraft_theme::Tokens::get();
    let (e, c) = (t.space_6, t.space_6 * 2.0);
    if !window.is_finite() || window.width() < c * 3.0 || window.height() < c * 3.0 {
        return Border::None;
    }
    use egui::CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    let w = window;
    let zones = [
        ("n", egui::Rect::from_min_max(w.left_top(), egui::pos2(w.right(), w.top() + e)), 0, -1, ResizeVertical),
        ("s", egui::Rect::from_min_max(egui::pos2(w.left(), w.bottom() - e), w.right_bottom()), 0, 1, ResizeVertical),
        ("w", egui::Rect::from_min_max(w.left_top(), egui::pos2(w.left() + e, w.bottom())), -1, 0, ResizeHorizontal),
        ("e", egui::Rect::from_min_max(egui::pos2(w.right() - e, w.top()), w.right_bottom()), 1, 0, ResizeHorizontal),
        ("nw", egui::Rect::from_min_size(w.left_top(), egui::vec2(c, c)), -1, -1, ResizeNwSe),
        ("ne", egui::Rect::from_min_size(w.right_top() - egui::vec2(c, 0.0), egui::vec2(c, c)), 1, -1, ResizeNeSw),
        ("sw", egui::Rect::from_min_size(w.left_bottom() - egui::vec2(0.0, c), egui::vec2(c, c)), -1, 1, ResizeNeSw),
        ("se", egui::Rect::from_min_size(w.right_bottom() - egui::vec2(c, c), egui::vec2(c, c)), 1, 1, ResizeNwSe),
    ];
    let mut out = Border::None;
    // The window's body clips to inside its frame; the zones lie on the frame.
    ui.scope(|ui| {
        ui.set_clip_rect(w);
        let pointer = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos()));
        // The header first: the edges' zones along its top and sides win over it.
        let header = header.intersect(w);
        if header.is_positive() {
            crate::scenario::publish_target(&format!("{handle}:resize:header"), header);
            let response = ui.interact(header, ui.make_persistent_id((handle, "card_header")), egui::Sense::click());
            if response.hovered() {
                let down = ui.input(|i| i.pointer.primary_down());
                ui.ctx().set_cursor_icon(if down { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
            }
            if response.double_clicked() {
                out = Border::Reset { x: true, y: true };
            }
        }
        // egui's hit test gives a point to the zone registered last: a corner over its edges.
        for (name, rect, x, y, cursor) in zones {
            let id = ui.make_persistent_id((handle, "card_border", name));
            crate::scenario::publish_target(&format!("{handle}:resize:{name}"), rect);
            let response = ui.interact(rect, id, egui::Sense::drag()).on_hover_cursor(cursor);
            if response.dragged() {
                ui.ctx().set_cursor_icon(cursor);
            }
            if response.dragged()
                && let (Some(origin), Some(at)) = pointer
            {
                let moved = at - origin;
                if moved.is_finite() {
                    out = Border::Drag { x, y, started: response.drag_started(), moved };
                }
            }
        }
    });
    out
}
