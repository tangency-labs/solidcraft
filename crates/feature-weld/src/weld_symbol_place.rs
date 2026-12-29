//! A weld symbol's place in the 3D view (T309, #18275, RFC 0025): what the weld record saves about
//! it ([`Placement`]) and where its weld's joint is now ([`weld_tie`]), for the display that draws
//! the symbol. The points themselves are worked out in
//! [`crate::symbol_place`].
//!
//! - [`Placement`] is what the user chose, saved on the weld record: where along the joint the
//!   arrow lands, and the elbow's offset from the arrow in the joint's own frame (along the run,
//!   toward the leader's side, across both), so the symbol turns and moves with the parts.
//! - [`Tie`] is where the joint is now, worked out from the weld's saved settings and the parts as
//!   they are placed, never saved. The symbol follows the record, never the view: the leader comes
//!   from the weld's own side (the open corner or the face the groove opens to) when the weld is on
//!   the arrow side or both sides, and from across the joint when the record puts it on the other
//!   side.
//!
//! Where the tie comes from:
//! - Fillet, butt, edge and tack welds on a joint picked as two faces: the joint found again
//!   between the two parts ([`joint_of`]), cut to the weld's stretch. None when it is no longer
//!   found, or a part its picks name is gone.
//! - Anything else (spot, seam, plug, stud, surfacing, a joint picked another way): the point the
//!   weld's point pick saved (a spot's `point`, not the sheet its `area` pick names), else the
//!   first other pick's, leader from above.

use serde::{Deserialize, Serialize};
use solidcraft_kernel::{Body, Result};
use solidcraft_math::Vec3;
use solidcraft_math::prelude::*;

use crate::symbol_drawing::Weld;
use crate::symbol_place as place;
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, joint_group, joint_of};

/// The farthest an elbow may sit from its arrow, mm.
pub const MAX_OFFSET_MM: f64 = 1.0e6;

/// The side a symbol at a saved point leans toward: up.
const UP: [f64; 3] = [0.0, 0.0, 1.0];

/// The pick group whose saved point a weld without a joint is drawn at, before any other.
const POINT_GROUP: &str = "point";

/// Where a weld symbol's arrow lands and where its elbow sits, as the user left them. Both `None`:
/// the arrow at the joint's middle and the elbow at the display's default place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Placement {
    /// The elbow's offset from the arrow, mm, in the joint's frame ([`Tie::frame`]): along the run,
    /// toward the leader's side, across both. None: the display's default place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
    /// Where the arrow lands, as a part of the joint's length from its start, `0..=1`. None: the
    /// middle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
}

impl Placement {
    /// Nothing chosen: the default place.
    pub fn is_default(&self) -> bool {
        self.offset.is_none() && self.along.is_none()
    }

    /// Refuses an offset that is not finite or farther than [`MAX_OFFSET_MM`], and an `along`
    /// outside `0..=1`.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.offset.is_some_and(|o| o.iter().any(|v| !v.is_finite()) || place::length(o) > MAX_OFFSET_MM) {
            return Err(format!("a symbol's offset must be finite and at most {MAX_OFFSET_MM} mm"));
        }
        if self.along.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
            return Err("a symbol's `along` is a part of the joint's length, from 0 to 1".into());
        }
        Ok(())
    }
}

/// Where a weld's joint is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tie {
    /// The joint's start and end, mm in the design's frame; the same point twice for a point.
    pub run: [[f64; 3]; 2],
    /// Unit direction off the joint toward the side the leader comes from.
    pub side: [f64; 3],
    /// Unit direction the joint's picked side looks, which a view reads the symbol's sides by
    /// ([`Tie::seen_from_across`]): for a fillet, out of the face of the part standing on the
    /// other; for a groove, out of its open faces. Unlike `side`, never turned round for a weld on
    /// the other side: its saved symbol already says so. As `side` for a tie made by [`Tie::new`].
    pub faces: [f64; 3],
}

/// A tie with a placement applied: where the display draws the arrow and the elbow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// Where the arrow touches the model.
    pub arrow: [f64; 3],
    /// Where the elbow sits; None: the display's default place, beside the arrow toward `side`.
    pub elbow: Option<[f64; 3]>,
    /// As [`Tie::side`].
    pub side: [f64; 3],
}

impl Tie {
    /// A tie, or None when the run's ends, the step between them or the side are not finite, or
    /// the side has no length.
    pub fn new(run: [[f64; 3]; 2], side: [f64; 3]) -> Option<Self> {
        let side = place::unit_side(side)?;
        place::finite_run(run).then_some(Self { run, side, faces: side })
    }

    /// This tie with its picked side looking the way of `faces` ([`Tie::faces`]); None when
    /// `faces` is not finite or has no length.
    pub fn facing(self, faces: [f64; 3]) -> Option<Self> {
        Some(Self { faces: place::unit_side(faces)?, ..self })
    }

