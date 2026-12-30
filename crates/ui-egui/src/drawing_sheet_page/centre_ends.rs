//! A selected centre mark's or centre line's ends, as grips on the sheet (#32422): each end drags
//! along its own line, to set how far it runs past the hole. The grip path is the sheet's shared one
//! ([`super::grips`]): nothing is sent while an end drags, the moved end shows in the accent colour
//! from its rim or point, and letting go runs one `drawing.center_mark.edit` or
//! `drawing.center_line.edit` with that `end`, so a drag is one undo step. With Shift every end takes
//! the dragged end's length. Lengths are paper millimetres past the rim or the joined point, as the
//! record keeps them; where the ends are drawn is the engine's ([`CentreState`]).
use cad_geom::circle_points::{along, moved_along};
use cad_values::Vec2;
use egui::{Color32, CursorIcon, Modifiers, Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::{
    doc::{drawing::view::ViewKind, ids::encode},
    drawing_scene::CentreEnd,
    geom::paper::{MAX_SIDE_MM, ObjectKind},
};

use super::OnScreen;
use super::grips::{GripSet, Handle, Look, Sheet};

/// A centre mark or line as its grips have it: each end as the sheet drew it, with how far it runs
/// past its rim or point as kept, and as the grips have it now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ends {
    object: u64,
    kind: ObjectKind,
    ends: Vec<(CentreEnd, f64, f64)>,
    /// The end dragged, by its place in `ends`, and whether Shift sets every end.
    dragged: Option<(usize, bool)>,
}

impl Ends {
    /// Centre mark or line `object` as `sheet` draws it. None while its view is drawn out of date (its
    /// ends are its last drawing, and a length read from them could be stale), and on a detail view,
    /// whose window may cut an end short.
    pub(super) fn of(sheet: Sheet, object: u64) -> Option<Ends> {
        let drawing = sheet.drawing;
        let (view, lengths) = match drawing.centre_mark(object) {
            Some(mark) => (mark.view, mark.ends().to_vec()),
            None => drawing.centre_line(object).map(|line| (line.view, line.ends().to_vec()))?,
        };
        if sheet.stale.contains(&view) || drawing.view(view).is_some_and(|v| matches!(v.kind, ViewKind::Detail { .. })) {
            return None;
        }
        // The engine lists the ends in the record's order, so each pairs with its own length.
        let state = sheet.centres.iter().find(|state| state.object == object).filter(|state| state.ends.len() == lengths.len())?;
        // A cropped section draws no grip where the crop leaves the end out.
        let drawn = state.ends.iter().copied().zip(lengths).filter(|(end, _)| state.shows(end.end_mm));
        let ends = drawn.map(|(end, length)| (end, length, length)).collect();
        Some(Ends { object, kind: state.kind, ends, dragged: None })
    }

    /// Where end `(end, kept, now)` is drawn now: moved along its own line from where the sheet drew it.
    fn tip((end, kept, now): &(CentreEnd, f64, f64)) -> Vec2 {
        moved_along(end.from_mm, end.end_mm, now - kept).unwrap_or(end.end_mm)
    }
}

/// How far `end`, running `length` past its rim or point, runs once the pointer has gone `by`: along
/// its own line only, never back past the rim or point, and never longer than a sheet.
fn reach(end: &CentreEnd, length: f64, by: Vec2) -> f64 {
    along(end.from_mm, end.end_mm, by).map_or(length, |by| (length + by).clamp(0.0, MAX_SIDE_MM))
}

impl GripSet for Ends {
    /// An end, by its place in the record's list.
    type Grip = usize;

    fn command(&self) -> &'static str {
        if self.kind == ObjectKind::CentreMark { "drawing.center_mark.edit" } else { "drawing.center_line.edit" }
    }

    fn object(&self) -> u64 {
        self.object
    }

    /// A square on each end, named for scenarios by the end's key.
    fn handles(&self, _: OnScreen) -> Vec<Handle<usize>> {
        let handle = |(i, end): (usize, &(CentreEnd, f64, f64))| Handle {
            grip: i,
            at: Ends::tip(end),
            look: Look::Square,
            name: format!("centre_end_{}", end.0.key),
        };
        self.ends.iter().enumerate().map(handle).collect()
    }

    /// A press on the mark or line itself moves nothing of it: it sits on what it marks.
    fn off_handle(&self, _: OnScreen, _: Pos2) -> Option<usize> {
        None
    }

    fn reshape(&self, grip: usize, _: Vec2, by: Vec2, held: Modifiers) -> Ends {
        let mut ends = self.clone();
        let Some((end, _, length)) = self.ends.get(grip) else { return ends };
        let live = reach(end, *length, by);
        for (i, (_, _, now)) in ends.ends.iter_mut().enumerate() {
            if held.shift || i == grip {
                *now = live;
            }
        }
        // A drag that changes no length is no change: its release sends nothing.
        if ends.ends != self.ends {
            ends.dragged = Some((grip, held.shift));
        }
        ends
    }

    /// The dragged end's new length, for that end alone, or for every end with Shift (an edit
    /// without `end` sets every end).
    fn release(&self) -> Result<Value, String> {
        // Only a changed shape is released ([`super::grips`]), and a change has its end.
        let Some(((end, _, live), all)) = self.dragged.and_then(|(i, all)| Some((self.ends.get(i)?, all))) else {
            return Ok(json!({}));
        };
        let key = if self.kind == ObjectKind::CentreMark { "mark" } else { "line" };
        let mut params = json!({key: encode(self.object), "overshoot_mm": live});
        if !all {
            params["end"] = json!(end.key);
        }
        Ok(params)
    }

    /// Each end the drag moves, from its rim or point to where it now ends.
    fn paint_live(&self, painter: &egui::Painter, at: OnScreen, colour: Color32) {
        for end in self.ends.iter().filter(|(_, kept, now)| kept != now) {
            if let Some(rim) = moved_along(end.0.from_mm, end.0.end_mm, -end.1) {
                painter.line_segment([at.screen(rim), at.screen(Ends::tip(end))], Stroke::new(1.5, colour));
            }
        }
    }

    fn cursor(_: usize) -> CursorIcon {
        CursorIcon::Grab
    }
}

