//! A balloon's arrow tip, gripped on the sheet: the balloon selected alone shows a see-through dot on
//! its tip, which a drag moves apart from the circle. While it drags, the leader from the circle's rim
//! to the pointer previews in the accent colour over the balloon as it is; letting go sends one
//! `drawing.balloon.edit` of `set.tip`, in millimetres from the balloon's view's centre, so a drag is
//! one undo step. The balloon's right-click Reset Arrow Tip puts the tip back on its edge.
use cad_values::Vec2;
use egui::{Color32, CursorIcon, Modifiers, Pos2, Rect, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::drawing_balloon_paper::rim;

use super::OnScreen;
use super::grips::{GRAB_PX, GripSet, Handle, Look, Sheet};

/// A balloon's arrow tip as its grip has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tip {
    balloon: u64,
    /// The tip on the sheet, as the grip has moved it.
    tip: Vec2,
    /// The circle on the sheet, its centre and radius: where the previewed leader starts.
    circle: Option<(Vec2, f64)>,
    /// Its view's centre on the sheet, which the tip is kept from.
    view_centre: Vec2,
}

/// The tip: the one grip a balloon has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grip;

impl Tip {
    /// Balloon `balloon`'s tip as `sheet` draws it. None while it isn't drawn or has no tip.
    pub(super) fn of(sheet: Sheet, balloon: u64) -> Option<Tip> {
        let drawn = sheet.balloons.iter().find(|b| b.drawn && b.balloon == balloon)?;
        let view = sheet.drawing.balloons.by_id(balloon)?.view;
        let view_centre = sheet.drawing.view_centre(view).ok()?;
        Some(Tip { balloon, tip: drawn.tip_mm?, circle: drawn.circle_mm, view_centre })
    }

    /// The balloon and its tip from its view's centre, as a sheet drag moves it.
    pub(super) fn from_view(&self) -> (u64, Vec2) {
        (self.balloon, self.tip - self.view_centre)
    }
}

/// Whether `screen` is on the tip at `tip` on paper: within [`GRAB_PX`] of it across and up, the
/// square the sheet lights the balloon in and a press takes the tip in.
pub(super) fn on_tip(tip: Vec2, at: OnScreen, screen: Pos2) -> bool {
    Rect::from_center_size(at.screen(tip), egui::Vec2::splat(GRAB_PX * 2.0)).contains(screen)
}

impl GripSet for Tip {
    type Grip = Grip;
    const COMMAND: &'static str = "drawing.balloon.edit";

    fn object(&self) -> u64 {
        self.balloon
    }

    /// See-through, so the arrow under it still shows.
    fn handles(&self, _at: OnScreen) -> Vec<Handle<Grip>> {
        vec![Handle { grip: Grip, at: self.tip, look: Look::Clear, name: "balloon_tip".to_owned() }]
    }

    fn off_handle(&self, at: OnScreen, screen: Pos2) -> Option<Grip> {
        on_tip(self.tip, at, screen).then_some(Grip)
    }

    fn reshape(&self, _grip: Grip, _press: Vec2, by: Vec2, _held: Modifiers) -> Tip {
        Tip { tip: self.tip + by, ..self.clone() }
    }

    fn release(&self) -> Result<Value, String> {
        let tip = self.tip - self.view_centre;
        Ok(json!({"balloon": encode(self.balloon), "set": {"tip": [tip.x, tip.y]}}))
    }

    /// The leader as the sheet will draw it: from the circle's rim, along the line to its centre. None
    /// while the tip is inside the circle.
    fn paint_live(&self, painter: &egui::Painter, at: OnScreen, colour: Color32) {
        if let Some((centre, radius)) = self.circle
            && let Some((from, _)) = rim(self.tip, centre, radius)
        {
            painter.line_segment([at.screen(from), at.screen(self.tip)], Stroke::new(1.5, colour));
        }
    }

    fn cursor(_grip: Grip) -> CursorIcon {
        CursorIcon::Grab
    }
}
