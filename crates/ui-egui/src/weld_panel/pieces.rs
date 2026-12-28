//! The pieces of the weld's path (#24180 W33; AlexanderMech, 21 Dec 2026: "Yes, bends and flats too"), every
//! flat and every bend from corner to corner, as the preview's builder tells them: a tick for each in the
//! Length section, its number in the view. One not ticked is not welded, and the weld stops at its ends.
use serde_json::{Value, json};
use solidcraft_engine::doc::weld::{WeldSection, WeldSettings};
use solidcraft_engine::doc::weld_build::JointPiece;

use super::*;

impl WeldPanelState {
    /// Whether the pieces of the arrow side's path, or the `other` side's, are listed now: not those of a
    /// side in intermittent lengths, which are left out one by one, nor of the side whose own weld is not
    /// the one shown.
    fn pieces_listed(&self, other: bool) -> bool {
        let shown = if self.both_sides && self.other.is_some() { other == self.edits_other() } else { !other || self.both_sides };
        shown && self.extent_built() && !self.floating && !self.in_rows(other)
    }

    /// The pieces of a side's path by number: several, or any while one is left out.
    fn side_pieces(&self, other: bool) -> Vec<JointPiece> {
        let own: Vec<JointPiece> = self.pieces.iter().filter(|p| p.placed.other_side == other).copied().collect();
        if own.len() > 1 || self.piece_off.iter().any(|(side, _)| *side == other) { own } else { Vec::new() }
    }

    /// The pieces the view numbers: each one's side and number, and the point halfway along it.
    pub(crate) fn pieces_in_view(&self) -> Vec<((bool, u32), [f64; 3])> {
        let listed = [false, true].into_iter().filter(|&other| self.pieces_listed(other));
        listed.flat_map(|other| self.side_pieces(other)).map(|p| ((p.placed.other_side, p.placed.number), p.middle)).collect()
    }

    /// Piece `number` of a side's path welded (`on`) or left out.
    pub(crate) fn weld_piece(&mut self, other: bool, number: u32, on: bool) {
        self.piece_off.retain(|key| *key != (other, number));
        if !on {
            self.piece_off.push((other, number));
            self.piece_off.sort_unstable();
        }
    }

    /// `rows`, the lengths of an intermittent row set on their own as `weld.create` reads them, with the
    /// pieces left out of the sides that are in none.
    pub(crate) fn with_pieces_off(&self, rows: Option<Value>) -> Option<Value> {
        let mut all = if let Some(Value::Array(rows)) = rows { rows } else { Vec::new() };
        if self.extent_built() && !self.floating {
            let off = self.piece_off.iter().filter(|(other, _)| !self.in_rows(*other) && (!other || self.both_sides));
            all.extend(off.map(|&(other_side, number)| json!(WeldSection { number, other_side, skip: true, ..Default::default() })));
        }
        (!all.is_empty()).then_some(Value::Array(all))
    }

    /// The pieces of its path the saved weld `s` leaves out, taken out of its row's lengths set on their own.
    pub(crate) fn take_pieces(&mut self, s: &WeldSettings) {
        if !s.pieces_left_out() {
            return;
        }
        let piece = |e: &WeldSection| s.spans_of(e.other_side).is_none();
        self.piece_off = s.sections.iter().filter(|e| piece(e)).map(|e| (e.other_side, e.number)).collect();
        self.sections.retain(|e| !piece(e));
    }

    /// The row of piece `piece`: "2  13.09 mm bend", its kind only on a path that has bends.
    fn piece_label(&self, piece: &JointPiece, bends: bool, on: bool) -> String {
        let number = piece.placed.number.to_string();
        let length = format!("{} {}", size::tidy((piece.placed.along[1] - piece.placed.along[0]) / self.unit.1), self.unit.0);
        let label = match (bends, piece.bend) {
            (false, _) => tr!("ui.weld.piece", number = &number, length = &length),
            (true, false) => tr!("ui.weld.piece.flat", number = &number, length = &length),
            (true, true) => tr!("ui.weld.piece.bend", number = &number, length = &length),
        };
        if on { label.to_string() } else { tr!("ui.weld.piece.off", piece = &label.to_string()).to_string() }
    }
}

