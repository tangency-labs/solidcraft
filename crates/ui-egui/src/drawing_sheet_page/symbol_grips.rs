//! A placed symbol's grips on its sheet (#32740). Selected alone, a placed symbol shows a dot above
//! its box, which turns it about its insertion point (Shift snaps its angle to a multiple of 15°),
//! and a square on the corner of its box farthest from that point, which scales it about the same
//! point. Nothing is sent while a grip drags: the box shows the new turn or size, in the error colour
//! with the rule's words while the drawing would refuse it (a scale outside 0.01 to 100,
//! [`check_scale_and_angle`]). Release sends one `drawing.symbol.placed.edit` of the angle or the
//! scale (one undo step); the symbol's place and its answers stay.
use cad_values::Vec2;
use egui::{Color32, CursorIcon, Modifiers, Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::{drawing::symbol::check_scale_and_angle, ids::encode};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::geom::{Aabb2, Similarity2};

use super::OnScreen;
use super::grips::{GRAB_PX, GripSet, Handle, Look, Sheet};

/// What Shift snaps a turned symbol's angle to a multiple of, in degrees.
const SNAP_DEGREES: f64 = 15.0;

/// A placed symbol as its grips have it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Placed {
    id: u64,
    /// Its insertion point on the sheet: what it turns and scales about.
    pivot: Vec2,
    /// Its box as the sheet draws it now.
    drawn: Aabb2,
    /// Its scale, and its angle in degrees, as the drawing keeps them.
    kept: (f64, f64),
    /// Its scale, and its angle in degrees, as the grips have them.
    scale: f64,
    degrees: f64,
}

/// What a press on a placed symbol's grips takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grip {
    Turn,
    Scale,
}

impl Placed {
    /// Placement `id` as `sheet` draws it. None for a placement the sheet doesn't draw, and while the
    /// view it sits on is drawn out of date: its box would be the old one.
    pub(super) fn of(sheet: Sheet, id: u64) -> Option<Placed> {
        let placed = sheet.drawing.placed_symbols.by_id(id)?;
        // A view's symbol sits from its view's centre, as the sheet draws it.
        let origin = match placed.anchor.view() {
            None => Vec2::ZERO,
            Some(view) if sheet.stale.contains(&view) => return None,
            Some(view) => sheet.drawing.view_centre(view).ok()?,
        };
        let drawn = sheet.objects.iter().find(|one| one.object == id)?.bounds_mm;
        if drawn.is_empty() {
            return None;
        }
        let kept = (placed.scale, placed.angle.to_degrees());
        Some(Placed { id, pivot: origin + Vec2::from(placed.at), drawn, kept, scale: kept.0, degrees: kept.1 })
    }

    /// Point `p` of the box as drawn, where the grips' turn and scale take it.
    fn moved(&self, p: Vec2) -> Vec2 {
        let change = Similarity2::new(self.scale / self.kept.0, (self.degrees - self.kept.1).to_radians(), Vec2::ZERO);
        // A scale of zero or less has no shape: the box stays as drawn.
        change.map_or(p, |change| self.pivot + change.apply(p - self.pivot))
    }

    /// The box's corners in turn, as the sheet draws it.
    fn corners(&self) -> [Vec2; 4] {
        let (min, max) = (self.drawn.min, self.drawn.max);
        [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)]
    }
}

impl GripSet for Placed {
    type Grip = Grip;