#[cfg(test)]
mod tests {
    use super::super::grips::random::{self, CASES, Rng};
    use super::*;

    /// A grip follows the pointer only along its own line, from the length it had: a move across
    /// the line changes nothing, and a move back past the rim stops at the rim.
    #[test]
    fn an_end_follows_the_pointer_along_its_line_and_stops_at_the_rim() {
        let end = CentreEnd { key: "+x", end_mm: Vec2::new(15.0, 10.0), from_mm: Vec2::new(5.0, 10.0) };
        assert!((reach(&end, 2.0, Vec2::new(8.0, 0.0)) - 10.0).abs() < 1e-12);
        assert!((reach(&end, 2.0, Vec2::new(0.0, 30.0)) - 2.0).abs() < 1e-12, "across");
        assert_eq!(reach(&end, 2.0, Vec2::new(-20.0, 3.0)), 0.0, "back past the rim");
        assert_eq!(reach(&end, 2.0, Vec2::new(1e9, 0.0)), MAX_SIDE_MM, "no longer than a sheet");
    }

    /// One end dragged sets that end; with Shift every end takes its length, and the release says so
    /// by leaving out `end`.
    #[test]
    fn a_dragged_end_releases_its_own_length_or_every_ends_with_shift() {
        let end = |key, x: f64| CentreEnd { key, end_mm: Vec2::new(x, 0.0), from_mm: Vec2::new(x.signum() * 5.0, 0.0) };
        let mark =
            Ends { object: 7, kind: ObjectKind::CentreMark, ends: vec![(end("+x", 7.0), 2.0, 2.0), (end("-x", -7.0), 2.0, 2.0)], dragged: None };
        let one = mark.reshape(0, Vec2::ZERO, Vec2::new(3.0, 0.0), Modifiers::NONE);
        assert_eq!(one.ends.iter().map(|e| e.2).collect::<Vec<_>>(), [5.0, 2.0]);
        assert_eq!(one.release(), Ok(json!({"mark": encode(7), "overshoot_mm": 5.0, "end": "+x"})));
        let all = mark.reshape(0, Vec2::ZERO, Vec2::new(3.0, 0.0), Modifiers::SHIFT);
        assert_eq!(all.ends.iter().map(|e| e.2).collect::<Vec<_>>(), [5.0, 5.0]);
        assert_eq!(all.release(), Ok(json!({"mark": encode(7), "overshoot_mm": 5.0})));
    }

    /// Fuzz (#32741): an end of any centre mark or line, dragged any way, runs between its rim and
    /// a sheet's length, and an end of no length keeps its length; with Shift every end of it takes
    /// the dragged end's length, and the release leaves `end` out. One end in four has no length, which
    /// random numbers alone would never give.
    #[test]
    fn an_end_stays_between_its_rim_and_a_sheet_and_shift_sets_every_end() {
        const KEYS: [&str; 4] = ["+x", "-x", "+y", "-y"];
        let mut rng = Rng::new(32741);
        let mut without_length = 0;
        for case in 0..CASES {
            let count = 1 + rng.below(KEYS.len());
            let mut ends: Vec<(CentreEnd, f64, f64)> = Vec::new();
            for key in KEYS.into_iter().take(count) {
                let from_mm = random::point(&mut rng, 1e3);
                let run = if rng.chance(0.25) { Vec2::ZERO } else { random::point(&mut rng, 50.0) };
                let length = random::between(&mut rng, 0.0, 1e3);
                ends.push((CentreEnd { key, end_mm: from_mm + run, from_mm }, length, length));
            }
            let grip = rng.below(count);
            let by = random::point(&mut rng, 1e7);
            let mark = Ends { object: 7, kind: ObjectKind::CentreMark, ends, dragged: None };
            let inputs = || format!("case {case}: end {grip} by {by:?} of {:?}", mark.ends);
            for (end, length, _) in &mark.ends {
                let reached = reach(end, *length, by);
                assert!((0.0..=MAX_SIDE_MM).contains(&reached) || reached == *length, "{reached}, {}", inputs());
                if end.end_mm == end.from_mm {
                    without_length += 1;
                    assert_eq!(reached, *length, "{}", inputs());
                }
            }
            let all = mark.reshape(grip, Vec2::ZERO, by, Modifiers::SHIFT);
            let first = all.ends[0].2;
            assert!(all.ends.iter().all(|e| e.2 == first), "{:?}, {}", all.ends, inputs());
            if all.dragged.is_some() {
                assert!(all.release().unwrap().get("end").is_none(), "{}", inputs());
            }
        }
        assert!(without_length > CASES / 4, "only {without_length} ends had no length");
    }
}
