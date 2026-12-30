//! Handing over the value being typed when the design is saved with the keyboard. Not a drawn
//! element, so it lives outside the element files the gallery guard checks.
//!
//! A box takes its value when it loses the keyboard. A save asked for from inside the box
//! ([`leave_typed`]) takes the keyboard from it for one frame, so the value is in the design
//! before the file is written. A box that would drop its value on leaving asks [`typed_left`] and
//! takes it; one that can't take it says so with [`refuse_typed`].

#[derive(Clone, Default)]
struct Left {
    /// The frame the keyboard was taken in, the same for every layout pass of it.
    frame: u64,
    refused: Option<String>,
    expression: Option<String>,
}

fn left_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique("sc_typed_value_left").with(ctx.viewport_id())
}

/// Take the keyboard from the box that has it, before the boxes are drawn, so that it takes its
/// value this frame. Returns the box, to hand the keyboard back to.
pub fn leave_typed(ctx: &egui::Context) -> Option<egui::Id> {
    let (id, frame) = (left_id(ctx), ctx.cumulative_frame_nr());
    ctx.data_mut(|data| data.insert_temp(id, Left { frame, ..Default::default() }));
    ctx.memory_mut(|memory| {
        let field = memory.focused()?;
        memory.surrender_focus(field);
        Some(field)
    })
}

/// Whether this frame's boxes hand over what is typed in them ([`leave_typed`]).
pub fn typed_left(ctx: &egui::Context) -> bool {
    let (id, frame) = (left_id(ctx), ctx.cumulative_frame_nr());
    ctx.data(|data| data.get_temp::<Left>(id)).is_some_and(|left| left.frame == frame)
}

/// The value handed over this frame is not taken: `why` in words, or "" when it can't be read.
/// Does nothing on a frame that hands none over.
pub fn refuse_typed(ctx: &egui::Context, why: &str) {
    if typed_left(ctx) {
        let id = left_id(ctx);
        ctx.data_mut(|data| data.get_temp_mut_or_default::<Left>(id).refused.get_or_insert_with(|| why.to_owned()).len());
    }
}

/// Draw boxes that hold nothing of the design (Preferences): a value one of them can't read keeps no
/// save of the design back.
pub fn outside_design<R>(ctx: &egui::Context, draw: impl FnOnce() -> R) -> R {
    let id = left_id(ctx);
    let before = ctx.data(|data| data.get_temp::<Left>(id));
    let drawn = draw();
    if let Some(before) = before {
        ctx.data_mut(|data| data.insert_temp(id, before));
    }
    drawn
}

/// The box of `response` holds the expression `text`, which the host evaluates when it is the
/// one handed over: a form shows what is wrong with it, but keeps it.
pub fn note_typed_expression(response: &egui::Response, text: &str) {
    if response.lost_focus() && typed_left(&response.ctx) {
        let id = left_id(&response.ctx);
        response.ctx.data_mut(|data| data.get_temp_mut_or_default::<Left>(id).expression = Some(text.to_owned()));
    }
}

/// What became of the value handed over, asked once on a later frame: why it was refused, and the
/// expression a form's box held.
pub fn take_typed(ctx: &egui::Context) -> (Option<String>, Option<String>) {
    let id = left_id(ctx);
    let left = ctx.data_mut(|data| {
        let left = data.get_temp::<Left>(id);
        data.remove::<Left>(id);
        left
    });
    left.map_or((None, None), |left| (left.refused, left.expression))
}
