//! What a weld's settings add to its symbol where the standard writes it as text
//! ([`crate::symbol_standard::Layout::Text`]): the joint's standard and the weld's code, which the user types.

use crate::symbol_drawing::{Invalid, Result, Weld, reinforcement_off};
use crate::symbol_standard::Layout;
use crate::weld::WeldSettings;
use crate::weld_build::WeldNotice;

impl WeldSettings {
    /// `shown` ([`Weld::shown`]), the symbol of this weld in a design whose length unit is `mm_per_unit` mm, as
    /// its standard writes it: every drawing of a weld's symbol asks this between `shown` and
    /// [`Weld::draw`]. A standard that draws signs takes it as it is. One that writes a text puts the
    /// joint's standard and the weld's code at its head, its sizes in mm (GOST 2.312-72 has no other unit), and
    /// the all-around mark on lengths too, and leaves a flat face out unless a method of finishing it is set;
    /// `notices` is what the builder told of the beads.
    ///
    /// # Errors
    /// [`Invalid`] saying what is not given yet, or what the standard has no form for: there is no symbol then.
    pub fn written(&self, shown: Weld, notices: &[WeldNotice], mm_per_unit: f64) -> Result<Weld> {
        let convention = self.convention()?;
        let Layout::Text { letters } = convention.standard().layout else { return Ok(shown) };
        let mut note = shown.map_lengths(|v| v * mm_per_unit);
        note.tail = Some(self.joint_named(letters)?);
        // (a flat face is no order to finish it, ISO 2553:2019 Table 3, note b: a method of finishing is)
        if self.finishing.is_none() {
            for side in [&mut note.arrow_side, &mut note.other_side].into_iter().flatten().filter(|side| reinforcement_off(side)) {
                side.contour = None;
            }
        }
        let built = self.as_built(notices, mm_per_unit);
        let by_hand = self.symbol_by_hand.as_ref().and_then(|set| set.all_round);
        note.all_round = by_hand.unwrap_or(built.all_around && built.extent.is_none());
        let one_length = |side: &crate::symbol_drawing::WeldSide| side.length_mm.is_some() && side.intermittent.is_none();
        if self.spans.is_some() && [&note.arrow_side, &note.other_side].into_iter().flatten().any(one_length) {
            return Err(Invalid("lengths that no one length and pitch say, and a single one, have no form in this standard"));
        }
        note.shelf_text(convention, |v| Ok((v.to_string(), v)))?;
        Ok(note)
    }

    /// [`Standard::size_step`](crate::symbol_standard::Standard::size_step) of its standard; the design's own for one this
    /// build does not know.
    pub(crate) fn size_step(&self, mm_per_unit: f64) -> f64 {
        self.convention().map_or_else(|_| crate::symbol_drawing::size_step(mm_per_unit), |convention| convention.standard().size_step(mm_per_unit))
    }

    /// The joint's standard and the weld's code as typed, joined; `letters` go before a number typed without.
    fn joint_named(&self, letters: &str) -> Result<String> {
        let typed = |text: &Option<String>| text.as_deref().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
        match (typed(&self.joint_standard), typed(&self.weld_code)) {
            (Some(standard), Some(code)) => {
                let letters = if standard.starts_with(|c: char| c.is_ascii_digit()) { letters } else { "" };
                Ok(format!("{letters}{standard}-{code}"))
            }
            (None, None) => Err(Invalid("the joint standard's number and the weld code are not given")),
            (None, _) => Err(Invalid("the joint standard's number is not given")),
            (_, None) => Err(Invalid("the weld code is not given")),
        }
    }
}

#[cfg(test)]
#[path = "weld_symbol_text_tests.rs"]
mod tests;