/// Which sides have their pieces under this Length section: `other`, that of the other side's own weld.
pub(super) fn sides(state: &WeldPanelState) -> Vec<bool> {
    [false, true].into_iter().filter(|&other| state.pieces_listed(other)).collect()
}

/// A tick for each piece of the paths of `sides`, and for one left out that the path no longer has.
pub(super) fn rows(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, sides: &[bool]) {
    for &other in sides {
        let pieces = state.side_pieces(other);
        let bends = pieces.iter().any(|p| p.bend);
        let is_on = |number: u32| !state.piece_off.contains(&(other, number));
        let mut rows: Vec<(u32, String)> = pieces.iter().map(|p| (p.placed.number, state.piece_label(p, bends, is_on(p.placed.number)))).collect();
        let gone = state.piece_off.iter().filter(|(side, number)| *side == other && pieces.iter().all(|p| p.placed.number != *number));
        rows.extend(gone.map(|(_, number)| (*number, tr!("ui.weld.piece.gone", number = &number.to_string()).to_string())));
        if rows.is_empty() {
            continue;
        }
        let (key, title) =
            if other && sides.len() > 1 { ("pieces_other_title", tr!("ui.weld.pieces.other_side")) } else { ("pieces_title", tr!("ui.weld.pieces")) };
        render(sink, [Field::content(key, Content::Heading(title))]);
        for (number, label) in rows {
            let was = !state.piece_off.contains(&(other, number));
            let mut on = was;
            let key = format!("piece_{}{number}", if other { "other_" } else { "" });
            render(sink, [Field::toggle(&key, &label, &mut on)]);
            if on != was {
                state.weld_piece(other, number, on);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use crate::tool_form::{Element, Field};
    use solidcraft_engine::doc::weld_fillet::PlacedSection;

    /// The row clicked, and each row with its label and tick before the click.
    #[derive(Default)]
    struct Host(&'static str, Vec<(String, String, bool)>);

    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                let id = field.id.to_string();
                if let Element::Toggle(label, value) = field.element {
                    self.1.push((id.clone(), label.to_string(), *value));
                    *value ^= id == self.0;
                }
            }
        }
    }

    /// N7: two pieces of 40, the second a bend: a click on its row takes it out of the weld and its row says so; the next click
    /// brings it back. A piece the path has no longer stays in the list until it is ticked away.
    #[test]
    fn a_click_on_a_piece_s_row_leaves_it_out_and_brings_it_back_n7() {
        crate::i18n::install();
        let piece = |number: u32| {
            let along = [0.0, 1.0].map(|k| 40.0 * (f64::from(number) - 1.0 + k));
            let placed = PlacedSection { number, ends: along.map(|x| [x, 0.0, 0.0]), skip: false, other_side: false, along };
            JointPiece { placed, middle: [20.0, 0.0, 0.0], bend: number == 2 }
        };
        let mut state = WeldPanelState { pieces: vec![piece(1), piece(2)], ..WeldPanelState::default() };
        let clicked = |state: &mut WeldPanelState, id| {
            let mut host = Host(id, Vec::new());
            group_titled(&mut host, "length", "Length", |sink| rows(sink, state, &[false]));
            host.1
        };
        let before = clicked(&mut state, "piece_2");
        assert_eq!(before.iter().map(|row| (row.0.as_str(), row.2)).collect::<Vec<_>>(), [("piece_1", true), ("piece_2", true)]);
        assert_eq!(state.piece_off, [(false, 2)]);
        let out = clicked(&mut state, "piece_2");
        assert!(!out[1].2 && out[1].1 != before[1].1 && out[0] == before[0], "{out:?}");
        assert!(state.piece_off.is_empty());
        clicked(&mut state, "piece_2");
        state.pieces.truncate(1);
        assert_eq!(clicked(&mut state, "piece_2").len(), 2, "still listed");
        assert!(state.piece_off.is_empty() && clicked(&mut state, "").is_empty(), "ticked away: one piece, nothing to leave out");
    }
}
