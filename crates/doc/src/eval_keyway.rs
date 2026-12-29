//! Keyway (#37696): the rebuild of a `keyway` feature. Its numbers are worked out and handed to
//! [`crate::keyway::plan`] with the picked round faces' sizes, and the slots are cut:
//!
//! - A shaft picked: the keyseat is cut from the end its start face lies at (with none, the end nearest the
//!   pick), `offset` into the round face, for `length`. Its floor lies flat at the shaft's radius less the
//!   depth from the axis, its sides square to the floor. Round ends are half circles of the keyseat's width.
//!   An open end runs out past the end of the round face, through what the shaft has there (a chamfer, a
//!   round); a shoulder there is refused, as the keyseat could not run out.
//! - A bore picked: the keyway runs the whole bore, out past each end the bore opens at, and stops at the
//!   bottom of a blind bore. Its floor lies flat at the bore's radius plus the depth from the axis.
//!
//! Both slots are made at angle 0 and turned about the axis to `angle`. Angle 0 is a Shaft Spline's: it comes
//! from the world axes ([`crate::shaft_spline`]'s seat), so a shaft and a hub on one axis line up whichever
//! end each starts from. Each slot is one tool: its outline (lines and half circles in a plane through the
//! axis) extruded across the axis from beyond the face to the floor, then cut from the body. The round face,
//! its frame, what lies past its ends and the turn are the kernel's; this file sequences the steps and names
//! the faces: `keyseat:floor`, `keyseat:side:0` and `keyseat:side:1` (the side at a negative angle from the
//! keyseat's middle, then the other), `keyseat:end:start` and `keyseat:end:far`; `keyway:floor`,
//! `keyway:side:0` and `keyway:side:1`.

use std::f64::consts::{FRAC_PI_2, PI};

use cad_values::Seg2;
use solidcraft_feature_shaft_spline::round_face_body::round_face_past_end;
use solidcraft_feature_shaft_spline::round_face_data::End;
use solidcraft_feature_shaft_spline::shaft_spline_data::{SeatFrame, SeatRefusal};

use super::shaft_spline::{built, change, round_face, round_face_at};
use super::*;
use crate::Expr;
use crate::keyway::{KeyEnds, KeyNumbers, KeyPlan, RoundSize, plan};
use crate::shaft_spline::{end_run_out, far_end, seat_frame, shut_end, tool_margin};

/// Evaluate a Keyway feature.
pub(super) fn eval(vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::Keyway { shaft, shaft_start, bore, size, width, shaft_depth, hub_depth, length, offset, angle, ends, hub_fit, .. } = &f.kind
    else {
        return Err(DocError::Invalid("not a keyway".into()));
    };
    let opt = |e: &Option<Expr>, k: Kind| -> Result<Option<f64>> { e.as_deref().map(|e| val(vals, e, k)).transpose() };
    // Both faces are found on the model as it was before the feature.
    let shaft_seat = shaft.as_ref().map(|p| seat_at(st, f.component, p.0, shaft_start.as_ref().map(|s| s.0), false)).transpose()?;
    let bore_seat = bore.as_ref().map(|p| seat_at(st, f.component, p.0, None, true)).transpose()?;
    // The angle in radians, as the kernel turns the slots; the plan reads it in degrees.
    let turn = opt(angle, Kind::Angle)?.unwrap_or(0.0);
    let numbers = KeyNumbers {
        size: size.clone(),
        width: opt(width, Kind::Length)?,
        shaft_depth: opt(shaft_depth, Kind::Length)?,
        hub_depth: opt(hub_depth, Kind::Length)?,
        hub_fit: *hub_fit,
        ends: *ends,
        length: opt(length, Kind::Length)?,
        offset: opt(offset, Kind::Length)?.unwrap_or(0.0),
        angle: turn.to_degrees(),
        shaft: shaft_seat.as_ref().map(Seat::size),
        bore: bore_seat.as_ref().map(Seat::size),
    };
    let planned = plan(&numbers).map_err(|r| DocError::Invalid(r.words))?;
    for note in &planned.warnings {
        append_warning(warning, note.clone());
    }
    if let Some(seat) = &shaft_seat {
        cut_keyseat(st, &planned, seat, *ends, turn)?;
    }
    if let Some(seat) = &bore_seat {
        cut_keyway(st, &planned, seat, turn)?;
    }
    Ok(())
}

/// The size of the round face of the kind asked for (a `bore`'s wall, else the outside of a shaft) nearest
/// `p` on the model `st`: what the command reads before the feature is added. None where no such face lies.
pub fn keyway_face_at(st: &ModelState, p: Vec3, bore: bool) -> Option<RoundSize> {
    st.bodies
        .iter()
        .filter_map(|b| kernel::cylinder_face_at(&b.body, p))
        .filter(|c| c.internal == bore)
        .min_by(|a, b| a.off(p).total_cmp(&b.off(p)))
        .map(|c| RoundSize { diameter: 2.0 * c.radius, length: c.end - c.start })
}

