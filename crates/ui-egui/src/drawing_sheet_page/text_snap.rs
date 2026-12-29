//! A dimension's text snapping as the pointer moves it (#29986): on the sheet when a placed one is
//! dragged, and in the Dimension tool while a new one is placed. Where it snaps is asked once
//! (`drawing.dimension.snaps`); each frame then only picks the nearest place ([`dimension_snap::snapped`]).
use cad_geom::dimension_snap::{self, Snap, SnapKind, Snapped};
use cad_values::Vec2;
use egui::{Color32, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::geom::Vec2Geom;
use solidcraft_theme::Tokens;

use super::OnScreen;
use crate::SolveApp;

/// The dashes of a snapped dimension's lines, in paper mm: dash, then gap. Shown while the text
/// sits on a snap across, so the dimension reads as placed there.
const SNAP_DASH_MM: [f64; 2] = [2.0, 1.0];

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
    /// Its extension lines when it was asked.
    extensions: Vec<[Vec2; 2]>,
    /// The outermost point it measures on its line's side ([`dimension_snap::Snaps::reach`]).
    reach: Option<f64>,
    /// Whether the ask before this one was on what it measures too ([`TextSnap::left_its_line`]).
    still_on: bool,
    /// What the last step snapped to, if anything.
    now: Option<Snapped>,
}

/// How far a line between the ends of what it measures moves until its snaps are asked again, in paper mm.
const ASK_AGAIN_MM: f64 = 2.0;

impl TextSnap {
    /// Placed dimension `id`'s snaps for a drag pressed at `press`, once it moves `by` the way the
    /// drag has taken it without moving it yet; none for a dimension without any.
    pub(crate) fn ask(app: &mut SolveApp, id: u64, press: Vec2, by: Vec2) -> Option<TextSnap> {
        #[cfg(test)]
        asks::count();
        let read = app.run("drawing.dimension.snaps", json!({"dimension": encode(id), "by_mm": [by.x, by.y]})).ok()?;
        TextSnap::of_reply(&read, press)
    }

    /// The snaps in `drawing.dimension.snaps`'s reply `read`, with the pointer at `press` then.
    pub(crate) fn of_reply(read: &Value, press: Vec2) -> Option<TextSnap> {
        let point = |v: &Value| serde_json::from_value::<[f64; 2]>(v.clone()).ok().map(Vec2::from);
        let list = |key: &str| read[key].as_array().into_iter().flatten().filter_map(snap_of).collect();
        let lines = |key: &str| read[key].as_array().into_iter().flatten().filter_map(|l| Some([point(&l[0])?, point(&l[1])?])).collect();
        Some(TextSnap {
            press,
            text: point(&read["text_mm"])?,
            unit: point(&read["unit"])?,
            across: list("across"),
            along: list("along"),
            lines: lines("lines_mm"),
            extensions: lines("extensions_mm"),
            reach: read["reach_mm"].as_f64(),
            still_on: false,
            now: None,
        })
    }

    /// Whether the pointer at `paper` takes the line across what it measures, to the side its snaps,
    /// asked on the other, don't cover ([`dimension_snap::side`]): then they are asked again there.
    pub(crate) fn crossed(&self, paper: Vec2) -> bool {
        let Some(&[on_line, _]) = self.lines.first() else { return false };
        let moved = on_line + dimension_snap::line_moved_by(self.unit, paper - self.press);
        dimension_snap::side(self.unit, self.reach, moved) != dimension_snap::side(self.unit, self.reach, on_line)
    }

    /// Whether these snaps were asked with the line on what it measures (no extension lines, so no
    /// reach and no part offset) and the pointer at `paper` has taken the line off it: then they are
    /// asked again there, once, as the line now has its extension lines. A line between the ends of what it
    /// measures never gets any: from the second ask in a row there, it is only asked each [`ASK_AGAIN_MM`].
    pub(crate) fn left_its_line(&self, paper: Vec2) -> bool {
        let moved = dimension_snap::line_moved_by(self.unit, paper - self.press);
        self.reach.is_none() && !self.lines.is_empty() && if self.still_on { moved.len() >= ASK_AGAIN_MM } else { moved != Vec2::ZERO }
    }

    /// These snaps, asked after `before` for the same dimension.
    pub(crate) fn after(self, before: Option<&TextSnap>) -> TextSnap {
        TextSnap { still_on: before.is_some_and(|before| before.reach.is_none()), ..self }
    }

