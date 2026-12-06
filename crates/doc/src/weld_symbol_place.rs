//! A weld symbol's place in the 3D view (T309, #18275, RFC 0025): what the weld record saves about
//! it ([`Placement`]) and where its weld's joint is now ([`weld_tie`]), for the display that draws
//! the symbol.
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
//!   weld's first pick saved, leader from above. It does not move with its part until picks are
//!   saved by name (T80).

use serde::{Deserialize, Serialize};
use solidcraft_kernel::{Body, Result};

use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::{DEFAULT_REACH_MM, joint_group, joint_of};

/// The farthest an elbow may sit from its arrow, mm.
pub const MAX_OFFSET_MM: f64 = 1.0e6;

/// The side a symbol at a saved point leans toward: up.
const UP: [f64; 3] = [0.0, 0.0, 1.0];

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
        if self.offset.is_some_and(|o| o.iter().any(|v| !v.is_finite()) || norm(o) > MAX_OFFSET_MM) {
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
    /// A tie, or None when the run's ends or the side are not finite or the side has no length.
    pub fn new(run: [[f64; 3]; 2], side: [f64; 3]) -> Option<Self> {
        let n = norm(side);
        (run.iter().flatten().all(|v| v.is_finite()) && n.is_finite() && n > 1e-12).then(|| Self { run, side: scale(side, 1.0 / n) })
    }

    /// The joint's frame: along the run, toward the side, across both (right-handed, unit). A
    /// point, or a run along its side, takes the design axis least along the side as its "along".
    pub fn frame(&self) -> [[f64; 3]; 3] {
        let s = self.side;
        let d = sub(self.run[1], self.run[0]);
        let mut u = sub(d, scale(s, dot(d, s)));
        if norm(u) <= 1e-9 * (1.0 + norm(d)) {
            let axis = (0..3).min_by(|&a, &b| s[a].abs().total_cmp(&s[b].abs())).unwrap_or(0);
            let mut e = [0.0; 3];
            e[axis] = 1.0;
            u = sub(e, scale(s, dot(e, s)));
        }
        let u = scale(u, 1.0 / norm(u));
        [u, s, cross(u, s)]
    }

    /// The point `t` (0..=1, clamped) along the run.
    pub fn at(&self, t: f64) -> [f64; 3] {
        let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.5 };
        add(self.run[0], scale(sub(self.run[1], self.run[0]), t))
    }

    /// The arrow and elbow `place` puts on this tie.
    pub fn resolve(&self, place: &Placement) -> Resolved {
        let arrow = self.at(place.along.unwrap_or(0.5));
        let elbow = place.offset.map(|o| {
            let [u, s, w] = self.frame();
            add(arrow, add(add(scale(u, o[0]), scale(s, o[1])), scale(w, o[2])))
        });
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
    let saved = || settings.picks.values().flatten().find_map(saved_point).and_then(|p| Tie::new([p, p], UP));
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
    Ok(Tie::new(joint.path, side))
}

/// The point a pick saved: a fixed point, or where an edge or face was picked.
fn saved_point(pick: &WeldPick) -> Option<[f64; 3]> {
    pick.point.or(pick.edge).or(pick.face).filter(|p| p.iter().all(|v| v.is_finite()))
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

#[cfg(test)]
#[path = "weld_symbol_place_tests.rs"]
mod tests;