/// Where a slot is cut: the body, the frame at the round face's free end and the face's radius.
struct Seat {
    body: String,
    /// The plane square to the axis at the free end, its x angle 0 and its normal the axis as the world axes
    /// orient it; which way the face runs on from it, and the face's length.
    frame: SeatFrame,
    radius: f64,
}

impl Seat {
    /// The round face's size, as the plan takes it.
    fn size(&self) -> RoundSize {
        RoundSize { diameter: 2.0 * self.radius, length: self.frame.room }
    }

    /// The distances along the axis, as the frame's normal runs, of the stretch from `from` to `to` measured
    /// into the face from its free end, the lower first.
    fn span(&self, from: f64, to: f64) -> (f64, f64) {
        if self.frame.inward > 0.0 { (from, to) } else { (-to, -from) }
    }

    /// What lies past the end of the round face `frame` is the free end of (this seat's frame, or the far end's)
    /// on the seat's body, for cuts that reach the radius `reach`: the kernel's reading of the exact body. An
    /// end of a body that is gone, or that cannot be read, is shut.
    fn past(&self, st: &ModelState, frame: &SeatFrame, bore: bool, reach: f64) -> End {
        match st.bodies.iter().find(|b| b.name == self.body) {
            Some(mb) => round_face_past_end(&mb.body, frame, self.radius, bore, reach),
            None => shut_end(self.radius),
        }
    }
}

/// The round face at the stored pick `p` and the body it is on, as a Shaft Spline finds its own
/// ([`round_face_at`]), with the end the keyseat starts from as the free end: the end nearest along the axis
/// to `start`, a point on the face it starts from, or with none the end nearest the pick.
fn seat_at(st: &ModelState, component: u64, p: Vec3, start: Option<Vec3>, bore: bool) -> Result<Seat> {
    let what = if bore { "bore" } else { "shaft" };
    let (i, cyl) = round_face_at(st, component, p, bore).ok_or_else(|| {
        DocError::Invalid(format!(
            "no round face where the {what} was picked: pick the {}",
            if bore { "inside of a round bore" } else { "outside of a round shaft" }
        ))
    })?;
    if cyl.internal != bore {
        return Err(DocError::Invalid(if bore {
            "the face picked as the bore is the outside of a shaft: pick the inside of a bore".into()
        } else {
            "the face picked as the shaft is the inside of a bore: pick the outside of a shaft".into()
        }));
    }
    let body = st.bodies.get(i).map(|b| b.name.clone()).ok_or_else(|| DocError::Invalid(format!("the {what}'s body")))?;
    let frame = seat_frame(&round_face(&cyl), p, start).map_err(|why| {
        DocError::Invalid(match why {
            SeatRefusal::NoDirection => format!("the {what}'s axis has no direction"),
            SeatRefusal::NoPlane => format!("no plane square to the {what}'s axis"),
            SeatRefusal::NoSize => format!("the {what}'s round face has no size"),
        })
    })?;
    Ok(Seat { body, frame, radius: cyl.radius })
}

/// The plane a slot's outline is drawn in: through the axis, along it (x) and across it at a quarter turn from
/// angle 0 (y). Its normal points away from angle 0, so the slot at angle 0 lies at negative distances along
/// it: the distance from the axis, negated.
fn slot_plane(frame: &SeatFrame) -> Plane {
    Plane { origin: frame.plane.origin, x: frame.plane.normal(), y: frame.plane.y }
}

/// The outline of a slot `half` either side of its middle line, from `low` to `high` along it, its end at
/// `low` round (a half circle of radius `half`) where `round_low`, and so at `high`; counter-clockwise: the side
/// at `-half`, the end at `high`, the side at `half`, the end at `low`.
fn slot_outline(low: f64, high: f64, half: f64, round_low: bool, round_high: bool) -> Loop2 {
    let from = if round_low { low + half } else { low };
    let to = if round_high { high - half } else { high };
    let end_high = if round_high {
        Seg2::Arc { center: Vec2::new(to, 0.0), radius: half, start: -FRAC_PI_2, sweep: PI }
    } else {
        Seg2::Line { a: Vec2::new(to, -half), b: Vec2::new(to, half) }
    };
    let end_low = if round_low {
        Seg2::Arc { center: Vec2::new(from, 0.0), radius: half, start: FRAC_PI_2, sweep: PI }
    } else {
        Seg2::Line { a: Vec2::new(from, half), b: Vec2::new(from, -half) }
    };
    Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(from, -half), b: Vec2::new(to, -half) },
            end_high,
            Seg2::Line { a: Vec2::new(to, half), b: Vec2::new(from, half) },
            end_low,
        ],
    }
}

/// The names of the four segments of [`slot_outline`] for the slot called `slot` on `seat`: its two sides,
/// and its ends by the end of the round face each lies towards.
fn slot_names(slot: &str, seat: &Seat) -> Vec<String> {
    let (low, high) = if seat.frame.inward > 0.0 { ("start", "far") } else { ("far", "start") };
    vec![format!("{slot}:side:0"), format!("{slot}:end:{high}"), format!("{slot}:side:1"), format!("{slot}:end:{low}")]
}