    /// `fresh`, asked again partway through a drag, kept on the pointer: the text it starts from
    /// moved with the pointer since this was asked, so the press it is measured from moves as much.
    pub(crate) fn asked_again(&self, fresh: TextSnap) -> TextSnap {
        TextSnap { press: self.press + (fresh.text - self.text), ..fresh }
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

    /// The lines drawn dashed, on paper: while the text sits on a snap across, its dimension line
    /// and its extension lines where they stand now; none otherwise.
    fn dashed(&self) -> Vec<[Vec2; 2]> {
        let (Some(across), Some(_)) = (self.now.filter(|now| now.across.is_some()), self.lines.first()) else { return Vec::new() };
        let shift = dimension_snap::line_moved_by(self.unit, across.at - self.text);
        let lines = self.lines.iter().map(|[a, b]| [*a + shift, *b + shift]);
        let extensions = self.extensions.iter().map(|e| dimension_snap::extension_moved(*e, shift));
        lines.chain(extensions).collect()
    }

    /// The dashed lines ([`TextSnap::dashed`]): over each in `paper`, then dashed in `ink`.
    pub(crate) fn paint(&self, painter: &egui::Painter, at: OnScreen, paper: Color32, ink: Color32) {
        let width = (0.25 * at.scale as f32).max(1.0);
        let [dash, gap] = SNAP_DASH_MM.map(|mm| (mm * at.scale) as f32);
        for [a, b] in self.dashed() {
            let ends = [at.screen(a), at.screen(b)];
            painter.line_segment(ends, Stroke::new(width + 2.0, paper));
            painter.extend(egui::Shape::dashed_line(&ends, Stroke::new(width, ink), dash, gap));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A dimension along x through y = 10, its extension lines up from y = 2 to 12, its text at
    /// (50, 10), with a snap across at y = 15.
    fn snap() -> TextSnap {
        let read = json!({
            "unit": [1.0, 0.0],
            "text_mm": [50.0, 10.0],
            "across": [{"kind": "part_offset", "at_mm": 15.0}],
            "along": [],
            "lines_mm": [[[30.0, 10.0], [70.0, 10.0]]],
            "extensions_mm": [[[30.0, 2.0], [30.0, 12.0]], [[70.0, 2.0], [70.0, 12.0]]],
        });
        TextSnap::of_reply(&read, Vec2::new(50.0, 10.0)).unwrap()
    }

    /// A line between the ends has no reach however often it is asked: the first move asks again at once, and
    /// after that only each 2 mm across. With a reach, once out past an end, none of that asks.
    #[test]
    fn a_line_between_the_ends_is_not_asked_at_every_move() {
        let at = |y: f64| Vec2::new(50.0, y);
        let first = snap();
        assert!(first.reach.is_none() && first.left_its_line(at(10.1)));
        let second = snap().after(Some(&first));
        assert!(!second.left_its_line(at(10.1)) && !second.left_its_line(at(11.9)) && second.left_its_line(at(12.1)));
        let reaching = TextSnap { reach: Some(2.0), ..snap() }.after(Some(&second));
        assert!(!reaching.left_its_line(at(30.0)));
        assert!(snap().after(Some(&reaching)).left_its_line(at(10.1)), "back on it from outside");
    }

    /// While snapped across, the extension lines are dashed with the dimension line, stretched to
    /// where it stands; with Alt held, nothing is.
    #[test]
    fn its_extension_lines_carry_the_dash_while_snapped() {
        let at = OnScreen::for_test();
        let mut snap = snap();
        assert_eq!(snap.pointer(Vec2::new(52.0, 14.0), at, false), Vec2::new(52.0, 15.0));
        let p = Vec2::new;
        assert_eq!(snap.dashed(), vec![[p(30.0, 15.0), p(70.0, 15.0)], [p(30.0, 2.0), p(30.0, 17.0)], [p(70.0, 2.0), p(70.0, 17.0)]]);
        snap.pointer(Vec2::new(52.0, 14.0), at, true);
        assert!(snap.dashed().is_empty());
    }
}

/// Counts the `drawing.dimension.snaps` asks [`TextSnap::ask`] makes on this thread.
#[cfg(test)]
pub(super) mod asks {
    use std::cell::Cell;

    thread_local! {
        static ASKED: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        ASKED.with(|asked| asked.set(asked.get() + 1));
    }

    /// The asks since the last take.
    pub(crate) fn take() -> usize {
        ASKED.with(|asked| asked.replace(0))
    }
}