    fn command(&self) -> &'static str {
        "drawing.symbol.placed.edit"
    }

    fn object(&self) -> u64 {
        self.id
    }

    /// The turn grip three grabs above the middle of the box's top, clear of the symbol at any zoom,
    /// and the scale grip on the corner farthest from the insertion point; both turned and scaled
    /// with the symbol while a grip drags it.
    fn handles(&self, at: OnScreen) -> Vec<Handle<Grip>> {
        let corners = self.corners();
        let turn = corners[2].lerp(corners[3], 0.5) + Vec2::new(0.0, 3.0 * f64::from(GRAB_PX) / at.scale);
        let far = corners.into_iter().max_by(|a, b| self.pivot.dist(*a).total_cmp(&self.pivot.dist(*b))).unwrap_or(self.pivot);
        vec![
            Handle { grip: Grip::Turn, at: self.moved(turn), look: Look::Round, name: "symbol_turn".into() },
            Handle { grip: Grip::Scale, at: self.moved(far), look: Look::Square, name: "symbol_scale".into() },
        ]
    }

    /// A press on the symbol itself moves it, as an unselected one does: no grip takes it.
    fn off_handle(&self, _: OnScreen, _: Pos2) -> Option<Grip> {
        None
    }

    fn reshape(&self, grip: Grip, press: Vec2, by: Vec2, held: Modifiers) -> Placed {
        let mut placed = self.clone();
        // A press or a pointer on the insertion point turns and scales nothing.
        let Some((stretch, turn)) = cad_geom::vec_geom::scale_and_turn_about(self.pivot, press, press + by) else { return placed };
        match grip {
            Grip::Turn => {
                let degrees = self.degrees + turn.to_degrees();
                placed.degrees = if held.shift { (degrees / SNAP_DEGREES).round() * SNAP_DEGREES } else { degrees };
            }
            Grip::Scale => placed.scale = self.scale * stretch,
        }
        placed
    }

    /// What the grips changed of the scale and the angle, as `drawing.symbol.placed.edit` takes it.
    fn release(&self) -> Result<Value, String> {
        check_scale_and_angle(self.scale, self.degrees.to_radians()).map_err(|e| e.to_string())?;
        let mut set = serde_json::Map::new();
        if self.scale != self.kept.0 {
            set.insert("scale".into(), json!(self.scale));
        }
        if self.degrees != self.kept.1 {
            set.insert("angle".into(), json!(self.degrees));
        }
        Ok(json!({"placement": encode(self.id), "set": set}))
    }

    /// The box turned and scaled, and a ring on the insertion point it turns and scales about.
    fn paint_live(&self, painter: &egui::Painter, at: OnScreen, colour: Color32) {
        let line = Stroke::new(1.5, colour);
        painter.add(egui::Shape::closed_line(self.corners().iter().map(|p| at.screen(self.moved(*p))).collect(), line));
        painter.circle_stroke(at.screen(self.pivot), 3.0, line);
    }

    fn cursor(grip: Grip) -> CursorIcon {
        match grip {
            Grip::Turn => CursorIcon::Grab,
            Grip::Scale => CursorIcon::Crosshair,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::grips::random::{self, CASES, Rng};
    use super::*;
    use cad_geom::det::DetMath;

    /// A symbol whose insertion point is at (10, 20) on the sheet and whose box runs from there to
    /// (18, 22), kept at `scale` and `degrees`.
    fn placed(scale: f64, degrees: f64) -> Placed {
        let drawn = Aabb2 { min: Vec2::new(10.0, 20.0), max: Vec2::new(18.0, 22.0) };
        Placed { id: 9, pivot: Vec2::new(10.0, 20.0), drawn, kept: (scale, degrees), scale, degrees }
    }

    /// Eight points a millimetre: the turn grip three grabs (3 mm) above the box.
    fn at() -> OnScreen {
        OnScreen { scale: 8.0, ..OnScreen::for_test() }
    }

    fn grip(p: &Placed, grip: Grip) -> Vec2 {
        p.handles(at()).into_iter().find(|h| h.grip == grip).map(|h| h.at).unwrap()
    }

    /// `p` turned `degrees` anticlockwise about the insertion point (10, 20).
    fn turned(p: Vec2, degrees: f64) -> Vec2 {
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        let d = p - Vec2::new(10.0, 20.0);
        Vec2::new(10.0 + d.x * cos - d.y * sin, 20.0 + d.x * sin + d.y * cos)
    }

    const NONE: Modifiers = Modifiers::NONE;

    #[test]
    fn the_turn_grip_sits_above_the_box_and_the_scale_grip_on_its_far_corner() {
        let p = placed(1.0, 0.0);
        let names: Vec<String> = p.handles(at()).into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["symbol_turn", "symbol_scale"]);
        assert!((grip(&p, Grip::Turn) - Vec2::new(14.0, 25.0)).len() < 1e-12, "{:?}", grip(&p, Grip::Turn));
        assert!((grip(&p, Grip::Scale) - Vec2::new(18.0, 22.0)).len() < 1e-12, "{:?}", grip(&p, Grip::Scale));
        let take = |x: f64, y: f64| super::super::grips::grip_at(&p, at(), at().screen(Vec2::new(x, y)));
        assert_eq!(
            (take(14.0, 25.5), take(17.5, 21.5), take(14.0, 21.0)),
            (Some(Grip::Turn), Some(Grip::Scale), None),
            "the symbol itself takes no grip"
        );
    }

    #[test]
    fn the_turn_grip_turns_about_the_insertion_point_and_sends_only_the_angle() {
        let p = placed(1.0, 0.0);
        let from = grip(&p, Grip::Turn);
        let quarter = p.reshape(Grip::Turn, from, turned(from, 90.0) - from, NONE);
        assert!((quarter.degrees - 90.0).abs() < 1e-9 && quarter.scale == 1.0, "{quarter:?}");
        assert_eq!(quarter.release().unwrap(), json!({"placement": encode(9), "set": {"angle": quarter.degrees}}));
        // The box and both grips turn with it.
        assert!((grip(&quarter, Grip::Scale) - turned(Vec2::new(18.0, 22.0), 90.0)).len() < 1e-9, "{:?}", grip(&quarter, Grip::Scale));
        let back = placed(1.0, 30.0).reshape(Grip::Turn, from, turned(from, -40.0) - from, NONE);
        assert!((back.degrees + 10.0).abs() < 1e-9, "clockwise from 30°: {}", back.degrees);
    }

    #[test]
    fn shift_snaps_the_angle_to_a_multiple_of_15_degrees() {
        let from = grip(&placed(1.0, 0.0), Grip::Turn);
        let snap = |kept: f64, by: f64| placed(1.0, kept).reshape(Grip::Turn, from, turned(from, by) - from, Modifiers::SHIFT).degrees;
        assert_eq!([snap(0.0, 50.0), snap(30.0, 50.0), snap(0.0, -52.0), snap(0.0, 7.0)], [45.0, 75.0, -45.0, 0.0]);
        let free = placed(1.0, 0.0).reshape(Grip::Turn, from, turned(from, 50.0) - from, NONE);
        assert!((free.degrees - 50.0).abs() < 1e-9, "no Shift, no snap: {}", free.degrees);
        assert_eq!(placed(1.0, 0.0).reshape(Grip::Turn, from, turned(from, 7.0) - from, Modifiers::SHIFT), placed(1.0, 0.0), "back to 0°: unchanged");
    }

    #[test]
    fn the_scale_grip_scales_about_the_insertion_point_and_sends_only_the_scale() {
        let corner = Vec2::new(18.0, 22.0);
        let double = placed(1.0, 0.0).reshape(Grip::Scale, corner, Vec2::new(8.0, 2.0), NONE);
        assert!((double.scale - 2.0).abs() < 1e-12 && double.degrees == 0.0, "{double:?}");
        assert_eq!(double.release().unwrap(), json!({"placement": encode(9), "set": {"scale": double.scale}}));
        assert!((grip(&double, Grip::Scale) - Vec2::new(26.0, 24.0)).len() < 1e-9, "the box grows with it");
        let from_three = placed(3.0, 0.0).reshape(Grip::Scale, corner, Vec2::new(-4.0, -1.0), NONE);
        assert!((from_three.scale - 1.5).abs() < 1e-12, "half of 3: {}", from_three.scale);
        // Across the insertion point: the distance, not its side, sets the size.
        let across = placed(1.0, 0.0).reshape(Grip::Scale, corner, Vec2::new(-16.0, -4.0), NONE);
        assert!((across.scale - 1.0).abs() < 1e-12, "{across:?}");
    }

    #[test]
    fn a_scale_the_drawing_refuses_says_why_and_a_drag_onto_the_insertion_point_changes_nothing() {
        let corner = Vec2::new(18.0, 22.0);
        let tiny = placed(1.0, 0.0).reshape(Grip::Scale, corner, (Vec2::new(10.0, 20.0) - corner) * 0.995, NONE);
        assert_eq!(tiny.release().unwrap_err(), "its scale is 0.01 to 100");
        let huge = placed(60.0, 0.0).reshape(Grip::Scale, corner, corner - Vec2::new(10.0, 20.0), NONE);
        assert_eq!(huge.release().unwrap_err(), "its scale is 0.01 to 100");
        let onto = placed(1.0, 0.0).reshape(Grip::Scale, corner, Vec2::new(10.0, 20.0) - corner, NONE);
        assert_eq!(onto, placed(1.0, 0.0), "no size there");
        let from = placed(1.0, 0.0).reshape(Grip::Turn, Vec2::new(10.0, 20.0), Vec2::new(4.0, 0.0), NONE);
        assert_eq!(from, placed(1.0, 0.0), "a press on the insertion point turns nothing");
        // The box of a scale that can't be drawn stays as drawn.
        let mut zero = placed(1.0, 0.0);
        zero.scale = 0.0;
        assert_eq!(grip(&zero, Grip::Scale), corner);
    }

    /// Fuzz (#32741): a symbol at any kept scale and angle, its turn or scale grip pressed
    /// anywhere and dragged any way, keeps a scale and an angle that are numbers, and a release
    /// the drawing takes sends a scale in its range; and a press on the sheet takes the handle
    /// nearest it within reach, or none.
    #[test]
    fn any_drag_keeps_numbers_and_a_press_takes_the_nearest_handle() {
        let mut rng = Rng::new(32744);
        let at = at();
        for case in 0..CASES {
            let p = placed(random::between(&mut rng, 0.01, 100.0), random::between(&mut rng, -720.0, 720.0));
            let grip = if rng.chance(0.5) { Grip::Turn } else { Grip::Scale };
            let press = random::point(&mut rng, 100.0);
            let by = random::point(&mut rng, 1e6);
            let held = if rng.chance(0.5) { Modifiers::SHIFT } else { NONE };
            let screen = random::point(&mut rng, 400.0);
            let screen = egui::Pos2::new(screen.x as f32, screen.y as f32);
            let inputs = || format!("case {case}: {grip:?} of {p:?}, pressed at {press:?}, by {by:?}, {held:?}; a press at {screen:?}");
            let moved = p.reshape(grip, press, by, held);
            assert!(moved.scale.is_finite() && moved.degrees.is_finite(), "{moved:?}, {}", inputs());
            if let Ok(params) = moved.release()
                && let Some(sent) = params["set"]["scale"].as_f64()
            {
                assert!((0.01..=100.0).contains(&sent), "{params}, {}", inputs());
            }
            let handles: Vec<(Grip, f32)> = p.handles(at).into_iter().map(|h| (h.grip, at.screen(h.at).distance(screen))).collect();
            match crate::drawing_sheet_page::grips::grip_at(&p, at, screen) {
                Some(taken) => {
                    let mine = handles.iter().find(|(g, _)| *g == taken).map(|(_, d)| *d).unwrap();
                    assert!(mine <= GRAB_PX, "{taken:?} taken from {mine} points, {}", inputs());
                    assert!(handles.iter().all(|(_, d)| *d >= mine), "a nearer handle than {taken:?}, {}", inputs());
                }
                None => assert!(handles.iter().all(|(_, d)| *d > GRAB_PX), "a handle in reach was missed, {}", inputs()),
            }
        }
    }
}