/// The tool of a slot: `outline` in the slot plane of `seat`, extruded across the axis from `from` to `to`
/// along the plane's normal, its sides named `names` and its two caps `caps`, then turned about the axis by
/// `turn` (radians).
fn slot_tool(seat: &Seat, outline: Loop2, from: f64, to: f64, names: &[String], caps: [&str; 2], turn: f64) -> Result<Traced> {
    let region = Region2 { outer: outline, holes: Vec::new() };
    let mut bodies = kernel::extrude(&slot_plane(&seat.frame), std::slice::from_ref(&region), from, to)?;
    let body = match (bodies.pop(), bodies.is_empty()) {
        (Some(body), true) => body,
        _ => return Err(DocError::Invalid("the slot's tool is not one solid".into())),
    };
    let tool = built(body, &|s| names.get(s).cloned(), caps);
    if turn == 0.0 {
        return Ok(tool);
    }
    let turned = kernel::transform(&tool.body, Vec3::ZERO, seat.frame.plane.origin, seat.frame.plane.normal(), turn)?;
    Ok(Traced::step(turned, &[&tool]))
}

/// The refusal of an open end of the keyseat where something stands past the end of the shaft's round face.
fn no_run_out(which: &str) -> DocError {
    DocError::Invalid(format!(
        "`ends`: the keyseat cannot run out of the {which} end of the shaft's round face: the shaft goes on there (a shoulder, or a step too long to run out through); make that end rounded or square"
    ))
}

/// The keyseat cut into a picked shaft, as `k` plans it: from `k.offset` for `k.length` along the round face of
/// `seat`, its ends as `ends` says, `k.width` wide and its floor `k.shaft_depth` in from the shaft's surface,
/// turned to the angle `turn`.
fn cut_keyseat(st: &mut ModelState, k: &KeyPlan, seat: &Seat, ends: KeyEnds, turn: f64) -> Result<()> {
    let (Some(depth), Some(length)) = (k.shaft_depth, k.length) else {
        return Err(DocError::Invalid("`shaft_depth`: the keyseat has no depth or no length".into()));
    };
    let radius = seat.radius;
    let margin = tool_margin(depth);
    // An open end runs past the end of the round face, through what the shaft has there.
    let (open_start, open_far) = ends.open();
    let floor = radius - depth;
    let from = if open_start {
        let e = seat.past(st, &seat.frame, false, floor);
        if !e.out {
            return Err(no_run_out("start"));
        }
        -(end_run_out(&e) + margin)
    } else {
        k.offset
    };
    let to = if open_far {
        let e = seat.past(st, &far_end(&seat.frame), false, floor);
        if !e.out {
            return Err(no_run_out("far"));
        }
        seat.frame.room + end_run_out(&e) + margin
    } else {
        k.offset + length
    };
    let (low, high) = seat.span(from, to);
    let (round_start, round_far) = ends.rounded();
    let (round_low, round_high) = if seat.frame.inward > 0.0 { (round_start, round_far) } else { (round_far, round_start) };
    let outline = slot_outline(low, high, k.width / 2.0, round_low, round_high);
    // From beyond the shaft's surface in to the floor.
    let names = slot_names("keyseat", seat);
    let tool = slot_tool(seat, outline, -(radius + margin), -floor, &names, ["keyseat:outside", "keyseat:floor"], turn)?;
    change(st, &seat.body, &tool, BoolOp::Cut, "the keyseat")
}

/// The keyway cut into a picked bore, as `k` plans it: the whole bore long, `k.width` wide and its floor
/// `k.hub_depth` out from the bore, turned to the angle `turn`.
fn cut_keyway(st: &mut ModelState, k: &KeyPlan, seat: &Seat, turn: f64) -> Result<()> {
    let Some(depth) = k.hub_depth else { return Err(DocError::Invalid("`hub_depth`: the keyway has no depth".into())) };
    let radius = seat.radius;
    let margin = tool_margin(depth);
    let floor = radius + depth;
    let half = k.width / 2.0;
    // Past each end the bore opens cleanly out at (a free end, an entry chamfer, a wider counterbore), through
    // what the hub has there; at a blind bottom or a narrower counterbore it stops with the bore.
    let run = |e: &End| if e.out { end_run_out(e) + margin } else { 0.0 };
    let near = seat.past(st, &seat.frame, true, floor);
    let far = seat.past(st, &far_end(&seat.frame), true, floor);
    let (low, high) = seat.span(-run(&near), seat.frame.room + run(&far));
    // From inside the bore, nearer the axis than where its wall meets the slot's sides, out to the floor.
    let inside = (radius - half - margin).max(0.0);
    let names = slot_names("keyway", seat);
    let tool = slot_tool(seat, slot_outline(low, high, half, false, false), -floor, -inside, &names, ["keyway:floor", "keyway:inside"], turn)?;
    change(st, &seat.body, &tool, BoolOp::Cut, "the keyway")
}
