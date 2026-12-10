//! A dimension's text snapping as the pointer moves it (#29986): on the sheet when a placed one is
//! dragged, and in the Dimension tool while a new one is placed. Where it snaps is asked once
//! (`drawing.dimension.snaps`); each frame then only picks the nearest place ([`dimension_snap::snapped`]).
use cad_geom::dimension_snap::{self, Snap, SnapKind, Snapped};
use cad_values::Vec2;
use egui::{Color32, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::ids::encode;
use solidcraft_theme::Tokens;

use super::OnScreen;
use crate::SolveApp;

/// The snapped dimension line's dashes on screen, in points: dash, then gap. Shown while the text
/// sits on a snap across, so the line reads as placed there.
const SNAP_DASH: [f32; 2] = [6.0, 3.0];

/// A dimension's text being moved and where it snaps: from its text's centre and the pointer's
/// press when it was asked, in paper mm.
pub(crate) struct TextSnap {
    press: Vec2,
    text: Vec2,
    unit: Vec2,
    across: Vec<Snap>,
    along: Vec<Snap>,
    /// Its dimension line when it was asked, each piece its two ends.
    lines: Vec<[Vec2; 2]>,
    /// What the last step snapped to, if anything.
    now: Option<Snapped>,
}

impl TextSnap {
    /// Placed dimension `id`'s snaps for a drag pressed at `press`; none for a dimension without any.
    pub(crate) fn ask(app: &mut SolveApp, id: u64, press: Vec2) -> Option<TextSnap> {
        let read = app.run("drawing.dimension.snaps", json!({"dimension": encode(id)})).ok()?;
        TextSnap::of_reply(&read, press)
    }

    /// The snaps in `drawing.dimension.snaps`'s reply `read`, with the pointer at `press` then.
    pub(crate) fn of_reply(read: &Value, press: Vec2) -> Option<TextSnap> {
        let point = |v: &Value| serde_json::from_value::<[f64; 2]>(v.clone()).ok().map(Vec2::from);
        let list = |key: &str| read[key].as_array().into_iter().flatten().filter_map(snap_of).collect();
        let lines = read["lines_mm"].as_array().into_iter().flatten().filter_map(|l| Some([point(&l[0])?, point(&l[1])?])).collect();
        Some(TextSnap {
            press,
            text: point(&read["text_mm"])?,
            unit: point(&read["unit"])?,
            across: list("across"),
            along: list("along"),
            lines,
            now: None,
        })
    }

    /// Where the pointer at `paper` goes for the text to land on the nearest snap within 8 points
    /// on screen (the sheet's snap distance), each way on its own; `free` (Alt held) leaves it.
    pub(crate) fn pointer(&mut self, paper: Vec2, at: OnScreen, free: bool) -> Vec2 {
        let zone = f64::from(Tokens::get().space_8) / at.scale;
        let text = self.text + (paper - self.press);
        let snapped = dimension_snap::snapped(text, self.unit, &self.across, &self.along, zone);
        self.now = Some(snapped).filter(|s| !free && (s.across.is_some() || s.along.is_some()));
        self.now.map_or(paper, |s| paper + (s.at - text))
    }

    /// Whether the last step put the text on its line's middle.
    pub(crate) fn centred(&self) -> bool {
        self.now.is_some_and(|now| now.along.is_some())
    }

    /// The line drawn dashed while the text sits on a snap across: over the line in `paper`, then
    /// dashed in `ink`, where the line stands now.
    pub(crate) fn paint(&self, painter: &egui::Painter, at: OnScreen, paper: Color32, ink: Color32) {
        let Some(across) = self.now.filter(|now| now.across.is_some()) else { return };
        let shift = dimension_snap::line_moved_by(self.unit, across.at - self.text);
        let width = (0.25 * at.scale as f32).max(1.0);
        for [a, b] in &self.lines {
            let ends = [at.screen(*a + shift), at.screen(*b + shift)];
            painter.line_segment(ends, Stroke::new(width + 2.0, paper));
            painter.extend(egui::Shape::dashed_line(&ends, Stroke::new(width, ink), SNAP_DASH[0], SNAP_DASH[1]));
        }
    }
}

/// A snap as `drawing.dimension.snaps` answers it.
fn snap_of(v: &Value) -> Option<Snap> {
    let kind = match v["kind"].as_str()? {
        "part_offset" => SnapKind::PartOffset,
        "spacing" => SnapKind::Spacing { steps: u8::try_from(v["steps"].as_u64()?).ok()? },
        "fraction" => {
            let [num, den]: [u8; 2] = serde_json::from_value(v["fraction"].clone()).ok()?;
            SnapKind::Fraction { num, den }
        }
        "centre" => SnapKind::Centre,
        _ => return None,
    };
    Some(Snap { at: v["at_mm"].as_f64()?, kind })
}
