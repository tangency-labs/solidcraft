//! A coil's closed end turns (#24873): how its pitch runs along the turns, and how far it climbs.
//!
//! A closed turn climbs hardly more than the wire is high, so it lies against the next one. Beside
//! the closed turns the pitch grows to the coil's own over one turn, evenly, so the wire runs on
//! smoothly. Neighbouring turns of one solid cannot touch along a line, so a closed turn leaves a
//! gap of a hundredth of the wire ([`CLOSED_PITCH`]).

use crate::{DocError, Result};

/// A closed turn's pitch, in section sizes: the wire's height along the axis and a hundredth of it
/// clear.
pub const CLOSED_PITCH: f64 = 1.01;

/// How far above the wire's centre at its end a ground end is cut, in section sizes: a quarter of
/// the wire is left at the tip, and the flat runs three quarters of a turn round.
pub const GROUND_LEVEL: f64 = 0.25;

/// The closed turns at a coil's two ends, counted among its revolutions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClosedTurns {
    /// At the end the coil starts from.
    pub start: f64,
    /// At the end it climbs to.
    pub end: f64,
}

impl ClosedTurns {
    /// Whether neither end is closed.
    pub fn is_none(self) -> bool {
        self.start == 0.0 && self.end == 0.0
    }

    /// The turns over which the pitch grows to the coil's own beside `closed` turns: one, or as
    /// much of one as is closed.
    fn transition(closed: f64) -> f64 {
        closed.min(1.0)
    }

    /// The turns that climb at the closed pitch, each transition counted as half closed: a coil of
    /// `turns` climbs `pitch * (turns - closed) + closed_pitch * closed`, `closed` being this.
    fn closed(self) -> f64 {
        self.start + self.end + (Self::transition(self.start) + Self::transition(self.end)) / 2.0
    }

    /// How far a coil of `turns` at `pitch` climbs along its axis, the wire's centre from one end
    /// to the other, with a section `size` high.
    pub fn climb(self, turns: f64, pitch: f64, size: f64) -> f64 {
        let closed = self.closed();
        pitch * (turns - closed) + CLOSED_PITCH * size * closed
    }

    /// The pitch along the turns, as the (turn, pitch) pairs it runs linearly between: the closed
    /// pitch of a section `size` high at the closed ends and `pitch` between them.
    ///
    /// # Errors
    /// A count that is negative or not a number, more closed and transition turns than the coil has, or a
    /// pitch no greater than a closed turn's.
    pub fn pitches(self, turns: f64, pitch: f64, size: f64) -> Result<Vec<(f64, f64)>> {
        for (n, end) in [(self.start, "start"), (self.end, "end")] {
            if !(n.is_finite() && n >= 0.0) {
                return Err(DocError::Invalid(format!("the closed turns at the coil's {end} must be 0 or more (they were {n})")));
            }
        }
        let closed = CLOSED_PITCH * size;
        if !(pitch > closed) {
            // Rounded, or a 3 mm section's would read 3.0300000000000002.
            let shown = (closed * 1e6).round() / 1e6;
            return Err(DocError::Invalid(format!(
                "a coil with closed ends needs a pitch of more than {shown} mm, a closed turn's (it was given {pitch} mm)"
            )));
        }
        let from = self.start + Self::transition(self.start);
        let to = turns - self.end - Self::transition(self.end);
        // A hair of a turn is rounding: the two transitions may meet.
        if from > to + 1e-9 {
            return Err(DocError::Invalid(format!(
                "the closed turns and the turn beside them where the pitch changes take {} revolutions, more than the coil's {turns}: give more revolutions or fewer closed turns",
                from + turns - to
            )));
        }
        let mut law = Vec::with_capacity(6);
        if self.start > 0.0 {
            law.extend([(0.0, closed), (self.start, closed)]);
        }
        law.push((from.min(to), pitch));
        if to > from {
            law.push((to, pitch));
        }
        if self.end > 0.0 {
            law.extend([(turns - self.end, closed), (turns, closed)]);
        }
        Ok(law)
    }

    /// The expression for the turns that climb at the closed pitch, as [`climb`](Self::climb)
    /// counts them, of the closed turns' own expressions.
    pub fn closed_text(start: &str, end: &str) -> String {
        format!("(({start}) + ({end}) + (min(({start}), 1) + min(({end}), 1)) / 2)")
    }
}