    /// The joint's frame: along the run, toward the side, across both (right-handed, unit).
    pub fn frame(&self) -> [[f64; 3]; 3] {
        place::frame(self.run, self.side)
    }

    /// The point `t` (0..=1, clamped) along the run; 0 and 1 are its ends exactly.
    pub fn at(&self, t: f64) -> [f64; 3] {
        place::at(self.run, t)
    }

    /// Whether a view whose leader reaches this joint from `leader` (from the arrow toward the
    /// elbow, in the design's frame) and that faces `toward_viewer` sees the arrow on the other
    /// side of the joint from its picked side ([`Tie::faces`], [`place::across`]): its symbol
    /// reads the weld's sides swapped ([`as_seen`]).
    pub fn seen_from_across(&self, leader: [f64; 3], toward_viewer: [f64; 3]) -> bool {
        place::across(self.faces, leader, toward_viewer)
    }

    /// The arrow and elbow `placement` puts on this tie.
    pub fn resolve(&self, placement: &Placement) -> Resolved {
        let arrow = self.at(placement.along.unwrap_or(0.5));
        let elbow = placement.offset.map(|o| place::elbow(self.run, self.side, arrow, o));
        Resolved { arrow, elbow, side: self.side }
    }
}

/// Where the joint of a weld with `settings` is now, `parts` being the parts its picks name, as
/// placed now (as for [`crate::weld_build::build_weld`]). None when the weld's joint is no longer
/// found between its parts, a part its picks name is gone, or the weld saved no point at all.
///
/// # Errors
/// The kernel's failure reading a face or an edge while finding the joint.
pub fn weld_tie(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<Option<Tie>> {
    let saved = || {
        let point = settings.picks.get(POINT_GROUP).into_iter().flatten().find_map(saved_point);
        let other = || settings.picks.iter().filter(|(group, _)| group.as_str() != POINT_GROUP).flat_map(|(_, p)| p).find_map(saved_point);
        point.or_else(other).and_then(|p| Tie::new([p, p], UP))
    };
    let Some((group, _)) = joint_group(&settings.weld_type) else {
        return Ok(saved());
    };
    let two = settings.picks.get(group).and_then(|p| match p.as_slice() {
        [a, b] if a.face.is_some() && b.face.is_some() => Some([a, b]),
        _ => None,
    });
    let Some([a, b]) = two else {
        return Ok(saved());
    };
    let part = |pick: &WeldPick| pick.body.as_deref().and_then(|name| parts.iter().find(|(n, _)| *n == name).map(|(_, body)| *body));
    let (Some(pa), Some(pb)) = (part(a), part(b)) else {
        return Ok(None);
    };
    let Some(joint) = joint_of(settings, [pa, pb], DEFAULT_REACH_MM)? else {
        return Ok(None);
    };
    let across = settings.side == "other" && !settings.both_sides;
    let side = if across { joint.air.map(|v| -v) } else { joint.air };
    let faces = match joint.kind {
        JointKind::InsideCorner => standing_face([pa, pb], &joint),
        JointKind::Flush => None,
    };
    Ok(Tie::new(joint.path, side).and_then(|tie| tie.facing(faces.unwrap_or(joint.air))))
}

/// The way the face of the part standing in an inside corner looks: the way `joint.air` leans
/// into the corner, with its part along the face the standing part's edge lies against taken out.
/// None when that face is not flat, or `air` points straight off it.
fn standing_face(parts: [&Body; 2], joint: &FoundJoint) -> Option<[f64; 3]> {
    let on = joint.faces[0];
    let plane = parts.get(on.part)?.planar_face(on.face)?;
    let n = plane.x.cross(plane.y).normalized()?;
    let air = Vec3::from(joint.air);
    place::unit_side((air - n * n.dot(air)).into())
}

/// `symbol` as a view reads it: with its arrow and other sides swapped when the view's arrow is on
/// the joint's other side ([`Tie::seen_from_across`]), so the sheet still says the same weld (ISO
/// 2553:2019 4.7.2.1). Everything else stays: all round, field weld and tail belong to the weld,
/// not to a side.
pub fn as_seen(symbol: &Weld, across: bool) -> Weld {
    let mut seen = symbol.clone();
    if across {
        std::mem::swap(&mut seen.arrow_side, &mut seen.other_side);
    }
    seen
}

/// The point a pick saved: a fixed point, or where an edge or face was picked.
fn saved_point(pick: &WeldPick) -> Option<[f64; 3]> {
    pick.point.or(pick.edge).or(pick.face).filter(|p| p.iter().all(|v| v.is_finite()))
}

#[cfg(test)]
#[path = "weld_symbol_place_tests.rs"]
mod tests;
